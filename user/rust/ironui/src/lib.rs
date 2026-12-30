#![no_std]
//! IronUI - framework minimo para apps TrixieOS (Rust no_std + IronGFX).
//! Fornece syscalls, eventos e helpers de UI para reduzir boilerplate.
extern crate alloc;

pub use trixie_irongfx as gfx;
pub use ironc; // compressao (deflate/gzip/zlib) reexportada p/ os apps
pub use gfx::{FxSurface, FxRect, FxCaps};
pub use rt0::{argc, args, argv_raw};
pub use theme::{
    COL_BG, COL_PANEL, COL_TEXT, COL_TEXT2, COL_DIM, COL_ACCENT, COL_ACCENT_D, COL_BORDER,
    COL_HOVER, COL_TRACK, COL_MUTED, COL_OK, COL_DANGER,
    // Win11
    ACRYLIC_BG, ACRYLIC_BORDER, TITLEBAR_ACTIVE, TITLEBAR_INACTIVE,
    WINBTN_CLOSE, WINBTN_CLOSE_HOV, WINBTN_MIN, WINBTN_MIN_HOV, WINBTN_MAX, WINBTN_MAX_HOV,
    TOGGLE_ON, TOGGLE_OFF, TOGGLE_KNOB, SLIDER_TRACK, SLIDER_FILL, SLIDER_THUMB,
    LIST_SELECTED, LIST_SELECTED_TEXT, LIST_HOVER,
    SCROLL_TRACK, SCROLL_THUMB_WIN11,
};
pub use win11::{
    draw_titlebar, draw_titlebar_with_window_buttons, draw_window_buttons,
    draw_toggle_switch, draw_toggle_switch_ex, draw_slider, draw_slider_ex,
    draw_sidebar_item, draw_tooltip, draw_acrylic_panel, draw_progress_bar_win11,
    draw_input_win11, draw_button_win11,
    ToggleSwitch, Slider, WINDOW_BUTTONS_W,
};

pub mod heap;
pub mod rt0;
pub mod widgets;
pub mod theme;
pub mod net;
pub mod url;
pub mod tls;
pub mod win11;

use core::arch::asm;

