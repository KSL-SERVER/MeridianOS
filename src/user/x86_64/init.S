/* D-028 process entry, not called by a C runtime. The loader supplies
 * the readable record at the aligned stack pointer. No red zone. */
.text
.globl _start
.type _start,@function
_start:
    cmpq %rsp, %rdi
    jne .Lbad
    testq %rdi, %rdi
    je .Lbad
    testb $15, %dil
    jne .Lbad
    movl 8(%rdi), %esi
    /* The v1 header has no provisioned service image or channel table.
     * Do not derive one from a PID, path, argument, or arbitrary input. */
    xorl %edx, %edx
    call mrd_init_v1
    movl %eax, %edi
    jmp .Lexit
.Lbad:
    movl $1, %edi
.Lexit:
    xorl %esi, %esi
    xorl %edx, %edx
    xorl %r10d, %r10d
    movabsq $0x4d52000100000003, %rax
    syscall
    ud2
.size _start, .-_start

/* A pointer to the five words is private to the C adapter. Only values
 * cross the boundary. The two-word reply is already in the SysV pair. */
.globl mrd_init_call_v1
.type mrd_init_call_v1,@function
mrd_init_call_v1:
    movq 0(%rdi), %rax
    movq 16(%rdi), %rsi
    movq 24(%rdi), %rdx
    movq 32(%rdi), %r10
    movq 8(%rdi), %rdi
    syscall
    ret
.size mrd_init_call_v1, .-mrd_init_call_v1
.section .note.GNU-stack,"",@progbits
