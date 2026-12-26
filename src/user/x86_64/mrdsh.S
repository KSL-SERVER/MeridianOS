/* D-028 entry. Initial RSP and RDI both point to the complete readable
 * record. The first SysV call uses the stack strictly below it. */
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
    call mrdsh_entry_v1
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

.globl mrdsh_call_v1
.type mrdsh_call_v1,@function
mrdsh_call_v1:
    movq 0(%rdi), %rax
    movq 16(%rdi), %rsi
    movq 24(%rdi), %rdx
    movq 32(%rdi), %r10
    movq 8(%rdi), %rdi
    syscall
    ret
.size mrdsh_call_v1, .-mrdsh_call_v1
.section .note.GNU-stack,"",@progbits
