/* kernel/modules/module.c - sistema de modulos do TrixieOS
 *
 * Dois tipos de modulo:
 *   - Embutido: linkado estaticamente no kernel (ata, ext2, vga...).
 *   - De arquivo (.mod): carregado de /system/kernel/modules/ no boot,
 *     com validação de header/checksum e chamada do entry(api).
 * Falha de .mod não derruba o boot (ADR-4). */
#include "module.h"
#include "../include/string.h"
#include "../drivers/vga.h"
#include "../fs/ext2.h"
#include "../fs/vfs.h"
#include "../mm/kmalloc.h"
#include "../drivers/serial.h"
#include "../drivers/ata.h"
#include "../arch/x86_64/pic.h"
#include "../../libc/include/stdio.h"
#include "../include/pci.h"
#include "../drivers/hid.h"
#include "../include/usb.h"
#include "../drivers/xhci.h"
#include "../drivers/gfx.h"
#include "../drivers/gfx2d.h"
#include "../drivers/bootlog.h"

#define MAX_MODULES 32
static module_t* mods[MAX_MODULES];
static char mod_names[MAX_MODULES][32];
static int mod_count = 0;

/* ---------- registros preenchidos pelo modulo iGPU no boot ---------- */
static igpu_api_t g_igpu;
static int g_igpu_blt = 0;

void gfx2d_register_igpu(const igpu_api_t* t) { g_igpu = t ? *t : (igpu_api_t){0}; }
void igpu_report_blt(int ok)                 { g_igpu_blt = ok ? 1 : 0; }

/* ---------- API exportada para os modulos ---------- */
kernel_api_t kernel_global_api = { 0 };

static void api_serial_puts(const char* s) { serial_puts(s); }
static void* api_kmalloc(uint32_t sz) { return kmalloc(sz); }
static void api_kfree(void* p) { kfree(p); }
static uint32_t api_pci_config_read(uint8_t b, uint8_t d, uint8_t f, uint32_t reg) { return pci_config_read(b, d, f, reg); }
static void api_pci_config_write(uint8_t b, uint8_t d, uint8_t f, uint32_t reg, uint32_t v) { pci_config_write(b, d, f, reg, v); }
static void api_memcpy(void* dst, const void* src, uint32_t n) { memcpy(dst, src, n); }
static void api_memset(void* dst, uint8_t c, uint32_t n) { memset(dst, c, n); }
static uint32_t api_memcmp(const void* a, const void* b, uint32_t n) { return (uint32_t)memcmp(a, b, n); }
static uint32_t api_strlen(const char* s) { return (uint32_t)strlen(s); }
static uint32_t api_strcmp(const char* a, const char* b) { return (uint32_t)strcmp(a, b); }
static uint64_t api_pit_ticks(void) { return pit_ticks(); }
static volatile uint32_t* api_mmio_map(uint64_t phys, uint32_t size) { (void)size; return (volatile uint32_t*)(uintptr_t)phys; }
static void api_mmio_unmap(volatile uint32_t* p, uint32_t size) { (void)p; (void)size; }
static void api_igpu_register(const igpu_api_t* t) { gfx2d_register_igpu(t); }
static void api_igpu_report_blt(int ok) { igpu_report_blt(ok); }
static int api_bootlog_save(const char *path) { return bootlog_save(path); }
static void api_con_puts(const char* s) { vga_puts(s); }

/* ---------- registro do modulo libgfx2d + view do gfx2d ---------- */
static libgfx2d_api_t g_libgfx2d;
static int g_libgfx2d_ok = 0;

static void api_libgfx2d_register(const libgfx2d_api_t* t) { g_libgfx2d = *t; g_libgfx2d_ok = 1; }
static void api_gfx2d_get_view(gfx2d_view_t *v) {
    v->back = gfx2d_buffer();
    v->width = (int)gfx2d_largura();
    v->height = (int)gfx2d_altura();
    v->pitch = 1024;
}
static void api_gfx2d_mark_dirty(int x, int y, int w, int h) { gfx2d_marcar(x, y, w, h); }
static void api_gfx2d_texto(int x, int y, const char *s, uint32_t fg, uint32_t bg) { gfx2d_texto(x, y, s, fg, bg); }

