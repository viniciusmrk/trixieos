#include <kernel/blk.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>
#include <kernel/serial.h>

#define MAX_BLK 8
#define CACHE_SLOTS 32

typedef struct {
    block_device_t *dev;
    uint64_t lba;
    uint8_t data[512];
    uint8_t valid;
} cache_slot_t;

static block_device_t *devs[MAX_BLK];
static int count;
static cache_slot_t cache[CACHE_SLOTS];
static uint32_t cache_next;
static spinlock_t blk_lock;

static void blk_ensure_init(void){ static int inited; if(!inited){ spinlock_init(&blk_lock); inited=1; } }
int blk_register(block_device_t *dev) {
    blk_ensure_init();
    spinlock_acquire(&blk_lock);
    if (count >= MAX_BLK) { spinlock_release(&blk_lock); return -1; }
    devs[count++] = dev;
    spinlock_release(&blk_lock);
    return 0;
}
block_device_t *blk_get(int idx) { return (idx < 0 || idx >= count) ? 0 : devs[idx]; }
int blk_count(void) { return count; }

int blk_read(block_device_t *dev, uint64_t lba, uint32_t count_sectors, void *buf) {
    blk_ensure_init();
    uint8_t *out = (uint8_t *)buf;
    for (uint32_t i = 0; i < count_sectors; ++i) {
        uint64_t cur = lba + i;
        int found = -1;
        spinlock_acquire(&blk_lock);
        for (int s = 0; s < CACHE_SLOTS; ++s) {
            if (cache[s].valid && cache[s].dev == dev && cache[s].lba == cur) { found = s; break; }
        }
        if (found >= 0) { memcpy(out + i * 512, cache[found].data, 512); spinlock_release(&blk_lock); continue; }
        spinlock_release(&blk_lock);
        if (dev->read(dev, cur, 1, out + i * 512) != 0) return -1;
        spinlock_acquire(&blk_lock);
        cache_slot_t *slot = &cache[cache_next % CACHE_SLOTS];
        slot->dev = dev; slot->lba = cur; slot->valid = 1;
        memcpy(slot->data, out + i * 512, 512);
        cache_next++;
        spinlock_release(&blk_lock);
    }
    return 0;
}

void blk_cache_invalidate(block_device_t *dev) {
    blk_ensure_init();
    spinlock_acquire(&blk_lock);
    for (int s = 0; s < CACHE_SLOTS; ++s) if (cache[s].dev == dev) cache[s].valid = 0;
    spinlock_release(&blk_lock);
}

int blk_write(block_device_t *dev, uint64_t lba, uint32_t count_sectors, const void *buf) {
    if (!dev || !dev->write) return -1;
    blk_ensure_init();
    const uint8_t *in = (const uint8_t *)buf;
    for (uint32_t i = 0; i < count_sectors; ++i) {
        uint64_t cur = lba + i;
        if (dev->write(dev, cur, 1, in + i * 512) != 0) return -1;
        spinlock_acquire(&blk_lock);
        for (int s = 0; s < CACHE_SLOTS; ++s) {
            if (cache[s].valid && cache[s].dev == dev && cache[s].lba == cur) { memcpy(cache[s].data, in + i * 512, 512); break; }
        }
        spinlock_release(&blk_lock);
    }
    return 0;
}
