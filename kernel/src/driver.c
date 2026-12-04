#include <kernel/driver.h>
#include <kernel/serial.h>
#include <kernel/spinlock.h>
#include <kernel/string.h>

static driver_t *drivers[DRIVER_MAX];
static int drv_count;
static spinlock_t drv_lock;

int driver_init(void) {
    spinlock_init(&drv_lock);
    drv_count = 0;
    for (int i = 0; i < DRIVER_MAX; ++i) drivers[i] = 0;
    return 0;
}

int driver_count(void) {
    spinlock_acquire(&drv_lock);
    int n = drv_count;
    spinlock_release(&drv_lock);
    return n;
}

const driver_t *driver_get(int idx) {
    spinlock_acquire(&drv_lock);
    const driver_t *d = (idx < 0 || idx >= drv_count) ? 0 : drivers[idx];
    spinlock_release(&drv_lock);
    return d;
}

int driver_register(driver_t *d) {
    if (!d || !d->name) return -1;
    spinlock_acquire(&drv_lock);
    if (drv_count >= DRIVER_MAX) {
        spinlock_release(&drv_lock);
        return -1;
    }
    /* avoid duplicate registration by name */
    for (int i = 0; i < drv_count; ++i) {
        if (drivers[i] && drivers[i]->name && strcmp(drivers[i]->name, d->name) == 0) {
            spinlock_release(&drv_lock);
            return -1;
        }
    }
    d->bound = 0;
    d->dev = 0;
    drivers[drv_count++] = d;
    spinlock_release(&drv_lock);
    serial_write("[KLOG] DRIVER reg ");
    serial_write(d->name);
    serial_write("\n");
    return 0;
}

int driver_unregister(const char *name) {
    if (!name) return -1;
    spinlock_acquire(&drv_lock);
    for (int i = 0; i < drv_count; ++i) {
        driver_t *d = drivers[i];
        if (d && d->name && strcmp(d->name, name) == 0) {
            /* if bound, call remove before unregistering */
            if (d->bound && d->remove && d->dev) {
                const pci_device_t *dev = d->dev;
                driver_remove_fn rm = d->remove;
                /* release lock around remove to avoid deadlocks in driver code */
                spinlock_release(&drv_lock);
                rm(dev);
                spinlock_acquire(&drv_lock);
                /* re-find in case list changed (unlikely, but defensive) */
                i = -1;
                for (int k = 0; k < drv_count; ++k) {
                    if (drivers[k] == d) { i = k; break; }
                }
                if (i < 0) { spinlock_release(&drv_lock); return -1; }
            }
            d->bound = 0;
            d->dev = 0;
            for (int j = i; j < drv_count - 1; ++j) drivers[j] = drivers[j + 1];
            drivers[drv_count - 1] = 0;
            drv_count--;
            spinlock_release(&drv_lock);
            serial_write("[KLOG] DRIVER unreg ");
            serial_write(name);
            serial_write("\n");
            return 0;
        }
    }
    spinlock_release(&drv_lock);
    return -1;
}

int driver_pci_match(const driver_t *d, const pci_device_t *dev) {
    if (!d || !dev) return 0;
    if (d->vendor != 0xFFFF && d->vendor != dev->vendor) return 0;
    if (d->device != 0xFFFF && d->device != dev->device) return 0;
    if (d->class_id != 0xFF && d->class_id != dev->class_id) return 0;
    if (d->subclass != 0xFF && d->subclass != dev->subclass) return 0;
    if (d->progif >= 0 && d->progif != (int)dev->progif) return 0;
    return 1;
}

int pci_probe_all(void) {
    int bound = 0;
    int ndev = pci_get_device_count();
    spinlock_acquire(&drv_lock);
    for (int i = 0; i < drv_count; ++i) {
        driver_t *d = drivers[i];
        if (!d || !d->probe || d->bound) continue;
        for (int j = 0; j < ndev; ++j) {
            const pci_device_t *dev = pci_get_device(j);
            if (!dev) continue;
            if (!driver_pci_match(d, dev)) continue;
            /* release lock around probe: probe may be slow (AHCI/USB init) */
            driver_probe_fn probe = d->probe;
            spinlock_release(&drv_lock);
            int rc = probe(dev);
            spinlock_acquire(&drv_lock);
            /* driver may have been unregistered during probe (unlikely) */
            if (i >= drv_count || drivers[i] != d) break;
            if (rc == 0) {
                d->bound = 1;
                d->dev = dev;
                ++bound;
                serial_write("[KLOG] DRIVER bind ");
                serial_write(d->name);
                serial_write("\n");
                break;
            }
        }
    }
    spinlock_release(&drv_lock);
    return bound;
}
