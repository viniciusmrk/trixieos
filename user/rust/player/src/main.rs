//! Player do TrixieOS — fila de midia por pasta, tema Windows 11.
//!
//! Seleciona uma pasta (seletor proprio), varre os arquivos de midia
//! dela para a fila e reproduz: WAV (PCM 16 bits) via syscall 144
//! (audio_write -> op do driver HDA, DMA ciclico). MP3/MP4/AVI/MOV
//! aparecem na fila mas sao marcados "nao suportado ainda" ate os
//! decoders entrarem (MP3 via port minimp3; AVI/MJPEG depois).
//! MP4/H.264 e projeto separado, fora do escopo atual.
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};

mod mp4;

extern "C" {
    fn mp3_decode_all(
        inp: *const u8, in_len: i32,
        out: *mut i16, out_max_samples: i32,
        out_rate: *mut i32, out_channels: *mut i32,
    ) -> i32;
}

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
unsafe fn sys_exit() -> ! {
    unsafe { sc(0, 0, 0, 0, 0, 0, 0) };
    loop { unsafe { asm!("hlt") } }
}
#[repr(C)]
struct FbInfo { w: u32, h: u32, pitch: u32, bpp: u32 }
unsafe fn sys_fb_info(o: &mut FbInfo) -> i64 { unsafe { sc(10, o as *mut FbInfo as i64, 0, 0, 0, 0, 0) } }
#[repr(C)]
struct AppEvent { ty: i32, key: i32, mx: i32, my: i32, mb: i32 }
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 { unsafe { sc(16, e as *mut AppEvent as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_sleep(ms: i64) { unsafe { sc(17, ms, 0, 0, 0, 0, 0) }; }
unsafe fn sys_ticks() -> i64 { unsafe { sc(18, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_vfs_read(path: &[u8], buf: &mut [u8]) -> i64 {
    unsafe { sc(30, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, 0, 0, 0) }
}
unsafe fn sys_vfs_read_at(path: &[u8], buf: &mut [u8], off: usize) -> i64 {
    unsafe { sc(75, path.as_ptr() as i64, buf.as_mut_ptr() as i64, buf.len() as i64, off as i64, 0, 0) }
}
unsafe fn sys_sbrk(inc: i64) -> i64 { unsafe { sc(48, inc, 0, 0, 0, 0, 0) } }
#[repr(C)]
#[derive(Clone, Copy)]
struct VfsNode { name: [u8; 64], inode: u32, ty: u8, size: u32 }
unsafe fn sys_vfs_list(path: &[u8], buf: &mut [VfsNode], max: i32) -> i64 {
    unsafe { sc(32, path.as_ptr() as i64, buf.as_mut_ptr() as i64, max as i64, 0, 0, 0) }
}
unsafe fn sys_audio_write(ptr: *const u8, len: i32) -> i64 { unsafe { sc(144, ptr as i64, len as i64, 0, 0, 0, 0) } }
unsafe fn sys_audio_setvol(v: i32) -> i64 { unsafe { sc(136, v as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_audio_getvol() -> i64 { unsafe { sc(137, 0, 0, 0, 0, 0, 0) } }
unsafe fn sys_audio_setmute(m: i32) -> i64 { unsafe { sc(138, m as i64, 0, 0, 0, 0, 0) } }
unsafe fn sys_audio_getmute() -> i64 { unsafe { sc(139, 0, 0, 0, 0, 0, 0) } }

unsafe fn sys_win_fullscreen_req() -> i64 { unsafe { sc(145, 0, 0, 0, 0, 0, 0) } }

// ---------- helpers ----------
fn slen(s: &[u8]) -> i32 {
    let mut n = 0;
    while n < s.len() as i32 && s[n as usize] != 0 { n += 1; }
    n
}
fn scat(d: &mut [u8], src: &[u8]) {
    let mut i = slen(d) as usize;
    let mut j = 0;
    while j < src.len() && src[j] != 0 && i < d.len() - 1 {
        d[i] = src[j];
        i += 1; j += 1;
    }
    d[i] = 0;
}
fn scpy(d: &mut [u8], s: &[u8]) {
    if d.is_empty() { return; }
    let mut i = 0;
    while i < s.len() && s[i] != 0 && i < d.len() - 1 { d[i] = s[i]; i += 1; }
    d[i] = 0;
}
fn u2s(v: u32, b: &mut [u8]) {
    let mut t = [0u8; 16];
    let mut i = 0;
    let mut v = v;
    if v == 0 { b[0] = b'0'; b[1] = 0; return; }
    while v > 0 { t[i] = b'0' + (v % 10) as u8; i += 1; v /= 10; }
    let mut j = 0;
    while i > 0 { i -= 1; b[j] = t[i]; j += 1; }
    b[j] = 0;
}
fn inr(mx: i32, my: i32, x: i32, y: i32, w: i32, h: i32) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}
fn ends_ext(name: &[u8], ext: &[u8]) -> bool {
    let nl = slen(name) as usize;
    let el = ext.len();
    if nl <= el { return false; }
    let mut k = 0;
    while k < el {
        let a = name[nl - el + k];
        let b = ext[k];
        let a = if a >= b'A' && a <= b'Z' { a + 32 } else { a };
        let bb = if b >= b'A' && b <= b'Z' { b + 32 } else { b };
        if a != bb { return false; }
        k += 1;
    }
    true
}
fn is_media(name: &[u8]) -> bool {
    ends_ext(name, b".wav") || ends_ext(name, b".mp3") || ends_ext(name, b".mp4")
        || ends_ext(name, b".avi") || ends_ext(name, b".mov") || ends_ext(name, b".mkv")
        || ends_ext(name, b".flac") || ends_ext(name, b".ogg")
}
fn name_cmp(a: &[u8], b: &[u8]) -> i32 {
    let mut i = 0usize;
    loop {
        let ca = if i < a.len() { a[i] } else { 0 };
        let cb = if i < b.len() { b[i] } else { 0 };
        if ca != cb { return ca as i32 - cb as i32; }
        if ca == 0 { return 0; }
        i += 1;
    }
}
fn trunc2(d: &mut [u8], maxc: i32) {
    if maxc >= 2 && slen(d) > maxc {
        d[(maxc - 2) as usize] = b'.';
        d[(maxc - 1) as usize] = b'.';
        d[maxc as usize] = 0;
    }
}

// ---------- paleta/layout Windows 11 ----------
const COL_BG: u32 = 0x202020;
const COL_PANEL: u32 = 0x1B1B1B;
const COL_CARD: u32 = 0x272727;
const COL_CARD2: u32 = 0x2D2D2D;
const COL_TEXT: u32 = 0xFFFFFF;
const COL_TEXT2: u32 = 0xC8C8C8;
const COL_DIM: u32 = 0x9D9D9D;
const COL_ACCENT: u32 = 0x4CC2FF;
const COL_ACCENT_D: u32 = 0x2B7CD3;
const COL_BORDER: u32 = 0x3D3D3D;
const COL_HOVER: u32 = 0x383838;
const COL_TRACK: u32 = 0x464646;
const QPANEL_W: i32 = 300;
const QMAX: usize = 64;

// buffers alocados dinamicamente via sbrk (sem heap de usuario no TrixieOS,
// o sbrk do kernel mapeia paginas eager). Inicializados em 0; setados no
// inicio de _start() com alocacoes grandes para fonte e PCM decodificado.
static mut HEAP_DATA: *mut u8 = core::ptr::null_mut();
static mut HEAP_DATA_CAP: usize = 0;
static mut HEAP_PCM: *mut u8 = core::ptr::null_mut();
static mut HEAP_PCM_CAP: usize = 0;

fn heap_alloc(size: usize) -> *mut u8 {
    unsafe {
        let ptr = sys_sbrk(size as i64);
        if ptr == u64::MAX as i64 {
            core::ptr::null_mut()
        } else {
            ptr as *mut u8
        }
    }
}

/// Slice mutável sobre o buffer de fonte alocado no heap (32 MB).
fn data_slice() -> &'static mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(HEAP_DATA, HEAP_DATA_CAP) }
}

/// Slice mutável sobre o buffer de PCM decodificado alocado no heap (8 MB).
fn pcm_slice() -> &'static mut [u8] {
    unsafe { core::slice::from_raw_parts_mut(HEAP_PCM, HEAP_PCM_CAP) }
}

const ZERO_SURFACE: FxSurface = FxSurface {
    base: core::ptr::null_mut(), w: 0, h: 0, pitch: 0, bpp: 4, gen: 0, mapped: 0,
    gpu: 0, kind: 2, handle: 0, format: 0, clip_on: 0, cx: 0, cy: 0, cw: 0, ch: 0,
    pend: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16], npend: 0,
    cur: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16], ncur: 0,
    dmg_on: 0, dx0: 0, dy0: 0, dx1: 0, dy1: 0, cur_on: 0, ux0: 0, uy0: 0, ux1: 0, uy1: 0,
};

unsafe fn txt(s: &mut FxSurface, x: i32, y: i32, t: &[u8], fg: u32, bg: u32) {
    trixie_irongfx::fx_text_scaled(s, x, y, t.as_ptr(), fg, bg, 1);
}
unsafe fn btn(s: &mut FxSurface, x: i32, y: i32, w: i32, h: i32, label: &[u8], primary: bool, hov: bool) {
    let fill = if primary { if hov { 0x3D8CE8 } else { COL_ACCENT_D } }
        else if hov { COL_HOVER } else { COL_CARD2 };
    if primary {
        trixie_irongfx::fx_fill_rounded(s, x, y, w, h, 6, fill);
    } else {
        trixie_irongfx::fx_fill_rounded(s, x, y, w, h, 6, COL_BORDER);
        trixie_irongfx::fx_fill_rounded(s, x + 1, y + 1, w - 2, h - 2, 5, fill);
    }
    trixie_irongfx::fx_text_scaled(s, x + (w - slen(label) * 8) / 2, y + (h - 16) / 2, label.as_ptr(), 0xFFFFFF, fill, 1);
}

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut fxs);

        let mut status = [0u8; 80];
        scpy(&mut status, b"Escolha uma pasta para montar a fila\0");

        // aloca buffers de heap dinamicamente via sbrk (kernel mapeia paginas eager)
        const DATA_CAP: usize = 32 * 1024 * 1024; // 32 MB para fonte de audio/video
        const PCM_CAP: usize = 8 * 1024 * 1024;   // 8 MB para PCM decodificado
        HEAP_DATA = heap_alloc(DATA_CAP);
        HEAP_DATA_CAP = DATA_CAP;
        HEAP_PCM = heap_alloc(PCM_CAP);
        HEAP_PCM_CAP = PCM_CAP;
        if HEAP_DATA.is_null() || HEAP_PCM.is_null() {
            scpy(&mut status, b"Falha ao alocar memoria\0");
            sys_exit();
        }

        // fila de midia
        let mut q_names = [[0u8; 64]; QMAX];
        let mut q_paths = [[0u8; 160]; QMAX];
        let mut q_n = 0i32;
        let mut sel = -1i32;
        // reproducao
        let mut playing = false;
        let mut fmt_ok = false;
        let mut data_off = 0usize;
        let mut data_len = 0usize;
        let mut pos = 0usize;
        let mut channels = 2i32;
        let mut rate = 48000i32;
        let mut play_pcm: bool = false; // true => toca do heap de PCM
        let mut last_tick = sys_ticks();
        let mut repeat = 0i32; // 0 off, 1 all, 2 one
        let mut vol = { let v = sys_audio_getvol(); if v < 0 || v > 100 { 70 } else { v as i32 } };
        let mut muted = sys_audio_getmute() != 0;
        // parser MP4 (detecta faixas, nao decodifica AAC/H.264 ainda)
        let mut mp4_file = mp4::Mp4File::new();
        // seletor de pasta
        let mut pick_open = false;
        let mut pick_path = [0u8; 256];
        pick_path[0] = b'/';
        let mut pick_entries = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 64];
        let mut pick_n = 0i32;
        let mut pick_scroll = 0i32;
        let mut fullscreen = false;
        let refresh = |entries: &mut [VfsNode; 64], n_out: &mut i32, path: &[u8; 256]| {
            let mut raw = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 64];
            let n = sys_vfs_list(path, &mut raw, 64);
            let mut c = 0i32;
            if n > 0 {
                let mut i = 0i32;
                while (i as i64) < n && c < 64 {
                    let nm = &raw[i as usize].name;
                    let dot = nm[0] == b'.' && (nm[1] == 0 || (nm[1] == b'.' && nm[2] == 0));
                    if !dot {
                        entries[c as usize] = raw[i as usize];
                        c += 1;
                    }
                    i += 1;
                }
            }
            *n_out = c;
        };
        refresh(&mut pick_entries, &mut pick_n, &pick_path);

        let mut prev_mb = 0i32;
        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let (sw, sh) = (fxs.w as i32, fxs.h as i32);
            let (w, h) = if sw > 0 && sh > 0 { (sw, sh) }
                else if fb.w > 0 && fb.h > 0 { (fb.w as i32, fb.h as i32) }
                else { (800, 600) };
            let qpw = ((w * 2) / 5).clamp(200, 300);
            let (cx0, cw) = if fullscreen { (0i32, w - 24) } else { (qpw, w - qpw - 24) };

            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let (mut key, mut mx, mut my, mut mb) = (0i32, 0i32, 0i32, 0i32);
            loop {
                let eret = sys_get_event(&mut ev);
                if ev.ty == 1 { key = ev.key; }
                mx = ev.mx; my = ev.my; mb = ev.mb;
                if eret != 1 { break; }
            }
            let lclick = (mb & 1) != 0 && (prev_mb & 1) == 0;
            prev_mb = mb;

            // ---------- acoes sobre a fila/pasta ----------
            // (closures nao podem capturar &mut facilmente: inline abaixo)
            if lclick && pick_open {
                let mw = 520i32; let mh = 340i32;
                let px0 = (w - mw) / 2; let py0 = (h - mh) / 2;
                if inr(mx, my, px0 + mw - 30, py0 + 5, 24, 20) {
                    pick_open = false;
                } else if inr(mx, my, px0 + mw - 62, py0 + 40, 46, 20) {
                    // subir um nivel
                    let mut last = -1i32;
                    let mut i = 0i32;
                    while i < 255 && pick_path[i as usize] != 0 {
                        if pick_path[i as usize] == b'/' { last = i; }
                        i += 1;
                    }
                    if last <= 0 { pick_path[0] = b'/'; pick_path[1] = 0; }
                    else { pick_path[last as usize] = 0; }
                    pick_scroll = 0;
                    refresh(&mut pick_entries, &mut pick_n, &pick_path);
                } else if inr(mx, my, px0 + mw - 150, py0 + mh - 36, 138, 28) {
                    // usar esta pasta: varre midia -> fila (ordenado por nome)
                    let mut raw = [VfsNode { name: [0; 64], inode: 0, ty: 0, size: 0 }; 64];
                    let n = sys_vfs_list(&pick_path, &mut raw, 64);
                    q_n = 0;
                    if n > 0 {
                        let mut i = 0i32;
                        while (i as i64) < n && q_n < QMAX as i32 {
                            let e = &raw[i as usize];
                            if e.ty == 1 && is_media(&e.name) {
                                let idx = q_n as usize;
                                scpy(&mut q_names[idx], &e.name);
                                // monta caminho completo
                                let mut pth = [0u8; 160];
                                scpy(&mut pth, &pick_path);
                                let pl = slen(&pth) as usize;
                                if pl == 0 || pth[pl - 1] != b'/' { scat(&mut pth, b"/\0"); }
                                scat(&mut pth, &e.name);
                                scpy(&mut q_paths[idx], &pth);
                                q_n += 1;
                            }
                            i += 1;
                        }
                    }
                    // ordena por nome (bubble)
                    for a in 0..q_n as usize {
                        for b in (a + 1)..q_n as usize {
                            if name_cmp(&q_names[b], &q_names[a]) < 0 {
                                q_names.swap(a, b);
                                q_paths.swap(a, b);
                            }
                        }
                    }
                    sel = if q_n > 0 { 0 } else { -1 };
                    playing = false;
                    fmt_ok = false;
                    let mut st = [0u8; 80];
                    scat(&mut st, b"Fila: \0");
                    let mut nb = [0u8; 16];
                    u2s(q_n as u32, &mut nb);
                    scat(&mut st, &nb);
                    scat(&mut st, b" arquivo(s) em \0");
                    scat(&mut st, &pick_path);
                    scpy(&mut status, &st);
                    pick_open = false;
                } else if inr(mx, my, px0, py0, mw, mh) {
                    let list_y = py0 + 92;
                    let row_h = 20i32;
                    let max_rows = ((py0 + mh - 16 - list_y) / row_h).max(0);
                    let mut shown = 0i32;
                    let mut idx = pick_scroll;
                    while idx < pick_n && shown < max_rows {
                        let ry = list_y + shown * row_h;
                        if inr(mx, my, px0 + 12, ry, mw - 24, row_h) {
                            if pick_entries[idx as usize].ty == 2 {
                                let mut nm = [0u8; 64];
                                scpy(&mut nm, &pick_entries[idx as usize].name);
                                let pl = slen(&pick_path) as usize;
                                if pl == 0 || pick_path[pl - 1] != b'/' { scat(&mut pick_path, b"/\0"); }
                                scat(&mut pick_path, &nm);
                                pick_scroll = 0;
                                refresh(&mut pick_entries, &mut pick_n, &pick_path);
                            }
                            break;
                        }
                        shown += 1;
                        idx += 1;
                    }
                } else {
                    pick_open = false;
                }
            } else if lclick {
                // botao Abrir pasta (apenas fora da tela cheia)
                if !fullscreen && inr(mx, my, 12, 52, qpw - 24, 34) {
                    pick_open = true;
                } else if !fullscreen && inr(mx, my, 12, 116, qpw - 24, h - 150) && q_n > 0 {
                    let ri = (my - 116) / 26;
                    if ri >= 0 && ri < q_n {
                        sel = ri;
                        // carrega e toca (WAV) ou marca nao suportado
                        let idx = sel as usize;
                        let nread = sys_vfs_read(&q_paths[idx], data_slice());
                        fmt_ok = false;
                        playing = false;
                        play_pcm = false;
                        pos = 0;
                        if nread > 44 && ends_ext(&q_names[idx], b".wav") {
                            let d = data_slice();
                            let rd32 = |o: usize| -> u32 {
                                (d[o] as u32) | ((d[o + 1] as u32) << 8)
                                    | ((d[o + 2] as u32) << 16) | ((d[o + 3] as u32) << 24)
                            };
                            let rd16 = |o: usize| -> u32 {
                                (d[o] as u32) | ((d[o + 1] as u32) << 8)
                            };
                            if &d[0..4] == b"RIFF" && &d[8..12] == b"WAVE" {
                                let total = (nread as usize).min(HEAP_DATA_CAP);
                                let mut off = 12usize;
                                while off + 8 <= total {
                                    let cid = &d[off..off + 4];
                                    let csz = rd32(off + 4) as usize;
                                    if cid == b"fmt " && csz >= 16 && off + 24 <= total {
                                        let bits = rd16(off + 22) as i32;
                                        channels = rd16(off + 10) as i32;
                                        rate = rd32(off + 12) as i32;
                                        if bits == 16 && channels >= 1 && rate > 0 {
                                            fmt_ok = true;
                                        }
                                    } else if cid == b"data" {
                                        data_off = off + 8;
                                        data_len = csz.min(total.saturating_sub(data_off));
                                        break;
                                    }
                                    off += 8 + csz + (csz & 1);
                                }
                                if fmt_ok && data_len > 0 {
                                    playing = true;
                                    last_tick = sys_ticks();
                                    scpy(&mut status, b"Tocando (WAV)\0");
                                }
                            }
                        } else if nread > 4 && ends_ext(&q_names[idx], b".mp3") {
                            // decode MP3 -> PCM heap (PCM16)
                            let mut orate: i32 = 0;
                            let mut och: i32 = 0;
                            let max_samples = (HEAP_PCM_CAP / 2) as i32;
                            let d = data_slice();
                            let pcm = pcm_slice();
                            let samples = mp3_decode_all(
                                d.as_ptr(), nread as i32,
                                pcm.as_mut_ptr() as *mut i16, max_samples,
                                &mut orate, &mut och,
                            );
                            if samples > 0 && orate > 0 && och > 0 {
                                rate = orate;
                                channels = och;
                                data_off = 0;
                                data_len = (samples as usize) * 2;
                                play_pcm = true;
                                fmt_ok = true;
                                playing = true;
                                last_tick = sys_ticks();
                                scpy(&mut status, b"Tocando (MP3)\0");
                            } else {
                                scpy(&mut status, b"MP3 invalido/nao decodificado\0");
                            }
                        } else if nread > 4 && ends_ext(&q_names[idx], b".mp4") {
                            // parse MP4: detecta faixas de audio/video e mostra
                            // metadados. Decoder AAC/H.264 ainda pendente.
                            mp4_file = mp4::Mp4File::new();
                            let nr = if nread < 0 { 0 } else { nread as usize };
                            let buflen = nr.min(HEAP_DATA_CAP);
                            let d = data_slice();
                            if mp4_file.parse(d, buflen) {
                                if let Some(at) = mp4_file.audio_track() {
                                    let mut s = [0u8; 80];
                                    scpy(&mut s, b"MP4: audio ");
                                    let c = at.codec;
                                    s[10] = c[0]; s[11] = c[1]; s[12] = c[2]; s[13] = c[3];
                                    s[14] = b' ';
                                    let mut nb = [0u8; 12];
                                    u2s(at.timescale, &mut nb);
                                    let mut k = 15usize;
                                    while k < 15 + nb.len() && nb[k - 15] != 0 { s[k] = nb[k - 15]; k += 1; }
                                    s[k] = b'\0';
                                    scpy(&mut status, &s);
                                } else if let Some(vt) = mp4_file.video_track() {
                                    scpy(&mut status, b"MP4: apenas video (sem audio)\0");
                                } else {
                                    scpy(&mut status, b"MP4: sem faixas\0");
                                }
                            } else {
                                scpy(&mut status, b"MP4 invalido\0");
                            }
                            fmt_ok = false;
                            playing = false;
                        }
                        if !fmt_ok && !ends_ext(&q_names[idx], b".mp3") && !ends_ext(&q_names[idx], b".wav") && !ends_ext(&q_names[idx], b".mp4") {
                            scpy(&mut status, b"Formato nao suportado ainda\0");
                        } else if !fmt_ok && ends_ext(&q_names[idx], b".wav") {
                            scpy(&mut status, b"WAV invalido\0");
                        }
                    }
                } else {
                    // controles: prev / play-pause / next / repetir / tela cheia
                    let cy = h - 56;
                    let ccx = cx0 + cw / 2;
                    let fs_x = cx0 + cw - 44;
                    if inr(mx, my, ccx - 60, cy, 32, 32) {
                        if sel > 0 { sel -= 1; playing = false; fmt_ok = false; }
                    } else if inr(mx, my, ccx - 20, cy - 4, 40, 40) {
                        if fmt_ok { playing = !playing; last_tick = sys_ticks(); }
                    } else if inr(mx, my, ccx + 28, cy, 32, 32) {
                        if sel + 1 < q_n { sel += 1; playing = false; fmt_ok = false; }
                    } else if inr(mx, my, cx0 + 16, cy, 32, 32) {
                        repeat = (repeat + 1) % 3;
                    } else if inr(mx, my, fs_x, cy, 32, 32) {
                        fullscreen = !fullscreen;
                        sys_win_fullscreen_req();
                    }
                }
            }
            // sliders (volume e progresso): acompanhar enquanto segura
            if !fullscreen {
                if lclick && inr(mx, my, 12, h - 84, 96, 28) {
                    muted = !muted;
                    sys_audio_setmute(if muted { 1 } else { 0 });
                }
                let vol_x = 76i32;
                let vol_w = (qpw - 96).max(70);
                if (mb & 1) != 0 && inr(mx, my, vol_x - 4, h - 52, vol_w + 12, 28) {
                    let mut p = (mx - vol_x) * 100 / vol_w;
                    if p < 0 { p = 0; }
                    if p > 100 { p = 100; }
                    vol = p;
                    sys_audio_setvol(vol);
                }
            }
            let (seek_x, seek_w) = if fullscreen { (16i32, w - 32) } else { (cx0 + 16, cw - 32) };
            if fmt_ok && (mb & 1) != 0 && inr(mx, my, seek_x, h - 92, seek_w, 24) {
                let mut frac = (mx - seek_x) * 100 / seek_w;
                if frac < 0 { frac = 0; }
                if frac > 100 { frac = 100; }
                let frame = (channels * 2) as usize;
                pos = ((data_len * frac as usize) / 100 / frame.max(1)) * frame.max(1);
                last_tick = sys_ticks();
            }
            if key == 27 {
                if fullscreen { fullscreen = false; sys_win_fullscreen_req(); }
                else if pick_open { pick_open = false; }
                else { sys_exit(); }
            }
            if key == 32 && fmt_ok {
                playing = !playing;
                last_tick = sys_ticks();
            }
            if key == 0x80 && sel > 0 { sel -= 1; }
            if key == 0x81 && sel + 1 < q_n { sel += 1; }

            // ---------- motor de reproducao WAV ----------
            if playing && fmt_ok {
                let now = sys_ticks();
                let el = (now - last_tick).max(0) as usize;
                if el > 0 {
                    let bpt = ((rate * channels * 2) / 100).max(1) as usize;
                    let frame = (channels * 2) as usize;
                    let mut want = (el * bpt / frame.max(1)) * frame.max(1);
                    let remain = data_len.saturating_sub(pos);
                    if want > remain { want = remain; }
                    if want > 0 {
                        let base = if play_pcm { HEAP_PCM } else { HEAP_DATA };
                        let ptr = base.add(data_off + pos);
                        let _ = sys_audio_write(ptr, want as i32);
                        pos += want;
                    }
                    last_tick = now;
                    if pos >= data_len {
                        if repeat == 2 {
                            pos = 0;
                            last_tick = sys_ticks();
                        } else if sel + 1 < q_n {
                            sel += 1;
                            playing = false;
                            fmt_ok = false;
                            pos = 0;
                        } else if repeat == 1 && q_n > 0 {
                            sel = 0;
                            playing = false;
                            fmt_ok = false;
                            pos = 0;
                        } else {
                            playing = false;
                            pos = 0;
                        }
                    }
                }
            }

            // ---------- desenho ----------
            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, COL_BG);
            if !fullscreen {
                // painel da fila
                trixie_irongfx::fx_fill(&mut fxs, 0, 0, qpw, h, COL_PANEL);
                trixie_irongfx::fx_text_scaled(&mut fxs, 16, 14, b"Player\0".as_ptr(), COL_TEXT, COL_PANEL, 2);
                btn(&mut fxs, 12, 52, qpw - 24, 34, b"Abrir pasta...\0", true, inr(mx, my, 12, 52, qpw - 24, 34));
                {
                    let mut lb = [0u8; 64];
                    scat(&mut lb, b"Fila\0");
                    let mut nb = [0u8; 16];
                    u2s(q_n as u32, &mut nb);
                    scat(&mut lb, b" (");
                    scat(&mut lb, &nb);
                    scat(&mut lb, b")\0");
                    txt(&mut fxs, 16, 94, &lb, COL_DIM, COL_PANEL);
                }
                // linhas da fila
                {
                    let list_y = 116i32;
                    let max_rows = ((h - 150 - list_y) / 26).max(0);
                    let mut shown = 0i32;
                    for i in 0..q_n {
                        if shown >= max_rows { break; }
                        let ry = list_y + i * 26;
                        let is_sel = i == sel;
                        let hov = inr(mx, my, 12, ry, qpw - 24, 24);
                        let rowbg = if is_sel { 0x2F4A67 } else if hov { COL_HOVER } else { COL_PANEL };
                        if is_sel || hov {
                            trixie_irongfx::fx_fill_rounded(&mut fxs, 12, ry, qpw - 24, 24, 5, rowbg);
                        }
                        let mut lb = [0u8; 80];
                        if playing && is_sel { scat(&mut lb, b"> \0"); }
                        scat(&mut lb, &q_names[i as usize]);
                        trunc2(&mut lb, ((qpw - 40) / 8).max(10));
                        txt(&mut fxs, 20, ry + 4, &lb, if is_sel { COL_TEXT } else { COL_TEXT2 }, rowbg);
                        shown += 1;
                    }
                    if q_n == 0 {
                        txt(&mut fxs, 16, list_y + 4, b"Nenhum arquivo na fila\0", COL_DIM, COL_PANEL);
                    }
                }
            }
            // area principal
            let title_y = 18i32;
            if !fullscreen {
                if sel >= 0 {
                    let mut t = [0u8; 96];
                    scpy(&mut t, &q_names[sel as usize]);
                    trunc2(&mut t, ((cw - 40) / 16).max(8));
                    trixie_irongfx::fx_text_scaled(&mut fxs, cx0 + 20, title_y, t.as_ptr(), COL_TEXT, COL_BG, 2);
                } else {
                    trixie_irongfx::fx_text_scaled(&mut fxs, cx0 + 20, title_y, b"Nada selecionado\0".as_ptr(), COL_TEXT, COL_BG, 2);
                }
                txt(&mut fxs, cx0 + 20, 54, &status, COL_DIM, COL_BG);
            }
            // area de video (preta; video entra na fase seguinte)
            let (vy, vh, vx0, vw_area) = if fullscreen {
                (0i32, h - 120, 0i32, w)
            } else {
                (84i32, (h - 190 - 84).max(80), cx0 + 20, cw - 40)
            };
            trixie_irongfx::fx_fill_rounded(&mut fxs, vx0, vy, vw_area, vh, if fullscreen { 0 } else { 8 }, 0x000000);
            if !fmt_ok {
                let msg: &[u8] = if sel >= 0 { b"Sem reproducao (formato nao suportado ainda)\0" } else { b"Selecione um item da fila\0" };
                txt(&mut fxs, vx0 + ((vw_area - slen(msg) * 8) / 2).max(0), vy + vh / 2 - 8, msg, COL_DIM, 0x000000);
            } else {
                let msg: &[u8] = b"WAV (audio)\0";
                txt(&mut fxs, vx0 + ((vw_area - slen(msg) * 8) / 2).max(0), vy + vh / 2 - 8, msg, COL_DIM, 0x000000);
            }
            if fullscreen {
                // titulo sobreposto no topo (legivel)
                if sel >= 0 {
                    let mut t = [0u8; 96];
                    scpy(&mut t, &q_names[sel as usize]);
                    trunc2(&mut t, ((w - 40) / 16).max(8));
                    trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, 36, 0x181818);
                    trixie_irongfx::fx_text_scaled(&mut fxs, 16, 10, t.as_ptr(), COL_TEXT, 0x181818, 2);
                }
            }
            // progresso
            let py = h - 92;
            let (px_bar, pw) = if fullscreen { (16i32, w - 32) } else { (cx0 + 16, cw - 32) };
            trixie_irongfx::fx_fill_rounded(&mut fxs, px_bar, py + 6, pw, 5, 2, COL_TRACK);
            if fmt_ok && data_len > 0 {
                let fw = (pw * (pos as i32)) / (data_len as i32);
                if fw > 0 {
                    trixie_irongfx::fx_fill_rounded(&mut fxs, px_bar, py + 6, fw, 5, 2, COL_ACCENT);
                }
                let kx = (px_bar + fw - 6).clamp(px_bar, px_bar + pw - 12);
                trixie_irongfx::fx_fill_rounded(&mut fxs, kx, py, 12, 17, 6, 0xFFFFFF);
                // tempos
                let bytes_sec = (rate * channels * 2).max(1) as u32;
                let cur_s = (pos as u32) / bytes_sec;
                let tot_s = (data_len as u32) / bytes_sec;
                let fmt_t = |sec: u32, out: &mut [u8; 24]| {
                    let mut nb = [0u8; 12];
                    u2s(sec / 60, &mut nb);
                    scat(out, &nb);
                    scat(out, b":\0");
                    let r = sec % 60;
                    let mut d = [0u8; 12];
                    u2s(r, &mut d);
                    if r < 10 { scat(out, b"0\0"); }
                    scat(out, &d);
                };
                let mut tc = [0u8; 24];
                let mut tt = [0u8; 24];
                fmt_t(cur_s, &mut tc);
                fmt_t(tot_s, &mut tt);
                let tbg = if fullscreen { 0x000000 } else { COL_BG };
                txt(&mut fxs, px_bar, py - 20, &tc, COL_DIM, tbg);
                let mut tr = [0u8; 24];
                scat(&mut tr, b"de \0");
                scat(&mut tr, &tt);
                txt(&mut fxs, px_bar + pw - slen(&tr) * 8 - 40, py - 20, &tr, COL_DIM, tbg);
            }
            // controles (padrao compacto Win11: icones vetoriais de
            // 32px, play circular de 40px em acento; sem texto-glifo)
            let cy = h - 56;
            let ccx = cx0 + cw / 2;
            let hov_p = inr(mx, my, ccx - 60, cy, 32, 32);
            let hov_pl = inr(mx, my, ccx - 20, cy - 4, 40, 40);
            let hov_n = inr(mx, my, ccx + 28, cy, 32, 32);
            let hov_r = inr(mx, my, cx0 + 16, cy, 32, 32);
            let fs_x = cx0 + cw - 44;
            let hov_fs = inr(mx, my, fs_x, cy, 32, 32);
            if hov_p { trixie_irongfx::fx_fill_rounded(&mut fxs, ccx - 60, cy, 32, 32, 6, COL_HOVER); }
            if hov_n { trixie_irongfx::fx_fill_rounded(&mut fxs, ccx + 28, cy, 32, 32, 6, COL_HOVER); }
            if hov_r { trixie_irongfx::fx_fill_rounded(&mut fxs, cx0 + 16, cy, 32, 32, 6, COL_HOVER); }
            if hov_fs { trixie_irongfx::fx_fill_rounded(&mut fxs, fs_x, cy, 32, 32, 6, COL_HOVER); }
            trixie_irongfx::fx_fill_rounded(&mut fxs, ccx - 20, cy - 4, 40, 40, 20, if hov_pl { 0x3D8CE8 } else { COL_ACCENT_D });
            let midy = cy + 16;
            // anterior: barra + triangulo apontando a esquerda
            trixie_irongfx::fx_fill(&mut fxs, ccx - 53, midy - 7, 3, 14, COL_TEXT);
            for dy in -7i32..=7 {
                let wdt = (7 - dy.abs()) * 2 + 1;
                trixie_irongfx::fx_fill(&mut fxs, ccx - 38 - wdt, midy + dy, wdt, 1, COL_TEXT);
            }
            // proximo: triangulo + barra
            for dy in -7i32..=7 {
                let wdt = (7 - dy.abs()) * 2 + 1;
                trixie_irongfx::fx_fill(&mut fxs, ccx + 38, midy + dy, wdt, 1, COL_TEXT);
            }
            trixie_irongfx::fx_fill(&mut fxs, ccx + 53, midy - 7, 3, 14, COL_TEXT);
            // play/pause no circulo
            if playing {
                trixie_irongfx::fx_fill(&mut fxs, ccx - 7, midy - 7, 4, 14, 0xFFFFFF);
                trixie_irongfx::fx_fill(&mut fxs, ccx + 3, midy - 7, 4, 14, 0xFFFFFF);
            } else {
                for dy in -7i32..=7 {
                    let wdt = (7 - dy.abs()) * 2 + 1;
                    trixie_irongfx::fx_fill(&mut fxs, ccx - 6, midy + dy, wdt, 1, 0xFFFFFF);
                }
            }
            // repetir: seta direita em cima, esquerda embaixo
            {
                let rc = if repeat != 0 { COL_ACCENT } else { COL_DIM };
                let rx = cx0 + 32;
                trixie_irongfx::fx_fill(&mut fxs, rx - 8, cy + 11, 13, 3, rc);
                trixie_irongfx::fx_fill(&mut fxs, rx + 5, cy + 9, 4, 7, rc);
                trixie_irongfx::fx_fill(&mut fxs, rx - 5, cy + 19, 13, 3, rc);
                trixie_irongfx::fx_fill(&mut fxs, rx - 9, cy + 17, 4, 7, rc);
                if repeat == 2 {
                    trixie_irongfx::fx_text_scaled(&mut fxs, rx - 3, cy + 13, b"1\0".as_ptr(), COL_BG, rc, 1);
                }
            }
            // tela cheia: cantos para fora / para dentro
            {
                let ic = if fullscreen { COL_ACCENT } else { COL_DIM };
                let bx = fs_x + 7; let by = cy + 7;
                // canto sup-esq
                trixie_irongfx::fx_fill(&mut fxs, bx, by, 6, 2, ic);
                trixie_irongfx::fx_fill(&mut fxs, bx, by, 2, 6, ic);
                // canto sup-dir
                trixie_irongfx::fx_fill(&mut fxs, bx + 12, by, 6, 2, ic);
                trixie_irongfx::fx_fill(&mut fxs, bx + 16, by, 2, 6, ic);
                // canto inf-esq
                trixie_irongfx::fx_fill(&mut fxs, bx, by + 16, 6, 2, ic);
                trixie_irongfx::fx_fill(&mut fxs, bx, by + 12, 2, 6, ic);
                // canto inf-dir
                trixie_irongfx::fx_fill(&mut fxs, bx + 12, by + 16, 6, 2, ic);
                trixie_irongfx::fx_fill(&mut fxs, bx + 16, by + 12, 2, 6, ic);
            }
            // volume+mudo no rodape do painel da fila (sem invadir os
            // controles em janelas estreitas)
            if !fullscreen {
                btn(&mut fxs, 12, h - 84, 96, 28, if muted { b"Ativar som\0" } else { b"Silenciar\0" }, false, inr(mx, my, 12, h - 84, 96, 28));
                txt(&mut fxs, 12, h - 44, b"Volume\0", COL_DIM, COL_PANEL);
                let vx = 76i32;
                let vw = (qpw - 96).max(70);
                trixie_irongfx::fx_fill_rounded(&mut fxs, vx, h - 38, vw, 5, 2, COL_TRACK);
                let fw = vw * vol / 100;
                if fw > 0 {
                    trixie_irongfx::fx_fill_rounded(&mut fxs, vx, h - 38, fw, 5, 2, COL_ACCENT);
                }
                let kx = (vx + fw - 6).clamp(vx, vx + vw - 12);
                trixie_irongfx::fx_fill_rounded(&mut fxs, kx, h - 44, 12, 17, 6, 0xFFFFFF);
            }
            // seletor de pasta (modal)
            if pick_open {
                let mw = 520i32; let mh = 340i32;
                let px0 = (w - mw) / 2; let py0 = (h - mh) / 2;
                trixie_irongfx::fx_fill_rounded(&mut fxs, px0, py0, mw, mh, 8, COL_BORDER);
                trixie_irongfx::fx_fill_rounded(&mut fxs, px0 + 1, py0 + 1, mw - 2, mh - 2, 7, 0x2B2B2B);
                txt(&mut fxs, px0 + 16, py0 + 10, b"Escolher pasta de reproducao\0", COL_TEXT, 0x2B2B2B);
                let chov = inr(mx, my, px0 + mw - 30, py0 + 5, 24, 20);
                if chov { trixie_irongfx::fx_fill_rounded(&mut fxs, px0 + mw - 30, py0 + 5, 24, 20, 4, 0xC42B1C); }
                txt(&mut fxs, px0 + mw - 22, py0 + 7, b"X\0", COL_TEXT, if chov { 0xC42B1C } else { 0x2B2B2B });
                txt(&mut fxs, px0 + 16, py0 + 44, b"Pasta:\0", COL_DIM, 0x2B2B2B);
                trixie_irongfx::fx_fill_rounded(&mut fxs, px0 + 64, py0 + 40, mw - 140, 20, 4, COL_PANEL);
                {
                    let mut ps = [0u8; 256];
                    scpy(&mut ps, &pick_path);
                    trunc2(&mut ps, ((mw - 150) / 8).max(8));
                    txt(&mut fxs, px0 + 70, py0 + 44, &ps, COL_TEXT2, COL_PANEL);
                }
                btn(&mut fxs, px0 + mw - 62, py0 + 40, 46, 20, b"Subir\0", false, inr(mx, my, px0 + mw - 62, py0 + 40, 46, 20));
                trixie_irongfx::fx_fill(&mut fxs, px0 + 12, py0 + 88, mw - 24, 1, COL_BORDER);
                let list_y = py0 + 92;
                let row_h = 20i32;
                let max_rows = ((py0 + mh - 16 - list_y) / row_h).max(0);
                trixie_irongfx::fx_set_clip(&mut fxs, px0 + 1, py0 + 66, mw - 2, mh - 110);
                let mut shown = 0i32;
                let mut idx = pick_scroll;
                while idx < pick_n && shown < max_rows {
                    let ry = list_y + shown * row_h;
                    let e = &pick_entries[idx as usize];
                    let hov = inr(mx, my, px0 + 12, ry, mw - 24, row_h);
                    let rowbg = if hov { COL_HOVER } else { 0x2B2B2B };
                    if hov { trixie_irongfx::fx_fill(&mut fxs, px0 + 12, ry, mw - 24, row_h, rowbg); }
                    if e.ty == 2 {
                        trixie_irongfx::fx_fill(&mut fxs, px0 + 20, ry + 8, 12, 8, 0xE5C07B);
                        trixie_irongfx::fx_fill(&mut fxs, px0 + 20, ry + 5, 6, 4, 0xE5C07B);
                    } else {
                        trixie_irongfx::fx_fill(&mut fxs, px0 + 22, ry + 5, 8, 11, 0x9D9D9D);
                    }
                    let mut nm = [0u8; 80];
                    scpy(&mut nm, &e.name);
                    trunc2(&mut nm, ((mw - 170) / 8).max(6));
                    txt(&mut fxs, px0 + 40, ry + 4, &nm, COL_TEXT, rowbg);
                    let kind: &[u8] = if e.ty == 2 { b"Pasta\0" } else { b"Arquivo\0" };
                    txt(&mut fxs, px0 + mw - 120, ry + 4, kind, COL_DIM, rowbg);
                    shown += 1;
                    idx += 1;
                }
                trixie_irongfx::fx_reset_clip(&mut fxs);
                btn(&mut fxs, px0 + mw - 150, py0 + mh - 36, 138, 28, b"Usar esta pasta\0", true, inr(mx, my, px0 + mw - 150, py0 + mh - 36, 138, 28));
                txt(&mut fxs, px0 + 16, py0 + mh - 28, b"Clique numa pasta para entrar\0", COL_DIM, 0x2B2B2B);
            }
            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(if playing { 10 } else { 33 });
        }
    }
}