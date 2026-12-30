//! Driver Intel iGPU (Haswell) — reescrita PRM-first.
//!
//! Fonte primária: Intel OpenSource HD Graphics PRM (Haswell):
//!   vol.12 config PCI (GGC/GMS/GGMS, BARs)
//!   vol.05 tradução GGTT (PTE DWord, GTTADR)
//!   vol.02c registradores (ring BCS, MI_MODE, BLT_MODE, GFX_MODE)
//!   vol.02b formatos de comando (XY_COLOR_BLT, XY_SRC_COPY_BLT,
//!          MI_STORE_DATA_IMM)
//!   vol.06 command-stream (ring/HWS, comandos privilegiados no ring)
//!   vol.10 blitter engine, vol.11 display (plane/cursor atômicos no vblank)
//! Internet foi usada só para corroborar dwells do PRM (ex.: encode
//! de PTE Gen6/7); nenhuma lógica vem do driver Linux (i915).
//!
//! Contrato externo inalterado: módulo .drv (attic) com
//! entry(kernel_api_t*) + tabela IgpuExports consumida pelo shim
//! do kernel (kbase). O kernel só fala com esta tabela.
#![no_std]

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicI32, AtomicU32, Ordering};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

// ---------- contrato do modulo (drv_api.h / kbase module.rs) ----------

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
}
static mut KAPI: *const KernelApi = core::ptr::null();

fn api() -> &'static KernelApi {
    unsafe { &*KAPI }
}
fn k_serial(s: *const u8) {
    unsafe {
        let f: unsafe extern "C" fn(*const u8) = core::mem::transmute(api().serial_puts);
        f(s);
    }
}
fn k_pci_read(b: u8, d: u8, f: u8, reg: u32) -> u32 {
    unsafe {
        let fc: unsafe extern "C" fn(u8, u8, u8, u32) -> u32 =
            core::mem::transmute(api().pci_config_read);
        fc(b, d, f, reg)
    }
}
fn k_pci_write(b: u8, d: u8, f: u8, reg: u32, v: u32) {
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

// ---------- serial (mesmo formato de log de sempre) ----------

fn sl2(s: &[u8]) {
    k_serial(s.as_ptr());
}
fn shex(v: u32) {
    let hex = b"0123456789ABCDEF";
    let mut h = [0u8; 11];
    h[0] = b'0';
    h[1] = b'x';
    let mut i = 7i32;
    while i >= 0 {
        h[(2 + (7 - i)) as usize] = hex[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    h[10] = 0;
    sl2(&h[..11]);
}
fn sdec2(v_in: u32) {
    let mut tmp = [0u8; 16];
    let mut n = tmp.len() - 1; // espaço p/ o NUL final em tmp[tmp.len()-1]
    let mut v = v_in;
    if v == 0 {
        n -= 1;
        tmp[n] = b'0';
    }
    while v > 0 {
        n -= 1;
        tmp[n] = b'0' + (v % 10) as u8;
        v /= 10;
    }
    k_serial(tmp[n..].as_ptr());
}

// ---------- MMIO / tempo / cache ----------

unsafe fn mrd(base: *const u8, reg: u32) -> u32 {
    unsafe { core::ptr::read_volatile(base.add(reg as usize) as *const u32) }
}
unsafe fn mwr(base: *mut u8, reg: u32, v: u32) {
    unsafe { core::ptr::write_volatile(base.add(reg as usize) as *mut u32, v) }
}
fn pause() {
    unsafe { core::arch::asm!("pause", options(nostack)) }
}
fn rdtsc() -> u64 {
    unsafe {
        let lo: u32;
        let hi: u32;
        core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack));
        ((hi as u64) << 32) | lo as u64
    }
}
fn sfence() {
    unsafe { core::arch::asm!("sfence", options(nostack)) }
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

// ---------- estado global ----------

static mut FOUND: i32 = 0;
static mut DEV_ID: u16 = 0;
static mut GPU_BUS: u8 = 0;
static mut GPU_DEV: u8 = 0;
static mut GPU_FUNC: u8 = 0;
static mut BAR0_ADDR: u64 = 0;
static mut MMIO_BASE: *mut u8 = core::ptr::null_mut();
static mut MMIO_SIZE: u64 = 0;
static mut STOLEN_MB: u32 = 0;
static mut FB_GGTT_OFF: u32 = 0;
static mut PRI_ADOPTED: i32 = 0;
static mut CUR_ACTIVE: i32 = 0;
static mut PW_REFS: i32 = 0;

unsafe fn rd(reg: u32) -> u32 {
    unsafe { mrd(MMIO_BASE, reg) }
}
unsafe fn wr(reg: u32, v: u32) {
    unsafe { mwr(MMIO_BASE, reg, v) }
}
fn pci32(reg: u32) -> u32 {
    unsafe { k_pci_read(GPU_BUS, GPU_DEV, GPU_FUNC, reg) }
}

// ---------- dispositivos Haswell/CrystalWell (nomes p/ log) ----------

const HASWELL_IDS: [(u16, &str); 15] = [
    (0x0402, "Haswell GT2 Desktop\0"),
    (0x0406, "Haswell GT1 Desktop\0"),
    (0x0412, "Haswell GT2 Desktop\0"),
    (0x0416, "Haswell GT2 Desktop\0"),
    (0x0A06, "Haswell-ULT GT1 (HD 4200)\0"),
    (0x0A16, "Haswell-ULT GT2 (HD 4400)\0"),
    (0x0A22, "Haswell-ULT GT2 (HD 4600)\0"),
    (0x0A26, "Haswell-ULT GT1\0"),
    (0x0A2A, "Haswell-ULT GT2 (HD 4600)\0"),
    (0x0A2E, "Haswell-ULT GT2 (HD 4600)\0"),
    (0x0D12, "CrystalWell GT2 (Iris 5100)\0"),
    (0x0D16, "CrystalWell GT2\0"),
    (0x0D22, "CrystalWell Iris Pro 5200\0"),
    (0x0D26, "CrystalWell GT2\0"),
    (0x0D36, "CrystalWell GT3 (Iris Pro 5200)\0"),
];
fn model_name(id: u16) -> &'static str {
    for (i, n) in HASWELL_IDS {
        if i == id {
            return n;
        }
    }
    "Intel VGA (geracao nao catalogada)\0"
}
fn id_supported(id: u16) -> i32 {
    for (i, _) in HASWELL_IDS {
        if i == id {
            return 1;
        }
    }
    0
}

// ---------- forcewake da GT (uncore) ----------
// FORCEWAKE_MT 0xA188: [15:0] request, [31:16] echo do ack.
// ACK em 0x130044 bit0; thread C0 ociosa em 0x13805C[2:0]==0
// (WaRsForcewakeWaitTC0). Protocolo validado no HW (ack=1 no #1028).
const FW_MT: u32 = 0xA188;
const FW_ACK: u32 = 0x130044;
const FW_TC0: u32 = 0x13805C;

fn gt_forcewake() {
    unsafe {
        if fw_is_on() {
            return; // ja acordada: reescrever o MT pode travar (classe 2014)
        }
        wr(FW_MT, 0x0001_0001);
        let _ = rd(FW_MT); // posting read
        let t0 = rdtsc();
        while rd(FW_ACK) & 1 == 0 {
            if rdtsc().wrapping_sub(t0) > 300_000_000 {
                break;
            }
            pause();
        }
        while rd(FW_TC0) & 7 != 0 {
            if rdtsc().wrapping_sub(t0) > 300_000_000 {
                break;
            }
            pause();
        }
    }
}
fn fw_is_on() -> bool {
    unsafe { rd(FW_ACK) & 1 != 0 }
}

// ---------- GGTT (PRM vol.05 + vol.12) ----------
// PTE = 1 DWord por página de 4KB na janela GTTADR (BAR0+2MB):
//   [31:12] phys[31:12] | [11] cachectl[3] | [10:4] phys[38:32]
//   [3:1] cachectl[2:0] | [0] valid
// cachectl: 0=UC, 2=WB-LLC age3 (bits[3:1]=010 -> flags 0x4|valid).
const GTT_WINDOW: u32 = 0x200000;
const PTE_UC: u32 = 1; // cachectl 0000 + valid
const PTE_WB: u32 = 0x5; // cachectl 0010 + valid
const GGTT_MAX_ENTRIES: u32 = 524_288; // GSM 2MB / 4B
const GGTT_CAP_ENTRIES: u32 = 65_536; // espaço GGTT gerenciado (256MB)
const GGTT_WORDS: usize = (GGTT_MAX_ENTRIES / 64) as usize;

static mut GGTT_BITS: [u64; GGTT_WORDS] = [0; GGTT_WORDS];
static mut GGTT_ENTRIES: u32 = 0;
static mut GGTT_READY: i32 = 0;
static GGTT_LOCK: AtomicU32 = AtomicU32::new(0);

/// Lock IRQ-safe (token de flags): cli durante a secao critica
/// impede o dono de ser preemptado no meio — spin sem mascara
/// deadlockava na troca de contexto (tela congelada no start
/// desktop, HW #1035+). Spin limitado com log de diagnostico.
fn ggtt_lock_acquire() -> u64 {
    let f: u64;
    unsafe {
        core::arch::asm!("pushfq; pop {}", out(reg) f, options(nostack));
        core::arch::asm!("cli", options(nostack));
    }
    let mut tries = 0u32;
    while GGTT_LOCK
        .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        tries += 1;
        if tries > 20_000_000 {
            sl2(b"[KLOG] IGPU: ggtt_lock: dono nao liberou (>20M spins)\n\0");
            tries = 0;
        }
        pause();
    }
    f
}
fn ggtt_lock_release(f: u64) {
    GGTT_LOCK.store(0, Ordering::Release);
    unsafe {
        core::arch::asm!("push {}; popfq", in(reg) f, options(nostack));
    }
}
fn ggtt_bit(slot: u32) -> bool {
    unsafe { (GGTT_BITS[(slot >> 6) as usize] >> (slot & 63)) & 1 != 0 }
}
fn ggtt_set(slot: u32, used: bool) {
    unsafe {
        let w = &mut GGTT_BITS[(slot >> 6) as usize];
        if used {
            *w |= 1u64 << (slot & 63);
        } else {
            *w &= !(1u64 << (slot & 63));
        }
    }
}
/// Primeiro run contíguo livre (first-fit). -1 se não houver.
fn ggtt_entries() -> u32 {
    unsafe { GGTT_ENTRIES }
}
fn ggtt_alloc_run(npages: u32) -> i64 {
    if npages == 0 {
        return -1;
    }
    let mut run_start = 0u32;
    let mut run_len = 0u32;
    let mut slot = 0u32;
    while slot < ggtt_entries() {
        if ggtt_bit(slot) {
            run_len = 0;
        } else {
            if run_len == 0 {
                run_start = slot;
            }
            run_len += 1;
            if run_len >= npages {
                for k in 0..npages {
                    ggtt_set(run_start + k, true);
                }
                return run_start as i64;
            }
        }
        slot += 1;
    }
    -1
}
fn ggtt_free_run(first: u32, npages: u32) {
    for k in 0..npages {
        ggtt_set(first + k, false);
    }
}
fn ggtt_free_count() -> u32 {
    let mut n = 0u32;
    let mut slot = 0u32;
    while slot < ggtt_entries() {
        if !ggtt_bit(slot) {
            n += 1;
        }
        slot += 1;
    }
    n
}
fn ggtt_pte(phys: u64, flags: u32) -> u32 {
    // phys[38:32] -> [10:4]: ((phys>>32)&0x7F)<<4; bit11 fica 0
    // (cachectl[3]=0 nos modos UC/WB-age3 usados aqui).
    ((phys as u32) | ((((phys >> 32) & 0x7F) as u32) << 4)) | flags
}
fn gtt_ptr() -> *mut u32 {
    unsafe { MMIO_BASE.add(GTT_WINDOW as usize) as *mut u32 }
}
fn ggtt_pte_write(slot: u32, phys: u64, flags: u32) {
    unsafe {
        gtt_ptr().add(slot as usize).write_volatile(ggtt_pte(phys, flags));
    }
}
fn ggtt_pte_read(slot: u32) -> u32 {
    unsafe { gtt_ptr().add(slot as usize).read_volatile() }
}
/// Invalida a TLB da GT após mexer em PTEs (GFX_FLSH_CNTL bit0 +
/// posting read, sob forcewake).
static INV_LOCK: AtomicU32 = AtomicU32::new(0);
fn ggtt_invalidate() {
    // Serializa o GFX_FLSH_CNTL (patch i915 2019): invalides
    // concorrentes de threads/APs nao se intercalam no MMIO.
    let iflags: u64;
    unsafe {
        core::arch::asm!("pushfq; pop {}", out(reg) iflags, options(nostack));
        core::arch::asm!("cli", options(nostack));
    }
    while INV_LOCK
        .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
        .is_err()
    {
        pause();
    }
    unsafe {
        if !fw_is_on() {
            gt_forcewake();
        }
        wr(0x101008, 1);
        let _ = rd(0x101008);
    }
    INV_LOCK.store(0, Ordering::Release);
    unsafe {
        core::arch::asm!("push {}; popfq", in(reg) iflags, options(nostack));
    }
}
/// Mapeia `npages` físicas (array u64) com `flags` de cache.
/// Retorna offset GGTT ou !0. Chaveado: PTEs -> clflush -> invalidate.
fn ggtt_map_array(phys: *const u64, npages: u32, flags: u32) -> u32 {
    unsafe {
        if phys.is_null() || npages == 0 || MMIO_BASE.is_null() || GGTT_READY == 0 {
            return !0u32;
        }
        let fl = ggtt_lock_acquire();
        let at = ggtt_alloc_run(npages);
        if at < 0 {
            ggtt_lock_release(fl);
            sl2(b"[KLOG] IGPU: GGTT: sem run contiguo de \0");
            sdec2(npages);
            sl2(b" slots\n\0");
            return !0u32;
        }
        let first = at as u32;
        for k in 0..npages {
            ggtt_pte_write(first + k, phys.add(k as usize).read(), flags);
        }
        clflush_range(gtt_ptr().add(first as usize) as *const u8, (npages * 4) as usize);
        sfence();
        ggtt_lock_release(fl);
        ggtt_invalidate();
        if npages >= 512 {
            sl2(b"[KLOG] IGPU: GGTT map ok slot=\0");
            sdec2(first);
            sl2(b" n=\0");
            sdec2(npages);
            sl2(b"\n\0");
        }
        first << 12
    }
}
fn ggtt_unmap_range(ggtt_off: u32, npages: u32) {
    unsafe {
        if ggtt_off == !0u32 || npages == 0 || MMIO_BASE.is_null() || GGTT_READY == 0 {
            return;
        }
        let first = ggtt_off >> 12;
        let fl = ggtt_lock_acquire();
        for k in 0..npages {
            gtt_ptr().add((first + k) as usize).write_volatile(0);
        }
        clflush_range(gtt_ptr().add(first as usize) as *const u8, (npages * 4) as usize);
        ggtt_free_run(first, npages);
        sfence();
        ggtt_lock_release(fl);
        ggtt_invalidate();
    }
}

