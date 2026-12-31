//! Web do TrixieOS: navegador GUI (app novo, independente do
//! Navegador) com janela IronGFX, barra de enderecos, botoes
//! voltar/avancar/recarregar/inicio/baixar funcionais, parser/
//! layout HTML+CSS proprio (cores, estilo inline e folhas
//! externas), DNS (UDP/53) e HTTP/1.1 + HTTPS (TLS 1.2 em
//! tls.rs) sobre o servico TCP/IP do kernel (syscalls 110-121).
//! Downloads (links p/ arquivos nao-HTML, Content-Disposition
//! ou extensao binaria) sao salvos em /usuario/trixie/downloads/.
//! Paginas .php sao buscadas normalmente: o PHP roda no servidor
//! e a resposta HTML e' renderizada aqui. JS basico por pagina (scripts,
//! timers/eventos e document.cookie isolado por host; ver js.rs).
//! Veredito de cada navegacao vai para o serial (boot.log).

#![no_std]
#![no_main]

extern crate alloc;
use alloc::boxed::Box;
use trixie_irongfx::FxSurface;

// Panic handler: o da trixie-irongfx (spin `pause`, ring3-safe, sem
// `hlt`) — mesmo padrao do gputest. A feature "panic_handler" do
// ironui NAO e' ativada neste app: como a irongfx e' dependencia
// direta, dois #[panic_handler] no mesmo binario-confiriam (lang
// item duplicado). Menor risco: manter o existente.

pub use ironui::sc;
use ironui::tls;
mod image;
mod js;
use ironc as inflate; // IronC: inflate/gzip/deflate (ex-web/src/inflate.rs)

/// Ponte de syscalls usada pelo tls.rs (funcoes `sc` deste arquivo).
#[no_mangle]
pub extern "C" fn __tls_sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    unsafe { sc(n, a1, a2, a3, a4, a5, a6) }
}

