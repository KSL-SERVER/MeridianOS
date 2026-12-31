//! One private handoff from the dedicated verifier to installed_session.h.
//! A successful password check alone cannot select a program or grant a session.
use super::{access, authority, guarded, live, matches_challenge, os_scheduler_installed_console_v1,
    os_scheduler_service_context_v1, os_thread_can_park_v1, os_ticks,
    retire, revoke, run, verifier_v1, AttemptId, Capture, Challenge, Owner, Result, Serial, Slot,
    SourceV1, Stage, Terminal, Unavailable, Window, Worker, BOUND, DETACHED, OWNER};
use super::super::{values::LoginOpen, Approval, Digest};
use core::{mem::size_of, ptr, sync::atomic::{AtomicBool, Ordering}};

/// Independent, explicit authorization of the pinned ordinary identity
/// (including any child delegation) and this exact Shell, not a receipt.
pub struct Permit {
    pub approval: &'static Approval,
    pub key: Serial,
    pub attempt: AttemptId,
    pub shell: Digest,
    pub session: Serial,
}

/// # Safety
/// A single resident owner of all three tables. Same single-guard,
/// bounded, no-reentry contract as SourceV1. No client values or calls
/// into the console, issuer or process ledger. Only publish a permit
/// for a real redeem request from the bound logind on its protected
/// channel. Hold the original Reserved window and independently attest
/// explicit Shell policy, service/control liveness, enabled account,
/// credential purpose, terminal and exact scope at every use. Allocate
/// a fresh strictly increasing session number. None unless all hold.
/// Invalidate immediately on loss, even between samples; never revive.
/// withdraw must also revoke the permit and quarantine the terminal
/// until all cleanup is confirmed. A provisional commit is not delivery.
pub unsafe trait SessionV1: SourceV1 {
    fn permit(&self) -> Option<Permit>;
}

static ISSUER: Slot<&'static dyn SessionV1> = Slot::empty();

// Private, single-boot pre-READY enrollment. The resident credentials
// table and installed session issuer must have been registered together.
// There is no new provider or user-selectable binding here.
struct Enrollment { binding: logind::Binding, proof: LoginOpen }
static OPEN: Slot<Enrollment> = Slot::empty();
static CLOSED: AtomicBool = AtomicBool::new(false);
extern "C" {
    fn os_console_current_v1(init: &super::Identity, terminal: u64, worker: &super::Identity) -> bool;
}

fn eligible(p: &LoginOpen) -> Option<logind::Binding> {
    let owner = OWNER.get()?;
    let lease = BOUND.get()?;
    let b = &lease.boot;
    let issuer = *ISSUER.get()?;
    let source = super::source()?;
    if !ptr::addr_eq(issuer,source) || !ptr::addr_eq(issuer,owner.registration.source) ||
       !live() || DETACHED.load(Ordering::Acquire) ||
       p.serial == 0 || p.deadline == u64::MAX || p.deadline <= unsafe { os_ticks() } ||
       p.init != b.init || lease.worker != Worker::Bound(p.worker) ||
       p.key != lease.key.get() || p.terminal != b.terminal ||
       p.input != b.input || p.output != b.output || p.error != b.error ||
       p.root != b.root || p.home != b.home ||
       p.alias == p.key || p.alias == p.terminal || p.alias <= b.error ||
       p.alias >= p.worker.generation || !owner.current(lease) ||
       !unsafe { super::os_scheduler_process_live_v1(p.init.owner.task) &&
                 super::os_scheduler_process_live_v1(p.worker.owner.task) &&
                 os_console_current_v1(&p.init,p.terminal,&p.worker) } ||
       !owner.current(lease) || !live() || DETACHED.load(Ordering::Acquire) ||
       !unsafe { super::os_scheduler_process_live_v1(p.init.owner.task) &&
                 super::os_scheduler_process_live_v1(p.worker.owner.task) } ||
       unsafe { os_ticks() } >= p.deadline { return None; }
    Some(logind::Binding { service: Serial::new(p.worker.generation)?,
        terminal: Serial::new(p.alias)?, view: owner.scope.view,
        tick_hz: core::num::NonZeroU32::new(unsafe { super::os_process_tick_hz_v1 })? })
}

