; SMP AP trampoline, copied to 0x7000
[ORG 0x7000]
[bits 16]

%define DATA 0x7F00
; DATA+0x00: CR3 (8)
; DATA+0x08: RSP (8)
; DATA+0x10: ENTRY (8)
; DATA+0x18: GDT limit (2) + base (4)
; DATA+0x20: GDT (5*8=40 bytes)

ap_start:
    cli
    xor ax, ax
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov sp, 0x7C00

    lgdt [DATA + 0x18]

    mov eax, cr0
    or  eax, 1
    mov cr0, eax
    jmp 0x08:ap32

[bits 32]
ap32:
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax

    mov eax, cr4
    or  eax, (1 << 5) | (1 << 9) | (1 << 10)
    mov cr4, eax

    mov eax, [DATA + 0x00]
    mov cr3, eax

    mov ecx, 0xC0000080
    rdmsr
    or eax, (1 << 8)
    wrmsr

    mov eax, cr0
    and eax, ~(1 << 2)
    or  eax, (1 << 31) | (1 << 1)
    mov cr0, eax

    jmp 0x18:ap64

[bits 64]
ap64:
    mov ax, 0x20
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax
    mov rsp, [DATA + 0x08]
    mov rax, [DATA + 0x10]
    call rax
.halt:
    hlt
    jmp .halt
