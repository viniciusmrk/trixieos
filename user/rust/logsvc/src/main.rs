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
/// Tamanho atual do arquivo (syscall 33: size em rsi). 0 se nao existir.
unsafe fn vfs_size(path: &[u8]) -> u64 {
    unsafe {
        let mut sz: u32 = 0;
        let mut ty: u32 = 0;
        if sc(33, path.as_ptr() as i64, &mut sz as *mut u32 as i64, &mut ty as *mut u32 as i64, 0, 0, 0) == 0 {
            sz as u64
        } else {
            0
        }
    }
}

const MAGIC: &[u8] = b"TRIXLOG1\n";
const PATH: &[u8] = b"/var/log/boot.log\0";
const FALLBACK: &[u8] = b"/boot.log\0";
const CHUNK: usize = 8192;

/// Extrai "BUILD #N" da primeira leitura do buffer serial (o kernel
/// serializa "[BOOT] BUILD #N" no boot). Retorna a linha pronta p/
/// cabecalho, ou vazio se nao encontrar (builds antigas).
fn build_line(buf: &[u8]) -> [u8; 24] {
    let mut out = [0u8; 24];
    let pat: &[u8] = b"BUILD #";
    let mut i = 0usize;
    while i + pat.len() <= buf.len() {
        if &buf[i..i + pat.len()] == pat {
            let mut j = 0usize;
            for &b in pat {
                out[j] = b;
                j += 1;
            }
            let mut k = i + pat.len();
            while k < buf.len() && buf[k].is_ascii_digit() && j < out.len() - 1 {
                out[j] = buf[k];
                j += 1;
                k += 1;
            }
            out[j] = b'\n';
            return out;
        }
        i += 1;
    }
    out
}

static mut BUF: [u8; CHUNK] = [0; CHUNK];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    let mut flushed: u64 = 0;
    let mut header_ok = false;
    // base = tamanho do arquivo na abertura (append entre boots)
    let mut header_len: u64 = 0;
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
                // Continuacao entre boots: anexa um segmento novo ao
                // fim do arquivo (nunca trunca), separado por uma linha
                // "== BOOT <build> ==" para comparar inicializacoes.
                // Arquivo novo (size 0) ganha o magic TRIXLOG1 antes.
                let base = unsafe { vfs_size(PATH) };
                let bl = build_line(unsafe { core::slice::from_raw_parts(buf_ptr, n) });
                let blen = bl.iter().position(|&b| b == 0).unwrap_or(bl.len());
                let mut hdr = [0u8; 64];
                let mut hlen = 0usize;
                if base == 0 {
                    hdr[..MAGIC.len()].copy_from_slice(MAGIC);
                    hlen = MAGIC.len();
                }
                let sep: &[u8] = b"==== BOOT ";
                hdr[hlen..hlen + sep.len()].copy_from_slice(sep);
                hlen += sep.len();
                // "BUILD #N\n" sem o prefixo redundante ja' esta em bl
                hdr[hlen..hlen + blen].copy_from_slice(&bl[..blen]);
                hlen += blen;
                let w = unsafe { vfs_write_at(PATH, &hdr[..hlen], base) };
                if w == hlen as i64 {
                    header_ok = true;
                    header_len = base + hlen as u64;
                } else {
                    let _ = unsafe { vfs_create(PATH) };
                }
            }
            if header_ok {
                let data = unsafe { core::slice::from_raw_parts(buf_ptr, n) };
                let mut w = unsafe { vfs_write_at(PATH, data, header_len + flushed) };
                if w <= 0 {
                    w = unsafe { vfs_write_at(FALLBACK, data, header_len + flushed) };
                }
                if w > 0 {
                    flushed += w as u64;
                }
            }
        }
        unsafe { sleep_ms(2000) };
    }
}
