//! dhcp-client: cliente DHCP do TrixieOS rodando como servico em
//! userspace.
//!
//! O kernel fornece so' o transporte: socket UDP na porta 68, envio
//! broadcast antes de ter IP (MAC destino ff:ff:ff:ff:ff:ff) e a
//! syscall 122 modo 2 para aplicar o lease. Toda a descoberta e
//! renovacao (DISCOVER/OFFER/REQUEST/ACK, temporizadores de T1 e
//! expiracao) roda aqui, como servico iniciado no boot.
#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { asm!("hlt") }
    }
}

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

const BROADCAST: u32 = 0xFFFF_FFFF;
const MAGIC_COOKIE: u32 = 0x6382_5363;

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
    _dns2: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct SockAddr {
    ip: u32,
    port: u16,
    pad: u16,
}

unsafe fn net_socket(kind: i64) -> i64 {
    unsafe { sc(110, kind, 0, 0, 0, 0, 0) }
}
unsafe fn net_bind(fd: i64, sa: &SockAddr) -> i64 {
    unsafe { sc(111, fd, sa as *const SockAddr as i64, 0, 0, 0, 0) }
}
unsafe fn net_sendto(fd: i64, data: &[u8], ip: u32, port: u16) -> i64 {
    let sa = SockAddr { ip, port, pad: 0 };
    unsafe {
        sc(
            115,
            fd,
            data.as_ptr() as i64,
            data.len() as i64,
            &sa as *const SockAddr as i64,
            0,
            0,
        )
    }
}
unsafe fn net_recvfrom(fd: i64, out: &mut [u8], from: &mut SockAddr, timeout_ms: i64) -> i64 {
    // ABI do kernel: recvfrom(fd, buf, len, sockaddr_out*, timeout_ms)
    unsafe {
        sc(
            116,
            fd,
            out.as_ptr() as i64,
            out.len() as i64,
            from as *mut SockAddr as i64,
            timeout_ms,
            0,
        )
    }
}
unsafe fn net_info(ni: &mut NetInfo) {
    unsafe {
        sc(120, ni as *mut NetInfo as i64, 0, 0, 0, 0, 0);
    }
}
/// mode 0 = volta ao DHCP do kernel; 1 = assume; 2 = aplica lease.
unsafe fn net_config(mode: i64, ip: u32, mask: u32, gw: u32, dns: u32, dns2: u32) -> i64 {
    unsafe {
        sc(
            122,
            mode,
            ip as i64,
            mask as i64,
            gw as i64,
            dns as i64,
            dns2 as i64,
        )
    }
}
unsafe fn dhcp_user(mode: i64) {
    unsafe {
        sc(123, mode, 0, 0, 0, 0, 0);
    }
}
unsafe fn sleep_ms(ms: i64) {
    unsafe {
        sc(17, ms, 0, 0, 0, 0, 0);
    }
}
unsafe fn ticks() -> i64 {
    unsafe { sc(18, 0, 0, 0, 0, 0, 0) }
}

/// Log no serial do kernel (syscall 1), so' para diagnostico.
fn log(msg: &[u8]) {
    unsafe {
        sc(1, msg.as_ptr() as i64, 0, 0, 0, 0, 0);
    }
}


// ---------- bytes ----------

fn put16(b: &mut [u8], o: usize, v: u16) {
    b[o] = (v >> 8) as u8;
    b[o + 1] = v as u8;
}
fn put32(b: &mut [u8], o: usize, v: u32) {
    b[o] = (v >> 24) as u8;
    b[o + 1] = (v >> 16) as u8;
    b[o + 2] = (v >> 8) as u8;
    b[o + 3] = v as u8;
}
fn get32(b: &[u8], o: usize) -> u32 {
    ((b[o] as u32) << 24) | ((b[o + 1] as u32) << 16) | ((b[o + 2] as u32) << 8) | b[o + 3] as u32
}
fn octets(ip: u32) -> [u8; 4] {
    [
        (ip >> 24) as u8,
        (ip >> 16) as u8,
        (ip >> 8) as u8,
        ip as u8,
    ]
}

