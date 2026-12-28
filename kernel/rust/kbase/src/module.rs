//! Loader de drivers `.drv` (porta de module.c, contrato attic):
//! header 64B + CRC32 + corpo flat base-0 + RTAB obrigatória,
//! bump allocator em região identidade, entry(kernel_api_t*).
//! Falha de um .drv não derruba o boot (BasicGfx embutido cobre).

use crate::heap;
use crate::kstring;
use crate::pci;
use crate::serial;
use crate::timer;
use crate::vmm;

const MOD_MAGIC: u32 = 0x4D4F_4455;
const MOD_VERSION: u32 = 1;
const MOD_MAX: usize = 32;
const HEADER_SIZE: usize = 64;
const MODULE_LOAD_ADDR: u64 = 0x0200_0000;
const MODULE_REGION_SIZE: u64 = 32 * 1024 * 1024;
const DRV_FILE_MAX: u32 = 16 * 1024 * 1024;

#[repr(C, packed)]
struct ModHeader {
    magic: u32,
    version: u32,
    size: u32,
    entry_offset: u32,
    exit_offset: u32,
    deps_count: u32,
    deps_offset: u32,
    checksum: u32,
    name: [u8; 32],
}

pub type ModInitFn = extern "C" fn(*const core::ffi::c_void) -> i32;
pub type ModExitFn = extern "C" fn();

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ModInfo {
    pub name: [u8; 32],
    pub loaded: i32,
    pub base: *mut u8,
    pub size: usize,
    pub init: Option<ModInitFn>,
    pub exit_fn: Option<ModExitFn>,
}

static mut MODS: [ModInfo; MOD_MAX] = [ModInfo {
    name: [0; 32],
    loaded: 0,
    base: core::ptr::null_mut(),
    size: 0,
    init: None,
    exit_fn: None,
}; MOD_MAX];
static mut MOD_N: usize = 0;
static mut MOD_BUMP: u64 = MODULE_LOAD_ADDR;

/* ---------- API do kernel injetada (layout = drv_api.h) ---------- */
#[repr(C)]
struct KernelApi {
    serial_puts: usize,
    kmalloc: usize,
    kfree: usize,
    pci_config_read: usize,
    pci_config_write: usize,
    memcpy: usize,
    memset: usize,
    memcmp: usize,
    strlen: usize,
    strcmp: usize,
    pit_ticks: usize,
    mmio_map: usize,
    mmio_unmap: usize,
    igpu_register: usize,
    igpu_report_blt: usize,
    net_register: usize,
    abi_version: usize,
    /* ABI 3 (append-only — campos novos no FIM, offsets antigos
     * intactos p/ modulos existentes): audio core. O .drv registra
     * a tabela de ops (audio_register) e adiciona dispositivos de
     * saida reconhecidos (audio_add_device) — a lista e dinâmica e
     * aparece sozinha no menu de volume (syscalls 136-143). */
    audio_register: usize,
    audio_add_device: usize,
    /* ABI 4 (append-only): I/O de portas (drivers de codec AC'97 falam
     * com registros NAM/NABM por in/out — sem isto o .drv nao acessa
     * o hardware). pio_in(port, size) -> valor; pio_out(port, size,
     * val). size = 1, 2 ou 4. */
    pio_in: usize,
    pio_out: usize,
}

static mut G_API: KernelApi = KernelApi {
    serial_puts: 0,
    kmalloc: 0,
    kfree: 0,
    pci_config_read: 0,
    pci_config_write: 0,
    memcpy: 0,
    memset: 0,
    memcmp: 0,
    strlen: 0,
    strcmp: 0,
    pit_ticks: 0,
    mmio_map: 0,
    mmio_unmap: 0,
    igpu_register: 0,
    igpu_report_blt: 0,
    net_register: 0,
    abi_version: 0,
    audio_register: 0,
    audio_add_device: 0,
    pio_in: 0,
    pio_out: 0,
};

extern "C" {
    fn igpu_module_register(t: *const u8);
    fn igpu_module_report_blt(ok: i32);
    fn net_module_register(t: *const u8);
    fn vfs_is_mounted() -> i32;
    fn vfs_stat(path: *const u8, st: *mut VfsStat) -> i32;
    fn vfs_read(path: *const u8, buf: *mut u8, max: usize) -> i32;
    fn vfs_list(path: *const u8, out: *mut VfsNode, max: i32) -> i32;
}

