//! Console de framebuffer legado (porta de console.c): texto
//! 8x16 direto no GOP fb, usado no boot cedo e pelo panic.

use crate::font8x16::font8x16;
use crate::spinlock;

static mut FB: *mut u8 = core::ptr::null_mut();
static mut FB_W: u32 = 0;
static mut FB_H: u32 = 0;
static mut FB_PITCH: u32 = 0;
static mut FB_BPP: u8 = 0;
static mut RP: u8 = 0;
static mut RS: u8 = 0;
static mut GP: u8 = 0;
static mut GS: u8 = 0;
static mut BP: u8 = 0;
static mut BS: u8 = 0;
static mut CUR_X: u32 = 0;
static mut CUR_Y: u32 = 0;
static mut FG: u32 = 0x00FF_FFFF;
static mut BG: u32 = 0x0010_1828;
static mut CONSOLE_LOCK: u32 = 0;

unsafe fn pack(rgb: u32) -> u32 {
    let r = (rgb >> 16) & 0xFF;
    let gc = (rgb >> 8) & 0xFF;
    let b = rgb & 0xFF;
    let rm = ((1u32 << RS) - 1) as u32;
    let gm = ((1u32 << GS) - 1) as u32;
    let bm = ((1u32 << BS) - 1) as u32;
    ((r * rm / 255) << RP) | ((gc * gm / 255) << GP) | ((b * bm / 255) << BP)
}

unsafe fn write_px(p: *mut u8, packed: u32) {
    if FB_BPP == 24 {
        p.write(packed as u8);
        p.add(1).write((packed >> 8) as u8);
        p.add(2).write((packed >> 16) as u8);
    } else {
        (p as *mut u32).write(packed);
    }
}

unsafe fn draw_char_at(cx: u32, cy: u32, c: u8, fgc: u32, bgc: u32) {
    let uc = if c < 32 || c > 127 { b'?' } else { c };
    let glyph = &font8x16[uc as usize];
    let pfg = pack(fgc);
    let pbg = pack(bgc);
    let bppb = (FB_BPP / 8) as u32;
    for row in 0..16u32 {
        let bits = glyph[row as usize];
        let line = FB.add(((cy + row) as usize) * FB_PITCH as usize + (cx * bppb) as usize);
        for col in 0..8u32 {
            let colr = if bits & (0x80u8 >> col) != 0 { pfg } else { pbg };
            write_px(line.add((col * bppb) as usize), colr);
        }
    }
}

unsafe fn scroll() {
    let line_bytes = (16 * FB_PITCH) as usize;
    let fg = FG;
    let bg = BG;
    let _ = fg;
    crate::kstring::memmove(FB, FB.add(line_bytes), ((FB_H - 16) * FB_PITCH) as usize);
    let pbg = pack(bg);
    let bppb = (FB_BPP / 8) as u32;
    for y in (FB_H - 16)..FB_H {
        let row = FB.add((y * FB_PITCH) as usize);
        for x in 0..FB_W {
            write_px(row.add((x * bppb) as usize), pbg);
        }
    }
    if CUR_Y >= 16 {
        CUR_Y -= 16;
    }
}

#[no_mangle]
pub extern "C" fn console_init(
    addr: *mut u32,
    w: u32,
    h: u32,
    pitch: u32,
    bpp: u8,
    rpos: u8,
    rsz: u8,
    gpos: u8,
    gsz: u8,
    bpos: u8,
    bsz: u8,
) {
    unsafe {
        FB = addr as *mut u8;
        FB_W = w;
        FB_H = h;
        FB_PITCH = pitch;
        FB_BPP = bpp;
        RP = rpos;
        RS = rsz;
        GP = gpos;
        GS = gsz;
        BP = bpos;
        BS = bsz;
        CUR_X = 0;
        CUR_Y = 0;
    }
    spinlock::spinlock_init(core::ptr::addr_of_mut!(CONSOLE_LOCK));
}

#[no_mangle]
pub extern "C" fn console_set_color(f: u32, b: u32) {
    let fl = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(CONSOLE_LOCK));
    unsafe {
        FG = f;
        BG = b;
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(CONSOLE_LOCK), fl);
}

pub(crate) fn putc(c: u8) {
    unsafe {
        if FB.is_null() {
            return;
        }
        let fl = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(CONSOLE_LOCK));
        if c == b'\n' {
            CUR_X = 0;
            CUR_Y += 16;
        } else if c == 0x08 {
            if CUR_X >= 8 {
                CUR_X -= 8;
                draw_char_at(CUR_X, CUR_Y, b' ', FG, BG);
            }
        } else {
            draw_char_at(CUR_X, CUR_Y, c, FG, BG);
            CUR_X += 8;
            if CUR_X + 8 > FB_W {
                CUR_X = 0;
                CUR_Y += 16;
            }
        }
        while CUR_Y + 16 > FB_H {
            scroll();
        }
        spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(CONSOLE_LOCK), fl);
    }
}

#[no_mangle]
pub extern "C" fn console_putc(c: u8) {
    putc(c);
}

pub(crate) fn write_cstr(s: *const u8) {
    let mut p = s;
    loop {
        let c = unsafe { p.read() };
        if c == 0 {
            break;
        }
        putc(c);
        p = unsafe { p.add(1) };
    }
}

#[no_mangle]
pub extern "C" fn console_write(s: *const u8) {
    write_cstr(s);
}
