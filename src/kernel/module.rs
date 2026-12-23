#![no_std]

use core::{
    cell::UnsafeCell,
    ffi::c_void,
    mem::{align_of, size_of},
    sync::atomic::{AtomicBool, Ordering},
};

// Keep the v1 C layout and status values in sync with include/os/module.h.
const VERSION: u32 = 1;
const MODULES: usize = 16;
const DEPS: usize = 8;
const REFS: usize = 32;
const REQUIRED: u32 = 1;
const PINNED: u32 = 2;

const OK: i32 = 0;
const INVALID: i32 = -1;
const CAPACITY: i32 = -2;
const DUPLICATE: i32 = -3;
const MISSING: i32 = -4;
const INCOMPATIBLE: i32 = -5;
const CYCLE: i32 = -6;
const INIT_FAILED: i32 = -7;
const BUSY: i32 = -8;
const NOT_ACTIVE: i32 = -9;
const ALREADY_ACTIVE: i32 = -10;
const PINNED_ERROR: i32 = -11;

#[repr(C)]
pub struct Interface {
    version: u32,
    size: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Dependency {
    id: u32,
    version: u32,
    min_size: u32,
}
const NO_DEP: Dependency = Dependency { id: 0, version: 0, min_size: 0 };

type Init = extern "C" fn(*mut c_void, *const *const Interface, usize) -> bool;
type Fini = extern "C" fn(*mut c_void);
type Report = extern "C" fn(u32, i32, *mut c_void);

#[repr(C)]
pub struct Descriptor {
    version: u32,
    size: u32,
    id: u32,
    flags: u32,
    deps: *const Dependency,
    dep_count: usize,
    interface: *const Interface,
    init: Option<Init>,
    fini: Option<Fini>,
    context: *mut c_void,
}

#[repr(C)]
pub struct Reference {
    interface: *const Interface,
    token: u64,
}

#[cfg(os_module_stop_diag)]
#[repr(C)]
pub struct StopSnapshot {
    id: u32,
    flags: u32,
    stop_status: i32,
    ref_count: u32,
    dependent_count: u32,
    dependent_ids: [u32; MODULES - 1],
}

#[cfg(os_module_stop_diag)]
const _: () = assert!(size_of::<StopSnapshot>() == 80);

#[cfg(os_module_stop_diag)]
impl StopSnapshot {
    const EMPTY: Self = Self {
        id: 0, flags: 0, stop_status: 0, ref_count: 0, dependent_count: 0,
        dependent_ids: [0; MODULES - 1],
    };
}

#[derive(Clone, Copy)]
struct Module {
    id: u32,
    flags: u32,
    deps: [Dependency; DEPS],
    dep_count: usize,
    interface: *const Interface,
    version: u32,
    size: u32,
    init: Option<Init>,
    fini: Option<Fini>,
    context: *mut c_void,
    active: bool,
    failed_init: bool,
}
const EMPTY: Module = Module {
    id: 0, flags: 0, deps: [NO_DEP; DEPS], dep_count: 0,
    interface: core::ptr::null(), version: 0, size: 0,
    init: None, fini: None, context: core::ptr::null_mut(),
    active: false, failed_init: false,
};

#[derive(Clone, Copy)]
struct Lease { token: u64, index: usize }
const NO_LEASE: Lease = Lease { token: 0, index: 0 };

#[derive(PartialEq)]
enum Phase { Unconfigured, Booting, Ready, Aborted }

struct Registry {
    phase: Phase,
    modules: [Module; MODULES],
    count: usize,
    order: [usize; MODULES], // actual successful activations, oldest first
    running: usize,
    leases: [Lease; REFS],
    issued: u64,
}
const EMPTY_REGISTRY: Registry = Registry {
    phase: Phase::Unconfigured, modules: [EMPTY; MODULES], count: 0,
    order: [0; MODULES], running: 0, leases: [NO_LEASE; REFS], issued: 0,
};

#[derive(Clone, Copy)]
struct Failure { id: u32, code: i32 }
type Result<T> = core::result::Result<T, Failure>;

fn error<T>(id: u32, code: i32) -> Result<T> { Err(Failure { id, code }) }

fn compatible(module: &Module, version: u32, minimum: u32) -> bool {
    version != 0 && minimum as usize >= size_of::<Interface>()
        && module.version == version && module.size >= minimum
}

fn aligned<T>(pointer: *const T) -> bool {
    !pointer.is_null() && (pointer as usize) % align_of::<T>() == 0
}

impl Registry {
    fn lookup(&self, id: u32) -> Option<usize> {
        self.modules.iter().take(self.count).position(|m| m.id == id)
    }

