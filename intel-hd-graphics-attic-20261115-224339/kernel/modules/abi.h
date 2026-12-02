/* kernel/modules/abi.h - ABI kernel <-> modulo
 *
 * Estrutura do contrato:
 *   1. O kernel preenche kernel_global_api no boot.
 *   2. O modulo recebe ponteiro para ela na entrada entry(api).
 *   3. O modulo chama funcoes somente via ponteiros em api.
 *   4. O modulo devolve controle via os callbacks ponteiros (igpu_register,
 *      xhci_register, ehci_register) que ficam em kernel_global_api e
 *      sao preenchidos pelas proprias funcoes do kernel.
 *   5. O kernel consulta os ponteiros para saber se o modulo esta presente.
 */
#ifndef MODULE_ABI_H
#define MODULE_ABI_H
#include "../include/types.h"

/* ---------- tipos de funcao do kernel (ABI normal) ---------- */
typedef void (*serial_puts_fn)(const char* s);
typedef void* (*kmalloc_fn)(uint32_t size);
typedef void (*kfree_fn)(void* ptr);
typedef uint32_t (*pci_config_read_fn)(uint8_t bus, uint8_t dev, uint8_t func, uint32_t reg);
typedef void (*pci_config_write_fn)(uint8_t bus, uint8_t dev, uint8_t func, uint32_t reg, uint32_t v);
typedef void (*memcpy_fn)(void* dst, const void* src, uint32_t n);
typedef void (*memset_fn)(void* dst, uint8_t c, uint32_t n);
typedef uint32_t (*memcmp_fn)(const void* a, const void* b, uint32_t n);
typedef uint32_t (*strlen_fn)(const char* s);
typedef uint32_t (*strcmp_fn)(const char* a, const char* b);
typedef uint64_t (*pit_ticks_fn)(void);
typedef volatile uint32_t* (*mmio_map_fn)(uint64_t phys, uint32_t size);
typedef void (*mmio_unmap_fn)(volatile uint32_t* p, uint32_t size);
typedef int  (*bootlog_save_fn)(const char *path);

/* ---------- tipos de funcao do modulo (para o kernel chamar) ---------- */
typedef int (*igpu_fill_fn)(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch);
typedef int (*igpu_ready_fn)(void);
typedef int (*igpu_backlight_set_fn)(int percent);
typedef int (*igpu_backlight_get_fn)(void);
typedef void (*xhci_iniciar_fn)(void);
typedef int (*xhci_msc_ready_fn)(void);
typedef void (*ehci_iniciar_todos_fn)(void);
struct usb_disp;
struct ehci;
typedef int (*ehci_quantidade_fn)(void);
typedef int (*ehci_ultimo_erro_fn)(void);
/* ---------- mouse USB (modulo usbmouse) ---------- */
typedef int (*mouse_active_fn)(void);
typedef int (*mouse_poll_fn)(int* dx, int* dy, int* buttons);
typedef struct { mouse_active_fn active; mouse_poll_fn poll; } mouse_ops_t;
typedef const struct usb_disp* (*usb_pending_mouse_fn)(void);
typedef void (*ehci_config_mouse_fn)(struct ehci* c, int porta, uint8_t endereco, uint8_t hub_addr,
                                     uint8_t ep, uint16_t mps, uint8_t speed);
typedef void (*ehci_mouse_iniciar_fn)(void);
typedef int (*ehci_mouse_ler_fn)(uint8_t* buf, uint8_t max);
typedef int (*xhci_mouse_pronto_fn)(void);
typedef int (*xhci_mouse_poll_fn)(int* dx, int* dy, int* buttons);
typedef void (*usb_iniciar_fn)(void);
typedef int (*usb_ehci_msc_fn)(void);
typedef void (*usb_status_console_fn)(void);

/* ---------- a tabela de registro de cada modulo ---------- */
typedef struct {
    igpu_fill_fn fill_rect;
    igpu_ready_fn blt_ready;
    igpu_backlight_set_fn backlight_set;   /* 0..100 -> 0 ok, -1 sem suporte */
    igpu_backlight_get_fn backlight_get;   /* -> 0..100, -1 sem suporte */
} igpu_api_t;

typedef struct {
    xhci_iniciar_fn iniciar;
    xhci_msc_ready_fn msc_ready;
} xhci_api_t;

typedef struct {
    ehci_iniciar_todos_fn iniciar;
    ehci_quantidade_fn quantidade;
    ehci_ultimo_erro_fn ultimo_erro;
} ehci_api_t;

typedef struct {
    usb_iniciar_fn iniciar;
    usb_ehci_msc_fn ehci_msc;
    usb_status_console_fn status_console;
    xhci_api_t* xhci;     /* ponteiro para tabela registrada pelo modulo xHCI (opcional) */
    ehci_api_t* ehci;     /* ponteiro para tabela registrada pelo modulo EHCI (opcional) */
} usb_api_t;

/* ---------- gfx2d <-> libgfx2d (Fase 7.4) ---------- */
typedef struct {
    uint32_t *back;    /* back buffer 32bpp */
    int width, height;
    int pitch;         /* pixels */
} gfx2d_view_t;

