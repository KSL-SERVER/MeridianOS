// One deployment, one BSP, one namespace generation. Only ordinary, public
// read-only snapshots enter OS_MOD_VFS. There is no boot or execution grant.
use super::{installed_io::*, key, matches_selection, Candidates, Deployment, Inspect,
            InspectHome, Inventory, Location, Observe, Probes, SIZE};
use core::{cell::UnsafeCell, ffi::{c_char, c_void}, ptr, sync::atomic::{AtomicBool, Ordering}};

#[path = "installed_programs.rs"]
mod programs;
#[path = "installed_storage.rs"]
mod storage;

type ReadOnly = unsafe extern "C" fn(*const Location) -> bool;
type Visit = unsafe extern "C" fn(*const c_char, u32, *const Request) -> i32;
const IO: i32 = -7;
const UNAVAILABLE: i32 = -3;

struct Mounted {
    generation: storage::Generation,
    record: [u8; SIZE],
    item: Deployment,
    selected: Candidates,
    inventory: Inventory,
    observe: Observe,
    inspect: Probes,
    read_only: ReadOnly,
    visit: Visit,
}

struct State {
    attempted: bool,
    last: u64,
    #[cfg(os_installed_broker)]
    registry: storage::Registry,
    mounted: Option<Mounted>,
    seals: [Seal; 2],
}

struct Storage(UnsafeCell<State>);
struct Images(UnsafeCell<Programs>);
// SAFETY: serialized through BUSY, no borrowed pointers survive a visitor.
unsafe impl Sync for Storage {}
unsafe impl Sync for Images {}
static BUSY: AtomicBool = AtomicBool::new(false);
static STORAGE: Storage = Storage(UnsafeCell::new(State {
    #[cfg(os_installed_broker)]
    registry: storage::Registry::empty(),
    attempted: false, last: 0, mounted: None, seals: [Seal::EMPTY, Seal::EMPTY],
}));
// Keep the bounded scratch space in zero-fill storage, not the PE file.
static IMAGES: Images = Images(UnsafeCell::new(
    [const { Program { len: 0, sha256: [0; 32], data: [0; IMAGE_LIMIT] } }; SLOTS],
));

fn exclusive<T>(busy: T, f: impl FnOnce(&mut State) -> T) -> T {
    if BUSY.swap(true, Ordering::Acquire) { return busy; }
    let result = f(unsafe { &mut *STORAGE.0.get() });
    BUSY.store(false, Ordering::Release);
    result
}

impl State {
    fn retire(&mut self) {
        #[cfg(os_installed_broker)]
        self.registry.revoke();
        self.mounted = None;
    }
}

impl Mounted {
    #[inline(never)] // A complete second inventory must not share the publisher's stack frame.
    fn stable(&self) -> bool {
        self.recheck(&mut Inventory::default())
    }

    fn recheck(&self, latest: &mut Inventory) -> bool {
        // This first profile permits one immutable, controlled device.
        // HOME B must belong to that very device, not an independently
        // changing target. No ordinal-only lookup or writable downgrade.
        self.inventory.count == 1 && self.selected.root.partition.ordinal == 1 &&
            unsafe { (self.read_only)(&self.selected.root) } &&
            (self.item.home.is_none() ||
                (self.selected.root.disk == self.selected.home.disk &&
                 unsafe { (self.read_only)(&self.selected.home) })) &&
            matches_selection(&self.inventory, self.inspect, &self.item, &self.selected) &&
            unsafe { (self.observe)(latest) } && self.inventory.same(latest)
    }

    fn request(&self, seal: &mut Seal, home: bool, action: u32) -> Request {
        Request {
            action, role: if home { HOME } else if self.item.home.is_some() { ROOT_B } else { ROOT_A },
            seal, record: &self.record, path: ptr::null(), length: 0,
            file: ptr::null_mut(), meta: ptr::null_mut(), dir: ptr::null_mut(),
            programs: ptr::null_mut(),
        }
    }

    fn run(&self, req: &Request) -> i32 {
        let part = if req.role == HOME { &self.selected.home } else { &self.selected.root };
        let text = key(&part.partition.id);
        unsafe { (self.visit)(text.as_ptr().cast(), 36, req) }
    }

    fn check_both(&self, seals: &mut [Seal; 2], action: u32) -> bool {
        self.run(&self.request(&mut seals[0], false, action)) == 0 &&
            (self.item.home.is_none() || self.run(&self.request(&mut seals[1], true, action)) == 0)
    }

    // Do not take a caller-selected volume, path, record or program. The
    // only input is this still-current publication, pinned until review
    // and destruction of every private image have both finished.
    fn programs(&self, seals: &mut [Seal; 2], images: &mut Programs) -> Option<programs::Report> {
        if !self.stable() { return None; }
        let mut req = self.request(&mut seals[0], false, PROGRAMS);
        req.programs = images;
        if self.run(&req) != 0 || !self.check_both(seals, CONFIRM) || !self.stable() {
            return None;
        }
        let result = programs::review(images)?;
        // Never report a complete set against a generation lost during
        // the last digest and ELF checks. This still grants no execution.
        if result.all_paired() && !self.stable() { return None; }
        Some(result)
    }