fn opt(buf: &mut [u8], o: &mut usize, code: u8, val: &[u8]) {
    buf[*o] = code;
    buf[*o + 1] = val.len() as u8;
    for (i, v) in val.iter().enumerate() {
        buf[*o + 2 + i] = *v;
    }
    *o += 2 + val.len();
}

/// Monta um BOOTP/DHCP minimo de 300 bytes (slirp/roteadores descartam
/// pacotes menores) e devolve o tamanho.
fn build_pkt(
    buf: &mut [u8],
    mt: u8,
    xid: u32,
    req_ip: u32,
    server: u32,
    ciaddr: u32,
    mac: &[u8; 6],
) -> usize {
    for b in buf[..300].iter_mut() {
        *b = 0;
    }
    buf[0] = 1; // BOOTREQUEST
    buf[1] = 1; // ethernet
    buf[2] = 6; // hlen
    put32(buf, 4, xid);
    put16(buf, 10, if ciaddr == 0 { 0x8000 } else { 0 });
    put32(buf, 12, ciaddr);
    buf[28..34].copy_from_slice(mac);
    put32(buf, 236, MAGIC_COOKIE);
    let mut o = 240usize;
    opt(buf, &mut o, 53, &[mt]);
    opt(buf, &mut o, 55, &[1, 3, 6, 51, 58, 59]);
    opt(buf, &mut o, 57, &[0x05, 0xDC]); // max message 1500
    let mut cid = [0u8; 7];
    cid[0] = 1;
    cid[1..7].copy_from_slice(mac);
    opt(buf, &mut o, 61, &cid);
    opt(buf, &mut o, 12, b"trixieos");
    if req_ip != 0 && ciaddr == 0 {
        opt(buf, &mut o, 50, &octets(req_ip));
    }
    if server != 0 && ciaddr == 0 {
        opt(buf, &mut o, 54, &octets(server));
    }
    buf[o] = 255;
    o += 1;
    if o < 300 {
        o = 300;
    }
    o
}

#[derive(Clone, Copy, Default)]
struct Lease {
    yiaddr: u32,
    server: u32,
    mask: u32,
    gw: u32,
    dns: u32,
    dns2: u32,
    lease: u32,
    t1: u32,
    t2: u32,
}

fn parse_reply(b: &[u8], n: usize, xid: u32) -> Option<(u8, Lease)> {
    if n < 243 || b[0] != 2 {
        return None;
    }
    if get32(b, 4) != xid || get32(b, 236) != MAGIC_COOKIE {
        return None;
    }
    let mut l = Lease::default();
    l.yiaddr = get32(b, 16);
    let mut mt = 0u8;
    let mut i = 240usize;
    while i + 1 < n {
        let code = b[i];
        if code == 255 {
            break;
        }
        if code == 0 {
            i += 1;
            continue;
        }
        let len = b[i + 1] as usize;
        if i + 2 + len > n {
            break;
        }
        let v = &b[i + 2..i + 2 + len];
        match code {
            53 => {
                if len >= 1 {
                    mt = v[0];
                }
            }
            51 => {
                if len >= 4 {
                    l.lease = get32(v, 0);
                }
            }
            54 => {
                if len >= 4 {
                    l.server = get32(v, 0);
                }
            }
            1 => {
                if len >= 4 {
                    l.mask = get32(v, 0);
                }
            }
            3 => {
                if len >= 4 {
                    l.gw = get32(v, 0);
                }
            }
            6 => {
                if len >= 4 {
                    l.dns = get32(v, 0);
                }
                if len >= 8 {
                    l.dns2 = get32(v, 4);
                }
            }
            58 => {
                if len >= 4 {
                    l.t1 = get32(v, 0);
                }
            }
            59 => {
                if len >= 4 {
                    l.t2 = get32(v, 0);
                }
            }
            _ => {}
        }
        i += 2 + len;
    }
    if mt == 0 {
        None
    } else {
        Some((mt, l))
    }
}

