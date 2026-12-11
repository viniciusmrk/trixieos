/* Servidor Grafico do TrixieOS (fica no HD/USB, nao no kernel)
 *
 * Compositor simples estilo Wayland/X11 server-side decorations:
 *  - Desenha papel de parede, barra superior, icones e dock
 *  - Apps abrem em JANELA via launch_gui (conteudo em winbuf)
 *  - Servidor desenha titulo/bordas/botoes e compoe via win_blit
 *  - Clique foca a janela; botao vermelho fecha (kill)
 *  - Mouse: get_event (USB/PS2 kernel) com cursor Win11
 *
 * Kernel fornece apenas drivers + syscalls de framebuffer/input/janelas.
 */
#include <stddef.h>
#include "sys.h"
#include "libirongfx.h"
#ifdef TRIXIE_RS_SERVER
/* Logica pura em Rust (user/rust/serverlogic); sem a crate o
 * build cai para as implementacoes C identicas abaixo. */
extern void rs_srv_fmt_clock(uint32_t sec, char *out);
extern int32_t rs_srv_title_hit(int32_t mx, int32_t my, int32_t wx, int32_t wy, int32_t ww, int32_t wh);
extern int32_t rs_srv_dock_slot(int32_t mx, int32_t my, int32_t dock_x, int32_t dock_y, int32_t n);
extern void rs_srv_drag_clamp(int32_t mx, int32_t my, int32_t dx, int32_t dy, int32_t ww, int32_t wh, int32_t W, int32_t H, int32_t *nwx, int32_t *nwy);
extern uint32_t rs_srv_drv_sig_one(uint32_t sig, const char *name, uint64_t sectors);
extern void rs_srv_drv_size_str(uint64_t sectors, uint32_t sector_size, char *out);
/* Estagio 2: geometria/parsing puros */
extern int32_t rs_srv_isqrt(int32_t v);
extern int32_t rs_srv_rounded_clamp(int32_t r, int32_t w, int32_t h);
extern int32_t rs_srv_rounded_inset(int32_t r, int32_t row);
extern void rs_srv_manifest_get(const char *buf, const char *key, char *out, int32_t outsz);
extern void rs_srv_clamp_cursor(int32_t mx, int32_t my, int32_t w, int32_t h, int32_t *ox, int32_t *oy);
extern void rs_srv_dock_geom(int32_t w, int32_t h, int32_t n, int32_t *ox, int32_t *oy, int32_t *ow);
extern int32_t rs_srv_dock_maxn(int32_t w);
extern void rs_srv_maximize_rect(int32_t w, int32_t h, int32_t *ox, int32_t *oy, int32_t *ow, int32_t *oh);
extern int32_t rs_srv_menu_item(int32_t mx, int32_t my, int32_t n);
extern int32_t rs_srv_win_damage_rect(int32_t wx, int32_t wy, int32_t ww, int32_t wh, int32_t w, int32_t h, int32_t *out);
extern int32_t rs_srv_drag_damage_rect(int32_t wx, int32_t wy, int32_t ww, int32_t wh,
                                       int32_t px, int32_t py, int32_t pw, int32_t ph,
                                       int32_t w, int32_t h, int32_t *out);
extern int32_t rs_srv_hover_damage_rect(int32_t slot, int32_t dock_x, int32_t dock_y, int32_t w, int32_t h, int32_t *out);
#endif
static fx_surface_t desk; /* IronGFX modo fila/desktop (composicao ordenada) */
static int cur_drawn_x = -999, cur_drawn_y = -999; /* ultima posicao do cursor desenhada */

static int slen2(const char *s){ int n=0; while(s && s[n]) n++; return n; }
static int seqs2(const char *a, const char *b){ if(!a||!b) return 0; int i=0; while(a[i]&&b[i]){ if(a[i]!=b[i]) return 0; i++; } return a[i]==b[i]; }
static void put_str(int x,int y,const char*s,uint32_t fg,uint32_t bg){ fx_text(&desk,x,y,s,fg,bg); }

static int isqrt_int(int v){
#ifdef TRIXIE_RS_SERVER
    return rs_srv_isqrt(v);
#else
    int r=0; while((r+1)*(r+1)<=v) r++; return r;
#endif
}

/* Retangulo de cantos arredondados (raio r) desenhado linha a linha */
static void fill_rounded(int x,int y,int w,int h,int r,uint32_t col){
#ifdef TRIXIE_RS_SERVER
    r = rs_srv_rounded_clamp(r, w, h);
#else
    if (r > w/2) r = w/2;
    if (r > h/2) r = h/2;
#endif
    /* Banda central cheia (1 op) + linhas dos cantos (2r ops):
     * antes era 1 sys_fill por linha (~450 ops por janela!). */
    if (h - 2*r > 0) fx_fill(&desk,x, y+r, w, h-2*r, col);
    for (int row = 0; row < r; row++) {
#ifdef TRIXIE_RS_SERVER
        int inset = rs_srv_rounded_inset(r, row);
#else
        int dy = r - row;
        int inset = r - isqrt_int(r*r - dy*dy);
#endif
        if (w - 2*inset > 0) {
            fx_fill(&desk,x+inset, y+row, w-2*inset, 1, col);
            fx_fill(&desk,x+inset, y+h-1-row, w-2*inset, 1, col);
        }
    }
}

/* Cursor desenhado a partir da referencia enviada pelo usuario
 * (Downloads/cursor.png): seta com contorno preto grosso e cantos
 * arredondados, preenchimento branco. Bitmap 18x28 com cobertura (AA)
 * e mascara de contorno gerados do alpha da imagem. */
#include "cursor_bitmap.h"
#define CUR_H ((int)(sizeof(CURSOR_COV) / sizeof(CURSOR_COV[0])))
#define CUR_W ((int)(sizeof(CURSOR_COV[0]) / sizeof(CURSOR_COV[0][0])))
/* Save/restore do fundo sob o cursor software (modelo compositor):
 * mover = copiar de volta a caixa salva + salvar a nova. Sem isto,
 * ou se redesenha a cena inteira por passo (21% CPU medido) ou o
 * sprite antigo fica (rastro). Caixa com sombra (+2,+2). */
#define CUR_BOX_W (CUR_W+4)
#define CUR_BOX_H (CUR_H+4)
static uint32_t cur_saved[CUR_BOX_W*CUR_BOX_H];
static int cur_saved_ok;
static void cursor_save_under(int x,int y){
    if (!desk.mapped || !desk.base) { cur_saved_ok = 0; return; }
    cur_saved_ok = 1;
    for (int r = 0; r < CUR_BOX_H; r++) {
        int sy = y - 2 + r;
        for (int c = 0; c < CUR_BOX_W; c++) {
            int sx = x - 2 + c;
            uint32_t v = 0;
            if (sx >= 0 && sy >= 0 && sx < (int)desk.w && sy < (int)desk.h) {
                if (desk.bpp == 3) {
                    uint8_t *p = desk.base + (size_t)sy*desk.pitch + (size_t)sx*3;
                    v = (uint32_t)p[0] | ((uint32_t)p[1]<<8) | ((uint32_t)p[2]<<16);
                } else {
                    v = *(uint32_t*)(desk.base + (size_t)sy*desk.pitch + (size_t)sx*4) & 0xFFFFFFu;
                }
            }
            cur_saved[r*CUR_BOX_W+c] = v;
        }
    }
}
static void cursor_restore_under(int x,int y){
    if (!cur_saved_ok || !desk.mapped || !desk.base) return;
    for (int r = 0; r < CUR_BOX_H; r++) {
        int sy = y - 2 + r;
        if (sy < 0 || sy >= (int)desk.h) continue;
        for (int c = 0; c < CUR_BOX_W; c++) {
            int sx = x - 2 + c;
            if (sx < 0 || sx >= (int)desk.w) continue;
            uint32_t v = cur_saved[r*CUR_BOX_W+c];
            if (desk.bpp == 3) {
                uint8_t *p = desk.base + (size_t)sy*desk.pitch + (size_t)sx*3;
                p[0]=(uint8_t)v; p[1]=(uint8_t)(v>>8); p[2]=(uint8_t)(v>>16);
            } else {
                *(uint32_t*)(desk.base + (size_t)sy*desk.pitch + (size_t)sx*4) = v;
            }
        }
    }
    fx_damage(&desk, x-2, y-2, CUR_BOX_W, CUR_BOX_H);
}

static void draw_cursor(int mx,int my){
    /* Sombra suave deslocada (+2,+2) */
    for (int y = 0; y < CUR_H; y++)
        for (int x = 0; x < CUR_W; x++) {
            unsigned char c = CURSOR_COV[y][x];
            if (!c) continue;
            uint32_t col = c > 200 ? 0x05070A : c > 100 ? 0x141C28 : 0x1C2736;
            fx_put_pixel(&desk,mx+2+x, my+2+y, col);
        }
    /* Seta: contorno preto / interior branco, AA pela cobertura */
    for (int y = 0; y < CUR_H; y++)
        for (int x = 0; x < CUR_W; x++) {
            unsigned char c = CURSOR_COV[y][x];
            if (!c) continue;
            uint32_t col;
            if (CURSOR_OUTLINE[y][x])
                col = c > 200 ? 0x000000 : c > 100 ? 0x3A3A3A : 0x707070;
            else
                col = c > 200 ? 0xFFFFFF : c > 100 ? 0xC8C8C8 : 0x909090;
            fx_put_pixel(&desk,mx+x, my+y, col);
        }
}

