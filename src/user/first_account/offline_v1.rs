//! Isolated glue between the locked-account service and the ext4 primitives.
//! No disk implementation, issuer, login, activation or live-system entry.
#![no_std]
#![forbid(unsafe_code)]
#![cfg(os_ext4_first_install)]

#[cfg(any(os_installed_system, os_installed_selection, os_ext4_login_slot,
          os_ext4_home_output, os_home_provider, os_ext4_recovery))]
compile_error!("first setup must be built as a separate offline library");

use core::cell::RefCell;
use core::num::{NonZeroU32, NonZeroU64};
use first_account::{
    Deployment, Error, Filesystem, Home, HomeLocation, Mount, Name, Record, Result, Service,
    Slot, Status, View, CATALOGUE, DIRECTORY,
};
use meridian_slot::ordered::{
    audit::Source, home::{self, catalogue::{self, initial, Command}, Workspace},
    Binding, Error as DiskError, Location, Step,
};

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Context {
    pub installed: View,
    pub disk: catalogue::View,
    pub parent: initial::Parent,
}

impl Context {
    fn effective(&self) -> Result<&Binding> {
        match (&self.installed.home, &self.disk.home) {
            (HomeLocation::InRoot, None) => Ok(&self.disk.root),
            (HomeLocation::Mounted(_), Some(binding)) => Ok(binding),
            _ => Err(Error::WrongMount),
        }
    }

    fn validate(self, deployment: Deployment) -> Result<()> {
        let view = self.installed;
        deployment.validate(view)?;
        let bound = |m: Mount, b: Binding, role| {
            m.volume.partuuid == b.partuuid && m.volume.fs_uuid == b.fs_uuid &&
                m.view_generation.get() == b.view && m.mount_generation.get() == b.mount &&
                b.view != b.mount && b.location == role && b.epoch != 0 &&
                (1..=32768).contains(&b.blocks)
        };
        let d = self.disk;
        if !bound(view.root, d.root, Location::HomeInRoot) ||
            !(12..=4096).contains(&d.directory) { return Err(Error::WrongMount); }
        match (view.home, d.home) {
            (HomeLocation::InRoot, None) if (12..=4096).contains(&self.parent.inode) &&
                self.parent.inode != d.directory => Ok(()),
            (HomeLocation::Mounted(m), Some(h)) if self.parent.inode == 2 &&
                bound(m, h, Location::SeparateHome) && h.mount != d.root.mount &&
                h.epoch == d.root.epoch => Ok(()),
            _ => Err(Error::WrongMount),
        }
    }
}

/// Durable, externally allocated metadata. Neither a claim nor a generation
/// confers any right to access a disk, publish an account or authenticate.
#[derive(Clone, Copy)]
pub struct Allocation {
    pub claim: NonZeroU64,
    pub record_generation: NonZeroU32,
    pub home_generation: NonZeroU32,
    pub prepare_time: u32,
    pub home_time: u32,
    pub publish_time: u32,
}

impl Allocation {
    fn checked(self) -> Result<Self> {
        if self.prepare_time != 0 && self.prepare_time < self.home_time &&
            self.home_time < self.publish_time && self.publish_time <= 0x7fff_ffff {
            Ok(self)
        } else { Err(Error::Conflict) }
    }
}

/// Only for explicit continuation of an independently reconciled clean
/// pending setup. None for home_inode means the directory MUST be absent.
pub struct Pending {
    pub name: Name,
    pub allocation: Allocation,
    pub record_inode: NonZeroU32,
    pub home_inode: Option<NonZeroU32>,
}

/// A trusted, already-exclusive owner. Keep BOTH locks for the entire
/// attempt. Revalidate the complete context, exact independent operation
/// authorization and lease under the lock of EVERY transfer and barrier.
/// The adapter implements neither storage authorization interface itself.
pub trait Owner: catalogue::Authorized + home::Authorized + Source {
    /// No Live, recovery shell, unmounted or unapproved installation.
    fn current(&mut self) -> Option<Context>;
    /// Independently exclude reserved IDs, names, groups and retained data.
    fn fresh(&mut self, name: Name, pending: Option<NonZeroU64>) -> bool;
    /// Authorize the precise read-only directory lookup in the current view.
    fn lookup(&mut self, name: Name) -> bool;
    /// Consume the claim durably, even if subsequent operations fail.
    fn reserve(&mut self, name: Name) -> Option<Allocation>;
    /// Never infer this from the candidate disks or their receipts.
    fn pending(&mut self) -> Option<Pending>;
    /// Irreversibly isolate all affected media before releasing any lock.
    fn quarantine(&mut self);
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Action { Inspect, Create(Name), Recover }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stage { Prepare, Directory, Publish }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Failure {
    /// No account or HOME write attempted. An allocated claim may be spent.
    Rejected(Error),
    /// Last mutation in this attempt, not an assertion of rollback or of
    /// damage to that step. Verify includes any subsequent failed check.
    Quarantined(Stage, Step),
}

struct Attempt<'a, T> {
    owner: &'a mut T,
    work: &'a mut Workspace,
    context: Context,
    action: Action,
    slot: Option<catalogue::Slot>,
    directory: Option<Option<home::Home>>,
    allocation: Option<Allocation>,
    last: Option<(Stage, Step)>,
}

