#!/usr/bin/env bash
set -euo pipefail

ISO="${1:-build/trixieos.iso}"
DISK="${DISK:-disk.img}"
OVMF_CODE="${OVMF_CODE:-/usr/share/OVMF/OVMF_CODE_4M.fd}"
OVMF_VARS_SRC="${OVMF_VARS_SRC:-/usr/share/OVMF/OVMF_VARS_4M.fd}"
WORKDIR="${TMPDIR:-/tmp}/trixieos-qemu"
mkdir -p "$WORKDIR"

if [[ ! -f "$ISO" ]]; then
  echo "ISO não encontrada: $ISO" >&2
  exit 1
fi
if [[ ! -f "$OVMF_CODE" ]]; then
  echo "OVMF_CODE não encontrado: $OVMF_CODE" >&2
  exit 1
fi
if [[ ! -f "$OVMF_VARS_SRC" ]]; then
  echo "OVMF_VARS não encontrado: $OVMF_VARS_SRC" >&2
  exit 1
fi

# Cópia gravável das NVRAM vars
cp -f "$OVMF_VARS_SRC" "$WORKDIR/OVMF_VARS.fd"

DISK_ARGS=()
if [[ -f "$DISK" ]]; then
  DISK_ARGS=(-drive "id=disk0,file=$DISK,format=raw,if=none" -device ide-hd,drive=disk0,bus=ide.0)
  echo "Usando disco: $DISK"
fi

qemu-system-x86_64 \
  -machine q35,accel=kvm:tcg \
  -m ${MEM:-1G} \
  -cpu qemu64 -smp "${SMP:-2}" \
  -drive if=pflash,format=raw,readonly=on,file="$OVMF_CODE" \
  -drive if=pflash,format=raw,file="$WORKDIR/OVMF_VARS.fd" \
  -cdrom "$ISO" \
  ${DISK_ARGS[@]+"${DISK_ARGS[@]}"} \
  -serial stdio \
  -vga std \
  -boot d