    // Copy metadata/deps so they are immutable after catalog construction.
    // Raw service tables remain immutable borrows from the built-in module.
    unsafe fn catalog(&mut self, descriptors: &[Descriptor]) -> Result<()> {
        self.count = 0;
        for d in descriptors {
            if d.version != VERSION || d.size as usize != size_of::<Descriptor>() {
                return error(d.id, INCOMPATIBLE);
            }
            if d.id == 0 || d.flags & !(REQUIRED | PINNED) != 0 || !aligned(d.interface)
                || d.init.is_some() != d.fini.is_some()
                || (d.dep_count != 0 && !aligned(d.deps)) {
                return error(d.id, INVALID);
            }
            if d.dep_count > DEPS { return error(d.id, CAPACITY); }
            if self.lookup(d.id).is_some() { return error(d.id, DUPLICATE); }
            // SAFETY: an aligned, nonnull table header follows the ABI.
            // Caller guarantees backing storage for that header and table.
            let interface = unsafe { &*d.interface };
            if interface.version == 0 || (interface.size as usize) < size_of::<Interface>() {
                return error(d.id, INCOMPATIBLE);
            }
            let mut deps = [NO_DEP; DEPS];
            if d.dep_count != 0 {
                // SAFETY: checked count and pointer shape; caller supplies
                // a readable, immutable dependency array during boot.
                let incoming = unsafe { core::slice::from_raw_parts(d.deps, d.dep_count) };
                for (i, &dep) in incoming.iter().enumerate() {
                    if dep.id == 0 || deps.iter().take(i).any(|p| p.id == dep.id) {
                        return error(d.id, INVALID);
                    }
                    if dep.version == 0 || (dep.min_size as usize) < size_of::<Interface>() {
                        return error(d.id, INCOMPATIBLE);
                    }
                    *deps.get_mut(i).ok_or(Failure { id: d.id, code: CAPACITY })? = dep;
                }
            }
            let slot = self.modules.get_mut(self.count)
                .ok_or(Failure { id: d.id, code: CAPACITY })?;
            *slot = Module {
                id: d.id, flags: d.flags, dep_count: d.dep_count, deps,
                interface: d.interface, version: interface.version, size: interface.size,
                init: d.init, fini: d.fini, context: d.context, ..EMPTY
            };
            self.count += 1;
        }
        Ok(())
    }

    // The graph is validated completely for this start before calling
    // any initializer. Indices in the bit sets are bounded by MODULES.
    fn visit(&self, index: usize, plan: &mut Plan) -> Result<()> {
        let m = self.modules.get(index).ok_or(Failure { id: 0, code: INVALID })?;
        let bit = 1u32 << (index & 31);
        if m.active || plan.done & bit != 0 { return Ok(()); }
        if plan.gray & bit != 0 { return error(m.id, CYCLE); }
        if self.phase == Phase::Booting && m.failed_init {
            return error(m.id, INIT_FAILED);
        }
        plan.gray |= bit;
        for dep in m.deps.iter().take(m.dep_count) {
            let child = self.lookup(dep.id).ok_or(Failure { id: m.id, code: MISSING })?;
            let provider = self.modules.get(child).ok_or(Failure { id: m.id, code: INVALID })?;
            if !compatible(provider, dep.version, dep.min_size) {
                return error(m.id, INCOMPATIBLE);
            }
            self.visit(child, plan)?;
        }
        plan.gray &= !bit;
        plan.done |= bit;
        *plan.order.get_mut(plan.count).ok_or(Failure { id: m.id, code: CAPACITY })? = index;
        plan.count += 1;
        Ok(())
    }

    fn activate(&mut self, index: usize) -> Result<()> {
        let m = self.modules.get(index).ok_or(Failure { id: 0, code: INVALID })?;
        let id = m.id;
        let mut tables = [core::ptr::null(); DEPS];
        for (out, dep) in tables.iter_mut().zip(m.deps.iter().take(m.dep_count)) {
            let provider = self.lookup(dep.id).and_then(|i| self.modules.get(i))
                .ok_or(Failure { id, code: MISSING })?;
            if !provider.active { return error(id, NOT_ACTIVE); }
            *out = provider.interface;
        }
        // Locate both destination slots before calling a side-effecting
        // initializer, so recording success cannot subsequently fail.
        let activated = self.order.get_mut(self.running)
            .ok_or(Failure { id, code: CAPACITY })?;
        let m = self.modules.get_mut(index).ok_or(Failure { id, code: INVALID })?;
        if let Some(init) = m.init {
            if !init(m.context, tables.as_ptr(), m.dep_count) {
                if let Some(fini) = m.fini { fini(m.context); }
                m.failed_init = true;
                return error(id, INIT_FAILED);
            }
        }
        m.failed_init = false;
        m.active = true;
        *activated = index;
        self.running += 1;
        Ok(())
    }

