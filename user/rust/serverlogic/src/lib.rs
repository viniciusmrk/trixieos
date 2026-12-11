//! Logica pura do servidor grafico (estagio 1 da migracao Rust):
//! hit-test de titulo/dock, clamp do arrastar, relogio e formato
//! de drives — decisoes sem I/O, sem estado. O loop principal,
//! syscalls e desenho seguem no C (servidor-grafico.c), que chama
//! estas primitivas; sem a crate, o build cai para o C identico.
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
