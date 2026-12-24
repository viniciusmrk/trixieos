//! Servico TCP/IP do kernel (IPv4): ARP, ICMP echo, UDP, TCP
//! (cliente e servidor basicos, stop-and-wait com retransmissao),
//! DHCP client. Roda numa thread de servico (`net_service_start`)
//! que faz poll do miniport (.drv via net_shim) a cada ~1ms e
//! processa timers (retransmissoes TCP, DHCP, ARP).
//!
//! Modelo: stop-and-wait no TCP (uma segmento nao-ack por vez,
//! MSS fixo 1460, sem fragmentacao IP, sem out-of-order buffering
//! alem de trim de retransmissoes) — suficiente p/ LAN/QEMU slirp
//! e honesto sobre as limitacoes (docs/REDE.md).

use crate::serial;
use crate::spinlock;
use crate::timer;

fn sl(s: &[u8]) {
    serial::swrite(s.as_ptr());
}
fn sdec(v: i32) {
    let mut buf = [0u8; 16];
    let mut n = 0usize;
    let mut neg = false;
    let mut uv = v as i64;
    if uv < 0 {
        neg = true;
        uv = -uv;
    }
    let mut u = uv as u32;
    if u == 0 {
        buf[n] = b'0';
        n += 1;
    }
    while u > 0 {
        buf[n] = b'0' + (u % 10) as u8;
        n += 1;
        u /= 10;
    }
    if neg {
        serial::swrite(b"-\0".as_ptr());
    }
    let mut i = n;
    while i > 0 {
        i -= 1;
        let t = [buf[i], 0u8];
        serial::swrite(t.as_ptr());
    }
}
fn shex32(v: u32) {
    const H: &[u8; 16] = b"0123456789ABCDEF";
    let mut b = [0u8; 8];
    let mut i = 0;
    while i < 8 {
        b[i] = H[((v >> (28 - 4 * i)) & 0xF) as usize];
        i += 1;
    }
    serial::swrite(b.as_ptr());
}

fn now_tick() -> u64 {
    timer::timer_get_ticks()
}

// ---------- estado global ----------
static mut NET_LOCK: u32 = 0;
fn lock() -> u64 {
    spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(NET_LOCK))
}
fn unlock(f: u64) {
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(NET_LOCK), f);
}

pub const ETHERTYPE_IPV4: u16 = 0x0800;
pub const ETHERTYPE_ARP: u16 = 0x0806;
const IP_ICMP: u8 = 1;
const IP_UDP: u8 = 17;
const IP_TCP: u8 = 6;
const MSS: usize = 1460;

static mut NET_IP: u32 = 0;
static mut NET_MASK: u32 = 0;
static mut NET_GW: u32 = 0;
static mut NET_DNS: u32 = 0;
static mut NET_DNS2: u32 = 0;
static mut NET_MAC: [u8; 6] = [0; 6];
static mut MAC_LOADED: bool = false;
static mut RX_PKTS: u64 = 0;
static mut TX_PKTS: u64 = 0;
static mut RX_BYTES: u64 = 0;
static mut TX_BYTES: u64 = 0;

// DHCP: 0 idle, 1 discover-sent, 2 requested, 3 bound, 4 failed.
// Manual NAO e' um estado DHCP: quem manda e' DHCP_MANUAL (config do
// usuario via syscall 122). Antes o estado 4 era os dois significados
// (falha e manual), entao "DHCP sem resposta" aparecia como manual no
// painel e nunca renegociava ao plugar o cabo depois do boot.
static mut DHCP_STATE: u8 = 0;
static mut DHCP_MANUAL: bool = false;
/// Cliente DHCP em userspace (servico dhcp-client) assumiu: o DHCP
/// do kernel para de rodar e as respostas vao para o socket do app.
static mut DHCP_USER: bool = false;
static mut DHCP_XID: u32 = 0;
static mut DHCP_SERVER: u32 = 0;
static mut DHCP_YIADDR: u32 = 0;
static mut DHCP_TICK: u64 = 0;
static mut DHCP_TRIES: u32 = 0;
static mut DHCP_FAIL_TICK: u64 = 0;
/// duracao do lease (opcao 51, segundos) e tick do ultimo ACK
static mut DHCP_LEASE: u32 = 0;
static mut DHCP_BOUND_TICK: u64 = 0;
/// REQUEST de renovacao (RFC 2131 §4.4.5 RENEWING/REBINDING) em curso
static mut DHCP_RENEW: bool = false;
/// ultimo link lido FORA do lock em net_poll (link() de miniport pode
/// demorar — nao chamar com NET_LOCK pego)
static mut LAST_LINK: u8 = 0;
/// slot do NIC ativo visto na ultima rodada (-2 = nenhum ainda)
static mut ACTIVE_SEEN: i32 = -2;

#[derive(Clone, Copy)]
struct ArpEntry {
    ip: u32,
    mac: [u8; 6],
    valid: bool,
    /// tick em que a entrada foi aprendida/confirmada (RFC 1122 2.3.2.1:
    /// entradas ARP expiram e precisam ser revalidadas)
    t: u64,
}
static mut ARP_CACHE: [ArpEntry; 8] = [ArpEntry {
    ip: 0,
    mac: [0; 6],
    valid: false,
    t: 0,
}; 8];
/// validade de uma entrada ARP: 10 min (ticks de 10 ms)
const ARP_TTL_TICKS: u64 = 60_000;
static mut ARP_RR: usize = 0;

// ICMP echo (ping de saida): ultimo reply visto
static mut ECHO_SEEN_SEQ: u16 = 0;
static mut ECHO_SEEN_TICK: u64 = 0;
static mut ECHO_COUNTER: u16 = 0x100;
/// TTL do ultimo echo-reply: exposto em NetInfo.rsv (campo livre) p/
/// o `ping` do terminal montar a linha estilo Linux (ttl=N).
static mut ECHO_TTL: u8 = 0;

const TCP_CLOSED: u8 = 0;
const TCP_LISTEN: u8 = 1;
const TCP_SYN_SENT: u8 = 2;
const TCP_SYN_RECV: u8 = 3;
const TCP_ESTAB: u8 = 4;
const TCP_FIN_WAIT: u8 = 5;

const MAX_SOCK: usize = 8;
const RXBUF_SIZE: usize = 32768;

#[derive(Clone, Copy)]
struct Pcb {
    used: bool,
    kind: u8, // 1=stream 2=dgram
    state: u8,
    local_ip: u32,
    local_port: u16,
    remote_ip: u32,
    remote_port: u16,
    parent: i32, // fd pai (accept) ou -1
    snd_una: u32,
    snd_nxt: u32,
    rcv_nxt: u32,
    isn: u32,
    rtx_data: [u8; MSS],
    rtx_len: u16,
    rtx_seq: u32,
    rtx_tick: u64,
    rtx_tries: u8,
    rtx_active: bool,
    fin_sent: bool,
    fin_got: bool,
    rxbuf: [u8; RXBUF_SIZE],
    rx_len: usize,
    uq_head: usize,
    uq_count: usize,
    uq_len: [u16; 4],
    uq_from_ip: [u32; 4],
    uq_from_port: [u16; 4],
    uq_data: [[u8; 1536]; 4],
}
impl Pcb {
    const ZERO: Self = Pcb {
        used: false,
        kind: 0,
        state: 0,
        local_ip: 0,
        local_port: 0,
        remote_ip: 0,
        remote_port: 0,
        parent: -1,
        snd_una: 0,
        snd_nxt: 0,
        rcv_nxt: 0,
        isn: 0,
        rtx_data: [0; MSS],
        rtx_len: 0,
        rtx_seq: 0,
        rtx_tick: 0,
        rtx_tries: 0,
        rtx_active: false,
        fin_sent: false,
        fin_got: false,
        rxbuf: [0; RXBUF_SIZE],
        rx_len: 0,
        uq_head: 0,
        uq_count: 0,
        uq_len: [0; 4],
        uq_from_ip: [0; 4],
        uq_from_port: [0; 4],
        uq_data: [[0; 1536]; 4],
    };
}
static mut SOCKETS: [Pcb; MAX_SOCK] = [Pcb::ZERO; MAX_SOCK];
static mut NEXT_EPH: u16 = 49152;

static mut TX_FRAME: [u8; 2048] = [0; 2048];
static mut RX_FRAME: [u8; 2048] = [0; 2048];
static mut IP_ID: u16 = 1;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NetInfo {
    pub ip: u32,
    pub mask: u32,
    pub gw: u32,
    pub dns: u32,
    pub mac: [u8; 6],
    pub link: u8,
    pub drv: u8,
    pub dhcp: u8,
    pub rsv: u8,
    pub rx_pkts: u32,
    pub tx_pkts: u32,
    pub rx_bytes: u32,
    pub tx_bytes: u32,
    /// DNS secundario (append-only no layout)
    pub dns2: u32,
}

