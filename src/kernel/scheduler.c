#include <stddef.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/kvmem.h>
#include <os/memory.h>
#include <os/scheduler.h>
#include <os/sync.h>
#include "sched_policy.h"
#include "slab.h"
#if OS_PROCESS_TASKS
#include "process.h"
#endif
#if OS_NATIVE_CONTEXT
#include <os/user_space.h>
_Static_assert(sizeof(struct os_user_space_v1) == 16 &&
               offsetof(struct os_user_space_v1, token) == 8, "native identity v1");
/* HAL attestation only: zero if the protected kernel root is not current. */
extern uint64_t os_arch_user_kernel_root_v1(void);
#endif

/* Only the HAL knows the saved register layout and how to wait atomically. */
extern void *os_arch_context_init(void *stack_end);
extern void os_arch_context_switch(void **old_context, void *new_context);
extern void os_arch_idle_if_unchanged(uint64_t observed_tick);
extern bool os_arch_interrupts_enabled(void);
extern void os_arch_interrupts_enable_v1(void);

enum { CONSOLE, IDLE, FIRST_WORKER, GROUP_SLOTS = 32,
       SLOTS = OS_WORKER_MAX_V1 + FIRST_WORKER, GROUPS = SLOTS / GROUP_SLOTS };
enum state { READY, RUNNING, SLEEPING, JOINING, EXITED, PARKED };
_Static_assert(GROUPS * GROUP_SLOTS == SLOTS, "v1 runnable bitmap coverage");

struct thread {
    os_thread_id id;
    unsigned slot;
    struct os_kvmem_v1 stack;
    char name[24];
    enum state state;
    void *context;
    os_thread_entry entry;
    void *argument;
#if OS_NATIVE_CONTEXT
    struct os_user_space_v1 native; /* identity only; no page-table address */
#endif
#if OS_NATIVE_GATE
    uint64_t native_switches;
    bool native_expired; /* this guard's slice ended on a confirmed user tick */
#endif
    struct thread *waiter;
    union {
        const void *queue;      /* PARKED, and during a queue handoff */
        struct thread *joining; /* JOINING only, never after a timeout */
#if OS_PROCESS_TASKS
        struct thread *departed_next; /* EXITED only, no more queue/wait edges */
#endif
    };
    enum os_park_result_v1 result;
    uint64_t deadline, dispatches;
    struct os_slice_v1 slice;
    uint8_t charged;  /* elapsed PIT samples this turn, including borrowed ticks */
    bool mutex_wait;  /* meaningful only when PARKED */
    uint64_t cpu_ticks, preemptions;
    uintptr_t mutexes[OS_MUTEX_HELD_V1];
};

/* Workers own stable heap records and independently mapped stacks until
 * join. The first index group serves the permanent console/idle slots.
 * Additional groups are private until a worker and its stack are ready.
 * The IRQ-side dispatcher only scans already published groups. */
struct thread_group {
    struct thread *slots[GROUP_SLOTS];
    uint32_t occupied;
};
static const uint64_t sentinel = UINT64_C(0x4d4552494449414e);
static struct thread systems[FIRST_WORKER];
static struct thread_group initial_group;
static struct thread_group *groups[GROUPS] = { &initial_group };
static struct thread *current;
static os_thread_id next_id = 1;
static uint64_t reclaimed;
static uint64_t sampled_ticks;
static unsigned worker_stack_pages;

#if OS_WORKER_EVENTS
/* Exactly one explicit watch. No own reference to the thread/stack and no
 * calls into events from scheduler code. This mailbox is BSP-only. */
static os_thread_id notice_thread;
static bool notice_ready;
#endif

os_thread_id os_thread_current_v1(void) {
    return current && os_arch_interrupts_enabled() ? current->id : 0;
}

bool os_scheduler_service_context_v1(void) {
    return os_thread_current_v1() && current == &systems[CONSOLE] && !current->slice.depth;
}

static void require_thread(void) {
    if (!os_thread_current_v1())
        os_panic("scheduler requires an interruptible thread");
}

static void require_switchable(void) {
    require_thread();
    if (current->slice.depth) os_panic("blocking with preemption disabled");
}

static void check_stack(const struct thread *t) {
    if (t->slot != CONSOLE && *(const uint64_t *)t->stack.base != sentinel)
        os_panic("kernel thread stack sentinel damaged");
}

#if OS_NATIVE_CONTEXT
static bool on_stack(const struct thread *t, uintptr_t address) {
    return address >= t->stack.base && address - t->stack.base < t->stack.pages * OS_PAGE_SIZE;
}
#endif

static struct thread *thread_at(unsigned slot) {
    if (slot >= SLOTS) return NULL;
    const struct thread_group *g = groups[slot / GROUP_SLOTS];
    return g ? g->slots[slot % GROUP_SLOTS] : NULL;
}

/* Both installed and Live PEs contain this bounded scan. Share one copy
 * across join, synchronization and the read-only query paths. */
__attribute__((noinline)) static struct thread *lookup(os_thread_id id) {
    if (!id) return NULL;
    for (unsigned i = 0; i < SLOTS; ++i) {
        struct thread *t = thread_at(i);
        if (t && t->id == id) return t;
    }
    return NULL;
}

_Noreturn void os_thread_mutex_fault_v1(void) {
    os_panic("inconsistent thread mutex ownership");
}

uintptr_t *os_thread_mutex_slots_v1(uint64_t id, const void *handoff, size_t capacity) {
    /* The caller's guard prevents dispatch and reclamation on the BSP.
     * IRQs neither manipulate mutexes nor run other threads under it. */
    if (!os_thread_current_v1() || !current->slice.depth || capacity != OS_MUTEX_HELD_V1)
        os_thread_mutex_fault_v1();
    if (!handoff) {
        if (id != current->id) os_thread_mutex_fault_v1();
        return current->mutexes;
    }
    struct thread *t = lookup(id);
    if (!t || t->state != READY || t->queue != handoff || t->result != OS_PARK_WAKE)
        os_thread_mutex_fault_v1();
    return t->mutexes;
}

/* The BSP guard pins all thread records and ordinary lock ledgers. IRQs
 * stay enabled: ticks can expire an edge but cannot switch this thread.
 * Never follow an address recorded by a lock owner or a parked waiter. */
