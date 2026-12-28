//! audiohda.drv — driver de audio Intel HD Audio (HDA) do TrixieOS.
//!
//! Milestone 1: RECONHECIMENTO + VOLUME/MUTE (sem streaming PCM ainda —
//! o dispositivo aparece no menu de volume e os verbs de amp agem no
//! codec; o som em si vem na fase 2 com BDL/stream descriptors).
//!
//! Referencia VERIFICADA em fontes primarias (ver docs/DriverAudio.md):
//!   - Intel HDA spec via bhyve (usr.sbin/bhyve: pci_hda.c, hdac_reg.h,
//!     hda_reg.h) e QEMU (hw/audio: intel-hda.c, hda-codec.c,
//!     intel-hda-defs.h, hda-codec-common.h) + OSDev wiki.
//!   - CORB (entrada 4B): 31:28 CAD | 27:20 NID | 19:8 verb(12b)+payload
//!     (7:0)  — ou, para verb 4b (quando (verb & 0x700) != 0x700):
//!     31:28 CAD | 27:20 NID | 19:16 verb | 15:0 payload(16b).
//!   - RIRB (entrada 8B): dword+0 = payload da resposta; dword+4 =
//!     CAD | (nao-solicitado << 4). (QEMU e bhyve identicos.)
//!   - QEMU processa o CORB SINCRONO no write do CORBWP (intel_hda_
//!     set_corb_wp -> corb_run), entao o polling do RIRBWP responde na
//!     hora; ainda assim ha timeout via pit_ticks.
//!
//! Contrato .drv: identico ao nete1000 (module_entry(api), BSS com
//! identity-map VA==phys para os rings, polling puro sem IRQ).
//! Registra no audio core via KernelApi ABI 3 (audio_register +
//! audio_add_device): os dispositivos reconhecidos aparecem
//! AUTOMATICAMENTE no menu de volume da topbar.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nostack)) }
    }
}

// KernelApi: copia exata do kernel (module.rs), campo novo no fim.
// ABI 3: audio_register/audio_add_device vieram DEPOIS de abi_version
// (append-only — offsets antigos intactos para .drv existentes).
#[repr(C)]
pub struct KernelApi {
    pub serial_puts: usize,
    pub kmalloc: usize,
    pub kfree: usize,
    pub pci_config_read: usize,
    pub pci_config_write: usize,
    pub memcpy: usize,
    pub memset: usize,
    pub memcmp: usize,
    pub strlen: usize,
    pub strcmp: usize,
    pub pit_ticks: usize,
    pub mmio_map: usize,
    pub mmio_unmap: usize,
    pub igpu_register: usize,
    pub igpu_report_blt: usize,
    pub net_register: usize,
    /// versao da ABI (append-only; 3 = atual)
    pub abi_version: usize,
    pub audio_register: usize,
    pub audio_add_device: usize,
}
static mut KAPI: *const KernelApi = core::ptr::null();

fn api() -> &'static KernelApi {
    unsafe { &*KAPI }
}
fn sl(s: *const u8) {
    unsafe {
        let f: unsafe extern "C" fn(*const u8) = core::mem::transmute(api().serial_puts);
        f(s);
    }
}
fn pci_rd(b: u8, d: u8, f: u8, reg: u32) -> u32 {
    unsafe {
        let fc: unsafe extern "C" fn(u8, u8, u8, u32) -> u32 =
            core::mem::transmute(api().pci_config_read);
        fc(b, d, f, reg)
    }
}
fn pci_wr(b: u8, d: u8, f: u8, reg: u32, v: u32) {
    unsafe {
        let fc: unsafe extern "C" fn(u8, u8, u8, u32, u32) =
            core::mem::transmute(api().pci_config_write);
        fc(b, d, f, reg, v);
    }
}
fn k_mmio_map(phys: u64, size: u32) -> *mut u8 {
    unsafe {
        let fc: unsafe extern "C" fn(u64, u32) -> *mut u8 =
            core::mem::transmute(api().mmio_map);
        fc(phys, size)
    }
}
fn pit_ticks() -> u64 {
    unsafe {
        let fc: unsafe extern "C" fn() -> u64 = core::mem::transmute(api().pit_ticks);
        fc()
    }
}
fn clflush_range(p: *const u8, len: usize) {
    unsafe {
        let mut a = (p as u64) & !63u64;
        let e = (p as u64) + len as u64;
        while a < e {
            core::arch::asm!("clflush [{a}]", a = in(reg) a, options(nostack));
            a += 64;
        }
        core::arch::asm!("sfence", options(nostack));
    }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}
fn sleep_ticks(n: u64) {
    let t0 = pit_ticks();
    let mut guard: u64 = 0;
    while pit_ticks().wrapping_sub(t0) < n {
        pause();
        guard += 1;
        if guard > 4_000_000 { break; } // tick parado: nao gira para sempre
    }
}

/// Log atomico de escrita unica (prova confiavel no serial — linhas
/// entrelacadas de multiplos writers nao sao): "[KLOG] HDA: <msg>".
fn log_msg(msg: &[u8]) {
    let mut b = [0u8; 96];
    let mut n = 0usize;
    let pre = b"[KLOG] HDA: ";
    let mut i = 0usize;
    while i < pre.len() && n < b.len() - 1 {
        b[n] = pre[i];
        n += 1;
        i += 1;
    }
    i = 0;
    while i < msg.len() && n < b.len() - 2 {
        b[n] = msg[i];
        n += 1;
        i += 1;
    }
    b[n] = b'\n';
    b[n + 1] = 0;
    sl(b.as_ptr());
}
fn log_hex(v: u32) {
    let mut b = [0u8; 16];
    const H: &[u8] = b"0123456789ABCDEF";
    let mut i = 0usize;
    while i < 8 {
        b[i] = H[(((v >> ((7 - i) * 4)) & 15)) as usize];
        i += 1;
    }
    b[8] = 0;
    sl(b.as_ptr());
}

// ---------- registradores do controlador (verificados) ----------
const R_GCAP: usize = 0x00; // 16b
const R_GCTL: usize = 0x08; // 32b: bit0 CRST, bit1 FCNTRL, bit8 UNSOL
const R_STATESTS: usize = 0x0E; // 16b: bit por codec presente
const R_CORBLBASE: usize = 0x40; // 32b: bits 31:7 (1KB aligned)
const R_CORBUBASE: usize = 0x44;
const R_CORBWP: usize = 0x48; // 16b: indice da ultima entrada valida
const R_CORBRP: usize = 0x4A; // 16b: bit15 = reset do read pointer
const R_CORBCTL: usize = 0x4C; // 8b: bit1 RUN, bit0 CMEIE
const R_CORBSTS: usize = 0x4D; // 8b
const R_CORBSIZE: usize = 0x4E; // 8b: 1:0 = 0b10 -> 256 entradas
const R_RIRBLBASE: usize = 0x50;
const R_RIRBUBASE: usize = 0x54;
const R_RIRBWP: usize = 0x58; // 16b: ultima entrada escrita (bit15 rst)
const R_RINTCNT: usize = 0x5A; // 16b: contagem p/ IRQ e throttle do corb_run
const R_RIRBCTL: usize = 0x5C; // 8b: bit1 DMAEN, bit0 IRQ, bit2 OIC
const R_RIRBSTS: usize = 0x5D; // 8b
const R_RIRBSIZE: usize = 0x5E; // 8b: 1:0 = 0b10 -> 256 entradas

const GCTL_CRST: u32 = 1 << 0;

