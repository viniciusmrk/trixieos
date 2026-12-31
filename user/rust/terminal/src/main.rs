//! Terminal TrixieOS em Rust — porta 1:1 de user/terminal.c
//! (comandos, historico persistido, env, tab-complete, scroll).
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};

extern crate alloc;
#[global_allocator]
static GLOBAL_ALLOC: ironui::heap::SbrkAlloc = ironui::heap::SbrkAlloc;

const K_UP: i32 = 0x80;
const K_DOWN: i32 = 0x81;
const K_LEFT: i32 = 0x82;
const K_RIGHT: i32 = 0x83;
const K_HOME: i32 = 0x84;
const K_END: i32 = 0x85;
const K_PGUP: i32 = 0x86;
const K_PGDN: i32 = 0x87;
const K_DEL: i32 = 0x88;

// ---------- syscalls ----------
#[inline(always)]
unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") a4,
            in("r8") a5,
            in("r9") a6,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    ret
}
unsafe fn sys_exit() -> ! {
    unsafe { sc(0, 0, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("hlt") }
    }
}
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
#[repr(C)]
struct AppEvent {
    ty: i32,
    key: i32,
    mx: i32,
    my: i32,
    mb: i32,
}
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 {
    unsafe { sc(16, e as *mut AppEvent as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_sleep(ms: i64) {
    unsafe { sc(17, ms, 0, 0, 0, 0, 0) };
}
unsafe fn sys_ticks() -> i64 {
    unsafe { sc(18, 0, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_write(path: &[u8], buf: &[u8]) -> i64 {
    unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) }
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
unsafe fn sys_vfs_stat(path: &[u8], size_out: &mut u32, ty_out: &mut u8) -> i64 {
    let mut tp = 0u32;
    let r = unsafe {
        sc(
            33,
            path.as_ptr() as i64,
            size_out as *mut u32 as i64,
            &mut tp as *mut u32 as i64,
            0,
            0,
            0,
        )
    };
    if r == 0 {
        *ty_out = tp as u8;
    }
    r
}
unsafe fn sys_vfs_mkdir(path: &[u8]) -> i64 {
    unsafe { sc(34, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_create(path: &[u8]) -> i64 {
    unsafe { sc(35, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_unlink(path: &[u8]) -> i64 {
    unsafe { sc(36, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_vfs_rename(oldp: &[u8], newp: &[u8]) -> i64 {
    unsafe { sc(37, oldp.as_ptr() as i64, newp.as_ptr() as i64, 0, 0, 0, 0) }
}
unsafe fn sys_reboot() -> ! {
    unsafe { sc(40, 0, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("hlt") }
    }
}
unsafe fn sys_shutdown() -> ! {
    unsafe { sc(41, 0, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("hlt") }
    }
}
unsafe fn sys_kill(id: i32) -> i64 {
    unsafe { sc(43, id as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_getpid() -> i64 {
    unsafe { sc(44, 0, 0, 0, 0, 0, 0) }
}
#[repr(C)]
struct TaskInfo {
    id: i32,
    state: i32,
    name: [u8; 32],
    cpu_ticks: u64,
    mem_bytes: u64,
    parent_id: i32,
    flags: u32,
}
const ZERO_TASK: TaskInfo = TaskInfo {
    id: 0,
    state: 0,
    name: [0; 32],
    cpu_ticks: 0,
    mem_bytes: 0,
    parent_id: 0,
    flags: 0,
};
unsafe fn sys_ps(buf: &mut [TaskInfo], max: i32) -> i64 {
    unsafe { sc(42, buf.as_mut_ptr() as i64, max as i64, 0, 0, 0, 0) }
}
#[repr(C)]
struct Statfs {
    total_bytes: u64,
    free_bytes: u64,
    block_size: u32,
    pad: u32,
}
unsafe fn sys_statfs(st: &mut Statfs) -> i64 {
    unsafe { sc(68, st as *mut Statfs as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_meminfo() -> u64 {
    unsafe { sc(69, 0, 0, 0, 0, 0, 0) as u64 }
}
unsafe fn sys_app_install(path: &[u8]) -> i64 {
    unsafe { sc(74, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_backlight_set(pct: i32) -> i64 {
    unsafe { sc(101, pct as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_backlight_get() -> i64 {
    unsafe { sc(102, 0, 0, 0, 0, 0, 0) }
}
// ---------- rede (ping/DNS, syscalls 110-121) ----------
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
#[repr(C)]
#[derive(Clone, Copy)]
struct SockAddr {
    ip: u32,
    port: u16,
    pad: u16,
}
unsafe fn sys_net_info() -> NetInfo {
    let mut ni = NetInfo::default();
    unsafe { sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0) };
    ni
}
unsafe fn sys_ping(ip: u32, timeout_ms: i64) -> i64 {
    unsafe { sc(121, ip as i64, timeout_ms, 0, 0, 0, 0) }
}
fn ping_ip4(a: u8, b: u8, c: u8, d: u8) -> u32 {
    ((a as u32) << 24) | ((b as u32) << 16) | ((c as u32) << 8) | d as u32
}
fn ping_parse_ipv4(s: &[u8]) -> Option<u32> {
    let mut ip: u32 = 0;
    let mut part: u32 = 0;
    let mut ndots = 0;
    let mut any = false;
    for &c in s {
        if c == 0 {
            break;
        }
        if c == b'.' {
            if !any || part > 255 {
                return None;
            }
            ip = (ip << 8) | part;
            part = 0;
            any = false;
            ndots += 1;
        } else if c.is_ascii_digit() {
            part = part * 10 + (c - b'0') as u32;
            any = true;
        } else {
            return None;
        }
    }
    if ndots != 3 || !any || part > 255 {
        return None;
    }
    Some((ip << 8) | part)
}
fn ping_get16(b: &[u8], o: usize) -> u16 {
    ((b[o] as u16) << 8) | b[o + 1] as u16
}
fn ping_get32(b: &[u8], o: usize) -> u32 {
    ((b[o] as u32) << 24) | ((b[o + 1] as u32) << 16) | ((b[o + 2] as u32) << 8) | b[o + 3] as u32
}
fn ping_dec(v: u32) -> [u8; 12] {
    let mut out = [0u8; 12];
    let mut tmp = [0u8; 10];
    let mut n = 0usize;
    let mut x = v;
    loop {
        tmp[n] = b'0' + (x % 10) as u8;
        n += 1;
        x /= 10;
        if x == 0 {
            break;
        }
    }
    for i in 0..n {
        out[i] = tmp[n - 1 - i];
    }
    out
}
fn ping_ip_str(ip: u32, out: &mut [u8; 24]) {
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
    out[n] = 0;
}
/// Segundos decimais estilo Linux ("1", "1.5", "0.2") -> ms, -1 invalido.
fn ping_parse_sec(tok: &[u8]) -> i64 {
    let mut ip: i64 = 0;
    let mut frac: i64 = 0;
    let mut fdig = 0i32;
    let mut seen_dot = false;
    let mut any = false;
    for &c in tok {
        if c == b'.' {
            if seen_dot {
                return -1;
            }
            seen_dot = true;
        } else if c.is_ascii_digit() {
            any = true;
            if seen_dot {
                if fdig < 3 {
                    frac = frac * 10 + (c - b'0') as i64;
                    fdig += 1;
                }
            } else {
                ip = ip * 10 + (c - b'0') as i64;
                if ip > 100000 {
                    return -1;
                }
            }
        } else {
            return -1;
        }
    }
    if !any {
        return -1;
    }
    while fdig < 3 {
        frac *= 10;
        fdig += 1;
    }
    ip * 1000 + frac
}
/// Anexa ms em decimos no formato iputils: "10.0" (tenths = ms*10).
fn ping_scat_ms1(ln: &mut [u8; 160], tenths: i64) {
    let mut nb = [0u8; 24];
    i2s((tenths / 10) as i32, &mut nb);
    scat(ln, &nb);
    scat(ln, b".\0");
    nb = [0u8; 24];
    i2s((tenths % 10) as i32, &mut nb);
    scat(ln, &nb);
}
fn ping_isqrt(v: i64) -> i64 {
    if v <= 0 {
        return 0;
    }
    let mut r = v;
    let mut x = v / 2 + 1;
    loop {
        let y = (x + r / x) / 2;
        if y >= x {
            return x;
        }
        x = y;
        r = v / x;
    }
}
static mut DNS_LAST_RCODE: u8 = 0;
static mut DNS_LAST_AN: u16 = 0;
static mut DNS_LAST_TC: bool = false;
/// cache positivo de respostas A (por processo): TTL do registro, com
/// teto de 1 dia (RFC 1035 3.2.1); expira por tempo em segundos.
const DNS_CACHE_N: usize = 16;
static mut DNS_CACHE_NAME: [[u8; 64]; DNS_CACHE_N] = [[0; 64]; DNS_CACHE_N];
static mut DNS_CACHE_LEN: [usize; DNS_CACHE_N] = [0; DNS_CACHE_N];
static mut DNS_CACHE_IP: [u32; DNS_CACHE_N] = [0; DNS_CACHE_N];
static mut DNS_CACHE_EXP: [u64; DNS_CACHE_N] = [0; DNS_CACHE_N];
static mut DNS_CACHE_RR: usize = 0;

unsafe fn dns_cache_get(name: &[u8]) -> Option<u32> {
    unsafe {
        let now = sys_ticks() as u64 / 100;
        for e in 0..DNS_CACHE_N {
            let l = DNS_CACHE_LEN[e];
            if l > 0 && l == name.len() && DNS_CACHE_NAME[e][..l] == name[..l] && DNS_CACHE_EXP[e] > now {
                return Some(DNS_CACHE_IP[e]);
            }
        }
        None
    }
}

unsafe fn dns_cache_put(name: &[u8], ip: u32, ttl: u32) {
    unsafe {
        if ttl == 0 || name.len() == 0 || name.len() > 63 {
            return;
        }
        let i = DNS_CACHE_RR;
        DNS_CACHE_RR = (DNS_CACHE_RR + 1) % DNS_CACHE_N;
        let t = ttl.min(86400) as u64;
        DNS_CACHE_NAME[i] = [0; 64];
        DNS_CACHE_NAME[i][..name.len()].copy_from_slice(name);
        DNS_CACHE_LEN[i] = name.len();
        DNS_CACHE_IP[i] = ip;
        DNS_CACHE_EXP[i] = sys_ticks() as u64 / 100 + t;
    }
}

/// Decodifica um nome DNS (RFC 1035 4.1.4, com ponteiros de compressao)
/// para `out` em minusculas separado por '.'. Devolve (offset apos o
/// nome na posicao original, tamanho do nome em `out`).
fn dns_read_name(resp: &[u8], start: usize, out: &mut [u8; 256]) -> Option<(usize, usize)> {
    let mut p = start;
    let mut after = usize::MAX;
    let mut n = 0usize;
    let mut jumps = 0u32;
    loop {
        if p >= resp.len() {
            return None;
        }
        let l = resp[p] as usize;
        if l & 0xC0 == 0xC0 {
            if p + 1 >= resp.len() {
                return None;
            }
            if after == usize::MAX {
                after = p + 2;
            }
            jumps += 1;
            if jumps > 16 {
                return None;
            }
            p = ((l & 0x3F) << 8) | resp[p + 1] as usize;
            continue;
        }
        if l & 0xC0 != 0 {
            return None;
        }
        p += 1;
        if l == 0 {
            break;
        }
        if p + l > resp.len() || n + l + 1 > out.len() {
            return None;
        }
        if n > 0 {
            out[n] = b'.';
            n += 1;
        }
        for k in 0..l {
            out[n] = resp[p + k].to_ascii_lowercase();
            n += 1;
        }
        p += l;
    }
    if after == usize::MAX {
        after = p;
    }
    Some((after, n))
}

/// Resolve `host` (A) via DNS/UDP 53 com DNS1 e depois DNS2. Valida a
/// resposta como um resolvedor de verdade: ID, QR, pergunta ecoada,
/// origem (IP/porta 53) e cadeia CNAME ate o registro A do nome.
unsafe fn ping_dns_resolve(host: &[u8]) -> u32 {
    unsafe {
        if let Some(ip) = ping_parse_ipv4(host) {
            return ip;
        }
        DNS_LAST_RCODE = 0;
        DNS_LAST_AN = 0;
        DNS_LAST_TC = false;
        let hl = host.len().min(255);
        let mut lname = [0u8; 256];
        for k in 0..hl {
            lname[k] = host[k].to_ascii_lowercase();
        }
        if hl <= 63 {
            if let Some(ip) = dns_cache_get(&lname[..hl]) {
                return ip;
            }
        }
        let ni = sys_net_info();
        let mut servers = [0u32; 2];
        let mut ns = 0usize;
        if ni.dns != 0 {
            servers[ns] = ni.dns;
            ns += 1;
        }
        if ni.dns2 != 0 && ni.dns2 != ni.dns {
            servers[ns] = ni.dns2;
            ns += 1;
        }
        if ns == 0 {
            servers[0] = ping_ip4(10, 0, 2, 3);
            ns = 1;
        }
        let fd = sc(110, 2, 0, 0, 0, 0, 0);
        if fd < 0 {
            return 0;
        }
        let mut result = 0u32;
        let mut found_ttl = 0u32;
        'servers: for si in 0..ns {
            let server = servers[si];
            let dns_addr = SockAddr { ip: server, port: 53, pad: 0 };
            for _try in 0..2 {
                let mut q = [0u8; 512];
                let qid = ((sys_ticks() as u16) ^ 0xBEEF) as u64;
                q[0] = (qid >> 8) as u8;
                q[1] = qid as u8;
                q[2] = 1; // RD=1 (recursao desejada)
                q[5] = 1;
                let mut o = 12usize;
                let mut ok = true;
                for label in host.split(|&c| c == b'.') {
                    if label.is_empty() || label.len() > 63 || o + 1 + label.len() > q.len() {
                        ok = false;
                        break;
                    }
                    q[o] = label.len() as u8;
                    o += 1;
                    for &c in label {
                        q[o] = c;
                        o += 1;
                    }
                }
                if !ok {
                    break 'servers;
                }
                q[o] = 0;
                o += 1;
                q[o + 1] = 1; // QTYPE A
                q[o + 3] = 1; // QCLASS IN
                let qlen = o + 4;
                if sc(115, fd, q.as_ptr() as i64, qlen as i64, &dns_addr as *const SockAddr as i64, 0, 0) < 0 {
                    continue;
                }
                let mut buf = [0u8; 512];
                let mut from = SockAddr { ip: 0, port: 0, pad: 0 };
                let n = sc(116, fd, buf.as_mut_ptr() as i64, buf.len() as i64, &mut from as *mut SockAddr as i64, 3000, 0);
                if n < 12 {
                    continue;
                }
                let resp = &buf[..n as usize];
                if ping_get16(resp, 0) != qid as u16 || resp[2] & 0x80 == 0 {
                    continue;
                }
                if from.ip != server || from.port != 53 {
                    continue;
                }
                DNS_LAST_RCODE = resp[3] & 0x0F;
                DNS_LAST_AN = ping_get16(resp, 6);
                DNS_LAST_TC = resp[2] & 0x02 != 0;
                let qd = ping_get16(resp, 4) as usize;
                let an = ping_get16(resp, 6) as usize;
                let mut p = 12usize;
                let mut qok = true;
                for _ in 0..qd {
                    let mut qn = [0u8; 256];
                    match dns_read_name(resp, p, &mut qn) {
                        Some((after, nl)) => {
                            if qn[..nl] != lname[..hl] {
                                qok = false;
                            }
                            p = after + 4;
                        }
                        None => {
                            qok = false;
                            break;
                        }
                    }
                }
                if !qok {
                    continue;
                }
                let mut cur = lname;
                let mut cur_len = hl;
                let mut found = 0u32;
                for _ in 0..an {
                    let mut on = [0u8; 256];
                    let (after, onl) = match dns_read_name(resp, p, &mut on) {
                        Some(v) => v,
                        None => break,
                    };
                    p = after;
                    if p + 10 > resp.len() {
                        break;
                    }
                    let typ = ping_get16(resp, p);
                    let rdlen = ping_get16(resp, p + 8) as usize;
                    let ttl = ping_get32(resp, p + 4);
                    p += 10;
                    if p + rdlen > resp.len() {
                        break;
                    }
                    if on[..onl] == cur[..cur_len] {
                        if typ == 5 {
                            let mut tn = [0u8; 256];
                            if let Some((_, tl)) = dns_read_name(resp, p, &mut tn) {
                                cur = tn;
                                cur_len = tl;
                            }
                        } else if typ == 1 && rdlen == 4 {
                            found = ping_get32(resp, p);
                            found_ttl = ttl;
                            break;
                        }
                    }
                    p += rdlen;
                }
                if found != 0 {
                    result = found;
                    if hl <= 63 {
                        dns_cache_put(&lname[..hl], found, found_ttl);
                    }
                    break 'servers;
                }
            }
        }
        let _ = sc(119, fd, 0, 0, 0, 0, 0);
        result
    }
}
const SCHED_FLAG_KERNEL: u32 = 1;
const SCHED_FLAG_IDLE: u32 = 2;

// ---------- helpers ----------
fn slen(s: &[u8]) -> i32 {
    let mut n = 0;
    while n < s.len() as i32 && s[n as usize] != 0 {
        n += 1;
    }
    n
}
fn scpy(d: &mut [u8], s: &[u8]) {
    if d.is_empty() {
        return;
    }
    if s.is_empty() {
        d[0] = 0;
        return;
    }
    let mut i = 0;
    while s[i] != 0 && i < d.len() - 1 {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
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
fn seqs(a: &[u8], b: &[u8]) -> bool {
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
fn sstarts(s: &[u8], p: &[u8]) -> bool {
    let mut i = 0;
    while p[i] != 0 {
        if s[i] != p[i] {
            return false;
        }
        i += 1;
    }
    true
}
fn i2s(v0: i32, b: &mut [u8]) {
    let mut t = [0u8; 16];
    let mut i = 0;
    let mut v = v0;
    if v == 0 {
        b[0] = b'0';
        b[1] = 0;
        return;
    }
    let neg = v < 0;
    if neg {
        v = -v;
    }
    while v > 0 {
        t[i] = b'0' + (v % 10) as u8;
        i += 1;
        v /= 10;
    }
    let mut j = 0;
    if neg {
        b[j] = b'-';
        j += 1;
    }
    while i > 0 {
        i -= 1;
        b[j] = t[i];
        j += 1;
    }
    b[j] = 0;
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

// ---------- estado do terminal ----------
const MAXL: usize = 300;
const COLS: usize = 96;
const HIST: usize = 48;
const ENVN: usize = 16;
const HIST_PATH: &[u8] = b"/usuario/.term_history\0";

struct Term {
    lines: [[u8; COLS]; MAXL],
    fg: [u32; MAXL],
    count: i32,
    view: i32,
    follow: bool,
    hist: [[u8; 128]; HIST],
    hcount: i32,
    hpos: i32,
    envk: [[u8; 32]; ENVN],
    envv: [[u8; 96]; ENVN],
    envc: i32,
    prev_cwd: [u8; 128],
    // ping em andamento (maquina de estados no loop principal:
    // 1 passo por vez, Ctrl-C/Esc interrompe com estatisticas)
    ping_on: bool,
    ping_ip: u32,
    ping_host: [u8; 64],
    ping_seq: i32,
    ping_tx: i32,
    ping_rx: i32,
    ping_left: i32,
    ping_timeout_ms: i64,
    ping_interval_ticks: i64,
    ping_next: i64,
    ping_start: i64,
    ping_min: i64,
    ping_max: i64,
    ping_sum: i64,
    ping_sumsq: i64,
    ping_verbose: bool,
    ping_vsocksent: bool,
    ping_deadline: i64,
}
impl Term {
    fn new() -> Self {
        Term {
            lines: [[0; COLS]; MAXL],
            fg: [0; MAXL],
            count: 0,
            view: 0,
            follow: true,
            hist: [[0; 128]; HIST],
            hcount: 0,
            hpos: 0,
            envk: [[0; 32]; ENVN],
            envv: [[0; 96]; ENVN],
            envc: 0,
            prev_cwd: [0; 128],
            ping_on: false,
            ping_ip: 0,
            ping_host: [0; 64],
            ping_seq: 0,
            ping_tx: 0,
            ping_rx: 0,
            ping_left: -1,
            ping_timeout_ms: 1000,
            ping_interval_ticks: 100,
            ping_next: 0,
            ping_start: 0,
            ping_min: 0,
            ping_max: 0,
            ping_sum: 0,
            ping_sumsq: 0,
            ping_verbose: false,
            ping_vsocksent: false,
            ping_deadline: 0,
        }
    }
    fn pushc(&mut self, s: &[u8], fg: u32) {
        if (self.count as usize) < MAXL {
            let i = self.count as usize;
            scpy(&mut self.lines[i], s);
            self.fg[i] = fg;
            self.count += 1;
        } else {
            for i in 1..MAXL {
                self.lines[i - 1] = self.lines[i];
                self.fg[i - 1] = self.fg[i];
            }
            scpy(&mut self.lines[MAXL - 1], s);
            self.fg[MAXL - 1] = fg;
        }
    }
    fn push(&mut self, s: &[u8]) {
        self.pushc(s, 0xD7DEE9);
    }
    fn pusherr(&mut self, s: &[u8]) {
        self.pushc(s, 0xF7768E);
    }
    fn pushok(&mut self, s: &[u8]) {
        self.pushc(s, 0x9ECE6A);
    }
    fn env_get(&self, k: &[u8]) -> Option<usize> {
        for i in 0..self.envc as usize {
            if seqs(&self.envk[i], k) {
                return Some(i);
            }
        }
        None
    }
    fn env_set(&mut self, k: &[u8], v: &[u8]) {
        for i in 0..self.envc as usize {
            if seqs(&self.envk[i], k) {
                scpy(&mut self.envv[i], v);
                return;
            }
        }
        if (self.envc as usize) < ENVN {
            let i = self.envc as usize;
            scpy(&mut self.envk[i], k);
            scpy(&mut self.envv[i], v);
            self.envc += 1;
        }
    }
    fn env_unset(&mut self, k: &[u8]) {
        for i in 0..self.envc as usize {
            if seqs(&self.envk[i], k) {
                for j in (i + 1)..self.envc as usize {
                    self.envk[j - 1] = self.envk[j];
                    self.envv[j - 1] = self.envv[j];
                }
                self.envc -= 1;
                return;
            }
        }
    }
    fn hist_load(&mut self) {
        unsafe {
            let mut buf = [0u8; 4096];
            let r = sys_vfs_read(HIST_PATH, &mut buf[..4095]);
            if r <= 0 {
                return;
            }
            let r = r as usize;
            buf[r] = 0;
            let mut i = 0usize;
            self.hcount = 0;
            while i < r && (self.hcount as usize) < HIST {
                let mut ln = [0u8; 128];
                let mut li = 0usize;
                while i < r && buf[i] != b'\n' && buf[i] != b'\r' {
                    if li < 127 {
                        ln[li] = buf[i];
                        li += 1;
                    }
                    i += 1;
                }
                ln[li] = 0;
                while i < r && (buf[i] == b'\n' || buf[i] == b'\r') {
                    i += 1;
                }
                if li > 0 {
                    let hc = self.hcount as usize;
                    scpy(&mut self.hist[hc], &ln);
                    self.hcount += 1;
                }
            }
            self.hpos = self.hcount;
        }
    }
    fn hist_save(&mut self) {
        unsafe {
            let mut buf = [0u8; 4096];
            let mut p = 0usize;
            let start = if self.hcount > HIST as i32 {
                self.hcount - HIST as i32
            } else {
                0
            };
            let mut i = start;
            while i < self.hcount && p < 4096usize.saturating_sub(130) {
                let mut j = 0usize;
                while self.hist[i as usize][j] != 0 && p < 4094 {
                    buf[p] = self.hist[i as usize][j];
                    p += 1;
                    j += 1;
                }
                buf[p] = b'\n';
                p += 1;
                i += 1;
            }
            buf[p] = 0;
            sys_vfs_create(HIST_PATH);
            sys_vfs_write(HIST_PATH, &buf[..p]);
        }
    }
}

fn visible_lines_for(h: i32) -> i32 {
    let n = (h - 12) / 18;
    if n < 1 {
        1
    } else {
        n
    }
}

fn expand_vars(term: &Term, inp: &[u8], out: &mut [u8], cwd: &[u8]) {
    let outsz = out.len() as i32;
    let mut o = 0usize;
    let mut i = 0usize;
    while inp[i] != 0 && (o as i32) < outsz - 1 {
        if inp[i] == b'$' {
            if inp[i + 1] == b'?' {
                let mut n = [0u8; 12];
                i2s(0, &mut n);
                let mut k = 0;
                while n[k] != 0 && (o as i32) < outsz - 1 {
                    out[o] = n[k];
                    o += 1;
                    k += 1;
                }
                i += 2;
                continue;
            }
            if inp[i + 1] == b'$' {
                let mut n = [0u8; 12];
                i2s(unsafe { sys_getpid() } as i32, &mut n);
                let mut k = 0;
                while n[k] != 0 && (o as i32) < outsz - 1 {
                    out[o] = n[k];
                    o += 1;
                    k += 1;
                }
                i += 2;
                continue;
            }
            if inp[i + 1] == b'P'
                && inp[i + 2] == b'W'
                && inp[i + 3] == b'D'
                && !(inp[i + 4].is_ascii_uppercase())
                && !(inp[i + 4].is_ascii_lowercase())
                && inp[i + 4] != b'_'
            {
                let mut k = 0;
                while cwd[k] != 0 && (o as i32) < outsz - 1 {
                    out[o] = cwd[k];
                    o += 1;
                    k += 1;
                }
                i += 4;
                continue;
            }
            i += 1;
            let mut name = [0u8; 32];
            let mut ni = 0usize;
            if inp[i] == b'{' {
                i += 1;
                while inp[i] != 0 && inp[i] != b'}' && ni < 31 {
                    name[ni] = inp[i];
                    ni += 1;
                    i += 1;
                }
                if inp[i] == b'}' {
                    i += 1;
                }
            } else {
                while inp[i].is_ascii_alphanumeric() || inp[i] == b'_' {
                    if ni < 31 {
                        name[ni] = inp[i];
                        ni += 1;
                    }
                    i += 1;
                }
            }
            name[ni] = 0;
            if ni > 0 {
                if let Some(ei) = term.env_get(&name) {
                    let v = &term.envv[ei];
                    let mut k = 0;
                    while v[k] != 0 && (o as i32) < outsz - 1 {
                        out[o] = v[k];
                        o += 1;
                        k += 1;
                    }
                }
            } else if (o as i32) < outsz - 1 {
                out[o] = b'$';
                o += 1;
            }
        } else {
            out[o] = inp[i];
            o += 1;
            i += 1;
        }
    }
    out[o] = 0;
}

fn is_dir_stat(path: &[u8]) -> bool {
    unsafe {
        let mut sz = 0u32;
        let mut ty = 0u8;
        sys_vfs_stat(path, &mut sz, &mut ty) == 0 && ty == 2
    }
}

fn resolve_path(out: &mut [u8], cwd: &[u8], arg: &[u8]) {
    let outsz = out.len() as i32;
    if arg.is_empty() || arg[0] == 0 {
        scpy(out, cwd);
        return;
    }
    let mut tmp = [0u8; 192];
    if arg[0] == b'/' {
        scpy(&mut tmp, arg);
    } else {
        scpy(&mut tmp, cwd);
        if slen(&tmp) > 1 {
            scat(&mut tmp, b"/\0");
        }
        scat(&mut tmp, arg);
    }
    let mut stack = [[0u8; 32]; 16];
    let mut sp = 0usize;
    let mut i = 0usize;
    while tmp[i] == b'/' {
        i += 1;
    }
    while tmp[i] != 0 {
        let mut comp = [0u8; 32];
        let mut c = 0usize;
        while tmp[i] != 0 && tmp[i] != b'/' {
            if c < 31 {
                comp[c] = tmp[i];
                c += 1;
            }
            i += 1;
        }
        comp[c] = 0;
        while tmp[i] == b'/' {
            i += 1;
        }
        if c == 0 || seqs(&comp, b".\0") {
            continue;
        }
        if seqs(&comp, b"..\0") {
            if sp > 0 {
                sp -= 1;
            }
            continue;
        }
        if sp < 16 {
            scpy(&mut stack[sp], &comp);
            sp += 1;
        }
    }
    let mut p = 0usize;
    out[0] = 0;
    if sp == 0 {
        if outsz > 1 {
            out[0] = b'/';
            out[1] = 0;
        }
        return;
    }
    for k in 0..sp {
        if (p as i32) < outsz - 1 {
            out[p] = b'/';
            p += 1;
        }
        let mut j = 0;
        while stack[k][j] != 0 && (p as i32) < outsz - 1 {
            out[p] = stack[k][j];
            p += 1;
            j += 1;
        }
    }
    out[p] = 0;
}

fn trim_spaces(s: &[u8]) -> usize {
    let mut i = 0;
    while s[i] == b' ' {
        i += 1;
    }
    i
}

fn ping_usage(term: &mut Term) {
    term.pusherr(b"Uso: ping [-c N] [-W timeout_s] [-i intervalo_s] [-w deadline_s] [-v] <host/IP>\0");
    term.push(b"  Ex.: ping 192.168.1.1 | ping -c 4 -v example.com\0");
    term.push(b"  Ctrl-C ou Esc interrompe e mostra as estatisticas.\0");
}
fn ping_parse_num(tok: &[u8]) -> i64 {
    let mut v: i64 = 0;
    let mut any = false;
    for &c in tok {
        if !c.is_ascii_digit() {
            return -1;
        }
        v = v * 10 + (c - b'0') as i64;
        any = true;
        if v > 1_000_000 {
            return -1;
        }
    }
    if any {
        v
    } else {
        -1
    }
}
/// Analisa "ping ..." e arma a maquina de estados (execucao no loop).
fn cmd_ping(term: &mut Term, cmd: &[u8]) {
    unsafe {
        // cmd = "ping" + args; tokens separados por espaco
        let mut idx = 4usize;
        let mut count: i64 = -1;
        let mut timeout_ms: i64 = 1000;
        let mut interval_ms: i64 = 1000;
        let mut deadline_ms: i64 = 0;
        let mut verbose = false;
        let mut host: [u8; 64] = [0; 64];
        let mut host_len = 0usize;
        let usage = |term: &mut Term| ping_usage(term);
        loop {
            while idx < cmd.len() && cmd[idx] == b' ' {
                idx += 1;
            }
            if idx >= cmd.len() || cmd[idx] == 0 {
                break;
            }
            let s = idx;
            while idx < cmd.len() && cmd[idx] != b' ' && cmd[idx] != 0 {
                idx += 1;
            }
            let tok = &cmd[s..idx];
            if tok == b"-v" {
                verbose = true;
            } else if tok == b"-h" || tok == b"--help" {
                usage(term);
                return;
            } else if tok == b"-V" {
                term.push(b"ping from TrixieOS 1.0 (compativel com iputils)\0");
                return;
            } else if tok == b"-c" || tok == b"-W" || tok == b"-w" || tok == b"-i" {
                while idx < cmd.len() && cmd[idx] == b' ' {
                    idx += 1;
                }
                let vs = idx;
                while idx < cmd.len() && cmd[idx] != b' ' && cmd[idx] != 0 {
                    idx += 1;
                }
                // Linux: -c contagem; -W timeout s; -i intervalo s; -w deadline s
                let v = if tok == b"-c" {
                    ping_parse_num(&cmd[vs..idx])
                } else {
                    ping_parse_sec(&cmd[vs..idx])
                };
                if v < 0 {
                    term.pusherr(b"ping: numero invalido apos a opcao\0");
                    usage(term);
                    return;
                }
                if tok == b"-c" {
                    count = v;
                } else if tok == b"-W" {
                    timeout_ms = v;
                } else if tok == b"-w" {
                    deadline_ms = v;
                } else {
                    interval_ms = v;
                }
            } else if tok.len() > 0 && tok[0] == b'-' {
                term.pusherr(b"ping: opcao desconhecida\0");
                usage(term);
                return;
            } else if host_len == 0 {
                let n = tok.len().min(63);
                host[..n].copy_from_slice(&tok[..n]);
                host[n] = 0;
                host_len = n;
            } else {
                term.pusherr(b"ping: destino duplicado\0");
                usage(term);
                return;
            }
        }
        if host_len == 0 {
            usage(term);
            return;
        }
        if count == 0 || count < -1 {
            term.pusherr(b"ping: -c invalido\0");
            return;
        }
        if timeout_ms < 100 {
            timeout_ms = 100;
        }
        if timeout_ms > 60000 {
            timeout_ms = 60000;
        }
        if interval_ms > 60000 {
            interval_ms = 60000;
        }
        if deadline_ms > 3600000 {
            deadline_ms = 3600000;
        }
        let ni = sys_net_info();
        if ni.drv == 0 {
            term.pusherr(b"ping: nenhuma interface de rede (driver nao carregado)\0");
            return;
        }
        if ni.ip == 0 {
            term.pusherr(b"ping: sem endereco IP - ajuste em Configuracoes > Rede (DHCP/manual)\0");
            return;
        }
        let ip = ping_dns_resolve(&host[..host_len]);
        if ip == 0 {
            let mut m = [0u8; 160];
            scat(&mut m, b"ping: nao foi possivel resolver \0");
            scat(&mut m, &host);
            term.pusherr(&m);
            let mut d = [0u8; 160];
            scat(&mut d, b"DNS: ultima resposta rcode=\0");
            scat(&mut d, &ping_dec(DNS_LAST_RCODE as u32));
            scat(&mut d, b" respostas=\0");
            scat(&mut d, &ping_dec(DNS_LAST_AN as u32));
            scat(&mut d, if DNS_LAST_TC { b" (truncada: TCP nao suportado)\0" } else { b"\0" });
            term.pusherr(&d);
            return;
        }
        let mut ips = [0u8; 24];
        ping_ip_str(ip, &mut ips);
        let mut ln = [0u8; 160];
        if verbose {
            // formato iputils -v: info do gai antes do PING
            scat(&mut ln, b"ping: ai->ai_family: AF_INET, ai->ai_canonname: '\0");
            scat(&mut ln, &host);
            scat(&mut ln, b"'\0");
            term.push(&ln);
            ln = [0u8; 160];
        }
        scat(&mut ln, b"PING \0");
        scat(&mut ln, &host);
        scat(&mut ln, b" (\0");
        scat(&mut ln, &ips);
        scat(&mut ln, b") 56(84) bytes of data.\0");
        term.pushc(&ln, 0x7DCFFF);
        term.ping_host = host;
        term.ping_ip = ip;
        term.ping_seq = 0;
        term.ping_tx = 0;
        term.ping_rx = 0;
        term.ping_left = count as i32;
        term.ping_timeout_ms = timeout_ms;
        term.ping_interval_ticks = interval_ms / 10;
        term.ping_min = 0;
        term.ping_max = 0;
        term.ping_sum = 0;
        term.ping_sumsq = 0;
        term.ping_verbose = verbose;
        term.ping_vsocksent = false;
        term.ping_start = sys_ticks();
        term.ping_deadline = if deadline_ms > 0 {
            term.ping_start + deadline_ms / 10
        } else {
            0
        };
        term.ping_next = term.ping_start;
        term.ping_on = true;
    }
}
/// Estatisticas finais estilo iputils e libera o prompt.
fn ping_finalize(term: &mut Term) {
    unsafe {
        if !term.ping_on {
            return;
        }
        term.ping_on = false;
        term.push(b"\0");
        let mut ln = [0u8; 160];
        let mut nb = [0u8; 24];
        scat(&mut ln, b"--- \0");
        scat(&mut ln, &term.ping_host);
        scat(&mut ln, b" ping statistics ---\0");
        term.pushc(&ln, 0x7DCFFF);
        ln = [0u8; 160];
        i2s(term.ping_tx, &mut nb);
        scat(&mut ln, &nb);
        scat(&mut ln, b" packets transmitted, \0");
        i2s(term.ping_rx, &mut nb);
        scat(&mut ln, &nb);
        let loss = if term.ping_tx > 0 {
            (term.ping_tx - term.ping_rx) * 100 / term.ping_tx
        } else {
            0
        };
        scat(&mut ln, b" received, \0");
        i2s(loss, &mut nb);
        scat(&mut ln, &nb);
        scat(&mut ln, b"% packet loss, time \0");
        let el = ((sys_ticks() - term.ping_start) * 10) as i32;
        i2s(el, &mut nb);
        scat(&mut ln, &nb);
        scat(&mut ln, b"ms\0");
        term.push(&ln);
        if term.ping_rx > 0 {
            // iputils: rtt min/avg/max/mdev (desvio padrao populacional)
            let n = term.ping_rx as i64;
            let num = n * term.ping_sumsq - term.ping_sum * term.ping_sum;
            let mdev_tenths = if num > 0 && n > 0 {
                ping_isqrt(num * 100) / n
            } else {
                0
            };
            ln = [0u8; 160];
            scat(&mut ln, b"rtt min/avg/max/mdev = \0");
            ping_scat_ms1(&mut ln, term.ping_min * 10);
            scat(&mut ln, b"/\0");
            ping_scat_ms1(&mut ln, term.ping_sum * 10 / n);
            scat(&mut ln, b"/\0");
            ping_scat_ms1(&mut ln, term.ping_max * 10);
            scat(&mut ln, b"/\0");
            ping_scat_ms1(&mut ln, mdev_tenths);
            scat(&mut ln, b" ms\0");
            term.push(&ln);
        }
    }
}
/// Um passo do ping (chamado pelo loop quando ping_on e vencido).
fn ping_step(term: &mut Term) {
    unsafe {
        if !term.ping_on {
            return;
        }
        let now = sys_ticks();
        if term.ping_deadline != 0 && now >= term.ping_deadline {
            ping_finalize(term);
            return;
        }
        if now < term.ping_next {
            return;
        }
        term.ping_next = now + term.ping_interval_ticks;
        let rtt = sys_ping(term.ping_ip, term.ping_timeout_ms);
        term.ping_seq += 1;
        term.ping_tx += 1;
        let mut ips = [0u8; 24];
        ping_ip_str(term.ping_ip, &mut ips);
        let mut nb = [0u8; 24];
        if rtt >= 0 {
            term.ping_rx += 1;
            if term.ping_rx == 1 || rtt < term.ping_min {
                term.ping_min = rtt;
            }
            if rtt > term.ping_max {
                term.ping_max = rtt;
            }
            term.ping_sum += rtt;
            term.ping_sumsq += rtt * rtt;
            let ttl = sys_net_info().rsv;
            let mut ln = [0u8; 160];
            scat(&mut ln, b"64 bytes from \0");
            if !seqs(&term.ping_host, &ips) {
                scat(&mut ln, &term.ping_host);
                scat(&mut ln, b" (\0");
                scat(&mut ln, &ips);
                scat(&mut ln, b")\0");
            } else {
                scat(&mut ln, &ips);
            }
            scat(&mut ln, b": icmp_seq=\0");
            i2s(term.ping_seq, &mut nb);
            scat(&mut ln, &nb);
            if ttl != 0 {
                scat(&mut ln, b" ttl=\0");
                i2s(ttl as i32, &mut nb);
                scat(&mut ln, &nb);
            }
            scat(&mut ln, b" time=\0");
            ping_scat_ms1(&mut ln, rtt * 10);
            scat(&mut ln, b" ms\0");
            term.pushok(&ln);
            if term.ping_verbose && !term.ping_vsocksent {
                // formato iputils -v: detalhe do socket apos o 1o reply
                term.ping_vsocksent = true;
                let mut sl2 = [0u8; 160];
                scat(&mut sl2, b"ping: socktype: SOCK_DGRAM, timeout=\0");
                i2s(term.ping_timeout_ms as i32, &mut nb);
                scat(&mut sl2, &nb);
                scat(&mut sl2, b"ms, ai_family: AF_INET\0");
                term.push(&sl2);
                term.push(b"\0");
            }
        } else {
            let mut ln = [0u8; 160];
            scat(&mut ln, b"Request timeout for icmp_seq \0");
            i2s(term.ping_seq, &mut nb);
            scat(&mut ln, &nb);
            term.push(&ln);
        }
        if term.ping_left > 0 {
            term.ping_left -= 1;
            if term.ping_left == 0 {
                ping_finalize(term);
            }
        }
    }
}

fn exec_cmd(term: &mut Term, raw: &[u8], cwd: &mut [u8; 128]) {
    unsafe {
        let mut expanded = [0u8; 256];
        expand_vars(term, raw, &mut expanded, cwd);
        let mut cmd_s = trim_spaces(&expanded);
        let mut len = slen(&expanded[cmd_s..]);
        while len > 0 {
            let c = expanded[cmd_s + len as usize - 1];
            if c == b' ' || c == b'\n' || c == b'\r' {
                len -= 1;
            } else {
                break;
            }
        }
        expanded[cmd_s + len as usize] = 0;
        if expanded[cmd_s] == 0 {
            return;
        }
        let cmd = &expanded[cmd_s..];
        if seqs(cmd, b"help\0") {
            term.pushc(b"Comandos:\0", 0x7DCFFF);
            term.push(b"  help clear exit pwd cd ls cat echo mkdir touch stat rm cp mv install\0");
            term.push(b"  rmdir head tail wc grep env export unset history\0");
            term.push(b"  uname whoami uptime ticks ps kill reboot poweroff/shutdown brilho df free\0");
            term.push(b"  ping [-c N] [-W s] [-i s] [-w s] [-v] <host/IP> (Ctrl-C para)\0");
            term.push(b"  gputest/gputeste (abre a suite IronGFX em janela)\0");
        } else if seqs(cmd, b"clear\0") {
            term.count = 0;
            term.view = 0;
            term.follow = true;
        } else if seqs(cmd, b"exit\0") {
            term.hist_save();
            sys_exit();
        } else if seqs(cmd, b"pwd\0") {
            term.push(cwd);
        } else if seqs(cmd, b"history\0") {
            for i in 0..term.hcount {
                let mut ln = [0u8; 160];
                let mut n = [0u8; 12];
                i2s(i + 1, &mut n);
                scat(&mut ln, b"  \0");
                scat(&mut ln, &n);
                scat(&mut ln, b"  \0");
                scat(&mut ln, &term.hist[i as usize]);
                term.push(&ln);
            }
        } else if sstarts(cmd, b"cd \0") {
            let mut ai = 3 + trim_spaces(&expanded[cmd_s + 3..]);
            let arg = &expanded[cmd_s + ai..];
            if seqs(arg, b"-\0") {
                if term.prev_cwd[0] == 0 {
                    term.pusherr(b"cd: OLDPWD nao definido\0");
                } else {
                    let mut tmp = [0u8; 128];
                    scpy(&mut tmp, cwd);
                    scpy(cwd, &term.prev_cwd.clone());
                    scpy(&mut term.prev_cwd, &tmp);
                    term.env_set(b"OLDPWD\0", &term.prev_cwd.clone());
                    let c = cwd.clone();
                    term.env_set(b"PWD\0", &c);
                    term.push(cwd);
                }
            } else {
                let mut np = [0u8; 128];
                resolve_path(&mut np, cwd, arg);
                if is_dir_stat(&np) {
                    scpy(&mut term.prev_cwd, cwd);
                    let pc = term.prev_cwd.clone();
                    term.env_set(b"OLDPWD\0", &pc);
                    scpy(cwd, &np);
                    let c = cwd.clone();
                    term.env_set(b"PWD\0", &c);
                } else {
                    let mut m = [0u8; 160];
                    scat(&mut m, b"cd: diretorio nao encontrado: \0");
                    scat(&mut m, arg);
                    term.pusherr(&m);
                }
            }
            let _ = ai;
            ai = 0;
            let _ = ai;
        } else if seqs(cmd, b"cd\0") {
            scpy(&mut term.prev_cwd, cwd);
            let pc = term.prev_cwd.clone();
            term.env_set(b"OLDPWD\0", &pc);
            scpy(cwd, b"/\0");
            term.env_set(b"PWD\0", cwd);
        } else if seqs(cmd, b"ls\0") || sstarts(cmd, b"ls \0") {
            let ai = 2 + trim_spaces(&expanded[cmd_s + 2..]);
            let arg = &expanded[cmd_s + ai..];
            let mut path = [0u8; 128];
            if arg[0] != 0 {
                resolve_path(&mut path, cwd, arg);
            } else {
                scpy(&mut path, cwd);
            }
            let mut nodes = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 64];
            let n = sys_vfs_list(&path, &mut nodes, 64);
            if n < 0 {
                term.pusherr(b"ls: erro ao listar\0");
            } else if n == 0 {
                term.push(b"(vazio)\0");
            } else {
                for i in 0..n as usize {
                    let mut line = [0u8; 96];
                    scat(&mut line, if nodes[i].ty == 2 { b"[D] \0" } else { b"[F] \0" });
                    scat(&mut line, &nodes[i].name);
                    if nodes[i].ty != 2 {
                        let mut sz = [0u8; 16];
                        scat(&mut line, b"  \0");
                        u2s(nodes[i].size, &mut sz);
                        scat(&mut line, &sz);
                        scat(&mut line, b"B\0");
                    }
                    term.pushc(&line, if nodes[i].ty == 2 { 0x7AA2F7 } else { 0xC0CAF5 });
                }
            }
        } else if seqs(cmd, b"install\0") || sstarts(cmd, b"install \0") {
            let ai = 8 + trim_spaces(&expanded[cmd_s + 8..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: install <pacote>\0");
                return;
            }
            let mut path = [0u8; 160];
            resolve_path(&mut path, cwd, arg);
            let r = sys_app_install(&path);
            if r == 0 {
                term.pushok(b"ok: pacote instalado (confira a dock)\0");
            } else if r == -2 {
                term.pusherr(b"install: manifest.txpk nao encontrado no pacote\0");
            } else if r == -3 {
                term.pusherr(b"install: dependencia ausente (veja o log de boot)\0");
            } else {
                term.pusherr(b"install: falha ao instalar pacote\0");
            }
        } else if seqs(cmd, b"cat\0") || sstarts(cmd, b"cat \0") {
            let ai = 4 + trim_spaces(&expanded[cmd_s + 4..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: cat <arquivo>\0");
                return;
            }
            let mut p = [0u8; 128];
            resolve_path(&mut p, cwd, arg);
            let mut buf = [0u8; 1024];
            let r = sys_vfs_read(&p, &mut buf[..1023]);
            if r < 0 {
                term.pusherr(b"cat: erro de leitura\0");
            } else {
                let r = r as usize;
                buf[r] = 0;
                let mut line = [0u8; COLS];
                let mut li = 0usize;
                let mut i = 0usize;
                while i <= r {
                    if buf[i] == b'\n' || buf[i] == b'\r' || buf[i] == 0 {
                        line[li] = 0;
                        term.push(&line);
                        li = 0;
                        if buf[i] == b'\r' && buf[i + 1] == b'\n' {
                            i += 1;
                        }
                        if buf[i] == 0 {
                            break;
                        }
                    } else if li < COLS - 2 {
                        line[li] = buf[i];
                        li += 1;
                    }
                    i += 1;
                }
            }
        } else if seqs(cmd, b"echo\0") || sstarts(cmd, b"echo \0") {
            let mut arg_off = cmd_s + 5;
            if expanded[arg_off] == 0 {
                term.pusherr(b"uso: echo <texto> [> arquivo]\0");
                return;
            }
            let mut redir: Option<usize> = None;
            let mut i = arg_off;
            while expanded[i] != 0 {
                if expanded[i] == b'>' && (i == arg_off || expanded[i - 1] != b'>') {
                    redir = Some(i);
                    break;
                }
                i += 1;
            }
            if let Some(rp) = redir {
                expanded[rp] = 0;
                let mut fp = rp + 1;
                while expanded[fp] == b' ' {
                    fp += 1;
                }
                let mut p = [0u8; 128];
                let fpath = &expanded[fp..];
                resolve_path(&mut p, cwd, fpath);
                let mut al = slen(&expanded[arg_off..]) as usize;
                while al > 0 && expanded[arg_off + al - 1] == b' ' {
                    al -= 1;
                    expanded[arg_off + al] = 0;
                }
                let mut buf = [0u8; 1024];
                let mut bl = 0usize;
                let mut j = 0usize;
                while expanded[arg_off + j] != 0 && bl < 1022 {
                    if expanded[arg_off + j] == b'\\' && expanded[arg_off + j + 1] == b'n' {
                        buf[bl] = b'\n';
                        bl += 1;
                        j += 2;
                    } else {
                        buf[bl] = expanded[arg_off + j];
                        bl += 1;
                        j += 1;
                    }
                }
                buf[bl] = b'\n';
                bl += 1;
                buf[bl] = 0;
                if sys_vfs_write(&p, &buf[..bl]) >= 0 {
                    term.pushok(b"ok\0");
                } else {
                    term.pusherr(b"echo: erro ao escrever\0");
                }
            } else {
                let a = &expanded[arg_off..];
                let mut tmp = [0u8; 128];
                scpy(&mut tmp, a);
                term.push(&tmp);
            }
            let _ = &mut arg_off;
        } else if seqs(cmd, b"mkdir\0") || sstarts(cmd, b"mkdir \0") {
            let ai = 6 + trim_spaces(&expanded[cmd_s + 6..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: mkdir <diretorio>\0");
                return;
            }
            let mut p = [0u8; 128];
            resolve_path(&mut p, cwd, arg);
            if sys_vfs_mkdir(&p) == 0 {
                term.pushok(b"ok\0");
            } else {
                let mut m = [0u8; 160];
                scat(&mut m, b"mkdir: falha: \0");
                scat(&mut m, &p);
                term.pusherr(&m);
            }
        } else if seqs(cmd, b"touch\0") || sstarts(cmd, b"touch \0") {
            let ai = 6 + trim_spaces(&expanded[cmd_s + 6..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: touch <arquivo>\0");
                return;
            }
            let mut p = [0u8; 128];
            resolve_path(&mut p, cwd, arg);
            if sys_vfs_create(&p) == 0 {
                term.pushok(b"ok\0");
            } else {
                let mut m = [0u8; 160];
                scat(&mut m, b"touch: falha: \0");
                scat(&mut m, &p);
                term.pusherr(&m);
            }
        } else if seqs(cmd, b"rm\0") || sstarts(cmd, b"rm \0") {
            let ai = 3 + trim_spaces(&expanded[cmd_s + 3..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: rm <arquivo>\0");
                return;
            }
            let mut p = [0u8; 128];
            resolve_path(&mut p, cwd, arg);
            if sys_vfs_unlink(&p) == 0 {
                term.pushok(b"ok\0");
            } else {
                let mut m = [0u8; 160];
                scat(&mut m, b"rm: falha: \0");
                scat(&mut m, &p);
                term.pusherr(&m);
            }
        } else if seqs(cmd, b"cp\0") || seqs(cmd, b"mv\0") || sstarts(cmd, b"cp \0") || sstarts(cmd, b"mv \0") {
            let is_mv = seqs(cmd, b"mv\0") || sstarts(cmd, b"mv \0");
            if seqs(cmd, b"cp\0") || seqs(cmd, b"mv\0") {
                term.pusherr(if is_mv { b"uso: mv <src> <dst>\0" } else { b"uso: cp <src> <dst>\0" });
                return;
            }
            let mut ai = cmd_s + 3 + trim_spaces(&expanded[cmd_s + 3..]);
            let mut src = [0u8; 128];
            let mut dst = [0u8; 128];
            let mut si = 0usize;
            while expanded[ai] != 0 && expanded[ai] != b' ' && si < 127 {
                src[si] = expanded[ai];
                si += 1;
                ai += 1;
            }
            src[si] = 0;
            while expanded[ai] == b' ' {
                ai += 1;
            }
            let mut di = 0usize;
            while expanded[ai] != 0 && expanded[ai] != b' ' && di < 127 {
                dst[di] = expanded[ai];
                di += 1;
                ai += 1;
            }
            dst[di] = 0;
            if src[0] == 0 || dst[0] == 0 {
                term.pusherr(if is_mv { b"mv: uso: mv <src> <dst>\0" } else { b"cp: uso: cp <src> <dst>\0" });
            } else {
                let mut sp = [0u8; 128];
                let mut dp = [0u8; 128];
                resolve_path(&mut sp, cwd, &src);
                resolve_path(&mut dp, cwd, &dst);
                if is_dir_stat(&dp) {
                    let mut bn = [0u8; 64];
                    let sl = slen(&sp) as usize;
                    let mut b = sl;
                    while b > 0 && sp[b - 1] != b'/' {
                        b -= 1;
                    }
                    scpy(&mut bn, &sp[b..]);
                    let dl = slen(&dp) as usize;
                    if dl > 1 && dp[dl - 1] == b'/' {
                        dp[dl - 1] = 0;
                    }
                    scat(&mut dp, b"/\0");
                    scat(&mut dp, &bn);
                }
                if is_mv {
                    if sys_vfs_rename(&sp, &dp) == 0 {
                        term.pushok(b"ok\0");
                    } else {
                        term.pusherr(b"mv: falha\0");
                    }
                } else {
                    let mut buf = [0u8; 4096];
                    let r = sys_vfs_read(&sp, &mut buf);
                    if r < 0 {
                        term.pusherr(b"cp: erro leitura\0");
                    } else if sys_vfs_write(&dp, &buf[..r as usize]) < 0 {
                        term.pusherr(b"cp: erro escrita\0");
                    } else {
                        term.pushok(b"ok\0");
                    }
                }
            }
        } else if seqs(cmd, b"stat\0") || sstarts(cmd, b"stat \0") {
            if seqs(cmd, b"stat\0") {
                term.pusherr(b"uso: stat <arquivo>\0");
                return;
            }
            let ai = 5 + trim_spaces(&expanded[cmd_s + 5..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: stat <arquivo>\0");
                return;
            }
            let mut p = [0u8; 128];
            resolve_path(&mut p, cwd, arg);
            tech_stat(term, &p);
        } else if seqs(cmd, b"rmdir\0") || sstarts(cmd, b"rmdir \0") {
            if seqs(cmd, b"rmdir\0") {
                term.pusherr(b"uso: rmdir <diretorio>\0");
                return;
            }
            let ai = 6 + trim_spaces(&expanded[cmd_s + 6..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: rmdir <diretorio>\0");
                return;
            }
            let mut p = [0u8; 128];
            resolve_path(&mut p, cwd, arg);
            if sys_vfs_unlink(&p) == 0 {
                term.pushok(b"ok\0");
            } else {
                term.pusherr(b"rmdir: falha (vazio/existe?)\0");
            }
        } else if seqs(cmd, b"head\0") || seqs(cmd, b"tail\0") || sstarts(cmd, b"head \0") || sstarts(cmd, b"tail \0") {
            let is_tail = seqs(cmd, b"tail\0") || sstarts(cmd, b"tail \0");
            if seqs(cmd, b"head\0") || seqs(cmd, b"tail\0") {
                term.pusherr(if is_tail { b"uso: tail [-n N] <arquivo>\0" } else { b"uso: head [-n N] <arquivo>\0" });
                return;
            }
            let mut ai = cmd_s + 5;
            while expanded[ai] == b' ' {
                ai += 1;
            }
            let mut nlines = 10i32;
            if expanded[ai] == b'-' && expanded[ai + 1] == b'n' {
                ai += 2;
                while expanded[ai] == b' ' {
                    ai += 1;
                }
                nlines = 0;
                while expanded[ai].is_ascii_digit() {
                    nlines = nlines * 10 + (expanded[ai] - b'0') as i32;
                    ai += 1;
                }
                while expanded[ai] == b' ' {
                    ai += 1;
                }
            }
            let mut p = [0u8; 128];
            let arg = &expanded[ai..];
            resolve_path(&mut p, cwd, arg);
            let mut buf = [0u8; 2048];
            let r = sys_vfs_read(&p, &mut buf[..2047]);
            if r < 0 {
                term.pusherr(if is_tail { b"tail: erro leitura\0" } else { b"head: erro leitura\0" });
            } else {
                let r = r as usize;
                buf[r] = 0;
                if !is_tail {
                    let mut lc = 0i32;
                    let mut line = [0u8; COLS];
                    let mut li = 0usize;
                    let mut i = 0usize;
                    while i <= r && lc < nlines {
                        if buf[i] == b'\n' || buf[i] == 0 {
                            line[li] = 0;
                            term.push(&line);
                            li = 0;
                            lc += 1;
                            if buf[i] == 0 {
                                break;
                            }
                        } else if li < COLS - 2 {
                            line[li] = buf[i];
                            li += 1;
                        }
                        i += 1;
                    }
                } else {
                    let mut total = 0i32;
                    for i in 0..r {
                        if buf[i] == b'\n' {
                            total += 1;
                        }
                    }
                    if r > 0 && buf[r - 1] != b'\n' {
                        total += 1;
                    }
                    let mut skip = total - nlines;
                    if skip < 0 {
                        skip = 0;
                    }
                    let mut lc = 0i32;
                    let mut line = [0u8; COLS];
                    let mut li = 0usize;
                    let mut i = 0usize;
                    while i <= r {
                        if buf[i] == b'\n' || buf[i] == 0 {
                            line[li] = 0;
                            if lc >= skip {
                                term.push(&line);
                            }
                            li = 0;
                            lc += 1;
                            if buf[i] == 0 {
                                break;
                            }
                        } else if li < COLS - 2 {
                            line[li] = buf[i];
                            li += 1;
                        }
                        i += 1;
                    }
                }
            }
        } else if seqs(cmd, b"wc\0") || sstarts(cmd, b"wc \0") {
            if seqs(cmd, b"wc\0") {
                term.pusherr(b"uso: wc <arquivo>\0");
                return;
            }
            let ai = 3 + trim_spaces(&expanded[cmd_s + 3..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: wc <arquivo>\0");
                return;
            }
            let mut p = [0u8; 128];
            resolve_path(&mut p, cwd, arg);
            let mut buf = [0u8; 4096];
            let r = sys_vfs_read(&p, &mut buf[..4095]);
            if r < 0 {
                term.pusherr(b"wc: erro leitura\0");
            } else {
                let r = r as usize;
                buf[r] = 0;
                let (mut lines, mut words, mut inw) = (0i32, 0i32, false);
                for i in 0..r {
                    if buf[i] == b'\n' {
                        lines += 1;
                    }
                    if buf[i] == b' ' || buf[i] == b'\n' || buf[i] == b'\t' || buf[i] == b'\r' {
                        inw = false;
                    } else if !inw {
                        inw = true;
                        words += 1;
                    }
                }
                let mut m = [0u8; 96];
                let mut n = [0u8; 16];
                i2s(lines, &mut n);
                scat(&mut m, &n);
                scat(&mut m, b" \0");
                i2s(words, &mut n);
                scat(&mut m, &n);
                scat(&mut m, b" \0");
                i2s(r as i32, &mut n);
                scat(&mut m, &n);
                scat(&mut m, b" \0");
                scat(&mut m, arg);
                term.push(&m);
            }
        } else if seqs(cmd, b"grep\0") || sstarts(cmd, b"grep \0") {
            if seqs(cmd, b"grep\0") {
                term.pusherr(b"uso: grep <padrao> <arquivo>\0");
                return;
            }
            let mut ai = cmd_s + 5;
            while expanded[ai] == b' ' {
                ai += 1;
            }
            let mut pat = [0u8; 64];
            let mut pi = 0usize;
            while expanded[ai] != 0 && expanded[ai] != b' ' && pi < 63 {
                pat[pi] = expanded[ai];
                pi += 1;
                ai += 1;
            }
            pat[pi] = 0;
            while expanded[ai] == b' ' {
                ai += 1;
            }
            if pat[0] == 0 || expanded[ai] == 0 {
                term.pusherr(b"grep: uso: grep <pat> <arquivo>\0");
            } else {
                let mut p = [0u8; 128];
                let arg = &expanded[ai..];
                resolve_path(&mut p, cwd, arg);
                let mut buf = [0u8; 4096];
                let r = sys_vfs_read(&p, &mut buf[..4095]);
                if r < 0 {
                    term.pusherr(b"grep: erro leitura\0");
                } else {
                    let r = r as usize;
                    buf[r] = 0;
                    let mut line = [0u8; COLS];
                    let mut li = 0usize;
                    let mut i = 0usize;
                    while i <= r {
                        if buf[i] == b'\n' || buf[i] == 0 {
                            line[li] = 0;
                            let mut found = false;
                            let mut j = 0usize;
                            while line[j] != 0 && !found {
                                let mut k = 0usize;
                                while pat[k] != 0 && line[j + k] == pat[k] {
                                    k += 1;
                                }
                                if pat[k] == 0 {
                                    found = true;
                                }
                                j += 1;
                            }
                            if found {
                                term.pushc(&line, 0xE0AF68);
                            }
                            li = 0;
                            if buf[i] == 0 {
                                break;
                            }
                        } else if li < COLS - 2 {
                            line[li] = buf[i];
                            li += 1;
                        }
                        i += 1;
                    }
                }
            }
        } else if seqs(cmd, b"env\0") {
            for i in 0..term.envc as usize {
                let mut ln = [0u8; 160];
                scat(&mut ln, &term.envk[i]);
                scat(&mut ln, b"=\0");
                scat(&mut ln, &term.envv[i]);
                term.push(&ln);
            }
            if term.envc == 0 {
                term.push(b"(vazio)\0");
            }
        } else if seqs(cmd, b"export\0") || sstarts(cmd, b"export \0") {
            if seqs(cmd, b"export\0") {
                term.pusherr(b"uso: export <VAR=valor>\0");
                return;
            }
            let mut ai = cmd_s + 7;
            while expanded[ai] == b' ' {
                ai += 1;
            }
            let mut eq: Option<usize> = None;
            let mut i = ai;
            while expanded[i] != 0 {
                if expanded[i] == b'=' {
                    eq = Some(i);
                    break;
                }
                i += 1;
            }
            if let Some(e) = eq {
                expanded[e] = 0;
                let k = &expanded[ai..];
                let v = &expanded[e + 1..];
                let mut kb = [0u8; 32];
                let mut vb = [0u8; 96];
                scpy(&mut kb, k);
                scpy(&mut vb, v);
                term.env_set(&kb, &vb);
            } else {
                let mut kb = [0u8; 32];
                let k = &expanded[ai..];
                scpy(&mut kb, k);
                let v = term.env_get(&kb).map(|ix| {
                    let mut t = [0u8; 96];
                    scpy(&mut t, &term.envv[ix].clone());
                    t
                });
                term.env_set(&kb, v.as_ref().unwrap_or(&[0u8; 96]));
            }
            term.pushok(b"ok\0");
        } else if seqs(cmd, b"unset\0") || sstarts(cmd, b"unset \0") {
            if seqs(cmd, b"unset\0") {
                term.pusherr(b"uso: unset <VAR>\0");
                return;
            }
            let ai = 6 + trim_spaces(&expanded[cmd_s + 6..]);
            let arg = &expanded[cmd_s + ai..];
            if arg[0] == 0 {
                term.pusherr(b"uso: unset <VAR>\0");
                return;
            }
            let mut kb = [0u8; 32];
            scpy(&mut kb, arg);
            term.env_unset(&kb);
            term.pushok(b"ok\0");
        } else if seqs(cmd, b"uname\0") {
            term.push(b"TrixieOS x86_64\0");
        } else if seqs(cmd, b"whoami\0") {
            term.push(b"root\0");
        } else if seqs(cmd, b"ticks\0") {
            let mut m = [0u8; 64];
            let mut n = [0u8; 24];
            scat(&mut m, b"ticks: \0");
            u2s(sys_ticks() as u32, &mut n);
            scat(&mut m, &n);
            term.push(&m);
        } else if seqs(cmd, b"uptime\0") {
            // sys_ticks(): 1 tick = 10 ms (100 ticks/s; ver /100 em segundos).
            let secs = (sys_ticks().max(0) / 100) as u32;
            let days = secs / 86400;
            let hours = (secs % 86400) / 3600;
            let mins = (secs % 3600) / 60;
            let mut m = [0u8; 80];
            let mut n = [0u8; 24];
            scat(&mut m, b"uptime: \0");
            u2s(days, &mut n);
            scat(&mut m, &n);
            scat(&mut m, b"d \0");
            u2s(hours, &mut n);
            scat(&mut m, &n);
            scat(&mut m, b"h \0");
            u2s(mins, &mut n);
            scat(&mut m, &n);
            scat(&mut m, b"m\0");
            term.push(&m);
        } else if seqs(cmd, b"ps\0") {
            let mut ti = [ZERO_TASK; 32];
            let n = sys_ps(&mut ti, 32) as i32;
            term.pushc(b"ID  STATE  NAME\0", 0x7DCFFF);
            for i in 0..n as usize {
                let mut ln = [0u8; 80];
                let mut idb = [0u8; 12];
                i2s(ti[i].id, &mut idb);
                scat(&mut ln, &idb);
                scat(&mut ln, b"  \0");
                let st: &[u8] = if ti[i].flags & SCHED_FLAG_KERNEL != 0 {
                    if ti[i].flags & SCHED_FLAG_IDLE != 0 {
                        b"I     \0"
                    } else if ti[i].state == 3 {
                        b"S     \0"
                    } else {
                        b"R     \0"
                    }
                } else if ti[i].state == 0 {
                    b"READY \0"
                } else if ti[i].state == 1 {
                    b"RUN   \0"
                } else {
                    b"BLK   \0"
                };
                scat(&mut ln, st);
                scat(&mut ln, b"  \0");
                if ti[i].flags & SCHED_FLAG_KERNEL != 0 {
                    scat(&mut ln, b"[\0");
                    scat(&mut ln, if ti[i].name[0] != 0 { &ti[i].name } else { b"?\0" });
                    scat(&mut ln, b"]\0");
                } else {
                    scat(&mut ln, if ti[i].name[0] != 0 { &ti[i].name } else { b"?\0" });
                }
                term.push(&ln);
            }
        } else if seqs(cmd, b"kill\0") || sstarts(cmd, b"kill \0") {
            if seqs(cmd, b"kill\0") {
                term.pusherr(b"uso: kill <id>\0");
                return;
            }
            let mut ai = cmd_s + 5;
            while expanded[ai] == b' ' {
                ai += 1;
            }
            let (mut id, mut neg) = (0i32, false);
            if expanded[ai] == b'-' {
                neg = true;
                ai += 1;
            }
            while expanded[ai].is_ascii_digit() {
                id = id * 10 + (expanded[ai] - b'0') as i32;
                ai += 1;
            }
            if neg {
                id = -id;
            }
            if id <= 0 {
                term.pusherr(b"kill: id invalido\0");
            } else if sys_kill(id) == 0 {
                term.pushok(b"ok\0");
            } else {
                term.pusherr(b"kill: falha\0");
            }
        } else if seqs(cmd, b"reboot\0") {
            term.pushc(b"Reiniciando...\0", 0xF7768E);
            sys_reboot();
        } else if seqs(cmd, b"df\0") {
            let mut sf = Statfs { total_bytes: 0, free_bytes: 0, block_size: 0, pad: 0 };
            if sys_statfs(&mut sf) == 0 && sf.total_bytes != 0 {
                let tot = (sf.total_bytes / (1024 * 1024)) as u32;
                let fre = (sf.free_bytes / (1024 * 1024)) as u32;
                let used = tot - fre;
                let pct = if tot != 0 { used * 100 / tot } else { 0 };
                let mut ln = [0u8; 160];
                let mut nb = [0u8; 24];
                term.pushc(b"Sist        Tam     Usado   Disponivel  Uso%\0", 0x7DCFFF);
                scat(&mut ln, b"/dev/sata0 \0");
                u2s(tot, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b"MiB  \0");
                u2s(used, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b"MiB  \0");
                u2s(fre, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b"MiB  \0");
                u2s(pct, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b"%\0");
                term.push(&ln);
            } else {
                term.pusherr(b"df: sem sistema de arquivos\0");
            }
        } else if seqs(cmd, b"free\0") {
            let mi = sys_meminfo();
            let tot = (((mi & 0xFFFF_FFFF) * 4096) / (1024 * 1024)) as u32;
            let fre = ((((mi >> 32) & 0xFFFF_FFFF) * 4096) / (1024 * 1024)) as u32;
            let mut ln = [0u8; 160];
            let mut nb = [0u8; 24];
            scat(&mut ln, b"Memoria: total \0");
            u2s(tot, &mut nb);
            scat(&mut ln, &nb);
            scat(&mut ln, b" MiB  usado \0");
            u2s(tot - fre, &mut nb);
            scat(&mut ln, &nb);
            scat(&mut ln, b" MiB  livre \0");
            u2s(fre, &mut nb);
            scat(&mut ln, &nb);
            scat(&mut ln, b" MiB\0");
            term.push(&ln);
        } else if seqs(cmd, b"brilho\0") {
            let cur = sys_backlight_get();
            if cur < 0 {
                term.pusherr(b"brilho: nao suportado neste hardware\0");
            } else {
                let mut ln = [0u8; 80];
                let mut nb = [0u8; 16];
                scat(&mut ln, b"Brilho: \0");
                u2s(cur as u32, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b"% - uso: brilho <0-100>\0");
                term.push(&ln);
            }
        } else if sstarts(cmd, b"brilho \0") {
            let mut ai = cmd_s + 7;
            while expanded[ai] == b' ' {
                ai += 1;
            }
            let (mut pct, mut neg, mut any) = (0i32, false, false);
            if expanded[ai] == b'-' {
                neg = true;
                ai += 1;
            }
            while expanded[ai].is_ascii_digit() {
                pct = pct * 10 + (expanded[ai] - b'0') as i32;
                ai += 1;
                any = true;
            }
            if neg {
                pct = -pct;
            }
            if !any {
                term.pusherr(b"brilho: numero invalido (uso: brilho <0-100>)\0");
            } else if sys_backlight_set(pct) == 0 {
                let mut ln = [0u8; 80];
                let mut nb = [0u8; 16];
                let cur = sys_backlight_get();
                let shown = if cur < 0 {
                    if pct < 0 {
                        0
                    } else if pct > 100 {
                        100
                    } else {
                        pct
                    }
                } else {
                    cur as i32
                };
                scat(&mut ln, b"Brilho ajustado: \0");
                u2s(shown as u32, &mut nb);
                scat(&mut ln, &nb);
                scat(&mut ln, b"%\0");
                term.pushok(&ln);
            } else {
                term.pusherr(b"brilho: falha (nao suportado neste hardware)\0");
            }
        } else if seqs(cmd, b"poweroff\0") || seqs(cmd, b"shutdown\0") {
            term.pushc(b"Desligando...\0", 0xF7768E);
            sys_shutdown();
        } else if seqs(cmd, b"gputest\0") || seqs(cmd, b"gputeste\0") {
            // abre a suite IronGFX em janela (nao sobe mais no boot)
            term.push(b"GPUTEST: abrindo... (veredito no boot.log)\0");
            let rc = sc(
                47,
                b"/system/txserver/bin/gputest.txe\0".as_ptr() as i64,
                b"gputest\0".as_ptr() as i64,
                0,
                0,
                0,
                0,
            );
            if rc != 0 {
                term.pusherr(b"gputest: falha ao abrir\0");
            }
        } else if seqs(cmd, b"ping\0") || sstarts(cmd, b"ping \0") {
            cmd_ping(term, cmd);
        } else {
            let mut msg = [0u8; 160];
            scat(&mut msg, b"comando nao encontrado: \0");
            scat(&mut msg, cmd);
            term.pusherr(&msg);
        }
    }
}

fn tech_stat(term: &mut Term, p: &[u8]) {
    unsafe {
        let mut sz = 0u32;
        let mut ty = 0u8;
        if sys_vfs_stat(p, &mut sz, &mut ty) == 0 {
            let mut m = [0u8; 160];
            let mut n = [0u8; 16];
            scat(&mut m, if ty == 2 { b"dir \0" } else { b"file \0" });
            scat(&mut m, p);
            scat(&mut m, b" size=");
            u2s(sz, &mut n);
            scat(&mut m, &n);
            term.push(&m);
        } else {
            term.pusherr(b"stat: nao encontrado\0");
        }
    }
}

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

fn draw(
    term: &mut Term,
    fxs: &mut FxSurface,
    fb: &FbInfo,
    inp: &[u8],
    cur: i32,
    cwd: &[u8],
) {
    unsafe {
        let w = fb.w as i32;
        let h = fb.h as i32;
        let bg = 0x1A1D24u32;
        trixie_irongfx::fx_fill(fxs, 0, 0, w, h, bg);
        let line_h = 18;
        let out_top = 6;
        let mut out_bot = h - 6;
        if out_bot < out_top + line_h {
            out_bot = out_top + line_h;
        }
        let maxv = visible_lines_for(h);
        let total = term.count + 1;
        let max_view = if total > maxv { total - maxv } else { 0 };
        if term.follow {
            term.view = max_view;
        }
        if term.view < 0 {
            term.view = 0;
        }
        if term.view > max_view {
            term.view = max_view;
        }
        let start = term.view;
        let mut prompt = [0u8; 192];
        scat(&mut prompt, cwd);
        scat(&mut prompt, b" $ \0");
        let pfx = slen(&prompt);
        let mut line = [0u8; 256];
        scat(&mut line, &prompt);
        scat(&mut line, inp);
        let mut max_chars = (w - 20) / 8;
        if max_chars < 10 {
            max_chars = 10;
        }
        let mut start_col = 0i32;
        let cursor_col = pfx + cur;
        if cursor_col > max_chars - 1 {
            start_col = cursor_col - (max_chars - 1);
        }
        let mut shown = [0u8; 300];
        let mut si = 0usize;
        let mut i = start_col as usize;
        while line[i] != 0 && (si as i32) < max_chars {
            shown[si] = line[i];
            si += 1;
            i += 1;
        }
        shown[si] = 0;
        for vi in 0..maxv {
            let idx = start + vi;
            if idx >= total {
                break;
            }
            let y = out_top + vi * line_h;
            if idx < term.count {
                let li = idx as usize;
                trixie_irongfx::fx_text(fxs, 10, y, term.lines[li].as_ptr(), term.fg[li], bg);
            } else {
                trixie_irongfx::fx_text(fxs, 10, y, shown.as_ptr(), 0x9ECE6A, bg);
                let cx = 10 + (cursor_col - start_col) * 8;
                if ((sys_ticks() / 40) % 2) == 0 {
                    trixie_irongfx::fx_fill(fxs, cx, y - 1, 8, 18, 0xC3E88D);
                }
            }
        }
        if total > maxv {
            let sb_h = out_bot - out_top;
            let mut thumb_h = sb_h * maxv / total;
            if thumb_h < 20 {
                thumb_h = 20;
            }
            let thumb_y = out_top
                + (sb_h - thumb_h) * start / (if max_view != 0 { max_view } else { 1 });
            trixie_irongfx::fx_fill(fxs, w - 6, out_top, 4, sb_h, 0x2A3140);
            trixie_irongfx::fx_fill(fxs, w - 6, thumb_y, 4, thumb_h, 0x55607A);
        }
    }
}

fn term_hash_mix(h_in: u32, v: u32) -> u32 {
    let mut h = h_in;
    h ^= v;
    h = h.wrapping_mul(16777619);
    h
}
fn term_hash_str(h_in: u32, s: &[u8]) -> u32 {
    let mut h = h_in;
    let mut i = 0;
    while s[i] != 0 {
        h = term_hash_mix(h, s[i] as u32);
        i += 1;
    }
    term_hash_mix(h, 0xFF)
}

fn app_main(_args: &[&str]) -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut fxs);
        // Sem janela propria (kind!=0: fb direto/desktop), respawna
        // via launch_gui como navegador/gputest: pelo dock ja' vem
        // em janela; lancado "seco" (proc_exec) abria fullscreen.
        if fxs.kind != 0 {
            let rc = sc(
                47,
                b"/aplicativos/Terminal/bin/terminal.txe\0".as_ptr() as i64,
                b"Terminal\0".as_ptr() as i64,
                0,
                0,
                0,
                0,
            );
            if rc == 0 {
                sys_exit();
            }
        }
        let mut term = Term::new();
        let mut inp = [0u8; 128];
        let (mut ip, mut cur) = (0i32, 0i32);
        let mut last_draw_hash = 0u32;
        let mut have_draw_hash = false;
        let mut cwd = [0u8; 128];
        scpy(&mut cwd, b"/\0");
        term.env_set(b"HOME\0", b"/usuario\0");
        term.env_set(b"USER\0", b"root\0");
        term.env_set(b"PATH\0", b"/aplicativos\0");
        term.env_set(b"SHELL\0", b"/aplicativos/Terminal/bin/terminal.txe\0");
        term.hist_load();
        term.pushc(b"TrixieOS Terminal v2\0", 0x7DCFFF);
        term.pushc(
            b"Digite 'help' para ver comandos. Tab completa, setas=historico.\0",
            0x8892A0,
        );
        term.view = 0;

        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            loop {
                let r = sys_get_event(&mut ev);
                if r == 0 {
                    break;
                }
                if ev.ty == 1 {
                    let key = ev.key;
                    if key != K_PGUP && key != K_PGDN {
                        term.follow = true;
                    }
                    if term.ping_on && (key == 3 || key == 27) {
                        // Ctrl-C/Esc: interrompe o ping com estatisticas
                        ping_finalize(&mut term);
                    } else if term.ping_on {
                        // demais teclas ignoradas enquanto pinga
                    } else if key == 27 {
                        // keep running; ESC does nothing
                    } else if key == '\n' as i32 || key == '\r' as i32 {
                        let mut pl = [0u8; 180];
                        scat(&mut pl, &cwd);
                        scat(&mut pl, b" $ \0");
                        scat(&mut pl, &inp);
                        term.pushc(&pl, 0x9ECE6A);
                        if inp[0] != 0 {
                            if term.hcount < HIST as i32 {
                                let hc = term.hcount as usize;
                                scpy(&mut term.hist[hc], &inp);
                                term.hcount += 1;
                            } else {
                                for i in 1..HIST {
                                    term.hist[i - 1] = term.hist[i];
                                }
                                scpy(&mut term.hist[HIST - 1], &inp);
                            }
                            term.hpos = term.hcount;
                        }
                        exec_cmd(&mut term, &inp.clone(), &mut cwd);
                        term.hist_save();
                        inp = [0u8; 128];
                        ip = 0;
                        cur = 0;
                        term.follow = true;
                        let maxv = visible_lines_for(fb.h as i32);
                        let mut mv = (term.count + 1) - maxv;
                        if mv < 0 {
                            mv = 0;
                        }
                        term.view = mv;
                    } else if key == 8 || key == 127 {
                        if cur > 0 {
                            let mut i = cur - 1;
                            while i < ip {
                                inp[i as usize] = inp[(i + 1) as usize];
                                i += 1;
                            }
                            ip -= 1;
                            cur -= 1;
                            inp[ip as usize] = 0;
                        }
                    } else if key == K_DEL {
                        if cur < ip {
                            let mut i = cur;
                            while i < ip - 1 {
                                inp[i as usize] = inp[(i + 1) as usize];
                                i += 1;
                            }
                            ip -= 1;
                            inp[ip as usize] = 0;
                        }
                    } else if key == K_LEFT {
                        if cur > 0 {
                            cur -= 1;
                        }
                    } else if key == K_RIGHT {
                        if cur < ip {
                            cur += 1;
                        }
                    } else if key == 0x15 {
                        // Ctrl+U: limpa a linha atual (teclado PS/2 entrega 0x15)
                        inp = [0u8; 128];
                        ip = 0;
                        cur = 0;
                        term.hpos = term.hcount;
                    } else if key == K_HOME {
                        cur = 0;
                    } else if key == K_END {
                        cur = ip;
                    } else if key == K_UP {
                        if term.hcount > 0 && term.hpos > 0 {
                            term.hpos -= 1;
                            let src = term.hist[term.hpos as usize].clone();
                            scpy(&mut inp, &src);
                            ip = slen(&inp);
                            cur = ip;
                        }
                    } else if key == K_DOWN {
                        if term.hpos < term.hcount {
                            term.hpos += 1;
                            if term.hpos == term.hcount {
                                inp = [0u8; 128];
                                ip = 0;
                                cur = 0;
                            } else {
                                let src = term.hist[term.hpos as usize].clone();
                                scpy(&mut inp, &src);
                                ip = slen(&inp);
                                cur = ip;
                            }
                        }
                    } else if key == K_PGUP {
                        term.view -= 5;
                        if term.view < 0 {
                            term.view = 0;
                        }
                        term.follow = false;
                    } else if key == K_PGDN {
                        let maxv = visible_lines_for(fb.h as i32);
                        let mut mv = (term.count + 1) - maxv;
                        if mv < 0 {
                            mv = 0;
                        }
                        term.view += 5;
                        if term.view > mv {
                            term.view = mv;
                        }
                        term.follow = term.view >= mv;
                    } else if key == '\t' as i32 {
                        let mut tok = [0u8; 128];
                        let mut ti = 0usize;
                        let mut ts = cur;
                        while ts > 0 && inp[(ts - 1) as usize] != b' ' {
                            ts -= 1;
                        }
                        let mut i = ts;
                        while i < cur && ti < 127 {
                            tok[ti] = inp[i as usize];
                            ti += 1;
                            i += 1;
                        }
                        tok[ti] = 0;
                        let mut dirpath = [0u8; 128];
                        let mut prefix = [0u8; 64];
                        let mut slash: i32 = -1;
                        let mut k = ti as i32 - 1;
                        while k >= 0 {
                            if tok[k as usize] == b'/' {
                                slash = k;
                                break;
                            }
                            k -= 1;
                        }
                        if slash >= 0 {
                            let mut dpart = [0u8; 128];
                            let mut di2 = 0usize;
                            let mut i2 = 0i32;
                            while i2 <= slash && di2 < 127 {
                                dpart[di2] = tok[i2 as usize];
                                di2 += 1;
                                i2 += 1;
                            }
                            dpart[di2] = 0;
                            resolve_path(&mut dirpath, &cwd, &dpart);
                            scpy(&mut prefix, &tok[(slash + 1) as usize..]);
                        } else {
                            scpy(&mut dirpath, &cwd);
                            scpy(&mut prefix, &tok);
                        }
                        let mut nodes = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 64];
                        let n = sys_vfs_list(&dirpath, &mut nodes, 64);
                        let mut matchb = [0u8; 64];
                        let mut mc = 0i32;
                        if n > 0 {
                            for i in 0..n as usize {
                                if sstarts(&nodes[i].name, &prefix) {
                                    if mc == 0 {
                                        scpy(&mut matchb, &nodes[i].name);
                                        mc = 1;
                                    } else {
                                        let mut kk = 0usize;
                                        while matchb[kk] != 0
                                            && nodes[i].name[kk] != 0
                                            && matchb[kk] == nodes[i].name[kk]
                                        {
                                            kk += 1;
                                        }
                                        matchb[kk] = 0;
                                        mc = 2;
                                    }
                                }
                            }
                        }
                        if mc >= 1 && slen(&matchb) > slen(&prefix) {
                            let add_off = slen(&prefix) as usize;
                            let mut i = add_off;
                            while matchb[i] != 0 && ip < 126 {
                                let mut j = ip;
                                while j > cur {
                                    inp[j as usize] = inp[(j - 1) as usize];
                                    j -= 1;
                                }
                                inp[cur as usize] = matchb[i];
                                ip += 1;
                                cur += 1;
                                inp[ip as usize] = 0;
                                i += 1;
                            }
                            if mc == 1 {
                                let mut full = [0u8; 256];
                                scat(&mut full, &dirpath);
                                let fl = slen(&full) as usize;
                                if fl > 1 && full[fl - 1] != b'/' {
                                    scat(&mut full, b"/\0");
                                }
                                scat(&mut full, &matchb);
                                let mut sz = 0u32;
                                let mut ty = 0u8;
                                if sys_vfs_stat(&full, &mut sz, &mut ty) == 0 && ty == 2 && ip < 126 {
                                    let mut j = ip;
                                    while j > cur {
                                        inp[j as usize] = inp[(j - 1) as usize];
                                        j -= 1;
                                    }
                                    inp[cur as usize] = b'/';
                                    ip += 1;
                                    cur += 1;
                                    inp[ip as usize] = 0;
                                }
                            }
                        }
                    } else if key >= 32 && key < 127 {
                        if ip < 126 {
                            let mut i = ip;
                            while i > cur {
                                inp[i as usize] = inp[(i - 1) as usize];
                                i -= 1;
                            }
                            inp[cur as usize] = key as u8;
                            ip += 1;
                            cur += 1;
                            inp[ip as usize] = 0;
                        }
                    }
                }
            }
            ping_step(&mut term);
            {
                let mut hh = 2166136261u32;
                hh = term_hash_mix(hh, term.count as u32);
                hh = term_hash_mix(hh, term.view as u32);
                hh = term_hash_mix(hh, if term.follow { 111 } else { 222 });
                hh = term_hash_mix(hh, cur as u32);
                hh = term_hash_mix(hh, ip as u32);
                hh = term_hash_mix(hh, fb.w);
                hh = term_hash_mix(hh, fb.h);
                hh = term_hash_str(hh, &inp);
                hh = term_hash_str(hh, &cwd);
                for li in 0..term.count as usize {
                    hh = term_hash_mix(hh, term.fg[li]);
                    hh = term_hash_str(hh, &term.lines[li]);
                }
                if have_draw_hash && hh == last_draw_hash {
                    sys_sleep(33);
                    continue;
                }
                last_draw_hash = hh;
                have_draw_hash = true;
            }
            draw(&mut term, &mut fxs, &fb, &inp, cur, &cwd);
            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(33);
        }
    }
}

// Gera o `_start` naked (opt-in) ligado ao rt0 compartilhado da IronUI.
ironui::entry!(app_main);
