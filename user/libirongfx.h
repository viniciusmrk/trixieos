#ifndef LIBIRONFX_H
#define LIBIRONFX_H
/* libirongfx: API grafica 2D do TrixieOS (o "OpenGL" do sistema,
 * escopo 2D sobre o blitter BCS via syscalls do kernel).
 *
 * Modelo (mesmo do Linux GL/Wayland): cada processo desenha na
 * PROPRIA superficie mapeada; primitivas (fill/texto/BMP) sao da
 * lib em userspace; o present e' um commit com damage double-
 * buffered (pending->current, estilo wl_surface.commit) e so
 * entao o kernel copia/flippa via BCS. O compositor (servidor)
 * e' mais um cliente com a superficie desktop; janelas de apps
 * entram como superficies-blit na composicao.
 *
 * Tres backends transparentes para o chamador:
 *  - JANELA MAPEADA (81): winbuf do processo.
 *  - DESKTOP MAPEADO (88/89): backbuffer, handle de contexto.
 *  - FILA (legado): delega as syscalls fb_* quando nao ha mapa.
 * A ABI usa handles — nunca enderecos fisicos/GGTT do usuario —
 * e fx_caps anuncia o que e GPU/CPU: um backend 3D futuro (RCS)
 * senta nesta mesma ABI sem quebra-la. */
#include <stdint.h>
#include "sys.h"

/* Retangulo de damage (1.0: lista, nao so bbox — como wl_region). */
typedef struct { int32_t x, y, w, h; } fx_rect_t;
#define FX_DMG_MAX 16

typedef struct {
    uint8_t *base;      /* superficie mapeada (NULL no modo fila) */
    uint32_t w, h;      /* pixels */
    uint32_t pitch;     /* bytes por linha */
    uint32_t bpp;       /* 3 ou 4 (segue o framebuffer: QEMU=3, HW=4) */
    uint32_t gen;       /* geracao do winbuf (muda no resize) */
    int mapped;         /* 1 = mapeada, 0 = fila (servidor) */
    int gpu;            /* superficie mapeada na GGTT (blit GPU) */
    int kind;           /* 0=janela mapeada, 1=desktop mapeada (servidor), 2=fila */
    uint32_t handle;    /* contexto grafico (modelo drm_file): dono=quem mapeou */
    uint32_t format;    /* 1.1: FX_FMT_* (ARGB8888=1, RGB888=2, DEPTH24=3) */
    int clip_on, cx, cy, cw, ch;      /* clip do produtor (damage passes) */
    fx_rect_t pend[FX_DMG_MAX]; int npend;   /* pending damage (pre-commit) */
    fx_rect_t cur[FX_DMG_MAX]; int ncur;    /* current damage (pos-commit) */
    /* compat de leitura (bbox do pending/current) */
    int dmg_on, dx0, dy0, dx1, dy1;
    int cur_on, ux0, uy0, ux1, uy1;
} fx_surface_t;

typedef struct {
    int mapped;         /* ha superficie mapeada neste processo */
    int gpu_surface;    /* superficie legivel pelo BCS (GGTT) */
    int gpu_copy;       /* fx_copy_gpu disponivel (84) */
    int async_submit;   /* 1 = fences disponiveis (submit 1.0) */
    int max_surf_w, max_surf_h;
    int surfaces;       /* superficies arbitrarias suportadas */
    uint32_t formats;   /* bit0=RGB888(3bpp) bit1=ARGB8888(4bpp) */
    /* 1.1: versao da ABI + fila de submissao por engine; 1.2: RCS */
    uint32_t abi_major, abi_minor; /* 1.2 nesta build */
    uint32_t engines;     /* mascara: bit0=BCS, bit1=RCS (3D) */
    uint32_t max_queues;
    /* 1.2: flags — bit0 RCS pronto, bit1 op DRAW_QUAD disponivel */
    uint32_t reserved[1];
} fx_caps_t;

/* Erros 1.0 (fx_last_error): 0 ok, <0 codigo. */
#define FX_OK        0
#define FX_ERR_INVAL (-1) /* argumento/superficie invalida */
#define FX_ERR_NOMEM (-2) /* sem memoria/slots */
#define FX_ERR_GPU   (-3) /* GPU nao pronta/falhou */
#define FX_ERR_STATE (-4) /* estado (ex.: nao mapeada onde exige) */
#define FX_ERR_NOTSUP (-5) /* engine/op/formato nao suportados (1.1) */
#define FX_ERR_TIMEOUT (-6) /* fence nao concluiu no prazo (1.1) */
int fx_last_error(void);

/* Inicializa ligando a superficie (mapeada se houver janela).
 * Retorna 1 mapeado, 0 modo fila. */
