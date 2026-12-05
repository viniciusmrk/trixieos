#ifndef TRIXIEOS_AHCI_H
#define TRIXIEOS_AHCI_H

#include <stdint.h>

int ahci_init(void);
int ahci_read(uint8_t port, uint64_t lba, uint32_t count, void *buf);
int ahci_write(uint8_t port, uint64_t lba, uint32_t count, const void *buf);
int ahci_port_count(void);

#endif /* TRIXIEOS_AHCI_H */
