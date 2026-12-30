//! Cache de BMPs decodificados do tema (wallpaper, topbar, dock,
//! titlebars, winbg e icones do app) para o txserver.
//!
//! Problema: a superficie mapeada do usuario (kind 0, sem GPU) decodifica
//! cada BMP via irongfx (`fx_draw_bmp_scaled` -> `bmp_get`), cujo cache
//! interno tem apenas 2 slots. O tema usa ~11 assets distintos por frame
//! (wallpaper 1366x768, topbar, dock, titlebar-a/i, winbg-a/i, 4+ icones),
//! entao o cache de 2 slots entra em thrashing: o arquivo e' RELIDO e
//! RE-DECODED a cada frame.
//!
//! Solucao: cache proprio aqui, estatico e limitado, indexado pelo caminho
//! do asset — cada BMP e' decodificado UMA vez e os frames seguintes
//! blitam os pixels RGBA direto da memoria. O blit replica exatamente a
//! logica do caminho mapeado de `fx_draw_bmp_scaled` (bilinear
//! premultiplicada por alpha, mascara de cantos arredondados, clip por
//! pixel, blend e damage), logo o comportamento visual nao muda.
//!
//! Fallback: superficie de kernel (kind 1/desktop), superficie com GPU
//! (o blit abaixo pula o gpu_flush interno de fx_draw_bmp_scaled),
//! caminho nulo, cache cheio (evict round-robin da turma), asset grande
//! demais ou erro de decode/leitura -> delega 1x para
//! `fx_draw_bmp_scaled` (caminho antigo, syscall no kernel que ja tem
//! cache proprio de 48/64 entradas).
//!
//! Memoria (BSS demand-paged, so' toca RAM o que for decodificado):
//!   - 8 slots x 32 KB  (icones 44x44 ~8 KB)
//!   - 6 slots x 256 KB (topbar/dock/titlebar ~130 KB)
//!   - 3 slots x 1.25 MB (winbg-a/i ~1 MB)
//!   - 1 slot  x 4.26 MB (wallpaper 1366x768 RGBA = 4_196_352 B)
//!   - 1 buffer de leitura x 4.26 MB (wallpaper.bmp ~4.2 MB)
//!   total ~14 MB de BSS; ~7 MB tocados no pior caso (todos os assets).

use core::arch::asm;
use trixie_irongfx::{fx_damage, fx_draw_bmp_scaled, FxSurface};

// ---------- syscall (mesa minima: vfs_read) ----------

#[inline(always)]
unsafe fn sc(n: i64, a1: i64, a2: i64, a3: i64) -> i64 {
    let ret: i64;
    unsafe {
        asm!(
            "syscall",
            inlateout("rax") n => ret,
            in("rdi") a1,
            in("rsi") a2,
            in("rdx") a3,
            in("r10") 0i64,
            in("r8") 0i64,
            in("r9") 0i64,
            out("rcx") _,
            out("r11") _,
            options(nostack),
        );
    }
    ret
}

unsafe fn sys_vfs_read(path: *const u8, buf: *mut u8, max: usize) -> i64 {
    unsafe { sc(30, path as i64, buf as i64, max as i64) }
}

// ---------- cache ----------

/// Turmas de slots por tamanho do asset (RGBA = w*h*4):
/// A: icones pequenos; B: topbar/dock/titlebars; C: winbg; D: wallpaper.
const T_A: usize = 0;
const T_B: usize = 1;
const T_C: usize = 2;
const T_D: usize = 3;
const T_N: usize = 4;
const SLOT_N: [usize; T_N] = [8, 6, 3, 1];
const SLOT_BYTES: [usize; T_N] = [32 * 1024, 262_144, 1_310_720, 4_259_840];
const CACHE_N: usize = SLOT_N[0] + SLOT_N[1] + SLOT_N[2] + SLOT_N[3];
const PATH_MAX: usize = 64;
/// Buffer de leitura do arquivo (wallpaper.bmp ~4.2 MB).
const LOAD_MAX: usize = 4_259_840;

#[derive(Clone, Copy)]
struct BmpEnt {
    path: [u8; PATH_MAX],
    w: i32,
    h: i32,
    rgba: *mut u8,
    tier: usize,
}

