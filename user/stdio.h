#ifndef TRIXIE_STDIO_H
#define TRIXIE_STDIO_H

#include <stddef.h>
#include <stdarg.h>

int vsnprintf(char *buf, size_t sz, const char *fmt, va_list ap);
int snprintf(char *buf, size_t sz, const char *fmt, ...);
int sprintf(char *buf, const char *fmt, ...);
int printf(const char *fmt, ...);
int puts(const char *s);
int putchar(int c);

#endif
