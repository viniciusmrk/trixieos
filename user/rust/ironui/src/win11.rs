//! Componentes estilo Windows 11 para a IronUI.
//! Adicionados de forma aditiva para não quebrar apps existentes.
//! Todas as funções são `pub unsafe fn` e desenham em FxSurface.

use crate::gfx::{self, FxSurface};
use crate::theme;
use crate::{lighten, slen};

/// Desenha barra de título estilo Windows 11 com gradiente vertical.
pub unsafe fn draw_titlebar(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
    title: &[u8], active: bool,
) {
    let (top, bottom) = if active {
        (theme::TITLEBAR_ACTIVE, 0x24303D)
    } else {
        (theme::TITLEBAR_INACTIVE, 0x1C2029)
    };
    gfx::fx_fill_gradient_v(desk, x, y, w, h, top, bottom);
    // linha inferior separadora
    gfx::fx_fill(desk, x, y + h - 1, w, 1, if active { 0x5A6B7C } else { 0x3A414E });
    // texto do título
    gfx::fx_text(desk, x + 14, y + (h - 16) / 2, title.as_ptr(), 0xF2F5F8, if active { theme::TITLEBAR_ACTIVE } else { theme::TITLEBAR_INACTIVE });
}

/// Desenha os três botões de janela (fechar/min/max) no ESTILO Windows 11:
/// à ESQUERDA da barra de título, com cores originais:
/// vermelho (fechar), amarelo (minimizar), verde (maximizar).
pub unsafe fn draw_window_buttons(
    desk: *mut FxSurface,
    x: i32, y: i32,
    hover_close: bool, hover_min: bool, hover_max: bool,
) {
    let bw = 36i32; let bh = 24i32; let gap = 4i32;
    let mut cx = x;
    // Minimizar (amarelo)
    let min_col = if hover_min { theme::WINBTN_MIN_HOV } else { theme::WINBTN_MIN };
    gfx::fx_fill_rounded(desk, cx, y, bw, bh, 6, min_col);
    gfx::fx_fill(desk, cx + bw / 2 - 6, y + bh / 2 - 1, 12, 2, 0xFFFFFF);
    cx += bw + gap;
    // Maximizar (verde): contorno de quadrado
    let max_col = if hover_max { theme::WINBTN_MAX_HOV } else { theme::WINBTN_MAX };
    gfx::fx_fill_rounded(desk, cx, y, bw, bh, 6, max_col);
    gfx::fx_fill(desk, cx + 13, y + 6, 10, 2, 0xFFFFFF);
    gfx::fx_fill(desk, cx + 13, y + 16, 10, 2, 0xFFFFFF);
    gfx::fx_fill(desk, cx + 13, y + 6, 2, 12, 0xFFFFFF);
    gfx::fx_fill(desk, cx + 21, y + 6, 2, 12, 0xFFFFFF);
    cx += bw + gap;
    // Fechar (vermelho): "x" diagonal em degraus de 2px
    let close_col = if hover_close { theme::WINBTN_CLOSE_HOV } else { theme::WINBTN_CLOSE };
    gfx::fx_fill_rounded(desk, cx, y, bw, bh, 6, close_col);
    let mut i = 0i32;
    while i < 5 {
        gfx::fx_fill(desk, cx + 13 + i * 2, y + 7 + i * 2, 2, 2, 0xFFFFFF);
        gfx::fx_fill(desk, cx + 21 - i * 2, y + 7 + i * 2, 2, 2, 0xFFFFFF);
        i += 1;
    }
}

/// Largura ocupada pelos 3 botões de janela (`draw_window_buttons`).
pub const WINDOW_BUTTONS_W: i32 = 3 * 36 + 2 * 4;

/// Titlebar Win11 ja com botoes a esquerda e titulo deslocado (sem colisao).
pub unsafe fn draw_titlebar_with_window_buttons(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
    title: &[u8], active: bool,
    hover_close: bool, hover_min: bool, hover_max: bool,
) {
    let (top, bottom) = if active {
        (theme::TITLEBAR_ACTIVE, 0x24303D)
    } else {
        (theme::TITLEBAR_INACTIVE, 0x1C2029)
    };
    gfx::fx_fill_gradient_v(desk, x, y, w, h, top, bottom);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, if active { 0x5A6B7C } else { 0x3A414E });
    draw_window_buttons(desk, x + 8, y + (h - 24) / 2, hover_close, hover_min, hover_max);
    let tx = x + 8 + WINDOW_BUTTONS_W + 10;
    gfx::fx_text(desk, tx, y + (h - 16) / 2, title.as_ptr(), 0xF2F5F8, top);
}

/// Estado do toggle switch.
#[derive(Clone, Copy, Default)]
pub struct ToggleSwitch {
    pub on: bool,
    pub hovered: bool,
}

