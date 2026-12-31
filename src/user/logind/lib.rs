//! Private, single-terminal logind driver. See README.md for the trusted
//! adapters. No password, user-supplied credential or process ID crosses here.
#![no_std]
#![forbid(unsafe_code)]

use core::num::{NonZeroU32, NonZeroU64 as Serial};
use first_account::{Attributes, Deployment, Home, Name, Status, View, CATALOGUE};

pub mod bootstrap_v1;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Unavailable;
pub type Result<T> = core::result::Result<T, Unavailable>;

/// A protected service instance fixes one installed view and secure terminal.
/// The numbers correlate operations; they are not capabilities.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Binding {
    pub service: Serial,
    pub terminal: Serial,
    pub view: View,
    pub tick_hz: NonZeroU32,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Identity {
    pub uid: u32,
    pub gid: u32,
    pub extra: [u32; 7],
    pub umask: u16,
    pub children: bool,
}

impl Identity {
    #[inline]
    fn ordinary(&self) -> bool {
        let valid = |id: u32| (1000..u32::MAX).contains(&id);
        if !valid(self.uid) || !valid(self.gid) || self.umask > 0o777 {
            return false;
        }
        let mut previous = 0;
        for group in self.extra {
            if group == 0 {
                previous = u32::MAX;
            } else if !valid(group) || group == self.gid || group <= previous {
                return false;
            } else {
                previous = group;
            }
        }
        true
    }
}

/// Metadata only. An active login verifier must exist in the protected
/// credential store. Neither the verifier nor the secret belongs here.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct PasswordRef {
    pub attrs: Attributes,
    pub owner_claim: Serial,
    pub revision: Serial,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Account {
    pub attrs: Attributes,
    pub name: Name,
    pub claim: Serial,
    pub revision: Serial,
    pub identity: Identity,
    pub home: Home,
}

impl Account {
    /// Validate ordinary subject metadata only. Does not prove that the
    /// account is enabled, protected, current, or authorized for login.
    #[inline]
    pub fn matches(&self, name: Name) -> bool {
        self.name == name
            && self.identity.ordinary()
            && self.attrs == CATALOGUE
            && self.home.claim == self.claim
            && self.home.attrs.uid == self.identity.uid
            && self.home.attrs.gid == self.identity.gid
            && self.home.attrs.mode == 0o700
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Lookup {
    Missing,
    Locked,
    /// This eligible account still needs a separate login-password check.
    Enabled(Account),
}

impl From<Status> for Lookup {
    fn from(status: Status) -> Self {
        match status {
            Status::Unconfigured => Self::Missing,
            Status::Pending | Status::Locked(_) => Self::Locked,
        }
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Request {
    pub service: Serial,
    pub sequence: Serial,
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Challenge {
    pub request: Request,
    pub account: Account,
    pub password: PasswordRef,
    pub deadline: u64,
}

pub enum Verification {
    Pending,
    Denied,
    /// Only signals that redemption can be attempted. Not a grant.
    Checked,
}

/// Confirmation of the broker's transaction. Never exported to the terminal.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Session {
    pub request: Request,
    pub id: Serial,
    pub view: Serial,
    pub identity: Identity,
}

/// Observed by the trusted owner, not selected by an incoming message.
pub enum SessionState {
    Current,
    Logout,
    Locked,
    Revoked,
    Exited,
}

/// Trusted, exclusive process-local adapter. All operations are bounded and
/// independently check the real caller, pinned view and terminal. A lost
/// binding must still allow cleanup of the original transaction.
pub trait BrokerV1 {
    /// Only for a fresh or still valid, fully provisioned installed service.
    fn binding(&self) -> Result<Binding>;
    fn ticks(&self) -> Result<u64>;
    /// Dedicated init channels, not the login terminal.
    /// Commit readiness at most once per service, for this exact binding.
    fn ready(&mut self, binding: &Binding, bytes: &[u8]) -> Result<()>;
    fn control(&mut self, out: &mut [u8; 64]) -> Result<Option<usize>>;

    /// Take one complete attempt from secure terminal custody. Only its
    /// public name leaves the provider. None never reserves a transaction.
    /// Bind this exact absolute deadline to the request before retaining it.
    /// Check the current bound clock and refuse expiry; never rebase the
    /// deadline after input custody, queueing, or worker handoff.
    fn capture(&mut self, request: Request, deadline: u64, name: &mut [u8; 24])
        -> Result<Option<usize>>;
    /// Both lookups are restricted to this exact captured subject. The second
    /// returns nothing for locked, service, personal or unsupported credentials.
    fn lookup(&self, request: Request, name: Name) -> Result<Lookup>;
    fn login_password(&self, request: Request, owner: Serial) -> Result<Option<PasswordRef>>;
    /// Submit at most once, then poll the protected verifier. A negative
    /// policy or authentication decision is not a transport failure.
    fn submit(&mut self, challenge: &Challenge) -> Result<()>;
    fn check(&mut self, challenge: &Challenge) -> Result<Verification>;
    /// Atomically revalidate, consume the exact successful check once, and
    /// commit its ordinary session. None is rejection, Err is indeterminate.
    fn redeem(&mut self, challenge: &Challenge) -> Result<Option<Session>>;
    /// Check the original owner's still-active, unlocked and unchanged session.
    fn state(&self, session: &Session) -> Result<SessionState>;
    /// Idempotent even on lost acknowledgements. Success means no remaining
    /// proof, staged secret, unlocked keyring or session for this request.
    fn release(&mut self, request: Request) -> Result<()>;
}

/// Supervisor observations only. No event conveys a credential.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Event {
    Idle,
    Checking,
    Denied,
    Active,
    Ended,
    CleanupPending,
    Stopped,
    Failed,
}

enum Phase {
    Idle,
    Checking(Challenge),
    Active(Session),
    Releasing(Event),
    Done(Event),
}

/// Trusted, process-local handoff. Neither the deployment nor the binding
/// may be reconstructed from a startup record or from the broker's reply.
/// Deliberately no public constructor. A callback alone is not a handoff.
pub struct Installed<'a> {
    expected: Deployment,
    binding: Binding,
    broker: &'a mut dyn BrokerV1,
}

#[must_use = "Drive cleanup to completion; a lost driver requires broker-side revocation"]
pub struct Service<'a> {
    broker: &'a mut dyn BrokerV1,
    binding: Binding,
    clock: u64,
    sequence: u64,
    last_session: u64,
    outstanding: Option<Request>,
    phase: Phase,
}

fn stopping(broker: &mut dyn BrokerV1) -> Result<bool> {
    let mut buf = [0; 64];
    match broker.control(&mut buf)? {
        None => Ok(false),
        Some(n) if buf.get(..n) == Some(b"stop-v1") => Ok(true),
        _ => Err(Unavailable),
    }
}

impl<'a> Service<'a> {
    /// The deployment is an independent trusted expectation, not terminal input.
    pub fn open(expected: Deployment, broker: Option<&'a mut dyn BrokerV1>) -> Result<Self> {
        let broker = broker.ok_or(Unavailable)?;
        let binding = broker.binding()?;
        Self::start(expected, binding, broker)
    }