/// Inicializa o alocador: GSM pelo GGMS (vol.12), varre os PTEs
/// vivos da janela GTTADR marcando ocupados (BIOS/GOP incluso).
/// Primeiro slot da região gerenciada: abaixo disso ficam fb/BIOS
/// (intocados, marcados pela varredura); daqui em diante o miniport
/// zera os PTEs e os mantém livres — runs contíguos garantidos
/// (backbuffers/winbufs pedem centenas de páginas; a janela acima
/// dos ~8K tem entradas esparsas da BIOS que fragmentavam o espaço).
const GGTT_MANAGED_FIRST: u32 = 16384;

fn ggtt_init(entries: u32) {
    unsafe {
        GGTT_ENTRIES = entries.min(GGTT_CAP_ENTRIES).min(GGTT_MAX_ENTRIES);
        for w in GGTT_BITS.iter_mut() {
            *w = 0;
        }
        let managed = GGTT_MANAGED_FIRST.min(GGTT_ENTRIES);
        for slot in 0..managed {
            ggtt_set(slot, ggtt_pte_read(slot) & 1 != 0);
        }
        for slot in managed..GGTT_ENTRIES {
            // preserva mapeamentos vivos acima da janela gerenciada
            // (ex.: FB do GOP acima de 64MB): so' zera PTE invalido
            if ggtt_pte_read(slot) & 1 != 0 {
                ggtt_set(slot, true);
            } else {
                gtt_ptr().add(slot as usize).write_volatile(0);
                ggtt_set(slot, false);
            }
        }
        if GGTT_ENTRIES > managed {
            clflush_range(
                gtt_ptr().add(managed as usize) as *const u8,
                ((GGTT_ENTRIES - managed) * 4) as usize,
            );
            sfence();
            ggtt_invalidate();
        }
        GGTT_READY = 1;
        sl2(b"[KLOG] IGPU: GGTT alocador: \0");
        sdec2(ggtt_free_count());
        sl2(b" slots livres de \0");
        sdec2(GGTT_ENTRIES);
        sl2(b"\n\0");
    }
}

// ---------- BCS: ring, comandos, fence (PRM vol.02b/02c/06/10) ----------

const BCS_TAIL: u32 = 0x22030;
const BCS_HEAD: u32 = 0x22034;
const BCS_START: u32 = 0x22038;
const BCS_CTL: u32 = 0x2203C;
const BCS_MI_MODE: u32 = 0x2209C; // bit8 Stop Ring (RW), bit9 Ring Idle (RO)
const BCS_INSTPM: u32 = 0x220C0;
const BCS_FAULT: u32 = 0x4294;
const BLT_MODE: u32 = 0x2229C; // bit9 = PPGTT enable (masked write)
const BLT_HWS_PGA: u32 = 0x4280;
const RING_PAGES: u32 = 4;
const RING_DWORDS: usize = (RING_PAGES * 1024) as usize;

#[repr(align(4096))]
#[derive(Clone, Copy)]
struct Page4096([u32; 1024]);
#[repr(align(4096))]
struct RingBuf([u32; 4096]);
static mut RING: RingBuf = RingBuf([0; 4096]);
static mut SCRATCH: Page4096 = Page4096([0; 1024]);
static mut MAILBOX: Page4096 = Page4096([0; 1024]);
static mut HWSP: Page4096 = Page4096([0; 1024]);

static mut BLT_OK: i32 = 0;
static mut BLT_DEAD: i32 = 0;
static mut BLT_RECOVERING: i32 = 0;
static mut RING_GGTT: u32 = 0;
static mut SCRATCH_GGTT: u32 = 0;
static mut MAILBOX_GGTT: u32 = 0;
static mut HWSP_GGTT: u32 = 0;
static mut TAIL_DW: u32 = 0; // próximo offset de escrita no ring (dwords)
static mut BATCH_START_DW: u32 = 0;
static mut LAST_FENCE: u32 = 0;
static mut FENCE_ISSUED_U64: u64 = 0;
static mut BUSY_CYCLES: u64 = 0;
static mut BUSY_T0: u64 = 0;
static mut RESET_SEQ: u32 = 0;

fn ring_ptr() -> *mut u32 {
    unsafe { core::ptr::addr_of_mut!(RING) as *mut u32 }
}
fn scratch_ptr() -> *mut u32 {
    unsafe { core::ptr::addr_of_mut!(SCRATCH) as *mut u32 }
}
fn mailbox_ptr() -> *mut u32 {
    unsafe { core::ptr::addr_of_mut!(MAILBOX) as *mut u32 }
}
fn mailbox_seq() -> u32 {
    unsafe { mailbox_ptr().read_volatile() }
}
fn account_busy() {
    unsafe {
        if BUSY_T0 != 0 {
            BUSY_CYCLES = BUSY_CYCLES.wrapping_add(rdtsc().wrapping_sub(BUSY_T0));
            BUSY_T0 = 0;
        }
    }
}

/// MI_STORE_DATA_IMM (vol.02b): dw0 opcode 0x20[28:23] + UseGlobalGTT
/// bit22 (obrigatório com PPGTT off) + len=2 -> 0x10000002.
/// Comando privilegiado: só executa direto no ring (vol.06).
/// MI_FLUSH_DW (vol.02b, BlitterCS): flush interno + store QWord com
/// Post-Sync=Write Immediate; dw1 bit2 = endereco GGTT. Apos este
/// comando completar, o acesso da CPU fica coerente (usage note do
/// PRM) — e' o mecanismo de fence do BCS. O MI_STORE_DATA_IMM
/// direto no ring nao pousa neste HW (#1031/#1032: fill ok, mailbox
/// store perdido com HEAD==TAIL drenado).
fn emit_flush_store(addr_ggtt: u32, data: u32) {
    // dw0: opcode 0x26, TLB-invalidate(18), PostSync=1 (bits15:14), len=2 (QW)
    blt_emit(&[0x1304_4002, addr_ggtt | (1u32 << 2), data, 0]);
}
/// XY_COLOR_BLT (vol.02b): client2, opcode 0x50, byte-mask 3, len 4;
/// dw1: pitch(bytes*) | ROP 0xF0<<16 | depth 32bpp (3<<24).
/// *pitch em bytes: comprovado no HW (era builtin); o texto do PRM
/// diz "DW­ords" mas o self-test com stride em bytes é o que passa.
fn emit_fill(dst: u32, pitch_b: u32, x: i32, y: i32, w: i32, h: i32, cor: u32) {
    let d = [
        (2u32 << 29) | (0x50 << 22) | (3 << 20) | 4,
        pitch_b | (0xF0 << 16) | (3 << 24),
        ((y as u32) << 16) | (x as u32),
        (((y + h) as u32) << 16) | ((x + w) as u32),
        dst,
        cor,
    ];
    blt_emit(&d);
}
/// XY_SRC_COPY_BLT (vol.02b): opcode 0x53, ROP 0xCC (src), len 6.
fn emit_copy(
    dst: u32,
    dpitch_b: u32,
    dx: i32,
    dy: i32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
    src: u32,
    spitch_b: u32,
) {
    let d = [
        (2u32 << 29) | (0x53 << 22) | (3 << 20) | 6,
        dpitch_b | (0xCC << 16) | (3 << 24),
        ((dy as u32) << 16) | (dx as u32),
        (((dy + h) as u32) << 16) | ((dx + w) as u32),
        dst,
        ((sy as u32) << 16) | (sx as u32),
        spitch_b,
        src,
    ];
    blt_emit(&d);
}

fn blt_emit(dws: &[u32]) {
    unsafe {
        for &v in dws {
            ring_ptr().add(TAIL_DW as usize).write_volatile(v);
            TAIL_DW += 1;
            if TAIL_DW as usize >= RING_DWORDS {
                TAIL_DW = 0;
            }
        }
    }
}
fn head_dwords() -> u32 {
    unsafe { (rd(BCS_HEAD) & 0x3FFF) / 4 }
}
fn blt_begin() -> i32 {
    unsafe {
        if BLT_DEAD != 0 || BLT_OK == 0 {
            return -1;
        }
        if !fw_is_on() {
            gt_forcewake();
        }
        // Espaço livre no ring: espera a fence anterior se apertar.
        let used = (TAIL_DW).wrapping_sub(head_dwords()) % (RING_DWORDS as u32);
        if used > (RING_DWORDS as u32) - 512 && LAST_FENCE != 0 {
            if wait_fence_ns(LAST_FENCE, false) <= 0 {
                return -1;
            }
        }
        if BUSY_T0 == 0 {
            BUSY_T0 = rdtsc();
        }
        BATCH_START_DW = TAIL_DW;
        0
    }
}
/// Fecha o batch: MI_STORE do seq no mailbox, clflush do trecho do
/// ring, mfence e doorbell no TAIL (vol.06: ring direto = privilegiado).
fn blt_end() -> i32 {
    unsafe {
        if BLT_DEAD != 0 {
            return -1;
        }
        FENCE_ISSUED_U64 += 1;
        if (FENCE_ISSUED_U64 as u32) == 0 {
            FENCE_ISSUED_U64 += 1; // seq 0 = "nenhum": pula o wrap
        }
        LAST_FENCE = FENCE_ISSUED_U64 as u32;
        let seq = LAST_FENCE;
        emit_flush_store(MAILBOX_GGTT, seq);
        // Offsets do ring sao multiplos de 8B: o TAIL e' arredondado
        // para baixo pela HW. Sem pad, um batch com numero impar de
        // dwords perde o ultimo (HW #1031: HEAD=TAIL=0x20 com 9
        // dwords emitidos; o store da fence nunca era buscado).
        if TAIL_DW & 1 != 0 {
            blt_emit(&[0]); // MI_NOOP de padding ate alinhar em 8B
        }
        // clflush só do trecho escrito neste batch (com wrap em 2 faixas)
        if BATCH_START_DW <= TAIL_DW {
            clflush_range(
                ring_ptr().add(BATCH_START_DW as usize) as *const u8,
                ((TAIL_DW - BATCH_START_DW) * 4) as usize,
            );
        } else {
            clflush_range(
                ring_ptr().add(BATCH_START_DW as usize) as *const u8,
                ((RING_DWORDS as u32 - BATCH_START_DW) * 4) as usize,
            );
            clflush_range(ring_ptr() as *const u8, (TAIL_DW * 4) as usize);
        }
        clflush_range(mailbox_ptr() as *const u8, 8);
        unsafe { core::arch::asm!("mfence", options(nostack)) };
        wr(BCS_TAIL, TAIL_DW * 4);
        0
    }
}
/// Espera o mailbox alcançar `seq`. 1 = ok, 0 = timeout, -1 = inválido.
fn wait_fence_ns(seq_in: u32, allow_recover: bool) -> i32 {
    unsafe {
        let seq = if seq_in == 0 { LAST_FENCE } else { seq_in };
        if seq == 0 {
            return 1;
        }
        if seq_in != 0 && fence_is_future(seq) {
            return -1;
        }
        let t0 = rdtsc();
        let mut spin = 0u32;
        loop {
            let got = mailbox_seq();
            if (got.wrapping_sub(seq) as i32) >= 0 {
                account_busy();
                return 1;
            }
            spin += 1;
            if spin & 0xFFF == 0 {
                clflush_range(mailbox_ptr() as *const u8, 4);
            }
            if rdtsc().wrapping_sub(t0) > 900_000_000 {
                break;
            }
            pause();
        }
        sl2(b"[KLOG] BCS fence timeout seq=\0");
        sdec2(seq);
        sl2(b" got=\0");
        sdec2(mailbox_seq());
        sl2(b" HEAD=\0");
        shex(rd(BCS_HEAD));
        sl2(b" TAIL=\0");
        shex(rd(BCS_TAIL));
        sl2(b"\n\0");
        if allow_recover && BLT_RECOVERING == 0 {
            if try_recover() == 0 {
                return wait_fence_ns(seq, false);
            }
            return 0;
        }
        BLT_DEAD = 1;
        BLT_OK = 0;
        0
    }
}

/// Seq futuro (nunca emitido) pela época u64: reconstrói o candidato
/// linear do seq32 perto do total emitido; > emitido = futuro.
/// (A guarda i32 antiga aceitava bogus 0xFFFFFFF0 como "36 atrás".)
/// Sequencias <= RESET_SEQ sao tratadas como ja concluidas (done),
/// nao como future, para consistencia apos recovery.
fn fence_is_future(seq: u32) -> bool {
    unsafe {
        let issued = FENCE_ISSUED_U64;
        // Sequencias ate RESET_SEQ sao consideradas concluidas (nao future)
        if seq <= RESET_SEQ {
            return false;
        }
        let mut cand = seq as u64;
        while cand + 0x8000_0000 < issued {
            cand += 1u64 << 32;
        }
        while cand > issued + 0x8000_0000 && cand >= (1u64 << 32) {
            cand -= 1u64 << 32;
        }
        cand > issued
    }
}

fn fence_done(seq: u32) -> i32 {
    unsafe {
        if seq == 0 {
            return 1;
        }
        if BLT_DEAD != 0 {
            return 0;
        }
        if fence_is_future(seq) {
            return 0; // seq futuro nunca emitido
        }
        let mut got = mailbox_seq();
        if (got.wrapping_sub(seq) as i32) < 0 {
            clflush_range(mailbox_ptr() as *const u8, 4);
            got = mailbox_seq();
        }
        if (got.wrapping_sub(seq) as i32) >= 0 { 1 } else { 0 }
    }
}

/// Programa os registradores do ring (vol.02c) num ring vazio/parado.
/// Retorna 0 ok, -1 falha de handshake de registrador.
fn ring_program() -> i32 {
    unsafe {
        gt_forcewake();
        // BLT_MODE: masked write bit9=0 -> PPGTT off (GGTT traduz).
        wr(BLT_MODE, 0x0200_0000);
        let _ = rd(BLT_MODE);
        wr(BCS_CTL, 0); // ring desabilitado p/ mexer em HEAD/TAIL/START
        wr(BCS_HEAD, 0);
        let mut ok = 0;
        for _ in 0..200_000 {
            if rd(BCS_HEAD) == 0 {
                ok = 1;
                break;
            }
            pause();
        }
        if ok == 0 {
            return -1;
        }
        wr(BCS_TAIL, 0);
        wr(BCS_START, RING_GGTT);
        wr(BCS_CTL, ((RING_PAGES - 1) << 12) | 1);
        ok = 0;
        for _ in 0..500_000 {
            if rd(BCS_CTL) & 1 == 1 {
                ok = 1;
                break;
            }
            pause();
        }
        if ok == 0 {
            return -1;
        }
        // HWS_PGA: HW escreve o status na página hwsp (offset GGTT).
        wr(BLT_HWS_PGA, HWSP_GGTT);
        let _ = rd(BLT_HWS_PGA);
        0
    }
}

