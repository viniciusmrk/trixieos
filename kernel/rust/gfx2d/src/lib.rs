//! gfx2d em Rust — estagio 1: lista de damage retangular.
//!
//! Porta 1:1 de `mark_dirty` + estado `dirty_rects/dirty_count/
//! dirty_full` de `kernel/drivers/video/gfx2d.c`: clip na tela,
//! merge por uniao quando ela nao infla muito (area_u <=
//! area_r + area_n + 4096), append ate 32, senao flag full
//! (present copia a tela inteira).
//!
//! O estado e' global unico como no C: todas as escritas e o
//! present ja serializam sob `gfx_lock`; esta camada nao assume
//! concorrencia propria.
#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

const MAX_RECTS: usize = 32;
const MERGE_SLACK: u32 = 4096;

#[derive(Clone, Copy)]
struct Rect {
    x0: u32,
    y0: u32,
    x1: u32,
    y1: u32,
}

static mut RECTS: [Rect; MAX_RECTS] = [Rect { x0: 0, y0: 0, x1: 0, y1: 0 }; MAX_RECTS];
static mut COUNT: u32 = 0;
static mut FULL: bool = false;

#[no_mangle]
pub extern "C" fn rs_damage_clear() {
    unsafe {
        COUNT = 0;
        FULL = false;
    }
}

#[no_mangle]
pub extern "C" fn rs_damage_count() -> u32 {
    unsafe { COUNT }
}

#[no_mangle]
pub extern "C" fn rs_damage_full() -> i32 {
    unsafe { FULL as i32 }
}

/// Escreve {x0,y0,x1,y1} do retangulo `i` em `out[0..4]`.
/// Fora da faixa: zeros.
///
/// # Safety
/// `out` deve ser valido para 4 escritas de u32.
#[no_mangle]
pub unsafe extern "C" fn rs_damage_get(i: u32, out: *mut u32) {
    if out.is_null() {
        return;
    }
    unsafe {
        let v = if i < COUNT {
            let r = RECTS[i as usize];
            [r.x0, r.y0, r.x1, r.y1]
        } else {
            [0, 0, 0, 0]
        };
        core::ptr::copy_nonoverlapping(v.as_ptr(), out, 4);
    }
}

/// Porta de `mark_dirty` (sem a parte winbuf, que fica no C):
/// clipa em [0,front_w)x[0,front_h), funde por uniao quando nao
/// infla (slack de 4096px^2), anexa ate o limite, senao `full`.
#[no_mangle]
pub extern "C" fn rs_damage_add(x: u32, y: u32, w: u32, h: u32, front_w: u32, front_h: u32) {
    if w == 0 || h == 0 {
        return;
    }
    unsafe {
        if FULL {
            return;
        }
        let x0 = x;
        let y0 = y;
        let mut x1 = x.wrapping_add(w);
        let mut y1 = y.wrapping_add(h);
        if x1 > front_w {
            x1 = front_w;
        }
        if y1 > front_h {
            y1 = front_h;
        }
        if x0 >= x1 || y0 >= y1 {
            return;
        }
        for i in 0..COUNT as usize {
            let r = RECTS[i];
            let ix0 = x0.min(r.x0);
            let iy0 = y0.min(r.y0);
            let ix1 = x1.max(r.x1);
            let iy1 = y1.max(r.y1);
            let area_r = (r.x1 - r.x0).wrapping_mul(r.y1 - r.y0);
            let area_n = (x1 - x0).wrapping_mul(y1 - y0);
            let area_u = (ix1 - ix0).wrapping_mul(iy1 - iy0);
            if area_u <= area_r.wrapping_add(area_n).wrapping_add(MERGE_SLACK) {
                RECTS[i] = Rect { x0: ix0, y0: iy0, x1: ix1, y1: iy1 };
                return;
            }
        }
        if (COUNT as usize) < MAX_RECTS {
            RECTS[COUNT as usize] = Rect { x0, y0, x1, y1 };
            COUNT += 1;
        } else {
            FULL = true;
        }
    }
}

// ---------------- estagio 2: clip/pack/blend puros ----------------

