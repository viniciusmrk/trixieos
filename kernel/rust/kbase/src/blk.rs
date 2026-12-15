//! Camada de blocos (porta de blk.c): registro de dispositivos e
//! cache de setores direto-mapeado (16384 slots via PMM) com
//! runs de leitura ao disco em comandos únicos de até 128 setores.

use crate::kstring;
use crate::pmm;
use crate::serial;
use crate::spinlock;

pub type BlkReadFn = extern "C" fn(*mut BlockDevice, u64, u32, *mut u8) -> i32;
pub type BlkWriteFn = extern "C" fn(*mut BlockDevice, u64, u32, *const u8) -> i32;

#[repr(C)]
pub struct BlockDevice {
    pub name: *const u8,
    pub sector_size: u32,
    pub sector_count: u64,
    pub read: Option<BlkReadFn>,
    pub write: Option<BlkWriteFn>,
    pub priv_: *mut u8,
    pub removable: i32,
    pub online: i32,
}

#[repr(C)]
struct CacheSlot {
    dev: *mut BlockDevice,
    lba: u64,
    data: [u8; 512],
    valid: u8,
}

const MAX_BLK: usize = 8;
const CACHE_SLOTS: usize = 16384;
const CACHE_MASK: u64 = (CACHE_SLOTS - 1) as u64;

static mut DEVS: [*mut BlockDevice; MAX_BLK] = [core::ptr::null_mut(); MAX_BLK];
static mut COUNT: i32 = 0;
static mut CACHE: *mut CacheSlot = core::ptr::null_mut();
static mut BLK_LOCK: u32 = 0;
static mut LOCK_INITED: bool = false;

fn ensure_init() {
    unsafe {
        if !LOCK_INITED {
            spinlock::spinlock_init(core::ptr::addr_of_mut!(BLK_LOCK));
            LOCK_INITED = true;
        }
    }
}

fn cache_ensure() -> bool {
    unsafe {
        if !CACHE.is_null() {
            return true;
        }
        spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
        if !CACHE.is_null() {
            spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
            return true;
        }
        let bytes = core::mem::size_of::<CacheSlot>() * CACHE_SLOTS;
        let npages = ((bytes + 4095) / 4096) as u32;
        CACHE = pmm::alloc_pages_rust(npages) as *mut CacheSlot;
        if !CACHE.is_null() {
            kstring::memset(CACHE as *mut u8, 0, bytes);
        }
        spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
        if CACHE.is_null() {
            return false;
        }
        serial::swrite(b"[KLOG] blk: cache de setores \0".as_ptr());
        let mut b = [0u8; 16];
        let mut t = [0u8; 12];
        let mut i = 0usize;
        let mut k = 0usize;
        let mut v = CACHE_SLOTS as u32;
        while v != 0 {
            t[k] = b'0' + (v % 10) as u8;
            k += 1;
            v /= 10;
        }
        while k > 0 {
            k -= 1;
            b[i] = t[k];
            i += 1;
        }
        b[i] = 0;
        serial::swrite(b.as_ptr());
        serial::swrite(b" slots via PMM\n\0".as_ptr());
        true
    }
}

fn cache_idx(dev: *mut BlockDevice, lba: u64) -> usize {
    let mut h = lba.wrapping_mul(0x9E37_79B9_7F4A_7C15);
    h ^= (dev as u64).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 29;
    (h & CACHE_MASK) as usize
}

#[no_mangle]
pub extern "C" fn blk_register(dev: *mut BlockDevice) -> i32 {
    ensure_init();
    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
    if unsafe { COUNT } >= MAX_BLK as i32 {
        spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
        return -1;
    }
    unsafe {
        DEVS[COUNT as usize] = dev;
        COUNT += 1;
    }
    spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
    0
}

#[no_mangle]
pub extern "C" fn blk_get(idx: i32) -> *mut BlockDevice {
    if idx < 0 || idx >= unsafe { COUNT } {
        core::ptr::null_mut()
    } else {
        unsafe { DEVS[idx as usize] }
    }
}

#[no_mangle]
pub extern "C" fn blk_count() -> i32 {
    unsafe { COUNT }
}

