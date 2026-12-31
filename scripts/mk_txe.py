#!/usr/bin/env python3
"""Empacota um ELF64 ET_EXEC (base 0x1000000) no formato .txe v1.

Contrato: docs/FORMATO-TXE.md secoes 1, 3, 4 e 6.

Uso:
  mk_txe.py <entrada.elf> <saida.txe> [--name NOME] [--flags LISTA]
            [--win-w W] [--win-h H] [--win-min-w W] [--win-min-h H]
            [--stack-size BYTES] [--heap-initial BYTES]
            [--base 0x1000000] [--abi-version N]
  mk_txe.py --info <arquivo.txe>
  mk_txe.py --verify-elf <elf> <arquivo.txe>

--flags aceita uma lista separada por virgulas (repetivel), nomes
case-insensitive: GUI (bit 0), NO_WINDOW/CONSOLE (bit 1),
GFX_SERVER (bit 2), NONE (nenhum bit). Sem
--flags, flags=0. GFX_SERVER nunca e' padrao: so' com --flags explicito.

--verify-elf tambem pode acompanhar a forma de empacotamento
(<in.elf> <out.txe> --verify-elf <elf_ref>) e entao verifica apos
escrever a saida.

Reaproveita parse_elf de mk_drv.py (mesmo diretorio; ele ja tem
guarda if __name__ == "__main__"). A leitura de e_type/e_entry e'
feita aqui porque parse_elf nao os devolve.
"""
import argparse
import binascii
import os
import struct
import sys

sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
try:
    from mk_drv import parse_elf
except ImportError as exc:  # pragma: no cover
    raise SystemExit(f"mk_txe: nao consegui importar parse_elf de mk_drv.py: {exc}")

PAGE = 0x1000
HEADER_SIZE = 128
MAGIC = b"TXE\x00"
VERSION = 1
DEFAULT_BASE = 0x0100_0000
VA_LIMIT = 0x0F00_0000  # 240 MiB (janela v1, secao 1 item 2)
CHECKSUM_OFF = 0x3C
HDR_FMT = "<4sIIIQIIIIIIHHHHII32s32s"
assert struct.calcsize(HDR_FMT) == HEADER_SIZE

PT_LOAD = 1
ET_EXEC = 2
EM_X86_64 = 0x3E
PF_X, PF_W, PF_R = 1, 2, 4

FLAG_GUI = 1 << 0
FLAG_NO_WINDOW = 1 << 1
FLAG_GFX_SERVER = 1 << 2
FLAGS_KNOWN = FLAG_GUI | FLAG_NO_WINDOW | FLAG_GFX_SERVER
FLAG_NAMES = {
    "GUI": FLAG_GUI,
    "NO_WINDOW": FLAG_NO_WINDOW,
    "CONSOLE": FLAG_NO_WINDOW,
    "GFX_SERVER": FLAG_GFX_SERVER,
    "NONE": 0,
}

STACK_MIN, STACK_MAX = 0x1_0000, 0x40_0000
HEAP_MAX = 0x0400_0000


def fail(msg):
    raise SystemExit(f"mk_txe: erro: {msg}")


def align_up(x, a=PAGE):
    return (x + a - 1) & ~(a - 1)


def align_down(x, a=PAGE):
    return x & ~(a - 1)


def crc32_of(img):
    return binascii.crc32(img[:CHECKSUM_OFF] + img[CHECKSUM_OFF + 4:]) & 0xFFFFFFFF


def parse_flags(values):
    flags = 0
    for raw in values or []:
        for tok in raw.split(","):
            tok = tok.strip().upper()
            if not tok:
                continue
            if tok in FLAG_NAMES:
                flags |= FLAG_NAMES[tok]
            elif tok.startswith("0X"):
                try:
                    flags |= int(tok, 16)
                except ValueError:
                    fail(f"flag numerica invalida: {tok!r}")
            elif tok.isdigit():
                flags |= int(tok, 10)
            else:
                fail(f"flag desconhecida: {tok!r} "
                     f"(use {', '.join(sorted(FLAG_NAMES))} ou um inteiro)")
    if flags & ~FLAGS_KNOWN:
        fail(f"flags 0x{flags:x} tem bits fora de TXE_FLAGS_KNOWN (0x{FLAGS_KNOWN:x})")
    if flags & FLAG_GUI and flags & FLAG_NO_WINDOW:
        fail("flags conflitantes: GUI e NO_WINDOW nao podem coexistir")
    return flags


