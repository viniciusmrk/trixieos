/* module.c - loader de drivers `.drv` (contrato attic).
 *
 * Formato: binario flat base-0 (scripts/mk_drv.py) com header de
 * 64 bytes (mod_header_t) + corpo + RTAB (tabela de relocacao
 * absoluta). O loader copia o corpo para a regiao de modulos
 * (bump allocator, identidade VA==phys), aplica a RTAB
 * (*(dst+off) = dst+add) e chama entry(kernel_api_t*). O modulo
 * chama o kernel somente pelos ponteiros da api injetada e se
 * registra via callbacks (ex.: igpu_register). Falha de um .drv
 * nao derruba o boot: o proximo e' tentado (BasicGfx embutido
 * cobre a GPU sem o modulo Intel). */
#include <kernel/module.h>
#include <kernel/drv_api.h>
#include <kernel/driver.h>
#include <kernel/vfs.h>
#include <kernel/heap.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/pci.h>
#include <kernel/timer.h>
#include <kernel/vmm.h>

static mod_info_t mods[MOD_MAX];
static int mod_n;

/* ---------- API do kernel injetada nos modulos (kernel_api_t) ---------- */
static kernel_api_t g_api;

static void api_serial_puts(const char *s) { serial_write(s); }
static void *api_kmalloc(uint32_t sz) { return kmalloc(sz); }
static void api_kfree(void *p) { kfree(p); }
static uint32_t api_pci_read(uint8_t b, uint8_t d, uint8_t f, uint32_t reg) {
    return pci_read_config32(b, d, f, (uint8_t)reg);
}
static void api_pci_write(uint8_t b, uint8_t d, uint8_t f, uint32_t reg, uint32_t v) {
    pci_write_config32(b, d, f, (uint8_t)reg, v);
}
static void api_memcpy(void *dst, const void *src, uint32_t n) { memcpy(dst, src, n); }
static void api_memset(void *dst, uint8_t c, uint32_t n) { memset(dst, c, n); }
static uint32_t api_memcmp(const void *a, const void *b, uint32_t n) { return (uint32_t)memcmp(a, b, n); }
static uint32_t api_strlen(const char *s) { return (uint32_t)strlen(s); }
static uint32_t api_strcmp(const char *a, const char *b) { return (uint32_t)strcmp(a, b); }
static uint64_t api_pit_ticks(void) { return timer_get_ticks(); }
static volatile uint32_t *api_mmio_map(uint64_t phys, uint32_t size) {
    /* Identidade (mapa atual cobre 0..4GB e e' estendido a RAM):
     * garante o mapeamento e devolve o endereco fisico como VA. */
    vmm_map_mmio(phys, size);
    return (volatile uint32_t *)(uintptr_t)phys;
}
static void api_mmio_unmap(volatile uint32_t *p, uint32_t size) { (void)p; (void)size; }
static void api_igpu_register(const igpu_exports_t *t) { igpu_module_register(t); }
static void api_igpu_report_blt(int ok) { igpu_module_report_blt(ok); }

static void kernel_api_init(void) {
    g_api.serial_puts     = api_serial_puts;
    g_api.kmalloc         = api_kmalloc;
    g_api.kfree           = api_kfree;
    g_api.pci_config_read = api_pci_read;
    g_api.pci_config_write = api_pci_write;
    g_api.memcpy          = api_memcpy;
    g_api.memset          = api_memset;
    g_api.memcmp          = api_memcmp;
    g_api.strlen          = api_strlen;
    g_api.strcmp          = api_strcmp;
    g_api.pit_ticks       = api_pit_ticks;
    g_api.mmio_map        = api_mmio_map;
    g_api.mmio_unmap      = api_mmio_unmap;
    g_api.igpu_register   = api_igpu_register;
    g_api.igpu_report_blt = api_igpu_report_blt;
}

