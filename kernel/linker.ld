/* TrixieOS kernel linker script - x86_64, loaded by GRUB Multiboot2 */
ENTRY(_start)

SECTIONS
{
    /* Kernel loaded at 1 MiB (conventional for Multiboot) */
    . = 1M;

    _kernel_start = .;

    .boot ALIGN(4K) :
    {
        KEEP(*(.multiboot2))
    }

    .text ALIGN(4K) :
    {
        *(.text .text.*)
    }

    .rodata ALIGN(4K) :
    {
        *(.rodata .rodata.*)
    }

    .data ALIGN(4K) :
    {
        *(.data .data.*)
    }

    .bss ALIGN(4K) :
    {
        *(COMMON)
        *(.bss .bss.*)
    }

    _kernel_end = .;

/* initramfs embutido no kernel */
.initramfs ALIGN(4K) :
{
    __initramfs_start = .;
    KEEP(*(.initramfs))
    __initramfs_end = .;
}

    /DISCARD/ :
    {
        *(.comment)
        *(.eh_frame)
        *(.note.gnu.build-id)
    }
}