const ZERO_ENT: BmpEnt = BmpEnt { path: [0; PATH_MAX], w: 0, h: 0, rgba: core::ptr::null_mut(), tier: 0 };

static mut CACHE: [BmpEnt; CACHE_N] = [ZERO_ENT; CACHE_N];
/// Proximo slot a usar em cada turma (round-robin = "cache cheio" e'
/// eviction, nunca bloqueio).
static mut TIER_NEXT: [usize; T_N] = [0; T_N];

static mut POOL_A: [[u8; 32 * 1024]; SLOT_N[0]] = [[0; 32 * 1024]; SLOT_N[0]];
static mut POOL_B: [[u8; 262_144]; SLOT_N[1]] = [[0; 262_144]; SLOT_N[1]];
static mut POOL_C: [[u8; 1_310_720]; SLOT_N[2]] = [[0; 1_310_720]; SLOT_N[2]];
static mut POOL_D: [[u8; LOAD_MAX]; SLOT_N[3]] = [[0; LOAD_MAX]; SLOT_N[3]];
/// Buffer de leitura do arquivo (wallpaper.bmp ~4.2 MB).
static mut LOADBUF: [u8; LOAD_MAX] = [0; LOAD_MAX];

/// indice linear da entrada (turma, slot) no CACHE[]
fn ent_idx(tier: usize, slot: usize) -> usize {
    let mut base = 0usize;
    for t in 0..tier {
        base += SLOT_N[t];
    }
    base + slot
}

fn pool_ptr(tier: usize, slot: usize) -> *mut u8 {
    unsafe {
        match tier {
            T_A => POOL_A[slot].as_mut_ptr(),
            T_B => POOL_B[slot].as_mut_ptr(),
            T_C => POOL_C[slot].as_mut_ptr(),
            T_D => POOL_D[slot].as_mut_ptr(),
            _ => core::ptr::null_mut(),
        }
    }
}

fn cstr_len(p: *const u8) -> usize {
    let mut n = 0usize;
    unsafe {
        while p.add(n).read() != 0 {
            n += 1;
        }
    }
    n
}

/// Byte i da CStr com truncamento em `len` (0 apos o fim) — mesma
/// semantica de comparacao do cache do irongfx.
fn byte_cstr(p: *const u8, len: usize, i: usize) -> u8 {
    if i >= len {
        0
    } else {
        unsafe { p.add(i).read() }
    }
}

fn rd_u32le(p: *const u8, off: usize) -> u32 {
    unsafe {
        (p.add(off).read() as u32)
            | ((p.add(off + 1).read() as u32) << 8)
            | ((p.add(off + 2).read() as u32) << 16)
            | ((p.add(off + 3).read() as u32) << 24)
    }
}

fn rd_u16le(p: *const u8, off: usize) -> u16 {
    unsafe { (p.add(off).read() as u16) | ((p.add(off + 1).read() as u16) << 8) }
}

fn rd_i32le(p: *const u8, off: usize) -> i32 {
    rd_u32le(p, off) as i32
}

/// Achata a entrada com esse path (ate o NUL coincidente, igual ao
/// bmp_cache_idx do irongfx).
fn cache_find(path: *const u8, plen: usize) -> Option<usize> {
    unsafe {
        for i in 0..CACHE_N {
            let e = &CACHE[i];
            if e.rgba.is_null() {
                continue;
            }
            let mut eq = false;
            for j in 0..PATH_MAX {
                let a = e.path[j];
                let b = byte_cstr(path, plen, j);
                if a != b {
                    break;
                }
                if a == 0 {
                    eq = true;
                    break;
                }
            }
            if eq {
                return Some(i);
            }
        }
        None
    }
}

/// turma adequada para uma imagem w*h (menor que comporta; None se nao
/// ha' turma -> chamador faz fallback direto).
fn tier_for(px4: usize) -> Option<usize> {
    for t in 0..T_N {
        if px4 <= SLOT_BYTES[t] {
            return Some(t);
        }
    }
    None
}