/* Cursor HW do kernel (degrau 1b): -1 nao sondado, 0/1 software/HW.
 * Com HW ativo, mover o mouse so escreve CUR_POS (syscall 76) e
 * nao suja mais o framebuffer — sem redraw nem damage de cursor. */
static int hw_cursor = -1;

/* Tema em disco (/sistema/temas/padrao): decoracao como assets
 * BMP cacheados pelo kernel — 1 blit por janela em vez de fills
 * vetoriais por frame. Fallback: desenho vetorial procedurual. */
#define THEME_TITLE_A "/sistema/temas/padrao/titlebar-a.bmp"
#define THEME_TITLE_I "/sistema/temas/padrao/titlebar-i.bmp"
#define THEME_WINBG_A "/sistema/temas/padrao/winbg-a.bmp"
#define THEME_WINBG_I "/sistema/temas/padrao/winbg-i.bmp"
#define THEME_TOPBAR "/sistema/temas/padrao/topbar.bmp"
#define THEME_DOCK "/sistema/temas/padrao/dock.bmp"
#define THEME_WALLPAPER "/sistema/temas/padrao/wallpaper.bmp"
static int theme_ok = -1;
static int theme_bar = -1; /* topbar+dock do tema (cache RAM do kernel) */
static int wall_ok = -1;   /* wallpaper do mascote (fallback: gradiente) */
/* Probe de existencia via leitura real: draw enfileirado retorna ok
 * mesmo se o arquivo nao carrega (o drain descobre depois). */
static unsigned char probe54[54];
static int bmp_present(const char *p){
    return sys_vfs_read(p, probe54, 54) >= 54 && probe54[0]=='B' && probe54[1]=='M';
}

typedef struct { char path[128]; char title[48]; char icon[128]; } dock_app_t;
static dock_app_t dyn[10];
static int dyn_n = 0; /* apps instalados em /aplicativos (montados no _start) */
static const dock_app_t DOCK[] = {
    {"/aplicativos/Arquivos/bin/arquivos",       "Arquivos",       "/aplicativos/Arquivos/resources/icon.bmp"},
    {"/aplicativos/Calculadora/bin/calculadora", "Calculadora",    "/aplicativos/Calculadora/resources/icon.bmp"},
    {"/aplicativos/Bloco de Notas/bin/editor",   "Bloco de Notas", "/aplicativos/Bloco de Notas/resources/icon.bmp"},
    {"/aplicativos/Terminal/bin/terminal",       "Terminal",       "/aplicativos/Terminal/resources/icon.bmp"},
};
#define DOCK_N 4
#define SLOT_W 60
#define DOCK_H 64
#define TOPBAR_H 24

/* Dispositivos USB presentes (pendrive/HD USB): icones de atalho na area
 * de trabalho. A lista vem do kernel (sys_blk_list) a cada ~2s, sem I/O
 * de disco; so redesenha o desktop quando a assinatura muda. */
#define DRV_MAX 4
static blk_info_t drv[DRV_MAX];
static int ndrv = 0, drv_changed = 0;
static uint32_t drv_sig = 0xFFFFFFFFu;
static long drv_last = -1000;

/* Wrappers da logica pura (Rust se TRIXIE_RS_SERVER, senao C 1:1) */
static int srv_title_hit(int mx, int my, int wx, int wy, int ww, int wh){
#ifdef TRIXIE_RS_SERVER
    return rs_srv_title_hit(mx, my, wx, wy, ww, wh);
#else
    if (my >= wy+8 && my < wy+24) {
        if (mx >= wx+10 && mx < wx+24) return 1;
        if (mx >= wx+28 && mx < wx+42) return 2;
        if (mx >= wx+46 && mx < wx+60) return 3;
    }
    if (mx >= wx && mx < wx+ww && my >= wy && my < wy+wh) {
        if (my >= wy && my < wy+34 && mx >= wx+64) return 5;
        return 4;
    }
    return 0;
#endif
}
static int srv_dock_slot(int mx, int my, int dock_x, int dock_y, int n){
#ifdef TRIXIE_RS_SERVER
    return rs_srv_dock_slot(mx, my, dock_x, dock_y, n);
#else
    for (int i = 0; i < n; i++) {
        int sx = dock_x + 6 + i*SLOT_W;
        if (mx >= sx && mx < sx+SLOT_W && my >= dock_y && my < dock_y+DOCK_H) return i;
    }
    return -1;
#endif
}
static void srv_drag_clamp(int mx, int my, int dx, int dy, int ww, int wh, int W, int H, int *nwx, int *nwy){
#ifdef TRIXIE_RS_SERVER
    rs_srv_drag_clamp(mx, my, dx, dy, ww, wh, W, H, nwx, nwy);
#else
    int x = mx - dx, y = my - dy;
    if (x < 0) x = 0; if (y < TOPBAR_H) y = TOPBAR_H;
    if (x > W - ww) x = W - ww;
    if (y > H - wh) y = H - wh;
    *nwx = x; *nwy = y;
#endif
}
static uint32_t srv_drv_sig_one(uint32_t sig, const char *name, uint64_t sectors){
#ifdef TRIXIE_RS_SERVER
    return rs_srv_drv_sig_one(sig, name, sectors);
#else
    for (int j = 0; j < 16 && name[j]; j++) sig = sig*31u + (uint8_t)name[j];
    return sig*31u + (uint32_t)sectors;
#endif
}
static void srv_dock_geom(int W, int H, int n, int *x, int *y, int *w){
#ifdef TRIXIE_RS_SERVER
    rs_srv_dock_geom(W, H, n, x, y, w);
#else
    *w = n * SLOT_W + 12; *x = (W - *w) / 2; *y = H - DOCK_H - 10;
#endif
}
static void srv_maximize_rect(int W, int H, int *x, int *y, int *w, int *h){
#ifdef TRIXIE_RS_SERVER
    rs_srv_maximize_rect(W, H, x, y, w, h);
#else
    *x = 8; *y = TOPBAR_H + 6; *w = W - 16;
    *h = H - (TOPBAR_H + 6) - 84;
    if (*h < 220) *h = H - (TOPBAR_H + 6) - 8;
#endif
}

static void drive_scan(void){
    long now = sys_ticks();
    if (now - drv_last < 200) return; /* ticks de 10ms: 200 = 2s */
    drv_last = now;
    blk_info_t all[16];
    long n = sys_blk_list(all, 16);
    if (n < 0) n = 0;
    int k = 0; uint32_t sig = 0;
    for (int i = 0; i < n; i++) {
        if (!all[i].removable || !all[i].online) continue;
        if (k < DRV_MAX) drv[k++] = all[i];
        sig = srv_drv_sig_one(sig, all[i].name, all[i].sectors);
    }
    if (sig != drv_sig) { drv_sig = sig; ndrv = k; drv_changed = 1; }
}

static int drv_wr_u(char *o, uint64_t v){
    char t[24]; int k = 0, m = 0;
    if (!v) { o[0] = '0'; return 1; }
    while (v) { t[k++] = (char)('0' + v % 10); v /= 10; }
    while (k) o[m++] = t[--k];
    return m;
}
static void drv_size_str(const blk_info_t *d, char *out){
#ifdef TRIXIE_RS_SERVER
    rs_srv_drv_size_str(d->sectors, d->sector_size, out); return;
#else
    uint64_t mb = (d->sectors * (uint64_t)d->sector_size) >> 20;
    int n;
    if (mb >= 1024) {
        uint64_t tenths = (mb * 10) / 1024;
        n = drv_wr_u(out, tenths / 10);
        out[n++] = '.'; out[n++] = (char)('0' + tenths % 10);
        out[n++] = ' '; out[n++] = 'G'; out[n++] = 'B'; out[n] = 0;
    } else {
        n = drv_wr_u(out, mb);
        out[n++] = ' '; out[n++] = 'M'; out[n++] = 'B'; out[n] = 0;
    }
#endif
}
static void draw_drive_icon(int i, int W){
    int x = W - 84, y = TOPBAR_H + 18 + i*90;
    fill_rounded(x, y, 56, 38, 8, 0x3B4352);       /* corpo */
    fill_rounded(x+4, y+4, 48, 24, 6, 0x2A3140);   /* face */
    fill_rounded(x+10, y+9, 36, 7, 3, 0x1A1E26);   /* ranhura */
    fill_rounded(x+42, y+22, 6, 6, 3, 0x34C759);   /* led de atividade */
    char lb[24]; drv_size_str(&drv[i], lb);
    int tw = slen2(lb)*8 + 8; int lx = x + 28 - tw/2;
    fill_rounded(lx, y+44, tw, 16, 6, 0x1A1E26);
    put_str(lx+4, y+46, lb, 0xE8EDF3, 0x1A1E26);
}

