#include <kernel/heap.h>
#include <kernel/pmm.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/spinlock.h>

#define HEAP_MAGIC 0xC0FFEE01u
#define PAGE_SIZE  4096u

struct heap_block {
    uint32_t magic;
    uint32_t free;
    size_t   size;
    struct heap_block *next;
};

static struct heap_block *heap_head;
static spinlock_t heap_lock;

static void heap_grow(size_t min_size) {
    size_t pages = (min_size + sizeof(struct heap_block) + PAGE_SIZE - 1) / PAGE_SIZE;
    if (pages < 4) pages = 4;

    /* Primeiro: run contiguo unico via PMM — segmento grande de
     * verdade (kmalloc de MBs nao depende de sorte na varredura) e
     * lista curta (scan O(n) sob lock com IRQ off encolhe). */
    uint8_t *contig = (uint8_t *)pmm_alloc_pages((uint32_t)pages);
    if (contig) {
        struct heap_block *blk = (struct heap_block *)contig;
        blk->magic = HEAP_MAGIC;
        blk->free = 1;
        blk->size = pages * PAGE_SIZE - sizeof(struct heap_block);
        blk->next = 0;
        if (!heap_head) heap_head = blk;
        else { struct heap_block *c = heap_head; while (c->next) c = c->next; c->next = blk; }
        return;
    }
    uint8_t *base = (uint8_t *)pmm_alloc_page();
    if (!base) return;
    size_t got = 1;
    /* Bounded: non-contiguous pages reset 'got' and the loop could keep
     * pulling pages (heap_lock held, IRQs off) until PMM runs dry -> hang. */
    size_t tries = 0, max_tries = pages * 8u;
    while (got < pages && tries++ < max_tries) {
        uint8_t *next = (uint8_t *)pmm_alloc_page();
        if (!next) break;
        if (next == base + got * PAGE_SIZE) {
            got++;
        } else {
            /* not contiguous: create block from what we have, start new with 'next' */
            struct heap_block *blk = (struct heap_block *)base;
            blk->magic = HEAP_MAGIC;
            blk->free = 1;
            blk->size = got * PAGE_SIZE - sizeof(struct heap_block);
            blk->next = 0;
            if (!heap_head) heap_head = blk;
            else { struct heap_block *c = heap_head; while (c->next) c = c->next; c->next = blk; }
            base = next;
            got = 1;
        }
    }

    struct heap_block *blk = (struct heap_block *)base;
    blk->magic = HEAP_MAGIC;
    blk->free = 1;
    blk->size = got * PAGE_SIZE - sizeof(struct heap_block);
    blk->next = 0;
    if (!heap_head) { heap_head = blk; return; }
    struct heap_block *cur = heap_head;
    while (cur->next) cur = cur->next;
    cur->next = blk;
}

void heap_init(void) {
    heap_head = 0;
    spinlock_init(&heap_lock);
    uint64_t f = spinlock_acquire_irqsave(&heap_lock);
    heap_grow(0);
    spinlock_release_irqrestore(&heap_lock, f);
    serial_write("[KLOG] Heap inicializado\n");
}

void *kmalloc(size_t size) {
    if (size == 0) return 0;
    size = (size + 7) & ~(size_t)7;
    uint64_t f = spinlock_acquire_irqsave(&heap_lock);
    struct heap_block *cur = heap_head;
    while (cur) {
        if (cur->magic != HEAP_MAGIC) { spinlock_release_irqrestore(&heap_lock, f); serial_write("[KLOG] HEAP CORRUPT kmalloc\n"); return 0; }
        if (cur->free && cur->size >= size) {
            if (cur->size >= size + sizeof(struct heap_block) + 16) {
                struct heap_block *split = (struct heap_block *)((uint8_t *)cur + sizeof(struct heap_block) + size);
                split->magic = HEAP_MAGIC;
                split->free = 1;
                split->size = cur->size - size - sizeof(struct heap_block);
                split->next = cur->next;
                cur->next = split;
                cur->size = size;
            }
            cur->free = 0;
            spinlock_release_irqrestore(&heap_lock, f);
            return (uint8_t *)cur + sizeof(struct heap_block);
        }
        cur = cur->next;
    }
    heap_grow(size);
    cur = heap_head;
    while (cur && cur->next) cur = cur->next;
    if (cur && cur->free && cur->size >= size) {
        cur->free = 0;
        spinlock_release_irqrestore(&heap_lock, f);
        return (uint8_t *)cur + sizeof(struct heap_block);
    }
    spinlock_release_irqrestore(&heap_lock, f);
    return 0;
}

void kfree(void *ptr) {
    if (!ptr) return;
    struct heap_block *blk = (struct heap_block *)((uint8_t *)ptr - sizeof(struct heap_block));
    if (blk->magic != HEAP_MAGIC) { serial_write("[KLOG] HEAP BAD MAGIC kfree\n"); return; }
    uint64_t f = spinlock_acquire_irqsave(&heap_lock);
    if (blk->free) { spinlock_release_irqrestore(&heap_lock, f); serial_write("[KLOG] HEAP DOUBLE FREE\n"); return; }
    blk->free = 1;
    struct heap_block *cur = heap_head;
    while (cur && cur->next) {
        if (cur->magic != HEAP_MAGIC) { serial_write("[KLOG] HEAP CORRUPT coalesce\n"); break; }
        if (cur->next->magic != HEAP_MAGIC) { serial_write("[KLOG] HEAP CORRUPT next\n"); break; }
        /* So funde se o proximo bloco for fisicamente adjacente: segmentos
         * de crescimento nao-contiguos entram na lista na ordem de criacao,
         * e fundir nao-adjacentes criava um bloco que ultrapassava o fim
         * do segmento, invadindo paginas de terceiros (ex.: PML4 de um
         * processo) */
        if (cur->free && cur->next->free &&
            (uint8_t *)cur->next == (uint8_t *)cur + sizeof(struct heap_block) + cur->size) {
            cur->size += sizeof(struct heap_block) + cur->next->size;
            cur->next = cur->next->next;
        } else {
            cur = cur->next;
        }
    }
    spinlock_release_irqrestore(&heap_lock, f);
}

size_t heap_total(void) {
    uint64_t f = spinlock_acquire_irqsave(&heap_lock);
    size_t t = 0; for (struct heap_block *c=heap_head;c;c=c->next) t += c->size + sizeof(struct heap_block);
    spinlock_release_irqrestore(&heap_lock, f); return t;
}
size_t heap_used(void) {
    uint64_t f = spinlock_acquire_irqsave(&heap_lock);
    size_t u = 0; for (struct heap_block *c=heap_head;c;c=c->next) if(!c->free) u += c->size;
    spinlock_release_irqrestore(&heap_lock, f); return u;
}
