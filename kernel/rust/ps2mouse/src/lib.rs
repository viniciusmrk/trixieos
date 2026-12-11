//! Mouse PS/2 em Rust — estagio 1: decode de pacotes.
//!
//! Porta 1:1 do handler em `kernel/drivers/input/ps2mouse.c`:
//! sync pelo bit3 do primeiro byte, pacote de 3 bytes, overflow
//! (bits 6/7 do byte0) descarta delta, sign-extension de dx/dy
//! pelos bits 4/5, Y invertido, clamp na tela. A E/S de porta
//! (0x60/0x64), a sequencia de init do dispositivo e o wakeup
//! (`input_wake_all`) ficam no C, que chama `rs_ps2_feed` por
//! byte lido e acorda leitores quando o retorno e' 1.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

static mut READY: i32 = 0;
static mut MX: i32 = 400;
static mut MY: i32 = 300;
static mut MBTN: i32 = 0;
static mut PDX: i32 = 0;
static mut PDY: i32 = 0;
static mut PKT: [u8; 3] = [0; 3];
static mut CYCLE: u8 = 0;
static mut PKT_COUNT: u32 = 0;

#[no_mangle]
pub extern "C" fn rs_ps2_init_state() {
    unsafe {
        READY = 0;
        MX = 400;
        MY = 300;
        MBTN = 0;
        PDX = 0;
        PDY = 0;
        PKT = [0; 3];
        CYCLE = 0;
        PKT_COUNT = 0;
    }
}

#[no_mangle]
pub extern "C" fn rs_ps2_set_ready(v: i32) {
    unsafe { READY = v }
}

/// Alimenta um byte lido da porta 0x60.
/// Retorna: -1 sync (byte descartado no inicio), 0 incompleto,
/// 1 pacote completo valido (delta aplicado), 2 completo com
/// overflow (contado, delta descartado — igual ao C).
#[no_mangle]
pub extern "C" fn rs_ps2_feed(b: u8, scr_w: u32, scr_h: u32) -> i32 {
    unsafe {
        if CYCLE == 0 && (b & 0x08) == 0 {
            return -1;
        }
        PKT[CYCLE as usize] = b;
        CYCLE += 1;
        if CYCLE < 3 {
            return 0;
        }
        CYCLE = 0;
        PKT_COUNT = PKT_COUNT.wrapping_add(1);
        if PKT[0] & 0xC0 != 0 {
            return 2; // overflow X/Y: pacote invalido
        }
        MBTN = (PKT[0] & 0x07) as i32;
        let mut dx = PKT[1] as i32;
        let mut dy = PKT[2] as i32;
        if PKT[0] & 0x10 != 0 {
            dx |= !0xFFi32;
        }
        if PKT[0] & 0x20 != 0 {
            dy |= !0xFFi32;
        }
        PDX = PDX.wrapping_add(dx);
        PDY = PDY.wrapping_sub(dy);
        MX = MX.wrapping_add(dx);
        MY = MY.wrapping_sub(dy); // PS/2 Y e' invertido
        if MX < 0 {
            MX = 0;
        }
        if MY < 0 {
            MY = 0;
        }
        if scr_w != 0 && (MX as u32) >= scr_w {
            MX = scr_w as i32 - 1;
        }
        if scr_h != 0 && (MY as u32) >= scr_h {
            MY = scr_h as i32 - 1;
        }
        1
    }
}

#[no_mangle]
pub extern "C" fn rs_ps2_ready() -> i32 {
    unsafe { READY }
}
#[no_mangle]
pub extern "C" fn rs_ps2_x() -> i32 {
    unsafe { MX }
}
#[no_mangle]
pub extern "C" fn rs_ps2_y() -> i32 {
    unsafe { MY }
}
#[no_mangle]
pub extern "C" fn rs_ps2_btn() -> i32 {
    unsafe { MBTN }
}
#[no_mangle]
pub extern "C" fn rs_ps2_packet_count() -> u32 {
    unsafe { PKT_COUNT }
}

/// Copia os 3 bytes do ultimo pacote (log de evidencia do C).
#[no_mangle]
pub unsafe extern "C" fn rs_ps2_last_pkt(out: *mut u8) {
    if out.is_null() {
        return;
    }
    unsafe {
        for i in 0..3 {
            out.add(i).write(PKT[i]);
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn rs_ps2_get_delta(dx: *mut i32, dy: *mut i32) -> i32 {
    unsafe {
        let (ox, oy) = (PDX, PDY);
        PDX = 0;
        PDY = 0;
        if !dx.is_null() {
            dx.write(ox);
        }
        if !dy.is_null() {
            dy.write(oy);
        }
        if ox != 0 || oy != 0 {
            1
        } else {
            0
        }
    }
}
