#ifndef TRIXIEOS_PANIC_H
#define TRIXIEOS_PANIC_H

#include <stdint.h>

__attribute__((noreturn)) void panic(const char *msg);
__attribute__((noreturn)) void panic_assert(const char *expr, const char *file, int line);
void klog(const char *msg);
void klog_info(const char *msg);
void klog_warn(const char *msg);
void klog_err(const char *msg);

#define kassert(expr) do { if (!(expr)) panic_assert(#expr, __FILE__, __LINE__); } while (0)

#endif /* TRIXIEOS_PANIC_H */
