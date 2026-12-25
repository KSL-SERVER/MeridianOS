#![no_std]

// See include/os/event_set.h for trusted-caller and publication contracts.
use core::{cell::UnsafeCell, ffi::c_void, mem::size_of, ptr};

const SETS: usize = 4;
const SOURCES: usize = 8;
const COMPLETIONS: usize = 8;
const READABLE: u32 = 1;
const WRITABLE: u32 = 2;
const READY_MASK: u32 = READABLE | WRITABLE;
const SOURCE_TIMER: u32 = 1;
#[cfg(os_pty_events)]
const SOURCE_PTY: u32 = 2;
#[cfg(os_pipe_fd_events)]
const SOURCE_PIPE_FD: u32 = 3;
#[cfg(any(os_pty_events, os_pipe_fd_events))]
const PROVIDER_EOF: u32 = READABLE | 4;
#[cfg(os_config_events)]
const SOURCE_CONFIG: u32 = 4;
#[cfg(os_ramfs_notify)]
const SOURCE_RAMFS: u32 = 5;
#[cfg(os_worker_events)]
const SOURCE_WORKER: u32 = 6;
#[cfg(os_pty_writable)]
const SOURCE_PTY_WRITE: u32 = 7;
#[cfg(os_pipe_fd_writable)]
const SOURCE_PIPE_FD_WRITE: u32 = 8;
#[cfg(os_ipc_events)]
const SOURCE_IPC: u32 = 9;
#[cfg(os_ipc_writable)]
const SOURCE_IPC_WRITE: u32 = 10;
#[cfg(os_mem_pressure_events)]
const SOURCE_MEM_PRESSURE: u32 = 11;
#[cfg(os_mem_pressure_events)]
const PRESSURE_INTERVAL: u64 = 100_000_000;
#[cfg(any(os_pty_events, os_pipe_fd_events, os_config_events, os_ramfs_notify, os_ipc_events, os_mem_pressure_events))]
const PROVIDER_CLOSED: u32 = 8;

const OK: u32 = 0;
const CONTEXT: u32 = 1;
const INVALID: u32 = 2;
const STALE: u32 = 3;
const DENIED: u32 = 4;
const LIMIT: u32 = 5;
const FULL: u32 = 6;
const EMPTY: u32 = 7;
const TIMEOUT: u32 = 8;
const BUSY: u32 = 9;
const CANCELLED: u32 = 10;
const CLOSED: u32 = 11;

const PARK_WAKE: u32 = 1;
const PARK_TIMEOUT: u32 = 2;
const PARK_CANCEL: u32 = 3;

const TIMER_INVALID: u32 = 0;
const TIMER_RESCHEDULED: u32 = 1;
const TIMER_RESCHEDULE_RUNNING: u32 = 2;
const TIMER_RESCHEDULE_NOT_FOUND: u32 = 3;

type TimerWork = unsafe extern "C" fn(*mut c_void, u64);

extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_ticks() -> u64;
    fn os_scheduler_service_context_v1() -> bool;
    fn os_thread_current_v1() -> u64;
    fn os_thread_can_park_v1() -> bool;
    fn os_thread_park_v1(queue: *const c_void, deadline: u64) -> u32;
    fn os_thread_wake_v1(thread: u64, queue: *const c_void, cancel: bool) -> bool;
    fn os_clock_deadline_tick_v1(ns: u64, out: *mut u64) -> bool;
    fn os_timer_arm_v1(owner: *mut c_void, ns: u64, work: Option<TimerWork>) -> u64;
    fn os_timer_cancel_v1(owner: *mut c_void, token: u64) -> u32;
    fn os_timer_reschedule_v1(owner: *mut c_void, token: u64, ns: u64) -> u32;
    #[cfg(os_mem_pressure_events)]
    fn os_pages_free() -> u64;
    #[cfg(os_mem_pressure_events)]
    fn os_pages_total() -> u64;
    #[cfg(os_mem_pressure_events)]
    fn os_clock_monotonic_ns_v1() -> u64;
    #[cfg(os_worker_events)]
    fn os_scheduler_worker_notice_arm_v1(thread: u64) -> u32;
    #[cfg(os_worker_events)]
    fn os_scheduler_worker_notice_withdraw_v1(thread: u64);
    #[cfg(os_worker_events)]
    fn os_scheduler_worker_notice_pending_v1() -> u64;
}

