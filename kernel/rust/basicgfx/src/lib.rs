//! BasicGfx em Rust: driver basico generico de framebuffer.
//!
//! Papel equivalente ao Microsoft Basic Display Driver: dono do
//! framebuffer linear, back/front buffers, winbufs, damage e
//! apresentacao. Nao e a API de aceleracao: submissao/fence/GPU
//! pertencem ao IronGFX/IGPU.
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
pub unsafe extern "C" fn rs_basic_clip_rect(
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
pub extern "C" fn rs_basic_pack_rgb(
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
pub extern "C" fn rs_basic_unpack_rgb(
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
/// i32 - identico para raios saneaveis).
#[no_mangle]
pub extern "C" fn rs_basic_rr_dx(r: i32, dy: i32) -> i32 {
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
// por _Static_assert no basicgfx.c:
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
/// mesmo com slots vazios - como no C), despeja o ocupante em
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
/// basicgfx_put_pixel_alpha, sem ler/escrever pixel).
#[no_mangle]
pub extern "C" fn rs_basic_alpha_blend(src: u32, dst: u32, alpha: u32) -> u32 {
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

// ================= DRIVER COMPLETO (estagio 4) =================
// Todo o basicgfx.c vivo neste crate (estado, desenho, BMP,
// present/flip, fila de render, winbufs); o .c vira shim com
// ops de kernel + fallback C completo na branch #else.
// Damage/clip/pack/blend/caches ja viviam aqui (estagios 1-3).

use core::sync::atomic::{AtomicU32, AtomicU64, Ordering};

#[repr(C)]
pub struct BasicgfxOps {
    pub serial: unsafe extern "C" fn(*const u8),
    pub kmalloc: unsafe extern "C" fn(u64) -> *mut u8,
    pub kfree: unsafe extern "C" fn(*mut u8),
    pub pmm_alloc_page: unsafe extern "C" fn() -> *mut u8,
    pub pmm_alloc_pages: unsafe extern "C" fn(u32) -> *mut u8,
    pub pmm_free_page: unsafe extern "C" fn(*mut u8),
    pub map_wc: unsafe extern "C" fn(u64, u64),
    pub map_page: unsafe extern "C" fn(u64, u64, u64) -> i32,
    pub map_range_in: unsafe extern "C" fn(*mut u8, u64, *const u64, u32, u64) -> i32,
    pub unmap_range: unsafe extern "C" fn(u64, u32),
    pub virt_to_phys: unsafe extern "C" fn(u64) -> u64,
    pub kernel_pml4: unsafe extern "C" fn() -> *mut u8,
    pub switch_pml4: unsafe extern "C" fn(*mut u8),
    pub vfs_stat_size: unsafe extern "C" fn(*const u8) -> i64,
    pub vfs_read: unsafe extern "C" fn(*const u8, *mut u8, u32) -> i32,
    pub ticks: unsafe extern "C" fn() -> u64,
    pub sleep_ms: unsafe extern "C" fn(u32),
    pub current_cr3: unsafe extern "C" fn() -> u64,
    pub cpu_index: unsafe extern "C" fn() -> i32,
    pub cpu_count: unsafe extern "C" fn() -> i32,
    pub lapic_ids: unsafe extern "C" fn() -> *const u8,
    pub lapic_send_ipi: unsafe extern "C" fn(u8, u8),
    pub charge_work: unsafe extern "C" fn(i32, u64),
    pub simd_guard_begin: unsafe extern "C" fn(i32) -> i32,
    pub simd_guard_end: unsafe extern "C" fn(i32),
    pub font8x16: *const u8,
}
static mut GOPS: Option<BasicgfxOps> = None;
fn gops() -> &'static BasicgfxOps {
    unsafe { GOPS.as_ref().unwrap() }
}
fn sl(s: &[u8]) {
    unsafe { (gops().serial)(s.as_ptr()) }
}
fn shex(v: u32) {
    let hex = b"0123456789ABCDEF";
    let mut h = [0u8; 11];
    h[0] = b'0';
    h[1] = b'x';
    let mut i = 7i32;
    while i >= 0 {
        h[(2 + (7 - i)) as usize] = hex[((v >> (i as u32 * 4)) & 0xF) as usize];
        i -= 1;
    }
    h[10] = 0;
    sl(&h[..11]);
}
fn sdec(v_in: u32) {
    let mut v = v_in;
    let mut t = [0u8; 16];
    let mut j = 0usize;
    if v == 0 {
        sl(b"0\0");
        return;
    }
    while v > 0 {
        t[j] = b'0' + (v % 10) as u8;
        j += 1;
        v /= 10;
    }
    while j > 0 {
        j -= 1;
        sl(&[t[j], 0]);
    }
}
fn memset0(p: *mut u8, n: usize) {
    unsafe { core::ptr::write_bytes(p, 0, n) }
}
fn pause2() {
    unsafe { core::arch::asm!("pause", options(nostack)) };
}
fn rdtsc2() -> u64 {
    let lo: u32;
    let hi: u32;
    unsafe { core::arch::asm!("rdtsc", out("eax") lo, out("edx") hi, options(nostack, preserves_flags)) };
    ((hi as u64) << 32) | lo as u64
}
fn clflush_range(p: *const u8, len: usize) {
    unsafe {
        let mut a = (p as u64) & !63u64;
        let e = (p as u64) + len as u64;
        while a < e {
            core::arch::asm!("clflush [{a}]", a = in(reg) a, options(nostack));
            a += 64;
        }
        core::arch::asm!("sfence", options(nostack));
    }
}

// spinlocks identicos (irqsave com token / try / plain)
fn lock_acquire(l: &AtomicU32) -> u64 {
    let f: u64;
    unsafe { core::arch::asm!("pushfq; pop {}", out(reg) f, options(nostack)) };
    unsafe { core::arch::asm!("cli", options(nostack)) };
    loop {
        if l.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            break;
        }
        while l.load(Ordering::Relaxed) != 0 {
            pause2();
        }
    }
    f
}
fn lock_try_acquire(l: &AtomicU32) -> Option<u64> {
    let f: u64;
    unsafe { core::arch::asm!("pushfq; pop {}", out(reg) f, options(nostack)) };
    unsafe { core::arch::asm!("cli", options(nostack)) };
    if l.compare_exchange(0, 1, Ordering::Acquire, Ordering::Relaxed).is_err() {
        unsafe { core::arch::asm!("push {}; popfq", in(reg) f, options(nostack)) };
        return None;
    }
    Some(f)
}
fn lock_release(l: &AtomicU32, f: u64) {
    l.store(0, Ordering::Release);
    unsafe { core::arch::asm!("push {}; popfq", in(reg) f, options(nostack)) };
}
fn lock_plain_acquire(l: &AtomicU32) {
    loop {
        if l.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            break;
        }
        while l.load(Ordering::Relaxed) != 0 {
            pause2();
        }
    }
}
fn lock_plain_release(l: &AtomicU32) {
    l.store(0, Ordering::Release);
}

const VMM_PRESENT: u64 = 1;
const VMM_WRITE: u64 = 2;
const VMM_USER: u64 = 4;
const BASICGFX_MAX_BACKBUF: u64 = 256 * 1024 * 1024;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct FbInfo {
    pub addr: *mut u32,
    pub width: u32,
    pub height: u32,
    pub pitch: u32,
    pub bpp: u32,
    pub rpos: u8,
    pub rsz: u8,
    pub gpos: u8,
    pub gsz: u8,
    pub bpos: u8,
    pub bsz: u8,
    pub _pad: [u8; 2],
}
#[repr(C)]
pub struct Winbuf {
    pub buf: *mut u8,
    pub display_buf: *mut u8,
    pub w: u32,
    pub h: u32,
    pub pitch: u32,
    pub dirty: i32,
    pub pmm_backed: i32,
    pub pages: u32,
    pub display_pmm_backed: i32,
    pub display_pages: u32,
    pub ggtt_off: u32,
    pub gen: u32,
    pub user_mapped: i32,
    pub owner_tid: i32,
    pub znext: *mut Winbuf,
}

extern "C" {
    fn irongfx_ready() -> i32;
    fn irongfx_begin() -> i32;
    fn irongfx_emit_copy(dst: u32, dpitch: u32, dx: i32, dy: i32, src: u32, spitch: u32, sx: i32, sy: i32, w: i32, h: i32);
    fn irongfx_emit_fill(dst: u32, pitch: u32, x: i32, y: i32, w: i32, h: i32, cor: u32);
    fn irongfx_end() -> i32;
    fn irongfx_end_fence() -> u32;
    fn irongfx_wait_idle() -> i32;
    fn irongfx_wait_fence(seq: u32) -> i32;
    fn irongfx_gpu_busy_cycles() -> u64;
    fn igpu_ggtt_map_pages(phys: *const u64, npages: u32) -> u32;
    fn igpu_ggtt_map_scanout(phys: *const u64, npages: u32) -> u32;
    fn igpu_ggtt_unmap(ggtt_off: u32, npages: u32);
    fn igpu_ggtt_stats(free: *mut u32, total: *mut u32, stolen: *mut u32);
    fn igpu_fb_ggtt_offset() -> u32;
    fn igpu_plane_set_surf(ggtt_off: u32) -> i32;
    fn igpu_plane_surf_live() -> u32;
    fn igpu_plane_wait_live(ggtt_off: u32) -> i32;
    fn igpu_plane_evade_vblank() -> i32;
    fn igpu_frame_counter() -> u32;
    fn igpu_wait_vblank(frame_now: u32) -> i32;
    fn bochs_gpu_ready() -> i32;
}

static mut FRONT: FbInfo = FbInfo { addr: core::ptr::null_mut(), width: 0, height: 0, pitch: 0, bpp: 0, rpos: 0, rsz: 0, gpos: 0, gsz: 0, bpos: 0, bsz: 0, _pad: [0; 2] };
static mut BACK: *mut u8 = core::ptr::null_mut();
static mut BACK_SIZE: u32 = 0;
static mut BPPB: u32 = 4;
static mut CLIP_X: u32 = 0;
static mut CLIP_Y: u32 = 0;
static mut CLIP_W: u32 = 0;
static mut CLIP_H: u32 = 0;
static mut RT_BUF: *mut u8 = core::ptr::null_mut();
static mut RT_PITCH: u32 = 0;
static mut RT_W: u32 = 0;
static mut RT_H: u32 = 0;
static mut RT_CLIP_X: u32 = 0;
static mut RT_CLIP_Y: u32 = 0;
static mut RT_CLIP_W: u32 = 0;
static mut RT_CLIP_H: u32 = 0;
static mut RT_IS_WINBUF: i32 = 0;
static mut WINBUF_DIRTY: i32 = 0;
static mut CUR_WB: *mut Winbuf = core::ptr::null_mut();
static mut FRONT_STD32: i32 = 0;
static mut UM_RM: u32 = 0;
static mut UM_GM: u32 = 0;
static mut UM_BM: u32 = 0;
static mut BLT_BACK_GGTT: u32 = !0u32;
static mut BLT_PGPHYS: [u64; 4096] = [0; 4096];
static mut BACK2: *mut u8 = core::ptr::null_mut();
static mut BLT_BACK2_GGTT: u32 = !0u32;
static mut FLIP_CPU: [*mut u8; 3] = [core::ptr::null_mut(); 3];
static mut FLIP_GGTT: [u32; 3] = [0; 3];
static mut FLIP_DISP: i32 = 0;
static mut FLIP_DRAW: i32 = 1;
static mut FLIP_FREE: i32 = 2;
static mut FLIP_READY: i32 = 0;
static mut FLIP_ENABLED: i32 = 0;
static mut FLIP_HOLD: i32 = 0;
static mut FLIP_PENDING: i32 = 0; // flip adiado: completar no vblank
static mut FLIP_REMAP_CR3: u64 = 0;
const FX_ARENA_VA_FLIP: u64 = 0x1000_0000;
const FLIP_MAX_PAGES: usize = 2048;
static mut FLIP_PHYS: [[u64; FLIP_MAX_PAGES]; 3] = [[0; FLIP_MAX_PAGES]; 3];
static mut FLIP_NPAGES: u32 = 0;
static mut FLIP_REMAP_OK: i32 = 0;
static mut FLIP_LAST_TICK: u64 = 0;
static mut FLIP_COUNT: u64 = 0;
static mut GPU_BATCHES: u64 = 0;
static mut GPU_FALLBACKS: u64 = 0;
static mut PRESENT_RECHECKS: u64 = 0;
static mut GPU_WIN_BLITS: u64 = 0;
static mut GPU_WIN_CPU: u64 = 0;
static mut GPU_BMP_BLITS: u64 = 0;
static mut PRESENT_FRAMES: u32 = 0;
static mut PRESENT_PENDING_FENCE: u32 = 0;
static mut PRESENT_PENDING_VERIFIED: i32 = 0;
static mut BLT_PRESENT_VERIFIED: i32 = 0;
static mut GFX_BACK_VA_BASE: u64 = 0x0000_0001_0000_0000;
static GFX_LOCK: AtomicU32 = AtomicU32::new(0);
static GLYPH_LOCK: AtomicU32 = AtomicU32::new(0);
static mut GFX_LOCK_FLAGS: [u64; 32] = [0; 32];

fn pack(rgb: u32) -> u32 {
    unsafe { rs_basic_pack_rgb(rgb, FRONT_STD32, FRONT.rsz as u32, FRONT.gsz as u32, FRONT.bsz as u32, FRONT.rpos as u32, FRONT.gpos as u32, FRONT.bpos as u32) }
}
fn unpack_to_rgb(p: u32) -> u32 {
    unsafe { rs_basic_unpack_rgb(p, FRONT.rpos as u32, FRONT.gpos as u32, FRONT.bpos as u32, UM_RM, UM_GM, UM_BM) }
}
unsafe fn write_px(p: *mut u8, packed: u32) {
    unsafe {
        if BPPB == 3 {
            p.write(packed as u8);
            p.add(1).write((packed >> 8) as u8);
            p.add(2).write((packed >> 16) as u8);
        } else {
            (p as *mut u32).write_volatile(packed);
        }
    }
}
unsafe fn read_px(p: *const u8) -> u32 {
    unsafe {
        if BPPB == 3 {
            p.read() as u32 | ((p.add(1).read() as u32) << 8) | ((p.add(2).read() as u32) << 16)
        } else {
            (p as *const u32).read_volatile()
        }
    }
}
fn mark_dirty(x: u32, y: u32, w: u32, h: u32) {
    unsafe {
        if RT_IS_WINBUF != 0 {
            WINBUF_DIRTY = 1;
            if !CUR_WB.is_null() {
                (*CUR_WB).dirty = 1;
            }
            return;
        }
        rs_damage_add(x, y, w, h, FRONT.width, FRONT.height);
    }
}
fn clip_rect(x: *mut u32, y: *mut u32, w: *mut u32, h: *mut u32) -> i32 {
    unsafe {
        let mut o = [0u32; 4];
        let r = rs_basic_clip_rect(*x, *y, *w, *h, RT_CLIP_X, RT_CLIP_Y, RT_CLIP_W, RT_CLIP_H, o.as_mut_ptr());
        if r == 0 {
            return 0;
        }
        *x = o[0];
        *y = o[1];
        *w = o[2];
        *h = o[3];
        1
    }
}

// ---- SIMD (deteccao por CPU + guard do sched) ----
static mut AVX2_STATE: [i32; 32] = [0; 32];
static mut SSE2_STATE: [i32; 32] = [0; 32];
fn cpu_idx() -> usize {
    unsafe {
        let c = (gops().cpu_index)();
        if c < 0 || c >= 32 { 0 } else { c as usize }
    }
}
fn avx2_ready() -> i32 {
    unsafe {
        let cpu = cpu_idx();
        let st = core::ptr::read_volatile(&raw const AVX2_STATE[cpu]);
        if st != 0 {
            return if st == 2 { 1 } else { 0 };
        }
        let mut ok = 0;
        let r0 = core::arch::x86_64::__cpuid(0);
        if r0.eax >= 7 {
            let r1 = core::arch::x86_64::__cpuid(1);
            let has_avx = (r1.ecx >> 28) & 1;
            let has_osx = (r1.ecx >> 27) & 1;
            let r7 = core::arch::x86_64::__cpuid_count(7, 0);
            let has_avx2 = (r7.ebx >> 5) & 1;
            if has_avx != 0 && has_osx != 0 && has_avx2 != 0 {
                let mut cr4: u64;
                core::arch::asm!("mov {}, cr4", out(reg) cr4, options(nostack, preserves_flags));
                core::arch::asm!("mov cr4, {}", in(reg) cr4 | (1u64 << 18), options(nostack));
                let (lo, hi): (u32, u32);
                core::arch::asm!("xgetbv", out("eax") lo, out("edx") hi, in("ecx") 0u32, options(nostack, preserves_flags));
                let xcr0 = ((hi as u64) << 32) | lo as u64;
                if xcr0 & 0x6 != 0x6 {
                    let nv = xcr0 | 0x6;
                    core::arch::asm!("xsetbv", in("ecx") 0u32, in("eax") nv as u32, in("edx") (nv >> 32) as u32, options(nostack));
                }
                ok = 1;
            }
        }
        core::ptr::write_volatile(&raw mut AVX2_STATE[cpu], if ok != 0 { 2 } else { 1 });
        ok
    }
}
fn sse2_ready() -> i32 {
    unsafe {
        let cpu = cpu_idx();
        let st = core::ptr::read_volatile(&raw const SSE2_STATE[cpu]);
        if st != 0 {
            return if st == 2 { 1 } else { 0 };
        }
        let mut ok = 0;
        let r0 = core::arch::x86_64::__cpuid(0);
        if r0.eax >= 1 {
            let r1 = core::arch::x86_64::__cpuid(1);
            ok = ((r1.edx >> 26) & 1) as i32;
        }
        core::ptr::write_volatile(&raw mut SSE2_STATE[cpu], if ok != 0 { 2 } else { 1 });
        ok
    }
}
fn copy_row_avx2(dst: *mut u8, src: *const u8, bytes: u32) {
    unsafe {
        let mut i = 0u32;
        while i + 32 <= bytes {
            core::arch::asm!("vmovdqu ymm0, [{s}]", "vmovdqu [{d}], ymm0", s = in(reg) src.add(i as usize), d = in(reg) dst.add(i as usize), options(nostack));
            i += 32;
        }
        while i + 16 <= bytes {
            core::arch::asm!("vmovdqu xmm0, [{s}]", "vmovdqu [{d}], xmm0", s = in(reg) src.add(i as usize), d = in(reg) dst.add(i as usize), options(nostack));
            i += 16;
        }
        while i < bytes {
            dst.add(i as usize).write(src.add(i as usize).read());
            i += 1;
        }
        core::arch::asm!("vzeroupper", options(nostack));
    }
}
fn copy_row_sse2(dst: *mut u8, src: *const u8, bytes: u32) {
    unsafe {
        let mut i = 0u32;
        while i + 16 <= bytes {
            core::arch::asm!("movdqu xmm0, [{s}]", "movdqu [{d}], xmm0", s = in(reg) src.add(i as usize), d = in(reg) dst.add(i as usize), options(nostack));
            i += 16;
        }
        while i < bytes {
            dst.add(i as usize).write(src.add(i as usize).read());
            i += 1;
        }
    }
}
fn fill_row_sse2(row: *mut u32, n: u32, p: u32) {
    unsafe {
        core::arch::asm!("movd {p:e}, xmm0", "pshufd xmm0, xmm0, 0", p = in(reg) p, options(nostack));
        let mut i = 0u32;
        while i + 4 <= n {
            core::arch::asm!("movdqu xmm0, [{r}]", r = in(reg) row.add(i as usize), options(nostack));
            i += 4;
        }
        while i < n {
            row.add(i as usize).write_volatile(p);
            i += 1;
        }
    }
}
fn fill_row_avx2(row: *mut u32, n: u32, p: u32) {
    unsafe {
        core::arch::asm!("vmovd {p:e}, xmm0", "vpbroadcastd ymm0, xmm0", p = in(reg) p, options(nostack));
        let mut i = 0u32;
        while i + 8 <= n {
            core::arch::asm!("vmovdqu ymm0, [{r}]", r = in(reg) row.add(i as usize), options(nostack));
            i += 8;
        }
        while i < n {
            row.add(i as usize).write_volatile(p);
            i += 1;
        }
        core::arch::asm!("vzeroupper", options(nostack));
    }
}
fn copy_row(dst: *mut u8, src: *const u8, bytes: u32) {
    unsafe {
        if bytes >= 32 && avx2_ready() != 0 {
            let g = (gops().simd_guard_begin)(1);
            copy_row_avx2(dst, src, bytes);
            if g != 0 {
                (gops().simd_guard_end)(1);
            }
        } else if bytes >= 16 && sse2_ready() != 0 {
            let g = (gops().simd_guard_begin)(0);
            copy_row_sse2(dst, src, bytes);
            if g != 0 {
                (gops().simd_guard_end)(0);
            }
        } else {
            core::ptr::copy_nonoverlapping(src, dst, bytes as usize);
        }
    }
}

fn drv_init(fb: *const FbInfo) {
    unsafe {
        // (continua no chunk B via init_inner)
        init_inner(fb);
    }
}
fn init_inner(fb: *const FbInfo) {
    unsafe {
        FRONT = *fb;
        BPPB = FRONT.bpp / 8;
        if BPPB != 3 && BPPB != 4 {
            BPPB = 4;
        }
        FRONT_STD32 = if FRONT.bpp == 32 && FRONT.rpos == 16 && FRONT.gpos == 8 && FRONT.bpos == 0 && FRONT.rsz == 8 && FRONT.gsz == 8 && FRONT.bsz == 8 { 1 } else { 0 };
        BACK_SIZE = FRONT.pitch * FRONT.height;
        (gops().map_wc)(FRONT.addr as u64, BACK_SIZE as u64);
        BACK = core::ptr::null_mut();
        BLT_BACK_GGTT = !0u32;
        let npages = (BACK_SIZE + 4095) / 4096;
        let want_blit = BPPB == 4 && npages <= 4096 && irongfx_ready() != 0;
        if BACK_SIZE > 0 && BACK_SIZE as u64 <= BASICGFX_MAX_BACKBUF {
            if want_blit {
                BACK = core::ptr::null_mut();
            } else {
                BACK = (gops().kmalloc)(BACK_SIZE as u64);
            }
            if BACK.is_null() {
                let va = GFX_BACK_VA_BASE;
                let mut ok = 1;
                for i in 0..npages {
                    let pg = (gops().pmm_alloc_page)();
                    if pg.is_null() {
                        ok = 0;
                        break;
                    }
                    if want_blit {
                        BLT_PGPHYS[i as usize] = pg as u64;
                    }
                    if (gops().map_page)(va + (i as u64) * 4096, pg as u64, VMM_PRESENT | VMM_WRITE) != 0 {
                        ok = 0;
                        break;
                    }
                }
                if ok != 0 {
                    BACK = va as *mut u8;
                }
            } else if want_blit {
                for i in 0..npages {
                    BLT_PGPHYS[i as usize] = (BACK as u64) + (i as u64) * 4096;
                }
            }
        }
        if !BACK.is_null() {
            memset0(BACK, BACK_SIZE as usize);
        }
        if !BACK.is_null() && want_blit {
            let mut ok = 1;
            for i in 0..npages {
                if BLT_PGPHYS[i as usize] >= 0x1_0000_0000 {
                    ok = 0;
                    break;
                }
            }
            if ok != 0 {
                let off = igpu_ggtt_map_scanout(BLT_PGPHYS.as_ptr(), npages); /* scanout: UC */
                if off != !0u32 {
                    BLT_BACK_GGTT = off;
                    sl(b"[KLOG] BasicGfx: present via BCS blitter ativo phys0=\0");
                    shex(BLT_PGPHYS[0] as u32);
                    sl(b" ggtt=\0");
                    shex(off);
                    sl(b"\n\0");
                } else {
                    sl(b"[KLOG] BasicGfx: sem run GGTT p/ backbuffer, present via CPU\n\0");
                }
            }
            if ok == 0 {
                sl(b"[KLOG] BasicGfx: backbuffer >=4GB, present via CPU\n\0");
            }
        }
        if !BACK.is_null() && BLT_BACK_GGTT != !0u32 && BPPB == 4 {
            let va2 = GFX_BACK_VA_BASE + (npages as u64) * 4096;
            let mut ok = 1;
            for i in 0..npages {
                let pg = (gops().pmm_alloc_page)();
                if pg.is_null() {
                    ok = 0;
                    break;
                }
                BLT_PGPHYS[i as usize] = pg as u64;
                if (gops().map_page)(va2 + (i as u64) * 4096, pg as u64, VMM_PRESENT | VMM_WRITE) != 0 {
                    ok = 0;
                    break;
                }
            }
            if ok != 0 {
                BACK2 = va2 as *mut u8;
                memset0(BACK2, BACK_SIZE as usize);
                let off2 = igpu_ggtt_map_scanout(BLT_PGPHYS.as_ptr(), npages); /* scanout: UC */
                if off2 != !0u32 {
                    BLT_BACK2_GGTT = off2;
                    sl(b"[KLOG] BasicGfx: backbuffer2 p/ flip ativo phys0=\0");
                    shex(BLT_PGPHYS[0] as u32);
                    sl(b" ggtt=\0");
                    shex(off2);
                    sl(b"\n\0");
                }
            }
            if BLT_BACK2_GGTT == !0u32 {
                sl(b"[KLOG] BasicGfx: sem backbuffer2, flip indisponivel\n\0");
            }
        }
        FLIP_CPU[0] = FRONT.addr as *mut u8;
        FLIP_GGTT[0] = igpu_fb_ggtt_offset();
        FLIP_CPU[1] = BACK;
        FLIP_GGTT[1] = BLT_BACK_GGTT;
        FLIP_CPU[2] = BACK2;
        FLIP_GGTT[2] = BLT_BACK2_GGTT;
        FLIP_DISP = 0;
        FLIP_DRAW = 1;
        FLIP_FREE = 2;
        FLIP_ENABLED = 0;
        FLIP_LAST_TICK = 0;
        let ready_cond = !BACK.is_null() && !BACK2.is_null() && BLT_BACK_GGTT != !0u32 && BLT_BACK2_GGTT != !0u32;
        FLIP_READY = if ready_cond { 1 } else { 0 };
        FLIP_NPAGES = (BACK_SIZE + 4095) / 4096;
        FLIP_REMAP_OK = 0;
        if ready_cond && (FLIP_NPAGES as usize) <= FLIP_MAX_PAGES {
            let mut ok = 1;
            let phys_base = FLIP_PHYS.as_mut_ptr() as *mut u64;
            for k in 0..3usize {
                let cpu_k = FLIP_CPU[k];
                if cpu_k.is_null() {
                    ok = 0;
                    break;
                }
                for i in 0..FLIP_NPAGES {
                    let mut pa = (gops().virt_to_phys)((cpu_k as u64) + (i as u64) * 4096);
                    if pa == 0 {
                        pa = (cpu_k as u64) + (i as u64) * 4096;
                    }
                    if pa == 0 {
                        ok = 0;
                        break;
                    }
                    // aritmetica de ponteiro: sem bounds-check (o
                    // compilador virava o else em spin de panic aqui)
                    phys_base.add(k * FLIP_MAX_PAGES + i as usize).write(pa);
                }
                if ok == 0 {
                    break;
                }
            }
            FLIP_REMAP_OK = ok;
        }
        FLIP_READY = if ready_cond && FLIP_REMAP_OK != 0 { 1 } else { 0 };
        // DIAG #977 (tela preta no HW): destino do present vs scanout.
        sl(b"[KLOG] BasicGfx: diag FRONT=\0");
        shex(FRONT.addr as u32);
        sl(b" FLIP_READY=\0");
        shex(FLIP_READY as u32);
        sl(b" GGTT0=\0");
        shex(FLIP_GGTT[0]);
        sl(b" GGTT1=\0");
        shex(FLIP_GGTT[1]);
        sl(b" GGTT2=\0");
        shex(FLIP_GGTT[2]);
        sl(b"\n\0");
        CLIP_X = 0;
        CLIP_Y = 0;
        CLIP_W = FRONT.width;
        CLIP_H = FRONT.height;
        rs_damage_clear();
        RT_BUF = BACK;
        RT_PITCH = FRONT.pitch;
        RT_W = FRONT.width;
        RT_H = FRONT.height;
        RT_CLIP_X = CLIP_X;
        RT_CLIP_Y = CLIP_Y;
        RT_CLIP_W = CLIP_W;
        RT_CLIP_H = CLIP_H;
        RT_IS_WINBUF = 0;
        WINBUF_DIRTY = 0;
        UM_RM = (1u32 << FRONT.rsz) - 1;
        UM_GM = (1u32 << FRONT.gsz) - 1;
        UM_BM = (1u32 << FRONT.bsz) - 1;
    }
}

fn set_clip(x: u32, y: u32, mut w: u32, mut h: u32) {
    unsafe {
        let (bw, bh) = (RT_W, RT_H);
        if x >= bw || y >= bh {
            RT_CLIP_W = 0;
            RT_CLIP_H = 0;
            return;
        }
        if x + w > bw {
            w = bw - x;
        }
        if y + h > bh {
            h = bh - y;
        }
        RT_CLIP_X = x;
        RT_CLIP_Y = y;
        RT_CLIP_W = w;
        RT_CLIP_H = h;
        if RT_IS_WINBUF == 0 {
            CLIP_X = RT_CLIP_X;
            CLIP_Y = RT_CLIP_Y;
            CLIP_W = RT_CLIP_W;
            CLIP_H = RT_CLIP_H;
        }
    }
}
fn reset_clip() {
    unsafe {
        RT_CLIP_X = 0;
        RT_CLIP_Y = 0;
        RT_CLIP_W = RT_W;
        RT_CLIP_H = RT_H;
        if RT_IS_WINBUF == 0 {
            CLIP_X = 0;
            CLIP_Y = 0;
            CLIP_W = FRONT.width;
            CLIP_H = FRONT.height;
        }
    }
}
fn clear(rgb: u32) {
    unsafe {
        if RT_BUF.is_null() {
            return;
        }
        let p = pack(rgb);
        for y in 0..RT_H {
            let row = RT_BUF.add((y as u64 * RT_PITCH as u64) as usize);
            if BPPB == 4 {
                let r32 = row as *mut u32;
                for x in 0..RT_W {
                    r32.add(x as usize).write_volatile(p);
                }
            } else {
                let (b0, b1, b2) = (p as u8, (p >> 8) as u8, (p >> 16) as u8);
                for x in 0..RT_W {
                    let pp = row.add((x * 3) as usize);
                    pp.write(b0);
                    pp.add(1).write(b1);
                    pp.add(2).write(b2);
                }
            }
        }
        mark_dirty(0, 0, RT_W, RT_H);
    }
}
fn put_pixel(x: u32, y: u32, rgb: u32) {
    unsafe {
        if RT_BUF.is_null()
            || x >= RT_W
            || y >= RT_H
            || x < RT_CLIP_X
            || y < RT_CLIP_Y
            || x >= RT_CLIP_X + RT_CLIP_W
            || y >= RT_CLIP_Y + RT_CLIP_H
        {
            return;
        }
        let p = RT_BUF.add((y as u64 * RT_PITCH as u64) as usize + (x * BPPB) as usize);
        write_px(p, pack(rgb));
        mark_dirty(x, y, 1, 1);
    }
}
fn put_pixel_alpha(x: u32, y: u32, rgb: u32, alpha: u8) {
    unsafe {
        if RT_BUF.is_null() || x < RT_CLIP_X || y < RT_CLIP_Y || x >= RT_CLIP_X + RT_CLIP_W || y >= RT_CLIP_Y + RT_CLIP_H {
            return;
        }
        if alpha == 255 {
            put_pixel(x, y, rgb);
            return;
        }
        if alpha == 0 {
            return;
        }
        let p = RT_BUF.add((y as u64 * RT_PITCH as u64) as usize + (x * BPPB) as usize);
        let dst = unpack_to_rgb(read_px(p));
        write_px(p, pack(rs_basic_alpha_blend(rgb, dst, alpha as u32)));
        mark_dirty(x, y, 1, 1);
    }
}
fn rr_dx(r: i32, dy: i32) -> i32 {
    rs_basic_rr_dx(r, dy)
}
fn fill_rect(x_in: u32, y_in: u32, w_in: u32, h_in: u32, rgb: u32) {
    unsafe {
        if RT_BUF.is_null() {
            return;
        }
        let (mut x, mut y, mut w, mut h) = (x_in, y_in, w_in, h_in);
        if clip_rect(&mut x, &mut y, &mut w, &mut h) == 0 {
            return;
        }
        let p = pack(rgb);
        let use_avx = BPPB == 4 && w >= 8 && avx2_ready() != 0;
        let use_sse = BPPB == 4 && w >= 4 && sse2_ready() != 0;
        let simd_g = if use_avx || use_sse { (gops().simd_guard_begin)(use_avx as i32) } else { 0 };
        for yy in 0..h {
            let row = RT_BUF.add(((y + yy) as u64 * RT_PITCH as u64) as usize + (x * BPPB) as usize);
            if BPPB == 4 {
                let r32 = row as *mut u32;
                if use_avx {
                    fill_row_avx2(r32, w, p);
                } else if use_sse {
                    fill_row_sse2(r32, w, p);
                } else {
                    for xx in 0..w {
                        r32.add(xx as usize).write_volatile(p);
                    }
                }
            } else {
                let (b0, b1, b2) = (p as u8, (p >> 8) as u8, (p >> 16) as u8);
                for xx in 0..w {
                    let pp = row.add((xx * 3) as usize);
                    pp.write(b0);
                    pp.add(1).write(b1);
                    pp.add(2).write(b2);
                }
            }
        }
        if simd_g != 0 {
            (gops().simd_guard_end)(use_avx as i32);
        }
        mark_dirty(x, y, w, h);
    }
}
fn fill_rect_alpha(x_in: u32, y_in: u32, w_in: u32, h_in: u32, rgb: u32, alpha: u8) {
    unsafe {
        if RT_BUF.is_null() {
            return;
        }
        let (mut x, mut y, mut w, mut h) = (x_in, y_in, w_in, h_in);
        if clip_rect(&mut x, &mut y, &mut w, &mut h) == 0 {
            return;
        }
        if alpha == 255 {
            fill_rect(x, y, w, h, rgb);
            return;
        }
        if alpha == 0 {
            return;
        }
        let (sr, sg, sb, a, ia) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF, alpha as u32, 255u32 - alpha as u32);
        for yy in 0..h {
            let row = RT_BUF.add(((y + yy) as u64 * RT_PITCH as u64) as usize + (x * BPPB) as usize);
            for xx in 0..w {
                let p = row.add((xx * BPPB) as usize);
                let dst = unpack_to_rgb(read_px(p));
                let (dr, dg, db) = ((dst >> 16) & 0xFF, (dst >> 8) & 0xFF, dst & 0xFF);
                write_px(p, pack((((sr * a + dr * ia) / 255) << 16) | (((sg * a + dg * ia) / 255) << 8) | ((sb * a + db * ia) / 255)));
            }
        }
        mark_dirty(x, y, w, h);
    }
}
fn fill_rounded_rect(x: i32, y: i32, w: i32, h: i32, r_in: i32, rgb: u32) {
    if w <= 0 || h <= 0 {
        return;
    }
    let mut r = r_in;
    if r < 0 {
        r = 0;
    }
    if r * 2 > w {
        r = w / 2;
    }
    if r * 2 > h {
        r = h / 2;
    }
    if r == 0 {
        fill_rect(x as u32, y as u32, w as u32, h as u32, rgb);
        return;
    }
    fill_rect(x as u32, (y + r) as u32, w as u32, (h - 2 * r) as u32, rgb);
    for dy in 0..r {
        let inset = rr_dx(r, dy);
        let rw = w - inset * 2;
        if rw <= 0 {
            continue;
        }
        fill_rect((x + inset) as u32, (y + dy) as u32, rw as u32, 1, rgb);
        fill_rect((x + inset) as u32, (y + h - 1 - dy) as u32, rw as u32, 1, rgb);
    }
}
fn fill_rounded_rect_alpha(x: i32, y: i32, w: i32, h: i32, r_in: i32, rgb: u32, alpha: u8) {
    if w <= 0 || h <= 0 {
        return;
    }
    let mut r = r_in;
    if r < 0 {
        r = 0;
    }
    if r * 2 > w {
        r = w / 2;
    }
    if r * 2 > h {
        r = h / 2;
    }
    if r == 0 {
        fill_rect_alpha(x as u32, y as u32, w as u32, h as u32, rgb, alpha);
        return;
    }
    fill_rect_alpha(x as u32, (y + r) as u32, w as u32, (h - 2 * r) as u32, rgb, alpha);
    for dy in 0..r {
        let inset = rr_dx(r, dy);
        let rw = w - inset * 2;
        if rw <= 0 {
            continue;
        }
        fill_rect_alpha((x + inset) as u32, (y + dy) as u32, rw as u32, 1, rgb, alpha);
        fill_rect_alpha((x + inset) as u32, (y + h - 1 - dy) as u32, rw as u32, 1, rgb, alpha);
    }
}
fn draw_rounded_rect(x: i32, y: i32, w: i32, h: i32, r_in: i32, rgb: u32) {
    if w <= 0 || h <= 0 {
        return;
    }
    let mut r = r_in;
    if r < 0 {
        r = 0;
    }
    if r * 2 > w {
        r = w / 2;
    }
    if r * 2 > h {
        r = h / 2;
    }
    fill_rect((x + r) as u32, y as u32, (w - 2 * r) as u32, 1, rgb);
    fill_rect((x + r) as u32, (y + h - 1) as u32, (w - 2 * r) as u32, 1, rgb);
    fill_rect(x as u32, (y + r) as u32, 1, (h - 2 * r) as u32, rgb);
    fill_rect((x + w - 1) as u32, (y + r) as u32, 1, (h - 2 * r) as u32, rgb);
    for dy in 0..r {
        let inset = rr_dx(r, dy);
        put_pixel((x + inset) as u32, (y + dy) as u32, rgb);
        put_pixel((x + w - 1 - inset) as u32, (y + dy) as u32, rgb);
        put_pixel((x + inset) as u32, (y + h - 1 - dy) as u32, rgb);
        put_pixel((x + w - 1 - inset) as u32, (y + h - 1 - dy) as u32, rgb);
    }
}
fn draw_line(mut x0: i32, mut y0: i32, x1: i32, y1: i32, rgb: u32) {
    let mut dx = if x1 > x0 { x1 - x0 } else { x0 - x1 };
    let sx = if x0 < x1 { 1 } else { -1 };
    let mut dy = -if y1 > y0 { y1 - y0 } else { y0 - y1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    loop {
        if x0 >= 0 && y0 >= 0 {
            put_pixel(x0 as u32, y0 as u32, rgb);
        }
        if x0 == x1 && y0 == y1 {
            break;
        }
        let e2 = 2 * err;
        if e2 >= dy {
            err += dy;
            x0 += sx;
        }
        if e2 <= dx {
            err += dx;
            y0 += sy;
        }
    }
    let _ = (&mut dx, &mut dy);
}
fn draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) {
    if w == 0 || h == 0 {
        return;
    }
    fill_rect(x, y, w, 1, rgb);
    fill_rect(x, y + h - 1, w, 1, rgb);
    fill_rect(x, y, 1, h, rgb);
    fill_rect(x + w - 1, y, 1, h, rgb);
}
fn fill_circle(cx: i32, cy: i32, r: i32, rgb: u32) {
    unsafe {
        if r < 0 {
            return;
        }
        let mut y = -r;
        while y <= r {
            let yy = cy + y;
            if yy < RT_CLIP_Y as i32 || yy >= (RT_CLIP_Y + RT_CLIP_H) as i32 {
                y += 1;
                continue;
            }
            let mut xxspan = 0i32;
            while (xxspan + 1) * (xxspan + 1) + y * y <= r * r {
                xxspan += 1;
            }
            let mut x0 = cx - xxspan;
            let mut x1 = cx + xxspan;
            if x0 < RT_CLIP_X as i32 {
                x0 = RT_CLIP_X as i32;
            }
            if x1 >= (RT_CLIP_X + RT_CLIP_W) as i32 {
                x1 = (RT_CLIP_X + RT_CLIP_W) as i32 - 1;
            }
            let p = pack(rgb);
            let row = RT_BUF.add((yy as u32 as u64 * RT_PITCH as u64) as usize);
            let mut x = x0;
            while x <= x1 {
                write_px(row.add((x as u32 * BPPB) as usize), p);
                x += 1;
            }
            y += 1;
        }
        let mut dx0 = cx - r;
        if dx0 < 0 {
            dx0 = 0;
        }
        let mut dy0 = cy - r;
        if dy0 < 0 {
            dy0 = 0;
        }
        let (dx1, dy1) = (cx + r + 1, cy + r + 1);
        mark_dirty(dx0 as u32, dy0 as u32, (dx1 - dx0) as u32, (dy1 - dy0) as u32);
    }
}
fn fill_circle_alpha(cx: i32, cy: i32, r: i32, rgb: u32, alpha: u8) {
    unsafe {
        if r < 0 || alpha == 0 {
            return;
        }
        if alpha == 255 {
            fill_circle(cx, cy, r, rgb);
            return;
        }
        let (sr, sg, sb, a, ia) = ((rgb >> 16) & 0xFF, (rgb >> 8) & 0xFF, rgb & 0xFF, alpha as u32, 255u32 - alpha as u32);
        let mut y = -r;
        while y <= r {
            let yy = cy + y;
            if yy < RT_CLIP_Y as i32 || yy >= (RT_CLIP_Y + RT_CLIP_H) as i32 {
                y += 1;
                continue;
            }
            let mut xxspan = 0i32;
            while (xxspan + 1) * (xxspan + 1) + y * y <= r * r {
                xxspan += 1;
            }
            let mut x0 = cx - xxspan;
            let mut x1 = cx + xxspan;
            if x0 < RT_CLIP_X as i32 {
                x0 = RT_CLIP_X as i32;
            }
            if x1 >= (RT_CLIP_X + RT_CLIP_W) as i32 {
                x1 = (RT_CLIP_X + RT_CLIP_W) as i32 - 1;
            }
            let row = RT_BUF.add((yy as u32 as u64 * RT_PITCH as u64) as usize);
            let mut x = x0;
            while x <= x1 {
                let p = row.add((x as u32 * BPPB) as usize);
                let dst = unpack_to_rgb(read_px(p));
                let (dr, dg, db) = ((dst >> 16) & 0xFF, (dst >> 8) & 0xFF, dst & 0xFF);
                write_px(p, pack((((sr * a + dr * ia) / 255) << 16) | (((sg * a + dg * ia) / 255) << 8) | ((sb * a + db * ia) / 255)));
                x += 1;
            }
            y += 1;
        }
        let mut dx0 = cx - r;
        if dx0 < 0 {
            dx0 = 0;
        }
        let mut dy0 = cy - r;
        if dy0 < 0 {
            dy0 = 0;
        }
        let (dx1, dy1) = (cx + r + 1, cy + r + 1);
        mark_dirty(dx0 as u32, dy0 as u32, (dx1 - dx0) as u32, (dy1 - dy0) as u32);
    }
}
fn draw_line_aa(x0_in: i32, y0_in: i32, x1_in: i32, y1_in: i32, rgb: u32) {
    let (mut x0, mut y0, mut x1, mut y1) = (x0_in, y0_in, x1_in, y1_in);
    let steep = (y1 - y0).abs() > (x1 - x0).abs();
    if steep {
        core::mem::swap(&mut x0, &mut y0);
        core::mem::swap(&mut x1, &mut y1);
    }
    if x0 > x1 {
        core::mem::swap(&mut x0, &mut x1);
        core::mem::swap(&mut y0, &mut y1);
    }
    let dx = x1 - x0;
    let dy = y1 - y0;
    let grad = if dx == 0 { 65536 } else { (dy * 65536) / dx };
    let mut intery = y0 * 65536;
    let mut x = x0;
    while x <= x1 {
        let y = intery >> 16;
        let frac = ((intery >> 8) & 0xFF) as u8;
        let (a1, a2) = (255u8.wrapping_sub(frac), frac);
        if steep {
            put_pixel_alpha(y as u32, x as u32, rgb, a1);
            put_pixel_alpha((y + 1) as u32, x as u32, rgb, a2);
        } else {
            put_pixel_alpha(x as u32, y as u32, rgb, a1);
            put_pixel_alpha(x as u32, (y + 1) as u32, rgb, a2);
        }
        intery += grad;
        x += 1;
    }
}
fn fill_gradient(x_in: u32, y_in: u32, w_in: u32, h_in: u32, c0: u32, c1: u32, vertical: i32) {
    unsafe {
        if RT_BUF.is_null() {
            return;
        }
        let (mut x, mut y, mut w, mut h) = (x_in, y_in, w_in, h_in);
        if clip_rect(&mut x, &mut y, &mut w, &mut h) == 0 {
            return;
        }
        const BAYER: [[i32; 4]; 4] = [[0, 8, 2, 10], [12, 4, 14, 6], [3, 11, 1, 9], [15, 7, 13, 5]];
        let (r0, g0, b0) = ((c0 >> 16) & 0xFF, (c0 >> 8) & 0xFF, c0 & 0xFF);
        let (r1, g1, b1c) = ((c1 >> 16) & 0xFF, (c1 >> 8) & 0xFF, c1 & 0xFF);
        for yy in 0..h {
            let row = RT_BUF.add(((y + yy) as u64 * RT_PITCH as u64) as usize);
            for xx in 0..w {
                let t = if vertical != 0 { yy * 255 / (if h != 0 { h - 1 } else { 1 }) } else { xx * 255 / (if w != 0 { w - 1 } else { 1 }) };
                let d = BAYER[((y + yy) & 3) as usize][((x + xx) & 3) as usize] - 8;
                let clamp255 = |v: i32| if v < 0 { 0 } else if v > 255 { 255 } else { v };
                let r = clamp255(r0 as i32 + ((r1 as i32 - r0 as i32) * t as i32) / 255 + d);
                let g = clamp255(g0 as i32 + ((g1 as i32 - g0 as i32) * t as i32) / 255 + d);
                let b = clamp255(b0 as i32 + ((b1c as i32 - b0 as i32) * t as i32) / 255 + d);
                write_px(row.add(((x + xx) * BPPB) as usize), pack(((r as u32) << 16) | ((g as u32) << 8) | b as u32));
            }
        }
        mark_dirty(x, y, w, h);
    }
}

// ---- PSF2 + glifos ----
static mut PSF_GLYPHS: [[u8; 32]; 512] = [[0; 32]; 512];
static mut PSF_GLYPH_COUNT: u32 = 0;
static mut PSF_GLYPH_H: u32 = 0;
static mut PSF_GLYPH_W: u32 = 0;
static mut PSF_CHARSIZE: u32 = 0;
static mut PSF_MAP: [u16; 256] = [0xFFFF; 256];
static mut PSF_READY: i32 = 0;

fn load_psf2(path: *const u8) -> i32 {
    unsafe {
        let size = (gops().vfs_stat_size)(path);
        if size < 32 || size > 128 * 1024 {
            return -1;
        }
        let buf = (gops().kmalloc)(size as u64);
        if buf.is_null() {
            return -1;
        }
        if (gops().vfs_read)(path, buf, size as u32) != size as i32 {
            (gops().kfree)(buf);
            return -1;
        }
        let rd32o = |o: usize| u32::from_le_bytes([buf.add(o).read(), buf.add(o + 1).read(), buf.add(o + 2).read(), buf.add(o + 3).read()]);
        let magic = rd32o(0);
        let headersize = rd32o(8);
        let flags = rd32o(16);
        let length = rd32o(20);
        let charsize = rd32o(24);
        let height = rd32o(28);
        let width = rd32o(32);
        if magic != 0x864ab572 || headersize < 32 {
            (gops().kfree)(buf);
            return -1;
        }
        if height == 0 || height > 32 || width == 0 || width > 8 {
            (gops().kfree)(buf);
            return -1;
        }
        if charsize < height || length == 0 || length > 512 {
            (gops().kfree)(buf);
            return -1;
        }
        let needed = headersize + length * charsize;
        if needed > size as u32 {
            (gops().kfree)(buf);
            return -1;
        }
        memset0(PSF_GLYPHS.as_mut_ptr() as *mut u8, core::mem::size_of::<[[u8; 32]; 512]>());
        for i in 0..256 {
            PSF_MAP[i] = 0xFFFF;
        }
        PSF_GLYPH_COUNT = length;
        PSF_GLYPH_H = height;
        PSF_GLYPH_W = width;
        PSF_CHARSIZE = charsize;
        let mut i = 0u32;
        while i < length && i < 512 {
            core::ptr::copy_nonoverlapping(buf.add((headersize + i * charsize) as usize), PSF_GLYPHS[i as usize].as_mut_ptr(), charsize as usize);
            i += 1;
        }
        if flags & 1 != 0 {
            let mut off = needed;
            let mut gi = 0u32;
            while off + 1 < size as u32 && gi < length {
                let uc = (buf.add(off as usize).read() as u16) | ((buf.add(off as usize + 1).read() as u16) << 8);
                off += 2;
                if uc == 0xFFFF {
                    gi += 1;
                    continue;
                }
                if uc == 0xFFFE {
                    continue;
                }
                if uc < 256 && PSF_MAP[uc as usize] == 0xFFFF {
                    PSF_MAP[uc as usize] = gi as u16;
                }
            }
        } else {
            let mut i = 0u32;
            while i < 256 && i < length {
                PSF_MAP[i as usize] = i as u16;
                i += 1;
            }
        }
        PSF_READY = 1;
        (gops().kfree)(buf);
        sl(b"[KLOG] PSF2 carregado: \0");
        sl(core::slice::from_raw_parts(path, {
            let mut n = 0usize;
            while path.add(n).read() != 0 {
                n += 1;
            }
            n
        }));
        sl(b"\n\0");
        0
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct GlyphEnt {
    gi: u32,
    fg: u32,
    bg: u32,
    age: u32,
    gw: u8,
    gh: u8,
    mode: u8,
    valid: u8,
    px: [u32; 256],
}
const GLYPH_ZERO: GlyphEnt = GlyphEnt { gi: 0, fg: 0, bg: 0, age: 0, gw: 0, gh: 0, mode: 0, valid: 0, px: [0; 256] };
static mut GLYPH_CACHE: [GlyphEnt; 128] = [GLYPH_ZERO; 128];
static mut GLYPH_AGE_CTR: u32 = 0;

fn draw_char(x: u32, y: u32, cp_in: u32, fg: u32, bgc: u32) {
    unsafe {
        if RT_BUF.is_null() {
            return;
        }
        let mut cp = cp_in;
        let (glyph, mut gh, mut gw, gi, mode): (*const u8, u32, u32, u32, i32);
        if PSF_READY != 0 {
            let mut g16: u16 = 0xFFFF;
            if cp < 256 {
                g16 = PSF_MAP[cp as usize];
            }
            if g16 == 0xFFFF && cp < 256 {
                g16 = PSF_MAP[b'?' as usize];
            }
            if g16 == 0xFFFF {
                g16 = 0;
            }
            gi = g16 as u32;
            glyph = PSF_GLYPHS[gi as usize].as_ptr();
            gh = PSF_GLYPH_H;
            gw = PSF_GLYPH_W;
            if gw > 8 {
                gw = 8;
            }
            if gh > 32 {
                gh = 32;
            }
            mode = 1;
        } else {
            if cp > 255 {
                cp = b'?' as u32;
            }
            if cp < 32 || (cp >= 127 && cp < 160) {
                cp = if cp == 127 { b'?' as u32 } else { cp };
            }
            if cp < 32 {
                cp = b'?' as u32;
            }
            gi = cp & 0xFF;
            glyph = (gops().font8x16).add((gi as usize) * 16);
            gh = 16;
            gw = 8;
            mode = 0;
        }
        let (pfg, pbg) = (pack(fg), pack(bgc));
        let (cx0, cy0) = (RT_CLIP_X, RT_CLIP_Y);
        let (cx1, cy1) = (RT_CLIP_X + RT_CLIP_W, RT_CLIP_Y + RT_CLIP_H);
        if BPPB == 4 {
            let fl = lock_acquire(&GLYPH_LOCK);
            let mut e_idx: i32 = -1;
            for i in 0..128 {
                let c = &GLYPH_CACHE[i];
                if c.valid != 0 && c.mode as i32 == mode && c.gi == gi && c.fg == pfg && c.bg == pbg {
                    e_idx = i as i32;
                    break;
                }
            }
            if e_idx < 0 {
                let mut victim = 0usize;
                for i in 0..128 {
                    if GLYPH_CACHE[i].valid == 0 {
                        victim = i;
                        break;
                    }
                    if GLYPH_CACHE[i].age < GLYPH_CACHE[victim].age {
                        victim = i;
                    }
                }
                let e = &mut GLYPH_CACHE[victim];
                e.mode = mode as u8;
                e.gi = gi;
                e.fg = pfg;
                e.bg = pbg;
                e.gw = gw as u8;
                e.gh = gh as u8;
                for row in 0..gh {
                    let bits = glyph.add(row as usize).read();
                    for col in 0..gw {
                        e.px[(row * gw + col) as usize] = if bits & (0x80u8 >> col) != 0 { pfg } else { pbg };
                    }
                }
                e.valid = 1;
                e_idx = victim as i32;
            }
            GLYPH_AGE_CTR += 1;
            GLYPH_CACHE[e_idx as usize].age = GLYPH_AGE_CTR;
            let (egw, egh) = (GLYPH_CACHE[e_idx as usize].gw as u32, GLYPH_CACHE[e_idx as usize].gh as u32);
            let x0v = if x < cx0 { cx0 } else { x };
            let x1v = if x + egw > cx1 { cx1 } else { x + egw };
            if x1v > x0v {
                let col0 = x0v - x;
                let npx = x1v - x0v;
                for row in 0..egh {
                    let yy = y + row;
                    if yy < cy0 || yy >= cy1 {
                        continue;
                    }
                    let line = RT_BUF.add((yy as u64 * RT_PITCH as u64) as usize);
                    let src = GLYPH_CACHE[e_idx as usize].px.as_ptr().add((row * egw + col0) as usize) as *const u8;
                    copy_row(line.add((x0v * BPPB) as usize), src, npx * 4);
                }
            }
            lock_release(&GLYPH_LOCK, fl);
            mark_dirty(x, y, gw, gh);
            return;
        }
        for row in 0..gh {
            let yy = y + row;
            if yy < cy0 || yy >= cy1 {
                continue;
            }
            let bits = glyph.add(row as usize).read();
            let line = RT_BUF.add((yy as u64 * RT_PITCH as u64) as usize);
            for col in 0..gw {
                let xx = x + col;
                if xx < cx0 || xx >= cx1 {
                    continue;
                }
                write_px(line.add((xx * BPPB) as usize), if bits & (0x80u8 >> col) != 0 { pfg } else { pbg });
            }
        }
        mark_dirty(x, y, gw, gh);
    }
}

fn draw_string(mut x: u32, mut y: u32, s: *const u8, fg: u32, bgc: u32) {
    unsafe {
        let mut cx = x;
        let mut p = s;
        while p.read() != 0 {
            let b0 = p.read();
            let cp: u32;
            if b0 == b'\n' {
                cx = x;
                y += 16;
                p = p.add(1);
                continue;
            } else if b0 < 0x80 {
                cp = b0 as u32;
                p = p.add(1);
            } else if b0 & 0xE0 == 0xC0 && (p.add(1).read() & 0xC0) == 0x80 {
                cp = (((b0 as u32) & 0x1F) << 6) | ((p.add(1).read() as u32) & 0x3F);
                p = p.add(2);
            } else if b0 & 0xF0 == 0xE0 && (p.add(1).read() & 0xC0) == 0x80 && (p.add(2).read() & 0xC0) == 0x80 {
                cp = (((b0 as u32) & 0x0F) << 12) | (((p.add(1).read() as u32) & 0x3F) << 6) | (p.add(2).read() as u32 & 0x3F);
                p = p.add(3);
            } else if b0 & 0xF8 == 0xF0 && (p.add(1).read() & 0xC0) == 0x80 && (p.add(2).read() & 0xC0) == 0x80 && (p.add(3).read() & 0xC0) == 0x80 {
                cp = (((b0 as u32) & 0x07) << 18) | (((p.add(1).read() as u32) & 0x3F) << 12) | (((p.add(2).read() as u32) & 0x3F) << 6) | (p.add(3).read() as u32 & 0x3F);
                p = p.add(4);
            } else {
                cp = b0 as u32;
                p = p.add(1);
            }
            draw_char(cx, y, cp, fg, bgc);
            cx += 8;
        }
        let _ = &mut x;
    }
}

// ---- present ----
fn sync_draw_from_displayed() {
    unsafe {
        let dst = FLIP_CPU[FLIP_DRAW as usize];
        let src = FLIP_CPU[FLIP_DISP as usize];
        if !dst.is_null() && !src.is_null() && dst != src {
            core::ptr::copy_nonoverlapping(src, dst, BACK_SIZE as usize);
        }
    }
}
fn present_rect_copy(x0: u32, y0: u32, x1: u32, y1: u32) {
    unsafe {
        let bytes = (x1 - x0) * BPPB;
        let sbuf = if !FLIP_CPU[FLIP_DRAW as usize].is_null() { FLIP_CPU[FLIP_DRAW as usize] } else { BACK };
        let dbuf = if !FLIP_CPU[FLIP_DISP as usize].is_null() { FLIP_CPU[FLIP_DISP as usize] } else { FRONT.addr as *mut u8 };
        for y in y0..y1 {
            let src = sbuf.add((y as u64 * FRONT.pitch as u64) as usize + (x0 * BPPB) as usize);
            let dst = dbuf.add((y as u64 * FRONT.pitch as u64) as usize + (x0 * BPPB) as usize);
            copy_row(dst, src, bytes);
            // DIAG #980 (tela preta no HW): o destino FRONT e' o
            // aperture GGTT mapeado WB — linhas sujas podem nao
            // descer a DRAM antes do scanout ler (so' apareciam
            // boot text/botoes evacuados por eviction). Flush por
            // linha copia o damage exato p/ a memoria escaneada.
            clflush_range(dst, bytes as usize);
        }
    }
}
fn dmg_get(i: i32, out: *mut u32) {
    unsafe { rs_damage_get(i as u32, out) };
}
fn present_locked() {
    unsafe {
        if RT_IS_WINBUF != 0 {
            WINBUF_DIRTY = 1;
            return;
        }
        if PRESENT_PENDING_FENCE != 0 {
            let f = PRESENT_PENDING_FENCE;
            PRESENT_PENDING_FENCE = 0;
            if irongfx_wait_fence(f) != 0 {
                GPU_BATCHES += 1;
                if PRESENT_PENDING_VERIFIED != 0 {
                    BLT_PRESENT_VERIFIED = 1;
                    if FLIP_READY != 0 && FLIP_ENABLED == 0 {
                        FLIP_ENABLED = 1;
                        sl(b"[KLOG] BasicGfx: present BCS verificado ok\n\0");
                        sl(b"[KLOG] BasicGfx: flip double-buffer ativo\n\0");
                    }
                }
            } else {
                GPU_FALLBACKS += 1;
                BLT_PRESENT_VERIFIED = 0;
                if FLIP_ENABLED != 0 {
                    // Flip desligando apos dreno falho: o buffer de
                    // desenho pode estar atrasado (precopia perdida
                    // no reset). Ressincroniza draw := exibido para o
                    // present por copia CPU/damage seguir coerente
                    // (sem isto, mover janela fragmenta a tela).
                    FLIP_ENABLED = 0;
                    sync_draw_from_displayed();
                }
                sl(b"[KLOG] BasicGfx: fence do present anterior timeout - CPU assume\n\0");
            }
            PRESENT_PENDING_VERIFIED = 0;
        }
        if BACK.is_null() || (rs_damage_count() == 0 && rs_damage_full() == 0) {
            return;
        }
        // CPU escreveu no BACK via VA (texto/fills do compositor):
        // display e GPU leem via GGTT UC e nao veem linha suja em
        // cache. Flush do damage antes de exibir (flip) ou copiar
        // (fallback BCS) — sem isto, partes CPU ficam velhas no
        // frame exibido enquanto as GPU estao novas (fragmenta).
        if rs_damage_full() != 0 {
            clflush_range(BACK, BACK_SIZE as usize);
        } else {
            for i in 0..rs_damage_count() as i32 {
                let mut rr = [0u32; 4];
                dmg_get(i, rr.as_mut_ptr());
                let (mut x0, mut y0, mut x1, mut y1) = (rr[0], rr[1], rr[2], rr[3]);
                if x1 > FRONT.width { x1 = FRONT.width; }
                if y1 > FRONT.height { y1 = FRONT.height; }
                if x0 < x1 && y0 < y1 {
                    for yy in y0..y1 {
                        clflush_range(
                            BACK.add((yy as u64 * FRONT.pitch as u64) as usize + (x0 as u64 * 4) as usize),
                            ((x1 - x0) * 4) as usize,
                        );
                    }
                }
            }
        }
        let mut done = 0i32;
        let mut bcs_tried = 0i32;
        if FLIP_ENABLED != 0 && FLIP_READY != 0 && irongfx_ready() != 0 {
            let now = (gops().ticks)();
            if FLIP_LAST_TICK == 0 || now.wrapping_sub(FLIP_LAST_TICK) >= 2 {
                // Evasao (modelo intel_vblank_evade): so foge da janela
                // pre-latch; NAO espera o blank inteiro (era ate ~1
                // frame por flip = lentidao percebida no #874/#878).
                let _ = igpu_plane_evade_vblank();
                if igpu_plane_set_surf(FLIP_GGTT[FLIP_DRAW as usize]) == 0 {
                    // So gira os ponteiros (e precopia) quando o latch
                    // REAL ja' aconteceu (SURFLIVE == buffer armado).
                    // Girar sem latch deixava o buffer de desenho sem
                    // precopia (conteudo velho da rotacao) — artefato +
                    // redesenho completo. Sem latch: nao gira nada, o
                    // proximo present completa (damage ja' limpo abaixo).
                    if igpu_plane_surf_live() != FLIP_GGTT[FLIP_DRAW as usize] {
                        // Flip adiado (latch nao chegou): NAO limpa o
                        // damage — o proximo present completa. Limpar
                        // aqui perdia o conteudo desenhado e embolava
                        // o buffer de desenho com o exibido (fragmenta).
                        // Agenda a conclusao no proximo vblank (IRQ):
                        // sem isto, um frame so' com damage deferido
                        // ficava preso no backbuffer ate' outro present.
                        FLIP_PENDING = 1;
                        return;
                    } else {
                    let old_disp = FLIP_DISP;
                    FLIP_DISP = FLIP_DRAW;
                    FLIP_DRAW = FLIP_FREE;
                    FLIP_FREE = old_disp;
                    BACK = FLIP_CPU[FLIP_DRAW as usize];
                    BLT_BACK_GGTT = FLIP_GGTT[FLIP_DRAW as usize];
                    if RT_IS_WINBUF == 0 {
                        RT_BUF = BACK;
                    }
                    if FLIP_HOLD != 0 {
                        // Mira sempre o CR3 registrado do servidor
                        // (fx_map_desktop); sem registro, o presente.
                        let cur3 = (gops().current_cr3)();
                        let scr3 = if FLIP_REMAP_CR3 != 0 {
                            FLIP_REMAP_CR3
                        } else {
                            cur3
                        };
                        if scr3 != 0 {
                            let mrc = (gops().map_range_in)(
                                scr3 as *mut u8,
                                FX_ARENA_VA_FLIP,
                                FLIP_PHYS[FLIP_DRAW as usize].as_ptr(),
                                FLIP_NPAGES,
                                VMM_PRESENT | VMM_WRITE | VMM_USER,
                            );
                            if mrc != 0 {
                                static mut REMAP_FAIL_LOGGED: i32 = 0;
                                if REMAP_FAIL_LOGGED == 0 {
                                    REMAP_FAIL_LOGGED = 1;
                                    sl(b"[KLOG] BasicGfx: remap flip FALHOU draw=\0");
                                    sdec(FLIP_DRAW as u32);
                                    sl(b" phys0=\0");
                                    shex(FLIP_PHYS[FLIP_DRAW as usize][0] as u32);
                                    sl(b"\n\0");
                                }
                            }
                            if scr3 == cur3 {
                                (gops().switch_pml4)(scr3 as *mut u8);
                            }
                        }
                    }
                    FLIP_LAST_TICK = now;
                    FLIP_COUNT += 1;
                    FLIP_PENDING = 0;
                    if irongfx_begin() == 0 {
                        bcs_tried = 1;
                        irongfx_emit_copy(
                            FLIP_GGTT[FLIP_DRAW as usize],
                            FRONT.pitch,
                            0,
                            0,
                            FLIP_GGTT[FLIP_DISP as usize],
                            FRONT.pitch,
                            0,
                            0,
                            FRONT.width as i32,
                            FRONT.height as i32,
                        );
                        let _ = irongfx_end();
                        if irongfx_wait_idle() == 0 {
                            FLIP_ENABLED = 0;
                            // Precopia BCS falhou (recovery no caminho):
                            // o novo buffer de desenho esta parcial —
                            // ressincroniza por copia CPU do exibido.
                            sync_draw_from_displayed();
                            sl(b"[KLOG] BasicGfx: precopia do flip falhou, copia assume\n\0");
                        }
                    } else {
                        FLIP_ENABLED = 0;
                    }
                    done = 1;
                    } // fecha o else (latch confirmado -> gira+precopia)
                } else {
                    FLIP_ENABLED = 0;
                    sl(b"[KLOG] BasicGfx: flip falhou no SURF, copia assume\n\0");
                }
            }
        }
        if done == 0 && BLT_BACK_GGTT != !0u32 && irongfx_ready() != 0 && irongfx_begin() == 0 {
            bcs_tried = 1;
            let (mut bx0, mut by0, mut bx1, mut by1) = (FRONT.width, FRONT.height, 0u32, 0u32);
            let fboff = FLIP_GGTT[FLIP_DISP as usize];
            if rs_damage_full() != 0 {
                irongfx_emit_copy(fboff, FRONT.pitch, 0, 0, BLT_BACK_GGTT, FRONT.pitch, 0, 0, FRONT.width as i32, FRONT.height as i32);
                bx0 = 0;
                by0 = 0;
                bx1 = FRONT.width;
                by1 = FRONT.height;
            } else {
                for i in 0..rs_damage_count() as i32 {
                    let mut rr = [0u32; 4];
                    dmg_get(i, rr.as_mut_ptr());
                    let (mut x0, mut y0, mut x1, mut y1) = (rr[0], rr[1], rr[2], rr[3]);
                    if x1 > FRONT.width {
                        x1 = FRONT.width;
                    }
                    if y1 > FRONT.height {
                        y1 = FRONT.height;
                    }
                    if x0 < x1 && y0 < y1 {
                        irongfx_emit_copy(fboff, FRONT.pitch, x0 as i32, y0 as i32, BLT_BACK_GGTT, FRONT.pitch, x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32);
                        if x0 < bx0 {
                            bx0 = x0;
                        }
                        if y0 < by0 {
                            by0 = y0;
                        }
                        if x1 > bx1 {
                            bx1 = x1;
                        }
                        if y1 > by1 {
                            by1 = y1;
                        }
                    }
                }
            }
            PRESENT_PENDING_FENCE = irongfx_end_fence();
            if PRESENT_PENDING_FENCE != 0 {
                if BLT_PRESENT_VERIFIED != 0 {
                    PRESENT_FRAMES = PRESENT_FRAMES.wrapping_add(1);
                    if PRESENT_FRAMES & 2047 == 0 {
                        BLT_PRESENT_VERIFIED = 0;
                        PRESENT_RECHECKS += 1;
                        sl(b"[KLOG] BasicGfx: reamostragem periodica do present BCS\n\0");
                    }
                }
                if BLT_PRESENT_VERIFIED != 0 {
                    done = 1;
                } else if bx1 > bx0 && by1 > by0 && (bx1 - bx0) >= 64 && (by1 - by0) >= 64 {
                    PRESENT_PENDING_VERIFIED = 1;
                    done = 1;
                } else {
                    done = 1;
                }
            }
        }
        if done == 0 {
            if bcs_tried != 0 {
                GPU_FALLBACKS += 1;
            }
            if rs_damage_full() != 0 {
                present_rect_copy(0, 0, FRONT.width, FRONT.height);
            } else {
                for i in 0..rs_damage_count() as i32 {
                    let mut rr = [0u32; 4];
                    dmg_get(i, rr.as_mut_ptr());
                    let (mut x0, mut y0, mut x1, mut y1) = (rr[0], rr[1], rr[2], rr[3]);
                    if x1 > FRONT.width {
                        x1 = FRONT.width;
                    }
                    if y1 > FRONT.height {
                        y1 = FRONT.height;
                    }
                    if x0 < x1 && y0 < y1 {
                        present_rect_copy(x0, y0, x1, y1);
                    }
                }
            }
        }
        rs_damage_clear();
    }
}
fn present() {
    let f = lock_acquire(&GFX_LOCK);
    present_locked();
    lock_release(&GFX_LOCK, f);
}
fn sync_from_front() {
    unsafe {
        if BACK.is_null() {
            return;
        }
        core::ptr::copy_nonoverlapping(FRONT.addr as *const u8, BACK, BACK_SIZE as usize);
        rs_damage_clear();
    }
}

// ---- fila de renderizacao (offload p/ ultimo nucleo) ----
const RQ_MAX: usize = 4096;
const RQ_TEXT: usize = 160;
const RQ_OP_FILL: u8 = 1;
const RQ_OP_RECT: u8 = 2;
const RQ_OP_CLEAR: u8 = 3;
const RQ_OP_TEXT: u8 = 4;
const RQ_OP_BLIT: u8 = 5;
const RQ_OP_BMP: u8 = 6;
const RQ_OP_FLUSH: u8 = 7;
const RQ_OP_PUTPX: u8 = 8;

#[repr(C)]
struct RqCmd {
    op: u8,
    has_clip: u8,
    _pad: [u8; 2],
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    cx0: i32,
    cy0: i32,
    cx1: i32,
    cy1: i32,
    rgb: u32,
    fg: u32,
    seq: u64,
    wb: *mut Winbuf,
    text: [u8; RQ_TEXT],
}
const RQ_ZERO: RqCmd = RqCmd { op: 0, has_clip: 0, _pad: [0; 2], x: 0, y: 0, w: 0, h: 0, cx0: 0, cy0: 0, cx1: 0, cy1: 0, rgb: 0, fg: 0, seq: 0, wb: core::ptr::null_mut(), text: [0; RQ_TEXT] };
static mut RQ: [RqCmd; RQ_MAX] = [RQ_ZERO; RQ_MAX];
static RQ_HEAD: AtomicU32 = AtomicU32::new(0);
static RQ_TAIL: AtomicU32 = AtomicU32::new(0);
static RQ_LOCK: AtomicU32 = AtomicU32::new(0);
static RQ_DONE_SEQ: AtomicU64 = AtomicU64::new(0);
static mut RQ_FLUSH_SEQ: u64 = 0;
static mut RQ_OPS_DONE: u64 = 0;
static mut RQ_FLUSH_TIMEOUTS: u64 = 0;
static mut RQ_MAX_BACKLOG: u64 = 0;
static mut RQ_DRAIN_CYCLES: u64 = 0;
static mut RQ_ACTIVE: i32 = 0;
static mut RQ_INIT_DONE: i32 = 0;
static mut RQ_RENDER_CPU: i32 = 0;
static mut RQ_OVERRIDE: i32 = -1;
static mut RQ_RESERVED: i32 = 1;
static mut RQ_CLIP_ON: i32 = 0;
static mut RQ_CX0: i32 = 0;
static mut RQ_CY0: i32 = 0;
static mut RQ_CX1: i32 = 0;
static mut RQ_CY1: i32 = 0;
static mut TSC_HZ: u64 = 0;
static mut DRAIN_BLT_OPEN: i32 = 0;

fn rq_ensure_init() {
    unsafe {
        if RQ_INIT_DONE != 0 {
            return;
        }
        RQ_INIT_DONE = 1;
        let n = (gops().cpu_count)();
        if n < 2 {
            return;
        }
        if RQ_OVERRIDE == 0 || (RQ_OVERRIDE < 0 && (irongfx_ready() != 0 || bochs_gpu_ready() != 0)) {
            if RQ_OVERRIDE == 0 {
                sl(b"[KLOG] render: fila DESATIVADA via cmdline (render_offload=off)\n\0");
            } else {
                sl(b"[KLOG] render: fila desativada (GPU ok Intel BCS/Bochs - todas as CPUs livres p/ o sistema)\n\0");
            }
            RQ_RESERVED = 0;
            return;
        }
        RQ_RESERVED = 1;
        RQ_RENDER_CPU = n - 1;
        let t0 = rdtsc2();
        (gops().sleep_ms)(20);
        let dt = rdtsc2().wrapping_sub(t0);
        if dt != 0 {
            let hz = dt.wrapping_mul(50);
            if hz >= 100_000_000 && hz <= 10_000_000_000 {
                TSC_HZ = hz;
            }
        }
        RQ_ACTIVE = 1;
        sl(b"[KLOG] render: fila ativa no ultimo nucleo (cpu \0");
        sdec(RQ_RENDER_CPU as u32);
        sl(b")\n\0");
    }
}
fn rq_kick() {
    unsafe {
        let ids = (gops().lapic_ids)();
        let n = (gops().cpu_count)();
        if ids.is_null() || n < 2 {
            return;
        }
        (gops().lapic_send_ipi)(ids.add((n - 1) as usize).read(), 0xFA);
    }
}
fn rq_push(op: u8, x: i32, y: i32, w: i32, h: i32, rgb: u32, fg: u32, wb: *mut Winbuf, text: *const u8, seq: u64) -> i32 {
    unsafe {
        let mut spins = 0;
        loop {
            let fl = lock_acquire(&RQ_LOCK);
            let head = RQ_HEAD.load(Ordering::Relaxed);
            let tail = RQ_TAIL.load(Ordering::Relaxed);
            if head.wrapping_sub(tail) < (RQ_MAX as u32) - 1 {
                let c = &mut RQ[(head as usize) & (RQ_MAX - 1)];
                c.op = op;
                c.x = x;
                c.y = y;
                c.w = w;
                c.h = h;
                c.has_clip = if RQ_CLIP_ON != 0 { 1 } else { 0 };
                c.cx0 = RQ_CX0;
                c.cy0 = RQ_CY0;
                c.cx1 = RQ_CX1;
                c.cy1 = RQ_CY1;
                c.rgb = rgb;
                c.fg = fg;
                c.wb = wb;
                c.seq = seq;
                c.text[0] = 0;
                if !text.is_null() {
                    let mut i = 0usize;
                    while i < RQ_TEXT - 1 && text.add(i).read() != 0 {
                        c.text[i] = text.add(i).read();
                        i += 1;
                    }
                    c.text[i] = 0;
                }
                RQ_HEAD.store(head.wrapping_add(1), Ordering::Release);
                lock_release(&RQ_LOCK, fl);
                return 1;
            }
            lock_release(&RQ_LOCK, fl);
            if spins < 200 {
                spins += 1;
                pause2();
                continue;
            }
            spins = 0;
            rq_kick();
            (gops().sleep_ms)(1);
        }
    }
}
fn rq_push_text_buf(op: u8, x: i32, y: i32, w: i32, h: i32, rgb: u32, fg: u32, wb: *mut Winbuf, s: *const u8, seq: u64) -> i32 {
    unsafe {
        let mut buf = [0u8; RQ_TEXT];
        if !s.is_null() {
            let mut i = 0usize;
            while i < RQ_TEXT - 1 && s.add(i).read() != 0 {
                buf[i] = s.add(i).read();
                i += 1;
            }
            buf[i] = 0;
        }
        rq_push(op, x, y, w, h, rgb, fg, wb, buf.as_ptr(), seq)
    }
}
fn render_flush_wait() {
    unsafe {
        rq_ensure_init();
        if RQ_ACTIVE == 0 || (gops().cpu_index)() == RQ_RENDER_CPU {
            present();
            return;
        }
        RQ_FLUSH_SEQ += 1;
        let seq = RQ_FLUSH_SEQ;
        loop {
            if rq_push(RQ_OP_FLUSH, 0, 0, 0, 0, 0, 0, core::ptr::null_mut(), core::ptr::null(), seq) != 0 {
                break;
            }
            rq_kick();
            (gops().sleep_ms)(1);
        }
        let bl = (RQ_HEAD.load(Ordering::Acquire).wrapping_sub(RQ_TAIL.load(Ordering::Acquire))) as u64;
        if bl > RQ_MAX_BACKLOG {
            RQ_MAX_BACKLOG = bl;
        }
        rq_kick();
        for _ in 0..30000 {
            if RQ_DONE_SEQ.load(Ordering::Acquire) >= seq {
                return;
            }
            pause2();
        }
        for _ in 0..200 {
            if RQ_DONE_SEQ.load(Ordering::Acquire) >= seq {
                return;
            }
            rq_kick();
            (gops().sleep_ms)(1);
        }
        RQ_FLUSH_TIMEOUTS += 1;
        present();
    }
}
fn drain_blt_barrier() {
    unsafe {
        if DRAIN_BLT_OPEN == 0 {
            return;
        }
        let _ = irongfx_end();
        let _ = irongfx_wait_idle();
        DRAIN_BLT_OPEN = 0;
    }
}
fn drain_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) {
    unsafe {
        if BLT_BACK_GGTT != !0u32 && irongfx_ready() != 0 {
            let (mut cx0, mut cy0, mut cx1, mut cy1) = (x, y, x + w, y + h);
            if cx0 < RT_CLIP_X as i32 {
                cx0 = RT_CLIP_X as i32;
            }
            if cy0 < RT_CLIP_Y as i32 {
                cy0 = RT_CLIP_Y as i32;
            }
            if cx1 > (RT_CLIP_X + RT_CLIP_W) as i32 {
                cx1 = (RT_CLIP_X + RT_CLIP_W) as i32;
            }
            if cy1 > (RT_CLIP_Y + RT_CLIP_H) as i32 {
                cy1 = (RT_CLIP_Y + RT_CLIP_H) as i32;
            }
            if cx0 < 0 {
                cx0 = 0;
            }
            if cy0 < 0 {
                cy0 = 0;
            }
            if cx1 > FRONT.width as i32 {
                cx1 = FRONT.width as i32;
            }
            if cy1 > FRONT.height as i32 {
                cy1 = FRONT.height as i32;
            }
            if cx1 > cx0 && cy1 > cy0 {
                if DRAIN_BLT_OPEN == 0 && irongfx_begin() == 0 {
                    DRAIN_BLT_OPEN = 1;
                }
                if DRAIN_BLT_OPEN != 0 {
                    irongfx_emit_fill(BLT_BACK_GGTT, FRONT.pitch, cx0, cy0, cx1 - cx0, cy1 - cy0, pack(rgb));
                    mark_dirty(cx0 as u32, cy0 as u32, (cx1 - cx0) as u32, (cy1 - cy0) as u32);
                    return;
                }
            }
        }
        fill_rect(x as u32, y as u32, w as u32, h as u32, rgb);
    }
}
fn winbuf_unbind() {
    unsafe {
        CUR_WB = core::ptr::null_mut();
        RT_BUF = BACK;
        RT_PITCH = FRONT.pitch;
        RT_W = FRONT.width;
        RT_H = FRONT.height;
        RT_CLIP_X = 0;
        RT_CLIP_Y = 0;
        RT_CLIP_W = FRONT.width;
        RT_CLIP_H = FRONT.height;
        RT_IS_WINBUF = 0;
        WINBUF_DIRTY = 0;
    }
}
fn winbuf_bind(wb: *mut Winbuf) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() {
            return;
        }
        CUR_WB = wb;
        RT_BUF = (*wb).buf;
        RT_PITCH = (*wb).pitch;
        RT_W = (*wb).w;
        RT_H = (*wb).h;
        RT_CLIP_X = 0;
        RT_CLIP_Y = 0;
        RT_CLIP_W = (*wb).w;
        RT_CLIP_H = (*wb).h;
        RT_IS_WINBUF = 1;
        WINBUF_DIRTY = 0;
    }
}
fn render_clip_state(out: *mut i32) -> i32 {
    unsafe {
        if RQ_CLIP_ON == 0 {
            return 0;
        }
        *out = RQ_CX0;
        *out.add(1) = RQ_CY0;
        *out.add(2) = RQ_CX1;
        *out.add(3) = RQ_CY1;
        1
    }
}
fn render_drain() {
    unsafe {
        if RQ_ACTIVE == 0 {
            return;
        }
        let t0 = rdtsc2();
        loop {
            let tail = RQ_TAIL.load(Ordering::Acquire);
            let head = RQ_HEAD.load(Ordering::Acquire);
            if tail == head {
                drain_blt_barrier();
                break;
            }
            let c = &RQ[(tail as usize) & (RQ_MAX - 1)];
            let (op, x, y, w, h, rgb, fg, wb, seq, ccx0, ccy0, ccx1, ccy1, has_clip) = (c.op, c.x, c.y, c.w, c.h, c.rgb, c.fg, c.wb, c.seq, c.cx0, c.cy0, c.cx1, c.cy1, c.has_clip);
            let mut text = [0u8; RQ_TEXT];
            text.copy_from_slice(&c.text);
            let lfl = match lock_try_acquire(&GFX_LOCK) {
                Some(f) => f,
                None => {
                    drain_blt_barrier();
                    break;
                }
            };
            RQ_TAIL.store(tail.wrapping_add(1), Ordering::Release);
            RQ_OPS_DONE += 1;
            if op == RQ_OP_FLUSH {
                drain_blt_barrier();
                present_locked();
                lock_release(&GFX_LOCK, lfl);
                RQ_DONE_SEQ.store(seq, Ordering::Release);
                continue;
            }
            winbuf_unbind();
            if has_clip != 0 {
                set_clip(ccx0 as u32, ccy0 as u32, (ccx1 - ccx0) as u32, (ccy1 - ccy0) as u32);
            }
            let blit_gpu = op == RQ_OP_BLIT && !wb.is_null() && (*wb).ggtt_off != !0u32 && irongfx_ready() != 0;
            if op != RQ_OP_FILL && op != RQ_OP_CLEAR && blit_gpu == false {
                drain_blt_barrier();
            }
            match op {
                RQ_OP_FILL => drain_fill(x, y, w, h, rgb),
                RQ_OP_RECT => draw_rect(x as u32, y as u32, w as u32, h as u32, rgb),
                RQ_OP_CLEAR => {
                    if has_clip != 0 {
                        drain_fill(ccx0, ccy0, ccx1 - ccx0, ccy1 - ccy0, rgb);
                    } else {
                        set_clip(0, 0, FRONT.width, FRONT.height);
                        drain_fill(0, 0, FRONT.width as i32, FRONT.height as i32, rgb);
                        reset_clip();
                    }
                }
                RQ_OP_TEXT => draw_string(x as u32, y as u32, text.as_ptr(), fg, rgb),
                RQ_OP_BMP => {
                    let _ = draw_bmp_scaled_r(text.as_ptr(), x, y, w, h, fg as i32);
                }
                RQ_OP_PUTPX => put_pixel(x as u32, y as u32, rgb),
                RQ_OP_BLIT => {
                    let mut done_gpu = 0i32;
                    if blit_gpu {
                        let (mut cx0, mut cy0, mut cx1, mut cy1) = if has_clip != 0 { (ccx0, ccy0, ccx1, ccy1) } else { (0, 0, FRONT.width as i32, FRONT.height as i32) };
                        let mut ix0 = if x < 0 { 0 } else { x };
                        if ix0 < cx0 {
                            ix0 = cx0;
                        }
                        let mut iy0 = if y < 0 { 0 } else { y };
                        if iy0 < cy0 {
                            iy0 = cy0;
                        }
                        let mut ix1 = x + (*wb).w as i32;
                        if ix1 > FRONT.width as i32 {
                            ix1 = FRONT.width as i32;
                        }
                        if ix1 > cx1 {
                            ix1 = cx1;
                        }
                        let mut iy1 = y + (*wb).h as i32;
                        if iy1 > FRONT.height as i32 {
                            iy1 = FRONT.height as i32;
                        }
                        if iy1 > cy1 {
                            iy1 = cy1;
                        }
                        if ix1 > ix0 && iy1 > iy0 {
                            if DRAIN_BLT_OPEN == 0 && irongfx_begin() == 0 {
                                DRAIN_BLT_OPEN = 1;
                            }
                            if DRAIN_BLT_OPEN != 0 {
                                irongfx_emit_copy(BLT_BACK_GGTT, FRONT.pitch, ix0, iy0, (*wb).ggtt_off, (*wb).pitch, ix0 - x, iy0 - y, ix1 - ix0, iy1 - iy0);
                                mark_dirty(ix0 as u32, iy0 as u32, (ix1 - ix0) as u32, (iy1 - iy0) as u32);
                                done_gpu = 1;
                            }
                        } else {
                            done_gpu = 1;
                        }
                        let _ = (&mut cx0, &mut cy0, &mut cx1, &mut cy1);
                    }
                    if done_gpu == 0 {
                        if has_clip != 0 {
                            winbuf_blit_clip(wb, x, y, ccx0, ccy0, ccx1, ccy1);
                        } else {
                            winbuf_blit(wb, x, y);
                        }
                    }
                    if !wb.is_null() {
                        (*wb).dirty = 0;
                    }
                }
                _ => {}
            }
            lock_release(&GFX_LOCK, lfl);
        }
        let cyc = rdtsc2().wrapping_sub(t0);
        RQ_DRAIN_CYCLES += cyc;
        if TSC_HZ != 0 {
            static mut WORK_REM: u64 = 0;
            let total = WORK_REM + cyc.wrapping_mul(200);
            let entries = total / TSC_HZ;
            WORK_REM = total % TSC_HZ;
            if entries != 0 {
                (gops().charge_work)(RQ_RENDER_CPU, entries);
            }
        }
    }
}

