//! Private, short-lived verification of the MRDSYS v1 projection.
//! Not a mount, an execution ticket or a write lease.
use super::{Candidates, Site, View, PairSample, SIZE, os_boot_pair_record_v1,
            os_disk_installed_pair_visit_v1};
use core::{ffi::c_void, mem::MaybeUninit, ptr};
use meridian_pair_reader::Inspection;
pub use meridian_pair_reader::{File, FILE_LIMIT};
#[cfg(os_home_pair_account)]
pub use meridian_pair_reader::{AccountPin, Anchor};
#[cfg(os_home_pair_reopen)]
pub use meridian_pair_reader::SavedPin;
const _: () = assert!(Inspection::SYSTEM_FIRST == cfg!(os_home_pair_reopen));

#[cfg(os_home_pair_owner)]
pub mod owner;
#[cfg(os_home_pair_admission)]
pub mod admission;

// Allow one pass over all eight files and one explicit recheck after
// opening. Never turn this boot-time guard into a long-lived mount.
pub const STEPS: usize = meridian_installed_root::system_manifest::FILE_COUNT + 1;

/// A one-shot independent deployment approval. Consumed even on error.
///
/// # Safety
/// Only the trusted device owner can implement this. Pre-authorize the
/// exact Site independently of discovery. Both try-locks must exclude
/// aliases, replacement, and all writers; return a unique guard or
/// acquire nothing. Guards hold physical exclusion even on revocation
/// until dropped. Drop of Self permanently consumes this approval.
/// approved() samples protected state (including expiration and loss
/// of a held lock); denial is terminal. All methods are BSP-local,
/// nonblocking, non-reentrant, and cannot enter storage or userspace.
pub unsafe trait Authority {
    type Lock;
    fn approved(&self) -> Option<&Site>;
    fn lock_system(&self) -> Option<Self::Lock>;
    fn lock_home(&self) -> Option<Self::Lock>;
}

