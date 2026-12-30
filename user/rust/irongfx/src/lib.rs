//! libirongfx em Rust — porta completa (1:1) de `user/libirongfx.c`.
//!
//! Mesma ABI C (`fx_*`, `fx_surface_t`/`fx_caps_t` repr(C) com o
//! layout do header), mesmas decisões: superfícies mapeadas por
//! handle, damage pending->current por lista, fills grandes via
//! fila BCS com flush antes de escrita CPU, texto PSF2 com
//! fallback font8x16, BMP com bilinear em userspace (desktop
//! kind=1 segue pelo cache do kernel, como no C) e os `mem*`
//! com dispatch SSE2/AVX2 que os apps linkam sem libc.
//! O kernel não muda: tudo continua via syscalls 11-99 de `sys.h`,
//! aqui via asm `syscall` (mesma convenção do logsvc).
#![no_std]

use core::arch::asm;
use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    // Panic em ring3 nao pode virar spin eterno (janela fantasma):
    // loga no serial (syscall 1) e encerra a task via syscall 0 (exit 101).
    unsafe {
        sys_write(b"[PANIC] irongfx: exit(101)\n\0".as_ptr());
        sc(0, 101, 0, 0, 0, 0, 0);
    }
    // Fallback inalcancavel se a syscall de exit retornar (pause e' legal em ring3).
    loop {
        unsafe { asm!("pause", options(nomem, nostack)) }
    }
}

mod font;
use font::FONT8X16;

// ---------- layouts da ABI (conferidos contra libirongfx.h/sys.h) ----------

pub const FX_DMG_MAX: usize = 16;
pub const FX_OK: i32 = 0;
pub const FX_ERR_INVAL: i32 = -1;
pub const FX_ERR_NOMEM: i32 = -2;
pub const FX_ERR_STATE: i32 = -4;
pub const FX_ERR_NOTSUP: i32 = -5;
pub const FX_ERR_TIMEOUT: i32 = -6;
pub const FX_ENGINE_BCS: i32 = 0;
/// Engine 3D (RCS): fila existe so' com o bit1 de `caps.engines`.
pub const FX_ENGINE_RCS: i32 = 1;
/// Mascara `FxCaps.engines`: bit0=BCS, bit1=RCS.
pub const FX_ENGINES_BCS: u32 = 1;
pub const FX_ENGINES_RCS: u32 = 2;
/// Flags `FxCaps.reserved[0]` (1.2): bit0 RCS pronto, bit1 op DRAW_QUAD.
pub const FX_CAPS_FLAG_RCS: u32 = 1;
pub const FX_CAPS_FLAG_DRAW_QUAD: u32 = 2;
pub const FX_FMT_ARGB8888: u32 = 1;
pub const FX_FMT_RGB888: u32 = 2;
/// Profundidade 24 (storage 4B/pixel como as demais): superficie de
/// render target preparatoria p/ o backend 3D futuro. O BCS nao a
/// usa como fonte/destino util hoje — criada via fx_surface_create2.
pub const FX_FMT_DEPTH24: u32 = 3;
pub const FX_OP_COPY: u32 = 1;
pub const FX_OP_FILL: u32 = 2;
/// Swap de buffer do cliente: copia a regiao da propria superficie
/// p/ o backbuffer do desktop na posicao da janela (o kernel traduz
/// wx/wy). Modelo compositor: o app apresenta, o servidor so flipa.
pub const FX_OP_PRESENT: u32 = 3;
/// 1.2: quad texturizado via fila RCS (dst ARGB8888). Submit sincrono:
/// retorna so' com o desenho concluido (fence_out=0).
pub const FX_OP_DRAW_QUAD: u32 = 4;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FxRect {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
}