/* ---------- registro do modulo libfont (Fase 7.6) ---------- */
static libfont_api_t g_libfont;
static int g_libfont_ok = 0;
static void api_libfont_register(const libfont_api_t* t) { g_libfont = t ? *t : (libfont_api_t){0}; g_libfont_ok = 1; }

/* ---------- registro do modulo libsoftgpu ---------- */
static sgpu_api_t g_sgpu;
static int g_sgpu_ok = 0;
static void api_sgpu_register(const sgpu_api_t* t) { g_sgpu = *t; g_sgpu_ok = 1; }

int libfont_ativo(void) { return g_libfont_ok; }
int libfont_load_mem(const void *ttf, uint32_t size) { return g_libfont_ok ? g_libfont.load_mem(ttf, size) : -1; }
int libfont_set_size(int px) { return g_libfont_ok ? g_libfont.set_size(px) : -1; }
int libfont_text(int x, int y, const char *s, uint32_t fg) { return g_libfont_ok ? g_libfont.text(x, y, s, fg) : -1; }
int libfont_measure(const char *s) { return g_libfont_ok ? g_libfont.measure(s) : 0; }
int libfont_destroy(void) { return g_libfont_ok ? g_libfont.destroy() : -1; }

int sgpu_ativo(void) { return g_sgpu_ok; }
int sgpu_clear(uint32_t color, uint32_t depth_bits) { return g_sgpu_ok ? g_sgpu.clear(color, depth_bits) : -1; }
int sgpu_set_matrix(int which, const float *m16) { return g_sgpu_ok ? g_sgpu.set_matrix(which, m16) : -1; }
int sgpu_draw_triangles(const sgpu_vertex_t *verts, int n) { return g_sgpu_ok ? g_sgpu.draw_triangles(verts, n) : -1; }
int sgpu_flush(void) { return g_sgpu_ok ? g_sgpu.flush() : 0; }
int sgpu_bind_texture(const uint8_t *rgb, int w, int h) { return g_sgpu_ok ? g_sgpu.bind_texture(rgb, w, h) : -1; }
int sgpu_unbind_texture(void) { return g_sgpu_ok ? g_sgpu.unbind_texture() : -1; }
int sgpu_stats(uint32_t *tris_drawn, uint32_t *pixels_drawn, uint32_t *pix_in, uint32_t *pix_depth) { return g_sgpu_ok ? g_sgpu.stats(tris_drawn, pixels_drawn, pix_in, pix_depth) : -1; }
int sgpu_set_view(int x, int y, int w, int h) { return g_sgpu_ok ? g_sgpu.set_view(x, y, w, h) : -1; }

