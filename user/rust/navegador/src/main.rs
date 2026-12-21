//! Navegador do TrixieOS (v1): janela IronGFX com barra de
//! enderecos, DNS (UDP/53), HTTP/1.1 sobre socket TCP do servico
//! do kernel (syscalls 110-121), parser/layout HTML proprio
//! (texto, titulos, listas, links clicaveis, chunked, redirects).
//! HTTPS fora de escopo (sem TLS na v1): erro honesto na barra.
//! Veredito de cada navegacao vai para o serial (boot.log).

#![no_std]
#![no_main]

extern crate alloc;
use kataan::heap::Handle;

use core::arch::asm;
use core::panic::PanicInfo;
use trixie_irongfx::FxSurface;
use kataan::Interp;
use kataan::parser::Parser;
use kataan::nanbox::NanBox;
use kataan::nbexec::Ctx;

// panic_handler vem da libirongfx (mesmo padrao do gputest)

#[inline(always)]
unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a1, in("rsi") a2, in("rdx") a3,
            in("r10") a4, in("r8") a5, in("r9") a6,
            out("rcx") _, out("r11") _,
            options(nostack),
        );
    }
    ret
}
mod tls;

/// Ponte de syscalls usada pelo tls.rs (funcoes `sc` deste arquivo).
#[no_mangle]
pub extern "C" fn __tls_sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    unsafe { sc(n, a1, a2, a3, a4, a5, a6) }
}

unsafe fn sys_write(s: &[u8]) -> i64 {
    unsafe { sc(1, s.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
// ---------- allocator (sys_sbrk, syscall 48) ----------
struct SbrkAlloc;
unsafe impl core::alloc::GlobalAlloc for SbrkAlloc {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        unsafe {
            let size = layout.size().max(1);
            let align = layout.align().max(1);
            let cur = sc(48, 0, 0, 0, 0, 0, 0) as usize;
            // alinha
            let aligned = (cur + align - 1) & !(align - 1);
            let pad = aligned - cur;
            if pad > 0 {
                let r = sc(48, pad as i64, 0, 0, 0, 0, 0);
                if r == -1 { return core::ptr::null_mut(); }
            }
            let r = sc(48, size as i64, 0, 0, 0, 0, 0);
            if r == -1 { return core::ptr::null_mut(); }
            r as *mut u8
        }
    }
    unsafe fn dealloc(&self, _ptr: *mut u8, _layout: core::alloc::Layout) {}
}
#[global_allocator]
static GLOBAL_ALLOC: SbrkAlloc = SbrkAlloc;
unsafe fn vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn vfs_write(path: &[u8], buf: &[u8]) -> i64 {
    unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}

unsafe fn sys_exit() -> ! {
    unsafe { sc(0, 0, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("hlt") }
    }
}
unsafe fn slp(ms: i64) {
    unsafe { sc(17, ms, 0, 0, 0, 0, 0) };
}
unsafe fn sys_ticks() -> i64 {
    unsafe { sc(18, 0, 0, 0, 0, 0, 0) }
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

const K_UP: i32 = 0x80;
const K_DOWN: i32 = 0x81;
const K_LEFT: i32 = 0x82;
const K_RIGHT: i32 = 0x83;
const K_PGUP: i32 = 0x86;
const K_PGDN: i32 = 0x87;
const K_HOME: i32 = 0x84;
const K_END: i32 = 0x85;
const HOME_URL: &[u8] = b"https://www.google.com/";

// ---------- log serial ----------
struct Line {
    buf: [u8; 160],
    n: usize,
}
impl Line {
    fn new() -> Self {
        Line { buf: [0; 160], n: 0 }
    }
    fn s(&mut self, txt: &[u8]) {
        for &b in txt {
            if b == 0 {
                break;
            }
            self.buf[self.n] = b;
            self.n += 1;
        }
    }
    fn dec(&mut self, mut v: u64) {
        let mut tmp = [0u8; 20];
        let mut t = 0usize;
        if v == 0 {
            tmp[t] = b'0';
            t += 1;
        }
        while v > 0 {
            tmp[t] = b'0' + (v % 10) as u8;
            t += 1;
            v /= 10;
        }
        while t > 0 {
            t -= 1;
            self.buf[self.n] = tmp[t];
            self.n += 1;
        }
    }
    fn emit(&mut self) {
        self.buf[self.n] = b'\n';
        self.n += 1;
        unsafe { sys_write(&self.buf[..self.n]) };
        self.n = 0;
    }
}
fn blog(msg: &[u8]) {
    unsafe { sys_write(msg) };
}

// ---------- rede (syscalls 110-121) ----------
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
}
#[repr(C)]
#[derive(Clone, Copy)]
struct SockAddr {
    ip: u32,
    port: u16,
    pad: u16,
}
fn ip4(a: u8, b: u8, c: u8, d: u8) -> u32 {
    ((a as u32) << 24) | ((b as u32) << 16) | ((c as u32) << 8) | d as u32
}
fn parse_ipv4(s: &[u8]) -> Option<u32> {
    let mut ip: u32 = 0;
    let mut part: u32 = 0;
    let mut ndots = 0;
    let mut any = false;
    for &c in s {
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

unsafe fn dns_resolve(host: &[u8]) -> u32 {
    unsafe {
        if let Some(ip) = parse_ipv4(host) {
            return ip;
        }
        let mut ni = NetInfo::default();
        sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0);
        let dns = if ni.dns != 0 { ni.dns } else { ip4(10, 0, 2, 3) };
        let fd = sc(110, 2, 0, 0, 0, 0, 0); // SOCK_DGRAM
        if fd < 0 {
            return 0;
        }
        let mut result = 0u32;
        let dns_addr = SockAddr { ip: dns, port: 53, pad: 0 };
        for _try in 0..2 {
            // query: id | flags RD | qd=1 | qname | A IN
            let mut q = [0u8; 512];
            let qid = ((sys_ticks() as u16) ^ 0xBEEF) as u64;
            q[0] = (qid >> 8) as u8;
            q[1] = qid as u8;
            q[2] = 1; // RD=1 (recursao desejada)
    q[3] = 0;
            q[5] = 1; // qdcount=1
            let mut o = 12usize;
            let mut ok = true;
            // copia sem os zeros finais
            let mut hl = host.len();
            while hl > 0 && host[hl - 1] == 0 {
                hl -= 1;
            }
            let host = &host[..hl];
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
                break;
            }
            q[o] = 0;
            o += 1;
            q[o + 1] = 1; // qtype A
            q[o + 3] = 1; // qclass IN
            let qlen = o + 4;
            if sc(115, fd, q.as_ptr() as i64, qlen as i64, &dns_addr as *const SockAddr as i64, 0, 0) < 0 {
                continue;
            }
            let mut resp = [0u8; 512];
            let mut from = SockAddr { ip: 0, port: 0, pad: 0 };
            let n = sc(116, fd, resp.as_mut_ptr() as i64, resp.len() as i64, &mut from as *mut SockAddr as i64, 3000, 0);
            if n < 16 {
                continue;
            }
            let resp = &resp[..n as usize];
            if get16(resp, 0) != qid as u16 || resp[2] & 0x80 == 0 {
                continue;
            }
            // origem tem que ser o servidor DNS na porta 53
            if from.ip != dns || from.port != 53 {
                continue;
            }
            let qd = get16(resp, 4) as usize;
            let an = get16(resp, 6) as usize;
            let mut p = 12usize;
            let skip_name = |p: &mut usize| {
                loop {
                    if *p >= resp.len() {
                        return;
                    }
                    let l = resp[*p] as usize;
                    if l >= 0xC0 {
                        *p += 2;
                        return;
                    }
                    *p += 1 + l;
                    if l == 0 {
                        return;
                    }
                }
            };
            for _ in 0..qd {
                skip_name(&mut p);
                p += 4;
            }
            // pergunta ecoada: confirma nome/tipo/classe (RFC 5452)
            let mut qok = true;
            let mut pp = 12usize;
            for _ in 0..qd {
                // nome
                let mut pp0 = pp;
                loop {
                    if pp0 >= resp.len() { qok = false; break; }
                    let l = resp[pp0] as usize;
                    if l & 0xC0 == 0xC0 { pp0 += 2; break; }
                    if l == 0 { pp0 += 1; break; }
                    pp0 += 1 + l;
                }
                if !qok { break; }
                if pp0 + 4 > resp.len() { qok = false; break; }
                let qt = get16(resp, pp0);
                let qc = get16(resp, pp0 + 2);
                if qt != 1 || qc != 1 { qok = false; break; }
                pp = pp0 + 4;
            }
            if !qok { continue; }
            for _ in 0..an {
                // nome do RR
                let mut rr_name_start = p;
                let mut rr_name_end = p;
                loop {
                    if rr_name_end >= resp.len() { break; }
                    let l = resp[rr_name_end] as usize;
                    if l & 0xC0 == 0xC0 { rr_name_end += 2; break; }
                    if l == 0 { rr_name_end += 1; break; }
                    rr_name_end += 1 + l;
                }
                p = rr_name_end;
                if p + 10 > resp.len() {
                    break;
                }
                let typ = get16(resp, p);
                let rdlen = get16(resp, p + 8) as usize;
                p += 10;
                if typ == 5 && rdlen >= 2 && p + rdlen <= resp.len() {
                    // CNAME: segue (simplificado: pula, segue o proximo RR)
                } else if typ == 1 && rdlen == 4 && p + 4 <= resp.len() {
                    result = get32(resp, p);
                    break;
                }
                p += rdlen;
            }
            if result != 0 {
                break;
            }
        }
        let _ = sc(119, fd, 0, 0, 0, 0, 0);
        result
    }
}
fn get16(b: &[u8], o: usize) -> u16 {
    ((b[o] as u16) << 8) | b[o + 1] as u16
}
fn get32(b: &[u8], o: usize) -> u32 {
    ((b[o] as u32) << 24) | ((b[o + 1] as u32) << 16) | ((b[o + 2] as u32) << 8) | b[o + 3] as u32
}

// ---------- URL ----------
struct Url {
    host: [u8; 128],
    host_len: usize,
    port: u16,
    path: [u8; 512],
    path_len: usize,
    https: bool,
}
impl Url {
    fn new() -> Self {
        Url {
            host: [0; 128],
            host_len: 0,
            port: 80,
            path: [0; 512],
            path_len: 0,
            https: false,
        }
    }
    fn host_str(&self) -> &[u8] {
        &self.host[..self.host_len]
    }
    fn path_str(&self) -> &[u8] {
        if self.path_len == 0 {
            b"/"
        } else {
            &self.path[..self.path_len]
        }
    }
}
fn parse_url(input: &[u8], base: Option<&Url>) -> Option<Url> {
    let mut u = Url::new();
    let mut rest = input;
    if rest.starts_with(b"https://") {
        u.https = true;
        u.port = 443;
        rest = &rest[8..];
    } else if rest.starts_with(b"http://") {
        rest = &rest[7..];
    } else if rest.starts_with(b"//") {
        rest = &rest[2..];
    } else if rest.starts_with(b"/") {
        // relativo a origem do base
        let b = base?;
        u.host[..b.host_len].copy_from_slice(&b.host[..b.host_len]);
        u.host_len = b.host_len;
        u.port = b.port;
        u.https = b.https;
        let n = rest.len().min(u.path.len());
        u.path[..n].copy_from_slice(&rest[..n]);
        u.path_len = n;
        return Some(u);
    } else if base.is_some() {
        // relativo ao diretorio do base
        let b = base?;
        u.host[..b.host_len].copy_from_slice(&b.host[..b.host_len]);
        u.host_len = b.host_len;
        u.port = b.port;
        u.https = b.https;
        // diretorio = path ate' o ultimo '/'
        let bpath = b.path_str();
        let mut dir_end = 1usize;
        for i in 0..bpath.len() {
            if bpath[i] == b'/' {
                dir_end = i + 1;
            }
        }
        let mut n = 0usize;
        for &c in &bpath[..dir_end] {
            if n < u.path.len() {
                u.path[n] = c;
                n += 1;
            }
        }
        for &c in rest {
            if n < u.path.len() {
                u.path[n] = c;
                n += 1;
            }
        }
        u.path_len = n;
        return Some(u);
    }
    // autoridade ate' '/' ou fim
    let mut i = 0usize;
    while i < rest.len() && rest[i] != b'/' {
        i += 1;
    }
    let auth = &rest[..i];
    // host:porta (sem IPv6/userinfo na v1)
    let mut colon: Option<usize> = None;
    for (j, &c) in auth.iter().enumerate() {
        if c == b':' {
            colon = Some(j);
            break;
        }
    }
    let (host, port_s) = match colon {
        Some(c) => (&auth[..c], Some(&auth[c + 1..])),
        None => (auth, None),
    };
    if host.is_empty() || host.len() > u.host.len() {
        return None;
    }
    u.host[..host.len()].copy_from_slice(host);
    u.host_len = host.len();
    if let Some(ps) = port_s {
        let mut p: u32 = 0;
        for &c in ps {
            if !c.is_ascii_digit() {
                return None;
            }
            p = p * 10 + (c - b'0') as u32;
        }
        if p == 0 || p > 65535 {
            return None;
        }
        u.port = p as u16;
    }
    let path = if i < rest.len() { &rest[i..] } else { b"/" };
    let n = path.len().min(u.path.len());
    u.path[..n].copy_from_slice(&path[..n]);
    u.path_len = n;
    Some(u)
}
fn url_to_string(u: &Url, out: &mut [u8]) -> usize {
    let mut n = 0usize;
    let push = |out: &mut [u8], n: &mut usize, s: &[u8]| {
        for &c in s {
            if *n < out.len() {
                out[*n] = c;
                *n += 1;
            }
        }
    };
    push(out, &mut n, if u.https { b"https://" } else { b"http://" });
    push(out, &mut n, u.host_str());
    let defport = if u.https { 443 } else { 80 };
    if u.port != defport {
        push(out, &mut n, b":");
        let mut tmp = [0u8; 8];
        let mut t = 0usize;
        let mut v = u.port as u32;
        let mut digs = [0u8; 8];
        let mut dn = 0usize;
        while v > 0 {
            digs[dn] = b'0' + (v % 10) as u8;
            dn += 1;
            v /= 10;
        }
        if dn == 0 {
            digs[0] = b'0';
            dn = 1;
        }
        while dn > 0 {
            dn -= 1;
            tmp[t] = digs[dn];
            t += 1;
        }
        push(out, &mut n, &tmp[..t]);
    }
    push(out, &mut n, u.path_str());
    n
}

// ---------- paginas / layout ----------
const PAGE_CAP: usize = 100 * 1024 * 1024;
static mut PAGE: [u8; PAGE_CAP] = [0; PAGE_CAP];
static mut PAGE_LEN: usize = 0;

#[derive(Clone, Copy)]
struct PageLine {
    text: [u8; 192],
    len: u16,
    kind: u8, // 0 normal, 1 titulo
}
const LINE_ZERO: PageLine = PageLine {
    text: [0; 192],
    len: 0,
    kind: 0,
};
const MAX_LINES: usize = 384;
static mut LINES: [PageLine; MAX_LINES] = [LINE_ZERO; MAX_LINES];
static mut N_LINES: usize = 0;

#[derive(Clone, Copy)]
struct Seg {
    line: i32,
    x0: i32,
    x1: i32,
    link: i32,
}
const MAX_SEGS: usize = 256;
static mut SEGS: [Seg; MAX_SEGS] = [Seg {
    line: -1,
    x0: 0,
    x1: 0,
    link: -1,
}; MAX_SEGS];
static mut N_SEGS: usize = 0;

const MAX_LINKS: usize = 16;
static mut LINK_URLS: [[u8; 256]; MAX_LINKS] = [[0; 256]; MAX_LINKS];
static mut LINK_LENS: [usize; MAX_LINKS] = [0; MAX_LINKS];
static mut N_LINKS: usize = 0;

fn tolower(c: u8) -> u8 {
    if c >= b'A' && c <= b'Z' {
        c + 32
    } else {
        c
    }
}
fn eq_ci(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| tolower(*x) == tolower(*y))
}

struct Layout {
    width_chars: usize,
    cur_line: usize,
    cur_len: usize,
    cur_kind: u8,
    link_active: i32,
    seg_start: usize, // char idx na linha onde o link comecou
    seg_line: usize,
    pre: bool,
    pending_space: bool,
}
impl Layout {
    fn flush_line(&mut self) {
        unsafe {
            if self.cur_line < MAX_LINES {
                let ln = &mut LINES[self.cur_line];
                while self.cur_len > 0 && ln.text[self.cur_len - 1] == b' ' {
                    self.cur_len -= 1;
                }
                ln.len = self.cur_len as u16;
                ln.kind = self.cur_kind;
            }
            self.cur_line += 1;
            self.cur_len = 0;
            self.cur_kind = 0;
            self.pending_space = false;
        }
    }
    fn seg_begin(&mut self) {
        if self.link_active >= 0 {
            self.seg_start = self.cur_len;
            self.seg_line = self.cur_line;
        }
    }
    fn seg_end(&mut self) {
        if self.link_active >= 0 && self.cur_len > self.seg_start {
            unsafe {
                if N_SEGS < MAX_SEGS && self.seg_line == self.cur_line {
                    SEGS[N_SEGS] = Seg {
                        line: self.cur_line as i32,
                        x0: self.seg_start as i32 * 8,
                        x1: self.cur_len as i32 * 8,
                        link: self.link_active,
                    };
                    N_SEGS += 1;
                }
            }
        }
        self.link_active = -1;
    }
    fn newline(&mut self) {
        self.seg_end();
        self.flush_line();
    }
    fn emit_char(&mut self, c: u8) {
        unsafe {
            if self.cur_line >= MAX_LINES {
                return;
            }
            if !self.pre {
                if self.pending_space && self.cur_len > 0 {
                    if self.cur_len + 1 >= self.width_chars {
                        self.seg_end();
                        self.flush_line();
                    } else {
                        self.put(c0_space());
                    }
                }
                self.pending_space = false;
            }
            if self.cur_len + 1 >= self.width_chars || self.cur_len >= 190 {
                self.seg_end();
                self.flush_line();
                // link continua na proxima linha
                if self.link_active >= 0 {
                    self.seg_start = 0;
                    self.seg_line = self.cur_line;
                }
            }
            self.put(c);
        }
    }
    fn put(&mut self, c: u8) {
        unsafe {
            if self.cur_line < MAX_LINES && self.cur_len < 191 {
                LINES[self.cur_line].text[self.cur_len] = c;
                self.cur_len += 1;
            }
        }
    }
    fn emit_word(&mut self, w: &[u8]) {
        // quebra por palavra: cada char passa por emit_char (wrap simples)
        if !self.pre && self.pending_space && self.cur_len > 0 {
            self.pending_space = false;
            if self.cur_len + 1 + w.len() > self.width_chars {
                self.seg_end();
                self.flush_line();
            } else {
                self.put(b' ');
            }
        } else if self.pending_space {
            self.pending_space = false;
            if self.cur_len > 0 {
                self.put(b' ');
            }
        }
        for &c in w {
            if self.cur_len + 1 >= self.width_chars && self.cur_len > 0 {
                self.seg_end();
                self.flush_line();
                if self.link_active >= 0 {
                    self.seg_start = 0;
                    self.seg_line = self.cur_line;
                }
            }
            self.put(c);
        }
    }
}
fn c0_space() -> u8 {
    b' '
}

fn reg_link(url: &[u8]) -> i32 {
    unsafe {
        if N_LINKS >= MAX_LINKS || url.is_empty() {
            return -1;
        }
        let id = N_LINKS;
        let n = url.len().min(255);
        LINK_URLS[id][..n].copy_from_slice(&url[..n]);
        LINK_LENS[id] = n;
        N_LINKS += 1;
        id as i32
    }
}

/// Valor de atributo HTML (nome case-insensitive, aspas simples/
/// duplas ou sem aspas). Base p/ href/value/placeholder/alt.
fn attr_val<'a>(attrs: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    let mut a = 0usize;
    while a + name.len() <= attrs.len() {
        if eq_ci(&attrs[a..a + name.len()], name) {
            let mut k = a + name.len();
            while k < attrs.len() && (attrs[k] == b' ' || attrs[k] == b'\t' || attrs[k] == b'=') {
                k += 1;
            }
            if k < attrs.len() {
                let (s0, e0) = if attrs[k] == b'"' || attrs[k] == b'\'' {
                    let q = attrs[k];
                    let s0 = k + 1;
                    let mut e0 = s0;
                    while e0 < attrs.len() && attrs[e0] != q {
                        e0 += 1;
                    }
                    (s0, e0)
                } else {
                    let s0 = k;
                    let mut e0 = s0;
                    while e0 < attrs.len() && attrs[e0] != b' ' && attrs[e0] != b'>' {
                        e0 += 1;
                    }
                    (s0, e0)
                };
                return Some(&attrs[s0..e0]);
            }
            return None;
        }
        a += 1;
    }
    None
}

