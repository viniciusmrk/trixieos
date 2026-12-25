//! Logica pura do servidor grafico (migracao Rust em estagios):
//! hit-tests, clamps e geometria de dock/menu/janelas, rects de
//! damage (janela/arrastar/hover), cantos arredondados, relogio,
//! formato de drives e parse de manifest.txpk — decisoes sem
//! I/O, sem estado. O loop principal, syscalls e desenho seguem
//! no TXServer (txserver, ex-servidor-grafico.c), que chama estas
//! primitivas; sem a
//! crate, o build cai para o C identico.
#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

const SLOT_W: i32 = 60;
const DOCK_H: i32 = 64;
const TOPBAR_H: i32 = 24;

/// "HH:MM\0" em out[0..6] (mesmo formato do fmt_clock C).
#[no_mangle]
pub extern "C" fn rs_srv_fmt_clock(sec: u32, out: *mut u8) {
    if out.is_null() {
        return;
    }
    let hh = (sec / 3600) % 24;
    let mm = (sec / 60) % 60;
    let b = |d: u32| b'0' + (d as u8);
    unsafe {
        out.add(0).write(b(hh / 10));
        out.add(1).write(b(hh % 10));
        out.add(2).write(b':');
        out.add(3).write(b(mm / 10));
        out.add(4).write(b(mm % 10));
        out.add(5).write(0);
    }
}

/// Zona de hit-test da janela (mesma ordem do C):
/// 1=fechar, 2=minimizar, 3=maximizar, 4=dentro, 5=titulo(arrastar), 0=fora.
#[no_mangle]
pub extern "C" fn rs_srv_title_hit(mx: i32, my: i32, wx: i32, wy: i32, ww: i32, wh: i32) -> i32 {
    let in_y_btn = my >= wy + 8 && my < wy + 24;
    if in_y_btn && mx >= wx + 10 && mx < wx + 24 {
        return 1;
    }
    if in_y_btn && mx >= wx + 28 && mx < wx + 42 {
        return 2;
    }
    if in_y_btn && mx >= wx + 46 && mx < wx + 60 {
        return 3;
    }
    if mx >= wx && mx < wx + ww && my >= wy && my < wy + wh {
        if my >= wy && my < wy + 34 && mx >= wx + 64 {
            return 5;
        }
        return 4;
    }
    0
}

/// Hit-test dos botoes da barra de titulo.
/// Retorna: 0=fechar, 1=minimizar, 2=maximizar, -1=fora dos botoes.
/// A area de cada boto: 14x14, y em [wy+8, wy+24),
/// x em [wx+10, wx+24) / [wx+28, wx+42) / [wx+46, wx+60).
#[no_mangle]
pub extern "C" fn rs_srv_btn_hit(mx: i32, my: i32, wx: i32, wy: i32) -> i32 {
    if my < wy + 8 || my >= wy + 24 {
        return -1;
    }
    if mx >= wx + 10 && mx < wx + 24 { return 0; }
    if mx >= wx + 28 && mx < wx + 42 { return 1; }
    if mx >= wx + 46 && mx < wx + 60 { return 2; }
    -1
}

/// Zona de hit-test para REDIMENSIONAR a janela por borda/canto.
/// Retorna: 10=topo, 11=base, 12=esquerda, 13=direita,
/// 14=topo-esquerdo, 15=topo-direito, 16=base-esquerdo, 17=base-direito,
/// 0=fora ou area de movimento normal (interior/titulo).
/// `g` = largura da margem sensível em px (padrao 6).
#[no_mangle]
pub extern "C" fn rs_srv_border_hit(
    mx: i32, my: i32, wx: i32, wy: i32, ww: i32, wh: i32, g: i32,
) -> i32 {
    let g = if g < 2 { 2 } else { g };
    let top = my >= wy && my < wy + g;
    let bot = my >= wy + wh - g && my < wy + wh;
    let lef = mx >= wx && mx < wx + g;
    let rig = mx >= wx + ww - g && mx < wx + ww;
    let hor = mx >= wx && mx < wx + ww;
    let ver = my >= wy && my < wy + wh;

    if top && lef { return 14; }
    if top && rig { return 15; }
    if bot && lef { return 16; }
    if bot && rig { return 17; }
    if top && hor { return 10; }
    if bot && hor { return 11; }
    if lef && ver { return 12; }
    if rig && ver { return 13; }
    0
}

