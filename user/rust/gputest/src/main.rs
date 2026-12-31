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
//!   [KLOG] GPUTEST abi=1.2 engines=3 queues=8 fmt=7
//!   [KLOG] GPUTEST surf=ok/ok fill=ok sum=xxxxxxxx
//!   [KLOG] GPUTEST blit=ok fence=seq present=ok
//!   [KLOG] GPUTEST quad=ok arbpresent=ok off=ok deskrt=ok fencebogus=ok inval=ok slots=ok
//!   [KLOG] GPUTEST winquad=ok wake=ok dtms=N (secao de janela)
//!   [KLOG] GPUTEST stress=ok n=200 sum=xxxxxxxx
//!   [KLOG] GPUTEST RESULTADO pass
//! No QEMU (Bochs, sem BCS) os itens de fila falham com honestidade
//! e o resumo sai FAIL — comportamento esperado nesse ambiente.

#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxOp, FxQueue, FxSurface, FX_FMT_ARGB8888, FX_FMT_DEPTH24, FX_OP_FILL};

extern crate alloc;
#[global_allocator]
static GLOBAL_ALLOC: ironui::heap::SbrkAlloc = ironui::heap::SbrkAlloc;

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

unsafe fn slp(ms: i64) {
    unsafe { sc(17, ms, 0, 0, 0, 0, 0) };
}

#[repr(C)]
#[derive(Clone, Copy)]
struct WinInfo {
    tid: i32,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    title: [u8; 48],
    minimized: i32,
    dirty: i32,
    maximized: i32,
    rx: i32,
    ry: i32,
    rw: i32,
    rh: i32,
}

/// Geometria atual da propria janela (syscall 60 win_list).
unsafe fn my_geo(tid: i32, out: &mut WinInfo) -> bool {
    unsafe {
        let mut buf: [WinInfo; 16] = core::mem::zeroed();
        let n = sc(60, buf.as_mut_ptr() as i64, 16, 0, 0, 0, 0);
        let mut i = 0i64;
        while i < n && i < 16 {
            if buf[i as usize].tid == tid {
                *out = buf[i as usize];
                return true;
            }
            i += 1;
        }
        false
    }
}

/// Copia 8x8 de (src_tid, sx, sy) p/ B e devolve o pixel central lido
/// (0xFFFFFFFE = submit/fence falhou).
unsafe fn sample_copy(q: &mut FxQueue, b: &FxSurface, src_tid: i32, sx: i32, sy: i32) -> u32 {
    unsafe {
        let op = FxOp {
            op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 0,
            src_tid, sx, sy, w: 8, h: 8, color: 0,
        };
        if qsubmit_wait(q, &op) != 0 {
            return 0xFFFF_FFFE;
        }
        px(b, 4, 4)
    }
}

/// Como sample_copy, mas re-tenta ate' o valor esperado aparecer
/// (ate' ~2s): o servidor acorda em ate' 1s (get_event) antes de
/// compor/apresentar — espera fixa media latencia, nao defeito.
unsafe fn poll_sample(q: &mut FxQueue, b: &FxSurface, src_tid: i32, sx: i32, sy: i32, exp: u32) -> u32 {
    unsafe {
        let mut got = 0xFFFF_FFFE_u32;
        let mut i = 0;
        while i < 20 {
            got = sample_copy(q, b, src_tid, sx, sy);
            if got == exp {
                break;
            }
            slp(100);
            i += 1;
        }
        got
    }
}

/// Copia 64x64 de (src_tid,sx,sy) ate' os 4 cantos baterem (poll).
unsafe fn poll_quad(q: &mut FxQueue, b: &FxSurface, src_tid: i32, sx: i32, sy: i32) -> bool {
    unsafe {
        let op = FxOp {
            op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 0,
            src_tid, sx, sy, w: 64, h: 64, color: 0,
        };
        let mut i = 0;
        while i < 20 {
            if qsubmit_wait(q, &op) == 0
                && px(b, 4, 4) == 0xFF0000
                && px(b, 60, 4) == 0x00FF00
                && px(b, 4, 60) == 0x0000FF
                && px(b, 60, 60) == 0xFFFF00
            {
                return true;
            }
            slp(100);
            i += 1;
        }
        false
    }
}