fn ip4(a: u8, b: u8, c: u8, d: u8) -> u32 {
    ((a as u32) << 24) | ((b as u32) << 16) | ((c as u32) << 8) | d as u32
}
fn ip_octet(ip: u32, i: u32) -> u8 {
    ((ip >> (24 - 8 * i)) & 0xFF) as u8
}
fn csum(data: *const u8, len: usize) -> u16 {
    unsafe {
        let mut sum: u32 = 0;
        let mut i = 0usize;
        while i + 1 < len {
            sum += (((*data.add(i) as u32) << 8) | *data.add(i + 1) as u32);
            i += 2;
        }
        if i < len {
            sum += ((*data.add(i) as u32) << 8);
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        !(sum as u16)
    }
}
fn put16(p: *mut u8, off: usize, v: u16) {
    unsafe {
        p.add(off).write((v >> 8) as u8);
        p.add(off + 1).write(v as u8);
    }
}
fn get16(p: *const u8, off: usize) -> u16 {
    unsafe { (((*p.add(off)) as u16) << 8) | (*p.add(off + 1)) as u16 }
}
fn put32(p: *mut u8, off: usize, v: u32) {
    unsafe {
        p.add(off).write((v >> 24) as u8);
        p.add(off + 1).write(((v >> 16) & 0xFF) as u8);
        p.add(off + 2).write(((v >> 8) & 0xFF) as u8);
        p.add(off + 3).write(v as u8);
    }
}
fn get32(p: *const u8, off: usize) -> u32 {
    unsafe {
        (((*p.add(off)) as u32) << 24)
            | (((*p.add(off + 1)) as u32) << 16)
            | (((*p.add(off + 2)) as u32) << 8)
            | (*p.add(off + 3)) as u32
    }
}

fn log_ip(tag: &[u8], ip: u32) {
    sl(tag);
    sdec(ip_octet(ip, 0) as i32);
    sl(b".\0");
    sdec(ip_octet(ip, 1) as i32);
    sl(b".\0");
    sdec(ip_octet(ip, 2) as i32);
    sl(b".\0");
    sdec(ip_octet(ip, 3) as i32);
}

// ---------- camada de enlace (lock held) ----------

unsafe fn eth_send_locked(dst_mac: &[u8; 6], ethertype: u16, frame_len: usize) -> i32 {
    unsafe {
        if crate::net_shim::net_drv_ready() == 0 {
            return -1;
        }
        // TX_FRAME ja' montado a partir do offset 14 pelo chamador.
        let f = &raw mut TX_FRAME as *mut u8;
        for i in 0..6 {
            f.add(i).write(dst_mac[i]);
            f.add(6 + i).write(NET_MAC[i]);
        }
        put16(f, 12, ethertype);
        let _ = frame_len;
        let total = 14 + frame_len;
        if crate::net_shim::net_drv_send(f, total as u32) != 0 {
            return -1;
        }
        TX_PKTS += 1;
        TX_BYTES += total as u64;
        0
    }
}

fn arp_cache_get_locked(ip: u32) -> Option<[u8; 6]> {
    unsafe {
        if ip == 0 || ip == 0xFFFF_FFFF {
            return None;
        }
        let nt = now_tick();
        for e in ARP_CACHE.iter() {
            if e.valid && e.ip == ip && nt.wrapping_sub(e.t) <= ARP_TTL_TICKS {
                return Some(e.mac);
            }
        }
        None
    }
}
fn arp_cache_put_locked(ip: u32, mac: [u8; 6]) {
    unsafe {
        if ip == 0 {
            return;
        }
        let nt = now_tick();
        for e in ARP_CACHE.iter_mut() {
            if e.valid && e.ip == ip {
                e.mac = mac;
                e.t = nt;
                return;
            }
        }
        let i = ARP_RR;
        ARP_CACHE[i] = ArpEntry {
            ip,
            mac,
            valid: true,
            t: nt,
        };
        ARP_RR = (ARP_RR + 1) % ARP_CACHE.len();
    }
}

fn arp_send_locked(op: u16, target_ip: u32, target_mac: [u8; 6]) {
    unsafe {
        let f = &raw mut TX_FRAME as *mut u8;
        let p = f.add(14);
        put16(p, 0, 1); // hardware type ethernet
        put16(p, 2, ETHERTYPE_IPV4);
        p.add(4).write(6);
        p.add(5).write(4);
        put16(p, 6, op);
        for i in 0..6 {
            p.add(8 + i).write(NET_MAC[i]);
            p.add(18 + i).write(target_mac[i]);
        }
        put32(p, 14, NET_IP);
        put32(p, 24, target_ip);
        let _ = eth_send_locked(&target_mac, ETHERTYPE_ARP, 28);
    }
}

fn in_subnet(ip: u32, net: u32, mask: u32) -> bool {
    (ip & mask) == (net & mask)
}

/// Resolve MAC do proximo salto (bloqueante c/ retries; a resposta e'
/// processada pela thread de servico). -1 se timeout.
fn arp_resolve(next_ip: u32) -> i32 {
    unsafe {
        if next_ip == 0 {
            return -1;
        }
        let f = lock();
        if arp_cache_get_locked(next_ip).is_some() {
            unlock(f);
            return 0;
        }
        unlock(f);
        let bcast = [0xFFu8; 6];
        let t0 = now_tick();
        let mut last_req = 0u64;
        let mut n_req = 0u32;
        loop {
            let nt = now_tick();
            // sem link, cada envio pode custar o timeout de TX: limita
            // a 5 tentativas em vez de insistir por 300 ticks.
            if n_req < 5 && nt.wrapping_sub(last_req) >= 100 {
                last_req = nt;
                n_req += 1;
                let f = lock();
                if NET_IP != 0 {
                    arp_send_locked(1, next_ip, bcast);
                }
                unlock(f);
            }
            let f = lock();
            let got = arp_cache_get_locked(next_ip).is_some();
            unlock(f);
            if got {
                return 0;
            }
            if crate::net_shim::net_drv_ready() == 0 || NET_IP == 0 {
                // sem IP ainda: espera curta e desiste se estourar
            }
            // teto so' de ENVIOS: a janela de espera da resposta
            // continua (bail imediato apos o 5o envio perdia o reply)
            if nt.wrapping_sub(t0) > 300 {
                return -1;
            }
            crate::sched::sched_sleep_ms(20);
        }
    }
}

fn next_hop(ip: u32) -> u32 {
    unsafe {
        if NET_IP == 0 {
            return 0;
        }
        if in_subnet(ip, NET_IP, NET_MASK) || NET_GW == 0 {
            return ip
        }
        NET_GW
    }
}

// ---------- IP out (lock held) ----------

unsafe fn ip_send_locked(dst_ip: u32, proto: u8, payload_len: usize) -> i32 {
    unsafe {
        // payload ja' em TX_FRAME+14+20
        let total_ip = 20 + payload_len;
        if total_ip > 1500 {
            return -1;
        }
        let f = &raw mut TX_FRAME as *mut u8;
        let ip = f.add(14);
        for i in 0..20 {
            ip.add(i).write(0);
        }
        ip.write(0x45);
        put16(ip, 2, total_ip as u16);
        IP_ID = IP_ID.wrapping_add(1);
        put16(ip, 4, IP_ID);
        put16(ip, 6, 0x4000); // DF
        ip.add(8).write(64);
        ip.add(9).write(proto);
        put32(ip, 12, NET_IP);
        put32(ip, 16, dst_ip);
        let c = csum(ip, 20);
        put16(ip, 10, c);
        // MAC do proximo salto; broadcast (DHCP sem IP) vai direto p/ ff:ff...
        let mac = if dst_ip == 0xFFFF_FFFF {
            [0xFFu8; 6]
        } else {
            let hop = next_hop(dst_ip);
            match arp_cache_get_locked(hop) {
                Some(m) => m,
                None => return -1,
            }
        };
        eth_send_locked(&mac, ETHERTYPE_IPV4, total_ip)
    }
}

unsafe fn icmp_send_echo_reply(src_ip: u32, req: *const u8, req_len: usize) {
    unsafe {
        if req_len < 4 || req_len > MSS {
            return;
        }
        let f = &raw mut TX_FRAME as *mut u8;
        let p = f.add(34);
        for i in 0..req_len {
            p.add(i).write(req.add(i).read());
        }
        p.write(0); // type echo reply
        p.add(1).write(0);
        put16(p, 2, 0);
        let c = csum(p, req_len);
        put16(p, 2, c);
        let _ = ip_send_locked(src_ip, IP_ICMP, req_len);
    }
}

// ---------- UDP ----------

unsafe fn udp_send_locked(dst_ip: u32, sport: u16, dport: u16, data: *const u8, len: usize) -> i32 {
    unsafe {
        if len > 1472 {
            return -1;
        }
        let f = &raw mut TX_FRAME as *mut u8;
        let u = f.add(34);
        put16(u, 0, sport);
        put16(u, 2, dport);
        put16(u, 4, (8 + len) as u16);
        put16(u, 6, 0); // checksum calculado abaixo
        if len > 0 {
            core::ptr::copy_nonoverlapping(data, u.add(8), len);
        }
        // Checksum UDP correto (pseudo-cabecalho + header + dados):
        // servidores reais (e o slirp) podem descartar checksum 0 com
        // origem 0.0.0.0 no DISCOVER do DHCP.
        let ulen = (8 + len) as u32;
        let mut sum: u32 = 0;
        sum += ((NET_IP >> 16) & 0xFFFF) + (NET_IP & 0xFFFF);
        sum += ((dst_ip >> 16) & 0xFFFF) + (dst_ip & 0xFFFF);
        sum += IP_UDP as u32 + ulen;
        let seg = u as *const u8;
        let total = ulen as usize;
        let mut i = 0usize;
        while i + 1 < total {
            sum += ((seg.add(i).read() as u32) << 8) | seg.add(i + 1).read() as u32;
            i += 2;
        }
        if total & 1 != 0 {
            sum += (seg.add(total - 1).read() as u32) << 8;
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        let uc = !(sum as u16);
        put16(u, 6, if uc == 0 { 0xFFFF } else { uc });
        ip_send_locked(dst_ip, IP_UDP, 8 + len)
    }
}

// ---------- TCP ----------

const TF_FIN: u8 = 0x01;
const TF_SYN: u8 = 0x02;
const TF_RST: u8 = 0x04;
const TF_PSH: u8 = 0x08;
const TF_ACK: u8 = 0x10;

unsafe fn tcp_send_seg_locked(p: &Pcb, flags: u8, seq: u32, ack: u32, data: *const u8, dlen: usize) -> i32 {
    unsafe {
        if dlen > MSS {
            return -1;
        }
        let f = &raw mut TX_FRAME as *mut u8;
        let t = f.add(34);
        for i in 0..20 {
            t.add(i).write(0);
        }
        put16(t, 0, p.local_port);
        put16(t, 2, p.remote_port);
        put32(t, 4, seq);
        put32(t, 8, ack);
        t.add(12).write(5 << 4);
        t.add(13).write(flags);
        // Janela real: espaco livre no rxbuf (fluxo TCP). Anunciar 8192
        // fixo com buffer cheio fazia o remetente continuar enviando e
        // os segmentos serem descartados (download truncado).
        let mut wnd = RXBUF_SIZE.saturating_sub(p.rx_len);
        if wnd > 0xFFFF { wnd = 0xFFFF; }
        put16(t, 14, wnd as u16);
        // checksum com pseudo-header
        if dlen > 0 {
            core::ptr::copy_nonoverlapping(data, t.add(20), dlen);
        }
        let ip = f.add(14);
        put32(ip, 12, NET_IP);
        put32(ip, 16, p.remote_ip);
        let mut sum: u32 = 0;
        sum += (((NET_IP >> 16) & 0xFFFF) + (NET_IP & 0xFFFF)) as u32;
        let rip = p.remote_ip;
        sum += (((rip >> 16) & 0xFFFF) + (rip & 0xFFFF)) as u32;
        sum += (IP_TCP as u32) + ((20 + dlen) as u32);
        // soma do segmento (checksum zerado no offset 16)
        let seglen = 20 + dlen;
        let mut i = 0usize;
        while i + 1 < seglen {
            sum += (((t.add(i).read() as u32) << 8) | t.add(i + 1).read() as u32);
            i += 2;
        }
        if i < seglen {
            sum += (t.add(i).read() as u32) << 8;
        }
        while sum >> 16 != 0 {
            sum = (sum & 0xFFFF) + (sum >> 16);
        }
        put16(t, 16, !(sum as u16));
        ip_send_locked(p.remote_ip, IP_TCP, seglen)
    }
}

unsafe fn tcp_send_ack_locked(p: &Pcb) -> i32 {
    unsafe { tcp_send_seg_locked(p, TF_ACK, p.snd_nxt, p.rcv_nxt, core::ptr::null(), 0) }
}

unsafe fn tcp_send_rst_locked(dst_ip: u32, dst_port: u16, seq: u32) {
    unsafe {
        let mut tmp = Pcb::ZERO;
        tmp.local_port = 0;
        tmp.remote_port = dst_port;
        tmp.remote_ip = dst_ip;
        let _ = tcp_send_seg_locked(&tmp, TF_RST | TF_ACK, seq, 0, core::ptr::null(), 0);
    }
}

unsafe fn tcp_on_segment(idx: usize, src_ip: u32, src_port: u16, seq: u32, ack: u32, flags: u8, payload: *const u8, plen: usize) {
    unsafe {
        let p = &mut *(&raw mut SOCKETS[idx]);
        if flags & TF_RST != 0 {
            p.state = TCP_CLOSED;
            p.rtx_active = false;
            return;
        }
        match p.state {
            TCP_LISTEN => {
                if flags & TF_SYN == 0 {
                    return;
                }
                // cria filho em SYN_RECV
                let mut child: Option<usize> = None;
                for (j, q) in SOCKETS.iter().enumerate() {
                    if !q.used {
                        child = Some(j);
                        break;
                    }
                }
                let Some(ci) = child else { return };
                let c = &mut *(&raw mut SOCKETS[ci]);
                *c = Pcb::ZERO;
                c.used = true;
                c.kind = 1;
                c.state = TCP_SYN_RECV;
                c.local_ip = NET_IP;
                c.local_port = p.local_port;
                c.remote_ip = src_ip;
                c.remote_port = src_port;
                c.parent = idx as i32;
                c.isn = (now_tick() as u32) ^ (src_port as u32) ^ 0x2545_F491;
                c.snd_una = c.isn;
                c.snd_nxt = c.isn.wrapping_add(1);
                c.rcv_nxt = seq.wrapping_add(1);
                let cp = *c;
                let _ = tcp_send_seg_locked(&cp, TF_SYN | TF_ACK, cp.snd_nxt - 1, cp.rcv_nxt, core::ptr::null(), 0);
            }
            TCP_SYN_SENT => {
                if flags & TF_SYN != 0 && flags & TF_ACK != 0 && ack == p.snd_una.wrapping_add(1) {
                    p.snd_una = ack;
                    p.rcv_nxt = seq.wrapping_add(1);
                    p.state = TCP_ESTAB;
                    p.rtx_active = false;
                    let cp = *p;
                    let _ = tcp_send_ack_locked(&cp);
                }
            }
            TCP_SYN_RECV => {
                if flags & TF_ACK != 0 && ack == p.snd_nxt {
                    p.snd_una = ack;
                    p.state = TCP_ESTAB;
                }
            }
            TCP_ESTAB | TCP_FIN_WAIT => {
                if flags & TF_ACK != 0 {
                    if ack >= p.snd_una && ack <= p.snd_nxt {
                        p.snd_una = ack;
                        if p.rtx_active && ack >= p.rtx_seq.wrapping_add(p.rtx_len as u32) {
                            p.rtx_active = false;
                        }
                        if p.state == TCP_FIN_WAIT && p.fin_sent && ack >= p.snd_nxt {
                            p.state = TCP_CLOSED;
                            p.rtx_active = false;
                            return;
                        }
                    }
                }
                if plen > 0 {
                    let mut consumed = 0usize;
                    if seq == p.rcv_nxt {
                        consumed = plen;
                    } else if seq.wrapping_add(plen as u32) > p.rcv_nxt && seq < p.rcv_nxt {
                        consumed = (seq.wrapping_add(plen as u32) - p.rcv_nxt) as usize;
                    }
                    if consumed > 0 && p.rx_len + consumed <= RXBUF_SIZE {
                        let off = if seq == p.rcv_nxt {
                            0
                        } else {
                            (p.rcv_nxt - seq) as usize
                        };
                        core::ptr::copy_nonoverlapping(
                            payload.add(off),
                            p.rxbuf.as_mut_ptr().add(p.rx_len),
                            consumed,
                        );
                        p.rx_len += consumed;
                        p.rcv_nxt = p.rcv_nxt.wrapping_add(consumed as u32);
                    }
                    if plen > 0 {
                        let cp = *p;
                        let _ = tcp_send_ack_locked(&cp);
                    }
                }
                if flags & TF_FIN != 0 {
                    // FIN ocupa um seq apos os dados
                    if seq.wrapping_add(plen as u32) == p.rcv_nxt {
                        p.rcv_nxt = p.rcv_nxt.wrapping_add(1);
                        p.fin_got = true;
                        if p.state == TCP_ESTAB {
                            // ACK + FIN proprio (close automatico simples)
                            let cp0 = *p;
                            let _ = tcp_send_ack_locked(&cp0);
                            if !p.fin_sent {
                                let s = p.snd_nxt;
                                p.fin_sent = true;
                                p.snd_nxt = p.snd_nxt.wrapping_add(1);
                                let cp = *p;
                                let _ = tcp_send_seg_locked(&cp, TF_FIN | TF_ACK, s, cp.rcv_nxt, core::ptr::null(), 0);
                                p.state = TCP_FIN_WAIT;
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }
}

// ---------- DHCP ----------

unsafe fn dhcp_send_locked(msgtype: u8, req_ip: u32) {
    unsafe {
        sl(b"[KLOG] NET: DHCP send type=\0");
        sdec(msgtype as i32);
        sl(b" xid=\0");
        shex32(DHCP_XID);
        sl(b"\n\0");
        let f = &raw mut TX_FRAME as *mut u8;
        let d = f.add(42); // eth14 + ip20 + udp8
        for i in 0..236 {
            d.add(i).write(0);
        }
        d.write(1); // BOOTREQUEST
        d.add(1).write(1); // htype ethernet
        d.add(2).write(6);
        put32(d, 4, DHCP_XID);
        put16(d, 10, 0x8000); // broadcast flag
        // chaddr em 28
        for i in 0..6 {
            d.add(28 + i).write(NET_MAC[i]);
        }
        put32(d, 236, 0x6382_5363); // magic cookie (63 82 53 63)
        // renovacao: ciaddr = nosso IP; sem opcoes 50/54 (RFC 2131 4.3.2)
        let renew_ip = if DHCP_RENEW { NET_IP } else { 0 };
        put32(d, 12, renew_ip);
        let mut o = 240usize;
        let opt = |d: *mut u8, o: &mut usize, code: u8, val: &[u8]| {
            unsafe {
                d.add(*o).write(code);
                d.add(*o + 1).write(val.len() as u8);
                for (i, b) in val.iter().enumerate() {
                    d.add(*o + 2 + i).write(*b);
                }
                *o += 2 + val.len();
            }
        };
        opt(d, &mut o, 53, &[msgtype]);
        opt(d, &mut o, 55, &[1, 3, 6, 51]);
        // Compatibilidade com servidores DHCP reais (o slirp do QEMU
        // aceita qualquer formato; roteadores podem ignorar discovers
        // sem client-id/max-size): mesmos opcionais dos clientes do
        // Linux (NM/dhcpcd) — 61 client-id, 57 max-size, 12 hostname.
        opt(d, &mut o, 57, &[0x05, 0xDC]); // 1500
        opt(d, &mut o, 61, &[1, NET_MAC[0], NET_MAC[1], NET_MAC[2], NET_MAC[3], NET_MAC[4], NET_MAC[5]]);
        opt(d, &mut o, 12, b"trixieos");
        if req_ip != 0 && !DHCP_RENEW {
            opt(d, &mut o, 50, &[
                ip_octet(req_ip, 0),
                ip_octet(req_ip, 1),
                ip_octet(req_ip, 2),
                ip_octet(req_ip, 3),
            ]);
        }
        if DHCP_SERVER != 0 && !DHCP_RENEW {
            opt(d, &mut o, 54, &[
                ip_octet(DHCP_SERVER, 0),
                ip_octet(DHCP_SERVER, 1),
                ip_octet(DHCP_SERVER, 2),
                ip_octet(DHCP_SERVER, 3),
            ]);
        }
        d.add(o).write(255);
        // BOOTP/DHCP minimo de 300 bytes (slirp descarta menor)
        let mut dlen = o + 1;
        if dlen < 300 {
            let mut k = dlen;
            while k < 300 {
                d.add(k).write(0);
                k += 1;
            }
            dlen = 300;
        }
        // UDP p/ broadcast (checksum calculado: slirp pode descartar
        // checksum 0 com src 0.0.0.0)
        let u = f.add(34);
        put16(u, 0, 68);
        put16(u, 2, 67);
        put16(u, 4, (8 + dlen) as u16);
        put16(u, 6, 0);
        {
            let src_ip_tmp = if DHCP_STATE == 2 || DHCP_RENEW { NET_IP } else { 0 };
            let ulen = (8 + dlen) as u32;
            let mut sum: u32 = (((src_ip_tmp >> 16) & 0xFFFF) + (src_ip_tmp & 0xFFFF)) as u32;
            sum += 0xFFFF + 0xFFFF; // 255.255.255.255
            sum += (IP_UDP as u32) + ulen;
            let mut i = 0usize;
            while i + 1 < ulen as usize {
                sum += (((u.add(i).read() as u32) << 8) | u.add(i + 1).read() as u32);
                i += 2;
            }
            if i < ulen as usize {
                sum += (u.add(i).read() as u32) << 8;
            }
            while sum >> 16 != 0 {
                sum = (sum & 0xFFFF) + (sum >> 16);
            }
            let uc = !(sum as u16);
            put16(u, 6, if uc == 0 { 0xFFFF } else { uc });
        }
        // IP manual (src 0 p/ discover/request)
        let ip = f.add(14);
        for i in 0..20 {
            ip.add(i).write(0);
        }
        ip.write(0x45);
        put16(ip, 2, (20 + 8 + dlen) as u16);
        IP_ID = IP_ID.wrapping_add(1);
        put16(ip, 4, IP_ID);
        put16(ip, 6, 0x4000);
        ip.add(8).write(64);
        ip.add(9).write(IP_UDP);
        put32(ip, 12, if DHCP_STATE == 2 || DHCP_RENEW { NET_IP } else { 0 });
        put32(ip, 16, 0xFFFF_FFFF);
        put16(ip, 10, csum(ip, 20));
        let bcast = [0xFFu8; 6];
        let rc = eth_send_locked(&bcast, ETHERTYPE_IPV4, 20 + 8 + dlen);
        if rc != 0 {
            // separa "roteador nao respondeu" de "TX nem saiu" no log do HW
            sl(b"[KLOG] NET: DHCP send FALHOU rc=\0");
            sdec(rc);
            sl(b" len=\0");
            sdec((14 + 20 + 8 + dlen) as i32);
            sl(b"\n\0");
        }
    }
}

unsafe fn dhcp_on_packet(pkt: *const u8, len: usize) {
    unsafe {
        if len < 240 || pkt.read() != 2 {
            return;
        }
        let xid = get32(pkt, 4);
        if xid != DHCP_XID {
            sl(b"[KLOG] NET: DHCP xid mismatch got=\0");
            shex32(xid);
            sl(b" exp=\0");
            shex32(DHCP_XID);
            sl(b" state=\0");
            sdec(DHCP_STATE as i32);
            sl(b"\n\0");
            return;
        }
        let yiaddr = get32(pkt, 16);
        let siaddr = get32(pkt, 20);
        let mut msgtype = 0u8;
        let mut server = siaddr;
        let mut mask = 0u32;
        let mut gw = 0u32;
        let mut dns = 0u32;
        let mut dns2 = 0u32;
        let mut lease = 0u32;
        let mut i = 240usize;
        while i + 1 < len {
            let code = pkt.add(i).read();
            if code == 255 {
                break;
            }
            let olen = pkt.add(i + 1).read() as usize;
            if i + 2 + olen > len {
                break;
            }
            match code {
                53 if olen >= 1 => msgtype = pkt.add(i + 2).read(),
                54 if olen >= 4 => server = get32(pkt, i + 2),
                1 if olen >= 4 => mask = get32(pkt, i + 2),
                51 if olen >= 4 => lease = get32(pkt, i + 2),
                3 if olen >= 4 => gw = get32(pkt, i + 2),
                6 if olen >= 4 => {
                    dns = get32(pkt, i + 2);
                    if olen >= 8 {
                        dns2 = get32(pkt, i + 6);
                    }
                }
                _ => {}
            }
            i += 2 + olen;
        }
        sl(b"[KLOG] NET: DHCP parse msgtype=\0");
        sdec(msgtype as i32);
        sl(b" yiaddr=\0");
        shex32(yiaddr);
        sl(b" state=\0");
        sdec(DHCP_STATE as i32);
        sl(b"\n\0");
        if DHCP_STATE == 3 && DHCP_RENEW && msgtype == 5 {
            // renovacao aceita: novo lease, mesmo IP (RFC 2131 4.4.5)
            DHCP_RENEW = false;
            DHCP_LEASE = if lease == 0 { 3600 } else { lease };
            DHCP_BOUND_TICK = now_tick();
            sl(b"[KLOG] NET: DHCP lease renovado\n\0");
        } else if DHCP_STATE == 3 && DHCP_RENEW && msgtype == 6 {
            // NAK na renovacao: IP nao vale mais, volta a INIT
            DHCP_RENEW = false;
            DHCP_STATE = 0;
            DHCP_TRIES = 0;
            NET_IP = 0;
            NET_MASK = 0;
            NET_GW = 0;
            NET_DNS = 0;
            NET_DNS2 = 0;
            sl(b"[KLOG] NET: DHCP NAK na renovacao, reiniciando\n\0");
        } else if (DHCP_STATE == 1 || DHCP_STATE == 4) && msgtype == 2 && yiaddr != 0 {
            DHCP_STATE = 2;
            DHCP_YIADDR = yiaddr;
            DHCP_SERVER = server;
            DHCP_TICK = now_tick();
            DHCP_TRIES = 0;
            NET_IP = yiaddr; // request usa ciaddr=yiaddr neste impl
            dhcp_send_locked(3, yiaddr);
        } else if (DHCP_STATE == 2 || DHCP_STATE == 1 || DHCP_STATE == 4) && msgtype == 5 && yiaddr != 0 {
            // slirp pode responder ACK direto ao DISCOVER (sem OFFER)
            NET_IP = yiaddr;
            if mask != 0 {
                NET_MASK = mask;
            }
            if gw != 0 {
                NET_GW = gw;
            }
            if dns != 0 {
                NET_DNS = dns;
            }
            if dns2 != 0 {
                NET_DNS2 = dns2;
            }
            DHCP_STATE = 3;
            DHCP_LEASE = if lease == 0 { 3600 } else { lease };
            DHCP_BOUND_TICK = now_tick();
            sl(b"[KLOG] NET: DHCP ip=\0");
            log_ip(b"", NET_IP);
            sl(b" gw=\0");
            log_ip(b"", NET_GW);
            sl(b"\n\0");
        }
    }
}

unsafe fn dhcp_poll_locked() {
    unsafe {
        if DHCP_MANUAL || DHCP_USER {
            return;
        }
        let nt = now_tick();
        if DHCP_STATE == 3 {
            // BOUND: T1 = lease/2 renova (REQUEST, RENEWING); T2 = 7/8
            // do lease reenvia (REBINDING, aqui tambem broadcast); no
            // fim do lease o IP sai e volta a INIT (RFC 2131 4.4.5).
            let elapsed = (nt.wrapping_sub(DHCP_BOUND_TICK) / 100) as u32;
            let lease = DHCP_LEASE;
            if lease == 0 {
                return;
            }
            if elapsed >= lease {
                DHCP_STATE = 0;
                DHCP_RENEW = false;
                DHCP_TRIES = 0;
                NET_IP = 0;
                NET_MASK = 0;
                NET_GW = 0;
                NET_DNS = 0;
                NET_DNS2 = 0;
                sl(b"[KLOG] NET: lease expirou, reiniciando DHCP\n\0");
                return;
            }
            let renew_due = elapsed >= lease / 2;
            if renew_due && nt.wrapping_sub(DHCP_TICK) >= 1000 {
                DHCP_TICK = nt;
                DHCP_RENEW = true;
                dhcp_send_locked(3, NET_IP);
            }
            return;
        }
        if DHCP_STATE == 4 {
            // Falhou no boot (sem cabo/servidor): renegocia quando o
            // link subir (cabo plugado depois do boot) ou, sem link,
            // tenta de novo a cada ~30s. Antes retornava p/ sempre —
            // plugar o cabo nao pegava IP nunca.
            let interval = if LAST_LINK != 0 { 500 } else { 3000 };
            if nt.wrapping_sub(DHCP_FAIL_TICK) < interval {
                return;
            }
            DHCP_STATE = 0;
            DHCP_TRIES = 0;
            sl(b"[KLOG] NET: DHCP renegociando (link/retry)\n\0");
        }
        if DHCP_STATE == 0 {
            if !MAC_LOADED {
                return;
            }
            if DHCP_XID == 0 {
                // xid por boot: MAC + relogio + ticks. Um xid fixo por MAC
                // podia casar com cache/lease antigo do roteador e o
                // DISCOVER era ignorado.
                let mut v = ((NET_MAC[2] as u32) << 24)
                    | ((NET_MAC[3] as u32) << 16)
                    | ((NET_MAC[4] as u32) << 8)
                    | (NET_MAC[5] as u32);
                v ^= timer::timer_wall_seconds().wrapping_mul(0x9E37_79B9);
                v ^= (timer::timer_get_ticks() as u32).wrapping_mul(0x85EB_CA6B);
                DHCP_XID = if v == 0 { 1 } else { v };
            }
            DHCP_STATE = 1;
            DHCP_RENEW = false;
            DHCP_TICK = nt;
            DHCP_TRIES = 0;
            dhcp_send_locked(1, 0);
            sl(b"[KLOG] NET: DHCP discover\n\0");
            return;
        }
        if nt.wrapping_sub(DHCP_TICK) < 200 {
            return;
        }
        DHCP_TRIES += 1;
        if DHCP_TRIES > 4 {
            // Sem resposta DHCP: fica SEM IP (nunca pre-configura
            // 10.0.2.15) e em estado 4 (falha, nao manual): dhcp_poll
            // renegocia sozinho quando o cabo/link aparecer.
            DHCP_STATE = 4;
            DHCP_FAIL_TICK = nt;
            NET_IP = 0;
            NET_MASK = 0;
            NET_GW = 0;
            NET_DNS = 0;
            NET_DNS2 = 0;
            sl(b"[KLOG] NET: DHCP sem resposta, sem IP (segue tentando)\n\0");
            return;
        }
        DHCP_TICK = nt;
        if DHCP_STATE == 1 {
            dhcp_send_locked(1, 0);
        } else if DHCP_STATE == 2 {
            dhcp_send_locked(3, DHCP_YIADDR);
        }
    }
}

// ---------- RX ----------

unsafe fn handle_frame_locked(frame: *const u8, len: usize) {
    unsafe {
        if len < 14 {
            return;
        }
        RX_PKTS += 1;
        RX_BYTES += len as u64;
        let ethertype = get16(frame, 12);
        let mut src_mac = [0u8; 6];
        for i in 0..6 {
            src_mac[i] = frame.add(6 + i).read();
        }
        if ethertype == ETHERTYPE_ARP {
            if len < 42 {
                return;
            }
            let p = frame.add(14);
            let op = get16(p, 6);
            let sha_ip = get32(p, 14);
            let tha_ip = get32(p, 24);
            arp_cache_put_locked(sha_ip, src_mac);
            if op == 1 && tha_ip == NET_IP && NET_IP != 0 {
                let mut tmac = [0u8; 6];
                for i in 0..6 {
                    tmac[i] = p.add(8 + i).read();
                }
                arp_send_locked(2, sha_ip, tmac);
            }
            return;
        }
        if ethertype != ETHERTYPE_IPV4 || len < 34 {
            return;
        }
        let ip = frame.add(14);
        if ip.read() >> 4 != 4 {
            return;
        }
        let ihl = ((ip.read() & 0xF) as usize) * 4;
        if ihl < 20 || len < 14 + ihl {
            return;
        }
        let totlen = get16(ip, 2) as usize;
        let dst_ip = get32(ip, 16);
        let src_ip = get32(ip, 12);
        let proto = ip.add(9).read();
        // Fragmento IP (MF ou offset != 0): sem remontagem nesta pilha.
        // Tratar cada fragmento como pacote inteiro corrompe o payload;
        // descartamos e contamos (RFC 1122 3.3.2 exige remontagem —
        // pendencia documentada).
        if get16(ip, 6) & 0x3FFF != 0 {
            static mut FRAG_DROP: u32 = 0;
            FRAG_DROP = FRAG_DROP.wrapping_add(1);
            if FRAG_DROP == 1 {
                sl(b"[KLOG] NET: fragmento IP descartado (sem remontagem)\n\0");
            }
            return;
        }
        let payload = ip.add(ihl);
        let plen = if totlen >= ihl && 14 + totlen <= len {
            totlen - ihl
        } else {
            len - 14 - ihl
        };
        // Diagnostico HW (#1195): loga os primeiros frames IP que
        // CHEGAM ao kernel (antes do filtro de destino) — se a oferta
        // DHCP (UDP 67->68) aparecer aqui mas nao houver "dhcp pkt",
        // o descarte esta' depois; se nao aparecer, nunca chegou.
        static mut IP_LOG_N: u32 = 0;
        if IP_LOG_N < 24 {
            IP_LOG_N += 1;
            sl(b"[KLOG] NET: IP rx proto=\0");
            sdec(proto as i32);
            sl(b" src=\0");
            log_ip(b"", src_ip);
            sl(b" dst=\0");
            log_ip(b"", dst_ip);
            if proto == IP_UDP && plen >= 8 {
                sl(b" udp=\0");
                sdec(get16(payload, 0) as i32);
                sl(b"->\0");
                sdec(get16(payload, 2) as i32);
            }
            sl(b" plen=\0");
            sdec(plen as i32);
            sl(b"\n\0");
        }
        // destino: nosso IP, ou qualquer pacote DHCP (UDP/68) — a
        // oferta pode vir unicast p/ o yiaddr antes de termos IP.
        let is_dhcp = proto == IP_UDP && plen >= 10 && get16(payload, 2) == 68;
        if dst_ip != NET_IP && !is_dhcp {
            return;
        }
        match proto {
            IP_ICMP => {
                if plen >= 4 {
                    let ty = payload.read();
                    let id = get16(payload, 4);
                    let seq = get16(payload, 6);
                    if ty == 8 && id != 0x4E54 {
                        icmp_send_echo_reply(src_ip, payload, plen);
                    } else if ty == 0 && id == 0x4E54 {
                        // reply ao nosso net_ping
                        ECHO_SEEN_SEQ = seq;
                        ECHO_SEEN_TICK = now_tick();
                        ECHO_TTL = ip.add(8).read();
                    }
                }
            }
            IP_UDP => {
                if plen < 8 {
                    return;
                }
                let sport = get16(payload, 0);
                let dport = get16(payload, 2);
                let ulen = get16(payload, 4) as usize;
                let dlen = if ulen >= 8 && ulen - 8 <= plen {
                    ulen - 8
                } else {
                    plen - 8
                };
                let data = payload.add(8);
                if KERNEL_DHCP && dport == 68 && (DHCP_STATE != 3 || DHCP_RENEW) && !DHCP_MANUAL && !DHCP_USER {
                    sl(b"[KLOG] NET: dhcp pkt len=\0");
                    sdec(dlen as i32);
                    sl(b" state=\0");
                    sdec(DHCP_STATE as i32);
                    sl(b"\n\0");
                    dhcp_on_packet(data, dlen);
                    return;
                }
                for s in SOCKETS.iter_mut() {
                    if s.used && s.kind == 2 && s.local_port == dport {
                        if s.uq_count >= 4 {
                            return;
                        }
                        let slot = (s.uq_head + s.uq_count) % 4;
                        let n = dlen.min(1536);
                        core::ptr::copy_nonoverlapping(data, s.uq_data[slot].as_mut_ptr(), n);
                        s.uq_len[slot] = n as u16;
                        s.uq_from_ip[slot] = src_ip;
                        s.uq_from_port[slot] = sport;
                        s.uq_count += 1;
                        return;
                    }
                }
            }
            IP_TCP => {
                if plen < 20 {
                    return;
                }
                let sport = get16(payload, 0);
                let dport = get16(payload, 2);
                let seq = get32(payload, 4);
                let ack = get32(payload, 8);
                let doff = ((payload.add(12).read() >> 4) as usize) * 4;
                if doff < 20 || doff > plen {
                    return;
                }
                let flags = payload.add(13).read();
                let dstart = payload.add(doff);
                let dlen = plen - doff;
                // match exato
                let mut found: Option<usize> = None;
                let mut listen: Option<usize> = None;
                for (i, s) in SOCKETS.iter().enumerate() {
                    if !s.used || s.kind != 1 {
                        continue;
                    }
                    if s.local_port == dport && s.remote_ip == src_ip && s.remote_port == sport {
                        found = Some(i);
                        break;
                    }
                    if s.state == TCP_LISTEN && s.local_port == dport {
                        listen = Some(i);
                    }
                }
                if let Some(i) = found {
                    tcp_on_segment(i, src_ip, sport, seq, ack, flags, dstart, dlen);
                } else if flags & TF_SYN != 0 {
                    if let Some(li) = listen {
                        tcp_on_segment(li, src_ip, sport, seq, ack, flags, dstart, dlen);
                    } else {
                        tcp_send_rst_locked(src_ip, sport, ack);
                    }
                } else {
                    tcp_send_rst_locked(src_ip, sport, ack);
                }
            }
            _ => {}
        }
    }
}

unsafe fn tcp_timers_locked() {
    unsafe {
        let nt = now_tick();
        for idx in 0..MAX_SOCK {
            let (active, deadline, tries, state) = {
                let p = &SOCKETS[idx];
                (p.rtx_active, p.rtx_tick, p.rtx_tries, p.state)
            };
            if !active {
                continue;
            }
            if state == TCP_SYN_SENT {
                // rtx guarda o SYN (len 0)
                if nt.wrapping_sub(deadline) < 100 {
                    continue;
                }
                if tries >= 4 {
                    SOCKETS[idx].state = TCP_CLOSED;
                    SOCKETS[idx].rtx_active = false;
                    continue;
                }
                SOCKETS[idx].rtx_tries += 1;
                SOCKETS[idx].rtx_tick = nt;
                let cp = SOCKETS[idx];
                let _ = tcp_send_seg_locked(&cp, TF_SYN, cp.snd_una, 0, core::ptr::null(), 0);
                continue;
            }
            if nt.wrapping_sub(deadline) < 100 {
                continue;
            }
            if tries >= 5 {
                SOCKETS[idx].state = TCP_CLOSED;
                SOCKETS[idx].rtx_active = false;
                sl(b"[KLOG] NET: TCP retransmit esgotado, fechando\n\0");
                continue;
            }
            SOCKETS[idx].rtx_tries += 1;
            SOCKETS[idx].rtx_tick = nt;
            let cp = SOCKETS[idx];
            let _ = tcp_send_seg_locked(
                &cp,
                TF_ACK | TF_PSH,
                cp.rtx_seq,
                cp.rcv_nxt,
                cp.rtx_data.as_ptr(),
                cp.rtx_len as usize,
            );
        }
    }
}

pub fn net_poll() {
    unsafe {
        if crate::net_shim::net_drv_ready() == 0 {
            return;
        }
        // link() do miniport pode levar ms (OCP/PHYAR) — ler FORA do lock.
        let link_now = crate::net_shim::net_drv_link();
        let active_now = crate::net_shim::net_drv_active_id();
        let f = lock();
        LAST_LINK = if link_now != 0 { 1 } else { 0 };
        if active_now != ACTIVE_SEEN {
            // NIC ativo trocou (probe tardio no boot, eleicao do shim):
            // o MAC cacheado pode ser de outro chip (o bug "mac=00:.."
            // com o ath9k stub) e o lease DHCP nao vale p/ a placa nova.
            ACTIVE_SEEN = active_now;
            let mut m = [0u8; 6];
            crate::net_shim::net_drv_mac(m.as_mut_ptr());
            NET_MAC = m;
            MAC_LOADED = m.iter().any(|&b| b != 0);
            if !DHCP_MANUAL {
                DHCP_STATE = 0;
                DHCP_TRIES = 0;
                DHCP_XID = 0;
                NET_IP = 0;
                NET_MASK = 0;
                NET_GW = 0;
                NET_DNS = 0;
                NET_DNS2 = 0;
            }
            sl(b"[KLOG] NET: nic ativo slot=\0");
            sdec(active_now);
            sl(b" mac=\0");
            shex32(((m[0] as u32) << 8) | m[1] as u32);
            sl(b":\0");
            shex32(((m[2] as u32) << 8) | m[3] as u32);
            sl(b":\0");
            shex32(((m[4] as u32) << 8) | m[5] as u32);
            sl(b" link=\0");
            sdec(link_now);
            sl(b"\n\0");
        } else if !MAC_LOADED {
            // MAC zero (stub ainda nao sabe o endereco): tenta de novo
            // a cada rodada em vez de cachear zero p/ sempre.
            let mut m = [0u8; 6];
            crate::net_shim::net_drv_mac(m.as_mut_ptr());
            if m.iter().any(|&b| b != 0) {
                NET_MAC = m;
                MAC_LOADED = true;
                sl(b"[KLOG] NET: mac=\0");
                shex32(((m[0] as u32) << 8) | m[1] as u32);
                sl(b":\0");
                shex32(((m[2] as u32) << 8) | m[3] as u32);
                sl(b":\0");
                shex32(((m[4] as u32) << 8) | m[5] as u32);
                sl(b"\n\0");
            }
        }
        for _ in 0..16 {
            let n = crate::net_shim::net_drv_recv_poll(RX_FRAME.as_mut_ptr(), 2048);
            if n < 14 {
                break;
            }
            handle_frame_locked(RX_FRAME.as_ptr(), n as usize);
        }
        if KERNEL_DHCP {
            dhcp_poll_locked();
        }
        tcp_timers_locked();
        unlock(f);
    }
}

extern "C" fn net_service_fn() {
    loop {
        net_poll();
        crate::sched::sched_sleep_ms(1);
    }
}

#[no_mangle]
pub extern "C" fn net_service_start() {
    crate::sched::sched_spawn(Some(net_service_fn), b"net-service\0".as_ptr());
}

// ---------- API de sockets (chamada pelo syscall) ----------

fn find_free_pcb() -> Option<usize> {
    let socks = unsafe { &*(&raw const SOCKETS) };
    for (i, s) in socks.iter().enumerate() {
        if !s.used {
            return Some(i);
        }
    }
    None
}

pub fn net_socket_create(kind: u8) -> i32 {
    unsafe {
        if kind != 1 && kind != 2 {
            return -1;
        }
        let f = lock();
        let r = match find_free_pcb() {
            Some(i) => {
                let p = &mut SOCKETS[i];
                *p = Pcb::ZERO;
                p.used = true;
                p.kind = kind;
                p.state = TCP_CLOSED;
                i as i32
            }
            None => -1,
        };
        unlock(f);
        r
    }
}

fn pcb_mut(fd: i32) -> Option<&'static mut Pcb> {
    if fd < 0 || fd as usize >= MAX_SOCK {
        return None;
    }
    unsafe {
        let p = &mut *(&raw mut SOCKETS[fd as usize]);
        if p.used {
            Some(p)
        } else {
            None
        }
    }
}

pub fn net_bind(fd: i32, ip: u32, port: u16) -> i32 {
    unsafe {
        let f = lock();
        let r = match pcb_mut(fd) {
            Some(p) => {
                p.local_ip = ip;
                p.local_port = port;
                0
            }
            None => -1,
        };
        unlock(f);
        r
    }
}

fn alloc_local_port() -> u16 {
    unsafe {
        NEXT_EPH = NEXT_EPH.wrapping_add(1);
        if NEXT_EPH < 49152 {
            NEXT_EPH = 49152;
        }
        NEXT_EPH
    }
}

pub fn net_connect(fd: i32, ip: u32, port: u16, timeout_ms: u32) -> i32 {
    unsafe {
        // resolve ARP do proximo salto antes (thread de servico processa)
        let hop = {
            let f = lock();
            let h = next_hop(ip);
            unlock(f);
            h
        };
        if arp_resolve(hop) != 0 {
            return -1;
        }
        let isn = {
            let f = lock();
            let ip_ok = NET_IP != 0;
            let r = if !ip_ok {
                -1
            } else {
                match pcb_mut(fd) {
                    Some(p) if p.kind == 1 && p.state == TCP_CLOSED => {
                        if p.local_port == 0 {
                            p.local_port = alloc_local_port();
                        }
                        if p.local_ip == 0 {
                            p.local_ip = NET_IP;
                        }
                        p.remote_ip = ip;
                        p.remote_port = port;
                        p.isn = (now_tick() as u32) ^ ((port as u32) << 16) ^ 0x9E37_79B9;
                        p.snd_una = p.isn;
                        p.snd_nxt = p.isn.wrapping_add(1);
                        p.rcv_nxt = 0;
                        p.state = TCP_SYN_SENT;
                        p.rtx_active = true;
                        p.rtx_len = 0;
                        p.rtx_seq = p.isn;
                        p.rtx_tick = now_tick();
                        p.rtx_tries = 0;
                        // envia SYN agora (ainda sob lock)
                        let cp = *p;
                        let _ = tcp_send_seg_locked(&cp, TF_SYN, cp.isn, 0, core::ptr::null(), 0);
                        0
                    }
                    _ => -1,
                }
            };
            unlock(f);
            if r != 0 {
                return -1;
            }
            let isn = match pcb_mut(fd) {
                Some(p) => p.isn,
                None => 0,
            };
            let _ = isn;
            0
        };
        let _ = isn;
        // espera ESTAB (servico processa SYN+ACK)
        let t0 = now_tick();
        let tout = (timeout_ms as u64) / 10;
        loop {
            let f = lock();
            let st = match pcb_mut(fd) {
                Some(p) => p.state,
                None => TCP_CLOSED,
            };
            unlock(f);
            if st == TCP_ESTAB {
                return 0;
            }
            if st == TCP_CLOSED {
                return -1;
            }
            if now_tick().wrapping_sub(t0) > tout {
                let f = lock();
                if let Some(p) = pcb_mut(fd) {
                    p.state = TCP_CLOSED;
                    p.rtx_active = false;
                }
                unlock(f);
                return -1;
            }
            crate::sched::sched_sleep_ms(2);
        }
    }
}

fn wait_rtx_free(fd: i32, timeout_ticks: u64) -> bool {
    let t0 = now_tick();
    loop {
        let f = lock();
        let ok = match pcb_mut(fd) {
            Some(p) => !p.rtx_active && p.state == TCP_ESTAB,
            None => false,
        };
        unlock(f);
        if ok {
            return true;
        }
        if now_tick().wrapping_sub(t0) > timeout_ticks {
            return false;
        }
        crate::sched::sched_sleep_ms(2);
    }
}

pub fn net_send(fd: i32, data: *const u8, len: usize) -> i32 {
    unsafe {
        if data.is_null() || len == 0 {
            return -1;
        }
        let mut sent = 0usize;
        while sent < len {
            if !wait_rtx_free(fd, 500) {
                return if sent > 0 { sent as i32 } else { -1 };
            }
            let chunk = (len - sent).min(MSS);
            // resolve proximo salto (cache quente apos connect)
            let f = lock();
            let r = match pcb_mut(fd) {
                Some(p) if p.state == TCP_ESTAB => {
                    let seq = p.snd_nxt;
                    p.rtx_len = chunk as u16;
                    p.rtx_seq = seq;
                    p.rtx_tick = now_tick();
                    p.rtx_tries = 0;
                    p.rtx_active = true;
                    core::ptr::copy_nonoverlapping(data.add(sent), p.rtx_data.as_mut_ptr(), chunk);
                    p.snd_nxt = p.snd_nxt.wrapping_add(chunk as u32);
                    let cp = *p;
                    let sr = tcp_send_seg_locked(&cp, TF_ACK | TF_PSH, seq, cp.rcv_nxt, data.add(sent), chunk);
                    if sr != 0 {
                        p.rtx_active = false;
                        -1
                    } else {
                        0
                    }
                }
                _ => -1,
            };
            unlock(f);
            if r != 0 {
                return if sent > 0 { sent as i32 } else { -1 };
            }
            sent += chunk;
        }
        sent as i32
    }
}

pub fn net_recv(fd: i32, out: *mut u8, len: usize, timeout_ms: u32) -> i32 {
    unsafe {
        if out.is_null() || len == 0 {
            return -1;
        }
        let t0 = now_tick();
        let tout = (timeout_ms as u64) / 10;
        loop {
            let f = lock();
            let r = match pcb_mut(fd) {
                Some(p) => {
                    if p.rx_len > 0 {
                        let n = p.rx_len.min(len);
                        core::ptr::copy_nonoverlapping(p.rxbuf.as_ptr(), out, n);
                        if n < p.rx_len {
                            core::ptr::copy(
                                p.rxbuf.as_ptr().add(n),
                                p.rxbuf.as_mut_ptr(),
                                p.rx_len - n,
                            );
                        }
                        p.rx_len -= n;
                        n as i32
                    } else if p.fin_got || p.state == TCP_CLOSED {
                        0 // EOF
                    } else {
                        -2 // nada ainda
                    }
                }
                None => -1,
            };
            unlock(f);
            if r != -2 {
                return r;
            }
            if now_tick().wrapping_sub(t0) > tout {
                return -1;
            }
            crate::sched::sched_sleep_ms(2);
        }
    }
}

pub fn net_sendto(fd: i32, data: *const u8, len: usize, ip: u32, port: u16) -> i32 {
    unsafe {
        if data.is_null() {
            return -1;
        }
        // broadcast (DHCP sem IP): sem ARP, MAC destino ff:ff...
        if ip != 0xFFFF_FFFF {
            let hop = {
                let f = lock();
                let h = next_hop(ip);
                unlock(f);
                h
            };
            if arp_resolve(hop) != 0 {
                return -1;
            }
        }
        let f = lock();
        let r = match pcb_mut(fd) {
            Some(p) if p.kind == 2 => {
                if p.local_port == 0 {
                    p.local_port = alloc_local_port();
                }
                udp_send_locked(ip, p.local_port, port, data, len)
            }
            _ => -1,
        };
        unlock(f);
        r
    }
}

pub fn net_recvfrom(
    fd: i32,
    out: *mut u8,
    len: usize,
    from_ip: *mut u32,
    from_port: *mut u16,
    timeout_ms: u32,
) -> i32 {
    unsafe {
        let t0 = now_tick();
        let tout = (timeout_ms as u64) / 10;
        loop {
            let f = lock();
            let r = match pcb_mut(fd) {
                Some(p) if p.kind == 2 && p.uq_count > 0 => {
                    let slot = p.uq_head;
                    let n = (p.uq_len[slot] as usize).min(len);
                    core::ptr::copy_nonoverlapping(p.uq_data[slot].as_ptr(), out, n);
                    if !from_ip.is_null() {
                        from_ip.write(p.uq_from_ip[slot]);
                    }
                    if !from_port.is_null() {
                        from_port.write(p.uq_from_port[slot]);
                    }
                    p.uq_head = (p.uq_head + 1) % 4;
                    p.uq_count -= 1;
                    n as i32
                }
                Some(_) => -2,
                None => -1,
            };
            unlock(f);
            if r != -2 {
                return r;
            }
            if now_tick().wrapping_sub(t0) > tout {
                return -1;
            }
            crate::sched::sched_sleep_ms(2);
        }
    }
}

pub fn net_listen(fd: i32) -> i32 {
    unsafe {
        let f = lock();
        let r = match pcb_mut(fd) {
            Some(p) if p.kind == 1 && p.state == TCP_CLOSED && p.local_port != 0 => {
                p.state = TCP_LISTEN;
                0
            }
            _ => -1,
        };
        unlock(f);
        r
    }
}

pub fn net_accept(fd: i32, from_ip: *mut u32, from_port: *mut u16, timeout_ms: u32) -> i32 {
    unsafe {
        let t0 = now_tick();
        let tout = (timeout_ms as u64) / 10;
        loop {
            let f = lock();
            let socks = unsafe { &*(&raw const SOCKETS) };
            let mut found = -1i32;
            for (i, q) in socks.iter().enumerate() {
                if q.used && q.kind == 1 && q.parent == fd && q.state == TCP_ESTAB {
                    found = i as i32;
                    break;
                }
            }
            if found < 0 {
                // aceita SYN_RECV maduro tambem (handshake pode completar depois)
                for (i, q) in socks.iter().enumerate() {
                    if q.used && q.kind == 1 && q.parent == fd && q.state == TCP_SYN_RECV {
                        found = i as i32;
                        break;
                    }
                }
            }
            if found >= 0 {
                let p = &mut SOCKETS[found as usize];
                if !from_ip.is_null() {
                    from_ip.write(p.remote_ip);
                }
                if !from_port.is_null() {
                    from_port.write(p.remote_port);
                }
                p.parent = -2;
                unlock(f);
                return found;
            }
            unlock(f);
            if now_tick().wrapping_sub(t0) > tout {
                return -1;
            }
            crate::sched::sched_sleep_ms(2);
        }
    }
}

pub fn net_close_sock(fd: i32) -> i32 {
    unsafe {
        // FIN educado p/ stream estabelecido (best effort curto)
        let mut do_fin = false;
        {
            let f = lock();
            if let Some(p) = pcb_mut(fd) {
                if p.kind == 1 && p.state == TCP_ESTAB && !p.fin_sent {
                    do_fin = true;
                }
            }
            unlock(f);
        }
        if do_fin {
            let f = lock();
            if let Some(p) = pcb_mut(fd) {
                let s = p.snd_nxt;
                p.fin_sent = true;
                p.snd_nxt = p.snd_nxt.wrapping_add(1);
                let cp = *p;
                let _ = tcp_send_seg_locked(&cp, TF_FIN | TF_ACK, s, cp.rcv_nxt, core::ptr::null(), 0);
            }
            unlock(f);
            // espera curta pelo ACK do FIN
            let t0 = now_tick();
            while now_tick().wrapping_sub(t0) < 200 {
                let f = lock();
                let done = match pcb_mut(fd) {
                    Some(p) => p.snd_una >= p.snd_nxt,
                    None => true,
                };
                unlock(f);
                if done {
                    break;
                }
                crate::sched::sched_sleep_ms(2);
            }
        }
        let f = lock();
        let r = match pcb_mut(fd) {
            Some(p) => {
                *p = Pcb::ZERO;
                0
            }
            None => -1,
        };
        unlock(f);
        r
    }
}

/// Syscall 122: mode 0 = volta ao DHCP (renegocia), 1 = manual.
/// Manual com ip/mask = 0 entra no modo manual VAZIO (aceito): e' o
/// Windows quando se marca "usar o seguinte IP" sem endereco ainda —
/// o painel precisa liberar a edicao dos campos a partir de 0.0.0.0.
/// Rejeita (-1) so' o parcial invalido (um dos dois zerado).
/// Cliente DHCP do kernel desligado: o DHCP roda SO' no servico
/// userspace `dhcp-client` (executavel no disco). O codigo abaixo
/// fica como referencia/fallback compilado, mas nunca e' acionado.
const KERNEL_DHCP: bool = false;

/// Controle do cliente DHCP em userspace (servico `dhcp-client`).
/// mode 1 = o app assume o DHCP (o do kernel para); 0 = devolve.
pub fn net_dhcp_user(mode: u32) -> i32 {
    unsafe {
        let f = lock();
        DHCP_USER = mode != 0;
        if DHCP_USER {
            DHCP_STATE = 0;
            DHCP_TRIES = 0;
            DHCP_RENEW = false;
        }
        unlock(f);
        0
    }
}

pub fn net_set_config(mode: u32, ip: u32, mask: u32, gw: u32, dns: u32, dns2: u32) -> i32 {
    unsafe {
        let f = lock();
        if mode == 0 {
            DHCP_MANUAL = false;
            DHCP_STATE = 0;
            DHCP_TRIES = 0;
            DHCP_XID = 0;
            NET_IP = 0;
            NET_MASK = 0;
            NET_GW = 0;
            NET_DNS = 0;
            NET_DNS2 = 0;
        } else if mode == 1 {
            if (ip == 0) != (mask == 0) {
                unlock(f);
                return -1;
            }
            DHCP_MANUAL = true;
            DHCP_STATE = 4;
            NET_IP = ip;
            NET_MASK = mask;
            NET_GW = gw;
            NET_DNS = dns;
            NET_DNS2 = dns2;
            // Manual vazio (ip=0) FICA manual: o painel libera os
            // campos para digitar (gate dhcp==0). Devolver ao DHCP
            // aqui re-travava a digitacao com o ip ainda zerado.
        } else if mode == 2 {
            // lease aplicado pelo cliente DHCP em userspace: configura
            // sem virar "manual" (o DHCP continua aparecendo no painel).
            if ip == 0 || mask == 0 {
                unlock(f);
                return -1;
            }
            DHCP_MANUAL = false;
            DHCP_STATE = 3;
            NET_IP = ip;
            NET_MASK = mask;
            NET_GW = gw;
            NET_DNS = dns;
            NET_DNS2 = dns2;
        } else {
            unlock(f);
            return -1;
        }
        unlock(f);
        sl(b"[KLOG] NET: config alterada (mode=\0");
        sdec(mode as i32);
        sl(b")\n\0");
        0
    }
}

pub fn net_info(out: *mut NetInfo) {
    unsafe {
        if out.is_null() {
            return;
        }
        let f = lock();
        let mut ni = NetInfo::default();
        ni.ip = NET_IP;
        ni.mask = NET_MASK;
        ni.gw = NET_GW;
        ni.dns = NET_DNS;
        ni.mac = NET_MAC;
        // DHCP ativo = nao-manual (tentando ou bound, inclusive apos
        // falha: o painel mostra DHCP, nao "manual" inventado).
        ni.dhcp = if DHCP_MANUAL { 0 } else { 1 };
        // rsv = TTL do ultimo ping (campo livre; 0 = sem dado)
        ni.rsv = ECHO_TTL;
        ni.rx_pkts = RX_PKTS as u32;
        ni.tx_pkts = TX_PKTS as u32;
        ni.rx_bytes = RX_BYTES as u32;
        ni.tx_bytes = TX_BYTES as u32;
        ni.dns2 = NET_DNS2;
        unlock(f);
        ni.link = crate::net_shim::net_drv_link() as u8;
        ni.drv = crate::net_shim::net_drv_ready() as u8;
        out.write(ni);
    }
}

/// Ping ICMP: resolve ARP, envia echo, espera reply casado. rtt ms ou -1.
pub fn net_ping(ip: u32, timeout_ms: u32) -> i32 {
    unsafe {
        let hop = {
            let f = lock();
            let h = next_hop(ip);
            unlock(f);
            h
        };
        if arp_resolve(hop) != 0 {
            return -1;
        }
        let f = lock();
        if NET_IP == 0 {
            unlock(f);
            return -1;
        }
        ECHO_COUNTER = ECHO_COUNTER.wrapping_add(1);
        let seq = ECHO_COUNTER;
        ECHO_TTL = 0;
        let fbuf = &raw mut TX_FRAME as *mut u8;
        let p = fbuf.add(34);
        // 56 bytes de dados como o iputils (pacote ICMP de 64 bytes):
        // o `ping` do terminal imprime "64 bytes from ..." de verdade.
        let payload = b"TrixieOS-ping";
        let plen = 64usize;
        p.write(8);
        p.add(1).write(0);
        put16(p, 2, 0);
        put16(p, 4, 0x4E54);
        put16(p, 6, seq);
        for i in 0..56usize {
            let b = if i < payload.len() { payload[i] } else { b'x' };
            p.add(8 + i).write(b);
        }
        put16(p, 2, csum(p, plen));
        let t0 = now_tick();
        let dst = ip;
        let sr = ip_send_locked(dst, IP_ICMP, plen);
        unlock(f);
        if sr != 0 {
            return -1;
        }
        let tout = (timeout_ms as u64) / 10;
        loop {
            let f = lock();
            let seen = ECHO_SEEN_SEQ == seq && ECHO_SEEN_TICK >= t0;
            let tick_seen = ECHO_SEEN_TICK;
            unlock(f);
            if seen {
                return ((tick_seen.wrapping_sub(t0)) * 10) as i32;
            }
            if now_tick().wrapping_sub(t0) > tout {
                return -1;
            }
            crate::sched::sched_sleep_ms(2);
        }
    }
}

