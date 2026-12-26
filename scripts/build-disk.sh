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
rm -rf "$STAGE/system" "$STAGE/sistema"  # arvore limpa: so /sistema (unificado)
rm -rf "$STAGE/aplicativos/Navegador"  # app antigo removido (substituido pelo Web)
cp -a rootfs/. "$STAGE/"
# Wallpaper do mascote gerado na build (sem IM, o servidor usa o gradiente)
if command -v convert >/dev/null 2>&1; then
  python3 assets/theme/gen_wallpaper.py "$STAGE/system/temas/padrao/wallpaper.bmp" >/dev/null 2>&1 \
    || echo "aviso: wallpaper nao gerado (fallback: gradiente)"
fi
mkdir -p "$STAGE/var/log"
rm -f "$STAGE/var/log/boot.log"   # imagem sempre limpa: log so apos boot

make -j4
make build/intel-HSW-GPU.drv
mkdir -p "$STAGE/system/driver/gpu"
cp build/intel-HSW-GPU.drv "$STAGE/system/driver/gpu/intel-HSW-GPU.drv"
make build/e1000.drv
mkdir -p "$STAGE/system/driver/net"
cp build/e1000.drv "$STAGE/system/driver/net/e1000.drv"
make build/rtl8168.drv
cp build/rtl8168.drv "$STAGE/system/driver/net/rtl8168.drv"
make build/ath9k.drv
cp build/ath9k.drv "$STAGE/system/driver/net/ath9k.drv"
make build/audiohda.drv
mkdir -p "$STAGE/system/driver/audio"
cp build/audiohda.drv "$STAGE/system/driver/audio/audiohda.drv"
make build/audioac97.drv
cp build/audioac97.drv "$STAGE/system/driver/audio/audioac97.drv"
# SDK de driver de terceiro (exemplo do contrato .drv): valida o
# caminho externo a cada boot; removivel sem efeito.
(cd sdk/drv-example && ./build.sh >/dev/null 2>&1) \
  || { echo "ERRO: build do sdk/drv-example falhou" >&2; exit 1; }
cp sdk/drv-example/drv-example.drv "$STAGE/system/driver/net/drv-example.drv"
objcopy --strip-all build/kernel.elf build/kernel.stripped.elf
objcopy -O binary build/kernel.stripped.elf build/kernel.bin

export PATH="$HOME/.cargo/bin:$PATH"
build_app_rs() { # crate binname dst (cargo obrigatorio; falha = erro duro)
  (cd "user/rust/$1" && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
    || { echo "ERRO: cargo build de user/rust/$1 falhou" >&2; exit 1; }
  cp "user/rust/$1/target/x86_64-unknown-none/release/$2" "$3"
}
build_app_rs arquivos arquivos "$STAGE/aplicativos/Arquivos/bin/arquivos"
build_app_rs calculadora calculadora "$STAGE/aplicativos/Calculadora/bin/calculadora"
build_app_rs editor editor "$STAGE/aplicativos/Bloco de Notas/bin/editor"
build_app_rs terminal terminal "$STAGE/aplicativos/Terminal/bin/terminal"
build_app_rs monitor monitor "$STAGE/aplicativos/Monitor/bin/monitor"
build_app_rs instalador instalador "$STAGE/aplicativos/Instalador/bin/instalador"
# Pacote de exemplo p/ testar o Instalador (TXPK da Calculadora)
python3 scripts/mk-txpk.py "$STAGE/usuario/exemplo.txpk" "$STAGE/aplicativos/Calculadora/bin/calculadora" calculadora || echo "aviso: exemplo.txpk nao gerado"
build_app_rs configuracoes configuracoes "$STAGE/aplicativos/Configuracoes/bin/configuracoes"
build_app_rs player player "$STAGE/aplicativos/Player/bin/player"
# TXServer (compositor): binario completo em Rust (user/rust/txserver).
mkdir -p "$STAGE/system/txserver/bin"
(cd user/rust/txserver && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/txserver falhou" >&2; exit 1; }
cp user/rust/txserver/target/x86_64-unknown-none/release/txserver "$STAGE/system/txserver/bin/txserver"
# TrixieSell: shell do desktop em processo proprio (fase 1 da migracao
# Wayland-style: IPC shell<->compositor via syscalls 129-135; ver
# docs/MIGRACAO-TRIXIESELL.md). O binario tambem compila a lib rlib
# trixiesell (desenho do shell) que o TXServer linka.
mkdir -p "$STAGE/system/trixiesell/bin"
(cd user/rust/trixiesell && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/trixiesell falhou" >&2; exit 1; }
cp user/rust/trixiesell/target/x86_64-unknown-none/release/trixiesell "$STAGE/system/trixiesell/bin/trixiesell"
# logsvc em Rust (user/rust/logsvc, no_std).
(cd user/rust/logsvc && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/logsvc falhou" >&2; exit 1; }
cp user/rust/logsvc/target/x86_64-unknown-none/release/logsvc "$STAGE/system/txserver/bin/logsvc"
# dhcp-client: cliente DHCP em userspace, roda como servico no boot.
build_app_rs dhcpclient dhcp-client "$STAGE/system/txserver/bin/dhcp-client"
# gputest: bateria da API IronGFX (roda 1x/boot, veredito no boot.log).
(cd user/rust/gputest && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/gputest falhou" >&2; exit 1; }
cp user/rust/gputest/target/x86_64-unknown-none/release/gputest "$STAGE/system/txserver/bin/gputest"
# nettest: bateria do servico TCP/IP (roda 1x/boot, veredito no boot.log).
(cd user/rust/nettest && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/nettest falhou" >&2; exit 1; }
cp user/rust/nettest/target/x86_64-unknown-none/release/nettest "$STAGE/system/txserver/bin/nettest"
# web: navegador GUI (HTML+CSS, HTTPS, downloads) — unico navegador, app em /aplicativos/Web
# (manifest.txpk e resources/icon.bmp versionados em rootfs/aplicativos/Web).
build_app_rs web web "$STAGE/aplicativos/Web/bin/web"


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
