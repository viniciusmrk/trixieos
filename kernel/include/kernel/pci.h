#ifndef TRIXIEOS_PCI_H
#define TRIXIEOS_PCI_H

#include <stdint.h>

typedef struct {
    uint8_t bus;
    uint8_t slot;
    uint8_t func;
    uint16_t vendor;
    uint16_t device;
    uint8_t class_id;
    uint8_t subclass;
    uint8_t progif;
    uint8_t header_type;
    uint8_t irq_line;
    uint8_t irq_pin;
} pci_device_t;

uint32_t pci_read_config32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset);
uint16_t pci_read_config16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset);
uint8_t  pci_read_config8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset);
void pci_write_config32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset, uint32_t val);
void pci_write_config16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset, uint16_t val);
void pci_write_config8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t offset, uint8_t val);
uint8_t pci_find_capability(const pci_device_t *d, uint8_t cap_id);
void pci_enable_busmaster(const pci_device_t *d);
void pci_enable_mmio(const pci_device_t *d);
uint64_t pci_get_bar(const pci_device_t *d, int bar_index);
uint64_t pci_bar_size(const pci_device_t *d, int bar_index);
void pci_init(void);
int  pci_get_device_count(void);
extern int device_count;
const pci_device_t *pci_get_device(int idx);

#endif /* TRIXIEOS_PCI_H */
