//! Heap do kernel (porta de heap.c): lista de blocos sobre
//! páginas do PMM, first-fit com split, coalesce só entre
//! blocos fisicamente adjacentes.

use crate::serial;
use crate::spinlock;
use core::sync::atomic::{AtomicU32, Ordering};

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

// ---------- classes segregadas (bloco total = header + payload, pow2) ----------
const CLASS_MIN: usize = 6;    // 64 B  (header 24 B + payload 40 B)
const CLASS_MAX: usize = 30;   // 1 GiB
const NCLASSES: usize = CLASS_MAX - CLASS_MIN + 1; // 25 * 8 = 200 B BSS
static mut CLASS_FREE: [*mut HeapBlock; NCLASSES] = [core::ptr::null_mut(); NCLASSES];

#[inline]
fn class_size(c: usize) -> usize { 1usize << c }
#[inline]
fn class_payload(c: usize) -> usize { class_size(c) - BLOCK_SZ }
fn class_of_total(total: usize) -> Option<usize> {
    if total > class_size(CLASS_MAX) { return None; }
    let mut c = CLASS_MIN;
    while c <= CLASS_MAX && class_size(c) < total { c += 1; }
    if c <= CLASS_MAX { Some(c) } else { None }
}
#[inline]
unsafe fn class_next(blk: *mut HeapBlock) -> *mut HeapBlock {
    unsafe { *((blk as *mut u8).add(BLOCK_SZ) as *const *mut HeapBlock) }
}
#[inline]
unsafe fn set_class_next(blk: *mut HeapBlock, next: *mut HeapBlock) {
    unsafe { *((blk as *mut u8).add(BLOCK_SZ) as *mut *mut HeapBlock) = next; }
}
unsafe fn class_push(c: usize, blk: *mut HeapBlock) {
    unsafe {
        let slot = c - CLASS_MIN;
        set_class_next(blk, CLASS_FREE[slot]);
        CLASS_FREE[slot] = blk;
    }
}
unsafe fn class_pop(c: usize) -> *mut HeapBlock {
    unsafe {
        let slot = c - CLASS_MIN;
        let b = CLASS_FREE[slot];
        if !b.is_null() {
            CLASS_FREE[slot] = class_next(b);
        }
        b
    }
}
/// Remocao O(n) na lista da classe (free-lists singly-linked via payload).
unsafe fn class_remove(c: usize, target: *mut HeapBlock) -> bool {
    unsafe {
        let slot = c - CLASS_MIN;
        let mut prev: *mut HeapBlock = core::ptr::null_mut();
        let mut cur = CLASS_FREE[slot];
        while !cur.is_null() {
            if cur == target {
                if prev.is_null() { CLASS_FREE[slot] = class_next(cur); }
                else { set_class_next(prev, class_next(cur)); }
                return true;
            }
            prev = cur;
            cur = class_next(cur);
        }
        false
    }
}

static mut HEAP_HEAD: *mut HeapBlock = core::ptr::null_mut();
static mut HEAP_LOCK: u32 = 0;

// ---- DIAG-HEAP: throttle de logs de corrupção ----
// Padrão do crate (budget counter atômico, cf. idt.rs/sched.rs): a 1ª
// ocorrência loga sempre; depois 1 a cada CORRUPT_LOG_EVERY detecções.
// `n` impresso na linha é a contagem cumulativa do site (wrapping).
const CORRUPT_LOG_EVERY: u32 = 100;
static HEAP_CORRUPT_SEEN: AtomicU32 = AtomicU32::new(0); // magic ruim (kmalloc/coalesce/kfree)
static HEAP_DFREE_SEEN: AtomicU32 = AtomicU32::new(0);   // double-free no kfree

/// Portão de throttle: incrementa o contador e retorna a contagem
/// cumulativa se esta ocorrência deve logar (1ª sempre, depois 1 a
/// cada `every`); 0 = silencioso.
fn diag_log_gate(counter: &AtomicU32, every: u32) -> u32 {
    let n = counter.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if n == 1 || n % every == 0 { n } else { 0 }
}

