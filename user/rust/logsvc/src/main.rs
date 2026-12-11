//! logsvc em Rust (piloto hibrido do TrixieOS): persiste o buffer
//! serial do kernel (/var/log/boot.log) via syscalls 90/91.
//! `no_std` freestanding — syscalls por asm inline, sem libc.
//! A logica e' 1:1 com o antigo user/logsvc.c; a diferenca e o
//! compilador: bounds-check em todo acesso e ownership no estado.
#![no_std]
#![no_main]

use core::arch::asm;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { asm!("hlt") }
    }
}

/// Syscall x86_64 (mesma convencao de user/sys.h _sc).
#[inline(always)]
unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") a4,
            in("r8") a5,
            in("r9") a6,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    ret
}
unsafe fn sleep_ms(ms: i64) {
    unsafe { sc(17, ms, 0, 0, 0, 0, 0) };
}
unsafe fn bootlog_read(buf: *mut u8, len: usize, off: u64, total: *mut u64) -> i64 {
    unsafe { sc(90, buf as i64, len as i64, off as i64, total as i64, 0, 0) }
}
unsafe fn vfs_write(path: &[u8], buf: &[u8]) -> i64 {
    unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn vfs_write_at(path: &[u8], buf: &[u8], off: u64) -> i64 {
    unsafe {
        sc(
            91,
            path.as_ptr() as i64,
            buf.as_ptr() as i64,
            buf.len() as i64,
            off as i64,
            0,
            0,
        )
    }
}
unsafe fn vfs_create(path: &[u8]) -> i64 {
    unsafe { sc(35, path.as_ptr() as i64, 0, 0, 0, 0, 0) }
}

const MAGIC: &[u8] = b"TRIXLOG1\n";
const PATH: &[u8] = b"/var/log/boot.log\0";
const FALLBACK: &[u8] = b"/boot.log\0";
const CHUNK: usize = 8192;

static mut BUF: [u8; CHUNK] = [0; CHUNK];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut flushed: u64 = 0;
    let mut header_ok = false;
    // Espera inicial: nao disputar VFS/AHCI com os loads do boot
    // (servidor grafico/prewarm). Deltas seguem de 2s em 2s.
    unsafe { sleep_ms(5000) };
    let _ = unsafe { vfs_create(PATH) }; // cria se faltar (kernel ignora erro)
    loop {
        let mut total: u64 = 0;
        let buf_ptr = core::ptr::addr_of_mut!(BUF) as *mut u8;
        let n = unsafe { bootlog_read(buf_ptr, CHUNK, flushed, &mut total as *mut u64) };
        if n > 0 {
            let n = n as usize;
            if !header_ok {
                let w = unsafe { vfs_write(PATH, MAGIC) };
                if w == MAGIC.len() as i64 {
                    header_ok = true;
                } else {
                    let _ = unsafe { vfs_create(PATH) };
                }
            }
            if header_ok {
                let data = unsafe { core::slice::from_raw_parts(buf_ptr, n) };
                let mut w = unsafe { vfs_write_at(PATH, data, MAGIC.len() as u64 + flushed) };
                if w <= 0 {
                    w = unsafe { vfs_write_at(FALLBACK, data, MAGIC.len() as u64 + flushed) };
                }
                if w > 0 {
                    flushed += w as u64;
                }
            }
        }
        unsafe { sleep_ms(2000) };
    }
}
