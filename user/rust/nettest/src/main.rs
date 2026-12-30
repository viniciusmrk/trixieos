//! nettest: bateria do servico TCP/IP do kernel (syscalls 110-121).
//! Roda 1x/boot (spawn do kmain), veredito no serial/boot.log:
//!   info -> DHCP/estatico -> ping gateway -> UDP echo -> TCP echo
//! Echo UDP/TCP espera um servidor em 10.0.2.2:7777 (no QEMU user,
//! o host); sem servidor = skip honesto, nao reprova a pilha.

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
            in("rdi") a1, in("rsi") a2, in("rdx") a3,
            in("r10") a4, in("r8") a5, in("r9") a6,
            out("rcx") _, out("r11") _,
            options(nostack),
        );
    }
    ret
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
    fn hex2(&mut self, v: u8) {
        let hex = b"0123456789abcdef";
        self.buf[self.n] = hex[(v >> 4) as usize];
        self.n += 1;
        self.buf[self.n] = hex[(v & 0xF) as usize];
        self.n += 1;
    }
    fn ip(&mut self, ip: u32) {
        self.dec((ip >> 24) as u64);
        self.s(b".");
        self.dec(((ip >> 16) & 0xFF) as u64);
        self.s(b".");
        self.dec(((ip >> 8) & 0xFF) as u64);
        self.s(b".");
        self.dec((ip & 0xFF) as u64);
    }
    fn emit(&mut self) {
        self.buf[self.n] = b'\n';
        self.n += 1;
        unsafe { sys_write(&self.buf[..self.n]) };
        self.n = 0;
    }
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
const SOCK_STREAM: i64 = 1;
const SOCK_DGRAM: i64 = 2;

unsafe fn net_info() -> NetInfo {
    let mut ni = NetInfo::default();
    unsafe { sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0) };
    ni
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut fail = false;
        let mut ni = net_info();
        // espera IP (DHCP na thread de servico)
        let mut waited = 0;
        while ni.ip == 0 && waited < 80 && ni.drv != 0 {
            slp(100);
            waited += 1;
            ni = net_info();
        }
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] NETTEST drv=");
            ln.dec(ni.drv as u64);
            ln.s(b" link=");
            ln.dec(ni.link as u64);
            ln.s(b" dhcp=");
            ln.dec(ni.dhcp as u64);
            ln.s(b" ip=");
            ln.ip(ni.ip);
            ln.s(b" gw=");
            ln.ip(ni.gw);
            ln.s(b" mac=");
            for i in 0..6 {
                if i > 0 {
                    ln.s(b":");
                }
                ln.hex2(ni.mac[i]);
            }
            ln.emit();
        }
        if ni.drv == 0 {
            sys_write(b"[KLOG] NETTEST RESULTADO FAIL (sem NIC .drv)\n");
            sys_exit();
        }
        if ni.ip == 0 {
            fail = true;
        }

        // ping no gateway (ICMP echo 121) — informativo: slirp pode
        // nao responder ICMP ao gateway; reprova so' se ping E ecos falharem.
        let rtt = if ni.gw != 0 {
            sc(121, ni.gw as i64, 3000, 0, 0, 0, 0)
        } else {
            -1
        };
        let mut ping_ok = rtt >= 0;
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] NETTEST ping=");
            if ping_ok {
                ln.s(b"ok rttms=");
                ln.dec(rtt as u64);
            } else {
                ln.s(b"fail");
            }
            ln.emit();
        }
        let mut echo_ok = false;

        let host = ip4(10, 0, 2, 2);
        let echo_addr = SockAddr { ip: host, port: 7777, pad: 0 };

        // UDP echo (dgram, skip sem servidor)
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] NETTEST udp=");
            let fd = sc(110, SOCK_DGRAM, 0, 0, 0, 0, 0);
            let mut ok = false;
            if fd >= 0 {
                let msg = b"NETTEST-UDP\n";
                if sc(115, fd, msg.as_ptr() as i64, msg.len() as i64, &echo_addr as *const SockAddr as i64, 0, 0) >= 0 {
                    let mut buf = [0u8; 64];
                    let mut from = SockAddr { ip: 0, port: 0, pad: 0 };
                    let n = sc(116, fd, buf.as_mut_ptr() as i64, buf.len() as i64, &mut from as *mut SockAddr as i64, 3000, 0);
                    ok = n == msg.len() as i64 && &buf[..n as usize] == msg;
                }
                let _ = sc(119, fd, 0, 0, 0, 0, 0);
            }
            if ok { echo_ok = true; }
            ln.s(if ok { b"ok" } else { b"skip" });
            ln.emit();
        }

        // TCP echo (stream, skip sem servidor/connect)
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] NETTEST tcp=");
            let fd = sc(110, SOCK_STREAM, 0, 0, 0, 0, 0);
            let mut ok = false;
            let mut conn = false;
            if fd >= 0 {
                conn = sc(112, fd, &echo_addr as *const SockAddr as i64, 4000, 0, 0, 0) == 0;
                if conn {
                    let msg = b"NETTEST-TCP\n";
                    if sc(113, fd, msg.as_ptr() as i64, msg.len() as i64, 0, 0, 0) >= 0 {
                        let mut buf = [0u8; 64];
                        let n = sc(114, fd, buf.as_mut_ptr() as i64, buf.len() as i64, 4000, 0, 0);
                        ok = n == msg.len() as i64 && &buf[..n as usize] == msg;
                    }
                }
                let _ = sc(119, fd, 0, 0, 0, 0, 0);
            }
            if ok {
                echo_ok = true;
                ln.s(b"ok");
            } else if conn {
                ln.s(b"fail");
                fail = true;
            } else {
                ln.s(b"skip");
            }
            ln.emit();
        }

        if !ping_ok && !echo_ok {
            fail = true;
        }
        // contadores finais
        let ni2 = net_info();
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] NETTEST counters rx=");
            ln.dec(ni2.rx_pkts as u64);
            ln.s(b" tx=");
            ln.dec(ni2.tx_pkts as u64);
            ln.s(b" rxb=");
            ln.dec(ni2.rx_bytes as u64);
            ln.s(b" txb=");
            ln.dec(ni2.tx_bytes as u64);
            ln.emit();
        }
        if fail {
            sys_write(b"[KLOG] NETTEST RESULTADO FAIL\n");
        } else {
            sys_write(b"[KLOG] NETTEST RESULTADO PASS\n");
        }
        sys_exit();
    }
}