fn hex_digit(v: u8) -> u8 {
    if v < 10 { b'0' + v } else { b'A' + (v - 10) }
}

/// Escreve v como "0x" + 16 dígitos hex (largura fixa, NUL-terminado).
fn write_hex64(v: u64) {
    let mut buf = [0u8; 19];
    buf[0] = b'0';
    buf[1] = b'x';
    let mut n = v;
    let mut i = 0usize;
    while i < 16 {
        buf[2 + 15 - i] = hex_digit((n & 0xF) as u8);
        n >>= 4;
        i += 1;
    }
    buf[18] = 0;
    serial::swrite(buf.as_ptr());
}

static DIAG_ZEROS: &[u8] = b"zeros\0"; // bloco todo zerado (página fresca/zeroed)
static DIAG_ASCII: &[u8] = b"ascii\0"; // texto de arquivo (cópia ELF)
static DIAG_SLAB: &[u8] = b"slab\0";   // SLAB_MAGIC no dump (slab escreveu aqui)
static DIAG_DATA: &[u8] = b"data\0";   // binário

/// DIAG-HEAP: dump dos primeiros 16 bytes do bloco (hex em `out`,
/// 32 chars + NUL) e classificação do conteúdo:
///   zeros  -> página zerada sobre o header (writer zerou o frame)
///   slab   -> SLAB_MAGIC dentro do dump (alocação de slab pisou aqui)
///   ascii  -> bytes imprimíveis (dados de arquivo: cópia ELF/identity)
///   data   -> binário qualquer
unsafe fn heap_diag_dump(p: *const u8, out: &mut [u8; 33]) -> &'static [u8] {
    let mut raw = [0u8; 16];
    let mut printable = 0usize;
    let mut nonzero = false;
    let mut i = 0usize;
    while i < 16 {
        let c = unsafe { p.add(i).read_volatile() };
        raw[i] = c;
        if c != 0 { nonzero = true; }
        if c >= 0x20 && c <= 0x7E { printable += 1; }
        out[i * 2] = hex_digit(c >> 4);
        out[i * 2 + 1] = hex_digit(c & 0xF);
        i += 1;
    }
    out[32] = 0;
    let mut off = 0usize;
    while off + 4 <= 16 {
        let w = u32::from_le_bytes([raw[off], raw[off + 1], raw[off + 2], raw[off + 3]]);
        if w == SLAB_MAGIC { return DIAG_SLAB; }
        off += 1;
    }
    if !nonzero {
        DIAG_ZEROS
    } else if printable >= 12 {
        DIAG_ASCII
    } else {
        DIAG_DATA
    }
}

/// Linha única de diagnóstico de bloco corrupto: pa, magic lido,
/// dump de 16 bytes e classe. Chamada sob throttle (diag_log_gate).
unsafe fn heap_corrupt_log(site: &[u8], blk: *mut HeapBlock, n: u32) {
    unsafe {
        serial::swrite(b"[KLOG] HEAP CORRUPT \0".as_ptr());
        serial::swrite(site.as_ptr());
        serial::swrite(b" pa=\0".as_ptr());
        write_hex64(blk as u64);
        serial::swrite(b" magic=\0".as_ptr());
        write_hex64((*blk).magic as u64);
        serial::swrite(b" data=\0".as_ptr());
        let mut dump = [0u8; 33];
        let cls = heap_diag_dump(blk as *const u8, &mut dump);
        serial::swrite(dump.as_ptr());
        serial::swrite(b" cls=\0".as_ptr());
        serial::swrite(cls.as_ptr());
        serial::swrite(b" n=\0".as_ptr());
        write_num(n as u64);
        serial::swrite(b"\n\0".as_ptr());
    }
}