#[repr(C)]
pub struct RenderStats {
    pub ops: u64,
    pub timeouts: u64,
    pub max_backlog: u64,
    pub drain_cycles: u64,
    pub flush_seq: u64,
    pub done_seq: u64,
    pub backlog: u64,
    pub tsc_hz: u64,
    pub flips: u64,
    pub flip_on: u32,
    pub pad: u32,
    pub gpu_batches: u64,
    pub gpu_fallbacks: u64,
    pub present_rechecks: u64,
    pub gpu_win_blits: u64,
    pub gpu_win_cpu: u64,
    pub gpu_busy_tsc: u64,
    pub gpu_bmp_blits: u64,
    pub ggtt_free_slots: u64,
    pub ggtt_total_slots: u64,
    pub stolen_mb: u64,
}
fn render_stats(o: *mut RenderStats) {
    unsafe {
        if o.is_null() {
            return;
        }
        let oo = &mut *o;
        oo.ops = RQ_OPS_DONE;
        oo.timeouts = RQ_FLUSH_TIMEOUTS;
        oo.max_backlog = RQ_MAX_BACKLOG;
        oo.drain_cycles = RQ_DRAIN_CYCLES;
        oo.flush_seq = RQ_FLUSH_SEQ;
        oo.done_seq = RQ_DONE_SEQ.load(Ordering::Relaxed);
        oo.tsc_hz = TSC_HZ;
        oo.flips = FLIP_COUNT;
        oo.flip_on = if FLIP_ENABLED != 0 { 1 } else { 0 };
        oo.pad = 0;
        oo.gpu_batches = GPU_BATCHES;
        oo.gpu_fallbacks = GPU_FALLBACKS;
        oo.present_rechecks = PRESENT_RECHECKS;
        oo.gpu_win_blits = GPU_WIN_BLITS;
        oo.gpu_win_cpu = GPU_WIN_CPU;
        oo.gpu_busy_tsc = if irongfx_ready() != 0 { irongfx_gpu_busy_cycles() } else { 0 };
        oo.gpu_bmp_blits = GPU_BMP_BLITS;
        let (mut fr, mut tot, mut st) = (0u32, 0u32, 0u32);
        igpu_ggtt_stats(&mut fr, &mut tot, &mut st);
        oo.ggtt_free_slots = fr as u64;
        oo.ggtt_total_slots = tot as u64;
        oo.stolen_mb = st as u64;
        oo.backlog = (RQ_HEAD.load(Ordering::Acquire).wrapping_sub(RQ_TAIL.load(Ordering::Acquire))) as u64;
    }
}