fn app_main(_args: &[&str]) -> ! {
    unsafe {
        let mut fail = false;
        let mut a: FxSurface = core::mem::zeroed();
        let mut b: FxSurface = core::mem::zeroed();

        // Janela propria: o kernel spawna o gputest sem janela; aqui
        // detectamos (fx_init kind=0) e, sem janela, spawnamos uma
        // instancia de nos mesmos via launch_gui (syscall 47) e
        // saimos — o filho roda a suite inteira (incl. composicao
        // de janela real) e fica residente com a janela aberta.
        let mut ws: FxSurface = core::mem::zeroed();
        let windowed = trixie_irongfx::fx_init(&mut ws) == 1 && ws.kind == 0;
        if !windowed {
            let path = b"/system/txserver/bin/gputest.txe\0";
            let title = b"gputest\0";
            let rc = sc(47, path.as_ptr() as i64, title.as_ptr() as i64, 0, 0, 0, 0);
            if rc == 0 {
                sys_exit();
            }
            // launch falhou: segue a suite sem janela (residente).
        }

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
                    if src_rc == 0 && w_rc == 0 && px(&b, 40, 40) == 0x00FF00 {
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
                // quadcpu: copia A->B por memcpy CPU (mapeamentos).
                // ok aqui + quad fail = GPU le pagina velha de A.
                {
                    let mut r = 0i32;
                    while r < 64 {
                        unsafe {
                            core::ptr::copy_nonoverlapping(
                                a.base.add((r as usize) * a.pitch as usize),
                                b.base.add((r as usize) * b.pitch as usize),
                                64 * 4,
                            );
                        }
                        r += 1;
                    }
                    let okc = px(&b, 4, 4) == 0xFF0000 && px(&b, 60, 60) == 0xFFFF00;
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST quadcpu=");
                    ln.s(if okc { b"ok" } else { b"fail" });
                    ln.emit();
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

            // 6b3) arbpresent: fx_present em superficie arbitraria
            // NAO pode girar flip sob o CR3 do chamador (o remap
            // cobria o VA da propria superficie e dessincronizava
            // o servidor — HW #936/#941). Le a CPU logo apos e via
            // copia GPU: os dois tem que ver o padrao.
            {
                let mut f: FxSurface = core::mem::zeroed();
                let mut va_ok = false;
                let mut gpu_ok = false;
                let (mut g1, mut g4) = (0u32, 0u32);
                if trixie_irongfx::fx_surface_create2(&mut f, 64, 64, FX_FMT_ARGB8888) == 0 {
                    trixie_irongfx::fx_fill(&mut f, 0, 0, 64, 64, 0x334455);
                    trixie_irongfx::fx_present(&mut f);
                    g1 = px(&f, 4, 4);
                    g4 = px(&f, 60, 60);
                    va_ok = g1 == 0x334455 && g4 == 0x334455;
                    let mut t: FxSurface = core::mem::zeroed();
                    if trixie_irongfx::fx_surface_create2(&mut t, 64, 64, FX_FMT_ARGB8888) == 0 {
                        let mut q: FxQueue = core::mem::zeroed();
                        if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                            let op = FxOp {
                                op: 1 /* COPY */, dst_tid: t.handle as i32, dx: 0, dy: 0,
                                src_tid: f.handle as i32, sx: 0, sy: 0, w: 64, h: 64, color: 0,
                            };
                            gpu_ok = qsubmit_wait(&mut q, &op) == 0
                                && px(&t, 4, 4) == 0x334455
                                && px(&t, 60, 60) == 0x334455;
                            let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                        }
                        let _ = trixie_irongfx::fx_surface_destroy(&mut t);
                    }
                    let _ = trixie_irongfx::fx_surface_destroy(&mut f);
                }
                let ok = va_ok && gpu_ok;
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST arbpresent=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.s(b" va=");
                ln.s(if va_ok { b"ok" } else { b"fail" });
                ln.s(b" copy=");
                ln.s(if gpu_ok { b"ok" } else { b"fail" });
                ln.emit();
                if !ok {
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST arbpresent-dbg TL=");
                    d.hex6(g1);
                    d.s(b" BR=");
                    d.hex6(g4);
                    d.emit();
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

            // 6c2) batch multi-op num submit so': FILL + COPY + FILL
            // com fence unica; confere os tres efeitos.
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let ops = [
                        FxOp { op: 2 /* FILL */, dst_tid: b.handle as i32, dx: 48, dy: 0, src_tid: 0, sx: 0, sy: 0, w: 16, h: 16, color: 0x102030 },
                        FxOp { op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 56, src_tid: a.handle as i32, sx: 0, sy: 0, w: 8, h: 8, color: 0 },
                        FxOp { op: 2 /* FILL */, dst_tid: b.handle as i32, dx: 0, dy: 48, src_tid: 0, sx: 0, sy: 0, w: 8, h: 8, color: 0x405060 },
                    ];
                    let mut f5: u32 = 0;
                    let rc = trixie_irongfx::fx_queue_submit(&mut q, ops.as_ptr(), 3, &mut f5);
                    let wrc = if rc == 0 && f5 != 0 {
                        trixie_irongfx::fx_fence_wait(&mut q, f5, 2000)
                    } else {
                        -1
                    };
                    ok = rc == 0
                        && wrc == 0
                        && px(&b, 52, 4) == 0x102030
                        && px(&b, 4, 60) == px(&a, 4, 4)
                        && px(&b, 4, 52) == 0x405060;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST batch=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if !ok {
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST batch-dbg fill=");
                    d.hex6(px(&b, 52, 4));
                    d.s(b" copy=");
                    d.hex6(px(&b, 4, 60));
                    d.s(b" exp=");
                    d.hex6(px(&a, 4, 4));
                    d.s(b" fill2=");
                    d.hex6(px(&b, 4, 52));
                    d.emit();
                }
            }

            // 6c3) pipeline: 50 submits sem esperar entre eles; a
            // ultima fence drena tudo e o conteudo final e' o do
            // ultimo submit (ordem do ring preservada).
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let mut last_f: u32 = 0;
                    let mut all_rc = true;
                    let mut i = 0u32;
                    while i < 50 {
                        let op = FxOp {
                            op: 2 /* FILL */, dst_tid: b.handle as i32, dx: 0, dy: 0,
                            src_tid: 0, sx: 0, sy: 0, w: 4, h: 4, color: i,
                        };
                        let mut fi: u32 = 0;
                        if trixie_irongfx::fx_queue_submit(&mut q, &op, 1, &mut fi) != 0 {
                            all_rc = false;
                            break;
                        }
                        last_f = fi;
                        i += 1;
                    }
                    let wrc = if all_rc && last_f != 0 {
                        trixie_irongfx::fx_fence_wait(&mut q, last_f, 2000)
                    } else {
                        -1
                    };
                    ok = all_rc && wrc == 0 && px(&b, 2, 2) == 49;
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST pipe=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.s(b" last=");
                ln.hex6(px(&b, 2, 2));
                ln.emit();
            }

            // 6c4) bordas: FILL/COPY parcialmente fora da superficie
            // sao clampados pelo kernel; damage gigante nao crasha.
            {
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    let ops = [
                        FxOp { op: 2 /* FILL */, dst_tid: b.handle as i32, dx: 56, dy: 56, src_tid: 0, sx: 0, sy: 0, w: 32, h: 32, color: 0xA0B0C0 },
                        FxOp { op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 60, dy: 0, src_tid: a.handle as i32, sx: 0, sy: 0, w: 16, h: 16, color: 0 },
                    ];
                    let mut f6: u32 = 0;
                    let rc = trixie_irongfx::fx_queue_submit(&mut q, ops.as_ptr(), 2, &mut f6);
                    let wrc = if rc == 0 && f6 != 0 {
                        trixie_irongfx::fx_fence_wait(&mut q, f6, 2000)
                    } else {
                        -1
                    };
                    trixie_irongfx::fx_damage(&mut a, -50, -50, 9999, 9999);
                    ok = rc == 0
                        && wrc == 0
                        && px(&b, 63, 63) == 0xA0B0C0
                        && px(&b, 60, 4) == px(&a, 0, 4);
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST edge=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if !ok {
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST edge-dbg corner=");
                    d.hex6(px(&b, 63, 63));
                    d.s(b" copy=");
                    d.hex6(px(&b, 60, 4));
                    d.s(b" exp=");
                    d.hex6(px(&a, 0, 4));
                    d.emit();
                }
            }

            // 6c5) primitivas da lib em superficie fresca: put_pixel,
            // rect (outline), rounded (canto transparente), texto.
            {
                let mut d8: FxSurface = core::mem::zeroed();
                let mut ok = false;
                let mut got1 = 0u32;
                let mut got2 = 0u32;
                let mut got3 = 0u32;
                let mut got4 = 0u32;
                if trixie_irongfx::fx_surface_create2(&mut d8, 64, 64, FX_FMT_ARGB8888) == 0 {
                    trixie_irongfx::fx_fill(&mut d8, 0, 0, 64, 64, 0x202020);
                    trixie_irongfx::fx_put_pixel(&mut d8, 1, 1, 0xFF0001);
                    trixie_irongfx::fx_rect(&mut d8, 4, 4, 20, 20, 0x00FF00);
                    trixie_irongfx::fx_fill_rounded(&mut d8, 32, 32, 24, 24, 8, 0x0000FF);
                    let sum0 = checksum(&d8);
                    trixie_irongfx::fx_text(&mut d8, 4, 40, b"GPU\0".as_ptr(), 0xFFFFFF, 0x202020);
                    let sum1 = checksum(&d8);
                    got1 = px(&d8, 1, 1);
                    got2 = px(&d8, 4, 4);
                    got3 = px(&d8, 32, 32);
                    got4 = px(&d8, 44, 44);
                    ok = got1 == 0xFF0001
                        && got2 == 0x00FF00
                        && px(&d8, 14, 14) == 0x202020
                        && px(&d8, 23, 23) == 0x00FF00
                        && got3 == 0x202020
                        && got4 == 0x0000FF
                        && sum1 != sum0;
                    let _ = trixie_irongfx::fx_surface_destroy(&mut d8);
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST prim=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if !ok {
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST prim-dbg px=");
                    d.hex6(got1);
                    d.s(b" rect=");
                    d.hex6(got2);
                    d.s(b" canto=");
                    d.hex6(got3);
                    d.s(b" centro=");
                    d.hex6(got4);
                    d.emit();
                }
            }

            // 6c6) formatos: RGB888 (bpp3) cria/preenche/le; DEPTH24
            // idem em superficie fresca.
            {
                let mut e: FxSurface = core::mem::zeroed();
                let mut g: FxSurface = core::mem::zeroed();
                let re = trixie_irongfx::fx_surface_create2(&mut e, 32, 32, 2 /* RGB888 */);
                let rg = trixie_irongfx::fx_surface_create2(&mut g, 32, 32, FX_FMT_DEPTH24);
                let mut ok = re == 0 && rg == 0 && e.mapped != 0 && g.mapped != 0;
                if ok {
                    let se0 = checksum(&e);
                    trixie_irongfx::fx_fill(&mut e, 0, 0, 32, 32, 0x334455);
                    let se1 = checksum(&e);
                    trixie_irongfx::fx_fill(&mut g, 0, 0, 32, 32, 0x667788);
                    let sg1 = checksum(&g);
                    // RGB888: 3 bytes/pixel — amostras em B, G, R.
                    let row0 = unsafe { e.base.read() } as u32;
                    let _ = row0;
                    let b_ok = unsafe { e.base.add(2).read() } as u32 == 0x33;
                    ok = se1 != se0 && sg1 != 0x811C9DC5 && b_ok;
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST fmt=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.emit();
                if re == 0 {
                    let _ = trixie_irongfx::fx_surface_destroy(&mut e);
                }
                if rg == 0 {
                    let _ = trixie_irongfx::fx_surface_destroy(&mut g);
                }
            }

            // 6c7) limite de superficies simultaneas: cria ate'
            // falhar (honesto), destroi tudo, recria 1.
            {
                let mut created: [FxSurface; 16] = unsafe { core::mem::zeroed() };
                let mut n = 0usize;
                let mut i = 0usize;
                while i < 16 {
                    if trixie_irongfx::fx_surface_create2(&mut created[i], 48, 48, FX_FMT_ARGB8888) != 0 {
                        break;
                    }
                    n += 1;
                    i += 1;
                }
                let mut j = 0usize;
                while j < n {
                    let _ = trixie_irongfx::fx_surface_destroy(&mut created[j]);
                    j += 1;
                }
                let mut one: FxSurface = core::mem::zeroed();
                let again = trixie_irongfx::fx_surface_create2(&mut one, 48, 48, FX_FMT_ARGB8888) == 0;
                if again {
                    let _ = trixie_irongfx::fx_surface_destroy(&mut one);
                }
                let ok = n >= 8 && again;
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST maxsurf=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok {
                    fail = true;
                }
                ln.s(b" n=");
                ln.dec(n as u64);
                ln.emit();
            }

            // 6c8) 1.2/RCS: caps bit1 + fila RCS + DRAW_QUAD
            // texturizado (submit direto e helper fx_draw_quad).
            // Sem bit RCS (QEMU/Bochs, ou ring nao subiu): skip
            // honesto, nao reprova. Com bit: desenhou errado = fail.
            {
                let rcs_up = caps.engines & 2 != 0
                    && caps.reserved[0] & trixie_irongfx::FX_CAPS_FLAG_DRAW_QUAD != 0;
                let mut ok = false;
                let mut ran = false;
                let mut dbg_rc = 0i32;
                let mut dbg_help = 0i32;
                let mut dbg_tl = 0u32;
                let mut dbg_br = 0u32;
                if rcs_up {
                    let mut tex: FxSurface = core::mem::zeroed();
                    let mut dst: FxSurface = core::mem::zeroed();
                    if trixie_irongfx::fx_surface_create2(&mut tex, 64, 64, FX_FMT_ARGB8888) == 0
                        && trixie_irongfx::fx_surface_create2(&mut dst, 64, 64, FX_FMT_ARGB8888) == 0
                    {
                        trixie_irongfx::fx_fill(&mut tex, 0, 0, 32, 32, 0xFF0000);
                        trixie_irongfx::fx_fill(&mut tex, 32, 0, 32, 32, 0x00FF00);
                        trixie_irongfx::fx_fill(&mut tex, 0, 32, 32, 32, 0x0000FF);
                        trixie_irongfx::fx_fill(&mut tex, 32, 32, 32, 32, 0xFFFF00);
                        trixie_irongfx::fx_fill(&mut dst, 0, 0, 64, 64, 0x111111);
                        let mut q: FxQueue = core::mem::zeroed();
                        if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_RCS) == 0 {
                            ran = true;
                            let op = FxOp {
                                op: trixie_irongfx::FX_OP_DRAW_QUAD,
                                dst_tid: dst.handle as i32, dx: 0, dy: 0,
                                src_tid: tex.handle as i32, sx: 0, sy: 0, w: 64, h: 64, color: 0,
                            };
                            let ok_submit = qsubmit_wait(&mut q, &op) == 0;
                            dbg_rc = if ok_submit { 0 } else { -1 };
                            // Poll de readback (coerencia de cache do
                            // mapeamento CPU pode atrasar a vista).
                            let mut ok_quad = false;
                            let mut tries = 0;
                            while tries < 20 && !ok_quad {
                                ok_quad = px(&dst, 4, 4) == 0xFF0000
                                    && px(&dst, 60, 4) == 0x00FF00
                                    && px(&dst, 4, 60) == 0x0000FF
                                    && px(&dst, 60, 60) == 0xFFFF00;
                                if !ok_quad {
                                    slp(100);
                                }
                                tries += 1;
                            }
                            // Helper: sub-retangulo tex(32,32,32,32)
                            // (amarelo) sobre o TL do dst — confere o
                            // enderecamento sx/sy do caminho da lib.
                            dbg_tl = px(&dst, 4, 4);
                            dbg_br = px(&dst, 60, 60);
                            dbg_help = trixie_irongfx::fx_draw_quad(&mut dst, 0, 0, &mut tex, 32, 32, 32, 32);
                            let ok_help = dbg_help == 0
                                && px(&dst, 4, 4) == 0xFFFF00
                                && px(&dst, 60, 60) == 0xFFFF00;
                            ok = ok_submit && ok_quad && ok_help;
                            let _ = trixie_irongfx::fx_queue_destroy(&mut q);
                        }
                        let _ = trixie_irongfx::fx_surface_destroy(&mut tex);
                        let _ = trixie_irongfx::fx_surface_destroy(&mut dst);
                    }
                }
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST rcs12=");
                if !rcs_up {
                    ln.s(b"skip");
                } else if ok {
                    ln.s(b"ok");
                } else {
                    ln.s(b"fail");
                    fail = true;
                }
                ln.emit();
                if rcs_up && !ok {
                    let _ = ran;
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST rcs12-dbg ran=");
                    d.s(if ran { b"1" } else { b"0" });
                    d.s(b" sub=");
                    d.s(if dbg_rc == 0 { b"ok" } else { b"FAIL" });
                    d.s(b" help=");
                    if dbg_help < 0 {
                        d.s(b"-");
                    }
                    d.dec(dbg_help.unsigned_abs() as u64);
                    d.s(b" TL=");
                    d.hex6(dbg_tl);
                    d.s(b" BR=");
                    d.hex6(dbg_br);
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
                let mut q: FxQueue = core::mem::zeroed();
                let mut ok = false;
                if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                    // Re-copia A->desktop a cada tentativa: se o
                    // servidor ainda esta' no draw inicial, o
                    // wallpaper pode cobrir a regiao entre a copia
                    // e a leitura (HW #945: scan perdia p/ o startup).
                    let mut tries = 0;
                    while tries < 30 && !ok {
                        let op1 = FxOp {
                            op: 1 /* COPY */, dst_tid: -2, dx: 8, dy: 120,
                            src_tid: a.handle as i32, sx: 0, sy: 0, w: 64, h: 64, color: 0,
                        };
                        let op2 = FxOp {
                            op: 1 /* COPY */, dst_tid: b.handle as i32, dx: 0, dy: 0,
                            src_tid: -3, sx: 8, sy: 120, w: 64, h: 64, color: 0,
                        };
                        ok = qsubmit_wait(&mut q, &op1) == 0
                            && qsubmit_wait(&mut q, &op2) == 0
                            && px(&b, 4, 4) == 0xFF0000
                            && px(&b, 60, 60) == 0xFFFF00;
                        if !ok {
                            slp(100);
                        }
                        tries += 1;
                    }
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

            // 6g) JANELA REAL (composicao do servidor): padrao em
            // quadrantes na propria janela -> present -> le de volta
            // do frontbuffer na posicao conteudo. E' o caminho que
            // fragmentava em HW e o scan de superficie nao via.
            if windowed {
                // Sinal visivel imediato de que a suite de janela
                // esta' rodando (mesmo se um item travar depois).
                trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x101418);
                trixie_irongfx::fx_text(
                    &mut ws,
                    40,
                    60,
                    b"GPUTEST RODANDO...\0".as_ptr(),
                    0xFFFFFF,
                    0x101418,
                );
                trixie_irongfx::fx_present(&mut ws);
                slp(120);
                let tid = sc(44, 0, 0, 0, 0, 0, 0) as i32;
                let mut wn = WinInfo {
                    tid: 0, x: 0, y: 0, w: 0, h: 0, wx: 0, wy: 0, ww: 0, wh: 0,
                    title: [0; 48], minimized: 0, dirty: 0, maximized: 0,
                    rx: 0, ry: 0, rw: 0, rh: 0,
                };
                let have_geo = my_geo(tid, &mut wn);
                let qw = if ws.w > 0 { (ws.w / 2) as i32 } else { 0 };
                let qh = if ws.h > 0 { (ws.h / 2) as i32 } else { 0 };
                let draw_quad = |s8: &mut FxSurface| {
                    let w2 = (s8.w / 2) as i32;
                    let h2 = (s8.h / 2) as i32;
                    let wf = s8.w as i32;
                    let hf = s8.h as i32;
                    trixie_irongfx::fx_fill(s8, 0, 0, w2, h2, 0xFF0000);
                    trixie_irongfx::fx_fill(s8, w2, 0, wf - w2, h2, 0x00FF00);
                    trixie_irongfx::fx_fill(s8, 0, h2, w2, hf - h2, 0x0000FF);
                    trixie_irongfx::fx_fill(s8, w2, h2, wf - w2, hf - h2, 0xFFFF00);
                };
                let mut q: FxQueue = core::mem::zeroed();
                let qok = trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0;

                // winbuf: conteudo da propria janela lido pela fila
                // (src_tid=0). Se isto falha, o desenho nao pousou no
                // winbuf; se passa mas winback falha, e' o servidor.
                {
                    draw_quad(&mut ws);
                    trixie_irongfx::fx_present(&mut ws);
                    slp(150);
                    let mut ok = false;
                    let (mut g1, mut g4) = (0u32, 0u32);
                    if qok && ws.w > 48 && ws.h > 48 {
                        g1 = sample_copy(&mut q, &b, 0, 10, 10);
                        g4 = sample_copy(&mut q, &b, 0, ws.w as i32 - 18, ws.h as i32 - 18);
                        ok = g1 == 0xFF0000 && g4 == 0xFFFF00;
                    }
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST winbuf=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok {
                        fail = true;
                    }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST winbuf-dbg TL=");
                        d.hex6(g1);
                        d.s(b" BR=");
                        d.hex6(g4);
                        d.emit();
                    }
                }

                // winquad: padrao completo + readback front e back.
                {
                    draw_quad(&mut ws);
                    trixie_irongfx::fx_present(&mut ws);
                    slp(350);
                    let mut okf = false;
                    let mut okb = false;
                    let (mut g1, mut g2, mut g3, mut g4) = (0u32, 0u32, 0u32, 0u32);
                    if have_geo && qok && qw > 24 && qh > 24 {
                        g1 = poll_sample(&mut q, &b, -3, wn.x + 10, wn.y + 10, 0xFF0000);
                        g2 = poll_sample(&mut q, &b, -3, wn.x + ws.w as i32 - 18, wn.y + 10, 0x00FF00);
                        g3 = poll_sample(&mut q, &b, -3, wn.x + 10, wn.y + ws.h as i32 - 18, 0x0000FF);
                        g4 = poll_sample(&mut q, &b, -3, wn.x + ws.w as i32 - 18, wn.y + ws.h as i32 - 18, 0xFFFF00);
                        okf = g1 == 0xFF0000 && g2 == 0x00FF00 && g3 == 0x0000FF && g4 == 0xFFFF00;
                        let b1 = poll_sample(&mut q, &b, -2, wn.x + 10, wn.y + 10, 0xFF0000);
                        let b4 = poll_sample(&mut q, &b, -2, wn.x + ws.w as i32 - 18, wn.y + ws.h as i32 - 18, 0xFFFF00);
                        okb = b1 == 0xFF0000 && b4 == 0xFFFF00;
                    }
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST winquad=");
                    ln.s(if okf { b"ok" } else { b"fail" });
                    if !okf {
                        fail = true;
                    }
                    ln.s(b" winback=");
                    ln.s(if okb { b"ok" } else { b"fail" });
                    ln.emit();
                    if !okf {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST winquad-dbg TL=");
                        d.hex6(g1);
                        d.s(b" TR=");
                        d.hex6(g2);
                        d.s(b" BL=");
                        d.hex6(g3);
                        d.s(b" BR=");
                        d.hex6(g4);
                        d.emit();
                    }
                }

                // winclip: fill so' fora do clip nao pode vazar p/
                // a janela; dentro do clip altera so' o recorte.
                {
                    trixie_irongfx::fx_set_clip(&mut ws, 0, 0, qw, ws.h as i32);
                    trixie_irongfx::fx_fill(&mut ws, qw, 0, ws.w as i32 - qw, ws.h as i32, 0xFF00FF);
                    trixie_irongfx::fx_fill(&mut ws, 0, 0, qw, qh, 0xEEEEEE);
                    trixie_irongfx::fx_reset_clip(&mut ws);
                    trixie_irongfx::fx_present(&mut ws);
                    // winclip-wb: o fill clipado pousou no winbuf?
                    // (separa lib/pend do servidor/flip)
                    {
                        let wbv = sample_copy(&mut q, &b, 0, 10, 10);
                        let mut ln = Line::new();
                        ln.s(b"[KLOG] GPUTEST winclip-wb=");
                        ln.hex6(wbv);
                        ln.emit();
                    }
                    slp(300);
                    let mut ok = false;
                    let (mut g1, mut g4) = (0u32, 0u32);
                    if have_geo && qok && qw > 24 {
                        g1 = poll_sample(&mut q, &b, -3, wn.x + 10, wn.y + 10, 0xFF0000);
                        g4 = poll_sample(&mut q, &b, -3, wn.x + ws.w as i32 - 18, wn.y + ws.h as i32 - 18, 0xFFFF00);
                        ok = g1 == 0xEEEEEE && g4 == 0xFFFF00;
                    }
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST winclip=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok {
                        fail = true;
                    }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST winclip-dbg in=");
                        d.hex6(g1);
                        d.s(b" out=");
                        d.hex6(g4);
                        d.emit();
                    }
                }

                // winpresentrect: mudanca parcial via present_rect
                // altera so' o retangulo no frontbuffer.
                {
                    draw_quad(&mut ws);
                    trixie_irongfx::fx_present(&mut ws);
                    slp(250);
                    trixie_irongfx::fx_fill(&mut ws, 16, 16, 20, 20, 0xFFFFFF);
                    trixie_irongfx::fx_present_rect(&mut ws, 16, 16, 20, 20);
                    slp(300);
                    let mut ok = false;
                    let (mut g1, mut g2) = (0u32, 0u32);
                    if have_geo && qok {
                        g1 = poll_sample(&mut q, &b, -3, wn.x + 22, wn.y + 22, 0xFFFFFF);
                        g2 = poll_sample(&mut q, &b, -3, wn.x + 60, wn.y + 60, 0xFF0000);
                        ok = g1 == 0xFFFFFF && g2 == 0xFF0000;
                    }
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST winrect=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok {
                        fail = true;
                    }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST winrect-dbg in=");
                        d.hex6(g1);
                        d.s(b" out=");
                        d.hex6(g2);
                        d.emit();
                    }
                }

                // winmove: move a propria janela (syscall 64),
                // redesenha/apresenta e confere na posicao nova;
                // a posicao antiga nao pode mais mostrar o padrao.
                {
                    draw_quad(&mut ws);
                    trixie_irongfx::fx_present(&mut ws);
                    slp(250);
                    let mut ok = false;
                    let mut old_gone = false;
                    let mut g1 = 0u32;
                    if have_geo && qok {
                        let rc = sc(64, tid as i64, (wn.wx + 48) as i64, (wn.wy + 24) as i64, 0, 0, 0);
                        slp(200);
                        let mut wn2 = wn;
                        if rc == 0 && my_geo(tid, &mut wn2) {
                            trixie_irongfx::fx_present(&mut ws);
                            slp(350);
                            g1 = poll_sample(&mut q, &b, -3, wn2.x + 10, wn2.y + 10, 0xFF0000);
                            let gold = sample_copy(&mut q, &b, -3, wn.x + 10, wn.y + 10);
                            ok = g1 == 0xFF0000;
                            old_gone = gold != 0xFF0000;
                            wn = wn2;
                        }
                    }
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST winmove=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok {
                        fail = true;
                    }
                    ln.s(b" old=");
                    ln.s(if old_gone { b"gone" } else { b"STALE" });
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST winmove-dbg got=");
                        d.hex6(g1);
                        d.emit();
                    }
                }

                // wake: latencia do present ate' o frontbuffer
                // mostrar a mudanca. Com o wake-on-damage do kernel
                // o servidor acorda na hora (<<500ms); sem ele, so'
                // no timeout de 1s do get_event (HW #941: ~6s).
                {
                    trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x123123);
                    let t0 = sc(18, 0, 0, 0, 0, 0, 0) as u64;
                    trixie_irongfx::fx_present(&mut ws);
                    let mut got = 0xFFFF_FFFEu32;
                    let mut found = false;
                    let mut i = 0;
                    while i < 100 {
                        got = sample_copy(&mut q, &b, -3, wn.x + 12, wn.y + 12);
                        if got == 0x123123 {
                            found = true;
                            break;
                        }
                        slp(20);
                        i += 1;
                    }
                    let t1 = sc(18, 0, 0, 0, 0, 0, 0) as u64;
                    let dtms = t1.wrapping_sub(t0).wrapping_mul(10);
                    let ok = found && dtms < 500;
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST wake=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok {
                        fail = true;
                    }
                    ln.s(b" dtms=");
                    ln.dec(dtms);
                    ln.emit();
                    if !found {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST wake-dbg got=");
                        d.hex6(got);
                        d.emit();
                    }
                }

                // winresize: encolhe (syscall 66), remaps via
                // fx_check, redesenha e confere; restaura e repete.
                {
                    let (owx, owy, oww, owh) = (wn.wx, wn.wy, wn.ww, wn.wh);
                    let mut ok = false;
                    let mut g1 = 0u32;
                    if have_geo && qok && oww > 420 && owh > 340 {
                        let rc = sc(66, tid as i64, owx as i64, owy as i64, (oww - 240) as i64, (owh - 180) as i64, 0);
                        slp(250);
                        if rc == 0 {
                            trixie_irongfx::fx_check(&mut ws);
                            // O fx_map acima desmapeia a arena inteira:
                            // B (usada no sample_copy) precisa nascer de
                            // novo antes de qualquer leitura pelo VA.
                            let _ = trixie_irongfx::fx_surface_destroy(&mut b);
                            let _ = trixie_irongfx::fx_surface_create2(
                                &mut b,
                                64,
                                64,
                                FX_FMT_DEPTH24,
                            );
                            let mut wn2 = wn;
                            if my_geo(tid, &mut wn2)
                                && ws.mapped != 0
                                && !ws.base.is_null()
                                && ws.w > 48
                                && ws.h > 48
                            {
                                draw_quad(&mut ws);
                                trixie_irongfx::fx_present(&mut ws);
                                slp(350);
                                g1 = poll_sample(&mut q, &b, -3, wn2.x + 10, wn2.y + 10, 0xFF0000);
                                let g4 = poll_sample(&mut q, &b, -3, wn2.x + ws.w as i32 - 18, wn2.y + ws.h as i32 - 18, 0xFFFF00);
                                ok = g1 == 0xFF0000 && g4 == 0xFFFF00;
                                wn = wn2;
                            }
                        }
                        // restaura o tamanho original p/ a janela ficar utilizavel
                        let _ = sc(66, tid as i64, owx as i64, owy as i64, oww as i64, owh as i64, 0);
                        slp(250);
                        trixie_irongfx::fx_check(&mut ws);
                        if ws.mapped != 0 {
                            draw_quad(&mut ws);
                            trixie_irongfx::fx_present(&mut ws);
                        }
                        slp(300);
                        // O fx_map do fx_check desmapeia a arena inteira
                        // do chamador: A/B ficam pendurados (VA morto).
                        // Recria as duas p/ os itens seguintes (stress).
                        let _ = trixie_irongfx::fx_surface_destroy(&mut a);
                        let _ = trixie_irongfx::fx_surface_destroy(&mut b);
                        let _ = trixie_irongfx::fx_surface_create2(&mut a, 64, 64, FX_FMT_ARGB8888);
                        let _ = trixie_irongfx::fx_surface_create2(&mut b, 64, 64, FX_FMT_DEPTH24);
                    }
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST winresize=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok {
                        fail = true;
                    }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST winresize-dbg got=");
                        d.hex6(g1);
                        d.emit();
                    }
                }

                // 6h1) repeticao estatica: apresentar 4x sem desenhar
                // nada nao pode mudar o que o scanout mostra.
                {
                    trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x3366AA);
                    trixie_irongfx::fx_present(&mut ws);
                    let (mut g0, mut g1, mut g4) = (0u32, 0u32, 0u32);
                    if have_geo && qok {
                        g0 = poll_sample(&mut q, &b, -3, wn.x + 40, wn.y + 40, 0x3366AA);
                        for _ in 0..3 {
                            trixie_irongfx::fx_present(&mut ws);
                            slp(33);
                        }
                        g1 = sample_copy(&mut q, &b, -3, wn.x + 40, wn.y + 40);
                        g4 = sample_copy(&mut q, &b, -3, wn.x + 200, wn.y + 120);
                        if g4 == 0x3366AA { g4 = g1; } // segunda amostra util
                    }
                    let ok = g0 == 0x3366AA && g1 == 0x3366AA;
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST upd-static=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok { fail = true; }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST upd-static-dbg first=");
                        d.hex6(g0);
                        d.s(b" after=");
                        d.hex6(g1);
                        d.emit();
                    }
                }
                // 6h2) incremental: 2 presents parciais; a 2a copia
                // nao pode apagar o que a 1a apresentou.
                {
                    trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x101010);
                    trixie_irongfx::fx_present(&mut ws);
                    slp(50);
                    let half = (ws.w / 2) as i32;
                    trixie_irongfx::fx_fill(&mut ws, 0, 0, half, ws.h as i32, 0xAA0000);
                    trixie_irongfx::fx_present(&mut ws);
                    slp(50);
                    trixie_irongfx::fx_fill(&mut ws, half, 0, ws.w as i32 - half, ws.h as i32, 0x00AA00);
                    trixie_irongfx::fx_present(&mut ws);
                    let (mut gl, mut gr) = (0u32, 0u32);
                    if have_geo && qok {
                        gl = poll_sample(&mut q, &b, -3, wn.x + 8, wn.y + 8, 0xAA0000);
                        gr = poll_sample(&mut q, &b, -3, wn.x + ws.w as i32 - 16, wn.y + 8, 0x00AA00);
                    }
                    let ok = gl == 0xAA0000 && gr == 0x00AA00;
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST upd-incr=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok { fail = true; }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST upd-incr-dbg L=");
                        d.hex6(gl);
                        d.s(b" R=");
                        d.hex6(gr);
                        d.emit();
                    }
                }
                // 6h3) corrida present x desenho: present retorna e
                // ja sobrescrevemos; o front final tem de ser o
                // ultimo conteudo, nunca uma mistura.
                {
                    for yy in (0..ws.h as i32).step_by(16) {
                        for xx in (0..ws.w as i32).step_by(16) {
                            let c = if ((xx / 16) + (yy / 16)) & 1 == 0 { 0xFF0000 } else { 0x00FF00 };
                            trixie_irongfx::fx_fill(&mut ws, xx, yy, 16, 16, c);
                        }
                    }
                    trixie_irongfx::fx_present(&mut ws);
                    trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x0000FF);
                    trixie_irongfx::fx_present(&mut ws);
                    let (mut g1, mut g2, mut g3) = (0u32, 0u32, 0u32);
                    if have_geo && qok {
                        g1 = poll_sample(&mut q, &b, -3, wn.x + 20, wn.y + 20, 0x0000FF);
                        g2 = sample_copy(&mut q, &b, -3, wn.x + 60, wn.y + 60);
                        g3 = sample_copy(&mut q, &b, -3, wn.x + 120, wn.y + 90);
                    }
                    let ok = g1 == 0x0000FF && g2 == 0x0000FF && g3 == 0x0000FF;
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST upd-race=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok { fail = true; }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST upd-race-dbg a=");
                        d.hex6(g1);
                        d.s(b" b=");
                        d.hex6(g2);
                        d.s(b" c=");
                        d.hex6(g3);
                        d.emit();
                    }
                }
                // 6h3b) desenho sem present nao pode vazar: simula o
            // Monitor (pinta o fundo inteiro, depois os detalhes, e
            // apresenta). Entre o fundo e o present o compositor
            // so' pode ver o frame APRESENTADO anterior.
            {
                trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x112233);
                trixie_irongfx::fx_present(&mut ws);
                let mut a0 = 0u32;
                if have_geo && qok {
                    a0 = poll_sample(&mut q, &b, -3, wn.x + 40, wn.y + 40, 0x112233);
                }
                // "redesenho do Monitor": fundo novo SEM present,
                // amostrando VARIAS vezes durante o redesenho (o
                // Monitor roda continuo; uma leitura unica nao pega
                // o meio). Qualquer amostra != A e' vazamento.
                trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x445566);
                let mut b1 = 0u32;
                for k in 0..4 {
                    // pedacos do "grafico" desenhados entre amostras
                    trixie_irongfx::fx_fill(&mut ws, 20 + k * 40, 30, 24, 80, 0x778899);
                    slp(40);
                    let v = if have_geo && qok {
                        sample_copy(&mut q, &b, -3, wn.x + 40, wn.y + 40)
                    } else { 0 };
                    if k == 0 {
                        b1 = v;
                    } else if v != b1 {
                        b1 = 0xBADBAD;
                    }
                }
                // restaura
                trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x112233);
                trixie_irongfx::fx_present(&mut ws);
                let ok = a0 == 0x112233 && b1 != 0x445566;
                let mut ln = Line::new();
                ln.s(b"[KLOG] GPUTEST upd-partial=");
                ln.s(if ok { b"ok" } else { b"fail" });
                if !ok { fail = true; }
                ln.emit();
                if !ok {
                    let mut d = Line::new();
                    d.s(b"[KLOG] GPUTEST upd-partial-dbg presented=");
                    d.hex6(a0);
                    d.s(b" leaked=");
                    d.hex6(b1);
                    d.emit();
                }
            }

            // 6h4) rajada: varios presents seguidos; vence o ultimo.
                {
                    let cores = [0x111111u32, 0x222222, 0x333333, 0x444444, 0x555555, 0x666666, 0x777777, 0x888888];
                    for c in cores {
                        trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, c);
                        trixie_irongfx::fx_present(&mut ws);
                    }
                    let mut g = 0u32;
                    if have_geo && qok {
                        g = poll_sample(&mut q, &b, -3, wn.x + 40, wn.y + 40, 0x888888);
                    }
                    let ok = g == 0x888888;
                    let mut ln = Line::new();
                    ln.s(b"[KLOG] GPUTEST upd-burst=");
                    ln.s(if ok { b"ok" } else { b"fail" });
                    if !ok { fail = true; }
                    ln.emit();
                    if !ok {
                        let mut d = Line::new();
                        d.s(b"[KLOG] GPUTEST upd-burst-dbg got=");
                        d.hex6(g);
                        d.emit();
                    }
                }
                if qok {
                    let _ = trixie_irongfx::fx_queue_destroy(&mut q);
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
        // Mensagem VISIVEL de concluido na propria janela: fundo
        // escuro, moldura verde (pass) ou vermelha (fail) e texto.
        if windowed {
            let cor = if fail { 0xFF4040 } else { 0x40FF70 };
            trixie_irongfx::fx_fill(&mut ws, 0, 0, ws.w as i32, ws.h as i32, 0x101418);
            trixie_irongfx::fx_rect(
                &mut ws,
                6,
                6,
                (ws.w as i32 - 12).max(0),
                (ws.h as i32 - 12).max(0),
                cor,
            );
            trixie_irongfx::fx_text(
                &mut ws,
                40,
                60,
                b"GPUTEST CONCLUIDO\0".as_ptr(),
                0xFFFFFF,
                0x101418,
            );
            trixie_irongfx::fx_text(
                &mut ws,
                40,
                100,
                if fail {
                    b"RESULTADO: FAIL - ver boot.log\0".as_ptr()
                } else {
                    b"RESULTADO: PASS\0".as_ptr()
                },
                cor,
                0x101418,
            );
            trixie_irongfx::fx_present(&mut ws);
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

// Gera o `_start` naked (opt-in) ligado ao rt0 compartilhado da IronUI.
ironui::entry!(app_main);
