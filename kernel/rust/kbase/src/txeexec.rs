//! Carregador de executáveis `.txe` v1 (ver docs/FORMATO-TXE.md).
//!
//! Header fixo de 128 B + corpo flat file-backed em `load_base`, BSS eager e
//! stack inicial eager no novo PML4 do processo. Toda falha posterior à criação
//! do PML4 é limpa pelo `Drop` de `Pml4Guard`.

use crate::ext2;
use crate::pmm;
use crate::serial;
use crate::vmm;

pub const TXE_MAGIC: [u8; 4] = *b"TXE\0";
pub const TXE_FLAG_GUI: u32 = 1 << 0;
pub const TXE_FLAG_NO_WINDOW: u32 = 1 << 1;
pub const TXE_FLAG_GFX_SERVER: u32 = 1 << 2;
const TXE_FLAGS_KNOWN: u32 = TXE_FLAG_GUI | TXE_FLAG_NO_WINDOW | TXE_FLAG_GFX_SERVER;
const TXE_VERSION: u32 = 1;
const TXE_HEADER_SIZE: usize = 128;
const TXE_LOAD_BASE: u64 = 0x0100_0000;
const TXE_IMAGE_END: u64 = 0x0F00_0000;
const TXE_MAX_FILE_SIZE: u64 = 64 * 1024 * 1024;
const STACK_TOP: u64 = 0x8000_0000;
const CHUNK_PAGES: usize = 64;

#[repr(C, packed)]
pub struct TxeHeader {
    pub magic: [u8; 4],
    pub version: u32,
    pub header_size: u32,
    pub flags: u32,
    pub load_base: u64,
    pub entry_offset: u32,
    pub image_size: u32,
    pub bss_size: u32,
    pub rx_size: u32,
    pub stack_size: u32,
    pub heap_initial: u32,
    pub win_w: u16,
    pub win_h: u16,
    pub win_min_w: u16,
    pub win_min_h: u16,
    pub abi_version: u32,
    pub checksum: u32,
    pub name: [u8; 32],
    pub reserved: [u8; 32],
}

const _: () = assert!(core::mem::size_of::<TxeHeader>() == TXE_HEADER_SIZE);

pub struct TxeLoaded {
    pub entry: u64,
    pub pml4: u64,
    pub stack_top: u64,
    pub stack_size: u32,
    pub heap_initial: u32,
    pub flags: u32,
    pub win_w: u16,
    pub win_h: u16,
    pub win_min_w: u16,
    pub win_min_h: u16,
    pub name: [u8; 32],
}

struct Pml4Guard(*mut u64);

impl Drop for Pml4Guard {
    fn drop(&mut self) {
        crate::vmm::vmm_release_user_pml4(self.0);
    }
}