/// Decodifica entidades de UMA palavra p/ `out`; devolve o tamanho.
fn decode_word(raw: &[u8], out: &mut [u8; 256]) -> usize {
    let mut wn = 0usize;
    let mut k = 0usize;
    while k < raw.len() {
        let c = raw[k];
        if c == b'&' {
            let mut e = k + 1;
            while e < raw.len() && e - k < 8 && raw[e] != b';' {
                e += 1;
            }
            if e < raw.len() && raw[e] == b';' {
                let ent = &raw[k + 1..e];
                let rep: u8 = if eq_ci(ent, b"amp") {
                    b'&'
                } else if eq_ci(ent, b"lt") {
                    b'<'
                } else if eq_ci(ent, b"gt") {
                    b'>'
                } else if eq_ci(ent, b"quot") {
                    b'"'
                } else if eq_ci(ent, b"nbsp") {
                    b' '
                } else if ent.first() == Some(&b'#') {
                    let mut v: u32 = 0;
                    let mut okd = ent.len() > 1;
                    for &dc in &ent[1..] {
                        if dc.is_ascii_digit() {
                            v = v * 10 + (dc - b'0') as u32;
                        } else {
                            okd = false;
                        }
                    }
                    if okd && v >= 32 && v < 127 {
                        v as u8
                    } else {
                        b'?'
                    }
                } else {
                    b'?'
                };
                if wn < out.len() {
                    out[wn] = rep;
                    wn += 1;
                }
                k = e + 1;
                continue;
            }
        }
        let cc = if c >= 32 && c < 127 { c } else { b'?' };
        if wn < out.len() {
            out[wn] = cc;
            wn += 1;
        }
        k += 1;
    }
    wn
}

/// Emite texto corrido (valor de input, alt de img, titulo) quebrando
/// por palavras e decodificando entidades.
fn emit_text_words(lay: &mut Layout, raw: &[u8]) {
    let mut i = 0usize;
    while i < raw.len() {
        while i < raw.len() && (raw[i] == b' ' || raw[i] == b'\t' || raw[i] == b'\n' || raw[i] == b'\r') {
            lay.pending_space = true;
            i += 1;
        }
        let start = i;
        while i < raw.len() && raw[i] != b' ' && raw[i] != b'\t' && raw[i] != b'\n' && raw[i] != b'\r' {
            i += 1;
        }
        if i > start {
            let mut word = [0u8; 256];
            let wn = decode_word(&raw[start..i], &mut word);
            if wn > 0 {
                lay.emit_word(&word[..wn]);
            }
        }
    }
}

