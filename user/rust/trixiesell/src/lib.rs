//! TrixieSell - Shell do TrixieOS (modelo estilo Wayland)
//!
//! Dona da linguagem visual do shell: decoracoes de janela, topbar,
//! dock, menu, icones e sombra suave. O TXServer (compositor) chama
//! estas funcoes; todo estado, syscalls e eventos ficam no lado do
//! servidor.
//!
//! Regra do crate: sem I/O, sem syscalls, sem estado global alem do
//! atlas de sombra (deterministico). Desenho puro.
#![no_std]

use trixie_irongfx::FxSurface;

// ===== Constantes compartilhadas (devem casar com serverlogic/txserver) =====
pub const TOPBAR_H: i32 = 24;
pub const DOCK_H: i32 = 64;
pub const SLOT_W: i32 = 60;

// ===== Primitivas de cantos arredondados (mesma implementacao do
// serverlogic; copiada aqui porque serverlogic nao pode ser
// dependencia: panic_handler duplicado daria E0152) =====

fn rounded_clamp(r: i32, w: i32, h: i32) -> i32 {
    let mut r = r;
    if r > w / 2 {
        r = w / 2;
    }
    if r > h / 2 {
        r = h / 2;
    }
    r
}

fn rounded_inset(r: i32, row: i32) -> i32 {
    let dy = (r - row) as i64;
    let v = (r as i64) * (r as i64) - dy * dy;
    let mut s: i64 = 0;
    while (s + 1) * (s + 1) <= v {
        s += 1;
    }
    r - s as i32
}

// ===== Helpers puros de desenho =====

pub fn fill_rounded(desk: &mut FxSurface, x: i32, y: i32, w: i32, h: i32, r_in: i32, col: u32) {
    let r = rounded_clamp(r_in, w, h);
    if h - 2 * r > 0 {
        unsafe { trixie_irongfx::fx_fill(desk, x, y + r, w, h - 2 * r, col) };
    }
    for row in 0..r {
        let inset = rounded_inset(r, row);
        if w - 2 * inset > 0 {
            unsafe { trixie_irongfx::fx_fill(desk, x + inset, y + row, w - 2 * inset, 1, col) };
            unsafe { trixie_irongfx::fx_fill(desk, x + inset, y + h - 1 - row, w - 2 * inset, 1, col) };
        }
    }
}

/// Clareia uma cor RGB em `d` (0..255) por componente.
pub fn lighten(c: u32, d: i32) -> u32 {
    let r = (((c >> 16) & 0xFF) as i32 + d).clamp(0, 255) as u32;
    let g = (((c >> 8) & 0xFF) as i32 + d).clamp(0, 255) as u32;
    let b = ((c & 0xFF) as i32 + d).clamp(0, 255) as u32;
    (r << 16) | (g << 8) | b
}

/// Escurece uma cor RGB em `d` (0..255) por componente.
pub fn darken(c: u32, d: i32) -> u32 {
    let r = (((c >> 16) & 0xFF) as i32 - d).clamp(0, 255) as u32;
    let g = (((c >> 8) & 0xFF) as i32 - d).clamp(0, 255) as u32;
    let b = ((c & 0xFF) as i32 - d).clamp(0, 255) as u32;
    (r << 16) | (g << 8) | b
}

pub fn put_str(desk: &mut FxSurface, x: i32, y: i32, s: *const u8, fg: u32, bg: u32) {
    unsafe { trixie_irongfx::fx_text(desk, x, y, s, fg, bg) }
}

/// Texto pequeno com sombra sutil (legibilidade sobre qualquer fundo).
pub fn put_str_shadow(desk: &mut FxSurface, x: i32, y: i32, s: *const u8, fg: u32, bg: u32) {
    put_str(desk, x + 1, y + 1, s, 0x000000, bg);
    put_str(desk, x, y, s, fg, bg);
}

/// Texto sem pintar fundo solido: compoe o glifo (AA) sobre o pixel
/// ja existente. Usar sobre paineis frost/blur para nao criar "chips".
pub fn put_str_transparent(desk: &mut FxSurface, x: i32, y: i32, s: *const u8, fg: u32) {
    unsafe { trixie_irongfx::fx_text_transparent(desk, x, y, s, fg) }
}

/// Sombra + texto em modo transparente (para paineis frost).
/// A sombra tambem e' composta por alpha (sem bg solido) para nao
/// deixar um quadrado escuro sob o glifo.
pub fn put_str_shadow_transparent(desk: &mut FxSurface, x: i32, y: i32, s: *const u8, fg: u32) {
    put_str_transparent(desk, x + 1, y + 1, s, 0x000000);
    put_str_transparent(desk, x, y, s, fg);
}

// ===== Culling de damage (retangulos são do compositor) =====

/// Culling vertical para desenho em bandas (gradiente do wallpaper).
#[derive(Clone, Copy)]
pub struct Cull {
    pub on: bool,
    pub y0: i32,
    pub y1: i32,
}

impl Cull {
    pub const NONE: Cull = Cull { on: false, y0: 0, y1: 0 };
}