    fn route<'a>(item: &Deployment, path: &'a [u8]) -> (bool, &'a [u8]) {
        if item.home.is_none() { return (false, path); }
        if path == b"/home" { return (true, b"/"); }
        if let Some(rest) = path.strip_prefix(b"/home").filter(|p| p.first() == Some(&b'/')) {
            (true, rest)
        } else { (false, path) }
    }

    fn resolve(&self, seals: &mut [Seal; 2], path: &[u8],
               file: *mut c_void, meta: *mut c_void, dir: *mut c_void) -> i32 {
        if !self.stable() { return IO; }
        let (home, local) = Self::route(&self.item, path);
        let mut req = self.request(&mut seals[usize::from(home)], home,
                                   if dir.is_null() { FILE } else { DIRECTORY });
        req.path = local.as_ptr();
        req.length = local.len() as u32;
        req.file = file;
        req.meta = meta;
        req.dir = dir;
        let rc = self.run(&req);
        // A normal miss, private name or unsupported file is not a lost
        // volume. Verify both sets even on those paths before returning.
        if !matches!(rc, 0 | -1 | -4 | -5 | -6 | -9 | -14 | -15) ||
            !self.check_both(seals, CONFIRM) || !self.stable() { return IO; }
        rc
    }
}

/// # Safety
/// Called once through the deployed registry with the protected PE record,
/// successful discovery and synchronous providers pinned by VFS dependencies.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_publish_v1(
    record: *const [u8; SIZE], selected: *const Candidates, observe: Option<Observe>,
    inspect: Option<Inspect>, read_only: Option<ReadOnly>, visit: Option<Visit>,
) -> *const c_char {
    unsafe { publish(record, selected, observe, Probes::v1(inspect), read_only, visit) }
}

/// # Safety
/// As for v1. The independent HOME provider has the same lifetime as
/// the root provider, including every subsequent mounted recheck.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_publish_v2(
    record: *const [u8; SIZE], selected: *const Candidates, observe: Option<Observe>,
    inspect: Option<Inspect>, home: Option<InspectHome>, read_only: Option<ReadOnly>, visit: Option<Visit>,
) -> *const c_char {
    unsafe { publish(record, selected, observe, Probes::v2(inspect, home), read_only, visit) }
}

unsafe fn publish(record: *const [u8; SIZE], selected: *const Candidates, observe: Option<Observe>,
                  inspect: Option<Probes>, read_only: Option<ReadOnly>, visit: Option<Visit>,
) -> *const c_char {
    exclusive(c"root publication busy".as_ptr(), |state| {
        if state.attempted { return c"root publication already attempted".as_ptr(); }
        state.attempted = true;
        let (Some(observe), Some(inspect), Some(read_only), Some(visit)) =
            (observe, inspect, read_only, visit) else { return c"root providers unavailable".as_ptr(); };
        if record.is_null() || selected.is_null() || !selected.is_aligned() {
            return c"root publication inputs unavailable".as_ptr();
        }
        let (record, selected) = unsafe { (*record, *selected) };
        let Some(item) = Deployment::decode(&record) else { return c"deployment record invalid".as_ptr(); };
        let mut inventory = Inventory::default();
        if !unsafe { observe(&mut inventory) } { return c"root inventory unavailable".as_ptr(); }
        let Some(generation) = storage::Generation::issue(&mut state.last, item.home.is_some())
            else { return c"root generation exhausted".as_ptr(); };
        let view = Mounted { generation, record, item, selected, inventory, observe, inspect, read_only, visit };
        if !view.stable() { return c"root media not confirmed".as_ptr(); }
        if !view.check_both(&mut state.seals, PREPARE) {
            return c"immutable ROOT or HOME not prepared".as_ptr();
        }
        if !view.check_both(&mut state.seals, CONFIRM) || !view.stable() {
            return c"root view changed".as_ptr();
        }
        state.mounted = Some(view);
        ptr::null()
    })
}

/// # Safety
/// The VFS lock owns the canonical path and the exclusive output slots
/// (file and meta together, or dir alone) through the final confirmation.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_lookup_v1(
    path: *const u8, len: u32, file: *mut c_void, meta: *mut c_void, dir: *mut c_void,
) -> i32 {
    if path.is_null() || !(1..=127).contains(&len) ||
        file.is_null() != meta.is_null() || file.is_null() == dir.is_null() { return -1; }
    let path = unsafe { core::slice::from_raw_parts(path, len as usize) };
    exclusive(-12, |state| {
        let Some(view) = &state.mounted else { return UNAVAILABLE; };
        let rc = view.resolve(&mut state.seals, path, file, meta, dir);
        if rc == IO { state.retire(); }
        rc
    })
}

// Private boot diagnostic only. The catalog owns the VFS reference.
// Never expose a partially reviewed set, borrowed bytes or execution right.
#[unsafe(no_mangle)]
pub extern "C" fn os_installed_programs_v1() -> programs::Report {
    exclusive(programs::Report::EMPTY, |state| {
        let Some(view) = &state.mounted else { return programs::Report::EMPTY; };
        let images = IMAGES.0.get();
        // SAFETY: BUSY holds the exclusive loan. Every field accepts
        // zero; scrub partial transfers without a boot-stack-sized copy.
        let result = unsafe { view.programs(&mut state.seals, &mut *images) };
        let result = result.filter(|report| !report.all_paired() || view.check_storage(&mut state.seals));
        #[cfg(os_installed_broker)]
        if result.as_ref().is_some_and(programs::Report::all_paired) {
            // The verified slots are still in this exclusive loan. Only
            // role-specific expectations, never file bytes, are retained.
            state.registry.pin(view, unsafe { &*images });
        } else {
            state.registry.revoke();
        }
        unsafe { images.write_bytes(0, 1); }
        if result.is_none() { state.retire(); }
        result.unwrap_or(programs::Report::EMPTY)
    })
}

// Serialized registry stop. Restarting the module cannot rebind the old view.
#[unsafe(no_mangle)]
pub extern "C" fn os_installed_stop_v1() {
    exclusive((), |state| {
        state.attempted = true;
        state.retire();
    });
}