// ---- BMP: decode + caches ----
#[repr(C)]
struct BmpCache {
    path: [u8; 64],
    w: i32,
    h: i32,
    rgba: *mut u8,
}
const BMP_CACHE_ZERO: BmpCache = BmpCache { path: [0; 64], w: 0, h: 0, rgba: core::ptr::null_mut() };
static mut BMP_CACHE: [BmpCache; 48] = [BMP_CACHE_ZERO; 48];

#[repr(C)]
struct BmpScaledCache {
    path: [u8; 64],
    tw: i32,
    th: i32,
    rgba: *mut u8,
    opaque: u8,
    packed: u8,
    _pad: [u8; 2],
    pitch: u32,
    ggtt: u32,
    npages: u32,
    pmm: u8,
}
const BMP_SCALED_ZERO: BmpScaledCache = BmpScaledCache { path: [0; 64], tw: 0, th: 0, rgba: core::ptr::null_mut(), opaque: 0, packed: 0, _pad: [0; 2], pitch: 0, ggtt: !0u32, npages: 0, pmm: 0 };
static mut BMP_SCALED_CACHE: [BmpScaledCache; 64] = [BMP_SCALED_ZERO; 64];
static mut BMP_SCALED_SLOT_NEXT: i32 = 0;

fn bmp_free_pmm_pages(base: *mut u8, npages: u32) {
    unsafe {
        for i in 0..npages {
            (gops().pmm_free_page)(base.add((i as usize) * 4096));
        }
    }
}
fn bmp_cache_find(path: *const u8) -> *mut BmpCache {
    unsafe {
        let i = rs_bmp_cache_find(BMP_CACHE.as_ptr() as *const u8, path);
        if i >= 0 { &mut BMP_CACHE[i as usize] } else { core::ptr::null_mut() }
    }
}
fn bmp_scaled_find(path: *const u8, outw: i32, outh: i32) -> *mut BmpScaledCache {
    unsafe {
        let i = rs_bmp_scaled_find(BMP_SCALED_CACHE.as_ptr() as *const u8, path, outw, outh);
        if i >= 0 { &mut BMP_SCALED_CACHE[i as usize] } else { core::ptr::null_mut() }
    }
}
fn cstr_len(p: *const u8) -> usize {
    unsafe {
        let mut n = 0usize;
        while p.add(n).read() != 0 {
            n += 1;
        }
        n
    }
}
fn bmp_decode_local(path: *const u8, out_rgba: *mut *mut u8, out_w: *mut i32, out_h: *mut i32) -> i32 {
    unsafe {
        if !bmp_cache_find(path).is_null() {
            return 0;
        }
        let size = (gops().vfs_stat_size)(path);
        if size < 54 || size > 16 * 1024 * 1024 {
            sl(b"[KLOG] BMP: stat fail \0");
            sl(core::slice::from_raw_parts(path, cstr_len(path)));
            sl(b"\n\0");
            return 0;
        }
        let buf_npages = ((size as u32) + 4095) / 4096;
        let buf = (gops().pmm_alloc_pages)(buf_npages);
        if buf.is_null() {
            return 0;
        }
        let rd = (gops().vfs_read)(path, buf, size as u32);
        if rd < 54 {
            sl(b"[KLOG] BMP: read fail\n\0");
            bmp_free_pmm_pages(buf, buf_npages);
            return 0;
        }
        if buf.read() != b'B' || buf.add(1).read() != b'M' {
            sl(b"[KLOG] BMP: bad magic\n\0");
            bmp_free_pmm_pages(buf, buf_npages);
            return 0;
        }
        let u32o = |o: usize| (buf.add(o) as *const u32).read_unaligned();
        let i32o = |o: usize| (buf.add(o) as *const i32).read_unaligned();
        let u16o = |o: usize| (buf.add(o) as *const u16).read_unaligned();
        let data_off = u32o(10);
        let dib = u32o(14);
        if dib < 40 || data_off >= rd as u32 {
            sl(b"[KLOG] BMP: bad hdr\n\0");
            bmp_free_pmm_pages(buf, buf_npages);
            return 0;
        }
        let mut bw = i32o(18);
        let mut bh = i32o(22);
        let bpp = u16o(28);
        let comp = u32o(30);
        if bw <= 0 || bh == 0 {
            bmp_free_pmm_pages(buf, buf_npages);
            return 0;
        }
        let mut top_down = 0;
        if bh < 0 {
            bh = -bh;
            top_down = 1;
        }
        if comp != 0 || (bpp != 32 && bpp != 24) {
            sl(b"[KLOG] BMP: bad fmt\n\0");
            bmp_free_pmm_pages(buf, buf_npages);
            return 0;
        }
        let row_bytes = ((bw as u32) * (bpp as u32 / 8) + 3) & !3;
        let need = data_off as u64 + row_bytes as u64 * bh as u64;
        if need > rd as u64 {
            sl(b"[KLOG] BMP: short\n\0");
            bmp_free_pmm_pages(buf, buf_npages);
            return 0;
        }
        let mut has_alpha = 0;
        if bpp == 32 {
            let mut ry = 0;
            while ry < bh && has_alpha == 0 {
                let row = buf.add(data_off as usize + (ry as usize) * row_bytes as usize);
                let mut rx = 0;
                while rx < bw {
                    if row.add((rx as usize) * 4 + 3).read() != 0 {
                        has_alpha = 1;
                        break;
                    }
                    rx += 1;
                }
                ry += 1;
            }
        }
        let rgba_npages = (((bw as u64) * (bh as u64) * 4 + 4095) / 4096) as u32;
        let rgba = (gops().pmm_alloc_pages)(rgba_npages);
        if rgba.is_null() {
            bmp_free_pmm_pages(buf, buf_npages);
            return 0;
        }
        for syi in 0..bh {
            let ry = if top_down != 0 { syi } else { bh - 1 - syi };
            let row = buf.add(data_off as usize + (ry as usize) * row_bytes as usize);
            for rx in 0..bw {
                let (r, g, b, a) = if bpp == 32 {
                    let mut a = row.add((rx as usize) * 4 + 3).read();
                    if has_alpha == 0 {
                        a = 255;
                    }
                    (row.add((rx as usize) * 4 + 2).read(), row.add((rx as usize) * 4 + 1).read(), row.add((rx as usize) * 4).read(), a)
                } else {
                    (row.add((rx as usize) * 3 + 2).read(), row.add((rx as usize) * 3 + 1).read(), row.add((rx as usize) * 3).read(), 255u8)
                };
                let o = ((syi as u64 * bw as u64 + rx as u64) * 4) as usize;
                rgba.add(o).write(r);
                rgba.add(o + 1).write(g);
                rgba.add(o + 2).write(b);
                rgba.add(o + 3).write(a);
            }
        }
        bmp_free_pmm_pages(buf, buf_npages);
        *out_rgba = rgba;
        *out_w = bw;
        *out_h = bh;
        1
    }
}
fn bmp_cache_install(path: *const u8, rgba: *mut u8, bw: i32, bh: i32) -> *mut BmpCache {
    unsafe {
        let (mut hit, mut ew, mut eh, mut evr) = (0i32, 0i32, 0i32, 0u64);
        let idx = rs_bmp_cache_install(BMP_CACHE.as_mut_ptr() as *mut u8, path, rgba as u64, bw, bh, &mut hit, &mut evr, &mut ew, &mut eh);
        if idx < 0 {
            return core::ptr::null_mut();
        }
        if hit != 0 {
            bmp_free_pmm_pages(rgba, (((bw as u64) * (bh as u64) * 4 + 4095) / 4096) as u32);
            return &mut BMP_CACHE[idx as usize];
        }
        if evr != 0 {
            bmp_free_pmm_pages(evr as *mut u8, ((((ew as u32) as u64) * ((eh as u32) as u64) * 4 + 4095) / 4096) as u32);
        }
        sl(b"[KLOG] BMP: cached \0");
        sl(core::slice::from_raw_parts(path, cstr_len(path)));
        sl(b"\n\0");
        &mut BMP_CACHE[idx as usize]
    }
}
fn bmp_cache_get(path: *const u8) -> *mut BmpCache {
    unsafe {
        let hit = bmp_cache_find(path);
        if !hit.is_null() {
            return hit;
        }
        let (mut rgba, mut bw, mut bh) = (core::ptr::null_mut::<u8>(), 0i32, 0i32);
        if bmp_decode_local(path, &mut rgba, &mut bw, &mut bh) == 0 {
            return core::ptr::null_mut();
        }
        bmp_cache_install(path, rgba, bw, bh)
    }
}
fn bmp_in_round(x: i32, y: i32, w: i32, h: i32, r: i32) -> i32 {
    if r <= 0 {
        return 1;
    }
    let (mut cx, mut cy) = (0, 0);
    if x < r {
        cx = (r - 1) - x;
    } else if x >= w - r {
        cx = x - (w - r);
    }
    if y < r {
        cy = (r - 1) - y;
    } else if y >= h - r {
        cy = y - (h - r);
    }
    if cx != 0 && cy != 0 {
        return if cx * cx + cy * cy < r * r { 1 } else { 0 };
    }
    1
}
fn bmp_render_scaled(c: *const BmpCache, outw: i32, outh: i32) -> *mut u8 {
    unsafe {
        let npages = (((outw as u32) as u64 * (outh as u32) as u64 * 4 + 4095) / 4096) as u32;
        let buf = (gops().pmm_alloc_pages)(npages);
        if buf.is_null() {
            return core::ptr::null_mut();
        }
        let (cw, ch, crgba) = ((*c).w as u32, (*c).h as u32, (*c).rgba);
        for syi in 0..outh {
            let fy = ((syi as u32) * ch * 256) / outh as u32;
            let mut y0 = fy >> 8;
            let mut y1 = y0 + 1;
            if y1 >= ch {
                y1 = ch - 1;
            }
            let wy = fy & 0xFF;
            for sxi in 0..outw {
                let fx = ((sxi as u32) * cw * 256) / outw as u32;
                let mut x0 = fx >> 8;
                let mut x1 = x0 + 1;
                if x1 >= cw {
                    x1 = cw - 1;
                }
                let wx = fx & 0xFF;
                let o00 = ((y0 * cw + x0) * 4) as usize;
                let o10 = ((y0 * cw + x1) * 4) as usize;
                let o01 = ((y1 * cw + x0) * 4) as usize;
                let o11 = ((y1 * cw + x1) * 4) as usize;
                let (w00, w10, w01, w11) = ((256 - wx) * (256 - wy), wx * (256 - wy), (256 - wx) * wy, wx * wy);
                let d = buf.add(((syi as u32 * outw as u32 + sxi as u32) * 4) as usize);
                for chn in 0..4 {
                    let v = (crgba.add(o00 + chn).read() as u32 * w00 + crgba.add(o10 + chn).read() as u32 * w10 + crgba.add(o01 + chn).read() as u32 * w01 + crgba.add(o11 + chn).read() as u32 * w11) >> 16;
                    d.add(chn).write(v as u8);
                }
                let _ = (&mut x0, &mut y0);
            }
        }
        buf
    }
}
fn bmp_blit_cached(e: *mut BmpScaledCache, x: i32, y: i32, radius: i32) {
    unsafe {
        let (cx0, cy0) = (RT_CLIP_X as i32, RT_CLIP_Y as i32);
        let (cx1, cy1) = (cx0 + RT_CLIP_W as i32, cy0 + RT_CLIP_H as i32);
        let (tw, th) = ((*e).tw, (*e).th);
        let (mut sx0, mut sx1, mut sy0, mut sy1) = (0i32, tw, 0i32, th);
        if x + sx0 < cx0 {
            sx0 = cx0 - x;
        }
        if x + sx1 > cx1 {
            sx1 = cx1 - x;
        }
        if y + sy0 < cy0 {
            sy0 = cy0 - y;
        }
        if y + sy1 > cy1 {
            sy1 = cy1 - y;
        }
        if sx0 < 0 {
            sx0 = 0;
        }
        if sy0 < 0 {
            sy0 = 0;
        }
        if sx1 > tw {
            sx1 = tw;
        }
        if sy1 > th {
            sy1 = th;
        }
        let use_round = radius > 0;
        let mut gpu_done = 0;
        if !use_round
            && (*e).packed != 0
            && (*e).pmm != 0
            && BPPB == 4
            && RT_IS_WINBUF == 0
            && sx1 > sx0
            && sy1 > sy0
            && (*e).pitch & 15 == 0
            && BLT_BACK_GGTT != !0u32
            && irongfx_ready() != 0
        {
            if (*e).ggtt == !0u32 {
                let npages = ((*e).pitch * th as u32 + 4095) / 4096;
                let phys = (gops().kmalloc)((npages as u64) * 8);
                if !phys.is_null() {
                    let parr = phys as *mut u64;
                    for i in 0..npages {
                        parr.add(i as usize).write(((*e).rgba as u64) + (i as u64) * 4096);
                    }
                    (*e).ggtt = igpu_ggtt_map_pages(parr, npages);
                    if (*e).ggtt != !0u32 {
                        (*e).npages = npages;
                    }
                    (gops().kfree)(phys);
                }
            }
            if (*e).ggtt != !0u32 && irongfx_begin() == 0 {
                irongfx_emit_copy(BLT_BACK_GGTT, FRONT.pitch, x + sx0, y + sy0, (*e).ggtt, (*e).pitch, sx0, sy0, sx1 - sx0, sy1 - sy0);
                let bfence = irongfx_end_fence();
                let bw_ok = bfence != 0 && irongfx_wait_fence(bfence) != 0;
                if bw_ok {
                    gpu_done = 1;
                    GPU_BMP_BLITS += 1;
                    static mut BMP_GPU_LOGGED: i32 = 0;
                    if BMP_GPU_LOGGED == 0 {
                        BMP_GPU_LOGGED = 1;
                        sl(b"[KLOG] BasicGfx: BMP tema/wallpaper via BCS ativo\n\0");
                    }
                }
            }
        }
        if gpu_done == 0 && sx1 > sx0 && sy1 > sy0 {
            for syi in sy0..sy1 {
                let dy = y + syi;
                let dst = RT_BUF.add((dy as u32 as u64 * RT_PITCH as u64) as usize);
                let src = (*e).rgba.add((syi as u32 * (*e).pitch) as usize);
                let dx0 = x + sx0;
                if (*e).packed != 0 && BPPB == 4 && !use_round {
                    copy_row(dst.add((dx0 as u32 * BPPB) as usize), src.add((sx0 as u32 * 4) as usize), ((sx1 - sx0) as u32) * 4);
                    continue;
                }
                for sxi in sx0..sx1 {
                    let dx = x + sxi;
                    if use_round && bmp_in_round(sxi, syi, tw, th, radius) == 0 {
                        continue;
                    }
                    let a = src.add((sxi as usize) * 4 + 3).read();
                    if a == 0 {
                        continue;
                    }
                    let rgb = ((src.add((sxi as usize) * 4).read() as u32) << 16) | (((src.add((sxi as usize) * 4 + 1).read()) as u32) << 8) | src.add((sxi as usize) * 4 + 2).read() as u32;
                    let p = dst.add((dx as u32 * BPPB) as usize);
                    if a == 255 {
                        write_px(p, pack(rgb));
                    } else {
                        let dstc = unpack_to_rgb(read_px(p));
                        let (dr, dg, db, ia) = ((dstc >> 16) & 0xFF, (dstc >> 8) & 0xFF, dstc & 0xFF, 255u32 - a as u32);
                        write_px(p, pack(((((rgb >> 16) & 0xFF) * a as u32 + dr * ia) / 255 << 16) | ((((rgb >> 8) & 0xFF) * a as u32 + dg * ia) / 255 << 8) | (((rgb & 0xFF) * a as u32 + db * ia) / 255)));
                    }
                }
            }
        }
        if sx1 > sx0 && sy1 > sy0 {
            mark_dirty((x + sx0) as u32, (y + sy0) as u32, (sx1 - sx0) as u32, (sy1 - sy0) as u32);
        }
    }
}
fn draw_bmp_scaled(path: *const u8, x: i32, y: i32, dw: i32, dh: i32) -> i32 {
    unsafe {
        if RT_BUF.is_null() || path.is_null() {
            return -1;
        }
        let c = bmp_cache_get(path);
        if c.is_null() {
            return -1;
        }
        let (cw, ch) = ((*c).w, (*c).h);
        let (outw, outh) = (if dw > 0 { dw } else { cw }, if dh > 0 { dh } else { ch });
        if outw == cw && outh == ch {
            for syi in 0..outh {
                let dy = y + syi;
                if dy < RT_CLIP_Y as i32 || dy >= (RT_CLIP_Y + RT_CLIP_H) as i32 {
                    continue;
                }
                let dst = RT_BUF.add((dy as u32 as u64 * RT_PITCH as u64) as usize);
                let src = (*c).rgba.add((syi as u32 * cw as u32 * 4) as usize);
                for sxi in 0..outw {
                    let dx = x + sxi;
                    if dx < RT_CLIP_X as i32 || dx >= (RT_CLIP_X + RT_CLIP_W) as i32 {
                        continue;
                    }
                    let a = src.add((sxi as usize) * 4 + 3).read();
                    let rgb = ((src.add((sxi as usize) * 4).read() as u32) << 16) | (((src.add((sxi as usize) * 4 + 1).read()) as u32) << 8) | src.add((sxi as usize) * 4 + 2).read() as u32;
                    let p = dst.add((dx as u32 * BPPB) as usize);
                    if a == 255 {
                        write_px(p, pack(rgb));
                    } else if a != 0 {
                        let dstc = unpack_to_rgb(read_px(p));
                        let (dr, dg, db, ia) = ((dstc >> 16) & 0xFF, (dstc >> 8) & 0xFF, dstc & 0xFF, 255u32 - a as u32);
                        write_px(p, pack(((((rgb >> 16) & 0xFF) * a as u32 + dr * ia) / 255 << 16) | ((((rgb >> 8) & 0xFF) * a as u32 + dg * ia) / 255 << 8) | (((rgb & 0xFF) * a as u32 + db * ia) / 255)));
                    }
                }
            }
            mark_dirty(x as u32, y as u32, outw as u32, outh as u32);
            return 0;
        }
        for syi in 0..outh {
            let dy = y + syi;
            if dy < RT_CLIP_Y as i32 || dy >= (RT_CLIP_Y + RT_CLIP_H) as i32 {
                continue;
            }
            let fy = ((syi as u32) * ch as u32 * 256) / outh as u32;
            let mut y0 = fy >> 8;
            let mut y1 = y0 + 1;
            if y1 >= ch as u32 {
                y1 = ch as u32 - 1;
            }
            if y1 >= ch as u32 {
                y1 = y0;
            }
            let wy = fy & 0xFF;
            let dst_line = RT_BUF.add((dy as u32 as u64 * RT_PITCH as u64) as usize);
            for sxi in 0..outw {
                let dx = x + sxi;
                if dx < RT_CLIP_X as i32 || dx >= (RT_CLIP_X + RT_CLIP_W) as i32 {
                    continue;
                }
                let fx = ((sxi as u32) * cw as u32 * 256) / outw as u32;
                let mut x0 = fx >> 8;
                let mut x1 = x0 + 1;
                if x1 >= cw as u32 {
                    x1 = cw as u32 - 1;
                }
                if x1 >= cw as u32 {
                    x1 = x0;
                }
                let wx = fx & 0xFF;
                let o00 = ((y0 * cw as u32 + x0) * 4) as usize;
                let o10 = ((y0 * cw as u32 + x1) * 4) as usize;
                let o01 = ((y1 * cw as u32 + x0) * 4) as usize;
                let o11 = ((y1 * cw as u32 + x1) * 4) as usize;
                let (w00, w10, w01, w11) = ((256 - wx) * (256 - wy), wx * (256 - wy), (256 - wx) * wy, wx * wy);
                let crgba = (*c).rgba;
                let samp = |chn: usize| (crgba.add(o00 + chn).read() as u32 * w00 + crgba.add(o10 + chn).read() as u32 * w10 + crgba.add(o01 + chn).read() as u32 * w01 + crgba.add(o11 + chn).read() as u32 * w11) >> 16;
                let (r, g, b, a) = (samp(0), samp(1), samp(2), samp(3));
                if a == 0 {
                    continue;
                }
                let rgb = (r << 16) | (g << 8) | b;
                let dst = dst_line.add((dx as u32 * BPPB) as usize);
                if a == 255 {
                    write_px(dst, pack(rgb));
                } else {
                    let drgb = unpack_to_rgb(read_px(dst));
                    let (drc, dgc, dbc) = ((drgb >> 16) & 0xFF, (drgb >> 8) & 0xFF, drgb & 0xFF);
                    let nr = (r * a + drc * (255 - a)) / 255;
                    let ngc = (g * a + dgc * (255 - a)) / 255;
                    let nbc = (b * a + dbc * (255 - a)) / 255;
                    write_px(dst, pack((nr << 16) | (ngc << 8) | nbc));
                }
                let _ = (&mut x0, &mut y0);
            }
        }
        mark_dirty(if x < 0 { 0 } else { x } as u32, if y < 0 { 0 } else { y } as u32, outw as u32, outh as u32);
        0
    }
}
fn bmp_scaled_render_new(c: *const BmpCache, outw: i32, outh: i32, out_packed: *mut i32, out_opaque: *mut i32, out_pitch: *mut u32, out_pmm: *mut i32) -> *mut u8 {
    unsafe {
        let mut rgba = bmp_render_scaled(c, outw, outh);
        if rgba.is_null() {
            return core::ptr::null_mut();
        }
        let mut opaque = 1;
        let mut packed = 0;
        *out_pitch = (outw as u32) * 4;
        *out_pmm = 1;
        let np = (outw as u32 * outh as u32) as usize;
        for i in 0..np {
            if rgba.add(i * 4 + 3).read() != 255 {
                opaque = 0;
                break;
            }
        }
        if opaque != 0 && FRONT_STD32 != 0 {
            for i in 0..np {
                let r = rgba.add(i * 4).read();
                let g = rgba.add(i * 4 + 1).read();
                let b = rgba.add(i * 4 + 2).read();
                rgba.add(i * 4).write(b);
                rgba.add(i * 4 + 1).write(g);
                rgba.add(i * 4 + 2).write(r);
                rgba.add(i * 4 + 3).write(0);
            }
            packed = 1;
            let pitch = ((outw as u32) * 4 + 63) & !63u32;
            let npages = (pitch * outh as u32 + 4095) / 4096;
            let nb = (gops().pmm_alloc_pages)(npages);
            if !nb.is_null() {
                for row in 0..outh {
                    core::ptr::copy_nonoverlapping(rgba.add((row as usize) * (outw as usize) * 4), nb.add((row as usize) * pitch as usize), (outw as usize) * 4);
                }
                bmp_free_pmm_pages(rgba, (((outw as u32) as u64 * (outh as u32) as u64 * 4 + 4095) / 4096) as u32);
                rgba = nb;
                *out_pitch = pitch;
                *out_pmm = 1;
            }
        }
        *out_packed = packed;
        *out_opaque = opaque;
        rgba
    }
}
fn bmp_scaled_install(path: *const u8, rgba: *mut u8, outw: i32, outh: i32, packed: i32, opaque: i32, pitch: u32, pmm: i32) -> *mut BmpScaledCache {
    unsafe {
        let (mut hit, mut eth, mut epmm, mut evr, mut egg, mut enp, mut epitch) = (0i32, 0i32, 0i32, 0u64, 0u32, 0u32, 0u32);
        let idx = rs_bmp_scaled_install(BMP_SCALED_CACHE.as_mut_ptr() as *mut u8, path, rgba as u64, outw, outh, packed, opaque, pitch, pmm, &mut hit, &mut evr, &mut egg, &mut enp, &mut epitch, &mut eth, &mut epmm);
        if idx < 0 {
            return core::ptr::null_mut();
        }
        if hit != 0 {
            if pmm != 0 {
                bmp_free_pmm_pages(rgba, (pitch * outh as u32 + 4095) / 4096);
            } else {
                (gops().kfree)(rgba);
            }
            return &mut BMP_SCALED_CACHE[idx as usize];
        }
        if evr != 0 {
            if egg != !0u32 {
                igpu_ggtt_unmap(egg, enp);
            }
            if epmm != 0 {
                bmp_free_pmm_pages(evr as *mut u8, if enp != 0 { enp } else { (epitch * eth as u32 + 4095) / 4096 });
            } else {
                (gops().kfree)(evr as *mut u8);
            }
        }
        &mut BMP_SCALED_CACHE[idx as usize]
    }
}
fn bmp_scaled_ensure(path: *const u8, c: *const BmpCache, outw: i32, outh: i32) -> *mut BmpScaledCache {
    unsafe {
        let hit = bmp_scaled_find(path, outw, outh);
        if !hit.is_null() {
            return hit;
        }
        let (mut packed, mut opaque, mut pmm) = (0i32, 0i32, 0i32);
        let mut pitch = 0u32;
        let rgba = bmp_scaled_render_new(c, outw, outh, &mut packed, &mut opaque, &mut pitch, &mut pmm);
        if rgba.is_null() {
            return core::ptr::null_mut();
        }
        bmp_scaled_install(path, rgba, outw, outh, packed, opaque, pitch, pmm)
    }
}
fn bmp_warm(path: *const u8, dw: i32, dh: i32) {
    unsafe {
        if path.is_null() || path.read() == 0 {
            return;
        }
        gfx_lock();
        let hit = bmp_cache_find(path);
        if hit.is_null() {
            gfx_unlock();
            let (mut local_rgba, mut bw, mut bh) = (core::ptr::null_mut::<u8>(), 0i32, 0i32);
            if bmp_decode_local(path, &mut local_rgba, &mut bw, &mut bh) == 0 {
                return;
            }
            let mut localc = BMP_CACHE_ZERO;
            localc.w = bw;
            localc.h = bh;
            localc.rgba = local_rgba;
            let (ow, oh) = (if dw > 0 { dw } else { bw }, if dh > 0 { dh } else { bh });
            let (mut scaled, mut packed, mut opaque, mut pmm) = (core::ptr::null_mut::<u8>(), 0i32, 0i32, 0i32);
            let mut pitch = 0u32;
            if ow > 0 && oh > 0 && (ow as u32 as u64) * (oh as u32 as u64) <= 4194304 {
                scaled = bmp_scaled_render_new(&localc, ow, oh, &mut packed, &mut opaque, &mut pitch, &mut pmm);
            }
            gfx_lock();
            let _ = bmp_cache_install(path, local_rgba, bw, bh);
            if !scaled.is_null() {
                let _ = bmp_scaled_install(path, scaled, ow, oh, packed, opaque, pitch, pmm);
            }
            gfx_unlock();
            return;
        }
        let (hw, hh) = ((*hit).w, (*hit).h);
        let (ow, oh) = (if dw > 0 { dw } else { hw }, if dh > 0 { dh } else { hh });
        let have_scaled = ow > 0 && oh > 0 && !bmp_scaled_find(path, ow, oh).is_null();
        gfx_unlock();
        if have_scaled {
            return;
        }
        if ow > 0 && oh > 0 && (ow as u32 as u64) * (oh as u32 as u64) <= 4194304 {
            let (mut packed, mut opaque, mut pmm) = (0i32, 0i32, 0i32);
            let mut pitch = 0u32;
            let scaled = bmp_scaled_render_new(hit, ow, oh, &mut packed, &mut opaque, &mut pitch, &mut pmm);
            if !scaled.is_null() {
                gfx_lock();
                let _ = bmp_scaled_install(path, scaled, ow, oh, packed, opaque, pitch, pmm);
                gfx_unlock();
            }
        }
    }
}
fn draw_bmp_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, radius: i32) -> i32 {
    unsafe {
        if RT_BUF.is_null() || path.is_null() {
            return -1;
        }
        let c = bmp_cache_get(path);
        if c.is_null() {
            return -1;
        }
        let (cw, ch) = ((*c).w, (*c).h);
        let (outw, outh) = (if dw > 0 { dw } else { cw }, if dh > 0 { dh } else { ch });
        if outw <= 0 || outh <= 0 || (outw as u32 as u64) * (outh as u32 as u64) > 4194304 {
            return draw_bmp_scaled(path, x, y, dw, dh);
        }
        let e = bmp_scaled_ensure(path, c, outw, outh);
        if e.is_null() {
            return draw_bmp_scaled(path, x, y, dw, dh);
        }
        bmp_blit_cached(e, x, y, radius);
        0
    }
}

