//! VMM do kernel (porta de vmm.c): page tables x86-64 de 4 níveis,
//! identidade estendida acima de 4GB, split de huge pages, clones
//! de PML4 por processo com tabelas privadas (COW por bit 52).

use crate::kstring;
use crate::pmm;
use crate::serial;
use core::arch::asm;
use core::sync::atomic::{AtomicU32, Ordering};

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

// ---- DIAG-HEAP: throttle de log do fallthrough do COW (H2) ----
// Padrão do crate (cf. heap.rs/pmm.rs): 1ª ocorrência sempre, depois
// 1 a cada DIAG_LOG_EVERY; `n` = contagem cumulativa.
const DIAG_LOG_EVERY: u32 = 100;
static VMM_COW_FAIL_SEEN: AtomicU32 = AtomicU32::new(0);

fn vmm_diag_gate(counter: &AtomicU32, every: u32) -> u32 {
    let n = counter.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if n == 1 || n % every == 0 { n } else { 0 }
}

fn vmm_write_hex(v: u64) {
    let mut digs = [0u8; 19];
    digs[0] = b'0';
    digs[1] = b'x';
    let mut n = v;
    let mut i = 0usize;
    while i < 16 {
        let d = (n & 0xF) as u8;
        digs[2 + 15 - i] = if d < 10 { b'0' + d } else { b'A' + (d - 10) };
        n >>= 4;
        i += 1;
    }
    digs[18] = 0;
    serial::swrite(digs.as_ptr());
}

pub(crate) fn diag_pml4_log(tag: *const u8, cr3: u64, e0: u64) {
    serial::swrite(b"[KLOG] DIAG-PML4 \0".as_ptr());
    serial::swrite(tag);
    serial::swrite(b" cr3=\0".as_ptr());
    vmm_write_hex(cr3);
    serial::swrite(b" pml4[0]=\0".as_ptr());
    vmm_write_hex(e0);
    serial::swrite(b"\n\0".as_ptr());
}

fn vmm_write_dec(mut v: u64) {
    let mut tmp = [0u8; 20];
    let mut n = 0usize;
    if v == 0 {
        tmp[0] = b'0';
        n = 1;
    }
    while v > 0 {
        tmp[n] = b'0' + (v % 10) as u8;
        n += 1;
        v /= 10;
    }
    let mut out = [0u8; 21];
    for i in 0..n {
        out[i] = tmp[n - 1 - i];
    }
    out[n] = 0;
    serial::swrite(out.as_ptr());
}

