#include <kernel/console.h>
#include <kernel/string.h>
#include <kernel/spinlock.h>

extern const uint8_t font8x16[256][16];

static uint8_t *fb;
static uint32_t fb_w, fb_h, fb_pitch;
static uint8_t fb_bpp;
static uint8_t rp,rs,gp,gs,bp,bs;
static uint32_t cur_x, cur_y, fg = 0xFFFFFF, bg = 0x00101828;
static uint32_t max_cols, max_rows;
static spinlock_t console_lock;

static inline uint32_t pack(uint32_t rgb) {
    uint32_t r=(rgb>>16)&0xFF,gc=(rgb>>8)&0xFF,b=rgb&0xFF;
    uint32_t rm=(1u<<rs)-1u, gm=(1u<<gs)-1u, bm=(1u<<bs)-1u;
    return ((r*rm/255u)<<rp)|((gc*gm/255u)<<gp)|((b*bm/255u)<<bp);
}
static inline void write_px(uint8_t *p, uint32_t packed) {
    if (fb_bpp == 24) { p[0]=packed&0xFF; p[1]=(packed>>8)&0xFF; p[2]=(packed>>16)&0xFF; }
    else { *(uint32_t*)p = packed; }
}

static void draw_char_at(uint32_t cx, uint32_t cy, char c, uint32_t fgc, uint32_t bgc) {
    unsigned char uc = (unsigned char)c;
    if (uc < 32 || uc > 127) uc = '?';
    const uint8_t *glyph = font8x16[uc];
    uint32_t pfg = pack(fgc), pbg = pack(bgc);
    uint32_t bppb = fb_bpp/8;
    for (uint32_t row = 0; row < 16; ++row) {
        uint8_t bits = glyph[row];
        uint8_t *line = fb + (uint64_t)(cy + row) * fb_pitch + cx * bppb;
        for (uint32_t col = 0; col < 8; ++col) write_px(line + col*bppb, (bits & (0x80u >> col)) ? pfg : pbg);
    }
}

static void scroll(void) {
    uint32_t line_bytes = 16 * fb_pitch;
    memmove(fb, fb + line_bytes, (size_t)(fb_h - 16) * fb_pitch);
    uint32_t pbg = pack(bg);
    uint32_t bppb = fb_bpp/8;
    for (uint32_t y = fb_h - 16; y < fb_h; ++y) {
        uint8_t *row = fb + (uint64_t)y * fb_pitch;
        for (uint32_t x = 0; x < fb_w; ++x) write_px(row + x*bppb, pbg);
    }
    if (cur_y >= 16) cur_y -= 16;
}

void console_init(uint32_t *addr, uint32_t w, uint32_t h, uint32_t pitch, uint8_t bpp,
                  uint8_t rpos, uint8_t rsz, uint8_t gpos, uint8_t gsz, uint8_t bpos, uint8_t bsz) {
    fb=(uint8_t*)addr; fb_w=w; fb_h=h; fb_pitch=pitch; fb_bpp=bpp;
    rp=rpos; rs=rsz; gp=gpos; gs=gsz; bp=bpos; bs=bsz;
    max_cols = fb_w / 8; max_rows = fb_h / 16;
    cur_x = 0; cur_y = 0;
    spinlock_init(&console_lock);
}

static inline uint64_t irq_save(void){ uint64_t f; __asm__ volatile("pushfq; pop %0; cli":"=r"(f)::"memory"); return f; }
static inline void irq_restore(uint64_t f){ __asm__ volatile("push %0; popfq"::"r"(f):"memory","cc"); }

void console_set_color(uint32_t f, uint32_t b) { uint64_t fl=irq_save(); spinlock_acquire(&console_lock); fg=f; bg=b; spinlock_release(&console_lock); irq_restore(fl); }

void console_putc(char c) {
    if (!fb) return;
    uint64_t fl=irq_save(); spinlock_acquire(&console_lock);
    if (c == '\n') { cur_x = 0; cur_y += 16; }
    else if (c == '\b') { if (cur_x >= 8) { cur_x -= 8; draw_char_at(cur_x, cur_y, ' ', fg, bg); } }
    else {
        draw_char_at(cur_x, cur_y, c, fg, bg);
        cur_x += 8;
        if (cur_x + 8 > fb_w) { cur_x = 0; cur_y += 16; }
    }
    while (cur_y + 16 > fb_h) scroll();
    spinlock_release(&console_lock); irq_restore(fl);
}

void console_write(const char *s) { for (const char *p=s; *p; ++p) console_putc(*p); }