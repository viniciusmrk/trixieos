#!/bin/sh
# Compila o driver de exemplo como .drv do TrixieOS.
# Uso: ./build.sh   -> gera drv-example.drv neste diretorio.
# Instale em /system/driver/net/drv-example.drv na imagem.
set -e
cd "$(dirname "$0")"
ROOT=$(cd ../.. && pwd)
RUSTFLAGS="-C code-model=small -C lto=off" \
    cargo build --release --target x86_64-unknown-none
ld --emit-relocs -z noexecstack -Ttext=0x0 -e module_entry \
    --undefined=module_entry \
    -o target/example.elf \
    target/x86_64-unknown-none/release/libdrv_example.a
python3 "$ROOT/scripts/mk_drv.py" target/example.elf drv-example.drv drv-example
echo "OK: $(pwd)/drv-example.drv"
