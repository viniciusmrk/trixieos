#!/usr/bin/env python3
"""Empacota um ELF base-0 linkado com --emit-relocs no formato
.drv do loader (contrato attic, espelha mod_header_t de
kernel/include/kernel/module.h e o try_load de module.c).

Uso: mk_drv.py <elf> <saida.drv> <nome>

Layout do arquivo:
  header 64B: magic u32 "MODU", version u32, size u32 (total),
    entry_offset u32 (module_entry, relativo ao corpo),
    exit_offset u32 = 0, deps_count u32 (n relocs da RTAB),
    deps_offset u32 (offset da RTAB no arquivo), checksum u32
    (CRC32 padrao sobre img[0x20..]), name[32]
  corpo flat: bytes dos segmentos LOAD (file-backed), base-0
  RTAB: "RTAB" + rel_count u32 + mem_len u32 + pares
    {off u64, add u64} — loader faz *(dst+off) = dst+add

O corpo e' ligado em -Ttext=0x0 (EXEC estatico): texto so' com
relocs relativos (PC32/PLT32/GOTPCREL resolvidos no link), e os
ponteiros absolutos em dados (.data.rel.ro) e nos slots .got viram
entradas da RTAB. Se aparecer reloc absoluto de 32 bits em secao
carregada, o packer falha (nao da' para corrigir via RTAB).
"""
import binascii
import struct
import sys

HEADER_SIZE = 64
CHECKSUM_OFF = 0x1C
RTAB_HDR = 12
RELA_SIZE = 24

# tipos de relocacao x86-64
R_64 = 1
R_PC32 = 2
R_GOTPCREL = 9
R_PLT32 = 4
# absolutos de 32 bits nao podem aparecer em secao carregada
R_FORBIDDEN = {10, 11, 12, 24, 32, 41, 42}  # 32, 32S, 16, 8, ...

PT_LOAD = 1
SHT_SYMTAB = 2
SHT_RELA = 4
SHT_PROGBITS = 1


