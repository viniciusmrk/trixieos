//! Configuracoes em Rust — porta 1:1 de user/configuracoes.c.
//! Abas Tela | Dock | Rede | Sobre (sidebar estilo Win11),
//! brilho via syscalls 101/102, pin de dock via syscall 104.
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};
extern crate alloc;

// ---------- syscalls (IronUI) ----------
pub use ironui::sc;

// ---------- allocator (sbrk simples) ----------
#[global_allocator]
static GLOBAL_ALLOC: ironui::heap::SbrkAlloc = ironui::heap::SbrkAlloc;
unsafe fn sys_exit() -> ! { ironui::sys_exit() }
#[repr(C)]
struct FbInfo {
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
}
unsafe fn sys_fb_info(o: &mut FbInfo) -> i64 {
    unsafe { sc(10, o as *mut FbInfo as i64, 0, 0, 0, 0, 0) }
}
use ironui::Event as AppEvent;
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 { unsafe { ironui::sys_get_event(e) } }
unsafe fn sys_sleep(ms: i64) { unsafe { ironui::sys_sleep(ms) }; }
unsafe fn sys_vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
#[repr(C)]
#[derive(Clone, Copy)]
struct VfsNode {
    name: [u8; 64],
    inode: u32,
    ty: u8,
    size: u32,
}
unsafe fn sys_vfs_list(path: &[u8], buf: &mut [VfsNode], max: i32) -> i64 {
    unsafe { sc(32, path.as_ptr() as i64, buf.as_mut_ptr() as i64, max as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_write(path: &[u8], buf: &[u8]) -> i64 {
    unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_mkdir(path: &[u8]) -> i64 {
    unsafe { sc(34, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_meminfo() -> u64 {
    unsafe { sc(69, 0, 0, 0, 0, 0, 0) as u64 }
}
#[repr(C)]
struct RenderStats {
    ops: u64,
    timeouts: u64,
    max_backlog: u64,
    drain_cycles: u64,
    flush_seq: u64,
    done_seq: u64,
    backlog: u64,
    tsc_hz: u64,
    flips: u64,
    flip_on: u32,
    pad: u32,
    gpu_batches: u64,
    gpu_fallbacks: u64,
    present_rechecks: u64,
    gpu_win_blits: u64,
    gpu_win_cpu: u64,
    gpu_busy_tsc: u64,
    gpu_bmp_blits: u64,
    ggtt_free_slots: u64,
    ggtt_total_slots: u64,
    stolen_mb: u64,
}
unsafe fn sys_render_stats(st: &mut RenderStats) -> i64 {
    unsafe { sc(73, st as *mut RenderStats as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_read_at(path: &[u8], buf: &mut [u8], off: u64) -> i64 {
    unsafe {
        sc(
            75,
            path.as_ptr() as i64,
            buf.as_mut_ptr() as i64,
            buf.len() as i64,
            off as i64,
            0,
            0,
        )
    }
}
unsafe fn sys_bootlog_read(buf: &mut [u8], off: u64) -> i64 {
    unsafe { sc(90, buf.as_mut_ptr() as i64, buf.len() as i64, off as i64, 0, 0, 0) }
}
#[repr(C)]
struct FxCaps {
    abi_major: u32,
    abi_minor: u32,
    engines: u32,
    max_queues: u32,
    max_surf_w: u32,
    max_surf_h: u32,
    formats: u32,
    reserved: [u32; 2],
}
unsafe fn sys_fx_caps_query(o: &mut FxCaps) -> i64 {
    unsafe { sc(94, o as *mut FxCaps as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_gpu_name(buf: &mut [u8]) -> i64 {
    unsafe { sc(100, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0, 0) }
}
unsafe fn sys_backlight_set(pct: i32) -> i64 {
    unsafe { sc(101, pct as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_backlight_get() -> i64 {
    unsafe { sc(102, 0, 0, 0, 0, 0, 0) }
}
#[repr(C)]
#[derive(Clone, Copy)]
struct NetDevInfo {
    vendor: u16,
    device: u16,
    bus: u8,
    slot: u8,
    func: u8,
    class_id: u8,
    subclass: u8,
    irq: u8,
    pad: [u8; 2],
}
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct NetInfo {
    ip: u32,
    mask: u32,
    gw: u32,
    dns: u32,
    mac: [u8; 6],
    link: u8,
    drv: u8,
    dhcp: u8,
    rsv: u8,
    rx_pkts: u32,
    tx_pkts: u32,
    rx_bytes: u32,
    tx_bytes: u32,
    dns2: u32,
}
unsafe fn sys_net_ip_info() -> NetInfo {
    let mut ni = NetInfo::default();
    unsafe { sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0) };
    ni
}
/// mode 0 = DHCP, 1 = manual (aplica ip/mask/gw/dns).
unsafe fn sys_net_config(mode: i64, ip: u32, mask: u32, gw: u32, dns: u32, dns2: u32) -> i64 {
    unsafe { sc(122, mode, ip as i64, mask as i64, gw as i64, dns as i64, dns2 as i64) }
}
fn ip_str(ip: u32, out: &mut [u8; 24]) -> usize {
    let mut ln = [0u8; 24];
    let mut nb = [0u8; 24];
    let mut n = 0usize;
    for (k, sh) in [24u32, 16, 8, 0].iter().enumerate() {
        ln = [0u8; 24];
        nb = [0u8; 24];
        u2s((ip >> sh) & 0xFF, &mut nb);
        scat(&mut ln, &nb);
        for &c in &ln {
            if c == 0 || n >= out.len() {
                break;
            }
            out[n] = c;
            n += 1;
        }
        if k < 3 && n < out.len() {
            out[n] = b'.';
            n += 1;
        }
    }
    out[n] = 0;
    n
}
static mut NET_BTN_Y: i32 = -1;
static mut DT_MSG: [u8; 80] = [0; 80];
static mut DT_MSG_LEN: usize = 0;
const DT_Y0: i32 = 110; // topo do conteudo da aba Data/Hora (fixo)
static mut NET_FIELD_Y: i32 = -1;
static mut EDIT_SEL: i32 = -1;
static mut EDIT_BUFS: [[u8; 18]; 5] = [[0; 18]; 5];
static mut EDIT_LENS: [usize; 5] = [0; 5];

static mut PICKER_PATH: [u8; 256] = [0; 256];
static mut PICKER_N: i32 = 0;
static mut PICKER_SCROLL: i32 = 0;
static mut PICKER_ENTRIES: [VfsNode; 64] = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 64];

unsafe fn picker_set_path(p: &[u8]) {
    let mut i = 0usize;
    while i < p.len() && p[i] != 0 && i < 255 { PICKER_PATH[i] = p[i]; i += 1; }
    PICKER_PATH[i] = 0;
    PICKER_SCROLL = 0;
    picker_refresh();
}

unsafe fn picker_refresh() {
    PICKER_N = 0;
    let mut raw: [VfsNode; 64] = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 64];
    let n = sys_vfs_list(&PICKER_PATH, &mut raw, 64);
    if n > 0 {
        let mut count = n as i32;
        if count > 64 { count = 64; }
        for i in 0..count as usize {
            // pula "." e ".."
            let nm = &raw[i].name;
            if nm[0] == b'.' && (nm[1] == 0 || (nm[1] == b'.' && nm[2] == 0)) {
                continue;
            }
            if (PICKER_N as usize) < 64 {
                PICKER_ENTRIES[PICKER_N as usize] = raw[i];
                PICKER_N += 1;
            }
        }
    }
}

unsafe fn picker_go_up() {
    // encontra ultimo '/'
    let mut last = -1i32;
    let mut i = 0i32;
    while i < 255 && PICKER_PATH[i as usize] != 0 {
        if PICKER_PATH[i as usize] == b'/' { last = i; }
        i += 1;
    }
    if last <= 0 {
        // volta pra raiz
        PICKER_PATH[0] = b'/';
        PICKER_PATH[1] = 0;
    } else {
        PICKER_PATH[last as usize] = 0;
    }
    PICKER_SCROLL = 0;
    picker_refresh();
}

unsafe fn picker_enter_dir(name: &[u8]) {
    // monta path + "/" + name
    let mut tmp = [0u8; 256];
    let mut n = 0usize;
    // copia atual
    let mut i = 0usize;
    while i < 255 && PICKER_PATH[i] != 0 { tmp[n] = PICKER_PATH[i]; n += 1; i += 1; }
    // adiciona '/' (evita // quando raiz)
    if n == 0 || tmp[n-1] != b'/' { if n < 255 { tmp[n] = b'/'; n += 1; } }
    // adiciona name
    let mut j = 0usize;
    while j < 64 && name[j] != 0 && n < 255 { tmp[n] = name[j]; n += 1; j += 1; }
    tmp[n] = 0;
    // normaliza: se comecou com //, remove um
    if tmp[0] == b'/' && tmp[1] == b'/' {
        let mut k = 0usize;
        while k + 1 < 256 { tmp[k] = tmp[k+1]; k+=1; if tmp[k]==0 { break; } }
    }
    picker_set_path(&tmp);
}

unsafe fn picker_is_dir(idx: i32) -> bool {
    if idx < 0 || idx >= PICKER_N { return false; }
    PICKER_ENTRIES[idx as usize].ty == 2
}

unsafe fn picker_entry_name(idx: i32) -> *const u8 {
    if idx < 0 || idx >= PICKER_N { return b"\x00".as_ptr(); }
    PICKER_ENTRIES[idx as usize].name.as_ptr()
}

fn parse_ip_str(b: &[u8; 18], n: usize) -> u32 {
    let mut ip: u32 = 0;
    let mut part: u32 = 0;
    let mut shift = 24i32;
    for i in 0..n {
        let c = b[i];
        if c == b'.' {
            ip |= part << shift;
            shift -= 8;
            part = 0;
        } else if c.is_ascii_digit() {
            part = part * 10 + (c - b'0') as u32;
        }
    }
    ip | (part << shift.max(0))
}
fn ip_to_buf(ip: u32, out: &mut [u8; 18]) -> usize {
    let mut n = 0usize;
    for (k, sh) in [24u32, 16, 8, 0].iter().enumerate() {
        let mut v = (ip >> sh) & 0xFF;
        let mut digs = [0u8; 3];
        let mut dn = 0usize;
        if v == 0 {
            digs[0] = b'0';
            dn = 1;
        }
        while v > 0 {
            digs[dn] = b'0' + (v % 10) as u8;
            dn += 1;
            v /= 10;
        }
        while dn > 0 {
            dn -= 1;
            out[n] = digs[dn];
            n += 1;
        }
        if k < 3 {
            out[n] = b'.';
            n += 1;
        }
    }
    n
}

unsafe fn sys_net_info(buf: &mut [NetDevInfo], max: i32) -> i64 {
    unsafe { sc(103, buf.as_mut_ptr() as i64, max as i64, 0, 0, 0, 0) }
}
unsafe fn sys_dock_set_hidden(dir: &[u8], hidden: i32) -> i64 {
    unsafe { sc(104, dir.as_ptr() as i64, hidden as i64, 0, 0, 0, 0) }
}

// ---------- helpers ----------
fn slen(s: &[u8]) -> i32 {
    let mut n = 0;
    while n < s.len() as i32 && s[n as usize] != 0 {
        n += 1;
    }
    n
}
fn path_basename(p: &[u8]) -> [u8; 48] {
    let l = slen(p) as usize;
    let mut start = 0usize;
    for k in 0..l {
        if p[k] == b'/' {
            start = k + 1;
        }
    }
    let mut t = [0u8; 48];
    let mut tl = if l > start { l - start } else { 0 };
    if tl > 47 {
        tl = 47;
    }
    for k in 0..tl {
        t[k] = p[start + k];
    }
    t
}
fn scat(d: &mut [u8], src: &[u8]) {
    let mut i = slen(d) as usize;
    let mut j = 0;
    while j < src.len() && src[j] != 0 && i < d.len() - 1 {
        d[i] = src[j];
        i += 1;
        j += 1;
    }
    d[i] = 0;
}
fn scpy(d: &mut [u8], s: &[u8]) {
    if d.is_empty() {
        return;
    }
    let mut i = 0;
    while i < s.len() && s[i] != 0 && i < d.len() - 1 {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
}
fn seq_str(a: &[u8], b: &[u8]) -> bool {
    // bytes ate o NUL dos dois lados
    let mut i = 0;
    loop {
        let ca = if i < a.len() { a[i] } else { 0 };
        let cb = if i < b.len() { b[i] } else { 0 };
        if ca != cb {
            return false;
        }
        if ca == 0 {
            return true;
        }
        i += 1;
    }
}
fn u2s(v: u32, b: &mut [u8]) {
    let mut t = [0u8; 16];
    let mut i = 0;
    let mut v = v;
    if v == 0 {
        b[0] = b'0';
        b[1] = 0;
        return;
    }
    while v > 0 {
        t[i] = b'0' + (v % 10) as u8;
        i += 1;
        v /= 10;
    }
    let mut j = 0;
    while i > 0 {
        i -= 1;
        b[j] = t[i];
        j += 1;
    }
    b[j] = 0;
}
fn hex4(v: u32, b: &mut [u8]) {
    const H: &[u8] = b"0123456789ABCDEF";
    for i in 0..4i32 {
        let d = ((v >> ((3 - i) * 4)) & 15) as usize;
        b[i as usize] = H[d];
    }
    b[4] = 0;
}
// ---------- data/hora ----------
unsafe fn wall_local() -> u32 { unsafe { sc(79, 0, 0, 0, 0, 0, 0) as u32 } }
fn civil_from_days(z0: i64) -> (i64, i64, i64) {
    let z = z0 + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m, d)
}
fn put2(v: i64, out: &mut [u8], at: &mut usize) {
    out[*at] = b'0' + ((v / 10) % 10) as u8; *at += 1;
    out[*at] = b'0' + (v % 10) as u8; *at += 1;
}
/// "AAAA-MM-DD HH:MM:SS" a partir da epoca local.
fn fmt_datetime(epoch: u32, out: &mut [u8; 24]) -> usize {
    let e = epoch as i64;
    let days = e / 86400;
    let tod = e % 86400;
    let (y, m, d) = civil_from_days(days);
    let mut n = 0usize;
    for k in (0..4).rev() { out[n] = b'0' + (((y / (10i64.pow(k as u32))) % 10) as u8); n += 1; }
    out[n] = b'-'; n += 1; put2(m, out, &mut n);
    out[n] = b'-'; n += 1; put2(d, out, &mut n);
    out[n] = b' '; n += 1;
    put2(tod / 3600, out, &mut n);
    out[n] = b':'; n += 1; put2((tod / 60) % 60, out, &mut n);
    out[n] = b':'; n += 1; put2(tod % 60, out, &mut n);
    n
}

fn inr(mx: i32, my: i32, x: i32, y: i32, w: i32, h: i32) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}
fn hash_mix(h_in: u32, v: u32) -> u32 {
    let mut h = h_in;
    h ^= v;
    h.wrapping_mul(16777619)
}

// ---------- CPUID ----------
fn fill_cpu_model(out: &mut [u8; 64]) {
    out[0] = 0;
    let cpuid = |leaf: u32| -> [u32; 4] {
        let r = unsafe { core::arch::x86_64::__cpuid(leaf) };
        [r.eax, r.ebx, r.ecx, r.edx]
    };
    let maxext = cpuid(0x80000000)[0];
    if maxext >= 0x80000004 {
        let mut regs = [[0u32; 4]; 3];
        for leaf in 0..3 {
            regs[leaf] = cpuid(0x80000002u32 + leaf as u32);
        }
        let p = unsafe { &*regs.as_ptr().cast::<[u8; 48]>() };
        out[..48].copy_from_slice(p);
        out[48] = 0;
        let mut s = 0;
        while out[s] == b' ' {
            s += 1;
        }
        if s > 0 {
            let mut j = 0;
            while out[s] != 0 {
                out[j] = out[s];
                j += 1;
                s += 1;
            }
            out[j] = 0;
        }
        let mut e = slen(out) as usize;
        while e > 0 && out[e - 1] == b' ' {
            e -= 1;
            out[e] = 0;
        }
    }
    if out[0] == 0 {
        scpy(out, b"CPU desconhecida\0");
    }
}

// ---------- bootlog ----------
struct LogInfo {
    build: [u8; 24],
    scr_w: i32,
    scr_h: i32,
    scr_pitch: i32,
    cpus: i32,
}
fn find_sub(buf: &[u8], n: i32, needle: &[u8]) -> i32 {
    let m = slen(needle) as usize;
    let mut i = 0usize;
    while i + m <= n as usize {
        let mut ok = true;
        for j in 0..m {
            if buf[i + j] != needle[j] {
                ok = false;
                break;
            }
        }
        if ok {
            return i as i32;
        }
        i += 1;
    }
    -1
}
fn parse_uint_at(buf: &[u8], n: i32, pos_in: i32) -> i32 {
    let mut pos = pos_in;
    while pos < n && buf[pos as usize] != b'-' && !buf[pos as usize].is_ascii_digit() {
        pos += 1;
    }
    let mut neg = false;
    if pos < n && buf[pos as usize] == b'-' {
        neg = true;
        pos += 1;
    }
    let (mut v, mut any) = (0i32, false);
    while pos < n && buf[pos as usize].is_ascii_digit() {
        v = v * 10 + (buf[pos as usize] - b'0') as i32;
        pos += 1;
        any = true;
    }
    if any {
        if neg {
            -v
        } else {
            v
        }
    } else {
        -1
    }
}
fn scan_log_chunk(info: &mut LogInfo, buf: &[u8], n: i32) {
    if info.build[0] == 0 {
        let bi = find_sub(buf, n, b"BUILD #\0");
        if bi >= 0 {
            let mut p = bi + 7;
            let mut j = 0usize;
            while p < n && buf[p as usize].is_ascii_digit() && j < 20 {
                info.build[j] = buf[p as usize];
                j += 1;
                p += 1;
            }
            info.build[j] = 0;
        }
    }
    if info.scr_w <= 0 {
        let fi = find_sub(buf, n, b"FB masks\0");
        if fi >= 0 {
            let sub = &buf[fi as usize..];
            let sn = n - fi;
            let wi = find_sub(sub, sn, b"w=\0");
            let hi = find_sub(sub, sn, b"h=\0");
            let pi = find_sub(sub, sn, b"pitch=\0");
            if wi >= 0 {
                info.scr_w = parse_uint_at(buf, n, fi + wi + 2);
            }
            if hi >= 0 {
                info.scr_h = parse_uint_at(buf, n, fi + hi + 2);
            }
            if pi >= 0 {
                info.scr_pitch = parse_uint_at(buf, n, fi + pi + 6);
            }
        }
    }
    if info.cpus <= 0 {
        let ci = find_sub(buf, n, b"CPUs online:\0");
        if ci >= 0 {
            info.cpus = parse_uint_at(buf, n, ci + 13);
        }
    }
}
fn parse_bootlog(info: &mut LogInfo) {
    unsafe {
        let mut buf = [0u8; 8192];
        let mut off = 0u64;
        while off < 128 * 1024 {
            let n = sys_vfs_read_at(b"/var/log/boot.log\0", &mut buf[..8191], off);
            if n <= 0 {
                break;
            }
            let n = (n as usize).min(8191) as i32;
            buf[n as usize] = 0;
            scan_log_chunk(info, &buf, n);
            if info.build[0] != 0 && info.scr_w > 0 && info.cpus > 0 {
                return;
            }
            if n < 8191 {
                break;
            }
            off += 4096;
        }
        let mut off = 0u64;
        while off < 128 * 1024 {
            let n = sys_bootlog_read(&mut buf[..8191], off);
            if n <= 0 {
                break;
            }
            let n = (n as usize).min(8191) as i32;
            buf[n as usize] = 0;
            scan_log_chunk(info, &buf, n);
            if info.build[0] != 0 && info.scr_w > 0 && info.cpus > 0 {
                return;
            }
            if n < 8191 {
                break;
            }
            off += 4096;
        }
    }
}

// ---------- dock ----------
#[derive(Clone, Copy)]
struct DockRow {
    title: [u8; 48],
    path: [u8; 128],
    dir: [u8; 64],
    hidden: bool,
}
const ZERO_ROW: DockRow = DockRow {
    title: [0; 48],
    path: [0; 128],
    dir: [0; 64],
    hidden: false,
};
const DOCK_CFG_PATH: &[u8] = b"/usuario/trixie/.config/gui/dock.cfg\0";

fn manifest_get(buf: &[u8], n: i32, key: &[u8], out: &mut [u8]) {
    let klen = slen(key) as usize;
    out[0] = 0;
    let mut i = 0i32;
    while i < n {
        let ls = i;
        while i < n && buf[i as usize] != b'\n' {
            i += 1;
        }
        let le = i;
        if i < n {
            i += 1;
        }
        if (le - ls) as usize > klen && buf[(ls as usize + klen)] == b'=' {
            let mut m = true;
            for j in 0..klen {
                if buf[(ls as usize + j)] != key[j] {
                    m = false;
                    break;
                }
            }
            if m {
                let mut vs = ls as usize + klen + 1;
                let mut ve = le as usize;
                while vs < ve && (buf[ve - 1] == b'\r' || buf[ve - 1] == b' ') {
                    ve -= 1;
                }
                let mut o = 0usize;
                while vs < ve && o < out.len() - 1 {
                    out[o] = buf[vs];
                    o += 1;
                    vs += 1;
                }
                out[o] = 0;
                return;
            }
        }
    }
}

fn dock_cfg_apply(rows: &mut [DockRow], dock_n: i32) {
    unsafe {
        let mut buf = [0u8; 2048];
        let n = sys_vfs_read(DOCK_CFG_PATH, &mut buf[..2047]);
        if n <= 0 {
            return;
        }
        let n = n as i32;
        buf[n as usize] = 0;
        let mut i = 0i32;
        while i < n {
            let ls = i;
            while i < n && buf[i as usize] != b'\n' {
                i += 1;
            }
            let mut le = i;
            if i < n {
                i += 1;
            }
            while le > ls && (buf[(le - 1) as usize] == b'\r' || buf[(le - 1) as usize] == b' ') {
                le -= 1;
            }
            if le <= ls {
                continue;
            }
            buf[le as usize] = 0;
            for r in 0..dock_n as usize {
                if seq_str(&rows[r].dir, &buf[ls as usize..]) {
                    rows[r].hidden = true;
                }
            }
            buf[le as usize] = b'\n';
        }
    }
}

const THEME_CFG_PATH: &[u8] = b"/usuario/trixie/.config/gui/theme.cfg\0";

fn theme_shadow_read() -> bool {
    // Padrao: DESLIGADO (so' liga com "sombra=1" explicito).
    unsafe {
        let mut buf = [0u8; 256];
        let n = sys_vfs_read(THEME_CFG_PATH, &mut buf);
        if n <= 0 { return false; }
        let n = n as usize;
        let needle = b"sombra=1";
        if n >= needle.len() {
            for i in 0..=(n - needle.len()) {
                if &buf[i..i + needle.len()] == needle { return true; }
            }
        }
        false
    }
}

fn theme_shadow_write(on: bool) {
    unsafe {
        for d in [
            b"/usuario\0".as_slice(),
            b"/usuario/trixie\0".as_slice(),
            b"/usuario/trixie/.config\0".as_slice(),
            b"/usuario/trixie/.config/gui\0".as_slice(),
        ] {
            let _ = sys_vfs_mkdir(d);
        }
        let content: &[u8] = if on { b"sombra=1\n" } else { b"sombra=0\n" };
        let _ = sys_vfs_write(THEME_CFG_PATH, content);
    }
}

const AUTOSTART_CFG_PATH: &[u8] = b"/usuario/trixie/.config/gui/autostart.cfg\0";

fn autostart_read(rows: &mut [DockRow; 16], mut n: i32, on: &mut [bool; 16]) -> i32 {
    unsafe {
        let mut buf = [0u8; 2048];
        let r = sys_vfs_read(AUTOSTART_CFG_PATH, &mut buf);
        if r <= 0 {
            return n;
        }
        let r = r as usize;
        buf[r.min(2047)] = 0;
        let mut i = 0usize;
        while i < r {
            let ls = i;
            while i < r && buf[i] != b'\n' {
                i += 1;
            }
            let mut le = i;
            if i < r {
                i += 1;
            }
            while le > ls && (buf[le - 1] == b'\r' || buf[le - 1] == b' ') {
                le -= 1;
            }
            if le > ls && buf[ls] != b'#' {
                let mut found = false;
                for k in 0..n as usize {
                    let pl = slen(&rows[k].path) as usize;
                    if pl == le - ls && &rows[k].path[..pl] == &buf[ls..le] {
                        on[k] = true;
                        found = true;
                    }
                }
                if !found && n < 16 {
                    let mut row = ZERO_ROW;
                    let pl = (le - ls).min(127);
                    for k in 0..pl {
                        row.path[k] = buf[ls + k];
                    }
                    row.path[pl] = 0;
                    row.title = path_basename(&row.path);
                    rows[n as usize] = row;
                    on[n as usize] = true;
                    n += 1;
                }
            }
        }
    }
    n
}

fn autostart_write(rows: &[DockRow; 16], n: i32, on: &[bool; 16]) {
    unsafe {
        for d in [
            b"/usuario\0".as_slice(),
            b"/usuario/trixie\0".as_slice(),
            b"/usuario/trixie/.config\0".as_slice(),
            b"/usuario/trixie/.config/gui\0".as_slice(),
        ] {
            let _ = sys_vfs_mkdir(d);
        }
        let mut buf = [0u8; 2048];
        let mut len = 0usize;
        for k in 0..n as usize {
            if on[k] {
                let pl = slen(&rows[k].path) as usize;
                for j in 0..pl {
                    if len < 2040 {
                        buf[len] = rows[k].path[j];
                        len += 1;
                    }
                }
                buf[len] = b'\n';
                len += 1;
            }
        }
        let _ = sys_vfs_write(AUTOSTART_CFG_PATH, &buf[..len]);
    }
}

fn scan_dock_apps(rows: &mut [DockRow; 16]) -> i32 {
    unsafe {
        let mut dock_n = 0i32;
        let mut nodes = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 32];
        let n = sys_vfs_list(b"/aplicativos\0", &mut nodes, 32) as i32;
        if n <= 0 {
            return 0;
        }
        let mut mbuf = [0u8; 2048];
        for i in 0..n as usize {
            if dock_n >= 16 {
                break;
            }
            if nodes[i].ty != 2 {
                continue;
            }
            if nodes[i].name[0] == b'.' {
                continue;
            }
            let mut mpath = [0u8; 192];
            scat(&mut mpath, b"/aplicativos/\0");
            scat(&mut mpath, &nodes[i].name);
            scat(&mut mpath, b"/manifest.txpk\0");
            let r = sys_vfs_read(&mpath, &mut mbuf[..2047]);
            if r <= 0 {
                continue;
            }
            mbuf[r as usize] = 0;
            let mut nm = [0u8; 48];
            let mut ex = [0u8; 96];
            manifest_get(&mbuf, r as i32, b"name\0", &mut nm);
            manifest_get(&mbuf, r as i32, b"exec\0", &mut ex);
            if ex[0] == 0 {
                continue;
            }
            let row = &mut rows[dock_n as usize];
            *row = ZERO_ROW;
            scpy(&mut row.dir, &nodes[i].name);
            scpy(&mut row.title, if nm[0] != 0 { &nm } else { &nodes[i].name });
            scat(&mut row.path, b"/aplicativos/\0");
            scat(&mut row.path, &nodes[i].name);
            scat(&mut row.path, b"/\0");
            scat(&mut row.path, &ex);
            dock_n += 1;
        }
        dock_cfg_apply(rows, dock_n);
        dock_n
    }
}

// Paleta unica (tokens de user/rust/ironui/src/theme.rs)
const COL_BG: u32 = 0x1E1E2E; // th::BG
const COL_PANEL: u32 = 0x232831; // th::PANEL
const COL_TEXT: u32 = 0xEAF0FA; // th::TEXT
const COL_DIM: u32 = 0xAAB4C2; // th::TEXT_DIM
const COL_ACCENT: u32 = 0x4DA3FF; // th::ACCENT
const COL_GREEN: u32 = 0x4CAF50; // th::OK
const COL_LINE: u32 = 0x3A4A66; // th::BORDER
const COL_HOVER: u32 = 0x343B47; // th::HOVER
const COL_SURFACE2: u32 = 0x232E45; // th::SURFACE2
const COL_INPUT_BG: u32 = 0x171B22; // th::INPUT_BG
const COL_SIDEBAR: u32 = 0x181B21; // th::SIDEBAR_BG

const ZERO_SURFACE: FxSurface = FxSurface {
    base: core::ptr::null_mut(),
    w: 0,
    h: 0,
    pitch: 0,
    bpp: 4,
    gen: 0,
    mapped: 0,
    gpu: 0,
    kind: 2,
    handle: 0,
    format: 0,
    clip_on: 0,
    cx: 0,
    cy: 0,
    cw: 0,
    ch: 0,
    pend: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    npend: 0,
    cur: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    ncur: 0,
    dmg_on: 0,
    dx0: 0,
    dy0: 0,
    dx1: 0,
    dy1: 0,
    cur_on: 0,
    ux0: 0,
    uy0: 0,
    ux1: 0,
    uy1: 0,
};

fn spec_row(fxs: &mut FxSurface, y: i32, label: &[u8], value: &[u8]) {
    unsafe {
        trixie_irongfx::fx_text_scaled(fxs, 220, y, label.as_ptr(), COL_DIM, COL_BG, 1);
        trixie_irongfx::fx_text_scaled(fxs, 330, y, value.as_ptr(), COL_TEXT, COL_BG, 1);
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut fxs);
        let mut cpu_model = [0u8; 64];
        fill_cpu_model(&mut cpu_model);
        let mut gpu_model = [0u8; 64];
        if sys_gpu_name(&mut gpu_model) <= 0 {
            scpy(&mut gpu_model, b"GPU desconhecida\0");
        }
        let mut gfx_engines = 0u32;
        let mut caps = FxCaps {
            abi_major: 0,
            abi_minor: 0,
            engines: 0,
            max_queues: 0,
            max_surf_w: 0,
            max_surf_h: 0,
            formats: 0,
            reserved: [0; 2],
        };
        if sys_fx_caps_query(&mut caps) == 0 {
            gfx_engines = caps.engines;
        }
        let mut info = LogInfo { build: [0; 24], scr_w: 0, scr_h: 0, scr_pitch: 0, cpus: 0 };
        parse_bootlog(&mut info);
        let mut dock_rows = [ZERO_ROW; 16];
        let mut dock_n = scan_dock_apps(&mut dock_rows);
        let mut autostart_on = [false; 16];
        dock_n = autostart_read(&mut dock_rows, dock_n, &mut autostart_on);
        let mut add_open = false;
        let mut add_list_mode = false;
        let mut nets = [NetDevInfo {
            vendor: 0,
            device: 0,
            bus: 0,
            slot: 0,
            func: 0,
            class_id: 0,
            subclass: 0,
            irq: 0,
            pad: [0; 2],
        }; 8];
        let n_nets = {
            let r = sys_net_info(&mut nets, 8);
            if r > 0 {
                r as i32
            } else {
                0
            }
        };
        let mut bright = {
            let g = sys_backlight_get();
            if g >= 0 {
                g as i32
            } else {
                -1
            }
        };
        let mut shadows_on = theme_shadow_read();
        let mut ram_tot_mb = 0u32;
        let mut ram_free_mb = 0u32;
        let (mut ggtt_free_s, mut ggtt_tot_s, mut stolen_mb_v) = (0u64, 0u64, 0u64);
        let mut tab = 0i32;
        let mut scr_row = 0i32;
        let tab_names: [&[u8]; 6] = [b"Tela\0", b"Dock\0", b"Rede\0", b"Data/Hora\0", b"Inicializacao\0", b"Sobre\0"];
        let mut last_hash = 0u32;
        let mut have_hash = false;
        let mut prev_mb = 0i32;
        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let w = fb.w as i32;
            let h = fb.h as i32;
            let (w, h) = if w <= 0 || h <= 0 { (800, 600) } else { (w, h) };

            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let (mut key, mut mx, mut my, mut mb) = (0i32, 0i32, 0i32, 0i32);
            loop {
                let eret = sys_get_event(&mut ev);
                if ev.ty == 1 {
                    key = ev.key;
                }
                mx = ev.mx;
                my = ev.my;
                mb = ev.mb;
                if eret != 1 {
                    break;
                }
            }
            if add_open {
                if key == 27 || key == '\n' as i32 || key == '\r' as i32 {
                    add_open = false;
                }
            } else if key == 27 {
                sys_exit();
            }
            if !add_open && ('1' as i32..='6' as i32).contains(&key) && !(tab == 2 && EDIT_SEL >= 0) {
                tab = key - '1' as i32;
                scr_row = 0;
            }
            if tab == 1 || tab == 4 || tab == 5 {
                if key == 0x81 {
                    scr_row += 1;
                }
                if key == 0x80 && scr_row > 0 {
                    scr_row -= 1;
                }
            }
            if bright >= 0 {
                if key == '+' as i32 || key == '=' as i32 {
                    let p = if bright + 5 > 100 { 100 } else { bright + 5 };
                    if sys_backlight_set(p) == 0 {
                        bright = p;
                    }
                }
                if key == '-' as i32 {
                    let p = if bright - 5 < 0 { 0 } else { bright - 5 };
                    if sys_backlight_set(p) == 0 {
                        bright = p;
                    }
                }
            }

            let lclick = (mb & 1) != 0 && (prev_mb & 1) == 0;
            let track_x = 254;
            let mut track_w = w - 354;
            if track_w < 120 {
                track_w = 120;
            }
            let track_y = 170;
            let content_h = if tab == 1 || tab == 4 {
                26 + dock_n * 20 + 26
            } else if tab == 5 {
                382
            } else {
                0
            };
            let mut view_h = h - 100;
            if view_h < 40 {
                view_h = 40;
            }
            let total_rows = (content_h + 19) / 20;
            let mut vis_rows = view_h / 20;
            if vis_rows < 1 {
                vis_rows = 1;
            }
            let max_row = if total_rows > vis_rows {
                total_rows - vis_rows
            } else {
                0
            };
            if scr_row > max_row {
                scr_row = max_row;
            }
            if scr_row < 0 {
                scr_row = 0;
            }
            let sb_track_y = 84;
            let mut sb_track_h = h - 104;
            if sb_track_h < 40 {
                sb_track_h = 40;
            }
            let mut sb_thumb_h = if total_rows > 0 {
                sb_track_h * vis_rows / total_rows
            } else {
                sb_track_h
            };
            if sb_thumb_h < 20 {
                sb_thumb_h = 20;
            }
            if sb_thumb_h > sb_track_h {
                sb_thumb_h = sb_track_h;
            }
            let sb_thumb_y = sb_track_y
                + if max_row > 0 {
                    (sb_track_h - sb_thumb_h) * scr_row / max_row
                } else {
                    0
                };
            if (tab == 1 || tab == 4 || tab == 5) && max_row > 0 && (mb & 1) != 0 && mx >= w - 22 {
                if my < sb_thumb_y {
                    scr_row -= vis_rows;
                } else if my > sb_thumb_y + sb_thumb_h {
                    scr_row += vis_rows;
                } else if sb_track_h > sb_thumb_h {
                    scr_row = (my - sb_track_y - sb_thumb_h / 2) * max_row / (sb_track_h - sb_thumb_h);
                }
                if scr_row > max_row {
                    scr_row = max_row;
                }
                if scr_row < 0 {
                    scr_row = 0;
                }
            }
            if bright >= 0 && (mb & 1) != 0 && inr(mx, my, track_x - 6, track_y - 8, track_w + 12, 36) {
                if !(bright < 0 && sys_backlight_get() < 0) {
                    let mut pct = (mx - track_x) * 100 / track_w;
                    if pct < 0 {
                        pct = 0;
                    }
                    if pct > 100 {
                        pct = 100;
                    }
                    if sys_backlight_set(pct) == 0 {
                        bright = pct;
                    }
                }
            }
            if lclick {
                let mut click_consumed = false;
                if add_open && add_list_mode {
                    click_consumed = true;
                    // seletor de arquivos: navegar / escolher
                    let mw = 520i32;
                    let mh = 340i32;
                    let cx = (w - mw) / 2;
                    let cy = (h - mh) / 2;
                    let cxbtn = cx + mw - 30;
                    let cybtn = cy + 5;
                    let up_x = cx + mw - 62;
                    let up_y = cy + 40;
                    if inr(mx, my, cxbtn, cybtn, 24, 20) {
                        add_open = false;
                    } else if inr(mx, my, up_x, up_y, 46, 20) {
                        picker_go_up();
                    } else if !inr(mx, my, cx, cy, mw, mh) {
                        add_open = false;
                    } else {
                        let list_y = cy + 92;
                        let row_h = 20i32;
                        let max_rows = ((cy + mh - 16 - list_y) / row_h).max(0);
                        let mut shown: i32 = 0;
                        let mut idx = PICKER_SCROLL;
                        while idx < PICKER_N && shown < max_rows {
                            let ry = list_y + shown * row_h;
                            if inr(mx, my, cx + 12, ry, mw - 24, row_h) {
                                if picker_is_dir(idx) {
                                    // entrar na pasta
                                    let name_ptr = picker_entry_name(idx);
                                    let mut namebuf = [0u8; 64];
                                    let mut ni = 0usize;
                                    let mut p = name_ptr;
                                    while ni < 63 { let b = *p; if b == 0 { break; } namebuf[ni]=b; ni+=1; p=p.add(1); }
                                    namebuf[ni]=0;
                                    picker_enter_dir(&namebuf);
                                } else {
                                    // arquivo selecionado: monta caminho completo e adiciona ao autostart
                                    let mut full = [0u8; 256];
                                    let mut n = 0usize;
                                    let mut i = 0usize;
                                    while i < 255 && PICKER_PATH[i] != 0 { full[n]=PICKER_PATH[i]; n+=1; i+=1; }
                                    if n == 0 || full[n-1] != b'/' { if n < 255 { full[n]=b'/'; n+=1; } }
                                    let name_ptr = picker_entry_name(idx);
                                    let mut p = name_ptr;
                                    while n < 255 { let b=*p; if b==0 { break; } full[n]=b; n+=1; p=p.add(1); }
                                    full[n]=0;
                                    if full[0] == b'/' && full[1] == b'/' {
                                        let mut k=0usize; while k+1<256 { full[k]=full[k+1]; k+=1; if full[k]==0 { break; } }
                                    }
                                    // adiciona ao autostart (ou ativa se ja existe)
                                    let mut found = false;
                                    let pl = slen(&full) as usize;
                                    for k in 0..dock_n as usize {
                                        let el = slen(&dock_rows[k].path) as usize;
                                        if el == pl && el > 0 {
                                            let mut same = true;
                                            for t in 0..el { if dock_rows[k].path[t] != full[t] { same=false; break; } }
                                            if same { autostart_on[k]=true; found=true; break; }
                                        }
                                    }
                                    if !found && (dock_n as usize) < 16 {
                                        let mut row = ZERO_ROW;
                                        let mut j=0usize;
                                        while j < pl && j < 159 { row.path[j]=full[j]; j+=1; }
                                        row.path[j]=0;
                                        row.title = path_basename(&row.path);
                                        dock_rows[dock_n as usize] = row;
                                        autostart_on[dock_n as usize] = true;
                                        dock_n += 1;
                                    }
                                    autostart_write(&dock_rows, dock_n, &autostart_on);
                                    add_open = false;
                                }
                                break;
                            }
                            shown += 1;
                            idx += 1;
                        }
                    }
                }
                if !click_consumed {
                for i in 0..6 {
                    if inr(mx, my, 10, 56 + i * 44, 156, 38) {
                        tab = i as i32;
                        scr_row = 0;
                    }
                }
                if tab == 2 && NET_BTN_Y > 0 {
                    if inr(mx, my, 196, NET_BTN_Y, 62, 22) {
                        EDIT_SEL = -1;
                        let _ = sys_net_config(0, 0, 0, 0, 0, 0);
                    } else if inr(mx, my, 266, NET_BTN_Y, 70, 22) {
                        let ni = sys_net_ip_info();
                        // troca o modo NO KERNEL ja': sem isto o gate
                        // do teclado (dhcp==0) nunca abre e digitar
                        // nao faz nada. Com ip/mask atuais (ou 0.0.0.0).
                        let _ = sys_net_config(1, ni.ip, ni.mask, ni.gw, ni.dns, ni.dns2);
                        let vals = [ni.ip, ni.mask, ni.gw, ni.dns, ni.dns2];
                        for fi in 0..5usize {
                            EDIT_LENS[fi] = ip_to_buf(vals[fi], &mut EDIT_BUFS[fi]);
                        }
                        EDIT_SEL = 0;
                    } else if NET_FIELD_Y > 0 {
                        for fi in 0..5usize {
                            let fy = NET_FIELD_Y + (fi as i32) * 26;
                            if inr(mx, my, 268, fy, 170, 21) {
                                let ni = sys_net_ip_info();
                                // em DHCP so' exibe: edicao apenas no
                                // modo manual (botao Manual troca o modo)
                                if ni.dhcp == 0 {
                                    let vals = [ni.ip, ni.mask, ni.gw, ni.dns, ni.dns2];
                                    EDIT_LENS[fi] = ip_to_buf(vals[fi], &mut EDIT_BUFS[fi]);
                                    EDIT_SEL = fi as i32;
                                }
                            }
                        }
                        let ay = NET_FIELD_Y + 5 * 26 + 4;
                        if inr(mx, my, 196, ay, 76, 22) && EDIT_SEL >= 0 {
                            let ip = parse_ip_str(&EDIT_BUFS[0], EDIT_LENS[0]);
                            let mask = parse_ip_str(&EDIT_BUFS[1], EDIT_LENS[1]);
                            let gw = parse_ip_str(&EDIT_BUFS[2], EDIT_LENS[2]);
                            let dns = parse_ip_str(&EDIT_BUFS[3], EDIT_LENS[3]);
                            let dns2 = parse_ip_str(&EDIT_BUFS[4], EDIT_LENS[4]);
                            let _ = sys_net_config(1, ip, mask, gw, dns, dns2);
                        }
                    }
                }
                if tab == 3 {
                    let tz = sc(128, 0, 0, 0, 0, 0, 0) as i32;
                    let utc = wall_local() as i32 - tz;
                    let row = DT_Y0 + 44;
                    let mut delta = 0i32;
                    if inr(mx, my, 196, row, 54, 22) { delta = -3600; }
                    else if inr(mx, my, 258, row, 54, 22) { delta = 3600; }
                    else if inr(mx, my, 320, row, 54, 22) { delta = -60; }
                    else if inr(mx, my, 382, row, 54, 22) { delta = 60; }
                    if delta != 0 {
                        let _ = sc(126, (utc + delta) as i64, 0, 0, 0, 0, 0);
                    }
                    let nrow = DT_Y0 + 76;
                    if inr(mx, my, 196, nrow, 208, 22) {
                        let t = ironui::net::ntp_sync(b"pool.ntp.br\0");
                        if t > 0 {
                            let _ = sc(126, t as i64, 0, 0, 0, 0, 0);
                            let m = b"NTP OK: horario sincronizado (pool.ntp.br)\0";
                            DT_MSG[..m.len()].copy_from_slice(m); DT_MSG_LEN = m.len() - 1;
                        } else {
                            let m = b"NTP falhou: verifique a rede\0";
                            DT_MSG[..m.len()].copy_from_slice(m); DT_MSG_LEN = m.len() - 1;
                        }
                    }
                    let trow = DT_Y0 + 118;
                    if inr(mx, my, 196, trow, 26, 22) {
                        let _ = sc(127, (tz - 3600) as i64, 0, 0, 0, 0, 0);
                    } else if inr(mx, my, 228, trow, 26, 22) {
                        let _ = sc(127, (tz + 3600) as i64, 0, 0, 0, 0, 0);
                    } else if inr(mx, my, 266, trow, 84, 22) {
                        let _ = sc(127, -3 * 3600i64, 0, 0, 0, 0, 0);
                    }
                }
                if tab == 4 && mx >= 196 && mx < 214 {
                    let ri = scr_row + (my - 110) / 20;
                    if ri >= 0
                        && ri < dock_n
                        && my >= 110 + ri * 20 - scr_row * 20
                        && my < 110 + ri * 20 - scr_row * 20 + 20
                    {
                        autostart_on[ri as usize] = !autostart_on[ri as usize];
                        autostart_write(&dock_rows, dock_n, &autostart_on);
                    }
                }
                if tab == 4 {
                    let ay_click = 110 + (dock_n as i32) * 20 + 6 + 22 - scr_row * 20;
                    if inr(mx, my, 196, ay_click, 210, 22) {
                        add_open = true;
                        add_list_mode = true;
                        picker_set_path(b"/\0");
                    }
                }
                if tab == 1 && mx >= 196 && mx < 214 {
                    let ri = scr_row + (my - 110) / 20;
                    if ri >= 0
                        && ri < dock_n
                        && my >= 110 + ri * 20 - scr_row * 20
                        && my < 110 + ri * 20 - scr_row * 20 + 20
                    {
                        let nh = if dock_rows[ri as usize].hidden { 0 } else { 1 };
                        if sys_dock_set_hidden(&dock_rows[ri as usize].dir.clone(), nh) == 0 {
                            dock_rows[ri as usize].hidden = nh != 0;
                        }
                    }
                }
                if tab == 0 && inr(mx, my, 192, track_y + 82, 300, 22) {
                    shadows_on = !shadows_on;
                    theme_shadow_write(shadows_on);
                }
                if bright >= 0 {
                    if inr(mx, my, track_x - 38, track_y - 6, 26, 22) {
                        let p = if bright - 5 < 0 { 0 } else { bright - 5 };
                        if sys_backlight_set(p) == 0 {
                            bright = p;
                        }
                    } else if inr(mx, my, track_x + track_w + 12, track_y - 6, 26, 22) {
                        let p = if bright + 5 > 100 { 100 } else { bright + 5 };
                        if sys_backlight_set(p) == 0 {
                            bright = p;
                        }
                    }
                }
                }
            }
            prev_mb = mb;
            // Teclado da edicao de rede FORA do bloco de clique:
            // dentro de `lclick` as teclas so' eram processadas no
            // frame do clique do mouse (digitar nao funcionava).
            if tab == 2 && EDIT_SEL >= 0 && sys_net_ip_info().dhcp == 0 {
                let fi = EDIT_SEL as usize;
                if key == 8 || key == 127 {
                    if EDIT_LENS[fi] > 0 {
                        EDIT_LENS[fi] -= 1;
                    }
                } else if (key >= 48 && key <= 57) || key == 46 {
                    if EDIT_LENS[fi] < 15 {
                        EDIT_BUFS[fi][EDIT_LENS[fi]] = key as u8;
                        EDIT_LENS[fi] += 1;
                    }
                }
            }

            let mut hov = -1i32;
            if !(add_open && add_list_mode) {
                for i in 0..6 {
                    if inr(mx, my, 10, 56 + i * 44, 156, 38) {
                        hov = 100 + i as i32;
                    }
                }
                if inr(mx, my, track_x - 6, track_y - 8, track_w + 12, 36) {
                    hov = 200;
                }
                if inr(mx, my, track_x - 38, track_y - 6, 26, 22) {
                    hov = 210;
                }
                if inr(mx, my, track_x + track_w + 12, track_y - 6, 26, 22) {
                    hov = 211;
                }
                if tab == 0 && inr(mx, my, 192, track_y + 82, 300, 22) {
                    hov = 212;
                }
                if tab == 1 {
                    for i in 0..dock_n as usize {
                        if inr(mx, my, 196, 110 + (i as i32 - scr_row) * 20, 18, 18) {
                            hov = 300 + i as i32;
                        }
                    }
                }
                if tab == 4 {
                    for i in 0..dock_n as usize {
                        if inr(mx, my, 196, 110 + (i as i32 - scr_row) * 20, 18, 18) {
                            hov = 500 + i as i32;
                        }
                    }
                }
                if (tab == 1 || tab == 4 || tab == 5)
                    && max_row > 0
                    && mx >= w - 22
                    && my >= sb_track_y
                    && my < sb_track_y + sb_track_h
                {
                    hov = 400;
                }
            }
            if tab == 4 {
                let mut rs = RenderStats {
                    ops: 0,
                    timeouts: 0,
                    max_backlog: 0,
                    drain_cycles: 0,
                    flush_seq: 0,
                    done_seq: 0,
                    backlog: 0,
                    tsc_hz: 0,
                    flips: 0,
                    flip_on: 0,
                    pad: 0,
                    gpu_batches: 0,
                    gpu_fallbacks: 0,
                    present_rechecks: 0,
                    gpu_win_blits: 0,
                    gpu_win_cpu: 0,
                    gpu_busy_tsc: 0,
                    gpu_bmp_blits: 0,
                    ggtt_free_slots: 0,
                    ggtt_total_slots: 0,
                    stolen_mb: 0,
                };
                if sys_render_stats(&mut rs) == 0 {
                    ggtt_free_s = rs.ggtt_free_slots;
                    ggtt_tot_s = rs.ggtt_total_slots;
                    stolen_mb_v = rs.stolen_mb;
                }
                let mi = sys_meminfo();
                ram_tot_mb = (((mi & 0xFFFF_FFFF) * 4096) / (1024 * 1024)) as u32;
                ram_free_mb = ((((mi >> 32) & 0xFFFF_FFFF) * 4096) / (1024 * 1024)) as u32;
            }
            let mut hh = 2166136261u32;
            hh = hash_mix(hh, tab as u32);
            hh = hash_mix(hh, bright as u32);
            hh = hash_mix(hh, shadows_on as u32);
            hh = hash_mix(hh, hov as u32);
            hh = hash_mix(hh, (mx * (mb & 1)) as u32);
            hh = hash_mix(hh, w as u32);
            hh = hash_mix(hh, h as u32);
            hh = hash_mix(hh, dock_n as u32);
            hh = hash_mix(hh, n_nets as u32);
            for i in 0..dock_n as usize {
                hh = hash_mix(hh, dock_rows[i].hidden as u32);
            }
            hh = hash_mix(hh, ram_free_mb);
            hh = hash_mix(hh, ggtt_free_s as u32);
            hh = hash_mix(hh, scr_row as u32);
            // rede: redesenha quando o IP/link mudam ou ao digitar
            if tab == 2 {
                let ni_h = sys_net_ip_info();
                hh = hash_mix(hh, ni_h.ip);
                hh = hash_mix(hh, ni_h.dhcp as u32);
                hh = hash_mix(hh, ni_h.link as u32);
                hh = hash_mix(hh, EDIT_SEL as u32);
                for fi in 0..5usize {
                    hh = hash_mix(hh, EDIT_LENS[fi] as u32);
                    for k in 0..EDIT_LENS[fi] {
                        hh = hash_mix(hh, EDIT_BUFS[fi][k] as u32);
                    }
                }
            }
            if have_hash && hh == last_hash {
                sys_sleep(33);
                continue;
            }
            last_hash = hh;
            have_hash = true;

            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, COL_BG);
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, 176, h, COL_SIDEBAR);
            trixie_irongfx::fx_text_scaled(&mut fxs, 14, 4, b"Config\0".as_ptr(), COL_ACCENT, COL_PANEL, 2);
            trixie_irongfx::fx_fill(&mut fxs, 14, 42, 148, 2, COL_ACCENT);
            for i in 0..6 {
                let ny = 56 + i * 44;
                let mut bgc = if tab == i as i32 { COL_ACCENT } else { COL_PANEL };
                let fg = if tab == i as i32 { COL_TEXT } else { COL_DIM };
                if hov == 100 + i as i32 && tab != i as i32 {
                    bgc = COL_HOVER;
                }
                trixie_irongfx::fx_fill(&mut fxs, 10, ny, 156, 38, bgc);
                let ic = if tab == i as i32 { COL_TEXT } else { COL_DIM };
                if i == 0 {
                    trixie_irongfx::fx_rect(&mut fxs, 18, ny + 10, 18, 13, ic);
                    trixie_irongfx::fx_fill(&mut fxs, 25, ny + 23, 4, 4, ic);
                } else if i == 1 {
                    trixie_irongfx::fx_fill(&mut fxs, 19, ny + 11, 4, 4, ic);
                    trixie_irongfx::fx_fill(&mut fxs, 25, ny + 11, 4, 4, ic);
                    trixie_irongfx::fx_fill(&mut fxs, 31, ny + 11, 4, 4, ic);
                    trixie_irongfx::fx_fill(&mut fxs, 18, ny + 20, 18, 4, ic);
                } else if i == 2 {
                    for dy in -5i32..=5 {
                        let hw = 5 - dy.abs() * 2 / 3;
                        trixie_irongfx::fx_fill(&mut fxs, 27 - hw, ny + 15 + dy, hw * 2 + 1, 1, ic);
                    }
                    trixie_irongfx::fx_fill(
                        &mut fxs,
                        26,
                        ny + 10,
                        1,
                        11,
                        if bgc == COL_PANEL { COL_PANEL } else { bgc },
                    );
                } else {
                    for dy in -5i32..=5 {
                        let hw = 5 - dy.abs() * 2 / 3;
                        if dy > -5 && dy < 5 {
                            trixie_irongfx::fx_fill(&mut fxs, 25 - hw, ny + 15 + dy, 1, 1, ic);
                            trixie_irongfx::fx_fill(&mut fxs, 29 + hw, ny + 15 + dy, 1, 1, ic);
                        } else {
                            trixie_irongfx::fx_fill(&mut fxs, 27 - hw, ny + 15 + dy, hw * 2 + 1, 1, ic);
                        }
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, 25, ny + 11, b"i\0".as_ptr(), ic, bgc, 1);
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, 44, ny + 14, tab_names[i as usize].as_ptr(), fg, bgc, 1);
            }
            trixie_irongfx::fx_fill(&mut fxs, 176, 0, 1, h, COL_LINE);
            let mut y = 84i32;
            if tab == 1 || tab == 4 || tab == 5 {
                trixie_irongfx::fx_set_clip(&mut fxs, 186, 80, w - 186, h - 96);
            }
            let mut ln = [0u8; 200];
            let mut nb = [0u8; 24];

            if tab == 0 {
                trixie_irongfx::fx_text_scaled(&mut fxs, 192, y - 6, b"Tela\0".as_ptr(), COL_ACCENT, COL_BG, 2);
                y += 26;
                ln = [0u8; 200];
                scat(&mut ln, b"Resolucao: \0");
                if info.scr_w > 0 && info.scr_h > 0 {
                    u2s(info.scr_w as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b"x\0");
                    u2s(info.scr_h as u32, &mut nb);
                    scat(&mut ln, &nb);
                } else {
                    scat(&mut ln, b"-\0");
                }
                if info.scr_pitch > 0 {
                    scat(&mut ln, b"  (pitch \0");
                    u2s(info.scr_pitch as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b")\0");
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, ln.as_ptr(), COL_TEXT, COL_BG, 1);
                y += 22;
                ln = [0u8; 200];
                scat(&mut ln, b"GPU: \0");
                scat(&mut ln, &gpu_model);
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, ln.as_ptr(), COL_DIM, COL_BG, 1);
                y += 34;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, track_y - 20, b"Brilho do painel\0".as_ptr(), COL_TEXT, COL_BG, 1);
                let track_col = if bright >= 0 { COL_PANEL } else { COL_BG };
                trixie_irongfx::fx_fill(&mut fxs, track_x - 38, track_y - 6, 26, 22, COL_PANEL);
                trixie_irongfx::fx_rect(
                    &mut fxs,
                    track_x - 38,
                    track_y - 6,
                    26,
                    22,
                    if hov == 210 { COL_ACCENT } else { COL_LINE },
                );
                trixie_irongfx::fx_text_scaled(&mut fxs, track_x - 29, track_y - 2, b"-\0".as_ptr(), if bright >= 0 { COL_TEXT } else { COL_DIM }, COL_PANEL, 1);
                trixie_irongfx::fx_fill(&mut fxs, track_x + track_w + 12, track_y - 6, 26, 22, COL_PANEL);
                trixie_irongfx::fx_rect(
                    &mut fxs,
                    track_x + track_w + 12,
                    track_y - 6,
                    26,
                    22,
                    if hov == 211 { COL_ACCENT } else { COL_LINE },
                );
                trixie_irongfx::fx_text_scaled(&mut fxs, track_x + track_w + 21, track_y - 2, b"+\0".as_ptr(), if bright >= 0 { COL_TEXT } else { COL_DIM }, COL_PANEL, 1);
                trixie_irongfx::fx_fill(&mut fxs, track_x, track_y, track_w, 10, track_col);
                if bright >= 0 {
                    let fillw = track_w * bright / 100;
                    trixie_irongfx::fx_fill(&mut fxs, track_x, track_y, fillw, 10, COL_ACCENT);
                    let mut kx = track_x + fillw - 5;
                    if kx < track_x {
                        kx = track_x;
                    }
                    trixie_irongfx::fx_fill(&mut fxs, kx, track_y - 4, 10, 18, COL_TEXT);
                }
                ln = [0u8; 200];
                if bright >= 0 {
                    u2s(bright as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b"%\0");
                } else {
                    scat(&mut ln, b"-\0");
                }
                trixie_irongfx::fx_text_scaled(&mut fxs, track_x + track_w + 46, track_y + 2, ln.as_ptr(), if bright >= 0 { COL_GREEN } else { COL_DIM }, COL_BG, 1);
                y = track_y + 36;
                if bright >= 0 {
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Arraste o controle ou use as teclas + e -\0".as_ptr(), COL_DIM, COL_BG, 1);
                } else {
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Brilho: nao suportado neste hardware\0".as_ptr(), COL_DIM, COL_BG, 1);
                }
                y += 22;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Modo de video: GOP herdado (modesetting pendente)\0".as_ptr(), COL_DIM, COL_BG, 1);
                {
                    let tog_y = y + 24;
                    trixie_irongfx::fx_fill(&mut fxs, 196, tog_y, 20, 20, COL_PANEL);
                    trixie_irongfx::fx_rect(
                        &mut fxs,
                        196,
                        tog_y,
                        20,
                        20,
                        if hov == 212 { COL_ACCENT } else { COL_LINE },
                    );
                    if shadows_on {
                        trixie_irongfx::fx_fill(&mut fxs, 200, tog_y + 4, 12, 12, COL_ACCENT);
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, 224, tog_y + 5, b"Sombras das janelas e menus\0".as_ptr(), COL_TEXT, COL_BG, 1);
                    trixie_irongfx::fx_text_scaled(&mut fxs, 224, tog_y + 24, b"Aplica na hora, sem reiniciar\0".as_ptr(), COL_DIM, COL_BG, 1);
                }
            } else if tab == 1 {
                y -= scr_row * 20;
                trixie_irongfx::fx_text_scaled(&mut fxs, 192, y - 6, b"Dock\0".as_ptr(), COL_ACCENT, COL_BG, 2);
                ln = [0u8; 200];
                scat(&mut ln, b"  \0");
                u2s(dock_n as u32, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b" app(s)\0");
                trixie_irongfx::fx_text_scaled(&mut fxs, 372, y, ln.as_ptr(), COL_DIM, COL_BG, 1);
                y += 26;
                if dock_n == 0 {
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Nenhum app encontrado em /aplicativos.\0".as_ptr(), COL_DIM, COL_BG, 1);
                }
                for i in 0..dock_n as usize {
                    if y >= h - 40 {
                        break;
                    }
                    {
                        let (bx, by) = (196, y + 1);
                        if dock_rows[i].hidden {
                            trixie_irongfx::fx_rect(&mut fxs, bx, by, 14, 14, COL_DIM);
                        } else {
                            trixie_irongfx::fx_fill(&mut fxs, bx, by, 14, 14, COL_ACCENT);
                            for d in 0..8 {
                                trixie_irongfx::fx_fill(&mut fxs, bx + 3 + d, by + 3 + d, 2, 2, COL_TEXT);
                                trixie_irongfx::fx_fill(&mut fxs, bx + 3 + d, by + 10 - d, 2, 2, COL_TEXT);
                            }
                        }
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, dock_rows[i].title.as_ptr(), if dock_rows[i].hidden { COL_DIM } else { COL_TEXT }, COL_BG, 1);
                    let mut maxc = (w - 396) / 8;
                    if maxc < 10 {
                        maxc = 10;
                    }
                    let mut p = [0u8; 160];
                    scpy(&mut p, &dock_rows[i].path);
                    if slen(&p) > maxc {
                        p[(maxc - 2) as usize] = b'.';
                        p[(maxc - 1) as usize] = b'.';
                        p[maxc as usize] = 0;
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, 376, y, p.as_ptr(), COL_DIM, COL_BG, 1);
                    y += 20;
                }
                y += 6;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Desmarcar oculta o app do dock (salva em dock.cfg).\0".as_ptr(), COL_DIM, COL_BG, 1);
            } else if tab == 2 {
                trixie_irongfx::fx_text_scaled(&mut fxs, 192, y - 6, b"Rede\0".as_ptr(), COL_ACCENT, COL_BG, 2);
                y += 26;
                if n_nets == 0 {
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Nenhuma interface de rede detectada no PCI.\0".as_ptr(), COL_DIM, COL_BG, 1);
                } else {
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Dispositivo        Barramento     IRQ\0".as_ptr(), COL_DIM, COL_BG, 1);
                    y += 20;
                    for i in 0..n_nets as usize {
                        let mut h1 = [0u8; 8];
                        let mut h2 = [0u8; 8];
                        ln = [0u8; 200];
                        hex4(nets[i].vendor as u32, &mut h1);
                        hex4(nets[i].device as u32, &mut h2);
                        scat(&mut ln, &h1);
                        scat(&mut ln, b":\0");
                        scat(&mut ln, &h2);
                        scat(&mut ln, b"   \0");
                        u2s(nets[i].bus as u32, &mut nb);
                        scat(&mut ln, &nb);
                        scat(&mut ln, b":\0");
                        u2s(nets[i].slot as u32, &mut nb);
                        scat(&mut ln, &nb);
                        scat(&mut ln, b".\0");
                        u2s(nets[i].func as u32, &mut nb);
                        scat(&mut ln, &nb);
                        scat(&mut ln, b"   IRQ \0");
                        u2s(nets[i].irq as u32, &mut nb);
                        scat(&mut ln, &nb);
                        trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, ln.as_ptr(), COL_TEXT, COL_BG, 1);
                        y += 20;
                    }
                }
                y += 8;
                {
                    // IP atual + modo (DHCP/manual), syscall 120
                    let ni = sys_net_ip_info();
                    let mut ips = [0u8; 24];
                    let _ = ip_str(ni.ip, &mut ips);
                    ln = [0u8; 200];
                    scat(&mut ln, b"IP: \0");
                    scat(&mut ln, &ips);
                    scat(&mut ln, if ni.dhcp != 0 { b"  (DHCP)\0" } else { b"  (manual)\0" });
                    if ni.link == 0 {
                        scat(&mut ln, b"  link down\0");
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, ln.as_ptr(), COL_TEXT, COL_BG, 1);
                }
                y += 24;
                NET_BTN_Y = y;
                {
                    let m = if sys_net_ip_info().dhcp != 0 { COL_ACCENT } else { COL_PANEL };
                    trixie_irongfx::fx_fill_rounded(&mut fxs, 196, y, 62, 22, 5, m);
                    trixie_irongfx::fx_text_scaled(&mut fxs, 208, y + 3, b"DHCP\0".as_ptr(), COL_TEXT, m, 1);
                    let m2 = if sys_net_ip_info().dhcp == 0 { COL_ACCENT } else { COL_PANEL };
                    trixie_irongfx::fx_fill_rounded(&mut fxs, 266, y, 70, 22, 5, m2);
                    trixie_irongfx::fx_text_scaled(&mut fxs, 274, y + 3, b"Manual\0".as_ptr(), COL_TEXT, m2, 1);
                }
                y += 30;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Mascara, gateway e DNS abaixo; clique num campo p/ editar.\0".as_ptr(), COL_DIM, COL_BG, 1);
                {
                    let ni = sys_net_ip_info();
                    let vals = [ni.ip, ni.mask, ni.gw, ni.dns, ni.dns2];
                    let labels: [&[u8]; 5] = [b"IP: \0", b"Mascara: \0", b"Gateway: \0", b"DNS 1: \0", b"DNS 2: \0"];
                    y += 26;
                    NET_FIELD_Y = y;
                    for fi in 0..5usize {
                        let fy = y + (fi as i32) * 26;
                        trixie_irongfx::fx_text_scaled(&mut fxs, 220, fy + 2, labels[fi].as_ptr(), COL_TEXT, COL_BG, 1);
                        let dhcp_on = sys_net_ip_info().dhcp != 0;
                        let boxc = if EDIT_SEL == fi as i32 { COL_ACCENT } else if dhcp_on { COL_DIM } else { COL_PANEL };
                        trixie_irongfx::fx_fill_rounded(&mut fxs, 268, fy, 170, 21, 4, COL_INPUT_BG);
                        trixie_irongfx::fx_fill(&mut fxs, 268, fy + 20, 170, 1, boxc);
                        let mut tb = [0u8; 18];
                        let tn = if EDIT_SEL == fi as i32 || !dhcp_on {
                            for k in 0..EDIT_LENS[fi] {
                                tb[k] = EDIT_BUFS[fi][k];
                            }
                            EDIT_LENS[fi]
                        } else {
                            ip_to_buf(vals[fi], &mut tb)
                        };
                        tb[tn] = 0;
                        trixie_irongfx::fx_text_scaled(&mut fxs, 274, fy + 2, tb.as_ptr(), COL_TEXT, COL_INPUT_BG, 1);
                        if EDIT_SEL == fi as i32 {
                            trixie_irongfx::fx_fill(&mut fxs, 274 + (tn as i32) * 8, fy + 2, 1, 16, COL_DIM);
                        }
                    }
                    y = NET_FIELD_Y + 5 * 26 + 4;
                    trixie_irongfx::fx_fill_rounded(&mut fxs, 196, y, 76, 22, 5, COL_GREEN);
                    trixie_irongfx::fx_text_scaled(&mut fxs, 208, y + 3, b"Aplicar\0".as_ptr(), COL_TEXT, COL_GREEN, 1);
                }
                y += 30;
            } else if tab == 3 {
                trixie_irongfx::fx_text_scaled(&mut fxs, 192, DT_Y0 - 16, b"Data e Hora\0".as_ptr(), COL_ACCENT, COL_BG, 2);
                let mut ln = [0u8; 200];
                let mut nb = [0u8; 24];
                let mut cur = [0u8; 24];
                let cn = fmt_datetime(wall_local(), &mut cur);
                cur[cn] = 0;
                scat(&mut ln, b"Agora: \0");
                scat(&mut ln, &cur);
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, DT_Y0 + 8, ln.as_ptr(), COL_TEXT, COL_BG, 1);
                ln = [0u8; 200];
                let tz = sc(128, 0, 0, 0, 0, 0, 0) as i32;
                let tzh = tz / 3600;
                scat(&mut ln, b"Fuso: UTC\0");
                if tzh >= 0 { scat(&mut ln, b"+"); }
                let mut tv = tzh;
                if tv < 0 { scat(&mut ln, b"-"); tv = -tv; }
                u2s(tv as u32, &mut nb);
                scat(&mut ln, &nb);
                if tz == -3 * 3600 { scat(&mut ln, b" (Brasilia - padrao)\0"); }
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, DT_Y0 + 26, ln.as_ptr(), COL_TEXT, COL_BG, 1);

                let row = DT_Y0 + 44;
                let blabels: [&[u8]; 4] = [b"-1h\0", b"+1h\0", b"-1min\0", b"+1min\0"];
                for k in 0..4usize {
                    let bx = 196 + (k as i32) * 62;
                    let col = if inr(mx, my, bx, row, 54, 22) { COL_ACCENT } else { COL_ACCENT };
                    trixie_irongfx::fx_fill_rounded(&mut fxs, bx, row, 54, 22, 5, col);
                    trixie_irongfx::fx_text_scaled(&mut fxs, bx + 8, row + 3, blabels[k].as_ptr(), COL_TEXT, col, 1);
                }
                let nrow = DT_Y0 + 76;
                let ncol = if inr(mx, my, 196, nrow, 208, 22) { COL_SURFACE2 } else { COL_GREEN };
                trixie_irongfx::fx_fill_rounded(&mut fxs, 196, nrow, 208, 22, 5, ncol);
                trixie_irongfx::fx_text_scaled(&mut fxs, 208, nrow + 3, b"Sincronizar NTP (pool.ntp.br)\0".as_ptr(), COL_TEXT, ncol, 1);
                if DT_MSG_LEN > 0 {
                    let mut m = [0u8; 82];
                    m[..DT_MSG_LEN].copy_from_slice(&DT_MSG[..DT_MSG_LEN]);
                    m[DT_MSG_LEN] = 0;
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, DT_Y0 + 102, m.as_ptr(), COL_DIM, COL_BG, 1);
                }
                let trow = DT_Y0 + 118;
                if inr(mx, my, 196, trow, 26, 22) { trixie_irongfx::fx_fill_rounded(&mut fxs, 196, trow, 26, 22, 5, COL_ACCENT); }
                else { trixie_irongfx::fx_fill_rounded(&mut fxs, 196, trow, 26, 22, 5, COL_PANEL); }
                trixie_irongfx::fx_text_scaled(&mut fxs, 206, trow + 3, b"-\0".as_ptr(), COL_TEXT, COL_PANEL, 1);
                if inr(mx, my, 228, trow, 26, 22) { trixie_irongfx::fx_fill_rounded(&mut fxs, 228, trow, 26, 22, 5, COL_ACCENT); }
                else { trixie_irongfx::fx_fill_rounded(&mut fxs, 228, trow, 26, 22, 5, COL_PANEL); }
                trixie_irongfx::fx_text_scaled(&mut fxs, 238, trow + 3, b"+\0".as_ptr(), COL_TEXT, COL_PANEL, 1);
                let bcol = if inr(mx, my, 266, trow, 84, 22) { COL_ACCENT } else { COL_PANEL };
                trixie_irongfx::fx_fill_rounded(&mut fxs, 266, trow, 84, 22, 5, bcol);
                trixie_irongfx::fx_text_scaled(&mut fxs, 272, trow + 3, b"Brasilia\0".as_ptr(), COL_TEXT, bcol, 1);
            } else if tab == 4 {
                y -= scr_row * 20;
                trixie_irongfx::fx_text_scaled(&mut fxs, 192, y - 6, b"Inicializacao\0".as_ptr(), COL_ACCENT, COL_BG, 2);
                ln = [0u8; 200];
                scat(&mut ln, b"  \0");
                u2s(dock_n as u32, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b" app(s)\0");
                trixie_irongfx::fx_text_scaled(&mut fxs, 424, y, ln.as_ptr(), COL_DIM, COL_BG, 1);
                y += 26;
                if dock_n == 0 {
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Nenhum app encontrado em /aplicativos.\0".as_ptr(), COL_DIM, COL_BG, 1);
                }
                for i in 0..dock_n as usize {
                    if y >= h - 40 {
                        break;
                    }
                    {
                        let (bx, by) = (196, y + 1);
                        if autostart_on[i] {
                            trixie_irongfx::fx_fill(&mut fxs, bx, by, 14, 14, COL_ACCENT);
                            for d in 0..8 {
                                trixie_irongfx::fx_fill(&mut fxs, bx + 3 + d, by + 3 + d, 2, 2, COL_TEXT);
                                trixie_irongfx::fx_fill(&mut fxs, bx + 3 + d, by + 10 - d, 2, 2, COL_TEXT);
                            }
                        } else {
                            trixie_irongfx::fx_rect(&mut fxs, bx, by, 14, 14, COL_DIM);
                        }
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, dock_rows[i].title.as_ptr(), COL_TEXT, COL_BG, 1);
                    let mut maxc = (w - 396) / 8;
                    if maxc < 10 {
                        maxc = 10;
                    }
                    let mut pth = [0u8; 160];
                    scpy(&mut pth, &dock_rows[i].path);
                    if slen(&pth) > maxc {
                        pth[(maxc - 2) as usize] = b'.';
                        pth[(maxc - 1) as usize] = b'.';
                        pth[maxc as usize] = 0;
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, 376, y, pth.as_ptr(), COL_DIM, COL_BG, 1);
                    y += 20;
                }
                y += 6;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Marcados abrem sozinhos ao iniciar a sessao.\0".as_ptr(), COL_DIM, COL_BG, 1);
                // botao Adicionar (seletor de apps) - abaixo da lista, dentro do fluxo
                let ay = y + 22;
                let bcol = if !add_open && inr(mx, my, 196, ay, 210, 22) { COL_ACCENT } else { COL_SURFACE2 };
                trixie_irongfx::fx_fill_rounded(&mut fxs, 196, ay, 210, 22, 5, bcol);
                trixie_irongfx::fx_text_scaled(&mut fxs, 208, ay + 3, b"Adicionar caminho\0".as_ptr(), COL_TEXT, bcol, 1);
            } else {
                y -= scr_row * 20;
                trixie_irongfx::fx_text_scaled(&mut fxs, 192, y - 6, b"Sobre\0".as_ptr(), COL_ACCENT, COL_BG, 2);
                y += 26;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Sistema\0".as_ptr(), COL_DIM, COL_BG, 1);
                y += 20;
                ln = [0u8; 200];
                scat(&mut ln, b"TrixieOS BUILD #\0");
                scat(&mut ln, if info.build[0] != 0 { &info.build } else { b"-\0" });
                spec_row(&mut fxs, y, b"Versao\0", &ln);
                y += 20;
                spec_row(&mut fxs, y, b"Kernel\0", b"x86_64\0");
                y += 28;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Hardware\0".as_ptr(), COL_DIM, COL_BG, 1);
                y += 20;
                spec_row(&mut fxs, y, b"CPU\0", &cpu_model);
                y += 20;
                ln = [0u8; 200];
                if info.cpus > 0 {
                    u2s(info.cpus as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b" nucleos\0");
                } else {
                    scat(&mut ln, b"-\0");
                }
                spec_row(&mut fxs, y, b"Nucleos\0", &ln);
                y += 20;
                ln = [0u8; 200];
                u2s(ram_tot_mb, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b" MiB (\0");
                u2s(ram_free_mb, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b" MiB livres)\0");
                spec_row(&mut fxs, y, b"Memoria RAM\0", &ln);
                y += 20;
                spec_row(&mut fxs, y, b"GPU\0", &gpu_model);
                y += 20;
                ln = [0u8; 200];
                if ggtt_tot_s != 0 {
                    let tot_mb = (ggtt_tot_s * 4096 / (1024 * 1024)) as u32;
                    let used_mb = ((ggtt_tot_s - ggtt_free_s) * 4096 / (1024 * 1024)) as u32;
                    u2s(used_mb, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b" de \0");
                    u2s(tot_mb, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b" MiB (GGTT)\0");
                    if stolen_mb_v != 0 {
                        scat(&mut ln, b" + \0");
                        u2s(stolen_mb_v as u32, &mut nb);
                        scat(&mut ln, &nb);
                        scat(&mut ln, b" MiB stolen\0");
                    }
                } else {
                    scat(&mut ln, b"- (sem iGPU)\0");
                }
                spec_row(&mut fxs, y, b"Memoria de video\0", &ln);
                y += 28;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Graficos\0".as_ptr(), COL_DIM, COL_BG, 1);
                y += 20;
                // API grafica: detectada automaticamente pelos caps do IronGFX
                let mut api_ln = [0u8; 200];
                let mut nb2 = [0u8; 24];
                scat(&mut api_ln, b"IronGFX \0");
                u2s(caps.abi_major as u32, &mut nb2); scat(&mut api_ln, &nb2);
                scat(&mut api_ln, b".\0");
                u2s(caps.abi_minor as u32, &mut nb2); scat(&mut api_ln, &nb2);
                if gfx_engines & 1 != 0 {
                    scat(&mut api_ln, b" (2D: BCS ativo)\0");
                } else {
                    scat(&mut api_ln, b" (2D: software)\0");
                }
                if gfx_engines & 2 != 0 { /* 3D reservado/ativo */ }
                spec_row(&mut fxs, y, b"API grafica\0", &api_ln);
                y += 20;
                ln = [0u8; 200];
                if info.scr_w > 0 && info.scr_h > 0 {
                    u2s(info.scr_w as u32, &mut nb);
                    scat(&mut ln, &nb);
                    scat(&mut ln, b"x\0");
                    u2s(info.scr_h as u32, &mut nb);
                    scat(&mut ln, &nb);
                    if info.scr_pitch > 0 {
                        scat(&mut ln, b" (pitch \0");
                        u2s(info.scr_pitch as u32, &mut nb);
                        scat(&mut ln, &nb);
                        scat(&mut ln, b")\0");
                    }
                } else {
                    scat(&mut ln, b"-\0");
                }
                spec_row(&mut fxs, y, b"Tela\0", &ln);
                y += 20;
                spec_row(&mut fxs, y, b"Modo de video\0", b"GOP herdado\0");
                y += 28;
                trixie_irongfx::fx_text_scaled(&mut fxs, 220, y, b"Configuracoes v1.0\0".as_ptr(), COL_DIM, COL_BG, 1);
            }

            trixie_irongfx::fx_reset_clip(&mut fxs);
            if (tab == 1 || tab == 4 || tab == 5) && max_row > 0 {
                trixie_irongfx::fx_fill(&mut fxs, w - 16, sb_track_y, 10, sb_track_h, COL_LINE);
                trixie_irongfx::fx_fill(
                    &mut fxs,
                    w - 16,
                    sb_thumb_y,
                    10,
                    sb_thumb_h,
                    if hov == 400 { COL_ACCENT } else { COL_DIM },
                );
            }
            if add_open && add_list_mode {
                let mw = 520i32;
                let mh = 340i32;
                let x0 = (w - mw) / 2;
                let y0 = (h - mh) / 2;
                // sombra simples (5 degraus) se habilitada
                if shadows_on {
                    let steps: [(i32, u32); 5] = [(10, 0x0A0C10), (8, 0x0C0F14), (6, 0x10131B), (4, 0x131822), (2, 0x161C26)];
                    for (e, col) in steps {
                        trixie_irongfx::fx_fill(&mut fxs, x0 - e, y0 - e + 3, mw + 2 * e, mh + 2 * e, col);
                    }
                }
                // janela (fundo arredondado)
                trixie_irongfx::fx_fill_rounded(&mut fxs, x0, y0, mw, mh, 8, COL_PANEL);
                trixie_irongfx::fx_rect(&mut fxs, x0, y0, mw, mh, COL_LINE);
                // barra de titulo
                trixie_irongfx::fx_fill(&mut fxs, x0 + 1, y0 + 1, mw - 2, 30, 0x2D3440);
                trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 14, y0 + 9, b"Escolher executavel\0".as_ptr(), COL_TEXT, 0x2D3440, 1);
                // botao fechar (X)
                let cxbtn = x0 + mw - 30;
                let cybtn = y0 + 5;
                let close_hov = inr(mx, my, cxbtn, cybtn, 24, 20);
                trixie_irongfx::fx_fill_rounded(&mut fxs, cxbtn, cybtn, 24, 20, 4, if close_hov { 0xC42B1C } else { 0x3A3F4A });
                trixie_irongfx::fx_text_scaled(&mut fxs, cxbtn + 7, cybtn + 4, b"X\0".as_ptr(), COL_TEXT, if close_hov { 0xC42B1C } else { 0x3A3F4A }, 1);

                // barra de caminho
                trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 16, y0 + 44, b"Pasta:\0".as_ptr(), COL_DIM, COL_PANEL, 1);
                trixie_irongfx::fx_fill_rounded(&mut fxs, x0 + 70, y0 + 40, mw - 140, 20, 4, COL_INPUT_BG);
                // mostra path atual (truncado)
                let mut pshow = [0u8; 256];
                let mut pi = 0usize;
                while pi < 255 && PICKER_PATH[pi] != 0 { pshow[pi] = PICKER_PATH[pi]; pi += 1; }
                pshow[pi] = 0;
                let maxp = ((mw - 150) / 8).max(8);
                if slen(&pshow) > maxp {
                    // mostra o final
                    let lenp = slen(&pshow) as usize;
                    let start = lenp.saturating_sub(maxp as usize);
                    let mut tmp = [0u8; 256];
                    let mut t = 0usize;
                    tmp[t] = b'.'; t+=1; tmp[t]=b'.'; t+=1; tmp[t]=b'.'; t+=1;
                    let mut k = start;
                    while k < lenp && t < 255 { tmp[t] = pshow[k]; t+=1; k+=1; }
                    tmp[t]=0;
                    trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 76, y0 + 44, tmp.as_ptr(), COL_TEXT, COL_INPUT_BG, 1);
                } else {
                    trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 76, y0 + 44, pshow.as_ptr(), COL_TEXT, COL_INPUT_BG, 1);
                }
                // botao "Subir"
                let up_x = x0 + mw - 62;
                let up_y = y0 + 40;
                let up_hov = inr(mx, my, up_x, up_y, 46, 20);
                trixie_irongfx::fx_fill_rounded(&mut fxs, up_x, up_y, 46, 20, 4, if up_hov { COL_ACCENT } else { COL_SURFACE2 });
                trixie_irongfx::fx_text_scaled(&mut fxs, up_x + 8, up_y + 4, b"Subir\0".as_ptr(), COL_TEXT, if up_hov { COL_ACCENT } else { COL_SURFACE2 }, 1);

                // cabecalho
                trixie_irongfx::fx_fill(&mut fxs, x0 + 12, y0 + 68, mw - 24, 20, COL_SURFACE2);
                trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 20, y0 + 72, b"Nome\0".as_ptr(), COL_DIM, COL_SURFACE2, 1);
                trixie_irongfx::fx_text_scaled(&mut fxs, x0 + mw - 120, y0 + 72, b"Tipo\0".as_ptr(), COL_DIM, COL_SURFACE2, 1);

                // lista de entradas
                let list_y = y0 + 92;
                let row_h = 20i32;
                let max_rows = ((y0 + mh - 16 - list_y) / row_h).max(0);
                let mut shown: i32 = 0;
                let mut idx = PICKER_SCROLL;
                while idx < PICKER_N && shown < max_rows {
                    let ry = list_y + shown * row_h;
                    let rowbg = if inr(mx, my, x0 + 12, ry, mw - 24, row_h) { COL_HOVER } else { COL_PANEL };
                    trixie_irongfx::fx_fill(&mut fxs, x0 + 12, ry, mw - 24, row_h, rowbg);
                    let is_dir = picker_is_dir(idx);
                    // icone simples: [D] ou [F]
                    let icon = if is_dir { b"[D]\0".as_ptr() } else { b"[F]\0".as_ptr() };
                    let icon_col = if is_dir { 0xE5C07B } else { COL_DIM };
                    trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 20, ry + 4, icon, icon_col, rowbg, 1);
                    // nome
                    let name_ptr = picker_entry_name(idx);
                    let mut namebuf = [0u8; 80];
                    let mut ni = 0usize;
                    let mut p = name_ptr;
                    while ni < 79 {
                        let b = *p;
                        if b == 0 { break; }
                        namebuf[ni] = b; ni += 1; p = p.add(1);
                    }
                    namebuf[ni] = 0;
                    let maxn = ((mw - 160) / 8).max(6);
                    if slen(&namebuf) > maxn {
                        namebuf[(maxn - 2) as usize] = b'.';
                        namebuf[(maxn - 1) as usize] = b'.';
                        namebuf[maxn as usize] = 0;
                    }
                    trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 52, ry + 4, namebuf.as_ptr(), COL_TEXT, rowbg, 1);
                    // tipo
                    let kind = if is_dir { b"Pasta\0".as_ptr() } else { b"Arquivo\0".as_ptr() };
                    trixie_irongfx::fx_text_scaled(&mut fxs, x0 + mw - 120, ry + 4, kind, COL_DIM, rowbg, 1);
                    shown += 1;
                    idx += 1;
                }
                if PICKER_N == 0 {
                    trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 20, list_y + 6, b"(pasta vazia)\0".as_ptr(), COL_DIM, COL_PANEL, 1);
                }
                // rodape
                trixie_irongfx::fx_text_scaled(&mut fxs, x0 + 16, y0 + mh - 20, b"Clique em pasta para abrir, em arquivo para adicionar.\0".as_ptr(), COL_DIM, COL_PANEL, 1);
            }
            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(33);
        }
    }
}
