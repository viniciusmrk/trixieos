#ifndef TRIXIEOS_ELF_H
#define TRIXIEOS_ELF_H
#include <stdint.h>
#include <stddef.h>
int elf_load_user(const char *path, uint64_t *entry_out, uint64_t *pml4_out, uint64_t *stack_top_out, uint64_t bss_ranges[][2], int *bss_n_out);
#endif
