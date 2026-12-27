//! Shared immutable deployment geometry. No device, registration,
//! session or transaction code is needed for the pair preflight.
#![forbid(unsafe_code)]
use crate::Guid;
use meridian_installed_root::Volume;

pub(crate) const LINUX: Guid = [0x0f, 0xc6, 0x3d, 0xaf, 0x84, 0x83, 0x47, 0x72,
                                0x8e, 0x79, 0x3d, 0x69, 0xd8, 0x47, 0x7d, 0xe4];
pub(crate) const ESP: Guid = [0xc1, 0x2a, 0x73, 0x28, 0xf8, 0x1f, 0x11, 0xd2,
                              0xba, 0x4b, 0x00, 0xa0, 0xc9, 0x3e, 0xc9, 0x3b];

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Partition { pub id: Guid, pub slot: u32, pub first: u32, pub blocks: u32 }

impl Partition {
    pub(crate) fn end(self) -> Option<u32> { self.first.checked_add(self.blocks.checked_mul(8)?) }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Mount { pub partition: Partition, pub fs_uuid: Guid, pub mount: u64 }

impl Mount {
    pub(crate) fn volume(self) -> Volume { Volume { partuuid: self.partition.id, fs_uuid: self.fs_uuid } }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Scope { ReadOnly, EmbeddedHome, SeparateHome }

#[cfg(os_home_pair)]
pub use pair::{Drive, Fence, Site};
#[cfg(all(os_home_pair, os_home_provider))]
pub use pair::Side;

#[cfg(os_home_pair)]
mod pair {
    use super::{Guid, Mount, Partition, Scope, ESP, LINUX};
    use crate::valid;
    use meridian_installed_root::{system_manifest, Deployment, SIZE};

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
        pub(crate) fn drive(&self, side: Side) -> &Drive {
            match side { Side::System => &self.system, Side::Home => &self.data }
        }

        pub(crate) fn rows(&self, side: Side) -> impl Iterator<Item = (Partition, Guid)> + Clone {
            let system = side == Side::System;
            system.then_some((self.root.partition, LINUX)).into_iter()
                .chain(self.esp.filter(|_| system).map(|p| (p, ESP)))
                .chain(self.home.filter(|_| !system).map(|h| (h.partition, LINUX)))
        }

        // The enrolment snapshot contains the previous lease watermark,
        // possibly zero. A real reservation must still pass matches().
        pub(crate) fn topology(&self, record: &Deployment) -> bool {
            let (s, d) = (&self.system, &self.data);
            s.identity != 0 && d.identity != 0 && s.identity != d.identity &&
                s.io_generation != 0 && d.io_generation != 0 && self.layout(record)
        }

        fn layout(&self, record: &Deployment) -> bool {
            let Some(h) = self.home else { return false; };
            let (s, d) = (&self.system, &self.data);
            if self.approval == 0 || self.scope != Scope::SeparateHome ||
                !s.read_only || s.durable_flush || d.read_only || !d.durable_flush ||
                s.route == d.route ||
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
                if m.route == 0 || m.sector_bytes != 512 || m.sectors < 68 { return false; }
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

    /// Approved before enrolment, not constructed from either disk or job.
    /// fence.lease is the last consumed number at handover (zero if fresh).
    /// This snapshot is immutable for the entire registration.
    #[derive(PartialEq, Eq)]
    pub struct Site {
        pub record: [u8; SIZE],
        pub fence: Fence,
        #[cfg(os_home_pair_account)]
        pub account: meridian_pair_reader::AccountPin,
    }

    impl Site {
        pub(crate) fn valid(&self) -> bool { self.check(Fence::topology) }

        // The zero fields mean "not bound". This is NOT a valid Site.
        #[cfg(os_home_pair_admission)]
        pub(crate) fn unbound(&self) -> bool {
            [&self.fence.system, &self.fence.data].iter().all(|d|
                d.identity == 0 && d.io_generation == 0 && (0x10000..=0x1ffff).contains(&d.route))
                && self.check(Fence::layout)
        }

        fn check(&self, topology: impl FnOnce(&Fence, &Deployment) -> bool) -> bool {
            #[cfg(os_home_pair_account)]
            if !self.account.valid() || self.account.directory.block >= self.fence.root.partition.blocks ||
                self.account.record.block >= self.fence.root.partition.blocks ||
                self.fence.home.is_none_or(|h| self.account.home.block >= h.partition.blocks) {
                return false;
            }
            #[cfg(os_home_pair_reopen)]
            if self.fence.home.is_none_or(|h| self.account.saved.file.block >= h.partition.blocks) {
                return false;
            }
            self.fence.lease < u64::MAX && Deployment::decode(&self.record).is_some_and(|r|
                r.manifest.bytes == system_manifest::SIZE as u64 && topology(&self.fence, &r))
        }
    }
}
