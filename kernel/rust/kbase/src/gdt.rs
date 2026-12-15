//! GDT/TSS por CPU (porta de gdt.c): 7 entradas (null, kcode,
//! kdata, udata, ucode, TSS lo/hi) + TSS com IST1 para #DF/NMI.

use crate::pmm;
use crate::serial;
use core::arch::asm;

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct GdtEntry {
    limit_low: u16,
    base_low: u16,
    base_mid: u8,
    access: u8,
    granularity: u8,
    base_high: u8,
}
impl GdtEntry {
    const ZERO: Self = GdtEntry {
        limit_low: 0,
        base_low: 0,
        base_mid: 0,
        access: 0,
        granularity: 0,
        base_high: 0,
    };
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct TssEntry {
    reserved0: u32,
    rsp0: u64,
    rsp1: u64,
    rsp2: u64,
    reserved1: u64,
    ist1: u64,
    ist2: u64,
    ist3: u64,
    ist4: u64,
    ist5: u64,
    ist6: u64,
    ist7: u64,
    reserved2: u64,
    reserved3: u16,
    iomap_base: u16,
}
impl TssEntry {
    const ZERO: Self = TssEntry {
        reserved0: 0,
        rsp0: 0,
        rsp1: 0,
        rsp2: 0,
        reserved1: 0,
        ist1: 0,
        ist2: 0,
        ist3: 0,
        ist4: 0,
        ist5: 0,
        ist6: 0,
        ist7: 0,
        reserved2: 0,
        reserved3: 0,
        iomap_base: 0,
    };
}

#[repr(C, packed)]
#[derive(Clone, Copy)]
struct GdtPtr {
    limit: u16,
    base: u64,
}

const MAX_CPUS: usize = 32;

static mut GDT: [[GdtEntry; 7]; MAX_CPUS] = [[GdtEntry::ZERO; 7]; MAX_CPUS];
static mut TSS: [TssEntry; MAX_CPUS] = [TssEntry::ZERO; MAX_CPUS];
static mut GDTP: [GdtPtr; MAX_CPUS] = [GdtPtr { limit: 0, base: 0 }; MAX_CPUS];

extern "C" {
    fn gdt_flush(gdt_ptr_addr: u64);
}

unsafe fn set_gate(cpu: usize, idx: usize, base: u32, limit: u32, access: u8, gran: u8) {
    unsafe {
        let e = &mut *GDT[cpu].as_mut_ptr().add(idx);
        e.base_low = (base & 0xFFFF) as u16;
        e.base_mid = ((base >> 16) & 0xFF) as u8;
        e.base_high = ((base >> 24) & 0xFF) as u8;
        e.limit_low = (limit & 0xFFFF) as u16;
        e.granularity = (((limit >> 16) & 0x0F) as u8) | (gran & 0xF0);
        e.access = access;
    }
}

unsafe fn tss_set_gate(cpu: usize, idx: usize, base: u64, limit: u32) {
    unsafe {
        set_gate(cpu, idx, (base & 0xFFFF_FFFF) as u32, limit, 0x89, 0x00);
        set_gate(cpu, idx + 1, (base >> 32) as u32, 0, 0, 0);
    }
}

unsafe fn setup_cpu(cpu: usize) {
    unsafe {
        GDTP[cpu].limit = (core::mem::size_of::<[GdtEntry; 7]>() - 1) as u16;
        GDTP[cpu].base = core::ptr::addr_of!(GDT[cpu]) as u64;
        set_gate(cpu, 0, 0, 0, 0, 0);
        set_gate(cpu, 1, 0, 0xF_FFFF, 0x9A, 0xA0);
        set_gate(cpu, 2, 0, 0xF_FFFF, 0x92, 0xA0);
        set_gate(cpu, 3, 0, 0xF_FFFF, 0xF2, 0xA0);
        set_gate(cpu, 4, 0, 0xF_FFFF, 0xFA, 0xA0);
        let tss_ptr = core::ptr::addr_of_mut!(TSS[cpu]) as *mut u8;
        core::ptr::write_bytes(tss_ptr, 0, core::mem::size_of::<TssEntry>());
        (*core::ptr::addr_of_mut!(TSS[cpu])).iomap_base = core::mem::size_of::<TssEntry>() as u16;
        let ist1 = pmm::alloc_pages_rust(4);
        if !ist1.is_null() {
            (*core::ptr::addr_of_mut!(TSS[cpu])).ist1 = ist1 as u64 + 4 * 4096;
        }
        let tss_addr = core::ptr::addr_of!(TSS[cpu]) as u64;
        tss_set_gate(cpu, 5, tss_addr, (core::mem::size_of::<TssEntry>() - 1) as u32);
    }
}

fn ltr_28() {
    let sel: u16 = 0x28;
    unsafe { asm!("ltr ax", in("ax") sel, options(nostack)) };
}

#[no_mangle]
pub extern "C" fn gdt_init() {
    unsafe {
        setup_cpu(0);
        gdt_flush(core::ptr::addr_of!(GDTP[0]) as u64);
    }
    ltr_28();
    serial::swrite(b"[KLOG] GDT inicializada\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn gdt_init_ap(cpu_index: i32) {
    if cpu_index < 0 || cpu_index as usize >= MAX_CPUS {
        return;
    }
    unsafe {
        setup_cpu(cpu_index as usize);
        gdt_flush(core::ptr::addr_of!(GDTP[cpu_index as usize]) as u64);
    }
    ltr_28();
}

/// CPU0: gdt_init roda antes do pmm_init, então ist1 pode ter
/// ficado 0. Chamar depois do pmm_init para a stack de #DF.
#[no_mangle]
pub extern "C" fn gdt_fix_ist1() {
    unsafe {
        if (*core::ptr::addr_of!(TSS[0])).ist1 == 0 {
            let ist1 = pmm::alloc_pages_rust(4);
            if !ist1.is_null() {
                (*core::ptr::addr_of_mut!(TSS[0])).ist1 = ist1 as u64 + 4 * 4096;
            }
        }
    }
}

pub(crate) fn set_rsp0_rust(cpu_index: usize, rsp0: u64) {
    if cpu_index >= MAX_CPUS {
        return;
    }
    unsafe {
        (*core::ptr::addr_of_mut!(TSS[cpu_index])).rsp0 = rsp0;
    }
}

#[no_mangle]
pub extern "C" fn gdt_set_rsp0(cpu_index: i32, rsp0: u64) {
    if cpu_index < 0 || cpu_index as usize >= MAX_CPUS {
        return;
    }
    set_rsp0_rust(cpu_index as usize, rsp0);
}
