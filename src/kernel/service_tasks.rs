// Private S3-INIT bridge for trusted kernel process tasks. One console
// controller, independent of externally claimable service_order sessions.
// No boot caller, ELF execution, worker launch policy or implicit restart.
use super::{calculate, Claim, Proposal, Session, Submission, View, NO_SESSION, NONE,
            BAD_PLAN, BLOCKED, BUSY, CONTEXT, DRAINING, EMPTY, HEALTHY, INVALID,
            LIMIT, OK, START, STARTING, STOP, STOP_BLOCKED};
use core::{cell::UnsafeCell, ffi::c_void, mem::size_of};

const CAP: usize = 4; // Same upper bound as process.rs; no slot reservation.
const READY: u32 = 2;
const DEPARTED: u32 = 3;
const PENDING: u32 = 7;
const RETRY: u32 = 10;
const EARLY_EXIT: u32 = 0x10000; // not a process status/exit value
const POLL: u32 = 0;
const CANCEL: u32 = 1;
const RETRY_STOP: u32 = 2;

type Entry = unsafe extern "C" fn() -> u32;
#[repr(C)]
struct Spawn { pid: u64, status: u32, reserved: u32 }
#[repr(C)]
struct Wait { status: u32, reason: u32, value: u32, reserved: u32 }
#[repr(C)]
#[derive(Default)]
pub struct Event {
    pid: u64, status: u32, id: u32, action: u32, process: u32, reason: u32, value: u32,
}
#[repr(C)]
pub struct Snapshot { order: View, held: u64, lost: u32, next: u32 }
const _: () = assert!(size_of::<Spawn>() == 16 && size_of::<Wait>() == 16 &&
                     size_of::<Event>() == 32 && size_of::<Snapshot>() == 96);

extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
    fn os_process_service_spawn_v1(owner: *const c_void, data: *const u8, bytes: usize,
                                   entry: Option<Entry>) -> Spawn;
    fn os_process_service_state_v1(owner: *const c_void, pid: u64, stop: bool) -> u32;
    fn os_process_service_wait_v1(owner: *const c_void, pid: u64) -> Wait;
}

struct Controller { order: Session, pids: [u64; CAP], lost: u32 }
struct Console(UnsafeCell<Controller>);
// SAFETY: only the permanent cooperative console, outside IRQ and any
// preemption guard. No dispatch, blocking wait, callbacks or recursion in
// these calls. Workers signal readiness/observe stop in process.rs only.
unsafe impl Sync for Console {}
static CONSOLE: Console = Console(UnsafeCell::new(Controller {
    order: NO_SESSION, pids: [0; CAP], lost: 0,
}));
static KEYS: [u8; CAP] = [0; CAP];
fn key(i: usize) -> *const c_void { KEYS.as_ptr().wrapping_add(i).cast() }

fn console<T>(f: impl FnOnce(&mut Controller) -> Result<T, u32>) -> Result<T, u32> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(CONTEXT); }
    f(unsafe { &mut *CONSOLE.0.get() })
}

impl Controller {
    fn held(&self) -> u64 {
        let o = &self.order;
        let index = match o.inflight.action {
            START => Some(o.started),
            STOP => o.started.checked_sub(1),
            _ if o.phase == STOP_BLOCKED => o.started.checked_sub(1),
            _ => None,
        };
        index.and_then(|i| self.pids.get(i as usize)).copied().unwrap_or(0)
    }

    fn next(&self) -> u32 {
        let o = &self.order;
        if o.phase != STARTING || o.inflight != NONE { return 0; }
        o.plan.start.get(o.started as usize).map_or(0, |s| s.id)
    }

    // Do not admit more starts or promote a pending start to healthy
    // after losing a prerequisite, even before the departed FIFO runs.
    // Preserve the first lost ID and the original reverse cleanup order.
    fn refresh(&mut self, run: u64) -> Result<(), u32> {
        let o = self.order.for_run(run)?;
        if matches!(o.phase, STARTING | HEALTHY) {
            for (i, (&pid, step)) in self.pids.iter().zip(&o.plan.start)
                                            .take(o.started as usize).enumerate() {
                match unsafe { os_process_service_state_v1(key(i), pid, false) } {
                    READY => continue,
                    DEPARTED => {
                        self.lost = step.id;
                        o.cancel()?;
                        break;
                    }
                    _ => return Err(INVALID),
                }
            }
        }
        Ok(())
    }

