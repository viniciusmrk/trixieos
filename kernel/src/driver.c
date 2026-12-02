#include <kernel/driver.h>
#include <kernel/serial.h>

static driver_t *drivers[DRIVER_MAX];
static int drv_count;

int driver_init(void){ drv_count=0; for(int i=0;i<DRIVER_MAX;++i) drivers[i]=0; return 0; }
int driver_count(void){ return drv_count; }
const driver_t *driver_get(int idx){ if(idx<0||idx>=drv_count) return 0; return drivers[idx]; }

int driver_register(driver_t *d){
    if(!d || !d->name) return -1;
    if(drv_count >= DRIVER_MAX) return -1;
    d->bound=0; d->dev=0;
    drivers[drv_count++]=d;
    return 0;
}

int driver_pci_match(const driver_t *d, const pci_device_t *dev){
    if(!d || !dev) return 0;
    if(d->vendor != 0xFFFF && d->vendor != dev->vendor) return 0;
    if(d->device != 0xFFFF && d->device != dev->device) return 0;
    if(d->class_id != 0xFF && d->class_id != dev->class_id) return 0;
    if(d->subclass != 0xFF && d->subclass != dev->subclass) return 0;
    if(d->progif >= 0 && (uint8_t)d->progif != dev->progif) return 0;
    return 1;
}

int pci_probe_all(void){
    int bound=0;
    int ndev = pci_get_device_count();
    for(int i=0;i<drv_count;++i){
        driver_t *d = drivers[i];
        if(!d || !d->probe || d->bound) continue;
        for(int j=0;j<ndev;++j){
            const pci_device_t *dev = pci_get_device(j);
            if(!dev) continue;
            if(!driver_pci_match(d, dev)) continue;
            if(d->probe(dev)==0){
                d->bound=1; d->dev=dev; ++bound;
                serial_write("[KLOG] DRIVER bind "); serial_write(d->name); serial_write("\n");
                break;
            }
        }
    }
    return bound;
}
