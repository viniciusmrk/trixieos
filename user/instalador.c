/* Instalador de pacotes TXPK: aberto por duplo clique num .txpk no
 * Arquivos (que deposita o caminho em /usuario/.install-pending).
 * Mostra nome/versao/autor/descricao/deps do pacote e instala via
 * syscall 74 (kernel confere deps de novo e extrai). */
#include "sys.h"
#include "libirongfx.h"
static fx_surface_t fxs; /* IronGFX: superficie mapeada da janela */

static int slen(const char*s){int n=0;while(s&&s[n])n++;return n;}
static void scpy(char*d,const char*s){if(!d)return;if(!s){d[0]=0;return;}int i=0;while(s[i]&&i<250){d[i]=s[i];i++;}d[i]=0;}
static void scat(char*d,const char*s){if(!d||!s)return;while(*d)d++;while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){if(!a||!b)return 0;while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static int sstarts(const char*s,const char*p){while(*p){if(*s!=*p)return 0;s++;p++;}return 1;}

static char pkgpath[160];
static char f_name[64], f_ver[48], f_auth[64], f_desc[128], f_deps[128], f_exec[128];
static int have_manifest;
static char missing_dep[48];
static unsigned int pkg_size;
static int state; /* 0=pronto 1=instalando 2=ok 3=erro instala 4=erro pacote */
static long install_rc;

static uint32_t tar_oct(const char *s, int n){
    uint32_t v=0; for(int i=0;i<n && s[i];++i){ char c=s[i]; if(c<'0'||c>'7') continue; v=(v<<3)+(uint32_t)(c-'0'); }
    return v;
}

static void parse_manifest(const char *buf, int len){
    char line[192];
    int li=0;
    for(int i=0;i<=len;i++){
        char c = (i<len)?buf[i]:'\n';
        if(c=='\n' || c=='\r'){
            if(li>0){
                line[li]=0;
                char *eq=0; for(int j=0;line[j];j++) if(line[j]=='='){ eq=line+j; break; }
                if(eq){ *eq=0; char *val=eq+1; while(*val==' ') val++;
                    if(seqs(line,"name")) scpy(f_name,val);
                    else if(seqs(line,"version")) scpy(f_ver,val);
                    else if(seqs(line,"author")) scpy(f_auth,val);
                    else if(seqs(line,"description")) scpy(f_desc,val);
                    else if(seqs(line,"deps")) scpy(f_deps,val);
                    else if(seqs(line,"exec")) scpy(f_exec,val);
                }
            }
            li=0;
        } else if(li<190) line[li++]=c;
    }
}

static int dep_known_lib(const char *d){
    return seqs(d,"libc")||seqs(d,"libgfx2d")||seqs(d,"libtrixie")||seqs(d,"libm");
}
static int dep_installed(const char *d){
    char p[160]; vfs_stat_t st;
    p[0]=0; scat(p,"/aplicativos/"); scat(p,d); scat(p,"/manifest.txpk");
    if(sys_vfs_stat(p,&st)==0) return 1;
    p[0]=0; scat(p,"/aplicativos/"); scat(p,d); scat(p,".txpk");
    if(sys_vfs_stat(p,&st)==0) return 1;
    return 0;
}
static void check_deps(void){
    missing_dep[0]=0;
    char buf[128]; scpy(buf,f_deps);
    for(int i=0;buf[i];i++) if(buf[i]==',') buf[i]=' ';
    char *p=buf;
    while(*p){
        while(*p==' '||*p=='\t') p++;
        if(!*p) break;
        char tok[48]; int t=0;
        while(*p && *p!=' ' && *p!='\t' && t<47) tok[t++]=*p++;
        tok[t]=0;
        if(tok[0] && !dep_known_lib(tok) && !dep_installed(tok)){ scpy(missing_dep,tok); return; }
    }
}

static void scan_package(void){
    vfs_stat_t st;
    if(sys_vfs_stat(pkgpath,&st)!=0){ state=4; return; }
    pkg_size = st.size;
    unsigned char hdr[512];
    unsigned int off = 0;
    while(off + 512 <= pkg_size){
        if(sys_vfs_read_at(pkgpath,hdr,512,off) < 512) break;
        int empty=1; for(int i=0;i<512;i++) if(hdr[i]){empty=0;break;}
        if(empty) break;
        char name[101]; int ni=0; for(; ni<100 && hdr[ni]; ni++) name[ni]=(char)hdr[ni]; name[ni]=0;
        while(ni>0 && (name[ni-1]==' ')) name[--ni]=0;
        uint32_t fsz = tar_oct((const char*)hdr+124,12);
        char type = (char)hdr[156]; if(!type) type='0';
        const char *nm = name;
        if(nm[0]=='.' && nm[1]=='/') nm+=2;
        if(type=='0' && (seqs(nm,"manifest.txpk")||seqs(nm,"app.cfg")) && fsz>0 && fsz<4096){
            char mbuf[4096]; /* pilha: paginas ja tocadas (BSS sob demanda nao) */
            int mr = (int)sys_vfs_read_at(pkgpath,mbuf,fsz,off+512);
            if(mr>0){ parse_manifest(mbuf,mr); have_manifest=1; }
            break;
        }
        unsigned int next = off + 512 + ((fsz+511u) & ~511u);
        if(next<=off) break;
        off = next;
    }
    check_deps();
}

static void button(int x,int y,int w,int h,const char *label,int hot,int enabled){
    uint32_t bg = !enabled ? 0x2A2F38 : (hot ? 0x0A84FF : 0x2D6CDF);
    fx_fill(&fxs,x,y,w,h,bg);
    fx_rect(&fxs,x,y,w,h,enabled?0x7AA2F7:0x3A4150);
    int tx = x + (w - slen(label)*8)/2;
    fx_text(&fxs,tx, y+10, label, enabled?0xFFFFFF:0x6B7686, bg);
}

void _start(void){
    /* caminho pendente deixado pelo Arquivos (duplo clique) */
    pkgpath[0]=0;
    { char buf[200]; long n=sys_vfs_read("/usuario/.install-pending",buf,sizeof(buf)-1);
      if(n>0){ buf[n]=0; int i=0; while(buf[i] && buf[i]!='\n' && buf[i]!='\r' && i<159){ pkgpath[i]=buf[i]; i++; } pkgpath[i]=0; } }
    f_name[0]=f_ver[0]=f_auth[0]=f_desc[0]=f_deps[0]=f_exec[0]=0;
    if(pkgpath[0]) scan_package();
    else state=4;

    int last_hover=-1, last_state=-1, last_W=0, last_H=0, last_mb=0;
    for(;;){
        fb_info_t fb; sys_fb_info(&fb); fx_check(&fxs);
        int W=(int)fb.w, H=(int)fb.h;
        if(W<=0||H<=0){ W=800; H=600; }
        app_event_t ev; int key=0,mx=0,my=0,mb=0; long eret;
        do { eret=sys_get_event(&ev); if(ev.type==1) key=ev.key; mx=ev.mx; my=ev.my; mb=ev.mb; } while(eret==1);
        if(key==27) sys_exit();
        int click=(mb&1)&&!(last_mb&1); last_mb=mb;

        int bx1=W-232, bx2=W-122, by=H-52, bw=100, bh=34;
        int can_install = have_manifest && !missing_dep[0] && state==0;
        int hov = 0;
        if(mx>=bx1&&mx<bx1+bw&&my>=by&&my<by+bh) hov=1;
        if(mx>=bx2&&mx<bx2+bw&&my>=by&&my<by+bh) hov=2;

        if(click && hov==2) sys_exit();
        if(click && hov==1 && can_install){
            state=1;
            fx_fill(&fxs,0,0,W,H,0x1B1E24);
            fx_text(&fxs,16,16,"Instalando...",0xE8EDF3,0x1B1E24);
            fx_present(&fxs);
            install_rc = sys_app_install(pkgpath);
            state = (install_rc==0)?2:3;
        }

        if(hov==last_hover && state==last_state && W==last_W && H==last_H){ sys_sleep(16); continue; }
        last_hover=hov; last_state=state; last_W=W; last_H=H;

        uint32_t bg=0x1B1E24;
        fx_fill(&fxs,0,0,W,H,bg);
        fx_text(&fxs,16,14,"Instalador de pacotes",0x7DCFFF,bg);
        int y=44;
        if(!pkgpath[0]){
            fx_text(&fxs,16,y,"Nenhum pacote selecionado.",0xFF9F0A,bg);
        } else if(state==4 || !have_manifest){
            char ln[200]; ln[0]=0; scat(ln,"Pacote: "); scat(ln,pkgpath);
            fx_text(&fxs,16,y,ln,0xE8EDF3,bg); y+=22;
            fx_text(&fxs,16,y,"manifest.txpk nao encontrado no pacote.",0xFF5F57,bg);
        } else {
            char ln[200];
            ln[0]=0; scat(ln,"Pacote: "); scat(ln,pkgpath); fx_text(&fxs,16,y,ln,0x8892A0,bg); y+=22;
            ln[0]=0; scat(ln,"Nome: "); scat(ln,f_name[0]?f_name:"?"); fx_text(&fxs,16,y,ln,0xE8EDF3,bg); y+=20;
            ln[0]=0; scat(ln,"Versao: "); scat(ln,f_ver[0]?f_ver:"?");
            scat(ln,"    Autor: "); scat(ln,f_auth[0]?f_auth:"?"); fx_text(&fxs,16,y,ln,0xC8D3E0,bg); y+=20;
            if(f_desc[0]){ ln[0]=0; scat(ln,f_desc); fx_text(&fxs,16,y,ln,0x8892A0,bg); y+=20; }
            if(f_exec[0]){ ln[0]=0; scat(ln,"Exec: "); scat(ln,f_exec); fx_text(&fxs,16,y,ln,0x8892A0,bg); y+=20; }
            ln[0]=0; scat(ln,"Dependencias: "); scat(ln,f_deps[0]?f_deps:"(nenhuma)"); fx_text(&fxs,16,y,ln,0xC8D3E0,bg); y+=24;
            if(missing_dep[0]){ ln[0]=0; scat(ln,"Dependencia ausente: "); scat(ln,missing_dep); fx_text(&fxs,16,y,ln,0xFF5F57,bg); }
            else fx_text(&fxs,16,y,"Dependencias OK - pronto para instalar",0x7EE787,bg);
            y+=22;
            if(state==1) fx_text(&fxs,16,y,"Instalando...",0xE8EDF3,bg);
            else if(state==2) fx_text(&fxs,16,y,"Instalado com sucesso! O app ja esta na dock.",0x7EE787,bg);
            else if(state==3){
                const char *m = install_rc==-2 ? "Erro: pacote sem manifest.txpk" :
                                install_rc==-3 ? "Erro: dependencia ausente" :
                                install_rc==-4 ? "Erro: falha ao extrair o pacote" : "Erro ao instalar";
                fx_text(&fxs,16,y,m,0xFF5F57,bg);
            }
        }
        button(bx1,by,bw,bh, state==2?"Instalado":"Instalar", hov==1, can_install);
        button(bx2,by,bw,bh, state==2?"Fechar":"Cancelar", hov==2, 1);
        fx_present(&fxs);
        sys_sleep(16);
    }
}
