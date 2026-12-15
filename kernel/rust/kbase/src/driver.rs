//! Driver core (porta de driver.c): registro por match PCI,
//! probe_all com lock liberado durante o probe, subsistemas.

use crate::kstring;
use crate::pci::{self, PciDevice};
use crate::serial;
use crate::spinlock;

pub const SUB_OTHER: i32 = 0;
pub const SUB_GPU: i32 = 1;
pub const SUB_AUDIO: i32 = 2;
pub const SUB_NET: i32 = 3;
pub const SUB_BLOCK: i32 = 4;
pub const SUB_USB: i32 = 5;
pub const SUB_INPUT: i32 = 6;

pub type ProbeFn = extern "C" fn(*const PciDevice) -> i32;
pub type RemoveFn = extern "C" fn(*const PciDevice);

#[repr(C)]
pub struct DriverT {
    pub name: *const u8,
    pub vendor: u16,
    pub device: u16,
    pub class_id: u8,
    pub subclass: u8,
    pub progif: i32,
    pub subsystem: i32,
    pub probe: Option<ProbeFn>,
    pub remove: Option<RemoveFn>,
    pub bound: i32,
    pub dev: *const PciDevice,
}

const DRIVER_MAX: usize = 128;

static mut DRIVERS: [*mut DriverT; DRIVER_MAX] = [core::ptr::null_mut(); DRIVER_MAX];
static mut DRV_COUNT: i32 = 0;
static mut DRV_LOCK: u32 = 0;

fn subsystem_of_class(class_id: u8) -> i32 {
    match class_id {
        0x03 => SUB_GPU,
        0x04 => SUB_AUDIO,
        0x02 => SUB_NET,
        0x01 => SUB_BLOCK,
        0x0C => SUB_USB,
        0x09 => SUB_INPUT,
        _ => SUB_OTHER,
    }
}

#[no_mangle]
pub extern "C" fn driver_subsystem_of(dev: *const PciDevice) -> i32 {
    if dev.is_null() {
        SUB_OTHER
    } else {
        subsystem_of_class(unsafe { (*dev).class_id })
    }
}

#[no_mangle]
pub extern "C" fn driver_subsystem_name(sub: i32) -> *const u8 {
    match sub {
        SUB_GPU => b"gpu\0".as_ptr(),
        SUB_AUDIO => b"audio\0".as_ptr(),
        SUB_NET => b"net\0".as_ptr(),
        SUB_BLOCK => b"block\0".as_ptr(),
        SUB_USB => b"usb\0".as_ptr(),
        SUB_INPUT => b"input\0".as_ptr(),
        _ => b"other\0".as_ptr(),
    }
}

#[no_mangle]
pub extern "C" fn driver_init() -> i32 {
    spinlock::spinlock_init(core::ptr::addr_of_mut!(DRV_LOCK));
    unsafe {
        DRV_COUNT = 0;
        for i in 0..DRIVER_MAX {
            DRIVERS[i] = core::ptr::null_mut();
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn driver_count() -> i32 {
    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(DRV_LOCK));
    let n = unsafe { DRV_COUNT };
    spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
    n
}

#[no_mangle]
pub extern "C" fn driver_get(idx: i32) -> *const DriverT {
    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(DRV_LOCK));
    let d = if idx < 0 || idx >= unsafe { DRV_COUNT } {
        core::ptr::null()
    } else {
        unsafe { DRIVERS[idx as usize] as *const DriverT }
    };
    spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
    d
}

#[no_mangle]
pub extern "C" fn driver_register(d: *mut DriverT) -> i32 {
    if d.is_null() || unsafe { (*d).name }.is_null() {
        return -1;
    }
    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(DRV_LOCK));
    unsafe {
        if DRV_COUNT >= DRIVER_MAX as i32 {
            spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
            return -1;
        }
        for i in 0..DRV_COUNT as usize {
            let o = DRIVERS[i];
            if !o.is_null()
                && !(*o).name.is_null()
                && kstring::strcmp((*o).name, (*d).name) == 0
            {
                spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
                return -1;
            }
        }
        if (*d).subsystem == 0 && (*d).class_id != 0xFF {
            (*d).subsystem = subsystem_of_class((*d).class_id);
        }
        (*d).bound = 0;
        (*d).dev = core::ptr::null();
        DRIVERS[DRV_COUNT as usize] = d;
        DRV_COUNT += 1;
    }
    spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
    serial::swrite(b"[KLOG] DRIVER reg \0".as_ptr());
    serial::swrite(unsafe { (*d).name });
    serial::swrite(b" (\0".as_ptr());
    serial::swrite(driver_subsystem_name(unsafe { (*d).subsystem }));
    serial::swrite(b")\n\0".as_ptr());
    0
}