def encode_name(name):
    if not name:
        fail("--name nao pode ser vazio")
    raw = name.encode("utf-8", "strict")[:31]
    # nao cortar um caractere UTF-8 multibyte pela metade
    while raw:
        try:
            raw.decode("utf-8")
            break
        except UnicodeDecodeError:
            raw = raw[:-1]
    return raw.ljust(32, b"\x00")


def check_int_range(label, value, lo, hi):
    if not (lo <= value <= hi):
        fail(f"{label}={value} fora do intervalo [{lo}, {hi}]")


def load_elf(path):
    """Le o ELF e devolve (data, info) ja validado pelas regras v1."""
    try:
        data = open(path, "rb").read()
    except OSError as exc:
        fail(f"nao consegui ler {path}: {exc}")
    if len(data) < 64:
        fail("ELF truncado (< 64 bytes de ehdr)")
    if data[:4] != b"\x7fELF":
        fail("payload nao e' ELF (magic invalido)")
    if data[4] != 2:
        fail(f"nao e' ELF64 (EI_CLASS={data[4]})")
    if data[5] != 1:
        fail(f"nao e' little-endian (EI_DATA={data[5]})")
    (e_type, e_machine) = struct.unpack_from("<HH", data, 16)
    (e_entry,) = struct.unpack_from("<Q", data, 24)
    if e_type != ET_EXEC:
        fail(f"e_type={e_type} nao e' ET_EXEC ({ET_EXEC}); "
             "static-PIE/ET_DYN nao e' suportado")
    if e_machine != EM_X86_64:
        fail(f"e_machine=0x{e_machine:x} nao e' x86-64")
    try:
        phdrs, _sections, _symbols = parse_elf(data)
    except SystemExit as exc:
        fail(str(exc).replace("mk_drv:", "mk_txe:"))
    except struct.error as exc:
        fail(f"ehdr/phdrs truncados: {exc}")

    loads = sorted((p for p in phdrs if p["type"] == PT_LOAD),
                   key=lambda p: p["vaddr"])
    if not loads:
        fail("sem segmentos PT_LOAD")

    for p in loads:
        va, off, fsz, msz = p["vaddr"], p["offset"], p["filesz"], p["memsz"]
        if fsz > msz:
            fail(f"PT_LOAD vaddr=0x{va:x}: p_filesz (0x{fsz:x}) > p_memsz (0x{msz:x})")
        if off + fsz > len(data):
            fail(f"PT_LOAD vaddr=0x{va:x}: offset+filesz alem do fim do ELF")
        if (va & 0xFFF) != (off & 0xFFF):
            fail(f"PT_LOAD vaddr=0x{va:x}: incongruencia "
                 f"p_vaddr&0xfff (0x{va & 0xFFF:x}) != p_offset&0xfff (0x{off & 0xFFF:x})")

    # paginas 4 KiB disjuntas entre todos os PT_LOAD
    spans = []
    for p in loads:
        if p["memsz"] == 0:
            continue
        spans.append((align_down(p["vaddr"]), align_up(p["vaddr"] + p["memsz"])))
    spans.sort()
    for (a0, a1), (b0, b1) in zip(spans, spans[1:]):
        if b0 < a1:
            fail(f"PT_LOADs partilham pagina(s): [0x{a0:x},0x{a1:x}) e "
                 f"[0x{b0:x},0x{b1:x}) se sobrepoem")

    # nao-W antes de W, em ordem de paginas
    seen_w = False
    for p in loads:
        if p["flags"] & PF_W:
            seen_w = True
        elif seen_w:
            fail(f"PT_LOAD nao-W em 0x{p['vaddr']:x} comeca depois de um "
                 "PT_LOAD PF_W (esperado: nao-W antes de W)")

    base = align_down(min(p["vaddr"] for p in loads))
    image_size = align_up(max(p["vaddr"] + p["filesz"] for p in loads) - base)
    mem_size = align_up(max(p["vaddr"] + p["memsz"] for p in loads) - base)
    non_w = [p for p in loads if not (p["flags"] & PF_W)]
    if not non_w:
        fail("nenhum PT_LOAD nao-W: rx_size nao derivavel")
    rx_size = max(align_up(p["vaddr"] + p["memsz"]) - base for p in non_w)

    entry_offset = e_entry - base
    if not (0 < rx_size <= image_size):
        fail(f"rx_size=0x{rx_size:x} invalido (0 < rx_size <= image_size=0x{image_size:x})")
    if not (0 <= entry_offset < rx_size):
        fail(f"entry_offset=0x{entry_offset:x} fora da faixa RX [0, rx_size=0x{rx_size:x})")
    if not any((p["flags"] & PF_X) and p["vaddr"] <= e_entry < p["vaddr"] + p["memsz"]
               for p in loads):
        fail(f"e_entry=0x{e_entry:x} nao esta em nenhum PT_LOAD com PF_X")

    info = {
        "loads": loads, "base": base, "e_entry": e_entry,
        "entry_offset": entry_offset, "image_size": image_size,
        "mem_size": mem_size, "bss_size": mem_size - image_size,
        "rx_size": rx_size,
    }
    return data, info