/// Porta de `clip_rect`: intersecta [x,x+w)x[y,y+h) com o clip
/// (cx,cy,cw,ch). Escreve {x,y,w,h} em `out` e retorna 1, ou 0
/// se vazio (out intocado, como no C).
///
/// # Safety
/// `out` valido para 4 escritas de u32.
#[no_mangle]
pub unsafe extern "C" fn rs_gfx_clip_rect(
    x: u32, y: u32, w: u32, h: u32,
    cx: u32, cy: u32, cw: u32, ch: u32,
    out: *mut u32,
) -> i32 {
    if out.is_null() {
        return 0;
    }
    let mut x0 = x;
    let mut y0 = y;
    let mut x1 = x.wrapping_add(w);
    let mut y1 = y.wrapping_add(h);
    let cx1 = cx.wrapping_add(cw);
    let cy1 = cy.wrapping_add(ch);
    if x0 < cx { x0 = cx; }
    if y0 < cy { y0 = cy; }
    if x1 > cx1 { x1 = cx1; }
    if y1 > cy1 { y1 = cy1; }
    if x1 <= x0 || y1 <= y0 {
        return 0;
    }
    unsafe {
        out.write(x0);
        out.add(1).write(y0);
        out.add(2).write(x1 - x0);
        out.add(3).write(y1 - y0);
    }
    1
}

/// Porta de `pack`: RGB 0xRRGGBB -> pixel no formato do framebuffer.
/// Com formato padrao 32bpp (`std32`), e' identidade mascarada.
#[no_mangle]
pub extern "C" fn rs_gfx_pack_rgb(
    rgb: u32, std32: i32,
    rsz: u32, gsz: u32, bsz: u32,
    rpos: u32, gpos: u32, bpos: u32,
) -> u32 {
    if std32 != 0 {
        return rgb & 0xFFFFFFu32;
    }
    let r = (rgb >> 16) & 0xFF;
    let g = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    let rm = (1u32 << rsz).wrapping_sub(1);
    let gm = (1u32 << gsz).wrapping_sub(1);
    let bm = (1u32 << bsz).wrapping_sub(1);
    ((r.wrapping_mul(rm) / 255) << rpos)
        | ((g.wrapping_mul(gm) / 255) << gpos)
        | ((b.wrapping_mul(bm) / 255) << bpos)
}

/// Porta de `unpack_to_rgb`: pixel -> 0xRRGGBB reescalando cada
/// canal pela mascara do campo (mascara 0 -> fator 1, como no C).
#[no_mangle]
pub extern "C" fn rs_gfx_unpack_rgb(
    p: u32,
    rpos: u32, gpos: u32, bpos: u32,
    rm: u32, gm: u32, bm: u32,
) -> u32 {
    let r = (((p >> rpos) & rm).wrapping_mul(255)) / if rm != 0 { rm } else { 1 };
    let g = (((p >> gpos) & gm).wrapping_mul(255)) / if gm != 0 { gm } else { 1 };
    let b = (((p >> bpos) & bm).wrapping_mul(255)) / if bm != 0 { bm } else { 1 };
    (r << 16) | (g << 8) | b
}

/// Porta de `rr_dx`: inset horizontal da linha `dy` de um canto
/// arredondado de raio `r` (circulo inteiro via i64; o C usava
/// i32 — identico para raios saneaveis).
#[no_mangle]
pub extern "C" fn rs_gfx_rr_dx(r: i32, dy: i32) -> i32 {
    let y = (r as i64) - 1 - (dy as i64);
    let rr = (r as i64) * (r as i64);
    let mut dx: i64 = 0;
    while (dx + 1) * (dx + 1) + y * y <= rr {
        dx += 1;
    }
    ((r as i64) - 1 - dx) as i32
}

/// Blend alfa sobre RGB desempatado (a matematica de
/// gfx2d_put_pixel_alpha, sem ler/escrever pixel).
#[no_mangle]
pub extern "C" fn rs_gfx_alpha_blend(src: u32, dst: u32, alpha: u32) -> u32 {
    let sr = (src >> 16) & 0xFF;
    let sg = (src >> 8) & 0xFF;
    let sb = src & 0xFF;
    let dr = (dst >> 16) & 0xFF;
    let dg = (dst >> 8) & 0xFF;
    let db = dst & 0xFF;
    let a = alpha;
    let ia = 255u32.wrapping_sub(a);
    let r = (sr.wrapping_mul(a).wrapping_add(dr.wrapping_mul(ia))) / 255;
    let g = (sg.wrapping_mul(a).wrapping_add(dg.wrapping_mul(ia))) / 255;
    let b = (sb.wrapping_mul(a).wrapping_add(db.wrapping_mul(ia))) / 255;
    (r << 16) | (g << 8) | b
}