#[repr(C)]
struct VfsStat {
    inode: u32,
    typ: u8,
    size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct VfsNode {
    name: [u8; 64],
    inode: u32,
    typ: u8,
    size: u32,
}

extern "C" fn api_serial_puts(s: *const u8) {
    serial::swrite(s);
}
extern "C" fn api_kmalloc(sz: u32) -> *mut u8 {
    heap::kmalloc(sz as usize)
}
extern "C" fn api_kfree(p: *mut u8) {
    heap::kfree(p);
}
extern "C" fn api_pci_read(b: u8, d: u8, f: u8, reg: u32) -> u32 {
    pci::pci_read_config32(b, d, f, reg as u8)
}
extern "C" fn api_pci_write(b: u8, d: u8, f: u8, reg: u32, v: u32) {
    pci::pci_write_config32(b, d, f, reg as u8, v);
}
extern "C" fn api_memcpy(dst: *mut u8, src: *const u8, n: u32) {
    kstring::memcpy(dst, src, n as usize);
}
extern "C" fn api_memset(dst: *mut u8, c: u8, n: u32) {
    kstring::memset(dst, c as i32, n as usize);
}
extern "C" fn api_memcmp(a: *const u8, b: *const u8, n: u32) -> u32 {
    kstring::memcmp(a, b, n as usize) as u32
}
extern "C" fn api_strlen(s: *const u8) -> u32 {
    kstring::strlen(s) as u32
}
extern "C" fn api_strcmp(a: *const u8, b: *const u8) -> u32 {
    kstring::strcmp(a, b) as u32
}
extern "C" fn api_pit_ticks() -> u64 {
    timer::timer_get_ticks()
}
extern "C" fn api_mmio_map(phys: u64, size: u32) -> *mut u32 {
    vmm::vmm_map_mmio(phys, size as u64);
    phys as *mut u32
}
extern "C" fn api_mmio_unmap(_p: *mut u32, _size: u32) {}
extern "C" fn api_igpu_register(t: *const u8) {
    unsafe { igpu_module_register(t) }
}
extern "C" fn api_igpu_report_blt(ok: i32) {
    unsafe { igpu_module_report_blt(ok) }
}
extern "C" fn api_net_register(t: *const u8) {
    unsafe { net_module_register(t) }
}
extern "C" fn api_audio_register(t: *const usize) -> i32 {
    unsafe { crate::audio::api_audio_register(t) }
}
extern "C" fn api_audio_add_device(name: *const u8, len: i32) -> i32 {
    unsafe { crate::audio::api_audio_add_device(name, len) }
}
extern "C" fn api_pio_in(port: u32, size: u32) -> u32 {
    unsafe {
        match size {
            1 => {
                let mut v: u8 = 0;
                core::arch::asm!("in al, dx", in("dx") port as u16, inout("al") v, options(nostack));
                v as u32
            }
            2 => {
                let mut v: u16 = 0;
                core::arch::asm!("in ax, dx", in("dx") port as u16, inout("ax") v, options(nostack));
                v as u32
            }
            _ => {
                let mut v: u32 = 0;
                core::arch::asm!("in eax, dx", in("dx") port as u16, inout("eax") v, options(nostack));
                v
            }
        }
    }
}
extern "C" fn api_pio_out(port: u32, size: u32, val: u32) {
    unsafe {
        match size {
            1 => core::arch::asm!("out dx, al", in("dx") port as u16, in("al") val as u8, options(nostack)),
            2 => core::arch::asm!("out dx, ax", in("dx") port as u16, in("ax") val as u16, options(nostack)),
            _ => core::arch::asm!("out dx, eax", in("dx") port as u16, in("eax") val, options(nostack)),
        }
    }
}

fn kernel_api_init() {
    unsafe {
        G_API.serial_puts = api_serial_puts as usize;
        G_API.kmalloc = api_kmalloc as usize;
        G_API.kfree = api_kfree as usize;
        G_API.pci_config_read = api_pci_read as usize;
        G_API.pci_config_write = api_pci_write as usize;
        G_API.memcpy = api_memcpy as usize;
        G_API.memset = api_memset as usize;
        G_API.memcmp = api_memcmp as usize;
        G_API.strlen = api_strlen as usize;
        G_API.strcmp = api_strcmp as usize;
        G_API.pit_ticks = api_pit_ticks as usize;
        G_API.mmio_map = api_mmio_map as usize;
        G_API.mmio_unmap = api_mmio_unmap as usize;
        G_API.igpu_register = api_igpu_register as usize;
        G_API.igpu_report_blt = api_igpu_report_blt as usize;
        G_API.net_register = api_net_register as usize;
        G_API.audio_register = api_audio_register as usize;
        G_API.audio_add_device = api_audio_add_device as usize;
        G_API.pio_in = api_pio_in as usize;
        G_API.pio_out = api_pio_out as usize;
        G_API.abi_version = 4;
    }
}

/* ---------- CRC32 (polinômio 0xEDB88320) ---------- */
static mut CRC32_TABLE: [u32; 256] = [0; 256];
static mut CRC32_READY: bool = false;

fn crc32_calc(data: *const u8, len: usize) -> u32 {
    unsafe {
        if !CRC32_READY {
            for i in 0..256u32 {
                let mut c = i;
                for _ in 0..8 {
                    c = if c & 1 != 0 { (c >> 1) ^ 0xEDB8_8320 } else { c >> 1 };
                }
                CRC32_TABLE[i as usize] = c;
            }
            CRC32_READY = true;
        }
        let mut c: u32 = 0xFFFF_FFFF;
        for i in 0..len {
            let b = data.add(i).read();
            c = CRC32_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
        }
        c ^ 0xFFFF_FFFF
    }
}

fn mod_alloc(bytes: u32) -> u64 {
    unsafe {
        let a = (MOD_BUMP + 0xFFF) & !0xFFFu64;
        let end = a + bytes as u64;
        if end > MODULE_LOAD_ADDR + MODULE_REGION_SIZE {
            return 0;
        }
        MOD_BUMP = end;
        a
    }
}

fn log_hex64(v: u64) {
    let hexd = b"0123456789abcdef";
    let mut buf = [0u8; 19];
    buf[0] = b'0';
    buf[1] = b'x';
    for i in 0..16 {
        buf[2 + i] = hexd[((v >> (60 - i * 4)) & 0xF) as usize];
    }
    buf[18] = 0;
    serial::swrite(buf.as_ptr());
}

type ModuleEntryFn = extern "C" fn(*const KernelApi) -> i32;

fn try_load(path: *const u8, img: *const u8, size: u32) -> i32 {
    if (size as usize) < HEADER_SIZE {
        return -3;
    }
    let h = img as *const ModHeader;
    let (magic, version, hsize, entry_off, deps_off, checksum) = unsafe {
        (
            (*h).magic,
            (*h).version,
            (*h).size,
            (*h).entry_offset,
            (*h).deps_offset,
            (*h).checksum,
        )
    };
    if magic != MOD_MAGIC {
        serial::swrite(b"[KLOG] DRV magic invalido \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -4;
    }
    if version != MOD_VERSION {
        serial::swrite(b"[KLOG] DRV versao invalida \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -5;
    }
    if hsize != size {
        serial::swrite(b"[KLOG] DRV tamanho invalido \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -6;
    }
    let crc = crc32_calc(unsafe { img.add(0x20) }, (size - 0x20) as usize);
    if crc != checksum {
        serial::swrite(b"[KLOG] DRV CRC32 invalido \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -7;
    }
    if entry_off >= size {
        serial::swrite(b"[KLOG] DRV entry invalido \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -8;
    }
    if unsafe { MOD_N } >= MOD_MAX {
        serial::swrite(b"[KLOG] DRV tabela cheia\n\0".as_ptr());
        return -9;
    }
    if deps_off == 0 || deps_off >= size || (deps_off as usize) <= HEADER_SIZE {
        serial::swrite(b"[KLOG] DRV sem RTAB \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -16;
    }
    let rtab = unsafe { img.add(deps_off as usize) };
    if unsafe { !(rtab.read() == b'R' && rtab.add(1).read() == b'T' && rtab.add(2).read() == b'A' && rtab.add(3).read() == b'B') } {
        serial::swrite(b"[KLOG] DRV RTAB invalida \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -17;
    }
    let rel_count = unsafe { (rtab.add(4) as *const u32).read() };
    let mut mem_len = unsafe { (rtab.add(8) as *const u32).read() };
    let flat_len = deps_off - HEADER_SIZE as u32;
    if mem_len < flat_len {
        mem_len = flat_len;
    }
    if ((size - deps_off) as u64) < 12 + (rel_count as u64) * 16 {
        serial::swrite(b"[KLOG] DRV RTAB truncada \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -19;
    }
    if entry_off >= mem_len {
        serial::swrite(b"[KLOG] DRV entry fora da imagem \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -8;
    }
    if mem_len > 0x0080_0000 {
        serial::swrite(b"[KLOG] DRV imagem grande demais \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -13;
    }
    let addr = mod_alloc(mem_len);
    if addr == 0 {
        serial::swrite(b"[KLOG] DRV regiao esgotada \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -18;
    }
    let dst = addr as *mut u8;
    kstring::memcpy(dst, unsafe { img.add(HEADER_SIZE) }, flat_len as usize);
    if mem_len > flat_len {
        kstring::memset(unsafe { dst.add(flat_len as usize) }, 0, (mem_len - flat_len) as usize);
    }
    unsafe {
        let rp = rtab.add(12);
        for i in 0..rel_count {
            let off = (rp.add((i * 16) as usize) as *const u64).read();
            let add = (rp.add((i * 16 + 8) as usize) as *const u64).read();
            if off > mem_len as u64 || (mem_len as u64) - off < 8 {
                serial::swrite(b"[KLOG] DRV reloc fora da imagem \0".as_ptr());
                serial::swrite(path);
                serial::swrite(b"\n\0".as_ptr());
                return -19;
            }
            (dst.add(off as usize) as *mut u64).write(addr + add);
        }
    }
    kernel_api_init();
    let entry: ModuleEntryFn = unsafe {
        core::mem::transmute(dst.add(entry_off as usize) as usize)
    };
    let ret = entry(core::ptr::addr_of!(G_API));
    if ret != 0 {
        serial::swrite(b"[KLOG] DRV entry falhou rc=\0".as_ptr());
        log_hex64(ret as u32 as u64);
        serial::swrite(b" \0".as_ptr());
        serial::swrite(path);
        serial::swrite(b"\n\0".as_ptr());
        return -14;
    }
    unsafe {
        let m = &mut *core::ptr::addr_of_mut!(MODS[MOD_N]);
        let name = (*h).name;
        let mut i = 0usize;
        while i < 31 && name[i] != 0 {
            m.name[i] = name[i];
            i += 1;
        }
        m.name[i] = 0;
        m.base = dst;
        m.size = mem_len as usize;
        m.loaded = 1;
        m.init = None;
        m.exit_fn = None;
        MOD_N += 1;
        serial::swrite(b"[KLOG] DRV loaded \0".as_ptr());
        if name[0] != 0 {
            serial::swrite(m.name.as_ptr());
        } else {
            serial::swrite(path);
        }
        serial::swrite(b" @ \0".as_ptr());
        log_hex64(addr);
        serial::swrite(b"\n\0".as_ptr());
    }
    0
}

#[no_mangle]
pub extern "C" fn module_init() -> i32 {
    unsafe {
        MOD_N = 0;
        MOD_BUMP = MODULE_LOAD_ADDR;
        for i in 0..MOD_MAX {
            MODS[i].loaded = 0;
            MODS[i].name[0] = 0;
            MODS[i].base = core::ptr::null_mut();
            MODS[i].size = 0;
            MODS[i].init = None;
            MODS[i].exit_fn = None;
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn module_count() -> i32 {
    unsafe { MOD_N as i32 }
}

#[no_mangle]
pub extern "C" fn module_get(idx: i32) -> *const ModInfo {
    if idx < 0 || idx as usize >= unsafe { MOD_N } {
        return core::ptr::null();
    }
    unsafe { core::ptr::addr_of!(MODS[idx as usize]) }
}

#[no_mangle]
pub extern "C" fn module_load_path(path: *const u8) -> i32 {
    if path.is_null() || unsafe { vfs_is_mounted() } == 0 {
        return -1;
    }
    let mut st = VfsStat {
        inode: 0,
        typ: 0,
        size: 0,
    };
    if unsafe { vfs_stat(path, &mut st) } != 0
        || st.size < HEADER_SIZE as u32
        || st.size > DRV_FILE_MAX
    {
        return -1;
    }
    let file = heap::kmalloc(st.size as usize);
    if file.is_null() {
        return -1;
    }
    let rd = unsafe { vfs_read(path, file, st.size as usize) };
    if rd != st.size as i32 {
        heap::kfree(file);
        return -1;
    }
    let r = try_load(path, file, st.size);
    heap::kfree(file);
    r
}

/* ---------- loaders por subsistema ---------- */
pub type DrvLoadFn = unsafe extern "C" fn(*const u8) -> i32;

static mut LOADERS: [(i32, Option<DrvLoadFn>); 8] = [(0, None); 8];
static mut LOADER_N: usize = 0;

#[no_mangle]
pub extern "C" fn module_register_loader(subsystem: i32, fn_: Option<DrvLoadFn>) -> i32 {
    let f = match fn_ {
        Some(f) => f,
        None => return -1,
    };
    if subsystem <= 0 {
        return -1;
    }
    unsafe {
        for i in 0..LOADER_N {
            if LOADERS[i].0 == subsystem {
                LOADERS[i].1 = Some(f);
                return 0;
            }
        }
        if LOADER_N >= 8 {
            return -1;
        }
        LOADERS[LOADER_N] = (subsystem, Some(f));
        LOADER_N += 1;
    }
    0
}

fn loader_for(subsystem: i32) -> Option<DrvLoadFn> {
    unsafe {
        for i in 0..LOADER_N {
            if LOADERS[i].0 == subsystem {
                return LOADERS[i].1;
            }
        }
        None
    }
}

fn ends_with_drv(path: *const u8) -> bool {
    let mut n = 0usize;
    while unsafe { path.add(n).read() } != 0 {
        n += 1;
    }
    n >= 4
        && unsafe { path.add(n - 4).read() } == b'.'
        && unsafe { path.add(n - 3).read() } == b'd'
        && unsafe { path.add(n - 2).read() } == b'r'
        && unsafe { path.add(n - 1).read() } == b'v'
}

fn cstrcmp(a: *const u8, b: *const u8) -> bool {
    kstring::strcmp(a, b) == 0
}

fn subsystem_from_dir(name: *const u8) -> i32 {
    if cstrcmp(name, b"gpu\0".as_ptr()) {
        crate::driver::SUB_GPU
    } else if cstrcmp(name, b"audio\0".as_ptr()) {
        crate::driver::SUB_AUDIO
    } else if cstrcmp(name, b"net\0".as_ptr()) {
        crate::driver::SUB_NET
    } else if cstrcmp(name, b"block\0".as_ptr()) {
        crate::driver::SUB_BLOCK
    } else if cstrcmp(name, b"usb\0".as_ptr()) {
        crate::driver::SUB_USB
    } else if cstrcmp(name, b"input\0".as_ptr()) {
        crate::driver::SUB_INPUT
    } else {
        crate::driver::SUB_OTHER
    }
}

fn path_join(out: *mut u8, cap: usize, a: *const u8, b: *const u8) {
    let mut n = 0usize;
    while n + 1 < cap {
        let c = unsafe { a.add(n).read() };
        if c == 0 {
            break;
        }
        unsafe { out.add(n).write(c) };
        n += 1;
    }
    if n == 0 || unsafe { out.add(n - 1).read() } != b'/' {
        if n + 1 < cap {
            unsafe { out.add(n).write(b'/') };
            n += 1;
        }
    }
    let mut i = 0usize;
    while n + 1 < cap {
        let c = unsafe { b.add(i).read() };
        if c == 0 {
            break;
        }
        unsafe { out.add(n).write(c) };
        n += 1;
        i += 1;
    }
    unsafe { out.add(n).write(0) };
}

fn is_dot(name: *const u8) -> bool {
    unsafe { name.read() == b'.' && (name.add(1).read() == 0 || (name.add(1).read() == b'.' && name.add(2).read() == 0)) }
}

static mut NODES_A: [VfsNode; 32] = [VfsNode {
    name: [0; 64],
    inode: 0,
    typ: 0,
    size: 0,
}; 32];
static mut NODES_B: [VfsNode; 32] = [VfsNode {
    name: [0; 64],
    inode: 0,
    typ: 0,
    size: 0,
}; 32];

#[no_mangle]
pub extern "C" fn module_load_scan(root: *const u8) -> i32 {
    module_load_scan_mode(root, 0)
}

/// mode: 0 = todos os subsistemas; 1 = pula o de audio; 2 = so o de audio.
/// O boot carrega audio por ultimo PORQUE o codec HDMI/DP Intel vive no
/// power well de display, ligado apenas no igpu_init (apos o scan).
#[no_mangle]
pub extern "C" fn module_load_scan_mode(root: *const u8, mode: i32) -> i32 {
    if root.is_null() || unsafe { vfs_is_mounted() } == 0 {
        return -1;
    }
    let mut loaded = 0i32;
    let n = unsafe { vfs_list(root, core::ptr::addr_of_mut!(NODES_A) as *mut VfsNode, 32) };
    if n < 0 {
        return -1;
    }
    for i in 0..n as usize {
        let node = unsafe { core::ptr::addr_of!(NODES_A[i]) };
        if is_dot(unsafe { (*node).name.as_ptr() }) {
            continue;
        }
        let mut path = [0u8; 160];
        path_join(path.as_mut_ptr(), path.len(), root, unsafe { (*node).name.as_ptr() });
        if unsafe { (*node).typ } == 2 {
            let sub = subsystem_from_dir(unsafe { (*node).name.as_ptr() });
            if mode == 1 && sub == crate::driver::SUB_AUDIO {
                continue;
            }
            if mode == 2 && sub != crate::driver::SUB_AUDIO {
                continue;
            }
            let lf = loader_for(sub);
            let m = unsafe { vfs_list(path.as_ptr(), core::ptr::addr_of_mut!(NODES_B) as *mut VfsNode, 32) };
            if m > 0 {
                for j in 0..m as usize {
                    let snode = unsafe { core::ptr::addr_of!(NODES_B[j]) };
                    if unsafe { (*snode).typ } == 1 && ends_with_drv(unsafe { (*snode).name.as_ptr() }) {
                        let mut full = [0u8; 192];
                        path_join(full.as_mut_ptr(), full.len(), path.as_ptr(), unsafe { (*snode).name.as_ptr() });
                        serial::swrite(b"[KLOG] DRV scan \0".as_ptr());
                        serial::swrite(full.as_ptr());
                        serial::swrite(b"\n\0".as_ptr());
                        match lf {
                            Some(f) => {
                                if unsafe { f(full.as_ptr()) } == 0 {
                                    loaded += 1;
                                } else {
                                    serial::swrite(b"[KLOG] DRV falhou \0".as_ptr());
                                    serial::swrite(full.as_ptr());
                                    serial::swrite(b"\n\0".as_ptr());
                                }
                            }
                            None => {
                                serial::swrite(b"[KLOG] DRV skip \0".as_ptr());
                                serial::swrite(full.as_ptr());
                                serial::swrite(b" (sem loader do subsistema)\n\0".as_ptr());
                            }
                        }
                    }
                }
            }
        } else if unsafe { (*node).typ } == 1 && ends_with_drv(path.as_ptr()) {
            serial::swrite(b"[KLOG] DRV scan \0".as_ptr());
            serial::swrite(path.as_ptr());
            serial::swrite(b"\n\0".as_ptr());
            serial::swrite(b"[KLOG] DRV skip \0".as_ptr());
            serial::swrite(path.as_ptr());
            serial::swrite(b" (subsistema = subpasta de driver)\n\0".as_ptr());
        }
    }
    loaded
}
