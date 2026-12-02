/* kernel/modules/module.h */
#ifndef MODULE_H
#define MODULE_H
#include "../include/types.h"
#include "abi.h"

#define MODULE_MAGIC   0x4D4F4455u   /* "MODU" */
#define MODULE_VERSION 1u
#define MODULE_LOAD_ADDR 0x00E00000u /* destino dos .mod (14 MB, acima do heap) */
#define MODULE_REGION_SIZE (32u * 1024u * 1024u)   /* cobre todos os slots + futuros */

typedef int (*module_init_fn)(const kernel_api_t* api);
typedef void (*module_exit_fn)(void);
typedef struct module {
    const char* name;
    const char* version;
    module_init_fn init;   /* NULL quando o modulo ja foi executado via entry() */
    module_exit_fn exit;
    int loaded;
} module_t;

/* header do arquivo .mod: 64 bytes */
typedef struct __attribute__((packed)) {
    uint32_t magic;
    uint32_t version;
    uint32_t size;
    uint32_t entry_offset;
    uint32_t exit_offset;
    uint32_t deps_count;
    uint32_t deps_offset;
    uint32_t checksum;
    char name[32];
} module_header_t;          /* 64 bytes */

void module_register(module_t* m);
void module_init_all(void);
module_t* module_find(const char* name);
int module_load(const char* name);              /* carrega /system/kernel/modules/<nome>.mod */
int module_load_dir(const char* dirpath);       /* varre um diretorio e carrega todos os *.mod */
int module_count(void);                         /* quantos modulos ha no registro */
module_t* module_get(int i);                    /* modulo i-esimo (0..count-1), NULL fora da faixa */
void kernel_api_init(void);

/* APIs do kernel (trampolins para os modulos registrados) */
int igpu_blt_ready(void);
int igpu_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch);
int igpu_backlight_set(int percent);   /* 0..100 -> 0 ok, -1 sem suporte */
int igpu_backlight_get(void);          /* 0..100, -1 sem suporte */
void gfx2d_register_igpu(const igpu_api_t* t);
void igpu_report_blt(int ok);

void builtin_modules_register(void);

#endif
