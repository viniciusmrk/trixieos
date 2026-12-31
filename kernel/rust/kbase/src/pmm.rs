//! PMM completo em Rust (porta de pmm.c + crate kernel/rust/pmm):
//! bitmap físico com varredura por palavras (hint + uma volta),
//! setup via mmap do Multiboot2 e reservas fixas do mapa atual
//! (1MB inicial, faixa de user [4MB,32MB), região dos .drv e a
//! imagem do kernel+bitmap).

use crate::kstring;
use crate::serial;
use crate::spinlock;
use core::sync::atomic::{AtomicU32, Ordering};

const PAGE_SIZE: u64 = 4096;
// Espelho de MODULE_LOAD_ADDR/MODULE_REGION_SIZE (module.h).
const MODULE_LOAD_ADDR: u64 = 0x0200_0000;
const MODULE_REGION_SIZE: u64 = 32 * 1024 * 1024;
const MEM_AVAILABLE: u32 = 1;
const TAG_TYPE_END: u32 = 0;
const TAG_TYPE_MMAP: u32 = 6;

extern "C" {
    static _kernel_end: u8;
}

static mut BITMAP: *mut u8 = core::ptr::null_mut();
static mut BITMAP_SIZE: u64 = 0;
static mut TOTAL_PAGES: u64 = 0;
static mut FREE_PAGES_COUNT: u64 = 0;
static mut TOTAL_MEM: u64 = 0;
static mut HINT: u64 = 0;
static mut PMM_LOCK: u32 = 0;

// ---- DIAG-HEAP: throttle de logs de diagnóstico (padrão do crate:
// 1ª ocorrência sempre, depois 1 a cada DIAG_LOG_EVERY; `n` = total) ----
const DIAG_LOG_EVERY: u32 = 100;
static PMM_DFREE_SEEN: AtomicU32 = AtomicU32::new(0);       // double-free no free
static PMM_HEAPRANGE_SEEN: AtomicU32 = AtomicU32::new(0);   // alloc na faixa do heap

fn pmm_diag_gate(counter: &AtomicU32, every: u32) -> u32 {
    let n = counter.fetch_add(1, Ordering::Relaxed).wrapping_add(1);
    if n == 1 || n % every == 0 { n } else { 0 }
}

fn pmm_hex(v: u64) {
    let mut digs = [0u8; 19];
    digs[0] = b'0';
    digs[1] = b'x';
    let mut n = v;
    let mut i = 0usize;
    while i < 16 {
        let d = (n & 0xF) as u8;
        digs[2 + 15 - i] = if d < 10 { b'0' + d } else { b'A' + (d - 10) };
        n >>= 4;
        i += 1;
    }
    digs[18] = 0;
    serial::swrite(digs.as_ptr());
}

// ---- Buddy coalescing (bitmap-backed, seguro com API atual) ----
const MAX_ORDER: usize = 11; // ate 1024 paginas (4MB)
static mut BUDDY_READY: bool = false;

fn ceil_order(pages: u64) -> usize {
    let mut o = 0usize;
    let mut sz: u64 = 1;
    while sz < pages && o + 1 < MAX_ORDER { sz <<= 1; o += 1; }
    o
}
fn order_size(o: usize) -> u64 { 1u64 << o }
fn is_pow2(x: u64) -> bool { x != 0 && (x & (x - 1)) == 0 }

unsafe fn run_is_free(start: u64, count: u64) -> bool {
    if start + count > TOTAL_PAGES { return false; }
    let mut j = 0u64;
    while j < count { if bit_test(start + j) { return false; } j += 1; }
    true
}