fn layout_html(html: &[u8], width_chars: usize) {
    unsafe {
        N_LINES = 0;
        N_SEGS = 0;
        N_LINKS = 0;
        let mut lay = Layout {
            width_chars: width_chars.max(8),
            cur_line: 0,
            cur_len: 0,
            cur_kind: 0,
            link_active: -1,
            seg_start: 0,
            seg_line: 0,
            pre: false,
            pending_space: false,
        };
        // <title> como primeira linha (titulo): paginas JS-only tem
        // quase nenhum texto fora do head, mas o titulo sempre existe.
        {
            let mut t = 0usize;
            while t + 6 < html.len() {
                if html[t] == b'<' && eq_ci(&html[t + 1..t + 6], b"title") {
                    let mut s0 = t + 6;
                    while s0 < html.len() && html[s0] != b'>' {
                        s0 += 1;
                    }
                    if s0 < html.len() {
                        s0 += 1;
                        let mut e0 = s0;
                        while e0 < html.len() && html[e0] != b'<' {
                            e0 += 1;
                        }
                        if e0 > s0 {
                            lay.cur_kind = 1;
                            emit_text_words(&mut lay, &html[s0..e0]);
                            lay.newline();
                        }
                    }
                    break;
                }
                t += 1;
            }
        }
        let mut i = 0usize;
        let mut skip_tag: [u8; 16] = [0; 16];
        let mut skip_len = 0usize;
        let mut in_head = false;
        while i < html.len() {
            if skip_len > 0 {
                // dentro de script/style/head: procura o fechamento
                if html[i] == b'<' {
                    let mut j = i + 1;
                    if j < html.len() && html[j] == b'/' {
                        j += 1;
                        let mut k = 0usize;
                        while j + k < html.len() && k < skip_len && tolower(html[j + k]) == skip_tag[k] {
                            k += 1;
                        }
                        if k == skip_len {
                            // fecha ate' '>'
                            while i < html.len() && html[i] != b'>' {
                                i += 1;
                            }
                            if i < html.len() {
                                i += 1;
                            }
                            skip_len = 0;
                            continue;
                        }
                    }
                }
                i += 1;
                continue;
            }
            if html[i] == b'<' {
                // comentario?
                if i + 3 < html.len() && &html[i..i + 4] == b"<!--" {
                    i += 4;
                    while i + 2 < html.len() && &html[i..i + 3] != b"-->" {
                        i += 1;
                    }
                    i = (i + 3).min(html.len());
                    continue;
                }
                // tag
                let mut j = i + 1;
                let closing = j < html.len() && html[j] == b'/';
                if closing {
                    j += 1;
                }
                let name_start = j;
                while j < html.len() && (html[j].is_ascii_alphanumeric()) {
                    j += 1;
                }
                let name = &html[name_start..j];
                // atributos ate' '>'
                let attr_start = j;
                let mut quote = 0u8;
                while j < html.len() {
                    let c = html[j];
                    if quote != 0 {
                        if c == quote {
                            quote = 0;
                        }
                    } else if c == b'"' || c == b'\'' {
                        quote = c;
                    } else if c == b'>' {
                        break;
                    }
                    j += 1;
                }
                let attrs = &html[attr_start..j.min(html.len())];
                // ---- semantica ----
                let lname = |n: &[u8]| -> [u8; 16] {
                    let mut o = [0u8; 16];
                    let m = n.len().min(16);
                    for x in 0..m {
                        o[x] = tolower(n[x]);
                    }
                    o
                };
                let nm = lname(name);
                let is = |s: &[u8]| eq_ci(name, s);
                if !closing && (is(b"script") || is(b"style") || is(b"title")) {
                    // title ja' virou a 1a linha no pre-scan acima
                    skip_len = name.len().min(16);
                    skip_tag[..skip_len].copy_from_slice(&nm[..skip_len]);
                } else if !closing && is(b"head") {
                    in_head = true;
                    skip_len = 4;
                    skip_tag[..4].copy_from_slice(b"head");
                } else if in_head && closing && is(b"head") {
                    in_head = false;
                }
                if is(b"pre") {
                    lay.pre = !closing;
                    lay.newline();
                } else if is(b"br") && !closing {
                    lay.newline();
                } else if is(b"li") {
                    lay.newline();
                    if !closing {
                        for c in b"- " {
                            lay.put(*c);
                        }
                    }
                } else if is(b"p")
                    || is(b"div")
                    || is(b"blockquote")
                    || is(b"section")
                    || is(b"article")
                    || is(b"header")
                    || is(b"footer")
                    || is(b"tr")
                    || is(b"ul")
                    || is(b"ol")
                    || is(b"table")
                {
                    lay.newline();
                    if closing {
                        lay.newline();
                    }
                } else if name.len() == 2 && nm[0] == b'h' && nm[1] >= b'1' && nm[1] <= b'6' {
                    lay.newline();
                    if !closing {
                        lay.cur_kind = 1;
                    } else {
                        lay.newline();
                    }
                } else if is(b"a") {
                    if closing {
                        lay.seg_end();
                    } else {
                        // href=
                        let mut href: Option<(usize, usize)> = None;
                        let mut a = 0usize;
                        while a + 4 <= attrs.len() {
                            if eq_ci(&attrs[a..a + 4], b"href") {
                                let mut k = a + 4;
                                while k < attrs.len() && (attrs[k] == b' ' || attrs[k] == b'\t' || attrs[k] == b'=') {
                                    k += 1;
                                }
                                if k < attrs.len() {
                                    if attrs[k] == b'"' || attrs[k] == b'\'' {
                                        let q = attrs[k];
                                        let s0 = k + 1;
                                        let mut e0 = s0;
                                        while e0 < attrs.len() && attrs[e0] != q {
                                            e0 += 1;
                                        }
                                        href = Some((s0, e0));
                                    } else {
                                        let s0 = k;
                                        let mut e0 = s0;
                                        while e0 < attrs.len() && attrs[e0] != b' ' && attrs[e0] != b'\t' && attrs[e0] != b'>' {
                                            e0 += 1;
                                        }
                                        href = Some((s0, e0));
                                    }
                                }
                                break;
                            }
                            a += 1;
                        }
                        if let Some((s0, e0)) = href {
                            let id = reg_link(&attrs[s0..e0]);
                            if id >= 0 {
                                lay.link_active = id;
                                lay.seg_start = lay.cur_len;
                                lay.seg_line = lay.cur_line;
                            }
                        }
                    }
                } else if is(b"input") && !closing {
                    // rotulo visivel do controle: value (botoes) ou placeholder
                    let label = attr_val(attrs, b"value").or_else(|| attr_val(attrs, b"placeholder"));
                    if let Some(v) = label {
                        if !v.is_empty() {
                            emit_text_words(&mut lay, v);
                            lay.newline();
                        }
                    }
                } else if is(b"textarea") && !closing {
                    if let Some(v) = attr_val(attrs, b"placeholder") {
                        if !v.is_empty() {
                            emit_text_words(&mut lay, v);
                        }
                    }
                } else if is(b"img") && !closing {
                    match attr_val(attrs, b"alt") {
                        Some(v) if !v.is_empty() => {
                            lay.emit_char(b'[');
                            emit_text_words(&mut lay, v);
                            lay.emit_char(b']');
                        }
                        _ => {
                            for c in b"[IMG]" {
                                lay.emit_char(*c);
                            }
                        }
                    }
                } else if is(b"hr") && !closing {
                    lay.newline();
                }
                i = if j < html.len() { j + 1 } else { j };
                continue;
            }
            // texto
            if lay.pre {
                let c = html[i];
                if c == b'\n' {
                    lay.newline();
                } else if c == b'\t' {
                    lay.put(b' ');
                } else if c >= 32 && c < 127 {
                    lay.put(c);
                }
                i += 1;
                continue;
            }
            // palavra (ate' espaco ou '<')
            let start = i;
            while i < html.len() && html[i] != b'<' && html[i] != b' ' && html[i] != b'\t' && html[i] != b'\n' && html[i] != b'\r' {
                i += 1;
            }
            if i > start {
                // decodifica entidades dentro da palavra via buffer temp
                let mut word = [0u8; 256];
                let mut wn = 0usize;
                let mut k = start;
                while k < i {
                    let c = html[k];
                    if c == b'&' {
                        let mut e = k + 1;
                        while e < i && e - k < 8 && html[e] != b';' {
                            e += 1;
                        }
                        if e < i && html[e] == b';' {
                            let ent = &html[k + 1..e];
                            let rep: u8 = if eq_ci(ent, b"amp") {
                                b'&'
                            } else if eq_ci(ent, b"lt") {
                                b'<'
                            } else if eq_ci(ent, b"gt") {
                                b'>'
                            } else if eq_ci(ent, b"quot") {
                                b'"'
                            } else if eq_ci(ent, b"nbsp") {
                                b' '
                            } else if ent.first() == Some(&b'#') {
                                let mut v: u32 = 0;
                                let mut okd = ent.len() > 1;
                                for &dc in &ent[1..] {
                                    if dc.is_ascii_digit() {
                                        v = v * 10 + (dc - b'0') as u32;
                                    } else {
                                        okd = false;
                                    }
                                }
                                if okd && v >= 32 && v < 127 {
                                    v as u8
                                } else {
                                    b'?'
                                }
                            } else {
                                b'?'
                            };
                            if wn < word.len() {
                                word[wn] = rep;
                                wn += 1;
                            }
                            k = e + 1;
                            continue;
                        }
                    }
                    let cc = if c >= 32 && c < 127 { c } else { b'?' };
                    if wn < word.len() {
                        word[wn] = cc;
                        wn += 1;
                    }
                    k += 1;
                }
                if wn > 0 {
                    lay.emit_word(&word[..wn]);
                }
            }
            // espacos viram pending_space (colapsa)
            while i < html.len() && (html[i] == b' ' || html[i] == b'\t' || html[i] == b'\n' || html[i] == b'\r') {
                lay.pending_space = true;
                i += 1;
            }
        }
        // JS (Kataan) pode ter alterado elementos do DOM: mostra o
        // valor atual dos que foram modificados (id: texto).
        unsafe {
            let mut any = false;
            for e in 0..DOM_USED {
                if DOM_DIRTY[e] {
                    any = true;
                    break;
                }
            }
            if any {
                lay.cur_kind = 1;
                lay.newline();
                for e in 0..DOM_USED {
                    if !DOM_DIRTY[e] {
                        continue;
                    }
                    lay.emit_char(b'[');
                    lay.emit_char(b'j');
                    lay.emit_char(b's');
                    lay.emit_char(b']');
                    lay.emit_char(b' ');
                    let idl = DOM_IDL[e].min(48);
                    let id = &DOM_ID[e][..idl];
                    let mut q = alloc::vec::Vec::new();
                    q.extend_from_slice(id);
                    q.extend_from_slice(b": ");
                    let tl = DOM_TXTL[e].min(255);
                    q.extend_from_slice(&DOM_TXT[e][..tl]);
                    emit_text_words(&mut lay, &q);
                    lay.newline();
                }
            }
        }
        lay.seg_end();
        lay.flush_line();
        N_LINES = lay.cur_line.min(MAX_LINES);
    }
}

// ---------- HTTP ----------
struct FetchOk {
    status: u16,
}

