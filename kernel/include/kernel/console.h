#ifndef TRIXIEOS_CONSOLE_H
#define TRIXIEOS_CONSOLE_H

#include <stdint.h>

void console_init(uint32_t *addr, uint32_t w, uint32_t h, uint32_t pitch, uint8_t bpp,
                  uint8_t rpos, uint8_t rsz, uint8_t gpos, uint8_t gsz, uint8_t bpos, uint8_t bsz);
void console_putc(char c);
void console_write(const char *s);
void console_set_color(uint32_t fg, uint32_t bg);

#endif /* TRIXIEOS_CONSOLE_H */