/// Rect de SNAP ao arrastar a janela para uma borda da tela.
/// Retorna 1 se houve snap, escreve {x,y,w,h} em out.
///   side: 1=esquerda (metade), 2=direita (metade),
///         3=topo (maximizar sem a dock).
#[no_mangle]
pub unsafe extern "C" fn rs_srv_snap_rect(
    _mx: i32, _my: i32, _ww: i32, _wh: i32,
    screen_w: i32, screen_h: i32, _dock_y: i32, dock_h: i32,
    side: i32, out: *mut i32,
) -> i32 {
    if out.is_null() {
        return 0;
    }
    unsafe {
        match side {
            1 => {
                out.write(0);
                out.add(1).write(0);
                out.add(2).write(screen_w / 2);
                out.add(3).write(screen_h);
            }
            2 => {
                out.write(screen_w / 2);
                out.add(1).write(0);
                out.add(2).write(screen_w - screen_w / 2);
                out.add(3).write(screen_h);
            }
            3 => {
                out.write(8);
                out.add(1).write(0);
                out.add(2).write(screen_w - 16);
                let mut h = screen_h - dock_h - 12;
                if h < 220 { h = screen_h - 8; }
                out.add(3).write(h);
            }
            _ => return 0,
        }
        1
    }
}

/// Espelho do WinInfo do servidor (mesmo layout C) para uso em
/// funcoes puras deste modulo.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct WinInfo {
    pub tid: i32,
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub wx: i32,
    pub wy: i32,
    pub ww: i32,
    pub wh: i32,
    pub title: [u8; 48],
    pub minimized: i32,
    pub dirty: i32,
    pub maximized: i32,
    pub rx: i32,
    pub ry: i32,
    pub rw: i32,
    pub rh: i32,
}

/// Proximo indice para Alt-Tab entre janelas nao-minimizadas.
/// `wins` e' o array de WinInfo (tamanho `nwin`), `cur` e' o tid atual
/// (ou 0 para comecar na primeira). Retorna o tid da proxima janela
/// ou 0 se nao houver.
#[no_mangle]
pub extern "C" fn rs_srv_alt_tab_next(
    wins: *const WinInfo, nwin: i32, cur: i32,
) -> i32 {
    if nwin <= 0 || wins.is_null() {
        return 0;
    }
    unsafe {
        let slice = core::slice::from_raw_parts(wins, nwin as usize);
        let mut candidates: [i32; 16] = [0; 16];
        let mut nc = 0usize;
        for w in slice.iter() {
            if w.minimized == 0 && nc < 16 {
                candidates[nc] = w.tid;
                nc += 1;
            }
        }
        if nc == 0 {
            return 0;
        }
        if cur == 0 {
            return candidates[0];
        }
        let mut pos: usize = 0;
        while pos < nc && candidates[pos] != cur {
            pos += 1;
        }
        if pos == nc {
            return candidates[0];
        }
        candidates[(pos + 1) % nc]
    }
}

/// Slot da dock sob o mouse, ou -1 (clique e hover usam o mesmo teste).
#[no_mangle]
pub extern "C" fn rs_srv_dock_slot(mx: i32, my: i32, dock_x: i32, dock_y: i32, n: i32) -> i32 {
    if n <= 0 {
        return -1;
    }
    for i in 0..n {
        let sx = dock_x + 6 + i * SLOT_W;
        if mx >= sx && mx < sx + SLOT_W && my >= dock_y && my < dock_y + DOCK_H {
            return i;
        }
    }
    -1
}

/// Clamp da posicao arrastada (mesma regra do C: x em [0,W-ww],
/// y em [TOPBAR_H, H-wh]).
#[no_mangle]
pub unsafe extern "C" fn rs_srv_drag_clamp(
    mx: i32,
    my: i32,
    drag_dx: i32,
    drag_dy: i32,
    ww: i32,
    wh: i32,
    screen_w: i32,
    screen_h: i32,
    nwx: *mut i32,
    nwy: *mut i32,
) {
    let mut x = mx - drag_dx;
    let mut y = my - drag_dy;
    if x < 0 {
        x = 0;
    }
    if y < TOPBAR_H {
        y = TOPBAR_H;
    }
    if x > screen_w - ww {
        x = screen_w - ww;
    }
    if y > screen_h - wh {
        y = screen_h - wh;
    }
    unsafe {
        if !nwx.is_null() {
            nwx.write(x);
        }
        if !nwy.is_null() {
            nwy.write(y);
        }
    }
}

