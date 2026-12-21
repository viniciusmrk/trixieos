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
# Servidor grafico: binario completo em Rust (user/rust/server).
mkdir -p "$STAGE/system/servidor-grafico/bin"
(cd user/rust/server && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/server falhou" >&2; exit 1; }
cp user/rust/server/target/x86_64-unknown-none/release/servidor-grafico "$STAGE/system/servidor-grafico/bin/servidor-grafico"
# logsvc em Rust (user/rust/logsvc, no_std).
(cd user/rust/logsvc && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/logsvc falhou" >&2; exit 1; }
cp user/rust/logsvc/target/x86_64-unknown-none/release/logsvc "$STAGE/system/servidor-grafico/bin/logsvc"
# dhcp-client: cliente DHCP em userspace, roda como servico no boot.
build_app_rs dhcpclient dhcp-client "$STAGE/system/servidor-grafico/bin/dhcp-client"
# gputest: bateria da API IronGFX (roda 1x/boot, veredito no boot.log).
(cd user/rust/gputest && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/gputest falhou" >&2; exit 1; }
cp user/rust/gputest/target/x86_64-unknown-none/release/gputest "$STAGE/system/servidor-grafico/bin/gputest"
# nettest: bateria do servico TCP/IP (roda 1x/boot, veredito no boot.log).
(cd user/rust/nettest && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/nettest falhou" >&2; exit 1; }
cp user/rust/nettest/target/x86_64-unknown-none/release/nettest "$STAGE/system/servidor-grafico/bin/nettest"
# navegador: HTTP/TLS sobre o servico TCP/IP (janela IronGFX).
(cd user/rust/navegador && cargo build --release --target x86_64-unknown-none >/dev/null 2>&1) \
  || { echo "ERRO: cargo build de user/rust/navegador falhou" >&2; exit 1; }
cp user/rust/navegador/target/x86_64-unknown-none/release/navegador "$STAGE/system/servidor-grafico/bin/navegador"
# App no dock: /aplicativos/Navegador (manifest + bin + icone)
mkdir -p "$STAGE/aplicativos/Navegador/bin" "$STAGE/aplicativos/Navegador/resources"
cp user/rust/navegador/target/x86_64-unknown-none/release/navegador "$STAGE/aplicativos/Navegador/bin/navegador"
cp user/rust/navegador/resources/icon.bmp "$STAGE/aplicativos/Navegador/resources/icon.bmp"
printf 'name=Navegador\nversion=1.0\nexec=bin/navegador\nicon=/aplicativos/Navegador/resources/icon.bmp\nauthor=TrixieOS\n' > "$STAGE/aplicativos/Navegador/manifest.txpk"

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
