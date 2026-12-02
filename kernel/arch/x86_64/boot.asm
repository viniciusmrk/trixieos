; TrixieOS - Multiboot2 32-bit entry, transitions to x86_64 long mode
; Boot: GRUB (UEFI) -> Multiboot2 -> _start (32-bit) -> long_mode_start (64-bit) -> kmain

BITS 32

section .multiboot2
align 8
mb2_header_start:
    dd 0xE85250D6                ; Multiboot2 magic
    dd 0                         ; Architecture: i386 (protected mode)
    dd mb2_header_end - mb2_header_start
    dd -(0xE85250D6 + 0 + (mb2_header_end - mb2_header_start))

    ; Framebuffer tag (type 5) - request GOP/RGB framebuffer from GRUB
    align 8
    dw 5                         ; type = framebuffer
    dw 0                         ; flags
    dd 20                        ; size
    dd 0                         ; width  (0 = no preference)
    dd 0                         ; height (0 = no preference)
    dd 32                        ; depth

    ; End tag
    align 8
    dw 0                         ; type = end
    dw 0                         ; flags
    dd 8                         ; size
mb2_header_end:

section .text
global _start
extern kmain

_start:
    cli
    mov esp, stack_top

    ; Save Multiboot2 magic and info pointer (EBX is physical addr)
    mov [mb2_magic], eax
    mov [mb2_info], ebx

    call check_cpuid
    call check_long_mode
    call setup_page_tables
    call enable_paging

    lgdt [gdt64.pointer]
    jmp gdt64.code:long_mode_start

; --- Checks ---

check_cpuid:
    pushfd
    pop eax
    mov ecx, eax
    xor eax, 1 << 21
    push eax
    popfd
    pushfd
    pop eax
    push ecx
    popfd
    cmp eax, ecx
    je .no_cpuid
    ret
.no_cpuid:
    mov al, 'C'
    jmp error

check_long_mode:
    mov eax, 0x80000000
    cpuid
    cmp eax, 0x80000001
    jb .no_long_mode
    mov eax, 0x80000001
    cpuid
    test edx, 1 << 29
    jz .no_long_mode
    ret
.no_long_mode:
    mov al, 'L'
    jmp error

; --- Paging: identity map first 4 GiB using 2 MiB huge pages ---

setup_page_tables:
    ; PML4[0] -> PDPT
    mov eax, pdpt
    or eax, 0x03                 ; present + writable
    mov [pml4], eax
    mov dword [pml4 + 4], 0

    ; PDPT[0..3] -> PD0..PD3 (4 GiB)
    mov eax, pd0
    or eax, 0x03
    mov [pdpt + 0], eax
    mov dword [pdpt + 4], 0

    mov eax, pd1
    or eax, 0x03
    mov [pdpt + 8], eax
    mov dword [pdpt + 12], 0

    mov eax, pd2
    or eax, 0x03
    mov [pdpt + 16], eax
    mov dword [pdpt + 20], 0

    mov eax, pd3
    or eax, 0x03
    mov [pdpt + 24], eax
    mov dword [pdpt + 28], 0

    ; Fill PDs with 2 MiB huge pages, identity mapped
    mov edi, pd0
    mov eax, 0x83                ; present + writable + huge
    mov ecx, 512 * 4             ; 4 PDs * 512 entries = 4 GiB
.map_loop:
    mov [edi], eax
    mov dword [edi + 4], 0
    add eax, 0x200000            ; next 2 MiB
    add edi, 8
    loop .map_loop
    ret

enable_paging:
    ; Load PML4 into CR3
    mov eax, pml4
    mov cr3, eax

    ; Enable PAE + SSE/SSE2 (CR4.PAE|OSFXSR|OSXMMEXCPT)
    mov eax, cr4
    or eax, (1 << 5) | (1 << 9) | (1 << 10)
    mov cr4, eax

    ; Enable Long Mode (EFER.LME = bit 8)
    mov ecx, 0xC0000080
    rdmsr
    or eax, 1 << 8
    wrmsr

    ; Enable paging (CR0.PG) + SSE (CR0.MP set, CR0.EM clear)
    mov eax, cr0
    and eax, ~(1 << 2)
    or eax, (1 << 31) | (1 << 1)
    mov cr0, eax
    ret

; Error: print 'ERR: X' to VGA text (if present) and halt
error:
    mov dword [0xB8000], 0x4F524F45 ; 'ER'
    mov dword [0xB8004], 0x4F3A4F52 ; 'R:'
    mov dword [0xB8008], 0x4F204F20 ; '  '
    mov byte  [0xB800A], al
    mov byte  [0xB800B], 0x4F
.halt:
    cli
    hlt
    jmp .halt

BITS 64
long_mode_start:
    ; Load data segments
    mov ax, gdt64.data
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov fs, ax
    mov gs, ax

    ; Set up 64-bit stack
    mov rsp, stack_top

    ; Pass Multiboot2 info pointer as first arg (RDI, System V ABI)
    ; mb2_info was stored as 32-bit physical address
    xor rdi, rdi
    mov edi, [mb2_magic]
    xor rsi, rsi
    mov esi, [mb2_info]
    call kmain

.hang:
    cli
    hlt
    jmp .hang

section .bss
align 4096
pml4:  resb 4096
pdpt:  resb 4096
pd0:   resb 4096
pd1:   resb 4096
pd2:   resb 4096
pd3:   resb 4096

align 16
stack_bottom:
    resb 262144                  ; 256 KiB stack
stack_top:

section .data
align 4
mb2_magic: dd 0
mb2_info:  dd 0

section .rodata
align 8
gdt64:
    dq 0                         ; null descriptor
.code: equ $ - gdt64
    dq (1 << 43) | (1 << 44) | (1 << 47) | (1 << 53) ; code: exec, desc, present, long
.data: equ $ - gdt64
    dq (1 << 41) | (1 << 44) | (1 << 47)              ; data: write, desc, present
.pointer:
    dw $ - gdt64 - 1
    dq gdt64
