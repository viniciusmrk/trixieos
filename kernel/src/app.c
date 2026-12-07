#include <kernel/app.h>
#include <kernel/vfs.h>
#include <kernel/string.h>
#include <kernel/serial.h>
#include <kernel/heap.h>
#include <kernel/drivers/usb/usb.h>

static void trim(char *s){ char *p=s; while(*p==' '||*p=='\t'||*p=='\r'||*p=='\n') p++; if(p!=s) memmove(s,p,strlen(p)+1); size_t l=strlen(s); while(l>0 && (s[l-1]==' '||s[l-1]=='\t'||s[l-1]=='\r'||s[l-1]=='\n')) s[--l]=0; }
static int ends_with(const char *s,const char *suf){ size_t ls=strlen(s), lf=strlen(suf); if(lf>ls) return 0; return strcmp(s+ls-lf,suf)==0; }

static int parse_kv_buf(const char *buf, int len, app_info_t *a){
    a->name[0]=a->exec[0]=a->icon[0]=0; a->present=1;
    a->version[0]=a->author[0]=a->description[0]=a->deps[0]=0;
    int i=0;
    while(i<len){
        char line[128]; int li=0;
        while(i<len && buf[i]!='\n' && li<127) line[li++]=buf[i++];
        if(i<len && buf[i]=='\n') i++;
        line[li]=0; trim(line);
        if(line[0]==0 || line[0]=='#') continue;
        char *eq=0; for(int j=0;line[j];++j) if(line[j]=='='){ eq=&line[j]; break; }
        if(!eq) continue; *eq=0; char *k=line,*v=eq+1; trim(k); trim(v);
        if(strcmp(k,"name")==0) strncpy(a->name,v,sizeof(a->name)-1);
        else if(strcmp(k,"exec")==0 || strcmp(k,"entry")==0) strncpy(a->exec,v,sizeof(a->exec)-1);
        else if(strcmp(k,"icon")==0) strncpy(a->icon,v,sizeof(a->icon)-1);
        else if(strcmp(k,"version")==0) strncpy(a->version,v,sizeof(a->version)-1);
        else if(strcmp(k,"author")==0) strncpy(a->author,v,sizeof(a->author)-1);
        else if(strcmp(k,"description")==0) strncpy(a->description,v,sizeof(a->description)-1);
        else if(strcmp(k,"deps")==0) strncpy(a->deps,v,sizeof(a->deps)-1);
    }
    return a->name[0]?0:-1;
}

static int mkdir_p(const char *path){
    char tmp[128]; size_t n=strlen(path); if(n>=sizeof(tmp)) return -1;
    memcpy(tmp,path,n+1);
    for(size_t i=1;i<=n;++i){
        if(tmp[i]=='/' || tmp[i]==0){
            char c=tmp[i]; tmp[i]=0;
            vfs_mkdir(tmp);
            tmp[i]=c;
        }
    }
    return 0;
}

static int write_file(const char *path,const void *data,size_t len){
    serial_write("[KLOG] EXT: write "); serial_write(path); serial_write("\n");
    char parent[128]; strncpy(parent,path,sizeof(parent)-1); parent[sizeof(parent)-1]=0;
    for(int i=(int)strlen(parent)-1;i>0;--i){ if(parent[i]=='/'){ parent[i]=0; mkdir_p(parent); break; } }
    int wr = vfs_write(path,data,len);
    serial_write("[KLOG] EXT: done "); serial_write(path); serial_write("\n");
    return wr;
}

static uint32_t tar_oct(const char *s, int n){
    uint32_t v=0; for(int i=0;i<n && s[i];++i){ char c=s[i]; if(c<'0'||c>'7') continue; v=(v<<3)+(uint32_t)(c-'0'); }
    return v;
}

static void txpk_install_dir(const char *id, char *out, size_t cap){
    strncpy(out,"/aplicativos/",cap-1); out[cap-1]=0;
    strncat(out,id,cap-strlen(out)-1);
}

