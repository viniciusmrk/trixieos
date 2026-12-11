#include "sys.h"
#include "libirongfx.h"
static fx_surface_t fxs; /* IronGFX: superficie mapeada da janela */
#define K_UP 0x80
#define K_DOWN 0x81
#define K_LEFT 0x82
#define K_RIGHT 0x83
#define K_HOME 0x84
#define K_END 0x85
#define K_PGUP 0x86
#define K_PGDN 0x87
#define K_DEL 0x88

static int slen(const char*s){int n=0;while(s&&s[n])n++;return n;}
static void scpy(char*d,const char*s){if(!d)return; if(!s){d[0]=0;return;} while(*s)*d++=*s++;*d=0;}
static void scat(char*d,const char*s){if(!d||!s)return; while(*d)d++; while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){if(!a||!b)return 0; while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static void i2s(int v,char*b){char t[16];int i=0,neg=0;if(v==0){b[0]='0';b[1]=0;return;}if(v<0){neg=1;v=-v;}while(v>0){t[i++]='0'+(v%10);v/=10;}int j=0;if(neg)b[j++]='-';while(i>0)b[j++]=t[--i];b[j]=0;}

#define NL 300
#define NC 128
static char lines[NL][NC+1];
static int nlines=1, curL=0, curC=0, scrollY=0;
static char fpath[128]="";
static char status[80]="Novo arquivo";
static int dirty=0;

static void set_status(const char*s){ scpy(status,s?s:""); }
static void clear_buf(void){ for(int i=0;i<NL;i++) lines[i][0]=0; nlines=1; curL=0; curC=0; scrollY=0; dirty=0; }

static int load_file(const char*path){
    char buf[8192]; int r=sys_vfs_read(path,buf,sizeof(buf)-1);
    if(r<0) return -1;
    clear_buf();
    if(r==0){ scpy(fpath,path); set_status("Aberto (vazio)"); return 0; }
    buf[r]=0;
    int l=0,c=0;
    for(int i=0;i<r && l<NL;i++){
        char ch=buf[i];
        if(ch=='\r') continue;
        if(ch=='\n'){ lines[l][c]=0; l++; c=0; if(l<NL) lines[l][0]=0; }
        else if(ch=='\t'){ for(int t=0;t<4 && c<NC;c++,t++) lines[l][c]=' '; lines[l][c]=0; }
        else if((unsigned char)ch>=32 && c<NC){ lines[l][c++]=ch; lines[l][c]=0; }
    }
    lines[l][c]=0;
    nlines=l+1; if(nlines<1) nlines=1;
    scpy(fpath,path); dirty=0; set_status("Aberto");
    return 0;
}

static int save_file(const char*path){
    char buf[8192]; int p=0;
    for(int i=0;i<nlines && p<(int)sizeof(buf)-2;i++){
        for(int j=0;lines[i][j] && p<(int)sizeof(buf)-2;j++) buf[p++]=lines[i][j];
        if(i<nlines-1 && p<(int)sizeof(buf)-2) buf[p++]='\n';
    }
    buf[p]=0;
    sys_vfs_create(path);
    int w=sys_vfs_write(path,buf,(unsigned long)p);
    if(w>=0){ scpy(fpath,path); dirty=0; set_status("Salvo!"); return 0; }
    set_status("Erro ao salvar"); return -1;
}

static void insert_char(char ch){
    int len=slen(lines[curL]); if(len>=NC) return;
    for(int i=len;i>=curC;i--) lines[curL][i+1]=lines[curL][i];
    lines[curL][curC]=ch; curC++; dirty=1;
}
static void newline(void){
    if(nlines>=NL-1) return;
    for(int i=nlines;i>curL+1;i--){ scpy(lines[i],lines[i-1]); }
    scpy(lines[curL+1], lines[curL]+curC); lines[curL][curC]=0;
    curL++; curC=0; nlines++; dirty=1;
}
static void backspace(void){
    if(curC>0){ int len=slen(lines[curL]); for(int i=curC-1;i<len;i++) lines[curL][i]=lines[curL][i+1]; curC--; dirty=1; }
    else if(curL>0){
        int prev=slen(lines[curL-1]); int j=0; while(lines[curL][j] && prev<NC){ lines[curL-1][prev++]=lines[curL][j++]; }
        lines[curL-1][prev]=0;
        for(int i=curL;i<nlines-1;i++) scpy(lines[i],lines[i+1]);
        if(nlines>1){ lines[nlines-1][0]=0; nlines--; }
        curL--; curC=prev; dirty=1;
    }
}
static void del_char(void){
    int len=slen(lines[curL]);
    if(curC<len){ for(int i=curC;i<len;i++) lines[curL][i]=lines[curL][i+1]; dirty=1; }
    else if(curL<nlines-1){
        int prev=slen(lines[curL]); int j=0; while(lines[curL+1][j] && prev<NC){ lines[curL][prev++]=lines[curL+1][j++]; }
        lines[curL][prev]=0;
        for(int i=curL+1;i<nlines-1;i++) scpy(lines[i],lines[i+1]);
        if(nlines>1){ lines[nlines-1][0]=0; nlines--; }
        dirty=1;
    }
}

static int inr(int x,int y,int rx,int ry,int rw,int rh){ return x>=rx&&x<rx+rw&&y>=ry&&y<ry+rh; }
static void draw_folder_icon(int x,int y){
    fx_fill(&fxs,x,y+3,16,11,0xE0B44C);
    fx_fill(&fxs,x,y+1,7,3,0xE8C45C);
    fx_fill(&fxs,x+1,y+5,14,8,0xF2CC66);
}
static void draw_file_icon(int x,int y){
    fx_fill(&fxs,x+2,y,11,15,0xE6EDF3);
    fx_fill(&fxs,x+10,y,3,3,0x242A36);
    fx_fill(&fxs,x+9,y,1,4,0xB8C2CC);
    fx_fill(&fxs,x+2,y,11,1,0xB8C2CC); fx_fill(&fxs,x+2,y+14,11,1,0xB8C2CC);
    fx_fill(&fxs,x+2,y,1,15,0xB8C2CC); fx_fill(&fxs,x+12,y+3,1,12,0xB8C2CC);
}

enum { M_NONE=0, M_OPEN=1, M_SAVE=2 };
static int modal=M_NONE;
static char browse_dir[128];
static char fname[64];
static int fcur=0;
static vfs_node_t ents[64];
static int entc=0, sel=0, bscroll=0;
static char bhist[16][128];
static int bhcount=0, bhpos=0;

static void bhist_push(const char*p){
    if(bhpos<bhcount-1){ bhcount=bhpos+1; }
    if(bhcount<16){ scpy(bhist[bhcount++],p); bhpos=bhcount-1; }
    else { for(int i=1;i<16;i++) scpy(bhist[i-1],bhist[i]); scpy(bhist[15],p); bhpos=15; bhcount=16; }
}
static void path_join(char*out,int outsz,const char*dir,const char*name){
    out[0]=0;
    if(!dir||!dir[0]) scpy(out,"/");
    else scpy(out,dir);
    if(!name||!name[0]) return;
    int l=slen(out);
    if(l>0 && out[l-1]!='/'){ if(l<outsz-1){ out[l++]='/'; out[l]=0; } }
    int i=0; while(name[i] && l<outsz-1) out[l++]=name[i++]; out[l]=0;
}
static void path_up(char*p){
    int l=slen(p); if(l<=1){ scpy(p,"/"); return; }
    if(p[l-1]=='/') p[--l]=0;
    while(l>0 && p[l-1]!='/') l--;
    if(l==0) l=1;
    p[l]=0;
}
static void refresh_ents(void){
    int n = sys_vfs_list(browse_dir, ents, 64);
    if(n<0) n=0;
    int w=0;
    for(int i=0;i<n;i++){
        if(seqs(ents[i].name,".") || seqs(ents[i].name,"..")) continue;
        if(w!=i) ents[w]=ents[i];
        w++;
    }
    entc=w;
    sel=0; bscroll=0;
}
static void browse_to(const char*p, int push){
    scpy(browse_dir,p);
    if(push) bhist_push(browse_dir);
    refresh_ents();
}

static void modal_open(int mode){
    modal=mode;
    if(fpath[0]){
        char dir[128]; scpy(dir,fpath);
        int l=slen(dir); while(l>0 && dir[l-1]!='/') l--; 
        int nl=0; for(int i=l; fpath[i] && nl<63; i++) fname[nl++]=fpath[i]; fname[nl]=0;
        if(l<=1){ dir[0]='/'; dir[1]=0; } else { dir[l-1]=0; }
        scpy(browse_dir,dir);
    } else {
        scpy(browse_dir,"/usuario/Documentos");
        vfs_stat_t st; if(sys_vfs_stat(browse_dir,&st)!=0 || st.type!=2) scpy(browse_dir,"/");
        scpy(fname, mode==M_SAVE?"nota.txt":"");
    }
    bhcount=0; bhpos=0; bhist_push(browse_dir);
    fcur=slen(fname);
    refresh_ents();
    set_status(mode==M_OPEN?"Selecione um arquivo para abrir":"Escolha pasta e nome para salvar");
}

static void modal_confirm(void){
    if(modal==M_OPEN){
        char full[160];
        if(sel>=0 && sel<entc){
            if(ents[sel].type==2){
                char nd[128];
                if(seqs(ents[sel].name,"..")){ scpy(nd,browse_dir); path_up(nd); }
                else path_join(nd,sizeof(nd),browse_dir,ents[sel].name);
                browse_to(nd,1); return;
            }
            path_join(full,sizeof(full),browse_dir,ents[sel].name);
            if(load_file(full)!=0){ char m[160]; m[0]=0; scat(m,"Erro ao abrir: "); scat(m,full); set_status(m); }
            modal=M_NONE;
            return;
        }
        if(fname[0]){ path_join(full,sizeof(full),browse_dir,fname); if(load_file(full)!=0){ char m[160]; m[0]=0; scat(m,"Erro ao abrir: "); scat(m,full); set_status(m); } modal=M_NONE; }
    } else if(modal==M_SAVE){
        if(!fname[0]){ set_status("Informe um nome de arquivo"); return; }
        char full[160]; path_join(full,sizeof(full),browse_dir,fname);
        save_file(full);
        modal=M_NONE;
    }
}

static unsigned ed_hash_mix(unsigned h, unsigned v){ h ^= v; h *= 16777619u; return h; }
static unsigned ed_hash_str(unsigned h, const char*s){ if(s) for(int i=0;s[i];i++) h=ed_hash_mix(h,(unsigned char)s[i]); return ed_hash_mix(h,0xffu); }

void _start(void){
    fb_info_t fb; sys_fb_info(&fb); fx_check(&fxs);
    clear_buf();
    set_status("Novo arquivo - Ctrl+S salva, Ctrl+O abre");

    int last_mb=0;
    unsigned last_draw_hash=0; int have_draw_hash=0; /* pular redesenho ocioso */
    for(;;){
        sys_fb_info(&fb); fx_check(&fxs);
        int W=(int)fb.w, H=(int)fb.h;
        app_event_t ev; int key=0,mx=0,my=0,mb=0;
        /* do-while: idem Arquivos (estado do mouse vem mesmo com retorno 0) */
        { long eret;
          do {
              eret = sys_get_event(&ev);
              if(ev.type==1) key=ev.key;
              mx=ev.mx; my=ev.my; mb=ev.mb;
          } while (eret == 1);
        }
        int click=(mb&1)&&!(last_mb&1); last_mb=mb;

        if(modal!=M_NONE){
            int mw=W-60, mh=H-100, mx0=30, my0=50;
            int listY=my0+90, listH=mh-150, lineH=22;
            int listW=mw-36;
            int maxv=listH/lineH; if(maxv<1) maxv=1;
            if(key==27){ modal=M_NONE; set_status("Cancelado"); }
            else if(key==K_UP){ if(sel>0){ sel--; if(sel<bscroll) bscroll=sel; } }
            else if(key==K_DOWN){ if(sel<entc-1){ sel++; if(sel>=bscroll+maxv) bscroll=sel-maxv+1; } }
            else if(key==K_PGUP){ sel-=maxv; if(sel<0) sel=0; bscroll=sel; }
            else if(key==K_PGDN){ sel+=maxv; if(sel>=entc) sel=entc-1; if(sel<0) sel=0; if(sel>=bscroll+maxv) bscroll=sel-maxv+1; }
            else if(key=='\n'||key=='\r'){ modal_confirm(); }
            else if(key=='\b'||key==127){ if(fcur>0){ for(int i=fcur-1;i<slen(fname);i++) fname[i]=fname[i+1]; fcur--; } }
            else if(key==K_LEFT){ if(fcur>0)fcur--; else if(bhpos>0){ bhpos--; scpy(browse_dir,bhist[bhpos]); refresh_ents(); } else { char nd[128]; scpy(nd,browse_dir); path_up(nd); if(!seqs(nd,browse_dir)) browse_to(nd,1); } }
            else if(key==K_RIGHT){ if(fcur<slen(fname))fcur++; else if(bhpos<bhcount-1){ bhpos++; scpy(browse_dir,bhist[bhpos]); refresh_ents(); } }
            else if(key==K_HOME){ fcur=0; }
            else if(key==K_END){ fcur=slen(fname); }
            else if(key>=32 && key<127 && slen(fname)<62){ int l=slen(fname); for(int i=l;i>=fcur;i--) fname[i+1]=fname[i]; fname[fcur]=(char)key; fcur++; }
            if(click){
                if(inr(mx,my,mx0+12,my0+34,44,30)){
                    if(bhpos>0){ bhpos--; scpy(browse_dir,bhist[bhpos]); refresh_ents(); }
                    else { char nd[128]; scpy(nd,browse_dir); path_up(nd); if(!seqs(nd,browse_dir)) browse_to(nd,1); }
                }
                else if(inr(mx,my,mx0+62,my0+34,44,30)){ if(bhpos<bhcount-1){ bhpos++; scpy(browse_dir,bhist[bhpos]); refresh_ents(); } }
                else if(inr(mx,my,mx0+mw-170,my0+mh-36,70,28)){ modal=M_NONE; set_status("Cancelado"); }
                else if(inr(mx,my,mx0+mw-90,my0+mh-36,78,28)){ modal_confirm(); }
                else if(inr(mx,my,mx0+12+listW,listY,12,12)){ if(bscroll>0){ bscroll--; if(sel>=bscroll+maxv) sel=bscroll+maxv-1; } }
                else if(inr(mx,my,mx0+12+listW,listY+listH-12,12,12)){ int ms=entc-maxv; if(ms<0) ms=0; if(bscroll<ms){ bscroll++; if(sel<bscroll) sel=bscroll; } }
                else if(inr(mx,my,mx0+12+listW,listY+12,12,listH-24)){ int ms=entc-maxv; if(ms<0) ms=0; int rel=my-(listY+12); bscroll=(rel*(ms>0?ms:1))/(listH-24); if(bscroll<0)bscroll=0; if(bscroll>ms)bscroll=ms; }
                else if(inr(mx,my,mx0+12,listY,listW,listH)){
                    int idx=bscroll + (my-listY)/lineH;
                    if(idx>=0 && idx<entc){
                        sel=idx;
                        if(ents[idx].type==2){ char nd[128]; if(seqs(ents[idx].name,"..")){ scpy(nd,browse_dir); path_up(nd); } else path_join(nd,sizeof(nd),browse_dir,ents[idx].name); browse_to(nd,1); }
                        else { scpy(fname,ents[idx].name); fcur=slen(fname); if(modal==M_OPEN) modal_confirm(); }
                    }
                }
            }
        } else {
            if(key==27) sys_exit();
            if(key==19){ if(fpath[0]) save_file(fpath); else modal_open(M_SAVE); }
            else if(key==15){ modal_open(M_OPEN); }
            else if(key=='\n'||key=='\r') newline();
            else if(key=='\b'||key==127) backspace();
            else if(key==K_DEL) del_char();
            else if(key==K_LEFT){ if(curC>0) curC--; else if(curL>0){ curL--; curC=slen(lines[curL]); } }
            else if(key==K_RIGHT){ if(curC<slen(lines[curL])) curC++; else if(curL<nlines-1){ curL++; curC=0; } }
            else if(key==K_UP){ if(curL>0){ curL--; if(curC>slen(lines[curL])) curC=slen(lines[curL]); } }
            else if(key==K_DOWN){ if(curL<nlines-1){ curL++; if(curC>slen(lines[curL])) curC=slen(lines[curL]); } }
            else if(key==K_HOME){ curC=0; }
            else if(key==K_END){ curC=slen(lines[curL]); }
            else if(key>=32 && key<127) insert_char((char)key);
            if(click){
                if(inr(mx,my,10,6,70,24)) modal_open(M_OPEN);
                else if(inr(mx,my,86,6,70,24)){ if(fpath[0]) save_file(fpath); else modal_open(M_SAVE); }
                else if(inr(mx,my,162,6,100,24)) modal_open(M_SAVE);
            }
        }

        { /* hash do estado visivel (+ fase do cursor): sem mudanca, pula
           * o desenho e o servidor nao recompõe a tela */
            unsigned hh=2166136261u;
            hh=ed_hash_mix(hh,(unsigned)W); hh=ed_hash_mix(hh,(unsigned)H);
            { /* hover por elemento (botoes da toolbar/modal), nao por pixel */
              int hhov=-1;
              if(modal==M_NONE){
                if(inr(mx,my,10,6,70,24)) hhov=1000;
                else if(inr(mx,my,86,6,70,24)) hhov=1001;
                else if(inr(mx,my,162,6,100,24)) hhov=1002;
              } else {
                int mw2=W-60, mh2=H-100;
                if(inr(mx,my,30+mw2-170,50+mh2-36,70,28)) hhov=2000;
                else if(inr(mx,my,30+mw2-90,50+mh2-36,78,28)) hhov=2001;
                else { hh=ed_hash_mix(hh,(unsigned)mx); hh=ed_hash_mix(hh,(unsigned)my); }
              }
              hh=ed_hash_mix(hh,(unsigned)hhov);
            }
            hh=ed_hash_mix(hh,(unsigned)modal); hh=ed_hash_mix(hh,(unsigned)dirty?7u:3u);
            hh=ed_hash_mix(hh,(unsigned)nlines); hh=ed_hash_mix(hh,(unsigned)curL);
            hh=ed_hash_mix(hh,(unsigned)curC); hh=ed_hash_mix(hh,(unsigned)scrollY);
            /* fase do blink FORA do hash: piscar forcava present+recompose
             * do servidor ~3x/s em idle; cursor fica no estado do ultimo desenho */
            hh=ed_hash_str(hh,fpath); hh=ed_hash_str(hh,status);
            for(int li=0;li<nlines;li++) hh=ed_hash_str(hh,lines[li]);
            hh=ed_hash_mix(hh,(unsigned)sel); hh=ed_hash_mix(hh,(unsigned)bscroll);
            hh=ed_hash_mix(hh,(unsigned)bhpos); hh=ed_hash_mix(hh,(unsigned)bhcount);
            hh=ed_hash_mix(hh,(unsigned)fcur); hh=ed_hash_mix(hh,(unsigned)entc);
            hh=ed_hash_str(hh,browse_dir); hh=ed_hash_str(hh,fname);
            for(int ei=0;ei<entc;ei++){ hh=ed_hash_mix(hh,(unsigned)ents[ei].type); hh=ed_hash_str(hh,ents[ei].name); }
            if(have_draw_hash && hh==last_draw_hash){ sys_sleep(33); continue; }
            last_draw_hash=hh; have_draw_hash=1;
        }

        uint32_t bg=0x1A1C21, bar=0x232730, border=0x353B47;
        fx_fill(&fxs,0,0,W,H,bg);
        fx_fill(&fxs,0,0,W,36,bar);
        int bx[3]={10,86,162}; int bw[3]={70,70,100}; const char*bl[3]={"Abrir","Salvar","Salvar como"};
        for(int i=0;i<3;i++){
            int hov=inr(mx,my,bx[i],4,bw[i],28);
            fx_fill(&fxs,bx[i],4,bw[i],28,hov?0x3A4252:0x2D3442);
            fx_fill(&fxs,bx[i],4,bw[i],1,0x4A5568); fx_fill(&fxs,bx[i],31,bw[i],1,0x4A5568);
            fx_fill(&fxs,bx[i],4,1,28,0x4A5568); fx_fill(&fxs,bx[i]+bw[i]-1,4,1,28,0x4A5568);
            fx_text(&fxs,bx[i]+8,10,bl[i],0xE6EDF3,hov?0x3A4252:0x2D3442);
        }
        char title[160]; title[0]=0; scat(title, fpath[0]?fpath:"Sem titulo"); if(dirty) scat(title," *");
        fx_text(&fxs,275,10,title,0xAAB4C0,bar);
        fx_fill(&fxs,0,36,W,1,border);

        int textTop=42, textBot=H-26, lineH=18;
        int maxv=(textBot-textTop)/lineH; if(maxv<1) maxv=1;
        if(curL<scrollY) scrollY=curL;
        if(curL>=scrollY+maxv) scrollY=curL-maxv+1;
        if(scrollY<0) scrollY=0;
        for(int i=0;i<maxv && scrollY+i<nlines;i++){
            int li=scrollY+i; int yy=textTop+i*lineH;
            char ln[12]; i2s(li+1,ln);
            fx_text(&fxs,6,yy,ln,0x5C6675,bg);
            fx_fill(&fxs,40,textTop,1,textBot-textTop,0x2A303C);
            fx_text(&fxs,48,yy,lines[li],0xD7DEE9,bg);
            if(li==curL && modal==M_NONE){ int cx=48+curC*8; if(((sys_ticks()/30)%2)==0) fx_fill(&fxs,cx,yy,8,16,0xE0E6F0); }
        }
        fx_fill(&fxs,0,H-26,W,26,bar); fx_fill(&fxs,0,H-26,W,1,border);
        char pos[48]; pos[0]=0; scat(pos,"Ln "); char n1[12],n2[12]; i2s(curL+1,n1); i2s(curC+1,n2); scat(pos,n1); scat(pos,", Col "); scat(pos,n2);
        fx_text(&fxs,10,H-18,pos,0x97A3B6,bar); fx_text(&fxs,170,H-18,status,0x7AA2F7,bar);

        if(modal!=M_NONE){
            int mw=W-60, mh=H-100, mx0=30, my0=50;
            fx_fill(&fxs,mx0+4,my0+6,mw,mh,0x000000);
            fx_fill(&fxs,mx0,my0,mw,mh,0x242A36);
            fx_fill(&fxs,mx0,my0,mw,1,0x55607A); fx_fill(&fxs,mx0,my0+mh-1,mw,1,0x55607A);
            fx_fill(&fxs,mx0,my0,1,mh,0x55607A); fx_fill(&fxs,mx0+mw-1,my0,1,mh,0x55607A);
            fx_text(&fxs,mx0+12,my0+10, modal==M_OPEN?"Abrir arquivo":"Salvar como",0xE6EDF3,0x242A36);
            /* back / forward */
            int hovB=inr(mx,my,mx0+12,my0+34,44,30), hovF=inr(mx,my,mx0+62,my0+34,44,30);
            int canB=(bhpos>0) || !(browse_dir[0]=='/' && browse_dir[1]==0);
            int canF=(bhpos<bhcount-1);
            uint32_t bcB = canB?(hovB?0x5AA0E8:0x2E5A88):0x2A303C;
            uint32_t bcF = canF?(hovF?0x5AA0E8:0x2E5A88):0x2A303C;
            fx_fill(&fxs,mx0+12,my0+34,44,30,bcB); fx_fill(&fxs,mx0+62,my0+34,44,30,bcF);
            fx_fill(&fxs,mx0+12,my0+34,44,1,canB?0x8BC0FF:0x3A4452); fx_fill(&fxs,mx0+12,my0+63,44,1,canB?0x8BC0FF:0x3A4452);
            fx_fill(&fxs,mx0+12,my0+34,1,30,canB?0x8BC0FF:0x3A4452); fx_fill(&fxs,mx0+55,my0+34,1,30,canB?0x8BC0FF:0x3A4452);
            fx_fill(&fxs,mx0+62,my0+34,44,1,canF?0x8BC0FF:0x3A4452); fx_fill(&fxs,mx0+62,my0+63,44,1,canF?0x8BC0FF:0x3A4452);
            fx_fill(&fxs,mx0+62,my0+34,1,30,canF?0x8BC0FF:0x3A4452); fx_fill(&fxs,mx0+105,my0+34,1,30,canF?0x8BC0FF:0x3A4452);
            fx_text(&fxs,mx0+28,my0+41,"<",canB?0xFFFFFF:0x6A7482,bcB);
            fx_text(&fxs,mx0+78,my0+41,">",canF?0xFFFFFF:0x6A7482,bcF);
            fx_text(&fxs,mx0+116,my0+40,"Pasta:",0x97A3B6,0x242A36);
            fx_text(&fxs,mx0+172,my0+40,browse_dir,0x7DCFFF,0x242A36);

            int listY=my0+90, listH=mh-150, lH=22;
            int maxe=listH/lH; if(maxe<1) maxe=1;
            if(sel<bscroll) bscroll=sel;
            if(sel>=bscroll+maxe) bscroll=sel-maxe+1;
            int listW=mw-36;
            fx_fill(&fxs,mx0+12,listY,listW,listH,0x1A1F28);
            fx_fill(&fxs,mx0+12+listW,listY,12,listH,0x202633);
            /* scrollbar */
            if(entc>maxe){
                int sbH=listH-24;
                int thumbH=sbH*maxe/entc; if(thumbH<18) thumbH=18;
                int maxScroll=entc-maxe; if(maxScroll<1) maxScroll=1;
                int thumbY=listY+12 + (sbH-thumbH)*bscroll/maxScroll;
                fx_fill(&fxs,mx0+12+listW+2,listY+12,8,sbH,0x2A3140);
                fx_fill(&fxs,mx0+12+listW+2,thumbY,8,thumbH,0x6B7FA3);
                /* up/down arrows */
                fx_fill(&fxs,mx0+12+listW,listY,12,12,0x2D3442); fx_text(&fxs,mx0+12+listW+2,listY+1,"^",0xE6EDF3,0x2D3442);
                fx_fill(&fxs,mx0+12+listW,listY+listH-12,12,12,0x2D3442); fx_text(&fxs,mx0+12+listW+2,listY+listH-11,"v",0xE6EDF3,0x2D3442);
            }
            for(int i=0;i<maxe && bscroll+i<entc;i++){
                int ei=bscroll+i; int yy=listY+i*lH;
                int isSel=(ei==sel);
                uint32_t rowBg=isSel?0x2E5A88:0x1A1F28;
                if(isSel) fx_fill(&fxs,mx0+12,yy,listW,lH,rowBg);
                if(ents[ei].type==2) draw_folder_icon(mx0+18,yy+3); else draw_file_icon(mx0+18,yy+3);
                fx_text(&fxs,mx0+40,yy+3,ents[ei].name,isSel?0xFFFFFF:(ents[ei].type==2?0xF2CC66:0xD7DEE9),rowBg);
            }

            /* filename input */
            fx_text(&fxs,mx0+12,my0+mh-64,"Nome:",0x97A3B6,0x242A36);
            fx_fill(&fxs,mx0+60,my0+mh-68,mw-220,26,0x1A1C21);
            fx_text(&fxs,mx0+64,my0+mh-62,fname,0xD7DEE9,0x1A1C21);
            int cx=mx0+64+fcur*8; if(((sys_ticks()/30)%2)==0) fx_fill(&fxs,cx,my0+mh-62,8,16,0xE0E6F0);

            int hovC=inr(mx,my,mx0+mw-170,my0+mh-36,70,28);
            int hovO=inr(mx,my,mx0+mw-90,my0+mh-36,78,28);
            fx_fill(&fxs,mx0+mw-170,my0+mh-36,70,28,hovC?0x3A4252:0x2D3442); fx_text(&fxs,mx0+mw-154,my0+mh-28,"Cancelar",0xE6EDF3,hovC?0x3A4252:0x2D3442);
            fx_fill(&fxs,mx0+mw-90,my0+mh-36,78,28,hovO?0x4A90D9:0x2E5A88); fx_text(&fxs,mx0+mw-78,my0+mh-28,modal==M_OPEN?"Abrir":"Salvar",0xFFFFFF,hovO?0x4A90D9:0x2E5A88);
        }

        fx_present(&fxs);
        sys_sleep(33);
    }
}
