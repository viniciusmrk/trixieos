//! SMP (porta de smp.c): bring-up de APs via trampolim real-mode,
//! cpu_locals via GS_BASE (msr 0xC0000101) e TLB shootdown por IPI
//! no vetor 0xFD com contador de ACKs. O layout de CpuLocal é
//! contrato com syscall.asm/sched (gs:8 syscall_rsp, gs:32 index).

use crate::acpi;
use crate::gdt;
use crate::idt;
use crate::kstring;
use crate::lapic;
use crate::pmm;
use crate::serial;
use crate::timer;
use crate::vmm;
use core::arch::asm;
use core::sync::atomic::{compiler_fence, AtomicI32, Ordering};

const TRAMP_PHYS: u64 = 0x7000;
const DATA_PHYS: u64 = 0x7F00;

#[repr(C, packed)]
struct TrampData {
    cr3: u64,
    rsp: u64,
    entry: u64,
    gdt_limit: u16,
    gdt_base: u32,
    gdt: [u64; 5],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct CpuLocal {
    self_ptr: u64,
    syscall_rsp: u64,
    user_rsp: u64,
    kernel_rsp: u64,
    cpu_index: u32,
    lapic_id: u32,
    bootstrap_rsp: u64,
}
impl CpuLocal {
    const ZERO: Self = CpuLocal {
        self_ptr: 0,
        syscall_rsp: 0,
        user_rsp: 0,
        kernel_rsp: 0,
        cpu_index: 0,
        lapic_id: 0,
        bootstrap_rsp: 0,
    };
}

static mut CPUS_ONLINE: AtomicI32 = AtomicI32::new(1);
static mut CPU_LOCALS: [CpuLocal; 32] = [CpuLocal::ZERO; 32];
static TLB_ACK: AtomicI32 = AtomicI32::new(0);

extern "C" {
    static trampoline_start: u8;
    static trampoline_end: u8;
    fn syscall_init();
}

fn wrmsr(msr: u32, val: u64) {
    unsafe {
        asm!(
            "wrmsr",
            in("ecx") msr,
            in("eax") val as u32,
            in("edx") (val >> 32) as u32,
            options(nostack)
        )
    };
}

#[no_mangle]
pub extern "C" fn smp_rsp_in_syscall_stack(rsp: u64) -> i32 {
    unsafe {
        for i in 0..32 {
            let top = CPU_LOCALS[i].syscall_rsp;
            if top != 0 && rsp >= top.wrapping_sub(16384) && rsp < top {
                return 1;
            }
        }
        0
    }
}

unsafe fn cpu_local_init(idx: usize, apic_id: u8) {
    unsafe {
        CPU_LOCALS[idx].self_ptr = core::ptr::addr_of!(CPU_LOCALS[idx]) as u64;
        CPU_LOCALS[idx].cpu_index = idx as u32;
        CPU_LOCALS[idx].lapic_id = apic_id as u32;
        let stk = pmm::alloc_pages_rust(4);
        if !stk.is_null() {
            CPU_LOCALS[idx].syscall_rsp = stk as u64 + 16384;
            CPU_LOCALS[idx].bootstrap_rsp = CPU_LOCALS[idx].syscall_rsp;
            gdt::set_rsp0_rust(idx, CPU_LOCALS[idx].syscall_rsp);
        }
        wrmsr(0xC000_0101, core::ptr::addr_of!(CPU_LOCALS[idx]) as u64);
        wrmsr(0xC000_0102, 0);
    }
}

#[no_mangle]
pub extern "C" fn ap_main() {
    lapic::lapic_init(acpi::acpi_lapic_addr());
    let my_id = lapic::lapic_id() as u8;
    let ids = acpi::acpi_lapic_ids();
    let n = acpi::acpi_cpu_count();
    let mut cpu_index = 0usize;
    for i in 0..n as usize {
        if unsafe { ids.add(i).read() } == my_id {
            cpu_index = i;
            break;
        }
    }
    gdt::gdt_init_ap(cpu_index as i32);
    idt::idt_load();
    unsafe { cpu_local_init(cpu_index, my_id) };
    unsafe { syscall_init() };
    lapic::lapic_timer_start(100, 48);
    unsafe { CPUS_ONLINE.fetch_add(1, Ordering::SeqCst) };
    serial::swrite(b"[KLOG] AP online\n\0".as_ptr());
    unsafe { asm!("sti", options(nostack)) };
    loop {
        unsafe { asm!("hlt", options(nostack)) };
    }
}

#[no_mangle]
pub extern "C" fn smp_init() {
    let total = acpi::acpi_cpu_count();
    let ids = acpi::acpi_lapic_ids();
    let bsp = lapic::lapic_id() as u8;
    let mut bsp_idx = 0usize;
    for i in 0..total as usize {
        if unsafe { ids.add(i).read() } == bsp {
            bsp_idx = i;
        }
    }
    unsafe { cpu_local_init(bsp_idx, bsp) };
    if total <= 1 {
        serial::swrite(b"[KLOG] SMP: apenas BSP\n\0".as_ptr());
        return;
    }
    vmm::vmm_map_page(TRAMP_PHYS, TRAMP_PHYS, vmm::FLAG_PRESENT | vmm::FLAG_WRITE);
    vmm::vmm_map_page(DATA_PHYS, DATA_PHYS, vmm::FLAG_PRESENT | vmm::FLAG_WRITE);
    let mut tramp_size = unsafe {
        (core::ptr::addr_of!(trampoline_end) as usize) - (core::ptr::addr_of!(trampoline_start) as usize)
    };
    if tramp_size > 0xF00 {
        tramp_size = 0xF00;
    }
    kstring::memcpy(
        TRAMP_PHYS as *mut u8,
        core::ptr::addr_of!(trampoline_start),
        tramp_size,
    );
    let td = DATA_PHYS as *mut TrampData;
    unsafe {
        core::ptr::write_bytes(td as *mut u8, 0, core::mem::size_of::<TrampData>());
        (*td).cr3 = vmm::vmm_get_cr3();
        (*td).entry = ap_main as usize as u64;
        (*td).gdt[0] = 0;
        (*td).gdt[1] = 0x00CF_9A00_0000_FFFF;
        (*td).gdt[2] = 0x00CF_9200_0000_FFFF;
        (*td).gdt[3] = 0x00AF_9A00_0000_FFFF;
        (*td).gdt[4] = 0x00CF_9200_0000_FFFF;
        (*td).gdt_limit = (core::mem::size_of::<u64>() * 5 - 1) as u16;
        (*td).gdt_base = (DATA_PHYS as u32) + core::mem::offset_of!(TrampData, gdt) as u32;
    }
    for i in 0..total as usize {
        let id = unsafe { ids.add(i).read() };
        if id == bsp {
            continue;
        }
        let stack = pmm::alloc_page_rust();
        if stack.is_null() {
            continue;
        }
        unsafe { (*td).rsp = stack as u64 + 4096 - 16 };
        compiler_fence(Ordering::SeqCst);
        let before = unsafe { CPUS_ONLINE.load(Ordering::SeqCst) };
        lapic::lapic_send_init(id);
        timer::sleep_ms(10);
        lapic::lapic_send_sipi(id, (TRAMP_PHYS >> 12) as u8);
        timer::sleep_ms(1);
        lapic::lapic_send_sipi(id, (TRAMP_PHYS >> 12) as u8);
        let mut w = 0;
        while w < 20 && unsafe { CPUS_ONLINE.load(Ordering::SeqCst) } == before {
            timer::sleep_ms(10);
            w += 1;
        }
    }
    serial::swrite(b"[KLOG] SMP init concluido, CPUs online: \0".as_ptr());
    let n = unsafe { CPUS_ONLINE.load(Ordering::SeqCst) } as u32;
    let mut buf = [0u8; 16];
    let mut j = 0usize;
    let mut tmp = [0u8; 16];
    let mut v = n;
    if v == 0 {
        tmp[j] = b'0';
        j += 1;
    }
    while v > 0 {
        tmp[j] = b'0' + (v % 10) as u8;
        j += 1;
        v /= 10;
    }
    let mut k = j;
    while k > 0 {
        k -= 1;
        buf[0] = tmp[k];
        buf[1] = 0;
        serial::swrite(buf.as_ptr());
    }
    serial::swrite(b"\n\0".as_ptr());
}

pub(crate) fn local_syscall_rsp_set(idx: usize, val: u64) {
    unsafe { CPU_LOCALS[idx].syscall_rsp = val };
}

pub(crate) fn local_bootstrap_rsp(idx: usize) -> u64 {
    unsafe { CPU_LOCALS[idx].bootstrap_rsp }
}

pub(crate) fn local_syscall_rsp(idx: usize) -> u64 {
    unsafe { CPU_LOCALS[idx].syscall_rsp }
}

#[no_mangle]
pub extern "C" fn smp_cpu_online() -> i32 {
    unsafe { CPUS_ONLINE.load(Ordering::SeqCst) }
}

pub(crate) fn smp_cpu_index_rust() -> i32 {
    let gsbase: u32;
    unsafe {
        asm!("rdmsr", in("ecx") 0xC000_0101u32, out("eax") gsbase, out("edx") _, options(nostack));
    }
    if gsbase != 0 {
        let idx: u32;
        unsafe {
            asm!("mov {v:e}, dword ptr gs:32", v = out(reg) idx, options(nostack));
        }
        return idx as i32;
    }
    let my = lapic::lapic_id() as u8;
    let ids = acpi::acpi_lapic_ids();
    let n = acpi::acpi_cpu_count();
    for i in 0..n as usize {
        if unsafe { ids.add(i).read() } == my {
            return i as i32;
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn smp_cpu_index() -> i32 {
    smp_cpu_index_rust()
}

#[no_mangle]
pub extern "C" fn smp_tlb_shootdown_ack() {
    TLB_ACK.fetch_add(1, Ordering::SeqCst);
}

#[no_mangle]
pub extern "C" fn smp_tlb_shootdown() {
    if smp_cpu_online() <= 1 {
        return;
    }
    let my = lapic::lapic_id() as u8;
    let ids = acpi::acpi_lapic_ids();
    let n = acpi::acpi_cpu_count();
    let mut targets = 0i32;
    for i in 0..n as usize {
        if unsafe { ids.add(i).read() } != my {
            targets += 1;
        }
    }
    if targets == 0 {
        return;
    }
    TLB_ACK.store(0, Ordering::SeqCst);
    for i in 0..n as usize {
        let id = unsafe { ids.add(i).read() };
        if id == my {
            continue;
        }
        lapic::lapic_send_ipi(id, 0xFD);
    }
    let mut w = 0u32;
    while w < 100_000 && TLB_ACK.load(Ordering::SeqCst) < targets {
        unsafe { asm!("pause", options(nostack)) };
        w += 1;
    }
}