/// Busca a URL (segue redirects). Enche PAGE (corpo sem headers,
/// dechunkado se preciso). Retorna Some(status) ou None (erro rede).
unsafe fn http_fetch(url: &Url, out_status: &mut [u8; 256]) -> Option<u16> {
    unsafe {
        let ip = dns_resolve(url.host_str());
        if ip == 0 {
            return None;
        }
        let fd = sc(110, 1, 0, 0, 0, 0, 0);
        if fd < 0 {
            return None;
        }
        let addr = SockAddr { ip, port: url.port, pad: 0 };
        if sc(112, fd, &addr as *const SockAddr as i64, 6000, 0, 0, 0) != 0 {
            let _ = sc(119, fd, 0, 0, 0, 0, 0);
            return None;
        }
        // HTTPS: handshake TLS 1.2 (ECDHE-RSA-AES128GCM-SHA256)
        let mut tls_conn: Option<tls::Tls> = None;
        if url.https {
            match tls::tls_connect(fd, url.host_str(), Some(ip)) {
                Ok(t) => tls_conn = Some(t),
                Err(e) => {
                    let mut msg = [0u8; 48];
                    let mut mn = 0usize;
                    msg[mn] = b'T'; mn += 1; msg[mn] = b'L'; mn += 1; msg[mn] = b'S'; mn += 1;
                    msg[mn] = b' '; mn += 1;
                    for &c in e.as_bytes() {
                        if mn < 46 { msg[mn] = c; mn += 1; }
                    }
                    out_status[..mn].copy_from_slice(&msg[..mn]);
                    let _ = sc(119, fd, 0, 0, 0, 0, 0);
                    return None;
                }
            }
        }
        // GET
        let mut req = [0u8; 1024];
        let mut rn = 0usize;
        let put = |req: &mut [u8; 1024], rn: &mut usize, s: &[u8]| {
            for &c in s {
                if *rn < req.len() {
                    req[*rn] = c;
                    *rn += 1;
                }
            }
        };
        put(&mut req, &mut rn, b"GET ");
        put(&mut req, &mut rn, url.path_str());
        put(&mut req, &mut rn, b" HTTP/1.1\r\nHost: ");
        put(&mut req, &mut rn, url.host_str());
        if url.port != 80 {
            put(&mut req, &mut rn, b":");
            let mut tmp = [0u8; 8];
            let mut digs = [0u8; 8];
            let mut dn = 0usize;
            let mut v = url.port as u32;
            while v > 0 {
                digs[dn] = b'0' + (v % 10) as u8;
                dn += 1;
                v /= 10;
            }
            if dn == 0 {
                digs[0] = b'0';
                dn = 1;
            }
            let mut t = 0usize;
            while dn > 0 {
                dn -= 1;
                tmp[t] = digs[dn];
                t += 1;
            }
            put(&mut req, &mut rn, &tmp[..t]);
        }
        put(&mut req, &mut rn, b"\r\nUser-Agent: TrixieOS-Browser/1.0\r\nAccept: text/html,*/*\r\nAccept-Encoding: identity\r\nConnection: close\r\n\r\n");
        let send_ok = match tls_conn.as_mut() {
            Some(t) => t.send_app(&req[..rn]),
            None => {
                let mut sent = 0i64;
                while sent < rn as i64 {
                    let n = sc(113, fd, req.as_ptr().add(sent as usize) as i64, (rn - sent as usize) as i64, 0, 0, 0);
                    if n <= 0 {
                        break;
                    }
                    sent += n;
                }
                sent == rn as i64
            }
        };

        // le ate' EOF/timeout/cap
        let page = PAGE.as_mut_ptr();
        let mut total = 0usize;
        loop {
            if total >= PAGE_CAP {
                break;
            }
            let want = (PAGE_CAP - total).min(4096);
            let n = match tls_conn.as_mut() {
                Some(t) => t.recv_app(core::slice::from_raw_parts_mut(page.add(total), want)),
                None => sc(114, fd, page.add(total) as i64, want as i64, 30000, 0, 0),
            };
            if n <= 0 {
                break;
            }
            total += n as usize;
        }
        let _ = sc(119, fd, 0, 0, 0, 0, 0);

        PAGE_LEN = total;
        if total == 0 {
            return None;
        }
        // cabecalhos: fim = "\r\n\r\n" ou "\n\n" (busca linear simples)
        let raw = core::slice::from_raw_parts(page, total);
        let mut pos = total;
        let mut found = false;
        let mut i = 0usize;
        while i < total {
            if i + 3 < total && raw[i] == 0x0D && raw[i+1] == 0x0A && raw[i+2] == 0x0D && raw[i+3] == 0x0A {
                pos = i + 4;
                found = true;
                break;
            }
            if i + 1 < total && raw[i] == 0x0A && raw[i+1] == 0x0A {
                pos = i + 2;
                found = true;
                break;
            }
            i += 1;
        }
        if !found {
            PAGE_LEN = 0;
            return None;
        }
        let hend = pos;
        let status = parse_status(&raw[..hend]);
        // guarda status "NNN texto" p/ barra
        {
            let mut sn = 0usize;
            for &c in &raw[..hend.min(48)] {
                if c == b'\r' || c == b'\n' {
                    break;
                }
                out_status[sn] = c;
                sn += 1;
            }
        }
        // headers uteis (case-insensitive, varredura simples)
        let mut chunked = false;
        let mut location: [u8; 256] = [0; 256];
        let mut loc_len = 0usize;
        {
            let head = &raw[..hend];
            if contains_ci(head, b"transfer-encoding: chunked") {
                chunked = true;
            }
            if contains_ci(head, b"content-encoding: gzip") {
                // pedimos identity; se o servidor ignorou, nao ha' como
                // mostrar o corpo — erro honesto em vez de binario na tela
                let m = b" gzip nao suportado";
                out_status[..m.len()].copy_from_slice(m);
                PAGE_LEN = 0;
                return None;
            }
            if let Some(v) = header_val(head, b"Location") {
                let n = v.len().min(255);
                location[..n].copy_from_slice(&v[..n]);
                loc_len = n;
            }
        }
        let body_off = hend;
        let mut body_len = total - body_off;
        if body_len >= 2 && raw[body_off] == 0x1F && raw[body_off + 1] == 0x8B {
            let m = b" gzip nao suportado";
            out_status[..m.len()].copy_from_slice(m);
            PAGE_LEN = 0;
            return None;
        }
        if chunked {
            body_len = dechunk(body_off, body_len);
        }
        // move corpo p/ o inicio do buffer
        if body_off > 0 {
            core::ptr::copy(page.add(body_off), page, body_len);
        }
        PAGE_LEN = body_len;
        if (status == 301 || status == 302 || status == 303 || status == 307 || status == 308) && loc_len > 0 {
            // redirect: quem chama relê PAGE apos resolver? Tratamos aqui:
            // devolve status especial via out_status prefixo "REDIR:"
            out_status[..6].copy_from_slice(b"REDIR:");
            for i in 0..loc_len.min(250) {
                out_status[6 + i] = location[i];
            }
            return Some(status);
        }
        Some(status)
    }
}

fn parse_status(head: &[u8]) -> u16 {
    // "HTTP/1.1 200 OK"
    let mut i = 0usize;
    while i + 2 < head.len() && head[i] != b' ' {
        i += 1;
    }
    i += 1;
    let mut v: u16 = 0;
    let mut any = false;
    while i < head.len() && head[i].is_ascii_digit() {
        v = v * 10 + (head[i] - b'0') as u16;
        any = true;
        i += 1;
    }
    if any {
        v
    } else {
        0
    }
}
fn contains_ci(hay: &[u8], needle: &[u8]) -> bool {
    header_val(hay, needle.trim_ascii_end()).is_some() || find_ci(hay, needle)
}
fn find_ci(hay: &[u8], needle: &[u8]) -> bool {
    if needle.len() > hay.len() || needle.is_empty() {
        return false;
    }
    let mut i = 0usize;
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()].iter().zip(needle.iter()).all(|(a, b)| tolower(*a) == tolower(*b)) {
            return true;
        }
        i += 1;
    }
    false
}
fn header_val<'a>(head: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
    // procura "\nName:" case-insensitive
    let mut i = 0usize;
    while i + name.len() < head.len() {
        if head[i..i + name.len()]
            .iter()
            .zip(name.iter())
            .all(|(a, b)| tolower(*a) == tolower(*b))
            && head[i + name.len()] == b':'
        {
            let mut v = i + name.len() + 1;
            while v < head.len() && head[v] == b' ' {
                v += 1;
            }
            let mut e = v;
            while e < head.len() && head[e] != b'\r' && head[e] != b'\n' {
                e += 1;
            }
            return Some(&head[v..e]);
        }
        i += 1;
    }
    None
}
unsafe fn dechunk(off: usize, len: usize) -> usize {
    unsafe {
        let base = PAGE.as_mut_ptr().add(off);
        let mut src = 0usize;
        let mut dst = 0usize;
        while src < len {
            // linha de tamanho hex ate' CRLF
            let mut sz: usize = 0;
            let mut any = false;
            while src < len {
                let c = *base.add(src);
                if c == b'\r' || c == b'\n' {
                    break;
                }
                let d = if c >= b'0' && c <= b'9' {
                    (c - b'0') as usize
                } else if c >= b'a' && c <= b'f' {
                    (c - b'a' + 10) as usize
                } else if c >= b'A' && c <= b'F' {
                    (c - b'A' + 10) as usize
                } else {
                    break;
                };
                sz = sz * 16 + d;
                any = true;
                src += 1;
            }
            // pula ate' depois do LF (e extensoes apos ';')
            while src < len && *base.add(src) != b'\n' {
                src += 1;
            }
            if src < len {
                src += 1;
            }
            if !any || sz == 0 {
                break;
            }
            let n = sz.min(len - src);
            core::ptr::copy(base.add(src), base.add(dst), n);
            src += n;
            dst += n;
            // CRLF apos o chunk
            if src + 1 < len && *base.add(src) == b'\r' && *base.add(src + 1) == b'\n' {
                src += 2;
            }
        }
        dst
    }
}

// ---------- app ----------
const TAB_H: i32 = 30;
const TOOLBAR_H: i32 = 28;
const TOP_H: i32 = TAB_H + TOOLBAR_H;
const STATUS_H: i32 = 18;

struct Browser {
    addr: [u8; 256],
    addr_len: usize,
    addr_focus: bool,
    addr_sel: bool,
    addr_cursor: usize,
    scroll: i32,
    status: [u8; 160],
    status_len: usize,
    hist: [[u8; 256]; 12],
    hist_len: [usize; 12],
    hist_n: usize,
    hist_pos: i32,
    cur_url: [u8; 256],
    cur_len: usize,
    secure: bool,
    title: [u8; 64],
    title_len: usize,
}
impl Browser {
    fn new() -> Self {
        Browser {
            addr: [0; 256],
            addr_len: 0,
            addr_focus: false,
            addr_sel: false,
            addr_cursor: 0,
            scroll: 0,
            status: [0; 160],
            status_len: 0,
            hist: [[0; 256]; 12],
            hist_len: [0; 12],
            hist_n: 0,
            hist_pos: -1,
            cur_url: [0; 256],
            cur_len: 0,
            secure: false,
            title: [0; 64],
            title_len: 0,
        }
    }
    fn set_title(&mut self, s: &[u8]) {
        let n = s.len().min(63);
        self.title = [0; 64];
        self.title[..n].copy_from_slice(&s[..n]);
        self.title_len = n;
    }
    fn set_status(&mut self, s: &[u8]) {
        let n = s.len().min(159);
        self.status[..n].copy_from_slice(&s[..n]);
        self.status_len = n;
    }
    fn set_addr(&mut self, s: &[u8]) {
        let n = s.len().min(255);
        self.addr = [0; 256];
        self.addr[..n].copy_from_slice(&s[..n]);
        self.addr_len = n;
        self.addr_cursor = n;
        self.addr_sel = false;
    }
    /// Insere um byte na posicao do cursor.
    fn addr_insert(&mut self, c: u8) {
        if self.addr_sel {
            self.addr = [0; 256];
            self.addr_len = 0;
            self.addr_cursor = 0;
            self.addr_sel = false;
        }
        if self.addr_len >= 255 {
            return;
        }
        let i = self.addr_cursor.min(self.addr_len);
        let mut k = self.addr_len;
        while k > i {
            self.addr[k] = self.addr[k - 1];
            k -= 1;
        }
        self.addr[i] = c;
        self.addr_len += 1;
        self.addr_cursor = i + 1;
    }
    /// Apaga o byte antes do cursor (backspace) ou no cursor (delete).
    fn addr_delete(&mut self, at_cursor: bool) {
        if self.addr_sel {
            self.addr = [0; 256];
            self.addr_len = 0;
            self.addr_cursor = 0;
            self.addr_sel = false;
            return;
        }
        let i = if at_cursor {
            self.addr_cursor.min(self.addr_len)
        } else if self.addr_cursor > 0 {
            self.addr_cursor - 1
        } else {
            return;
        };
        if i >= self.addr_len {
            return;
        }
        let mut k = i;
        while k + 1 < self.addr_len {
            self.addr[k] = self.addr[k + 1];
            k += 1;
        }
        self.addr_len -= 1;
        self.addr[self.addr_len] = 0;
        self.addr_cursor = i;
    }
    fn push_hist(&mut self, u: &[u8]) {
        if self.hist_pos >= 0 && (self.hist_pos as usize) < self.hist_n {
            let cur = &self.hist[self.hist_pos as usize][..self.hist_len[self.hist_pos as usize]];
            if cur == u {
                return;
            }
        }
        // trunca forward
        let keep = if self.hist_pos < 0 { 0 } else { (self.hist_pos + 1) as usize };
        self.hist_n = keep;
        if self.hist_n >= 12 {
            // desloca fora o mais antigo
            for i in 1..12 {
                self.hist[i - 1] = self.hist[i];
                self.hist_len[i - 1] = self.hist_len[i];
            }
            self.hist_n = 11;
        }
        let n = u.len().min(255);
        self.hist[self.hist_n][..n].copy_from_slice(&u[..n]);
        self.hist_len[self.hist_n] = n;
        self.hist_n += 1;
        self.hist_pos = (self.hist_n - 1) as i32;
    }
}

