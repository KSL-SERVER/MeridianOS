#include "native_gate.h"

    .text
    # MS x64, IF clear. RCX = manager-owned root. RDX = bottom of
    # the private frame at the top of the guarded privilege stack.
    # Keep the suspended kernel frame entirely on its worker stack.
    .globl os_x86_native_enter_v1
os_x86_native_enter_v1:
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
    pushq %rcx
    movq %rsp, os_x86_native_saved_v1(%rip)

    movw $X86_NATIVE_DATA, %ax
    movw %ax, %ds
    movw %ax, %es
    movq %rcx, %cr3
    movq %rdx, %rsp
    fninit
    fxrstor64 (%rsp)
    addq $512, %rsp
    popq %r15
    popq %r14
    popq %r13
    popq %r12
    popq %r11
    popq %r10
    popq %r9
    popq %r8
    popq %rdi
    popq %rsi
    popq %rbp
    popq %rbx
    popq %rdx
    popq %rcx
    popq %rax
    addq $16, %rsp
    iretq

    # SYSCALL does not load RSP0. FMASK already cleared IF, TF, DF,
    # NT and AC; #DB, NMI, #DF and #MC have independent IST stacks.
    # No implicit stack access, user memory or segment-relative data
    # before the RIP-relative pivot. This gate is BSP-only.
    .globl os_x86_native_syscall_v1
os_x86_native_syscall_v1:
    movq %rsp, os_x86_native_user_sp_v1(%rip)
    movq os_x86_native_top_v1(%rip), %rsp
    pushq $X86_NATIVE_DATA
    pushq os_x86_native_user_sp_v1(%rip)
    pushq %r11
    pushq $X86_NATIVE_CODE
    pushq %rcx
    pushq $0
    pushq $X86_NATIVE_CALL

    # Interrupts already have vector/error and a CPU return frame.
    # No C, scheduler hook, kernel object borrow or device service on
    # this stack. Record the unmodified GPRs and exact FP state first.
    .globl os_x86_native_interrupt_v1
os_x86_native_interrupt_v1:
    pushq %rax
    pushq %rcx
    pushq %rdx
    pushq %rbx
    pushq %rbp
    pushq %rsi
    pushq %rdi
    pushq %r8
    pushq %r9
    pushq %r10
    pushq %r11
    pushq %r12
    pushq %r13
    pushq %r14
    pushq %r15
    subq $512, %rsp
    fxsave64 (%rsp)
    movq %rsp, %rax
    movq %cr3, %rdx
    movq os_x86_native_saved_v1(%rip), %rsp
    popq %rcx
    cmpq %rdx, %rcx
    je .Lowned
    xorl %eax, %eax
.Lowned:
    popq %rcx
    movq %rcx, %cr3
    movw $0x10, %cx
    movw %cx, %ds
    movw %cx, %es
    movw %cx, %ss
    xorw %cx, %cx
    movw %cx, %fs
    movw %cx, %gs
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
