// Private installed BSP only. The worker owns admission through park, the
// console owns the selected observation, then the same worker gets its reply.
// No authorization, process references, payloads, request IDs or new clocks.
// Relaxed scalar observations have no synchronization role in the kernel.
use core::sync::atomic::{AtomicBool, AtomicU64, AtomicU8, Ordering::Relaxed};

const ADMISSION: u8 = 1;
const SLOT: u8 = 2;
const PARK: u8 = 3;
const FIRST: u8 = 4;
const APPROVE: u8 = 5;
const SAMPLE: u8 = 6;
const SECOND: u8 = 7;
const APPLY: u8 = 8;
const REPLY: u8 = 9;

#[cfg(os_installed_mount_periodic_trace)]
const PERIODIC: u8 = 3;
#[cfg(os_installed_mount_periodic_trace)]
const AFTER_FIRST_READ: u8 = PERIODIC;
#[cfg(not(os_installed_mount_periodic_trace))]
const AFTER_FIRST_READ: u8 = 0;

static OP: AtomicU8 = AtomicU8::new(1); // BIND, first READ, then off
static STEP: AtomicU8 = AtomicU8::new(0);
static FAILURE: AtomicU8 = AtomicU8::new(0);
static REPLIES: AtomicU8 = AtomicU8::new(0);

pub(crate) enum MountReply { FirstRead, ReadySend, InitReceive }

// Called only for exact successful final Exchange replies, after wake.
// SEND and RECV delivery order to their callers need not be the same as
// their broker commit order. Neither marker claims a return to user mode.
pub(crate) fn reply_seen(reply: MountReply) {
    let seen = REPLIES.load(Relaxed);
    let bit = match reply {
        MountReply::FirstRead if OP.load(Relaxed) == 2 && open() => 1,
        MountReply::ReadySend if seen & 1 != 0 => 2,
        MountReply::InitReceive if seen & 1 != 0 => 4,
        _ => return,
    };
    REPLIES.fetch_or(bit,Relaxed);
}
static ROUTE: AtomicU8 = AtomicU8::new(0);
static IO: AtomicU8 = AtomicU8::new(0);
static SPENT: AtomicU8 = AtomicU8::new(0);
static PRE: AtomicU8 = AtomicU8::new(0);
static POST: AtomicU8 = AtomicU8::new(0);
static TO_TURN: AtomicU8 = AtomicU8::new(0);
static TO_CHECK: AtomicU8 = AtomicU8::new(0);
static PENDING_SPAN: AtomicU8 = AtomicU8::new(0);
static SAMPLE_CLOCKED: AtomicBool = AtomicBool::new(false);
static SAMPLE_AT: AtomicU64 = AtomicU64::new(0);
static TO_SAMPLE: AtomicU8 = AtomicU8::new(0);
static FROM_SAMPLE: AtomicU8 = AtomicU8::new(0);
static SAMPLE_END: AtomicU8 = AtomicU8::new(0);
static HANDOFF: AtomicU64 = AtomicU64::new(0);
static NOTED: AtomicU8 = AtomicU8::new(0);
static CLOCKED: AtomicBool = AtomicBool::new(false);
static LAST: AtomicU64 = AtomicU64::new(0);
static END: AtomicU64 = AtomicU64::new(0);
static WHEN: AtomicU64 = AtomicU64::new(0);

fn bucket(a: u64, b: u64) -> u8 {
    match b.checked_sub(a) {
        Some(0) => 1, Some(1..=9) => 2, Some(10..=24) => 3, Some(25..=49) => 4,
        Some(50..=74) => 5, Some(75..=99) => 6, Some(_) => 7, None => 8,
    }
}

fn clear_times() {
    NOTED.store(0,Relaxed);
    HANDOFF.store(0,Relaxed);
    CLOCKED.store(false,Relaxed);
    LAST.store(0,Relaxed);
    WHEN.store(0,Relaxed);
    END.store(0,Relaxed);
    SAMPLE_CLOCKED.store(false,Relaxed);
    SAMPLE_AT.store(0,Relaxed);
}

fn seal(reason: u8) {
    if ROUTE.load(Relaxed) != 0 {
        PRE.store(bucket(LAST.load(Relaxed),WHEN.load(Relaxed)),Relaxed);
    }
    clear_times();
    FAILURE.store(reason,Relaxed);
}