/// Completa o endereco digitado: um nome de host "google.com" (sem
/// esquema, sem barra inicial, contendo '.') vira "https://google.com/".
/// URLs com esquema, caminhos absolutos e pesquisa ficam intactos.
fn complete_addr(b: &mut Browser) {
    unsafe {
        let n = b.addr_len;
        if n == 0 || n + 8 > 255 {
            return;
        }
        let s = &b.addr[..n];
        // ja' tem esquema?
        let mut has_scheme = false;
        let mut i = 0usize;
        while i + 2 < n {
            if s[i] == b':' && s[i + 1] == b'/' && s[i + 2] == b'/' {
                has_scheme = true;
                break;
            }
            i += 1;
        }
        if has_scheme || s[0] == b'/' {
            return;
        }
        // precisa parecer host: contem '.' e nao tem espacos
        let mut has_dot = false;
        let mut has_space = false;
        for &c in s {
            if c == b'.' {
                has_dot = true;
            }
            if c == b' ' {
                has_space = true;
            }
        }
        // busca (sem esquema e sem '.'): vira busca no portal padrao
        // (Google). Espacos viram '+' na query.
        if !has_dot {
            if n + 34 + 1 > 255 {
                return;
            }
            let prefix: &[u8] = b"https://www.google.com/search?q=";
            let mut t = [0u8; 256];
            for k in 0..prefix.len() {
                t[k] = prefix[k];
            }
            for k in 0..n {
                t[34 + k] = s[k];
            }
            for k in 34..34 + n {
                if t[k] == b' ' {
                    t[k] = b'+';
                }
            }
            t[34 + n] = 0;
            for k in 0..(n + 34) {
                b.addr[k] = t[k];
            }
            b.addr_len = n + 34;
            return;
        }
        if has_space {
            return;
        }
        // prepend https://
        let scheme = b"https://";
        for k in (0..n).rev() {
            b.addr[k + 8] = b.addr[k];
        }
        b.addr[..8].copy_from_slice(scheme);
        b.addr_len = n + 8;
    }
}


// ---------- JavaScript (Kataan Phase 2): DOM minimo + host functions ----------
const DOM_N: usize = 32;
static mut DOM_ID: [[u8; 48]; DOM_N] = [[0; 48]; DOM_N];
/// tags dos elementos com id (parser minimo)
static mut DOM_E_TAG: [[u8; 16]; DOM_N] = [[0; 16]; DOM_N];
/// listeners registrados: (id, tipo de evento)
static mut EL_LISTEN_N: usize = 0;
static mut EL_LISTEN_ID: [[u8; 64]; 32] = [[0; 64]; 32];
static mut EL_LISTEN_IDL: [usize; 32] = [0; 32];
static mut EL_LISTEN_EV: [[u8; 32]; 32] = [[0; 32]; 32];
static mut EL_LISTEN_EVL: [usize; 32] = [0; 32];
static mut DOM_IDL: [usize; DOM_N] = [0; DOM_N];
static mut DOM_TXT: [[u8; 256]; DOM_N] = [[0; 256]; DOM_N];
static mut DOM_TXTL: [usize; DOM_N] = [0; DOM_N];
static mut DOM_USED: usize = 0;
static mut DOM_DIRTY: [bool; DOM_N] = [false; DOM_N];
/// bits brutos do prototipo de elemento (NanBox e' transparente sobre u64)
static mut ELEM_PROTO_BITS: u64 = 0;

unsafe fn dom_slot(id: &[u8]) -> usize {
    unsafe {
        for i in 0..DOM_USED {
            if DOM_IDL[i] == id.len() && DOM_ID[i][..id.len()] == id[..] {
                return i;
            }
        }
        if DOM_USED >= DOM_N {
            return DOM_N - 1;
        }
        let i = DOM_USED;
        DOM_USED += 1;
        let n = id.len().min(48);
        DOM_ID[i][..n].copy_from_slice(&id[..n]);
        DOM_IDL[i] = n;
        DOM_TXT[i] = [0; 256];
        DOM_TXTL[i] = 0;
        i
    }
}
/// Registra (id, evento). No-op se ja existir.
unsafe fn el_listener_add(id: &[u8], ev: &[u8]) {
    unsafe {
        for i in 0..EL_LISTEN_N {
            if EL_LISTEN_IDL[i] == id.len() && EL_LISTEN_ID[i][..id.len()] == id[..id.len()] && EL_LISTEN_EVL[i] == ev.len() && EL_LISTEN_EV[i][..ev.len()] == ev[..ev.len()] {
                return;
            }
        }
        if EL_LISTEN_N >= 32 {
            return;
        }
        let n = id.len().min(64);
        EL_LISTEN_ID[EL_LISTEN_N][..n].copy_from_slice(&id[..n]);
        EL_LISTEN_IDL[EL_LISTEN_N] = n;
        let m = ev.len().min(32);
        EL_LISTEN_EV[EL_LISTEN_N][..m].copy_from_slice(&ev[..m]);
        EL_LISTEN_EVL[EL_LISTEN_N] = m;
        EL_LISTEN_N += 1;
    }
}

unsafe fn dom_set_tag(id: &[u8], tag: &[u8]) {
    unsafe {
        let i = dom_slot(id);
        let n = tag.len().min(16);
        DOM_E_TAG[i][..n].copy_from_slice(&tag[..n]);
    }
}

unsafe fn dom_set_text(id: &[u8], txt: &[u8]) {
    unsafe {
        let i = dom_slot(id);
        let n = txt.len().min(255);
        DOM_TXT[i][..n].copy_from_slice(&txt[..n]);
        DOM_TXTL[i] = n;
    }
}
unsafe fn dom_js_set_text(id: &[u8], txt: &[u8]) {
    unsafe {
        dom_set_text(id, txt);
        let i = dom_slot(id);
        DOM_DIRTY[i] = true;
    }
}
unsafe fn dom_get_text(id: &[u8]) -> (usize, usize) {
    unsafe {
        let i = dom_slot(id);
        (i, DOM_TXTL[i])
    }
}
/// Pre-scan: elementos com id="..." ganham entrada no DOM com seu texto
unsafe fn dom_scan(html: &[u8]) {
    unsafe {
        DOM_USED = 0;
        DOM_DIRTY = [false; DOM_N];
        let mut i = 0usize;
        while i + 4 < html.len() {
            // procura id="..." ou id='...'
            if html[i] == b'i' && html[i + 1] == b'd' {
                let mut j = i + 2;
                while j < html.len() && (html[j] == b' ' || html[j] == b'\t') {
                    j += 1;
                }
                if j < html.len() && html[j] == b'=' {
                    j += 1;
                    while j < html.len() && (html[j] == b' ' || html[j] == b'\t') {
                        j += 1;
                    }
                    if j < html.len() && (html[j] == b'"' || html[j] == b'\'') {
                        let q = html[j];
                        j += 1;
                        let s = j;
                        while j < html.len() && html[j] != q && html[j] != b'>' {
                            j += 1;
                        }
                        if j < html.len() && j > s {
                            let id = &html[s..j];
                            // tag name (parser minimo)
                            let mut r = 0usize;
                            for k in 0..i {
                                if html[k] == b'<' {
                                    r = k;
                                }
                            }
                            let mut t = r + 1;
                            while t < i && html[t] != b' ' && html[t] != b'>' && html[t] != b'/' {
                                t += 1;
                            }
                            let tag = &html[r + 1..t];
                            dom_set_tag(id, tag);
                            // texto: do '>' que fecha a tag ate' proximo '<'
                            let mut k = j;
                            while k < html.len() && html[k] != b'>' {
                                k += 1;
                            }
                            if k < html.len() {
                                k += 1;
                                let ts = k;
                                while k < html.len() && html[k] != b'<' {
                                    k += 1;
                                }
                                if k > ts {
                                    dom_set_text(id, &html[ts..k]);
                                }
                            }
                            i = j;
                        }
                    }
                }
            }
            i += 1;
        }
    }
}

/// Extrai corpos de <script> inline (ignora src=) para um buffer.
unsafe fn extract_scripts(html: &[u8], out: &mut [u8]) -> usize {
    unsafe {
        let mut n = 0usize;
        let mut i = 0usize;
        while i + 7 < html.len() {
            if html[i] == b'<' && eq_ci(&html[i + 1..(i + 7).min(html.len())], b"script") {
                // encontra o '>' da tag de abertura
                let mut j = i + 7;
                while j < html.len() && html[j] != b'>' {
                    j += 1;
                }
                if j >= html.len() {
                    break;
                }
                let tag = &html[i..=j];
                // scripte externo (src=) nao tem corpo executavel
                let external = find_ci(tag, b"src=");
                // conteudo ate' </script>
                let mut k = j + 1;
                let mut close = html.len();
                while k + 8 < html.len() {
                    if html[k] == b'<' && html[k + 1] == b'/' && eq_ci(&html[k + 2..k + 8], b"script") {
                        close = k;
                        break;
                    }
                    k += 1;
                }
                if !external && close > j + 1 && close < html.len() {
                    // so executa se o </script> foi realmente encontrado;
                    // script ate' o fim do buffer esta' truncado pelo download
                    let body = &html[j + 1..close];
                    // so executa script que caiba INTEIRO no buffer:
                    // codigo truncado causa erro de parse confuso.
                    if body.len() + 1 <= out.len() - n {
                        out[n..n + body.len()].copy_from_slice(body);
                        n += body.len();
                        out[n] = b'\n';
                        n += 1;
                    }
                }
                i = if close < html.len() { close + 8 } else { html.len() };
                continue;
            }
            i += 1;
        }
        n
    }
}

/// Registra console.log, document.getElementById e funcoes de DOM no Interp.
unsafe fn js_setup(js: &mut Interp) {
    unsafe {
        // console.log / log
        let logfn = js.register_fn("__trixie_log", 1, |ctx: &mut Ctx<'_>, _this, args| {
            let mut line = [0u8; 512];
            let mut ln = 0usize;
            for (ix, a) in args.iter().enumerate() {
                if ix > 0 && ln < 511 {
                    line[ln] = b' ';
                    ln += 1;
                }
                match ctx.to_string(*a) {
                    Ok(s) => {
                        for &c in s.as_bytes() {
                            if ln < 511 {
                                line[ln] = c;
                                ln += 1;
                            }
                        }
                    }
                    Err(_) => {}
                }
            }
            if ln > 0 {
                let mut d = Line::new();
                d.s(b"[JS] ");
                d.s(&line[..ln]);
                d.emit();
            }
            Ok(ctx.undefined())
        });
        let console_h = js.realm_mut().new_object();
        let console = NanBox::handle(console_h.to_raw());
        js.realm_mut().set_property(console_h, "log", logfn);
        js.declare_global("console", console);
        js.declare_global("log", logfn);

        // getter/setter de textContent/innerHTML (leitura de __eid no this)
        let getter = js.register_fn("__dom_get", 0, |ctx: &mut Ctx<'_>, this, _args| {
            let idv = ctx.get(this, "__eid").unwrap_or_else(|_| ctx.undefined());
            let id = ctx.to_string(idv).unwrap_or_default();
            let (i, len) = dom_get_text(id.as_bytes());
            let _ = i;
            Ok(ctx.string(core::str::from_utf8(&DOM_TXT[dom_slot(id.as_bytes())][..len]).unwrap_or("")))
        });
        let setter = js.register_fn("__dom_set", 1, |ctx: &mut Ctx<'_>, this, args| {
            let idv = ctx.get(this, "__eid").unwrap_or_else(|_| ctx.undefined());
            let id = ctx.to_string(idv).unwrap_or_default();
            let val = if args.is_empty() {
                alloc::string::String::new()
            } else {
                ctx.to_string(args[0]).unwrap_or_default()
            };
            dom_js_set_text(id.as_bytes(), val.as_bytes());
            Ok(ctx.undefined())
        });
        // prototipo de elemento com os accessors
        let proto_h = js.realm_mut().new_object();
        let proto = NanBox::handle(proto_h.to_raw());
        js.realm_mut().define_accessor(proto_h, "textContent", getter, setter);
        js.realm_mut().define_accessor(proto_h, "innerHTML", getter, setter);
        // addEventListener real: registra (id, tipo) para o elemento
        let addl = js.register_fn("__el_add_listener", 2, |ctx: &mut Ctx<'_>, this, args| {
            // id do elemento (this.__eid)
            let id = {
                let idv = ctx.get(this, "__eid").unwrap_or_else(|_| ctx.undefined());
                let mut id = ctx.to_string(idv).unwrap_or_default();
                if id.starts_with('#') {
                    id = alloc::string::String::from(&id[1..]);
                }
                id
            };
            let ev = if args.len() >= 1 {
                ctx.to_string(args[0]).unwrap_or_default()
            } else {
                alloc::string::String::new()
            };
            el_listener_add(id.as_bytes(), ev.as_bytes());
            Ok(ctx.undefined())
        });
        js.realm_mut().set_property(proto_h, "addEventListener", addl);
        ELEM_PROTO_BITS = proto.to_bits();

        // document.getElementById
        let getel = js.register_fn("__get_el", 1, |ctx: &mut Ctx<'_>, _this, args| {
            let mut id = if args.is_empty() {
                alloc::string::String::new()
            } else {
                ctx.to_string(args[0]).unwrap_or_default()
            };
            // querySelector("#id") e getElementById("id"): strip do '#'
            if id.starts_with('#') {
                id = alloc::string::String::from(&id[1..]);
            }
            let obj = ctx.new_object();
            let eid = ctx.string(&id);
            ctx.set(obj, "__eid", eid);
            // proto real (via [[Set]]), para que os accessors de
            // textContent/innerHTML sejam encontrados na cadeia
            let p = NanBox::from_bits(ELEM_PROTO_BITS);
            let _ = ctx.set_property(obj, "__proto__", p);
            // NAO cria propriedades own: deixamos os accessors do proto
            // lidarem com leitura/escrita de textContent/innerHTML.
            Ok(obj)
        });
        js.declare_global("__get_el", getel);
        // document.getElementById / querySelector / addEventListener
        let doc_h = js.realm_mut().new_object();
        let document = NanBox::handle(doc_h.to_raw());
        js.realm_mut().set_property(doc_h, "getElementById", getel);
        js.realm_mut().set_property(doc_h, "querySelector", getel);
        js.realm_mut().set_property(doc_h, "addEventListener", addl);
        js.declare_global("document", document);
        // window global: location = HOME_URL, document
        let home_str = core::str::from_utf8(HOME_URL).unwrap_or("");
        let win_h = js.realm_mut().new_object();
        let loc_h = js.realm_mut().new_string(home_str);
        let loc_nan = NanBox::handle(loc_h.to_raw());
        js.realm_mut().set_property(win_h, "location", loc_nan);
        let doc_nan = NanBox::handle(doc_h.to_raw());
        js.realm_mut().set_property(win_h, "document", doc_nan);
        let win = NanBox::handle(win_h.to_raw());
        js.declare_global("window", win);
        let settext = js.register_fn("setText", 2, |ctx: &mut Ctx<'_>, _t, args| {
            if args.len() >= 2 {
                let id = ctx.to_string(args[0]).unwrap_or_default();
                let v = ctx.to_string(args[1]).unwrap_or_default();
                dom_js_set_text(id.as_bytes(), v.as_bytes());
            }
            Ok(ctx.undefined())
        });
        js.declare_global("setText", settext);
    }
}

