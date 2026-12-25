#include <os/clock.h>
#include <os/console.h>
#include <os/event_set.h>
#include <os/interrupts.h>
#include <os/ipc.h>
#include <os/ipc_clock.h>
#include <os/scheduler.h>
#if OS_SERVICE_RETRY_POLICY
#include <os/service_retry.h>
#endif
#include <stdatomic.h>

/* BSP only. The caller never parks or borrows an iface across a dispatch.
 * Worker id/private grants and event ids are never serialized or shown.
 * The worker's only mutable shared fields are these scheduling flags; the
 * requested value travels solely via the reply FIFO. */
enum { FREE, ACTIVE, DRAIN, READY, QUARANTINE };
enum { REQUEST = 0, REPLY = 1, REQUEST_BYTES = 8, REPLY_BYTES = 16 };
/* Finite deadlines measured in existing PIT ticks (not wall time). */
enum { REQUEST_TICKS = 30, RECEIPT_TICKS = 30*OS_TICKS_PER_SECOND };
struct job {
    uint64_t party[2], fifo[2], set[2], source[2], send[2], recv[2];
    uint64_t deadline, generation, receipt_deadline, ns, delivery;
    os_thread_id worker;
    uint32_t phase, owner, outcome;
    _Atomic bool armed, done;
};
static struct job job;
static uint64_t issued;

static bool console(uint32_t vt) { return vt < OS_CONSOLE_COUNT && os_scheduler_service_context_v1(); }

#if OS_SERVICE_RETRY_POLICY
/* One voluntary query service binding per maintenance VT. The console owns
 * these records, separately from the disposable job and IPC generation.
 * No tick callback, automatic retry, or worker access to this state. */
static struct {
    struct os_service_retry_state_v1 state;
    bool stopped;
} retry[OS_CONSOLE_COUNT];

static uint32_t retry_event(uint32_t vt,uint64_t now,uint32_t event,uint32_t failure) {
    struct os_service_retry_state_v1 *s=&retry[vt].state;
    if (retry[vt].stopped) return OS_IPC_CLOCK_UNAVAILABLE;
    /* Only a retry needs an explicit startup acknowledgement. */
    if (s->phase==OS_RETRY_PENDING_V1) {
        if (event==OS_RETRY_FAILED_V1) event=OS_RETRY_ADVICE_FAILED_V1;
    } else if (event==OS_RETRY_HEALTHY_V1) return 0;
    const struct os_service_retry_config_v1 config={
        .version=OS_SERVICE_RETRY_VERSION_V1,.size=sizeof config,
        .cooldown=OS_TICKS_PER_SECOND,.window=30*OS_TICKS_PER_SECOND,.limit=3
    };
    struct os_service_retry_result_v1 r=s->generation
        ? os_service_retry_step_v1(*s,(struct os_service_retry_event_v1){
            .tick=now,.generation=s->generation,.kind=event,.failure_code=failure})
        : os_service_retry_begin_v1(config,1,now);
    if (r.status!=OS_RETRY_OK_V1) {
        /* A rejected poll spends nothing. A lost failure/acknowledgement
         * must not reset the budget or leave the next query unguarded. */
        if (event!=OS_RETRY_POLL_V1) retry[vt].stopped=true;
        return OS_IPC_CLOCK_UNAVAILABLE;
    }
    *s=r.next; /* Charge one-shot advice before allocating any job resource. */
    if (event!=OS_RETRY_POLL_V1 ||
        (r.decision==OS_RETRY_NONE_V1 && s->phase==OS_RETRY_ACTIVE_V1) ||
        (r.decision==OS_RETRY_ADVISE_V1 && r.advice==s->generation)) return 0;
    return OS_IPC_CLOCK_BUSY;
}

