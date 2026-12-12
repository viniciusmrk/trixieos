#!/usr/bin/env bash
# Constroi a imagem full-now.img a partir do projeto (nada em /tmp):
#  rootfs/      esqueleto versionado (manifests, icones, fontes, pastas)
#  build/stage/ arvore montada + binarios compilados (gitignored via build/)
# Saida: full-now.img (ESP em 1MiB + raiz ext3 em seek=133120, UUID fixo)
set -euo pipefail
cd "$(dirname "$0")/.."

STAGE=build/stage
ROOT_UUID="a7114745-3a18-48fc-9a6a-6bd696d7027b"
ROOT_SECTOR=133120
ROOT_SIZE=560968704

mkdir -p "$STAGE" build/qemu
cp -a rootfs/. "$STAGE/"
# Wallpaper do mascote gerado na build (sem IM, o servidor usa o gradiente)
if command -v convert >/dev/null 2>&1; then
  python3 assets/theme/gen_wallpaper.py "$STAGE/sistema/temas/padrao/wallpaper.bmp" >/dev/null 2>&1 \
    || echo "aviso: wallpaper nao gerado (fallback: gradiente)"
fi
mkdir -p "$STAGE/var/log"
rm -f "$STAGE/var/log/boot.log"   # imagem sempre limpa: log so apos boot

make -j4
objcopy --strip-all build/kernel.elf build/kernel.stripped.elf
objcopy -O binary build/kernel.stripped.elf build/kernel.bin

USER_CFLAGS="-std=c11 -ffreestanding -nostdlib -static -m64 -mcmodel=small -mno-red-zone -Os -s -Iuser -Wl,-e,_start -Wl,-Ttext-segment=0x1000000"
export PATH="$HOME/.cargo/bin:$PATH"
FX_RUST_LIB="user/rust/irongfx/target/x86_64-unknown-none/release/libtrixie_irongfx.a"
build_irongfx_rs() {
  command -v cargo >/dev/null 2>&1 || return 1
  (cd user/rust/irongfx && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) || return 1
  [ -f "$FX_RUST_LIB" ]
}
build_app() { # src dst
  mkdir -p "$(dirname "$2")"
  # libirongfx em Rust (user/rust/irongfx, ABI fx_* identica);
  # sem cargo ou se o link falhar, cai para o C original.
  if build_irongfx_rs && gcc $USER_CFLAGS -o "$2" "$1" "$FX_RUST_LIB" 2>/dev/null; then
    return 0
  fi
  gcc $USER_CFLAGS -o "$2" "$1" user/libirongfx.c
}
build_app_rs() { # crate binname dst (0 ok; 1 = caller cai p/ build_app C)
  command -v cargo >/dev/null 2>&1 || return 1
  (cd "user/rust/$1" && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) || return 1
  cp "user/rust/$1/target/x86_64-unknown-none/release/$2" "$3"
}
build_app_rs arquivos arquivos "$STAGE/aplicativos/Arquivos/bin/arquivos" || build_app user/arquivos.c "$STAGE/aplicativos/Arquivos/bin/arquivos"
build_app_rs calculadora calculadora "$STAGE/aplicativos/Calculadora/bin/calculadora" || build_app user/calculadora.c "$STAGE/aplicativos/Calculadora/bin/calculadora"
build_app_rs editor editor "$STAGE/aplicativos/Bloco de Notas/bin/editor" || build_app user/editor.c "$STAGE/aplicativos/Bloco de Notas/bin/editor"
build_app_rs terminal terminal "$STAGE/aplicativos/Terminal/bin/terminal" || build_app user/terminal.c "$STAGE/aplicativos/Terminal/bin/terminal"
build_app_rs monitor monitor "$STAGE/aplicativos/Monitor/bin/monitor" || build_app user/monitor.c "$STAGE/aplicativos/Monitor/bin/monitor"
build_app_rs instalador instalador "$STAGE/aplicativos/Instalador/bin/instalador" || build_app user/instalador.c "$STAGE/aplicativos/Instalador/bin/instalador"
# Pacote de exemplo p/ testar o Instalador (TXPK da Calculadora)
python3 scripts/mk-txpk.py "$STAGE/usuario/exemplo.txpk" "$STAGE/aplicativos/Calculadora/bin/calculadora" calculadora || echo "aviso: exemplo.txpk nao gerado"
build_app_rs configuracoes configuracoes "$STAGE/aplicativos/Configuracoes/bin/configuracoes" || build_app user/configuracoes.c "$STAGE/aplicativos/Configuracoes/bin/configuracoes"
# Servidor grafico: binario completo em Rust (user/rust/server)
# quando cargo esta presente; senao, servidor C + logica Rust
# (serverlogic) + libirongfx Rust/C via build_app.
build_server() {
  mkdir -p "$STAGE/sistema/servidor-grafico/bin"
  if command -v cargo >/dev/null 2>&1 \
     && (cd user/rust/server && cargo build --release >/dev/null 2>&1) \
     && cp user/rust/server/target/x86_64-unknown-none/release/servidor-grafico "$STAGE/sistema/servidor-grafico/bin/servidor-grafico"; then
    return 0
  fi
  if command -v cargo >/dev/null 2>&1; then
    (cd user/rust/serverlogic && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
      && build_irongfx_rs \
      && gcc $USER_CFLAGS -DTRIXIE_RS_SERVER -o "$STAGE/sistema/servidor-grafico/bin/servidor-grafico" user/servidor-grafico.c "$FX_RUST_LIB" user/rust/serverlogic/target/x86_64-unknown-none/release/libtrixie_serverlogic.a \
      && return 0
  fi
  build_app user/servidor-grafico.c "$STAGE/sistema/servidor-grafico/bin/servidor-grafico"
}
build_server
# logsvc: piloto hibrido em Rust (user/rust/logsvc, no_std) com
# fallback para o C se o cargo nao estiver disponivel.
export PATH="$HOME/.cargo/bin:$PATH"
if command -v cargo >/dev/null 2>&1; then
  (cd user/rust/logsvc && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
    && cp user/rust/logsvc/target/x86_64-unknown-none/release/logsvc "$STAGE/sistema/servidor-grafico/bin/logsvc" \
    || build_app user/logsvc.c "$STAGE/sistema/servidor-grafico/bin/logsvc"
else
  build_app user/logsvc.c "$STAGE/sistema/servidor-grafico/bin/logsvc"
fi

mkdir -p "$STAGE/system/kernel"
cp build/kernel.stripped.elf "$STAGE/system/kernel/kernel.elf"

rm -f build/newroot.img
truncate -s $ROOT_SIZE build/newroot.img
/sbin/mkfs.ext3 -q -U "$ROOT_UUID" -d "$STAGE" build/newroot.img
[ -f full-now.img ] || { echo "full-now.img nao encontrado (crie com o layout GPT primeiro)" >&2; exit 1; }
dd if=build/newroot.img of=full-now.img bs=512 seek=$ROOT_SECTOR conv=notrunc status=none
MTOOLS_SKIP_CHECK=1 mcopy -o -i full-now.img@@1048576 build/kernel.stripped.elf ::/boot/kernel.elf
MTOOLS_SKIP_CHECK=1 mcopy -o -i full-now.img@@1048576 build/kernel.bin ::/boot/kernel.bin
echo "OK: full-now.img atualizada ($(md5sum full-now.img | cut -d' ' -f1))"
