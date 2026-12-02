#include <kernel/acpi.h>
#include <kernel/multiboot2.h>
#include <kernel/string.h>
#include <kernel/serial.h>

struct rsdp_v2 {
    char sig[8]; uint8_t checksum; char oem[6]; uint8_t rev;
    uint32_t rsdt_addr; uint32_t length; uint64_t xsdt_addr;
    uint8_t ext_checksum; uint8_t reserved[3];
} __attribute__((packed));

struct sdt_header {
    char sig[4]; uint32_t length; uint8_t rev; uint8_t checksum;
    char oem[6]; char oem_table[8]; uint32_t oem_rev;
    uint32_t creator_id; uint32_t creator_rev;
} __attribute__((packed));

struct madt {
    struct sdt_header h; uint32_t lapic_addr; uint32_t flags;
} __attribute__((packed));

static int cpu_count;
static int ioapic_count;
static uint32_t lapic_addr;
static uint32_t ioapic_addr;
static uint8_t lapic_ids[32];
static uint64_t ecam_base = 0;
static uint8_t ecam_start_bus = 0;
static uint8_t ecam_end_bus = 0;

static int checksum_ok(void *p, uint32_t len) {
    uint8_t sum = 0; for (uint32_t i=0;i<len;++i) sum += ((uint8_t*)p)[i]; return sum == 0;
}

static void parse_madt(struct madt *m) {
    lapic_addr = m->lapic_addr;
    uint8_t *p = (uint8_t*)m + sizeof(struct madt);
    uint8_t *end = (uint8_t*)m + m->h.length;
    cpu_count = 0; ioapic_count = 0;
    while (p + 2 <= end) {
        uint8_t type = p[0], len = p[1];
        if (len < 2) break;
        if (type == 0 && len >= 8) { /* Local APIC */
            uint8_t apic_id = p[3];
            uint8_t flags = p[4];
            if ((flags & 1) && cpu_count < 32) { lapic_ids[cpu_count++] = apic_id; }
        } else if (type == 1 && len >= 8) {
            if (ioapic_count == 0) ioapic_addr = *(uint32_t*)(p + 4);
            ioapic_count++;
        }
        p += len;
    }
    serial_write("[KLOG] MADT parseado\n");
}

static void parse_mcfg(struct sdt_header *h) {
    /* MCFG table: standard header + 8 bytes reserved + allocation entries */
    if (h->length < 44) return;
    if (!checksum_ok(h, h->length)) return;
    uint8_t *p = (uint8_t*)h + 36; /* skip header (36 bytes) */
    /* skip 8 bytes reserved */
    p += 8;
    uint8_t *end = (uint8_t*)h + h->length;
    while (p + 16 <= end) {
        uint64_t base = *(uint64_t*)p;
        uint16_t seg = *(uint16_t*)(p + 8);
        uint8_t start = p[10];
        uint8_t end_bus = p[11];
        if (base != 0 && seg == 0) {
            ecam_base = base;
            ecam_start_bus = start;
            ecam_end_bus = end_bus;
            serial_write("[KLOG] ACPI: MCFG ECAM base="); 
            /* print base hex */
            char hex[20]; int hi=0;
            const char *hxd="0123456789ABCDEF";
            for (int i=60;i>=0;i-=4) hex[hi++]=hxd[(base>>i)&0xF];
            hex[hi]=0; serial_write(hex);
            serial_write(" bus="); 
            char nb[8]; nb[0]='0'+start; nb[1]=0; serial_write(nb);
            serial_write("-"); nb[0]='0'+end_bus; serial_write(nb);
            serial_write("\n");
        }
        p += 16;
    }
}

static void parse_sdt(struct sdt_header *h) {
    if (!checksum_ok(h, h->length)) return;
    if (memcmp(h->sig, "APIC", 4) == 0) parse_madt((struct madt*)h);
    if (memcmp(h->sig, "MCFG", 4) == 0) parse_mcfg(h);
}

void acpi_init(uint32_t mb_info_addr) {
    cpu_count = 0; ioapic_count = 0; lapic_addr = 0;
    struct multiboot_tag *tag = multiboot2_first_tag((void*)(uint64_t)mb_info_addr);
    struct rsdp_v2 *rsdp = 0;
    while (tag->type != MULTIBOOT_TAG_TYPE_END) {
        if (tag->type == MULTIBOOT_TAG_TYPE_ACPI_NEW || tag->type == MULTIBOOT_TAG_TYPE_ACPI_OLD) {
            rsdp = (struct rsdp_v2*)((uint8_t*)tag + 8);
            break;
        }
        tag = multiboot2_next_tag(tag);
    }
    if (!rsdp) { serial_write("[KLOG] ACPI: RSDP não encontrado\n"); return; }
    if (memcmp(rsdp->sig, "RSD PTR ", 8) != 0) { serial_write("[KLOG] ACPI: RSDP inválido\n"); return; }

    if (rsdp->rev >= 2 && rsdp->xsdt_addr) {
        struct sdt_header *xsdt = (struct sdt_header*)(uint64_t)rsdp->xsdt_addr;
        if (checksum_ok(xsdt, xsdt->length)) {
            uint32_t entries = (xsdt->length - sizeof(struct sdt_header)) / 8;
            uint64_t *arr = (uint64_t*)((uint8_t*)xsdt + sizeof(struct sdt_header));
            for (uint32_t i=0;i<entries;++i) parse_sdt((struct sdt_header*)(uint64_t)arr[i]);
        }
    } else {
        struct sdt_header *rsdt = (struct sdt_header*)(uint64_t)rsdp->rsdt_addr;
        if (checksum_ok(rsdt, rsdt->length)) {
            uint32_t entries = (rsdt->length - sizeof(struct sdt_header)) / 4;
            uint32_t *arr = (uint32_t*)((uint8_t*)rsdt + sizeof(struct sdt_header));
            for (uint32_t i=0;i<entries;++i) parse_sdt((struct sdt_header*)(uint64_t)arr[i]);
        }
    }
    serial_write("[KLOG] ACPI inicializado\n");
}

uint64_t acpi_ecam_base(void) { return ecam_base; }
uint8_t acpi_ecam_start_bus(void) { return ecam_start_bus; }
uint8_t acpi_ecam_end_bus(void) { return ecam_end_bus; }
int acpi_cpu_count(void) { return cpu_count; }
int acpi_ioapic_count(void) { return ioapic_count; }
uint32_t acpi_lapic_addr(void) { return lapic_addr; }
uint32_t acpi_ioapic_addr(void) { return ioapic_addr; }
const uint8_t *acpi_lapic_ids(void) { return lapic_ids; }