uint32_t os_ipc_clock_retry_view_v1(uint32_t vt, uint64_t *remaining) {
    if (!remaining) return OS_RETRY_POLICY_UNAVAILABLE_V1;
    *remaining=0;
    if (!console(vt)) return OS_RETRY_POLICY_UNAVAILABLE_V1;
    if (job.phase!=FREE) return OS_RETRY_NONE_V1;
    const struct os_service_retry_state_v1 *s=&retry[vt].state;
    if (retry[vt].stopped) return OS_RETRY_POLICY_UNAVAILABLE_V1;
    if (!s->generation) return OS_RETRY_NONE_V1;
    /* A POLL on the copy may suggest a retry, but only begin can charge it. */
    const struct os_service_retry_result_v1 r=os_service_retry_step_v1(*s,
        (struct os_service_retry_event_v1){.tick=os_ticks(),.generation=s->generation,
                                          .kind=OS_RETRY_POLL_V1});
    if (r.status!=OS_RETRY_OK_V1) return OS_RETRY_POLICY_UNAVAILABLE_V1;
    if (r.decision>=OS_RETRY_COOLDOWN_V1 && r.decision<=OS_RETRY_BOTH_V1) {
        *remaining=r.remaining;
        return r.decision;
    }
    return r.decision==OS_RETRY_NONE_V1 || r.decision==OS_RETRY_ADVISE_V1
        ? OS_RETRY_NONE_V1 : OS_RETRY_POLICY_UNAVAILABLE_V1;
}
#endif

/* Save space in the combined Live profile. On little-endian targets
 * a fixed copy preserves the wire format even at unaligned addresses. */
#if OS_SERVICE_RETRY_POLICY && defined(__BYTE_ORDER__) && __BYTE_ORDER__ == __ORDER_LITTLE_ENDIAN__
static void encode(uint8_t *p, uint64_t v) { __builtin_memcpy(p,&v,sizeof v); }
static uint64_t decode(const uint8_t *p) {
    uint64_t v;
    __builtin_memcpy(&v,p,sizeof v);
    return v;
}
#else
static void encode(uint8_t *p, uint64_t v) {
    for (unsigned i=0; i<8; ++i) p[i]=(uint8_t)(v>>(i*8));
}

static uint64_t decode(const uint8_t *p) {
    uint64_t v=0;
    for (unsigned i=0; i<8; ++i) v|=(uint64_t)p[i]<<(i*8);
    return v;
}
#endif

static struct os_event_poll_v1 events(unsigned lane, bool wait) {
    return wait ? os_event_wait_v1(job.party[lane^1],job.set[lane],job.deadline)
                : os_event_poll_v1(job.party[lane^1],job.set[lane],job.deadline);
}

static bool readable(struct os_event_poll_v1 r, unsigned lane) {
    if (r.status!=OS_EVENT_OK || r.ready!=1 || r.sources[0].source!=job.source[lane] ||
        r.sources[0].flags!=OS_EVENT_READABLE_V1) return false;
    if (lane==REQUEST) return !r.completion.source;
    /* Readiness alone is not completion of this request. The completion
     * reports the send result, never the sample or a receive grant. */
    return r.completion.source==job.delivery && r.completion.request==job.generation &&
           r.completion.code==OS_IPC_OK && !r.completion.reserved;
}

