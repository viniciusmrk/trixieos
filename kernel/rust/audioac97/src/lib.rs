//! audioac97.drv — driver de audio AC'97 (Intel ICH AC97) do TrixieOS.
//!
//! Milestone 1: RECONHECIMENTO + VOLUME/MUTE (sem streaming PCM ainda —
//! o dispositivo aparece no menu de volume e os registradores do mixer
//! do codec refletem volume/mudo; PCM/BDL vem na fase 2).
//!
//! Referencia VERIFICADA em fontes primarias:
//!   - Linux sound/pci/intel8x0.c: GLOB_CNT 0x2c (ICH_AC97COLD bit1,
//!     ICH_AC97WARM bit2, ICH_ACLINK bit3), GLOB_STA 0x30 (ICH_PCR
//!     primary codec ready bit8), ACC_SEMA 0x34 (ICH_CAS bit0) —
//!     cold reset (limpa COLD, seta COLD) + poll PCR; espera do
//!     semaforo antes de acessar o codec.
//!   - QEMU hw/audio/ac97.c/.h: BAR0 = NAM (I/O 1024B, registradores
//!     do codec indexados por word), BAR1 = NABM (I/O 256B). Codec
//!     emulado Sigmatel: vendor 8384:7600. Master Volume 0x02, PCM
//!     Out Volume 0x18, Powerdown 0x26, Vendor ID 0x7C/0x7E.
//!   - Formato de volume AC'97: bit15 = mute, 5 bits/canal de
//!     ATENUACAO (0 = ganho maximo +12dB ... 31 = -34.5dB).
//!
//! Contrato .drv: identico ao nete1000/audiohda. Registra no audio
//! core via KernelApi (audio_register/audio_add_device, ABI 3+; o
//! acesso por portas I/O vem do ABI 4 — pio_in/pio_out no FIM da
//! tabela, append-only).

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nostack)) }
    }
}

// KernelApi: copia exata do kernel (module.rs), campo novo no fim.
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
    pub abi_version: usize,
    pub audio_register: usize,
    pub audio_add_device: usize,
    pub pio_in: usize,
    pub pio_out: usize,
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
fn pit_ticks() -> u64 {
    unsafe {
        let fc: unsafe extern "C" fn() -> u64 = core::mem::transmute(api().pit_ticks);
        fc()
    }
}
fn pio_in(port: u32, size: u32) -> u32 {
    unsafe {
        let f: unsafe extern "C" fn(u32, u32) -> u32 =
            core::mem::transmute(api().pio_in);
        f(port, size)
    }
}
fn pio_out(port: u32, size: u32, val: u32) {
    unsafe {
        let f: unsafe extern "C" fn(u32, u32, u32) =
            core::mem::transmute(api().pio_out);
        f(port, size, val)
    }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}
fn sleep_ticks(n: u64) {
    let t0 = pit_ticks();
    while pit_ticks().wrapping_sub(t0) < n {
        pause();
    }
}