int fx_init(fx_surface_t *s);
/* Superficie arbitrária por handle (1.0, modelo FBO): aloca buffer
 * proprio mapeado (arena do processo) + slot GGTT p/ BCS.
 * kind=3 (arbitrária). Present via fx_present (handle+damage). */
int fx_surface_create(fx_surface_t *s, int w, int h);
/* Destroi superficie arbitraria (libera paginas + GGTT). */
int fx_surface_destroy(fx_surface_t *s);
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
/* Present = commit (pending damage -> current) + flush:
 * janela mapeada = syscall 15/83; desktop = 89 com handle;
 * fila = flush da fila de render + present BCS/CPU. */
void fx_present(fx_surface_t *s);
/* Present parcial: promove o retangulo a current e apresenta so ele. */
void fx_present_rect(fx_surface_t *s, int x, int y, int w, int h);
/* Registra damage explicito (pending) sem desenhar — p/ quem
 * escreveu direto em s->base ou sujou fora das primitivas. */
void fx_damage(fx_surface_t *s, int x, int y, int w, int h);
/* Copia via BCS (tid 0=propria janela, -2=backbuffer); -1 = sem GPU. */
int fx_copy_gpu(int dst_tid, int dx, int dy, int src_tid, int sx, int sy, int w, int h);
/* Copia dentro da propria superficie (GPU se possivel, senao linhas). */
int fx_copy_within(fx_surface_t *s, int dx, int dy, int sx, int sy, int w, int h);
/* Servidor: compoe a janela tid no backbuffer (fila/BCS). */
void fx_commit_window(int tid);
/* ---- IronGFX 1.1: fila de submissao + fence + formato ----
 * Doc: docs/IRONGFX-1.1.md. Aditivo sobre a 1.0 (present/copy
 * sincronos continuam). A fila e o objeto logico de submit por
 * engine (modelo Vulkan queue/EGL context).
 * ---- IronGFX 1.2: engine RCS + op DRAW_QUAD ----
 * Doc: docs/IRONGFX-1.2.md. Mesma fila, engine=1 (RCS): o miniport
 * monta o batch 3D (PRM vol.07) a partir da op validada. Submit
 * RCS e' SINCRONO (fence_out=0 = concluido no retorno). */
#define FX_ENGINE_BCS 0
#define FX_ENGINE_RCS 1 /* 1.2: existe quando caps.engines bit1 setado */
#define FX_ENGINES_BCS 1u /* mascara caps.engines */
#define FX_ENGINES_RCS 2u
#define FX_CAPS_FLAG_RCS 1u /* caps.reserved[0] */
#define FX_CAPS_FLAG_DRAW_QUAD 2u /* caps.reserved[0] */
#define FX_FMT_ARGB8888 1u
#define FX_FMT_RGB888   2u
#define FX_FMT_DEPTH24  3u /* reservado p/ 3D: storage+GGTT, uso futuro */
#define FX_OP_COPY 1u
#define FX_OP_FILL 2u
#define FX_OP_PRESENT 3u
/* 1.2: quad texturizado (fila RCS, superficies ARGB8888). Submit
 * sincrono: retorna com o desenho concluido (fence_out=0). */
#define FX_OP_DRAW_QUAD 4u
typedef struct { uint32_t handle; int engine; } fx_queue_t;
/* Cria fila (engine BCS/RCS). 0 ok; -1 + fx_last_error. */
int fx_queue_create(fx_queue_t *q, int engine);
int fx_queue_destroy(fx_queue_t *q);
/* Submete ops validadas (copy/fill entre superficies por tid,
 * -2 = backbuffer desktop) de forma ASSINCRONA: devolve a fence
 * do batch em *fence_out (0 = batch vazio). Nao bloqueia. */
int fx_queue_submit(fx_queue_t *q, const fx_op_t *ops, int nops, uint32_t *fence_out);
/* Espera a fence concluir (dormindo no kernel, sem spin).
 * timeout_ms=0 consulta na hora. 0 ok, FX_ERR_TIMEOUT, etc. */
int fx_fence_wait(fx_queue_t *q, uint32_t fence, uint32_t timeout_ms);
/* Superficie arbitrária com formato explicito (1.1). */
int fx_surface_create2(fx_surface_t *s, int w, int h, uint32_t format);

/* 1.2: desenha (sx,sy,w,h) de tex em dst@(dx,dy) via engine RCS
 * (batch 3D do miniport; dst/tex ARGB8888). Sincrono. 0 ok.
 * Nao marca damage no dst: apresente/damage explicito e' do chamador. */
int fx_draw_quad(fx_surface_t *dst, int dx, int dy, fx_surface_t *tex,
                 int sx, int sy, int w, int h);

/* Pre-aquece o cache kernel de um BMP (decode+escala fora do lock);
 * chamar no startup p/ a 1a janela nao pagar IO+bilinear no frame. */
void fx_warm_bmp(const char *path, int w, int h);

#endif