/* Read-only: find manifest.txpk in tar and fill app info. Reads incrementally to avoid full file reads. */
static int txpk_read_manifest(const char *pkg_path, const char *id, app_info_t *out){
    vfs_stat_t st;
    if(vfs_stat(pkg_path,&st)!=0 || st.size==0) return -1;
    char outdir[128]; txpk_install_dir(id, outdir, sizeof(outdir));
    uint8_t hdr[512];
    size_t off = 0, fsz_total = st.size;
    while(off + 512 <= fsz_total){
        int rd = vfs_read_at(pkg_path, hdr, 512, off);
        if(rd < 512) break;
        int empty = 1; for(int i=0;i<512;++i) if(hdr[i]!=0){ empty=0; break; }
        if(empty) break;
        char name[101]; memcpy(name,hdr,100); name[100]=0;
        for(int i=99;i>=0 && (name[i]==0||name[i]==' ');--i) name[i]=0;
        uint32_t fsz = tar_oct((const char*)hdr+124, 12);
        char type = (char)hdr[156]; if(type==0) type='0';
        size_t data_off = off + 512;
        size_t next = off + 512 + ((fsz + 511u) & ~511u);
        const char *nm = name;
        if(nm[0]=='.' && nm[1]=='/') nm+=2;
        if(type=='0' && (strcmp(nm,"manifest.txpk")==0 || strcmp(nm,"app.cfg")==0) && fsz > 0 && fsz < 4096){
            char mbuf[512]; int ml = fsz < sizeof(mbuf)-1 ? (int)fsz : (int)sizeof(mbuf)-1;
            int mr = vfs_read_at(pkg_path, mbuf, ml, data_off);
            if(mr > 0){
                mbuf[mr] = 0;
                app_info_t tmp; memset(&tmp,0,sizeof(tmp));
                if(parse_kv_buf(mbuf, mr, &tmp)==0){
                    strncpy(out->name,tmp.name,sizeof(out->name)-1);
                    strncpy(out->version,tmp.version,sizeof(out->version)-1);
                    strncpy(out->author,tmp.author,sizeof(out->author)-1);
                    strncpy(out->description,tmp.description,sizeof(out->description)-1);
                    strncpy(out->deps,tmp.deps,sizeof(out->deps)-1);
                    if(tmp.icon[0]=='/'){ strncpy(out->icon,tmp.icon,sizeof(out->icon)-1); }
                    else if(tmp.icon[0]){ strncpy(out->icon,outdir,sizeof(out->icon)-1); strncat(out->icon,"/",sizeof(out->icon)-strlen(out->icon)-1); strncat(out->icon,tmp.icon,sizeof(out->icon)-strlen(out->icon)-1); }
                    if(tmp.exec[0]=='/'){ strncpy(out->exec,tmp.exec,sizeof(out->exec)-1); }
                    else if(tmp.exec[0]){ strncpy(out->exec,outdir,sizeof(out->exec)-1); strncat(out->exec,"/",sizeof(out->exec)-strlen(out->exec)-1); strncat(out->exec,tmp.exec,sizeof(out->exec)-strlen(out->exec)-1); }
                    out->present = 1;
                    return 0;
                }
            }
        }
        if(next <= off) break;
        off = next;
    }
    return -1;
}

static int txpk_extract(const char *pkg_path, const char *id){
    vfs_stat_t st;
    if(vfs_stat(pkg_path,&st)!=0 || st.size==0) return -1;
    uint8_t *buf = (uint8_t*)kmalloc(st.size);
    if(!buf) return -1;
    int r = vfs_read(pkg_path, buf, st.size);
    if(r <= 0){ kfree(buf); return -1; }
    size_t len = (size_t)r;
    char outdir[128]; txpk_install_dir(id, outdir, sizeof(outdir));
    mkdir_p("/aplicativos"); mkdir_p(outdir);

    size_t off = 0;
    while(off + 512 <= len){
        const uint8_t *h = buf + off;
        int empty = 1; for(int i=0;i<512;++i) if(h[i]!=0){ empty=0; break; }
        if(empty) break;
        char name[101]; memcpy(name,h,100); name[100]=0;
        for(int i=99;i>=0 && (name[i]==0||name[i]==' ');--i) name[i]=0;
        uint32_t fsz = tar_oct((const char*)h+124, 12);
        char type = (char)h[156]; if(type==0) type='0';
        size_t data_off = off + 512;
        size_t next = off + 512 + ((fsz + 511u) & ~511u);
        const char *nm = name;
        if(nm[0]=='.' && nm[1]=='/') nm+=2;
        int bad = (nm[0]=='/' || nm[0]==0);
        for(const char *q=nm; *q && !bad; ++q){ if(q[0]=='.' && q[1]=='.') bad=1; }
        if(!bad && (type=='5' || (fsz==0 && ends_with(nm,"/")))){
            char dpath[160]; strcpy(dpath,outdir); strcat(dpath,"/"); strncat(dpath,nm,80);
            mkdir_p(dpath);
        } else if(!bad && type=='0'){
            char fpath[160]; strcpy(fpath,outdir); strcat(fpath,"/"); strncat(fpath,nm,80);
            if(data_off + fsz <= len) (void)write_file(fpath, buf+data_off, fsz);
            usb_poll(); /* keep mouse/input alive during slow USB extraction */
        } else if(!bad && type=='5'){
            /* directory already handled above */
        }
        if(next <= off) break;
        off = next;
        if((off & 0x7FFF) == 0) usb_poll();
    }
    kfree(buf);
    /* marker per spec */
    { char mpath[160]; strncpy(mpath,outdir,sizeof(mpath)-1); mpath[sizeof(mpath)-1]=0; strncat(mpath,"/.txpk-installed",sizeof(mpath)-strlen(mpath)-1); const char *one="1"; write_file(mpath, one, 1); }
    return 0;
}