/* ---------- CRC32 (polinomio 0xEDB88320, contrato attic) ---------- */
static uint32_t crc32_table[256];
static int crc32_ready;
static void crc32_init(void) {
    for (uint32_t i = 0; i < 256; i++) {
        uint32_t c = i;
        for (int j = 0; j < 8; j++) c = (c & 1) ? (c >> 1) ^ 0xEDB88320u : c >> 1;
        crc32_table[i] = c;
    }
    crc32_ready = 1;
}
static uint32_t crc32_calc(const void *data, uint32_t len) {
    if (!crc32_ready) crc32_init();
    const uint8_t *p = (const uint8_t *)data;
    uint32_t c = 0xFFFFFFFFu;
    for (uint32_t i = 0; i < len; i++) c = crc32_table[(c ^ p[i]) & 0xFF] ^ (c >> 8);
    return c ^ 0xFFFFFFFFu;
}

/* ---------- bump allocator da regiao de modulos ---------- */
#define MOD_ALIGN 0x1000ull
#define MOD_REGION_END ((uint64_t)MODULE_LOAD_ADDR + (uint64_t)MODULE_REGION_SIZE)
static uint64_t g_mod_bump;

static uint64_t mod_alloc(uint32_t bytes) {
    uint64_t a = (g_mod_bump + MOD_ALIGN - 1) & ~(MOD_ALIGN - 1);
    uint64_t end = a + bytes;
    if (end > MOD_REGION_END) return 0;
    g_mod_bump = end;
    return a;
}

static void log_hex64(uint64_t v) {
    char buf[19];
    const char *hexd = "0123456789abcdef";
    buf[0] = '0'; buf[1] = 'x';
    for (int i = 0; i < 16; i++) buf[2 + i] = hexd[(v >> (60 - i * 4)) & 0xF];
    buf[18] = 0;
    serial_write(buf);
}

typedef int (*module_entry_fn)(const kernel_api_t *api);

/* Carrega a imagem ja' lida do disco: valida header+CRC32, copia o
 * corpo flat para o proximo slot do bump, aplica a RTAB e chama
 * entry(&g_api). Retorna 0 se o modulo entrou (registrado). */