static mut MMIO: *mut u8 = core::ptr::null_mut(); // mmio do ctrl ativo
unsafe fn rd8(off: usize) -> u32 {
    unsafe { (MMIO.add(off) as *const u8).read_volatile() as u32 }
}
unsafe fn rd16(off: usize) -> u32 {
    unsafe { (MMIO.add(off) as *const u16).read_volatile() as u32 }
}
unsafe fn rd32(off: usize) -> u32 {
    unsafe { (MMIO.add(off) as *const u32).read_volatile() }
}
unsafe fn wr8(off: usize, v: u32) {
    unsafe { (MMIO.add(off) as *mut u8).write_volatile(v as u8) }
}
unsafe fn wr16(off: usize, v: u32) {
    unsafe { (MMIO.add(off) as *mut u16).write_volatile(v as u16) }
}
unsafe fn wr32(off: usize, v: u32) {
    unsafe { (MMIO.add(off) as *mut u32).write_volatile(v) }
}

// ---------- CORB/RIRB: buffers estaticos no BSS (identity map
// VA==phys, mesmo modelo dos rings do nete1000). CORB: 256 x 4B =
// 1KB alinhado 1KB. RIRB: 256 x 8B = 2KB alinhado 1KB.
// (repr(align) so' em tipos — newtype struct c/ 1 campo.) ----------
#[repr(align(1024))]
struct CorbBuf([u32; 256]);
#[repr(align(1024))]
struct RirbBuf([u32; 512]);
static mut CORB: CorbBuf = CorbBuf([0; 256]);
static mut RIRB: RirbBuf = RirbBuf([0; 512]);
// CORBWP: "ultima entrada VALIDA" — o controlador processa as entradas
// RP+1..WP (RP=0 apos reset), entao a PRIMEIRA comando vai no indice 1
// (verificado em QEMU intel_hda_corb_run e bhyve hda_corb_run: ambos
// leem CORB[rp+1] primeiro; a entrada 0 nao e' usada).
static mut CORB_WP: u32 = 1;
// entradas de CORB em uso (capability do CORBSIZE; o buffer tem 256
// mas o hardware pode suportar menos — o WP wrapa neste valor)
static mut CORB_ENTRIES: u32 = 256;
static mut BUSY: u8 = 0; // spinlock simples (ops podem vir de syscalls)

// ---------- verbs (verificados: bhyve hda_reg.h + QEMU hda-codec.c) ----------
const VERB_GET_PARAMETER: u32 = 0xF00; // 12b, payload 8b
const VERB_GET_CONN_LIST: u32 = 0xF02; // 12b (ate 4 NIDs de 8b na resposta)
const VERB_SET_POWER_STATE: u32 = 0x705; // 12b, payload 8b (0 = D0)
const VERB_SET_CONV_STREAM_CHAN: u32 = 0x706; // 12b (stream<<4 | canal)
const VERB_SET_CONV_FMT: u32 = 0x2; // 4b, payload 16b (fase 2: PCM)
const VERB_GET_CONV_FMT: u32 = 0xA; // 4b, payload 16b (readback do formato)
const VERB_GET_CONV: u32 = 0xF06; // 12b (readback stream<<4 | canal)
// Stream descriptor de saida (offsets relativos, verificados em
// hdac_reg.h/QEMU): byte0 ctrl (bit0 SRST, bit1 RUN), byte2 (tag<<4),
// +0x04 SDLPIB, +0x08 SDCBL, +0x0C SDLVI(u16), +0x12 SDFMT(u16),
// +0x18 SDBDPL, +0x1C SDBDPU.
const SD_OFF: usize = 0x00;
const VERB_SET_PIN_WIDGET_CTRL: u32 = 0x707; // 12b (bit6 = out enable)
const VERB_SET_EAPD_BTLENABLE: u32 = 0x70C; // 12b (bit1=EAPD)
const VERB_SET_CONN_SELECT: u32 = 0x701; // 4b payload=index
const VERB_GET_CONFIG_DEFAULT: u32 = 0xF1C; // 12b
const VERB_GET_SUBSYSTEM_ID: u32 = 0xF20; // 12b
const VERB_GET_AMP_GAIN_MUTE: u32 = 0x00B; // 4b, payload 16b
const VERB_SET_AMP_GAIN_MUTE: u32 = 0x003; // 4b, payload 16b
const PIN_CTRL_OUT_ENABLE: u32 = 0x40;
// payload 16b do SET_AMP_GAIN_MUTE (QEMU AC_AMP_* == bhyve HDA_CMD_SET_*)
const AMP_SET_OUTPUT: u32 = 0x8000;
const AMP_SET_INPUT: u32 = 0x4000;
const AMP_SET_LEFT: u32 = 0x2000;
const AMP_SET_RIGHT: u32 = 0x1000;
const AMP_SET_MUTE: u32 = 0x0080;
const AMP_GAIN_MASK: u32 = 0x007F;

// ---------- parametros de widget (GET_PARAMETER) ----------
const PAR_VENDOR_ID: u32 = 0x00;
const PAR_NODE_COUNT: u32 = 0x04; // (start_nid << 16) | count — azalia
                                // COP_START_NID/COP_NSUBNODES, confirmado
const PAR_FCT_GRP_TYPE: u32 = 0x05; // 1 = audio function group (AFG)
const PAR_WCAP: u32 = 0x09; // tipo do widget em 23:20
const PAR_PIN_CAP: u32 = 0x0C;
const PAR_AMP_OUT_CAP: u32 = 0x12; // mute 31, stepsize 23:16, steps 15:8, offset 6:0
const WID_AUD_OUT: u32 = 0x0; // DAC (converter de saida)
const WID_AUD_IN: u32 = 0x1; // ADC
const WID_PIN: u32 = 0x4; // pin complex
const WCAP_OUT_AMP: u32 = 0x4; // bit 2 do WCAP

// config default do pin (bits, verificados): connectivity 31:30
// (0=jack, 1=none/integrado-desconectado, 2=fixed, 3=both), device
// 23:20 (0=line-out, 1=speaker, 2=HP-out, 8=line-in, 10=mic).
const DEFCFG_CONN_MASK: u32 = 3 << 30;
const DEFCFG_DEV_MASK: u32 = 0xF << 20;

/// Envia um verb via CORB e espera a resposta no RIRB (polling).
/// QEMU/bhyve processam o CORB de forma SINCRONA no write do CORBWP,
/// entao a resposta ja esta no RIRB quando rd16(R_RIRBWP) e lido de
/// novo; o timeout (2s em ticks de ~10ms) cobre hardware real lento.
unsafe fn hda_verb(cad: u32, nid: u32, verb: u32, payload: u32) -> u32 {
    // encoding verificado: 12b quando (verb & 0x700) == 0x700
    let entry = if (verb & 0x700) == 0x700 {
        (cad << 28) | ((nid & 0xFF) << 20) | ((verb & 0xFFF) << 8) | (payload & 0xFF)
    } else {
        (cad << 28) | ((nid & 0xFF) << 20) | ((verb & 0xF) << 16) | (payload & 0xFFFF)
    };
    // spinlock simples (ops podem ser chamadas por syscall de tarefas)
    let ts = pit_ticks();
    let mut busy_guard: u64 = 0;
    while BUSY != 0 {
        pause();
        busy_guard += 1;
        if pit_ticks().wrapping_sub(ts) > 100 || busy_guard > 4_000_000 {
            return 0;
        }
    }
    BUSY = 1;
    // LE o RIRBWP antes do CORBWP: controladores synchronous (QEMU/
    // bhyve processam o comando dentro do write do CORBWP) ja' terem
    // a resposta no RIRB quando lermos "old" — leria o valor novo e
    // esperaria uma mudanca' que nunca vem (timeout em todo verb).
    let old = rd16(R_RIRBWP) & 0xFF;
    let wp = CORB_WP;
    (core::ptr::addr_of_mut!(CORB.0) as *mut u32)
        .add(wp as usize)
        .write_volatile(entry);
    CORB_WP = (wp + 1) % CORB_ENTRIES;
    wr16(R_CORBWP, wp); // WP = indice da ultima entrada valida (a que
                        // acabamos de escrever; RP+1..WP e' o intervalo
                        // processado pelo controlador)
    // espera o write pointer do RIRB andar (resposta chegou)
    let t0 = pit_ticks();
    let mut now;
    let mut resp_guard: u64 = 0;
    loop {
        now = rd16(R_RIRBWP) & 0xFF;
        if now != old {
            break;
        }
        resp_guard += 1;
        if pit_ticks().wrapping_sub(t0) > 10 || resp_guard > 2_000_000 {
            // timeout (~100ms; QEMU/bhyve respondem sincrono): nao ha
            // codec neste cad. Limpa RIRBSTS.IRQ (W1C) para nao deixar
            // contagem velha travando o corb_run do proximo comando.
            wr8(R_RIRBSTS, 0x01);
            BUSY = 0;
            return 0;
        }
        pause();
    }
    // entrada RIRB (8B = 2 u32): dword+0 = payload; dword+4 =
    // cad|unsol<<4 (ignorado: sem respostas unsolicited — GCTL.UNSOL
    // fica desligado). Em punteiros u32: indice da entrada = now*2.
    let resp = (core::ptr::addr_of!(RIRB.0) as *const u32)
        .add((now as usize) * 2)
        .read_volatile();
    // limpa RIRBSTS.IRQ (W1C, wclear=0x05 no QEMU): zera o rirb_count
    // e destrava o corb_run para o proximo comando (polling).
    wr8(R_RIRBSTS, 0x01);
    BUSY = 0;
    resp
}