    /// No default deployment, terminal or verifier. The broker must match
    /// the independently provisioned binding *before* advertising readiness.
    pub fn open_installed(assignment: Option<Installed<'a>>, tick_hz: u32) -> Result<Self> {
        let Installed { expected, binding, broker } = assignment.ok_or(Unavailable)?;
        if binding.tick_hz.get() != tick_hz || broker.binding()? != binding {
            return Err(Unavailable);
        }
        Self::start(expected, binding, broker)
    }

    fn start(expected: Deployment, binding: Binding, broker: &'a mut dyn BrokerV1) -> Result<Self> {
        expected.validate(binding.view).map_err(|_| Unavailable)?;
        let mut service = Self {
            broker,
            binding,
            clock: 0,
            sequence: 0,
            last_session: 0,
            outstanding: None,
            phase: Phase::Idle,
        };
        if service.refresh()? {
            return Err(Unavailable);
        }
        service.deadline()?;
        service.broker.ready(&binding, b"ready-v1")?;
        Ok(service)
    }

    fn refresh(&mut self) -> Result<bool> {
        if stopping(self.broker)? {
            return Ok(true);
        }
        if self.broker.binding()? != self.binding {
            return Err(Unavailable);
        }
        let now = self.broker.ticks()?;
        if now < self.clock || now == u64::MAX {
            return Err(Unavailable);
        }
        self.clock = now;
        Ok(false)
    }

    fn deadline(&self) -> Result<u64> {
        self.clock.checked_add(u64::from(self.binding.tick_hz.get()) * 30)
            .filter(|end| *end != u64::MAX)
            .ok_or(Unavailable)
    }

    /// One nonblocking pass. Cleanup has priority over all new work.
    pub fn poll(&mut self) -> Event {
        match self.phase {
            Phase::Done(event) => return event,
            Phase::Releasing(event) => return self.finish(event),
            _ => (),
        }
        match self.advance() {
            Ok(event) => event,
            Err(_) => self.finish(Event::Failed),
        }
    }

