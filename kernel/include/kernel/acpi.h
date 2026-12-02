#ifndef TRIXIEOS_ACPI_H
#define TRIXIEOS_ACPI_H

#include <stdint.h>

void acpi_init(uint32_t mb_info_addr);
int acpi_cpu_count(void);
int acpi_ioapic_count(void);
uint32_t acpi_lapic_addr(void);
uint32_t acpi_ioapic_addr(void);
const uint8_t *acpi_lapic_ids(void);
uint64_t acpi_ecam_base(void);
uint8_t acpi_ecam_start_bus(void);
uint8_t acpi_ecam_end_bus(void);

#endif /* TRIXIEOS_ACPI_H */