// The console calls without a process guard. No side effect to lose on
// a failed receipt: in particular no reservation, input or verifier job.
#[no_mangle]
extern "C" fn os_installed_login_probe_v1(proof: Option<&LoginOpen>) -> bool {
    (unsafe { os_scheduler_service_context_v1() }) && guarded(|| {
        if !unsafe { os_scheduler_installed_console_v1() } || OPEN.get().is_some() { return None; }
        eligible(proof?)
    }).is_some()
}

// Only after the console rechecked the original ticket and the actual
// worker received its exact successful reply under one guard.
#[no_mangle]
extern "C" fn os_installed_login_ack_v1(proof: Option<&LoginOpen>) -> bool {
    let Some(p) = proof else { return false; };
    if OPEN.get().is_some() ||
        !unsafe { os_thread_can_park_v1() && super::os_thread_current_v1() == p.worker.owner.task }
        { return false; }
    let Some(binding) = eligible(p) else { return false; };
    // Final decision before publication, no callbacks after it. A failed
    // ACK must never leave a binding retrievable by a later caller.
    live() && !DETACHED.load(Ordering::Acquire) && unsafe { os_ticks() } < p.deadline &&
        OPEN.put(Enrollment { binding, proof: *p }).is_some()
}

// Only the pre-READY correlation is retired. Do not detach the entire
// credential or console lease: orderly supervisor teardown owns both.
// Keeping OPEN immutable prevents re-enrollment or falling back to an
// unrelated issuer when the release receipt is lost.
#[no_mangle]
extern "C" fn os_installed_login_drop_v1(original: Option<&LoginOpen>) -> bool {
    (unsafe { os_scheduler_service_context_v1() }) && guarded(|| {
        if !unsafe { os_scheduler_installed_console_v1() } { return None; }
        let p = original?;
        let enrolled = OPEN.get()?;
        if *p != enrolled.proof || CLOSED.load(Ordering::Acquire) ||
            eligible(p)? != enrolled.binding || !live() || DETACHED.load(Ordering::Acquire) ||
            unsafe { os_ticks() } >= p.deadline { return None; }
        CLOSED.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).ok()
    }).is_some()
}

/// Only a correlation for the resident owner under its existing hold.
/// The deadline bounds the handoff, not the lifetime of later logins.
/// No capability, authentication, READY or session is conveyed here.
pub fn channel() -> Option<logind::Binding> {
    if !unsafe { os_thread_can_park_v1() } { return None; }
    let c = OPEN.get()?.binding;
    let l = BOUND.get()?;
    let Worker::Bound(w) = l.worker else { return None; };
    (live() && !CLOSED.load(Ordering::Acquire) && !DETACHED.load(Ordering::Acquire) &&
        unsafe { super::os_scheduler_process_live_v1(l.boot.init.owner.task) &&
                 super::os_scheduler_process_live_v1(w.owner.task) }).then_some(c)
}

// Independent privileged issuers do not manufacture an enrollment.
// Once the actual task has enrolled, no other in-range alias can be
// substituted. This is a restriction only, never a source of permission.
pub(super) fn consistent(binding: logind::Binding) -> bool {
    OPEN.get().is_none() || channel() == Some(binding)
}

