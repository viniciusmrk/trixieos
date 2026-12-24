//! Servidor grafico do TrixieOS em Rust — porta completa do
//! compositor (servidor-grafico.c), binario no_std freestanding.
//!
//! Compositor simples estilo Wayland/X11 server-side decorations:
//! papel de parede, barra superior, icones e dock; apps em JANELA
//! via launch_gui (conteudo em winbuf); decoracao/botoes do
//! servidor e composicao via win_blit (libirongfx); clique foca,
//! vermelho fecha (kill); mouse via get_event bloqueante do
//! kernel (USB/PS2) com cursor software ou HW.
//! A logica pura vem do modulo srvlogic (fonte canonica em
//! ../serverlogic, gerada pelo build.rs); o desenho usa a
//! trixie-irongfx. Sem cargo, o build cai para o servidor C.
#![no_std]
#![no_main]

use core::arch::asm;

mod srvlogic {
    include!(concat!(env!("OUT_DIR"), "/serverlogic.rs"));
}
mod cursor_bitmap;
use cursor_bitmap::{CURSOR_COV, CURSOR_OUTLINE};

use trixie_irongfx::{FxOp, FxQueue, FxRect, FxSurface};

const SLOT_W: i32 = 60;
const DOCK_H: i32 = 64;
const TOPBAR_H: i32 = 24;
const DOCK_N: usize = 4;
const DRV_MAX: usize = 4;
const CUR_W: i32 = 10;
const CUR_H: i32 = 16;
const CUR_BOX_W: usize = (CUR_W + 4) as usize;
const CUR_BOX_H: usize = (CUR_H + 4) as usize;

const THEME_TITLE_A: &[u8] = b"/system/temas/padrao/titlebar-a.bmp\0";
const THEME_TITLE_I: &[u8] = b"/system/temas/padrao/titlebar-i.bmp\0";
const THEME_WINBG_A: &[u8] = b"/system/temas/padrao/winbg-a.bmp\0";
const THEME_WINBG_I: &[u8] = b"/system/temas/padrao/winbg-i.bmp\0";
const THEME_TOPBAR: &[u8] = b"/system/temas/padrao/topbar.bmp\0";
const THEME_DOCK: &[u8] = b"/system/temas/padrao/dock.bmp\0";
const THEME_WALLPAPER: &[u8] = b"/system/temas/padrao/wallpaper.bmp\0";