/* trampolines para o GUI chamar o modulo se ele existir */
int libgfx2d_ativo(void) { return g_libgfx2d_ok; }
int libgfx2d_clear(uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.clear(color) : -1; }
int libgfx2d_fill_rect(int x, int y, int w, int h, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.fill_rect(x, y, w, h, color) : -1; }
int libgfx2d_fill_circle(int cx, int cy, int r, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.fill_circle(cx, cy, r, color) : -1; }
int libgfx2d_line_aa(int x0, int y0, int x1, int y1, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.line_aa(x0, y0, x1, y1, color) : -1; }
int libgfx2d_draw_text(int x, int y, const char *s, uint32_t fg) { return g_libgfx2d_ok ? g_libgfx2d.draw_text(x, y, s, fg) : -1; }
int libgfx2d_set_blend(int mode, uint8_t alpha) { return g_libgfx2d_ok ? g_libgfx2d.set_blend(mode, alpha) : -1; }
int libgfx2d_gradient_linear(int x, int y, int w, int h, uint32_t c0, uint32_t c1, int horizontal) { return g_libgfx2d_ok ? g_libgfx2d.gradient_linear(x, y, w, h, c0, c1, horizontal) : -1; }
int libgfx2d_gradient_radial(int cx, int cy, int r, uint32_t c0, uint32_t c1) { return g_libgfx2d_ok ? g_libgfx2d.gradient_radial(cx, cy, r, c0, c1) : -1; }
int libgfx2d_fill_polygon(const int *pts, int npts, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.fill_polygon(pts, npts, color) : -1; }
int libgfx2d_fill_round_rect(int x, int y, int w, int h, int r, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.fill_round_rect(x, y, w, h, r, color) : -1; }
int libgfx2d_fill_round_top(int x, int y, int w, int h, int r, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.fill_round_top(x, y, w, h, r, color) : -1; }
int libgfx2d_fill_round_bottom(int x, int y, int w, int h, int r, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.fill_round_bottom(x, y, w, h, r, color) : -1; }
int libgfx2d_blit_rgb(const uint8_t *src, int x, int y, int w, int h, int src_pitch) { return g_libgfx2d_ok ? g_libgfx2d.blit_rgb(src, x, y, w, h, src_pitch) : -1; }
int libgfx2d_blend_pixel(int x, int y, uint32_t color, uint8_t alpha) { return g_libgfx2d_ok ? g_libgfx2d.blend_pixel(x, y, color, alpha) : -1; }
int libgfx2d_fill_ellipse(int cx, int cy, int rx, int ry, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.fill_ellipse(cx, cy, rx, ry, color) : -1; }
int libgfx2d_line(int x0, int y0, int x1, int y1, uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.line(x0, y0, x1, y1, color) : -1; }
int libgfx2d_set_clip(int x, int y, int w, int h) { return g_libgfx2d_ok ? g_libgfx2d.set_clip(x, y, w, h) : -1; }
int libgfx2d_clear_clip(void) { return g_libgfx2d_ok ? g_libgfx2d.clear_clip() : -1; }
int libgfx2d_set_color(uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.set_color(color) : -1; }
int libgfx2d_flush(void) { return g_libgfx2d_ok ? g_libgfx2d.flush() : 0; }
int libgfx2d_image(int dx, int dy, const uint8_t *src, int sx, int sy, int sw, int sh, int src_pitch) { return g_libgfx2d_ok ? g_libgfx2d.image(dx, dy, src, sx, sy, sw, sh, src_pitch) : -1; }
int libgfx2d_blit_scaled(int dx, int dy, int dw, int dh, const uint8_t *src, int sx, int sy, int sw, int sh, int src_pitch) { return g_libgfx2d_ok ? g_libgfx2d.blit_scaled(dx, dy, dw, dh, src, sx, sy, sw, sh, src_pitch) : -1; }
int libgfx2d_path_create(void) { return g_libgfx2d_ok ? g_libgfx2d.path_create() : -1; }
int libgfx2d_path_destroy(void) { return g_libgfx2d_ok ? g_libgfx2d.path_destroy() : -1; }
int libgfx2d_path_move_to(int x, int y) { return g_libgfx2d_ok ? g_libgfx2d.path_move_to(x, y) : -1; }
int libgfx2d_path_line_to(int x, int y) { return g_libgfx2d_ok ? g_libgfx2d.path_line_to(x, y) : -1; }
int libgfx2d_path_quad_to(int cx, int cy, int x, int y) { return g_libgfx2d_ok ? g_libgfx2d.path_quad_to(cx, cy, x, y) : -1; }
int libgfx2d_path_cubic_to(int c1x, int c1y, int c2x, int c2y, int x, int y) { return g_libgfx2d_ok ? g_libgfx2d.path_cubic_to(c1x, c1y, c2x, c2y, x, y) : -1; }
int libgfx2d_path_close(void) { return g_libgfx2d_ok ? g_libgfx2d.path_close() : -1; }
int libgfx2d_path_fill(uint32_t color) { return g_libgfx2d_ok ? g_libgfx2d.path_fill(color) : -1; }
int libgfx2d_gfx_create(void) { return g_libgfx2d_ok ? g_libgfx2d.gfx_create() : -1; }
int libgfx2d_gfx_destroy(void) { return g_libgfx2d_ok ? g_libgfx2d.gfx_destroy() : -1; }
int libgfx2d_set_transform(const float *m9) { return g_libgfx2d_ok ? g_libgfx2d.set_transform(m9) : -1; }
int libgfx2d_reset_transform(void) { return g_libgfx2d_ok ? g_libgfx2d.reset_transform() : -1; }
int libgfx2d_draw_text_ex(int x, int y, const char *s, uint32_t fg, int scale) { return g_libgfx2d_ok ? g_libgfx2d.draw_text_ex(x, y, s, fg, scale) : -1; }