// ---- slab simples (size classes) ----
const SLAB_MAGIC: u32 = 0x51AB_C0DE;
#[repr(C)]
struct SlabHdr { magic: u32, class: u32, size: usize, pad: usize }
#[repr(C)]
struct SlabObj { next: *mut SlabObj }
struct SlabClass { size: usize, head: *mut SlabObj }
const SLAB_HDR_SZ: usize = core::mem::size_of::<SlabHdr>();
static mut SLAB_LOCK: u32 = 0;
static mut SLABS: [SlabClass; 6] = [
    SlabClass{size:32, head:core::ptr::null_mut()},
    SlabClass{size:64, head:core::ptr::null_mut()},
    SlabClass{size:128, head:core::ptr::null_mut()},
    SlabClass{size:256, head:core::ptr::null_mut()},
    SlabClass{size:512, head:core::ptr::null_mut()},
    SlabClass{size:1024, head:core::ptr::null_mut()},
];

unsafe fn slab_class(size: usize) -> Option<usize> {
    let mut i=0; while i<6 { if size <= SLABS[i].size { return Some(i); } i+=1; } None
}
unsafe fn slab_grow(ci: usize) {
    let obj_sz = SLABS[ci].size + SLAB_HDR_SZ;
    let pages: usize = if obj_sz <= 256 { 1 } else { 2 };
    let mem = pmm::alloc_pages_rust(pages as u32);
    if mem.is_null() { return; }
    let total = pages * PAGE_SIZE;
    let mut off = 0usize;
    while off + obj_sz <= total {
        let obj = mem.add(off) as *mut SlabObj;
        (*obj).next = SLABS[ci].head;
        SLABS[ci].head = obj;
        off += obj_sz;
    }
}
unsafe fn slab_alloc(size: usize) -> *mut u8 {
    let ci = match slab_class(size) { Some(i)=>i, None=>return core::ptr::null_mut() };
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(SLAB_LOCK));
    if SLABS[ci].head.is_null() { slab_grow(ci); }
    let obj = SLABS[ci].head;
    if obj.is_null() { spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SLAB_LOCK), f); return core::ptr::null_mut(); }
    SLABS[ci].head = (*obj).next;
    let hdr = obj as *mut SlabHdr;
    (*hdr).magic = SLAB_MAGIC;
    (*hdr).class = ci as u32;
    (*hdr).size = SLABS[ci].size;
    (*hdr).pad = 0;
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SLAB_LOCK), f);
    (obj as *mut u8).add(SLAB_HDR_SZ)
}
unsafe fn slab_free_ptr(ptr: *mut u8) -> bool {
    let hdr = ptr.sub(SLAB_HDR_SZ) as *mut SlabHdr;
    // checagem rapida sem lock (evita lock em ponteiros heap)
    if (*hdr).magic != SLAB_MAGIC { return false; }
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(SLAB_LOCK));
    if (*hdr).magic != SLAB_MAGIC {
        spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SLAB_LOCK), f);
        return false;
    }
    let ci = (*hdr).class as usize;
    if ci >= 6 {
        spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SLAB_LOCK), f);
        return false;
    }
    // invalida magic para detectar double-free
    (*hdr).magic = 0;
    let obj = hdr as *mut SlabObj;
    (*obj).next = SLABS[ci].head;
    SLABS[ci].head = obj;
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(SLAB_LOCK), f);
    true
}

use crate::pmm;

unsafe fn heap_insert_block(blk: *mut HeapBlock) {
    (*blk).next = core::ptr::null_mut();
    if HEAP_HEAD.is_null() || (blk as usize) < (HEAP_HEAD as usize) {
        (*blk).next = HEAP_HEAD;
        HEAP_HEAD = blk;
        return;
    }
    let mut c = HEAP_HEAD;
    while !(*c).next.is_null() && ((*c).next as usize) < (blk as usize) {
        c = (*c).next;
    }
    (*blk).next = (*c).next;
    (*c).next = blk;
}