/// DIAG-HEAP: nº de bits USADOS no run (bit setado = frame em uso).
/// Usado para detectar double-free (run com bits já livres).
unsafe fn used_bits_in_run(start: u64, count: u64) -> u64 {
    let mut j = 0u64;
    let mut used: u64 = 0;
    while j < count {
        let idx = start + j;
        if idx >= TOTAL_PAGES { break; }
        if bit_test(idx) { used += 1; }
        j += 1;
    }
    used
}
unsafe fn mark_run_free(start: u64, count: u64) {
    let mut j = 0u64;
    while j < count {
        let idx = start + j;
        if idx >= TOTAL_PAGES { break; }
        if bit_test(idx) { bit_clear(idx); FREE_PAGES_COUNT += 1; }
        j += 1;
    }
}
unsafe fn mark_run_used(start: u64, count: u64) {
    let mut j = 0u64;
    while j < count {
        let idx = start + j;
        if idx >= TOTAL_PAGES { break; }
        if !bit_test(idx) { bit_set(idx); if FREE_PAGES_COUNT > 0 { FREE_PAGES_COUNT -= 1; } }
        j += 1;
    }
}

/// Libera run e tenta coalescer com buddy (ordens power-of-two).
unsafe fn buddy_free_coalesce(mut idx: u64, mut count: u64) {
    // libera o range real
    mark_run_free(idx, count);
    if !BUDDY_READY { return; }
    // normaliza para ordem buddy (apenas quando pow2 e alinhado)
    if !is_pow2(count) { return; }
    let mut order = ceil_order(count);
    if order >= MAX_ORDER { return; }
    // sobe coalescendo buddies livres
    while order + 1 < MAX_ORDER {
        let sz = order_size(order);
        if (idx % sz) != 0 { break; }
        let buddy = idx ^ sz;
        if buddy + sz > TOTAL_PAGES { break; }
        if !run_is_free(buddy, sz) { break; }
        // buddy já está livre no bitmap; apenas merge lógico (mantemos bitmap livre)
        if buddy < idx { idx = buddy; }
        count = sz * 2;
        order += 1;
    }
    let _ = count; // bitmap já reflete; coalescência aqui reduz fragmentação lógica
}

/// Aloca bloco buddy (pow2) procurando alinhado por ordem.
unsafe fn buddy_alloc(count: u64) -> i64 {
    if !BUDDY_READY || count == 0 { return -1; }
    if !is_pow2(count) { return -1; }
    let order = ceil_order(count);
    if order >= MAX_ORDER { return -1; }
    let sz = order_size(order);
    // busca alinhada por ordem
    let mut idx: u64 = (HINT / sz) * sz;
    let mut examined: u64 = 0;
    while examined < TOTAL_PAGES {
        if idx + sz <= TOTAL_PAGES && run_is_free(idx, sz) {
            mark_run_used(idx, sz);
            HINT = idx + sz;
            if HINT >= TOTAL_PAGES { HINT = 0; }
            return idx as i64;
        }
        idx += sz;
        if idx + sz > TOTAL_PAGES { idx = 0; }
        examined += sz;
        if examined == 0 { break; }
    }
    -1
}

#[inline]
unsafe fn bit_test(idx: u64) -> bool {
    unsafe { BITMAP.add((idx / 8) as usize).read() & (1u8 << (idx % 8)) != 0 }
}
#[inline]
unsafe fn bit_set(idx: u64) {
    unsafe {
        let p = BITMAP.add((idx / 8) as usize);
        p.write(p.read() | (1u8 << (idx % 8)));
    }
}
#[inline]
unsafe fn bit_clear(idx: u64) {
    unsafe {
        let p = BITMAP.add((idx / 8) as usize);
        p.write(p.read() & !(1u8 << (idx % 8)));
    }
}

unsafe fn mark_region(base: u64, len: u64, available: bool) {
    unsafe {
        let start = base / PAGE_SIZE;
        let mut end = (base + len + PAGE_SIZE - 1) / PAGE_SIZE;
        if end > TOTAL_PAGES {
            end = TOTAL_PAGES;
        }
        for i in start..end {
            if available {
                if bit_test(i) {
                    bit_clear(i);
                    FREE_PAGES_COUNT += 1;
                }
            } else if !bit_test(i) {
                bit_set(i);
                if FREE_PAGES_COUNT > 0 {
                    FREE_PAGES_COUNT -= 1;
                }
            }
        }
    }
}

fn word_at(word_idx: u64) -> u64 {
    // Bytes além do bitmap contam como usados (0xFF).
    let mut w: u64 = 0;
    for k in 0..8u64 {
        let bi = word_idx * 8 + k;
        let byte = if bi < unsafe { BITMAP_SIZE } {
            unsafe { BITMAP.add(bi as usize).read() }
        } else {
            0xFF
        };
        w |= (byte as u64) << (8 * k);
    }
    w
}

