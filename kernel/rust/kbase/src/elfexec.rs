//! Carregador ELF de usuário (porta de elf.c): PT_LOADs em novo
//! PML4, BSS sob demanda (demand pager), pilha de 512KB no topo
//! de 2GB (cresce até 4MB via fault).

use crate::ext2;
use crate::heap;
use crate::kstring;
use crate::pmm;
use crate::serial;
use crate::vmm;

const PT_LOAD: u32 = 1;
const PF_X: u32 = 1;
const PF_W: u32 = 2;
// Espelho de MODULE_LOAD_ADDR/MODULE_REGION_SIZE (module.rs). Um PT_LOAD
// de usuário que cubra este range sobrescreve o identity-map do módulo no
// CR3 do processo; o shim troca p/ CR3 kernel nas chamadas ao módulo, mas o
// caso fica visível no bootlog para diagnóstico.
const MODULE_REGION_START: u64 = 0x0200_0000;
const MODULE_REGION_END: u64 = 0x0400_0000;

fn serial_hex64_u(v: u64) {
    let mut n = v;
    let mut digs = [0u8; 16];
    let mut i = 0usize;
    while i < 16 {
        digs[15 - i] = match (n & 0xF) as u32 {
            0..=9 => b'0' + (n & 0xF) as u8,
            _ => b'A' + ((n & 0xF) as u8 - 10),
        };
        n >>= 4;
        i += 1;
    }
    serial::swrite(b"0x\0".as_ptr());
    serial::swrite(digs.as_ptr());
}

#[repr(C, packed)]
struct Elf64Ehdr {
    e_ident: [u8; 16],
    e_type: u16,
    e_machine: u16,
    e_version: u32,
    e_entry: u64,
    e_phoff: u64,
    e_shoff: u64,
    e_flags: u32,
    e_ehsize: u16,
    e_phentsize: u16,
    e_phnum: u16,
    e_shentsize: u16,
    e_shnum: u16,
    e_shstrndx: u16,
}

#[repr(C, packed)]
struct Elf64Phdr {
    p_type: u32,
    p_flags: u32,
    p_offset: u64,
    p_vaddr: u64,
    p_paddr: u64,
    p_filesz: u64,
    p_memsz: u64,
    p_align: u64,
}

