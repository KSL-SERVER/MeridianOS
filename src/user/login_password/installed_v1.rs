//! Read-only D-029 credential-side adapter. A verified disk record is a
//! constraint, never the source of activation, revision, policy or authority.
use super::{
    crypto, header, reference, supplied, valid, verify, Account, Binding, Challenge,
    Deployment, Lookup, Metadata, PasswordRef, RandomV1, Request, Result, Serial,
    Unavailable, VaultV1, Verification, View, HEADER, MAX_BYTES, PREFIX, RANDOM_BYTES,
    RECORD_BYTES, TAG,
};
use core::{cell::Cell, sync::atomic::{AtomicBool, Ordering}};
use first_account::{HomeLocation, Name, Record, DIRECTORY};
pub use super::installed_read::Loan;

/// Independent owner state for one enabled ordinary account. The owner
/// pins the actual build and volumes, enforces durable anti-rollback and
/// invalidates this nonreusable generation on any lock, change or loss.
/// Never initialize it from probed bytes, service messages or user input.
#[derive(Clone, Copy)]
pub struct Scope {
    pub generation: Serial,
    pub view: View,
    pub inventory: Serial,
    pub account: Account,
    pub password: PasswordRef,
    /// SHA-256 of the independently approved 120 B MFAC then 184 B MLPV.
    pub records_sha256: [u8; 32],
}

impl Scope {
    fn same(&self, other: &Self) -> bool {
        self.generation == other.generation && self.view == other.view &&
            self.inventory == other.inventory && self.account == other.account &&
            self.password == other.password && crypto::equal(&self.records_sha256, &other.records_sha256)
    }

    fn validate(&self, expected: Deployment) -> Result<()> {
        expected.validate(self.view).map_err(|_| Unavailable)?;
        let root = self.view.root;
        if !valid(&self.account, self.password) || self.account.home.attrs != DIRECTORY ||
            crypto::equal(&self.records_sha256, &[0; 32]) ||
            crypto::equal(&self.records_sha256, &[0xff; 32]) ||
            root.view_generation >= self.inventory || self.inventory >= root.mount_generation ||
            matches!(self.view.home, HomeLocation::Mounted(h) if h.mount_generation <= root.mount_generation)
        {
            return Err(Unavailable);
        }
        Ok(())
    }

    fn checked<'a>(&self, expected: Deployment, loan: &'a Loan) -> Result<&'a [u8; RECORD_BYTES]> {
        let home = match self.view.home {
            HomeLocation::InRoot => 0,
            HomeLocation::Mounted(m) => m.mount_generation.get(),
            HomeLocation::Unavailable => return Err(Unavailable),
        };
        let h = header(expected, &self.account, self.password);
        let (a, p) = loan.records(self, home, &h[72..136])?.split_at(120);
        // Compare the exact canonical LOCKED seed, not a login-capable MFAC.
        let seed = Record::reservation(expected, self.view, self.account.name, self.account.claim)
            .map_err(|_| Unavailable)?;
        if a != seed.bytes ||
            p[..HEADER] != h || !supplied(&p[HEADER..PREFIX]) ||
            crypto::equal(p[PREFIX..].try_into().map_err(|_| Unavailable)?, &[0; TAG])
        {
            return Err(Unavailable);
        }
        p.try_into().map_err(|_| Unavailable)
    }
}

/// Trusted kernel owner only. Return None on missing/locked account or
/// loss of any required lease. Bounded and independent of the observed
/// files. No callback may retain borrowed pointers. The console and the
/// protected worker must be able to consult this same live authority.
pub trait OwnerV1: Sync {
    fn enabled(&self) -> Result<Option<Scope>>;
}

/// No record bytes or login authority. Recheck the original independent
/// owner, not just an equal-valued replacement, on every use.
pub struct Review<'a> {
    deployment: Deployment,
    owner: &'a dyn OwnerV1,
    scope: Scope,
    retired: AtomicBool,
}

pub fn preflight(expected: Deployment, owner: Option<&dyn OwnerV1>) -> Result<Review<'_>> {
    let owner = owner.ok_or(Unavailable)?;
    let scope = owner.enabled()?.ok_or(Unavailable)?;
    scope.validate(expected)?;
    let review = Review {
        deployment: expected, owner, scope, retired: AtomicBool::new(false),
    };
    {
        let mut loan = Loan::new(&scope);
        loan.read()?;
        review.recheck()?;
        scope.checked(expected, &loan)?;
    }
    review.recheck()?;
    Ok(review)
}

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct AttemptId {
    pub binding: Binding,
    pub request: Request,
    pub deadline: u64,
    pub worker: Serial,
}

/// Private, synchronous protected-worker loans. current() must atomically
/// validate the real init/logind roles, verified views, active owner, streams,
/// terminal, submitted name, policy and original deadline; no delegation.
/// observe() must arrange a fresh Loan::read on the permanent console,
/// without holding a guard across I/O. The worker is NOT that console.
/// fill() consumes one fresh trusted draw for this exact attempt. take_once
/// enforces cancellation and single use across worker restarts. A failed
/// attempt must be cancelled by the broker; retries require a new request.
pub trait LoginV1: RandomV1 {
    fn current(&self, request: Request) -> Result<Option<(Scope, AttemptId)>>;
    /// Independently identify the current protected worker. Return None
    /// outside its authorized stack, in interrupt/console/native context
    /// or while guarded, nonpreemptible or holding a mutex.
    fn worker(&self) -> Result<Option<Serial>>;
    fn ticks(&self) -> Result<u64>;
    fn observe(&self, loan: &mut Loan) -> Result<()>;
    fn take_once(&mut self, challenge: &Challenge, secret: &mut [u8; MAX_BYTES])
        -> Result<Option<usize>>;
}

