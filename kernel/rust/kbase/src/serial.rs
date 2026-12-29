//! Serial COM1 + buffer de bootlog (porta de serial.c): toda
//! saída de log do kernel passa por aqui; o buffer em RAM é
//! drenado para /var/log/boot.log pelo logsvc (userspace).

use core::arch::asm;

const COM1: u16 = 0x3F8;
const BOOTLOG_MAX: usize = 128 * 1024;

static mut SERIAL_LOCK: u32 = 0;
static mut BOOTLOG: [u8; BOOTLOG_MAX] = [0; BOOTLOG_MAX];
static mut BOOTLOG_LEN: u32 = 0;
static mut BOOTLOG_FLUSHED: u32 = 0;
static mut BOOTLOG_FLUSHING: u32 = 0;

extern "C" {
    fn vfs_write(path: *const u8, buf: *const u8, len: usize) -> i32;
    fn vfs_write_at(path: *const u8, buf: *const u8, len: usize, off: usize) -> i32;
    fn vfs_mkdir(path: *const u8) -> i32;
}

fn outb(port: u16, val: u8) {
    unsafe { asm!("out dx, al", in("dx") port, in("al") val, options(nostack, preserves_flags)) };
}

fn inb(port: u16) -> u8 {
    let mut v: u8 = 0;
    unsafe { asm!("in al, dx", in("dx") port, inout("al") v, options(nostack, preserves_flags)) };
    v
}

#[no_mangle]
pub extern "C" fn serial_init() {
    crate::spinlock::spinlock_init(core::ptr::addr_of_mut!(SERIAL_LOCK));
    outb(COM1 + 1, 0x00);
    outb(COM1 + 3, 0x80);
    outb(COM1 + 0, 0x01); // divisor 1 = 115200 baud (era 3 = 38400)
    outb(COM1 + 1, 0x00);
    outb(COM1 + 3, 0x03);
    outb(COM1 + 2, 0xC7);
    outb(COM1 + 4, 0x0B);
}

fn serial_tx_ready() -> bool {
    inb(COM1 + 5) & 0x20 != 0
}

fn write_char_nowait(c: u8) {
    // Escrita direta na UART, sem lock e sem espera: segura em contexto
    // de interrupção (IRQs desabilitadas). Se TX não estiver pronto, pula.
    if serial_tx_ready() {
        outb(COM1, c);
    }
}

pub(crate) fn write_char(c: u8) {
    // Teto curto: sob flood, o char e' descartado na UART (o bootlog
    // em RAM continua completo) em vez de travar quem loga — inclusive
    // sob o SERIAL_LOCK irqsave — por dezenas de ms por linha.
    let mut spins = 5_000i32;
    while !serial_tx_ready() && spins > 0 {
        spins -= 1;
    }
    if spins > 0 {
        outb(COM1, c);
    }
}

#[no_mangle]
pub extern "C" fn serial_write_char(c: u8) {
    write_char(c);
}

fn bootlog_put(c: u8) {
    // Sem lock e sem truncar estado: apenas grava se houver espaço.
    unsafe {
        let len = BOOTLOG_LEN as usize;
        if len + 1 < BOOTLOG_MAX {
            BOOTLOG[len] = c;
            let new_len = (len + 1) as u32;
            BOOTLOG_LEN = new_len;
            BOOTLOG[new_len as usize] = 0;
        }
        // buffer cheio: descarta sem corromper bytes já gravados
    }
}

pub(crate) fn write_raw_cstr(s: *const u8) {
    let mut p = s;
    loop {
        let c = unsafe { p.read() };
        if c == 0 {
            break;
        }
        if c == b'\n' {
            write_char(b'\r');
            bootlog_put(b'\r');
        }
        write_char(c);
        bootlog_put(c);
        p = unsafe { p.add(1) };
    }
}

#[no_mangle]
pub extern "C" fn serial_write_raw(s: *const u8) {
    // Usa caminho com lock para proteger o bootlog.
    swrite(s);
}

#[no_mangle]
pub extern "C" fn serial_lock_begin(fl: *mut u64) {
    let f = crate::spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(SERIAL_LOCK));
    unsafe { fl.write(f) };
}

#[no_mangle]
pub extern "C" fn serial_lock_end(fl: u64) {
    crate::spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SERIAL_LOCK), fl);
}

/// Escrita com lock (o caminho normal dos logs do kernel).
pub(crate) fn swrite(s: *const u8) {
    let f = crate::spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(SERIAL_LOCK));
    write_raw_cstr(s);
    crate::spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SERIAL_LOCK), f);
}

#[no_mangle]
pub extern "C" fn serial_write(s: *const u8) {
    swrite(s);
}

