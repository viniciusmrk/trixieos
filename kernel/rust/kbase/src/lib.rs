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

mod console;
mod font8x16;
mod heap;
mod kpanic;
mod kstring;
mod logapp;
mod pmm;
mod serial;
mod spinlock;
mod timer;
mod vmm;
