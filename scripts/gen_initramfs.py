#!/usr/bin/env python3
"""
Gera initramfs.bin para o TrixieOS.

Formato:
  [8 bytes magic "TRIXIEFS"][4 bytes count]
  per file:
    [4 bytes name_len][char name[]][4 bytes size][uint8_t data[]]

Uso:
  python3 scripts/gen_initramfs.py <dir_origem> <arquivo_saida>
"""
import sys, os, struct

MAGIC = b"TRIXIEFS"

def build_initramfs(src_dir, out_file):
    files = []
    for root, dirs, fnames in os.walk(src_dir):
        for fn in sorted(fnames):
            full = os.path.join(root, fn)
            rel = os.path.relpath(full, src_dir)
            # normaliza separadores para /
            rel = rel.replace(os.sep, "/")
            data = open(full, "rb").read()
            files.append((rel, data))
            print(f"  + {rel} ({len(data)} bytes)")

    out = bytearray()
    out += MAGIC
    out += struct.pack("<I", len(files))

    for name, data in files:
        name_b = name.encode("utf-8")
        out += struct.pack("<I", len(name_b))
        out += name_b
        out += struct.pack("<I", len(data))
        out += data

    with open(out_file, "wb") as f:
        f.write(out)

    print(f"\nTotal: {len(files)} arquivos, {len(out)} bytes -> {out_file}")

if __name__ == "__main__":
    if len(sys.argv) != 3:
        print(f"Uso: {sys.argv[0]} <dir_origem> <arquivo_saida>")
        sys.exit(1)
    build_initramfs(sys.argv[1], sys.argv[2])
