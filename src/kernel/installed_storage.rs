// D-029 private provider. Only the installed VFS, while holding its
// dependency leases and BUSY, can examine this view. No user address,
// executable selector, drive number or caller-supplied UUID enters here.
use super::{Inventory, Location, Mounted, Seal, RECHECK};
use core::mem::{offset_of, size_of};
use meridian_installed_root::Volume;

#[cfg(os_installed_broker)]
#[path = "installed_storage_broker.rs"]
mod broker;
#[cfg(os_installed_broker)]
pub(super) use broker::Registry;

// Allocated at the same commit as the unique VFS publication. Neither
// a driver epoch nor a disk ID serves as a generation or as authority.
pub(super) struct Generation { view: u64, inventory: u64, root: u64, home: u64 }

impl Generation {
    pub(super) fn issue(last: &mut u64, separate: bool) -> Option<Self> {
        let view = last.checked_add(1)?;
        let inventory = view.checked_add(1)?;
        let root = inventory.checked_add(1)?;
        let home = if separate { root.checked_add(1)? } else { 0 };
        *last = root.max(home);
        Some(Self { view, inventory, root, home })
    }
}

// Snapshot liveness, not a new device observation. The publication and
// its retirement share this lock; a busy or retired view is unavailable.
#[cfg(os_installed_defaults)]
#[unsafe(no_mangle)]
pub extern "C" fn os_installed_defaults_view_v1() -> u64 {
    super::exclusive(0, |s| s.mounted.as_ref().map_or(0, |m| m.generation.view))
}

#[repr(C)]
struct Geometry {
    units: u64, capacity: u64, ordinal: u32, known: u32, flags: u32, request: u32,
    logical: u32, physical: u32, vendor: u16, product: u16,
    bus: u8, device: u8, function: u8, port: u8, source: u8, tail: [u8; 47],
}

extern "C" {
    fn os_storage_geometry_v1(ordinal: u32, geometry: *mut Geometry) -> i32;
    fn os_ticks() -> u64;
}

// Matches the service-private v1 layout, not a public syscall extension.
// Encode only the concrete role, never a union or its inactive bytes.
#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct Anchor { view: u64, generation: u64, partuuid: [u8; 16], fs_uuid: [u8; 16] }
type Anchors = [Anchor; 2];

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Disk { sectors: u32, epoch: u32, slots: [u8; 16] }

#[repr(C)]
struct Header {
    version: u16, bytes: u16, role: u16, layout: u16,
    sequence: u64, tick: u64, view: u64, inventory: u64, disk: u64,
}
#[repr(C)]
struct Mount {
    header: Header, anchors: Anchors,
    root: u64, home: u64, admin: u64,
    roots: u32, volumes: u32, read_only: u32, confirmed: u32,
}
#[repr(C)]
struct Device {
    header: Header, disk: Disk, units: u64, capacity: u64,
    disks: u32, total: u32, shown: u32, request: u32,
    transport: u32, source: u32, read_only: u32, confirmed: u32,
}

const _: () = assert!(size_of::<Geometry>() == 96 && offset_of!(Geometry, source) == 48 &&
    size_of::<Header>() == 48 && size_of::<Anchor>() == 48 && size_of::<Disk>() == 24 &&
    size_of::<Mount>() == 184 && size_of::<Device>() == 120);

const LEGACY: u8 = 1;
const KNOWN_BYTES: u32 = 1;
const READ_ONLY: u32 = 16;

impl Disk {
    fn of(scan: &Inventory, volumes: u32) -> Option<Self> {
        let drive = &scan.disks[0];
        if scan.count != 1 || scan.total != scan.shown || scan.shown < volumes ||
            scan.transport[0] != LEGACY || drive.transport != LEGACY || drive.identity == 0 {
            return None;
        }
        let rows = scan.rows.get(..scan.shown as usize)?;
        let mut slots = [0; 16];
        let mut last = 0;
        for (p, slot) in rows.iter().zip(&mut slots) {
            if p.ordinal != 1 || p.number <= last || p.number > 128 || p.sectors == 0 ||
                p.first.checked_add(p.sectors)? > u64::from(drive.sectors) { return None; }
            *slot = p.number as u8;
            last = p.number;
        }
        Some(Self { sectors: drive.sectors, epoch: drive.epoch, slots })
    }
}

