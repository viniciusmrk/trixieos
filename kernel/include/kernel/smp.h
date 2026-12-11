#ifndef TRIXIEOS_SMP_H
#define TRIXIEOS_SMP_H

#include <stdint.h>

void smp_init(void);
int smp_cpu_online(void);
int smp_cpu_index(void);
int smp_rsp_in_syscall_stack(uint64_t rsp);
void smp_tlb_shootdown(void);
void smp_tlb_shootdown_ack(void);

#endif
