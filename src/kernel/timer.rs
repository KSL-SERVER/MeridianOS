#![no_std]

// Single-BSP scheduler infrastructure. Nothing here runs on the IRQ path.
// See include/os/timer.h for ownership, lifetime and callback requirements.
use core::{cell::UnsafeCell, ffi::c_void, ptr};

const CAPACITY: usize = 32;
const PARK_TIMEOUT: u32 = 2;

extern "C" {
    fn os_clock_monotonic_ns_v1() -> u64;
    fn os_clock_resolution_ns_v1() -> u64;
    fn os_clock_deadline_tick_v1(ns: u64, out: *mut u64) -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_scheduler_service_context_v1() -> bool;
    #[cfg(os_worker_events)]
    fn os_event_worker_publish_v1() -> bool;
    fn os_thread_park_v1(queue: *const c_void, deadline: u64) -> u32;
}

#[repr(C)]
pub struct Info {
    resolution_ns: u64,
    flags: u32,
    capacity: u32,
    pending: u32,
    running: u32,
}
const _: () = assert!(core::mem::size_of::<Info>() == 24);

// Cancel and reschedule share the same arbitration and numeric results.
// Changed means withdrawal only for cancel.
#[repr(C)]
pub enum Change {
    Invalid,
    Changed,
    Running,
    NotFound,
}

type Work = unsafe extern "C" fn(*mut c_void, u64);

#[derive(Clone, Copy)]
struct Entry {
    owner: *mut c_void,
    token: u64,
    deadline: u64,
    work: Option<Work>,
}

const EMPTY: Entry = Entry { owner: ptr::null_mut(), token: 0, deadline: 0, work: None };

struct Queue {
    slots: [Entry; CAPACITY],
    issued: u64,
    pending: u32,
    running: Entry,
}

struct Bsp(UnsafeCell<Queue>);
// SAFETY: only guarded() accesses the cell, with BSP dispatch suppressed.
// IRQs cannot enter the guard. No borrow survives dispatch or a callback.
unsafe impl Sync for Bsp {}
static BSP: Bsp = Bsp(UnsafeCell::new(Queue {
    slots: [EMPTY; CAPACITY],
    issued: 0,
    pending: 0,
    running: EMPTY,
}));

fn guarded<T>(f: impl FnOnce(&mut Queue) -> T) -> Option<T> {
    unsafe {
        if !os_preempt_disable_v1() {
            return None;
        }
        let result = f(&mut *BSP.0.get());
        os_preempt_enable_v1();
        Some(result)
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_timer_query_v1(out: *mut Info) -> bool {
    if out.is_null() || !out.is_aligned() {
        return false;
    }
    guarded(|q| {
        let resolution_ns = os_clock_resolution_ns_v1();
        if resolution_ns == u64::MAX {
            return false;
        }
        out.write(Info {
            resolution_ns,
            flags: 0,
            capacity: CAPACITY as u32,
            pending: q.pending,
            running: u32::from(q.running.token != 0),
        });
        true
    }).unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn os_timer_sleep_until_ns_v1(ns: u64) -> bool {
    // Never block the callback pump on its own behalf.
    if os_scheduler_service_context_v1() && !guarded(|q| q.running.token == 0).unwrap_or(false) {
        return false;
    }
    let mut tick = 0;
    if !os_clock_deadline_tick_v1(ns, &mut tick) || !os_preempt_disable_v1() {
        return false;
    }
    // A private queue address stays on this stack throughout park. The
    // scheduler checks for expiry atomically, including already-due times.
    let mut key = 0u8;
    let result = os_thread_park_v1(ptr::addr_of_mut!(key).cast(), tick);
    os_preempt_enable_v1();
    result == PARK_TIMEOUT
}

#[no_mangle]
pub unsafe extern "C" fn os_timer_arm_v1(owner: *mut c_void, ns: u64, work: Option<Work>) -> u64 {
    if owner.is_null() || work.is_none() {
        return 0;
    }
    guarded(|q| {
        // Reject deadlines unreachable by the counter, just as park does.
        let mut tick = 0;
        if !os_clock_deadline_tick_v1(ns, &mut tick) {
            return None;
        }
        let token = q.issued.checked_add(1)?;
        // With n pending entries the first vacancy must be in the first
        // n+1 slots. At capacity get_mut fails without scanning the table.
        let candidates = q.slots.get_mut(..=q.pending as usize)?;
        let slot = candidates.iter_mut().find(|s| s.token == 0)?;
        // A callback repeatedly rearming with a date in the past cannot
        // jump ahead of already-due work, even when it reuses slot zero.
        let deadline = ns.max(os_clock_monotonic_ns_v1());
        *slot = Entry { owner, token, deadline, work };
        q.issued = token;
        q.pending += 1;
        Some(token)
    }).flatten().unwrap_or(0)
}

// Keep one copy of the guarded lookup in both boot images.
#[inline(never)]
fn change(owner: *mut c_void, token: u64, deadline: Option<u64>) -> Change {
    if owner.is_null() || token == 0 {
        return Change::Invalid;
    }
    guarded(|q| {
        if q.running.token == token && q.running.owner == owner {
            return Change::Running;
        }
        let Some(slot) = q.slots.iter_mut().find(|s| s.token == token && s.owner == owner)
            else { return Change::NotFound };
        if let Some(ns) = deadline {
            // The token remains the original FIFO tie-breaker. A failed
            // conversion leaves the old deadline (even an overdue one) live.
            let mut tick = 0;
            if !unsafe { os_clock_deadline_tick_v1(ns, &mut tick) } {
                return Change::Invalid;
            }
            slot.deadline = ns.max(unsafe { os_clock_monotonic_ns_v1() });
        } else {
            *slot = EMPTY;
            q.pending -= 1;
        }
        Change::Changed
    }).unwrap_or(Change::Invalid)
}

#[no_mangle]
pub extern "C" fn os_timer_cancel_v1(owner: *mut c_void, token: u64) -> Change {
    change(owner, token, None)
}

#[no_mangle]
pub extern "C" fn os_timer_reschedule_v1(owner: *mut c_void, token: u64, ns: u64) -> Change {
    change(owner, token, Some(ns))
}

#[no_mangle]
pub unsafe extern "C" fn os_timer_poll_v1() -> bool {
    if !os_scheduler_service_context_v1() {
        return false;
    }
    // Reuse the existing interruptible console pump, without arming a
    // timer for worker exit or registering any callback with the scheduler.
    #[cfg(os_worker_events)]
    let notified = os_event_worker_publish_v1();
    #[cfg(not(os_worker_events))]
    let notified = false;
    let Some((owner, token, work)) = guarded(|q| {
        if q.pending == 0 || q.running.token != 0 {
            return None;
        }
        let now = os_clock_monotonic_ns_v1();
        if now == u64::MAX {
            return None;
        }
        let slot = q.slots.iter_mut().filter(|s| s.token != 0 && s.deadline <= now)
            .min_by_key(|s| (s.deadline, s.token))?;
        let work = slot.work?;
        // Dispatch wins here. Pin the owner separately so that even a
        // formerly full table has room to rearm during this callback.
        q.running = *slot;
        *slot = EMPTY;
        q.pending -= 1;
        Some((q.running.owner, q.running.token, work))
    }).flatten() else { return notified };

    work(owner, token);
    guarded(|q| q.running = EMPTY).is_some() || notified
}