_Static_assert(SLOTS <= 128, "sync.rs mutex chain bound");
__attribute__((cold))
uint64_t os_thread_mutex_edge_v1(uintptr_t *key, uint64_t *deadline) {
    if (!os_thread_can_park_v1() || !key || !deadline || !*key) return 0;
    const struct thread *owner = NULL;
    for (unsigned i = 0; i < SLOTS; ++i) {
        const struct thread *t = thread_at(i);
        if (!t) continue;
        for (unsigned j = 0; j < OS_MUTEX_HELD_V1; ++j) {
            if (t->mutexes[j] != *key) continue;
            if (owner) return 0; /* Ambiguous ownership proves nothing. */
            owner = t;
        }
    }
    if (!owner || owner == current) return owner ? owner->id : 0;
    if (owner->state != PARKED || !owner->mutex_wait || !owner->queue) return 0;
    *key = (uintptr_t)owner->queue;
    *deadline = owner->deadline;
    return owner->id;
}

static void require_no_mutexes(const struct thread *t) {
    unsigned held = 0;
    for (unsigned i = 0; i < OS_MUTEX_HELD_V1; ++i)
        if (t->mutexes[i]) ++held;
    if (held) {
        /* Never dereference a key: an entry function may already have
         * returned, ending the lifetime of its local storage. */
        os_log_emergency();
        os_log("\nSCHED thread="); os_log_uint(t->id);
        os_log(" held_mutexes="); os_log_uint(held);
        os_panic("kernel thread exit with held mutex");
    }
}

/* IRQs masked. The caller owns the record, and any stack acquired here,
 * until publication. Preparation never consumes a thread ID or a slot. */
__attribute__((cold))
static bool prepare(struct thread *t, unsigned slot, const char *name, os_thread_entry entry,
                    void *arg, uint32_t priority, uint32_t stack_pages) {
    *t = (struct thread){.slot = slot, .state = READY, .entry = entry, .argument = arg};
    if (slot != CONSOLE) {
        t->stack = os_kstack_alloc_locked_v1(stack_pages);
        if (!t->stack.base) return false;
        *(uint64_t *)t->stack.base = sentinel;
        t->context = os_arch_context_init((void *)(t->stack.base + t->stack.pages * OS_PAGE_SIZE));
    }
    if (!os_slice_init_v1(&t->slice, priority)) os_panic("invalid scheduler priority");
    for (size_t i = 0; i + 1 < sizeof t->name && name[i]; ++i)
        t->name[i] = name[i];
    return true;
}

/* No callbacks, allocation or fallible steps in the commit. */
__attribute__((noinline))
static os_thread_id publish(struct thread_group *g, struct thread *t) {
    const unsigned index = t->slot % GROUP_SLOTS;
#if OS_INSTALLED_FIRST
    // Only the private, still-invisible init reservation already has an ID.
    if (!t->id)
#endif
        t->id = next_id++;
    g->slots[index] = t;
    g->occupied |= UINT32_C(1) << index;
    if (t->slot >= FIRST_WORKER) worker_stack_pages += (unsigned)t->stack.pages;
    groups[t->slot / GROUP_SLOTS] = g;
    return t->id;
}

/* Only private or already detached worker resources, in reverse order.
 * Neither boot record nor any still-published group may be passed here. */
__attribute__((cold))
static void discard_locked(struct thread *t, struct thread_group *empty) {
    if (t && ((t->stack.base && !os_kstack_free_locked_v1(t->stack)) ||
              !os_slab_free_locked_v1(t)))
        os_panic("invalid thread resource ownership");
    if (empty && !os_slab_free_locked_v1(empty))
        os_panic("invalid thread group release");
}

static bool expire_locked(struct thread *t, uint64_t now) {
    if (t->deadline == UINT64_MAX || now < t->deadline) return false;
    t->state = READY;
    t->result = OS_PARK_TIMEOUT;
    return true;
}

/* Only touch a live JOINING edge with IRQs masked. Successful departure
 * keeps target->waiter as an exclusive claim until the joiner runs again;
 * expiry unlinks both directions before anyone can reuse the target slot. */
__attribute__((noinline))
static void resolve_join_locked(struct thread *waiter, uint64_t now, uint32_t event) {
    const uint32_t action = os_join_step_v1(waiter->deadline, now, event);
    if (action == JOIN_WAIT) return;
    if (action == JOIN_EXPIRE) waiter->joining->waiter = NULL;
    waiter->joining = NULL;
    waiter->result = action == JOIN_EXPIRE ? OS_PARK_TIMEOUT : OS_PARK_WAKE;
    waiter->state = READY;
}

/* A cooperative thread can observe expiry before the next dispatch.
 * Do not count a dead edge as contention or as part of a join cycle. */
static struct thread *joiner_locked(struct thread *target, uint64_t now) {
    if (target->waiter && target->state != EXITED)
        resolve_join_locked(target->waiter, now, JOIN_LIVE);
    return target->waiter;
}

#if OS_SCHED_TTY_BUDGET
_Static_assert(CONSOLE == 0, "poll policy slot zero");
static struct os_poll_turn_v1 poll_turn;

/* Count only acknowledged worker samples, including already joined workers.
 * Reuse the existing saturated totals; no additional tick or device hooks. */
static uint64_t worker_samples_locked(void) {
    return sampled_ticks - systems[IDLE].cpu_ticks - systems[CONSOLE].cpu_ticks;
}

void os_scheduler_note_poll_v1(bool worked) {
    if (!os_scheduler_service_context_v1()) return;
    os_interrupts_disable();
    os_poll_arm_v1(&poll_turn, worker_samples_locked(), worked);
    os_arch_interrupts_enable_v1();
}
#endif

/* Same ascending, wrap-once policy. The original first-group selector
 * still finds the first bit in each nonempty portion of the ring. */
static unsigned pick_ready(const uint32_t ready[GROUPS], unsigned current_slot) {
    const unsigned group = current_slot / GROUP_SLOTS;
    const unsigned pos = current_slot % GROUP_SLOTS;
    const uint32_t later = ready[group] & ~(UINT32_MAX >> (GROUP_SLOTS - 1 - pos));
    if (later) return group * GROUP_SLOTS + os_sched_pick_v1(later, GROUP_SLOTS - 1);
    for (unsigned step = 1; step <= GROUPS; ++step) {
        const unsigned next = (group + step) % GROUPS;
        if (ready[next])
            return next * GROUP_SLOTS + os_sched_pick_v1(ready[next], GROUP_SLOTS - 1);
    }
    return SLOTS;
}

