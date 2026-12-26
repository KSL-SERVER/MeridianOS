#include <os/interrupts.h>
#include <os/kvmem.h>
#include <os/log.h>
#include <os/memory.h>
#include <os/scheduler.h>
#include "native_gate.h"

/* One short BSP turn. No pointer to a task or its kernel stack survives
 * the return, even for a plain hardware tick. No early software gate. */
uintptr_t os_x86_native_saved_v1, os_x86_native_top_v1, os_x86_native_user_sp_v1;
extern void os_arch_interrupts_enable_v1(void);
extern uint64_t os_arch_user_kernel_root_v1(void);
extern void os_x86_native_syscall_v1(void);
typedef struct os_x86_native_frame_v1 Frame;
extern const Frame *os_x86_native_enter_v1(uint64_t root, Frame *frame);

enum { EFER = 0xc0000080, STAR = 0xc0000081, LSTAR = 0xc0000082, FMASK = 0xc0000084 };
static uint64_t read_msr(uint32_t id) {
    uint32_t lo, hi;
    __asm__ volatile("rdmsr" : "=a"(lo), "=d"(hi) : "c"(id));
    return ((uint64_t)hi << 32) | lo;
}

static void write_msr(uint32_t id, uint64_t value) {
    __asm__ volatile("wrmsr" :: "c"(id), "a"((uint32_t)value),
                     "d"((uint32_t)(value >> 32)) : "memory");
}

/* No inherited fast gate, extended register state, alternate segment
 * bases or compatibility profile. Leave unsupported CPUs untouched. */
static bool available(void) {
    uint32_t leaf = 0x80000000, ext, basic;
    __asm__ volatile("cpuid" : "+a"(leaf) :: "rbx", "rcx", "rdx");
    if (leaf < 0x80000001) return false;
    leaf = 0x80000001;
    __asm__ volatile("cpuid" : "+a"(leaf), "=d"(ext) :: "rbx", "rcx");
    leaf = 1;
    __asm__ volatile("cpuid" : "+a"(leaf), "=d"(basic) :: "rbx", "rcx");
    if (!(ext & (1u << 11)) || !(basic & (1u << 5))) return false;

    uint64_t cr0, cr4;
    uint16_t cs, ss, ds, es, fs, gs;
    __asm__ volatile("mov %%cr0, %0; mov %%cr4, %1" : "=r"(cr0), "=r"(cr4));
    __asm__ volatile("mov %%cs,%0; mov %%ss,%1; mov %%ds,%2; mov %%es,%3; mov %%fs,%4; mov %%gs,%5"
                     : "=r"(cs), "=r"(ss), "=r"(ds), "=r"(es), "=r"(fs), "=r"(gs));
    return cs == 8 && ss == 16 && ds == 16 && es == 16 && !fs && !gs &&
           (cr0 & 0x2e) == 0x22 && (cr4 & 0x600) == 0x600 &&
           !(cr4 & ((1u << 8) | (1u << 16) | (1u << 18) | (1u << 22) | (1u << 23))) &&
           !(read_msr(EFER) & ((1u << 14) | 1)) &&
           (!(basic & (1u << 11)) || !read_msr(0x174)) &&
           !read_msr(0xc0000100) && !read_msr(0xc0000101);
}

static uint32_t exchange(uint64_t kernel, uint64_t root, Frame *state, uintptr_t top) {
    Frame *frame = (Frame *)(top - sizeof *frame);
    *frame = *state;
    const uint64_t efer = read_msr(EFER), star = read_msr(STAR);
    const uint64_t lstar = read_msr(LSTAR), mask = read_msr(FMASK);
    os_x86_native_top_v1 = top;
    /* SCE last on, first off. No compatibility CS in this GDT, no
     * SYSRET and no use of CSTAR. Only supervisor mappings are shared. */
    write_msr(STAR, UINT64_C(8) << 32);
    write_msr(LSTAR, (uintptr_t)os_x86_native_syscall_v1);
    write_msr(FMASK, 0x47700); // AC, NT, IOPL, DF, IF, TF
    bool ready = read_msr(STAR) == (UINT64_C(8) << 32) &&
                 read_msr(LSTAR) == (uintptr_t)os_x86_native_syscall_v1 &&
                 read_msr(FMASK) == 0x47700;
    if (ready) {
        write_msr(EFER, efer | 1);
        ready = read_msr(EFER) == (efer | 1);
    }
    const Frame *actual = ready ? os_x86_native_enter_v1(root, frame) : NULL;
    write_msr(EFER, efer);
    write_msr(FMASK, mask);
    write_msr(LSTAR, lstar);
    write_msr(STAR, star);
    if (!os_x86_native_stack_v1(top, false) || os_arch_user_kernel_root_v1() != kernel ||
        (ready && !os_x86_native_saved_v1) || os_x86_native_top_v1 != top ||
        read_msr(EFER) != efer || read_msr(STAR) != star ||
        read_msr(LSTAR) != lstar || read_msr(FMASK) != mask)
        os_panic("native return ownership");
    os_x86_native_saved_v1 = os_x86_native_top_v1 = os_x86_native_user_sp_v1 = 0;
    if (!ready) return NATIVE_UNAVAILABLE;
    if (actual != frame) {
        if (os_x86_native_debug_frame_v1(actual)) return NATIVE_FAULT;
        os_panic("native fatal trap or lost root");
    }
    *state = *frame;
    const struct interrupt_frame *f = &state->trap;
    if (f->cs != X86_NATIVE_CODE) os_panic("native trap origin");
    if (f->vector == X86_NATIVE_CALL)
        return native_frame_valid(state) && !f->error ? NATIVE_CALL : NATIVE_FAULT;
    switch (f->vector) {
    case 0: case 3: case 4: case 5: case 6: case 11: case 12: case 13:
    case 16: case 17: case 19:
        return NATIVE_FAULT;
    case 14:
        if ((f->error & 12) == 4) return NATIVE_FAULT;
        break;
    }
    /* Acknowledge before dropping the guard, even for a frame we
     * cannot resume. Other hardware/system exceptions remain fatal. */
    bool confirmed;
    const bool timer = os_x86_native_irq_v1(f, &confirmed);
    if (!native_irq_resume(state, confirmed)) return NATIVE_FAULT;
    return timer ? NATIVE_TIMER : NATIVE_INTERRUPT;
}

/* Only the manager calls this, under exactly one preemption guard and
 * after checking the current task, generation, RX and stack mappings.
 * The frame is private supervisor storage; never dereference its user words. */
uint32_t os_x86_native_turn_v1(uint64_t root, Frame *state) {
    if (!os_thread_can_park_v1() || !root || root % OS_PAGE_SIZE || !native_frame_valid(state))
        return NATIVE_UNAVAILABLE;
    os_interrupts_disable();
    const uint64_t kernel = os_arch_user_kernel_root_v1();
    uint32_t result = NATIVE_UNAVAILABLE;
    if (kernel && root != kernel && !os_x86_native_saved_v1 && !os_x86_native_top_v1 &&
        !os_x86_native_user_sp_v1 && available()) {
        const struct os_kvmem_v1 stack = os_kstack_alloc_locked_v1(4);
        if (stack.base) {
            const uintptr_t top = stack.base + stack.pages * OS_PAGE_SIZE;
            if (os_x86_native_stack_v1(top, true))
                result = exchange(kernel, root, state, top);
            if (!os_kstack_free_locked_v1(stack)) os_panic("native privilege stack lost");
        }
    }
    os_arch_interrupts_enable_v1();
    return result;
}
