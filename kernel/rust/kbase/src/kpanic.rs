//! klog/panic do kernel (porta de panic.c): serial + console fb
//! + fallback VGA texto 0xB8000 para diagnóstico bem cedo.
//! O caminho de panic é um bugcheck estruturado estilo NT (bugcheck(),
//! abaixo): serial nolock + tela VGA, sem heap/locks; console/fb só
//! participam dos klog normais, nunca do bugcheck.

use crate::console;
use crate::serial;
use core::arch::asm;

static mut VGA_ROW: u32 = 0;
static mut VGA_COL: u32 = 0;

unsafe fn vga_putc(c: u8) {
    if c == b'\n' {
        VGA_COL = 0;
        VGA_ROW += 1;
        if VGA_ROW >= 25 {
            VGA_ROW = 0;
        }
        return;
    }
    let vga = 0xB8000 as *mut u16;
    let idx = (VGA_ROW * 80 + VGA_COL) as usize;
    vga.add(idx).write_volatile((c as u16) | (0x0Fu16 << 8));
    VGA_COL += 1;
    if VGA_COL >= 80 {
        VGA_COL = 0;
        VGA_ROW += 1;
        if VGA_ROW >= 25 {
            VGA_ROW = 0;
        }
    }
}

fn klog_level(lvl: *const u8, msg: *const u8) {
    serial::swrite(lvl);
    serial::swrite(b" \0".as_ptr());
    serial::swrite(msg);
    serial::swrite(b"\n\0".as_ptr());
    console::write_cstr(lvl);
    console::write_cstr(b" \0".as_ptr());
    console::write_cstr(msg);
    console::write_cstr(b"\n\0".as_ptr());
    unsafe {
        let mut p = lvl;
        loop {
            let c = p.read();
            if c == 0 {
                break;
            }
            vga_putc(c);
            p = p.add(1);
        }
        vga_putc(b' ');
        let mut p = msg;
        loop {
            let c = p.read();
            if c == 0 {
                break;
            }
            vga_putc(c);
            p = p.add(1);
        }
        vga_putc(b'\n');
    }
}

#[no_mangle]
pub extern "C" fn klog(msg: *const u8) {
    klog_level(b"[KLOG]\0".as_ptr(), msg);
}

#[no_mangle]
pub extern "C" fn klog_info(msg: *const u8) {
    klog_level(b"[INFO]\0".as_ptr(), msg);
}

#[no_mangle]
pub extern "C" fn klog_warn(msg: *const u8) {
    klog_level(b"[WARN]\0".as_ptr(), msg);
}

#[no_mangle]
pub extern "C" fn klog_err(msg: *const u8) {
    klog_level(b"[ERR ]\0".as_ptr(), msg);
}

fn halt_forever() -> ! {
    loop {
        unsafe { asm!("cli; hlt", options(nostack)) };
    }
}

// ===== Bugcheck estruturado estilo NT (ticket PANIC-NT1) =====
//
// Códigos de parada nomeados (valores ESTÁVEIS: não reutilizar/renumerar;
// novos códigos só no fim da lista):
//   0x00000001  BUGCHECK_PANIC       — panic() genérico do kernel (chamadores C/Rust)
//   0x00000002  BUGCHECK_ASSERT      — panic_assert() / kassert()
//   0x00000003  BUGCHECK_RUST_PANIC  — #[panic_handler] do core (lib.rs)
// Fase 2 (bugchecks de exceção):
//   0x00000100  BUGCHECK_UD_KERNEL   — #UD (int 6) em contexto de kernel (cs=0x08)
//   0x00000101  BUGCHECK_KERNEL_EXC  — outras exceções de kernel no handler central
// Reservados: 0x00000102..=0x000001FF.
pub const BUGCHECK_PANIC: u32 = 0x0000_0001;
pub const BUGCHECK_ASSERT: u32 = 0x0000_0002;
pub const BUGCHECK_RUST_PANIC: u32 = 0x0000_0003;
pub const BUGCHECK_UD_KERNEL: u32 = 0x0000_0100;
pub const BUGCHECK_KERNEL_EXC: u32 = 0x0000_0101;