def parse_elf(data):
    if data[:4] != b"\x7fELF" or data[4] != 2:
        raise SystemExit("mk_drv: payload nao e' ELF64")
    (e_type, e_machine) = struct.unpack_from("<HH", data, 16)
    (e_phoff, e_shoff) = struct.unpack_from("<QQ", data, 32)
    (e_ehsize, e_phentsize, e_phnum,
     e_shentsize, e_shnum, e_shstrndx) = struct.unpack_from("<HHHHHH", data, 52)
    if e_machine != 0x3E:
        raise SystemExit("mk_drv: nao e' x86-64")
    phdrs = []
    for i in range(e_phnum):
        vals = struct.unpack_from("<IIQQQQQQ", data, e_phoff + i * e_phentsize)
        phdrs.append({
            "type": vals[0], "flags": vals[1], "offset": vals[2],
            "vaddr": vals[3], "filesz": vals[5], "memsz": vals[6],
        })
    shstr = None
    sections = []
    for i in range(e_shnum):
        off = e_shoff + i * e_shentsize
        (name, typ, flags, addr, offset, size,
         link, info, align, entsize) = struct.unpack_from("<IIQQQQIIQQ", data, off)
        sections.append({
            "name_off": name, "type": typ, "flags": flags, "addr": addr,
            "offset": offset, "size": size, "link": link, "info": info,
            "entsize": entsize, "name": "",
        })
    if 0 <= e_shstrndx < len(sections):
        sh = sections[e_shstrndx]
        tab = data[sh["offset"]:sh["offset"] + sh["size"]]
        for sec in sections:
            n = sec["name_off"]
            end = tab.find(b"\x00", n)
            sec["name"] = tab[n:end].decode("ascii", "replace")
    # symtab -> lista de st_value indexada
    symbols = []
    for sec in sections:
        if sec["type"] != SHT_SYMTAB:
            continue
        strsec = sections[sec["link"]]
        strs = data[strsec["offset"]:strsec["offset"] + strsec["size"]]
        entsize = sec["entsize"] or 24
        for j in range(sec["size"] // entsize):
            (st_name, st_info, st_other, st_shndx,
             st_value, st_size) = struct.unpack_from("<IBBHQQ", data,
                                                     sec["offset"] + j * entsize)
            end = strs.find(b"\x00", st_name) if st_name < len(strs) else -1
            nm = strs[st_name:end].decode("ascii", "replace") if end >= 0 else ""
            symbols.append({"name": nm, "value": st_value})
        break
    return phdrs, sections, symbols


def main():
    elf_path, out_path, name = sys.argv[1], sys.argv[2], sys.argv[3]
    data = open(elf_path, "rb").read()
    phdrs, sections, symbols = parse_elf(data)

    loads = [p for p in phdrs if p["type"] == PT_LOAD]
    if not loads:
        raise SystemExit("mk_drv: sem segmentos LOAD")
    min_va = min(p["vaddr"] for p in loads)
    mem_len = max(p["vaddr"] + p["memsz"] for p in loads) - min_va
    flat_len = max(p["vaddr"] + p["filesz"] for p in loads) - min_va
    flat = bytearray(mem_len)
    for p in loads:
        chunk = data[p["offset"]:p["offset"] + p["filesz"]]
        if len(chunk) != p["filesz"]:
            raise SystemExit("mk_drv: segmento LOAD truncado no ELF")
        flat[p["vaddr"] - min_va:p["vaddr"] - min_va + p["filesz"]] = chunk

    entry_va = None
    for sym in symbols:
        if sym["name"] == "module_entry":
            entry_va = sym["value"]
            break
    if entry_va is None:
        raise SystemExit("mk_drv: simbolo module_entry nao encontrado")
    entry_offset = entry_va - min_va

    def in_image(va, width=8):
        return min_va <= va and va + width <= min_va + mem_len

    relocs = {}  # off(relativo) -> add(relativo)

    def add_reloc(off_rel, add_rel):
        prev = relocs.get(off_rel)
        if prev is not None and prev != add_rel:
            raise SystemExit(f"mk_drv: reloc conflitante em 0x{off_rel:x}")
        relocs[off_rel] = add_rel

    # 1) R_X86_64_64 das secoes carregadas (.data.rel.ro/.data/.got)
    for sec in sections:
        if sec["type"] != SHT_RELA:
            continue
        tgt = sections[sec["info"]]
        if tgt["type"] != SHT_PROGBITS or ".debug" in tgt["name"]:
            continue
        if not (min_va <= tgt["addr"] < min_va + mem_len):
            continue
        entsize = sec["entsize"] or RELA_SIZE
        for j in range(sec["size"] // entsize):
            (r_off, r_info, r_add) = struct.unpack_from(
                "<QQq", data, sec["offset"] + j * entsize)
            r_type = r_info & 0xFFFFFFFF
            r_sym = r_info >> 32
            if r_type == R_64:
                if not in_image(r_off):
                    raise SystemExit(f"mk_drv: R64 fora da imagem em {tgt['name']}")
                s_val = symbols[r_sym]["value"] if r_sym < len(symbols) else 0
                val = (s_val + r_add) & 0xFFFFFFFFFFFFFFFF
                cur = struct.unpack_from("<Q", flat, r_off - min_va)[0]
                if cur != val:
                    raise SystemExit(
                        f"mk_drv: R64 nao confere em {tgt['name']} "
                        f"off=0x{r_off:x} imagem=0x{cur:x} reloc=0x{val:x}")
                if min_va <= val < min_va + mem_len:
                    add_reloc(r_off - min_va, val - min_va)
                elif val == 0 and r_add == 0 and s_val == 0:
                    pass  # slot zerado explicito, nada a corrigir
                else:
                    raise SystemExit(
                        f"mk_drv: R64 aponta para fora em {tgt['name']} "
                        f"off=0x{r_off:x} val=0x{val:x}")
            elif r_type in (R_PC32, R_PLT32, R_GOTPCREL):
                continue  # relativo: resolvido no link, valido apos mover
            elif r_type in R_FORBIDDEN:
                raise SystemExit(
                    f"mk_drv: reloc absoluto proibido tipo={r_type} "
                    f"em {tgt['name']} off=0x{r_off:x} "
                    "(compile em code-model=small)")
            else:
                raise SystemExit(
                    f"mk_drv: reloc nao suportado tipo={r_type} "
                    f"em {tgt['name']} off=0x{r_off:x}")

    # 2) slots .got/.got.plt: ponteiros absolutos linkados sem rela
    for sec in sections:
        if sec["name"] not in (".got", ".got.plt"):
            continue
        base = sec["addr"] - min_va
        for j in range(sec["size"] // 8):
            val = struct.unpack_from("<Q", flat, base + j * 8)[0]
            if val != 0 and min_va <= val < min_va + mem_len:
                add_reloc(base + j * 8, val - min_va)

    ordered = sorted(relocs.items())
    rtab = bytearray(b"RTAB")
    rtab += struct.pack("<II", len(ordered), mem_len)
    for off_rel, add_rel in ordered:
        rtab += struct.pack("<QQ", off_rel, add_rel)

    deps_offset = HEADER_SIZE + flat_len
    total = deps_offset + len(rtab)
    header = struct.pack("<IIIIIIII", 0x4D4F4455, 1, total, entry_offset,
                         0, len(ordered), deps_offset, 0)
    header += name.encode()[:31].ljust(32, b"\x00")
    assert len(header) == HEADER_SIZE
    img = bytearray(header + bytes(flat[:flat_len]) + bytes(rtab))
    crc = binascii.crc32(bytes(img[0x20:])) & 0xFFFFFFFF
    struct.pack_into("<I", img, CHECKSUM_OFF, crc)
    open(out_path, "wb").write(img)
    print(f"{out_path}: {total} bytes (mem {mem_len}, flat {flat_len}, "
          f"{len(ordered)} relocs, entry 0x{entry_offset:x})")


if __name__ == "__main__":
    main()