/* BSP: mask interrupts before mutating any scheduler state. In particular,
 * publishing current and switching stacks must be a single IRQ-atomic step.
 * On return each caller inherits its own suspended stack, still masked. */
static void dispatch_locked(enum state leaving, bool preempt) {
    struct thread *old = current;
    check_stack(old);
    old->state = leaving;
    uint64_t now = os_ticks();
    uint32_t ready[GROUPS] = {0};
    for (unsigned group = 0; group < GROUPS; ++group) {
        const struct thread_group *g = groups[group];
        if (!g) continue;
        for (uint32_t live = g->occupied; live; live &= live - 1) {
            const unsigned i = (unsigned)__builtin_ctz(live);
            struct thread *t = g->slots[i];
            if (t->state == SLEEPING && now >= t->deadline) t->state = READY;
            if (t->state == PARKED) expire_locked(t, now);
            if (t->state == JOINING && t->deadline != UINT64_MAX)
                resolve_join_locked(t, now, JOIN_LIVE);
            if (t->slot != IDLE && t->state == READY) ready[group] |= UINT32_C(1) << i;
        }
    }
#if OS_SCHED_TTY_BUDGET
    /* Only a completed turn or voluntary yield can admit an extra poll.
     * Even when the console blocks, resume the same worker rotation. */
    const unsigned cursor = old->slot == CONSOLE ? poll_turn.resume : old->slot;
    const unsigned natural = pick_ready(ready, cursor);
    const bool eligible = leaving == READY && old->slot >= FIRST_WORKER &&
                          (ready[0] & 1u) && natural < SLOTS;
    const unsigned slot = os_poll_choose_v1(&poll_turn, worker_samples_locked(),
                                            old->slot, natural, eligible);
#else
    const unsigned slot = pick_ready(ready, old->slot);
#endif
    struct thread *next = slot < SLOTS ? thread_at(slot) : &systems[IDLE];
#if OS_INSTALLED_MOUNT_TRACE
    extern void os_installed_mount_park_v1(uint64_t now, bool console);
    if (leaving == PARKED) os_installed_mount_park_v1(now, next == &systems[CONSOLE]);
#endif
    next->state = RUNNING;
    os_slice_turn_v1(&next->slice, SLICE_RESTART, &next->charged);
    if (next == old) {
        if (next == &systems[IDLE]) os_arch_idle_if_unchanged(now);
        return;
    }
    check_stack(next);
#if OS_NATIVE_CONTEXT
    /* A native lease can move between stacks only after returning to
     * the protected kernel root and worker stack. Never run an IRQ
     * through the Rust slot store or pass a user root to the next task. */
    if ((old->native.token && !on_stack(old, (uintptr_t)&old)) ||
        ((old->native.token || next->native.token) && !os_arch_user_kernel_root_v1()))
        os_panic("native handoff outside kernel context");
#endif
#if OS_NATIVE_GATE
    if (preempt && old->native_expired && old->native_switches != UINT64_MAX)
        ++old->native_switches; // next != old, not merely a scheduler visit
#endif
    if (preempt) ++old->preemptions;
    ++next->dispatches;
    current = next;
    os_arch_context_switch(&old->context, next->context);
#if OS_NATIVE_CONTEXT
    /* A resumed call is back on its own suspended stack. First entry
     * instead checks the running binding before invoking a continuation. */
    if (current->native.token && (current != old || !on_stack(current, (uintptr_t)&old)))
        os_panic("native stack handoff lost");
#endif
}

/* IRQs masked, base slice spent, no outer guard or borrowed ledger.
 * Match identities only: never dereference a lock or retain a donor.
 * Even a still-PARKED waiter stops lending at its absolute deadline. */
static bool mutex_budget_locked(void) {
    unsigned first = 0;
    while (first < OS_MUTEX_HELD_V1 && !current->mutexes[first]) ++first;
    if (first == OS_MUTEX_HELD_V1) return false;
    const uint64_t now = os_ticks();
    for (unsigned i = FIRST_WORKER; i < SLOTS; ++i) {
        const struct thread *t = thread_at(i);
        if (!t || t->state != PARKED || !t->mutex_wait ||
            t->slice.priority <= current->charged ||
            (t->deadline != UINT64_MAX && now >= t->deadline)) continue;
        for (unsigned k = first; k < OS_MUTEX_HELD_V1; ++k)
            if (current->mutexes[k] == (uintptr_t)t->queue) return true;
    }
    return false;
}

static bool step_locked(uint32_t event) {
    const uint32_t action = os_slice_turn_v1(&current->slice, event, &current->charged);
    if (action == SLICE_DISPATCH || (action == SLICE_CHECK_MUTEX && !mutex_budget_locked()))
        dispatch_locked(READY, true);
#if OS_NATIVE_GATE
    if (event == SLICE_RELEASE && !current->slice.depth) current->native_expired = false;
#endif
    return action != SLICE_INVALID;
}

#if OS_NATIVE_GATE
/* Only after EOI, on the original worker stack and kernel root. Do not
 * credit a kernel tick that happened to expire before the user IRQ.
 * The release of this guard, not the interrupt handler, can dispatch. */
void os_scheduler_native_tick_v1(void) {
    const struct thread *t = current;
    if (os_arch_interrupts_enabled() || !t || !t->native.token || t->slice.depth != 1 ||
        t->state != RUNNING || !on_stack(t, (uintptr_t)&t) || !os_arch_user_kernel_root_v1())
        os_panic("native timer ownership");
    current->native_expired = t->slice.remaining == 1;
    os_scheduler_tick_v1();
}

uint64_t os_scheduler_native_switches_v1(void) {
    return os_thread_can_park_v1() && current->native.token ? current->native_switches : 0;
}
#endif

void os_scheduler_tick_v1(void) {
    /* Before scheduler initialization ticks only advance the clock. An IRQ
     * suspended here returns to the HAL with IRQs still masked. No lock or
     * shared interrupt buffer survives on behalf of a different thread. */
    if (!current || os_arch_interrupts_enabled()) return;
    if (sampled_ticks != UINT64_MAX) {
        ++sampled_ticks;
        ++current->cpu_ticks;
    }
    step_locked(SLICE_TICK);
}

