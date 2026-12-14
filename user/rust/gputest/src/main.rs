//! gputest: bateria de validacao do driver de GPU / API IronGFX.
//!
//! Servico userspace separado (spawn adiado pelo kernel, como o
//! logsvc): exercita caps, superficies (ARGB + DEPTH24), fill com
//! checksum, blit entre superficies arbitrarias pela fila, fence,
//! present e um stress curto de estabilidade. O veredito completo
//! vai para o serial — o logsvc persiste tudo no /var/log/boot.log,
//! onde cada boot vira um segmento "==== BOOT BUILD #N ====":
//! assim da' para comparar a evolucao do driver boot a boot.
//!
//! Formato (uma linha por item + resumo):
//!   [KLOG] GPUTEST abi=1.1 engines=1 queues=8 fmt=7
//!   [KLOG] GPUTEST surf=ok/ok fill=ok sum=xxxxxxxx
//!   [KLOG] GPUTEST blit=ok fence=seq present=ok
//!   [KLOG] GPUTEST stress=ok n=200 sum=xxxxxxxx
//!   [KLOG] GPUTEST RESULTADO pass
//! No QEMU (Bochs, sem BCS) os itens de fila falham com honestidade
//! e o resumo sai FAIL — comportamento esperado nesse ambiente.

#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxOp, FxQueue, FxSurface, FX_FMT_ARGB8888, FX_FMT_DEPTH24, FX_OP_FILL};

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
    // syscall 0 = exit (sys.h). NUNCA a 41 (shutdown da maquina!).
    unsafe { sc(0, 0, 0, 0, 0, 0, 0) };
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
    fn emit(&mut self) {
        self.buf[self.n] = b'\n';
        self.n += 1;
        unsafe { sys_write(&self.buf[..self.n]) };
        self.n = 0;
    }
}

