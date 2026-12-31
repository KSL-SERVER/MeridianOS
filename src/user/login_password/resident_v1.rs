//! Permanent, one-boot owner for the installed kernel's credential table.
//! No caller-selected record, authorization from disk, or default provider.
#![no_std]
#![deny(unsafe_op_in_unsafe_fn)]

use core::{cell::UnsafeCell, ffi::c_char, mem::size_of, num::NonZeroU64 as Serial, ptr,
           sync::atomic::{AtomicBool, AtomicU8, Ordering}};
use first_account::{Deployment, HomeLocation, Mount, View, Volume};
use login_password::installed_v1::{preflight, OwnerV1, Review, Scope};
use logind::{Account, PasswordRef, Result, Unavailable};
use meridian_installed_root as root;

#[allow(dead_code)]
#[path = "../../kernel/init_values.rs"]
mod values;
pub use values::{Digest, Epoch, Identity, Owner};
pub mod custody_v1;

/// Protected, immutable and independently provisioned. Pin the complete
/// delivery, not just a volume name or an executable from the candidate.
pub struct Approval {
    pub generation: Serial,
    pub delivery: root::Deployment,
    pub programs: [[u8;32];5], // mrdsh, deviced, init, logind, mountd
    pub account: Account,
    pub password: PasswordRef,
    pub records_sha256: [u8;32],
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Boot {
    pub init: Identity, pub root: u64, pub home: u64, pub terminal: u64,
    pub input: u64, pub output: u64, pub error: u64, pub logind: Digest, pub shell: Digest,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Worker { Pending, Bound(Identity), Detached }

#[derive(Clone, Copy, PartialEq)]
pub struct Lease {
    pub generation: Serial,
    pub key: Serial,
    pub boot: Boot,
    pub worker: Worker,
}

/// # Safety
/// Only the trusted resident backend owning the registered vault AND
/// installed session source, protected verifier, randomness, cleanup and
/// fixed logind runtime. No reconstruction from disk, argv, IPC or logs.
/// active returns the SAME protected object while enabled, independently
/// current and rollback-protected. Revoke immediately on any loss, even
/// between observations; invalidate work and sessions independently.
/// All calls are bounded, nonreentrant, under a single BSP guard. Never
/// schedule, read files, call into the issuer/ledger or borrow the console.
pub unsafe trait BackendV1: Sync {
    fn active(&self) -> Option<&'static Approval>;
    /// Independently hold all paths above for this exact scope and init.
    /// Fresh nonreusable key on success, no partial hold on failure.
    fn reserve(&self, scope: &Scope, boot: &Boot) -> Option<Serial>;
    /// Bind the actual private startup reservation or acquire nothing.
    /// Only the protected worker may use the review after publication.
    fn bind(&self, bound: &Lease, review: &'static Review<'static>) -> bool;
    /// Sample the actual live reservation; not an echo of caller values.
    fn current(&self) -> Option<Lease>;
    /// Infallible, including after revocation. Detach cancels even a
    /// provisional worker and keeps only isolation for ordered shutdown.
    fn detach(&self, bound: &Lease);
    fn release(&self, lease: &Lease);
}

#[repr(C)]
struct Credentials {
    version: u32, size: u32,
    reserve: extern "C" fn(Option<&Boot>) -> u64,
    bind: extern "C" fn(Option<&Boot>, u64, Option<&Identity>) -> bool,
    current: extern "C" fn(Option<&Boot>, u64, Option<&Identity>) -> bool,
    detach: extern "C" fn(Option<&Boot>, u64, Option<&Identity>),
    release: extern "C" fn(Option<&Boot>, u64),
}
#[repr(C)]
struct Mounts { root: u64, home: u64 }

const _: () = assert!(size_of::<Boot>() == 208 && size_of::<Credentials>() == 48 &&
                      size_of::<Mounts>() == 16);
extern "C" {
    static os_installed_root_slot_v1: [u8;256];
    static os_installed_policy_pins_v1: [[u8;32];5];
    fn os_installed_init_source_open_v1() -> bool;
    fn os_console_vault_registered_v1() -> bool;
    fn os_process_login_source_registered_v1() -> bool;
    fn os_process_boot_credentials_v1(c: Credentials) -> bool;
    fn os_installed_storage_epoch_v1() -> Epoch;
    fn os_installed_storage_mounts_v1(epoch: Epoch) -> Mounts;
    fn os_scheduler_service_context_v1() -> bool;
    fn os_scheduler_installed_console_v1() -> bool;
    fn os_thread_can_park_v1() -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_panic(reason: *const c_char) -> !;
}

// Published fields are never replaced, mutated or freed, even on failure.
// No mutable reference or lock spans disk I/O, a callback or a worker loan.
struct Slot<T>(AtomicU8, UnsafeCell<Option<T>>);
unsafe impl<T: Send + Sync> Sync for Slot<T> {}
impl<T> Slot<T> {
    const fn empty() -> Self { Self(AtomicU8::new(0), UnsafeCell::new(None)) }
    fn put(&'static self, value: T) -> Option<&'static T> {
        self.0.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire).ok()?;
        // SAFETY: exactly one writer; no reader until the release below.
        unsafe { self.1.get().write(Some(value)); }
        self.0.store(2, Ordering::Release);
        self.get()
    }
    fn get(&'static self) -> Option<&'static T> {
        if self.0.load(Ordering::Acquire) != 2 { return None; }
        // SAFETY: the published value is immutable for this boot.
        unsafe { &*self.1.get() }.as_ref()
    }
}

struct Registration {
    source: &'static dyn BackendV1, pin: &'static Approval, expected: Deployment,
}
struct Resident { registration: &'static Registration, scope: Scope }
static REGISTERED: Slot<Registration> = Slot::empty();
static OWNER: Slot<Resident> = Slot::empty();
static REVIEW: Slot<Review<'static>> = Slot::empty();
static HELD: Slot<Lease> = Slot::empty();
static BOUND: Slot<Lease> = Slot::empty();
static DETACHED: AtomicBool = AtomicBool::new(false);
static RELEASED: AtomicBool = AtomicBool::new(false);
static DEAD: AtomicBool = AtomicBool::new(false);

/// One-way kill switch. No new review, reservation or worker may replace
/// this one. Infallible cleanup of the original lease remains possible.
pub fn revoke() {
    DEAD.store(true, Ordering::Release);
    custody_v1::erase();
}
fn live() -> bool { !DEAD.load(Ordering::Acquire) }
fn checked<T>(value: Option<T>) -> Option<T> {
    if value.is_none() { revoke(); }
    value.filter(|_| live())
}

// Only for short checks from the unguarded permanent console or protected
// worker. Credential callbacks already have their single guard.
fn guarded<T>(f: impl FnOnce() -> Option<T>) -> Option<T> {
    if !unsafe { os_preempt_disable_v1() } { return None; }
    let v = if unsafe { os_thread_can_park_v1() } { f() } else { None };
    if !unsafe { os_preempt_enable_v1() } {
        unsafe { os_panic(c"login owner guard".as_ptr()); }
    }
    v
}

impl Approval {
    fn expected(&self) -> Option<Deployment> {
        // The deployment entry must already have checked the protected
        // D-029 record and MRDSYS before the provider registers.
        let data = self.delivery.encode()?;
        if data != unsafe { os_installed_root_slot_v1 } ||
            self.programs != unsafe { os_installed_policy_pins_v1 } { return None; }
        let convert = |v: root::Volume| Volume { partuuid: v.partuuid, fs_uuid: v.fs_uuid };
        Some(Deployment { root: convert(self.delivery.root), home: self.delivery.home.map(convert) })
    }
}

impl Registration {
    fn active(&self) -> bool {
        live() && self.source.active().is_some_and(|p| ptr::eq(p, self.pin)) && live()
    }

    fn capture(&'static self) -> Option<Resident> {
        if !self.active() || !unsafe { os_scheduler_installed_console_v1() } { return None; }
        let epoch = unsafe { os_installed_storage_epoch_v1() };
        let mounts = unsafe { os_installed_storage_mounts_v1(epoch) };
        let view_generation = Serial::new(epoch.view)?;
        let root = Mount { volume: self.expected.root, view_generation,
                           mount_generation: Serial::new(mounts.root)? };
        let home = match self.expected.home {
            Some(volume) => HomeLocation::Mounted(Mount { volume, view_generation,
                mount_generation: Serial::new(mounts.home)? }),
            None if mounts.home == 0 => HomeLocation::InRoot,
            None => return None,
        };
        Some(Resident { registration: self, scope: Scope {
            generation: self.pin.generation, view: View { root, home },
            inventory: Serial::new(epoch.inventory)?, account: self.pin.account,
            password: self.pin.password, records_sha256: self.pin.records_sha256,
        } })
    }
}

impl Resident {
    fn mounted(&self) -> bool {
        let m = unsafe { os_installed_storage_mounts_v1(self.epoch()) };
        m.root == self.scope.view.root.mount_generation.get() && m.home == self.home()
    }
    fn epoch(&self) -> Epoch {
        Epoch { view: self.scope.view.root.view_generation.get(), inventory: self.scope.inventory.get() }
    }
    fn home(&self) -> u64 {
        match self.scope.view.home {
            HomeLocation::Mounted(h) => h.mount_generation.get(),
            _ => 0,
        }
    }
    fn current(&self, lease: &Lease) -> bool {
        let r = self.registration;
        r.active() && self.mounted() && r.source.current().as_ref() == Some(lease) &&
            self.mounted() && r.active()
    }
}

impl OwnerV1 for Resident {
    fn enabled(&self) -> Result<Option<Scope>> {
        checked(guarded(|| {
            // Before publication only the single console preflight may
            // consult this owner. Afterwards only an actual bound lease.
            if REVIEW.get().is_none() {
                if !unsafe { os_scheduler_installed_console_v1() } ||
                    !self.registration.active() || !self.mounted() { return None; }
            } else if DETACHED.load(Ordering::Acquire) {
                // A cancelled worker may resume after orderly detach.
                // Retire its Review without revoking the isolation lease
                // still needed by the supervisor to finish stopping.
                return Some(None);
            } else if !self.current(BOUND.get()?) {
                return None;
            }
            Some(Some(self.scope))
        })).ok_or(Unavailable)
    }
}

/// Called once before issuer freeze and root publication, AFTER the
/// deployment checks and actual installed vault and session registrations.
pub fn register(source: &'static dyn BackendV1) -> Result<()> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(Unavailable); }
    checked((|| {
        if !live() || REGISTERED.get().is_some() ||
            !unsafe { os_installed_init_source_open_v1() && os_console_vault_registered_v1() &&
                os_process_login_source_registered_v1() } { return None; }
        let pin = guarded(|| source.active())?;
        let r = REGISTERED.put(Registration { source, pin, expected: pin.expected()? })?;
        let c = Credentials { version: 1, size: size_of::<Credentials>() as u32,
            reserve, bind, current, detach, release };
        // SAFETY: only permanent callbacks, no references to the caller.
        guarded(|| r.active().then_some(()))?;
        if !unsafe { os_process_boot_credentials_v1(c) && os_installed_init_source_open_v1() } {
            return None;
        }
        guarded(|| r.active().then_some(()))
    })()).ok_or(Unavailable)
}

/// Once after the actual five-program review but BEFORE attempting init.
/// A successful file comparison does not reserve or bind anything.
pub fn review() -> Result<()> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(Unavailable); }
    checked((|| {
        let r = REGISTERED.get()?;
        let owner = OWNER.put(guarded(|| r.capture())?)?;
        // No guard or mutable registry borrow across disk access.
        let review = preflight(r.expected, Some(owner)).ok()?;
        guarded(|| (r.active() && owner.mounted()).then_some(()))?;
        REVIEW.put(review)?;
        Some(())
    })()).ok_or(Unavailable)
}

fn service(id: &Identity, uid: u32, digest: Digest) -> bool {
    let o = id.owner;
    o.pid != 0 && o.task != 0 && o.space != 0 && o.principal != 0 &&
        id.uid == uid && id.gid == uid && id.digest == digest
}

fn start(b: &Boot) -> Option<u64> {
    REVIEW.get()?;
    let o = OWNER.get()?;
    let r = o.registration;
    let p = &r.pin.programs;
    if HELD.get().is_some() || !unsafe { os_scheduler_installed_console_v1() } ||
        !service(&b.init, 996, Digest(p[2])) || b.init.epoch != o.epoch() ||
        b.root != o.scope.view.root.mount_generation.get() || b.home != o.home() ||
        b.init.generation <= b.root.max(b.home) || b.terminal == 0 ||
        b.input <= b.init.generation || b.output <= b.input || b.error <= b.output ||
        b.logind != Digest(p[3]) || b.shell != Digest(p[0]) || !o.mounted() || !r.active() {
        return None;
    }
    let key = r.source.reserve(&o.scope, b)?;
    let lease = Lease { generation: r.pin.generation, key, boot: *b, worker: Worker::Pending };
    if HELD.put(lease).is_none() {
        // This hold was never published; unwind it separately.
        r.source.release(&lease);
        return None;
    }
    o.current(&lease).then_some(key.get())
}

fn held() -> Option<Lease> {
    if DETACHED.load(Ordering::Acquire) {
        Some(Lease { worker: Worker::Detached, ..*HELD.get()? })
    } else {
        BOUND.get().or_else(|| HELD.get()).copied()
    }
}

fn matches(b: Option<&Boot>, key: u64, worker: Option<&Identity>) -> Option<Lease> {
    let lease = held()?;
    let bound = match &lease.worker { Worker::Bound(w) => Some(w), _ => None };
    if b != Some(&lease.boot) || key != lease.key.get() ||
        worker != bound || !OWNER.get()?.current(&lease) { return None; }
    Some(lease)
}

extern "C" fn reserve(b: Option<&Boot>) -> u64 {
    if let Some(key) = checked(b.and_then(start)) { return key; }
    // Even a lost reply or a failed first current may be followed by a
    // release. Mark a published hold consumed before calling the backend.
    finish();
    0
}
extern "C" fn current(b: Option<&Boot>, key: u64, worker: Option<&Identity>) -> bool {
    checked(matches(b, key, worker)).is_some()
}
extern "C" fn bind(b: Option<&Boot>, key: u64, worker: Option<&Identity>) -> bool {
    checked((|| {
        if !unsafe { os_scheduler_installed_console_v1() } { return None; }
        let lease = matches(b, key, None)?;
        let w = *worker?;
        let i = lease.boot.init;
        if lease.worker != Worker::Pending || !service(&w, 999, lease.boot.logind) ||
            w.epoch != i.epoch || w.generation <= lease.boot.error ||
            w.owner.pid == i.owner.pid || w.owner.task == i.owner.task ||
            w.owner.space == i.owner.space || w.owner.principal == i.owner.principal {
            return None;
        }
        let o = OWNER.get()?;
        let bound = Lease { worker: Worker::Bound(w), ..lease };
        let source = o.registration.source;
        if !source.bind(&bound, REVIEW.get()?) { return None; }
        if BOUND.put(bound).is_none() || !o.current(&bound) {
            DETACHED.store(true, Ordering::Release);
            source.detach(&bound);
            return None;
        }
        Some(())
    })()).is_some()
}

// The issuer must be able to unwind even on policy loss or a failed
// current(). Always clean up the ORIGINAL reservation, never a replacement.
fn cancel() {
    if let (Some(r), Some(bound)) = (REGISTERED.get(), BOUND.get()) {
        if !DETACHED.swap(true, Ordering::AcqRel) {
            custody_v1::erase();
            r.source.detach(bound);
        }
    }
}
extern "C" fn detach(b: Option<&Boot>, key: u64, worker: Option<&Identity>) {
    let Some(bound) = BOUND.get() else { revoke(); return; };
    if b != Some(&bound.boot) || key != bound.key.get() ||
        worker.copied().map(Worker::Bound) != Some(bound.worker) { revoke(); }
    cancel();
}
fn finish() {
    revoke();
    cancel();
    if let (Some(r), Some(lease)) = (REGISTERED.get(), held()) {
        if !RELEASED.swap(true, Ordering::AcqRel) { r.source.release(&lease); }
    }
}
// Exactly one possible reservation per boot. Even a mismatched or null
// release is terminal: retire the captured lease, never forward arguments.
extern "C" fn release(_boot: Option<&Boot>, _key: u64) { finish(); }