// ---- winbufs ----
static mut WINBUF_VA_NEXT: u64 = 0x0000_0001_8000_0000;
static mut WINBUF_ZOMBIES: *mut Winbuf = core::ptr::null_mut();
#[repr(C)]
#[derive(Clone, Copy)]
struct VaRange {
    va: u64,
    pages: u32,
}
static mut WINBUF_VA_FREE: [VaRange; 32] = [VaRange { va: 0, pages: 0 }; 32];
static mut WINBUF_VA_FREE_N: i32 = 0;
static mut WINBUF_GEN_CTR: u32 = 0;

fn winbuf_alloc_pmm(sz: u32, out_pages: *mut u32) -> *mut u8 {
    unsafe {
        let pages = (sz + 4095) / 4096;
        let mut va = 0u64;
        for i in 0..WINBUF_VA_FREE_N {
            if WINBUF_VA_FREE[i as usize].pages == pages {
                va = WINBUF_VA_FREE[i as usize].va;
                WINBUF_VA_FREE_N -= 1;
                WINBUF_VA_FREE[i as usize] = WINBUF_VA_FREE[WINBUF_VA_FREE_N as usize];
                break;
            }
        }
        if va == 0 {
            va = WINBUF_VA_NEXT;
            WINBUF_VA_NEXT += (pages as u64) * 4096;
        }
        let phys = (gops().kmalloc)((pages as u64) * 8) as *mut u64;
        if phys.is_null() {
            return core::ptr::null_mut();
        }
        for i in 0..pages {
            let pg = (gops().pmm_alloc_page)();
            if pg.is_null() {
                (gops().kfree)(phys as *mut u8);
                return core::ptr::null_mut();
            }
            phys.add(i as usize).write(pg as u64);
        }
        if (gops().map_range_in)((gops().kernel_pml4)(), va, phys, pages, VMM_PRESENT | VMM_WRITE) != 0 {
            (gops().kfree)(phys as *mut u8);
            return core::ptr::null_mut();
        }
        (gops().kfree)(phys as *mut u8);
        if !out_pages.is_null() {
            *out_pages = pages;
        }
        va as *mut u8
    }
}
fn winbuf_release_range(va_buf: *mut u8, pages: u32) {
    unsafe {
        if va_buf.is_null() || pages == 0 {
            return;
        }
        let base = va_buf as u64;
        let mut off = 0u32;
        while off < pages {
            let chunk = if pages - off > 256 { 256 } else { pages - off };
            let mut phys_list = [0u64; 256];
            for j in 0..chunk {
                phys_list[j as usize] = (gops().virt_to_phys)(base + ((off + j) as u64) * 4096);
            }
            (gops().unmap_range)(base + (off as u64) * 4096, chunk);
            for j in 0..chunk {
                if phys_list[j as usize] != 0 {
                    (gops().pmm_free_page)(phys_list[j as usize] as *mut u8);
                }
            }
            off += chunk;
        }
        if WINBUF_VA_FREE_N < 32 {
            WINBUF_VA_FREE[WINBUF_VA_FREE_N as usize].va = base;
            WINBUF_VA_FREE[WINBUF_VA_FREE_N as usize].pages = pages;
            WINBUF_VA_FREE_N += 1;
        }
    }
}
fn winbuf_create(w: u32, h: u32) -> *mut Winbuf {
    unsafe {
        if w == 0 || h == 0 {
            return core::ptr::null_mut();
        }
        let wb = (gops().kmalloc)(core::mem::size_of::<Winbuf>() as u64) as *mut Winbuf;
        if wb.is_null() {
            return core::ptr::null_mut();
        }
        core::ptr::write_bytes(wb as *mut u8, 0, core::mem::size_of::<Winbuf>());
        let pitch = (w * BPPB + 63) & !63u32;
        let sz = pitch * h;
        let mut pages = 0u32;
        (*wb).buf = winbuf_alloc_pmm(sz, &mut pages);
        if (*wb).buf.is_null() {
            (gops().kfree)(wb as *mut u8);
            return core::ptr::null_mut();
        }
        (*wb).pages = pages;
        (*wb).pmm_backed = 1;
        (*wb).display_buf = (*wb).buf;
        (*wb).display_pages = (*wb).pages;
        (*wb).display_pmm_backed = 0;
        memset0((*wb).buf, sz as usize);
        WINBUF_GEN_CTR += 1;
        if WINBUF_GEN_CTR == 0 {
            WINBUF_GEN_CTR += 1;
        }
        (*wb).gen = WINBUF_GEN_CTR;
        (*wb).ggtt_off = !0u32;
        if irongfx_ready() != 0 && BPPB == 4 {
            let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
            let npages = (sz + 4095) / 4096;
            let phys = (gops().kmalloc)((npages as u64) * 8) as *mut u64;
            if !phys.is_null() {
                let mut ok = 1;
                for i in 0..npages {
                    let pa = (gops().virt_to_phys)(sbuf as u64 + (i as u64) * 4096);
                    phys.add(i as usize).write(pa);
                    if pa == 0 || pa >= 0x1_0000_0000 {
                        ok = 0;
                        break;
                    }
                }
                if ok != 0 {
                    (*wb).ggtt_off = igpu_ggtt_map_pages(phys, npages);
                }
                (gops().kfree)(phys as *mut u8);
            }
        }
        (*wb).w = w;
        (*wb).h = h;
        (*wb).pitch = pitch;
        (*wb).dirty = 1;
        wb
    }
}
fn winbuf_destroy_real(wb: *mut Winbuf) {
    unsafe {
        if CUR_WB == wb {
            winbuf_unbind();
        }
        if (*wb).ggtt_off != !0u32 {
            let gp = if !(*wb).display_buf.is_null() && (*wb).display_buf != (*wb).buf && (*wb).display_pages != 0 { (*wb).display_pages } else { (*wb).pages };
            igpu_ggtt_unmap((*wb).ggtt_off, gp);
        }
        if !(*wb).display_buf.is_null() && (*wb).display_buf != (*wb).buf && (*wb).display_pmm_backed == 0 {
            (gops().kfree)((*wb).display_buf);
        }
        if !(*wb).buf.is_null() && (*wb).pmm_backed == 0 {
            (gops().kfree)((*wb).buf);
        }
        if !(*wb).display_buf.is_null() && (*wb).display_buf != (*wb).buf && (*wb).display_pmm_backed != 0 {
            winbuf_release_range((*wb).display_buf, (*wb).display_pages);
        }
        if !(*wb).buf.is_null() && (*wb).pmm_backed != 0 {
            winbuf_release_range((*wb).buf, (*wb).pages);
        }
        (gops().kfree)(wb as *mut u8);
    }
}
fn winbuf_destroy(wb: *mut Winbuf) {
    unsafe {
        if wb.is_null() {
            return;
        }
        if (*wb).user_mapped != 0 {
            (*wb).znext = WINBUF_ZOMBIES;
            WINBUF_ZOMBIES = wb;
            return;
        }
        winbuf_destroy_real(wb);
    }
}
fn winbuf_free_zombies_for(owner: i32) {
    unsafe {
        let mut pp: *mut *mut Winbuf = &mut WINBUF_ZOMBIES;
        while !(*pp).is_null() {
            let z = *pp;
            if (*z).owner_tid == owner {
                *pp = (*z).znext;
                (*z).znext = core::ptr::null_mut();
                (*z).user_mapped = 0;
                winbuf_destroy_real(z);
            } else {
                pp = &mut (*z).znext;
            }
        }
    }
}
fn winbuf_blit_gpu(wb: *mut Winbuf, x: i32, y: i32) -> i32 {
    unsafe {
        static mut LOGGED_OK: i32 = 0;
        static mut LOGGED_FB: i32 = 0;
        if wb.is_null() || (*wb).buf.is_null() || BACK.is_null() {
            return 0;
        }
        if irongfx_ready() == 0
            || (*wb).ggtt_off == !0u32
            || BLT_BACK_GGTT == !0u32
            || BPPB != 4
            || ((*wb).pitch & 15) != 0
            || (FRONT.pitch & 15) != 0
        {
            GPU_WIN_CPU += 1;
            if LOGGED_FB == 0 {
                LOGGED_FB = 1;
                sl(b"[KLOG] BasicGfx: win_blit GPU indisponivel ready=\0");
                sdec(if irongfx_ready() != 0 { 1 } else { 0 });
                sl(b" wggtt=\0");
                shex((*wb).ggtt_off);
                sl(b" bggtt=\0");
                shex(BLT_BACK_GGTT);
                sl(b" wpitch=\0");
                sdec((*wb).pitch);
                sl(b" bppb=\0");
                sdec(BPPB);
                sl(b" (CPU assume)\n\0");
            }
            return 0;
        }
        let (mut ix0, mut iy0) = (x, y);
        let (mut ix1, mut iy1) = (x + (*wb).w as i32, y + (*wb).h as i32);
        {
            let mut cs = [0i32; 4];
            if render_clip_state(cs.as_mut_ptr()) != 0 {
                if ix0 < cs[0] {
                    ix0 = cs[0];
                }
                if iy0 < cs[1] {
                    iy0 = cs[1];
                }
                if ix1 > cs[2] {
                    ix1 = cs[2];
                }
                if iy1 > cs[3] {
                    iy1 = cs[3];
                }
            }
        }
        if ix0 < 0 {
            ix0 = 0;
        }
        if iy0 < 0 {
            iy0 = 0;
        }
        if ix1 > FRONT.width as i32 {
            ix1 = FRONT.width as i32;
        }
        if iy1 > FRONT.height as i32 {
            iy1 = FRONT.height as i32;
        }
        if ix1 <= ix0 || iy1 <= iy0 {
            return 1;
        }
        let (iw, ih) = (ix1 - ix0, iy1 - iy0);
        if iw * ih < 4096 {
            GPU_WIN_CPU += 1;
            return 0;
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        let (sx, sy) = (ix0 - x, iy0 - y);
        // Sem clflush por linha: winbuf WB-LLC e' coerente com a GT e
        // o destino (scanout WT) nao precisa de flush p/ visibilidade.
        if irongfx_begin() != 0 {
            GPU_WIN_CPU += 1;
            return 0;
        }
        irongfx_emit_copy(BLT_BACK_GGTT, FRONT.pitch, ix0, iy0, (*wb).ggtt_off, (*wb).pitch, sx, sy, iw, ih);
        let wf = irongfx_end_fence();
        if wf == 0 || irongfx_wait_fence(wf) == 0 {
            GPU_WIN_CPU += 1;
            return 0;
        }
        GPU_WIN_BLITS += 1;
        if LOGGED_OK == 0 {
            LOGGED_OK = 1;
            sl(b"[KLOG] BasicGfx: win_blit via BCS ativo pitch=\0");
            sdec((*wb).pitch);
            sl(b" wggtt=\0");
            shex((*wb).ggtt_off);
            sl(b" bggtt=\0");
            shex(BLT_BACK_GGTT);
            sl(b" rect=\0");
            sdec(ix0 as u32);
            sl(b",\0");
            sdec(iy0 as u32);
            sl(b" \0");
            sdec(iw as u32);
            sl(b"x\0");
            sdec(ih as u32);
            sl(b" src=\0");
            sdec(sx as u32);
            sl(b",\0");
            sdec(sy as u32);
            sl(b"\n\0");
        }
        mark_dirty(ix0 as u32, iy0 as u32, iw as u32, ih as u32);
        1
    }
}
fn winbuf_blit(wb: *mut Winbuf, x: i32, y: i32) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() || BACK.is_null() {
            return;
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        for row in 0..(*wb).h {
            let dy = y + row as i32;
            if dy < 0 || dy >= FRONT.height as i32 {
                continue;
            }
            let (mut sx, mut sw) = (0u32, (*wb).w);
            let mut dx = x;
            if dx < 0 {
                sx = (-dx) as u32;
                dx = 0;
            }
            if (dx as u32) + sw - sx > FRONT.width {
                sw = FRONT.width - dx as u32 + sx;
            }
            if sw <= sx {
                continue;
            }
            let bytes = (sw - sx) * BPPB;
            let src = sbuf.add((row as u64 * (*wb).pitch as u64) as usize + (sx * BPPB) as usize);
            let dst = BACK.add((dy as u32 as u64 * FRONT.pitch as u64) as usize + (dx as u32 * BPPB) as usize);
            copy_row(dst, src, bytes);
        }
        mark_dirty(if x < 0 { 0 } else { x } as u32, if y < 0 { 0 } else { y } as u32, (*wb).w, (*wb).h);
    }
}
fn winbuf_blit_clip(wb: *mut Winbuf, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() || BACK.is_null() {
            return;
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        let mut ix0 = x;
        if ix0 < 0 {
            ix0 = 0;
        }
        if ix0 < cx0 {
            ix0 = cx0;
        }
        let mut iy0 = y;
        if iy0 < 0 {
            iy0 = 0;
        }
        if iy0 < cy0 {
            iy0 = cy0;
        }
        let mut ix1 = x + (*wb).w as i32;
        if ix1 > FRONT.width as i32 {
            ix1 = FRONT.width as i32;
        }
        if ix1 > cx1 {
            ix1 = cx1;
        }
        let mut iy1 = y + (*wb).h as i32;
        if iy1 > FRONT.height as i32 {
            iy1 = FRONT.height as i32;
        }
        if iy1 > cy1 {
            iy1 = cy1;
        }
        if ix1 <= ix0 || iy1 <= iy0 {
            return;
        }
        for dy in iy0..iy1 {
            let row = (dy - y) as u32;
            let src = sbuf.add((row as u64 * (*wb).pitch as u64) as usize + ((ix0 - x) as u32 * BPPB) as usize);
            let dst = BACK.add((dy as u64 * FRONT.pitch as u64) as usize + (ix0 as u32 * BPPB) as usize);
            copy_row(dst, src, ((ix1 - ix0) as u32) * BPPB);
        }
        mark_dirty(ix0 as u32, iy0 as u32, (ix1 - ix0) as u32, (iy1 - iy0) as u32);
    }
}
fn winbuf_blit_scaled(wb: *mut Winbuf, x: i32, y: i32, dw: i32, dh: i32) {
    unsafe {
        if wb.is_null() || (*wb).buf.is_null() || BACK.is_null() || dw <= 0 || dh <= 0 {
            return;
        }
        let sbuf = if !(*wb).display_buf.is_null() { (*wb).display_buf } else { (*wb).buf };
        for row in 0..dh {
            let dy = y + row;
            if dy < 0 || dy >= FRONT.height as i32 {
                continue;
            }
            let sy = ((row as u64 * (*wb).h as u64) / dh as u64) as u32;
            let srcrow = sbuf.add((sy as u64 * (*wb).pitch as u64) as usize);
            let dstrow = BACK.add((dy as u32 as u64 * FRONT.pitch as u64) as usize);
            for col in 0..dw {
                let dx = x + col;
                if dx < 0 || dx >= FRONT.width as i32 {
                    continue;
                }
                let sx = ((col as u64 * (*wb).w as u64) / dw as u64) as u32;
                let s = srcrow.add((sx * BPPB) as usize);
                let d = dstrow.add((dx as u32 * BPPB) as usize);
                d.write(s.read());
                d.add(1).write(s.add(1).read());
                d.add(2).write(s.add(2).read());
                if BPPB == 4 {
                    d.add(3).write(s.add(3).read());
                }
            }
        }
        mark_dirty(if x < 0 { 0 } else { x } as u32, if y < 0 { 0 } else { y } as u32, dw as u32, dh as u32);
    }
}