bool os_scheduler_load_v1(struct os_scheduler_load_v1 *out) {
    if (!out || (uintptr_t)out % _Alignof(struct os_scheduler_load_v1)) return false;
    struct os_scheduler_load_v1 saved = {0};
    const bool caller = os_thread_current_v1() != 0;
    if (caller) {
        os_interrupts_disable();
        saved.total_ticks = sampled_ticks;
        saved.idle_ticks = systems[IDLE].cpu_ticks;
        saved.console_ticks = systems[CONSOLE].cpu_ticks;
        /* Both system records persist until reboot; removing a worker
         * from the slot array cannot erase earlier samples. */
        saved.worker_ticks = sampled_ticks - saved.idle_ticks - saved.console_ticks;
        for (unsigned i = FIRST_WORKER; i < SLOTS; ++i) {
            const struct thread *t = thread_at(i);
            if (!t) continue;
            switch (t->state) {
            case READY: ++saved.ready; break;
            case RUNNING: ++saved.running; break;
            case SLEEPING: ++saved.sleeping; break;
            case PARKED:
            case JOINING: ++saved.blocked; break;
            case EXITED: ++saved.exited; break;
            }
        }
        os_arch_interrupts_enable_v1();
    }
    *out = saved;
    return caller;
}

static bool guard(uint32_t event) {
    if (!os_thread_current_v1()) return false;
    os_interrupts_disable();
    const bool ok = step_locked(event);
    os_arch_interrupts_enable_v1();
    return ok;
}

bool os_preempt_disable_v1(void) { return guard(SLICE_HOLD); }
bool os_preempt_enable_v1(void) { return guard(SLICE_RELEASE); }

bool os_thread_can_park_v1(void) {
    return os_thread_current_v1() && current->slice.depth == 1;
}

enum os_park_result_v1 os_thread_park_v1(const void *queue, uint64_t deadline) {
    return os_thread_sync_park_v1(queue, deadline, false);
}

enum os_park_result_v1 os_thread_sync_park_v1(const void *queue, uint64_t deadline,
                                             bool mutex_wait) {
    if (!queue || !os_thread_can_park_v1()) return OS_PARK_INVALID;
    os_interrupts_disable();
    current->deadline = deadline;
    if (deadline != UINT64_MAX && os_ticks() >= deadline) {
        os_arch_interrupts_enable_v1();
        return OS_PARK_TIMEOUT;
    }
    current->queue = queue;
    current->mutex_wait = mutex_wait;
    current->result = OS_PARK_INVALID;
    /* The guard belongs to this thread, not the CPU. The next thread
     * immediately runs with its own depth. Marking PARKED and switching
     * stacks is atomic with respect to wake, timeout and cancellation. */
    dispatch_locked(PARKED, false);
    enum os_park_result_v1 result = current->result;
    current->queue = NULL;
    current->mutex_wait = false;
    os_arch_interrupts_enable_v1();
    return result;
}

static bool wake_locked(os_thread_id id, const void *queue, bool cancel) {
    struct thread *t = lookup(id);
    bool match = t && t->state == PARKED && t->queue == queue &&
                 !expire_locked(t, os_ticks());
    if (match) {
        t->state = READY;
        t->result = cancel ? OS_PARK_CANCEL : OS_PARK_WAKE;
    }
    return match;
}

bool os_thread_wake_v1(os_thread_id id, const void *queue, bool cancel) {
    if (!queue || !os_thread_current_v1() || !current->slice.depth) return false;
    os_interrupts_disable();
    bool woke = wake_locked(id, queue, cancel);
    os_arch_interrupts_enable_v1();
    return woke;
}

bool os_thread_repair_cooperative_v1(void) {
    /* A CPU worker could be descheduled by its final guard release before
     * a wait call returns; v1 promises to pin the object until that return. */
    return os_thread_current_v1() != 0 && !current->slice.priority;
}

bool os_thread_repair_wake_locked_v1(os_thread_id id, const void *queue) {
    /* Private exit-path handoff, never entered by a hardware IRQ. */
    if (!queue || !current || current->slot < FIRST_WORKER ||
        current->slice.depth || os_arch_interrupts_enabled())
        os_thread_mutex_fault_v1();
    return wake_locked(id, queue, false);
}

static void idle(void *unused) {
    (void)unused;
    for (;;) os_thread_yield();
}

void os_scheduler_init(void) {
    if (current || !os_arch_interrupts_enabled())
        os_panic("invalid scheduler initialization");
    os_interrupts_disable();
    if (!prepare(&systems[CONSOLE], CONSOLE, "console", NULL, NULL, 0, 0) ||
        !prepare(&systems[IDLE], IDLE, "idle", idle, NULL, 0, OS_STACK_MIN_PAGES_V1))
        os_panic("cannot allocate idle thread stack");
    publish(&initial_group, &systems[CONSOLE]);
    publish(&initial_group, &systems[IDLE]);
    current = &systems[CONSOLE];
    current->state = RUNNING;
    current->dispatches = 1;
    os_arch_interrupts_enable_v1();
}

static os_thread_id create_locked(const char *name, os_thread_entry entry, void *arg,
                                   uint32_t priority, uint32_t stack_pages) {
    if (!next_id || stack_pages > OS_WORKER_STACK_PAGES_V1 - worker_stack_pages)
        return 0;
    for (unsigned i = 0; i < GROUPS; ++i) {
        struct thread_group *g = groups[i];
        const bool fresh = !g;
        if (fresh) {
            g = os_slab_alloc_locked_v1(sizeof *g);
            if (!g) return 0;
            *g = (struct thread_group){0};
        }
        const uint32_t free = ~g->occupied;
        if (!free) continue;
        const unsigned slot = i * GROUP_SLOTS + (unsigned)__builtin_ctz(free);
        struct thread *t = os_slab_alloc_locked_v1(sizeof *t);
        if (!t || !prepare(t, slot, name, entry, arg, priority, stack_pages)) {
            discard_locked(t, fresh ? g : NULL);
            return 0;
        }
        return publish(g, t);
    }
    return 0;
}

/* Keep validation and the IRQ boundary shared by all public constructors. */
__attribute__((noinline))
static os_thread_id create(const char *name, os_thread_entry entry, void *arg,
                           uint32_t priority, uint32_t stack_pages) {
    if (!os_thread_current_v1() || !name || !*name || !entry ||
        stack_pages < OS_STACK_MIN_PAGES_V1 || stack_pages > OS_STACK_MAX_PAGES_V1)
        return 0;
    os_interrupts_disable();
    const os_thread_id id = create_locked(name, entry, arg, priority, stack_pages);
    os_arch_interrupts_enable_v1();
    return id;
}

