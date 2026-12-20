#include <stddef.h>
#include <os/interrupts.h>
#include <os/log.h>
#include <os/scheduler.h>

/* Only the HAL knows the saved register layout and how to wait atomically. */
extern void *os_arch_context_init(void *stack_end);
extern void os_arch_context_switch(void **old_context, void *new_context);
extern void os_arch_idle_if_unchanged(uint64_t observed_tick);
extern bool os_arch_interrupts_enabled(void);

enum { CONSOLE, IDLE, FIRST_WORKER, SLOTS = 8, STACK_BYTES = 16 * 1024 };
enum state { FREE, READY, RUNNING, SLEEPING, JOINING, EXITED };

struct thread {
    os_thread_id id;
    char name[24];
    enum state state;
    void *context;
    os_thread_entry entry;
    void *argument;
    struct thread *waiter;
    uint64_t deadline, dispatches;
};

/* The boot thread keeps its boot stack. The early allocator cannot provide
 * contiguous multi-page stacks, so reserve a bounded, reusable pool in the
 * kernel image. The low sentinel is diagnostic, not an unmapped guard page. */
static _Alignas(16) uint64_t stacks[SLOTS - 1][STACK_BYTES / sizeof(uint64_t)];
static const uint64_t sentinel = UINT64_C(0x4d4552494449414e);
static struct thread threads[SLOTS];
static struct thread *current;
static os_thread_id next_id = 1;
static uint64_t reclaimed;

static void require_thread(void) {
    if (!current || !os_arch_interrupts_enabled())
        os_panic("scheduler requires an interruptible thread");
}

static void check_stack(const struct thread *t) {
    if (t != &threads[CONSOLE] && stacks[t - threads - 1][0] != sentinel)
        os_panic("kernel thread stack sentinel damaged");
}

static void prepare(unsigned slot, const char *name, os_thread_entry entry, void *arg) {
    struct thread *t = &threads[slot];
    *t = (struct thread){.id = next_id++, .state = READY, .entry = entry, .argument = arg};
    for (size_t i = 0; i + 1 < sizeof t->name && name[i]; ++i)
        t->name[i] = name[i];
    if (slot != CONSOLE) {
        uint64_t *stack = stacks[slot - 1];
        stack[0] = sentinel;
        t->context = os_arch_context_init(stack + STACK_BYTES / sizeof *stack);
    }
}

/* Cooperative round-robin: the PIT advances time but never interrupts a
 * partially updated allocator, device transaction or log to run another
 * thread. Every potentially long-running worker must yield explicitly. */
static void dispatch(enum state leaving) {
    struct thread *old = current;
    check_stack(old);
    old->state = leaving;
    uint64_t now = os_ticks();
    struct thread *next = &threads[IDLE];
    for (unsigned i = 1; i <= SLOTS; ++i) {
        struct thread *t = &threads[(old - threads + i) % SLOTS];
        /* All sleep intervals fit in 32 bits; unsigned subtraction also
         * handles a deadline crossing the 64-bit tick counter wrap. */
        if (t->state == SLEEPING && now - t->deadline <= INT64_MAX)
            t->state = READY;
        if (t != &threads[IDLE] && t->state == READY) {
            next = t;
            break;
        }
    }
    next->state = RUNNING;
    if (next == old) {
        if (next == &threads[IDLE]) os_arch_idle_if_unchanged(now);
        return;
    }
    check_stack(next);
    ++next->dispatches;
    current = next;
    os_arch_context_switch(&old->context, next->context);
}

static void idle(void *unused) {
    (void)unused;
    for (;;) os_thread_yield();
}

void os_scheduler_init(void) {
    if (current || !os_arch_interrupts_enabled())
        os_panic("invalid scheduler initialization");
    prepare(CONSOLE, "console", NULL, NULL);
    prepare(IDLE, "idle", idle, NULL);
    current = &threads[CONSOLE];
    current->state = RUNNING;
    current->dispatches = 1;
}

os_thread_id os_thread_create(const char *name, os_thread_entry entry, void *arg) {
    require_thread();
    if (!name || !*name || !entry || !next_id) return 0;
    for (unsigned i = FIRST_WORKER; i < SLOTS; ++i) {
        if (threads[i].state == FREE) {
            prepare(i, name, entry, arg);
            return threads[i].id;
        }
    }
    return 0;
}

