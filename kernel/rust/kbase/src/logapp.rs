//! App de log embutida no kernel (porta de logapp.c): desenha o
//! buffer de bootlog (RAM) via IronGFX, sem tocar disco.

use crate::serial;

extern "C" {
    fn irongfx_set_clip(x: u32, y: u32, w: u32, h: u32);
    fn irongfx_reset_clip();
    fn irongfx_fill_rect(x: u32, y: u32, w: u32, h: u32, rgb: u32);
    fn irongfx_draw_string(x: u32, y: u32, s: *const u8, fg: u32, bg: u32);
}

#[no_mangle]
pub extern "C" fn log_app_render(x: u32, y: u32, w: u32, h: u32) {
    if w < 16 || h < 16 {
        return;
    }
    unsafe {
        irongfx_set_clip(x, y, w, h);
        irongfx_fill_rect(x, y, w, h, 0x0010_1828);
    }
    let data = serial::serial_bootlog_data();
    let len = serial::serial_bootlog_size() as usize;
    let mut maxlines = (h / 16) as usize;
    if maxlines == 0 {
        maxlines = 1;
    }
    let maxc = ((w - 8) / 8) as usize;
    if maxc == 0 {
        unsafe { irongfx_reset_clip() };
        return;
    }
    let mut total_lines = 1usize;
    for i in 0..len {
        if unsafe { data.add(i).read() } == b'\n' {
            total_lines += 1;
        }
    }
    let skip = if total_lines > maxlines {
        total_lines - maxlines
    } else {
        0
    };
    let mut off = 0usize;
    let mut line = 0usize;
    while off < len && line < skip {
        if unsafe { data.add(off).read() } == b'\n' {
            line += 1;
        }
        off += 1;
    }
    let mut cy = y + 4;
    while off <= len && cy + 16 <= y + h {
        let mut buf = [0u8; 256];
        let mut bi = 0usize;
        while off < len && unsafe { data.add(off).read() } != b'\n' && bi < 255 {
            buf[bi] = unsafe { data.add(off).read() };
            bi += 1;
            off += 1;
        }
        if off < len && unsafe { data.add(off).read() } == b'\n' {
            off += 1;
        }
        buf[bi] = 0;
        if bi > maxc {
            buf[maxc] = 0;
            bi = maxc;
        }
        if bi > 0 && buf[bi - 1] == b'\r' {
            buf[bi - 1] = 0;
        }
        unsafe {
            irongfx_draw_string(x + 4, cy, buf.as_ptr(), 0x00CC_FFCC, 0x0010_1828);
        }
        cy += 16;
    }
    unsafe { irongfx_reset_clip() };
}

#[no_mangle]
pub extern "C" fn log_app_register() {
    // Apps são descobertos pelo compositor via /aplicativos.
}
