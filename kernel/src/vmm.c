#include <kernel/vmm.h>
#include <kernel/pmm.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/smp.h>

static inline uint64_t rdmsr64(uint32_t msr){ uint32_t lo,hi; __asm__ volatile("rdmsr":"=a"(lo),"=d"(hi):"c"(msr)); return ((uint64_t)hi<<32)|lo; }
static inline void wrmsr64(uint32_t msr,uint64_t val){ uint32_t lo=(uint32_t)val,hi=(uint32_t)(val>>32); __asm__ volatile("wrmsr"::"c"(msr),"a"(lo),"d"(hi)); }

#define PTE_ADDR_MASK 0x000FFFFFFFFFF000ull
#define PAGE_SIZE 4096ull

static uint64_t *kernel_pml4;

static inline uint64_t read_cr3(void) {
    uint64_t v;
    __asm__ volatile ("mov %%cr3, %0" : "=r"(v));
    return v;
}

static inline void write_cr3(uint64_t v) {
    __asm__ volatile ("mov %0, %%cr3" : : "r"(v) : "memory");
}

static inline void invlpg(uint64_t addr) {
    __asm__ volatile ("invlpg (%0)" : : "r"(addr) : "memory");
}

/* Bit 52 (disponivel p/ software): tabela ja privada deste processo.
 * Sem isso, cada map copiava as tabelas de novo (vazando ~3 paginas/mapa). */
#define VMM_PRIV_BIT (1ull << 52)
static uint64_t *ensure_table(uint64_t *table, uint16_t idx, uint64_t flags, int cow) {
    uint64_t entry = table[idx];
    if (entry & VMM_FLAG_PRESENT) {
        uint64_t *child = (uint64_t *)(entry & PTE_ADDR_MASK);
        if (cow && !(entry & VMM_PRIV_BIT)) {
            uint64_t *dst = (uint64_t *)pmm_alloc_page();
            if (dst) {
                memcpy(dst, child, PAGE_SIZE);
                uint64_t ne = ((uint64_t)dst & PTE_ADDR_MASK) | (entry & 0xFFFull) | VMM_PRIV_BIT;
                if ((flags & VMM_FLAG_USER) && !(ne & VMM_FLAG_USER)) ne |= VMM_FLAG_USER;
                ne |= VMM_FLAG_WRITE;
                table[idx] = ne;
                return dst;
            }
        }
        if ((flags & VMM_FLAG_USER) && !(entry & VMM_FLAG_USER))
            table[idx] = entry | VMM_FLAG_USER;
        return child;
    }
    uint64_t *new_table = (uint64_t *)pmm_alloc_page();
    if (!new_table) return 0;
    memset(new_table, 0, PAGE_SIZE);
    table[idx] = ((uint64_t)new_table & PTE_ADDR_MASK) | VMM_FLAG_PRESENT | VMM_FLAG_WRITE | (flags & VMM_FLAG_USER) | (cow ? VMM_PRIV_BIT : 0);
    return new_table;
}

static int pat_wc_enabled;

void vmm_init(void) {
    /* Reuse current CR3 (set up by boot.asm) as kernel PML4 */
    kernel_pml4 = (uint64_t *)(read_cr3() & PTE_ADDR_MASK);
    /* Boot mapeia 0..4 GiB (PDPT[0..3]). Estender a identidade para a
     * RAM acima de 4 GiB (PDPT[4..]) com paginas enormes de 2 MiB. */
    {
        uint64_t total = pmm_total_memory();
        uint64_t *pdpt = (uint64_t *)(kernel_pml4[0] & PTE_ADDR_MASK);
        if (pdpt) {
            for (uint64_t base = 4ULL<<30; base < total; base += 1ULL<<30) {
                int chunk = (int)(base >> 30);
                if (chunk > 511) break;
                if (!(pdpt[chunk] & VMM_FLAG_PRESENT)) {
                    uint64_t *pd = (uint64_t *)pmm_alloc_page();
                    if (!pd) break;
                    memset(pd, 0, PAGE_SIZE);
                    pdpt[chunk] = ((uint64_t)(uintptr_t)pd & PTE_ADDR_MASK) | VMM_FLAG_PRESENT | VMM_FLAG_WRITE;
                }
                uint64_t *pd = (uint64_t *)(pdpt[chunk] & PTE_ADDR_MASK);
                for (int i = 0; i < 512; i++) {
                    uint64_t phys = base + (uint64_t)i * (2ull<<20);
                    if (phys >= total && (phys & ((1ull<<21)-1)) == 0 && phys > total) { /* alem da RAM: nao mapear */ }
                    pd[i] = phys | VMM_FLAG_PRESENT | VMM_FLAG_WRITE | (1ull << 7);
                }
            }
        }
    }
    /* Set PAT entry 1 to WC (1). Default entry 1 is WT (4). */
    uint64_t pat = rdmsr64(0x277);
    pat &= ~((uint64_t)0xFF << 8);
    pat |=  ((uint64_t)0x01 << 8); /* WC */
    wrmsr64(0x277, pat);
    pat_wc_enabled = 1;
    serial_write("[KLOG] VMM inicializado (PAT WC)\n");
}

