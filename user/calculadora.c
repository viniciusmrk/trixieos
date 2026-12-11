#include "sys.h"
#include "libirongfx.h"
static fx_surface_t fxs; /* IronGFX: superficie mapeada da janela */
static int slen(const char*s){int n=0;while(s[n])n++;return n;}
static void scpy(char*d,const char*s){while(*s)*d++=*s++;*d=0;}
static void scat(char*d,const char*s){while(*d)d++;while(*s)*d++=*s++;*d=0;}
static int seqs(const char*a,const char*b){while(*a&&*b){if(*a!=*b)return 0;a++;b++;}return *a==*b;}
static void i2s(int v,char*b){char t[16];int i=0,neg=0;if(v==0){b[0]='0';b[1]=0;return;}if(v<0){neg=1;v=-v;}while(v>0){t[i++]='0'+(v%10);v/=10;}int j=0;if(neg)b[j++]='-';while(i>0)b[j++]=t[--i];b[j]=0;}
static int s2i(const char*s){int sign=1,v=0;if(*s=='-'){sign=-1;s++;}while(*s>='0'&&*s<='9'){v=v*10+(*s-'0');s++;}return v*sign;}
static int inr(int mx,int my,int x,int y,int w,int h){return mx>=x&&mx<x+w&&my>=y&&my<y+h;}