#[inline(always)]
pub unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64, a4: i64, a5: i64, a6: i64) -> i64 {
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

/// Sai do processo. `code` é propagado no a1 (kernel pode ignorar hoje; forward-compat).
/// Nunca usa `hlt` (privilegiado em ring3): spin com `pause` (yield seguro) se o kernel
/// não terminar a tarefa imediatamente.
pub unsafe fn sys_exit_code(code: i64) -> ! {
    unsafe { sc(0, code, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("pause", options(nomem, nostack)) };
    }
}

/// Sai do processo com código 0. Mantém API existente.
pub unsafe fn sys_exit() -> ! {
    unsafe { sys_exit_code(0) }
}

/// Handler de panic comum (runtime mínimo): loga mensagem fixa no canal de console/serial
/// (se disponível) e encerra com código 1. Seguro em ring3 (sem `hlt`).
pub unsafe fn handle_panic(_info: &core::panic::PanicInfo) -> ! {
    // Melhor esforço: syscall de escrita de string (a1 = ptr C-string).
    let msg = b"[PANIC] user app abort\0";
    unsafe { sys_write_str(msg.as_ptr()) };
    unsafe { sys_exit_code(1) }
}

/// Panic handler opcional centralizado. Ative com `feature = "panic_handler"` no app
/// que quiser usar o runtime comum do ironui (evita duplicar handler por app).
#[cfg(feature = "panic_handler")]
#[panic_handler]
fn _ironui_panic(info: &core::panic::PanicInfo) -> ! {
    unsafe { handle_panic(info) }
}
pub unsafe fn sys_sleep(ms: i64) { unsafe { sc(17, ms, 0, 0, 0, 0, 0) }; }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct FbInfo { pub w: u32, pub h: u32, pub pitch: u32, pub bpp: u32 }
pub unsafe fn sys_fb_info(o: &mut FbInfo) -> i64 { unsafe { sc(10, o as *mut FbInfo as i64, 0, 0, 0, 0, 0) } }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Event { pub ty: i32, pub key: i32, pub mx: i32, pub my: i32, pub mb: i32 }
pub unsafe fn sys_get_event(e: &mut Event) -> i64 { unsafe { sc(16, e as *mut Event as i64, 0, 0, 0, 0, 0) } }

pub fn slen(s: &[u8]) -> usize { let mut n=0; while n < s.len() && s[n] != 0 { n+=1; } n }

#[derive(Clone, Copy, Default)]
pub struct InputState { pub mx:i32, pub my:i32, pub mb:i32, pub last_mb:i32, pub key:i32 }
impl InputState {
    pub unsafe fn poll(&mut self) {
        self.key = 0;
        let mut ev = Event::default();
        loop {
            let r = sys_get_event(&mut ev);
            if ev.ty == 1 { self.key = ev.key; }
            self.mx = ev.mx; self.my = ev.my; self.mb = ev.mb;
            if r != 1 { break; }
        }
    }
    pub fn clicked(&self) -> bool { (self.mb & 1) != 0 && (self.last_mb & 1) == 0 }
    pub fn end_frame(&mut self) { self.last_mb = self.mb; }
    pub fn hit(&self, x:i32,y:i32,w:i32,h:i32) -> bool { self.mx>=x && self.mx < x+w && self.my>=y && self.my<y+h }
}

pub fn lighten(c:i32, d:i32)->i32 {
    let r = (((c>>16)&0xFF)+d).min(255);
    let g = (((c>>8)&0xFF)+d).min(255);
    let b = ((c&0xFF)+d).min(255);
    (r<<16)|(g<<8)|b
}

pub unsafe fn draw_button(desk:&mut FxSurface, x:i32,y:i32,w:i32,h:i32,label:*const u8,bg:i32,fg:i32,hover:bool) {
    let bg2 = if hover { lighten(bg, 20) } else { bg };
    gfx::fx_fill_rounded_border(desk, x,y,w,h,8,bg2 as u32, if hover {0x6AA0FFu32} else {0x3A4A66u32});
    gfx::fx_text(desk, x+10, y + (h-16)/2, label, fg as u32, bg2 as u32);
}

pub unsafe fn draw_label(desk:&mut FxSurface, x:i32,y:i32,text:*const u8,fg:i32,bg:i32) {
    gfx::fx_text(desk,x,y,text,fg as u32,bg as u32);
}

pub fn rgba_hex(c: u32) -> u32 { c }

#[derive(Clone, Copy, Default)]
pub struct Rect { pub x:i32, pub y:i32, pub w:i32, pub h:i32 }
impl Rect {
    pub fn contains(&self, mx:i32, my:i32)->bool { mx>=self.x && mx<self.x+self.w && my>=self.y && my<self.y+self.h }
}

pub unsafe fn fill_rect(desk:&mut FxSurface, r:Rect, color:u32) {
    gfx::fx_fill(desk, r.x, r.y, r.w, r.h, color);
}

pub unsafe fn text(desk:&mut FxSurface, x:i32, y:i32, s:*const u8, fg:u32, bg:u32) {
    gfx::fx_text(desk,x,y,s,fg,bg);
}

/// Copia string bytes para buffer NUL-terminado.
pub fn cstr(src:&[u8], dst:&mut [u8]) -> *const u8 {
    let n = src.len().min(dst.len().saturating_sub(1));
    dst[..n].copy_from_slice(&src[..n]);
    dst[n]=0;
    dst.as_ptr()
}

// ---------- syscalls comuns de app ----------
pub unsafe fn sys_ticks() -> i64 { unsafe { sc(18, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_wall_seconds() -> i64 { unsafe { sc(79, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_meminfo() -> u64 { unsafe { sc(69, 0, 0, 0, 0, 0, 0) as u64 } }
pub unsafe fn sys_launch_gui(path: &[u8], title: &[u8]) -> i64 { unsafe { sc(47, path.as_ptr() as i64, title.as_ptr() as i64, 0, 0, 0, 0) } }
pub unsafe fn sys_write_str(s: *const u8) -> i64 { unsafe { sc(1, s as i64, 0, 0, 0, 0, 0) } }

pub unsafe fn sys_vfs_read(path: &[u8], buf: &mut [u8]) -> i64 { unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) } }
pub unsafe fn sys_vfs_read_at(path: &[u8], buf: &mut [u8], off: u64) -> i64 { unsafe { sc(75, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, off as i64, 0, 0) } }
pub unsafe fn sys_vfs_write(path: &[u8], buf: &[u8]) -> i64 { unsafe { sc(31, path.as_ptr() as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) } }
pub unsafe fn sys_vfs_stat(path: &[u8], size_out: &mut u32, ty_out: &mut u32) -> i64 { unsafe { sc(33, path.as_ptr() as i64, size_out as *mut u32 as i64, ty_out as *mut u32 as i64, 0, 0, 0) } }

// Audio (syscalls 136-144)
pub unsafe fn sys_audio_write(ptr: *const u8, len: i32) -> i64 { unsafe { sc(144, ptr as i64, len as i64, 0, 0, 0, 0) } }
pub unsafe fn sys_audio_setvol(v: i32) -> i64 { unsafe { sc(136, v as i64, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_audio_getvol() -> i64 { unsafe { sc(137, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_audio_setmute(m: i32) -> i64 { unsafe { sc(138, m as i64, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_audio_getmute() -> i64 { unsafe { sc(139, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_audio_stop() -> i64 { unsafe { sc(147, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_audio_set_format(rate:i32,channels:i32,bits:i32)->i64 { unsafe { sc(148, rate as i64, channels as i64, bits as i64, 0, 0, 0) } }

// Fullscreen real (syscall 145/146)
pub unsafe fn sys_win_fullscreen_req() -> i64 { unsafe { sc(145, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_win_fullscreen_poll() -> i64 { unsafe { sc(146, 0, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_open(path: &[u8], flags: i32) -> i64 { unsafe { sc(50, path.as_ptr() as i64, flags as i64, 0, 0, 0, 0) } }
pub unsafe fn sys_close(fd: i32) -> i64 { unsafe { sc(51, fd as i64, 0, 0, 0, 0, 0) } }
pub unsafe fn sys_read(fd: i32, buf: &mut [u8]) -> i64 { unsafe { sc(52, fd as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) } }
pub unsafe fn sys_write_fd(fd: i32, buf: &[u8]) -> i64 { unsafe { sc(53, fd as i64, buf.as_ptr() as i64, buf.len() as i64, 0, 0, 0) } }

#[repr(C)]
#[derive(Clone, Copy)]
pub struct VfsNode { pub name: [u8;64], pub inode: u32, pub ty: u8, pub size: u32 }
pub unsafe fn sys_vfs_list(path: &[u8], buf: &mut [VfsNode]) -> i64 { unsafe { sc(32, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) } }

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct NetInfo {
    pub ip: u32, pub mask: u32, pub gw: u32, pub dns: u32,
    pub mac: [u8;6], pub link: u8, pub drv: u8, pub dhcp: u8, pub rsv: u8,
    pub rx_pkts: u32, pub tx_pkts: u32, pub rx_bytes: u32, pub tx_bytes: u32,
    pub dns2: u32,
}
pub unsafe fn sys_net_info(out: &mut NetInfo) -> i64 { unsafe { sc(120, out as *mut NetInfo as i64, 0, 0, 0, 0, 0) } }

// ---------- helpers de string (os mesmos que todo app repetia) ----------
/// Copia `src` para `dst` garantindo terminacao NUL.
pub fn scpy(dst: &mut [u8], src: &[u8]) {
    if dst.is_empty() { return; }
    let n = src.len().min(dst.len()-1);
    dst[..n].copy_from_slice(&src[..n]);
    dst[n]=0;
}
/// Anexa `src` ao fim da string NUL-terminada em `dst`.
pub fn scat(dst: &mut [u8], src: &[u8]) {
    let mut n = slen(dst);
    for &c in src { if n < dst.len().saturating_sub(1) { dst[n]=c; n+=1; } }
    if !dst.is_empty() { dst[n]=0; }
}
/// Decimal sem sinal em `b` (com NUL), como o u2s dos apps.
pub fn u2s(mut v: u32, b: &mut [u8]) {
    if b.is_empty() { return; }
    if v == 0 { b[0]=b'0'; if b.len()>1 { b[1]=0; } return; }
    let mut t=[0u8;16]; let mut i=0usize;
    while v>0 { t[i]=b'0'+(v%10) as u8; i+=1; v/=10; }
    let n=i.min(b.len()-1);
    for k in 0..n { b[k]=t[i-1-k]; }
    b[n]=0;
}

// ========================================================================
// Componentes modernos de UI para apps TrixieOS
// ========================================================================

use core::slice;

/// Desenha um card moderno com sombra suave e borda sutil.
pub unsafe fn draw_card(desk:*mut gfx::FxSurface, x:i32, y:i32, w:i32, h:i32, hover:bool) {
    let shadow_col = 0x0A0C0Eu32;
    let bg_col = if hover { 0x2E3440 } else { 0x252A33 };
    let border_col = if hover { 0x4A5568 } else { 0x333A45 };

    // Sombra suave (4 camadas)
    for k in 1..=4 {
        let a = (4 - k + 1) * 40; // alpha decrescente
        let exp = k * 2;
        let rx = x - exp / 2;
        let ry = y + exp / 2;
        let rw = w + exp;
        let rh = h + exp;
        let r = 8 + exp / 2;
        fill_rounded_alpha(desk, rx, ry, rw, rh, r, shadow_col, a);
    }
    // Fundo do card
    gfx::fx_fill_rounded(desk, x, y, w, h, 8, bg_col);
    // Borda superior sutil
    gfx::fx_fill(desk, x, y, w, 1, border_col);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, 0x141821);
    gfx::fx_fill(desk, x, y, 1, h, border_col);
    gfx::fx_fill(desk, x + w - 1, y, 1, h, border_col);
}

/// Painel de cabeçalho de janela/app com gradiente e titulo.
pub unsafe fn draw_header(desk:*mut gfx::FxSurface, x:i32, y:i32, w:i32, h:i32, title:&[u8], active:bool) {
    let (top, bottom) = if active {
        (lighten(theme::TOGGLE_ON as i32, 20) as u32, gfx_darken(theme::TOGGLE_ON, 30))
    } else {
        (0x3A3F4Au32, 0x2A2E36u32)
    };
    gfx::fx_fill_gradient_v(desk, x, y, w, h, top, bottom);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, if active { lighten(theme::TOGGLE_ON as i32, 35) as u32 } else { 0x3A3F4A });
    gfx::fx_text(desk, x + 14, y + (h - 16) / 2, title.as_ptr(), 0xF2F5F8, if active { top } else { 0x3A3F4A });
}

/// Botão moderno com gradiente, borda e texto centralizado.
pub unsafe fn draw_button_modern(
    desk:*mut gfx::FxSurface, x:i32, y:i32, w:i32, h:i32,
    label:&[u8], primary:bool, hover:bool,
) {
    let (top, bottom, fg) = if primary {
        let accent = theme::TOGGLE_ON; // Win11 accent 0x0078D7
        if hover { (lighten(accent as i32, 25) as u32, accent, 0xFFFFFFu32) }
        else { (accent, gfx_darken(accent, 35), 0xFFFFFFu32) }
    } else {
        if hover { (0x3A3F4Au32, 0x2A2E36u32, 0xE8EEF7u32) }
        else { (0x2A2E36u32, 0x1E222Au32, 0xB8C2CCu32) }
    };
    gfx::fx_fill_rounded(desk, x, y, w, h, 8, top);
    gfx::fx_fill(desk, x, y, w, 1, lighten(top as i32, 30) as u32);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, gfx_darken(bottom, 40));
    gfx::fx_fill(desk, x, y, 1, h, lighten(top as i32, 30) as u32);
    gfx::fx_fill(desk, x + w - 1, y, 1, h, gfx_darken(bottom, 40));

    let tw = slen(label) as i32 * 8;
    let tx = x + (w - tw) / 2;
    let ty = y + (h - 16) / 2;
    gfx::fx_text(desk, tx, ty, label.as_ptr(), fg, top);
}

/// Campo de entrada (input) moderno com borda e placeholder.
pub unsafe fn draw_input(
    desk:*mut gfx::FxSurface, x:i32, y:i32, w:i32, h:i32,
    text:&[u8], focused:bool, placeholder:&[u8],
) {
    let border = if focused { 0x6AA0FF } else { 0x3A3F4A };
    let bg = 0x1A1E26;
    gfx::fx_fill_rounded(desk, x, y, w, h, 6, bg);
    gfx::fx_fill(desk, x, y, w, 1, border);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, 0x141821);
    gfx::fx_fill(desk, x, y, 1, h, border);
    gfx::fx_fill(desk, x + w - 1, y, 1, h, 0x141821);

    let t = if slen(text) > 0 { text } else { placeholder };
    let fg = if slen(text) > 0 { 0xE8EEF7 } else { 0x6B7280 };
    gfx::fx_text(desk, x + 12, y + (h - 16) / 2, t.as_ptr(), fg, bg);
}

/// Label com texto e cor.
pub unsafe fn draw_label_modern(
    desk:*mut gfx::FxSurface, x:i32, y:i32, text:&[u8], fg:u32, muted:bool,
) {
    let col = if muted { 0x8A94A6 } else { fg };
    gfx::fx_text(desk, x, y, text.as_ptr(), col, 0x000000);
}

/// Barra de progresso moderna.
pub unsafe fn draw_progress_bar(
    desk:*mut gfx::FxSurface, x:i32, y:i32, w:i32, h:i32, progress:u32, // 0..100
) {
    let bg = 0x1A1E26;
    let fill_col = 0x4A90E2;
    gfx::fx_fill_rounded(desk, x, y, w, h, h / 2, bg);
    if progress > 0 {
        let fw = (w as u32 * progress / 100) as i32;
        if fw > 0 {
            gfx::fx_fill_rounded(desk, x, y, fw.min(w - 2), h, h / 2, fill_col);
            gfx::fx_fill(desk, x, y, fw.min(w - 2), 1, lighten(fill_col as i32, 30) as u32);
        }
    }
    gfx::fx_fill(desk, x, y, w, 1, 0x2A3444);
    gfx::fx_fill(desk, x, y + h - 1, w, 1, 0x0A0E14);
}

/// Escurece uma cor RGB.
fn gfx_darken(c: u32, d: i32) -> u32 {
    let r = (((c >> 16) & 0xFF) as i32 - d).clamp(0, 255) as u32;
    let g = (((c >> 8) & 0xFF) as i32 - d).clamp(0, 255) as u32;
    let b = ((c & 0xFF) as i32 - d).clamp(0, 255) as u32;
    (r << 16) | (g << 8) | b
}

/// Preenche retangulo arredondado com alpha (simulado por mistura de cor).
unsafe fn fill_rounded_alpha(
    desk:*mut gfx::FxSurface, x:i32, y:i32, w:i32, h:i32, r_in:i32, rgb:u32, alpha:i32,
) {
    if alpha <= 0 || w <= 0 || h <= 0 { return; }
    let r = local_rounded_clamp(r_in, w, h);
    let sr = ((rgb >> 16) & 0xFF) as u32;
    let sg = ((rgb >> 8) & 0xFF) as u32;
    let sb = (rgb & 0xFF) as u32;
    if h - 2 * r > 0 {
        let mut yy = y + r;
        while yy < y + h - r {
            gfx::fx_fill(desk, x, yy, w, 1, mix_alpha(sr, sg, sb, alpha));
            yy += 1;
        }
    }
    for row in 0..r {
        let inset = local_rounded_inset(r, row);
        if w - 2 * inset > 0 {
            let yy1 = y + row;
            let yy2 = y + h - 1 - row;
            gfx::fx_fill(desk, x + inset, yy1, w - 2 * inset, 1, mix_alpha(sr, sg, sb, alpha));
            gfx::fx_fill(desk, x + inset, yy2, w - 2 * inset, 1, mix_alpha(sr, sg, sb, alpha));
        }
    }
}

/// Clamp local para raio arredondado.
fn local_rounded_clamp(r: i32, w: i32, h: i32) -> i32 {
    let mut r = r;
    if r > w / 2 { r = w / 2; }
    if r > h / 2 { r = h / 2; }
    r
}

/// Inset local do canto arredondado.
fn local_rounded_inset(r: i32, row: i32) -> i32 {
    let dy = (r - row) as i64;
    let v = (r as i64) * (r as i64) - dy * dy;
    let mut s: i64 = 0;
    while (s + 1) * (s + 1) <= v { s += 1; }
    r - s as i32
}

/// Mistura cor com alpha aproximado (sobre fundo escuro).
fn mix_alpha(r: u32, g: u32, b: u32, alpha: i32) -> u32 {
    let a = alpha.clamp(0, 255) as u32;
    let fr = (r * a + 0x1A * (255 - a)) / 255;
    let fg = (g * a + 0x1E * (255 - a)) / 255;
    let fb = (b * a + 0x26 * (255 - a)) / 255;
    (fr << 16) | (fg << 8) | fb
}

/// Retangulo com dados de estado para componentes.
#[derive(Clone, Copy, Default)]
pub struct StateRect { pub hovered: bool, pub pressed: bool, pub focused: bool }

/// Obtém o tamanho de uma string NUL-terminada apontada por um ponteiro.
pub unsafe fn cstr_len_ptr(p: *const u8) -> usize {
    if p.is_null() { return 0; }
    let s = slice::from_raw_parts(p, 4096);
    slen(&s)
}

/// Converte um ponteiro NUL-terminado para slice (com limite de segurança).
pub unsafe fn cstr_to_slice(p: *const u8, max: usize) -> &'static [u8] {
    if p.is_null() { return &[]; }
    let len = cstr_len_ptr(p).min(max);
    slice::from_raw_parts(p, len)
}