unsafe fn sys_write(s: &[u8]) -> i64 {
    unsafe { sc(1, s.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
#[global_allocator]
static GLOBAL_ALLOC: ironui::heap::SbrkAlloc = ironui::heap::SbrkAlloc;
unsafe fn vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn vfs_write(path: &[u8], buf: &[u8]) -> i64 {
    unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}

unsafe fn slp(ms: i64) { ironui::sys_sleep(ms); }
unsafe fn sys_ticks() -> i64 {
    unsafe { sc(18, 0, 0, 0, 0, 0, 0) }
}

use ironui::{Event as AppEvent, InputState, Rect};
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 { unsafe { ironui::sys_get_event(e) } }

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
    dns2: u32,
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


#[derive(Clone, Copy)]
struct DnsCache { host:[u8;64], len:u8, ip:u32, used:bool }
const DNSC_ZERO: DnsCache = DnsCache { host:[0;64], len:0, ip:0, used:false };
static mut DNS_CACHE: [DnsCache; 16] = [DNSC_ZERO; 16];
static mut FORCE_IDENTITY: bool = false;

unsafe fn dns_cache_get(host: &[u8]) -> u32 {
    for i in 0..16 {
        let e=&DNS_CACHE[i];
        if e.used && (e.len as usize)==host.len() && &e.host[..host.len()] == host { return e.ip; }
    }
    0
}
unsafe fn dns_cache_put(host: &[u8], ip: u32) {
    if ip==0 { return; }
    for i in 0..16 { let e=&mut DNS_CACHE[i]; if e.used && (e.len as usize)==host.len() && &e.host[..host.len()]==host { e.ip=ip; return; } }
    for i in 0..16 { let e=&mut DNS_CACHE[i]; if !e.used { e.used=true; let n=host.len().min(63); e.host[..n].copy_from_slice(&host[..n]); e.len=n as u8; e.ip=ip; return; } }
    let e=&mut DNS_CACHE[0]; e.used=true; let n=host.len().min(63); e.host[..n].copy_from_slice(&host[..n]); e.len=n as u8; e.ip=ip;
}
unsafe fn dns_resolve(host: &[u8]) -> u32 {
    unsafe {
        if let Some(ip) = parse_ipv4(host) {
            return ip;
        }
        let mut hl = host.len();
        while hl > 0 && host[hl - 1] == 0 { hl -= 1; }
        let host = &host[..hl];
        let cached = dns_cache_get(host);
        if cached != 0 { return cached; }
        let mut ni = NetInfo::default();
        // Corrida de boot: o DHCP e' um cliente userspace; se o Web
        // abrir antes do lease aplicar (ip=0), aguarda ate ~6s.
        for _ in 0..30 {
            sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0);
            if ni.ip != 0 { break; }
            sc(17, 200, 0, 0, 0, 0, 0);
        }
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
            let src = sc(115, fd, q.as_ptr() as i64, qlen as i64, &dns_addr as *const SockAddr as i64, 0, 0);
            if src < 0 {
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
    // fragmento (#...) e' local: nunca entra em u.path nem vai no request.
    // Path nao vazio sempre comeca com '/' (ex.: "?q=1" vira "/?q=1").
    let set_path = |u: &mut Url, p: &[u8]| {
        let pend = p.iter().position(|&c| c == b'#').unwrap_or(p.len());
        let p = &p[..pend];
        let mut n = 0usize;
        if !p.is_empty() && p[0] != b'/' {
            u.path[0] = b'/';
            n = 1;
        }
        let cn = p.len().min(u.path.len() - n);
        u.path[n..n + cn].copy_from_slice(&p[..cn]);
        u.path_len = n + cn;
    };
    let mut rest = input;
    if rest.starts_with(b"https://") {
        u.https = true;
        u.port = 443;
        rest = &rest[8..];
    } else if rest.starts_with(b"http://") {
        rest = &rest[7..];
    } else if rest.starts_with(b"//") {
        // scheme-relative: herda https/porta do base (porta explicita sobrescreve abaixo)
        if let Some(b) = base {
            u.https = b.https;
            u.port = b.port;
        } else {
            u.https = true;
            u.port = 443;
        }
        rest = &rest[2..];
    } else if rest.starts_with(b"/") {
        // relativo a origem do base
        let b = base?;
        u.host[..b.host_len].copy_from_slice(&b.host[..b.host_len]);
        u.host_len = b.host_len;
        u.port = b.port;
        u.https = b.https;
        set_path(&mut u, rest);
        return Some(u);
    } else if base.is_some() {
        // relativo ao diretorio do base
        let b = base?;
        u.host[..b.host_len].copy_from_slice(&b.host[..b.host_len]);
        u.host_len = b.host_len;
        u.port = b.port;
        u.https = b.https;
        // diretorio = path (sem query) ate' o ultimo '/'
        let bpath_full = b.path_str();
        let bpend = bpath_full.iter().position(|&c| c == b'?' || c == b'#').unwrap_or(bpath_full.len());
        let bpath = &bpath_full[..bpend];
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
        let rend = rest.iter().position(|&c| c == b'#').unwrap_or(rest.len());
        for &c in &rest[..rend] {
            if n < u.path.len() {
                u.path[n] = c;
                n += 1;
            }
        }
        u.path_len = n;
        return Some(u);
    }
    // autoridade ate' '/', '?', '#' ou fim
    let mut i = 0usize;
    while i < rest.len() && rest[i] != b'/' && rest[i] != b'?' && rest[i] != b'#' {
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
    set_path(&mut u, &rest[i..]);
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
// Buffer da pagina no heap do processo (sbrk via GLOBAL_ALLOC), alocado sob
// demanda para nao inflar o PT_LOAD RW (BSS) e sombrear a regiao de modulos.
static mut PAGE_BUF: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
static mut PAGE_LEN: usize = 0;

/// Garante que PAGE_BUF tem pelo menos `need` bytes alocados e devolve o ponteiro base.
unsafe fn page_ensure(need: usize) -> *mut u8 {
    unsafe {
        let v = &mut *core::ptr::addr_of_mut!(PAGE_BUF);
        if v.len() < need {
            v.resize(need, 0);
        }
        v.as_mut_ptr()
    }
}

unsafe fn page_slice() -> &'static [u8] {
    unsafe {
        let n = PAGE_LEN;
        if n == 0 {
            return &[];
        }
        core::slice::from_raw_parts(page_ensure(n), n)
    }
}

#[derive(Clone, Copy)]
struct PageLine {
    text: [u8; 192],
    len: u16,
    kind: u8, // 0 normal, 1 titulo (escala 2x)
    fg: u32,
    bg: u32,
    has_bg: bool,
    bold: bool,
    align: u8, // 0/1 esquerda, 2 centro, 3 direita
    indent: u8,
    scale: u8, // 1 normal, 2 grande
    // bordas por linha (modelo simplificado)
    border_left: bool,
    border_right: bool,
    border_top: bool,
    border_bottom: bool,
    border_color: u32,
    // line-height em pixels (0 = default 16px)
    line_height: u8,
}
const LINE_ZERO: PageLine = PageLine {
    text: [0; 192],
    len: 0,
    kind: 0,
    fg: 0x111111,
    bg: 0xFFFFFF,
    has_bg: false,
    bold: false,
    align: 1,
    indent: 0,
    scale: 1,
    border_left: false,
    border_right: false,
    border_top: false,
    border_bottom: false,
    border_color: 0,
    line_height: 0,
};
const MAX_LINES: usize = 512;
static mut PAGE_BG: i32 = -1;
static mut LINES: [PageLine; MAX_LINES] = [LINE_ZERO; MAX_LINES];
static mut N_LINES: usize = 0;

#[derive(Clone, Copy)]
struct Seg {
    line: i32,
    x0: i32,
    x1: i32,
    link: i32,
    fg: i32, // cor CSS do link (-1 = azul padrao)
    input_id: i32, // >=0: campo de formulario (link=-1)
}
const MAX_SEGS: usize = 512;
static mut SEGS: [Seg; MAX_SEGS] = [Seg {
    line: -1,
    x0: 0,
    x1: 0,
    link: -1,
    fg: -1,
    input_id: -1,
}; MAX_SEGS];
static mut N_SEGS: usize = 0;

const MAX_LINKS: usize = 64;
static mut LINK_URLS: [[u8; 256]; MAX_LINKS] = [[0; 256]; MAX_LINKS];
static mut LINK_LENS: [usize; MAX_LINKS] = [0; MAX_LINKS];
// id HTML (atributo id=, nao o indice do link) p/ alvo de eventos JS.
static mut LINK_DOM_IDS: [[u8; 32]; MAX_LINKS] = [[0; 32]; MAX_LINKS];
static mut LINK_DOM_ID_LENS: [u8; MAX_LINKS] = [0; MAX_LINKS];
static mut N_LINKS: usize = 0;

#[derive(Clone, Copy)]
struct InputField {
    name: [u8; 48],
    name_len: u16,
    dom_id: [u8; 32],
    dom_id_len: u8,
    val: [u8; 256],
    val_len: u16,
    cursor: u16,
    ph: [u8; 64],
    ph_len: u8,
    action: [u8; 256],
    action_len: u16,
    form_idx: i32,
    hidden: bool,
    method_post: bool,
    is_submit: bool,
}
const INPUT_ZERO: InputField = InputField {
    name: [0; 48], name_len: 0, dom_id: [0; 32], dom_id_len: 0,
    val: [0; 256], val_len: 0, cursor: 0,
    ph: [0; 64], ph_len: 0, action: [0; 256], action_len: 0, form_idx: -1, hidden: false, method_post: false, is_submit: false,
};
const MAX_INPUTS: usize = 8;
static mut INPUTS: [InputField; MAX_INPUTS] = [INPUT_ZERO; MAX_INPUTS];
static mut N_INPUTS: usize = 0;
static mut FOCUSED_INPUT: i32 = -1;

/// Select (dropdown) field — reusa infraestrutura de INPUTS para valor/submissão,
/// mas adiciona array de opções e índice selecionado.
#[derive(Clone, Copy)]
struct SelectField {
    name: [u8; 48],
    name_len: u16,
    dom_id: [u8; 32],
    dom_id_len: u8,
    // Opções: valor + texto
    opt_vals: [[u8; 48]; 8],
    opt_val_lens: [u8; 8],
    opt_texts: [[u8; 64]; 8],
    opt_text_lens: [u8; 8],
    opt_count: u8,
    selected: u8, // índice da opção selecionada
    form_idx: i32,
    method_post: bool,
}
const SEL_ZERO: SelectField = SelectField {
    name: [0; 48], name_len: 0, dom_id: [0; 32], dom_id_len: 0,
    opt_vals: [[0; 48]; 8], opt_val_lens: [0; 8],
    opt_texts: [[0; 64]; 8], opt_text_lens: [0; 8],
    opt_count: 0, selected: 0,
    form_idx: -1, method_post: false,
};
const MAX_SELECTS: usize = 4;
const SELECT_BASE: i32 = 1000;
static mut SELECTS: [SelectField; MAX_SELECTS] = [SEL_ZERO; MAX_SELECTS];
static mut N_SELECTS: usize = 0;

// DOM minimo real (T2): registro construido durante o layout (mesma passada
// que preenche LINKS/INPUTS), com snapshot minimo por elemento: tag, 1a
// classe, texto visivel (label/valor/link) e referencia ao InputField quando
// aplicavel. Sem arvore DOM nova — reutiliza os vetores existentes; este
// registro e' a fonte da verdade que o engine consulta via snapshot
// (js.dom_begin/dom_push) e onde aplica escritas do script (dirty).
#[derive(Clone, Copy)]
struct DomEl {
    used: bool,
    id: [u8; 32],
    id_len: u8,
    tag: [u8; 12],
    tag_len: u8,
    cls: [u8; 48],
    cls_len: u8, // primeira classe, se houver
    text: [u8; 128],
    text_len: u16, // texto visivel (label/valor inicial/texto do link)
    input_idx: i32, // >=0: campo real (INPUTS) dono do value
    link_idx: i32,  // >=0: link (LINKS) dono do texto
    hidden: bool,   // style.display=none aplicado por script
}
const DOMEL_ZERO: DomEl = DomEl {
    used: false, id: [0;32], id_len: 0, tag: [0;12], tag_len: 0,
    cls: [0;48], cls_len: 0, text: [0;128], text_len: 0,
    input_idx: -1, link_idx: -1, hidden: false,
};
// MEDIÇÃO HONESTA DO TAMANHO: size_of::<DomEl>() = 264 bytes (medido via log serial no 1o navigate)
// BSS antes: 64 * 264 = 16.5 KiB | BSS 256 * 264 = 66 KiB (+49.5 KiB, dentro do limite +64 KiB)

const MAX_DOM_EL: usize = 256;
static mut DOM_EL: [DomEl; MAX_DOM_EL] = [DOMEL_ZERO; MAX_DOM_EL];

// Buffers estáticos para preservar hidden state across relayout (evita stack overflow com 256 elementos)
static mut DOM_HID_IDS: [[u8; 32]; MAX_DOM_EL] = [[0; 32]; MAX_DOM_EL];
static mut DOM_HID_LENS: [u8; MAX_DOM_EL] = [0; MAX_DOM_EL];
static mut DOM_HID_FLAGS: [bool; MAX_DOM_EL] = [false; MAX_DOM_EL];
static mut N_DOM_EL: usize = 0;

// SELECT snapshot para persistir selected entre relayouts (por dom_id)
static mut SEL_HID_IDS: [[u8; 32]; MAX_SELECTS] = [[0; 32]; MAX_SELECTS];
static mut SEL_HID_LENS: [u8; MAX_SELECTS] = [0; MAX_SELECTS];
static mut SEL_HID_SELECTED: [u8; MAX_SELECTS] = [0; MAX_SELECTS];
// Por-seg: elemento oculto (nao desenha, sem hover, sem clique novo).
static mut SEG_HIDDEN: [bool; MAX_SEGS] = [false; MAX_SEGS];
// Escritas do script aplicadas pelo host pedem redraw (have_sig=false).
static mut DOM_TOUCHED: bool = false;

static mut HOME_Q: [u8; 256] = [0; 256];
static mut HOME_Q_LEN: usize = 0;
static mut HOME_Q_CURSOR: usize = 0;
static mut HOME_Q_FOCUS: bool = false;
static mut HOME_Q_SEL: bool = false;
static mut HOME_Q_BX: i32 = 0;
static mut HOME_Q_BY: i32 = 0;
static mut HOME_Q_BW: i32 = 0;
static mut HOME_Q_BH: i32 = 0;

#[derive(Clone, Copy)]
struct ImgRef {
    url: [u8; 256],
    url_len: u16,
    line: i32,
    x0: i32,
    dw: u16,
    dh: u16,
    sw: u16,
    sh: u16,
    decoded: bool,
    alt: [u8; 32],
    alt_len: u8,
}
const IMGREF_ZERO: ImgRef = ImgRef {
    url: [0; 256], url_len: 0, line: -1, x0: 0, dw: 0, dh: 0, sw: 0, sh: 0, decoded: false,
    alt: [0; 32], alt_len: 0,
};
const MAX_IMGS: usize = 4;
const IMG_CAP_W: u32 = 300;
const IMG_CAP_H: u32 = 220;
const IMG_SLOT_BYTES: usize = (IMG_CAP_W * IMG_CAP_H * 4) as usize;
static mut IMGS: [ImgRef; MAX_IMGS] = [IMGREF_ZERO; MAX_IMGS];
static mut N_IMGS: usize = 0;
const IMG_BUF_CAP: usize = 1 << 20;
// Slots RGBA das imagens no heap (persistem para o draw); alocados no 1o uso.
static mut IMG_PIXELS_BUF: alloc::vec::Vec<u8> = alloc::vec::Vec::new();

unsafe fn img_pixels_ptr() -> *mut u8 {
    unsafe {
        let v = &mut *core::ptr::addr_of_mut!(IMG_PIXELS_BUF);
        if v.len() < MAX_IMGS * IMG_SLOT_BYTES {
            v.resize(MAX_IMGS * IMG_SLOT_BYTES, 0);
        }
        v.as_mut_ptr()
    }
}

unsafe fn load_pending_images(avail_w: u32) -> bool {
    for i in 0..N_IMGS {
        let r = &mut IMGS[i];
        if r.decoded || r.url_len == 0 { continue; }
        let mut img_raw = alloc::vec![0u8; IMG_BUF_CAP];
        let mut img_scratch = alloc::vec![0u8; IMG_BUF_CAP];
        let mut cur = [0u8; 256];
        let mut cur_len = r.url_len as usize;
        cur[..cur_len].copy_from_slice(&r.url[..cur_len]);
        let mut ok = false;
        let mut dbg_status: i64 = -1;
        let mut dbg_len: usize = 0;
        for _hop in 0..3 {
            let u = match parse_url(&cur[..cur_len], None) { Some(u)=>u, None=>break };
            let mut st = [0u8; 256];
            let mut meta = FETCH_META_ZERO;
            match http_fetch_into(&u, img_raw.as_mut_ptr(), img_raw.len(), &mut st, &mut meta, None, None) {
                Some(status) => {
                    dbg_status = status as i64;
                    dbg_len = meta.body_len;
                    if status==301||status==302||status==303||status==307||status==308 {
                        let loc=&st[6..]; let ll=loc.iter().position(|&c| c==0).unwrap_or(loc.len());
                        match parse_url(&loc[..ll], Some(&u)) { Some(nu)=>{ cur_len=url_to_string(&nu,&mut cur); continue; }, None=>break }
                    }
                    if meta.body_len==0 { break; }
                    let raw=&img_raw[..meta.body_len];
                    let slot_p = img_pixels_ptr().add(i * IMG_SLOT_BYTES);
                    let info = if raw.len()>=8 && &raw[0..8]==b"\x89PNG\r\n\x1a\n" {
                        image::decode_png(raw, core::slice::from_raw_parts_mut(slot_p, IMG_SLOT_BYTES), &mut img_scratch[..], IMG_CAP_W, IMG_CAP_H)
                    } else if raw.len()>=6 && (&raw[0..6]==b"GIF87a" || &raw[0..6]==b"GIF89a") {
                        image::decode_gif(raw, core::slice::from_raw_parts_mut(slot_p, IMG_SLOT_BYTES), &mut img_scratch[..], IMG_CAP_W, IMG_CAP_H)
                    } else if raw.len()>=2 && &raw[0..2]==b"BM" {
                        image::decode_bmp(raw, core::slice::from_raw_parts_mut(slot_p, IMG_SLOT_BYTES), IMG_CAP_W, IMG_CAP_H)
                    } else { None };
                    if let Some(inf)=info {
                        let r=&mut IMGS[i];
                        r.sw=inf.stored_w as u16; r.sh=inf.stored_h as u16; r.decoded=true;
                        let mut dw = if r.dw>0 { r.dw as u32 } else { inf.stored_w };
                        let mut dh = if r.dh>0 { r.dh as u32 } else { inf.stored_h };
                        if dw > avail_w { let sc=(avail_w as u64)<<16 / (dw as u64).max(1); dw=avail_w; dh=((dh as u64*sc)>>16).max(1) as u32; }
                        r.dw=dw.min(65535) as u16; r.dh=dh.min(65535) as u16;
                        ok=true;
                    }
                    break;
                }
                None => break,
            }
        }
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] WEB imgload ");
            ln.s(&cur[..cur_len.min(120)]);
            ln.s(b" st=");
            if dbg_status < 0 { ln.s(b"-1"); } else { ln.dec(dbg_status as u64); }
            ln.s(b" len=");
            ln.dec(dbg_len as u64);
            ln.s(if ok { b" ok" } else { b" FAIL" });
            ln.emit();
        }
        if !ok { let r=&mut IMGS[i]; r.decoded=true; r.sw=0; r.sh=0; } // marca como tentado
        return true; // carregou/tentou um
    }
    false
}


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

// ---------- CSS (subset): estilo resolvido de um elemento ----------
#[derive(Clone, Copy)]
struct Style {
    fg: i32,
    bg: i32,
    bold: bool,
    hide: bool,
    align: u8,
    scale: u8,
    indent: u8,
    width_chars: u8,
    // margens/paddings verticais em linhas (1 linha = 16px)
    // modelo simplificado: padding vertical SOMA-SE à respectiva margin
    margin_top_lines: u8,
    margin_bottom_lines: u8,
    // bordas (modelo simplificado por linhas)
    // apenas border-left/right como barras verticais 1px; border-top/bottom como linhas horizontais
    border_left: bool,
    border_right: bool,
    border_top: bool,
    border_bottom: bool,
    border_color: i32,
    // line-height: multiplicador em centésimos (0 = default 16px; 100 = 16px; 200 = 32px, etc.)
    line_height_mul: u16,
    // flexbox (fatia 1): display:flex/inline-flex ativa container de eixo
    // unico row. justify_content: 0=flex-start, 1=center, 2=flex-end,
    // 3=space-between. O justify real e' aplicado por INSERCAO de espacos
    // no flush da linha (nao pelo align de draw); ver Layout::flex_justify_line.
    is_flex: bool,
    justify_content: u8,
}
const STYLE_ZERO: Style = Style { fg: -1, bg: -1, bold: false, hide: false, align: 0, scale: 0, indent: 0, width_chars: 0, margin_top_lines: 0, margin_bottom_lines: 0, border_left: false, border_right: false, border_top: false, border_bottom: false, border_color: -1, line_height_mul: 0, is_flex: false, justify_content: 0 };

#[derive(Clone, Copy)]
struct ElemInfo {
    tag: [u8; 16],
    tag_len: u8,
    cls: [u8; 64],
    cls_len: u8,
    id: [u8; 48],
    id_len: u8,
    hidden: bool,
    style: Style,
    child_count: u16,
    is_first: bool,
    is_last: bool,
    block_border_start_line: usize, // para border-bottom no lay_pop
}
const ELEM_ZERO: ElemInfo = ElemInfo {
    tag: [0; 16], tag_len: 0, cls: [0; 64], cls_len: 0, id: [0; 48], id_len: 0,
    hidden: false, style: STYLE_ZERO, child_count: 0, is_first: false, is_last: false,
    block_border_start_line: 0,
};

struct Layout {
    width_chars: usize,
    cur_line: usize,
    cur_len: usize,
    cur_kind: u8,
    link_active: i32,
    seg_start: usize,
    seg_line: usize,
    seg_fg: i32,
    input_active: i32,
    form_action: [u8; 256],
    form_action_len: usize,
    form_idx: i32,
    form_counter: i32,
    form_method_post: bool,
    pre: bool,
    pending_space: bool,
    eff_width: usize,
    stack: [ElemInfo; 24],
    siblings_buf: [[ElemInfo; 16]; 24],
    siblings_count: [usize; 24],
    depth: usize,
    cur_style: Style,
    hidden_depth: usize,
    bq_depth: usize,
    list_depth: usize,
    li_counter: i32,
    prev_blank: bool,
    // pending border-bottom para linha ainda não flushada (cur_len>0 no pop)
    pending_border_bottom: bool,
    pending_border_bottom_line: usize,
    pending_border_bottom_color: u32,
    // tabelas em grade (pre-scan ncols)
    table_col_w: usize,
    table_cell_idx: usize,
    // flexbox fatia 1: grupo de ITENS FLEX DA LINHA corrente. start/end sao
    // offsets absolutos em chars dentro de LINES[cur_line].text (antes da
    // insercao de justify). O grupo e' line-scoped: flex_justify_line() aplica
    // os espacos no flush e flex_after_flush_split() reinicia (com split do
    // item que cruza a quebra). Max FLEX_MAX_ITEMS itens por linha; acima
    // disso os itens excedentes NAO sao registrados e fluem como inline comum
    // (comportamento atual) — limitacao declarada desta fatia.
    flex_n: u8,
    flex_justify: u8,
    flex_owner: usize,  // indice na stack do container flex dono; FLEX_NO_OWNER = nenhum
    flex_open: u8,      // indice do item ainda aberto (fim pendente); FLEX_NO_OPEN = nenhum
    flex_start: [u8; FLEX_MAX_ITEMS],
    flex_end: [u8; FLEX_MAX_ITEMS],
    flex_elem: [usize; FLEX_MAX_ITEMS],
}
const FLEX_MAX_ITEMS: usize = 16;
const FLEX_NO_OPEN: u8 = 255;
const FLEX_NO_OWNER: usize = usize::MAX;
impl Layout {
    /// Largura util: menor width do stack (cap), respeitando escala.
    fn apply_eff_width(&mut self) {
        let mut wc = self.width_chars.max(8);
        for e in &self.stack[..self.depth] {
            if e.style.width_chars > 0 {
                let w = e.style.width_chars as usize;
                if w < wc { wc = w; }
            }
        }
        if self.cur_style.scale == 2 || self.cur_kind == 1 {
            wc = (wc / 2).max(8);
        }
        self.eff_width = wc;
    }
    /// Flex fatia 1, etapa 1: verdadeiro se o elemento do tag em processamento
    /// e' FILHO DIRETO de um container `display:flex` (eixo row unico).
    ///
    /// Chamar DEPOIS de lay_push (tag de abertura) ou lay_pop (fechamento),
    /// pois e' isso que define quem e' o topo/ pai:
    /// - abertura apos push: o elemento esta' em stack[depth-1] e o pai em
    ///   stack[depth-2];
    /// - fechamento apos pop: lay_pop reduz depth para o indice do elemento
    ///   fechado, entao o pai continua em stack[depth-1].
    ///
    /// Nao existe estado flex global no Layout: o container e' apenas um
    /// ElemInfo com style.is_flex na stack. Logo, flex aninhado funciona e
    /// fechar o container interno revela/restaura o pai automaticamente
    /// (ponto 2 da auditoria Iceman). Tags void/skip nao passam por
    /// push/pop e nao devem chamar este helper.
    fn flex_item_boundary(&self, closing: bool) -> bool {
        if closing {
            self.depth > 0 && self.stack[self.depth - 1].style.is_flex
        } else {
            self.depth >= 2 && self.stack[self.depth - 2].style.is_flex
        }
    }
    /// Reseta o grupo de fronteiras da linha (nao mexe no buffer).
    fn flex_reset_group(&mut self) {
        self.flex_n = 0;
        self.flex_justify = 0;
        self.flex_owner = FLEX_NO_OWNER;
        self.flex_open = FLEX_NO_OPEN;
        self.flex_start = [0; FLEX_MAX_ITEMS];
        self.flex_end = [0; FLEX_MAX_ITEMS];
        self.flex_elem = [FLEX_NO_OWNER; FLEX_MAX_ITEMS];
    }
    /// Abertura de container flex: o container passa a ser o dono de um grupo
    /// novo (a lista e' line-scoped). Se um grupo de ancestral ja' tinha itens
    /// na mesma linha, eles deixam de ser redistribuidos (limitacao: flex
    /// aninhado compartilhando a MESMA linha nao compoe justifies; o estado do
    /// ancestral na stack nao e' perdido e ele volta a valer apos o pop).
    fn flex_on_container_push(&mut self, container_idx: usize, justify: u8) {
        self.flex_reset_group();
        self.flex_owner = container_idx;
        self.flex_justify = justify;
    }
    /// Registra um filho direto (nao-flex) do container flex corrente.
    /// `item_idx` = indice do elemento-item na stack (stack[item_idx]).
    fn flex_register_item(&mut self, parent_idx: usize, justify: u8, item_idx: usize, at_char: usize) {
        if self.flex_n == 0 {
            // primeiro item do grupo: captura dono/justify do container
            self.flex_owner = parent_idx;
            self.flex_justify = justify;
        }
        if self.flex_owner != parent_idx {
            // grupo ja' pertence a outro container (ancestral/inner na mesma
            // linha): nao mistura fronteiras; o item segue como inline comum.
            return;
        }
        let n = self.flex_n as usize;
        if n >= FLEX_MAX_ITEMS {
            // estouro de 16 itens/linha: comportamento atual para os demais
            return;
        }
        let p = at_char.min(255) as u8;
        self.flex_start[n] = p;
        self.flex_end[n] = p;
        self.flex_elem[n] = item_idx;
        self.flex_open = n as u8;
        self.flex_n = (n + 1) as u8;
    }
    /// Fecha a fronteira do item cujo elemento stack e' `elem_idx` (no pop).
    fn flex_close_item(&mut self, elem_idx: usize, at_char: usize) {
        let n = self.flex_n as usize;
        for k in 0..n {
            if self.flex_elem[k] == elem_idx {
                self.flex_end[k] = at_char.min(255) as u8;
                if self.flex_open == k as u8 {
                    self.flex_open = FLEX_NO_OPEN;
                }
                break;
            }
        }
    }
    /// Justifica a linha corrente INSERINDO espacos no buffer (chamado no
    /// flush, antes de cur_line/cur_len resetarem). Move bytes de tras para
    /// frente e desloca x0/x1 dos SEGS a direita de cada ponto de insercao
    /// pelo deslocamento acumulado em chars x 8 (SEG e' guardado em PX).
    ///
    /// Regras (fatia 1): center = free/2 no inicio do grupo; flex-end = free
    /// no inicio; space-between = free/(n-1) gaps entre itens (resto nos
    /// ultimos gaps); n<=1 em space-between cai em start. Folga <=0 nao muda.
    /// O `indent` da linha e' desenhado a parte (ln.indent -> ind_px) e NAO
    /// vive no buffer, entao inserir no char 0 ja' fica "apos o indent".
    fn flex_justify_line(&mut self, ln: &mut PageLine) {
        let n = self.flex_n as usize;
        if n == 0 { return; }
        // item ainda aberto (cruzou o flush): fecha o fragmento no fim da linha
        if self.flex_open != FLEX_NO_OPEN {
            let k = self.flex_open as usize;
            if k < n {
                self.flex_end[k] = (self.cur_len.min(255)) as u8;
            }
        }
        let content_len = (ln.len as usize).min(self.cur_len);
        // teto real do buffer (192) e do wrap hard (190): nunca estourar.
        let cap = ln.text.len().saturating_sub(2);
        let target_w = self.eff_width.min(cap);
        let free = target_w.saturating_sub(content_len);
        if free == 0 { return; }

        // Monta insercoes (posicao original em chars, qtd de espacos),
        // ordenadas por posicao crescente.
        let mut ins_p: [usize; FLEX_MAX_ITEMS] = [0; FLEX_MAX_ITEMS];
        let mut ins_g: [usize; FLEX_MAX_ITEMS] = [0; FLEX_MAX_ITEMS];
        let mut ni = 0usize;
        let j = self.flex_justify;
        if j == 1 {
            // center: free/2 no inicio do grupo (primeira fronteira)
            let anchor = self.flex_start[0] as usize;
            let g = free / 2;
            if g > 0 && ni < FLEX_MAX_ITEMS { ins_p[ni]=anchor; ins_g[ni]=g; ni+=1; }
        } else if j == 2 {
            // flex-end: todo free no inicio do grupo
            let anchor = self.flex_start[0] as usize;
            if free > 0 && ni < FLEX_MAX_ITEMS { ins_p[ni]=anchor; ins_g[ni]=free; ni+=1; }
        } else if j == 3 && n >= 2 {
            // space-between: free dividido em (n-1) gaps; resto nos ultimos
            let gaps = n - 1;
            let base = free / gaps;
            let rem = free % gaps;
            for gi in 0..gaps {
                // gap gi fica ANTES do item gi+1
                let p = self.flex_start[gi + 1] as usize;
                let extra = if gi >= gaps - rem { 1 } else { 0 };
                let g = base + extra;
                if g > 0 && ni < FLEX_MAX_ITEMS { ins_p[ni]=p; ins_g[ni]=g; ni+=1; }
            }
        }
        // j==0 flex-start (ou space-between com n==1): sem insercao.
        if ni == 0 { return; }

        // Aplica de TRAS PARA FRENTE para posicoes originais permanecerem validas.
        let mut len = content_len;
        unsafe {
            for ii in (0..ni).rev() {
                let p = ins_p[ii].min(len);
                let g = ins_g[ii];
                if len + g > cap { continue; }
                // memmove manual: text[p..len] -> text[p+g..len+g]
                let mut i = len;
                while i > p {
                    i -= 1;
                    ln.text[i + g] = ln.text[i];
                }
                for k in 0..g { ln.text[p + k] = b' '; }
                len += g;
                // desloca SEGS da linha com inicio >= p pelo gap (px = chars*8)
                let shift = (g as i32) * 8;
                for s in 0..N_SEGS {
                    if SEGS[s].line == self.cur_line as i32 && SEGS[s].x0 / 8 >= p as i32 {
                        SEGS[s].x0 += shift;
                        SEGS[s].x1 += shift;
                    }
                }
            }
        }
        ln.len = len as u16;
    }
    /// Apos o flush: se o item aberto cruzou a quebra, reabre fronteira em 0
    /// na linha nova; senao descarta o grupo (a linha ja' foi justificada).
    fn flex_after_flush_split(&mut self) {
        if self.flex_open != FLEX_NO_OPEN && self.flex_n > 0 {
            // o mesmo item continua: novo grupo de 1 fronteira [0,0]
            let elem = self.flex_elem[self.flex_open as usize];
            let justify = self.flex_justify;
            let owner = self.flex_owner;
            self.flex_reset_group();
            self.flex_justify = justify;
            self.flex_owner = owner;
            self.flex_n = 1;
            self.flex_open = 0;
            self.flex_start[0] = 0;
            self.flex_end[0] = 0;
            self.flex_elem[0] = elem;
        } else {
            // preserva owner/justify do container para itens seguintes da
            // MESMA linha apos flush causado por margem entre itens? A linha
            // mudou; o proximo item comeca grupo novo. Limpa tudo; o registro
            // do proximo item recaptura do estilo do pai.
            self.flex_reset_group();
        }
    }
    fn flush_line(&mut self) {
        unsafe {
            if self.cur_line < MAX_LINES {
                let ln = &mut LINES[self.cur_line];
                while self.cur_len > 0 && ln.text[self.cur_len - 1] == b' ' {
                    self.cur_len -= 1;
                }
                ln.len = self.cur_len as u16;
                ln.kind = self.cur_kind;

                // Flex fatia 1: justify real por insercao de espacos no buffer
                // (e shift de SEGS), antes de bordas/desenho. So' atua se a
                // linha tem itens flex registrados.
                self.flex_justify_line(ln);

                // border-left/right: OR sobre toda a stack (ancestral persiste nos filhos)
                let mut has_left = false;
                let mut has_right = false;
                for d in 0..self.depth {
                    let s = self.stack[d].style;
                    if s.border_left { has_left = true; }
                    if s.border_right { has_right = true; }
                }
                ln.border_left = has_left;
                ln.border_right = has_right;

                // border-top: apenas na primeira linha do elemento atual (topo da stack)
                let style_top = self.cur_style;
                let is_first_line = if self.depth > 0 {
                    let elem = &self.stack[self.depth - 1];
                    self.cur_line == elem.block_border_start_line
                } else { false };
                ln.border_top = style_top.border_top && is_first_line;

                // border-bottom: consuma pendente se esta for a linha alvo
                if self.pending_border_bottom && self.cur_line == self.pending_border_bottom_line {
                    ln.border_bottom = true;
                    ln.border_color = self.pending_border_bottom_color;
                    // desarma
                    self.pending_border_bottom = false;
                } else {
                    ln.border_bottom = false;
                    // border_color: mais interno na stack com color>=0, senão 0
                    let mut bc = 0u32;
                    for d in (0..self.depth).rev() {
                        let c = self.stack[d].style.border_color;
                        if c >= 0 { bc = c as u32; break; }
                    }
                    ln.border_color = bc;
                }
            }
            // line-height: usa o multiplicador do estilo atual (16px * mul / 100), clamp 8..64
            let mul = self.cur_style.line_height_mul;
            let lh = if mul > 0 { ((16 * mul as i32) / 100).clamp(8, 64) as u8 } else { 16 };
            unsafe { LINES[self.cur_line].line_height = lh; }
            self.cur_line += 1;
            self.cur_len = 0;
            self.cur_kind = 0;
            self.pending_space = false;
            // flex: item que cruzou o flush reabre fronteira em 0 na linha nova
            self.flex_after_flush_split();
            self.apply_eff_width();
        }
    }
    fn seg_begin(&mut self) {
        if self.link_active >= 0 || self.input_active >= 0 {
            self.seg_start = self.cur_len;
            self.seg_line = self.cur_line;
        }
    }
    fn seg_end(&mut self) {
        if (self.link_active >= 0 || self.input_active >= 0) && self.cur_len > self.seg_start {
            unsafe {
                if N_SEGS < MAX_SEGS && self.seg_line == self.cur_line {
                    SEGS[N_SEGS] = Seg {
                        line: self.cur_line as i32,
                        x0: self.seg_start as i32 * 8,
                        x1: self.cur_len as i32 * 8,
                        link: self.link_active,
                        fg: self.seg_fg,
                        input_id: self.input_active,
                    };
                    N_SEGS += 1;
                }
                // T2: texto visivel do <a> para o registro DOM (1o segmento
                // vence em links que quebram linha)
                if self.link_active >= 0 && self.seg_line == self.cur_line {
                    let li = self.seg_line.min(MAX_LINES - 1);
                    let s0 = self.seg_start.min(LINES[li].text.len());
                    let e0 = self.cur_len.min(LINES[li].text.len());
                    if e0 > s0 {
                        dom_link_text(self.link_active, &LINES[li].text[s0..e0]);
                    }
                }
            }
        }
        self.link_active = -1;
        self.input_active = -1;
        self.seg_fg = -1;
    }
    fn newline(&mut self) {
        if self.hidden_depth > 0 {
            self.pending_space = false;
            return;
        }
        // colapsa linhas vazias consecutivas (max. 1 em branco fora
        // de <pre>): fronteiras de bloco vazias nao empilham
        let empty = self.cur_len == 0;
        self.seg_end();
        if empty && self.prev_blank && !self.pre {
            return;
        }
        self.flush_line();
        self.prev_blank = empty;
    }
    /// Quebra forcada (espaco reservado de imagem): nao colapsa.
    fn newline_force(&mut self) {
        if self.hidden_depth > 0 {
            self.pending_space = false;
            return;
        }
        self.seg_end();
        self.flush_line();
        self.prev_blank = true;
    }
    /// Emite N linhas em branco com colapso de margens correto:
    /// - is_top && cur_line == 0: ignora (primeiro bloco: margin-top = 0)
    /// - hidden_depth > 0: ignora (elemento oculto zera margens)
    /// - pre mode: NÃO colapsa — emite todas as `lines`
    /// - caso geral: conta linhas brancas consecutivas JÁ EXISTENTES no fim do conteúdo
    ///   (varre LINES para trás a partir de cur_line-1; se cur_len>0, existing=0 pois
    ///   a linha atual ainda não é branca). Emite exatamente max(0, lines - existing).
    ///   Respeita MAX_LINES via flush_line. Atualiza prev_blank como flush_line já faz.
    fn emit_margin_lines(&mut self, lines: u8, is_top: bool) {
        if self.hidden_depth > 0 || lines == 0 { return; }
        if is_top && self.cur_line == 0 { return; } // primeiro bloco: margin-top = 0

        // Conta linhas brancas consecutivas JÁ EXISTENTES no fim do conteúdo renderizado
        let mut existing = 0usize;
        if self.cur_len == 0 {
            // linha atual está vazia: pode ser parte da sequência de brancas
            // varre LINES para trás a partir de cur_line-1 (já flushadas)
            let mut li = self.cur_line;
            if li > 0 { li -= 1; }
            while li < MAX_LINES && li > 0 {
                unsafe { if LINES[li].len == 0 { existing += 1; } else { break; } }
                li -= 1;
            }
            // a linha atual (vazia) também conta se vamos flushar agora
            // mas NÃO somamos aqui; o flush_line vai criar a próxima
        } else {
            existing = 0; // linha atual tem conteúdo -> nenhuma branca "pronta"
        }

        if self.pre {
            // modo pre: NÃO colapsa, emite todas as lines
            let mut remaining = lines as usize;
            while remaining > 0 && self.cur_line < MAX_LINES {
                self.seg_end();
                self.flush_line();
                remaining -= 1;
            }
            return;
        }

        let needed = lines as usize;
        if needed <= existing { return; } // colapso: maior já existe

        let to_emit = needed - existing;
        let mut remaining = to_emit;
        while remaining > 0 && self.cur_line < MAX_LINES {
            self.seg_end();
            self.flush_line(); // prev_blank = true já feito dentro de flush_line
            remaining -= 1;
        }
    }
    fn emit_char(&mut self, c: u8) {
        unsafe {
            if self.cur_line >= MAX_LINES {
                return;
            }
            if !self.pre {
                if self.pending_space && self.cur_len > 0 {
                    if self.cur_len + 1 >= self.eff_width {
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
                if self.link_active >= 0 || self.input_active >= 0 {
                    self.seg_start = 0;
                    self.seg_line = self.cur_line;
                }
            }
            self.put(c);
        }
    }
    fn put(&mut self, c: u8) {
        self.prev_blank = false;
        unsafe {
            if self.hidden_depth > 0 {
                return;
            }
            if self.cur_line < MAX_LINES && self.cur_len < 191 {
                if self.cur_len == 0 {
                    let ln = &mut LINES[self.cur_line];
                    ln.fg = if self.cur_style.fg >= 0 {
                        self.cur_style.fg as u32
                    } else if self.link_active >= 0 || self.input_active >= 0 {
                        0x2266DD
                    } else {
                        0x111111
                    };
                    if self.cur_style.bg >= 0 {
                        ln.bg = self.cur_style.bg as u32;
                        ln.has_bg = true;
                    } else {
                        ln.bg = 0xFFFFFF;
                        ln.has_bg = false;
                    }
                    ln.bold = self.cur_style.bold;
                    ln.align = if self.cur_style.align == 0 { 1 } else { self.cur_style.align };
                    ln.indent = (((self.bq_depth * 3 + self.list_depth * 2) as u8).saturating_add(self.cur_style.indent)).min(32);
                    ln.scale = if self.cur_style.scale == 0 { 1 } else { self.cur_style.scale };
                    if ln.scale == 2 || self.cur_kind == 1 {
                        self.eff_width = (self.width_chars / 2).max(8);
                    }
                }
                LINES[self.cur_line].text[self.cur_len] = c;
                self.cur_len += 1;
            }
        }
    }
    fn emit_word(&mut self, w: &[u8]) {
        if self.hidden_depth > 0 {
            self.pending_space = false;
            return;
        }
        // quebra por palavra: cada char passa por emit_char (wrap simples)
        if !self.pre && self.pending_space && self.cur_len > 0 {
            self.pending_space = false;
            if self.cur_len + 1 + w.len() > self.eff_width {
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
                if self.link_active >= 0 || self.input_active >= 0 {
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

/// Atributo `id` HTML por tokens (nao confunde com `data-id`).
fn elem_dom_id(attrs: &[u8]) -> &[u8] {
    let is_sp = |c: u8| c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' || c == 0x0c;
    let mut p = 0usize;
    while p < attrs.len() {
        while p < attrs.len() && (is_sp(attrs[p]) || attrs[p] == b'/') { p += 1; }
        if p >= attrs.len() { break; }
        let ns = p;
        while p < attrs.len() && !is_sp(attrs[p]) && attrs[p] != b'=' && attrs[p] != b'/' && attrs[p] != b'>' { p += 1; }
        if p == ns { p += 1; continue; }
        let aname = &attrs[ns..p];
        while p < attrs.len() && is_sp(attrs[p]) { p += 1; }
        let val: &[u8] = if p < attrs.len() && attrs[p] == b'=' {
            p += 1;
            while p < attrs.len() && is_sp(attrs[p]) { p += 1; }
            if p < attrs.len() && (attrs[p] == b'"' || attrs[p] == b'\'') {
                let q = attrs[p];
                p += 1;
                let vs = p;
                while p < attrs.len() && attrs[p] != q { p += 1; }
                let v = &attrs[vs..p];
                if p < attrs.len() { p += 1; }
                v
            } else {
                let vs = p;
                while p < attrs.len() && !is_sp(attrs[p]) && attrs[p] != b'>' { p += 1; }
                &attrs[vs..p]
            }
        } else {
            &[]
        };
        if eq_ci(aname, b"id") { return val; }
    }
    &[]
}

fn copy_dom_id(attrs: &[u8], out: &mut [u8; 32]) -> u8 {
    let v = elem_dom_id(attrs);
    let n = v.len().min(32);
    out[..n].copy_from_slice(&v[..n]);
    n as u8
}

fn utf8_to_latin1(b: &[u8], i: usize) -> (u8, usize) {
    let c = b[i];
    if c < 0x80 { return (if c >= 32 { c } else { b' ' }, 1); }
    if c >= 0xC2 && c <= 0xDF && i + 1 < b.len() {
        let c2 = b[i+1];
        if c2 & 0xC0 == 0x80 {
            let cp = (((c & 0x1F) as u16) << 6) | ((c2 & 0x3F) as u16);
            if cp <= 0xFF { return (cp as u8, 2); }
        }
    }
    if c >= 0xE0 && c <= 0xEF && i + 2 < b.len() {
        let c2=b[i+1]; let c3=b[i+2];
        if (c2 & 0xC0)==0x80 && (c3 & 0xC0)==0x80 {
            let cp = (((c & 0x0F) as u32) << 12) | (((c2 & 0x3F) as u32) << 6) | ((c3 & 0x3F) as u32);
            let m = match cp {
                0x2018|0x2019|0x201A|0x2032 => b'\'',
                0x201C|0x201D|0x201E|0x2033 => b'"',
                0x2013|0x2014|0x2212 => b'-',
                0x2022|0x00B7 => b'*',
                0x2026 => b'.',
                0x00A0 => 0xA0,
                _ => b'?',
            };
            return (m, 3);
        }
    }
    if c >= 0xF0 && c <= 0xF4 && i + 3 < b.len() { return (b'?', 4); }
    (b'?', 1)
}

/// Decodifica entidades de UMA palavra p/ `out`; devolve o tamanho.
fn decode_word(raw: &[u8], out: &mut [u8; 256]) -> usize {
    let mut wn = 0usize;
    let mut k = 0usize;
    while k < raw.len() {
        let c = raw[k];
        if c == b'&' {
            let mut e = k + 1;
            while e < raw.len() && e - k < 12 && raw[e] != b';' {
                e += 1;
            }
            if e < raw.len() && raw[e] == b';' {
                let ent = &raw[k + 1..e];
                let rep: u8 = if eq_ci(ent, b"amp") { b'&'
                } else if eq_ci(ent, b"lt") { b'<'
                } else if eq_ci(ent, b"gt") { b'>'
                } else if eq_ci(ent, b"quot") { b'"'
                } else if eq_ci(ent, b"apos") { b'\''
                } else if eq_ci(ent, b"nbsp") { 0xA0
                } else if eq_ci(ent, b"ccedil") { 0xE7
                } else if eq_ci(ent, b"Ccedil") { 0xC7
                } else if eq_ci(ent, b"atilde") { 0xE3
                } else if eq_ci(ent, b"otilde") { 0xF5
                } else if eq_ci(ent, b"aacute") { 0xE1
                } else if eq_ci(ent, b"eacute") { 0xE9
                } else if eq_ci(ent, b"iacute") { 0xED
                } else if eq_ci(ent, b"oacute") { 0xF3
                } else if eq_ci(ent, b"uacute") { 0xFA
                } else if eq_ci(ent, b"acirc") { 0xE2
                } else if eq_ci(ent, b"ecirc") { 0xEA
                } else if eq_ci(ent, b"ocirc") { 0xF4
                } else if eq_ci(ent, b"agrave") { 0xE0
                } else if eq_ci(ent, b"uuml") { 0xFC
                } else if ent.first() == Some(&b'#') {
                    let mut v: u32 = 0;
                    let mut okd = false;
                    if ent.len() > 2 && (ent[1] == b'x' || ent[1] == b'X') {
                        okd = true;
                        for &dc in &ent[2..] {
                            let d = if dc>=b'0'&&dc<=b'9' { (dc-b'0') as u32 }
                                else if dc>=b'a'&&dc<=b'f' { (dc-b'a'+10) as u32 }
                                else if dc>=b'A'&&dc<=b'F' { (dc-b'A'+10) as u32 }
                                else { okd=false; 0 };
                            v = v*16 + d;
                        }
                    } else {
                        okd = ent.len() > 1;
                        for &dc in &ent[1..] {
                            if dc.is_ascii_digit() { v = v * 10 + (dc - b'0') as u32; }
                            else { okd = false; }
                        }
                    }
                    if okd && v >= 32 && v <= 0xFF { v as u8 } else if okd { b'?' } else { b'?' }
                } else {
                    b'?'
                };
                if wn < out.len() { out[wn] = rep; wn += 1; }
                k = e + 1;
                continue;
            }
        }
        if c >= 0x80 {
            let (ch, adv) = utf8_to_latin1(raw, k);
            if wn < out.len() { out[wn] = ch; wn += 1; }
            k += adv;
            continue;
        }
        let cc = if c >= 32 && c < 127 { c } else if c == b'\t' { b' ' } else { b'?' };
        if wn < out.len() { out[wn] = cc; wn += 1; }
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


// ---------- CSS (subset): regras, parsing e cascata ----------
#[derive(Clone, Copy)]
struct CssRule {
    sel_tag: [u8; 24],
    sel_tag_len: u8,
    sel_cls: [u8; 32],
    sel_cls_len: u8,
    sel_id: [u8; 48],
    sel_id_len: u8,
    anc_tag: [u8; 24],
    anc_tag_len: u8,
    anc_cls: [u8; 32],
    anc_cls_len: u8,
    spec: u16,
    color: i32,
    bg: i32,
    bold: i8,  // -1 nenhum, 0 normal, 1 bold
    hide: i8,  // -1 nenhum, 0 mostra, 1 esconde
    align: i8, // -1 nenhum, 1 esq, 2 centro, 3 dir
    scale: i8, // -1 nenhum, 1 normal, 2 grande
    indent: i8, // -1 nenhum, senao colunas de indentacao
    width: i8, // -1 nenhum, senao largura em colunas (cap 120)
    anc_direct: u8, // 1 = combinador filho direto '>' (anc deve ser pai imediato)
    sel_pseudo: u8, // 0=nenhum, 1=hover(ignora), 2=first-child, 3=last-child
    anc_combinator: u8, // 0=descendente, 1='>' (filho direto), 2='+' (irmão adjacente), 3='~' (irmão geral)
    margin_top_lines: u8,
    margin_bottom_lines: u8,
    // bordas
    border_left: bool,
    border_right: bool,
    border_top: bool,
    border_bottom: bool,
    border_color: i32,
    line_height_mul: u16,
    // display:flex (tri-state: -1 nao declarado, 0 nao-flex, 1 flex)
    is_flex: i8,
    // justify-content (tri-state: -1 nao declarado; senao 0/1/2/3)
    justify_content: i8,
}
const CSS_RULE_ZERO: CssRule = CssRule {
    sel_tag: [0; 24], sel_tag_len: 0, sel_cls: [0; 32], sel_cls_len: 0,
    sel_id: [0; 48], sel_id_len: 0, anc_tag: [0; 24], anc_tag_len: 0,
    anc_cls: [0; 32], anc_cls_len: 0, spec: 0, color: -1, bg: -1,
    bold: -1, hide: -1, align: -1, scale: -1, indent: -1, width: -1,
    anc_direct: 0, sel_pseudo: 0, anc_combinator: 0,
    margin_top_lines: 0, margin_bottom_lines: 0,
    border_left: false, border_right: false, border_top: false, border_bottom: false, border_color: -1,
    line_height_mul: 0,
    is_flex: -1,
    justify_content: -1,
};
const MAX_CSS_RULES: usize = 128;
static mut CSS_RULES: [CssRule; MAX_CSS_RULES] = [CSS_RULE_ZERO; MAX_CSS_RULES];
static mut CSS_N: usize = 0;

fn css_trim(s: &[u8]) -> &[u8] {
    let mut a = 0usize;
    let mut b = s.len();
    while a < b && (s[a] == b' ' || s[a] == b'\t' || s[a] == b'\n' || s[a] == b'\r') { a += 1; }
    while b > a && (s[b - 1] == b' ' || s[b - 1] == b'\t' || s[b - 1] == b'\n' || s[b - 1] == b'\r' || s[b - 1] == b';') { b -= 1; }
    &s[a..b]
}
fn css_lower(s: &[u8], out: &mut [u8]) -> usize {
    let n = s.len().min(out.len());
    for i in 0..n { out[i] = tolower(s[i]); }
    n
}
fn hexval(c: u8) -> i32 {
    if c >= b'0' && c <= b'9' { (c - b'0') as i32 }
    else if c >= b'a' && c <= b'f' { (c - b'a' + 10) as i32 }
    else if c >= b'A' && c <= b'F' { (c - b'A' + 10) as i32 }
    else { -1 }
}
fn parse_percent_or_u8(s: &[u8]) -> i32 {
    let s = css_trim(s);
    let mut n: i32 = 0;
    let mut any = false;
    let mut i = 0usize;
    while i < s.len() && s[i].is_ascii_digit() { n = n.saturating_mul(10).saturating_add((s[i]-b'0') as i32); any=true; i+=1; }
    if !any { return -1; }
    if i < s.len() && s[i] == b'%' { return (n.min(100) * 255 / 100).min(255); }
    n.min(255)
}
fn parse_angle_deg(s: &[u8]) -> i32 {
    let s = css_trim(s);
    let mut n: i32 = 0;
    let mut any = false;
    let mut i = 0usize;
    let mut neg = false;
    if i < s.len() && s[i] == b'-' { neg = true; i += 1; }
    while i < s.len() && s[i].is_ascii_digit() { n = n.saturating_mul(10).saturating_add((s[i]-b'0') as i32); any=true; i+=1; }
    if !any { return 0; }
    if neg { n = -n; }
    // "turn" (0..1) -> graus; "rad" não suportado (raro) -> trata como graus
    if i + 3 < s.len() && eq_ci(&s[i..i+4], b"turn") { n = n.saturating_mul(360); }
    n
}
fn parse_percent_0_100(s: &[u8]) -> i32 {
    let s = css_trim(s);
    let mut n: i32 = 0;
    let mut any = false;
    let mut i = 0usize;
    while i < s.len() && s[i].is_ascii_digit() { n = n.saturating_mul(10).saturating_add((s[i]-b'0') as i32); any=true; i+=1; }
    if !any { return -1; }
    n.clamp(0, 100)
}
fn parse_alpha_0_1000(s: &[u8]) -> i32 {
    let s = css_trim(s);
    if s.is_empty() { return 1000; }
    let mut i = 0usize;
    let mut sign_neg = false;
    if i < s.len() && s[i] == b'+' { i += 1; }
    else if i < s.len() && s[i] == b'-' { sign_neg = true; i += 1; }
    let mut int_part: i32 = 0;
    let mut any = false;
    while i < s.len() && s[i].is_ascii_digit() { int_part = int_part.saturating_mul(10).saturating_add((s[i]-b'0') as i32); any = true; i += 1; }
    let mut frac: i32 = 0;
    let mut frac_div: i32 = 1;
    if i < s.len() && s[i] == b'.' {
        i += 1;
        while i < s.len() && s[i].is_ascii_digit() && frac_div < 1000 {
            frac = frac * 10 + (s[i]-b'0') as i32;
            frac_div *= 10;
            i += 1;
        }
    }
    if !any && frac_div == 1 { return 1000; }
    if i < s.len() && s[i] == b'%' {
        let v = int_part.clamp(0, 100);
        return if sign_neg { 0 } else { v * 10 };
    }
    let mut v = int_part.saturating_mul(1000).saturating_add(frac.saturating_mul(1000 / frac_div));
    if sign_neg { v = 0; }
    v.clamp(0, 1000)
}
fn compose_over_white(rgb: i32, alpha_0_1000: i32) -> i32 {
    if alpha_0_1000 >= 1000 { return rgb; }
    if alpha_0_1000 <= 0 { return -1; } // alpha==0 => transparente (consistente com 'transparent')
    let r = ((rgb >> 16) & 0xFF) as i32;
    let g = ((rgb >> 8) & 0xFF) as i32;
    let b = (rgb & 0xFF) as i32;
    let a = alpha_0_1000;
    let ia = 1000 - a;
    let nr = (r * a + 255 * ia + 500) / 1000;
    let ng = (g * a + 255 * ia + 500) / 1000;
    let nb = (b * a + 255 * ia + 500) / 1000;
    (nr.clamp(0,255) << 16) | (ng.clamp(0,255) << 8) | nb.clamp(0,255)
}
fn hsl_to_rgb(h_deg: i32, s_pct: i32, l_pct: i32) -> i32 {
    let mut h = h_deg % 360;
    if h < 0 { h += 360; }
    let s = s_pct.clamp(0, 100) * 10; // 0..1000
    let l = l_pct.clamp(0, 100) * 10; // 0..1000
    let c = (1000 - (2*l - 1000).abs()) * s / 1000; // 0..1000
    let hprime = (h * 1000) / 60; // 0..6000
    let x = c * (1000 - ((hprime % 2000) - 1000).abs()) / 1000;
    let (r1,g1,b1) = match hprime {
        0..=999 => (c, x, 0),
        1000..=1999 => (x, c, 0),
        2000..=2999 => (0, c, x),
        3000..=3999 => (0, x, c),
        4000..=4999 => (x, 0, c),
        _ => (c, 0, x),
    };
    let m = l - c/2;
    let r = ((r1 + m).clamp(0,1000) * 255 + 500) / 1000;
    let g = ((g1 + m).clamp(0,1000) * 255 + 500) / 1000;
    let b = ((b1 + m).clamp(0,1000) * 255 + 500) / 1000;
    (r.clamp(0,255) << 16) | (g.clamp(0,255) << 8) | b.clamp(0,255)
}
fn parse_color(raw: &[u8]) -> i32 {
    let mut v = css_trim(raw);
    // corta "!important"
    let mut i = 0usize;
    while i < v.len() {
        if v[i] == b'!' { v = css_trim(&v[..i]); break; }
        i += 1;
    }
    if v.is_empty() { return -1; }
    if v[0] == b'#' {
        if v.len() == 4 {
            let r = hexval(v[1]); let g = hexval(v[2]); let b = hexval(v[3]);
            if r < 0 || g < 0 || b < 0 { return -1; }
            return (r * 17) * 65536 + (g * 17) * 256 + (b * 17);
        }
        if v.len() == 7 {
            let mut n: i32 = 0;
            let mut k = 1usize;
            while k < 7 {
                let h = hexval(v[k]); let l = hexval(v[k + 1]);
                if h < 0 || l < 0 { return -1; }
                n = (n << 8) | (h * 16 + l);
                k += 2;
            }
            return n;
        }
        return -1;
    }
    if v.len() >= 4 && (eq_ci(&v[..4], b"rgba") || eq_ci(&v[..3], b"rgb")) {
        // rgb/rgba: suporta inteiros, % e alpha opcional (4o componente).
        // Alpha: compõe sobre branco (modelo sem canal alpha). alpha==0 => transparente.
        let mut parts: [[u8; 24]; 4] = [[0; 24]; 4];
        let mut plen: [usize; 4] = [0; 4];
        let mut pn: usize = 0;
        // extrai conteúdo dentro de (...)
        let mut start = 0usize;
        let mut end = v.len();
        let mut k = 0usize;
        while k < v.len() { if v[k] == b'(' { start = k + 1; break; } k += 1; }
        k = start;
        while k < v.len() { if v[k] == b')' { end = k; break; } k += 1; }
        // split por vírgula / espaços / '/'
        let mut j = start;
        while j < end && pn < 4 {
            while j < end && (v[j] == b' ' || v[j] == b'\t' || v[j] == b',' || v[j] == b'/') { j += 1; }
            if j >= end { break; }
            let s0 = j;
            while j < end && v[j] != b' ' && v[j] != b'\t' && v[j] != b',' && v[j] != b'/' { j += 1; }
            let n = (j - s0).min(24);
            parts[pn][..n].copy_from_slice(&v[s0..s0+n]);
            plen[pn] = n;
            pn += 1;
        }
        if pn >= 3 {
            let r = parse_percent_or_u8(&parts[0][..plen[0]]);
            let g = parse_percent_or_u8(&parts[1][..plen[1]]);
            let b = parse_percent_or_u8(&parts[2][..plen[2]]);
            if r >= 0 && g >= 0 && b >= 0 {
                let rgb = (r << 16) | (g << 8) | b;
                if pn >= 4 {
                    let a = parse_alpha_0_1000(&parts[3][..plen[3]]);
                    return compose_over_white(rgb, a);
                }
                return rgb;
            }
        }
        return -1;
    }
    if v.len() >= 4 && (eq_ci(&v[..4], b"hsla") || eq_ci(&v[..3], b"hsl")) {
        // hsl/hsla: h (deg) s% l% [ / alpha ]
        let mut parts: [[u8; 24]; 4] = [[0; 24]; 4];
        let mut plen: [usize; 4] = [0; 4];
        let mut pn: usize = 0;
        let mut start = 0usize;
        let mut end = v.len();
        let mut k = 0usize;
        while k < v.len() { if v[k] == b'(' { start = k + 1; break; } k += 1; }
        k = start;
        while k < v.len() { if v[k] == b')' { end = k; break; } k += 1; }
        let mut j = start;
        while j < end && pn < 4 {
            while j < end && (v[j] == b' ' || v[j] == b'\t' || v[j] == b',' || v[j] == b'/') { j += 1; }
            if j >= end { break; }
            let s0 = j;
            while j < end && v[j] != b' ' && v[j] != b'\t' && v[j] != b',' && v[j] != b'/' { j += 1; }
            let n = (j - s0).min(24);
            parts[pn][..n].copy_from_slice(&v[s0..s0+n]);
            plen[pn] = n;
            pn += 1;
        }
        if pn >= 3 {
            let h = parse_angle_deg(&parts[0][..plen[0]]);
            let s = parse_percent_0_100(&parts[1][..plen[1]]);
            let l = parse_percent_0_100(&parts[2][..plen[2]]);
            if s >= 0 && l >= 0 {
                let rgb = hsl_to_rgb(h, s, l);
                if pn >= 4 {
                    let a = parse_alpha_0_1000(&parts[3][..plen[3]]);
                    return compose_over_white(rgb, a);
                }
                return rgb;
            }
        }
        return -1;
    }
    let named: &[(&[u8], i32)] = &[
        (b"black", 0x000000), (b"white", 0xFFFFFF), (b"red", 0xFF0000),
        (b"green", 0x008000), (b"blue", 0x0000FF), (b"yellow", 0xFFFF00),
        (b"gray", 0x808080), (b"grey", 0x808080), (b"silver", 0xC0C0C0),
        (b"maroon", 0x800000), (b"purple", 0x800080), (b"fuchsia", 0xFF00FF),
        (b"magenta", 0xFF00FF), (b"lime", 0x00FF00), (b"olive", 0x808000),
        (b"navy", 0x000080), (b"teal", 0x008080), (b"aqua", 0x00FFFF),
        (b"cyan", 0x00FFFF), (b"orange", 0xFFA500), (b"pink", 0xFFC0CB),
        (b"brown", 0xA52A2A), (b"gold", 0xFFD700), (b"violet", 0xEE82EE),
        (b"indigo", 0x4B0082), (b"coral", 0xFF7F50), (b"salmon", 0xFA8072),
        (b"khaki", 0xF0E68C), (b"beige", 0xF5F5DC), (b"ivory", 0xFFFFF0),
        (b"lavender", 0xE6E6FA), (b"turquoise", 0x40E0D0), (b"tan", 0xD2B48C),
        (b"skyblue", 0x87CEEB), (b"darkblue", 0x00008B), (b"darkgreen", 0x006400),
        (b"darkred", 0x8B0000), (b"darkgray", 0xA9A9A9), (b"darkgrey", 0xA9A9A9),
        (b"lightblue", 0xADD8E6), (b"lightgray", 0xD3D3D3), (b"lightgrey", 0xD3D3D3),
        (b"lightgreen", 0x90EE90), (b"transparent", -1),
    ];
    for &(nm, val) in named {
        if eq_ci(v, nm) { return val; }
    }
    -1
}
fn parse_font_size(v: &[u8]) -> i8 {
    let v = css_trim(v);
    if eq_ci(v, b"xx-large") || eq_ci(v, b"x-large") || eq_ci(v, b"large") || eq_ci(v, b"larger") { return 2; }
    if eq_ci(v, b"xx-small") || eq_ci(v, b"x-small") || eq_ci(v, b"small") || eq_ci(v, b"medium") || eq_ci(v, b"smaller") { return 1; }
    // numero inicial (px/pt/em/%)
    let mut n: i32 = 0;
    let mut any = false;
    let mut k = 0usize;
    while k < v.len() && v[k].is_ascii_digit() {
        n = n * 10 + (v[k] - b'0') as i32;
        any = true;
        k += 1;
    }
    if !any { return -1; }
    if k < v.len() && v[k] == b'%' {
        return if n >= 150 { 2 } else { 1 };
    }
    if n >= 18 { 2 } else { 1 }
}
struct DeclTmp { color: i32, bg: i32, bold: i8, hide: i8, align: i8, scale: i8, indent: i8, width: i8, margin_top_lines: u8, margin_bottom_lines: u8, border_left: bool, border_right: bool, border_top: bool, border_bottom: bool, border_color: i32, line_height_mul: u16, is_flex: i8, justify_content: i8 }
fn parse_decls(block: &[u8], t: &mut DeclTmp) {
    let mut i = 0usize;
    while i < block.len() {
        let start = i;
        while i < block.len() && block[i] != b';' { i += 1; }
        let seg = css_trim(&block[start..i]);
        i += 1;
        let mut colon: Option<usize> = None;
        for (k, &c) in seg.iter().enumerate() {
            if c == b':' { colon = Some(k); break; }
        }
        let colon = match colon { Some(c) => c, None => continue };
        let prop = css_trim(&seg[..colon]);
        let val = css_trim(&seg[colon + 1..]);
        if prop.is_empty() || val.is_empty() { continue; }
        if eq_ci(prop, b"color") {
            let c = parse_color(val);
            if c >= 0 { t.color = c; } else if eq_ci(val, b"transparent") { t.color = 0x111111; }
        } else if eq_ci(prop, b"background-color") {
            let c = parse_color(val);
            if c >= 0 { t.bg = c; }
        } else if eq_ci(prop, b"background") {
            // primeiro token que parseia como cor
            let mut j = 0usize;
            while j < val.len() {
                while j < val.len() && (val[j] == b' ' || val[j] == b'\t') { j += 1; }
                let s0 = j;
                while j < val.len() && val[j] != b' ' && val[j] != b'\t' { j += 1; }
                if j > s0 {
                    let c = parse_color(&val[s0..j]);
                    if c >= 0 { t.bg = c; break; }
                }
            }
        } else if eq_ci(prop, b"font-weight") {
            if eq_ci(val, b"bold") || eq_ci(val, b"bolder") { t.bold = 1; }
            else if eq_ci(val, b"normal") || eq_ci(val, b"lighter") { t.bold = 0; }
            else {
                let mut n: i32 = 0; let mut any = false;
                for &c in val { if c.is_ascii_digit() { n = n * 10 + (c - b'0') as i32; any = true; } }
                if any { t.bold = if n >= 600 { 1 } else { 0 }; }
            }
        } else if eq_ci(prop, b"display") {
            // display:none esconde (hide). display:flex/inline-flex liga o
            // container flex row da fatia 1. Tri-state em is_flex: -1 nao
            // declarado, 0 display nao-flex declarado, 1 flex.
            t.hide = if eq_ci(val, b"none") { 1 } else { 0 };
            if eq_ci(val, b"flex") || eq_ci(val, b"inline-flex") {
                t.is_flex = 1;
            } else {
                // qualquer outro display (block/inline/none/...) declara
                // explicitamente NAO-flex; o default -1 so resta quando a
                // propriedade display nao aparece no bloco.
                t.is_flex = 0;
            }
        } else if eq_ci(prop, b"visibility") {
            if eq_ci(val, b"hidden") || eq_ci(val, b"collapse") { t.hide = 1; }
            else if eq_ci(val, b"visible") { t.hide = 0; }
        } else if eq_ci(prop, b"justify-content") {
            // Flex fatia 1: justify-content com campo PROPRIO (nao mexe no
            // text-align). Codigos em Style.justify_content:
            //   0 flex-start/start/left (default), 1 center,
            //   2 flex-end/end/right, 3 space-between.
            // O efeito visual e' insercao de espacos no flush da linha do
            // container (Layout::flex_justify_line), nunca alinhamento no draw.
            // Valor desconhecido cai em flex-start (0) declarado.
            if eq_ci(val, b"center") { t.justify_content = 1; }
            else if eq_ci(val, b"flex-end") || eq_ci(val, b"end") || eq_ci(val, b"right") { t.justify_content = 2; }
            else if eq_ci(val, b"space-between") { t.justify_content = 3; }
            else { t.justify_content = 0; } // flex-start/start/left
        } else if eq_ci(prop, b"text-align") {
            if eq_ci(val, b"center") { t.align = 2; }
            else if eq_ci(val, b"right") { t.align = 3; }
            else if eq_ci(val, b"left") || eq_ci(val, b"justify") { t.align = 1; }
        } else if eq_ci(prop, b"font-size") {
            let s = parse_font_size(val);
            if s > 0 { t.scale = s; }
        } else if eq_ci(prop, b"margin-left") || eq_ci(prop, b"padding-left") {
            // margem/padding esquerdo: soma ao indent (box model simplificado, colunas de 8px)
            let mut n: i32 = 0; let mut any = false;
            for &c in val { if c.is_ascii_digit() { n = n.saturating_mul(10).saturating_add((c - b'0') as i32); any = true; } else if any { break; } }
            if any {
                let cols = (n / 8).clamp(0, 24) as i8;
                t.indent = if t.indent < 0 { cols } else { t.indent.saturating_add(cols).min(24) };
            }
        } else if eq_ci(prop, b"margin-right") || eq_ci(prop, b"padding-right") {
            // sem indent direito no modelo; apenas não contamina o indent esquerdo
        } else if eq_ci(prop, b"margin-top") || eq_ci(prop, b"padding-top") {
            // margin-top/padding-top: px -> linhas (1 linha = 16px), clamp 0..4
            let mut n: i32 = 0; let mut any = false;
            for &c in val { if c.is_ascii_digit() { n = n.saturating_mul(10).saturating_add((c - b'0') as i32); any = true; } else if any { break; } }
            if any {
                let lines = (n / 16).clamp(0, 4) as u8;
                if eq_ci(prop, b"margin-top") { t.margin_top_lines = lines.saturating_add(t.margin_top_lines); }
                else { t.margin_top_lines = lines.saturating_add(t.margin_top_lines); } // padding soma à margin
            }
        } else if eq_ci(prop, b"margin-bottom") || eq_ci(prop, b"padding-bottom") {
            // margin-bottom/padding-bottom: px -> linhas (1 linha = 16px), clamp 0..4
            let mut n: i32 = 0; let mut any = false;
            for &c in val { if c.is_ascii_digit() { n = n.saturating_mul(10).saturating_add((c - b'0') as i32); any = true; } else if any { break; } }
            if any {
                let lines = (n / 16).clamp(0, 4) as u8;
                if eq_ci(prop, b"margin-bottom") { t.margin_bottom_lines = lines.saturating_add(t.margin_bottom_lines); }
                else { t.margin_bottom_lines = lines.saturating_add(t.margin_bottom_lines); } // padding soma à margin
            }
        } else if eq_ci(prop, b"border-left") || eq_ci(prop, b"border-right") || eq_ci(prop, b"border-top") || eq_ci(prop, b"border-bottom") {
            // border-*-width/style/color shorthand simples: se valor contém número >0 -> tem borda
            // cor: parse_color se houver; estilo: solid/dashed -> sólido (dashed = TODO)
            let mut has_width = false;
            for &c in val { if c.is_ascii_digit() { has_width = true; break; } }
            if has_width {
                if eq_ci(prop, b"border-left") { t.border_left = true; }
                else if eq_ci(prop, b"border-right") { t.border_right = true; }
                else if eq_ci(prop, b"border-top") { t.border_top = true; }
                else if eq_ci(prop, b"border-bottom") { t.border_bottom = true; }
                // tenta extrair cor do valor
                let color = parse_color(val);
                if color >= 0 { t.border_color = color; }
            }
        } else if eq_ci(prop, b"border") {
            // shorthand border: width style color (qualquer ordem)
            // detecta largura (número)
            let mut has_width = false;
            for &c in val { if c.is_ascii_digit() { has_width = true; break; } }
            if has_width {
                t.border_left = true; t.border_right = true; t.border_top = true; t.border_bottom = true;
                let color = parse_color(val);
                if color >= 0 { t.border_color = color; }
            }
        } else if eq_ci(prop, b"border-color") {
            let color = parse_color(val);
            if color >= 0 { t.border_color = color; }
        } else if eq_ci(prop, b"border-width") {
            let mut has_width = false;
            for &c in val { if c.is_ascii_digit() { has_width = true; break; } }
            if has_width {
                t.border_left = true; t.border_right = true; t.border_top = true; t.border_bottom = true;
            }
        } else if eq_ci(prop, b"border-style") {
            // solid/dashed -> sólido (dashed = TODO documentado)
            if contains_ci(val, b"solid") || contains_ci(val, b"dashed") {
                t.border_left = true; t.border_right = true; t.border_top = true; t.border_bottom = true;
            }
        } else if eq_ci(prop, b"border-left-width") || eq_ci(prop, b"border-right-width") || eq_ci(prop, b"border-top-width") || eq_ci(prop, b"border-bottom-width") {
            let mut has_width = false;
            for &c in val { if c.is_ascii_digit() { has_width = true; break; } }
            if has_width {
                if eq_ci(prop, b"border-left-width") { t.border_left = true; }
                else if eq_ci(prop, b"border-right-width") { t.border_right = true; }
                else if eq_ci(prop, b"border-top-width") { t.border_top = true; }
                else if eq_ci(prop, b"border-bottom-width") { t.border_bottom = true; }
            }
        } else if eq_ci(prop, b"border-left-color") || eq_ci(prop, b"border-right-color") || eq_ci(prop, b"border-top-color") || eq_ci(prop, b"border-bottom-color") {
            let color = parse_color(val);
            if color >= 0 { t.border_color = color; }
        } else if eq_ci(prop, b"border-left-style") || eq_ci(prop, b"border-right-style") || eq_ci(prop, b"border-top-style") || eq_ci(prop, b"border-bottom-style") {
            if contains_ci(val, b"solid") || contains_ci(val, b"dashed") {
                if eq_ci(prop, b"border-left-style") { t.border_left = true; }
                else if eq_ci(prop, b"border-right-style") { t.border_right = true; }
                else if eq_ci(prop, b"border-top-style") { t.border_top = true; }
                else if eq_ci(prop, b"border-bottom-style") { t.border_bottom = true; }
            }
        } else if eq_ci(prop, b"line-height") {
            // line-height: unitless multiplier (ex.: 1.5) ou px
            // parse como multiplicador em centésimos: 1.5 -> 150; 2 -> 200; 16px -> 100
            let mut n: i32 = 0; let mut any = false; let mut neg = false;
            for &c in val {
                if c == b'-' && !any { neg = true; }
                else if c.is_ascii_digit() { n = n.saturating_mul(10).saturating_add((c - b'0') as i32); any = true; }
                else if c == b'.' && any { /* parte fracionária - já tratada pela multiplicação */ }
                else if any { break; }
            }
            if any {
                let mul = if n >= 1000 { 1000 } else if n < 0 { 0 } else { n };
                if neg { t.line_height_mul = 0; } else { t.line_height_mul = mul as u16; }
            }
        } else if eq_ci(prop, b"margin") || eq_ci(prop, b"padding") {
            // shorthand: 1-4 valores. "auto" em horizontal centraliza.
            if contains_ci(val, b"auto") { t.align = 2; }
            // coleta até 4 números na ordem
            let mut nums: [i32; 4] = [0; 4];
            let mut nn: usize = 0;
            let mut k = 0usize;
            while k < val.len() && nn < 4 {
                while k < val.len() && (val[k] == b' ' || val[k] == b'\t' || val[k] == b',') { k += 1; }
                if k >= val.len() { break; }
                // token
                let s0 = k;
                while k < val.len() && val[k] != b' ' && val[k] != b'\t' && val[k] != b',' { k += 1; }
                let tok = &val[s0..k];
                // número?
                let mut n: i32 = 0; let mut any = false; let mut neg = false; let mut ti = 0usize;
                if ti < tok.len() && tok[ti] == b'-' { neg = true; ti += 1; }
                while ti < tok.len() && tok[ti].is_ascii_digit() { n = n.saturating_mul(10).saturating_add((tok[ti]-b'0') as i32); any=true; ti+=1; }
                if any { if neg { n = 0; } nums[nn] = n; nn += 1; }
                else if eq_ci(tok, b"auto") { nums[nn] = -999; nn += 1; } // marcador
            }
            let left_px = match nn {
                1 => nums[0],
                2 => nums[1],
                3 => nums[1],
                4 => nums[3],
                _ => -1,
            };
            if left_px >= 0 {
                let cols = (left_px / 8).clamp(0, 24) as i8;
                // combina com indent existente (ex.: padding+margin) por soma saturada
                t.indent = if t.indent < 0 { cols } else { t.indent.saturating_add(cols).min(24) };
            }
            // shorthand vertical: extrai top/bottom dos nums capturados
            // 1 valor: top=bottom=nums[0]
            // 2 valores: top=bottom=nums[0] (vertical), left/right=nums[1]
            // 3 valores: top=nums[0], horizontal=nums[1], bottom=nums[2]
            // 4 valores: top=nums[0], right=nums[1], bottom=nums[2], left=nums[3]
            if nn >= 1 {
                let top_px = nums[0];
                if top_px >= 0 {
                    let lines = (top_px / 16).clamp(0, 4) as u8;
                    t.margin_top_lines = lines.saturating_add(t.margin_top_lines);
                }
            }
            let bottom_px = match nn {
                1 => nums[0],
                2 => nums[0],
                3 => nums[2],
                4 => nums[2],
                _ => -1,
            };
            if bottom_px >= 0 {
                let lines = (bottom_px / 16).clamp(0, 4) as u8;
                t.margin_bottom_lines = lines.saturating_add(t.margin_bottom_lines);
            }
        } else if eq_ci(prop, b"width") || eq_ci(prop, b"max-width") {
            // px -> colunas de 8px; % tratado como largura relativa
            // aproximada (pct do texto); clamp 1..120
            let mut n: i32 = 0; let mut any = false;
            for &c in val { if c.is_ascii_digit() { n = n.saturating_mul(10).saturating_add((c - b'0') as i32); any = true; } else if any { break; } }
            if any {
                let is_pct = val.iter().any(|&c| c == b'%');
                let cols = if is_pct { (n * 8 / 100).clamp(1, 120) } else { (n / 8).clamp(1, 120) };
                t.width = cols as i8;
            }
        } else if eq_ci(prop, b"font") {
            // shorthand: so' aproveita um tamanho reconhecivel no valor
            let s = parse_font_size(val);
            if s > 0 { t.scale = s; }
            if contains_ci(val, b"bold") { t.bold = 1; }
        }
    }
}
struct SelPart {
    tag: [u8; 24], tag_len: u8, cls: [u8; 32], cls_len: u8,
    id: [u8; 48], id_len: u8, spec: u16, pseudo: u8, // 0=nenhum,1=hover(nao casa),2=first-child,3=last-child
}
fn parse_sel_part(raw: &[u8]) -> SelPart {
    let mut p = SelPart { tag: [0; 24], tag_len: 0, cls: [0; 32], cls_len: 0, id: [0; 48], id_len: 0, spec: 0, pseudo: 0 };
    let mut s = css_trim(raw);
    // detecta pseudo-classe simples e corta o sufixo
    let mut k = 0usize;
    while k < s.len() {
        if s[k] == b':' {
            let pseudo = &s[k+1..];
            if eq_ci(pseudo, b"hover") || eq_ci(pseudo, b"active") || eq_ci(pseudo, b"focus") || eq_ci(pseudo, b"visited") {
                p.pseudo = 1; // pseudo de interação: não aplica estaticamente
            } else if eq_ci(pseudo, b"first-child") {
                p.pseudo = 2;
            } else if eq_ci(pseudo, b"last-child") {
                p.pseudo = 3;
            } else {
                // pseudo desconhecido: mantém comportamento antigo (ignora pseudo, aplica base)
                p.pseudo = 0;
            }
            s = &s[..k];
            break;
        }
        k += 1;
    }
    let mut i = 0usize;
    while i < s.len() && s[i] != b'.' && s[i] != b'#' && s[i] != b'[' {
        i += 1;
    }
    let tag = css_trim(&s[..i]);
    if !tag.is_empty() && tag != b"*" {
        let n = css_lower(tag, &mut p.tag);
        p.tag_len = n as u8;
        p.spec += 1;
    }
    while i < s.len() {
        if s[i] == b'.' || s[i] == b'#' {
            let is_cls = s[i] == b'.';
            i += 1;
            let s0 = i;
            while i < s.len() && s[i] != b'.' && s[i] != b'#' && s[i] != b'[' && s[i] != b':' { i += 1; }
            let tok = css_trim(&s[s0..i]);
            if is_cls && !tok.is_empty() {
                let n = tok.len().min(32);
                p.cls[..n].copy_from_slice(&tok[..n]);
                p.cls_len = n as u8;
                p.spec += 10;
            } else if !is_cls && !tok.is_empty() {
                let n = tok.len().min(48);
                p.id[..n].copy_from_slice(&tok[..n]);
                p.id_len = n as u8;
                p.spec += 100;
            }
        } else {
            i += 1;
        }
    }
    p
}
fn parse_css(css: &[u8]) {
    unsafe {
        let mut i = 0usize;
        while i < css.len() {
            // espaco/comentario/stray
            while i < css.len() {
                let c = css[i];
                if c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' { i += 1; }
                else if c == b'}' || c == b';' { i += 1; }
                else if i + 1 < css.len() && css[i] == b'/' && css[i + 1] == b'*' {
                    i += 2;
                    while i + 1 < css.len() && !(css[i] == b'*' && css[i + 1] == b'/') { i += 1; }
                    i = (i + 2).min(css.len());
                } else { break; }
            }
            if i >= css.len() { break; }
            if css[i] == b'@' {
                // at-rule: pula ate ';' ou bloco balanceado
                while i < css.len() && css[i] != b';' && css[i] != b'{' { i += 1; }
                if i < css.len() && css[i] == b';' { i += 1; continue; }
                let mut depth = 0i32;
                while i < css.len() {
                    if css[i] == b'{' { depth += 1; }
                    else if css[i] == b'}' { depth -= 1; if depth == 0 { i += 1; break; } }
                    i += 1;
                }
                continue;
            }
            let sel_start = i;
            while i < css.len() && css[i] != b'{' && css[i] != b'}' { i += 1; }
            if i >= css.len() || css[i] != b'{' { break; }
            let sel = css_trim(&css[sel_start..i]);
            i += 1;
            let blk_start = i;
            while i < css.len() && css[i] != b'}' { i += 1; }
            let blk = &css[blk_start..i.min(css.len())];
            i = (i + 1).min(css.len());
            if sel.is_empty() { continue; }
            let mut tmp = DeclTmp { color: -1, bg: -1, bold: -1, hide: -1, align: -1, scale: -1, indent: -1, width: -1, margin_top_lines: 0, margin_bottom_lines: 0, border_left: false, border_right: false, border_top: false, border_bottom: false, border_color: -1, line_height_mul: 0, is_flex: -1, justify_content: -1 };
            parse_decls(blk, &mut tmp);
            // seletores separados por virgula
            let mut sp = 0usize;
            while sp <= sel.len() {
                let e = {
                    let mut e = sp;
                    while e < sel.len() && sel[e] != b',' { e += 1; }
                    e
                };
                let one = css_trim(&sel[sp..e]);
                sp = e + 1;
                if one.is_empty() { continue; }
                if CSS_N >= MAX_CSS_RULES { break; }
                // descendente/filho simples: ultimo token = alvo, anterior = ancestral
                let mut toks: [(usize, usize); 4] = [(0, 0); 4];
                let mut comb_before: [u8; 4] = [b' '; 4];
                let mut nt = 0usize;
                let mut j = 0usize;
                let mut last_comb: u8 = b' ';
                while j < one.len() && nt < 4 {
                    while j < one.len() && (one[j] == b' ' || one[j] == b'\t' || one[j] == b'\n' || one[j] == b'\r' || one[j] == b'>' || one[j] == b'+' || one[j] == b'~') {
                        if one[j] == b'>' || one[j] == b'+' || one[j] == b'~' { last_comb = one[j]; }
                        j += 1;
                    }
                    if j >= one.len() { break; }
                    let s0 = j;
                    comb_before[nt] = last_comb;
                    last_comb = b' ';
                    while j < one.len() && one[j] != b' ' && one[j] != b'\t' && one[j] != b'\n' && one[j] != b'\r' && one[j] != b'>' && one[j] != b'+' && one[j] != b'~' { j += 1; }
                    toks[nt] = (s0, j);
                    nt += 1;
                }
                if nt == 0 { continue; }
                let (ts, te) = toks[nt - 1];
                let target = parse_sel_part(&one[ts..te]);
                let mut anc = SelPart { tag: [0; 24], tag_len: 0, cls: [0; 32], cls_len: 0, id: [0; 48], id_len: 0, spec: 0, pseudo: 0 };
                let mut anc_direct: u8 = 0;
                let mut anc_combinator: u8 = 0;
                if nt >= 2 {
                    let (as_, ae) = toks[nt - 2];
                    anc = parse_sel_part(&one[as_..ae]);
                    let comb = comb_before[nt - 1];
                    if comb == b'>' {
                        anc_direct = 1;
                        anc_combinator = 1;
                    } else if comb == b'+' {
                        anc_combinator = 2;
                    } else if comb == b'~' {
                        anc_combinator = 3;
                    }
                }
                // pseudo de interação (:hover/:active/:focus/:visited): não aplicar estaticamente
                if target.pseudo == 1 { continue; }
                let r = &mut CSS_RULES[CSS_N];
                *r = CSS_RULE_ZERO;
                r.sel_tag[..target.tag_len as usize].copy_from_slice(&target.tag[..target.tag_len as usize]);
                r.sel_tag_len = target.tag_len;
                r.sel_cls[..target.cls_len as usize].copy_from_slice(&target.cls[..target.cls_len as usize]);
                r.sel_cls_len = target.cls_len;
                r.sel_id[..target.id_len as usize].copy_from_slice(&target.id[..target.id_len as usize]);
                r.sel_id_len = target.id_len;
                r.anc_tag[..anc.tag_len as usize].copy_from_slice(&anc.tag[..anc.tag_len as usize]);
                r.anc_tag_len = anc.tag_len;
                r.anc_cls[..anc.cls_len as usize].copy_from_slice(&anc.cls[..anc.cls_len as usize]);
                r.anc_cls_len = anc.cls_len;
                r.spec = target.spec + anc.spec;
                r.color = tmp.color;
                r.bg = tmp.bg;
                r.bold = tmp.bold;
                r.hide = tmp.hide;
                r.align = tmp.align;
                r.indent = tmp.indent;
                r.width = tmp.width;
                r.scale = tmp.scale;
                r.anc_direct = anc_direct;
                r.anc_combinator = anc_combinator;
                r.sel_pseudo = target.pseudo;
                r.margin_top_lines = tmp.margin_top_lines;
                r.margin_bottom_lines = tmp.margin_bottom_lines;
                r.border_left = tmp.border_left;
                r.border_right = tmp.border_right;
                r.border_top = tmp.border_top;
                r.border_bottom = tmp.border_bottom;
                r.border_color = tmp.border_color;
                r.line_height_mul = tmp.line_height_mul;
                r.is_flex = tmp.is_flex;
                r.justify_content = tmp.justify_content;
                CSS_N += 1;
            }
        }
    }
}
fn class_has(cls_attr: &[u8], want: &[u8]) -> bool {
    if want.is_empty() { return true; }
    let mut i = 0usize;
    while i < cls_attr.len() {
        while i < cls_attr.len() && (cls_attr[i] == b' ' || cls_attr[i] == b'\t' || cls_attr[i] == b'\n' || cls_attr[i] == b'\r') { i += 1; }
        let s0 = i;
        while i < cls_attr.len() && cls_attr[i] != b' ' && cls_attr[i] != b'\t' && cls_attr[i] != b'\n' && cls_attr[i] != b'\r' { i += 1; }
        if i > s0 && eq_ci(&cls_attr[s0..i], want) { return true; }
    }
    false
}
fn resolve_style(tag: &[u8], cls: &[u8], id: &[u8], inline: &[u8], ancestors: &[ElemInfo], is_first: bool, is_last: bool, prev_sibling: Option<&ElemInfo>, older_siblings: &[ElemInfo]) -> Style {
    // Heranca CSS: color/font/bold/text-align/font-size vem do pai
    // (bg, display e margem nao herdam).
    let mut st = STYLE_ZERO;
    if let Some(parent) = ancestors.last() {
        st.fg = parent.style.fg;
        st.bold = parent.style.bold;
        st.align = parent.style.align;
        st.scale = parent.style.scale;
    }
    unsafe {
        let (mut b_color, mut b_bg, mut b_bold, mut b_hide, mut b_align, mut b_scale) = (0u16, 0u16, 0u16, 0u16, 0u16, 0u16);
        let mut b_indent = 0u16;
        let mut b_flex = 0u16; // especificidade do display:flex
        let mut b_justify = 0u16; // especificidade do justify-content
        for ri in 0..CSS_N {
            let r = &CSS_RULES[ri];
            if r.sel_pseudo == 2 && !is_first { continue; } // :first-child
            if r.sel_pseudo == 3 && !is_last { continue; } // :last-child
            if r.sel_tag_len > 0 && !eq_ci(tag, &r.sel_tag[..r.sel_tag_len as usize]) { continue; }
            if r.sel_cls_len > 0 && !class_has(cls, &r.sel_cls[..r.sel_cls_len as usize]) { continue; }
            if r.sel_id_len > 0 && !eq_ci(id, &r.sel_id[..r.sel_id_len as usize]) { continue; }
            if r.anc_tag_len > 0 || r.anc_cls_len > 0 {
                let mut ok = false;
                if r.anc_combinator == 2 {
                    // irmão adjacente '+': apenas o irmão imediatamente anterior
                    if let Some(prev) = prev_sibling {
                        let ptag = &prev.tag[..prev.tag_len as usize];
                        let pcls = &prev.cls[..prev.cls_len as usize];
                        let t_ok = r.anc_tag_len == 0 || eq_ci(ptag, &r.anc_tag[..r.anc_tag_len as usize]);
                        let c_ok = r.anc_cls_len == 0 || class_has(pcls, &r.anc_cls[..r.anc_cls_len as usize]);
                        ok = t_ok && c_ok;
                    }
                } else if r.anc_combinator == 3 {
                    // irmão geral '~': qualquer irmão anterior no mesmo pai
                    for prev in older_siblings {
                        let ptag = &prev.tag[..prev.tag_len as usize];
                        let pcls = &prev.cls[..prev.cls_len as usize];
                        let t_ok = r.anc_tag_len == 0 || eq_ci(ptag, &r.anc_tag[..r.anc_tag_len as usize]);
                        let c_ok = r.anc_cls_len == 0 || class_has(pcls, &r.anc_cls[..r.anc_cls_len as usize]);
                        if t_ok && c_ok { ok = true; break; }
                    }
                } else if r.anc_direct == 1 {
                    // filho direto '>': só o pai imediato
                    if let Some(a) = ancestors.last() {
                        let atag = &a.tag[..a.tag_len as usize];
                        let acls = &a.cls[..a.cls_len as usize];
                        let t_ok = r.anc_tag_len == 0 || eq_ci(atag, &r.anc_tag[..r.anc_tag_len as usize]);
                        let c_ok = r.anc_cls_len == 0 || class_has(acls, &r.anc_cls[..r.anc_cls_len as usize]);
                        ok = t_ok && c_ok;
                    }
                } else {
                    for a in ancestors {
                        let atag = &a.tag[..a.tag_len as usize];
                        let acls = &a.cls[..a.cls_len as usize];
                        let t_ok = r.anc_tag_len == 0 || eq_ci(atag, &r.anc_tag[..r.anc_tag_len as usize]);
                        let c_ok = r.anc_cls_len == 0 || class_has(acls, &r.anc_cls[..r.anc_cls_len as usize]);
                        if t_ok && c_ok { ok = true; break; }
                    }
                }
                if !ok { continue; }
            }
            if r.color >= 0 && r.spec >= b_color && r.color != -1 { st.fg = r.color; b_color = r.spec; }
            if r.bg >= 0 && r.spec >= b_bg { st.bg = r.bg; b_bg = r.spec; }
            if r.bold >= 0 && r.spec >= b_bold { st.bold = r.bold == 1; b_bold = r.spec; }
            if r.hide >= 0 && r.spec >= b_hide { st.hide = r.hide == 1; b_hide = r.spec; }
            if r.align >= 0 && r.spec >= b_align { st.align = r.align as u8; b_align = r.spec; }
            if r.indent >= 0 && r.spec >= b_indent { st.indent = r.indent as u8; b_indent = r.spec; }
            if r.scale >= 0 && r.spec >= b_scale { st.scale = r.scale as u8; b_scale = r.spec; }
            if r.margin_top_lines > 0 && r.spec >= b_indent { st.margin_top_lines = r.margin_top_lines; }
            if r.margin_bottom_lines > 0 && r.spec >= b_indent { st.margin_bottom_lines = r.margin_bottom_lines; }
            if r.line_height_mul > 0 && r.spec >= b_indent { st.line_height_mul = r.line_height_mul; }
            // display:flex: tri-state com sua propria especificidade
            if r.is_flex >= 0 && r.spec >= b_flex { st.is_flex = r.is_flex == 1; b_flex = r.spec; }
            // justify-content: so' faz sentido em container flex, mas e' cascateado
            if r.justify_content >= 0 && r.spec >= b_justify { st.justify_content = r.justify_content as u8; b_justify = r.spec; }
            // bordas: usa b_indent como proxy de especificidade (simplificado)
            if r.border_left && r.spec >= b_indent { st.border_left = true; }
            if r.border_right && r.spec >= b_indent { st.border_right = true; }
            if r.border_top && r.spec >= b_indent { st.border_top = true; }
            if r.border_bottom && r.spec >= b_indent { st.border_bottom = true; }
            if r.border_color >= 0 && r.spec >= b_indent { st.border_color = r.border_color; }
        }
        let _ = (b_color, b_bg, b_bold, b_hide, b_align, b_scale);
        if !inline.is_empty() {
            let mut tmp = DeclTmp { color: -1, bg: -1, bold: -1, hide: -1, align: -1, scale: -1, indent: -1, width: -1, margin_top_lines: 0, margin_bottom_lines: 0, border_left: false, border_right: false, border_top: false, border_bottom: false, border_color: -1, line_height_mul: 0, is_flex: -1, justify_content: -1 };
            parse_decls(inline, &mut tmp);
            if tmp.color >= 0 { st.fg = tmp.color; }
            if tmp.bg >= 0 { st.bg = tmp.bg; }
            if tmp.bold >= 0 { st.bold = tmp.bold == 1; }
            if tmp.hide >= 0 { st.hide = tmp.hide == 1; }
            if tmp.align >= 0 { st.align = tmp.align as u8; }
            if tmp.indent >= 0 { st.indent = tmp.indent as u8; }
            if tmp.width >= 0 { st.width_chars = tmp.width as u8; }
            if tmp.scale >= 0 { st.scale = tmp.scale as u8; }
            if tmp.margin_top_lines > 0 { st.margin_top_lines = tmp.margin_top_lines; }
            if tmp.margin_bottom_lines > 0 { st.margin_bottom_lines = tmp.margin_bottom_lines; }
            if tmp.line_height_mul > 0 { st.line_height_mul = tmp.line_height_mul; }
            // inline style tem prioridade maxima; so aplica se display veio declarado
            if tmp.is_flex >= 0 { st.is_flex = tmp.is_flex == 1; }
            if tmp.justify_content >= 0 { st.justify_content = tmp.justify_content as u8; }
            if tmp.border_left { st.border_left = true; }
            if tmp.border_right { st.border_right = true; }
            if tmp.border_top { st.border_top = true; }
            if tmp.border_bottom { st.border_bottom = true; }
            if tmp.border_color >= 0 { st.border_color = tmp.border_color; }
        }
    }
    st
}
fn lay_push(lay: &mut Layout, tag: &[u8], attrs: &[u8]) {
    if lay.depth >= 24 { return; }
    let cls = attr_val(attrs, b"class").unwrap_or(b"");
    let id = attr_val(attrs, b"id").unwrap_or(b"");
    let inline = attr_val(attrs, b"style").unwrap_or(b"");
    let is_first = if lay.depth > 0 { lay.stack[lay.depth - 1].child_count == 0 } else { true };
    let mut prev_sibling: Option<ElemInfo> = None;
    let mut older_siblings = alloc::vec![ELEM_ZERO; 16];
    let mut older_count = 0usize;
    if lay.depth > 0 {
        let p_idx = lay.depth - 1;
        let scount = lay.siblings_count[p_idx];
        if scount > 0 {
            prev_sibling = Some(lay.siblings_buf[p_idx][scount - 1]);
        }
        older_count = scount.min(16);
        for k in 0..older_count {
            older_siblings[k] = lay.siblings_buf[p_idx][k];
        }
        lay.stack[p_idx].child_count = lay.stack[p_idx].child_count.saturating_add(1);
    }
    let is_last = false; // no momento da abertura, assumimos falso (pode ser ajustado ou tratado no fechamento, mas :last-child estatico e' raro/aproximado)
    let mut style = resolve_style(tag, cls, id, inline, &lay.stack[..lay.depth], is_first, is_last, prev_sibling.as_ref(), &older_siblings[..older_count]);
    if eq_ci(tag, b"b") || eq_ci(tag, b"strong") { style.bold = true; }
    if eq_ci(tag, b"center") { style.align = 2; }
    if eq_ci(tag, b"big") { style.scale = 2; }
    if eq_ci(tag, b"small") { style.scale = 0; }
    if eq_ci(tag, b"font") {
        if let Some(cv) = attr_val(attrs, b"color") { let c = parse_color(cv); if c >= 0 { style.fg = c; } }
        if attr_val(attrs, b"size").is_some() { style.scale = 2; }
    }
    if let Some(av) = attr_val(attrs, b"align") {
        if eq_ci(av, b"center") { style.align = 2; }
        else if eq_ci(av, b"right") { style.align = 3; }
        else if eq_ci(av, b"left") { style.align = 1; }
    }
    let mut e = ELEM_ZERO;
    let tn = css_lower(tag, &mut e.tag);
    e.tag_len = tn as u8;
    let cn = cls.len().min(64);
    e.cls[..cn].copy_from_slice(&cls[..cn]);
    e.cls_len = cn as u8;
    let in_ = id.len().min(48);
    e.id[..in_].copy_from_slice(&id[..in_]);
    e.id_len = in_ as u8;
    e.hidden = style.hide;
    e.style = style;
    e.is_first = is_first;
    e.is_last = is_last;
    e.child_count = 0;
    
    // registra nos irmãos do pai atual
    if lay.depth > 0 {
        let p_idx = lay.depth - 1;
        let scount = lay.siblings_count[p_idx];
        if scount < 16 {
            lay.siblings_buf[p_idx][scount] = e;
            lay.siblings_count[p_idx] = scount + 1;
        }
    }

    // grava linha inicial para border-bottom no lay_pop
    e.block_border_start_line = lay.cur_line;
    lay.stack[lay.depth] = e;
    lay.depth += 1;
    lay.cur_style = style;
    lay.apply_eff_width();
    if style.hide { lay.hidden_depth += 1; }
    // ---- Flex fatia 1: registro de container/item ----
    // O contexto do container vive na stack (ElemInfo.style); nao ha modo
    // global a ser corrompido por flex aninhado. A lista de fronteiras e'
    // line-scoped (campos flex_* do Layout).
    if style.is_flex {
        // Este elemento e' um container flex: passa a ser o dono de um grupo
        // novo (itens do ancestral ainda nao flushados deixam de ser
        // redistribuidos — limitacao de flex aninhado na MESMA linha).
        lay.flex_on_container_push(lay.depth - 1, style.justify_content);
    } else if lay.depth >= 2 {
        let parent_idx = lay.depth - 2;
        if lay.stack[parent_idx].style.is_flex {
            // Filho direto nao-flex: registra a fronteira inicial no char
            // corrente. Margens verticais do item sao ignoradas (branch de
            // bloco consulta flex_item_boundary e pula emit_margin_lines).
            let jc = lay.stack[parent_idx].style.justify_content;
            lay.flex_register_item(parent_idx, jc, lay.depth - 1, lay.cur_len);
        }
    }
}
fn lay_pop(lay: &mut Layout, tag: &[u8]) {
    let mut d = lay.depth;
    let mut pop_idx = FLEX_NO_OWNER;
    let mut pop_is_flex = false;
    while d > 0 {
        d -= 1;
        let t = &lay.stack[d].tag[..lay.stack[d].tag_len as usize];
        if eq_ci(t, tag) {
            pop_idx = d;
            pop_is_flex = lay.stack[d].style.is_flex;
            // só aplica border-bottom se ESTE elemento tiver border_bottom no estilo
            let elem_style = lay.stack[d].style;
            if elem_style.border_bottom {
                let start_line = lay.stack[d].block_border_start_line;
                // última linha do bloco: cur_line se cur_len>0 (linha em andamento), senão cur_line-1
                let last_line_idx = if lay.cur_len > 0 { lay.cur_line } else { lay.cur_line.saturating_sub(1) };
                // válido se a última linha >= start_line (permite start_line=0 para bloco de 1 linha na linha 0)
                if last_line_idx < MAX_LINES && last_line_idx >= start_line {
                    if lay.cur_len > 0 {
                        // linha ainda não flushada -> arma pendente para o próximo flush_line
                        lay.pending_border_bottom = true;
                        lay.pending_border_bottom_line = last_line_idx;
                        lay.pending_border_bottom_color = if elem_style.border_color >= 0 { elem_style.border_color as u32 } else { 0 };
                    } else {
                        // linha já flushada -> marca direto
                        unsafe {
                            LINES[last_line_idx].border_bottom = true;
                            LINES[last_line_idx].border_color = if elem_style.border_color >= 0 { elem_style.border_color as u32 } else { 0 };
                        }
                    }
                }
            }
            lay.depth = d;
            break;
        }
    }
    // ---- Flex fatia 1: fechamento de item / container ----
    if pop_idx != FLEX_NO_OWNER {
        let clen = lay.cur_len;
        // Se o elemento fechado era um item direto registrado, fecha a fronteira.
        lay.flex_close_item(pop_idx, clen);
        if pop_is_flex {
            // Container flex fechando: aninhado se ainda ha' ancestral flex.
            let mut anc = FLEX_NO_OWNER;
            let mut aj = 0u8;
            for k in (0..lay.depth).rev() {
                if lay.stack[k].style.is_flex {
                    anc = k;
                    aj = lay.stack[k].style.justify_content;
                    break;
                }
            }
            if anc != FLEX_NO_OWNER {
                // Container INTERNO: commita a linha dele agora (justify no
                // flush) antes de o pai retomar, e entao restaura o config do
                // ancestral (a stack de ElemInfo ja' preserva o estilo do pai;
                // aqui so' o grupo line-scoped e' rearmado).
                if lay.flex_owner == pop_idx && lay.flex_n > 0 && lay.cur_len > 0 {
                    lay.newline();
                }
                lay.flex_reset_group();
                lay.flex_owner = anc;
                lay.flex_justify = aj;
            }
            // Container flex TOP (sem ancestral flex): nao flusha aqui; o grupo
            // persiste ate' o flush da linha (wrap/margem/EOF).
        }
    }
    lay.hidden_depth = 0;
    for e in &lay.stack[..lay.depth] {
        if e.hidden { lay.hidden_depth += 1; }
    }
    // cur_style já aponta para o pai (ou STYLE_ZERO se depth=0)
    lay.cur_style = if lay.depth > 0 { lay.stack[lay.depth - 1].style } else { STYLE_ZERO };
    lay.apply_eff_width();
}
fn is_void_tag(name: &[u8]) -> bool {
    eq_ci(name, b"br") || eq_ci(name, b"hr") || eq_ci(name, b"img") || eq_ci(name, b"input")
        || eq_ci(name, b"link") || eq_ci(name, b"meta") || eq_ci(name, b"base") || eq_ci(name, b"col")
        || eq_ci(name, b"wbr") || eq_ci(name, b"source") || eq_ci(name, b"embed") || eq_ci(name, b"area")
        || eq_ci(name, b"track")
}
fn is_skip_push_tag(name: &[u8]) -> bool {
    // tags cujo conteudo/fechamento e' consumido pelo skip de
    // script/style/head/title: nao entram na pilha (o pop nao vem).
    eq_ci(name, b"script") || eq_ci(name, b"style") || eq_ci(name, b"title") || eq_ci(name, b"head")
}

fn attr_int(attrs: &[u8], name: &[u8]) -> u16 {
    match attr_val(attrs, name) {
        Some(v) => {
            let mut n: u32 = 0;
            let mut any = false;
            for &c in v {
                if c.is_ascii_digit() {
                    n = (n * 10 + (c - b'0') as u32).min(4000);
                    any = true;
                } else if any {
                    break;
                }
            }
            n as u16
        }
        None => 0,
    }
}

/// Pré-scan da tabela a partir da posição i (apontando para '<' do '<table>').
/// Retorna (ncols, bytes_consumidos_ate_fechamento).
/// Varre com profundidade de <table> aninhada: só conta td/th em depth==1.
/// ncols = máximo de células (td+th de abertura) entre os <tr>.
/// Para no </table> correspondente, EOF, ou após 32KiB varridos (fallback ncols=0).
/// colspan/rowspan NÃO suportados: célula com colspan conta 1.
fn count_table_cols(html: &[u8], start_i: usize) -> (usize, usize) {
    let mut i = start_i;
    let mut table_depth = 0;
    let mut tr_depth = 0;
    let mut max_cols = 0usize;
    let mut cols_this_row = 0usize;
    let limit = (start_i + 32 * 1024).min(html.len()); // 32KiB max scan
    let mut in_tag = false;
    let mut tag_buf = [0u8; 16];
    let mut tag_len = 0usize;
    let mut is_closing = false;
    let mut in_quotes = false;
    let mut quote_char = 0u8;

    while i < limit {
        let c = html[i];
        if !in_tag {
            if c == b'<' {
                in_tag = true;
                tag_len = 0;
                is_closing = false;
                in_quotes = false;
            }
        } else {
            if in_quotes {
                if c == quote_char { in_quotes = false; }
            } else if c == b'"' || c == b'\'' {
                in_quotes = true;
                quote_char = c;
            } else if c == b'>' {
                // fim da tag
                let tag_name = &tag_buf[..tag_len];
                if is_closing {
                    if tag_len == 5 && eq_ci(tag_name, b"table") {
                        if table_depth == 1 {
                            if cols_this_row > max_cols { max_cols = cols_this_row; }
                            let consumed = i + 1 - start_i;
                            return (max_cols, consumed);
                        }
                        if table_depth > 0 { table_depth -= 1; }
                    } else if tag_len == 2 && eq_ci(tag_name, b"tr") {
                        if table_depth == 1 && tr_depth == 1 {
                            if cols_this_row > max_cols { max_cols = cols_this_row; }
                            cols_this_row = 0;
                            tr_depth = 0;
                        }
                    } else if tag_len == 2 && eq_ci(tag_name, b"td") {
                        if table_depth == 1 && tr_depth == 1 { cols_this_row += 1; }
                    } else if tag_len == 2 && eq_ci(tag_name, b"th") {
                        if table_depth == 1 && tr_depth == 1 { cols_this_row += 1; }
                    }
                } else {
                    if tag_len == 5 && eq_ci(tag_name, b"table") {
                        table_depth += 1;
                    } else if tag_len == 2 && eq_ci(tag_name, b"tr") {
                        if table_depth == 1 { tr_depth = 1; }
                    }
                }
                in_tag = false;
            } else if c.is_ascii_alphabetic() || c.is_ascii_digit() || c == b'-' {
                if tag_len < 16 { tag_buf[tag_len] = c; tag_len += 1; }
            } else if c == b'/' && tag_len == 0 {
                is_closing = true;
            }
        }
        i += 1;
    }
    // EOF ou limite atingido sem fechar: fallback
    (0, i - start_i)
}

/// Pré-scan do <select> a partir da posição i (apontando para '<' do '<select>').
/// Retorna (opt_count, selected_idx, consumed_bytes).
/// Varre com profundidade de <select> aninhado: só conta option em depth==1.
/// selected: atributo 'selected' vence; senão primeira option (índice 0).
/// Para no </select> correspondente, EOF, ou após 16KiB varridos (fallback opt_count=0).
/// colspan/rowspan N/A. option sem value usa seu texto como valor.
/// Limite: 8 options, 16KiB scan.
fn count_select_options(html: &[u8], start_i: usize) -> (usize, usize, usize) {
    let mut i = start_i;
    let mut select_depth = 0;
    let mut opt_count = 0usize;
    let mut selected_idx = 0usize;
    let mut first_opt = true;
    let limit = (start_i + 16 * 1024).min(html.len()); // 16KiB max scan
    let mut in_tag = false;
    let mut tag_buf = [0u8; 16];
    let mut tag_len = 0usize;
    let mut is_closing = false;
    let mut in_quotes = false;
    let mut quote_char = 0u8;
    let mut in_option = false;
    let mut option_selected = false;

    while i < limit {
        let c = html[i];
        if !in_tag {
            if c == b'<' {
                in_tag = true;
                tag_len = 0;
                is_closing = false;
                in_quotes = false;
            }
        } else {
            if in_quotes {
                if c == quote_char { in_quotes = false; }
            } else if c == b'"' || c == b'\'' {
                in_quotes = true;
                quote_char = c;
            } else if c == b'>' {
                // fim da tag
                let tag_name = &tag_buf[..tag_len];
                if is_closing {
                    if tag_len == 6 && eq_ci(tag_name, b"select") {
                        if select_depth == 1 {
                            // fechou o select principal
                            let consumed = i + 1 - start_i;
                            return (opt_count, selected_idx, consumed);
                        }
                        if select_depth > 0 { select_depth -= 1; }
                    } else if tag_len == 6 && eq_ci(tag_name, b"option") {
                        if select_depth == 1 && in_option {
                            // fechou option: se tinha selected, registra
                            if option_selected {
                                selected_idx = opt_count - 1;
                            }
                            in_option = false;
                            option_selected = false;
                        }
                    }
                } else {
                    if tag_len == 6 && eq_ci(tag_name, b"select") {
                        select_depth += 1;
                    } else if tag_len == 6 && eq_ci(tag_name, b"option") {
                        if select_depth == 1 && opt_count < 8 {
                            in_option = true;
                            // check selected attribute in the tag we just parsed
                            // simple approach: if the tag contained 'selected' attr
                            // We'll scan the raw html from tag start to '>'
                            let tag_start = i - tag_len - 1;
                            let mut has_selected = false;
                            if tag_start < html.len() {
                                for k in tag_start..i+1 {
                                    if k + 8 <= html.len() && eq_ci(&html[k..k+8], b"selected") {
                                        has_selected = true;
                                        break;
                                    }
                                }
                            }
                            if has_selected && opt_count == 0 {
                                selected_idx = opt_count;
                            }
                            in_option = true;
                            opt_count += 1;
                        }
                    }
                }
                in_tag = false;
            } else if c.is_ascii_alphabetic() || c.is_ascii_digit() || c == b'-' {
                if tag_len < 16 { tag_buf[tag_len] = c; tag_len += 1; }
            } else if c == b'/' && tag_len == 0 {
                is_closing = true;
            }
        }
        i += 1;
    }
    // EOF ou limite atingido sem fechar: fallback
    (0, 0, i - start_i)
}

fn layout_html(html: &[u8], width_chars: usize, base_url: &[u8]) {
    unsafe {
        // T2: valores reais e ocultos definidos por script/usuario precisam
        // sobreviver ao re-parse (relayout da mesma pagina)
        DOM_PREV_N = N_INPUTS.min(MAX_INPUTS);
        for i in 0..DOM_PREV_N {
            let f = INPUTS[i];
            let dl = (f.dom_id_len as usize).min(32);
            let mut idb = [0u8; 32];
            idb[..dl].copy_from_slice(&f.dom_id[..dl]);
            let vl = f.val_len.min(255) as usize;
            let mut vb = [0u8; 256];
            vb[..vl].copy_from_slice(&f.val[..vl]);
            DOM_PREV_VALS[i] = (idb, dl as u8, vb, f.val_len.min(255), f.cursor);
        }
        let hid_n = N_DOM_EL.min(MAX_DOM_EL);
        for i in 0..hid_n {
            DOM_HID_IDS[i] = DOM_EL[i].id;
            DOM_HID_LENS[i] = DOM_EL[i].id_len;
            DOM_HID_FLAGS[i] = DOM_EL[i].hidden;
        }
        // SELECT snapshot: save selected by dom_id for carry-over across relayout
        let sel_n = N_SELECTS.min(MAX_SELECTS);
        for i in 0..sel_n {
            let sel = &SELECTS[i];
            let dl = sel.dom_id_len as usize;
            if dl > 0 {
                SEL_HID_IDS[i] = sel.dom_id;
                SEL_HID_LENS[i] = sel.dom_id_len;
                SEL_HID_SELECTED[i] = sel.selected;
            }
        }
        N_LINES = 0;
        N_SEGS = 0;
        N_LINKS = 0;
        N_INPUTS = 0;
        N_IMGS = 0;
        N_DOM_EL = 0;
        FOCUSED_INPUT = -1;
        PAGE_BG = -1;
        let base_parsed = parse_url(base_url, None);
        let mut lay = unsafe {
            let layout = alloc::alloc::Layout::new::<Layout>();
            let ptr = alloc::alloc::alloc_zeroed(layout) as *mut Layout;
            if ptr.is_null() {
                alloc::alloc::handle_alloc_error(layout);
            }
            (*ptr).width_chars = width_chars.max(8);
            (*ptr).cur_line = 0;
            (*ptr).cur_len = 0;
            (*ptr).cur_kind = 0;
            (*ptr).link_active = -1;
            (*ptr).seg_start = 0;
            (*ptr).seg_line = 0;
            (*ptr).pre = false;
            (*ptr).pending_space = false;
            (*ptr).seg_fg = -1;
            (*ptr).input_active = -1;
            (*ptr).form_action_len = 0;
            (*ptr).form_idx = -1;
            (*ptr).form_counter = 0;
            (*ptr).form_method_post = false;
            (*ptr).eff_width = width_chars.max(8);
            (*ptr).depth = 0;
            (*ptr).cur_style = STYLE_ZERO;
            (*ptr).hidden_depth = 0;
            (*ptr).bq_depth = 0;
            (*ptr).list_depth = 0;
            (*ptr).li_counter = 0;
            (*ptr).prev_blank = false;
            (*ptr).pending_border_bottom = false;
            (*ptr).pending_border_bottom_line = 0;
            (*ptr).pending_border_bottom_color = 0;
            (*ptr).table_col_w = 0;
            (*ptr).table_cell_idx = 0;
            (*ptr).flex_n = 0;
            (*ptr).flex_justify = 0;
            (*ptr).flex_owner = FLEX_NO_OWNER;
            (*ptr).flex_open = FLEX_NO_OPEN;
            for i in 0..24usize {
                (*ptr).stack[i] = ELEM_ZERO;
                (*ptr).siblings_count[i] = 0;
                for j in 0..16usize {
                    (*ptr).siblings_buf[i][j] = ELEM_ZERO;
                }
            }
            for i in 0..FLEX_MAX_ITEMS {
                (*ptr).flex_start[i] = 0;
                (*ptr).flex_end[i] = 0;
                (*ptr).flex_elem[i] = FLEX_NO_OWNER;
            }
            alloc::boxed::Box::from_raw(ptr)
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
                // atributos ate' '>' (tolerante a aspas/tags malformadas)
                let attr_start = j;
                let mut quote = 0u8;
                while j < html.len() {
                    let c = html[j];
                    if quote != 0 {
                        if c == quote {
                            quote = 0;
                        } else if c == b'<' {
                            // aspa não fechada: provável tag malformada; não engole o doc
                            let next = if j + 1 < html.len() { html[j + 1] } else { 0 };
                            if next.is_ascii_alphabetic() || next == b'/' || next == b'!' || next == b'?' {
                                j = j.saturating_sub(1);
                                break;
                            }
                        } else if c == b'\n' {
                            // heurística: aspa aberta por tempo demais numa linha nova + '<'
                            let mut k = j + 1;
                            while k < html.len() && (html[k] == b' ' || html[k] == b'\t' || html[k] == b'\r') { k += 1; }
                            if k < html.len() && html[k] == b'<' { break; }
                        }
                    } else if c == b'"' || c == b'\'' {
                        quote = c;
                    } else if c == b'>' {
                        break;
                    } else if c == b'<' {
                        // '<' dentro de tag sem quote: tag anterior malformada sem '>'
                        let next = if j + 1 < html.len() { html[j + 1] } else { 0 };
                        if next.is_ascii_alphabetic() || next == b'/' || next == b'!' {
                            j = j.saturating_sub(1);
                            break;
                        }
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
                // pilha de elementos p/ CSS (ancestral, display:none, fundo do body)
                if !name.is_empty() {
                    let mut self_closing = false;
                    {
                        let mut k = attrs.len();
                        while k > 0 && (attrs[k - 1] == b' ' || attrs[k - 1] == b'\t') { k -= 1; }
                        if k > 0 && attrs[k - 1] == b'/' { self_closing = true; }
                    }
                    if closing {
                        if !is_skip_push_tag(name) && !is_void_tag(name) {
                            lay_pop(&mut lay, name);
                        }
                    } else if !self_closing && !is_void_tag(name) && !is_skip_push_tag(name) {
                        lay_push(&mut lay, name, attrs);
                    }
                    if is(b"body") && !closing && lay.cur_style.bg >= 0 {
                        PAGE_BG = lay.cur_style.bg;
                    }
                }
                if is(b"ul") || is(b"ol") {
                    // flex etapa1: ul/ol filho direto de container flex nao
                    // emite margem vertical de abertura/fechamento (item row).
                    let flex_item = lay.flex_item_boundary(closing);
                    if !closing {
                        lay.list_depth += 1;
                        lay.li_counter = 0;
                        if !flex_item { lay.emit_margin_lines(lay.cur_style.margin_top_lines, true); }
                    } else {
                        if lay.list_depth > 0 { lay.list_depth -= 1; }
                        lay.li_counter = 0;
                        if !flex_item { lay.emit_margin_lines(lay.cur_style.margin_bottom_lines, false); }
                    }
                } else if is(b"blockquote") {
                    let flex_item = lay.flex_item_boundary(closing);
                    if !closing {
                        lay.bq_depth += 1;
                        if !flex_item { lay.emit_margin_lines(lay.cur_style.margin_top_lines, true); }
                    } else {
                        if lay.bq_depth > 0 { lay.bq_depth -= 1; }
                        if !flex_item { lay.emit_margin_lines(lay.cur_style.margin_bottom_lines, false); }
                    }
                } else if is(b"td") || is(b"th") {
                    if !closing && lay.cur_len > 0 {
                        if lay.table_col_w > 0 {
                            // grade: alvo = (cell_idx+1) * col_w (absoluto em cur_len)
                            let target = (lay.table_cell_idx + 1) * lay.table_col_w;
                            while lay.cur_len < target && lay.cur_len + 1 < lay.eff_width {
                                lay.put(b' ');
                            }
                            lay.table_cell_idx += 1; // incrementa só neste nível (aninhada reusa col_w do pai)
                        } else {
                            // fallback: tab 24 chars
                            let target = ((lay.cur_len / 24) + 1) * 24;
                            while lay.cur_len < target && lay.cur_len + 1 < lay.eff_width {
                                lay.put(b' ');
                            }
                        }
                        if lay.cur_len == 0 || (lay.cur_len % 24) != 0 {
                            // fallback: ao menos um espaco
                        }
                    }
                } else if is(b"pre") {
                    lay.pre = !closing;
                    lay.newline();
                } else if is(b"hr") {
                    lay.newline();
                    lay.newline();
                } else if is(b"br") && !closing {
                    lay.newline();
                } else if is(b"li") {
                    // flex etapa1: <li> filho direto de <ul/ol style=display:flex>
                    // vira item row e nao forca newline de abertura/fechamento.
                    if !lay.flex_item_boundary(closing) {
                        lay.newline();
                    }
                    if !closing {
                        lay.li_counter += 1;
                        // lista numerada <ol> mais proxima na pilha?
                        let mut numbered = false;
                        {
                            let mut d = lay.depth;
                            while d > 0 {
                                d -= 1;
                                let t = &lay.stack[d].tag[..lay.stack[d].tag_len as usize];
                                if eq_ci(t, b"ol") { numbered = true; break; }
                                if eq_ci(t, b"ul") { break; }
                                if eq_ci(t, b"li") { continue; }
                            }
                        }
                        if numbered {
                            let mut tmp = [0u8; 12];
                            let mut tn = 0usize;
                            let mut v = lay.li_counter;
                            if v == 0 { tmp[tn] = b'0'; tn += 1; }
                            let mut digs = [0u8; 12];
                            let mut dn = 0usize;
                            while v > 0 {
                                digs[dn] = b'0' + ((v % 10) as u8);
                                dn += 1;
                                v /= 10;
                            }
                            while dn > 0 { dn -= 1; tmp[tn] = digs[dn]; tn += 1; }
                            tmp[tn] = b'.';
                            tn += 1;
                            tmp[tn] = b' ';
                            tn += 1;
                            for ci in 0..tn { lay.put(tmp[ci]); }
                        } else {
                            for c in b"- " {
                                lay.put(*c);
                            }
                        }
                    }
                } else if is(b"p")
                    || is(b"div")
                    || is(b"blockquote")
                    || is(b"section")
                    || is(b"article")
                    || is(b"header")
                    || is(b"footer")
                    || is(b"ul")
                    || is(b"ol")
                    || is(b"main")
                    || is(b"aside")
                    || is(b"figure")
                {
                    // Flex fatia 1, etapa 1 (regra do item): filho DIRETO de
                    // container flex row NAO emite margem vertical de
                    // abertura/fechamento — e' isso que impede a separacao em
                    // linhas via emit_margin_lines (unico mecanismo de quebra
                    // desses blocos hoje; ver achado do commit 1bf1aa9). As
                    // margens verticais do item sao ignoradas nesta fatia.
                    // Itens continuam no fluxo inline (espacos do HTML valem).
                    // O justify (start/center/end/space-between) e' aplicado no
                    // flush por flex_justify_line usando as fronteiras
                    // registradas no push/pop.
                    // TODO FORA DESTA FATIA: wrap ENTRE ITENS (hoje itens
                    // longos quebram como texto comum e a fronteira e'
                    // partida), gap proprietario, order, align-items e
                    // flex-grow/flex-shrink; suprimir whitespace de texto entre
                    // itens flex; flex aninhado compartilhando a MESMA linha
                    // (hoje cada container interno faz flush no fechamento).
                    let flex_item = lay.flex_item_boundary(closing);
                    if !flex_item {
                        if !closing {
                            // abertura do bloco: margin-top (colapsa, primeiro bloco ignora)
                            lay.emit_margin_lines(lay.cur_style.margin_top_lines, true);
                        } else {
                            // fechamento do bloco: margin-bottom (colapsa com próximo)
                            lay.emit_margin_lines(lay.cur_style.margin_bottom_lines, false);
                        }
                    }
                } else if is(b"tr") {
                    if !closing {
                        // nova linha: zera índice de célula
                        lay.table_cell_idx = 0;
                        lay.emit_margin_lines(lay.cur_style.margin_top_lines, true);
                    } else {
                        lay.emit_margin_lines(lay.cur_style.margin_bottom_lines, false);
                    }
                } else if is(b"table") {
                    if !closing {
                        // abertura: pré-scan para obter ncols
                        let (ncols, _consumed) = count_table_cols(html, i);
                        if ncols > 0 {
                            let col_w = (lay.eff_width / ncols).max(4);
                            lay.table_col_w = col_w.min(lay.eff_width);
                        } else {
                            lay.table_col_w = 0; // fallback 24
                        }
                        lay.table_cell_idx = 0;
                        lay.emit_margin_lines(lay.cur_style.margin_top_lines, true);
                    } else {
                        // fechamento: reseta estado de tabela
                        lay.table_col_w = 0;
                        lay.table_cell_idx = 0;
                        lay.emit_margin_lines(lay.cur_style.margin_bottom_lines, false);
                    }
                } else if is(b"select") {
                    if closing {
                        lay.seg_end();
                        lay.newline();
                    } else if N_SELECTS < MAX_SELECTS {
                        let mut fid = N_SELECTS;
                        let mut sel = SEL_ZERO;
                        if let Some(nm) = attr_val(attrs, b"name") {
                            let n = nm.len().min(47);
                            sel.name[..n].copy_from_slice(&nm[..n]);
                            sel.name_len = n as u16;
                        }
                        let dn = copy_dom_id(attrs, &mut sel.dom_id);
                        sel.dom_id_len = dn;
                        sel.form_idx = lay.form_idx;
                        sel.method_post = lay.form_method_post;
                        // PRE-SCAN: scan ahead for options
                        let (opt_count, selected_idx, _consumed) = count_select_options(html, i);
                        if opt_count > 0 {
                            // quick second pass to fill option values/texts
                            let mut opt_idx = 0;
                            let mut i2 = i;
                            let mut sel_depth = 0;
                            let limit = (i + 16 * 1024).min(html.len());
                            let mut in_tag = false;
                            let mut tag_buf = [0u8; 16];
                            let mut tag_len = 0usize;
                            let mut is_closing = false;
                            let mut in_quotes = false;
                            let mut quote_char = 0u8;
                            let mut in_option = false;
                            let mut option_selected = false;
                            let mut opt_val_len = 0;
                            let mut opt_text_len = 0;
                            let mut has_value = false;
                            let mut opt_val_len = 0;
                            let mut opt_text_len = 0;
                            let mut option_value = false;

                            while i2 < limit {
                                let c = html[i2];
                                if !in_tag {
                                    if c == b'<' {
                                        in_tag = true;
                                        tag_len = 0;
                                        is_closing = false;
                                        in_quotes = false;
                                    }
                                } else {
                                    if in_quotes {
                                        if c == quote_char { in_quotes = false; }
                                    } else if c == b'"' || c == b'\'' {
                                        in_quotes = true;
                                        quote_char = c;
                                    } else if c == b'>' {
                                        let tag_name = &tag_buf[..tag_len];
                                        if is_closing {
                                            if tag_len == 6 && eq_ci(tag_name, b"select") {
                                                if sel_depth == 1 { break; }
                                                if sel_depth > 0 { sel_depth -= 1; }
                                            } else if tag_len == 6 && eq_ci(tag_name, b"option") {
                                                if sel_depth == 1 && in_option {
                                                    if option_selected { sel.selected = opt_idx as u8; }
                                                    in_option = false;
                                                }
                                            }
                                        } else {
                                            if tag_len == 6 && eq_ci(tag_name, b"select") {
                                                sel_depth += 1;
                                            } else if tag_len == 6 && eq_ci(tag_name, b"option") {
                                                if sel_depth == 1 && opt_idx < 8 {
                                                    in_option = true;
                                                    option_selected = false;
                                                    option_value = false;
                                                    opt_val_len = 0;
                                                    opt_text_len = 0;
                                                    // check selected attr in this tag
                                                    let tag_start = i2 - tag_len - 1;
                                                    let mut has_selected = false;
                                                    if tag_start < html.len() {
                                                        for k in tag_start..i2+1 {
                                                            if k + 8 <= html.len() && eq_ci(&html[k..k+8], b"selected") {
                                                                has_selected = true; break;
                                                            }
                                                        }
                                                    }
                                                    if has_selected { option_selected = true; }
                                                    // check value attr in tag
                                                    let mut has_value = false;
                                                    let mut val_start = 0;
                                                    let mut val_len = 0;
                                                    if tag_start < html.len() {
                                                        for k in tag_start..i2 {
                                                            if k + 5 <= html.len() && eq_ci(&html[k..k+5], b"value") {
                                                                has_value = true;
                                                                val_start = k + 5;
                                                                while val_start < i2 && (html[val_start] == b' ' || html[val_start] == b'\t' || html[val_start] == b'=') { val_start += 1; }
                                                                if val_start < i2 && (html[val_start] == b'"' || html[val_start] == b'\'') {
                                                                    val_start += 1;
                                                                    let mut v = val_start;
                                                                    while v < i2 && html[v] != html[val_start-1] && val_len < 47 { v += 1; val_len += 1; }
                                                                } else {
                                                                    let mut v = val_start;
                                                                    while v < i2 && html[v] != b' ' && html[v] != b'\t' && html[v] != b'>' && val_len < 47 { v += 1; val_len += 1; }
                                                                }
                                                                break;
                                                            }
                                                        }
                                                    }
                                                    if has_value {
                                                        for k in val_start..val_start+val_len {
                                                            sel.opt_vals[opt_idx as usize][opt_val_len] = html[k];
                                                            opt_val_len += 1;
                                                        }
                                                    }
                                                    opt_idx += 1;
                                                }
                                            }
                                        }
                                        in_tag = false;
                                    } else if c.is_ascii_alphabetic() || c.is_ascii_digit() || c == b'-' {
                                        if tag_len < 16 { tag_buf[tag_len] = c; tag_len += 1; }
                                    } else if c == b'/' && tag_len == 0 {
                                        is_closing = true;
                                    }
                                }
                                i2 += 1;
                            }
                            sel.opt_count = opt_idx as u8;
                        }
                        sel.form_idx = lay.form_idx;
                        sel.method_post = lay.form_method_post;
                        SELECTS[N_SELECTS] = sel;
                        let fid = N_SELECTS;
                        N_SELECTS += 1;
                        // draw with selected option text
                        let disp_text = if sel.opt_count > 0 {
                            &sel.opt_texts[sel.selected as usize][..sel.opt_text_lens[sel.selected as usize] as usize]
                        } else { b"" };
                        let mut disp = [0u8; 64];
                        let mut disp_len = 0usize;
                        if !disp_text.is_empty() {
                            disp_len = disp_text.len().min(63);
                            disp[..disp_len].copy_from_slice(disp_text);
                        } else {
                            // fallback placeholder
                            let fb = b"[select]";
                            disp_len = fb.len().min(63);
                            disp[..disp_len].copy_from_slice(fb);
                        }
                        dom_reg(&SELECTS[fid].dom_id[..SELECTS[fid].dom_id_len as usize], b"select", attrs, &disp[..disp_len], -1, fid as i32);
                        lay.input_active = SELECT_BASE + fid as i32;
                        lay.seg_fg = -1;
                        lay.seg_start = lay.cur_len;
                        lay.seg_line = lay.cur_line;
                        let box_chars = 18;
                        if lay.cur_len + box_chars >= lay.eff_width && lay.cur_len > 0 {
                            lay.newline();
                            lay.seg_start = lay.cur_len;
                            lay.seg_line = lay.cur_line;
                        }
                        if disp_len == 0 {
                            for _ in 0..box_chars {
                                lay.put(b' ');
                            }
                        } else {
                            emit_text_words(&mut lay, &disp[..disp_len]);
                            let used = lay.cur_len.saturating_sub(lay.seg_start);
                            for _ in used..box_chars {
                                lay.put(b' ');
                            }
                        }
                        lay.seg_end();
                        lay.newline();
                    }
            } else if name.len() == 2 && nm[0] == b'h' && nm[1] >= b'1' && nm[1] <= b'6' {
                    // flex etapa1: heading como item direto nao quebra via margem
                    let flex_item = lay.flex_item_boundary(closing);
                    if !closing {
                        lay.cur_kind = 1;
                        if !flex_item { lay.emit_margin_lines(lay.cur_style.margin_top_lines, true); }
                    } else {
                        if !flex_item { lay.emit_margin_lines(lay.cur_style.margin_bottom_lines, false); }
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
                                let dn = copy_dom_id(attrs, &mut LINK_DOM_IDS[id as usize]);
                                LINK_DOM_ID_LENS[id as usize] = dn;
                                // T2: elemento real no registro (texto chega
                                // no seg_end, 1o segmento do link)
                                dom_reg(&LINK_DOM_IDS[id as usize][..dn as usize], b"a", attrs, &[], -1, id);
                                lay.link_active = id;
                                lay.seg_start = lay.cur_len;
                                lay.seg_line = lay.cur_line;
                                lay.seg_fg = lay.cur_style.fg;
                            }
                        }
                    }
                } else if is(b"form") {
                    if closing {
                        lay.form_idx = -1;
                        lay.form_action_len = 0;
                        lay.form_method_post = false;
                    } else {
                        lay.form_idx = lay.form_counter;
                        lay.form_counter += 1;
                        lay.form_action = [0; 256];
                        lay.form_action_len = 0;
                        lay.form_method_post = false;
                        if let Some(m) = attr_val(attrs, b"method") {
                            lay.form_method_post = eq_ci(m, b"post");
                        }
                        if let Some(a) = attr_val(attrs, b"action") {
                            let n = a.len().min(255);
                            lay.form_action[..n].copy_from_slice(&a[..n]);
                            lay.form_action_len = n;
                        }
                    }
                } else if is(b"input") && !closing {
                    let ty = attr_val(attrs, b"type").unwrap_or(b"text");
                    let is_hidden_inp = eq_ci(ty, b"hidden");
                    let is_button = eq_ci(ty, b"submit") || eq_ci(ty, b"button") || eq_ci(ty, b"reset") || eq_ci(ty, b"image");
                    let is_submit_btn = eq_ci(ty, b"submit") || eq_ci(ty, b"image");
                    if is_button {
                        // botao de submit: cria campo clicavel para submit_input()
                        if N_INPUTS < MAX_INPUTS {
                            let fid = N_INPUTS;
                            {
                                let f = &mut INPUTS[fid];
                                *f = INPUT_ZERO;
                                if let Some(nm) = attr_val(attrs, b"name") {
                                    let n = nm.len().min(47);
                                    f.name[..n].copy_from_slice(&nm[..n]);
                                    f.name_len = n as u16;
                                }
                                let dn = copy_dom_id(attrs, &mut f.dom_id);
                                f.dom_id_len = dn;
                                let label = attr_val(attrs, b"value").or_else(|| attr_val(attrs, b"aria-label")).unwrap_or(b"Enviar");
                                let n = label.len().min(255);
                                f.val[..n].copy_from_slice(&label[..n]);
                                f.val_len = n as u16;
                                f.cursor = n as u16;
                                let an = lay.form_action_len.min(255);
                                f.action[..an].copy_from_slice(&lay.form_action[..an]);
                                f.action_len = an as u16;
                                f.form_idx = lay.form_idx;
                                f.method_post = lay.form_method_post;
                                f.is_submit = is_submit_btn;
                            }
                            N_INPUTS += 1;
                            dom_restore_input_val(fid);
                            dom_reg(&INPUTS[fid].dom_id[..INPUTS[fid].dom_id_len as usize], b"button", attrs, &INPUTS[fid].val[..INPUTS[fid].val_len as usize], fid as i32, -1);
                            lay.input_active = fid as i32;
                            lay.seg_fg = -1;
                            lay.seg_start = lay.cur_len;
                            lay.seg_line = lay.cur_line;
                            let vlen = INPUTS[fid].val_len as usize;
                            emit_text_words(&mut lay, &INPUTS[fid].val[..vlen]);
                            lay.seg_end();
                            lay.newline();
                        }
                    } else if N_INPUTS < MAX_INPUTS {
                        // campo editavel (ou hidden): registra e desenha a caixa
                        let mut disp = [0u8; 256];
                        let mut disp_len = 0usize;
                        let fid = N_INPUTS;
                        {
                            let f = &mut INPUTS[fid];
                            *f = INPUT_ZERO;
                            if let Some(nm) = attr_val(attrs, b"name") {
                                let n = nm.len().min(47);
                                f.name[..n].copy_from_slice(&nm[..n]);
                                f.name_len = n as u16;
                            }
                            let dn = copy_dom_id(attrs, &mut f.dom_id);
                            f.dom_id_len = dn;
                            let phsrc = attr_val(attrs, b"placeholder")
                                .or_else(|| attr_val(attrs, b"aria-label"))
                                .or_else(|| attr_val(attrs, b"title"));
                            if let Some(ph) = phsrc {
                                let n = ph.len().min(63);
                                f.ph[..n].copy_from_slice(&ph[..n]);
                                f.ph_len = n as u8;
                            }
                            if let Some(v) = attr_val(attrs, b"value") {
                                let n = v.len().min(255);
                                f.val[..n].copy_from_slice(&v[..n]);
                                f.val_len = n as u16;
                                f.cursor = n as u16;
                            }
                            let an = lay.form_action_len.min(255);
                            f.action[..an].copy_from_slice(&lay.form_action[..an]);
                            f.action_len = an as u16;
                            f.form_idx = lay.form_idx;
                            f.hidden = is_hidden_inp;
                            f.method_post = lay.form_method_post;
                            if f.val_len > 0 {
                                disp_len = f.val_len as usize;
                                disp[..disp_len].copy_from_slice(&f.val[..disp_len]);
                            } else if f.ph_len > 0 {
                                disp_len = f.ph_len as usize;
                                disp[..disp_len].copy_from_slice(&f.ph[..disp_len]);
                            }
                        }
                        N_INPUTS += 1;
                        dom_restore_input_val(fid);
                        let reg_text: &[u8] = if disp_len > 0 { &disp[..disp_len] } else { &[] };
                        dom_reg(&INPUTS[fid].dom_id[..INPUTS[fid].dom_id_len as usize], b"input", attrs, reg_text, fid as i32, -1);
                        if !is_hidden_inp {
                            // largura da caixa: atributo size= (como no
                            // navegador real) ou 18 colunas
                            let sz = attr_int(attrs, b"size") as usize;
                            let box_chars = if sz > 0 { sz.clamp(6, 64) } else { 18 };
                            lay.input_active = fid as i32;
                            lay.seg_fg = -1;
                            lay.seg_start = lay.cur_len;
                            lay.seg_line = lay.cur_line;
                            if lay.cur_len + box_chars >= lay.eff_width && lay.cur_len > 0 {
                                lay.newline();
                                lay.seg_start = lay.cur_len;
                                lay.seg_line = lay.cur_line;
                            }
                            if disp_len == 0 {
                                for _ in 0..box_chars {
                                    lay.put(b' ');
                                }
                            } else {
                                emit_text_words(&mut lay, &disp[..disp_len]);
                                let used = lay.cur_len.saturating_sub(lay.seg_start);
                                for _ in used..box_chars {
                                    lay.put(b' ');
                                }
                            }
                            lay.seg_end();
                            lay.newline();
                        }
                    }
                } else if is(b"textarea") {
                    if closing {
                        lay.seg_end();
                        lay.newline();
                    } else if N_INPUTS < MAX_INPUTS {
                        let mut disp = [0u8; 64];
                        let mut disp_len = 0usize;
                        let fid = N_INPUTS;
                        {
                            let f = &mut INPUTS[fid];
                            *f = INPUT_ZERO;
                            if let Some(nm) = attr_val(attrs, b"name") {
                                let n = nm.len().min(47);
                                f.name[..n].copy_from_slice(&nm[..n]);
                                f.name_len = n as u16;
                            }
                            let dn = copy_dom_id(attrs, &mut f.dom_id);
                            f.dom_id_len = dn;
                            let phsrc = attr_val(attrs, b"placeholder")
                                .or_else(|| attr_val(attrs, b"aria-label"))
                                .or_else(|| attr_val(attrs, b"title"));
                            if let Some(ph) = phsrc {
                                let n = ph.len().min(63);
                                f.ph[..n].copy_from_slice(&ph[..n]);
                                f.ph_len = n as u8;
                                disp_len = n;
                                disp[..n].copy_from_slice(&f.ph[..n]);
                            }
                            let an = lay.form_action_len.min(255);
                            f.action[..an].copy_from_slice(&lay.form_action[..an]);
                            f.action_len = an as u16;
                            f.form_idx = lay.form_idx;
                        }
                        N_INPUTS += 1;
                        dom_restore_input_val(fid);
                        dom_reg(&INPUTS[fid].dom_id[..INPUTS[fid].dom_id_len as usize], b"textarea", attrs, &disp[..disp_len], fid as i32, -1);
                        lay.input_active = fid as i32;
                        lay.seg_fg = -1;
                        lay.seg_start = lay.cur_len;
                        lay.seg_line = lay.cur_line;
                        if disp_len == 0 {
                            if lay.cur_len + 18 >= lay.eff_width && lay.cur_len > 0 {
                                lay.newline();
                                lay.seg_start = lay.cur_len;
                                lay.seg_line = lay.cur_line;
                            }
                            for _ in 0..18 {
                                lay.put(b' ');
                            }
                        } else {
                            emit_text_words(&mut lay, &disp[..disp_len]);
                        }
                    }
                } else if is(b"img") && !closing {
                    // imagem em linha propria (decodifica depois, no relayout);
                    // o alt fica como fallback se nao decodificar (ex.: JPEG)
                    let mut reg_line = lay.cur_line as i32;
                    let mut reg_x0 = lay.cur_len as i32 * 8;
                    if lay.cur_len > 0 {
                        lay.newline();
                        reg_line = lay.cur_line as i32;
                        reg_x0 = 0;
                    }
                    // captura alt para placeholder (antes de emitir no layout)
                    let alt_bytes = attr_val(attrs, b"alt").unwrap_or(b"");
                    let alt_display = if !alt_bytes.is_empty() { alt_bytes } else { b"IMG" };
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
                    if let Some(srcv) = attr_val(attrs, b"src") {
                        if N_IMGS < MAX_IMGS && !srcv.is_empty() && lay.hidden_depth == 0 {
                            if let Some(u) = parse_url(srcv, base_parsed.as_ref()) {
                                let mut ub = [0u8; 256];
                                let un = url_to_string(&u, &mut ub);
                                if un > 1 {
                                    let r = &mut IMGS[N_IMGS];
                                    *r = IMGREF_ZERO;
                                    r.url[..un].copy_from_slice(&ub[..un]);
                                    r.url_len = un as u16;
                                    r.line = reg_line;
                                    r.x0 = reg_x0;
                                    r.dw = attr_int(attrs, b"width");
                                    r.dh = attr_int(attrs, b"height");
                                    // guarda alt truncado para placeholder
                                    let alen = alt_display.len().min(31);
                                    r.alt[..alen].copy_from_slice(&alt_display[..alen]);
                                    r.alt_len = alen as u8;
                                    N_IMGS += 1;
                                    { let mut ln=Line::new(); ln.s(b"[KLOG] WEB imgreg "); ln.s(&ub[..un.min(120)]); ln.emit(); }
                                }
                            }
                        } else if !srcv.is_empty() && lay.hidden_depth != 0 {
                            { let mut ln=Line::new(); ln.s(b"[KLOG] WEB img hidden src="); ln.s(&srcv[..srcv.len().min(80)]); ln.emit(); }
                        }
                    }
                    lay.newline();
                    // reserva o espaco vertical da imagem (senao ela
                    // sobrepoe o texto seguinte): altura/16 linhas
                    {
                        let dh = attr_int(attrs, b"height") as i32;
                        let extra = if dh > 16 { ((dh / 16) - 1).min(5) } else { 1 };
                        for _ in 0..extra {
                            lay.newline_force();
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
        lay.seg_end();
        lay.flush_line();
        N_LINES = lay.cur_line.min(MAX_LINES);
        // T2: ocultos por id sobrevivem ao re-parse; segs recalculados (usando buffers estaticos)
        for i in 0..N_DOM_EL.min(MAX_DOM_EL) {
            let dl = DOM_EL[i].id_len as usize;
            if dl > 0 {
                for k in 0..hid_n {
                    if DOM_HID_LENS[k] as usize == dl && DOM_EL[i].id[..dl] == DOM_HID_IDS[k][..dl] {
                        DOM_EL[i].hidden = DOM_HID_FLAGS[k];
                        break;
                    }
                }
            }
        }
        // SELECT snapshot: restore selected by dom_id for carry-over across relayout
        let sel_n = N_SELECTS.min(MAX_SELECTS);
        for i in 0..N_SELECTS.min(MAX_SELECTS) {
            let dl = SELECTS[i].dom_id_len as usize;
            if dl > 0 {
                for k in 0..sel_n {
                    if SEL_HID_LENS[k] as usize == dl && SELECTS[i].dom_id[..dl] == SEL_HID_IDS[k][..dl] {
                        let restored = SEL_HID_SELECTED[k] as usize;
                        if restored < SELECTS[i].opt_count as usize {
                            SELECTS[i].selected = restored as u8;
                        }
                        break;
                    }
                }
            }
        }
        dom_recompute_seg_hidden();
    }
}

// ---------- HTTP ----------
struct FetchOk {
    status: u16,
}

/// Metadados da resposta HTTP (headers uteis p/ CSS e downloads).
#[derive(Clone, Copy)]
struct FetchMeta {
    status: u16,
    body_len: usize,
    ctype: [u8; 64],
    ctype_len: usize,
    disp: [u8; 128],
    disp_len: usize,
}

#[derive(Clone, Copy)]
struct Cookie {
    host: [u8; 64],
    host_len: u8,
    name: [u8; 32],
    name_len: u8,
    value: [u8; 96],
    value_len: u8,
    used: bool,
}
const COOKIE_ZERO: Cookie = Cookie { host:[0;64], host_len:0, name:[0;32], name_len:0, value:[0;96], value_len:0, used:false };
static mut COOKIES: [Cookie; 48] = [COOKIE_ZERO; 48];

fn trim_b(b: &[u8]) -> &[u8] {
    let mut s=0; let mut e=b.len();
    while s<e && (b[s]==b' '||b[s]==b'\t'||b[s]==b'\r'||b[s]==b'\n'){s+=1;}
    while e>s && (b[e-1]==b' '||b[e-1]==b'\t'||b[e-1]==b'\r'||b[e-1]==b'\n'){e-=1;}
    &b[s..e]
}

unsafe fn cookie_store(host: &[u8], set_cookie: &[u8]) {
    let mut nv = set_cookie;
    if let Some(p) = nv.iter().position(|&c| c==b';') { nv = &nv[..p]; }
    let eq = match nv.iter().position(|&c| c==b'=') { Some(i)=>i, None=>return };
    let name = trim_b(&nv[..eq]); let value = trim_b(&nv[eq+1..]);
    if name.is_empty() { return; }
    for i in 0..48 { let c=&mut COOKIES[i];
        if c.used && (c.host_len as usize)==host.len() && &c.host[..host.len()]==host
            && (c.name_len as usize)==name.len() && &c.name[..name.len()]==name {
            let vn=value.len().min(95); c.value[..vn].copy_from_slice(&value[..vn]); c.value_len=vn as u8; return; }
    }
    for i in 0..48 { let c=&mut COOKIES[i]; if !c.used {
        *c=COOKIE_ZERO; c.used=true;
        let hn=host.len().min(63); c.host[..hn].copy_from_slice(&host[..hn]); c.host_len=hn as u8;
        let nn=name.len().min(31); c.name[..nn].copy_from_slice(&name[..nn]); c.name_len=nn as u8;
        let vn=value.len().min(95); c.value[..vn].copy_from_slice(&value[..vn]); c.value_len=vn as u8;
        return; } }
}

unsafe fn cookie_header_for(host: &[u8], out: &mut [u8]) -> usize {
    let mut n=0usize; let mut first=true;
    for i in 0..48 { let c=&COOKIES[i]; if !c.used {continue;}
        let ch=&c.host[..c.host_len as usize];
        if ch!=host { continue; }
        if !first { if n+2>=out.len(){break;} out[n]=b';'; out[n+1]=b' '; n+=2; }
        first=false;
        let nn=c.name_len as usize; let vn=c.value_len as usize;
        if n+nn+1+vn>=out.len(){break;}
        out[n..n+nn].copy_from_slice(&c.name[..nn]); n+=nn; out[n]=b'='; n+=1; out[n..n+vn].copy_from_slice(&c.value[..vn]); n+=vn;
    }
    n
}

unsafe fn cookies_save() {
    let dir = b"/usuario/trixie/web\x00";
    sc(34, dir.as_ptr() as i64, 0, 0, 0, 0, 0);
    let mut buf = [0u8; 4096];
    let mut n = 0usize;
    for i in 0..48 {
        let c = &COOKIES[i]; if !c.used { continue; }
        let line = [&c.host[..c.host_len as usize], b"	", &c.name[..c.name_len as usize], b"=", &c.value[..c.value_len as usize], b"
"];
        for part in line { for &ch in part { if n < buf.len() { buf[n]=ch; n+=1; } } }
    }
    let path = b"/usuario/trixie/web/cookies.txt\x00";
    let _ = sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, n as i64, 0, 0, 0);
}

unsafe fn cookies_load() {
    let path = b"/usuario/trixie/web/cookies.txt\0";
    let mut buf = [0u8; 4096];
    let rc = sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0);
    if rc <= 0 { return; }
    let n = rc as usize;
    let mut i = 0usize;
    while i < n {
        let mut j=i; while j<n && buf[j]!=b'\n' { j+=1; }
        let line=&buf[i..j];
        if let Some(tab)=line.iter().position(|&c| c==b'\t') {
            let host=&line[..tab];
            let rest=&line[tab+1..];
            if let Some(eq)=rest.iter().position(|&c| c==b'=') {
                let name=&rest[..eq]; let val=&rest[eq+1..];
                for k in 0..48 { let c=&mut COOKIES[k]; if !c.used {
                    *c=COOKIE_ZERO; c.used=true;
                    let hn=host.len().min(63); c.host[..hn].copy_from_slice(&host[..hn]); c.host_len=hn as u8;
                    let nn=name.len().min(31); c.name[..nn].copy_from_slice(&name[..nn]); c.name_len=nn as u8;
                    let vn=val.len().min(95); c.value[..vn].copy_from_slice(&val[..vn]); c.value_len=vn as u8;
                    break; }
                }
            }
        }
        i=j+1;
    }
}

unsafe fn store_response_cookies(head: &[u8], host: &[u8]) {
    // iterate header lines
    let mut i=0usize;
    while i < head.len() {
        // find line end
        let mut j=i; while j<head.len() && head[j]!=b'\n' { j+=1; }
        let line = &head[i..j];
        let line = if line.ends_with(b"\r") { &line[..line.len()-1] } else { line };
        if line.len() > 12 {
            let name = &line[..12];
            let mut is_sc = true;
            let needle = b"set-cookie:";
            for k in 0..11 { let a=name[k]; let b=needle[k]; let aa=if a>=b'A'&&a<=b'Z'{a+32}else{a}; if aa!=b { is_sc=false; break; } }
            // manual case-insensitive check
            if line.len()>=11 {
                let mut ok=true;
                for k in 0..11 { let a=line[k]; let aa=if a>=b'A'&&a<=b'Z'{a+32}else{a}; if aa!=b"set-cookie:"[k] { ok=false; break; } }
                if ok { cookie_store(host, trim_b(&line[11..])); cookies_save(); }
            }
        }
        i = j+1;
    }
}
const FETCH_META_ZERO: FetchMeta = FetchMeta {
    status: 0, body_len: 0, ctype: [0; 64], ctype_len: 0, disp: [0; 128], disp_len: 0,
};

/// Busca a URL uma vez (sem seguir redirect) para `buf` (corpo sem
/// headers, dechunkado se preciso). Retorna Some(status) ou None
/// (erro de rede). Redirects voltam com status 3xx e "REDIR:" em
/// out_status, como antes.
unsafe fn http_fetch_into(url: &Url, buf: *mut u8, cap: usize, out_status: &mut [u8; 256], meta: &mut FetchMeta, prog: Option<(*mut Browser, *mut FxSurface)>, post_body: Option<&[u8]>) -> Option<u16> {
    unsafe {
        *meta = FETCH_META_ZERO;
        // progresso visual: atualiza status + redesenha (janela nao congela)
        let mut show_status = |label: &[u8]| unsafe {
            {
                let mut ln = Line::new();
                ln.s(b"[KLOG] WEB fase ");
                ln.s(label);
                ln.s(b" t=");
                ln.dec(sys_ticks() as u64);
                ln.emit();
            }
            if let Some((pb, pd)) = prog {
                if !pb.is_null() && !pd.is_null() {
                    let bb = &mut *pb;
                    let dd = &mut *pd;
                    bb.set_status(label);
                    bb.loading_phase += 1;
                    let ww = dd.w as i32;
                    let hh = dd.h as i32;
                    if ww > 0 && hh > 0 {
                        draw(bb, dd, ww, hh, -100, -100);
                        trixie_irongfx::fx_present(dd);
                    }
                }
            }
        };
        let ip = dns_resolve(url.host_str());
        if ip == 0 {
            let m = b"DNS: nao resolveu o host";
            out_status[..m.len()].copy_from_slice(m);
            return None;
        }
        show_status(b"Conectando...");
        let fd = sc(110, 1, 0, 0, 0, 0, 0);
        if fd < 0 {
            return None;
        }
        let addr = SockAddr { ip, port: url.port, pad: 0 };
        if sc(112, fd, &addr as *const SockAddr as i64, 6000, 0, 0, 0) != 0 {
            let m = b"Conexao: falhou ao conectar";
            out_status[..m.len()].copy_from_slice(m);
            let _ = sc(119, fd, 0, 0, 0, 0, 0);
            return None;
        }
        show_status(if url.https { b"Handshake TLS..." } else { b"Enviando requisicao..." });
        // HTTPS: handshake TLS 1.2 (ECDHE-RSA-AES128GCM-SHA256)
        let mut tls_conn: Option<tls::Tls> = None;
        if url.https {
            match tls::tls_connect(fd, url.host_str(), Some(ip)) {
                Ok(t) => {
                    tls_conn = Some(t);
                    show_status(b"TLS OK - baixando...");
                }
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
        // GET/POST
        let mut req = [0u8; 1536];
        let mut rn = 0usize;
        let put = |req: &mut [u8; 1536], rn: &mut usize, s: &[u8]| {
            for &c in s {
                if *rn < req.len() {
                    req[*rn] = c;
                    *rn += 1;
                }
            }
        };
        let is_post = post_body.is_some();
        let post_data: &[u8] = post_body.unwrap_or(&[]);
        put(&mut req, &mut rn, if is_post { b"POST " } else { b"GET " });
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
        if FORCE_IDENTITY {
            put(&mut req, &mut rn, b"\r\nUser-Agent: TrixieOS-Web/1.0\r\nAccept: text/html,*/*\r\nAccept-Encoding: identity\r\nConnection: close\r\n");
        } else {
            put(&mut req, &mut rn, b"\r\nUser-Agent: TrixieOS-Web/1.0\r\nAccept: text/html,*/*\r\nAccept-Encoding: gzip, deflate, identity\r\nConnection: close\r\n");
        }
        // cookies
        {
            let mut cbuf = [0u8; 512];
            let cn = cookie_header_for(url.host_str(), &mut cbuf);
            if cn > 0 {
                put(&mut req, &mut rn, b"Cookie: ");
                put(&mut req, &mut rn, &cbuf[..cn]);
                put(&mut req, &mut rn, b"\r\n");
            }
        }
        if is_post {
            put(&mut req, &mut rn, b"Content-Type: application/x-www-form-urlencoded\r\nContent-Length: ");
            let mut nbuf=[0u8;16]; let mut n=post_data.len(); let mut ni=16usize; if n==0{ni-=1;nbuf[ni]=b'0';} while n>0 { ni-=1; nbuf[ni]=b'0'+(n%10) as u8; n/=10; }
            put(&mut req, &mut rn, &nbuf[ni..16]);
            put(&mut req, &mut rn, b"\r\n");
        }
        put(&mut req, &mut rn, b"\r\n");
        if is_post {
            for &byte in post_data { if rn < req.len() { req[rn]=byte; rn+=1; } }
        }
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

        // le ate' EOF/timeout/cap — ou ate' o Content-Length
        // declarado (nao espera o timeout do recv no fim).
        let page = buf;
        let mut total = 0usize;
        let mut chunks = 0u64;
        let mut expected_end: usize = 0;
        let mut hdr_parsed = false;
        let mut idle_tries: u32 = 0;
        loop {
            if total >= cap {
                break;
            }
            let want = (cap - total).min(65536);
            let n = match tls_conn.as_mut() {
                Some(t) => t.recv_app(core::slice::from_raw_parts_mut(page.add(total), want)),
                None => sc(114, fd, page.add(total) as i64, want as i64, 1000, 0, 0),
            };
            if n <= 0 {
                // se ja temos content-length e falta dados, tenta de novo
                if expected_end > 0 && total < expected_end {
                    idle_tries += 1;
                    if idle_tries < 60 { unsafe { sc(16, 10, 0, 0, 0, 0, 0); } continue; }
                } else if expected_end == 0 && total > 0 && !hdr_parsed {
                    // sem header completo ainda
                    idle_tries += 1;
                    if idle_tries < 60 { unsafe { sc(16, 10, 0, 0, 0, 0, 0); } continue; }
                } else if expected_end == 0 && total > 0 && hdr_parsed {
                    // chunked: so' encerra quando o ultimo chunk chegou
                    // (0\r\n\r\n); senao insiste mais um pouco.
                    let raw = core::slice::from_raw_parts(page, total);
                    let hb = header_end(raw).unwrap_or(0);
                    if hb > 0 && chunked_complete(&raw[hb..]) {
                        // completo
                    } else if n < 0 {
                        // timeout sem dados: insiste um pouco
                        idle_tries += 1;
                        if idle_tries < 300 { unsafe { sc(16, 10, 0, 0, 0, 0, 0); } continue; }
                    } else {
                        // EOF com corpo chunked incompleto: download truncado.
                        let m = b"Download incompleto (recarregue)";
                        out_status[..m.len()].copy_from_slice(m);
                        meta.body_len = 0;
                        return None;
                    }
                } else {
                    idle_tries += 1;
                    if idle_tries < 60 { unsafe { sc(16, 10, 0, 0, 0, 0, 0); } continue; }
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] WEB recv end n=");
                // n can be negative
                if n < 0 { ln.s(b"-"); ln.dec((-n) as u64); } else { ln.dec(n as u64); }
                ln.s(b" total=");
                ln.dec(total as u64);
                ln.emit();
                break;
            }
            idle_tries = 0;
            total += n as usize;
            chunks += 1;
            if !hdr_parsed && total >= 64 {
                let raw0 = core::slice::from_raw_parts(page, total);
                let mut hend0: Option<usize> = None;
                let mut ii = 0usize;
                while ii < total {
                    if ii + 3 < total && raw0[ii] == 0x0D && raw0[ii + 1] == 0x0A && raw0[ii + 2] == 0x0D && raw0[ii + 3] == 0x0A {
                        hend0 = Some(ii + 4);
                        break;
                    }
                    if ii + 1 < total && raw0[ii] == 0x0A && raw0[ii + 1] == 0x0A {
                        hend0 = Some(ii + 2);
                        break;
                    }
                    ii += 1;
                }
                if let Some(hend0) = hend0 {
                    hdr_parsed = true;
                    let head0 = &raw0[..hend0];
                    if !contains_ci(head0, b"transfer-encoding: chunked") {
                        if let Some(cl) = header_val(head0, b"Content-Length") {
                            let mut v: usize = 0;
                            let mut any = false;
                            for &c in cl {
                                if c.is_ascii_digit() {
                                    v = v.saturating_mul(10).saturating_add((c - b'0') as usize);
                                    any = true;
                                } else if any {
                                    break;
                                }
                            }
                            if any {
                                expected_end = hend0 + v;
                                { let mut ln=Line::new(); ln.s(b"[KLOG] WEB set expected_end="); ln.dec(expected_end as u64); ln.s(b" cl="); ln.dec(v as u64); ln.emit(); }
                            }
                        }
                    }
                }
            }
            if expected_end > 0 && total >= expected_end {
                { let mut ln=Line::new(); ln.s(b"[KLOG] WEB break expected_end="); ln.dec(expected_end as u64); ln.s(b" total="); ln.dec(total as u64); ln.emit(); }
                break;
            }
            if chunks % 128 == 0 {
                let mut lb = [0u8; 80];
                let mut ln2 = 0usize;
                for &c in b"Baixando... " { if ln2 < 79 { lb[ln2] = c; ln2 += 1; } }
                ln2 += dec_to_buf((total / 1024) as u64, &mut lb[ln2..]);
                for &c in b" KB" { if ln2 < 79 { lb[ln2] = c; ln2 += 1; } }
                show_status(&lb[..ln2]);
            }
        }
        let _ = sc(119, fd, 0, 0, 0, 0, 0);

        meta.body_len = total;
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
            meta.body_len = 0;
            return None;
        }
        let hend = pos;
        let status = parse_status(&raw[..hend]);
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] WEB hdr hend=");
            ln.dec(hend as u64);
            ln.s(b" total=");
            ln.dec(total as u64);
            ln.s(b" chunked=");
            ln.dec(if contains_ci(&raw[..hend], b"transfer-encoding: chunked") { 1 } else { 0 });
            if let Some(cl) = header_val(&raw[..hend], b"Content-Length") {
                ln.s(b" cl=");
                // log first digits
                let mut n: u64 = 0; let mut any=false;
                for &c in cl { if c.is_ascii_digit(){ n=n*10 + (c-b'0') as u64; any=true;} else if any {break;} }
                ln.dec(n);
            }
            ln.emit();
        }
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
            store_response_cookies(head, url.host_str());
            if contains_ci(head, b"transfer-encoding: chunked") {
                chunked = true;
            }

            if let Some(v) = header_val(head, b"Location") {
                let n = v.len().min(255);
                location[..n].copy_from_slice(&v[..n]);
                loc_len = n;
            }
            if let Some(v) = header_val(head, b"Content-Type") {
                let vv = css_trim(v);
                let n = vv.len().min(63);
                meta.ctype[..n].copy_from_slice(&vv[..n]);
                meta.ctype_len = n;
            }
            if let Some(v) = header_val(head, b"Content-Disposition") {
                if let Some(fi) = find_ci_at(v, b"filename", 0) {
                    let mut k = fi + 8;
                    while k < v.len() && (v[k] == b' ' || v[k] == b'=' || v[k] == b'\t') { k += 1; }
                    if k < v.len() {
                        let (s0, e0) = if v[k] == b'"' || v[k] == b'\'' {
                            let q = v[k];
                            let s0 = k + 1;
                            let mut e0 = s0;
                            while e0 < v.len() && v[e0] != q { e0 += 1; }
                            (s0, e0)
                        } else {
                            let s0 = k;
                            let mut e0 = s0;
                            while e0 < v.len() && v[e0] != b';' && v[e0] != b' ' { e0 += 1; }
                            (s0, e0)
                        };
                        let n = (e0 - s0).min(127);
                        meta.disp[..n].copy_from_slice(&v[s0..s0 + n]);
                        meta.disp_len = n;
                    }
                }
            }
        }
        let body_off = hend;
        let mut body_len = total - body_off;
        if chunked {
            body_len = dechunk_buf(page, body_off, body_len);
        }
        // move corpo p/ o inicio do buffer
        if body_off > 0 {
            core::ptr::copy(page.add(body_off), page, body_len);
        }
        // descompressao gzip/deflate (fallback seguro)
        let is_gzip = body_len >= 2 && unsafe { *page == 0x1F && *page.add(1) == 0x8B };
        let is_deflate = !is_gzip && contains_ci(&raw[..hend], b"content-encoding: deflate");
        let enc_gzip = is_gzip || contains_ci(&raw[..hend], b"content-encoding: gzip");
        if enc_gzip || is_deflate {
            let clen = body_len;
            if clen > (1 << 20) {
                let m = b"erro: compressao grande";
                out_status[..m.len()].copy_from_slice(m);
                meta.body_len = 0;
                return None;
            }
            // Copia temporaria no heap do corpo comprimido (inflate sobrescreve `page`).
            // Liberada ao sair do bloco; guarda de 1 MiB preservada para o retry identity.
            let mut dtmp = alloc::vec![0u8; clen];
            core::ptr::copy_nonoverlapping(page, dtmp.as_mut_ptr(), clen);
            let mut out = if enc_gzip {
                inflate::inflate_gzip(&dtmp[..clen], core::slice::from_raw_parts_mut(page, cap))
            } else {
                inflate::inflate_deflate(&dtmp[..clen], core::slice::from_raw_parts_mut(page, cap))
                    .or_else(|| inflate::inflate_zlib(&dtmp[..clen], core::slice::from_raw_parts_mut(page, cap)))
            };
            if out.is_none() && enc_gzip {
                out = inflate::inflate_zlib(&dtmp[..clen], core::slice::from_raw_parts_mut(page, cap))
                    .or_else(|| inflate::inflate_deflate(&dtmp[..clen], core::slice::from_raw_parts_mut(page, cap)));
            }
            if let Some(n) = out {
                body_len = n;
            } else {
                let m = b"erro: compressao gzip/deflate";
                out_status[..m.len()].copy_from_slice(m);
                meta.body_len = 0;
                return None;
            }
        }
        meta.body_len = body_len;
        meta.status = status;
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


// ---------- CSS externo/embarcado: coleta + fetch ----------
const CSSBUF_CAP: usize = 256 * 1024;
// CSSBUF saiu do BSS: e alocado no heap so durante collect_css e liberado ao fim
// (parse_css copia os seletores para CSS_RULES, nao retem fatias do buffer).
static mut CSS_LEN: usize = 0;
static mut CSS_PENDING: bool = false;
static mut CSS_BASE: [u8; 256] = [0; 256];
static mut CSS_BASE_LEN: usize = 0;


unsafe fn css_append_bytes(cssbuf: &mut [u8], data: &[u8]) {
    unsafe {
        let cap = cssbuf.len();
        if CSS_LEN >= cap { return; }
        let n = data.len().min(cap - CSS_LEN);
        cssbuf[CSS_LEN..CSS_LEN + n].copy_from_slice(&data[..n]);
        CSS_LEN += n;
        if CSS_LEN < cap {
            cssbuf[CSS_LEN] = b'\n';
            CSS_LEN += 1;
        }
    }
}

/// Busca uma folha CSS (segue ate 3 redirects) e anexa ao cssbuf.
unsafe fn fetch_append_css(cssbuf: &mut [u8], start: &Url) -> bool {
    unsafe {
        let cap = cssbuf.len();
        let mut cur = [0u8; 256];
        let mut cur_len = url_to_string(start, &mut cur);
        for _hop in 0..3 {
            let u = match parse_url(&cur[..cur_len], None) {
                Some(u) => u,
                None => return false,
            };
            if CSS_LEN >= cap { return false; }
            let mut st = [0u8; 256];
            let mut meta = FETCH_META_ZERO;
            let bufp = cssbuf.as_mut_ptr().add(CSS_LEN);
            match http_fetch_into(&u, bufp, cap - CSS_LEN, &mut st, &mut meta, None, None) {
                Some(status) => {
                    if status == 301 || status == 302 || status == 303 || status == 307 || status == 308 {
                        let loc = &st[6..];
                        let ll = loc.iter().position(|&c| c == 0).unwrap_or(loc.len());
                        match parse_url(&loc[..ll], Some(&u)) {
                            Some(nu) => {
                                cur_len = url_to_string(&nu, &mut cur);
                                continue;
                            }
                            None => return false,
                        }
                    }
                    CSS_LEN += meta.body_len;
                    if CSS_LEN < cap {
                        cssbuf[CSS_LEN] = b'\n';
                        CSS_LEN += 1;
                    }
                    return true;
                }
                None => return false,
            }
        }
        false
    }
}

/// Coleta <style> e <link rel=stylesheet> do documento (em ordem),
/// busca as folhas externas e faz parse do CSS concatenado.
unsafe fn collect_css(page: &[u8], base: &Url) {
    unsafe {
        CSS_N = 0;
        CSS_LEN = 0;
        let mut cssbuf = alloc::vec![0u8; CSSBUF_CAP];
        let mut sheets = 0usize;
        let mut i = 0usize;
        while i < page.len() {
            let style_at = find_ci_at(page, b"<style", i);
            let link_at = find_ci_at(page, b"<link", i);
            let (at, is_style) = match (style_at, link_at) {
                (Some(a), Some(b)) => if a <= b { (a, true) } else { (b, false) },
                (Some(a), None) => (a, true),
                (None, Some(b)) => (b, false),
                (None, None) => break,
            };
            if is_style {
                let mut j = at + 6;
                while j < page.len() && page[j] != b'>' { j += 1; }
                if j >= page.len() { break; }
                j += 1;
                let end = find_ci_at(page, b"</style", j).unwrap_or(page.len());
                css_append_bytes(&mut cssbuf, &page[j..end]);
                i = if end > j { end } else { j };
            } else {
                let mut j = at + 5;
                while j < page.len() && page[j] != b'>' { j += 1; }
                if j > page.len() { break; }
                let attrs = &page[at + 5..j.min(page.len())];
                i = (j + 1).min(page.len());
                let href = attr_val(attrs, b"href");
                let rel = attr_val(attrs, b"rel");
                let want = match rel {
                    Some(r) => contains_ci(r, b"stylesheet"),
                    None => match href {
                        Some(h) => {
                            let hh = match h.iter().position(|&c| c == b'?') {
                                Some(q) => &h[..q],
                                None => h,
                            };
                            hh.len() > 4 && eq_ci(&hh[hh.len() - 4..], b".css")
                        }
                        None => false,
                    },
                };
                if want && sheets < 4 {
                    if let Some(h) = href {
                        if let Some(u) = parse_url(h, Some(base)) {
                            sheets += 1;
                            fetch_append_css(&mut cssbuf, &u);
                        }
                    }
                }
            }
        }
        parse_css(&cssbuf[..CSS_LEN]);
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
fn find_ci_at(hay: &[u8], needle: &[u8], from: usize) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    let mut i = from.min(hay.len());
    while i + needle.len() <= hay.len() {
        if hay[i..i + needle.len()].iter().zip(needle.iter()).all(|(a, b)| tolower(*a) == tolower(*b)) {
            return Some(i);
        }
        i += 1;
    }
    None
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
/// Fim do cabecalho (apos a linha vazia) ou None.
fn header_end(raw: &[u8]) -> Option<usize> {
    let mut i = 0usize;
    while i < raw.len() {
        if i + 3 < raw.len() && raw[i] == 0x0D && raw[i+1] == 0x0A && raw[i+2] == 0x0D && raw[i+3] == 0x0A {
            return Some(i + 4);
        }
        if i + 1 < raw.len() && raw[i] == 0x0A && raw[i+1] == 0x0A {
            return Some(i + 2);
        }
        i += 1;
    }
    None
}

/// true se o corpo chunked terminou (chunk de tamanho 0).
fn chunked_complete(body: &[u8]) -> bool {
    let mut i = 0usize;
    loop {
        // tamanho do chunk em hex ate' CR/LF
        let mut sz: usize = 0;
        let mut any = false;
        while i < body.len() {
            let c = body[i];
            let v = if c.is_ascii_digit() { (c - b'0') as usize }
                else if (c >= b'a' && c <= b'f') { (c - b'a' + 10) as usize }
                else if (c >= b'A' && c <= b'F') { (c - b'A' + 10) as usize }
                else { break };
            sz = sz.saturating_mul(16).saturating_add(v);
            any = true;
            i += 1;
        }
        if !any { return false; }
        // consome CRLF (ou LF)
        while i < body.len() && (body[i] == b'\r' || body[i] == b'\n') { i += 1; }
        if sz == 0 { return true; }
        if i + sz > body.len() { return false; }
        i += sz;
        while i < body.len() && (body[i] == b'\r' || body[i] == b'\n') { i += 1; }
    }
}

unsafe fn dechunk_buf(buf: *mut u8, off: usize, len: usize) -> usize {
    unsafe {
        let base = buf.add(off);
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

// ---------- app (TXBrowser v2 - flat Win10) ----------
const TAB_H: i32 = 38;
const TOOLBAR_H: i32 = 44;
const BOOKMARK_H: i32 = 28;
const TOP_H: i32 = TAB_H + TOOLBAR_H + BOOKMARK_H;
const STATUS_H: i32 = 22;

static mut THEME_DARK: bool = true;
static mut SHOW_BOOKMARKS: bool = true;
static mut ECO_MODE: bool = false;

// paleta (dark / light)
fn th_bg() -> u32 { unsafe { if THEME_DARK { 0x1E1E1E } else { 0xF3F3F3 } } }
fn th_chrome() -> u32 { unsafe { if THEME_DARK { 0x2D2D2D } else { 0xFFFFFF } } }
fn th_chrome2() -> u32 { unsafe { if THEME_DARK { 0x252526 } else { 0xF7F7F7 } } }
fn th_text() -> u32 { unsafe { if THEME_DARK { 0xF1F1F1 } else { 0x1F1F1F } } }
fn th_muted() -> u32 { unsafe { if THEME_DARK { 0xA0A0A0 } else { 0x666666 } } }
fn th_border() -> u32 { unsafe { if THEME_DARK { 0x3F3F3F } else { 0xD0D0D0 } } }
fn th_accent() -> u32 { 0x0078D4 }
fn th_input() -> u32 { unsafe { if THEME_DARK { 0x3C3C3C } else { 0xFFFFFF } } }
fn th_tab_active() -> u32 { unsafe { if THEME_DARK { 0x1E1E1E } else { 0xFFFFFF } } }
fn th_tab_inactive() -> u32 { unsafe { if THEME_DARK { 0x2D2D2D } else { 0xECECEC } } }
fn th_btn_hover() -> u32 { unsafe { if THEME_DARK { 0x3E3E3E } else { 0xE5E5E5 } } }
fn th_status() -> u32 { unsafe { if THEME_DARK { 0x007ACC } else { 0x0078D4 } } }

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
    nav_error: bool,
    title: [u8; 64],
    title_len: usize,
    loading: bool,
    loading_phase: u64,
    page_is_download: bool,
    download_path: [u8; 160],
    download_path_len: usize,
    download_len: usize,
    // Sessao JS viva so' para a pagina atual; Box no heap via GLOBAL_ALLOC.
    // js_host e' o host exato usado p/ isolar cookies desta sessao.
    js: Option<Box<js::Js>>,
    js_host: [u8; 64],
    js_host_len: usize,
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
            nav_error: false,
            title: [0; 64],
            title_len: 0,
            loading: false,
            loading_phase: 0,
            page_is_download: false,
            download_path: [0; 160],
            download_path_len: 0,
            download_len: 0,
            js: None,
            js_host: [0; 64],
            js_host_len: 0,
        }
    }
    /// Descarta a sessao JS da pagina anterior (drop do Box libera no heap).
    fn clear_js(&mut self) {
        self.js = None;
        self.js_host = [0; 64];
        self.js_host_len = 0;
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
            let prefix: &[u8] = b"https://www.google.com/search?q=";
            let plen = prefix.len();
            if n + plen + 1 > 255 {
                return;
            }
            let mut t = [0u8; 256];
            for k in 0..plen {
                t[k] = prefix[k];
            }
            for k in 0..n {
                t[plen + k] = s[k];
            }
            for k in plen..plen + n {
                if t[k] == b' ' {
                    t[k] = b'+';
                }
            }
            t[plen + n] = 0;
            for k in 0..(n + plen) {
                b.addr[k] = t[k];
            }
            b.addr_len = n + plen;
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

/// Procura URL no índice do cache; devolve slot ou -1.
unsafe fn cache_find_url(url: &[u8]) -> i32 {
    let mut idx = [0u8; 2048];
    let n = vfs_read(b"/usuario/trixie/cache/index.txt\0", &mut idx).max(0) as usize;
    let mut pos = 0usize;
    let mut found: i32 = -1;
    while pos < n {
        let mut e = pos;
        while e < n && idx[e] != b'\n' { e += 1; }
        if e > pos + 2 && idx[pos] >= b'0' && idx[pos] <= b'9' && idx[pos+1] == b' ' {
            let slot = (idx[pos] - b'0') as i32;
            let u = &idx[pos+2..e];
            if u == url { found = slot; }
        }
        pos = if e < n { e + 1 } else { e };
    }
    found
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
        let pbuf = page_ensure(PAGE_CAP);
        let pslice = core::slice::from_raw_parts_mut(pbuf, PAGE_CAP);
        let n = vfs_read(&path[..pre.len()+5], pslice);
        if n > 0 {
            PAGE_LEN = n as usize;
            return true;
        }
        false
    }
}

/// Extrai o <title> do HTML para a aba.
fn extract_meta_refresh(html: &[u8], out: &mut [u8;256], delay_secs: &mut u32) -> usize {
    *delay_secs = 0;
    let mut i = 0usize;
    while i + 5 < html.len() {
        if html[i] == b'<' {
            // read tag name
            let mut j = i + 1;
            while j < html.len() && (html[j] == b' ' || html[j] == b'\n' || html[j] == b'\r' || html[j] == b'\t') { j+=1; }
            let ns = j;
            while j < html.len() && html[j].is_ascii_alphabetic() { j+=1; }
            let name = &html[ns..j];
            let mut is_meta = name.len()==4 && (name[0]|32)==b'm' && (name[1]|32)==b'e' && (name[2]|32)==b't' && (name[3]|32)==b'a';
            if is_meta {
                // find end of tag
                let mut te = j;
                while te < html.len() && html[te] != b'>' { te+=1; }
                let tag = &html[ns..te.min(html.len())];
                // look for http-equiv=refresh
                let tl = tag.len();
                let mut is_refresh = false;
                let mut k = 0usize;
                while k + 7 < tl {
                    let c = tag[k] | 32;
                    if c==b'r' && tl>=k+7 && (tag[k+1]|32)==b'e' && (tag[k+2]|32)==b'f' && (tag[k+3]|32)==b'r' && (tag[k+4]|32)==b'e' && (tag[k+5]|32)==b's' && (tag[k+6]|32)==b'h' { is_refresh=true; break; }
                    k+=1;
                }
                if is_refresh {
                    // delay em segundos: content="N;url=..." (parte inteira de N)
                    let mut cq = 0usize;
                    while cq + 8 <= tl {
                        if eq_ci(&tag[cq..cq + 7], b"content") && tag[cq + 7] == b'=' {
                            let mut r = cq + 8;
                            while r < tl && (tag[r] == b' ' || tag[r] == b'\t') { r += 1; }
                            if r < tl && (tag[r] == b'"' || tag[r] == b'\'') { r += 1; }
                            while r < tl && (tag[r] == b' ' || tag[r] == b'\t') { r += 1; }
                            let mut v: u32 = 0;
                            while r < tl && tag[r].is_ascii_digit() {
                                v = v.saturating_mul(10).saturating_add((tag[r] - b'0') as u32);
                                r += 1;
                            }
                            *delay_secs = v.min(3600);
                            break;
                        }
                        cq += 1;
                    }
                    // find url= in content
                    let mut p = 0usize;
                    while p + 4 < tl {
                        if (tag[p]|32)==b'u' && (tag[p+1]|32)==b'r' && (tag[p+2]|32)==b'l' && tag[p+3]==b'=' {
                            p += 4;
                            if p < tl && (tag[p]==b'"' || tag[p]==b'\'' ) { p+=1; }
                            let mut n=0usize;
                            while p < tl && n < 255 {
                                let c = tag[p];
                                if c==b'"' || c==b'\'' || c==b' ' || c==b'>' || c==b'\r' || c==b'\n' { break; }
                                out[n]=c; n+=1; p+=1;
                            }
                            if n>0 { return n; }
                        }
                        p+=1;
                    }
                }
                i = te;
            }
        }
        i += 1;
    }
    0
}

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


fn path_ext_is_binary(path: &[u8]) -> bool {
    let mut p = path;
    if let Some(q) = p.iter().position(|&c| c == b'?' || c == b'#') {
        p = &p[..q];
    }
    let exts: &[&[u8]] = &[
        b".zip", b".pdf", b".png", b".jpg", b".jpeg", b".gif", b".ico", b".bmp",
        b".exe", b".dll", b".iso", b".img", b".tar", b".gz", b".tgz", b".bz2",
        b".xz", b".7z", b".rar", b".mp3", b".mp4", b".avi", b".mov", b".wav",
        b".ogg", b".bin", b".drv", b".txpk", b".deb", b".rpm", b".dmg", b".apk",
    ];
    for e in exts {
        if p.len() >= e.len() && eq_ci(&p[p.len() - e.len()..], e) {
            return true;
        }
    }
    false
}
fn is_download(url: &Url, meta: &FetchMeta) -> bool {
    if meta.disp_len > 0 {
        return true;
    }
    let ct = &meta.ctype[..meta.ctype_len];
    if !ct.is_empty() {
        if contains_ci(ct, b"text/html") || contains_ci(ct, b"xhtml")
            || contains_ci(ct, b"text/plain") || contains_ci(ct, b"text/css")
            || contains_ci(ct, b"application/json") {
            return false;
        }
        return true;
    }
    path_ext_is_binary(url.path_str())
}
fn sanitize_filename(raw: &[u8], out: &mut [u8]) -> usize {
    let mut n = 0usize;
    for &c in raw {
        let ok = c.is_ascii_alphanumeric() || c == b'.' || c == b'-' || c == b'_';
        let ch = if ok { c } else { b'_' };
        if n < out.len() {
            out[n] = ch;
            n += 1;
        }
    }
    // "." / ".." / vazio viram nome generico
    if n == 0 || (n == 1 && out[0] == b'.') || (n == 2 && out[0] == b'.' && out[1] == b'.') {
        let g = b"download.bin";
        let m = g.len().min(out.len());
        out[..m].copy_from_slice(&g[..m]);
        return m;
    }
    n
}
fn url_basename(url: &Url, out: &mut [u8]) -> usize {
    let path = url.path_str();
    let mut end = path.len();
    if let Some(q) = path.iter().position(|&c| c == b'?' || c == b'#') {
        end = q;
    }
    let mut start = 0usize;
    let mut k = 0usize;
    while k < end {
        if path[k] == b'/' { start = k + 1; }
        k += 1;
    }
    if start >= end {
        return sanitize_filename(b"download.bin", out);
    }
    sanitize_filename(&path[start..end], out)
}
/// Salva `data` em /usuario/trixie/downloads/<nome> e devolve o
/// caminho (NUL-terminado) em out. Retorna o tamanho do caminho
/// ou 0 em erro.
unsafe fn save_download(data: &[u8], url: &Url, meta: &FetchMeta, out: &mut [u8; 192]) -> usize {
    unsafe {
        let _ = sc(34, b"/usuario/trixie/downloads\0".as_ptr() as i64, 0, 0, 0, 0, 0);
        let mut name = [0u8; 128];
        let mut nn = if meta.disp_len > 0 {
            sanitize_filename(&meta.disp[..meta.disp_len], &mut name)
        } else {
            url_basename(url, &mut name)
        };
        // se for .gz, descompacta ao salvar
        let mut save_ptr = data.as_ptr();
        let mut save_len = data.len();
        // No heap e vivo ate o sc(31) abaixo (substitui GZTMP e o outbuf na stack).
        let mut outbuf = alloc::vec![0u8; 1024*1024];
        if nn > 3 && name[nn-3]==b'.' && (name[nn-2]==b'g'||name[nn-2]==b'G') && (name[nn-1]==b'z'||name[nn-1]==b'Z') {
            if let Some(n2) = inflate::inflate_gzip(data, &mut outbuf) {
                // save decompressed without .gz
                nn = nn-3;
                save_ptr = outbuf.as_ptr();
                save_len = n2;
            }
        }
        let pre = b"/usuario/trixie/downloads/";
        let mut n = 0usize;
        for &c in pre {
            if n < out.len() - 1 { out[n] = c; n += 1; }
        }
        for i in 0..nn {
            if n < out.len() - 1 { out[n] = name[i]; n += 1; }
        }
        out[n] = 0;
        let rc = sc(31, out.as_ptr() as i64, save_ptr as i64, save_len as i64, 0, 0, 0);
        if rc < 0 {
            return 0;
        }
        n
    }
}
fn dec_to_buf(mut v: u64, out: &mut [u8]) -> usize {
    let mut tmp = [0u8; 20];
    let mut tn = 0usize;
    if v == 0 { tmp[tn] = b'0'; tn += 1; }
    while v > 0 {
        tmp[tn] = b'0' + (v % 10) as u8;
        tn += 1;
        v /= 10;
    }
    let mut n = 0usize;
    while tn > 0 {
        tn -= 1;
        if n < out.len() { out[n] = tmp[tn]; n += 1; }
    }
    n
}


fn urlenc_push(out: &mut [u8], n: &mut usize, data: &[u8]) {
    let hex = b"0123456789ABCDEF";
    for &c in data {
        let unres = c.is_ascii_alphanumeric() || c == b'-' || c == b'.' || c == b'_' || c == b'~';
        let need = if unres || c == b' ' { 1 } else { 3 };
        if *n + need > out.len() - 1 {
            return;
        }
        if unres {
            out[*n] = c;
            *n += 1;
        } else if c == b' ' {
            out[*n] = b'+';
            *n += 1;
        } else {
            out[*n] = b'%';
            out[*n + 1] = hex[(c >> 4) as usize];
            out[*n + 2] = hex[(c & 15) as usize];
            *n += 3;
        }
    }
}
/// Submit GET do formulario do campo `fid`: monta action?nome=valor...
/// (inclui hidden do mesmo form) e navega.
unsafe fn submit_input(b: &mut Browser, desk: &mut FxSurface, fid: usize) {
    unsafe {
        if fid >= N_INPUTS {
            FOCUSED_INPUT = -1;
            return;
        }
        let f = INPUTS[fid];
        if f.name_len == 0 {
            FOCUSED_INPUT = -1;
            return;
        }
        let act: &[u8] = if f.action_len > 0 { &f.action[..f.action_len as usize] } else { b"/" };
        let mut aend = act.len();
        for i in 0..act.len() {
            if act[i] == b'?' || act[i] == b'#' {
                aend = i;
                break;
            }
        }
        let mut urlb = [0u8; 512];
        let mut un = aend.min(511);
        urlb[..un].copy_from_slice(&act[..un]);
        let mut body = [0u8; 1024];
        let mut bn = 0usize;
        let mut first = true;
        if !f.method_post {
            if un < 511 { urlb[un] = b'?'; un += 1; }
        }
        for i in 0..N_INPUTS {
            let fld = INPUTS[i];
            if fld.form_idx != f.form_idx || fld.name_len == 0 {
                continue;
            }
            if f.method_post {
                if !first && bn < 1023 { body[bn]=b'&'; bn+=1; }
                first = false;
                // urlenc into body
                let mut tmp = [0u8; 512]; let mut tn=0usize;
                urlenc_push(&mut tmp, &mut tn, &fld.name[..fld.name_len as usize]);
                for k in 0..tn { if bn < 1024 { body[bn]=tmp[k]; bn+=1; } }
                if bn < 1024 { body[bn]=b'='; bn+=1; }
                let mut tv = [0u8; 512]; let mut tvn=0usize;
                urlenc_push(&mut tv, &mut tvn, &fld.val[..fld.val_len as usize]);
                for k in 0..tvn { if bn < 1024 { body[bn]=tv[k]; bn+=1; } }
            } else {
                if !first && un < 511 { urlb[un] = b'&'; un += 1; }
                first = false;
                urlenc_push(&mut urlb, &mut un, &fld.name[..fld.name_len as usize]);
                if un < 511 { urlb[un] = b'='; un += 1; }
                urlenc_push(&mut urlb, &mut un, &fld.val[..fld.val_len as usize]);
            }
        }
        let post_ref: Option<&[u8]> = if f.method_post { Some(&body[..bn]) } else { None };
        FOCUSED_INPUT = -1;
        b.addr_focus = false;
        navigate_follow(b, desk, &urlb[..un], false, post_ref);
    }
}


unsafe fn js_storage_load(js: &mut js::Js) {
    let path = b"/usuario/trixie/web/js_storage.txt\0";
    let mut buf = [0u8; 4096];
    let rc = sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0);
    if rc <= 0 { return; }
    let n = rc as usize;
    let mut i = 0usize;
    let mut slot = 0usize;
    while i < n && slot < 32 {
        let mut j=i; while j<n && buf[j]!=b'\n' { j+=1; }
        let line=&buf[i..j];
        if let Some(eq)=line.iter().position(|&c| c==b'=') {
            let k=&line[..eq]; let v=&line[eq+1..];
            let kn=k.len().min(32); let vn=v.len().min(128);
            js.storage[slot].used=true;
            js.storage[slot].k[..kn].copy_from_slice(&k[..kn]); js.storage[slot].kl=kn as u8;
            js.storage[slot].v[..vn].copy_from_slice(&v[..vn]); js.storage[slot].vl=vn as u8;
            slot+=1;
        }
        i=j+1;
    }
}
unsafe fn js_storage_save(js: &js::Js) {
    let dir = b"/usuario/trixie/web\0";
    sc(34, dir.as_ptr() as i64, 0, 0, 0, 0, 0);
    let mut buf=[0u8;4096]; let mut n=0usize;
    for i in 0..32 {
        let kv=&js.storage[i]; if !kv.used { continue; }
        for &c in &kv.k[..kv.kl as usize] { if n<buf.len(){buf[n]=c;n+=1;} }
        if n<buf.len(){buf[n]=b'=';n+=1;}
        for &c in &kv.v[..kv.vl as usize] { if n<buf.len(){buf[n]=c;n+=1;} }
        if n<buf.len(){buf[n]=b'\n';n+=1;}
    }
    let path = b"/usuario/trixie/web/js_storage.txt\0";
    let _ = sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, n as i64, 0, 0, 0);
}

static mut JS_NAV: [u8;256] = [0;256];
static mut JS_NAV_LEN: usize = 0;
// Meta refresh com delay > 0: disparado no loop de eventos quando MR_DUE_TICK chega
// (sys_ticks = 100 Hz). Cancelado ao iniciar qualquer navegacao ou ir p/ Inicio.
static mut MR_PENDING: bool = false;
static mut MR_DUE_TICK: i64 = 0;
static mut MR_URL: [u8; 256] = [0; 256];
static mut MR_URL_LEN: usize = 0;

fn js_session_box() -> Box<js::Js> {
    // Arena de ~431 KiB direto no heap do processo (GLOBAL_ALLOC/SbrkAlloc):
    // nao infla BSS e nao fica presa num frame da app_main. O Box guarda o
    // tempo de vida da sessao (drop libera na troca de pagina).
    Box::new(js::Js::new())
}

fn js_now_ms() -> u64 {
    // sys_ticks() do web e' 100 Hz (10 ms por tick), monotonico desde o boot.
    let t = unsafe { sys_ticks() };
    if t > 0 { (t as u64).saturating_mul(10) } else { 0 }
}

unsafe fn js_flush_out(js: &mut js::Js) {
    // No engine out_len e' acumulativo: zera apos enviar ao serial para nao
    // reenviar logs antigos nem saturar o buffer fixo de 2048 B.
    if js.out_len > 0 {
        sc(1, js.out.as_ptr() as i64, js.out_len.min(js.out.len()) as i64, 0, 0, 0, 0);
        js.out_len = 0;
    }
}

unsafe fn js_seed_cookies(js: &mut js::Js, host: &[u8]) {
    // Semente somente com cookies do host exato da pagina (mesmo filtro do
    // header HTTP). Cada pagina tem um Js/jar novo: document.cookie nao cruza
    // origens pela sessao. Limitacao herdada: store do host e' por host (sem
    // domain/path/secure) e o engine ignora atributos do Set-Cookie.
    let mut cbuf = [0u8; 256];
    let n = cookie_header_for(host, &mut cbuf);
    let s = alloc::string::String::from_utf8_lossy(&cbuf[..n]);
    js.set_cookie_jar(&s);
}

fn js_jar_snapshot(js: &js::Js, out: &mut [u8; 256]) -> usize {
    let b = js.cookie_jar_bytes();
    let n = b.len().min(out.len());
    out[..n].copy_from_slice(&b[..n]);
    n
}

unsafe fn js_sync_cookies(js: &js::Js, host: &[u8], before: &[u8]) {
    // Devolve ao store do host SOMENTE pares que o JS criou ou mudou desde
    // `before` (snapshot do jar antes dos scripts/callbacks), via
    // cookie_store() + cookies_save() existentes (1 gravacao por lote).
    // Comparar com `before` (e nao com o store) evita sobrescrever Set-Cookie
    // recebido por HTTP durante scripts externos. Respeita limites do store
    // (host<=63, nome<=31, valor<=95) e rejeita controles que quebrem cookies.txt.
    if host.is_empty() || host.len() > 63 { return; }
    let mut changed = false;
    for raw in js.cookie_jar_bytes().split(|&c| c == b';') {
        let pair = trim_b(raw);
        let eq = match pair.iter().position(|&c| c == b'=') { Some(i) => i, None => continue };
        let name = trim_b(&pair[..eq]);
        let value = trim_b(&pair[eq + 1..]);
        if name.is_empty() || name.len() > 31 || value.len() > 95 { continue; }
        if name.iter().chain(value.iter()).any(|&c| c < 0x20 || c == 0x7f) { continue; }
        let mut unchanged = false;
        for old in before.split(|&c| c == b';') {
            if trim_b(old) == pair { unchanged = true; break; }
        }
        if !unchanged {
            cookie_store(host, pair);
            changed = true;
        }
    }
    if changed { cookies_save(); }
}

unsafe fn input_dom_id(fid: usize) -> ([u8; 32], usize) {
    let mut out = [0u8; 32];
    if fid >= N_INPUTS || fid >= MAX_INPUTS { return (out, 0); }
    let n = (INPUTS[fid].dom_id_len as usize).min(32);
    out[..n].copy_from_slice(&INPUTS[fid].dom_id[..n]);
    (out, n)
}

// ---------- registro DOM (T2) ----------

/// Primeira classe do atributo class (por tokens; sem classe -> 0).
fn dom_first_class(attrs: &[u8], out: &mut [u8; 48]) -> u8 {
    let c = match attr_val(attrs, b"class") { Some(c) => c, None => return 0 };
    let mut n = 0usize;
    for &ch in c {
        if ch == b' ' || ch == b'\t' || ch == b'\n' || ch == b'\r' { break; }
        if n < out.len() { out[n] = ch; n += 1; }
    }
    n as u8
}

/// Registra 1 elemento no registro DOM (teto 64: estouro = no-op defensivo).
unsafe fn dom_reg(id: &[u8], tag: &[u8], attrs: &[u8], text: &[u8], input_idx: i32, link_idx: i32) {
    if N_DOM_EL >= MAX_DOM_EL { return; }
    let s = N_DOM_EL;
    N_DOM_EL += 1;
    let e = &mut DOM_EL[s];
    *e = DOMEL_ZERO;
    e.used = true;
    let il = id.len().min(32);
    e.id[..il].copy_from_slice(&id[..il]);
    e.id_len = il as u8;
    let tl = tag.len().min(12);
    e.tag[..tl].copy_from_slice(&tag[..tl]);
    e.tag_len = tl as u8;
    let mut cb = [0u8; 48];
    let cl = dom_first_class(attrs, &mut cb) as usize;
    e.cls[..cl].copy_from_slice(&cb[..cl]);
    e.cls_len = cl as u8;
    let xl = text.len().min(128);
    e.text[..xl].copy_from_slice(&text[..xl]);
    e.text_len = xl as u16;
    e.input_idx = input_idx;
    e.link_idx = link_idx;
}

/// Texto visivel de <a>: capturado no 1o segmento do link (seg_end).
unsafe fn dom_link_text(link_idx: i32, text: &[u8]) {
    if link_idx < 0 { return; }
    for i in 0..N_DOM_EL {
        if DOM_EL[i].used && DOM_EL[i].link_idx == link_idx {
            if DOM_EL[i].text_len == 0 {
                let n = text.len().min(128);
                DOM_EL[i].text[..n].copy_from_slice(&text[..n]);
                DOM_EL[i].text_len = n as u16;
            }
            return;
        }
    }
}

/// Oculto por referencia de seg (input real ou link). Sem registro: visivel.
unsafe fn dom_hidden_by_ref(seg_link: i32, seg_input: i32) -> bool {
    if seg_input >= 0 {
        for i in 0..N_DOM_EL {
            if DOM_EL[i].used && DOM_EL[i].input_idx == seg_input { return DOM_EL[i].hidden; }
        }
    }
    if seg_link >= 0 {
        for i in 0..N_DOM_EL {
            if DOM_EL[i].used && DOM_EL[i].link_idx == seg_link { return DOM_EL[i].hidden; }
        }
    }
    false
}

unsafe fn dom_recompute_seg_hidden() {
    for si in 0..MAX_SEGS {
        SEG_HIDDEN[si] = if si < N_SEGS {
            dom_hidden_by_ref(SEGS[si].link, SEGS[si].input_id)
        } else { false };
    }
}

/// Preserva o valor real (val/cursor) entre re-layouts: casa pelo id do
/// input (ou pela ordem, quando o input nao tem id). Sem isso, edicao do
/// usuario e el.value escrito por script seriam perdidos a cada relayout
/// (resize/carregamento de CSS), porque o layout recria INPUTS do HTML.
unsafe fn dom_restore_input_val(fid: usize) {
    if fid >= MAX_INPUTS { return; }
    let did = (INPUTS[fid].dom_id_len as usize).min(32);
    let f = &INPUTS[fid];
    let mut found: Option<usize> = None;
    if did > 0 {
        for k in 0..DOM_PREV_N {
            let (pid, plen, _, _, _) = DOM_PREV_VALS[k];
            if plen as usize == did && f.dom_id[..did] == pid[..did] {
                found = Some(k);
                break;
            }
        }
    } else {
        // fallback por ordem: so' inputs sem id (parse da mesma pagina =>
        // mesma ordem de registro)
        let mut k_no_id = 0usize;
        for k in 0..DOM_PREV_N {
            if DOM_PREV_VALS[k].1 == 0 {
                if k_no_id == fid { found = Some(k); break; }
                k_no_id += 1;
            }
        }
    }
    if let Some(k) = found {
        let (_, _, pval, plenv, pcur) = DOM_PREV_VALS[k];
        let n = plenv.min(255) as usize;
        INPUTS[fid].val[..n].copy_from_slice(&pval[..n]);
        INPUTS[fid].val_len = plenv.min(255);
        INPUTS[fid].cursor = pcur.min(plenv.min(255));
    }
}
static mut DOM_PREV_VALS: [([u8;32], u8, [u8;256], u16, u16); MAX_INPUTS] =
    [([0;32], 0, [0;256], 0, 0); MAX_INPUTS];
static mut DOM_PREV_N: usize = 0;

/// Sincroniza o registro do host no engine (snapshot para consultas).
unsafe fn js_dom_push_registry(b: &mut Browser) {
    let js = match b.js.as_deref_mut() { Some(j) => j, None => return };
    js.dom_begin();
    for i in 0..N_DOM_EL {
        let e = DOM_EL[i];
        let val: &[u8] = if e.input_idx >= 0 && (e.input_idx as usize) < N_INPUTS {
            let f = &INPUTS[e.input_idx as usize];
            &f.val[..f.val_len as usize]
        } else { &[] };
        js.dom_push(
            &e.id[..e.id_len as usize],
            &e.tag[..e.tag_len as usize],
            &e.cls[..e.cls_len as usize],
            &e.text[..e.text_len as usize],
            val,
            e.input_idx,
            e.hidden,
        );
    }
}

/// Valor real dos inputs (INPUTS) -> snapshot do engine, ANTES de rodar
/// script/timer/evento (edicao do usuario e' visivel para o script).
unsafe fn js_dom_sync_values(b: &mut Browser) {
    let js = match b.js.as_deref_mut() { Some(j) => j, None => return };
    for i in 0..N_DOM_EL {
        let e = DOM_EL[i];
        if e.used && e.input_idx >= 0 && (e.input_idx as usize) < N_INPUTS {
            let f = &INPUTS[e.input_idx as usize];
            js.dom_set_value_by_input(e.input_idx, &f.val[..f.val_len as usize]);
        }
    }
}

/// Escritas do script (dirty do engine) -> buffers reais do host:
/// value -> InputField real; text -> registro (visual so' no re-layout);
/// display -> oculto no draw. Marca DOM_TOUCHED (redraw pelo loop).
unsafe fn js_dom_apply_writes(b: &mut Browser) {
    let js = match b.js.as_deref_mut() { Some(j) => j, None => return };
    for i in 0..js.dom_len() {
        let d = js.dom_dirty_kind(i);
        if d == 0 { continue; }
        let ii = js.dom_input_idx(i);
        if d & js::DIRTY_VALUE != 0 && ii >= 0 && (ii as usize) < N_INPUTS {
            let v = js.dom_value(i);
            let f = &mut INPUTS[ii as usize];
            let n = v.len().min(255);
            f.val[..n].copy_from_slice(&v[..n]);
            f.val_len = n as u16;
            f.cursor = n as u16;
        }
        if d & js::DIRTY_TEXT != 0 && i < N_DOM_EL {
            // registro apenas: texto de <a> esta' cozido em LINES pelo
            // layout (limitacao v1 documentada no engine)
            let t = js.dom_text(i);
            let n = t.len().min(128);
            DOM_EL[i].text[..n].copy_from_slice(&t[..n]);
            DOM_EL[i].text_len = n as u16;
        }
        if d & js::DIRTY_DISPLAY != 0 && i < N_DOM_EL {
            DOM_EL[i].hidden = js.dom_hidden(i);
        }
        js.dom_clear_dirty(i);
        DOM_TOUCHED = true;
    }
    dom_recompute_seg_hidden();
}

// Despacha para o id HTML do elemento (string exata de getElementById) ou,
// quando o alvo clicado nao tem id conhecido, para `fallback` ("document" em
// click/input/submit e caixa da home; "window" no teclado geral da pagina).
// O engine casa o alvo literalmente
// (sem bubbling generico de DOM; querySelector guarda o seletor cru, ex. "#x").
// CANCELAMENTO: inexistente nesta etapa. dispatch_event retorna "rodou >=1
// handler" (nao "cancelado"); evento nao tem preventDefault/defaultPrevented e
// retorno de handler nao cancela navegacao/edicao/submit nativos.
fn js_dispatch_page(b: &mut Browser, dom_id: &[u8], ty: &str, fallback: &str) -> bool {
    if b.js.is_none() { return false; }
    let target = if dom_id.is_empty() {
        fallback
    } else {
        core::str::from_utf8(dom_id).ok().filter(|s| !s.is_empty()).unwrap_or(fallback)
    };
    unsafe {
        // valor real dos inputs (edicao do usuario) -> snapshot do engine
        js_dom_sync_values(b);
    }
    let js = b.js.as_deref_mut().unwrap();
    let mut jar0 = [0u8; 256];
    let j0n = js_jar_snapshot(js, &mut jar0);
    js.set_now_ms(js_now_ms());
    let ran = js.dispatch_event(target, ty);
    unsafe {
        js_flush_out(js);
        if ran { js_sync_cookies(js, &b.js_host[..b.js_host_len], &jar0[..j0n]); }
        // escritas do handler (value/text/display) -> buffers reais
        js_dom_apply_writes(b);
    }
    ran
}

unsafe fn run_scripts(b: &mut Browser, html: &[u8], page_url: &[u8]) {
    // Limites prudentes (como CSS/imagens: contagem maxima e ate' 3 redirects por URL).
    // Engine (js.rs) MAX_SRC = 1 MiB; SCRIPT_MAX_BYTES = 512 KiB (nao 1 MiB) p/ limitar
    // custo de heap temporario por script (sbuf + cur + meta + redirect chain).
    // SCRIPT_FETCH_CAP = SCRIPT_MAX_BYTES + 64 KiB (folga p/ headers HTTP e framing chunked).
    const MAX_EXT_SCRIPTS: usize = 16;
    const SCRIPT_MAX_BYTES: usize = 512 * 1024;
    const SCRIPT_FETCH_CAP: usize = SCRIPT_MAX_BYTES + 64 * 1024; // 576 KiB p/ headers HTTP e chunked

    fn trim_ws(s: &[u8]) -> &[u8] {
        let mut a = 0usize;
        let mut b = s.len();
        while a < b && (s[a] == b' ' || s[a] == b'\t' || s[a] == b'\n' || s[a] == b'\r' || s[a] == 0x0c) { a += 1; }
        while b > a && (s[b - 1] == b' ' || s[b - 1] == b'\t' || s[b - 1] == b'\n' || s[b - 1] == b'\r' || s[b - 1] == 0x0c) { b -= 1; }
        &s[a..b]
    }

    // Atributo por tokens (evita casar "src" dentro de "data-src", o que attr_val faria).
    fn script_attr<'a>(attrs: &'a [u8], name: &[u8]) -> Option<&'a [u8]> {
        let is_sp = |c: u8| c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' || c == 0x0c;
        let mut p = 0usize;
        while p < attrs.len() {
            while p < attrs.len() && (is_sp(attrs[p]) || attrs[p] == b'/') { p += 1; }
            if p >= attrs.len() { break; }
            let ns = p;
            while p < attrs.len() && !is_sp(attrs[p]) && attrs[p] != b'=' && attrs[p] != b'/' && attrs[p] != b'>' { p += 1; }
            if p == ns { p += 1; continue; }
            let aname = &attrs[ns..p];
            while p < attrs.len() && is_sp(attrs[p]) { p += 1; }
            let val: &[u8] = if p < attrs.len() && attrs[p] == b'=' {
                p += 1;
                while p < attrs.len() && is_sp(attrs[p]) { p += 1; }
                if p < attrs.len() && (attrs[p] == b'"' || attrs[p] == b'\'') {
                    let q = attrs[p];
                    p += 1;
                    let vs = p;
                    while p < attrs.len() && attrs[p] != q { p += 1; }
                    let v = &attrs[vs..p];
                    if p < attrs.len() { p += 1; }
                    v
                } else {
                    let vs = p;
                    while p < attrs.len() && !is_sp(attrs[p]) && attrs[p] != b'>' { p += 1; }
                    &attrs[vs..p]
                }
            } else {
                &[]
            };
            if eq_ci(aname, name) { return Some(val); }
        }
        None
    }

    // Baixa script externo (sem tocar PAGE_BUF, que contem `html`), seguindo ate' 3 redirects como CSS/imagens.
    unsafe fn fetch_script_src(start: &Url, buf: &mut [u8]) -> Option<usize> {
        unsafe {
            let mut cur = [0u8; 256];
            let mut cur_len = url_to_string(start, &mut cur);
            for _hop in 0..3 {
                let u = match parse_url(&cur[..cur_len], None) {
                    Some(u) => u,
                    None => return None,
                };
                let mut st = [0u8; 256];
                let mut meta = FETCH_META_ZERO;
                match http_fetch_into(&u, buf.as_mut_ptr(), buf.len(), &mut st, &mut meta, None, None) {
                    Some(status) => {
                        if status == 301 || status == 302 || status == 303 || status == 307 || status == 308 {
                            let loc = &st[6..];
                            let ll = loc.iter().position(|&c| c == 0).unwrap_or(loc.len());
                            match parse_url(&loc[..ll], Some(&u)) {
                                Some(nu) => {
                                    cur_len = url_to_string(&nu, &mut cur);
                                    continue;
                                }
                                None => return None,
                            }
                        }
                        // So' executa 2xx (nao executa HTML de 404/500) com corpo <= SCRIPT_MAX_BYTES.
                        if !(200..300).contains(&status) || meta.body_len == 0 || meta.body_len > SCRIPT_MAX_BYTES {
                            return None;
                        }
                        return Some(meta.body_len);
                    }
                    None => return None,
                }
            }
            None
        }
    }

    JS_NAV_LEN = 0;
    let mut i = 0usize;
    let mut host = [0u8; 64];
    let mut host_len = 0usize;
    if let Some(u) = parse_url(page_url, None) {
        let h = u.host_str();
        let hn = h.len().min(63);
        host[..hn].copy_from_slice(&h[..hn]);
        host_len = hn;
    }
    // Uma sessao por pagina: substitui (e libera) qualquer sessao anterior.
    b.js = Some(js_session_box());
    b.js_host = host;
    b.js_host_len = host_len;
    let js = b.js.as_deref_mut().unwrap();
    let n = page_url.len().min(256);
    js.page_url[..n].copy_from_slice(&page_url[..n]);
    js.page_url_len = n;
    // Relogio coerente com o loop antes de registrar timers/ler Date.now().
    js.set_now_ms(js_now_ms());
    js_seed_cookies(js, &host[..host_len]);
    let mut jar0 = [0u8; 256];
    let j0n = js_jar_snapshot(js, &mut jar0);
    js_storage_load(js);
    let base_parsed = parse_url(page_url, None);
    let mut ext_count = 0usize;
    // Buffer no heap alocado sob demanda e reutilizado entre scripts (liberado ao sair de run_scripts).
    let mut sbuf: alloc::vec::Vec<u8> = alloc::vec::Vec::new();
    while i + 7 < html.len() {
        if html[i] == b'<' && eq_ci(&html[i+1..(i+7).min(html.len())], b"script") {
            // find end of opening tag
            let mut j = i;
            while j < html.len() && html[j] != b'>' { j += 1; }
            if j >= html.len() { break; }
            let open_end = j + 1;
            // find </script>
            let mut k = open_end;
            let mut found = None;
            while k + 9 <= html.len() {
                if html[k] == b'<' && html[k+1] == b'/' && eq_ci(&html[k+2..(k+8).min(html.len())], b"script") {
                    found = Some(k);
                    break;
                }
                k += 1;
            }
            if let Some(end) = found {
                let attrs = &html[i + 7..j];
                // So' executa JS: type ausente/vazio ou MIME JS / module simples; json/ld+json/template sao pulados.
                let js_type = match script_attr(attrs, b"type") {
                    None => true,
                    Some(t) => {
                        let t = match t.iter().position(|&c| c == b';') { Some(se) => &t[..se], None => t };
                        let t = trim_ws(t);
                        t.is_empty() || eq_ci(t, b"text/javascript") || eq_ci(t, b"application/javascript") || eq_ci(t, b"module")
                    }
                };
                // v1: async/defer ignorados — scripts externos executam sincrono na ordem do documento.
                if js_type {
                    let src: &[u8] = match script_attr(attrs, b"src") { Some(s) => trim_ws(s), None => &[] };
                    if !src.is_empty() {
                        // src nao-vazio tem precedencia sobre corpo inline; falha/estouro pula e continua.
                        if ext_count < MAX_EXT_SCRIPTS {
                            if let Some(u) = parse_url(src, base_parsed.as_ref()) {
                                ext_count += 1;
                                if sbuf.len() < SCRIPT_FETCH_CAP { sbuf.resize(SCRIPT_FETCH_CAP, 0); }
                                let got = fetch_script_src(&u, &mut sbuf[..SCRIPT_FETCH_CAP]);
                                let mut ln = Line::new();
                                ln.s(b"[KLOG] WEB script ");
                                ln.s(&src[..src.len().min(80)]);
                                match got {
                                    Some(sl) if sl > 0 => {
                                        ln.s(b" bytes=");
                                        ln.dec(sl as u64);
                                        ln.s(b" ok");
                                        ln.emit();
                                        js.set_now_ms(js_now_ms());
                                        js.run(&sbuf[..sl]);
                                        js_flush_out(js);
                                    }
                                    _ => {
                                        ln.s(b" skip/fail");
                                        ln.emit();
                                    }
                                }
                            }
                        }
                    } else {
                        let code = &html[open_end..end];
                        if !code.is_empty() {
                            js.set_now_ms(js_now_ms());
                            js.run(code);
                            // flush console output to serial (e limpa out_len)
                            js_flush_out(js);
                        }
                    }
                }
                // skip to >
                let mut p = end;
                while p < html.len() && html[p] != b'>' { p += 1; }
                i = p + 1;
                continue;
            }
        }
        i += 1;
    }
    js_flush_out(js);
    js_storage_save(js);
    js_sync_cookies(js, &host[..host_len], &jar0[..j0n]);
    // Re-alinha o jar ao store do host (fonte da verdade): inclui Set-Cookie
    // recebidos por HTTP em scripts externos junto com os cookies do JS.
    js_seed_cookies(js, &host[..host_len]);
    // document.write: anexa ao PAGE (simples)
    if js.doc_write_len > 0 && PAGE_LEN + js.doc_write_len < PAGE_CAP {
        let need = PAGE_LEN + js.doc_write_len;
        let dst = page_ensure(need).add(PAGE_LEN);
        core::ptr::copy_nonoverlapping(js.doc_write.as_ptr(), dst, js.doc_write_len);
        PAGE_LEN += js.doc_write_len;
    }
    if js.nav_len > 0 && js.nav_len < 256 {
        JS_NAV[..js.nav_len].copy_from_slice(&js.nav[..js.nav_len]);
        JS_NAV_LEN = js.nav_len;
    }
    // T2: escritas dos scripts de load (value/text/display) -> buffers reais
    // do host antes do relayout do loop (que preserva valores via carry).
    js_dom_apply_writes(b);
}
unsafe fn navigate_follow(b: &mut Browser, desk: &mut FxSurface, input: &[u8], from_hist: bool, post_body: Option<&[u8]>) {
    let mut inp_buf = [0u8; 256];
    let mut inp_len = input.len().min(256);
    inp_buf[..inp_len].copy_from_slice(&input[..inp_len]);
    let mut fh = from_hist;
    let mut pb = post_body;
    for _ in 0..4 {
        JS_NAV_LEN = 0;
        navigate(b, desk, &inp_buf[..inp_len], fh, pb);
        pb = None;
        if JS_NAV_LEN == 0 { break; }
        inp_len = JS_NAV_LEN.min(256);
        inp_buf[..inp_len].copy_from_slice(&JS_NAV[..inp_len]);
        JS_NAV_LEN = 0;
        fh = false;
    }
}

unsafe fn navigate(b: &mut Browser, desk: &mut FxSurface, input: &[u8], from_hist: bool, post_body: Option<&[u8]>) {
    unsafe {
        MR_PENDING = false;
        // Nova navegacao encerra a sessao JS anterior ja' na saida da pagina;
        // run_scripts() criara' uma sessao nova se a resposta for HTML executavel.
        b.clear_js();
        b.nav_error = false;
        // cadeado so' apos fetch bem-sucedido no esquema final (handshake concluido)
        b.secure = false;
        let base_url = parse_url(&b.cur_url[..b.cur_len], None);
        let mut url = match parse_url(input, base_url.as_ref()) {
            Some(u) => u,
            None => {
                b.set_status(b"URL invalida");
                b.nav_error = true;
                return;
            }
        };
        b.page_is_download = false;
        let mut full = [0u8; 256];
        let fl = url_to_string(&url, &mut full);
        let nav_t0 = sys_ticks();
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] WEB nav ");
            ln.s(&full[..fl]);
            ln.emit();
        }
        b.set_status(b"Carregando...");
        b.loading = true;
        b.set_addr(&full[..fl]);
        {
            let ww = desk.w as i32;
            let hh = desk.h as i32;
            if ww > 0 && hh > 0 {
                draw(b, desk, ww, hh, -100, -100);
                trixie_irongfx::fx_present(desk);
            }
        }
        // cache em disco (Firefox-like): abre instantaneo se existir
        let mut status_buf = [0u8; 256];
        let mut meta = FETCH_META_ZERO;
        let mut final_status: Option<u16> = None;
        let mut from_cache = false;
        {
            let mut key = [0u8; 256];
            let kl = url_to_string(&url, &mut key);
            let slot = cache_find_url(&key[..kl]);
            if slot >= 0 && cache_load(slot) {
                meta.body_len = PAGE_LEN;
                final_status = Some(200);
                from_cache = true;
                let m=b"200 CACHE ";
                let mut mn=0usize; for &c in m { status_buf[mn]=c; mn+=1; }
                for &c in &key[..kl.min(200)] { if mn<255 { status_buf[mn]=c; mn+=1; } }
            }
        }
        // segue redirects (ate' 5) com retry sem gzip se inflate falhar
        if !from_cache {
        let mut attempt = 0;
        while attempt < 2 {
            attempt += 1;
            final_status = None;
            let mut redir_ok = true;
            for _hop in 0..5 {
                status_buf = [0; 256];
                let pbuf = page_ensure(PAGE_CAP);
                match http_fetch_into(&url, pbuf, PAGE_CAP, &mut status_buf, &mut meta, Some((b as *mut Browser, desk as *mut FxSurface)), if _hop == 0 { post_body } else { None }) {
                    Some(st) => {
                        final_status = Some(st);
                        if st == 301 || st == 302 || st == 303 || st == 307 || st == 308 {
                            let loc = &status_buf[6..];
                            let loc_len = loc.iter().position(|&c| c == 0).unwrap_or(loc.len());
                            let loc = &loc[..loc_len];
                            let _ = Url::new();
                            match parse_url(loc, Some(&url)) {
                                Some(nu) => { url = nu; continue; }
                                None => { b.set_status(b"redirect invalido"); b.nav_error = true; b.loading = false; return; }
                            }
                        }
                        break;
                    }
                    None => { final_status = None; break; }
                }
            }
            if final_status.is_none() {
                let sl = status_buf.iter().position(|&c| c==0).unwrap_or(status_buf.len());
                let is_gzip_err = sl>0 && contains_ci(&status_buf[..sl], b"compressao");
                if is_gzip_err && !FORCE_IDENTITY {
                    FORCE_IDENTITY = true;
                    continue; // tenta de novo sem gzip (redirects completos)
                }
            }
            FORCE_IDENTITY = false;
            break;
        }
        FORCE_IDENTITY = false;
        } // !from_cache
        match final_status {
            Some(st) => {
                b.secure = url.https && !from_cache;
                PAGE_LEN = meta.body_len;
                let is_dl = is_download(&url, &meta);
                if !from_cache && !is_dl && PAGE_LEN > 0 {
                    let mut k=[0u8;256]; let kl=url_to_string(&url,&mut k);
                    cache_save(&k[..kl], page_slice());
                }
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
                // mostra status amigavel (evita "HTTP/1.1" confuso quando é HTTPS)
                let sb = &status_buf[..stlen.min(24)];
                if url.https {
                    put(&mut msg, &mut mn, b"HTTPS ");
                    // pular "HTTP/1.1 " se vier na resposta
                    let skip = if sb.len()>=9 && (sb.starts_with(b"HTTP/1.1 ") || sb.starts_with(b"HTTP/1.0 ")) { 9 } else { 0 };
                    put(&mut msg, &mut mn, &sb[skip..]);
                } else {
                    put(&mut msg, &mut mn, sb);
                }
                put(&mut msg, &mut mn, b" ");
                put(&mut msg, &mut mn, &full[..fl2.min(96)]);
                b.set_status(&msg[..mn]);
                {
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] WEB ok status=");
                    ln.dec(st as u64);
                    ln.s(b" bytes=");
                    ln.dec(PAGE_LEN as u64);
                    ln.s(b" dur=");
                    ln.dec((sys_ticks() - nav_t0) as u64);
                    ln.s(b" ticks");
                    ln.emit();
                }
                // cache ja salvo apos fetch (quando !from_cache)
                // titulo da aba a partir do <title> da pagina
                if PAGE_LEN > 0 && !is_dl {
                    let t = extract_title(page_slice());
                    if !t.is_empty() {
                        b.set_title(t);
                    }
                }
                // JS da pagina: scripts inline/externos no MESMO Js, que segue vivo em b.js
                if PAGE_LEN > 0 && !is_dl {
                    // T2: registro DOM precisa existir ANTES dos scripts da
                    // pagina (getElementById/querySelector/valores reais no
                    // load). O relayout do loop principal continua normal
                    // depois (need_layout).
                    if desk.w as i32 > 0 {
                        relayout(b, desk.w as i32);
                        // safety net: título pode vir de meta refresh ou JS futuro
                        let t = extract_title(page_slice());
                        if !t.is_empty() { b.set_title(t); }
                    }
                    run_scripts(b, page_slice(), &full[..fl2]);
                    unsafe {
                        if JS_NAV_LEN > 0 {
                            let nn = JS_NAV_LEN;
                            let same = nn == fl2 && JS_NAV[..nn] == full[..fl2];
                            if same {
                                JS_NAV_LEN = 0;
                            } else {
                                // sinaliza para navigate_follow()
                                return;
                            }
                        }
                        // meta refresh (so se JS nao navegou); honra delay em segundos
                        let mut mr = [0u8;256];
                        let mut mr_delay = 0u32;
                        let mrl = extract_meta_refresh(page_slice(), &mut mr, &mut mr_delay);
                        if mrl > 0 {
                            let same = mrl == fl2 && mr[..mrl] == full[..fl2];
                            if !same {
                                if mr_delay == 0 {
                                    JS_NAV[..mrl].copy_from_slice(&mr[..mrl]);
                                    JS_NAV_LEN = mrl;
                                    b.set_status(b"Redirecionando (meta refresh)...");
                                    return;
                                } else {
                                    // agenda sem bloquear: a pagina atual renderiza durante o delay
                                    MR_URL[..mrl].copy_from_slice(&mr[..mrl]);
                                    MR_URL_LEN = mrl;
                                    MR_DUE_TICK = sys_ticks() + (mr_delay as i64) * 100; // 100 Hz
                                    MR_PENDING = true;
                                    let pre = b"Meta refresh em ";
                                    let mut msg = [0u8; 64];
                                    msg[..pre.len()].copy_from_slice(pre);
                                    let mut mn = pre.len();
                                    mn += dec_to_buf(mr_delay as u64, &mut msg[mn..]);
                                    for &c in b"s..." { msg[mn] = c; mn += 1; }
                                    b.set_status(&msg[..mn]);
                                }
                            }
                        }
                    }
                }
                if is_dl {
                    let mut dpath = [0u8; 192];
                    let dn = save_download(page_slice(), &url, &meta, &mut dpath);
                    if dn > 0 {
                        b.page_is_download = true;
                        b.download_len = PAGE_LEN;
                        b.download_path = [0; 160];
                        let cn = dn.min(159);
                        b.download_path[..cn].copy_from_slice(&dpath[..cn]);
                        b.download_path_len = cn;
                        b.set_title(b"Download");
                        let mut msg2 = [0u8; 160];
                        let mut mn2 = 0usize;
                        for &c in b"Baixado: " {
                            if mn2 < 159 { msg2[mn2] = c; mn2 += 1; }
                        }
                        for i in 0..cn {
                            if mn2 < 159 { msg2[mn2] = b.download_path[i]; mn2 += 1; }
                        }
                        b.set_status(&msg2[..mn2]);
                        let mut ln = Line::new();
                        ln.s(b"[KLOG] WEB download ");
                        ln.s(&dpath[..dn]);
                        ln.s(b" bytes=");
                        ln.dec(PAGE_LEN as u64);
                        ln.emit();
                    } else {
                        b.set_status(b"Erro ao salvar download");
                    }
                } else if PAGE_LEN > 0 {
                    // defer CSS externo para renderizar pagina primeiro
                    let mut u=[0u8;256]; let ul=url_to_string(&url,&mut u);
                    CSS_BASE[..ul].copy_from_slice(&u[..ul]); CSS_BASE_LEN=ul; CSS_PENDING=true;
                }
            }
            None => {
                // motivo detalhado no serial (TLS ... / vazio = DNS/conn)
                let mut d = Line::new();
                d.s(b"[KLOG] WEB erro de rede na navegacao motivo=");
                let stlen = status_buf.iter().position(|&c| c == 0).unwrap_or(status_buf.len());
                d.s(&status_buf[..stlen]);
                d.emit();
                // tenta o cache de navegacao (modo offline, como o Windows).
                // cur_url so' e' gravada no sucesso: usa a URL resolvida aqui.
                let mut u = [0u8; 256];
                let ul = url_to_string(&url, &mut u);
                let slot = cache_lookup(&u[..ul]);
                if slot >= 0 && cache_load(slot) {
                    b.page_is_download = false;
                    b.nav_error = false;
                    b.secure = false;
                    if PAGE_LEN > 0 {
                        let mut u=[0u8;256]; let ul=url_to_string(&url,&mut u);
                        CSS_BASE[..ul].copy_from_slice(&u[..ul]); CSS_BASE_LEN=ul; CSS_PENDING=true;
                    }
                    b.set_status(b"Modo offline: pagina do cache");
                    {
                        let mut d = Line::new();
                        d.s(b"[KLOG] WEB cache hit slot=");
                        d.dec(slot as u64);
                        d.emit();
                    }
                    let t = extract_title(page_slice());
                    if !t.is_empty() {
                        b.set_title(t);
                    }
                } else {
                    let sl = status_buf.iter().position(|&c| c == 0).unwrap_or(0);
                    if sl > 0 { b.set_status(&status_buf[..sl]); }
                    else { b.set_status(b"Erro: DNS/conexao falhou (host fora do ar?)"); }
                    b.nav_error = true;
                    b.secure = false;
                    // Nao renderiza pagina vazia: zera PAGE_LEN e sai do
                    // navigate para evitar acesso fora dos limites no layout.
                    unsafe { PAGE_LEN = 0; N_LINES = 0; }
                }
                b.loading = false;
                return;
            }
        }
        b.loading = false;
    }
}


/// Busca e decodifica as <img> registradas no layout (PNG/GIF).
/// Falha (ex.: JPEG) mantem decoded=false e o alt visivel.
unsafe fn collect_images(b: &Browser, w: i32) {
    unsafe {
        let _ = b;
        let avail_w = ((w - 56).max(40)) as u32;
        for i in 0..N_IMGS {
            let mut img_raw = alloc::vec![0u8; IMG_BUF_CAP];
            let mut img_scratch = alloc::vec![0u8; IMG_BUF_CAP];
            let mut cur = [0u8; 256];
            let mut cur_len = IMGS[i].url_len as usize;
            cur[..cur_len].copy_from_slice(&IMGS[i].url[..cur_len]);
            let mut ok = false;
            for _hop in 0..3 {
                let u = match parse_url(&cur[..cur_len], None) {
                    Some(u) => u,
                    None => break,
                };
                let mut st = [0u8; 256];
                let mut meta = FETCH_META_ZERO;
                match http_fetch_into(&u, img_raw.as_mut_ptr(), img_raw.len(), &mut st, &mut meta, None, None) {
                    Some(status) => {
                        if status == 301 || status == 302 || status == 303 || status == 307 || status == 308 {
                            let loc = &st[6..];
                            let ll = loc.iter().position(|&c| c == 0).unwrap_or(loc.len());
                            match parse_url(&loc[..ll], Some(&u)) {
                                Some(nu) => {
                                    cur_len = url_to_string(&nu, &mut cur);
                                    continue;
                                }
                                None => break,
                            }
                        }
                        if meta.body_len == 0 {
                            break;
                        }
                        let raw = &img_raw[..meta.body_len];
                        let slot_p = img_pixels_ptr().add(i * IMG_SLOT_BYTES);
                        let info = if raw.len() >= 8 && &raw[0..8] == b"\x89PNG\r\n\x1a\n" {
                            image::decode_png(raw, core::slice::from_raw_parts_mut(slot_p, IMG_SLOT_BYTES), &mut img_scratch[..], IMG_CAP_W, IMG_CAP_H)
                        } else if raw.len() >= 6 && (&raw[0..6] == b"GIF87a" || &raw[0..6] == b"GIF89a") {
                            image::decode_gif(raw, core::slice::from_raw_parts_mut(slot_p, IMG_SLOT_BYTES), &mut img_scratch[..], IMG_CAP_W, IMG_CAP_H)
                        } else if raw.len() >= 2 && &raw[0..2] == b"BM" {
                            image::decode_bmp(raw, core::slice::from_raw_parts_mut(slot_p, IMG_SLOT_BYTES), IMG_CAP_W, IMG_CAP_H)
                        } else {
                            None
                        };
                        if let Some(inf) = info {
                            ok = true;
                            let r = &mut IMGS[i];
                            r.sw = inf.stored_w as u16;
                            r.sh = inf.stored_h as u16;
                            r.decoded = true;
                            let mut dw = if r.dw > 0 { r.dw as u32 } else { inf.stored_w };
                            if dw > avail_w { dw = avail_w; }
                            if dw == 0 { dw = 1; }
                            let mut dh = if r.dh > 0 {
                                r.dh as u32
                            } else if inf.stored_w > 0 {
                                dw * inf.stored_h / inf.stored_w
                            } else {
                                0
                            };
                            if dh == 0 { dh = 1; }
                            if dh > 64 { dh = 64; }
                            r.dw = dw as u16;
                            r.dh = dh as u16;
                        }
                        break;
                    }
                    None => break,
                }
            }
            {
                let mut ln = Line::new();
                ln.s(b"[KLOG] WEB img ");
                ln.s(&IMGS[i].url[..IMGS[i].url_len as usize]);
                ln.s(if ok { b" ok" } else { b" skip/fail" });
                ln.emit();
            }
            let _ = ok;
        }
    }
}

unsafe fn relayout(b: &mut Browser, w: i32) {
    unsafe {
        if b.page_is_download {
            N_LINES = 0;
            return;
        }
        if PAGE_LEN == 0 {
            // sem conteudo: nao chama layout (evita slice vazio e
            // possivel panic no parser de HTML)
            N_LINES = 0;
            return;
        }
        let content_w = (w - 56).max(64);
        let html = page_slice();
        layout_html(html, (content_w / 8) as usize, &b.cur_url[..b.cur_len]);
        // T2: registro DOM reconstruido -> snapshot sincronizado no engine
        // (getElementById/querySelector/valores reais sempre veem a pagina
        // atual; a sessao Js vive em b.js)
        js_dom_push_registry(b);
        // collect_images(b, w); // desativado: baixar imagens bloqueia a abertura da pagina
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
    // Hover (nao mx/my crus): mover o mouse sem trocar de
    // botao/link NAO redesenha a janela (evita piscar a cada pixel).
    let mut hov: u64 = 0;
    for ic in 0..5i32 {
        let bx = 10 + ic * 38;
        if mx >= bx && mx < bx + 30 && my >= TAB_H + 4 && my < TAB_H + 34 {
            hov = 100 + ic as u64;
        }
    }
        unsafe {
            if my >= TOP_H + 24 {
                // find line index from mouse Y using cumulative line heights
                let mut y_acc = 0i32;
                for li_idx in 0..b.scroll {
                    if (li_idx as usize) < N_LINES { y_acc += LINES[li_idx as usize].line_height as i32; }
                }
                let mut li = b.scroll.max(0) as usize;
                let mut y_pos = 0i32;
                let my_rel = my - TOP_H - 24;
                let start_idx = b.scroll.max(0) as usize;
                for li_idx in start_idx..N_LINES {
                    let lh = LINES[li_idx].line_height as i32;
                    if y_pos + lh > my_rel {
                        break;
                    }
                    y_pos += lh;
                    li = li_idx;
                }
                if li >= 0 && (li as usize) < N_LINES {
                    let line = LINES[li as usize];
                    let cw: i32 = if line.kind == 1 || line.scale == 2 { 16 } else { 8 };
                    let avail: i32 = (w - 56).max(0);
                    let ind: i32 = (line.indent as i32) * 8;
                    let tpx: i32 = (line.len as i32) * cw;
                    let mut lx: i32 = 28 + ind;
                    if line.align == 2 {
                        let d = (avail - ind - tpx) / 2;
                        if d > 0 { lx += d; }
                    } else if line.align == 3 {
                        let d = avail - ind - tpx;
                        if d > 0 { lx += d; }
                    }
                    for si in 0..N_SEGS {
                        if SEG_HIDDEN[si] { continue; } // T2: oculto sem hover
                        let seg = SEGS[si];
                        if seg.line == li as i32 && mx >= lx + (seg.x0 / 8) * cw && mx < lx + ((seg.x1 + 7) / 8) * cw {
                            hov = 200 + si as u64;
                        }
                    }
                }
            }
        }
    mix(hov);
    mix(b.scroll as u32 as u64);
    mix(if b.addr_focus { 1 } else { 0 });
    mix(if b.addr_sel { 1 } else { 0 });
    mix(b.addr_cursor as u64);
    mix(if b.secure { 1 } else { 0 });
    mix(if b.nav_error { 1 } else { 0 });
    mix(b.hist_pos as u32 as u64);
    mix(if b.loading { 1 } else { 0 });
    mix(b.loading_phase);
    mix(if b.page_is_download { 1 } else { 0 });
    mix(b.download_len as u64);
    mix(b.download_path_len as u64);
    for i in 0..b.download_path_len {
        mix(b.download_path[i] as u64 + 1);
    }
    unsafe {
        mix(PAGE_LEN as u64);
        mix(N_LINES as u64);
        mix(FOCUSED_INPUT as u32 as u64);
        if FOCUSED_INPUT >= 0 && (FOCUSED_INPUT as usize) < N_INPUTS {
            let fld = INPUTS[FOCUSED_INPUT as usize];
            mix(fld.cursor as u64);
            mix(fld.val_len as u64);
            for i in 0..fld.val_len as usize {
                mix(fld.val[i] as u64 + 1);
            }
        }
        for i in 0..b.addr_len {
            mix(b.addr[i] as u64 + 1);
        }
        mix(0xFFFF);
        for i in 0..b.status_len {
            mix(b.status[i] as u64 + 1);
        }
    }
    s
}

unsafe fn draw(b: &Browser, desk: &mut FxSurface, w: i32, h: i32, mx: i32, my: i32) {
    unsafe {
        let dark = THEME_DARK;
        let bg = th_bg();
        let chrome = th_chrome();
        let chrome2 = th_chrome2();
        let text = th_text();
        let muted = th_muted();
        let border = th_border();
        let accent = th_accent();
        let input_bg = th_input();
        let tab_active = th_tab_active();
        let tab_inactive = th_tab_inactive();
        let btn_hover = th_btn_hover();
        let compact = w < 1200;
        let narrow = w < 1100;

        // fundo geral
        trixie_irongfx::fx_fill(desk, 0, 0, w, h, bg);

        // ---- Title Bar + Tab Strip (38px) ----
        trixie_irongfx::fx_fill(desk, 0, 0, w, TAB_H, chrome);
        // emblema TX
        trixie_irongfx::fx_fill_rounded(desk, 6, 7, 28, 24, 2, accent);
        trixie_irongfx::fx_text_scaled(desk, 9, 10, b"TX\0".as_ptr(), 0xFFFFFF, accent, 1);
        // aba ativa
        let tab_x = 42;
        let tab_w = ((w - 260).min(260)).max(140);
        trixie_irongfx::fx_fill(desk, tab_x, 4, tab_w, TAB_H - 4, tab_active);
        // linha de destaque da aba ativa (flat Win10)
        trixie_irongfx::fx_fill(desk, tab_x, 4, tab_w, 2, accent);
        // favicon (globo pequeno)
        trixie_irongfx::fx_disc(desk, tab_x + 14, TAB_H / 2 + 1, 6, accent);
        trixie_irongfx::fx_disc(desk, tab_x + 12, TAB_H / 2 - 1, 2, 0xFFFFFF);
        // titulo da aba
        {
            let src: &[u8] = if b.title_len > 0 { &b.title[..b.title_len] } else { b"Nova aba" };
            let mut t = [0u8; 64];
            let maxc = ((tab_w - 56) / 8).max(4) as usize;
            let tn = src.len().min(maxc).min(63);
            t[..tn].copy_from_slice(&src[..tn]);
            t[tn] = 0;
            trixie_irongfx::fx_text_scaled(desk, tab_x + 26, 13, t.as_ptr(), text, tab_active, 1);
        }
        // fechar aba (x)
        trixie_irongfx::fx_text_scaled(desk, tab_x + tab_w - 18, 13, b"x\0".as_ptr(), muted, tab_active, 1);
        // botao + nova aba
        let plus_x = tab_x + tab_w + 8;
        let plus_hov = mx >= plus_x && mx < plus_x + 24 && my >= 8 && my < 32;
        if plus_hov { trixie_irongfx::fx_fill_rounded(desk, plus_x, 8, 24, 22, 2, btn_hover); }
        trixie_irongfx::fx_text_scaled(desk, plus_x + 7, 12, b"+\0".as_ptr(), text, if plus_hov { btn_hover } else { chrome }, 1);
        // controles de janela decorativos
        let wc_x = w - 46 * 3;
        for i in 0..3 {
            let bx = wc_x + i * 46;
            let label: &[u8] = match i { 0 => b"-\0", 1 => b"[]\0", _ => b"X\0" };
            let bgc = if i == 2 && mx >= bx && mx < bx + 46 && my >= 0 && my < TAB_H { 0xC42B1C } else { chrome };
            if i == 2 && mx >= bx && mx < bx + 46 && my >= 0 && my < TAB_H { trixie_irongfx::fx_fill(desk, bx, 0, 46, TAB_H, bgc); }
            let fg = if i == 2 && mx >= bx && mx < bx + 46 && my >= 0 && my < TAB_H { 0xFFFFFF } else { text };
            trixie_irongfx::fx_text_scaled(desk, bx + 16, 12, label.as_ptr(), fg, bgc, 1);
        }
        // separador inferior da tab strip
        trixie_irongfx::fx_fill(desk, 0, TAB_H - 1, w, 1, border);

        // ---- Navigation & Address Toolbar (44px) ----
        let ty0 = TAB_H;
        trixie_irongfx::fx_fill(desk, 0, ty0, w, TOOLBAR_H, chrome2);
        // botoes de navegacao (planos, 32x32)
        let mut bx = 8;
        let by = ty0 + 6;
        for ic in 0..4 {
            let hov = mx >= bx && mx < bx + 32 && my >= by && my < by + 32;
            if hov { trixie_irongfx::fx_fill_rounded(desk, bx, by, 32, 32, 2, btn_hover); }
            let fg = if ic == 1 && b.hist_pos + 1 >= b.hist_n as i32 { muted } else { text };
            let icon_path: &[u8] = match ic {
                0 => b"/aplicativos/Web/resources/icons/back.bmp\0",
                1 => b"/aplicativos/Web/resources/icons/forward.bmp\0",
                2 => b"/aplicativos/Web/resources/icons/reload.bmp\0",
                _ => b"/aplicativos/Web/resources/icons/home.bmp\0",
            };
            let drew = trixie_irongfx::fx_draw_bmp_scaled(desk, icon_path.as_ptr(), bx + 8, by + 8, 16, 16, 4) == 0;
            if !drew {
                let (cx, cy) = (bx + 16, by + 16);
                match ic {
                    0 => { trixie_irongfx::fx_line(desk, cx+4, cy-6, cx-4, cy, 2, fg); trixie_irongfx::fx_line(desk, cx-4, cy, cx+4, cy+6, 2, fg); }
                    1 => { trixie_irongfx::fx_line(desk, cx-4, cy-6, cx+4, cy, 2, fg); trixie_irongfx::fx_line(desk, cx+4, cy, cx-4, cy+6, 2, fg); }
                    2 => { trixie_irongfx::fx_arc_q(desk, cx, cy, 7, 2, 0b1110, fg); }
                    _ => { trixie_irongfx::fx_line(desk, cx-7, cy, cx, cy-7, 2, fg); trixie_irongfx::fx_line(desk, cx, cy-7, cx+7, cy, 2, fg); trixie_irongfx::fx_fill(desk, cx-5, cy, 10, 7, fg); }
                }
            }
            bx += 36;
        }

        // omnibox
        let right_reserved = if narrow { 170 } else if compact { 260 } else { 360 };
        let ax = bx + 8;
        let aw = (w - ax - right_reserved).max(120);
        let ay = ty0 + 7;
        let ah = 30;
        let abord = if b.addr_focus { accent } else { border };
        trixie_irongfx::fx_fill_rounded_border(desk, ax, ay, aw, ah, 2, input_bg, abord);
        // cadeado/protocolo
        let mut tx = ax + 10;
        if b.secure {
            trixie_irongfx::fx_disc(desk, ax + 16, ay + 15, 7, if dark { 0x2E5A3A } else { 0xDFF3E3 });
            trixie_irongfx::fx_fill(desk, ax + 13, ay + 14, 6, 5, 0x4CAF50);
            trixie_irongfx::fx_fill(desk, ax + 14, ay + 11, 4, 3, 0x4CAF50);
            tx += 20;
        } else {
            // icone de pagina
            trixie_irongfx::fx_fill(desk, ax + 12, ay + 10, 8, 10, muted);
            trixie_irongfx::fx_fill(desk, ax + 13, ay + 11, 6, 8, input_bg);
            tx += 18;
        }
        // texto/url
        {
            let mut txt = [0u8; 257];
            let n = b.addr_len.min(255);
            txt[..n].copy_from_slice(&b.addr[..n]);
            txt[n] = 0;
            if b.addr_focus && b.addr_sel && n > 0 {
                trixie_irongfx::fx_fill(desk, tx, ay + 4, (n as i32) * 8, 22, 0x0078D7);
                trixie_irongfx::fx_text_scaled(desk, tx, ay + 7, txt.as_ptr(), 0xFFFFFF, 0x0078D7, 1);
            } else if n == 0 && !b.addr_focus {
                trixie_irongfx::fx_text_scaled(desk, tx, ay + 7, b"Pesquisar ou digitar URL\0".as_ptr(), muted, input_bg, 1);
            } else {
                trixie_irongfx::fx_text_scaled(desk, tx, ay + 7, txt.as_ptr(), text, input_bg, 1);
            }
            if b.addr_focus {
                let cur = b.addr_cursor.min(n) as i32;
                if tx + cur * 8 < ax + aw - 4 {
                    trixie_irongfx::fx_fill(desk, tx + cur * 8, ay + 6, 1, 18, text);
                }
            }
        }
        // estrela favorito
        {
            let sx = ax + aw - 26;
            trixie_irongfx::fx_text_scaled(desk, sx, ay + 7, b"*\0".as_ptr(), muted, input_bg, 1);
        }

        // acoes a direita
        let mut rx = w - 10;
        // menu
        rx -= 32;
        let hov = mx >= rx && mx < rx + 32 && my >= by && my < by + 32;
        if hov { trixie_irongfx::fx_fill_rounded(desk, rx, by, 32, 32, 2, btn_hover); }
        trixie_irongfx::fx_text_scaled(desk, rx + 10, by + 8, b"...\0".as_ptr(), text, if hov { btn_hover } else { chrome2 }, 1);
        // tema
        rx -= 36;
        let hov = mx >= rx && mx < rx + 32 && my >= by && my < by + 32;
        if hov { trixie_irongfx::fx_fill_rounded(desk, rx, by, 32, 32, 2, btn_hover); }
        let tlabel: &[u8] = if dark { b"Dk\0" } else { b"Lt\0" };
        trixie_irongfx::fx_text_scaled(desk, rx + 6, by + 8, tlabel.as_ptr(), text, if hov { btn_hover } else { chrome2 }, 1);
        // eco
        rx -= if narrow { 36 } else { 72 };
        let eco_w = if narrow { 32 } else { 68 };
        let hov = mx >= rx && mx < rx + eco_w && my >= by && my < by + 32;
        if hov { trixie_irongfx::fx_fill_rounded(desk, rx, by, eco_w, 32, 2, btn_hover); }
        let eco_fg = if ECO_MODE { 0x4CAF50 } else { text };
        if narrow {
            trixie_irongfx::fx_text_scaled(desk, rx + 8, by + 8, b"E\0".as_ptr(), eco_fg, if hov { btn_hover } else { chrome2 }, 1);
        } else {
            trixie_irongfx::fx_text_scaled(desk, rx + 8, by + 8, b"Eco\0".as_ptr(), eco_fg, if hov { btn_hover } else { chrome2 }, 1);
        }
        // downloads
        rx -= if narrow { 36 } else { 96 };
        let dl_w = if narrow { 32 } else { 92 };
        let hov = mx >= rx && mx < rx + dl_w && my >= by && my < by + 32;
        if hov { trixie_irongfx::fx_fill_rounded(desk, rx, by, dl_w, 32, 2, btn_hover); }
        // icone download
        trixie_irongfx::fx_fill(desk, rx + 8, by + 9, 2, 10, text);
        trixie_irongfx::fx_fill(desk, rx + 5, by + 17, 8, 2, text);
        trixie_irongfx::fx_fill(desk, rx + 6, by + 15, 2, 2, text);
        trixie_irongfx::fx_fill(desk, rx + 10, by + 15, 2, 2, text);
        if !narrow {
            trixie_irongfx::fx_text_scaled(desk, rx + 22, by + 8, b"Downloads\0".as_ptr(), text, if hov { btn_hover } else { chrome2 }, 1);
        }
        // badge de download (se houver download feito)
        if b.download_len > 0 {
            let badge_x = rx + dl_w - 18;
            trixie_irongfx::fx_fill_rounded(desk, badge_x, by + 4, 14, 14, 7, accent);
            trixie_irongfx::fx_text_scaled(desk, badge_x + 4, by + 5, b"1\0".as_ptr(), 0xFFFFFF, accent, 1);
        }

        // separador inferior toolbar
        trixie_irongfx::fx_fill(desk, 0, ty0 + TOOLBAR_H - 1, w, 1, border);

        // ---- Bookmarks Bar (28px) ----
        let by0 = TAB_H + TOOLBAR_H;
        trixie_irongfx::fx_fill(desk, 0, by0, w, BOOKMARK_H, chrome2);
        let bookmarks: [(&[u8], &[u8]); 4] = [
            (b"Inicio\0", b"tx://newtab\0"),
            (b"Google\0", b"https://www.google.com/\0"),
            (b"DuckDuckGo\0", b"https://html.duckduckgo.com/html/\0"),
            (b"Exemplo\0", b"https://example.com/\0"),
        ];
        let mut bmx = 12;
        for (label, _url) in bookmarks.iter() {
            let lw = (label.len() as i32 - 1) * 8 + 16;
            if bmx + lw > w - 20 { break; }
            let hov = mx >= bmx && mx < bmx + lw && my >= by0 + 3 && my < by0 + BOOKMARK_H - 3;
            if hov { trixie_irongfx::fx_fill_rounded(desk, bmx, by0 + 3, lw, BOOKMARK_H - 6, 2, btn_hover); }
            // favicon ponto
            trixie_irongfx::fx_fill(desk, bmx + 4, by0 + 11, 6, 6, accent);
            trixie_irongfx::fx_text_scaled(desk, bmx + 14, by0 + 7, label.as_ptr(), text, if hov { btn_hover } else { chrome2 }, 1);
            bmx += lw + 8;
        }
        trixie_irongfx::fx_fill(desk, 0, by0 + BOOKMARK_H - 1, w, 1, border);

        // ---- conteudo ----
        let card_x = 8;
        let card_y = TOP_H + 8;
        let card_w = w - 16;
        let card_h = h - card_y - STATUS_H - 8;
        let card_bg: u32 = if PAGE_BG >= 0 { PAGE_BG as u32 } else { if dark { 0x1E1E1E } else { 0xFFFFFF } };
        trixie_irongfx::fx_fill(desk, card_x, card_y, card_w, card_h, card_bg);
        trixie_irongfx::fx_rect(desk, card_x, card_y, card_w, card_h, border);
        let text_x = card_x + 16;
        let text_y0 = card_y + 14;
        // Compute view_lines dynamically: how many lines fit in card_h - 16 starting from scroll
        let scroll = (b.scroll.max(0) as usize).min(N_LINES);
        // Compute view_lines dynamically: how many lines fit in card_h - 16 starting from scroll
        let max_content_h = (card_h - 16).max(0) as i32;
        let mut view_lines = 0usize;
        let mut acc_h = 0i32;
        for li in scroll..N_LINES {
            let lh = LINES[li].line_height as i32;
            if acc_h + lh > max_content_h { break; }
            acc_h += lh;
            view_lines += 1;
        }
        let show_err = b.nav_error;
        if N_LINES == 0 {
            if b.page_is_download {
                trixie_irongfx::fx_disc(desk, text_x + 18, text_y0 + 18, 17, 0x1F9D66);
                trixie_irongfx::fx_line(desk, text_x + 10, text_y0 + 19, text_x + 16, text_y0 + 25, 3, 0xFFFFFF);
                trixie_irongfx::fx_line(desk, text_x + 16, text_y0 + 25, text_x + 27, text_y0 + 11, 3, 0xFFFFFF);
                let hdr: &[u8] = b"Download\0";
                trixie_irongfx::fx_text_scaled(desk, text_x + 46, text_y0 + 2, hdr.as_ptr(), 0x14356E, card_bg, 2);
                trixie_irongfx::fx_fill(desk, text_x + 46, text_y0 + 35, 128, 2, 0x1F9D66);
                let mut ty = text_y0 + 48;
                let m1: &[u8] = b"Arquivo salvo em:\0";
                trixie_irongfx::fx_text(desk, text_x, ty, m1.as_ptr(), 0x111111, card_bg);
                ty += 18;
                {
                    let avail_chars = (((card_w - 24).max(0)) / 8) as usize;
                    let pn = b.download_path_len.min(avail_chars).min(159);
                    let mut pb = [0u8; 161];
                    pb[..pn].copy_from_slice(&b.download_path[..pn]);
                    pb[pn] = 0;
                    trixie_irongfx::fx_text(desk, text_x, ty, pb.as_ptr(), 0x1C75FF, card_bg);
                }
                ty += 18;
                {
                    let mut lb = [0u8; 64];
                    let mut ln2 = 0usize;
                    for &c in b"Tamanho: " { lb[ln2] = c; ln2 += 1; }
                    ln2 += dec_to_buf(b.download_len as u64, &mut lb[ln2..]);
                    for &c in b" bytes" { if ln2 < 63 { lb[ln2] = c; ln2 += 1; } }
                    lb[ln2] = 0;
                    trixie_irongfx::fx_text(desk, text_x, ty, lb.as_ptr(), 0x111111, card_bg);
                }
                ty += 18;
                let m2: &[u8] = b"Voltar usa o historico. Recarregar baixa de novo.\0";
                trixie_irongfx::fx_text(desk, text_x, ty, m2.as_ptr(), 0x6B7280, card_bg);
            } else if show_err {
                // estado de erro: mensagem centrada
                let msg: &[u8] = b"Falha ao carregar a pagina.\0";
                let mw = (msg.len() - 1) as i32 * 8;
                trixie_irongfx::fx_text(desk, card_x + (card_w - mw) / 2, card_y + 40, msg.as_ptr(), 0xB42318, card_bg);
            } else {
                // nova aba: cabecalho estilo Firefox (titulo 2x +
                // sublinhado azul, como os titulos h1)
                // globo do tema (icone redondo) ou fallback vetorial
                if trixie_irongfx::fx_draw_bmp_scaled(desk, b"/aplicativos/Web/resources/icon.bmp\0".as_ptr(), text_x, text_y0, 44, 44, 22) != 0 {
                    trixie_irongfx::fx_disc(desk, text_x + 22, text_y0 + 22, 18, 0x2F7CFF);
                    trixie_irongfx::fx_line(desk, text_x + 4, text_y0 + 22, text_x + 40, text_y0 + 22, 2, 0xFFFFFF);
                    trixie_irongfx::fx_line(desk, text_x + 22, text_y0 + 5, text_x + 22, text_y0 + 39, 2, 0xFFFFFF);
                    trixie_irongfx::fx_disc(desk, text_x + 16, text_y0 + 15, 3, 0xFFFFFF);
                }
                let fox: &[u8] = b"Web\0";
                trixie_irongfx::fx_text_scaled(desk, text_x + 52, text_y0 + 2, fox.as_ptr(), 0x14356E, card_bg, 2);
                trixie_irongfx::fx_fill(desk, text_x + 52, text_y0 + 35, 56, 2, 0x1C75FF);
                // Home estilo Google (centralizado)
                let center_x = text_x + (card_w - 64) / 2;
                let mut ty2 = text_y0 + 28;
                // "Google" colorido
                let gword: &[u8] = b"Google";
                let gcolors: [u32; 6] = [0x4285F4, 0xEA4335, 0xFBBC05, 0x4285F4, 0x34A853, 0xEA4335];
                // cada letra em escala 3 (avanco real 8*3=24px)
                let gw = 6 * 24;
                let gx0 = center_x - gw / 2;
                for i in 0..6usize {
                    let mut ch = [0u8; 2];
                    ch[0] = gword[i];
                    ch[1] = 0;
                    trixie_irongfx::fx_text_scaled(desk, gx0 + (i as i32) * 24, ty2, ch.as_ptr(), gcolors[i], card_bg, 3);
                }
                ty2 += 58;
                // caixa de pesquisa central
                let sbw = ((card_w - 120).max(220)).min(560);
                let sbx = center_x - sbw / 2;
                let sby = ty2;
                let sbh = 38;
                let sbord = if HOME_Q_FOCUS { 0x4D90FE } else { 0xDFE1E5 };
                let sbg = 0xFFFFFF;
                trixie_irongfx::fx_fill_rounded_border(desk, sbx, sby, sbw, sbh, 19, sbg, sbord);
                // icone lupa
                trixie_irongfx::fx_disc(desk, sbx + 20, sby + 19, 6, 0x9AA0A6);
                trixie_irongfx::fx_disc(desk, sbx + 20, sby + 19, 4, sbg);
                trixie_irongfx::fx_line(desk, sbx + 24, sby + 23, sbx + 29, sby + 28, 2, 0x9AA0A6);
                let mut qtxt = [0u8; 257];
                let qn = HOME_Q_LEN.min(255);
                qtxt[..qn].copy_from_slice(&HOME_Q[..qn]);
                qtxt[qn] = 0;
                let qtx = sbx + 40;
                if HOME_Q_FOCUS && HOME_Q_SEL && qn > 0 {
                    trixie_irongfx::fx_fill(desk, qtx, sby + 8, (qn as i32) * 8, 22, 0x1A73E8);
                    trixie_irongfx::fx_text(desk, qtx, sby + 11, qtxt.as_ptr(), 0xFFFFFF, 0x1A73E8);
                } else if qn == 0 {
                    let ph: &[u8] = b"Pesquise no Google ou digite um URL\0";
                    trixie_irongfx::fx_text(desk, qtx, sby + 11, ph.as_ptr(), 0x9AA0A6, sbg);
                } else {
                    trixie_irongfx::fx_text(desk, qtx, sby + 11, qtxt.as_ptr(), 0x202124, sbg);
                }
                if HOME_Q_FOCUS {
                    let curq = HOME_Q_CURSOR.min(qn) as i32;
                    if qtx + curq * 8 < sbx + sbw - 14 {
                        trixie_irongfx::fx_fill(desk, qtx + curq * 8, sby + 9, 2, 20, 0x202124);
                    }
                }
                // botoes
                let by = sby + sbh + 22;
                let bw1 = 140;
                let bw2 = 150;
                let gap = 12;
                let total = bw1 + gap + bw2;
                let bx0 = center_x - total / 2;
                trixie_irongfx::fx_fill_rounded_border(desk, bx0, by, bw1, 34, 8, 0xF8F9FA, 0xDADCE0);
                let l1: &[u8] = b"Pesquisa Google\0";
                trixie_irongfx::fx_text(desk, bx0 + (bw1 - 14*8)/2, by + 9, l1.as_ptr(), 0x3C4043, 0xF8F9FA);
                trixie_irongfx::fx_fill_rounded_border(desk, bx0 + bw1 + gap, by, bw2, 34, 8, 0xF8F9FA, 0xDADCE0);
                let l2: &[u8] = b"Estou com sorte\0";
                trixie_irongfx::fx_text(desk, bx0 + bw1 + gap + (bw2 - 15*8)/2, by + 9, l2.as_ptr(), 0x3C4043, 0xF8F9FA);
                // dica pequena
                let hint: &[u8] = b"TrixieOS Web  -  digite e pressione Enter\0";
                let hl = 41i32;
                trixie_irongfx::fx_text(desk, center_x - (hl*8)/2, by + 56, hint.as_ptr(), 0x70757A, card_bg);
                // guarda bounds para click (em statics, usados no event loop)
                HOME_Q_BX = sbx; HOME_Q_BY = sby; HOME_Q_BW = sbw; HOME_Q_BH = sbh;
            }
        }
        // helper: compute Y position of line `li` relative to text_y0
        // by summing line_height of all lines from scroll to li-1
        let mut line_y = alloc::vec![0i32; 512];
        {
            let mut y = 0i32;
            let mut acc_h = 0i32;
            let max_content_h = (card_h - 16).max(0) as i32;
            for li in scroll..N_LINES {
                let lh = LINES[li].line_height as i32;
                if acc_h + lh > max_content_h { break; }
                line_y[li] = y;
                y += lh;
                acc_h += lh;
            }
        }
        // Draw lines that fit in the viewport
        let max_content_h = (card_h - 16).max(0) as i32;
        let mut acc_h = 0i32;
        for li in scroll..N_LINES {
            let lh = LINES[li].line_height as i32;
            if acc_h + lh > max_content_h { break; }
            acc_h += lh;
            let line = LINES[li];
            let y = text_y0 + line_y[li];
            if line.len == 0 {
                continue;
            }
            let line_bg: u32 = if line.has_bg { line.bg } else { card_bg };
            let scale2 = line.kind == 1 || line.scale == 2;
            let char_w: i32 = if scale2 { 16 } else { 8 };
            let text_px: i32 = (line.len as i32) * char_w;
            let avail_w: i32 = (card_w - 32).max(0);
            let ind_px: i32 = (line.indent as i32) * 8;
            let mut lx: i32 = text_x + ind_px;
            if line.align == 2 {
                let d = (avail_w - ind_px - text_px) / 2;
                if d > 0 { lx += d; }
            } else if line.align == 3 {
                let d = avail_w - ind_px - text_px;
                if d > 0 { lx += d; }
            }
            let lh = line.line_height as i32;
            let border_col = if line.border_color != 0 { line.border_color } else { line.fg };
            let content_left = text_x + ind_px;
            let content_right = content_left + avail_w;
            let line_top = y - 2;
            let line_bottom = y + lh - 2;
            if line.border_left {
                trixie_irongfx::fx_fill(desk, content_left - 1, line_top, 1, lh, border_col);
            }
            if line.border_right {
                trixie_irongfx::fx_fill(desk, content_right, line_top, 1, lh, border_col);
            }
            if line.border_top {
                trixie_irongfx::fx_fill(desk, content_left - 1, line_top - 1, avail_w + 2, 1, border_col);
            }
            if line.border_bottom {
                trixie_irongfx::fx_fill(desk, content_left - 1, line_bottom, avail_w + 2, 1, border_col);
            }
            if line.has_bg {
                trixie_irongfx::fx_fill(desk, text_x + ind_px, y - 2, (avail_w - ind_px).max(0), lh, line.bg);
            }
            // fundo de link sob o cursor
            let mut hov_link = -1i32;
            for si in 0..N_SEGS {
                if SEG_HIDDEN[si] { continue; } // T2: oculto sem hover
                let seg = SEGS[si];
                if seg.line as usize == li
                    && mx >= lx + (seg.x0 / 8) * char_w
                    && mx < lx + ((seg.x1 + 7) / 8) * char_w
                    && my >= y - 2
                    && my < y + 14
                {
                    hov_link = si as i32;
                }
            }
            if hov_link >= 0 {
                let seg = SEGS[hov_link as usize];
                trixie_irongfx::fx_fill(desk, lx + (seg.x0 / 8) * char_w, y - 2, (((seg.x1 + 7) / 8) - (seg.x0 / 8)) * char_w, 14, 0xE3EDFB);
            }
            let mut txt = [0u8; 257];
            txt[..line.len as usize].copy_from_slice(&line.text[..line.len as usize]);
            if scale2 {
                // titulo/texto grande: fonte 2x (titulo ganha sublinhado)
                let tfg: u32 = if line.kind == 1 {
                    if line.fg != 0x111111 { line.fg } else { 0x14356E }
                } else { line.fg };
                trixie_irongfx::fx_text_scaled(desk, lx, y, txt.as_ptr(), tfg, line_bg, 2);
                if line.kind == 1 {
                    trixie_irongfx::fx_fill(desk, lx, y + 33, (line.len as i32) * 16, 2, tfg);
                }
            } else {
                trixie_irongfx::fx_text(desk, lx, y, txt.as_ptr(), line.fg, line_bg);
                if line.bold {
                    trixie_irongfx::fx_text(desk, lx + 1, y, txt.as_ptr(), line.fg, line_bg);
                }
            }
            // links: azul + sublinhado
            for si in 0..N_SEGS {
                let seg = SEGS[si];
                if seg.line as usize != li || SEG_HIDDEN[si] {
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
                let blue: u32 = if seg.fg >= 0 {
                    seg.fg as u32
                } else if hov_link == si as i32 { 0x1148A8 } else { 0x2266DD };
                let sx = lx + (s0 as i32) * char_w;
                trixie_irongfx::fx_text(desk, sx, y, sub.as_ptr(), blue, line_bg);
                trixie_irongfx::fx_fill(desk, sx, y + 13, (sn as i32) * char_w, 1, blue);
            }
            // campos de formulario: caixa + valor/placeholder atuais
            for si in 0..N_SEGS {
                let seg = SEGS[si];
                if seg.line as usize != li || seg.input_id < 0 || SEG_HIDDEN[si] {
                    continue;
                }
                let fid = seg.input_id as usize;
                if fid >= N_INPUTS {
                    continue;
                }
                let fld = INPUTS[fid];
                let sx = lx + (seg.x0 / 8) * char_w;
                let sw = (((seg.x1 + 7) / 8) - (seg.x0 / 8)) * char_w;
                let focused = FOCUSED_INPUT == seg.input_id;
                let bord = if focused { 0x4DA3FF } else { 0x9AA7BD };
                trixie_irongfx::fx_fill_rounded_border(desk, sx - 3, y - 2, sw + 6, 20, 9, 0xFFFFFF, bord);
                let (src, tcol): (&[u8], u32) = if fld.val_len > 0 {
                    (&fld.val[..fld.val_len as usize], 0x111111)
                } else if fld.ph_len > 0 {
                    (&fld.ph[..fld.ph_len as usize], 0x6B7280)
                } else {
                    (&[][..], 0x6B7280)
                };
                let mut ib = [0u8; 257];
                let nn = src.len().min(255);
                ib[..nn].copy_from_slice(&src[..nn]);
                ib[nn] = 0;
                trixie_irongfx::fx_text(desk, sx, y, ib.as_ptr(), tcol, 0xFFFFFF);
                if focused {
                    let cur = (fld.cursor as i32).min(nn as i32);
                    trixie_irongfx::fx_fill(desk, sx + cur * char_w, y - 1, 2, 16, 0x111111);
                }
            }
            // T2: elementos ocultos (style.display=none) nao desenham — o
            // texto/box deles esta' cozido na linha pelo layout; apaga a faixa
            for si in 0..N_SEGS {
                if !SEG_HIDDEN[si] || SEGS[si].line as usize != li {
                    continue;
                }
                let seg = SEGS[si];
                let s0 = (seg.x0 / 8) as i32;
                let e0 = ((seg.x1 + 7) / 8) as i32;
                if e0 <= s0 {
                    continue;
                }
                let sx = lx + s0 * char_w;
                trixie_irongfx::fx_fill(desk, sx - 3, y - 2, (e0 - s0) * char_w + 6, 20, line_bg);
            }
        }
        // imagens decodificadas (por cima do texto alt) + placeholders para falhas
        for ii in 0..N_IMGS {
            let r = IMGS[ii];
            if !r.decoded || r.dw == 0 || r.dh == 0 {
                continue; // ainda nao tentou ou sem dimensao
            }
            let li = r.line;
            if li < 0 || (li as usize) < scroll { continue; }
            // Check if line is within visible viewport using accumulated heights
            let mut acc_h = 0i32;
            let max_content_h = (card_h - 16).max(0) as i32;
            let mut in_view = false;
            for li_idx in scroll..N_LINES {
                let lh = LINES[li_idx].line_height as i32;
                if (li_idx as i32) == li {
                    if acc_h <= (card_h - 16).max(0) as i32 { in_view = true; }
                    break;
                }
                acc_h += LINES[li_idx].line_height as i32;
                if acc_h > (card_h - 16).max(0) as i32 { break; }
            }
            if !in_view || (li as usize) >= N_LINES {
                continue;
            }
            let line = LINES[li as usize];
            let y = text_y0 + {
                let mut y = 0i32;
                for li_idx in scroll..(li as usize) {
                    y += LINES[li_idx].line_height as i32;
                }
                y
            };
            let cw_i: i32 = if line.kind == 1 || line.scale == 2 { 16 } else { 8 };
            let avail_i: i32 = (card_w - 32).max(0);
            let ind_i: i32 = (line.indent as i32) * 8;
            let mut lx_i: i32 = text_x + ind_i;
            if line.align == 2 {
                let d = (avail_i - ind_i - (line.len as i32) * cw_i) / 2;
                if d > 0 { lx_i += d; }
            } else if line.align == 3 {
                let d = avail_i - ind_i - (line.len as i32) * cw_i;
                if d > 0 { lx_i += d; }
            }
            let dw = r.dw as i32;
            let dh = r.dh as i32;
            // alinhamento da linha: centraliza/direita a imagem em si
            // (antes usava o comprimento do texto alt, desalinhando)
            let sx0 = if line.align == 2 {
                text_x + ((avail_i - dw) / 2).max(0)
            } else if line.align == 3 {
                text_x + (avail_i - dw).max(0)
            } else {
                lx_i + (r.x0 / 8) * cw_i
            };
            if r.sw != 0 && r.sh != 0 {
                // sucesso: desenha a imagem decodificada
                trixie_irongfx::fx_blit_rgba_scaled(
                    desk,
                    sx0,
                    y,
                    dw,
                    dh,
                    img_pixels_ptr().add(ii * IMG_SLOT_BYTES),
                    r.sw as i32,
                    r.sh as i32,
                    (r.sw as i32) * 4,
                );
            } else {
                // falha (HTTP error, decode error, formato nao suportado): placeholder
                // caixa com borda + texto alt truncado
                let border_col = if THEME_DARK { 0x888888 } else { 0xAAAAAA };
                let bg_col = if THEME_DARK { 0x1E1E1E } else { 0xF0F0F0 };
                let text_col = if THEME_DARK { 0xCCCCCC } else { 0x333333 };
                // fundo
                trixie_irongfx::fx_fill(desk, sx0, y, dw, dh, bg_col);
                // borda (1px) - usa fx_fill para retangulos finos
                trixie_irongfx::fx_fill(desk, sx0, y, dw, 1, border_col); // topo
                trixie_irongfx::fx_fill(desk, sx0, y + dh - 1, dw, 1, border_col); // base
                trixie_irongfx::fx_fill(desk, sx0, y, 1, dh, border_col); // esquerda
                trixie_irongfx::fx_fill(desk, sx0 + dw - 1, y, 1, dh, border_col); // direita
                // texto alt centralizado (se couber)
                if r.alt_len > 0 && dw > 16 && dh > 12 {
                    let mut alt_buf = [0u8; 32];
                    let alen = r.alt_len as usize;
                    alt_buf[..alen].copy_from_slice(&r.alt[..alen]);
                    alt_buf[alen] = 0;
                    // calcula posicao centralizada
                    let tw = (alen as i32) * 8;
                    let tx = sx0 + (dw - tw) / 2;
                    let ty = y + (dh - 16) / 2;
                    if tx >= sx0 && tx + tw <= sx0 + dw && ty >= y && ty + 16 <= y + dh {
                        trixie_irongfx::fx_text_scaled(desk, tx, ty, alt_buf.as_ptr(), text_col, bg_col, 1);
                    }
                }
            }
        }
        // scrollbar: usa altura total real do conteúdo
        if N_LINES > view_lines && view_lines > 0 {
            let sx = card_x + card_w - 11;
            let sy = text_y0;
            // altura total do conteúdo = soma dos line_height
            let total_h: i32 = {
                let mut h = 0i32;
                for li in 0..N_LINES {
                    h += LINES[li].line_height as i32;
                }
                h
            };
            // viewport height in pixels
            let viewport_h = {
                let mut h = 0i32;
                for li in 0..view_lines {
                    let li_idx = scroll + li;
                    if li_idx < N_LINES { h += LINES[li_idx].line_height as i32; }
                }
                h
            };
            trixie_irongfx::fx_fill_rounded(desk, sx, sy, 6, viewport_h, 3, 0xD8E1EE);
            let thumb_h = if total_h > 0 { (viewport_h * viewport_h) / total_h } else { viewport_h };
            let thumb_h = if thumb_h < 20 { 20 } else { thumb_h };
            let max_scroll = (total_h - viewport_h).max(0);
            // scroll position in pixels
            let scroll_px: i32 = {
                let mut y = 0i32;
                for li in 0..scroll {
                    if li < N_LINES { y += LINES[li].line_height as i32; }
                }
                y
            };
            let pos = if max_scroll > 0 { (scroll_px * (viewport_h - thumb_h)) / max_scroll } else { 0 };
            trixie_irongfx::fx_fill_rounded(desk, sx, sy + pos, 6, thumb_h, 3, 0x5B7DB1);
        }
        // ---- Status & Telemetry Strip (22px) ----
        let sbg = if THEME_DARK { 0x007ACC } else { 0x0078D4 };
        trixie_irongfx::fx_fill(desk, 0, h - STATUS_H, w, STATUS_H, sbg);
        {
            // esquerda: URL/status
            let mut txt = [0u8; 161];
            let mut tn = b.status_len.min(80);
            txt[..tn].copy_from_slice(&b.status[..tn]);
            txt[tn] = 0;
            let col = if show_err { 0xFFD0D0 } else { 0xFFFFFF };
            trixie_irongfx::fx_text_scaled(desk, 8, h - STATUS_H + 4, txt.as_ptr(), col, sbg, 1);
            if b.loading {
                let masks: [u32; 4] = [0b0011, 0b0110, 0b1100, 0b1001];
                let m = masks[(b.loading_phase % 4) as usize];
                trixie_irongfx::fx_arc_q(desk, 10 + (tn as i32) * 8 + 14, h - STATUS_H / 2, 5, 2, m, 0xFFFFFF);
            }
            // direita: abas / RAM estimada / resolucao
            let mut right = [0u8; 96];
            let mut rn = 0usize;
            // abas
            let tabs_s = b"Abas: 1/0  ";
            for &c in tabs_s { if rn < 90 { right[rn]=c; rn+=1; } }
            // RAM
            let ram_s = b"RAM: ~24MB  ";
            for &c in ram_s { if rn < 90 { right[rn]=c; rn+=1; } }
            // resolucao
            let mut nbuf = [0u8; 12];
            let mut nw = 0usize; let mut vw = w as u32;
            if vw == 0 { nbuf[nw]=b'0'; nw+=1; } else { let mut t=[0u8;12]; let mut ti=0; while vw>0 { t[ti]=b'0'+(vw%10) as u8; vw/=10; ti+=1; } while ti>0 { ti-=1; nbuf[nw]=t[ti]; nw+=1; } }
            for i in 0..nw { if rn < 90 { right[rn]=nbuf[i]; rn+=1; } }
            if rn < 90 { right[rn]=b'x'; rn+=1; }
            let mut nh2=0usize; let mut vh=h as u32;
            if vh==0 { nbuf[nh2]=b'0'; nh2+=1; } else { let mut t=[0u8;12]; let mut ti=0; while vh>0 { t[ti]=b'0'+(vh%10) as u8; vh/=10; ti+=1; } while ti>0 { ti-=1; nbuf[nh2]=t[ti]; nh2+=1; } }
            for i in 0..nh2 { if rn < 90 { right[rn]=nbuf[i]; rn+=1; } }
            right[rn]=0;
            let rw = (rn as i32) * 8;
            trixie_irongfx::fx_text_scaled(desk, w - rw - 10, h - STATUS_H + 4, right.as_ptr(), 0xFFFFFF, sbg, 1);
        }
    }
}

/// Corpo do app: janela IronGFX + loop de eventos/desenho.
/// Nunca retorna (sai via `ironui::sys_exit`).
fn app_main(_args: &[&str]) -> ! {
    unsafe {
        // janela propria (padrao gputest): sem janela, respawna via launch_gui
        let mut ws: FxSurface = core::mem::zeroed();
        let windowed = trixie_irongfx::fx_init(&mut ws) == 1 && ws.kind == 0;
        if !windowed {
            let path = b"/aplicativos/Web/bin/web\0";
            let title = b"Web\0";
            let rc = sc(47, path.as_ptr() as i64, title.as_ptr() as i64, 0, 0, 0, 0);
            {
                let mut d = Line::new();
                d.s(b"[KLOG] WEB sem janela: launch_gui rc=");
                d.dec(rc as u64);
                d.s(b" saindo");
                d.emit();
            }
            unsafe { ironui::sys_exit() };
        }
        let mut desk = ws;
        let mut b = Browser::new();
        b.set_status(b"Nova aba: digite um endereco ou pesquise abaixo");
        blog(b"[KLOG] WEB iniciado\n");
        cookies_load();
        // Sem navegacao automatica na abertura: comeca na nova aba
        // (caixa de busca). A pagina inicial (HOME_URL) so' abre pelo
        // botao Inicio ou por busca digitada pelo usuario.
        b.set_addr(b"");
        let mut input = InputState::default();
        let mut need_layout = false;
        let mut last_sig: u64 = 0;
        let mut have_sig = false;
        loop {
            trixie_irongfx::fx_check(&mut desk);
            let w = desk.w as i32;
            let h = desk.h as i32;
            // drena eventos (IronUI)
            input.poll();
            let (key, mx, my, mb) = (input.key, input.mx, input.my, input.mb);
            let click = input.clicked();
            input.end_frame();
            if key != 0 {
                if HOME_Q_FOCUS && !b.addr_focus {
                    let _ = js_dispatch_page(&mut b, b"", "keydown", "document");
                    let mut q_edited = false;
                    if key == 10 || key == 13 {
                        HOME_Q_FOCUS = false;
                        if HOME_Q_LEN > 0 {
                            let mut url = [0u8; 512];
                            let prefix = b"https://html.duckduckgo.com/html/?q=";
                            let mut un = 0usize;
                            for &c in prefix { if un < 500 { url[un]=c; un+=1; } }
                            for i in 0..HOME_Q_LEN {
                                let c = HOME_Q[i];
                                let safe = (c >= b'a' && c <= b'z') || (c >= b'A' && c <= b'Z') || (c >= b'0' && c <= b'9') || c == b'-' || c == b'_' || c == b'.' || c == b'~';
                                if safe { if un < 500 { url[un]=c; un+=1; } }
                                else if c == b' ' { if un < 500 { url[un]=b'+'; un+=1; } }
                                else {
                                    let hex = b"0123456789ABCDEF";
                                    if un + 3 < 500 { url[un]=b'%'; url[un+1]=hex[((c>>4)&0xF) as usize]; url[un+2]=hex[(c&0xF) as usize]; un+=3; }
                                }
                            }
                            navigate_follow(&mut b, &mut desk, &url[..un], false, None);
                            need_layout = true;
                        }
                    } else if key == 27 {
                        HOME_Q_FOCUS = false; HOME_Q_SEL = false;
                    } else if key == K_LEFT {
                        if HOME_Q_CURSOR > 0 { HOME_Q_CURSOR -= 1; }
                        HOME_Q_SEL = false;
                    } else if key == K_RIGHT {
                        if HOME_Q_CURSOR < HOME_Q_LEN { HOME_Q_CURSOR += 1; }
                        HOME_Q_SEL = false;
                    } else if key == K_HOME {
                        HOME_Q_CURSOR = 0; HOME_Q_SEL = false;
                    } else if key == K_END {
                        HOME_Q_CURSOR = HOME_Q_LEN; HOME_Q_SEL = false;
                    } else if key == 8 {
                        if HOME_Q_CURSOR > 0 { let c=HOME_Q_CURSOR; let mut k=c; while k<HOME_Q_LEN { HOME_Q[k-1]=HOME_Q[k]; k+=1; } HOME_Q_LEN-=1; HOME_Q_CURSOR-=1; HOME_Q[HOME_Q_LEN]=0; q_edited = true; }
                        HOME_Q_SEL = false;
                    } else if key == 127 {
                        let c=HOME_Q_CURSOR; if c < HOME_Q_LEN { let mut k=c+1; while k<HOME_Q_LEN { HOME_Q[k-1]=HOME_Q[k]; k+=1; } HOME_Q_LEN-=1; HOME_Q[HOME_Q_LEN]=0; q_edited = true; }
                        HOME_Q_SEL = false;
                    } else if key == 1 {
                        HOME_Q_SEL = true; HOME_Q_CURSOR = HOME_Q_LEN;
                    } else if key >= 32 && key < 127 && HOME_Q_LEN < 255 {
                        if HOME_Q_SEL { HOME_Q_LEN = 0; HOME_Q_CURSOR = 0; HOME_Q_SEL = false; }
                        let c = HOME_Q_CURSOR; let mut k = HOME_Q_LEN; while k > c { HOME_Q[k]=HOME_Q[k-1]; k-=1; }
                        HOME_Q[c] = key as u8; HOME_Q_LEN += 1; HOME_Q_CURSOR += 1;
                        q_edited = true;
                    }
                    if q_edited {
                        let _ = js_dispatch_page(&mut b, b"", "input", "document");
                    }
                } else if FOCUSED_INPUT >= 0 && !b.addr_focus {
                    let fid = FOCUSED_INPUT as usize;
                    let (idbuf, idlen) = input_dom_id(fid);
                    let _ = js_dispatch_page(&mut b, &idbuf[..idlen], "keydown", "window");
                    let mut value_edited = false;
                    if key == 10 || key == 13 {
                        // ANTES do submit nativo: submit_input navega e troca b.js.
                        let _ = js_dispatch_page(&mut b, &idbuf[..idlen], "submit", "document");
                        submit_input(&mut b, &mut desk, fid);
                        need_layout = true;
                    } else if key == 27 {
                        FOCUSED_INPUT = -1;
                    } else if key == K_LEFT {
                        let f = &mut INPUTS[fid];
                        if f.cursor > 0 { f.cursor -= 1; }
                    } else if key == K_RIGHT {
                        let f = &mut INPUTS[fid];
                        if f.cursor < f.val_len { f.cursor += 1; }
                    } else if key == K_HOME {
                        INPUTS[fid].cursor = 0;
                    } else if key == K_END {
                        INPUTS[fid].cursor = INPUTS[fid].val_len;
                    } else if key == 8 {
                        let f = &mut INPUTS[fid];
                        if f.cursor > 0 {
                            let c = f.cursor as usize;
                            let mut k = c;
                            while k < f.val_len as usize { f.val[k - 1] = f.val[k]; k += 1; }
                            f.val_len -= 1;
                            f.cursor -= 1;
                            f.val[f.val_len as usize] = 0;
                            value_edited = true;
                        }
                    } else if key == 127 {
                        let f = &mut INPUTS[fid];
                        let c = f.cursor as usize;
                        if (c as u16) < f.val_len {
                            let mut k = c + 1;
                            while k < f.val_len as usize { f.val[k - 1] = f.val[k]; k += 1; }
                            f.val_len -= 1;
                            f.val[f.val_len as usize] = 0;
                            value_edited = true;
                        }
                    } else if key >= 32 && key < 127 {
                        let f = &mut INPUTS[fid];
                        let c = f.cursor as usize;
                        if f.val_len < 255 {
                            let mut k = f.val_len as usize;
                            while k > c { f.val[k] = f.val[k - 1]; k -= 1; }
                            f.val[c] = key as u8;
                            f.val_len += 1;
                            f.cursor += 1;
                            value_edited = true;
                        }
                    }
                    if value_edited {
                        let _ = js_dispatch_page(&mut b, &idbuf[..idlen], "input", "document");
                    }
                } else if b.addr_focus {
                    if key == 10 || key == 13 {
                        b.addr_focus = false;
                        b.addr_sel = false;
                        // Completa URL: "google.com" -> "https://google.com/"
                        complete_addr(&mut b);
                        let inp: [u8; 256] = b.addr;
                        let il = b.addr_len;
                        navigate_follow(&mut b, &mut desk, &inp[..il], false, None);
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
                    // Teclas fora de campos (scroll/atalhos da pagina): sem alvo
                    // de elemento especifico, fallback global "window".
                    let _ = js_dispatch_page(&mut b, b"", "keydown", "window");
                    match key {
                        K_DOWN => b.scroll += 1,
                        K_UP => b.scroll -= 1,
                        K_PGDN => b.scroll += 24,
                        K_PGUP => b.scroll -= 24,
                        12 => { b.addr_focus = true; b.addr_sel = true; b.addr_cursor = b.addr_len; HOME_Q_FOCUS = false; HOME_Q_SEL = false; } // Ctrl+L
                        18 => { // Ctrl+R recarrega
                            if b.cur_len > 0 {
                                let u: [u8; 256] = b.cur_url;
                                let ul = b.cur_len;
                                navigate_follow(&mut b, &mut desk, &u[..ul], true, None);
                                need_layout = true;
                            }
                        }
                        0x84 => b.scroll = 0,          // Home
                        0x85 => b.scroll = 0x7FFF_FFF, // End (clampa abaixo)
                        32 => b.scroll += 24,         // Espaco = pagina
                        27 => { unsafe { ironui::sys_exit() } },
                        _ => {}
                    }
                    // clampa ao maximo visivel (antes, rolar alem do fim
                    // deixava a area em branco)
                    let vis = ((h - TOP_H - 24) / 16).max(1);
                    let maxs = (N_LINES as i32 - vis).max(0);
                    if b.scroll > maxs {
                        b.scroll = maxs;
                    }
                    if b.scroll < 0 {
                        b.scroll = 0;
                    }
                }
            }
            if click {
                let ax = 206;
                // caixa de pesquisa da Nova aba
                let on_home = N_LINES == 0 && !b.page_is_download && !b.nav_error;
                let clicked_home_q = on_home && mx >= HOME_Q_BX && mx < HOME_Q_BX + HOME_Q_BW && my >= HOME_Q_BY && my < HOME_Q_BY + HOME_Q_BH;
                let home_center_x = HOME_Q_BX + HOME_Q_BW / 2;
                let home_by = HOME_Q_BY + HOME_Q_BH + 22;
                let home_bw1 = 140i32; let home_bw2 = 150i32; let home_gap = 12i32;
                let home_bx0 = home_center_x - (home_bw1 + home_gap + home_bw2) / 2;
                let clicked_home_search = on_home && mx >= home_bx0 && mx < home_bx0 + home_bw1 && my >= home_by && my < home_by + 34;
                let clicked_home_lucky = on_home && mx >= home_bx0 + home_bw1 + home_gap && mx < home_bx0 + home_bw1 + home_gap + home_bw2 && my >= home_by && my < home_by + 34;
                if !clicked_home_q { HOME_Q_FOCUS = false; HOME_Q_SEL = false; }
                if clicked_home_search || clicked_home_lucky {
                    // Botoes nativos da home nao tem id HTML: fallback "document".
                    // Antes da navegacao porque ela descarta/substitui b.js.
                    let _ = js_dispatch_page(&mut b, b"", "click", "document");
                    if HOME_Q_LEN > 0 {
                        let mut url = [0u8; 512];
                        let prefix = b"https://html.duckduckgo.com/html/?q=";
                        let mut un = 0usize;
                        for &c in prefix { if un < 500 { url[un]=c; un+=1; } }
                        for i in 0..HOME_Q_LEN {
                            let c = HOME_Q[i];
                            let safe = (c >= b'a' && c <= b'z') || (c >= b'A' && c <= b'Z') || (c >= b'0' && c <= b'9') || c == b'-' || c == b'_' || c == b'.' || c == b'~';
                            if safe { if un < 500 { url[un]=c; un+=1; } }
                            else if c == b' ' { if un < 500 { url[un]=b'+'; un+=1; } }
                            else { let hex=b"0123456789ABCDEF"; if un+3 < 500 { url[un]=b'%'; url[un+1]=hex[((c>>4)&0xF) as usize]; url[un+2]=hex[(c&0xF) as usize]; un+=3; } }
                        }
                        navigate_follow(&mut b, &mut desk, &url[..un], false, None);
                        need_layout = true;
                    } else {
                        navigate_follow(&mut b, &mut desk, HOME_URL, false, None);
                        need_layout = true;
                    }
                } else if clicked_home_q {
                    let qtx = HOME_Q_BX + 30;
                    let col = if mx > qtx { ((mx - qtx) / 8) as usize } else { 0 };
                    HOME_Q_CURSOR = col.min(HOME_Q_LEN);
                    HOME_Q_FOCUS = true;
                    HOME_Q_SEL = false;
                    b.addr_focus = false;
                    b.addr_sel = false;
                    FOCUSED_INPUT = -1;
                    let _ = js_dispatch_page(&mut b, b"", "click", "document");
                } else {
                    // layout chrome (deve bater com draw())
                    let nav_y = TAB_H + 6;
                    let back_r  = Rect{x:8,  y:nav_y, w:32, h:32};
                    let fwd_r   = Rect{x:44, y:nav_y, w:32, h:32};
                    let rel_r   = Rect{x:80, y:nav_y, w:32, h:32};
                    let home_r  = Rect{x:116,y:nav_y, w:32, h:32};
                    let compact = w < 1200;
                    let narrow = w < 1100;
                    let right_reserved = if narrow { 170 } else if compact { 260 } else { 360 };
                    let ax2 = 116 + 36 + 8;
                    let aw2 = (w - ax2 - right_reserved).max(120);
                    let addr_r = Rect{x:ax2, y:TAB_H+7, w:aw2, h:30};
                    // acoes direita
                    let mut rx = w - 10;
                    let menu_r = { rx -= 32; Rect{x:rx,y:nav_y,w:32,h:32} };
                    let theme_r = { rx -= 36; Rect{x:rx,y:nav_y,w:32,h:32} };
                    let eco_w = if narrow { 32 } else { 68 }; rx -= eco_w; let eco_r = Rect{x:rx,y:nav_y,w:eco_w,h:32};
                    let dl_w = if narrow { 32 } else { 92 }; rx -= dl_w; let dl_r = Rect{x:rx,y:nav_y,w:dl_w,h:32};
                    // bookmarks
                    let by0 = TAB_H + TOOLBAR_H;
                    let bm_y = by0 + 3;
                    let bm_h = BOOKMARK_H - 6;
                    let bm_home = Rect{x:12, y:bm_y, w:62, h:bm_h};
                    let bm_google = Rect{x:82, y:bm_y, w:62, h:bm_h};
                    let bm_ddg = Rect{x:152, y:bm_y, w:90, h:bm_h};
                    let bm_ex = Rect{x:250, y:bm_y, w:70, h:bm_h};
                    // aba +
                    let tab_x = 42;
                    let tab_w = ((w - 260).min(260)).max(140);
                    let plus_r = Rect{x:tab_x + tab_w + 8, y:8, w:24, h:22};

                    if addr_r.contains(mx,my) {
                        let tx = ax2 + 10 + if b.secure { 20 } else { 18 };
                        let col = if mx > tx { ((mx - tx) / 8) as usize } else { 0 };
                        b.addr_cursor = col.min(b.addr_len);
                        FOCUSED_INPUT = -1;
                        b.addr_focus = true;
                        b.addr_sel = false;
                        HOME_Q_FOCUS = false;
                        HOME_Q_SEL = false;
                    } else if back_r.contains(mx,my) {
                        if b.hist_pos > 0 {
                            b.hist_pos -= 1;
                            let hp = b.hist_pos as usize;
                            let u: [u8; 256] = b.hist[hp];
                            let ul = b.hist_len[hp];
                            navigate_follow(&mut b, &mut desk, &u[..ul], true, None);
                            need_layout = true;
                        }
                    } else if fwd_r.contains(mx,my) {
                        if b.hist_pos + 1 < b.hist_n as i32 {
                            b.hist_pos += 1;
                            let hp = b.hist_pos as usize;
                            let u: [u8; 256] = b.hist[hp];
                            let ul = b.hist_len[hp];
                            navigate_follow(&mut b, &mut desk, &u[..ul], true, None);
                            need_layout = true;
                        }
                    } else if rel_r.contains(mx,my) {
                        if b.cur_len > 0 {
                            let u: [u8; 256] = b.cur_url;
                            let ul = b.cur_len;
                            navigate_follow(&mut b, &mut desk, &u[..ul], true, None);
                            need_layout = true;
                        }
                    } else if home_r.contains(mx,my) || bm_home.contains(mx,my) || plus_r.contains(mx,my) {
                        // Inicio / Nova aba: encerra timers/handlers/cookies da pagina
                        MR_PENDING = false;
                        b.clear_js();
                        b.secure = false;
                        b.nav_error = false;
                        b.set_addr(b"");
                        b.cur_url = [0;256]; b.cur_len = 0;
                        N_LINES = 0; N_SEGS = 0; N_INPUTS = 0;
                        b.page_is_download = false;
                        b.set_title(b"Nova aba");
                        b.set_status(b"Nova aba: digite um endereco ou pesquise abaixo");
                        need_layout = true;
                    } else if bm_google.contains(mx,my) {
                        navigate_follow(&mut b, &mut desk, b"https://www.google.com/", false, None);
                        need_layout = true;
                    } else if bm_ddg.contains(mx,my) {
                        navigate_follow(&mut b, &mut desk, b"https://html.duckduckgo.com/html/", false, None);
                        need_layout = true;
                    } else if bm_ex.contains(mx,my) {
                        navigate_follow(&mut b, &mut desk, b"https://example.com/", false, None);
                        need_layout = true;
                    } else if theme_r.contains(mx,my) {
                        THEME_DARK = !THEME_DARK;
                    } else if eco_r.contains(mx,my) {
                        ECO_MODE = !ECO_MODE;
                    } else if dl_r.contains(mx,my) {
                        // Download: salva o conteudo atual (ou avisa o caminho)
                        if b.page_is_download {
                            let mut msg3 = [0u8; 160];
                            let mut mn3 = 0usize;
                            for &c in b"Ja salvo: " { if mn3 < 159 { msg3[mn3] = c; mn3 += 1; } }
                            for i in 0..b.download_path_len { if mn3 < 159 { msg3[mn3] = b.download_path[i]; mn3 += 1; } }
                            b.set_status(&msg3[..mn3]);
                        } else if PAGE_LEN > 0 {
                            match parse_url(&b.cur_url[..b.cur_len], None) {
                                Some(u) => {
                                    let meta0 = FETCH_META_ZERO;
                                    let mut dpath = [0u8; 192];
                                    let dn = save_download(page_slice(), &u, &meta0, &mut dpath);
                                    if dn > 0 {
                                        let mut msg3 = [0u8; 160];
                                        let mut mn3 = 0usize;
                                        for &c in b"Salvo: " { if mn3 < 159 { msg3[mn3] = c; mn3 += 1; } }
                                        for i in 0..dn.min(150) { if mn3 < 159 { msg3[mn3] = dpath[i]; mn3 += 1; } }
                                        b.set_status(&msg3[..mn3]);
                                    } else { b.set_status(b"Erro ao salvar pagina"); }
                                }
                                None => b.set_status(b"Nada para baixar"),
                            }
                        } else { b.set_status(b"Nada para baixar"); }
                    } else if my >= TOP_H + 24 {
                    // link? find line using cumulative heights
                    let mut y_acc = 0i32;
                    for li_idx in 0..b.scroll {
                        if (li_idx as usize) < N_LINES { y_acc += LINES[li_idx as usize].line_height as i32; }
                    }
                    let start_idx = b.scroll.max(0) as usize;
                    let mut li = start_idx;
                    let mut y_pos = 0i32;
                    let my_rel = my - TOP_H - 24;
                    for li_idx in start_idx..N_LINES {
                        let lh = LINES[li_idx].line_height as i32;
                        if y_pos + lh > my_rel {
                            break;
                        }
                        y_pos += lh;
                        li = li_idx;
                    }
                    if li >= 0 && (li as usize) < N_LINES {
                        let line_o = LINES[li as usize];
                        let cw_o: i32 = if line_o.kind == 1 || line_o.scale == 2 { 16 } else { 8 };
                        let avail_o: i32 = (w - 56).max(0);
                        let ind_o: i32 = (line_o.indent as i32) * 8;
                        let tpx_o: i32 = (line_o.len as i32) * cw_o;
                        let mut lx_o: i32 = 28 + ind_o;
                        if line_o.align == 2 {
                            let d = (avail_o - ind_o - tpx_o) / 2;
                            if d > 0 { lx_o += d; }
                        } else if line_o.align == 3 {
                            let d = avail_o - ind_o - tpx_o;
                            if d > 0 { lx_o += d; }
                        }
                        for si in 0..N_SEGS {
                            if SEG_HIDDEN[si] { continue; } // T2: oculto nao recebe clique novo
                            let seg = SEGS[si];
                            if seg.input_id >= SELECT_BASE { continue; } // select: handled in dedicated loop below
                            if seg.input_id >= 0 && seg.line == li as i32 && mx >= lx_o + (seg.x0 / 8) * cw_o && mx < lx_o + ((seg.x1 + 7) / 8) * cw_o {
                                let fid = seg.input_id as usize;
                                let (idbuf, idlen) = input_dom_id(fid);
                                if fid < N_INPUTS && INPUTS[fid].is_submit {
                                    // click ANTES do submit nativo (que pode trocar b.js)
                                    let _ = js_dispatch_page(&mut b, &idbuf[..idlen], "click", "document");
                                    submit_input(&mut b, &mut desk, fid);
                                    need_layout = true;
                                    break;
                                }
                                FOCUSED_INPUT = seg.input_id;
                                b.addr_focus = false;
                                let fld = &mut INPUTS[seg.input_id as usize];
                                let base_x = lx_o + (seg.x0 / 8) * cw_o;
                                let col = if mx > base_x { ((mx - base_x) / cw_o).max(0) } else { 0 };
                                fld.cursor = (col as u16).min(fld.val_len);
                                let _ = js_dispatch_page(&mut b, &idbuf[..idlen], "click", "document");
                            }
                        }
                        // handle select click: cycle to next option
                        for si in 0..N_SEGS {
                            if SEG_HIDDEN[si] { continue; }
                            let seg = SEGS[si];
                            if seg.input_id >= SELECT_BASE && seg.line == li as i32 && mx >= lx_o + (seg.x0 / 8) * cw_o && mx < lx_o + ((seg.x1 + 7) / 8) * cw_o {
                                let sid = (seg.input_id - SELECT_BASE) as usize;
                                if sid < N_SELECTS {
                                    let (idbuf, idlen) = {
                                        let s = &SELECTS[sid];
                                        let n = (s.dom_id_len as usize).min(32);
                                        let mut buf = [0u8; 32];
                                        buf[..n].copy_from_slice(&s.dom_id[..n]);
                                        (buf, n)
                                    };
                                    let sel = &mut SELECTS[sid];
                                    if sel.opt_count > 0 {
                                        sel.selected = (sel.selected + 1) % sel.opt_count;
                                        need_layout = true;
                                        let _ = js_dispatch_page(&mut b, &idbuf[..idlen], "click", "document");
                                    }
                                }
                                break;
                            }
                        }
                        for si in 0..N_SEGS {
                            let seg = SEGS[si];
                            if seg.line == li as i32 && mx >= lx_o + (seg.x0 / 8) * cw_o && mx < lx_o + ((seg.x1 + 7) / 8) * cw_o {
                                if SEG_HIDDEN[si] { continue; } // T2: oculto nao recebe clique novo
                                let id = seg.link as usize;
                                if id < N_LINKS {
                                    let mut lid = [0u8; 32];
                                    let lln = (LINK_DOM_ID_LENS[id] as usize).min(32);
                                    lid[..lln].copy_from_slice(&LINK_DOM_IDS[id][..lln]);
                                    // click ANTES da navegacao nativa; retorno do handler
                                    // nao cancela o link (sem preventDefault no engine).
                                    let _ = js_dispatch_page(&mut b, &lid[..lln], "click", "document");
                                    let lu: [u8; 256] = LINK_URLS[id];
                                    let ll = LINK_LENS[id];
                                    b.addr_focus = false;
                                    navigate_follow(&mut b, &mut desk, &lu[..ll], false, None);
                                    need_layout = true;
                                }
                                break;
                            }
                        }
                    }
                }
                }
            }
            if need_layout && w > 0 && PAGE_LEN > 0 {
                relayout(&mut b, w);
                unsafe {
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] WEB layout lines=");
                    ln.dec(N_LINES as u64);
                    ln.s(b" inputs=");
                    ln.dec(N_INPUTS as u64);
                    ln.s(b" segs=");
                    ln.dec(N_SEGS as u64);
                    ln.s(b" imgs=");
                    ln.dec(N_IMGS as u64);
                    ln.emit();
                }
                need_layout = false;
            } else if need_layout && PAGE_LEN == 0 {
                need_layout = false;
            }
            // CSS externo deferido: renderiza primeiro, depois aplica CSS
            if w > 0 && !b.loading && !b.page_is_download && CSS_PENDING && PAGE_LEN > 0 {
                CSS_PENDING = false;
                if let Some(base) = parse_url(&CSS_BASE[..CSS_BASE_LEN], None) {
                    collect_css(page_slice(), &base);
                    need_layout = true;
                }
            }
            // carregamento progressivo de imagens (1 por ciclo), sem bloquear abertura
            if w > 0 && !b.loading && !b.page_is_download && !need_layout {
                let avail_w = ((w - 56).max(40)) as u32;
                if unsafe { load_pending_images(avail_w) } {
                    have_sig = false; // forca redraw
                }
            }
            // meta refresh com delay: dispara ao vencer (cancelado por nova navegacao)
            if MR_PENDING && sys_ticks() >= MR_DUE_TICK {
                MR_PENDING = false;
                let mrl = MR_URL_LEN.min(256);
                let mut mru = [0u8; 256];
                mru[..mrl].copy_from_slice(&MR_URL[..mrl]);
                MR_URL_LEN = 0;
                navigate_follow(&mut b, &mut desk, &mru[..mrl], false, None);
                need_layout = true;
            }
            // Sessao JS viva: avanca relogio (ticks 100 Hz -> ms) e dispara timers
            // vencidos uma vez por iteracao, ANTES do draw. Se rodou callback,
            // invalida a assinatura (have_sig=false) para o bloco abaixo desenhar
            // uma unica vez, sem segundo draw fora do mecanismo de dirty/sig.
            // T2: valor real dos inputs -> engine (script ve a edicao)
            js_dom_sync_values(&mut b);
            if let Some(js) = b.js.as_mut() {
                let mut jar0 = [0u8; 256];
                let j0n = js_jar_snapshot(js, &mut jar0);
                let now_ms = js_now_ms();
                js.set_now_ms(now_ms);
                let poll_usou = js.poll_timers(now_ms);
                js_flush_out(js);
                if poll_usou {
                    js_sync_cookies(js, &b.js_host[..b.js_host_len], &jar0[..j0n]);
                    have_sig = false;
                }
            }
            // T2: escritas dos callbacks de timer -> buffers reais do host
            js_dom_apply_writes(&mut b);
            if DOM_TOUCHED {
                have_sig = false;
                DOM_TOUCHED = false;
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
            slp(30);
        }
    }
}

ironui::entry!(app_main);
