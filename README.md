# TrixieOS

Esqueleto inicial do **TrixieOS**: boot **GRUB-UEFI** + kernel **x86_64** (Multiboot2), sem VESA, framebuffer via **GOP/tag 8**.

## Estado atual

- Boot via GRUB (UEFI) com `multiboot2 /boot/kernel.elf`
- Entrada 32-bit -> transição para Long Mode (64-bit)
- Validação Multiboot2 magic e **tag 8** (`fb_type == RGB`)
- Panic se tag 8 ausente/inválida (conforme manual)
- Tela de boot simples desenhada no framebuffer GOP

## Dependências (Debian/Ubuntu)

```bash
sudo apt install build-essential nasm grub-efi-amd64-bin grub-common xorriso mtools qemu-system-x86 ovmf
```

## Build e execução

```bash
cd TrixieOS
make iso
make run
```

Ou manualmente:

```bash
make iso
./scripts/run-qemu.sh build/trixieos.iso
```

## Estrutura

```text
TrixieOS/
├── boot/grub/grub.cfg        # Config GRUB (UEFI, gfxterm, GOP)
├── kernel/
│   ├── arch/x86_64/boot.asm  # Multiboot2 + 32->64
│   ├── include/kernel/       # Headers do kernel
│   ├── src/                  # Código C do kernel
│   └── linker.ld
├── scripts/run-qemu.sh       # QEMU + OVMF
├── docs/manual.md            # Manual do sistema
└── Makefile
```

## Próximos passos (Fase 0)

GDT própria 64-bit, IDT/exceções, PMM, VMM, heap, libc mínima, timer, log.