os_thread_id os_thread_create(const char *name, os_thread_entry entry, void *arg) {
    return create(name, entry, arg, 0, OS_STACK_MIN_PAGES_V1);
}

os_thread_id os_thread_create_sized_v1(const char *name, os_thread_entry entry,
                                       void *arg, uint32_t stack_pages) {
    return create(name, entry, arg, 0, stack_pages);
}

os_thread_id os_thread_create_cpu_v1(const char *name, os_thread_entry entry,
                                     void *arg, uint32_t priority) {
    if (priority < OS_PRIORITY_LOW || priority > OS_PRIORITY_HIGH) return 0;
    return create(name, entry, arg, priority, OS_STACK_MIN_PAGES_V1);
}

#if OS_PROCESS_TASKS
#if OS_NATIVE_CONTEXT
/* Nominal rate in the native entry header; the tick source remains os_ticks(). */
const uint32_t os_process_tick_hz_v1 = OS_TICKS_PER_SECOND;
#endif
/* This private entry distinguishes process-owned CPU workers from ordinary
 * joinable threads. No arguments, user code or page-table changes here. */
static struct thread *departed_head, *departed_tail;
static void process_entry(void *unused) {
    (void)unused;
    os_process_run_v1();
}

os_thread_id os_scheduler_process_start_v1(void) {
    /* The caller holds the BSP guard through binding the returned task ID.
     * No IRQ consults process state, and the new entry cannot run yet. */
    if (!os_thread_can_park_v1()) return 0;
    return create("process", process_entry, NULL, OS_PRIORITY_NORMAL, OS_STACK_MIN_PAGES_V1);
}

#if OS_NATIVE_CONTEXT
static bool ledger_context(void) {
    const os_thread_id id = os_thread_current_v1();
    return id && current->slice.depth && current->state == RUNNING &&
           (current == &systems[CONSOLE] ||
            (current->entry == process_entry && on_stack(current, (uintptr_t)&id)));
}

/* Only the manager calls this, under the ledger guard. No dispatch until
 * the manager and ledger have both published the same generation. */
os_thread_id os_scheduler_native_start_v1(struct os_user_space_v1 space) {
    if (!space.owner || !space.token || !ledger_context()) return 0;
    os_thread_id task = os_scheduler_process_start_v1();
    if (task) {
        struct thread *t = lookup(task);
        if (!t || t->state != READY || t->entry != process_entry || t->native.token)
            os_panic("native task binding lost");
        t->native = space;
    }
    return task;
}

#if OS_INSTALLED_FIRST
/* One unpublished transaction, entirely under its single guard. The
 * console alone reserves all fixed roles. Optional command reservations
 * instead require the current worker and an independent parent check.
 * Reserve a real stack, native association and never-reused task ID but
 * do not put the task in a runnable group until every grant is committed.
 * A refused request must be invisible even to a scheduler snapshot. */
static struct thread *pending_init;
static uint32_t pending_role;

#if OS_INSTALLED_VERIFIER
/* No callback, argument or process-selected task. Only the permanent
 * console may spend one real stack reservation, under the guard that
 * also publishes its private job. Never expose it to ordinary join. */
extern void os_installed_verifier_entry_v1(void);
static os_thread_id verifier;
static void verifier_entry(void *unused) {
    (void)unused;
    os_installed_verifier_entry_v1();
}

static bool verifier_context(void) {
    if (!os_arch_user_kernel_root_v1()) return false;
    for (unsigned i = 0; i < OS_MUTEX_HELD_V1; ++i)
        if (current->mutexes[i]) return false;
    return true;
}

os_thread_id os_scheduler_verifier_start_v1(void) {
    if (current != &systems[CONSOLE] || !os_thread_can_park_v1() || pending_init ||
        verifier || !verifier_context()) return 0;
    os_interrupts_disable();
    verifier = create_locked("login-verifier", verifier_entry, NULL,
                             OS_PRIORITY_NORMAL, OS_STACK_MAX_PAGES_V1);
    os_arch_interrupts_enable_v1();
    return verifier;
}

/* Entry and resume both require the dedicated, preemptible kernel
 * thread on its original protected stack, not a name or a live CPU ID. */
os_thread_id os_scheduler_verifier_current_v1(void) {
    const os_thread_id id = os_thread_current_v1();
    if (!id || id != verifier || current->state != RUNNING || current->slice.depth ||
        current->slice.priority != OS_PRIORITY_NORMAL || current->entry != verifier_entry ||
        current->argument || current->native.owner || current->native.token ||
        current->stack.pages != OS_STACK_MAX_PAGES_V1 || current->slot < FIRST_WORKER ||
        thread_at(current->slot) != current || !on_stack(current, (uintptr_t)&id) ||
        !verifier_context()) return 0;
    return id;
}
#endif

static os_thread_id reserve_installed(struct os_user_space_v1 space, uint32_t role, const char *name) {
    if (!os_thread_can_park_v1() || pending_init || !space.owner || !space.token || !next_id ||
        worker_stack_pages > OS_WORKER_STACK_PAGES_V1 - OS_STACK_MIN_PAGES_V1) return 0;
    os_interrupts_disable();
    const uint32_t free = ~initial_group.occupied;
    struct thread *t = free ? os_slab_alloc_locked_v1(sizeof *t) : NULL;
    if (t && prepare(t, (unsigned)__builtin_ctz(free), name, process_entry,
                     NULL, OS_PRIORITY_NORMAL, OS_STACK_MIN_PAGES_V1)) {
        t->id = next_id++;
        t->native = space;
        pending_init = t;
        pending_role = role;
    } else discard_locked(t, NULL);
    os_arch_interrupts_enable_v1();
    return pending_init ? pending_init->id : 0;
}

os_thread_id os_scheduler_installed_reserve_v1(struct os_user_space_v1 space, uint32_t role) {
    const char *name = role == 1 ? "mrdsh" : role == 4 ? "init" : role == 6 ? "mountd" :
                       role == 3 ? "deviced" : role == 5 ? "logind" : NULL;
    if (!name || current != &systems[CONSOLE]) return 0;
    return reserve_installed(space, role, name);
}

os_thread_id os_scheduler_init_reserve_v1(struct os_user_space_v1 space) {
    return os_scheduler_installed_reserve_v1(space, 4);
}

/* Private D-029 console transactions. Idle or unrelated worker guards
 * cannot inspect a parked service or authorize a deferred memory copy. */
