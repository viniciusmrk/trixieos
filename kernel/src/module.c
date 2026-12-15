/* module.c - loader de drivers `.drv` (magic MODU), minimo e aditivo. */
#include <kernel/module.h>
#include <kernel/vfs.h>
#include <kernel/heap.h>
#include <kernel/string.h>
#include <kernel/serial.h>

static mod_info_t mods[MOD_MAX];
static int mod_n;

int module_init(void){ mod_n=0; for(int i=0;i<MOD_MAX;++i){ mods[i].loaded=0; mods[i].name[0]=0; mods[i].base=0; mods[i].size=0; } return 0; }
int module_count(void){ return mod_n; }
const mod_info_t *module_get(int idx){ if(idx<0||idx>=mod_n) return 0; return &mods[idx]; }

/* `.drv` = arquivo com mod_header_t no inicio; codigo em `entry_off`. */

/* ---- Loader ELF (ET_DYN/PIC) dos .drv ---- */
typedef struct { uint8_t e_ident[16]; uint16_t e_type, e_machine; uint32_t e_version; uint64_t e_entry, e_phoff, e_shoff; uint32_t e_flags; uint16_t e_ehsize, e_phentsize, e_phnum, e_shentsize, e_shnum, e_shstrndx; } __attribute__((packed)) Elf64_Ehdr;
typedef struct { uint32_t p_type, p_flags; uint64_t p_offset, p_vaddr, p_paddr, p_filesz, p_memsz, p_align; } __attribute__((packed)) Elf64_Phdr;
typedef struct { int64_t d_tag; uint64_t d_val; } __attribute__((packed)) Elf64_Dyn;
typedef struct { uint64_t r_offset, r_info; int64_t r_addend; } __attribute__((packed)) Elf64_Rela;
typedef struct { uint32_t st_name; uint8_t st_info, st_other; uint16_t st_shndx; uint64_t st_value, st_size; } __attribute__((packed)) Elf64_Sym;

#define ELF_PT_LOAD 1u
#define ELF_PT_DYNAMIC 2u
#define DT_NULL_E 0
#define DT_PLTRELSZ_E 2
#define DT_STRTAB_E 5
#define DT_SYMTAB_E 6
#define DT_RELA_E 7
#define DT_RELASZ_E 8
#define DT_RELAENT_E 9
#define DT_STRSZ_E 10
#define DT_SYMENT_E 11
#define DT_JMPREL_E 23
#define DT_PLTREL_E 20
#define SHN_UNDEF_E 0

static const struct { const char *name; void *addr; } drv_ksyms[] = {
    { "memcpy", (void*)memcpy }, { "memset", (void*)memset },
    { "memmove", (void*)memmove }, { "memcmp", (void*)memcmp },
    { "strlen", (void*)strlen }, { "strcmp", (void*)strcmp },
    { "strncmp", (void*)strncmp },
};
static void *drv_ksym_lookup(const char *name){
    for (unsigned i=0;i<sizeof(drv_ksyms)/sizeof(drv_ksyms[0]);++i)
        if (strcmp(drv_ksyms[i].name, name)==0) return drv_ksyms[i].addr;
    return 0;
}

static const uint8_t *elf_v2o(const Elf64_Ehdr *e, uint64_t vaddr){
    const Elf64_Phdr *ph = (const Elf64_Phdr*)((const uint8_t*)e + e->e_phoff);
    for (int i=0;i<e->e_phnum;++i){
        if (ph[i].p_type == ELF_PT_LOAD && vaddr >= ph[i].p_vaddr && vaddr < ph[i].p_vaddr + ph[i].p_filesz)
            return (const uint8_t*)e + ph[i].p_offset + (vaddr - ph[i].p_vaddr);
    }
    return 0;
}

static int elf_apply_relas(const Elf64_Ehdr *e, uint8_t *alloc, uint64_t bias, uint64_t minv,
                           const Elf64_Rela *relas, uint64_t count,
                           const Elf64_Sym *syms, const char *strtab){
    for (uint64_t i=0;i<count;++i){
        uint64_t off = relas[i].r_offset;
        uint32_t type = (uint32_t)relas[i].r_info;
        uint32_t symidx = (uint32_t)(relas[i].r_info >> 32);
        int64_t addend = (int64_t)relas[i].r_addend;
        uint64_t S = 0;
        if (symidx) {
            const Elf64_Sym *sym = &syms[symidx];
            if (sym->st_shndx != SHN_UNDEF_E) {
                S = bias + sym->st_value;
            } else {
                const char *nm = strtab + sym->st_name;
                void *a = drv_ksym_lookup(nm);
                if (!a) return -1;
                S = (uint64_t)(uintptr_t)a;
            }
        }
        uint64_t *loc64 = (uint64_t*)(alloc + (off - minv));
        uint32_t *loc32 = (uint32_t*)loc64;
        switch (type) {
            case 8: *loc64 = bias + (uint64_t)addend; break;              /* RELATIVE */
            case 6: case 7: *loc64 = S; break;                            /* GLOB_DAT/JUMP_SLOT */
            case 1: *loc64 = S + (uint64_t)addend; break;                 /* 64 */
            case 2: case 4: *loc32 = (uint32_t)(S + addend - (bias + off)); break; /* PC32/PLT32 */
            case 10: *loc32 = (uint32_t)(S + addend); break;              /* 32 */
            default: return -1;
        }
    }
    return 0;
}

