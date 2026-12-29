//! VMM do kernel (porta de vmm.c): page tables x86-64 de 4 níveis,
//! identidade estendida acima de 4GB, split de huge pages, clones
//! de PML4 por processo com tabelas privadas (COW por bit 52).

use crate::kstring;
use crate::pmm;
use crate::serial;
use core::arch::asm;

pub const FLAG_PRESENT: u64 = 1 << 0;
pub const FLAG_WRITE: u64 = 1 << 1;
pub const FLAG_USER: u64 = 1 << 2;
pub const FLAG_PWT: u64 = 1 << 3;
pub const FLAG_PCD: u64 = 1 << 4;
pub const FLAG_PAT: u64 = 1 << 7;
pub const FLAG_NX: u64 = 1 << 63;

const PTE_ADDR_MASK: u64 = 0x000F_FFFF_FFFF_F000;
const PAGE_SIZE: u64 = 4096;
const PRIV_BIT: u64 = 1 << 52;

static mut KERNEL_PML4: *mut u64 = core::ptr::null_mut();
static mut PAT_WC_ENABLED: bool = false;

extern "C" {
    fn smp_tlb_shootdown();
}

fn rdmsr64(msr: u32) -> u64 {
    let (lo, hi): (u32, u32);
    unsafe {
        asm!("rdmsr", in("ecx") msr, out("eax") lo, out("edx") hi, options(nostack));
    }
    ((hi as u64) << 32) | lo as u64
}