/* ---------- gfx2d: renderer 2D como modulo (gfx2d.mod) ----------
 * O kernel expoe fb_query (framebuffer + posicoes RGB) e video_fill_rect
 * (driver de video ativo). O modulo registra sua tabela via gfx2d_register.
 * Enquanto o modulo nao carrega, as funcoes gfx2d_* do kernel sao no-ops
 * seguros (desktop cai em texto; boot_fatal mostra tela de erro em texto). */
static gfx2d_api_t g_gfx2d;
static int g_gfx2d_ok = 0;

static void api_gfx2d_register(const gfx2d_api_t* t) {
    if (t) { g_gfx2d = *t; g_gfx2d_ok = 1; }
}

static void api_fb_query(fb_info_t* out) {
    if (!out) return;
    memset(out, 0, sizeof *out);
    if (gfx_init() == 0) {
        out->fb = gfx_fb();
        out->width = gfx_width();
        out->height = gfx_height();
        out->bpp = gfx_bpp();
        out->pitch_bytes = gfx_pitch_bytes();
        /* posicao dos canais RGB: mesma leitura do gfx2d (tag MB2 em 0x7000) */
        volatile uint8_t* b8 = (volatile uint8_t*)0x7000u;
        out->pos_r = b8[33];
        out->pos_g = b8[35];
        out->pos_b = b8[37];
    }
}

extern int video_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch);
static int api_video_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch) {
    return video_fill_rect(x, y, w, h, cor, dst_phys, pitch);
}

/* trampolines do kernel para o modulo gfx2d (assinaturas de gfx2d.h) */
int gfx2d_ativo(void) { return g_gfx2d_ok ? g_gfx2d.ativo() : 0; }
uint32_t gfx2d_largura(void) { return (g_gfx2d_ok && g_gfx2d.largura) ? g_gfx2d.largura() : 0; }
uint32_t gfx2d_altura(void) { return (g_gfx2d_ok && g_gfx2d.altura) ? g_gfx2d.altura() : 0; }
uint32_t* gfx2d_buffer(void) { return (g_gfx2d_ok && g_gfx2d.buffer) ? g_gfx2d.buffer() : 0; }
void gfx2d_pixel(int x, int y, uint32_t c) { if (g_gfx2d_ok && g_gfx2d.pixel) g_gfx2d.pixel(x, y, c); }
void gfx2d_retangulo(int x, int y, int l, int a, uint32_t c) { if (g_gfx2d_ok && g_gfx2d.retangulo) g_gfx2d.retangulo(x, y, l, a, c); }
void gfx2d_linha(int x0, int y0, int x1, int y1, uint32_t c) { if (g_gfx2d_ok && g_gfx2d.linha) g_gfx2d.linha(x0, y0, x1, y1, c); }
void gfx2d_linha_wu(int x0, int y0, int x1, int y1, uint32_t c) { if (g_gfx2d_ok && g_gfx2d.linha_wu) g_gfx2d.linha_wu(x0, y0, x1, y1, c); }
void gfx2d_blend_pixel(int x, int y, uint32_t c, uint8_t a) { if (g_gfx2d_ok && g_gfx2d.blend_pixel) g_gfx2d.blend_pixel(x, y, c, a); }
void gfx2d_blit_escala(int dx, int dy, int dw, int dh, int sx, int sy, int sw, int sh) { if (g_gfx2d_ok && g_gfx2d.blit_escala) g_gfx2d.blit_escala(dx, dy, dw, dh, sx, sy, sw, sh); }
void gfx2d_moldura(int x, int y, int l, int a, int e, uint32_t c) { if (g_gfx2d_ok && g_gfx2d.moldura) g_gfx2d.moldura(x, y, l, a, e, c); }
void gfx2d_caixa(int x, int y, int l, int a, uint32_t f, uint32_t b) { if (g_gfx2d_ok && g_gfx2d.caixa) g_gfx2d.caixa(x, y, l, a, f, b); }
void gfx2d_degrade_vertical(int x, int y, int l, int a, uint32_t t, uint32_t b) { if (g_gfx2d_ok && g_gfx2d.degrade_vertical) g_gfx2d.degrade_vertical(x, y, l, a, t, b); }
void gfx2d_degrade_diagonal(int x, int y, int l, int a, uint32_t c0, uint32_t c1, uint32_t c2) { if (g_gfx2d_ok && g_gfx2d.degrade_diagonal) g_gfx2d.degrade_diagonal(x, y, l, a, c0, c1, c2); }
void gfx2d_rolar(int y, int altura, int linhas, uint32_t fundo) { if (g_gfx2d_ok && g_gfx2d.rolar) g_gfx2d.rolar(y, altura, linhas, fundo); }
void gfx2d_texto(int x, int y, const char* s, uint32_t fg, uint32_t bg) { if (g_gfx2d_ok && g_gfx2d.texto) g_gfx2d.texto(x, y, s, fg, bg); }
void gfx2d_retangulo_cache(int x, int y, int l, int a, uint32_t fg) { if (g_gfx2d_ok && g_gfx2d.retangulo_cache) g_gfx2d.retangulo_cache(x, y, l, a, fg); }
void gfx2d_marcar(int x, int y, int l, int a) { if (g_gfx2d_ok && g_gfx2d.marcar) g_gfx2d.marcar(x, y, l, a); }
int gfx2d_mostrar(void) { return (g_gfx2d_ok && g_gfx2d.mostrar) ? g_gfx2d.mostrar() : 0; }
void gfx2d_mostrar_tudo(void) { if (g_gfx2d_ok && g_gfx2d.mostrar_tudo) g_gfx2d.mostrar_tudo(); }
int gfx2d_text_cache_id(const char* s) { return (g_gfx2d_ok && g_gfx2d.text_cache_id) ? g_gfx2d.text_cache_id(s) : -1; }
void gfx2d_text_cache_draw(int id, int x, int y, uint32_t fg) { if (g_gfx2d_ok && g_gfx2d.text_cache_draw) g_gfx2d.text_cache_draw(id, x, y, fg); }
int gfx2d_text_cache_stats(int* hits, int* misses, int* used) { return (g_gfx2d_ok && g_gfx2d.text_cache_stats) ? g_gfx2d.text_cache_stats(hits, misses, used) : -1; }
void gfx2d_fill_round_alpha(int x, int y, int w, int h, int r, uint32_t c, uint8_t a) { if (g_gfx2d_ok && g_gfx2d.fill_round_alpha) g_gfx2d.fill_round_alpha(x, y, w, h, r, c, a); }
void gfx2d_cursor(int x, int y, int visivel) { if (g_gfx2d_ok && g_gfx2d.cursor) g_gfx2d.cursor(x, y, visivel); }