/// Desenha um toggle switch estilo Windows 11.
pub unsafe fn draw_toggle_switch(
    desk: *mut FxSurface,
    x: i32, y: i32,
    toggle: &mut ToggleSwitch,
) {
    unsafe { draw_toggle_switch_ex(desk, x, y, toggle, false) };
}

/// Variante estendida do toggle switch com estado `disabled` (Win11:
/// trilha cinza com contorno, knob esmaecido, sem hover).
/// Aditiva: `draw_toggle_switch` delega aqui com disabled=false.
pub unsafe fn draw_toggle_switch_ex(
    desk: *mut FxSurface,
    x: i32, y: i32,
    toggle: &mut ToggleSwitch,
    disabled: bool,
) {
    let w = 40i32; let h = 20i32;
    if disabled {
        gfx::fx_fill_rounded_border(desk, x, y, w, h, 10, theme::TOGGLE_OFF, theme::BORDER);
    } else {
        let track = if toggle.on { theme::TOGGLE_ON } else { theme::TOGGLE_OFF };
        let track = if toggle.hovered { lighten(track as i32, 15) as u32 } else { track };
        gfx::fx_fill_rounded(desk, x, y, w, h, 10, track);
    }
    let knob_x = if toggle.on { x + w - 14 } else { x + 2 };
    let knob = if disabled { theme::MUTED } else { theme::TOGGLE_KNOB };
    gfx::fx_fill_rounded(desk, knob_x, y + 2, 14, 14, 7, knob);
}

/// Estado do slider.
#[derive(Clone, Copy, Default)]
pub struct Slider {
    pub value: u32, // 0..100
    pub hovered: bool,
    pub dragging: bool,
}

/// Desenha um slider estilo Windows 11.
pub unsafe fn draw_slider(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32,
    slider: &mut Slider,
) {
    unsafe { draw_slider_ex(desk, x, y, w, slider, false, &[]) };
}

/// Variante estendida do slider com estado `disabled` (Win11: fill/thumb
/// esmaecidos, sem hover) e label opcional desenhado a direita da trilha
/// (quando `label` nao vazio; celula de fundo escura, como draw_label_modern).
/// Aditiva: `draw_slider` delega aqui com disabled=false e label vazio.
pub unsafe fn draw_slider_ex(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32,
    slider: &mut Slider,
    disabled: bool,
    label: &[u8],
) {
    let h = 4i32;
    let track_y = y + 4;
    gfx::fx_fill_rounded(desk, x, track_y, w, h, 2, theme::SLIDER_TRACK);
    let fill_col = if disabled { theme::SCROLL_THUMB } else { theme::SLIDER_FILL };
    let fill_w = ((w as u32 * slider.value / 100) as i32).max(0).min(w);
    if fill_w > 0 {
        gfx::fx_fill_rounded(desk, x, track_y, fill_w, h, 2, fill_col);
    }
    // thumb
    let thumb_x = x + fill_w - 6;
    let thumb_w = 12i32; let thumb_h = 12i32;
    let thumb_y = y + 4 - 4;
    if disabled {
        gfx::fx_fill_rounded_border(desk, thumb_x, thumb_y, thumb_w, thumb_h, 4, theme::MUTED, theme::BORDER);
    } else {
        let thumb_col = if slider.hovered || slider.dragging { lighten(theme::SLIDER_THUMB as i32, 10) as u32 } else { theme::SLIDER_THUMB };
        gfx::fx_fill_rounded(desk, thumb_x, thumb_y, thumb_w, thumb_h, 4, thumb_col);
        gfx::fx_fill(desk, thumb_x, thumb_y, thumb_w, 1, 0xB8C2CC);
    }
    // label opcional a direita da trilha
    if slen(label) > 0 {
        let lfg = if disabled { theme::MUTED } else { theme::TEXT_SOFT };
        gfx::fx_text(desk, x + w + 10, y - 2, label.as_ptr(), lfg, 0x000000);
    }
}

/// Item de sidebar (menu lateral) estilo Windows 11.
/// Selecao Win11: pill arredondada a esquerda + fundo arredondado
/// (selected/hover). `icon` nao vazio e renderizado como glyph/texto
/// (mesma fonte do fx_text); se vazio, mantem o bloco azul antigo.
pub unsafe fn draw_sidebar_item(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
    icon: &[u8], label: &[u8],
    selected: bool, hovered: bool,
) {
    let bg = if selected { theme::LIST_SELECTED } else if hovered { theme::LIST_HOVER } else { 0x000000 };
    if bg != 0 {
        // fundo arredondado (cantos suaves dos itens da sidebar Win11)
        gfx::fx_fill_rounded(desk, x, y, w, h, 4, bg);
    }
    if selected {
        // pill arredondada na borda esquerda (indicador de item atual)
        let ph = (h - 8).max(3).min(h);
        gfx::fx_fill_rounded(desk, x, y + (h - ph) / 2, 3, ph, 1, theme::LIST_SELECTED_TEXT);
    }
    let fg = if selected { theme::LIST_SELECTED_TEXT } else { theme::TEXT };
    // ícone: glyph/texto quando fornecido; bloco colorido apenas como fallback
    if slen(icon) > 0 {
        gfx::fx_text(desk, x + 12, y + (h - 16) / 2, icon.as_ptr(), fg, bg);
    } else {
        gfx::fx_fill(desk, x + 12, y + h / 2 - 6, 16, 12, 0x6AA0FF);
    }
    // label
    gfx::fx_text(desk, x + 36, y + (h - 16) / 2, label.as_ptr(), fg, bg);
}