// ---------- estado dos dispositivos de saida ----------
#[derive(Clone, Copy)]
struct OutDev {
    dac_nid: u32,
    pin_nid: u32,
    // Caminho pin -> (intermediarios...) -> DAC. Ate 3 nos intermediarios;
    // path_len=0 significa conexao direta pin->DAC.
    path_nodes: [u32; 3], // NIDs dos nos intermediarios
    path_sel: [u32; 3],   // indice na conn list de cada intermediario -> proximo
    path_len: u32,
    pin_sel: u32, // indice na conn list do pin -> primeiro no (ou DAC se direto)
    numsteps: u32,
    pin_numsteps: u32,
    has_amp: bool,
    pin_has_amp: bool,
    name: [u8; 40],
    name_len: i32,
}
const ZERO_DEV: OutDev = OutDev {
    dac_nid: 0,
    pin_nid: 0,
    path_nodes: [0; 3],
    path_sel: [0; 3],
    path_len: 0,
    pin_sel: 0,
    numsteps: 0,
    pin_numsteps: 0,
    has_amp: false,
    pin_has_amp: false,
    name: [0; 40],
    name_len: 0,
};

#[derive(Clone, Copy)]
struct HdaCtrl {
    mmio: *mut u8,
    sd_base: usize,
    cad: u32,
    bus: u8, slot: u8, func: u8,
    ndevs: i32,
    devs: [OutDev; 4],
    stream_started: bool,
    dma_wp: usize,
}
const ZERO_CTRL: HdaCtrl = HdaCtrl {
    mmio: core::ptr::null_mut(), sd_base: 0x80, cad: 0,
    bus: 0, slot: 0, func: 0, ndevs: 0, devs: [ZERO_DEV; 4],
    stream_started: false, dma_wp: 0,
};
static mut CTRLS: [HdaCtrl; 2] = [ZERO_CTRL; 2];
static mut NCTRLS: i32 = 0;
static mut MAP_CTRL: [i32; 8] = [0; 8];
static mut MAP_DEV: [i32; 8] = [0; 8];
static mut NDEV_TOTAL: i32 = 0;
static mut CUR_CTRL: i32 = 0;
static mut CAD: u32 = 0;
static mut PROBED: bool = false;
// estado local espelhando o audio core (VOL=70, MUTED=false): as ops
// recebem os valores do core quando o usuario muda no menu de volume.
static mut VOL_PCT: i32 = 70;
static mut MUTED: bool = false;
static mut CUR_DEV: i32 = 0;
// Formato PCM atual (default 48kHz/16b/estereo). SDFMT calculado
// por encode_sdfmt; somente representacoes EXATAS sao aceitas.
static mut CUR_RATE: u32 = 48000;
static mut CUR_CH: u32 = 2;
static mut CUR_BITS: u32 = 16;
static mut CUR_SDFMT: u16 = 0x0011; // 48kHz/16b/2ch

/// Codifica (rate,channels,bits) no formato HDA SDFMT (16 bits).
/// bit14 BASE (0=48k,1=44.1k), bits13:11 MULT-1 (1..4), bits10:8 DIV-1 (1..8),
/// bits6:4 BITS (8=0,16=1,20=2,24=3,32=4), bits3:0 CHAN=canais-1.
/// Aceita apenas representacao EXATA (mult*base/div == rate). Senao None.
fn encode_sdfmt(rate: u32, channels: u32, bits: u32) -> Option<u16> {
    let bits_enc = match bits {
        8 => 0u16,
        16 => 1u16,
        20 => 2u16,
        24 => 3u16,
        32 => 4u16,
        _ => return None,
    };
    if channels < 1 || channels > 16 {
        return None;
    }
    // Tenta bases 48k e 44.1k; escolhe a primeira representacao EXATA.
    let bases: [(u32, u16); 2] = [(48000, 0), (44100, 1)];
    let mut bi = 0usize;
    while bi < bases.len() {
        let (base, base_bit) = bases[bi];
        let mut mult: u32 = 1;
        while mult <= 4 {
            let mut div: u32 = 1;
            while div <= 8 {
                // EXATA: mult*base deve ser divisivel por div e igual a rate
                let num = mult * base;
                if num % div == 0 && (num / div) == rate {
                    let val: u16 = (base_bit << 14)
                        | (((mult as u16) - 1) << 11)
                        | (((div as u16) - 1) << 8)
                        | (bits_enc << 4)
                        | ((channels as u16) - 1);
                    return Some(val);
                }
                div += 1;
            }
            mult += 1;
        }
        bi += 1;
    }
    None
}
// Buffer DMA ciclico de saida (256KB em 64 entradas BDL de 4KB) e a
// propia BDL (alinhada 128B). VA==phys no loader (identity map).
const DMA_ENTRIES: usize = 64;
const DMA_ENTRY_SIZE: usize = 4096;
#[repr(align(128))]
struct DmaBuf([u8; DMA_ENTRIES * DMA_ENTRY_SIZE]);
#[repr(align(128))]
struct BdlBuf([u32; DMA_ENTRIES * 4]);
static mut DMA_BUF: DmaBuf = DmaBuf([0; DMA_ENTRIES * DMA_ENTRY_SIZE]);
static mut BDL: BdlBuf = BdlBuf([0; DMA_ENTRIES * 4]);
static mut SD_BASE: usize = 0x80;
static mut STREAM_STARTED: bool = false;
static mut DMA_WP: usize = 0;

