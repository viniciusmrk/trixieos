# TrixieOS - build inicial (GRUB UEFI + kernel x86_64)

CC      := gcc
LD      := ld
NASM    := nasm

BUILD   := build
ISO_DIR := $(BUILD)/isodir
KERNEL  := $(BUILD)/kernel.elf
ISO     := $(BUILD)/trixieos.iso

CFLAGS  := -std=c11 -ffreestanding -fno-stack-protector -fno-pic -fno-pie \
           -m64 -mcmodel=small -mno-red-zone -mno-mmx -mno-sse -mno-sse2 \
           -Wall -Wextra -Wpedantic -I kernel/include -I kernel/initramfs -I $(BUILD) -MMD -MP
LDFLAGS := -nostdlib -static -n -T kernel/linker.ld

ASM_SRCS := $(filter-out kernel/arch/x86_64/trampoline.asm,$(wildcard kernel/arch/x86_64/*.asm))
C_SRCS   := $(wildcard kernel/src/*.c) kernel/initramfs/initramfs_core.c
DRV_SRCS := $(wildcard kernel/drivers/*.c) $(wildcard kernel/drivers/*/*.c)

# Object paths (flattened to avoid subdir issues)
ASM_OBJS := $(patsubst kernel/arch/x86_64/%.asm,$(BUILD)/arch_%.o,$(ASM_SRCS))
C_OBJS   := $(patsubst kernel/src/%.c,$(BUILD)/%.o,$(filter kernel/src/%.c,$(C_SRCS))) \
            $(patsubst kernel/initramfs/%.c,$(BUILD)/initramfs_%.o,$(filter kernel/initramfs/%.c,$(C_SRCS)))
DRV_OBJS := $(foreach s,$(DRV_SRCS),$(BUILD)/drv_$(notdir $(s:.c=.o)))
INITRAMFS_OBJ := $(BUILD)/initramfs.o
OBJS     := $(ASM_OBJS) $(C_OBJS) $(DRV_OBJS) $(INITRAMFS_OBJ) $(BUILD)/trampoline.o
DEPS     := $(C_OBJS:.o=.d) $(DRV_OBJS:.o=.d)

vpath %.c kernel/src kernel/initramfs $(sort $(dir $(DRV_SRCS)))

INITRAMFS_SRC := initramfs_root
INITRAMFS_BIN := $(BUILD)/initramfs.bin

.PHONY: all iso run clean dirs

all: $(KERNEL)

dirs:
	@mkdir -p $(BUILD)

$(BUILD)/buildnum.h: FORCE | dirs
	@N=$$(cat BUILDNUM 2>/dev/null || echo 0); N=$$((N+1)); echo $$N > BUILDNUM; printf '#define TRIXIE_BUILD_NUM %s\n' "$$N" > $@; echo "Build: $$N"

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

$(INITRAMFS_OBJ): $(INITRAMFS_BIN) | dirs
	objcopy -I binary -O elf64-x86-64 -B i386:x86-64 \
	  --redefine-sym _binary_build_initramfs_bin_start=__initramfs_start \
	  --redefine-sym _binary_build_initramfs_bin_end=__initramfs_end \
	  --redefine-sym _binary_build_initramfs_bin_size=__initramfs_size \
	  $< $@

$(BUILD)/%.o: kernel/src/%.c | dirs $(BUILD)/buildnum.h
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/initramfs_%.o: kernel/initramfs/%.c | dirs $(BUILD)/buildnum.h
	$(CC) $(CFLAGS) -c $< -o $@

$(BUILD)/drv_%.o: %.c | dirs $(BUILD)/buildnum.h
	$(CC) $(CFLAGS) -c $< -o $@

$(KERNEL): $(BUILD)/buildnum.h $(OBJS) kernel/linker.ld
	$(LD) $(LDFLAGS) $(OBJS) -o $@
	@echo "Kernel ELF: $(KERNEL)"

iso: $(KERNEL)
	@mkdir -p $(ISO_DIR)/boot/grub
	cp $(KERNEL) $(ISO_DIR)/boot/kernel.elf
	cp boot/grub/grub.cfg $(ISO_DIR)/boot/grub/grub.cfg
	grub-mkrescue -o $(ISO) $(ISO_DIR)
	@echo "ISO: $(ISO)"

run: iso
	./scripts/run-qemu.sh $(ISO)

clean:
	rm -rf $(BUILD)

-include $(DEPS)
