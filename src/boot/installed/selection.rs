// A D-029 location is intentionally not a VFS handle. Only the boot
// adapter calls this, with the independent result of the resident reader.
use super::{Deployment, Expected, Identity, SIZE};
use core::{ffi::c_char, mem, ptr};

#[path = "../../kernel/installed_io.rs"]
mod installed_io;
#[path = "../../kernel/installed_view.rs"]
mod installed_view;

type Guid = [u8; 16];

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct Drive {
    identity: u64,
    epoch: u32,
    sectors: u32,
    bus: u8,
    device: u8,
    function: u8,
    port: u8,
    transport: u8,
    reserved: [u8; 3],
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
struct Partition {
    first: u64,
    sectors: u64,
    ordinal: u32,
    number: u32,
    id: Guid,
    kind: Guid,
}

#[repr(C)]
#[derive(Default)]
pub struct Inventory {
    total: u32,
    shown: u32,
    count: u32,
    transport: [u8; 4],
    disk_ids: [Guid; 4],
    rows: [Partition; 16],
    disks: [Drive; 4],
}

impl Inventory {
    // Entire bounded scan, including peers, not just the selected disk.
    fn same(&self, other: &Self) -> bool {
        self.total == other.total && self.shown == other.shown &&
            self.count == other.count && self.transport == other.transport &&
            self.disk_ids.iter().zip(&other.disk_ids).all(|(a, b)| a == b) &&
            self.rows.iter().zip(&other.rows).all(|(a, b)| a == b) &&
            self.disks.iter().zip(&other.disks).all(|(a, b)| a == b)
    }
}

#[repr(C)]
#[derive(Default)]
pub struct Report {
    uuid: Guid,
    blocks: u32,
    uid: u32,
    gid: u32,
    mode: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Default, PartialEq)]
pub struct Location {
    disk: Drive,
    disk_uuid: Guid,
    partition: Partition,
    fs_uuid: Guid,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Candidates {
    root: Location,
    home: Location,
}

const _: () = assert!(
    mem::size_of::<Drive>() == 24 && mem::offset_of!(Drive, transport) == 20 &&
    mem::size_of::<Partition>() == 56 && mem::offset_of!(Inventory, disks) == 976 &&
    mem::size_of::<Inventory>() == 1072 && mem::size_of::<Report>() == 32 &&
    mem::offset_of!(Location, partition) == 40 && mem::offset_of!(Location, fs_uuid) == 96 &&
    mem::size_of::<Candidates>() == 224
);

type Observe = unsafe extern "C" fn(*mut Inventory) -> bool;
type Inspect = unsafe extern "C" fn(*const c_char, u32, *mut u32, *mut Report) -> u32;

// Keep the previous callback ABI intact. A v2 provider cannot fall back
// to a regular probe if the independently bound HOME visitor is missing.
type InspectHome = unsafe extern "C" fn(*const c_char, u32, *const Guid, *mut u32, *mut Report) -> u32;

#[derive(Clone, Copy)]
enum Probe { Regular(Inspect), Home(InspectHome) }

#[derive(Clone, Copy)]
struct Probes { root: Probe, home: Probe }

impl Probes {
    fn v1(inspect: Option<Inspect>) -> Option<Self> {
        let root = Probe::Regular(inspect?);
        Some(Self { root, home: root })
    }

    fn v2(inspect: Option<Inspect>, home: Option<InspectHome>) -> Option<Self> {
        Some(Self { root: Probe::Regular(inspect?), home: Probe::Home(home?) })
    }
}

fn key(uuid: &Guid) -> [u8; 36] {
    let mut out = [b'-'; 36];
    let mut digits = uuid.iter().flat_map(|b| [b >> 4, b & 15]);
    for (i, dest) in out.iter_mut().enumerate() {
        if !matches!(i, 8 | 13 | 18 | 23) {
            if let Some(x) = digits.next() {
                *dest = if x < 10 { b'0' + x } else { b'a' + x - 10 };
            }
        }
    }
    out
}

fn locate(expected: &Identity, scan: &Inventory, probe: Probe) -> Option<Location> {
    let mut matches = scan.rows.get(..scan.shown as usize)?.iter().filter(|p| p.id == expected.partuuid);
    let p = *matches.next()?;
    if matches.next().is_some() || p.ordinal > scan.count || p.number == 0 { return None; }
    let i = p.ordinal.checked_sub(1)? as usize;
    let disk = *scan.disks.get(i)?;
    let disk_uuid = *scan.disk_ids.get(i)?;
    if disk.identity == 0 || disk.transport != *scan.transport.get(i)? ||
        disk_uuid == [0; 16] || disk_uuid == [0xff; 16] ||
        p.first.checked_add(p.sectors)? > u64::from(disk.sectors) { return None; }

    // Use only the approved key. The existing ext4 service restricts the
    // GPT type, probes the root and checks peers for duplicate FS UUIDs.
    let text = key(&expected.partuuid);
    let mut fs = Report::default();
    let mut status = u32::MAX;
    let rc = unsafe {
        match probe {
            Probe::Regular(f) => f(text.as_ptr().cast(), 36, &mut status, &mut fs),
            Probe::Home(f) => f(text.as_ptr().cast(), 36, &expected.fs_uuid, &mut status, &mut fs),
        }
    };
    if rc != 0 || status != 0 || fs.uuid != expected.fs_uuid ||
        fs.blocks == 0 || u64::from(fs.blocks) > p.sectors / 8 { return None; }
    if matches!(probe, Probe::Home(_)) && (fs.uid, fs.gid, fs.mode) != (0, 0, 0o755) { return None; }
    Some(Location { disk, disk_uuid, partition: p, fs_uuid: fs.uuid })
}

/// # Safety
/// Trusted boot CPU. The immutable expectations come from this build's
/// successful reader. Inputs and writable output are disjoint. Both module
/// callbacks run synchronously, initialize results and retain no pointers.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_select_v1(
    expected: *const Expected, inventory: Option<Observe>, inspect: Option<Inspect>, out: *mut Candidates,
) -> *const c_char {
    unsafe { select(expected, inventory, Probes::v1(inspect), out) }
}