#[no_mangle]
pub extern "C" fn driver_unregister(name: *const u8) -> i32 {
    if name.is_null() {
        return -1;
    }
    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(DRV_LOCK));
    let mut i = 0i32;
    while i < unsafe { DRV_COUNT } {
        let d = unsafe { DRIVERS[i as usize] };
        if !d.is_null()
            && !unsafe { (*d).name }.is_null()
            && kstring::strcmp(unsafe { (*d).name }, name) == 0
        {
            if unsafe { (*d).bound != 0 && (*d).remove.is_some() && !(*d).dev.is_null() } {
                let dev = unsafe { (*d).dev };
                let rm = unsafe { (*d).remove.unwrap() };
                spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
                rm(dev);
                spinlock::spinlock_acquire(core::ptr::addr_of_mut!(DRV_LOCK));
                i = -1;
                for k in 0..unsafe { DRV_COUNT } {
                    if unsafe { DRIVERS[k as usize] } == d {
                        i = k;
                        break;
                    }
                }
                if i < 0 {
                    spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
                    return -1;
                }
            }
            unsafe {
                (*d).bound = 0;
                (*d).dev = core::ptr::null();
                let mut j = i;
                while j < DRV_COUNT - 1 {
                    DRIVERS[j as usize] = DRIVERS[(j + 1) as usize];
                    j += 1;
                }
                DRIVERS[(DRV_COUNT - 1) as usize] = core::ptr::null_mut();
                DRV_COUNT -= 1;
            }
            spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
            serial::swrite(b"[KLOG] DRIVER unreg \0".as_ptr());
            serial::swrite(name);
            serial::swrite(b"\n\0".as_ptr());
            return 0;
        }
        i += 1;
    }
    spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
    -1
}

#[no_mangle]
pub extern "C" fn driver_pci_match(d: *const DriverT, dev: *const PciDevice) -> i32 {
    if d.is_null() || dev.is_null() {
        return 0;
    }
    unsafe {
        if (*d).vendor != 0xFFFF && (*d).vendor != (*dev).vendor {
            return 0;
        }
        if (*d).device != 0xFFFF && (*d).device != (*dev).device {
            return 0;
        }
        if (*d).class_id != 0xFF && (*d).class_id != (*dev).class_id {
            return 0;
        }
        if (*d).subclass != 0xFF && (*d).subclass != (*dev).subclass {
            return 0;
        }
        if (*d).progif >= 0 && (*d).progif != (*dev).progif as i32 {
            return 0;
        }
        1
    }
}

#[no_mangle]
pub extern "C" fn pci_probe_all() -> i32 {
    let mut bound = 0i32;
    let ndev = pci::pci_get_device_count();
    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(DRV_LOCK));
    let mut i = 0i32;
    while i < unsafe { DRV_COUNT } {
        let d = unsafe { DRIVERS[i as usize] };
        if d.is_null() || unsafe { (*d).probe.is_none() || (*d).bound != 0 } {
            i += 1;
            continue;
        }
        let mut j = 0i32;
        while j < ndev {
            let dev = pci::pci_get_device(j);
            if dev.is_null() || driver_pci_match(d, dev) == 0 {
                j += 1;
                continue;
            }
            let probe = unsafe { (*d).probe.unwrap() };
            spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
            let rc = probe(dev);
            spinlock::spinlock_acquire(core::ptr::addr_of_mut!(DRV_LOCK));
            if i >= unsafe { DRV_COUNT } || unsafe { DRIVERS[i as usize] } != d {
                break;
            }
            if rc == 0 {
                unsafe {
                    (*d).bound = 1;
                    (*d).dev = dev;
                }
                bound += 1;
                serial::swrite(b"[KLOG] DRIVER bind \0".as_ptr());
                serial::swrite(unsafe { (*d).name });
                serial::swrite(b" (\0".as_ptr());
                serial::swrite(driver_subsystem_name(unsafe { (*d).subsystem }));
                serial::swrite(b")\n\0".as_ptr());
                break;
            }
            j += 1;
        }
        i += 1;
    }
    spinlock::spinlock_release(core::ptr::addr_of_mut!(DRV_LOCK));
    bound
}
