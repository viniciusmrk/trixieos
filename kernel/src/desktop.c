#include <kernel/desktop.h>
#include <kernel/gfx2d.h>
#include <kernel/keyboard.h>
#include <kernel/usb.h>
#include <kernel/timer.h>
#include <kernel/ps2mouse.h>
#include <kernel/app.h>
#include <kernel/vfs.h>
#include <kernel/port.h>
#include <kernel/serial.h>
#include <kernel/string.h>
#include <kernel/syscall.h>
#include <kernel/sched.h>
#include <kernel/pmm.h>
#include <kernel/heap.h>
#include <kernel/smp.h>

#define MAX_IW 4
enum { IW_ABOUT=1, IW_SETTINGS=2, IW_FILES=3, IW_MON=4 };
static char fm_path[128] = "/";
static int fm_sel = -1;
static int fm_scroll = 0;
static vfs_node_t fm_nodes[64];
static int fm_n = 0;
static int fm_dirty = 1;
static char fm_clip[192];
static int fm_clip_mode = 0; /* 0 none, 1 copy */
static char fm_hist[8][128];
static int fm_hist_n = 0;
static int fm_hist_pos = -1;
static int fm_hover = -1;
static void fm_push_hist(const char*path){
    if(fm_hist_pos < fm_hist_n-1) fm_hist_n = fm_hist_pos+1;
    if(fm_hist_n < 8){ int i=0; while(path[i]&&i<127){ fm_hist[fm_hist_n][i]=path[i]; i++; } fm_hist[fm_hist_n][i]=0; fm_hist_pos=fm_hist_n; fm_hist_n++; }
    else { for(int i=1;i<8;i++){ int j=0; while(fm_hist[i][j]&&j<127){ fm_hist[i-1][j]=fm_hist[i][j]; j++; } fm_hist[i-1][j]=0; } int i=0; while(path[i]&&i<127){ fm_hist[7][i]=path[i]; i++; } fm_hist[7][i]=0; fm_hist_pos=7; }
}
static void fm_go(const char*path){ int i=0; while(path[i]&&i<127){ fm_path[i]=path[i]; i++; } fm_path[i]=0; fm_sel=-1; fm_scroll=0; fm_dirty=1; fm_push_hist(fm_path); }
static void fm_refresh(void){
    fm_n = vfs_list(fm_path, fm_nodes, 64);
    if(fm_n < 0) fm_n = 0;
    fm_dirty = 0;
    if(fm_sel >= fm_n) fm_sel = -1;
}
static void fm_join(char *out,int outsz,const char*dir,const char*name){
    int p=0; out[0]=0;
    for(int i=0;dir[i] && p<outsz-1;i++) out[p++]=dir[i];
    if(p==0 || out[p-1]!='/') { if(p<outsz-1) out[p++]='/'; }
    for(int i=0;name[i] && p<outsz-1;i++) out[p++]=name[i];
    out[p]=0;
}
static int fm_copy_file(const char*src,const char*dst){
    static uint8_t tmp[64*1024];
    int r = vfs_read(src, tmp, sizeof(tmp));
    if(r < 0) return -1;
    if(vfs_create(dst) != 0) { /* may already exist */ }
    if(vfs_write(dst, tmp, (size_t)r) != 0) return -1;
    return 0;
}
typedef struct { int used,id; int x,y,w,h,rx,ry,rw,rh; int min,max; char title[48]; } iwin_t;
static iwin_t iws[MAX_IW];

static int clampi(int v,int a,int b){ return v<a?a:(v>b?b:v); }
static int inr(int mx,int my,int x,int y,int w,int h){ return mx>=x&&mx<x+w&&my>=y&&my<y+h; }
static void ext_content_to_winbuf(app_win_t *wn,int mx,int my,int *ox,int *oy){
    int lx=mx-wn->x, ly=my-wn->y;
    if(wn->wb && wn->w>0 && wn->h>0 && ((int)wn->wb->w!=wn->w || (int)wn->wb->h!=wn->h)){
        lx = lx * (int)wn->wb->w / wn->w;
        ly = ly * (int)wn->wb->h / wn->h;
    }
    if(lx<0) lx=0; if(ly<0) ly=0;
    if(wn->wb){ if(lx>=(int)wn->wb->w) lx=(int)wn->wb->w-1; if(ly>=(int)wn->wb->h) ly=(int)wn->wb->h-1; }
    *ox=lx; *oy=ly;
}

static void draw_fox_mascot(int cx, int cy, int s){
    /* Stylized fox mascot with soft shading */
    uint32_t O=0xF07828, D=0xCC5A18, L=0xFF9A52, W=0xFFF6EE, Bk=0x1E1E1E;
    /* glow */
    for(int r=18*s;r>10*s;r-=2) gfx2d_fill_circle_alpha(cx, cy+4*s, r, 0xFF8A30, (uint8_t)(8 + (18*s-r)/2));
    /* tail behind */
    for(int i=0;i<14*s;i++){
        int tw = 4*s - (i*i)/(55*s+1);
        if(tw<2*s) tw=2*s;
        int tx = cx + 8*s + (i*3)/4;
        int ty = cy + 10*s - (i*2)/5;
        uint32_t tc = (i > 10*s) ? W : ((i>7*s)?L:O);
        gfx2d_fill_circle(tx, ty, tw/2+1, tc);
    }
    /* body */
    gfx2d_fill_circle(cx, cy+10*s, 8*s, O);
    gfx2d_fill_circle(cx, cy+12*s, 5*s, W);
    /* head */
    gfx2d_fill_circle(cx, cy, 9*s, O);
    /* ears */
    for(int e=0;e<8*s;e++){
        int ew = (8*s-e)*3/4;
        gfx2d_fill_rect(cx-6*s-ew/2, cy-9*s-e, ew, 1, O);
        gfx2d_fill_rect(cx+6*s-ew/2, cy-9*s-e, ew, 1, O);
        int iw = ew*3/5;
        if(iw>0){ gfx2d_fill_rect(cx-6*s-iw/2, cy-9*s-e, iw, 1, 0xFFB088); gfx2d_fill_rect(cx+6*s-iw/2, cy-9*s-e, iw, 1, 0xFFB088); }
    }
    /* white muzzle */
    gfx2d_fill_circle(cx-3*s, cy+3*s, 4*s, W);
    gfx2d_fill_circle(cx+3*s, cy+3*s, 4*s, W);
    gfx2d_fill_circle(cx, cy+4*s, 3*s+1, W);
    /* eyes */
    gfx2d_fill_circle(cx-3*s, cy-s, 2*s, 0xFFFFFF);
    gfx2d_fill_circle(cx+3*s, cy-s, 2*s, 0xFFFFFF);
    gfx2d_fill_circle(cx-3*s+s/3, cy-s, s+s/3, Bk);
    gfx2d_fill_circle(cx+3*s+s/3, cy-s, s+s/3, Bk);
    gfx2d_put_pixel((uint32_t)(cx-3*s-s/3),(uint32_t)(cy-s-s/2),0xFFFFFF);
    gfx2d_put_pixel((uint32_t)(cx+3*s-s/3),(uint32_t)(cy-s-s/2),0xFFFFFF);
    /* nose */
    gfx2d_fill_circle(cx, cy+2*s, s+1, Bk);
    /* feet */
    gfx2d_fill_rect(cx-6*s, cy+17*s, 4*s, 2*s+1, D);
    gfx2d_fill_rect(cx+2*s, cy+17*s, 4*s, 2*s+1, D);
}

static void wallpaper(uint32_t sw,uint32_t sh){
    /* Procedural wallpaper: fast on real HW (no per-frame disk read).
     * Wallpaper file support (BMP) can be added with cached surface; PNG not supported by gfx2d. */
    gfx2d_fill_gradient_linear(0,0,sw,sh,0x0F1830,0x1A2E52,1);
    /* top glow (step 2 for perf) */
    uint32_t glow_h = sh/4;
    for(uint32_t y=0;y<glow_h;y+=2){
        uint8_t a=(uint8_t)(28 - y*28/(glow_h?glow_h:1));
        gfx2d_fill_rect_alpha(0,(int)y,(int)sw,2,0x5A8FFF,a);
    }
    /* subtle stars (static positions to avoid per-frame PRNG cost) */
    static const uint16_t stars[][2] = {
        {40,30},{120,80},{220,40},{340,120},{520,60},{760,90},{980,50},{1140,130},
        {180,160},{420,200},{640,150},{860,210},{1020,170},{60,260},{300,300},{500,260},
        {700,320},{900,280},{1100,340},{150,360},{260,100},{600,30},{800,180},{950,120}
    };
    for(int i=0;i<24;i++){
        uint32_t sx = stars[i][0] % (sw?sw:1);
        uint32_t sy = stars[i][1] % ((sh*2/3)?(sh*2/3):1);
        gfx2d_fill_rect_alpha((int)sx,(int)sy,2,2,0xFFFFFF,(uint8_t)(60 + (i*7)%90));
    }
    /* fox mascot */
    draw_fox_mascot((int)sw - 150, (int)sh/2 - 30, 3);
}

