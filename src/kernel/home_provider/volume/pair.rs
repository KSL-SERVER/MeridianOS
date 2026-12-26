//! Private, separately compiled two-media B profile. No discovery,
//! driver registration, raw write API or fallback to the system disk.
use super::{
    valid, verified, Action, Binding, Deployment, Gate, Guid, Ledger, Mount, Partition, Port,
    Scope, ESP, LINUX,
};
use super::super::{Endpoint, Session};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Side { System, Home }

/// The trusted controller tracks both the physical device and the
/// queue/transport incarnation. A route is not an enumeration ordinal.
/// The media change counter may start at zero. No hot replacement.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Drive {
    pub route: u64, pub identity: u64, pub io_generation: u64, pub epoch: u32,
    pub disk: Guid, pub sectors: u32, pub sector_bytes: u32,
    pub read_only: bool, pub durable_flush: bool,
}

/// Enrolled by the trusted deployment owner, not obtained from a GPT.
/// The system device is read-only. The sole data device has ONE HOME
/// partition. Requiring separate identity, route and disk GUID is in
/// addition to, not a substitute for, independent physical separation.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fence {
    pub approval: u64, pub view: u64, pub inventory: u64,
    pub root: Mount, pub home: Option<Mount>, pub esp: Option<Partition>,
    pub system: Drive, pub data: Drive, pub lease: u64, pub scope: Scope,
}

impl Fence {
    fn drive(&self, side: Side) -> &Drive {
        match side { Side::System => &self.system, Side::Home => &self.data }
    }

    fn rows(&self, side: Side) -> impl Iterator<Item = (Partition, Guid)> + Clone {
        let system = side == Side::System;
        system.then_some((self.root.partition, LINUX)).into_iter()
            .chain(self.esp.filter(|_| system).map(|p| (p, ESP)))
            .chain(self.home.filter(|_| !system).map(|h| (h.partition, LINUX)))
    }

    pub(in super::super) fn matches(&self, record: &Deployment) -> bool {
        self.lease != 0 && self.topology(record)
    }

    // The enrolment snapshot contains the previous lease watermark,
    // possibly zero. A real reservation must still pass matches().
    pub(in super::super) fn topology(&self, record: &Deployment) -> bool {
        let Some(h) = self.home else { return false; };
        let (s, d) = (&self.system, &self.data);
        if self.approval == 0 || self.scope != Scope::SeparateHome ||
            !s.read_only || s.durable_flush || d.read_only || !d.durable_flush ||
            s.route == d.route || s.identity == d.identity ||
            self.root.volume() != record.root || Some(h.volume()) != record.home {
            return false;
        }
        let generations = [self.view, self.inventory, self.root.mount, h.mount];
        for (i, &n) in generations.iter().enumerate() {
            if n == 0 || generations[..i].contains(&n) { return false; }
        }
        let ids = [s.disk, d.disk, self.root.fs_uuid, h.fs_uuid,
                   self.root.partition.id, h.partition.id, self.esp.map_or([0; 16], |p| p.id)];
        // Bounded iteration also keeps the private freestanding observer
        // independent of a Rust panic runtime for slice bounds.
        for (i, &id) in ids.iter().take(6 + usize::from(self.esp.is_some())).enumerate() {
            if !valid(id) || ids.iter().take(i).any(|other| *other == id) { return false; }
        }
        for side in [Side::System, Side::Home] {
            let m = self.drive(side);
            if m.route == 0 || m.identity == 0 || m.io_generation == 0 ||
                m.sector_bytes != 512 || m.sectors < 68 { return false; }
            for (i, (p, kind)) in self.rows(side).enumerate() {
                let Some(end) = p.end() else { return false; };
                if !(1..=128).contains(&p.slot) || p.first < 34 || p.first % 8 != 0 ||
                    p.blocks == 0 || (kind == LINUX && p.blocks > 32768) ||
                    end > m.sectors - 33 || self.rows(side).take(i).any(|(q, _)| {
                        p.slot == q.slot ||
                            (q.first < end && q.end().is_none_or(|limit| p.first < limit))
                    }) {
                    return false;
                }
            }
        }
        true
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
        self.disk.observed() == Some((&self.grant.fence, wanted))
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
        } else if self.gate == Gate::Catalogue && *id == self.catalogue().root {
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
