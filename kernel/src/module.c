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
int module_load_path(const char *path){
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

static int ends_with_drv(const char *path){
    int n=0; while(path[n]) ++n;
    return n>=4 && path[n-4]=='.' && path[n-3]=='d' && path[n-2]=='r' && path[n-1]=='v';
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
            if(line[0] && line[0]!='#' && ends_with_drv(line)){ if(module_load_path(line)==0) ++loaded; }
            if(end==0) break;
            line=p+1;
        }
        ++p;
    }
    kfree(buf);
    return loaded;
}
