//! Alocador global para apps (sys_sbrk syscall 48): free list
//! ordenada por endereco com coalescencia e best-fit + split.
//! Uso no app:
//! ```ignore
//! #[global_allocator]
//! static GLOBAL_ALLOC: ironui::heap::SbrkAlloc = ironui::heap::SbrkAlloc;
//! ```
use crate::sc;

// ---------- allocator (sys_sbrk, syscall 48) com free list simples ----------
pub struct SbrkAlloc;

#[repr(C)]
struct FreeBlk { size: usize, next: *mut FreeBlk }
static mut FREE_HEAD: *mut FreeBlk = core::ptr::null_mut();
static mut ALLOC_LOCK: u32 = 0;

unsafe fn alloc_lock() { while core::ptr::read_volatile(&ALLOC_LOCK) != 0 { sc(17,1,0,0,0,0,0); } core::ptr::write_volatile(&mut ALLOC_LOCK, 1); }
unsafe fn alloc_unlock() { core::ptr::write_volatile(&mut ALLOC_LOCK, 0); }

unsafe fn free_insert_sorted(blk: *mut FreeBlk) {
    if FREE_HEAD.is_null() || (blk as usize) < (FREE_HEAD as usize) {
        (*blk).next = FREE_HEAD;
        FREE_HEAD = blk;
    } else {
        let mut c = FREE_HEAD;
        while !(*c).next.is_null() && ((*c).next as usize) < (blk as usize) { c = (*c).next; }
        (*blk).next = (*c).next;
        (*c).next = blk;
    }
    // coalesce
    let mut cur = FREE_HEAD;
    while !cur.is_null() && !(*cur).next.is_null() {
        let next = (*cur).next;
        if (cur as *mut u8).add((*cur).size) == next as *mut u8 {
            (*cur).size += (*next).size;
            (*cur).next = (*next).next;
        } else {
            cur = next;
        }
    }
}

unsafe impl core::alloc::GlobalAlloc for SbrkAlloc {
    unsafe fn alloc(&self, layout: core::alloc::Layout) -> *mut u8 {
        let size = layout.size().max(16);
        let align = layout.align().max(8);
        let need = (size + align - 1) & !(align - 1);
        alloc_lock();
        let mut prev: *mut FreeBlk = core::ptr::null_mut();
        let mut cur = FREE_HEAD;
        let mut best: *mut FreeBlk = core::ptr::null_mut();
        let mut best_prev: *mut FreeBlk = core::ptr::null_mut();
        while !cur.is_null() {
            // o bloco (header+dados) e devolvido no proprio endereco do bloco;
            // so e valido se o endereco respeitar o alinhamento pedido.
            let aligned_ok = ((cur as usize) & (align - 1)) == 0;
            if aligned_ok && (*cur).size >= need {
                if best.is_null() || (*cur).size < (*best).size {
                    best = cur; best_prev = prev;
                    if (*cur).size == need { break; }
                }
            }
            prev = cur; cur = (*cur).next;
        }
        if !best.is_null() {
            let b = best;
            let bp = best_prev;
            if (*b).size >= need + core::mem::size_of::<FreeBlk>() + 16 {
                let rem = (b as *mut u8).add(need) as *mut FreeBlk;
                (*rem).size = (*b).size - need;
                (*rem).next = (*b).next;
                if bp.is_null() { FREE_HEAD = rem; } else { (*bp).next = rem; }
                (*b).size = need;
            } else {
                if bp.is_null() { FREE_HEAD = (*b).next; } else { (*bp).next = (*b).next; }
            }
            alloc_unlock();
            return b as *mut u8;
        }
        // sbrk
        let cur_brk = sc(48, 0, 0, 0, 0, 0, 0) as usize;
        let aligned = (cur_brk + align - 1) & !(align - 1);
        let pad = aligned - cur_brk;
        if pad > 0 {
            let r = sc(48, pad as i64, 0, 0, 0, 0, 0);
            if r == -1 { alloc_unlock(); return core::ptr::null_mut(); }
            // so guarda o padding como bloco livre se couber o header;
            // pad < 16 invadiria os bytes da alocacao seguinte
            if pad >= core::mem::size_of::<FreeBlk>() {
                let pblk = cur_brk as *mut FreeBlk;
                (*pblk).size = pad;
                free_insert_sorted(pblk);
            }
        }
        let r = sc(48, need as i64, 0, 0, 0, 0, 0);
        if r == -1 { alloc_unlock(); return core::ptr::null_mut(); }
        alloc_unlock();
        r as *mut u8
    }
    unsafe fn dealloc(&self, ptr: *mut u8, layout: core::alloc::Layout) {
        if ptr.is_null() { return; }
        let size = layout.size().max(16);
        let align = layout.align().max(8);
        let need = (size + align - 1) & !(align - 1);
        alloc_lock();
        let blk = ptr as *mut FreeBlk;
        (*blk).size = need;
        free_insert_sorted(blk);
        alloc_unlock();
    }
}