static int elf_load_drv(const uint8_t *elf, size_t elfsz, void *api, uint8_t **out_base, size_t *out_span){
    if (elfsz < sizeof(Elf64_Ehdr)) return -1;
    const Elf64_Ehdr *e = (const Elf64_Ehdr*)elf;
    if (!(e->e_ident[0]==0x7f && e->e_ident[1]=='E' && e->e_ident[2]=='L' && e->e_ident[3]=='F')) return -1;
    if (e->e_ident[4] != 2 || e->e_machine != 0x3E || e->e_type != 3) return -1; /* 64-bit, x86-64, ET_DYN */
    if (e->e_phentsize != 56) return -1;
    if (e->e_phoff > elfsz || (size_t)e->e_phnum * 56 > elfsz - e->e_phoff) return -1;
    const Elf64_Phdr *ph = (const Elf64_Phdr*)(elf + e->e_phoff);
    uint64_t minv = ~0ull, maxv = 0;
    const Elf64_Phdr *dyn = 0;
    for (int i=0;i<e->e_phnum;++i){
        if (ph[i].p_type == ELF_PT_LOAD) {
            if (ph[i].p_vaddr < minv) minv = ph[i].p_vaddr;
            if (ph[i].p_vaddr + ph[i].p_memsz > maxv) maxv = ph[i].p_vaddr + ph[i].p_memsz;
        } else if (ph[i].p_type == ELF_PT_DYNAMIC) dyn = &ph[i];
    }
    if (!dyn || minv == ~0ull) return -1;
    size_t span = (size_t)(maxv - minv);
    uint8_t *alloc = (uint8_t*)kmalloc(span);
    if (!alloc) return -1;
    memset(alloc, 0, span);
    for (int i=0;i<e->e_phnum;++i){
        if (ph[i].p_type != ELF_PT_LOAD) continue;
        if (ph[i].p_offset + ph[i].p_filesz > elfsz) { kfree(alloc); return -1; }
        memcpy(alloc + (ph[i].p_vaddr - minv), elf + ph[i].p_offset, (size_t)ph[i].p_filesz);
    }
    uint64_t bias = (uint64_t)(uintptr_t)alloc - minv;
    /* tabela dinamica (lida do buffer do arquivo) */
    const Elf64_Dyn *dyntab = (const Elf64_Dyn*)(elf + dyn->p_offset);
    uint64_t ndyn = dyn->p_filesz / sizeof(Elf64_Dyn);
    const Elf64_Sym *syms = 0; const char *strtab = 0;
    const Elf64_Rela *rela = 0, *jmprel = 0;
    uint64_t relasz = 0, jmprelsz = 0, syment = sizeof(Elf64_Sym), relaent = sizeof(Elf64_Rela);
    uint64_t symtab_v = 0, strtab_v = 0;
    for (uint64_t i=0;i<ndyn;++i){
        switch (dyntab[i].d_tag) {
            case DT_SYMTAB_E: symtab_v = dyntab[i].d_val; break;
            case DT_STRTAB_E: strtab_v = dyntab[i].d_val; break;
            case DT_RELA_E: rela = (const Elf64_Rela*)elf_v2o(e, dyntab[i].d_val); break;
            case DT_RELASZ_E: relasz = dyntab[i].d_val; break;
            case DT_JMPREL_E: jmprel = (const Elf64_Rela*)elf_v2o(e, dyntab[i].d_val); break;
            case DT_PLTRELSZ_E: jmprelsz = dyntab[i].d_val; break;
            case DT_SYMENT_E: syment = dyntab[i].d_val; break;
            case DT_RELAENT_E: relaent = dyntab[i].d_val; break;
        }
    }
    syms = (const Elf64_Sym*)elf_v2o(e, symtab_v);
    strtab = (const char*)elf_v2o(e, strtab_v);
    if (!syms || !strtab) { kfree(alloc); return -1; }
    if (rela && relaent != sizeof(Elf64_Rela)) { kfree(alloc); return -1; }
    if (rela && elf_apply_relas(e, alloc, bias, minv, rela, relasz / sizeof(Elf64_Rela), syms, strtab) != 0) { kfree(alloc); return -1; }
    if (jmprel && elf_apply_relas(e, alloc, bias, minv, jmprel, jmprelsz / sizeof(Elf64_Rela), syms, strtab) != 0) { kfree(alloc); return -1; }
    /* entry: drv_entry na dynsym */
    uint64_t nsyms = (strtab_v > symtab_v) ? (strtab_v - symtab_v) / syment : 0;
    uint64_t entry = 0;
    for (uint64_t i=0;i<nsyms;++i){
        if (syms[i].st_shndx != SHN_UNDEF_E && strcmp(strtab + syms[i].st_name, "drv_entry") == 0) {
            entry = bias + syms[i].st_value;
            break;
        }
    }
    if (!entry) { kfree(alloc); return -1; }
    int rc = ((int (*)(void*))entry)(api);
    if (rc != 0) { kfree(alloc); return -1; }
    *out_base = alloc;
    *out_span = span;
    return 0;
}

