//! klog/panic do kernel (porta de panic.c): serial + console fb
//! + fallback VGA texto 0xB8000 para diagnóstico bem cedo.

use crate::console;
use crate::serial;
use core::arch::asm;

static mut VGA_ROW: u32 = 0;
static mut VGA_COL: u32 = 0;

unsafe fn vga_putc(c: u8) {
    if c == b'\n' {
        VGA_COL = 0;
        VGA_ROW += 1;
        if VGA_ROW >= 25 {
            VGA_ROW = 0;
        }
        return;
    }
    let vga = 0xB8000 as *mut u16;
    let idx = (VGA_ROW * 80 + VGA_COL) as usize;
    vga.add(idx).write_volatile((c as u16) | (0x0Fu16 << 8));
    VGA_COL += 1;
    if VGA_COL >= 80 {
        VGA_COL = 0;
        VGA_ROW += 1;
        if VGA_ROW >= 25 {
            VGA_ROW = 0;
        }
    }
}

fn klog_level(lvl: *const u8, msg: *const u8) {
    serial::swrite(lvl);
    serial::swrite(b" \0".as_ptr());
    serial::swrite(msg);
    serial::swrite(b"\n\0".as_ptr());
    console::write_cstr(lvl);
    console::write_cstr(b" \0".as_ptr());
    console::write_cstr(msg);
    console::write_cstr(b"\n\0".as_ptr());
    unsafe {
        let mut p = lvl;
        loop {
            let c = p.read();
            if c == 0 {
                break;
            }
            vga_putc(c);
            p = p.add(1);
        }
        vga_putc(b' ');
        let mut p = msg;
        loop {
            let c = p.read();
            if c == 0 {
                break;
            }
            vga_putc(c);
            p = p.add(1);
        }
        vga_putc(b'\n');
    }
}

#[no_mangle]
pub extern "C" fn klog(msg: *const u8) {
    klog_level(b"[KLOG]\0".as_ptr(), msg);
}

#[no_mangle]
pub extern "C" fn klog_info(msg: *const u8) {
    klog_level(b"[INFO]\0".as_ptr(), msg);
}

#[no_mangle]
pub extern "C" fn klog_warn(msg: *const u8) {
    klog_level(b"[WARN]\0".as_ptr(), msg);
}

#[no_mangle]
pub extern "C" fn klog_err(msg: *const u8) {
    klog_level(b"[ERR ]\0".as_ptr(), msg);
}

fn serial_dec(v_in: i32) {
    let mut v = v_in;
    if v == 0 {
        serial::write_char(b'0');
        return;
    }
    if v < 0 {
        serial::write_char(b'-');
        v = -v;
    }
    let mut buf = [0u8; 16];
    let mut i = 0usize;
    while v > 0 {
        buf[i] = b'0' + (v % 10) as u8;
        i += 1;
        v /= 10;
    }
    while i > 0 {
        i -= 1;
        serial::write_char(buf[i]);
    }
}

fn halt_forever() -> ! {
    loop {
        unsafe { asm!("cli; hlt", options(nostack)) };
    }
}

#[no_mangle]
pub extern "C" fn panic(msg: *const u8) -> ! {
    serial::write_nolock_cstr(b"[PANIC] \0".as_ptr());
    serial::write_nolock_cstr(msg);
    serial::write_nolock_cstr(b"\n\0".as_ptr());
    console::write_cstr(b"[PANIC] \0".as_ptr());
    console::write_cstr(msg);
    console::write_cstr(b"\n\0".as_ptr());
    halt_forever();
}

#[no_mangle]
pub extern "C" fn panic_assert(expr: *const u8, file: *const u8, line: i32) -> ! {
    serial::write_nolock_cstr(b"[PANIC] ASSERT: \0".as_ptr());
    serial::write_nolock_cstr(expr);
    serial::write_nolock_cstr(b" at \0".as_ptr());
    serial::write_nolock_cstr(file);
    serial::write_nolock_cstr(b":\0".as_ptr());
    serial_dec(line);
    serial::write_nolock_cstr(b"\n\0".as_ptr());
    console::write_cstr(b"[PANIC] ASSERT: \0".as_ptr());
    console::write_cstr(expr);
    console::write_cstr(b"\n\0".as_ptr());
    halt_forever();
}
