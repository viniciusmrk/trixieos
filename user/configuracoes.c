/* Configuracoes (estilo Windows/Linux): abas Tela | Dock | Rede | Sobre.
 * - Tela: resolucao do bootlog (FB masks), modelo da GPU (syscall 100)
 *   e brilho do painel (syscalls 101/102) em slider clicavel/arrastavel;
 * - Dock: apps de /aplicativos (scan de manifest.txpk, como o servidor);
 * - Rede: NICs do PCI via syscall 103 (driver de rede ainda pendente);
 * - Sobre: BUILD (bootlog), CPU (CPUID), GPU, RAM e CPUs online. */
#include "sys.h"
#include "libirongfx.h"
static fx_surface_t fxs; /* IronGFX: superficie mapeada da janela */

static int slen(const char*s){int n=0;while(s&&s[n])n++;return n;}
static void scat(char*d,const char*s){if(!d||!s)return;while(*d)d++;while(*s)*d++=*s++;*d=0;}
static void scpy(char*d,const char*s){if(!d)return;if(!s){d[0]=0;return;}while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static void u2s(unsigned int v,char*b){char t[16];int i=0;if(v==0){b[0]='0';b[1]=0;return;}while(v>0){t[i++]='0'+(v%10);v/=10;}int j=0;while(i>0)b[j++]=t[--i];b[j]=0;}
static void hex4(unsigned int v,char*b){const char*h="0123456789ABCDEF";for(int i=3;i>=0;i--){int d=(v>>(i*4))&15;b[3-i]=h[d];}b[4]=0;}

#define COL_BG     0x14171Du
#define COL_PANEL  0x1B1F27u
#define COL_TEXT   0xE8EDF3u
#define COL_DIM    0x8892A0u
#define COL_ACCENT 0x2B7FFFu
#define COL_GREEN  0x34C759u
#define COL_LINE   0x2A3038u

/* ---------- modelo da CPU (CPUID brand string) ---------- */
static char cpu_model[64];
static void fill_cpu_model(void){
    unsigned int a=0,b=0,c=0,d=0;
    cpu_model[0]=0;
    __asm__ volatile("cpuid":"=a"(a),"=b"(b),"=c"(c),"=d"(d):"a"(0x80000000u));
    if(a>=0x80000004u){
        unsigned int regs[3][4];
        for(int leaf=0;leaf<3;leaf++){
            __asm__ volatile("cpuid":"=a"(a),"=b"(b),"=c"(c),"=d"(d):"a"(0x80000002u+(unsigned int)leaf));
            regs[leaf][0]=a; regs[leaf][1]=b; regs[leaf][2]=c; regs[leaf][3]=d;
        }
        unsigned char *p=(unsigned char*)regs;
        for(int i=0;i<48;i++) cpu_model[i]=(char)p[i];
        cpu_model[48]=0;
        int s=0; while(cpu_model[s]==' ') s++;
        if(s>0){ int j=0; while(cpu_model[s]) cpu_model[j++]=cpu_model[s++]; cpu_model[j]=0; }
        int e=slen(cpu_model); while(e>0 && cpu_model[e-1]==' ') cpu_model[--e]=0;
    }
    if(!cpu_model[0]) scpy(cpu_model,"CPU desconhecida");
}

/* ---------- bootlog: BUILD #, FB masks (resolucao), CPUs online ---------- */
static char build_str[24];
static int scr_w, scr_h, scr_pitch, cpus_online;


static int find_sub(const char*buf,long n,const char*needle){
    int m=slen(needle);
    for(long i=0;i+m<=n;i++){ int ok=1; for(int j=0;j<m;j++) if(buf[i+j]!=needle[j]){ok=0;break;} if(ok) return (int)i; }
    return -1;
}
static int parse_uint_at(const char*buf,long n,long pos){
    while(pos<n && buf[pos]!='-' && (buf[pos]<'0'||buf[pos]>'9')) pos++;
    int neg=0; if(pos<n && buf[pos]=='-'){neg=1;pos++;}
    int v=0, any=0;
    while(pos<n && buf[pos]>='0' && buf[pos]<='9'){ v=v*10+(buf[pos]-'0'); pos++; any=1; }
    return any ? (neg?-v:v) : -1;
}
static void scan_log_chunk(const char*buf,long n){
    if(!build_str[0]){
        int bi=find_sub(buf,n,"BUILD #");
        if(bi>=0){
            int p=bi+7, j=0;
            while(p<n && buf[p]>='0'&&buf[p]<='9' && j<20) build_str[j++]=buf[p++];
            build_str[j]=0;
        }
    }
    if(scr_w<=0){
        int fi=find_sub(buf,n,"FB masks");
        if(fi>=0){
            int wi=find_sub(buf+fi,n-fi,"w="), hi=find_sub(buf+fi,n-fi,"h="), pi=find_sub(buf+fi,n-fi,"pitch=");
            if(wi>=0) scr_w=parse_uint_at(buf,n,fi+wi+2);
            if(hi>=0) scr_h=parse_uint_at(buf,n,fi+hi+2);
            if(pi>=0) scr_pitch=parse_uint_at(buf,n,fi+pi+6);
        }
    }
    if(cpus_online<=0){
        int ci=find_sub(buf,n,"CPUs online:");
        if(ci>=0) cpus_online=parse_uint_at(buf,n,ci+13);
    }
}
static void parse_bootlog(void){
    /* Leitura em chunks de 8KB com overlap (marcador nao cruza
     * fronteira). Fonte primaria: arquivo /var/log/boot.log
     * (logsvc, caminho vfs_read provado); fallback: ring via
     * syscall 90 (copia p/ BSS sob demanda volta zeros em
     * builds alternativos — bug latente do caminho de copia). */
    static char buf[8192];
    build_str[0]=0;
    for(long off=0; off<128*1024; off+=4096){
        long n=sys_vfs_read_at("/var/log/boot.log",buf,sizeof(buf)-1,(unsigned long)off);
        if(n<=0) break;
        if(n>=(long)sizeof(buf)-1) n=sizeof(buf)-1;
        buf[n]=0;
        scan_log_chunk(buf,n);
        if(build_str[0] && scr_w>0 && cpus_online>0) return;
        if(n<8191) break;
    }
    for(long off=0; off<128*1024; off+=4096){
        long n=sys_bootlog_read(buf,sizeof(buf)-1,(unsigned long)off,(unsigned long*)0);
        if(n<=0) break;
        if(n>=(long)sizeof(buf)-1) n=sizeof(buf)-1;
        buf[n]=0;
        scan_log_chunk(buf,n);
        if(build_str[0] && scr_w>0 && cpus_online>0) return;
        if(n<8191) break;
    }
}

/* ---------- Dock: scan dos manifest.txpk em /aplicativos ---------- */
typedef struct { char title[48]; char path[128]; char dir[64]; int hidden; } dock_row_t;
#define DOCK_CFG_PATH "/usuario/trixie/.config/gui/dock.cfg"
static dock_row_t dock_rows[16];
static int dock_n;
static void dock_cfg_apply(void){
    /* dock.cfg: um diretorio por linha = app FORA do dock. */
    static char buf[2048];
    long n=sys_vfs_read(DOCK_CFG_PATH,buf,sizeof(buf)-1);
    if(n<=0) return;
    buf[n]=0;
    long i=0;
    while(i<n){
        long ls=i;
        while(i<n && buf[i]!='\n') i++;
        long le=i;
        if(i<n) i++;
        while(le>ls && (buf[le-1]=='\r'||buf[le-1]==' ')) le--;
        if(le<=ls) continue;
        buf[le]=0;
        for(int r=0;r<dock_n;r++) if(seqs(dock_rows[r].dir,buf+ls)) dock_rows[r].hidden=1;
        buf[le]='\n';
    }
}
/* escrita do cfg: syscall 104 do kernel (comando direto ao servidor) */
static int starts_with(const char*s,const char*p){ while(*p){ if(*s!=*p) return 0; s++; p++; } return 1; }
static void manifest_get(const char*buf,long n,const char*key,char*out,int outsz){
    int klen=slen(key);
    out[0]=0;
    long i=0;
    while(i<n){
        long ls=i;
        while(i<n && buf[i]!='\n') i++;
        long le=i;
        if(i<n) i++; /* pula \n */
        if(le-ls>klen && buf[ls+klen]=='='){
            int match=1;
            for(int j=0;j<klen;j++) if(buf[ls+j]!=key[j]){match=0;break;}
            if(match){
                long vs=ls+klen+1, ve=le;
                while(vs<ve && (buf[ve-1]=='\r'||buf[ve-1]==' ')) ve--;
                int o=0;
                while(vs<ve && o<outsz-1) out[o++]=buf[vs++];
                out[o]=0;
                return;
            }
        }
    }
}
static void scan_dock_apps(void){
    static vfs_node_t nodes[32];
    static char mbuf[2048];
    dock_n=0;
    int n=sys_vfs_list("/aplicativos",nodes,32);
    if(n<=0) return;
    for(int i=0;i<n && dock_n<16;i++){
        if(nodes[i].type!=2) continue;
        if(nodes[i].name[0]=='.') continue;
        char mpath[192]; mpath[0]=0;
        scat(mpath,"/aplicativos/"); scat(mpath,nodes[i].name); scat(mpath,"/manifest.txpk");
        long r=sys_vfs_read(mpath,mbuf,sizeof(mbuf)-1);
        if(r<=0) continue;
        mbuf[r]=0;
        char nm[48], ex[96];
        manifest_get(mbuf,r,"name",nm,sizeof(nm));
        manifest_get(mbuf,r,"exec",ex,sizeof(ex));
        if(!ex[0]) continue;
        dock_row_t *row=&dock_rows[dock_n++];
        row->title[0]=0; row->path[0]=0; row->dir[0]=0; row->hidden=0;
        scpy(row->dir, nodes[i].name);
        scpy(row->title, nm[0]?nm:nodes[i].name);
        scat(row->path,"/aplicativos/"); scat(row->path,nodes[i].name); scat(row->path,"/"); scat(row->path,ex);
    }
    dock_cfg_apply();
}

/* ---------- estado ---------- */
static char gpu_model[64];
static net_dev_info_t nets[8];
static int n_nets;
static int tab;              /* 0 Tela, 1 Dock, 2 Rede, 3 Sobre */
static int bright = -1;      /* % atual; -1 = indisponivel */
static int scr_row;          /* rolagem (linhas) das abas com overflow */
static const char *tab_names[4] = {"Tela","Dock","Rede","Sobre"};

static uint32_t gfx_engines; /* fx_caps: bit0 BCS */
static unsigned int ram_tot_mb, ram_free_mb;
static uint64_t ggtt_free_s, ggtt_tot_s, stolen_mb_v;
static void spec_row(int y,const char*label,const char*value){
    fx_text(&fxs,196,y,label,COL_DIM,COL_BG);
    fx_text(&fxs,330,y,value,COL_TEXT,COL_BG);
}
static int inr(int mx,int my,int x,int y,int w,int h){ return mx>=x&&mx<x+w&&my>=y&&my<y+h; }
static unsigned hash_mix(unsigned h,unsigned v){ h^=v; h*=16777619u; return h; }

static void set_bright_from_x(int mx,int track_x,int track_w){
    if(bright<0 && sys_backlight_get()<0) return;
    int pct = (mx-track_x)*100/track_w;
    if(pct<0)pct=0; if(pct>100)pct=100;
    if(sys_backlight_set(pct)==0) bright=pct;
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb); fx_check(&fxs);
    fill_cpu_model();
    gpu_model[0]=0;
    if(sys_gpu_name(gpu_model,(long)sizeof(gpu_model))<=0) scpy(gpu_model,"GPU desconhecida");
    { fx_caps2_t caps; if(sys_fx_caps_query(&caps)==0) gfx_engines=caps.engines; }
    parse_bootlog();
    scan_dock_apps();
    { long r=sys_net_info(nets,8); n_nets = r>0?(int)r:0; }
    { long g=sys_backlight_get(); bright = g>=0?(int)g:-1; }

    unsigned last_hash=0; int have_hash=0;
    int prev_mb=0;
    for(;;){
        sys_fb_info(&fb); fx_check(&fxs);
        int W=(int)fb.w, H=(int)fb.h;
        if(W<=0||H<=0){ W=800; H=600; }

        app_event_t ev; int key=0,mx=0,my=0,mb=0; long eret;
        do {
            eret=sys_get_event(&ev);
            if(ev.type==1) key=ev.key;
            mx=ev.mx; my=ev.my; mb=ev.mb;
        } while(eret==1);
        if(key==27) sys_exit();
        if(key>='1'&&key<='4'){ tab=key-'1'; scr_row=0; }
        if(tab==1||tab==3){
            if(key==0x81) scr_row++;        /* seta baixo */
            if(key==0x80 && scr_row>0) scr_row--; /* seta cima */
        }
        if(bright>=0){
            if(key=='+'||key=='='){ int p=bright+5; if(p>100)p=100; if(sys_backlight_set(p)==0) bright=p; }
            if(key=='-'){ int p=bright-5; if(p<0)p=0; if(sys_backlight_set(p)==0) bright=p; }
        }

        int lclick=(mb&1)&&!(prev_mb&1);
        /* slider: clique ou arrastar atualiza o brilho */
        int track_x=254, track_w=W-354; if(track_w<120)track_w=120;
        int track_y=170;
        /* metricas de rolagem (abas Dock/Sobre podem estourar a janela) */
        int content_h = (tab==1) ? (26+dock_n*20+26) : (tab==3) ? 382 : 0;
        int view_h = H-100; if(view_h<40) view_h=40;
        int total_rows = (content_h+19)/20;
        int vis_rows = view_h/20; if(vis_rows<1) vis_rows=1;
        int max_row = total_rows>vis_rows ? total_rows-vis_rows : 0;
        if(scr_row>max_row) scr_row=max_row;
        if(scr_row<0) scr_row=0;
        int sb_track_y=84, sb_track_h=H-104; if(sb_track_h<40) sb_track_h=40;
        int sb_thumb_h = total_rows>0 ? sb_track_h*vis_rows/total_rows : sb_track_h;
        if(sb_thumb_h<20) sb_thumb_h=20;
        if(sb_thumb_h>sb_track_h) sb_thumb_h=sb_track_h;
        int sb_thumb_y = sb_track_y + (max_row>0 ? (sb_track_h-sb_thumb_h)*scr_row/max_row : 0);
        if((tab==1||tab==3) && max_row>0 && (mb&1) && mx>=W-22){
            if(my<sb_thumb_y) scr_row-=vis_rows;
            else if(my>sb_thumb_y+sb_thumb_h) scr_row+=vis_rows;
            else if(sb_track_h>sb_thumb_h) scr_row=(my-sb_track_y-sb_thumb_h/2)*max_row/(sb_track_h-sb_thumb_h);
            if(scr_row>max_row) scr_row=max_row;
            if(scr_row<0) scr_row=0;
        }
        if(bright>=0 && (mb&1) && inr(mx,my,track_x-6,track_y-8,track_w+12,36))
            set_bright_from_x(mx,track_x,track_w);
        if(lclick){
            for(int i=0;i<4;i++)
                if(inr(mx,my,10,56+i*44,156,38)){ tab=i; scr_row=0; }
            if(tab==1 && mx>=196 && mx<214){
                int ri=scr_row+(my-110)/20;
                if(ri>=0 && ri<dock_n && my>=110+ri*20 && my<110+ri*20+20){
                    int nh=!dock_rows[ri].hidden;
                    /* comando direto ao servidor (persiste + notifica) */
                    if(sys_dock_set_hidden(dock_rows[ri].dir,nh)==0) dock_rows[ri].hidden=nh;
                }
            }
            if(bright>=0){
                if(inr(mx,my,track_x-38,track_y-6,26,22)){ int p=bright-5; if(p<0)p=0; if(sys_backlight_set(p)==0) bright=p; }
                else if(inr(mx,my,track_x+track_w+12,track_y-6,26,22)){ int p=bright+5; if(p>100)p=100; if(sys_backlight_set(p)==0) bright=p; }
            }
        }
        prev_mb=mb;

        /* hash do frame (pula redesenho ocioso; hover por elemento) */
        int hov=-1;
        for(int i=0;i<4;i++) if(inr(mx,my,10,56+i*44,156,38)) hov=100+i;
        if(inr(mx,my,track_x-6,track_y-8,track_w+12,36)) hov=200;
        if(inr(mx,my,track_x-38,track_y-6,26,22)) hov=210;
        if(inr(mx,my,track_x+track_w+12,track_y-6,26,22)) hov=211;
        if(tab==1) for(int i=0;i<dock_n;i++) if(inr(mx,my,196,110+(i-scr_row)*20,18,18)) hov=300+i;
        if((tab==1||tab==3) && max_row>0 && mx>=W-22 && my>=sb_track_y && my<sb_track_y+sb_track_h) hov=400;
        if(tab==3){
            render_stats_t rs;
            if(sys_render_stats(&rs)==0){ ggtt_free_s=rs.ggtt_free_slots; ggtt_tot_s=rs.ggtt_total_slots; stolen_mb_v=rs.stolen_mb; }
            unsigned long mi=sys_meminfo();
            ram_tot_mb=(unsigned int)(((mi&0xffffffffUL)*4096UL)/(1024*1024));
            ram_free_mb=(unsigned int)(((mi>>32)&0xffffffffUL)*4096UL/(1024*1024));
        }
        unsigned hh=2166136261u;
        hh=hash_mix(hh,(unsigned)tab); hh=hash_mix(hh,(unsigned)bright);
        hh=hash_mix(hh,(unsigned)hov); hh=hash_mix(hh,(unsigned)mx*(mb&1));
        hh=hash_mix(hh,(unsigned)W); hh=hash_mix(hh,(unsigned)H);
        hh=hash_mix(hh,(unsigned)dock_n); hh=hash_mix(hh,(unsigned)n_nets);
        for(int i=0;i<dock_n;i++) hh=hash_mix(hh,(unsigned)dock_rows[i].hidden);
        hh=hash_mix(hh,(unsigned)ram_free_mb); hh=hash_mix(hh,(unsigned)ggtt_free_s); hh=hash_mix(hh,(unsigned)scr_row);
        if(have_hash && hh==last_hash){ sys_sleep(33); continue; }
        last_hash=hh; have_hash=1;

        /* ---------- desenho ---------- */
        fx_fill(&fxs,0,0,W,H,COL_BG);
        /* barra lateral estilo Windows 11: titulo + nav vertical com icones */
        fx_fill(&fxs,0,0,176,H,COL_PANEL);
        fx_text(&fxs,14,16,"Configuracoes",COL_TEXT,COL_PANEL);
        for(int i=0;i<4;i++){
            int ny=56+i*44;
            uint32_t bg = (tab==i)?0x2B5EA8u:COL_PANEL;
            uint32_t fg = (tab==i)?0xFFFFFFu:COL_DIM;
            if(hov==100+i && tab!=i) bg=0x252B35u;
            fx_fill(&fxs,10,ny,156,38,bg);
            /* icone simples por item (18x18 em 18,ny+10) */
            uint32_t ic = (tab==i)?0xFFFFFFu:COL_DIM;
            if(i==0){ /* monitor */
                fx_rect(&fxs,18,ny+10,18,13,ic); fx_fill(&fxs,25,ny+23,4,4,ic);
            } else if(i==1){ /* dock: barra + apps */
                fx_fill(&fxs,19,ny+11,4,4,ic); fx_fill(&fxs,25,ny+11,4,4,ic); fx_fill(&fxs,31,ny+11,4,4,ic);
                fx_fill(&fxs,18,ny+20,18,4,ic);
            } else if(i==2){ /* rede: globo (disco + meridianos) */
                for(int dy=-5;dy<=5;dy++){ int hw=5-(dy<0?-dy:dy)*2/3; fx_fill(&fxs,27-hw,ny+15+dy,hw*2+1,1,ic); }
                fx_fill(&fxs,26,ny+10,1,11,bg==COL_PANEL?COL_PANEL:bg);
            } else { /* sobre: i em circulo */
                for(int dy=-5;dy<=5;dy++){ int hw=5-(dy<0?-dy:dy)*2/3; if(dy>-5&&dy<5){ fx_fill(&fxs,25-hw,ny+15+dy,1,1,ic); fx_fill(&fxs,29+hw,ny+15+dy,1,1,ic);} else fx_fill(&fxs,27-hw,ny+15+dy,hw*2+1,1,ic); }
                fx_text(&fxs,25,ny+11,"i",ic,bg);
            }
            fx_text(&fxs,44,ny+14,tab_names[i],fg,bg);
        }
        fx_fill(&fxs,176,0,1,H,COL_LINE);
        int y=84;
        if(tab==1||tab==3) fx_set_clip(&fxs,186,80,W-186,H-96);
        char ln[200], nb[24];

        if(tab==0){
            /* ---------- Tela ---------- */
            fx_text(&fxs,192,y,"Tela",COL_ACCENT,COL_BG); y+=26;
            ln[0]=0; scat(ln,"Resolucao: ");
            if(scr_w>0&&scr_h>0){ u2s((unsigned)scr_w,nb); scat(ln,nb); scat(ln,"x"); u2s((unsigned)scr_h,nb); scat(ln,nb); }
            else scat(ln,"-");
            if(scr_pitch>0){ scat(ln,"  (pitch "); u2s((unsigned)scr_pitch,nb); scat(ln,nb); scat(ln,")"); }
            fx_text(&fxs,196,y,ln,COL_TEXT,COL_BG); y+=22;
            ln[0]=0; scat(ln,"GPU: "); scat(ln,gpu_model);
            fx_text(&fxs,196,y,ln,COL_DIM,COL_BG); y+=34;
            /* slider de brilho */
            fx_text(&fxs,196,track_y-20,"Brilho do painel",COL_TEXT,COL_BG);
            uint32_t track_col = bright>=0?COL_PANEL:0x1A1E26u;
            /* botoes - / + ladeando a trilha */
            fx_fill(&fxs,track_x-38,track_y-6,26,22,COL_PANEL);
            fx_rect(&fxs,track_x-38,track_y-6,26,22, hov==210?COL_ACCENT:COL_LINE);
            fx_text(&fxs,track_x-29,track_y-2,"-", bright>=0?COL_TEXT:COL_DIM, COL_PANEL);
            fx_fill(&fxs,track_x+track_w+12,track_y-6,26,22,COL_PANEL);
            fx_rect(&fxs,track_x+track_w+12,track_y-6,26,22, hov==211?COL_ACCENT:COL_LINE);
            fx_text(&fxs,track_x+track_w+21,track_y-2,"+", bright>=0?COL_TEXT:COL_DIM, COL_PANEL);
            fx_fill(&fxs,track_x,track_y,track_w,10,track_col);
            if(bright>=0){
                int fillw = track_w*bright/100;
                fx_fill(&fxs,track_x,track_y,fillw,10,COL_ACCENT);
                int kx = track_x+fillw-5; if(kx<track_x)kx=track_x;
                fx_fill(&fxs,kx,track_y-4,10,18,0xFFFFFFu);
            }
            ln[0]=0;
            if(bright>=0){ u2s((unsigned)bright,nb); scat(ln,nb); scat(ln,"%"); }
            else scat(ln,"-");
            fx_text(&fxs,track_x+track_w+46,track_y+2,ln,bright>=0?COL_GREEN:COL_DIM,COL_BG);
            y=track_y+36;
            if(bright>=0) fx_text(&fxs,196,y,"Arraste o controle ou use as teclas + e -",COL_DIM,COL_BG);
            else fx_text(&fxs,196,y,"Brilho: nao suportado neste hardware",COL_DIM,COL_BG);
            y+=22;
            fx_text(&fxs,196,y,"Modo de video: GOP herdado (modesetting pendente)",COL_DIM,COL_BG);
        } else if(tab==1){
            /* ---------- Dock ---------- */
            y -= scr_row*20;
            fx_text(&fxs,192,y,"Aplicativos no Dock",COL_ACCENT,COL_BG);
            ln[0]=0; scat(ln,"  "); u2s((unsigned)dock_n,nb); scat(ln,nb); scat(ln," app(s)");
            fx_text(&fxs,372,y,ln,COL_DIM,COL_BG); y+=26;
            if(dock_n==0) fx_text(&fxs,196,y,"Nenhum app encontrado em /aplicativos.",COL_DIM,COL_BG);
            for(int i=0;i<dock_n && y<H-40;i++){
                { int bx=196, by=y+1; /* checkbox: marcado = app no dock */
                  if(dock_rows[i].hidden){ fx_rect(&fxs,bx,by,14,14,COL_DIM); }
                  else { fx_fill(&fxs,bx,by,14,14,COL_ACCENT);
                         for(int d=0;d<8;d++){ fx_fill(&fxs,bx+3+d,by+3+d,2,2,0xFFFFFFu); fx_fill(&fxs,bx+3+d,by+10-d,2,2,0xFFFFFFu); } } }
                fx_text(&fxs,220,y,dock_rows[i].title,dock_rows[i].hidden?COL_DIM:COL_TEXT,COL_BG);
                int maxc=(W-396)/8; if(maxc<10)maxc=10;
                char p[160]; scpy(p,dock_rows[i].path);
                if(slen(p)>maxc){ p[maxc-2]='.'; p[maxc-1]='.'; p[maxc]=0; }
                fx_text(&fxs,376,y,p,COL_DIM,COL_BG);
                y+=20;
            }
            y+=6;
            fx_text(&fxs,196,y,"Desmarcar oculta o app do dock (salva em dock.cfg).",COL_DIM,COL_BG);
        } else if(tab==2){
            /* ---------- Rede ---------- */
            fx_text(&fxs,192,y,"Rede",COL_ACCENT,COL_BG); y+=26;
            if(n_nets==0){
                fx_text(&fxs,196,y,"Nenhuma interface de rede detectada no PCI.",COL_DIM,COL_BG);
            } else {
                fx_text(&fxs,196,y,"Dispositivo        Barramento     IRQ",COL_DIM,COL_BG); y+=20;
                for(int i=0;i<n_nets;i++){
                    char h1[8],h2[8]; ln[0]=0;
                    hex4(nets[i].vendor,h1); hex4(nets[i].device,h2);
                    scat(ln,h1); scat(ln,":"); scat(ln,h2);
                    scat(ln,"   ");
                    u2s(nets[i].bus,nb); scat(ln,nb); scat(ln,":");
                    u2s(nets[i].slot,nb); scat(ln,nb); scat(ln,".");
                    u2s(nets[i].func,nb); scat(ln,nb);
                    scat(ln,"   IRQ "); u2s(nets[i].irq,nb); scat(ln,nb);
                    fx_text(&fxs,196,y,ln,COL_TEXT,COL_BG); y+=20;
                }
            }
            y+=8;
            fx_text(&fxs,196,y,"Driver de rede: pendente (sem stack IP ainda).",COL_DIM,COL_BG);
        } else {
            /* ---------- Sobre: ficha tecnica (rotulo x valor) ---------- */
            y -= scr_row*20;
            fx_text(&fxs,192,y,"Sobre",COL_ACCENT,COL_BG); y+=26;
            fx_text(&fxs,196,y,"Sistema",COL_DIM,COL_BG); y+=20;
            ln[0]=0; scat(ln,"TrixieOS BUILD #"); scat(ln,build_str[0]?build_str:"-");
            spec_row(y,"Versao",ln); y+=20;
            spec_row(y,"Kernel","x86_64"); y+=28;
            fx_text(&fxs,196,y,"Hardware",COL_DIM,COL_BG); y+=20;
            spec_row(y,"CPU",cpu_model); y+=20;
            ln[0]=0; if(cpus_online>0){ u2s((unsigned)cpus_online,nb); scat(ln,nb); scat(ln," nucleos"); } else scat(ln,"-");
            spec_row(y,"Nucleos",ln); y+=20;
            ln[0]=0; u2s(ram_tot_mb,nb); scat(ln,nb); scat(ln," MiB ("); u2s(ram_free_mb,nb); scat(ln,nb); scat(ln," MiB livres)");
            spec_row(y,"Memoria RAM",ln); y+=20;
            spec_row(y,"GPU",gpu_model); y+=20;
            ln[0]=0;
            if(ggtt_tot_s){
                unsigned int tot_mb=(unsigned int)(ggtt_tot_s*4096ULL/(1024*1024));
                unsigned int used_mb=(unsigned int)((ggtt_tot_s-ggtt_free_s)*4096ULL/(1024*1024));
                u2s(used_mb,nb); scat(ln,nb); scat(ln," de "); u2s(tot_mb,nb); scat(ln,nb); scat(ln," MiB (GGTT)");
                if(stolen_mb_v){ scat(ln," + "); u2s((unsigned int)stolen_mb_v,nb); scat(ln,nb); scat(ln," MiB stolen"); }
            } else scat(ln,"- (sem iGPU)");
            spec_row(y,"Memoria de video",ln); y+=28;
            fx_text(&fxs,196,y,"Graficos",COL_DIM,COL_BG); y+=20;
            spec_row(y,"API grafica", (gfx_engines&1u)?"IronGFX 2D (BCS)":"IronGFX 2D (software)"); y+=20;
            ln[0]=0;
            if(scr_w>0&&scr_h>0){ u2s((unsigned)scr_w,nb); scat(ln,nb); scat(ln,"x"); u2s((unsigned)scr_h,nb); scat(ln,nb);
                if(scr_pitch>0){ scat(ln," (pitch "); u2s((unsigned)scr_pitch,nb); scat(ln,nb); scat(ln,")"); } }
            else scat(ln,"-");
            spec_row(y,"Tela",ln); y+=20;
            spec_row(y,"Modo de video","GOP herdado"); y+=28;
            fx_text(&fxs,196,y,"Configuracoes v1.0",COL_DIM,COL_BG);
        }

        fx_reset_clip(&fxs);
        /* barra de rolagem (abas com overflow) */
        if((tab==1||tab==3) && max_row>0){
            fx_fill(&fxs,W-16,sb_track_y,10,sb_track_h,0x1F242E);
            fx_fill(&fxs,W-16,sb_thumb_y,10,sb_thumb_h, hov==400?COL_ACCENT:COL_DIM);
        }
        fx_present(&fxs);
        sys_sleep(33);
    }
}
