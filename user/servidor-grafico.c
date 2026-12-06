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
#include "sys.h"

static int slen2(const char *s){ int n=0; while(s && s[n]) n++; return n; }
static void put_str(int x,int y,const char*s,uint32_t fg,uint32_t bg){ sys_text(x,y,s,fg,bg); }

static int isqrt_int(int v){ int r=0; while((r+1)*(r+1)<=v) r++; return r; }

/* Retangulo de cantos arredondados (raio r) desenhado linha a linha */
static void fill_rounded(int x,int y,int w,int h,int r,uint32_t col){
    if (r > w/2) r = w/2;
    if (r > h/2) r = h/2;
    for (int row = 0; row < h; row++) {
        int inset = 0;
        if (row < r) {
            int dy = r - row;
            inset = r - isqrt_int(r*r - dy*dy);
        } else if (row >= h - r) {
            int dy = row - (h - r - 1);
            inset = r - isqrt_int(r*r - dy*dy);
        }
        if (w - 2*inset > 0) sys_fill(x+inset, y+row, w-2*inset, 1, col);
    }
}

/* Cursor Win11 redesenhado direito: poligono da seta rasterizado com
 * supersampling 2x2 por pixel (bordas suaves em cinza, sem blocos).
 * - Exterior: sombra suave deslocada (+2,+3)
 * - Contorno: preto, afinando com a cobertura da amostra
 * - Interior: branco, com cobertura nas bordas internas
 * Coordenadas fixas x8 para precisao subpixel. */
typedef struct { int x, y; } pt_t;
static const pt_t CUR_POLY[] = { /* escala normal (px), cursor ~13x23, cauda fina */
    {0,0}, {0,17}, {5,13}, {8,23}, {11,22}, {7,14}, {13,14}
};
#define CUR_POLY_N 7
#define CUR_CX 6
#define CUR_CY 12

static int cur_in_poly(int px8, int py8, int shrink){
    int inside = 0;
    for (int e = 0; e < CUR_POLY_N; e++) {
        pt_t a = CUR_POLY[e], b = CUR_POLY[(e+1)%CUR_POLY_N];
        int ax = a.x*8, ay = a.y*8, bx = b.x*8, by = b.y*8;
        if (shrink) { /* encolhe em direcao ao centroide (~12%) */
            ax = CUR_CX*8 + (ax - CUR_CX*8) * 7 / 8;
            ay = CUR_CY*8 + (ay - CUR_CY*8) * 7 / 8;
            bx = CUR_CX*8 + (bx - CUR_CX*8) * 7 / 8;
            by = CUR_CY*8 + (by - CUR_CY*8) * 7 / 8;
        }
        if ((ay > py8) != (by > py8)) {
            int xin8 = ax + (py8 - ay) * (bx - ax) / (by - ay);
            if (px8 < xin8) inside = !inside;
        }
    }
    return inside;
}

static void draw_cursor(int mx,int my){
    /* Sombra + seta: duas passadas (sombra deslocada, seta por cima) */
    for (int pass = 0; pass < 2; pass++) {
        int dx = pass ? 0 : 1, dy = pass ? 0 : 2;
        for (int y = 0; y < 24; y++) {
            for (int x = 0; x < 15; x++) {
                int cov_o = 0, cov_i = 0;
                for (int sy = 0; sy < 2; sy++)
                    for (int sx = 0; sx < 2; sx++) {
                        int px8 = x*8 + (sx ? 6 : 2);
                        int py8 = y*8 + (sy ? 6 : 2);
                        if (cur_in_poly(px8, py8, 0)) cov_o++;
                        if (cur_in_poly(px8, py8, 1)) cov_i++;
                    }
                uint32_t col = 0;
                if (pass == 0) { /* sombra: escurece conforme cobertura */
                    static const uint32_t sh[5] = {0, 0x1B2534, 0x141D29, 0x0C121C, 0x05070A};
                    if (cov_o) col = sh[cov_o];
                } else if (cov_i > 0) { /* interior branco */
                    static const uint32_t wh[5] = {0, 0x707070, 0xB8B8B8, 0xE8E8E8, 0xFFFFFF};
                    col = wh[cov_i];
                } else if (cov_o > 0) { /* contorno preto com AA */
                    static const uint32_t bl[5] = {0, 0x808080, 0x555555, 0x2A2A2A, 0x000000};
                    col = bl[cov_o];
                }
                if (col) sys_put_pixel(mx+dx+x, my+dy+y, col);
            }
        }
    }
}

