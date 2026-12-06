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

static void draw_cursor(int mx,int my){
    /* Seta branca estilo Windows 11 (pixels) */
    static const char *rows[] = {
        "X",
        "XX",
        "XUX",
        "XUU X",
        "XUUUU X",
        "XUUUUUXX",
        "XUUUUUU",
        "XUUUU",
        "XUXUX",
        "XX XX",
        "X   X",
    };
    for (int r = 0; r < 11; r++){
        for (int c = 0; rows[r][c]; c++){
            char ch = rows[r][c];
            if (ch == 'X') sys_put_pixel(mx+c, my+r, 0x111111);
            else if (ch == 'U') sys_put_pixel(mx+c, my+r, 0xFFFFFF);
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
#define ICON_W 64
#define ICON_H 64
#define SLOT_W 84
#define DOCK_H 92

static void fmt_clock(char out[6], uint32_t sec){
    uint32_t hh = (sec/3600)%24, mm = (sec/60)%60;
    out[0]='0'+hh/10; out[1]='0'+hh%10; out[2]=':';
    out[3]='0'+mm/10; out[4]='0'+mm%10; out[5]=0;
}

void _start(void){
    fb_info_t fb; sys_fb_info(&fb);
    int W = (int)fb.w, H = (int)fb.h;
    if (W <= 0 || H <= 0) { W = 800; H = 600; }

    int mx = W/2, my = H/2, mb = 0, prev_mb = 0;
    int dock_w = DOCK_N * SLOT_W + 16;
    int dock_x = (W - dock_w) / 2;
    int dock_y = H - DOCK_H - 12;

    for (;;){
        /* Eventos: mouse absoluto + teclado */
        app_event_t ev; int key = 0;
        while (sys_get_event(&ev)) {
            mx = ev.mx; my = ev.my; mb = ev.mb;
            if (ev.type == 1) key = ev.key;
        }
        if (key == 27) sys_exit(); /* ESC sai do servidor (kernel usa fallback) */
        if (mx < 0) mx = 0; if (my < 0) my = 0;
        if (mx >= W) mx = W-1; if (my >= H) my = H-1;

        /* Clique na dock: abre app do disco em tela cheia e espera sair */
        int click = (mb & 1) && !(prev_mb & 1);
        prev_mb = mb;
        if (click) {
            for (int i = 0; i < DOCK_N; i++) {
                int sx = dock_x + 8 + i*SLOT_W;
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

        /* Barra superior */
        sys_fill(0, 0, W, 32, 0x101216);
        sys_rect(0, 31, W, 1, 0x2E3440);
        put_str(16, 9, "TrixieOS", 0xF2F5F8, 0x101216);
        /* Relogio HH:MM (caixa a direita) */
        char clk[6]; fmt_clock(clk, (uint32_t)(sys_ticks()/100));
        sys_fill(W-70, 4, 60, 24, 0x1A1E26);
        sys_rect(W-70, 4, 60, 24, 0x2A2E36);
        put_str((int)W-58, 9, clk, 0xECECEC, 0x1A1E26);

        /* Dock */
        sys_fill(dock_x, dock_y, dock_w, DOCK_H, 0x141821);
        sys_rect(dock_x, dock_y, dock_w, DOCK_H, 0x3A4352);
        for (int i = 0; i < DOCK_N; i++) {
            int sx = dock_x + 8 + i*SLOT_W;
            int ix = sx + (SLOT_W - ICON_W)/2;
            int iy = dock_y + 6;
            int hov = (mx >= sx && mx < sx+SLOT_W && my >= dock_y && my < dock_y+DOCK_H);
            if (hov) sys_fill(sx+2, dock_y+4, SLOT_W-4, DOCK_H-8, 0x232936);
            if (sys_draw_bmp(DOCK[i].icon, ix, iy) != 0) {
                /* Fallback: quadrado colorido com inicial */
                static const uint32_t pal[4] = {0x3A86FF,0x2ECC71,0xE74C3C,0x9B59B6};
                sys_fill(ix, iy, ICON_W, ICON_H, (hov?0x50545E:pal[i&3]));
                sys_rect(ix, iy, ICON_W, ICON_H, 0xFFFFFF);
                char in[2]; in[0]=DOCK[i].title[0]; in[1]=0;
                put_str(ix+ICON_W/2-4, iy+ICON_H/2-8, in, 0xFFFFFF, pal[i&3]);
            }
        }

        draw_cursor(mx, my);
        sys_present();
        sys_sleep(16);
    }
}