/// Self-test PRM: store isolado -> fill -> copy, tudo verificado
/// na DRAM. Estágios: 1 store, 2 fill-emit, 3 fill-verify,
/// 4 copy-emit, 5 copy-verify. 0 = ok.
fn self_test() -> i32 {
    unsafe {
        // limpa scratch (DRAM) antes dos testes
        for i in 0..1024 {
            scratch_ptr().add(i).write_volatile(0);
        }
        clflush_range(scratch_ptr() as *const u8, 4096);
        sfence();
        // estágio 1: fill 16x16 pitch 64B
        if blt_begin() != 0 {
            return 2;
        }
        emit_fill(SCRATCH_GGTT, 64, 0, 0, 16, 16, 0xDEAD_BEEF);
        let _ = blt_end();
        if wait_fence_ns(0, false) <= 0 {
            diag_failure(2);
            return 2;
        }
        clflush_range(scratch_ptr() as *const u8, 4096);
        for i in 0..256 {
            if scratch_ptr().add(i).read_volatile() != 0xDEAD_BEEF {
                diag_failure(3);
                return 3;
            }
        }
        for i in 256..1024 {
            if scratch_ptr().add(i).read_volatile() != 0 {
                diag_failure(3);
                return 3;
            }
        }
        // estágio 2: copy 16x16 -> +1024B
        if blt_begin() != 0 {
            return 4;
        }
        emit_copy(SCRATCH_GGTT + 1024, 64, 0, 0, 0, 0, 16, 16, SCRATCH_GGTT, 64);
        let _ = blt_end();
        if wait_fence_ns(0, false) <= 0 {
            diag_failure(4);
            return 4;
        }
        clflush_range(scratch_ptr() as *const u8, 4096);
        for i in 0..256 {
            if scratch_ptr().add(256 + i).read_volatile() != 0xDEAD_BEEF {
                diag_failure(5);
                return 5;
            }
        }
        // estágio 3: MI_STORE_DWORD_IMM isolado em +2048B
        scratch_ptr().add(512).write_volatile(0);
        clflush_range(scratch_ptr() as *const u8, 4096);
        if blt_begin() == 0 {
            emit_flush_store(SCRATCH_GGTT + 0x800, 0xCAFE_BABE);
            let _ = blt_end();
            let _ = wait_fence_ns(0, false);
        }
        let mut ok = 0;
        let t0 = rdtsc();
        loop {
            clflush_range(scratch_ptr() as *const u8, 4096);
            if scratch_ptr().add(512).read_volatile() == 0xCAFE_BABE {
                ok = 1;
                break;
            }
            if rdtsc().wrapping_sub(t0) > 300_000_000 {
                break;
            }
            pause();
        }
        sl2(b"[KLOG] IGPU: blitter diag store_flush=\0");
        shex(scratch_ptr().add(512).read_volatile());
        sl2(b" ok=\0");
        shex(ok as u32);
        sl2(b"\n\0");
        if ok == 0 {
            diag_failure(1);
            return 1;
        }
        0
    }
}

fn diag_failure(stage: i32) {
    unsafe {
        clflush_range(ring_ptr() as *const u8, 512);
        sl2(b"[KLOG] IGPU: blitter diag st=\0");
        sdec2(stage as u32);
        sl2(b" ring0=\0");
        shex(ring_ptr().read_volatile());
        sl2(b" ring1=\0");
        shex(ring_ptr().add(1).read_volatile());
        sl2(b" HEAD=\0");
        shex(rd(BCS_HEAD));
        sl2(b" TAIL=\0");
        shex(rd(BCS_TAIL));
        sl2(b" MI_MODE=\0");
        shex(rd(BCS_MI_MODE));
        sl2(b"\n\0");
        sl2(b"[KLOG] IGPU: blitter diag BCSfault=\0");
        shex(rd(BCS_FAULT));
        sl2(b" INSTPM=\0");
        shex(rd(BCS_INSTPM));
        sl2(b" FLSH=\0");
        shex(rd(0x101008));
        sl2(b" scratch0=\0");
        shex(scratch_ptr().read_volatile());
        sl2(b" scratch512=\0");
        shex(scratch_ptr().add(512).read_volatile());
        sl2(b"\n\0");
    }
}

/// Parada limpa + reprogramação do ring (vol.02c MI_MODE bit8/9,
/// escrita mascarada [31:16]->bit8). 0 = recuperado.
fn try_recover() -> i32 {
    unsafe {
        if BLT_RECOVERING != 0 || RING_GGTT == 0 {
            return -1;
        }
        BLT_RECOVERING = 1;
        BLT_OK = 0;
        // Save last emitted sequence before reset (pre-recovery epoch)
        RESET_SEQ = LAST_FENCE;
        sl2(b"[KLOG] IronGFX: ring BCS travado - reset+reinit, RESET_SEQ=\0");
        sdec2(RESET_SEQ);
        sl2(b"\n\0");
        gt_forcewake();
        wr(BCS_MI_MODE, (1u32 << 24) | (1u32 << 8)); // Stop Ring
        let t0 = rdtsc();
        while rd(BCS_MI_MODE) & (1u32 << 9) == 0 {
            if rdtsc().wrapping_sub(t0) > 300_000_000 {
                break;
            }
            pause();
        }
        wr(BCS_CTL, 0);
        core::ptr::write_bytes(ring_ptr() as *mut u8, 0, RING_DWORDS * 4);
        clflush_range(ring_ptr() as *const u8, RING_DWORDS * 4);
        TAIL_DW = 0;
        mailbox_ptr().write_volatile(0);
        LAST_FENCE = 0;
        FENCE_ISSUED_U64 = 0;
        let mut ok = ring_program();
        if ok == 0 {
            wr(BCS_MI_MODE, 1u32 << 24); // Stop off (masked)
            BLT_OK = 1; // blt_begin exige OK nos testes
            ok = self_test();
        }
        if ok == 0 {
            BLT_DEAD = 0;
            sl2(b"[KLOG] IronGFX: ring BCS recuperado (GPU ativa de novo)\n\0");
            BLT_RECOVERING = 0;
            return 0;
        }
        BLT_OK = 0;
        BLT_DEAD = 1;
        sl2(b"[KLOG] IronGFX: recuperacao do ring FALHOU - fallback CPU ate reboot\n\0");
        BLT_RECOVERING = 0;
        -1
    }
}

/// Aloca as 7 páginas do BCS na GGTT, zera buffers, programa o ring
/// e roda o self-test. Slots contíguos via alocador.
fn bcs_init() {
    unsafe {
        BLT_OK = 0;
        BLT_DEAD = 0;
        TAIL_DW = 0;
        LAST_FENCE = 0;
        MAILBOX_GGTT = 0;
        sl2(b"[KLOG] IGPU: blitter BCS: init (self-test)\n\0");
        let fl = ggtt_lock_acquire();
        let at = ggtt_alloc_run(7);
        if at < 0 {
            ggtt_lock_release(fl);
            sl2(b"[KLOG] IGPU: blitter: sem 7 slots GGTT livres\n\0");
            BLT_DEAD = 1;
            return;
        }
        let slot = at as u32;
        ggtt_lock_release(fl);
        let ring_phys = ring_ptr() as u64;
        let scratch_phys = scratch_ptr() as u64;
        let mailbox_phys = mailbox_ptr() as u64;
        let hwsp_phys = core::ptr::addr_of_mut!(HWSP) as u64;
        sl2(b"[KLOG] IGPU: blitter phys ring=\0");
        shex((ring_phys >> 32) as u32);
        shex(ring_phys as u32);
        sl2(b" scratch=\0");
        shex((scratch_phys >> 32) as u32);
        shex(scratch_phys as u32);
        sl2(b"\n\0");
        // ring UC (vol.02c), scratch/mailbox/hwsp WB-LLC (poll via LLC)
        let fl = ggtt_lock_acquire();
        for k in 0..4u32 {
            ggtt_pte_write(slot + k, ring_phys + (k as u64) * 4096, PTE_UC);
        }
        ggtt_pte_write(slot + 4, scratch_phys, PTE_WB);
        ggtt_pte_write(slot + 5, mailbox_phys, PTE_WB);
        ggtt_pte_write(slot + 6, hwsp_phys, PTE_WB);
        ggtt_lock_release(fl);
        RING_GGTT = slot << 12;
        SCRATCH_GGTT = (slot + 4) << 12;
        MAILBOX_GGTT = (slot + 5) << 12;
        HWSP_GGTT = (slot + 6) << 12;
        clflush_range(gtt_ptr().add(slot as usize) as *const u8, 7 * 4);
        sfence();
        ggtt_invalidate();
        core::ptr::write_bytes(ring_ptr() as *mut u8, 0, RING_DWORDS * 4);
        core::ptr::write_bytes(core::ptr::addr_of_mut!(HWSP) as *mut u8, 0, 4096);
        mailbox_ptr().write_volatile(0);
        clflush_range(ring_ptr() as *const u8, RING_DWORDS * 4);
        clflush_range(core::ptr::addr_of_mut!(HWSP) as *const u8, 4096);
        clflush_range(mailbox_ptr() as *const u8, 8);
        sfence();
        sl2(b"[KLOG] IGPU: blitter diag fw130044=\0");
        // forcewake antes do diag p/ os regs serem legíveis
        gt_forcewake();
        shex(rd(FW_ACK));
        sl2(b" mt130040=\0");
        shex(rd(0x130040));
        sl2(b" a188=\0");
        shex(rd(FW_MT));
        sl2(b" thr=\0");
        shex(rd(FW_TC0));
        sl2(b"\n\0");
        if ring_program() != 0 {
            sl2(b"[KLOG] IGPU: blitter: ring nao subiu (handshake)\n\0");
            BLT_DEAD = 1;
            return;
        }
        sl2(b"[KLOG] IGPU: blitter: ring ok BASE=\0");
        shex(rd(BCS_START));
        sl2(b" HEAD=\0");
        shex(rd(BCS_HEAD));
        sl2(b" TAIL=\0");
        shex(rd(BCS_TAIL));
        sl2(b" CTL=\0");
        shex(rd(BCS_CTL));
        sl2(b"\n\0");
        BLT_OK = 1; // self_test usa blt_begin/end
        let st = self_test();
        if st == 0 {
            sl2(b"[KLOG] IGPU: blitter BCS OK (fill+copy verificados)\n\0");
            return;
        }
        BLT_OK = 0;
        BLT_DEAD = 1;
        sl2(b"[KLOG] IGPU: blitter self-test FALHOU\n\0");
        sl2(b"[KLOG] IGPU: blitter: fallback software (nada integrado)\n\0");
    }
}


// ---------- RCS: ring de render (F1 do plano PRM/Windows) ----------
// Legacy ring do RenderCS (vol.02c: 0x2030/34/38/3C, MI_MODE 0x209C,
// INSTPM 0x20C0; HWS_PGA GEN7 0x4080). Nesta etapa so' o ring vivo:
// batch = PIPE_CONTROL (vol.02b RenderCS); fence = breadcrumb
// PIPE_CONTROL QW-write no ring apos o BATCH_START (i915 Gen7) ->
// mailbox proprio, sem tocar no caminho BCS (ready continua BCS).
const RCS_TAIL: u32 = 0x2030;
const RCS_HEAD: u32 = 0x2034;
const RCS_START: u32 = 0x2038;
const RCS_CTL: u32 = 0x203C;
const RCS_MI_MODE: u32 = 0x209C;
const RCS_INSTPM: u32 = 0x20C0;
const RCS_FAULT: u32 = 0x4094;
const RCS_HWS_PGA: u32 = 0x4080;

static mut RCS_RING: RingBuf = RingBuf([0; 4096]);
static mut RCS_MAILBOX: Page4096 = Page4096([0; 1024]);
static mut RCS_HWSP: Page4096 = Page4096([0; 1024]);
static mut RCS_RING_GGTT: u32 = 0;
static mut RCS_MAILBOX_GGTT: u32 = 0;
static mut RCS_HWSP_GGTT: u32 = 0;
#[repr(align(4096))]
struct BatchBuf([u32; 2048]);
static mut RCS_BATCH: BatchBuf = BatchBuf([0; 2048]);
static mut RCS_BATCH_GGTT: u32 = 0;
static mut RCS_OK: i32 = 0;
static mut RCS_RING_UP: i32 = 0;
/// Proximo offset livre (bytes) no ring RCS. Submits FAZEM APPEND:
/// reescrever o offset 0 com HEAD==TAIL nao executa nada no HW —
/// era o bug do quad F1b (HEAD=8 do self-test == TAIL=8 forcado,
/// RT intacto com FAULT=0).
static mut RCS_TAIL_OFF: u32 = 0;

/// Reserva `nbytes` (mult. de 8) no ring RCS e devolve o offset.
/// Perto do fim: drena, reprograme o ring (sequencia provada do
/// init) e recomeca do 0. So' chamar com o ring drenado/inativo
/// entre submits (self-test/quad/impl sao sincronos).
fn rcs_ring_reserve(nbytes: u32) -> u32 {
    unsafe {
        let limit = (RING_PAGES << 12) - 8;
        if RCS_TAIL_OFF + nbytes > limit {
            let t0 = rdtsc();
            while (rd(RCS_HEAD) & 0x3FFF) != (RCS_TAIL_OFF & 0x3FFF) {
                if rdtsc().wrapping_sub(t0) > 300_000_000 {
                    break;
                }
                pause();
            }
            let _ = rcs_ring_program();
            RCS_TAIL_OFF = 0;
        }
        let off = RCS_TAIL_OFF;
        RCS_TAIL_OFF += nbytes;
        off
    }
}

fn rcs_ring_program() -> i32 {
    unsafe {
        gt_forcewake();
        wr(RCS_CTL, 0);
        wr(RCS_HEAD, 0);
        let mut ok = 0;
        for _ in 0..200_000 {
            if rd(RCS_HEAD) == 0 {
                ok = 1;
                break;
            }
            pause();
        }
        if ok == 0 {
            return -1;
        }
        wr(RCS_TAIL, 0);
        wr(RCS_START, RCS_RING_GGTT);
        wr(RCS_CTL, ((RING_PAGES - 1) << 12) | 1);
        ok = 0;
        for _ in 0..500_000 {
            if rd(RCS_CTL) & 1 == 1 {
                ok = 1;
                break;
            }
            pause();
        }
        if ok == 0 {
            return -1;
        }
        wr(RCS_HWS_PGA, RCS_HWSP_GGTT);
        let _ = rd(RCS_HWS_PGA);
        RCS_TAIL_OFF = 0;
        0
    }
}