    /// Shutdown requested while parked between polls. Do not turn an
    /// earlier failure into a successful stop or forget pending cleanup.
    pub fn stop(&mut self) -> Event {
        match self.phase {
            Phase::Done(event) => event,
            Phase::Releasing(Event::Failed) => self.finish(Event::Failed),
            _ => self.finish(Event::Stopped),
        }
    }

    fn advance(&mut self) -> Result<Event> {
        if self.refresh()? {
            return Ok(self.finish(Event::Stopped));
        }
        match self.phase {
            Phase::Idle => self.capture(),
            Phase::Checking(challenge) => self.verify(challenge),
            Phase::Active(session) => self.observe(session),
            Phase::Done(_) | Phase::Releasing(_) => Err(Unavailable),
        }
    }

    fn subject(&self, request: Request, name: Name) -> Result<Option<(Account, PasswordRef)>> {
        let row = match self.broker.lookup(request, name)? {
            Lookup::Enabled(row) if row.matches(name) => row,
            _ => return Ok(None),
        };
        match self.broker.login_password(request, row.claim)? {
            Some(record) if record.attrs == CATALOGUE && record.owner_claim == row.claim => {
                Ok(Some((row, record)))
            }
            _ => Ok(None),
        }
    }

    fn capture(&mut self) -> Result<Event> {
        let next = self.sequence.checked_add(1).ok_or(Unavailable)?;
        let request = Request {
            service: self.binding.service,
            sequence: Serial::new(next).ok_or(Unavailable)?,
        };
        let deadline = self.deadline()?;
        let mut data = [0; 24];
        // Record the cleanup key before the first operation whose reply can
        // be lost. A confirmed empty poll is the sole no-reservation result.
        self.outstanding = Some(request);
        let Some(len) = self.broker.capture(request, deadline, &mut data)? else {
            self.outstanding = None;
            return Ok(Event::Idle);
        };
        self.sequence = next;
        let Some(name) = data.get(..len).and_then(|s| Name::parse(s).ok()) else {
            return Ok(self.finish(Event::Denied));
        };
        let Some((account, password)) = self.subject(request, name)? else {
            return Ok(self.finish(Event::Denied));
        };
        let challenge = Challenge { request, account, password, deadline };
        self.broker.submit(&challenge)?;
        self.phase = Phase::Checking(challenge);
        Ok(Event::Checking)
    }

    fn verify(&mut self, challenge: Challenge) -> Result<Event> {
        if self.clock >= challenge.deadline {
            return Ok(self.finish(Event::Denied));
        }
        match self.broker.check(&challenge)? {
            Verification::Pending => return Ok(Event::Checking),
            Verification::Denied => return Ok(self.finish(Event::Denied)),
            Verification::Checked => (),
        }
        let row = challenge.account;
        if self.subject(challenge.request, row.name)? != Some((row, challenge.password)) {
            return Ok(self.finish(Event::Denied));
        }
        if self.refresh()? {
            return Ok(self.finish(Event::Stopped));
        }
        if self.clock >= challenge.deadline {
            return Ok(self.finish(Event::Denied));
        }
        // The check and lookup above convey no authority. Only the broker
        // may commit, under the same lock as its final authoritative checks.
        let Some(session) = self.broker.redeem(&challenge)? else {
            return Ok(self.finish(Event::Denied));
        };
        if session.request != challenge.request
            || session.id.get() <= self.last_session
            || session.view != self.binding.view.root.view_generation
            || session.identity != row.identity
        {
            return Err(Unavailable);
        }
        self.last_session = session.id.get();
        self.observe(session)
    }

    fn observe(&mut self, session: Session) -> Result<Event> {
        match self.broker.state(&session)? {
            SessionState::Current => {
                self.phase = Phase::Active(session);
                Ok(Event::Active)
            }
            _ => Ok(self.finish(Event::Ended)),
        }
    }

    fn finish(&mut self, event: Event) -> Event {
        if let Some(request) = self.outstanding {
            if self.broker.release(request).is_err() {
                self.phase = Phase::Releasing(event);
                return Event::CleanupPending;
            }
            self.outstanding = None;
        }
        self.phase = match event {
            Event::Denied | Event::Ended => Phase::Idle,
            _ => Phase::Done(event),
        };
        event
    }
}

impl Drop for Service<'_> {
    fn drop(&mut self) {
        // Best effort only. The broker must also revoke on process death,
        // enforce per-access checks and quarantine any unresolved terminal.
        if let Some(request) = self.outstanding {
            let _ = self.broker.release(request);
        }
    }
}