/// Aplica volume/mudo no DAC+pin do device atual (ctrl ativo).
unsafe fn apply_dev_cur() {
    let ci = CUR_CTRL as usize;
    if ci >= NCTRLS as usize {
        return;
    }
    let c = &mut CTRLS[ci];
    let di = CUR_DEV;
    if di < 0 || di >= c.ndevs {
        return;
    }
    let d = c.devs[di as usize];
    MMIO = c.mmio;
    CAD = c.cad;
    // DAC em D0
    if d.dac_nid != 0 {
        hda_verb(c.cad, d.dac_nid, VERB_SET_POWER_STATE, 0);
    }
    // Nos intermediarios (pin -> ... -> DAC): D0 + SET_CONN_SELECT para o proximo
    let mut k = 0u32;
    while k < d.path_len && k < 3 {
        let nid = d.path_nodes[k as usize];
        if nid != 0 {
            hda_verb(c.cad, nid, VERB_SET_POWER_STATE, 0);
            hda_verb(c.cad, nid, VERB_SET_CONN_SELECT, d.path_sel[k as usize]);
        }
        k += 1;
    }
    // Pin: D0, enable out/EAPD e seleciona o primeiro no (ou DAC se direto)
    if d.pin_nid != 0 {
        hda_verb(CAD, d.pin_nid, VERB_SET_POWER_STATE, 0);
        hda_verb(CAD, d.pin_nid, VERB_SET_PIN_WIDGET_CTRL, PIN_CTRL_OUT_ENABLE);
        hda_verb(CAD, d.pin_nid, VERB_SET_EAPD_BTLENABLE, 0x02);
        hda_verb(CAD, d.pin_nid, VERB_SET_CONN_SELECT, d.pin_sel);
    }
    if d.has_amp && d.numsteps > 0 {
        let gain = (((VOL_PCT as u32) * d.numsteps) / 100) & AMP_GAIN_MASK;
        let payload = AMP_SET_OUTPUT
            | AMP_SET_LEFT
            | AMP_SET_RIGHT
            | gain
            | if MUTED { AMP_SET_MUTE } else { 0 };
        hda_verb(c.cad, d.dac_nid, VERB_SET_AMP_GAIN_MUTE, payload);
    }
    if d.pin_has_amp && d.pin_numsteps > 0 {
        let gain = (((VOL_PCT as u32) * d.pin_numsteps) / 100) & AMP_GAIN_MASK;
        let payload = AMP_SET_OUTPUT
            | AMP_SET_LEFT
            | AMP_SET_RIGHT
            | gain
            | if MUTED { AMP_SET_MUTE } else { 0 };
        hda_verb(c.cad, d.pin_nid, VERB_SET_AMP_GAIN_MUTE, payload);
    }
    if !d.has_amp && !d.pin_has_amp {
        // sem amp no DAC/pin (ex.: ALC236): aplica o ganho nos intermediarios
        let mut k: u32 = 0;
        while k < d.path_len && k < 3 {
            let pn = d.path_nodes[k as usize];
            if pn != 0 {
                let acap = hda_verb(c.cad, pn, VERB_GET_PARAMETER, PAR_AMP_OUT_CAP);
                let ns = (acap >> 8) & 0x7F;
                if ns > 0 {
                    let gain = (((VOL_PCT as u32) * ns) / 100) & AMP_GAIN_MASK;
                    let payload = AMP_SET_OUTPUT
                        | AMP_SET_LEFT
                        | AMP_SET_RIGHT
                        | gain
                        | if MUTED { AMP_SET_MUTE } else { 0 };
                    hda_verb(c.cad, pn, VERB_SET_AMP_GAIN_MUTE, payload);
                }
            }
            k += 1;
        }
    }
}
unsafe fn stream_stop_ctrl(ci: usize) {
    if ci >= NCTRLS as usize { return; }
    let c = &mut CTRLS[ci];
    if !c.stream_started || c.mmio.is_null() { return; }
    MMIO = c.mmio;
    wr8(c.sd_base + SD_OFF, 0x00);
    c.stream_started = false;
}

/// Polling do bit SRST (bit0 do byte0 do SD_CTL) ate' alcancar o
/// estado pedido: want=1 confirma a ASsercao do reset (spec 4.3.3,
/// passo 2), want=0 confirma a SAIDA do reset ("ate limpar"). Guarda
/// DUPLA — contagem de pause e ticks do PIT (~100ms) — sem loop
/// infinito. Retorna false no timeout (o chamador decide seguir).
unsafe fn sd_srst_wait(sd: usize, want: u32) -> bool {
    let t0 = pit_ticks();
    let mut g: u64 = 0;
    loop {
        if rd8(sd + SD_OFF) & 0x01 == want {
            return true;
        }
        g += 1;
        if g > 2_000_000 || pit_ticks().wrapping_sub(t0) > 10 {
            return false;
        }
        pause();
    }
}

/// Sobe o stream de saida 0: formato CUR_SDFMT (default 48kHz/16b/estereo)
/// no DAC, BDL ciclica apontando o DMA_BUF e RUN no descriptor. So' marca
/// stream_started com o DAC configurado (readback) e o SD rodando
/// (RUN=1 e tag=1 no readback do controlador).
unsafe fn stream_init() {
    let ci = CUR_CTRL as usize;
    if ci >= NCTRLS as usize {
        return;
    }
    let c = &mut CTRLS[ci];
    if c.stream_started || CUR_DEV < 0 || CUR_DEV >= c.ndevs {
        return;
    }
    MMIO = c.mmio;
    CAD = c.cad;
    let dev = c.devs[CUR_DEV as usize];
    let dac = dev.dac_nid;
    if dac == 0 {
        return;
    } // sem DAC valido
    // D0 no DAC ANTES de configurar formato (o probe acorda o DAC, mas
    // o estado pode ter caido desde entao; converter em D3 ignora o
    // write de formato).
    hda_verb(c.cad, dac, VERB_SET_POWER_STATE, 0);
    // Nos intermediarios: D0 + SET_CONN_SELECT para o proximo no/DAC.
    let mut k = 0u32;
    while k < dev.path_len && k < 3 {
        let nid = dev.path_nodes[k as usize];
        if nid != 0 {
            hda_verb(c.cad, nid, VERB_SET_POWER_STATE, 0);
            hda_verb(c.cad, nid, VERB_SET_CONN_SELECT, dev.path_sel[k as usize]);
        }
        k += 1;
    }
    // Pin: D0 + seleciona o primeiro no (ou DAC se direto), mantendo out ligado.
    if dev.pin_nid != 0 {
        hda_verb(c.cad, dev.pin_nid, VERB_SET_POWER_STATE, 0);
        hda_verb(c.cad, dev.pin_nid, VERB_SET_PIN_WIDGET_CTRL, PIN_CTRL_OUT_ENABLE);
        hda_verb(c.cad, dev.pin_nid, VERB_SET_EAPD_BTLENABLE, 0x02);
        hda_verb(c.cad, dev.pin_nid, VERB_SET_CONN_SELECT, dev.pin_sel);
    }
    // SET_CONV_FMT com PROVA por readback: verb SET responde payload 0
    // tanto em sucesso quanto em timeout (QEMU hda-codec.c faz
    // hda_codec_response(hda, true, 0) nos dois casos), entao o retorno
    // 0 de hda_verb nao prova nada — o que prova e' o GET voltar igual
    // ao que foi escrito (timeout -> readback 0 -> mismatch -> aborta
    // SEM marcar stream_started).
    let fmt = CUR_SDFMT as u32;
    hda_verb(c.cad, dac, VERB_SET_CONV_FMT, fmt);
    let fmt_rb = hda_verb(c.cad, dac, VERB_GET_CONV_FMT, 0);
    if fmt_rb != fmt {
        log_msg(b"pcm: SET_CONV_FMT nao confirmado, readback=");
        log_hex(fmt_rb);
        log_msg(b"pcm: esperado=");
        log_hex(fmt);
        log_msg(b"pcm: stream abortado, stream_started nao marcado");
        return;
    }
    hda_verb(c.cad, dac, VERB_SET_CONV_STREAM_CHAN, 1 << 4);
    let conv_rb = hda_verb(c.cad, dac, VERB_GET_CONV, 0);
    if ((conv_rb >> 4) & 0xF) != 1 {
        log_msg(b"pcm: SET_CONV_STREAM_CHAN nao confirmado, readback=");
        log_hex(conv_rb);
        log_msg(b"pcm: stream abortado, stream_started nao marcado");
        return;
    }
    let bdlp = core::ptr::addr_of_mut!(BDL.0) as *mut u32;
    let base = core::ptr::addr_of_mut!(DMA_BUF.0) as *mut u8 as u64;
    let mut i = 0usize;
    while i < DMA_ENTRIES {
        let a = base + (i * DMA_ENTRY_SIZE) as u64;
        bdlp.add(i * 4).write_volatile(a as u32);
        bdlp.add(i * 4 + 1).write_volatile((a >> 32) as u32);
        bdlp.add(i * 4 + 2).write_volatile(DMA_ENTRY_SIZE as u32);
        bdlp.add(i * 4 + 3).write_volatile(0);
        i += 1;
    }
    clflush_range(bdlp as *const u8, DMA_ENTRIES * 16);
    let sd = CTRLS[ci].sd_base;
    wr8(sd + SD_OFF, 0x00); // RUN=0
    wr8(sd + SD_OFF, 0x01); // SRST
    // polling: espera o bit SRST ler 1 (reset aceito pelo controlador,
    // spec 4.3.3) — guarda dupla em sd_srst_wait, sem loop infinito.
    if !sd_srst_wait(sd, 1) {
        log_msg(b"pcm: SRST nao subiu (seguindo)");
    }
    sleep_ticks(1); // sleep curto minimo em reset (spec: >= alguns us)
    wr8(sd + SD_OFF, 0x00);
    // polling do bit SRST ate LIMPAR (readback 0 = reset do SD
    // completo) — substitui o sleep fixo; guarda por contagem de pause
    // e ticks; no timeout loga e segue (o gate RUN/tag abaixo decide).
    if !sd_srst_wait(sd, 0) {
        log_msg(b"pcm: SRST nao limpou (seguindo)");
    }
    wr32(sd + 0x18, bdlp as u32 as u32);
    wr32(sd + 0x1C, (bdlp as u64 >> 32) as u32);
    wr32(sd + 0x08, (DMA_ENTRIES * DMA_ENTRY_SIZE) as u32);
    wr16(sd + 0x0C, (DMA_ENTRIES - 1) as u32);
    wr16(sd + 0x12, CUR_SDFMT as u32); // SD_SDFMT: formato atual (default 48kHz/16b/2ch)
    // stream tag 1 no byte 2 do SD_CTL (bits 23:20), apos o SRST
    let ctl2 = rd8(sd + 0x02);
    wr8(sd + 0x02, (ctl2 & 0x0F) | (1 << 4));
    wr8(sd + SD_OFF, 0x02); // RUN
    // confirmacao apos RUN com polling: hardware real pode demorar a
    // refletir RUN=1 na leitura imediata; so' marca stream_started com
    // RUN=1 (byte0 bit1) e tag=1 (byte2 bits 7:4) no readback.
    let t0 = pit_ticks();
    let mut g: u64 = 0;
    let mut ctl0;
    let mut ctl2b;
    loop {
        ctl0 = rd8(sd + SD_OFF);
        ctl2b = rd8(sd + 0x02);
        if (ctl0 & 0x02) != 0 && ((ctl2b >> 4) & 0xF) == 1 {
            break;
        }
        g += 1;
        if g > 2_000_000 || pit_ticks().wrapping_sub(t0) > 10 {
            wr8(sd + SD_OFF, 0x00); // nao deixa DMA orfao rodando sem stream_started
            log_msg(b"pcm: RUN/tag nao confirmados ctl0=");
            log_hex(ctl0);
            log_msg(b"pcm: ctl2=");
            log_hex(ctl2b);
            return;
        }
        pause();
    }
    CTRLS[ci].stream_started = true;
    CTRLS[ci].dma_wp = 0;
    log_msg(b"pcm: stream de saida iniciado SD_CTL2=");
    log_hex(rd8(sd + 0x02));
    log_msg(b"pcm: SDFMT=");
    log_hex(rd16(sd + 0x12));
}

