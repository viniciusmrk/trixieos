//! Teclado PS/2 em Rust — decode de scancodes + ring buffer.
//!
//! Porta 1:1 de `keyboard_handle_irq`/`buf_push` de
//! `kernel/drivers/input/keyboard.c`: tabelas set-1 (normal e
//! shift), shift/caps/ctrl, prefixo E0 com teclas especiais
//! (0x80..0x88), ring de 256 (255 uteis). A E/S de porta, a
//! espera do controlador, o lock e a waitqueue seguem no C,
//! que chama `rs_kbd_feed` por byte lido e acorda leitores
//! quando o retorno e' 1 (caractere enfileirado).
//!
//! Concorrencia: o chamador serializa com o kbd_lock do C
//! (IRQ com lock, getters com lock) — esta crate nao assume
//! concorrencia propria, igual ao estado estatico do C.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

const KBD_BUF_SIZE: usize = 256;

const SC_RAW: [u8; 59] = [
    0, 27, b'1', b'2', b'3', b'4', b'5', b'6', b'7', b'8', b'9', b'0', b'-', b'=', 8,
    b'\t', b'q', b'w', b'e', b'r', b't', b'y', b'u', b'i', b'o', b'p', b'[', b']', b'\n', 0,
    b'a', b's', b'd', b'f', b'g', b'h', b'j', b'k', b'l', b';', b'\'', b'`', 0, b'\\',
    b'z', b'x', b'c', b'v', b'b', b'n', b'm', b',', b'.', b'/', 0, b'*', 0, b' ', 0,
];
const SC_SHIFT_RAW: [u8; 59] = [
    0, 27, b'!', b'@', b'#', b'$', b'%', b'^', b'&', b'*', b'(', b')', b'_', b'+', 8,
    b'\t', b'Q', b'W', b'E', b'R', b'T', b'Y', b'U', b'I', b'O', b'P', b'{', b'}', b'\n', 0,
    b'A', b'S', b'D', b'F', b'G', b'H', b'J', b'K', b'L', b':', b'"', b'~', 0, b'|',
    b'Z', b'X', b'C', b'V', b'B', b'N', b'M', b'<', b'>', b'?', 0, b'*', 0, b' ', 0,
];

const fn pad58(raw: [u8; 59]) -> [u8; 128] {
    let mut a = [0u8; 128];
    let mut i = 0;
    while i < 59 {
        a[i] = raw[i];
        i += 1;
    }
    a
}
static SC_ASCII: [u8; 128] = pad58(SC_RAW);
static SC_SHIFT: [u8; 128] = pad58(SC_SHIFT_RAW);

static mut BUF: [u8; KBD_BUF_SIZE] = [0; KBD_BUF_SIZE];
static mut HEAD: u32 = 0;
static mut TAIL: u32 = 0;
static mut SHIFT_ON: bool = false;
static mut CAPS_ON: bool = false;
static mut CTRL_ON: bool = false;
static mut E0_PREFIX: bool = false;

#[no_mangle]
pub extern "C" fn rs_kbd_init_state() {
    unsafe {
        HEAD = 0;
        TAIL = 0;
        SHIFT_ON = false;
        CAPS_ON = false;
        CTRL_ON = false;
        E0_PREFIX = false;
    }
}

fn buf_push(c: u8) -> bool {
    unsafe {
        let next = (HEAD + 1) % KBD_BUF_SIZE as u32;
        if next != TAIL {
            BUF[HEAD as usize] = c;
            HEAD = next;
            return true;
        }
        false
    }
}

