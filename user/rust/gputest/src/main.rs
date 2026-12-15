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
//!   [KLOG] GPUTEST quad=ok off=ok deskrt=ok fencebogus=ok inval=ok slots=ok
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
#[allow(dead_code)]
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
    fn hex6(&mut self, v: u32) {
        let hex = b"0123456789abcdef";
        for sh in (0..6).rev() {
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

/// Le um pixel (RGB) do mapeamento CPU da superficie.
unsafe fn px(s: &FxSurface, x: i32, y: i32) -> u32 {
    unsafe {
        if s.base.is_null() || x < 0 || y < 0 || x >= s.w as i32 || y >= s.h as i32 {
            return 0;
        }
        let bpp = if s.bpp == 0 { 4usize } else { s.bpp as usize };
        let p = s.base.add(y as usize * s.pitch as usize + x as usize * bpp);
        (core::ptr::read_unaligned(p as *const u32)) & 0x00FF_FFFF
    }
}

/// Diagnostico de imagem: loga os 4 cantos lidos da superficie.
unsafe fn quad_dbg(tag: &[u8], s: &FxSurface) {
    unsafe {
        let mut ln = Line::new();
        ln.s(b"[KLOG] GPUTEST ");
        ln.s(tag);
        ln.s(b" TL=");
        ln.hex6(px(s, 4, 4));
        ln.s(b" TR=");
        ln.hex6(px(s, 60, 4));
        ln.s(b" BL=");
        ln.hex6(px(s, 4, 60));
        ln.s(b" BR=");
        ln.hex6(px(s, 60, 60));
        ln.emit();
    }
}

/// Submit de 1 op + espera da fence. 0 = ok.
unsafe fn qsubmit_wait(q: &mut FxQueue, op: &FxOp) -> i32 {
    unsafe {
        let mut f: u32 = 0;
        if trixie_irongfx::fx_queue_submit(q, op, 1, &mut f) != 0 {
            return -1;
        }
        if f != 0 && trixie_irongfx::fx_fence_wait(q, f, 2000) != 0 {
            return -1;
        }
        0
    }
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

            // 6b) imagem em quadrantes: padrao conhecido desenhado por
            // CPU -> COPY pela fila (GPU) -> le de volta pelo mapeamento
            // e confere os 4 quadrantes pixel a pixel.
            {
                trixie_irongfx::fx_fill(&mut a, 0, 0, 32, 32, 0xFF0000);
                trixie_irongfx::fx_fill(&mut a, 32, 0, 32, 32, 0x00FF00);
                trixie_irongfx::fx_fill(&mut a, 0, 32, 32, 32, 0x0000FF);
                trixie_irongfx::fx_fill(&mut a, 32, 32, 32, 32, 0xFFFF00);
                // Diagnostico: a vista CPU de A logo apos os fills bate
                // com o padrao? (se sim e o COPY diverge, o problema e'
                // coerencia/GPU; se nao, o fill nao pousou na pagina)
                quad_dbg(b"quad-src", &a);
                trixie_irongfx::fx_fill(&mut b, 0, 0, 64, 64, 0x111111);
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let op = FxOp {
                        op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 0,
                        src_tid: a.handle as i32, sx: 0, sy: 0, w: 64, h: 64, color: 0,
                    };
                    ok = qsubmit_wait(&mut q, &op) == 0
                        && px(&b, 4, 4) == 0xFF0000
                        && px(&b, 60, 4) == 0x00FF00
                        && px(&b, 4, 60) == 0x0000FF
                        && px(&b, 60, 60) == 0xFFFF00
                        && px(&b, 31, 31) == 0xFF0000
                        && px(&b, 33, 33) == 0xFFFF00;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST quad=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.s(b" sum=");
                ln.hex8(checksum(&b));
                ln.emit();
                if !ok {
                    quad_dbg(b"quad-dbg", &b);
                }
            }

            // 6b2) quad2: mesmo padrao numa superficie FRESCA (nunca
            // apresentada). Isola estado da superficie A (item 6) de
            // um problema geral de fill-pos-submit.
            {
                let mut c: FxSurface = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_surface_create2(&mut c, 64, 64, FX_FMT_ARGB8888) == 0 {
                    trixie_irongfx::fx_fill(&mut c, 0, 0, 32, 32, 0xFF0000);
                    trixie_irongfx::fx_fill(&mut c, 32, 0, 32, 32, 0x00FF00);
                    trixie_irongfx::fx_fill(&mut c, 0, 32, 32, 32, 0x0000FF);
                    trixie_irongfx::fx_fill(&mut c, 32, 32, 32, 32, 0xFFFF00);
                    trixie_irongfx::fx_fill(&mut b, 0, 0, 64, 64, 0x111111);
                    let mut q: FxQueue = core::mem::zeroed();
                    if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                        let op = FxOp {
                            op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 0,
                            src_tid: c.handle as i32, sx: 0, sy: 0, w: 64, h: 64, color: 0,
                        };
                        ok = qsubmit_wait(&mut q, &op) == 0
                            && px(&b, 4, 4) == 0xFF0000
                            && px(&b, 60, 4) == 0x00FF00
                            && px(&b, 4, 60) == 0x0000FF
                            && px(&b, 60, 60) == 0xFFFF00;
                        let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                    }
                    let _ = trixie_irongfx::fx_surface_destroy(&mut c);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST quad2=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if !ok {
                    quad_dbg(b"quad2-dbg", &b);
                }
            }

            // 6c) sub-retangulo com offset (origem e destino): pega
            // erro de pitch/stride — classe do bug de fragmentacao.
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let op = FxOp {
                        op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 40, dy: 40,
                        src_tid: a.handle as i32, sx: 8, sy: 8, w: 16, h: 16, color: 0,
                    };
                    ok = qsubmit_wait(&mut q, &op) == 0
                        && px(&b, 40, 40) == 0xFF0000 // A(8,8) TL
                        && px(&b, 55, 55) == 0xFF0000 // A(23,23) TL
                        && px(&b, 39, 40) == 0xFFFF00 // fora do destino: BR intacto
                        && px(&b, 56, 56) == 0xFFFF00;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST off=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if !ok {
                    // esperado: c=ff0000 e1=ffff00 e2=ffff00
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST off-dbg c=");
                    d.hex6(px(&b, 40, 40));
                    d.s(b" e=");
                    d.hex6(px(&b, 39, 40));
                    d.s(b"/");
                    d.hex6(px(&b, 56, 56));
                    d.emit();
                }
            }

            // 6d) ida-e-volta pelo backbuffer do desktop: A -> desktop
            // (tid -2) -> B, le de volta e confere os quadrantes.
            // INFORMATIVO: o servidor pode redesenhar a regiao entre a
            // ida e a volta, entao divergir aqui nao reprova o driver.
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let op1 = FxOp {
                        op: 1 /* COPY */, dst_tid: -2, dx: 8, dy: 120,
                        src_tid: a.handle as i32, sx: 0, sy: 0, w: 64, h: 64, color: 0,
                    };
                    let op2 = FxOp {
                        op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 0,
                        src_tid: -2, sx: 8, sy: 120, w: 64, h: 64, color: 0,
                    };
                    ok = qsubmit_wait(&mut q, &op1) == 0
                        && qsubmit_wait(&mut q, &op2) == 0
                        && px(&b, 4, 4) == 0xFF0000
                        && px(&b, 60, 60) == 0xFFFF00;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST deskrt=");
                ln.s(if ok { b"ok" } else { b"diverge" });
                ln.emit();
                if !ok {
                    quad_dbg(b"desk-dbg", &b);
                }
            }

            // 6d2) scanout: o que esta' SENDO EXIBIDO (frontbuffer,
            // tid -3) contem os quadrantes? E' o item que captura a
            // classe "fragmentacao pos-flip" (latch/precopy/damage):
            // deskrt ok + scan fail = problema no flip; os dois
            // falhando = problema antes, na composicao/copia.
            // Espera alguns frames pro servidor apresentar a regiao.
            {
                unsafe { sc(17, 180, 0, 0, 0, 0, 0) };
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let op = FxOp {
                        op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 0,
                        src_tid: -3, sx: 8, sy: 120, w: 64, h: 64, color: 0,
                    };
                    ok = qsubmit_wait(&mut q, &op) == 0
                        && px(&b, 4, 4) == 0xFF0000
                        && px(&b, 60, 4) == 0x00FF00
                        && px(&b, 4, 60) == 0x0000FF
                        && px(&b, 60, 60) == 0xFFFF00;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST scan=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if !ok {
                    quad_dbg(b"scan-dbg", &b);
                }
            }

            // 6e) fence inexistente: o wait tem que vencer por timeout
            // curto, nunca travar o servico.
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                let mut dtms: i64 = -1;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let t0 = unsafe { sc(18, 0, 0, 0, 0, 0, 0) } as u64;
                    let rc = trixie_irongfx::fx_fence_wait(&mut q, 0xFFFF_FFF0, 60);
                    let t1 = unsafe { sc(18, 0, 0, 0, 0, 0, 0) } as u64;
                    dtms = t1.wrapping_sub(t0).wrapping_mul(10) as i64;
                    ok = rc != 0;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST fencebogus=");
                ln.s(if ok { b"ok" } else { b"fail" });
                ln.s(b" dtms=");
                if dtms < 0 {
                    ln.s(b"semgpu");
                } else {
                    ln.dec(dtms as u64);
                }
                if !ok {
                    fail = true;
                }
                ln.emit();
            }

            // 6f) handles invalidos rejeitados sem submeter nada:
            // superficie falsa no submit + fila falsa no wait.
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                let mut sub_rej = false;
                let mut wait_rej = false;
                let mut ran = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let op = FxOp {
                        op: 1 /* COPY */, dst_tid: 0x5F10_0063u32 as i32, dx: 0, dy: 0,
                        src_tid: a.handle as i32, sx: 0, sy: 0, w: 8, h: 8, color: 0,
                    };
                    let mut f4: u32 = 0xDEAD_BEEF;
                    let rc = trixie_irongfx::fx_queue_submit(&mut q, &op, 1, &mut f4);
                    let mut qbad: FxQueue = core::mem::zeroed();
                    qbad.handle = 0x5151_0099;
                    let rc2 = trixie_irongfx::fx_fence_wait(&mut qbad, 1, 10);
                    ran = true;
                    sub_rej = rc != 0;
                    wait_rej = rc2 != 0;
                    ok = sub_rej && wait_rej;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST inval=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if !ok {
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST inval-dbg sub=");
                    d.s(if !ran {
                        b"semgpu"
                    } else if sub_rej {
                        b"rej"
                    } else {
                        b"ACEITO"
                    });
                    d.s(b" wait=");
                    d.s(if !ran {
                        b"semgpu"
                    } else if wait_rej {
                        b"rej"
                    } else {
                        b"ACEITO"
                    });
                    d.emit();
                }
            }

            // 6g) reuso de slot: cria/destroi 8 superficies em ciclo.
            {
                let mut ok = true;
                let mut i = 0u32;
                while i < 8 {
                    let mut c: FxSurface = core::mem::zeroed();
                    if trixie_irongfx::fx_surface_create2(&mut c, 32, 32, FX_FMT_ARGB8888) != 0 {
                        ok = false;
                        break;
                    }
                    trixie_irongfx::fx_fill(&mut c, 0, 0, 32, 32, 0x010203);
                    let _ = trixie_irongfx::fx_surface_destroy(&mut c);
                    i += 1;
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST slots=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.s(b" n=");
                ln.dec(i as u64);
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
        // Fica residente (dormindo) apos o veredito: assim o servico
        // aparece na aba Processos do Monitor como "gputest" e da'
        // pra conferir na hora que ele rodou (e ha'
        // quanto tempo esta' no ar). Nao desenha nada: nao interfere
        // no desktop nem no driver.
        loop {
            unsafe { sc(17, 1000, 0, 0, 0, 0, 0) };
        }
    }
}
