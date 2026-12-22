#ifndef OS_SCHED_POLICY_H
#define OS_SCHED_POLICY_H

#include <stdbool.h>
#include <stdint.h>

/* Private C/Rust ABI. Cooperating service threads have priority zero.
 * Policy borrows are bounded by these calls; switches happen in C/ASM. */
struct os_slice_v1 { uint32_t priority, remaining, depth; };
enum { SLICE_TICK, SLICE_HOLD, SLICE_RELEASE, SLICE_RESTART };
enum { SLICE_INVALID, SLICE_CONTINUE, SLICE_DISPATCH };
bool os_slice_init_v1(struct os_slice_v1 *slice, uint32_t priority);
uint32_t os_slice_step_v1(struct os_slice_v1 *slice, uint32_t event);
uint32_t os_sched_pick_v1(uint32_t ready, uint32_t current);

#endif