typedef struct { const char *path; const char *title; } dock_app_t;
static const dock_app_t DOCK[] = {
    {"/aplicativos/Arquivos/bin/arquivos",       "Arquivos"},
    {"/aplicativos/Calculadora/bin/calculadora", "Calculadora"},
    {"/aplicativos/Bloco de Notas/bin/editor",   "Bloco de Notas"},
    {"/aplicativos/Terminal/bin/terminal",       "Terminal"},
};
#define DOCK_N 4
#define SLOT_W 60
#define DOCK_H 64
#define TOPBAR_H 24

/* Icone procedural: tile arredondado colorido + glifo branco grande do app */
static void draw_app_icon(int idx, int x, int y, int hov){
    static const uint32_t tile[4] = {0x2B7FFF, 0x34C759, 0xFF6B4A, 0x1E1E24};
    uint32_t base = hov ? 0x3A3F4A : tile[idx&3];
    fill_rounded(x, y, 44, 44, 11, base);
    if (idx == 0) {
        sys_fill(x+8,  y+13, 14, 5, 0xFFFFFF);
        sys_fill(x+7,  y+17, 30, 21, 0xFFFFFF);
        sys_fill(x+12, y+22, 20, 11, 0xBFE0FF);
    } else if (idx == 1) {
        sys_fill(x+9,  y+8,  26, 10, 0xFFFFFF);
        sys_fill(x+12, y+11, 17, 4, 0x1E1E24);
        for (int r = 0; r < 3; r++)
            for (int c = 0; c < 3; c++)
                sys_fill(x+10+c*9, y+23+r*7, 6, 5, 0xFFFFFF);
    } else if (idx == 2) {
        fill_rounded(x+12, y+6, 21, 33, 3, 0xFFFFFF);
        sys_fill(x+16, y+6, 2, 33, 0xFF6B4A);
        sys_fill(x+20, y+12, 10, 2, 0x9AA0A6);
        sys_fill(x+20, y+18, 10, 2, 0x9AA0A6);
        sys_fill(x+20, y+24, 10, 2, 0x9AA0A6);
        sys_fill(x+20, y+30, 8, 2, 0x9AA0A6);
    } else {
        for (int k = 0; k < 7; k++) {
            sys_put_pixel(x+11+k, y+15+k, 0x7EE787);
            sys_put_pixel(x+12+k, y+15+k, 0x7EE787);
            sys_put_pixel(x+11+k, y+29-k, 0x7EE787);
            sys_put_pixel(x+12+k, y+29-k, 0x7EE787);
        }
        sys_fill(x+22, y+28, 13, 3, 0x7EE787);
    }
}

static void fmt_clock(char out[6], uint32_t sec){
    uint32_t hh = (sec/3600)%24, mm = (sec/60)%60;
    out[0]='0'+hh/10; out[1]='0'+hh%10; out[2]=':';
    out[3]='0'+mm/10; out[4]='0'+mm%10; out[5]=0;
}

