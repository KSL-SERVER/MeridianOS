//! Non-delegable pre-session input for the installed credential owner.
//! No registration or grant by default. No public readback.
use super::{guarded, live, os_scheduler_installed_console_v1, os_scheduler_service_context_v1,
    os_thread_can_park_v1, revoke, BackendV1, Identity, Lease, Owner, Resident, Result,
    Scope, Serial, Slot, Unavailable, Worker, BOUND, DETACHED, OWNER, REVIEW};
use core::{cell::UnsafeCell, mem::size_of, ptr, sync::atomic::{AtomicBool, Ordering}};
use login_password::{installed_v1::{AttemptId, Loan, LoginV1}, RandomV1, MAX_BYTES, RANDOM_BYTES};
use logind::{Binding, Challenge, Request, Verification};

#[cfg(os_installed_verifier)]
#[path = "verifier_v1.rs"]
pub mod verifier_v1;
#[cfg(os_installed_verifier)]
#[path = "session_v1.rs"]
pub mod session_v1;
#[cfg(os_installed_verifier)]
#[path = "runtime_v1.rs"]
pub mod runtime_v1;

/// Only the real, already supervised service may collect. Before calling
/// capture the trusted dispatcher reserves the original request and deadline.
/// A confirmed empty poll releases that provisional reservation.
#[derive(Clone, Copy, PartialEq)]
pub enum Window { Collect(Binding), Reserved(AttemptId) }

/// # Safety
/// Same one-boot authority as BackendV1. window is a bounded, nonreentrant
/// level check under one BSP guard, never a call to the issuer or console.
/// Return None unless the supervisor actually received READY, the whole
/// service group and control directions are live, and the account, terminal,
/// policy and rate limits permit this exact operation. Resolve the public
/// label from the original group, NEVER client bytes. Reserve the specific
/// protected verifier task before capture. Invalidate immediately on STOP,
/// death, replacement or policy loss; revoke and wipe even between checks.
/// withdraw is infallible guarded cancellation of that original transaction.
/// Global revoke and detach erase input directly, without recursively
/// calling withdraw. The backend must independently stop all outstanding
/// work on those paths, as required by BackendV1.
///
/// In the dedicated worker profile the private scheduler and rendezvous
/// below replace all three external work callbacks. In the library-only
/// profile they run WITHOUT a guard. verifier independently
/// attests the original, non-substitutable job and the dedicated live
/// kernel worker on its original stack with no
/// outstanding mutex or guard, not merely a caller-supplied task number.
/// observe and draw rendezvous with the permanent console for one fresh
/// Loan::read or protected entropy draw for this private attempt. Do not
/// retain pointers or call back into this adapter. Cancel on any lost reply.
/// No production registration until independent redemption and session
/// checks are available: the pre-session adapter alone denies all claims.
/// The optional session owner retains Reserved for the exact redeemed
/// request until withdrawal, not as permission to start another worker.
pub unsafe trait SourceV1: BackendV1 {
    fn window(&self) -> Option<Window>;
    fn withdraw(&self, request: Request);
    #[cfg(not(os_installed_verifier))]
    fn verifier(&self) -> Option<AttemptId>;
    #[cfg(not(os_installed_verifier))]
    fn observe(&self, id: &AttemptId, loan: &mut Loan) -> Result<()>;
    #[cfg(not(os_installed_verifier))]
    fn draw(&self, id: &AttemptId, out: &mut [u8; RANDOM_BYTES]) -> Result<()>;
}
static SOURCE: Slot<&'static dyn SourceV1> = Slot::empty();
fn source() -> Option<&'static dyn SourceV1> { SOURCE.get().copied() }

// Exact protected_console.h callback layout. No pointer crosses a return.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Terminal {
    init: Identity, logind: Identity,
    input: u64, output: u64, error: u64, root: u64, home: u64, terminal: u64,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Capture {
    lease: Terminal, request: u64, deadline: u64, session: u64, leader: Owner, pty: u64,
}
#[repr(C)]
struct Vault {
    version: u32, size: u32,
    current: extern "C" fn(&Capture) -> bool,
    deposit: extern "C" fn(&Capture, *const u8, *const u8, u32) -> bool,
    discard: extern "C" fn(&Capture),
}
const _: () = assert!(size_of::<Terminal>() == 240 && size_of::<Capture>() == 304 &&
    size_of::<Vault>() == 32 && MAX_BYTES == 256);