bool os_scheduler_installed_console_v1(void) {
    return current == &systems[CONSOLE] && os_thread_can_park_v1();
}

bool os_scheduler_installed_parked_v1(os_thread_id task, struct os_user_space_v1 space,
                                       const void *queue) {
    if (!os_scheduler_installed_console_v1() || !task || !space.token || !space.owner || !queue)
        return false;
    os_interrupts_disable();
    const struct thread *t = lookup(task);
    const bool ok = t && t->entry == process_entry && t->state == PARKED &&
                    t->deadline == UINT64_MAX && t->queue == queue && !t->mutex_wait &&
                    t->native.token == space.token && t->native.owner == space.owner;
    os_arch_interrupts_enable_v1();
    return ok;
}

static bool reserved_installed(os_thread_id task, struct os_user_space_v1 space) {
    const struct thread *t = pending_init;
    return os_thread_can_park_v1() && t && task &&
           t->id == task && t->native.token == space.token && t->native.owner == space.owner &&
           t->state == READY && t->entry == process_entry && !t->dispatches &&
           t->slot >= FIRST_WORKER && t->slot < GROUP_SLOTS && !thread_at(t->slot);
}

bool os_scheduler_init_reserved_v1(os_thread_id task, struct os_user_space_v1 space) {
    return current == &systems[CONSOLE] && pending_role != 0 && reserved_installed(task, space);
}

bool os_scheduler_installed_reserved_v1(os_thread_id task, struct os_user_space_v1 space, uint32_t role) {
    return pending_role == role && os_scheduler_init_reserved_v1(task, space);
}

#if OS_INSTALLED_VERIFIER
/* One installed terminal and no reuse of task IDs. Keep only the last
 * successful role-1 publication, never a provisional handoff or failure. */
static os_thread_id shell_task;
static uint64_t shell_tick;

/* Private login callbacks cannot enter the process ledger to resolve
 * its sealed owner pointer. Only the actual, unissued role-1 reservation
 * on this console may bind. Published tasks require normal live checks. */
bool os_scheduler_shell_reserved_v1(os_thread_id task, uint64_t token) {
    return os_scheduler_installed_console_v1() && pending_init &&
           pending_init->native.token == token &&
           os_scheduler_installed_reserved_v1(task, pending_init->native, 1);
}

/* Distinguish a late publication from a timely one observed late. The
 * ledger still has to confirm the sealed map, grant and attached PTY. */
uint64_t os_scheduler_shell_tick_v1(os_thread_id task, uint64_t token) {
    if (!os_thread_can_park_v1() || !task || !token || task != shell_task) return UINT64_MAX;
    os_interrupts_disable();
    const struct thread *t = lookup(task);
    const uint64_t tick = t && t->entry == process_entry && t->state != EXITED &&
        t->native.token == token && t->native.owner ? shell_tick : UINT64_MAX;
    os_arch_interrupts_enable_v1();
    return tick;
}
#endif

static void finish_installed(bool commit) {
    os_interrupts_disable();
    struct thread *t = pending_init;
#if OS_INSTALLED_VERIFIER
    if (commit && pending_role == 1) {
        shell_task = t->id;
        shell_tick = os_ticks(); /* same IRQ-masked interval as publish */
    }
#endif
    pending_init = NULL;
    pending_role = 0;
    if (commit) publish(&initial_group, t);
    else discard_locked(t, NULL);
    os_arch_interrupts_enable_v1();
}

void os_scheduler_init_finish_v1(os_thread_id task, struct os_user_space_v1 space, bool commit) {
    if (!os_scheduler_init_reserved_v1(task, space)) os_panic("init reservation lost");
    finish_installed(commit);
}

#if OS_INSTALLED_COMMAND
/* A disjoint, non-MRDSYS reservation. The caller must be the bound
 * running worker on its kernel stack, never the console. The manager
 * verifies the matching sealed shell and its session independently. */
static os_thread_id command_parent;
static bool command_context(os_thread_id parent) {
    return parent && current != &systems[CONSOLE] && ledger_context() && current->id == parent;
}

os_thread_id os_scheduler_command_reserve_v1(os_thread_id parent, struct os_user_space_v1 space) {
    if (command_parent || !command_context(parent)) return 0;
    os_thread_id task = reserve_installed(space, 0, "mrdargs");
    if (task) command_parent = parent;
    return task;
}

bool os_scheduler_command_reserved_v1(os_thread_id parent, os_thread_id task,
                                      struct os_user_space_v1 space) {
    return pending_role == 0 && command_parent == parent && command_context(parent) &&
           reserved_installed(task, space);
}

void os_scheduler_command_finish_v1(os_thread_id parent, os_thread_id task,
                                    struct os_user_space_v1 space, bool commit) {
    if (!os_scheduler_command_reserved_v1(parent, task, space))
        os_panic("ordinary command reservation lost");
    command_parent = 0;
    finish_installed(commit);
}
#endif
#endif

/* Unlike the liveness query, this rejects even a queued EXITED task.
 * Only the permanent service removes a process record, under a guard,
 * after checking the real stack and kernel root. IDs never recycle. */
bool os_scheduler_native_detached_v1(os_thread_id task) {
    return task && ledger_context() && (!next_id || task < next_id) && !lookup(task);
}

bool os_scheduler_native_current_v1(os_thread_id task, struct os_user_space_v1 space) {
    return task && space.owner && space.token && os_thread_current_v1() == task &&
           current->slice.depth && current->state == RUNNING && current->entry == process_entry &&
           current->native.token == space.token && current->native.owner == space.owner &&
           on_stack(current, (uintptr_t)&task);
}
#endif

#if OS_SERVICE_TASKS || OS_NATIVE_SESSIONS
/* Session and service ledgers must notice EXITED before the FIFO is polled. */
bool os_scheduler_process_live_v1(os_thread_id id) {
    if (!os_thread_can_park_v1()) return false;
    os_interrupts_disable();
    const struct thread *t = lookup(id);
    const bool live = t && t->entry == process_entry && t->state != EXITED;
    os_arch_interrupts_enable_v1();
    return live;
}
#endif
#endif

bool os_thread_runtime_v1(os_thread_id id, struct os_thread_runtime_v1 *out) {
    if (!os_thread_current_v1() || !out) return false;
    os_interrupts_disable();
    struct thread *t = lookup(id);
    if (t) *out = (struct os_thread_runtime_v1){t->cpu_ticks, t->preemptions, t->slice.priority};
    os_arch_interrupts_enable_v1();
    return t != NULL;
}