static int launch_app(int i){
    /* Abre em JANELA (winbuf). Retorna tid via win_list (ultima janela). */
    return sys_launch_gui(DOCK[i].path, DOCK[i].title) == 0 ? 0 : -1;
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb);
    int W = (int)fb.w, H = (int)fb.h;
    if (W <= 0 || H <= 0) { W = 800; H = 600; }

    int mx = W/2, my = H/2, mb = 0, prev_mb = 0;
    int dock_w = DOCK_N * SLOT_W + 12;
    int dock_x = (W - dock_w) / 2;
    int dock_y = H - DOCK_H - 10;
    int focused_tid = 0;
    int last_mx = -999, last_my = -999, last_mb = -999, last_sec = -999, last_nwin = -1;
    win_info_t wins[8];

    for (;;){
        /* Eventos: mouse absoluto + teclado.
         * get_event preenche mx/my/mb mesmo quando retorna 0 - do-while
         * garante atualizar o mouse todo frame. Antes do primeiro pacote
         * o kernel reporta (0,0): mantem o centro ate mexer de verdade. */
        app_event_t ev; int key = 0; long eret;
        static int have_pos = 0;
        do {
            eret = sys_get_event(&ev);
            if (have_pos || ev.mx != 0 || ev.my != 0) { mx = ev.mx; my = ev.my; have_pos = 1; }
            mb = ev.mb;
            if (ev.type == 1) key = ev.key;
        } while (eret == 1);
        if (key == 27) sys_exit(); /* ESC sai do servidor */
        if (mx < 0) mx = 0; if (my < 0) my = 0;
        if (mx >= W) mx = W-1; if (my >= H) my = H-1;

        /* Lista de janelas (compositor) - em idle, consulta menos
         * frequentemente para reduzir syscalls/sem preempcoes a toa */
        static int win_poll_cnt = 0;
        static int last_nwin = 0;
        int nwin;
        if (last_nwin > 0 || (win_poll_cnt++ & 15) == 0) {
            nwin = (int)sys_win_list(wins, 8);
            if (nwin < 0) nwin = 0;
            last_nwin = nwin;
        } else {
            nwin = last_nwin;
        }

        /* Cliques: icone desktop/dock abre janela; janela foca; bolinha fecha */
        int click = (mb & 1) && !(prev_mb & 1);
        prev_mb = mb;
        if (click) {
            int handled = 0;
            for (int i = 0; i < DOCK_N && !handled; i++) {
                int ix = 16, iy = TOPBAR_H + 16 + i*76;
                if (mx >= ix && mx < ix+52 && my >= iy && my < iy+66) {
                    launch_app(i); handled = 1;
                }
            }
            for (int i = 0; i < DOCK_N && !handled; i++) {
                int sx = dock_x + 6 + i*SLOT_W;
                if (mx >= sx && mx < sx+SLOT_W && my >= dock_y && my < dock_y+DOCK_H) {
                    launch_app(i); handled = 1;
                }
            }
            for (int i = nwin-1; i >= 0 && !handled; i--) {
                win_info_t *wn = &wins[i];
                if (wn->tid != focused_tid) { /* clique em janela nao focada foca */ }
                /* Botao fechar (vermelho) */
                if (mx >= wn->wx+10 && mx < wn->wx+24 && my >= wn->wy+8 && my < wn->wy+24) {
                    sys_kill(wn->tid);
                    if (focused_tid == wn->tid) focused_tid = 0;
                    handled = 1; break;
                }
                if (mx >= wn->wx && mx < wn->wx+wn->ww && my >= wn->wy && my < wn->wy+wn->wh) {
                    focused_tid = wn->tid;
                    sys_win_focus(wn->tid);
                    handled = 1;
                }
            }
            if (handled) { last_mx = -999; }
        }
        /* Atalhos 1-4 abrem apps da dock */
        if (key >= '1' && key <= '4') launch_app(key - '1');

        /* So redesenha se algo mudou (janelas sempre redesenham: conteudo vivo) */
        {
            int cur_sec = (int)(sys_ticks()/100);
            if (nwin == 0 && mx == last_mx && my == last_my && mb == last_mb && cur_sec == last_sec) {
                sys_sleep(16);
                continue;
            }
            last_mx = mx; last_my = my; last_mb = mb; last_sec = cur_sec;
        }

        /* Papel de parede: gradiente vertical suave (bandas de 8px) */
        for (int y = 0; y < H; y += 8) {
            int t = H ? (y * 255 / H) : 0;
            uint32_t r = 26 - (t >> 4);
            uint32_t g = 35 - (t >> 4);
            uint32_t b = 64 - (t >> 3);
            uint32_t col = (r<<16) | (g<<8) | b;
            int bh = H - y < 8 ? H - y : 8;
            sys_fill(0, y, W, bh, col);
        }

        /* Barra superior (fina) */
        sys_fill(0, 0, W, TOPBAR_H, 0x101216);
        sys_fill(0, TOPBAR_H-1, W, 1, 0x2E3440);
        put_str(14, 4, "TrixieOS", 0xF2F5F8, 0x101216);
        char clk[6]; fmt_clock(clk, (uint32_t)(sys_ticks()/100));
        fill_rounded(W-62, 3, 54, TOPBAR_H-6, 6, 0x1A1E26);
        put_str((int)W-52, 4, clk, 0xECECEC, 0x1A1E26);

        /* Icones na area de trabalho */
        for (int i = 0; i < DOCK_N; i++) {
            int ix = 16, iy = TOPBAR_H + 16 + i*76;
            int hovd = (mx >= ix && mx < ix+52 && my >= iy && my < iy+66);
            draw_app_icon(i, ix+4, iy, hovd);
            int lw = slen2(DOCK[i].title) * 8;
            int lx = ix + 26 - lw/2;
            if (lx < 6) lx = 6;
            fill_rounded(lx-4, iy+47, lw+8, 18, 8, 0x101216);
            put_str(lx, iy+48, DOCK[i].title, 0xFFFFFF, 0x101216);
        }

        /* Janelas dos apps: decoracao (server-side) + conteudo via win_blit */
        for (int i = 0; i < nwin; i++) {
            win_info_t *wn = &wins[i];
            int foc = (wn->tid == focused_tid);
            /* Moldura completa atras do conteudo */
            fill_rounded(wn->wx-1, wn->wy-1, wn->ww+2, wn->wh+2, 10, foc ? 0x4A5565 : 0x2E3440);
            sys_fill(wn->wx, wn->wy, wn->ww, wn->wh, foc ? 0x1F2125 : 0x1A1D24);
            /* Barra de titulo */
            sys_fill(wn->wx, wn->wy, wn->ww, 34, foc ? 0x2B3444 : 0x20242C);
            /* Botoes de janela (fechar/minimizar/maximizar) */
            fill_rounded(wn->wx+10, wn->wy+9, 14, 14, 7, 0xFF5F57);
            fill_rounded(wn->wx+28, wn->wy+9, 14, 14, 7, 0xFEBC2E);
            fill_rounded(wn->wx+46, wn->wy+9, 14, 14, 7, 0x28C840);
            put_str(wn->wx+68, wn->wy+9, wn->title, foc ? 0xFFFFFF : 0x9AA6B5, foc ? 0x2B3444 : 0x20242C);
            /* Conteudo do app */
            sys_win_blit(wn->tid);
        }

        /* Dock menor com cantos arredondados + borda */
        fill_rounded(dock_x-1, dock_y-1, dock_w+2, DOCK_H+2, 15, 0x3A4352);
        fill_rounded(dock_x, dock_y, dock_w, DOCK_H, 14, 0x141821);
        for (int i = 0; i < DOCK_N; i++) {
            int sx = dock_x + 6 + i*SLOT_W;
            int ix = sx + (SLOT_W - 44)/2;
            int iy = dock_y + (DOCK_H - 44)/2;
            int hov = (mx >= sx && mx < sx+SLOT_W && my >= dock_y && my < dock_y+DOCK_H);
            if (hov) fill_rounded(sx+2, dock_y+4, SLOT_W-4, DOCK_H-8, 10, 0x232936);
            draw_app_icon(i, ix, iy, hov);
        }

        draw_cursor(mx, my);
        sys_present();
        sys_sleep(8);
    }
}