static void cursor(int x,int y){
    /* Windows 11-style arrow: black fill, white border, drop shadow */
    static const unsigned char cur[22][13] = {
        {2,0,0,0,0,0,0,0,0,0,0,0,0},
        {2,2,0,0,0,0,0,0,0,0,0,0,0},
        {2,1,2,0,0,0,0,0,0,0,0,0,0},
        {2,1,1,2,0,0,0,0,0,0,0,0,0},
        {2,1,1,1,2,0,0,0,0,0,0,0,0},
        {2,1,1,1,1,2,0,0,0,0,0,0,0},
        {2,1,1,1,1,1,2,0,0,0,0,0,0},
        {2,1,1,1,1,1,1,2,0,0,0,0,0},
        {2,1,1,1,1,1,1,1,2,0,0,0,0},
        {2,1,1,1,1,1,1,1,1,2,0,0,0},
        {2,1,1,1,1,1,1,1,1,1,2,0,0},
        {2,1,1,1,1,1,1,2,2,2,2,2,0},
        {2,1,1,1,2,1,1,2,0,0,0,0,0},
        {2,1,1,2,0,2,1,1,2,0,0,0,0},
        {2,1,2,0,0,2,1,1,2,0,0,0,0},
        {2,2,0,0,0,0,2,1,1,2,0,0,0},
        {2,0,0,0,0,0,2,1,1,2,0,0,0},
        {0,0,0,0,0,0,0,2,1,1,2,0,0},
        {0,0,0,0,0,0,0,2,1,1,2,0,0},
        {0,0,0,0,0,0,0,0,2,1,1,2,0},
        {0,0,0,0,0,0,0,0,2,1,1,2,0},
        {0,0,0,0,0,0,0,0,0,2,2,0,0},
    };
    /* soft shadow */
    for(int j=0;j<22;j++) for(int i=0;i<13;i++){
        unsigned char v=cur[j][i];
        if(v) gfx2d_fill_rect_alpha(x+i+1, y+j+1, 1, 1, 0x000000, 45);
    }
    for(int j=0;j<22;j++) for(int i=0;i<13;i++){
        unsigned char v=cur[j][i];
        if(v==2) gfx2d_put_pixel((uint32_t)(x+i),(uint32_t)(y+j),0x000000);
        else if(v==1) gfx2d_put_pixel((uint32_t)(x+i),(uint32_t)(y+j),0xFFFFFF);
    }
}
static void draw_chrome(int x,int y,int w,int h,const char *title,int focused){
    uint32_t tb=focused?0x2F323A:0x272A31;
    uint32_t bd=focused?0x6B7280:0x454B57;
    uint32_t bg=0x1B1E24;
    int r=12;
    /* body */
    gfx2d_fill_rounded_rect(x,y,w,h,r,bg);
    /* title bar (clip to top rounded area) */
    gfx2d_fill_rounded_rect(x+1,y+1,w-2,34,r-1,tb);
    gfx2d_fill_rect(x+1,y+20,w-2,14,tb); /* flatten bottom of title area */
    gfx2d_draw_rounded_rect(x,y,w,h,r,bd);
    gfx2d_fill_rect(x+1,y+33,w-2,1,focused?0x4A5260:0x3A404A);
    /* traffic lights (macOS style) with symbols */
    int by=y+17;
    gfx2d_fill_circle(x+20,by,7,0xFF5F57); /* close */
    gfx2d_fill_circle(x+42,by,7,0xFEBC2E); /* minimize */
    gfx2d_fill_circle(x+64,by,7,0x28C840); /* maximize */
    /* symbols (small, high contrast) */
    /* close: x */
    gfx2d_put_pixel((uint32_t)(x+18),(uint32_t)(by-2),0x7A1A14); gfx2d_put_pixel((uint32_t)(x+22),(uint32_t)(by-2),0x7A1A14);
    gfx2d_put_pixel((uint32_t)(x+19),(uint32_t)(by-1),0x7A1A14); gfx2d_put_pixel((uint32_t)(x+21),(uint32_t)(by-1),0x7A1A14);
    gfx2d_put_pixel((uint32_t)(x+20),(uint32_t)(by),  0x7A1A14);
    gfx2d_put_pixel((uint32_t)(x+19),(uint32_t)(by+1),0x7A1A14); gfx2d_put_pixel((uint32_t)(x+21),(uint32_t)(by+1),0x7A1A14);
    gfx2d_put_pixel((uint32_t)(x+18),(uint32_t)(by+2),0x7A1A14); gfx2d_put_pixel((uint32_t)(x+22),(uint32_t)(by+2),0x7A1A14);
    /* minimize: - */
    for(int i=-3;i<=3;i++) gfx2d_put_pixel((uint32_t)(x+42+i),(uint32_t)by,0x7A4A00);
    /* maximize: + */
    for(int i=-3;i<=3;i++) gfx2d_put_pixel((uint32_t)(x+64+i),(uint32_t)by,0x0F5A1A);
    for(int i=-3;i<=3;i++) gfx2d_put_pixel((uint32_t)(x+64),(uint32_t)(by+i),0x0F5A1A);

    int tx=x+(w-(int)strlen(title)*8)/2; if(tx<x+86) tx=x+86;
    gfx2d_draw_string((uint32_t)tx,(uint32_t)(y+9),title,focused?0xF3F4F6:0xB8BEC8,tb);
    /* resize grip */
    for(int i=0;i<3;i++) gfx2d_fill_rect(x+w-18+i*5,y+h-4,3,1,0x596170);
    for(int i=0;i<2;i++) gfx2d_fill_rect(x+w-13+i*5,y+h-8,3,1,0x596170);
    gfx2d_fill_rect(x+w-8,y+h-12,3,1,0x596170);
}

static iwin_t *iw_alloc(int id,const char *title,int x,int y,int w,int h){
    for(int i=0;i<MAX_IW;i++) if(!iws[i].used){ iwin_t *w0=&iws[i]; memset(w0,0,sizeof(*w0)); w0->used=1; w0->id=id; w0->x=x; w0->y=y; w0->w=w; w0->h=h; strncpy(w0->title,title,47); return w0; }
    return 0;
}
static iwin_t *iw_by_id(int id){ for(int i=0;i<MAX_IW;i++) if(iws[i].used && iws[i].id==id) return &iws[i]; return 0; }
static void iw_bring_top(int idx){
    iwin_t tmp=iws[idx]; for(int i=idx;i<MAX_IW-1;i++) iws[i]=iws[i+1]; iws[MAX_IW-1]=tmp;
}
static int iw_top_index(void){ for(int i=MAX_IW-1;i>=0;i--) if(iws[i].used && !iws[i].min) return i; return -1; }