#if OS_IPC_RECV_WORKER
bool os_scheduler_coop_worker_live_v1(os_thread_id id) {
    if (!id || !os_thread_current_v1() || !current->slice.depth) return false;
    os_interrupts_disable();
    const struct thread *t = lookup(id);
    const bool live = t && t->slot >= FIRST_WORKER && !t->slice.priority && t->state != EXITED;
    os_arch_interrupts_enable_v1();
    return live;
}
#endif

#if OS_ANON_VIEWS
bool os_thread_cooperative_live_v1(os_thread_id id) {
    if (!id || !os_thread_current_v1()) return false;
    os_interrupts_disable();
    const struct thread *t = lookup(id);
    const bool live = t && t->slot != IDLE && t->state != EXITED && !t->slice.priority;
    os_arch_interrupts_enable_v1();
    return live;
}

bool os_thread_retired_v1(os_thread_id id) {
    if (!id || !os_thread_current_v1()) return false;
    os_interrupts_disable();
    const struct thread *t = lookup(id);
    /* An absent ID below the allocator cursor was joined. A zero cursor
     * means the monotonic ID range is exhausted, not restarted. */
    const bool retired = t ? t->state == EXITED : !next_id || id < next_id;
    os_arch_interrupts_enable_v1();
    return retired;
}
#endif

#if OS_WORKER_EVENTS
/* Private v1 scheduler/event adapter. Registration is IRQ-atomic while the
 * event service also holds the BSP dispatch guard. Values are agreed with
 * event_set.rs: stale=0, armed=1, already exited=2, ineligible=3, busy=4. */
uint32_t os_scheduler_worker_notice_arm_v1(os_thread_id id) {
    if (!id || !os_thread_current_v1() || !current->slice.depth) return 3;
    os_interrupts_disable();
    const struct thread *target = lookup(id);
    uint32_t status = 0;
    if (target) {
        if (target->slot < FIRST_WORKER || target->slice.priority) status = 3;
        else if (notice_thread) status = 4;
        else if (target->state == EXITED) status = 2;
        else {
            notice_thread = id;
            notice_ready = false;
            status = 1;
        }
    }
    os_arch_interrupts_enable_v1();
    return status;
}

void os_scheduler_worker_notice_withdraw_v1(os_thread_id id) {
    if (!os_thread_current_v1() || !current->slice.depth)
        os_panic("worker notice requires dispatch guard");
    if (notice_thread == id) {
        notice_ready = false;
        notice_thread = 0;
    }
}

os_thread_id os_scheduler_worker_notice_pending_v1(void) {
    /* This sole reader runs on the cooperative service thread; neither IRQ
     * nor the scheduler tick writes the mailbox. The exit path cannot be
     * running until control dispatches away from this thread. */
    if (!os_scheduler_service_context_v1()) return 0;
    return notice_ready ? notice_thread : 0;
}
#endif

void os_thread_yield(void) {
    require_switchable();
    os_interrupts_disable();
    dispatch_locked(READY, false);
    os_arch_interrupts_enable_v1();
}

void os_thread_sleep(uint32_t ticks) {
    require_switchable();
    os_interrupts_disable();
    uint64_t now = os_ticks();
    current->deadline = UINT64_MAX - now < ticks ? UINT64_MAX : now + ticks;
    dispatch_locked(ticks ? SLEEPING : READY, false);
    os_arch_interrupts_enable_v1();
}

void os_scheduler_wait(void) {
    os_thread_sleep(1);
}

/* Fresh contexts always arrive with IRQs masked; normal resumes instead
 * return to dispatch_locked, including IRQ callers waiting to IRET. */
_Noreturn void os_thread_start(void) {
    os_arch_interrupts_enable_v1();
    current->entry(current->argument);
    os_thread_exit();
}

_Noreturn void os_thread_exit(void) {
    require_thread();
    os_interrupts_disable();
    /* Refuse the exit before waking the joiner or publishing EXITED.
     * Report abandoned locks even if a guard was leaked as well. */
    require_no_mutexes(current);
    if (current->slot < FIRST_WORKER) os_panic("system thread exited");
    if (current->slice.depth) os_panic("blocking with preemption disabled");
    check_stack(current);
    os_repair_mutex_depart_locked_v1(current->id);
#if OS_WORKER_EVENTS
    /* Just latch the exact ID's departure here. Actual event publication
     * runs later with IRQs enabled, after this stack cannot resume. */
    if (notice_thread == current->id) notice_ready = true;
#endif
#if OS_PROCESS_TASKS
    if (current->entry == process_entry) {
        /* Latch departure only. Neither the IRQ nor this stack can
         * publish an exit result or release any process resources. */
        current->departed_next = NULL;
        if (departed_tail) departed_tail->departed_next = current;
        else departed_head = current;
        departed_tail = current;
    }
#endif
    if (current->waiter) resolve_join_locked(current->waiter, os_ticks(), JOIN_DEPARTING);
    dispatch_locked(EXITED, false);
    os_panic("exited thread resumed");
}

/* Only a joined worker or a private creation rolled back before IRQs
 * were restored: the stack is inactive and no new waiter can observe it. */
static void release_worker_locked(struct thread *target) {
    const unsigned group = target->slot / GROUP_SLOTS, index = target->slot % GROUP_SLOTS;
    struct thread_group *g = groups[group];
    g->slots[index] = NULL;
    g->occupied &= ~(UINT32_C(1) << index);
    worker_stack_pages -= (unsigned)target->stack.pages;
    const bool empty = group && !g->occupied;
    if (empty) groups[group] = NULL;
    discard_locked(target, empty ? g : NULL);
}

#if OS_PROCESS_TASKS
/* The console now owns the CPU and cannot be preempted until the process
 * ledger has retired the matching ID. No queue pointers survive release. */
os_thread_id os_scheduler_process_collect_v1(void) {
    if (current != &systems[CONSOLE] || !os_thread_can_park_v1() || !departed_head) return 0;
    os_interrupts_disable();
    struct thread *t = departed_head;
    if (t->entry != process_entry || t->state != EXITED || t->waiter)
        os_panic("invalid process departure");
    require_no_mutexes(t);
    check_stack(t);
#if OS_NATIVE_CONTEXT
    if (t->native.token && (on_stack(t, (uintptr_t)&t) || !os_arch_user_kernel_root_v1())) {
        /* No dequeue, stack release or IPC retirement on a failed proof. */
        os_arch_interrupts_enable_v1();
        return 0;
    }
#endif
    const os_thread_id id = t->id;
    departed_head = t->departed_next;
    if (!departed_head) departed_tail = NULL;
    release_worker_locked(t);
    ++reclaimed;
    os_arch_interrupts_enable_v1();
    return id;
}
#endif

