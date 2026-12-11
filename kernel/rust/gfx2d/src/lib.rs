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
/// LUT por canal cacheada pelo formato: o caminho por pixel do
/// kernel (BMPs/blits) chamava esta funcao com 3 divisoes/pixel.
static mut PACK_KEY: (u32, u32, u32, u32, u32, u32) = (99, 99, 99, 0, 0, 0);
static mut PACK_LUT_R: [u32; 256] = [0; 256];
static mut PACK_LUT_G: [u32; 256] = [0; 256];
static mut PACK_LUT_B: [u32; 256] = [0; 256];
static mut UNPACK_KEY: (u32, u32, u32, u32, u32, u32) = (99, 99, 99, 0, 0, 0);
static mut UNPACK_LUT_R: [u32; 256] = [0; 256];
static mut UNPACK_LUT_G: [u32; 256] = [0; 256];
static mut UNPACK_LUT_B: [u32; 256] = [0; 256];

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
    if rsz <= 8 && gsz <= 8 && bsz <= 8 {
        unsafe {
            let key = (rsz, gsz, bsz, rpos, gpos, bpos);
            if PACK_KEY != key {
                let rm = (1u32 << rsz) - 1;
                let gm = (1u32 << gsz) - 1;
                let bm = (1u32 << bsz) - 1;
                for i in 0..256u32 {
                    PACK_LUT_R[i as usize] = ((i * rm / 255) << rpos);
                    PACK_LUT_G[i as usize] = ((i * gm / 255) << gpos);
                    PACK_LUT_B[i as usize] = ((i * bm / 255) << bpos);
                }
                PACK_KEY = key;
            }
            return PACK_LUT_R[r as usize] | PACK_LUT_G[g as usize] | PACK_LUT_B[b as usize];
        }
    }
    let rm = (1u32 << rsz).wrapping_sub(1);
    let gm = (1u32 << gsz).wrapping_sub(1);
    let bm = (1u32 << bsz).wrapping_sub(1);
    ((r.wrapping_mul(rm) / 255) << rpos)
        | ((g.wrapping_mul(gm) / 255) << gpos)
        | ((b.wrapping_mul(bm) / 255) << bpos)
}

