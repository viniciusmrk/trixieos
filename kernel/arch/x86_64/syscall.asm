BITS 64
GLOBAL syscall_entry
GLOBAL proc_enter_user
EXTERN syscall_handler_c
EXTERN sched_kill_current

section .text
; syscall: rax=num, rdi,rsi,rdx,r10,r8,r9=args; rcx=rip, r11=rflags
syscall_entry:
    cli                     ; sem tick na janela com RSP do usuario
                            ; (frame de IRQ cairia na stack do usuario)
    swapgs
    mov [gs:16], rsp        ; save user rsp
    mov rsp, [gs:8]         ; kernel stack

    push qword [gs:16]      ; user rsp
    push r11                ; rflags
    push rcx                ; rip
    push rbx
    push rbp
    push r12
    push r13
    push r14
    push r15
    push r9
    push r8
    push r10
    push rdx
    push rsi
    push rdi
    push rax

    mov rdi, rsp
    call syscall_handler_c

    ; exit sentinels (must not collide with normal -errno returns)
    mov r11, 0xC0DEC0DE00000001
    cmp rax, r11
    je .exit_to_kernel
    mov r11, 0xC0DEC0DE00000002
    cmp rax, r11
    je .kill_task

    mov [rsp], rax          ; return value to user
    pop rax
    pop rdi
    pop rsi
    pop rdx
    pop r10
    pop r8
    pop r9
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbp
    pop rbx
    pop rcx                 ; rip
    pop r11                 ; rflags
    pop rsp                 ; user rsp
    swapgs
    o64 sysret

.exit_to_kernel:
    mov rsp, [gs:24]        ; kernel saved rsp
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    sti                     ; entrada de syscall fez cli; religar ao voltar
    pop r15
    pop r14
    pop r13
    pop r12
    pop rbx
    pop rbp
    ret

.kill_task:
    ; discard syscall frame, kill current sched task (GS already kernel)
    mov edi, [rsp + 8]      ; exit code = original rdi (sys_exit arg0)
    add rsp, (16*8)
    mov ax, 0x10
    mov ds, ax
    mov es, ax
    mov ss, ax
    mov rsp, [gs:8]
    call sched_kill_current
.hang: hlt
    jmp .hang

; void proc_enter_user(uint64_t entry, uint64_t user_rsp, uint64_t pml4_phys)
proc_enter_user:
    push rbp
    push rbx
    push r12
    push r13
    push r14
    push r15
    mov [gs:24], rsp        ; save kernel rsp

    mov cr3, rdx            ; switch address space
    mov ax, 0x1b            ; user data selector (0x18 | 3)
    mov ds, ax
    mov es, ax
    mov fs, ax
    swapgs                  ; switch to user GS before entering ring3

    push qword 0x1b         ; SS
    push rsi                ; RSP
    pushfq
    pop rax
    or rax, 0x200           ; IF
    push rax                ; RFLAGS
    push qword 0x23         ; CS (0x20 | 3)
    push rdi                ; RIP
    iretq
