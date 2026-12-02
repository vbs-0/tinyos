.att_syntax prefix
.section .text

# Loads our GDT's kernel code selector (0x08) and reloads the data segments (0x10).
.global gdt_reload
gdt_reload:
    push $0x08
    lea 1f(%rip), %rax
    push %rax
    lretq
1:
    mov $0x10, %ax
    mov %ax, %ds
    mov %ax, %es
    mov %ax, %fs
    mov %ax, %gs
    mov %ax, %ss
    ret
