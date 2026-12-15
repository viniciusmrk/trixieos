//! PIT 100 Hz + RTC CMOS (porta de timer.c): base de ticks para
//! o scheduler/syscalls e relógio de parede (RTC + uptime).

use crate::serial;
use core::arch::asm;
use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

static TICKS: AtomicU64 = AtomicU64::new(0);
static RTC_BASE_SEC: AtomicU32 = AtomicU32::new(0);

fn outb(port: u16, val: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") val, options(nostack, preserves_flags)) };
}

fn inb(port: u16) -> u8 {
    let mut v: u8 = 0;
    unsafe { asm!("in al, dx", in("dx") port, inout("al") v, options(nostack, preserves_flags)) };
    v
}

fn io_wait() {
    outb(0x80, 0);
}

fn cmos_rd(reg: u8) -> u8 {
    outb(0x70, reg | 0x80);
    io_wait();
    inb(0x71)
}

fn rtc_puthex(v: u32) {
    let hx = b"0123456789ABCDEF";
    let mut b = [0u8; 11];
    b[0] = b'0';
    b[1] = b'x';
    for i in (0..8).rev() {
        b[2 + (7 - i)] = hx[((v >> (i * 4)) & 15) as usize];
    }
    b[10] = 0;
    serial::swrite(b.as_ptr());
}

fn rtc_read_base() -> u32 {
    for _attempt in 0..10 {
        for _ in 0..100_000 {
            if cmos_rd(0x0A) & 0x80 == 0 {
                break;
            }
            unsafe { asm!("pause", options(nostack)) };
        }
        let ra = cmos_rd(0x0A);
        let s = cmos_rd(0x00);
        let m = cmos_rd(0x02);
        let h = cmos_rd(0x04);
        let rb = cmos_rd(0x0B);
        if cmos_rd(0x0A) & 0x80 != 0 {
            continue;
        }
        let binary = rb & 0x04 != 0;
        let h24 = rb & 0x02 != 0;
        let mut pm = false;
        let mut h = h;
        if !h24 {
            pm = h & 0x80 != 0;
            h &= 0x7F;
        }
        let conv = |x: u8| -> u32 {
            if binary {
                x as u32
            } else {
                ((x >> 4) * 10 + (x & 15)) as u32
            }
        };
        let sv = conv(s);
        let mv = conv(m);
        let mut hv = conv(h);
        if !h24 {
            if pm && hv < 12 {
                hv += 12;
            } else if !pm && hv == 12 {
                hv = 0;
            }
        }
        if hv > 23 || mv > 59 || sv > 59 {
            return 0;
        }
        serial::swrite(b"[KLOG] RTC raw A=\0".as_ptr());
        rtc_puthex(ra as u32);
        serial::swrite(b" B=\0".as_ptr());
        rtc_puthex(rb as u32);
        serial::swrite(b" s=\0".as_ptr());
        rtc_puthex(s as u32);
        serial::swrite(b" m=\0".as_ptr());
        rtc_puthex(m as u32);
        serial::swrite(b" h=\0".as_ptr());
        rtc_puthex(h as u32);
        serial::swrite(b"\n\0".as_ptr());
        return hv * 3600 + mv * 60 + sv;
    }
    0
}

fn rtc_put2(v: u32) {
    let b = [b'0' + ((v / 10) % 10) as u8, b'0' + (v % 10) as u8, 0];
    serial::swrite(b.as_ptr());
}

#[no_mangle]
pub extern "C" fn timer_init(hz_in: u32) {
    let hz = if hz_in == 0 { 100 } else { hz_in };
    let divisor = 1_193_182u32 / hz;
    outb(0x43, 0x36);
    outb(0x40, (divisor & 0xFF) as u8);
    outb(0x40, ((divisor >> 8) & 0xFF) as u8);
    TICKS.store(0, Ordering::Relaxed);
    let base = rtc_read_base();
    RTC_BASE_SEC.store(base, Ordering::Relaxed);
    serial::swrite(b"[KLOG] PIT inicializado\n\0".as_ptr());
    if base != 0 {
        serial::swrite(b"[KLOG] RTC: \0".as_ptr());
        rtc_put2(base / 3600);
        serial::swrite(b":\0".as_ptr());
        rtc_put2((base / 60) % 60);
        serial::swrite(b":\0".as_ptr());
        rtc_put2(base % 60);
        serial::swrite(b"\n\0".as_ptr());
    }
}

#[no_mangle]
pub extern "C" fn timer_tick() {
    TICKS.fetch_add(1, Ordering::Relaxed);
}

#[no_mangle]
pub extern "C" fn timer_get_ticks() -> u64 {
    TICKS.load(Ordering::Relaxed)
}

/// Relê o RTC depois que o PCI subiu (decode LPC/eSPI pode só
/// estabilizar mais tarde); ajusta pela uptime para não pular.
#[no_mangle]
pub extern "C" fn timer_rtc_resync() {
    let cand = rtc_read_base();
    if cand == 0 {
        return;
    }
    let up = (TICKS.load(Ordering::Relaxed) / 100) as u32;
    RTC_BASE_SEC.store(if cand > up { cand - up } else { cand }, Ordering::Relaxed);
    serial::swrite(b"[KLOG] RTC resync: \0".as_ptr());
    rtc_put2(cand / 3600);
    serial::swrite(b":\0".as_ptr());
    rtc_put2((cand / 60) % 60);
    serial::swrite(b":\0".as_ptr());
    rtc_put2(cand % 60);
    serial::swrite(b"\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn timer_wall_seconds() -> u32 {
    let up = (TICKS.load(Ordering::Relaxed) / 100) as u32;
    RTC_BASE_SEC.load(Ordering::Relaxed) + up
}

#[no_mangle]
pub extern "C" fn sleep_ms(ms: u32) {
    let wait_ticks = ((ms as u64) + 9) / 10;
    let target = TICKS.load(Ordering::Relaxed) + wait_ticks;
    let saved: u64;
    unsafe { asm!("pushfq; pop {s}", s = out(reg) saved, options(nostack)) };
    while TICKS.load(Ordering::Relaxed) < target {
        unsafe { asm!("sti; hlt; cli", options(nostack)) };
    }
    unsafe { asm!("push {s}; popfq", s = in(reg) saved, options(nostack)) };
}
