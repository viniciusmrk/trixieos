#!/usr/bin/env bash
# QEMU com a imagem full-now.img; runtime (log serial, socket QMP, OVMF
# vars) em build/qemu/ dentro do projeto -- nunca /tmp.
# Uso: scripts/run-qemu-disk.sh [args extras do qemu]
set -euo pipefail
cd "$(dirname "$0")/.."
QDIR=build/qemu
mkdir -p "$QDIR"
cp -f /usr/share/OVMF/OVMF_VARS_4M.fd "$QDIR/OVMF_VARS.fd"
rm -f "$QDIR/qemu-serial.log" "$QDIR/qmp.sock"
# Backend de audio para o host Linux (PipeWire/PulseAudio). Sem isso o
# dispositivo HDA/AC97 existe no guest, mas o som nao sai no host.
AUDIODEV="${AUDIODEV:-pa,id=snd0}"
exec qemu-system-x86_64 \
  -machine q35,accel=kvm:tcg \
  -m "${MEM:-2G}" -cpu "${CPU:-qemu64}" -smp "${SMP:-2}" \
  -drive if=pflash,format=raw,readonly=on,file=/usr/share/OVMF/OVMF_CODE_4M.fd \
  -drive if=pflash,format=raw,file="$QDIR/OVMF_VARS.fd" \
  -drive format=raw,file=full-now.img \
  -serial file:"$QDIR/qemu-serial.log" \
  -qmp unix:"$QDIR/qmp.sock",server,nowait \
  -nic "${NIC:-user,model=e1000}" \
  -audiodev "$AUDIODEV" \
  -vga std -boot c "$@"
