#!/usr/bin/env python3
"""Gera um .txpk (tar ustar) minimo: manifest.txpk + bin/<exec>.
Uso: mk-txpk.py <saida.txpk> <binario> <exec_name>"""
import io, sys, tarfile

out, binary, exec_name = sys.argv[1], sys.argv[2], sys.argv[3]
manifest = (
    "name=Exemplo\n"
    "version=1.0\n"
    f"exec=bin/{exec_name}\n"
    "author=TrixieOS\n"
    "description=Pacote de exemplo gerado na build\n"
    "deps=\n"
).encode()
data = open(binary, "rb").read()
with tarfile.open(out, "w", format=tarfile.USTAR_FORMAT) as tf:
    ti = tarfile.TarInfo("manifest.txpk")
    ti.size = len(manifest)
    ti.mtime = 0
    tf.addfile(ti, io.BytesIO(manifest))
    ti = tarfile.TarInfo(f"bin/{exec_name}")
    ti.size = len(data)
    ti.mtime = 0
    tf.addfile(ti, io.BytesIO(data))
print(f"txpk ok: {out} ({len(manifest)}B manifest + {len(data)}B bin)")