fn open() -> bool { OP.load(Relaxed) != 0 && FAILURE.load(Relaxed) == 0 }

// Only the authorized mount worker's existing TICKS. A successful BIND
// and its return clock cannot be evidence about observation number one.
pub(crate) fn clock(now: u64) {
    if !open() { return; }
    #[cfg(os_installed_mount_periodic_trace)]
    if OP.load(Relaxed) == PERIODIC { return; }
    if STEP.load(Relaxed) == REPLY {
        if now < LAST.load(Relaxed) || now >= END.load(Relaxed) { seal(3); return; }
        let bind = OP.load(Relaxed) == 1;
        clear_times();
        STEP.store(0,Relaxed);
        ROUTE.store(0,Relaxed);
        IO.store(0,Relaxed);
        POST.store(0,Relaxed);
        TO_TURN.store(0,Relaxed);
        TO_CHECK.store(0,Relaxed);
        PENDING_SPAN.store(0,Relaxed);
        for field in [&TO_SAMPLE,&FROM_SAMPLE,&SAMPLE_END] { field.store(0,Relaxed); }
        OP.store(if bind { 2 } else { AFTER_FIRST_READ },Relaxed);
        return;
    }
    if STEP.load(Relaxed) == 0 {
        LAST.store(now,Relaxed);
        CLOCKED.store(true,Relaxed);
    }
}

pub(crate) fn admit(bind: bool, now: u64, end: u64) {
    if !open() || STEP.load(Relaxed) != 0 || bind != (OP.load(Relaxed) == 1) { return; }
    #[cfg(os_installed_mount_periodic_trace)]
    if OP.load(Relaxed) == PERIODIC {
        LAST.store(now,Relaxed);
        END.store(end,Relaxed);
        STEP.store(ADMISSION,Relaxed);
        return;
    }
    let spent = if CLOCKED.load(Relaxed) { bucket(LAST.load(Relaxed),now) } else { 0 };
    SPENT.store(spent,Relaxed);
    LAST.store(now,Relaxed);
    END.store(end,Relaxed);
    STEP.store(ADMISSION,Relaxed);
}
// Lives on the exact queued Exchange. A reused slot starts Untracked.
// No process identity or serial is kept separately from the real ticket.
#[derive(Clone, Copy)]
pub(crate) enum Turn { Untracked, Waiting, Missing, At(u64), Uncertain, First(u64) }

pub(crate) fn queued() -> Turn {
    if !open() || STEP.load(Relaxed) != ADMISSION { return Turn::Untracked; }
    STEP.store(SLOT,Relaxed);
    Turn::Waiting
}

// One cooperative console pass spends its observation even if an older
// ticket wins, no request is selected, or acquiring the guard fails.
// A dispatch on yield or exit has no PARKED sample. Never infer its time.
pub(crate) fn take_turn() -> Turn {
    if STEP.load(Relaxed) != PARK || !open() { return Turn::Missing; }
    let noted = NOTED.load(Relaxed);
    if noted == 0 { return Turn::Missing; }
    let at = HANDOFF.load(Relaxed);
    HANDOFF.store(0,Relaxed);
    NOTED.store(0,Relaxed);
    if noted == 1 { Turn::At(at) } else { Turn::Uncertain }
}

impl Turn {
    // Both existing pending clocks on the very same selected 184-byte
    // ticket. Capture the second even at expiry. No sample is assumed
    // if either clock was skipped; the interval is not pure device time.
    pub(crate) fn pending(&mut self, now: u64) {
        if !open() || OP.load(Relaxed) != 2 { return; }
        match (STEP.load(Relaxed), *self) {
            (FIRST, Turn::At(_) | Turn::Missing) if now < END.load(Relaxed) =>
                *self = Turn::First(now),
            (SECOND, Turn::First(at)) => {
                PENDING_SPAN.store(bucket(at,now),Relaxed);
                // Optional clock already contained in the successful mount
                // sample. Only this selected first READ can join it to the
                // two pending snapshots. Never classify a missing or inverted
                // value as either side of the old deadline.
                let end = END.load(Relaxed);
                if now >= end && SAMPLE_CLOCKED.load(Relaxed) {
                    SAMPLE_CLOCKED.store(false,Relaxed);
                    let sample = SAMPLE_AT.load(Relaxed);
                    if at <= sample && sample <= now {
                        TO_SAMPLE.store(bucket(at,sample),Relaxed);
                        FROM_SAMPLE.store(bucket(sample,now),Relaxed);
                        SAMPLE_END.store(if sample < end { 1 } else { 2 },Relaxed);
                    }
                }
            }
            _ => (),
        }
    }