/* Icone permanente do pacote (resources/icon.bmp na pasta do app,
 * escalado com cache na RAM do kernel e cantos arredondados);
 * fallback: tile procedural colorido com glifo */
static void draw_app_icon(int idx, int x, int y, int hov){
    if (idx >= 0 && idx < dyn_n && dyn[idx].icon[0] &&
        fx_draw_bmp_scaled(&desk,dyn[idx].icon, x, y, 44, 44, 10) == 0) return;
    static const uint32_t tile[4] = {0x2B7FFF, 0x34C759, 0xFF6B4A, 0x1E1E24};
    uint32_t base = hov ? 0x3A3F4A : tile[idx&3];
    fill_rounded(x, y, 44, 44, 11, base);
    if (idx == 0) {
        fx_fill(&desk,x+8,  y+13, 14, 5, 0xFFFFFF);
        fx_fill(&desk,x+7,  y+17, 30, 21, 0xFFFFFF);
        fx_fill(&desk,x+12, y+22, 20, 11, 0xBFE0FF);
    } else if (idx == 1) {
        fx_fill(&desk,x+9,  y+8,  26, 10, 0xFFFFFF);
        fx_fill(&desk,x+12, y+11, 17, 4, 0x1E1E24);
        for (int r = 0; r < 3; r++)
            for (int c = 0; c < 3; c++)
                fx_fill(&desk,x+10+c*9, y+23+r*7, 6, 5, 0xFFFFFF);
    } else if (idx == 2) {
        fill_rounded(x+12, y+6, 21, 33, 3, 0xFFFFFF);
        fx_fill(&desk,x+16, y+6, 2, 33, 0xFF6B4A);
        fx_fill(&desk,x+20, y+12, 10, 2, 0x9AA0A6);
        fx_fill(&desk,x+20, y+18, 10, 2, 0x9AA0A6);
        fx_fill(&desk,x+20, y+24, 10, 2, 0x9AA0A6);
        fx_fill(&desk,x+20, y+30, 8, 2, 0x9AA0A6);
    } else {
        for (int k = 0; k < 7; k++) {
            fx_put_pixel(&desk,x+11+k, y+15+k, 0x7EE787);
            fx_put_pixel(&desk,x+12+k, y+15+k, 0x7EE787);
            fx_put_pixel(&desk,x+11+k, y+29-k, 0x7EE787);
            fx_put_pixel(&desk,x+12+k, y+29-k, 0x7EE787);
        }
        fx_fill(&desk,x+22, y+28, 13, 3, 0x7EE787);
    }
}

static void fmt_clock(char out[6], uint32_t sec){
#ifdef TRIXIE_RS_SERVER
    rs_srv_fmt_clock(sec, out);
#else
    uint32_t hh = (sec/3600)%24, mm = (sec/60)%60;
    out[0]='0'+hh/10; out[1]='0'+hh%10; out[2]=':';
    out[3]='0'+mm/10; out[4]='0'+mm%10; out[5]=0;
#endif
}

static void scpy2(char *d, const char *s, int n){ int i=0; if(n<=0) return; for(;i<n-1&&s&&s[i];i++) d[i]=s[i]; d[i]=0; }
static void scat2(char *d, const char *s, int n){ int l=slen2(d); int i=0; while(s&&s[i]&&l<n-1) d[l++]=s[i++]; d[l]=0; }
static void manifest_get(const char *buf, const char *key, char *out, int outsz){
#ifdef TRIXIE_RS_SERVER
    rs_srv_manifest_get(buf, key, out, outsz); return;
#else
    out[0]=0; int klen=slen2(key); const char *p=buf;
    while(*p){
        int ok=1;
        for(int i=0;i<klen;i++) if(p[i]!=key[i]){ ok=0; break; }
        if(ok && p[klen]=='='){
            const char *v=p+klen+1; int i=0;
            while(v[i]&&v[i]!='\n'&&v[i]!='\r'&&i<outsz-1){ out[i]=v[i]; i++; }
            out[i]=0; return;
        }
        while(*p&&*p!='\n') p++;
        if(*p=='\n') p++;
    }
#endif
}
/* Monta a dock a partir dos apps instalados em /aplicativos:
 * le o manifest.txpk de cada pasta (name/exec/icon) e o icone
 * permanente resources/icon.bmp da pasta do app. */
static void scan_dock(int W){
#ifdef TRIXIE_RS_SERVER
    int maxn = rs_srv_dock_maxn(W);
#else
    int maxn = (W - 40) / SLOT_W; if(maxn > 10) maxn = 10; if(maxn < 1) maxn = 1;
#endif
    static vfs_node_t nodes[16];
    int nn = sys_vfs_list("/aplicativos", nodes, 16);
    /* Assinatura da listagem: sem mudanca, mantem a dock atual e
     * nao rele manifests via AHCI a cada poucos segundos (engasgo). */
    static char last_sig[512];
    char sig[512]; sig[0]=0;
    for(int i=0;i<nn && i<16;i++){ if(nodes[i].type!=2) continue; scat2(sig,nodes[i].name,sizeof(sig)); scat2(sig,"/",sizeof(sig)); }
    if (dyn_n > 0 && seqs2(sig,last_sig)) return;
    /* A assinatura so e' gravada apos rebuild com apps reais
     * (abaixo): falha transitoria de leitura de manifest nesta
     * janela nao pode prender a dock no fallback para sempre. */
    dyn_n = 0;
    if (nn > 0) {
        for (int i = 0; i < nn && dyn_n < maxn; i++) {
            if (nodes[i].type != 2) continue;
            const char *dir = nodes[i].name;
            if (!dir[0] || (dir[0]=='.' && (dir[1]==0 || (dir[1]=='.'&&dir[2]==0)))) continue;
            /* Instalador nao ganha icone na dock: abre pelo duplo
             * clique no .txpk (associacao), nao como app normal. */
            if (seqs2(dir, "Instalador")) continue;
            char mpath[160]; mpath[0]=0;
            scat2(mpath, "/aplicativos/", sizeof(mpath)); scat2(mpath, dir, sizeof(mpath)); scat2(mpath, "/manifest.txpk", sizeof(mpath));
            static char mbuf[2048];
            long r = sys_vfs_read(mpath, mbuf, sizeof(mbuf)-1);
            if (r <= 0) continue;
            mbuf[r] = 0;
            char nm[48], ex[96], ic[128];
            manifest_get(mbuf, "name", nm, sizeof(nm));
            manifest_get(mbuf, "exec", ex, sizeof(ex));
            manifest_get(mbuf, "icon", ic, sizeof(ic));
            if (!ex[0]) continue;
            dock_app_t *d = &dyn[dyn_n];
            d->path[0]=0; d->title[0]=0; d->icon[0]=0;
            scat2(d->path, "/aplicativos/", sizeof(d->path)); scat2(d->path, dir, sizeof(d->path));
            if (slen2(d->path) && d->path[slen2(d->path)-1] != '/') scat2(d->path, "/", sizeof(d->path));
            scat2(d->path, ex, sizeof(d->path));
            scpy2(d->title, nm[0] ? nm : dir, sizeof(d->title));
            { char ip[160]; ip[0]=0;
              scat2(ip, "/aplicativos/", sizeof(ip)); scat2(ip, dir, sizeof(ip)); scat2(ip, "/resources/icon.bmp", sizeof(ip));
              vfs_stat_t st;
              if (sys_vfs_stat(ip, &st) == 0) scpy2(d->icon, ip, sizeof(d->icon));
              else if (ic[0]) scpy2(d->icon, ic, sizeof(d->icon));
              else scpy2(d->icon, ip, sizeof(d->icon));
            }
            dyn_n++;
        }
    }
    if (dyn_n > 0) scpy2(last_sig,sig,sizeof(last_sig));
    else last_sig[0]=0; /* rebuild falhou: proximo rescan tenta de novo */
    if (dyn_n == 0) {
        int m = DOCK_N; if (m > maxn) m = maxn;
        for (int i = 0; i < m; i++) dyn[i] = DOCK[i];
        dyn_n = m;
    }
}

static int focus_newest;

static int launch_app(int i){
    /* Abre em JANELA (winbuf). Retorna tid via win_list (ultima janela). */
    if (i < 0 || i >= dyn_n) return -1;
    int r = sys_launch_gui(dyn[i].path, dyn[i].title) == 0 ? 0 : -1;
    if (r == 0) focus_newest = 1; /* auto-focus pega a janela nova */
    return r;
}

