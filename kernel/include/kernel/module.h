#ifndef TRIXIEOS_MODULE_H
#define TRIXIEOS_MODULE_H
#include <stdint.h>
#include <stddef.h>

#define MOD_MAGIC 0x4D4F4455u /* MODU: formato dos arquivos .drv */
#define MOD_VERSION 1
#define MOD_MAX 32
#define MOD_NAME_MAX 32

typedef struct {
    uint32_t magic;
    uint16_t version;
    uint16_t flags;
    uint32_t size;
    uint32_t entry_off;
    uint32_t exit_off;
    uint32_t strtab_off;
    uint32_t strtab_size;
    uint32_t deps_off;
    uint32_t deps_count;
    uint32_t checksum;
    char name[MOD_NAME_MAX];
} __attribute__((packed)) mod_header_t;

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
int module_load_drv(const char *path, void *api); /* ELF: entry(api) */
typedef int (*drv_load_fn)(const char *path);
int module_register_loader(int subsystem, drv_load_fn fn); /* por subsistema (DRV_SUB_*) */
int module_load_all(const char *cfg_path);
int module_load_scan(const char *root); /* varre a raiz e as subpastas por .drv */
int module_count(void);
const mod_info_t *module_get(int idx);

#endif