// A live correlation never implies readiness. Only the process ledger
// may authenticate the executing or parked worker and actual delivery
// of group READY. Never reuse the bootstrap deadline for a login.
pub(super) fn original(p: &LoginOpen) -> bool {
    OPEN.get().is_some_and(|o| o.proof == *p) && !CLOSED.load(Ordering::Acquire)
}
pub(super) fn close(p: &LoginOpen) -> Option<()> {
    if !unsafe { os_scheduler_installed_console_v1() } || !original(p) { return None; }
    CLOSED.compare_exchange(false,true,Ordering::AcqRel,Ordering::Acquire).ok().map(|_| ())
}
pub(super) fn enrollment(p: &LoginOpen, startup: bool) -> Option<logind::Binding> {
    let original = OPEN.get()?;
    if *p != original.proof || channel()? != original.binding ||
        !OWNER.get()?.current(BOUND.get()?) ||
        (startup && eligible(p)? != original.binding) { return None; }
    channel()
}

const ZERO: Owner = Owner { pid: 0, task: 0, space: 0, principal: 0 };

// Exact layout of the installed-only kernel callback table. The terminal
// lease is the common prefix of the login claim and console capture.
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Grant {
    session: u64, view: u64, uid: u32, gid: u32, extra: [u32; 7],
    count: u32, umask: u32, flags: u32,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Claim {
    lease: Terminal, request: u64, claim: u64, account: u64, password: u64,
    deadline: u64, grant: Grant,
}
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Binding { login: Claim, leader: Owner, pty: u64 }
#[repr(C)]
struct Source {
    version: u32, size: u32,
    take: extern "C" fn(*mut Claim) -> bool,
    current: extern "C" fn() -> Binding,
    commit: extern "C" fn(Option<&Binding>) -> bool,
    release: extern "C" fn(Option<&Claim>),
}
const _: () = assert!(size_of::<Grant>() == 64 && size_of::<Claim>() == 344 &&
    size_of::<Binding>() == 384 && size_of::<Source>() == 40);
extern "C" {
    fn os_process_login_issuer_v1(source: Source) -> bool;
    fn os_process_login_publish_v1(expected: &Claim) -> bool;
    fn os_process_session_revoke_v1(session: u64) -> bool;
    fn os_console_claim_v1(b: &Capture) -> bool;
    fn os_console_bound_v1(b: &Capture) -> bool;
    fn os_console_commit_v1(b: &Capture) -> bool;
    fn os_console_cancel_v1(lease: &Terminal, request: u64);
    fn os_scheduler_shell_reserved_v1(task: u64, token: u64) -> bool;
    fn os_scheduler_shell_tick_v1(task: u64, token: u64) -> u64;
}

/// Explicit only, after device registration, before root publication.
/// Register the actual callbacks, Vault and credentials with one owner.
/// Failure is terminal, including any partially installed table.
pub fn register<T: SessionV1 + 'static>(owner: &'static T) -> Result<()> {
    if !unsafe { os_scheduler_service_context_v1() } || !live() { return Err(Unavailable); }
    let source = Source { version: 1, size: size_of::<Source>() as u32,
                          take, current, commit, release };
    if ISSUER.put(owner).is_none() || !unsafe { os_process_login_issuer_v1(source) } ||
        super::register(owner).is_err() {
        revoke();
        return Err(Unavailable);
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq)]
enum Phase { Claiming, Offered, Launching, Taken, Committing, Bound, Delivered }
use Phase::*;
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Transfer {
    session: Serial, phase: Phase, leader: Owner, pty: u64,
}
#[derive(Clone, Copy)]
struct Ticket { id: AttemptId, t: Transfer }

pub(super) fn terminal() -> Option<Terminal> {
    let l = BOUND.get()?;
    let Worker::Bound(logind) = l.worker else { return None; };
    let b = &l.boot;
    Some(Terminal { init: b.init, logind, input: b.input, output: b.output, error: b.error,
                    root: b.root, home: b.home, terminal: b.terminal })
}

fn snapshot() -> Option<Ticket> {
    if !unsafe { os_thread_can_park_v1() } { return None; }
    access(|s| {
        if s.stage != Stage::Redeemed { return None; }
        Some(Ticket { id: s.id?, t: s.transfer? })
    })?
}