/// Copia amostras PCM para o buffer DMA ciclico (escreve na posicao
/// de escrita, wrapando; pode sobrescrever o que o DMA ainda nao leu
/// — o chamador dosifica pelo ritmo de reproducao).
unsafe extern "C" fn op_write(ptr: *const u8, len: i32) -> i32 {
    if ptr.is_null() || len <= 0 || NDEV_TOTAL == 0 { return 0; }
    stream_init();
    let ci = CUR_CTRL as usize;
    if ci >= NCTRLS as usize || !CTRLS[ci].stream_started { return 0; }
    let total = DMA_ENTRIES * DMA_ENTRY_SIZE;
    let mut done = 0usize;
    let dst0 = core::ptr::addr_of_mut!(DMA_BUF.0) as *mut u8;
    while done < len as usize {
        let off = CTRLS[ci].dma_wp % total;
        let chunk = (total - off).min(len as usize - done);
        let mut k = 0usize;
        while k < chunk { dst0.add(off + k).write_volatile(*ptr.add(done + k)); k += 1; }
        clflush_range(dst0.add(off) as *const u8, chunk);
        CTRLS[ci].dma_wp = CTRLS[ci].dma_wp + chunk;
        done += chunk;
    }
    len
}

// ---------- ops exportadas ao audio core (tabela de 5 usize) ----------
unsafe extern "C" fn op_init(_arg: i32) -> i32 { NDEV_TOTAL }
unsafe extern "C" fn op_set_volume(v: i32) -> i32 {
    VOL_PCT = if v < 0 { 0 } else if v > 100 { 100 } else { v };
    apply_dev_cur();
    0
}
unsafe extern "C" fn op_set_mute(m: i32) -> i32 {
    MUTED = m != 0;
    apply_dev_cur();
    0
}
unsafe extern "C" fn op_set_device(d: i32) -> i32 {
    if d < 0 || d >= NDEV_TOTAL { return 0; }
    let new_ci = MAP_CTRL[d as usize];
    let new_di = MAP_DEV[d as usize];
    if new_ci < 0 || new_ci >= NCTRLS { return 0; }
    if new_ci != CUR_CTRL {
        stream_stop_ctrl(CUR_CTRL as usize);
        let b = CTRLS[new_ci as usize].bus; let s = CTRLS[new_ci as usize].slot; let f = CTRLS[new_ci as usize].func;
        let _ = hda_ctrl_init_idx(new_ci as usize, b, s, f);
    }
    CUR_CTRL = new_ci; CUR_DEV = new_di;
    MMIO = CTRLS[CUR_CTRL as usize].mmio; CAD = CTRLS[CUR_CTRL as usize].cad;
    apply_dev_cur();
    0
}
// Tabela de ops preenchida em runtime (fn->usize nao e' permitido em
// const eval; mesmo padrao do nete1000 que preenche NetExports no
// module_entry).
unsafe extern "C" fn op_stop(_arg: i32) -> i32 {
    stream_stop_ctrl(CUR_CTRL as usize);
    0
}

/// op[6]: set_format(rate,channels,bits) -> 0 ok / -1 invalido.
/// Aceita apenas representacao EXATA no SDFMT HDA; senao -1 sem mudar estado.
/// Se o stream ja estava rodando, para para reaplicar no proximo write.
unsafe extern "C" fn op_set_format(rate: i32, channels: i32, bits: i32) -> i32 {
    if rate <= 0 || channels <= 0 || bits <= 0 {
        return -1;
    }
    let r = rate as u32;
    let ch = channels as u32;
    let b = bits as u32;
    let fmt = match encode_sdfmt(r, ch, b) {
        Some(v) => v,
        None => return -1,
    };
    // So muda estado apos validar representacao exata.
    CUR_RATE = r;
    CUR_CH = ch;
    CUR_BITS = b;
    CUR_SDFMT = fmt;
    // Se ja estava tocando, para para que stream_init reconfigure com o novo formato.
    if CUR_CTRL >= 0 && (CUR_CTRL as usize) < (NCTRLS as usize) {
        stream_stop_ctrl(CUR_CTRL as usize);
    }
    0
}
static mut OPS_TABLE: [usize; 7] = [0; 7];

// ---------- reconhecimento ----------
/// Le uma entrada da conn list (short form). payload=offset de indice; 4 NIDs por read.
/// Mascara 0x7F; bit7 indica range (nao suportado aqui) -> 0. Para em 0.
unsafe fn conn_list_nid(cad: u32, nid: u32, idx: u32) -> u32 {
    let off = (idx / 4) * 4;
    let cl = hda_verb(cad, nid, VERB_GET_CONN_LIST, off);
    let byte = (cl >> ((idx % 4) * 8)) & 0xFF;
    if byte & 0x80 != 0 {
        // range/long form: nao suportado; trata como fim
        return 0;
    }
    byte & 0x7F
}

