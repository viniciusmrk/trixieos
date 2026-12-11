//! Driver Bochs VGA (QEMU std, PCI 1234:1111) em Rust.
//!
//! Porta 1:1 de `kernel/drivers/video/bochs.c`: DISPI via portas
//! legadas 0x1CE/0x1CF (outw/inw inline asm), habilita IO+MEM no
//! comando PCI, le BAR0 (LFB) e os registradores XRES/YRES/BPP —
//! sem trocar o modo do GOP (present continua CPU-copy p/ LFB).
//! PCI e serial sao servicos do kernel chamados via FFI.

#![no_std]

use core::panic::PanicInfo;

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt") }
    }
}

#[repr(C)]
struct PciDevice {
    bus: u8,
    slot: u8,
    func: u8,
    _pad: u8,
    vendor: u16,
    device: u16,
    class_id: u8,
    subclass: u8,
    progif: u8,
    header_type: u8,
    irq_line: u8,
    irq_pin: u8,
}

extern "C" {
    fn pci_get_device_count() -> i32;
    fn pci_get_device(idx: i32) -> *const PciDevice;
    fn pci_read_config32(bus: u8, slot: u8, func: u8, offset: u8) -> u32;
    fn pci_write_config32(bus: u8, slot: u8, func: u8, offset: u8, val: u32);
    fn serial_write(s: *const u8);
}

const DISPI_INDEX: u16 = 0x01CE;
const DISPI_DATA: u16 = 0x01CF;

static mut B_READY: i32 = 0;
static mut B_LFB: u64 = 0;
static mut B_W: u32 = 0;
static mut B_H: u32 = 0;
static mut B_BPP: u32 = 0;

#[inline]
fn outw(port: u16, val: u16) {
    unsafe { core::arch::asm!("out dx, ax", in("dx") port, in("ax") val, options(nomem, nostack)) }
}
#[inline]
fn inw(port: u16) -> u16 {
    let v: u16;
    unsafe { core::arch::asm!("in ax, dx", in("dx") port, out("ax") v, options(nomem, nostack)) }
    v
}
fn dispi_rd(reg: u16) -> u16 {
    outw(DISPI_INDEX, reg);
    inw(DISPI_DATA)
}

fn out_str(s: &str) {
    // serial_write espera NUL-terminado: poe o zero num buffer de pilha
    let mut buf = [0u8; 96];
    let b = s.as_bytes();
    let n = b.len().min(buf.len() - 1);
    buf[..n].copy_from_slice(&b[..n]);
    unsafe { serial_write(buf.as_ptr()) }
}
fn fmt_hex32(v: u32, out: *mut u8) -> usize {
    // "0x" + 8 hex (mesmo formato do puthex32b do C)
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    unsafe {
        out.write(b'0');
        out.add(1).write(b'x');
        for i in (0..8).rev() {
            out.add(2 + (7 - i)).write(HEX[((v >> (i * 4)) & 0xF) as usize]);
        }
    }
    10
}
fn fmt_dec(v: u32, out: *mut u8) -> usize {
    let mut t = [0u8; 12];
    let mut k = 0usize;
    let mut x = v;
    if x == 0 {
        unsafe { out.write(b'0') };
        return 1;
    }
    while x > 0 {
        t[k] = b'0' + (x % 10) as u8;
        k += 1;
        x /= 10;
    }
    let mut m = 0usize;
    while k > 0 {
        k -= 1;
        unsafe { out.add(m).write(t[k]) };
        m += 1;
    }
    m
}

#[no_mangle]
pub extern "C" fn bochs_gpu_init() {
    unsafe {
        B_READY = 0;
        B_LFB = 0;
        B_W = 0;
        B_H = 0;
        B_BPP = 0;
        let n = pci_get_device_count();
        for i in 0..n {
            let d = pci_get_device(i);
            if d.is_null() {
                continue;
            }
            let dref = &*d;
            if dref.class_id == 0x03 && dref.vendor == 0x1234 && dref.device == 0x1111 {
                let cmd = pci_read_config32(dref.bus, dref.slot, dref.func, 0x04);
                pci_write_config32(dref.bus, dref.slot, dref.func, 0x04, cmd | 0x5u32); // IO + MEM
                let b0 = pci_read_config32(dref.bus, dref.slot, dref.func, 0x10);
                let b1 = pci_read_config32(dref.bus, dref.slot, dref.func, 0x14);
                B_LFB = (b0 & !0xFu32) as u64;
                if (b0 & 0x6) == 0x4 {
                    B_LFB |= (b1 as u64) << 32;
                }
                let id = dispi_rd(0);
                B_W = dispi_rd(1) as u32;
                B_H = dispi_rd(2) as u32;
                B_BPP = dispi_rd(3) as u32;
                // linha de log identica a do C
                let mut line = [0u8; 128];
                let mut p = 0usize;
                let put = |line: &mut [u8; 128], p: &mut usize, s: &[u8]| {
                    for &c in s {
                        if *p < line.len() - 1 {
                            line[*p] = c;
                            *p += 1;
                        }
                    }
                };
                put(&mut line, &mut p, b"[KLOG] BOCHS: GPU virtual QEMU encontrada id=");
                p += fmt_hex32(id as u32, line.as_mut_ptr().add(p));
                put(&mut line, &mut p, b" modo=");
                p += fmt_dec(B_W, line.as_mut_ptr().add(p));
                put(&mut line, &mut p, b"x");
                p += fmt_dec(B_H, line.as_mut_ptr().add(p));
                put(&mut line, &mut p, b"x");
                p += fmt_dec(B_BPP, line.as_mut_ptr().add(p));
                put(&mut line, &mut p, b" lfb=");
                p += fmt_hex32(B_LFB as u32, line.as_mut_ptr().add(p));
                put(&mut line, &mut p, b"\n");
                line[p] = 0;
                serial_write(line.as_ptr());
                if B_LFB == 0 {
                    out_str("[KLOG] BOCHS: BAR0/LFB invalido — ignorando\n");
                    return;
                }
                if (id < 0xB0C0 || id > 0xB0C5) {
                    out_str("[KLOG] BOCHS: DISPI nao respondeu (id inesperado) — ignorando\n");
                    return;
                }
                // Nao troca o modo: GOP ja programou o FB (ver C).
                B_READY = 1;
                out_str("[KLOG] BOCHS: GPU virtual pronta\n");
                return;
            }
        }
        out_str("[KLOG] BOCHS: nenhuma GPU virtual QEMU encontrada\n");
    }
}

#[no_mangle]
pub extern "C" fn bochs_gpu_ready() -> i32 {
    unsafe { B_READY }
}
#[no_mangle]
pub extern "C" fn bochs_lfb_phys() -> u64 {
    unsafe { B_LFB }
}
#[no_mangle]
pub extern "C" fn bochs_width() -> u32 {
    unsafe { B_W }
}
#[no_mangle]
pub extern "C" fn bochs_height() -> u32 {
    unsafe { B_H }
}
#[no_mangle]
pub extern "C" fn bochs_bpp() -> u32 {
    unsafe { B_BPP }
}