fn wrmsr64(msr: u32, val: u64) {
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

fn read_cr3() -> u64 {
    let v: u64;
    unsafe { asm!("mov {v}, cr3", v = out(reg) v, options(nostack)) };
    v
}

fn write_cr3(v: u64) {
    unsafe { asm!("mov cr3, {v}", v = in(reg) v, options(nostack)) };
}

fn invlpg(addr: u64) {
    unsafe { asm!("invlpg [{a}]", a = in(reg) addr, options(nostack)) };
}

unsafe fn ensure_table(table: *mut u64, idx: u16, flags: u64, cow: bool) -> *mut u64 {
    unsafe {
        let entry = table.add(idx as usize).read();
        if entry & FLAG_PRESENT != 0 {
            let child = (entry & PTE_ADDR_MASK) as *mut u64;
            if cow && entry & PRIV_BIT == 0 {
                let dst = pmm::alloc_page_rust() as *mut u64;
                if !dst.is_null() {
                    kstring::memcpy(dst as *mut u8, child as *const u8, PAGE_SIZE as usize);
                    let mut ne = (dst as u64 & PTE_ADDR_MASK) | (entry & 0xFFF) | PRIV_BIT;
                    if flags & FLAG_USER != 0 && ne & FLAG_USER == 0 {
                        ne |= FLAG_USER;
                    }
                    ne |= FLAG_WRITE;
                    table.add(idx as usize).write(ne);
                    return dst;
                }
            }
            if flags & FLAG_USER != 0 && entry & FLAG_USER == 0 {
                table.add(idx as usize).write(entry | FLAG_USER);
            }
            return child;
        }
        let new_table = pmm::alloc_page_rust() as *mut u64;
        if new_table.is_null() {
            return core::ptr::null_mut();
        }
        kstring::memset(new_table as *mut u8, 0, PAGE_SIZE as usize);
        let mut e = (new_table as u64 & PTE_ADDR_MASK) | FLAG_PRESENT | FLAG_WRITE;
        if flags & FLAG_USER != 0 {
            e |= FLAG_USER;
        }
        if cow {
            e |= PRIV_BIT;
        }
        table.add(idx as usize).write(e);
        new_table
    }
}

#[no_mangle]
pub extern "C" fn vmm_init() {
    unsafe {
        KERNEL_PML4 = (read_cr3() & PTE_ADDR_MASK) as *mut u64;
        // Estender a identidade para a RAM acima de 4 GiB (2MiB).
        let total = pmm::pmm_total_memory();
        let pdpt = (KERNEL_PML4.read() & PTE_ADDR_MASK) as *mut u64;
        if !pdpt.is_null() {
            let mut base = 4u64 << 30;
            while base < total {
                let chunk = (base >> 30) as usize;
                if chunk > 511 {
                    break;
                }
                if pdpt.add(chunk).read() & FLAG_PRESENT == 0 {
                    let pd = pmm::alloc_page_rust() as *mut u64;
                    if pd.is_null() {
                        break;
                    }
                    kstring::memset(pd as *mut u8, 0, PAGE_SIZE as usize);
                    pdpt.add(chunk).write(
                        (pd as u64 & PTE_ADDR_MASK) | FLAG_PRESENT | FLAG_WRITE,
                    );
                }
                let pd = (pdpt.add(chunk).read() & PTE_ADDR_MASK) as *mut u64;
                for i in 0..512usize {
                    let phys = base + i as u64 * (2 << 20);
                    if !(phys >= total && phys & ((1u64 << 21) - 1) == 0 && phys > total) {
                        pd.add(i).write(phys | FLAG_PRESENT | FLAG_WRITE | (1 << 7));
                    }
                }
                base += 1u64 << 30;
            }
        }
        // PAT entry 1 = WC (default WT).
        let mut pat = rdmsr64(0x277);
        pat &= !(0xFFu64 << 8);
        pat |= 1u64 << 8;
        wrmsr64(0x277, pat);
        PAT_WC_ENABLED = true;
        serial::swrite(b"[KLOG] VMM inicializado (PAT WC)\n\0".as_ptr());
    }
}

unsafe fn map_page_in_raw(pml4: *mut u64, virt: u64, phys: u64, flags: u64) -> i32 {
    if pml4.is_null() {
        return -1;
    }
    let pml4_i = ((virt >> 39) & 0x1FF) as u16;
    let pdpt_i = ((virt >> 30) & 0x1FF) as u16;
    let pd_i = ((virt >> 21) & 0x1FF) as u16;
    let pt_i = ((virt >> 12) & 0x1FF) as u16;
    let cow = pml4 != KERNEL_PML4 && pml4_i < 256;
    unsafe {
        let pdpt = ensure_table(pml4, pml4_i, flags, cow);
        if pdpt.is_null() {
            return -1;
        }
        let pd = ensure_table(pdpt, pdpt_i, flags, cow);
        if pd.is_null() {
            return -1;
        }
        let pde = pd.add(pd_i as usize).read();
        if pde & FLAG_PRESENT != 0 && pde & (1 << 7) != 0 {
            // Split da huge page de 2MiB.
            let pt = pmm::alloc_page_rust() as *mut u64;
            if pt.is_null() {
                return -1;
            }
            let base_phys = pde & 0x000F_FFFF_FFE0_0000;
            let base_flags = (pde & (0xFFF | FLAG_NX)) & !(1u64 << 7);
            for i in 0..512usize {
                pt.add(i).write((base_phys + i as u64 * PAGE_SIZE) | base_flags);
            }
            let mut ne = (pt as u64 & PTE_ADDR_MASK) | FLAG_PRESENT | FLAG_WRITE;
            if pde & FLAG_USER != 0 {
                ne |= FLAG_USER;
            }
            pd.add(pd_i as usize).write(ne);
            write_cr3(read_cr3());
        }
        let pt = ensure_table(pd, pd_i, flags, cow);
        if pt.is_null() {
            return -1;
        }
        let fl = flags & (FLAG_PRESENT | FLAG_WRITE | FLAG_USER | FLAG_PWT | FLAG_PCD | FLAG_PAT | FLAG_NX);
        pt.add(pt_i as usize).write((phys & PTE_ADDR_MASK) | fl);
        0
    }
}

#[no_mangle]
pub extern "C" fn vmm_map_page_in(pml4: *mut u64, virt: u64, phys: u64, flags: u64) -> i32 {
    if unsafe { map_page_in_raw(pml4, virt, phys, flags) } != 0 {
        return -1;
    }
    invlpg(virt);
    unsafe { smp_tlb_shootdown() };
    0
}

#[no_mangle]
pub extern "C" fn vmm_map_range_in(
    pml4: *mut u64,
    virt: u64,
    phys: *const u64,
    npages: u32,
    flags: u64,
) -> i32 {
    if pml4.is_null() || phys.is_null() || npages == 0 {
        return -1;
    }
    for i in 0..npages {
        if unsafe { map_page_in_raw(pml4, virt + i as u64 * 4096, phys.add(i as usize).read(), flags) } != 0 {
            return -1;
        }
    }
    for i in 0..npages {
        invlpg(virt + i as u64 * 4096);
    }
    unsafe { smp_tlb_shootdown() };
    0
}

#[no_mangle]
pub extern "C" fn vmm_map_page(virt: u64, phys: u64, flags: u64) -> i32 {
    vmm_map_page_in(unsafe { KERNEL_PML4 }, virt, phys, flags)
}

unsafe fn unmap_walk(table0: *mut u64, va: u64) -> bool {
    // true se desmapeou a folha (tabela de 4K presente).
    unsafe {
        let pml4_i = ((va >> 39) & 0x1FF) as usize;
        let pdpt_i = ((va >> 30) & 0x1FF) as usize;
        let pd_i = ((va >> 21) & 0x1FF) as usize;
        let pt_i = ((va >> 12) & 0x1FF) as usize;
        let pml4e = table0.add(pml4_i).read();
        if pml4e & FLAG_PRESENT == 0 {
            return false;
        }
        let pdpt = (pml4e & PTE_ADDR_MASK) as *mut u64;
        let pdpte = pdpt.add(pdpt_i).read();
        if pdpte & FLAG_PRESENT == 0 {
            return false;
        }
        let pd = (pdpte & PTE_ADDR_MASK) as *mut u64;
        let pde = pd.add(pd_i).read();
        if pde & FLAG_PRESENT == 0 || pde & (1 << 7) != 0 {
            return false;
        }
        let pt = (pde & PTE_ADDR_MASK) as *mut u64;
        pt.add(pt_i).write(0);
        true
    }
}

#[no_mangle]
pub extern "C" fn vmm_unmap_page(virt: u64) -> i32 {
    unsafe {
        if KERNEL_PML4.is_null() {
            return -1;
        }
        let pml4_i = ((virt >> 39) & 0x1FF) as usize;
        let pdpt_i = ((virt >> 30) & 0x1FF) as usize;
        let pd_i = ((virt >> 21) & 0x1FF) as usize;
        let pml4e = KERNEL_PML4.add(pml4_i).read();
        if pml4e & FLAG_PRESENT == 0 {
            return -1;
        }
        let pdpt = (pml4e & PTE_ADDR_MASK) as *mut u64;
        let pdpte = pdpt.add(pdpt_i).read();
        if pdpte & FLAG_PRESENT == 0 {
            return -1;
        }
        let pd = (pdpte & PTE_ADDR_MASK) as *mut u64;
        let pde = pd.add(pd_i).read();
        if pde & FLAG_PRESENT == 0 || pde & (1 << 7) != 0 {
            return -1;
        }
        let pt = (pde & PTE_ADDR_MASK) as *mut u64;
        pt.add(((virt >> 12) & 0x1FF) as usize).write(0);
        invlpg(virt);
        smp_tlb_shootdown();
        0
    }
}

#[no_mangle]
pub extern "C" fn vmm_unmap_range(virt: u64, pages: u32) -> i32 {
    unsafe {
        if KERNEL_PML4.is_null() {
            return -1;
        }
        for n in 0..pages {
            let va = virt + n as u64 * 4096;
            if unmap_walk(KERNEL_PML4, va) {
                invlpg(va);
            }
        }
        if pages != 0 {
            smp_tlb_shootdown();
        }
        0
    }
}

#[no_mangle]
pub extern "C" fn vmm_unmap_range_in(pml4: *mut u64, virt: u64, pages: u32) -> i32 {
    unsafe {
        if pml4.is_null() || pml4 == KERNEL_PML4 {
            return vmm_unmap_range(virt, pages);
        }
        let mut any = false;
        for n in 0..pages {
            let va = virt + n as u64 * 4096;
            // unmap_walk não diz se havia folha: relê pt_i antes.
            let pml4_i = ((va >> 39) & 0x1FF) as usize;
            let pdpt_i = ((va >> 30) & 0x1FF) as usize;
            let pd_i = ((va >> 21) & 0x1FF) as usize;
            let pt_i = ((va >> 12) & 0x1FF) as usize;
            let pml4e = pml4.add(pml4_i).read();
            if pml4e & FLAG_PRESENT == 0 {
                continue;
            }
            let pdpt = (pml4e & PTE_ADDR_MASK) as *mut u64;
            let pdpte = pdpt.add(pdpt_i).read();
            if pdpte & FLAG_PRESENT == 0 {
                continue;
            }
            let pd = (pdpte & PTE_ADDR_MASK) as *mut u64;
            let pde = pd.add(pd_i).read();
            if pde & FLAG_PRESENT == 0 || pde & (1 << 7) != 0 {
                continue;
            }
            let pt = (pde & PTE_ADDR_MASK) as *mut u64;
            if pt.add(pt_i).read() & FLAG_PRESENT != 0 {
                pt.add(pt_i).write(0);
                any = true;
            }
        }
        if any {
            smp_tlb_shootdown();
        }
        0
    }
}

/// Libera páginas de processo encerrado: só desce em tabelas
/// PRIV e só libera folhas com phys != virt (identidade não).
#[no_mangle]
pub extern "C" fn vmm_release_user_pml4(pml4: *mut u64) {
    unsafe {
        if pml4.is_null() || pml4 == KERNEL_PML4 {
            return;
        }
        let e0 = pml4.read();
        if e0 & FLAG_PRESENT != 0 {
            let pdpt = (e0 & PTE_ADDR_MASK) as *mut u64;
            for pdpti in 0..512 {
                let pe = pdpt.add(pdpti).read();
                if pe & FLAG_PRESENT == 0 || pe & PRIV_BIT == 0 {
                    continue;
                }
                let pd = (pe & PTE_ADDR_MASK) as *mut u64;
                for pdi in 0..512 {
                    let pde = pd.add(pdi).read();
                    if pde & FLAG_PRESENT == 0 || pde & (1 << 7) != 0 || pde & PRIV_BIT == 0 {
                        continue;
                    }
                    let pt = (pde & PTE_ADDR_MASK) as *mut u64;
                    for pti in 0..512 {
                        let le = pt.add(pti).read();
                        if le & FLAG_PRESENT == 0 {
                            continue;
                        }
                        let va = ((pdpti as u64) << 30) | ((pdi as u64) << 21) | ((pti as u64) << 12);
                        let phys = le & PTE_ADDR_MASK;
                        // Arena IronGFX [0x10000000,0x40000000): páginas
                        // do winbuf (kernel), nunca liberar aqui.
                        if va >= 0x1000_0000 && va < 0x4000_0000 {
                            continue;
                        }
                        if phys != va {
                            pmm::free_page_rust(phys as *mut u8);
                        }
                    }
                    pmm::free_page_rust(pt as *mut u8);
                }
                pmm::free_page_rust(pd as *mut u8);
            }
            pmm::free_page_rust(pdpt as *mut u8);
        }
        pmm::free_page_rust(pml4 as *mut u8);
    }
}

#[no_mangle]
pub extern "C" fn vmm_get_cr3() -> u64 {
    read_cr3()
}

#[no_mangle]
pub extern "C" fn vmm_virt_to_phys_in(pml4: *mut u64, virt: u64) -> u64 {
    if pml4.is_null() {
        return 0;
    }
    let pml4_i = ((virt >> 39) & 0x1FF) as usize;
    let pdpt_i = ((virt >> 30) & 0x1FF) as usize;
    let pd_i = ((virt >> 21) & 0x1FF) as usize;
    let pt_i = ((virt >> 12) & 0x1FF) as usize;
    let off = virt & 0xFFF;
    unsafe {
        let mut e = pml4.add(pml4_i).read();
        if e & FLAG_PRESENT == 0 {
            return 0;
        }
        let pdpt = (e & PTE_ADDR_MASK) as *mut u64;
        e = pdpt.add(pdpt_i).read();
        if e & FLAG_PRESENT == 0 {
            return 0;
        }
        if e & (1 << 7) != 0 {
            return (e & 0x000F_FFFC_0000_0000) | (virt & 0x3FFF_FFFF);
        }
        let pd = (e & PTE_ADDR_MASK) as *mut u64;
        e = pd.add(pd_i).read();
        if e & FLAG_PRESENT == 0 {
            return 0;
        }
        if e & (1 << 7) != 0 {
            return (e & 0x000F_FFFF_FFE0_0000) | (virt & 0x1F_FFFF);
        }
        let pt = (e & PTE_ADDR_MASK) as *mut u64;
        e = pt.add(pt_i).read();
        if e & FLAG_PRESENT == 0 {
            return 0;
        }
        (e & PTE_ADDR_MASK) | off
    }
}

#[no_mangle]
pub extern "C" fn vmm_virt_to_phys(virt: u64) -> u64 {
    vmm_virt_to_phys_in(unsafe { KERNEL_PML4 }, virt)
}

#[no_mangle]
pub extern "C" fn vmm_map_mmio(phys: u64, size: u64) -> i32 {
    let start = phys & !(PAGE_SIZE - 1);
    let end = (phys + size + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let mut p = start;
    while p < end {
        if vmm_map_page(p, p, FLAG_PRESENT | FLAG_WRITE) != 0 {
            return -1;
        }
        p += PAGE_SIZE;
    }
    0
}

#[no_mangle]
pub extern "C" fn vmm_map_wc(phys: u64, size: u64) -> i32 {
    if !unsafe { PAT_WC_ENABLED } {
        return -1;
    }
    let start = phys & !(PAGE_SIZE - 1);
    let end = (phys + size + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    let mut p = start;
    while p < end {
        if vmm_map_page(p, p, FLAG_PRESENT | FLAG_WRITE | FLAG_PWT) != 0 {
            return -1;
        }
        p += PAGE_SIZE;
    }
    0
}

#[no_mangle]
pub extern "C" fn vmm_kernel_pml4() -> *mut u64 {
    unsafe { KERNEL_PML4 }
}

unsafe fn clone_table_level(src: *mut u64) -> *mut u64 {
    let dst = pmm::alloc_page_rust() as *mut u64;
    if dst.is_null() {
        return core::ptr::null_mut();
    }
    kstring::memcpy(dst as *mut u8, src as *const u8, PAGE_SIZE as usize);
    dst
}

unsafe fn clone_user_pt(pd2: *mut u64, pd_idx: usize, pml4_i: usize, pdpti: usize) {
    let pde = pd2.add(pd_idx).read();
    if pde & FLAG_PRESENT == 0 || pde & (1 << 7) != 0 {
        return;
    }
    let pt = (pde & PTE_ADDR_MASK) as *mut u64;
    let pt2 = clone_table_level(pt);
    if pt2.is_null() {
        return;
    }
    for i in 0..512usize {
        let leaf = pt2.add(i).read();
        if leaf & FLAG_PRESENT == 0 { continue; }
        if leaf & FLAG_WRITE != 0 {
            let phys = leaf & PTE_ADDR_MASK;
            let va = ((pml4_i as u64) << 39) | ((pdpti as u64) << 30) | ((pd_idx as u64) << 21) | ((i as u64) << 12);
            if phys != va {
                // Página de usuário (phys!=va): COW para fork futuro.
                pt2.add(i).write((leaf & !FLAG_WRITE) | PRIV_BIT);
            }
            // phys == va: identity-map do kernel, preserva flags originais (inclusive WRITE).
        }
    }
    pd2.add(pd_idx).write((pt2 as u64 & PTE_ADDR_MASK) | (pde & 0xFFF) | PRIV_BIT);
}

#[no_mangle]
pub extern "C" fn vmm_new_user_pml4() -> *mut u64 {
    unsafe {
        let kp = KERNEL_PML4;
        let pml4 = pmm::alloc_page_rust() as *mut u64;
        if pml4.is_null() {
            return core::ptr::null_mut();
        }
        kstring::memset(pml4 as *mut u8, 0, PAGE_SIZE as usize);
        for i in 256..512 {
            pml4.add(i).write(kp.add(i).read());
        }
        for i in 0..256usize {
            let e = kp.add(i).read();
            if e & FLAG_PRESENT == 0 {
                pml4.add(i).write(0);
                continue;
            }
            if i != 0 {
                pml4.add(i).write(e);
                continue;
            }
            let pdpt = (e & PTE_ADDR_MASK) as *mut u64;
            let pdpt2 = clone_table_level(pdpt);
            if pdpt2.is_null() {
                pml4.add(i).write(e);
                continue;
            }
            for pdpti in 0..4usize {
                let pe = pdpt2.add(pdpti).read();
                if pe & FLAG_PRESENT == 0 || pe & (1 << 7) != 0 {
                    continue;
                }
                let pd = (pe & PTE_ADDR_MASK) as *mut u64;
                let pd2 = clone_table_level(pd);
                if pd2.is_null() {
                    continue;
                }
                if pdpti == 0 {
                    // ELF em 0x1000000 = PD index 8; clona 0..15.
                    for k in 0..16 {
                        clone_user_pt(pd2, k, i, pdpti);
                    }
                } else if pdpti == 1 {
                    clone_user_pt(pd2, 508, i, pdpti);
                    clone_user_pt(pd2, 509, i, pdpti);
                    clone_user_pt(pd2, 510, i, pdpti);
                    clone_user_pt(pd2, 511, i, pdpti);
                }
                pdpt2.add(pdpti).write((pd2 as u64 & PTE_ADDR_MASK) | (pe & 0xFFF) | PRIV_BIT);
            }
            pml4.add(i).write((pdpt2 as u64 & PTE_ADDR_MASK) | (e & 0xFFF) | PRIV_BIT);
        }
        pml4
    }
}

#[no_mangle]
pub extern "C" fn vmm_switch_pml4(pml4: *mut u64) {
    if pml4.is_null() {
        return;
    }
    unsafe {
        // Garante que o espaço superior (kernel) esteja mapeado no PML4 do processo.
        if !KERNEL_PML4.is_null() {
            for i in 256..512 {
                let ke = KERNEL_PML4.add(i).read();
                if ke & FLAG_PRESENT != 0 {
                    pml4.add(i).write(ke);
                }
            }
        }
        for i in 0..256 {
            let e = pml4.add(i).read();
            if e & FLAG_PRESENT != 0 {
                pml4.add(i).write(e | FLAG_USER);
            }
        }
        write_cr3(pml4 as u64);
    }
}