// PIPE_CONTROL Gen7 (i915 GFX_OP_PIPE_CONTROL(5)): pacote de 5 dwords
// (header, flags, addr_lo, addr_hi, data) — DWord Length = 3 (total-2).
// Com 2 o hardware lia so' 3 dwords e o breadcrumb nunca escrevia a
// sequencia no mailbox (quad FALHOU com RTtl=DEADBEEF no HW).
const PC_HDR: u32 = 0x7A00_0003;
const PC_CS_STALL: u32 = 1 << 20;
const PC_RT_FLUSH: u32 = 1 << 12;
const PC_DEPTH_FLUSH: u32 = 1 << 0;
const PC_DC_FLUSH: u32 = 1 << 5;
const PC_FLUSH_EN: u32 = 1 << 7;
const PC_QW_WRITE: u32 = 1 << 14;
const PC_GLOBAL_GTT_IVB: u32 = 1 << 24;
static mut RCS_SEQ: u32 = 0;

fn rcs_next_seq() -> u32 {
    unsafe {
        RCS_SEQ = RCS_SEQ.wrapping_add(1);
        if RCS_SEQ == 0 {
            RCS_SEQ = 1;
        }
        RCS_SEQ
    }
}

/// Breadcrumb do ring RCS (i915 gen7_emit_breadcrumb_rcs): depois do
/// MI_BATCH_BUFFER_START, um PIPE_CONTROL com post-sync QW write no
/// mailbox. MI_FLUSH_DW NAO serve no RCS: o PRM o lista como
/// "All except Render" — no render quem faz fence e' PIPE_CONTROL.
unsafe fn rcs_emit_breadcrumb(ring: *mut u32, off_dw: usize, seq: u32) {
    unsafe {
        ring.add(off_dw).write_volatile(PC_HDR);
        ring.add(off_dw + 1).write_volatile(
            PC_RT_FLUSH | PC_DEPTH_FLUSH | PC_DC_FLUSH | PC_FLUSH_EN | PC_QW_WRITE
                | PC_GLOBAL_GTT_IVB | PC_CS_STALL,
        );
        ring.add(off_dw + 2).write_volatile(RCS_MAILBOX_GGTT);
        ring.add(off_dw + 3).write_volatile(0); // addr_hi (endereco 64 bits)
        ring.add(off_dw + 4).write_volatile(seq); // data -> mailbox
    }
}

/// Self-test do ring RCS: batch com PIPE_CONTROL (stall+flush) +
/// BBE; fence = breadcrumb PIPE_CONTROL do ring. 0 = ring vivo.
fn rcs_self_test() -> i32 {
    unsafe {
        let ring = core::ptr::addr_of_mut!(RCS_RING) as *mut u32;
        let mb = core::ptr::addr_of_mut!(RCS_MAILBOX) as *mut u32;
        let batch = core::ptr::addr_of_mut!(RCS_BATCH) as *mut u32;
        mb.write_volatile(0);
        clflush_range(mb as *const u8, 8);
        let seq = rcs_next_seq();
        // batch (secure, GGTT): PIPE_CONTROL + MI_BATCH_BUFFER_END
        batch.add(0).write_volatile(PC_HDR);
        batch.add(1).write_volatile(PC_CS_STALL | PC_RT_FLUSH);
        batch.add(2).write_volatile(0);
        batch.add(3).write_volatile(0);
        batch.add(4).write_volatile(0x0500_0000); // MI_BATCH_BUFFER_END
        clflush_range(batch as *const u8, 64);
        // ring: BATCH_START (secure GGTT) + breadcrumb, em append
        let roff = rcs_ring_reserve(28);
        ring.add((roff / 4) as usize).write_volatile(0x1880_0000);
        ring.add((roff / 4 + 1) as usize).write_volatile(RCS_BATCH_GGTT);
        rcs_emit_breadcrumb(ring, (roff / 4 + 2) as usize, seq);
        clflush_range(ring.add((roff / 4) as usize) as *const u8, 28);
        sfence();
        wr(RCS_TAIL, roff + 28);
        let t0 = rdtsc();
        loop {
            clflush_range(mb as *const u8, 4);
            if mb.read_volatile() == seq {
                return 0;
            }
            if rdtsc().wrapping_sub(t0) > 300_000_000 {
                break;
            }
            pause();
        }
        sl2(b"[KLOG] IGPU: RCS diag HEAD=\0");
        shex(rd(RCS_HEAD));
        sl2(b" TAIL=\0");
        shex(rd(RCS_TAIL));
        sl2(b" MI_MODE=\0");
        shex(rd(RCS_MI_MODE));
        sl2(b" FAULT=\0");
        shex(rd(RCS_FAULT));
        sl2(b" INSTPM=\0");
        shex(rd(RCS_INSTPM));
        sl2(b" mb=\0");
        shex(mb.read_volatile());
        sl2(b"\n\0");
        -1
    }
}

/// Aloca ring+mailbox+hwsp do RCS na GGTT e sobe o ring (F1a).
/// Falha aqui nao afeta o BCS: so' loga.

// ---------- F1b: textured quad no RCS (PRM vol.07/02d) ----------
// Sequencia de pacotes do rendercopy Gen7 (igt) conferida campo a
// campo no PRM: PIPELINE_SELECT, STATE_BASE_ADDRESS, MULTISAMPLE,
// URB, VS/HS/TE/DS/GS pass-through, CLIP, SF, WM, STREAMOUT,
// DEPTH_BUFFER nulo, blend/viewport/sampler pointers, SBE, PS,
// VERTEX_ELEMENTS/BUFFERS, BINDING_TABLE_POINTERS_PS,
// DRAWING_RECTANGLE, 3DPRIMITIVE (RECTLIST), BBE. Shader PS:
// kernel de amostragem do rendercopy (8 instrucoes EU Gen7).
#[repr(align(4096))]
struct RtBuf([u32; 128 * 128]);
static mut RCS_RT: RtBuf = RtBuf([0; 128 * 128]);
#[repr(align(4096))]
struct TexBuf([u32; 64 * 64]);
static mut RCS_TEX: TexBuf = TexBuf([0; 64 * 64]);
static mut RCS_RT_GGTT: u32 = 0;
static mut RCS_TEX_GGTT: u32 = 0;
static mut RCS_PHYS_TMP: [u64; 64] = [0; 64];

const RCS_PS_KERNEL: [u32; 32] = [
    0x0080005a, 0x2e2077bd, 0x000000c0, 0x008d0040,
    0x0080005a, 0x2e6077bd, 0x000000d0, 0x008d0040,
    0x02800031, 0x21801fa9, 0x008d0e20, 0x08840001,
    0x00800001, 0x2e2003bd, 0x008d0180, 0x00000000,
    0x00800001, 0x2e6003bd, 0x008d01c0, 0x00000000,
    0x00800001, 0x2ea003bd, 0x008d0200, 0x00000000,
    0x00800001, 0x2ee003bd, 0x008d0240, 0x00000000,
    0x05800031, 0x20001fa8, 0x008d0e20, 0x90031000,
];

fn rcs_surf_state(batch: *mut u32, off_dw: usize, base: u32, w: u32, h: u32, pitch_b: u32, fmt: u32) {
    unsafe {
        // SURFACE_2D(1)<<29 | format<<18 (tiled=0, linear)
        batch.add(off_dw).write_volatile((1u32 << 29) | (fmt << 18));
        batch.add(off_dw + 1).write_volatile(base);
        batch.add(off_dw + 2).write_volatile((w - 1) | ((h - 1) << 16));
        batch.add(off_dw + 3).write_volatile(pitch_b - 1);
        batch.add(off_dw + 4).write_volatile(0);
        batch.add(off_dw + 5).write_volatile(1u32 << 16); // MOCS L3
        batch.add(off_dw + 6).write_volatile(0);
        // HSW swizzle RED,GREEN,BLUE,ALPHA
        batch.add(off_dw + 7).write_volatile((4u32 << 25) | (5u32 << 22) | (6u32 << 19) | (7u32 << 16));
    }
}

fn rcs_quad_test() -> i32 {
    unsafe {
        // ---- aloca RT (128x128) e TEX (64x64) na GGTT ----
        let rt_ptr = core::ptr::addr_of_mut!(RCS_RT) as *mut u8;
        let tex_ptr = core::ptr::addr_of_mut!(RCS_TEX) as *mut u8;
        for i in 0..16u64 {
            RCS_PHYS_TMP[i as usize] = rt_ptr as u64 + i * 4096;
        }
        let rt_ggtt = ggtt_map_array(RCS_PHYS_TMP.as_ptr(), 16, PTE_WB);
        if rt_ggtt == !0u32 {
            sl2(b"[KLOG] IGPU: RCS quad: sem GGTT p/ RT\n\0");
            return -1;
        }
        for i in 0..4u64 {
            RCS_PHYS_TMP[i as usize] = tex_ptr as u64 + i * 4096;
        }
        let tex_ggtt = ggtt_map_array(RCS_PHYS_TMP.as_ptr(), 4, PTE_WB);
        if tex_ggtt == !0u32 {
            sl2(b"[KLOG] IGPU: RCS quad: sem GGTT p/ TEX\n\0");
            return -1;
        }
        RCS_RT_GGTT = rt_ggtt;
        RCS_TEX_GGTT = tex_ggtt;
        // textura: quadrantes vermelho/verde/azul/amarelo (B8G8R8A8)
        let tex = tex_ptr as *mut u32;
        for y in 0..64u32 {
            for x in 0..64u32 {
                let c = match (x >= 32, y >= 32) {
                    (false, false) => 0xFFFF0000u32,
                    (true, false) => 0xFF00FF00,
                    (false, true) => 0xFF0000FF,
                    (true, true) => 0xFFFFFF00,
                };
                tex.add((y * 64 + x) as usize).write_volatile(c);
            }
        }
        clflush_range(tex_ptr, 16384);
        // RT sentinela
        let rt = rt_ptr as *mut u32;
        for i in 0..128 * 128u32 {
            rt.add(i as usize).write_volatile(0xDEADBEEF);
        }
        clflush_range(rt_ptr, 65536);
        sfence();

        // ---- layout dos estados no batch (offsets em bytes) ----
        let batch = core::ptr::addr_of_mut!(RCS_BATCH) as *mut u32;
        let bbase = RCS_BATCH_GGTT;
        // estados apos o codigo (~512B reservados): alinhar em 64B
        let off_blend = 1024u32;
        let off_ccvp = 1088u32;
        let off_sampler = 1152u32;
        let off_psk = 1216u32;
        let off_vb = 1408u32;
        let off_ss_rt = 1472u32;
        let off_ss_tex = 1504u32;
        let off_bt = 1536u32;
        // DS state zerado (depth/stencil OFF, PRM vol.02d): sem isto
        // um depth-test ligado do estado stale (GOP/BIOS) descartaria
        // todos os fragmentos sem fault. Packet 0x7825 abaixo.
        for i in 0..3 {
            batch.add((960 / 4) as usize + i).write_volatile(0);
        }
        // blend: dest ZERO(0x11)@0:5 src ONE(1)@9:5 func ADD@13:11=0; clamps
        batch.add((off_blend / 4) as usize).write_volatile(0x11 | (1 << 5));
        batch.add((off_blend / 4 + 1) as usize).write_volatile(3);
        // cc viewport: min/max depth float
        batch.add((off_ccvp / 4) as usize).write_volatile((-1e35f32).to_bits());
        batch.add((off_ccvp / 4 + 1) as usize).write_volatile((1e35f32).to_bits());
        // sampler: ss0=0 (NEAREST), ss3=CLAMP x3 + nao-normalizado
        batch.add((off_sampler / 4 + 3) as usize).write_volatile(2 | (2 << 3) | (2 << 6) | (1 << 10));
        // kernel PS
        for i in 0..32 {
            batch.add((off_psk / 4) as usize + i).write_volatile(RCS_PS_KERNEL[i]);
        }
        // vertex buffer: 3 verts (x,y,s,t) i16 — rectlist 64x64
        let vb = batch.add((off_vb / 4) as usize) as *mut u16;
        let vdata: [u16; 12] = [64, 64, 64, 64, 0, 64, 0, 64, 0, 0, 0, 0];
        for i in 0..12 {
            vb.add(i).write_volatile(vdata[i]);
        }
        // surface states + binding table
        rcs_surf_state(batch, (off_ss_rt / 4) as usize, rt_ggtt, 128, 128, 512, 0x0C0);
        rcs_surf_state(batch, (off_ss_tex / 4) as usize, tex_ggtt, 64, 64, 256, 0x0C0);
        batch.add((off_bt / 4) as usize).write_volatile(off_ss_rt);
        batch.add((off_bt / 4 + 1) as usize).write_volatile(off_ss_tex);

        // ---- codigo do batch ----
        let mut o = 0usize;
        let mut emit = |batch: *mut u32, o: &mut usize, v: u32| {
            unsafe { batch.add(*o).write_volatile(v) };
            *o += 1;
        };
        emit(batch, &mut o, 0x6904_0000); // PIPELINE_SELECT 3D
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x6101_0008); // STATE_BASE_ADDRESS len=8
        emit(batch, &mut o, 0); // DW1 General (sem modify, como o igt)
        emit(batch, &mut o, bbase | 1); // DW2 Surface |MOD
        emit(batch, &mut o, bbase | 1); // DW3 Dynamic |MOD (sampler/blend/CC/SF_CL)
        emit(batch, &mut o, 0); // DW4 Indirect
        emit(batch, &mut o, bbase | 1); // DW5 Instruction |MOD
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0x790D_0002); // MULTISAMPLE
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7818_0000); // SAMPLE_MASK
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0x7916_0000); // PUSH_CONSTANT_ALLOC_PS
        emit(batch, &mut o, 8);
        emit(batch, &mut o, 0x7830_0000); // URB_VS
        emit(batch, &mut o, (1u32 << 25) | (1 << 16) | 64);
        emit(batch, &mut o, 0x7831_0000); // URB_HS
        emit(batch, &mut o, 2 << 25);
        emit(batch, &mut o, 0x7832_0000); // URB_DS
        emit(batch, &mut o, 2 << 25);
        emit(batch, &mut o, 0x7833_0000); // URB_GS
        emit(batch, &mut o, 1 << 25);
        emit(batch, &mut o, 0x7810_0004); // VS pass-through
        for _ in 0..5 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x781B_0005); // HS pass-through
        for _ in 0..6 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x781C_0002); // TE
        for _ in 0..3 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x781D_0004); // DS pass-through
        for _ in 0..5 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7811_0005); // GS pass-through
        for _ in 0..6 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7812_0002); // CLIP pass-through
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7821_0000); // VIEWPORT_SF_CL ptr=0
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7813_0005); // SF
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1 << 29); // CULL_NONE
        emit(batch, &mut o, 2 << 25);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7814_0001); // WM
        emit(batch, &mut o, (1u32 << 29) | (1u32 << 11)); // dispatch + barycentric
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x781E_0001); // STREAMOUT
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7805_0005); // DEPTH_BUFFER null
        emit(batch, &mut o, (7u32 << 29) | (1u32 << 18));
        for _ in 0..5 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7804_0001); // CLEAR_PARAMS
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7824_0000); // BLEND_STATE_POINTERS
        emit(batch, &mut o, off_blend);
        emit(batch, &mut o, 0x7823_0000); // VIEWPORT_STATE_POINTERS_CC
        emit(batch, &mut o, off_ccvp);
        emit(batch, &mut o, 0x7825_0000); // DEPTH_STENCIL_STATE_POINTERS (PRM vol.02b)
        emit(batch, &mut o, 960); // DS zerado: depth/stencil OFF
        emit(batch, &mut o, 0x782F_0000); // SAMPLER_STATE_POINTERS_PS
        emit(batch, &mut o, off_sampler);
        emit(batch, &mut o, 0x781F_000C); // SBE len 14-2
        emit(batch, &mut o, (1u32 << 22) | (1u32 << 11) | (1u32 << 4));
        for _ in 0..12 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7820_0006); // PS len 8-2
        emit(batch, &mut o, off_psk);
        emit(batch, &mut o, (1u32 << 27) | (2u32 << 18)); // 1 sampler, 2 bindings
        emit(batch, &mut o, 0); // scratch
        emit(batch, &mut o, (40u32 << 23) | (1u32 << 12) | (1u32 << 10) | (1u32 << 1));
        emit(batch, &mut o, 6u32 << 16);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7809_0005); // VERTEX_ELEMENTS
        emit(batch, &mut o, (1u32 << 25) | (0x000 << 16)); // pos float dummy
        emit(batch, &mut o, (2u32 << 28) | (2 << 24) | (2 << 20) | (2 << 16));
        emit(batch, &mut o, (1u32 << 25) | (0x0F6 << 16)); // x,y sscaled off0
        emit(batch, &mut o, (1u32 << 28) | (1 << 24) | (2 << 20) | (3 << 16));
        emit(batch, &mut o, (1u32 << 25) | (0x0F6 << 16) | 4); // s,t off4
        emit(batch, &mut o, (1u32 << 28) | (1 << 24) | (2 << 20) | (3 << 16));
        emit(batch, &mut o, 0x7808_0003); // VERTEX_BUFFERS
        emit(batch, &mut o, (1u32 << 14) | 8); // modify + pitch 8
        emit(batch, &mut o, bbase + off_vb);
        emit(batch, &mut o, 0xFFFF_FFFF);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x782A_0000); // BINDING_TABLE_POINTERS_PS
        emit(batch, &mut o, off_bt);
        emit(batch, &mut o, 0x7901_0002); // DRAWING_RECTANGLE
        emit(batch, &mut o, 0);
        emit(batch, &mut o, (127u32 << 16) | 127);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7B00_0005); // 3DPRIMITIVE
        emit(batch, &mut o, 0x0F << 10); // SEQUENTIAL | RECTLIST
        emit(batch, &mut o, 3);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x0500_0000); // MI_BATCH_BUFFER_END
        clflush_range(batch as *const u8, 8192);
        sfence();

        // ---- dispara pelo ring (append apos o self-test) ----
        // Ring: PIPE_CONTROL pre (stall+flush) + BATCH_START +
        // breadcrumb (fence no mailbox). Conclusao pelo mailbox;
        // o pixel do RT e' a verificacao do desenho.
        let ring = core::ptr::addr_of_mut!(RCS_RING) as *mut u32;
        let mb = core::ptr::addr_of_mut!(RCS_MAILBOX) as *mut u32;
        let seq = rcs_next_seq();
        let roff = rcs_ring_reserve(44);
        ring.add((roff / 4) as usize).write_volatile(PC_HDR);
        ring.add((roff / 4 + 1) as usize).write_volatile(PC_CS_STALL | PC_RT_FLUSH);
        ring.add((roff / 4 + 2) as usize).write_volatile(0);
        ring.add((roff / 4 + 3) as usize).write_volatile(0);
        ring.add((roff / 4 + 4) as usize).write_volatile(0x1880_0000);
        ring.add((roff / 4 + 5) as usize).write_volatile(bbase);
        rcs_emit_breadcrumb(ring, (roff / 4 + 6) as usize, seq);
        clflush_range(ring.add((roff / 4) as usize) as *const u8, 44);
        sfence();
        wr(RCS_TAIL, roff + 44);
        // conclusao: breadcrumb do ring; pixel do RT (BR = amarelo)
        let center = rt.add((32 * 128 + 32) as usize);
        let t0 = rdtsc();
        loop {
            clflush_range(mb as *const u8, 4);
            if mb.read_volatile() == seq {
                RCS_BATCHES = RCS_BATCHES.wrapping_add(1);
                RCS_FENCE_OK = RCS_FENCE_OK.wrapping_add(1);
                clflush_range(center as *const u8, 4);
                if center.read_volatile() & 0x00FF_FFFF == 0x00FF_FF00 {
                    return 0;
                }
                break;
            }
            if rdtsc().wrapping_sub(t0) > 600_000_000 {
                break;
            }
            pause();
        }
        clflush_range(center as *const u8, 4);
        sl2(b"[KLOG] IGPU: RCS quad diag HEAD=\0");
        shex(rd(RCS_HEAD));
        sl2(b" TAIL=\0");
        shex(rd(RCS_TAIL));
        sl2(b" FAULT=\0");
        shex(rd(RCS_FAULT));
        sl2(b" INSTPM=\0");
        shex(rd(RCS_INSTPM));
        sl2(b" RTtl=\0");
        shex(rt.read_volatile());
        sl2(b" RTbr=\0");
        shex(center.read_volatile());
        sl2(b" mb=\0");
        shex(mb.read_volatile());
        sl2(b"\n\0");
        -1
    }
}