/// Um passo da assinatura de drives (nome + setores), como no C:
/// sig = sig*31 + c (chars do nome) ; sig = sig*31 + (u32)sectors.
///
/// # Safety
/// `name` deve apontar 16 bytes legiveis (array name[16] do blk_info).
#[no_mangle]
pub unsafe extern "C" fn rs_srv_drv_sig_one(sig: u32, name: *const u8, sectors: u64) -> u32 {
    let mut s = sig;
    if !name.is_null() {
        unsafe {
            for j in 0..16 {
                let c = name.add(j).read();
                if c == 0 {
                    break;
                }
                s = s.wrapping_mul(31).wrapping_add(c as u32);
            }
        }
    }
    s.wrapping_mul(31).wrapping_add(sectors as u32)
}

fn put_u64(out: *mut u8, mut v: u64) -> usize {
    let mut t = [0u8; 24];
    let mut k = 0usize;
    if v == 0 {
        unsafe { out.write(b'0') };
        return 1;
    }
    while v > 0 {
        t[k] = b'0' + (v % 10) as u8;
        k += 1;
        v /= 10;
    }
    let mut m = 0usize;
    while k > 0 {
        k -= 1;
        unsafe { out.add(m).write(t[k]) };
        m += 1;
    }
    m
}

// ---------------- estagio 2: geometria e parsing puros ----------------

/// Raiz quadrada inteira (mesmo loop do C; quadrado em i64 —
/// identico para entradas saneaveis, sem overflow).
#[no_mangle]
pub extern "C" fn rs_srv_isqrt(v: i32) -> i32 {
    let mut r: i64 = 0;
    while (r + 1) * (r + 1) <= v as i64 {
        r += 1;
    }
    r as i32
}

/// Clamp do raio de canto arredondado (fill_rounded do C):
/// r = min(r, w/2, h/2), sem clamp inferior.
#[no_mangle]
pub extern "C" fn rs_srv_rounded_clamp(r: i32, w: i32, h: i32) -> i32 {
    let mut r = r;
    if r > w / 2 {
        r = w / 2;
    }
    if r > h / 2 {
        r = h / 2;
    }
    r
}