static void scat_i2(char *d, int cap, int v){
    char t[16]; int k = 0;
    if (v < 0) { scat2(d, "-", cap); v = -v; }
    if (!v) { scat2(d, "0", cap); return; }
    while (v) { t[k++] = (char)('0' + v % 10); v /= 10; }
    while (k) { char c[2]; c[0] = t[--k]; c[1] = 0; scat2(d, c, cap); }
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb); fx_check(&desk);
    /* Probe IronGFX 1.1: fila BCS + submit assincrono + fence_wait
     * (1x1 desktop->desktop inofensivo). No HW valida o caminho
     * novo; sem GPU (QEMU) loga e segue no modo 1.0. */
    {
        fx_queue_t q;
        if (fx_queue_create(&q, FX_ENGINE_BCS) == 0) {
            fx_op_t op; uint32_t fence = 0;
            op.op = FX_OP_COPY; op.dst_tid = -2; op.dx = 0; op.dy = 0;
            op.src_tid = -2; op.sx = 0; op.sy = 0; op.w = 1; op.h = 1; op.color = 0;
            int sr = fx_queue_submit(&q, &op, 1, &fence);
            int wr = (sr == 0) ? fx_fence_wait(&q, fence, 200) : fx_last_error();
            char ln[96]; ln[0] = 0;
            scat2(ln, "[fx] IronGFX 1.1 fila BCS submit=", 96); scat_i2(ln, 96, sr);
            scat2(ln, " wait=", 96); scat_i2(ln, 96, wr);
            scat2(ln, " fence=", 96); scat_i2(ln, 96, (int)fence);
            scat2(ln, "\n", 96); sys_write(ln);
            fx_queue_destroy(&q);
        } else {
            char ln[80]; ln[0] = 0;
            scat2(ln, "[fx] IronGFX 1.1 fila BCS indisponivel err=", 80);
            scat_i2(ln, 80, fx_last_error());
            scat2(ln, " (modo 1.0)\n", 80); sys_write(ln);
        }
    }
    int W = (int)fb.w, H = (int)fb.h;
    if (W <= 0 || H <= 0) { W = 800; H = 600; }

    scan_dock(W);
    int mx = W/2, my = H/2, mb = 0, prev_mb = 0;
    int dock_w = 0, dock_x = 0, dock_y = 0;
    srv_dock_geom(W, H, dyn_n, &dock_x, &dock_y, &dock_w);
    int focused_tid = 0;
    int drag_tid = 0, drag_dx = 0, drag_dy = 0; /* arrastar janela pela barra de titulo */
    int drag_px = -1, drag_py = -1, drag_pw = 0, drag_ph = 0; /* rect anterior da arrastada (damage do drag) */
    int drag_end_tid = 0; /* soltou com frame pendente (throttle): uniao 1x */
    int menu_open = 0; /* menu do botao TrixieOS na barra superior */
    int last_mx = -999, last_my = -999, last_mb = -999, last_sec = -999, last_nwin = -1;
    int hov_prev = -2; /* slot sob o mouse no ciclo anterior (hover da dock) */
    long last_scan_tick = 0;
    int dock_force_full = 0; /* rescan mudou a dock: redesenhar tudo 1x */
    long last_frame_tick = -1000;
    win_info_t wins[16];

    for (;;){
        /* Eventos: mouse absoluto + teclado.
         * get_event preenche mx/my/mb mesmo quando retorna 0 - do-while
         * garante atualizar o mouse todo frame. Antes do primeiro pacote
         * o kernel reporta (0,0): mantem o centro ate mexer de verdade. */
        app_event_t ev; int keys[32]; int nkeys = 0; long eret;
        static int have_pos = 0;
        /* Bloqueante ate evento (ou 1000ms p/ relogio/rescan):
         * fim do polling de 8/33ms em repouso — o servidor dorme
         * na waitqueue de entrada do kernel, como um compositor
         * Wayland dormindo em epoll_wait(-1). */
        eret = sys_get_event_to(&ev, 1000);
        if (have_pos || ev.mx != 0 || ev.my != 0) { mx = ev.mx; my = ev.my; have_pos = 1; }
        mb = ev.mb;
        if (ev.type == 1 && nkeys < 32) keys[nkeys++] = ev.key;
        do {
            eret = sys_get_event(&ev);
            if (have_pos || ev.mx != 0 || ev.my != 0) { mx = ev.mx; my = ev.my; have_pos = 1; }
            mb = ev.mb;
            if (ev.type == 1 && nkeys < 32) keys[nkeys++] = ev.key;
        } while (eret == 1);
#ifdef TRIXIE_RS_SERVER
        rs_srv_clamp_cursor(mx, my, W, H, &mx, &my);
#else
        if (mx < 0) mx = 0; if (my < 0) my = 0;
        if (mx >= W) mx = W-1; if (my >= H) my = H-1;
#endif

        /* Rescan da dock a cada ~3s: app recem-instalado via TXPK
         * aparece sem reiniciar o servidor */
        if (sys_ticks() - last_scan_tick >= 300) {
            int prev_dyn = dyn_n;
            last_scan_tick = sys_ticks();
            scan_dock(W);
            srv_dock_geom(W, H, dyn_n, &dock_x, &dock_y, &dock_w);
            if (dyn_n != prev_dyn) dock_force_full = 1;
        }

        /* Lista de janelas (compositor) - em idle, consulta menos
         * frequentemente para reduzir syscalls/sem preempcoes a toa */
        static int win_poll_cnt = 0;
        static int last_nwin = 0;
        static long last_wl_tick = -1000;
        int nwin;
        if (last_nwin > 0 || (win_poll_cnt++ & 15) == 0) {
            /* Throttle ~20ms: acordar por relatorio de mouse (125Hz)
             * nao precisa relistar janelas a cada wake — a lista so
             * muda em spawn/morte/resize (capturados no poll). */
            long nowl = sys_ticks();
            if (last_nwin > 0 && nowl - last_wl_tick < 2) {
                nwin = last_nwin;
            } else {
                nwin = (int)sys_win_list(wins, 16);
                if (nwin < 0) nwin = 0;
                last_wl_tick = nowl;
            }
            last_nwin = nwin;
        } else {
            nwin = last_nwin;
        }

        /* Foca automaticamente a janela recem-aberta (e limpa foco morto/minimizado) */
        {
            static int prev_nwin_auto = 0;
            if (focus_newest || nwin > prev_nwin_auto) {
                focus_newest = 0;
                focused_tid = 0;
                for (int wi = nwin-1; wi >= 0; wi--) if (!wins[wi].minimized) { focused_tid = wins[wi].tid; break; }
                if (focused_tid) sys_win_focus(focused_tid);
            } else {
                int foc_ok = 0;
                for (int wi = 0; wi < nwin; wi++) if (wins[wi].tid == focused_tid && !wins[wi].minimized) foc_ok = 1;
                if (!foc_ok) {
                    focused_tid = 0;
                    for (int wi = nwin-1; wi >= 0; wi--) if (!wins[wi].minimized) { focused_tid = wins[wi].tid; break; }
                    if (focused_tid) sys_win_focus(focused_tid);
                }
            }
            prev_nwin_auto = nwin;
        }

        /* Cliques: icone desktop/dock abre janela; janela foca; bolinha fecha */
        int click = (mb & 1) && !(prev_mb & 1);
        prev_mb = mb;
        if (click) {
            int handled = 0;
            /* Botao/menu na barra superior */
            if (my < TOPBAR_H) {
                if (mx < 130) { menu_open = !menu_open; handled = 1; last_mx = -999; }
                else if (menu_open) { menu_open = 0; handled = 1; last_mx = -999; }
            } else if (menu_open) {
                /* Itens do menu: apps instalados, Reiniciar, Desligar */
#ifdef TRIXIE_RS_SERVER
                int mi = rs_srv_menu_item(mx, my, dyn_n);
                if (mi >= 0) {
#else
                int mi = (my - (TOPBAR_H + 10)) / 34;
                if (mx >= 8 && mx < 228 && mi >= 0 && mi < dyn_n + 2) {
#endif
                    if (mi < dyn_n) launch_app(mi);
                    else if (mi == dyn_n) sys_reboot();
                    else sys_shutdown();
                    handled = 1;
                }
                menu_open = 0; last_mx = -999;
            }
            { int dslot = srv_dock_slot(mx, my, dock_x, dock_y, dyn_n);
              if (!handled && dslot >= 0) { int i = dslot;
                    /* App ja aberto: restaura (se minimizado) e foca; senao abre */
                    int found_tid = 0, was_min = 0;
                    for (int wi = 0; wi < nwin; wi++) if (seqs2(wins[wi].title, dyn[i].title)) { found_tid = wins[wi].tid; was_min = wins[wi].minimized; break; }
                    if (found_tid) {
                        if (was_min) sys_win_minimize(found_tid, 0);
                        focused_tid = found_tid;
                        sys_win_focus(found_tid);
                    } else {
                        launch_app(i);
                    }
                    handled = 1;
                }
            }
            /* Teste de clique do topo para baixo (mesma ordem do desenho):
             * focada primeiro, depois as demais da mais recente p/ mais
             * antiga. Sem isto, clicar na janela de tras acertava a da
             * frente e ela nunca vinha para frente. */
            for (int pass = 0; pass < 2 && !handled; pass++)
            for (int i = nwin-1; i >= 0 && !handled; i--) {
                win_info_t *wn = &wins[i];
                if (wn->minimized) continue; /* janela oculta: sem cliques na decoracao */
                int focwn = (wn->tid == focused_tid);
                if ((pass == 1) == focwn) continue; /* passe 0: so a focada; passe 1: as demais */
                int hit = srv_title_hit(mx, my, wn->wx, wn->wy, wn->ww, wn->wh);
                /* Botao fechar (vermelho) */
                if (hit == 1) {
                    sys_kill(wn->tid);
                    if (focused_tid == wn->tid) focused_tid = 0;
                    handled = 1; break;
                }
                /* Botao minimizar (amarelo) */
                if (hit == 2) {
                    sys_win_minimize(wn->tid, 1);
                    if (focused_tid == wn->tid) focused_tid = 0;
                    handled = 1; break;
                }
                /* Botao maximizar (verde): maximiza na area util ou restaura */
                if (hit == 3) {
                    if (wn->maximized) {
                        sys_win_resize(wn->tid, wn->rx, wn->ry, wn->rw, wn->rh, 0);
                    } else {
                        { int mxx, myy, mw2, mh2; srv_maximize_rect(W, H, &mxx, &myy, &mw2, &mh2);
                          sys_win_resize(wn->tid, mxx, myy, mw2, mh2, 1); }
                    }
                    focused_tid = wn->tid; sys_win_focus(wn->tid);
                    handled = 1; break;
                }
                if (hit == 4 || hit == 5) {
                    focused_tid = wn->tid;
                    sys_win_focus(wn->tid);
                    /* Barra de titulo: duplo clique maximiza/restaura; simples arrasta */
                    if (hit == 5) {
                        static int last_title_tid = 0; static long last_title_tick = 0;
                        long now = sys_ticks();
                        if (wn->tid == last_title_tid && now - last_title_tick < 120) {
                            last_title_tid = 0; drag_tid = 0;
                            if (wn->maximized) {
                                sys_win_resize(wn->tid, wn->rx, wn->ry, wn->rw, wn->rh, 0);
                            } else {
                                { int mxx, myy, mw2, mh2; srv_maximize_rect(W, H, &mxx, &myy, &mw2, &mh2);
                                  sys_win_resize(wn->tid, mxx, myy, mw2, mh2, 1); }
                            }
                        } else {
                            last_title_tid = wn->tid; last_title_tick = now;
                            if (!wn->maximized) { drag_tid = wn->tid; drag_end_tid = 0; drag_dx = mx - wn->wx; drag_dy = my - wn->wy; drag_px = wn->wx; drag_py = wn->wy; drag_pw = wn->ww; drag_ph = wn->wh; }
                        }
                    }
                    handled = 1;
                }
            }
            if (handled) { last_mx = -999; }
        }
        /* Arrastar janela: enquanto o botao esquerdo estiver pressionado */
        if (drag_tid > 0) {
            if (!(mb & 1)) {
                drag_end_tid = drag_tid; /* frame final (uniao) na sequencia */
                drag_tid = 0;
            } else {
                for (int wi = 0; wi < nwin; wi++) if (wins[wi].tid == drag_tid) {
                    win_info_t *wn = &wins[wi];
                    int nwx, nwy;
                    srv_drag_clamp(mx, my, drag_dx, drag_dy, wn->ww, wn->wh, W, H, &nwx, &nwy);
                    if (nwx != wn->wx || nwy != wn->wy) {
                        wn->wx = nwx; wn->wy = nwy; wn->x = nwx + 1; wn->y = nwy + 34;
                        sys_win_move(drag_tid, nwx, nwy);
                    }
                    break;
                }
            }
        }
        /* Teclado: encaminha TODAS as teclas do frame para a janela focada;
         * sem foco: ESC sai do servidor, 1-4 abrem apps da dock */
        for (int ki = 0; ki < nkeys; ki++) {
            int key = keys[ki];
            if (focused_tid > 0) {
                int relx = mx, rely = my;
                for (int wi = 0; wi < nwin; wi++)
                    if (wins[wi].tid == focused_tid) { relx = mx - wins[wi].x; rely = my - wins[wi].y; break; }
                sys_win_push_event(focused_tid, 1, key, relx, rely, mb);
            } else if (key == 27) {
                /* ESC sem foco: nao-op (sys_exit aqui matava o
                 * compositor com ESC duplicado apos fechar janela) */
            } else if (key >= '1' && key <= '9') {
                int ai = key - '1'; if (ai < dyn_n) launch_app(ai);
            }
        }

        /* So redesenha se algo mudou: mouse, relogio, nº de janelas ou
         * alguma janela com conteudo sujo (dirty via winbuf).
         * Se so o mouse/relogio mudou, redesenha SO os retangulos
         * danificados (cursor velho+novo, relogio) com clip na fila:
         * o nucleo de render nao recompoe a tela inteira por frame. */
        /* Probe do cursor HW com RETENTATIVA: um retorno 0 no 1o frame
         * (plane ainda nao pronto/posicao inicial) prendia o servidor
         * em cursor SOFTWARE para sempre — e o fix anti-rastro forca
         * frame completo a cada passo nesse modo (>25% CPU ao mover). */
        if (hw_cursor <= 0) {
            static long last_probe_tick = 0;
            long now = sys_ticks();
            if (hw_cursor < 0 || now - last_probe_tick >= 100) {
                last_probe_tick = now;
                if (sys_cursor_set(mx, my) == 1) {
                    if (hw_cursor == 0) sys_write("[fx] cursor HW ativado (probe tardio ok)\n");
                    else if (hw_cursor < 0) sys_write("[fx] cursor HW ativo (plane CUR)\n");
                    hw_cursor = 1;
                } else if (hw_cursor < 0) {
                    hw_cursor = 0;
                    sys_write("[fx] cursor HW indisponivel na sondagem inicial — software ate ativar\n");
                }
            }
        }
        if (hw_cursor && (mx != last_mx || my != last_my)) sys_cursor_set(mx, my);
        if (theme_ok < 0)
            theme_ok = (bmp_present(THEME_TITLE_A) && bmp_present(THEME_WINBG_A)) ? 1 : 0;
        if (theme_bar < 0)
            theme_bar = (bmp_present(THEME_TOPBAR) && bmp_present(THEME_DOCK)) ? 1 : 0;
        if (wall_ok < 0)
            wall_ok = bmp_present(THEME_WALLPAPER) ? 1 : 0;
        /* Pre-aquece os caches de BMP do tema UMA vez: sem isso a
         * primeira abertura de janela paga decode+escala dentro do
         * desenho (sob gfx_lock) e o sistema engasga justo ao abrir. */
        static int prewarmed = 0;
        if (!prewarmed) {
            prewarmed = 1;
            if (wall_ok) fx_warm_bmp(THEME_WALLPAPER, W, H);
            if (theme_bar) {
                fx_warm_bmp(THEME_TOPBAR, W, TOPBAR_H);
                fx_warm_bmp(THEME_DOCK, dock_w + 2, DOCK_H + 2);
            }
            if (theme_ok) {
                fx_warm_bmp(THEME_WINBG_A, 902, 622);
                fx_warm_bmp(THEME_WINBG_I, 902, 622);
                fx_warm_bmp(THEME_TITLE_A, 900, 34);
                fx_warm_bmp(THEME_TITLE_I, 900, 34);
                fx_warm_bmp(THEME_WINBG_A, 342, 482);
                fx_warm_bmp(THEME_WINBG_I, 342, 482);
                fx_warm_bmp(THEME_TITLE_A, 340, 34);
                fx_warm_bmp(THEME_TITLE_I, 340, 34);
            }
            for (int i = 0; i < dyn_n; i++)
                if (dyn[i].icon[0]) fx_warm_bmp(dyn[i].icon, 44, 44);
        }

        int dmg_rects[20][4]; int ndmg = 1; int damage_only = 0;
        {
            static int drawn_nwin = -1;
            drive_scan(); /* marca drv_changed se a lista de USB mudou */
            int cur_sec = (int)(sys_ticks()/100);
            int any_dirty = 0;
            for (int wi = 0; wi < nwin; wi++) if (!wins[wi].minimized && wins[wi].dirty) any_dirty = 1;
            /* Hover da dock: slot sob o mouse agora x anterior. Com
             * cursor HW, mover o mouse nao suja mais o FB — sem isto
             * o efeito de hover nunca redesenhava ao entrar/sair.
             * hov_prev e' do loop e atualiza TODO ciclo (inclusive
             * nos que dormem): static aninhado so atualizava em frame
             * desenhado e a 1a entrada era tratada como init. */
            int hov_now = srv_dock_slot(mx, my, dock_x, dock_y, dyn_n);
            int hov_changed = (hov_now != hov_prev);
            if (hov_prev == -2) hov_changed = (hov_now >= 0);
            int hov_old = hov_prev;
            hov_prev = hov_now;
            int mouse_changed = (mb != last_mb) || hov_changed ||
                                (!hw_cursor && (mx != last_mx || my != last_my));
            int sec_changed = (cur_sec != last_sec);
            /* Throttle do drag (~50Hz): relatorios de mouse a 125Hz+
             * redesenhando a uniao inteira a cada um = CPU alta ao
             * arrastar. Posicoes intermediarias somem na uniao
             * anterior x atual do proximo frame desenhado. */
            if (drag_tid > 0) {
                static long last_drag_tick = -1000;
                long nowt = sys_ticks();
                int moved = 0;
                for (int wi = 0; wi < nwin; wi++) if (wins[wi].tid == drag_tid) {
                    moved = (wins[wi].wx != drag_px || wins[wi].wy != drag_py);
                    break;
                }
                if (moved) {
                    if (nowt - last_drag_tick < 2) continue; /* coalesce */
                    last_drag_tick = nowt;
                }
            }
            /* Throttle de cursor (~50Hz): pacote a 125Hz+ redesenhando
             * a cena a cada um saturava a CPU com apps abertos. Vale
             * mesmo com janela suja (atraso <=20ms imperceptivel);
             * clique/hover/tecla/drag nunca sao adiados. */
            if (mouse_changed && !hov_changed && mb == last_mb && nkeys == 0 &&
                drag_tid <= 0 && !menu_open && !drv_changed && !dock_force_full &&
                sys_ticks() - last_frame_tick < 2) {
                continue; /* coalesce: proximo wake desenha a posicao mais recente */
            }
            if (!any_dirty && drag_tid <= 0 && !menu_open && nwin == drawn_nwin &&
                !mouse_changed && !sec_changed && !drv_changed && !dock_force_full) {
                continue; /* dorme no proximo get_event bloqueante (topo do loop) */
            }
            /* Damage tambem p/ janelas sujas: recompõe so os retangulos
             * das janelas dirty (+mouse/relogio) em vez da tela inteira.
             * Drag, menu aberto, janela nova ou lista USB nova forcam
             * frame completo (geometria/estado de fundo mudou). */
            int ndirty = 0;
            for (int wi = 0; wi < nwin; wi++) if (!wins[wi].minimized && wins[wi].dirty) ndirty++;
            /* Cursor software: save/restore do fundo (abaixo) dispensa
             * frame completo por passo — o custo por movimento volta
             * a ser so a caixa do sprite (21% medido com completo). */
            /* Drag e menu aberto NAO forcavam frame completo no resto
             * do caminho: drag entra com a uniao anterior x atual e o
             * menu com seu retangulo proprio (abaixo) — antes cada
             * passo do arrastar/movimento redesenhava wallpaper +
             * todas as janelas (CPU alta e travamento percebido). */
            if (nwin == drawn_nwin && last_mx != -999 && !drv_changed && ndirty <= 6 && !dock_force_full) {
                damage_only = 1;
                ndmg = 0;
                /* Rect do cursor PRIMEIRO: se ndmg estourar (muitas
                 * janelas sujas + relogio + hover), o cursor nunca e'
                 * o cortado — trilha/fantasma garantido sem isto. */
                /* Sempre inclui a ultima posicao DESENHADA inteira
                 * (mesmo se o mouse nao moveu): garante apagar o
                 * cursor anterior antes de redesenhar — sem isto,
                 * salto grande entre frames deixa rastro/fantasma. */
                if (!hw_cursor && cur_drawn_x >= 0 && (mx != cur_drawn_x || my != cur_drawn_y)) {
                    int ox = cur_drawn_x, oy = cur_drawn_y;
                    int x0 = mx < ox ? mx : ox; if (x0 < 0) x0 = 0;
                    int y0 = my < oy ? my : oy; if (y0 < 0) y0 = 0;
                    int x1 = (mx > ox ? mx : ox) + CUR_W + 4; if (x1 > W) x1 = W;
                    int y1 = (my > oy ? my : oy) + CUR_H + 4; if (y1 > H) y1 = H;
                    dmg_rects[ndmg][0]=x0; dmg_rects[ndmg][1]=y0; dmg_rects[ndmg][2]=x1-x0; dmg_rects[ndmg][3]=y1-y0; ndmg++;
                } else if (!hw_cursor && cur_drawn_x < 0) {
                    /* primeiro frame: posicao atual entra inteira */
                    int x1 = mx + CUR_W + 4; if (x1 > W) x1 = W;
                    int y1 = my + CUR_H + 4; if (y1 > H) y1 = H;
                    if (mx >= 0 && my >= 0) { dmg_rects[ndmg][0]=mx; dmg_rects[ndmg][1]=my; dmg_rects[ndmg][2]=x1-mx; dmg_rects[ndmg][3]=y1-my; ndmg++; }
                }
                int skipped_occluded = 0;
                for (int wi = 0; wi < nwin && ndmg < 20; wi++) {
                    win_info_t *wn = &wins[wi];
                    if (wn->minimized || !wn->dirty) continue;
                    /* Coberta por janela desenhada depois? Nem entra no
                     * damage (dirty nunca limpa com blit pulado). */
                    if (wn->tid != focused_tid) {
                        int covered = 0;
                        for (int ej = 0; ej < nwin; ej++) {
                            win_info_t *w2 = &wins[ej];
                            if (ej == wi || w2->minimized) continue;
                            int w2foc = (w2->tid == focused_tid);
                            if (!w2foc && ej < wi) continue;
                            if (w2->wx-1 <= wn->wx-1 && w2->wy-1 <= wn->wy-1 &&
                                w2->wx+w2->ww+1 >= wn->wx+wn->ww+1 && w2->wy+w2->wh+1 >= wn->wy+wn->wh+1) { covered = 1; break; }
                        }
                        if (covered) { skipped_occluded = 1; continue; }
                    }
#ifdef TRIXIE_RS_SERVER
                    { int o[4]; if (rs_srv_win_damage_rect(wn->wx, wn->wy, wn->ww, wn->wh, W, H, o)) {
                          dmg_rects[ndmg][0]=o[0]; dmg_rects[ndmg][1]=o[1]; dmg_rects[ndmg][2]=o[2]; dmg_rects[ndmg][3]=o[3]; ndmg++; } }
#else
                    int x0 = wn->wx-1, y0 = wn->wy-1;
                    int x1 = wn->wx+wn->ww+1, y1 = wn->wy+wn->wh+1;
                    if (x0 < 0) x0 = 0; if (y0 < 0) y0 = 0;
                    if (x1 > W) x1 = W; if (y1 > H) y1 = H;
                    if (x1 > x0 && y1 > y0) { dmg_rects[ndmg][0]=x0; dmg_rects[ndmg][1]=y0; dmg_rects[ndmg][2]=x1-x0; dmg_rects[ndmg][3]=y1-y0; ndmg++; }
#endif
                }
                /* (rect do cursor ja reservado no inicio da lista) */
                if ((drag_tid > 0 || drag_end_tid > 0) && ndmg < 20) {
                    /* Uniao: rect desenhado anterior x atual da arrastada */
                    int dtid = drag_tid > 0 ? drag_tid : drag_end_tid;
                    for (int wi = 0; wi < nwin; wi++) if (wins[wi].tid == dtid) {
                        win_info_t *wn = &wins[wi];
#ifdef TRIXIE_RS_SERVER
                        { int o[4]; if (rs_srv_drag_damage_rect(wn->wx, wn->wy, wn->ww, wn->wh,
                                        drag_px, drag_py, drag_pw, drag_ph, W, H, o)) {
                              dmg_rects[ndmg][0]=o[0]; dmg_rects[ndmg][1]=o[1]; dmg_rects[ndmg][2]=o[2]; dmg_rects[ndmg][3]=o[3]; ndmg++; } }
#else
                        int x0 = wn->wx-1, y0 = wn->wy-1;
                        int x1 = wn->wx+wn->ww+1, y1 = wn->wy+wn->wh+1;
                        if (drag_px >= 0) {
                            if (drag_px-1 < x0) x0 = drag_px-1;
                            if (drag_py-1 < y0) y0 = drag_py-1;
                            if (drag_px+drag_pw+1 > x1) x1 = drag_px+drag_pw+1;
                            if (drag_py+drag_ph+1 > y1) y1 = drag_py+drag_ph+1;
                        }
                        if (x0 < 0) x0 = 0; if (y0 < 0) y0 = 0;
                        if (x1 > W) x1 = W; if (y1 > H) y1 = H;
                        if (x1 > x0 && y1 > y0) { dmg_rects[ndmg][0]=x0; dmg_rects[ndmg][1]=y0; dmg_rects[ndmg][2]=x1-x0; dmg_rects[ndmg][3]=y1-y0; ndmg++; }
#endif
                        break;
                    }
                }
                if (menu_open && ndmg < 20) {
                    /* Menu: retangulo inteiro (hover dos itens incluso) */
                    int menu_h2 = (dyn_n + 2) * 34 + 14;
                    int x0 = 7, y0 = TOPBAR_H+3, x1 = 7+222, y1 = TOPBAR_H+3+menu_h2;
                    if (x1 > W) x1 = W; if (y1 > H) y1 = H;
                    if (x1 > x0 && y1 > y0) { dmg_rects[ndmg][0]=x0; dmg_rects[ndmg][1]=y0; dmg_rects[ndmg][2]=x1-x0; dmg_rects[ndmg][3]=y1-y0; ndmg++; }
                }
                if (sec_changed && ndmg < 20) {
                    dmg_rects[ndmg][0]=W-62; dmg_rects[ndmg][1]=0; dmg_rects[ndmg][2]=62; dmg_rects[ndmg][3]=TOPBAR_H+2; ndmg++;
                }
                if (hov_changed) {
                    /* slots velho+novo entram no damage (desfaz/aplica hover) */
                    int slots2[2]; slots2[0]=hov_old; slots2[1]=hov_now;
                    for (int si2 = 0; si2 < 2; si2++) {
                        int sidx = slots2[si2];
                        if (sidx < 0 || sidx >= dyn_n || ndmg >= 20) continue;
#ifdef TRIXIE_RS_SERVER
                        { int o[4]; if (rs_srv_hover_damage_rect(sidx, dock_x, dock_y, W, H, o)) {
                              dmg_rects[ndmg][0]=o[0]; dmg_rects[ndmg][1]=o[1]; dmg_rects[ndmg][2]=o[2]; dmg_rects[ndmg][3]=o[3]; ndmg++; } }
#else
                        int hsx = dock_x + 6 + sidx*SLOT_W;
                        int hscx = hsx + SLOT_W/2;
                        int hscy = dock_y + DOCK_H/2;
                        int hx = hscx - 28, hy = hscy - 28, hw2 = 56, hh2 = 56; /* anel 56x56 centrado */
                        if (hx < 0) hx = 0; if (hy < 0) hy = 0;
                        if (hx+hw2 > W) hw2 = W-hx; if (hy+hh2 > H) hh2 = H-hy;
                        if (hw2 > 0 && hh2 > 0) { dmg_rects[ndmg][0]=hx; dmg_rects[ndmg][1]=hy; dmg_rects[ndmg][2]=hw2; dmg_rects[ndmg][3]=hh2; ndmg++; }
#endif
                    }
                }
                if (!ndmg) { damage_only = 0; if (skipped_occluded) continue; /* so tinha suja coberta: nada visivel */ }
            }
            drawn_nwin = nwin;
            dock_force_full = 0;
            last_frame_tick = sys_ticks();
            last_mx = mx; last_my = my; last_mb = mb; last_sec = cur_sec;
            if (drag_tid > 0 || drag_end_tid > 0) /* anterior p/ a uniao do proximo frame */
                for (int wi = 0; wi < nwin; wi++) if (wins[wi].tid == (drag_tid > 0 ? drag_tid : drag_end_tid)) {
                    drag_px = wins[wi].wx; drag_py = wins[wi].wy;
                    drag_pw = wins[wi].ww; drag_ph = wins[wi].wh;
                    break;
                }
            if (drag_end_tid > 0 && drag_tid <= 0) drag_end_tid = 0; /* uniao do fim desenhada */
        }

        /* Funde retangulos sobrepostos: cada pass redesenha
         * wallpaper + todas as janelas que cruzam o rect, logo
         * N passes sobrepostos = N x o custo por frame. */
        if (damage_only && ndmg > 1) {
            for (int i = 0; i < ndmg; i++) {
                for (int j = i + 1; j < ndmg; ) {
                    int *a = dmg_rects[i], *b = dmg_rects[j];
                    if (a[0] <= b[0] + b[2] && b[0] <= a[0] + a[2] &&
                        a[1] <= b[1] + b[3] && b[1] <= a[1] + a[3]) {
                        int x0 = a[0] < b[0] ? a[0] : b[0];
                        int y0 = a[1] < b[1] ? a[1] : b[1];
                        int x1 = a[0] + a[2] > b[0] + b[2] ? a[0] + a[2] : b[0] + b[2];
                        int y1 = a[1] + a[3] > b[1] + b[3] ? a[1] + a[3] : b[1] + b[3];
                        a[0] = x0; a[1] = y0; a[2] = x1 - x0; a[3] = y1 - y0;
                        ndmg--;
                        for (int k = 0; k < 4; k++) dmg_rects[j][k] = dmg_rects[ndmg][k];
                    } else j++;
                }
            }
        }

        for (int dmg_i = 0; dmg_i < (damage_only ? ndmg : 1); dmg_i++) {
        int drx=0, dry=0, drw=0, drh=0;
        if (damage_only) { drx=dmg_rects[dmg_i][0]; dry=dmg_rects[dmg_i][1]; drw=dmg_rects[dmg_i][2]; drh=dmg_rects[dmg_i][3]; fx_set_clip(&desk,drx,dry,drw,drh); }

        /* Papel de parede: arte do mascote (tema) ou gradiente.
         * Pula se o rect esta todo sob o interior opaco da focada. */
        { int wall_covered = 0;
          if (damage_only) for (int wi = 0; wi < nwin; wi++) {
              win_info_t *w2 = &wins[wi];
              if (w2->tid == focused_tid && !w2->minimized &&
                  drx >= w2->wx-1+12 && dry >= w2->wy-1+12 &&
                  drx+drw <= w2->wx+w2->ww+1-12 && dry+drh <= w2->wy+w2->wh+1-12) { wall_covered = 1; break; }
          }
          if (!wall_covered) {
        if (wall_ok) {
            fx_draw_bmp_scaled(&desk,THEME_WALLPAPER, 0, 0, W, H, 0);
        } else {
            for (int y = 0; y < H; y += 8) {
                int t = H ? (y * 255 / H) : 0;
                uint32_t r = 26 - (t >> 4);
                uint32_t g = 35 - (t >> 4);
                uint32_t b = 64 - (t >> 3);
                uint32_t col = (r<<16) | (g<<8) | b;
                int bh = H - y < 8 ? H - y : 8;
                if (damage_only && (y+8<=dry || y>=dry+drh)) continue; /* banda fora do damage */
                fx_fill(&desk,0, y, W, bh, col);
            }
        }
          }
        }

        /* Barra superior (fina): tema do HD ou fills vetoriais */
        if (!damage_only || dry < TOPBAR_H) {
        if (theme_bar) fx_draw_bmp_scaled(&desk,THEME_TOPBAR, 0, 0, W, TOPBAR_H, 0);
        else {
            fx_fill(&desk,0, 0, W, TOPBAR_H, 0x101216);
            fx_fill(&desk,0, TOPBAR_H-1, W, 1, 0x2E3440);
        }
        put_str(14, 4, "TrixieOS", 0xF2F5F8, 0x101216);
        char clk[6]; { long ws = sys_wall_seconds(); fmt_clock(clk, ws > 0 ? (uint32_t)ws : (uint32_t)(sys_ticks()/100)); }
        fill_rounded(W-62, 3, 54, TOPBAR_H-6, 6, 0x1A1E26);
        put_str((int)W-52, 4, clk, 0xECECEC, 0x1A1E26);
        }

        /* Dispositivos USB presentes: atalho na area de trabalho */
        for (int di = 0; di < ndrv; di++) {
            if (damage_only) {
                int ix = W - 84, iy = TOPBAR_H + 18 + di*90;
                if (ix+56<=drx || ix>=drx+drw || iy+60<=dry || iy>=dry+drh) continue;
            }
            draw_drive_icon(di, W);
        }

        /* Area de trabalho: programas so na dock; so midia USB aparece aqui */

        /* Janelas dos apps: decoracao (server-side) + conteudo via win_blit.
         * Janela focada desenhada por ultimo (fica por cima das outras). */
        for (int pass = 0; pass < 2; pass++)
        for (int i = 0; i < nwin; i++) {
            win_info_t *wn = &wins[i];
            if (wn->minimized) continue; /* minimizada: nao desenha (ponto na dock fica) */
            int foc = (wn->tid == focused_tid);
            if ((pass == 0) == foc) continue; /* passe 0: nao-focadas; passe 1: focada */
            if (damage_only && (wn->wx+wn->ww+1<=drx || wn->wx-1>=drx+drw || wn->wy+wn->wh+1<=dry || wn->wy-1>=dry+drh)) continue; /* fora do damage: nem decoracao nem blit */
            if (!foc) {
                /* Totalmente coberta por janela desenhada depois? Pula. */
                int covered = 0;
                for (int j = 0; j < nwin; j++) {
                    win_info_t *w2 = &wins[j];
                    if (j == i || w2->minimized) continue;
                    int w2foc = (w2->tid == focused_tid);
                    if (!w2foc && j < i) continue;
                    if (w2->wx-1 <= wn->wx-1 && w2->wy-1 <= wn->wy-1 &&
                        w2->wx+w2->ww+1 >= wn->wx+wn->ww+1 && w2->wy+w2->wh+1 >= wn->wy+wn->wh+1) { covered = 1; break; }
                }
                if (covered) continue;
            }
            if (theme_ok) {
                /* Tema do HD: fundo+borda e titlebar de BMP cacheado */
                fx_draw_bmp_scaled(&desk,foc ? THEME_WINBG_A : THEME_WINBG_I,
                                    wn->wx-1, wn->wy-1, wn->ww+2, wn->wh+2, 0);
                fx_draw_bmp_scaled(&desk,foc ? THEME_TITLE_A : THEME_TITLE_I,
                                    wn->wx, wn->wy, wn->ww, 34, 0);
            } else {
                /* Moldura completa atras do conteudo */
                fill_rounded(wn->wx-1, wn->wy-1, wn->ww+2, wn->wh+2, 10, foc ? 0x4A5565 : 0x2E3440);
                /* Fundo com cantos arredondados de verdade (transparente nos cantos) */
                fill_rounded(wn->wx, wn->wy, wn->ww, wn->wh, 9, foc ? 0x1F2125 : 0x1A1D24);
                /* Barra de titulo (topo arredondado, base reta) */
                fill_rounded(wn->wx, wn->wy, wn->ww, 34, 9, foc ? 0x2B3444 : 0x20242C);
                fx_fill(&desk,wn->wx, wn->wy+9, wn->ww, 25, foc ? 0x2B3444 : 0x20242C);
            }
            /* Botoes de janela (fechar/minimizar/maximizar) */
            fill_rounded(wn->wx+10, wn->wy+9, 14, 14, 7, 0xFF5F57);
            fill_rounded(wn->wx+28, wn->wy+9, 14, 14, 7, 0xFEBC2E);
            fill_rounded(wn->wx+46, wn->wy+9, 14, 14, 7, 0x28C840);
            put_str(wn->wx+68, wn->wy+9, wn->title, foc ? 0xFFFFFF : 0x9AA6B5, foc ? 0x2B3444 : 0x20242C);
            /* Conteudo do app. Em pass de damage, liga o clip do
             * KERNEL ao redor do blit: o fx_set_clip mapeado e' so'
             * local a lib e o win_blit copiava a janela INTEIRA a
             * cada pass clipado (custo por movimento/drag). */
            if (damage_only) sys_fb_set_clip(drx, dry, drw, drh);
            fx_commit_window(wn->tid);
            if (damage_only) sys_fb_reset_clip();
        }

        /* Dock menor com cantos arredondados + borda: tema ou vetorial */
        if (!damage_only || (drx < dock_x-1+dock_w+2 && drx+drw > dock_x-1 && dry < dock_y-1+DOCK_H+2 && dry+drh > dock_y-1)) {
        if (theme_bar) fx_draw_bmp_scaled(&desk,THEME_DOCK, dock_x-1, dock_y-1, dock_w+2, DOCK_H+2, 0);
        else {
            fill_rounded(dock_x-1, dock_y-1, dock_w+2, DOCK_H+2, 15, 0x3A4352);
            fill_rounded(dock_x, dock_y, dock_w, DOCK_H, 14, 0x141821);
        }
        for (int i = 0; i < dyn_n; i++) {
            int sx = dock_x + 6 + i*SLOT_W;
            /* Geometria unica derivada do CENTRO do slot (simetria
             * exata): centro do slot -> centro do icone e do anel.
             * Icone 44x44; anel 56x56 (6px de respiro por lado). */
            int scx = sx + SLOT_W/2;
            int scy = dock_y + DOCK_H/2;
            int ix = scx - 22;
            int iy = scy - 22;
            int hov = (mx >= sx && mx < sx+SLOT_W && my >= dock_y && my < dock_y+DOCK_H);
            if (hov) {
                fill_rounded(scx - 28, scy - 28, 56, 56, 14, 0x232936);
                static int last_hov_log = -2;
                if (last_hov_log != i) {
                    last_hov_log = i;
                    char nb[64]; int p = 0;
                    const char *pfx = "[fx] hover icone=";
                    for (const char *q = pfx; *q; q++) nb[p++] = *q;
                    { char t[8]; int j = 0; int v = i; if (!v) t[j++] = '0'; else { char u[8]; int k = 0; while (v) { u[k++] = '0' + v % 10; v /= 10; } while (k) t[j++] = u[--k]; } t[j] = 0; for (int k2 = 0; t[k2]; k2++) nb[p++] = t[k2]; }
                    const char *sfx = " rect=";
                    for (const char *q = sfx; *q; q++) nb[p++] = *q;
                    { char t[16]; int j = 0; int v = scx - 28; char u[8]; int k = 0; if (!v) u[k++] = '0'; else { while (v) { u[k++] = '0' + v % 10; v /= 10; } } while (k) t[j++] = u[--k]; t[j] = 0; for (int k2 = 0; t[k2]; k2++) nb[p++] = t[k2]; }
                    nb[p++] = ','; nb[p++] = ' ';
                    { char t[16]; int j = 0; int v = scy - 28; char u[8]; int k = 0; if (!v) u[k++] = '0'; else { while (v) { u[k++] = '0' + v % 10; v /= 10; } } while (k) t[j++] = u[--k]; t[j] = 0; for (int k2 = 0; t[k2]; k2++) nb[p++] = t[k2]; }
                    nb[p++] = '\n'; nb[p] = 0;
                    sys_write(nb);
                }
            }
            if (!damage_only || (ix+44>drx && ix<drx+drw && iy+44>dry && iy<dry+drh)) draw_app_icon(i, ix, iy, hov);
            /* Pontinho embaixo do ícone quando o app está aberto */
            int rodando = 0;
            for (int wi = 0; wi < nwin; wi++) if (seqs2(wins[wi].title, dyn[i].title)) rodando = 1;
            if (rodando) fill_rounded(sx + SLOT_W/2 - 3, dock_y + DOCK_H - 9, 6, 6, 3, 0xE8EDF3);
        }
        } // dock intersecta o rect

        /* Menu do botao TrixieOS (por cima de tudo, menos o cursor) */
        if (menu_open) {
            int mn = dyn_n + 2;
            int menu_h = mn * 34 + 14;
            fill_rounded(7, TOPBAR_H+3, 222, menu_h, 12, 0x3A4352);
            fill_rounded(8, TOPBAR_H+4, 220, menu_h-2, 11, 0x141821);
            { static const uint32_t mtile[4] = {0x2B7FFF, 0x34C759, 0xFF6B4A, 0x1E1E24};
              for (int i = 0; i < mn; i++) {
                int iy = TOPBAR_H + 10 + i*34;
                const char *label = (i < dyn_n) ? dyn[i].title : (i == dyn_n ? "Reiniciar" : "Desligar");
                if (mx >= 8 && mx < 228 && my >= iy && my < iy+34)
                    fill_rounded(12, iy+2, 212, 30, 8, 0x232936);
                if (i < dyn_n) {
                    if (!(dyn[i].icon[0] && fx_draw_bmp_scaled(&desk,dyn[i].icon, 16, iy+3, 28, 28, 7) == 0)) {
                        fill_rounded(16, iy+3, 28, 28, 8, mtile[i&3]);
                        char ini[2]; ini[0]=label[0]; ini[1]=0;
                        put_str(26, iy+9, ini, 0xFFFFFF, mtile[i&3]);
                    }
                }
                put_str(56, iy+9, label, 0xE8EDF3, 0x141821);
              } }
        }

        if (damage_only) fx_reset_clip(&desk);
        } /* fim dos passes de damage */

        if (!hw_cursor) {
            /* Save/restore DEPOIS dos passes (ordem do compositor):
             * os passes ja redesenharam o fundo clipado; restaurar a
             * caixa antiga por cima deles ressuscitaria fundo velho
             * (fantasma). Correto: so salvar o fundo NOVO (pos-passes)
             * e desenhar o sprite; a caixa antiga ja foi redesenhada
             * pelos passes via rect velho->novo (reservado primeiro).
             * O restore entra apenas se o rect nao cobriu a antiga. */
            int rect_cobriu_antiga = 0;
            if (damage_only && cur_drawn_x >= 0) {
                for (int ri = 0; ri < ndmg; ri++) {
                    int rx = dmg_rects[ri][0], ry = dmg_rects[ri][1];
                    int rw = dmg_rects[ri][2], rh = dmg_rects[ri][3];
                    if (cur_drawn_x >= rx && cur_drawn_y >= ry &&
                        cur_drawn_x + CUR_W + 4 <= rx + rw &&
                        cur_drawn_y + CUR_H + 4 <= ry + rh) { rect_cobriu_antiga = 1; break; }
                }
            }
            if (!rect_cobriu_antiga && cur_drawn_x >= 0 && (mx != cur_drawn_x || my != cur_drawn_y))
                cursor_restore_under(cur_drawn_x, cur_drawn_y);
            cursor_save_under(mx, my);
            /* Uniao velho->novo no PENDING (present so copia o bbox). */
            if (cur_drawn_x >= 0) {
                int ux0 = mx < cur_drawn_x ? mx : cur_drawn_x;
                int uy0 = my < cur_drawn_y ? my : cur_drawn_y;
                int ux1 = (mx > cur_drawn_x ? mx : cur_drawn_x) + CUR_W + 4;
                int uy1 = (my > cur_drawn_y ? my : cur_drawn_y) + CUR_H + 4;
                fx_damage(&desk, ux0, uy0, ux1-ux0, uy1-uy0);
            }
            draw_cursor(mx, my); /* HW: CUR_POS ja atualizado acima */
            cur_drawn_x = mx; cur_drawn_y = my;
        }
        drv_changed = 0;
        fx_present(&desk);
        /* Sem sleep: o proximo ciclo bloqueia em sys_get_event_to
         * (evento ou 1000ms). Ritmo de frame vem dos eventos. */
    }
}