extern "C" {
    fn os_console_vault_v1(v: Vault) -> bool;
    fn os_thread_current_v1() -> u64;
    fn os_scheduler_process_live_v1(id: u64) -> bool;
    fn os_ticks() -> u64;
    static os_process_tick_hz_v1: u32;
}

/// Explicit only. Same concrete owner for both tables. Never fall back
/// to another vault or backend on partial registration.
pub fn register<T: SourceV1 + 'static>(owner: &'static T) -> Result<()> {
    if !unsafe { os_scheduler_service_context_v1() } || !live() { return Err(Unavailable); }
    let v = Vault { version: 1, size: size_of::<Vault>() as u32, current, deposit, discard };
    if !unsafe { os_console_vault_v1(v) } || super::register(owner).is_err() ||
        SOURCE.put(owner).is_none() || !live()
    {
        revoke();
        return Err(Unavailable);
    }
    Ok(())
}

impl Terminal {
    fn matches(&self, bound: &Lease) -> bool {
        let b = &bound.boot;
        b.init == self.init && bound.worker == Worker::Bound(self.logind) &&
            b.input == self.input && b.output == self.output && b.error == self.error &&
            b.root == self.root && b.home == self.home && b.terminal == self.terminal
    }
}
impl Capture {
    fn request(&self) -> Option<Request> {
        if !self.lease.matches(BOUND.get()?) { return None; }
        Some(Request { service: Serial::new(self.lease.logind.generation)?,
                       sequence: Serial::new(self.request)? })
    }
    fn pending(&self) -> bool {
        self.session == 0 && self.pty == 0 &&
            self.leader == (Owner { pid: 0, task: 0, space: 0, principal: 0 })
    }
}

#[derive(PartialEq)]
enum Stage {
    Empty, Captured, Stored, Checking, Spent, Checked,
    #[cfg(os_installed_verifier)]
    Rejected,
    #[cfg(os_installed_verifier)]
    Redeemed,
}
struct Inbox {
    #[cfg(os_installed_verifier)]
    route: runtime_v1::Route,
    id: Option<AttemptId>, stage: Stage,
    #[cfg(os_installed_verifier)]
    transfer: Option<session_v1::Transfer>,
    #[cfg(os_installed_verifier)]
    last_session: u64,
    #[cfg(os_installed_verifier)]
    last_pty: u64,
    #[cfg(os_installed_verifier)]
    provisional: u64,
    label: u64, last: u64, clock: u64, len: usize, secret: [u8; MAX_BYTES],
}
struct Cell(UnsafeCell<Inbox>);
// Single BSP. The lock also excludes unguarded revocation. No external
// operation, borrow, raw pointer or call to a provider spans this lock.
unsafe impl Sync for Cell {}
static BUSY: AtomicBool = AtomicBool::new(false);
static INBOX: Cell = Cell(UnsafeCell::new(Inbox {
    #[cfg(os_installed_verifier)]
    route: runtime_v1::Route::EMPTY,
    #[cfg(os_installed_verifier)]
    transfer: None,
    #[cfg(os_installed_verifier)]
    last_session: 0,
    #[cfg(os_installed_verifier)]
    last_pty: 0,
    #[cfg(os_installed_verifier)]
    provisional: 0,
    id: None, stage: Stage::Empty, label: 0, last: 0, clock: 0, len: 0, secret: [0; MAX_BYTES],
}));
fn access<T>(f: impl FnOnce(&mut Inbox) -> T) -> Option<T> {
    if BUSY.swap(true, Ordering::Acquire) { return None; }
    // SAFETY: all readers and writers use this one exclusive borrow.
    let value = f(unsafe { &mut *INBOX.0.get() });
    BUSY.store(false, Ordering::Release);
    Some(value)
}
impl Inbox {
    fn wipe(&mut self) {
        unsafe { ptr::write_volatile(&mut self.secret, [0; MAX_BYTES]); }
        self.len = 0;
    }
    fn clear(&mut self) {
        self.wipe();
        self.id = None;
        self.stage = Stage::Empty;
        #[cfg(os_installed_verifier)]
        { self.transfer = None; }
    }
    fn tick(&mut self, now: u64) -> bool {
        if now < self.clock || now == u64::MAX {
            self.clock = u64::MAX;
            return false;
        }
        self.clock = now;
        true
    }
    fn valid(&mut self, window: Window, now: u64) -> bool {
        if !self.tick(now) { return false; }
        let binding = match window {
            Window::Collect(binding) if self.id.is_none() => binding,
            Window::Reserved(id) if now < id.deadline && id.deadline != u64::MAX &&
                id.deadline - now <= 30 * u64::from(id.binding.tick_hz.get()) &&
                (self.id == Some(id) ||
                    (self.id.is_none() && id.request.sequence.get() > self.last)) => id.binding,
            _ => return false,
        };
        if self.label == 0 { self.label = binding.terminal.get(); }
        self.label == binding.terminal.get()
    }
}

