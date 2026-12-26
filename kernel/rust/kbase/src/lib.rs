//! Primitivas-base do kernel em Rust (Fase 1 da migração 100% Rust):
//! os símbolos C históricos (memcpy, serial_write, kmalloc,
//! timer_get_ticks, panic, ...) passam a ser definidos aqui; os
//! headers C seguem como contrato de ABI até os chamadores virarem
//! Rust. Stubs de boot/interrupção/syscall continuam em asm.
#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic_handler(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("cli; hlt", options(nostack)) }
    }
}

mod acpi;
mod app;
mod audio;
mod blk;
mod console;
mod driver;
mod elfexec;
mod ext2;
mod font8x16;
mod gdt;
mod heap;
mod idt;
mod igpu_shim;
mod initramfs;
mod ioapic;
mod kmain;
mod kpanic;
mod kstring;
mod lapic;
mod logapp;
mod module;
mod net;
mod net_shim;
mod pci;
mod pic;
mod pmm;
mod sched;
mod serial;
mod smp;
mod spinlock;
mod syscall;
mod timer;
mod vmm;