def build_flat(data, info):
    flat = bytearray(info["mem_size"])
    base = info["base"]
    for p in info["loads"]:
        if p["filesz"]:
            start = p["vaddr"] - base
            flat[start:start + p["filesz"]] = data[p["offset"]:p["offset"] + p["filesz"]]
    return bytes(flat)


def parse_txe(data):
    if len(data) < HEADER_SIZE:
        fail(f"arquivo truncado (< {HEADER_SIZE} bytes de header)")
    vals = struct.unpack_from(HDR_FMT, data, 0)
    keys = ["magic", "version", "header_size", "flags", "load_base",
            "entry_offset", "image_size", "bss_size", "rx_size",
            "stack_size", "heap_initial", "win_w", "win_h",
            "win_min_w", "win_min_h", "abi_version", "checksum",
            "name_raw", "reserved_raw"]
    return dict(zip(keys, vals))


def txe_errors(h, file_size):
    errs = []
    if h["magic"] != MAGIC:
        errs.append(f"magic invalido: {h['magic']!r} (esperado {MAGIC!r})")
    if h["version"] != VERSION:
        errs.append(f"version={h['version']} (esperado {VERSION})")
    if h["header_size"] != HEADER_SIZE:
        errs.append(f"header_size={h['header_size']} (esperado {HEADER_SIZE})")
    if h["flags"] & ~FLAGS_KNOWN:
        errs.append(f"flags=0x{h['flags']:x} tem bits desconhecidos")
    if any(h["reserved_raw"]):
        errs.append("reserved nao e' todo zero")
    if file_size != h["header_size"] + h["image_size"]:
        errs.append(f"tamanho do arquivo ({file_size}) != header_size+image_size "
                    f"({h['header_size'] + h['image_size']})")
    if h["image_size"] == 0 or h["image_size"] & 0xFFF:
        errs.append(f"image_size=0x{h['image_size']:x} nao e' multiplo de 4096 > 0")
    if h["bss_size"] & 0xFFF:
        errs.append(f"bss_size=0x{h['bss_size']:x} nao e' multiplo de 4096")
    mem_size = h["image_size"] + h["bss_size"]
    if mem_size == 0 or mem_size & 0xFFF:
        errs.append(f"mem_size=0x{mem_size:x} invalido")
    if h["load_base"] + mem_size > VA_LIMIT:
        errs.append(f"load_base+mem_size=0x{h['load_base'] + mem_size:x} > 0x{VA_LIMIT:x}")
    if h["rx_size"] == 0 or h["rx_size"] & 0xFFF or h["rx_size"] > h["image_size"]:
        errs.append(f"rx_size=0x{h['rx_size']:x} invalido")
    if h["entry_offset"] >= h["rx_size"]:
        errs.append(f"entry_offset=0x{h['entry_offset']:x} >= rx_size=0x{h['rx_size']:x}")
    if h["stack_size"] & 0xFFF or not (STACK_MIN <= h["stack_size"] <= STACK_MAX):
        errs.append(f"stack_size=0x{h['stack_size']:x} fora de [0x{STACK_MIN:x}, 0x{STACK_MAX:x}] multiplo de 4096")
    if h["heap_initial"] & 0xFFF or h["heap_initial"] > HEAP_MAX:
        errs.append(f"heap_initial=0x{h['heap_initial']:x} invalido")
    return errs


def read_txe(path):
    try:
        data = open(path, "rb").read()
    except OSError as exc:
        fail(f"nao consegui ler {path}: {exc}")
    return data, parse_txe(data)


