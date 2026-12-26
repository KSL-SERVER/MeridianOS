#ifndef MERIDIAN_X86_NATIVE_CONTEXT_H
#define MERIDIAN_X86_NATIVE_CONTEXT_H

#include <stddef.h>
#include <stdint.h>

/* NATIVE_CONTEXT=1. Kernel-only snapshot of initial user values, never
 * a restore source, activation token, syscall frame or user pointer. */
struct os_x86_native_initial_v1 {
    uint64_t rip, rsp, rflags, rdi;
    uint64_t rax, rbx, rcx, rdx, rbp, rsi;
    uint64_t r8, r9, r10, r11, r12, r13, r14, r15;
    _Alignas(16) uint32_t fx[128];
};
_Static_assert(sizeof(struct os_x86_native_initial_v1) == 656 &&
               offsetof(struct os_x86_native_initial_v1, fx) == 144, "native v1 initial values");
/* Current prepared kernel continuation only. All zero on failure. */
struct os_x86_native_initial_v1 os_x86_native_initial_v1(void);

#endif
