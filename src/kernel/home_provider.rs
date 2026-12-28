//! Private, opt-in HOME output broker for the isolated ordered library.
//! No command, syscall, path translator, storage registry or boot default.
//! Both trusted sources are mandatory. See docs/home.md#受限-home-输出提供方.
#![forbid(unsafe_code)]

#[cfg(all(os_home_split_root, not(all(os_home_pair, os_home_provider, os_home_callbacks))))]
compile_error!("sealed ROOT output requires the isolated layout B callback library");


use meridian_home::ordered::{
    home::{output::{self, Owner, Previous, Storage, Target, Writer}, Receipt, Workspace},
    Error, Step,
};
use meridian_installed_root::{system_manifest, Deployment, SIZE};
use core::num::NonZeroU32;

#[cfg(os_home_pair)]
pub mod registration;
mod volume;
pub use volume::{Device, Fence, Lock, Mount, Partition, Scope};
#[cfg(os_home_pair)]
pub use volume::pair::{Drive, HomeIo, Permit, Side};
use volume::Port;

const DENIED: Error = Error::Rejected(meridian_home::Status::NotPublic as u32);

/// Kernel-captured main task and local output slot. Not process inputs.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Endpoint {
    pub pid: u64, pub task: u64, pub space: u64, pub principal: u64, pub local: u64,
}

impl Endpoint {
    fn valid(self) -> bool {
        [self.pid, self.task, self.space, self.principal, self.local].iter().all(|&v| v != 0)
    }

    fn separate(self, from: Self) -> bool {
        self.valid() && self.pid != from.pid && self.task != from.task &&
            self.space != from.space && self.principal != from.principal && self.local != from.local
    }
}

/// From a committed ordinary login. Keep the protected account revisions,
/// not login secrets or a verifier. HOME mount is zero for layout A.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Session {
    pub leader: Endpoint, pub children: bool, pub pty: u64,
    pub view: u64, pub inventory: u64, pub root: u64, pub home: u64,
    pub account: u64, pub credential: u64, pub claim: u64,
    pub owner: Owner,
}

/// One independently issued output reservation. record is the exact,
/// already authenticated D-029 handoff. dir and file pin the installed
/// catalogue directory and the published first-account inode.
#[derive(PartialEq, Eq)]
pub struct Grant {
    pub record: [u8; SIZE],
    pub fence: Fence, pub session: Session, pub deadline: u64,
    pub dir: u32, pub dir_generation: u32, pub file: u32, pub file_generation: NonZeroU32,
    pub target: Target,
}

