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
