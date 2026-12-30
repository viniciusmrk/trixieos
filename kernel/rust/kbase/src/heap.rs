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
                // DIAG-HEAP: nomeia o bloco ruim (cur ou next) e classifica
                // o conteúdo na mesma linha; throttle igual ao do kmalloc.
                let bad = if (*cur).magic != HEAP_MAGIC { cur } else { next };
                let n = diag_log_gate(&HEAP_CORRUPT_SEEN, CORRUPT_LOG_EVERY);
                if n != 0 {
                    heap_corrupt_log(b"coalesce\0", bad, n);
                }
                return;
            }
            if (*cur).free != 0
                && (*next).free != 0
                && next as *mut u8 == (cur as *mut u8).add(BLOCK_SZ + (*cur).size)
            {
                (*cur).size += BLOCK_SZ + (*next).size;
                (*cur).next = (*next).next;
                changed = true;
            } else {
                cur = next;
            }
        }
    }
}

unsafe fn heap_grow(min_size: usize) {
    let mut pages = (min_size + BLOCK_SZ + PAGE_SIZE - 1) / PAGE_SIZE;
    if pages < 4 { pages = 4; }
    // Primeiro: run contíguo único via PMM (kmalloc de MBs não depende de sorte).
    let contig = pmm::alloc_pages_rust(pages as u32);
    if !contig.is_null() {
        let blk = contig as *mut HeapBlock;
        (*blk).magic = HEAP_MAGIC;
        (*blk).free = 1;
        (*blk).size = pages * PAGE_SIZE - BLOCK_SZ;
        heap_insert_block(blk);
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
            let blk = base as *mut HeapBlock;
            (*blk).magic = HEAP_MAGIC;
            (*blk).free = 1;
            (*blk).size = got * PAGE_SIZE - BLOCK_SZ;
            heap_insert_block(blk);
            base = next;
            got = 1;
        }
    }
    let blk = base as *mut HeapBlock;
    (*blk).magic = HEAP_MAGIC;
    (*blk).free = 1;
    (*blk).size = got * PAGE_SIZE - BLOCK_SZ;
    heap_insert_block(blk);
    heap_coalesce_all();
}

fn u64_to_dec(mut v: u64, buf: &mut [u8; 20]) -> usize {
    if v == 0 { buf[0]=b'0'; return 1; }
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
    unsafe { HEAP_HEAD = core::ptr::null_mut(); }
    spinlock::spinlock_init(core::ptr::addr_of_mut!(HEAP_LOCK));
    spinlock::spinlock_init(core::ptr::addr_of_mut!(SLAB_LOCK));
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe { heap_grow(0) };
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    serial::swrite(b"[KLOG] Heap inicializado (slab+best-fit)\n\0".as_ptr());
    heap_log_stats();
}

#[no_mangle]
pub extern "C" fn kmalloc(size_in: usize) -> *mut u8 {
    if size_in == 0 { return core::ptr::null_mut(); }
    let size = (size_in + 7) & !7usize;
    // tenta slab para alocacoes pequenas (menos fragmentacao/mais rapido)
    if size <= 1024 {
        let p = unsafe { slab_alloc(size) };
        if !p.is_null() { return p; }
        // fallback para heap
    }
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(HEAP_LOCK));
    unsafe {
        let mut best: *mut HeapBlock = core::ptr::null_mut();
        let mut cur = HEAP_HEAD;
        while !cur.is_null() {
            if (*cur).magic != HEAP_MAGIC {
                spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
                // DIAG-HEAP: pa/magic/dump+classe do bloco na própria linha,
                // com throttle (1ª sempre, depois 1 a cada 100; `n` = total).
                let n = diag_log_gate(&HEAP_CORRUPT_SEEN, CORRUPT_LOG_EVERY);
                if n != 0 {
                    heap_corrupt_log(b"kmalloc\0", cur, n);
                }
                return core::ptr::null_mut();
            }
            if (*cur).free != 0 && (*cur).size >= size {
                if best.is_null() || (*cur).size < (*best).size {
                    best = cur;
                    if (*cur).size == size { break; }
                }
            }
            cur = (*cur).next;
        }
        if best.is_null() {
            heap_grow(size);
            cur = HEAP_HEAD;
            while !cur.is_null() {
                if (*cur).free != 0 && (*cur).size >= size {
                    if best.is_null() || (*cur).size < (*best).size { best = cur; }
                }
                cur = (*cur).next;
            }
        }
        if !best.is_null() {
            if (*best).size >= size + BLOCK_SZ + 16 {
                let split = (best as *mut u8).add(BLOCK_SZ + size) as *mut HeapBlock;
                (*split).magic = HEAP_MAGIC;
                (*split).free = 1;
                (*split).size = (*best).size - size - BLOCK_SZ;
                (*split).next = (*best).next;
                (*best).next = split;
                (*best).size = size;
            }
            (*best).free = 0;
            spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
            return (best as *mut u8).add(BLOCK_SZ);
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(HEAP_LOCK), f);
    core::ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn kfree(ptr: *mut u8) {
    if ptr.is_null() { return; }
    unsafe {
        // slab allocation?
        let sh = ptr.sub(SLAB_HDR_SZ) as *mut SlabHdr;
        if (*sh).magic == SLAB_MAGIC {
            slab_free_ptr(ptr);
            return;
        }
    }
    let blk = unsafe { (ptr.sub(BLOCK_SZ)) as *mut HeapBlock };
    if unsafe { (*blk).magic } != HEAP_MAGIC {
        // DIAG-HEAP: mesmo gate de corrupção do kmalloc/coalesce.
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
            // DIAG-HEAP: double-free no heap; PA do bloco na linha.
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
        heap_coalesce_all();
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