/// Scoped worker state, not a reusable proof or a session. Keep the same
/// exclusive worker loan; never allow a caller to substitute a provider.
pub struct Attempt<'a> {
    reader: Reader<'a>,
    live: bool,
}

struct Reader<'a> {
    review: &'a Review<'a>,
    id: AttemptId,
    floor: Cell<u64>,
    worker: &'a mut dyn LoginV1,
}

impl Reader<'_> {
    fn check(&self) -> Result<u64> {
        if self.worker.worker()? != Some(self.id.worker) { return Err(Unavailable); }
        self.review.recheck()?;
        let (scope, id) = self.worker.current(self.id.request)?.ok_or(Unavailable)?;
        if id != self.id || !self.review.scope.same(&scope) ||
            self.worker.worker()? != Some(id.worker)
        {
            return Err(Unavailable);
        }
        let now = self.worker.ticks()?;
        self.review.recheck()?;
        if now < self.floor.get() || now >= id.deadline ||
            id.deadline - now > 30 * u64::from(id.binding.tick_hz.get())
        {
            return Err(Unavailable);
        }
        self.floor.set(now);
        Ok(now)
    }
}

impl RandomV1 for Reader<'_> {
    fn fill(&mut self, out: &mut [u8; RANDOM_BYTES]) -> Result<()> {
        self.check()?;
        self.worker.fill(out)?;
        self.check()?;
        Ok(())
    }
}

impl VaultV1 for Reader<'_> {
    fn binding(&self) -> Result<Binding> {
        self.check()?;
        Ok(self.id.binding)
    }

    fn ticks(&self) -> Result<u64> { self.check() }

    fn load(&self, request: Request, out: &mut [u8; RECORD_BYTES]) -> Result<Option<Metadata>> {
        if request != self.id.request { return Err(Unavailable); }
        let s = &self.review.scope;
        self.check()?;
        let mut slot = Loan::new(s);
        self.worker.observe(&mut slot)?;
        self.check()?;
        let record = s.checked(self.review.deployment, &slot)?;
        self.check()?;
        *out = *record;
        Ok(Some(Metadata {
            subject: Lookup::Enabled(s.account), reference: s.password, file_length: RECORD_BYTES,
        }))
    }

    fn take_once(&mut self, challenge: &Challenge, out: &mut [u8; MAX_BYTES])
            -> Result<Option<usize>> {
        self.check()?;
        let taken = self.worker.take_once(challenge, out)?;
        self.check()?;
        Ok(taken)
    }
}

impl Review<'_> {
    fn recheck(&self) -> Result<()> {
        if !self.retired.load(Ordering::Acquire) &&
            matches!(self.owner.enabled(), Ok(Some(s)) if self.scope.same(&s)) &&
            !self.retired.load(Ordering::Acquire)
        {
            return Ok(());
        }
        self.retired.store(true, Ordering::Release);
        Err(Unavailable)
    }

    /// Worker-side recheck after submit, with the original deadline. Not
    /// BrokerV1::lookup, a synchronous login-client call or a READY gate.
    /// The broker needs its own live metadata before and after this job.
    pub fn lookup<'a>(&'a self, pinned: Binding, request: Request, name: Name,
                      provider: Option<&'a mut dyn LoginV1>) -> Result<Option<Attempt<'a>>> {
        let worker = provider.ok_or(Unavailable)?;
        let task = worker.worker()?.ok_or(Unavailable)?;
        self.recheck()?;
        let Some((scope, id)) = worker.current(request)? else { return Ok(None); };
        if id.worker != task || !self.scope.same(&scope) || id.binding != pinned ||
            scope.view != pinned.view ||
            id.request != request || request.service != pinned.service ||
            id.deadline == u64::MAX || name != scope.account.name
        {
            return Ok(None);
        }
        let reader = Reader { review: self, id, floor: Cell::new(0), worker };
        let mut attempt = Attempt { reader, live: true };
        if attempt.password(scope.account.claim)? != Some(scope.password) {
            return Ok(None);
        }
        Ok(Some(attempt))
    }
}

impl Attempt<'_> {
    pub fn subject(&mut self) -> Result<Lookup> {
        if !self.live { return Err(Unavailable); }
        self.live = false;
        self.reader.check()?;
        self.live = true;
        Ok(Lookup::Enabled(self.reader.review.scope.account))
    }

    pub fn password(&mut self, claim: Serial) -> Result<Option<PasswordRef>> {
        if !self.live { return Err(Unavailable); }
        self.live = false;
        let r = &self.reader;
        if claim != r.review.scope.account.claim { return Ok(None); }
        let found = reference(r.review.deployment, r.id.binding, Some(r), r.id.request, claim)?;
        if found != Some(r.review.scope.password) { return Ok(None); }
        self.live = true;
        Ok(found)
    }

    /// Worker only. Never call from a login client or a guarded callback.
    /// Even Checked requires independent, atomic one-shot redemption.
    pub fn check(mut self, challenge: &Challenge) -> Result<Verification> {
        let r = &mut self.reader;
        let scope = &r.review.scope;
        if !self.live || r.id.request != challenge.request || r.id.deadline != challenge.deadline ||
            scope.account != challenge.account || scope.password != challenge.password
        {
            return Ok(Verification::Denied);
        }
        let result = verify(r.review.deployment, r.id.binding, Some(r), challenge)?;
        r.check()?;
        Ok(result)
    }
}
