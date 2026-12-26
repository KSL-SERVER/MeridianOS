#include "interrupt_frame.h"
    .text
    .globl os_load_gdt
os_load_gdt:
    lgdt (%rcx)
    pushq $0x08
    leaq .Lnew_cs(%rip), %rax
    pushq %rax
    lretq
.Lnew_cs:
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    xorw %ax, %ax
    movw %ax, %fs
    movw %ax, %gs
    movw $0x18, %ax
    ltr %ax
    retq

    # A fixed 16-byte stride eliminates an address table and its relocations.
    # Normalize exceptions that already push an error code and all other
    # interrupts into [vector, error, RIP, CS, RFLAGS, old RSP, old SS].
    .p2align 4
    .globl os_interrupt_vectors
os_interrupt_vectors:
    .set vec, 0
    .rept 256
    .if !(vec == 8 || (vec >= 10 && vec <= 14) || vec == 17 || vec == 21 || vec == 29 || vec == 30)
    pushq $0
    .endif
    pushq $vec
    jmp .Ldispatch
    .p2align 4, 0x90
    .set vec, vec + 1
    .endr

.Ldispatch:
#if OS_NATIVE_GATE
    # Save *all* GPRs on the task's private RSP0 before any ABI call.
    testb $3, 24(%rsp)
    jnz os_x86_native_interrupt_v1
#endif
    # Interrupted code may be in the middle of any instruction sequence.
    # Save even volatile FP state: interruption is not an ABI call boundary.
    cld
    pushq %rax
    pushq %rcx
    pushq %rdx
    pushq %r8
    pushq %r9
    pushq %r10
    pushq %r11
    pushq %rbx

    # MS x64: keep the unaligned stack in a nonvolatile register and reserve
    # 32 bytes of shadow space. Other nonvolatiles are preserved by the callee.
    movq %rsp, %rbx
    leaq 64(%rsp), %rcx
    andq $-16, %rsp
    # Shadow space is separate from the interrupted owner's aligned
    # image. Nested exceptions and switches from a timer frame each get
    # their own save area; the handler starts with a clean environment.
    subq $(32 + 512), %rsp
    fxsave64 32(%rsp)
    fninit
    fxrstor64 os_x86_clean_fx_v1(%rip)
#if OS_EARLY_RUN
    testb $3, 24(%rcx)          # interrupted CS.RPL
    jz .Lkernel_interrupt
    pushfq
    andq $~(1 << 18), (%rsp)    # do not inherit user AC in kernel C
    popfq
    movq 56(%rbx), %rdx         # interrupted RAX, not the handler's
    movq 40(%rbx), %r8          # interrupted RDX
    callq os_x86_early_trap_v1
    testq %rax, %rax
    jnz .Lresume_console
    jmp .Lrestore
.Lkernel_interrupt:
#endif
    callq os_interrupt_dispatch
.Lrestore:
    fninit
    fxrstor64 32(%rsp)
    movq %rbx, %rsp

    popq %rbx
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rdx
    popq %rcx
    popq %rax
    addq $16, %rsp
    iretq

#if OS_EARLY_RUN
    # MS x64, IF clear. RCX: private save slot, RDX: checked root,
    # R8: checked entry, R9: user stack top. Keep the kernel continuation
    # on the suspended console stack, separate from the TSS.RSP0 stack.
    .globl os_x86_early_enter_v1
os_x86_early_enter_v1:
    pushfq
    pushq %rbx
    pushq %rbp
    pushq %rsi
    pushq %rdi
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    subq $512, %rsp
    fxsave64 (%rsp)
    movq %cr3, %rax
    pushq %rax
    movq %rsp, (%rcx)
    fninit
    fxrstor64 os_x86_clean_fx_v1(%rip)

    pushq $X86_EARLY_DATA
    pushq %r9
    pushq $0x202                 # IF, mandatory bit 1, IOPL 0
    pushq $X86_EARLY_CODE
    pushq %r8
    movw $X86_EARLY_DATA, %ax
    movw %ax, %ds
    movw %ax, %es
    movq %rdx, %cr3
    xorl %eax, %eax
    xorl %ebx, %ebx
    xorl %ecx, %ecx
    xorl %edx, %edx
    xorl %esi, %esi
    xorl %edi, %edi
    xorl %ebp, %ebp
    xorl %r8d, %r8d
    xorl %r9d, %r9d
    xorl %r10d, %r10d
    xorl %r11d, %r11d
    xorl %r12d, %r12d
    xorl %r13d, %r13d
    xorl %r14d, %r14d
    xorl %r15d, %r15d
    iretq

.Lresume_console:
    # RAX is the saved kernel RSP returned by the CPL3 handler. Discard
    # all user state, including the CPU return frame. No IRET to CPL0.
    movq %rax, %rsp
    popq %rdx
    movq %rdx, %cr3
    movw $0x10, %ax
    movw %ax, %ds
    movw %ax, %es
    movw %ax, %ss
    xorl %eax, %eax
    movw %ax, %fs
    movw %ax, %gs
    fninit
    fxrstor64 (%rsp)
    addq $512, %rsp
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %rdi
    popq %rsi
    popq %rbp
    popq %rbx
    popfq
    retq
#endif