fn gfx_lock() {
    unsafe {
        let f: u64;
        core::arch::asm!("pushfq; pop {}", out(reg) f, options(nostack));
        core::arch::asm!("cli", options(nostack));
        let cpu = cpu_idx();
        GFX_LOCK_FLAGS[cpu] = f;
        lock_plain_acquire(&GFX_LOCK);
    }
}
fn gfx_unlock() {
    unsafe {
        let cpu = cpu_idx();
        let f = GFX_LOCK_FLAGS[cpu];
        lock_plain_release(&GFX_LOCK);
        core::arch::asm!("push {}; popfq", in(reg) f, options(nostack));
    }
}

// ---- exports p/ o shim ----
#[no_mangle]
pub extern "C" fn rs_basic_drv_init(ops: *const BasicgfxOps, fb: *const FbInfo) {
    unsafe { GOPS = Some(core::ptr::read(ops)) };
    drv_init(fb);
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_set_clip(x: u32, y: u32, w: u32, h: u32) { set_clip(x, y, w, h) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_reset_clip() { reset_clip() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_clear(rgb: u32) { clear(rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_put_pixel(x: u32, y: u32, rgb: u32) { put_pixel(x, y, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_put_pixel_alpha(x: u32, y: u32, rgb: u32, a: u8) { put_pixel_alpha(x, y, rgb, a) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) { fill_rect(x, y, w, h, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_fill_rect_alpha(x: u32, y: u32, w: u32, h: u32, rgb: u32, a: u8) { fill_rect_alpha(x, y, w, h, rgb, a) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_line(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32) { draw_line(x0, y0, x1, y1, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_line_aa(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32) { draw_line_aa(x0, y0, x1, y1, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) { draw_rect(x, y, w, h, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_fill_circle(cx: i32, cy: i32, r: i32, rgb: u32) { fill_circle(cx, cy, r, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_fill_circle_alpha(cx: i32, cy: i32, r: i32, rgb: u32, a: u8) { fill_circle_alpha(cx, cy, r, rgb, a) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_fill_rounded(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32) { fill_rounded_rect(x, y, w, h, r, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_fill_rounded_alpha(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32, a: u8) { fill_rounded_rect_alpha(x, y, w, h, r, rgb, a) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_rounded(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32) { draw_rounded_rect(x, y, w, h, r, rgb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_fill_gradient(x: u32, y: u32, w: u32, h: u32, c0: u32, c1: u32, vert: i32) { fill_gradient(x, y, w, h, c0, c1, vert) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_char(x: u32, y: u32, cp: u32, fg: u32, bg: u32) { draw_char(x, y, cp, fg, bg) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32) { draw_string(x, y, s, fg, bg) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_load_psf2(path: *const u8) -> i32 { load_psf2(path) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_bmp(path: *const u8, x: i32, y: i32) -> i32 { draw_bmp_scaled(path, x, y, 0, 0) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_bmp_scaled(path: *const u8, x: i32, y: i32, dw: i32, dh: i32) -> i32 { draw_bmp_scaled(path, x, y, dw, dh) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_draw_bmp_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, rad: i32) -> i32 { draw_bmp_scaled_r(path, x, y, dw, dh, rad) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_warm_bmp(path: *const u8, dw: i32, dh: i32) { bmp_warm(path, dw, dh) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_present() { present() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_present_rect(x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        let f = lock_acquire(&GFX_LOCK);
        let (mut x, mut y, mut w, mut h) = (x, y, w, h);
        if x < 0 {
            x = 0;
        }
        if y < 0 {
            y = 0;
        }
        if x < FRONT.width as i32 && y < FRONT.height as i32 {
            if x + w > FRONT.width as i32 {
                w = FRONT.width as i32 - x;
            }
            if y + h > FRONT.height as i32 {
                h = FRONT.height as i32 - y;
            }
            if w > 0 && h > 0 {
                mark_dirty(x as u32, y as u32, w as u32, h as u32);
            }
        }
        present_locked();
        lock_release(&GFX_LOCK, f);
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_sync_from_front() { sync_from_front() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_width() -> u32 { unsafe { FRONT.width } }
#[no_mangle]
pub extern "C" fn rs_basic_drv_height() -> u32 { unsafe { FRONT.height } }
#[no_mangle]
pub extern "C" fn rs_basic_drv_get_fb(out: *mut FbInfo) {
    unsafe {
        if !out.is_null() {
            *out = FRONT;
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_set_offload_override(v: i32) {
    unsafe { RQ_OVERRIDE = v }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_render_reserved() -> i32 {
    unsafe { RQ_RESERVED }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_render_offload_active() -> i32 {
    rq_ensure_init();
    unsafe { RQ_ACTIVE }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_enqueue_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 {
    rq_ensure_init();
    unsafe {
        if RQ_ACTIVE == 0 {
            return 0;
        }
    }
    rq_push(RQ_OP_FILL, x, y, w, h, rgb, 0, core::ptr::null_mut(), core::ptr::null(), 0)
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_enqueue_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 {
    rq_ensure_init();
    unsafe {
        if RQ_ACTIVE == 0 {
            return 0;
        }
    }
    rq_push(RQ_OP_RECT, x, y, w, h, rgb, 0, core::ptr::null_mut(), core::ptr::null(), 0)
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_enqueue_clear(rgb: u32) -> i32 {
    rq_ensure_init();
    unsafe {
        if RQ_ACTIVE == 0 {
            return 0;
        }
    }
    rq_push(RQ_OP_CLEAR, 0, 0, 0, 0, rgb, 0, core::ptr::null_mut(), core::ptr::null(), 0)
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_enqueue_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i32 {
    rq_ensure_init();
    unsafe {
        if RQ_ACTIVE == 0 {
            return 0;
        }
    }
    rq_push_text_buf(RQ_OP_TEXT, x, y, 0, 0, bg, fg, core::ptr::null_mut(), s, 0)
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_enqueue_blit(wb: *mut Winbuf, x: i32, y: i32) -> i32 {
    rq_ensure_init();
    unsafe {
        if RQ_ACTIVE == 0 {
            return 0;
        }
    }
    rq_push(RQ_OP_BLIT, x, y, 0, 0, 0, 0, wb, core::ptr::null(), 0)
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_enqueue_putpx(x: i32, y: i32, rgb: u32) -> i32 {
    rq_ensure_init();
    unsafe {
        if RQ_ACTIVE == 0 {
            return 0;
        }
    }
    rq_push(RQ_OP_PUTPX, x, y, 0, 0, rgb, 0, core::ptr::null_mut(), core::ptr::null(), 0)
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_enqueue_bmp(path: *const u8, x: i32, y: i32, w: i32, h: i32, rad: i32) -> i32 {
    rq_ensure_init();
    unsafe {
        if RQ_ACTIVE == 0 {
            return 0;
        }
    }
    let mut buf = [0u8; RQ_TEXT];
    unsafe {
        if !path.is_null() {
            let mut i = 0usize;
            while i < RQ_TEXT - 1 && path.add(i).read() != 0 {
                buf[i] = path.add(i).read();
                i += 1;
            }
        }
    }
    bmp_warm(buf.as_ptr(), w, h);
    rq_push(RQ_OP_BMP, x, y, w, h, 0, rad as u32, core::ptr::null_mut(), buf.as_ptr(), 0)
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_flush_wait() { render_flush_wait() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_drain() { render_drain() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_render_set_clip(x: i32, y: i32, w: i32, h: i32) {
    unsafe {
        RQ_CLIP_ON = 1;
        RQ_CX0 = x;
        RQ_CY0 = y;
        RQ_CX1 = x + w;
        RQ_CY1 = y + h;
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_render_reset_clip() {
    unsafe { RQ_CLIP_ON = 0 }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_render_clip_state(x0: *mut i32, y0: *mut i32, x1: *mut i32, y1: *mut i32) -> i32 {
    // 4 ponteiros separados (ABI do shim): NAO assumir contiguidade
    unsafe {
        let mut tmp = [0i32; 4];
        let r = render_clip_state(tmp.as_mut_ptr());
        if r != 0 {
            *x0 = tmp[0];
            *y0 = tmp[1];
            *x1 = tmp[2];
            *y1 = tmp[3];
        }
        r
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_render_stats(o: *mut RenderStats) { render_stats(o) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_create(w: u32, h: u32) -> *mut Winbuf { winbuf_create(w, h) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_destroy(wb: *mut Winbuf) { winbuf_destroy(wb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_bind(wb: *mut Winbuf) { winbuf_bind(wb) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_unbind() { winbuf_unbind() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_blit(wb: *mut Winbuf, x: i32, y: i32) { winbuf_blit(wb, x, y) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_blit_clip(wb: *mut Winbuf, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32) { winbuf_blit_clip(wb, x, y, cx0, cy0, cx1, cy1) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_blit_scaled(wb: *mut Winbuf, x: i32, y: i32, dw: i32, dh: i32) { winbuf_blit_scaled(wb, x, y, dw, dh) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_blit_gpu(wb: *mut Winbuf, x: i32, y: i32) -> i32 { winbuf_blit_gpu(wb, x, y) }
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_is_dirty(wb: *mut Winbuf) -> i32 {
    unsafe { if wb.is_null() { 0 } else { (*wb).dirty } }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_winbuf_clear_dirty(wb: *mut Winbuf) {
    unsafe {
        if !wb.is_null() {
            (*wb).dirty = 0;
        }
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_irongfx_mark_desktop_dirty(x: u32, y: u32, w: u32, h: u32) {
    unsafe {
        let prev = RT_IS_WINBUF;
        RT_IS_WINBUF = 0;
        mark_dirty(x, y, w, h);
        RT_IS_WINBUF = prev;
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_lock() { gfx_lock() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_unlock() { gfx_unlock() }
#[no_mangle]
pub extern "C" fn rs_basic_drv_back_ggtt() -> u32 {
    unsafe { BLT_BACK_GGTT }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_front_ggtt() -> u32 {
    unsafe {
        // Buffer em scanout AGORA: com flip e' FLIP_GGTT[FLIP_DISP]
        // (o apresentador BCS por copia tambem escreve nele, linha
        // do fboff); sem flip pronto e' o framebuffer GOP.
        if FLIP_READY != 0 {
            FLIP_GGTT[FLIP_DISP as usize]
        } else {
            igpu_fb_ggtt_offset()
        }
    }
}
#[no_mangle]
/// Completa flip adiado no IRQ de vblank (vetor 50): se o latch ja'
/// aconteceu, present_locked gira+precopia na hora, mesmo sem novo
/// present do servidor. Trylock: IRQ nunca bloqueia no GFX_LOCK.
#[no_mangle]
pub extern "C" fn rs_basic_drv_flip_pending() -> i32 {
    unsafe { if FLIP_PENDING != 0 { 1 } else { 0 } }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_present_pending() {
    unsafe {
        if FLIP_PENDING == 0 {
            return;
        }
        if FLIP_READY == 0 || FLIP_ENABLED == 0 {
            FLIP_PENDING = 0;
            return;
        }
        let tok = match lock_try_acquire(&GFX_LOCK) {
            Some(t) => t,
            None => return,
        };
        let before = FLIP_DISP;
        present_locked();
        if FLIP_ENABLED == 0 || FLIP_DISP != before {
            FLIP_PENDING = 0;
        }
        lock_release(&GFX_LOCK, tok);
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_set_flip_remap_cr3(cr3: u64) {
    unsafe { FLIP_REMAP_CR3 = cr3 }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_set_flip_hold(h: i32) {
    unsafe { FLIP_HOLD = h }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_back_surface(out_va: *mut *mut u8) -> i32 {
    unsafe {
        if BACK.is_null() {
            return -1;
        }
        *out_va = BACK;
        0
    }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_back_pitch() -> u32 {
    unsafe { FRONT.pitch }
}
#[no_mangle]
pub extern "C" fn rs_basic_drv_free_zombies_for(owner: i32) { winbuf_free_zombies_for(owner) }


// Aliases C (substituem o shim kernel/drivers/video/basicgfx.c).
#[no_mangle]
pub extern "C" fn basicgfx_set_clip(x: u32, y: u32, w: u32, h: u32) -> () { unsafe { rs_basic_drv_set_clip(x, y, w, h) } }
#[no_mangle]
pub extern "C" fn basicgfx_reset_clip() -> () { unsafe { rs_basic_drv_reset_clip() } }
#[no_mangle]
pub extern "C" fn basicgfx_clear(rgb: u32) -> () { unsafe { rs_basic_drv_clear(rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_put_pixel(x: u32, y: u32, rgb: u32) -> () { unsafe { rs_basic_drv_put_pixel(x, y, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_put_pixel_alpha(x: u32, y: u32, rgb: u32, a: u8) -> () { unsafe { rs_basic_drv_put_pixel_alpha(x, y, rgb, a) } }
#[no_mangle]
pub extern "C" fn basicgfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) -> () { unsafe { rs_basic_drv_fill_rect(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_fill_rect_alpha(x: u32, y: u32, w: u32, h: u32, rgb: u32, a: u8) -> () { unsafe { rs_basic_drv_fill_rect_alpha(x, y, w, h, rgb, a) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_line(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32) -> () { unsafe { rs_basic_drv_draw_line(x0, y0, x1, y1, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_line_aa(x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32) -> () { unsafe { rs_basic_drv_draw_line_aa(x0, y0, x1, y1, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32) -> () { unsafe { rs_basic_drv_draw_rect(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_fill_circle(cx: i32, cy: i32, r: i32, rgb: u32) -> () { unsafe { rs_basic_drv_fill_circle(cx, cy, r, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_fill_circle_alpha(cx: i32, cy: i32, r: i32, rgb: u32, a: u8) -> () { unsafe { rs_basic_drv_fill_circle_alpha(cx, cy, r, rgb, a) } }
#[no_mangle]
pub extern "C" fn basicgfx_fill_rounded(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32) -> () { unsafe { rs_basic_drv_fill_rounded(x, y, w, h, r, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_fill_rounded_alpha(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32, a: u8) -> () { unsafe { rs_basic_drv_fill_rounded_alpha(x, y, w, h, r, rgb, a) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_rounded(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32) -> () { unsafe { rs_basic_drv_draw_rounded(x, y, w, h, r, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_fill_gradient(x: u32, y: u32, w: u32, h: u32, c0: u32, c1: u32, vert: i32) -> () { unsafe { rs_basic_drv_fill_gradient(x, y, w, h, c0, c1, vert) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_char(x: u32, y: u32, cp: u32, fg: u32, bg: u32) -> () { unsafe { rs_basic_drv_draw_char(x, y, cp, fg, bg) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32) -> () { unsafe { rs_basic_drv_draw_string(x, y, s as _, fg, bg) } }
#[no_mangle]
pub extern "C" fn basicgfx_load_psf2(path: *const u8) -> i32 { unsafe { rs_basic_drv_load_psf2(path as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_bmp(path: *const u8, x: i32, y: i32) -> i32 { unsafe { rs_basic_drv_draw_bmp(path as _, x, y) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_bmp_scaled(path: *const u8, x: i32, y: i32, dw: i32, dh: i32) -> i32 { unsafe { rs_basic_drv_draw_bmp_scaled(path as _, x, y, dw, dh) } }
#[no_mangle]
pub extern "C" fn basicgfx_draw_bmp_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, rad: i32) -> i32 { unsafe { rs_basic_drv_draw_bmp_scaled_r(path as _, x, y, dw, dh, rad) } }
#[no_mangle]
pub extern "C" fn basicgfx_warm_bmp(path: *const u8, dw: i32, dh: i32) -> () { unsafe { rs_basic_drv_warm_bmp(path as _, dw, dh) } }
#[no_mangle]
pub extern "C" fn basicgfx_present() -> () { unsafe { rs_basic_drv_present() } }
#[no_mangle]
pub extern "C" fn basicgfx_present_rect(x: i32, y: i32, w: i32, h: i32) -> () { unsafe { rs_basic_drv_present_rect(x, y, w, h) } }
#[no_mangle]
pub extern "C" fn basicgfx_sync_from_front() -> () { unsafe { rs_basic_drv_sync_from_front() } }
#[no_mangle]
pub extern "C" fn basicgfx_width() -> u32 { unsafe { rs_basic_drv_width() } }
#[no_mangle]
pub extern "C" fn basicgfx_height() -> u32 { unsafe { rs_basic_drv_height() } }
#[no_mangle]
pub extern "C" fn basicgfx_get_fb(out: *mut u8) -> () { unsafe { rs_basic_drv_get_fb(out as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_set_offload_override(v: i32) -> () { unsafe { rs_basic_drv_set_offload_override(v) } }
#[no_mangle]
pub extern "C" fn basicgfx_render_reserved() -> i32 { unsafe { rs_basic_drv_render_reserved() } }
#[no_mangle]
pub extern "C" fn basicgfx_render_offload_active() -> i32 { unsafe { rs_basic_drv_render_offload_active() } }
#[no_mangle]
pub extern "C" fn basicgfx_enqueue_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 { unsafe { rs_basic_drv_enqueue_fill(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_enqueue_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 { unsafe { rs_basic_drv_enqueue_rect(x, y, w, h, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_enqueue_clear(rgb: u32) -> i32 { unsafe { rs_basic_drv_enqueue_clear(rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_enqueue_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i32 { unsafe { rs_basic_drv_enqueue_text(x, y, s as _, fg, bg) } }
#[no_mangle]
pub extern "C" fn basicgfx_enqueue_blit(wb: *mut u8, x: i32, y: i32) -> i32 { unsafe { rs_basic_drv_enqueue_blit(wb as _, x, y) } }
#[no_mangle]
pub extern "C" fn basicgfx_enqueue_putpx(x: i32, y: i32, rgb: u32) -> i32 { unsafe { rs_basic_drv_enqueue_putpx(x, y, rgb) } }
#[no_mangle]
pub extern "C" fn basicgfx_enqueue_bmp(path: *const u8, x: i32, y: i32, w: i32, h: i32, rad: i32) -> i32 { unsafe { rs_basic_drv_enqueue_bmp(path as _, x, y, w, h, rad) } }
#[no_mangle]
pub extern "C" fn basicgfx_flush_wait() -> () { unsafe { rs_basic_drv_flush_wait() } }
#[no_mangle]
pub extern "C" fn basicgfx_drain() -> () { unsafe { rs_basic_drv_drain() } }
#[no_mangle]
pub extern "C" fn basicgfx_render_set_clip(x: i32, y: i32, w: i32, h: i32) -> () { unsafe { rs_basic_drv_render_set_clip(x, y, w, h) } }
#[no_mangle]
pub extern "C" fn basicgfx_render_reset_clip() -> () { unsafe { rs_basic_drv_render_reset_clip() } }
#[no_mangle]
pub extern "C" fn basicgfx_render_clip_state(x0: *mut i32, y0: *mut i32, x1: *mut i32, y1: *mut i32) -> i32 { unsafe { rs_basic_drv_render_clip_state(x0 as _, y0 as _, x1 as _, y1 as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_render_stats(o: *mut u8) -> () { unsafe { rs_basic_drv_render_stats(o as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_destroy(wb: *mut u8) -> () { unsafe { rs_basic_drv_winbuf_destroy(wb as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_bind(wb: *mut u8) -> () { unsafe { rs_basic_drv_winbuf_bind(wb as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_unbind() -> () { unsafe { rs_basic_drv_winbuf_unbind() } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_blit(wb: *mut u8, x: i32, y: i32) -> () { unsafe { rs_basic_drv_winbuf_blit(wb as _, x, y) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_blit_clip(wb: *mut u8, x: i32, y: i32, cx0: i32, cy0: i32, cx1: i32, cy1: i32) -> () { unsafe { rs_basic_drv_winbuf_blit_clip(wb as _, x, y, cx0, cy0, cx1, cy1) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_blit_scaled(wb: *mut u8, x: i32, y: i32, dw: i32, dh: i32) -> () { unsafe { rs_basic_drv_winbuf_blit_scaled(wb as _, x, y, dw, dh) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_blit_gpu(wb: *mut u8, x: i32, y: i32) -> i32 { unsafe { rs_basic_drv_winbuf_blit_gpu(wb as _, x, y) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_is_dirty(wb: *mut u8) -> i32 { unsafe { rs_basic_drv_winbuf_is_dirty(wb as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_clear_dirty(wb: *mut u8) -> () { unsafe { rs_basic_drv_winbuf_clear_dirty(wb as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_irongfx_mark_desktop_dirty(x: u32, y: u32, w: u32, h: u32) -> () { unsafe { rs_basic_drv_irongfx_mark_desktop_dirty(x, y, w, h) } }
#[no_mangle]
pub extern "C" fn basicgfx_lock() -> () { unsafe { rs_basic_drv_lock() } }
#[no_mangle]
pub extern "C" fn basicgfx_unlock() -> () { unsafe { rs_basic_drv_unlock() } }
#[no_mangle]
pub extern "C" fn basicgfx_back_ggtt() -> u32 { unsafe { rs_basic_drv_back_ggtt() } }
#[no_mangle]
pub extern "C" fn basicgfx_front_ggtt() -> u32 { unsafe { rs_basic_drv_front_ggtt() } }
#[no_mangle]
pub extern "C" fn basicgfx_set_flip_remap_cr3(cr3: u64) -> () { unsafe { rs_basic_drv_set_flip_remap_cr3(cr3) } }
#[no_mangle]
pub extern "C" fn basicgfx_present_pending() -> () { unsafe { rs_basic_drv_present_pending() } }
#[no_mangle]
pub extern "C" fn basicgfx_flip_pending() -> i32 { unsafe { rs_basic_drv_flip_pending() } }
#[no_mangle]
pub extern "C" fn basicgfx_set_flip_hold(h: i32) -> () { unsafe { rs_basic_drv_set_flip_hold(h) } }
#[no_mangle]
pub extern "C" fn basicgfx_back_surface(out_va: *mut *mut u8) -> i32 { unsafe { rs_basic_drv_back_surface(out_va as _) } }
#[no_mangle]
pub extern "C" fn basicgfx_back_pitch() -> u32 { unsafe { rs_basic_drv_back_pitch() } }
#[no_mangle]
pub extern "C" fn basicgfx_free_zombies_for(owner: i32) -> () { unsafe { rs_basic_drv_free_zombies_for(owner) } }

// ---- ops do kernel montadas em Rust (substituem o shim C) ----
extern "C" {
    fn serial_write(s: *const u8);
    fn kmalloc(sz: usize) -> *mut u8;
    fn kfree(p: *mut u8);
    fn pmm_alloc_page() -> *mut u8;
    fn pmm_alloc_pages(n: u32) -> *mut u8;
    fn pmm_free_page(p: *mut u8);
    fn vmm_map_wc(a: u64, s: u64) -> i32;
    fn vmm_map_page(v: u64, p: u64, f: u64) -> i32;
    fn vmm_map_range_in(pml4: *mut u8, virt: u64, phys: *const u64, n: u32, flags: u64) -> i32;
    fn vmm_unmap_range(v: u64, pages: u32) -> i32;
    fn vmm_virt_to_phys(v: u64) -> u64;
    fn vmm_kernel_pml4() -> *mut u64;
    fn vmm_switch_pml4(p: *mut u64);
    fn vfs_stat(path: *const u8, st: *mut VfsStatM) -> i32;
    fn vfs_read(path: *const u8, buf: *mut u8, len: usize) -> i32;
    fn timer_get_ticks() -> u64;
    fn sleep_ms(ms: u32);
    fn sched_current_cr3() -> u64;
    fn smp_cpu_index() -> i32;
    fn acpi_cpu_count() -> i32;
    fn acpi_lapic_ids() -> *const u8;
    fn lapic_send_ipi(id: u8, vec: u8);
    fn sched_charge_work(cpu: i32, entries: u64);
    fn simd_guard_begin(x: i32) -> i32;
    fn simd_guard_end(x: i32);
    static font8x16: [[u8; 16]; 256];
}

#[repr(C)]
struct VfsStatM {
    inode: u32,
    typ: u8,
    size: u32,
}

unsafe extern "C" fn op_kmalloc(sz: u64) -> *mut u8 {
    kmalloc(sz as usize)
}
unsafe extern "C" fn op_map_wc(a: u64, s: u64) {
    vmm_map_wc(a, s);
}
unsafe extern "C" fn op_unmap_range(v: u64, pages: u32) {
    vmm_unmap_range(v, pages);
}
unsafe extern "C" fn op_kernel_pml4() -> *mut u8 {
    vmm_kernel_pml4() as *mut u8
}
unsafe extern "C" fn op_switch_pml4(p: *mut u8) {
    vmm_switch_pml4(p as *mut u64)
}
unsafe extern "C" fn op_vfs_stat_size(path: *const u8) -> i64 {
    let mut st = VfsStatM {
        inode: 0,
        typ: 0,
        size: 0,
    };
    if vfs_stat(path, &mut st) != 0 {
        -1
    } else {
        st.size as i64
    }
}
unsafe extern "C" fn op_vfs_read(path: *const u8, buf: *mut u8, len: u32) -> i32 {
    vfs_read(path, buf, len as usize)
}

static BASICGFX_OPS: BasicgfxOps = BasicgfxOps {
    serial: serial_write,
    kmalloc: op_kmalloc,
    kfree: kfree,
    pmm_alloc_page: pmm_alloc_page,
    pmm_alloc_pages: pmm_alloc_pages,
    pmm_free_page: pmm_free_page,
    map_wc: op_map_wc,
    map_page: vmm_map_page,
    map_range_in: vmm_map_range_in,
    unmap_range: op_unmap_range,
    virt_to_phys: vmm_virt_to_phys,
    kernel_pml4: op_kernel_pml4,
    switch_pml4: op_switch_pml4,
    vfs_stat_size: op_vfs_stat_size,
    vfs_read: op_vfs_read,
    ticks: timer_get_ticks,
    sleep_ms: sleep_ms,
    current_cr3: sched_current_cr3,
    cpu_index: smp_cpu_index,
    cpu_count: acpi_cpu_count,
    lapic_ids: acpi_lapic_ids,
    lapic_send_ipi: lapic_send_ipi,
    charge_work: sched_charge_work,
    simd_guard_begin: simd_guard_begin,
    simd_guard_end: simd_guard_end,
    font8x16: core::ptr::addr_of!(font8x16) as *const u8,
};

#[no_mangle]
pub extern "C" fn basicgfx_init(fb: *const FbInfo) {
    rs_basic_drv_init(&BASICGFX_OPS, fb);
}

unsafe impl Sync for BasicgfxOps {}

// Aliases com nomes irregulares do shim C original.
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_free_zombies_for(owner: i32) { rs_basic_drv_free_zombies_for(owner) }
#[no_mangle]
pub extern "C" fn basicgfx_draw_bmp_file(path: *const u8, x: i32, y: i32) -> i32 { rs_basic_drv_draw_bmp(path, x, y) }
#[no_mangle]
pub extern "C" fn basicgfx_draw_bmp_file_scaled(path: *const u8, x: i32, y: i32, dw: i32, dh: i32) -> i32 { rs_basic_drv_draw_bmp_scaled(path, x, y, dw, dh) }
#[no_mangle]
pub extern "C" fn basicgfx_draw_bmp_file_scaled_r(path: *const u8, x: i32, y: i32, dw: i32, dh: i32, rad: i32) -> i32 { rs_basic_drv_draw_bmp_scaled_r(path, x, y, dw, dh, rad) }
#[no_mangle]
pub extern "C" fn basicgfx_warm_bmp_file(path: *const u8, dw: i32, dh: i32) { rs_basic_drv_warm_bmp(path, dw, dh) }
#[no_mangle]
pub extern "C" fn basicgfx_fill_rounded_rect(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32) { rs_basic_drv_fill_rounded(x, y, w, h, r, rgb) }
#[no_mangle]
pub extern "C" fn basicgfx_fill_rounded_rect_alpha(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32, a: u8) { rs_basic_drv_fill_rounded_alpha(x, y, w, h, r, rgb, a) }
#[no_mangle]
pub extern "C" fn basicgfx_draw_rounded_rect(x: i32, y: i32, w: i32, h: i32, r: i32, rgb: u32) { rs_basic_drv_draw_rounded(x, y, w, h, r, rgb) }
#[no_mangle]
pub extern "C" fn basicgfx_fill_gradient_linear(x: u32, y: u32, w: u32, h: u32, c0: u32, c1: u32, vert: i32) { rs_basic_drv_fill_gradient(x, y, w, h, c0, c1, vert) }

// Aliases render_* (nomes do shim C sem o_aqui_rs_basic_drv_).
#[no_mangle]
pub extern "C" fn basicgfx_render_enqueue_clear(rgb: u32) -> i32 { rs_basic_drv_enqueue_clear(rgb) }
#[no_mangle]
pub extern "C" fn basicgfx_render_enqueue_fill(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 { rs_basic_drv_enqueue_fill(x, y, w, h, rgb) }
#[no_mangle]
pub extern "C" fn basicgfx_render_enqueue_rect(x: i32, y: i32, w: i32, h: i32, rgb: u32) -> i32 { rs_basic_drv_enqueue_rect(x, y, w, h, rgb) }
#[no_mangle]
pub extern "C" fn basicgfx_render_enqueue_text(x: i32, y: i32, s: *const u8, fg: u32, bg: u32) -> i32 { rs_basic_drv_enqueue_text(x, y, s, fg, bg) }
#[no_mangle]
pub extern "C" fn basicgfx_render_enqueue_blit(wb: *mut u8, x: i32, y: i32) -> i32 { rs_basic_drv_enqueue_blit(wb as *mut Winbuf, x, y) }
#[no_mangle]
pub extern "C" fn basicgfx_render_enqueue_putpx(x: i32, y: i32, rgb: u32) -> i32 { rs_basic_drv_enqueue_putpx(x, y, rgb) }
#[no_mangle]
pub extern "C" fn basicgfx_render_enqueue_bmp(path: *const u8, x: i32, y: i32, w: i32, h: i32, rad: i32) -> i32 { rs_basic_drv_enqueue_bmp(path, x, y, w, h, rad) }
#[no_mangle]
pub extern "C" fn basicgfx_render_flush_wait() { rs_basic_drv_flush_wait() }
#[no_mangle]
pub extern "C" fn basicgfx_render_drain() { rs_basic_drv_drain() }
#[no_mangle]
pub extern "C" fn basicgfx_set_render_offload_override(v: i32) { rs_basic_drv_set_offload_override(v) }
#[no_mangle]
pub extern "C" fn basicgfx_winbuf_create(w: u32, h: u32) -> *mut u8 { rs_basic_drv_winbuf_create(w, h) as *mut u8 }
#[no_mangle]
pub extern "C" fn irongfx_mark_desktop_dirty(x: u32, y: u32, w: u32, h: u32) { rs_basic_drv_irongfx_mark_desktop_dirty(x, y, w, h) }
