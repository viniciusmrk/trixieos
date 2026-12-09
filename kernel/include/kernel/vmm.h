#ifndef TRIXIEOS_VMM_H
#define TRIXIEOS_VMM_H

#include <stdint.h>

#define VMM_FLAG_PRESENT (1ull << 0)
#define VMM_FLAG_WRITE   (1ull << 1)
#define VMM_FLAG_USER    (1ull << 2)
#define VMM_FLAG_PWT     (1ull << 3)
#define VMM_FLAG_PCD     (1ull << 4)
#define VMM_FLAG_PAT     (1ull << 7)
#define VMM_FLAG_NX      (1ull << 63)

void vmm_init(void);
int  vmm_map_page(uint64_t virt, uint64_t phys, uint64_t flags);
int  vmm_map_page_in(uint64_t *pml4, uint64_t virt, uint64_t phys, uint64_t flags);
int  vmm_map_range_in(uint64_t *pml4, uint64_t virt, const uint64_t *phys, uint32_t npages, uint64_t flags);
int  vmm_unmap_page(uint64_t virt);
int  vmm_unmap_range(uint64_t virt, uint32_t pages);
int  vmm_unmap_range_in(uint64_t *pml4, uint64_t virt, uint32_t pages);
void vmm_release_user_pml4(uint64_t *pml4);
uint64_t vmm_get_cr3(void);
uint64_t vmm_virt_to_phys(uint64_t virt);
uint64_t vmm_virt_to_phys_in(uint64_t *pml4, uint64_t virt);
int  vmm_map_mmio(uint64_t phys, uint64_t size);
int  vmm_map_wc(uint64_t phys, uint64_t size);
uint64_t *vmm_new_user_pml4(void);
void vmm_switch_pml4(uint64_t *pml4);
uint64_t *vmm_kernel_pml4(void);

#endif /* TRIXIEOS_VMM_H */