fn stop_name(stop: u32) -> *const u8 {
    match stop {
        BUGCHECK_PANIC => b"BUGCHECK_PANIC\0".as_ptr(),
        BUGCHECK_ASSERT => b"BUGCHECK_ASSERT\0".as_ptr(),
        BUGCHECK_RUST_PANIC => b"BUGCHECK_RUST_PANIC\0".as_ptr(),
        BUGCHECK_UD_KERNEL => b"BUGCHECK_UD_KERNEL\0".as_ptr(),
        BUGCHECK_KERNEL_EXC => b"BUGCHECK_KERNEL_EXC\0".as_ptr(),
        _ => b"UNKNOWN\0".as_ptr(),
    }
}

/// Construtor de linha em buffer de stack (160 bytes), sem heap/alloc.
/// Invariante: `buf[len] == 0`, então `as_ptr()` é sempre uma C-string válida.
/// Usado EXCLUSIVAMENTE no caminho de bugcheck (IRQs off, sem locks).
pub(crate) struct LineBuf {
    buf: [u8; 160],
    len: usize,
}

impl LineBuf {
    pub(crate) const fn new() -> Self {
        LineBuf {
            buf: [0; 160],
            len: 0,
        }
    }

    pub(crate) fn push(&mut self, c: u8) {
        if self.len + 1 < self.buf.len() {
            self.buf[self.len] = c;
            self.len += 1;
            self.buf[self.len] = 0;
        }
    }

    /// Copia bytes de um `&str` NÃO terminado em NUL (location/message do core).
    pub(crate) fn push_bytes(&mut self, s: &[u8]) {
        for &c in s {
            self.push(c);
        }
    }

    /// Copia uma C-string (lê até o NUL — só usar com ponteiros NUL-terminados).
    pub(crate) fn push_cstr(&mut self, s: *const u8) {
        let mut p = s;
        loop {
            let c = unsafe { p.read() };
            if c == 0 {
                break;
            }
            self.push(c);
            p = unsafe { p.add(1) };
        }
    }

    /// Hex fixo: `0x` + `digits` dígitos (estilo NT: params 16, stop 8).
    pub(crate) fn push_hex_fixed(&mut self, v: u64, digits: u32) {
        const HEX: &[u8; 16] = b"0123456789ABCDEF";
        self.push(b'0');
        self.push(b'x');
        for i in (0..digits).rev() {
            self.push(HEX[((v >> (i * 4)) & 0xF) as usize]);
        }
    }

    pub(crate) fn push_dec(&mut self, v: u64) {
        if v == 0 {
            self.push(b'0');
            return;
        }
        let mut digits = [0u8; 20];
        let mut n = 0usize;
        let mut x = v;
        while x > 0 {
            digits[n] = b'0' + (x % 10) as u8;
            n += 1;
            x /= 10;
        }
        while n > 0 {
            n -= 1;
            self.push(digits[n]);
        }
    }

    pub(crate) fn bytes(&self) -> &[u8] {
        &self.buf[..self.len]
    }

    pub(crate) fn as_ptr(&self) -> *const u8 {
        self.buf.as_ptr()
    }
}

/// Serial nolock de uma LineBuf (write_char tem poll curto, sem lock).
fn serial_line(lb: &LineBuf) {
    for &c in lb.bytes() {
        if c == b'\n' {
            serial::write_char(b'\r');
        }
        serial::write_char(c);
    }
    serial::write_char(b'\r');
    serial::write_char(b'\n');
}

// VGA texto direto (0xB8000), posição explícita — não toca em VGA_ROW/VGA_COL
// (cursor do klog) nem depende de console/fb. Sem locks: só a CPU que
// bugcheckou escreve.
const VGA_ATTR: u8 = 0x1F; // branco sobre azul, estilo tela de parada

unsafe fn vga_cell(idx: usize, c: u8, attr: u8) {
    let vga = 0xB8000 as *mut u16;
    vga.add(idx).write_volatile((c as u16) | ((attr as u16) << 8));
}

fn vga_clear(attr: u8) {
    for i in 0..80 * 25 {
        unsafe { vga_cell(i, b' ', attr) };
    }
}

fn vga_write_slice(row: usize, col: usize, s: &[u8], attr: u8) {
    let mut c = col;
    for &b in s {
        if c >= 80 {
            break;
        }
        unsafe { vga_cell(row * 80 + c, b, attr) };
        c += 1;
    }
}