impl<T: Owner> Attempt<'_, T> {
    fn current(&mut self) -> Result<()> {
        if self.owner.current() == Some(self.context) { Ok(()) } else { Err(Error::StaleView) }
    }

    fn issued(&self) -> Result<Allocation> { self.allocation.ok_or(Error::Conflict) }

    fn mutation<U>(&mut self, stage: Stage, r: core::result::Result<U, DiskError>) -> Result<U> {
        match r {
            Err(DiskError::Rejected(_)) => Err(Error::Io),
            Err(DiskError::Unconfirmed(step)) => {
                self.last = Some((stage, step));
                Err(Error::Io)
            }
            Ok(value) => {
                self.last = Some((stage, Step::Verify));
                self.current()?;
                Ok(value)
            }
        }
    }

    fn read_slot(&mut self) -> Result<Slot> {
        let observed = catalogue::execute(self.owner, &self.context.disk, &Command::Read, self.work)
            .map_err(|_| Error::Io)?;
        self.current()?;
        // The service sees only the bytes; also pin the inode and generation.
        if self.slot.is_some_and(|s| s != observed) { return Err(Error::Conflict); }
        self.slot = Some(observed);
        Ok(match observed {
            catalogue::Slot::Empty => Slot::Empty,
            catalogue::Slot::Pending(r) => Slot::Pending(Record::read(CATALOGUE, &r.bytes)?),
            catalogue::Slot::Published(r) => Slot::Published(Record::read(CATALOGUE, &r.bytes)?),
        })
    }

    fn check(&mut self, name: Name, pending: Option<NonZeroU64>) -> Result<()> {
        match (self.action, self.slot, pending) {
            (Action::Create(n), Some(catalogue::Slot::Empty), None) if n == name => (),
            (Action::Create(n), Some(catalogue::Slot::Pending(_)), Some(c))
                if n == name && c == self.issued()?.claim => (),
            (Action::Recover, Some(catalogue::Slot::Pending(r)), Some(c)) => {
                let p = self.owner.pending().ok_or(Error::RecoveryRequired)?;
                self.current()?;
                let a = p.allocation.checked()?;
                if p.name != name || a.claim != c || p.record_inode.get() != r.inode ||
                    a.record_generation != r.generation || a.prepare_time != r.created {
                    return Err(Error::Conflict);
                }
                self.allocation = Some(a);
                self.directory = Some(p.home_inode.map(|inode| home::Home {
                    inode: inode.get(), generation: a.home_generation, claim: c,
                }));
            }
            _ => return Err(Error::Conflict),
        }
        if !self.owner.fresh(name, pending) { return Err(Error::Conflict); }
        self.current()
    }

    fn directory(&mut self, name: Name) -> Result<Option<Home>> {
        if !self.owner.lookup(name) { return Err(Error::Conflict); }
        self.current()?;
        let result = initial::lookup(self.owner, self.context.effective()?, name.as_bytes(),
                                     self.context.parent, self.work).map_err(|_| Error::Io)?;
        self.current()?;
        if !self.owner.lookup(name) { return Err(Error::Conflict); }
        self.current()?;
        let observed = result.map(|(h, _)| h);
        if self.directory.is_some_and(|old| old != observed) { return Err(Error::Conflict); }
        if let (Some(a), Some((h, time))) = (self.allocation, result) {
            if h.claim != a.claim || h.generation != a.home_generation || time != a.home_time {
                return Err(Error::Conflict);
            }
        }
        self.directory = Some(observed);
        Ok(observed.map(|h| Home { attrs: DIRECTORY, claim: h.claim }))
    }
}

// Neither this adapter nor an out-of-order call to any Filesystem method
// is available to a caller. Read methods need a short, checked mutable loan
// for synchronous storage and the caller's thirteen-page workspace.
struct Adapter<'a, T>(RefCell<Attempt<'a, T>>);

impl<T: Owner> Adapter<'_, T> {
    fn with<U>(&self, view: View, op: impl FnOnce(&mut Attempt<'_, T>) -> Result<U>) -> Result<U> {
        let mut a = self.0.try_borrow_mut().map_err(|_| Error::Io)?;
        if a.context.installed != view { return Err(Error::StaleView); }
        a.current()?;
        op(&mut a)
    }
}

