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

# Runs a child program in ring 3 and returns its exit status in RAX.
# RDI = entry RIP, RSI = user stack top. Callee-saved registers and RSP are parked in
# child_parent_rsp; child_return (RDI = status) unwinds back to the caller.
.global run_child
run_child:
    push %rbx
    push %rbp
    push %r12
    push %r13
    push %r14
    push %r15
    mov %rsp, child_parent_rsp(%rip)
    push $0x1B
    push %rsi
    push $0x202
    push $0x23
    push %rdi
    iretq

.global child_return
child_return:
    mov child_parent_rsp(%rip), %rsp
    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %rbp
    pop %rbx
    mov %rdi, %rax
    ret

# SYSCALL entry: RCX = return RIP, R11 = RFLAGS, RSP = user stack.
# The Rust dispatcher clobbers caller-saved registers, so the stub saves and restores
# every register the syscall ABI requires to survive (all except RAX/RCX/R11).
.global syscall_entry
syscall_entry:
    mov %rsp, syscall_user_rsp(%rip)
    mov syscall_stack_ptr(%rip), %rsp

    # IRET frame: SS, RSP, RFLAGS, CS, RIP.
    push $0x1B
    push syscall_user_rsp(%rip)
    push %r11
    push $0x23
    push %rcx

    # Save registers: rax, rdi, rsi, rdx, r8, r9, r10, rbx, rbp, r12-r15.
    push %rax
    push %rdi
    push %rsi
    push %rdx
    push %r8
    push %r9
    push %r10
    push %rbx
    push %rbp
    push %r12
    push %r13
    push %r14
    push %r15

    # Arguments: num=[rsp+96], a1=[rsp+88], a2=[rsp+80], a3=[rsp+72].
    mov 96(%rsp), %rdi
    mov 88(%rsp), %rsi
    mov 80(%rsp), %rdx
    mov 72(%rsp), %rcx
    mov 48(%rsp), %r8
    mov 64(%rsp), %r9

    call syscall_dispatch
    mov %rax, syscall_result(%rip)

    pop %r15
    pop %r14
    pop %r13
    pop %r12
    pop %rbp
    pop %rbx
    pop %r10
    pop %r9
    pop %r8
    pop %rdx
    pop %rsi
    pop %rdi
    pop %rax
    mov syscall_result(%rip), %rax

    iretq

.section .data
.align 16
.global syscall_stack_ptr
syscall_stack_ptr:
    .quad syscall_stack_top

.section .bss
.align 16
child_parent_rsp:
    .quad 0
.align 16
syscall_user_rsp:
    .quad 0
.align 16
syscall_result:
    .quad 0
.align 16
syscall_stack:
    .skip 16384
.global syscall_stack_top
syscall_stack_top:
.align 16
.global syscall_stack_b_top
    .skip 65536
syscall_stack_b_top:


