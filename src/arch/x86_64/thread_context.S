    .text
    # Ordinary MS x64 call boundary: RSP=8 mod 16 after RET address
    # and eight saved GPRs. Pad by 8 for the aligned 512-byte FP image.
    # IF stays clear across the stack/owner transfer.
    # No global scratch buffer: the frame belongs to this kernel stack.
    .set fx_space, 512 + 8
    .set frame_size, fx_space + 8 * 8 + 8
    .globl os_arch_context_switch
os_arch_context_switch:
    pushq %rbx
    pushq %rbp
    pushq %rsi
    pushq %rdi
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    subq $fx_space, %rsp
    fxsave64 (%rsp)
    movq %rsp, (%rcx)
    movq %rdx, %rsp
    # Some CPUs restore x87 last-op pointers only on pending exceptions;
    # clear them first rather than expose the previous thread's pointers.
    fninit
    fxrstor64 (%rsp)
    addq $fx_space, %rsp
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %rdi
    popq %rsi
    popq %rbp
    popq %rbx
    retq

    # Synthesize exactly the restore half of the switch, including its RET.
    .globl os_arch_context_init
os_arch_context_init:
    andq $-16, %rcx
    leaq .Lstart(%rip), %rax
    movq %rax, -8(%rcx)
    leaq -frame_size(%rcx), %r8
    pushq %rsi
    pushq %rdi
    movq %r8, %rdi
    leaq os_x86_clean_fx_v1(%rip), %rsi
    movl $64, %ecx
    rep movsq
    xorl %eax, %eax
    movl $9, %ecx   # alignment pad + eight GPRs, excluding RET
    rep stosq
    popq %rdi
    popq %rsi
    movq %r8, %rax
    retq

.Lstart:
    # RET leaves RSP 16-byte aligned; reserve the required shadow space.
    subq $32, %rsp
    callq os_thread_start
    ud2

    # Close the race between checking the sleepers and halting. IRQ0 is
    # the only producer of timer wakeups. STI delays interrupts through HLT.
    .globl os_arch_idle_if_unchanged
os_arch_idle_if_unchanged:
    subq $40, %rsp
    movq %rcx, 32(%rsp)
    cli
    callq os_ticks
    cmpq %rax, 32(%rsp)
    jne .Lchanged
    sti
    hlt
    cli
.Lchanged:
    addq $40, %rsp
    retq

    # Only ordinary callers and first entry enable IF. An interrupted owner
    # stays masked until its own IRET restores flags, GPRs and full FP state.
    .globl os_arch_interrupts_enable_v1
os_arch_interrupts_enable_v1:
    sti
    retq

    .globl os_arch_interrupts_enabled
os_arch_interrupts_enabled:
    pushfq
    popq %rax
    testq $0x200, %rax
    setne %al
    retq