// ===== Sombra suave de janela (atlas RGBA 9-slice) =====
// Tile 24px com alpha em smoothstep; cantos radiais, bordas lineares.
// Desenhada com o blitter RGBA (mistura sobre o fundo) antes do
// conteudo da janela; o damage das janelas tem +30px de margem.

static mut SHADOW_ATLAS: [u8; 96 * 48 * 4] = [0; 96 * 48 * 4];
static mut SHADOW_READY: bool = false;
static mut SHADOW_ENABLED: bool = false;

/// O TXServer liga/desliga conforme o theme.cfg (ler config é job do
/// servidor; o shell só obedece).
pub fn set_shadows_enabled(on: bool) {
    unsafe { SHADOW_ENABLED = on; }
}

fn shadow_isqrt(n: i32) -> i32 {
    let mut r = 0i32;
    while (r + 1) * (r + 1) <= n {
        r += 1;
    }
    r
}

fn shadow_smooth(num: i32, den: i32) -> u32 {
    if num <= 0 {
        return 0;
    }
    if num >= den {
        return 202;
    }
    let t = num * 1000 / den; // 0..1000
    let sm = t * t * (3000 - 2 * t) / 1000000; // smoothstep 0..1000
    (sm * 202 / 1000) as u32
}

fn shadow_init() {
    unsafe {
        if SHADOW_READY {
            return;
        }
        SHADOW_READY = true;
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

pub fn draw_win_shadow(desk: &mut FxSurface, bx: i32, by: i32, bw: i32, bh: i32) {
    if bw < 16 || bh < 16 {
        return;
    }
    unsafe {
        if !SHADOW_ENABLED {
            return;
        }
        shadow_init();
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

// ===== Wallpaper =====

/// Wallpaper: BMP tema se houver, senao gradiente vertical linha-a-linha
/// interpolado (sem bandas). Com culling de damage opcional herdado do
/// compositor e vinheta sutil nas bordas superior/inferior.
pub fn draw_wallpaper(desk: &mut FxSurface, w: i32, h: i32, bmp: *const u8, has_bmp: bool, cull: Cull) {
    unsafe {
        if has_bmp {
            // Fill-crop proporcional (cover): asset base 1366x768
            let bw = 1366;
            let bh = 768;
            let scale_w = (w as i64 * 1000) / (bw as i64);
            let scale_h = (h as i64 * 1000) / (bh as i64);
            let scale = if scale_w > scale_h { scale_w } else { scale_h };
            let dw = ((bw as i64 * scale + 500) / 1000) as i32;
            let dh = ((bh as i64 * scale + 500) / 1000) as i32;
            let dx = (w - dw) / 2;
            let dy = (h - dh) / 2;
            trixie_irongfx::fx_draw_bmp_scaled(desk, bmp, dx, dy, dw, dh, 0);
            // Vinheta sutil 1px nas bordas superior/inferior sobre o BMP
            if h > 0 {
                let t0 = 0i32 * 255 / h;
                let r0 = ((26 - (t0 >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
                let g0 = ((35 - (t0 >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
                let b0 = ((64 - (t0 >> 3)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
                trixie_irongfx::fx_fill(desk, 0, 0, w, 1, (r0 << 16) | (g0 << 8) | b0);
                let yb = h - 1;
                let tb = yb * 255 / h;
                let r1 = ((26 - (tb >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
                let g1 = ((35 - (tb >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
                let b1 = ((64 - (tb >> 3)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
                trixie_irongfx::fx_fill(desk, 0, yb, w, 1, (r1 << 16) | (g1 << 8) | b1);
            }
            return;
        }
        // Gradiente vertical linha-a-linha interpolado (sem bandas),
        // respeitando o Cull atual (y0/y1) e as cores atuais.
        let mut y = 0i32;
        while y < h {
            // Culling: skip lines entirely outside the damage cull region.
            // Adaptado do original: y+8 <= cull.y0 || y >= cull.y1 -> y+1 <= cull.y0 || y >= cull.y1
            if !(cull.on && (y + 1 <= cull.y0 || y >= cull.y1)) {
                let t = if h != 0 { y * 255 / h } else { 0 };
                let r = (26 - (t >> 4)).max(0).min(255) as u32;
                let g = (35 - (t >> 4)).max(0).min(255) as u32;
                let b = (64 - (t >> 3)).max(0).min(255) as u32;
                let col = (r << 16) | (g << 8) | b;
                trixie_irongfx::fx_fill(desk, 0, y, w, 1, col);
            }
            y += 1;
        }
        // Vinheta sutil 1px nas bordas superior/inferior, cores derivadas
        // do gradiente escurecidas levemente, custos baixos (apenas 2 fills).
        if h > 0 {
            // Top 1px vignette
            let t0 = 0i32 * 255 / h;
            let r0 = ((26 - (t0 >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
            let g0 = ((35 - (t0 >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
            let b0 = ((64 - (t0 >> 3)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
            trixie_irongfx::fx_fill(desk, 0, 0, w, 1, (r0 << 16) | (g0 << 8) | b0);
            // Bottom 1px vignette
            let yb = h - 1;
            let tb = yb * 255 / h;
            let r1 = ((26 - (tb >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
            let g1 = ((35 - (tb >> 4)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
            let b1 = ((64 - (tb >> 3)).max(0).min(255).saturating_sub(8) as i32).clamp(0, 255) as u32;
            trixie_irongfx::fx_fill(desk, 0, yb, w, 1, (r1 << 16) | (g1 << 8) | b1);
        }
    }
}

// ===== Vidro fosco (backdrop blur) =====
// Amostra a regiao ja composta na superficie, desfoque em 5x5 taps e
// mistura com o tint (alpha) — o "frosted glass" do macOS/Win11 sobre
// qualquer wallpaper/tema. Lanes em ordem de memoria (B,G,R em bpp 3/4).
// 448 linhas: cobre o menu iniciar cheio (12 itens = 422 px) e o popup
// de volume (122 px); BSS demand-paged — so toca RAM quando frost roda.
static mut FROST_SCRATCH: [u8; 2048 * 448 * 4] = [0; 2048 * 448 * 4];

fn inside_rounded(lx: i32, ly: i32, w: i32, h: i32, r: i32) -> bool {
    if lx < 0 || ly < 0 || lx >= w || ly >= h {
        return false;
    }
    if r <= 0 {
        return true;
    }
    let cx = if lx < r { r } else if lx >= w - r { w - 1 - r } else { return true; };
    let cy = if ly < r { r } else if ly >= h - r { h - 1 - r } else { return true; };
    let dx = lx - cx;
    let dy = ly - cy;
    dx * dx + dy * dy <= r * r
}

/// Desfoque + tint sobre o retangulo (x,y,w,h) ja desenhado na superficie.
/// `tint_bgr` em ordem de lanes da memoria; `tint_pct` 0..100 = peso do tint.
/// `rad` > 0 restringe a escrita ao retangulo arredondado. False = nao feito
/// (formato/limites nao suportados: chamador usa fill solido).
fn frost_rect(
    desk: &mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
    tint_bgr: [u32; 3], tint_pct: u32, sample_r: i32, rad: i32,
) -> bool {
    unsafe {
        let bpp = desk.bpp as usize;
        if desk.base.is_null() || desk.pitch == 0 || !(bpp == 3 || bpp == 4) {
            return false;
        }
        if w <= 0 || h <= 0 || w > 2048 || h > 448 {
            return false;
        }
        let x0 = x.max(0);
        let y0 = y.max(0);
        let x1 = (x + w).min(desk.w as i32);
        let y1 = (y + h).min(desk.h as i32);
        if x1 <= x0 || y1 <= y0 {
            return false;
        }
        let cw = (x1 - x0) as usize;
        let ch = (y1 - y0) as usize;
        if cw > 2048 || ch > 448 {
            return false;
        }
        let pitch = desk.pitch as usize;
        let scr = core::ptr::addr_of_mut!(FROST_SCRATCH) as *mut u8;
        // copia a regiao para o scratch
        for row in 0..ch {
            let src = desk.base.add((y0 as usize + row) * pitch + x0 as usize * bpp);
            core::ptr::copy_nonoverlapping(src, scr.add(row * cw * bpp), cw * bpp);
        }
        let keep = 100u32.saturating_sub(tint_pct);
        let taps: [i32; 5] = [-sample_r, -sample_r / 2, 0, sample_r / 2, sample_r];
        for ly in 0..ch as i32 {
            for lx in 0..cw as i32 {
                if rad > 0 && !inside_rounded(lx, ly, cw as i32, ch as i32, rad) {
                    continue;
                }
                let mut acc = [0u32; 3];
                for &dy in taps.iter() {
                    let sy = (ly + dy).clamp(0, ch as i32 - 1) as usize;
                    for &dx in taps.iter() {
                        let sx = (lx + dx).clamp(0, cw as i32 - 1) as usize;
                        let p = scr.add((sy * cw + sx) * bpp);
                        acc[0] += *p as u32;
                        acc[1] = acc[1] + *(p.add(1)) as u32;
                        acc[2] = acc[2] + *(p.add(2)) as u32;
                    }
                }
                let dst = desk
                    .base
                    .add((y0 as usize + ly as usize) * pitch + (x0 as usize + lx as usize) * bpp);
                for lane in 0..3 {
                    let blurred = acc[lane] / 25;
                    let out = (blurred * keep + tint_bgr[lane] * tint_pct) / 100;
                    *dst.add(lane) = out.min(255) as u8;
                }
            }
        }
        true
    }
}

/// Mistura suave sobre o conteudo atual (hover/tints sobre o fosco).
fn blend_rounded(
    desk: &mut FxSurface,
    x: i32, y: i32, w: i32, h: i32, rad: i32,
    tint_bgr: [u32; 3], tint_pct: u32,
) {
    unsafe {
        let bpp = desk.bpp as usize;
        if desk.base.is_null() || desk.pitch == 0 || !(bpp == 3 || bpp == 4) {
            return;
        }
        let pitch = desk.pitch as usize;
        let keep = 100u32.saturating_sub(tint_pct);
        for ly in 0..h {
            for lx in 0..w {
                if !inside_rounded(lx, ly, w, h, rad) {
                    continue;
                }
                let px = x + lx;
                let py = y + ly;
                if px < 0 || py < 0 || px >= desk.w as i32 || py >= desk.h as i32 {
                    continue;
                }
                let p = desk.base.add(py as usize * pitch + px as usize * bpp);
                for lane in 0..3 {
                    let cur = *p.add(lane) as u32;
                    *p.add(lane) = ((cur * keep + tint_bgr[lane] * tint_pct) / 100).min(255) as u8;
                }
            }
        }
    }
}

// ===== Topbar =====

/// Topbar completa: gradiente, linhas de brilho/separacao, logo,
/// caixa do relogio (clk ja' formatado pelo servidor) e icone de rede.
pub fn draw_topbar(desk: &mut FxSurface, w_scr: i32, clk: &[u8; 6], net_online: bool, net_connecting: bool) {
    unsafe {
        // Vidro fosco escuro sobre o wallpaper; fallback: gradiente solido.
        if !frost_rect(desk, 0, 0, w_scr, TOPBAR_H, [28, 20, 16], 72, 10, 0) {
            trixie_irongfx::fx_fill_gradient_v(desk, 0, 0, w_scr, TOPBAR_H, 0x181C26, 0x0F121A);
        }
        trixie_irongfx::fx_fill(desk, 0, 0, w_scr, 1, 0x3A4A5A);
        trixie_irongfx::fx_fill(desk, 0, TOPBAR_H - 1, w_scr, 1, 0x2A3444);
        // Logo/relogio sobre frost: texto transparente (sem chips de bg).
        put_str_shadow_transparent(desk, 14, 4, b"TrixieOS\0".as_ptr(), 0xF2F5F8);
        fill_rounded(desk, w_scr - 74, 3, 66, TOPBAR_H - 6, 6, 0x0C0E14);
        put_str_shadow_transparent(desk, w_scr - 62, 4, clk.as_ptr(), 0xE8EEF7);
        draw_net_icon(desk, w_scr, net_online, net_connecting);
    }
}

/// Icone de rede com fio (Ethernet, estilo Win11): monitor limpo +
/// ponto de status. Status vem do servidor (syscall 120 e' dele).
pub fn draw_net_icon(desk: &mut FxSurface, w_scr: i32, online: bool, connecting: bool) {
    let x = w_scr - 62 - 30;
    let fg: u32 = if online || connecting { 0xE8EEF7 } else { 0x6B7280 };
    let acc: u32 = if online { 0x34C759 } else if connecting { 0xF5A623 } else { 0x4A5361 };
    unsafe {
        trixie_irongfx::fx_fill(desk, x, 3, 26, TOPBAR_H - 6, 0x1A1E26);
        let mx_ = x + 5;
        let my_ = 6;
        trixie_irongfx::fx_fill(desk, mx_, my_, 16, 10, fg);
        trixie_irongfx::fx_fill(desk, mx_ + 2, my_ + 2, 12, 6, 0x0A0E14);
        trixie_irongfx::fx_fill(desk, mx_ + 5, my_ + 10, 6, 1, fg);
        trixie_irongfx::fx_fill(desk, mx_ + 4, my_ + 11, 8, 1, fg);
        let px = x + 20;
        let py = 3 + (TOPBAR_H - 6) - 5;
        trixie_irongfx::fx_fill(desk, px, py, 5, 5, acc);
        trixie_irongfx::fx_fill(desk, px + 1, py + 1, 3, 1, 0xFFFFFF);
    }
}

// ===== Volume na topbar (icone + menu popup) =====
// Geometria CONTRATO: o shell replica estas constantes em
// trixiesell/src/main.rs para os hit-tests — manter sincronizado.

pub const VOL_ICON_DX: i32 = 122; // icone: x = w_scr - 122, caixa 26x18
pub const VOL_MENU_W: i32 = 200;
pub const VOL_MENU_H: i32 = 122;
pub const VOL_MENU_DX: i32 = 222; // menu: x0 = w_scr - 222, y0 = TOPBAR_H+2
pub const VOL_SLIDER_W: i32 = VOL_MENU_W - 32; // trilho: x0+16 .. x0+184

/* Nomes dos dispositivos de saida vem do AUDIO CORE (kernel, syscall
 * 143): a lista e DINAMICA — drivers .drv (HDA/AC'97/HDMI...)
 * reconhecem o hardware e os dispositivos aparecem sozinhos no menu,
 * como no Windows ("Alto-falantes (HDA)", "HDMI Audio", etc.). */

/// Digitos como literais ESTATICOS (padrao provado neste crate: o
/// otimizador eliminava montagem em buffer de pilha).
static VD: [&[u8]; 10] = [
    b"0\0", b"1\0", b"2\0", b"3\0", b"4\0", b"5\0", b"6\0", b"7\0", b"8\0", b"9\0",
];

/// Variante transparente de `put_num` (sem bg solido), para paineis frost.
unsafe fn put_num_transparent(desk: &mut FxSurface, mut x: i32, y: i32, v: u32, fg: u32) -> i32 {
    if v >= 10 {
        x = put_num_transparent(desk, x, y, v / 10, fg);
    }
    put_str_transparent(desk, x, y, VD[(v % 10) as usize].as_ptr(), fg);
    x + 8
}

/// Icone de volume (estilo Win11): altifalante + ondas; mudo = cinza
/// com X vermelho. A esquerda do icone de rede (mesma caixa 26x18).
pub fn draw_volume_icon(desk: &mut FxSurface, w_scr: i32, volume: i32, muted: bool) {
    let x = w_scr - VOL_ICON_DX;
    let fg: u32 = if muted { 0x6B7280 } else { 0xE8EEF7 };
    unsafe {
        trixie_irongfx::fx_fill(desk, x, 3, 26, TOPBAR_H - 6, 0x1A1E26);
        let by = 3 + (TOPBAR_H - 6) / 2; /* centro vertical = 12 */
        /* Corpo: caixa + cone em 2 degraus */
        trixie_irongfx::fx_fill(desk, x + 5, by - 2, 3, 5, fg);
        trixie_irongfx::fx_fill(desk, x + 8, by - 4, 2, 9, fg);
        trixie_irongfx::fx_fill(desk, x + 10, by - 6, 2, 13, fg);
        if muted {
            /* X vermelho sobre as ondas */
            let ex = x + 15;
            let ey = by - 4;
            for k in 0..8 {
                trixie_irongfx::fx_put_pixel(desk, ex + k, ey + k, 0xFF5A5A);
                trixie_irongfx::fx_put_pixel(desk, ex + 7 - k, ey + k, 0xFF5A5A);
            }
        } else {
            /* Onda 1 (sempre que ha som); onda 2 quando volume > 50 */
            let wx = x + 14;
            trixie_irongfx::fx_put_pixel(desk, wx + 1, by - 4, fg);
            trixie_irongfx::fx_put_pixel(desk, wx + 2, by - 2, fg);
            trixie_irongfx::fx_put_pixel(desk, wx + 2, by + 1, fg);
            trixie_irongfx::fx_put_pixel(desk, wx + 1, by + 3, fg);
            if volume > 50 {
                let wx2 = x + 18;
                trixie_irongfx::fx_put_pixel(desk, wx2 + 1, by - 6, fg);
                trixie_irongfx::fx_put_pixel(desk, wx2 + 2, by - 3, fg);
                trixie_irongfx::fx_put_pixel(desk, wx2 + 2, by + 2, fg);
                trixie_irongfx::fx_put_pixel(desk, wx2 + 1, by + 5, fg);
            }
        }
    }
}

/// Menu de volume (popup abaixo do icone): cabecalho "Volume" + valor
/// (ou "Mudo"), slider 0-100 com knob, linha de mudo clicavel.
/// Zonas de hit (o shell replica — manter sincronizado):
///   x0 = w_scr - VOL_MENU_DX, y0 = TOPBAR_H + 2
///   slider: my [y0+32, y0+52)  -> volume = (mx - (x0+16))*100/168
///   mudo:   my [y0+58, y0+84)
///   dispositivo: my [y0+88, y0+114) -> proxima saida de audio
pub fn draw_volume_menu(
    desk: &mut FxSurface,
    w_scr: i32,
    volume: i32,
    muted: bool,
    dev_name: &[u8],
    mx: i32,
    my: i32,
) {
    let x = w_scr - VOL_MENU_DX;
    let y = TOPBAR_H + 2;
    let sx = x + 16;
    let sw = VOL_SLIDER_W;
    let sy = y + 38;
    unsafe {
        draw_win_shadow(desk, x + 1, y + 2, VOL_MENU_W, VOL_MENU_H + 2);
        /* Vidro fosco escuro (mesmos parametros do dock, raio = raio do
         * painel); fallback solido se frost nao for suportado. */
        if !frost_rect(desk, x, y, VOL_MENU_W, VOL_MENU_H, [48, 36, 30], 68, 10, 12) {
            trixie_irongfx::fx_fill_gradient_v(desk, x + 1, y + 1, VOL_MENU_W - 2, VOL_MENU_H, 0x2A3444, 0x141821);
            fill_rounded(desk, x, y, VOL_MENU_W, VOL_MENU_H, 12, 0x0A0C10);
        }
        trixie_irongfx::fx_fill(desk, x, y, VOL_MENU_W, 1, 0x3A4A5A);
        /* Cabecalho: "Volume" + valor ou "Mudo". Texto transparente
         * sobre o painel frost (sem chips de bg atras dos glifos). */
        put_str_shadow_transparent(desk, sx, y + 10, b"Volume\0".as_ptr(), 0xE8EEF7);
        if muted {
            put_str_shadow_transparent(desk, x + VOL_MENU_W - 56, y + 10, b"Mudo\0".as_ptr(), 0xFF5A5A);
        } else {
            let ex = put_num_transparent(desk, x + VOL_MENU_W - 56, y + 10, volume as u32, 0x6AA0FF);
            put_str_transparent(desk, ex, y + 10, b"%\0".as_ptr(), 0x6AA0FF);
        }
        /* Slider: trilho escuro + preenchimento azul + knob claro */
        fill_rounded(desk, sx, sy, sw, 8, 4, 0x0C0E14);
        let fw = if muted { 0 } else { (sw * volume) / 100 };
        if fw > 0 {
            fill_rounded(desk, sx, sy, fw, 8, 4, 0x2B7FFF);
        }
        let kx = if fw < 6 { sx } else { sx + fw - 6 };
        fill_rounded(desk, kx, sy - 3, 12, 14, 6, 0xE8EEF7);
        /* Linha de mudo (clicavel, hover claro) */
        let ry = y + 58;
        let hov = mx >= sx - 4 && mx < sx + sw + 4 && my >= ry && my < ry + 26;
        if hov {
            fill_rounded(desk, sx - 4, ry, sw + 8, 26, 8, 0x1A2230);
        }
        let mfg: u32 = if muted { 0xFF5A5A } else { 0xE8EEF7 };
        trixie_irongfx::fx_fill(desk, sx + 4, ry + 10, 3, 5, mfg);
        trixie_irongfx::fx_fill(desk, sx + 7, ry + 8, 2, 9, mfg);
        if muted {
            put_str_shadow_transparent(desk, sx + 16, ry + 6, b"Ativar som\0".as_ptr(), 0xE8EEF7);
        } else {
            put_str_shadow_transparent(desk, sx + 16, ry + 6, b"Silenciar\0".as_ptr(), 0xE8EEF7);
        }
        /* Linha de saida (estilo Windows): clique alterna o dispositivo
         * — TODO: lista popup quando o audio core enumerar endpoints. */
        let dy = y + 88;
        let hovd = mx >= sx - 4 && mx < sx + sw + 4 && my >= dy && my < dy + 26;
        if hovd {
            fill_rounded(desk, sx - 4, dy, sw + 8, 26, 8, 0x1A2230);
        }
        let dfg: u32 = 0x6AA0FF;
        trixie_irongfx::fx_fill(desk, sx + 4, dy + 10, 3, 5, dfg);
        trixie_irongfx::fx_fill(desk, sx + 7, dy + 8, 2, 9, dfg);
        let nm: &[u8] = if dev_name.is_empty() {
            b"Nenhum dispositivo\0"
        } else {
            dev_name
        };
        put_str_shadow_transparent(desk, sx + 16, dy + 6, nm.as_ptr(), 0xE8EEF7);
        /* Seta (chevron) a direita */
        let chx = x + VOL_MENU_W - 18;
        let chy = dy + 9;
        for (px, py) in [(0i32, 0i32), (1, 1), (2, 2), (1, 3), (0, 4)] {
            trixie_irongfx::fx_put_pixel(desk, chx + px, chy + py, 0x9AA0A6);
        }
    }
}

/// Icone de drive na lateral da topbar. `size_str` (NUL-terminado,
/// ex. "57.0 GiB") e' formatado pelo servidor via srvlogic.
pub fn draw_drive_icon(desk: &mut FxSurface, i: i32, w_scr: i32, size_str: &[u8]) {
    let x = w_scr - 84;
    let y = TOPBAR_H + 18 + i * 86;
    unsafe {
        fill_rounded(desk, x, y, 56, 34, 8, 0x161A22);
        trixie_irongfx::fx_fill(desk, x, y, 56, 1, 0x2A3444);
        fill_rounded(desk, x + 8, y + 8, 14, 18, 4, 0x2A3444);
        trixie_irongfx::fx_fill(desk, x + 12, y + 10, 6, 4, 0x4A5565);
        trixie_irongfx::fx_fill(desk, x + 12, y + 16, 6, 2, 0x2A3444);
        fill_rounded(desk, x + 28, y + 10, 22, 6, 3, 0x0C0E14);
        trixie_irongfx::fx_fill(desk, x + 28, y + 10, 16, 6, 0x34C759);
        put_str_shadow(desk, x + 28, y + 20, size_str.as_ptr(), 0xE8EEF7, 0x161A22);
        fill_rounded(desk, x + 44, y + 10, 6, 6, 3, 0x34C759);
        trixie_irongfx::fx_fill(desk, x + 45, y + 11, 4, 1, 0xFFFFFF);
    }
}

/// Icone de app (dock): BMP do caminho se existir/senao falhar,
/// cai no tile vetorial com arte por idx.
pub fn draw_app_icon(desk: &mut FxSurface, idx: i32, x: i32, y: i32, hov: bool, icon_path: *const u8, has_icon: bool) {
    unsafe {
        if has_icon && trixie_irongfx::fx_draw_bmp_scaled(desk, icon_path, x, y, 44, 44, 10) == 0 {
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

// ===== Decoracao de janela =====

/// Decoracao completa da janela: sombra (se nao maximizada), borda,
/// fundo, titlebar com gradiente, titulo e os 3 botoes do canto
/// esquerdo (fechar/minimizar/maximizar) com hover.
#[allow(clippy::too_many_arguments)]
pub fn draw_window_chrome(
    desk: &mut FxSurface,
    wx: i32,
    wy: i32,
    ww: i32,
    wh: i32,
    title: *const u8,
    focused: bool,
    maximized: bool,
    hover_btn: i32,
) {
    unsafe {
        if !maximized {
            draw_win_shadow(desk, wx - 1, wy - 1, ww + 2, wh + 2);
        }
        /* Estilo Windows 11 (escuro/neutro/flat — ver
         * docs/COMPORTAMENTO-JANELAS.md): titlebar Mica sem
         * gradiente, borda 1px sutil, titulo escurecido quando
         * inativo. Botoes A esquerda com cores originais (restricao
         * do usuario) e geometria inalterada (titlebar 32px). */
        let border_col = if focused { 0x4B4B55 } else { 0x35353C };
        trixie_irongfx::fx_fill(desk, wx - 1, wy - 1, ww + 2, wh + 2, border_col);
        let bg = if focused { 0x202026 } else { 0x1B1B20 };
        trixie_irongfx::fx_fill(desk, wx, wy, ww, wh, bg);
        let tb = if focused { 0x2A2A31 } else { 0x232329 };
        trixie_irongfx::fx_fill(desk, wx, wy, ww, 32, tb);
        trixie_irongfx::fx_fill(desk, wx, wy + 31, ww, 1, if focused { 0x3A3A44 } else { 0x2E2E35 });
        let tfg = if focused { 0xF2F5F8 } else { 0x8A8F98 };
        put_str_shadow(desk, wx + 68, wy + 8, title, tfg, tb);
        // Botoes (canto esquerdo): fechar, minimizar, maximizar
        let btn_y = wy + 9;
        let bg = if hover_btn == 0 { 0xFF6B6B } else { 0xFF5F57 };
        fill_rounded(desk, wx + 10, btn_y, 14, 14, 7, bg);
        let cx = wx + 17;
        let cy = btn_y + 7;
        trixie_irongfx::fx_fill(desk, cx - 2, cy - 2, 5, 1, 0xFFFFFF);
        trixie_irongfx::fx_fill(desk, cx - 2, cy + 1, 5, 1, 0xFFFFFF);
        let bg = if hover_btn == 1 { 0xFFD93D } else { 0xFEBC2E };
        fill_rounded(desk, wx + 28, btn_y, 14, 14, 7, bg);
        let cx = wx + 35;
        let cy = btn_y + 7;
        trixie_irongfx::fx_fill(desk, cx - 3, cy, 6, 2, 0x1A1A1A);
        let bg = if hover_btn == 2 { 0x6BCB77 } else { 0x28C840 };
        fill_rounded(desk, wx + 46, btn_y, 14, 14, 7, bg);
        let cx = wx + 53;
        let cy = btn_y + 7;
        trixie_irongfx::fx_fill(desk, cx - 3, cy - 3, 6, 1, 0xFFFFFF);
        trixie_irongfx::fx_fill(desk, cx - 3, cy + 2, 6, 1, 0xFFFFFF);
        trixie_irongfx::fx_fill(desk, cx - 3, cy - 2, 1, 5, 0xFFFFFF);
        trixie_irongfx::fx_fill(desk, cx + 2, cy - 2, 1, 5, 0xFFFFFF);
    }
}

// ===== Dock =====

pub fn draw_dock_bg(desk: &mut FxSurface, dock_x: i32, dock_y: i32, dock_w: i32) {
    unsafe {
        // Sombra suave (helper existente do arquivo; respeita SHADOW_ENABLED)
        draw_win_shadow(desk, dock_x, dock_y, dock_w, DOCK_H);

        // Vidro fosco escuro de verdade: desfoque do fundo ja composto
        // (wallpaper/janelas atras) misturado ao tint. Fallback solido
        // escuro se a superficie nao permitir leitura/amostragem.
        let rad = 18i32;
        if frost_rect(desk, dock_x, dock_y, dock_w, DOCK_H, [32, 28, 25], 78, 16, rad) {
            // Linhas de borda removidas conforme solicitado para evitar linhas incompletas nos cantos.
        } else {
            trixie_irongfx::fx_fill_rounded_border(desk, dock_x, dock_y, dock_w, DOCK_H, 18, 0x1A1F29, 0x687B94);
            if dock_w - rad * 2 > 0 {
                trixie_irongfx::fx_fill(desk, dock_x + rad, dock_y + 1, dock_w - rad * 2, 1, 0x4B5E78);
            }
        }
    }
}

/// Brilho de hover sob o icone do slot (arredondado, atras do icone).
pub fn draw_dock_hover(desk: &mut FxSurface, scx: i32, scy: i32) {
    unsafe {
        // Brilho translucido sobre o fosco (mistura com o fundo, sem bloco solido)
        let s = 48i32;
        let x = scx - s / 2;
        let y = scy - s / 2;
        let r = 14i32;
        blend_rounded(desk, x, y, s, s, r, [255, 240, 225], 36);
        // Realce superior suave
        trixie_irongfx::fx_fill(desk, x + r, y + 1, s - r * 2, 1, 0xFFFFFF);
    }
}

/// Indicador de app rodando: ponto pequeno e discreto abaixo do icone.
/// `blink_on` calculado pelo servidor (sys_ticks).
pub fn draw_running_dot(desk: &mut FxSurface, sx: i32, dock_y: i32, blink_on: bool) {
    let color = if blink_on { 0xFFFFFF } else { 0x9AB0D0 };
    let dot = 4i32;
    let x = sx + SLOT_W / 2 - dot / 2;
    let y = dock_y + DOCK_H - 7;
    unsafe {
        trixie_irongfx::fx_fill_rounded(desk, x, y, dot, dot, 2, 0x0A0E14);
        trixie_irongfx::fx_fill_rounded(desk, x, y, dot, dot, 1, color);
    }
}

pub fn draw_dock_separator(desk: &mut FxSurface, sx: i32, dock_y: i32) {
    unsafe {
        // Separador vertical fino e sutil
        trixie_irongfx::fx_fill(desk, sx + SLOT_W, dock_y + 14, 1, DOCK_H - 28, 0xB8C6D8);
    }
}

// ===== Menu iniciar =====

/// Item de menu: titulo NUL-terminado + caminho de icone NUL-terminado
/// (vazio = sem BMP; itens de app caem no tile com a inicial).
#[derive(Clone, Copy)]
pub struct MenuItem<'a> {
    pub title: &'a [u8],
    pub icon: &'a [u8],
}

/// Menu iniciar: itens de app (com icone/tile) + "Reiniciar" e
/// "Desligar" fixos (a linguagem visual do shell vive aqui).
pub fn draw_menu(desk: &mut FxSurface, apps: &[MenuItem], mx: i32, my: i32) {
    let n_apps = apps.len() as i32;
    let mn = n_apps + 2;
    let menu_h = mn * 34 + 14;
    unsafe {
        draw_win_shadow(desk, 6, TOPBAR_H + 2, 224, menu_h + 2);
        /* Vidro fosco escuro sobre o fundo ja composto (mesmo tratamento
         * da topbar/dock: tint/pct/sample_r do dock, raio = raio do painel).
         * Fallback: gradiente solido atual se o painel nao couber. */
        if !frost_rect(desk, 7, TOPBAR_H + 3, 222, menu_h, [48, 36, 30], 68, 10, 12) {
            trixie_irongfx::fx_fill_gradient_v(desk, 7, TOPBAR_H + 3, 222, menu_h, 0x2A3444, 0x141821);
            fill_rounded(desk, 7, TOPBAR_H + 3, 222, menu_h, 12, 0x0A0C10);
        }
        trixie_irongfx::fx_fill(desk, 7, TOPBAR_H + 3, 222, 1, 0x3A4A5A);
        const MTILE: [u32; 4] = [0x2B7FFF, 0x34C759, 0xFF6B4A, 0x1E1E24];
        for i in 0..mn {
            let iy = TOPBAR_H + 10 + i * 34;
            let label: &[u8] = if i < n_apps {
                apps[i as usize].title
            } else if i == n_apps {
                b"Reiniciar\0"
            } else {
                b"Desligar\0"
            };
            let item_hover = mx >= 8 && mx < 228 && my >= iy && my < iy + 34;
            if item_hover {
                trixie_irongfx::fx_fill_gradient_v(desk, 12, iy + 2, 212, 30, 0x3A4A5A, 0x2A3444);
                fill_rounded(desk, 12, iy + 2, 212, 30, 8, 0x141821);
                trixie_irongfx::fx_fill(desk, 12, iy + 2, 212, 1, 0x6AA0FF);
            }
            if i < n_apps {
                let ic = apps[i as usize].icon;
                let has = !ic.is_empty() && ic[0] != 0;
                if !(has && trixie_irongfx::fx_draw_bmp_scaled(desk, ic.as_ptr(), 16, iy + 3, 28, 28, 7) == 0) {
                    fill_rounded(desk, 16, iy + 3, 28, 28, 8, MTILE[(i & 3) as usize]);
                    let ini = [if label.is_empty() { b' ' } else { label[0] }, 0];
                    put_str(desk, 26, iy + 9, ini.as_ptr(), 0xFFFFFF, MTILE[(i & 3) as usize]);
                }
            }
            // Texto sobre painel frost (ou pill hover): transparente.
            put_str_shadow_transparent(desk, 56, iy + 9, label.as_ptr(), if item_hover { 0xFFFFFF } else { 0xE8EEF7 });
        }
    }
}