/// Decodifica o BMP (BI_RGB 24/32bpp, top-down ou bottom-up) para RGBA
/// straight-alpha no slot da turma e registra no cache. Erra (None) em
/// qualquer formato/tamanho nao suportado ou falha de leitura — o
/// chamador entao usa o caminho direto.
unsafe fn bmp_load(path: *const u8, plen: usize) -> Option<usize> {
    unsafe {
        let buf = core::ptr::addr_of_mut!(LOADBUF) as *mut u8;
        let rd = sys_vfs_read(path, buf, LOAD_MAX);
        if rd < 54 {
            return None;
        }
        let rd = rd as usize;
        if buf.read() != b'B' || buf.add(1).read() != b'M' {
            return None;
        }
        let data_off = rd_u32le(buf, 10) as usize;
        let dib = rd_u32le(buf, 14);
        if dib < 40 || data_off >= rd {
            return None;
        }
        let bw = rd_i32le(buf, 18);
        let mut bh = rd_i32le(buf, 22);
        let bpp = rd_u16le(buf, 28) as usize;
        let comp = rd_u32le(buf, 30);
        if bw <= 0 || bh == 0 || comp != 0 || (bpp != 32 && bpp != 24) {
            return None;
        }
        let mut top_down = false;
        if bh < 0 {
            bh = -bh;
            top_down = true;
        }
        let bwu = bw as usize;
        let bhu = bh as usize;
        let tier = tier_for(bwu * bhu * 4)?;
        let row_bytes = ((bwu * (bpp / 8)) + 3) & !3usize;
        if data_off + row_bytes * bhu > rd {
            return None;
        }
        // alpha real no asset? (32bpp com algum byte A != 0)
        let mut has_alpha = false;
        if bpp == 32 {
            let mut ry = 0usize;
            while ry < bhu && !has_alpha {
                let row = buf.add(data_off + ry * row_bytes);
                let mut rx = 0usize;
                while rx < bwu {
                    if row.add(rx * 4 + 3).read() != 0 {
                        has_alpha = true;
                        break;
                    }
                    rx += 1;
                }
                ry += 1;
            }
        }
        // slot round-robin da turma (cache "cheio" = eviction, nao erro)
        let n = SLOT_N[tier];
        let slot = TIER_NEXT[tier] % n;
        TIER_NEXT[tier] = TIER_NEXT[tier].wrapping_add(1);
        let rgba = pool_ptr(tier, slot);
        for syi in 0..bhu {
            let ry = if top_down { syi } else { bhu - 1 - syi };
            let row = buf.add(data_off + ry * row_bytes);
            for sxi in 0..bwu {
                let (b, g, r, a) = if bpp == 32 {
                    let bb = row.add(sxi * 4).read();
                    let gg = row.add(sxi * 4 + 1).read();
                    let rr = row.add(sxi * 4 + 2).read();
                    let mut aa = row.add(sxi * 4 + 3).read();
                    if !has_alpha {
                        aa = 255;
                    }
                    (bb, gg, rr, aa)
                } else {
                    (
                        row.add(sxi * 3).read(),
                        row.add(sxi * 3 + 1).read(),
                        row.add(sxi * 3 + 2).read(),
                        255u8,
                    )
                };
                let o = (syi * bwu + sxi) * 4;
                rgba.add(o).write(r);
                rgba.add(o + 1).write(g);
                rgba.add(o + 2).write(b);
                rgba.add(o + 3).write(a);
            }
        }
        let e = &mut CACHE[ent_idx(tier, slot)];
        let mut i = 0usize;
        while i < plen && i < PATH_MAX - 1 {
            e.path[i] = byte_cstr(path, plen, i);
            i += 1;
        }
        e.path[i] = 0;
        e.w = bw;
        e.h = bh;
        e.rgba = rgba;
        e.tier = tier;
        Some(ent_idx(tier, slot))
    }
}

/// Entrada no cache (decodifica 1x se necessario). None = usar fallback.
fn bmp_get(path: *const u8) -> Option<(*mut u8, i32, i32)> {
    unsafe {
        if path.is_null() {
            return None;
        }
        let plen = cstr_len(path);
        if plen == 0 || plen >= PATH_MAX {
            return None;
        }
        let idx = match cache_find(path, plen) {
            Some(i) => i,
            None => bmp_load(path, plen)?,
        };
        let e = &CACHE[idx];
        if e.rgba.is_null() {
            return None;
        }
        Some((e.rgba, e.w, e.h))
    }
}

