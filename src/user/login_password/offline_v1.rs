//! Explicit offline composition only. No installed provider or new ABI.
//! MFAC is locked seed material, never the authority for an enabled login.
//! See docs/ext4.md for the external trust and lifetime requirements.
use super::{
    prepare, reference, valid, verify, Account, Binding, Challenge, Deployment, EnrollmentV1,
    Lookup, Metadata, PasswordRef, RandomV1, Request, Reservation, Result, Unavailable, VaultV1,
    Verification, View, MAX_BYTES, RANDOM_BYTES, RECORD_BYTES,
};
use core::cell::RefCell;
use core::num::NonZeroU32;
use first_account::{HomeLocation, Mount, Name, DIRECTORY};
use meridian_slot::ordered::{
    home::{catalogue::vault_v1::{self as slot, Authorized, File, Pin}, Workspace},
    audit::Source, Binding as Lease, Error, Exclusive, Step,
};

#[path = "revision_v1.rs"]
pub mod revision_v1;

fn mounted(m: Mount, id: Lease) -> bool {
    m.view_generation.get() == id.view && m.mount_generation.get() == id.mount
        && m.volume.partuuid == id.partuuid && m.volume.fs_uuid == id.fs_uuid
}

// The storage side separately checks the exact canonical locked record,
// physical file identities, lease epoch and effective protected directory.
fn matches(expected: Deployment, view: View, pin: &Pin, a: &Account, p: PasswordRef) -> bool {
    let name = a.name.as_bytes();
    let seed = &pin.account.bytes;
    expected.validate(view).is_ok() && mounted(view.root, pin.view.root)
        && match (view.home, pin.view.home) {
            (HomeLocation::InRoot, None) => true,
            (HomeLocation::Mounted(m), Some(id)) => mounted(m, id),
            _ => false,
        }
        && valid(a, p) && a.home.attrs == DIRECTORY && a.claim == pin.home.claim
        && pin.account_revision == a.revision && pin.password_revision == p.revision
        && seed[8..16] == a.claim.get().to_le_bytes()
        && &seed[96..96 + name.len()] == name && seed[96 + name.len()..].iter().all(|b| *b == 0)
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Setup {
    pub pin: Pin,
    pub target: Reservation,
    pub generation: NonZeroU32,
    pub unix_seconds: u32,
}

/// A distinct, independently authorized first-setup reservation. Recheck
/// role, non-reuse of revisions, actual secure terminal and policy at every
/// operation. Neither the reported setup values nor MFAC grant these rights.
pub trait FirstV1: Authorized + Exclusive + RandomV1 {
    fn reserved(&self) -> Result<Setup>;
    fn take_confirmed(&mut self, setup: &Setup, out: &mut [u8; MAX_BYTES]) -> Result<usize>;
}

struct Enroller<'a, P> {
    provider: &'a mut P,
    work: &'a mut Workspace,
    setup: Setup,
    result: Option<core::result::Result<File, Error>>,
}

impl<P: FirstV1> RandomV1 for Enroller<'_, P> {
    fn fill(&mut self, out: &mut [u8; RANDOM_BYTES]) -> Result<()> {
        self.reservation()?;
        self.provider.fill(out)
    }
}

impl<P: FirstV1> EnrollmentV1 for Enroller<'_, P> {
    fn reservation(&self) -> Result<Reservation> {
        if self.result.is_some() || self.provider.reserved()? != self.setup {
            return Err(Unavailable);
        }
        Ok(self.setup.target)
    }

    fn take_confirmed(&mut self, target: &Reservation, out: &mut [u8; MAX_BYTES]) -> Result<usize> {
        if self.reservation()? != *target { return Err(Unavailable); }
        self.provider.take_confirmed(&self.setup, out)
    }

    fn stage(&mut self, target: &Reservation, record: &[u8; RECORD_BYTES]) -> Result<()> {
        if self.reservation()? != *target { return Err(Unavailable); }
        let s = &self.setup;
        let result = slot::stage(self.provider, &s.pin, s.generation, s.unix_seconds, record, self.work);
        self.result = Some(result);
        result.map(|_| ()).map_err(|_| Unavailable)
    }
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub enum Failure {
    Rejected,
    Quarantine(Step),
}

/// One no-replace preparation only. A successful receipt is NOT a grant,
/// activation or enabled account. Do not retry an uncertain transaction.
pub fn stage<P: FirstV1>(expected: Deployment, pinned: View, provider: Option<&mut P>,
                         work: &mut Workspace) -> core::result::Result<File, Failure> {
    let provider = provider.ok_or(Failure::Rejected)?;
    let setup = provider.reserved().map_err(|_| Failure::Rejected)?;
    let t = &setup.target;
    if t.view != pinned || !matches(expected, pinned, &setup.pin, &t.account, t.password)
        || !(1..=0x7fff_ffff).contains(&setup.unix_seconds)
    {
        return Err(Failure::Rejected);
    }
    slot::vacant(provider, &setup.pin, work).map_err(|_| Failure::Rejected)?;
    let mut e = Enroller { provider, work, setup, result: None };
    match (prepare(expected, pinned, Some(&mut e)), e.result) {
        (Ok(()), Some(Ok(file))) => Ok(file),
        (_, Some(Err(Error::Unconfirmed(step)))) => Err(Failure::Quarantine(step)),
        (_, Some(Ok(_))) => Err(Failure::Quarantine(Step::Verify)),
        _ => Err(Failure::Rejected),
    }
}

