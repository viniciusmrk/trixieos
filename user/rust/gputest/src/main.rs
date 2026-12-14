//! gputest: bateria curta e deterministica da API IronGFX.
//!
//! Roda uma vez por boot (launcher adiado no kernel, depois do
//! servidor) e escreve UMA linha-resumo no serial — que o logsvc
//! persiste em /var/log/boot.log:
//!   [KLOG] GPUTEST abi=1.1 engines=1 queues=8 fmt=7 surf=ok/ok fill=ok sum=xxxxxxxx blit=ok fence=seq
//! No QEMU (Bochs, sem BCS) a fila falha e o blit degrada para o
//! sincrono (fence=sync); o checksum confere nos dois caminhos.

#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxSurface, FX_FMT_ARGB8888, FX_FMT_DEPTH24};

// Sem panic_handler proprio: trixie-irongfx ja' define o seu.

#[inline(always)]
unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a1, in("rsi") a2, in("rdx") a3,
            in("r10") a4, in("r8") a5, in("r9") a6,
            out("rcx") _, out("r11") _,
            options(nostack),
        );
    }
    ret
}
unsafe fn sys_write(s: &[u8]) -> i64 {
    unsafe { sc(1, s.as_ptr() as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_exit() -> ! {
    unsafe { sc(41, 0, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("hlt") }
    }
}

struct Line {
    buf: [u8; 160],
    n: usize,
}
impl Line {
    fn new() -> Self {
        Line { buf: [0; 160], n: 0 }
    }
    fn s(&mut self, txt: &[u8]) {
        for &b in txt {
            if b == 0 {
                break;
            }
            self.buf[self.n] = b;
            self.n += 1;
        }
    }
    fn dec(&mut self, mut v: u64) {
        let mut tmp = [0u8; 20];
        let mut t = 0usize;
        if v == 0 {
            tmp[t] = b'0';
            t += 1;
        }
        while v > 0 {
            tmp[t] = b'0' + (v % 10) as u8;
            t += 1;
            v /= 10;
        }
        while t > 0 {
            t -= 1;
            self.buf[self.n] = tmp[t];
            self.n += 1;
        }
    }
    fn hex8(&mut self, v: u32) {
        let hex = b"0123456789abcdef";
        for sh in (0..8).rev() {
            self.buf[self.n] = hex[((v >> (sh * 4)) & 0xF) as usize];
            self.n += 1;
        }
    }
    fn done(&mut self) {
        self.buf[self.n] = b'\n';
        self.n += 1;
    }
}

/// FNV-1a 32 sobre os pixels (pitch-aware): captura fill determinista.
unsafe fn checksum(s: &FxSurface) -> u32 {
    let mut h: u32 = 0x811c9dc5;
    let bpp = if s.bpp == 0 { 4 } else { s.bpp as usize };
    let rowlen = (s.w as usize) * bpp;
    let mut y = 0usize;
    while y < s.h as usize {
        let row = s.base.add(y * s.pitch as usize);
        let mut x = 0usize;
        while x < rowlen {
            h ^= row.add(x).read() as u32;
            h = h.wrapping_mul(0x01000193);
            x += 1;
        }
        y += 1;
    }
    h
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut ln = Line::new();
        ln.s(b"[KLOG] GPUTEST ");

        let mut a: FxSurface = core::mem::zeroed();
        let mut b: FxSurface = core::mem::zeroed();

        let caps = trixie_irongfx::fx_caps(&a);
        ln.s(b"abi=");
        ln.dec(caps.abi_major as u64);
        ln.s(b".");
        ln.dec(caps.abi_minor as u64);
        ln.s(b" engines=");
        ln.dec(caps.engines as u64);
        ln.s(b" queues=");
        ln.dec(caps.max_queues as u64);
        ln.s(b" fmt=");
        ln.dec(caps.formats as u64);

        let ra = trixie_irongfx::fx_surface_create2(&mut a, 64, 64, FX_FMT_ARGB8888);
        let rb = trixie_irongfx::fx_surface_create2(&mut b, 64, 64, FX_FMT_DEPTH24);
        ln.s(b" surf=");
        ln.s(if ra == 0 && a.mapped != 0 { b"ok" } else { b"fail" });
        ln.s(b"/");
        ln.s(if rb == 0 && b.mapped != 0 { b"ok" } else { b"fail" });

        if a.mapped != 0 {
            trixie_irongfx::fx_fill(&mut a, 0, 0, 64, 64, 0x123456);
            trixie_irongfx::fx_fill(&mut a, 8, 8, 16, 16, 0xABCDEF);
            let sum = checksum(&a);
            ln.s(b" fill=ok sum=");
            ln.hex8(sum);

            if b.mapped != 0 {
                let mut fence: u32 = 0;
                let rc = trixie_irongfx::fx_blit_async(&mut b, 0, 0, &mut a, 0, 0, 64, 64, &mut fence);
                let sumb = checksum(&b);
                ln.s(b" blit=");
                if rc == 0 && sumb == sum {
                    ln.s(b"ok");
                } else if rc == 0 {
                    ln.s(b"diverge");
                } else {
                    ln.s(b"fail");
                }
                ln.s(b" fence=");
                ln.s(if fence != 0 { b"seq" } else { b"sync" });
            }
            let _ = trixie_irongfx::fx_surface_destroy(&mut a);
            if b.mapped != 0 {
                let _ = trixie_irongfx::fx_surface_destroy(&mut b);
            }
        }
        ln.done();
        sys_write(&ln.buf[..ln.n]);
        sys_exit();
    }
}