fn validate_header(h: &TxeHeader, file_size: u64) -> bool {
    let magic = h.magic;
    let version = h.version;
    let header_size = h.header_size;
    let flags = h.flags;
    let load_base = h.load_base;
    let entry_offset = h.entry_offset;
    let image_size = h.image_size;
    let bss_size = h.bss_size;
    let rx_size = h.rx_size;
    let stack_size = h.stack_size;
    let heap_initial = h.heap_initial;
    let reserved = h.reserved;

    // Cada rejeicao loga o motivo antes do `return false` (ordem e condicoes
    // identicas as do `||` agregado original: bool inalterado).
    if magic != TXE_MAGIC {
        serial::swrite(b"[KLOG] txe: magic\n\0".as_ptr());
        return false;
    }
    if version != TXE_VERSION {
        serial::swrite(b"[KLOG] txe: version\n\0".as_ptr());
        return false;
    }
    if header_size as usize != TXE_HEADER_SIZE {
        serial::swrite(b"[KLOG] txe: header_size\n\0".as_ptr());
        return false;
    }
    if file_size != header_size as u64 + image_size as u64 {
        serial::swrite(b"[KLOG] txe: size\n\0".as_ptr());
        return false;
    }
    if flags & !TXE_FLAGS_KNOWN != 0 {
        serial::swrite(b"[KLOG] txe: flags\n\0".as_ptr());
        return false;
    }
    let mut i = 0usize;
    while i < reserved.len() {
        if reserved[i] != 0 {
            serial::swrite(b"[KLOG] txe: reserved\n\0".as_ptr());
            return false;
        }
        i += 1;
    }
    if load_base != TXE_LOAD_BASE {
        serial::swrite(b"[KLOG] txe: load_base\n\0".as_ptr());
        return false;
    }
    if image_size == 0 || image_size & 0xFFF != 0 {
        serial::swrite(b"[KLOG] txe: image\n\0".as_ptr());
        return false;
    }
    if bss_size & 0xFFF != 0 {
        serial::swrite(b"[KLOG] txe: bss\n\0".as_ptr());
        return false;
    }
    let mem_size = match image_size.checked_add(bss_size) {
        Some(m) => m,
        None => {
            serial::swrite(b"[KLOG] txe: mem_size\n\0".as_ptr());
            return false;
        }
    };
    if mem_size == 0 || mem_size & 0xFFF != 0 {
        serial::swrite(b"[KLOG] txe: mem_size\n\0".as_ptr());
        return false;
    }
    let end_va = match load_base.checked_add(mem_size as u64) {
        Some(v) => v,
        None => {
            serial::swrite(b"[KLOG] txe: va\n\0".as_ptr());
            return false;
        }
    };
    if end_va > TXE_IMAGE_END {
        serial::swrite(b"[KLOG] txe: va\n\0".as_ptr());
        return false;
    }
    if rx_size == 0 || rx_size & 0xFFF != 0 || rx_size > image_size {
        serial::swrite(b"[KLOG] txe: rx_size\n\0".as_ptr());
        return false;
    }
    if entry_offset >= rx_size {
        serial::swrite(b"[KLOG] txe: entry\n\0".as_ptr());
        return false;
    }
    if stack_size & 0xFFF != 0 || stack_size < 0x1_0000 || stack_size > 0x40_0000 {
        serial::swrite(b"[KLOG] txe: stack\n\0".as_ptr());
        return false;
    }
    if heap_initial & 0xFFF != 0 || heap_initial > 0x0400_0000 {
        serial::swrite(b"[KLOG] txe: heap\n\0".as_ptr());
        return false;
    }
    true
}

const fn build_crc_table() -> [u32; 256] {
    let mut table = [0u32; 256];
    let mut i = 0usize;
    while i < 256 {
        let mut c = i as u32;
        let mut j = 0;
        while j < 8 {
            c = if c & 1 != 0 {
                (c >> 1) ^ 0xEDB8_8320
            } else {
                c >> 1
            };
            j += 1;
        }
        table[i] = c;
        i += 1;
    }
    table
}

const CRC_TABLE: [u32; 256] = build_crc_table();

fn crc32_update(mut c: u32, data: *const u8, len: usize) -> u32 {
    let mut i = 0usize;
    while i < len {
        let b = unsafe { data.add(i).read() };
        c = CRC_TABLE[((c ^ b as u32) & 0xFF) as usize] ^ (c >> 8);
        i += 1;
    }
    c
}

fn map_span(
    path: *const u8,
    pml4: *mut u64,
    va_start: u64,
    total_pages: usize,
    flags: u64,
    file_off: Option<usize>,
    crc_state: &mut u32,
) -> Result<(), i32> {
    let mut done = 0usize;
    while done < total_pages {
        let mut k = total_pages - done;
        if k > CHUNK_PAGES {
            k = CHUNK_PAGES;
        }
        let va = va_start + (done as u64) * 4096;
        let mut phys = [0u64; CHUNK_PAGES];
        let mut j = 0usize;
        while j < k {
            let pg = pmm::alloc_page_rust();
            if pg.is_null() {
                let mut f = 0usize;
                while f < j {
                    pmm::free_page_rust(phys[f] as *mut u8);
                    f += 1;
                }
                serial::swrite(b"[KLOG] txe: oom page\n\0".as_ptr());
                return Err(-1);
            }
            phys[j] = pg as u64;
            j += 1;
        }
        if vmm::vmm_map_range_in(pml4, va, phys.as_ptr(), k as u32, flags) != 0 {
            // Caminho frio: libera só os frames deste bloco que não ficaram
            // mapeados; os já mapeados pertencem ao PML4 e caem na guarda.
            // Compara com phys[i] (e não apenas != 0) porque o PML4 novo pode
            // herdar folhas de identidade do kernel nessas VAs.
            let mut i = 0usize;
            while i < k {
                let page_va = va + (i as u64) * 4096;
                if vmm::vmm_virt_to_phys_in(pml4, page_va) != phys[i] {
                    pmm::free_page_rust(phys[i] as *mut u8);
                }
                i += 1;
            }
            serial::swrite(b"[KLOG] txe: map fail\n\0".as_ptr());
            return Err(-1);
        }
        if let Some(base_off) = file_off {
            let mut i = 0usize;
            while i < k {
                let pa = phys[i];
                let off = base_off + (done + i) * 4096;
                let rd = ext2::vfs_read_at(path, pa as *mut u8, 4096, off);
                if rd != 4096 {
                    serial::swrite(b"[KLOG] txe: body read\n\0".as_ptr());
                    return Err(-1);
                }
                *crc_state = crc32_update(*crc_state, pa as *const u8, 4096);
                i += 1;
            }
        }
        done += k;
    }
    Ok(())
}