static void fm_parent(char *p){
    int l=0; while(p[l]) l++; if(l<=1) return; if(p[l-1]=='/') p[--l]=0; while(l>0 && p[l-1]!='/') l--; if(l==0) l=1; p[l]=0;
}
static void draw_iw_content(iwin_t *w0){
    int cx=w0->x+1, cy=w0->y+34, cw=w0->w-2, ch=w0->h-35;
    gfx2d_fill_rect(cx,cy,cw,ch,0x1F2125);
    if(w0->id==IW_ABOUT){
        gfx2d_draw_string(cx+20,cy+24,"TrixieOS",0xFFFFFF,0x1F2125);
        gfx2d_draw_string(cx+20,cy+48,"Sistema operacional x86_64",0xC8C8C8,0x1F2125);
        gfx2d_draw_string(cx+20,cy+68,"UEFI | SMP | ext3 | gfx2d | GUI",0xA8A8A8,0x1F2125);
    } else if(w0->id==IW_SETTINGS){
        gfx2d_draw_string(cx+20,cy+24,"Configuracoes",0xFFFFFF,0x1F2125);
        gfx2d_draw_string(cx+20,cy+52,"Tema: Escuro (macOS-like)",0xC8C8C8,0x1F2125);
        gfx2d_draw_string(cx+20,cy+72,"Mouse: PS/2 + USB HID",0xC8C8C8,0x1F2125);
        gfx2d_draw_string(cx+20,cy+92,"Resolucao: framebuffer UEFI",0xC8C8C8,0x1F2125);
    } else if(w0->id==IW_FILES){
        if(fm_hist_n==0) fm_push_hist(fm_path);
        if(fm_dirty) fm_refresh();
        int mxw = 0; /* unused marker */ (void)mxw;
        /* toolbar */
        gfx2d_fill_rect(cx,cy,cw,46,0x1F232B);
        gfx2d_fill_rect(cx,cy+45,cw,1,0x353C48);
        /* nav buttons */
        int bx=cx+12, by=cy+9;
        gfx2d_fill_rounded_rect(bx,by,32,28,8,0x2B313B); gfx2d_draw_rounded_rect(bx,by,32,28,8,0x465061); gfx2d_draw_string(bx+11,by+7,"<",0xEDF2F8,0x2B313B);
        gfx2d_fill_rounded_rect(bx+38,by,32,28,8,0x2B313B); gfx2d_draw_rounded_rect(bx+38,by,32,28,8,0x465061); gfx2d_draw_string(bx+49,by+7,"^",0xEDF2F8,0x2B313B);
        gfx2d_fill_rounded_rect(bx+76,by,32,28,8,0x2B313B); gfx2d_draw_rounded_rect(bx+76,by,32,28,8,0x465061); gfx2d_draw_string(bx+87,by+7,"R",0xEDF2F8,0x2B313B);
        /* address bar */
        int ax=cx+126, aw=cw-138;
        gfx2d_fill_rounded_rect(ax,by,aw,28,8,0x151922); gfx2d_draw_rounded_rect(ax,by,aw,28,8,0x3D4655);
        gfx2d_draw_string(ax+12,by+7,fm_path,0xE6EBF2,0x151922);

        /* sidebar */
        int sideW = 190;
        int topY = cy+46;
        int bodyH = ch-46-26;
        gfx2d_fill_rect(cx,topY,sideW,bodyH,0x1A1F27);
        gfx2d_fill_rect(cx+sideW-1,topY,1,bodyH,0x333B47);
        gfx2d_draw_string(cx+16,topY+12,"Acesso rapido",0x8F9AAA,0x1A1F27);
        const char *sn[]={"Este PC","Sistema","Usuario","Desktop","Documentos","Downloads","Lixeira"};
        const char *sp[]={"/","/","/usuario","/usuario/Desktop","/usuario/Documentos","/usuario/Downloads","/usuario/trixie/.local/share/Trash"};
        for(int i=0;i<7;i++){
            int iy=topY+34+i*32;
            int active = (strcmp(fm_path, sp[i])==0) || (i==0 && fm_path[0]=='/' && fm_path[1]==0);
            uint32_t sbg = active?0x2A5FA8:0x1A1F27;
            if(active) gfx2d_fill_rounded_rect(cx+10,iy,sideW-20,26,8,sbg);
            if(i==0) { gfx2d_fill_rect(cx+20,iy+6,14,12,active?0xFFFFFF:0x8AB4F8); gfx2d_fill_rect(cx+20,iy+5,6,3,active?0xFFFFFF:0x8AB4F8); }
            else { gfx2d_fill_rect(cx+20,iy+7,16,11,active?0xFFFFFF:0x7DCFFF); gfx2d_fill_rect(cx+20,iy+5,8,3,active?0xFFFFFF:0x7DCFFF); }
            gfx2d_draw_string(cx+44,iy+6,sn[i],active?0xFFFFFF:0xDCE3EC,sbg);
        }

        /* content header */
        int listX = cx+sideW;
        int listW = cw-sideW;
        gfx2d_fill_rect(listX,topY,listW,28,0x171B22);
        gfx2d_fill_rect(listX,topY+27,listW,1,0x343B47);
        gfx2d_draw_string(listX+18,topY+7,"Nome",0x9AA6B5,0x171B22);
        gfx2d_draw_string(listX+listW-100,topY+7,"Tipo",0x9AA6B5,0x171B22);

        /* content */
        int y=topY+36;
        int rowH=30;
        int shown=0;
        int rowsMax=(bodyH-32)/rowH; if(rowsMax<1) rowsMax=1;
        for(int i=0;i<fm_n && y < topY+bodyH-6; i++){
            if(fm_nodes[i].name[0]=='.' && (fm_nodes[i].name[1]==0 || (fm_nodes[i].name[1]=='.'&&fm_nodes[i].name[2]==0))) continue;
            if(shown < fm_scroll){ shown++; continue; }
            uint32_t bg2=(fm_sel==i)?0x2A5FA8:((shown%2==0)?0x1C2028:0x191D24);
            if(fm_sel==i) gfx2d_fill_rounded_rect(listX+8,y-2,listW-16,rowH-2,6,bg2);
            else gfx2d_fill_rect(listX+8,y-2,listW-16,rowH-2,bg2);
            /* icon */
            int ix=listX+18, iy2=y+3;
            if(fm_nodes[i].type==2){
                gfx2d_fill_rect(ix,iy2+5,20,13,0x7DCFFF); gfx2d_fill_rect(ix,iy2+2,9,4,0x7DCFFF); gfx2d_draw_rect(ix,iy2+2,20,16,0x4C7692);
            } else {
                gfx2d_fill_rect(ix+3,iy2,14,18,0xEDF2F8); gfx2d_fill_rect(ix+12,iy2,5,5,0x20242C); gfx2d_draw_rect(ix+3,iy2,14,18,0x6A7280);
            }
            gfx2d_draw_string(listX+48,y+5, fm_nodes[i].name, (fm_sel==i)?0xFFFFFF:0xE8EDF3, bg2);
            gfx2d_draw_string(listX+listW-100,y+5, fm_nodes[i].type==2?"Pasta":"Arquivo", (fm_sel==i)?0xDCE8F5:0x9AA6B5, bg2);
            y+=rowH; shown++;
        }
        if(fm_n==0){
            gfx2d_draw_string(listX+20,topY+50,"Esta pasta esta vazia",0x7C8796,0x1B1F27);
        }
        /* footer */
        gfx2d_fill_rect(cx,cy+ch-24,cw,24,0x20242C);
        gfx2d_fill_rect(cx,cy+ch-24,cw,1,0x3A404A);
        char st[64]; st[0]=0;
        /* simple count */
        int count=0; for(int i=0;i<fm_n;i++){ if(fm_nodes[i].name[0]=='.') continue; count++; }
        /* itoa */
        char nb[16]; int ni=0; int v=count; if(v==0) nb[ni++]='0'; else { char tmp[16]; int ti=0; while(v>0&&ti<15){ tmp[ti++]='0'+(v%10); v/=10;} while(ti>0) nb[ni++]=tmp[--ti]; } nb[ni]=0;
        int si2=0; const char *pfx="Itens: "; while(pfx[si2]){ st[si2]=pfx[si2]; si2++; } for(int k=0;nb[k]&&si2<60;k++) st[si2++]=nb[k]; st[si2]=0;
        gfx2d_draw_string(cx+12,cy+ch-17,st,0xAAB4C2,0x20242C);
        gfx2d_draw_string(cx+120,cy+ch-17,"Clique direito: copiar/colar/excluir",0x7F8A9A,0x20242C);
    } else if(w0->id==IW_MON){
        gfx2d_draw_string(cx+16,cy+14,"Monitor do Sistema",0xFFFFFF,0x1F2125);
        /* uptime */
        uint32_t sec=(uint32_t)(timer_get_ticks()/100);
        uint32_t hh=(sec/3600)%24, mm=(sec/60)%60, ss=sec%60;
        char up[32]; up[0]='U';up[1]='p';up[2]='t';up[3]='i';up[4]='m';up[5]='e';up[6]=':';up[7]=' ';
        up[8]='0'+hh/10; up[9]='0'+hh%10; up[10]=':'; up[11]='0'+mm/10; up[12]='0'+mm%10; up[13]=':';
        up[14]='0'+ss/10; up[15]='0'+ss%10; up[16]=0;
        gfx2d_draw_string(cx+16,cy+40,up,0xDCE3EC,0x1F2125);

        /* memory */
        uint64_t total=pmm_total_memory(); uint64_t free=pmm_free_memory(); uint64_t used = total>free?total-free:0;
        uint32_t total_mb=(uint32_t)(total/(1024*1024));
        uint32_t used_mb=(uint32_t)(used/(1024*1024));
        uint32_t free_mb=(uint32_t)(free/(1024*1024));
        char mbuf[64]; int p=0; const char *ml="Memoria: "; while(*ml) mbuf[p++]=*ml++;
        /* used */
        char nb[16]; int ni=0; uint32_t v=used_mb; if(v==0) nb[ni++]='0'; else { char tmp[16]; int ti=0; while(v>0&&ti<15){ tmp[ti++]='0'+(v%10); v/=10;} while(ti>0) nb[ni++]=tmp[--ti]; } nb[ni]=0;
        for(int k=0;nb[k]&&p<60;k++) mbuf[p++]=nb[k];
        const char *ms=" MB / "; while(*ms) mbuf[p++]=*ms++;
        ni=0; v=total_mb; if(v==0) nb[ni++]='0'; else { char tmp[16]; int ti=0; while(v>0&&ti<15){ tmp[ti++]='0'+(v%10); v/=10;} while(ti>0) nb[ni++]=tmp[--ti]; } nb[ni]=0;
        for(int k=0;nb[k]&&p<60;k++) mbuf[p++]=nb[k];
        const char *ms2=" MB (livre "; while(*ms2) mbuf[p++]=*ms2++;
        ni=0; v=free_mb; if(v==0) nb[ni++]='0'; else { char tmp[16]; int ti=0; while(v>0&&ti<15){ tmp[ti++]='0'+(v%10); v/=10;} while(ti>0) nb[ni++]=tmp[--ti]; } nb[ni]=0;
        for(int k=0;nb[k]&&p<60;k++) mbuf[p++]=nb[k];
        const char *ms3=" MB)"; while(*ms3 && p<62) mbuf[p++]=*ms3++; mbuf[p]=0;
        gfx2d_draw_string(cx+16,cy+64,mbuf,0xDCE3EC,0x1F2125);
        /* bar */
        int bw=cw-32; if(bw<100) bw=100;
        gfx2d_fill_rect(cx+16,cy+82,bw,12,0x2A2E36);
        uint32_t pct = (total_mb>0)?(used_mb*100/total_mb):0;
        gfx2d_fill_rect(cx+16,cy+82,(int)(bw*pct/100),12,0x0A84FF);
        gfx2d_draw_rect(cx+16,cy+82,bw,12,0x4A5565);

        /* cpu per core (real-time via delta) */
        gfx2d_draw_string(cx+16,cy+108,"Uso por nucleo (tempo real, 1s):",0xFFFFFF,0x1F2125);
        int cpus = smp_cpu_online(); if(cpus<1) cpus=1; if(cpus>8) cpus=8;
        static uint64_t last_tt[8];
        static uint64_t last_id[8];
        static uint32_t last_usage[8];
        static uint32_t last_busy[8];
        static uint32_t last_total[8];
        static uint64_t last_sample_tick=0;
        uint64_t nowt = timer_get_ticks();
        int do_sample = (last_sample_tick==0 || (nowt - last_sample_tick) >= 100); /* 1s */
        for(int c=0;c<cpus;c++){
            uint64_t tt=0,id=0; sched_cpu_usage(c,&tt,&id);
            if(do_sample){
                uint64_t dtt = tt - last_tt[c];
                uint64_t did = id - last_id[c];
                if(did > dtt) did = dtt;
                uint64_t dbusy = dtt - did;
                last_total[c] = (uint32_t)dtt;
                last_busy[c] = (uint32_t)dbusy;
                if(dtt > 0) last_usage[c] = (uint32_t)((dbusy*100)/dtt);
                else last_usage[c] = 0;
                last_tt[c]=tt; last_id[c]=id;
            }
            uint32_t usage = last_usage[c]; if(usage>100) usage=100;
            char line[96]; int lp=0; const char *cp="CPU"; while(*cp) line[lp++]=*cp++;
            line[lp++]='0'+(c%10); line[lp++]=':'; line[lp++]=' ';
            char pn[8]; int pi2=0; uint32_t uv=usage; if(uv==0) pn[pi2++]='0'; else { char tmp[8]; int ti=0; while(uv>0&&ti<7){ tmp[ti++]='0'+(uv%10); uv/=10;} while(ti>0) pn[pi2++]=tmp[--ti]; } pn[pi2]=0;
            for(int k=0;pn[k];k++) line[lp++]=pn[k]; line[lp++]='%';
            line[lp++]=' '; line[lp++]='(';
            char bn[12]; int bi=0; uint32_t bv=last_busy[c]; if(bv==0) bn[bi++]='0'; else { char tmp[12]; int ti=0; while(bv>0&&ti<11){ tmp[ti++]='0'+(bv%10); bv/=10;} while(ti>0) bn[bi++]=tmp[--ti]; } bn[bi]=0;
            for(int k=0;bn[k];k++) line[lp++]=bn[k];
            line[lp++]='/';
            char dn[12]; int di2=0; uint32_t dv2=last_total[c]; if(dv2==0) dn[di2++]='0'; else { char tmp[12]; int ti=0; while(dv2>0&&ti<11){ tmp[ti++]='0'+(dv2%10); dv2/=10;} while(ti>0) dn[di2++]=tmp[--ti]; } dn[di2]=0;
            for(int k=0;dn[k];k++) line[lp++]=dn[k];
            line[lp++]=' '; line[lp++]='t'; line[lp++]='i'; line[lp++]='c'; line[lp++]='k'; line[lp++]='s'; line[lp++]=')'; line[lp]=0;
            gfx2d_draw_string(cx+16,cy+130+c*26,line,0xDCE3EC,0x1F2125);
            gfx2d_fill_rect(cx+280,cy+130+c*26,bw-280,12,0x2A2E36);
            gfx2d_fill_rect(cx+280,cy+130+c*26,(int)((bw-280)*usage/100),12,0x34C759);
            gfx2d_draw_rect(cx+280,cy+130+c*26,bw-280,12,0x4A5565);
        }
        if(do_sample) last_sample_tick = nowt;

        /* disk */
        int dy = cy+130+cpus*26+10;
        gfx2d_draw_string(cx+16,dy,"Disco: / (ext2/ext3) - uso detalhado indisponivel",0xAAB4C2,0x1F2125);
        gfx2d_draw_string(cx+16,dy+22,"(statfs nao implementado no VFS)",0x7F8A9A,0x1F2125);
    }
}