static int module_load_internal(const char *path, void *api){
    if(!path || !vfs_is_mounted()) return -1;
    vfs_stat_t st;
    if(vfs_stat(path,&st)!=0 || st.size < sizeof(mod_header_t)) return -1;

    uint8_t *file = (uint8_t*)kmalloc(st.size);
    if(!file) return -1;
    if(vfs_read(path, file, st.size) < (int)sizeof(mod_header_t)) { kfree(file); return -1; }

    mod_header_t *h = (mod_header_t*)file;
    if(h->magic != MOD_MAGIC || h->version != MOD_VERSION) { kfree(file); return -1; }
    if(h->size < sizeof(mod_header_t) || h->size > st.size) { kfree(file); return -1; }

    /* size = total module image size; code/strtab inside file */
    size_t imagesz = h->size;
    uint8_t *img = (uint8_t*)kmalloc(imagesz);
    if(!img){ kfree(file); return -1; }
    memcpy(img, file, imagesz);
    kfree(file);

    /* simple checksum over image with checksum field zeroed (verify if set) */
    if(h->checksum){
        uint32_t sum=0; uint32_t *w=(uint32_t*)img; size_t words=imagesz/4;
        uint32_t saved=((mod_header_t*)img)->checksum; ((mod_header_t*)img)->checksum=0;
        for(size_t i=0;i<words;++i) sum += w[i];
        ((mod_header_t*)img)->checksum=saved;
        if(sum != saved){ kfree(img); return -1; }
    }

    /* Payload ELF (ET_DYN/PIC) apos o header .drv: loader de modulos. */
    if(imagesz > sizeof(mod_header_t) && img[sizeof(mod_header_t)]==0x7f && img[sizeof(mod_header_t)+1]=='E' && img[sizeof(mod_header_t)+2]=='L' && img[sizeof(mod_header_t)+3]=='F'){
        uint8_t *alloc=0; size_t span=0;
        if(elf_load_drv(img + sizeof(mod_header_t), imagesz - sizeof(mod_header_t), api, &alloc, &span) != 0){ kfree(img); return -1; }
        if(mod_n >= MOD_MAX){ kfree(img); kfree(alloc); return -1; }
        mod_info_t *m = &mods[mod_n];
        int i=0; for(;i<MOD_NAME_MAX-1 && h->name[i];++i) m->name[i]=h->name[i]; m->name[i]=0;
        m->base=alloc; m->size=span; m->loaded=1; m->init=0; m->exit_fn=0;
        ++mod_n;
        serial_write("[KLOG] DRV loaded "); serial_write(m->name); serial_write("\n");
        kfree(img);
        return 0;
    }

    if(mod_n >= MOD_MAX){ kfree(img); return -1; }
    mod_info_t *m = &mods[mod_n];
    /* name */
    int i=0; for(;i<MOD_NAME_MAX-1 && h->name[i];++i) m->name[i]=h->name[i]; m->name[i]=0;
    m->base=img; m->size=imagesz; m->loaded=0;
    m->init = h->entry_off ? (mod_init_fn)(img + h->entry_off) : 0;
    m->exit_fn = h->exit_off ? (mod_exit_fn)(img + h->exit_off) : 0;

    if(m->init){
        int r = m->init(0);
        if(r!=0){ kfree(img); m->base=0; m->init=0; m->exit_fn=0; return r; }
    }
    m->loaded=1; ++mod_n;
    serial_write("[KLOG] DRV loaded "); serial_write(m->name); serial_write("\n");
    return 0;
}

int module_load_path(const char *path){ return module_load_internal(path, 0); }
int module_load_drv(const char *path, void *api){ return module_load_internal(path, api); }

typedef struct { int subsystem; drv_load_fn load; } drv_loader_t;
static drv_loader_t drv_loaders[8];
static int drv_loader_n;

