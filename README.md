# TrixieOS

Sistema operacional x86_64 (UEFI/GOP) com **kernel 100% em Rust**
(asm só nos stubs de boot/ISR/syscall/trampolim), desktop gráfico,
drivers em Rust e driver Intel de vídeo escrito a partir do PRM
da Haswell — validado no hardware real.

## Estado atual (dez/2026)

- Boot UEFI (GRUB + Multiboot2 tag 8/GOP), SMP 4 núcleos, scheduler
  próprio, VFS ext2/ext3, initramfs, syscalls próprias.
- Desktop gráfico completo (servidor + apps em Rust em `user/rust/`).
- **Driver gráfico Intel dos PRM**: `kernel/rust/igpu` (módulo
  carregável `.drv` em `/system/driver/gpu/`), reescrito do PRM
  Haswell — GGTT própria (PTE DWord), ring BCS com fence verificada,
  plane adotado do GOP, cursor HW. Builds #1031+ bootam no desktop
  no HW; GPUTEST em PASS.
- **IronGFX** é a API pública de gráficos (fachada no kernel);
  **BasicGfx** é só o executor de raster/fallback (CPU). Com a GPU
  Intel bound, o `drv_init` do BasicGfx não roda — quem é dono de
  fb/damage/winbufs/present é o IronGFX.
- Present por **cópia BCS do damage** (síncrona); flip de scanout
  desligado por decisão (instabilidade > ganho marginal).
- Roadmap e arquitetura (modelo miniport/UMD estilo Windows):
  `docs/PLANO-PRM-WINDOWS.md`.

## Build

```bash
make iso                 # imagem ISO (GRUB-UEFI)
./scripts/build-disk.sh  # full-now.img (GPT, p/ pendrive/USB)
make run                 # QEMU (scripts/run-qemu.sh)
```

Gravar no pendrive (ex.: `/dev/sdb`): `scripts/gravador_trixieos.py`
(GUI; sem confirmação digitada; "usar todo o espaço" estende a
root ext3 preservando o GUID da partição).

> Imagens de HW: sempre limpas e **nunca bootadas** como
> `full-now.img` (validação em cópia); informar o MD5 antes do
> teste no hardware.

## Estrutura

```text
TrixieOS/
├── boot/                 # GRUB (UEFI/GOP)
├── kernel/
│   ├── rust/             # kbase (núcleo), igpu (.drv Intel),
│   │                     # irongfx (API), basicgfx (executor),
│   │                     # ahci, usb, pci, pmm, keyboard,
│   │                     # ps2mouse, bochs
│   ├── include/          # headers de ABI (documentação)
│   └── linker.ld
├── user/rust/            # servidor gráfico, apps, libirongfx
├── scripts/              # build/run/gravador
└── docs/                 # manual, drivers .drv, plano PRM/Windows
```

## Documentação

- `docs/manual.md` — manual do sistema (ver nota de atualização no topo)
- `docs/DRIVERS.md` — contrato dos drivers `.drv` (attic)
- `docs/PLANO-PRM-WINDOWS.md` — plano PRM + arquitetura miniport/UMD
- `docs/IRONGFX-1.1.md` — evolução da ABI IronGFX p/ 3D (RCS)
- `basicgfx.md` — manual do BasicGfx (papel atual: executor)

## Dependências (Debian/Ubuntu)

```bash
sudo apt install build-essential nasm grub-efi-amd64-bin grub-common \
  xorriso mtools qemu-system-x86 ovmf cargo rustc
```