static int vmm_map_page_in_raw(uint64_t *pml4, uint64_t virt, uint64_t phys, uint64_t flags) {
    if (!pml4) return -1;
    uint16_t pml4_i = (virt >> 39) & 0x1FF;
    uint16_t pdpt_i = (virt >> 30) & 0x1FF;
    uint16_t pd_i   = (virt >> 21) & 0x1FF;
    uint16_t pt_i   = (virt >> 12) & 0x1FF;
    int cow = (pml4 != kernel_pml4 && pml4_i < 256);

    uint64_t *pdpt = ensure_table(pml4, pml4_i, flags, cow);
    if (!pdpt) return -1;
    uint64_t *pd = ensure_table(pdpt, pdpt_i, flags, cow);
    if (!pd) return -1;

    /* Split 2MiB huge page if needed */
    if (pd[pd_i] & VMM_FLAG_PRESENT) {
        uint64_t pde = pd[pd_i];
        if (pde & (1ull << 7)) {
            uint64_t *pt = (uint64_t *)pmm_alloc_page();
            if (!pt) return -1;
            uint64_t base_phys = pde & 0x000FFFFFFFE00000ull;
            uint64_t base_flags = (pde & (0xFFFull | VMM_FLAG_NX)) & ~(1ull << 7);
            for (uint32_t i = 0; i < 512; ++i) {
                pt[i] = (base_phys + (uint64_t)i * PAGE_SIZE) | base_flags;
            }
            pd[pd_i] = ((uint64_t)pt & PTE_ADDR_MASK) | VMM_FLAG_PRESENT | VMM_FLAG_WRITE | (pde & VMM_FLAG_USER);
            write_cr3(read_cr3());
        }
    }

    uint64_t *pt = ensure_table(pd, pd_i, flags, cow);
    if (!pt) return -1;

    pt[pt_i] = (phys & PTE_ADDR_MASK) | (flags & (VMM_FLAG_PRESENT | VMM_FLAG_WRITE | VMM_FLAG_USER | VMM_FLAG_PWT | VMM_FLAG_PCD | VMM_FLAG_PAT | VMM_FLAG_NX));
    return 0;
}

int vmm_map_page_in(uint64_t *pml4, uint64_t virt, uint64_t phys, uint64_t flags) {
    if (vmm_map_page_in_raw(pml4, virt, phys, flags) != 0) return -1;
    invlpg(virt);
    smp_tlb_shootdown();
    return 0;
}

/* Mapeia n paginas consecutivas com UM shootdown no fim (fx_map de
 * superficie: centenas de paginas nao podem ser centenas de waits
 * de ACK — segurando gfx_lock isso virava freeze de segundos). */
int vmm_map_range_in(uint64_t *pml4, uint64_t virt, const uint64_t *phys, uint32_t npages, uint64_t flags) {
    if (!pml4 || !phys || !npages) return -1;
    for (uint32_t i = 0; i < npages; ++i) {
        if (vmm_map_page_in_raw(pml4, virt + (uint64_t)i*4096ull, phys[i], flags) != 0) return -1;
    }
    for (uint32_t i = 0; i < npages; ++i) invlpg(virt + (uint64_t)i*4096ull);
    smp_tlb_shootdown();
    return 0;
}

int vmm_map_page(uint64_t virt, uint64_t phys, uint64_t flags) {
    return vmm_map_page_in(kernel_pml4, virt, phys, flags);
}

