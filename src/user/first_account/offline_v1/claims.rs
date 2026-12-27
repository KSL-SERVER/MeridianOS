//! One-use bridge to an independently protected, append-only control book.
//! No device discovery, approval issuer, recovery of dirty media or login.
use super::{Action, Allocation, Binding, Command, Context, Deployment, DiskError, Error,
            Failure, Name, NonZeroU32, NonZeroU64, Owner, Pending, Record, Source, Status,
            Workspace, catalogue, home};
use meridian_slot::ordered::{Exclusive, home::catalogue::claims::{self, Marker, Operation}};
pub use meridian_slot::ordered::home::catalogue::claims::{Ticket, LIMIT};

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Task {
    Create,
    /// Only check the independently expected, latest control record.
    VerifySpent,
    /// Separate, fresh authorization for a reconciled, clean pending setup.
    Resume { record: NonZeroU32, directory: Option<NonZeroU32> },
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Permit {
    pub context: Context,
    pub ticket: Ticket,
    pub name: Name,
    pub task: Task,
}

/// Both independent sources must already hold all locks. No Live, rescue,
/// mounted media, hidden aliases or issuance from disk observations.
/// take consumes the one-shot authorization in protected state, even if
/// validation fails. current rechecks the entire operation and deadlines;
/// retire must not re-enable a spent holder. Neither method releases locks.
/// The owners enforce durable monotonic floors and reconcile any uncertain
/// issuance BEFORE a new holder may be obtained. Never reuse a range.
pub trait Holder {
    fn take(&mut self) -> Option<Permit>;
    fn current(&mut self) -> Option<Permit>;
    fn quarantine(&mut self);
    fn retire(&mut self);
}

/// Independently authorize the exact target requests, check both volumes,
/// ancestry, reservation status and the full binding under each I/O lock.
pub trait Target: Holder + catalogue::Authorized + home::Authorized + Source {
    fn fresh(&mut self, name: Name, pending: Option<NonZeroU64>) -> bool;
    fn lookup(&mut self, name: Name) -> bool;
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Outcome { Spent, Locked }

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Stop {
    /// No append attempted here. Never evidence that a number is available.
    Refused(Error),
    /// No target write. Unconfirmed means all media have been isolated.
    Book(DiskError),
    /// Confirmed spent; a target failure never frees the reservation.
    Spent(Failure),
}

struct Gate<'a, T, C> {
    target: &'a mut T,
    control: &'a mut C,
    permit: Permit,
    allocation: Allocation,
    bytes: [u8; 120],
    journal: Option<&'a mut Workspace>,
    error: Option<DiskError>,
    spent: bool,
    isolated: bool,
    write_to: Option<Binding>,
}

impl<T: Target, C: Holder + Exclusive> Gate<'_, T, C> {
    fn active(&mut self) -> bool {
        !self.isolated && self.error.is_none() &&
            self.target.current() == Some(self.permit) && self.control.current() == Some(self.permit)
    }

    fn target_io(&mut self, id: &Binding, write: bool) -> bool {
        let disk = self.permit.context.disk;
        (!write || self.spent && self.write_to == Some(*id)) &&
            (*id == disk.root || Some(*id) == disk.home) && self.active()
    }

    fn book(&mut self) -> Option<Allocation> {
        let work = self.journal.take()?;
        let op = if self.permit.task == Task::Create { Operation::Append }
                 else { Operation::VerifySpent };
        let bytes = self.bytes;
        let m = Marker { ticket: self.permit.ticket, target: self.permit.context.disk, bytes: &bytes };
        match claims::execute(ControlPort(self), &m, op, work) {
            Ok(()) => { self.spent = true; Some(self.allocation) }
            Err(e) => {
                self.error = Some(e);
                if matches!(e, DiskError::Unconfirmed(_)) { self.quarantine(); }
                None
            }
        }
    }
}

// Only the append/verification call can borrow the separate control port.
// Neither its reads nor its writes can ever fall through to a target.
struct ControlPort<'a, 'b, T, C>(&'a mut Gate<'b, T, C>);