/// Executa os <script> inline da pagina apos o fetch.
unsafe fn js_run_scripts(js: &mut Interp, html: &[u8]) {
    unsafe {
        dom_scan(html);
        static mut SCRIPT_BUF: [u8; 65536] = [0; 65536];
        let n = extract_scripts(html, &mut SCRIPT_BUF);
        if n == 0 {
            return;
        }
        let src = core::str::from_utf8(&SCRIPT_BUF[..n]);
        let src = match src {
            Ok(s) => s,
            Err(_) => return,
        };
        match Parser::parse_program(src) {
            Ok(program) => match js.run(&program) {
                Ok(_) => {
                    let mut d = Line::new();
                    d.s(b"[KLOG] BROWSER JS executado (");
                    d.dec(n as u64);
                    d.s(b" bytes)");
                    d.emit();
                }
                Err(e) => {
                    let mut d = Line::new();
                    d.s(b"[KLOG] BROWSER JS erro: ");
                    d.s(alloc::format!("{:?}", e).as_bytes());
                    d.emit();
                }
            },
            Err(e) => {
                let mut d = Line::new();
                d.s(b"[KLOG] BROWSER JS parse erro: ");
                d.s(alloc::format!("{:?}", e).as_bytes());
                d.emit();
            }
        }
    }
}

// ---------- cache de navegacao em disco (/usuario/trixie/cache) ----------
const CACHE_N: usize = 8;
static mut CACHE_SLOT: usize = 0;

/// Procura a URL no index.txt e devolve o slot (0..CACHE_N) ou -1.
unsafe fn cache_lookup(url: &[u8]) -> i32 {
    unsafe {
        let mut idx = [0u8; 2048];
        let n = vfs_read(b"/usuario/trixie/cache/index.txt\0", &mut idx);
        if n <= 0 {
            return -1;
        }
        let mut pos = 0usize;
        while pos < n as usize {
            let mut e = pos;
            while e < n as usize && idx[e] != b'\n' {
                e += 1;
            }
            // linha: "N URL"
            let mut k = pos;
            while k < e && idx[k] >= b'0' && idx[k] <= b'9' {
                k += 1;
            }
            if k > pos && k < e && idx[k] == b' ' {
                let slot = idx[pos] - b'0';
                let u = &idx[k + 1..e];
                if slot < CACHE_N as u8 && u == url {
                    return slot as i32;
                }
            }
            pos = if e < n as usize { e + 1 } else { e };
        }
        -1
    }
}

/// Salva a pagina atual no cache em disco e atualiza o index.
unsafe fn cache_save(url: &[u8], html: &[u8]) {
    unsafe {
        if html.is_empty() || html.len() > PAGE_CAP {
            return;
        }
        let slot = CACHE_SLOT;
        CACHE_SLOT = (CACHE_SLOT + 1) % CACHE_N;
        let mut path = [0u8; 64];
        let plen = {
            let pre = b"/usuario/trixie/cache/p";
            path[..pre.len()].copy_from_slice(pre);
            path[pre.len()] = b'0' + slot as u8;
            path[pre.len() + 1] = b'.';
            path[pre.len() + 2] = b'h';
            path[pre.len() + 3] = b't';
            path[pre.len() + 4] = b'm';
            path[pre.len() + 5] = 0;
            pre.len() + 5
        };
        let _ = vfs_write(&path[..plen], html);

        // reescreve o indice: remove o slot antigo, acrescenta o novo
        let mut idx = [0u8; 2048];
        let n = vfs_read(b"/usuario/trixie/cache/index.txt\0", &mut idx).max(0) as usize;
        let mut out = [0u8; 2048];
        let mut on = 0usize;
        let mut pos = 0usize;
        while pos < n {
            let mut e = pos;
            while e < n && idx[e] != b'\n' { e += 1; }
            let keep = !(idx[pos] >= b'0' && idx[pos] <= b'9' && idx[pos] - b'0' == slot as u8);
            if keep && e > pos && on + (e - pos) + 2 < out.len() {
                out[on..on + (e - pos)].copy_from_slice(&idx[pos..e]);
                out[on + (e - pos)] = b'\n';
                on += (e - pos) + 1;
            }
            pos = if e < n { e + 1 } else { e };
        }
        let pre = b"/usuario/trixie/cache/index.txt\0";
        if on + 32 < out.len() {
            out[on] = b'0' + slot as u8;
            out[on + 1] = b' ';
            let ul = url.len().min(200);
            out[on + 2..on + 2 + ul].copy_from_slice(&url[..ul]);
            out[on + 2 + ul] = b'\n';
            on += 2 + ul + 1;
        }
        let _ = vfs_write(&pre[..pre.len() - 1], &out[..on]);
    }
}

/// Carrega uma pagina do cache para PAGE. Devolve true se achou.
unsafe fn cache_load(slot: i32) -> bool {
    unsafe {
        if slot < 0 || slot >= CACHE_N as i32 {
            return false;
        }
        let mut path = [0u8; 64];
        let pre = b"/usuario/trixie/cache/p";
        path[..pre.len()].copy_from_slice(pre);
        path[pre.len()] = b'0' + slot as u8;
        path[pre.len()+1] = b'.';
        path[pre.len()+2] = b'h';
        path[pre.len()+3] = b't';
        path[pre.len()+4] = b'm';
        path[pre.len()+5] = 0;
        let n = vfs_read(&path[..pre.len()+5], &mut PAGE);
        if n > 0 {
            PAGE_LEN = n as usize;
            return true;
        }
        false
    }
}

/// Extrai o <title> do HTML para a aba.
fn extract_title(html: &[u8]) -> &[u8] {
    let mut t = 0usize;
    while t + 6 < html.len() {
        if html[t] == b'<' && eq_ci(&html[t + 1..t + 6], b"title") {
            let mut s0 = t + 6;
            while s0 < html.len() && html[s0] != b'>' { s0 += 1; }
            if s0 < html.len() {
                s0 += 1;
                let mut e0 = s0;
                while e0 < html.len() && html[e0] != b'<' { e0 += 1; }
                if e0 > s0 {
                    let n = (e0 - s0).min(63);
                    return &html[s0..s0 + n];
                }
            }
            break;
        }
        t += 1;
    }
    b""
}

unsafe fn navigate(b: &mut Browser, js: &mut Interp, input: &[u8], from_hist: bool) {
    unsafe {
        let base_url = parse_url(&b.cur_url[..b.cur_len], None);
        let mut url = match parse_url(input, base_url.as_ref()) {
            Some(u) => u,
            None => {
                b.set_status(b"URL invalida");
                return;
            }
        };
        b.secure = url.https;
        let mut full = [0u8; 256];
        let fl = url_to_string(&url, &mut full);
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] BROWSER nav ");
            ln.s(&full[..fl]);
            ln.emit();
        }
        b.set_status(b"Carregando...");
        b.set_addr(&full[..fl]);
        // segue redirects (ate' 5)
        let mut status_buf = [0u8; 256];
        let mut final_status: Option<u16> = None;
        for _hop in 0..5 {
            status_buf = [0; 256];
            match http_fetch(&url, &mut status_buf) {
                Some(st) => {
                    final_status = Some(st);
                    if st == 301 || st == 302 || st == 303 || st == 307 || st == 308 {
                        // Location em status_buf apos "REDIR:"
                        let loc = &status_buf[6..];
                        let loc_len = loc.iter().position(|&c| c == 0).unwrap_or(loc.len());
                        let loc = &loc[..loc_len];
                        // o PAGE foi consumido; resolve relativo/novo fetch
                        let bodyless = Url::new();
                        let _ = bodyless;
                        match parse_url(loc, Some(&url)) {
                            Some(nu) => {
                                url = nu;
                                continue;
                            }
                            None => {
                                b.set_status(b"redirect invalido");
                                return;
                            }
                        }
                    }
                    break;
                }
                None => {
                    final_status = None;
                    break;
                }
            }
        }
        match final_status {
            Some(st) => {
                let fl2 = url_to_string(&url, &mut full);
                b.cur_url[..fl2].copy_from_slice(&full[..fl2]);
                b.cur_len = fl2;
                if !from_hist {
                    b.push_hist(&full[..fl2]);
                }
                b.set_addr(&full[..fl2]);
                b.scroll = 0;
                // status: "200 OK http://..."
                let stlen = status_buf.iter().position(|&c| c == 0).unwrap_or(status_buf.len());
                let mut msg = [0u8; 160];
                let mut mn = 0usize;
                let put = |msg: &mut [u8; 160], mn: &mut usize, s: &[u8]| {
                    for &c in s {
                        if *mn < 159 {
                            msg[*mn] = c;
                            *mn += 1;
                        }
                    }
                };
                put(&mut msg, &mut mn, &status_buf[..stlen.min(24)]);
                put(&mut msg, &mut mn, if url.https { b" TLS " } else { b" " });
                put(&mut msg, &mut mn, &full[..fl2.min(96)]);
                b.set_status(&msg[..mn]);
                {
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] BROWSER ok status=");
                    ln.dec(st as u64);
                    ln.s(b" bytes=");
                    ln.dec(PAGE_LEN as u64);
                    ln.emit();
                }
                // grava no cache de navegacao do usuario
                if PAGE_LEN > 0 {
                    let plen = PAGE_LEN;
                    let mut u = [0u8; 256];
                    let ul = url_to_string(&url, &mut u);
                    cache_save(&u[..ul], &PAGE[..plen]);
                }
                // titulo da aba a partir do <title> da pagina
                if PAGE_LEN > 0 {
                    let t = extract_title(&PAGE[..PAGE_LEN]);
                    if !t.is_empty() {
                        b.set_title(t);
                    }
                }
                // Phase 2: executa <script> inline apos o fetch
                if PAGE_LEN > 0 {
                    unsafe {
                        let plen = PAGE_LEN;
                        js_run_scripts(js, &PAGE[..plen]);
                    }
                }
            }
            None => {
                // motivo detalhado no serial (TLS ... / vazio = DNS/conn)
                let mut d = Line::new();
                d.s(b"[KLOG] BROWSER erro de rede na navegacao motivo=");
                let stlen = status_buf.iter().position(|&c| c == 0).unwrap_or(status_buf.len());
                d.s(&status_buf[..stlen]);
                d.emit();
                // tenta o cache de navegacao (modo offline, como o Windows).
                // cur_url so' e' gravada no sucesso: usa a URL resolvida aqui.
                let mut u = [0u8; 256];
                let ul = url_to_string(&url, &mut u);
                let slot = cache_lookup(&u[..ul]);
                if slot >= 0 && cache_load(slot) {
                    b.set_status(b"Modo offline: pagina do cache");
                    {
                        let mut d = Line::new();
                        d.s(b"[KLOG] BROWSER cache hit slot=");
                        d.dec(slot as u64);
                        d.emit();
                    }
                    let t = extract_title(&PAGE[..PAGE_LEN]);
                    if !t.is_empty() {
                        b.set_title(t);
                    }
                } else {
                    b.set_status(b"Erro: DNS/conexao falhou (host fora do ar?)");
                    // Nao renderiza pagina vazia: zera PAGE_LEN e sai do
                    // navigate para evitar acesso fora dos limites no layout.
                    unsafe { PAGE_LEN = 0; }
                }
                return;
            }
        }
    }
}