impl Grant {
    fn valid(&self) -> bool {
        let Some(record) = Deployment::decode(&self.record) else { return false; };
        let s = &self.session;
        let f = &self.fence;
        record.manifest.bytes == system_manifest::SIZE as u64 &&
            f.matches(&record) && s.view == f.view && s.inventory == f.inventory &&
            s.root == f.root.mount && s.home == f.home.map_or(0, |h| h.mount) &&
            s.leader.valid() && s.pty != 0 && s.account != 0 && s.credential != 0 &&
            s.claim == s.owner.home.claim.get() && (s.owner.uid, s.owner.gid) == (1000, 1000) &&
            (1..u64::MAX).contains(&self.deadline)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Action {
    Open(Endpoint),
    Delegate { parent: Endpoint, child: Endpoint },
    Write(Endpoint),
    Collected { parent: Endpoint, child: Endpoint, normal: bool, status: u32, writers: u32 },
    Close { parent: Endpoint, child: Option<Endpoint>, success: bool, writers: u32, time: u32 },
}

/// One immutable pending request captured by the trusted process ledger.
/// The leader, any direct child, session and grant must still be current.
/// data is the ledger's private copy, never a user address.
pub struct Observation<'a> {
    pub grant: &'a Grant, pub serial: u64, pub now: u64, pub action: Action, pub data: &'a [u8],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Outcome { Aborted, Published, Quarantined }

/// Trusted permanent owner only. Reserve at most once per strictly
/// increasing lease. Independently validate the actual login, effective
/// credentials, ancestor rights, handle ownership, foreground job and
/// exact target. Revoke irreversibly on loss. No ledger guard may span
/// media I/O. approve must bind both images to this same completed job.
/// release infallibly retires every output reference, even on abort.
pub trait Ledger {
    fn reserve(&mut self) -> Option<Grant>;
    fn current(&mut self) -> Option<Observation<'_>>;
    fn approve(&mut self, previous: Option<Previous<'_>>, bytes: &[u8], time: u32) -> bool;
    fn release(&mut self, lease: u64, outcome: Outcome);
}

struct Cursor { lease: u64, serial: u64, now: u64, quarantined: bool }

impl Cursor {
    fn check(&mut self, grant: &Grant, o: &Observation<'_>) -> bool {
        if o.grant != grant || self.now > o.now || o.now >= grant.deadline ||
            (!o.data.is_empty() && !matches!(o.action, Action::Write(_))) { return false; }
        self.now = o.now;
        true
    }

    fn next<'a>(&mut self, grant: &Grant, ledger: &'a mut impl Ledger)
                -> Result<Observation<'a>, Error> {
        let o = ledger.current().ok_or(DENIED)?;
        if o.serial <= self.serial || !self.check(grant, &o) { return Err(DENIED); }
        self.serial = o.serial;
        Ok(o)
    }
}

/// One issuer/device pair for its lifetime. No rebind or recovery method.
pub struct Provider<L, D> { ledger: L, disk: D, cursor: Cursor }

impl<L: Ledger, D: Device> Provider<L, D> {
    #[cfg(os_home_callbacks)]
    pub(super) fn events(&mut self) -> &mut L { &mut self.ledger }

    pub const fn new(ledger: L, disk: D) -> Self {
        Self { ledger, disk, cursor: Cursor { lease: 0, serial: 0, now: 0, quarantined: false } }
    }

    /// No caller-selected disk, identity, filename, mode or handle.
    /// Release the media lock before lending out the stream.
    pub fn stage<'p, 's>(&'p mut self, storage: &'s mut Storage, work: &mut Workspace)
                        -> Result<Stream<'p, 's, L, D>, Error> {
        let mut slot = None;
        self.stage_into(storage, work, &mut slot)?;
        slot.ok_or(DENIED)
    }

    // Separate grant construction from the nested storage and live task
    // checks. The station's stream never has to move through a task stack.
    #[inline(never)]
    fn reserve<'p, 's>(&'p mut self, slot: &mut Option<Stream<'p, 's, L, D>>) -> Result<(), Error> {
        if slot.is_some() || self.cursor.quarantined { return Err(DENIED); }
        let grant = self.ledger.reserve().ok_or(DENIED)?;
        *slot = Some(Stream { provider: self, grant, writer: None,
            state: State::Open, outcome: Outcome::Aborted });
        Ok(())
    }

    pub(super) fn stage_into<'p, 's>(&'p mut self, storage: &'s mut Storage, work: &mut Workspace,
                                     slot: &mut Option<Stream<'p, 's, L, D>>) -> Result<(), Error> {
        self.reserve(slot)?;
        let result = slot.as_mut().ok_or(DENIED)?.open(storage, work);
        if result.is_err() { *slot = None; }
        result
    }
}

#[derive(Clone, Copy)]
enum State { Open, Builtin, Child(Endpoint), Collected(Endpoint) }

/// A linear stream. Any error poisons it. Drop never publishes.
pub struct Stream<'p, 's, L: Ledger, D: Device> {
    provider: &'p mut Provider<L, D>, grant: Grant, writer: Option<Writer<'s>>,
    state: State, outcome: Outcome,
}

impl<L: Ledger, D: Device> Drop for Stream<'_, '_, L, D> {
    fn drop(&mut self) {
        self.writer = None;
        self.provider.ledger.release(self.grant.fence.lease, self.outcome);
    }
}

impl<'s, L: Ledger, D: Device> Stream<'_, 's, L, D> {
    #[inline(never)]
    fn open(&mut self, storage: &'s mut Storage, work: &mut Workspace) -> Result<(), Error> {
        let g = &self.grant;
        let Provider { ledger, disk, cursor } = &mut *self.provider;
        if g.fence.lease <= cursor.lease { return Err(DENIED); }
        cursor.lease = g.fence.lease;
        if !g.valid() { return Err(DENIED); }
        let action = cursor.next(g, ledger)?.action;
        if action != Action::Open(g.session.leader) { return Err(DENIED); }
        let mut port = Port::take(g, action, ledger, cursor, disk.lock().ok_or(DENIED)?, work)?;
        let writer = output::stage(&mut port, &g.fence.output(), g.target, storage, work)?;
        if !port.stable() { return Err(DENIED); }
        self.writer = Some(writer);
        Ok(())
    }