impl<T: Target, C: Holder + Exclusive> claims::Authorized for ControlPort<'_, '_, T, C> {
    fn authorize(&mut self, m: &Marker<'_>, op: Operation) -> bool {
        let g = &mut self.0;
        !g.spent && m.ticket == g.permit.ticket && m.target == g.permit.context.disk &&
            *m.bytes == g.bytes && (op == Operation::Append) == (g.permit.task == Task::Create) &&
            g.active()
    }
}

impl<T: Target, C: Holder + Exclusive> Exclusive for ControlPort<'_, '_, T, C> {
    fn read(&mut self, id: &Binding, i: u32, p: &mut [u8; 4096]) -> bool {
        let g = &mut self.0;
        *id == g.permit.ticket.control && i < id.blocks && g.active() &&
            g.control.read(id, i, p) && g.active()
    }
    fn write(&mut self, id: &Binding, i: u32, p: &[u8; 4096]) -> bool {
        let g = &mut self.0;
        g.permit.task == Task::Create && *id == g.permit.ticket.control && i < id.blocks &&
            g.active() && g.control.write(id, i, p) && g.active()
    }
    fn flush(&mut self, id: &Binding) -> bool {
        let g = &mut self.0;
        g.permit.task == Task::Create && *id == g.permit.ticket.control && g.active() &&
            g.control.flush(id) && g.active()
    }
}

impl<T: Target, C: Holder + Exclusive> Exclusive for Gate<'_, T, C> {
    fn read(&mut self, id: &Binding, i: u32, p: &mut [u8; 4096]) -> bool {
        i < id.blocks && self.target_io(id, false) &&
            Exclusive::read(self.target, id, i, p) && self.active()
    }
    fn write(&mut self, id: &Binding, i: u32, p: &[u8; 4096]) -> bool {
        i < id.blocks && self.target_io(id, true) && self.target.write(id, i, p) && self.active()
    }
    fn flush(&mut self, id: &Binding) -> bool {
        self.target_io(id, true) && self.target.flush(id) && self.active()
    }
}

impl<T: Target, C: Holder + Exclusive> Source for Gate<'_, T, C> {
    fn read(&mut self, id: &Binding, i: u32, p: &mut [u8; 4096]) -> bool {
        i < id.blocks && self.target_io(id, false) && Source::read(self.target, id, i, p) &&
            self.active()
    }
}

impl<T: Target, C: Holder + Exclusive> catalogue::Authorized for Gate<'_, T, C> {
    fn authorize(&mut self, view: &catalogue::View, cmd: &Command<'_>) -> bool {
        self.write_to = None;
        let a = self.allocation;
        if *view != self.permit.context.disk || !self.active() { return false; }
        let exact = match cmd {
            Command::Read => true,
            Command::Prepare { bytes, generation, unix_seconds } => self.spent &&
                self.permit.task == Task::Create && **bytes == self.bytes &&
                *generation == a.record_generation && *unix_seconds == a.prepare_time,
            Command::Publish { pending, home, unix_seconds } => self.spent &&
                pending.bytes == self.bytes && pending.generation == a.record_generation &&
                pending.created == a.prepare_time && home.generation == a.home_generation &&
                home.claim == a.claim && *unix_seconds == a.publish_time,
        };
        if !exact || !catalogue::Authorized::authorize(self.target, view, cmd) || !self.active() {
            return false;
        }
        if *cmd != Command::Read { self.write_to = Some(view.root); }
        true
    }
}

impl<T: Target, C: Holder + Exclusive> home::Authorized for Gate<'_, T, C> {
    fn authorize(&mut self, id: &Binding, request: &home::Request<'_>) -> Option<home::Grant> {
        self.write_to = None;
        let a = self.allocation;
        if !self.spent || self.permit.context.effective().ok()? != id ||
            request.account != self.permit.name.as_bytes() || request.entry != home::Entry::Directory ||
            request.generation != a.home_generation || request.claim != a.claim ||
            request.unix_seconds != a.home_time || !self.active() { return None; }
        let grant = home::Authorized::authorize(self.target, id, request)?;
        if grant != (home::Grant::FirstAccount { pending: a.claim }) || !self.active() { return None; }
        self.write_to = Some(*id);
        Some(grant)
    }
}