unsafe fn relayout(b: &Browser, w: i32) {
    unsafe {
        let _ = b;
        if PAGE_LEN == 0 {
            // sem conteudo: nao chama layout (evita slice vazio e
            // possivel panic no parser de HTML)
            N_LINES = 0;
            return;
        }
        let content_w = (w - 16).max(64);
        let html = &PAGE[..PAGE_LEN];
        layout_html(html, (content_w / 8) as usize);
    }
}

/// Assinatura do estado visivel: o loop so' redesenha/apresenta quando
/// ela muda. Redesenhar a janela inteira a cada 30ms deixava o
/// compositor ler o winbuf no meio do desenho (frame rasgado:
/// toolbar sem barra de status) e acordava o servidor sem parar.
fn draw_sig(b: &Browser, w: i32, h: i32, mx: i32, my: i32) -> u64 {
    let mut s: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut mix = |v: u64| {
        s ^= v.wrapping_add(0x9E37_79B9_7F4A_7C15);
        s = s.rotate_left(27).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    };
    mix(w as u32 as u64);
    mix(h as u32 as u64);
    mix(mx as u32 as u64);
    mix(my as u32 as u64);
    mix(b.scroll as u32 as u64);
    mix(if b.addr_focus { 1 } else { 0 });
    mix(if b.addr_sel { 1 } else { 0 });
    mix(b.addr_cursor as u64);
    mix(if b.secure { 1 } else { 0 });
    mix(b.hist_pos as u32 as u64);
    unsafe {
        mix(PAGE_LEN as u64);
        mix(N_LINES as u64);
    }
    for i in 0..b.addr_len {
        mix(b.addr[i] as u64 + 1);
    }
    mix(0xFFFF);
    for i in 0..b.status_len {
        mix(b.status[i] as u64 + 1);
    }
    s
}