    pub(crate) fn select(&mut self, sample: Turn) {
        *self = match *self {
            Turn::Untracked => Turn::Untracked,
            Turn::Waiting => sample,
            _ => Turn::Uncertain,
        };
    }
}

// Single guard: no other PARKED dispatch between slot.replace and park.
// IRQs masked here: only latch existing values, no work on a tick or yield.
#[no_mangle]
pub extern "C" fn os_installed_mount_park_v1(now: u64, console: bool) {
    if STEP.load(Relaxed) == SLOT && FAILURE.load(Relaxed) == 0 {
        WHEN.store(now,Relaxed);
        ROUTE.store(if console { 1 } else { 2 },Relaxed);
        STEP.store(PARK,Relaxed);
    }
    // Existing PARKED callback only. The first dispatch may go to another
    // worker whose own subsequent park then transfers to the console.
    if STEP.load(Relaxed) == PARK && open() {
        if NOTED.load(Relaxed) != 0 {
            NOTED.store(2,Relaxed); // missed consumption: no reliable split
        } else if console {
            HANDOFF.store(now,Relaxed);
            NOTED.store(1,Relaxed); // zero is a real sample
        }
    }
}
pub(crate) fn another() {
    if STEP.load(Relaxed) == PARK && open() { ROUTE.store(ROUTE.load(Relaxed) | 4,Relaxed); }
}
pub(crate) fn checking() {
    if !open() { return; }
    match STEP.load(Relaxed) {
        #[cfg(os_installed_mount_periodic_trace)]
        ADMISSION | SLOT if OP.load(Relaxed) == PERIODIC => STEP.store(FIRST,Relaxed),
        PARK => STEP.store(FIRST,Relaxed),
        SAMPLE => STEP.store(SECOND,Relaxed),
        _ => (),
    }
}
pub(crate) fn checked(now: u64, turn: Turn) {
    if !open() { return; }
    let passed = now < END.load(Relaxed);
    match STEP.load(Relaxed) {
        FIRST => {
            #[cfg(os_installed_mount_periodic_trace)]
            if OP.load(Relaxed) == PERIODIC && ROUTE.load(Relaxed) == 0 {
                if passed { STEP.store(APPROVE,Relaxed); }
                return;
            }
            let parked = WHEN.load(Relaxed);
            POST.store(bucket(parked,now),Relaxed);
            let (to_turn, to_check) = match turn {
                Turn::At(t) if parked <= t && t <= now => (bucket(parked,t),bucket(t,now)),
                Turn::At(_) => (8,8),
                Turn::Missing => (0,0),
                _ => (9,9),
            };
            TO_TURN.store(to_turn,Relaxed);
            TO_CHECK.store(to_check,Relaxed);
            if passed { STEP.store(APPROVE,Relaxed); }
        }
        SECOND if passed => STEP.store(APPLY,Relaxed),
        _ => (),
    }
}
#[no_mangle]
pub extern "C" fn os_installed_mount_sample_v1(notice: u8, valid: bool, tick: u64) {
    if open() && STEP.load(Relaxed) == APPROVE {
        let io = match notice {
            1 | 2 => notice + 2 * valid as u8,
            _ => 5 + valid as u8, // unknown, not negative
        };
        IO.store(io,Relaxed);
        if OP.load(Relaxed) == 2 && valid {
            SAMPLE_AT.store(tick,Relaxed);
            SAMPLE_CLOCKED.store(true,Relaxed);
        }
        STEP.store(SAMPLE,Relaxed);
    }
}
// Called only after the broker's synchronous periodic sample returns.
#[cfg(os_installed_mount_periodic_trace)]
#[no_mangle]
pub extern "C" fn os_installed_mount_periodic_sampled_v1() {
    if OP.load(Relaxed) == PERIODIC && open() && STEP.load(Relaxed) == APPROVE {
        STEP.store(SAMPLE,Relaxed);
    }
}