/// DFS limitada para achar caminho pin/.../DAC.
/// `node` e' o no atual cuja conn list sera varrida.
/// `remaining_intermediates` limita quantos nos intermediarios ainda podem ser inseridos.
/// `path_pos` e' a quantidade de intermediarios ja preenchidos.
/// Retorna Some((dac_nid, idx_in_node)) onde idx_in_node e' o indice na conn list de `node`
/// que leva ao proximo passo do caminho; preenche path_nodes/path_sel para os intermediarios.
unsafe fn dfs_find_dac(
    cad: u32,
    node: u32,
    remaining_intermediates: i32,
    path_nodes: &mut [u32; 3],
    path_sel: &mut [u32; 3],
    path_pos: usize,
    pin_nid: u32,
) -> Option<(u32, u32)> {
    let mut idx: u32 = 0;
    while idx < 16 {
        let cand = conn_list_nid(cad, node, idx);
        if cand == 0 {
            break;
        }
        // evita ciclos simples (pin ou nos ja no caminho)
        let mut seen = cand == pin_nid || cand == node;
        let mut s: usize = 0;
        while s < path_pos {
            if path_nodes[s] == cand {
                seen = true;
                break;
            }
            s += 1;
        }
        if !seen {
            let wcap = hda_verb(cad, cand, VERB_GET_PARAMETER, PAR_WCAP);
            let wtype = (wcap >> 20) & 0xF;
            if wtype == WID_AUD_OUT {
                return Some((cand, idx));
            }
            // intermediario aceitavel: mixer (2) ou selector (3) apenas;
            // pin como intermediario ligaria um segundo pin indevidamente
            if remaining_intermediates > 0
                && (wtype == 2 || wtype == 3)
                && path_pos < 3
            {
                path_nodes[path_pos] = cand;
                if let Some((dac, next_idx)) = dfs_find_dac(
                    cad,
                    cand,
                    remaining_intermediates - 1,
                    path_nodes,
                    path_sel,
                    path_pos + 1,
                    pin_nid,
                ) {
                    path_sel[path_pos] = next_idx;
                    return Some((dac, idx));
                }
                path_nodes[path_pos] = 0;
                path_sel[path_pos] = 0;
            }
        }
        idx += 1;
    }
    None
}