/// Preenche o cache com um asset (prewarm no boot). Falha e' silenciosa:
/// o desenho cai no caminho direto.
pub unsafe fn bmp_prewarm(path: *const u8) {
    let _ = bmp_get(path);
}

// ---------- blit (replica o caminho mapeado de fx_draw_bmp_scaled) ----------

fn in_round(x: i32, y: i32, w: i32, h: i32, r: i32) -> bool {
    if r <= 0 {
        return true;
    }
    let cx = if x < r { (r - 1) - x } else if x >= w - r { x - (w - r) } else { 0 };
    let cy = if y < r { (r - 1) - y } else if y >= h - r { y - (h - r) } else { 0 };
    if cx != 0 && cy != 0 {
        return cx.wrapping_mul(cx).wrapping_add(cy.wrapping_mul(cy)) < r.wrapping_mul(r);
    }
    true
}

unsafe fn px(s: &FxSurface, x: i32, y: i32, rgb: u32) {
    unsafe {
        if s.bpp == 3 {
            let p = s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(3));
            p.write(rgb as u8);
            p.add(1).write((rgb >> 8) as u8);
            p.add(2).write((rgb >> 16) as u8);
        } else {
            (s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(4)) as *mut u32)
                .write_unaligned(rgb & 0xFFFFFF);
        }
    }
}

unsafe fn px_get(s: &FxSurface, x: i32, y: i32) -> u32 {
    unsafe {
        if s.bpp == 3 {
            let p = s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(3));
            (p.read() as u32) | ((p.add(1).read() as u32) << 8) | ((p.add(2).read() as u32) << 16)
        } else {
            (s.base.add((y as usize).wrapping_mul(s.pitch as usize)).add((x as usize).wrapping_mul(4)) as *const u32)
                .read_unaligned() & 0xFFFFFF
        }
    }
}