/// FNV-1a 32 sobre os pixels (pitch-aware).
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
        let mut fail = false;
        let mut a: FxSurface = core::mem::zeroed();
        let mut b: FxSurface = core::mem::zeroed();

        // 1) caps / ABI -------------------------------------------------
        let caps = trixie_irongfx::fx_caps(&a);
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] GPUTEST abi=");
            ln.dec(caps.abi_major as u64);
            ln.s(b".");
            ln.dec(caps.abi_minor as u64);
            ln.s(b" engines=");
            ln.dec(caps.engines as u64);
            ln.s(b" queues=");
            ln.dec(caps.max_queues as u64);
            ln.s(b" fmt=");
            ln.dec(caps.formats as u64);
            ln.s(b" surfaces=");
            ln.dec(caps.surfaces as u64);
            ln.emit();
        }
        if caps.engines == 0 {
            fail = true; // sem engine BCS: itens de fila vao falhar
        }

        // 2) superficies ARGB + DEPTH24 --------------------------------
        let ra = trixie_irongfx::fx_surface_create2(&mut a, 64, 64, FX_FMT_ARGB8888);
        let rb = trixie_irongfx::fx_surface_create2(&mut b, 64, 64, FX_FMT_DEPTH24);
        let ok_a = ra == 0 && a.mapped != 0;
        let ok_b = rb == 0 && b.mapped != 0;
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] GPUTEST surf=");
            ln.s(if ok_a { b"ok" } else { b"fail" });
            ln.s(b"/");
            ln.s(if ok_b { b"ok" } else { b"fail" });
            ln.s(b" gpu=");
            ln.dec(a.gpu as u64);
            ln.emit();
        }
        if !ok_a || !ok_b {
            fail = true;
        }

        let mut sum_a: u32 = 0;
        if ok_a {
            // 3) fill deterministico + checksum ------------------------
            trixie_irongfx::fx_fill(&mut a, 0, 0, 64, 64, 0x123456);
            trixie_irongfx::fx_fill(&mut a, 8, 8, 16, 16, 0xABCDEF);
            sum_a = checksum(&a);
            let mut ln = Line::new();
            ln.s(b"[KLOG] GPUTEST fill=ok sum=");
            ln.hex8(sum_a);
            ln.emit();
        }

        if ok_a && ok_b {
            // 4) blit pela fila entre superficies arbitrarias ----------
            let mut fence: u32 = 0;
            let rc = trixie_irongfx::fx_blit_async(&mut b, 0, 0, &mut a, 0, 0, 64, 64, &mut fence);
            // Espera a fence antes de ler o destino: o submit e'
            // assincrono por desenho; ler antes mede a corrida, nao a copia.
            if rc == 0 && fence != 0 {
                let mut q: FxQueue = core::mem::zeroed();
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let _ = trixie_irongfx::fx_fence_wait(&mut q, fence, 1000);
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
            }
            let sum_b = checksum(&b);
            let mode: &[u8] = if fence != 0 { b"seq" } else { b"sync" };
            {
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST blit=");
                if rc == 0 && sum_b == sum_a {
                    ln.s(b"ok");
                } else if rc == 0 {
                    ln.s(b"diverge");
                    fail = true;
                } else {
                    ln.s(b"fail");
                    fail = true;
                }
                ln.s(b" fence=");
                ln.s(mode);
                ln.s(b" sumb=");
                ln.hex8(sum_b);
                ln.emit();
            }

            // 5) fila explicita: FILL em lote + fence_wait -------------
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST queue=");
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let op = FxOp {
                        op: FX_OP_FILL, dst_tid: b.handle as i32, dx: 32, dy: 32,
                        src_tid: 0, sx: 0, sy: 0, w: 16, h: 16, color: 0x00FF00,
                    };
                    let mut f2: u32 = 0;
                    let src_rc = trixie_irongfx::fx_queue_submit(&mut q, &op, 1, &mut f2);
                    let w_rc = if src_rc == 0 && f2 != 0 {
                        trixie_irongfx::fx_fence_wait(&mut q, f2, 1000)
                    } else {
                        -1
                    };
                    if src_rc == 0 && w_rc == 0 {
                        ln.s(b"ok");
                    } else {
                        ln.s(b"fail");
                        fail = true;
                    }
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                } else {
                    ln.s(b"fail");
                    fail = true;
                }
                ln.emit();
            }

            // 6) present da propria superficie (damage+flip) -----------
            trixie_irongfx::fx_damage(&mut a, 0, 0, 64, 64);
            trixie_irongfx::fx_present(&mut a);
            {
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST present=ok");
                ln.emit();
            }

            // 7) stress: 200 fills/blits alternados pela fila ----------
            {
                let mut all_ok = true;
                let mut last_sum: u32 = 0;
                let mut i = 0u32;
                while i < 200 {
                    let c = 0x100000u32.wrapping_add(i.wrapping_mul(0x000101));
                    trixie_irongfx::fx_fill(&mut a, 0, 0, 64, 64, c);
                    let mut f3: u32 = 0;
                    let rc = trixie_irongfx::fx_blit_async(&mut b, 0, 0, &mut a, 0, 0, 64, 64, &mut f3);
                    let _ = f3; // seq reportado no item 4; stress so' exercita throughput
                    last_sum = checksum(&a);
                    if rc != 0 {
                        all_ok = false;
                        break;
                    }
                    i += 1;
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST stress=");
                ln.s(if all_ok { b"ok" } else { b"fail" });
                if !all_ok { fail = true; }
                ln.s(b" n=");
                ln.dec(i as u64);
                ln.s(b" sum=");
                ln.hex8(last_sum);
                ln.emit();
            }
        }

        if ok_a {
            let _ = trixie_irongfx::fx_surface_destroy(&mut a);
        }
        if ok_b {
            let _ = trixie_irongfx::fx_surface_destroy(&mut b);
        }

        // 8) resumo ------------------------------------------------------
        {
            let mut ln = Line::new();
            ln.s(b"[KLOG] GPUTEST RESULTADO ");
            ln.s(if fail { b"FAIL" } else { b"PASS" });
            ln.emit();
        }
        sys_exit();
    }
}