unsafe fn heap_coalesce_all() {
    let mut changed = true;
    while changed {
        changed = false;
        let mut cur = HEAP_HEAD;
        while !cur.is_null() && !(*cur).next.is_null() {
            let next = (*cur).next;
            if (*cur).magic != HEAP_MAGIC || (*next).magic != HEAP_MAGIC {
                let bad = if (*cur).magic != HEAP_MAGIC { cur } else { next };
                let n = diag_log_gate(&HEAP_CORRUPT_SEEN, CORRUPT_LOG_EVERY);
                if n != 0 {
                    heap_corrupt_log(b"coalesce\0", bad, n);
                }
                return;
            }
            if (*cur).free != 0 && (*next).free != 0 {
                let total_cur = BLOCK_SZ + (*cur).size;
                let total_nxt = BLOCK_SZ + (*next).size;
                if total_cur == total_nxt
                    && next as *mut u8 == (cur as *mut u8).add(total_cur)
                {
                    if let Some(c) = class_of_total(total_cur) {
                        if c < CLASS_MAX && class_remove(c, cur) && class_remove(c, next) {
                            (*cur).size = class_size(c + 1) - BLOCK_SZ;
                            (*cur).next = (*next).next;
                            class_push(c + 1, cur);
                            changed = true;
                            continue;
                        }
                    }
                }
            }
            cur = next;
        }
    }
}

unsafe fn insert_region(base: *mut u8, mut bytes: usize) {
    let mut off = 0usize;
    while bytes >= class_size(CLASS_MIN) {
        let mut c = CLASS_MAX;
        while c > CLASS_MIN && class_size(c) > bytes { c -= 1; }
        let sz = class_size(c);
        let blk = unsafe { base.add(off) } as *mut HeapBlock;
        unsafe {
            (*blk).magic = HEAP_MAGIC;
            (*blk).free = 1;
            (*blk).size = sz - BLOCK_SZ;
            heap_insert_block(blk);
            class_push(c, blk);
        }
        off += sz;
        bytes -= sz;
    }
}

unsafe fn heap_grow(min_size: usize) {
    let need = min_size + BLOCK_SZ;
    if need > class_size(CLASS_MAX) { return; }
    let mut pages = (need + PAGE_SIZE - 1) / PAGE_SIZE;
    if pages < 4 { pages = 4; }
    // arredonda paginas para pow2 para o run contiguo virar UM bloco de classe
    let mut p2 = 1usize;
    while p2 < pages { p2 <<= 1; }
    if p2 > class_size(CLASS_MAX) / PAGE_SIZE { return; }
    pages = p2;
    let contig = pmm::alloc_pages_rust(pages as u32);
    if !contig.is_null() {
        insert_region(contig, pages * PAGE_SIZE);
        heap_coalesce_all();
        return;
    }
    let mut base = pmm::alloc_page_rust();
    if base.is_null() { return; }
    let mut got = 1usize;
    let max_tries = pages * 8;
    let mut tries = 0usize;
    while got < pages && tries < max_tries {
        tries += 1;
        let next = pmm::alloc_page_rust();
        if next.is_null() { break; }
        if next == base.add(got * PAGE_SIZE) {
            got += 1;
        } else {
            insert_region(base, got * PAGE_SIZE);
            base = next;
            got = 1;
        }
    }
    insert_region(base, got * PAGE_SIZE);
    heap_coalesce_all();
}

fn u64_to_dec(mut v: u64, buf: &mut [u8; 20]) -> usize {
    let mut tmp=[0u8;20]; let mut n=0usize;
    while v>0 { tmp[n]=(b'0'+(v%10) as u8); n+=1; v/=10; }
    for i in 0..n { buf[i]=tmp[n-1-i]; }
    n
}

fn write_num(v: u64) {
    let mut b=[0u8;20];
    let n=u64_to_dec(v,&mut b);
    let mut z=[0u8;21];
    z[..n].copy_from_slice(&b[..n]);
    z[n]=0;
    serial::swrite(z.as_ptr());
}

