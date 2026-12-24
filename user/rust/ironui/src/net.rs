//! Rede para apps: resolução DNS e sincronização de horário (SNTP).
//! Usa as syscalls de socket do kernel (110-116) e `NetInfo` (120).
//! Base para o Configurações (NTP pool.ntp.br) e futuros apps.

use crate::sc;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct SockAddr { pub ip: u32, pub port: u16, pub pad: u16 }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NetInfo {
    pub ip: u32, pub mask: u32, pub gw: u32, pub dns: u32,
    pub mac: [u8; 6], pub link: u8, pub drv: u8, pub dhcp: u8, pub rsv: u8,
    pub rx_pkts: u32, pub tx_pkts: u32, pub rx_bytes: u32, pub tx_bytes: u32,
    pub dns2: u32,
}

pub fn ip4(a: u8, b: u8, c: u8, d: u8) -> u32 {
    ((a as u32) << 24) | ((b as u32) << 16) | ((c as u32) << 8) | d as u32
}

pub fn ip_to_str(ip: u32, out: &mut [u8; 16]) -> usize {
    let parts = [(ip >> 24) & 0xFF, (ip >> 16) & 0xFF, (ip >> 8) & 0xFF, ip & 0xFF];
    let mut n = 0usize;
    for (k, &p) in parts.iter().enumerate() {
        if p >= 100 { out[n] = b'0' + (p / 100) as u8; n += 1; }
        if p >= 10 { out[n] = b'0' + ((p / 10) % 10) as u8; n += 1; }
        out[n] = b'0' + (p % 10) as u8; n += 1;
        if k < 3 { out[n] = b'.'; n += 1; }
    }
    n
}

pub fn parse_ipv4(s: &[u8]) -> Option<u32> {
    let mut ip: u32 = 0;
    let mut part: u32 = 0;
    let mut ndots = 0;
    let mut any = false;
    for &c in s {
        if c == b'.' {
            if !any { return None; }
            ip = (ip << 8) | (part & 0xFF);
            part = 0;
            any = false;
            ndots += 1;
        } else if c.is_ascii_digit() {
            part = part * 10 + (c - b'0') as u32;
            any = true;
        } else if c == 0 {
            break;
        } else {
            return None;
        }
    }
    if ndots == 3 && any { Some((ip << 8) | (part & 0xFF)) } else { None }
}

fn get16(b: &[u8], o: usize) -> u16 { ((b[o] as u16) << 8) | b[o + 1] as u16 }