/// Desenha (dx,dy,w,h) da textura em dst via RCS (batch secure
/// GGTT, mesmo builder do self-test). Conclusao: PIPE_CONTROL no
/// ring apos o batch (stall ate o flush) — HEAD==TAIL(24) prova
/// execucao completa. 0 ok, -1 erro.
fn rcs_draw_quad_impl(
    dst_ggtt: u32, dst_pitch: u32, dst_w: u32, dst_h: u32,
    tex_ggtt: u32, tex_pitch: u32, tex_w: u32, tex_h: u32,
    dx: i32, dy: i32, sx: i32, sy: i32, w: i32, h: i32,
) -> i32 {
    unsafe {
        if RCS_RING_UP == 0 || dst_ggtt == !0u32 || tex_ggtt == !0u32 || w <= 0 || h <= 0 {
            return -1;
        }
        if dst_w == 0 || dst_h == 0 || tex_w == 0 || tex_h == 0
            || dst_pitch == 0 || tex_pitch == 0
            || dx < 0 || dy < 0 || sx < 0 || sy < 0
            || (dx + w) as u32 > dst_w || (dy + h) as u32 > dst_h
            || (sx + w) as u32 > tex_w || (sy + h) as u32 > tex_h
        {
            return -1;
        }
        let batch = core::ptr::addr_of_mut!(RCS_BATCH) as *mut u32;
        let bbase = RCS_BATCH_GGTT;
        let off_blend = 1024u32;
        let off_ccvp = 1088u32;
        let off_sampler = 1152u32;
        let off_psk = 1216u32;
        let off_vb = 1408u32;
        let off_ss_rt = 1472u32;
        let off_ss_tex = 1504u32;
        let off_bt = 1536u32;
        // DS state zerado (depth/stencil OFF) — idem self-test.
        for i in 0..3 {
            batch.add((960 / 4) as usize + i).write_volatile(0);
        }
        batch.add((off_blend / 4) as usize).write_volatile(0x11 | (1 << 5));
        batch.add((off_blend / 4 + 1) as usize).write_volatile(3);
        batch.add((off_ccvp / 4) as usize).write_volatile((-1e35f32).to_bits());
        batch.add((off_ccvp / 4 + 1) as usize).write_volatile((1e35f32).to_bits());
        batch.add((off_sampler / 4 + 3) as usize).write_volatile(2 | (2 << 3) | (2 << 6) | (1 << 10));
        for i in 0..32 {
            batch.add((off_psk / 4) as usize + i).write_volatile(RCS_PS_KERNEL[i]);
        }
        let vb = batch.add((off_vb / 4) as usize) as *mut u16;
        let vdata: [u16; 12] = [
            (dx + w) as u16, (dy + h) as u16, (sx + w) as u16, (sy + h) as u16,
            dx as u16, (dy + h) as u16, sx as u16, (sy + h) as u16,
            dx as u16, dy as u16, sx as u16, sy as u16,
        ];
        for i in 0..12 {
            vb.add(i).write_volatile(vdata[i]);
        }
        rcs_surf_state(batch, (off_ss_rt / 4) as usize, dst_ggtt, dst_w, dst_h, dst_pitch, 0x0C0);
        rcs_surf_state(batch, (off_ss_tex / 4) as usize, tex_ggtt, tex_w, tex_h, tex_pitch, 0x0C0);
        batch.add((off_bt / 4) as usize).write_volatile(off_ss_rt);
        batch.add((off_bt / 4 + 1) as usize).write_volatile(off_ss_tex);
        let mut o = 0usize;
        let mut emit = |batch: *mut u32, o: &mut usize, v: u32| {
            unsafe { batch.add(*o).write_volatile(v) };
            *o += 1;
        };
        emit(batch, &mut o, 0x6904_0000);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x6101_0008);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, bbase | 1);
        emit(batch, &mut o, bbase | 1); // Dynamic base (sampler/blend/CC/SF_CL: PRM vol.02b DW3)
        emit(batch, &mut o, 0);
        emit(batch, &mut o, bbase | 1);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0x790D_0002);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7818_0000);
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0x7916_0000);
        emit(batch, &mut o, 8);
        emit(batch, &mut o, 0x7830_0000);
        emit(batch, &mut o, (1u32 << 25) | (1 << 16) | 64);
        emit(batch, &mut o, 0x7831_0000);
        emit(batch, &mut o, 2 << 25);
        emit(batch, &mut o, 0x7832_0000);
        emit(batch, &mut o, 2 << 25);
        emit(batch, &mut o, 0x7833_0000);
        emit(batch, &mut o, 1 << 25);
        emit(batch, &mut o, 0x7810_0004);
        for _ in 0..5 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x781B_0005);
        for _ in 0..6 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x781C_0002);
        for _ in 0..3 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x781D_0004);
        for _ in 0..5 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7811_0005);
        for _ in 0..6 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7812_0002);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7821_0000);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7813_0005);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1 << 29);
        emit(batch, &mut o, 2 << 25);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7814_0001);
        emit(batch, &mut o, (1u32 << 29) | (1u32 << 11));
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x781E_0001);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7805_0005);
        emit(batch, &mut o, (7u32 << 29) | (1u32 << 18));
        for _ in 0..5 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7804_0001);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7824_0000);
        emit(batch, &mut o, off_blend);
        emit(batch, &mut o, 0x7823_0000);
        emit(batch, &mut o, off_ccvp);
        emit(batch, &mut o, 0x7825_0000); // DEPTH_STENCIL_STATE_POINTERS
        emit(batch, &mut o, 960); // DS zerado: depth/stencil OFF
        emit(batch, &mut o, 0x782F_0000);
        emit(batch, &mut o, off_sampler);
        emit(batch, &mut o, 0x781F_000C);
        emit(batch, &mut o, (1u32 << 22) | (1u32 << 11) | (1u32 << 4));
        for _ in 0..12 { emit(batch, &mut o, 0); }
        emit(batch, &mut o, 0x7820_0006);
        emit(batch, &mut o, off_psk);
        emit(batch, &mut o, (1u32 << 27) | (2u32 << 18));
        emit(batch, &mut o, 0);
        emit(batch, &mut o, (40u32 << 23) | (1u32 << 12) | (1u32 << 10) | (1u32 << 1));
        emit(batch, &mut o, 6u32 << 16);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7809_0005);
        emit(batch, &mut o, 1u32 << 25);
        emit(batch, &mut o, (2u32 << 28) | (2 << 24) | (2 << 20) | (2 << 16));
        emit(batch, &mut o, (1u32 << 25) | (0x0F6 << 16));
        emit(batch, &mut o, (1u32 << 28) | (1 << 24) | (2 << 20) | (3 << 16));
        emit(batch, &mut o, (1u32 << 25) | (0x0F6 << 16) | 4);
        emit(batch, &mut o, (1u32 << 28) | (1 << 24) | (2 << 20) | (3 << 16));
        emit(batch, &mut o, 0x7808_0003);
        emit(batch, &mut o, (1u32 << 14) | 8);
        emit(batch, &mut o, bbase + off_vb);
        emit(batch, &mut o, 0xFFFF_FFFF);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x782A_0000);
        emit(batch, &mut o, off_bt);
        emit(batch, &mut o, 0x7901_0002);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, ((dst_h - 1) << 16) | (dst_w - 1));
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x7B00_0005);
        emit(batch, &mut o, 0x0F << 10);
        emit(batch, &mut o, 3);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 1);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0);
        emit(batch, &mut o, 0x0500_0000);
        clflush_range(batch as *const u8, 8192);
        sfence();
        // ring: PIPE_CONTROL pre (stall+flush) + BATCH_START +
        // breadcrumb PIPE_CONTROL (fence no mailbox), em append.
        let ring = core::ptr::addr_of_mut!(RCS_RING) as *mut u32;
        let mb = core::ptr::addr_of_mut!(RCS_MAILBOX) as *mut u32;
        let seq = rcs_next_seq();
        let roff = rcs_ring_reserve(44);
        ring.add((roff / 4) as usize).write_volatile(PC_HDR);
        ring.add((roff / 4 + 1) as usize).write_volatile(PC_CS_STALL | PC_RT_FLUSH);
        ring.add((roff / 4 + 2) as usize).write_volatile(0);
        ring.add((roff / 4 + 3) as usize).write_volatile(0);
        ring.add((roff / 4 + 4) as usize).write_volatile(0x1880_0000);
        ring.add((roff / 4 + 5) as usize).write_volatile(bbase);
        rcs_emit_breadcrumb(ring, (roff / 4 + 6) as usize, seq);
        clflush_range(ring.add((roff / 4) as usize) as *const u8, 44);
        sfence();
        wr(RCS_TAIL, roff + 44);
        let t0 = rdtsc();
        loop {
            clflush_range(mb as *const u8, 4);
            if mb.read_volatile() == seq {
                RCS_BATCHES = RCS_BATCHES.wrapping_add(1);
                RCS_FENCE_OK = RCS_FENCE_OK.wrapping_add(1);
                return 0;
            }
            if rdtsc().wrapping_sub(t0) > 600_000_000 {
                return -1;
            }
            pause();
        }
    }
}

