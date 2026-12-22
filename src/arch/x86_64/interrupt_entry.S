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
    callq os_interrupt_dispatch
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