/// Inset horizontal da linha `row` de um canto arredondado
/// (fill_rounded do C): r - isqrt(r*r - (r-row)^2).
#[no_mangle]
pub extern "C" fn rs_srv_rounded_inset(r: i32, row: i32) -> i32 {
    let dy = (r - row) as i64;
    let v = (r as i64) * (r as i64) - dy * dy;
    let mut s: i64 = 0;
    while (s + 1) * (s + 1) <= v {
        s += 1;
    }
    r - s as i32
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
fn byte_at(p: *const u8, len: usize, i: usize) -> u8 {
    if i >= len {
        0
    } else {
        unsafe { p.add(i).read() }
    }
}

/// Porta de manifest_get: valor da chave `key` na linha dela
/// ("key=valor\n"), gravado em out[0..outsz]. Sem chave: out vazio.
/// Leituras nunca passam do NUL final (byte_at devolve 0).
///
/// # Safety
/// `buf`/`key` strings C; `out` valido para outsz escritas.
#[no_mangle]
pub unsafe extern "C" fn rs_srv_manifest_get(buf: *const u8, key: *const u8, out: *mut u8, outsz: i32) {
    if buf.is_null() || key.is_null() || out.is_null() || outsz < 1 {
        return;
    }
    out.write(0);
    let blen = cstr_len(buf);
    let klen = cstr_len(key);
    let mut p: usize = 0;
    while byte_at(buf, blen, p) != 0 {
        let mut ok = true;
        for i in 0..klen {
            if byte_at(buf, blen, p + i) != byte_at(key, usize::MAX, i) {
                ok = false;
                break;
            }
        }
        if ok && byte_at(buf, blen, p + klen) == b'=' {
            let v = p + klen + 1;
            let mut i: usize = 0;
            while byte_at(buf, blen, v + i) != 0
                && byte_at(buf, blen, v + i) != b'\n'
                && byte_at(buf, blen, v + i) != b'\r'
                && (i as i32) < outsz - 1
            {
                out.add(i).write(byte_at(buf, blen, v + i));
                i += 1;
            }
            out.add(i).write(0);
            return;
        }
        while byte_at(buf, blen, p) != 0 && byte_at(buf, blen, p) != b'\n' {
            p += 1;
        }
        if byte_at(buf, blen, p) == b'\n' {
            p += 1;
        }
    }
}

/// Clamp do cursor a tela (loop principal do servidor).
#[no_mangle]
pub unsafe extern "C" fn rs_srv_clamp_cursor(mx: i32, my: i32, w: i32, h: i32, ox: *mut i32, oy: *mut i32) {
    let mut x = mx;
    let mut y = my;
    if x < 0 { x = 0; }
    if y < 0 { y = 0; }
    if x >= w { x = w - 1; }
    if y >= h { y = h - 1; }
    unsafe {
        if !ox.is_null() { ox.write(x); }
        if !oy.is_null() { oy.write(y); }
    }
}

/// Geometria da dock: w = n*SLOT_W+12, x centra, y = H-DOCK_H-10.
#[no_mangle]
pub unsafe extern "C" fn rs_srv_dock_geom(w: i32, h: i32, n: i32, ox: *mut i32, oy: *mut i32, ow: *mut i32) {
    let dw = n * SLOT_W + 12;
    unsafe {
        if !ox.is_null() { ox.write((w - dw) / 2); }
        if !oy.is_null() { oy.write(h - DOCK_H - 10); }
        if !ow.is_null() { ow.write(dw); }
    }
}

/// Maximo de apps na dock pela largura (scan_dock): (W-40)/SLOT_W
/// limitado a [1,10].
#[no_mangle]
pub extern "C" fn rs_srv_dock_maxn(w: i32) -> i32 {
    let mut m = (w - 40) / SLOT_W;
    if m > 10 { m = 10; }
    if m < 1 { m = 1; }
    m
}

/// Rect da janela maximizada (duplicado no C): (8, TOPBAR_H+6, W-16,
/// H-(TOPBAR_H+6)-84), com altura minima via fallback.
#[no_mangle]
pub unsafe extern "C" fn rs_srv_maximize_rect(w: i32, h: i32, ox: *mut i32, oy: *mut i32, ow: *mut i32, oh: *mut i32) {
    let mw = w - 16;
    let mut mh = h - (TOPBAR_H + 6) - 84;
    if mh < 220 {
        mh = h - (TOPBAR_H + 6) - 8;
    }
    unsafe {
        if !ox.is_null() { ox.write(8); }
        if !oy.is_null() { oy.write(TOPBAR_H + 6); }
        if !ow.is_null() { ow.write(mw); }
        if !oh.is_null() { oh.write(mh); }
    }
}

/// Item do menu sob o mouse ou -1 (mi = (my-(TOPBAR_H+10))/34,
/// x em [8,228), mi em [0, n+2)).
#[no_mangle]
pub extern "C" fn rs_srv_menu_item(mx: i32, my: i32, n: i32) -> i32 {
    let mi = (my - (TOPBAR_H + 10)) / 34;
    if mx >= 8 && mx < 228 && mi >= 0 && mi < n + 2 {
        mi
    } else {
        -1
    }
}

fn clamp_rect(x0: i32, y0: i32, x1: i32, y1: i32, w: i32, h: i32, out: *mut i32) -> i32 {
    let mut x0 = x0;
    let mut y0 = y0;
    let mut x1 = x1;
    let mut y1 = y1;
    if x0 < 0 { x0 = 0; }
    if y0 < 0 { y0 = 0; }
    if x1 > w { x1 = w; }
    if y1 > h { y1 = h; }
    if x1 > x0 && y1 > y0 {
        unsafe {
            if !out.is_null() {
                out.write(x0);
                out.add(1).write(y0);
                out.add(2).write(x1 - x0);
                out.add(3).write(y1 - y0);
            }
        }
        1
    } else {
        0
    }
}

/// Damage de janela suja: (wx-1, wy-1)..(wx+ww+1, wy+wh+1) clipado.
/// Escreve {x,y,w,h} em out[0..4]; 1 se nao-vazio.
///
/// # Safety
/// `out` valido para 4 escritas de i32.
#[no_mangle]
pub unsafe extern "C" fn rs_srv_win_damage_rect(wx: i32, wy: i32, ww: i32, wh: i32, w: i32, h: i32, out: *mut i32) -> i32 {
    // +30 de margem: cabe a sombra da janela (24px + offset)
    clamp_rect(wx - 31, wy - 31, wx + ww + 31, wy + wh + 31, w, h, out)
}

/// Damage do arrastar: uniao do rect atual (wx-1..) com o anterior
/// (px-1..) quando px>=0, clipado. Mesmo contrato da anterior.
///
/// # Safety
/// `out` valido para 4 escritas de i32.
#[no_mangle]
pub unsafe extern "C" fn rs_srv_drag_damage_rect(
    wx: i32, wy: i32, ww: i32, wh: i32,
    px: i32, py: i32, pw: i32, ph: i32,
    w: i32, h: i32, out: *mut i32,
) -> i32 {
    let mut x0 = wx - 31;
    let mut y0 = wy - 31;
    let mut x1 = wx + ww + 31;
    let mut y1 = wy + wh + 31;
    if px >= 0 {
        if px - 31 < x0 { x0 = px - 31; }
        if py - 31 < y0 { y0 = py - 31; }
        if px + pw + 31 > x1 { x1 = px + pw + 31; }
        if py + ph + 31 > y1 { y1 = py + ph + 31; }
    }
    clamp_rect(x0, y0, x1, y1, w, h, out)
}

/// Damage do anel de hover do slot (56x56 centrado no slot),
/// encolhido as bordas da tela. Slot valido presumido (o C checa).
///
/// # Safety
/// `out` valido para 4 escritas de i32.
#[no_mangle]
pub unsafe extern "C" fn rs_srv_hover_damage_rect(slot: i32, dock_x: i32, dock_y: i32, w: i32, h: i32, out: *mut i32) -> i32 {
    let hsx = dock_x + 6 + slot * SLOT_W;
    let hscx = hsx + SLOT_W / 2;
    let hscy = dock_y + DOCK_H / 2;
    let mut hx = hscx - 28;
    let mut hy = hscy - 28;
    let mut hw = 56;
    let mut hh = 56;
    if hx < 0 { hx = 0; }
    if hy < 0 { hy = 0; }
    if hx + hw > w { hw = w - hx; }
    if hy + hh > h { hh = h - hy; }
    if hw > 0 && hh > 0 {
        unsafe {
            if !out.is_null() {
                out.write(hx);
                out.add(1).write(hy);
                out.add(2).write(hw);
                out.add(3).write(hh);
            }
        }
        1
    } else {
        0
    }
}

/// "N MiB" / "X.Y GiB" em out (contrato do C: buffer >= 24 bytes).
#[no_mangle]
pub unsafe extern "C" fn rs_srv_drv_size_str(sectors: u64, sector_size: u32, out: *mut u8) {
    if out.is_null() {
        return;
    }
    let mb = (sectors.wrapping_mul(sector_size as u64)) >> 20;
    let mut n = 0usize;
    if mb >= 1024 {
        let tenths = (mb * 10) / 1024;
        n += put_u64(unsafe { out.add(n) }, tenths / 10);
        unsafe { out.add(n).write(b'.') };
        n += 1;
        unsafe { out.add(n).write(b'0' + (tenths % 10) as u8) };
        n += 1;
        unsafe {
            out.add(n).write(b' ');
            out.add(n + 1).write(b'G');
            out.add(n + 2).write(b'i');
            out.add(n + 3).write(b'B');
            out.add(n + 4).write(0);
        }
    } else {
        n += put_u64(out, mb);
        unsafe {
            out.add(n).write(b' ');
            out.add(n + 1).write(b'M');
            out.add(n + 2).write(b'i');
            out.add(n + 3).write(b'B');
            out.add(n + 4).write(0);
        }
    }
}