/* ---------- hooks do módulo usbmouse ---------- */
static void api_mouse_register(const mouse_ops_t* t) { hid_mouse_register_hook(t); }
static const usb_disp_t* api_usb_pending_mouse(void) { return hid_usb_pending_mouse(); }
static void api_ehci_config_mouse(ehci_t* c, int porta, uint8_t endereco, uint8_t hub_addr,
                                  uint8_t ep, uint16_t mps, uint8_t speed) {
    ehci_config_mouse(c, porta, endereco, hub_addr, ep, mps, speed);
}
static void api_ehci_mouse_iniciar(void) { ehci_mouse_iniciar(); }
static int  api_ehci_mouse_ler(uint8_t* buf, uint8_t max) { return ehci_mouse_ler(buf, max); }
static int  api_xhci_mouse_pronto(void) { return xhci_mouse_pronto(); }
static int  api_xhci_mouse_poll(int* dx, int* dy, int* buttons) { return xhci_mouse_poll(dx, dy, buttons); }

void kernel_api_init(void) {
    kernel_global_api.serial_puts      = api_serial_puts;
    kernel_global_api.kmalloc          = api_kmalloc;
    kernel_global_api.kfree            = api_kfree;
    kernel_global_api.pci_config_read  = api_pci_config_read;
    kernel_global_api.pci_config_write = api_pci_config_write;
    kernel_global_api.memcpy           = api_memcpy;
    kernel_global_api.memset           = api_memset;
    kernel_global_api.memcmp           = api_memcmp;
    kernel_global_api.strlen           = api_strlen;
    kernel_global_api.strcmp           = api_strcmp;
    kernel_global_api.pit_ticks        = api_pit_ticks;
    kernel_global_api.mmio_map         = api_mmio_map;
    kernel_global_api.mmio_unmap       = api_mmio_unmap;
    kernel_global_api.igpu_register    = api_igpu_register;
    kernel_global_api.igpu_report_blt  = api_igpu_report_blt;
    kernel_global_api.xhci_register    = NULL;
    kernel_global_api.ehci_register    = NULL;
    kernel_global_api.usb_register     = NULL;
    kernel_global_api.mouse_register   = api_mouse_register;
    kernel_global_api.usb_pending_mouse = api_usb_pending_mouse;
    kernel_global_api.ehci_config_mouse = api_ehci_config_mouse;
    kernel_global_api.ehci_mouse_iniciar = api_ehci_mouse_iniciar;
    kernel_global_api.ehci_mouse_ler   = api_ehci_mouse_ler;
    kernel_global_api.xhci_mouse_pronto = api_xhci_mouse_pronto;
    kernel_global_api.xhci_mouse_poll  = api_xhci_mouse_poll;
    kernel_global_api.bootlog_save     = api_bootlog_save;
    kernel_global_api.con_puts          = api_con_puts;
    kernel_global_api.libgfx2d_register = api_libgfx2d_register;
    kernel_global_api.gfx2d_get_view   = api_gfx2d_get_view;
    kernel_global_api.gfx2d_mark_dirty = api_gfx2d_mark_dirty;
    kernel_global_api.gfx2d_texto      = api_gfx2d_texto;
    kernel_global_api.fb_query         = api_fb_query;
    kernel_global_api.video_fill_rect  = api_video_fill_rect;
    kernel_global_api.gfx2d_register   = api_gfx2d_register;
    kernel_global_api.sgpu_register    = api_sgpu_register;
    kernel_global_api.libfont_register = api_libfont_register;
}

