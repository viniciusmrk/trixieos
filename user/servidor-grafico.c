/* Servidor Grafico do TrixieOS (fica no HD/USB, nao no kernel)
 *
 * Desenha a area de trabalho usando apenas syscalls:
 *  - fb_info/fill/rect/text/present : framebuffer
 *  - get_event                     : mouse (USB/PS2) + teclado
 *  - exec/waitpid                  : abre apps do disco em tela cheia
 *
 * O kernel fornece drivers (AHCI/USB/PS2/framebuffer) e syscalls.
 * Desktop, dock e cursor vivem aqui, como um servidor grafico simples.
 */
#include "sys.h"

static int slen2(const char *s){ int n=0; while(s && s[n]) n++; return n; }
static void put_str(int x,int y,const char*s,uint32_t fg,uint32_t bg){ sys_text(x,y,s,fg,bg); }

/* Cursor seta branca estilo Windows 11: contorno preto 1px + preenchimento branco.
   X = contorno, W = branco, espaco = transparente. Ponta no canto superior esquerdo. */
static const char *CURSOR_ROWS[] = {
    "X",
    "XX",
    "XWX",
    "XWWX",
    "XWWWX",
    "XWWWWX",
    "XWWWWWX",
    "XWWWWWWX",
    "XWWWWWWWX",
    "XWWWWWWWXX",
    "XWWWWWXXXX",
    "XWWX XWX",
    "XWX   XWX",
    "XX     X",
    "X      X",
    "       X",
};
#define CURSOR_H 16
static void draw_cursor(int mx,int my){
    for (int r = 0; r < CURSOR_H; r++){
        for (int c = 0; CURSOR_ROWS[r][c]; c++){
            char ch = CURSOR_ROWS[r][c];
            if (ch == 'X') sys_put_pixel(mx+c, my+r, 0x000000);
            else if (ch == 'W') sys_put_pixel(mx+c, my+r, 0xFFFFFF);
        }
    }
}

typedef struct { const char *path; const char *title; const char *icon; } dock_app_t;
static const dock_app_t DOCK[] = {
    {"/aplicativos/Arquivos/bin/arquivos",       "Arquivos",       "/system/icons/files.bmp"},
    {"/aplicativos/Calculadora/bin/calculadora", "Calculadora",    "/system/icons/calculator.bmp"},
    {"/aplicativos/Bloco de Notas/bin/editor",   "Bloco de Notas", "/system/icons/editor.bmp"},
    {"/aplicativos/Terminal/bin/terminal",       "Terminal",       "/system/icons/terminal.bmp"},
};
#define DOCK_N 4
#define ICON_W 48
#define ICON_H 48
#define SLOT_W 60
#define DOCK_H 64
#define TOPBAR_H 24

/* Retangulo de cantos arredondados (raio r) desenhado linha a linha */
static int isqrt_int(int v){ int r=0; while((r+1)*(r+1)<=v) r++; return r; }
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

static void fmt_clock(char out[6], uint32_t sec){
    uint32_t hh = (sec/3600)%24, mm = (sec/60)%60;
    out[0]='0'+hh/10; out[1]='0'+hh%10; out[2]=':';
    out[3]='0'+mm/10; out[4]='0'+mm%10; out[5]=0;
}