/// Percorre codecs (cad 0..15), enumera widgets e registra no audio
/// core cada pin de saida (speaker/line-out/HP) com caminho ate' um
/// DAC com amp. Retorna quantos dispositivos reconheceu.
unsafe fn hda_probe_ctrl(ci: usize) -> i32 {
    MMIO = CTRLS[ci].mmio;
    PROBED = true;
    // (sem estado global NDEVS)
    let mut added = 0i32;
    // STATESTS: hardware real seta 1 bit por codec presente (o azalia
    // o usa para acha-los); o QEMU nao seta (sempre 0) -> fallback:
    // scan cego dos 16 cad (cada ausente paga so' o timeout curto).
    let sts = rd16(R_STATESTS);
    log_msg(b"STATESTS=");
    log_hex(sts);
    for cad in 0..16u32 {
        // STATESTS limpo normalmente pula; cad 0 e 3 sao sempre testados
        // (HDMI Intel esperado no cad 0, vendor 80862807; cad 3 e fallback
        // barato de ~1 timeout quando ausente).
        if sts != 0 && (sts >> cad) & 1 == 0 && !(cad == 0 || cad == 3) {
            continue;
        }
        // codec presente? vendor id != 0 (root node, param 0)
        let vid = hda_verb(cad, 0, VERB_GET_PARAMETER, PAR_VENDOR_ID);
        if vid == 0 {
            if cad == 3 || (sts >> cad) & 1 == 1 {
                log_msg(b"probe: cad sem resposta cad=");
                log_hex(cad);
            }
            continue;
        }
        CAD = cad;
        CTRLS[ci].cad = cad;
        log_msg(b"codec encontrado, vendor=");
        log_hex(vid);
        let subsys = hda_verb(cad, 0, VERB_GET_SUBSYSTEM_ID, 0);
        log_msg(b"subsys=");
        log_hex(subsys);
        let nc = hda_verb(cad, 0, VERB_GET_PARAMETER, PAR_NODE_COUNT);
        // Encoding verificado (azalia COP_START_NID=(x>>16)&0xFF,
        // COP_NSUBNODES=x&0xFF; QEMU duplex 0x00020004 = start 2,
        // 4 widgets): root conta FUNCTION GROUPS; dentro de cada AFG
        // (tipo 1) o mesmo parametro conta os WIDGETS. (Ler o root como
        // widgets foi o bug que deixava o pin de saida invisivel.)
        let fg_start = (nc >> 16) & 0xFF;
        let fg_count = (nc & 0xFF).min(16);
        let mut fg = fg_start;
        while fg < fg_start + fg_count {
            let ftype = hda_verb(cad, fg, VERB_GET_PARAMETER, PAR_FCT_GRP_TYPE);
            if (ftype & 0xFF) != 1 {
                fg += 1;
                continue; // so' audio function group interessa
            }
            // Haswell: reissue vendor verbs BEFORE the AFG D0 (intelhdmi.c:
            // "Haswell needs to re-issue the vendor-specific verbs before
            // turning to D0. Otherwise you may get severe h/w communication
            // errors."). Vendor NID 0x08 for MODEL_HSW (80862807..280b);
            // bit EN_ALL_PIN_CVTS=0x01 enables the 2nd & 3rd pins and
            // converters. Idempotent (GET first, SET only if bit unset),
            // mirroring intel_haswell_enable_all_pins().
            if vid == 0x8086_2807 || vid == 0x8086_2808 || vid == 0x8086_2809
                || vid == 0x8086_280a || vid == 0x8086_280b
            {
                const VENDOR_NID: u32 = 0x08;
                const GET_VENDOR_VERB: u32 = 0xF81;
                const SET_VENDOR_VERB: u32 = 0x781;
                const EN_ALL_PIN_CVTS: u32 = 0x01;
                let vp = hda_verb(cad, VENDOR_NID, GET_VENDOR_VERB, 0);
                if (vp & EN_ALL_PIN_CVTS) == 0 {
                    hda_verb(cad, VENDOR_NID, SET_VENDOR_VERB, vp | EN_ALL_PIN_CVTS);
                }
            }
            hda_verb(cad, fg, VERB_SET_POWER_STATE, 0); // D0 (azalia)
            let wnc = hda_verb(cad, fg, VERB_GET_PARAMETER, PAR_NODE_COUNT);
            let start = (wnc >> 16) & 0xFF;
            let count = (wnc & 0xFF).min(64);
            let mut nid = start;
            while nid < start + count {
            let wcap = hda_verb(cad, nid, VERB_GET_PARAMETER, PAR_WCAP);
            let wtype = (wcap >> 20) & 0xF;
            if wtype == WID_PIN {
                let cfg = hda_verb(cad, nid, VERB_GET_CONFIG_DEFAULT, 0);
                let conn = (cfg & DEFCFG_CONN_MASK) >> 30;
                let dev = (cfg & DEFCFG_DEV_MASK) >> 20;
                // pin de saida: line-out/speaker/HP e tambem HDMI/DP (digitais)
                let is_analog = dev == 0 || dev == 1 || dev == 2;
                let is_digital = dev == 3 || dev == 4 || dev == 5 || dev == 6;
                if conn != 1 && (is_analog || is_digital) && added < 4 {
                    // DFS limitada (profundidade <= 4 saltos): pin -> ... -> DAC
                    let mut path_nodes: [u32; 3] = [0; 3];
                    let mut path_sel: [u32; 3] = [0; 3];
                    let mut dac_nid: u32 = 0;
                    let mut pin_sel: u32 = 0;
                    let mut path_len: u32 = 0;
                    if let Some((found_dac, sel0)) = dfs_find_dac(
                        cad,
                        nid,
                        3, // ate 3 intermediarios
                        &mut path_nodes,
                        &mut path_sel,
                        0,
                        nid,
                    ) {
                        dac_nid = found_dac;
                        pin_sel = sel0;
                        // conta intermediarios preenchidos
                        let mut k: usize = 0;
                        while k < 3 {
                            if path_nodes[k] == 0 {
                                break;
                            }
                            k += 1;
                        }
                        path_len = k as u32;
                    } else {
                        // diagnostico: sem caminho para DAC
                        let cl = hda_verb(cad, nid, VERB_GET_CONN_LIST, 0);
                        let first = cl & 0x7F;
                        let ccap = if first != 0 {
                            hda_verb(cad, first, VERB_GET_PARAMETER, PAR_WCAP)
                        } else {
                            0
                        };
                        let ctype = (ccap >> 20) & 0xF;
                        log_msg(b"probe: pin sem DAC nid=");
                        log_hex(nid);
                        log_msg(b"probe: dev|conn|ctype|first=");
                        log_hex((dev << 24) | (conn << 16) | (ctype << 8) | first);
                    }
                    // caminho util: DAC (converter de saida)
                    if dac_nid != 0 {
                        let ccap = hda_verb(cad, dac_nid, VERB_GET_PARAMETER, PAR_WCAP);
                        let ctype = (ccap >> 20) & 0xF;
                        if ctype == WID_AUD_OUT {
                            let acap = hda_verb(cad, dac_nid, VERB_GET_PARAMETER, PAR_AMP_OUT_CAP);
                            let numsteps = (acap >> 8) & 0x7F;
                            // power D0 (DAC + intermediarios + pin) e saida do pin ligada
                            hda_verb(cad, dac_nid, VERB_SET_POWER_STATE, 0);
                            let mut pi: u32 = 0;
                            while pi < path_len && pi < 3 {
                                let pn = path_nodes[pi as usize];
                                if pn != 0 {
                                    hda_verb(cad, pn, VERB_SET_POWER_STATE, 0);
                                    hda_verb(cad, pn, VERB_SET_CONN_SELECT, path_sel[pi as usize]);
                                }
                                pi += 1;
                            }
                            hda_verb(cad, nid, VERB_SET_POWER_STATE, 0);
                            hda_verb(cad, nid, VERB_SET_PIN_WIDGET_CTRL, PIN_CTRL_OUT_ENABLE);
                            hda_verb(cad, nid, VERB_SET_EAPD_BTLENABLE, 0x02);
                            hda_verb(cad, nid, VERB_SET_CONN_SELECT, pin_sel);
                            let pin_wcap = wcap;
                            let pin_acap = hda_verb(cad, nid, VERB_GET_PARAMETER, PAR_AMP_OUT_CAP);
                            let pin_numsteps = (pin_acap >> 8) & 0x7F;
                            let pin_has_amp = (pin_wcap & WCAP_OUT_AMP) != 0 && pin_numsteps > 0;
                            // Nome real do dispositivo: codec (vendor/device)
                            // + funcao/local do pin (default config), ex.
                            // "Realtek ALC235 - Alto-falante interno".
                            let loc = (cfg >> 24) & 0x3F;
                            let mut nmbuf = [0u8; 40];
                            let mut nlen = 0usize;
                            let codec_label: &[u8] = match vid {
                                0x10EC_0235 => b"Realtek ALC235",
                                0x10EC_0255 => b"Realtek ALC255",
                                0x10EC_0275 => b"Realtek ALC275",
                                0x10EC_0298 => b"Realtek ALC298",
                                0x10EC_0888 => b"Realtek ALC888",
                                0x10EC_0899 => b"Realtek ALC899",
                                _ if (vid >> 16) == 0x8086 => b"Intel HDMI/DP",
                                _ if (vid >> 16) == 0x10EC => b"Realtek HD Audio",
                                _ => b"HD Audio",
                            };
                            let mut bi = 0usize;
                            while bi < codec_label.len() && nlen < 39 {
                                nmbuf[nlen] = codec_label[bi];
                                nlen += 1;
                                bi += 1;
                            }
                            let pin_label: &[u8] = match dev {
                                1 => {
                                    if loc == 0 { b"Alto-falante interno" as &[u8] } else { b"Alto-falante" }
                                }
                                2 => {
                                    if loc == 2 { b"Fone frontal" as &[u8] } else { b"Fone de ouvido" }
                                }
                                3 | 4 | 5 | 6 => b"",
                                0 => match loc {
                                    1 => b"Saida traseira" as &[u8],
                                    2 => b"Saida frontal" as &[u8],
                                    _ => b"Saida de linha" as &[u8],
                                },
                                _ => b"Saida de linha",
                            };
                            if !pin_label.is_empty() {
                                for sep in b" - " {
                                    if nlen < 39 { nmbuf[nlen] = *sep; nlen += 1; }
                                }
                                let mut bi = 0usize;
                                while bi < pin_label.len() && nlen < 39 {
                                    nmbuf[nlen] = pin_label[bi];
                                    nlen += 1;
                                    bi += 1;
                                }
                            }
                            let nm: &[u8] = &nmbuf[..(nlen + 1).min(40)];
                            let d = &mut CTRLS[ci].devs[added as usize];
                            d.dac_nid = dac_nid;
                            d.pin_nid = nid;
                            d.path_nodes = path_nodes;
                            d.path_sel = path_sel;
                            d.path_len = path_len;
                            d.pin_sel = pin_sel;
                            d.numsteps = numsteps;
                            d.pin_numsteps = pin_numsteps;
                            d.has_amp = numsteps > 0;
                            d.pin_has_amp = pin_has_amp;
                            // nome: copia + zera o resto (re-probe limpo)
                            let mut i = 0usize;
                            while i < 40 {
                                (*d).name[i] = if i < nm.len() { nm[i] } else { 0 };
                                i += 1;
                            }
                            (*d).name_len = (nm.len() - 1) as i32;
                            let gi = NDEV_TOTAL;
                            if gi < 8 {
                                MAP_CTRL[gi as usize] = ci as i32;
                                MAP_DEV[gi as usize] = added;
                                let addfn: unsafe extern "C" fn(*const u8, i32) -> i32 =
                                    core::mem::transmute(api().audio_add_device);
                                addfn(nm.as_ptr(), (nm.len() - 1) as i32);
                                NDEV_TOTAL += 1;
                            }
                            added += 1;
                            CTRLS[ci].ndevs = added;
                        }
                    }
                }
            }
                nid += 1;
            }
            fg += 1;
        }
    }
    if added > 0 { CTRLS[ci].ndevs = added; }
    added
}