/* ---------- fb info (modulo generico do renderer 2D) ---------- */
typedef struct {
    volatile uint32_t *fb;     /* ponteiro fisico identity-mapped */
    uint32_t width, height;    /* pixels */
    uint32_t bpp;              /* 32/24/16... */
    uint32_t pitch_bytes;      /* bytes por linha */
    uint8_t  pos_r, pos_g, pos_b;   /* posicoes dos canais (bits) */
} fb_info_t;
typedef void (*fb_query_fn)(fb_info_t *out);

/* ---------- gfx2d como modulo: API que o modulo registra no kernel ---------- */
typedef struct {
    int      (*ativo)(void);
    uint32_t (*largura)(void);
    uint32_t (*altura)(void);
    uint32_t *(*buffer)(void);
    void     (*pixel)(int x, int y, uint32_t c);
    void     (*retangulo)(int x, int y, int l, int a, uint32_t c);
    void     (*linha)(int x0, int y0, int x1, int y1, uint32_t c);
    void     (*linha_wu)(int x0, int y0, int x1, int y1, uint32_t c);
    void     (*blend_pixel)(int x, int y, uint32_t c, uint8_t a);
    void     (*blit_escala)(int dx, int dy, int dw, int dh, int sx, int sy, int sw, int sh);
    void     (*moldura)(int x, int y, int l, int a, int e, uint32_t c);
    void     (*caixa)(int x, int y, int l, int a, uint32_t fundo, uint32_t borda);
    void     (*degrade_vertical)(int x, int y, int l, int a, uint32_t topo, uint32_t base);
    void     (*degrade_diagonal)(int x, int y, int l, int a, uint32_t c0, uint32_t c1, uint32_t c2);
    void     (*rolar)(int y, int altura, int linhas, uint32_t fundo);
    void     (*texto)(int x, int y, const char *s, uint32_t fg, uint32_t bg);
    void     (*retangulo_cache)(int x, int y, int l, int a, uint32_t fg);
    void     (*marcar)(int x, int y, int l, int a);
    int      (*mostrar)(void);      /* retorna quantos retangulos copiados */
    void     (*mostrar_tudo)(void);
    int      (*text_cache_id)(const char *s);
    void     (*text_cache_draw)(int id, int x, int y, uint32_t fg);
    int      (*text_cache_stats)(int *hits, int *misses, int *used);
    void     (*fill_round_alpha)(int x, int y, int w, int h, int r, uint32_t c, uint8_t a);
    void     (*cursor)(int x, int y, int visivel);
} gfx2d_api_t;
typedef void (*gfx2d_register_fn)(const gfx2d_api_t* tbl);
typedef void (*gfx2d_get_view_fn)(gfx2d_view_t *out);
typedef void (*gfx2d_mark_dirty_fn)(int x, int y, int w, int h);
typedef void (*gfx2d_texto_fn)(int x, int y, const char *s, uint32_t fg, uint32_t bg);

#define GFX_BLEND_NONE     0
#define GFX_BLEND_ALPHA    1
#define GFX_BLEND_ADD      2
#define GFX_BLEND_MULTIPLY 3
#define GFX_BLEND_SCREEN   4
#define GFX_BLEND_OVERLAY  5

typedef struct {
    int (*clear)(uint32_t color);
    int (*fill_rect)(int x, int y, int w, int h, uint32_t color);
    int (*fill_circle)(int cx, int cy, int r, uint32_t color);
    int (*line_aa)(int x0, int y0, int x1, int y1, uint32_t color);
    int (*draw_text)(int x, int y, const char *s, uint32_t fg);
    int (*set_blend)(int mode, uint8_t alpha);
    int (*gradient_linear)(int x, int y, int w, int h, uint32_t c0, uint32_t c1, int horizontal);
    int (*gradient_radial)(int cx, int cy, int r, uint32_t c0, uint32_t c1);
    int (*fill_polygon)(const int *pts, int npts, uint32_t color);
    int (*fill_round_rect)(int x, int y, int w, int h, int r, uint32_t color);
    int (*fill_round_top)(int x, int y, int w, int h, int r, uint32_t color);
    int (*fill_round_bottom)(int x, int y, int w, int h, int r, uint32_t color);
    int (*blit_rgb)(const uint8_t *src, int x, int y, int w, int h, int src_pitch);
    int (*blend_pixel)(int x, int y, uint32_t color, uint8_t alpha);
    int (*fill_ellipse)(int cx, int cy, int rx, int ry, uint32_t color);
    int (*line)(int x0, int y0, int x1, int y1, uint32_t color);
    int (*set_clip)(int x, int y, int w, int h);
    int (*clear_clip)(void);
    int (*set_color)(uint32_t color);
    int (*flush)(void);
    int (*image)(int dx, int dy, const uint8_t *src, int sx, int sy, int sw, int sh, int src_pitch);
    int (*blit_scaled)(int dx, int dy, int dw, int dh, const uint8_t *src, int sx, int sy, int sw, int sh, int src_pitch);
    int (*path_create)(void);
    int (*path_destroy)(void);
    int (*path_move_to)(int x, int y);
    int (*path_line_to)(int x, int y);
    int (*path_quad_to)(int cx, int cy, int x, int y);
    int (*path_cubic_to)(int c1x, int c1y, int c2x, int c2y, int x, int y);
    int (*path_close)(void);
    int (*path_fill)(uint32_t color);
    int (*gfx_create)(void);
    int (*gfx_destroy)(void);
    int (*set_transform)(const float *m9);   /* 3x3 row-major */
    int (*reset_transform)(void);
    int (*draw_text_ex)(int x, int y, const char *s, uint32_t fg, int scale);
} libgfx2d_api_t;

