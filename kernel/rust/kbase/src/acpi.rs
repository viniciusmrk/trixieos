//! ACPI mínimo (porta de acpi.c): RSDP via tag MB2, walk de
//! XSDT/RSDT até MADT (CPUs/IOAPIC/LAPIC) e MCFG (ECAM PCI).

use crate::kstring;
use crate::serial;

const TAG_TYPE_END: u32 = 0;
const TAG_TYPE_ACPI_OLD: u32 = 14;
const TAG_TYPE_ACPI_NEW: u32 = 15;
const SDT_HEADER_SIZE: usize = 36;

static mut CPU_COUNT: i32 = 0;
static mut IOAPIC_COUNT: i32 = 0;
static mut LAPIC_ADDR: u32 = 0;
static mut IOAPIC_ADDR: u32 = 0;
static mut LAPIC_IDS: [u8; 32] = [0; 32];
static mut ECAM_BASE: u64 = 0;
static mut ECAM_START_BUS: u8 = 0;
static mut ECAM_END_BUS: u8 = 0;

fn checksum_ok(p: *const u8, len: u32) -> bool {
    let mut sum: u8 = 0;
    for i in 0..len {
        sum = sum.wrapping_add(unsafe { p.add(i as usize).read() });
    }
    sum == 0
}

fn sdt_len(h: *const u8) -> u32 {
    unsafe { (h as *const u32).add(1).read() }
}

fn parse_madt(m: *const u8) {
    unsafe {
        LAPIC_ADDR = (m as *const u32).add(9).read();
        let mut p = m.add(SDT_HEADER_SIZE + 8);
        let end = m.add(sdt_len(m) as usize);
        CPU_COUNT = 0;
        IOAPIC_COUNT = 0;
        while (p as usize) + 2 <= (end as usize) {
            let ty = p.read();
            let len = p.add(1).read();
            if len < 2 {
                break;
            }
            if ty == 0 && len >= 8 {
                let apic_id = p.add(3).read();
                let flags = *p.add(4);
                if flags & 1 != 0 && CPU_COUNT < 32 {
                    LAPIC_IDS[CPU_COUNT as usize] = apic_id;
                    CPU_COUNT += 1;
                }
            } else if ty == 1 && len >= 8 {
                if IOAPIC_COUNT == 0 {
                    IOAPIC_ADDR = (p.add(4) as *const u32).read();
                }
                IOAPIC_COUNT += 1;
            }
            p = p.add(len as usize);
        }
        serial::swrite(b"[KLOG] MADT parseado\n\0".as_ptr());
    }
}

fn parse_mcfg(h: *const u8) {
    unsafe {
        let hlen = sdt_len(h);
        if hlen < 44 {
            return;
        }
        if !checksum_ok(h, hlen) {
            return;
        }
        let mut p = h.add(SDT_HEADER_SIZE + 8);
        let end = h.add(hlen as usize);
        while (p as usize) + 16 <= (end as usize) {
            let base = (p as *const u64).read();
            let seg = (p.add(8) as *const u16).read();
            let start = p.add(10).read();
            let end_bus = p.add(11).read();
            if base != 0 && seg == 0 {
                ECAM_BASE = base;
                ECAM_START_BUS = start;
                ECAM_END_BUS = end_bus;
                serial::swrite(b"[KLOG] ACPI: MCFG ECAM base=\0".as_ptr());
                let hx = b"0123456789ABCDEF";
                let mut hex = [0u8; 20];
                let mut hi = 0usize;
                let mut i = 60i32;
                while i >= 0 {
                    hex[hi] = hx[((base >> i) & 0xF) as usize];
                    hi += 1;
                    i -= 4;
                }
                hex[hi] = 0;
                serial::swrite(hex.as_ptr());
                serial::swrite(b" bus=\0".as_ptr());
                let nb = [b'0' + start, 0];
                serial::swrite(nb.as_ptr());
                serial::swrite(b"-\0".as_ptr());
                let nb2 = [b'0' + end_bus, 0];
                serial::swrite(nb2.as_ptr());
                serial::swrite(b"\n\0".as_ptr());
            }
            p = p.add(16);
        }
    }
}

