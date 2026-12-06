#include "initramfs_core.h"
#include <kernel/serial.h>
#include <kernel/string.h>

#define MAX_FILES 64

static initramfs_file_t g_files[MAX_FILES];
static char g_names[MAX_FILES][128]; /* nomes copiados (nao apontar p/ stack!) */
static int g_file_count = 0;
static int g_available = 0;

void initramfs_init(const uint8_t *buf, uint32_t size) {
    g_file_count = 0;
    g_available = 0;

    if (!buf || size < 16) return;

    /* Check magic */
    char magic[9] = {0};
    for (int i = 0; i < 8 && i < (int)size; i++) magic[i] = buf[i];
    if (strcmp(magic, INITRAMFS_MAGIC) != 0) return;

    uint32_t off = 8;
    uint32_t count = *(uint32_t *)(buf + off);
    off += 4;

    if (count > MAX_FILES) count = MAX_FILES;

    for (uint32_t i = 0; i < count && off < size; i++) {
        if (off + 4 > size) break;
        uint32_t name_len = *(uint32_t *)(buf + off);
        off += 4;
        if (off + name_len > size) break;

        char name[256];
        for (uint32_t j = 0; j < name_len && j < 255; j++) name[j] = buf[off + j];
        name[name_len < 255 ? name_len : 255] = 0;
        off += name_len;

        if (off + 4 > size) break;
        uint32_t fsize = *(uint32_t *)(buf + off);
        off += 4;
        if (off + fsize > size) break;

        if (g_file_count < MAX_FILES) {
            for (uint32_t j = 0; j < name_len && j < 127; j++) g_names[g_file_count][j] = name[j];
            g_names[g_file_count][name_len < 127 ? name_len : 127] = 0;
            g_files[g_file_count].name = g_names[g_file_count];
            g_files[g_file_count].size = fsize;
            g_files[g_file_count].data = buf + off;
            g_file_count++;
        }
        off += fsize;
    }
    g_available = 1;
    serial_write("[KLOG] initramfs: files loaded\n");
}

const initramfs_file_t *initramfs_find(const char *name) {
    if (!g_available) return 0;
    for (int i = 0; i < g_file_count; i++) {
        if (strcmp(g_files[i].name, name) == 0) return &g_files[i];
    }
    return 0;
}

int initramfs_read(const char *name, void *out_buf, uint32_t out_size) {
    const initramfs_file_t *f = initramfs_find(name);
    if (!f) return -1;
    uint32_t copy = f->size < out_size ? f->size : out_size;
    for (uint32_t i = 0; i < copy; i++) ((uint8_t *)out_buf)[i] = f->data[i];
    return (int)copy;
}

int initramfs_available(void) {
    return g_available;
}