/* ---------- CRC32 (polinomio 0xEDB88320) ---------- */
static uint32_t crc32_table[256];
static int crc32_ready = 0;
static void crc32_init(void) {
    for (uint32_t i = 0; i < 256; i++) {
        uint32_t c = i;
        for (int j = 0; j < 8; j++) c = (c & 1) ? (c >> 1) ^ 0xEDB88320u : c >> 1;
        crc32_table[i] = c;
    }
    crc32_ready = 1;
}
static uint32_t crc32_calc(const void* data, uint32_t len) {
    if (!crc32_ready) crc32_init();
    const uint8_t* p = (const uint8_t*)data;
    uint32_t c = 0xFFFFFFFFu;
    for (uint32_t i = 0; i < len; i++) c = crc32_table[(c ^ p[i]) & 0xFF] ^ (c >> 8);
    return c ^ 0xFFFFFFFFu;
}

typedef int (*module_entry_fn)(const kernel_api_t* api);

/* bump allocator da regiao de modulos: cada .mod recebe o proximo
 * endereco livre, alinhado a 4 KB, com salto sobre a pagina do AHCI
 * (AHCI_MEM = 0x01000000). Nenhuma posicao fixa por nome de modulo. */
#define MOD_ALIGN      0x1000u
#define MOD_REGION_END ((uint64_t)MODULE_LOAD_ADDR + MODULE_REGION_SIZE)
#define AHCI_MEM_BASE  0x01000000ull
#define AHCI_MEM_END   (AHCI_MEM_BASE + 0x1000ull)
static uint64_t g_mod_bump = MODULE_LOAD_ADDR;

