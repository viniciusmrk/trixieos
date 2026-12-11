#include <kernel/blk.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>
#include <kernel/serial.h>
#include <kernel/pmm.h>

#define MAX_BLK 8
/* Cache de setores direto-mapeado: 16384 slots (~8MiB) alocados
 * via PMM na primeira leitura. Com 2-8GB de RAM sobrando, trocar
 * disco por memoria e' o ganho facil (apps/BMPs/fontes relidos a
 * cada abertura). Lookup O(1) por hash(dev,lba) — o antigo varria
 * 32 slots linearmente com round-robin (16KB, thrash constante). */
#define CACHE_SLOTS 16384u
#define CACHE_MASK (CACHE_SLOTS - 1u)

typedef struct {
    block_device_t *dev;
    uint64_t lba;
    uint8_t data[512];
    uint8_t valid;
} cache_slot_t;

static block_device_t *devs[MAX_BLK];
static int count;
static cache_slot_t *cache;
static spinlock_t blk_lock;

static void blk_ensure_init(void){ static int inited; if(!inited){ spinlock_init(&blk_lock); inited=1; } }
static int blk_cache_ensure(void){
    if(cache) return 1;
    spinlock_acquire(&blk_lock); /* alocacao unica sob corrida de CPUs */
    if(cache){ spinlock_release(&blk_lock); return 1; }
    uint32_t bytes = sizeof(cache_slot_t) * CACHE_SLOTS;
    uint32_t npages = (bytes + 4095u) / 4096u;
    cache = (cache_slot_t*)pmm_alloc_pages(npages);
    if(cache) memset(cache, 0, bytes);
    spinlock_release(&blk_lock);
    if(!cache) return 0; /* sem RAM: leitura direta, sem cache */
    serial_write("[KLOG] blk: cache de setores ");
    { static const char *dg="0123456789"; char b[16]; int i=0; uint32_t v=CACHE_SLOTS; char t[12]; int k=0; while(v){t[k++]=(char)('0'+v%10); v/=10;} while(k) b[i++]=t[--k]; b[i]=0; serial_write(b); }
    serial_write(" slots via PMM\n");
    return 1;
}
static uint32_t blk_cache_idx(block_device_t *dev, uint64_t lba){
    uint64_t h = lba * 0x9E3779B97F4A7C15ull;
    h ^= (uint64_t)(uintptr_t)dev * 0xBF58476D1CE4E5B9ull;
    h ^= h >> 29;
    return (uint32_t)(h & CACHE_MASK);
}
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
    int have_cache = blk_cache_ensure();
    uint8_t *out = (uint8_t *)buf;
    /* Runs de misses vao ao disco num comando so (ate 128 setores,
     * o bounce do AHCI): antes era 1 comando/setor — um ELF de
     * 1MB eram ~2000 comandos AHCI e segundos de load. */
    uint32_t i = 0;
    while (i < count_sectors) {
        if (have_cache) {
            while (i < count_sectors) {
                uint64_t cur = lba + i;
                uint32_t s = blk_cache_idx(dev, cur);
                spinlock_acquire(&blk_lock);
                if (cache[s].valid && cache[s].dev == dev && cache[s].lba == cur) {
                    memcpy(out + i * 512, cache[s].data, 512);
                    spinlock_release(&blk_lock);
                    i++;
                } else {
                    spinlock_release(&blk_lock);
                    break;
                }
            }
            if (i >= count_sectors) break;
        }
        uint32_t run = 0;
        if (have_cache) {
            while (i + run < count_sectors && run < 128) {
                uint64_t cur = lba + i + run;
                uint32_t s = blk_cache_idx(dev, cur);
                spinlock_acquire(&blk_lock);
                int hit = cache[s].valid && cache[s].dev == dev && cache[s].lba == cur;
                spinlock_release(&blk_lock);
                if (hit) break;
                run++;
            }
        } else {
            run = count_sectors - i;
            if (run > 128) run = 128;
        }
        if (run == 0) run = 1;
        if (dev->read(dev, lba + i, run, out + i * 512) != 0) return -1;
        if (have_cache) {
            for (uint32_t j = 0; j < run; j++) {
                uint64_t cur = lba + i + j;
                uint32_t s = blk_cache_idx(dev, cur);
                spinlock_acquire(&blk_lock);
                cache[s].dev = dev; cache[s].lba = cur; cache[s].valid = 1;
                memcpy(cache[s].data, out + (i + j) * 512, 512);
                spinlock_release(&blk_lock);
            }
        }
        i += run;
    }
    return 0;
}

void blk_cache_invalidate(block_device_t *dev) {
    blk_ensure_init();
    if(!cache) return;
    spinlock_acquire(&blk_lock);
    for (uint32_t s = 0; s < CACHE_SLOTS; ++s) if (cache[s].valid && cache[s].dev == dev) cache[s].valid = 0;
    spinlock_release(&blk_lock);
}

int blk_write(block_device_t *dev, uint64_t lba, uint32_t count_sectors, const void *buf) {
    if (!dev || !dev->write) return -1;
    blk_ensure_init();
    const uint8_t *in = (const uint8_t *)buf;
    /* Um comando so p/ a faixa (driver quebra em chunks); antes
     * era 1 comando AHCI por setor. */
    if (dev->write(dev, lba, count_sectors, in) != 0) {
        if (cache) { /* falha parcial pode ter gravado algo: invalida a faixa */
            for (uint32_t i = 0; i < count_sectors; i++) {
                uint32_t s = blk_cache_idx(dev, lba + i);
                spinlock_acquire(&blk_lock);
                if (cache[s].valid && cache[s].dev == dev && cache[s].lba == lba + i) cache[s].valid = 0;
                spinlock_release(&blk_lock);
            }
        }
        return -1;
    }
    if(cache){
        for (uint32_t i = 0; i < count_sectors; i++) {
            uint64_t cur = lba + i;
            uint32_t s = blk_cache_idx(dev, cur);
            spinlock_acquire(&blk_lock);
            if (cache[s].valid && cache[s].dev == dev && cache[s].lba == cur) memcpy(cache[s].data, in + i * 512, 512);
            spinlock_release(&blk_lock);
        }
    }
    return 0;
}