static int try_load(const char *path, const uint8_t *img, uint32_t size) {
    if (size < sizeof(mod_header_t)) return -3;
    const mod_header_t *h = (const mod_header_t *)img;
    if (h->magic != MOD_MAGIC)     { serial_write("[KLOG] DRV magic invalido "); serial_write(path); serial_write("\n"); return -4; }
    if (h->version != MOD_VERSION) { serial_write("[KLOG] DRV versao invalida "); serial_write(path); serial_write("\n"); return -5; }
    if (h->size != size)           { serial_write("[KLOG] DRV tamanho invalido "); serial_write(path); serial_write("\n"); return -6; }
    /* CRC32 sobre img[0x20..] (attic: 0x1C+4, apos o campo checksum) */
    uint32_t crc = crc32_calc(img + 0x20, size - 0x20);
    if (crc != h->checksum)        { serial_write("[KLOG] DRV CRC32 invalido "); serial_write(path); serial_write("\n"); return -7; }
    if (h->entry_offset >= size)   { serial_write("[KLOG] DRV entry invalido "); serial_write(path); serial_write("\n"); return -8; }
    if (mod_n >= MOD_MAX)          { serial_write("[KLOG] DRV tabela cheia\n"); return -9; }
    /* RTAB obrigatoria: sem correcao de ponteiros, um modulo base-0
     * copiado para endereco arbitrario corromperia a memoria. */
    if (h->deps_offset == 0 || h->deps_offset >= size ||
        h->deps_offset <= (uint32_t)sizeof(mod_header_t)) {
        serial_write("[KLOG] DRV sem RTAB "); serial_write(path); serial_write("\n"); return -16;
    }
    const uint8_t *rtab = img + h->deps_offset;
    if (rtab[0] != 'R' || rtab[1] != 'T' || rtab[2] != 'A' || rtab[3] != 'B') {
        serial_write("[KLOG] DRV RTAB invalida "); serial_write(path); serial_write("\n"); return -17;
    }
    uint32_t rel_count = *(const uint32_t *)(rtab + 4);
    uint32_t mem_len   = *(const uint32_t *)(rtab + 8);
    uint32_t flat_len  = h->deps_offset - (uint32_t)sizeof(mod_header_t);
    if (mem_len < flat_len) mem_len = flat_len;
    if ((uint64_t)(size - h->deps_offset) < 12ull + (uint64_t)rel_count * 16ull) {
        serial_write("[KLOG] DRV RTAB truncada "); serial_write(path); serial_write("\n"); return -19;
    }
    if (h->entry_offset >= mem_len) {
        serial_write("[KLOG] DRV entry fora da imagem "); serial_write(path); serial_write("\n"); return -8;
    }
    /* o corpo do .drv carrega codigo/dados + RTAB (teto do attic) */
    if ((uint32_t)sizeof(mod_header_t) + mem_len > 0x00800000u + (uint32_t)sizeof(mod_header_t)) {
        serial_write("[KLOG] DRV imagem grande demais "); serial_write(path); serial_write("\n"); return -13;
    }
    uint64_t addr = mod_alloc(mem_len);
    if (!addr) {
        serial_write("[KLOG] DRV regiao esgotada "); serial_write(path); serial_write("\n"); return -18;
    }
    uint8_t *dst = (uint8_t *)(uintptr_t)addr;
    memcpy(dst, img + sizeof(mod_header_t), flat_len);
    if (mem_len > flat_len) memset(dst + flat_len, 0, mem_len - flat_len); /* .bss */
    /* aplica RTAB: *(uint64_t*)(dst + off) = dst + add */
    {
        const uint8_t *rp = rtab + 12;
        for (uint32_t i = 0; i < rel_count; i++) {
            uint64_t off = *(const uint64_t *)(rp + i * 16);
            uint64_t add = *(const uint64_t *)(rp + i * 16 + 8);
            if (off > (uint64_t)mem_len || (uint64_t)mem_len - off < 8) {
                serial_write("[KLOG] DRV reloc fora da imagem "); serial_write(path); serial_write("\n"); return -19;
            }
            *(uint64_t *)(dst + off) = (uint64_t)(uintptr_t)dst + add;
        }
    }
    kernel_api_init();
    module_entry_fn entry = (module_entry_fn)(dst + h->entry_offset);
    int ret = entry(&g_api);
    if (ret != 0) {
        serial_write("[KLOG] DRV entry falhou rc="); log_hex64((uint64_t)(uint32_t)ret);
        serial_write(" "); serial_write(path); serial_write("\n");
        return -14;
    }
    mod_info_t *m = &mods[mod_n];
    int i = 0;
    while (i < MOD_NAME_MAX - 1 && h->name[i]) { m->name[i] = h->name[i]; i++; }
    m->name[i] = 0;
    m->base = dst; m->size = mem_len; m->loaded = 1; m->init = 0; m->exit_fn = 0;
    ++mod_n;
    serial_write("[KLOG] DRV loaded ");
    serial_write(m->name[0] ? m->name : path);
    serial_write(" @ "); log_hex64(addr);
    serial_write("\n");
    return 0;
}

int module_init(void) {
    mod_n = 0;
    g_mod_bump = MODULE_LOAD_ADDR;
    for (int i = 0; i < MOD_MAX; ++i) {
        mods[i].loaded = 0; mods[i].name[0] = 0;
        mods[i].base = 0; mods[i].size = 0; mods[i].init = 0; mods[i].exit_fn = 0;
    }
    return 0;
}
int module_count(void) { return mod_n; }
const mod_info_t *module_get(int idx) { if (idx < 0 || idx >= mod_n) return 0; return &mods[idx]; }

#define DRV_FILE_MAX (16u * 1024u * 1024u)

int module_load_path(const char *path) {
    if (!path || !vfs_is_mounted()) return -1;
    vfs_stat_t st;
    if (vfs_stat(path, &st) != 0 || st.size < sizeof(mod_header_t) || st.size > DRV_FILE_MAX) return -1;
    uint8_t *file = (uint8_t *)kmalloc((size_t)st.size);
    if (!file) return -1;
    int rd = vfs_read(path, file, (size_t)st.size);
    if (rd != (int)st.size) { kfree(file); return -1; }
    int r = try_load(path, file, (uint32_t)st.size);
    kfree(file);
    return r;
}

/* ---------- registro de loaders por subsistema ---------- */
typedef struct { int subsystem; drv_load_fn load; } drv_loader_t;
static drv_loader_t drv_loaders[8];
static int drv_loader_n;