/* Icone procedural: tile arredondado colorido + glifo branco do app */
static void draw_app_icon(int idx, int x, int y, int hov){
    static const uint32_t tile[4]  = {0x2B7FFF, 0x34C759, 0xFF6B4A, 0x1E1E24};
    static const uint32_t light[4] = {0x5EA2FF, 0x5CD97A, 0xFF8A70, 0x34343E};
    uint32_t base = hov ? 0x3A3F4A : tile[idx&3];
    /* Tile 44x44 com brilho no topo */
    fill_rounded(x, y, 44, 44, 11, base);
    fill_rounded(x+3, y+3, 38, 12, 6, light[idx&3]);
    if (idx == 0) {
        /* Pasta: aba + corpo brancos, interior da cor do tile */
        sys_fill(x+10, y+14, 12, 5, 0xFFFFFF);
        sys_fill(x+9,  y+18, 26, 18, 0xFFFFFF);
        sys_fill(x+13, y+22, 18, 10, base);
    } else if (idx == 1) {
        /* Calculadora: visor + botoes */
        sys_fill(x+11, y+9, 22, 9, 0xFFFFFF);
        sys_fill(x+13, y+12, 12, 3, 0x1E1E24);
        for (int r = 0; r < 2; r++)
            for (int c = 0; c < 3; c++)
                sys_fill(x+12+c*8, y+23+r*7, 5, 5, 0xFFFFFF);
    } else if (idx == 2) {
        /* Bloco de notas: folha branca com linhas */
        fill_rounded(x+13, y+7, 19, 31, 3, 0xFFFFFF);
        sys_fill(x+16, y+12, 13, 2, 0x9AA0A6);
        sys_fill(x+16, y+18, 13, 2, 0x9AA0A6);
        sys_fill(x+16, y+24, 10, 2, 0x9AA0A6);
        sys_fill(x+16, y+30, 12, 2, 0x9AA0A6);
    } else {
        /* Terminal: prompt verde/branco */
        put_str(x+10, y+14, ">_", 0x7EE787, tile[3]);
    }
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb);
    int W = (int)fb.w, H = (int)fb.h;
    if (W <= 0 || H <= 0) { W = 800; H = 600; }

    int mx = W/2, my = H/2, mb = 0, prev_mb = 0;
    int dock_w = DOCK_N * SLOT_W + 12;
    int dock_x = (W - dock_w) / 2;
    int dock_y = H - DOCK_H - 10;

    for (;;){
        /* Eventos: mouse absoluto + teclado.
         * get_event preenche mx/my/mb mesmo quando retorna 0 (sem evento
         * fila) - por isso do-while: garante atualizar o mouse todo frame. */
        app_event_t ev; int key = 0; long eret;
        do {
            eret = sys_get_event(&ev);
            mx = ev.mx; my = ev.my; mb = ev.mb;
            if (ev.type == 1) key = ev.key;
        } while (eret == 1);
        if (key == 27) sys_exit(); /* ESC sai do servidor (kernel usa fallback) */
        if (mx < 0) mx = 0; if (my < 0) my = 0;
        if (mx >= W) mx = W-1; if (my >= H) my = H-1;

        /* Clique na dock: abre app do disco em tela cheia e espera sair */
        int click = (mb & 1) && !(prev_mb & 1);
        prev_mb = mb;
        if (click) {
            for (int i = 0; i < DOCK_N; i++) {
                int sx = dock_x + 6 + i*SLOT_W;
                if (mx >= sx && mx < sx+SLOT_W && my >= dock_y && my < dock_y+DOCK_H) {
                    long pid = sys_exec(DOCK[i].path, 0);
                    if (pid > 0) {
                        int status = 0;
                        /* Espera o app terminar (servidor nao desenha nesse meio tempo) */
                        sys_waitpid((int)pid, &status);
                    }
                    break;
                }
            }
        }

        /* Papel de parede: gradiente vertical em bandas */
        for (int y = 0; y < H; y += 24) {
            int t = H ? (y * 255 / H) : 0;
            uint32_t r = 26 - (t >> 4);
            uint32_t g = 35 - (t >> 4);
            uint32_t b = 64 - (t >> 3);
            uint32_t col = (r<<16) | (g<<8) | b;
            int bh = H - y < 24 ? H - y : 24;
            sys_fill(0, y, W, bh, col);
        }

        /* Barra superior (fina) */
        sys_fill(0, 0, W, TOPBAR_H, 0x101216);
        sys_fill(0, TOPBAR_H-1, W, 1, 0x2E3440);
        put_str(14, 4, "TrixieOS", 0xF2F5F8, 0x101216);
        /* Relogio HH:MM (caixa a direita) */
        char clk[6]; fmt_clock(clk, (uint32_t)(sys_ticks()/100));
        fill_rounded(W-62, 3, 54, TOPBAR_H-6, 6, 0x1A1E26);
        put_str((int)W-52, 4, clk, 0xECECEC, 0x1A1E26);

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
        sys_sleep(16);
    }
}
