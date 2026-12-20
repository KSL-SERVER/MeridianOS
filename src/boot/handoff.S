// x86-64 Microsoft calling convention: RCX = boot info, RDX = stack top.
// The new stack is part of the reserved PE image, not firmware stack space.
.text
.globl os_boot_handoff
os_boot_handoff:
    cli
    cld
    movq %rdx, %rsp
    andq $-16, %rsp
    subq $32, %rsp
    xorq %rbp, %rbp
    callq os_kernel_main
    ud2