// Compare typed fields, not padding. Avoid the hosted memcmp import
// generated for derived equality on the larger structures. Exhaustive
// destructuring makes new approval fields a compile-time review point.
fn matches(expected: &Site, actual: Option<&Site>) -> bool {
    use super::{Drive, Fence, Mount, Partition};

    fn drive(a: Drive, b: Drive) -> bool {
        let Drive { route, identity, io_generation, epoch, disk, sectors, sector_bytes,
                    read_only, durable_flush } = a;
        (route, identity, io_generation, epoch) == (b.route, b.identity, b.io_generation, b.epoch) &&
            disk == b.disk && sectors == b.sectors && sector_bytes == b.sector_bytes &&
            read_only == b.read_only && durable_flush == b.durable_flush
    }
    fn part(a: Partition, b: Partition) -> bool {
        let Partition { id, slot, first, blocks } = a;
        id == b.id && slot == b.slot && first == b.first && blocks == b.blocks
    }
    fn mount(a: Mount, b: Mount) -> bool {
        let Mount { partition, fs_uuid, mount } = a;
        part(partition, b.partition) && fs_uuid == b.fs_uuid && mount == b.mount
    }

    // Never accept the very same object as both inputs. Distinct
    // addresses alone are not evidence of independent approval.
    if actual.is_some_and(|s| ptr::eq(expected, s)) { return false; }
    let Some(Site { record, fence: f, #[cfg(os_home_pair_account)] account }) = actual
        else { return false; };
    #[cfg(os_home_pair_account)]
    if !expected.account.matches(account) { return false; }
    let Fence { approval, view, inventory, root, home, esp, system, data, lease, scope } = expected.fence;
    (approval, view, inventory, lease, scope) == (f.approval, f.view, f.inventory, f.lease, f.scope) &&
        mount(root, f.root) && home.zip(f.home).is_some_and(|(a,b)| mount(a,b)) &&
        match (esp, f.esp) {
            (None, None) => true,
            (Some(a), Some(b)) => part(a, b),
            _ => false,
        } && drive(system, f.system) && drive(data, f.data) &&
        record.iter().zip(&expected.record).all(|(a, b)| a == b)
}

// Fields drop in declaration order; release HOME, SYSTEM, then approval.
// During partial acquisition locals unwind in reverse acquisition order.
struct Held<'a, A: Authority> {
    _home: A::Lock,
    _system: A::Lock,
    owner: A,
    site: &'a Site,
}

extern "C" {
    fn os_disk_installed_pair_step_v1(held: unsafe extern "C" fn(*const c_void) -> bool,
        owner: *const c_void, step: unsafe extern "C" fn(*mut c_void) -> bool,
        context: *mut c_void) -> bool;
}

impl<'a, A: Authority> Held<'a, A> {
    fn take(site: &'a Site, owner: A) -> Option<Self> {
        // Refuse an impossible binding before asking for either lock.
        // The live transport must still verify both queues in Links::order.
        if !site.valid() || site.fence.system.io_generation == site.fence.data.io_generation ||
            !matches(site, owner.approved()) { return None; }
        let system = owner.lock_system()?;
        if !matches(site, owner.approved()) { return None; }
        let home = owner.lock_home()?;
        if !matches(site, owner.approved()) { return None; }
        Some(Self { _home: home, _system: system, site, owner })
    }

    fn step<F: FnMut() -> bool>(&self, mut work: F) -> bool {
        unsafe extern "C" fn held<A: Authority>(owner: *const c_void) -> bool {
            let h = unsafe { &*owner.cast::<Held<'_, A>>() };
            matches(h.site, h.owner.approved())
        }
        unsafe extern "C" fn run<F: FnMut() -> bool>(context: *mut c_void) -> bool {
            unsafe { (&mut *context.cast::<F>())() }
        }
        // SAFETY: synchronous, non-reentrant, one call at most. C checks
        // the disjoint immutable owner around every GPT and volume read,
        // including all reads in the original preflight. No pointers escape.
        unsafe { os_disk_installed_pair_step_v1(held::<A>, ptr::from_ref(self).cast(),
                                                 run::<F>, ptr::from_mut(&mut work).cast()) }
    }
}

struct Loan<'a> {
    record: &'a [u8; SIZE],
    pair: &'a [PairSample; 2],
    inspection: &'a mut Inspection,
    home: bool,
    file: Option<File>,
    ok: bool,
}

unsafe extern "C" fn inspect(view: *const View, context: *mut c_void) {
    // SAFETY: synchronous one-shot installed visitor; no loan is retained.
    let loan = unsafe { &mut *context.cast::<Loan<'_>>() };
    loan.ok = unsafe { loan.inspection.visit(view, loan.record, loan.pair, loan.home, loan.file) };
}

struct Active<'a, A: Authority> {
    info: *const c_void,
    candidates: Candidates<'a>,
    // Clear the private workspace before releasing devices.
    inspection: Inspection,
    held: Held<'a, A>,
    remaining: usize,
}

impl<A: Authority> Active<'_, A> {
    // Outside the nested driver callbacks, with BOTH locks still held.
    // Never derive a new approval or adopt a new order from a fresh poll.
    #[cfg(os_home_pair_owner)]
    fn pinned(&self) -> bool {
        let w = &self.candidates.watch;
        let live = || matches(w.site, self.held.owner.approved());
        // SAFETY: the same exclusive BSP access as Candidates::select.
        // The transport observer only samples controller bindings.
        live() && unsafe { super::Links::read() }.as_ref() == Some(&w.original) && live()
    }

    fn review(&mut self, file: Option<File>, out: Option<&mut [u8; FILE_LIMIT]>) -> Option<usize> {
        #[cfg(os_home_pair_owner)]
        if !self.pinned() { return None; }
        let Self { info, candidates, inspection, held, .. } = self;
        let ok = held.step(|| {
            let w = &mut candidates.watch;
            let site = w.site;
            if !unsafe { os_boot_pair_record_v1(*info, &site.record) } { return false; }
            let mut inventory = MaybeUninit::uninit();
            if !unsafe { w.sample(&mut inventory) } { return false; }
            let Some((system, data)) = w.original.order(site) else { return false; };
            #[cfg(not(os_home_pair_reopen))]
            let visits = [(data, true, None), (system, false, file)];
            #[cfg(os_home_pair_reopen)]
            let visits = [(system, false, file), (data, true, None)];
            for (i, home, request) in visits {
                let mut loan = Loan { record: &site.record, pair: &candidates.original,
                                      inspection, home, file: request, ok: false };
                // SAFETY: the original order and inventory have been checked.
                // C confirms both again around this synchronous partition loan.
                if !unsafe { os_disk_installed_pair_visit_v1(&w.original, inventory.as_ptr(),
                    i as u32 + 1, inspect, ptr::from_mut(&mut loan).cast()) } || !loan.ok {
                    return false;
                }
            }
            unsafe { candidates.current(*info) }
        });
        if !ok { return None; }
        // Only after the driver's final approval and outside the callback.
        #[cfg(os_home_pair_owner)]
        if !self.pinned() { return None; }
        unsafe { self.inspection.finish(out) }
    }
}