static mut XID_SEQ: u32 = 0;

fn new_xid(mac: &[u8; 6]) -> u32 {
    unsafe {
        XID_SEQ = XID_SEQ.wrapping_add(0x9E37_79B9);
        let t = ticks() as u32;
        let mut v = ((mac[2] as u32) << 24)
            | ((mac[3] as u32) << 16)
            | ((mac[4] as u32) << 8)
            | (mac[5] as u32);
        v ^= t.wrapping_mul(0x85EB_CA6B) ^ XID_SEQ;
        if v == 0 {
            1
        } else {
            v
        }
    }
}

/// Ticks por segundo do kernel (medido, nao assumido).
unsafe fn measure_tps() -> i64 {
    let a = ticks();
    sleep_ms(200);
    let b = ticks();
    let t = (b - a) * 5;
    if t <= 0 {
        100
    } else {
        t
    }
}

unsafe fn wait_reply(
    fd: i64,
    xid: u32,
    want: &[u8],
    timeout_ms: i64,
    tps: i64,
    buf: &mut [u8],
) -> Option<(u8, Lease)> {
    let t0 = ticks();
    let max = timeout_ms * tps / 1000;
    loop {
        let mut from = SockAddr::default();
        let n = net_recvfrom(fd, buf, &mut from, 400);
        if n >= 0 {
            if let Some((mt, l)) = parse_reply(buf, n as usize, xid) {
                if want.iter().any(|&w| w == mt) {
                    return Some((mt, l));
                }
            }
        }
        if ticks() - t0 >= max {
            log(b"[DHCP] wait timeout\n\0");
            return None;
        }
    }
}

fn merge_lease(base: &Lease, over: &Lease) -> Lease {
    let mut l = *over;
    if l.yiaddr == 0 {
        l.yiaddr = base.yiaddr;
    }
    if l.server == 0 {
        l.server = base.server;
    }
    if l.mask == 0 {
        l.mask = base.mask;
    }
    if l.gw == 0 {
        l.gw = base.gw;
    }
    if l.dns == 0 {
        l.dns = base.dns;
    }
    if l.dns2 == 0 {
        l.dns2 = base.dns2;
    }
    if l.lease == 0 {
        l.lease = base.lease;
    }
    if l.t1 == 0 {
        l.t1 = base.t1;
    }
    if l.t2 == 0 {
        l.t2 = base.t2;
    }
    l
}