    fn deactivate(&mut self, index: usize) {
        if let Some(m) = self.modules.get_mut(index) {
            if m.active {
                if let Some(fini) = m.fini { fini(m.context); }
                m.active = false;
            }
        }
    }

    fn rollback(&mut self, boundary: usize) {
        while self.running > boundary {
            self.running -= 1;
            if let Some(&idx) = self.order.get(self.running) { self.deactivate(idx); }
        }
    }

    fn start(&mut self, index: usize) -> Result<()> {
        let m = self.modules.get(index).ok_or(Failure { id: 0, code: INVALID })?;
        if m.active { return error(m.id, ALREADY_ACTIVE); }
        let mut plan = Plan { gray: 0, done: 0, order: [0; MODULES], count: 0 };
        self.visit(index, &mut plan)?;
        let checkpoint = self.running;
        for &idx in plan.order.iter().take(plan.count) {
            if let Err(why) = self.activate(idx) {
                self.rollback(checkpoint);
                return Err(why);
            }
        }
        Ok(())
    }

    fn stop(&mut self, id: u32) -> i32 {
        let Some(index) = self.lookup(id) else { return MISSING; };
        let Some(m) = self.modules.get(index) else { return INVALID; };
        if !m.active { return NOT_ACTIVE; }
        if m.flags & (REQUIRED | PINNED) != 0 { return PINNED_ERROR; }
        if self.leases.iter().any(|r| r.token != 0 && r.index == index)
            || self.modules.iter().take(self.count).any(|other| {
                other.active && other.deps.iter().take(other.dep_count).any(|d| d.id == id)
            }) { return BUSY; }
        let Some(at) = self.order.iter().take(self.running).position(|&i| i == index)
            else { return INVALID; };
        self.deactivate(index);
        self.running -= 1;
        for i in at..self.running {
            let Some(&next) = self.order.get(i + 1) else { return INVALID; };
            let Some(removed) = self.order.get_mut(i) else { return INVALID; };
            *removed = next;
        }
        OK
    }

    #[cfg(os_module_stop_diag)]
    fn stop_snapshot(&self, id: u32, out: &mut StopSnapshot) -> i32 {
        let Some(index) = self.lookup(id) else { return MISSING; };
        let Some(module) = self.modules.get(index) else { return INVALID; };
        let mut snap = StopSnapshot { id, flags: module.flags, ..StopSnapshot::EMPTY };
        if !module.active {
            snap.stop_status = NOT_ACTIVE;
        } else {
            snap.ref_count = self.leases.iter().filter(|r| r.token != 0 && r.index == index).count() as u32;
            for dependent in self.modules.iter().take(self.count) {
                if dependent.active && dependent.deps.iter().take(dependent.dep_count).any(|d| d.id == id) {
                    let Some(next) = snap.dependent_ids.get_mut(snap.dependent_count as usize)
                        else { return INVALID; };
                    *next = dependent.id;
                    snap.dependent_count += 1;
                }
            }
            snap.stop_status = if module.flags & (REQUIRED | PINNED) != 0 { PINNED_ERROR }
                else if snap.ref_count != 0 || snap.dependent_count != 0 { BUSY }
                else if !self.order.iter().take(self.running).any(|&i| i == index) { INVALID }
                else { OK };
        }
        *out = snap;
        OK
    }