// Revocation sets DEAD first; orderly detach sets DETACHED first.
// Other borrows require exactly one BSP guard and cannot be preempted.
// A concurrent erase may only encounter another idempotent erase.
pub(super) fn erase() {
    access(Inbox::clear);
    #[cfg(os_installed_verifier)]
    verifier_v1::invalidate(None);
}

fn retire(request: Request) {
    if access(|s| {
        if s.id.is_some_and(|id| id.request == request) {
            s.clear();
        } else if s.id.is_none() && request.sequence.get() > s.last {
            s.last = request.sequence.get();
        } else { return false; }
        true
    }) == Some(true) {
        #[cfg(os_installed_verifier)]
        verifier_v1::invalidate(Some(request));
        if let Some(src) = source() { src.withdraw(request); }
    }
}
extern "C" fn discard(b: &Capture) {
    // The credential provider may already be detached or revoked.
    if let Some(request) = b.request() { retire(request); }
}

fn authority() -> Option<(Window, &'static Resident)> {
    let owner = OWNER.get()?;
    let bound = BOUND.get()?;
    let Worker::Bound(w) = bound.worker else { return None; };
    if !live() || DETACHED.load(Ordering::Acquire) || !owner.current(bound) { return None; }
    let window = source()?.window()?;
    let binding = match window {
        Window::Collect(b) => b,
        Window::Reserved(id) if id.request.service == id.binding.service &&
            id.worker.get() != w.owner.task && id.worker.get() != bound.boot.init.owner.task =>
            id.binding,
        _ => return None,
    };
    #[cfg(os_installed_verifier)]
    if !session_v1::consistent(binding) { return None; }
    let alias = binding.terminal.get();
    if binding.service.get() != w.generation || binding.view != owner.scope.view ||
        alias == bound.key.get() || alias == bound.boot.terminal ||
        alias <= bound.boot.error || alias >= w.generation ||
        binding.tick_hz.get() != unsafe { os_process_tick_hz_v1 } ||
        !unsafe { os_scheduler_process_live_v1(w.owner.task) &&
                  os_scheduler_process_live_v1(bound.boot.init.owner.task) } ||
        !owner.current(bound) || source()?.window()? != window ||
        !live() || DETACHED.load(Ordering::Acquire) { return None; }
    Some((window, owner))
}

fn sample() -> Option<(Window, &'static Resident)> {
    let pair = authority()?;
    #[cfg(os_installed_verifier)]
    if let Window::Reserved(id) = pair.0 {
        if !verifier_v1::reserved(id) { return None; }
    }
    Some(pair)
}

// Caller holds precisely one guard. Interrupts still advance os_ticks;
// take the final sample AFTER the copy and fresh authority checks.
fn run<T>(f: impl FnOnce(&mut Inbox, Window, &Scope) -> Option<T>) -> Option<T> {
    if !unsafe { os_thread_can_park_v1() } { return None; }
    let (window, owner) = sample()?;
    let now = unsafe { os_ticks() };
    let output = access(|s| {
        if !s.valid(window, now) { return None; }
        f(s, window, &owner.scope)
    })??;
    if sample()?.0 != window { return None; }
    let end = unsafe { os_ticks() };
    access(|s| s.valid(window, end))?.then_some(output)
}

