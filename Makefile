# TrixieOS - build inicial (GRUB UEFI + kernel x86_64)

CC      := gcc
LD      := ld
NASM    := nasm

BUILD   := build
ISO_DIR := $(BUILD)/isodir
KERNEL  := $(BUILD)/kernel.elf
# kernel.bin = ramdisk (TRIXIEFS) com a imagem plana do kernel (com drivers)
KERNEL_BIN := $(BUILD)/kernel.bin
KERNEL_STAGE1 := $(BUILD)/kernel-stage1.elf
KERNEL_FLAT := $(BUILD)/kernel-flat.bin
ISO     := $(BUILD)/trixieos.iso

CFLAGS  := -std=c11 -ffreestanding -fno-stack-protector -fno-pic -fno-pie \
           -m64 -mcmodel=small -mno-red-zone -mno-mmx -mno-sse -mno-sse2 \
           -Wall -Wextra -Wpedantic -I kernel/include -I kernel/initramfs -I $(BUILD) -MMD -MP
LDFLAGS := -nostdlib -static -n -T kernel/linker.ld

ASM_SRCS := $(filter-out kernel/arch/x86_64/trampoline.asm,$(wildcard kernel/arch/x86_64/*.asm))
C_SRCS   := $(wildcard kernel/src/*.c)
DRV_SRCS := $(wildcard kernel/drivers/*.c) $(wildcard kernel/drivers/*/*.c)

# Object paths (flattened to avoid subdir issues)
ASM_OBJS := $(patsubst kernel/arch/x86_64/%.asm,$(BUILD)/arch_%.o,$(ASM_SRCS))
C_OBJS   := $(patsubst kernel/src/%.c,$(BUILD)/%.o,$(filter kernel/src/%.c,$(C_SRCS))) \
            $(patsubst kernel/initramfs/%.c,$(BUILD)/initramfs_%.o,$(filter kernel/initramfs/%.c,$(C_SRCS)))
DRV_OBJS := $(foreach s,$(DRV_SRCS),$(BUILD)/drv_$(notdir $(s:.c=.o)))
INITRAMFS_OBJ := $(BUILD)/initramfs.o
OBJS_NORAM := $(ASM_OBJS) $(C_OBJS) $(DRV_OBJS) $(BUILD)/trampoline.o
OBJS     := $(OBJS_NORAM) $(INITRAMFS_OBJ)
DEPS     := $(C_OBJS:.o=.d) $(DRV_OBJS:.o=.d)

# Rust obrigatorio: os drivers de kernel vivem em kernel/rust/* e
# os .c sao apenas shims (fallbacks C removidos). Sem cargo = erro.
CARGO_BIN := $(shell if [ -x $$HOME/.cargo/bin/cargo ]; then echo $$HOME/.cargo/bin/cargo; elif command -v cargo >/dev/null 2>&1; then command -v cargo; fi)
ifeq ($(strip $(CARGO_BIN)),)
$(error cargo nao encontrado: instale o Rustup (~/.cargo/bin/cargo) e rode com PATH incluindo-o)
endif
RS_IGPU_DIR := kernel/rust/igpu
RS_GFX_DIR := kernel/rust/basicgfx
RS_GFX_LIB := $(RS_GFX_DIR)/target/x86_64-unknown-none/release/libtrixie_basicgfx.a
RS_AHCI_DIR := kernel/rust/ahci
RS_AHCI_LIB := $(RS_AHCI_DIR)/target/x86_64-unknown-none/release/libtrixie_ahci.a
RS_PS2_DIR := kernel/rust/ps2mouse
RS_PS2_LIB := $(RS_PS2_DIR)/target/x86_64-unknown-none/release/libtrixie_ps2mouse.a
RS_KBD_DIR := kernel/rust/keyboard
RS_KBD_LIB := $(RS_KBD_DIR)/target/x86_64-unknown-none/release/libtrixie_keyboard.a
RS_BOCHS_DIR := kernel/rust/bochs
RS_BOCHS_LIB := $(RS_BOCHS_DIR)/target/x86_64-unknown-none/release/libtrixie_bochs.a
RS_USB_DIR := kernel/rust/usb
RS_USB_LIB := $(RS_USB_DIR)/target/x86_64-unknown-none/release/libtrixie_usb.a
RS_PCI_DIR := kernel/rust/pci
RS_PCI_LIB := $(RS_PCI_DIR)/target/x86_64-unknown-none/release/libtrixie_pci.a
RS_IRONGFX_DIR := kernel/rust/irongfx
RS_IRONGFX_LIB := $(RS_IRONGFX_DIR)/target/x86_64-unknown-none/release/libtrixie_irongfx_kernel.a
RS_KBASE_DIR := kernel/rust/kbase
RS_KBASE_LIB := $(RS_KBASE_DIR)/target/x86_64-unknown-none/release/libtrixie_kbase.a
RS_LIBS := $(RS_KBASE_LIB) $(RS_GFX_LIB) $(RS_AHCI_LIB) $(RS_PS2_LIB) $(RS_KBD_LIB) $(RS_BOCHS_LIB) $(RS_USB_LIB) $(RS_PCI_LIB) $(RS_IRONGFX_LIB)

vpath %.c kernel/src kernel/initramfs $(sort $(dir $(DRV_SRCS)))

INITRAMFS_SRC := initramfs_root
INITRAMFS_BIN := $(BUILD)/initramfs.bin
RAMDISK_ROOT := $(BUILD)/ramdisk-root

.PHONY: all iso run clean dirs

all: $(KERNEL) $(KERNEL_BIN)

# Passada 1: kernel sem ramdisk -> imagem plana (kernel+drivers)
# Simbolos do ramdisk vazios aqui (passada 2 embute o kernel.bin real)
$(KERNEL_STAGE1): $(OBJS_NORAM) $(RS_LIBS) kernel/linker.ld
	$(LD) $(LDFLAGS) --defsym _binary_build_kernel_bin_start=_kernel_start --defsym _binary_build_kernel_bin_end=_kernel_start $(OBJS_NORAM) --start-group $(RS_LIBS) --end-group -o $@

$(KERNEL_FLAT): $(KERNEL_STAGE1)
	objcopy -O binary $(KERNEL_STAGE1) $@

# Ramdisk kernel.bin (TRIXIEFS): contem kernel.bin (imagem plana) + drivers.txt
# Desktop/apps NAO entram aqui - ficam no disco (HD/USB).
$(KERNEL_BIN): $(KERNEL_FLAT) scripts/gen_initramfs.py | dirs
	@mkdir -p $(RAMDISK_ROOT)
	cp $(KERNEL_FLAT) $(RAMDISK_ROOT)/kernel.bin
	@printf 'sata/ahci\nusb/xhci-ehci\ndriver/gpu/intel-HSW-GPU.drv\nnet/e1000.drv\nvideo/basicgfx\ninput/keyboard\ninput/ps2mouse\n' > $(RAMDISK_ROOT)/drivers.txt
	python3 scripts/gen_initramfs.py $(RAMDISK_ROOT) $@
	@echo "Kernel BIN (ramdisk): $(KERNEL_BIN)"

dirs:
	@mkdir -p $(BUILD)

$(BUILD)/buildnum.h: FORCE | dirs
	@N=$$(cat BUILDNUM 2>/dev/null || echo 0); N=$$((N+1)); echo $$N > BUILDNUM; printf '#define TRIXIE_BUILD_NUM %s\n' "$$N" > $@; printf 'pub const TRIXIE_BUILD_NUM: u32 = %s;\n' "$$N" > $(BUILD)/buildnum.rs; echo "Build: $$N"

FORCE:
.PHONY: FORCE

$(BUILD)/arch_%.o: kernel/arch/x86_64/%.asm | dirs
	$(NASM) -f elf64 $< -o $@

$(BUILD)/trampoline.bin: kernel/arch/x86_64/trampoline.asm | dirs
	$(NASM) -f bin $< -o $@

$(BUILD)/trampoline.o: $(BUILD)/trampoline.bin
	objcopy -I binary -O elf64-x86-64 -B i386:x86-64 \
	  --redefine-sym _binary_build_trampoline_bin_start=trampoline_start \
	  --redefine-sym _binary_build_trampoline_bin_end=trampoline_end \
	  --redefine-sym _binary_build_trampoline_bin_size=trampoline_size \
	  $< $@

$(INITRAMFS_BIN): $(INITRAMFS_SRC) scripts/gen_initramfs.py | dirs
	python3 scripts/gen_initramfs.py $(INITRAMFS_SRC) $@

$(INITRAMFS_OBJ): $(KERNEL_BIN) | dirs
	objcopy -I binary -O elf64-x86-64 -B i386:x86-64 \
	  --rename-section .data=.rodata \
	  $< $@

$(BUILD)/%.o: kernel/src/%.c | dirs $(BUILD)/buildnum.h
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/initramfs_%.o: kernel/initramfs/%.c | dirs $(BUILD)/buildnum.h
	$(CC) $(CFLAGS) -c $< -o $@

# So o basicgfx compila com -O2 (hotspot de pixels sobre buffers da CPU).
# USB/PS2/AHCI/IGPU ficam em -O0: sao drivers de DMA/MMIO com rings
# escritos pelo hardware sem volatile — -O2 ali e risco sem ganho.
# SSE segue desligado no codigo geral via CFLAGS (so funcoes com
# target especifico emitem SSE2/AVX2).
$(BUILD)/drv_basicgfx.o: kernel/drivers/video/basicgfx.c | dirs $(BUILD)/buildnum.h
	$(CC) $(CFLAGS) -O2 -c $< -o $@

$(BUILD)/drv_%.o: %.c | dirs $(BUILD)/buildnum.h
	$(CC) $(CFLAGS) -c $< -o $@

$(RS_GFX_LIB): $(RS_GFX_DIR)/src/lib.rs $(RS_GFX_DIR)/Cargo.toml
	cd $(RS_GFX_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_AHCI_LIB): $(RS_AHCI_DIR)/src/lib.rs $(RS_AHCI_DIR)/Cargo.toml
	cd $(RS_AHCI_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_PS2_LIB): $(RS_PS2_DIR)/src/lib.rs $(RS_PS2_DIR)/Cargo.toml
	cd $(RS_PS2_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_KBD_LIB): $(RS_KBD_DIR)/src/lib.rs $(RS_KBD_DIR)/Cargo.toml
	cd $(RS_KBD_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_BOCHS_LIB): $(RS_BOCHS_DIR)/src/lib.rs $(RS_BOCHS_DIR)/Cargo.toml
	cd $(RS_BOCHS_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_USB_LIB): $(RS_USB_DIR)/src/lib.rs $(RS_USB_DIR)/Cargo.toml
	cd $(RS_USB_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_PCI_LIB): $(RS_PCI_DIR)/src/lib.rs $(RS_PCI_DIR)/Cargo.toml
	cd $(RS_PCI_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_IRONGFX_LIB): $(RS_IRONGFX_DIR)/src/lib.rs $(RS_IRONGFX_DIR)/Cargo.toml
	cd $(RS_IRONGFX_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

$(RS_KBASE_LIB): $(wildcard $(RS_KBASE_DIR)/src/*.rs) $(RS_KBASE_DIR)/Cargo.toml $(BUILD)/buildnum.h
	cd $(RS_KBASE_DIR) && $(CARGO_BIN) build --release --target x86_64-unknown-none

# Modulo Intel no contrato attic: crate Rust em code-model=small
# (texto so' com relocs relativos; ponteiros absolutos em dados
# viram RTAB no packer), linkado EXEC base-0 com --emit-relocs e
# empacotado por scripts/mk_drv.py como .drv flat+RTAB.
RS_IGPU_MOD_LIB := $(RS_IGPU_DIR)/target-mod/x86_64-unknown-none/release/libtrixie_igpu.a
$(RS_IGPU_MOD_LIB): $(RS_IGPU_DIR)/src/lib.rs $(RS_IGPU_DIR)/Cargo.toml
	cd $(RS_IGPU_DIR) && CARGO_TARGET_DIR="$(CURDIR)/$(RS_IGPU_DIR)/target-mod" RUSTFLAGS="-C code-model=small -C lto=off" $(CARGO_BIN) build --release --target x86_64-unknown-none

$(BUILD)/intel-HSW-GPU.elf: $(RS_IGPU_MOD_LIB)
	ld --emit-relocs -z noexecstack -Ttext=0x0 -e module_entry --undefined=module_entry -o $@ $(RS_IGPU_MOD_LIB)

$(BUILD)/intel-HSW-GPU.drv: $(BUILD)/intel-HSW-GPU.elf scripts/mk_drv.py | dirs
	python3 scripts/mk_drv.py $(BUILD)/intel-HSW-GPU.elf $@ intel-HSW-GPU

# Miniport de rede e1000 (82540EM/QEMU): mesmo contrato attic do igpu.
RS_E1000_DIR := kernel/rust/nete1000
RS_E1000_MOD_LIB := $(RS_E1000_DIR)/target-mod/x86_64-unknown-none/release/libtrixie_e1000.a
$(RS_E1000_MOD_LIB): $(RS_E1000_DIR)/src/lib.rs $(RS_E1000_DIR)/Cargo.toml
	cd $(RS_E1000_DIR) && CARGO_TARGET_DIR="$(CURDIR)/$(RS_E1000_DIR)/target-mod" RUSTFLAGS="-C code-model=small -C lto=off" $(CARGO_BIN) build --release --target x86_64-unknown-none

$(BUILD)/e1000.elf: $(RS_E1000_MOD_LIB)
	ld --emit-relocs -z noexecstack -Ttext=0x0 -e module_entry --undefined=module_entry -o $@ $(RS_E1000_MOD_LIB)

$(BUILD)/e1000.drv: $(BUILD)/e1000.elf scripts/mk_drv.py | dirs
	python3 scripts/mk_drv.py $(BUILD)/e1000.elf $@ e1000-net

# Miniport de rede Realtek RTL8168/8111 (10EC:8168): mesmo contrato.
RS_RTL_DIR := kernel/rust/netrtl8168
RS_RTL_MOD_LIB := $(RS_RTL_DIR)/target-mod/x86_64-unknown-none/release/libtrixie_rtl8168.a
$(RS_RTL_MOD_LIB): $(RS_RTL_DIR)/src/lib.rs $(RS_RTL_DIR)/Cargo.toml
	cd $(RS_RTL_DIR) && CARGO_TARGET_DIR="$(CURDIR)/$(RS_RTL_DIR)/target-mod" RUSTFLAGS="-C code-model=small -C lto=off" $(CARGO_BIN) build --release --target x86_64-unknown-none

$(BUILD)/rtl8168.elf: $(RS_RTL_MOD_LIB)
	ld --emit-relocs -z noexecstack -Ttext=0x0 -e module_entry --undefined=module_entry -o $@ $(RS_RTL_MOD_LIB)

$(BUILD)/rtl8168.drv: $(BUILD)/rtl8168.elf scripts/mk_drv.py | dirs
	python3 scripts/mk_drv.py $(BUILD)/rtl8168.elf $@ rtl8168-net

# Miniport WiFi Atheros ath9k (AR9462/AR9565...) - F0 (probe/reset/revisao).
RS_ATH9K_DIR := kernel/rust/netath9k
RS_ATH9K_MOD_LIB := $(RS_ATH9K_DIR)/target-mod/x86_64-unknown-none/release/libtrixie_ath9k.a
$(RS_ATH9K_MOD_LIB): $(RS_ATH9K_DIR)/src/lib.rs $(RS_ATH9K_DIR)/Cargo.toml
	cd $(RS_ATH9K_DIR) && CARGO_TARGET_DIR="$(CURDIR)/$(RS_ATH9K_DIR)/target-mod" RUSTFLAGS="-C code-model=small -C lto=off" $(CARGO_BIN) build --release --target x86_64-unknown-none

$(BUILD)/ath9k.elf: $(RS_ATH9K_MOD_LIB)
	ld --emit-relocs -z noexecstack -Ttext=0x0 -e module_entry --undefined=module_entry -o $@ $(RS_ATH9K_MOD_LIB)

$(BUILD)/ath9k.drv: $(BUILD)/ath9k.elf scripts/mk_drv.py | dirs
	python3 scripts/mk_drv.py $(BUILD)/ath9k.elf $@ ath9k-net

# Driver de audio Intel HD Audio (class 04 sub 03): mesmo contrato .drv.
RS_HDA_DIR := kernel/rust/audiohda
RS_HDA_MOD_LIB := $(RS_HDA_DIR)/target-mod/x86_64-unknown-none/release/libtrixie_audiohda.a
$(RS_HDA_MOD_LIB): $(RS_HDA_DIR)/src/lib.rs $(RS_HDA_DIR)/Cargo.toml
	cd $(RS_HDA_DIR) && CARGO_TARGET_DIR="$(CURDIR)/$(RS_HDA_DIR)/target-mod" RUSTFLAGS="-C code-model=small -C lto=off" $(CARGO_BIN) build --release --target x86_64-unknown-none

$(BUILD)/audiohda.elf: $(RS_HDA_MOD_LIB)
	ld --emit-relocs -z noexecstack -Ttext=0x0 -e module_entry --undefined=module_entry -o $@ $(RS_HDA_MOD_LIB)

$(BUILD)/audiohda.drv: $(BUILD)/audiohda.elf scripts/mk_drv.py | dirs
	python3 scripts/mk_drv.py $(BUILD)/audiohda.elf $@ audiohda-audio

# Driver de audio AC'97 (class 04 sub 01): mesmo contrato .drv.
RS_AC97_DIR := kernel/rust/audioac97
RS_AC97_MOD_LIB := $(RS_AC97_DIR)/target-mod/x86_64-unknown-none/release/libtrixie_audioac97.a
$(RS_AC97_MOD_LIB): $(RS_AC97_DIR)/src/lib.rs $(RS_AC97_DIR)/Cargo.toml
	cd $(RS_AC97_DIR) && CARGO_TARGET_DIR="$(CURDIR)/$(RS_AC97_DIR)/target-mod" RUSTFLAGS="-C code-model=small -C lto=off" $(CARGO_BIN) build --release --target x86_64-unknown-none

$(BUILD)/audioac97.elf: $(RS_AC97_MOD_LIB)
	ld --emit-relocs -z noexecstack -Ttext=0x0 -e module_entry --undefined=module_entry -o $@ $(RS_AC97_MOD_LIB)

$(BUILD)/audioac97.drv: $(BUILD)/audioac97.elf scripts/mk_drv.py | dirs
	python3 scripts/mk_drv.py $(BUILD)/audioac97.elf $@ audioac97-audio

$(KERNEL): $(BUILD)/buildnum.h $(OBJS) $(RS_LIBS) kernel/linker.ld
	$(LD) $(LDFLAGS) $(OBJS) --start-group $(RS_LIBS) --end-group -o $@
	@echo "Kernel ELF: $(KERNEL)"

iso: $(KERNEL) $(KERNEL_BIN)
	@mkdir -p $(ISO_DIR)/boot/grub
	cp $(KERNEL) $(ISO_DIR)/boot/kernel.elf
	cp $(KERNEL_BIN) $(ISO_DIR)/boot/kernel.bin
	cp boot/grub/grub.cfg $(ISO_DIR)/boot/grub/grub.cfg
	grub-mkrescue -o $(ISO) $(ISO_DIR)
	@echo "ISO: $(ISO)"

run: iso
	./scripts/run-qemu.sh $(ISO)

clean:
	rm -rf $(BUILD)

-include $(DEPS)