    #[cfg(os_home_callbacks)]
    pub(super) fn events(&mut self) -> &mut L { &mut self.provider.ledger }

    /// Consume one fresh ledger event. Return copied bytes, or zero
    /// for delegation or collection. No authority from an exit code alone.
    pub fn advance(&mut self) -> Result<usize, Error> {
        let mut writer = self.writer.take().ok_or(DENIED)?;
        let g = &self.grant;
        let leader = g.session.leader;
        let p = &mut *self.provider;
        let event = p.cursor.next(g, &mut p.ledger)?;
        let mut bytes = 0;
        self.state = match (self.state, event.action) {
            (State::Open, Action::Delegate { parent, child })
                if parent == leader && g.session.children && child.separate(leader) => State::Child(child),
            (State::Open | State::Builtin, Action::Write(e)) if e == leader => {
                bytes = writer.write(event.data)?;
                State::Builtin
            }
            (State::Child(child), Action::Write(e)) if e == child => {
                bytes = writer.write(event.data)?;
                self.state
            }
            (State::Child(e), Action::Collected { parent, child, normal: true, status: 0, writers: 0 })
                if parent == leader && child == e => State::Collected(e),
            _ => return Err(DENIED),
        };
        self.writer = Some(writer);
        Ok(bytes)
    }

    /// A Close is a request, not publication authority. Reacquire the
    /// original fence, re-read both anchors and obtain a final approval.
    pub fn finish(mut self, work: &mut Workspace) -> Result<Receipt, Error> {
        self.finish_once(work)
    }

    pub(super) fn finish_once(&mut self, work: &mut Workspace) -> Result<Receipt, Error> {
        self.complete(work).map(|c| c.receipt)
    }

    /// The trusted Rust owner may request detail instead of the compact
    /// receipt. Never return it before the provider's own final checks.
    pub fn finish_detailed(mut self, work: &mut Workspace) -> Result<output::Completion, Error> {
        self.complete(work)
    }

    fn complete(&mut self, work: &mut Workspace) -> Result<output::Completion, Error> {
        let writer = self.writer.take().ok_or(DENIED)?;
        let done = match self.state {
            State::Builtin => None, State::Collected(e) => Some(e), _ => return Err(DENIED),
        };
        let g = &self.grant;
        let Provider { ledger, disk, cursor } = &mut *self.provider;
        let action = cursor.next(g, ledger)?.action;
        let Action::Close { parent, child, success: true, writers: 0, time } = action
            else { return Err(DENIED); };
        if parent != g.session.leader || child != done { return Err(DENIED); }
        let mut port = Port::take(g, action, ledger, cursor, disk.lock().ok_or(DENIED)?, work)?;
        match writer.finish_detailed(&mut port, true, time, work) {
            Ok(Some(r)) if port.confirmed(work) => {
                self.outcome = Outcome::Published;
                Ok(r)
            }
            Err(e @ Error::Rejected(_)) => Err(e),
            other => {
                port.isolate();
                self.outcome = Outcome::Quarantined;
                Err(other.err().unwrap_or(Error::Unconfirmed(Step::Verify)))
            }
        }
    }
}