#if OS_INSTALLED_VERIFIER
/* No waiting, even when cancellation intersects the verifier's CPU
 * work. Existing stack release scrubs each frame before reuse. */
bool os_scheduler_verifier_collect_v1(os_thread_id id) {
    if (!id || id != verifier || !os_scheduler_installed_console_v1() ||
        !verifier_context()) return false;
    os_interrupts_disable();
    struct thread *t = lookup(id);
    const bool done = t && t->state == EXITED && !t->waiter && t->entry == verifier_entry &&
                      !on_stack(t, (uintptr_t)&t);
    if (done) {
        require_no_mutexes(t);
        check_stack(t);
        release_worker_locked(t);
        verifier = 0;
        ++reclaimed;
    }
    os_arch_interrupts_enable_v1();
    return done;
}
#endif

static enum os_join_result_v1 join_locked(os_thread_id id, uint64_t deadline) {
#if OS_INSTALLED_VERIFIER
    if (id == verifier) return OS_JOIN_INVALID;
#endif
    struct thread *target = lookup(id);
    if (!target || target == current || target->slot < FIRST_WORKER) return OS_JOIN_INVALID;
#if OS_PROCESS_TASKS
    if (target->entry == process_entry) return OS_JOIN_INVALID;
#endif
    const uint64_t now = os_ticks();
    if (joiner_locked(target, now)) return OS_JOIN_BUSY;
    /* A single joiner owns the slot until reclamation. Reject self-joins
     * and cycles before adding an edge to the existing waiter chain. */
    for (struct thread *p = current; p; p = joiner_locked(p, now))
        if (p == target) return OS_JOIN_INVALID;
    const uint32_t action = os_join_step_v1(deadline, now,
        target->state == EXITED ? JOIN_ALREADY_EXITED : JOIN_LIVE);
    if (action == JOIN_EXPIRE) return OS_JOIN_TIMEOUT;
    if (action == JOIN_WAIT) {
        current->deadline = deadline;
        current->joining = target;
        current->result = OS_PARK_INVALID;
        target->waiter = current;
        dispatch_locked(JOINING, false);
        /* On timeout another joiner may already have freed target. */
        if (current->result == OS_PARK_TIMEOUT) return OS_JOIN_TIMEOUT;
    }
    if (target->state != EXITED) os_panic("premature join wakeup");
    require_no_mutexes(target);
    check_stack(target);
    release_worker_locked(target);
    ++reclaimed;
    return OS_JOIN_RECLAIMED;
}

enum os_join_result_v1 os_thread_join_until_v1(os_thread_id id, uint64_t deadline) {
    if (!os_thread_current_v1() || current->slice.depth) return OS_JOIN_INVALID;
    os_interrupts_disable();
    const enum os_join_result_v1 result = join_locked(id, deadline);
    os_arch_interrupts_enable_v1();
    return result;
}

bool os_thread_join(os_thread_id id) {
    return os_thread_join_until_v1(id, UINT64_MAX) == OS_JOIN_RECLAIMED;
}

uint64_t os_scheduler_walk(os_thread_visit visit, void *context) {
    static const char *const names[] = {"ready", "running", "sleeping", "joining", "exited", "parked"};
    /* Keep callbacks interruptible (e.g. serial output), but do not allow
     * asynchronous join/reuse of a slot while its name is borrowed. */
    if (!os_preempt_disable_v1()) os_panic("scheduler walk outside a thread");
    for (unsigned i = 0; i < SLOTS; ++i) {
        const struct thread *t = thread_at(i);
        if (!t) continue;
        const struct os_thread_info info = {t->id, t->name, names[t->state], t->dispatches};
        if (visit) visit(&info, context);
    }
    uint64_t count = reclaimed;
    os_preempt_enable_v1();
    return count;
}

struct demo {
    unsigned used;
    struct os_sched_result *result;
};

static void record_turns(void *argument) {
    struct demo *demo = argument;
    for (unsigned turn = 0; turn < 3; ++turn) {
        if (demo->used >= sizeof demo->result->trace - 1) os_panic("scheduler trace overflow");
        demo->result->trace[demo->used++] = current->name[0];
        os_thread_yield();
    }
    /* Exercise both explicit exit and implicit exit on entry return. */
    if (current->name[0] == 'B') os_thread_exit();
}

bool os_scheduler_demo(struct os_sched_result *result) {
    require_thread();
    if (!result) return false;
    *result = (struct os_sched_result){0};
    struct demo demo = {.result = result};
    const uint64_t before = reclaimed;
    if (current->slice.depth) return false;
    /* Commit this pair together. Neither ID can escape to a dispatcher
     * or a lookup caller before both workers are ready. */
    os_interrupts_disable();
    const os_thread_id a = create_locked("A", record_turns, &demo, 0, OS_STACK_MIN_PAGES_V1);
    const os_thread_id b = a ? create_locked("B", record_turns, &demo, 0, OS_STACK_MIN_PAGES_V1) : 0;
    if (a && !b) {
        release_worker_locked(lookup(a));
        next_id = a; /* No ID was published; neither was reclaimed. */
    }
    os_arch_interrupts_enable_v1();
    if (!b) return false;
    /* Never return while a worker could still reference this stack frame. */
    const bool joined_a = os_thread_join(a);
    const bool joined_b = os_thread_join(b);
    if (!joined_a || !joined_b) os_panic("scheduler demo join failed");
    result->reclaimed = reclaimed - before;
    const uint64_t idle_before = systems[IDLE].dispatches;
    const uint64_t start = os_ticks();
    os_thread_sleep(2);
    result->ticks = os_ticks() - start;
    result->idle_runs = systems[IDLE].dispatches - idle_before;
    bool ok = demo.used == 6 && result->reclaimed == 2 && result->idle_runs &&
              result->ticks >= 2 && !os_thread_join(a) && !os_thread_join(b);
    for (unsigned i = 0; i < demo.used; ++i)
        if (result->trace[i] != "ABABAB"[i]) ok = false;
    return ok;
}
