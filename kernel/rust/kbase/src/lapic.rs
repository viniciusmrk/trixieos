//! Intel LAPIC (porta de lapic.c): init, EOI, timer calibrado
//! pelo PIT e IPIs (INIT/SIPI/fixed).

use crate::serial;
use crate::timer;
use crate::vmm;
use core::arch::asm;

const LAPIC_ID: u32 = 0x20;
const LAPIC_EOI: u32 = 0xB0;
const LAPIC_SVR: u32 = 0xF0;
const LAPIC_TPR: u32 = 0x80;
const LAPIC_LVT_TIMER: u32 = 0x320;
const LAPIC_TIMER_INIT: u32 = 0x380;
const LAPIC_TIMER_CUR: u32 = 0x390;
const LAPIC_TIMER_DIV: u32 = 0x3E0;
const LAPIC_ICR_LOW: u32 = 0x300;
const LAPIC_ICR_HIGH: u32 = 0x310;

static mut LAPIC: *mut u32 = core::ptr::null_mut();
static mut LAPIC_TICKS_PER_10MS: u32 = 0;

/// 1 após lapic_timer_start (só o LAPIC incrementa ticks).
#[no_mangle]
pub static mut g_lapic_tick_source: i32 = 0;

fn lapic_read(reg: u32) -> u32 {
    unsafe { LAPIC.add((reg / 4) as usize).read_volatile() }
}

fn lapic_write(reg: u32, val: u32) {
    unsafe {
        LAPIC.add((reg / 4) as usize).write_volatile(val);
        let _ = LAPIC.add((LAPIC_ID / 4) as usize).read_volatile();
    }
}

#[no_mangle]
pub extern "C" fn lapic_init(addr: u32) {
    if addr == 0 {
        serial::swrite("[KLOG] LAPIC: sem endereço\n\0".as_ptr());
        return;
    }
    vmm::vmm_map_page(addr as u64, addr as u64, vmm::FLAG_PRESENT | vmm::FLAG_WRITE);
    unsafe { LAPIC = addr as *mut u32 };
    lapic_write(LAPIC_TPR, 0);
    lapic_write(LAPIC_SVR, 0x1FF);
    serial::swrite(b"[KLOG] LAPIC inicializado\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn lapic_eoi() {
    if !unsafe { LAPIC.is_null() } {
        lapic_write(LAPIC_EOI, 0);
    }
}

#[no_mangle]
pub extern "C" fn lapic_id() -> u32 {
    if unsafe { LAPIC.is_null() } {
        0
    } else {
        lapic_read(LAPIC_ID) >> 24
    }
}

#[no_mangle]
pub extern "C" fn lapic_timer_calibrate() -> u32 {
    if unsafe { LAPIC.is_null() } {
        return 0;
    }
    lapic_write(LAPIC_TIMER_DIV, 0x3);
    lapic_write(LAPIC_LVT_TIMER, 1 << 16);
    lapic_write(LAPIC_TIMER_INIT, 0xFFFF_FFFF);
    timer::sleep_ms(200);
    let elapsed = 0xFFFF_FFFFu32 - lapic_read(LAPIC_TIMER_CUR);
    lapic_write(LAPIC_LVT_TIMER, 1 << 16);
    unsafe { LAPIC_TICKS_PER_10MS = elapsed / 20 };
    serial::swrite(b"[KLOG] LAPIC timer calibrado\n\0".as_ptr());
    elapsed
}

#[no_mangle]
pub extern "C" fn lapic_timer_start(hz: u32, vector: u8) {
    if unsafe { LAPIC.is_null() || LAPIC_TICKS_PER_10MS == 0 } || hz == 0 {
        return;
    }
    unsafe { g_lapic_tick_source = 1 };
    let ticks_per_sec = unsafe { LAPIC_TICKS_PER_10MS } * 100;
    let mut init = ticks_per_sec / hz;
    if init == 0 {
        init = 1;
    }
    lapic_write(LAPIC_TIMER_DIV, 0x3);
    lapic_write(LAPIC_LVT_TIMER, vector as u32 | (1 << 17));
    lapic_write(LAPIC_TIMER_INIT, init);
    serial::swrite("[KLOG] LAPIC timer periódico iniciado\n\0".as_ptr());
}

fn lapic_wait_ipi() {
    while lapic_read(LAPIC_ICR_LOW) & (1 << 12) != 0 {
        unsafe { asm!("pause", options(nostack)) };
    }
}

#[no_mangle]
pub extern "C" fn lapic_send_init(apic_id: u8) {
    if unsafe { LAPIC.is_null() } {
        return;
    }
    lapic_write(LAPIC_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(LAPIC_ICR_LOW, 0x0000_C500);
    lapic_wait_ipi();
    lapic_write(LAPIC_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(LAPIC_ICR_LOW, 0x0000_8500);
    lapic_wait_ipi();
}

#[no_mangle]
pub extern "C" fn lapic_send_sipi(apic_id: u8, vector: u8) {
    if unsafe { LAPIC.is_null() } {
        return;
    }
    lapic_write(LAPIC_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(LAPIC_ICR_LOW, 0x0000_0600 | vector as u32);
    lapic_wait_ipi();
}

#[no_mangle]
pub extern "C" fn lapic_send_ipi(apic_id: u8, vector: u8) {
    if unsafe { LAPIC.is_null() } {
        return;
    }
    lapic_write(LAPIC_ICR_HIGH, (apic_id as u32) << 24);
    lapic_write(LAPIC_ICR_LOW, 0x0000_4000 | vector as u32);
    lapic_wait_ipi();
}
