//! Dedicated BSP verifier. No public operation or bootstrap: only a
//! separately registered, live installed owner may supply the binding.
use super::{guarded, live, matches_challenge, os_scheduler_installed_console_v1,
    os_scheduler_service_context_v1, os_thread_can_park_v1, os_thread_current_v1, os_ticks,
    run, AttemptId, Capture, Challenge, Check, Identity, Loan, Owner, Request, Result, Serial,
    Stage, Terminal, Unavailable, Verification, Window, Worker, BOUND, DETACHED, RANDOM_BYTES};
use core::{cell::UnsafeCell, ptr, sync::atomic::{AtomicBool, Ordering}};

extern "C" {
    fn os_scheduler_verifier_start_v1() -> u64;
    fn os_scheduler_verifier_current_v1() -> u64;
    fn os_scheduler_verifier_collect_v1(id: u64) -> bool;
    fn os_process_boot_login_live_v1(init: &Identity, worker: &Identity, terminal: u64) -> bool;
    fn os_console_login_random_v1(b: &Capture, out: &mut [u8; RANDOM_BYTES]) -> bool;
    fn os_thread_park_v1(queue: *const u8, deadline: u64) -> u32;
    fn os_thread_wake_v1(id: u64, queue: *const u8, cancel: bool) -> bool;
}
static QUEUE: u8 = 0;
const WAKE: u32 = 1;

#[derive(Clone, Copy, PartialEq)]
enum Op { Record, Draw }
#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Idle, Reserved, Armed, Running, Wanted(Op), Serving(Op), Delivered(Op),
    Finished(bool), Consumed,
}
struct Job {
    id: Option<AttemptId>, phase: Phase, challenge: Option<Challenge>, clock: u64,
    cancelled: bool, reaped: bool, transfers: u8,
}
struct Payload { loan: Option<Loan>, random: [u8; RANDOM_BYTES] }
impl Payload {
    fn clear(&mut self) {
        self.loan = None; // drop (and scrub) in place
        unsafe { ptr::write_volatile(&mut self.random, [0; RANDOM_BYTES]); }
    }
}

struct Station { job: UnsafeCell<Job>, payload: UnsafeCell<Payload> }
// Single BSP. Only one short guarded borrow of job at a time. Serving
// exclusively loans payload (NOT job) to the permanent console. Neither
// cancellation nor a resumed worker may access that payload until return.
unsafe impl Sync for Station {}
static BUSY: AtomicBool = AtomicBool::new(false);
static STATION: Station = Station {
    job: UnsafeCell::new(Job::EMPTY),
    payload: UnsafeCell::new(Payload { loan: None, random: [0; RANDOM_BYTES] }),
};
fn access<T>(f: impl FnOnce(&mut Job) -> Option<T>) -> Option<T> {
    if !unsafe { os_thread_can_park_v1() } || BUSY.swap(true, Ordering::Acquire) { return None; }
    // No provider call, dispatch, mutable reference or queue publication
    // callback is retained across release of this borrow.
    let result = f(unsafe { &mut *STATION.job.get() });
    BUSY.store(false, Ordering::Release);
    result
}
impl Job {
    const EMPTY: Self = Self { id: None, phase: Phase::Idle, challenge: None, clock: 0,
        cancelled: false, reaped: false, transfers: 0 };
    fn payload(&mut self) -> Option<&mut Payload> {
        if matches!(self.phase, Phase::Serving(_)) { return None; }
        // SAFETY: only while exclusively borrowing this non-serving job.
        Some(unsafe { &mut *STATION.payload.get() })
    }
    fn wake(&self, cancel: bool) -> bool {
        self.id.is_some_and(|id| unsafe { os_thread_wake_v1(id.worker.get(), &QUEUE, cancel) })
    }
    fn cancel(&mut self) {
        self.cancelled = true;
        self.challenge = None;
        if let Some(p) = self.payload() { p.clear(); }
        // A worker need not have started or parked yet. Its own entry
        // and return path always check cancellation, even on WAKE.
        if !self.reaped { self.wake(true); }
    }
    fn active(&mut self, id: AttemptId) -> bool {
        if self.id != Some(id) || self.cancelled { return false; }
        let now = unsafe { os_ticks() };
        if !live() || DETACHED.load(Ordering::Acquire) || now < self.clock || now >= id.deadline {
            self.cancel();
            return false;
        }
        self.clock = now;
        true
    }
}