pub fn txe_load_user(path: *const u8) -> Result<TxeLoaded, i32> {
    unsafe {
        let mut st = ext2::VfsStat {
            inode: 0,
            typ: 0,
            size: 0,
        };
        if ext2::vfs_stat(path, &mut st) != 0 {
            serial::swrite(b"[KLOG] txe: stat io\n\0".as_ptr());
            return Err(-1);
        }
        let file_size = st.size as u64;
        if file_size < TXE_HEADER_SIZE as u64 || file_size > TXE_MAX_FILE_SIZE {
            serial::swrite(b"[KLOG] txe: file size\n\0".as_ptr());
            return Err(-1);
        }
        let mut hdr_buf = [0u8; TXE_HEADER_SIZE];
        if ext2::vfs_read_at(path, hdr_buf.as_mut_ptr(), TXE_HEADER_SIZE, 0)
            != TXE_HEADER_SIZE as i32
        {
            serial::swrite(b"[KLOG] txe: hdr read\n\0".as_ptr());
            return Err(-1);
        }
        let h = core::ptr::read_unaligned(hdr_buf.as_ptr() as *const TxeHeader);
        if !validate_header(&h, file_size) {
            // O motivo especifico ja foi logado dentro de validate_header.
            return Err(-1);
        }

        let load_base = h.load_base;
        let header_size = h.header_size as usize;
        let image_size = h.image_size;
        let bss_size = h.bss_size;
        let rx_size = h.rx_size;
        let stack_size = h.stack_size;
        let entry_offset = h.entry_offset;
        let checksum = h.checksum;
        let stack_bottom = STACK_TOP - stack_size as u64;

        let pml4 = vmm::vmm_new_user_pml4();
        if pml4.is_null() {
            serial::swrite(b"[KLOG] txe: oom pml4\n\0".as_ptr());
            return Err(-1);
        }
        let guard = Pml4Guard(pml4);

        let mut crc_state: u32 = 0xFFFF_FFFF;
        crc_state = crc32_update(crc_state, hdr_buf.as_ptr(), 0x3C);
        crc_state = crc32_update(crc_state, hdr_buf.as_ptr().add(0x40), TXE_HEADER_SIZE - 0x40);

        let rx_flags = vmm::FLAG_PRESENT | vmm::FLAG_USER;
        let rw_flags = vmm::FLAG_PRESENT
            | vmm::FLAG_USER
            | vmm::FLAG_WRITE
            | vmm::FLAG_NX;

        map_span(
            path,
            pml4,
            load_base,
            (rx_size / 4096) as usize,
            rx_flags,
            Some(header_size),
            &mut crc_state,
        )?;
        map_span(
            path,
            pml4,
            load_base + rx_size as u64,
            ((image_size - rx_size) / 4096) as usize,
            rw_flags,
            Some(header_size + rx_size as usize),
            &mut crc_state,
        )?;
        if bss_size > 0 {
            map_span(
                path,
                pml4,
                load_base + image_size as u64,
                (bss_size / 4096) as usize,
                rw_flags,
                None,
                &mut crc_state,
            )?;
        }
        map_span(
            path,
            pml4,
            stack_bottom,
            (stack_size / 4096) as usize,
            rw_flags,
            None,
            &mut crc_state,
        )?;

        let crc = crc_state ^ 0xFFFF_FFFF;
        if crc != checksum {
            serial::swrite(b"[KLOG] txe: crc\n\0".as_ptr());
            return Err(-1);
        }

        let loaded = TxeLoaded {
            entry: load_base + entry_offset as u64,
            pml4: pml4 as u64,
            stack_top: STACK_TOP,
            stack_size,
            heap_initial: h.heap_initial,
            flags: h.flags,
            win_w: h.win_w,
            win_h: h.win_h,
            win_min_w: h.win_min_w,
            win_min_h: h.win_min_h,
            name: h.name,
        };
        core::mem::forget(guard);
        Ok(loaded)
    }
}
