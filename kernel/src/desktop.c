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

#define MAX_IW 4
enum { IW_ABOUT=1, IW_SETTINGS=2 };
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
    /* Prefer the high-quality fox wallpaper asset when available. */
    if (gfx2d_draw_bmp_file_scaled("/system/wallpapers/fox.bmp", 0, 0, (int)sw, (int)sh) == 0) return;
    /* Rich dark gradient with dithering */
    gfx2d_fill_gradient_linear(0,0,sw,sh,0x0F1830,0x1A2E52,1);
    /* top glow */
    for(uint32_t y=0;y<sh/4;y++){
        uint8_t a=(uint8_t)(28 - y*28/(sh/4?sh/4:1));
        gfx2d_fill_rect_alpha(0,(int)y,(int)sw,1,0x5A8FFF,a);
    }
    /* subtle stars */
    uint32_t seed=0xC0FFEE;
    for(int i=0;i<80;i++){
        seed = seed*1664525u + 1013904223u;
        uint32_t sx = seed % sw;
        seed = seed*1664525u + 1013904223u;
        uint32_t sy = seed % (sh*2/3);
        uint8_t a = (uint8_t)(40 + (seed>>24)%120);
        gfx2d_fill_rect_alpha((int)sx,(int)sy,2,2,0xFFFFFF,a);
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
    gfx2d_fill_rect_alpha(x+10,y+12,w,h,0x000000,60);
    gfx2d_fill_rect(x,y,w,h,bg);
    gfx2d_fill_rect(x+1,y+1,w-2,32,tb);
    gfx2d_draw_rect(x,y,w,h,bd);
    gfx2d_fill_rect(x+1,y+33,w-2,1,focused?0x4A5260:0x3A404A);
    /* traffic lights */
    gfx2d_fill_circle(x+20,y+17,7,0xFF5F57);
    gfx2d_fill_circle(x+42,y+17,7,0xFEBC2E);
    gfx2d_fill_circle(x+64,y+17,7,0x28C840);
    int tx=x+(w-(int)strlen(title)*8)/2; if(tx<x+82) tx=x+82;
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
    }
}

static void draw_topbar(uint32_t sw,uint32_t sec,int start_open){
    gfx2d_fill_rect(0,0,(int)sw,34,0x17181B);
    gfx2d_fill_rect(0,33,(int)sw,1,0x3E4148);
    uint32_t sbg=start_open?0x0A84FF:0x17181B;
    if(start_open) gfx2d_fill_rect(8,5,120,24,sbg);
    gfx2d_draw_string(16,9,"TrixieOS",0xF5F5F5,sbg);
    char clk[16]; uint32_t hh=(sec/3600)%24,mm=(sec/60)%60,ss=sec%60;
    clk[0]='0'+hh/10;clk[1]='0'+hh%10;clk[2]=':';clk[3]='0'+mm/10;clk[4]='0'+mm%10;clk[5]=':';clk[6]='0'+ss/10;clk[7]='0'+ss%10;clk[8]=0;
    gfx2d_draw_string(sw-86,9,clk,0xECECEC,0x17181B);
}

static void draw_taskbar(uint32_t sw,uint32_t sh,int mx,int my){
    int tb_h=72, y=(int)sh-tb_h;
    /* dock only - no full-width bar */
    int ac=app_count(); if(ac>8) ac=8; int iw=68, total=ac*iw, x=((int)sw-total)/2;
    int dw=total+28, dx=x-14, dy=y+8, dh=58;
    gfx2d_fill_rect_alpha(dx+4,dy+6,dw,dh,0x000000,50);
    gfx2d_fill_rect_alpha(dx,dy,dw,dh,0x1E2128,210);
    gfx2d_draw_rect(dx,dy,dw,dh,0x4A515D);
    for(int i=0;i<ac;i++){ const app_info_t *a=app_get(i); if(!a) continue;
        int bx=x+i*iw, hov=inr(mx,my,bx,dy+2,iw-4,dh-6);
        if(hov) gfx2d_fill_rect_alpha(bx,dy+4,iw-4,dh-10,0xFFFFFF,28);
        int ix=bx+(iw-36)/2, iy=y+16;
        if(!a->icon[0] || gfx2d_draw_bmp_file_scaled(a->icon,ix,iy,36,36)!=0){
            /* nicer fallback: rounded colour tile with the app initial */
            static const uint32_t pal[8]={0x3A86FF,0x2ECC71,0xE74C3C,0xF39C12,0x9B59B6,0x1ABC9C,0xE67E22,0x3498DB};
            uint32_t col = pal[(uint32_t)i & 7];
            gfx2d_fill_rect(ix,iy,36,36,col);
            gfx2d_fill_rect(ix,iy,36,4,0xFFFFFF);
            gfx2d_draw_rect(ix,iy,36,36,0xFFFFFF);
            char in[2]; in[0]=a->name[0]?a->name[0]:'?'; in[1]=0;
            gfx2d_draw_string((uint32_t)(ix+14),(uint32_t)(iy+10),in,0xFFFFFF,col);
        }
        int running=0; int wc=syscall_win_count();
        for(int wi=0;wi<wc;wi++){ app_win_t *wn=syscall_win_at(wi); if(wn && strncmp(wn->title,a->name,47)==0){ running=1; break; } }
        if(running) gfx2d_fill_circle(bx+iw/2-2,dy+dh-6,2,0xE5E9F0);
    }
}