static void draw_topbar(uint32_t sw,uint32_t sec,int start_open){
    /* top bar (clean) */
    gfx2d_fill_rect_alpha(0,0,(int)sw,32,0x101216,220);
    gfx2d_fill_rect(0,31,(int)sw,1,0x2E3440);
    uint32_t sbg = start_open ? 0x0A84FF : 0;
    if(start_open) gfx2d_fill_rounded_rect(10,4,92,24,7,0x0A84FF);
    gfx2d_draw_string(20,8,"TrixieOS",0xF2F5F8,start_open?0x0A84FF:0x101216);
    /* clock */
    char clk[8]; uint32_t hh=(sec/3600)%24,mm=(sec/60)%60;
    clk[0]='0'+hh/10;clk[1]='0'+hh%10;clk[2]=':';clk[3]='0'+mm/10;clk[4]='0'+mm%10;clk[5]=0;
    gfx2d_fill_rounded_rect((int)sw-70,4,60,24,7,0x1A1E26);
    gfx2d_draw_string(sw-58,8,clk,0xECECEC,0x1A1E26);
}

static void draw_taskbar(uint32_t sw,uint32_t sh,int mx,int my){
    int tb_h=72, y=(int)sh-tb_h;
    /* dock: fixed "Arquivos" + apps */
    int ac=app_count(); if(ac>7) ac=7; int slots=ac+1; int iw=68, total=slots*iw, x=((int)sw-total)/2;
    int dw=total+28, dx=x-14, dy=y+8, dh=58;
    gfx2d_fill_rounded_rect_alpha(dx,dy,dw,dh,18,0x141821,225);
    gfx2d_draw_rounded_rect(dx,dy,dw,dh,18,0x3A4352);
    for(int s=0;s<slots;s++){
        int bx=x+s*iw, hov=inr(mx,my,bx,dy+2,iw-4,dh-6);
        if(hov) gfx2d_fill_rounded_rect_alpha(bx+2,dy+4,iw-8,dh-10,10,0xFFFFFF,30);
        int ix=bx+(iw-36)/2, iy=y+16;
        const char *name = (s==0)?"Arquivos":((app_get(s-1)?app_get(s-1)->name:""));
        const char *icon = (s==0)?"/system/icons/files.bmp":((app_get(s-1)?app_get(s-1)->icon:""));
        if(!icon[0] || gfx2d_draw_bmp_file_scaled(icon,ix,iy,36,36)!=0){
            static const uint32_t pal[8]={0x3A86FF,0x2ECC71,0xE74C3C,0xF39C12,0x9B59B6,0x1ABC9C,0xE67E22,0x3498DB};
            uint32_t col = pal[(uint32_t)s & 7];
            gfx2d_fill_rect(ix,iy,36,36,col);
            gfx2d_fill_rect(ix,iy,36,4,0xFFFFFF);
            gfx2d_draw_rect(ix,iy,36,36,0xFFFFFF);
            char in[2]; in[0]=name[0]?name[0]:'?'; in[1]=0;
            gfx2d_draw_string((uint32_t)(ix+14),(uint32_t)(iy+10),in,0xFFFFFF,col);
        }
        int running=0;
        if(s==0){
            /* Arquivos kernel window open? */
            for(int i=0;i<MAX_IW;i++) if(iws[i].used && iws[i].id==IW_FILES && !iws[i].min) { running=1; break; }
            if(!running){ /* also count minimized as running dot */
                for(int i=0;i<MAX_IW;i++) if(iws[i].used && iws[i].id==IW_FILES) { running=1; break; }
            }
        } else {
            const app_info_t *a=app_get(s-1);
            if(a){ int wc=syscall_win_count(); for(int wi=0;wi<wc;wi++){ app_win_t *wn=syscall_win_at(wi); if(wn && strncmp(wn->title,a->name,47)==0){ running=1; break; } } }
        }
        if(running) gfx2d_fill_circle(bx+iw/2-2,dy+dh-6,2,0xE5E9F0);
    }
}

static int taskbar_app_hit(uint32_t sw,uint32_t sh,int mx,int my){
    int tb_h=72, y=(int)sh-tb_h; int ac=app_count(); if(ac>7) ac=7; int slots=ac+1; int iw=68,total=slots*iw,x=((int)sw-total)/2;
    int dw=total+28, dx=x-14, dy=y+8, dh=58;
    if(!inr(mx,my,dx,dy,dw,dh)) return -1;
    for(int s=0;s<slots;s++){ int bx=x+s*iw; if(inr(mx,my,bx,dy+2,iw-4,dh-6)) return s; } return -1;
}
static int taskbar_win_hit(uint32_t sw,uint32_t sh,int mx,int my,int *out_kind,int *out_idx){
    (void)sw;(void)sh;(void)mx;(void)my;(void)out_kind;(void)out_idx;
    return 0;
}

static void draw_start(int mx,int my,int *map,int n,int n_total){
    int w=300, ih=38, h=56+n_total*ih+12, x=8, y=38;
    gfx2d_fill_rect_alpha(x+6,y+8,w,h,0x000000,60);
    gfx2d_fill_rect(x,y,w,h,0x24262B); gfx2d_draw_rect(x,y,w,h,0x555860);
    gfx2d_draw_string(x+16,y+14,"Aplicativos",0xF5F5F5,0x24262B);
    for(int i=0;i<n_total;i++){
        const char *name = "";
        if(i<n) name = app_get(map[i])?app_get(map[i])->name:"";
        else if(i==n) name="Arquivos";
        else if(i==n+1) name="Monitor do Sistema";
        else if(i==n+2) name="Configuracoes";
        else if(i==n+3) name="Sobre o TrixieOS";
        else if(i==n+4) name="Reiniciar";
        else if(i==n+5) name="Desligar";
        int iy=y+46+i*ih; int hov=inr(mx,my,x+8,iy,w-16,ih-4);
        uint32_t bg=hov?0x0A84FF:0x24262B, fg=hov?0xFFFFFF:0xE6E6E6; if(hov) gfx2d_fill_rect(x+8,iy,w-16,ih-4,bg);
        gfx2d_draw_string(x+16,iy+10,name,fg,bg);
    }
}
static int start_hit(int mx,int my,int n){ int w=300,ih=38,h=56+n*ih+12,x=8,y=38; if(!inr(mx,my,x,y,w,h)) return -2; int idx=(my-(y+46))/ih; if(idx>=0&&idx<n) return idx; return -1; }