pub(super) fn invalidate(request: Option<Request>) {
    let cancel = || access(|s| {
        if let Some(id) = s.id {
            if request.is_none() || request == Some(id.request) { s.cancel(); }
        }
        Some(())
    });
    if unsafe { os_thread_can_park_v1() } { cancel(); } else { guarded(cancel); }
}
// A canceled job is not an empty station until its worker has really
// left and the permanent poll has released its payload.
pub(super) fn vacant() -> bool {
    access(|s| (s.id.is_none() && s.phase == Phase::Idle).then_some(())).is_some()
}
pub(super) fn reserved(id: AttemptId) -> bool { access(|s| s.active(id).then_some(())).is_some() }

fn console() -> bool { unsafe { os_scheduler_service_context_v1() } }
fn identity() -> Option<(Identity,Identity,u64)> {
    let l = BOUND.get()?;
    let Worker::Bound(w) = l.worker else { return None; };
    Some((l.boot.init,w,l.boot.terminal))
}
// Outside any guard: the real issuer checks supervisor receipt and in
// turn consults BOTH holders. Never call it from a provider callback.
pub(super) fn ready() -> bool {
    console() && identity().is_some_and(|(i,w,t)| unsafe { os_process_boot_login_live_v1(&i,&w,t) })
}
fn exact(id: AttemptId) -> bool {
    run(|s,w,_| (w == Window::Reserved(id) && s.id == Some(id)).then_some(())).is_some()
}
fn abort(id: AttemptId) {
    let same = access(|s| {
        if s.id != Some(id) { return None; }
        s.cancel();
        Some(())
    });
    if same.is_some() { Check(id).cancel(); }
}

/// Before capture, on the permanent console. The authoritative caller
/// retains the exact request and deadline from Service, independently
/// publishes this result in its own window and cancels any empty poll.
pub fn reserve(request: Request, deadline: u64) -> Result<AttemptId> {
    if deadline == u64::MAX || !ready() { return Err(Unavailable); }
    guarded(|| {
        let binding = run(|s,w,_| {
            let Window::Collect(b) = w else { return None; };
            (request.service == b.service && request.sequence.get() > s.last).then_some(b)
        })?;
        access(|s| {
            let now = unsafe { os_ticks() };
            if s.id.is_some() || deadline <= now || deadline - now > 30 * u64::from(binding.tick_hz.get())
                || !unsafe { os_scheduler_installed_console_v1() } { return None; }
            let worker = Serial::new(unsafe { os_scheduler_verifier_start_v1() })?;
            let id = AttemptId { worker, request, deadline, binding };
            *s = Job { id: Some(id), clock: now, phase: Phase::Reserved, ..Job::EMPTY };
            s.active(id).then_some(id)
        })
    }).ok_or(Unavailable)
}

/// Submit only after protected-console deposit. A failed original
/// transaction cannot be armed again or cancel a later worker.
pub fn submit(id: AttemptId, challenge: Challenge) -> Result<()> {
    if !console() { return Err(Unavailable); }
    let approved = ready();
    guarded(|| {
        let ok = approved && run(|s,w,scope| {
            (w == Window::Reserved(id) && s.id == Some(id) && s.stage == Stage::Stored &&
             matches_challenge(&challenge,id,scope)).then_some(())
        }).is_some() && access(|s| {
            if !s.active(id) || s.phase != Phase::Reserved { return None; }
            s.phase = Phase::Armed;
            s.challenge = Some(challenge);
            s.wake(false); // possibly not dispatched yet
            Some(())
        }).is_some();
        if !ok { abort(id); }
        ok.then_some(())
    }).ok_or(Unavailable)
}

/// Idempotent. In particular, an empty capture does not consume the
/// service sequence; a later reservation always has a new worker ID.
pub fn cancel(id: AttemptId) {
    if console() {
        guarded(|| { abort(id); super::session_v1::cancel(id); Some(()) });
    }
}

/// A successful check is visible once and only after real stack
/// retirement. It is never evidence of redemption or a session.
pub fn take(id: AttemptId) -> Result<Verification> {
    if !console() { return Err(Unavailable); }
    let delivered = ready();
    guarded(|| {
        let answer = if delivered && exact(id) {
            access(|s| {
                if !s.active(id) || s.phase == Phase::Consumed { return None; }
                let Phase::Finished(ok) = s.phase else { return Some(Verification::Pending); };
                if !s.reaped { return Some(Verification::Pending); }
                s.phase = Phase::Consumed;
                Some(if ok { Verification::Checked } else { Verification::Denied })
            })
        } else { None };
        if matches!(answer, None | Some(Verification::Denied)) { abort(id); }
        answer
    }).ok_or(Unavailable)
}