pub(crate) fn write_nolock_cstr(s: *const u8) {
    // Caminho seguro para contexto de interrupção (IRQs desabilitadas):
    // escrita direta na UART (0x3F8), sem lock; usa poll curto (write_char)
    // para não descartar chars quando a TX não está pronta imediatamente.
    let mut p = s;
    loop {
        let c = unsafe { p.read() };
        if c == 0 {
            break;
        }
        if c == b'\n' {
            write_char(b'\r');
        }
        write_char(c);
        p = unsafe { p.add(1) };
    }
}

#[no_mangle]
pub extern "C" fn serial_write_nolock(s: *const u8) {
    write_nolock_cstr(s);
}

#[no_mangle]
pub extern "C" fn serial_bootlog_data() -> *const u8 {
    core::ptr::addr_of!(BOOTLOG) as *const u8
}

#[no_mangle]
pub extern "C" fn serial_bootlog_size() -> u32 {
    unsafe { BOOTLOG_LEN }
}

#[no_mangle]
pub extern "C" fn serial_bootlog_read(off: u32, dst: *mut u8, len: u32, total_out: *mut u32) -> u32 {
    let f = crate::spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(SERIAL_LOCK));
    let r = unsafe {
        let blen = BOOTLOG_LEN;
        if !total_out.is_null() {
            total_out.write(blen);
        }
        if dst.is_null() || off >= blen {
            0
        } else {
            let avail = blen - off;
            let n = len.min(avail);
            core::ptr::copy_nonoverlapping(BOOTLOG.as_ptr().add(off as usize), dst, n as usize);
            n
        }
    };
    crate::spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SERIAL_LOCK), f);
    r
}

#[no_mangle]
pub extern "C" fn serial_bootlog_flush() {
    unsafe {
        if BOOTLOG_FLUSHING != 0 {
            return;
        }
        BOOTLOG_FLUSHING = 1;
        const MAGIC: &[u8] = b"TRIXLOG1\n";
        static mut OUT: [u8; BOOTLOG_MAX] = [0; BOOTLOG_MAX];
        let mlen = MAGIC.len();
        let len = BOOTLOG_LEN as usize;
        if mlen + len >= BOOTLOG_MAX {
            BOOTLOG_FLUSHING = 0;
            return;
        }
        core::ptr::copy_nonoverlapping(MAGIC.as_ptr(), OUT.as_mut_ptr(), mlen);
        core::ptr::copy_nonoverlapping(BOOTLOG.as_ptr(), OUT.as_mut_ptr().add(mlen), len);
        let total = mlen + len;
        let path = b"/var/log/boot.log\0".as_ptr();
        let mut r = vfs_write(path, OUT.as_ptr(), total);
        if r <= 0 {
            vfs_mkdir(b"/var\0".as_ptr());
            vfs_mkdir(b"/var/log\0".as_ptr());
            r = vfs_write(path, OUT.as_ptr(), total);
        }
        if r <= 0 {
            r = vfs_write(b"/boot.log\0".as_ptr(), OUT.as_ptr(), total);
        }
        if r > 0 {
            BOOTLOG_FLUSHED = len as u32;
            BOOTLOG_FLUSHING = 0;
            swrite(b"[KLOG] bootlog gravado em /var/log/boot.log\n\0".as_ptr());
        } else {
            BOOTLOG_FLUSHING = 0;
            swrite(b"[KLOG] bootlog: falha ao gravar /var/log/boot.log\n\0".as_ptr());
        }
    }
}

#[no_mangle]
pub extern "C" fn serial_bootlog_flush_delta() {
    unsafe {
        if BOOTLOG_FLUSHING != 0 {
            return;
        }
        let len = BOOTLOG_LEN;
        if len <= BOOTLOG_FLUSHED {
            return;
        }
        if BOOTLOG_FLUSHED == 0 {
            serial_bootlog_flush();
            return;
        }
        BOOTLOG_FLUSHING = 1;
        let mlen = 9usize; // "TRIXLOG1\n"
        let start = BOOTLOG_FLUSHED;
        let n = (len - start) as usize;
        let src = BOOTLOG.as_ptr().add(start as usize);
        let mut r = vfs_write_at(b"/var/log/boot.log\0".as_ptr(), src, n, mlen + start as usize);
        if r <= 0 {
            r = vfs_write_at(b"/boot.log\0".as_ptr(), src, n, mlen + start as usize);
        }
        if r > 0 {
            BOOTLOG_FLUSHED = start + r as u32;
        }
        BOOTLOG_FLUSHING = 0;
    }
}

/// O flush a partir do kernel foi desligado (dois escritores no
/// mesmo boot.log disputavam o AHCI): escritor único = logsvc.
/// Mantido como símbolo para os chamadores atuais.
#[no_mangle]
pub extern "C" fn log_service_start() {}
