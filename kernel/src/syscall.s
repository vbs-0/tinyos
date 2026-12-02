.att_syntax prefix
.section .text

# Drops to ring 3: RDI = entry RIP, RSI = user stack top.
.global enter_user
enter_user:
    push $0x1B
    push %rsi
    push $0x202
    push $0x23
    push %rdi
    iretq

# SYSCALL entry: RCX = return RIP, R11 = RFLAGS, RSP = user stack.
.global syscall_entry
syscall_entry:
    mov %rsp, syscall_user_rsp(%rip)
    lea syscall_stack_top(%rip), %rsp

    # Build an IRET frame: SS, RSP, RFLAGS, CS, RIP.
    push $0x1B
    push syscall_user_rsp(%rip)
    push %r11
    push $0x23
    push %rcx

    # Shift the Linux argument order (num, a1, a2, a3) into the SysV order.
    mov %rdx, %r8
    mov %rsi, %rdx
    mov %rdi, %rsi
    mov %rax, %rdi
    mov %r8, %rcx

    call syscall_dispatch
    iretq

.section .bss
.align 16
syscall_user_rsp:
    .quad 0
.align 16
syscall_stack:
    .skip 16384
syscall_stack_top:
