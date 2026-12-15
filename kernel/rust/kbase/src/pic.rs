//! PIC 8259 (porta de pic.c): remap para vetores 32/40 e EOI.

use core::arch::asm;

const PIC1_CMD: u16 = 0x20;
const PIC1_DATA: u16 = 0x21;
const PIC2_CMD: u16 = 0xA0;
const PIC2_DATA: u16 = 0xA1;
const PIC_EOI: u8 = 0x20;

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

#[no_mangle]
pub extern "C" fn pic_remap() {
    let a1 = inb(PIC1_DATA);
    let a2 = inb(PIC2_DATA);
    outb(PIC1_CMD, 0x11);
    io_wait();
    outb(PIC2_CMD, 0x11);
    io_wait();
    outb(PIC1_DATA, 0x20);
    io_wait();
    outb(PIC2_DATA, 0x28);
    io_wait();
    outb(PIC1_DATA, 0x04);
    io_wait();
    outb(PIC2_DATA, 0x02);
    io_wait();
    outb(PIC1_DATA, 0x01);
    io_wait();
    outb(PIC2_DATA, 0x01);
    io_wait();
    outb(PIC1_DATA, a1);
    outb(PIC2_DATA, a2);
}

#[no_mangle]
pub extern "C" fn pic_send_eoi(irq: u8) {
    if irq >= 8 {
        outb(PIC2_CMD, PIC_EOI);
    }
    outb(PIC1_CMD, PIC_EOI);
}