// ---------- init do controlador ----------
unsafe fn hda_ctrl_init_idx(ci: usize, bus: u8, slot: u8, func: u8) -> i32 {
    // PCI: Memory Space + Bus Master
    let cmd = pci_rd(bus, slot, func, 0x04);
    pci_wr(bus, slot, func, 0x04, cmd | 0x06);
    let bar0 = pci_rd(bus, slot, func, 0x10) & !0xFu32;
    if bar0 == 0 {
        log_msg(b"BAR0 invalido");
        return -1;
    }
    // QEMU intel-hda: container de BAR0 = 0x4000 (mmio 0x2000 + alias)
    let mmio = k_mmio_map(bar0 as u64, 0x4000);
    if mmio.is_null() { log_msg(b"mmio_map falhou"); return -1; }
    CTRLS[ci].mmio = mmio;
    CTRLS[ci].bus = bus; CTRLS[ci].slot = slot; CTRLS[ci].func = func;
    MMIO = mmio;
    let gcap = rd16(R_GCAP);
    CTRLS[ci].sd_base = 0x80 + (((gcap >> 8) & 0xF) as usize) * 0x20;
    log_msg(b"GCAP=");
    log_hex(gcap);
    // Reset do controlador (azalia/spec 4.2.2): CRST=0, poll do
    // readback, ~1ms, CRST=1, poll do readback, ~1ms. UNSOL desligado
    // (so' respostas solicitadas).
    wr32(R_GCTL, 0);
    {
        let t0 = pit_ticks();
        loop {
            if rd32(R_GCTL) & GCTL_CRST == 0 {
                break;
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                log_msg(b"reset falhou: CRST nao caiu");
                return -1;
            }
            pause();
        }
    }
    sleep_ticks(1); // ~10ms (spec: >= 1ms)
    wr32(R_GCTL, GCTL_CRST);
    {
        let t0 = pit_ticks();
        loop {
            if rd32(R_GCTL) & GCTL_CRST != 0 {
                break;
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                log_msg(b"reset falhou: CRST nao subiu");
                return -1;
            }
            pause();
        }
    }
    sleep_ticks(1);
    // zera + limpa cache dos rings (DMA le da RAM)
    let cbase = core::ptr::addr_of_mut!(CORB.0) as *mut u32;
    let mut i = 0usize;
    while i < 256 {
        cbase.add(i).write_volatile(0);
        i += 1;
    }
    let rbase = core::ptr::addr_of_mut!(RIRB.0) as *mut u32;
    i = 0;
    while i < 512 {
        rbase.add(i).write_volatile(0);
        i += 1;
    }
    clflush_range(cbase as *const u8, 1024);
    clflush_range(rbase as *const u8, 2048);
    // CORB: base (1KB aligned). Tamanho pela capability (bit6=256,
    // bit5=16, bit4=2 — o buffer tem 256 entradas; se o hardware
    // suportar menos, o WP wrapa em CORB_ENTRIES). Reset do CORBRP com
    // handshake (bit15 + confirmacao do readback): o BIOS/firmware pode
    // ter deixado o ponteiro em posicao arbitraria (sequencia azalia).
    let cphys = cbase as u64;
    wr32(R_CORBLBASE, cphys as u32);
    wr32(R_CORBUBASE, (cphys >> 32) as u32);
    let csz = rd8(R_CORBSIZE);
    let entries = if csz & 0x40 != 0 {
        256u32
    } else if csz & 0x20 != 0 {
        16
    } else {
        2
    };
    let sel = match entries {
        256 => 2u32,
        16 => 1,
        _ => 0,
    };
    wr8(R_CORBSIZE, (csz & !3) | sel);
    CORB_ENTRIES = entries;
    let corbrp = rd16(R_CORBRP);
    wr16(R_CORBRP, corbrp | 0x8000);
    wr16(R_CORBRP, corbrp & !0x8000);
    {
        let t0 = pit_ticks();
        loop {
            if rd16(R_CORBRP) & 0x8000 == 0 {
                break;
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                log_msg(b"CORBRP reset falhou");
                return -1;
            }
            pause();
        }
    }
    wr16(R_CORBWP, 0); // limpa o write pointer
    wr8(R_CORBCTL, rd8(R_CORBCTL) | 0x02); // RUN (RMW, como azalia)
    // RIRB: base (1KB aligned), tamanho pela capability. Reset do
    // RIRBWP (bit15; o registro le sempre 0). RINTCNT=1 + IRQ
    // habilitado — EXATAMENTE a config do azalia em hardware real e
    // necessaria no QEMU: sem isto o corb_run bloqueia quando
    // rirb_count==RINTCNT (default 0 bloqueia para sempre — nenhuma
    // resposta sai). Com RINTCNT=1 cada resposta marca RIRBSTS.IRQ e
    // o driver limpa (W1C), zerando o rirb_count — polling, sem IRQ.
    let rphys = rbase as u64;
    wr32(R_RIRBLBASE, rphys as u32);
    wr32(R_RIRBUBASE, (rphys >> 32) as u32);
    let rsz = rd8(R_RIRBSIZE);
    let rentries = if rsz & 0x40 != 0 {
        256u32
    } else if rsz & 0x20 != 0 {
        16
    } else {
        2
    };
    let rsel = match rentries {
        256 => 2u32,
        16 => 1,
        _ => 0,
    };
    wr8(R_RIRBSIZE, (rsz & !3) | rsel);
    wr16(R_RIRBWP, 0x8000); // reset do write pointer (bit15)
    wr16(R_RINTCNT, 1);
    wr8(R_RIRBCTL, (rd8(R_RIRBCTL) & !0x03) | 0x03); // DMAEN | IRQ_EN (RMW)
    {
        let t0 = pit_ticks();
        loop {
            if rd8(R_RIRBCTL) & 0x02 != 0 {
                break;
            }
            if pit_ticks().wrapping_sub(t0) > 50 {
                log_msg(b"RIRB nao ligou (DMAEN)");
                return -1;
            }
            pause();
        }
    }
    CORB_WP = 1; // primeiro comando no indice 1 (semantica RP+1..WP)
    log_msg(b"controlador ok");
    0
}

/// Registra as ops no audio core. Chamado SO' apos reconhecer um
/// dispositivo: os dois drivers de audio (.drv) sao sempre carregados
/// juntos e o ultimo registro vence no core — registrar sem device
/// (hardware ausente) roubaria as ops de quem reconheceu (ex.: HDA
/// inerte sobrescrevendo o AC'97 numa maquina so-AC'97).
unsafe fn register_ops() -> i32 {
    OPS_TABLE[0] = op_init as usize;
    OPS_TABLE[1] = op_set_volume as usize;
    OPS_TABLE[2] = op_set_mute as usize;
    OPS_TABLE[3] = op_set_device as usize;
    OPS_TABLE[4] = op_write as usize;
    OPS_TABLE[5] = op_stop as usize;
    OPS_TABLE[6] = op_set_format as usize;
    let reg: unsafe extern "C" fn(*const usize) -> i32 =
        core::mem::transmute(api().audio_register);
    let rc = reg(core::ptr::addr_of!(OPS_TABLE).cast::<usize>());
    if rc == 0 {
        log_msg(b"ops registradas no audio core");
    }
    rc
}

// ---------- contrato attic ----------
#[no_mangle]
pub extern "C" fn module_entry(api_in: *const KernelApi) -> i32 {
    unsafe {
        if api_in.is_null() { return -1; }
        KAPI = api_in;
        for bus in 0..8u8 {
            for slot in 0..32u8 {
                for func in 0..8u8 {
                    let ven = pci_rd(bus, slot, func, 0x00);
                    if ven == 0xFFFF { continue; }
                    let cls = pci_rd(bus, slot, func, 0x08);
                    if (cls >> 24) & 0xFF != 0x04 || (cls >> 16) & 0xFF != 0x03 { continue; }
                    if NCTRLS >= 2 { continue; }
                    let ci = NCTRLS as usize;
                    log_msg(b"controlador HDA encontrado, iniciando");
                    CTRLS[ci].bus = bus; CTRLS[ci].slot = slot; CTRLS[ci].func = func;
                    if hda_ctrl_init_idx(ci, bus, slot, func) == 0 {
                        let n = hda_probe_ctrl(ci);
                        if n > 0 {
                            log_msg(b"saida de audio reconhecida");
                            NCTRLS += 1;
                            // continua scan para reconhecer outros HDAs (ex.: HDMI + PCH)
                        } else {
                            log_msg(b"sem saida util neste HDA, tentando proximo");
                            CTRLS[ci] = ZERO_CTRL;
                        }
                    } else {
                        log_msg(b"ctrl_init falhou");
                    }
                }
            }
        }
        if NDEV_TOTAL > 0 {
            CUR_CTRL = MAP_CTRL[0];
            CUR_DEV = MAP_DEV[0];
            MMIO = CTRLS[CUR_CTRL as usize].mmio;
            CAD = CTRLS[CUR_CTRL as usize].cad;
            apply_dev_cur();
            register_ops();
            log_msg(b"HDA: dispositivos registrados (multi-controlador)");
        } else {
            log_msg(b"nenhum controlador HDA (class 04 sub 03)");
        }
        0
    }
}