pub(crate) fn returned(status: u64) {
    if !open() || STEP.load(Relaxed) == 0 { return; }
    #[cfg(os_installed_mount_periodic_trace)]
    if OP.load(Relaxed) == PERIODIC {
        if status == u64::from(crate::native_values::wire::TIMEOUT) { seal(1); }
        else {
            clear_times();
            for field in [&ROUTE,&PRE,&POST,&TO_TURN,&TO_CHECK] { field.store(0,Relaxed); }
            STEP.store(0,Relaxed);
        }
        return;
    }
    if status == 0 { STEP.store(REPLY,Relaxed); }
    else { seal(if status == u64::from(crate::native_values::wire::TIMEOUT) { 1 } else { 2 }); }
}

// The boot entry is the only caller, after a failed init and complete drain.
#[no_mangle]
pub extern "C" fn os_installed_mount_failure_v1() {
    use core::ffi::c_char;
    extern "C" {
        fn os_log(message: *const c_char);
        fn os_log_uint(n: u64);
        fn os_log_char(c: c_char);
    }
    let replies = REPLIES.swap(0,Relaxed);
    if replies != 0 {
        unsafe {
            os_log(c"INSTALLED QA: mount replies ".as_ptr());
            os_log_uint(u64::from(replies));
            os_log_char(b'\n' as c_char);
        }
    }
    if OP.load(Relaxed) == 0 || STEP.load(Relaxed) == 0 { clear_times(); return; }
    #[cfg(os_installed_mount_periodic_trace)]
    if OP.load(Relaxed) == PERIODIC {
        if FAILURE.load(Relaxed) == 1 {
            let step = match STEP.load(Relaxed) {
                step @ (ADMISSION | FIRST | APPROVE | SECOND | APPLY) => step,
                _ => 0,
            };
            unsafe {
                os_log(c"INSTALLED QA: periodic mount timeout ".as_ptr());
                os_log_uint(u64::from(step));
                os_log_char(b'\n' as c_char);
                if POST.load(Relaxed) != 0 {
                    os_log(c"INSTALLED QA: periodic mount split".as_ptr());
                    for field in [&ROUTE,&TO_TURN,&TO_CHECK] {
                        os_log_char(b' ' as c_char);
                        os_log_uint(u64::from(field.load(Relaxed)));
                    }
                    os_log_char(b'\n' as c_char);
                }
            }
        }
        OP.store(0,Relaxed);
        clear_times();
        return;
    }
    if open() { seal(4); }
    unsafe {
        os_log(c"INSTALLED QA: first mount".as_ptr());
        for field in [&OP,&FAILURE,&STEP,&ROUTE,&IO,&SPENT,&PRE,&POST] {
            os_log_char(b' ' as c_char);
            os_log_uint(u64::from(field.load(Relaxed)));
        }
        os_log_char(b'\n' as c_char);
        if POST.load(Relaxed) != 0 {
            os_log(c"INSTALLED QA: mount split".as_ptr());
            for field in [&TO_TURN,&TO_CHECK] {
                os_log_char(b' ' as c_char);
                os_log_uint(u64::from(field.load(Relaxed)));
            }
            os_log_char(b'\n' as c_char);
        }
        let span = PENDING_SPAN.load(Relaxed);
        if OP.load(Relaxed) == 2 && span != 0 {
            os_log(c"INSTALLED QA: mount pending ".as_ptr());
            os_log_uint(u64::from(span));
            os_log_char(b'\n' as c_char);
            if FAILURE.load(Relaxed) == 1 && STEP.load(Relaxed) == SECOND &&
               SAMPLE_END.load(Relaxed) != 0 {
                os_log(c"INSTALLED QA: mount sample split".as_ptr());
                for field in [&TO_SAMPLE,&FROM_SAMPLE,&SAMPLE_END] {
                    os_log_char(b' ' as c_char);
                    os_log_uint(u64::from(field.load(Relaxed)));
                }
                os_log_char(b'\n' as c_char);
            }
        }
    }
    OP.store(0,Relaxed);
}