extern "C" fn current(b: &Capture) -> bool {
    #[cfg(os_installed_verifier)]
    if let Some(valid) = session_v1::vault(b) {
        if !valid { discard(b); }
        return valid;
    }
    let task = unsafe { os_thread_current_v1() };
    let valid = b.pending() && BOUND.get().is_some_and(|l| b.lease.matches(l)) &&
        run(|s, window, _| {
            if b.request == 0 {
                return (b.deadline == 0 && s.id.is_none()).then_some(());
            }
            let Window::Reserved(id) = window else { return None; };
            if Some(id.request) != b.request() || id.deadline != b.deadline { return None; }
            if s.id.is_none() {
                // Only the real logind task can move from collection to
                // captured. Other current checks can run on the console.
                if task != b.lease.logind.owner.task { return None; }
                s.last = b.request;
                s.id = Some(id);
                s.stage = Stage::Captured;
            }
            (s.id == Some(id)).then_some(())
        }).is_some();
    if !valid { discard(b); }
    valid
}

extern "C" fn deposit(b: &Capture, name: *const u8, secret: *const u8, n: u32) -> bool {
    let n = n as usize;
    let ok = b.pending() && !name.is_null() && !secret.is_null() &&
        (15..=MAX_BYTES).contains(&n) &&
        unsafe { os_thread_current_v1() } == b.lease.logind.owner.task &&
        run(|s, window, scope| {
            let Window::Reserved(id) = window else { return None; };
            if s.id != Some(id) || s.stage != Stage::Captured ||
                Some(id.request) != b.request() || id.deadline != b.deadline { return None; }
            // SAFETY: only the registered console calls this private
            // function with disjoint, live name and input buffers.
            let name = unsafe { &*name.cast::<[u8; 24]>() };
            let input = unsafe { core::slice::from_raw_parts(secret, n) };
            let expected = scope.account.name.as_bytes();
            if name.get(..expected.len()) != Some(expected) ||
                name.iter().skip(expected.len()).any(|&c| c != 0) ||
                input.iter().any(|c| !(b' '..=b'~').contains(c)) { return None; }
            s.secret.get_mut(..n)?.copy_from_slice(input);
            s.len = n;
            s.stage = Stage::Stored;
            Some(())
        }).is_some();
    if !ok { discard(b); }
    ok
}