fn rcs_init() {
    unsafe {
        RCS_OK = 0;
        sl2(b"[KLOG] IGPU: RCS: init (ring+self-test)\n\0");
        let fl = ggtt_lock_acquire();
        let at = ggtt_alloc_run(8);
        if at < 0 {
            ggtt_lock_release(fl);
            sl2(b"[KLOG] IGPU: RCS: sem 8 slots GGTT livres\n\0");
            return;
        }
        let slot = at as u32;
        ggtt_lock_release(fl);
        let ring_phys = core::ptr::addr_of_mut!(RCS_RING) as u64;
        let mb_phys = core::ptr::addr_of_mut!(RCS_MAILBOX) as u64;
        let hwsp_phys = core::ptr::addr_of_mut!(RCS_HWSP) as u64;
        let fl = ggtt_lock_acquire();
        for k in 0..4u32 {
            ggtt_pte_write(slot + k, ring_phys + (k as u64) * 4096, PTE_UC);
        }
        ggtt_pte_write(slot + 4, mb_phys, PTE_WB);
        ggtt_pte_write(slot + 5, hwsp_phys, PTE_WB);
        let batch_phys = core::ptr::addr_of_mut!(RCS_BATCH) as u64;
        ggtt_pte_write(slot + 6, batch_phys, PTE_WB);
        ggtt_pte_write(slot + 7, batch_phys + 4096, PTE_WB);
        ggtt_lock_release(fl);
        RCS_RING_GGTT = slot << 12;
        RCS_MAILBOX_GGTT = (slot + 4) << 12;
        RCS_HWSP_GGTT = (slot + 5) << 12;
        RCS_BATCH_GGTT = (slot + 6) << 12;
        clflush_range(gtt_ptr().add(slot as usize) as *const u8, 8 * 4);
        sfence();
        ggtt_invalidate();
        core::ptr::write_bytes(core::ptr::addr_of_mut!(RCS_RING) as *mut u8, 0, RING_DWORDS * 4);
        core::ptr::write_bytes(core::ptr::addr_of_mut!(RCS_HWSP) as *mut u8, 0, 4096);
        sl2(b"[KLOG] IGPU: RCS phys ring=\0");
        shex((ring_phys >> 32) as u32);
        shex(ring_phys as u32);
        sl2(b" ggtt=\0");
        shex(RCS_RING_GGTT);
        sl2(b"\n\0");
        if rcs_ring_program() != 0 {
            sl2(b"[KLOG] IGPU: RCS: ring nao subiu (handshake)\n\0");
            return;
        }
        RCS_RING_UP = 1;
        let self_ok = rcs_self_test() == 0;
        if self_ok {
            RCS_OK = 1;
            sl2(b"[KLOG] IGPU: RCS batch OK (secure GGTT + flush store)\n\0");
        } else {
            sl2(b"[KLOG] IGPU: RCS self-test FALHOU (BCS segue)\n\0");
        }
        let quad_ok = rcs_quad_test() == 0;
        if quad_ok {
            sl2(b"[KLOG] IGPU: RCS quad OK (textured 64x64)\n\0");
        } else {
            sl2(b"[KLOG] IGPU: RCS quad FALHOU\n\0");
        }
        if !self_ok || !quad_ok {
            // Ring subiu mas nao passou nos testes: rebaixa a flag para
            // que as caps (rs_igpu_drv_rcs_ready) nao anunciem RCS.
            RCS_RING_UP = 0;
        }
    }
}

fn ready() -> i32 {
    unsafe {
        if FOUND != 0 && BLT_OK != 0 && BLT_DEAD == 0 {
            1
        } else {
            0
        }
    }
}

// ---------- display: plane A, cursor, vblank (PRM vol.11) ----------
// PRI_CTL 0x70180, PRI_STRIDE 0x70188, PRI_SURF 0x7019C,
// PRI_OFFSET 0x701A4, PLANE_SURFLIVE 0x701AC (leitura do que está
// sendo escaneado de fato). CUR_CTL_A 0x70080, CUR_BASE_A 0x70084,
// CUR_POS_A 0x70088. PIPEADSL 0x70000, FRAMECTR 0x70040, PIXELCTR 0x70044.
const PRI_CTL: u32 = 0x70180;
const PRI_STRIDE: u32 = 0x70188;
const PRI_SURF: u32 = 0x7019C;
const PRI_OFFSET: u32 = 0x701A4;
const PRI_SURFLIVE: u32 = 0x701AC;
const CUR_CTL_A: u32 = 0x70080;
const CUR_BASE_A: u32 = 0x70084;
const CUR_POS_A: u32 = 0x70088;

fn plane_surf_live() -> u32 {
    unsafe { rd(PRI_SURFLIVE) & 0xFFFF_F000 }
}
fn plane_set_surf(ggtt_off: u32) -> i32 {
    unsafe {
        let v = ggtt_off & 0xFFFF_F000;
        wr(PRI_SURF, v);
        let _ = rd(PRI_SURF);
        if rd(PRI_SURF) & 0xFFFF_F000 == v { 0 } else { -1 }
    }
}
fn plane_wait_live(ggtt_off: u32) -> i32 {
    unsafe {
        let v = ggtt_off & 0xFFFF_F000;
        let t0 = rdtsc();
        // Espera com IRQs LIGADAS: o chamador (present) segura o
        // GFX_LOCK com cli — esperar de cli travava timer/mouse por
        // ate ~50ms/present (jitter/flicker, HW #1042). Aqui o poll
        // roda com sti e o cli e' restaurado ao sair (o lock de
        // apresentacao continua serializando quem apresenta).
        core::arch::asm!("sti", options(nostack));
        let mut r = -1;
        loop {
            if plane_surf_live() == v {
                r = 0;
                break;
            }
            if rdtsc().wrapping_sub(t0) > 150_000_000 {
                break;
            }
            pause();
        }
        core::arch::asm!("cli", options(nostack));
        r
    }
}
fn frame_counter() -> u32 {
    unsafe {
        loop {
            let hi1 = rd(0x70040) & 0xFFFF;
            let lo = (rd(0x70044) >> 24) & 0xFF;
            let hi2 = rd(0x70040) & 0xFFFF;
            if hi1 == hi2 {
                return (hi1 << 8) | lo;
            }
        }
    }
}
static VBL_COUNT: AtomicI32 = AtomicI32::new(0);
static VBL_IRQ_OK: AtomicU32 = AtomicU32::new(0);

fn wait_vblank(frame_now: u32) -> i32 {
    if frame_now == 0 {
        return -1;
    }
    let use_irq = VBL_IRQ_OK.load(Ordering::Relaxed) != 0;
    let ev0 = VBL_COUNT.load(Ordering::Acquire);
    let t0 = rdtsc();
    loop {
        if use_irq && VBL_COUNT.load(Ordering::Acquire) != ev0 {
            return 0;
        }
        if frame_counter() != frame_now {
            return 0;
        }
        if rdtsc().wrapping_sub(t0) > 150_000_000 {
            return -1;
        }
        pause();
    }
}

/// Adoção do plane primário com os valores que o GOP deixou:
/// valida ctl/stride/offset/surf, regrava na ordem segura
/// stride -> offset -> ctl -> surf e confere readback.
/// eff = surf + yoff*stride + xoff*4 (primeiro pixel escaneado).
fn plane_adopt() -> i32 {
    unsafe {
        let ctl = rd(PRI_CTL);
        let stride = rd(PRI_STRIDE);
        let off = rd(PRI_OFFSET);
        let surf = rd(PRI_SURF) & 0xFFFF_F000;
        let stride_bytes = stride & 0x0000_FFC0;
        let fmt = (ctl >> 26) & 0xF; // 6 = 32bpp BGRX (vol.11 PRI_CTL)
        let ox = off & 0x1FFF;
        let oy = (off >> 16) & 0xFFF;
        let eff = surf as u64 + oy as u64 * stride_bytes as u64 + ox as u64 * 4;
        FB_GGTT_OFF = eff as u32;
        sl2(b"[KLOG] IGPU: plane primario CTL=\0");
        shex(ctl);
        sl2(b" STRIDE=\0");
        shex(stride);
        sl2(b" pitch=\0");
        sdec2(stride_bytes);
        sl2(b" OFF=\0");
        shex(off);
        sl2(b" SURF=\0");
        shex(surf);
        sl2(b" fb_ggtt=\0");
        shex(FB_GGTT_OFF);
        sl2(b"\n\0");
        if ctl & 0x8000_0000 == 0
            || fmt != 6
            || ctl & (1u32 << 10) != 0 // tiled
            || ctl & (1u32 << 14) != 0
            || stride_bytes == 0
            || stride_bytes > 32768
            || stride & !0x0000_FFC0u32 != 0
        {
            sl2(b"[KLOG] IGPU: plane primario nao adotado (config inesperada)\n\0");
            return 1;
        }
        wr(PRI_STRIDE, stride_bytes);
        wr(PRI_OFFSET, off);
        wr(PRI_CTL, ctl & !(1u32 << 9)); // bit9 async flip: linear nao suporta (PRM)
        wr(PRI_SURF, surf);
        let _ = rd(PRI_SURF);
        if rd(PRI_CTL) == (ctl & !(1u32 << 9))
            && rd(PRI_STRIDE) == stride_bytes
            && rd(PRI_OFFSET) == off
            && rd(PRI_SURF) & 0xFFFF_F000 == surf
        {
            PRI_ADOPTED = 1;
            sl2(b"[KLOG] IGPU: plane primario adotado (mesmos valores do GOP)\n\0");
            0
        } else {
            // Rollback (padrao D044 do SaguiOS): devolve os valores do GOP.
            wr(PRI_STRIDE, stride);
            wr(PRI_OFFSET, off);
            wr(PRI_CTL, ctl);
            wr(PRI_SURF, surf);
            let _ = rd(PRI_SURF);
            sl2(b"[KLOG] IGPU: plane primario: readback difere (GOP restaurado)\n\0");
            2
        }
    }
}

/// Evasão de vblank: se o scanline está nas últimas 8 linhas do
/// visível, espera passar a janela do latch (vol.11: PRI_SURF é
/// latcheado no vblank). A altura visivel vem de PIPE_VBLANK_A
/// (0x60010, bits 12:0 = ultima linha ativa, PRM vol02c) — nao mais
/// hardcoded para painel de 768 linhas.
fn plane_evade_vblank() -> i32 {
    unsafe {
        let vact = rd(0x60010) & 0x1FFF; // Vertical Blank Start = ultima linha visivel
        let win_start = if vact >= 7 { vact - 7 } else { 0 };
        let t0 = rdtsc();
        loop {
            let dsl = rd(0x70000) & 0x1FFF; // PIPEADSL
            if dsl < win_start || dsl > vact {
                return 0;
            }
            if rdtsc().wrapping_sub(t0) > 20_000_000 {
                return -1;
            }
            pause();
        }
    }
}

// cursor HW 64x64 ARGB
static mut CUR_PAGES: [Page4096; 4] = [Page4096([0; 1024]); 4];

fn cur_pixel(x: i32, y: i32) -> *mut u32 {
    // imagem 64x64 ARGB em 4 páginas contíguas (pitch 256B)
    unsafe {
        let base = core::ptr::addr_of_mut!(CUR_PAGES) as *mut u32;
        base.add((y * 64 + x) as usize)
    }
}
fn cursor_pos_pack(x: i32, y: i32) -> u32 {
    let mut v: u32 = 0;
    if y < 0 {
        v |= 1u32 << 31;
        v |= (y.wrapping_neg() as u32 & 0xFFF) << 16;
    } else {
        v |= (y as u32 & 0xFFF) << 16;
    }
    if x < 0 {
        v |= 1u32 << 15;
        v |= x.wrapping_neg() as u32 & 0x1FFF;
    } else {
        v |= x as u32 & 0x1FFF;
    }
    v
}
/// Seta padrao do cursor HW: poligono classico (ponta no hotspot
/// 0,0) rasterizado por scanline — interior branco, contorno preto,
/// alfa cheio; fora do poligono, transparente. Substitui a antiga
/// tabela de cobertura 10x16 (cursor miudo e escuro no HW #1034).
fn cursor_draw_arrow() {
    // vertices (x,y) da seta; ponta em (0,0), cauda embaixo a direita
    const PTS: [(i32, i32); 7] = [(0, 0), (0, 18), (5, 13), (8, 20), (10, 19), (7, 12), (13, 12)];
    // centro do pixel em coords dobradas (2*v+1), sem float
    let inside = |px: i32, py: i32| -> bool {
        let (cx, cy) = (2 * px + 1, 2 * py + 1);
        let mut crossings = 0;
        for e in 0..7 {
            let (x1, y1) = PTS[e];
            let (x2, y2) = PTS[(e + 1) % 7];
            let (x1, y1, x2, y2) = (2 * x1, 2 * y1, 2 * x2, 2 * y2);
            if (cy >= y1.min(y2) && cy < y1.max(y2)) || (cy >= y2.min(y1) && cy < y2.max(y1)) {
                // x_int num/den comparado a cx sem divisao
                let (xn, xd) = ((x1 as i64) * ((y2 - y1) as i64) + ((cy - y1) as i64) * ((x2 - x1) as i64),
                                (y2 - y1) as i64);
                let (xn, xd) = if xd < 0 { (-xn, -xd) } else { (xn, xd) };
                if (cx as i64) * xd < xn {
                    crossings += 1;
                }
            }
        }
        crossings & 1 == 1
    };
    for y in 0..24i32 {
        for x in 0..16i32 {
            if !inside(x, y) {
                continue;
            }
            let edge = !inside(x - 1, y) || !inside(x + 1, y) || !inside(x, y - 1) || !inside(x, y + 1);
            let cor = if edge { 0xFF00_0000 } else { 0xFFFF_FFFF };
            unsafe { cur_pixel(x, y).write_volatile(cor) };
        }
    }
}

