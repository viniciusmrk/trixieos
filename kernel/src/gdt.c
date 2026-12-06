#include <kernel/gdt.h>
#include <kernel/serial.h>
#include <kernel/pmm.h>
#include <stdint.h>

struct gdt_entry {
    uint16_t limit_low;
    uint16_t base_low;
    uint8_t  base_mid;
    uint8_t  access;
    uint8_t  granularity;
    uint8_t  base_high;
} __attribute__((packed));

struct tss_entry {
    uint32_t reserved0;
    uint64_t rsp0;
    uint64_t rsp1;
    uint64_t rsp2;
    uint64_t reserved1;
    uint64_t ist1;
    uint64_t ist2;
    uint64_t ist3;
    uint64_t ist4;
    uint64_t ist5;
    uint64_t ist6;
    uint64_t ist7;
    uint64_t reserved2;
    uint16_t reserved3;
    uint16_t iomap_base;
} __attribute__((packed));

struct gdt_ptr {
    uint16_t limit;
    uint64_t base;
} __attribute__((packed));

#define MAX_CPUS 32
/* 0:null, 1:kcode, 2:kdata, 3:udata, 4:ucode, 5-6:TSS */
static struct gdt_entry gdt[MAX_CPUS][7];
static struct tss_entry tss[MAX_CPUS];
static struct gdt_ptr   gdtp[MAX_CPUS];

extern void gdt_flush(uint64_t gdt_ptr_addr);

static void gdt_set_gate_cpu(int cpu, int idx, uint32_t base, uint32_t limit, uint8_t access, uint8_t gran) {
    gdt[cpu][idx].base_low    = base & 0xFFFF;
    gdt[cpu][idx].base_mid    = (base >> 16) & 0xFF;
    gdt[cpu][idx].base_high   = (base >> 24) & 0xFF;
    gdt[cpu][idx].limit_low   = limit & 0xFFFF;
    gdt[cpu][idx].granularity = ((limit >> 16) & 0x0F) | (gran & 0xF0);
    gdt[cpu][idx].access      = access;
}

static void tss_set_gate_cpu(int cpu, int idx, uint64_t base, uint32_t limit) {
    gdt_set_gate_cpu(cpu, idx, (uint32_t)(base & 0xFFFFFFFFu), limit, 0x89, 0x00);
    gdt_set_gate_cpu(cpu, idx + 1, (uint32_t)(base >> 32), 0, 0, 0);
}

static void gdt_setup_cpu(int cpu) {
    gdtp[cpu].limit = sizeof(gdt[cpu]) - 1;
    gdtp[cpu].base  = (uint64_t)&gdt[cpu];
    gdt_set_gate_cpu(cpu,0,0,0,0,0);
    gdt_set_gate_cpu(cpu,1,0,0xFFFFF,0x9A,0xA0);
    gdt_set_gate_cpu(cpu,2,0,0xFFFFF,0x92,0xA0);
    gdt_set_gate_cpu(cpu,3,0,0xFFFFF,0xF2,0xA0);
    gdt_set_gate_cpu(cpu,4,0,0xFFFFF,0xFA,0xA0);
    for (uint32_t i = 0; i < sizeof(tss[cpu]); ++i) ((uint8_t *)&tss[cpu])[i] = 0;
    tss[cpu].iomap_base = sizeof(tss[cpu]);
    void *ist1 = pmm_alloc_pages(4);
    if (ist1) tss[cpu].ist1 = (uint64_t)ist1 + 4*4096;
    tss_set_gate_cpu(cpu,5,(uint64_t)&tss[cpu], sizeof(tss[cpu])-1);
}

void gdt_init(void) {
    gdt_setup_cpu(0);
    gdt_flush((uint64_t)&gdtp[0]);
    __asm__ volatile ("ltr %w0" : : "r"((uint16_t)0x28));
    serial_write("[KLOG] GDT inicializada\n");
}

void gdt_init_ap(int cpu_index) {
    if (cpu_index < 0 || cpu_index >= MAX_CPUS) return;
    gdt_setup_cpu(cpu_index);
    gdt_flush((uint64_t)&gdtp[cpu_index]);
    __asm__ volatile ("ltr %w0" : : "r"((uint16_t)0x28));
}

/* CPU0: gdt_init roda antes do pmm_init, entao ist1 pode ter ficado 0.
 * Chamar depois do pmm_init para alocar a stack de double-fault. */
void gdt_fix_ist1(void) {
    if (!tss[0].ist1) {
        void *ist1 = pmm_alloc_pages(4);
        if (ist1) tss[0].ist1 = (uint64_t)ist1 + 4*4096;
    }
}

void gdt_set_rsp0(int cpu_index, uint64_t rsp0) {
    if (cpu_index < 0 || cpu_index >= MAX_CPUS) return;
    tss[cpu_index].rsp0 = rsp0;
}