impl Anchor {
    fn expected(view: u64, generation: u64, id: Volume) -> Self {
        Self { view, generation, partuuid: id.partuuid, fs_uuid: id.fs_uuid }
    }
    fn observed(view: u64, generation: u64, location: &Location) -> Self {
        Self { view, generation, partuuid: location.partition.id, fs_uuid: location.fs_uuid }
    }
}

impl Mounted {
    fn expected(&self) -> Anchors {
        let g = &self.generation;
        [Anchor::expected(g.view, g.root, self.item.root),
         self.item.home.map(|h| Anchor::expected(g.view, g.home, h)).unwrap_or_default()]
    }

    fn geometry(&self) -> Option<Geometry> {
        let d = &self.selected.root.disk;
        // SAFETY: the module fills this private inline output synchronously.
        // All bit patterns are valid; neither the model nor tail is exported.
        let mut g: Geometry = unsafe { core::mem::zeroed() };
        if unsafe { os_storage_geometry_v1(self.selected.root.partition.ordinal, &mut g) } != 0 ||
            g.ordinal != 1 || g.source != LEGACY || g.bus != d.bus || g.device != d.device ||
            g.function != d.function || g.port != d.port || g.known & KNOWN_BYTES == 0 ||
            g.known & g.flags & READ_ONLY == 0 || g.request != 512 ||
            g.units != u64::from(d.sectors) || g.capacity != g.units * 512 { return None; }
        Some(g)
    }

    // Revalidate ROOT and any actual HOME, including permissions and all
    // pinned blocks, between two complete checks. Even the device service
    // cannot turn cached geometry or a GPT scan into evidence of live I/O.
    fn sample(&self, seals: &mut [Seal; 2], sequence: u64) -> Option<(Mount, Device)> {
        if sequence == 0 || !self.stable() || !self.check_both(seals, RECHECK) { return None; }
        let g = &self.generation;
        let volumes = 1 + u32::from(self.item.home.is_some());
        let geo = self.geometry()?;
        let mut scan = Inventory::default();
        if !self.recheck(&mut scan) { return None; }
        let disk = Disk::of(&scan, volumes)?;
        if disk != Disk::of(&self.inventory, volumes)? { return None; }
        let tick = unsafe { os_ticks() };
        let header = |role, bytes| Header { version: 1, bytes, role, layout: volumes as u16,
            sequence, tick, view: g.view, inventory: g.inventory, disk: scan.disks[0].identity };
        let anchors = [
            Anchor::observed(g.view, g.root, &self.selected.root),
            if volumes == 2 { Anchor::observed(g.view, g.home, &self.selected.home) }
            else { Anchor::default() },
        ];
        let route = |path: &[u8]| if self.route(path).0 { g.home } else { g.root };
        let mounts = Mount {
            header: header(1, size_of::<Mount>() as u16), anchors,
            root: route(b"/"), home: route(b"/home"), admin: route(b"/root"),
            roots: 1, volumes, read_only: volumes, confirmed: volumes,
        };
        if mounts.anchors != self.expected() || mounts.root != g.root || mounts.admin != g.root ||
           mounts.home != if volumes == 2 { g.home } else { g.root } { return None; }
        let device = Device {
            header: header(2, size_of::<Device>() as u16), disk,
            units: geo.units, capacity: geo.capacity, disks: scan.count, total: scan.total,
            shown: scan.shown, request: geo.request, transport: scan.transport[0].into(),
            source: geo.source.into(), read_only: 1, confirmed: volumes,
        };
        Some((mounts, device))
    }

    // Boot can test the actual provider but obtains no records, handles,
    // endpoint or authorization. Each later READ needs its own fresh I/O.
    pub(super) fn check_storage(&self, seals: &mut [Seal; 2]) -> bool {
        self.sample(seals, 1).is_some()
    }
}