#[no_mangle]
pub extern "C" fn heap_log_stats() {
    let total = heap_total() as u64;
    let used = heap_used() as u64;
    let free = heap_free_bytes() as u64;
    let largest = heap_largest_free() as u64;
    serial::swrite(b"[KLOG] heap total=\0".as_ptr()); write_num(total);
    serial::swrite(b" used=\0".as_ptr()); write_num(used);
    serial::swrite(b" free=\0".as_ptr()); write_num(free);
    serial::swrite(b" largest=\0".as_ptr()); write_num(largest);
    serial::swrite(b"\n\0".as_ptr());
}

#[no_mangle]
pub extern "C" fn heap_init() {
    unsafe {
        HEAP_HEAD = core::ptr::null_mut();
        let mut i = 0usize;
        while i < NCLASSES { CLASS_FREE[i] = core::ptr::null_mut(); i += 1; }
    }
    spinlock::spinlock_init(core::ptr::addr_of_mut!(HEAP_LOCK));
    spinlock::spinlock_init(core::ptr::addr_of_mut!(SLAB_LOCK));
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe { heap_grow(0) };
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    serial::swrite(b"[KLOG] Heap inicializado (slab+best-fit)\n\0".as_ptr());
    heap_log_stats();
}

unsafe fn heap_alloc_from_class(need_class: usize, size: usize) -> *mut u8 {
    unsafe {
        let mut c = need_class;
        while c <= CLASS_MAX {
            let mut b = class_pop(c);
            while !b.is_null() && (*b).magic != HEAP_MAGIC {
                let n = diag_log_gate(&HEAP_CORRUPT_SEEN, CORRUPT_LOG_EVERY);
                if n != 0 { heap_corrupt_log(b"kmalloc\0", b, n); }
                b = class_pop(c);
            }
            if !b.is_null() {
                // split ate a classe needed, devolvendo metades a classe menor
                let mut cur_c = c;
                while cur_c > need_class {
                    cur_c -= 1;
                    let half = class_size(cur_c);
                    let split = (b as *mut u8).add(half) as *mut HeapBlock;
                    (*split).magic = HEAP_MAGIC;
                    (*split).free = 1;
                    (*split).size = class_payload(cur_c);
                    heap_insert_block(split);
                    class_push(cur_c, split);
                    (*b).size = class_payload(cur_c);
                }
                (*b).free = 0;
                let _ = size;
                return (b as *mut u8).add(BLOCK_SZ);
            }
            c += 1;
        }
        core::ptr::null_mut()
    }
}

#[no_mangle]
pub extern "C" fn kmalloc(size_in: usize) -> *mut u8 {
    if size_in == 0 { return core::ptr::null_mut(); }
    let size = (size_in + 7) & !7usize;
    if size <= 1024 {
        let p = unsafe { slab_alloc(size) };
        if !p.is_null() { return p; }
    }
    let need = size.saturating_add(BLOCK_SZ);
    let need_class = match class_of_total(need) { Some(c) => c, None => return core::ptr::null_mut() };
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe {
        let mut p = heap_alloc_from_class(need_class, size);
        if p.is_null() {
            heap_grow(size);
            p = heap_alloc_from_class(need_class, size);
        }
        spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
        p
    }
}

