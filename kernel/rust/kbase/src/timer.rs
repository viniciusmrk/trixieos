//! PIT 100 Hz + RTC CMOS (porta de timer.c): base de ticks para
//! o scheduler/syscalls e relógio de parede (RTC + uptime).

use crate::serial;
use core::arch::asm;
use core::sync::atomic::{AtomicI32, AtomicU32, AtomicU64, Ordering};

static TICKS: AtomicU64 = AtomicU64::new(0);
static RTC_BASE_SEC: AtomicU32 = AtomicU32::new(0);
/// Epoca UNIX (UTC) no instante do boot (RTC + data).
static WALL_EPOCH_BASE: AtomicU64 = AtomicU64::new(0);
/// Offset do fuso para exibicao (padrao: Brasilia, UTC-3).
static TZ_OFF_SEC: AtomicI32 = AtomicI32::new(-3 * 3600);

fn cmos_wr(reg: u8, val: u8) {
    outb(0x70, reg | 0x80);
    io_wait();
    outb(0x71, val);
    io_wait();
}

/// Dias desde 1970-01-01 para (y,m,d) (algoritmo civil de Hinnant).
fn days_from_civil(y: i64, m: i64, d: i64) -> i64 {
    let y = if m <= 2 { y - 1 } else { y };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if m > 2 { m - 3 } else { m + 9 };
    let doy = (153 * mp + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146097 + doe - 719468
}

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

/// Le o RTC completo (data+hora) como epoca UNIX UTC.
fn rtc_read_epoch() -> u64 {
    for _attempt in 0..10 {
        for _ in 0..100_000 {
            if cmos_rd(0x0A) & 0x80 == 0 { break; }
            unsafe { asm!("pause", options(nostack)) };
        }
        let s = cmos_rd(0x00);
        let mi = cmos_rd(0x02);
        let h = cmos_rd(0x04);
        let d = cmos_rd(0x07);
        let mo = cmos_rd(0x08);
        let y = cmos_rd(0x09);
        let rb = cmos_rd(0x0B);
        if cmos_rd(0x0A) & 0x80 != 0 { continue; }
        let binary = rb & 0x04 != 0;
        let h24 = rb & 0x02 != 0;
        let mut hh = h;
        let mut pm = false;
        if !h24 {
            pm = hh & 0x80 != 0;
            hh &= 0x7F;
        }
        let conv = |x: u8| -> i64 {
            if binary { x as i64 } else { ((x >> 4) as i64) * 10 + (x & 15) as i64 }
        };
        let sv = conv(s);
        let miv = conv(mi);
        let mut hv = conv(hh);
        if !h24 {
            if pm && hv < 12 { hv += 12; } else if !pm && hv == 12 { hv = 0; }
        }
        let dv = conv(d);
        let mov = conv(mo);
        let mut yv = conv(y);
        if yv < 100 { yv += 2000; }
        if !(1..=12).contains(&mov) || !(1..=31).contains(&dv) || hv > 23 || miv > 59 || sv > 59 {
            return 0;
        }
        let days = days_from_civil(yv, mov, dv);
        if days < 0 { return 0; }
        return (days as u64) * 86400 + (hv as u64) * 3600 + (miv as u64) * 60 + sv as u64;
    }
    0
}

/// Grava data+hora no RTC (persiste entre boots).
fn rtc_write_epoch(epoch: u64) {
    let days = (epoch / 86400) as i64;
    let tod = epoch % 86400;
    let (y, m, d) = civil_from_days(days);
    let (hh, mi, ss) = (tod / 3600, (tod / 60) % 60, tod % 60);
    let rb = cmos_rd(0x0B);
    let binary = rb & 0x04 != 0;
    let h24 = rb & 0x02 != 0;
    let enc = |x: u64| -> u8 { if binary { x as u8 } else { (((x / 10) as u8) << 4) | ((x % 10) as u8) } };
    for _ in 0..100_000 {
        if cmos_rd(0x0A) & 0x80 == 0 { break; }
    }
    cmos_wr(0x0B, rb | 0x80);
    cmos_wr(0x00, enc(ss));
    cmos_wr(0x02, enc(mi));
    let mut hv = hh;
    if !h24 {
        let pm = hv >= 12;
        if hv > 12 { hv -= 12; }
        if hv == 0 { hv = 12; }
        let mut e = enc(hv);
        if pm { e |= 0x80; }
        cmos_wr(0x04, e);
    } else {
        cmos_wr(0x04, enc(hv));
    }
    cmos_wr(0x07, enc(d as u64));
    cmos_wr(0x08, enc(m as u64));
    cmos_wr(0x09, enc((y % 100) as u64));
    cmos_wr(0x0B, rb);
}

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
    // epoca completa (data+hora) para o relogio de parede ajustavel
    WALL_EPOCH_BASE.store(rtc_read_epoch(), Ordering::Relaxed);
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
    let ep = rtc_read_epoch();
    if ep != 0 {
        WALL_EPOCH_BASE.store(ep.saturating_sub(up as u64), Ordering::Relaxed);
    }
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
    let base = WALL_EPOCH_BASE.load(Ordering::Relaxed);
    if base == 0 {
        // RTC sem data valida: cai no relogio de hora do dia
        return RTC_BASE_SEC.load(Ordering::Relaxed) + up;
    }
    (base + up as u64) as u32 + TZ_OFF_SEC.load(Ordering::Relaxed) as u32
}

/// Ajusta o relogio: `utc` = epoca UNIX UTC. Persiste no RTC.
#[no_mangle]
pub extern "C" fn timer_set_epoch(utc: u64) {
    let up = TICKS.load(Ordering::Relaxed) / 100;
    WALL_EPOCH_BASE.store(utc.saturating_sub(up), Ordering::Relaxed);
    rtc_write_epoch(utc);
}

/// Fuso para exibicao (segundos a leste de UTC; Brasilia = -10800).
#[no_mangle]
pub extern "C" fn timer_set_tz(off: i32) {
    TZ_OFF_SEC.store(off, Ordering::Relaxed);
}
#[no_mangle]
pub extern "C" fn timer_get_tz() -> i32 {
    TZ_OFF_SEC.load(Ordering::Relaxed)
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