/// Log atomico de escrita unica: "[KLOG] AC97: <msg>".
fn log_msg(msg: &[u8]) {
    let mut b = [0u8; 96];
    let mut n = 0usize;
    let pre = b"[KLOG] AC97: ";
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

// ---------- registradores (verificados) ----------
const NABM_GLOB_CNT: u32 = 0x2C; // dword: bit1 COLD, bit2 WARM, bit3 ACLINK-off
const NABM_GLOB_STA: u32 = 0x30; // dword: bit8 PCR (codec primario pronto)
const NABM_ACC_SEMA: u32 = 0x34; // byte: bit0 CAS (semaforo de acesso ao codec)
const GC_COLD: u32 = 1 << 1;
const GC_ACLINK_OFF: u32 = 1 << 3;
const GS_PCR: u32 = 1 << 8;
const REG_MASTER_VOL: u32 = 0x02;
const REG_PCM_OUT_VOL: u32 = 0x18;
const REG_POWERDOWN: u32 = 0x26;
const REG_VENDOR1: u32 = 0x7C;
const REG_VENDOR2: u32 = 0x7E;

static mut NAM_BASE: u32 = 0;
static mut NABM_BASE: u32 = 0;
static mut READY: bool = false;
static mut PROBED: bool = false;
static mut VOL_PCT: i32 = 70;
static mut MUTED: bool = false;

/// Espera o semaforo de acesso ao codec liberar (CAS=0). No timeout
/// prossegue mesmo assim (o Linux faz o mesmo: acesso a registrador
/// inexistente nao libera o semaforo, mas o codec responde).
unsafe fn wait_sema() {
    let t0 = pit_ticks();
    loop {
        if pio_in(NABM_BASE + NABM_ACC_SEMA, 1) & 1 == 0 {
            return;
        }
        if pit_ticks().wrapping_sub(t0) > 50 {
            return;
        }
        pause();
    }
}
unsafe fn nam_rd(reg: u32) -> u32 {
    wait_sema();
    pio_in(NAM_BASE + reg, 2)
}
unsafe fn nam_wr(reg: u32, val: u32) {
    wait_sema();
    pio_out(NAM_BASE + reg, 2, val);
}

/// Aplica volume/mudo: atenuação de 5 bits/canal (0=max, 31=min)
/// em Master (0x02) e PCM Out (0x18); bit15 = mute.
unsafe fn apply_vol() {
    if !READY {
        return;
    }
    let att = (((100 - VOL_PCT) * 31) / 100) as u32 & 0x1F;
    let mut v = (att << 8) | att;
    if MUTED {
        v |= 0x8000;
    }
    nam_wr(REG_PCM_OUT_VOL, v);
    nam_wr(REG_MASTER_VOL, v);
}

// ---------- ops exportadas ao audio core ----------
unsafe extern "C" fn op_init(_arg: i32) -> i32 {
    if PROBED {
        return 1;
    }
    ac97_probe()
}
unsafe extern "C" fn op_set_volume(v: i32) -> i32 {
    VOL_PCT = if v < 0 { 0 } else if v > 100 { 100 } else { v };
    unsafe { apply_vol() };
    0
}
unsafe extern "C" fn op_set_mute(m: i32) -> i32 {
    MUTED = m != 0;
    unsafe { apply_vol() };
    0
}
unsafe extern "C" fn op_write(_ptr: *const u8, _len: i32) -> i32 {
    0 // PCM do AC'97 (fase 2): ainda nao implementado
}
unsafe extern "C" fn op_stop(_arg: i32) -> i32 {
    0 // sem stream para parar (PCM nao implementado)
}
unsafe extern "C" fn op_set_format(_rate: i32, _ch: i32, _bits: i32) -> i32 {
    -1 // PCM do AC'97 nao implementado: formato nunca aceito
}
unsafe extern "C" fn op_set_device(d: i32) -> i32 {
    let _ = d; // um unico dispositivo de saida neste driver
    0
}
static mut OPS_TABLE: [usize; 7] = [0; 7];

// ---------- reconhecimento ----------
unsafe fn ac97_probe() -> i32 {
    PROBED = true;
    let id1 = nam_rd(REG_VENDOR1);
    let id2 = nam_rd(REG_VENDOR2);
    log_msg(b"vendor=");
    log_hex(((id1 & 0xFFFF) << 16) | (id2 & 0xFFFF));
    if id1 == 0 || id1 == 0xFFFF {
        return 0;
    }
    READY = true;
    // liga analogico/DAC (limpa bits de powerdown 3:0 do reg 0x26)
    let pw = nam_rd(REG_POWERDOWN);
    nam_wr(REG_POWERDOWN, pw & !0x000F);
    sleep_ticks(1);
    apply_vol(); // estado inicial VOL=70, sem mudo
    let nm = b"Alto-falantes (AC'97)\0";
    let add: unsafe extern "C" fn(*const u8, i32) -> i32 =
        core::mem::transmute(api().audio_add_device);
    add(nm.as_ptr(), (nm.len() - 1) as i32);
    log_msg(b"saida de audio reconhecida");
    1
}

unsafe fn ac97_init(bus: u8, slot: u8, func: u8) -> i32 {
    // PCI: IO Space (bit0) + Bus Master (bit2)
    let cmd = pci_rd(bus, slot, func, 0x04);
    pci_wr(bus, slot, func, 0x04, cmd | 0x05);
    let bar0 = pci_rd(bus, slot, func, 0x10) & !3u32;
    let bar1 = pci_rd(bus, slot, func, 0x14) & !3u32;
    log_msg(b"BAR0(NAM)=");
    log_hex(bar0);
    log_msg(b"BAR1(NABM)=");
    log_hex(bar1);
    if bar0 == 0 || bar1 == 0 {
        return -1;
    }
    NAM_BASE = bar0;
    NABM_BASE = bar1;
    // Cold reset (intel8x0_ich_chip_cold_reset): ACLINK on, limpa
    // COLD, seta COLD, poll do codec ready (PCR) em GLOB_STA.
    let mut cnt = pio_in(NABM_BASE + NABM_GLOB_CNT, 4);
    cnt &= !GC_ACLINK_OFF;
    pio_out(NABM_BASE + NABM_GLOB_CNT, 4, cnt & !GC_COLD);
    sleep_ticks(1);
    cnt = pio_in(NABM_BASE + NABM_GLOB_CNT, 4);
    pio_out(NABM_BASE + NABM_GLOB_CNT, 4, cnt | GC_COLD);
    sleep_ticks(1);
    let t0 = pit_ticks();
    loop {
        if pio_in(NABM_BASE + NABM_GLOB_STA, 4) & GS_PCR != 0 {
            break;
        }
        if pit_ticks().wrapping_sub(t0) > 100 {
            log_msg(b"codec nao ficou pronto (PCR timeout)");
            break;
        }
        pause();
    }
    log_msg(b"controlador ok");
    0
}

// ---------- contrato attic ----------
#[no_mangle]
pub extern "C" fn module_entry(api_in: *const KernelApi) -> i32 {
    unsafe {
        if api_in.is_null() {
            return -1;
        }
        KAPI = api_in;
        // As ops sao registradas SO' apos reconhecer o dispositivo
        // (ver audiohda: os dois .drv carregam juntos e o ultimo
        // registro vence no core; registrar sem device roubaria as
        // ops de quem reconheceu).
        // scan PCI por controlador AC'97 (class 04, subclass 01)
        for bus in 0..8u8 {
            for slot in 0..32u8 {
                for func in 0..8u8 {
                    let ven = pci_rd(bus, slot, func, 0x00);
                    if ven == 0xFFFF {
                        continue;
                    }
                    let cls = pci_rd(bus, slot, func, 0x08);
                    if (cls >> 24) & 0xFF != 0x04 || (cls >> 16) & 0xFF != 0x01 {
                        continue;
                    }
                    log_msg(b"controlador AC97 encontrado, iniciando");
                    if ac97_init(bus, slot, func) == 0 {
                        if ac97_probe() > 0 {
                            OPS_TABLE[0] = op_init as usize;
                            OPS_TABLE[1] = op_set_volume as usize;
                            OPS_TABLE[2] = op_set_mute as usize;
                            OPS_TABLE[3] = op_set_device as usize;
                            OPS_TABLE[4] = op_write as usize;
                            OPS_TABLE[5] = op_stop as usize;
                            OPS_TABLE[6] = op_set_format as usize;
                            let reg: unsafe extern "C" fn(*const usize) -> i32 =
                                core::mem::transmute((*api_in).audio_register);
                            if reg(core::ptr::addr_of!(OPS_TABLE).cast::<usize>()) == 0 {
                                log_msg(b"ops registradas no audio core");
                            }
                        }
                        return 0;
                    }
                    log_msg(b"ctrl_init falhou");
                }
            }
        }
        log_msg(b"nenhum controlador AC97 (class 04 sub 01)");
        0 // modulo valido mesmo sem hardware: ops ficam inertes
    }
}