/// Aloca run contíguo (hint + uma volta; runs não cruzam o fim).
/// Caller segura o pmm_lock.
unsafe fn alloc_run(count: u32) -> i64 {
    if count == 0 {
        return -1;
    }
    let count = count as u64;
    unsafe {
        if BITMAP.is_null() || TOTAL_PAGES == 0 || count > TOTAL_PAGES {
            return -1;
        }
        let total = TOTAL_PAGES;
        if HINT >= total {
            HINT = 0;
        }
        let mut examined: u64 = 0;
        let mut idx = HINT;
        let mut run_start: u64 = 0;
        let mut run: u64 = 0;
        while examined < total {
            let widx = idx / 64;
            let off = (idx % 64) as u32;
            let mut freebits = !word_at(widx) >> off;
            let in_word = 64 - off as u64;
            let to_total_end = total - idx;
            let take = in_word.min(to_total_end).min(total - examined);
            if take < 64 {
                freebits &= (1u64 << take) - 1;
            }
            if freebits == 0 {
                run = 0;
                examined += take;
                idx += take;
                if idx >= total {
                    idx = 0;
                }
                continue;
            }
            let tz = freebits.trailing_zeros() as u64;
            if tz > 0 {
                run = 0;
                run_start = idx + tz;
            } else if run == 0 {
                run_start = idx;
            }
            let lead = (freebits >> tz).trailing_ones() as u64;
            run += lead;
            if run >= count && run_start + count <= total {
                let start = run_start;
                for j in 0..count {
                    bit_set(start + j);
                }
                FREE_PAGES_COUNT -= count;
                HINT = start + count;
                if HINT >= total {
                    HINT = 0;
                }
                return start as i64;
            }
            examined += tz + lead;
            idx += tz + lead;
            if idx >= total {
                idx = 0;
                run = 0;
            }
        }
        -1
    }
}

unsafe fn free_index(idx: u64) {
    unsafe {
        if BITMAP.is_null() || idx >= TOTAL_PAGES {
            return;
        }
        if bit_test(idx) {
            bit_clear(idx);
            FREE_PAGES_COUNT += 1;
        }
    }
}

fn serial_dec(v: u64) {
    let mut nb = [0u8; 24];
    let mut ni = 0usize;
    let mut t = [0u8; 24];
    let mut tj = 0usize;
    let mut v = v;
    if v == 0 {
        t[tj] = b'0';
        tj += 1;
    }
    while v > 0 {
        t[tj] = b'0' + (v % 10) as u8;
        tj += 1;
        v /= 10;
    }
    while tj > 0 {
        tj -= 1;
        nb[ni] = t[tj];
        ni += 1;
    }
    nb[ni] = 0;
    serial::swrite(nb.as_ptr());
}