// The private LoginV1 implementation is the ONLY path to submitted input.
// No caller-provided destination: verify uses the verifier's own Scratch.
struct Check(AttemptId);
impl Check {
    // The independent worker attestation runs unguarded. Enter exactly
    // one fresh guard for the transaction and check the scheduler again.
    fn apply<T>(&self, f: impl FnOnce(&mut Inbox, &Scope) -> Option<T>) -> Result<T> {
        let attested = job() == Some(self.0);
        guarded(|| {
            let value = if attested { self.step(f) } else { None };
            if value.is_none() { self.cancel(); }
            value
        }).ok_or(Unavailable)
    }
    fn step<T>(&self, f: impl FnOnce(&mut Inbox, &Scope) -> Option<T>) -> Option<T> {
        if !worker_context(self.0.worker) { return None; }
        run(|s, window, scope| {
            if window != Window::Reserved(self.0) || s.id != Some(self.0) { return None; }
            f(s, scope)
        })
    }
    // Never withdraw an unrelated or newer attempt, even if a delayed
    // caller supplied its request number or the verifier was restarted.
    fn cancel(&self) {
        if access(|s| s.id == Some(self.0)) == Some(true) { retire(self.0.request); }
    }
}
fn worker_context(worker: Serial) -> bool {
    unsafe { os_thread_current_v1() == worker.get() && !os_scheduler_installed_console_v1() &&
             !os_scheduler_process_live_v1(worker.get()) }
}
fn job() -> Option<AttemptId> {
    let task = guarded(|| {
        let task = Serial::new(unsafe { os_thread_current_v1() })?;
        (live() && !DETACHED.load(Ordering::Acquire) && worker_context(task)).then_some(task)
    })?;
    #[cfg(not(os_installed_verifier))]
    let current = source()?.verifier();
    #[cfg(os_installed_verifier)]
    let current = verifier_v1::current();
    current.filter(|id| id.worker == task)
}
impl RandomV1 for Check {
    fn fill(&mut self, out: &mut [u8; RANDOM_BYTES]) -> Result<()> {
        self.worker()?;
        #[cfg(not(os_installed_verifier))]
        source().ok_or(Unavailable)?.draw(&self.0, out)?;
        #[cfg(os_installed_verifier)]
        verifier_v1::draw(&self.0, out)?;
        self.worker()?;
        Ok(())
    }
}
impl LoginV1 for Check {
    fn worker(&self) -> Result<Option<Serial>> {
        self.apply(|s,_| matches!(s.stage, Stage::Checking | Stage::Spent).then_some(Some(self.0.worker)))
    }
    fn current(&self, request: Request) -> Result<Option<(Scope, AttemptId)>> {
        self.apply(|s,scope| (matches!(s.stage, Stage::Checking | Stage::Spent) &&
            request == self.0.request).then_some(Some((*scope, self.0))))
    }
    fn ticks(&self) -> Result<u64> {
        self.apply(|s,_| matches!(s.stage, Stage::Checking | Stage::Spent).then_some(s.clock))
    }
    fn observe(&self, loan: &mut Loan) -> Result<()> {
        self.worker()?;
        #[cfg(not(os_installed_verifier))]
        source().ok_or(Unavailable)?.observe(&self.0, loan)?;
        #[cfg(os_installed_verifier)]
        verifier_v1::observe(&self.0, loan)?;
        self.worker()?;
        Ok(())
    }
    fn take_once(&mut self, c: &Challenge, out: &mut [u8; MAX_BYTES]) -> Result<Option<usize>> {
        unsafe { ptr::write_volatile(out, [0; MAX_BYTES]); }
        let attested = job() == Some(self.0);
        guarded(|| {
            let taken = if attested { self.step(|s,scope| {
                if s.stage != Stage::Checking || !matches_challenge(c, self.0, scope) ||
                    !(15..=MAX_BYTES).contains(&s.len) { return None; }
                let n = s.len;
                out.copy_from_slice(&s.secret);
                s.wipe();
                s.stage = Stage::Spent;
                Some(Some(n))
            }) } else { None };
            if taken.is_none() {
                // A failed post-copy sample must leave neither copy on
                // a preempted stack when this single guard is released.
                unsafe { ptr::write_volatile(out, [0; MAX_BYTES]); }
                self.cancel();
            }
            taken
        }).ok_or(Unavailable)
    }
}
fn matches_challenge(c: &Challenge, id: AttemptId, scope: &Scope) -> bool {
    c.request == id.request && c.deadline == id.deadline &&
        c.account == scope.account && c.password == scope.password
}

/// On the already-reserved protected worker only. A checked outcome is
/// not a grant. A second call, failed draw or late read cannot retry.
pub fn verify(c: &Challenge) -> Result<Verification> {
    let id = job().ok_or(Unavailable)?;
    let mut check = Check(id);
    let result = (|| {
        check.apply(|s,scope| {
            if s.stage != Stage::Stored || !matches_challenge(c, id, scope) { return None; }
            s.stage = Stage::Checking;
            Some(())
        })?;
        let review = REVIEW.get().ok_or(Unavailable)?;
        let attempt = review.lookup(id.binding, id.request, c.account.name, Some(&mut check))?
            .ok_or(Unavailable)?;
        match attempt.check(c)? {
            Verification::Checked => check.apply(|s,_| {
                if s.stage != Stage::Spent { return None; }
                s.stage = Stage::Checked;
                Some(Verification::Checked)
            }),
            #[cfg(os_installed_verifier)]
            Verification::Denied => check.apply(|s,_| {
                if s.stage != Stage::Spent { return None; }
                s.stage = Stage::Rejected;
                Some(Verification::Denied)
            }),
            #[cfg(not(os_installed_verifier))]
            Verification::Denied => Ok(Verification::Denied),
            Verification::Pending => Err(Unavailable),
        }
    })();
    // The dedicated worker may report one normal negative decision to
    // the dispatcher after reaping. A fault is never disguised as denial.
    #[cfg(os_installed_verifier)]
    if matches!(result, Ok(Verification::Denied)) { return result; }
    if !matches!(result, Ok(Verification::Checked)) {
        guarded(|| { check.cancel(); Some(()) });
    }
    result
}