fn cursor_init() {
    unsafe {
        if MMIO_BASE.is_null() || GGTT_READY == 0 {
            return;
        }
        let fl = ggtt_lock_acquire();
        let at = ggtt_alloc_run(4);
        if at < 0 {
            ggtt_lock_release(fl);
            sl2(b"[KLOG] IGPU: cursor HW: sem 4 slots GGTT livres\n\0");
            return;
        }
        let slot = at as u32;
        ggtt_lock_release(fl);
        for k in 0..4u32 {
            let pg = core::ptr::addr_of_mut!(CUR_PAGES[k as usize]) as *mut u8;
            core::ptr::write_bytes(pg, 0, 4096);
        }
        cursor_draw_arrow();
        for k in 0..4u32 {
            clflush_range(core::ptr::addr_of_mut!(CUR_PAGES[k as usize]) as *const u8, 4096);
        }
        let fl = ggtt_lock_acquire();
        for k in 0..4u32 {
            let phys = core::ptr::addr_of_mut!(CUR_PAGES[k as usize]) as u64;
            ggtt_pte_write(slot + k, phys, PTE_UC);
        }
        ggtt_lock_release(fl);
        clflush_range(gtt_ptr().add(slot as usize) as *const u8, 16);
        sfence();
        ggtt_invalidate();
        // ordem vol.11: CTL, POS, BASE por último (BASE arma o update)
        wr(CUR_CTL_A, 0x27);
        wr(CUR_POS_A, (100u32 << 16) | 100u32);
        wr(CUR_BASE_A, slot << 12);
        let _ = rd(CUR_CTL_A);
        CUR_ACTIVE = 1;
        sl2(b"[KLOG] IGPU: cursor HW ativo slot=\0");
        sdec2(slot);
        sl2(b" CTL=\0");
        shex(rd(0x70080));
        sl2(b" BASE=\0");
        shex(rd(0x70084));
        sl2(b"\n\0");
    }
}

// ---------- backlight PCH + power well display + RPS ----------

const BLC_CTL2: u32 = 0xC8254; // PCH PWM: [31:16] período, [15:0] duty
fn backlight_set(pct_in: i32) -> i32 {
    unsafe {
        let pct = pct_in.clamp(0, 100) as u32;
        let ctl2 = rd(BLC_CTL2);
        let period = (ctl2 >> 16) & 0xFFFF;
        if period == 0 {
            return -1;
        }
        let mut duty = ((period as u64 * pct as u64) / 100) as u32;
        if duty > period {
            duty = period;
        }
        wr(BLC_CTL2, (ctl2 & 0xFFFF_0000) | (duty & 0xFFFF));
        0
    }
}
fn backlight_get() -> i32 {
    unsafe {
        let ctl2 = rd(BLC_CTL2);
        let period = (ctl2 >> 16) & 0xFFFF;
        if period == 0 {
            return -1;
        }
        ((ctl2 & 0xFFFF) * 100 / period) as i32
    }
}
fn pw_gt_wr(off: u32, v: u32) {
    unsafe {
        for _ in 0..20000 {
            if rd(0x120008) & 0x7F > 20 {
                break;
            }
            pause();
        }
        wr(off, v);
    }
}
fn pw_get() -> i32 {
    unsafe {
        let first = PW_REFS == 0;
        PW_REFS += 1;
        if first {
            pw_gt_wr(0x45404, rd(0x45404) | (2u32 << 30));
            let t0 = rdtsc();
            let mut pw_ok = false;
            while rd(0x45400) & (1u32 << 30) == 0 {
                if rdtsc().wrapping_sub(t0) > 300_000_000 {
                    break;
                }
                pause();
                pw_ok = rd(0x45400) & (1u32 << 30) != 0;
            }
            pw_ok = pw_ok || (rd(0x45400) & (1u32 << 30) != 0);
            if pw_ok {
                sl2(b"[KLOG] IGPU: power well display ON (driver req)\n\0");
            } else {
                sl2(b"[KLOG] IGPU: power well display NAO ligou (timeout)\n\0");
            }
            1
        } else {
            0
        }
    }
}
fn pw_put() -> i32 {
    unsafe {
        if PW_REFS <= 0 {
            return 0;
        }
        PW_REFS -= 1;
        if PW_REFS == 0 {
            pw_gt_wr(0x45404, rd(0x45404) & !(2u32 << 30));
            let t0 = rdtsc();
            while rd(0x45400) & (1u32 << 30) != 0 {
                if rdtsc().wrapping_sub(t0) > 300_000_000 {
                    break;
                }
                pause();
            }
            1
        } else {
            0
        }
    }
}
static mut RPS_CUR_MHZ: u32 = 0;
static mut RCS_BATCHES: u32 = 0;
static mut RCS_FENCE_OK: u32 = 0;
fn rps_request(mhz: u32) -> u32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() || id_supported(DEV_ID) == 0 {
            return 0;
        }
        let mhz = mhz.clamp(200, 1200);
        let ratio = mhz / 50;
        gt_forcewake();
        // Sequencia i915 gen6_rps_enable/rps_set_power + coreboot
        // gma_pm_init_haswell: thresholds/EI/timeout ANTES do pedido,
        // RPNSWREQ antes do RP_CONTROL (com bit11 MEDIA_TURBO = 0xD92).
        // Sem isso a maquina de estados nunca sai do clock da BIOS
        // (400 MHz lido no HW) e o pedido e' ignorado.
        wr(0xA010, 50_000); // RP_DOWN_TIMEOUT
        wr(0xA02C, 0xe808); // RP_UP_THRESHOLD
        wr(0xA030, 0x3bd08); // RP_DOWN_THRESHOLD
        wr(0xA068, 0x101d0); // RP_UP_EI
        wr(0xA06C, 0x55730); // RP_DOWN_EI
        wr(0xA070, 0xa); // RP_IDLE_HYSTERSIS
        wr(0xA008, ratio << 24); // GEN6_RPNSWREQ (HSW_FREQ)
        let _ = rd(0xA008);
        // GEN6_RP_CONTROL: MEDIA_TURBO | HW_NORMAL | IS_GFX | ENABLE |
        // UP_BUSY_AVG | DOWN_IDLE_AVG (= 0xD92 do i915).
        wr(0xA024, (1u32 << 11) | (2u32 << 9) | (1u32 << 8) | (1u32 << 7) | (2u32 << 3) | 2);
        let _ = rd(0xA024);
        sl2(b"[KLOG] IGPU: RPS A024=");
        shex(rd(0xA024));
        sl2(b"[KLOG] IGPU: RPS A008=");
        shex(rd(0xA008));
        sl2(b"[KLOG] IGPU: RPS A01C=");
        shex(rd(0xA01C));
        let cagf = (rd(0xA01C) >> 7) & 0x7F; // GEN6_RPSTAT1 (HSW CAGF_MASK)
        RPS_CUR_MHZ = cagf * 50;
        RPS_CUR_MHZ
    }
}

// ---------- vblank IRQ (DE baseline + MSI) ----------

const DEISR: u32 = 0x44000;
const DEIMR: u32 = 0x44004;
const DEIIR: u32 = 0x44008;
const DEIER: u32 = 0x4400C;
const DE_MASTER: u32 = 1u32 << 31;
const DE_PIPEA_VBL: u32 = 1u32 << 0;
// DEISR mantido p/ referência do bloco DE (0x44000)
#[allow(dead_code)]
const DEISR_REF: u32 = DEISR;

fn vblank_irq_init() -> i32 {
    unsafe {
        let status = (pci32(0x04) >> 16) & 0xFFFF;
        if status & (1u32 << 4) == 0 {
            sl2(b"[KLOG] IGPU: vblank IRQ: sem cap list, poll mantido\n\0");
            return 0;
        }
        let mut cap = (pci32(0x34) & 0xFF) & 0xFC;
        let mut msi = 0u32;
        for _ in 0..48 {
            if cap < 0x40 {
                break;
            }
            let dw = pci32(cap);
            if dw & 0xFF == 0x05 {
                msi = cap;
                break;
            }
            cap = ((dw >> 8) & 0xFF) & 0xFC;
        }
        if msi == 0 {
            sl2(b"[KLOG] IGPU: vblank IRQ: sem MSI cap, poll mantido\n\0");
            return 0;
        }
        let mc = pci32(msi);
        let is64 = (mc >> 23) & 1;
        let data: u32 = 50; // vetor 50, edge, físico, destino CPU0
        let addr_lo: u32 = 0xFEE0_0000;
        k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, msi + 4, addr_lo);
        if is64 != 0 {
            k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, msi + 8, 0);
            k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, msi + 12, data);
        } else {
            k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, msi + 8, data);
        }
        let mc2 = pci32(msi);
        k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, msi, mc2 | 1);
        let _ = rd(DEIIR);
        wr(DEIMR, !(DE_MASTER | DE_PIPEA_VBL)); // IMR invertido: 0 = não mascarado
        let _ = rd(DEIMR);
        wr(DEIER, rd(DEIER) | DE_MASTER | DE_PIPEA_VBL);
        let _ = rd(DEIER);
        if pci32(msi) & 1 == 0 {
            sl2(b"[KLOG] IGPU: vblank IRQ: MSI nao habilitou, poll mantido\n\0");
            return 0;
        }
        VBL_IRQ_OK.store(1, Ordering::Release);
        sl2(b"[KLOG] IGPU: vblank IRQ MSI vec50 ativo (DE PIPEA)\n\0");
        1
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_vblank_irq_handler() {
    unsafe {
        if MMIO_BASE.is_null() {
            return;
        }
        let iir = rd(DEIIR);
        if iir & DE_PIPEA_VBL != 0 {
            VBL_COUNT.fetch_add(1, Ordering::Release);
            wr(DEIIR, DE_PIPEA_VBL);
        }
    }
}

// ---------- probe / init ----------

fn bar_size_probe(reg: u32) -> u64 {
    unsafe {
        let orig = pci32(reg);
        k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, reg, 0xFFFF_FFF0);
        let mask = pci32(reg);
        k_pci_write(GPU_BUS, GPU_DEV, GPU_FUNC, reg, orig);
        let m = (mask & !0xFu32) as u64;
        let size = (!m).wrapping_add(1);
        if size == 0 || size > 16 * 1024 * 1024 {
            4 * 1024 * 1024
        } else {
            size
        }
    }
}

/// Decodifica o GGC (PCI 0x50, vol.12): GMS[7:3] -> stolen,
/// GGMS[9:8] -> GSM (tabela da GGTT). Devolve nº de entradas PTE.
fn decode_ggc() -> u32 {
    unsafe {
        const GMS_MB: [u32; 17] = [
            0, 32, 64, 96, 128, 160, 192, 224, 256, 288, 320, 352, 384, 416, 448, 480, 512,
        ];
        let ggc = pci32(0x50) & 0xFFFF;
        let bdsm = pci32(0x5C);
        let msac = pci32(0x62);
        let bgsm = pci32(0x70);
        let gms = ((ggc >> 3) & 0x1F) as usize;
        let gms_mb = if gms <= 16 { GMS_MB[gms] } else { 512 };
        STOLEN_MB = gms_mb;
        let ggms = (ggc >> 8) & 0x3;
        sl2(b"[KLOG] IGPU: GGC=\0");
        shex(ggc);
        sl2(b" GMS(stolen)=\0");
        sdec2(gms_mb);
        sl2(b"MB GGMS(GSM)=\0");
        sdec2(ggms);
        sl2(b"MB\n\0");
        sl2(b"[KLOG] IGPU: BDSM=\0");
        shex(bdsm);
        sl2(b" stolen_phys=\0");
        shex(bdsm & 0xFFF0_0000);
        sl2(b" MSAC=\0");
        shex(msac);
        sl2(b" BGSM(pci)=\0");
        shex(bgsm);
        sl2(b"\n\0");
        // GSM de ggms MB -> entradas = MB*1MB/4 (PTE DWord)
        match ggms {
            1 => 262_144,
            2 => 524_288,
            _ => GGTT_CAP_ENTRIES, // 0/reservado: capa na janela varrida
        }
    }
}

fn drv_init(blt_test: i32) {
    unsafe {
        if KAPI.is_null() {
            return;
        }
        FOUND = 0;
        DEV_ID = 0;
        BAR0_ADDR = 0;
        MMIO_BASE = core::ptr::null_mut();
        MMIO_SIZE = 0;
        BLT_OK = 0;
        BLT_DEAD = 0;
        GGTT_READY = 0;
        // scan PCI: vendor Intel + classe 0x03 (VGA)
        let (mut fb, mut fd, mut ff, mut fdev) = (0u8, 0u8, 0u8, 0u16);
        let mut found_dev = false;
        'scan: for b in 0..256u32 {
            for d in 0..32u32 {
                for f in 0..8u32 {
                    let id = k_pci_read(b as u8, d as u8, f as u8, 0);
                    if (id & 0xFFFF) == 0xFFFF || (id & 0xFFFF) != 0x8086 {
                        continue;
                    }
                    let cl = k_pci_read(b as u8, d as u8, f as u8, 0x08);
                    if ((cl >> 24) & 0xFF) != 0x03 {
                        continue;
                    }
                    fb = b as u8;
                    fd = d as u8;
                    ff = f as u8;
                    fdev = (id >> 16) as u16;
                    found_dev = true;
                    break 'scan;
                }
            }
        }
        if !found_dev {
            sl2(b"[KLOG] IGPU: nenhuma Intel VGA encontrada\n\0");
            return;
        }
        FOUND = 1;
        DEV_ID = fdev;
        GPU_BUS = fb;
        GPU_DEV = fd;
        GPU_FUNC = ff;
        // Memory Space + Bus Master
        let mut cmd = pci32(0x04);
        cmd |= 0x6;
        k_pci_write(fb, fd, ff, 0x04, cmd);
        // BAR0 (GTTMMADR, 64-bit em 0x10 — vol.12)
        let b0 = pci32(0x10);
        let b1 = pci32(0x14);
        BAR0_ADDR = (b0 & !0xFu32) as u64;
        if b0 & 0x6 == 0x4 {
            BAR0_ADDR |= (b1 as u64) << 32;
        }
        MMIO_SIZE = bar_size_probe(0x10);
        MMIO_BASE = k_mmio_map(BAR0_ADDR, MMIO_SIZE as u32);
        sl2(b"[KLOG] IGPU: Intel encontrada: \0");
        sl2(model_name(DEV_ID).as_bytes());
        sl2(b" devid=\0");
        shex(DEV_ID as u32);
        sl2(b" bar0=\0");
        shex((BAR0_ADDR >> 32) as u32);
        shex(BAR0_ADDR as u32);
        sl2(b" size=\0");
        shex(MMIO_SIZE as u32);
        sl2(b"\n\0");
        if id_supported(DEV_ID) == 0 {
            sl2(b"[KLOG] IGPU: geracao nao suportada (so Haswell/CrystalWell por enquanto) - fallback software total, nenhum registrador programado\n\0");
            return;
        }
        let entries = decode_ggc();
        if MMIO_BASE.is_null() {
            return;
        }
        ggtt_init(entries);
        if blt_test != 0 {
            plane_adopt();
            sl2(b"[KLOG] IGPU: diag SURFLIVE_A=\0");
            shex(rd(PRI_SURFLIVE));
            sl2(b" PIPEACONF=\0");
            shex(rd(0x70008));
            sl2(b" TRANSEDPCONF=\0");
            shex(rd(0x6F008));
            sl2(b"\n\0");
        } else {
            sl2(b"[KLOG] IGPU: plane primario nao adotado (cmdline igpu_blt=0)\n\0");
        }
        cursor_init();
        if blt_test != 0 {
            bcs_init();
            rcs_init();
        } else {
            sl2(b"[KLOG] IGPU: blitter BCS desativado (cmdline igpu_blt=0)\n\0");
        }
        {
            let bc1 = rd(0xC8250);
            let bc2 = rd(BLC_CTL2);
            sl2(b"[KLOG] IGPU: backlight PCH CTL1=\0");
            shex(bc1);
            sl2(b" CTL2=\0");
            shex(bc2);
            sl2(b" brilho=\0");
            sdec2(if backlight_get() < 0 { 0 } else { backlight_get() as u32 });
            sl2(b"%\n\0");
        }
        let _ = pw_get();
        if blt_test != 0 {
            let _ = vblank_irq_init();
        }
        let gt_mhz = rps_request(1150);
        sl2(b"[KLOG] IGPU: GT freq pedida=1150 atual=\0");
        sdec2(gt_mhz);
        sl2(b"MHz\n\0");
        sl2(b"[KLOG] IGPU: probe concluido (driver PRM)\n\0");
    }
}