/// Porta de `unpack_to_rgb`: pixel -> 0xRRGGBB reescalando cada
/// canal pela mascara do campo (mascara 0 -> fator 1, como no C).
/// LUT por canal cacheada (mascaras <= 255; senao formula direta).
#[no_mangle]
pub extern "C" fn rs_gfx_unpack_rgb(
    p: u32,
    rpos: u32, gpos: u32, bpos: u32,
    rm: u32, gm: u32, bm: u32,
) -> u32 {
    if rm <= 255 && gm <= 255 && bm <= 255 {
        unsafe {
            let key = (rpos, gpos, bpos, rm, gm, bm);
            if UNPACK_KEY != key {
                for i in 0..256u32 {
                    UNPACK_LUT_R[i as usize] = (i * 255) / if rm != 0 { rm } else { 1 };
                    UNPACK_LUT_G[i as usize] = (i * 255) / if gm != 0 { gm } else { 1 };
                    UNPACK_LUT_B[i as usize] = (i * 255) / if bm != 0 { bm } else { 1 };
                }
                UNPACK_KEY = key;
            }
            let r = UNPACK_LUT_R[((p >> rpos) & rm) as usize];
            let g = UNPACK_LUT_G[((p >> gpos) & gm) as usize];
            let b = UNPACK_LUT_B[((p >> bpos) & bm) as usize];
            return (r << 16) | (g << 8) | b;
        }
    }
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

// ---------------- estagio 3: contabilidade dos caches de BMP ----------------
// As tabelas continuam no C (bmp_cache_t[48], bmp_scaled_cache_t[64]);
// esta secao decide slot/find/eviccao sobre elas. Layouts conferidos
// por _Static_assert no gfx2d.c:
//   bmp_cache_t:       path[64]@0, w@64, h@68, rgba@72, size 80
//   bmp_scaled_cache_t: path[64]@0, tw@64, th@68, rgba@72, opaque@80,
//                       packed@81, pitch@84, ggtt@88, npages@92, pmm@96, size 104

const BMP_N: usize = 48;
const BMP_STRIDE: usize = 80;
const BMP_W: usize = 64;
const BMP_H: usize = 68;
const BMP_RGBA: usize = 72;
const BS_N: usize = 64;
const BS_STRIDE: usize = 104;
const BS_TW: usize = 64;
const BS_TH: usize = 68;
const BS_RGBA: usize = 72;
const BS_OPAQUE: usize = 80;
const BS_PACKED: usize = 81;
const BS_PITCH: usize = 84;
const BS_GGTT: usize = 88;
const BS_NPAGES: usize = 92;
const BS_PMM: usize = 96;

fn rd_u8(p: *const u8, off: usize) -> u8 {
    unsafe { p.add(off).read_unaligned() }
}
fn rd_u32(p: *const u8, off: usize) -> u32 {
    unsafe { (p.add(off) as *const u32).read_unaligned() }
}
fn rd_i32(p: *const u8, off: usize) -> i32 {
    rd_u32(p, off) as i32
}
fn rd_u64(p: *const u8, off: usize) -> u64 {
    unsafe { (p.add(off) as *const u64).read_unaligned() }
}
fn wr_u8(p: *mut u8, off: usize, v: u8) {
    unsafe { p.add(off).write_unaligned(v) }
}
fn wr_u32(p: *mut u8, off: usize, v: u32) {
    unsafe { (p.add(off) as *mut u32).write_unaligned(v) }
}
fn wr_i32(p: *mut u8, off: usize, v: i32) {
    wr_u32(p, off, v as u32)
}
fn wr_u64(p: *mut u8, off: usize, v: u64) {
    unsafe { (p.add(off) as *mut u64).write_unaligned(v) }
}
fn path_eq(entry: *const u8, path: *const u8) -> bool {
    for i in 0..64 {
        let a = rd_u8(entry, i);
        let b = rd_u8(path, i);
        if a != b {
            return false;
        }
        if a == 0 {
            return true;
        }
    }
    false
}
fn write_path(entry: *mut u8, path: *const u8) {
    for i in 0..64 {
        wr_u8(entry, i, 0);
    }
    for i in 0..63 {
        let b = rd_u8(path, i);
        wr_u8(entry, i, b);
        if b == 0 {
            break;
        }
    }
    wr_u8(entry, 63, 0);
}
fn wr_out_i32(p: *mut i32, v: i32) {
    if !p.is_null() { unsafe { p.write(v) } }
}
fn wr_out_u32(p: *mut u32, v: u32) {
    if !p.is_null() { unsafe { p.write(v) } }
}
fn wr_out_u64(p: *mut u64, v: u64) {
    if !p.is_null() { unsafe { p.write(v) } }
}

/// Indice do BMP em cache com esse path (rgba!=0), ou -1.
/// Porta de bmp_cache_find sobre a tabela do C.
///
/// # Safety
/// `table` = bmp_cache[48] do C; `path` = string C.
#[no_mangle]
pub unsafe extern "C" fn rs_bmp_cache_find(table: *const u8, path: *const u8) -> i32 {
    if table.is_null() || path.is_null() {
        return -1;
    }
    for i in 0..BMP_N {
        let e = table.add(i * BMP_STRIDE);
        if rd_u64(e, BMP_RGBA) != 0 && path_eq(e, path) {
            return i as i32;
        }
    }
    -1
}

static mut BMP_NEXT: u32 = 0;

/// Instala BMP decodificado (porta de bmp_cache_install): hit ->
/// retorna o slot existente (*hit=1, tabela intocada); senao o
/// primeiro slot vazio; cheio -> despeja round-robin e devolve
/// o despejado em evict_* (o C libera o buffer antigo).
/// Retorna o indice do slot.
///
/// # Safety
/// `table` = bmp_cache[48]; saidas validas ou nulas.
#[no_mangle]
pub unsafe extern "C" fn rs_bmp_cache_install(
    table: *mut u8, path: *const u8, rgba: u64, w: i32, h: i32,
    hit: *mut i32, evict_rgba: *mut u64, evict_w: *mut i32, evict_h: *mut i32,
) -> i32 {
    wr_out_i32(hit, 0);
    wr_out_u64(evict_rgba, 0);
    wr_out_i32(evict_w, 0);
    wr_out_i32(evict_h, 0);
    if table.is_null() || path.is_null() {
        return -1;
    }
    let found = rs_bmp_cache_find(table, path);
    if found >= 0 {
        wr_out_i32(hit, 1);
        return found;
    }
    let mut idx: i32 = -1;
    for i in 0..BMP_N {
        if rd_u64(table.add(i * BMP_STRIDE), BMP_RGBA) == 0 {
            idx = i as i32;
            break;
        }
    }
    if idx < 0 {
        unsafe {
            idx = (BMP_NEXT % BMP_N as u32) as i32;
            BMP_NEXT = BMP_NEXT.wrapping_add(1);
        }
        let e = table.add(idx as usize * BMP_STRIDE);
        wr_out_u64(evict_rgba, rd_u64(e, BMP_RGBA));
        wr_out_i32(evict_w, rd_i32(e, BMP_W));
        wr_out_i32(evict_h, rd_i32(e, BMP_H));
    }
    let e = table.add(idx as usize * BMP_STRIDE);
    write_path(e, path);
    wr_i32(e, BMP_W, w);
    wr_i32(e, BMP_H, h);
    wr_u64(e, BMP_RGBA, rgba);
    idx
}

/// Indice do escalado (path+tw+th, rgba!=0) ou -1.
///
/// # Safety
/// `table` = bmp_scaled_cache[64]; `path` = string C.
#[no_mangle]
pub unsafe extern "C" fn rs_bmp_scaled_find(table: *const u8, path: *const u8, tw: i32, th: i32) -> i32 {
    if table.is_null() || path.is_null() {
        return -1;
    }
    for i in 0..BS_N {
        let e = table.add(i * BS_STRIDE);
        if rd_u64(e, BS_RGBA) != 0 && rd_i32(e, BS_TW) == tw && rd_i32(e, BS_TH) == th && path_eq(e, path) {
            return i as i32;
        }
    }
    -1
}

static mut BS_NEXT: u32 = 0;

/// Instala escalado (porta de bmp_scaled_install): hit ->
/// *hit=1 e slot existente; senao slot = NEXT++ & 63 (sempre,
/// mesmo com slots vazios — como no C), despeja o ocupante em
/// evict_* (o C faz unmap/free do antigo) e escreve a entrada.
/// Retorna o indice do slot.
///
/// # Safety
/// `table` = bmp_scaled_cache[64]; saidas validas ou nulas.
#[no_mangle]
pub unsafe extern "C" fn rs_bmp_scaled_install(
    table: *mut u8, path: *const u8, rgba: u64, tw: i32, th: i32,
    packed: i32, opaque: i32, pitch: u32, pmm: i32,
    hit: *mut i32, evict_rgba: *mut u64, evict_ggtt: *mut u32,
    evict_npages: *mut u32, evict_pitch: *mut u32, evict_th: *mut i32, evict_pmm: *mut i32,
) -> i32 {
    wr_out_i32(hit, 0);
    wr_out_u64(evict_rgba, 0);
    wr_out_u32(evict_ggtt, 0);
    wr_out_u32(evict_npages, 0);
    wr_out_u32(evict_pitch, 0);
    wr_out_i32(evict_th, 0);
    wr_out_i32(evict_pmm, 0);
    if table.is_null() || path.is_null() {
        return -1;
    }
    let found = rs_bmp_scaled_find(table, path, tw, th);
    if found >= 0 {
        wr_out_i32(hit, 1);
        return found;
    }
    let idx: usize = unsafe {
        let v = (BS_NEXT & 63) as usize;
        BS_NEXT = BS_NEXT.wrapping_add(1);
        v
    };
    let e = table.add(idx * BS_STRIDE);
    let old_rgba = rd_u64(e, BS_RGBA);
    if old_rgba != 0 {
        wr_out_u64(evict_rgba, old_rgba);
        wr_out_u32(evict_ggtt, rd_u32(e, BS_GGTT));
        wr_out_u32(evict_npages, rd_u32(e, BS_NPAGES));
        wr_out_u32(evict_pitch, rd_u32(e, BS_PITCH));
        wr_out_i32(evict_th, rd_i32(e, BS_TH));
        wr_out_i32(evict_pmm, rd_u8(e, BS_PMM) as i32);
    }
    write_path(e, path);
    wr_i32(e, BS_TW, tw);
    wr_i32(e, BS_TH, th);
    wr_u64(e, BS_RGBA, rgba);
    wr_u8(e, BS_OPAQUE, opaque as u8);
    wr_u8(e, BS_PACKED, packed as u8);
    wr_u32(e, BS_PITCH, pitch);
    wr_u32(e, BS_GGTT, 0xFFFF_FFFF);
    wr_u32(e, BS_NPAGES, 0);
    wr_u8(e, BS_PMM, pmm as u8);
    idx as i32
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
