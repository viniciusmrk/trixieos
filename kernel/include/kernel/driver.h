#ifndef TRIXIEOS_DRIVER_H
#define TRIXIEOS_DRIVER_H
#include <stdint.h>
#include "pci.h"

/* Minimal driver core (not a full Linux driver model).
 * Drivers register match criteria + probe; PCI scan binds them. */
#define DRIVER_MAX 128

typedef int  (*driver_probe_fn)(const pci_device_t *dev); /* 0 = bound */
typedef void (*driver_remove_fn)(const pci_device_t *dev);

typedef struct {
    const char *name;
    uint16_t vendor;      /* 0xFFFF = any */
    uint16_t device;      /* 0xFFFF = any */
    uint8_t  class_id;    /* 0xFF = any */
    uint8_t  subclass;    /* 0xFF = any */
    int      progif;      /* -1 = any */
    driver_probe_fn probe;
    driver_remove_fn remove;
    int bound;            /* set when probe returned 0 */
    const pci_device_t *dev; /* bound device */
} driver_t;

int driver_init(void);
int driver_register(driver_t *d);
int driver_unregister(const char *name);
int driver_count(void);
const driver_t *driver_get(int idx);
int pci_probe_all(void);          /* match all registered PCI drivers against pci_get_device[] */
int driver_pci_match(const driver_t *d, const pci_device_t *dev);

#endif
