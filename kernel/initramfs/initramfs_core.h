#ifndef TRIXIEOS_INITRAMFS_H
#define TRIXIEOS_INITRAMFS_H

#include <stdint.h>

/* Simple initramfs header - files stored as:
   [magic "TRIXIEFS"][uint32_t count]
   per file: [uint32_t name_len][char name[]][uint32_t size][uint8_t data[]]
*/

#define INITRAMFS_MAGIC "TRIXIEFS"

typedef struct {
    const char *name;
    uint32_t size;
    const uint8_t *data;
} initramfs_file_t;

/* Initialize initramfs from a memory buffer */
void initramfs_init(const uint8_t *buf, uint32_t size);

/* Find a file in initramfs */
const initramfs_file_t *initramfs_find(const char *name);

/* Read file data into buffer (returns bytes read, or -1) */
int initramfs_read(const char *name, void *out_buf, uint32_t out_size);

/* Check if initramfs is available */
int initramfs_available(void);

#endif