int vmm_unmap_page(uint64_t virt) {
    if (!kernel_pml4) return -1;
    uint16_t pml4_i = (virt >> 39) & 0x1FF;
    uint16_t pdpt_i = (virt >> 30) & 0x1FF;
    uint16_t pd_i   = (virt >> 21) & 0x1FF;
    uint16_t pt_i   = (virt >> 12) & 0x1FF;

    uint64_t pml4e = kernel_pml4[pml4_i];
    if (!(pml4e & VMM_FLAG_PRESENT)) return -1;
    uint64_t *pdpt = (uint64_t *)(pml4e & PTE_ADDR_MASK);
    uint64_t pdpte = pdpt[pdpt_i];
    if (!(pdpte & VMM_FLAG_PRESENT)) return -1;
    uint64_t *pd = (uint64_t *)(pdpte & PTE_ADDR_MASK);
    uint64_t pde = pd[pd_i];
    if (!(pde & VMM_FLAG_PRESENT)) return -1;
    if (pde & (1ull << 7)) return -1; /* huge page */
    uint64_t *pt = (uint64_t *)(pde & PTE_ADDR_MASK);
    pt[pt_i] = 0;
    invlpg(virt);
    smp_tlb_shootdown();
    return 0;
}

int vmm_unmap_range(uint64_t virt, uint32_t pages) {
    if (!kernel_pml4) return -1;
    for (uint32_t n = 0; n < pages; ++n) {
        uint64_t va = virt + (uint64_t)n * 4096u;
        uint16_t pml4_i = (va >> 39) & 0x1FF;
        uint16_t pdpt_i = (va >> 30) & 0x1FF;
        uint16_t pd_i   = (va >> 21) & 0x1FF;
        uint16_t pt_i   = (va >> 12) & 0x1FF;
        uint64_t pml4e = kernel_pml4[pml4_i];
        if (!(pml4e & VMM_FLAG_PRESENT)) continue;
        uint64_t *pdpt = (uint64_t *)(pml4e & PTE_ADDR_MASK);
        uint64_t pdpte = pdpt[pdpt_i];
        if (!(pdpte & VMM_FLAG_PRESENT)) continue;
        uint64_t *pd = (uint64_t *)(pdpte & PTE_ADDR_MASK);
        uint64_t pde = pd[pd_i];
        if (!(pde & VMM_FLAG_PRESENT) || (pde & (1ull << 7))) continue;
        uint64_t *pt = (uint64_t *)(pde & PTE_ADDR_MASK);
        pt[pt_i] = 0;
        invlpg(va);
    }
    if (pages) smp_tlb_shootdown();
    return 0;
}

int vmm_unmap_range_in(uint64_t *pml4, uint64_t virt, uint32_t pages) {
    if (!pml4 || pml4 == kernel_pml4) return vmm_unmap_range(virt, pages);
    int any = 0;
    for (uint32_t n = 0; n < pages; ++n) {
        uint64_t va = virt + (uint64_t)n * 4096u;
        uint16_t pml4_i = (va >> 39) & 0x1FF;
        uint16_t pdpt_i = (va >> 30) & 0x1FF;
        uint16_t pd_i   = (va >> 21) & 0x1FF;
        uint16_t pt_i   = (va >> 12) & 0x1FF;
        uint64_t pml4e = pml4[pml4_i];
        if (!(pml4e & VMM_FLAG_PRESENT)) continue;
        uint64_t *pdpt = (uint64_t *)(pml4e & PTE_ADDR_MASK);
        uint64_t pdpte = pdpt[pdpt_i];
        if (!(pdpte & VMM_FLAG_PRESENT)) continue;
        uint64_t *pd = (uint64_t *)(pdpte & PTE_ADDR_MASK);
        uint64_t pde = pd[pd_i];
        if (!(pde & VMM_FLAG_PRESENT) || (pde & (1ull << 7))) continue;
        uint64_t *pt = (uint64_t *)(pde & PTE_ADDR_MASK);
        if (pt[pt_i] & VMM_FLAG_PRESENT) { pt[pt_i] = 0; any = 1; }
    }
    if (any) smp_tlb_shootdown();
    return 0;
}

/* Libera paginas de um processo encerrado: so desce em tabelas marcadas
 * PRIV (copias do clone/COW) e so libera folhas cujo fisico != virtual
 * (identidade compartilhada nunca e liberada). */