unsafe fn apply_lease(
    l: &Lease,
    tps: i64,
    ip: &mut u32,
    server: &mut u32,
    t1_at: &mut i64,
    exp_at: &mut i64,
) -> bool {
    if l.yiaddr == 0 {
        return false;
    }
    let mask = if l.mask != 0 { l.mask } else { 0xFFFF_FF00 };
    if net_config(2, l.yiaddr, mask, l.gw, l.dns, l.dns2) != 0 {
        return false;
    }
    *ip = l.yiaddr;
    if l.server != 0 {
        *server = l.server;
    }
    let lease = if l.lease == 0 { 3600 } else { l.lease };
    let t1s = if l.t1 != 0 && l.t1 < lease {
        l.t1
    } else {
        lease / 2
    };
    let now = ticks();
    *t1_at = now + (t1s as i64) * tps;
    *exp_at = now + (lease as i64) * tps;
    true
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        // espera o driver de rede (miniport pode ser carregado depois)
        let mut ni = NetInfo::default();
        loop {
            net_info(&mut ni);
            if ni.drv != 0 && ni.mac.iter().any(|&b| b != 0) {
                break;
            }
            sleep_ms(500);
        }
        let fd = net_socket(2);
        if fd < 0 {
            loop {
                sleep_ms(1000);
            }
        }
        let sa = SockAddr { ip: 0, port: 68, pad: 0 };
        net_bind(fd, &sa);
        // Assume o DHCP como servico (o do kernel para).
        dhcp_user(1);
        let tps = measure_tps();
        let mut pbuf = [0u8; 576];
        let mut rbuf = [0u8; 1024];
        let mut bound = false;
        let mut ip = 0u32;
        let mut server = 0u32;
        let mut t1_at = 0i64;
        let mut exp_at = 0i64;
        loop {
            net_info(&mut ni);
            if ni.dhcp == 0 {
                // usuario configurou IP estatico: servico fica quieto
                bound = false;
                sleep_ms(1000);
                continue;
            }
            if ni.link == 0 {
                sleep_ms(1000);
                continue;
            }
            if !bound {
                // limpa config antiga (modo 0 mantem DHCP no painel)
                net_config(0, 0, 0, 0, 0, 0);
                let xid = new_xid(&ni.mac);
                let n = build_pkt(&mut pbuf, 1, xid, 0, 0, 0, &ni.mac);
                log(b"[DHCP] discover\n\0");
                net_sendto(fd, &pbuf[..n], BROADCAST, 67);
                if let Some((mt0, off)) = wait_reply(fd, xid, &[2, 5], 4000, tps, &mut rbuf) {
                    log(b"[DHCP] offer\n\0");
                    if mt0 == 5 {
                        // servidor respondeu ACK direto ao discover
                        let l = off;
                        bound = apply_lease(&l, tps, &mut ip, &mut server, &mut t1_at, &mut exp_at);
                        if bound {
                            log(b"[DHCP] ack direto: lease aplicado\n\0");
                        }
                        continue;
                    }
                    let n = build_pkt(&mut pbuf, 3, xid, off.yiaddr, off.server, 0, &ni.mac);
                    net_sendto(fd, &pbuf[..n], BROADCAST, 67);
                    if let Some((mt, ack)) = wait_reply(fd, xid, &[5, 6], 4000, tps, &mut rbuf) {
                        if mt == 5 {
                            let l = merge_lease(&off, &ack);
                            bound = apply_lease(&l, tps, &mut ip, &mut server, &mut t1_at, &mut exp_at);
                            if bound {
                                log(b"[DHCP] ack: lease aplicado\n\0");
                            }
                        }
                    }
                } else {
                    log(b"[DHCP] sem resposta\n\0");
                    sleep_ms(1000);
                }
                continue;
            }
            let now = ticks();
            if now >= exp_at {
                bound = false;
                net_config(0, 0, 0, 0, 0, 0);
                continue;
            }
            if now >= t1_at {
                let mut renewed = false;
                log(b"[DHCP] renew\n\0");
                // RENEW: unicast ao servidor, ciaddr = nosso IP
                let xid = new_xid(&ni.mac);
                let n = build_pkt(&mut pbuf, 3, xid, 0, 0, ip, &ni.mac);
                net_sendto(fd, &pbuf[..n], server, 67);
                if let Some((mt, ack)) = wait_reply(fd, xid, &[5, 6], 5000, tps, &mut rbuf) {
                    if mt == 5 {
                        let base = Lease { yiaddr: ip, ..Default::default() };
                        let l = merge_lease(&base, &ack);
                        renewed = apply_lease(&l, tps, &mut ip, &mut server, &mut t1_at, &mut exp_at);
                    } else {
                        bound = false;
                        net_config(0, 0, 0, 0, 0, 0);
                        continue;
                    }
                }
                if !renewed {
                    // REBIND: broadcast mantendo o IP atual
                    let xid = new_xid(&ni.mac);
                    let n = build_pkt(&mut pbuf, 3, xid, 0, 0, ip, &ni.mac);
                    net_sendto(fd, &pbuf[..n], BROADCAST, 67);
                    if let Some((mt, ack)) = wait_reply(fd, xid, &[5, 6], 5000, tps, &mut rbuf) {
                        if mt == 5 {
                            let base = Lease { yiaddr: ip, ..Default::default() };
                            let l = merge_lease(&base, &ack);
                            renewed = apply_lease(&l, tps, &mut ip, &mut server, &mut t1_at, &mut exp_at);
                        }
                    }
                }
                if !renewed {
                    t1_at = ticks() + 15 * tps;
                }
                continue;
            }
            sleep_ms(500);
        }
    }
}
