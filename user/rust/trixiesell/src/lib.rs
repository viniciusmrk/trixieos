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

/// Wallpaper: BMP tema se houver, senao gradiente vertical em bandas
/// de 8px (com culling de damage opcional herdado do compositor).
pub fn draw_wallpaper(desk: &mut FxSurface, w: i32, h: i32, bmp: *const u8, has_bmp: bool, cull: Cull) {
    unsafe {
        if has_bmp {
            trixie_irongfx::fx_draw_bmp_scaled(desk, bmp, 0, 0, w, h, 0);
            return;
        }
        let mut y = 0i32;
        while y < h {
            let t = if h != 0 { y * 255 / h } else { 0 };
            let r = (26 - (t >> 4)) as u32;
            let g = (35 - (t >> 4)) as u32;
            let b = (64 - (t >> 3)) as u32;
            let col = (r << 16) | (g << 8) | b;
            let bh = if h - y < 8 { h - y } else { 8 };
            if !(cull.on && (y + 8 <= cull.y0 || y >= cull.y1)) {
                trixie_irongfx::fx_fill(desk, 0, y, w, bh, col);
            }
            y += 8;
        }
    }
}

// ===== Topbar =====

/// Topbar completa: gradiente, linhas de brilho/separacao, logo,
/// caixa do relogio (clk ja' formatado pelo servidor) e icone de rede.
pub fn draw_topbar(desk: &mut FxSurface, w_scr: i32, clk: &[u8; 6], net_online: bool, net_connecting: bool) {
    unsafe {
        trixie_irongfx::fx_fill_gradient_v(desk, 0, 0, w_scr, TOPBAR_H, 0x181C26, 0x0F121A);
        trixie_irongfx::fx_fill(desk, 0, 0, w_scr, 1, 0x3A4A5A);
        trixie_irongfx::fx_fill(desk, 0, TOPBAR_H - 1, w_scr, 1, 0x2A3444);
        put_str_shadow(desk, 14, 4, b"TrixieOS\0".as_ptr(), 0xF2F5F8, 0x000000);
        fill_rounded(desk, w_scr - 74, 3, 66, TOPBAR_H - 6, 6, 0x0C0E14);
        put_str_shadow(desk, w_scr - 62, 4, clk.as_ptr(), 0xE8EEF7, 0x000000);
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
        put_str_shadow(desk, x + 28, y + 20, size_str.as_ptr(), 0xE8EEF7, 0x000000);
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
        let border_col = if focused { 0x4A6FA5 } else { 0x2A2E36 };
        trixie_irongfx::fx_fill(desk, wx - 1, wy - 1, ww + 2, wh + 2, border_col);
        let bg = if focused { 0x1A1D24 } else { 0x141821 };
        trixie_irongfx::fx_fill(desk, wx, wy, ww, wh, bg);
        let (top, bottom) = if focused {
            (0x3A4A5A, 0x2A2E36)
        } else {
            (0x2A2E36, 0x1A1E26)
        };
        trixie_irongfx::fx_fill_gradient_v(desk, wx, wy, ww, 32, top, bottom);
        trixie_irongfx::fx_fill(desk, wx, wy + 31, ww, 1, if focused { 0x6AA0FF } else { 0x2A2E36 });
        put_str_shadow(desk, wx + 68, wy + 8, title, 0xF2F5F8, 0x000000);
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
        fill_rounded(desk, dock_x - 1, dock_y - 1, dock_w + 2, DOCK_H + 2, 15, 0x141821);
        fill_rounded(desk, dock_x, dock_y, dock_w, DOCK_H, 14, 0x0C0E14);
        trixie_irongfx::fx_fill(desk, dock_x, dock_y, dock_w, 1, 0x2A3444);
    }
}

/// Brilho de hover sob o icone do slot (56x56 centrado em scx/scy).
pub fn draw_dock_hover(desk: &mut FxSurface, scx: i32, scy: i32) {
    unsafe {
        trixie_irongfx::fx_fill_gradient_v(desk, scx - 28, scy - 28, 56, 56, 0x2A3A4A, 0x1E2A36);
        fill_rounded(desk, scx - 28, scy - 28, 56, 56, 14, 0x000000);
        trixie_irongfx::fx_fill(desk, scx - 28, scy - 28, 56, 1, 0x6AA0FF);
        trixie_irongfx::fx_fill(desk, scx - 28, scy + 27, 56, 1, 0x141821);
    }
}

/// Indicador de app rodando: ponto pulsante abaixo do icone.
/// `blink_on` calculado pelo servidor (sys_ticks).
pub fn draw_running_dot(desk: &mut FxSurface, sx: i32, dock_y: i32, blink_on: bool) {
    let pulse = if blink_on { 0x6AA0FF } else { 0x3A6EA5 };
    unsafe {
        fill_rounded(desk, sx + SLOT_W / 2 - 4, dock_y + DOCK_H - 10, 8, 8, 4, pulse);
        trixie_irongfx::fx_fill(desk, sx + SLOT_W / 2 - 3, dock_y + DOCK_H - 9, 6, 1, 0xFFFFFF);
    }
}

pub fn draw_dock_separator(desk: &mut FxSurface, sx: i32, dock_y: i32) {
    unsafe {
        trixie_irongfx::fx_fill(desk, sx + SLOT_W, dock_y + 8, 1, DOCK_H - 16, 0x1A222C);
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
        trixie_irongfx::fx_fill_gradient_v(desk, 7, TOPBAR_H + 3, 222, menu_h, 0x2A3444, 0x141821);
        fill_rounded(desk, 7, TOPBAR_H + 3, 222, menu_h, 12, 0x0A0C10);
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
            put_str_shadow(desk, 56, iy + 9, label.as_ptr(), if item_hover { 0xFFFFFF } else { 0xE8EEF7 }, 0x000000);
        }
    }
}