void vmm_release_user_pml4(uint64_t *pml4){
    if(!pml4 || pml4==kernel_pml4) return;
    uint64_t e0 = pml4[0];
    if(e0 & VMM_FLAG_PRESENT){
        uint64_t *pdpt = (uint64_t *)(e0 & PTE_ADDR_MASK);
        for(int pdpti=0; pdpti<512; pdpti++){
            uint64_t pe = pdpt[pdpti];
            if(!(pe & VMM_FLAG_PRESENT)) continue;
            if(!(pe & (1ull<<52))) continue; /* PD compartilhada (kernel) */
            uint64_t *pd = (uint64_t *)(pe & PTE_ADDR_MASK);
            for(int pdi=0; pdi<512; pdi++){
                uint64_t pde = pd[pdi];
                if(!(pde & VMM_FLAG_PRESENT)) continue;
                if(pde & (1ull<<7)) continue; /* huge identity compartilhado */
                if(!(pde & (1ull<<52))) continue; /* PT compartilhada */
                uint64_t *pt = (uint64_t *)(pde & PTE_ADDR_MASK);
                for(int pti=0; pti<512; pti++){
                    uint64_t le = pt[pti];
                    if(!(le & VMM_FLAG_PRESENT)) continue;
                    uint64_t va = ((uint64_t)pdpti<<30) | ((uint64_t)pdi<<21) | ((uint64_t)pti<<12);
                    uint64_t phys = le & PTE_ADDR_MASK;
                    /* Arena de superficies IronGFX (0x10000000..0x40000000):
                     * as paginas pertencem ao winbuf (kernel), nao ao
                     * processo — liberar aqui causaria double-free. */
                    if(va >= 0x10000000ull && va < 0x40000000ull) continue;
                    if(phys != va) pmm_free_page((void *)(uintptr_t)phys);
                }
                pmm_free_page(pt);
            }
            pmm_free_page(pd);
        }
        pmm_free_page(pdpt);
    }
    pmm_free_page(pml4);
}

uint64_t vmm_get_cr3(void) { return read_cr3(); }

uint64_t vmm_virt_to_phys_in(uint64_t *pml4, uint64_t virt) {
    if (!pml4) return 0;
    uint16_t pml4_i = (virt >> 39) & 0x1FF;
    uint16_t pdpt_i = (virt >> 30) & 0x1FF;
    uint16_t pd_i   = (virt >> 21) & 0x1FF;
    uint16_t pt_i   = (virt >> 12) & 0x1FF;
    uint64_t off    = virt & 0xFFF;
    uint64_t e = pml4[pml4_i]; if (!(e & VMM_FLAG_PRESENT)) return 0;
    uint64_t *pdpt = (uint64_t*)(e & PTE_ADDR_MASK);
    e = pdpt[pdpt_i]; if (!(e & VMM_FLAG_PRESENT)) return 0;
    if (e & (1ull<<7)) return (e & 0x000FFFFFC0000000ull) | (virt & 0x3FFFFFFFull);
    uint64_t *pd = (uint64_t*)(e & PTE_ADDR_MASK);
    e = pd[pd_i]; if (!(e & VMM_FLAG_PRESENT)) return 0;
    if (e & (1ull<<7)) return (e & 0x000FFFFFFFE00000ull) | (virt & 0x1FFFFFull);
    uint64_t *pt = (uint64_t*)(e & PTE_ADDR_MASK);
    e = pt[pt_i]; if (!(e & VMM_FLAG_PRESENT)) return 0;
    return (e & PTE_ADDR_MASK) | off;
}

uint64_t vmm_virt_to_phys(uint64_t virt) { return vmm_virt_to_phys_in(kernel_pml4, virt); }

int vmm_map_mmio(uint64_t phys, uint64_t size) {
    uint64_t start = phys & ~0xFFFull;
    uint64_t end = (phys + size + 0xFFF) & ~0xFFFull;
    for (uint64_t p = start; p < end; p += PAGE_SIZE) {
        if (vmm_map_page(p, p, VMM_FLAG_PRESENT | VMM_FLAG_WRITE) != 0) return -1;
    }
    return 0;
}

int vmm_map_wc(uint64_t phys, uint64_t size) {
    if (!pat_wc_enabled) return -1;
    uint64_t start = phys & ~0xFFFull;
    uint64_t end = (phys + size + 0xFFF) & ~0xFFFull;
    for (uint64_t p = start; p < end; p += PAGE_SIZE) {
        if (vmm_map_page(p, p, VMM_FLAG_PRESENT | VMM_FLAG_WRITE | VMM_FLAG_PWT) != 0) return -1;
    }
    return 0;
}


uint64_t *vmm_kernel_pml4(void){ return kernel_pml4; }

