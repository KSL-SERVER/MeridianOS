//! Exclusive registration of a private dual-media HOME provider.
//! The deployment, storage registrar and ordinary issuer are distinct.
//! No concrete registrar or boot hook is supplied by this library.

use super::{Action, Device, Fence, Grant, Ledger, Observation, Outcome, Permit, Previous, Provider};
pub use crate::home_layout::Site;

#[cfg(os_home_split_root)]
use {super::{Drive, Mount}, core::num::NonZeroU64};

/// Identification of an already published object. These values are
/// observations, not lease tokens, capabilities or a transport handle.
#[cfg(os_home_split_root)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct PublishedMount {
    pub mount: Mount,
    pub drive: Drive,
    pub incarnation: NonZeroU64,
}

/// A single coherent snapshot of the live runtime publication. ROOT's
/// incarnation tracks its original immutable seal, HOME's tracks the
/// writable mount (not its changing contents or journal sequence).
#[cfg(os_home_split_root)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Publication {
    pub view: u64,
    pub inventory: u64,
    pub sealed_root: PublishedMount,
    pub writable_home: PublishedMount,
}

#[cfg(os_home_split_root)]
impl Publication {
    fn matches(&self, site: &Site) -> bool {
        let f = &site.fence;
        self.view == f.view && self.inventory == f.inventory &&
            self.sealed_root.mount == f.root && self.sealed_root.drive == f.system &&
            Some(self.writable_home.mount) == f.home && self.writable_home.drive == f.data &&
            self.sealed_root.incarnation != self.writable_home.incarnation
    }
}

impl Site {
    fn includes(&self, f: &Fence) -> bool {
        f.lease > self.fence.lease && *f == Fence { lease: f.lease, ..self.fence }
    }
}

/// Only the actual, independently approved device owner can implement
/// this. Acquire exclusive registration of the original pair, NOT a
/// media lock. On failure leave no registration. No rediscovery or
/// handover to a different owner; isolation survives retirement. In the
/// split profile the runtime publication owner must refuse re-enrolment
/// of a retired publication across all Resident instances, not just
/// remember it inside a disposable Control or Station.
pub trait Resident: Device {
    type Control: Control;
    fn enroll(&mut self) -> Option<Self::Control>;
}

/// Nonblocking, non-reentrant control plane of the same device pair.
/// No media I/O, process table calls, callbacks or user pointers here.
/// A lost registration cannot become current again. retain pins the
/// independently issued original Open (not a later Close) or acquires
/// nothing; held revalidates it, including actual expiry/revocation.
/// release consumes precisely that pin, including on a mismatch. retire
/// consumes the registration. Both are infallible and preserve isolation.
/// The driver must separately check each live action inside its lock.
/// enrolled reports the owner's own protected snapshot, never an alias
/// of the deployment's Site. Distinct addresses alone prove no authority.
pub trait Control {
    fn enrolled(&self) -> Option<&Site>;
    /// Read the publication owner’s *current*, coherent runtime ROOT
    /// seal and writable HOME mount in this registration's domain.
    /// Never synthesize it from enrolled(), feature bits or the expected
    /// snapshot. Retired/replaced objects may not reuse an incarnation.
    /// No storage reads, writes or lock acquisition in this method.
    #[cfg(os_home_split_root)]
    fn publication(&self) -> Option<Publication>;
    fn retain(&mut self) -> bool;
    fn held(&self) -> Option<(&Fence, Permit)>;
    fn release(&mut self, outcome: Outcome);
    fn retire(&mut self);
}

pub struct Registered<'a, L: Ledger, C: Control> {
    site: &'a Site, ledger: L, control: C,
    #[cfg(os_home_split_root)]
    publication: &'a Publication,
    high: u64, active: Option<Permit>, lost: bool, retired: bool,
}

/// The returned provider cannot be rebound. Its disk and issuer are
/// inaccessible to the caller. Dropping it or calling retire closes the
/// registration exactly once, even if enrolment verification failed.
pub fn register<'a, L: Ledger, D: Resident>(site: &'a Site, ledger: L, mut disk: D,
    #[cfg(os_home_split_root)] publication: &'a Publication)
    -> Option<Provider<Registered<'a, L, D::Control>, D>> {
    // The read-side transport rejects reused queue generations too.
    // Do not enrol a writer on a binding the original pair cannot have.
    if !site.valid() || site.fence.system.io_generation == site.fence.data.io_generation {
        return None;
    }
    #[cfg(os_home_split_root)]
    if !publication.matches(site) { return None; }
    let mut gate = Registered { site, ledger, control: disk.enroll()?,
        #[cfg(os_home_split_root)]
        publication,
        high: site.fence.lease, active: None, lost: false, retired: false };
    if !gate.live() { return None; }
    Some(Provider::new(gate, disk))
}

