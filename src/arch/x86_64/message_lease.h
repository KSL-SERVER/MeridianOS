#ifndef OS_X86_MESSAGE_LEASE_H
#define OS_X86_MESSAGE_LEASE_H

#include <os/irq.h>

/* The HAL pool excludes local IRR/ISR, not software owners. A set bit
 * here does not authorize a claim; only inspect our existing vector. */
static inline bool message_vector_idle(uint32_t vector) {
    uint32_t base;
    const uint32_t free = os_arch_irq_pool_v1(OS_IRQ_MESSAGE_V1, &base);
    return free && vector - base < 32 && (free & (1u << (vector - base)));
}

/* Only for the two static QEMU profiles, source verified off and IF=0.
 * The owner must not have programmed the device yet. A failed preflight
 * clears the token only after the registry confirms an idle retirement.
 * Otherwise the caller keeps its static owner and refuses future requests. */
static inline bool message_begin(void *owner, os_irq_handler_v1 handler,
                                 os_irq_token_v1 *lease, struct os_irq_info_v1 *before) {
    if (*lease) return false;
    *lease = os_irq_claim_message_v1(owner, handler);
    if (!*lease) return false;
    if (os_irq_query_v1(OS_IRQ_MESSAGE_V1, before) &&
        before->owners == 1 && !before->flags && !before->pending &&
        before->delivered != UINT64_MAX && message_vector_idle(before->vector))
        return true;
    if (os_irq_release_v1(OS_IRQ_MESSAGE_V1, owner, *lease)) *lease = 0;
    return false;
}

#endif
