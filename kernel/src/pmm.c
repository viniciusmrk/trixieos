#include <kernel/pmm.h>
#include <kernel/multiboot2.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/spinlock.h>

#ifdef TRIXIE_RS_PMM
/* Busca/liberacao do bitmap em Rust (kernel/rust/pmm): mesmo
 * layout de bits e politica de hint do C, varredura por palavras.
 * Lock, memset pos-alocacao e setup das regioes seguem aqui. */
extern void rs_pmm_attach(uint8_t *bitmap, uint64_t total_pages, uint64_t free_count);
extern int64_t rs_pmm_alloc(uint32_t count);
extern void rs_pmm_free_index(uint64_t idx);
extern uint64_t rs_pmm_free_count(void);
#endif

#define PAGE_SIZE 4096u

extern char _kernel_end[];

static uint8_t *bitmap;
static uint64_t bitmap_size;
static uint64_t total_pages;
static uint64_t free_pages_count;
static uint64_t total_mem;
static spinlock_t pmm_lock;

static inline void bitmap_set(uint64_t idx)   { bitmap[idx / 8] |=  (uint8_t)(1u << (idx % 8)); }
static inline void bitmap_clear(uint64_t idx) { bitmap[idx / 8] &= ~(uint8_t)(1u << (idx % 8)); }
static inline int  bitmap_test(uint64_t idx)  { return bitmap[idx / 8] & (uint8_t)(1u << (idx % 8)); }

static void mark_region(uint64_t base, uint64_t len, int available) {
    uint64_t start = base / PAGE_SIZE;
    uint64_t end   = (base + len + PAGE_SIZE - 1) / PAGE_SIZE;
    if (end > total_pages) end = total_pages;
    for (uint64_t i = start; i < end; ++i) {
        if (available) {
            if (bitmap_test(i)) { bitmap_clear(i); free_pages_count++; }
        } else {
            if (!bitmap_test(i)) { bitmap_set(i); if (free_pages_count) free_pages_count--; }
        }
    }
}

void pmm_init(uint32_t mb_info_addr) {
    struct multiboot_tag *tag = multiboot2_first_tag((void *)(uint64_t)mb_info_addr);
    struct multiboot_tag_mmap *mmap = 0;
    uint64_t max_addr = 0;

    while (tag->type != MULTIBOOT_TAG_TYPE_END) {
        if (tag->type == MULTIBOOT_TAG_TYPE_MMAP) {
            mmap = (struct multiboot_tag_mmap *)tag;
        }
        tag = multiboot2_next_tag(tag);
    }
    if (!mmap) {
        serial_write("[KLOG] PMM: mmap não encontrada\n");
        return;
    }

    for (uint8_t *e = (uint8_t *)mmap->entries;
         e < (uint8_t *)mmap + mmap->size;
         e += mmap->entry_size) {
        struct multiboot_mmap_entry *ent = (struct multiboot_mmap_entry *)e;
        uint64_t top = ent->addr + ent->len;
        if (ent->type == MULTIBOOT_MEMORY_AVAILABLE && top > max_addr) max_addr = top;
        if (ent->type == MULTIBOOT_MEMORY_AVAILABLE) total_mem += ent->len;
    }

    total_pages = max_addr / PAGE_SIZE;
    /* Identidade estendida em vmm_init ate a RAM toda (teto 64 GiB) */
    if (total_pages > (64ULL<<30) / PAGE_SIZE) total_pages = (64ULL<<30) / PAGE_SIZE;
    if (total_mem > (64ULL<<30)) total_mem = (64ULL<<30);
    bitmap_size = (total_pages + 7) / 8;

    /* Place bitmap after kernel end, page-aligned */
    uint64_t bitmap_addr = ((uint64_t)_kernel_end + PAGE_SIZE - 1) & ~((uint64_t)PAGE_SIZE - 1);
    bitmap = (uint8_t *)bitmap_addr;
    memset(bitmap, 0xFF, (size_t)bitmap_size); /* mark all used */
    free_pages_count = 0;

    /* Mark available regions */
    for (uint8_t *e = (uint8_t *)mmap->entries;
         e < (uint8_t *)mmap + mmap->size;
         e += mmap->entry_size) {
        struct multiboot_mmap_entry *ent = (struct multiboot_mmap_entry *)e;
        if (ent->type == MULTIBOOT_MEMORY_AVAILABLE) {
            mark_region(ent->addr, ent->len, 1);
        }
    }

    /* Reserve first 1MB, kernel, and bitmap itself */
    mark_region(0, 0x100000, 0);
    /* Faixa [0x400000,0x2000000) NUNCA vai para o kernel: em VA identidade
     * ela colide com a area de codigo do usuario (ELF em 0x1000000) nos
     * clones de PML4 — objetos do heap/backbuffer ai eram sombreados
     * pelas paginas de codigo (fault/corrupcao em contexto de syscall,
     * ex.: servidor morria desenhando com >4 apps abertos). A imagem
     * estatica do kernel termina antes de 0x1000000; a reserva cobre. */
    mark_region(0x400000, 0x2000000 - 0x400000, 0);
    uint64_t kernel_start = 0x100000;
    uint64_t kernel_end_addr = bitmap_addr + bitmap_size;
    mark_region(kernel_start, kernel_end_addr - kernel_start, 0);
    spinlock_init(&pmm_lock);
    serial_write("[KLOG] PMM inicializado total=");
    { char nb[24]; int ni=0; char tmp[24]; int tj=0; uint64_t v=total_mem/(1024*1024); if(!v)tmp[tj++]='0'; while(v>0){tmp[tj++]='0'+(v%10);v/=10;} while(tj>0)nb[ni++]=tmp[--tj]; nb[ni]=0; serial_write(nb); }
    serial_write(" MiB livres=");
    { char nb[24]; int ni=0; char tmp[24]; int tj=0; uint64_t v=free_pages_count/(1024*1024/4096); if(!v)tmp[tj++]='0'; while(v>0){tmp[tj++]='0'+(v%10);v/=10;} while(tj>0)nb[ni++]=tmp[--tj]; nb[ni]=0; serial_write(nb); }
    serial_write(" MiB\n");
#ifdef TRIXIE_RS_PMM
    rs_pmm_attach(bitmap, total_pages, free_pages_count);
#endif
}

