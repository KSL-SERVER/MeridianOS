//! Private installed_output.h v1 adapter. No concrete device, login authority,
//! boot registration or default implementation. See docs/home.md#普通会话与-home-写事务的私有回调.
#![deny(unsafe_op_in_unsafe_fn)]

#[cfg(not(os_home_pair))]
use super::home_provider::Device;
#[cfg(os_home_pair)]
use super::home_provider::registration::{self, Registered, Resident, Site};
use super::home_provider::{Action, Endpoint, Grant, Ledger, Observation, Outcome,
                           Provider, Stream};
use core::{cell::UnsafeCell, mem::{offset_of, size_of}, slice, sync::atomic::{AtomicBool, Ordering}};
use meridian_home::ordered::home::{output::{Mode, Previous, Storage}, Workspace};

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Subject { pub pid: u64, pub task: u64, pub space: u64, pub principal: u64 }
impl Subject {
    fn valid(self) -> bool {
        self.pid != 0 && self.task != 0 && self.space != 0 && self.principal != 0
    }

    fn at(self, local: u64) -> Endpoint {
        Endpoint { pid: self.pid, task: self.task, space: self.space, principal: self.principal, local }
    }
}
const NONE: Subject = Subject { pid: 0, task: 0, space: 0, principal: 0 };

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Service {
    pub view: u64, pub inventory: u64, pub owner: Subject, pub uid: u32, pub gid: u32,
    pub digest: [u8; 32], pub generation: u64,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Claim {
    pub init: Service, pub logind: Service,
    pub input: u64, pub output: u64, pub error: u64, pub root: u64, pub home: u64,
    pub terminal: u64, pub request: u64, pub claim: u64, pub account: u64,
    pub password: u64, pub deadline: u64,
    pub session: u64, pub view: u64, pub uid: u32, pub gid: u32,
    pub groups: [u32; 7], pub count: u32, pub umask: u32, pub flags: u32,
}

impl Claim {
    fn ordinary(&self) -> bool {
        let count = self.count as usize;
        let service = |s: &Service| s.owner.valid() && s.generation != 0 &&
            (1..1000).contains(&s.uid) && (1..1000).contains(&s.gid) && s.digest != [0; 32];
        service(&self.init) && service(&self.logind) && self.init.owner != self.logind.owner &&
            self.input != 0 && self.output != 0 && self.error != 0 &&
            self.terminal != 0 && self.request != 0 && (1..u64::MAX).contains(&self.deadline) &&
            self.session != 0 && self.view != 0 && self.view == self.init.view &&
            self.view == self.logind.view && self.init.inventory == self.logind.inventory &&
            self.init.inventory != 0 && self.claim != 0 && self.root != 0 &&
            self.account != 0 && self.password != 0 && (self.uid, self.gid) == (1000, 1000) &&
            self.flags & !1 == 0 && self.umask <= 0o777 && self.umask & 0o600 == 0 &&
            count <= self.groups.len() &&
            self.groups[..count].iter().all(|&g| (1001..u32::MAX).contains(&g)) &&
            self.groups[..count].windows(2).all(|w| w[0] < w[1]) &&
            self.groups[count..].iter().all(|&g| g == 0)
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Binding { pub login: Claim, pub leader: Subject, pub pty: u64 }

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Job {
    pub binding: Binding, pub writer: u64, pub child: Subject, pub output: u64,
    pub mode: u32, pub length: u32, pub name: [u8; 32],
}

impl Job {
    fn leader(&self) -> Endpoint { self.binding.leader.at(self.writer) }
    fn worker(&self) -> Option<Endpoint> {
        (self.child != NONE && self.output != 0).then_some(self.child.at(self.output))
    }

    fn leaf(&self) -> bool {
        let n = self.length as usize;
        (1..=31).contains(&n) && self.name[0].is_ascii_alphanumeric() &&
            self.name[..n].iter().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_' | b'.')) &&
            self.name[n..].iter().all(|&c| c == 0) && matches!(self.mode, 1 | 2)
    }

    fn matches(&self, g: &Grant) -> bool {
        let c = &self.binding.login;
        let s = &g.session;
        self.leader() == s.leader && self.binding.pty == s.pty &&
            c.session == s.owner.session.get() && c.view == s.view && c.init.inventory == s.inventory &&
            c.root == s.root && c.home == s.home && c.account == s.account &&
            c.password == s.credential && c.claim == s.claim && (!s.children || c.flags & 1 != 0) &&
            (c.uid, c.gid) == (s.owner.uid, s.owner.gid) &&
            matches!((self.mode, g.target.mode), (1, Mode::Replace) | (2, Mode::Append)) &&
            self.leaf() && g.target.name() == &self.name[..self.length as usize]
    }

    fn current(&self) -> bool {
        // Only while the ledger has released its guard for stage/finish.
        unsafe { os_process_home_current_v1(self) }
    }
}

type Call = unsafe extern "C" fn(*const Job) -> bool;
#[repr(C)]
struct Source {
    version: u32, size: u32,
    offer: unsafe extern "C" fn(*const Claim) -> bool,
    stage: Call,
    advance: unsafe extern "C" fn(*const Job, u32, *const u8, u32) -> bool,
    finish: Call,
    abort: unsafe extern "C" fn(*const Job),
}

const _: () = assert!(size_of::<Subject>() == 32 && size_of::<Service>() == 96 &&
    size_of::<Claim>() == 344 && offset_of!(Claim, session) == 280 &&
    size_of::<Binding>() == 384 && offset_of!(Binding, pty) == 376 &&
    size_of::<Job>() == 472 && offset_of!(Job, writer) == 384 && offset_of!(Job, child) == 392 &&
    offset_of!(Job, output) == 424 && offset_of!(Job, mode) == 432 &&
    offset_of!(Job, length) == 436 && offset_of!(Job, name) == 440 &&
    size_of::<Source>() == 48 && offset_of!(Source, offer) == 8 && offset_of!(Source, stage) == 16 &&
    offset_of!(Source, advance) == 24 && offset_of!(Source, finish) == 32 && offset_of!(Source, abort) == 40);

extern "C" {
    fn os_process_home_current_v1(job: *const Job) -> bool;
    fn os_process_home_source_v1(source: Source) -> bool;
}

/// Permanent, independently configured policy and writer. No implementation
/// for the sealed read-only deployment. Keep one station per installation.
/// Enrolment requires a controlled transport, not a feature bit. Confirm the
/// full protected login and grants, including all groups, on each event.
/// Methods are synchronous and cannot enter the process ledger, block, do
/// I/O, retain pointers, or issue a grant on the strength of a Job alone.
/// active validates the immutable event as often as needed; it is not
/// a command to perform a transfer. Only the device can perform I/O.
pub trait Authority: Send + Sized + 'static {
    #[cfg(not(os_home_pair))]
    type Disk: Device + Send + 'static;
    #[cfg(os_home_pair)]
    type Disk: Resident<Control: Send + 'static> + Send + 'static;
    fn station() -> &'static Station<Self>;
    fn enrolled(&self) -> bool;
    fn offer(&self, claim: &Claim) -> bool;
    fn reserve(&mut self, job: &Job) -> Option<Grant>;
    fn active(&mut self, job: &Job, event: Action) -> Option<(&Grant, u64)>;
    fn close_time(&mut self, job: &Job) -> Option<u32>;
    fn approve(&mut self, job: &Job, previous: Option<Previous<'_>>, bytes: &[u8], time: u32) -> bool;
    fn release(&mut self, lease: u64, outcome: Outcome);
}

struct Events<A> {
    issuer: A, serial: u64, frame: Option<(Job, Action)>, data: [u8; 256], bytes: usize,
}

impl<A: Authority> Events<A> {
    fn next(&mut self, job: &Job, action: Action, data: &[u8]) -> bool {
        let Some(serial) = self.serial.checked_add(1) else { return false; };
        let Some(target) = self.data.get_mut(..data.len()) else { return false; };
        target.copy_from_slice(data);
        self.bytes = data.len();
        self.serial = serial;
        self.frame = Some((*job, action));
        true
    }
}

impl<A: Authority> Ledger for Events<A> {
    fn reserve(&mut self) -> Option<Grant> {
        let (job, Action::Open(_)) = self.frame.as_ref()? else { return None; };
        if !self.issuer.enrolled() || !job.current() || A::station().disabled.load(Ordering::Acquire) {
            self.frame = None;
            return None;
        }
        let Some(g) = self.issuer.reserve(job) else { self.frame = None; return None; };
        #[cfg(os_home_pair)]
        {
            // A returned grant cannot keep a withdrawn issuer, station
            // or foreground job alive until the device pin is acquired.
            let station = A::station();
            let current = !station.disabled.load(Ordering::Acquire) && job.current();
            if !self.issuer.enrolled() { station.disabled.store(true, Ordering::Release); }
            if !current || station.disabled.load(Ordering::Acquire) {
                self.release(g.fence.lease, Outcome::Aborted);
                return None;
            }
        }
        if !job.matches(&g) {
            self.release(g.fence.lease, Outcome::Aborted);
            return None;
        }
        Some(g)
    }

    fn current(&mut self) -> Option<Observation<'_>> {
        let (job, action) = self.frame.as_ref()?;
        if A::station().disabled.load(Ordering::Acquire) || !self.issuer.enrolled() ||
            (matches!(action, Action::Open(_) | Action::Close { .. }) && !job.current()) {
            return None;
        }
        let (grant, now) = self.issuer.active(job, *action)?;
        if A::station().disabled.load(Ordering::Acquire) { return None; }
        Some(Observation { grant, now, action: *action, serial: self.serial, data: &self.data[..self.bytes] })
    }

    fn approve(&mut self, previous: Option<Previous<'_>>, bytes: &[u8], time: u32) -> bool {
        let Some((job, Action::Close { .. })) = &self.frame else { return false; };
        job.current() && self.issuer.approve(job, previous, bytes, time)
    }

    fn release(&mut self, lease: u64, outcome: Outcome) {
        self.data.fill(0);
        self.bytes = 0;
        self.frame = None;
        if outcome == Outcome::Quarantined { A::station().disabled.store(true, Ordering::Release); }
        self.issuer.release(lease, outcome);
    }
}

#[cfg(not(os_home_pair))]
type Channel<A> = Events<A>;
#[cfg(os_home_pair)]
type Channel<A> = Registered<'static, Events<A>, <<A as Authority>::Disk as Resident>::Control>;
type Pending<A> = Stream<'static, 'static, Channel<A>, <A as Authority>::Disk>;

fn channel<A: Authority>(value: &mut Channel<A>) -> Option<&mut Events<A>> {
    #[cfg(os_home_pair)]
    { value.events() }
    #[cfg(not(os_home_pair))]
    { Some(value) }
}

/// Static, off-stack storage. The private stream exclusively borrows the
/// provider and both staging pages until consumed. No queue of raw calls.
pub struct Station<A: Authority> {
    busy: AtomicBool, disabled: AtomicBool,
    provider: UnsafeCell<Option<Provider<Channel<A>, A::Disk>>>,
    storage: UnsafeCell<Storage>, work: UnsafeCell<Workspace>,
    active: UnsafeCell<Option<Pending<A>>>,
}

// SAFETY: a static station cannot move. One nonblocking gate serializes
// every borrow; provider and storage are only reborrowed when no stream
// exists. All contained types are Send. No reference leaves this module.
unsafe impl<A: Authority> Sync for Station<A> {}

impl<A: Authority> Station<A> {
    #[cfg(not(os_home_pair))]
    pub const fn new(issuer: A, disk: A::Disk) -> Self {
        let events = Events { issuer, serial: 0, frame: None, data: [0; 256], bytes: 0 };
        Self { busy: AtomicBool::new(false), disabled: AtomicBool::new(false),
            provider: UnsafeCell::new(Some(Provider::new(events, disk))),
            storage: UnsafeCell::new(Storage::EMPTY), work: UnsafeCell::new(Workspace::EMPTY),
            active: UnsafeCell::new(None) }
    }

    /// Allocate only static workspace, without an issuer, disk or pin.
    #[cfg(os_home_pair)]
    pub const fn vacant() -> Self {
        Self { busy: AtomicBool::new(false), disabled: AtomicBool::new(false),
            provider: UnsafeCell::new(None),
            storage: UnsafeCell::new(Storage::EMPTY), work: UnsafeCell::new(Workspace::EMPTY),
            active: UnsafeCell::new(None) }
    }

    /// Quiesce callbacks first. The registered v1 table remains resident,
    /// but can no longer offer or accept a job. Idempotent.
    #[cfg(os_home_pair)]
    pub fn retire(&'static self) {
        self.disabled.store(true, Ordering::Release);
        self.enter(|_| false);
    }

    fn enter(&'static self, call: impl FnOnce(&mut Option<Pending<A>>) -> bool) -> bool {
        if self.busy.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
            // A nested callback violates the BSP contract. Reject and
            // stop this installation rather than trusting a stale job.
            self.disabled.store(true, Ordering::Release);
            return false;
        }
        // SAFETY: BUSY is held; kernels and this library abort on panic.
        let active = unsafe { &mut *self.active.get() };
        let result = !self.disabled.load(Ordering::Acquire) && call(active);
        let disabled = self.disabled.load(Ordering::Acquire);
        if disabled {
            *active = None;
            // SAFETY: BUSY, no stream or outstanding provider borrow.
            #[cfg(os_home_pair)]
            unsafe { *self.provider.get() = None; }
        }
        self.busy.store(false, Ordering::Release);
        result && !disabled
    }

    fn idle(&'static self, claim: Option<&Claim>) -> bool {
        self.enter(|stream| {
            if stream.is_some() { return false; }
            // SAFETY: idle under BUSY, no outstanding provider borrow.
            let Some(provider) = (unsafe { &mut *self.provider.get() }).as_mut() else { return false; };
            let ledger = provider.events();
            #[cfg(os_home_pair)]
            {
                let Some(c) = claim else { return false; };
                if !self.admitted(ledger) || !c.ordinary() ||
                    !ledger.mounts(c.view, c.init.inventory, c.root, c.home) { return false; }
                let offered = ledger.events().is_some_and(|e| e.issuer.offer(c));
                self.admitted(ledger) && offered
            }
            #[cfg(not(os_home_pair))]
            { ledger.issuer.enrolled() && claim.is_none_or(|c| c.ordinary() && ledger.issuer.offer(c)) }
        })
    }

    // Called under BUSY, without an active stream. Check both independent
    // sources around handoff, not just before announcing a source table.
    #[cfg(os_home_pair)]
    fn admitted(&self, ledger: &mut Channel<A>) -> bool {
        if !self.disabled.load(Ordering::Acquire) &&
            ledger.events().is_some_and(|e| e.issuer.enrolled()) &&
            ledger.events().is_some() && !self.disabled.load(Ordering::Acquire) {
            return true;
        }
        self.disabled.store(true, Ordering::Release);
        false
    }

    fn update(&'static self, consume: bool, op: impl FnOnce(&mut Pending<A>) -> bool) -> bool {
        self.enter(|slot| {
            let ok = slot.as_mut().is_some_and(op);
            if !ok || consume { *slot = None; }
            ok
        })
    }

    fn stage(&'static self, job: &Job) -> bool {
        self.enter(|slot| {
            if slot.is_some() || !job.binding.login.ordinary() || !job.leaf() ||
                !job.binding.leader.valid() || job.writer == 0 || job.binding.pty == 0 ||
                job.child != NONE || job.output != 0 {
                return false;
            }
            // SAFETY: idle under BUSY. Only the private slot retains the
            // exclusive provider/storage borrows. Workspace is never retained.
            let Some(provider) = (unsafe { &mut *self.provider.get() }).as_mut() else { return false; };
            let ledger = provider.events();
            #[cfg(os_home_pair)]
            {
                let c = &job.binding.login;
                if !self.admitted(ledger) ||
                    !ledger.mounts(c.view, c.init.inventory, c.root, c.home) { return false; }
            }
            let Some(events) = channel::<A>(ledger) else { return false; };
            if !events.next(job, Action::Open(job.leader()), &[]) { return false; }
            let (storage, work) = unsafe { (&mut *self.storage.get(), &mut *self.work.get()) };
            provider.stage_into(storage, work, slot).is_ok()
        })
    }

    fn advance(&'static self, job: &Job, op: u32, data: &[u8]) -> bool {
        self.update(false, |stream| {
            let Some(events) = channel::<A>(stream.events()) else { return false; };
            let Some((prior, _)) = &events.frame else { return false; };
            let parent = job.leader();
            let action = match op {
                1 if data.is_empty() && prior.child == NONE && prior.output == 0 &&
                    prior.binding == job.binding && prior.writer == job.writer &&
                    prior.mode == job.mode && prior.length == job.length && prior.name == job.name => {
                    let Some(child) = job.worker() else { return false; };
                    Action::Delegate { parent, child }
                }
                2 if prior == job && !data.is_empty() => Action::Write(job.worker().unwrap_or(parent)),
                3 if data.is_empty() && prior == job => {
                    let Some(child) = job.worker() else { return false; };
                    // installed_output.h: only a consumed normal zero
                    // status after off-stack detach produces this event.
                    Action::Collected { parent, child, normal: true, status: 0, writers: 0 }
                }
                _ => return false,
            };
            if !events.next(job, action, data) || stream.advance().ok() != Some(data.len()) {
                return false;
            }
            let Some(events) = channel::<A>(stream.events()) else { return false; };
            events.data.fill(0);
            true
        })
    }

    fn finish(&'static self, job: &Job) -> bool {
        self.update(true, |stream| {
            let Some(events) = channel::<A>(stream.events()) else { return false; };
            if !events.frame.as_ref().is_some_and(|(p, _)| p == job) || !job.current() {
                return false;
            }
            let Some(time) = events.issuer.close_time(job) else { return false; };
            // Only the guarded ledger can move to Closing, after revoking
            // the last writer. The provider still requires final approval.
            let action = Action::Close { parent: job.leader(), child: job.worker(),
                                         success: true, writers: 0, time };
            if !events.next(job, action, &[]) { return false; }
            // SAFETY: BUSY; stage released the workspace before returning.
            stream.finish_once(unsafe { &mut *self.work.get() }).is_ok()
        })
    }

    fn abort(&'static self, job: Option<&Job>) {
        self.enter(|slot| {
            if slot.as_mut().is_some_and(|s| job.is_none_or(|j| {
                let Some(events) = channel::<A>(s.events()) else { return true; };
                events.frame.as_ref().is_some_and(|(prior, _)|
                    prior.writer == j.writer && prior.binding == j.binding)
            })) { *slot = None; }
            false
        });
    }
}

// SAFETY for callbacks: only the resident process ledger supplies these
// aligned, stable kernel values and copied bytes. No pointer is retained.
unsafe fn borrowed<'a, T>(p: *const T) -> Option<&'a T> {
    if !p.is_aligned() { return None; }
    unsafe { p.as_ref() }
}
unsafe extern "C" fn offer<A: Authority>(claim: *const Claim) -> bool {
    unsafe { borrowed(claim) }.is_some_and(|c| A::station().idle(Some(c)))
}
unsafe extern "C" fn stage<A: Authority>(job: *const Job) -> bool {
    unsafe { borrowed(job) }.is_some_and(|j| A::station().stage(j))
}
unsafe extern "C" fn advance<A: Authority>(job: *const Job, op: u32, data: *const u8, n: u32) -> bool {
    let Some(job) = (unsafe { borrowed(job) }) else { A::station().abort(None); return false; };
    let bytes = match (op, data.is_null(), n) {
        (1 | 3, true, 0) => &[][..],
        (2, false, 1..=256) => unsafe { slice::from_raw_parts(data, n as usize) },
        _ => { A::station().abort(None); return false; }
    };
    A::station().advance(job, op, bytes)
}
unsafe extern "C" fn finish<A: Authority>(job: *const Job) -> bool {
    let Some(job) = (unsafe { borrowed(job) }) else { A::station().abort(None); return false; };
    A::station().finish(job)
}
unsafe extern "C" fn abort<A: Authority>(job: *const Job) {
    A::station().abort(unsafe { borrowed(job) });
}

/// # Safety
/// Register only from a trusted permanent console before process
/// publication. The process ledger must obey installed_output.h and use
/// the same resident, non-reentrant station until shutdown.
#[cfg(not(os_home_pair))]
pub unsafe fn register<A: Authority>() -> bool {
    A::station().idle(None) && unsafe { publish::<A>() }
}

/// # Safety
/// Same BSP and v1 publication rules as the single-device profile.
/// Install before process publication. The site must come from an
/// independently approved immutable deployment, never from a job.
/// In the split profile the deployment supplies an independent immutable
/// snapshot of the live runtime publication, not the disk's observation.
/// The optional installed_output consumer does not supply a production registrar.
#[cfg(os_home_pair)]
pub unsafe fn register_pair<A: Authority>(site: &'static Site, issuer: A, disk: A::Disk,
    #[cfg(os_home_split_root)] publication: &'static registration::Publication) -> bool {
    let station = A::station();
    station.enter(|active| {
        if active.is_some() { return false; }
        // SAFETY: BUSY, no active stream. Never replace a registered pair.
        let slot = unsafe { &mut *station.provider.get() };
        if slot.is_some() { return false; }
        if issuer.enrolled() && !station.disabled.load(Ordering::Acquire) {
            let events = Events { issuer, serial: 0, frame: None, data: [0; 256], bytes: 0 };
            *slot = registration::register(site, events, disk,
                #[cfg(os_home_split_root)] publication);
        }
        // Keep BUSY until the process ledger replies and both sources
        // revalidate. An early callback disables this station. The ledger
        // may already hold the permanent table even after a lost receipt;
        // never offer, rebind or touch media through such a table.
        if slot.as_mut().is_some_and(|p| station.admitted(p.events())) &&
            unsafe { publish::<A>() } &&
            slot.as_mut().is_some_and(|p| station.admitted(p.events())) { return true; }
        station.disabled.store(true, Ordering::Release);
        false
    })
}

unsafe fn publish<A: Authority>() -> bool {
    let source = Source { version: 1, size: size_of::<Source>() as u32,
        offer: offer::<A>, stage: stage::<A>, advance: advance::<A>,
        finish: finish::<A>, abort: abort::<A> };
    unsafe { os_process_home_source_v1(source) }
}