/// Entrada única de bugcheck estilo NT.
///
/// ABI final (C-ABI, `extern "C"`):
///   `void bugcheck(uint32_t stop, uintptr_t p1, uintptr_t p2,
///                  uintptr_t p3, uintptr_t p4, const char *msg)`
///   - `stop`: stop code nomeado (constantes acima).
///   - `p1..p4`: parâmetros dependentes do stop code (0 se não se aplicar).
///   - `msg`: C-string NUL-terminada ou NULL.
/// Restrições respeitadas: sem heap/kmalloc, sem locks de console, sem fb —
/// apenas serial nolock (0x3F8), VGA texto (0xB8000) e registradores.
/// Não retorna: termina em `cli; hlt` forever (sem reboot automático).
#[no_mangle]
pub extern "C" fn bugcheck(
    stop: u32,
    p1: usize,
    p2: usize,
    p3: usize,
    p4: usize,
    msg: *const u8,
) -> ! {
    // ----- Saída serial (helpers nolock) -----
    serial::write_nolock_cstr(b"\n\0".as_ptr());

    let mut title = LineBuf::new();
    title.push_cstr(b"*** TRIXIEOS BUGCHECK ***\0".as_ptr());
    serial_line(&title);

    let mut stopline = LineBuf::new();
    stopline.push_cstr(b"STOP: \0".as_ptr());
    stopline.push_hex_fixed(stop as u64, 8);
    stopline.push_cstr(b" (\0".as_ptr());
    stopline.push_cstr(stop_name(stop));
    stopline.push_cstr(b")\0".as_ptr());
    serial_line(&stopline);

    let mut params_a = LineBuf::new();
    params_a.push_cstr(b"p1=\0".as_ptr());
    params_a.push_hex_fixed(p1 as u64, 16);
    params_a.push_cstr(b" p2=\0".as_ptr());
    params_a.push_hex_fixed(p2 as u64, 16);
    serial_line(&params_a);

    let mut params_b = LineBuf::new();
    params_b.push_cstr(b"p3=\0".as_ptr());
    params_b.push_hex_fixed(p3 as u64, 16);
    params_b.push_cstr(b" p4=\0".as_ptr());
    params_b.push_hex_fixed(p4 as u64, 16);
    serial_line(&params_b);

    let mut msgline = LineBuf::new();
    msgline.push_cstr(b"MSG: \0".as_ptr());
    if !msg.is_null() {
        msgline.push_cstr(msg);
    }
    serial_line(&msgline);

    let mut halted = LineBuf::new();
    halted.push_cstr(b"*** HALTED (sistema parado; sem reboot automatico) ***\0".as_ptr());
    serial_line(&halted);

    // ----- Saída VGA texto (tela simples e legível) -----
    vga_clear(VGA_ATTR);
    let tlen = title.bytes().len();
    vga_write_slice(0, 40 - (tlen / 2), title.bytes(), VGA_ATTR);
    vga_write_slice(2, 2, b"O TRIXIEOS encontrou um erro fatal e foi parado.", VGA_ATTR);
    vga_write_slice(4, 2, stopline.bytes(), VGA_ATTR);
    vga_write_slice(5, 2, params_a.bytes(), VGA_ATTR);
    vga_write_slice(6, 2, params_b.bytes(), VGA_ATTR);
    vga_write_slice(8, 2, msgline.bytes(), VGA_ATTR);
    vga_write_slice(23, 2, halted.bytes(), VGA_ATTR);

    halt_forever();
}

#[no_mangle]
pub extern "C" fn panic(msg: *const u8) -> ! {
    bugcheck(BUGCHECK_PANIC, 0, 0, 0, 0, msg);
}

#[no_mangle]
pub extern "C" fn panic_assert(expr: *const u8, file: *const u8, line: i32) -> ! {
    // msg legível = "ASSERT: <expr> at <file>:<line>"; params carregam os
    // ponteiros brutos (p1=expr, p2=file) e a linha (p3) para pós-mortem.
    let mut detail = LineBuf::new();
    detail.push_cstr(b"ASSERT: \0".as_ptr());
    detail.push_cstr(expr);
    detail.push_cstr(b" at \0".as_ptr());
    detail.push_cstr(file);
    detail.push(b':');
    detail.push_dec(line as u64);
    bugcheck(
        BUGCHECK_ASSERT,
        expr as usize,
        file as usize,
        line as usize,
        0,
        detail.as_ptr(),
    );
}
