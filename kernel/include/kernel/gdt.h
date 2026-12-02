#ifndef TRIXIEOS_GDT_H
#define TRIXIEOS_GDT_H

#include <stdint.h>

void gdt_init(void);
void gdt_init_ap(int cpu_index);
void gdt_set_rsp0(int cpu_index, uint64_t rsp0);

#endif /* TRIXIEOS_GDT_H */