    fn acquire(&mut self, id: u32, version: u32, min_size: u32, out: &mut Reference) -> i32 {
        let Some(index) = self.lookup(id) else { return MISSING; };
        let Some(m) = self.modules.get(index) else { return INVALID; };
        if !m.active { return NOT_ACTIVE; }
        if !compatible(m, version, min_size) { return INCOMPATIBLE; }
        let Some(lease) = self.leases.iter_mut().find(|r| r.token == 0) else { return CAPACITY; };
        // Never issue the same token again, even after overflow or reload.
        let Some(token) = self.issued.checked_add(1) else { return CAPACITY; };
        self.issued = token;
        *lease = Lease { token, index };
        *out = Reference { interface: m.interface, token };
        OK
    }
}

struct Plan {
    gray: u32,
    done: u32,
    order: [usize; MODULES],
    count: usize,
}

// The registry takes no dynamic resources itself. Normal callers are
// serialized by the boot/TTY pump; the atomic guard rejects accidental
// reentry without deadlocking or aliasing mutable state.
struct Guarded(UnsafeCell<Registry>);
// SAFETY: all access to REGISTRY goes through with_registry().
unsafe impl Sync for Guarded {}
static REGISTRY: Guarded = Guarded(UnsafeCell::new(EMPTY_REGISTRY));
static HELD: AtomicBool = AtomicBool::new(false);

fn with_registry(f: impl FnOnce(&mut Registry) -> i32) -> i32 {
    if HELD.swap(true, Ordering::Acquire) { return BUSY; }
    // SAFETY: only this caller owns the guard; the callback cannot escape
    // a reference or reenter. All code using the singleton is below.
    let status = f(unsafe { &mut *REGISTRY.0.get() });
    HELD.store(false, Ordering::Release);
    status
}

fn report_failure(report: Option<Report>, context: *mut c_void, root: u32, why: Failure) {
    if let Some(report) = report {
        if why.id != root { report(why.id, why.code, context); }
        report(root, why.code, context);
    }
}

/// # Safety
/// Descriptors and their dependencies must be valid readable arrays for the
/// duration of this call. Provider tables and callback contexts are static
/// kernel storage. The report callback's context is borrowed for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_modules_boot_v1(
    list: *const Descriptor, count: usize, report: Option<Report>, context: *mut c_void,
) -> i32 {
    with_registry(|r| {
        if r.phase != Phase::Unconfigured { return ALREADY_ACTIVE; }
        if count > MODULES {
            report_failure(report, context, 0, Failure { id: 0, code: CAPACITY });
            return CAPACITY;
        }
        if count != 0 && !aligned(list) {
            report_failure(report, context, 0, Failure { id: 0, code: INVALID });
            return INVALID;
        }
        let descriptors = if count == 0 {
            &[]
        } else {
            // SAFETY: shape checked above; valid backing storage is part
            // of the trusted built-in caller's contract.
            unsafe { core::slice::from_raw_parts(list, count) }
        };
        if let Err(why) = unsafe { r.catalog(descriptors) } {
            r.count = 0;
            report_failure(report, context, why.id, why);
            return why.code;
        }
        r.phase = Phase::Booting;
        // Start required nodes first. A single critical failure rolls back
        // even the earlier independent required nodes (latest first).
        for required_pass in [true, false] {
            for index in 0..r.count {
                let Some(m) = r.modules.get(index) else { continue; };
                let root = m.id;
                if m.active || (m.flags & REQUIRED != 0) != required_pass { continue; }
                if let Err(why) = r.start(index) {
                    if required_pass {
                        r.rollback(0);
                        r.phase = Phase::Aborted;
                        report_failure(report, context, root, why);
                        return why.code;
                    }
                    report_failure(report, context, root, why);
                }
            }
        }
        r.phase = Phase::Ready;
        OK
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_module_start_v1(id: u32) -> i32 {
    with_registry(|r| {
        if r.phase != Phase::Ready { return NOT_ACTIVE; }
        let Some(index) = r.lookup(id) else { return MISSING; };
        match r.start(index) { Ok(()) => OK, Err(why) => why.code }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_module_stop_v1(id: u32) -> i32 {
    with_registry(|r| {
        if r.phase != Phase::Ready { NOT_ACTIVE } else { r.stop(id) }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_module_active_v1(id: u32) -> bool {
    with_registry(|r| {
        i32::from(r.phase == Phase::Ready &&
            r.lookup(id).and_then(|i| r.modules.get(i)).is_some_and(|m| m.active))
    }) == 1
}

/// # Safety
/// Nonnull, aligned output is valid, writable and disjoint from registry,
/// descriptors and borrowed service tables. It may be uninitialized.
#[cfg(os_module_stop_diag)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_module_stop_snapshot_v1(id: u32, out: *mut StopSnapshot) -> i32 {
    if !aligned(out) { return INVALID; }
    unsafe { out.write(StopSnapshot::EMPTY); }
    with_registry(|r| {
        if r.phase != Phase::Ready { return NOT_ACTIVE; }
        // The output is initialized above. Error paths leave it all zero.
        r.stop_snapshot(id, unsafe { &mut *out })
    })
}

/// # Safety
/// out points to a valid writable Reference and does not alias the registry,
/// its descriptors, or any borrowed interface table.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_module_acquire_v1(
    id: u32, version: u32, min_size: u32, out: *mut Reference,
) -> i32 {
    if !aligned(out) { return INVALID; }
    with_registry(|r| {
        if r.phase != Phase::Ready { return NOT_ACTIVE; }
        // Output storage may be an uninitialized C local; create a
        // reference to initialized Rust storage only and write on success.
        let mut reference = Reference { interface: core::ptr::null(), token: 0 };
        let status = r.acquire(id, version, min_size, &mut reference);
        if status == OK { unsafe { out.write(reference); } }
        status
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_module_release_v1(token: u64) -> i32 {
    if token == 0 { return INVALID; }
    with_registry(|r| {
        if r.phase != Phase::Ready { return NOT_ACTIVE; }
        let Some(lease) = r.leases.iter_mut().find(|l| l.token == token) else { return INVALID; };
        *lease = NO_LEASE;
        OK
    })
}