// ---------- syscalls ----------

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
unsafe fn sys_write(s: *const u8) -> i64 { unsafe { sc(1, s as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_reboot() -> ! {
    unsafe { sc(40, 0, 0, 0, 0, 0, 0) };
    loop { unsafe { asm!("pause") } }
}
unsafe fn sys_shutdown() -> ! {
    unsafe { sc(41, 0, 0, 0, 0, 0, 0) };
    loop { unsafe { asm!("pause") } }
}
unsafe fn sys_kill(id: i32) -> i64 { unsafe { sc(43, id as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_launch_gui(path: *const u8, title: *const u8) -> i64 {
    unsafe { sc(47, path as i64, title as i64, 0, 0, 0, 0) }
}
unsafe fn sys_fb_info(o: *mut FbInfo) -> i64 { unsafe { sc(10, o as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_fb_set_clip(x: i32, y: i32, w: i32, h: i32) -> i64 {
    unsafe { sc(71, x as i64, y as i64, w as i64, h as i64, 0, 0) }
}
unsafe fn sys_fb_reset_clip() -> i64 { unsafe { sc(72, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_cursor_set(x: i32, y: i32) -> i64 { unsafe { sc(76, x as i64, y as i64, 0, 0, 0, 0) } }
unsafe fn sys_get_event(e: *mut AppEvent) -> i64 { unsafe { sc(16, e as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_sleep_ms(ms: i64) { unsafe { sc(17, ms, 0, 0, 0, 0, 0) }; }
unsafe fn sys_get_event_to(e: *mut AppEvent, timeout_ms: i64) -> i64 {
    unsafe { sc(16, e as i64, timeout_ms, 0, 0, 0, 0) }
}
unsafe fn sys_ticks() -> i64 { unsafe { sc(18, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_wall_seconds() -> i64 { unsafe { sc(79, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_vfs_read(path: *const u8, buf: *mut u8, max: usize) -> i64 {
    unsafe { sc(30, path as i64, buf as i64, max as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_list(path: *const u8, buf: *mut VfsNode, max: i32) -> i64 {
    unsafe { sc(32, path as i64, buf as i64, max as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_stat(path: *const u8, st: *mut VfsStat) -> i64 {
    unsafe {
        let mut sz: u32 = 0;
        let mut tp: u32 = 0;
        let r = sc(33, path as i64, &mut sz as *mut u32 as i64, &mut tp as *mut u32 as i64, 0, 0, 0);
        if r == 0 && !st.is_null() {
            (*st).inode = 0;
            (*st).ty = tp as u8;
            (*st).size = sz;
        }
        r
    }
}
unsafe fn sys_blk_list(o: *mut BlkInfo, max: i32) -> i64 {
    unsafe { sc(77, o as i64, max as i64, 0, 0, 0, 0) }
}
unsafe fn sys_win_list(buf: *mut WinInfo, max: i32) -> i64 {
    unsafe { sc(60, buf as i64, max as i64, 0, 0, 0, 0) }
}
unsafe fn sys_win_focus(tid: i32) -> i64 { unsafe { sc(62, tid as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_win_front(tid: i32) -> i64 { unsafe { sc(105, tid as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_win_push_event(tid: i32, ty: i32, key: i32, mx: i32, my: i32, mb: i32) -> i64 {
    unsafe { sc(63, tid as i64, ty as i64, key as i64, mx as i64, my as i64, mb as i64) }
}
unsafe fn sys_win_move(tid: i32, x: i32, y: i32) -> i64 { unsafe { sc(64, tid as i64, x as i64, y as i64, 0, 0, 0) } }
unsafe fn sys_win_minimize(tid: i32, min: i32) -> i64 { unsafe { sc(65, tid as i64, min as i64, 0, 0, 0, 0) } }
unsafe fn sys_win_resize(tid: i32, x: i32, y: i32, w: i32, h: i32, maxim: i32) -> i64 {
    unsafe { sc(66, tid as i64, x as i64, y as i64, w as i64, h as i64, maxim as i64) }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct FbInfo {
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct AppEvent {
    ty: i32,
    key: i32,
    mx: i32,
    my: i32,
    mb: i32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct BlkInfo {
    name: [u8; 16],
    sectors: u64,
    sector_size: u32,
    removable: u32,
    online: u32,
    pad: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct VfsNode {
    name: [u8; 64],
    inode: u32,
    ty: u8,
    size: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct VfsStat {
    inode: u32,
    ty: u8,
    size: u32,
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
const ZERO_WIN: WinInfo = WinInfo {
    tid: 0, x: 0, y: 0, w: 0, h: 0, wx: 0, wy: 0, ww: 0, wh: 0,
    title: [0; 48], minimized: 0, dirty: 0, maximized: 0, rx: 0, ry: 0, rw: 0, rh: 0,
};
const ZERO_NODE: VfsNode = VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 };
const ZERO_BLK: BlkInfo = BlkInfo { name: [0; 16], sectors: 0, sector_size: 0, removable: 0, online: 0, pad: 0 };

// ---------- estado global (como os static do C) ----------

static mut CUR_DRAWN_X: i32 = -999;
static mut CUR_DRAWN_Y: i32 = -999;
static mut HW_CURSOR: i32 = -1;
static mut THEME_OK: i32 = -1;
static mut THEME_BAR: i32 = -1;
static mut WALL_OK: i32 = -1;
static mut PROBE54: [u8; 54] = [0; 54];
static mut CUR_SAVED: [u32; CUR_BOX_W * CUR_BOX_H] = [0; CUR_BOX_W * CUR_BOX_H];
static mut CUR_SAVED_OK: bool = false;

#[derive(Clone, Copy)]
struct DockApp {
    path: [u8; 128],
    title: [u8; 48],
    icon: [u8; 128],
}
const ZERO_DOCKAPP: DockApp = DockApp { path: [0; 128], title: [0; 48], icon: [0; 128] };
const fn dockapp(path: &[u8], title: &[u8], icon: &[u8]) -> DockApp {
    let mut d = ZERO_DOCKAPP;
    let mut i = 0usize;
    while i < path.len() && i < d.path.len() - 1 {
        d.path[i] = path[i];
        i += 1;
    }
    d.path[i] = 0;
    let mut i = 0usize;
    while i < title.len() && i < d.title.len() - 1 {
        d.title[i] = title[i];
        i += 1;
    }
    d.title[i] = 0;
    let mut i = 0usize;
    while i < icon.len() && i < d.icon.len() - 1 {
        d.icon[i] = icon[i];
        i += 1;
    }
    d.icon[i] = 0;
    d
}
static DOCK_DEFAULT: [DockApp; DOCK_N] = [
    dockapp(b"/aplicativos/Arquivos/bin/arquivos", b"Arquivos", b"/aplicativos/Arquivos/resources/icon.bmp"),
    dockapp(b"/aplicativos/Calculadora/bin/calculadora", b"Calculadora", b"/aplicativos/Calculadora/resources/icon.bmp"),
    dockapp(b"/aplicativos/Bloco de Notas/bin/editor", b"Bloco de Notas", b"/aplicativos/Bloco de Notas/resources/icon.bmp"),
    dockapp(b"/aplicativos/Terminal/bin/terminal", b"Terminal", b"/aplicativos/Terminal/resources/icon.bmp"),
];
static mut DYN: [DockApp; 10] = [ZERO_DOCKAPP; 10];
static mut DYN_N: i32 = 0;
static mut FOCUS_NEWEST: bool = false;

static mut DRV: [BlkInfo; DRV_MAX] = [ZERO_BLK; DRV_MAX];
static mut NDRV: i32 = 0;
static mut DRV_CHANGED: bool = false;
static mut DRV_SIG: u32 = 0xFFFFFFFF;
static mut DRV_LAST: i64 = -1000;

static mut SCAN_NODES: [VfsNode; 16] = [ZERO_NODE; 16];
static mut SCAN_SIG: [u8; 512] = [0; 512];
static mut SCAN_MBUF: [u8; 2048] = [0; 2048];
static mut SCAN_CFG: [u8; 2048] = [0; 2048];

// ---------- helpers de string (semantica 1:1 do C) ----------

fn slen2(s: &[u8]) -> usize {
    let mut n = 0usize;
    while n < s.len() && s[n] != 0 {
        n += 1;
    }
    n
}
fn cstr_bytes(s: &[u8]) -> &[u8] {
    &s[..slen2(s)]
}
fn seqs2(a: &[u8], b: &[u8]) -> bool {
    cstr_bytes(a) == cstr_bytes(b)
}
fn scpy2(d: &mut [u8], s: &[u8]) {
    let n = d.len() as i32;
    if n <= 0 {
        return;
    }
    let sl = slen2(s);
    let mut i = 0usize;
    while (i as i32) < n - 1 && i < sl {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
}
fn scat2(d: &mut [u8], s: &[u8]) {
    let n = d.len() as i32;
    let mut l = slen2(d);
    let sl = slen2(s);
    let mut i = 0usize;
    while i < sl && (l as i32) < n - 1 {
        d[l] = s[i];
        l += 1;
        i += 1;
    }
    d[l] = 0;
}
fn scat_i2(d: &mut [u8], cap: usize, v_in: i32) {
    let mut v = v_in;
    let mut t = [0u8; 16];
    let mut k = 0usize;
    if v < 0 {
        scat2(d, b"-");
        v = v.wrapping_neg();
    }
    if v == 0 {
        scat2(d, b"0");
        let _ = cap;
        return;
    }
    while v != 0 {
        t[k] = b'0' + (v % 10) as u8;
        k += 1;
        v /= 10;
    }
    while k > 0 {
        k -= 1;
        let c = [t[k], 0];
        scat2(d, &c);
    }
    let _ = cap;
}

// ---------- desenho ----------

fn put_str(desk: &mut FxSurface, x: i32, y: i32, s: *const u8, fg: u32, bg: u32) {
    unsafe { trixie_irongfx::fx_text(desk, x, y, s, fg, bg) }
}

fn fill_rounded(desk: &mut FxSurface, x: i32, y: i32, w: i32, h: i32, r_in: i32, col: u32) {
    let r = srvlogic::rs_srv_rounded_clamp(r_in, w, h);
    if h - 2 * r > 0 {
        unsafe { trixie_irongfx::fx_fill(desk, x, y + r, w, h - 2 * r, col) };
    }
    for row in 0..r {
        let inset = srvlogic::rs_srv_rounded_inset(r, row);
        if w - 2 * inset > 0 {
            unsafe { trixie_irongfx::fx_fill(desk, x + inset, y + row, w - 2 * inset, 1, col) };
            unsafe { trixie_irongfx::fx_fill(desk, x + inset, y + h - 1 - row, w - 2 * inset, 1, col) };
        }
    }
}

fn cursor_save_under(desk: &FxSurface, x: i32, y: i32) {
    unsafe {
        if desk.mapped == 0 || desk.base.is_null() {
            CUR_SAVED_OK = false;
            return;
        }
        CUR_SAVED_OK = true;
        for r in 0..CUR_BOX_H as i32 {
            let sy = y - 2 + r;
            for c in 0..CUR_BOX_W as i32 {
                let sx = x - 2 + c;
                let mut v: u32 = 0;
                if sx >= 0 && sy >= 0 && sx < desk.w as i32 && sy < desk.h as i32 {
                    if desk.bpp == 3 {
                        let p = desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 3);
                        v = (p.read() as u32) | ((p.add(1).read() as u32) << 8) | ((p.add(2).read() as u32) << 16);
                    } else {
                        v = (desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 4) as *const u32)
                            .read_unaligned() & 0xFFFFFF;
                    }
                }
                CUR_SAVED[r as usize * CUR_BOX_W + c as usize] = v;
            }
        }
    }
}
fn cursor_restore_under(desk: &mut FxSurface, x: i32, y: i32) {
    unsafe {
        if !CUR_SAVED_OK || desk.mapped == 0 || desk.base.is_null() {
            return;
        }
        for r in 0..CUR_BOX_H as i32 {
            let sy = y - 2 + r;
            if sy < 0 || sy >= desk.h as i32 {
                continue;
            }
            for c in 0..CUR_BOX_W as i32 {
                let sx = x - 2 + c;
                if sx < 0 || sx >= desk.w as i32 {
                    continue;
                }
                let v = CUR_SAVED[r as usize * CUR_BOX_W + c as usize];
                if desk.bpp == 3 {
                    let p = desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 3);
                    p.write(v as u8);
                    p.add(1).write((v >> 8) as u8);
                    p.add(2).write((v >> 16) as u8);
                } else {
                    (desk.base.add(sy as usize * desk.pitch as usize + sx as usize * 4) as *mut u32)
                        .write_unaligned(v);
                }
            }
        }
        trixie_irongfx::fx_damage(desk, x - 2, y - 2, CUR_BOX_W as i32, CUR_BOX_H as i32);
    }
}
// ---------- sombra suave de janela (atlas RGBA 9-slice) ----------
// Tile 24px com alpha em smoothstep; cantos radiais, bordas lineares.
// Desenhada com o blitter RGBA (mistura sobre o fundo) antes do
// conteudo da janela; o damage das janelas tem +30px de margem.
static mut SHADOW_ATLAS: [u8; 96 * 48 * 4] = [0; 96 * 48 * 4];
static mut SHADOW_READY: bool = false;
static mut SHADOW_OFF: bool = false;

fn shadow_cfg_off() -> bool {
    // Padrao: DESLIGADO. So' liga com "sombra=1" explicito no theme.cfg.
    unsafe {
        let mut buf = [0u8; 256];
        let n = sys_vfs_read(
            b"/usuario/trixie/.config/gui/theme.cfg\0".as_ptr(),
            buf.as_mut_ptr(),
            255,
        );
        if n <= 0 { return true; }
        let n = n as usize;
        let needle = b"sombra=1";
        if n >= needle.len() {
            for i in 0..=(n - needle.len()) {
                if &buf[i..i + needle.len()] == needle { return false; }
            }
        }
        true
    }
}

fn shadow_isqrt(n: i32) -> i32 {
    let mut r = 0i32;
    while (r + 1) * (r + 1) <= n { r += 1; }
    r
}
fn shadow_smooth(num: i32, den: i32) -> u32 {
    if num <= 0 { return 0; }
    if num >= den { return 202; }
    let t = num * 1000 / den; // 0..1000
    let sm = t * t * (3000 - 2 * t) / 1000000; // smoothstep 0..1000
    (sm * 202 / 1000) as u32
}
fn shadow_init() {
    unsafe {
        if SHADOW_READY { return; }
        SHADOW_READY = true;
        if shadow_cfg_off() {
            SHADOW_OFF = true;
            return;
        }
        for ty in 0..48i32 {
            for tx in 0..96i32 {
                let col = tx / 24;
                let row = ty / 24;
                let lx = tx % 24;
                let ly = ty % 24;
                let a: u32 = if row == 0 {
                    // cantos: u=dist. pendente p/ fora na horizontal,
                    // v=dist. pendente p/ fora na vertical
                    let (u, v) = match col {
                        0 => (24 - lx, 24 - ly),
                        1 => (lx + 1, 24 - ly),
                        2 => (24 - lx, ly + 1),
                        _ => (lx + 1, ly + 1),
                    };
                    let d = shadow_isqrt(u * u + v * v);
                    shadow_smooth(26 - d, 26)
                } else {
                    // bordas: degradê só na perpendicular
                    let d = match col {
                        0 => 24 - ly,
                        1 => ly + 1,
                        2 => 24 - lx,
                        _ => lx + 1,
                    };
                    shadow_smooth(24 - d, 24)
                };
                let o = ((ty * 96 + tx) * 4) as usize;
                SHADOW_ATLAS[o] = 0;
                SHADOW_ATLAS[o + 1] = 0;
                SHADOW_ATLAS[o + 2] = 0;
                SHADOW_ATLAS[o + 3] = a as u8;
            }
        }
    }
}
fn draw_win_shadow(desk: &mut FxSurface, bx: i32, by: i32, bw: i32, bh: i32) {
    if bw < 16 || bh < 16 { return; }
    unsafe {
        shadow_init();
        if SHADOW_OFF { return; }
        let base = SHADOW_ATLAS.as_ptr();
        let stride = 96 * 4;
        let m = 24i32;
        let (ox, oy) = (3i32, 5i32);
        // cantos (tile 24x24)
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx - m + ox, by - m + oy, m, m, base, 24, 24, stride);
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx + bw - ox, by - m + oy, m, m, base.add(24 * 4), 24, 24, stride);
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx - m + ox, by + bh - oy, m, m, base.add(48 * 4), 24, 24, stride);
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx + bw - ox, by + bh - oy, m, m, base.add(72 * 4), 24, 24, stride);
        // bordas (esticadas ao longo do comprimento)
        let eoff = (24 * 96) * 4;
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx + ox, by - m + oy, bw, m, base.add(eoff), 24, 24, stride);
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx + ox, by + bh - oy, bw, m, base.add(eoff + 24 * 4), 24, 24, stride);
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx - m + ox, by + oy, m, bh, base.add(eoff + 48 * 4), 24, 24, stride);
        trixie_irongfx::fx_blit_rgba_scaled(desk, bx + bw - ox, by + oy, m, bh, base.add(eoff + 72 * 4), 24, 24, stride);
    }
}

fn draw_cursor(desk: &mut FxSurface, mx: i32, my: i32) {
    unsafe {
        for y in 0..CUR_H {
            for x in 0..CUR_W {
                let c = CURSOR_COV[y as usize][x as usize];
                if c == 0 {
                    continue;
                }
                let col = if c > 200 { 0x05070A } else if c > 100 { 0x141C28 } else { 0x1C2736 };
                trixie_irongfx::fx_put_pixel(desk, mx + 2 + x, my + 2 + y, col);
            }
        }
        for y in 0..CUR_H {
            for x in 0..CUR_W {
                let c = CURSOR_COV[y as usize][x as usize];
                if c == 0 {
                    continue;
                }
                let col = if CURSOR_OUTLINE[y as usize][x as usize] != 0 {
                    if c > 200 { 0x000000 } else if c > 100 { 0x3A3A3A } else { 0x707070 }
                } else if c > 200 {
                    0xFFFFFF
                } else if c > 100 {
                    0xC8C8C8
                } else {
                    0x909090
                };
                trixie_irongfx::fx_put_pixel(desk, mx + x, my + y, col);
            }
        }
    }
}

fn bmp_present(p: &[u8]) -> bool {
    unsafe {
        let r = sys_vfs_read(p.as_ptr(), PROBE54.as_mut_ptr(), 54);
        r >= 54 && PROBE54[0] == b'B' && PROBE54[1] == b'M'
    }
}

// ---------- drives USB ----------

fn drive_scan() {
    unsafe {
        let now = sys_ticks();
        if now - DRV_LAST < 200 {
            return;
        }
        DRV_LAST = now;
        let mut all = [ZERO_BLK; 16];
        let mut n = sys_blk_list(all.as_mut_ptr(), 16);
        if n < 0 {
            n = 0;
        }
        let mut k: i32 = 0;
        let mut sig: u32 = 0;
        for i in 0..n as usize {
            if all[i].removable == 0 || all[i].online == 0 {
                continue;
            }
            if (k as usize) < DRV_MAX {
                DRV[k as usize] = all[i];
                k += 1;
            }
            sig = srvlogic::rs_srv_drv_sig_one(sig, all[i].name.as_ptr(), all[i].sectors);
        }
        if sig != DRV_SIG {
            DRV_SIG = sig;
            NDRV = k;
            DRV_CHANGED = true;
        }
    }
}

/// Icone de rede na topbar (ao lado do relogio): cabo RJ45 verde =
/// online, ambar = DHCP em curso, cinza+risco = offline (sem NIC
/// ou link down). Fonte: syscall 120 (net_info).
fn draw_net_icon(desk: &mut FxSurface, w_scr: i32) {
    #[repr(C)]
    #[derive(Clone, Copy, Default)]
    struct NetInfo {
        ip: u32,
        mask: u32,
        gw: u32,
        dns: u32,
        mac: [u8; 6],
        link: u8,
        drv: u8,
        dhcp: u8,
        rsv: u8,
        rx_pkts: u32,
        tx_pkts: u32,
        rx_bytes: u32,
        tx_bytes: u32,
    }
    let mut ni = NetInfo::default();
    unsafe { sc(120, &mut ni as *mut NetInfo as i64, 0, 0, 0, 0, 0) };
    let x = w_scr - 62 - 30;
    fill_rounded(desk, x, 3, 26, TOPBAR_H - 6, 6, 0x1A1E26);
    let (cx, cy) = (x + 13, 3 + (TOPBAR_H - 6) / 2 + 5); // centro do ponto wifi
    let online = ni.drv != 0 && ni.link != 0 && ni.ip != 0;
    let connecting = ni.drv != 0 && ni.link != 0 && ni.ip == 0;
    let col: u32 = if online {
        0x34C759
    } else if connecting {
        0xF5A623
    } else {
        0x6B7280
    };
    // Icone estilo Windows 11 (wired): monitor com o cabo/plugue a
    // direita. Online: branco com plugue verde; conectando: ambar;
    // offline: cinza com risco vermelho. Monocromatico e fino.
    let _ = (cx, cy);
    let ix = x + 3;
    let iy = 6;
    let fg: u32 = if online || connecting { 0xD6DCE4 } else { 0x6B7280 };
    let acc: u32 = if online {
        0x34C759
    } else if connecting {
        0xF5A623
    } else {
        0x4A5361
    };
    unsafe {
        // monitor: moldura rounded 11x8
        fill_rounded(desk, ix, iy, 11, 8, 2, fg);
        trixie_irongfx::fx_fill(desk, ix + 2, iy + 2, 7, 4, 0x101216);
        // pe do monitor
        trixie_irongfx::fx_fill(desk, ix + 3, iy + 8, 5, 1, fg);
        trixie_irongfx::fx_fill(desk, ix + 2, iy + 9, 7, 1, fg);
        // cabo saindo da direita
        trixie_irongfx::fx_fill(desk, ix + 11, iy + 3, 3, 2, fg);
        // plugue (RJ45 pequeno)
        trixie_irongfx::fx_fill(desk, ix + 14, iy + 2, 2, 4, fg);
        // pino/led de estado no plugue
        trixie_irongfx::fx_fill(desk, ix + 15, iy + 3, 1, 2, acc);
        if !online && !connecting {
            // sem internet: risco sobre o monitor
            let mut k = 0;
            while k < 10 {
                trixie_irongfx::fx_fill(desk, ix + 1 + k, iy + 8 - k, 2, 2, 0xE5484D);
                k += 1;
            }
        }
    }
}

fn draw_drive_icon(desk: &mut FxSurface, i: i32, w_scr: i32) {
    let x = w_scr - 84;
    let y = TOPBAR_H + 18 + i * 90;
    fill_rounded(desk, x, y, 56, 38, 8, 0x3B4352);
    fill_rounded(desk, x + 4, y + 4, 48, 24, 6, 0x2A3140);
    fill_rounded(desk, x + 10, y + 9, 36, 7, 3, 0x1A1E26);
    fill_rounded(desk, x + 42, y + 22, 6, 6, 3, 0x34C759);
    let mut lb = [0u8; 24];
    unsafe {
        srvlogic::rs_srv_drv_size_str(DRV[i as usize].sectors, DRV[i as usize].sector_size, lb.as_mut_ptr());
    }
    let tw = slen2(&lb) as i32 * 8 + 8;
    let lx = x + 28 - tw / 2;
    fill_rounded(desk, lx, y + 44, tw, 16, 6, 0x1A1E26);
    put_str(desk, lx + 4, y + 46, lb.as_ptr(), 0xE8EDF3, 0x1A1E26);
}

fn draw_app_icon(desk: &mut FxSurface, idx: i32, x: i32, y: i32, hov: bool) {
    unsafe {
        if idx >= 0 && idx < DYN_N && DYN[idx as usize].icon[0] != 0
            && trixie_irongfx::fx_draw_bmp_scaled(desk, DYN[idx as usize].icon.as_ptr(), x, y, 44, 44, 10) == 0
        {
            return;
        }
        const TILE: [u32; 4] = [0x2B7FFF, 0x34C759, 0xFF6B4A, 0x1E1E24];
        let base = if hov { 0x3A3F4A } else { TILE[(idx & 3) as usize] };
        fill_rounded(desk, x, y, 44, 44, 11, base);
        if idx == 0 {
            trixie_irongfx::fx_fill(desk, x + 8, y + 13, 14, 5, 0xFFFFFF);
            trixie_irongfx::fx_fill(desk, x + 7, y + 17, 30, 21, 0xFFFFFF);
            trixie_irongfx::fx_fill(desk, x + 12, y + 22, 20, 11, 0xBFE0FF);
        } else if idx == 1 {
            trixie_irongfx::fx_fill(desk, x + 9, y + 8, 26, 10, 0xFFFFFF);
            trixie_irongfx::fx_fill(desk, x + 12, y + 11, 17, 4, 0x1E1E24);
            for r in 0..3 {
                for c in 0..3 {
                    trixie_irongfx::fx_fill(desk, x + 10 + c * 9, y + 23 + r * 7, 6, 5, 0xFFFFFF);
                }
            }
        } else if idx == 2 {
            fill_rounded(desk, x + 12, y + 6, 21, 33, 3, 0xFFFFFF);
            trixie_irongfx::fx_fill(desk, x + 16, y + 6, 2, 33, 0xFF6B4A);
            trixie_irongfx::fx_fill(desk, x + 20, y + 12, 10, 2, 0x9AA0A6);
            trixie_irongfx::fx_fill(desk, x + 20, y + 18, 10, 2, 0x9AA0A6);
            trixie_irongfx::fx_fill(desk, x + 20, y + 24, 10, 2, 0x9AA0A6);
            trixie_irongfx::fx_fill(desk, x + 20, y + 30, 8, 2, 0x9AA0A6);
        } else {
            for k in 0..7 {
                trixie_irongfx::fx_put_pixel(desk, x + 11 + k, y + 15 + k, 0x7EE787);
                trixie_irongfx::fx_put_pixel(desk, x + 12 + k, y + 15 + k, 0x7EE787);
                trixie_irongfx::fx_put_pixel(desk, x + 11 + k, y + 29 - k, 0x7EE787);
                trixie_irongfx::fx_put_pixel(desk, x + 12 + k, y + 29 - k, 0x7EE787);
            }
            trixie_irongfx::fx_fill(desk, x + 22, y + 28, 13, 3, 0x7EE787);
        }
    }
}

fn fmt_clock_str(out: &mut [u8; 6], sec: u32) {
    srvlogic::rs_srv_fmt_clock(sec, out.as_mut_ptr());
}

// ---------- dock ----------

fn manifest_get(buf: &[u8], key: &[u8], out: &mut [u8]) {
    unsafe {
        srvlogic::rs_srv_manifest_get(buf.as_ptr(), key.as_ptr(), out.as_mut_ptr(), out.len() as i32);
    }
}

fn scan_dock(w_scr: i32) {
    unsafe {
        let maxn = srvlogic::rs_srv_dock_maxn(w_scr);
        let mut nn = sys_vfs_list(b"/aplicativos\0".as_ptr(), SCAN_NODES.as_mut_ptr(), 16);
        if nn < 0 {
            nn = 0;
        }
        let mut sig = [0u8; 512];
        for i in 0..(nn as usize).min(16) {
            if SCAN_NODES[i].ty != 2 {
                continue;
            }
            scat2(&mut sig, &SCAN_NODES[i].name);
            scat2(&mut sig, b"/");
        }
        /* dock.cfg do Configuracoes: diretorios ocultos (1/linha).
         * Entra na assinatura (checksum) p/ toggle redesenhar o dock. */
        let cfg_len = {
            let r = sys_vfs_read(
                b"/usuario/trixie/.config/gui/dock.cfg\0".as_ptr(),
                SCAN_CFG.as_mut_ptr(),
                2047,
            );
            if r > 0 { SCAN_CFG[r as usize] = 0; r as usize } else { 0 }
        };
        {
            let mut csum: u32 = cfg_len as u32;
            for k in 0..cfg_len {
                csum = csum.wrapping_mul(31).wrapping_add(SCAN_CFG[k] as u32 + 1);
            }
            let hx = b"0123456789ABCDEF";
            let mut hb = [0u8; 8];
            for s in 0..8 {
                hb[s] = hx[((csum >> (28 - s * 4)) & 15) as usize];
            }
            scat2(&mut sig, &hb);
        }
        if DYN_N > 0 && seqs2(&sig, &SCAN_SIG) {
            return;
        }
        // A assinatura so e' gravada apos um rebuild que produziu
        // apps reais (abaixo): se os manifests falharem nesta
        // janela (contencao de disco no boot/prewarm), gravar a
        // assinatura aqui prenderia a dock no fallback para
        // sempre — o proximo rescan deve tentar de novo.
        DYN_N = 0;
        if nn > 0 {
            for i in 0..nn as usize {
                if DYN_N >= maxn {
                    break;
                }
                if SCAN_NODES[i].ty != 2 {
                    continue;
                }
                let dir_len = slen2(&SCAN_NODES[i].name);
                let dir = &SCAN_NODES[i].name[..dir_len];
                if dir.is_empty()
                    || (dir[0] == b'.' && (dir.len() == 1 || (dir.len() == 2 && dir[1] == b'.')))
                {
                    continue;
                }
                if seqs2(dir, b"Instalador") {
                    continue;
                }
                /* oculto pelo Configuracoes (dock.cfg)? */
                {
                    let mut hidden = false;
                    let mut lp = 0usize;
                    while lp < cfg_len {
                        let ls = lp;
                        while lp < cfg_len && SCAN_CFG[lp] != b'\n' {
                            lp += 1;
                        }
                        let mut le = lp;
                        if lp < cfg_len {
                            lp += 1;
                        }
                        while le > ls && (SCAN_CFG[le - 1] == b'\r' || SCAN_CFG[le - 1] == b' ') {
                            le -= 1;
                        }
                        if le > ls && seqs2(dir, &SCAN_CFG[ls..le]) {
                            hidden = true;
                            break;
                        }
                    }
                    if hidden {
                        continue;
                    }
                }
                let mut mpath = [0u8; 160];
                scat2(&mut mpath, b"/aplicativos/");
                scat2(&mut mpath, dir);
                scat2(&mut mpath, b"/manifest.txpk");
                let r = sys_vfs_read(mpath.as_ptr(), SCAN_MBUF.as_mut_ptr(), 2047);
                if r <= 0 {
                    continue;
                }
                SCAN_MBUF[r as usize] = 0;
                let mbuf_len = slen2(&SCAN_MBUF);
                let mbuf = &SCAN_MBUF[..mbuf_len];
                let mut nm = [0u8; 48];
                let mut ex = [0u8; 96];
                let mut ic = [0u8; 128];
                manifest_get(mbuf, b"name\0", &mut nm);
                manifest_get(mbuf, b"exec\0", &mut ex);
                manifest_get(mbuf, b"icon\0", &mut ic);
                if ex[0] == 0 {
                    continue;
                }
                let d = &mut DYN[DYN_N as usize];
                d.path = [0; 128];
                d.title = [0; 48];
                d.icon = [0; 128];
                scat2(&mut d.path, b"/aplicativos/");
                scat2(&mut d.path, dir);
                if slen2(&d.path) > 0 && d.path[slen2(&d.path) - 1] != b'/' {
                    scat2(&mut d.path, b"/");
                }
                scat2(&mut d.path, &ex);
                scpy2(&mut d.title, if nm[0] != 0 { &nm } else { dir });
                {
                    let mut ip = [0u8; 160];
                    scat2(&mut ip, b"/aplicativos/");
                    scat2(&mut ip, dir);
                    scat2(&mut ip, b"/resources/icon.bmp");
                    let mut st = VfsStat { inode: 0, ty: 0, size: 0 };
                    if sys_vfs_stat(ip.as_ptr(), &mut st) == 0 {
                        scpy2(&mut d.icon, &ip);
                    } else if ic[0] != 0 {
                        scpy2(&mut d.icon, &ic);
                    } else {
                        scpy2(&mut d.icon, &ip);
                    }
                }
                DYN_N += 1;
            }
        }
        if DYN_N > 0 {
            scpy2(&mut SCAN_SIG, &sig);
        } else {
            SCAN_SIG[0] = 0; /* rebuild falhou: proximo rescan tenta de novo */
            let mut m = DOCK_N as i32;
            if m > maxn {
                m = maxn;
            }
            for i in 0..m as usize {
                DYN[i] = DOCK_DEFAULT[i];
            }
            DYN_N = m;
        }
    }
}

// ---------- autostart (apps que abrem sozinhos ao iniciar) ----------
static mut AUTOSTART_PATHS: [[u8; 128]; 16] = [[0; 128]; 16];
static mut AUTOSTART_N: i32 = 0;
static mut AUTOSTART_IDX: i32 = 0;
static mut AUTOSTART_NEXT: i64 = 0;
static mut AUTOSTART_LOADED: bool = false;

fn autostart_load() {
    unsafe {
        AUTOSTART_N = 0;
        let mut buf = [0u8; 2048];
        let n = sys_vfs_read(b"/usuario/trixie/.config/gui/autostart.cfg\0".as_ptr(), buf.as_mut_ptr(), 2047);
        if n <= 0 {
            return;
        }
        let n = n as usize;
        buf[n.min(2047)] = 0;
        let mut i = 0usize;
        while i < n && AUTOSTART_N < 16 {
            let ls = i;
            while i < n && buf[i] != b'\n' {
                i += 1;
            }
            let mut le = i;
            if i < n {
                i += 1;
            }
            while le > ls && (buf[le - 1] == b'\r' || buf[le - 1] == b' ') {
                le -= 1;
            }
            if le > ls && le - ls < 128 && buf[ls] != b'#' {
                let d = &mut AUTOSTART_PATHS[AUTOSTART_N as usize];
                d[..le - ls].copy_from_slice(&buf[ls..le]);
                d[le - ls] = 0;
                AUTOSTART_N += 1;
            }
        }
    }
}

fn launch_app(i: i32) -> i32 {
    unsafe {
        if i < 0 || i >= DYN_N {
            return -1;
        }
        let r = if sys_launch_gui(DYN[i as usize].path.as_ptr(), DYN[i as usize].title.as_ptr()) == 0 { 0 } else { -1 };
        if r == 0 {
            FOCUS_NEWEST = true;
        }
        r
    }
}

fn srv_dock_geom(w: i32, h: i32, n: i32) -> (i32, i32, i32) {
    let (mut x, mut y, mut ww) = (0i32, 0i32, 0i32);
    unsafe { srvlogic::rs_srv_dock_geom(w, h, n, &mut x, &mut y, &mut ww) };
    (x, y, ww)
}
fn srv_maximize_rect(w: i32, h: i32) -> (i32, i32, i32, i32) {
    let (mut x, mut y, mut ww, mut hh) = (0i32, 0i32, 0i32, 0i32);
    unsafe { srvlogic::rs_srv_maximize_rect(w, h, &mut x, &mut y, &mut ww, &mut hh) };
    (x, y, ww, hh)
}

const ZERO_SURFACE: FxSurface = FxSurface {
    base: core::ptr::null_mut(),
    w: 0, h: 0, pitch: 0, bpp: 4, gen: 0,
    mapped: 0, gpu: 0, kind: 2, handle: 0, format: 0,
    clip_on: 0, cx: 0, cy: 0, cw: 0, ch: 0,
    pend: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    npend: 0,
    cur: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    ncur: 0,
    dmg_on: 0, dx0: 0, dy0: 0, dx1: 0, dy1: 0,
    cur_on: 0, ux0: 0, uy0: 0, ux1: 0, uy1: 0,
};

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut desk = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut desk);
        // Probe IronGFX 1.1 (1x1 desktop->desktop)
        {
            let mut q = FxQueue { handle: 0, engine: 0 };
            if trixie_irongfx::fx_queue_create(&mut q, trixie_irongfx::FX_ENGINE_BCS) == 0 {
                let mut op = FxOp::default();
                op.op = trixie_irongfx::FX_OP_COPY;
                op.dst_tid = -2;
                op.dx = 0;
                op.dy = 0;
                op.src_tid = -2;
                op.sx = 0;
                op.sy = 0;
                op.w = 1;
                op.h = 1;
                op.color = 0;
                let mut fence: u32 = 0;
                let sr = trixie_irongfx::fx_queue_submit(&mut q, &op, 1, &mut fence);
                let wr = if sr == 0 {
                    trixie_irongfx::fx_fence_wait(&mut q, fence, 200)
                } else {
                    trixie_irongfx::fx_last_error()
                };
                let mut ln = [0u8; 96];
                scat2(&mut ln, b"[fx] IronGFX 1.1 fila BCS submit=");
                scat_i2(&mut ln, 96, sr);
                scat2(&mut ln, b" wait=");
                scat_i2(&mut ln, 96, wr);
                scat2(&mut ln, b" fence=");
                scat_i2(&mut ln, 96, fence as i32);
                scat2(&mut ln, b"\n");
                sys_write(ln.as_ptr());
                trixie_irongfx::fx_queue_destroy(&mut q);
            } else {
                let mut ln = [0u8; 80];
                scat2(&mut ln, b"[fx] IronGFX 1.1 fila BCS indisponivel err=");
                scat_i2(&mut ln, 80, trixie_irongfx::fx_last_error());
                scat2(&mut ln, b" (modo 1.0)\n");
                sys_write(ln.as_ptr());
            }
        }
        let mut w_scr = fb.w as i32;
        let mut h_scr = fb.h as i32;
        if w_scr <= 0 || h_scr <= 0 {
            w_scr = 800;
            h_scr = 600;
        }
        scan_dock(w_scr);
        let mut mx = w_scr / 2;
        let mut my = h_scr / 2;
        let mut mb: i32 = 0;
        let mut prev_mb: i32 = 0;
        let (mut dock_x, mut dock_y, mut dock_w) = srv_dock_geom(w_scr, h_scr, DYN_N);
        let mut focused_tid: i32 = 0;
        let mut drag_tid: i32 = 0;
        let mut drag_dx: i32 = 0;
        let mut drag_dy: i32 = 0;
        let mut drag_px: i32 = -1;
        let mut drag_py: i32 = -1;
        let mut drag_pw: i32 = 0;
        let mut drag_ph: i32 = 0;
        let mut drag_end_tid: i32 = 0;
        let mut menu_open = false;
        let mut last_mx: i32 = -999;
        let mut last_my: i32 = -999;
        let mut last_mb: i32 = -999;
        let mut last_sec: i32 = -999;
        let mut hov_prev: i32 = -2;
        let mut last_scan_tick: i64 = 0;
        let mut dock_force_full = false; /* rescan mudou a dock: redesenhar tudo 1x */
        let mut wins = [ZERO_WIN; 16];
        let mut have_pos = false;
        let mut win_poll_cnt: i32 = 0;
        let mut last_nwin: i32 = 0;
        let mut last_wl_tick: i64 = -1000;
        let mut prev_nwin_auto: i32 = 0;
        let mut last_title_tid: i32 = 0;
        let mut last_title_tick: i64 = 0;
        let mut last_probe_tick: i64 = 0;
        let mut prewarmed = false;
        let mut drawn_nwin: i32 = -1;
        let mut last_drag_tick: i64 = -1000;
        let mut last_frame_tick: i64 = -1000;
        let mut last_hov_log: i32 = -2;

        loop {
            let mut dock_cmd = false;
            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let mut keys = [0i32; 32];
            let mut nkeys: usize = 0;
            let mut eret = sys_get_event_to(&mut ev, 1000);
            if have_pos || ev.mx != 0 || ev.my != 0 {
                mx = ev.mx;
                my = ev.my;
                have_pos = true;
            }
            mb = ev.mb;
            if ev.ty == 1 && nkeys < 32 {
                keys[nkeys] = ev.key;
                nkeys += 1;
            }
            if ev.ty == 9 {
                dock_cmd = true; /* comando dock do Configuracoes */
            }
            loop {
                eret = sys_get_event(&mut ev);
                if have_pos || ev.mx != 0 || ev.my != 0 {
                    mx = ev.mx;
                    my = ev.my;
                    have_pos = true;
                }
                mb = ev.mb;
                if ev.ty == 1 && nkeys < 32 {
                    keys[nkeys] = ev.key;
                    nkeys += 1;
                }
                if ev.ty == 9 {
                    dock_cmd = true;
                }
                if eret != 1 {
                    break;
                }
            }
            srvlogic::rs_srv_clamp_cursor(mx, my, w_scr, h_scr, &mut mx, &mut my);

            /* Flip adiado completa AQUI (entre frames, nunca no
             * meio da composicao): gira+precopia antes de desenhar
             * o proximo frame no buffer novo. */
            trixie_irongfx::fx_present_pending();

            if dock_cmd {
                /* pin/unpin imediato do Configuracoes (syscall 104) */
                dock_cmd = false;
                last_scan_tick = sys_ticks();
                let prev_dyn = DYN_N;
                scan_dock(w_scr);
                let g = srv_dock_geom(w_scr, h_scr, DYN_N);
                dock_x = g.0;
                dock_y = g.1;
                dock_w = g.2;
                if DYN_N != prev_dyn {
                    dock_force_full = true;
                }
            }

            if sys_ticks() - last_scan_tick >= 300 {
                last_scan_tick = sys_ticks();
                let prev_dyn = DYN_N;
                scan_dock(w_scr);
                let g = srv_dock_geom(w_scr, h_scr, DYN_N);
                dock_x = g.0;
                dock_y = g.1;
                dock_w = g.2;
                if DYN_N != prev_dyn {
                    dock_force_full = true;
                }
            }

            let poll_due = last_nwin > 0 || (win_poll_cnt & 15) == 0 || FOCUS_NEWEST;
            if last_nwin == 0 {
                win_poll_cnt += 1; /* como o win_poll_cnt++ do C (short-circuit) */
            }
            let nwin: i32;
            if poll_due {
                let nowl = sys_ticks();
                if last_nwin > 0 && nowl - last_wl_tick < 2 && !FOCUS_NEWEST {
                    nwin = last_nwin;
                } else {
                    let mut n = sys_win_list(wins.as_mut_ptr(), 16) as i32;
                    if n < 0 {
                        n = 0;
                    }
                    last_wl_tick = nowl;
                    nwin = n;
                }
                last_nwin = nwin;
            } else {
                nwin = last_nwin;
            }

            // foco automatico
            if FOCUS_NEWEST || nwin > prev_nwin_auto {
                FOCUS_NEWEST = false;
                focused_tid = 0;
                // Janela MAIS NOVA = maior tid. Pegar a ultima da lista
                // falhava: sys_win_front joga a focada p/ o ultimo slot
                // do array, entao uma janela recem-criada (slot livre no
                // inicio) nunca era a "ultima" — ficava escondida atras
                // da anterior (janela preta do navegador HW/QEMU).
                let mut best_tid = -1i32;
                for wi in 0..nwin as usize {
                    let wn = &wins[wi];
                    if wn.minimized == 0 && wn.tid > best_tid {
                        best_tid = wn.tid;
                        focused_tid = wn.tid;
                    }
                }
                if focused_tid != 0 {
                    sys_win_focus(focused_tid);
                    sys_win_front(focused_tid);
                }
            } else {
                let mut foc_ok = false;
                for wi in 0..nwin as usize {
                    if wins[wi].tid == focused_tid && wins[wi].minimized == 0 {
                        foc_ok = true;
                    }
                }
                if !foc_ok {
                    focused_tid = 0;
                    for wi in (0..nwin).rev() {
                        if wins[wi as usize].minimized == 0 {
                            focused_tid = wins[wi as usize].tid;
                            break;
                        }
                    }
                    if focused_tid != 0 {
                        sys_win_focus(focused_tid);
                        sys_win_front(focused_tid);
                    }
                }
            }
            prev_nwin_auto = nwin;
            // autostart: abre os apps do autostart.cfg, um a cada ~0,5s
            if !AUTOSTART_LOADED {
                autostart_load();
                AUTOSTART_LOADED = true;
                AUTOSTART_NEXT = sys_ticks() + 30;
            }
            if AUTOSTART_IDX < AUTOSTART_N && sys_ticks() >= AUTOSTART_NEXT {
                let entry = AUTOSTART_PATHS[AUTOSTART_IDX as usize];
                let mut found = false;
                for i in 0..DYN_N {
                    if seqs2(&DYN[i as usize].path, &entry) {
                        launch_app(i);
                        found = true;
                        break;
                    }
                }
                if !found {
                    // caminho manual (nao esta no dock): titulo derivado do caminho
                    let mut t = [0u8; 64];
                    let el = {
                        let mut n = 0;
                        while n < 128 && entry[n] != 0 {
                            n += 1;
                        }
                        n
                    };
                    let mut start = el;
                    let mut k = el;
                    while k > 0 {
                        if entry[k - 1] == b'/' {
                            start = k;
                            break;
                        }
                        k -= 1;
                    }
                    let mut tl = el - start;
                    if tl > 63 {
                        tl = 63;
                    }
                    for k in 0..tl {
                        t[k] = entry[start + k];
                    }
                    t[tl] = 0;
                    if sys_launch_gui(entry.as_ptr(), t.as_ptr()) == 0 {
                        FOCUS_NEWEST = true;
                    }
                }
                AUTOSTART_IDX += 1;
                AUTOSTART_NEXT = sys_ticks() + 50;
            }
            // rele o liga/desliga das sombras ~1x/s: aplica na hora
            {
                static mut LAST_SHADOW_CHK: i64 = 0;
                let now_s = sys_ticks();
                if now_s - LAST_SHADOW_CHK > 100 {
                    LAST_SHADOW_CHK = now_s;
                    let off = shadow_cfg_off();
                    if off != SHADOW_OFF {
                        SHADOW_OFF = off;
                        SHADOW_READY = false;
                        DRV_CHANGED = true;
                    }
                }
            }

            let click = (mb & 1) != 0 && (prev_mb & 1) == 0;
            prev_mb = mb;
            if click {
                let mut handled = false;
                if my < TOPBAR_H {
                    if mx < 130 {
                        menu_open = !menu_open;
                        handled = true;
                        last_mx = -999;
                    } else if menu_open {
                        menu_open = false;
                        handled = true;
                        last_mx = -999;
                    }
                } else if menu_open {
                    let mi = srvlogic::rs_srv_menu_item(mx, my, DYN_N);
                    if mi >= 0 {
                        if mi < DYN_N {
                            launch_app(mi);
                        } else if mi == DYN_N {
                            sys_reboot();
                        } else {
                            sys_shutdown();
                        }
                        handled = true;
                    }
                    menu_open = false;
                    last_mx = -999;
                }
                {
                    let dslot = srvlogic::rs_srv_dock_slot(mx, my, dock_x, dock_y, DYN_N);
                    if !handled && dslot >= 0 {
                        let i = dslot;
                        let mut found_tid: i32 = 0;
                        let mut was_min: i32 = 0;
                        for wi in 0..nwin as usize {
                            if seqs2(&wins[wi].title, &DYN[i as usize].title) {
                                found_tid = wins[wi].tid;
                                was_min = wins[wi].minimized;
                                break;
                            }
                        }
                        if found_tid != 0 {
                            if was_min != 0 {
                                sys_win_minimize(found_tid, 0);
                            }
                            focused_tid = found_tid;
                            sys_win_focus(found_tid);
                            sys_win_front(found_tid);
                        } else {
                            launch_app(i);
                        }
                        handled = true;
                    }
                }
                for pass in 0..2 {
                    if handled {
                        break;
                    }
                    for i in (0..nwin).rev() {
                        if handled {
                            break;
                        }
                        let wn = &wins[i as usize];
                        if wn.minimized != 0 {
                            continue;
                        }
                        let focwn = wn.tid == focused_tid;
                        if (pass == 1) == focwn {
                            continue;
                        }
                        let hit = srvlogic::rs_srv_title_hit(mx, my, wn.wx, wn.wy, wn.ww, wn.wh);
                        if hit == 1 {
                            sys_kill(wn.tid);
                            if focused_tid == wn.tid {
                                focused_tid = 0;
                            }
                            handled = true;
                            break;
                        }
                        if hit == 2 {
                            sys_win_minimize(wn.tid, 1);
                            if focused_tid == wn.tid {
                                focused_tid = 0;
                            }
                            handled = true;
                            break;
                        }
                        if hit == 3 {
                            if wn.maximized != 0 {
                                sys_win_resize(wn.tid, wn.rx, wn.ry, wn.rw, wn.rh, 0);
                            } else {
                                let (mxx, myy, mw2, mh2) = srv_maximize_rect(w_scr, h_scr);
                                sys_win_resize(wn.tid, mxx, myy, mw2, mh2, 1);
                            }
                            focused_tid = wn.tid;
                            sys_win_focus(wn.tid);
                            sys_win_front(wn.tid);
                            handled = true;
                            break;
                        }
                        if hit == 4 || hit == 5 {
                            focused_tid = wn.tid;
                            sys_win_focus(wn.tid);
                            sys_win_front(wn.tid);
                            if hit == 5 {
                                let now = sys_ticks();
                                if wn.tid == last_title_tid && now - last_title_tick < 120 {
                                    last_title_tid = 0;
                                    drag_tid = 0;
                                    if wn.maximized != 0 {
                                        sys_win_resize(wn.tid, wn.rx, wn.ry, wn.rw, wn.rh, 0);
                                    } else {
                                        let (mxx, myy, mw2, mh2) = srv_maximize_rect(w_scr, h_scr);
                                        sys_win_resize(wn.tid, mxx, myy, mw2, mh2, 1);
                                    }
                                } else {
                                    last_title_tid = wn.tid;
                                    last_title_tick = now;
                                    if wn.maximized == 0 {
                                        drag_tid = wn.tid;
                                        drag_end_tid = 0;
                                        drag_dx = mx - wn.wx;
                                        drag_dy = my - wn.wy;
                                        drag_px = wn.wx;
                                        drag_py = wn.wy;
                                        drag_pw = wn.ww;
                                        drag_ph = wn.wh;
                                    }
                                }
                            }
                            handled = true;
                        }
                    }
                }
                if handled {
                    last_mx = -999;
                }
            }

            if drag_tid > 0 {
                if (mb & 1) == 0 {
                    drag_end_tid = drag_tid;
                    drag_tid = 0;
                } else {
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == drag_tid {
                            let (mut nwx, mut nwy) = (0i32, 0i32);
                            srvlogic::rs_srv_drag_clamp(mx, my, drag_dx, drag_dy,
                                                         wins[wi].ww, wins[wi].wh, w_scr, h_scr,
                                                         &mut nwx, &mut nwy);
                            if nwx != wins[wi].wx || nwy != wins[wi].wy {
                                wins[wi].wx = nwx;
                                wins[wi].wy = nwy;
                                wins[wi].x = nwx + 1;
                                wins[wi].y = nwy + 34;
                                sys_win_move(drag_tid, nwx, nwy);
                            }
                            break;
                        }
                    }
                }
            }

            for ki in 0..nkeys {
                let key = keys[ki];
                if focused_tid > 0 {
                    let (mut relx, mut rely) = (mx, my);
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == focused_tid {
                            relx = mx - wins[wi].x;
                            rely = my - wins[wi].y;
                            break;
                        }
                    }
                    sys_win_push_event(focused_tid, 1, key, relx, rely, mb);
                } else if key == 27 {
                    /* ESC sem foco: nao-op. Antes chamava sys_exit e o
                     * compositor morria (janela fechada + ESC duplicado
                     * via fila/global = tela congelada p/ sempre). */
                } else if key >= '1' as i32 && key <= '9' as i32 {
                    let ai = key - '1' as i32;
                    if ai < DYN_N {
                        launch_app(ai);
                    }
                }
            }

            if HW_CURSOR <= 0 {
                let now = sys_ticks();
                if HW_CURSOR < 0 || now - last_probe_tick >= 100 {
                    last_probe_tick = now;
                    if sys_cursor_set(mx, my) == 1 {
                        if HW_CURSOR == 0 {
                            sys_write(b"[fx] cursor HW ativado (probe tardio ok)\n\0".as_ptr());
                        } else if HW_CURSOR < 0 {
                            sys_write(b"[fx] cursor HW ativo (plane CUR)\n\0".as_ptr());
                        }
                        HW_CURSOR = 1;
                    } else if HW_CURSOR < 0 {
                        HW_CURSOR = 0;
                        sys_write(b"[fx] cursor HW indisponivel na sondagem inicial \xe2\x80\x94 software ate ativar\n\0".as_ptr());
                    }
                }
            }
            if HW_CURSOR != 0 && (mx != last_mx || my != last_my) {
                sys_cursor_set(mx, my);
            }
            if THEME_OK < 0 {
                THEME_OK = if bmp_present(THEME_TITLE_A) && bmp_present(THEME_WINBG_A) { 1 } else { 0 };
            }
            if THEME_BAR < 0 {
                THEME_BAR = if bmp_present(THEME_TOPBAR) && bmp_present(THEME_DOCK) { 1 } else { 0 };
            }
            if WALL_OK < 0 {
                WALL_OK = if bmp_present(THEME_WALLPAPER) { 1 } else { 0 };
            }
            if !prewarmed {
                prewarmed = true;
                if WALL_OK != 0 {
                    trixie_irongfx::fx_warm_bmp(THEME_WALLPAPER.as_ptr(), w_scr, h_scr);
                }
                if THEME_BAR != 0 {
                    trixie_irongfx::fx_warm_bmp(THEME_TOPBAR.as_ptr(), w_scr, TOPBAR_H);
                    trixie_irongfx::fx_warm_bmp(THEME_DOCK.as_ptr(), dock_w + 2, DOCK_H + 2);
                }
                if THEME_OK != 0 {
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_A.as_ptr(), 902, 622);
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_I.as_ptr(), 902, 622);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_A.as_ptr(), 900, 34);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_I.as_ptr(), 900, 34);
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_A.as_ptr(), 342, 482);
                    trixie_irongfx::fx_warm_bmp(THEME_WINBG_I.as_ptr(), 342, 482);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_A.as_ptr(), 340, 34);
                    trixie_irongfx::fx_warm_bmp(THEME_TITLE_I.as_ptr(), 340, 34);
                }
                for i in 0..DYN_N as usize {
                    if DYN[i].icon[0] != 0 {
                        trixie_irongfx::fx_warm_bmp(DYN[i].icon.as_ptr(), 44, 44);
                    }
                }
            }

            let mut dmg_rects = [[0i32; 4]; 20];
            let mut ndmg: usize = 1;
            let mut damage_only = false;
            {
                drive_scan();
                let cur_sec = (sys_ticks() / 100) as i32;
                let mut any_dirty = false;
                for wi in 0..nwin as usize {
                    if wins[wi].minimized == 0 && wins[wi].dirty != 0 {
                        any_dirty = true;
                    }
                }
                let hov_now = srvlogic::rs_srv_dock_slot(mx, my, dock_x, dock_y, DYN_N);
                let mut hov_changed = hov_now != hov_prev;
                if hov_prev == -2 {
                    hov_changed = hov_now >= 0;
                }
                let hov_old = hov_prev;
                hov_prev = hov_now;
                let mouse_changed = (mb != last_mb) || hov_changed
                    || (HW_CURSOR == 0 && (mx != last_mx || my != last_my));
                let sec_changed = cur_sec != last_sec;
                if drag_tid > 0 {
                    let nowt = sys_ticks();
                    let mut moved = false;
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == drag_tid {
                            moved = wins[wi].wx != drag_px || wins[wi].wy != drag_py;
                            break;
                        }
                    }
                    if moved {
                        if nowt - last_drag_tick < 3 {
                            continue;
                        }
                        last_drag_tick = nowt;
                    }
                }
                /* Throttle de cursor (~30Hz): pacote de mouse a 125Hz+
                 * redesenhando a cena a cada um saturava a CPU com
                 * apps abertos. Vale mesmo com janela suja (dirty de
                 * present atrasado <=30ms e' imperceptivel); clique,
                 * hover, tecla e drag nunca sao adiados. */
                if mouse_changed && !hov_changed && mb == last_mb && nkeys == 0
                    && drag_tid <= 0 && !menu_open && !DRV_CHANGED && !dock_force_full
                    && sys_ticks() - last_frame_tick < 3
                {
                    continue;
                }
                /* Pacing de composicao (~30fps): o wake-on-damage
                 * acorda o servidor a cada present de cliente; sem
                 * teto, app falando rapido fazia o loop recompor em
                 * rajada e o sistema arrastava. Clique, drag, menu
                 * e tecla nunca esperam. */
                if any_dirty && drag_tid <= 0 && !menu_open && nkeys == 0 && mb == last_mb {
                    let el = sys_ticks() - last_frame_tick;
                    if el < 3 {
                        sys_sleep_ms(((3 - el) * 10) as i64);
                    }
                }
                if !any_dirty && drag_tid <= 0 && !menu_open && nwin == drawn_nwin
                    && !mouse_changed && !sec_changed && !DRV_CHANGED && !dock_force_full
                {
                    continue;
                }
                let mut ndirty: i32 = 0;
                for wi in 0..nwin as usize {
                    if wins[wi].minimized == 0 && wins[wi].dirty != 0 {
                        ndirty += 1;
                    }
                }
                if nwin == drawn_nwin && last_mx != -999 && !DRV_CHANGED && ndirty <= 6 && !dock_force_full {
                    damage_only = true;
                    ndmg = 0;
                    if HW_CURSOR == 0 && CUR_DRAWN_X >= 0 && (mx != CUR_DRAWN_X || my != CUR_DRAWN_Y) {
                        let ox = CUR_DRAWN_X;
                        let oy = CUR_DRAWN_Y;
                        let mut x0 = if mx < ox { mx } else { ox };
                        if x0 < 0 { x0 = 0; }
                        let mut y0 = if my < oy { my } else { oy };
                        if y0 < 0 { y0 = 0; }
                        let mut x1 = (if mx > ox { mx } else { ox }) + CUR_W + 4;
                        if x1 > w_scr { x1 = w_scr; }
                        let mut y1 = (if my > oy { my } else { oy }) + CUR_H + 4;
                        if y1 > h_scr { y1 = h_scr; }
                        dmg_rects[ndmg] = [x0, y0, x1 - x0, y1 - y0];
                        ndmg += 1;
                    } else if HW_CURSOR == 0 && CUR_DRAWN_X < 0 {
                        let mut x1 = mx + CUR_W + 4;
                        if x1 > w_scr { x1 = w_scr; }
                        let mut y1 = my + CUR_H + 4;
                        if y1 > h_scr { y1 = h_scr; }
                        if mx >= 0 && my >= 0 {
                            dmg_rects[ndmg] = [mx, my, x1 - mx, y1 - my];
                            ndmg += 1;
                        }
                    }
                    let mut skipped_occluded = false;
                    for wi in 0..nwin as usize {
                        if ndmg >= 20 {
                            break;
                        }
                        let wn = &wins[wi];
                        if wn.minimized != 0 || wn.dirty == 0 {
                            continue;
                        }
                        // Coberta por janela desenhada depois? Nem entra
                        // no damage: o dirty nunca limpa (blit pulado) e
                        // manteria o rect dela em todo frame. Quando a
                        // de cima sair/mover, o rect volta a entrar.
                        if wn.tid != focused_tid {
                            let mut covered = false;
                            for ej in 0..nwin as usize {
                                if ej == wi { continue; }
                                let w2 = &wins[ej];
                                if w2.minimized != 0 { continue; }
                                let w2foc = w2.tid == focused_tid;
                                if !w2foc && ej < wi { continue; }
                                if w2.wx - 1 <= wn.wx - 1 && w2.wy - 1 <= wn.wy - 1
                                    && w2.wx + w2.ww + 1 >= wn.wx + wn.ww + 1
                                    && w2.wy + w2.wh + 1 >= wn.wy + wn.wh + 1 {
                                    covered = true; break;
                                }
                            }
                            if covered { skipped_occluded = true; continue; }
                        }
                        let mut o = [0i32; 4];
                        if srvlogic::rs_srv_win_damage_rect(wn.wx, wn.wy, wn.ww, wn.wh, w_scr, h_scr, o.as_mut_ptr()) != 0 {
                            dmg_rects[ndmg] = o;
                            ndmg += 1;
                        }
                    }
                    if (drag_tid > 0 || drag_end_tid > 0) && ndmg < 20 {
                        let dtid = if drag_tid > 0 { drag_tid } else { drag_end_tid };
                        for wi in 0..nwin as usize {
                            if wins[wi].tid == dtid {
                                let wn = &wins[wi];
                                let mut o = [0i32; 4];
                                if srvlogic::rs_srv_drag_damage_rect(
                                    wn.wx, wn.wy, wn.ww, wn.wh,
                                    drag_px, drag_py, drag_pw, drag_ph, w_scr, h_scr, o.as_mut_ptr()) != 0
                                {
                                    dmg_rects[ndmg] = o;
                                    ndmg += 1;
                                }
                                break;
                            }
                        }
                    }
                    if menu_open && ndmg < 20 {
                        let menu_h2 = (DYN_N + 2) * 34 + 14;
                        let x0 = 7;
                        let y0 = TOPBAR_H + 3;
                        let mut x1 = 7 + 222;
                        let mut y1 = TOPBAR_H + 3 + menu_h2;
                        if x1 > w_scr { x1 = w_scr; }
                        if y1 > h_scr { y1 = h_scr; }
                        if x1 > x0 && y1 > y0 {
                            dmg_rects[ndmg] = [x0, y0, x1 - x0, y1 - y0];
                            ndmg += 1;
                        }
                    }
                    if sec_changed && ndmg < 20 {
                        dmg_rects[ndmg] = [w_scr - 96, 0, 96, TOPBAR_H + 2];
                        ndmg += 1;
                    }
                    if hov_changed {
                        let slots2 = [hov_old, hov_now];
                        for si2 in 0..2 {
                            let sidx = slots2[si2];
                            if sidx < 0 || sidx >= DYN_N || ndmg >= 20 {
                                continue;
                            }
                            let mut o = [0i32; 4];
                            if srvlogic::rs_srv_hover_damage_rect(sidx, dock_x, dock_y, w_scr, h_scr, o.as_mut_ptr()) != 0 {
                                dmg_rects[ndmg] = o;
                                ndmg += 1;
                            }
                        }
                    }
                    if ndmg == 0 {
                        damage_only = false;
                        // So tinha suja coberta: nada visivel a desenhar
                        // (frame completo aqui redesenharia tudo a cada wake).
                        if skipped_occluded {
                            continue;
                        }
                    }
                }
                drawn_nwin = nwin;
                dock_force_full = false;
                last_frame_tick = sys_ticks();
                last_mx = mx;
                last_my = my;
                last_mb = mb;
                last_sec = cur_sec;
                if drag_tid > 0 || drag_end_tid > 0 {
                    let dtid = if drag_tid > 0 { drag_tid } else { drag_end_tid };
                    for wi in 0..nwin as usize {
                        if wins[wi].tid == dtid {
                            drag_px = wins[wi].wx;
                            drag_py = wins[wi].wy;
                            drag_pw = wins[wi].ww;
                            drag_ph = wins[wi].wh;
                            break;
                        }
                    }
                }
                if drag_end_tid > 0 && drag_tid <= 0 {
                    drag_end_tid = 0;
                }
            }

            // Funde retangulos sobrepostos: cada pass redesenha
            // wallpaper + todas as janelas que cruzam o rect, logo
            // N passes sobrepostos = N x o custo por frame.
            if damage_only && ndmg > 1 {
                let mut i = 0usize;
                while i < ndmg {
                    let mut j = i + 1;
                    while j < ndmg {
                        let (a, b) = (dmg_rects[i], dmg_rects[j]);
                        if a[0] <= b[0] + b[2] && b[0] <= a[0] + a[2]
                            && a[1] <= b[1] + b[3] && b[1] <= a[1] + a[3] {
                            let x0 = a[0].min(b[0]);
                            let y0 = a[1].min(b[1]);
                            let x1 = (a[0] + a[2]).max(b[0] + b[2]);
                            let y1 = (a[1] + a[3]).max(b[1] + b[3]);
                            dmg_rects[i] = [x0, y0, x1 - x0, y1 - y0];
                            ndmg -= 1;
                            dmg_rects[j] = dmg_rects[ndmg];
                        } else {
                            j += 1;
                        }
                    }
                    i += 1;
                }
            }
            let npasses = if damage_only { ndmg } else { 1 };
            for dmg_i in 0..npasses {
                let (drx, dry, drw, drh) = if damage_only {
                    let r = dmg_rects[dmg_i];
                    trixie_irongfx::fx_set_clip(&mut desk, r[0], r[1], r[2], r[3]);
                    (r[0], r[1], r[2], r[3])
                } else {
                    (0, 0, 0, 0)
                };

                // Wallpaper so quando o rect nao esta totalmente sob o
                // interior opaco (margem 12 dos cantos) da focada.
                let wall_covered = damage_only && wins.iter().any(|w| {
                    w.tid == focused_tid && w.minimized == 0
                        && drx >= w.wx - 1 + 12 && dry >= w.wy - 1 + 12
                        && drx + drw <= w.wx + w.ww + 1 - 12 && dry + drh <= w.wy + w.wh + 1 - 12
                });
                if !wall_covered {
                if WALL_OK != 0 {
                    trixie_irongfx::fx_draw_bmp_scaled(&mut desk, THEME_WALLPAPER.as_ptr(), 0, 0, w_scr, h_scr, 0);
                } else {
                    let mut y = 0i32;
                    while y < h_scr {
                        let t = if h_scr != 0 { y * 255 / h_scr } else { 0 };
                        let r = (26 - (t >> 4)) as u32;
                        let g = (35 - (t >> 4)) as u32;
                        let b = (64 - (t >> 3)) as u32;
                        let col = (r << 16) | (g << 8) | b;
                        let bh = if h_scr - y < 8 { h_scr - y } else { 8 };
                        if !(damage_only && (y + 8 <= dry || y >= dry + drh)) {
                            trixie_irongfx::fx_fill(&mut desk, 0, y, w_scr, bh, col);
                        }
                        y += 8;
                    }
                }
                } // !wall_covered

                if !damage_only || dry < TOPBAR_H {
                trixie_irongfx::fx_fill(&mut desk, 0, 0, w_scr, TOPBAR_H, 0x101216);
                trixie_irongfx::fx_fill(&mut desk, 0, TOPBAR_H - 1, w_scr, 1, 0x2E3440);
                put_str(&mut desk, 14, 4, b"TrixieOS\0".as_ptr(), 0xF2F5F8, 0x101216);
                let mut clk = [0u8; 6];
                {
                    let ws = sys_wall_seconds();
                    fmt_clock_str(&mut clk, if ws > 0 { ws as u32 } else { (sys_ticks() / 100) as u32 });
                }
                fill_rounded(&mut desk, w_scr - 62, 3, 54, TOPBAR_H - 6, 6, 0x1A1E26);
                put_str(&mut desk, w_scr - 52, 4, clk.as_ptr(), 0xECECEC, 0x1A1E26);
                draw_net_icon(&mut desk, w_scr);
                }

                for di in 0..NDRV {
                    if damage_only {
                        let ix = w_scr - 84;
                        let iy = TOPBAR_H + 18 + di * 90;
                        if ix + 56 <= drx || ix >= drx + drw || iy + 60 <= dry || iy >= dry + drh {
                            continue;
                        }
                    }
                    draw_drive_icon(&mut desk, di, w_scr);
                }

                for pass in 0..2 {
                    for i in 0..nwin as usize {
                        let wn = &wins[i];
                        if wn.minimized != 0 {
                            continue;
                        }
                        let foc = wn.tid == focused_tid;
                        if (pass == 0) == foc { continue; }
                        if damage_only && (wn.wx + wn.ww + 1 <= drx || wn.wx - 1 >= drx + drw
                            || wn.wy + wn.wh + 1 <= dry || wn.wy - 1 >= dry + drh)
                        {
                            continue;
                        }
                        if !foc {
                            // Totalmente coberta por janela desenhada depois
                            // (focada, ou nao-focada de indice maior)? Pula:
                            // o custo por pass com 5 janelas sobrepostas era
                            // decoracao+blit de todas em todo rect.
                            let mut covered = false;
                            for (j, w2) in wins.iter().enumerate() {
                                if j == i || w2.minimized != 0 {
                                    continue;
                                }
                                let w2foc = w2.tid == focused_tid;
                                if !w2foc && j < i {
                                    continue;
                                }
                                if w2.wx - 1 <= wn.wx - 1 && w2.wy - 1 <= wn.wy - 1
                                    && w2.wx + w2.ww + 1 >= wn.wx + wn.ww + 1
                                    && w2.wy + w2.wh + 1 >= wn.wy + wn.wh + 1
                                {
                                    covered = true;
                                    break;
                                }
                            }
                            if covered {
                                continue;
                            }
                        }
                            if wn.maximized == 0 {
                                draw_win_shadow(&mut desk, wn.wx - 1, wn.wy - 1, wn.ww + 2, wn.wh + 2);
                            }
                            // Decoracao vetorial: borda uniforme em qualquer
                            // tamanho (BMP esticado deformava a borda no resize).
                            {
                                fill_rounded(&mut desk, wn.wx - 1, wn.wy - 1, wn.ww + 2, wn.wh + 2, 10,
                                             if foc { 0x4A5565 } else { 0x2E3440 });
                                fill_rounded(&mut desk, wn.wx, wn.wy, wn.ww, wn.wh, 9,
                                             if foc { 0x1F2125 } else { 0x1A1D24 });
                                fill_rounded(&mut desk, wn.wx, wn.wy, wn.ww, 34, 9,
                                             if foc { 0x2B3444 } else { 0x20242C });
                                trixie_irongfx::fx_fill(&mut desk, wn.wx, wn.wy + 9, wn.ww, 25,
                                                        if foc { 0x2B3444 } else { 0x20242C });
                                if foc {
                                    trixie_irongfx::fx_fill(&mut desk, wn.wx, wn.wy + 33, wn.ww, 1, 0x4DA3FF);
                                }
                            }
                            fill_rounded(&mut desk, wn.wx + 10, wn.wy + 9, 14, 14, 7, 0xFF5F57);
                            fill_rounded(&mut desk, wn.wx + 28, wn.wy + 9, 14, 14, 7, 0xFEBC2E);
                            fill_rounded(&mut desk, wn.wx + 46, wn.wy + 9, 14, 14, 7, 0x28C840);
                            put_str(&mut desk, wn.wx + 68, wn.wy + 9, wn.title.as_ptr(),
                                    if foc { 0xFFFFFF } else { 0x9AA6B5 },
                                    if foc { 0x2B3444 } else { 0x20242C });
                        if damage_only {
                            sys_fb_set_clip(drx, dry, drw, drh);
                        }
                        trixie_irongfx::fx_commit_window(wn.tid);
                        if damage_only {
                            sys_fb_reset_clip();
                        }
                    }
                }

                if !damage_only || (drx < dock_x - 1 + dock_w + 2 && drx + drw > dock_x - 1
                    && dry < dock_y - 1 + DOCK_H + 2 && dry + drh > dock_y - 1) {
                fill_rounded(&mut desk, dock_x - 1, dock_y - 1, dock_w + 2, DOCK_H + 2, 15, 0x3A4352);
                fill_rounded(&mut desk, dock_x, dock_y, dock_w, DOCK_H, 14, 0x141821);
                for i in 0..DYN_N as usize {
                    let sx = dock_x + 6 + i as i32 * SLOT_W;
                    let scx = sx + SLOT_W / 2;
                    let scy = dock_y + DOCK_H / 2;
                    let ix = scx - 22;
                    let iy = scy - 22;
                    let hov = mx >= sx && mx < sx + SLOT_W && my >= dock_y && my < dock_y + DOCK_H;
                    if hov {
                        fill_rounded(&mut desk, scx - 28, scy - 28, 56, 56, 14, 0x232936);
                        if last_hov_log != i as i32 {
                            last_hov_log = i as i32;
                            let mut nb = [0u8; 64];
                            scat2(&mut nb, b"[fx] hover icone=");
                            scat_i2(&mut nb, 64, i as i32);
                            scat2(&mut nb, b" rect=");
                            scat_i2(&mut nb, 64, scx - 28);
                            scat2(&mut nb, b", ");
                            scat_i2(&mut nb, 64, scy - 28);
                            scat2(&mut nb, b"\n");
                            sys_write(nb.as_ptr());
                        }
                    }
                    if !damage_only || (ix + 44 > drx && ix < drx + drw && iy + 44 > dry && iy < dry + drh) {
                        draw_app_icon(&mut desk, i as i32, ix, iy, hov);
                    }
                    let mut rodando = false;
                    for wi in 0..nwin as usize {
                        if seqs2(&wins[wi].title, &DYN[i].title) {
                            rodando = true;
                        }
                    }
                    if rodando {
                        fill_rounded(&mut desk, sx + SLOT_W / 2 - 3, dock_y + DOCK_H - 9, 6, 6, 3, 0xE8EDF3);
                    }
                }
                } // dock intersecta o rect

                if menu_open {
                    let mn = DYN_N + 2;
                    let menu_h = mn * 34 + 14;
                    fill_rounded(&mut desk, 7, TOPBAR_H + 3, 222, menu_h, 12, 0x3A4352);
                    fill_rounded(&mut desk, 8, TOPBAR_H + 4, 220, menu_h - 2, 11, 0x141821);
                    const MTILE: [u32; 4] = [0x2B7FFF, 0x34C759, 0xFF6B4A, 0x1E1E24];
                    for i in 0..mn {
                        let iy = TOPBAR_H + 10 + i * 34;
                        let label: &[u8] = if i < DYN_N {
                            &DYN[i as usize].title
                        } else if i == DYN_N {
                            b"Reiniciar\0"
                        } else {
                            b"Desligar\0"
                        };
                        if mx >= 8 && mx < 228 && my >= iy && my < iy + 34 {
                            fill_rounded(&mut desk, 12, iy + 2, 212, 30, 8, 0x232936);
                        }
                        if i < DYN_N {
                            let ic = &DYN[i as usize].icon;
                            if !(ic[0] != 0 && trixie_irongfx::fx_draw_bmp_scaled(&mut desk, ic.as_ptr(), 16, iy + 3, 28, 28, 7) == 0) {
                                fill_rounded(&mut desk, 16, iy + 3, 28, 28, 8, MTILE[(i & 3) as usize]);
                                let ini = [label[0], 0];
                                put_str(&mut desk, 26, iy + 9, ini.as_ptr(), 0xFFFFFF, MTILE[(i & 3) as usize]);
                            }
                        }
                        put_str(&mut desk, 56, iy + 9, label.as_ptr(), 0xE8EDF3, 0x141821);
                    }
                }

                if damage_only {
                    trixie_irongfx::fx_reset_clip(&mut desk);
                }
            }

            if HW_CURSOR == 0 {
                let mut rect_cobriu_antiga = false;
                if damage_only && CUR_DRAWN_X >= 0 {
                    for ri in 0..ndmg {
                        let (rx, ry, rw, rh) = (dmg_rects[ri][0], dmg_rects[ri][1], dmg_rects[ri][2], dmg_rects[ri][3]);
                        if CUR_DRAWN_X >= rx && CUR_DRAWN_Y >= ry
                            && CUR_DRAWN_X + CUR_W + 4 <= rx + rw
                            && CUR_DRAWN_Y + CUR_H + 4 <= ry + rh
                        {
                            rect_cobriu_antiga = true;
                            break;
                        }
                    }
                }
                if !rect_cobriu_antiga && CUR_DRAWN_X >= 0 && (mx != CUR_DRAWN_X || my != CUR_DRAWN_Y) {
                    cursor_restore_under(&mut desk, CUR_DRAWN_X, CUR_DRAWN_Y);
                }
                cursor_save_under(&desk, mx, my);
                if CUR_DRAWN_X >= 0 {
                    let ux0 = if mx < CUR_DRAWN_X { mx } else { CUR_DRAWN_X };
                    let uy0 = if my < CUR_DRAWN_Y { my } else { CUR_DRAWN_Y };
                    let ux1 = (if mx > CUR_DRAWN_X { mx } else { CUR_DRAWN_X }) + CUR_W + 4;
                    let uy1 = (if my > CUR_DRAWN_Y { my } else { CUR_DRAWN_Y }) + CUR_H + 4;
                    trixie_irongfx::fx_damage(&mut desk, ux0, uy0, ux1 - ux0, uy1 - uy0);
                }
                draw_cursor(&mut desk, mx, my);
                CUR_DRAWN_X = mx;
                CUR_DRAWN_Y = my;
            }
            DRV_CHANGED = false;
            trixie_irongfx::fx_present(&mut desk);
        }
    }
}