/// # Safety
/// As for v1, with a separate synchronous HOME provider. Both are required.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_select_v2(
    expected: *const Expected, inventory: Option<Observe>, inspect: Option<Inspect>,
    home: Option<InspectHome>, out: *mut Candidates,
) -> *const c_char {
    unsafe { select(expected, inventory, Probes::v2(inspect, home), out) }
}

unsafe fn select(expected: *const Expected, inventory: Option<Observe>,
                 inspect: Option<Probes>, out: *mut Candidates) -> *const c_char {
    if out.is_null() || !out.is_aligned() { return c"invalid selection output".as_ptr(); }
    unsafe { out.write(Candidates::default()); }
    if expected.is_null() || !expected.is_aligned() { return c"missing expectations".as_ptr(); }
    let expected = unsafe { &*expected };
    let (Some(inventory), Some(inspect)) = (inventory, inspect) else {
        return c"volume providers unavailable".as_ptr();
    };
    let mut before = Inventory::default();
    if !unsafe { inventory(&mut before) } || !(1..=4).contains(&before.count) ||
        before.total != before.shown || before.shown > 16 {
        return c"incomplete volume inventory".as_ptr();
    }
    let Some(root) = locate(&expected.root, &before, inspect.root) else {
        return c"root IDs not confirmed".as_ptr();
    };
    let home = match expected.layout {
        1 => Location::default(),
        2 => match locate(&expected.home, &before, inspect.home) {
            Some(v) if v.partition.id != root.partition.id && v.fs_uuid != root.fs_uuid => v,
            _ => return c"HOME IDs not confirmed".as_ptr(),
        },
        _ => return c"unsupported HOME layout".as_ptr(),
    };
    let mut after = Inventory::default();
    if !unsafe { inventory(&mut after) } || !before.same(&after) {
        return c"volume inventory not stable".as_ptr();
    }
    unsafe { out.write(Candidates { root, home }); }
    ptr::null()
}

type SystemCheck = unsafe extern "C" fn(*const c_char, u32, *const [u8; SIZE]) -> *const c_char;

fn matches_selection(scan: &Inventory, inspect: Probes, item: &Deployment, selected: &Candidates) -> bool {
    if !(1..=4).contains(&scan.count) || scan.total != scan.shown || scan.shown > 16 ||
        locate(&item.root.into(), scan, inspect.root).as_ref() != Some(&selected.root) {
        return false;
    }
    match item.home {
        None => selected.home == Location::default(),
        Some(volume) => locate(&volume.into(), scan, inspect.home).as_ref() == Some(&selected.home),
    }
}

/// # Safety
/// The boot CPU supplies the freshly validated read-only record and the
/// successful, independent selection. Trusted callbacks are synchronous,
/// operate on the same read-only devices and never retain a pointer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_confirm_v1(
    record: *const [u8; SIZE], selected: *const Candidates,
    inventory: Option<Observe>, inspect: Option<Inspect>, check: Option<SystemCheck>,
) -> *const c_char {
    unsafe { confirm(record, selected, inventory, Probes::v1(inspect), check) }
}

/// # Safety
/// As for v1. Recheck both roles with the same providers on either side.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_confirm_v2(
    record: *const [u8; SIZE], selected: *const Candidates, inventory: Option<Observe>,
    inspect: Option<Inspect>, home: Option<InspectHome>, check: Option<SystemCheck>,
) -> *const c_char {
    unsafe { confirm(record, selected, inventory, Probes::v2(inspect, home), check) }
}

unsafe fn confirm(record: *const [u8; SIZE], selected: *const Candidates,
                  inventory: Option<Observe>, inspect: Option<Probes>, check: Option<SystemCheck>,
) -> *const c_char {
    if record.is_null() || selected.is_null() || !selected.is_aligned() {
        return c"missing system inputs".as_ptr();
    }
    let (Some(inventory), Some(inspect), Some(check)) = (inventory, inspect, check) else {
        return c"system providers unavailable".as_ptr();
    };
    let (record, selected) = unsafe { (&*record, &*selected) };
    let Some(item) = Deployment::decode(record) else { return c"system record invalid".as_ptr(); };
    if item.manifest.bytes != meridian_installed_root::system_manifest::SIZE as u64 {
        return c"system manifest format unavailable".as_ptr();
    }
    let mut before = Inventory::default();
    if !unsafe { inventory(&mut before) } || !matches_selection(&before, inspect, &item, selected) {
        return c"system selection not confirmed".as_ptr();
    }
    let text = key(&item.root.partuuid);
    let result = unsafe { check(text.as_ptr().cast(), 36, record) };
    if !result.is_null() { return result; }

    // Revalidate both filesystems, even when HOME resides on a different
    // device. Inventory must be the last storage operation of this check.
    let mut after = Inventory::default();
    if !matches_selection(&before, inspect, &item, selected) ||
        !unsafe { inventory(&mut after) } || !before.same(&after) {
        return c"system volume observation changed".as_ptr();
    }
    ptr::null()
}