fn parse_sdt(h: *const u8) {
    if !checksum_ok(h, sdt_len(h)) {
        return;
    }
    if kstring::memcmp(h, b"APIC".as_ptr(), 4) == 0 {
        parse_madt(h);
    }
    if kstring::memcmp(h, b"MCFG".as_ptr(), 4) == 0 {
        parse_mcfg(h);
    }
}

#[no_mangle]
pub extern "C" fn acpi_init(mb_info_addr: u32) {
    unsafe {
        CPU_COUNT = 0;
        IOAPIC_COUNT = 0;
        LAPIC_ADDR = 0;
        let mut tag = (mb_info_addr as *const u8).add(8);
        let mut rsdp: *const u8 = core::ptr::null();
        loop {
            let ty = (tag as *const u32).read();
            if ty == TAG_TYPE_END {
                break;
            }
            let tsize = (tag as *const u32).add(1).read() as usize;
            if ty == TAG_TYPE_ACPI_NEW || ty == TAG_TYPE_ACPI_OLD {
                rsdp = tag.add(8);
                break;
            }
            tag = tag.add((tsize + 7) & !7);
        }
        if rsdp.is_null() {
            serial::swrite("[KLOG] ACPI: RSDP não encontrado\n\0".as_ptr());
            return;
        }
        if kstring::memcmp(rsdp, b"RSD PTR ".as_ptr(), 8) != 0 {
            serial::swrite("[KLOG] ACPI: RSDP inválido\n\0".as_ptr());
            return;
        }
        let rev = rsdp.add(15).read();
        let rsdt_addr = (rsdp.add(16) as *const u32).read() as u64;
        let xsdt_addr = (rsdp.add(24) as *const u64).read();
        if rev >= 2 && xsdt_addr != 0 {
            let xsdt = xsdt_addr as *const u8;
            if checksum_ok(xsdt, sdt_len(xsdt)) {
                let entries = ((sdt_len(xsdt) as usize - SDT_HEADER_SIZE) / 8) as usize;
                let arr = xsdt.add(SDT_HEADER_SIZE) as *const u64;
                for i in 0..entries {
                    parse_sdt(arr.add(i).read() as *const u8);
                }
            }
        } else {
            let rsdt = rsdt_addr as *const u8;
            if checksum_ok(rsdt, sdt_len(rsdt)) {
                let entries = ((sdt_len(rsdt) as usize - SDT_HEADER_SIZE) / 4) as usize;
                let arr = rsdt.add(SDT_HEADER_SIZE) as *const u32;
                for i in 0..entries {
                    parse_sdt(arr.add(i).read() as *const u8);
                }
            }
        }
        serial::swrite(b"[KLOG] ACPI inicializado\n\0".as_ptr());
    }
}

#[no_mangle]
pub extern "C" fn acpi_ecam_base() -> u64 {
    unsafe { ECAM_BASE }
}
#[no_mangle]
pub extern "C" fn acpi_ecam_start_bus() -> u8 {
    unsafe { ECAM_START_BUS }
}
#[no_mangle]
pub extern "C" fn acpi_ecam_end_bus() -> u8 {
    unsafe { ECAM_END_BUS }
}
#[no_mangle]
pub extern "C" fn acpi_cpu_count() -> i32 {
    unsafe { CPU_COUNT }
}
#[no_mangle]
pub extern "C" fn acpi_ioapic_count() -> i32 {
    unsafe { IOAPIC_COUNT }
}
#[no_mangle]
pub extern "C" fn acpi_lapic_addr() -> u32 {
    unsafe { LAPIC_ADDR }
}
#[no_mangle]
pub extern "C" fn acpi_ioapic_addr() -> u32 {
    unsafe { IOAPIC_ADDR }
}
#[no_mangle]
pub extern "C" fn acpi_lapic_ids() -> *const u8 {
    core::ptr::addr_of!(LAPIC_IDS) as *const u8
}