#[no_mangle]
pub extern "C" fn kfree(ptr: *mut u8) {
    if ptr.is_null() { return; }
    unsafe {
        let sh = ptr.sub(SLAB_HDR_SZ) as *mut SlabHdr;
        if (*sh).magic == SLAB_MAGIC {
            slab_free_ptr(ptr);
            return;
        }
    }
    let blk = unsafe { (ptr.sub(BLOCK_SZ)) as *mut HeapBlock };
    if unsafe { (*blk).magic } != HEAP_MAGIC {
        let n = diag_log_gate(&HEAP_CORRUPT_SEEN, CORRUPT_LOG_EVERY);
        if n != 0 {
            serial::swrite(b"[KLOG] HEAP BAD MAGIC kfree pa=\0".as_ptr());
            write_hex64(blk as u64);
            serial::swrite(b" n=\0".as_ptr());
            write_num(n as u64);
            serial::swrite(b"\n\0".as_ptr());
        }
        return;
    }
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe {
        if (*blk).free != 0 {
            spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
            let n = diag_log_gate(&HEAP_DFREE_SEEN, CORRUPT_LOG_EVERY);
            if n != 0 {
                serial::swrite(b"[KLOG] HEAP DOUBLE FREE pa=\0".as_ptr());
                write_hex64(blk as u64);
                serial::swrite(b" n=\0".as_ptr());
                write_num(n as u64);
                serial::swrite(b"\n\0".as_ptr());
            }
            return;
        }
        (*blk).free = 1;
        // Coalesce real com o proximo fisico adjacente apenas se mesmo
        // tamanho/classe, livre, e removivel da lista da classe com seguranca.
        let cur = blk;
        loop {
            let total = BLOCK_SZ + (*cur).size;
            let c = match class_of_total(total) { Some(v) => v, None => break };
            if c >= CLASS_MAX { break; }
            let nxt = (*cur).next;
            if nxt.is_null() || nxt as *mut u8 != (cur as *mut u8).add(total) {
                break;
            }
            if (*nxt).magic != HEAP_MAGIC {
                let n = diag_log_gate(&HEAP_CORRUPT_SEEN, CORRUPT_LOG_EVERY);
                if n != 0 { heap_corrupt_log(b"coalesce\0", nxt, n); }
                break;
            }
            if (*nxt).free == 0 || BLOCK_SZ + (*nxt).size != total {
                break;
            }
            if !class_remove(c, nxt) {
                break;
            }
            (*cur).size = class_size(c + 1) - BLOCK_SZ;
            (*cur).next = (*nxt).next;
        }
        let total = BLOCK_SZ + (*cur).size;
        if let Some(c) = class_of_total(total) {
            class_push(c, cur);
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
pub extern "C" fn heap_free_bytes() -> usize {
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    let mut t = 0usize;
    unsafe {
        let mut c = HEAP_HEAD;
        while !c.is_null() {
            if (*c).free != 0 { t += (*c).size; }
            c = (*c).next;
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    t
}

#[no_mangle]
pub extern "C" fn heap_largest_free() -> usize {
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    let mut best = 0usize;
    unsafe {
        let mut c = HEAP_HEAD;
        while !c.is_null() {
            if (*c).free != 0 && (*c).size > best { best = (*c).size; }
            c = (*c).next;
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    best
}

#[no_mangle]
pub extern "C" fn kzalloc(size: usize) -> *mut u8 {
    let p = kmalloc(size);
    if !p.is_null() {
        unsafe { core::ptr::write_bytes(p, 0, size); }
    }
    p
}

#[no_mangle]
pub extern "C" fn krealloc(ptr: *mut u8, new_size: usize) -> *mut u8 {
    if ptr.is_null() { return kmalloc(new_size); }
    if new_size == 0 { kfree(ptr); return core::ptr::null_mut(); }
    unsafe {
        let sh = ptr.sub(SLAB_HDR_SZ) as *mut SlabHdr;
        if (*sh).magic == SLAB_MAGIC {
            let old = (*sh).size;
            if new_size <= old { return ptr; }
            let np = kmalloc(new_size);
            if np.is_null() { return core::ptr::null_mut(); }
            core::ptr::copy_nonoverlapping(ptr, np, old.min(new_size));
            kfree(ptr);
            return np;
        }
    }
    let blk = unsafe { (ptr.sub(BLOCK_SZ)) as *mut HeapBlock };
    let old = unsafe { (*blk).size };
    if new_size <= old { return ptr; }
    let np = kmalloc(new_size);
    if np.is_null() { return core::ptr::null_mut(); }
    unsafe { core::ptr::copy_nonoverlapping(ptr, np, old); }
    kfree(ptr);
    np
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
