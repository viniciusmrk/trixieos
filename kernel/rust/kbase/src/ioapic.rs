//! IOAPIC (porta de ioapic.c): Init depende de MADT, máscara
//! inicial e modo IOAPIC via IMCR.

use crate::serial;
use crate::vmm;
use core::arch::asm;

static mut IOAPIC: *mut u32 = core::ptr::null_mut();

fn ioapic_read(reg: u32) -> u32 {
    unsafe {
        IOAPIC.write_volatile(reg);
        IOAPIC.add(4).read_volatile()
    }
}

fn ioapic_write(reg: u32, val: u32) {
    unsafe {
        IOAPIC.write_volatile(reg);
        IOAPIC.add(4).write_volatile(val);
    }
}

#[no_mangle]
pub extern "C" fn ioapic_set_irq(irq: u8, vector: u8, lapic_id_dest: u8) {
    if unsafe { IOAPIC.is_null() } {
        return;
    }
    let low = vector as u32;
    let high = (lapic_id_dest as u32) << 24;
    ioapic_write(0x10 + irq as u32 * 2, low);
    ioapic_write(0x10 + irq as u32 * 2 + 1, high);
}

#[no_mangle]
pub extern "C" fn ioapic_init(addr: u32) {
    if addr == 0 {
        serial::swrite("[KLOG] IOAPIC: sem endereço\n\0".as_ptr());
        return;
    }
    vmm::vmm_map_page(addr as u64, addr as u64, vmm::FLAG_PRESENT | vmm::FLAG_WRITE);
    unsafe { IOAPIC = addr as *mut u32 };
    let ver = ioapic_read(0x01);
    let max_redir = (ver >> 16) & 0xFF;
    let mut i = 0u32;
    while i <= max_redir && i < 24 {
        ioapic_write(0x10 + i * 2, 1 << 16);
        ioapic_write(0x10 + i * 2 + 1, 0);
        i += 1;
    }
    unsafe {
        asm!("out dx, al", in("dx") 0x22u16, in("al") 0x70u8, options(nostack, preserves_flags));
        asm!("out dx, al", in("dx") 0x23u16, in("al") 0x01u8, options(nostack, preserves_flags));
    }
    serial::swrite(b"[KLOG] IOAPIC inicializado\n\0".as_ptr());
}