static void clock_worker(void *unused) {
    (void)unused;
    /* Cooperative workers cannot dispatch until they explicitly block/yield.
     * Console publishes ACTIVE only after binding all directions. */
    if (job.phase==ACTIVE && os_ticks()<job.deadline) {
        uint32_t delivery=OS_IPC_INVALID;
        /* Once this is visible to the console the worker has reached its
         * actual wait, or took the bounded exit below. */
        struct os_ipc_token_v1 watch=os_ipc_watch_readable_v1(job.party[1],
            job.fifo[REQUEST],job.recv[REQUEST],job.party[1],job.set[REQUEST]);
        if (watch.status==OS_IPC_OK && watch.token) {
            job.source[REQUEST]=watch.token;
            atomic_store_explicit(&job.armed,true,memory_order_release);
            if (readable(events(REQUEST,true),REQUEST) && os_ticks()<job.deadline) {
                struct os_ipc_read_v1 req=os_ipc_receive_v1(job.party[1],job.fifo[REQUEST],job.recv[REQUEST]);
                if (req.status==OS_IPC_OK && req.message.bytes==REQUEST_BYTES &&
                    decode(req.message.data)==job.generation) {
                    struct os_ipc_message_v1 reply={.bytes=REPLY_BYTES};
                    encode(reply.data,job.generation);
                    encode(reply.data+8,os_clock_monotonic_ns_v1());
                    delivery=os_ipc_send_v1(job.party[1],job.fifo[REPLY],job.send[REPLY],reply);
                }
            }
        }
        /* One producer, one request and a new private set: at most one
         * completion can be outstanding. Missing publication fails closed
         * at the console. A cancelled park has already lost its set. */
        if (job.phase==ACTIVE)
            (void)os_event_complete_v1(job.party[1],job.set[REPLY],job.delivery,
                                       job.generation,delivery);
    }
    /* The release store is the final operation. This is an os_thread_create
     * (priority 0) worker, not CPU-preemptible. No call/yield follows this
     * store before the scheduler's return trampoline marks exact EXITED.
     * Only then can the cooperative console observe it and join. */
    atomic_store_explicit(&job.done,true,memory_order_release);
}

static bool ipc_token(uint64_t *to,struct os_ipc_token_v1 v) {
    if (v.status || !v.token) return false;
    *to=v.token; return true;
}

static bool event_token(uint64_t *to,struct os_event_token_v1 v) {
    if (v.status || !v.token) return false;
    *to=v.token; return true;
}

static bool retire(unsigned lane) {
    if (!job.party[lane]) return true;
    if (os_ipc_retire_v1(job.party[lane])!=OS_IPC_OK) return false;
    job.party[lane]=0; return true;
}

static void finish(uint32_t code) {
    job.outcome=code; job.phase=DRAIN;
    if (code!=OS_IPC_CLOCK_SAMPLE) job.ns=0;
    /* Wake a parked worker with CLOSED even if another close failed. Close
     * sets before retiring IDs; no terminal source lingers across jobs. */
    bool closed=true;
    for (unsigned i=0; i<2; ++i) {
        unsigned owner=i^1;
        if (job.set[i]) {
            if (os_event_close_v1(job.party[owner],job.set[i])==OS_EVENT_OK) job.set[i]=0;
            else closed=false;
        }
        if (job.fifo[i]) {
            if (os_ipc_close_v1(job.party[0],job.fifo[i])==OS_IPC_OK) job.fifo[i]=0;
            else closed=false;
        }
    }
    if (!closed) { job.outcome=OS_IPC_CLOCK_FAILED; job.ns=0; job.phase=QUARANTINE; }
}

static bool reap(void) {
    if (job.worker) {
        if (!atomic_load_explicit(&job.done,memory_order_acquire)) return false;
        if (!os_thread_join(job.worker)) {
            job.phase=QUARANTINE;job.outcome=OS_IPC_CLOCK_FAILED;job.ns=0;
            return false;
        }
        job.worker=0;
    }
    return true;
}

static void settle(void) {
    if (!reap() || job.phase==QUARANTINE) return;
    if (!retire(1) || !retire(0)) {
        job.phase=QUARANTINE;job.outcome=OS_IPC_CLOCK_FAILED;job.ns=0;return;
    }
    const uint64_t now=os_ticks();
#if OS_SERVICE_RETRY_POLICY
    /* Only a fully reaped, cleanly retired failure enters cooldown. A
     * cancellation is not a failure and does not refund a charged restart. */
    if (job.outcome!=OS_IPC_CLOCK_CANCELLED && job.outcome!=OS_IPC_CLOCK_SAMPLE)
        (void)retry_event(job.owner,now,OS_RETRY_FAILED_V1,job.outcome);
#endif
    /* A replacement that failed before ACTIVE was never admitted. After
     * normal failure accounting restore the old cancellation, without
     * extending its lifetime. Uncertain cleanup never reaches this point. */
    if (job.receipt_deadline) {
        if (now<job.receipt_deadline) {
            job.outcome=OS_IPC_CLOCK_CANCELLED;
            job.phase=READY;
        } else job.phase=FREE;
        return;
    }
    job.receipt_deadline=now<=UINT64_MAX-RECEIPT_TICKS?now+RECEIPT_TICKS:UINT64_MAX;
    job.phase=READY;
}