impl<T: Target, C: Holder + Exclusive> Owner for Gate<'_, T, C> {
    fn current(&mut self) -> Option<Context> { self.active().then_some(self.permit.context) }
    fn fresh(&mut self, name: Name, pending: Option<NonZeroU64>) -> bool {
        name == self.permit.name && pending == self.spent.then_some(self.allocation.claim) &&
            self.active() && self.target.fresh(name, pending) && self.active()
    }
    fn lookup(&mut self, name: Name) -> bool {
        name == self.permit.name && self.active() && self.target.lookup(name) && self.active()
    }
    fn reserve(&mut self, name: Name) -> Option<Allocation> {
        if self.permit.task != Task::Create || self.permit.name != name { return None; }
        self.book()
    }
    fn pending(&mut self) -> Option<Pending> {
        let Task::Resume { record, directory } = self.permit.task else { return None; };
        Some(Pending { name: self.permit.name, allocation: self.book()?,
                       record_inode: record, home_inode: directory })
    }
    fn quarantine(&mut self) {
        self.isolated = true;
        self.target.quarantine();
        self.control.quarantine();
    }
}

fn attempt<T: Target, C: Holder + Exclusive>(target: &mut T, control: &mut C,
        deployment: Deployment, permit: Permit, journal: &mut Workspace, setup: &mut Workspace)
        -> Result<Outcome, Stop> {
    permit.context.validate(deployment).map_err(Stop::Refused)?;
    let ticket = permit.ticket;
    let ids = ticket.ids().ok_or(Stop::Refused(Error::Conflict))?;
    let bytes = Record::reservation(deployment, permit.context.installed, permit.name, ids.claim)
        .map_err(Stop::Refused)?.bytes;
    let marker = Marker { ticket, target: permit.context.disk, bytes: &bytes };
    if !marker.valid() { return Err(Stop::Refused(Error::WrongMount)); }
    let allocation = Allocation { claim: ids.claim, record_generation: ids.record,
        home_generation: ids.home, prepare_time: ticket.issued + 1, home_time: ticket.issued + 2,
        publish_time: ticket.issued + 3 };
    let mut gate = Gate { target, control, permit, allocation, bytes, journal: Some(journal),
        error: None, spent: false, isolated: false, write_to: None };
    let action = match permit.task {
        Task::Create => Action::Create(permit.name),
        Task::Resume { .. } => Action::Recover,
        Task::VerifySpent => {
            gate.book();
            if let Some(e) = gate.error { return Err(Stop::Book(e)); }
            return if gate.spent && gate.active() { Ok(Outcome::Spent) }
                   else { Err(Stop::Refused(Error::StaleView)) };
        }
    };
    let result = super::run(&mut gate, deployment, action, setup);
    if let Some(e) = gate.error { return Err(Stop::Book(e)); }
    match result {
        Ok(Status::Locked(name)) if gate.spent && name == permit.name => Ok(Outcome::Locked),
        // Resume of an empty or already-published target is never a new setup.
        Ok(_) => Err(Stop::Refused(Error::RecoveryRequired)),
        Err(Failure::Rejected(e)) if !gate.spent => Err(Stop::Refused(e)),
        Err(failure) => Err(Stop::Spent(failure)),
    }
}

/// Each holder is taken and retired once. Keep both protected sources and
/// all control, ROOT and optional HOME leases independent and exclusive
/// until retirement. Neither availability nor rights follow from a result.
pub fn run<T: Target, C: Holder + Exclusive>(target: &mut T, control: &mut C,
        deployment: Deployment, name: Name, task: Task, journal: &mut Workspace,
        setup: &mut Workspace) -> Result<Outcome, Stop> {
    let t = target.take();
    let c = control.take();
    let result = match (t, c) {
        (Some(p), Some(q)) if p == q && p.name == name && p.task == task =>
            attempt(target, control, deployment, p, journal, setup),
        _ => Err(Stop::Refused(Error::NotInstalled)),
    };
    if c.is_some() { control.retire(); }
    if t.is_some() { target.retire(); }
    result
}