impl<L: Ledger, C: Control> Registered<'_, L, C> {
    fn linked(&self) -> bool {
        if !self.control.enrolled().is_some_and(|other|
            !core::ptr::eq(other, self.site) && other == self.site) { return false; }
        #[cfg(os_home_split_root)]
        if self.control.publication().as_ref() != Some(self.publication) { return false; }
        true
    }

    fn live(&mut self) -> bool {
        if self.retired || self.lost { return false; }
        self.lost = !self.linked() || self.active.is_some_and(|open| {
            let held = self.control.held().is_some_and(|(f, permit)|
                permit == open && f.lease == self.high && self.site.includes(f));
            !held || !self.linked()
        });
        !self.lost
    }

    // The issuer must still check the full session and the user's rights.
    // Do not offer even a control channel for another mount or layout.
    #[cfg(os_home_callbacks)]
    pub(in super::super) fn mounts(&self, view: u64, inventory: u64, root: u64, home: u64) -> bool {
        let f = &self.site.fence;
        f.view == view && f.inventory == inventory && f.root.mount == root &&
            f.home.is_some_and(|h| h.mount == home)
    }

    // Only expose the event adapter while the station holds its gate.
    // Never retire a live stream here: Drop still owns its release.
    #[cfg(os_home_callbacks)]
    pub(in super::super) fn events(&mut self) -> Option<&mut L> {
        if self.live() { return Some(&mut self.ledger); }
        if self.active.is_none() { self.close(); }
        None
    }

    fn close(&mut self) {
        if self.retired { return; }
        self.retired = true;
        if self.active.take().is_some() {
            self.control.release(Outcome::Aborted);
            self.ledger.release(self.high, Outcome::Aborted);
        }
        self.control.retire();
    }
}

impl<L: Ledger, C: Control, D: Resident<Control = C>> Provider<Registered<'_, L, C>, D> {
    /// Exclusive borrow: only after closing/dropping any foreground
    /// stream. A retired provider cannot acquire another reservation.
    pub fn retire(&mut self) { self.ledger.close(); }
}

impl<L: Ledger, C: Control> Drop for Registered<'_, L, C> {
    fn drop(&mut self) { self.close(); }
}

impl<L: Ledger, C: Control> Ledger for Registered<'_, L, C> {
    fn reserve(&mut self) -> Option<Grant> {
        if self.active.is_some() { return None; }
        if !self.live() { self.close(); return None; }
        let Some(g) = self.ledger.reserve() else {
            if !self.live() { self.close(); }
            return None;
        };
        let lease = g.fence.lease;
        if !self.live() || lease <= self.high || g.record != self.site.record ||
            !self.site.includes(&g.fence) || !g.valid() {
            self.ledger.release(lease, Outcome::Aborted);
            self.close();
            return None;
        }
        // Never retry an issued number, even if the pin was unavailable.
        self.high = lease;
        if !self.control.retain() {
            self.ledger.release(lease, Outcome::Aborted);
            if !self.live() { self.close(); }
            return None;
        }
        self.active = Some(Permit::for_event(&g.session, Action::Open(g.session.leader)));
        if !self.live() { self.close(); return None; }
        Some(g)
    }

    fn current(&mut self) -> Option<Observation<'_>> {
        self.active?;
        if !self.live() { return None; }
        // Cursor compares the entire grant and original serial and clock.
        self.ledger.current()
    }

    fn approve(&mut self, previous: Option<Previous<'_>>, bytes: &[u8], time: u32) -> bool {
        self.active.is_some() && self.live() &&
            self.ledger.approve(previous, bytes, time) && self.live()
    }

    fn release(&mut self, lease: u64, outcome: Outcome) {
        // The physical pair is already unlocked. Quarantine, if needed,
        // was performed while both sides were still held.
        #[cfg(os_home_split_root)]
        if self.active.is_some() {
            // Observe withdrawal before cleanup, while the exact Open pin
            // is still present. A negative result must NOT bypass release.
            self.live();
        }
        if self.active.take().is_none() { return; }
        self.control.release(outcome);
        self.ledger.release(self.high, outcome);
        if lease != self.high || outcome == Outcome::Quarantined || !self.live() {
            self.close();
        }
    }
}