#[repr(C)]
pub struct FxSurface {
    pub base: *mut u8,
    pub w: u32,
    pub h: u32,
    pub pitch: u32,
    pub bpp: u32,
    pub gen: u32,
    pub mapped: i32,
    pub gpu: i32,
    pub kind: i32,
    pub handle: u32,
    pub format: u32,
    pub clip_on: i32,
    pub cx: i32,
    pub cy: i32,
    pub cw: i32,
    pub ch: i32,
    pub pend: [FxRect; FX_DMG_MAX],
    pub npend: i32,
    pub cur: [FxRect; FX_DMG_MAX],
    pub ncur: i32,
    pub dmg_on: i32,
    pub dx0: i32,
    pub dy0: i32,
    pub dx1: i32,
    pub dy1: i32,
    pub cur_on: i32,
    pub ux0: i32,
    pub uy0: i32,
    pub ux1: i32,
    pub uy1: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FxCaps {
    pub mapped: i32,
    pub gpu_surface: i32,
    pub gpu_copy: i32,
    pub async_submit: i32,
    pub max_surf_w: i32,
    pub max_surf_h: i32,
    pub surfaces: i32,
    pub formats: u32,
    pub abi_major: u32,
    pub abi_minor: u32,
    pub engines: u32,
    pub max_queues: u32,
    pub reserved: [u32; 1],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FxQueue {
    pub handle: u32,
    pub engine: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FxOp {
    pub op: u32,
    pub dst_tid: i32,
    pub dx: i32,
    pub dy: i32,
    pub src_tid: i32,
    pub sx: i32,
    pub sy: i32,
    pub w: i32,
    pub h: i32,
    pub color: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FxInfo {
    va: u64,
    w: u32,
    h: u32,
    pitch: u32,
    gpu: u32,
    gen: u32,
    bpp: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FbInfo {
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FxCaps2 {
    abi_major: u32,
    abi_minor: u32,
    engines: u32,
    max_queues: u32,
    max_surf_w: u32,
    max_surf_h: u32,
    formats: u32,
    reserved: [u32; 2],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FxSubmit {
    version: u32,
    nops: u32,
    ops: u64,
    cmdbuf: u64,
    cmdlen: u32,
    fence_out: u32,
    pad: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FxSurfDesc {
    w: u32,
    h: u32,
    format: u32,
    flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FxCopyDesc {
    dst_tid: i32,
    dx: i32,
    dy: i32,
    src_tid: i32,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
}

// ---------- syscalls (mesma convenção de user/sys.h) ----------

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
            options(att_syntax, nostack),
        );
    }
    ret
}
unsafe fn sys_write(s: *const u8) -> i64 { unsafe { sc(1, s as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fb_info(o: *mut FbInfo) -> i64 { unsafe { sc(10, o as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fb_clear(c: u32) -> i64 { unsafe { sc(11, c as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fill(x: i32, y: i32, w: i32, h: i32, c: u32) -> i64 { unsafe { sc(12, x as i64, y as i64, w as i64, h as i64, c as i64, 0) } }
unsafe fn sys_rect(x: i32, y: i32, w: i32, h: i32, c: u32) -> i64 { unsafe { sc(13, x as i64, y as i64, w as i64, h as i64, c as i64, 0) } }
unsafe fn sys_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i64 { unsafe { sc(14, x as i64, y as i64, s as i64, fg as i64, bg as i64, 0) } }
unsafe fn sys_present() -> i64 { unsafe { sc(15, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_put_pixel(x: i32, y: i32, c: u32) -> i64 { unsafe { sc(19, x as i64, y as i64, c as i64, 0, 0, 0) } }
unsafe fn sys_draw_bmp(path: *const u8, x: i32, y: i32) -> i64 { unsafe { sc(20, path as i64, x as i64, y as i64, 0, 0, 0) } }
unsafe fn sys_vfs_read(path: *const u8, buf: *mut u8, max: usize) -> i64 { unsafe { sc(30, path as i64, buf as i64, max as i64, 0, 0, 0) } }
unsafe fn sys_win_blit(tid: i32) -> i64 { unsafe { sc(61, tid as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_draw_bmp_scaled(path: *const u8, x: i32, y: i32, w: i32, h: i32, r: i32) -> i64 {
    unsafe { sc(67, path as i64, x as i64, y as i64, w as i64, h as i64, r as i64) }
}
unsafe fn sys_fb_set_clip(x: i32, y: i32, w: i32, h: i32) -> i64 { unsafe { sc(71, x as i64, y as i64, w as i64, h as i64, 0, 0) } }
unsafe fn sys_fb_reset_clip() -> i64 { unsafe { sc(72, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_fx_map(o: *mut FxInfo) -> i64 { unsafe { sc(81, o as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fx_damage(x: i32, y: i32, w: i32, h: i32) -> i64 { unsafe { sc(83, x as i64, y as i64, w as i64, h as i64, 0, 0) } }
unsafe fn sys_fx_copy_gpu(d: *const FxCopyDesc) -> i64 { unsafe { sc(84, d as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fx_warm_bmp(path: *const u8, w: i32, h: i32) -> i64 { unsafe { sc(86, path as i64, w as i64, h as i64, 0, 0, 0) } }
unsafe fn sys_fx_map_desktop(o: *mut FxInfo) -> i64 { unsafe { sc(88, o as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fx_desktop_present(hnd: u32, x: i32, y: i32, w: i32, h: i32) -> i64 {
    unsafe { sc(89, hnd as i64, x as i64, y as i64, w as i64, h as i64, 0) }
}
unsafe fn sys_fx_surf_create(w: i32, h: i32, o: *mut FxInfo) -> i64 { unsafe { sc(92, w as i64, h as i64, 0, o as i64, 0, 0) } }
unsafe fn sys_fx_surf_destroy(hnd: u32) -> i64 { unsafe { sc(93, hnd as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fx_caps_query(o: *mut FxCaps2) -> i64 { unsafe { sc(94, o as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fx_queue_create(engine: i32, out: *mut u32) -> i64 { unsafe { sc(95, engine as i64, out as i64, 0, 0, 0, 0) } }
unsafe fn sys_fx_queue_destroy(hnd: u32) -> i64 { unsafe { sc(96, hnd as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fx_queue_submit(hnd: u32, s: *const FxSubmit) -> i64 { unsafe { sc(97, hnd as i64, s as i64, 0, 0, 0, 0) } }
unsafe fn sys_fx_fence_wait(hnd: u32, seq: u32, timeout_ms: u32) -> i64 {
    unsafe { sc(98, hnd as i64, seq as i64, timeout_ms as i64, 0, 0, 0) }
}
unsafe fn sys_fx_surf_create2(d: *const FxSurfDesc, o: *mut FxInfo) -> i64 { unsafe { sc(99, d as i64, o as i64, 0, 0, 0, 0) } }

// ---------- CPUID + mem* (exportados: apps linkam sem libc) ----------

use core::sync::atomic::{AtomicI32, Ordering};
static FX_LVL: AtomicI32 = AtomicI32::new(-1);

unsafe fn cpuid(leaf: u32, sub: u32) -> (u32, u32, u32, u32) {
    let (a, b, c, d): (u32, u32, u32, u32);
    unsafe {
        asm!(
            "push rbx",
            "mov eax, {leaf:e}",
            "mov ecx, {sub:e}",
            "cpuid",
            "mov {a:e}, eax",
            "mov {b:e}, ebx",
            "mov {c:e}, ecx",
            "mov {d:e}, edx",
            "pop rbx",
            leaf = in(reg) leaf,
            sub = in(reg) sub,
            a = out(reg) a,
            b = out(reg) b,
            c = out(reg) c,
            d = out(reg) d,
            out("rax") _,
            out("rcx") _,
            out("rdx") _,
        );
    }
    (a, b, c, d)
}

fn fx_cpu_level() -> i32 {
    let cur = FX_LVL.load(Ordering::Relaxed);
    if cur >= 0 {
        return cur;
    }
    let mut lvl: i32 = 0;
    unsafe {
        // rbx nao pode ser operando asm (reservado pelo LLVM): push/pop em volta
        let (maxleaf, _b, _c, _d) = cpuid(0, 0);
        if maxleaf >= 1 {
            let (_eax, _b1, ecx, edx) = cpuid(1, 0);
            if (edx >> 26) & 1 != 0 {
                lvl = 1;
                if ((ecx >> 27) & 1 != 0) && ((ecx >> 28) & 1 != 0) && maxleaf >= 7 {
                    let (_a7, ebx7, _c7, _d7) = cpuid(7, 0);
                    if (ebx7 >> 5) & 1 != 0 {
                        let xlo: u32;
                        asm!("mov ecx, 0", "xgetbv", "mov {a:e}, eax",
                             a = out(reg) xlo, out("rax") _, out("rcx") _, out("rdx") _);
                        if xlo & 6 == 6 {
                            lvl = 2;
                        }
                    }
                }
            }
        }
    }
    FX_LVL.store(lvl, Ordering::Relaxed);
    lvl
}

unsafe fn byte_rd(p: *const u8, i: usize) -> u8 {
    unsafe { core::ptr::read_volatile(p.add(i)) }
}
unsafe fn byte_wr(p: *mut u8, i: usize, v: u8) {
    unsafe { core::ptr::write_volatile(p.add(i), v) }
}

unsafe fn memcpy_sse2(dd: *mut u8, ss: *const u8, n: usize) {
    let mut i = 0usize;
    while i + 16 <= n {
        unsafe {
            asm!("movdqu ({s}), %xmm0", "movdqu %xmm0, ({d})",
                 d = in(reg) dd.add(i), s = in(reg) ss.add(i),
                 out("xmm0") _, options(att_syntax, nostack));
        }
        i += 16;
    }
    while i < n {
        unsafe { byte_wr(dd, i, byte_rd(ss, i)) };
        i += 1;
    }
}
unsafe fn memcpy_avx2(dd: *mut u8, ss: *const u8, n: usize) {
    let mut i = 0usize;
    while i + 32 <= n {
        unsafe {
            asm!("vmovdqu ({s}), %ymm0", "vmovdqu %ymm0, ({d})",
                 d = in(reg) dd.add(i), s = in(reg) ss.add(i),
                 out("ymm0") _, options(att_syntax, nostack));
        }
        i += 32;
    }
    unsafe { asm!("vzeroupper", options(att_syntax, nostack)) };
    if i + 16 <= n {
        unsafe {
            asm!("movdqu ({s}), %xmm0", "movdqu %xmm0, ({d})",
                 d = in(reg) dd.add(i), s = in(reg) ss.add(i),
                 out("xmm0") _, options(att_syntax, nostack));
        }
        i += 16;
    }
    while i < n {
        unsafe { byte_wr(dd, i, byte_rd(ss, i)) };
        i += 1;
    }
}

unsafe fn memcpy_impl(dd: *mut u8, ss: *const u8, n: usize) {
    let lvl = fx_cpu_level();
    if n >= 64 && lvl == 2 {
        unsafe { memcpy_avx2(dd, ss, n) };
    } else if n >= 32 && lvl >= 1 {
        unsafe { memcpy_sse2(dd, ss, n) };
    } else {
        let mut i = 0usize;
        while i < n {
            unsafe { byte_wr(dd, i, byte_rd(ss, i)) };
            i += 1;
        }
    }
}

#[no_mangle]
pub extern "C" fn memcpy(d: *mut u8, s: *const u8, n: usize) -> *mut u8 {
    unsafe { memcpy_impl(d, s, n) };
    d
}

unsafe fn memmove_impl(dd: *mut u8, ss: *const u8, n: usize) {
    let lvl = fx_cpu_level();
    if n >= 32 && lvl >= 1 {
        if dd <= ss as *mut u8 {
            if n >= 64 && lvl == 2 {
                unsafe { memcpy_avx2(dd, ss, n) };
            } else {
                unsafe { memcpy_sse2(dd, ss, n) };
            }
        } else {
            let mut i = n;
            while i >= 16 {
                i -= 16;
                unsafe {
                    asm!("movdqu ({s}), %xmm0", "movdqu %xmm0, ({d})",
                         d = in(reg) dd.add(i), s = in(reg) ss.add(i),
                         out("xmm0") _, options(att_syntax, nostack));
                }
            }
            while i > 0 {
                i -= 1;
                unsafe { byte_wr(dd, i, byte_rd(ss, i)) };
            }
        }
        return;
    }
    if dd < ss as *mut u8 {
        let mut i = 0usize;
        while i < n {
            unsafe { byte_wr(dd, i, byte_rd(ss, i)) };
            i += 1;
        }
    } else {
        let mut i = n;
        while i > 0 {
            i -= 1;
            unsafe { byte_wr(dd, i, byte_rd(ss, i)) };
        }
    }
}

#[no_mangle]
pub extern "C" fn memmove(d: *mut u8, s: *const u8, n: usize) -> *mut u8 {
    unsafe { memmove_impl(d, s, n) };
    d
}

#[no_mangle]
pub extern "C" fn memset(d: *mut u8, v: i32, n: usize) -> *mut u8 {
    let lvl = fx_cpu_level();
    if n >= 32 && lvl >= 1 {
        let vb = v as u8;
        let mut p = vb as u32;
        p |= p << 8;
        p |= p << 16;
        let mut i = 0usize;
        if n >= 64 && lvl == 2 {
            unsafe {
                asm!("vpbroadcastd {v:e}, %ymm0", v = in(reg) p, out("ymm0") _, options(att_syntax, nostack));
                while i + 32 <= n {
                    asm!("vmovdqu %ymm0, ({d})", d = in(reg) d.add(i), options(att_syntax, nostack));
                    i += 32;
                }
                asm!("vzeroupper", options(att_syntax, nostack));
            }
            // a cauda de 16B abaixo usa a metade baixa do ymm0 (vzeroupper preserva)
        } else {
            unsafe {
                asm!("movd {v:e}, %xmm0", "pshufd $0, %xmm0, %xmm0",
                     v = in(reg) p, out("xmm0") _, options(att_syntax, nostack));
            }
        }
        while i + 16 <= n {
            unsafe {
                asm!("movdqu %xmm0, ({d})", d = in(reg) d.add(i), out("xmm0") _, options(att_syntax, nostack));
            }
            i += 16;
        }
        while i < n {
            unsafe { byte_wr(d, i, vb) };
            i += 1;
        }
        return d;
    }
    let mut i = 0usize;
    while i < n {
        unsafe { byte_wr(d, i, v as u8) };
        i += 1;
    }
    d
}

// ---------- helpers ----------

static mut FX_ERR: i32 = 0;
fn set_err(e: i32) { unsafe { FX_ERR = e } }

fn fx_seq(a: *const u8, b: *const u8) -> bool {
    if a.is_null() || b.is_null() {
        return false;
    }
    unsafe {
        let mut i = 0usize;
        loop {
            let ca = a.add(i).read();
            let cb = b.add(i).read();
            if ca != cb {
                return false;
            }
            if ca == 0 {
                return true;
            }
            i += 1;
        }
    }
}
fn cstr_len(p: *const u8) -> usize {
    let mut n = 0usize;
    unsafe {
        while p.add(n).read() != 0 {
            n += 1;
        }
    }
    n
}
fn byte_cstr(p: *const u8, len: usize, i: usize) -> u8 {
    if i >= len { 0 } else { unsafe { p.add(i).read() } }
}


// ---------- superficie / damage ----------

unsafe fn set_from_info(s: *mut FxSurface, info: &FxInfo, kind: i32) {
    unsafe {
        let s = &mut *s;
        s.base = info.va as *mut u8;
        s.w = info.w;
        s.h = info.h;
        s.pitch = info.pitch;
        s.bpp = if info.bpp != 0 { info.bpp } else { 4 };
        s.format = if s.bpp == 3 { FX_FMT_RGB888 } else { FX_FMT_ARGB8888 };
        s.gen = info.gen;
        s.gpu = if info.gpu != 0 { 1 } else { 0 };
        s.mapped = 1;
        s.kind = kind;
        s.clip_on = 0;
        s.dmg_on = 0;
        s.cur_on = 0;
        s.npend = 0;
        s.ncur = 0;
        s.handle = if kind == 1 { info.gen } else { 0 };
    }
}

unsafe fn dmg_bbox(s: *mut FxSurface) {
    unsafe {
        let s = &mut *s;
        s.dmg_on = if s.npend > 0 { 1 } else { 0 };
        if s.npend <= 0 {
            return;
        }
        s.dx0 = s.pend[0].x;
        s.dy0 = s.pend[0].y;
        s.dx1 = s.pend[0].x.wrapping_add(s.pend[0].w);
        s.dy1 = s.pend[0].y.wrapping_add(s.pend[0].h);
        for i in 1..s.npend as usize {
            let r = s.pend[i];
            if r.x < s.dx0 { s.dx0 = r.x; }
            if r.y < s.dy0 { s.dy0 = r.y; }
            if r.x.wrapping_add(r.w) > s.dx1 { s.dx1 = r.x.wrapping_add(r.w); }
            if r.y.wrapping_add(r.h) > s.dy1 { s.dy1 = r.y.wrapping_add(r.h); }
        }
    }
}

unsafe fn dmg_add(s: *mut FxSurface, x: i32, y: i32, w: i32, h: i32) {
    if s.is_null() {
        return;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped == 0 || w <= 0 || h <= 0 {
            return;
        }
        if s.npend as usize >= FX_DMG_MAX {
            crate::dmg_bbox(s as *mut FxSurface);
            s.pend[0].x = if s.dmg_on != 0 { s.dx0 } else { x };
            s.pend[0].y = if s.dmg_on != 0 { s.dy0 } else { y };
            let mut mx1 = if s.dmg_on != 0 { s.dx1 } else { x.wrapping_add(w) };
            let mut my1 = if s.dmg_on != 0 { s.dy1 } else { y.wrapping_add(h) };
            if x < s.pend[0].x { s.pend[0].x = x; }
            if y < s.pend[0].y { s.pend[0].y = y; }
            if x.wrapping_add(w) > mx1 { mx1 = x.wrapping_add(w); }
            if y.wrapping_add(h) > my1 { my1 = y.wrapping_add(h); }
            s.pend[0].w = mx1.wrapping_sub(s.pend[0].x);
            s.pend[0].h = my1.wrapping_sub(s.pend[0].y);
            s.npend = 1;
        } else {
            let i = s.npend as usize;
            s.pend[i] = FxRect { x, y, w, h };
            s.npend += 1;
        }
        crate::dmg_bbox(s as *mut FxSurface);
    }
}

unsafe fn dmg_commit(s: *mut FxSurface) {
    if s.is_null() {
        return;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped == 0 {
            return;
        }
        if s.npend > 0 {
            crate::dmg_bbox(s as *mut FxSurface);
            if s.cur_on == 0 {
                s.cur_on = 1;
                s.ncur = s.npend;
                for i in 0..s.npend as usize {
                    s.cur[i] = s.pend[i];
                }
                s.ux0 = s.dx0;
                s.uy0 = s.dy0;
                s.ux1 = s.dx1;
                s.uy1 = s.dy1;
            } else {
                if s.dx0 < s.ux0 { s.ux0 = s.dx0; }
                if s.dy0 < s.uy0 { s.uy0 = s.dy0; }
                if s.dx1 > s.ux1 { s.ux1 = s.dx1; }
                if s.dy1 > s.uy1 { s.uy1 = s.dy1; }
                s.cur[0] = FxRect {
                    x: s.ux0,
                    y: s.uy0,
                    w: s.ux1 - s.ux0,
                    h: s.uy1 - s.uy0,
                };
                s.ncur = 1;
            }
            s.npend = 0;
            s.dmg_on = 0;
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_init(s: *mut FxSurface) -> i32 {
    if s.is_null() {
        return 0;
    }
    unsafe {
        let s = &mut *s;
        s.base = core::ptr::null_mut();
        s.w = 0;
        s.h = 0;
        s.pitch = 0;
        s.bpp = 4;
        s.gen = 0;
        s.mapped = 0;
        s.gpu = 0;
        s.kind = 2;
        s.clip_on = 0;
        s.dmg_on = 0;
        let mut info = FxInfo::default();
        if sys_fx_map(&mut info) == 0 && info.va != 0 && info.w != 0 && info.h != 0 {
            set_from_info(s as *mut FxSurface, &info, 0);
            sys_write(b"[fx] superficie mapeada gen=\0".as_ptr());
            let mut nb = [0u8; 12];
            let mut i = 0usize;
            let mut g = info.gen;
            if g == 0 {
                nb[i] = b'0';
                i += 1;
            } else {
                let mut t = [0u8; 12];
                let mut j = 0usize;
                while g != 0 {
                    t[j] = b'0' + (g % 10) as u8;
                    j += 1;
                    g /= 10;
                }
                while j > 0 {
                    j -= 1;
                    nb[i] = t[j];
                    i += 1;
                }
            }
            nb[i] = 0;
            sys_write(nb.as_ptr());
            sys_write(b"\n\0".as_ptr());
            return 1;
        }
        if sys_fx_map_desktop(&mut info) == 0 && info.va != 0 && info.w != 0 && info.h != 0 {
            set_from_info(s as *mut FxSurface, &info, 1);
            sys_write(b"[fx] superficie desktop mapeada\n\0".as_ptr());
            return 1;
        }
        let mut fb = FbInfo::default();
        if sys_fb_info(&mut fb) == 0 {
            s.w = fb.w;
            s.h = fb.h;
            s.pitch = fb.w * 4;
        }
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_check(s: *mut FxSurface) -> i32 {
    if s.is_null() {
        return 0;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped == 0 && s.base.is_null() && s.w == 0 && s.gen == 0 {
            fx_init(s as *mut FxSurface);
        }
        if s.kind == 1 {
            return 0;
        }
        let mut fb = FbInfo::default();
        if sys_fb_info(&mut fb) != 0 {
            return 0;
        }
        if s.mapped != 0 {
            if fb.w == s.w && fb.h == s.h {
                return 0;
            }
            let mut info = FxInfo::default();
            if sys_fx_map(&mut info) == 0 && info.va != 0 && info.w != 0 && info.h != 0 {
                set_from_info(s as *mut FxSurface, &info, 0);
                return 1;
            }
            s.mapped = 0;
            s.base = core::ptr::null_mut();
            s.gpu = 0;
        }
        s.w = fb.w;
        s.h = fb.h;
        s.pitch = fb.w * 4;
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_caps(s: *const FxSurface) -> FxCaps {
    let mut c = FxCaps::default();
    unsafe {
        let (mapped, gpu) = if s.is_null() {
            (0, 0)
        } else {
            ((*s).mapped, (*s).gpu)
        };
        c.mapped = if mapped != 0 { 1 } else { 0 };
        c.gpu_surface = if mapped != 0 && gpu != 0 { 1 } else { 0 };
        c.max_surf_w = 8192;
        c.max_surf_h = 8192;
        c.surfaces = 16;
        c.abi_major = 1;
        c.abi_minor = 5; /* 1.5: blit RGBA escalado + fills otimizados */
        c.formats = 3; /* estimativa 1.0 ate a consulta */
        c.reserved[0] = 0;
        // Caps honesto: pergunta ao kernel (syscall 94). Sem resposta
        // ou engines=0 (sem GPU): gpu_copy/async_submit/engines = 0.
        let mut q2 = FxCaps2::default();
        if sys_fx_caps_query(&mut q2) == 0 {
            c.abi_major = q2.abi_major;
            c.abi_minor = q2.abi_minor;
            c.engines = q2.engines;
            c.max_queues = q2.max_queues;
            c.max_surf_w = q2.max_surf_w as i32;
            c.max_surf_h = q2.max_surf_h as i32;
            c.formats = q2.formats;
            // 1.2: engines e' mascara. gpu_copy/async_submit seguem o
            // bit BCS (submit assincrono c/ fence); RCS e' sincrono e
            // se anuncia por engines bit1 + reserved[0] flags.
            c.gpu_copy = if q2.engines & FX_ENGINES_BCS != 0 { 1 } else { 0 };
            c.async_submit = if q2.engines & FX_ENGINES_BCS != 0 { 1 } else { 0 };
            c.reserved[0] = q2.reserved[0];
        }
    }
    c
}

#[no_mangle]
pub extern "C" fn fx_last_error() -> i32 {
    unsafe { FX_ERR }
}

unsafe fn surface_create_common(s: *mut FxSurface, w: i32, h: i32, create2: bool, format: u32) -> i32 {
    if s.is_null() || w <= 0 || h <= 0 {
        set_err(FX_ERR_INVAL);
        return -1;
    }
    unsafe {
        let s = &mut *s;
        s.mapped = 0;
        s.base = core::ptr::null_mut();
        s.kind = 2;
        s.handle = 0;
        s.npend = 0;
        s.ncur = 0;
        s.dmg_on = 0;
        s.cur_on = 0;
        s.clip_on = 0;
        let mut info = FxInfo::default();
        let r = if create2 {
            let d = FxSurfDesc { w: w as u32, h: h as u32, format, flags: 0 };
            sys_fx_surf_create2(&d, &mut info)
        } else {
            sys_fx_surf_create(w, h, &mut info)
        };
        if r != 0 || info.va == 0 || info.w == 0 || info.h == 0 {
            set_err(if create2 && r < 0 { r as i32 } else { FX_ERR_NOMEM });
            return -1;
        }
        set_from_info(s as *mut FxSurface, &info, 3);
        s.handle = info.gen;
        if create2 {
            s.format = format;
        }
        set_err(FX_OK);
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_surface_create(s: *mut FxSurface, w: i32, h: i32) -> i32 {
    unsafe { surface_create_common(s, w, h, false, 0) }
}

#[no_mangle]
pub unsafe extern "C" fn fx_surface_create2(s: *mut FxSurface, w: i32, h: i32, format: u32) -> i32 {
    unsafe { surface_create_common(s, w, h, true, format) }
}

#[no_mangle]
pub unsafe extern "C" fn fx_surface_destroy(s: *mut FxSurface) -> i32 {
    if s.is_null() {
        set_err(FX_ERR_INVAL);
        return -1;
    }
    unsafe {
        let s = &mut *s;
        if s.kind != 3 || s.handle == 0 {
            set_err(FX_ERR_INVAL);
            return -1;
        }
        if sys_fx_surf_destroy(s.handle) != 0 {
            set_err(FX_ERR_STATE);
            return -1;
        }
        s.mapped = 0;
        s.base = core::ptr::null_mut();
        s.kind = 2;
        s.handle = 0;
        s.w = 0;
        s.h = 0;
        s.pitch = 0;
        s.gpu = 0;
        s.npend = 0;
        s.ncur = 0;
        s.dmg_on = 0;
        s.cur_on = 0;
        set_err(FX_OK);
        0
    }
}

// ---------- IronGFX 1.1: fila/fence ----------

unsafe fn map_rc(r: i64) -> i32 {
    if r == 0 {
        set_err(FX_OK);
        0
    } else {
        set_err(r as i32);
        -1
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_queue_create(q: *mut FxQueue, engine: i32) -> i32 {
    if q.is_null() {
        set_err(FX_ERR_INVAL);
        return -1;
    }
    unsafe {
        let q = &mut *q;
        q.handle = 0;
        q.engine = engine;
        let mut hnd: u32 = 0;
        let r = sys_fx_queue_create(engine, &mut hnd);
        if r != 0 || hnd == 0 {
            set_err(if r < 0 { r as i32 } else { FX_ERR_STATE });
            return -1;
        }
        q.handle = hnd;
        set_err(FX_OK);
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_queue_destroy(q: *mut FxQueue) -> i32 {
    if q.is_null() || unsafe { (*q).handle } == 0 {
        set_err(FX_ERR_INVAL);
        return -1;
    }
    unsafe {
        let r = sys_fx_queue_destroy((*q).handle);
        if r == 0 {
            (*q).handle = 0;
        }
        map_rc(r)
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_queue_submit(q: *mut FxQueue, ops: *const FxOp, nops: i32, fence_out: *mut u32) -> i32 {
    if q.is_null() || unsafe { (*q).handle } == 0 || nops < 0 || (nops > 0 && ops.is_null()) {
        set_err(FX_ERR_INVAL);
        return -1;
    }
    unsafe {
        let mut s = FxSubmit::default();
        s.version = 1;
        s.nops = nops as u32;
        s.ops = ops as u64;
        s.cmdbuf = 0;
        s.cmdlen = 0;
        s.fence_out = 0;
        s.pad = 0;
        let r = sys_fx_queue_submit((*q).handle, &s);
        if r == 0 && !fence_out.is_null() {
            fence_out.write(s.fence_out);
        }
        map_rc(r)
    }
}

#[no_mangle]
/// Completa flip adiado (latch pendente) na thread do chamador.
/// So' o servidor deve chamar, entre frames — nunca no meio de
/// uma composicao (exibiria frame parcial).
#[no_mangle]
pub unsafe extern "C" fn fx_present_pending() {
    unsafe { sc(106, 0, 0, 0, 0, 0, 0) };
}

#[no_mangle]
pub unsafe extern "C" fn fx_fence_wait(q: *mut FxQueue, fence: u32, timeout_ms: u32) -> i32 {
    if q.is_null() || unsafe { (*q).handle } == 0 {
        set_err(FX_ERR_INVAL);
        return -1;
    }
    unsafe { map_rc(sys_fx_fence_wait((*q).handle, fence, timeout_ms)) }
}

// ---------- 1.2: quad texturizado (fila RCS, sincrono) ----------

static mut RCS_Q: FxQueue = FxQueue { handle: 0, engine: 0 };
static mut RCS_Q_TRIED: bool = false;

/// Desenha o retangulo (sx,sy,w,h) da textura `tex` em `dst`@(dx,dy)
/// via engine RCS (batch 3D montado pelo miniport). Superficies
/// ARGB8888 (handle ou janela propria tid 0). Sincrono: quando
/// retorna 0, o desenho concluiu no hardware (fence_out=0 do submit
/// RCS). -1 + fx_last_error sem GPU/RCS (FX_ERR_NOTSUP sem bit1).
#[no_mangle]
pub unsafe extern "C" fn fx_draw_quad(
    dst: *mut FxSurface,
    dx: i32,
    dy: i32,
    tex: *mut FxSurface,
    sx: i32,
    sy: i32,
    w: i32,
    h: i32,
) -> i32 {
    if dst.is_null() || tex.is_null() || w <= 0 || h <= 0 {
        set_err(FX_ERR_INVAL);
        return -1;
    }
    unsafe {
        if (*dst).mapped == 0 && (*dst).handle == 0 {
            set_err(FX_ERR_STATE);
            return -1;
        }
        if (*tex).mapped == 0 && (*tex).handle == 0 {
            set_err(FX_ERR_STATE);
            return -1;
        }
        // Fila RCS preguicosa (padrao FILL_Q): criada na 1a chamada.
        if !RCS_Q_TRIED {
            RCS_Q_TRIED = true;
            if fx_queue_create(core::ptr::addr_of_mut!(RCS_Q), FX_ENGINE_RCS) != 0 {
                return -1;
            }
        }
        if RCS_Q.handle == 0 {
            set_err(FX_ERR_NOTSUP);
            return -1;
        }
        let op = FxOp {
            op: FX_OP_DRAW_QUAD,
            dst_tid: (*dst).handle as i32,
            dx,
            dy,
            src_tid: (*tex).handle as i32,
            sx,
            sy,
            w,
            h,
            color: 0,
        };
        let mut fence: u32 = 0;
        let r = fx_queue_submit(core::ptr::addr_of_mut!(RCS_Q), &op, 1, &mut fence);
        if r != 0 {
            return r;
        }
        if fence != 0 {
            // Futuro: RCS assincrono. Hoje fence=0 = ja' concluido.
            let wr = fx_fence_wait(core::ptr::addr_of_mut!(RCS_Q), fence, 2000);
            if wr != 0 {
                return wr;
            }
        }
        // dst em superficie arbitraria nao marca damage sozinho:
        // quem chama decide present/damage (como fx_blit_async).
        set_err(FX_OK);
        0
    }
}

// ---------- pixels ----------

#[inline]
unsafe fn px(s: &FxSurface, x: i32, y: i32, rgb: u32) {
    unsafe {
        if s.bpp == 3 {
            let p = s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(3));
            p.write(rgb as u8);
            p.add(1).write((rgb >> 8) as u8);
            p.add(2).write((rgb >> 16) as u8);
        } else {
            (s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(4)) as *mut u32)
                .write_unaligned(rgb & 0xFFFFFF);
        }
    }
}
/// Divisão por 255 sem instrução de divisão (v <= 65025).
#[inline]
fn div255(v: u32) -> u32 {
    (v + 1 + (v >> 8)) >> 8
}

/// Mistura `rgb` sobre o pixel existente com alpha 0..255.
#[inline]
unsafe fn blend_px(s: &FxSurface, x: i32, y: i32, rgb: u32, a: u32) {
    unsafe {
        if a == 0 {
            return;
        }
        if a >= 255 {
            px(s, x, y, rgb);
            return;
        }
        let d = px_get(s, x, y);
        let ia = 255 - a;
        let r = div255((rgb & 0xFF) * a + (d & 0xFF) * ia);
        let g = div255(((rgb >> 8) & 0xFF) * a + ((d >> 8) & 0xFF) * ia);
        let b = div255(((rgb >> 16) & 0xFF) * a + ((d >> 16) & 0xFF) * ia);
        px(s, x, y, r | (g << 8) | (b << 16));
    }
}

#[inline]
fn in_clip(s: &FxSurface, x: i32, y: i32) -> bool {
    x >= 0
        && y >= 0
        && x < s.w as i32
        && y < s.h as i32
        && (s.clip_on == 0 || (x >= s.cx && y >= s.cy && x < s.cx + s.cw && y < s.cy + s.ch))
}

#[inline]
unsafe fn blend_c(s: &FxSurface, x: i32, y: i32, rgb: u32, a: u32) {
    unsafe {
        if in_clip(s, x, y) {
            blend_px(s, x, y, rgb, a);
        }
    }
}

#[inline]
unsafe fn px_get(s: &FxSurface, x: i32, y: i32) -> u32 {
    unsafe {
        if s.bpp == 3 {
            let p = s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(3));
            (p.read() as u32) | ((p.add(1).read() as u32) << 8) | ((p.add(2).read() as u32) << 16)
        } else {
            (s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(4)) as *const u32)
                .read_unaligned() & 0xFFFFFF
        }
    }
}

// ---------- fills via fila BCS ----------

const FX_PEND_MAX: usize = 64;
static mut FILL_Q: FxQueue = FxQueue { handle: 0, engine: 0 };
static mut FILL_Q_TRIED: bool = false;
static mut FILL_Q_OK: bool = false;
static mut PEND_OPS: [FxOp; FX_PEND_MAX] = [FxOp { op: 0, dst_tid: 0, dx: 0, dy: 0, src_tid: 0, sx: 0, sy: 0, w: 0, h: 0, color: 0 }; FX_PEND_MAX];
static mut PEND_N: usize = 0;

unsafe fn gpu_available() -> bool {
    unsafe {
        if !FILL_Q_TRIED {
            FILL_Q_TRIED = true;
            FILL_Q_OK = fx_queue_create(core::ptr::addr_of_mut!(FILL_Q), FX_ENGINE_BCS) == 0;
        }
        FILL_Q_OK
    }
}
/// Timeout do fence no caminho de present/flush do cliente (ms).
/// Com 1000 ms um fence atrasado da BCS congelava o app inteiro
/// (mouse freeze-resume durante playback/redraw). 50 ms cobre um
/// batch de fills normal com margem; se estourar, o chamador segue
/// sem esperar — cada caminho tem fallback proprio (ver gpu_flush e
/// present_current).
const FX_FENCE_TIMEOUT_MS: u32 = 50;

unsafe fn gpu_flush() {
    unsafe {
        if PEND_N == 0 {
            return;
        }
        let mut fence: u32 = 0;
        if fx_queue_submit(core::ptr::addr_of_mut!(FILL_Q), PEND_OPS.as_ptr(), PEND_N as i32, &mut fence) == 0 && fence != 0 {
            // Timeout responsivo: se a fence nao completar em
            // FX_FENCE_TIMEOUT_MS, segue sem esperar — os ops ja'
            // foram submetidos (o ring BCS do kernel e' FIFO e
            // preserva a ordem) e PEND_N zera do mesmo jeito. Pior
            // caso: um fill atrasado sobrescreve escrita CPU feita
            // agora na mesma regiao (artefato de 1 frame, some no
            // proximo redraw). Nenhum estado do cliente e' corrompido.
            fx_fence_wait(core::ptr::addr_of_mut!(FILL_Q), fence, FX_FENCE_TIMEOUT_MS);
        }
        PEND_N = 0;
    }
}

/// True se ha' fill pendente em PEND_OPS com destino a mesma
/// superficie de `s` cujo retangulo intercepta [x0,y0,x1,y1).
/// PEND_OPS so' recebe FX_OP_FILL de fx_fill, apenas para superficies
/// kind 0/1: dst_tid 0 = janela propria do chamador, -2 = backbuffer
/// desktop (kind 1). Superficie kind 3 nunca recebe fill pendente,
/// entao blend de CPU nela nunca compete com a GPU.
/// Conservador de proposito: qualquer intersecao obriga o flush
/// sincrono; sem intersecao os ops permanecem acumulados e a ordem
/// das ops na fila nao e' alterada (ring BCS FIFO).
unsafe fn gpu_pending_covers(s: &FxSurface, x0: i32, y0: i32, x1: i32, y1: i32) -> bool {
    if PEND_N == 0 || (s.kind != 0 && s.kind != 1) {
        return false;
    }
    let want = if s.kind == 1 { -2 } else { 0 };
    for i in 0..PEND_N {
        let op = &PEND_OPS[i];
        if op.dst_tid != want {
            continue;
        }
        if op.dx < x1
            && x0 < op.dx.wrapping_add(op.w)
            && op.dy < y1
            && y0 < op.dy.wrapping_add(op.h)
        {
            return true;
        }
    }
    false
}

#[no_mangle]
pub unsafe extern "C" fn fx_fill(s: *mut FxSurface, x0: i32, y0: i32, w0: i32, h0: i32, rgb_in: u32) {
    if s.is_null() {
        return;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped == 0 {
            sys_fill(x0, y0, w0, h0, rgb_in);
            return;
        }
        let mut x = x0;
        let mut y = y0;
        let mut w = w0;
        let mut h = h0;
        if x < 0 { w += x; x = 0; }
        if y < 0 { h += y; y = 0; }
        if x >= s.w as i32 || y >= s.h as i32 || w <= 0 || h <= 0 {
            return;
        }
        if x + w > s.w as i32 { w = s.w as i32 - x; }
        if y + h > s.h as i32 { h = s.h as i32 - y; }
        if s.clip_on != 0 {
            let x1 = x + w;
            let y1 = y + h;
            if x < s.cx { w -= s.cx - x; x = s.cx; }
            if y < s.cy { h -= s.cy - y; y = s.cy; }
            if x1 > s.cx + s.cw { w = (s.cx + s.cw) - x; }
            if y1 > s.cy + s.ch { h = (s.cy + s.ch) - y; }
            if w <= 0 || h <= 0 {
                return;
            }
        }
        dmg_add(s as *mut FxSurface, x, y, w, h);
        if s.bpp == 4 && s.gpu != 0 && (s.kind == 0 || s.kind == 1)
            && (w as u32).wrapping_mul(h as u32) >= 4096 && gpu_available()
        {
            if PEND_N >= FX_PEND_MAX {
                gpu_flush();
            }
            let op = &mut PEND_OPS[PEND_N];
            PEND_N += 1;
            op.op = FX_OP_FILL;
            op.dst_tid = if s.kind == 1 { -2 } else { 0 };
            op.dx = x;
            op.dy = y;
            op.src_tid = 0;
            op.sx = 0;
            op.sy = 0;
            op.w = w;
            op.h = h;
            op.color = rgb_in & 0xFFFFFF;
            return;
        }
        gpu_flush();
        let rgb = rgb_in & 0xFFFFFF;
        if s.bpp == 4 && fx_cpu_level() == 2 && w >= 8 {
            asm!("vpbroadcastd {v:e}, %ymm0", v = in(reg) rgb, out("ymm0") _, options(att_syntax, nostack));
            for r in 0..h {
                let row = (s.base.add((y + r) as usize * s.pitch as usize) as *mut u32).add(x as usize);
                let mut cx = 0i32;
                while cx + 8 <= w {
                    asm!("vmovdqu %ymm0, ({p})", p = in(reg) row.add(cx as usize), options(att_syntax, nostack));
                    cx += 8;
                }
                while cx + 4 <= w {
                    asm!("movdqu %xmm0, ({p})", p = in(reg) row.add(cx as usize), out("xmm0") _, options(att_syntax, nostack));
                    cx += 4;
                }
                while cx < w {
                    row.add(cx as usize).write_unaligned(rgb);
                    cx += 1;
                }
            }
            asm!("vzeroupper", options(att_syntax, nostack));
            return;
        }
        if s.bpp == 4 {
            for r in 0..h {
                let row = (s.base.add((y + r) as usize * s.pitch as usize) as *mut u32).add(x as usize);
                let mut cx = 0i32;
                if w >= 4 {
                    asm!("movd {v:e}, %xmm0", "pshufd $0, %xmm0, %xmm0",
                         v = in(reg) rgb, out("xmm0") _, options(att_syntax, nostack));
                }
                while cx + 4 <= w {
                    asm!("movdqu %xmm0, ({p})", p = in(reg) row.add(cx as usize), out("xmm0") _, options(att_syntax, nostack));
                    cx += 4;
                }
                while cx < w {
                    row.add(cx as usize).write_unaligned(rgb);
                    cx += 1;
                }
            }
        } else {
            let b0 = rgb as u8;
            let b1 = (rgb >> 8) as u8;
            let b2 = (rgb >> 16) as u8;
            for r in 0..h {
                let row = s.base.add((y + r) as usize * s.pitch as usize).add((x as usize) * 3);
                for cx in 0..w {
                    row.add((cx as usize) * 3).write(b0);
                    row.add((cx as usize) * 3 + 1).write(b1);
                    row.add((cx as usize) * 3 + 2).write(b2);
                }
            }
        }
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_clear(s: *mut FxSurface, rgb: u32) {
    if s.is_null() {
        return;
    }
    unsafe {
        if (*s).mapped == 0 {
            sys_fb_clear(rgb);
            return;
        }
        fx_fill(s, 0, 0, (*s).w as i32, (*s).h as i32, rgb);
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_rect(s: *mut FxSurface, x: i32, y: i32, w: i32, h: i32, rgb: u32) {
    if s.is_null() {
        return;
    }
    unsafe {
        if (*s).mapped == 0 {
            sys_rect(x, y, w, h, rgb);
            return;
        }
        if w <= 0 || h <= 0 {
            return;
        }
        fx_fill(s, x, y, w, 1, rgb);
        fx_fill(s, x, y + h - 1, w, 1, rgb);
        fx_fill(s, x, y, 1, h, rgb);
        fx_fill(s, x + w - 1, y, 1, h, rgb);
    }
}

fn fx_isqrt(v: i32) -> i32 {
    let mut r: i64 = 0;
    while (r + 1) * (r + 1) <= v as i64 {
        r += 1;
    }
    r as i32
}

#[no_mangle]
pub unsafe extern "C" fn fx_fill_rounded(s: *mut FxSurface, x: i32, y: i32, w: i32, h: i32, r_in: i32, rgb: u32) {
    if s.is_null() {
        return;
    }
    unsafe {
        let sref = &mut *s;
        if sref.mapped == 0 {
            let mut r = r_in;
            if r > w / 2 { r = w / 2; }
            if r > h / 2 { r = h / 2; }
            if r < 0 { r = 0; }
            if h - 2 * r > 0 {
                sys_fill(x, y + r, w, h - 2 * r, rgb);
            }
            for i in 0..r {
                let d = r - i;
                let q = r.wrapping_mul(r).wrapping_sub(d.wrapping_mul(d));
                let mut ir = fx_isqrt(q);
                // sem blend no fallback: arredonda a cobertura (mais fiel que truncar)
                if q - ir * ir > ir {
                    ir += 1;
                }
                let inset = r - ir;
                if w - 2 * inset > 0 {
                    sys_fill(x + inset, y + i, w - 2 * inset, 1, rgb);
                    sys_fill(x + inset, y + h - 1 - i, w - 2 * inset, 1, rgb);
                }
            }
            return;
        }
        if w <= 0 || h <= 0 {
            return;
        }
        let mut r = r_in;
        if r < 0 { r = 0; }
        if r * 2 > w { r = w / 2; }
        if r * 2 > h { r = h / 2; }
        if r == 0 {
            fx_fill(s, x, y, w, h, rgb);
            return;
        }
        fx_fill(s, x, y + r, w, h - 2 * r, rgb);
        let mut dy = 0;
        while dy < r {
            let d = r - dy;
            let q = r.wrapping_mul(r).wrapping_sub(d.wrapping_mul(d));
            let ir = fx_isqrt(q);
            let inset = r - ir;
            // Agrupa linhas consecutivas com o mesmo inset num unico fill.
            let mut n = 1;
            while dy + n < r {
                let dd = r - (dy + n);
                let qq = r.wrapping_mul(r).wrapping_sub(dd.wrapping_mul(dd));
                if fx_isqrt(qq) != ir {
                    break;
                }
                n += 1;
            }
            let rw = w - inset * 2;
            if rw > 0 {
                fx_fill(s, x + inset, y + dy, rw, n, rgb);
                fx_fill(s, x + inset, y + h - dy - n, rw, n, rgb);
                // AA do canto: cobertura fracionaria do pixel logo fora do span.
                let mut k = 0;
                let mut flushed = false;
                while k < n {
                    let dd = r - (dy + k);
                    let qq = r.wrapping_mul(r).wrapping_sub(dd.wrapping_mul(dd));
                    let ii = fx_isqrt(qq);
                    let rem = (qq - ii * ii) as u32;
                    let den = (ii * 2 + 1).max(1) as u32;
                    let a = (rem * 255 / den).min(255);
                    if a > 0 {
                        if !flushed {
                            // Flush sincrono por frame aqui era a outra
                            // metade do freeze do mouse (fence de ate
                            // 1000 ms no meio do redraw). O blend de AA
                            // e' escrita CPU: so' compete com fill
                            // pendente da MESMA superficie. Sem
                            // intersecao com as duas faixas do canto
                            // (linhas [y+dy, y+dy+n) e [y+h-dy-n, y+h-dy),
                            // colunas [x+inset-1, x+w-inset+1)), os ops
                            // ficam acumulados na fila — sem syscall, sem
                            // espera, e a ordenacao das ops nao muda. Com
                            // intersecao, flush como antes, agora com o
                            // timeout curto de FX_FENCE_TIMEOUT_MS.
                            let covers = gpu_pending_covers(
                                sref,
                                x + inset - 1,
                                y + dy,
                                x + w - inset + 1,
                                y + dy + n,
                            ) || gpu_pending_covers(
                                sref,
                                x + inset - 1,
                                y + h - dy - n,
                                x + w - inset + 1,
                                y + h - dy,
                            );
                            if covers {
                                gpu_flush();
                            }
                            flushed = true;
                        }
                        blend_c(sref, x + inset - 1, y + dy + k, rgb, a);
                        blend_c(sref, x + w - inset, y + dy + k, rgb, a);
                        blend_c(sref, x + inset - 1, y + h - 1 - dy - k, rgb, a);
                        blend_c(sref, x + w - inset, y + h - 1 - dy - k, rgb, a);
                    }
                    k += 1;
                }
            }
            dy += n;
        }
    }
}

/// Versao com alpha de `fx_fill_rounded` (mistura com o fundo).
#[no_mangle]
pub unsafe extern "C" fn fx_fill_rounded_a(
    s: *mut FxSurface,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    r_in: i32,
    rgb: u32,
    a_in: i32,
) {
    if s.is_null() || w <= 0 || h <= 0 {
        return;
    }
    let a = a_in.clamp(0, 255) as u32;
    if a == 0 {
        return;
    }
    if a >= 255 {
        fx_fill_rounded(s, x, y, w, h, r_in, rgb);
        return;
    }
    unsafe {
        let sref = &mut *s;
        if sref.mapped == 0 {
            fx_fill_rounded(s, x, y, w, h, r_in, rgb);
            return;
        }
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        if x < 0 { w += x; x = 0; }
        if y < 0 { h += y; y = 0; }
        if x >= sref.w as i32 || y >= sref.h as i32 || w <= 0 || h <= 0 {
            return;
        }
        if x + w > sref.w as i32 { w = sref.w as i32 - x; }
        if y + h > sref.h as i32 { h = sref.h as i32 - y; }
        if sref.clip_on != 0 {
            let x1 = x + w;
            let y1 = y + h;
            if x < sref.cx { w -= sref.cx - x; x = sref.cx; }
            if y < sref.cy { h -= sref.cy - y; y = sref.cy; }
            if x1 > sref.cx + sref.cw { w = (sref.cx + sref.cw) - x; }
            if y1 > sref.cy + sref.ch { h = (sref.cy + sref.ch) - y; }
            if w <= 0 || h <= 0 {
                return;
            }
        }
        let mut r = r_in;
        if r < 0 { r = 0; }
        if r * 2 > w { r = w / 2; }
        if r * 2 > h { r = h / 2; }
        gpu_flush();
        dmg_add(s, x, y, w, h);
        let mut by = y + r;
        while by < y + h - r {
            let mut bx = x;
            while bx < x + w {
                blend_px(sref, bx, by, rgb, a);
                bx += 1;
            }
            by += 1;
        }
        let mut dy = 0;
        while dy < r {
            let d = r - dy;
            let q = r.wrapping_mul(r).wrapping_sub(d.wrapping_mul(d));
            let inset = r - fx_isqrt(q);
            let rw = w - inset * 2;
            if rw > 0 {
                let mut k = 0;
                while k < rw {
                    blend_px(sref, x + inset + k, y + dy, rgb, a);
                    blend_px(sref, x + inset + k, y + h - 1 - dy, rgb, a);
                    k += 1;
                }
            }
            dy += 1;
        }
    }
}

/// Preenche um retângulo arredondado com uma borda de 1 px.
/// A borda acompanha o raio do canto, então cantos e lados ficam
/// consistentes (usada em barras de endereço, cards e botões).
#[no_mangle]
pub unsafe extern "C" fn fx_fill_rounded_border(
    s: *mut FxSurface,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    r_in: i32,
    rgb: u32,
    border: u32,
) {
    if s.is_null() || w <= 0 || h <= 0 {
        return;
    }
    unsafe {
        fx_fill_rounded(s, x, y, w, h, r_in, border);
        let mut r = r_in;
        if r < 0 { r = 0; }
        if r > 0 { r -= 1; }
        fx_fill_rounded(s, x + 1, y + 1, w - 2, h - 2, r, rgb);
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_put_pixel(s: *mut FxSurface, x: i32, y: i32, rgb: u32) {
    if s.is_null() {
        return;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped == 0 {
            sys_put_pixel(x, y, rgb);
            return;
        }
        if x < 0 || y < 0 || x >= s.w as i32 || y >= s.h as i32 {
            return;
        }
        if s.clip_on != 0 && (x < s.cx || y < s.cy || x >= s.cx + s.cw || y >= s.cy + s.ch) {
            return;
        }
        gpu_flush();
        dmg_add(s as *mut FxSurface, x, y, 1, 1);
        px(s, x, y, rgb);
    }
}

// ---------- primitivas vetoriais (AA + alpha) ----------

/// Desenha um pixel com alpha (0..255), misturando com o fundo.
#[no_mangle]
pub unsafe extern "C" fn fx_put_pixel_a(s: *mut FxSurface, x: i32, y: i32, rgb: u32, a_in: i32) {
    if s.is_null() {
        return;
    }
    unsafe {
        let sref = &mut *s;
        let a = a_in.clamp(0, 255) as u32;
        if a == 0 {
            return;
        }
        if sref.mapped == 0 {
            sys_put_pixel(x, y, rgb);
            return;
        }
        if !in_clip(sref, x, y) {
            return;
        }
        gpu_flush();
        dmg_add(s, x, y, 1, 1);
        blend_px(sref, x, y, rgb, a);
    }
}

/// Blit RGBA8888 (R,G,B,A) com escala nearest-neighbor e alpha.
/// 1 gpu_flush + 1 dmg_add para o retângulo inteiro.
/// src_stride em bytes (0 = sw*4).
/// Escala com interpolacao bilinear e alpha premultiplicado.
#[no_mangle]
pub unsafe extern "C" fn fx_blit_rgba_scaled(
    s: *mut FxSurface,
    x: i32,
    y: i32,
    dw: i32,
    dh: i32,
    src: *const u8,
    sw: i32,
    sh: i32,
    src_stride: i32,
) {
    if s.is_null() || src.is_null() || dw <= 0 || dh <= 0 || sw <= 0 || sh <= 0 {
        return;
    }
    unsafe {
        let sref = &mut *s;
        if sref.mapped == 0 || sref.base.is_null() {
            return;
        }
        // clip destino
        let mut dx0 = x;
        let mut dy0 = y;
        let mut dx1 = x + dw;
        let mut dy1 = y + dh;
        if dx0 < 0 { dx0 = 0; }
        if dy0 < 0 { dy0 = 0; }
        if dx1 > sref.w as i32 { dx1 = sref.w as i32; }
        if dy1 > sref.h as i32 { dy1 = sref.h as i32; }
        if sref.clip_on != 0 {
            if dx0 < sref.cx { dx0 = sref.cx; }
            if dy0 < sref.cy { dy0 = sref.cy; }
            if dx1 > sref.cx + sref.cw { dx1 = sref.cx + sref.cw; }
            if dy1 > sref.cy + sref.ch { dy1 = sref.cy + sref.ch; }
        }
        if dx1 <= dx0 || dy1 <= dy0 {
            return;
        }
        gpu_flush();
        dmg_add(s, dx0, dy0, dx1 - dx0, dy1 - dy0);
        let stride = if src_stride > 0 { src_stride as usize } else { (sw as usize) * 4 };

        // Fast path 1:1: copia direta (sem bilinear/premul).
        let identity = dw == sw && dh == sh;
        let mut dy = dy0;
        while dy < dy1 {
            let (sy0i, sy1i, wy): (i32, i32, u32) = if identity {
                let sy = (dy - y).clamp(0, sh - 1);
                (sy, sy, 0)
            } else {
                let fy_fp = (((dy - y) * 2 + 1) as i64 * (sh as i64) * 128 / (dh as i64) - 128) as i32;
                let sy0 = fy_fp.div_euclid(256);
                let wy = fy_fp.rem_euclid(256) as u32;
                let sy0c = sy0.clamp(0, sh - 1);
                let sy1c = (sy0 + 1).clamp(0, sh - 1);
                (sy0c, sy1c, wy)
            };
            let srow0 = src.add((sy0i as usize) * stride);
            let srow1 = src.add((sy1i as usize) * stride);
            let mut dxp = dx0;
            if sref.bpp == 4 {
                let drow = (sref.base.add((dy as usize) * sref.pitch as usize) as *mut u32).add(dxp as usize);
                while dxp < dx1 {
                    let (sx0i, sx1i, wx): (i32, i32, u32) = if identity {
                        let sx = (dxp - x).clamp(0, sw - 1);
                        (sx, sx, 0)
                    } else {
                        let fx_fp = (((dxp - x) * 2 + 1) as i64 * (sw as i64) * 128 / (dw as i64) - 128) as i32;
                        let sx0 = fx_fp.div_euclid(256);
                        let wx = fx_fp.rem_euclid(256) as u32;
                        let sx0c = sx0.clamp(0, sw - 1);
                        let sx1c = (sx0 + 1).clamp(0, sw - 1);
                        (sx0c, sx1c, wx)
                    };

                    let (sr, sg, sb, sa) = if identity {
                        let sp = srow0.add((sx0i as usize) * 4);
                        (*sp as u32, *sp.add(1) as u32, *sp.add(2) as u32, *sp.add(3) as u32)
                    } else {
                        let p00 = srow0.add((sx0i as usize) * 4);
                        let p10 = srow0.add((sx1i as usize) * 4);
                        let p01 = srow1.add((sx0i as usize) * 4);
                        let p11 = srow1.add((sx1i as usize) * 4);
                        let w00 = (256 - wx) * (256 - wy);
                        let w10 = wx * (256 - wy);
                        let w01 = (256 - wx) * wy;
                        let w11 = wx * wy;
                        // premultiplica por alpha antes de interpolar (evita halo)
                        let a00 = *p00.add(3) as u32;
                        let a10 = *p10.add(3) as u32;
                        let a01 = *p01.add(3) as u32;
                        let a11 = *p11.add(3) as u32;
                        let sa = (a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11) >> 16;
                        if sa == 0 {
                            dxp += 1;
                            continue;
                        }
                        let pr = ((*p00 as u32) * a00 * w00 + (*p10 as u32) * a10 * w10 + (*p01 as u32) * a01 * w01 + (*p11 as u32) * a11 * w11) / 255;
                        let pg = ((*p00.add(1) as u32) * a00 * w00 + (*p10.add(1) as u32) * a10 * w10 + (*p01.add(1) as u32) * a01 * w01 + (*p11.add(1) as u32) * a11 * w11) / 255;
                        let pb = ((*p00.add(2) as u32) * a00 * w00 + (*p10.add(2) as u32) * a10 * w10 + (*p01.add(2) as u32) * a01 * w01 + (*p11.add(2) as u32) * a11 * w11) / 255;
                        ((pr >> 16).min(sa), (pg >> 16).min(sa), (pb >> 16).min(sa), sa.min(255))
                    };

                    if identity {
                        // 1:1: fonte straight-alpha, mesma logica anterior
                        if sa >= 250 {
                            drow.add((dxp - dx0) as usize).write_unaligned(sb | (sg << 8) | (sr << 16));
                        } else if sa > 5 {
                            let d = drow.add((dxp - dx0) as usize).read_unaligned() & 0xFFFFFF;
                            let ia = 255 - sa;
                            let rr = div255(sr * sa + ((d >> 16) & 0xFF) * ia);
                            let gg = div255(sg * sa + ((d >> 8) & 0xFF) * ia);
                            let bb = div255(sb * sa + (d & 0xFF) * ia);
                            drow.add((dxp - dx0) as usize).write_unaligned(bb | (gg << 8) | (rr << 16));
                        }
                    } else {
                        // fonte premultiplicada: out = src_premul + dst*(1-sa)
                        if sa >= 250 {
                            drow.add((dxp - dx0) as usize).write_unaligned(sb | (sg << 8) | (sr << 16));
                        } else if sa > 5 {
                            let d = drow.add((dxp - dx0) as usize).read_unaligned() & 0xFFFFFF;
                            let ia = 255 - sa;
                            let rr = (sr + div255(((d >> 16) & 0xFF) * ia)).min(255);
                            let gg = (sg + div255(((d >> 8) & 0xFF) * ia)).min(255);
                            let bb = (sb + div255((d & 0xFF) * ia)).min(255);
                            drow.add((dxp - dx0) as usize).write_unaligned(bb | (gg << 8) | (rr << 16));
                        }
                    }
                    dxp += 1;
                }
            } else {
                let drow = sref.base.add((dy as usize) * sref.pitch as usize).add((dxp as usize) * 3);
                let mut i = 0i32;
                let wline = dx1 - dx0;
                while i < wline {
                    let curx = dx0 + i;
                    let (sx0i, sx1i, wx): (i32, i32, u32) = if identity {
                        let sx = (curx - x).clamp(0, sw - 1);
                        (sx, sx, 0)
                    } else {
                        let fx_fp = (((curx - x) * 2 + 1) as i64 * (sw as i64) * 128 / (dw as i64) - 128) as i32;
                        let sx0 = fx_fp.div_euclid(256);
                        let wx = fx_fp.rem_euclid(256) as u32;
                        let sx0c = sx0.clamp(0, sw - 1);
                        let sx1c = (sx0 + 1).clamp(0, sw - 1);
                        (sx0c, sx1c, wx)
                    };
                    let (sr, sg, sb, sa) = if identity {
                        let sp = srow0.add((sx0i as usize) * 4);
                        (*sp as u32, *sp.add(1) as u32, *sp.add(2) as u32, *sp.add(3) as u32)
                    } else {
                        let p00 = srow0.add((sx0i as usize) * 4);
                        let p10 = srow0.add((sx1i as usize) * 4);
                        let p01 = srow1.add((sx0i as usize) * 4);
                        let p11 = srow1.add((sx1i as usize) * 4);
                        let w00 = (256 - wx) * (256 - wy);
                        let w10 = wx * (256 - wy);
                        let w01 = (256 - wx) * wy;
                        let w11 = wx * wy;
                        let a00 = *p00.add(3) as u32;
                        let a10 = *p10.add(3) as u32;
                        let a01 = *p01.add(3) as u32;
                        let a11 = *p11.add(3) as u32;
                        let sa = (a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11) >> 16;
                        if sa == 0 { i += 1; continue; }
                        let pr = ((*p00 as u32) * a00 * w00 + (*p10 as u32) * a10 * w10 + (*p01 as u32) * a01 * w01 + (*p11 as u32) * a11 * w11) / 255;
                        let pg = ((*p00.add(1) as u32) * a00 * w00 + (*p10.add(1) as u32) * a10 * w10 + (*p01.add(1) as u32) * a01 * w01 + (*p11.add(1) as u32) * a11 * w11) / 255;
                        let pb = ((*p00.add(2) as u32) * a00 * w00 + (*p10.add(2) as u32) * a10 * w10 + (*p01.add(2) as u32) * a01 * w01 + (*p11.add(2) as u32) * a11 * w11) / 255;
                        ((pr >> 16).min(sa), (pg >> 16).min(sa), (pb >> 16).min(sa), sa.min(255))
                    };
                    let dp = drow.add((i as usize) * 3);
                    if identity {
                        if sa >= 250 {
                            dp.write(sb as u8);
                            dp.add(1).write(sg as u8);
                            dp.add(2).write(sr as u8);
                        } else if sa > 5 {
                            let db = dp.read() as u32;
                            let dg = dp.add(1).read() as u32;
                            let dr = dp.add(2).read() as u32;
                            let ia = 255 - sa;
                            dp.write(div255(sb * sa + db * ia) as u8);
                            dp.add(1).write(div255(sg * sa + dg * ia) as u8);
                            dp.add(2).write(div255(sr * sa + dr * ia) as u8);
                        }
                    } else {
                        if sa >= 250 {
                            dp.write(sb as u8);
                            dp.add(1).write(sg as u8);
                            dp.add(2).write(sr as u8);
                        } else if sa > 5 {
                            let db = dp.read() as u32;
                            let dg = dp.add(1).read() as u32;
                            let dr = dp.add(2).read() as u32;
                            let ia = 255 - sa;
                            dp.write((sb + div255(db * ia)).min(255) as u8);
                            dp.add(1).write((sg + div255(dg * ia)).min(255) as u8);
                            dp.add(2).write((sr + div255(dr * ia)).min(255) as u8);
                        }
                    }
                    i += 1;
                }
            }
            dy += 1;
        }
    }
}

/// Preenche um retângulo com alpha (mistura com o fundo).
#[no_mangle]
pub unsafe extern "C" fn fx_fill_a(
    s: *mut FxSurface,
    x0: i32,
    y0: i32,
    w0: i32,
    h0: i32,
    rgb: u32,
    a_in: i32,
) {
    if s.is_null() {
        return;
    }
    let a = a_in.clamp(0, 255) as u32;
    if a == 0 || w0 <= 0 || h0 <= 0 {
        return;
    }
    if a >= 255 {
        fx_fill(s, x0, y0, w0, h0, rgb);
        return;
    }
    unsafe {
        let sref = &mut *s;
        if sref.mapped == 0 {
            sys_fill(x0, y0, w0, h0, rgb);
            return;
        }
        let mut x = x0;
        let mut y = y0;
        let mut w = w0;
        let mut h = h0;
        if x < 0 { w += x; x = 0; }
        if y < 0 { h += y; y = 0; }
        if x >= sref.w as i32 || y >= sref.h as i32 || w <= 0 || h <= 0 {
            return;
        }
        if x + w > sref.w as i32 { w = sref.w as i32 - x; }
        if y + h > sref.h as i32 { h = sref.h as i32 - y; }
        if sref.clip_on != 0 {
            let x1 = x + w;
            let y1 = y + h;
            if x < sref.cx { w -= sref.cx - x; x = sref.cx; }
            if y < sref.cy { h -= sref.cy - y; y = sref.cy; }
            if x1 > sref.cx + sref.cw { w = (sref.cx + sref.cw) - x; }
            if y1 > sref.cy + sref.ch { h = (sref.cy + sref.ch) - y; }
            if w <= 0 || h <= 0 {
                return;
            }
        }
        gpu_flush();
        dmg_add(s, x, y, w, h);
        let mut yy = y;
        while yy < y + h {
            let mut xx = x;
            while xx < x + w {
                blend_px(sref, xx, yy, rgb, a);
                xx += 1;
            }
            yy += 1;
        }
    }
}

/// Círculo preenchido com borda suavizada (AA).
#[no_mangle]
pub unsafe extern "C" fn fx_disc(s: *mut FxSurface, cx: i32, cy: i32, r: i32, rgb: u32) {
    if s.is_null() || r <= 0 {
        return;
    }
    unsafe {
        let sref = &mut *s;
        if sref.mapped == 0 {
            let mut yy = -r;
            while yy <= r {
                let dx = fx_isqrt(r * r - yy * yy);
                sys_fill(cx - dx, cy + yy, dx * 2 + 1, 1, rgb);
                yy += 1;
            }
            return;
        }
        gpu_flush();
        dmg_add(s, cx - r, cy - r, r * 2 + 1, r * 2 + 1);
        let rf = r as i64;
        let mut yy = -r;
        while yy <= r {
            let mut xx = -r;
            while xx <= r {
                let d2 = (xx as i64) * (xx as i64) + (yy as i64) * (yy as i64);
                if d2 <= rf * rf {
                    let a = (((rf * rf - d2) * 255) / (2 * rf).max(1)).min(255) as u32;
                    blend_c(sref, cx + xx, cy + yy, rgb, a);
                }
                xx += 1;
            }
            yy += 1;
        }
    }
}

unsafe fn ring_px(
    s: &FxSurface,
    cx: i32,
    cy: i32,
    r: i32,
    th: i32,
    qmask: u32,
    rgb: u32,
) {
    unsafe {
        let rf = r as i64;
        let mut yy = -r - th;
        while yy <= r + th {
            let mut xx = -r - th;
            while xx <= r + th {
                let q = if xx >= 0 {
                    if yy < 0 { 0 } else { 3 }
                } else if yy < 0 {
                    1
                } else {
                    2
                };
                if qmask & (1u32 << q) != 0 {
                    let d2 = (xx as i64) * (xx as i64) + (yy as i64) * (yy as i64);
                    let d = fx_isqrt(d2.min(i32::MAX as i64) as i32) as i64;
                    let dist = (d - rf).abs();
                    let cov = (th + 1 - 2 * dist as i32).clamp(0, 2);
                    if cov > 0 {
                        blend_c(s, cx + xx, cy + yy, rgb, (cov as u32) * 127);
                    }
                }
                xx += 1;
            }
            yy += 1;
        }
    }
}

/// Anel circular com espessura `thick` e AA. `qmask` seleciona os
/// quadrantes desenhados: bit0=topo-direita, 1=topo-esquerda,
/// 2=baixo-esquerda, 3=baixo-direita.
#[no_mangle]
pub unsafe extern "C" fn fx_arc_q(
    s: *mut FxSurface,
    cx: i32,
    cy: i32,
    r: i32,
    thick: i32,
    qmask: u32,
    rgb: u32,
) {
    if s.is_null() || r <= 0 {
        return;
    }
    let th = thick.max(1);
    unsafe {
        let sref = &mut *s;
        if sref.mapped == 0 {
            let mut yy = -r - th;
            while yy <= r + th {
                let mut xx = -r - th;
                while xx <= r + th {
                    let d = fx_isqrt(xx * xx + yy * yy);
                    if (d - r).abs() <= th / 2 {
                        let q = if xx >= 0 { if yy < 0 { 0 } else { 3 } } else if yy < 0 { 1 } else { 2 };
                        if qmask & (1u32 << q) != 0 {
                            sys_put_pixel(cx + xx, cy + yy, rgb);
                        }
                    }
                    xx += 1;
                }
                yy += 1;
            }
            return;
        }
        gpu_flush();
        let e = r + th + 1;
        dmg_add(s, cx - e, cy - e, e * 2 + 1, e * 2 + 1);
        ring_px(sref, cx, cy, r, th, qmask, rgb);
    }
}

/// Anel circular completo com AA.
#[no_mangle]
pub unsafe extern "C" fn fx_ring(s: *mut FxSurface, cx: i32, cy: i32, r: i32, thick: i32, rgb: u32) {
    fx_arc_q(s, cx, cy, r, thick, 0xF, rgb);
}

/// Linha de Bresenham com espessura em pixels.
#[no_mangle]
pub unsafe extern "C" fn fx_line(
    s: *mut FxSurface,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    thick: i32,
    rgb: u32,
) {
    if s.is_null() {
        return;
    }
    let th = thick.max(1);
    let half = th / 2;
    unsafe {
        let sref = &mut *s;
        let mapped = sref.mapped != 0;
        if mapped {
            gpu_flush();
            let mx = x0.min(x1) - half;
            let my = y0.min(y1) - half;
            let mw = (x0 - x1).abs() + th;
            let mh = (y0 - y1).abs() + th;
            dmg_add(s, mx, my, mw, mh);
        }
        let dx = (x1 - x0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let dy = -(y1 - y0).abs();
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let mut x = x0;
        let mut y = y0;
        loop {
            let mut oy = 0;
            while oy < th {
                let mut ox = 0;
                while ox < th {
                    let pxx = x - half + ox;
                    let pyy = y - half + oy;
                    if mapped {
                        if in_clip(sref, pxx, pyy) {
                            px(sref, pxx, pyy, rgb);
                        }
                    } else {
                        sys_put_pixel(pxx, pyy, rgb);
                    }
                    ox += 1;
                }
                oy += 1;
            }
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }
}

// ---------- texto ----------

static mut GLYPHS: [[u8; 32]; 512] = [[0; 32]; 512];
static mut PSF_MAP: [u16; 256] = [0xFFFF; 256];
static mut GW: u32 = 0;
static mut GH: u32 = 0;
static mut FONT_READY: i32 = 0;
static mut PSF_BUF: [u8; 128 * 1024] = [0; 128 * 1024];

fn rd_u32le(p: *const u8, off: usize) -> u32 {
    unsafe {
        let b0 = p.add(off).read() as u32;
        let b1 = p.add(off + 1).read() as u32;
        let b2 = p.add(off + 2).read() as u32;
        let b3 = p.add(off + 3).read() as u32;
        b0 | (b1 << 8) | (b2 << 16) | (b3 << 24)
    }
}
fn rd_u16le(p: *const u8, off: usize) -> u16 {
    unsafe {
        (p.add(off).read() as u16) | ((p.add(off + 1).read() as u16) << 8)
    }
}

unsafe fn font_load() {
    unsafe {
        if FONT_READY != 0 {
            return;
        }
        FONT_READY = 2;
        GW = 8;
        GH = 16;
        let paths: [*const u8; 2] = [b"/system/fonts/font.psf\0".as_ptr(), b"/boot/font.psf\0".as_ptr()];
        let buf = core::ptr::addr_of_mut!(PSF_BUF) as *mut u8;
        for pi in 0..2 {
            let rd = sys_vfs_read(paths[pi], buf, 128 * 1024);
            if rd < 32 {
                continue;
            }
            let magic = rd_u32le(buf, 0);
            let headersize = rd_u32le(buf, 8);
            let flags = rd_u32le(buf, 12);
            let length = rd_u32le(buf, 16);
            let charsize = rd_u32le(buf, 20);
            let height = rd_u32le(buf, 24);
            let width = rd_u32le(buf, 28);
            if magic != 0x864ab572 || headersize < 32 {
                continue;
            }
            if height == 0 || height > 32 || width == 0 || width > 8 {
                continue;
            }
            if charsize < height || charsize > 32 || length == 0 || length > 512 {
                continue;
            }
            let needed = headersize + length * charsize;
            if needed > rd as u32 {
                continue;
            }
            for i in 0..256 {
                PSF_MAP[i] = 0xFFFF;
            }
            GW = width;
            GH = height;
            let ncopy = core::cmp::min(length, 512);
            for i in 0..ncopy {
                let src = buf.add(headersize as usize + i as usize * charsize as usize);
                for k in 0..charsize as usize {
                    GLYPHS[i as usize][k] = src.add(k).read();
                }
            }
            if flags & 1 != 0 {
                let mut off = needed;
                let mut gi: u32 = 0;
                while off + 1 < rd as u32 && gi < length {
                    let uc = rd_u16le(buf, off as usize);
                    off += 2;
                    if uc == 0xFFFF {
                        gi += 1;
                        continue;
                    }
                    if uc == 0xFFFE {
                        continue;
                    }
                    if uc < 256 && PSF_MAP[uc as usize] == 0xFFFF {
                        PSF_MAP[uc as usize] = gi as u16;
                    }
                }
            } else {
                for i in 0..256 {
                    if (i as u32) < length {
                        PSF_MAP[i] = i as u16;
                    }
                }
            }
            FONT_READY = 1;
            return;
        }
    }
}

/// Mistura fg sobre bg com cobertura alpha 0..255 (antialiasing).
fn blend_aa(fg: u32, bg: u32, a: u32) -> u32 {
    if a >= 255 { return fg; }
    if a == 0 { return bg; }
    let ia = 255 - a;
    let r = (((fg >> 16) & 0xFF) * a + ((bg >> 16) & 0xFF) * ia) / 255;
    let g = (((fg >> 8) & 0xFF) * a + ((bg >> 8) & 0xFF) * ia) / 255;
    let b = ((fg & 0xFF) * a + (bg & 0xFF) * ia) / 255;
    (r << 16) | (g << 8) | b
}

fn glyph_bit(rows: &[u8], gw: i32, gh: i32, x: i32, y: i32) -> u32 {
    if x < 0 || y < 0 || x >= gw || y >= gh { return 0; }
    if ((rows[y as usize] as u32) & (0x80u32 >> (x as u32))) != 0 { 1 } else { 0 }
}

/// Cobertura AA (0..255) num pixel do glyph via filtro tent 3x3 sobre
/// o bitmap binario: suaviza as bordas mantendo as metricas 8xN.
fn tent_alpha(rows: &[u8], gw: i32, gh: i32, col: i32, row: i32) -> u32 {
    let c = glyph_bit(rows, gw, gh, col, row);
    let e = glyph_bit(rows, gw, gh, col - 1, row) + glyph_bit(rows, gw, gh, col + 1, row)
        + glyph_bit(rows, gw, gh, col, row - 1) + glyph_bit(rows, gw, gh, col, row + 1);
    let k = glyph_bit(rows, gw, gh, col - 1, row - 1) + glyph_bit(rows, gw, gh, col + 1, row - 1)
        + glyph_bit(rows, gw, gh, col - 1, row + 1) + glyph_bit(rows, gw, gh, col + 1, row + 1);
    let a = (4 * c + 2 * e + k) * 255 / 16;
    // curva de contraste: corta o halo fraco (que embaçava o texto
    // 8px) e firma os traços; bordas fortes seguem graduadas
    let a2 = (a as i32 * 5) / 3 - 56;
    a2.clamp(0, 255) as u32
}

/// Cobertura AA bilinear ao ampliar o glyph por `sc` (substitui o
/// pixel-doubling serrilhado do fx_text_scaled).
fn bilinear_alpha(rows: &[u8], gw: i32, gh: i32, sc: i32, dx: i32, dy: i32) -> u32 {
    let sx = ((dx * 2 + 1) * 128) / sc - 128;
    let sy = ((dy * 2 + 1) * 128) / sc - 128;
    let x0 = sx.div_euclid(256);
    let fx = sx.rem_euclid(256) as u32;
    let y0 = sy.div_euclid(256);
    let fy = sy.rem_euclid(256) as u32;
    let v = |x: i32, y: i32| -> u32 { glyph_bit(rows, gw, gh, x, y) * 255 };
    let top = v(x0, y0) * (256 - fx) + v(x0 + 1, y0) * fx;
    let bot = v(x0, y0 + 1) * (256 - fx) + v(x0 + 1, y0 + 1) * fx;
    (top * (256 - fy) + bot * fy) / 65536
}

unsafe fn draw_char(s: &FxSurface, x: i32, y: i32, cp_in: u32, fg: u32, bg: u32, transparent: bool) {
    unsafe {
        let mut cp = cp_in;
        let (glyph_row, gw, gh): (&[u8], u32, u32);
        let mut fb_glyph: [u8; 16] = [0; 16];
        if FONT_READY == 1 {
            let mut gi: u16 = 0xFFFF;
            if cp < 256 {
                gi = PSF_MAP[cp as usize];
            }
            if gi == 0xFFFF && cp < 256 {
                gi = PSF_MAP[b'?' as usize];
            }
            if gi == 0xFFFF {
                gi = 0;
            }
            glyph_row = &GLYPHS[gi as usize][..];
            gw = GW;
            gh = GH;
            let _ = &mut fb_glyph;
            for row in 0..gh {
                let yy = y + row as i32;
                if yy < 0 || yy >= s.h as i32 {
                    continue;
                }
                let bits = glyph_row[row as usize];
                for col in 0..gw {
                    let xx = x + col as i32;
                    if xx < 0 || xx >= s.w as i32 {
                        continue;
                    }
                    if s.clip_on != 0 && (xx < s.cx || yy < s.cy || xx >= s.cx + s.cw || yy >= s.cy + s.ch) {
                        continue;
                    }
                    let a = tent_alpha(glyph_row, gw as i32, gh as i32, col as i32, row as i32);
                    if transparent {
                        // Fundo transparente: compoe fg sobre o pixel ja
                        // existente (frost/gradiente) sem pintar bg em
                        // alpha==0 — evita "chips" escuros em paineis.
                        if a != 0 { blend_px(s, xx, yy, fg, a); }
                    } else {
                        let colr = blend_aa(fg, bg, a);
                        px(s, xx, yy, colr);
                    }
                }
            }
            return;
        }
        if cp > 255 {
            cp = b'?' as u32;
        }
        if cp < 32 || (cp >= 127 && cp < 160) {
            cp = b'?' as u32;
        }
        glyph_row = &FONT8X16[(cp & 0xFF) as usize][..];
        gw = 8;
        gh = 16;
        let _ = (gw, gh);
        for row in 0..gh {
            let yy = y + row as i32;
            if yy < 0 || yy >= s.h as i32 {
                continue;
            }
            let bits = glyph_row[row as usize];
            for col in 0..gw {
                let xx = x + col as i32;
                if xx < 0 || xx >= s.w as i32 {
                    continue;
                }
                if s.clip_on != 0 && (xx < s.cx || yy < s.cy || xx >= s.cx + s.cw || yy >= s.cy + s.ch) {
                    continue;
                }
                let a = tent_alpha(glyph_row, gw as i32, gh as i32, col as i32, row as i32);
                if transparent {
                    if a != 0 { blend_px(s, xx, yy, fg, a); }
                } else {
                    let colr = blend_aa(fg, bg, a);
                    px(s, xx, yy, colr);
                }
            }
        }
    }
}

unsafe fn fx_text_scaled_inner(
    s: *mut FxSurface,
    x: i32,
    y_in: i32,
    strp: *const u8,
    fg: u32,
    bg: u32,
    scale: i32,
    transparent: bool,
) {
    if s.is_null() || strp.is_null() {
        return;
    }
    let sc = scale.clamp(1, 4);
    unsafe {
        let surf = &mut *s;
        let len = cstr_len(strp);
        let mut cx = x;
        let mut i = 0usize;
        while i < len {
            let p0 = byte_cstr(strp, len, i);
            if p0 == b'\n' {
                cx = x;
                i += 1;
                continue;
            }
            let p1 = byte_cstr(strp, len, i + 1);
            let p2 = byte_cstr(strp, len, i + 2);
            let p3 = byte_cstr(strp, len, i + 3);
            let (cp, adv): (u32, usize) = if p0 < 0x80 {
                (p0 as u32, 1)
            } else if (p0 & 0xE0) == 0xC0 && (p1 & 0xC0) == 0x80 {
                ((((p0 & 0x1F) as u32) << 6) | ((p1 & 0x3F) as u32), 2)
            } else if (p0 & 0xF0) == 0xE0 && (p1 & 0xC0) == 0x80 && (p2 & 0xC0) == 0x80 {
                ((((p0 & 0x0F) as u32) << 12) | (((p1 & 0x3F) as u32) << 6) | ((p2 & 0x3F) as u32), 3)
            } else if (p0 & 0xF8) == 0xF0 && (p1 & 0xC0) == 0x80 && (p2 & 0xC0) == 0x80 && (p3 & 0xC0) == 0x80 {
                ((((p0 & 0x07) as u32) << 18) | (((p1 & 0x3F) as u32) << 12) | (((p2 & 0x3F) as u32) << 6) | ((p3 & 0x3F) as u32), 4)
            } else {
                (p0 as u32, 1)
            };
            i += adv;
            // seleciona o glyph (mesma logica de draw_char)
            let (gw, gh, glyph): (i32, i32, [u8; 16]) = if FONT_READY == 1 {
                let mut gi: u16 = 0xFFFF;
                if cp < 256 {
                    gi = PSF_MAP[cp as usize];
                }
                if gi == 0xFFFF && cp < 256 {
                    gi = PSF_MAP[b'?' as usize];
                }
                if gi == 0xFFFF {
                    gi = 0;
                }
                let mut g = [0u8; 16];
                let n = GLYPHS[gi as usize].len().min(16);
                g[..n].copy_from_slice(&GLYPHS[gi as usize][..n]);
                (GW as i32, GH as i32, g)
            } else {
                let c = if cp > 255 || cp < 32 || (cp >= 127 && cp < 160) {
                    b'?' as u32
                } else {
                    cp
                };
                (8, 16, FONT8X16[(c & 0xFF) as usize])
            };
            for drow in 0..gh * sc {
                let py = y_in + drow;
                if py < 0 || py >= surf.h as i32 {
                    continue;
                }
                if surf.clip_on != 0 && (py < surf.cy || py >= surf.cy + surf.ch) {
                    continue;
                }
                for dcol in 0..gw * sc {
                    let xx = cx + dcol;
                    if xx < 0 || xx >= surf.w as i32 {
                        continue;
                    }
                    if surf.clip_on != 0 && (xx < surf.cx || xx >= surf.cx + surf.cw) {
                        continue;
                    }
                    let a = if sc == 1 {
                        tent_alpha(&glyph, gw, gh, dcol, drow)
                    } else {
                        bilinear_alpha(&glyph, gw, gh, sc, dcol, drow)
                    };
                    if transparent {
                        if a != 0 { blend_px(surf, xx, py, fg, a); }
                    } else {
                        px(surf, xx, py, blend_aa(fg, bg, a));
                    }
                }
            }
            dmg_add(s, cx, y_in, gw * sc, gh * sc);
            cx += gw * sc;
        }
    }
}

/// Desenha texto com escala inteira (1 = normal, 2 = dobro, 3 = triplo).
/// Usa a mesma fonte bitmap, ampliando cada pixel do glyph — permite
/// titulos e hierarquia visual sem depender de uma fonte vetorial.
#[no_mangle]
pub unsafe extern "C" fn fx_text_scaled(
    s: *mut FxSurface,
    x: i32,
    y_in: i32,
    strp: *const u8,
    fg: u32,
    bg: u32,
    scale: i32,
) {
    fx_text_scaled_inner(s, x, y_in, strp, fg, bg, scale, false);
}

/// Variante transparente de `fx_text_scaled`: compoe fg sobre o pixel
/// existente sem pintar bg onde alpha == 0.
#[no_mangle]
pub unsafe extern "C" fn fx_text_scaled_transparent(
    s: *mut FxSurface,
    x: i32,
    y_in: i32,
    strp: *const u8,
    fg: u32,
    scale: i32,
) {
    fx_text_scaled_inner(s, x, y_in, strp, fg, 0, scale, true);
}

#[no_mangle]
pub unsafe extern "C" fn fx_text(s: *mut FxSurface, x: i32, y_in: i32, strp: *const u8, fg: u32, bg: u32) {
    if s.is_null() || strp.is_null() {
        return;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped == 0 {
            sys_text(x, y_in, strp, fg, bg);
            return;
        }
        gpu_flush();
        font_load();
        let mut y = y_in;
        let mut cx = x;
        let len = cstr_len(strp);
        let mut i = 0usize;
        while i < len {
            let p0 = byte_cstr(strp, len, i);
            if p0 == b'\n' {
                cx = x;
                y += 16;
                i += 1;
                continue;
            }
            let p1 = byte_cstr(strp, len, i + 1);
            let p2 = byte_cstr(strp, len, i + 2);
            let p3 = byte_cstr(strp, len, i + 3);
            let (cp, adv): (u32, usize) = if p0 < 0x80 {
                (p0 as u32, 1)
            } else if (p0 & 0xE0) == 0xC0 && (p1 & 0xC0) == 0x80 {
                ((((p0 & 0x1F) as u32) << 6) | ((p1 & 0x3F) as u32), 2)
            } else if (p0 & 0xF0) == 0xE0 && (p1 & 0xC0) == 0x80 && (p2 & 0xC0) == 0x80 {
                ((((p0 & 0x0F) as u32) << 12) | (((p1 & 0x3F) as u32) << 6) | ((p2 & 0x3F) as u32), 3)
            } else if (p0 & 0xF8) == 0xF0 && (p1 & 0xC0) == 0x80 && (p2 & 0xC0) == 0x80 && (p3 & 0xC0) == 0x80 {
                ((((p0 & 0x07) as u32) << 18) | (((p1 & 0x3F) as u32) << 12) | (((p2 & 0x3F) as u32) << 6) | ((p3 & 0x3F) as u32), 4)
            } else {
                (p0 as u32, 1)
            };
            i += adv;
            dmg_add(s as *mut FxSurface, cx, y, 8, 32);
            draw_char(s, cx, y, cp, fg, bg, false);
            cx += 8;
        }
    }
}

/// Variante transparente de `fx_text`: desenha glifos compondo `fg`
/// com a cobertura AA sobre o pixel ja existente na superficie, sem
/// escrever `bg` onde alpha == 0. Usar sobre paineis frost/gradiente
/// para evitar "chips" de fundo solido atras de cada glifo.
#[no_mangle]
pub unsafe extern "C" fn fx_text_transparent(s: *mut FxSurface, x: i32, y_in: i32, strp: *const u8, fg: u32) {
    if s.is_null() || strp.is_null() {
        return;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped == 0 {
            // Sem surface mapeada nao ha como compor sobre o pixel
            // existente; cai no texto do sys (opaco) como melhor
            // esforco.
            sys_text(x, y_in, strp, fg, 0x000000);
            return;
        }
        gpu_flush();
        font_load();
        let mut y = y_in;
        let mut cx = x;
        let len = cstr_len(strp);
        let mut i = 0usize;
        while i < len {
            let p0 = byte_cstr(strp, len, i);
            if p0 == b'\n' {
                cx = x;
                y += 16;
                i += 1;
                continue;
            }
            let p1 = byte_cstr(strp, len, i + 1);
            let p2 = byte_cstr(strp, len, i + 2);
            let p3 = byte_cstr(strp, len, i + 3);
            let (cp, adv): (u32, usize) = if p0 < 0x80 {
                (p0 as u32, 1)
            } else if (p0 & 0xE0) == 0xC0 && (p1 & 0xC0) == 0x80 {
                ((((p0 & 0x1F) as u32) << 6) | ((p1 & 0x3F) as u32), 2)
            } else if (p0 & 0xF0) == 0xE0 && (p1 & 0xC0) == 0x80 && (p2 & 0xC0) == 0x80 {
                ((((p0 & 0x0F) as u32) << 12) | (((p1 & 0x3F) as u32) << 6) | ((p2 & 0x3F) as u32), 3)
            } else if (p0 & 0xF8) == 0xF0 && (p1 & 0xC0) == 0x80 && (p2 & 0xC0) == 0x80 && (p3 & 0xC0) == 0x80 {
                ((((p0 & 0x07) as u32) << 18) | (((p1 & 0x3F) as u32) << 12) | (((p2 & 0x3F) as u32) << 6) | ((p3 & 0x3F) as u32), 4)
            } else {
                (p0 as u32, 1)
            };
            i += adv;
            dmg_add(s as *mut FxSurface, cx, y, 8, 32);
            draw_char(s, cx, y, cp, fg, 0, true);
            cx += 8;
        }
    }
}

// ---------- BMP ----------

static mut FILEBUF: [u8; 2 * 1024 * 1024] = [0; 2 * 1024 * 1024];
static mut RGBA_POOL: [[u8; 4 * 1024 * 1024]; 2] = [[0; 4 * 1024 * 1024]; 2];

#[derive(Clone, Copy)]
struct BmpEnt {
    path: [u8; 64],
    w: i32,
    h: i32,
    rgba: *mut u8,
}
static mut BMP_CACHE: [BmpEnt; 2] = [
    BmpEnt { path: [0; 64], w: 0, h: 0, rgba: core::ptr::null_mut() },
    BmpEnt { path: [0; 64], w: 0, h: 0, rgba: core::ptr::null_mut() },
];
static mut BMP_NEXT: i32 = 0;

fn bmp_cache_idx(path: *const u8, path_len: usize) -> Option<usize> {
    unsafe {
        for i in 0..2 {
            let e = &BMP_CACHE[i];
            if e.rgba.is_null() {
                continue;
            }
            // fx_seq(entry.path, path): iguais ate o NUL coincidente
            let mut eq = false;
            for j in 0..64 {
                let a = e.path[j];
                let b = byte_cstr(path, path_len, j);
                if a != b {
                    break;
                }
                if a == 0 {
                    eq = true;
                    break;
                }
            }
            if eq {
                return Some(i);
            }
        }
        None
    }
}

fn bmp_get(path: *const u8) -> Option<usize> {
    unsafe {
        if path.is_null() {
            return None;
        }
        let plen = cstr_len(path);
        if let Some(i) = bmp_cache_idx(path, plen) {
            return Some(i);
        }
        let buf = core::ptr::addr_of_mut!(FILEBUF) as *mut u8;
        let rd = sys_vfs_read(path, buf, 2 * 1024 * 1024);
        if rd < 54 {
            return None;
        }
        if buf.read() != b'B' || buf.add(1).read() != b'M' {
            return None;
        }
        let data_off = rd_u32le(buf, 10);
        let dib = rd_u32le(buf, 14);
        if dib < 40 || data_off >= rd as u32 {
            return None;
        }
        let mut bw = rd_i32le(buf, 18);
        let mut bh = rd_i32le(buf, 22);
        let bpp = rd_u16le(buf, 28) as u32;
        let comp = rd_u32le(buf, 30);
        if bw <= 0 || bh == 0 || comp != 0 || (bpp != 32 && bpp != 24) {
            return None;
        }
        let mut top_down = false;
        if bh < 0 {
            bh = -bh;
            top_down = true;
        }
        if (bw as u32 as u64) * (bh as u32 as u64) * 4 > (4 * 1024 * 1024) as u64 {
            return None;
        }
        let slot = (BMP_NEXT & 1) as usize;
        BMP_NEXT = BMP_NEXT.wrapping_add(1);
        let rgba = RGBA_POOL[slot].as_mut_ptr();
        let row_bytes = ((bw as u32 * (bpp / 8)) + 3) & !3u32;
        if data_off.wrapping_add(row_bytes.wrapping_mul(bh as u32)) > rd as u32 {
            return None;
        }
        let mut has_alpha = false;
        if bpp == 32 {
            let mut ry = 0i32;
            while ry < bh && !has_alpha {
                let row = buf.add(data_off as usize + ry as usize * row_bytes as usize);
                let mut rx = 0i32;
                while rx < bw {
                    if row.add(rx as usize * 4 + 3).read() != 0 {
                        has_alpha = true;
                        break;
                    }
                    rx += 1;
                }
                ry += 1;
            }
        }
        for syi in 0..bh {
            let ry = if top_down { syi } else { bh - 1 - syi };
            let row = buf.add(data_off as usize + ry as usize * row_bytes as usize);
            for sxi in 0..bw {
                let (b, g, r, a): (u8, u8, u8, u8) = if bpp == 32 {
                    let bb = row.add(sxi as usize * 4).read();
                    let gg = row.add(sxi as usize * 4 + 1).read();
                    let rr = row.add(sxi as usize * 4 + 2).read();
                    let mut aa = row.add(sxi as usize * 4 + 3).read();
                    if !has_alpha {
                        aa = 255;
                    }
                    (bb, gg, rr, aa)
                } else {
                    (
                        row.add(sxi as usize * 3).read(),
                        row.add(sxi as usize * 3 + 1).read(),
                        row.add(sxi as usize * 3 + 2).read(),
                        255,
                    )
                };
                let o = (syi as usize * bw as usize + sxi as usize) * 4;
                rgba.add(o).write(r);
                rgba.add(o + 1).write(g);
                rgba.add(o + 2).write(b);
                rgba.add(o + 3).write(a);
            }
        }
        let e = &mut BMP_CACHE[slot];
        let mut i = 0usize;
        while i < plen && i < 63 {
            e.path[i] = byte_cstr(path, plen, i);
            i += 1;
        }
        e.path[i] = 0;
        e.w = bw;
        e.h = bh;
        e.rgba = rgba;
        Some(slot)
    }
}

fn rd_i32le(p: *const u8, off: usize) -> i32 {
    rd_u32le(p, off) as i32
}

fn in_round(x: i32, y: i32, w: i32, h: i32, r: i32) -> bool {
    if r <= 0 {
        return true;
    }
    let mut cx = 0i32;
    let mut cy = 0i32;
    if x < r {
        cx = (r - 1) - x;
    } else if x >= w - r {
        cx = x - (w - r);
    }
    if y < r {
        cy = (r - 1) - y;
    } else if y >= h - r {
        cy = y - (h - r);
    }
    if cx != 0 && cy != 0 {
        return cx.wrapping_mul(cx).wrapping_add(cy.wrapping_mul(cy)) < r.wrapping_mul(r);
    }
    true
}

#[no_mangle]
pub unsafe extern "C" fn fx_draw_bmp_scaled(s: *mut FxSurface, path: *const u8, x: i32, y: i32, w: i32, h: i32, radius: i32) -> i32 {
    if s.is_null() || path.is_null() {
        return -1;
    }
    unsafe {
        let s = &mut *s;
        if s.mapped != 0 {
            gpu_flush();
        }
        if s.kind == 1 && s.mapped != 0 {
            if s.clip_on != 0 {
                sys_fb_set_clip(s.cx, s.cy, s.cw, s.ch);
            }
            let r = sys_draw_bmp_scaled(path, x, y, w, h, radius);
            if s.clip_on != 0 {
                sys_fb_reset_clip();
            }
            {
                let dw2 = if w > 0 { w } else { s.w as i32 };
                let dh2 = if h > 0 { h } else { s.h as i32 };
                let mut dx0 = x;
                let mut dy0 = y;
                let mut dx1 = x + dw2;
                let mut dy1 = y + dh2;
                if dx0 < 0 { dx0 = 0; }
                if dy0 < 0 { dy0 = 0; }
                if dx1 > s.w as i32 { dx1 = s.w as i32; }
                if dy1 > s.h as i32 { dy1 = s.h as i32; }
                if s.clip_on != 0 {
                    if dx0 < s.cx { dx0 = s.cx; }
                    if dy0 < s.cy { dy0 = s.cy; }
                    if dx1 > s.cx + s.cw { dx1 = s.cx + s.cw; }
                    if dy1 > s.cy + s.ch { dy1 = s.cy + s.ch; }
                }
                if dx1 > dx0 && dy1 > dy0 {
                    dmg_add(s as *mut FxSurface, dx0, dy0, dx1 - dx0, dy1 - dy0);
                }
            }
            return if r == 0 { 0 } else { -1 };
        }
        if s.mapped == 0 {
            return if sys_draw_bmp_scaled(path, x, y, w, h, radius) == 0 { 0 } else { -1 };
        }
        let ci = match bmp_get(path) {
            Some(i) => i,
            None => return -1,
        };
        let (cw, ch, rgba) = {
            let e = &BMP_CACHE[ci];
            (e.w, e.h, e.rgba)
        };
        let outw = if w > 0 { w } else { cw };
        let outh = if h > 0 { h } else { ch };
        if outw <= 0 || outh <= 0 {
            return -1;
        }
        let identity = outw == cw && outh == ch;
        // dmg unico para o retangulo destino (clippado)
        let mut bdx0 = x;
        let mut bdy0 = y;
        let mut bdx1 = x + outw;
        let mut bdy1 = y + outh;
        if bdx0 < 0 { bdx0 = 0; }
        if bdy0 < 0 { bdy0 = 0; }
        if bdx1 > s.w as i32 { bdx1 = s.w as i32; }
        if bdy1 > s.h as i32 { bdy1 = s.h as i32; }
        if s.clip_on != 0 {
            if bdx0 < s.cx { bdx0 = s.cx; }
            if bdy0 < s.cy { bdy0 = s.cy; }
            if bdx1 > s.cx + s.cw { bdx1 = s.cx + s.cw; }
            if bdy1 > s.cy + s.ch { bdy1 = s.cy + s.ch; }
        }
        if bdx1 > bdx0 && bdy1 > bdy0 {
            dmg_add(s as *mut FxSurface, bdx0, bdy0, bdx1 - bdx0, bdy1 - bdy0);
        }
        for syi in 0..outh {
            let dy = y + syi;
            if dy < 0 || dy >= s.h as i32 {
                continue;
            }
            let (y0s, y1s, wy) = if identity {
                (syi as u32, syi as u32, 0u32)
            } else {
                let fy_fp = (((syi * 2 + 1) as i64 * (ch as i64) * 128 / (outh as i64)) - 128) as i32;
                let y0s = fy_fp.div_euclid(256).clamp(0, ch - 1) as u32;
                let y1s = (fy_fp.div_euclid(256) + 1).clamp(0, ch - 1) as u32;
                (y0s, y1s, fy_fp.rem_euclid(256) as u32)
            };
            for sxi in 0..outw {
                let dx = x + sxi;
                if dx < 0 || dx >= s.w as i32 {
                    continue;
                }
                if s.clip_on != 0 && (dx < s.cx || dy < s.cy || dx >= s.cx + s.cw || dy >= s.cy + s.ch) {
                    continue;
                }
                if radius > 0 && !in_round(sxi, syi, outw, outh, radius) {
                    continue;
                }
                let (x0s, x1s, wx) = if identity {
                    (sxi as u32, sxi as u32, 0u32)
                } else {
                    let fx_fp = (((sxi * 2 + 1) as i64 * (cw as i64) * 128 / (outw as i64)) - 128) as i32;
                    let x0s = fx_fp.div_euclid(256).clamp(0, cw - 1) as u32;
                    let x1s = (fx_fp.div_euclid(256) + 1).clamp(0, cw - 1) as u32;
                    (x0s, x1s, fx_fp.rem_euclid(256) as u32)
                };
                let o00 = (y0s * cw as u32 + x0s) * 4;
                let o10 = (y0s * cw as u32 + x1s) * 4;
                let o01 = (y1s * cw as u32 + x0s) * 4;
                let o11 = (y1s * cw as u32 + x1s) * 4;
                let w00 = (256 - wx) * (256 - wy);
                let w10 = wx * (256 - wy);
                let w01 = (256 - wx) * wy;
                let w11 = wx * wy;
                let ga = |o: u32| rgba.add(o as usize + 3).read() as u32;
                let a00 = ga(o00);
                let a10 = ga(o10);
                let a01 = ga(o01);
                let a11 = ga(o11);
                let a = (a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11) >> 16;
                if a == 0 {
                    continue;
                }
                let gc = |o: u32, c: usize| rgba.add(o as usize + c).read() as u32;
                // premultiplica por alpha antes de interpolar (evita halo de borda)
                let r = ((gc(o00, 0) * a00 * w00 + gc(o10, 0) * a10 * w10 + gc(o01, 0) * a01 * w01 + gc(o11, 0) * a11 * w11) / 255) >> 16;
                let g = ((gc(o00, 1) * a00 * w00 + gc(o10, 1) * a10 * w10 + gc(o01, 1) * a01 * w01 + gc(o11, 1) * a11 * w11) / 255) >> 16;
                let b = ((gc(o00, 2) * a00 * w00 + gc(o10, 2) * a10 * w10 + gc(o01, 2) * a01 * w01 + gc(o11, 2) * a11 * w11) / 255) >> 16;
                let r = r.min(a);
                let g = g.min(a);
                let b = b.min(a);
                if a >= 255 {
                    px(s, dx, dy, (r << 16) | (g << 8) | b);
                } else {
                    let dst = px_get(s, dx, dy);
                    let dr = (dst >> 16) & 0xFF;
                    let dg = (dst >> 8) & 0xFF;
                    let db = dst & 0xFF;
                    let ia = 255 - a;
                    // src premultiplicado: out = src_premul + dst*(1-a)
                    let nr = (r + (dr * ia) / 255).min(255);
                    let ng = (g + (dg * ia) / 255).min(255);
                    let nb = (b + (db * ia) / 255).min(255);
                    px(s, dx, dy, (nr << 16) | (ng << 8) | nb);
                }
            }
        }
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_draw_bmp(s: *mut FxSurface, path: *const u8, x: i32, y: i32) -> i32 {
    if s.is_null() || path.is_null() {
        return -1;
    }
    unsafe {
        if (*s).mapped == 0 {
            return if sys_draw_bmp(path, x, y) == 0 { 0 } else { -1 };
        }
        fx_draw_bmp_scaled(s, path, x, y, 0, 0, 0)
    }
}

// ---------- fila / present / GPU ----------

#[no_mangle]
pub unsafe extern "C" fn fx_set_clip(s: *mut FxSurface, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        if !s.is_null() && (*s).mapped != 0 {
            let s = &mut *s;
            s.clip_on = 1;
            s.cx = x;
            s.cy = y;
            s.cw = w;
            s.ch = h;
            return;
        }
        sys_fb_set_clip(x, y, w, h);
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_reset_clip(s: *mut FxSurface) {
    unsafe {
        if !s.is_null() && (*s).mapped != 0 {
            (*s).clip_on = 0;
            return;
        }
        sys_fb_reset_clip();
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_damage(s: *mut FxSurface, x: i32, y: i32, w: i32, h: i32) {
    unsafe { dmg_add(s, x, y, w, h) }
}

unsafe fn present_current(s: *mut FxSurface) {
    unsafe {
        let s = &mut *s;
        // Passo 1 do modelo compositor: superficie de CLIENTE mapeada
        // apresenta pela FILA (swap com fence), nao por damage-notify.
        // O servidor apenas flipa o que a fence confirmou. Falha em
        // qualquer ponto -> cai para o caminho damage legado abaixo.
        if s.kind == 2 && s.gpu != 0 && s.bpp == 4 && gpu_available() {
            let mut ops = [FxOp { op: 0, dst_tid: 0, dx: 0, dy: 0, src_tid: 0, sx: 0, sy: 0, w: 0, h: 0, color: 0 }; FX_DMG_MAX];
            let mut n = 0usize;
            for i in 0..(s.ncur.max(0) as usize) {
                let r = s.cur[i];
                if r.w <= 0 || r.h <= 0 || n >= FX_DMG_MAX {
                    continue;
                }
                ops[n] = FxOp {
                    op: FX_OP_PRESENT, dst_tid: -2, dx: 0, dy: 0,
                    src_tid: 0, sx: r.x, sy: r.y, w: r.w, h: r.h, color: 0,
                };
                n += 1;
            }
            if n > 0 {
                let mut fence: u32 = 0;
                if fx_queue_submit(core::ptr::addr_of_mut!(FILL_Q), ops.as_ptr(), n as i32, &mut fence) == 0 && fence != 0 {
                    // Fence curta (FX_FENCE_TIMEOUT_MS): em timeout o
                    // present cai no caminho damage legado abaixo
                    // (sys_fx_damage por retangulo) — o PRESENT ja'
                    // submetido segue na fila FIFO do kernel e o damage
                    // leva a regiao a tela sem depender do fence. cur/
                    // pend so' zeram no sucesso ou no fim da funcao,
                    // como antes: nenhum estado corrompido, apenas nao
                    // esperar quando a GPU atrasar.
                    if fx_fence_wait(core::ptr::addr_of_mut!(FILL_Q), fence, FX_FENCE_TIMEOUT_MS) == 0 {
                        s.cur_on = 0;
                        s.ncur = 0;
                        return;
                    }
                }
            }
        }
        if s.kind == 1 {
            // Desktop: UM present por frame (uniao dos retangulos).
            // Present por retangulo fazia o 1o girar o flip e os
            // demais copiarem BCS sobre o buffer EM EXIBICAO —
            // frame rasgado ao vivo (fundo/paredes sobre as
            // janelas a cada atualizacao, HW #953).
            let (mut ux0, mut uy0, mut ux1, mut uy1) = (0i32, 0i32, 0i32, 0i32);
            let mut any = false;
            for i in 0..(s.ncur.max(0) as usize) {
                let r = s.cur[i];
                if r.w <= 0 || r.h <= 0 {
                    continue;
                }
                if !any {
                    ux0 = r.x;
                    uy0 = r.y;
                    ux1 = r.x + r.w;
                    uy1 = r.y + r.h;
                    any = true;
                } else {
                    if r.x < ux0 { ux0 = r.x; }
                    if r.y < uy0 { uy0 = r.y; }
                    if r.x + r.w > ux1 { ux1 = r.x + r.w; }
                    if r.y + r.h > uy1 { uy1 = r.y + r.h; }
                }
            }
            if any && ux1 > ux0 && uy1 > uy0 {
                sys_fx_desktop_present(s.handle, ux0, uy0, ux1 - ux0, uy1 - uy0);
            }
        } else {
            for i in 0..(s.ncur.max(0) as usize) {
                let r = s.cur[i];
                if r.w <= 0 || r.h <= 0 {
                    continue;
                }
                if s.kind == 3 {
                    // Superficie arbitraria (render target): nao tem
                    // present p/ o desktop — quem apresenta e' COPY/
                    // PRESENT explicito na fila. Mandar p/ o caminho do
                    // desktop girava flip sob o CR3 errado (remap da
                    // arena no processo chamador) e dessincronizava o
                    // servidor (HW #936/#941: quad stale + wallpaper
                    // piscando sobre as janelas).
                } else {
                    sys_fx_damage(r.x, r.y, r.w, r.h);
                }
            }
        }
        s.cur_on = 0;
        s.ncur = 0;
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_present(s: *mut FxSurface) {
    unsafe {
        if !s.is_null() && (*s).mapped != 0 {
            gpu_flush();
            dmg_commit(s);
            if (*s).cur_on != 0 {
                present_current(s);
            }
            return;
        }
        sys_present();
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_present_rect(s: *mut FxSurface, x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        if !s.is_null() && (*s).mapped != 0 {
            gpu_flush();
            dmg_add(s, x, y, w, h);
            dmg_commit(s);
            if (*s).cur_on != 0 {
                present_current(s);
            }
            return;
        }
        sys_present();
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_copy_gpu(dst_tid: i32, dx: i32, dy: i32, src_tid: i32, sx: i32, sy: i32, w: i32, h: i32) -> i32 {
    unsafe {
        gpu_flush();
        let d = FxCopyDesc { dst_tid, dx, dy, src_tid, sx, sy, w, h };
        if sys_fx_copy_gpu(&d) == 0 { 0 } else { -1 }
    }
}

/// Blit assincrono pela fila (modelo submit+fence): copia o retangulo
/// src->dst e devolve a fence em `fence_out` SEM esperar na hora —
/// quem chama decide quando sincronizar (`fx_fence_wait`). Em
/// qualquer falha de fila/GPU cai para o caminho sincrono 84.
/// `dst_tid==-2` = backbuffer desktop; `0` = propria janela.
#[no_mangle]
pub unsafe extern "C" fn fx_blit_async(
    dst: *mut FxSurface, dx: i32, dy: i32,
    src: *mut FxSurface, sx: i32, sy: i32,
    w: i32, h: i32, fence_out: *mut u32,
) -> i32 {
    if dst.is_null() || src.is_null() || w <= 0 || h <= 0 {
        return -1;
    }
    unsafe {
        if gpu_available() {
            let dst_tid = (*dst).handle as i32;
            let src_tid = (*src).handle as i32;
            // handles 0 = janela propria do chamador nos dois lados
            let op = FxOp {
                op: FX_OP_COPY,
                dst_tid: if (*dst).kind == 1 { -2 } else { dst_tid },
                dx, dy,
                src_tid, sx, sy, w, h, color: 0,
            };
            let mut fence: u32 = 0;
            if fx_queue_submit(core::ptr::addr_of_mut!(FILL_Q), &op, 1, &mut fence) == 0 && fence != 0 {
                if !fence_out.is_null() {
                    fence_out.write(fence);
                }
                return 0;
            }
        }
        fx_copy_gpu(
            if (*dst).kind == 1 { -2 } else { (*dst).handle as i32 },
            dx, dy,
            (*src).handle as i32, sx, sy, w, h,
        )
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_copy_within(s: *mut FxSurface, dx: i32, dy: i32, sx: i32, sy: i32, w_in: i32, h_in: i32) -> i32 {
    if s.is_null() {
        return -1;
    }
    unsafe {
        let s = &mut *s;
        let mut w = w_in;
        let mut h = h_in;
        if s.mapped == 0 || w <= 0 || h <= 0 {
            return -1;
        }
        gpu_flush();
        if fx_copy_gpu(0, dx, dy, 0, sx, sy, w, h) == 0 {
            return 0;
        }
        if dx < 0 || dy < 0 || sx < 0 || sy < 0 {
            return -1;
        }
        if dx + w > s.w as i32 { w = s.w as i32 - dx; }
        if dy + h > s.h as i32 { h = s.h as i32 - dy; }
        if sx + w > s.w as i32 { w = s.w as i32 - sx; }
        if sy + h > s.h as i32 { h = s.h as i32 - sy; }
        if w <= 0 || h <= 0 {
            return 0;
        }
        let rowb = (w as u32).wrapping_mul(s.bpp) as usize;
        if dy <= sy {
            for r in 0..h {
                memmove_impl(
                    s.base.add((dy + r) as usize * s.pitch as usize + dx as usize * s.bpp as usize),
                    s.base.add((sy + r) as usize * s.pitch as usize + sx as usize * s.bpp as usize),
                    rowb,
                );
            }
        } else {
            let mut r = h - 1;
            while r >= 0 {
                memmove_impl(
                    s.base.add((dy + r) as usize * s.pitch as usize + dx as usize * s.bpp as usize),
                    s.base.add((sy + r) as usize * s.pitch as usize + sx as usize * s.bpp as usize),
                    rowb,
                );
                r -= 1;
            }
        }
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_commit_window(tid: i32) {
    unsafe {
        gpu_flush();
        sys_win_blit(tid);
    }
}

#[no_mangle]
pub unsafe extern "C" fn fx_warm_bmp(path: *const u8, w: i32, h: i32) {
    unsafe { sys_fx_warm_bmp(path, w, h) };
}

// ---------- primitivas modernas (aditivas, p/ chrome de apps) ----------

/// Gradiente vertical top->bottom (0xRRGGBB). Usado em barras/pills
/// de chrome. Sem GPU: linhas escritas pela CPU; damage registrado.
#[no_mangle]
pub unsafe extern "C" fn fx_fill_gradient_v(
    s: *mut FxSurface,
    x0: i32,
    y0: i32,
    w0: i32,
    h0: i32,
    top: u32,
    bottom: u32,
) {
    if s.is_null() || w0 <= 0 || h0 <= 0 {
        return;
    }
    unsafe {
        let sref = &mut *s;
        if sref.mapped == 0 {
            sys_fill(x0, y0, w0, h0, top);
            return;
        }
        let (mut x, mut y, mut w, mut h) = (x0, y0, w0, h0);
        if x < 0 { w += x; x = 0; }
        if y < 0 { h += y; y = 0; }
        if x >= sref.w as i32 || y >= sref.h as i32 || w <= 0 || h <= 0 {
            return;
        }
        if x + w > sref.w as i32 { w = sref.w as i32 - x; }
        if y + h > sref.h as i32 { h = sref.h as i32 - y; }
        if sref.clip_on != 0 {
            if x < sref.cx { w -= sref.cx - x; x = sref.cx; }
            if y < sref.cy { h -= sref.cy - y; y = sref.cy; }
            if x + w > sref.cx + sref.cw { w = (sref.cx + sref.cw) - x; }
            if y + h > sref.cy + sref.ch { h = (sref.cy + sref.ch) - y; }
            if w <= 0 || h <= 0 { return; }
        }
        gpu_flush();
        dmg_add(s, x, y, w, h);
        let (tr, tg, tb) = ((top >> 16) & 0xFF, (top >> 8) & 0xFF, top & 0xFF);
        let (br, bgc, bb) = ((bottom >> 16) & 0xFF, (bottom >> 8) & 0xFF, bottom & 0xFF);
        let rows_total = h0.max(1);
        for r in 0..h {
            let src_row = (y + r - y0).max(0);
            let t: u32 = if rows_total > 1 {
                ((src_row as u32) * 255) / ((rows_total - 1) as u32)
            } else {
                0
            };
            let mix = |a: u32, b: u32| -> u32 { (a * (255 - t) + b * t) / 255 };
            let rgb = (mix(tr, br) << 16) | (mix(tg, bgc) << 8) | mix(tb, bb);
            if sref.bpp == 4 {
                let rowp = (sref.base.add((y + r) as usize * sref.pitch as usize) as *mut u32).add(x as usize);
                let mut cx = 0i32;
                while cx < w {
                    rowp.add(cx as usize).write_unaligned(rgb);
                    cx += 1;
                }
            } else {
                let b0 = rgb as u8;
                let b1 = (rgb >> 8) as u8;
                let b2 = (rgb >> 16) as u8;
                let rowp = sref.base.add((y + r) as usize * sref.pitch as usize).add((x as usize) * 3);
                let mut cx = 0i32;
                while cx < w {
                    rowp.add((cx as usize) * 3).write(b0);
                    rowp.add((cx as usize) * 3 + 1).write(b1);
                    rowp.add((cx as usize) * 3 + 2).write(b2);
                    cx += 1;
                }
            }
        }
    }
}

/// Sombra suave (4 camadas alpha) sob um retangulo arredondado —
/// elevacao visual de cards/pills sobre o fundo do app.
#[no_mangle]
pub unsafe extern "C" fn fx_shadow_rounded(
    s: *mut FxSurface,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    r: i32,
    rgb: u32,
    alpha: i32,
) {
    if s.is_null() || w <= 0 || h <= 0 || alpha <= 0 {
        return;
    }
    unsafe {
        if (*s).mapped == 0 {
            return;
        }
        let a0 = alpha.clamp(0, 255);
        let mut k: i32 = 4;
        while k >= 1 {
            let exp = k * 2;
            let a = (a0 * (5 - k)) / 4;
            fx_fill_rounded_a(s, x - exp / 2, y + 2, w + exp, h + exp, r + exp / 2, rgb, a);
            k -= 1;
        }
    }
}

/// Texto centrado na area (ASCII: 8px/caractere, como fx_text).
#[no_mangle]
pub unsafe extern "C" fn fx_text_centered(
    s: *mut FxSurface,
    area_x: i32,
    area_w: i32,
    y: i32,
    strp: *const u8,
    fg: u32,
    bg: u32,
) {
    if s.is_null() || strp.is_null() || area_w <= 0 {
        return;
    }
    unsafe {
        let len = cstr_len(strp) as i32;
        let tw = len * 8;
        let mut x = area_x + (area_w - tw) / 2;
        if x < area_x { x = area_x; }
        fx_text(s, x, y, strp, fg, bg);
    }
}
