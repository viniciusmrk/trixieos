//! Calculadora TrixieOS em Rust — porta 1:1 de user/calculadora.c
//! (mesma geometria, operadores, hover por botao e skip de frame).
#![no_std]
#![no_main]

use core::arch::asm;
use trixie_irongfx::{FxRect, FxSurface};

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
unsafe fn sys_exit() -> ! {
    unsafe { sc(0, 0, 0, 0, 0, 0, 0) };
    loop {
        unsafe { asm!("hlt") }
    }
}
#[repr(C)]
struct FbInfo {
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u32,
}
unsafe fn sys_fb_info(o: &mut FbInfo) -> i64 {
    unsafe { sc(10, o as *mut FbInfo as i64, 0, 0, 0, 0, 0) }
}
#[repr(C)]
struct AppEvent {
    ty: i32,
    key: i32,
    mx: i32,
    my: i32,
    mb: i32,
}
unsafe fn sys_get_event(e: &mut AppEvent) -> i64 {
    unsafe { sc(16, e as *mut AppEvent as i64, 0, 0, 0, 0, 0) }
}
unsafe fn sys_sleep(ms: i64) {
    unsafe { sc(17, ms, 0, 0, 0, 0, 0) };
}

// ---------- helpers ----------
fn slen(s: &[u8]) -> i32 {
    let mut n = 0;
    while s[n as usize] != 0 {
        n += 1;
    }
    n
}
fn scpy(d: &mut [u8], s: &[u8]) {
    let mut i = 0;
    while s[i] != 0 {
        d[i] = s[i];
        i += 1;
    }
    d[i] = 0;
}
fn seq_str(a: &[u8], b: &[u8]) -> bool {
    // bytes ate o NUL dos dois lados (semantica do seqs() em C)
    let mut i = 0;
    loop {
        if a[i] != b[i] {
            return false;
        }
        if a[i] == 0 {
            return true;
        }
        i += 1;
    }
}
fn i2s(v0: i32, b: &mut [u8]) {
    let mut v = v0;
    let mut t = [0u8; 16];
    let mut i = 0;
    if v == 0 {
        b[0] = b'0';
        b[1] = 0;
        return;
    }
    let neg = v < 0;
    if neg {
        v = -v;
    }
    while v > 0 {
        t[i] = b'0' + ((v % 10) as u8);
        i += 1;
        v /= 10;
    }
    let mut j = 0;
    if neg {
        b[j] = b'-';
        j += 1;
    }
    while i > 0 {
        i -= 1;
        b[j] = t[i];
        j += 1;
    }
    b[j] = 0;
}
fn s2i(s: &[u8]) -> i32 {
    let mut sign = 1;
    let mut v = 0i32;
    let mut i = 0;
    if s[0] == b'-' {
        sign = -1;
        i = 1;
    }
    while s[i] >= b'0' && s[i] <= b'9' {
        v = v * 10 + (s[i] - b'0') as i32;
        i += 1;
    }
    v * sign
}
fn inr(mx: i32, my: i32, x: i32, y: i32, w: i32, h: i32) -> bool {
    mx >= x && mx < x + w && my >= y && my < y + h
}

const ZERO_SURFACE: FxSurface = FxSurface {
    base: core::ptr::null_mut(),
    w: 0,
    h: 0,
    pitch: 0,
    bpp: 4,
    gen: 0,
    mapped: 0,
    gpu: 0,
    kind: 2,
    handle: 0,
    format: 0,
    clip_on: 0,
    cx: 0,
    cy: 0,
    cw: 0,
    ch: 0,
    pend: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    npend: 0,
    cur: [FxRect { x: 0, y: 0, w: 0, h: 0 }; 16],
    ncur: 0,
    dmg_on: 0,
    dx0: 0,
    dy0: 0,
    dx1: 0,
    dy1: 0,
    cur_on: 0,
    ux0: 0,
    uy0: 0,
    ux1: 0,
    uy1: 0,
};

fn draw_btn(
    fxs: &mut FxSurface,
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    lbl: &[u8],
    bg_in: u32,
    fg: u32,
    hot: bool,
) {
    let mut bg = bg_in;
    if hot {
        bg = if bg == 0x2D2F36 {
            0x3A3D45
        } else if bg == 0xFF9F0A {
            0xFFB340
        } else {
            0x50545E
        };
    }
    unsafe {
        trixie_irongfx::fx_fill(fxs, x + 2, y + 2, w - 4, h - 4, bg);
        trixie_irongfx::fx_rect(
            fxs,
            x + 2,
            y + 2,
            w - 4,
            h - 4,
            if hot { 0x7A7F88 } else { 0x454850 },
        );
        let tx = x + (w - slen(lbl) * 8) / 2;
        let ty = y + (h - 16) / 2;
        trixie_irongfx::fx_text(fxs, tx, ty, lbl.as_ptr(), fg, bg);
    }
}