#[no_mangle]
pub extern "C" fn pmm_init(mb_info_addr: u32) {
    unsafe {
        let mut tag = (mb_info_addr as *const u8).add(8);
        let mut mmap: *const u8 = core::ptr::null();
        let mut max_addr: u64 = 0;
        loop {
            let ty = (tag as *const u32).read();
            if ty == TAG_TYPE_END {
                break;
            }
            let tsize = (tag as *const u32).add(1).read() as usize;
            if ty == TAG_TYPE_MMAP {
                mmap = tag;
            }
            tag = tag.add((tsize + 7) & !7);
        }
        if mmap.is_null() {
            serial::swrite("[KLOG] PMM: mmap não encontrada\n\0".as_ptr());
            return;
        }
        let entry_size = (mmap as *const u32).add(2).read() as usize;
        let mmap_size = (mmap as *const u32).add(1).read() as usize;
        let entries = mmap.add(16);
        let mut e = entries;
        let mmap_end = mmap.add(mmap_size);
        while (e as usize) < (mmap_end as usize) {
            let addr = (e as *const u64).read();
            let len = (e as *const u64).add(1).read();
            let etype = (e as *const u32).add(4).read();
            let top = addr + len;
            if etype == MEM_AVAILABLE && top > max_addr {
                max_addr = top;
            }
            if etype == MEM_AVAILABLE {
                TOTAL_MEM += len;
            }
            if entry_size == 0 {
                break;
            }
            e = e.add(entry_size);
        }
        TOTAL_PAGES = max_addr / PAGE_SIZE;
        if TOTAL_PAGES > (64u64 << 30) / PAGE_SIZE {
            TOTAL_PAGES = (64u64 << 30) / PAGE_SIZE;
        }
        if TOTAL_MEM > (64u64 << 30) {
            TOTAL_MEM = 64u64 << 30;
        }
        BITMAP_SIZE = (TOTAL_PAGES + 7) / 8;
        let bitmap_addr = (core::ptr::addr_of!(_kernel_end) as u64 + PAGE_SIZE - 1) & !(PAGE_SIZE - 1);
        BITMAP = bitmap_addr as *mut u8;
        kstring::memset(BITMAP, 0xFF, BITMAP_SIZE as usize);
        FREE_PAGES_COUNT = 0;
        let mut e = entries;
        while (e as usize) < (mmap_end as usize) {
            let addr = (e as *const u64).read();
            let len = (e as *const u64).add(1).read();
            let etype = (e as *const u32).add(4).read();
            if etype == MEM_AVAILABLE {
                mark_region(addr, len, true);
            }
            if entry_size == 0 {
                break;
            }
            e = e.add(entry_size);
        }
        mark_region(0, 0x10_0000, false);
        // [4MB,32MB) nunca vai para o kernel: colide com o código
        // de usuário (ELF em 16MB) nos clones de PML4.
        mark_region(0x40_0000, 0x200_0000 - 0x40_0000, false);
        // Região de carga dos .drv (identidade VA==phys p/ o bump).
        mark_region(MODULE_LOAD_ADDR, MODULE_REGION_SIZE, false);
        let kernel_end = bitmap_addr + BITMAP_SIZE;
        mark_region(0x10_0000, kernel_end - 0x10_0000, false);
    }
    spinlock::spinlock_init(core::ptr::addr_of_mut!(PMM_LOCK));
    unsafe { BUDDY_READY = true; }
    serial::swrite(b"[KLOG] PMM buddy+bitmap inicializado total=\0".as_ptr());
    serial_dec(unsafe { TOTAL_MEM } / (1024 * 1024));
    serial::swrite(b" MiB livres=\0".as_ptr());
    serial_dec(unsafe { FREE_PAGES_COUNT } / (1024 * 1024 / 4096));
    serial::swrite(b" MiB\n\0".as_ptr());
}

pub(crate) fn alloc_pages_rust(count: u32) -> *mut u8 {
    if count == 0 { return core::ptr::null_mut(); }
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(PMM_LOCK));
    let idx = unsafe {
        let b = buddy_alloc(count as u64);
        if b >= 0 { b } else { alloc_run(count) }
    };
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(PMM_LOCK), f);
    if idx < 0 { return core::ptr::null_mut(); }
    let addr = (idx as u64 * PAGE_SIZE) as *mut u8;
    // DIAG-HEAP: alocação caiu na faixa do header do heap [0x4000000,
    // 0x4040000). Barato: 2 comparações no caminho quente; o gate atômico
    // só roda quando a faixa casa.
    const HEAP_HDR_LO: u64 = 0x0400_0000;
    const HEAP_HDR_HI: u64 = 0x0404_0000;
    let a = addr as u64;
    if a >= HEAP_HDR_LO && a < HEAP_HDR_HI {
        let n = pmm_diag_gate(&PMM_HEAPRANGE_SEEN, DIAG_LOG_EVERY);
        if n != 0 {
            serial::swrite(b"[KLOG] PMM: alloc na faixa do heap pa=\0".as_ptr());
            pmm_hex(a);
            serial::swrite(b" count=\0".as_ptr());
            serial_dec(count as u64);
            serial::swrite(b" n=\0".as_ptr());
            serial_dec(n as u64);
            serial::swrite(b"\n\0".as_ptr());
        }
    }
    kstring::memset(addr, 0, (count as usize) * PAGE_SIZE as usize);
    addr
}