static uint64_t *deep_copy_table(uint64_t *src, int level) {
    /* level: 3=pml4,2=pdpt,1=pd,0=pt */
    uint64_t *dst = (uint64_t*)pmm_alloc_page();
    if (!dst) return 0;
    for (int i=0;i<512;++i) {
        uint64_t e = src[i];
        if (!(e & VMM_FLAG_PRESENT)) { dst[i]=0; continue; }
        if (level == 1 && (e & (1ull<<7))) { /* 2MB huge page - copy entry as-is */
            dst[i] = e;
            continue;
        }
        if (level == 0) { /* PT entry - leaf 4K */
            dst[i] = e;
            continue;
        }
        uint64_t *child = (uint64_t*)(e & PTE_ADDR_MASK);
        uint64_t *child_copy = deep_copy_table(child, level-1);
        if (!child_copy) { /* leak on OOM, acceptable */ dst[i]=0; continue; }
        dst[i] = ((uint64_t)(uintptr_t)child_copy & PTE_ADDR_MASK) | (e & 0xFFFull);
    }
    return dst;
}

static uint64_t *clone_table_level(uint64_t *src){
    uint64_t *dst = (uint64_t*)pmm_alloc_page();
    if(!dst) return 0;
    memcpy(dst, src, PAGE_SIZE);
    return dst;
}

static void clone_user_pt(uint64_t *pd2, int pd_idx){
    uint64_t pde = pd2[pd_idx];
    if(!(pde & VMM_FLAG_PRESENT) || (pde & (1ull<<7))) return;
    uint64_t *pt = (uint64_t*)(pde & PTE_ADDR_MASK);
    uint64_t *pt2 = clone_table_level(pt);
    if(!pt2) return;
    pd2[pd_idx] = ((uint64_t)(uintptr_t)pt2 & PTE_ADDR_MASK) | (pde & 0xFFFull) | (1ull << 52); /* PRIV */
}

uint64_t *vmm_new_user_pml4(void){
    uint64_t *pml4 = (uint64_t*)pmm_alloc_page();
    if (!pml4) return 0;
    memset(pml4,0,PAGE_SIZE);
    /* Share upper half (kernel). */
    for(int i=256;i<512;i++) pml4[i] = kernel_pml4[i];

    /* Low half: share by default, but give each process private tables for
     * user-mapped ranges (ELF code near 0x1000000, stack near 0x80000000).
     * This prevents elf_load_user from corrupting another process' mappings
     * while avoiding the huge cost of cloning the full identity map. */
    for(int i=0;i<256;i++){
        uint64_t e = kernel_pml4[i];
        if(!(e & VMM_FLAG_PRESENT)) { pml4[i]=0; continue; }
        if(i != 0){ pml4[i] = e; continue; }
        uint64_t *pdpt = (uint64_t*)(e & PTE_ADDR_MASK);
        uint64_t *pdpt2 = clone_table_level(pdpt);
        if(!pdpt2){ pml4[i]=e; continue; }

        /* Clone PDs for PDPT[0] (0-1GB, code/identity) and PDPT[1] (1-2GB, user stack). */
        for(int pdpti=0; pdpti<4; pdpti++){
            uint64_t pe = pdpt2[pdpti];
            if(!(pe & VMM_FLAG_PRESENT)) continue;
            if(pe & (1ull<<7)) continue;
            uint64_t *pd = (uint64_t*)(pe & PTE_ADDR_MASK);
            uint64_t *pd2 = clone_table_level(pd);
            if(!pd2) continue;
            /* Clone PTs for user-code/stack slots to avoid shared PT corruption. */
            if(pdpti == 0){
                /* ELF em 0x1000000 = PD index 8; clona 0..15 (0-32MB) */
                for(int k=0;k<16;k++) clone_user_pt(pd2, k);
            } else if(pdpti == 1){
                /* stack near 0x80000000 maps into PDPT[1], high PD indexes */
                clone_user_pt(pd2, 508); clone_user_pt(pd2, 509); clone_user_pt(pd2, 510); clone_user_pt(pd2, 511);
            }
            pdpt2[pdpti] = ((uint64_t)(uintptr_t)pd2 & PTE_ADDR_MASK) | (pe & 0xFFFull) | (1ull << 52); /* PRIV */
        }
        pml4[i] = ((uint64_t)(uintptr_t)pdpt2 & PTE_ADDR_MASK) | (e & 0xFFFull) | (1ull << 52); /* PRIV */
    }
    return pml4;
}

void vmm_switch_pml4(uint64_t *pml4){
    if (!pml4) return;
    /* ensure low-half entries keep USER for user processes */
    for(int i=0;i<256;i++){ if(pml4[i] & VMM_FLAG_PRESENT) pml4[i] |= VMM_FLAG_USER; }
    write_cr3((uint64_t)(uintptr_t)pml4);
}
