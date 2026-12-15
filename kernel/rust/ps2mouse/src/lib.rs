//! Mouse PS/2 em Rust — driver completo (init + IRQ via portas).
//!
//! Porta 1:1 do antigo `kernel/drivers/input/ps2mouse.c`: sync
//! pelo bit3 do byte0, pacote de 3 bytes, overflow (bits 6/7)
//! descarta delta, sign-extension dx/dy (bits 4/5), Y invertido,
//! clamp na tela, sequencia de init do aux (settle + defaults/
//! taxa/resolucao/escala/enable) e log dos primeiros pacotes.
//! Com TRIXIE_RS_PS2, expoe ps2mouse_init/handle_irq/getters;
//! sem a define, o .c original volta.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

static mut READY: i32 = 0;
static mut MX: i32 = 400;
static mut MY: i32 = 300;
static mut MBTN: i32 = 0;
static mut PDX: i32 = 0;
static mut PDY: i32 = 0;
static mut PKT: [u8; 3] = [0; 3];
static mut CYCLE: u8 = 0;
static mut PKT_COUNT: u32 = 0;

#[no_mangle]
pub extern "C" fn rs_ps2_init_state() {
    unsafe {
        READY = 0;
        MX = 400;
        MY = 300;
        MBTN = 0;
        PDX = 0;
        PDY = 0;
        PKT = [0; 3];
        CYCLE = 0;
        PKT_COUNT = 0;
    }
}

#[no_mangle]
pub extern "C" fn rs_ps2_set_ready(v: i32) {
    unsafe { READY = v }
}

/// Alimenta um byte lido da porta 0x60.
/// Retorna: -1 sync (byte descartado no inicio), 0 incompleto,
/// 1 pacote completo valido (delta aplicado), 2 completo com
/// overflow (contado, delta descartado — igual ao C).
#[no_mangle]
pub extern "C" fn rs_ps2_feed(b: u8, scr_w: u32, scr_h: u32) -> i32 {
    unsafe {
        if CYCLE == 0 && (b & 0x08) == 0 {
            return -1;
        }
        PKT[CYCLE as usize] = b;
        CYCLE += 1;
        if CYCLE < 3 {
            return 0;
        }
        CYCLE = 0;
        PKT_COUNT = PKT_COUNT.wrapping_add(1);
        if PKT[0] & 0xC0 != 0 {
            return 2; // overflow X/Y: pacote invalido
        }
        MBTN = (PKT[0] & 0x07) as i32;
        let mut dx = PKT[1] as i32;
        let mut dy = PKT[2] as i32;
        if PKT[0] & 0x10 != 0 {
            dx |= !0xFFi32;
        }
        if PKT[0] & 0x20 != 0 {
            dy |= !0xFFi32;
        }
        PDX = PDX.wrapping_add(dx);
        PDY = PDY.wrapping_sub(dy);
        MX = MX.wrapping_add(dx);
        MY = MY.wrapping_sub(dy); // PS/2 Y e' invertido
        if MX < 0 {
            MX = 0;
        }
        if MY < 0 {
            MY = 0;
        }
        if scr_w != 0 && (MX as u32) >= scr_w {
            MX = scr_w as i32 - 1;
        }
        if scr_h != 0 && (MY as u32) >= scr_h {
            MY = scr_h as i32 - 1;
        }
        1
    }
}

#[no_mangle]
pub extern "C" fn rs_ps2_ready() -> i32 {
    unsafe { READY }
}
#[no_mangle]
pub extern "C" fn rs_ps2_x() -> i32 {
    unsafe { MX }
}
#[no_mangle]
pub extern "C" fn rs_ps2_y() -> i32 {
    unsafe { MY }
}
#[no_mangle]
pub extern "C" fn rs_ps2_btn() -> i32 {
    unsafe { MBTN }
}
#[no_mangle]
pub extern "C" fn rs_ps2_packet_count() -> u32 {
    unsafe { PKT_COUNT }
}

/// Copia os 3 bytes do ultimo pacote (log de evidencia do C).
#[no_mangle]
pub unsafe extern "C" fn rs_ps2_last_pkt(out: *mut u8) {
    if out.is_null() {
        return;
    }
    unsafe {
        for i in 0..3 {
            out.add(i).write(PKT[i]);
        }
    }
}

// ---------------- driver completo (init + IRQ via portas) ----------------

extern "C" {
    fn serial_write(s: *const u8);
    fn serial_write_nolock(s: *const u8);
    fn basicgfx_width() -> u32;
    fn basicgfx_height() -> u32;
    fn input_wake_all();
}

#[inline]
fn inb(port: u16) -> u8 {
    let v: u8;
    unsafe { core::arch::asm!("in al, dx", in("dx") port, out("al") v, options(nomem, nostack)) }
    v
}
#[inline]
fn outb(port: u16, val: u8) {
    unsafe { core::arch::asm!("out dx, al", in("dx") port, in("al") val, options(nomem, nostack)) }
}
fn ps2_wait_write() -> i32 {
    for _ in 0..100000 {
        if inb(0x64) & 2 == 0 {
            return 0;
        }
    }
    -1
}
fn ps2_wait_read() -> i32 {
    for _ in 0..100000 {
        if inb(0x64) & 1 != 0 {
            return 0;
        }
    }
    -1
}
fn ps2_send_cmd(cmd: u8) {
    ps2_wait_write();
    outb(0x64, cmd);
}
fn ps2_send_mouse(cmd: u8) {
    ps2_wait_write();
    outb(0x64, 0xD4);
    ps2_wait_write();
    outb(0x60, cmd);
}

