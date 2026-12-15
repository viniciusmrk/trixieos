//! Driver PCI em Rust — porta 1:1 de kernel/src/pci.c.
//! Config space via I/O ports (0xCF8/0xCFC, ECAM continua
//! desligado como no C), scan recursivo de barramentos com
//! bridges, BAR sizing e logs identicos. O shim C fornece so
//! o serial_write; sem cargo, o pci.c C original compila.
#![no_std]

use core::panic::PanicInfo;
use core::sync::atomic::{AtomicU32, Ordering};

#[panic_handler]
fn panic(_info: &PanicInfo) -> ! {
    loop {
        unsafe { core::arch::asm!("hlt", options(nostack)) }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct PciDevice {
    pub bus: u8,
    pub slot: u8,
    pub func: u8,
    pub vendor: u16,
    pub device: u16,
    pub class_id: u8,
    pub subclass: u8,
    pub progif: u8,
    pub header_type: u8,
    pub irq_line: u8,
    pub irq_pin: u8,
}

const PCI_CONFIG_ADDR: u16 = 0xCF8;
const PCI_CONFIG_DATA: u16 = 0xCFC;
const PCI_MAX_DEVICES: usize = 256;

static mut DEVICES: [PciDevice; PCI_MAX_DEVICES] = [PciDevice {
    bus: 0,
    slot: 0,
    func: 0,
    vendor: 0,
    device: 0,
    class_id: 0,
    subclass: 0,
    progif: 0,
    header_type: 0,
    irq_line: 0,
    irq_pin: 0,
}; PCI_MAX_DEVICES];
static mut DEVICE_COUNT: i32 = 0;
static PCI_LOCK: AtomicU32 = AtomicU32::new(0);
static mut SERIAL: Option<unsafe extern "C" fn(*const u8)> = None;

fn sl(s: &[u8]) {
    unsafe {
        if let Some(f) = SERIAL {
            f(s.as_ptr());
        }
    }
}
fn spin_acquire() {
    loop {
        if PCI_LOCK.compare_exchange_weak(0, 1, Ordering::Acquire, Ordering::Relaxed).is_ok() {
            break;
        }
        while PCI_LOCK.load(Ordering::Relaxed) != 0 {
            unsafe { core::arch::asm!("pause", options(nostack)) };
        }
    }
}
fn spin_release() {
    PCI_LOCK.store(0, Ordering::Release);
}

fn pci_addr(bus: u8, slot: u8, func: u8, offset: u8) -> u32 {
    (1u32 << 31) | ((bus as u32) << 16) | ((slot as u32) << 11) | ((func as u32) << 8) | ((offset as u32) & 0xFC)
}
fn ecam_addr(_bus: u8, _slot: u8, _func: u8, _offset: u8) -> u64 {
    0 // ECAM disabled - use I/O ports (como no C)
}
fn outl(port: u16, val: u32) {
    unsafe { core::arch::asm!("out dx, eax", in("eax") val, in("dx") port, options(nostack)) };
}
fn inl(port: u16) -> u32 {
    let v: u32;
    unsafe { core::arch::asm!("in eax, dx", out("eax") v, in("dx") port, options(nostack)) };
    v
}
fn outb80() {
    unsafe { core::arch::asm!("out dx, al", in("dx") 0x80u16, in("al") 0u8, options(nostack)) };
}

#[no_mangle]
pub extern "C" fn rs_pci_read32(bus: u8, slot: u8, func: u8, offset: u8) -> u32 {
    let ea = ecam_addr(bus, slot, func, offset);
    if ea != 0 {
        unsafe { core::ptr::read_volatile(((ea & !3) as *const u32)) }
    } else {
        spin_acquire();
        outl(PCI_CONFIG_ADDR, pci_addr(bus, slot, func, offset));
        outb80();
        let v = inl(PCI_CONFIG_DATA);
        spin_release();
        v
    }
}
#[no_mangle]
pub extern "C" fn rs_pci_read16(bus: u8, slot: u8, func: u8, offset: u8) -> u16 {
    let v = rs_pci_read32(bus, slot, func, offset);
    ((v >> (((offset & 2) as u32) * 8)) & 0xFFFF) as u16
}
#[no_mangle]
pub extern "C" fn rs_pci_read8(bus: u8, slot: u8, func: u8, offset: u8) -> u8 {
    let v = rs_pci_read32(bus, slot, func, offset);
    ((v >> (((offset & 3) as u32) * 8)) & 0xFF) as u8
}
#[no_mangle]
pub extern "C" fn rs_pci_write32(bus: u8, slot: u8, func: u8, offset: u8, val: u32) {
    let ea = ecam_addr(bus, slot, func, offset);
    if ea != 0 {
        unsafe { core::ptr::write_volatile(((ea & !3) as *mut u32), val) };
        return;
    }
    spin_acquire();
    outl(PCI_CONFIG_ADDR, pci_addr(bus, slot, func, offset));
    outb80();
    outl(PCI_CONFIG_DATA, val);
    spin_release();
}
#[no_mangle]
pub extern "C" fn rs_pci_write16(bus: u8, slot: u8, func: u8, offset: u8, val: u16) {
    let mut v = rs_pci_read32(bus, slot, func, offset & 0xFC);
    let shift = ((offset & 2) as u32) * 8;
    v &= !(0xFFFFu32 << shift);
    v |= (val as u32) << shift;
    rs_pci_write32(bus, slot, func, offset & 0xFC, v);
}
#[no_mangle]
pub extern "C" fn rs_pci_write8(bus: u8, slot: u8, func: u8, offset: u8, val: u8) {
    let mut v = rs_pci_read32(bus, slot, func, offset & 0xFC);
    let shift = ((offset & 3) as u32) * 8;
    v &= !(0xFFu32 << shift);
    v |= (val as u32) << shift;
    rs_pci_write32(bus, slot, func, offset & 0xFC, v);
}

#[no_mangle]
pub unsafe extern "C" fn rs_pci_find_capability(d: *const PciDevice, cap_id: u8) -> u8 {
    if d.is_null() {
        return 0;
    }
    unsafe {
        let (bus, slot, func) = ((*d).bus, (*d).slot, (*d).func);
        let status = rs_pci_read16(bus, slot, func, 0x06);
        if status & (1u16 << 4) == 0 {
            return 0;
        }
        let mut cap = rs_pci_read8(bus, slot, func, 0x34) & 0xFC;
        for _ in 0..48 {
            if cap < 0x40 {
                break;
            }
            let id = rs_pci_read8(bus, slot, func, cap);
            if id == cap_id {
                return cap;
            }
            cap = rs_pci_read8(bus, slot, func, cap + 1) & 0xFC;
        }
        0
    }
}

#[no_mangle]
pub unsafe extern "C" fn rs_pci_enable_busmaster(d: *const PciDevice) {
    if d.is_null() {
        return;
    }
    unsafe {
        let mut cmd = rs_pci_read16((*d).bus, (*d).slot, (*d).func, 0x04);
        cmd |= 1u16 << 2;
        rs_pci_write16((*d).bus, (*d).slot, (*d).func, 0x04, cmd);
    }
}
#[no_mangle]
pub unsafe extern "C" fn rs_pci_enable_mmio(d: *const PciDevice) {
    if d.is_null() {
        return;
    }
    unsafe {
        let mut cmd = rs_pci_read16((*d).bus, (*d).slot, (*d).func, 0x04);
        cmd |= 1u16 << 1;
        cmd |= 1u16 << 2;
        rs_pci_write16((*d).bus, (*d).slot, (*d).func, 0x04, cmd);
    }
}
#[no_mangle]
pub unsafe extern "C" fn rs_pci_get_bar(d: *const PciDevice, bar_index: i32) -> u64 {
    if d.is_null() || bar_index < 0 || bar_index > 5 {
        return 0;
    }
    unsafe {
        let (bus, slot, func) = ((*d).bus, (*d).slot, (*d).func);
        let off = (0x10 + bar_index * 4) as u8;
        let lo = rs_pci_read32(bus, slot, func, off);
        if lo & 1 != 0 {
            return (lo & !0x3u32) as u64;
        }
        let typ = (lo >> 1) & 0x3;
        let mut addr = (lo & !0xFu32) as u64;
        if typ == 2 && bar_index < 5 {
            let hi = rs_pci_read32(bus, slot, func, off + 4);
            addr |= (hi as u64) << 32;
        }
        addr
    }
}
#[no_mangle]
pub unsafe extern "C" fn rs_pci_bar_size(d: *const PciDevice, bar_index: i32) -> u64 {
    if d.is_null() || bar_index < 0 || bar_index > 5 {
        return 0;
    }
    unsafe {
        let (bus, slot, func) = ((*d).bus, (*d).slot, (*d).func);
        let off = (0x10 + bar_index * 4) as u8;
        let orig_lo = rs_pci_read32(bus, slot, func, off);
        let mut orig_hi = 0u32;
        let typ = if orig_lo & 1 != 0 { 0xFFFF_FFFFu32 } else { (orig_lo >> 1) & 0x3 };
        if orig_lo & 1 == 0 && typ == 2 && bar_index < 5 {
            orig_hi = rs_pci_read32(bus, slot, func, off + 4);
        }
        let cmd = rs_pci_read16(bus, slot, func, 0x04);
        rs_pci_write16(bus, slot, func, 0x04, cmd & !(0x3u16));
        rs_pci_write32(bus, slot, func, off, 0xFFFF_FFFF);
        let mask_lo = rs_pci_read32(bus, slot, func, off);
        let mask: u64 = if orig_lo & 1 != 0 {
            (mask_lo & !0x3u32) as u64
        } else if typ == 2 && bar_index < 5 {
            rs_pci_write32(bus, slot, func, off + 4, 0xFFFF_FFFF);
            let mask_hi = rs_pci_read32(bus, slot, func, off + 4);
            rs_pci_write32(bus, slot, func, off + 4, orig_hi);
            ((mask_hi as u64) << 32) | ((mask_lo & !0xFu32) as u64)
        } else {
            (mask_lo & !0xFu32) as u64
        };
        rs_pci_write32(bus, slot, func, off, orig_lo);
        rs_pci_write16(bus, slot, func, 0x04, cmd);
        if mask == 0 {
            return 0;
        }
        let mut size = (!mask).wrapping_add(1);
        if orig_lo & 1 == 0 && typ != 2 {
            size &= 0xFFFF_FFFF;
        }
        size
    }
}

// ---- scan (logs identicos aos do C: decimais de 2 digitos) ----
fn dec2(v: u8) {
    sl(&[b'0'.wrapping_add(v / 10), b'0'.wrapping_add(v % 10), 0]);
}
fn hex4(v: u16) {
    let hex = b"0123456789ABCDEF";
    let mut s = [0u8; 5];
    let mut i = 3i32;
    while i >= 0 {
        s[i as usize] = hex[((v >> ((i as u32) * 4)) & 0xF) as usize];
        i -= 1;
    }
    s[4] = 0;
    sl(&s);
}
fn decn(v: i32) {
    let mut v = v;
    let mut t = [0u8; 8];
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

fn pci_seen(bus: u8, slot: u8, func: u8) -> i32 {
    unsafe {
        let mut i = 0;
        while i < DEVICE_COUNT {
            let d = &DEVICES[i as usize];
            if d.bus == bus && d.slot == slot && d.func == func {
                return 1;
            }
            i += 1;
        }
        0
    }
}

fn scan_function(bus: u8, slot: u8, func: u8) {
    unsafe {
        if DEVICE_COUNT >= PCI_MAX_DEVICES as i32 {
            sl(b"[KLOG] PCI: MAX_DEVICES reached\n\0");
            return;
        }
        if pci_seen(bus, slot, func) != 0 {
            return;
        }
        let idx = DEVICE_COUNT as usize;
        DEVICE_COUNT += 1;
        let d = &mut DEVICES[idx];
        d.bus = bus;
        d.slot = slot;
        d.func = func;
        d.vendor = rs_pci_read16(bus, slot, func, 0x00);
        d.device = rs_pci_read16(bus, slot, func, 0x02);
        let cd = rs_pci_read32(bus, slot, func, 0x08);
        d.progif = ((cd >> 8) & 0xFF) as u8;
        d.subclass = ((cd >> 16) & 0xFF) as u8;
        d.class_id = ((cd >> 24) & 0xFF) as u8;
        d.header_type = rs_pci_read8(bus, slot, func, 0x0E);
        let intr = rs_pci_read32(bus, slot, func, 0x3C);
        d.irq_line = (intr & 0xFF) as u8;
        d.irq_pin = ((intr >> 8) & 0xFF) as u8;

        sl(b"[KLOG] PCI: bus=\0");
        dec2(bus);
        sl(b" slot=\0");
        dec2(slot);
        sl(b" func=\0");
        sl(&[b'0'.wrapping_add(func), 0]);
        sl(b" ven=\0");
        hex4(d.vendor);
        sl(b" dev=\0");
        hex4(d.device);
        sl(b" class=\0");
        dec2(d.class_id);
        sl(b" sub=\0");
        dec2(d.subclass);
        sl(b" prog=\0");
        dec2(d.progif);
        sl(b" irq=\0");
        dec2(d.irq_line);
        sl(b"\n\0");

        if d.class_id == 0x06 && d.subclass == 0x04 {
            let buses = rs_pci_read32(bus, slot, func, 0x18);
            let secondary = ((buses >> 8) & 0xFF) as u8;
            let primary = ((buses >> 16) & 0xFF) as u8;
            let subordinate = ((buses >> 24) & 0xFF) as u8;
            sl(b"[KLOG] PCI: bridge primary=\0");
            dec2(primary);
            sl(b" secondary=\0");
            dec2(secondary);
            sl(b" subordinate=\0");
            dec2(subordinate);
            sl(b"\n\0");
            if secondary != 0 && subordinate >= secondary {
                // Guarda contra ciclos de ponte do firmware: cada
                // barramento e' varrido UMA vez (bitmap), com teto de
                // profundidade. Sem isto, A->B->A recursava para sempre
                // (tela travada no verbose PCI com 34 dispositivos).
                let mut sb = secondary;
                let mut depth = 0u32;
                while sb <= subordinate && depth < 260 {
                    scan_bus(sb);
                    depth += 1;
                    if sb == 255 {
                        break;
                    }
                    sb += 1;
                }
            }
        }
    }
}

static mut BUS_SCANNED: [u64; 4] = [0; 4];

fn scan_bus(bus: u8) {
    unsafe {
        let bit = 1u64 << (bus & 63);
        if BUS_SCANNED[(bus >> 6) as usize] & bit != 0 {
            return;
        }
        BUS_SCANNED[(bus >> 6) as usize] |= bit;
    }
    let mut slot = 0u8;
    while slot < 32 {
        let vendor0 = rs_pci_read16(bus, slot, 0, 0x00);
        if vendor0 != 0xFFFF {
            scan_function(bus, slot, 0);
            let header = rs_pci_read8(bus, slot, 0, 0x0E);
            let multi = header & 0x80 != 0;
            let mut func = 1u8;
            while func < 8 {
                if !multi {
                    let v = rs_pci_read16(bus, slot, func, 0x00);
                    if v == 0xFFFF {
                        break;
                    }
                }
                scan_function(bus, slot, func);
                func += 1;
            }
        }
        slot += 1;
    }
}

#[no_mangle]
pub extern "C" fn rs_pci_init(serial: Option<unsafe extern "C" fn(*const u8)>) {
    unsafe {
        SERIAL = serial;
        DEVICE_COUNT = 0;
        sl(b"[KLOG] PCI: usando I/O ports (ECAM desabilitado)\n\0");
        for _retry in 0..3 {
            DEVICE_COUNT = 0;
            BUS_SCANNED = [0; 4];
            scan_bus(0);
            if DEVICE_COUNT > 0 {
                break;
            }
            sl(b"[KLOG] PCI: retry bus 0 scan\n\0");
            for _ in 0..50000000 {
                core::arch::asm!("pause", options(nostack));
            }
        }
        let mut b = 1u16;
        while b < 256 {
            let v = rs_pci_read16(b as u8, 0, 0, 0x00);
            if v != 0xFFFF {
                scan_bus(b as u8);
            }
            b += 1;
        }
        sl(b"[KLOG] PCI enumerado: \0");
        decn(DEVICE_COUNT);
        sl(b" dispositivos\n\0");
        let (mut usb, mut ahci, mut net, mut audio, mut gpu) = (0, 0, 0, 0, 0);
        let mut i = 0;
        while i < DEVICE_COUNT {
            let d = &DEVICES[i as usize];
            if d.class_id == 0x0C && d.subclass == 0x03 {
                usb += 1;
            }
            if d.class_id == 0x01 && d.subclass == 0x06 {
                ahci += 1;
            }
            if d.class_id == 0x02 {
                net += 1;
            }
            if d.class_id == 0x04 {
                audio += 1;
            }
            if d.class_id == 0x03 {
                gpu += 1;
            }
            i += 1;
        }
        sl(b"[KLOG] PCI: USB=\0");
        dec2(usb as u8);
        sl(b" AHCI=\0");
        dec2(ahci as u8);
        sl(b" GPU=\0");
        dec2(gpu as u8);
        sl(b" NET=\0");
        dec2(net as u8);
        sl(b" AUDIO=\0");
        dec2(audio as u8);
        sl(b"\n\0");
    }
}

#[no_mangle]
pub extern "C" fn rs_pci_get_count() -> i32 {
    unsafe { DEVICE_COUNT }
}
#[no_mangle]
pub extern "C" fn rs_pci_get_device(idx: i32) -> *const PciDevice {
    unsafe {
        if idx < 0 || idx >= DEVICE_COUNT {
            return core::ptr::null();
        }
        &DEVICES[idx as usize] as *const PciDevice
    }
}
