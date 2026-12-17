//! Navegador do TrixieOS (v1): janela IronGFX com barra de
//! enderecos, DNS (UDP/53), HTTP/1.1 sobre socket TCP do servico
//! do kernel (syscalls 110-121), parser/layout HTML proprio
//! (texto, titulos, listas, links clicaveis, chunked, redirects).
//! HTTPS fora de escopo (sem TLS na v1): erro honesto na barra.
//! Veredito de cada navegacao vai para o serial (boot.log).

#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;
use trixie_irongfx::FxSurface;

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
const K_PGUP: i32 = 0x86;
const K_PGDN: i32 = 0x87;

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
            q[3] = 1; // flags byte baixo: RD=1 (q[2]=0)
            q[5] = 1; // qdcount=1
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
            if get16(resp, 0) != qid as u16 {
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
            for _ in 0..an {
                skip_name(&mut p);
                if p + 10 > resp.len() {
                    break;
                }
                let typ = get16(resp, p);
                let rdlen = get16(resp, p + 8) as usize;
                p += 10;
                if typ == 1 && rdlen == 4 && p + 4 <= resp.len() {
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
const PAGE_CAP: usize = 96 * 1024;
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
                if !closing && (is(b"script") || is(b"style")) {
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
                } else if is(b"img") && !closing {
                    for c in b"[IMG]" {
                        lay.emit_char(*c);
                    }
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
unsafe fn http_fetch(url: &Url, out_status: &mut [u8; 48]) -> Option<u16> {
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
        put(&mut req, &mut rn, b"\r\nUser-Agent: TrixieOS-Browser/1.0\r\nAccept: text/html,*/*\r\nConnection: close\r\n\r\n");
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
        let _ = send_ok;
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
                None => sc(114, fd, page.add(total) as i64, want as i64, 8000, 0, 0),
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
        // cabecalhos
        let raw = &PAGE[..total];
        let mut hend: Option<usize> = None;
        let mut i = 0usize;
        while i + 3 < total {
            if &raw[i..i + 4] == b"\r\n\r\n" {
                hend = Some(i + 4);
                break;
            }
            i += 1;
        }
        let hend = hend?;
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
            if let Some(v) = header_val(head, b"Location") {
                let n = v.len().min(255);
                location[..n].copy_from_slice(&v[..n]);
                loc_len = n;
            }
        }
        let body_off = hend;
        let mut body_len = total - body_off;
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
            for i in 0..loc_len.min(42) {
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
const TOOLBAR_H: i32 = 28;
const STATUS_H: i32 = 18;

struct Browser {
    addr: [u8; 256],
    addr_len: usize,
    addr_focus: bool,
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
}
impl Browser {
    fn new() -> Self {
        Browser {
            addr: [0; 256],
            addr_len: 0,
            addr_focus: false,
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
        }
    }
    fn set_status(&mut self, s: &[u8]) {
        let n = s.len().min(159);
        self.status[..n].copy_from_slice(&s[..n]);
        self.status_len = n;
    }
    fn set_addr(&mut self, s: &[u8]) {
        let n = s.len().min(255);
        self.addr[..n].copy_from_slice(&s[..n]);
        self.addr_len = n;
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

unsafe fn navigate(b: &mut Browser, input: &[u8], from_hist: bool) {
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
        let mut status_buf = [0u8; 48];
        let mut final_status: Option<u16> = None;
        for _hop in 0..5 {
            status_buf = [0; 48];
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
            }
            None => {
                // distingue DNS de conexao pelo sino? mensagem generica honesta
                b.set_status(b"Erro: DNS/conexao falhou (host fora do ar?)");
                blog(b"[KLOG] BROWSER erro de rede na navegacao\n");
                return;
            }
        }
    }
}

unsafe fn relayout(b: &Browser, w: i32) {
    unsafe {
        let _ = b;
        let content_w = (w - 16).max(64);
        let html = &PAGE[..PAGE_LEN];
        layout_html(html, (content_w / 8) as usize);
    }
}

unsafe fn draw(b: &Browser, desk: &mut FxSurface, w: i32, h: i32, mx: i32, my: i32) {
    unsafe {
        // fundo geral (area da pagina)
        trixie_irongfx::fx_fill(desk, 0, 0, w, h, 0xE8EBEF);
        // ---- toolbar ----
        trixie_irongfx::fx_fill(desk, 0, 0, w, TOOLBAR_H, 0x303847);
        trixie_irongfx::fx_fill(desk, 0, TOOLBAR_H - 1, w, 1, 0x1F2530);
        // botoes-icone: voltar, avancar, reload, inicio
        let mut bx = 6;
        for ic in 0..5 {
            let hov = mx >= bx && mx < bx + 26 && my >= 2 && my < 26;
            let bg = if hov { 0x46506636 } else { 0x3B4352 };
            trixie_irongfx::fx_fill_rounded(desk, bx, 3, 26, 20, 5, bg & 0xFFFFFF);
            let fg = if ic == 1 && b.hist_pos + 1 >= b.hist_n as i32 { 0x6B7280 } else { 0xE8EDF3 };
            match ic {
                0 => {
                    // chevron esquerda
                    for k in 0..8i32 {
                        trixie_irongfx::fx_fill(desk, bx + 13 - k, 7 + k, 2, 2, fg);
                        trixie_irongfx::fx_fill(desk, bx + 13 - k, 15 - k, 2, 2, fg);
                    }
                }
                1 => {
                    for k in 0..8i32 {
                        trixie_irongfx::fx_fill(desk, bx + 11 + k, 7 + k, 2, 2, fg);
                        trixie_irongfx::fx_fill(desk, bx + 11 + k, 15 - k, 2, 2, fg);
                    }
                }
                2 => {
                    // seta circular simplificada: anel + ponta
                    for a in 0..24 {
                        let (dx, dy): (i32, i32) = match a {
                            0..=5 => (6 + a % 6, 6),
                            6..=11 => (12, 6 + (a - 6) % 6),
                            12..=17 => (12 - (a - 12) % 6, 12),
                            _ => (6, 12 - (a - 18) % 6),
                        };
                        trixie_irongfx::fx_fill(desk, bx + dx, 3 + dy, 2, 2, fg);
                    }
                    trixie_irongfx::fx_fill(desk, bx + 11, 5, 4, 2, fg);
                }
                3 => {
                    // casa
                    trixie_irongfx::fx_fill(desk, bx + 8, 12, 10, 8, fg);
                    for k in 0..7i32 {
                        trixie_irongfx::fx_fill(desk, bx + 12 - k, 6 + k, 2, 2, fg);
                        trixie_irongfx::fx_fill(desk, bx + 12 + k, 6 + k, 2, 2, fg);
                    }
                    trixie_irongfx::fx_fill(desk, bx + 12, 17, 3, 3, bg & 0xFFFFFF);
                }
                _ => {
                    // download: seta para baixo sobre uma linha
                    trixie_irongfx::fx_fill(desk, bx + 12, 6, 2, 10, fg);
                    for k in 0..5i32 {
                        trixie_irongfx::fx_fill(desk, bx + 12 - k, 13 + k, 2, 2, fg);
                        trixie_irongfx::fx_fill(desk, bx + 12 + k, 13 + k, 2, 2, fg);
                    }
                    trixie_irongfx::fx_fill(desk, bx + 7, 20, 12, 2, fg);
                }
            }
            bx += 30;
        }
        // barra de enderecos
        let ax = 160;
        let aw = (w - ax - 8).max(40);
        trixie_irongfx::fx_fill_rounded(desk, ax, 4, aw, 20, 5, 0xFFFFFF);
        if b.addr_focus {
            trixie_irongfx::fx_fill(desk, ax, 4, aw, 1, 0x34C759);
            trixie_irongfx::fx_fill(desk, ax, 23, aw, 1, 0x34C759);
            trixie_irongfx::fx_fill(desk, ax, 4, 1, 20, 0x34C759);
            trixie_irongfx::fx_fill(desk, ax + aw - 1, 4, 1, 20, 0x34C759);
        } else {
            trixie_irongfx::fx_fill(desk, ax, 23, aw, 1, 0xCDD3DB);
        }
        // cadeado https (dentro da barra, a esquerda do texto)
        let mut tx = ax + 6;
        if b.secure {
            let lx = ax + 5;
            trixie_irongfx::fx_fill(desk, lx + 2, 11, 10, 7, 0x34C759);
            trixie_irongfx::fx_fill(desk, lx + 4, 8, 6, 3, 0x34C759);
            trixie_irongfx::fx_fill(desk, lx + 5, 6, 1, 3, 0x34C759);
            trixie_irongfx::fx_fill(desk, lx + 8, 6, 1, 3, 0x34C759);
            trixie_irongfx::fx_fill(desk, lx + 6, 13, 2, 3, 0xFFFFFF);
            tx += 16;
        }
        {
            let mut txt = [0u8; 257];
            let n = b.addr_len.min(255);
            txt[..n].copy_from_slice(&b.addr[..n]);
            trixie_irongfx::fx_text(desk, tx, 6, txt.as_ptr(), 0x111111, 0xFFFFFF);
            if b.addr_focus && tx + (n as i32) * 8 < ax + aw - 4 {
                trixie_irongfx::fx_fill(desk, tx + (n as i32) * 8, 6, 1, 16, 0x111111);
            }
        }
        // ---- conteudo: cartao branco com margens ----
        let card_x = 8;
        let card_y = TOOLBAR_H + 6;
        let card_w = w - 16;
        let card_h = h - card_y - STATUS_H - 6;
        trixie_irongfx::fx_fill_rounded(desk, card_x, card_y, card_w, card_h, 6, 0xFFFFFF);
        let text_x = card_x + 12;
        let text_y0 = card_y + 10;
        let view_lines = (((card_h - 16) / 16).max(0)) as usize;
        let scroll = (b.scroll.max(0) as usize).min(N_LINES);
        let show_err = b.status_len >= 5 && &b.status[..4] == b"Erro";
        if N_LINES == 0 {
            // estado vazio: mensagem centrada
            let (msg, _col): (&[u8], u32) = if show_err {
                (b"Falha ao carregar a pagina.\0", 0xB42318)
            } else {
                (b"Digite um endereco e pressione Enter.\0", 0x6B7280)
            };
            let mw = (msg.len() - 1) as i32 * 8;
            trixie_irongfx::fx_text(desk, card_x + (card_w - mw) / 2, card_y + 40, msg.as_ptr(), 0x6B7280, 0xFFFFFF);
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
            let fg = if line.kind == 1 { 0x14356E } else { 0x111111 };
            trixie_irongfx::fx_text(desk, text_x, y, txt.as_ptr(), fg, 0xFFFFFF);
            if line.kind == 1 {
                trixie_irongfx::fx_fill(desk, text_x, y + 13, (line.len as i32) * 8, 1, 0x14356E);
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
            trixie_irongfx::fx_fill(desk, sx, sy, 4, sh, 0xEDF0F3);
            let frac = (sh * view_lines as i32) / N_LINES as i32;
            let thumb_h = if frac < 20 { 20 } else { frac };
            let max_scroll = (N_LINES - view_lines) as i32;
            let pos = if max_scroll > 0 { (scroll as i32) * (sh - thumb_h) / max_scroll } else { 0 };
            trixie_irongfx::fx_fill(desk, sx, sy + pos, 4, thumb_h, 0x9AA4B2);
        }
        // ---- barra de status ----
        trixie_irongfx::fx_fill(desk, 0, h - STATUS_H, w, STATUS_H, 0x303847);
        {
            let mut txt = [0u8; 161];
            txt[..b.status_len].copy_from_slice(&b.status[..b.status_len]);
            let col = if show_err { 0xFF8A80 } else { 0xC9D1D9 };
            trixie_irongfx::fx_text(desk, 8, h - STATUS_H + 1, txt.as_ptr(), col, 0x303847);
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
            if rc == 0 {
                sys_exit();
            }
        }
        let mut desk = ws;
        let mut b = Browser::new();
        b.set_status(b"Iniciando...");
        blog(b"[KLOG] BROWSER iniciado\n");
        // pagina inicial
        let home = b"http://www.google.com/\0";
        let home = &home[..home.len() - 1];
        b.set_addr(home);
        let mut last_mb = 0i32;
        let mut need_layout = false;
        let mut first = true;
        loop {
            trixie_irongfx::fx_check(&mut desk);
            let w = desk.w as i32;
            let h = desk.h as i32;
            if w > 0 && h > 0 && first {
                first = false;
                navigate(&mut b, home, false);
                need_layout = true;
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
                        let inp: [u8; 256] = b.addr;
                        let il = b.addr_len;
                        navigate(&mut b, &inp[..il], false);
                        need_layout = true;
                    } else if key == 8 || key == 127 {
                        if b.addr_len > 0 {
                            b.addr_len -= 1;
                            b.addr[b.addr_len] = 0;
                        }
                    } else if key == 27 {
                        b.addr_focus = false;
                    } else if key >= 32 && key < 127 && b.addr_len < 255 {
                        b.addr[b.addr_len] = key as u8;
                        b.addr_len += 1;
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
                if my >= 4 && my < 24 && mx >= ax && mx < w - 8 {
                    if !b.addr_focus {
                        // edicao do link comeca pronta em www.google.com
                        // (pedido do usuario); cliques seguintes so focam
                        b.set_addr(b"www.google.com");
                    }
                    b.addr_focus = true;
                } else if mx >= 6 && mx < 32 && my >= 4 && my < 24 {
                    // Voltar
                    if b.hist_pos > 0 {
                        b.hist_pos -= 1;
                        let hp = b.hist_pos as usize;
                        let u: [u8; 256] = b.hist[hp];
                        let ul = b.hist_len[hp];
                        navigate(&mut b, &u[..ul], true);
                        need_layout = true;
                    }
                } else if mx >= 36 && mx < 62 && my >= 4 && my < 24 {
                    // Avancar
                    if b.hist_pos + 1 < b.hist_n as i32 {
                        b.hist_pos += 1;
                        let hp = b.hist_pos as usize;
                        let u: [u8; 256] = b.hist[hp];
                        let ul = b.hist_len[hp];
                        navigate(&mut b, &u[..ul], true);
                        need_layout = true;
                    }
                } else if mx >= 66 && mx < 92 && my >= 4 && my < 24 {
                    // Reload
                    if b.cur_len > 0 {
                        let u: [u8; 256] = b.cur_url;
                        let ul = b.cur_len;
                        navigate(&mut b, &u[..ul], true);
                        need_layout = true;
                    }
                } else if my >= TOOLBAR_H + 6 {
                    // link?
                    let li = b.scroll + (my - TOOLBAR_H - 6) / 16;
                    if li >= 0 {
                        for si in 0..N_SEGS {
                            let seg = SEGS[si];
                            if seg.line == li && mx >= 8 + seg.x0 && mx < 8 + seg.x1 {
                                let id = seg.link as usize;
                                if id < N_LINKS {
                                    let lu: [u8; 256] = LINK_URLS[id];
                                    let ll = LINK_LENS[id];
                                    b.addr_focus = false;
                                    navigate(&mut b, &lu[..ll], false);
                                    need_layout = true;
                                }
                                break;
                            }
                        }
                    }
                }
            }
            if need_layout && w > 0 {
                relayout(&b, w);
                need_layout = false;
            }
            if w > 0 && h > 0 {
                draw(&b, &mut desk, w, h, mx, my);
                trixie_irongfx::fx_present(&mut desk);
            }
            slp(30);
        }
    }
}