// The only transfer out of a reaped, consumed job. The caller must also
// check the independent Checked inbox, policy and exact challenge under
// this same guard. No old timer, cancellation or poll can own it again.
pub(super) fn consume(id: AttemptId) -> bool {
    access(|s| {
        if !s.active(id) || s.phase != Phase::Consumed || !s.reaped || s.transfers != 4 {
            return None;
        }
        *s = Job::EMPTY;
        Some(())
    }).is_some()
}

pub(super) fn current() -> Option<AttemptId> {
    let task = Serial::new(unsafe { os_scheduler_verifier_current_v1() })?;
    let id = guarded(|| access(|s| {
        let id = s.id?;
        (task == id.worker && s.phase == Phase::Running && s.active(id)).then_some(id)
    }))?;
    (unsafe { os_scheduler_verifier_current_v1() } == task.get()).then_some(id)
}

#[no_mangle]
extern "C" fn os_installed_verifier_entry_v1() {
    let Some(task) = Serial::new(unsafe { os_scheduler_verifier_current_v1() }) else { return; };
    let Some((id,c)) = guarded(|| {
        let id = access(|s| s.id.filter(|id| task == id.worker))?;
        let armed = (|| {
            let phase = access(|s| s.active(id).then_some(s.phase))?;
            if phase == Phase::Reserved && unsafe { os_thread_park_v1(&QUEUE,id.deadline) } != WAKE {
                return None;
            }
            access(|s| {
                if !s.active(id) || s.phase != Phase::Armed { return None; }
                s.phase = Phase::Running;
                Some((id, s.challenge.take()?))
            })
        })();
        // Including an expired first dispatch or a late WAKE: retire a
        // deposited inbox before this task drops its first guard.
        if armed.is_none() { abort(id); }
        armed
    }) else { return; };
    let decision = if current() == Some(id) {
        match super::verify(&c) {
            Ok(Verification::Checked) => Some(true),
            Ok(Verification::Denied) => Some(false),
            _ => None,
        }
    } else { None };
    let accepted = decision.is_some() && current() == Some(id);
    guarded(|| {
        if !accepted || !exact(id) || access(|s| {
            if !s.active(id) || s.phase != Phase::Running || s.transfers != 4 { return None; }
            s.phase = Phase::Finished(decision?);
            Some(())
        }).is_none() { abort(id); }
        Some(())
    });
}

enum Reply<'a> { Record(&'a mut Loan), Draw(&'a mut [u8; RANDOM_BYTES]) }
impl Reply<'_> {
    fn clear(&mut self) {
        match self {
            Self::Record(loan) => loan.discard(),
            Self::Draw(out) => unsafe { ptr::write_volatile(*out, [0; RANDOM_BYTES]); },
        }
    }
}

fn exchange(id: AttemptId, mut reply: Reply<'_>) -> Result<()> {
    if current() != Some(id) { return Err(Unavailable); }
    let op = match reply { Reply::Record(_) => Op::Record, Reply::Draw(_) => Op::Draw };
    guarded(|| {
        if !exact(id) { abort(id); return None; }
        let posted = access(|s| {
            if !s.active(id) || s.phase != Phase::Running || unsafe { os_thread_current_v1() } != id.worker.get() ||
                !matches!((s.transfers, op), (0|1|3,Op::Record) | (2,Op::Draw)) { return None; }
            if let Reply::Record(ref mut loan) = reply {
                // Offer only a fresh, empty receiver, never a stack pointer.
                s.payload()?.loan = Some(loan.offer().ok()?);
            }
            s.phase = Phase::Wanted(op);
            Some(())
        });
        if posted.is_none() { abort(id); return None; }
        if unsafe { os_thread_park_v1(&QUEUE,id.deadline) } != WAKE || !exact(id) {
            abort(id);
            return None;
        }
        let received = access(|s| {
            if !s.active(id) || s.phase != Phase::Delivered(op) { return None; }
            let p = s.payload()?;
            match &mut reply {
                Reply::Record(loan) => loan.receive(p.loan.as_mut()?).ok()?,
                Reply::Draw(out) => out.copy_from_slice(&p.random),
            }
            p.clear();
            s.transfers += 1;
            s.phase = Phase::Running;
            Some(())
        });
        // Recheck AFTER copying: the PIT can advance during a guard.
        // Never expose a failed destination to a preemption window.
        if received.is_none() || !exact(id) || !reserved(id) {
            reply.clear();
            abort(id);
            return None;
        }
        Some(())
    }).ok_or(Unavailable)?;
    if current() != Some(id) { reply.clear(); return Err(Unavailable); }
    Ok(())
}

