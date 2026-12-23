#include <os/interrupts.h>
#include <os/kvmem.h>
#include <os/log.h>
#include <os/memory.h>
#include <os/scheduler.h>
#include <os/user_space.h>
#include "interrupt_frame.h"

/* Only the built-in, trusted development image, once, on the BSP before
 * storage setup. Never use this as an untrusted process execution API. */
enum { BUDGET = 4, PRIVILEGE_PAGES = 4 };
static bool attempted;
static struct {
    uintptr_t saved, top;
    uint64_t root, start, low, high;
    struct os_early_result_v1 result;
} launch;

extern void os_arch_interrupts_enable_v1(void);
extern void os_x86_early_enter_v1(uintptr_t *saved, uint64_t root, uint64_t rip, uint64_t rsp);

static uint64_t msr(uint32_t id) {
    uint32_t lo, hi;
    __asm__ volatile("rdmsr" : "=a"(lo), "=d"(hi) : "c"(id));
    return ((uint64_t)hi << 32) | lo;
}

/* Do not inherit a firmware fast-call target or non-baseline thread
 * state. No SYSCALL/SYSENTER, LDT, FS/GS bases, FSGSBASE, OSXSAVE, PKU
 * or CET in this particular profile. Do not weaken protections to run it. */
static bool baseline(void) {
    uint32_t leaf = 1, caps;
    uint16_t ldt;
    uint64_t cr4;
    __asm__ volatile("cpuid" : "+a"(leaf), "=d"(caps) :: "rbx", "rcx");
    __asm__ volatile("sldt %0" : "=r"(ldt));
    __asm__ volatile("mov %%cr4, %0" : "=r"(cr4));
    return !(ldt || (cr4 & ((1u << 16) | (1u << 18) | (1u << 22) | (1u << 23))) ||
             (msr(0xc0000080) & 1) || ((caps & (1u << 11)) && msr(0x174)) ||
             msr(0xc0000100) || msr(0xc0000101));
}

struct os_early_result_v1 os_early_run_v1(struct os_user_space_v1 space) {
    struct os_early_result_v1 result = {0};
    if (attempted || !os_scheduler_service_context_v1() || !os_preempt_disable_v1())
        return result;

    /* Validate owner, token, current kernel root, WP/NXE and every mapping.
     * No live borrow or scheduling window between this and the CR3 round trip. */
    const struct os_user_space_info_v1 map = os_user_space_query_v1(space);
    os_interrupts_disable();
    if (map.root && baseline() && os_ticks() <= UINT64_MAX - BUDGET) {
        const uint64_t kernel = os_page_root();
        const struct os_kvmem_v1 stack = os_kstack_alloc_locked_v1(PRIVILEGE_PAGES);
        if (stack.base) {
            attempted = true;
            launch.root = map.root;
            launch.high = map.stack_top;
            launch.low = map.stack_top - (uint64_t)map.stack_pages * OS_PAGE_SIZE;
            launch.top = stack.base + stack.pages * OS_PAGE_SIZE;
            launch.start = os_ticks();
            os_x86_early_gate_v1(launch.top, true);
            os_x86_early_enter_v1(&launch.saved, map.root, map.entry, map.stack_top);
            /* Back on the original console stack with IRQs still masked. */
            os_x86_early_gate_v1(launch.top, false);
            if (os_page_root() != kernel || !launch.result.reason ||
                !os_kstack_free_locked_v1(stack))
                os_panic("early kernel context lost");
            result = launch.result;
            launch.saved = launch.top = 0;
        }
    }
    os_arch_interrupts_enable_v1();
    if (!os_preempt_enable_v1()) os_panic("early preemption guard");
    return result;
}

static bool user_fault(const struct interrupt_frame *f) {
    switch (f->vector) {
    case 0: case 1: case 3: case 4: case 5: case 6:  /* arithmetic, debug, invalid opcode */
    case 11: case 12: case 13:                       /* user segment / protection */
    case 16: case 17: case 19:                       /* x87 / alignment / SIMD */
        return true;
    case 14: return (f->error & 12) == 4; /* user access, no reserved-bit fault */
    default: return false; /* NMI, #DF, #MC etc. stay fatal */
    }
}

/* Interrupt gate, IF clear. A nonzero result abandons this interrupt
 * stack and returns only to the kernel-owned call frame. No user-supplied
 * pointer (including the saved user RSP) is ever dereferenced here. */
uintptr_t os_x86_early_trap_v1(const struct interrupt_frame *f, uint64_t call, uint64_t status) {
    if (!launch.saved || (uintptr_t)f != launch.top - sizeof *f ||
        f->cs != X86_EARLY_CODE || os_page_root() != launch.root)
        os_panic("unexpected early interrupt frame");

    uint32_t reason, value = 0;
    if (f->vector == X86_EARLY_VECTOR) {
        if (call != UINT64_C(0x100000001)) reason = OS_EARLY_UNKNOWN;
        else if (status > UINT8_MAX) reason = OS_EARLY_BAD_STATUS;
        else { reason = OS_EARLY_EXIT; value = (uint32_t)status; }
    } else if (user_fault(f)) {
        reason = OS_EARLY_FAULT;
        value = (uint32_t)f->vector;
    } else {
        /* Acknowledge the real controller first. The scheduler tick hook
         * only accepts a kernel CS, so this cannot park our RSP0 stack. */
        os_interrupt_dispatch(f);
        if (os_ticks() - launch.start >= BUDGET) reason = OS_EARLY_TIMEOUT;
        else if (f->ss != X86_EARLY_DATA || f->rsp < launch.low || f->rsp > launch.high ||
                 f->rip >= (UINT64_C(1) << 47) || (f->rflags & 0x3200) != 0x200)
            reason = OS_EARLY_BAD_FRAME;
        else return 0;
    }
    launch.result = (struct os_early_result_v1){
        reason, value, (uint32_t)(f->cs & 3), (uint32_t)(os_ticks() - launch.start)
    };
    return launch.saved;
}