pub(crate) fn blk_read_rust(dev: *mut BlockDevice, lba: u64, count_sectors: u32, buf: *mut u8) -> i32 {
    ensure_init();
    let have_cache = cache_ensure();
    let mut i = 0u32;
    unsafe {
        while i < count_sectors {
            if have_cache {
                while i < count_sectors {
                    let cur = lba + i as u64;
                    let s = cache_idx(dev, cur);
                    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
                    let slot = CACHE.add(s);
                    if (*slot).valid != 0 && (*slot).dev == dev && (*slot).lba == cur {
                        kstring::memcpy(buf.add((i * 512) as usize), (*slot).data.as_ptr(), 512);
                        spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
                        i += 1;
                    } else {
                        spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
                        break;
                    }
                }
                if i >= count_sectors {
                    break;
                }
            }
            let mut run = 0u32;
            if have_cache {
                while i + run < count_sectors && run < 128 {
                    let cur = lba + (i + run) as u64;
                    let s = cache_idx(dev, cur);
                    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
                    let slot = CACHE.add(s);
                    let hit = (*slot).valid != 0 && (*slot).dev == dev && (*slot).lba == cur;
                    spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
                    if hit {
                        break;
                    }
                    run += 1;
                }
            } else {
                run = count_sectors - i;
                if run > 128 {
                    run = 128;
                }
            }
            if run == 0 {
                run = 1;
            }
            let rd = (*dev).read.expect("blk_read sem read");
            if rd(dev, lba + i as u64, run, buf.add((i * 512) as usize)) != 0 {
                return -1;
            }
            if have_cache {
                for j in 0..run {
                    let cur = lba + (i + j) as u64;
                    let s = cache_idx(dev, cur);
                    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
                    let slot = CACHE.add(s);
                    (*slot).dev = dev;
                    (*slot).lba = cur;
                    (*slot).valid = 1;
                    kstring::memcpy(
                        (*slot).data.as_mut_ptr(),
                        buf.add(((i + j) * 512) as usize),
                        512,
                    );
                    spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
                }
            }
            i += run;
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn blk_read(dev: *mut BlockDevice, lba: u64, count_sectors: u32, buf: *mut u8) -> i32 {
    blk_read_rust(dev, lba, count_sectors, buf)
}

#[no_mangle]
pub extern "C" fn blk_cache_invalidate(dev: *mut BlockDevice) {
    ensure_init();
    if unsafe { CACHE.is_null() } {
        return;
    }
    spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
    unsafe {
        for s in 0..CACHE_SLOTS {
            let slot = CACHE.add(s);
            if (*slot).valid != 0 && (*slot).dev == dev {
                (*slot).valid = 0;
            }
        }
    }
    spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
}

pub(crate) fn blk_write_rust(dev: *mut BlockDevice, lba: u64, count_sectors: u32, buf: *const u8) -> i32 {
    if dev.is_null() || unsafe { (*dev).write.is_none() } {
        return -1;
    }
    ensure_init();
    let wr = unsafe { (*dev).write.unwrap() };
    if wr(dev, lba, count_sectors, buf) != 0 {
        if !unsafe { CACHE.is_null() } {
            for i in 0..count_sectors {
                let s = cache_idx(dev, lba + i as u64);
                spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
                unsafe {
                    let slot = CACHE.add(s);
                    if (*slot).valid != 0 && (*slot).dev == dev && (*slot).lba == lba + i as u64 {
                        (*slot).valid = 0;
                    }
                }
                spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
            }
        }
        return -1;
    }
    if !unsafe { CACHE.is_null() } {
        for i in 0..count_sectors {
            let cur = lba + i as u64;
            let s = cache_idx(dev, cur);
            spinlock::spinlock_acquire(core::ptr::addr_of_mut!(BLK_LOCK));
            unsafe {
                let slot = CACHE.add(s);
                if (*slot).valid != 0 && (*slot).dev == dev && (*slot).lba == cur {
                    kstring::memcpy((*slot).data.as_mut_ptr(), unsafe { buf.add((i * 512) as usize) }, 512);
                }
            }
            spinlock::spinlock_release(core::ptr::addr_of_mut!(BLK_LOCK));
        }
    }
    0
}

#[no_mangle]
pub extern "C" fn blk_write(dev: *mut BlockDevice, lba: u64, count_sectors: u32, buf: *const u8) -> i32 {
    blk_write_rust(dev, lba, count_sectors, buf)
}