#[no_mangle]
pub extern "C" fn ps2mouse_init() {
    rs_ps2_init_state();
    // enable aux device
    ps2_send_cmd(0xA8);
    // enable IRQ12 in controller config byte
    ps2_send_cmd(0x20);
    if ps2_wait_read() == 0 {
        let mut cfg = inb(0x60);
        cfg |= 2; // enable IRQ12
        cfg &= !(1u8 << 5); // enable aux clock
        ps2_send_cmd(0x60);
        ps2_wait_write();
        outb(0x60, cfg);
    }
    // Touchpads reais sao lentos apos enable: settle + sequencia
    // completa (defaults, taxa 100/s, resolucao 4/mm, escala 1:1,
    // enable por ultimo) — mesma do C.
    for _ in 0..800000 {
        unsafe { core::arch::asm!("pause") };
    }
    const SEQ: [(u8, i32); 5] = [(0xF6, -1), (0xF3, 100), (0xE8, 2), (0xE6, -1), (0xF4, -1)];
    for &(cmd, param) in SEQ.iter() {
        ps2_send_mouse(cmd);
        if ps2_wait_read() == 0 {
            inb(0x60);
        }
        if param >= 0 {
            ps2_wait_write();
            outb(0x60, param as u8);
            if ps2_wait_read() == 0 {
                inb(0x60);
            }
        }
    }
    rs_ps2_set_ready(1);
    unsafe { serial_write(b"[KLOG] PS/2 mouse inicializado\n\0".as_ptr()) };
}

fn p2dec_to(v: i32, out: *mut u8) -> usize {
    let mut t = [0u8; 12];
    let mut j = 0usize;
    let mut x = v;
    let mut n = 0usize;
    if x == 0 {
        unsafe { out.write(b'0') };
        return 1;
    }
    if x < 0 {
        unsafe { out.write(b'-') };
        n += 1;
        x = -x;
    }
    while x > 0 {
        t[j] = b'0' + (x % 10) as u8;
        j += 1;
        x /= 10;
    }
    while j > 0 {
        j -= 1;
        unsafe { out.add(n).write(t[j]) };
        n += 1;
    }
    n
}

#[no_mangle]
pub extern "C" fn ps2mouse_handle_irq() {
    let st = inb(0x64);
    if st & 0x01 == 0 {
        return;
    }
    if st & 0x20 == 0 {
        return; // not from aux (igual ao C: exige o bit AUX)
    }
    let b = inb(0x60);
    let obtn = rs_ps2_btn();
    let r = rs_ps2_feed(b, unsafe { basicgfx_width() }, unsafe { basicgfx_height() });
    if r < 1 {
        return;
    }
    let pc = rs_ps2_packet_count();
    if pc <= 4 {
        let mut line = [0u8; 96];
        let mut n = 0usize;
        let put = |line: &mut [u8; 96], n: &mut usize, s: &[u8]| {
            for &c in s {
                if *n < line.len() - 1 {
                    line[*n] = c;
                    *n += 1;
                }
            }
        };
        put(&mut line, &mut n, b"[KLOG] PS2 mouse pkt ");
        n += p2dec_to(pc as i32, unsafe { line.as_mut_ptr().add(n) });
        put(&mut line, &mut n, b" b0=");
        n += p2dec_to(unsafe { PKT[0] as i32 }, unsafe { line.as_mut_ptr().add(n) });
        put(&mut line, &mut n, b" b1=");
        n += p2dec_to(unsafe { PKT[1] as i32 }, unsafe { line.as_mut_ptr().add(n) });
        put(&mut line, &mut n, b" b2=");
        n += p2dec_to(unsafe { PKT[2] as i32 }, unsafe { line.as_mut_ptr().add(n) });
        put(&mut line, &mut n, b" ready=");
        n += p2dec_to(rs_ps2_ready(), unsafe { line.as_mut_ptr().add(n) });
        put(&mut line, &mut n, b"\n");
        line[n] = 0;
        unsafe { serial_write_nolock(line.as_ptr()) };
    }
    if r == 1 {
        // So acorda com delta pendente ou troca de botao: pacote
        // parado (dx=dy=0, mesmo botao) nao deve girar o servidor.
        let (pdx, pdy, btn) = unsafe { (PDX, PDY, MBTN) };
        if pdx != 0 || pdy != 0 || btn != obtn {
            unsafe { input_wake_all() };
        }
    }
}

#[no_mangle]
pub extern "C" fn ps2mouse_ready() -> i32 {
    rs_ps2_ready()
}
#[no_mangle]
pub extern "C" fn ps2mouse_x() -> i32 {
    rs_ps2_x()
}
#[no_mangle]
pub extern "C" fn ps2mouse_y() -> i32 {
    rs_ps2_y()
}
#[no_mangle]
pub extern "C" fn ps2mouse_btn() -> i32 {
    rs_ps2_btn()
}
#[no_mangle]
pub unsafe extern "C" fn ps2mouse_get_delta(dx: *mut i32, dy: *mut i32) -> i32 {
    rs_ps2_get_delta(dx, dy)
}
#[no_mangle]
pub extern "C" fn ps2mouse_packet_count() -> u32 {
    rs_ps2_packet_count()
}

#[no_mangle]
pub unsafe extern "C" fn rs_ps2_get_delta(dx: *mut i32, dy: *mut i32) -> i32 {
    unsafe {
        let (ox, oy) = (PDX, PDY);
        PDX = 0;
        PDY = 0;
        if !dx.is_null() {
            dx.write(ox);
        }
        if !dy.is_null() {
            dy.write(oy);
        }
        if ox != 0 || oy != 0 {
            1
        } else {
            0
        }
    }
}