static uint64_t mod_alloc(uint32_t bytes) {
    uint64_t a = (g_mod_bump + (MOD_ALIGN - 1)) & ~(uint64_t)(MOD_ALIGN - 1);
    for (;;) {
        uint64_t end = a + bytes;
        if (a < AHCI_MEM_END && end > AHCI_MEM_BASE) { a = AHCI_MEM_END; continue; }
        if (end > MOD_REGION_END) return 0;
        g_mod_bump = end;
        return a;
    }
}
static int try_load(const char* name, const void* img, uint32_t size) {
    if (size < sizeof(module_header_t)) return -3;
    const module_header_t* h = (const module_header_t*)img;
    if (h->magic != MODULE_MAGIC)     { return -4; }
    if (h->version != MODULE_VERSION) { return -5; }
    if (h->size != size)              { return -6; }
    if (h->entry_offset >= size)      { return -8; }
    uint32_t crc = crc32_calc((const uint8_t*)img + 0x1C + 4, size - (0x1C + 4));
    if (crc != h->checksum)           { return -7; }
    /* o corpo do .mod carrega codigo/dados + padding + RTAB */
    const uint8_t* raw_body = (const uint8_t*)img + sizeof(module_header_t);
    uint32_t body_size = h->size - (uint32_t)sizeof(module_header_t);
    if (body_size > 0x00800000u) return -13;
    /* RTAB e obrigatoria: sem correcao de ponteiros um modulo base-0
     * copiado para um endereco arbitrario corromperia a memoria */
    if (h->deps_offset == 0 || h->deps_offset >= size || h->deps_offset <= (uint32_t)sizeof(module_header_t)) {
        serial_puts("module: sem RTAB em "); serial_puts(name); serial_puts("\n"); return -16;
    }
    const uint8_t* rtab = (const uint8_t*)img + h->deps_offset;
    if (rtab[0] != 'R' || rtab[1] != 'T' || rtab[2] != 'A' || rtab[3] != 'B') {
        serial_puts("module: RTAB invalida em "); serial_puts(name); serial_puts("\n"); return -17;
    }
    uint32_t rel_count = *(const uint32_t*)(rtab + 4);
    uint32_t mem_len   = *(const uint32_t*)(rtab + 8);
    /* corpo plano = tudo antes da RTAB (inclui o padding de alinhamento) */
    uint32_t flat_len  = h->deps_offset - (uint32_t)sizeof(module_header_t);
    if (mem_len < flat_len) mem_len = flat_len;
    if ((uint64_t)(size - h->deps_offset) < 12ull + (uint64_t)rel_count * 16ull) {
        serial_puts("module: RTAB truncada em "); serial_puts(name); serial_puts("\n"); return -19;
    }
    uint64_t addr = mod_alloc(mem_len);
    if (!addr) {
        serial_puts("module: regiao de modulos esgotada para "); serial_puts(name); serial_puts("\n"); return -18;
    }
    uint8_t* dst = (uint8_t*)addr;
    memcpy(dst, raw_body, flat_len);          /* imagem plana (PROGBITS) */
    if (mem_len > flat_len) memset(dst + flat_len, 0, mem_len - flat_len);  /* .bss */
    /* aplica RTAB: *(uint64_t*)(dst + off) = dst + add */
    {
        const uint8_t* rp = rtab + 12;
        for (uint32_t i = 0; i < rel_count; i++) {
            uint64_t off = *(const uint64_t*)(rp + i * 16);
            uint64_t add = *(const uint64_t*)(rp + i * 16 + 8);
            if (off + 8 > mem_len) {
                serial_puts("module: reloc fora da imagem em "); serial_puts(name); serial_puts("\n"); return -19;
            }
            *(uint64_t*)(dst + off) = (uint64_t)dst + add;
        }
    }
    {
        char b[96];
        snprintf(b, sizeof(b), "module %s @ 0x%lx (mem %u / arquivo %u, %u relocs)\n",
                 name, (unsigned long)addr, mem_len, body_size, rel_count);
        serial_puts(b);
    }
    module_entry_fn entry = (module_entry_fn)(dst + h->entry_offset);
    kernel_api_init();
    /* dump incremental: estado ate antes da entry do modulo (forense) */
    bootlog_save("/dados/boot.log");
    int ret = entry(&kernel_global_api);
    bootlog_save("/dados/boot.log");   /* estado depois da entry do modulo */
    if (ret != 0) return -14;
    if (mod_count < MAX_MODULES) {
        memset(mod_names[mod_count], 0, 32);
        strncpy(mod_names[mod_count], h->name, 31);
        module_t* m = (module_t*)kmalloc(sizeof(module_t));
        if (m) {
            memset(m, 0, sizeof *m);
            m->name = mod_names[mod_count];
            m->version = "1";
            m->init = NULL;
            m->exit = NULL;
            m->loaded = 1;
            mods[mod_count++] = m;
        }
    }
    serial_puts("module "); serial_puts(h->name); serial_puts(" carregado\n");
    return 0;
}

