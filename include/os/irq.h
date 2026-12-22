#ifndef OS_IRQ_H
#define OS_IRQ_H

#include <stdbool.h>
#include <stdint.h>

/* Kernel-internal v1, trusted built-ins on a single CPU. A line is a HAL
 * resource ID, not an IDT vector. v1 supports 16 lines with up to 4 owners
 * each; the controller may reserve lines (e.g. the 8259 cascade). */
enum { OS_IRQ_LINES_V1 = 16, OS_IRQ_OWNERS_V1 = 4 };
enum { OS_IRQ_SHARED = 1u };
enum { OS_IRQ_NOT_MINE, OS_IRQ_HANDLED, OS_IRQ_DEFER };
typedef uint64_t os_irq_token_v1;
typedef uint32_t (*os_irq_handler_v1)(void *owner, uint32_t line);
typedef void (*os_irq_work_v1)(void *owner, uint32_t line);

/* Prepare owner state before claiming. The first successful claim unmasks
 * the line. The same non-null owner may not register twice on one line.
 * Exclusive unless ALL owners request SHARED. Zero means failure.
 *
 * Each top half runs with local interrupts off and must check/ack its own
 * device, returning NOT_MINE for another source. It may request DEFER only
 * if it supplied a worker. No blocking, enabling IRQs or registration here.
 * The worker runs with IRQs enabled in the cooperative service loop, not on
 * a private thread. Requests coalesce: drain device state, don't count calls.
 * Work must be bounded and must not block the service loop. Top halves may
 * interrupt work; the owner must synchronize its device state accordingly. */
os_irq_token_v1 os_irq_claim_v1(uint32_t line, uint32_t flags, void *owner,
                                os_irq_handler_v1 handler, os_irq_work_v1 work);

/* Boot or thread context. Stop the device's IRQ source first. Keep owner,
 * handlers and code alive until release succeeds. A mismatched or stale
 * token, queued work, or a running callback prevents release. The last
 * successful release masks the line without disabling other sources. */
bool os_irq_release_v1(uint32_t line, void *owner, os_irq_token_v1 token);

struct os_irq_info_v1 {
    uint32_t vector, owners, flags, pending;
    uint64_t delivered, unclaimed; /* saturating totals for the line */
};
/* Write an aligned kernel-owned destination on success only. */
bool os_irq_query_v1(uint32_t line, struct os_irq_info_v1 *out);

/* Cooperative service loop: run at most one pending worker, round-robin. */
bool os_irq_poll_v1(void);

/* HAL boundary. Dispatch between spurious filtering and EOI, IRQs off.
 * False means no handler recognized the source. Controller hooks do not
 * reenter the registry or enable local interrupts. Unsupported lines map
 * to UINT32_MAX. lock returns the incoming interrupt-enable flag. */
bool os_irq_dispatch_v1(uint32_t line);
uint32_t os_arch_irq_vector_v1(uint32_t line);
void os_arch_irq_set_enabled_v1(uint32_t line, bool enabled);
bool os_arch_irq_lock_v1(void);
void os_arch_interrupts_enable_v1(void);
#endif