int module_register_loader(int subsystem, drv_load_fn fn) {
    if (!fn || subsystem <= 0) return -1;
    for (int i = 0; i < drv_loader_n; ++i)
        if (drv_loaders[i].subsystem == subsystem) { drv_loaders[i].load = fn; return 0; }
    if (drv_loader_n >= 8) return -1;
    drv_loaders[drv_loader_n].subsystem = subsystem;
    drv_loaders[drv_loader_n].load = fn;
    ++drv_loader_n;
    return 0;
}

static int ends_with_drv(const char *path) {
    int n = 0; while (path[n]) ++n;
    return n >= 4 && path[n - 4] == '.' && path[n - 3] == 'd' && path[n - 2] == 'r' && path[n - 1] == 'v';
}

/* Subsistema pelo nome da subpasta de /system/driver/<subsistema>/ */
static int subsystem_from_dir(const char *name) {
    if (strcmp(name, "gpu") == 0)   return DRV_SUB_GPU;
    if (strcmp(name, "audio") == 0) return DRV_SUB_AUDIO;
    if (strcmp(name, "net") == 0)   return DRV_SUB_NET;
    if (strcmp(name, "block") == 0) return DRV_SUB_BLOCK;
    if (strcmp(name, "usb") == 0)   return DRV_SUB_USB;
    if (strcmp(name, "input") == 0) return DRV_SUB_INPUT;
    return DRV_SUB_OTHER;
}

static drv_load_fn loader_for(int subsystem) {
    for (int li = 0; li < drv_loader_n; ++li)
        if (drv_loaders[li].subsystem == subsystem) return drv_loaders[li].load;
    return 0;
}

static void drv_path_join(char *out, size_t cap, const char *a, const char *b) {
    size_t n = 0;
    while (a[n] && n + 1 < cap) { out[n] = a[n]; ++n; }
    if (n == 0 || out[n - 1] != '/') { if (n + 1 < cap) out[n++] = '/'; }
    size_t i = 0;
    while (b[i] && n + 1 < cap) { out[n++] = b[i++]; }
    out[n] = 0;
}

static int drv_is_dot(const char *name) {
    return name[0] == '.' && (name[1] == 0 || (name[1] == '.' && name[2] == 0));
}

/* Varredura de drivers: lista cada .drv encontrado (DRV scan) e
 * despacha pelo subsistema da subpasta ao loader registrado;
 * falha de um modulo nao derruba o boot. */
int module_load_scan(const char *root) {
    if (!root || !vfs_is_mounted()) return -1;
    vfs_node_t *nodes = (vfs_node_t *)kmalloc(sizeof(vfs_node_t) * 32);
    if (!nodes) return -1;
    int loaded = 0;
    int n = vfs_list(root, nodes, 32);
    if (n < 0) { kfree(nodes); return -1; }
    for (int i = 0; i < n; ++i) {
        if (drv_is_dot(nodes[i].name)) continue;
        char path[160];
        drv_path_join(path, sizeof(path), root, nodes[i].name);
        if (nodes[i].type == 2) {
            int sub = subsystem_from_dir(nodes[i].name);
            drv_load_fn lf = loader_for(sub);
            vfs_node_t *subnodes = (vfs_node_t *)kmalloc(sizeof(vfs_node_t) * 32);
            if (!subnodes) continue;
            int m = vfs_list(path, subnodes, 32);
            if (m > 0) {
                for (int j = 0; j < m; ++j) {
                    if (subnodes[j].type == 1 && ends_with_drv(subnodes[j].name)) {
                        char full[192];
                        drv_path_join(full, sizeof(full), path, subnodes[j].name);
                        serial_write("[KLOG] DRV scan ");
                        serial_write(full);
                        serial_write("\n");
                        if (lf) {
                            if (lf(full) == 0) ++loaded;
                            else { serial_write("[KLOG] DRV falhou "); serial_write(full); serial_write("\n"); }
                        } else {
                            serial_write("[KLOG] DRV skip ");
                            serial_write(full);
                            serial_write(" (sem loader do subsistema)\n");
                        }
                    }
                }
            }
            kfree(subnodes);
        } else if (nodes[i].type == 1 && ends_with_drv(nodes[i].name)) {
            serial_write("[KLOG] DRV scan ");
            serial_write(path);
            serial_write("\n");
            serial_write("[KLOG] DRV skip ");
            serial_write(path);
            serial_write(" (subsistema = subpasta de driver)\n");
        }
    }
    kfree(nodes);
    return loaded;
}