/// A revocable BSP-local observation. No borrowed page or ordinal escapes.
pub struct SystemView<'a, A: Authority> { active: Option<Active<'a, A>> }

impl<'a, A: Authority> SystemView<'a, A> {
    /// # Safety
    /// The protected boot_info must stay live and immutable. Supply an
    /// independently fixed Site and owner. Remain on one interruptible
    /// BSP thread, serialized and non-reentrant, as for Candidates::select.
    #[cfg(not(os_home_pair_owner))]
    pub unsafe fn open(info: *const c_void, site: &'a Site, owner: A) -> Option<Self> {
        unsafe { Self::start(info, site, owner) }
    }

    // In the single-publication profile only the bootstrap slot can open.
    // Keep the pinned read set and activation temporaries out of the
    // entry frame on targets without a hosted stack-probe runtime.
    #[cfg_attr(os_home_pair_reopen, inline(never))]
    unsafe fn start(info: *const c_void, site: &'a Site, owner: A) -> Option<Self> {
        let held = Held::take(site, owner)?;
        let inspection = unsafe { Inspection::reserve(#[cfg(os_home_pair_account)] site.account)? };
        let mut found = None;
        if !held.step(|| {
            found = unsafe { Candidates::select(info, site) };
            found.is_some()
        }) { return None; }
        let mut active = Active { info, candidates: found?, inspection, held, remaining: STEPS };
        active.review(None, None)?;
        Some(Self { active: Some(active) })
    }

    fn run(&mut self, file: Option<File>, out: Option<&mut [u8; FILE_LIMIT]>) -> Option<usize> {
        let active = self.active.as_mut()?;
        let result = active.review(file, out);
        active.remaining -= 1;
        if result.is_none() || active.remaining == 0 { self.retire(); }
        result
    }

    /// Explicit recheck. Consumes one of STEPS, as does read().
    pub fn current(&mut self) -> bool { self.run(None, None).is_some() }

    /// Confirm only the original, independently pinned locked revision.
    /// No catalogue bytes, HOME identifiers or login capability leave here.
    /// Like current(), this is a point-in-time observation, not a lease.
    #[cfg(os_home_pair_account)]
    pub fn check_locked(&mut self, revision: u64) -> bool {
        if self.active.as_ref().is_none_or(|a| a.held.site.account.revision != revision) {
            self.retire();
            return false;
        }
        self.current()
    }

    /// Only the pinned latest transaction, not a filename or digest
    /// supplied by a caller. No file contents or access rights escape.
    #[cfg(os_home_pair_reopen)]
    pub fn check_saved(&mut self, revision: u64, sequence: u32) -> bool {
        if self.active.as_ref().is_none_or(|a| a.held.site.account.saved.sequence != sequence) {
            self.retire();
            return false;
        }
        self.check_locked(revision)
    }

    /// Private copy only, never execution authority. Zero tail on success,
    /// zero entire output on loss, rejection or exhaustion.
    pub fn read(&mut self, file: File, out: &mut [u8; FILE_LIMIT]) -> Option<usize> {
        out.fill(0);
        self.run(Some(file), Some(out))
    }

    /// Terminal, including after device loss. Never rediscover or repin.
    pub fn retire(&mut self) { self.active = None; }
}
