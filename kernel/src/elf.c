#include <kernel/elf.h>
#include <kernel/vfs.h>
#include <kernel/pmm.h>
#include <kernel/vmm.h>
#include <kernel/string.h>
#include <kernel/heap.h>
#include <kernel/serial.h>

#define EI_NIDENT 16
#define PT_LOAD 1
#define PF_X 1
#define PF_W 2
#define PF_R 4

typedef struct { unsigned char e_ident[EI_NIDENT]; uint16_t e_type; uint16_t e_machine; uint32_t e_version; uint64_t e_entry; uint64_t e_phoff; uint64_t e_shoff; uint32_t e_flags; uint16_t e_ehsize; uint16_t e_phentsize; uint16_t e_phnum; uint16_t e_shentsize; uint16_t e_shnum; uint16_t e_shstrndx; } __attribute__((packed)) Elf64_Ehdr;
typedef struct { uint32_t p_type; uint32_t p_flags; uint64_t p_offset; uint64_t p_vaddr; uint64_t p_paddr; uint64_t p_filesz; uint64_t p_memsz; uint64_t p_align; } __attribute__((packed)) Elf64_Phdr;

int elf_load_user(const char *path, uint64_t *entry_out, uint64_t *pml4_out, uint64_t *stack_top_out, uint64_t bss_ranges[][2], int *bss_n_out) {
    if (bss_n_out) *bss_n_out = 0;
    vfs_stat_t st;
    if (vfs_stat(path, &st) != 0) return -1;
    if (st.size < sizeof(Elf64_Ehdr) || st.size > 32*1024*1024) return -1; /* 64-bit: binario grande ok */
    uint8_t *buf = (uint8_t*)kmalloc(st.size);
    if (!buf) return -1;
    int rd = vfs_read(path, buf, st.size);
    if (rd < (int)st.size) { kfree(buf); return -1; }
    Elf64_Ehdr *eh = (Elf64_Ehdr*)buf;
    if (eh->e_ident[0]!=0x7F||eh->e_ident[1]!='E'||eh->e_ident[2]!='L'||eh->e_ident[3]!='F') { kfree(buf); return -1; }
    if (eh->e_phentsize != sizeof(Elf64_Phdr)) { kfree(buf); return -1; }

    uint64_t *pml4 = vmm_new_user_pml4();
    if (!pml4) { kfree(buf); return -1; }

    for (uint16_t i=0;i<eh->e_phnum;++i) {
        Elf64_Phdr *ph = (Elf64_Phdr*)(buf + eh->e_phoff + (uint64_t)i*eh->e_phentsize);
        if (ph->p_type != PT_LOAD) continue;
        uint64_t seg_start = ph->p_vaddr & ~0xFFFULL;
        uint64_t seg_end = (ph->p_vaddr + ph->p_memsz + 0xFFFULL) & ~0xFFFULL;
        uint64_t file_end = (ph->p_vaddr + ph->p_filesz + 0xFFFULL) & ~0xFFFULL;
        if (file_end > seg_end) file_end = seg_end;
        uint64_t flags = VMM_FLAG_PRESENT | VMM_FLAG_USER;
        if (ph->p_flags & PF_W) flags |= VMM_FLAG_WRITE;
        /* Paginas alem de filesz (BSS) NAO sao mapeadas agora: o
         * demand pager do fault-handler as mapeia zeradas ao tocar.
         * App leve nao paga pelo BSS que nao usa. */
        if (file_end < seg_end && bss_ranges && bss_n_out && *bss_n_out < 4) {
            bss_ranges[*bss_n_out][0] = file_end;
            bss_ranges[*bss_n_out][1] = seg_end;
            (*bss_n_out)++;
        }
        for (uint64_t va=seg_start; va<file_end; va+=0x1000) {
            void *pg = pmm_alloc_page();
            if (!pg) { kfree(buf); return -1; }
            memset(pg, 0, 4096);
            if (vmm_map_page_in(pml4, va, (uint64_t)(uintptr_t)pg, flags) != 0) { kfree(buf); return -1; }
        }
        /* copy file data (por pagina: 1 walk/pagina em vez de 1/byte —
         * o loop byte a byte com walk a cada byte custava dezenas de
         * ms por app aberto) */
        for (uint64_t off=0; off<ph->p_filesz; ) {
            uint64_t va = ph->p_vaddr + off;
            uint64_t pa = vmm_virt_to_phys_in(pml4, va);
            if (!pa) { off += 0x1000ull; continue; }
            uint64_t chunk = 0x1000ull - (va & 0xFFFull);
            if (chunk > ph->p_filesz - off) chunk = ph->p_filesz - off;
            memcpy((void*)(uintptr_t)pa, buf + ph->p_offset + off, (size_t)chunk);
            off += chunk;
        }
    }

    /* allocate user stack: so o topo (64KB) agora; o resto cresce
     * sob demanda via fault até 4MB abaixo do topo */
    uint64_t stack_top = 0x0000000080000000ULL; /* 2GB */
    for (uint64_t va=stack_top - 16*0x1000; va<stack_top; va+=0x1000) {
        void *pg = pmm_alloc_page();
        if (!pg) { kfree(buf); return -1; }
        memset(pg,0,4096);
        vmm_map_page_in(pml4, va, (uint64_t)(uintptr_t)pg, VMM_FLAG_PRESENT|VMM_FLAG_WRITE|VMM_FLAG_USER);
    }

    if (entry_out) *entry_out = eh->e_entry;
    if (pml4_out) *pml4_out = (uint64_t)(uintptr_t)pml4;
    if (stack_top_out) *stack_top_out = stack_top;
    kfree(buf);
    return 0;
}