static int taskbar_app_hit(uint32_t sw,uint32_t sh,int mx,int my){
    int tb_h=72, y=(int)sh-tb_h; int ac=app_count(); if(ac>8) ac=8; int iw=68,total=ac*iw,x=((int)sw-total)/2;
    int dw=total+28, dx=x-14, dy=y+8, dh=58;
    if(!inr(mx,my,dx,dy,dw,dh)) return -1;
    for(int i=0;i<ac;i++){ int bx=x+i*iw; if(inr(mx,my,bx,dy+2,iw-4,dh-6)) return i; } return -1;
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
        else if(i==n) name="Configuracoes";
        else if(i==n+1) name="Sobre o TrixieOS";
        else if(i==n+2) name="Reiniciar";
        else if(i==n+3) name="Desligar";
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
    /* pump input before any slow disk work so the mouse doesn't freeze */
    usb_poll();
    int ww=clampi((int)sw-160,480,900), wh=clampi((int)sh-180,340,620);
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
    if(!w0){ int ww=420,wh=260,wx=((int)sw-ww)/2,wy=80; w0=iw_alloc(id,title,wx,wy,ww,wh); }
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
    gfx2d_fill_rect_alpha(x+4,y+6,w,h,0x000000,50);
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

void desktop_run(void){
    /* Desktop wallpaper: vertical gradient instead of flat colour. */
    uint32_t sw=gfx2d_width(), sh=gfx2d_height();
    gfx2d_fill_gradient_linear(0, 0, sw, sh, 0x001A2340, 0x000A0F1A, 1);
    gfx2d_present();
    int mx=(int)sw/2,my=(int)sh/2,pmx=mx,pmy=my,btn=0,pbtn=0;
    int start_open=0, drag_ext=0, drag_ix=-1, resize_ext=0, resize_ix=-1, drag_dx=0, drag_dy=0;
    int resize_ow=0, resize_oh=0, resize_smx=0, resize_smy=0;
    int last_dock_click=-1; uint64_t last_dock_tick=0;
    int ctx_open=0, ctx_x=0, ctx_y=0, ctx_app=-1; /* ctx_app>=0 dock app, -2 desktop */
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

        if(rclick){
            ctx_open=0; start_open=0;
            int ai=taskbar_app_hit(sw,sh,mx,my);
            if(ai>=0){ ctx_open=1; ctx_x=mx; ctx_y=my-90; if(ctx_y<40) ctx_y=40; ctx_app=ai; }
            else {
                /* right click on desktop empty area */
                int on_win=0; int wc=syscall_win_count();
                for(int wi=wc-1;wi>=0;wi--){ app_win_t *wn=syscall_win_at(wi); if(!wn||wn->minimized) continue; if(inr(mx,my,wn->wx,wn->wy,wn->ww,wn->wh)){ on_win=1; break; } }
                if(!on_win){ for(int i=0;i<MAX_IW;i++){ iwin_t *w0=&iws[i]; if(w0->used&&!w0->min && inr(mx,my,w0->x,w0->y,w0->w,w0->h)){ on_win=1; break; } } }
                if(!on_win && !inr(mx,my,0,(int)sh-72,(int)sw,72) && !inr(mx,my,0,0,(int)sw,34)) { ctx_open=1; ctx_x=mx; ctx_y=my; ctx_app=-2; }
            }
        }

        if(click){
            /* context menu click */
            if(ctx_open){
                const char *app_items[]={"Abrir","Fechar janela"};
                const char *desk_items[]={"Configuracoes","Sobre o TrixieOS"};
                const char **items = (ctx_app>=0)?app_items:desk_items;
                int nitems = (ctx_app>=0)?2:2;
                int ci = ctx_hit(ctx_x,ctx_y,nitems,mx,my);
                if(ctx_app>=0){
                    const app_info_t *a=app_get(ctx_app);
                    if(ci==0 && a){ launch_external(a,sw,sh); }
                    else if(ci==1 && a){
                        int wc2=syscall_win_count();
                        for(int wi2=0;wi2<wc2;wi2++){ app_win_t *wn2=syscall_win_at(wi2); if(!wn2) continue; if(strncmp(wn2->title,a->name,47)==0){ sched_kill(wn2->tid); break; } }
                    }
                } else if(ctx_app==-2){
                    if(ci==0) open_internal(IW_SETTINGS,"Configuracoes",sw,sh);
                    else if(ci==1) open_internal(IW_ABOUT,"Sobre o TrixieOS",sw,sh);
                }
                ctx_open=0;
            }
            else if(inr(mx,my,8,5,120,24)) start_open=!start_open;
            else if(start_open){
                int map[16], n=0, ac=app_count(); for(int i=0;i<ac&&n<14;i++){ const app_info_t *a=app_get(i); if(a&&a->exec[0]=='/') map[n++]=i; }
                int extra_base=n; int n_total=n+4; /* Settings, About, Reboot, Shutdown */
                int si=start_hit(mx,my,n_total);
                if(si>=0 && si<n){ launch_external(app_get(map[si]),sw,sh); start_open=0; }
                else if(si==extra_base){ open_internal(IW_SETTINGS,"Configuracoes",sw,sh); start_open=0; }
                else if(si==extra_base+1){ open_internal(IW_ABOUT,"Sobre o TrixieOS",sw,sh); start_open=0; }
                else if(si==extra_base+2){ outb(0x64,0xFE); for(;;) __asm__ volatile("hlt"); }
                else if(si==extra_base+3){ outw(0x604,0x2000); outw(0xB004,0x2000); for(;;) __asm__ volatile("hlt"); }
                else if(si==-2) start_open=0;
            } else {
                int ai=taskbar_app_hit(sw,sh,mx,my);
                if(ai>=0){ const app_info_t *a=app_get(ai); if(a){
                    uint64_t now=timer_get_ticks();
                    int dbl = (ai==last_dock_click && (now-last_dock_tick) < 50);
                    last_dock_click=ai; last_dock_tick=now;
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
                            break; } }
                        if(!handled) syscall_win_set_focus(0);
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
        draw_internal_windows();
        draw_external_windows();
        if(syscall_win_focused_tid()==0){ int top=iw_top_index(); if(top>=0){ iwin_t *w0=&iws[top]; draw_chrome(w0->x,w0->y,w0->w,w0->h,w0->title,1); draw_iw_content(w0); } }
        draw_taskbar(sw,sh,mx,my);
        draw_topbar(sw,sec,start_open);
        if(start_open){ int map[16],n=0,ac=app_count(); for(int i=0;i<ac&&n<14;i++){ const app_info_t *a=app_get(i); if(a&&a->exec[0]=='/') map[n++]=i; } draw_start(mx,my,map,n,n+4); }
        if(ctx_open){
            const char *app_items[]={"Abrir","Fechar janela"};
            const char *desk_items[]={"Configuracoes","Sobre o TrixieOS"};
            if(ctx_app>=0) draw_ctx_menu(ctx_x,ctx_y,app_items,2,mx,my);
            else if(ctx_app==-2) draw_ctx_menu(ctx_x,ctx_y,desk_items,2,mx,my);
        }
        cursor(mx,my);
        gfx2d_unlock(); gfx2d_present();

        pmx=mx; pmy=my; pbtn=btn;
        while(timer_get_ticks()==last){ usb_poll(); __asm__ volatile("hlt"); }
        last=timer_get_ticks();
    }
}