const G: [&[u8]; 20] = [
    b"C\0", b"<-\0", b"%\0", b"/\0",
    b"7\0", b"8\0", b"9\0", b"*\0",
    b"4\0", b"5\0", b"6\0", b"-\0",
    b"1\0", b"2\0", b"3\0", b"+\0",
    b"+/-\0", b"0\0", b".\0", b"=\0",
];

#[no_mangle]
pub extern "C" fn _start() -> ! {
    unsafe {
        let mut fxs = ZERO_SURFACE;
        let mut fb = FbInfo { w: 0, h: 0, pitch: 0, bpp: 0 };
        sys_fb_info(&mut fb);
        trixie_irongfx::fx_check(&mut fxs);
        let mut disp = [0u8; 32];
        disp[0] = b'0';
        let mut acc = 0i32;
        let mut op = 0u8;
        let mut newnum = true;
        let mut last_disp = [0u8; 32];
        let mut last_acc = 0i32;
        let mut have_draw = false;
        let mut last_newnum = -1i32;
        let mut last_hov = -99i32;
        let mut last_w = 0i32;
        let mut last_h = 0i32;
        let mut last_op = 0u8;
        let mut last_mb = 0i32;
        loop {
            sys_fb_info(&mut fb);
            trixie_irongfx::fx_check(&mut fxs);
            let w = fb.w as i32;
            let h = fb.h as i32;
            let pad = 8;
            let mut cx = pad;
            let mut cy = pad;
            let mut cw = w - pad * 2;
            let mut ch = h - pad * 2;
            if cw < 200 {
                cw = w;
            }
            if ch < 240 {
                ch = h;
            }
            if cw >= w {
                cx = 0;
            }
            if ch >= h {
                cy = 0;
            }
            let bw = (cw - 32 - 12) / 4;
            let mut bh = (ch - 120 - 20) / 5;
            if bh > 64 {
                bh = 64;
            }
            let bx0 = cx + 16;
            let by0 = cy + 110;
            let mut ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
            let (mut mx, mut my, mut mb, mut key) = (-1i32, -1i32, 0i32, 0i32);
            let mut got = false;
            loop {
                let r = sys_get_event(&mut ev);
                if r == 0 {
                    break;
                }
                got = true;
                if ev.ty == 1 {
                    key = ev.key;
                }
                mx = ev.mx;
                my = ev.my;
                mb = ev.mb;
            }
            if !got {
                ev = AppEvent { ty: 0, key: 0, mx: 0, my: 0, mb: 0 };
                sys_get_event(&mut ev);
                mx = ev.mx;
                my = ev.my;
                mb = ev.mb;
            }

            let mut clicked = -1i32;
            // (cr/ccol nao usados alem do indice, como no C)
            for r in 0..5 {
                for c in 0..4 {
                    let bx = bx0 + c * (bw + 4);
                    let by = by0 + r * (bh + 4);
                    if inr(mx, my, bx, by, bw, bh) && (mb & 1) != 0 {
                        clicked = r * 4 + c;
                    }
                }
            }
            let do_click = clicked >= 0 && (mb & 1) != 0 && (last_mb & 1) == 0;
            let kch = if key > 0 { key as u8 } else { 0 };
            if kch == 27 {
                sys_exit();
            }
            let mut klabel: Option<&[u8]> = None;
            if (b'0'..=b'9').contains(&kch) {
                for idx in 0..20 {
                    let l = G[idx];
                    if l[0] == kch && l[1] == 0 {
                        klabel = Some(l);
                    }
                }
            }
            if kch == b'+' {
                klabel = Some(b"+\0");
            } else if kch == b'-' {
                klabel = Some(b"-\0");
            } else if kch == b'*' {
                klabel = Some(b"*\0");
            } else if kch == b'/' {
                klabel = Some(b"/\0");
            } else if kch == b'=' || kch == b'\n' {
                klabel = Some(b"=\0");
            } else if kch == b'.' {
                klabel = Some(b".\0");
            } else if kch == b'c' || kch == b'C' {
                klabel = Some(b"C\0");
            } else if kch == 8 || kch == 127 {
                klabel = Some(b"<-\0");
            }
            let lbl: Option<&[u8]> = if do_click {
                Some(G[clicked as usize])
            } else {
                klabel
            };
            if let Some(l) = lbl {
                if l[0] >= b'0' && l[0] <= b'9' && l[1] == 0 {
                    if newnum {
                        disp[0] = l[0];
                        disp[1] = 0;
                        newnum = false;
                    } else if slen(&disp) < 15 {
                        let ll = slen(&disp) as usize;
                        disp[ll] = l[0];
                        disp[ll + 1] = 0;
                    }
                } else if seq_str(l, b".\0") {
                    let mut has = false;
                    let mut i = 0;
                    while disp[i] != 0 {
                        if disp[i] == b'.' {
                            has = true;
                        }
                        i += 1;
                    }
                    if !has {
                        if newnum {
                            scpy(&mut disp, b"0.\0");
                            newnum = false;
                        } else {
                            let ll = slen(&disp) as usize;
                            disp[ll] = b'.';
                            disp[ll + 1] = 0;
                        }
                    }
                } else if seq_str(l, b"C\0") {
                    scpy(&mut disp, b"0\0");
                    acc = 0;
                    op = 0;
                    newnum = true;
                } else if seq_str(l, b"<-\0") {
                    let ll = slen(&disp);
                    if ll > 1 {
                        disp[(ll - 1) as usize] = 0;
                    } else {
                        disp[0] = b'0';
                        disp[1] = 0;
                        newnum = true;
                    }
                } else if seq_str(l, b"+/-\0") {
                    if disp[0] == b'-' {
                        let mut i = 0;
                        while disp[i] != 0 {
                            disp[i] = disp[i + 1];
                            i += 1;
                        }
                    } else if !(disp[0] == b'0' && disp[1] == 0) {
                        let mut t = [0u8; 32];
                        t[0] = b'-';
                        let mut i = 0;
                        while disp[i] != 0 {
                            t[i + 1] = disp[i];
                            i += 1;
                        }
                        t[i + 1] = 0;
                        scpy(&mut disp, &t);
                    }
                } else if seq_str(l, b"=\0") {
                    let cur = s2i(&disp);
                    let mut res = cur;
                    if op == b'+' {
                        res = acc + cur;
                    } else if op == b'-' {
                        res = acc - cur;
                    } else if op == b'*' {
                        res = acc * cur;
                    } else if op == b'/' {
                        res = if cur == 0 { 0 } else { acc / cur };
                    }
                    i2s(res, &mut disp);
                    op = 0;
                    newnum = true;
                } else {
                    acc = s2i(&disp);
                    op = l[0];
                    newnum = true;
                }
            }

            let mut hovbtn = -1i32;
            'hov: for r in 0..5 {
                for c in 0..4 {
                    let bx = bx0 + c * (bw + 4);
                    let by = by0 + r * (bh + 4);
                    if inr(mx, my, bx, by, bw, bh) {
                        hovbtn = r * 4 + c;
                        break 'hov;
                    }
                }
            }
            if have_draw
                && seq_str(&disp, &last_disp)
                && acc == last_acc
                && op == last_op
                && (newnum as i32) == last_newnum
                && hovbtn == last_hov
                && w == last_w
                && h == last_h
            {
                last_mb = mb;
                sys_sleep(33);
                continue;
            }

            trixie_irongfx::fx_fill(&mut fxs, 0, 0, w, h, 0x1C1E22);
            trixie_irongfx::fx_fill(&mut fxs, cx, cy, cw, ch, 0x23262C);
            trixie_irongfx::fx_rect(&mut fxs, cx, cy, cw, ch, 0x3A3F48);
            let dx = cx + 16;
            let dy = cy + 20;
            let dw = cw - 32;
            let dh = 72;
            trixie_irongfx::fx_fill(&mut fxs, dx, dy, dw, dh, 0x15171B);
            trixie_irongfx::fx_rect(&mut fxs, dx, dy, dw, dh, 0x40454F);
            if op != 0 {
                let opbuf = [op, 0];
                trixie_irongfx::fx_text(&mut fxs, dx + 10, dy + 8, opbuf.as_ptr(), 0xFF9F0A, 0x15171B);
            }
            let dlen = slen(&disp);
            let mut tx = dx + dw - 12 - dlen * 8;
            if tx < dx + 8 {
                tx = dx + 8;
            }
            trixie_irongfx::fx_text(&mut fxs, tx, dy + 30, disp.as_ptr(), 0xF5F5F7, 0x15171B);
            for idx in 0..20 {
                let r = (idx / 4) as i32;
                let c = (idx % 4) as i32;
                let bx = bx0 + c * (bw + 4);
                let by = by0 + r * (bh + 4);
                let blbl = G[idx];
                let mut bbg = 0x2D2F36u32;
                let mut bfg = 0xF0F0F0u32;
                if (blbl[0] == b'/'
                    || blbl[0] == b'*'
                    || blbl[0] == b'-'
                    || blbl[0] == b'+'
                    || blbl[0] == b'=')
                    && !(blbl[0] == b'+' && blbl[1] == b'/' && blbl[2] == b'-')
                {
                    bbg = 0xFF9F0A;
                    bfg = 0x1A1A1A;
                }
                if seq_str(blbl, b"+/-\0") {
                    bbg = 0xFF9F0A;
                    bfg = 0x1A1A1A;
                }
                if seq_str(blbl, b"C\0") || seq_str(blbl, b"<-\0") || seq_str(blbl, b"%\0") {
                    bbg = 0x4A4D55;
                    bfg = 0xFFFFFF;
                }
                let hot = inr(mx, my, bx, by, bw, bh);
                draw_btn(&mut fxs, bx, by, bw, bh, blbl, bbg, bfg, hot);
            }
            scpy(&mut last_disp, &disp);
            last_acc = acc;
            last_op = op;
            last_newnum = newnum as i32;
            last_hov = hovbtn;
            last_w = w;
            last_h = h;
            have_draw = true;
            last_mb = mb;
            trixie_irongfx::fx_present(&mut fxs);
            sys_sleep(33);
        }
    }
}
