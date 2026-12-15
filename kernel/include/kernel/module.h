#ifndef TRIXIEOS_MODULE_H
#define TRIXIEOS_MODULE_H
#include <stdint.h>
#include <stddef.h>

#define MOD_MAGIC 0x4D4F4455u /* MODU: formato dos arquivos .drv */
#define MOD_VERSION 1
#define MOD_MAX 32
#define MOD_NAME_MAX 32

/* Regiao de carga dos .drv (contrato attic: bump allocator em
 * regiao identidade, VA==phys, 4KB aligned). O attic usava
 * 0x00E00000; aqui 0x02000000 porque no mapa atual a faixa
 * [4MB,32MB) e' reservada ao codigo de usuario (ELF em 16MB) —
 * a regiao [32MB,64MB) e' reservada no PMM (pmm.c) para o bump
 * nunca colidir com heap nem com user. */
#define MODULE_LOAD_ADDR 0x02000000u
#define MODULE_REGION_SIZE (32u * 1024u * 1024u)

typedef struct __attribute__((packed)) {
    uint32_t magic;
    uint32_t version;
    uint32_t size;
    uint32_t entry_offset;
    uint32_t exit_offset;
    uint32_t deps_count;
    uint32_t deps_offset; /* offset da RTAB no arquivo */
    uint32_t checksum;     /* CRC32 de img[0x20..] */
    char name[MOD_NAME_MAX];
} mod_header_t; /* 64 bytes (formato attic) */

typedef int (*mod_init_fn)(void *api);
typedef void (*mod_exit_fn)(void);

typedef struct {
    char name[MOD_NAME_MAX];
    int loaded;
    void *base;
    size_t size;
    mod_init_fn init;
    mod_exit_fn exit_fn;
} mod_info_t;

int module_init(void);
int module_load_path(const char *path);
typedef int (*drv_load_fn)(const char *path);
int module_register_loader(int subsystem, drv_load_fn fn); /* por subsistema (DRV_SUB_*) */
int module_load_scan(const char *root); /* varre a raiz e as subpastas por .drv */
int module_count(void);
const mod_info_t *module_get(int idx);

#endif
