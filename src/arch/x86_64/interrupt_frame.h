#ifndef OS_X86_INTERRUPT_FRAME_H
#define OS_X86_INTERRUPT_FRAME_H

#define X86_EARLY_DATA 0x2b
#define X86_EARLY_CODE 0x33
#define X86_EARLY_VECTOR 0x81

#ifndef __ASSEMBLER__
#include <stdbool.h>
#include <stdint.h>

/* interrupt_entry.S normalizes the error slot, including for IRQs. */
struct interrupt_frame {
    uint64_t vector, error, rip, cs, rflags, rsp, ss;
};
void os_interrupt_dispatch(const struct interrupt_frame *frame);

#if OS_EARLY_RUN
void os_x86_early_gate_v1(uintptr_t top, bool arm);
uintptr_t os_x86_early_trap_v1(const struct interrupt_frame *frame,
                               uint64_t call, uint64_t status);
#endif
#endif
#endif