// Never pass a caller's request number to the console or a provider.
fn stop(id: AttemptId) {
    if access(|s| s.id == Some(id)) != Some(true) { return; }
    if let Some(l) = terminal() { unsafe { os_console_cancel_v1(&l, id.request.sequence.get()); } }
    // Console cancellation normally discards inline. No recursive cancel
    // from discard, and no second withdrawal or cleanup of a newer attempt.
    if access(|s| s.id == Some(id)) == Some(true) { retire(id.request); }
}
pub(super) fn cancel(id: AttemptId) {
    if snapshot().is_some_and(|a| a.id == id) { stop(id); }
}

fn permission(id: AttemptId) -> Option<Serial> {
    let owner = OWNER.get()?;
    let bound = BOUND.get()?;
    let read = || {
        let p = ISSUER.get()?.permit()?;
        (p.attempt == id && ptr::eq(p.approval, owner.registration.pin) &&
            p.key == bound.key && p.shell == bound.boot.shell).then_some(p.session)
    };
    let session = read()?;
    (authority()?.0 == Window::Reserved(id) && read()? == session).then_some(session)
}

impl Ticket {
    fn binding(self) -> Option<Binding> {
        let scope = &OWNER.get()?.scope;
        let row = &scope.account;
        let i = row.identity;
        let grant = Grant { session: self.t.session.get(), view: scope.view.root.view_generation.get(),
            uid: i.uid, gid: i.gid,
            extra: i.extra, count: i.extra.iter().take_while(|&&g| g != 0).count() as u32,
            umask: u32::from(i.umask), flags: u32::from(i.children) };
        let login = Claim { lease: terminal()?, request: self.id.request.sequence.get(),
            claim: row.claim.get(), account: row.revision.get(),
            password: scope.password.revision.get(), deadline: self.id.deadline, grant };
        Some(Binding { login, leader: self.t.leader, pty: self.t.pty })
    }

    fn capture(self) -> Option<Capture> {
        Some(Capture { lease: terminal()?, request: self.id.request.sequence.get(),
            deadline: self.id.deadline, session: self.t.session.get(),
            leader: self.t.leader, pty: self.t.pty })
    }

    // The clock may advance during a callback. Only a genuinely published
    // and acknowledged leader survives the transfer deadline. The ledger separately
    // verifies its sealed space, member, streams and exact PTY on every use.
    fn checked(self) -> Option<()> {
        if permission(self.id)? != self.t.session { return None; }
        let leader = self.t.leader;
        let tick = if matches!(self.t.phase, Bound | Delivered) {
            unsafe { os_scheduler_shell_tick_v1(leader.task,leader.space) }
        } else { u64::MAX };
        let issued = tick != u64::MAX;
        if self.t.phase == Delivered && !issued { return None; }
        // The publisher may check its provisional leader before returning,
        // but no worker can execute on an undelivered acknowledgement.
        if self.t.phase == Bound && !unsafe { os_scheduler_installed_console_v1() } {
            return None;
        }
        if matches!(self.t.phase, Committing | Bound) && !issued &&
            !unsafe { os_scheduler_shell_reserved_v1(leader.task, leader.space) } { return None; }
        access(|s| {
            let now = unsafe { os_ticks() };
            if s.id != Some(self.id) || s.transfer != Some(self.t) || !s.tick(now) ||
                !live() || DETACHED.load(Ordering::Acquire) { return None; }
            if self.t.phase != Delivered && now >= self.id.deadline { return None; }
            if issued {
                // Compare with the last provisional check, not merely
                // the start of commit. Keep a timely receipt live.
                if tick < s.provisional || tick > now || tick >= self.id.deadline { return None; }
            } else {
                s.provisional = now;
            }
            Some(())
        })?
    }

    fn held(self) -> Option<()> {
        if !unsafe { os_console_bound_v1(&self.capture()?) } { return None; }
        self.checked()
    }