/// Desenha o BMP `path` em (x,y) escalado a (w,h) com cantos de raio
/// `radius` (0 = sem arredondar; w/h <= 0 = tamanho nativo).
///
/// Cache: decodifica/carrega o asset UMA vez (por caminho) e reutiliza
/// os pixels nos frames seguintes. Fallback para `fx_draw_bmp_scaled`
/// (caminho antigo) quando o cache nao se aplica ou falha — comportamento
/// identico ao de antes.
pub unsafe fn bmp_draw(s: &mut FxSurface, path: *const u8, x: i32, y: i32, w: i32, h: i32, radius: i32) -> i32 {
    unsafe {
        // Caminhos fora do alcance do cache: superficie de kernel
        // (desktop kind 1 -> syscall, o kernel ja cacheia 48/64), nao
        // mapeada, GPU (o blit CPU abaixo pularia o gpu_flush interno
        // de fx_draw_bmp_scaled) ou base nula.
        if s.base.is_null() || s.mapped == 0 || s.kind != 0 || s.gpu != 0 {
            return fx_draw_bmp_scaled(s as *mut FxSurface, path, x, y, w, h, radius);
        }
        let (rgba, cw, ch) = match bmp_get(path) {
            Some(v) => v,
            // cache cheio/erro/formato: carrega direto (comportamento antigo)
            None => return fx_draw_bmp_scaled(s as *mut FxSurface, path, x, y, w, h, radius),
        };
        let outw = if w > 0 { w } else { cw };
        let outh = if h > 0 { h } else { ch };
        if outw <= 0 || outh <= 0 {
            return -1;
        }
        let identity = outw == cw && outh == ch;
        // damage unico do retangulo destino (clippado) — igual ao original
        let mut bdx0 = x;
        let mut bdy0 = y;
        let mut bdx1 = x + outw;
        let mut bdy1 = y + outh;
        if bdx0 < 0 {
            bdx0 = 0;
        }
        if bdy0 < 0 {
            bdy0 = 0;
        }
        if bdx1 > s.w as i32 {
            bdx1 = s.w as i32;
        }
        if bdy1 > s.h as i32 {
            bdy1 = s.h as i32;
        }
        if s.clip_on != 0 {
            if bdx0 < s.cx {
                bdx0 = s.cx;
            }
            if bdy0 < s.cy {
                bdy0 = s.cy;
            }
            if bdx1 > s.cx + s.cw {
                bdx1 = s.cx + s.cw;
            }
            if bdy1 > s.cy + s.ch {
                bdy1 = s.cy + s.ch;
            }
        }
        if bdx1 > bdx0 && bdy1 > bdy0 {
            fx_damage(s, bdx0, bdy0, bdx1 - bdx0, bdy1 - bdy0);
        }
        for syi in 0..outh {
            let dy = y + syi;
            if dy < 0 || dy >= s.h as i32 {
                continue;
            }
            let (y0s, y1s, wy) = if identity {
                (syi as u32, syi as u32, 0u32)
            } else {
                let fy_fp = (((syi * 2 + 1) as i64 * (ch as i64) * 128 / (outh as i64)) - 128) as i32;
                let y0s = fy_fp.div_euclid(256).clamp(0, ch - 1) as u32;
                let y1s = (fy_fp.div_euclid(256) + 1).clamp(0, ch - 1) as u32;
                (y0s, y1s, fy_fp.rem_euclid(256) as u32)
            };
            for sxi in 0..outw {
                let dx = x + sxi;
                if dx < 0 || dx >= s.w as i32 {
                    continue;
                }
                if s.clip_on != 0 && (dx < s.cx || dy < s.cy || dx >= s.cx + s.cw || dy >= s.cy + s.ch) {
                    continue;
                }
                if radius > 0 && !in_round(sxi, syi, outw, outh, radius) {
                    continue;
                }
                let (x0s, x1s, wx) = if identity {
                    (sxi as u32, sxi as u32, 0u32)
                } else {
                    let fx_fp = (((sxi * 2 + 1) as i64 * (cw as i64) * 128 / (outw as i64)) - 128) as i32;
                    let x0s = fx_fp.div_euclid(256).clamp(0, cw - 1) as u32;
                    let x1s = (fx_fp.div_euclid(256) + 1).clamp(0, cw - 1) as u32;
                    (x0s, x1s, fx_fp.rem_euclid(256) as u32)
                };
                let o00 = (y0s * cw as u32 + x0s) * 4;
                let o10 = (y0s * cw as u32 + x1s) * 4;
                let o01 = (y1s * cw as u32 + x0s) * 4;
                let o11 = (y1s * cw as u32 + x1s) * 4;
                let w00 = (256 - wx) * (256 - wy);
                let w10 = wx * (256 - wy);
                let w01 = (256 - wx) * wy;
                let w11 = wx * wy;
                let ga = |o: u32| rgba.add(o as usize + 3).read() as u32;
                let a00 = ga(o00);
                let a10 = ga(o10);
                let a01 = ga(o01);
                let a11 = ga(o11);
                let a = (a00 * w00 + a10 * w10 + a01 * w01 + a11 * w11) >> 16;
                if a == 0 {
                    continue;
                }
                let gc = |o: u32, c: usize| rgba.add(o as usize + c).read() as u32;
                // premultiplica por alpha antes de interpolar (evita halo de borda)
                let r = ((gc(o00, 0) * a00 * w00 + gc(o10, 0) * a10 * w10 + gc(o01, 0) * a01 * w01 + gc(o11, 0) * a11 * w11) / 255) >> 16;
                let g = ((gc(o00, 1) * a00 * w00 + gc(o10, 1) * a10 * w10 + gc(o01, 1) * a01 * w01 + gc(o11, 1) * a11 * w11) / 255) >> 16;
                let b = ((gc(o00, 2) * a00 * w00 + gc(o10, 2) * a10 * w10 + gc(o01, 2) * a01 * w01 + gc(o11, 2) * a11 * w11) / 255) >> 16;
                let r = r.min(a);
                let g = g.min(a);
                let b = b.min(a);
                if a >= 255 {
                    px(s, dx, dy, (r << 16) | (g << 8) | b);
                } else {
                    let dst = px_get(s, dx, dy);
                    let dr = (dst >> 16) & 0xFF;
                    let dg = (dst >> 8) & 0xFF;
                    let db = dst & 0xFF;
                    let ia = 255 - a;
                    // src premultiplicado: out = src_premul + dst*(1-a)
                    let nr = (r + (dr * ia) / 255).min(255);
                    let ng = (g + (dg * ia) / 255).min(255);
                    let nb = (b + (db * ia) / 255).min(255);
                    px(s, dx, dy, (nr << 16) | (ng << 8) | nb);
                }
            }
        }
        0
    }
}
