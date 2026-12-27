//! Resident custody for the device side of two-source, read-only admission.
//! The protection source alone owns the physical locks. Neither a queue
//! stamp nor agreeing with the deployment gives us physical exclusion.
use super::{Drive, Plan, Site};
use super::super::Authority;
use core::{cell::Cell, marker::PhantomData, num::NonZeroU64, ptr};

/// A protected lock incarnation, NOT a driver queue generation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Pin { pub route: u64, pub epoch: u32, pub serial: NonZeroU64 }

/// One coherent observation of the original, independently authorized
/// plan, its finite absolute deadline, the clock and our actual holdings.
pub struct Sample {
    pub plan: &'static Plan,
    pub deadline: u64,
    pub now: u64,
    pub system: Option<Pin>,
    pub home: Option<Pin>,
}

/// # Safety
/// Only a resident owner of two independently protected physical devices
/// may implement this. Preapprove the entire plan before discovery. Sample
/// authoritative state, not cached observations or values from the caller.
/// Deny permanently on withdrawal, loss, expiry, rollback or replacement.
/// Try-lock only the preapproved side; return a fresh, distinct serial and
/// exclusive guard, or acquire nothing. Exclude aliases, other writers and
/// media changes until guard drop, EVEN after withdrawal. Dropping Self
/// consumes this approval forever. Nonblocking, non-reentrant BSP control
/// operations only: no storage access, process calls or user callbacks.
pub unsafe trait Protection: 'static {
    type Guard;
    fn sample(&self) -> Option<Sample>;
    fn lock_system(&self) -> Option<(NonZeroU64, Self::Guard)>;
    fn lock_home(&self) -> Option<(NonZeroU64, Self::Guard)>;
}

/// Place in protected resident storage. Only the small Pending handle
/// moves into the boot slot; neither the source nor the Site moves with it.
pub struct Controller<P> {
    source: Option<P>,
    bound: Option<Site>,
}

impl<P: Protection> Controller<P> {
    pub const fn new(source: P) -> Self { Self { source: Some(source), bound: None } }

    /// Consume the unique station before any queue activation.
    ///
    /// # Safety
    /// Only the trusted deployment entry on its serialized, interruptible
    /// BSP thread. Reserve this resident station for the entire attempt.
    pub unsafe fn prepare(&'static mut self) -> Option<Pending<P>> {
        let Some(s) = self.source.as_ref().and_then(Protection::sample).filter(|s|
            s.system.is_none() && s.home.is_none() && s.now < s.deadline &&
            s.deadline < u64::MAX && s.plan.0.unbound()) else {
            self.source = None;
            return None;
        };
        Some(Pending {
            station: self, plan: s.plan, deadline: s.deadline, last: Cell::new(s.now),
            system: Cell::new(None), home: Cell::new(None), bsp: PhantomData,
        })
    }
}

/// A single BSP-local attempt. Failure, including before bind, is terminal.
pub struct Pending<P: Protection> {
    station: &'static mut Controller<P>,
    plan: &'static Plan,
    deadline: u64,
    last: Cell<u64>,
    system: Cell<Option<NonZeroU64>>,
    home: Cell<Option<NonZeroU64>>,
    bsp: PhantomData<*mut ()>,
}

impl<P: Protection> Drop for Pending<P> {
    fn drop(&mut self) {
        // The boot reader drops both guards before consuming this owner.
        self.station.bound = None;
        self.station.source = None;
    }
}

impl<P: Protection> Pending<P> {
    pub fn plan(&self) -> &'static Plan { self.plan }

    fn current(&self) -> Option<&P> {
        // No successful observation can reach MAX. Latch any failure,
        // including a temporarily missing guard, without dropping a lock.
        let last = self.last.replace(u64::MAX);
        if last >= self.deadline { return None; }
        let source = self.station.source.as_ref()?;
        let s = source.sample()?;
        let pin = |d: &Drive, id: &Cell<Option<NonZeroU64>>|
            id.get().map(|serial| Pin { route: d.route, epoch: d.epoch, serial });
        let f = &self.plan.0.fence;
        if !ptr::eq(self.plan, s.plan) || s.deadline != self.deadline ||
            s.now < last || s.now >= self.deadline ||
            s.system != pin(&f.system, &self.system) || s.home != pin(&f.data, &self.home) {
            return None;
        }
        self.last.set(s.now);
        Some(source)
    }

    /// # Safety
    /// Only in the issuing BSP admission, after enrollment has claimed its
    /// own plan. Pass the result directly to the original Bootstrap after
    /// transport confirmation. No retries or alternate consumers.
    pub unsafe fn bind(self) -> Option<impl Authority> {
        self.current()?;
        // SAFETY: only this attempt's original device plan is eligible.
        self.station.bound = unsafe { self.plan.bind() };
        let fence = &self.station.bound.as_ref()?.fence;
        if fence.system.io_generation == fence.data.io_generation { return None; }
        self.current()?;
        Some(Owner(self))
    }

    fn lock(&self, home: bool) -> Option<P::Guard> {
        let source = self.current()?;
        let last = self.last.replace(u64::MAX);
        // Only empty -> SYSTEM -> SYSTEM + HOME; never release on denial.
        if self.system.get().is_some() != home || self.home.get().is_some() { return None; }
        let (serial, guard) = if home { source.lock_home()? } else { source.lock_system()? };
        if self.system.get() == Some(serial) { return None; }
        if home { self.home.set(Some(serial)); } else { self.system.set(Some(serial)); }
        self.last.set(last);
        // Held::take checks the actual pin set immediately after each grant.
        Some(guard)
    }
}

struct Owner<P: Protection>(Pending<P>);

// SAFETY: P supplies actual exclusion. Keep the exact original guards
// and check protected state even inside the driver's read window.
// Revocation only denies; the reader retains the guards until unwind.
unsafe impl<P: Protection> Authority for Owner<P> {
    type Lock = P::Guard;
    fn approved(&self) -> Option<&Site> {
        self.0.current()?;
        self.0.station.bound.as_ref()
    }
    fn lock_system(&self) -> Option<Self::Lock> { self.0.lock(false) }
    fn lock_home(&self) -> Option<Self::Lock> { self.0.lock(true) }
}
