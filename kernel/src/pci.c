#include <kernel/pci.h>
#include <kernel/serial.h>

/* Shim do driver PCI em Rust (kernel/rust/pci): config space via
 * port I/O, scan e BAR sizing vivem no crate; sem cargo, o
 * pci.c C original compila da branch #else abaixo. */
int device_count;

extern void rs_pci_init(void (*serial)(const char *s));
extern uint32_t rs_pci_read32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
extern uint16_t rs_pci_read16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
extern uint8_t rs_pci_read8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off);
extern void rs_pci_write32(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint32_t v);
extern void rs_pci_write16(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint16_t v);
extern void rs_pci_write8(uint8_t bus, uint8_t slot, uint8_t func, uint8_t off, uint8_t v);
extern uint8_t rs_pci_find_capability(const pci_device_t *d, uint8_t cap_id);
extern void rs_pci_enable_busmaster(const pci_device_t *d);
extern void rs_pci_enable_mmio(const pci_device_t *d);
extern uint64_t rs_pci_get_bar(const pci_device_t *d, int idx);
extern uint64_t rs_pci_bar_size(const pci_device_t *d, int idx);
extern int rs_pci_get_count(void);
extern const pci_device_t *rs_pci_get_device(int idx);

void pci_init(void){ rs_pci_init(serial_write); device_count = rs_pci_get_count(); }
int pci_get_device_count(void){ return rs_pci_get_count(); }
const pci_device_t *pci_get_device(int idx){ return rs_pci_get_device(idx); }
uint32_t pci_read_config32(uint8_t b,uint8_t s,uint8_t f,uint8_t o){ return rs_pci_read32(b,s,f,o); }
uint16_t pci_read_config16(uint8_t b,uint8_t s,uint8_t f,uint8_t o){ return rs_pci_read16(b,s,f,o); }
uint8_t pci_read_config8(uint8_t b,uint8_t s,uint8_t f,uint8_t o){ return rs_pci_read8(b,s,f,o); }
void pci_write_config32(uint8_t b,uint8_t s,uint8_t f,uint8_t o,uint32_t v){ rs_pci_write32(b,s,f,o,v); }
void pci_write_config16(uint8_t b,uint8_t s,uint8_t f,uint8_t o,uint16_t v){ rs_pci_write16(b,s,f,o,v); }
void pci_write_config8(uint8_t b,uint8_t s,uint8_t f,uint8_t o,uint8_t v){ rs_pci_write8(b,s,f,o,v); }
uint8_t pci_find_capability(const pci_device_t *d, uint8_t id){ return rs_pci_find_capability(d,id); }
void pci_enable_busmaster(const pci_device_t *d){ rs_pci_enable_busmaster(d); }
void pci_enable_mmio(const pci_device_t *d){ rs_pci_enable_mmio(d); }
uint64_t pci_get_bar(const pci_device_t *d, int i){ return rs_pci_get_bar(d,i); }
uint64_t pci_bar_size(const pci_device_t *d, int i){ return rs_pci_bar_size(d,i); }