static void draw_btn(int x,int y,int w,int h,const char*lbl,uint32_t bg,uint32_t fg,int hot){
    if(hot) bg = (bg==0x2D2F36)?0x3A3D45:(bg==0xFF9F0A?0xFFB340:0x50545E);
    fx_fill(&fxs,x+2,y+2,w-4,h-4,bg);
    fx_rect(&fxs,x+2,y+2,w-4,h-4,hot?0x7A7F88:0x454850);
    int tx=x+(w-slen(lbl)*8)/2;
    int ty=y+(h-16)/2;
    fx_text(&fxs,tx,ty,lbl,fg,bg);
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb); fx_check(&fxs);
    int W=(int)fb.w, H=(int)fb.h;
    char disp[32]="0"; int acc=0; char op=0; int newnum=1;
    const char *rows[5][4]={{"C","+/-","%","/"},{"7","8","9","*"},{ "4","5","6","-"},{"1","2","3","+"},{"0",".","=","="}};
    /* last row: 0 spans 2 cols, . , = spans 2? simpler: 5 rows x4 but handle 0 and = width */
    const char *R[5][4]={{"C","DEL","%","/"},{"7","8","9","*"},{ "4","5","6","-"},{"1","2","3","+"},{"0",".","=","+"}};
    /* fix layout: 5x4 standard */
    const char *G[5][4]={{"C","<-","%","/"},{"7","8","9","*"},{ "4","5","6","-"},{"1","2","3","+"},{"+/-","0",".","="}};
    /* snapshot do ultimo frame (pular redesenho ocioso) */
    char last_disp[32]=""; int last_acc=0, have_draw=0, last_newnum=-1, last_mx=0, last_my=0, last_W=0, last_H=0, last_hov=-99;
    char last_op=0;
    for(;;){
        sys_fb_info(&fb); fx_check(&fxs); W=(int)fb.w; H=(int)fb.h; /* refresh: 1a chamada pode vir antes do bind da janela */
        /* geometria + eventos ANTES de desenhar (permite pular o frame) */
        int pad=8;
        int cx=pad, cy=pad, cw=W-pad*2, ch=H-pad*2;
        if(cw<200) cw=W; if(ch<240) ch=H;
        if(cw>=W) cx=0; if(ch>=H) cy=0;
        int bw=(cw-32-12)/4, bh=(ch-120-20)/5;
        if(bh>64) bh=64;
        int bx0=cx+16, by0=cy+110;
        app_event_t ev; int mx=-1,my=-1,mb=0,mbtn=0,got=0,key=0;
        while(sys_get_event(&ev)){ got=1; if(ev.type==1) key=ev.key; mx=ev.mx; my=ev.my; mb=ev.mb; if(ev.type==2||ev.type==3) mbtn=ev.mb; }
        if(!got){ ev.type=0; sys_get_event(&ev); mx=ev.mx; my=ev.my; mb=ev.mb; }

        int clicked=-1, cr=-1,ccol=-1;
        for(int r=0;r<5;r++){
            for(int c=0;c<4;c++){
                int bx=bx0+c*(bw+4), by=by0+r*(bh+4);
                if(inr(mx,my,bx,by,bw,bh) && (mb&1)) { clicked=r*4+c; cr=r; ccol=c; }
            }
        }

        static int last_mb=0;
        int do_click = (clicked>=0 && (mb&1) && !(last_mb&1));
        char kch=0;
        if(key>0) kch=(char)key;
        if(kch==27){ sys_exit(); }
        /* keyboard mapping */
        const char *klabel=0;
        if(kch>='0'&&kch<='9'){ char tmp[2]={kch,0}; for(int r=0;r<5;r++) for(int c=0;c<4;c++) if(G[r][c][0]==kch&&G[r][c][1]==0) klabel=G[r][c]; }
        if(kch=='+') klabel="+";
        if(kch=='-') klabel="-";
        if(kch=='*') klabel="*";
        if(kch=='/') klabel="/";
        if(kch=='='||kch=='\n') klabel="=";
        if(kch=='.') klabel=".";
        if(kch=='c'||kch=='C') klabel="C";
        if(kch=='\b'||kch==127) klabel="<-";

        const char *lbl=0;
        if(do_click) lbl=G[cr][ccol];
        else if(klabel) lbl=klabel;

        if(lbl){
            if(lbl[0]>='0'&&lbl[0]<='9'&&lbl[1]==0){
                if(newnum){ disp[0]=lbl[0]; disp[1]=0; newnum=0; }
                else if(slen(disp)<15){ int l=slen(disp); disp[l]=lbl[0]; disp[l+1]=0; }
            } else if(seqs(lbl,".")){
                int has=0; for(int i=0;disp[i];i++) if(disp[i]=='.') has=1;
                if(!has){ if(newnum){scpy(disp,"0.");newnum=0;} else {int l=slen(disp); disp[l]='.'; disp[l+1]=0;} }
            } else if(seqs(lbl,"C")){
                scpy(disp,"0"); acc=0; op=0; newnum=1;
            } else if(seqs(lbl,"<-")){
                int l=slen(disp); if(l>1){ disp[l-1]=0; } else { disp[0]='0'; disp[1]=0; newnum=1; }
            } else if(seqs(lbl,"+/-")){
                if(disp[0]=='-'){ for(int i=0;disp[i];i++) disp[i]=disp[i+1]; }
                else if(!(disp[0]=='0'&&disp[1]==0)){ char t[32]; t[0]='-'; scpy(t+1,disp); scpy(disp,t); }
            } else if(seqs(lbl,"=")){
                int cur=s2i(disp); int res=cur;
                if(op=='+') res=acc+cur; else if(op=='-') res=acc-cur; else if(op=='*') res=acc*cur; else if(op=='/'){ res = cur==0?0:acc/cur; }
                i2s(res,disp); op=0; newnum=1;
            } else { /* operator */
                acc=s2i(disp); op=lbl[0]; newnum=1;
            }
        }

        /* hover por botao (nao por pixel): mx/my crus redesenhavam a
         * cada movimento do mouse mesmo sem trocar de botao */
        int hovbtn=-1;
        for(int r=0;r<5;r++) for(int c=0;c<4;c++){
            int bx=bx0+c*(bw+4), by=by0+r*(bh+4);
            if(inr(mx,my,bx,by,bw,bh)){ hovbtn=r*4+c; break; }
        }
        /* Nada mudou desde o ultimo frame? Pula desenho+present. */
        if(have_draw && seqs(disp,last_disp) && acc==last_acc && op==last_op &&
           newnum==last_newnum && hovbtn==last_hov && W==last_W && H==last_H){
            last_mb=mb; sys_sleep(33); continue;
        }

        fx_fill(&fxs,0,0,W,H,0x1C1E22);
        fx_fill(&fxs,cx,cy,cw,ch,0x23262C);
        fx_rect(&fxs,cx,cy,cw,ch,0x3A3F48);
        /* display */
        int dx=cx+16, dy=cy+20, dw=cw-32, dh=72;
        fx_fill(&fxs,dx,dy,dw,dh,0x15171B);
        fx_rect(&fxs,dx,dy,dw,dh,0x40454F);
        char opbuf[2]={op?op:0,0};
        if(op) fx_text(&fxs,dx+10,dy+8,opbuf,0xFF9F0A,0x15171B);
        int dlen=slen(disp);
        int tx=dx+dw-12-dlen*8; if(tx<dx+8) tx=dx+8;
        fx_text(&fxs,tx,dy+30,disp,0xF5F5F7,0x15171B);
        /* buttons */
        for(int r=0;r<5;r++){
            for(int c=0;c<4;c++){
                int bx=bx0+c*(bw+4), by=by0+r*(bh+4);
                const char *blbl=G[r][c];
                uint32_t bbg=0x2D2F36, bfg=0xF0F0F0;
                if((blbl[0]=='/'||blbl[0]=='*'||blbl[0]=='-'||blbl[0]=='+'||blbl[0]=='=') && !(blbl[0]=='+' && blbl[1]=='/' && blbl[2]=='-')){ bbg=0xFF9F0A; bfg=0x1A1A1A; }
                if(blbl[0]=='+'&&blbl[1]=='/'&&blbl[2]=='-'&&blbl[3]==0){ bbg=0xFF9F0A; bfg=0x1A1A1A; }
                if(seqs(blbl,"C")||seqs(blbl,"<-")||seqs(blbl,"%")){ bbg=0x4A4D55; bfg=0xFFFFFF; }
                int hot=inr(mx,my,bx,by,bw,bh);
                draw_btn(bx,by,bw,bh,blbl,bbg,bfg,hot);
            }
        }

        scpy(last_disp,disp); last_acc=acc; last_op=op; last_newnum=newnum;
        last_mx=mx; last_my=my; last_hov=hovbtn; last_W=W; last_H=H; have_draw=1;

        last_mb=mb;
        fx_present(&fxs);
        sys_sleep(33); /* teto ~30fps */
    }
}
