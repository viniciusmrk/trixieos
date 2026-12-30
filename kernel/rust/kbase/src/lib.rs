//! Primitivas-base do kernel em Rust (Fase 1 da migração 100% Rust):
//! os símbolos C históricos (memcpy, serial_write, kmalloc,
//! timer_get_ticks, panic, ...) passam a ser definidos aqui; os
//! headers C seguem como contrato de ABI até os chamadores virarem
//! Rust. Stubs de boot/interrupção/syscall continuam em asm.
#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic_handler(info: &PanicInfo) -> ! {
    // Delega ao bugcheck estruturado (kpanic.rs). Sem alloc/heap, sem
    // locks de console: a mensagem "file:line[: msg]" é montada em
    // buffer de stack. PanicInfo::message() dá Option<PanicMessage> e
    // as_str() só é Some quando o payload é &str puro (sem formatação);
    // expandir fmt::Arguments no caminho de panic exigiria a machinery
    // de fmt (e não há alloc), então panics formatados contribuem apenas
    // file/line. location() dá file (&'static str — ponteiro estável) e
    // line, replicados em p1 (ponteiro do file, para símbolos no
    // pós-mortem) e p2 (linha).
    let mut detail = crate::kpanic::LineBuf::new();
    let mut file_ptr = 0usize;
    let mut line = 0usize;

    if let Some(loc) = info.location() {
        file_ptr = loc.file().as_ptr() as usize;
        line = loc.line() as usize;
        detail.push_bytes(loc.file().as_bytes());
        detail.push(b':');
        detail.push_dec(line as u64);
        if let Some(m) = info.message().as_str() {
            detail.push_cstr(b": \0".as_ptr());
            detail.push_bytes(m.as_bytes());
        }
    } else if let Some(m) = info.message().as_str() {
        detail.push_bytes(m.as_bytes());
    }
    // Sem location nem mensagem &str: msg vazia e p1=p2=0 (documentado).

    crate::kpanic::bugcheck(
        crate::kpanic::BUGCHECK_RUST_PANIC,
        file_ptr,
        line,
        0,
        0,
        detail.as_ptr(),
    );
}

mod acpi;
mod app;
mod audio;
mod blk;
mod console;
mod driver;
mod elfexec;
mod txeexec;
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
