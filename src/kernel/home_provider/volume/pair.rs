//! Private, separately compiled two-media B profile. No discovery,
//! driver registration, raw write API or fallback to the system disk.
use super::{verified, Action, Binding, Deployment, Gate, Ledger, Mount, Port, Scope};
use super::super::{Endpoint, Session};
pub use crate::home_layout::{Drive, Fence, Side};

impl Fence {
    pub(in super::super) fn matches(&self, record: &Deployment) -> bool {
        self.lease != 0 && self.topology(record)
    }
}

/// From the protected issuer, separately pinned in the storage lease.
/// Only the exact Open and final Close can hold a disk lock. The event
/// counter belongs to the process ledger and is checked by Port::live;
/// no private counter is guessed or manufactured by the driver.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Permit {
    pub leader: Endpoint, pub session: u64, pub pty: u64, pub account: u64,
    pub credential: u64, pub claim: u64, pub action: Action,
}

/// Stack-borrowed only. This type has no system target or selector.
/// pass zero is the preflight flush; passes 1..=8 are ordered batches.
#[non_exhaustive]
pub struct HomeIo<'a> {
    pub drive: &'a Drive, pub mount: &'a Mount, pub permit: Permit,
    pub approval: u64, pub lease: u64, pub pass: u8,
}

/// Both original devices must be held exclusively, system first, from
/// acquisition to drop. Check the actual independent approval and the
/// original handles, live permit, epochs and range under the same lock
/// as EACH operation. Only the bound disposable HOME handle can write
/// or flush. No reopening by path, partial success, retries or buffering.
/// Isolation must survive lock release, including after a lost response.
pub trait Lock {
    fn observed(&mut self) -> Option<(&Fence, Permit)>;
    fn read(&mut self, side: Side, sector: u32, dst: &mut [u8]) -> Option<usize>;
    fn write_home(&mut self, io: &HomeIo<'_>, sector: u32, bytes: &[u8; 4096]) -> Option<usize>;
    fn flush_home(&mut self, io: &HomeIo<'_>) -> bool;
    fn isolate(&mut self);
    /// Non-I/O check of the original live installed ROOT seal and this
    /// pair binding. No creating a fresh seal or selecting another view.
    #[cfg(os_home_split_root)]
    fn bound_root_seal(&mut self, fence: &Fence) -> bool;
    /// Read one complete page and compare against that original seal under
    /// the same locks. No writes, guest access, or ordinary read fallback.
    #[cfg(os_home_split_root)]
    fn read_sealed_root(&mut self, fence: &Fence, sector: u32, page: &mut [u8; 4096]) -> Option<usize>;
}

impl Permit {
    pub(in super::super) fn for_event(s: &Session, action: Action) -> Self {
        Self { leader: s.leader, session: s.owner.session.get(), pty: s.pty, account: s.account,
            credential: s.credential, claim: s.claim, action }
    }
}

impl<L: Ledger, D: Lock> Port<'_, L, D> {
    fn permit(&self) -> Permit { Permit::for_event(&self.grant.session, self.action) }

    // Do not keep the observed and expected permit copies on the stack
    // during a nested, full process-ledger revalidation.
    #[inline(never)]
    pub(super) fn bound(&mut self) -> bool {
        let wanted = self.permit();
        if self.disk.observed() != Some((&self.grant.fence, wanted)) { return false; }
        #[cfg(os_home_split_root)]
        if !self.disk.bound_root_seal(&self.grant.fence) { return false; }
        true
    }

    fn read_exact(&mut self, side: Side, at: u32, out: &mut [u8]) -> bool {
        let n = match out.len() { 512 => 1, 4096 => 8, _ => return false };
        let sectors = self.grant.fence.drive(side).sectors;
        at < sectors && n <= sectors - at && self.live() &&
            self.disk.read(side, at, out) == Some(out.len()) && self.live()
    }

    pub(in super::super) fn stable(&mut self) -> bool {
        let f = &self.grant.fence;
        for side in [Side::System, Side::Home] {
            let m = f.drive(side);
            if !verified(m.disk, m.sectors, f.rows(side),
                         |at, dst| self.read_exact(side, at, dst)) { return false; }
        }
        self.live()
    }

    pub(super) fn fetch(&mut self, id: &Binding, at: u32, out: &mut [u8; 4096]) -> bool {
        // The same LBA and slot number can legitimately exist on both disks.
        let side = if *id == self.grant.fence.output() {
            Side::Home
        } else if !cfg!(os_home_split_root) && self.gate == Gate::Catalogue &&
            *id == self.catalogue().root {
            Side::System
        } else { return false; };
        self.read_exact(side, at, out)
    }

    fn command<'a>(f: &'a Fence, permit: Permit, pass: u8) -> Option<HomeIo<'a>> {
        if f.scope != Scope::SeparateHome || pass > 8 ||
            !matches!(permit.action, Action::Close { parent, success: true, writers: 0, .. }
                      if parent == permit.leader) { return None; }
        Some(HomeIo { drive: &f.data, mount: f.home.as_ref()?, permit,
            approval: f.approval, lease: f.lease, pass })
    }

    pub(super) fn submit(&mut self, at: u32, bytes: &[u8; 4096]) -> bool {
        if !self.live() { return false; }
        let Some(io) = Self::command(&self.grant.fence, self.permit(), self.barriers + 1)
            else { return false; };
        let p = io.mount.partition;
        let Some(offset) = at.checked_sub(p.first) else { return false; };
        if p.at(offset / 8) != Some(at) { return false; }
        self.disk.write_home(&io, at, bytes) == Some(4096) && self.live()
    }

    pub(super) fn persist(&mut self) -> bool {
        let pass = match self.gate {
            Gate::Resumed => 0,
            Gate::Publish => self.barriers + 1,
            _ => return false,
        };
        if !self.live() { return false; }
        let Some(io) = Self::command(&self.grant.fence, self.permit(), pass)
            else { return false; };
        self.disk.flush_home(&io) && self.live()
    }
}


#[cfg(os_home_split_root)]
impl<L: Ledger, D: Lock> meridian_home::ordered::home::catalogue::split::Source for Port<'_, L, D> {
    fn sealed_root(&mut self, id: &Binding, index: u32, out: &mut [u8; 4096]) -> bool {
        let f = &self.grant.fence;
        self.gate == Gate::Catalogue && *id == self.catalogue().root &&
            f.root.partition.at(index).is_some_and(|sector|
                self.live() && self.disk.bound_root_seal(f) &&
                self.disk.read_sealed_root(f, sector, out) == Some(4096) &&
                self.disk.bound_root_seal(f) && self.live())
    }

    fn ordered_home(&mut self, id: &Binding, index: u32, out: &mut [u8; 4096]) -> bool {
        let f = &self.grant.fence;
        self.gate == Gate::Catalogue && *id == f.output() &&
            self.disk.bound_root_seal(f) &&
            f.output_at(index).is_some_and(|sector| self.read_exact(Side::Home, sector, out)) &&
            self.disk.bound_root_seal(f) && self.live()
    }
}
