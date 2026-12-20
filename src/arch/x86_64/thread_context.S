    .text
    # A voluntary switch at an ordinary MS x64 call boundary. The kernel
    # uses no FP/SIMD or red zone. IRQs never switch threads or inspect the
    # run queue, so they may interrupt this sequence on either valid stack.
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
    movq %rsp, (%rcx)
    movq %rdx, %rsp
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
    leaq -72(%rcx), %rax
    movl $8, %edx
.Lclear:
    movq $0, -8(%rax,%rdx,8)
    decl %edx
    jne .Lclear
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
    addq $40, %rsp
    retq
.Lchanged:
    sti
    addq $40, %rsp
    retq

    # All switches preserve IF=1 by contract; interrupt gates clear it.
    .globl os_arch_interrupts_enabled
os_arch_interrupts_enabled:
    pushfq
    popq %rax
    testq $0x200, %rax
    setne %al
    retq
