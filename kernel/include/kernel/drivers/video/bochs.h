#ifndef TRIXIEOS_BOCHS_H
#define TRIXIEOS_BOCHS_H
#include <stdint.h>
/* Driver da GPU virtual do QEMU (Bochs VGA, PCI 1234:1111).
 * Mesmo papel do igpu na camada basicgfx: "GPU reconhecida" desliga a
 * fila de render (todas as CPUs p/ o sistema). O BCS/Intel nao roda
 * nela (sem engine de blit) — o present continua CPU-copy p/ o LFB,
 * igual ao fallback atual; o que se exercita igual e a decisao de
 * filas/CPUs e o caminho de composicao local. */
void bochs_gpu_init(void);      /* probe PCI + leitura DISPI (nao troca o modo do GOP) */
int bochs_gpu_ready(void);      /* 1 se a Bochs foi encontrada e o DISPI respondeu */
uint64_t bochs_lfb_phys(void);  /* BAR0 (linear framebuffer) */
uint32_t bochs_width(void), bochs_height(void), bochs_bpp(void);
#endif
