#ifndef TRIXIEOS_PMM_H
#define TRIXIEOS_PMM_H

#include <stdint.h>
#include <stddef.h>

void  pmm_init(uint32_t mb_info_addr);
void *pmm_alloc_page(void);
void *pmm_alloc_pages(uint32_t count);
void  pmm_free_page(void *page);
uint64_t pmm_total_memory(void);
uint64_t pmm_free_memory(void);

#endif /* TRIXIEOS_PMM_H */
