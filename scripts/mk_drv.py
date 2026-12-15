#!/usr/bin/env python3
"""Empacota um payload no formato .drv do loader (mod_header_t).

Uso: mk_drv.py <payload> <saida.drv> <nome>

Layout (espelha mod_header_t de kernel/include/kernel/module.h):
  magic u32 "MODU", version u16, flags u16, size u32,
  entry_off u32, exit_off u32, strtab_off u32, strtab_size u32,
  deps_off u32, deps_count u32, checksum u32, name[32]  (72 bytes)
Seguido do payload, um stub de entry (mov eax,-1; ret) e zeros
ate' alinhar em 4. O checksum e' a soma u32 de todas as words
com o campo zerado — exatamente a verificacao de module.c.

O entry stub retorna -1 (probe falhou) ate' a fase de PIC do
loader: o driver continua linkado embutido e vinculando por
match PCI; este arquivo e' o artefato .drv na imagem.
"""
import struct
import sys

HEADER_SIZE = 72
CHECKSUM_OFF = 36
STUB = bytes([0xB8, 0xFF, 0xFF, 0xFF, 0xFF, 0xC3])  # mov eax,-1; ret


def main() -> None:
    payload_path, out_path, name = sys.argv[1], sys.argv[2], sys.argv[3]
    subsystem = int(sys.argv[4]) if len(sys.argv) > 4 else 0
    payload = open(payload_path, "rb").read()
    is_elf = payload[:4] == b"\x7fELF"
    if is_elf:
        stub = b""  # ELF ja' tem drv_entry; entry_off nao e' usado
    else:
        stub = STUB
    body = payload + stub
    total = HEADER_SIZE + len(body)
    total_aligned = (total + 3) & ~3
    body += b"\x00" * (total_aligned - total)
    total = total_aligned

    header = struct.pack("<IHH", 0x4D4F4455, 1, subsystem & 0xFF)
    header += struct.pack("<I", total)                    # size
    header += struct.pack("<I", HEADER_SIZE + len(payload))  # entry_off
    header += struct.pack("<IIIII", 0, 0, 0, 0, 0)        # exit/strtab/deps x2
    header += struct.pack("<I", 0)                        # checksum (ja' zerado)
    header += name.encode()[:31].ljust(32, b"\x00")
    assert len(header) == HEADER_SIZE

    img = bytearray(header + body)
    csum = 0
    for off in range(0, total, 4):
        csum = (csum + struct.unpack_from("<I", img, off)[0]) & 0xFFFFFFFF
    struct.pack_into("<I", img, CHECKSUM_OFF, csum)
    open(out_path, "wb").write(img)
    print(f"{out_path}: {total} bytes (payload {len(payload)} + stub)")


if __name__ == "__main__":
    main()