/// Desenha um tooltip pequeno com borda.
pub unsafe fn draw_tooltip(
    desk: *mut FxSurface,
    x: i32, y: i32,
    text: &[u8],
) {
    let tw = slen(text) as i32 * 8 + 16;
    let th = 20i32;
    gfx::fx_fill_rounded(desk, x, y, tw, th, 6, 0x20242C);
    gfx::fx_fill(desk, x, y, tw, 1, 0x3A3F4A);
    gfx::fx_fill(desk, x, y + th - 1, tw, 1, 0x0A0E14);
    gfx::fx_text(desk, x + 8, y + (th - 16) / 2, text.as_ptr(), 0xEAF0FA, 0x20242C);
}

/// Desenha um painel com efeito acrílico (simulado por borda sutil e fundo escuro).
pub unsafe fn draw_acrylic_panel(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
) {
    // borda externa sutil
    gfx::fx_fill_rounded(desk, x, y, w, h, 10, theme::ACRYLIC_BORDER);
    // fundo interno
    gfx::fx_fill_rounded(desk, x + 1, y + 1, w - 2, h - 2, 9, theme::ACRYLIC_BG);
}

/// Barra de progresso estilo Windows 11 (acrílica).
pub unsafe fn draw_progress_bar_win11(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
    progress: u32, // 0..100
) {
    gfx::fx_fill_rounded(desk, x, y, w, h, h / 2, theme::SLIDER_TRACK);
    if progress > 0 {
        let fw = (w as u32 * progress / 100) as i32;
        if fw > 0 {
            gfx::fx_fill_rounded(desk, x, y, fw.min(w - 2), h, h / 2, theme::SLIDER_FILL);
        }
    }
}

/// Campo de entrada (input) estilo Windows 11 com foco.
pub unsafe fn draw_input_win11(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
    text: &[u8], focused: bool, placeholder: &[u8],
) {
    let border = if focused { 0x0078D7 } else { theme::BORDER };
    let bg = theme::INPUT_BG;
    gfx::fx_fill_rounded(desk, x, y, w, h, 4, bg);
    gfx::fx_fill(desk, x, y, w, 1, border);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, 0x0A0E14);
    gfx::fx_fill(desk, x, y, 1, h, border);
    gfx::fx_fill(desk, x + w - 1, y, 1, h, border);
    let t = if slen(text) > 0 { text } else { placeholder };
    let fg = if slen(text) > 0 { 0xE8EEF7 } else { 0x6B7280 };
    gfx::fx_text(desk, x + 10, y + (h - 16) / 2, t.as_ptr(), fg, bg);
}

/// Botão moderno estilo Windows 11 com texto e ícone opcional.
pub unsafe fn draw_button_win11(
    desk: *mut FxSurface,
    x: i32, y: i32, w: i32, h: i32,
    label: &[u8], primary: bool, hover: bool,
) {
    let (top, bottom, fg) = if primary {
        if hover { (0x6AA0FF, 0x4A90E2, 0xFFFFFF) } else { (0x0078D7, 0x005A9E, 0xFFFFFF) }
    } else {
        if hover { (0x3A3F4A, 0x2A2E36, 0xE8EEF7) } else { (0x2A2E36, 0x1E222A, 0xB8C2CC) }
    };
    gfx::fx_fill_rounded(desk, x, y, w, h, 6, top);
    gfx::fx_fill(desk, x, y, w, 1, lighten(top as i32, 30) as u32);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, gfx_darken_local(bottom, 40));
    gfx::fx_fill(desk, x, y, 1, h, lighten(top as i32, 30) as u32);
    gfx::fx_fill(desk, x + w - 1, y, 1, h, gfx_darken_local(bottom, 40));
    let tw = slen(label) as i32 * 8;
    let tx = x + (w - tw) / 2;
    let ty = y + (h - 16) / 2;
    gfx::fx_text(desk, tx, ty, label.as_ptr(), fg, top);
}

fn gfx_darken_local(c: u32, d: i32) -> u32 {
    let r = (((c >> 16) & 0xFF) as i32 - d).clamp(0, 255) as u32;
    let g = (((c >> 8) & 0xFF) as i32 - d).clamp(0, 255) as u32;
    let b = ((c & 0xFF) as i32 - d).clamp(0, 255) as u32;
    (r << 16) | (g << 8) | b
}
