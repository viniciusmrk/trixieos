//! Shim PCI (porta de pci.c): a lógica (config space, scan, BAR)
//! vive na crate kernel/rust/pci; aqui ficam os símbolos C
//! históricos que o resto do kernel linka.

use crate::serial;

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
    pub _pad: u16,
}

#[no_mangle]
pub static mut device_count: i32 = 0;

extern "C" {
    fn rs_pci_init(serial: extern "C" fn(*const u8));
    fn rs_pci_read32(bus: u8, slot: u8, func: u8, off: u8) -> u32;
    fn rs_pci_read16(bus: u8, slot: u8, func: u8, off: u8) -> u16;
    fn rs_pci_read8(bus: u8, slot: u8, func: u8, off: u8) -> u8;
    fn rs_pci_write32(bus: u8, slot: u8, func: u8, off: u8, v: u32);
    fn rs_pci_write16(bus: u8, slot: u8, func: u8, off: u8, v: u16);
    fn rs_pci_write8(bus: u8, slot: u8, func: u8, off: u8, v: u8);
    fn rs_pci_find_capability(d: *const PciDevice, cap_id: u8) -> u8;
    fn rs_pci_enable_busmaster(d: *const PciDevice);
    fn rs_pci_enable_mmio(d: *const PciDevice);
    fn rs_pci_get_bar(d: *const PciDevice, idx: i32) -> u64;
    fn rs_pci_bar_size(d: *const PciDevice, idx: i32) -> u64;
    fn rs_pci_get_count() -> i32;
    fn rs_pci_get_device(idx: i32) -> *const PciDevice;
}

#[no_mangle]
pub extern "C" fn pci_init() {
    unsafe {
        rs_pci_init(serial::serial_write);
        device_count = rs_pci_get_count();
    }
}

#[no_mangle]
pub extern "C" fn pci_get_device_count() -> i32 {
    unsafe { rs_pci_get_count() }
}

#[no_mangle]
pub extern "C" fn pci_get_device(idx: i32) -> *const PciDevice {
    unsafe { rs_pci_get_device(idx) }
}

#[no_mangle]
pub extern "C" fn pci_read_config32(bus: u8, slot: u8, func: u8, off: u8) -> u32 {
    unsafe { rs_pci_read32(bus, slot, func, off) }
}

#[no_mangle]
pub extern "C" fn pci_read_config16(bus: u8, slot: u8, func: u8, off: u8) -> u16 {
    unsafe { rs_pci_read16(bus, slot, func, off) }
}

#[no_mangle]
pub extern "C" fn pci_read_config8(bus: u8, slot: u8, func: u8, off: u8) -> u8 {
    unsafe { rs_pci_read8(bus, slot, func, off) }
}

#[no_mangle]
pub extern "C" fn pci_write_config32(bus: u8, slot: u8, func: u8, off: u8, v: u32) {
    unsafe { rs_pci_write32(bus, slot, func, off, v) }
}

#[no_mangle]
pub extern "C" fn pci_write_config16(bus: u8, slot: u8, func: u8, off: u8, v: u16) {
    unsafe { rs_pci_write16(bus, slot, func, off, v) }
}

#[no_mangle]
pub extern "C" fn pci_write_config8(bus: u8, slot: u8, func: u8, off: u8, v: u8) {
    unsafe { rs_pci_write8(bus, slot, func, off, v) }
}

#[no_mangle]
pub extern "C" fn pci_find_capability(d: *const PciDevice, id: u8) -> u8 {
    unsafe { rs_pci_find_capability(d, id) }
}

#[no_mangle]
pub extern "C" fn pci_enable_busmaster(d: *const PciDevice) {
    unsafe { rs_pci_enable_busmaster(d) }
}

#[no_mangle]
pub extern "C" fn pci_enable_mmio(d: *const PciDevice) {
    unsafe { rs_pci_enable_mmio(d) }
}

#[no_mangle]
pub extern "C" fn pci_get_bar(d: *const PciDevice, i: i32) -> u64 {
    unsafe { rs_pci_get_bar(d, i) }
}

#[no_mangle]
pub extern "C" fn pci_bar_size(d: *const PciDevice, i: i32) -> u64 {
    unsafe { rs_pci_bar_size(d, i) }
}