static int dep_is_known(const char *d){
    return strcmp(d,"libc")==0 || strcmp(d,"libgfx2d")==0 || strcmp(d,"libtrixie")==0 || strcmp(d,"libm")==0;
}
/* Dependencia satisfeita: lib do sistema OU app instalado (pasta ou
 * arquivo .txpk presente em /aplicativos). */
static int dep_is_satisfied(const char *d){
    if(dep_is_known(d)) return 1;
    char p[160]; vfs_stat_t st;
    strncpy(p,"/aplicativos/",sizeof(p)-1); p[sizeof(p)-1]=0;
    strncat(p,d,sizeof(p)-strlen(p)-1); strncat(p,"/manifest.txpk",sizeof(p)-strlen(p)-1);
    if(vfs_stat(p,&st)==0) return 1;
    strncpy(p,"/aplicativos/",sizeof(p)-1); p[sizeof(p)-1]=0;
    strncat(p,d,sizeof(p)-strlen(p)-1); strncat(p,".txpk",sizeof(p)-strlen(p)-1);
    if(vfs_stat(p,&st)==0) return 1;
    return 0;
}
static int check_system_deps(const app_info_t *a){
    if(!a->deps[0]) return 0;
    char buf[64]; strncpy(buf,a->deps,sizeof(buf)-1); buf[sizeof(buf)-1]=0;
    for(int i=0; buf[i]; ++i) if(buf[i]==',') buf[i]=' ';
    char *p=buf;
    while(*p){
        while(*p==' '||*p=='\t') p++;
        if(!*p) break;
        char tok[32]; int t=0;
        while(*p && *p!=' ' && *p!='\t' && t<31) tok[t++]=*p++;
        tok[t]=0;
        if(tok[0] && !dep_is_satisfied(tok)){
            serial_write("[KLOG] APP: dependencia ausente: "); serial_write(tok); serial_write("\\n");
            return -1;
        }
    }
    return 0;
}

/* Instala um pacote .txpk (arquivo) sob demanda: le o manifest do
 * pacote, confere dependencias (libs + apps instalados), extrai
 * para /aplicativos/<id>/ com a marca .txpk-installed e re-escaneia
 * o registro. Retorna 0 ok, -2 sem manifest, -3 dependencia, -4 extracao. */
int app_install_pkg(const char *pkg_path){
    if(!pkg_path || !pkg_path[0]) return -1;
    const char *bn=pkg_path; for(const char *q=pkg_path;*q;q++) if(*q=='/') bn=q+1;
    char id[64]; int ii=0; for(; bn[ii] && bn[ii]!='.' && ii<63; ii++) id[ii]=bn[ii]; id[ii]=0;
    if(!id[0]) return -1;
    app_info_t tmp; memset(&tmp,0,sizeof(tmp));
    if(txpk_read_manifest(pkg_path, id, &tmp)!=0) return -2;
    if(check_system_deps(&tmp)!=0) return -3;
    if(txpk_extract(pkg_path, id)!=0) return -4;
    serial_write("[KLOG] APP: instalado "); serial_write(id); serial_write("\n");
    return 0;
}

/* Registro/scan de boot removidos: .txpk e pacote de instalacao
 * (extraido sob demanda por app_install_pkg), nao executavel de
 * boot. O compositor descobre os apps direto do filesystem. */