def name_of(h):
    return h["name_raw"].split(b"\x00", 1)[0].decode("utf-8", "replace")


def do_info(path):
    data, h = read_txe(path)
    stored = h["checksum"]
    computed = crc32_of(data)
    errs = txe_errors(h, len(data))
    if computed != stored:
        errs.append(f"CRC mismatch: armazenado=0x{stored:08x} calculado=0x{computed:08x}")
    print(f"arquivo: {path}")
    print(f"  magic        = {h['magic']!r}")
    print(f"  version      = {h['version']}")
    print(f"  header_size  = {h['header_size']}")
    print(f"  flags        = 0x{h['flags']:08x}")
    print(f"  load_base    = 0x{h['load_base']:x}")
    print(f"  entry_offset = 0x{h['entry_offset']:x}")
    print(f"  image_size   = 0x{h['image_size']:x} ({h['image_size']} bytes)")
    print(f"  bss_size     = 0x{h['bss_size']:x} ({h['bss_size']} bytes)")
    print(f"    mem_size   = 0x{h['image_size'] + h['bss_size']:x}")
    print(f"  rx_size      = 0x{h['rx_size']:x}")
    print(f"  stack_size   = 0x{h['stack_size']:x} ({h['stack_size']} bytes)")
    print(f"  heap_initial = 0x{h['heap_initial']:x}")
    print(f"  win_w        = {h['win_w']}")
    print(f"  win_h        = {h['win_h']}")
    print(f"  win_min_w    = {h['win_min_w']}")
    print(f"  win_min_h    = {h['win_min_h']}")
    print(f"  abi_version  = {h['abi_version']}")
    print(f"  checksum     = 0x{stored:08x}")
    print(f"  name         = {name_of(h)!r}")
    print(f"  crc32        = {'OK' if computed == stored else 'FAIL'} "
          f"(calculado 0x{computed:08x})")
    if errs:
        for e in errs:
            print(f"  ERRO: {e}")
        return 1
    print("  status       = OK")
    return 0


def verify_elf(elf_path, txe_path):
    """Compara a memoria reconstruida do .txe com os PT_LOAD do ELF."""
    data, info = load_elf(elf_path)
    txe, h = read_txe(txe_path)
    errs = txe_errors(h, len(txe))
    if crc32_of(txe) != h["checksum"]:
        errs.append(f"CRC mismatch: armazenado=0x{h['checksum']:08x} "
                    f"calculado=0x{crc32_of(txe):08x}")
    if h["load_base"] != info["base"]:
        errs.append(f"load_base do .txe (0x{h['load_base']:x}) != base do ELF "
                    f"(0x{info['base']:x})")
    if h["load_base"] + h["entry_offset"] != info["e_entry"]:
        errs.append(f"entry do .txe (0x{h['load_base'] + h['entry_offset']:x}) "
                    f"!= e_entry do ELF (0x{info['e_entry']:x})")
    body = txe[h["header_size"]:h["header_size"] + h["image_size"]]
    recon = body + b"\x00" * h["bss_size"]
    expected = build_flat(data, info)
    if len(recon) != len(expected):
        errs.append(f"mem_size do .txe (0x{len(recon):x}) != mem_size do ELF "
                    f"(0x{len(expected):x})")
    elif recon != expected:
        off = 0
        while recon[off:off + 0x100000] == expected[off:off + 0x100000]:
            off += 0x100000
        while recon[off] == expected[off]:
            off += 1
        errs.append(f"byte divergente em offset 0x{off:x} (VA 0x{info['base'] + off:x}): "
                    f".txe=0x{recon[off]:02x} ELF=0x{expected[off]:02x}")
    if errs:
        for e in errs:
            print(f"{txe_path}: VERIFY FAIL: {e}")
        return 1
    print(f"{txe_path}: VERIFY OK (image 0x{h['image_size']:x}, "
          f"bss 0x{h['bss_size']:x}, entry 0x{h['entry_offset']:x}, CRC ok)")
    return 0


