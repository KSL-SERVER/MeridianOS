//! Fixed, single-consumer installed login service. The native caller
//! drives this adapter; only phase notifications, not subjects, verifier
//! material, grants or identifiers, cross the process boundary.
use super::{access, guarded, os_thread_can_park_v1, os_thread_current_v1,
    os_scheduler_service_context_v1, os_scheduler_installed_console_v1, os_ticks,
    retire, revoke, run, session_v1::{self, SessionV1, terminal}, verifier_v1 as verifier,
    AttemptId, Binding, Challenge, Request, Result, Serial, Slot, Stage, Terminal,
    Unavailable, Verification, Window, OWNER};
use super::super::values::LoginOpen;

/// # Safety
/// Explicit opt-in by the SAME independent owner. In addition to the
/// SessionV1 contract these are bounded, nonreentrant single-hold calls.
/// No ledger, console or scheduler reentry. Never construct policy from
/// the arguments. Approval, revocation and cleanup are independent of
/// the client and continue even on loss of a reply or death of logind.
pub unsafe trait RuntimeV1: SessionV1 {
    /// Complete trusted runtime available for this exact provisioned
    /// instance, including cancellation, entropy and cleanup. Neither
    /// implies supervisor receipt nor opens an input window.
    fn online(&self, binding: Binding) -> bool;
    /// Called only after actual group delivery. Publish Collect for the
    /// independently approved binding. Idempotent while editing. On a
    /// temporary cooldown return false with no live collection window.
    fn collect(&self, binding: Binding) -> Result<bool>;
    /// Independently approve and retain Reserved for this scheduler job
    /// or acquire nothing. No guessing a task from a process/lease label.
    fn reserve_attempt(&self, id: AttemptId) -> bool;
    /// A real, distinct redeem request. Issue an independent SessionV1
    /// permit or reject; no conversion of Checked into authority.
    fn authorize_shell(&self, id: AttemptId) -> Result<bool>;
    /// End collection, revoke and quarantine. Idempotent. True only
    /// after all original reservations and session rights are gone.
    fn isolated(&self, binding: Binding) -> bool;
}
static RUNTIME: Slot<&'static dyn RuntimeV1> = Slot::empty();

pub fn register<T: RuntimeV1 + 'static>(owner: &'static T) -> Result<()> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(Unavailable); }
    session_v1::register(owner)?;
    if RUNTIME.put(owner).is_none() { revoke(); return Err(Unavailable); }
    Ok(())
}

extern "C" {
    fn os_console_input_state_v1(lease: &Terminal) -> u32;
    fn os_console_begin_v1(lease: &Terminal) -> bool;
    fn os_console_capture_v1(lease: &Terminal, seq: u64, end: u64, out: &mut [u8;24]) -> u32;
    fn os_console_submit_v1(lease: &Terminal, seq: u64) -> bool;
    fn os_console_cancel_v1(lease: &Terminal, request: u64);
    fn os_console_quiesce_v1(lease: &Terminal) -> bool;
    fn os_process_session_revoke_v1(session: u64) -> bool;
    fn os_process_login_observe_v1(session: u64) -> bool;
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Prompt, Full, Reserved, Stored, Checking, Checked, Active, Draining, Closed,
}
use Phase::*;
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Route {
    phase: Phase, last: u64, attempt: Option<AttemptId>, session: u64,
}
impl Route {
    pub(super) const EMPTY: Self = Self { phase: Prompt, last: 0, attempt: None, session: 0 };
    fn set(self, next: Self) -> Option<()> {
        access(|s| {
            if s.route != self { return None; }
            s.route = next;
            Some(())
        })?
    }
    fn enter(self, phase: Phase) -> Option<()> { self.set(Self { phase, ..self }) }
}
fn route() -> Option<Route> { access(|s| s.route) }
fn runtime() -> Option<&'static dyn RuntimeV1> { RUNTIME.get().copied() }

fn online(p: &LoginOpen, startup: bool) -> Option<Binding> {
    if !unsafe { os_thread_can_park_v1() } { return None; }
    let b = session_v1::enrollment(p,startup)?;
    (runtime()?.online(b) && session_v1::enrollment(p,startup)? == b).then_some(b)
}

// Static provision only. No collection, query of Window or job here.
#[no_mangle]
extern "C" fn os_installed_login_capable_v1(p: Option<&LoginOpen>) -> bool {
    p.is_some_and(|p| online(p,true).is_some() && route() == Some(Route::EMPTY))
}