/// Resolve um hostname via DNS do sistema (UDP/53). 0 = falhou.
pub unsafe fn dns_resolve(host: &[u8]) -> u32 {
    unsafe {
        if let Some(ip) = parse_ipv4(host) { return ip; }
        let mut hl = host.len();
        while hl > 0 && host[hl - 1] == 0 { hl -= 1; }
        let host = &host[..hl];
        let mut ni = NetInfo::default();
        // aguarda DHCP (corrida de boot) ate ~6s
        for _ in 0..30 {
            sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0);
            if ni.ip != 0 { break; }
            sc(17, 200, 0, 0, 0, 0, 0);
        }
        let dns = if ni.dns != 0 { ni.dns } else { ip4(10, 0, 2, 3) };
        let fd = sc(110, 2, 0, 0, 0, 0, 0);
        if fd < 0 { return 0; }
        let mut result = 0u32;
        for _try in 0..2 {
            let mut q = [0u8; 512];
            let qid = ((crate::sys_ticks() as u16) ^ 0xBEEF) as u16;
            q[0] = (qid >> 8) as u8; q[1] = qid as u8;
            q[2] = 1;
            q[5] = 1;
            let mut o = 12usize;
            let mut ok = true;
            for label in host.split(|&c| c == b'.') {
                if label.is_empty() || label.len() > 63 || o + 1 + label.len() > q.len() { ok = false; break; }
                q[o] = label.len() as u8; o += 1;
                for &c in label { q[o] = c; o += 1; }
            }
            if !ok { break; }
            q[o] = 0; o += 1;
            q[o + 1] = 1; q[o + 3] = 1;
            let qlen = o + 4;
            let addr = SockAddr { ip: dns, port: 53, pad: 0 };
            if sc(115, fd, q.as_ptr() as i64, qlen as i64, &addr as *const SockAddr as i64, 0, 0) < 0 { continue; }
            let mut resp = [0u8; 512];
            let mut from = SockAddr::default();
            let n = sc(116, fd, resp.as_mut_ptr() as i64, resp.len() as i64, &mut from as *mut SockAddr as i64, 3000, 0);
            if n < 16 { continue; }
            let resp = &resp[..n as usize];
            if get16(resp, 0) != qid || resp[2] & 0x80 == 0 { continue; }
            if from.ip != dns || from.port != 53 { continue; }
            let qd = get16(resp, 4) as usize;
            let an = get16(resp, 6) as usize;
            let mut p = 12usize;
            for _ in 0..qd {
                loop {
                    if p >= resp.len() { break; }
                    let l = resp[p] as usize;
                    if l & 0xC0 == 0xC0 { p += 2; break; }
                    if l == 0 { p += 1; break; }
                    p += 1 + l;
                }
                p += 4;
            }
            for _ in 0..an {
                loop {
                    if p >= resp.len() { break; }
                    let l = resp[p] as usize;
                    if l & 0xC0 == 0xC0 { p += 2; break; }
                    if l == 0 { p += 1; break; }
                    p += 1 + l;
                }
                if p + 10 > resp.len() { break; }
                let typ = get16(resp, p);
                let rdlen = get16(resp, p + 8) as usize;
                p += 10;
                if typ == 1 && rdlen == 4 && p + 4 <= resp.len() {
                    result = ((resp[p] as u32) << 24) | ((resp[p+1] as u32) << 16) | ((resp[p+2] as u32) << 8) | resp[p+3] as u32;
                    break;
                }
                p += rdlen;
            }
            if result != 0 { break; }
        }
        let _ = sc(119, fd, 0, 0, 0, 0, 0);
        result
    }
}

/// Sincroniza o horario via SNTP (RFC 4330) com `host` (ex.: pool.ntp.br).
/// Retorna a época UNIX UTC (segundos) ou 0 em falha.
pub unsafe fn ntp_sync(host: &[u8]) -> u64 {
    unsafe {
        let ip = dns_resolve(host);
        if ip == 0 { return 0; }
        let fd = sc(110, 2, 0, 0, 0, 0, 0);
        if fd < 0 { return 0; }
        let mut pkt = [0u8; 48];
        pkt[0] = 0x1B; // LI=0, VN=3, Mode=3 (client)
        let addr = SockAddr { ip, port: 123, pad: 0 };
        if sc(115, fd, pkt.as_ptr() as i64, 48, &addr as *const SockAddr as i64, 0, 0) < 0 {
            let _ = sc(119, fd, 0, 0, 0, 0, 0);
            return 0;
        }
        let mut resp = [0u8; 48];
        let mut from = SockAddr::default();
        let n = sc(116, fd, resp.as_mut_ptr() as i64, 48, &mut from as *mut SockAddr as i64, 3000, 0);
        let _ = sc(119, fd, 0, 0, 0, 0, 0);
        if n < 48 { return 0; }
        if from.ip != ip || from.port != 123 { return 0; }
        // stratum 0 = kiss-o'-death
        if resp[1] == 0 { return 0; }
        let secs = ((resp[40] as u32) << 24) | ((resp[41] as u32) << 16) | ((resp[42] as u32) << 8) | resp[43] as u32;
        const NTP_UNIX_DELTA: u32 = 2_208_988_800;
        if secs <= NTP_UNIX_DELTA { return 0; }
        (secs - NTP_UNIX_DELTA) as u64
    }
}