/* ---------- libsoftgpu (Fase 7.5) ---------- */
typedef struct { float x, y, z, nx, ny, nz, u, v; uint32_t color; } sgpu_vertex_t;

typedef struct {
    int (*clear)(uint32_t color, uint32_t depth_bits);   /* float passado como bits (ABI) */
    int (*set_matrix)(int which, const float *m16);   /* 0 modelview, 1 projection, row-major */
    int (*draw_triangles)(const sgpu_vertex_t *verts, int n);
    int (*flush)(void);
    int (*bind_texture)(const uint8_t *rgb, int w, int h);
    int (*unbind_texture)(void);
    int (*stats)(uint32_t *tris_drawn, uint32_t *pixels_drawn, uint32_t *pix_in, uint32_t *pix_depth);
    int (*set_view)(int x, int y, int w, int h);   /* viewport sub-retangulo (modo janela) */
} sgpu_api_t;

/* ---------- libfont (Fase 7.6) ---------- */
typedef struct {
    int (*load_mem)(const void *ttf, uint32_t size);   /* parseia/valida o .ttf */
    int (*set_size)(int px);                           /* tamanho da em em pixels */
    int (*text)(int x, int y, const char *s, uint32_t fg);
    int (*measure)(const char *s);                     /* largura em pixels */
    int (*destroy)(void);
    int (*loaded)(void);
} libfont_api_t;

/* ---------- a API completa passada para entry() ---------- */
typedef struct kernel_api {
    serial_puts_fn        serial_puts;
    kmalloc_fn            kmalloc;
    kfree_fn              kfree;
    pci_config_read_fn    pci_config_read;
    pci_config_write_fn   pci_config_write;
    memcpy_fn             memcpy;
    memset_fn             memset;
    memcmp_fn             memcmp;
    strlen_fn             strlen;
    strcmp_fn             strcmp;
    pit_ticks_fn          pit_ticks;
    mmio_map_fn           mmio_map;
    mmio_unmap_fn         mmio_unmap;

    /* callbacks que o kernel expoe para os modulos reportarem seu estado */
    void (*igpu_register)(const igpu_api_t* tbl);
    void (*igpu_report_blt)(int ok);

    void (*xhci_register)(const xhci_api_t* tbl);
    void (*ehci_register)(const ehci_api_t* tbl);
    void (*usb_register)(const usb_api_t* tbl);

    void (*usb_report_msc)(int present);

    /* libsoftgpu (Fase 7.5) */
    void (*sgpu_register)(const sgpu_api_t* tbl);

    /* libfont (Fase 7.6) */
    void (*libfont_register)(const libfont_api_t* tbl);

    /* libgfx2d (Fase 7.4) */
    void (*libgfx2d_register)(const libgfx2d_api_t* tbl);
    gfx2d_get_view_fn gfx2d_get_view;
    gfx2d_mark_dirty_fn gfx2d_mark_dirty;
    gfx2d_texto_fn gfx2d_texto;

    /* mouse USB via modulo usbmouse (opcional) */
    void (*mouse_register)(const mouse_ops_t* ops);
    usb_pending_mouse_fn  usb_pending_mouse;
    ehci_config_mouse_fn  ehci_config_mouse;
    ehci_mouse_iniciar_fn ehci_mouse_iniciar;
    ehci_mouse_ler_fn     ehci_mouse_ler;
    xhci_mouse_pronto_fn  xhci_mouse_pronto;
    xhci_mouse_poll_fn    xhci_mouse_poll;

    /* gfx2d (renderer 2D) como modulo: kernel expoe fb/video e recebe o registro */
    fb_query_fn           fb_query;          /* preenche fb_info_t (fb, dims, pitch, posRGB) */
    igpu_fill_fn          video_fill_rect;   /* preenchimento via driver de video ativo */
    gfx2d_register_fn     gfx2d_register;   /* modulo registra sua tabela de operacoes */

    /* Fase Intel: modulos podem descarregar o bootlog para o disco a cada
     * etapa (diagnostico forense mesmo em caso de trava) */
    bootlog_save_fn       bootlog_save;
    /* Fase Intel: modulos podem imprimir mensagens no console (tela) */
    void (*con_puts)(const char *s);
} kernel_api_t;

extern kernel_api_t kernel_global_api;

#endif