    fn change(self, phase: Phase, leader: Owner, pty: u64) -> Option<Self> {
        access(|s| {
            if s.id != Some(self.id) || s.transfer != Some(self.t) { return None; }
            if phase == Committing {
                // The PTY module never reissues a generation, even on
                // failed publication or after closing both ends.
                if pty <= s.last_pty { return None; }
                s.last_pty = pty;
            }
            let t = Transfer { phase, leader, pty, ..self.t };
            s.transfer = Some(t);
            Some(Self { id: self.id, t })
        })?
    }
}

// Called synchronously by protected_console while it owns its own
// borrow. Never call back into the console from here. During each short
// transition it validates the exact old AND new values before returning.
pub(super) fn vault(b: &Capture) -> Option<bool> {
    let a = snapshot()?;
    let expected = a.capture()?;
    let old = match a.t.phase {
        Claiming => *b == (Capture { session: 0, ..expected }),
        Committing => *b == (Capture { leader: ZERO, pty: 0, ..expected }),
        _ => false,
    };
    Some((old || *b == expected) && a.checked().is_some())
}

/// Separate from verifier::take. A permanent-console dispatcher supplies
/// the original attempt and challenge. Consume exactly once; only the
/// process ledger may then take the Shell reservation. Success means only
/// that the offer is pending; neither a Session nor proof of publication.
/// Never misrepresent an unavailable policy or transfer as password denial.
pub fn redeem(id: AttemptId, challenge: &Challenge) -> Result<()> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(Unavailable); }
    let ready = verifier_v1::ready();
    guarded(|| {
        if !unsafe { os_scheduler_installed_console_v1() } ||
            !access(|s| s.id == Some(id) && s.transfer.is_none())? { return None; }
        let authorized = ready && run(|s,w,scope| {
            (w == Window::Reserved(id) && s.id == Some(id) && s.stage == Stage::Checked &&
                s.len == 0 && matches_challenge(challenge,id,scope)).then_some(())
        }).is_some();
        let result = (|| {
            if !authorized || !verifier_v1::consume(id) { return None; }
            let session = permission(id)?;
            let t = Transfer { session, phase: Claiming, leader: ZERO, pty: 0 };
            access(|s| {
                if s.id != Some(id) || s.stage != Stage::Checked ||
                    session.get() <= s.last_session { return None; }
                s.last_session = session.get();
                s.stage = Stage::Redeemed;
                s.transfer = Some(t);
                Some(())
            })??;
            let a = Ticket { id, t };
            a.checked()?;
            if !unsafe { os_console_claim_v1(&a.capture()?) } { return None; }
            let a = a.change(Offered,ZERO,0)?;
            a.held()
        })();
        if result.is_none() { stop(id); }
        result
    }).ok_or(Unavailable)
}

/// Synchronously consume one offer for the original trusted dispatcher.
/// This is a receipt, never a transferable right. Check live state before
/// use. On loss of the downstream reply the owner must cancel this exact
/// attempt and complete cleanup; never reissue or infer delivery.
#[must_use]
pub fn publish(id: AttemptId) -> Result<logind::Session> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(Unavailable); }
    let ready = verifier_v1::ready();
    let claim = guarded(|| {
        let a = snapshot().filter(|a| a.id == id && a.t.phase == Offered)?;
        let claim = (|| {
            if !ready { return None; }
            a.held()?;
            Some(a.change(Launching, ZERO, 0)?.binding()?.login)
        })();
        if claim.is_none() { stop(id); }
        claim
    }).ok_or(Unavailable)?;

    // The ledger takes its own guards and borrows the fixed VFS image
    // without one. No issuer or console borrow survives this call.
    let issued = unsafe { os_process_login_publish_v1(&claim) } && verifier_v1::ready();
    let receipt = guarded(|| {
        let a = snapshot().filter(|a| a.id == id && a.t.phase == Bound)?;
        if !issued || a.binding()?.login != claim { return None; }
        a.held()?;
        let leader = a.t.leader;
        let tick = unsafe { os_scheduler_shell_tick_v1(leader.task, leader.space) };
        let session = logind::Session { request: id.request, id: a.t.session,
            view: id.binding.view.root.view_generation, identity: OWNER.get()?.scope.account.identity };
        access(|s| {
            let now = unsafe { os_ticks() };
            if s.id != Some(id) || s.transfer != Some(a.t) || !s.tick(now) || !live() ||
                DETACHED.load(Ordering::Acquire) || tick < s.provisional ||
                tick > now || now >= id.deadline { return None; }
            s.transfer = Some(Transfer { phase: Delivered, ..a.t });
            Some(session)
        })?
    });
    if receipt.is_none() {
        guarded(|| { cancel(id); Some(()) });
        // Also covers a lost positive acknowledgement after publication.
        // The same boot never reuses session numbers.
        unsafe { os_process_session_revoke_v1(claim.grant.session); }
    }
    receipt.ok_or(Unavailable)
}