fn challenge(id: AttemptId, phase: Stage) -> Option<Challenge> {
    run(|s,w,scope| {
        if w != Window::Reserved(id) || s.id != Some(id) || s.stage != phase { return None; }
        Some(Challenge { request:id.request, deadline:id.deadline,
                         account:scope.account, password:scope.password })
    })
}

// This half runs in the actual logind call, with the original process
// guard. No worker job is allocated for an empty editing poll.
fn worker(p: &LoginOpen) -> Option<()> {
    if !unsafe { os_thread_can_park_v1() && os_thread_current_v1() == p.worker.owner.task } {
        return None;
    }
    let binding = online(p,false)?;
    let r = route()?;
    let lease = terminal()?;
    if matches!(r.phase, Reserved | Checking) && unsafe { os_ticks() } >= r.attempt?.deadline {
        // The console or verifier may already have discarded this
        // attempt. A confirmed live session has an independent lifetime.
        return r.enter(Draining);
    }
    match r.phase {
        Prompt => {
            if !runtime()?.collect(binding).ok()? {
                return runtime()?.window().is_none().then_some(());
            }
            run(|s,w,_| (s.id.is_none() && w == Window::Collect(binding)).then_some(()))?;
            match unsafe { os_console_input_state_v1(&lease) } {
                1 if unsafe { os_console_begin_v1(&lease) } => (),
                2 => (),
                3 => r.enter(Full)?,
                _ => return None,
            }
        }
        Reserved => {
            let id = r.attempt?;
            let n = id.request.sequence.get();
            let mut name = [0;24];
            let used = unsafe { os_console_capture_v1(&lease,n,id.deadline,&mut name) };
            let account = OWNER.get()?.scope.account;
            let actual = name.get(..used as usize);
            // The independent editing timer may have elapsed while
            // the reservation was being made. Only an authenticated
            // empty console can convert this to a normal drain.
            if used == u32::MAX && unsafe { os_console_input_state_v1(&lease) } == 1 {
                return r.enter(Draining);
            }
            if !(1..=23).contains(&used) { return None; }
            if actual != Some(account.name.as_bytes()) ||
                name.iter().skip(used as usize).any(|b| *b != 0) {
                r.enter(Draining)?;
            } else {
                challenge(id,Stage::Captured)?;
                if !unsafe { os_console_submit_v1(&lease,n) } { return None; }
                challenge(id,Stage::Stored)?;
                r.enter(Stored)?;
            }
        }
        Checking | Active | Draining => (),
        _ => return None,
    }
    (online(p,false)? == binding).then_some(())
}

#[no_mangle]
extern "C" fn os_installed_login_worker_v1(p: Option<&LoginOpen>) -> bool {
    p.and_then(worker).is_some()
}

// Caller holds one guard and has independently matched the original
// admission. An uncertain reply is never authority to retry a transfer.
fn withdraw(r: Route) {
    let Some(id) = r.attempt else { return; };
    verifier::invalidate(Some(id.request));
    if let Some(l) = terminal() { unsafe { os_console_cancel_v1(&l,id.request.sequence.get()); } }
    // Before capture no request is present on the console. Retire the
    // exact pending reservation; subsequent discards are idempotent.
    retire(id.request);
}
#[no_mangle]
extern "C" fn os_installed_login_abandon_v1(p: Option<&LoginOpen>) {
    if !unsafe { os_thread_can_park_v1() } { return; }
    let Some(original) = p else { return; };
    if !session_v1::original(original) { return; }
    if let Some(r) = route().filter(|r| r.phase != Closed) {
        if r.enter(Draining).is_some() { withdraw(r); }
    }
}

// Only from the permanent console without a ledger borrow. Do not
// acknowledge teardown or permit reuse until worker, session, device
// and independent authority have actually drained.
fn drain(p: &LoginOpen, closing: bool) -> Option<bool> {
    let r = guarded(|| {
        if !session_v1::original(p) || !unsafe { os_scheduler_installed_console_v1() } {
            return None;
        }
        let r = route()?;
        if r.phase == Closed { return None; }
        r.enter(Draining)?;
        withdraw(r);
        route()
    })?;
    if r.session != 0 { unsafe { os_process_session_revoke_v1(r.session); } }
    let gone = unsafe { os_process_login_observe_v1(0) };
    guarded(|| {
        if route()? != r || !unsafe { os_scheduler_installed_console_v1() } ||
            !unsafe { os_console_quiesce_v1(&terminal()?) } { return None; }
        let isolated = runtime()?.isolated(session_v1::channel()?);
        if !gone || !isolated || !verifier::vacant() { return Some(false); }
        if !access(|s| s.id.is_none() && s.stage == Stage::Empty && s.len == 0)? { return None; }
        if closing { session_v1::close(p)?; }
        r.set(Route { last:r.last, phase:if closing {Closed} else {Prompt}, ..Route::EMPTY })?;
        Some(true)
    })
}

