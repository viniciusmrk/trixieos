//! Heap do kernel (porta de heap.c): lista de blocos sobre
//! páginas do PMM, first-fit com split, coalesce só entre
//! blocos fisicamente adjacentes.

use crate::serial;
use crate::spinlock;

const HEAP_MAGIC: u32 = 0xC0FF_EE01;
const PAGE_SIZE: usize = 4096;

#[repr(C)]
struct HeapBlock {
    magic: u32,
    free: u32,
    size: usize,
    next: *mut HeapBlock,
}

const BLOCK_SZ: usize = core::mem::size_of::<HeapBlock>();

static mut HEAP_HEAD: *mut HeapBlock = core::ptr::null_mut();
static mut HEAP_LOCK: u32 = 0;

extern "C" {
    fn pmm_alloc_page() -> *mut u8;
    fn pmm_alloc_pages(count: u32) -> *mut u8;
}

unsafe fn heap_grow(min_size: usize) {
    let mut pages = (min_size + BLOCK_SZ + PAGE_SIZE - 1) / PAGE_SIZE;
    if pages < 4 {
        pages = 4;
    }
    // Primeiro: run contíguo único via PMM (kmalloc de MBs não
    // depende de sorte na varredura).
    let contig = pmm_alloc_pages(pages as u32);
    if !contig.is_null() {
        let blk = contig as *mut HeapBlock;
        (*blk).magic = HEAP_MAGIC;
        (*blk).free = 1;
        (*blk).size = pages * PAGE_SIZE - BLOCK_SZ;
        (*blk).next = core::ptr::null_mut();
        if HEAP_HEAD.is_null() {
            HEAP_HEAD = blk;
        } else {
            let mut c = HEAP_HEAD;
            while !(*c).next.is_null() {
                c = (*c).next;
            }
            (*c).next = blk;
        }
        return;
    }
    let mut base = pmm_alloc_page();
    if base.is_null() {
        return;
    }
    let mut got = 1usize;
    // Limitado: páginas não-contíguas não podem prender o loop
    // (heap_lock segurado, IRQs desligadas) até o PMM secar.
    let max_tries = pages * 8;
    let mut tries = 0usize;
    while got < pages && tries < max_tries {
        tries += 1;
        let next = pmm_alloc_page();
        if next.is_null() {
            break;
        }
        if next == unsafe { base.add(got * PAGE_SIZE) } {
            got += 1;
        } else {
            let blk = base as *mut HeapBlock;
            (*blk).magic = HEAP_MAGIC;
            (*blk).free = 1;
            (*blk).size = got * PAGE_SIZE - BLOCK_SZ;
            (*blk).next = core::ptr::null_mut();
            if HEAP_HEAD.is_null() {
                HEAP_HEAD = blk;
            } else {
                let mut c = HEAP_HEAD;
                while !(*c).next.is_null() {
                    c = (*c).next;
                }
                (*c).next = blk;
            }
            base = next;
            got = 1;
        }
    }
    let blk = base as *mut HeapBlock;
    (*blk).magic = HEAP_MAGIC;
    (*blk).free = 1;
    (*blk).size = got * PAGE_SIZE - BLOCK_SZ;
    (*blk).next = core::ptr::null_mut();
    if HEAP_HEAD.is_null() {
        HEAP_HEAD = blk;
        return;
    }
    let mut c = HEAP_HEAD;
    while !(*c).next.is_null() {
        c = (*c).next;
    }
    (*c).next = blk;
}

#[no_mangle]
pub extern "C" fn heap_init() {
    unsafe {
        HEAP_HEAD = core::ptr::null_mut();
    }
    spinlock::spinlock_init(core::ptr::addr_of_mut!(HEAP_LOCK));
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe { heap_grow(0) };
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    serial::swrite(b"[KLOG] Heap inicializado\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn kmalloc(size_in: usize) -> *mut u8 {
    if size_in == 0 {
        return core::ptr::null_mut();
    }
    let size = (size_in + 7) & !7usize;
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe {
        let mut cur = HEAP_HEAD;
        while !cur.is_null() {
            if (*cur).magic != HEAP_MAGIC {
                spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
                serial::swrite(b"[KLOG] HEAP CORRUPT kmalloc\n\0".as_ptr());
                return core::ptr::null_mut();
            }
            if (*cur).free != 0 && (*cur).size >= size {
                if (*cur).size >= size + BLOCK_SZ + 16 {
                    let split = (cur as *mut u8).add(BLOCK_SZ + size) as *mut HeapBlock;
                    (*split).magic = HEAP_MAGIC;
                    (*split).free = 1;
                    (*split).size = (*cur).size - size - BLOCK_SZ;
                    (*split).next = (*cur).next;
                    (*cur).next = split;
                    (*cur).size = size;
                }
                (*cur).free = 0;
                spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
                return (cur as *mut u8).add(BLOCK_SZ);
            }
            cur = (*cur).next;
        }
        heap_grow(size);
        let mut last = HEAP_HEAD;
        while !last.is_null() && !(*last).next.is_null() {
            last = (*last).next;
        }
        if !last.is_null() && (*last).free != 0 && (*last).size >= size {
            (*last).free = 0;
            spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
            return (last as *mut u8).add(BLOCK_SZ);
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    core::ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn kfree(ptr: *mut u8) {
    if ptr.is_null() {
        return;
    }
    let blk = unsafe { (ptr.sub(BLOCK_SZ)) as *mut HeapBlock };
    if unsafe { (*blk).magic } != HEAP_MAGIC {
        serial::swrite(b"[KLOG] HEAP BAD MAGIC kfree\n\0".as_ptr());
        return;
    }
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe {
        if (*blk).free != 0 {
            spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
            serial::swrite(b"[KLOG] HEAP DOUBLE FREE\n\0".as_ptr());
            return;
        }
        (*blk).free = 1;
        let mut cur = HEAP_HEAD;
        while !cur.is_null() && !(*cur).next.is_null() {
            if (*cur).magic != HEAP_MAGIC {
                serial::swrite(b"[KLOG] HEAP CORRUPT coalesce\n\0".as_ptr());
                break;
            }
            if (*(*cur).next).magic != HEAP_MAGIC {
                serial::swrite(b"[KLOG] HEAP CORRUPT next\n\0".as_ptr());
                break;
            }
            // Só funde se o próximo é fisicamente adjacente:
            // segmentos não-contíguos entram na ordem de criação e
            // fundir não-adjacentes invadiria páginas de terceiros.
            if (*cur).free != 0
                && (*(*cur).next).free != 0
                && (*cur).next as *mut u8 == (cur as *mut u8).add(BLOCK_SZ + (*cur).size)
            {
                (*cur).size += BLOCK_SZ + (*(*cur).next).size;
                (*cur).next = (*(*cur).next).next;
            } else {
                cur = (*cur).next;
            }
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
}

#[no_mangle]
pub extern "C" fn heap_total() -> usize {
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    let mut t = 0usize;
    unsafe {
        let mut c = HEAP_HEAD;
        while !c.is_null() {
            t += (*c).size + BLOCK_SZ;
            c = (*c).next;
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    t
}

#[no_mangle]
pub extern "C" fn heap_used() -> usize {
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    let mut u = 0usize;
    unsafe {
        let mut c = HEAP_HEAD;
        while !c.is_null() {
            if (*c).free == 0 {
                u += (*c).size;
            }
            c = (*c).next;
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    u
}
