//! Spinlock simples sobre u32 (mesma semântica do spinlock.h C:
//! test-and-set com pause, variantes irqsave via pushfq/popfq).

use core::arch::asm;

fn pause() {
    unsafe { asm!("pause", options(nostack)) }
}

fn tas(l: *mut u32) -> u32 {
    let mut v = 1u32;
    unsafe {
        asm!("xchg [{l}], {v:e}", v = inout(reg) v, l = in(reg) l, options(nostack));
    }
    v
}

fn untas(l: *mut u32) {
    let mut v = 0u32;
    unsafe {
        asm!("xchg [{l}], {v:e}", v = inout(reg) v, l = in(reg) l, options(nostack));
    }
}

fn flags_save() -> u64 {
    let f: u64;
    unsafe {
        asm!("pushfq; pop {f}", f = out(reg) f, options(nostack));
        asm!("cli", options(nostack));
    }
    f
}

pub(crate) fn irq_restore(f: u64) {
    flags_restore(f);
}

fn flags_restore(f: u64) {
    unsafe {
        asm!("push {f}; popfq", f = in(reg) f, options(nostack));
    }
}

#[no_mangle]
pub extern "C" fn spinlock_init(l: *mut u32) {
    unsafe { l.write_volatile(0) }
}

#[no_mangle]
pub extern "C" fn spinlock_acquire(l: *mut u32) {
    loop {
        if tas(l) == 0 {
            break;
        }
        while unsafe { l.read_volatile() } != 0 {
            pause();
        }
    }
}

#[no_mangle]
pub extern "C" fn spinlock_release(l: *mut u32) {
    untas(l);
}

#[no_mangle]
pub extern "C" fn spinlock_acquire_irqsave(l: *mut u32) -> u64 {
    let f = flags_save();
    loop {
        if tas(l) == 0 {
            break;
        }
        while unsafe { l.read_volatile() } != 0 {
            pause();
        }
    }
    f
}

#[no_mangle]
pub extern "C" fn spinlock_release_irqrestore(l: *mut u32, f: u64) {
    untas(l);
    flags_restore(f);
}

/* Try-acquire (irqsave): 1 se pegou, 0 se ocupado (contexto de IRQ
 * nunca gira esperando lock cujo dono pode estar preemptado). */
#[no_mangle]
pub extern "C" fn spinlock_try_acquire_irqsave(l: *mut u32, out_f: *mut u64) -> i32 {
    let f = flags_save();
    if tas(l) != 0 {
        flags_restore(f);
        return 0;
    }
    unsafe { out_f.write(f) };
    1
}