impl<T: Owner> Filesystem for Adapter<'_, T> {
    fn installed(&self) -> Result<Option<View>> {
        let mut a = self.0.try_borrow_mut().map_err(|_| Error::Io)?;
        a.current()?;
        Ok(Some(a.context.installed))
    }

    fn slot(&self, view: View) -> Result<Slot> { self.with(view, |a| a.read_slot()) }

    fn check_fresh(&self, view: View, name: Name, pending: Option<NonZeroU64>) -> Result<()> {
        self.with(view, |a| a.check(name, pending))
    }

    fn home(&self, view: View, name: Name) -> Result<Option<Home>> {
        self.with(view, |a| a.directory(name))
    }

    fn new_claim(&mut self, view: View) -> Result<NonZeroU64> {
        self.with(view, |a| {
            let Action::Create(name) = a.action else { return Err(Error::Conflict); };
            if a.slot != Some(catalogue::Slot::Empty) || a.directory != Some(None) ||
                a.allocation.is_some() { return Err(Error::Conflict); }
            let allocation = a.owner.reserve(name).ok_or(Error::Conflict)?.checked()?;
            a.current()?;
            a.allocation = Some(allocation);
            Ok(allocation.claim)
        })
    }

    fn prepare(&mut self, view: View, record: &Record) -> Result<()> {
        self.with(view, |a| {
            let plan = a.issued()?;
            if record.attrs != CATALOGUE || a.slot != Some(catalogue::Slot::Empty) ||
                a.directory != Some(None) { return Err(Error::Conflict); }
            let cmd = Command::Prepare { bytes: &record.bytes, generation: plan.record_generation,
                                         unix_seconds: plan.prepare_time };
            let r = catalogue::execute(a.owner, &a.context.disk, &cmd, a.work);
            let slot = a.mutation(Stage::Prepare, r)?;
            if !matches!(slot, catalogue::Slot::Pending(p) if p.bytes == record.bytes &&
                         p.generation == plan.record_generation && p.created == plan.prepare_time) {
                return Err(Error::Conflict);
            }
            a.slot = Some(slot);
            Ok(())
        })
    }

    fn create_home(&mut self, view: View, name: Name, dir: Home) -> Result<()> {
        self.with(view, |a| {
            let plan = a.issued()?;
            if dir.attrs != DIRECTORY || dir.claim != plan.claim || a.directory != Some(None) ||
                !matches!(a.slot, Some(catalogue::Slot::Pending(_))) { return Err(Error::Conflict); }
            let op = home::Request { account: name.as_bytes(), entry: home::Entry::Directory,
                claim: dir.claim, generation: plan.home_generation, unix_seconds: plan.home_time };
            let r = home::create(a.owner, a.context.effective()?, &op, a.work);
            let receipt = a.mutation(Stage::Directory, r)?;
            if receipt.generation != plan.home_generation || receipt.bytes != 4096 {
                return Err(Error::Conflict);
            }
            a.directory = Some(Some(home::Home { inode: receipt.inode, generation: receipt.generation,
                                                claim: dir.claim }));
            Ok(())
        })
    }

    fn publish(&mut self, view: View, record: &Record) -> Result<()> {
        self.with(view, |a| {
            let Some(catalogue::Slot::Pending(p)) = a.slot else { return Err(Error::Conflict); };
            let Some(Some(home)) = a.directory else { return Err(Error::Conflict); };
            if record.attrs != CATALOGUE || p.bytes != record.bytes { return Err(Error::Conflict); }
            let cmd = Command::Publish { pending: &p, home, unix_seconds: a.issued()?.publish_time };
            let r = catalogue::execute(a.owner, &a.context.disk, &cmd, a.work);
            let slot = a.mutation(Stage::Publish, r)?;
            if slot != catalogue::Slot::Published(p) { return Err(Error::Conflict); }
            a.slot = Some(slot);
            Ok(())
        })
    }
}

/// Exactly one operation. No implicit retry, renewal, ordinary file output,
/// credential access or fallback from a missing separate HOME.
pub fn run<T: Owner>(owner: &mut T, expected: Deployment, action: Action, work: &mut Workspace)
                     -> core::result::Result<Status, Failure> {
    let context = owner.current().ok_or(Failure::Rejected(Error::NotInstalled))?;
    context.validate(expected).map_err(Failure::Rejected)?;
    let mut fs = Adapter(RefCell::new(Attempt {
        owner, work, context, action, slot: None, directory: None, allocation: None, last: None,
    }));
    let result = Service::open(&mut fs, expected).and_then(|s| match action {
        Action::Inspect => s.status(),
        Action::Create(name) => s.create(name.as_bytes()),
        Action::Recover => s.recover(),
    });
    let a = fs.0.get_mut();
    match result.and_then(|status| { a.current()?; Ok(status) }) {
        Ok(status) => Ok(status),
        Err(e) => match a.last {
            None => Err(Failure::Rejected(e)),
            Some((stage, step)) => {
                a.owner.quarantine();
                Err(Failure::Quarantined(stage, step))
            }
        },
    }
}

#[cfg(os_ext4_first_claims)]
#[path = "offline_v1/claims.rs"]
pub mod claims;
