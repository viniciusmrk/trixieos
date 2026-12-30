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
        _stext = .;
        *(.text .text.*)
        _etext = .;
    }

    .rodata ALIGN(4K) :
    {
        _srodata = .;
        *(.rodata .rodata.*)
        _erodata = .;
    }

    .data ALIGN(4K) :
    {
        _sdata = .;
        *(.data .data.*)
        _edata = .;
    }

    /* .got alinhado a 4K para ficar em pagina propria, sem dividir
       pagina com o fim gravavel de .data (protecao RO por pagina). */
    .got ALIGN(4K) :
    {
        _sgot = .;
        *(.got .got.*)
        _egot = .;
    }

    .bss ALIGN(4K) :
    {
        _sbss = .;   /* NT2c: inicio da .bss (flag rip_in_bss no diag de badframe) */
        *(COMMON)
        *(.bss .bss.*)
        _ebss = .;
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
