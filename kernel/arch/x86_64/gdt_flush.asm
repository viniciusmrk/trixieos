BITS 64
GLOBAL gdt_flush

section .text
gdt_flush:
    lgdt [rdi]

    ; Reload data segments
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax

    ; Reload CS via far return
    pop rdi                 ; return address
    mov rax, 0x08
    push rax
    push rdi
    retfq
