// Closed transport: only the existing HOME transaction can select a
// write block. A read-only catalogue inspection cannot become a writer.
use super::super::{crc32_extend, empty, guid, header, le64, protective, valid, Guid, Header};
use super::{Action, Cursor, Deployment, Error, Grant, Ledger, Owner, Target, Workspace, DENIED};
use meridian_home::ordered::{
    home::{catalogue, output::{Phase, Service}}, Binding, Exclusive, Location,
};
use meridian_installed_root::Volume;

#[cfg(os_home_pair)]
pub mod pair;
#[cfg(os_home_pair)]
pub use pair::{Fence, Lock};

const LINUX: Guid = [0x0f, 0xc6, 0x3d, 0xaf, 0x84, 0x83, 0x47, 0x72,
                     0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4];
const ESP: Guid = [0xc1, 0x2a, 0x73, 0x28, 0xf8, 0x1f, 0x11, 0xd2,
                   0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Partition { pub id: Guid, pub slot: u32, pub first: u32, pub blocks: u32 }

impl Partition {
    fn end(self) -> Option<u32> { self.first.checked_add(self.blocks.checked_mul(8)?) }

    fn at(self, block: u32) -> Option<u32> {
        if block >= self.blocks { return None; }
        let lba = self.first.checked_add(block.checked_mul(8)?)?;
        (lba.checked_add(8)? <= self.end()?).then_some(lba)
    }

    fn matches(self, kind: Guid, row: &[u8], h: &Header) -> bool {
        let Some(end) = self.end().and_then(|n| n.checked_sub(1)) else { return false; };
        let first = u64::from(self.first);
        let last = u64::from(end);
        first >= h.first && last <= h.last && guid(row, 0).ok() == Some(kind) &&
            guid(row, 16).ok() == Some(self.id) && le64(row, 32).ok() == Some(first) &&
            le64(row, 40).ok() == Some(last) && le64(row, 48).ok() == Some(0)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Mount { pub partition: Partition, pub fs_uuid: Guid, pub mount: u64 }

impl Mount {
    fn volume(self) -> Volume { Volume { partuuid: self.partition.id, fs_uuid: self.fs_uuid } }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope { ReadOnly, EmbeddedHome, SeparateHome }

#[cfg(not(os_home_pair))]
/// From an independently checked, single-device inventory. epoch is
/// the device's incarnation/change counter (zero is possible), NOT lease.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Fence {
    pub view: u64, pub inventory: u64, pub root: Mount, pub home: Option<Mount>,
    pub esp: Option<Partition>, pub identity: u64, pub disk: Guid, pub epoch: u32,
    pub sectors: u32, pub sector_bytes: u32, pub write_bytes: u32, pub durable_flush: bool,
    pub lease: u64, pub scope: Scope,
}

#[cfg(not(os_home_pair))]
impl Fence {
    fn rows(&self) -> impl Iterator<Item = (Partition, Guid)> + Clone {
        core::iter::once((self.root.partition, LINUX))
            .chain(self.home.map(|h| (h.partition, LINUX)))
            .chain(self.esp.map(|p| (p, ESP)))
    }

    pub(super) fn matches(&self, record: &Deployment) -> bool {
        if self.sectors < 68 || self.sector_bytes != 512 || self.write_bytes != 4096 ||
            !self.durable_flush || self.identity == 0 || self.lease == 0 || !valid(self.disk) ||
            self.root.volume() != record.root || self.home.map(Mount::volume) != record.home ||
            !matches!((self.scope, self.home), (Scope::EmbeddedHome, None) |
                (Scope::SeparateHome, Some(_))) { return false; }
        let generations = [self.view, self.inventory, self.root.mount, self.home.map_or(0, |h| h.mount)];
        for (i, &n) in generations[..3 + usize::from(self.home.is_some())].iter().enumerate() {
            if n == 0 || generations[..i].contains(&n) { return false; }
        }
        let fs = [self.root.fs_uuid, self.home.map_or([0; 16], |h| h.fs_uuid)];
        if fs.contains(&self.disk) { return false; }
        for (i, (p, kind)) in self.rows().enumerate() {
            let Some(end) = p.end() else { return false; };
            if !valid(p.id) || p.id == self.disk || fs.contains(&p.id) ||
                !(1..=128).contains(&p.slot) || p.first < 34 || p.first % 8 != 0 ||
                p.blocks == 0 || (kind == LINUX && p.blocks > 32768) ||
                end > self.sectors - 33 || self.rows().take(i).any(|(q, _)| {
                    p.slot == q.slot || p.id == q.id ||
                        (q.first < end && q.end().is_none_or(|limit| p.first < limit))
                }) {
                return false;
            }
        }
        true
    }
}

impl Fence {
    fn bind(&self, m: Mount, location: Location) -> Binding {
        Binding { partuuid: m.partition.id, fs_uuid: m.fs_uuid, blocks: m.partition.blocks,
            location, view: self.view, mount: m.mount, epoch: self.lease }
    }

    fn output_at(&self, index: u32) -> Option<u32> {
        match (self.scope, self.home) {
            (Scope::SeparateHome, Some(h)) => h.partition.at(index),
            #[cfg(not(os_home_pair))]
            (Scope::EmbeddedHome, None) => self.root.partition.at(index),
            _ => None,
        }
    }

    pub(super) fn output(&self) -> Binding {
        match self.home {
            Some(h) => self.bind(h, Location::SeparateHome),
            None => self.bind(self.root, Location::HomeInRoot),
        }
    }
}

/// The acquisition must exclude all other readers/writers, including
/// other partitions on the device. Drop releases the physical lock. No
/// lock spans a foreground wait; the reservation itself must remain live.
pub trait Device {
    type Held<'a>: Lock where Self: 'a;
    fn lock(&mut self) -> Option<Self::Held<'_>>;
}

#[cfg(not(os_home_pair))]
/// Synchronous, no retained buffers. Recheck the fence inside the same
/// exclusion domain as each transfer. Read 1 or 8 sectors; write exactly
/// 8 aligned sectors only in the granted HOME region. A successful flush
/// must order and persist all prior writes. Isolation is irreversible.
pub trait Lock {
    fn observed(&mut self) -> Option<Fence>;
    fn read(&mut self, sector: u32, dst: &mut [u8]) -> bool;
    fn write(&mut self, sector: u32, bytes: &[u8; 4096]) -> bool;
    fn flush(&mut self) -> bool;
    fn isolate(&mut self);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Gate { Catalogue, Ready, Staged, Resumed, Publish }

pub(super) struct Port<'a, L, D> {
    grant: &'a Grant, action: Action, ledger: &'a mut L, cursor: &'a mut Cursor,
    disk: D, gate: Gate, barriers: u8,
}

impl<'a, L: Ledger, D: Lock> Port<'a, L, D> {
    pub(super) fn take(grant: &'a Grant, action: Action, ledger: &'a mut L,
                       cursor: &'a mut Cursor, disk: D, work: &mut Workspace) -> Result<Self, Error> {
        let mut p = Self { grant, action, ledger, cursor, disk, gate: Gate::Catalogue, barriers: 0 };
        if !p.stable() || !p.published(work) { return Err(DENIED); }
        p.gate = Gate::Ready;
        Ok(p)
    }

    pub(super) fn isolate(&mut self) {
        self.cursor.quarantined = true;
        self.disk.isolate();
    }

    fn live(&mut self) -> bool {
        let Some(o) = self.ledger.current() else { return false; };
        o.serial == self.cursor.serial && o.action == self.action &&
            self.cursor.check(self.grant, &o) && self.bound()
    }

    fn catalogue(&self) -> catalogue::View {
        let g = self.grant;
        let f = &g.fence;
        catalogue::View { root: f.bind(f.root, Location::HomeInRoot),
            home: f.home.map(|h| f.bind(h, Location::SeparateHome)),
            directory: g.dir, generation: g.dir_generation }
    }

    // Use the verified read-only catalogue path, including the empty
    // covered directory under B. A locked seed is NOT a login permission.
    fn published(&mut self, work: &mut Workspace) -> bool {
        self.gate = Gate::Catalogue;
        let view = self.catalogue();
        let Ok(catalogue::Slot::Published(r)) =
            catalogue::execute(self, &view, &catalogue::Command::Read, work) else { return false; };
        let g = self.grant;
        let n = g.target.account().len();
        r.inode == g.file && r.generation == g.file_generation &&
            r.bytes[8..16] == g.session.claim.to_le_bytes() &&
            &r.bytes[96..96 + n] == g.target.account() && r.bytes[96 + n..].iter().all(|&x| x == 0)
    }

    pub(super) fn confirmed(&mut self, work: &mut Workspace) -> bool {
        self.gate == Gate::Publish && self.barriers == 8 && self.stable() &&
            self.published(work) && self.stable()
    }
}

// Shared by both profiles. Check both complete arrays. The record
// authorizes the sole set of partitions; the GPT never selects an LBA.
fn verified(disk: Guid, sectors: u32, rows: impl Iterator<Item = (Partition, Guid)> + Clone,
            mut read: impl FnMut(u32, &mut [u8; 512]) -> bool) -> bool {
    if sectors < 68 { return false; }
    let last = sectors - 1;
    let (mut a, mut b) = ([0; 512], [0; 512]);
    if !read(0, &mut a) || protective(&a, last).ok() != Some(true) ||
        !read(1, &mut a) || !read(last, &mut b) { return false; }
    let Ok(h) = header(a, last, false) else { return false; };
    if h.id != disk || header(b, last, true).ok().as_ref() != Some(&h) { return false; }
    let mut crc = u32::MAX;
    for i in 0..32 {
        if !read(i + 2, &mut a) || !read(last - 32 + i, &mut b) ||
            !a.iter().zip(&b).all(|(x, y)| x == y) {
            return false;
        }
        crc = crc32_extend(crc, &a);
        for (j, row) in a.chunks_exact(128).enumerate() {
            let slot = i * 4 + j as u32 + 1;
            match rows.clone().find(|(p, _)| p.slot == slot) {
                Some((p, kind)) if p.matches(kind, row, &h) => (),
                None if empty(row) => (),
                _ => return false,
            }
        }
    }
    !crc == h.checksum
}

#[cfg(not(os_home_pair))]
impl<L: Ledger, D: Lock> Port<'_, L, D> {
    fn bound(&mut self) -> bool { self.disk.observed() == Some(self.grant.fence) }

    pub(super) fn stable(&mut self) -> bool {
        let f = &self.grant.fence;
        verified(f.disk, f.sectors, f.rows(), |at, bytes| {
            at < f.sectors && self.live() && self.disk.read(at, bytes) && self.live()
        }) && self.live()
    }

    fn fetch(&mut self, _: &Binding, at: u32, out: &mut [u8; 4096]) -> bool {
        self.live() && self.disk.read(at, out) && self.live()
    }

    fn submit(&mut self, at: u32, bytes: &[u8; 4096]) -> bool {
        self.live() && self.disk.write(at, bytes) && self.live()
    }

    fn persist(&mut self) -> bool { self.live() && self.disk.flush() && self.live() }
}

impl<L: Ledger, D: Lock> catalogue::Authorized for Port<'_, L, D> {
    fn authorize(&mut self, view: &catalogue::View, cmd: &catalogue::Command<'_>) -> bool {
        self.gate == Gate::Catalogue && *view == self.catalogue() &&
            *cmd == catalogue::Command::Read && self.live()
    }
}

impl<L: Ledger, D: Lock> Service for Port<'_, L, D> {
    fn authorize(&mut self, id: &Binding, target: &Target, phase: Phase<'_>) -> Option<Owner> {
        if id != &self.grant.fence.output() || target != &self.grant.target || !self.live() {
            return None;
        }
        self.gate = match (self.gate, self.action, phase) {
            (Gate::Ready, Action::Open(_), Phase::Stage) => Gate::Staged,
            (Gate::Ready, Action::Close { .. }, Phase::Resume) => Gate::Resumed,
            (Gate::Resumed, Action::Close { time, .. }, Phase::Publish { previous, bytes, unix_seconds })
                if time == unix_seconds => {
                    if !self.ledger.approve(previous, bytes, time) || !self.stable() || !self.persist() {
                        return None;
                    }
                    Gate::Publish
                }
            _ => return None,
        };
        Some(self.grant.session.owner)
    }
}

impl<L: Ledger, D: Lock> Exclusive for Port<'_, L, D> {
    fn read(&mut self, id: &Binding, index: u32, out: &mut [u8; 4096]) -> bool {
        let f = &self.grant.fence;
        let sector = if *id == f.output() {
            f.output_at(index)
        } else if self.gate == Gate::Catalogue && *id == self.catalogue().root {
            f.root.partition.at(index)
        } else { return false; };
        let Some(at) = sector else { return false; };
        self.fetch(id, at, out)
    }

    fn write(&mut self, id: &Binding, index: u32, bytes: &[u8; 4096]) -> bool {
        let f = &self.grant.fence;
        if self.gate != Gate::Publish || self.barriers >= 8 || *id != f.output() { return false; }
        let Some(at) = f.output_at(index) else { return false; };
        self.submit(at, bytes)
    }

    fn flush(&mut self, id: &Binding) -> bool {
        if self.gate != Gate::Publish || self.barriers >= 8 || *id != self.grant.fence.output() ||
            !self.persist() { return false; }
        self.barriers += 1;
        true
    }
}