unsafe fn draw(b: &Browser, desk: &mut FxSurface, w: i32, h: i32, mx: i32, my: i32) {
    unsafe {
        // fundo geral (area da pagina)
        trixie_irongfx::fx_fill(desk, 0, 0, w, h, 0xE8EBEF);
        // ---- barra de abas (visual) ----
        trixie_irongfx::fx_fill(desk, 0, 0, w, TAB_H, 0xE8E8E8);
        // aba ativa (pill arredondada)
        let tab_w = (w - 20).min(260);
        trixie_irongfx::fx_fill_rounded(desk, 6, 3, tab_w, TAB_H - 3, 7, 0xFFFFFF);
        // acento azul no topo da aba (estilo Firefox)
        trixie_irongfx::fx_fill(desk, 6, 3, tab_w, 2, 0x1C75FF);
        trixie_irongfx::fx_fill(desk, 6, TAB_H - 2, tab_w, 2, 0x1C75FF);
        // icone da aba (glomerulo)
        trixie_irongfx::fx_fill_rounded(desk, 12, 10, 12, 12, 3, 0xE8EDF3);
        trixie_irongfx::fx_fill(desk, 15, 13, 6, 6, 0x111111);
        // titulo da aba (do <title> da pagina)
        {
            let src: &[u8] = if b.title_len > 0 { &b.title[..b.title_len] } else { b"Nova aba" };
            let mut t = [0u8; 64];
            let tn = src.len().min(63);
            t[..tn].copy_from_slice(&src[..tn]);
            t[tn] = 0;
            if tn <= 10 {
                trixie_irongfx::fx_text_scaled(desk, 28, 4, t.as_ptr(), 0x111111, 0xFFFFFF, 2);
            } else {
                let t2 = &t[..20.min(tn)];
                trixie_irongfx::fx_text(desk, 28, 10, t2.as_ptr(), 0x111111, 0xFFFFFF);
            }
        }
        // botao + (nova aba) decorativo
        trixie_irongfx::fx_text(desk, tab_w - 4, 10, b"+ ".as_ptr(), 0x6B7280, 0xFFFFFF);
        // ---- toolbar ----
        trixie_irongfx::fx_fill(desk, 0, TAB_H, w, TOOLBAR_H, 0xF0F0F0);
        trixie_irongfx::fx_fill(desk, 0, TAB_H + TOOLBAR_H - 1, w, 1, 0xCFD4DC);
        // botoes-icone: voltar, avancar, reload, inicio
        let mut bx = 6;
        for ic in 0..5 {
            let hov = mx >= bx && mx < bx + 26 && my >= TAB_H + 2 && my < TAB_H + 26;
            if hov {
                // hover com alpha: tom neutro suave sobre a toolbar
                trixie_irongfx::fx_fill_rounded_a(desk, bx, TAB_H + 3, 26, 20, 5, 0x5A6B80, 30);
            }
            let fg = if ic == 1 && b.hist_pos + 1 >= b.hist_n as i32 { 0x6B7280 } else { 0x111111 };
            match ic {
                0 => {
                    // chevron esquerda (vetorial)
                    trixie_irongfx::fx_line(desk, bx + 17, TAB_H + 8, bx + 10, TAB_H + 13, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 10, TAB_H + 13, bx + 17, TAB_H + 18, 2, fg);
                }
                1 => {
                    trixie_irongfx::fx_line(desk, bx + 9, TAB_H + 8, bx + 16, TAB_H + 13, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 16, TAB_H + 13, bx + 9, TAB_H + 18, 2, fg);
                }
                2 => {
                    // recarregar: arco de 3/4 (AA) + ponta de seta
                    trixie_irongfx::fx_arc_q(desk, bx + 13, TAB_H + 12, 6, 2, 0b1110, fg);
                    trixie_irongfx::fx_line(desk, bx + 13, TAB_H + 4, bx + 19, TAB_H + 6, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 19, TAB_H + 6, bx + 14, TAB_H + 8, 2, fg);
                }
                3 => {
                    // casa: telhado + contorno do corpo + porta
                    trixie_irongfx::fx_line(desk, bx + 7, TAB_H + 12, bx + 13, TAB_H + 5, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 13, TAB_H + 5, bx + 19, TAB_H + 12, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 8, TAB_H + 11, bx + 8, TAB_H + 19, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 18, TAB_H + 11, bx + 18, TAB_H + 19, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 8, TAB_H + 19, bx + 18, TAB_H + 19, 2, fg);
                    trixie_irongfx::fx_fill(desk, bx + 12, TAB_H + 14, 3, 5, fg);
                }
                _ => {
                    // baixar: haste + chevron + base
                    trixie_irongfx::fx_line(desk, bx + 13, TAB_H + 6, bx + 13, TAB_H + 14, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 9, TAB_H + 11, bx + 13, TAB_H + 15, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 17, TAB_H + 11, bx + 13, TAB_H + 15, 2, fg);
                    trixie_irongfx::fx_line(desk, bx + 7, TAB_H + 19, bx + 19, TAB_H + 19, 2, fg);
                }
            }
            bx += 30;
        }
        // barra de enderecos
        let ax = 160;
        let aw = (w - ax - 8).max(40);
        let ay = TAB_H + 4;
        trixie_irongfx::fx_fill_rounded_border(desk, ax, ay, aw, 20, 5, 0xFFFFFF, 0xCDD3DB);
        if b.addr_focus {
            trixie_irongfx::fx_fill(desk, ax, ay, aw, 1, 0x1C75FF);
            trixie_irongfx::fx_fill(desk, ax, ay + 19, aw, 1, 0x1C75FF);
            trixie_irongfx::fx_fill(desk, ax, ay, 1, 20, 0x1C75FF);
            trixie_irongfx::fx_fill(desk, ax + aw - 1, ay, 1, 20, 0x1C75FF);
        } else {
            trixie_irongfx::fx_fill(desk, ax, ay + 19, aw, 1, 0xCDD3DB);
        }
        // cadeado https (dentro da barra, a esquerda do texto)
        let mut tx = ax + 6;
        if b.secure {
            let lx = ax + 5;
            trixie_irongfx::fx_fill(desk, lx + 2, TAB_H + 11, 10, 7, 0x1C75FF);
            trixie_irongfx::fx_fill(desk, lx + 4, TAB_H + 8, 6, 3, 0x1C75FF);
            trixie_irongfx::fx_fill(desk, lx + 5, TAB_H + 6, 1, 3, 0x1C75FF);
            trixie_irongfx::fx_fill(desk, lx + 8, TAB_H + 6, 1, 3, 0x1C75FF);
            trixie_irongfx::fx_fill(desk, lx + 6, TAB_H + 13, 2, 3, 0xFFFFFF);
            tx += 16;
        }
        {
            let mut txt = [0u8; 257];
            let n = b.addr_len.min(255);
            txt[..n].copy_from_slice(&b.addr[..n]);
            txt[n] = 0;
            // selecao: fundo azul sobre todo o texto
            if b.addr_focus && b.addr_sel && n > 0 {
                trixie_irongfx::fx_fill(desk, tx, TAB_H + 5, (n as i32) * 8, 18, 0x0078D7);
                trixie_irongfx::fx_text(desk, tx, TAB_H + 6, txt.as_ptr(), 0xFFFFFF, 0x0078D7);
            } else {
                trixie_irongfx::fx_text(desk, tx, TAB_H + 6, txt.as_ptr(), 0x111111, 0xFFFFFF);
            }
            // caret piscando na posicao do cursor
            if b.addr_focus {
                let cur = b.addr_cursor.min(n) as i32;
                if tx + cur * 8 < ax + aw - 4 {
                    trixie_irongfx::fx_fill(desk, tx + cur * 8, TAB_H + 6, 2, 16, 0x111111);
                }
            }
        }
        // ---- conteudo: cartao branco com margens ----
        let card_x = 8;
        let card_y = TOP_H + 6;
        let card_w = w - 16;
        let card_h = h - card_y - STATUS_H - 6;
        trixie_irongfx::fx_fill_rounded_border(desk, card_x, card_y, card_w, card_h, 6, 0xFFFFFF, 0xE4E8ED);
        let text_x = card_x + 12;
        let text_y0 = card_y + 10;
        let view_lines = (((card_h - 16) / 16).max(0)) as usize;
        let scroll = (b.scroll.max(0) as usize).min(N_LINES);
        let show_err = b.status_len >= 5 && &b.status[..4] == b"Erro";
        if N_LINES == 0 {
            if show_err {
                // estado de erro: mensagem centrada
                let msg: &[u8] = b"Falha ao carregar a pagina.\0";
                let mw = (msg.len() - 1) as i32 * 8;
                trixie_irongfx::fx_text(desk, card_x + (card_w - mw) / 2, card_y + 40, msg.as_ptr(), 0xB42318, 0xFFFFFF);
            } else {
                // nova aba: cabecalho estilo Firefox (titulo 2x +
                // sublinhado azul, como os titulos h1)
                let fox: &[u8] = b"Firefox\0";
                let fchars = (fox.len() - 1) as i32;
                trixie_irongfx::fx_text_scaled(desk, text_x, text_y0, fox.as_ptr(), 0x14356E, 0xFFFFFF, 2);
                trixie_irongfx::fx_fill(desk, text_x, text_y0 + 33, fchars * 16, 2, 0x1C75FF);
                // mensagem
                let msg: &[u8] = b"Digite um endereco e pressione Enter.\0";
                let mw = (msg.len() - 1) as i32 * 8;
                trixie_irongfx::fx_text(desk, card_x + (card_w - mw) / 2, card_y + 40, msg.as_ptr(), 0x6B7280, 0xFFFFFF);
            }
        }
        for vi in 0..view_lines {
            let li = scroll + vi;
            if li >= N_LINES {
                break;
            }
            let line = LINES[li];
            let y = text_y0 + (vi as i32) * 16;
            if line.len == 0 {
                continue;
            }
            // fundo de link sob o cursor
            let mut hov_link = -1i32;
            for si in 0..N_SEGS {
                let seg = SEGS[si];
                if seg.line as usize == li
                    && mx >= text_x + seg.x0
                    && mx < text_x + seg.x1
                    && my >= y - 2
                    && my < y + 14
                {
                    hov_link = si as i32;
                }
            }
            if hov_link >= 0 {
                let seg = SEGS[hov_link as usize];
                trixie_irongfx::fx_fill(desk, text_x + seg.x0, y - 2, seg.x1 - seg.x0, 14, 0xE3EDFB);
            }
            let mut txt = [0u8; 257];
            txt[..line.len as usize].copy_from_slice(&line.text[..line.len as usize]);
            if line.kind == 1 {
                // titulo: fonte 2x + sublinhado
                trixie_irongfx::fx_text_scaled(desk, text_x, y, txt.as_ptr(), 0x14356E, 0xFFFFFF, 2);
                trixie_irongfx::fx_fill(desk, text_x, y + 33, (line.len as i32) * 16, 2, 0x1C75FF);
            } else {
                trixie_irongfx::fx_text(desk, text_x, y, txt.as_ptr(), 0x111111, 0xFFFFFF);
            }
            // links: azul + sublinhado
            for si in 0..N_SEGS {
                let seg = SEGS[si];
                if seg.line as usize != li {
                    continue;
                }
                let s0 = (seg.x0 / 8) as usize;
                let e0 = ((seg.x1 + 7) / 8) as usize;
                if e0 <= s0 || s0 >= line.len as usize {
                    continue;
                }
                let e0 = e0.min(line.len as usize);
                let mut sub = [0u8; 257];
                let sn = e0 - s0;
                sub[..sn].copy_from_slice(&line.text[s0..e0]);
                let blue = if hov_link == si as i32 { 0x1148A8 } else { 0x2266DD };
                trixie_irongfx::fx_text(desk, text_x + (s0 as i32) * 8, y, sub.as_ptr(), blue, 0xFFFFFF);
                trixie_irongfx::fx_fill(desk, text_x + (s0 as i32) * 8, y + 13, (sn as i32) * 8, 1, blue);
            }
        }
        // scrollbar
        if N_LINES > view_lines && view_lines > 0 {
            let sx = card_x + card_w - 8;
            let sy = text_y0;
            let sh = (view_lines as i32) * 16;
            trixie_irongfx::fx_fill(desk, sx, sy, 4, sh, 0xDDE3EA);
            let frac = (sh * view_lines as i32) / N_LINES as i32;
            let thumb_h = if frac < 20 { 20 } else { frac };
            let max_scroll = (N_LINES - view_lines) as i32;
            let pos = if max_scroll > 0 { (scroll as i32) * (sh - thumb_h) / max_scroll } else { 0 };
            trixie_irongfx::fx_fill(desk, sx, sy + pos, 4, thumb_h, 0x9AA4B2);
        }
        // ---- barra de status ----
        trixie_irongfx::fx_fill(desk, 0, h - STATUS_H, w, STATUS_H, 0xF0F0F0);
        {
            let mut txt = [0u8; 161];
            txt[..b.status_len].copy_from_slice(&b.status[..b.status_len]);
            let col = if show_err { 0xFF8A80 } else { 0x111111 };
            trixie_irongfx::fx_text(desk, 8, h - STATUS_H + 1, txt.as_ptr(), col, 0xF0F0F0);
        }
    }
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        // janela propria (padrao gputest): sem janela, respawna via launch_gui
        let mut ws: FxSurface = core::mem::zeroed();
        let windowed = trixie_irongfx::fx_init(&mut ws) == 1 && ws.kind == 0;
        if !windowed {
            let path = b"/system/servidor-grafico/bin/navegador\0";
            let title = b"Navegador\0";
            let rc = sc(47, path.as_ptr() as i64, title.as_ptr() as i64, 0, 0, 0, 0);
            {
                let mut d = Line::new();
                d.s(b"[KLOG] BROWSER sem janela: launch_gui rc=");
                d.dec(rc as u64);
                d.s(b" saindo");
                d.emit();
            }
            sys_exit();
        }
        let mut desk = ws;
        let mut b = Browser::new();
        b.set_status(b"Iniciando...");
        blog(b"[KLOG] BROWSER iniciado\n");
        // JS runtime (Kataan) — desabilitado nesta build: a
        // instancia e' criada mas nenhum script roda. Reativar na
        // Phase 2 (DOM + host functions). Criar o Interp aqui pode
        // alocar memoria que corrompe o buffer PAGE (bytes=0).
        let mut js = Interp::new();
        js_setup(&mut js);
        // DOM minimo: mapa id -> texto de um elemento (apenas para
        // getElementById/console.log). Phase 2.1.
        // scripts extraidos de <script> sao executados apos o fetch.
        let mut script_buf = [0u8; 8192];
        let mut script_len = 0usize;
        // pagina inicial
        let home = HOME_URL;
        b.set_addr(home);
        let mut last_mb = 0i32;
        let mut need_layout = false;
        let mut first = true;
        let mut last_sig: u64 = 0;
        let mut have_sig = false;
        loop {
            trixie_irongfx::fx_check(&mut desk);
            let w = desk.w as i32;
            let h = desk.h as i32;
            if w > 0 && h > 0 && first {
                first = false;
                navigate(&mut b, &mut js, home, false);
                need_layout = true;
                // se a navegacao falhou (sem rede), nao tenta layout
                // de pagina vazia: zera o estado e segue (UI responsiva)
                if PAGE_LEN == 0 {
                    need_layout = false;
                }
            }
            // drena eventos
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
            let click = (mb & 1) != 0 && (last_mb & 1) == 0;
            last_mb = mb;
            if key != 0 {
                if b.addr_focus {
                    if key == 10 || key == 13 {
                        b.addr_focus = false;
                        b.addr_sel = false;
                        // Completa URL: "google.com" -> "https://google.com/"
                        complete_addr(&mut b);
                        let inp: [u8; 256] = b.addr;
                        let il = b.addr_len;
                        navigate(&mut b, &mut js, &inp[..il], false);
                        need_layout = true;
                    } else if key == K_LEFT {
                        if b.addr_cursor > 0 {
                            b.addr_cursor -= 1;
                        }
                        b.addr_sel = false;
                    } else if key == K_RIGHT {
                        if b.addr_cursor < b.addr_len {
                            b.addr_cursor += 1;
                        }
                        b.addr_sel = false;
                    } else if key == K_HOME {
                        b.addr_cursor = 0;
                        b.addr_sel = false;
                    } else if key == K_END {
                        b.addr_cursor = b.addr_len;
                        b.addr_sel = false;
                    } else if key == 8 {
                        b.addr_delete(false); // backspace
                    } else if key == 127 {
                        b.addr_delete(true); // delete
                    } else if key == 1 {
                        // Ctrl+A: seleciona tudo
                        b.addr_sel = true;
                        b.addr_cursor = b.addr_len;
                    } else if key == 27 {
                        b.addr_focus = false;
                        b.addr_sel = false;
                    } else if key >= 32 && key < 127 && b.addr_len < 255 {
                        b.addr_insert(key as u8);
                    }
                } else {
                    match key {
                        K_DOWN => b.scroll += 1,
                        K_UP => b.scroll -= 1,
                        K_PGDN => b.scroll += 24,
                        K_PGUP => b.scroll -= 24,
                        0x84 => b.scroll = 0,          // Home
                        0x85 => b.scroll = 0x7FFF_FFF, // End (clampa abaixo)
                        32 => b.scroll += 24,         // Espaco = pagina
                        27 => sys_exit(),
                        _ => {}
                    }
                    if b.scroll < 0 {
                        b.scroll = 0;
                    }
                }
            }
            if click {
                let ax = 160;
                if my >= TAB_H + 4 && my < TAB_H + 24 && mx >= ax && mx < w - 8 {
                    // clicar posiciona o cursor no caractere clicado
                    let tx = ax + 6 + if b.secure { 16 } else { 0 };
                    let col = if mx > tx { ((mx - tx) / 8) as usize } else { 0 };
                    b.addr_cursor = col.min(b.addr_len);
                    b.addr_focus = true;
                    b.addr_sel = false;
                } else if mx >= 6 && mx < 32 && my >= TAB_H + 4 && my < TAB_H + 24 {
                    // Voltar
                    if b.hist_pos > 0 {
                        b.hist_pos -= 1;
                        let hp = b.hist_pos as usize;
                        let u: [u8; 256] = b.hist[hp];
                        let ul = b.hist_len[hp];
                        navigate(&mut b, &mut js, &u[..ul], true);
                        need_layout = true;
                    }
                } else if mx >= 36 && mx < 62 && my >= TAB_H + 4 && my < TAB_H + 24 {
                    // Avancar
                    if b.hist_pos + 1 < b.hist_n as i32 {
                        b.hist_pos += 1;
                        let hp = b.hist_pos as usize;
                        let u: [u8; 256] = b.hist[hp];
                        let ul = b.hist_len[hp];
                        navigate(&mut b, &mut js, &u[..ul], true);
                        need_layout = true;
                    }
                } else if mx >= 66 && mx < 92 && my >= TAB_H + 4 && my < TAB_H + 24 {
                    // Reload
                    if b.cur_len > 0 {
                        let u: [u8; 256] = b.cur_url;
                        let ul = b.cur_len;
                        navigate(&mut b, &mut js, &u[..ul], true);
                        need_layout = true;
                    }
                } else if mx >= 96 && mx < 122 && my >= TAB_H + 4 && my < TAB_H + 24 {
                    // Inicio (Home)
                    navigate(&mut b, &mut js, HOME_URL, false);
                    need_layout = true;
                } else if mx >= 126 && mx < 152 && my >= TAB_H + 4 && my < TAB_H + 24 {
                    // Download: salva a pagina atual
                    if PAGE_LEN > 0 {
                        unsafe {
                            let path = b"/usuario/trixie/download.html\0";
                            let rc = sc(31, path.as_ptr() as i64, PAGE.as_ptr() as i64, PAGE_LEN as i64, 0, 0, 0);
                            if rc >= 0 {
                                b.set_status(b"Salvo: /usuario/trixie/download.html");
                            } else {
                                b.set_status(b"Erro ao salvar pagina");
                            }
                        }
                    } else {
                        b.set_status(b"Nada para salvar");
                    }
                } else if my >= TOP_H + 6 {
                    // link?
                    let li = b.scroll + (my - TOP_H - 6) / 16;
                    if li >= 0 {
                        for si in 0..N_SEGS {
                            let seg = SEGS[si];
                            if seg.line == li && mx >= 8 + seg.x0 && mx < 8 + seg.x1 {
                                let id = seg.link as usize;
                                if id < N_LINKS {
                                    let lu: [u8; 256] = LINK_URLS[id];
                                    let ll = LINK_LENS[id];
                                    b.addr_focus = false;
                                    navigate(&mut b, &mut js, &lu[..ll], false);
                                    need_layout = true;
                                }
                                break;
                            }
                        }
                    }
                }
            }
            if need_layout && w > 0 && PAGE_LEN > 0 {
                relayout(&b, w);
                need_layout = false;
            } else if need_layout && PAGE_LEN == 0 {
                need_layout = false;
            }
            if w > 0 && h > 0 {
                let sig = draw_sig(&b, w, h, mx, my);
                if !have_sig || sig != last_sig {
                    draw(&b, &mut desk, w, h, mx, my);
                    trixie_irongfx::fx_present(&mut desk);
                    last_sig = sig;
                    have_sig = true;
                }
            }
            // JS: desabilitado nesta build (placeholder).
            slp(30);
        }
    }
}