pub(super) fn observe(id: &AttemptId, loan: &mut Loan) -> Result<()> {
    exchange(*id, Reply::Record(loan))
}
pub(super) fn draw(id: &AttemptId, out: &mut [u8; RANDOM_BYTES]) -> Result<()> {
    unsafe { ptr::write_volatile(out, [0; RANDOM_BYTES]); }
    let result = exchange(*id, Reply::Draw(out));
    if result.is_err() { unsafe { ptr::write_volatile(out, [0; RANDOM_BYTES]); } }
    result
}

// The read adapter still consults the issuer on each side of its
// actual I/O and before disk observation. A group-only check cannot
// distinguish an expired request. No recursion into the issuer here.
#[no_mangle]
extern "C" fn os_installed_verifier_record_v1(epoch: super::super::Epoch) -> bool {
    if !unsafe { os_scheduler_installed_console_v1() } || !live() { return false; }
    let Some(owner) = super::OWNER.get() else { return false; };
    if epoch != owner.epoch() { return false; }
    if BOUND.get().is_none() {
        return super::super::HELD.get().is_none() && super::REVIEW.get().is_none() &&
            owner.registration.active() && owner.mounted();
    }
    let id = access(|s| (s.phase == Phase::Serving(Op::Record)).then_some(s.id?));
    id.is_some_and(|id| exact(id) && reserved(id))
}

fn service(id: AttemptId, op: Op) -> bool {
    // SAFETY: the console alone took Serving. Cancellation may only mark
    // the job, never clear the storage or admit a replacement in this phase.
    let p = unsafe { &mut *STATION.payload.get() };
    match op {
        Op::Record => p.loan.as_mut().is_some_and(|loan| loan.read().is_ok()),
        Op::Draw => {
            let Some((init,logind,terminal)) = identity() else { return false; };
            let Some(l) = BOUND.get() else { return false; };
            let b = &l.boot;
            let c = Capture {
                lease: Terminal { init, logind, terminal, input: b.input, output: b.output,
                    error: b.error, root: b.root, home: b.home },
                request: id.request.sequence.get(), deadline: id.deadline, session: 0,
                leader: Owner { pid: 0, task: 0, space: 0, principal: 0 }, pty: 0,
            };
            unsafe { os_console_login_random_v1(&c, &mut p.random) }
        }
    }
}

// Permanent console loop, one transfer per step. A stopped group cannot
// authorize cleanup data or a receipt. True means no live task or loan.
#[no_mangle]
extern "C" fn os_installed_verifier_poll_v1(group_ready: bool) -> bool {
    if !console() { return false; }
    let id = match guarded(|| access(|s| Some(s.id))) {
        Some(Some(id)) => id,
        Some(None) => {
            super::session_v1::sweep(group_ready);
            return true;
        }
        None => return false,
    };
    let allowed = group_ready && ready();
    let next = guarded(|| {
        if !allowed || !reserved(id) { abort(id); }
        let wanted = access(|s| {
            if s.id != Some(id) || s.cancelled { return None; }
            if let Phase::Wanted(op) = s.phase { Some(op) } else { None }
        })?;
        if !exact(id) { abort(id); return None; }
        access(|s| {
            if !s.active(id) || s.phase != Phase::Wanted(wanted) { return None; }
            s.phase = Phase::Serving(wanted);
            Some(wanted)
        })
    });
    if let Some(op) = next {
        let ok = service(id,op) && ready();
        guarded(|| {
            let allowed = ok && exact(id);
            let posted = access(|s| {
                if s.id != Some(id) || s.phase != Phase::Serving(op) { return None; }
                s.phase = Phase::Delivered(op);
                (allowed && s.active(id) && s.wake(false)).then_some(())
            });
            if posted.is_none() { abort(id); }
            Some(())
        });
    }
    guarded(|| {
        let release = access(|s| {
            if s.id != Some(id) || matches!(s.phase, Phase::Serving(_)) { return None; }
            if !s.reaped {
                if !unsafe { os_scheduler_verifier_collect_v1(id.worker.get()) } { return None; }
                s.reaped = true;
            }
            Some(s.cancelled || !matches!(s.phase, Phase::Finished(_) | Phase::Consumed))
        })?;
        if release || !exact(id) {
            abort(id);
            access(|s| {
                if s.id == Some(id) && s.reaped && s.cancelled { *s = Job::EMPTY; }
                Some(())
            })?;
        }
        Some(true)
    }).unwrap_or(false)
}