static int str_contains(const char *s,const char *sub){ if(!s||!sub||!*sub) return 0; for(int i=0;s[i];i++){ int j=0; while(sub[j] && s[i+j]==sub[j]) j++; if(!sub[j]) return 1; } return 0; }

static void open_internal(int id,const char *title,uint32_t sw,uint32_t sh);

static void launch_external(const app_info_t *a,uint32_t sw,uint32_t sh){
    if(!a) return;
    if(a->exec[0]!='/') return;
    if(syscall_win_count() >= 6) return; /* avoid memory pressure/crash with too many apps */
    /* pump input before any slow disk work so the mouse doesn't freeze */
    usb_poll();
    int ww=clampi((int)sw-200,420,760), wh=clampi((int)sh-220,300,520);
    if(str_contains(a->name,"Calculadora") || str_contains(a->exec,"calculadora")){ ww=340; wh=480; }
    int wx=((int)sw-ww)/2, wy=52;
    int cx=wx+1, cy=wy+34, cw=ww-2, ch=wh-35;
    gfx2d_winbuf_t *wb=gfx2d_winbuf_create((uint32_t)cw,(uint32_t)ch); if(!wb) return;
    syscall_win_register(-1,cx,cy,cw,ch,wx,wy,ww,wh,a->name,wb);
    if(app_ensure_installed(a->id)!=0){ syscall_win_attach_pending(-1); syscall_win_unregister(-1); gfx2d_winbuf_destroy(wb); return; }
    usb_poll();   /* pump input after extraction, before proc_exec */
    if(proc_exec(a->exec,0)!=0){ syscall_win_attach_pending(-1); syscall_win_unregister(-1); gfx2d_winbuf_destroy(wb); return; }
    int tid=proc_last_task_id(); syscall_win_attach_pending(tid); syscall_win_set_focus(tid);
}

static void open_internal(int id,const char *title,uint32_t sw,uint32_t sh){
    iwin_t *w0=iw_by_id(id);
    if(!w0){
        int ww=420,wh=260,wx=((int)sw-ww)/2,wy=80;
        if(id==IW_FILES){ ww=clampi((int)sw-120,680,980); wh=clampi((int)sh-140,420,620); wx=((int)sw-ww)/2; wy=56; }
        else if(id==IW_MON){ ww=520; wh=320; wx=((int)sw-ww)/2; wy=70; }
        w0=iw_alloc(id,title,wx,wy,ww,wh);
    }
    if(!w0) return; w0->min=0; for(int i=0;i<MAX_IW;i++) if(&iws[i]==w0) iw_bring_top(i);
    syscall_win_set_focus(0);
}

static void draw_external_windows(void){
    int n=syscall_win_count();
    for(int i=0;i<n;i++){ app_win_t *wn=syscall_win_at(i); if(!wn||wn->minimized) continue;
        int focused=(wn->tid==syscall_win_focused_tid());
        draw_chrome(wn->wx,wn->wy,wn->ww,wn->wh,wn->title[0]?wn->title:"App",focused);
        if(wn->wb){
            if((int)wn->wb->w==wn->w && (int)wn->wb->h==wn->h) gfx2d_winbuf_blit(wn->wb,wn->x,wn->y);
            else gfx2d_winbuf_blit_scaled(wn->wb,wn->x,wn->y,wn->w,wn->h);
        } else gfx2d_fill_rect(wn->x,wn->y,wn->w,wn->h,0x1F2125);
    }
}
static void draw_internal_windows(void){
    int top=iw_top_index();
    for(int i=0;i<MAX_IW;i++){ iwin_t *w0=&iws[i]; if(!w0->used||w0->min) continue; draw_chrome(w0->x,w0->y,w0->w,w0->h,w0->title,i==top && syscall_win_focused_tid()==0); draw_iw_content(w0); }
}

static void cleanup_dead(void){
    int n=syscall_win_count();
    for(int i=n-1;i>=0;i--){ app_win_t *wn=syscall_win_at(i); if(!wn) continue; if(!sched_task_alive(wn->tid)){ gfx2d_winbuf_t *wb=wn->wb; syscall_win_unregister(wn->tid); if(wb) gfx2d_winbuf_destroy(wb); } }
}

static void draw_ctx_menu(int x,int y,const char *items[],int n,int mx,int my){
    int w=180, ih=30, h=n*ih+8;
    gfx2d_fill_rect(x,y,w,h,0x2A2E36);
    gfx2d_draw_rect(x,y,w,h,0x555B66);
    for(int i=0;i<n;i++){
        int iy=y+4+i*ih;
        int hov=inr(mx,my,x+4,iy,w-8,ih);
        if(hov) gfx2d_fill_rect(x+4,iy,w-8,ih,0x0A84FF);
        gfx2d_draw_string((uint32_t)(x+14),(uint32_t)(iy+7),items[i],hov?0xFFFFFF:0xE6EAF0,hov?0x0A84FF:0x2A2E36);
    }
}
static int ctx_hit(int x,int y,int n,int mx,int my){
    int w=180, ih=30, h=n*ih+8;
    if(!inr(mx,my,x,y,w,h)) return -2;
    int idx=(my-(y+4))/ih; if(idx>=0&&idx<n) return idx; return -1;
}

/* --- Desktop icons (integrado a /usuario/trixie/desktop/) --- */
typedef struct { char name[64]; uint8_t type; uint32_t size; } dicon_t;
static dicon_t dicons[64];
static int dicons_n = 0;
static int dicon_sel = -1;
static int dicon_last_click = -1;
static uint64_t dicon_last_tick = 0;

static const char* desktop_dir_path(void){
    vfs_stat_t st;
    if(vfs_stat("/usuario/trixie/desktop", &st)==0 && st.type==2) return "/usuario/trixie/desktop";
    if(vfs_stat("/usuario/Desktop", &st)==0 && st.type==2) return "/usuario/Desktop";
    return "/usuario/trixie/desktop";
}
static void desktop_icons_refresh(void){
    dicons_n = 0;
    const char *p = desktop_dir_path();
    vfs_node_t nodes[64];
    int n = vfs_list(p, nodes, 64);
    if(n < 0) n = 0;
    for(int i=0;i<n && dicons_n<64;i++){
        const char *nm = nodes[i].name;
        if(!nm || !nm[0]) continue;
        if(nm[0]=='.' && (nm[1]==0 || (nm[1]=='.' && nm[2]==0))) continue;
        /* skip wallpaper file from icons */
        /* (still allowed to exist, but it's not an app icon) */
        int j=0; for(; nm[j] && j<63; j++) dicons[dicons_n].name[j]=nm[j]; dicons[dicons_n].name[j]=0;
        dicons[dicons_n].type = nodes[i].type;
        dicons[dicons_n].size = nodes[i].size;
        dicons_n++;
    }
    if(dicon_sel >= dicons_n) dicon_sel = -1;
}
static void dicon_rect(int idx, int *x,int *y,int *w,int *h){
    int col = idx / 6;
    int row = idx % 6;
    *x = 18 + col*96;
    *y = 52 + row*92;
    *w = 84; *h = 84;
}
static int dicon_hit(int mx,int my){
    for(int i=0;i<dicons_n;i++){ int x,y,w,h; dicon_rect(i,&x,&y,&w,&h); if(inr(mx,my,x,y,w,h)) return i; }
    return -1;
}
static void draw_desktop_icons(int mx,int my){
    for(int i=0;i<dicons_n;i++){
        int x,y,w,h; dicon_rect(i,&x,&y,&w,&h);
        int sel = (i==dicon_sel);
        int hov = inr(mx,my,x,y,w,h);
        if(sel) gfx2d_fill_rect_alpha(x, y, w, h, 0x0A84FF, 70);
        else if(hov) gfx2d_fill_rect_alpha(x, y, w, h, 0xFFFFFF, 18);
        /* icon */
        int ix=x + (w-40)/2;
        int iy=y+8;
        if(dicons[i].type==2){
            /* folder */
            gfx2d_fill_rect(ix+2, iy+10, 36, 24, 0x7DCFFF);
            gfx2d_fill_rect(ix+2, iy+6, 16, 6, 0x7DCFFF);
            gfx2d_draw_rect(ix+2, iy+6, 36, 28, 0x3A6078);
        } else {
            /* file */
            gfx2d_fill_rect(ix+6, iy+2, 24, 32, 0xE6EBF2);
            gfx2d_fill_rect(ix+24, iy+2, 6, 6, 0x20242C);
            gfx2d_draw_rect(ix+6, iy+2, 24, 32, 0x6A7280);
        }
        /* label (centered, trimmed) */
        char label[16]; int li=0; for(; dicons[i].name[li] && li<12; li++) label[li]=dicons[i].name[li]; label[li]=0;
        if(dicons[i].name[li]){ label[12]='.'; label[13]='.'; label[14]=0; }
        int tw = 0; while(label[tw]) tw++; tw*=8;
        int tx = x + (w-tw)/2; if(tx < x+2) tx=x+2;
        gfx2d_draw_string((uint32_t)tx,(uint32_t)(y+56),label,0xF2F5F8,0x000000);
    }
}
static void launch_path(const char *path, const char *title, uint32_t sw, uint32_t sh){
    if(!path || !path[0]) return;
    if(syscall_win_count() >= 6) return;
    usb_poll();
    int ww=clampi((int)sw-200,420,760), wh=clampi((int)sh-220,300,520);
    if(str_contains(title,"Calculadora") || str_contains(path,"calculadora")){ ww=340; wh=480; }
    int wx=((int)sw-ww)/2, wy=52;
    int cx=wx+1, cy=wy+34, cw=ww-2, ch=wh-35;
    gfx2d_winbuf_t *wb=gfx2d_winbuf_create((uint32_t)cw,(uint32_t)ch); if(!wb) return;
    syscall_win_register(-1,cx,cy,cw,ch,wx,wy,ww,wh,title,wb);
    usb_poll();
    if(proc_exec(path,0)!=0){ syscall_win_attach_pending(-1); syscall_win_unregister(-1); gfx2d_winbuf_destroy(wb); return; }
    int tid=proc_last_task_id(); syscall_win_attach_pending(tid); syscall_win_set_focus(tid);
}