// Only a complete physical attempt can reach this branch, and only the
// original real worker may capture it on its next call. Do not renew the
// first poll's deadline when accepting subsequent commands.
fn reserve(r: Route, b: Binding, end: u64) -> Option<()> {
    let sequence = Serial::new(r.last.checked_add(1)?)?;
    let request = Request { service:b.service, sequence };
    let id = verifier::reserve(request,end).ok()?;
    let accepted = guarded(|| {
        if id.binding != b || !verifier::reserved(id) || !runtime()?.reserve_attempt(id) {
            return None;
        }
        run(|s,w,_| (s.id.is_none() && w == Window::Reserved(id)).then_some(()))?;
        r.set(Route { phase:Reserved, last:sequence.get(), attempt:Some(id), session:0 })
    });
    if accepted.is_none() {
        verifier::cancel(id);
        guarded(|| { retire(request); Some(()) });
    }
    accepted
}

fn step(p: &LoginOpen, end: u64) -> Option<u32> {
    let (r,b) = guarded(|| Some((route()?,online(p,false)?)))?;
    match r.phase {
        Prompt => return Some(1),
        Full => reserve(r,b,end)?,
        Stored => {
            let id = r.attempt?;
            let c = guarded(|| challenge(id,Stage::Stored))?;
            verifier::submit(id,c).ok()?;
            guarded(|| r.enter(Checking))?;
        }
        Checking => match verifier::take(r.attempt?).ok()? {
            Verification::Pending => (),
            Verification::Checked => {
                guarded(|| r.enter(Checked))?;
                return Some(2);
            }
            Verification::Denied => { drain(p,false)?; }
        },
        Active if unsafe { os_process_login_observe_v1(r.session) } => (),
        Active | Draining => { drain(p,false)?; }
        _ => return None,
    }
    Some(1)
}

// A separate, explicit request from logind, never an automatic promotion
// from the verifier. Check the independent policy and look up the original
// challenge again. A reservation is not a delivery.
fn redeem(p: &LoginOpen) -> Option<()> {
    let (r,id,c,allowed) = guarded(|| {
        let r = route()?;
        let id = r.attempt?;
        if r.phase != Checked || online(p,false)? != id.binding { return None; }
        let c = challenge(id,Stage::Checked)?;
        let allowed = runtime()?.authorize_shell(id).ok()?;
        (challenge(id,Stage::Checked)? == c).then_some((r,id,c,allowed))
    })?;
    if !allowed { drain(p,false)?; return Some(()); }
    session_v1::redeem(id,&c).ok()?;
    let s = session_v1::publish(id).ok()?;
    let result = guarded(|| {
        if s.request != id.request || s.view != id.binding.view.root.view_generation ||
            s.identity != c.account.identity || online(p,false)? != id.binding { return None; }
        r.set(Route { phase:Active, session:s.id.get(), ..r })
    });
    if result.is_none() {
        verifier::cancel(id);
        unsafe { os_process_session_revoke_v1(s.id.get()); }
    }
    result
}

// Process ledger validates each suspended operation independently. No
// user address or callback is retained, and no process guard spans I/O.
#[no_mangle]
extern "C" fn os_installed_login_drive_v1(p: Option<&LoginOpen>, action: u32, end: u64) -> u32 {
    let Some(p) = p else { return 0; };
    if !unsafe { os_scheduler_service_context_v1() } || end == u64::MAX ||
        unsafe { os_ticks() } >= end { return 0; }
    if action == 3 { return match drain(p,true) { Some(true)=>1, Some(false)=>3, None=>0 }; }
    if !verifier::ready() { return 0; }
    let decision = match action {
        1 => step(p,end),
        2 => redeem(p).map(|_| 1),
        _ => None,
    };
    if !verifier::ready() || guarded(|| online(p,false)).is_none() ||
        unsafe { os_ticks() } >= end { return 0; }
    decision.unwrap_or(0)
}