/* READY has no live worker, FIFO or event set. Expiry does not depend on
 * which VT the console polls first, and must not advance an active job. */
static void expire_receipt(void) {
    if (job.phase==READY && os_ticks()>=job.receipt_deadline) {
        job.ns=0;
        job.phase=FREE;
    }
}

uint32_t os_ipc_clock_begin_v1(uint32_t vt) {
    if (!console(vt)) return OS_IPC_CLOCK_UNAVAILABLE;
    expire_receipt();
    uint64_t cancelled_until=0;
    if (job.phase!=FREE) {
        if (job.owner!=vt) return OS_IPC_CLOCK_OTHER_VT;
        /* Only an explicit same-VT begin can supersede a fully reaped,
         * valueless cancellation. All other receipts still require take. */
        if (job.phase!=READY || job.outcome!=OS_IPC_CLOCK_CANCELLED)
            return OS_IPC_CLOCK_BUSY;
        cancelled_until=job.receipt_deadline;
    }
    const uint64_t now=os_ticks();
    if (issued==UINT64_MAX || now>=UINT64_MAX-REQUEST_TICKS)
        return OS_IPC_CLOCK_UNAVAILABLE;
#if OS_SERVICE_RETRY_POLICY
    uint32_t denied=retry_event(vt,now,OS_RETRY_POLL_V1,0);
    if (denied) return denied;
#endif
    job=(struct job){.receipt_deadline=cancelled_until};
    job.owner=vt; job.generation=++issued; job.deadline=now+REQUEST_TICKS;
    for (unsigned i=0; i<2; ++i)
        if (!ipc_token(&job.party[i],os_ipc_register_v1())) goto failed;
    for (unsigned i=0; i<2; ++i) {
        if (!ipc_token(&job.fifo[i],os_ipc_open_v1(job.party[0])) ||
            !event_token(&job.set[i],os_event_open_v1(job.party[i^1])))
            goto failed;
    }
    if (!ipc_token(&job.send[REQUEST],os_ipc_grant_v1(job.party[0],job.fifo[REQUEST],job.party[0],OS_IPC_SEND_V1)) ||
        !event_token(&job.delivery,os_event_add_v1(job.party[0],job.set[REPLY],job.party[1])) ||
        !ipc_token(&job.recv[REPLY],os_ipc_grant_v1(job.party[0],job.fifo[REPLY],job.party[0],OS_IPC_RECV_V1)) ||
        !ipc_token(&job.source[REPLY],os_ipc_watch_readable_v1(job.party[0],job.fifo[REPLY],job.recv[REPLY],job.party[0],job.set[REPLY])))
        goto failed;
    job.worker=os_thread_create("ipc-clock",clock_worker,0);
    /* No ambient reply grant, even during admission. The same worker
     * must receive the request and send the sample before it exits. */
    if (!job.worker ||
        !ipc_token(&job.recv[REQUEST],os_ipc_grant_worker_recv_v1(job.party[0],job.fifo[REQUEST],job.party[1],job.worker)) ||
        !ipc_token(&job.send[REPLY],os_ipc_grant_worker_send_v1(job.party[0],job.fifo[REPLY],job.party[1],job.worker)))
        goto failed;
#if OS_SERVICE_RETRY_POLICY
    /* The start acknowledgement means all resources are bound, not that
     * a sample exists. An eventual bad reply or deadline is a new failure. */
    if (retry_event(vt,now,OS_RETRY_HEALTHY_V1,0)) goto failed;
#endif
    job.receipt_deadline=0; /* Commit the replacement after all admission checks. */
    job.phase=ACTIVE;
    return OS_IPC_CLOCK_PENDING;
failed:
    finish(OS_IPC_CLOCK_FAILED);
    /* No active worker can run on this console turn. A created but unarmed
     * one observes DRAIN, returns without touching released resources. */
    settle();
    if (job.phase==READY && job.outcome!=OS_IPC_CLOCK_CANCELLED) job.phase=FREE;
    return OS_IPC_CLOCK_FAILED;
}

