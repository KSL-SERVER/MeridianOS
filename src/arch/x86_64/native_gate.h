#ifndef MERIDIAN_X86_NATIVE_GATE_H
#define MERIDIAN_X86_NATIVE_GATE_H

#define X86_NATIVE_DATA 0x2b
#define X86_NATIVE_CODE 0x33
#define X86_NATIVE_CALL 256 /* internal provenance, never an IDT vector */

#ifndef __ASSEMBLER__
#include "interrupt_frame.h"
#include <stddef.h>

enum { NATIVE_UNAVAILABLE, NATIVE_INTERRUPT, NATIVE_CALL, NATIVE_FAULT, NATIVE_TIMER };
struct os_x86_native_frame_v1 {
    _Alignas(16) uint32_t fx[128];
    uint64_t r15, r14, r13, r12, r11, r10, r9, r8;
    uint64_t rdi, rsi, rbp, rbx, rdx, rcx, rax;
    struct interrupt_frame trap;
};
_Static_assert(sizeof(struct os_x86_native_frame_v1) == 688 &&
               _Alignof(struct os_x86_native_frame_v1) == 16 &&
               offsetof(struct os_x86_native_frame_v1, r15) == 512 &&
               offsetof(struct os_x86_native_frame_v1, r10) == 552 &&
               offsetof(struct os_x86_native_frame_v1, rdi) == 576 &&
               offsetof(struct os_x86_native_frame_v1, rdx) == 608 &&
               offsetof(struct os_x86_native_frame_v1, rax) == 624 &&
               offsetof(struct os_x86_native_frame_v1, trap) == 632 &&
               offsetof(struct os_x86_native_frame_v1, trap.rip) == 648 &&
               offsetof(struct os_x86_native_frame_v1, trap.rsp) == 672, "native frame v1");

/* The manager separately verifies every mapping, RX return page, stack
 * bounds and owning task. Only clean or hardware-saved images are inputs.
 * Reject TF, IOPL, NT, RF, VM, AC and unsupported flag combinations.
 * The baseline program needs neither DAZ nor extended floating state. */
static inline bool native_frame_valid(const struct os_x86_native_frame_v1 *f) {
    return f->trap.cs == X86_NATIVE_CODE && f->trap.ss == X86_NATIVE_DATA &&
           (f->trap.rflags & ~UINT64_C(0xcd5)) == 0x202 &&
           !(f->fx[6] & ~UINT32_C(0xffbf));
}

/* RF can be transient metadata in an external interrupt's hardware
 * save image. Only a controller-confirmed delivery handled by its owner
 * may discard this marker. Never restore RF or extend the return mask.
 * Initial, syscall, exception and unconfirmed frames stay strict. */
static inline bool native_irq_resume(struct os_x86_native_frame_v1 *f, bool confirmed) {
    if (confirmed && f->trap.vector >= 32 && f->trap.vector < X86_NATIVE_CALL && !f->trap.error)
        f->trap.rflags &= ~(UINT64_C(1) << 16);
    return native_frame_valid(f);
}

bool os_x86_native_irq_v1(const struct interrupt_frame *frame, bool *confirmed);
bool os_x86_native_stack_v1(uintptr_t top, bool attach);
bool os_x86_native_debug_frame_v1(const struct os_x86_native_frame_v1 *frame);
#endif
#endif