/// Alimenta um scancode lido da porta 0x60.
/// Retorna 1 se um caractere entrou no ring (acordar leitores).
#[no_mangle]
pub extern "C" fn rs_kbd_feed(sc0: u8) -> i32 {
    unsafe {
        if sc0 == 0xE0 {
            E0_PREFIX = true;
            return 0;
        }
        let release = sc0 & 0x80 != 0;
        let sc = sc0 & 0x7F;
        let e0 = E0_PREFIX;
        E0_PREFIX = false;
        if sc == 0x2A || sc == 0x36 {
            SHIFT_ON = !release;
            return 0;
        }
        if sc == 0x1D {
            CTRL_ON = !release;
            return 0;
        }
        if release {
            return 0;
        }
        if sc == 0x3A {
            CAPS_ON = !CAPS_ON;
            return 0;
        }
        if e0 {
            let k: u8 = match sc {
                0x48 => 0x80,
                0x50 => 0x81,
                0x4B => 0x82,
                0x4D => 0x83,
                0x47 => 0x84,
                0x4F => 0x85,
                0x49 => 0x86,
                0x51 => 0x87,
                0x53 => 0x88,
                _ => 0,
            };
            if k != 0 && buf_push(k) {
                return 1;
            }
            return 0;
        }
        if sc >= 128 {
            return 0;
        }
        let mut c = if SHIFT_ON { SC_SHIFT[sc as usize] } else { SC_ASCII[sc as usize] };
        if c >= b'a' && c <= b'z' && CAPS_ON {
            c = c - b'a' + b'A';
        } else if c >= b'A' && c <= b'Z' && CAPS_ON && !SHIFT_ON {
            c = c - b'A' + b'a';
        }
        if CTRL_ON && c >= b'a' && c <= b'z' {
            c = c - b'a' + 1;
        }
        if CTRL_ON && c >= b'A' && c <= b'Z' {
            c = c - b'A' + 1;
        }
        if c != 0 && buf_push(c) {
            return 1;
        }
        0
    }
}

/// Injecao externa (keyboard_push do C). 1 se enfileirou.
#[no_mangle]
pub extern "C" fn rs_kbd_push(c: u8) -> i32 {
    if c != 0 && buf_push(c) {
        1
    } else {
        0
    }
}

/// Proximo caractere sem consumir; -1 se vazio. Caller sob lock.
#[no_mangle]
pub extern "C" fn rs_kbd_peek() -> i32 {
    unsafe {
        if HEAD == TAIL {
            -1
        } else {
            BUF[TAIL as usize] as i32
        }
    }
}

/// Consome e devolve o proximo caractere; -1 se vazio. Caller sob lock.
#[no_mangle]
pub extern "C" fn rs_kbd_pop() -> i32 {
    unsafe {
        if HEAD == TAIL {
            return -1;
        }
        let c = BUF[TAIL as usize];
        TAIL = (TAIL + 1) % KBD_BUF_SIZE as u32;
        c as i32
    }
}

// ---------------- driver completo (init + IRQ + getchar) ----------------

extern "C" {
    fn serial_write(s: *const u8);
    fn usb_poll();
    fn sched_current_id() -> i32;
    fn sched_sleep_ms(ms: u32);
    fn waitqueue_init(wq: *mut u8);
    fn waitqueue_add(wq: *mut u8, id: i32);
    fn waitqueue_remove(wq: *mut u8, id: i32);
    fn waitqueue_wake_one(wq: *mut u8);
    fn waitqueue_wake_all(wq: *mut u8);
}

static KBD_LOCK: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
// waitqueue_t do C (72 bytes) como armazenamento opaco: o layout
// pertence ao sched.c; so passamos o ponteiro de volta.
static mut KBD_WQ: [u32; 18] = [0; 18];

fn wq_ptr() -> *mut u8 {
    unsafe { core::ptr::addr_of_mut!(KBD_WQ) as *mut u8 }
}
fn lock_acquire() {
    use core::sync::atomic::Ordering;
    loop {
        if KBD_LOCK
            .compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed)
            .is_ok()
        {
            return;
        }
        while KBD_LOCK.load(Ordering::Relaxed) != 0 {
            unsafe { core::arch::asm!("pause") };
        }
    }
}
fn lock_release() {
    KBD_LOCK.store(0, core::sync::atomic::Ordering::Release);
}
fn irq_save() -> u64 {
    let f: u64;
    unsafe { core::arch::asm!("pushfq; pop {}", out(reg) f, options(nomem, nostack)) };
    unsafe { core::arch::asm!("cli", options(nomem, nostack)) };
    f
}
fn irq_restore(f: u64) {
    unsafe { core::arch::asm!("push {}; popfq", in(reg) f, options(nomem, nostack)) };
}
#[inline]
fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe { core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack)) }
    v
}
#[inline]
fn outb(port: u16, val: u8) {
    unsafe { core::arch::asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack)) }
}
fn ps2_wait_w() -> i32 {
    for _ in 0..100000 {
        if inb(0x64) & 2 == 0 {
            return 0;
        }
    }
    -1
}
fn ps2_wait_r() -> i32 {
    for _ in 0..100000 {
        if inb(0x64) & 1 != 0 {
            return 0;
        }
    }
    -1
}

