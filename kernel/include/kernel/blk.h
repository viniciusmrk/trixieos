#ifndef TRIXIEOS_BLK_H
#define TRIXIEOS_BLK_H

#include <stdint.h>

typedef struct block_device {
    const char *name;
    uint32_t sector_size;
    uint64_t sector_count;
    int (*read)(struct block_device *dev, uint64_t lba, uint32_t count, void *buf);
    int (*write)(struct block_device *dev, uint64_t lba, uint32_t count, const void *buf);
    void *priv;
    int removable;      /* 1 = midia USB (pendrive/HD USB) */
    volatile int online; /* 1 = presente agora (USB: 0 apos desconexao) */
} block_device_t;

int blk_register(block_device_t *dev);
block_device_t *blk_get(int idx);
int blk_count(void);
int blk_read(block_device_t *dev, uint64_t lba, uint32_t count, void *buf);
int blk_write(block_device_t *dev, uint64_t lba, uint32_t count, const void *buf);
void blk_cache_invalidate(block_device_t *dev);

#endif /* TRIXIEOS_BLK_H */
