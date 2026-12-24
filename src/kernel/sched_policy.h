#ifndef OS_SCHED_POLICY_H
#define OS_SCHED_POLICY_H

#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <os/scheduler.h>

/* Private C/Rust ABI. Cooperating service threads have priority zero.
 * Policy borrows are bounded by these calls; switches happen in C/ASM. */
struct os_slice_v1 { uint32_t priority, remaining, depth; };
enum { SLICE_TICK, SLICE_HOLD, SLICE_RELEASE, SLICE_RESTART };
enum { SLICE_INVALID, SLICE_CONTINUE, SLICE_DISPATCH, SLICE_CHECK_MUTEX };
bool os_slice_init_v1(struct os_slice_v1 *slice, uint32_t priority);
uint32_t os_slice_step_v1(struct os_slice_v1 *slice, uint32_t event);
/* Keep the base record separate: only BSP turns may borrow mutex weight.
 * CHECK_MUTEX requests a live direct donor with base weight > charged. */
uint32_t os_slice_turn_v1(struct os_slice_v1 *slice, uint32_t event, uint8_t *charged);
uint32_t os_sched_pick_v1(uint32_t ready, uint32_t current);
enum { JOIN_LIVE, JOIN_DEPARTING, JOIN_ALREADY_EXITED };
enum { JOIN_WAIT, JOIN_EXPIRE, JOIN_CLAIM };
uint32_t os_join_step_v1(uint64_t deadline, uint64_t now, uint32_t event);

#if OS_SCHED_TTY_BUDGET
/* Only run_terminals issues a ticket, after polling every client. */
void os_scheduler_note_poll_v1(bool worked);
struct os_poll_turn_v1 { uint64_t start; uint32_t budget, resume; };
void os_poll_arm_v1(struct os_poll_turn_v1 *turn, uint64_t samples, bool worked);
uint32_t os_poll_choose_v1(struct os_poll_turn_v1 *turn, uint64_t samples,
                           uint32_t old, uint32_t next, bool eligible);
#endif

/* Private to sync.rs. Only ordinary mutex acquisition and mandatory
 * relock identify their wait as eligible to lend a CPU turn. */
enum os_park_result_v1 os_thread_sync_park_v1(const void *queue, uint64_t deadline,
                                             bool mutex_wait);
/* Only the guarded caller or a successful handoff
 * recipient has a writable ledger. Do not borrow across park or unguard. */
uintptr_t *os_thread_mutex_slots_v1(uint64_t id, const void *handoff, size_t capacity);
_Noreturn void os_thread_mutex_fault_v1(void);
/* Private to sync.rs, one BSP guard. Follow one ordinary mutex identity,
 * never an object pointer. Return the caller at closure, a parked owner's
 * ID plus its wait key and deadline, or zero for no usable edge. */
uint64_t os_thread_mutex_edge_v1(uintptr_t *key, uint64_t *deadline);
bool os_thread_repair_cooperative_v1(void);
/* Private terminal-worker path with IRQs masked, after all fatal checks and
 * before publishing exit. No call into caller-owned storage or code. */
bool os_thread_repair_wake_locked_v1(uint64_t id, const void *queue);
void os_repair_mutex_depart_locked_v1(uint64_t id);

#endif