int module_load(const char* name) {
    if (!kernel_global_api.pci_config_read) kernel_api_init();
    static char path[128];
    snprintf(path, sizeof(path), "/system/kernel/modules/%s.mod", name);
    uint32_t cap = 256 * 1024;
    uint8_t* buf = (uint8_t*)kmalloc(cap);
    if (!buf) return -2;
    int size = ext2_read_file(path, buf, cap);
    if (size <= 0) { kfree(buf); return -3; }
    int r = try_load(name, buf, (uint32_t)size);
    kfree(buf);
    return r;
}

module_t* module_find(const char* name) {
    for (int i = 0; i < mod_count; i++)
        if (mods[i]->name && strcmp(mods[i]->name, name) == 0) return mods[i];
    return NULL;
}

int module_count(void) { return mod_count; }
module_t* module_get(int i) { return (i >= 0 && i < mod_count) ? mods[i] : NULL; }

/* varre /system/kernel/modules e carrega todos os *.mod encontrados;
 * nao ha lista de nomes no codigo do kernel. Falha de um modulo nao
 * derruba o boot (ADR-4): continua para o proximo e reporta no fim. */
int module_load_dir(const char* dirpath) {
    vfs_node_t* dir = ext2_node_by_path(dirpath);
    if (!dir || !dir->readdir) {
        serial_puts("module_load_dir: diretorio indisponivel: ");
        serial_puts(dirpath);
        serial_puts("\n");
        return -1;
    }
    int ok = 0, fail = 0, seen = 0;
    for (int i = 0;; i++) {
        vfs_node_t child;
        memset(&child, 0, sizeof(child));
        if (dir->readdir(dir, i, &child) != 0) break;
        if (child.is_dir) continue;
        uint32_t n = (uint32_t)strlen(child.name);
        if (n <= 4) continue;
        const char* ext = &child.name[n - 4];
        if (ext[0] != '.' || ext[1] != 'm' || ext[2] != 'o' || ext[3] != 'd') continue;
        seen++;
        char name[VFS_MAX_NAME];
        strncpy(name, child.name, n - 4);
        name[n - 4] = 0;
        int r = module_load(name);
        char b[96];
        snprintf(b, sizeof(b), "module_load_dir: %s.mod rc=%d\n", name, r);
        serial_puts(b);
        bootlog_save("/dados/boot.log");   /* dump incremental por modulo */
        if (r == 0) ok++; else fail++;
    }
    {
        char b[96];
        snprintf(b, sizeof(b), "module_load_dir: %d encontrados, %d carregados, %d falhas\n",
                 seen, ok, fail);
        serial_puts(b);
    }
    return ok;
}

/* ---------- registro de modulos embutidos ---------- */
void module_register(module_t* m) {
    if (mod_count >= MAX_MODULES) return;
    m->loaded = 0;
    mods[mod_count++] = m;
    memset(mod_names[mod_count - 1], 0, 32);
    if (m->name) { strncpy(mod_names[mod_count - 1], m->name, 31); }
}

static int region_zeroed = 0;
void module_init_all(void) {
    if (!region_zeroed) {
        memset((void *)MODULE_LOAD_ADDR, 0, MODULE_REGION_SIZE);
        region_zeroed = 1;
    }
    for (int i = 0; i < mod_count; i++) {
        if (mods[i]->init) {
            int r = mods[i]->init(NULL);
            if (r == 0) { mods[i]->loaded = 1; }
            else {
                serial_puts("module "); serial_puts(mods[i]->name);
                serial_puts(" init failed\n");
            }
        } else {
            mods[i]->loaded = 1;
        }
    }
}

/* ---------- APIs expostas ao restante do kernel ---------- */
int igpu_blt_ready(void) { return g_igpu.blt_ready ? g_igpu.blt_ready() : 0; }
int igpu_fill_rect(int x, int y, int w, int h, uint32_t cor, uint64_t dst_phys, uint32_t pitch) {
    return g_igpu.fill_rect ? g_igpu.fill_rect(x, y, w, h, cor, dst_phys, pitch) : -1;
}
int igpu_backlight_set(int percent) {
    if (percent < 0) percent = 0;
    if (percent > 100) percent = 100;
    return g_igpu.backlight_set ? g_igpu.backlight_set(percent) : -1;
}
int igpu_backlight_get(void) { return g_igpu.backlight_get ? g_igpu.backlight_get() : -1; }

/* declaracao para builtin.c */
void builtin_modules_register(void);