// ---------- exports p/ o shim do kernel ----------

#[no_mangle]
pub extern "C" fn rs_igpu_drv_init(blt_test: i32) {
    drv_init(blt_test);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_present() -> i32 {
    unsafe { FOUND }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_device_id() -> u16 {
    unsafe { DEV_ID }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_model_name() -> *const u8 {
    unsafe {
        if DEV_ID != 0 {
            model_name(DEV_ID).as_ptr()
        } else {
            core::ptr::null()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_backlight_set(pct: i32) -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() || id_supported(DEV_ID) == 0 {
            return -1;
        }
        backlight_set(pct)
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_backlight_get() -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() {
            -1
        } else {
            backlight_get()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_stats(free_out: *mut u32, total_out: *mut u32, stolen_out: *mut u32) {
    unsafe {
        if !free_out.is_null() {
            *free_out = if GGTT_READY != 0 { ggtt_free_count() } else { 0 };
        }
        if !total_out.is_null() {
            *total_out = if FOUND != 0 { GGTT_ENTRIES } else { 0 };
        }
        if !stolen_out.is_null() {
            *stolen_out = if FOUND != 0 { STOLEN_MB } else { 0 };
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_pw_get() -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() {
            -1
        } else {
            pw_get()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_pw_put() {
    unsafe {
        if FOUND != 0 && !MMIO_BASE.is_null() && pw_put() == 1 {
            sl2(b"[KLOG] IGPU: power well display OFF (driver req removido)\n\0");
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_frame_counter() -> u32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() {
            0
        } else {
            frame_counter()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_wait_vblank(frame_now: u32) -> i32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() {
            -1
        } else {
            wait_vblank(frame_now)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_bar0() -> u64 {
    unsafe { BAR0_ADDR }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_mmio() -> *mut u8 {
    unsafe { MMIO_BASE }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_mmio_read32(reg: u32) -> u32 {
    unsafe {
        if MMIO_BASE.is_null() {
            0
        } else {
            mrd(MMIO_BASE, reg)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_mmio_write32(reg: u32, val: u32) {
    unsafe {
        if !MMIO_BASE.is_null() {
            mwr(MMIO_BASE, reg, val);
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_cursor_active() -> i32 {
    unsafe { CUR_ACTIVE }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_cursor_set_pos(x: i32, y: i32) {
    unsafe {
        if CUR_ACTIVE != 0 && !MMIO_BASE.is_null() {
            wr(CUR_POS_A, cursor_pos_pack(x, y));
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ready() -> i32 {
    ready()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_recover() -> i32 {
    unsafe {
        BLT_DEAD = 0;
    }
    let _ = try_recover();
    ready()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_fb_ggtt_offset() -> u32 {
    unsafe { FB_GGTT_OFF }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_set_surf(ggtt_off: u32) -> i32 {
    unsafe {
        if MMIO_BASE.is_null() {
            -1
        } else {
            plane_set_surf(ggtt_off)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_surf_live() -> u32 {
    unsafe {
        if MMIO_BASE.is_null() {
            0
        } else {
            plane_surf_live()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_evade_vblank() -> i32 {
    unsafe {
        if MMIO_BASE.is_null() {
            -1
        } else {
            plane_evade_vblank()
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_wait_live(ggtt_off: u32) -> i32 {
    unsafe {
        if MMIO_BASE.is_null() {
            -1
        } else {
            plane_wait_live(ggtt_off)
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_plane_adopted() -> i32 {
    unsafe { PRI_ADOPTED }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_map_pages(phys: *const u64, npages: u32) -> u32 {
    // winbufs/caches: WB-LLC (coerente com a CPU)
    ggtt_map_array(phys, npages, PTE_WB)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_map_scanout(phys: *const u64, npages: u32) -> u32 {
    // scanout (flip): UC — o display engine lê da DRAM neste HW
    ggtt_map_array(phys, npages, PTE_UC)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_ggtt_unmap(ggtt_off: u32, npages: u32) {
    ggtt_unmap_range(ggtt_off, npages);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_copy_rect(
    dst: u32,
    dpitch: u32,
    dx: i32,
    dy: i32,
    src: u32,
    spitch: u32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
) -> i32 {
    if ready() == 0 {
        return -1;
    }
    unsafe {
        if blt_begin() != 0 {
            return -1;
        }
        emit_copy(dst, dpitch, dx, dy, sx, sy, w, h, src, spitch);
        if blt_end() != 0 {
            return -1;
        }
        if wait_fence_ns(0, true) <= 0 {
            -1
        } else {
            0
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_begin() -> i32 {
    if ready() == 0 {
        return -1;
    }
    blt_begin()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_emit_copy(
    dst: u32,
    dpitch: u32,
    dx: i32,
    dy: i32,
    src: u32,
    spitch: u32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
) {
    emit_copy(dst, dpitch, dx, dy, sx, sy, w, h, src, spitch);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_emit_fill(dst: u32, pitch: u32, x: i32, y: i32, w: i32, h: i32, cor: u32) {
    emit_fill(dst, pitch, x, y, w, h, cor);
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_end_fence() -> u32 {
    unsafe {
        if blt_end() != 0 {
            0
        } else {
            LAST_FENCE
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_end() -> i32 {
    blt_end()
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_wait_idle() -> i32 {
    if ready() == 0 {
        -1
    } else {
        wait_fence_ns(0, true)
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_wait_fence(seq: u32) -> i32 {
    if ready() == 0 {
        -1
    } else {
        wait_fence_ns(seq, true)
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_fence_done(seq: u32) -> i32 {
    fence_done(seq)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_rps_request(mhz: u32) -> u32 {
    rps_request(mhz)
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_rps_freq() -> u32 {
    unsafe { RPS_CUR_MHZ }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_freq_atual_mhz() -> u32 {
    unsafe {
        if FOUND == 0 || MMIO_BASE.is_null() {
            return 0;
        }
        gt_forcewake();
        let val = rd(0xA01C);
        let cagf = (val >> 7) & 0x7F;
        cagf * 50
    }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_rcs_batches() -> u32 {
    unsafe { RCS_BATCHES }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_rcs_fence_ok() -> u32 {
    unsafe { RCS_FENCE_OK }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_busy_cycles() -> u64 {
    account_busy();
    unsafe { BUSY_CYCLES }
}

// ---------- entry do modulo .drv (contrato attic) ----------

#[repr(C)]
pub struct IgpuExports {
    pub init: usize,
    pub present: usize,
    pub device_id: usize,
    pub model_name: usize,
    pub backlight_set: usize,
    pub backlight_get: usize,
    pub ggtt_stats: usize,
    pub pw_get: usize,
    pub pw_put: usize,
    pub frame_counter: usize,
    pub wait_vblank: usize,
    pub bar0: usize,
    pub mmio: usize,
    pub mmio_read32: usize,
    pub mmio_write32: usize,
    pub cursor_active: usize,
    pub cursor_set_pos: usize,
    pub ready: usize,
    pub recover: usize,
    pub fb_ggtt_offset: usize,
    pub plane_set_surf: usize,
    pub plane_surf_live: usize,
    pub plane_wait_live: usize,
    pub plane_evade_vblank: usize,
    pub plane_adopted: usize,
    pub ggtt_map_pages: usize,
    pub ggtt_map_scanout: usize,
    pub ggtt_unmap: usize,
    pub copy_rect: usize,
    pub begin: usize,
    pub emit_copy: usize,
    pub emit_fill: usize,
    pub end_fence: usize,
    pub end: usize,
    pub wait_idle: usize,
    pub wait_fence: usize,
    pub fence_done: usize,
    pub busy_cycles: usize,
    pub vblank_irq_handler: usize,
    pub rps_request: usize,
    pub rps_freq: usize,
    pub rcs_ready: usize,
    pub rcs_draw_quad: usize,
    pub freq_atual_mhz: usize,
    pub rcs_batches: usize,
    pub rcs_fence_ok: usize,
}

static mut EXPORTS: IgpuExports = IgpuExports {
    init: 0,
    present: 0,
    device_id: 0,
    model_name: 0,
    backlight_set: 0,
    backlight_get: 0,
    ggtt_stats: 0,
    pw_get: 0,
    pw_put: 0,
    frame_counter: 0,
    wait_vblank: 0,
    bar0: 0,
    mmio: 0,
    mmio_read32: 0,
    mmio_write32: 0,
    cursor_active: 0,
    cursor_set_pos: 0,
    ready: 0,
    recover: 0,
    fb_ggtt_offset: 0,
    plane_set_surf: 0,
    plane_surf_live: 0,
    plane_wait_live: 0,
    plane_evade_vblank: 0,
    plane_adopted: 0,
    ggtt_map_pages: 0,
    ggtt_map_scanout: 0,
    ggtt_unmap: 0,
    copy_rect: 0,
    begin: 0,
    emit_copy: 0,
    emit_fill: 0,
    end_fence: 0,
    end: 0,
    wait_idle: 0,
    wait_fence: 0,
    fence_done: 0,
    busy_cycles: 0,
    vblank_irq_handler: 0,
    rps_request: 0,
    rps_freq: 0,
    rcs_ready: 0,
    rcs_draw_quad: 0,
    freq_atual_mhz: 0,
    rcs_batches: 0,
    rcs_fence_ok: 0,
};

#[no_mangle]
pub extern "C" fn rs_igpu_drv_rcs_ready() -> i32 {
    unsafe { RCS_RING_UP }
}
#[no_mangle]
pub extern "C" fn rs_igpu_drv_rcs_draw_quad(
    dst_ggtt: u32, dst_pitch: u32, dst_w: u32, dst_h: u32,
    tex_ggtt: u32, tex_pitch: u32, tex_w: u32, tex_h: u32,
    dx: i32, dy: i32, sx: i32, sy: i32, w: i32, h: i32,
) -> i32 {
    rcs_draw_quad_impl(dst_ggtt, dst_pitch, dst_w, dst_h, tex_ggtt, tex_pitch, tex_w, tex_h, dx, dy, sx, sy, w, h)
}

#[no_mangle]
pub extern "C" fn module_entry(api_in: *const KernelApi) -> i32 {
    unsafe {
        if api_in.is_null() {
            return -1;
        }
        KAPI = api_in;
        let e = &mut *(&raw mut EXPORTS);
        e.init = rs_igpu_drv_init as usize;
        e.present = rs_igpu_drv_present as usize;
        e.device_id = rs_igpu_drv_device_id as usize;
        e.model_name = rs_igpu_drv_model_name as usize;
        e.backlight_set = rs_igpu_drv_backlight_set as usize;
        e.backlight_get = rs_igpu_drv_backlight_get as usize;
        e.ggtt_stats = rs_igpu_drv_ggtt_stats as usize;
        e.pw_get = rs_igpu_drv_pw_get as usize;
        e.pw_put = rs_igpu_drv_pw_put as usize;
        e.frame_counter = rs_igpu_drv_frame_counter as usize;
        e.wait_vblank = rs_igpu_drv_wait_vblank as usize;
        e.bar0 = rs_igpu_drv_bar0 as usize;
        e.mmio = rs_igpu_drv_mmio as usize;
        e.mmio_read32 = rs_igpu_drv_mmio_read32 as usize;
        e.mmio_write32 = rs_igpu_drv_mmio_write32 as usize;
        e.cursor_active = rs_igpu_drv_cursor_active as usize;
        e.cursor_set_pos = rs_igpu_drv_cursor_set_pos as usize;
        e.ready = rs_igpu_drv_ready as usize;
        e.recover = rs_igpu_drv_recover as usize;
        e.fb_ggtt_offset = rs_igpu_drv_fb_ggtt_offset as usize;
        e.plane_set_surf = rs_igpu_drv_plane_set_surf as usize;
        e.plane_surf_live = rs_igpu_drv_plane_surf_live as usize;
        e.plane_evade_vblank = rs_igpu_drv_plane_evade_vblank as usize;
        e.plane_wait_live = rs_igpu_drv_plane_wait_live as usize;
        e.plane_adopted = rs_igpu_drv_plane_adopted as usize;
        e.ggtt_map_pages = rs_igpu_drv_ggtt_map_pages as usize;
        e.ggtt_map_scanout = rs_igpu_drv_ggtt_map_scanout as usize;
        e.ggtt_unmap = rs_igpu_drv_ggtt_unmap as usize;
        e.copy_rect = rs_igpu_drv_copy_rect as usize;
        e.begin = rs_igpu_drv_begin as usize;
        e.emit_copy = rs_igpu_drv_emit_copy as usize;
        e.emit_fill = rs_igpu_drv_emit_fill as usize;
        e.end_fence = rs_igpu_drv_end_fence as usize;
        e.end = rs_igpu_drv_end as usize;
        e.wait_idle = rs_igpu_drv_wait_idle as usize;
        e.wait_fence = rs_igpu_drv_wait_fence as usize;
        e.fence_done = rs_igpu_drv_fence_done as usize;
        e.busy_cycles = rs_igpu_drv_busy_cycles as usize;
        e.vblank_irq_handler = rs_igpu_drv_vblank_irq_handler as usize;
        e.rcs_ready = rs_igpu_drv_rcs_ready as usize;
        e.rcs_draw_quad = rs_igpu_drv_rcs_draw_quad as usize;
        e.rps_request = rs_igpu_drv_rps_request as usize;
        e.rps_freq = rs_igpu_drv_rps_freq as usize;
        let reg: unsafe extern "C" fn(*const IgpuExports) =
            core::mem::transmute((*api_in).igpu_register);
        reg(&raw const EXPORTS);
        0
    }
}
