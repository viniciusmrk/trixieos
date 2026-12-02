#include <kernel/pmm.h>
#include <kernel/multiboot2.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/spinlock.h>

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
    uint64_t kernel_start = 0x100000;
    uint64_t kernel_end_addr = bitmap_addr + bitmap_size;
    mark_region(kernel_start, kernel_end_addr - kernel_start, 0);
    spinlock_init(&pmm_lock);
    serial_write("[KLOG] PMM inicializado\n");
}

void *pmm_alloc_page(void) { return pmm_alloc_pages(1); }

void *pmm_alloc_pages(uint32_t count) {
    if (count == 0) return 0;
    uint64_t __plf0 = spinlock_acquire_irqsave(&pmm_lock);
    for (uint64_t i = 0; i + count <= total_pages; ++i) {
        int ok = 1;
        for (uint32_t j = 0; j < count; ++j) { if (bitmap_test(i+j)) { ok = 0; i += j; break; } }
        if (!ok) continue;
        for (uint32_t j = 0; j < count; ++j) { bitmap_set(i+j); if (free_pages_count) free_pages_count--; }
        spinlock_release_irqrestore(&pmm_lock, __plf0);
        void *addr = (void *)(i * PAGE_SIZE);
        memset(addr, 0, (size_t)count * PAGE_SIZE);
        return addr;
    }
    spinlock_release_irqrestore(&pmm_lock, __plf0);
    return 0;
}

void pmm_free_page(void *page) {
    uint64_t idx = (uint64_t)page / PAGE_SIZE;
    if (idx >= total_pages) return;
    uint64_t __plf1 = spinlock_acquire_irqsave(&pmm_lock);
    if (bitmap_test(idx)) {
        bitmap_clear(idx);
        free_pages_count++;
    }
    spinlock_release_irqrestore(&pmm_lock, __plf1);
}

uint64_t pmm_total_memory(void) { return total_mem; }
uint64_t pmm_free_memory(void)  { return free_pages_count * PAGE_SIZE; }