static void desktop_icon_open(int idx, uint32_t sw, uint32_t sh){
    if(idx<0 || idx>=dicons_n) return;
    const char *base = desktop_dir_path();
    char full[192]; full[0]=0;
    int p=0; for(int i=0;base[i]&&p<180;i++) full[p++]=base[i];
    if(p==0||full[p-1]!='/') full[p++]='/';
    for(int i=0;dicons[idx].name[i]&&p<190;i++) full[p++]=dicons[idx].name[i];
    full[p]=0;
    if(dicons[idx].type==2){
        /* abrir pasta no gerenciador integrado ao kernel */
        int i2=0; while(full[i2] && i2<127){ fm_path[i2]=full[i2]; i2++; } fm_path[i2]=0;
        fm_sel=-1; fm_scroll=0; fm_dirty=1;
        open_internal(IW_FILES,"Arquivos",sw,sh);
    } else {
        launch_path(full, dicons[idx].name, sw, sh);
    }
}
static void desktop_icon_delete(int idx){
    if(idx<0 || idx>=dicons_n) return;
    const char *base = desktop_dir_path();
    char full[192]; int p=0; for(int i=0;base[i]&&p<180;i++) full[p++]=base[i]; if(p==0||full[p-1]!='/') full[p++]='/';
    for(int i=0;dicons[idx].name[i]&&p<190;i++) full[p++]=dicons[idx].name[i];
    full[p]=0;
    /* move to trash if possible */
    vfs_mkdir("/usuario"); vfs_mkdir("/usuario/trixie"); vfs_mkdir("/usuario/trixie/.local");
    vfs_mkdir("/usuario/trixie/.local/share"); vfs_mkdir("/usuario/trixie/.local/share/Trash");
    char trash[256]; int t=0; const char *tp="/usuario/trixie/.local/share/Trash/"; while(tp[t]){ trash[t]=tp[t]; t++; }
    for(int i=0;dicons[idx].name[i]&&t<250;i++) trash[t++]=dicons[idx].name[i];
    trash[t]=0;
    if(vfs_rename(full, trash)!=0) vfs_unlink(full);
    desktop_icons_refresh();
}