// No job remains after successful transfer. The existing permanent
// console poll still revokes on group loss, even before source.take.
pub(super) fn sweep(group_ready: bool) {
    if ISSUER.get().is_none() { return; }
    let Some(a) = guarded(snapshot) else { return; };
    let ready = group_ready && verifier_v1::ready();
    guarded(|| {
        if !ready || a.held().is_none() { cancel(a.id); }
        Some(())
    });
}

extern "C" fn take(out: *mut Claim) -> bool {
    if out.is_null() || !unsafe { os_scheduler_installed_console_v1() } { return false; }
    let Some(a) = snapshot().filter(|a| a.t.phase == Launching) else { return false; };
    let result = (|| {
        a.held()?;
        let a = a.change(Taken,ZERO,0)?;
        let login = a.binding()?.login;
        a.checked()?;
        // SAFETY: the trusted process ledger supplies one exclusive
        // destination for the duration of this callback only.
        unsafe { out.write(login); }
        Some(())
    })();
    if result.is_none() { stop(a.id); }
    result.is_some()
}

extern "C" fn current() -> Binding {
    if let Some(a) = snapshot().filter(|a| matches!(a.t.phase, Taken | Bound | Delivered)) {
        if let Some(b) = a.binding().filter(|_| a.held().is_some()) { return b; }
        stop(a.id);
    }
    // SAFETY: private POD of integer fields; zero is the invalid sentinel.
    unsafe { core::mem::zeroed() }
}

extern "C" fn commit(binding: Option<&Binding>) -> bool {
    if !unsafe { os_scheduler_installed_console_v1() } { return false; }
    let Some(a) = snapshot().filter(|a| a.t.phase == Taken) else { return false; };
    let Some(b) = binding else { return false; };
    // A delayed callback for another reservation must not cancel this one.
    if b.login.lease.logind.generation != a.id.request.service.get() ||
        b.login.request != a.id.request.sequence.get() ||
        b.login.grant.session != a.t.session.get() { return false; }
    let result = (|| {
        if b.login != a.binding()?.login || b.pty == 0 ||
            !unsafe { os_scheduler_shell_reserved_v1(b.leader.task,b.leader.space) } { return None; }
        a.held()?;
        let a = a.change(Committing,b.leader,b.pty)?;
        if !unsafe { os_console_commit_v1(&a.capture()?) } { return None; }
        a.change(Bound,b.leader,b.pty)?.held()
    })();
    if result.is_none() { stop(a.id); }
    result.is_some()
}

extern "C" fn release(login: Option<&Claim>) {
    let Some(c) = login else { return; };
    if let Some(a) = snapshot() {
        if a.binding().is_some_and(|b| b.login == *c) { stop(a.id); }
    } else if unsafe { os_thread_can_park_v1() } && (!live() || DETACHED.load(Ordering::Acquire)) &&
        access(|s| s.last == c.request && s.last_session == c.grant.session) == Some(true) {
        // Global erase may already have retired the transfer; the original
        // console can still be isolated. Never forward a caller's lease.
        if let Some(l) = terminal().filter(|l| *l == c.lease) {
            unsafe { os_console_cancel_v1(&l, c.request); }
        }
    }
}