/// Requires an independent, durable authorization for this precise account
/// and staged file. A locked, missing or revoked subject never suffices.
#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Approval {
    pub binding: Binding,
    pub request: Request,
    pub deadline: u64,
    pub subject: Lookup,
    pub password: PasswordRef,
    pub pin: Pin,
    pub file: File,
}

/// Read-only storage plus secure request custody. On every call also
/// validate the current protected service, exact captured name, terminal,
/// generations, policy, rate limit and deadline. No session issuance.
pub trait LoginV1: Authorized + Source + RandomV1 {
    fn current(&self, request: Request) -> Result<Option<Approval>>;
    fn ticks(&self) -> Result<u64>;
    fn take_once(&mut self, challenge: &Challenge, out: &mut [u8; MAX_BYTES])
        -> Result<Option<usize>>;
}

// Own a single scoped mutable loan, including inside VaultV1::load(&self).
// No recursion, global callback, retained work area or cached record.
struct Reader<'a, P> {
    loan: RefCell<(&'a mut P, &'a mut Workspace)>,
    approval: Approval,
}

impl<P: LoginV1> Reader<'_, P> {
    fn check(&self, p: &P) -> Result<()> {
        let a = self.approval;
        let now = p.ticks()?;
        if now >= a.deadline || a.deadline == u64::MAX
            || a.deadline - now > 30 * u64::from(a.binding.tick_hz.get())
            || p.current(a.request)? != Some(a)
        {
            return Err(Unavailable);
        }
        Ok(())
    }
}

impl<P: LoginV1> RandomV1 for Reader<'_, P> {
    fn fill(&mut self, out: &mut [u8; RANDOM_BYTES]) -> Result<()> {
        self.binding()?;
        self.loan.get_mut().0.fill(out)
    }
}

impl<P: LoginV1> VaultV1 for Reader<'_, P> {
    fn binding(&self) -> Result<Binding> {
        self.check(self.loan.try_borrow().map_err(|_| Unavailable)?.0)?;
        Ok(self.approval.binding)
    }

    fn ticks(&self) -> Result<u64> {
        self.loan.try_borrow().map_err(|_| Unavailable)?.0.ticks()
    }

    fn load(&self, request: Request, out: &mut [u8; RECORD_BYTES]) -> Result<Option<Metadata>> {
        let a = &self.approval;
        if a.request != request { return Ok(None); }
        let mut loan = self.loan.try_borrow_mut().map_err(|_| Unavailable)?;
        let (p, work) = &mut *loan;
        self.check(p)?;
        slot::read(*p, &a.pin, a.file, work, out).map_err(|_| Unavailable)?;
        self.check(p)?;
        Ok(Some(Metadata { subject: a.subject, reference: a.password, file_length: slot::BYTES }))
    }

    fn take_once(&mut self, challenge: &Challenge, out: &mut [u8; MAX_BYTES]) -> Result<Option<usize>> {
        self.binding()?;
        self.loan.get_mut().0.take_once(challenge, out)
    }
}

/// Private worker state only. Not a credential, session, or logind ABI.
pub struct Attempt {
    expected: Deployment,
    approval: Approval,
}

/// Resolve only the captured ordinary subject. Inspect both protected files
/// first; never return a verifier, salt, or privileged handle to the broker.
pub fn lookup<P: LoginV1>(expected: Deployment, pinned: Binding, request: Request, name: Name,
        provider: Option<&mut P>, work: &mut Workspace) -> Result<Option<Attempt>> {
    let p = provider.ok_or(Unavailable)?;
    if request.service != pinned.service { return Err(Unavailable); }
    let Some(a) = p.current(request)? else { return Ok(None); };
    let Lookup::Enabled(account) = a.subject else { return Ok(None); };
    if a.binding != pinned || a.request != request || account.name != name ||
        !matches(expected, pinned.view, &a.pin, &account, a.password)
    {
        return Ok(None);
    }
    let reader = Reader { loan: RefCell::new((p, work)), approval: a };
    if reference(expected, pinned, Some(&reader), request, account.claim)? != Some(a.password) {
        return Ok(None);
    }
    Ok(Some(Attempt { expected, approval: a }))
}

impl Attempt {
    pub fn subject(&self) -> Lookup { self.approval.subject }

    /// Fresh metadata check for BrokerV1::login_password on this request.
    pub fn password<P: LoginV1>(&self, owner: core::num::NonZeroU64, provider: Option<&mut P>,
                                work: &mut Workspace) -> Result<Option<PasswordRef>> {
        let a = self.approval;
        let reader = Reader { loan: RefCell::new((provider.ok_or(Unavailable)?, work)), approval: a };
        reference(self.expected, a.binding, Some(&reader), a.request, owner)
    }

    /// Run once in the protected worker, not the logind polling thread.
    /// Input custody must also enforce one-shot use across worker restart.
    pub fn check<P: LoginV1>(self, challenge: &Challenge, provider: Option<&mut P>,
                             work: &mut Workspace) -> Result<Verification> {
        let a = self.approval;
        if a.request != challenge.request || a.deadline != challenge.deadline ||
            a.password != challenge.password || a.subject != Lookup::Enabled(challenge.account)
        {
            return Ok(Verification::Denied);
        }
        let mut reader = Reader { loan: RefCell::new((provider.ok_or(Unavailable)?, work)), approval: a };
        verify(self.expected, a.binding, Some(&mut reader), challenge)
    }
}
