#ifndef LIBIRONFX_H
#define LIBIRONFX_H
/* libirongfx: API grafica 2D do TrixieOS (o "OpenGL" do sistema,
 * escopo 2D sobre o blitter BCS via syscalls do kernel).
 *
 * Dois backends transparentes para o chamador:
 *  - SUPERFICIE MAPEADA: app desenha direto na memoria do proprio
 *    winbuf (syscall 81); fill/texto/BMP rasterizados pela lib em
 *    userspace; present = flush+dirty no kernel (83/15).
 *  - FILA (servidor grafico): sem janela propria, delega para as
 *    syscalls fb_* existentes (fila de render na ultima CPU),
 *    preservando a ordem de composicao com os win_blit.
 * A ABI usa handles/tids — nunca enderecos fisicos/GGTT do usuario —
 * e fx_caps anuncia o que e GPU/CPU: um backend 3D futuro (RCS)
 * senta nesta mesma ABI sem quebra-la. */
#include <stdint.h>
#include "sys.h"

typedef struct {
    uint8_t *base;      /* superficie mapeada (NULL no modo fila) */
    uint32_t w, h;      /* pixels */
    uint32_t pitch;     /* bytes por linha */
    uint32_t bpp;       /* 3 ou 4 (segue o framebuffer: QEMU=3, HW=4) */
    uint32_t gen;       /* geracao do winbuf (muda no resize) */
    int mapped;         /* 1 = mapeada, 0 = fila (servidor) */
    int gpu;            /* superficie mapeada na GGTT (blit GPU) */
    int kind;           /* 0=janela mapeada, 1=desktop mapeada (servidor), 2=fila */
    int clip_on, cx, cy, cw, ch;      /* clip do produtor (damage passes) */
    int dmg_on, dx0, dy0, dx1, dy1;   /* bbox de damage acumulado (kind=1) */
} fx_surface_t;

typedef struct {
    int mapped;         /* ha superficie mapeada neste processo */
    int gpu_surface;    /* superficie legivel pelo BCS (GGTT) */
    int gpu_copy;       /* fx_copy_gpu disponivel (84) */
    uint32_t reserved[5];
} fx_caps_t;

/* Inicializa ligando a superficie (mapeada se houver janela).
 * Retorna 1 mapeado, 0 modo fila. */
int fx_init(fx_surface_t *s);
/* Apos mudanca de tamanho (fb_info): remapeia se preciso.
 * Retorna 1 se remapeou (redesenhe tudo), 0 se igual. */
int fx_check(fx_surface_t *s);
fx_caps_t fx_caps(const fx_surface_t *s);

void fx_clear(fx_surface_t *s, uint32_t rgb);
void fx_fill(fx_surface_t *s, int x, int y, int w, int h, uint32_t rgb);
void fx_rect(fx_surface_t *s, int x, int y, int w, int h, uint32_t rgb);
void fx_fill_rounded(fx_surface_t *s, int x, int y, int w, int h, int r, uint32_t rgb);
void fx_put_pixel(fx_surface_t *s, int x, int y, uint32_t rgb);
void fx_text(fx_surface_t *s, int x, int y, const char *str, uint32_t fg, uint32_t bg);
int fx_draw_bmp(fx_surface_t *s, const char *path, int x, int y);
int fx_draw_bmp_scaled(fx_surface_t *s, const char *path, int x, int y, int w, int h, int radius);
/* Clip do produtor (modo fila; no mapeado a lib clipa na superficie). */
void fx_set_clip(fx_surface_t *s, int x, int y, int w, int h);
void fx_reset_clip(fx_surface_t *s);
/* Present: mapeado = syscall 15 (clflush se GPU + dirty);
 * fila = flush da fila de render + present BCS/CPU. */
void fx_present(fx_surface_t *s);
/* Damage parcial (mapeado): flush+dirty so do retangulo. */
void fx_present_rect(fx_surface_t *s, int x, int y, int w, int h);
/* Copia via BCS (tid 0=propria janela, -2=backbuffer); -1 = sem GPU. */
int fx_copy_gpu(int dst_tid, int dx, int dy, int src_tid, int sx, int sy, int w, int h);
/* Copia dentro da propria superficie (GPU se possivel, senao linhas). */
int fx_copy_within(fx_surface_t *s, int dx, int dy, int sx, int sy, int w, int h);
/* Servidor: compoe a janela tid no backbuffer (fila/BCS). */
void fx_commit_window(int tid);
/* Pre-aquece o cache kernel de um BMP (decode+escala fora do lock);
 * chamar no startup p/ a 1a janela nao pagar IO+bilinear no frame. */
void fx_warm_bmp(const char *path, int w, int h);

#endif