void os_ipc_clock_poll_v1(uint32_t vt) {
    if (!console(vt)) return;
    expire_receipt();
    if (job.owner!=vt || job.phase==FREE || job.phase==READY) return;
    if (job.phase!=ACTIVE) { settle(); return; }
    /* EventSet pending-readiness precedes timeout; this transaction does not.
     * Never take a ready reply at/after its deadline or let it reach a new VT. */
    if (os_ticks()>=job.deadline) finish(OS_IPC_CLOCK_TIMEOUT);
    else if (atomic_load_explicit(&job.done,memory_order_acquire)) {
        if (!reap() || job.phase==QUARANTINE) return;
        struct os_event_poll_v1 event=events(REPLY,false);
        /* Exit ends the worker's authority to send, not the lifetime
         * of its committed reply. The console has an independent RECV. */
        struct os_ipc_read_v1 r={0};
        if (readable(event,REPLY)) r=os_ipc_receive_v1(job.party[0],job.fifo[REPLY],job.recv[REPLY]);
        bool valid=r.status==OS_IPC_OK && r.message.bytes==REPLY_BYTES && decode(r.message.data)==job.generation;
        if (os_ticks()>=job.deadline) finish(OS_IPC_CLOCK_TIMEOUT);
        else if (!valid) finish(OS_IPC_CLOCK_FAILED);
        else {
            job.ns=decode(r.message.data+8);
            finish(job.ns==OS_CLOCK_UNAVAILABLE?OS_IPC_CLOCK_UNAVAILABLE:OS_IPC_CLOCK_SAMPLE);
        }
    } else if (atomic_exchange_explicit(&job.armed,false,memory_order_acq_rel)) {
        struct os_ipc_message_v1 req={.bytes=REQUEST_BYTES};
        encode(req.data,job.generation);
        if (os_ipc_send_v1(job.party[0],job.fifo[REQUEST],job.send[REQUEST],req)!=OS_IPC_OK)
            finish(OS_IPC_CLOCK_FAILED);
    }
    if (job.phase==DRAIN || job.phase==QUARANTINE) settle();
}

uint32_t os_ipc_clock_cancel_v1(uint32_t vt) {
    if (!console(vt)) return OS_IPC_CLOCK_UNAVAILABLE;
    expire_receipt();
    if (job.phase==FREE) return OS_IPC_CLOCK_IDLE;
    if (job.owner!=vt) return OS_IPC_CLOCK_OTHER_VT;
    if (job.phase==QUARANTINE) return OS_IPC_CLOCK_FAILED;
    if (job.phase==ACTIVE) finish(os_ticks()>=job.deadline?OS_IPC_CLOCK_TIMEOUT:OS_IPC_CLOCK_CANCELLED);
    if (job.outcome==OS_IPC_CLOCK_SAMPLE) {
        job.ns=0; job.outcome=OS_IPC_CLOCK_CANCELLED;
    }
    if (job.phase==DRAIN) settle();
    return job.outcome;
}

struct os_ipc_clock_result_v1 os_ipc_clock_take_v1(uint32_t vt) {
    struct os_ipc_clock_result_v1 r={.status=OS_IPC_CLOCK_UNAVAILABLE};
    if (!console(vt)) return r;
    os_ipc_clock_poll_v1(vt);
    if (job.phase==FREE) r.status=OS_IPC_CLOCK_IDLE;
    else if (job.owner!=vt) r.status=OS_IPC_CLOCK_OTHER_VT;
    else if (job.phase==QUARANTINE) r.status=OS_IPC_CLOCK_FAILED;
    else if (job.phase!=READY) r.status=OS_IPC_CLOCK_PENDING;
    else {
        r.status=job.outcome;
        if (r.status==OS_IPC_CLOCK_SAMPLE) r.ns=job.ns;
        job.ns=0; job.phase=FREE;
    }
    return r;
}
