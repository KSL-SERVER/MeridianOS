//! Explicit deployment preflight, not the single-disk publication path.
//! Only the trusted deployment owner supplies Site; neither disk chooses
//! an expected value, and this object cannot be used for registration.
use super::{Inventory, Links, Watch};
pub use crate::home_layout::{Drive, Fence, Mount, Partition, Scope, Site};
use core::{ffi::c_void, marker::PhantomData, mem::MaybeUninit, ptr};
use meridian_pair_reader::{pair_sample_v1, PairSample, View};
use meridian_installed_root::SIZE;

#[cfg(os_home_pair_system)]
pub mod system;

type Visit = unsafe extern "C" fn(*const View, *mut c_void);
extern "C" {
    fn os_boot_pair_record_v1(info: *const c_void, record: *const [u8; SIZE]) -> bool;
    fn os_disk_installed_pair_visit_v1(links: *const Links, inventory: *const Inventory,
        ordinal: u32, visit: Visit, result: *mut c_void) -> bool;
}

struct Probe {
    expected: Mount,
    peer: Mount,
    result: Option<PairSample>,
}

unsafe extern "C" fn inspect(view: *const View, result: *mut c_void) {
    // SAFETY: a synchronous, one-shot visitor. C borrows the private
    // Probe opaquely and lends each block only until the next read.
    let p = unsafe { &mut *result.cast::<Probe>() };
    let fields = |m: Mount| (m.fs_uuid, m.partition.blocks);
    p.result = unsafe { pair_sample_v1(view, fields(p.expected), fields(p.peer)) };
}

unsafe fn probe(w: &mut Watch<'_>) -> Option<[PairSample; 2]> {
    let mut sample = MaybeUninit::uninit();
    if !unsafe { w.sample(&mut sample) } { return None; }
    // SAFETY: sample matched the entire Site, including every row on
    // both disks. The synchronous driver revalidates those same bytes
    // before and after each visit and consumes no opaque Rust layout.
    let inventory = unsafe { sample.assume_init_ref() };
    let (system, data) = w.original.order(w.site)?;
    let visit = |i: usize, expected, peer| {
        let mut p = Probe { expected, peer, result: None };
        if !unsafe { os_disk_installed_pair_visit_v1(&w.original, inventory, i as u32 + 1,
                                                      inspect, ptr::from_mut(&mut p).cast()) } {
            return None;
        }
        p.result
    };
    let f = &w.site.fence;
    let home = f.home?;
    let a = visit(system, f.root, home)?;
    let b = visit(data, home, f.root)?;
    a.reciprocal_v1(&b).then_some([a, b])
}

/// Bootstrap-local, non-transferable observation. No ordinals, raw
/// handles, permits or filesystem contents are exported to the caller.
pub struct Candidates<'a> {
    watch: Watch<'a>,
    original: [PairSample; 2],
    bsp: PhantomData<*mut ()>,
}

impl<'a> Candidates<'a> {
    /// # Safety
    /// Supply the kernel's immutable, valid boot_info after paging and
    /// queue setup. The trusted owner must first bind Site independently
    /// of discovery, and enforce Watch's exclusive BSP contract throughout.
    pub unsafe fn select(info: *const c_void, site: &'a Site) -> Option<Self> {
        if info.is_null() || !unsafe { os_boot_pair_record_v1(info, &site.record) } { return None; }
        let mut watch = unsafe { Watch::bind(site)? };
        let original = unsafe { probe(&mut watch)? };
        if !unsafe { os_boot_pair_record_v1(info, &site.record) } { return None; }
        Some(Self { watch, original, bsp: PhantomData })
    }

    /// # Safety
    /// Same protected input and exclusive boot owner as select. Any
    /// mismatch is terminal. Even success is not a mount or write lease.
    pub unsafe fn current(&mut self, info: *const c_void) -> bool {
        let w = &mut self.watch;
        if w.lost { return false; }
        // SAFETY: same synchronous BSP contract; the PE reader retains
        // neither pointer. Failed probes have no consumable prefix.
        let ok = !info.is_null() && unsafe {
            os_boot_pair_record_v1(info, &w.site.record) &&
                probe(w).as_ref() == Some(&self.original) &&
                os_boot_pair_record_v1(info, &w.site.record)
        };
        w.lost = !ok;
        ok
    }
}