void desktop_run(void){
    /* Desktop wallpaper: vertical gradient instead of flat colour. */
    uint32_t sw=gfx2d_width(), sh=gfx2d_height();
    gfx2d_fill_gradient_linear(0, 0, sw, sh, 0x001A2340, 0x000A0F1A, 1);
    gfx2d_present();
    int mx=(int)sw/2,my=(int)sh/2,pmx=mx,pmy=my,btn=0,pbtn=0;
    int start_open=0, drag_ext=0, drag_ix=-1, resize_ext=0, resize_ix=-1, drag_dx=0, drag_dy=0;
    int resize_ow=0, resize_oh=0, resize_smx=0, resize_smy=0;
    int last_dock_click=-1; uint64_t last_dock_tick=0;
    int ctx_open=0, ctx_x=0, ctx_y=0, ctx_app=-1; /* ctx_app>=0 dock app, -2 desktop, -3 desktop icon */
    int ctx_icon=-1;
    desktop_icons_refresh();
    uint64_t next_icon_refresh = timer_get_ticks() + 200;
    uint64_t last=timer_get_ticks();
    for(;;){


        while(1){ int k=keyboard_try_getchar(); if(k==-1) break;
            if(k==27 && start_open){ start_open=0; continue; }
            int ft=syscall_win_focused_tid();
            if(ft>0){ app_win_t *fw=syscall_win_get(ft); int lx=0,ly=0; if(fw) ext_content_to_winbuf(fw,mx,my,&lx,&ly); syscall_win_push_event(ft,1,k,lx,ly,btn); }
        }
        usb_poll();
        usb_auto_detect();
        if (vfs_auto_retry()) app_scan();
        int nmx=mx,nmy=my,nbtn=btn;
        if(usb_mouse_ready()){ nmx=usb_mouse_x(); nmy=usb_mouse_y(); nbtn=usb_mouse_btn(); }
        else if(ps2mouse_ready()){ nmx=ps2mouse_x(); nmy=ps2mouse_y(); nbtn=ps2mouse_btn(); }
        mx=clampi(nmx,0,(int)sw-1); my=clampi(nmy,0,(int)sh-1); btn=nbtn;
        int click=(btn&1)&&!(pbtn&1), rclick=(btn&2)&&!(pbtn&2), release=!(btn&1)&&(pbtn&1);

        if((uint64_t)timer_get_ticks() >= next_icon_refresh){ desktop_icons_refresh(); next_icon_refresh = timer_get_ticks() + 200; }

        if(rclick){
            ctx_open=0; start_open=0; ctx_icon=-1;
            int ai=taskbar_app_hit(sw,sh,mx,my);
            if(ai==0){
                /* Arquivos kernel */
                ctx_open=1; ctx_x=mx; ctx_y=my-90; if(ctx_y<40) ctx_y=40; ctx_app=-5;
            } else if(ai>0){ ctx_open=1; ctx_x=mx; ctx_y=my-90; if(ctx_y<40) ctx_y=40; ctx_app=ai-1; /* app index */ }
            else {
                int on_win=0; int wc=syscall_win_count();
                for(int wi=wc-1;wi>=0;wi--){ app_win_t *wn=syscall_win_at(wi); if(!wn||wn->minimized) continue; if(inr(mx,my,wn->wx,wn->wy,wn->ww,wn->wh)){ on_win=1; break; } }
                int on_iw=0;
                if(!on_win){ for(int i=MAX_IW-1;i>=0;i--){ iwin_t *w0=&iws[i]; if(w0->used&&!w0->min && inr(mx,my,w0->x,w0->y,w0->w,w0->h)){
                    on_iw=1;
                    if(w0->id==IW_FILES && inr(mx,my,w0->x+1,w0->y+34,w0->w-2,w0->h-35)){
                        /* select row under cursor */
                        if(fm_dirty) fm_refresh();
                        int cx=w0->x+1, cy=w0->y+34, cw2=w0->w-2, ch2=w0->h-35;
                        int sideW=190, topY=cy+46, bodyH=ch2-46-26;
                        int listX=cx+sideW, listW=cw2-sideW;
                        fm_sel = -1;
                        if(inr(mx,my,listX,topY+28,listW,bodyH-28)){
                            int row=(my-(topY+36))/30;
                            int shown=0,vis=0;
                            for(int ni=0;ni<fm_n;ni++){
                                if(fm_nodes[ni].name[0]=='.' && (fm_nodes[ni].name[1]==0 || (fm_nodes[ni].name[1]=='.'&&fm_nodes[ni].name[2]==0))) continue;
                                if(shown < fm_scroll){ shown++; continue; }
                                if(vis==row){ fm_sel=ni; break; }
                                vis++; shown++;
                            }
                        }
                        ctx_open=1; ctx_x=mx; ctx_y=my; ctx_app=-4;
                    }
                    break; } } }
                int di = dicon_hit(mx,my);
                if(!on_win && !on_iw && di>=0){ dicon_sel=di; ctx_open=1; ctx_x=mx; ctx_y=my; ctx_app=-3; ctx_icon=di; }
                else if(!on_win && !on_iw && !inr(mx,my,0,(int)sh-72,(int)sw,72) && !inr(mx,my,0,0,(int)sw,34)) { ctx_open=1; ctx_x=mx; ctx_y=my; ctx_app=-2; }
            }
        }

        if(click){
            /* context menu click */
            if(ctx_open){
                int nitems = (ctx_app>=0)?2:((ctx_app==-5)?2:((ctx_app==-4)?5:((ctx_app==-3)?4:3)));
                int ci = ctx_hit(ctx_x,ctx_y,nitems,mx,my);
                if(ctx_app>=0){
                    const app_info_t *a=app_get(ctx_app);
                    if(ci==0 && a){ launch_external(a,sw,sh); }
                    else if(ci==1 && a){
                        int wc2=syscall_win_count();
                        for(int wi2=0;wi2<wc2;wi2++){ app_win_t *wn2=syscall_win_at(wi2); if(!wn2) continue; if(strncmp(wn2->title,a->name,47)==0){ sched_kill(wn2->tid); break; } }
                    }
                } else if(ctx_app==-5){
                    if(ci==0){ fm_go("/"); open_internal(IW_FILES,"Arquivos",sw,sh); }
                    else if(ci==1){ iwin_t *fw=iw_by_id(IW_FILES); if(fw) fw->used=0; }
                } else if(ctx_app==-4){
                    /* menu do Arquivos (kernel) */
                    if(ci==0 && fm_sel>=0 && fm_sel<fm_n){
                        if(fm_nodes[fm_sel].type==2){
                            char np[128]; fm_join(np,sizeof(np),fm_path,fm_nodes[fm_sel].name);
                            int p3=0; while(np[p3] && p3<127){ fm_path[p3]=np[p3]; p3++; } fm_path[p3]=0;
                            fm_sel=-1; fm_scroll=0; fm_dirty=1;
                        } else {
                            char fp[192]; fm_join(fp,sizeof(fp),fm_path,fm_nodes[fm_sel].name);
                            launch_path(fp, fm_nodes[fm_sel].name, sw, sh);
                        }
                    } else if(ci==1 && fm_sel>=0 && fm_sel<fm_n){
                        fm_join(fm_clip,sizeof(fm_clip),fm_path,fm_nodes[fm_sel].name); fm_clip_mode=1;
                    } else if(ci==2){
                        if(fm_clip_mode==1 && fm_clip[0]){
                            /* basename */
                            const char *bn=fm_clip; for(int bi=0;fm_clip[bi];bi++) if(fm_clip[bi]=='/') bn=fm_clip+bi+1;
                            char dst[192]; fm_join(dst,sizeof(dst),fm_path,bn);
                            fm_copy_file(fm_clip,dst); fm_dirty=1;
                        }
                    } else if(ci==3 && fm_sel>=0 && fm_sel<fm_n){
                        char fp[192]; fm_join(fp,sizeof(fp),fm_path,fm_nodes[fm_sel].name);
                        vfs_unlink(fp); fm_dirty=1; fm_sel=-1;
                    } else if(ci==4){ fm_dirty=1; }
                } else if(ctx_app==-3){
                    if(ci==0 && ctx_icon>=0) desktop_icon_open(ctx_icon,sw,sh);
                    else if(ci==1 && ctx_icon>=0) {
                        /* copiar arquivo do desktop */
                        const char *base=desktop_dir_path(); char full[192]; fm_join(full,sizeof(full),base,dicons[ctx_icon].name);
                        int p3=0; while(full[p3] && p3<191){ fm_clip[p3]=full[p3]; p3++; } fm_clip[p3]=0; fm_clip_mode=1;
                    }
                    else if(ci==2 && ctx_icon>=0) { desktop_icon_delete(ctx_icon); dicon_sel=-1; }
                    else if(ci==3 && ctx_icon>=0) { open_internal(IW_ABOUT,"Sobre o TrixieOS",sw,sh); }
                } else if(ctx_app==-2){
                    if(ci==0) desktop_icons_refresh();
                    else if(ci==1) open_internal(IW_SETTINGS,"Configuracoes",sw,sh);
                    else if(ci==2) open_internal(IW_ABOUT,"Sobre o TrixieOS",sw,sh);
                }
                ctx_open=0; ctx_icon=-1;
            }
            else if(inr(mx,my,8,5,120,24)) start_open=!start_open;
            else if(start_open){
                int map[16], n=0, ac=app_count(); for(int i=0;i<ac&&n<14;i++){ const app_info_t *a=app_get(i); if(a&&a->exec[0]=='/') map[n++]=i; }
                int extra_base=n; int n_total=n+6; /* Files, Monitor, Settings, About, Reboot, Shutdown */
                int si=start_hit(mx,my,n_total);
                if(si>=0 && si<n){ launch_external(app_get(map[si]),sw,sh); start_open=0; }
                else if(si==extra_base){ open_internal(IW_FILES,"Arquivos",sw,sh); start_open=0; }
                else if(si==extra_base+1){ open_internal(IW_MON,"Monitor do Sistema",sw,sh); start_open=0; }
                else if(si==extra_base+2){ open_internal(IW_SETTINGS,"Configuracoes",sw,sh); start_open=0; }
                else if(si==extra_base+3){ open_internal(IW_ABOUT,"Sobre o TrixieOS",sw,sh); start_open=0; }
                else if(si==extra_base+4){ outb(0x64,0xFE); for(;;) __asm__ volatile("hlt"); }
                else if(si==extra_base+5){ outw(0x604,0x2000); outw(0xB004,0x2000); for(;;) __asm__ volatile("hlt"); }
                else if(si==-2) start_open=0;
            } else {
                int ai=taskbar_app_hit(sw,sh,mx,my);
                if(ai==0){
                    /* Arquivos kernel */
                    iwin_t *fw=iw_by_id(IW_FILES);
                    if(fw){ fw->min=0; for(int ii=0;ii<MAX_IW;ii++) if(&iws[ii]==fw) iw_bring_top(ii); syscall_win_set_focus(0); }
                    else { fm_go("/"); open_internal(IW_FILES,"Arquivos",sw,sh); }
                } else if(ai>0){ int appi=ai-1; const app_info_t *a=app_get(appi); if(a){
                    uint64_t now=timer_get_ticks();
                    int dbl = (appi==last_dock_click && (now-last_dock_tick) < 50);
                    last_dock_click=appi; last_dock_tick=now;
                    int found=0; int wc2=syscall_win_count();
                    for(int wi2=0;wi2<wc2;wi2++){ app_win_t *wn2=syscall_win_at(wi2); if(!wn2) continue; if(strncmp(wn2->title,a->name,47)==0){ wn2->minimized=0; syscall_win_set_focus(wn2->tid); syscall_win_bring_to_front(wn2->tid); found=1; break; } }
                    if(!found){ launch_external(a,sw,sh); last_dock_click=-1; }
                    (void)dbl;
                }}
                else {
                    int kind=0, idx=0; if(taskbar_win_hit(sw,sh,mx,my,&kind,&idx)){
                        if(kind==1){ if(!iws[idx].min && iw_top_index()==idx && syscall_win_focused_tid()==0) iws[idx].min=1; else { iws[idx].min=0; iw_bring_top(idx); syscall_win_set_focus(0); } }
                        else { app_win_t *wn=syscall_win_at(idx); if(wn){ if(!wn->minimized && wn->tid==syscall_win_focused_tid()) { wn->minimized=1; syscall_win_set_focus(0); } else { wn->minimized=0; syscall_win_set_focus(wn->tid); syscall_win_bring_to_front(wn->tid);} } }
                    } else {
                        int handled=0; int wc=syscall_win_count();
                        for(int wi=wc-1;wi>=0;wi--){ app_win_t *wn=syscall_win_at(wi); if(!wn||wn->minimized) continue; if(!inr(mx,my,wn->wx,wn->wy,wn->ww,wn->wh)) continue;
                            handled=1; syscall_win_set_focus(wn->tid); syscall_win_bring_to_front(wn->tid); wn=syscall_win_get(wn->tid); if(!wn) break;
                            if(inr(mx,my,wn->wx+10,wn->wy+9,16,16)) { sched_kill(wn->tid); }
                            else if(inr(mx,my,wn->wx+30,wn->wy+9,16,16)) { wn->minimized=1; syscall_win_set_focus(0); }
                            else if(inr(mx,my,wn->wx+50,wn->wy+9,16,16)) {
                                if(!wn->maximized){ wn->rx=wn->wx; wn->ry=wn->wy; wn->rw=wn->ww; wn->rh=wn->wh; wn->wx=0; wn->wy=34; wn->ww=(int)sw; wn->wh=(int)sh-34-64; wn->maximized=1; }
                                else { wn->wx=wn->rx; wn->wy=wn->ry; wn->ww=wn->rw; wn->wh=wn->rh; wn->maximized=0; }
                                wn->x=wn->wx+1; wn->y=wn->wy+34; wn->w=wn->ww-2; wn->h=wn->wh-35;
                            }
                            else if(inr(mx,my,wn->wx+wn->ww-16,wn->wy+wn->wh-16,16,16)) { resize_ext=wn->tid; resize_smx=mx; resize_smy=my; resize_ow=wn->ww; resize_oh=wn->wh; }
                            else if(inr(mx,my,wn->wx,wn->wy,wn->ww,34)) {
                                if(wn->maximized){ wn->wx=wn->rx; wn->wy=wn->ry; wn->ww=wn->rw; wn->wh=wn->rh; wn->x=wn->wx+1; wn->y=wn->wy+34; wn->w=wn->ww-2; wn->h=wn->wh-35; wn->maximized=0; }
                                drag_ext=wn->tid; drag_dx=mx-wn->wx; drag_dy=my-wn->wy;
                            }
                            else { int lx=0,ly=0; ext_content_to_winbuf(wn,mx,my,&lx,&ly); syscall_win_push_event(wn->tid,2,0,lx,ly,btn); }
                            break;
                        }
                        if(!handled){ for(int i=MAX_IW-1;i>=0;i--){ iwin_t *w0=&iws[i]; if(!w0->used||w0->min) continue; if(!inr(mx,my,w0->x,w0->y,w0->w,w0->h)) continue; handled=1; iw_bring_top(i); syscall_win_set_focus(0);
                            if(inr(mx,my,w0->x+10,w0->y+9,16,16)){ w0->used=0; }
                            else if(inr(mx,my,w0->x+30,w0->y+9,16,16)){ w0->min=1; }
                            else if(inr(mx,my,w0->x+50,w0->y+9,16,16)){ if(!w0->max){ w0->rx=w0->x;w0->ry=w0->y;w0->rw=w0->w;w0->rh=w0->h; w0->x=0;w0->y=34;w0->w=(int)sw;w0->h=(int)sh-34-64; w0->max=1; } else { w0->x=w0->rx;w0->y=w0->ry;w0->w=w0->rw;w0->h=w0->rh; w0->max=0; } }
                            else if(inr(mx,my,w0->x+w0->w-16,w0->y+w0->h-16,16,16)){ resize_ix=i; resize_smx=mx; resize_smy=my; resize_ow=w0->w; resize_oh=w0->h; }
                            else if(inr(mx,my,w0->x,w0->y,w0->w,34)){ drag_ix=i; drag_dx=mx-w0->x; drag_dy=my-w0->y; }
                            else if(w0->id==IW_FILES){
                                if(fm_dirty) fm_refresh();
                                int cx=w0->x+1, cy=w0->y+34, cw=w0->w-2, ch=w0->h-35;
                                int bx=cx+12, by=cy+9;
                                /* nav buttons */
                                if(inr(mx,my,bx,by,32,28)){
                                    if(fm_hist_pos>0){ fm_hist_pos--; int i=0; while(fm_hist[fm_hist_pos][i]&&i<127){ fm_path[i]=fm_hist[fm_hist_pos][i]; i++; } fm_path[i]=0; fm_sel=-1; fm_scroll=0; fm_dirty=1; }
                                } else if(inr(mx,my,bx+38,by,32,28)){
                                    char p2[128]; int pi=0; while(fm_path[pi]&&pi<127){ p2[pi]=fm_path[pi]; pi++; } p2[pi]=0; fm_parent(p2); fm_go(p2);
                                } else if(inr(mx,my,bx+76,by,32,28)){
                                    fm_dirty=1;
                                } else {
                                    int sideW=190, topY=cy+46, bodyH=ch-46-26;
                                    /* sidebar */
                                    if(inr(mx,my,cx,topY,sideW,bodyH)){
                                        int si=(my-(topY+34))/32;
                                        const char *sp[]={"/","/","/usuario","/usuario/Desktop","/usuario/Documentos","/usuario/Downloads","/usuario/trixie/.local/share/Trash"};
                                        if(si>=0 && si<7){ fm_go(sp[si]); }
                                    } else {
                                        /* list */
                                        int listX=cx+sideW, listW=cw-sideW;
                                        if(inr(mx,my,listX,topY+28,listW,bodyH-28)){
                                            int row=(my-(topY+36))/30;
                                            int shown=0, vis=0, idxn=-1;
                                            for(int ni=0;ni<fm_n;ni++){
                                                if(fm_nodes[ni].name[0]=='.' && (fm_nodes[ni].name[1]==0 || (fm_nodes[ni].name[1]=='.'&&fm_nodes[ni].name[2]==0))) continue;
                                                if(shown < fm_scroll){ shown++; continue; }
                                                if(vis==row){ idxn=ni; break; }
                                                vis++; shown++;
                                            }
                                            if(idxn>=0){
                                                if(fm_sel==idxn){
                                                    if(fm_nodes[idxn].type==2){
                                                        char np[128]; fm_join(np,sizeof(np),fm_path,fm_nodes[idxn].name); fm_go(np);
                                                    } else {
                                                        char fp[192]; fm_join(fp,sizeof(fp),fm_path,fm_nodes[idxn].name);
                                                        launch_path(fp, fm_nodes[idxn].name, sw, sh);
                                                    }
                                                } else {
                                                    fm_sel=idxn;
                                                }
                                            } else { fm_sel=-1; }
                                        }
                                    }
                                }
                            }
                            break; } }
                        if(!handled){
                            int di = dicon_hit(mx,my);
                            if(di>=0){
                                uint64_t now=timer_get_ticks();
                                int dbl = (di==dicon_last_click && (now-dicon_last_tick) < 50);
                                dicon_last_click=di; dicon_last_tick=now;
                                if(dbl || dicon_sel==di){ desktop_icon_open(di,sw,sh); dicon_last_click=-1; }
                                else { dicon_sel=di; }
                            } else {
                                dicon_sel=-1; dicon_last_click=-1;
                                syscall_win_set_focus(0);
                            }
                        }
                    }
                }
            }
        }

        if(drag_ext && (btn&1)){ app_win_t *wn=syscall_win_get(drag_ext); if(wn){ int nx=mx-drag_dx, ny=clampi(my-drag_dy,34,(int)sh-90); int dx=nx-wn->wx, dy=ny-wn->wy; wn->wx=nx; wn->wy=ny; wn->x+=dx; wn->y+=dy; } }
        if(drag_ix>=0 && (btn&1)){ iwin_t *w0=&iws[drag_ix]; if(w0->used){ w0->x=mx-drag_dx; w0->y=clampi(my-drag_dy,34,(int)sh-90); if(w0->max){ w0->max=0; w0->w=w0->rw; w0->h=w0->rh; } } }
        if(resize_ext && (btn&1)){ app_win_t *wn=syscall_win_get(resize_ext); if(wn && !wn->maximized){ int nw=clampi(resize_ow+(mx-resize_smx),320,(int)sw-wn->wx); int nh=clampi(resize_oh+(my-resize_smy),200,(int)sh-64-wn->wy); wn->ww=nw; wn->wh=nh; wn->x=wn->wx+1; wn->y=wn->wy+34; wn->w=wn->ww-2; wn->h=wn->wh-35; } }
        if(resize_ix>=0 && (btn&1)){ iwin_t *w0=&iws[resize_ix]; if(w0->used && !w0->max){ w0->w=clampi(resize_ow+(mx-resize_smx),260,(int)sw-w0->x); w0->h=clampi(resize_oh+(my-resize_smy),160,(int)sh-64-w0->y); } }
        if(release){
            int ft=syscall_win_focused_tid(); if(ft>0){ app_win_t *fw=syscall_win_get(ft); if(fw){ int lx=0,ly=0; ext_content_to_winbuf(fw,mx,my,&lx,&ly); syscall_win_push_event(ft,3,0,lx,ly,btn); } }
            drag_ext=0; drag_ix=-1; resize_ext=0; resize_ix=-1;
        }
        int ftm=syscall_win_focused_tid();
        if(ftm>0 && (mx!=pmx||my!=pmy||btn!=pbtn) && !drag_ext && !resize_ext){ app_win_t *fw=syscall_win_get(ftm); if(fw){ int lx=0,ly=0; ext_content_to_winbuf(fw,mx,my,&lx,&ly); syscall_win_push_event(ftm,2,0,lx,ly,btn); } }

        cleanup_dead();
        uint32_t sec=(uint32_t)(timer_get_ticks()/100);
        gfx2d_lock();
        wallpaper(sw,sh);
        draw_desktop_icons(mx,my);
        draw_internal_windows();
        draw_external_windows();
        if(syscall_win_focused_tid()==0){ int top=iw_top_index(); if(top>=0){ iwin_t *w0=&iws[top]; draw_chrome(w0->x,w0->y,w0->w,w0->h,w0->title,1); draw_iw_content(w0); } }
        draw_taskbar(sw,sh,mx,my);
        draw_topbar(sw,sec,start_open);
        if(start_open){ int map[16],n=0,ac=app_count(); for(int i=0;i<ac&&n<14;i++){ const app_info_t *a=app_get(i); if(a&&a->exec[0]=='/') map[n++]=i; } draw_start(mx,my,map,n,n+6); }
        if(ctx_open){
            const char *app_items[]={"Abrir","Fechar janela"};
            const char *desk_items[]={"Atualizar desktop","Configuracoes","Sobre o TrixieOS"};
            const char *icon_items[]={"Abrir","Copiar","Excluir (Lixeira)","Propriedades"};
            const char *fm_items[]={"Abrir","Copiar","Colar","Excluir","Atualizar"};
            const char *files_items[]={"Abrir Arquivos","Fechar Arquivos"};
            if(ctx_app>=0) draw_ctx_menu(ctx_x,ctx_y,app_items,2,mx,my);
            else if(ctx_app==-5) draw_ctx_menu(ctx_x,ctx_y,files_items,2,mx,my);
            else if(ctx_app==-4) draw_ctx_menu(ctx_x,ctx_y,fm_items,5,mx,my);
            else if(ctx_app==-3) draw_ctx_menu(ctx_x,ctx_y,icon_items,4,mx,my);
            else if(ctx_app==-2) draw_ctx_menu(ctx_x,ctx_y,desk_items,3,mx,my);
        }
        cursor(mx,my);
        gfx2d_unlock(); gfx2d_present();

        pmx=mx; pmy=my; pbtn=btn;
        while(timer_get_ticks()==last){ usb_poll(); sched_yield(); }
        last=timer_get_ticks();
    }
}