def do_pack(args):
    in_path, out_path = args.files
    flags = parse_flags(args.flags)
    check_int_range("win_w", args.win_w, 0, 0xFFFF)
    check_int_range("win_h", args.win_h, 0, 0xFFFF)
    check_int_range("win_min_w", args.win_min_w, 0, 0xFFFF)
    check_int_range("win_min_h", args.win_min_h, 0, 0xFFFF)
    if args.stack_size & 0xFFF or not (STACK_MIN <= args.stack_size <= STACK_MAX):
        fail(f"--stack-size=0x{args.stack_size:x} fora de [0x{STACK_MIN:x}, "
             f"0x{STACK_MAX:x}] multiplo de 4096")
    if args.heap_initial & 0xFFF or args.heap_initial > HEAP_MAX:
        fail(f"--heap-initial=0x{args.heap_initial:x} invalido "
             f"(multiplo de 4096, <= 0x{HEAP_MAX:x})")

    data, info = load_elf(in_path)
    if info["base"] != args.base:
        fail(f"base do ELF (0x{info['base']:x}) != --base (0x{args.base:x})")
    if args.base + info["mem_size"] > VA_LIMIT:
        fail(f"load_base+mem_size=0x{args.base + info['mem_size']:x} > 0x{VA_LIMIT:x} "
             "(240 MiB)")
    if info["image_size"] == 0 or info["image_size"] & 0xFFF:
        fail(f"image_size=0x{info['image_size']:x} nao e' multiplo de 4096 > 0")

    name = args.name or os.path.splitext(os.path.basename(in_path))[0]
    flat = build_flat(data, info)
    header = struct.pack(
        HDR_FMT, MAGIC, VERSION, HEADER_SIZE, flags, args.base,
        info["entry_offset"], info["image_size"], info["bss_size"],
        info["rx_size"], args.stack_size, args.heap_initial,
        args.win_w, args.win_h, args.win_min_w, args.win_min_h,
        args.abi_version, 0, encode_name(name), b"\x00" * 32)
    img = bytearray(header + flat[:info["image_size"]])
    assert len(img) == HEADER_SIZE + info["image_size"]
    struct.pack_into("<I", img, CHECKSUM_OFF, crc32_of(bytes(img)))
    try:
        with open(out_path, "wb") as f:
            f.write(img)
    except OSError as exc:
        fail(f"nao consegui escrever {out_path}: {exc}")
    print(f"{out_path}: {len(img)} bytes (image {info['image_size']}, "
          f"bss {info['bss_size']}, rx {info['rx_size']}, "
          f"entry 0x{info['entry_offset']:x}, flags 0x{flags:x}, name {name!r})")
    rc = 0
    if args.info:
        rc = do_info(out_path) or rc
    if args.verify_elf:
        rc = verify_elf(args.verify_elf, out_path) or rc
    return rc


def main(argv=None):
    p = argparse.ArgumentParser(description="Empacota ELF de usuario no formato .txe v1")
    p.add_argument("--name")
    p.add_argument("--flags", action="append", metavar="LISTA",
                   help="ex.: GUI, NO_WINDOW, GFX_SERVER (repetivel)")
    p.add_argument("--win-w", type=lambda s: int(s, 0), default=0)
    p.add_argument("--win-h", type=lambda s: int(s, 0), default=0)
    p.add_argument("--win-min-w", type=lambda s: int(s, 0), default=0)
    p.add_argument("--win-min-h", type=lambda s: int(s, 0), default=0)
    p.add_argument("--stack-size", type=lambda s: int(s, 0), default=524288)
    p.add_argument("--heap-initial", type=lambda s: int(s, 0), default=0)
    p.add_argument("--base", type=lambda s: int(s, 0), default=DEFAULT_BASE)
    p.add_argument("--abi-version", type=lambda s: int(s, 0), default=1)
    p.add_argument("--info", action="store_true",
                   help="imprime o header de um .txe (1 posicional) ou do .txe gerado")
    p.add_argument("--verify-elf", metavar="ELF", default=None,
                   help="verifica um .txe contra um ELF de referencia; "
                        "com 1 posicional (.txe), so' verifica")
    p.add_argument("files", nargs="*", metavar="ARQUIVO")
    args = p.parse_args(argv)

    if args.verify_elf and len(args.files) == 1 and not args.info:
        return verify_elf(args.verify_elf, args.files[0])
    if args.info and len(args.files) == 1:
        return do_info(args.files[0])
    if len(args.files) != 2:
        p.error("uso: mk_txe.py <entrada.elf> <saida.txe> [extras] | "
                "--info <arquivo.txe> | --verify-elf <elf> <arquivo.txe>")
    return do_pack(args)


if __name__ == "__main__":
    sys.exit(main())