pub(crate) fn alloc_page_rust() -> *mut u8 {
    alloc_pages_rust(1)
}

pub(crate) fn free_pages_rust(page: *mut u8, count: u32) {
    if count == 0 { return; }
    let idx = page as u64 / PAGE_SIZE;
    if idx >= unsafe { TOTAL_PAGES } { return; }
    let f = spinlock::spinlock_acquire_irqsave(core::ptr::addr_of_mut!(PMM_LOCK));
    unsafe {
        // DIAG-HEAP: double-free = algum bit do run já está livre.
        // Barato: run de 1 página = 1 bit_test; runs maiores pagam o mesmo
        // loop que o free em si. Loga UMA linha por evento (não por página).
        let cnt = count as u64;
        let already_free: u64 = if cnt == 1 {
            if bit_test(idx) { 0 } else { 1 }
        } else {
            let used = used_bits_in_run(idx, cnt);
            cnt.saturating_sub(used)
        };
        if already_free > 0 {
            let n = pmm_diag_gate(&PMM_DFREE_SEEN, DIAG_LOG_EVERY);
            if n != 0 {
                serial::swrite(b"[KLOG] PMM: DOUBLE FREE idx=\0".as_ptr());
                serial_dec(idx);
                serial::swrite(b" pa=\0".as_ptr());
                pmm_hex(page as u64);
                serial::swrite(b" count=\0".as_ptr());
                serial_dec(cnt);
                serial::swrite(b" ja_livres=\0".as_ptr());
                serial_dec(already_free);
                serial::swrite(b" n=\0".as_ptr());
                serial_dec(n as u64);
                serial::swrite(b"\n\0".as_ptr());
            }
        }
        if already_free == 0 {
            // Caminho normal: run inteira alocada (bits USED), pow2 alinhada
            // ou nao; buddy_free_coalesce limpa os bits e faz merge logico.
            buddy_free_coalesce(idx, count as u64);
        } else {
            // Double-free total ou parcial: NUNCA liberar a run inteira nem
            // coalescer o bloco duplicado (buddy de ordens power-of-two
            // alinhadas). O bitmap e' por pagina (bit 1=USED, 0=FREE), entao
            // libera-se somente cada pagina ainda marcada USED; paginas ja'
            // livres ficam intocadas e FREE_PAGES_COUNT nao sofre double-add.
            let mut j = 0u64;
            while j < cnt {
                let pidx = idx + j;
                if pidx < TOTAL_PAGES && bit_test(pidx) {
                    mark_run_free(pidx, 1);
                }
                j += 1;
            }
        }
    }
    spinlock::spinlock_release_irqrestore(core::ptr::addr_of_mut!(PMM_LOCK), f);
}

pub(crate) fn free_page_rust(page: *mut u8) {
    free_pages_rust(page, 1);
}

#[no_mangle]
pub extern "C" fn pmm_alloc_pages(count: u32) -> *mut u8 {
    alloc_pages_rust(count)
}

#[no_mangle]
pub extern "C" fn pmm_alloc_page() -> *mut u8 {
    alloc_page_rust()
}

#[no_mangle]
pub extern "C" fn pmm_free_page(page: *mut u8) {
    free_page_rust(page);
}

#[no_mangle]
pub extern "C" fn pmm_total_memory() -> u64 {
    unsafe { TOTAL_MEM }
}

/// Varredura do bitmap: fonte autoritativa de páginas livres.
#[no_mangle]
pub extern "C" fn pmm_free_memory() -> u64 {
    unsafe {
        if BITMAP.is_null() {
            return FREE_PAGES_COUNT * PAGE_SIZE;
        }
        let mut free_pages: u64 = 0;
        for i in 0..BITMAP_SIZE {
            let mut b = BITMAP.add(i as usize).read();
            let mut used_bits: u64 = 0;
            while b != 0 {
                used_bits += (b & 1) as u64;
                b >>= 1;
            }
            free_pages += 8 - used_bits;
        }
        free_pages * PAGE_SIZE
    }
}