int module_register_loader(int subsystem, drv_load_fn fn){
    if (!fn || subsystem <= 0) return -1;
    for (int i=0;i<drv_loader_n;++i) if (drv_loaders[i].subsystem == subsystem) { drv_loaders[i].load = fn; return 0; }
    if (drv_loader_n >= 8) return -1;
    drv_loaders[drv_loader_n].subsystem = subsystem;
    drv_loaders[drv_loader_n].load = fn;
    ++drv_loader_n;
    return 0;
}

static int ends_with_drv(const char *path){
    int n=0; while(path[n]) ++n;
    return n>=4 && path[n-4]=='.' && path[n-3]=='d' && path[n-2]=='r' && path[n-1]=='v';
}

/* Despacha um .drv pelo subsistema do header (flags byte 0) ao
 * loader registrado; lista o arquivo antes (scan do boot). */
static int module_load_dispatch(const char *path){
    serial_write("[KLOG] DRV scan ");
    serial_write(path);
    serial_write("\n");
    uint8_t *hb=(uint8_t*)kmalloc(sizeof(mod_header_t));
    int sub=-1;
    if(hb && vfs_read(path, hb, sizeof(mod_header_t)) >= 8){
        mod_header_t *mh=(mod_header_t*)hb;
        if(mh->magic==MOD_MAGIC) sub = mh->flags & 0xFF;
    }
    if(hb) kfree(hb);
    drv_load_fn lf=0;
    for(int li=0;li<drv_loader_n;++li) if(drv_loaders[li].subsystem==sub) lf=drv_loaders[li].load;
    if(lf) return lf(path);
    serial_write("[KLOG] DRV skip ");
    serial_write(path);
    serial_write(" (sem loader do subsistema)\n");
    return -1;
}

static void drv_path_join(char *out, size_t cap, const char *a, const char *b){
    size_t n=0;
    while(a[n] && n+1<cap){ out[n]=a[n]; ++n; }
    if(n==0 || out[n-1]!='/'){ if(n+1<cap) out[n++]='/'; }
    size_t i=0;
    while(b[i] && n+1<cap){ out[n++]=b[i++]; }
    out[n]=0;
}

static int drv_is_dot(const char *name){
    return name[0]=='.' && (name[1]==0 || (name[1]=='.' && name[2]==0));
}

/* Varredura de drivers: lista root/*.drv e root/<subsistema>/*.drv,
 * despachando cada um pelo subsistema do header. */
int module_load_scan(const char *root){
    if(!root || !vfs_is_mounted()) return -1;
    vfs_node_t *nodes=(vfs_node_t*)kmalloc(sizeof(vfs_node_t)*32);
    if(!nodes) return -1;
    int loaded=0;
    int n=vfs_list(root, nodes, 32);
    if(n<0){ kfree(nodes); return -1; }
    for(int i=0;i<n;++i){
        if(drv_is_dot(nodes[i].name)) continue;
        char path[160];
        drv_path_join(path, sizeof(path), root, nodes[i].name);
        if(nodes[i].type==2){
            vfs_node_t *sub=(vfs_node_t*)kmalloc(sizeof(vfs_node_t)*32);
            if(!sub) continue;
            int m=vfs_list(path, sub, 32);
            if(m>0){
                for(int j=0;j<m;++j){
                    if(sub[j].type==1 && ends_with_drv(sub[j].name)){
                        char full[192];
                        drv_path_join(full, sizeof(full), path, sub[j].name);
                        if(module_load_dispatch(full)==0) ++loaded;
                    }
                }
            }
            kfree(sub);
        } else if(nodes[i].type==1 && ends_with_drv(nodes[i].name)){
            if(module_load_dispatch(path)==0) ++loaded;
        }
    }
    kfree(nodes);
    return loaded;
}

int module_load_all(const char *cfg_path){
    if(!cfg_path || !vfs_is_mounted()) return -1;
    vfs_stat_t st; if(vfs_stat(cfg_path,&st)!=0 || st.size==0) return -1;
    uint8_t *buf=(uint8_t*)kmalloc(st.size+1); if(!buf) return -1;
    int r=vfs_read(cfg_path, buf, st.size); if(r<0){ kfree(buf); return -1; }
    buf[r]=0;
    /* one path per line */
    int loaded=0; char *p=(char*)buf; char *line=p;
    for(;;){
        if(*p=='\n' || *p==0){
            int end=*p; *p=0;
            /* trim CR */
            int L=0; while(line[L]) ++L; if(L>0 && line[L-1]=='\r') line[L-1]=0;
            if(line[0] && line[0]!='#' && ends_with_drv(line)){ if(module_load_dispatch(line)==0) ++loaded; }
            if(end==0) break;
            line=p+1;
        }
        ++p;
    }
    kfree(buf);
    return loaded;
}