void os_thread_yield(void) {
    require_thread();
    dispatch(READY);
}

void os_thread_sleep(uint32_t ticks) {
    require_thread();
    current->deadline = os_ticks() + ticks;
    dispatch(ticks ? SLEEPING : READY);
}

void os_scheduler_wait(void) {
    os_thread_sleep(1);
}

/* The first return into a fresh architecture context calls this once. */
_Noreturn void os_thread_start(void) {
    current->entry(current->argument);
    os_thread_exit();
}

_Noreturn void os_thread_exit(void) {
    require_thread();
    if (current < &threads[FIRST_WORKER]) os_panic("system thread exited");
    if (current->waiter) current->waiter->state = READY;
    dispatch(EXITED);
    os_panic("exited thread resumed");
}

bool os_thread_join(os_thread_id id) {
    require_thread();
    if (!id) return false;
    struct thread *target = NULL;
    for (unsigned i = FIRST_WORKER; i < SLOTS; ++i)
        if (threads[i].id == id) target = &threads[i];
    if (!target || target->waiter) return false;
    /* A single joiner owns the slot until reclamation. Reject self-joins
     * and cycles before adding an edge to the existing waiter chain. */
    for (struct thread *p = current; p; p = p->waiter)
        if (p == target) return false;
    if (target->state != EXITED) {
        target->waiter = current;
        dispatch(JOINING);
    }
    if (target->state != EXITED) os_panic("premature join wakeup");
    check_stack(target);
    /* No thread can still be running on this stack. Invalidate the ID and
     * release the slot for subsequent creation, never from exit itself. */
    *target = (struct thread){0};
    ++reclaimed;
    return true;
}

void os_scheduler_status(void) {
    static const char *const names[] = {"free", "ready", "running", "sleeping", "joining", "exited"};
    require_thread();
    for (unsigned i = 0; i < SLOTS; ++i) {
        const struct thread *t = &threads[i];
        if (t->state == FREE) continue;
        os_log("THREAD "); os_log(t->name);
        os_log(" id="); os_log_uint(t->id);
        os_log(" state="); os_log(names[t->state]);
        os_log(" runs="); os_log_uint(t->dispatches); os_log("\n");
    }
    os_log("SCHED cooperative reclaimed="); os_log_uint(reclaimed); os_log("\n");
}

struct demo {
    unsigned used;
    char trace[7];
};

static void record_turns(void *argument) {
    struct demo *demo = argument;
    for (unsigned turn = 0; turn < 3; ++turn) {
        if (demo->used >= sizeof demo->trace - 1) os_panic("scheduler trace overflow");
        demo->trace[demo->used++] = current->name[0];
        os_thread_yield();
    }
    /* Exercise both explicit exit and implicit exit on entry return. */
    if (current->name[0] == 'B') os_thread_exit();
}

bool os_scheduler_demo(void) {
    require_thread();
    struct demo demo = {0};
    const uint64_t before = reclaimed;
    os_thread_id a = os_thread_create("A", record_turns, &demo);
    os_thread_id b = os_thread_create("B", record_turns, &demo);
    bool joined_a = os_thread_join(a);
    bool joined_b = os_thread_join(b);
    /* Never return while a worker could still reference this stack frame. */
    if ((a && !joined_a) || (b && !joined_b)) os_panic("scheduler demo join failed");
    const uint64_t released = reclaimed - before;
    const uint64_t idle_before = threads[IDLE].dispatches;
    const uint64_t start = os_ticks();
    os_thread_sleep(2);
    const uint64_t elapsed = os_ticks() - start;
    const uint64_t idle_runs = threads[IDLE].dispatches - idle_before;
    os_log("SCHED trace="); os_log(demo.trace);
    os_log(" reclaimed="); os_log_uint(released);
    os_log(" idle="); os_log_uint(idle_runs);
    os_log(" ticks="); os_log_uint(elapsed); os_log("\n");
    bool ok = demo.used == 6 && released == 2 && idle_runs && elapsed >= 2 &&
              !os_thread_join(a) && !os_thread_join(b);
    for (unsigned i = 0; i < demo.used; ++i)
        if (demo.trace[i] != "ABABAB"[i]) ok = false;
    os_log(ok ? "SCHED demo PASS\n" : "SCHED demo FAIL\n");
    return ok;
}
