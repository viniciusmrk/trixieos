#include "sys.h"
#include "libirongfx.h"
static fx_surface_t fxs; /* IronGFX: superficie mapeada da janela */
static int slen(const char*s){int n=0;while(s[n])n++;return n;}
static void scpy(char*d,const char*s){while(*s)*d++=*s++;*d=0;}
static void scat(char*d,const char*s){while(*d)d++;while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static int inr(int mx,int my,int x,int y,int w,int h){return mx>=x&&mx<x+w&&my>=y&&my<y+h;}
static void parent(char*p){ int l=slen(p); if(l<=1)return; if(p[l-1]=='/')p[--l]=0; while(l>0&&p[l-1]!='/')l--; if(l==0)l=1; p[l]=0; }
static int is_dot(const char*n){ return (n[0]=='.' && n[1]==0) || (n[0]=='.' && n[1]=='.' && n[2]==0); }
static void sncpy(char*d,const char*s,int n){ int i=0; for(; i<n-1 && s[i]; i++) d[i]=s[i]; d[i]=0; }
static void path_join(char*out,int outsz,const char*dir,const char*name){
    out[0]=0; sncpy(out,dir,outsz);
    int l=slen(out); if(l==0){ scpy(out,"/"); l=1; }
    if(out[l-1]!='/'){ if(l+1<outsz){ out[l++]='/'; out[l]=0; } }
    int i=0; while(name[i] && l+1<outsz){ out[l++]=name[i++]; } out[l]=0;
}
static const char* base_name(const char*p){ const char*b=p; for(int i=0;p[i];i++) if(p[i]=='/') b=p+i+1; return b; }

static void draw_folder_icon(int x,int y,uint32_t c){ fx_fill(&fxs,x+1,y+5,22,14,c); fx_fill(&fxs,x+1,y+3,10,4,c); fx_rect(&fxs,x+1,y+3,22,16,0x3A404A); }

static const char* file_ext(const char*name){
    const char*dot=0; for(int i=0;name[i];i++) if(name[i]=='.') dot=name+i;
    return dot?dot:"";
}
static int ext_eq(const char*a,const char*b){
    /* case-insensitive compare for ascii */
    int i=0; for(;a[i]&&b[i];i++){ char ca=a[i], cb=b[i]; if(ca>='A'&&ca<='Z') ca+=32; if(cb>='A'&&cb<='Z') cb+=32; if(ca!=cb) return 0; }
    return a[i]==0 && b[i]==0;
}
static int load_default_app(const char*ext, char*out, int outsz){
    /* mime.cfg format: .txt=/aplicativos/editor/editor  (one per line, # comment) */
    char buf[512]; long n=sys_vfs_read("/usuario/trixie/.config/gui/mime.cfg", buf, sizeof(buf)-1);
    if(n <= 0) return 0;
    buf[n]=0;
    int i=0;
    while(i<n){
        /* read line */
        char line[160]; int li=0;
        while(i<n && buf[i]!='\n' && buf[i]!='\r'){ if(li<(int)sizeof(line)-1) line[li++]=buf[i]; i++; }
        while(i<n && (buf[i]=='\n'||buf[i]=='\r')) i++;
        line[li]=0;
        if(li==0 || line[0]=='#') continue;
        /* split key=value */
        int eq=-1; for(int k=0;line[k];k++) if(line[k]=='='){ eq=k; break; }
        if(eq<=0) continue;
        char key[32]; int kl=eq; if(kl>31) kl=31; for(int k=0;k<kl;k++) key[k]=line[k]; key[kl]=0;
        char val[128]; int vl=slen(line+eq+1); if(vl>127) vl=127; for(int k=0;k<vl;k++) val[k]=line[eq+1+k]; val[vl]=0;
        /* normalize key: allow "txt" or ".txt" */
        const char *k = key; const char *e = ext;
        if(k[0]=='.' && e[0]!='.') k++;
        if(e[0]=='.' && k[0]!='.') e++;
        if(ext_eq(k,e)){ sncpy(out,val,outsz); return out[0]!=0; }
    }
    return 0;
}
static void set_status(char *st,const char*msg){ sncpy(st,msg,96); }
static void open_file(const char*fullpath, const char*name, char*status){
    const char*ext = file_ext(name);
    /* Pacote TXPK: duplo clique abre o instalador com o caminho
     * depositado no arquivo pendente (launch nao passa argv). */
    if(ext_eq(ext,".txpk")){
        const char *hint="/usuario/.install-pending";
        sys_vfs_create(hint);
        { char buf[200]; int bi=0; for(int i=0;fullpath[i] && bi<190;i++) buf[bi++]=fullpath[i]; buf[bi++]='\n'; sys_vfs_write(hint,buf,(unsigned long)bi); }
        if(sys_launch_gui("/aplicativos/Instalador/bin/instalador","Instalador")==0) set_status(status,"Abrindo instalador do pacote");
        else set_status(status,"Instalador nao encontrado");
        return;
    }
    /* no extension: try as executable/app */
    if(ext[0]==0){ sys_launch_gui(fullpath,name); return; }
    /* known text-like types default to editor if no mime mapping */
    char app[128]; app[0]=0;
    if(load_default_app(ext, app, sizeof(app))){
        /* pass target file as argv? sys_launch_gui takes (path,title) only; launch app and write hint not supported.
           fallback: launch the mapped app; if it is editor-like, also try direct path for now. */
        /* If mapping points to an app binary, launch it. */
        sys_launch_gui(app, base_name(app));
        set_status(status, "Aberto com app padrao (mime.cfg)");
        return;
    }
    /* built-in defaults */
    if(ext_eq(ext,".txt")||ext_eq(ext,".log")||ext_eq(ext,".cfg")||ext_eq(ext,".md")||ext_eq(ext,".conf")){
        /* prefer editor app if present */
        sys_launch_gui("/aplicativos/editor/editor", "Editor");
        set_status(status, "Abrindo texto no editor");
        return;
    }
    if(ext_eq(ext,".bmp")||ext_eq(ext,".png")){
        /* no image viewer app guaranteed; report */
        set_status(status, "Sem visualizador de imagem padrao");
        return;
    }
    /* unknown extension: try launch directly */
    sys_launch_gui(fullpath,name);
}
static void draw_file_icon(int x,int y,uint32_t c){ fx_fill(&fxs,x+4,y+1,14,18,c); fx_fill(&fxs,x+14,y+1,4,4,0x20242C); fx_rect(&fxs,x+4,y+1,14,18,0x5A6270); }
static void draw_disk_icon(int x,int y,uint32_t c){ fx_fill(&fxs,x+2,y+4,20,12,0x2A303A); fx_rect(&fxs,x+2,y+4,20,12,c); fx_fill(&fxs,x+4,y+12,16,2,c); }

typedef struct { const char*name; const char*path; int special; } shortcut_t; /* special 1=computer */
static void push_hist(char hist[16][128], int *hcount, int *hpos, const char*path){
    if(*hpos < *hcount-1) *hcount = *hpos+1;
    if(*hcount < 16){ scpy(hist[*hcount], path); *hpos=*hcount; (*hcount)++; }
    else { for(int i=1;i<16;i++) scpy(hist[i-1],hist[i]); scpy(hist[15],path); *hpos=15; }
}

static void ensure_dir(const char*p){ sys_vfs_mkdir(p); }
static void ensure_trash_dirs(void){
    ensure_dir("/usuario"); ensure_dir("/usuario/trixie"); ensure_dir("/usuario/trixie/.local");
    ensure_dir("/usuario/trixie/.local/share"); ensure_dir("/usuario/trixie/.local/share/Trash");
}
static int copy_file(const char*src,const char*dst){
    char buf[1024];
    long fdin = sys_open(src, O_RDONLY);
    if(fdin < 0) return -1;
    /* create/truncate dst */
    sys_vfs_create(dst);
    long fdout = sys_open(dst, O_WRONLY|O_CREAT|O_TRUNC);
    if(fdout < 0){ sys_close((int)fdin); return -1; }
    for(;;){
        long r = sys_read((int)fdin, buf, sizeof(buf));
        if(r <= 0) break;
        long w = sys_fwrite((int)fdout, buf, (int)r);
        if(w < 0){ sys_close((int)fdin); sys_close((int)fdout); return -1; }
    }
    sys_close((int)fdin); sys_close((int)fdout); return 0;
}
static void make_trash_name(char*out,int outsz,const char*name){
    /* nome simples com sufixo de ticks para evitar colisão */
    char base[64]; sncpy(base,name,60);
    for(int i=0;base[i];i++) if(base[i]=='/') base[i]='_';
    long t=sys_ticks();
    char suf[20]; int si=0; unsigned long v=(unsigned long)t; if(v==0) suf[si++]='0';
    else { char tmp[20]; int ti=0; while(v>0 && ti<19){ tmp[ti++]= '0'+(v%10); v/=10; } while(ti>0) suf[si++]=tmp[--ti]; }
    suf[si]=0;
    out[0]=0; sncpy(out,"/usuario/trixie/.local/share/Trash/",outsz);
    scat(out,base); scat(out,"_"); scat(out,suf);
}
static void write_trash_meta(const char*trash_path,const char*orig_path){
    char meta[192]; sncpy(meta,trash_path,sizeof(meta)); scat(meta,".meta");
    /* formato simples: "orig=<path>\n" */
    char buf[256]; buf[0]=0; scat(buf,"orig="); scat(buf,orig_path); scat(buf,"\n");
    sys_vfs_create(meta);
    long fd = sys_open(meta, O_WRONLY|O_CREAT|O_TRUNC);
    if(fd>=0){ sys_fwrite((int)fd, buf, slen(buf)); sys_close((int)fd); }
}
static int read_trash_meta_orig(const char*trash_path,char*out,int outsz){
    char meta[192]; sncpy(meta,trash_path,sizeof(meta)); scat(meta,".meta");
    char buf[256]; long n=sys_vfs_read(meta,buf,sizeof(buf)-1);
    if(n<=0) return 0;
    buf[n]=0;
    const char *p=buf;
    if(!(p[0]=='o'&&p[1]=='r'&&p[2]=='i'&&p[3]=='g'&&p[4]=='=')) return 0;
    p+=5;
    int i=0; while(p[i] && p[i]!='\n' && p[i]!='\r' && i<outsz-1){ out[i]=p[i]; i++; }
    out[i]=0; return out[0]!=0;
}
static int trash_or_delete(const char*fullpath, char*status){
    ensure_trash_dirs();
    char dst[160]; make_trash_name(dst,sizeof(dst), base_name(fullpath));
    if(sys_vfs_rename(fullpath,dst)==0){ write_trash_meta(dst, fullpath); set_status(status,"Movido para a lixeira"); return 0; }
    /* fallback: copy+unlink (para casos onde rename falhar) */
    if(copy_file(fullpath,dst)==0 && sys_vfs_unlink(fullpath)==0){ write_trash_meta(dst, fullpath); set_status(status,"Movido para a lixeira"); return 0; }
    if(sys_vfs_unlink(fullpath)==0){ set_status(status,"Arquivo excluido"); return 0; }
    set_status(status,"Falha ao excluir"); return -1;
}
static int restore_from_trash(const char*trash_path, char*status){
    char orig[160]; orig[0]=0;
    if(!read_trash_meta_orig(trash_path,orig,sizeof(orig))){ set_status(status,"Sem metadado de restauracao"); return -1; }
    /* ensure parent dir best-effort (only one level common cases) */
    if(sys_vfs_rename(trash_path, orig)==0){
        char meta[192]; sncpy(meta,trash_path,sizeof(meta)); scat(meta,".meta"); sys_vfs_unlink(meta);
        set_status(status,"Restaurado"); return 0;
    }
    if(copy_file(trash_path, orig)==0 && sys_vfs_unlink(trash_path)==0){
        char meta[192]; sncpy(meta,trash_path,sizeof(meta)); scat(meta,".meta"); sys_vfs_unlink(meta);
        set_status(status,"Restaurado"); return 0;
    }
    set_status(status,"Falha ao restaurar"); return -1;
}
static void empty_trash(char*status){
    ensure_trash_dirs();
    vfs_node_t nodes[96];
    int n=sys_vfs_list("/usuario/trixie/.local/share/Trash", nodes, 96); if(n<0) n=0;
    int ok=0;
    for(int i=0;i<n;i++){
        if(nodes[i].name[0]=='.') continue;
        char p[192]; p[0]=0; scpy(p,"/usuario/trixie/.local/share/Trash/"); scat(p,nodes[i].name);
        if(sys_vfs_unlink(p)==0) ok++;
    }
    if(ok>0) set_status(status,"Lixeira esvaziada"); else set_status(status,"Lixeira ja vazia");
}

static void draw_ctx_menu(int x,int y,const char*items[],int n,int mx,int my,int W,int H){
    int w=210, ih=28, h=n*ih+10;
    if(x+w > W-4) x=W-w-4;
    if(y+h > H-4) y=H-h-4;
    if(x<4) x=4;
    if(y<4) y=4;
    fx_fill(&fxs,x+3,y+4,w,h,0x000000);
    fx_fill(&fxs,x,y,w,h,0x2A2F38); fx_rect(&fxs,x,y,w,h,0x5A6270);
    for(int i=0;i<n;i++){
        int iy=y+5+i*ih; int hov=inr(mx,my,x+4,iy,w-8,ih-2);
        if(hov) fx_fill(&fxs,x+4,iy,w-8,ih-2,0x0A84FF);
        fx_text(&fxs,x+14,iy+6,items[i], hov?0xFFFFFF:0xE6EBF2, hov?0x0A84FF:0x2A2F38);
    }
}
static int ctx_hit(int x,int y,int n,int mx,int my,int W,int H){
    int w=210, ih=28, h=n*ih+10;
    if(x+w > W-4) x=W-w-4;
    if(y+h > H-4) y=H-h-4;
    if(x<4) x=4;
    if(y<4) y=4;
    if(!inr(mx,my,x,y,w,h)) return -2;
    /* Hitbox = linha inteira do item (largura toda do menu): o
     * inset x+4/y+5 do desenho fazia clique perto da borda do
     * item fechar o menu sem acao nenhuma ("Abrir nao abre"). */
    int idx=(my-(y+5))/ih; if(idx>=0 && idx<n && mx>=x && mx<x+w) return idx; return -1;
}
static void draw_modal(int W,int H,const char*title,const char*body,const char*input,int input_mode){
    int mw=420,mh=input_mode?150:170; int x=(W-mw)/2, y=(H-mh)/2;
    fx_fill(&fxs,x+4,y+5,mw,mh,0x000000);
    fx_fill(&fxs,x,y,mw,mh,0x232831); fx_rect(&fxs,x,y,mw,mh,0x5A6270);
    fx_fill(&fxs,x,y,mw,30,0x2D3440); fx_text(&fxs,x+12,y+8,title,0xF2F5F8,0x2D3440);
    /* body (single line/simple) */
    fx_text(&fxs,x+14,y+48,body,0xDCE3EC,0x232831);
    if(input_mode){
        fx_fill(&fxs,x+14,y+78,mw-28,28,0x171B22); fx_rect(&fxs,x+14,y+78,mw-28,28,0x4A5565);
        fx_text(&fxs,x+20,y+85,input,0xF2F5F8,0x171B22);
        fx_text(&fxs,x+20+slen(input)*8,y+85,"_",0xAAB4C2,0x171B22);
        fx_text(&fxs,x+14,y+118,"Enter=ok  Esc=cancelar",0x8B95A5,0x232831);
    } else {
        fx_text(&fxs,x+14,y+122,"Clique/Enter/Esc para fechar",0x8B95A5,0x232831);
    }
}
static unsigned arq_hash_mix(unsigned h, unsigned v){ h ^= v; h *= 16777619u; return h; }
static unsigned arq_hash_str(unsigned h, const char*s){ if(s) for(int i=0;s[i];i++) h=arq_hash_mix(h,(unsigned char)s[i]); return arq_hash_mix(h,0xffu); }

void _start(void){
    fb_info_t fb; sys_fb_info(&fb); fx_check(&fxs);
    int W=(int)fb.w, H=(int)fb.h;
    char path[128]="/";
    char hist[16][128]; int hcount=1, hpos=0; scpy(hist[0],"/");
    vfs_node_t raw[96]; vfs_node_t nodes[96]; int n=0, raw_n=0, sel=-1, scroll=0;
    shortcut_t sc[]={{"Computador","::computer",1},{"Sistema","/",0},{"Usuario","/usuario",0},{"Desktop","/usuario/Desktop",0},{"Documentos","/usuario/Documentos",0},{"Downloads","/usuario/Downloads",0},{"Aplicativos","/aplicativos",0},{"Lixeira","/usuario/trixie/.local/share/Trash",0}};
    int scn=8;
    int in_computer=0;
    int last_mb=0, last_click_idx=-2; long last_click_tick=0;
    int ctx_open=0, ctx_x=0, ctx_y=0, ctx_kind=0, ctx_idx=-1;
    int modal=0; char modal_input[96]; modal_input[0]=0; char modal_target[160]; modal_target[0]=0; char modal_title[48]; modal_title[0]=0; char modal_body[160]; modal_body[0]=0;
    char status[96]; status[0]=0;
    char clip[160]; clip[0]=0; int clip_mode=0; /* 1=copy 2=move */
    /* redesenho ocioso: hash da ultima tela + cache da listagem */
    unsigned last_draw_hash=0; int have_draw_hash=0;
    char last_list_path[128]; last_list_path[0]=0;
    int last_list_comp=-1, have_list=0, prev_input=0; long last_list_tick=0;

    for(;;){
        sys_fb_info(&fb); fx_check(&fxs); W=(int)fb.w; H=(int)fb.h;
        /* Listar o disco a cada frame era o maior gasto de CPU do app:
         * relista so apos entrada do usuario, troca de pasta ou 1s. */
        int want_list = !have_list || prev_input || in_computer!=last_list_comp ||
                        !seqs(path,last_list_path) || (sys_ticks()-last_list_tick>=100);
        if(want_list){
        n=0;
        if(in_computer){
            scpy(nodes[n].name,"Sistema (/)"); nodes[n].type=2; nodes[n].size=0; n++;
            const char *extra[]={"/mnt","/media","/run/media","/Volumes"};
            for(int e=0;e<4;e++){
                vfs_node_t tmp[8]; int tn=sys_vfs_list(extra[e],tmp,8);
                if(tn>=0){
                    int already=0; for(int k=0;k<n;k++) if(seqs(nodes[k].name,extra[e])) already=1;
                    if(!already){ scpy(nodes[n].name,extra[e]); nodes[n].type=2; nodes[n].size=0; n++; }
                    for(int i=0;i<tn && n<96;i++){
                        if(is_dot(tmp[i].name)) continue;
                        char nm[64]; nm[0]=0; scat(nm,extra[e]); if(nm[slen(nm)-1]!='/') scat(nm,"/"); scat(nm,tmp[i].name);
                        int dup=0; for(int k=0;k<n;k++) if(seqs(nodes[k].name,nm)) dup=1;
                        if(!dup){ scpy(nodes[n].name,nm); nodes[n].type=2; nodes[n].size=0; n++; }
                    }
                }
            }
        } else {
            raw_n=sys_vfs_list(path,raw,96); if(raw_n<0) raw_n=0;
            for(int i=0;i<raw_n && n<96;i++){
                if(is_dot(raw[i].name)) continue;
                /* hide trash metadata files */
                int ln=slen(raw[i].name);
                if(ln>5 && raw[i].name[ln-5]=='.'&&raw[i].name[ln-4]=='m'&&raw[i].name[ln-3]=='e'&&raw[i].name[ln-2]=='t'&&raw[i].name[ln-1]=='a') continue;
                nodes[n]=raw[i]; n++;
            }
        }
        scpy(last_list_path,path); last_list_comp=in_computer; last_list_tick=sys_ticks(); have_list=1; prev_input=0;
        } /* fim want_list */

        app_event_t ev; int key=0,mx=0,my=0,mb=0;
        /* do-while: get_event preenche mx/my/mb mesmo retornando 0
         * (fila vazia); while() puro nunca leria o estado do mouse */
        { long eret;
          do {
              eret = sys_get_event(&ev);
              if (ev.type==1) key=ev.key;
              mx=ev.mx; my=ev.my; mb=ev.mb;
          } while (eret == 1);
        }
        if(key!=0) prev_input=1; /* relista na proxima iteracao */

        int topH=46, sideW=190;
        int listX=sideW+12, listY=topH+10;
        int listW=W-listX-12, listH=H-listY-34;
        int rowH=30; int y0=listY+28;
        int mshow=(listH-34)/rowH; if(mshow<1)mshow=1;
        if(sel>=0 && sel<scroll) scroll=sel;
        if(sel>=scroll+mshow) scroll=sel-mshow+1;
        if(sel>=n) sel=n-1;

        /* modal input handling */
        if(modal==1){
            if(key==27){ modal=0; }
            else if(key=='\n' || key=='\r'){
                if(modal_input[0] && modal_target[0]){
                    char newp[160]; char dir[160]; sncpy(dir, modal_target, sizeof(dir));
                    /* dir = parent of target */
                    int l=slen(dir); while(l>0 && dir[l-1]!='/') l--; if(l>1) dir[l-1]=0; else dir[1]=0;
                    path_join(newp,sizeof(newp),dir,modal_input);
                    if(sys_vfs_rename(modal_target,newp)==0) set_status(status,"Renomeado");
                    else set_status(status,"Falha ao renomear");
                }
                modal=0;
            } else if(key=='\b' || key==127){ int l=slen(modal_input); if(l>0) modal_input[l-1]=0; }
            else if(key>=32 && key<127){ int l=slen(modal_input); if(l<90){ modal_input[l]=(char)key; modal_input[l+1]=0; } }
            /* eat clicks while modal open */
            last_mb=mb;
            goto render;
        } else if(modal==2){
            if(key==27 || key=='\n' || key=='\r' || ((mb&1)&&!(last_mb&1))) modal=0;
            last_mb=mb;
            goto render;
        }

        int lclick = (mb&1)&&!(last_mb&1);
        int rclick = (mb&2)&&!(last_mb&2);
        if(lclick||rclick) prev_input=1;

        if(rclick){
            ctx_open=0;
            /* right click on file item */
            if(inr(mx,my,listX,y0,listW,mshow*rowH)){
                int idx=scroll + (my-y0)/rowH;
                if(idx>=0 && idx<n){ sel=idx; ctx_open=1; ctx_kind=1; ctx_idx=idx; ctx_x=mx; ctx_y=my; }
                else { ctx_open=1; ctx_kind=2; ctx_idx=-1; ctx_x=mx; ctx_y=my; }
            } else if(inr(mx,my,listX,listY,listW,listH)){
                ctx_open=1; ctx_kind=2; ctx_idx=-1; ctx_x=mx; ctx_y=my;
            } else {
                ctx_open=0;
            }
        }

        if(lclick && ctx_open){
            int in_trash = seqs(path, "/usuario/trixie/.local/share/Trash");
            int nitems = (ctx_kind==1) ? (in_trash?3:8) : (in_trash?3:4);
            int ci = ctx_hit(ctx_x,ctx_y,nitems,mx,my,W,H);
            if(ctx_kind==1 && ctx_idx>=0 && ctx_idx<n){
                char full[160]; full[0]=0;
                if(in_computer) scpy(full,nodes[ctx_idx].name);
                else path_join(full,sizeof(full),path,nodes[ctx_idx].name);
                if(in_trash){
                    if(ci==0){ /* Restaurar */
                        restore_from_trash(full,status); sel=-1;
                    } else if(ci==1){ /* Excluir permanentemente */
                        char meta[192]; sncpy(meta,full,sizeof(meta)); scat(meta,".meta");
                        if(sys_vfs_unlink(full)==0){ sys_vfs_unlink(meta); set_status(status,"Excluido permanentemente"); }
                        else set_status(status,"Falha ao excluir");
                        sel=-1;
                    } else if(ci==2){ /* Propriedades */
                        modal=2; scpy(modal_title,"Propriedades");
                        modal_body[0]=0; scat(modal_body, nodes[ctx_idx].name); scat(modal_body,"  [lixeira]");
                    }
                } else {
                    if(ci==0){ /* Abrir */
                        if(in_computer){
                            if(ctx_idx==0){ scpy(path,"/"); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                            else if(nodes[ctx_idx].name[0]=='/'){ scpy(path,nodes[ctx_idx].name); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                        } else if(nodes[ctx_idx].type==2){ scpy(path,full); push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                        else { open_file(full, nodes[ctx_idx].name, status); }
                    } else if(ci==1){ /* Abrir com */
                        set_status(status,"Abrir com: indisponivel (use duplo clique/Enter)");
                    } else if(ci==2){ /* Renomear */
                        if(in_computer){ set_status(status,"Nao e possivel renomear aqui"); }
                        else { modal=1; scpy(modal_title,"Renomear"); scpy(modal_body,"Novo nome:"); sncpy(modal_input,nodes[ctx_idx].name,sizeof(modal_input)); sncpy(modal_target,full,sizeof(modal_target)); }
                    } else if(ci==3){ /* Copiar */
                        if(in_computer){ set_status(status,"Nada para copiar"); }
                        else { sncpy(clip,full,sizeof(clip)); clip_mode=1; set_status(status,"Copiado (clipboard)"); }
                    } else if(ci==4){ /* Mover */
                        if(in_computer){ set_status(status,"Nada para mover"); }
                        else { sncpy(clip,full,sizeof(clip)); clip_mode=2; set_status(status,"Recortar (mover)"); }
                    } else if(ci==5){ /* Excluir */
                        if(in_computer){ set_status(status,"Nao e possivel excluir aqui"); }
                        else { trash_or_delete(full,status); sel=-1; }
                    } else if(ci==6){ /* Propriedades */
                        modal=2; scpy(modal_title,"Propriedades");
                        modal_body[0]=0; scat(modal_body, nodes[ctx_idx].name);
                        scat(modal_body, (nodes[ctx_idx].type==2)?"  [pasta]":"  [arquivo]");
                        char sz[24]; unsigned long szz=nodes[ctx_idx].size; int si2=0; char tmp2[20]; int ti2=0; if(szz==0) tmp2[ti2++]='0'; else while(szz>0&&ti2<19){ tmp2[ti2++]='0'+(szz%10); szz/=10; }
                        while(ti2>0) sz[si2++]=tmp2[--ti2];
                        sz[si2]=0;
                        scat(modal_body,"  tam="); scat(modal_body,sz); scat(modal_body,"B");
                    } else if(ci==7){ /* Fixar no Dock */
                        set_status(status,"Fixar no Dock: indisponivel");
                    }
                }
            } else if(ctx_kind==2){
                if(in_trash){
                    if(ci==0){ set_status(status,"Atualizado"); }
                    else if(ci==1){ empty_trash(status); sel=-1; }
                    else if(ci==2){ modal=2; scpy(modal_title,"Propriedades"); modal_body[0]=0; scat(modal_body,"Pasta: "); scat(modal_body,path); }
                } else {
                    if(ci==0){ set_status(status,"Atualizado"); }
                    else if(ci==1){ /* Colar */
                        if(!clip[0] || clip_mode==0) set_status(status,"Clipboard vazio");
                        else if(in_computer) set_status(status,"Nao e possivel colar aqui");
                        else {
                            char dst[160]; path_join(dst,sizeof(dst),path,base_name(clip));
                            if(seqs(clip,dst)){ set_status(status,"Origem e destino iguais"); }
                            else if(clip_mode==1){
                                if(copy_file(clip,dst)==0) set_status(status,"Colado"); else set_status(status,"Falha ao colar");
                            } else if(clip_mode==2){
                                if(sys_vfs_rename(clip,dst)==0){ set_status(status,"Movido"); clip[0]=0; clip_mode=0; }
                                else if(copy_file(clip,dst)==0 && sys_vfs_unlink(clip)==0){ set_status(status,"Movido"); clip[0]=0; clip_mode=0; }
                                else set_status(status,"Falha ao mover");
                            }
                        }
                    } else if(ci==2){ /* Nova pasta */
                        if(in_computer) set_status(status,"Nao e possivel criar aqui");
                        else {
                            char np[160]; path_join(np,sizeof(np),path,"Nova pasta");
                            if(sys_vfs_mkdir(np)==0) set_status(status,"Pasta criada"); else set_status(status,"Falha ao criar pasta");
                        }
                    } else if(ci==3){ /* Propriedades da pasta */
                        modal=2; scpy(modal_title,"Propriedades");
                        modal_body[0]=0; scat(modal_body,"Pasta: "); scat(modal_body, in_computer?"Computador":path);
                    }
                }
            }
            ctx_open=0;
            last_mb=mb;
            goto render;
        }

        if(lclick && !ctx_open){
            /* nav buttons */
            if(inr(mx,my,12,10,30,28) && hpos>0){ hpos--; scpy(path,hist[hpos]); in_computer=seqs(path,"::computer"); sel=-1; scroll=0; }
            else if(inr(mx,my,46,10,30,28) && hpos<hcount-1){ hpos++; scpy(path,hist[hpos]); in_computer=seqs(path,"::computer"); sel=-1; scroll=0; }
            else if(inr(mx,my,80,10,30,28)){
                if(!in_computer){ char p2[128]; scpy(p2,path); parent(p2); scpy(path,p2); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            }
            else if(inr(mx,my,0,topH,sideW,H-topH)){
                int si=(my-(topH+36))/34;
                if(si>=0 && si<scn){ scpy(path,sc[si].path); in_computer=sc[si].special; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            }
            else if(inr(mx,my,listX,y0,listW,mshow*rowH)){
                int idx=scroll + (my-y0)/rowH;
                if(idx>=0 && idx<n){
                    long now = sys_ticks();
                    int dbl = (idx==last_click_idx && (now-last_click_tick) < 45);
                    int was_sel = (sel==idx);
                    last_click_idx=idx; last_click_tick=now;
                    sel=idx;
                    int activate = dbl || was_sel;
                    if(activate){
                        if(in_computer){
                            if(idx==0){ scpy(path,"/"); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                            else if(nodes[idx].name[0]=='/'){ scpy(path,nodes[idx].name); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                        } else if(nodes[idx].type==2){
                            char np[128]; scpy(np,path); if(np[slen(np)-1]!='/') scat(np,"/"); scat(np,nodes[idx].name);
                            scpy(path,np); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0;
                        } else {
                            char fp[128]; scpy(fp,path); if(fp[slen(fp)-1]!='/') scat(fp,"/"); scat(fp,nodes[idx].name);
                            open_file(fp, nodes[idx].name, status);
                        }
                        last_click_idx=-2;
                    }
                }
            } else {
                sel=-1; last_click_idx=-2;
            }
        }

        if(key==27){ if(ctx_open) ctx_open=0; else sys_exit(); }
        if((key=='\n'||key=='\r') && sel>=0 && sel<n && !ctx_open){
            if(in_computer){
                if(sel==0){ scpy(path,"/"); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
                else if(nodes[sel].name[0]=='/'){ scpy(path,nodes[sel].name); in_computer=0; push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            }
            else if(nodes[sel].type==2){ char np[128]; scpy(np,path); if(np[slen(np)-1]!='/') scat(np,"/"); scat(np,nodes[sel].name); scpy(path,np); push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; }
            else { char fp[128]; scpy(fp,path); if(fp[slen(fp)-1]!='/') scat(fp,"/"); scat(fp,nodes[sel].name); open_file(fp, nodes[sel].name, status); }
        }
        if((key=='\b'||key==127) && !ctx_open){ if(!in_computer){ char p2[128]; scpy(p2,path); parent(p2); scpy(path,p2); push_hist(hist,&hcount,&hpos,path); sel=-1; scroll=0; } }
        if((key=='j'||key==2||key==0x81) && sel<n-1) sel++; /* j / Ctrl+B / seta baixo */
        if((key=='k'||key==0x80) && sel>0) sel--;             /* k / seta cima */
render:
        { /* hash da tela: sem mudanca, pula desenho/present (30fps max) */
            unsigned hh=2166136261u;
            hh=arq_hash_mix(hh,(unsigned)W); hh=arq_hash_mix(hh,(unsigned)H);
            { /* hover por ELEMENTO, nao por pixel: mx/my crus forcavam
               * redraw+present a cada movimento do mouse (30x/s) */
              int hhov=-1;
              if(ctx_open || modal){ hh=arq_hash_mix(hh,(unsigned)mx); hh=arq_hash_mix(hh,(unsigned)my); }
              else {
                if(inr(mx,my,12,10,30,28)) hhov=1000;
                else if(inr(mx,my,46,10,30,28)) hhov=1001;
                else if(inr(mx,my,80,10,30,28)) hhov=1002;
                else {
                    for(int i=0;i<scn;i++){ int iy=topH+36+i*34; if(inr(mx,my,8,iy,sideW-16,30)){ hhov=2000+i; break; } }
                    if(hhov<0 && mx>=listX && mx<listX+listW && my>=y0 && my<y0+mshow*rowH){
                        int ri=(my-y0)/rowH; if(ri>=0 && ri<mshow) hhov=3000+scroll+ri;
                    }
                }
                hh=arq_hash_mix(hh,(unsigned)hhov);
              }
            }
            hh=arq_hash_mix(hh,(unsigned)in_computer); hh=arq_hash_mix(hh,(unsigned)sel);
            hh=arq_hash_mix(hh,(unsigned)scroll); hh=arq_hash_mix(hh,(unsigned)n);
            /* last_list_tick FORA do hash: forcava present 1x/s sem mudanca visual */
            hh=arq_hash_mix(hh,(unsigned)ctx_open); hh=arq_hash_mix(hh,(unsigned)ctx_x);
            hh=arq_hash_mix(hh,(unsigned)ctx_y); hh=arq_hash_mix(hh,(unsigned)ctx_kind);
            hh=arq_hash_mix(hh,(unsigned)ctx_idx); hh=arq_hash_mix(hh,(unsigned)modal);
            hh=arq_hash_mix(hh,(unsigned)hpos); hh=arq_hash_mix(hh,(unsigned)hcount);
            hh=arq_hash_str(hh,path); hh=arq_hash_str(hh,status);
            hh=arq_hash_str(hh,modal_input); hh=arq_hash_str(hh,modal_title); hh=arq_hash_str(hh,modal_body);
            for(int ni=0;ni<n;ni++){ hh=arq_hash_mix(hh,(unsigned)nodes[ni].type); hh=arq_hash_mix(hh,(unsigned)nodes[ni].size); hh=arq_hash_str(hh,nodes[ni].name); }
            if(have_draw_hash && hh==last_draw_hash){ last_mb=mb; sys_sleep(33); continue; }
            last_draw_hash=hh; have_draw_hash=1;
        }
        /* render */
        fx_fill(&fxs,0,0,W,H,0x1B1E24);
        fx_fill(&fxs,0,0,W,topH,0x232730);
        fx_fill(&fxs,0,topH-1,W,1,0x353B45);

        uint32_t nb=0x2D3340, nbh=0x3A4252;
        fx_fill(&fxs,12,10,30,28,inr(mx,my,12,10,30,28)?nbh:nb); fx_rect(&fxs,12,10,30,28,0x4A5565); fx_text(&fxs,21,16,"<",0xE6EBF2,inr(mx,my,12,10,30,28)?nbh:nb);
        fx_fill(&fxs,46,10,30,28,inr(mx,my,46,10,30,28)?nbh:nb); fx_rect(&fxs,46,10,30,28,0x4A5565); fx_text(&fxs,55,16,">",0xE6EBF2,inr(mx,my,46,10,30,28)?nbh:nb);
        fx_fill(&fxs,80,10,30,28,inr(mx,my,80,10,30,28)?nbh:nb); fx_rect(&fxs,80,10,30,28,0x4A5565); fx_text(&fxs,89,16,"^",0xE6EBF2,inr(mx,my,80,10,30,28)?nbh:nb);
        fx_fill(&fxs,122,10,W-134,28,0x1A1E26); fx_rect(&fxs,122,10,W-134,28,0x3E4755);
        fx_text(&fxs,132,16,in_computer?"Computador":path,0xC8D3E0,0x1A1E26);

        fx_fill(&fxs,0,topH,sideW,H-topH,0x20242C);
        fx_fill(&fxs,sideW-1,topH,1,H-topH,0x343B47);
        fx_text(&fxs,16,topH+14,"Locais",0x8B95A5,0x20242C);
        for(int i=0;i<scn;i++){
            int iy=topH+36+i*34;
            int active = seqs(path,sc[i].path);
            int hov=inr(mx,my,8,iy,sideW-16,30);
            uint32_t bg=active?0x2B5EA8:(hov?0x2A303A:0x20242C);
            if(active||hov) fx_fill(&fxs,8,iy,sideW-16,30,bg);
            if(sc[i].special) draw_disk_icon(16,iy+6,active?0xFFFFFF:0x8AB4F8);
            else draw_folder_icon(16,iy+5,active?0xFFFFFF:0x7DCFFF);
            fx_text(&fxs,44,iy+8,sc[i].name,active?0xFFFFFF:0xDCE3EC,bg);
        }

        fx_fill(&fxs,listX-4,listY-4,listW+8,listH+8,0x181B21);
        fx_rect(&fxs,listX-4,listY-4,listW+8,listH+8,0x343B47);
        fx_text(&fxs,listX,listY,"Nome",0x8893A2,0x181B21);
        fx_fill(&fxs,listX,listY+20,listW,1,0x343B47);

        if(n==0){ fx_text(&fxs,listX+10,y0+10,"Pasta vazia",0x7C8796,0x181B21); }
        for(int i=scroll;i<n && i<scroll+mshow;i++){
            int ry=y0+(i-scroll)*rowH;
            int isSel=(i==sel);
            int hov=inr(mx,my,listX,ry,listW,rowH-2);
            uint32_t bg=isSel?0x2C5FA8:(hov?0x242933:0x181B21);
            if(isSel||hov) fx_fill(&fxs,listX,ry,listW,rowH-2,bg);
            if(in_computer) draw_disk_icon(listX+8,ry+5,isSel?0xFFFFFF:0x8AB4F8);
            else if(nodes[i].type==2) draw_folder_icon(listX+8,ry+4,isSel?0xFFFFFF:0x7DCFFF);
            else draw_file_icon(listX+8,ry+3,isSel?0xFFFFFF:0xD6DEE8);
            fx_text(&fxs,listX+38,ry+7,nodes[i].name,isSel?0xFFFFFF:0xDCE3EC,bg);
        }

        /* status bar */
        fx_fill(&fxs,0,H-22,W,22,0x20242C); fx_rect(&fxs,0,H-22,W,1,0x343B47);
        if(status[0]) fx_text(&fxs,10,H-15,status,0xAAB4C2,0x20242C);
        else fx_text(&fxs,10,H-15,"Clique direito: menu de contexto",0x6F7A8A,0x20242C);
        { /* uso do disco (statfs) no canto direito da barra de status */
            vfs_statfs_t sf;
            if(sys_statfs(&sf)==0 && sf.total_bytes){
                unsigned long pct=(unsigned long)((sf.total_bytes-sf.free_bytes)*100/sf.total_bytes);
                char db[32]; db[0]=0; scat(db,"Disco ");
                { char t[16]; int ti=0; unsigned long v=pct; if(!v)t[ti++]='0'; while(v>0){t[ti++]='0'+(v%10);v/=10;} int di=slen(db); while(ti>0)db[di++]=t[--ti]; db[di]=0; }
                scat(db,"% usado");
                fx_text(&fxs,W-10-slen(db)*8,H-15,db,0x8893A2,0x20242C);
            }
        }

        /* context menu */
        if(ctx_open){
            int in_trash = seqs(path, "/usuario/trixie/.local/share/Trash");
            const char *file_items[]={"Abrir","Abrir com...","Renomear","Copiar","Mover","Excluir (Lixeira)","Propriedades","Fixar no Dock"};
            const char *trash_file_items[]={"Restaurar","Excluir permanentemente","Propriedades"};
            const char *empty_items[]={"Atualizar","Colar","Nova pasta","Propriedades da pasta"};
            const char *trash_empty_items[]={"Atualizar","Esvaziar lixeira","Propriedades da pasta"};
            int nitems;
            const char **items;
            if(ctx_kind==1){
                if(in_trash){ items=trash_file_items; nitems=3; }
                else { items=file_items; nitems=8; }
            } else {
                if(in_trash){ items=trash_empty_items; nitems=3; }
                else { items=empty_items; nitems=4; }
            }
            draw_ctx_menu(ctx_x,ctx_y,items,nitems,mx,my,W,H);
        }

        /* modal */
        if(modal==1) draw_modal(W,H,modal_title,modal_body,modal_input,1);
        else if(modal==2) draw_modal(W,H,modal_title,modal_body,"",0);

        last_mb=mb;
        fx_present(&fxs);
        sys_sleep(33); /* teto ~30fps */
    }
}