#[no_mangle]
pub extern "C" fn keyboard_init() {
    rs_kbd_init_state();
    KBD_LOCK.store(0, core::sync::atomic::Ordering::Release);
    unsafe { waitqueue_init(wq_ptr()) };
    // basic i8042 init (mesma sequencia do C)
    ps2_wait_w();
    outb(0x64, 0xAD); // disable keyboard
    ps2_wait_w();
    outb(0x64, 0xA7); // disable aux
    while inb(0x64) & 1 != 0 {
        inb(0x60);
    }
    ps2_wait_w();
    outb(0x64, 0x20);
    if ps2_wait_r() == 0 {
        let mut cfg = inb(0x60);
        cfg |= 1; // keyboard interrupt enable
        cfg &= !(1u8 << 4); // enable keyboard clock
        cfg |= 1u8 << 6; // scancode translation
        ps2_wait_w();
        outb(0x64, 0x60);
        ps2_wait_w();
        outb(0x60, cfg);
    }
    ps2_wait_w();
    outb(0x64, 0xAE); // enable keyboard
    unsafe { serial_write(b"[KLOG] Teclado PS/2 inicializado\n\0".as_ptr()) };
}

#[no_mangle]
pub extern "C" fn keyboard_handle_irq() {
    let st = inb(0x64);
    if st & 0x01 == 0 {
        return;
    }
    if st & 0x20 != 0 {
        return; // AUX/mouse data, leave for IRQ12 handler
    }
    let sc = inb(0x60);
    let f = irq_save();
    lock_acquire();
    let queued = rs_kbd_feed(sc);
    lock_release();
    irq_restore(f);
    if queued == 1 {
        unsafe { waitqueue_wake_one(wq_ptr()) };
    }
}

#[no_mangle]
pub extern "C" fn keyboard_push(c: u8) {
    if c == 0 {
        return;
    }
    let f = irq_save();
    lock_acquire();
    let queued = rs_kbd_push(c);
    lock_release();
    irq_restore(f);
    if queued == 1 {
        unsafe { waitqueue_wake_one(wq_ptr()) };
    }
}

#[no_mangle]
pub extern "C" fn input_wake_all() {
    unsafe { waitqueue_wake_all(wq_ptr()) };
}
#[no_mangle]
pub extern "C" fn input_waitqueue_add(id: i32) {
    unsafe { waitqueue_add(wq_ptr(), id) };
}
#[no_mangle]
pub extern "C" fn input_waitqueue_remove(id: i32) {
    unsafe { waitqueue_remove(wq_ptr(), id) };
}

#[no_mangle]
pub extern "C" fn keyboard_try_getchar() -> i32 {
    let f = irq_save();
    lock_acquire();
    let c = rs_kbd_pop();
    lock_release();
    irq_restore(f);
    c
}

#[no_mangle]
pub extern "C" fn keyboard_getchar() -> i32 {
    let id = unsafe { sched_current_id() };
    loop {
        unsafe { usb_poll() };
        let f = irq_save();
        lock_acquire();
        if rs_kbd_peek() >= 0 {
            let c = rs_kbd_pop();
            lock_release();
            irq_restore(f);
            unsafe { waitqueue_remove(wq_ptr(), id) };
            return c;
        }
        lock_release();
        irq_restore(f);
        // enqueue then recheck to avoid lost wakeup
        unsafe { waitqueue_add(wq_ptr(), id) };
        unsafe { usb_poll() };
        let f2 = irq_save();
        lock_acquire();
        let has = rs_kbd_peek() >= 0;
        lock_release();
        irq_restore(f2);
        if has {
            unsafe { waitqueue_remove(wq_ptr(), id) };
            continue;
        }
        unsafe { sched_sleep_ms(10) };
    }
}