extern "C" {
    fn smp_tlb_shootdown();
    static _stext: u8;
    static _etext: u8;
    static _srodata: u8;
    static _erodata: u8;
    static _sgot: u8;
    static _egot: u8;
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

/// `pml4`/`va`/`nivel` só servem ao log de diagnóstico do COW (H2).
unsafe fn ensure_table(
    table: *mut u64,
    idx: u16,
    flags: u64,
    cow: bool,
    pml4: *mut u64,
    va: u64,
    nivel: u32,
) -> *mut u64 {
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
                // DIAG-HEAP (H2): alloc da cópia COW falhou; o fallthrough
                // abaixo devolve a tabela do KERNEL como se fosse privada —
                // escritas seguintes do kernel vão parar na tabela do
                // kernel (candidato a escritor que corrompe o heap).
                let n = vmm_diag_gate(&VMM_COW_FAIL_SEEN, DIAG_LOG_EVERY);
                if n != 0 {
                    serial::swrite(b"[KLOG] VMM: COW sem tabela (alloc falhou) pml4=\0".as_ptr());
                    vmm_write_hex(pml4 as u64);
                    serial::swrite(b" va=\0".as_ptr());
                    vmm_write_hex(va);
                    serial::swrite(b" nivel=\0".as_ptr());
                    vmm_write_dec(nivel as u64);
                    serial::swrite(b" n=\0".as_ptr());
                    vmm_write_dec(n as u64);
                    serial::swrite(b"\n\0".as_ptr());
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
        // Estender a identidade para a RAM acima de 4 GiB (2MiB): topo fisico.
        let total = pmm::pmm_phys_limit();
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

/// Liga CR0.WP (bit 16) para que escritas de ring0 respeitem PTE com W=0.
/// BSP chama em vmm_protect_kernel_ro (antes do SMP); cada AP chama em
/// ap_main (CR0 e por CPU).
pub(crate) fn vmm_enable_wp() {
    let mut cr0: u64;
    unsafe {
        asm!("mov {v}, cr0", v = out(reg) cr0, options(nostack));
        if cr0 & (1 << 16) == 0 {
            cr0 |= 1 << 16;
            asm!("mov cr0, {v}", v = in(reg) cr0, options(nostack));
        }
    }
}

/// Percorre [start,end) paginado e reescreve cada folha 4K com PRESENT
/// apenas (sem FLAG_WRITE), dividindo huge pages 2MiB via map_page_in_raw.
unsafe fn protect_ro_range(pml4: *mut u64, start: u64, end: u64) -> bool {
    if end <= start {
        return true;
    }
    let mut va = start & !(PAGE_SIZE - 1);
    let end_page = (end + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
    while va < end_page {
        if unsafe { map_page_in_raw(pml4, va, va, FLAG_PRESENT) } != 0 {
            return false;
        }
        va += PAGE_SIZE;
    }
    true
}

/// Torna .text/.rodata/.got do kernel somente-leitura por pagina 4K.
/// Chamado em kmain logo apos vmm_init, antes de heap/SMP/PML4 de usuario.
/// O identity de .data/.bss/pilha/page tables/0x7000 (trampolim AP) segue W.
#[no_mangle]
pub extern "C" fn vmm_protect_kernel_ro() {
    unsafe {
        let pml4 = KERNEL_PML4;
        if pml4.is_null() {
            serial::swrite(b"[KLOG] VMM: RO kernel falhou (PML4 nulo)\n\0".as_ptr());
            return;
        }
        let st = core::ptr::addr_of!(_stext) as u64;
        let et = core::ptr::addr_of!(_etext) as u64;
        let sr = core::ptr::addr_of!(_srodata) as u64;
        let er = core::ptr::addr_of!(_erodata) as u64;
        let sg = core::ptr::addr_of!(_sgot) as u64;
        let eg = core::ptr::addr_of!(_egot) as u64;
        let ok_t = protect_ro_range(pml4, st, et);
        let ok_r = protect_ro_range(pml4, sr, er);
        let ok_g = protect_ro_range(pml4, sg, eg);
        write_cr3(read_cr3());
        vmm_enable_wp();
        smp_tlb_shootdown();
        if ok_t && ok_r && ok_g {
            serial::swrite(
                b"[KLOG] VMM: .text/.rodata/.got RO (4K, CR0.WP=1)\n\0".as_ptr(),
            );
        } else {
            serial::swrite(b"[KLOG] VMM: RO kernel incompleto\n\0".as_ptr());
        }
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
        let pdpt = ensure_table(pml4, pml4_i, flags, cow, pml4, virt, 3);
        if pdpt.is_null() {
            return -1;
        }
        let pd = ensure_table(pdpt, pdpt_i, flags, cow, pml4, virt, 2);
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
        let pt = ensure_table(pd, pd_i, flags, cow, pml4, virt, 1);
        if pt.is_null() {
            return -1;
        }
        let fl = flags & (FLAG_PRESENT | FLAG_WRITE | FLAG_USER | FLAG_PWT | FLAG_PCD | FLAG_PAT | FLAG_NX);
        pt.add(pt_i as usize).write((phys & PTE_ADDR_MASK) | fl);
        // Promove dono p/ USER_PAGES somente em VA de usuario normal; a arena
        // FX [0x10000000,0x40000000) mapeia winbufs do kernel (dono KERNEL,
        // liberados por pmm_free_page), entao nao pode ser promovida aqui.
        let is_fx_arena = virt >= 0x1000_0000 && virt < 0x4000_0000;
        if pml4 != KERNEL_PML4 && (fl & FLAG_USER) != 0 && !is_fx_arena {
            crate::pmm::pmm_set_owner((phys & PTE_ADDR_MASK) / PAGE_SIZE, crate::pmm::OWNER_USER_PAGES);
        }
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
static VMM_RELEASE_BAD: AtomicU32 = AtomicU32::new(0);

fn vmm_release_bad_log(where_: *const u8, va: u64, ent: u64) {
    let n = vmm_diag_gate(&VMM_RELEASE_BAD, DIAG_LOG_EVERY);
    if n != 0 {
        serial::swrite(b"[KLOG] VMM: release entrada invalida \0".as_ptr());
        serial::swrite(where_);
        serial::swrite(b" va=\0".as_ptr());
        vmm_write_hex(va);
        serial::swrite(b" ent=\0".as_ptr());
        vmm_write_hex(ent);
        serial::swrite(b" n=\0".as_ptr());
        vmm_write_dec(n as u64);
        serial::swrite(b"\n\0".as_ptr());
    }
}

#[no_mangle]
pub extern "C" fn vmm_release_user_pml4(pml4: *mut u64) {
    unsafe {
        if pml4.is_null() || pml4 == KERNEL_PML4 {
            return;
        }
        let pml4_phys = pml4 as u64;
        if !phys_table_ok(pml4_phys) {
            vmm_release_bad_log(b"pml4\0".as_ptr(), pml4_phys, 0);
            return;
        }
        let e0 = pml4.read();
        diag_pml4_log(b"release\0".as_ptr(), pml4 as u64, e0);
        if e0 & FLAG_PRESENT != 0 {
            let pdpt_phys = e0 & PTE_ADDR_MASK;
            if !phys_table_ok(pdpt_phys) {
                vmm_release_bad_log(b"pdpt\0".as_ptr(), pml4_phys, e0);
                return;
            }
            let pdpt = pdpt_phys as *mut u64;
            for pdpti in 0..512usize {
                let pe = pdpt.add(pdpti).read();
                if pe & FLAG_PRESENT == 0 || pe & PRIV_BIT == 0 || pe & (1 << 7) != 0 {
                    continue;
                }
                let pd_phys = pe & PTE_ADDR_MASK;
                if !phys_table_ok(pd_phys) {
                    vmm_release_bad_log(b"pd\0".as_ptr(), (pdpti as u64) << 30, pe);
                    continue;
                }
                let pd = pd_phys as *mut u64;
                for pdi in 0..512usize {
                    let pde = pd.add(pdi).read();
                    if pde & FLAG_PRESENT == 0 || pde & (1 << 7) != 0 || pde & PRIV_BIT == 0 {
                        continue;
                    }
                    let pt_phys = pde & PTE_ADDR_MASK;
                    if !phys_table_ok(pt_phys) {
                        vmm_release_bad_log(b"pt\0".as_ptr(), ((pdpti as u64) << 30) | ((pdi as u64) << 21), pde);
                        continue;
                    }
                    let pt = pt_phys as *mut u64;
                    for pti in 0..512usize {
                        let le = pt.add(pti).read();
                        if le & FLAG_PRESENT == 0 {
                            continue;
                        }
                        let va = ((pdpti as u64) << 30) | ((pdi as u64) << 21) | ((pti as u64) << 12);
                        let phys = le & PTE_ADDR_MASK;
                        // Folhas de identidade do kernel (phys == va) nao pertencem
                        // ao processo: sao puladas antes do range check/log. O split
                        // de huge identity no topo da pilha cria uma PT privada com
                        // 511 folhas de identidade acima de pmm_phys_limit (regiao
                        // reservada no topo do mmap), que nao sao owned pelo PML4.
                        if phys == va {
                            continue;
                        }
                        if va >= 0x1000_0000 && va < 0x4000_0000 {
                            continue;
                        }
                        if !phys_range_ok(phys) {
                            vmm_release_bad_log(b"leaf\0".as_ptr(), va, le);
                            continue;
                        }
                        crate::pmm::free_pages_owned(
                            phys as *mut u8, 1, crate::pmm::OWNER_USER_PAGES);
                    }
                    crate::pmm::free_pages_owned(pt as *mut u8, 1, crate::pmm::OWNER_KERNEL);
                }
                crate::pmm::free_pages_owned(pd as *mut u8, 1, crate::pmm::OWNER_KERNEL);
            }
            crate::pmm::free_pages_owned(pdpt as *mut u8, 1, crate::pmm::OWNER_KERNEL);
        }
        crate::pmm::free_pages_owned(pml4 as *mut u8, 1, crate::pmm::OWNER_KERNEL);
    }
}

#[no_mangle]
pub extern "C" fn vmm_get_cr3() -> u64 {
    read_cr3()
}

/// Endereco fisico dentro da RAM conhecida do PMM e canonico no espaco
/// baixo (total do PMM e limitado a 64 GiB no init). Huge pages podem ter
/// base 0; ponteiros de tabela/folha nao podem ser nulos.
fn phys_range_ok(addr: u64) -> bool {
    let total = pmm::pmm_phys_limit();
    (addr & 0xFFF) == 0
        && addr < total
        && addr < 0x0000_8000_0000_0000
}

fn phys_table_ok(addr: u64) -> bool {
    addr != 0 && phys_range_ok(addr)
}

#[no_mangle]
pub extern "C" fn vmm_virt_to_phys_in(pml4: *mut u64, virt: u64) -> u64 {
    if pml4.is_null() || !phys_table_ok(pml4 as u64) {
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
        let pdpt_phys = e & PTE_ADDR_MASK;
        if !phys_table_ok(pdpt_phys) {
            return 0;
        }
        let pdpt = pdpt_phys as *mut u64;
        e = pdpt.add(pdpt_i).read();
        if e & FLAG_PRESENT == 0 {
            return 0;
        }
        if e & (1 << 7) != 0 {
            let base = e & 0x000F_FFFC_0000_0000;
            if !phys_range_ok(base) {
                return 0;
            }
            return base | (virt & 0x3FFF_FFFF);
        }
        let pd_phys = e & PTE_ADDR_MASK;
        if !phys_table_ok(pd_phys) {
            return 0;
        }
        let pd = pd_phys as *mut u64;
        e = pd.add(pd_i).read();
        if e & FLAG_PRESENT == 0 {
            return 0;
        }
        if e & (1 << 7) != 0 {
            let base = e & 0x000F_FFFF_FFE0_0000;
            if !phys_range_ok(base) {
                return 0;
            }
            return base | (virt & 0x1F_FFFF);
        }
        let pt_phys = e & PTE_ADDR_MASK;
        if !phys_table_ok(pt_phys) {
            return 0;
        }
        let pt = pt_phys as *mut u64;
        e = pt.add(pt_i).read();
        if e & FLAG_PRESENT == 0 {
            return 0;
        }
        let leaf = e & PTE_ADDR_MASK;
        if !phys_table_ok(leaf) {
            return 0;
        }
        leaf | off
    }
}

/// Retorna true se a página virtual está mapeada e acessível em ring3
/// (FLAG_USER em todos os níveis). Usado para validar ponteiros de syscalls
/// vindos de userland e impedir que o kernel leia/escreva em memória de kernel
/// (ex.: .text) por engano ou por ponteiro malicioso.
#[no_mangle]
pub extern "C" fn vmm_virt_is_user_in(pml4: *mut u64, virt: u64) -> bool {
    if pml4.is_null() || !phys_table_ok(pml4 as u64) {
        return false;
    }
    let pml4_i = ((virt >> 39) & 0x1FF) as usize;
    let pdpt_i = ((virt >> 30) & 0x1FF) as usize;
    let pd_i = ((virt >> 21) & 0x1FF) as usize;
    let pt_i = ((virt >> 12) & 0x1FF) as usize;
    unsafe {
        let e = pml4.add(pml4_i).read();
        if e & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER) {
            return false;
        }
        let pdpt_phys = e & PTE_ADDR_MASK;
        if !phys_table_ok(pdpt_phys) {
            return false;
        }
        let pdpt = pdpt_phys as *mut u64;
        let e = pdpt.add(pdpt_i).read();
        if e & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER) {
            return false;
        }
        if e & (1 << 7) != 0 {
            let base = e & 0x000F_FFFC_0000_0000;
            return phys_range_ok(base); // 1GiB huge page
        }
        let pd_phys = e & PTE_ADDR_MASK;
        if !phys_table_ok(pd_phys) {
            return false;
        }
        let pd = pd_phys as *mut u64;
        let e = pd.add(pd_i).read();
        if e & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER) {
            return false;
        }
        if e & (1 << 7) != 0 {
            let base = e & 0x000F_FFFF_FFE0_0000;
            return phys_range_ok(base); // 2MiB huge page
        }
        let pt_phys = e & PTE_ADDR_MASK;
        if !phys_table_ok(pt_phys) {
            return false;
        }
        let pt = pt_phys as *mut u64;
        let e = pt.add(pt_i).read();
        if e & (FLAG_PRESENT | FLAG_USER) != (FLAG_PRESENT | FLAG_USER) {
            return false;
        }
        phys_table_ok(e & PTE_ADDR_MASK)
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
        diag_pml4_log(b"new\0".as_ptr(), pml4 as u64, pml4.read());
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

// =====================================================================
// Primitivas de memória anônima (preparação para mmap/munmap/OOM):
//   - vmm_map_anon:          mapeia região anônima zeroada em user.
//   - vmm_unmap_user_range:  desmapeia/libera range (só folhas próprias).
//   - vmm_rss_pages:         RSS do espaço usuário em páginas.
//   - vmm_oom_check:         rss+extra vs limite e páginas livres do PMM.
// Layout de user (elfexec/sched/syscall): ELF ~0x1000000 (16MB),
// arena IronGFX [0x10000000,0x40000000), heap/sbrk [0x40000000,
// 0x7F800000), pilha top 0x80000000. A faixa de mmap anônimo usa o
// vão [64MB, 256MB) para não colidir com nada acima.
// =====================================================================

const PROT_READ: u32 = 1;
const PROT_WRITE: u32 = 2;
const PROT_EXEC: u32 = 4;

const MMAP_BASE: u64 = 0x0400_0000;          // 64MB: logo após ELF/apps.
const MMAP_END: u64 = 0x1000_0000;           // 256MB: início da arena FX.
const MMAP_MAX_LEN: u64 = 64 * 1024 * 1024;  // teto 64MiB por mmap.
const USER_MAX: u64 = 0x0000_8000_0000;      // pilha user termina aqui.

/// Cursor estático de alocação (single-threaded por vez; mmap é raro).
static mut MMAP_CURSOR: u64 = MMAP_BASE;

/// Limpa a folha PT de `va` em `pml4` e retorna o phys mapeado (0 se
/// ausente/huge). Não toca em tabelas intermediárias.
unsafe fn user_pt_clear(pml4: *mut u64, va: u64) -> u64 {
    unsafe {
        let pml4_i = ((va >> 39) & 0x1FF) as usize;
        let pdpt_i = ((va >> 30) & 0x1FF) as usize;
        let pd_i = ((va >> 21) & 0x1FF) as usize;
        let pt_i = ((va >> 12) & 0x1FF) as usize;
        let pml4e = pml4.add(pml4_i).read();
        if pml4e & FLAG_PRESENT == 0 {
            return 0;
        }
        let pdpt = (pml4e & PTE_ADDR_MASK) as *mut u64;
        let pdpte = pdpt.add(pdpt_i).read();
        if pdpte & FLAG_PRESENT == 0 {
            return 0;
        }
        let pd = (pdpte & PTE_ADDR_MASK) as *mut u64;
        let pde = pd.add(pd_i).read();
        if pde & FLAG_PRESENT == 0 || pde & (1 << 7) != 0 {
            return 0; // huge page: não desmapeia por aqui.
        }
        let pt = (pde & PTE_ADDR_MASK) as *mut u64;
        let le = pt.add(pt_i).read();
        if le & FLAG_PRESENT == 0 {
            return 0;
        }
        pt.add(pt_i).write(0);
        le & PTE_ADDR_MASK
    }
}

/// A true se [va, va+PAGE_SIZE) tem folha presente em `pml4`.
unsafe fn user_pt_present(pml4: *mut u64, va: u64) -> bool {
    unsafe {
        let pml4_i = ((va >> 39) & 0x1FF) as usize;
        let pdpt_i = ((va >> 30) & 0x1FF) as usize;
        let pd_i = ((va >> 21) & 0x1FF) as usize;
        let pt_i = ((va >> 12) & 0x1FF) as usize;
        let pml4e = pml4.add(pml4_i).read();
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
        pt.add(pt_i).read() & FLAG_PRESENT != 0
    }
}

/// true se a região reservada [va, va+len) intersecta arena FX,
/// heap/sbrk ou pilha (nunca alocar mmap anônimo neles).
fn anon_region_reserved(va: u64, len: u64) -> bool {
    // Arena IronGFX: [0x10000000, 0x40000000).
    if va < 0x4000_0000 && va + len > 0x1000_0000 {
        return true;
    }
    // Heap (0x40000000) e acima até o topo da pilha (0x80000000).
    if va >= 0x4000_0000 && va < USER_MAX {
        return true;
    }
    va + len > USER_MAX
}

/// Mapeia `len` bytes (arredondados para páginas) de memória anônima
/// zeroada no espaço de usuário `pml4`.
///
/// - `addr_hint == 0`: procura faixa livre a partir de `MMAP_CURSOR`
///   (vão [64MB,256MB)), pulando páginas já presentes.
/// - `addr_hint != 0`: respeita o hint se for página alinhada, livre
///   e fora das regiões reservadas; senão -1.
/// - `prot`: PROT_READ/WRITE/EXEC; nunca W+X (retorna -1). PROT_EXEC
///   limpa NX; páginas são sempre USER.
/// - Retorna o VA base (>=0) ou -1; em falha parcial faz rollback
///   total (desmapeia e libera os frames já alocados).
#[no_mangle]
pub extern "C" fn vmm_map_anon(pml4: *mut u64, addr_hint: u64, len: u64, prot: u32) -> i64 {
    unsafe {
        if pml4.is_null() || pml4 == KERNEL_PML4 || len == 0 {
            return -1;
        }
        if len > MMAP_MAX_LEN {
            return -1;
        }
        let prot = prot & (PROT_READ | PROT_WRITE | PROT_EXEC);
        if prot == 0 {
            return -1; // sem permissão: nada a mapear.
        }
        if prot & (PROT_WRITE | PROT_EXEC) == (PROT_WRITE | PROT_EXEC) {
            return -1; // W^X: nunca WRITE+EXEC juntos.
        }
        let npages = (len + PAGE_SIZE - 1) / PAGE_SIZE;
        let mut flags = FLAG_PRESENT | FLAG_USER | FLAG_NX;
        if prot & PROT_WRITE != 0 {
            flags |= FLAG_WRITE;
        }
        if prot & PROT_EXEC != 0 {
            flags &= !FLAG_NX;
        }
        // Escolhe a faixa base.
        let start: u64;
        if addr_hint != 0 {
            if addr_hint & (PAGE_SIZE - 1) != 0 || anon_region_reserved(addr_hint, npages * PAGE_SIZE)
            {
                return -1;
            }
            let mut ok = true;
            for i in 0..npages {
                if user_pt_present(pml4, addr_hint + i * PAGE_SIZE) {
                    ok = false;
                    break;
                }
            }
            if !ok {
                return -1; // faixa ocupada: hint não respeitado.
            }
            start = addr_hint;
        } else {
            // Varredura linear no vão [MMAP_BASE, MMAP_END), a partir do
            // cursor estático; uma segunda passada cobre runs que cruzam
            // o fim do vão. Duas passagens no máximo (termina sempre).
            let mut va = if MMAP_CURSOR < MMAP_END { MMAP_CURSOR } else { MMAP_BASE };
            let mut found = 0u64;
            let mut pass = 0u32;
            'scan: loop {
                while va < MMAP_END {
                    if !user_pt_present(pml4, va) {
                        found += 1;
                        if found == npages {
                            start = va - (npages - 1) * PAGE_SIZE;
                            break 'scan;
                        }
                    } else {
                        found = 0;
                    }
                    va += PAGE_SIZE;
                }
                pass += 1;
                if pass >= 2 {
                    return -1; // sem faixa livre no vão.
                }
                va = MMAP_BASE;
                found = 0;
            }
            MMAP_CURSOR = (start + npages * PAGE_SIZE).min(MMAP_END);
        }
        // Aloca e mapeia página a página (alloc_page_rust já zera).
        let base = start;
        let mut mapped = 0u64;
        let mut i = 0u64;
        while i < npages {
            let pg = pmm::alloc_page_rust();
            if pg.is_null() {
                break;
            }
            if map_page_in_raw(pml4, base + i * PAGE_SIZE, pg as u64, flags) != 0 {
                crate::pmm::free_pages_owned(pg, 1, crate::pmm::OWNER_KERNEL);
                break;
            }
            mapped += 1;
            i += 1;
        }
        if mapped != npages {
            // Rollback total: limpa PTEs e libera os frames já alocados.
            for k in 0..mapped {
                let phys = user_pt_clear(pml4, base + k * PAGE_SIZE);
                if phys != 0 {
                    let own = if flags & FLAG_USER != 0 { crate::pmm::OWNER_USER_PAGES } else { crate::pmm::OWNER_KERNEL };
                    crate::pmm::free_pages_owned(phys as *mut u8, 1, own);
                }
            }
            if addr_hint == 0 {
                // Falha após a escolha da faixa (falta de página no meio):
                // avança o cursor para além do fim da faixa tentada, com o
                // mesmo wrap da arena [64MB,256MB) do caminho de sucesso,
                // para a próxima chamada não repetir a região falhada.
                MMAP_CURSOR = (base + npages * PAGE_SIZE).min(MMAP_END);
            }
            return -1;
        }
        for k in 0..npages {
            invlpg(base + k * PAGE_SIZE);
        }
        smp_tlb_shootdown();
        base as i64
    }
}

/// Desmapeia `len` bytes (arredondados) a partir de `addr` no espaço
/// de usuário `pml4`: limpa as PTEs folha e libera os frames físicos,
/// seguindo o padrão de vmm_release_user_pml4 — só libera folha com
/// phys != va (identity-map do kernel fica) e nunca toca a arena FX
/// [0x10000000,0x40000000). Sem refcount: folhas COW (clones de
/// fork, phys != va) são liberadas junto; o chamador não deve
/// munmap-parcial de regiões compartilhadas. Huge pages e tabelas
/// intermediárias não são liberadas. Retorna 0 ok / -1 erro.
#[no_mangle]
pub extern "C" fn vmm_unmap_user_range(pml4: *mut u64, addr: u64, len: u64) -> i32 {
    unsafe {
        if pml4.is_null() || pml4 == KERNEL_PML4 || len == 0 {
            return -1;
        }
        let start = addr & !(PAGE_SIZE - 1);
        if anon_region_reserved(start, len) {
            return -1; // pilha/heap/arena FX: fora da política.
        }
        let npages = ((addr + len) - start + PAGE_SIZE - 1) / PAGE_SIZE;
        let cur_cr3 = read_cr3() & PTE_ADDR_MASK;
        let mine = (pml4 as u64 & PTE_ADDR_MASK) == cur_cr3;
        let mut any = false;
        for k in 0..npages {
            let va = start + k * PAGE_SIZE;
            let phys = user_pt_clear(pml4, va);
            if phys == 0 {
                continue;
            }
            any = true;
            if phys != va && !(va >= 0x1000_0000 && va < 0x4000_0000) {
                crate::pmm::free_pages_owned(phys as *mut u8, 1, crate::pmm::OWNER_USER_PAGES);
            }
            if mine {
                invlpg(va);
            }
        }
        if any {
            smp_tlb_shootdown();
        }
        0
    }
}

/// Conta o RSS do espaço usuário em páginas: varre PML4[0..256]
/// (metade baixa, onde vive user), contando folhas presentes com
/// phys != va (exclui identity-map do kernel). Huge pages 2MiB
/// próprias contam 512 páginas. PML4 do kernel retorna 0.
#[no_mangle]
pub extern "C" fn vmm_rss_pages(pml4: *mut u64) -> u64 {
    unsafe {
        if pml4.is_null() || pml4 == KERNEL_PML4 {
            return 0;
        }
        let mut rss = 0u64;
        for pml4_i in 0..256usize {
            let pe = pml4.add(pml4_i).read();
            if pe & FLAG_PRESENT == 0 {
                continue;
            }
            let pdpt = (pe & PTE_ADDR_MASK) as *mut u64;
            for pdpti in 0..512usize {
                let pe2 = pdpt.add(pdpti).read();
                if pe2 & FLAG_PRESENT == 0 {
                    continue;
                }
                let pdpt_va = (pml4_i as u64) << 39 | (pdpti as u64) << 30;
                if pe2 & (1 << 7) != 0 {
                    // Huge 1GiB: só conta se não for identity.
                    if (pe2 & PTE_ADDR_MASK) != pdpt_va {
                        rss += 512 * 512;
                    }
                    continue;
                }
                let pd = (pe2 & PTE_ADDR_MASK) as *mut u64;
                for pdi in 0..512usize {
                    let pde = pd.add(pdi).read();
                    if pde & FLAG_PRESENT == 0 {
                        continue;
                    }
                    let pd_va = pdpt_va | (pdi as u64) << 21;
                    if pde & (1 << 7) != 0 {
                        if (pde & PTE_ADDR_MASK) != pd_va {
                            rss += 512;
                        }
                        continue;
                    }
                    let pt = (pde & PTE_ADDR_MASK) as *mut u64;
                    for pti in 0..512usize {
                        let le = pt.add(pti).read();
                        if le & FLAG_PRESENT == 0 {
                            continue;
                        }
                        let va = pd_va | (pti as u64) << 12;
                        if (le & PTE_ADDR_MASK) != va {
                            rss += 1;
                        }
                    }
                }
            }
        }
        rss
    }
}

/// Checagem de OOM para o chamador (política é do chamador: matar a
/// tarefa e/ou retornar ENOMEM). Retorna 1 se o RSS atual de `pml4`
/// + `extra_pages` excede `limit_pages`, OU se o PMM tem menos de
/// `extra_pages` páginas livres; senão 0.
#[no_mangle]
pub extern "C" fn vmm_oom_check(pml4: *mut u64, extra_pages: u64, limit_pages: u64) -> i32 {
    if pml4.is_null() {
        return 1;
    }
    let rss = vmm_rss_pages(pml4);
    if rss.saturating_add(extra_pages) > limit_pages {
        return 1;
    }
    let free_pages = pmm::pmm_free_memory() / PAGE_SIZE;
    if free_pages < extra_pages {
        return 1;
    }
    0
}