#[no_mangle]
pub extern "C" fn elf_load_user(
    path: *const u8,
    entry_out: *mut u64,
    pml4_out: *mut u64,
    stack_top_out: *mut u64,
    bss_ranges: *mut [u64; 2],
    bss_n_out: *mut i32,
) -> i32 {
    unsafe {
        if !bss_n_out.is_null() {
            *bss_n_out = 0;
        }
        let mut st = crate::ext2::VfsStat {
            inode: 0,
            typ: 0,
            size: 0,
        };
        if ext2::vfs_stat(path, &mut st) != 0 {
            return -1;
        }
        if (st.size as usize) < core::mem::size_of::<Elf64Ehdr>() || st.size > 32 * 1024 * 1024 {
            return -1;
        }
        let buf = heap::kmalloc(st.size as usize);
        if buf.is_null() {
            return -1;
        }
        let rd = ext2::vfs_read(path, buf, st.size as usize);
        if rd < st.size as i32 {
            heap::kfree(buf);
            return -1;
        }
        let eh = buf as *const Elf64Ehdr;
        if (*eh).e_ident[0] != 0x7F
            || (*eh).e_ident[1] != b'E'
            || (*eh).e_ident[2] != b'L'
            || (*eh).e_ident[3] != b'F'
        {
            heap::kfree(buf);
            return -1;
        }
        if (*eh).e_phentsize as usize != core::mem::size_of::<Elf64Phdr>() {
            heap::kfree(buf);
            return -1;
        }
        // Arquitetura alvo fixa: ELF64 (EI_CLASS=2), little-endian
        // (EI_DATA=1), EM_X86_64 (62). Sem isso o loader interpretaria
        // phdrs de outra arquitetura como x86_64.
        if (*eh).e_ident[4] != 2 || (*eh).e_ident[5] != 1 || (*eh).e_machine != 62 {
            serial::swrite(b"[KLOG] elf: EI_CLASS/EI_DATA/e_machine nao suportado\n\0".as_ptr());
            heap::kfree(buf);
            return -1;
        }
        // Tabela de phdrs deve existir e caber inteira no arquivo: sem esses
        // limites o loop abaixo leria fora do buffer (OOB em ring0).
        if (*eh).e_phnum == 0 {
            serial::swrite(b"[KLOG] elf: e_phnum == 0\n\0".as_ptr());
            heap::kfree(buf);
            return -1;
        }
        if (*eh).e_phoff < 64 {
            serial::swrite(b"[KLOG] elf: e_phoff < tamanho do Ehdr\n\0".as_ptr());
            heap::kfree(buf);
            return -1;
        }
        let phoff_end = match ((*eh).e_phoff as u64).checked_add((*eh).e_phnum as u64 * 56u64) {
            Some(v) => v,
            None => {
                serial::swrite(b"[KLOG] elf: overflow e_phoff+e_phnum*56\n\0".as_ptr());
                heap::kfree(buf);
                return -1;
            }
        };
        if phoff_end > st.size as u64 {
            serial::swrite(b"[KLOG] elf: tabela de phdrs fora do arquivo\n\0".as_ptr());
            heap::kfree(buf);
            return -1;
        }
        let entry = (*eh).e_entry;
        if entry == 0 || entry < 0x1000 {
            serial::swrite(b"[KLOG] elf: entry invalido\n\0".as_ptr());
            heap::kfree(buf);
            return -1;
        }
        let pml4 = vmm::vmm_new_user_pml4();
        if pml4.is_null() {
            heap::kfree(buf);
            return -1;
        }
        let mut entry_ok = false;
        let mut overlap_warned = false;
        // DIAG-HEAP: loga (1x por load) cópia pa==va (folha de identidade
        // no lugar da página de usuário recém-mapeada; H1/H2).
        let mut ident_warned = false;
        for i in 0..(*eh).e_phnum {
            let ph = (buf.add((*eh).e_phoff as usize + i as usize * (*eh).e_phentsize as usize))
                as *const Elf64Phdr;
            if (*ph).p_type != PT_LOAD {
                continue;
            }
            let p_vaddr = (*ph).p_vaddr;
            let p_memsz = (*ph).p_memsz;
            let p_filesz = (*ph).p_filesz;
            let p_offset = (*ph).p_offset;
            let user_limit: u64 = 0x0000_7fff_ffff_ffff;

            // validações de segmento
            if p_filesz > p_memsz {
                serial::swrite(b"[KLOG] elf: p_filesz > p_memsz\n\0".as_ptr());
                heap::kfree(buf);
                return -1;
            }
            let file_end_off = match (p_offset as usize).checked_add(p_filesz as usize) {
                Some(v) => v,
                None => {
                    serial::swrite(b"[KLOG] elf: overflow offset+filesz\n\0".as_ptr());
                    heap::kfree(buf);
                    return -1;
                }
            };
            if file_end_off > st.size as usize {
                serial::swrite(b"[KLOG] elf: segmento fora do arquivo\n\0".as_ptr());
                heap::kfree(buf);
                return -1;
            }
            // ELF legitimo: p_vaddr pode nao ser page-aligned, mas deve ser
            // congruente a p_offset mod PAGE_SIZE. O mapeamento/copia abaixo
            // ja alinha para baixo (seg_start = p_vaddr & !0xFFF) e copia a
            // partir de (p_vaddr - seg_start) no destino.
            if (p_vaddr % 0x1000) != (p_offset % 0x1000) {
                serial::swrite(b"[KLOG] elf: p_vaddr nao congrue com p_offset\n\0".as_ptr());
                heap::kfree(buf);
                return -1;
            }
            let seg_vend = match p_vaddr.checked_add(p_memsz) {
                Some(v) => v,
                None => {
                    serial::swrite(b"[KLOG] elf: overflow vaddr+memsz\n\0".as_ptr());
                    heap::kfree(buf);
                    return -1;
                }
            };
            if seg_vend > user_limit {
                serial::swrite(b"[KLOG] elf: segmento acima do USER_LIMIT\n\0".as_ptr());
                heap::kfree(buf);
                return -1;
            }

            let seg_start = p_vaddr & !0xFFFu64;
            let seg_end = ((p_vaddr + p_memsz) + 0xFFF) & !0xFFFu64;
            let mut file_end = ((p_vaddr + p_filesz) + 0xFFF) & !0xFFFu64;
            if file_end > seg_end {
                file_end = seg_end;
            }
            if !overlap_warned && seg_start < MODULE_REGION_END && seg_end > MODULE_REGION_START {
                overlap_warned = true;
                serial::swrite(b"[KLOG] elf: AVISO PT_LOAD sobrepoe regiao de modulos path=\0".as_ptr());
                if !path.is_null() {
                    serial::swrite(path);
                }
                serial::swrite(b" seg=0x\0".as_ptr());
                serial_hex64_u(seg_start);
                serial::swrite(b"..0x\0".as_ptr());
                serial_hex64_u(seg_end);
                serial::swrite(b"\n\0".as_ptr());
            }

            // entry deve cair dentro de algum PT_LOAD mapeado
            if entry >= p_vaddr && entry < seg_vend {
                entry_ok = true;
            }
            let mut flags = vmm::FLAG_PRESENT | vmm::FLAG_USER;
            if (*ph).p_flags & PF_W != 0 {
                flags |= vmm::FLAG_WRITE;
            }
            let _ = PF_X;
            if file_end < seg_end && !bss_ranges.is_null() && !bss_n_out.is_null() && *bss_n_out < 16 {
                let idx = *bss_n_out as usize;
                (*bss_ranges.add(idx))[0] = file_end;
                (*bss_ranges.add(idx))[1] = seg_end;
                *bss_n_out += 1;
            }
            let mut va = seg_start;
            let mut seg_fail = 0i32;
            while va < seg_end {
                let pg = pmm::alloc_page_rust();
                if pg.is_null() {
                    serial::swrite(b"[KLOG] elf: sem frames para segmento em 0x\0".as_ptr());
                    serial_hex64_u(va);
                    serial::swrite(b"\n\0".as_ptr());
                    // não mata todo o load por falta de uma página do BSS;
                    // páginas não mapeadas ainda são tratadas pelo demand paging
                    // (se estiverem em bss_ranges) ou matam a tarefa com diagnóstico.
                    seg_fail = 1;
                    break;
                }
                kstring::memset(pg, 0, 4096);
                if vmm::vmm_map_page_in(pml4, va, pg as u64, flags) != 0 {
                    pmm::free_page_rust(pg);
                    serial::swrite(b"[KLOG] elf: mapeamento falhou em 0x\0".as_ptr());
                    serial_hex64_u(va);
                    serial::swrite(b"\n\0".as_ptr());
                    seg_fail = 1;
                    break;
                }
                va += 0x1000;
            }
            // se faltou frame no meio do segmento, ainda avança o cursor para
            // não desalinhar os próximos segmentos (o demand paging completa).
            if seg_fail != 0 {
                va = seg_end;
            }
            let mut off = 0u64;
            while off < (*ph).p_filesz {
                let va = (*ph).p_vaddr + off;
                let pa = vmm::vmm_virt_to_phys_in(pml4, va);
                if pa == 0 {
                    off += 0x1000;
                    continue;
                }
                // DIAG-HEAP: pa==va = folha de identidade do kernel no lugar
                // da página de usuário recém-mapeada (a cópia via pa==VA
                // identity pode ser o escritor que corrompe o heap em
                // 0x4000000). Uma linha por load, com va/path.
                if !ident_warned && pa == va {
                    ident_warned = true;
                    serial::swrite(b"[KLOG] elf: copia identidade pa==va path=\0".as_ptr());
                    if !path.is_null() {
                        serial::swrite(path);
                    }
                    serial::swrite(b" va=\0".as_ptr());
                    serial_hex64_u(va);
                    serial::swrite(b"\n\0".as_ptr());
                }
                let mut chunk = 0x1000u64 - (va & 0xFFF);
                if chunk > (*ph).p_filesz - off {
                    chunk = (*ph).p_filesz - off;
                }
                kstring::memcpy(
                    pa as *mut u8,
                    buf.add((*ph).p_offset as usize + off as usize),
                    chunk as usize,
                );
                off += chunk;
            }
        }
        if !entry_ok {
            serial::swrite(b"[KLOG] elf: entry fora de PT_LOAD\n\0".as_ptr());
            heap::kfree(buf);
            // pml4 fica órfão aqui (sem free dedicado exposto), mas o load falha
            // e evita spawnar tarefa com RIP inválido.
            return -1;
        }
        let stack_top = 0x0000_0000_8000_0000u64;
        let mut va = stack_top - 128 * 0x1000;
        while va < stack_top {
            let pg = pmm::alloc_page_rust();
            if pg.is_null() {
                heap::kfree(buf);
                return -1;
            }
            kstring::memset(pg, 0, 4096);
            vmm::vmm_map_page_in(
                pml4,
                va,
                pg as u64,
                vmm::FLAG_PRESENT | vmm::FLAG_WRITE | vmm::FLAG_USER | vmm::FLAG_NX,
            );
            va += 0x1000;
        }
        // Topo da stack (16B-alinhado). O contrato REAL de RSP de entrada
        // (RSP%16==0, [RSP]==0 sentinel, argc/argv acima) é montado por
        // proc_exec_tid (syscall.rs), que é o ponto que define o RSP final.
        let initial_rsp = stack_top & !0xFu64;
        if !entry_out.is_null() {
            *entry_out = (*eh).e_entry;
        }
        if !pml4_out.is_null() {
            *pml4_out = pml4 as u64;
        }
        if !stack_top_out.is_null() {
            *stack_top_out = initial_rsp;
        }
        heap::kfree(buf);
        0
    }
}