void *pmm_alloc_page(void) { return pmm_alloc_pages(1); }

void *pmm_alloc_pages(uint32_t count) {
    if (count == 0) return 0;
#ifdef TRIXIE_RS_PMM
    { uint64_t fl = spinlock_acquire_irqsave(&pmm_lock);
      int64_t idx = rs_pmm_alloc(count);
      spinlock_release_irqrestore(&pmm_lock, fl);
      if (idx < 0) return 0;
      void *addr = (void *)((uint64_t)idx * PAGE_SIZE);
      memset(addr, 0, (size_t)count * PAGE_SIZE);
      return addr; }
#else
    uint64_t __plf0 = spinlock_acquire_irqsave(&pmm_lock);
    /* Hint: comeca a busca do ultimo ponto alocado (fronteira), nao do
     * zero — com 2-4 GiB a busca linear toda vez virava O(n^2). */
    static uint64_t alloc_hint;
    if (alloc_hint >= total_pages) alloc_hint = 0;
    for (uint64_t iter = 0; iter < total_pages; ++iter) {
        uint64_t i = alloc_hint + iter;
        if (i >= total_pages) i -= total_pages;
        if (i + count > total_pages) continue;
        int ok = 1;
        for (uint32_t j = 0; j < count; ++j) { if (bitmap_test(i+j)) { ok = 0; break; } }
        if (!ok) continue;
        for (uint32_t j = 0; j < count; ++j) { bitmap_set(i+j); if (free_pages_count) free_pages_count--; }
        alloc_hint = i + count; if (alloc_hint >= total_pages) alloc_hint = 0;
        spinlock_release_irqrestore(&pmm_lock, __plf0);
        void *addr = (void *)(i * PAGE_SIZE);
        memset(addr, 0, (size_t)count * PAGE_SIZE);
        return addr;
    }
    spinlock_release_irqrestore(&pmm_lock, __plf0);
    return 0;
#endif
}

void pmm_free_page(void *page) {
    uint64_t idx = (uint64_t)page / PAGE_SIZE;
    if (idx >= total_pages) return;
#ifdef TRIXIE_RS_PMM
    { uint64_t fl = spinlock_acquire_irqsave(&pmm_lock);
      rs_pmm_free_index(idx);
      spinlock_release_irqrestore(&pmm_lock, fl); }
    return;
#else
    uint64_t __plf1 = spinlock_acquire_irqsave(&pmm_lock);
    if (bitmap_test(idx)) {
        bitmap_clear(idx);
        free_pages_count++;
    }
    spinlock_release_irqrestore(&pmm_lock, __plf1);
    /* A hint vive em pmm_alloc_pages (static local); paginas liberadas
     * abaixo dela sao reencontradas na volta completa da busca. */
#endif
}

uint64_t pmm_total_memory(void) { return total_mem; }
/* Varredura do bitmap: fonte autoritativa de paginas livres
 * (o contador incremental pode divergir em maquinas reais). */
uint64_t pmm_free_memory(void)  {
    if (!bitmap) return free_pages_count * PAGE_SIZE;
    uint64_t free_pages = 0;
    for (uint64_t i = 0; i < bitmap_size; i++) {
        uint8_t b = bitmap[i];
        int used_bits = 0;
        while (b) { used_bits += b & 1u; b >>= 1; }
        free_pages += (uint64_t)(8 - used_bits);
    }
    return free_pages * PAGE_SIZE;
}