    fn advance(&mut self, run: u64, command: u32, retry_pid: u64) -> Result<Event, u32> {
        if !matches!(command, POLL | CANCEL | RETRY_STOP) || (command == RETRY_STOP) != (retry_pid != 0) {
            return Err(INVALID);
        }
        if command == RETRY_STOP {
            self.order.for_run(run)?;
            if self.order.phase != STOP_BLOCKED { return Err(EMPTY); }
            if retry_pid != self.held() { return Err(super::STALE); }
        }
        self.refresh(run)?;
        let o = &mut self.order;
        match command {
            CANCEL => {
                o.cancel()?;
                if o.phase == super::DRAINED { return Ok(Event::default()); }
            }
            RETRY_STOP => o.phase = DRAINING,
            _ => (),
        }
        if o.phase == STOP_BLOCKED { return Err(BLOCKED); }
        if o.inflight == NONE {
            if o.phase != DRAINING { return Err(EMPTY); }
            o.claim()?;
        }
        let r = o.inflight;
        let i = if r.action == START { o.started } else { o.started.checked_sub(1).ok_or(INVALID)? };
        let i = i as usize;
        let slot = self.pids.get_mut(i).ok_or(INVALID)?;
        let mut e = Event { id: r.id, action: r.action, pid: *slot, ..Event::default() };
        let state = unsafe { os_process_service_state_v1(key(i), *slot, o.phase == DRAINING) };
        if state == 0 { return Err(INVALID); }
        if state == READY && r.action == START {
            // An already signalled, still-live start during cancellation
            // obliges us to stop it; Session::report won't declare health.
            o.report(r, OK)?;
        } else if state != DEPARTED {
            e.process = PENDING; // stop requested is not a termination
        } else {
            let result = unsafe { os_process_service_wait_v1(key(i), *slot) };
            e.process = result.status;
            if result.status == OK {
                e.reason = result.reason;
                e.value = result.value;
                *slot = 0;
                // Even a zero return before confirmation is a failed
                // start. A stop means *collected*, not successful exit.
                o.report(r, if r.action == START { EARLY_EXIT } else { OK })?;
            } else if result.status == RETRY && r.action == STOP {
                o.report(r, RETRY)?;
            }
            // PENDING (not detached) or unresolved START cleanup retains
            // both the process and the exact ticket; never skip to a parent.
        }
        Ok(e)
    }
}

#[no_mangle]
pub extern "C" fn os_service_tasks_submit_v1(proposal: Proposal) -> Submission {
    console(|c| {
        if !c.order.available() { return Err(BUSY); }
        let plan = match calculate(&proposal) {
            Ok(p) => p,
            Err(e) => return Ok(Submission { run: 0, status: BAD_PLAN, plan_status: e.status,
                                             service: e.service, dependency: e.dependency }),
        };
        if plan.count == 0 { return Err(INVALID); }
        if plan.count as usize > CAP { return Err(LIMIT); }
        let run = c.order.run.checked_add(1).ok_or(LIMIT)?;
        c.order.begin(run, plan);
        c.lost = 0;
        Ok(Submission { run, status: OK, plan_status: 0, service: 0, dependency: 0 })
    }).unwrap_or_else(|status| Submission { run: 0, status, plan_status: 0, service: 0, dependency: 0 })
}

// SAFETY: same permanent trusted kernel entry and immutable span as
// os_process_spawn_v1. Never choose an entry by name or by ELF address.
#[no_mangle]
pub unsafe extern "C" fn os_service_tasks_launch_v1(run: u64, id: u32, data: *const u8,
                                                     bytes: usize, entry: Option<Entry>) -> Event {
    console(|c| {
        c.refresh(run)?;
        if c.order.inflight != NONE { return Err(BUSY); }
        if c.order.phase != STARTING { return Err(EMPTY); }
        if id == 0 || id != c.next() { return Err(INVALID); }
        let i = c.order.started as usize;
        let slot = c.pids.get_mut(i).ok_or(INVALID)?;
        let Claim { receipt, .. } = c.order.claim()?;
        let result = os_process_service_spawn_v1(key(i), data, bytes, entry);
        if result.status == OK { *slot = result.pid; }
        else { c.order.report(receipt, result.status)?; }
        Ok(Event { pid: result.pid, id, action: START, process: result.status, ..Event::default() })
    }).unwrap_or_else(|status| Event { status, ..Event::default() })
}

#[no_mangle]
pub extern "C" fn os_service_tasks_advance_v1(run: u64, command: u32, retry_pid: u64) -> Event {
    console(|c| c.advance(run, command, retry_pid))
        .unwrap_or_else(|status| Event { status, ..Event::default() })
}

#[no_mangle]
pub extern "C" fn os_service_tasks_view_v1(run: u64) -> Snapshot {
    console(|c| {
        c.order.for_run(run)?;
        Ok(Snapshot { order: c.order.view(OK), held: c.held(), lost: c.lost, next: c.next() })
    }).unwrap_or_else(|status| Snapshot { order: NO_SESSION.view(status), held: 0, lost: 0, next: 0 })
}