#[repr(C)]
pub struct Token { token: u64, status: u32, reserved: u32 }
impl Token {
    fn from(result: Result<u64, u32>) -> Self {
        match result {
            Ok(token) => Self { token, status: OK, reserved: 0 },
            Err(status) => Self { token: 0, status, reserved: 0 },
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Ready { source: u64, flags: u32, reserved: u32 }
const NOT_READY: Ready = Ready { source: 0, flags: 0, reserved: 0 };

#[repr(C)]
#[derive(Clone, Copy)]
struct Completion { source: u64, request: u64, code: u32, reserved: u32 }
const NO_COMPLETION: Completion = Completion { source: 0, request: 0, code: 0, reserved: 0 };

// Occupied slots form one logical interval [head, head + len), wrapped
// modulo COMPLETIONS. Only removal of a source needs to walk that interval.
#[derive(Clone, Copy)]
struct CompletionQueue {
    slots: [Completion; COMPLETIONS],
    head: usize,
    len: usize,
}
const NO_QUEUE: CompletionQueue =
    CompletionQueue { slots: [NO_COMPLETION; COMPLETIONS], head: 0, len: 0 };

impl CompletionQueue {
    fn push(&mut self, item: Completion) -> Result<(), u32> {
        if self.len == COMPLETIONS { return Err(FULL); }
        self.slots[(self.head + self.len) % COMPLETIONS] = item;
        self.len += 1;
        Ok(())
    }

    fn pop(&mut self) -> Completion {
        if self.len == 0 { return NO_COMPLETION; }
        let item = core::mem::replace(&mut self.slots[self.head % COMPLETIONS], NO_COMPLETION);
        self.head = (self.head + 1) % COMPLETIONS;
        self.len -= 1;
        item
    }

    fn purge(&mut self, retired: u64) {
        // Compact toward the logical head. A moved entry only overwrites
        // an earlier slot already examined, even across physical wrap.
        let mut kept = 0;
        for offset in 0..self.len {
            let from = (self.head + offset) % COMPLETIONS;
            let item = self.slots[from];
            if item.source == retired {
                self.slots[from] = NO_COMPLETION;
            } else {
                if kept != offset {
                    self.slots[(self.head + kept) % COMPLETIONS] = item;
                    self.slots[from] = NO_COMPLETION;
                }
                kept += 1;
            }
        }
        self.len = kept;
    }
}

#[repr(C)]
pub struct Poll {
    status: u32,
    ready: u32,
    completion: Completion,
    sources: [Ready; SOURCES],
}
const _: () = assert!(size_of::<Token>() == 16 && size_of::<Ready>() == 16 &&
                      size_of::<Completion>() == 24 && size_of::<Poll>() == 160);

impl Poll {
    fn empty(status: u32) -> Self {
        Self { status, ready: 0, completion: NO_COMPLETION, sources: [NOT_READY; SOURCES] }
    }
}

#[derive(Clone, Copy)]
struct Source { producer: u64, timer: u64, ready: Ready, kind: u32 }
const NO_SOURCE: Source = Source { producer: 0, timer: 0, ready: NOT_READY, kind: 0 };

impl Source {
    fn cancel_timer(&self) -> Result<(), u32> {
        // With a permanent owner and nonzero token, INVALID can only mean
        // the timer guard could not nest. Keep the binding for a retry.
        // A running callback pins the service, not the slot; unlinking
        // still suffices to suppress delivery if dispatch already won.
        if self.timer != 0 && unsafe { os_timer_cancel_v1(timer_owner(), self.timer) } == TIMER_INVALID {
            return Err(CONTEXT);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Set {
    token: u64,
    owner: u64,
    waiter: u64,
    sources: [Source; SOURCES],
    completions: CompletionQueue,
}
const NO_SET: Set =
    Set { token: 0, owner: 0, waiter: 0, sources: [NO_SOURCE; SOURCES], completions: NO_QUEUE };

impl Set {
    fn own(&mut self, owner: u64) -> Result<&mut Self, u32> {
        if self.owner == owner { Ok(self) } else { Err(DENIED) }
    }

    fn source(&mut self, token: u64) -> Result<&mut Source, u32> {
        if token == 0 { return Err(INVALID); }
        self.sources.iter_mut().find(|s| s.ready.source == token).ok_or(STALE)
    }

    fn produced_by(&mut self, producer: u64, token: u64) -> Result<&mut Source, u32> {
        let s = self.source(token)?;
        if s.producer == producer { Ok(s) } else { Err(DENIED) }
    }

    fn wait_key(&self) -> *const c_void {
        // This field is in a fixed static slot, not in a moving queue.
        ptr::addr_of!(self.waiter).cast()
    }

    fn wake(&self, cancel: bool) -> bool {
        // The scheduler checks this exact thread and queue atomically and
        // never switches inside wake. The caller still holds the guard.
        self.waiter != 0 && unsafe { os_thread_wake_v1(self.waiter, self.wait_key(), cancel) }
    }

    fn poll(&mut self, deadline: u64) -> Poll {
        let mut result = Poll::empty(OK);
        for (out, src) in result.sources.iter_mut().zip(self.sources.iter().filter(
            |s| s.ready.flags != 0,
        )) {
            *out = src.ready;
            result.ready += 1;
        }
        result.completion = self.completions.pop();
        if result.completion.source == 0 && result.ready == 0 {
            result.status = if deadline != u64::MAX && unsafe { os_ticks() } >= deadline {
                TIMEOUT
            } else {
                EMPTY
            };
        }
        result
    }
}

#[cfg(os_worker_events)]
#[derive(Clone, Copy)]
struct WorkerWatch { set: u64, source: u64, thread: u64 }

#[cfg(os_worker_events)]
const NO_WORKER: WorkerWatch = WorkerWatch { set: 0, source: 0, thread: 0 };

#[cfg(os_mem_pressure_events)]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct PressureSample { generation: u64, free_pages: u64, status: u32, pressure: u32 }

#[cfg(os_mem_pressure_events)]
impl PressureSample {
    const fn empty(status: u32) -> Self {
        Self { generation: 0, free_pages: 0, status, pressure: 0 }
    }
}

#[cfg(os_mem_pressure_events)]
#[derive(Clone, Copy)]
struct PressureWatch { set: u64, source: u64, low: u64, high: u64, last: PressureSample }

#[cfg(os_mem_pressure_events)]
const NO_PRESSURE: PressureWatch =
    PressureWatch { set: 0, source: 0, low: 0, high: 0, last: PressureSample::empty(OK) };
#[cfg(os_mem_pressure_events)]
const _: () = assert!(size_of::<PressureSample>() == 24);

struct State {
    issued: u64,
    sets: [Set; SETS],
    #[cfg(os_worker_events)]
    worker: WorkerWatch,
    #[cfg(os_mem_pressure_events)]
    pressure: PressureWatch,
}
struct Service(UnsafeCell<State>);
// SAFETY: only the guarded BSP scheduler thread borrows this state. The
// borrow ends before releasing preemption; no IRQ or callback may enter it
// while borrowed, and nothing here invokes a user-supplied function.
unsafe impl Sync for Service {}
static SERVICE: Service = Service(UnsafeCell::new(State {
    issued: 0, sets: [NO_SET; SETS],
    #[cfg(os_worker_events)]
    worker: NO_WORKER,
    #[cfg(os_mem_pressure_events)]
    pressure: NO_PRESSURE,
}));

// Timer infrastructure retains this opaque owner through callback return.
// Its storage and callback code remain live for the whole boot, even when
// a binding is detached or replaced and cancellation loses to dispatch.
fn timer_owner() -> *mut c_void { ptr::addr_of!(SERVICE).cast_mut().cast() }

unsafe extern "C" fn timer_ready(owner: *mut c_void, timer: u64) {
    if owner != timer_owner() || !os_scheduler_service_context_v1() { return; }
    let _ = guarded(timer, |state| {
        for set in &mut state.sets {
            if let Some(source) = set.sources.iter_mut().find(|s| s.timer == timer) {
                // No future callback for this binding can match now. The
                // level remains readable until explicit take or removal.
                source.timer = 0;
                source.ready.flags = READABLE;
                set.wake(false);
                break;
            }
        }
        Ok(())
    });
}

fn with_guard<T>(identity: u64, f: impl FnOnce() -> Result<T, u32>) -> Result<T, u32> {
    if identity == 0 { return Err(INVALID); }
    unsafe {
        if !os_preempt_disable_v1() { return Err(CONTEXT); }
        let result = f();
        os_preempt_enable_v1();
        result
    }
}

fn guarded<T>(identity: u64, f: impl FnOnce(&mut State) -> Result<T, u32>) -> Result<T, u32> {
    with_guard(identity, || f(unsafe { &mut *SERVICE.0.get() }))
}

fn status(result: Result<(), u32>) -> u32 { result.err().unwrap_or(OK) }

impl State {
    fn set(&mut self, token: u64) -> Result<&mut Set, u32> {
        if token == 0 { return Err(INVALID); }
        self.sets.iter_mut().find(|set| set.token == token).ok_or(STALE)
    }

    // Share the bounded set/source scan between take and reschedule.
    #[inline(never)]
    fn timer_source(&mut self, owner: u64, set: u64, source: u64) -> Result<&mut Source, u32> {
        let slot = self.set(set)?.own(owner)?.source(source)?;
        if slot.kind != SOURCE_TIMER { return Err(INVALID); }
        Ok(slot)
    }

    #[cfg(os_mem_pressure_events)]
    fn detach_pressure(&mut self, set: u64, source: Option<u64>) {
        if self.pressure.set == set && source.is_none_or(|s| s == self.pressure.source) {
            self.pressure = NO_PRESSURE;
        }
    }

    #[cfg(os_worker_events)]
    fn detach_worker(&mut self, set: u64, source: Option<u64>) {
        if self.worker.set == set && source.is_none_or(|s| s == self.worker.source) {
            unsafe { os_scheduler_worker_notice_withdraw_v1(self.worker.thread); }
            self.worker = NO_WORKER;
        }
    }
}

#[no_mangle]
pub extern "C" fn os_event_open_v1(owner: u64) -> Token {
    Token::from(guarded(owner, |state| {
        let token = state.issued.checked_add(1).ok_or(LIMIT)?;
        let set = state.sets.iter_mut().find(|s| s.token == 0).ok_or(LIMIT)?;
        *set = Set { token, owner, ..NO_SET };
        state.issued = token;
        Ok(token)
    }))
}

#[no_mangle]
pub extern "C" fn os_event_close_v1(owner: u64, token: u64) -> u32 {
    status(guarded(owner, |state| {
        let set = state.set(token)?.own(owner)?;
        // The outer BSP guard fixes the nesting depth. If a nested guard
        // would overflow it fails on the first timer, before any mutation.
        for source in &set.sources { source.cancel_timer()?; }
        set.wake(true);
        *set = NO_SET;
        #[cfg(os_worker_events)]
        state.detach_worker(token, None);
        #[cfg(os_mem_pressure_events)]
        state.detach_pressure(token, None);
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn os_event_add_v1(owner: u64, set: u64, producer: u64) -> Token {
    Token::from(guarded(owner, |state| {
        if producer == 0 { return Err(INVALID); }
        let token = state.issued.checked_add(1).ok_or(LIMIT)?;
        let set = state.set(set)?.own(owner)?;
        let s = set.sources.iter_mut().find(|s| s.ready.source == 0).ok_or(LIMIT)?;
        *s = Source { producer, ready: Ready { source: token, ..NOT_READY }, ..NO_SOURCE };
        state.issued = token;
        Ok(token)
    }))
}

#[no_mangle]
pub extern "C" fn os_event_remove_v1(owner: u64, token: u64, source: u64) -> u32 {
    status(guarded(owner, |state| {
        let set = state.set(token)?.own(owner)?;
        let slot = set.source(source)?;
        slot.cancel_timer()?;
        *slot = NO_SOURCE;
        set.completions.purge(source);
        #[cfg(os_worker_events)]
        state.detach_worker(token, Some(source));
        #[cfg(os_mem_pressure_events)]
        state.detach_pressure(token, Some(source));
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn os_event_ready_v1(producer: u64, set: u64, source: u64, flags: u32) -> u32 {
    status(guarded(producer, |state| {
        if flags & !READY_MASK != 0 { return Err(INVALID); }
        let set = state.set(set)?;
        set.produced_by(producer, source)?.ready.flags = flags;
        if flags != 0 { set.wake(false); }
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn os_event_complete_v1(producer: u64, set: u64, source: u64,
                                       request: u64, code: u32) -> u32 {
    status(guarded(producer, |state| {
        if request == 0 { return Err(INVALID); }
        let set = state.set(set)?;
        set.produced_by(producer, source)?;
        set.completions.push(Completion { source, request, code, reserved: 0 })?;
        set.wake(false);
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn os_event_poll_v1(owner: u64, set: u64, deadline: u64) -> Poll {
    guarded(owner, |state| Ok(state.set(set)?.own(owner)?.poll(deadline))).unwrap_or_else(Poll::empty)
}

#[no_mangle]
pub extern "C" fn os_event_cancel_wait_v1(owner: u64, set: u64) -> u32 {
    status(guarded(owner, |state| {
        if state.set(set)?.own(owner)?.wake(true) { Ok(()) } else { Err(EMPTY) }
    }))
}

#[no_mangle]
pub extern "C" fn os_event_wait_v1(owner: u64, token: u64, deadline: u64) -> Poll {
    // A parked console would stop the timer/IRQ/TTY dispatch pump itself.
    if unsafe { os_scheduler_service_context_v1() } { return Poll::empty(CONTEXT); }
    with_guard(owner, || {
        // Park requires exactly the guard we just took, not an outer one.
        if !unsafe { os_thread_can_park_v1() } { return Err(CONTEXT); }
        let id = unsafe { os_thread_current_v1() };
        if id == 0 { return Err(CONTEXT); }
        loop {
            let key = {
                let set = unsafe { (&mut *SERVICE.0.get()).set(token)? }.own(owner)?;
                if set.waiter != 0 { return Err(BUSY); }
                let result = set.poll(deadline);
                if result.status != EMPTY { return Ok(result); }
                // Check, publish and park without dropping the same guard.
                set.waiter = id;
                set.wait_key()
            };
            // No Rust reference to the shared event tables survives this
            // call. Another thread can even close and reuse this slot.
            let reason = unsafe { os_thread_park_v1(key, deadline) };
            let set = unsafe { (&mut *SERVICE.0.get()).set(token) }.map_err(|_| CLOSED)?;
            set.waiter = 0;
            match reason {
                PARK_WAKE => {} // Recheck; it may have been drained or withdrawn.
                PARK_TIMEOUT => return Err(TIMEOUT),
                PARK_CANCEL => return Err(CANCELLED),
                _ => return Err(CONTEXT),
            }
        }
    }).unwrap_or_else(Poll::empty)
}

#[no_mangle]
pub extern "C" fn os_event_timer_arm_v1(owner: u64, set: u64, deadline_ns: u64) -> Token {
    Token::from(guarded(owner, |state| {
        let token = state.issued.checked_add(1).ok_or(LIMIT)?;
        let set = state.set(set)?.own(owner)?;
        let source = set.sources.iter_mut().find(|s| s.ready.source == 0).ok_or(LIMIT)?;
        let mut tick = 0;
        if !unsafe { os_clock_deadline_tick_v1(deadline_ns, &mut tick) } { return Err(INVALID); }
        // Arm uses a nested guard and never invokes its callback inline.
        // The outer event guard publishes the binding before it can run.
        let timer = unsafe { os_timer_arm_v1(timer_owner(), deadline_ns, Some(timer_ready)) };
        if timer == 0 { return Err(LIMIT); }
        *source = Source { timer, kind: SOURCE_TIMER, ready: Ready { source: token, ..NOT_READY }, ..NO_SOURCE };
        state.issued = token;
        Ok(token)
    }))
}

#[no_mangle]
pub extern "C" fn os_event_timer_reschedule_v1(owner: u64, set: u64, source: u64, ns: u64) -> u32 {
    status(guarded(owner, |state| {
        let slot = state.timer_source(owner, set, source)?;
        // Do not clear a delivered level or race a callback that won
        // dispatch but has not yet published it. No waiter is woken here.
        if slot.timer == 0 { return Err(BUSY); }
        match unsafe { os_timer_reschedule_v1(timer_owner(), slot.timer, ns) } {
            TIMER_RESCHEDULED => Ok(()),
            TIMER_RESCHEDULE_RUNNING => Err(BUSY),
            TIMER_RESCHEDULE_NOT_FOUND => Err(STALE),
            _ => Err(INVALID),
        }
    }))
}

#[no_mangle]
pub extern "C" fn os_event_timer_take_v1(owner: u64, set: u64, source: u64) -> u32 {
    status(guarded(owner, |state| {
        let source = state.timer_source(owner, set, source)?;
        if source.ready.flags == 0 { return Err(EMPTY); }
        // The timer has fired; taking consumes the level and releases this
        // one-shot source. It never had entries in the completion FIFO.
        *source = NO_SOURCE;
        Ok(())
    }))
}

#[cfg(os_mem_pressure_events)]
fn pressure_deadline() -> Result<u64, u32> {
    unsafe { os_clock_monotonic_ns_v1() }.checked_add(PRESSURE_INTERVAL)
        .filter(|&ns| ns != u64::MAX).ok_or(INVALID)
}

#[cfg(os_mem_pressure_events)]
unsafe extern "C" fn pressure_sample(owner: *mut c_void, timer: u64) {
    if owner != timer_owner() || !os_scheduler_service_context_v1() { return; }
    let _ = guarded(timer, |state| {
        let mut watch = state.pressure;
        if watch.set == 0 { return Err(STALE); }
        let set = state.set(watch.set)?;
        let source = set.source(watch.source)?;
        if source.kind != SOURCE_MEM_PRESSURE || source.timer != timer { return Err(STALE); }
        let free = os_pages_free();
        let now = if watch.last.pressure == 0 { free <= watch.low } else { free < watch.high };
        let changed = now != (watch.last.pressure != 0);
        let next = if changed && watch.last.generation == u64::MAX {
            0
        } else {
            pressure_deadline().ok().map_or(0, |ns| {
                os_timer_arm_v1(timer_owner(), ns, Some(pressure_sample))
            })
        };
        source.timer = next;
        if next == 0 {
            source.ready.flags = PROVIDER_CLOSED;
            set.wake(false);
        } else if changed {
            watch.last = PressureSample { generation: watch.last.generation + 1,
                                          free_pages: free, status: OK, pressure: u32::from(now) };
            source.ready.flags = READABLE;
            set.wake(false);
        }
        state.pressure = watch;
        Ok(())
    });
}

#[cfg(os_mem_pressure_events)]
#[no_mangle]
pub extern "C" fn os_event_memory_watch_v1(owner: u64, set: u64, low: u64, high: u64) -> Token {
    Token::from(guarded(owner, |state| {
        if low >= high || high > unsafe { os_pages_total() } { return Err(INVALID); }
        state.set(set)?.own(owner)?;
        if state.pressure.set != 0 { return Err(BUSY); }
        let token = state.issued.checked_add(1).ok_or(LIMIT)?;
        let target = state.set(set)?.sources.iter_mut()
            .find(|s| s.ready.source == 0).ok_or(LIMIT)?;
        let deadline = pressure_deadline()?;
        let timer = unsafe { os_timer_arm_v1(timer_owner(), deadline, Some(pressure_sample)) };
        if timer == 0 { return Err(LIMIT); }
        *target = Source { timer, kind: SOURCE_MEM_PRESSURE,
                           ready: Ready { source: token, ..NOT_READY }, ..NO_SOURCE };
        state.issued = token;
        state.pressure = PressureWatch { set, source: token, low, high, ..NO_PRESSURE };
        Ok(token)
    }))
}

#[cfg(os_mem_pressure_events)]
#[no_mangle]
pub extern "C" fn os_event_memory_take_v1(owner: u64, set: u64, source: u64) -> PressureSample {
    guarded(owner, |state| {
        let watch = state.pressure;
        let slot = state.set(set)?.own(owner)?.source(source)?;
        if slot.kind != SOURCE_MEM_PRESSURE { return Err(INVALID); }
        if watch.set != set || watch.source != source { return Err(STALE); }
        if slot.ready.flags == PROVIDER_CLOSED {
            *slot = NO_SOURCE;
            state.pressure = NO_PRESSURE;
            return Err(CLOSED);
        }
        if slot.ready.flags != READABLE { return Err(EMPTY); }
        slot.ready.flags = 0;
        Ok(watch.last)
    }).unwrap_or_else(PressureSample::empty)
}

#[cfg(os_worker_events)]
#[repr(C)]
pub struct WorkerStatus { thread: u64, status: u32, completed: u32 }

#[cfg(os_worker_events)]
#[no_mangle]
pub extern "C" fn os_event_worker_watch_v1(owner: u64, token: u64, thread: u64) -> Token {
    if !unsafe { os_scheduler_service_context_v1() } { return Token::from(Err(CONTEXT)); }
    Token::from(guarded(owner, |state| {
        if thread == 0 { return Err(INVALID); }
        let busy = state.worker.set != 0;
        let fresh = state.issued.checked_add(1).ok_or(LIMIT)?;
        let set = state.set(token)?.own(owner)?;
        if busy { return Err(BUSY); }
        let source = set.sources.iter_mut().find(|s| s.ready.source == 0).ok_or(LIMIT)?;
        // Nothing fallible follows arming this unique scheduler observation.
        let flags = match unsafe { os_scheduler_worker_notice_arm_v1(thread) } {
            0 => return Err(STALE),
            1 => 0,
            2 => READABLE,
            3 => return Err(INVALID),
            4 => return Err(BUSY),
            _ => return Err(CONTEXT),
        };
        *source = Source { kind: SOURCE_WORKER, ready: Ready { source: fresh, flags, reserved: 0 }, ..NO_SOURCE };
        if flags != 0 { set.wake(false); }
        state.worker = WorkerWatch { set: token, source: fresh, thread };
        state.issued = fresh;
        Ok(fresh)
    }))
}

#[cfg(os_worker_events)]
#[no_mangle]
pub extern "C" fn os_event_worker_query_v1(owner: u64, token: u64, source: u64) -> WorkerStatus {
    guarded(owner, |state| {
        let worker = state.worker;
        let watch = state.set(token)?.own(owner)?.source(source)?;
        if watch.kind != SOURCE_WORKER || worker.source != source || worker.set != token {
            return Err(INVALID);
        }
        Ok(WorkerStatus { thread: worker.thread, status: OK, completed: u32::from(watch.ready.flags == READABLE) })
    }).unwrap_or_else(|status| WorkerStatus { thread: 0, status, completed: 0 })
}

#[cfg(os_worker_events)]
#[no_mangle]
pub extern "C" fn os_event_worker_publish_v1() -> bool {
    // The scheduler returns no work outside the IRQ-enabled cooperative
    // service context. No poll of thread slots or timer for worker exit.
    let thread = unsafe { os_scheduler_worker_notice_pending_v1() };
    if thread == 0 { return false; }
    guarded(thread, |state| {
        let worker = state.worker;
        let result = (|| {
            if worker.thread != thread { return Err(STALE); }
            let set = state.set(worker.set)?;
            let source = set.source(worker.source)?;
            if source.kind != SOURCE_WORKER { return Err(STALE); }
            source.ready.flags = READABLE;
            set.wake(false);
            Ok(())
        })();
        unsafe { os_scheduler_worker_notice_withdraw_v1(thread); }
        result
    }).is_ok()
}

// A typed provider checks its live handle and holds its own guard through
// publication. This side independently checks set ownership and source kind,
// never calls back into a provider, and never exposes generic producer rights.
#[cfg(any(os_pty_events, os_pipe_fd_events, os_config_events, os_ramfs_notify, os_ipc_events))]
fn provider_level(flags: u32, kind: u32) -> bool {
    #[cfg(any(os_pty_writable, os_pipe_fd_writable, os_ipc_writable))]
    {
        let mut write_source = false;
        #[cfg(os_pty_writable)]
        { write_source |= kind == SOURCE_PTY_WRITE; }
        #[cfg(os_pipe_fd_writable)]
        { write_source |= kind == SOURCE_PIPE_FD_WRITE; }
        #[cfg(os_ipc_writable)]
        { write_source |= kind == SOURCE_IPC_WRITE; }
        if write_source { return matches!(flags, 0 | WRITABLE | PROVIDER_CLOSED); }
    }
    #[cfg(any(os_pty_events, os_pipe_fd_events))]
    if flags == PROVIDER_EOF {
        #[cfg(os_pty_events)]
        if kind == SOURCE_PTY { return true; }
        #[cfg(os_pipe_fd_events)]
        if kind == SOURCE_PIPE_FD { return true; }
        return false;
    }
    let _ = kind;
    matches!(flags, 0 | READABLE | PROVIDER_CLOSED)
}

#[cfg(any(os_pty_events, os_pipe_fd_events, os_config_events, os_ramfs_notify, os_ipc_events))]
fn provider_bind(owner: u64, token: u64, flags: u32, kind: u32) -> Token {
    Token::from(guarded(owner, |state| {
        if !provider_level(flags, kind) || flags == PROVIDER_CLOSED { return Err(INVALID); }
        let fresh = state.issued.checked_add(1).ok_or(LIMIT)?;
        let set = state.set(token)?.own(owner)?;
        let slot = set.sources.iter_mut().find(|s| s.ready.source == 0).ok_or(LIMIT)?;
        *slot = Source {
            kind, ready: Ready { source: fresh, flags, reserved: 0 }, ..NO_SOURCE
        };
        if flags != 0 { set.wake(false); }
        state.issued = fresh;
        Ok(fresh)
    }))
}

#[cfg(any(os_pty_events, os_pipe_fd_events, os_config_events, os_ramfs_notify, os_ipc_events))]
fn provider_update(owner: u64, token: u64, source: u64, flags: u32, kind: u32) -> u32 {
    status(guarded(owner, |state| {
        if !provider_level(flags, kind) { return Err(INVALID); }
        let set = state.set(token)?.own(owner)?;
        let watch = set.source(source)?;
        if watch.kind != kind || watch.ready.flags == PROVIDER_CLOSED { return Err(STALE); }
        if watch.ready.flags != flags {
            watch.ready.flags = flags;
            if flags != 0 { set.wake(false); }
        }
        Ok(())
    }))
}

#[cfg(os_pty_events)]
#[no_mangle]
pub extern "C" fn os_event_pty_bind_v1(owner: u64, token: u64, flags: u32) -> Token {
    provider_bind(owner, token, flags, SOURCE_PTY)
}

#[cfg(os_pty_events)]
#[no_mangle]
pub extern "C" fn os_event_pty_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_PTY)
}

#[cfg(os_pty_writable)]
#[no_mangle]
pub extern "C" fn os_event_pty_write_bind_v1(owner: u64, token: u64, flags: u32) -> Token {
    provider_bind(owner, token, flags, SOURCE_PTY_WRITE)
}

#[cfg(os_pty_writable)]
#[no_mangle]
pub extern "C" fn os_event_pty_write_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_PTY_WRITE)
}

#[cfg(os_pipe_fd_events)]
#[no_mangle]
pub extern "C" fn os_event_pipe_fd_bind_v1(owner: u64, token: u64, flags: u32) -> Token {
    provider_bind(owner, token, flags, SOURCE_PIPE_FD)
}

#[cfg(os_pipe_fd_events)]
#[no_mangle]
pub extern "C" fn os_event_pipe_fd_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_PIPE_FD)
}

#[cfg(os_pipe_fd_writable)]
#[no_mangle]
pub extern "C" fn os_event_pipe_fd_write_bind_v1(owner: u64, token: u64, flags: u32) -> Token {
    provider_bind(owner, token, flags, SOURCE_PIPE_FD_WRITE)
}

#[cfg(os_pipe_fd_writable)]
#[no_mangle]
pub extern "C" fn os_event_pipe_fd_write_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_PIPE_FD_WRITE)
}

#[cfg(os_ipc_events)]
#[no_mangle]
pub extern "C" fn os_event_ipc_bind_v1(owner: u64, token: u64, flags: u32) -> Token {
    provider_bind(owner, token, flags, SOURCE_IPC)
}

#[cfg(os_ipc_events)]
#[no_mangle]
pub extern "C" fn os_event_ipc_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_IPC)
}

#[cfg(os_ipc_writable)]
#[no_mangle]
pub extern "C" fn os_event_ipc_write_bind_v1(owner: u64, token: u64, flags: u32) -> Token {
    provider_bind(owner, token, flags, SOURCE_IPC_WRITE)
}

#[cfg(os_ipc_writable)]
#[no_mangle]
pub extern "C" fn os_event_ipc_write_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_IPC_WRITE)
}

#[cfg(os_config_events)]
#[no_mangle]
pub extern "C" fn os_event_config_bind_v1(owner: u64, token: u64) -> Token {
    provider_bind(owner, token, 0, SOURCE_CONFIG)
}

#[cfg(os_config_events)]
#[no_mangle]
pub extern "C" fn os_event_config_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_CONFIG)
}

#[cfg(os_ramfs_notify)]
#[no_mangle]
pub extern "C" fn os_event_ramfs_bind_v1(owner: u64, token: u64) -> Token {
    provider_bind(owner, token, 0, SOURCE_RAMFS)
}

#[cfg(os_ramfs_notify)]
#[no_mangle]
pub extern "C" fn os_event_ramfs_level_v1(owner: u64, token: u64, source: u64, flags: u32) -> u32 {
    provider_update(owner, token, source, flags, SOURCE_RAMFS)
}
