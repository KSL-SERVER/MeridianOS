//! Bind *only* driver-issued queue lifetimes to two predeclared plans.
//! No disk discovery, physical ownership or authorization is supplied here.
use super::{matches, Site};
use super::super::Drive;
use core::{ffi::c_void, marker::PhantomData, mem::MaybeUninit, ptr};

pub mod controller;

#[repr(C)]
struct Route { route: u64, sectors: u32, epoch: u32 }
#[repr(C)]
struct Stamp { identity: u64, generation: u64 }
#[repr(C)]
struct Routes { system: Route, home: Route }
#[repr(C)]
struct Stamps { system: Stamp, home: Stamp }
const _: () = assert!(size_of::<Routes>() == 32 && size_of::<Stamps>() == 32);

extern "C" {
    fn os_disk_pair_admit_v1(routes: *const Routes, enrollment: *const c_void,
                             custody: *const c_void) -> bool;
    fn os_disk_pair_issue_v1(source: *const c_void, out: *mut Stamps) -> bool;
    fn os_disk_pair_confirm_v1(bound: *const Stamps) -> bool;
    fn os_disk_pair_retire_v1() -> bool;
}

/// Each trusted source owns its own immutable, resident object. Its Site
/// must already fix every field except identity and io_generation (zero).
/// The address distinguishes the two claims; it is NOT a credential.
pub struct Plan(Site);

impl Plan {
    pub const fn new(site: Site) -> Self { Self(site) }

    fn key(&'static self) -> *const c_void { ptr::from_ref(self).cast() }

    /// Claim exactly once from the original source, before either lock.
    /// Retain this result in that source's own protected state. Never call
    /// this method from Authority::approved or a storage callback.
    ///
    /// # Safety
    /// Same exclusive BSP context as begin. Only the trusted source
    /// that supplied this plan may call, during site_v1 or take_v1.
    pub unsafe fn bind(&'static self) -> Option<Site> {
        let mut pair = MaybeUninit::uninit();
        // SAFETY: output is initialized on success only, and never retained.
        if !unsafe { os_disk_pair_issue_v1(self.key(), pair.as_mut_ptr()) } { return None; }
        let Stamps { system, home } = unsafe { pair.assume_init() };
        let mut fence = self.0.fence;
        fence.system.identity = system.identity;
        fence.system.io_generation = system.generation;
        fence.data.identity = home.identity;
        fence.data.io_generation = home.generation;
        let site = Site { record: self.0.record, fence,
                          #[cfg(os_home_pair_account)] account: self.0.account };
        site.valid().then_some(site)
    }
}

/// Single-use, BSP-local transport bracket. Drop after both physical
/// locks and the owner. Even on early return the driver cannot reissue.
pub struct Admission { plan: &'static Plan, bsp: PhantomData<*mut ()> }

impl Admission {
    /// # Safety
    /// Same serialized, interruptible BSP thread through drop. Before any
    /// disk setup, supply independently approved, distinct, immutable
    /// plans. Only the controller owner may promise physical exclusion;
    /// both it and the deployment source must still approve separately.
    pub unsafe fn begin(first: &'static Plan, second: &'static Plan) -> Option<Self> {
        if ptr::eq(first, second) || !first.0.unbound() || !second.0.unbound() ||
            !matches(&first.0, Some(&second.0)) { return None; }
        let route = |d: Drive| Route {
            route: d.route, sectors: d.sectors, epoch: d.epoch,
        };
        let routes = Routes { system: route(first.0.fence.system), home: route(first.0.fence.data) };
        // SAFETY: only the opaque addresses of static plans outlive the
        // call. No pointer to the other source is exposed to either one.
        unsafe { os_disk_pair_admit_v1(&routes, first.key(), second.key()) }
            .then(|| Self { plan: first, bsp: PhantomData })
    }

    /// Prevent late changes to either the deployment or the issued stamps.
    /// Bootstrap still checks the independent owner's entire Site.
    pub fn confirm(&self, site: &Site) -> bool {
        let mut fence = site.fence;
        let take = |d: &mut Drive| {
            let stamp = Stamp { identity: d.identity, generation: d.io_generation };
            d.identity = 0;
            d.io_generation = 0;
            stamp
        };
        let stamps = Stamps { system: take(&mut fence.system), home: take(&mut fence.data) };
        let fixed = Site { record: site.record, fence,
                           #[cfg(os_home_pair_account)] account: site.account };
        // SAFETY: only this call borrows the two stamps. The transport
        // requires both sources to have claimed the original activation.
        if !matches(&self.plan.0, Some(&fixed)) {
            unsafe { os_disk_pair_retire_v1(); }
            return false;
        }
        unsafe { os_disk_pair_confirm_v1(&stamps) }
    }

    /// Check for late withdrawal without sampling devices after unlocking.
    /// The idempotent Drop path handles all other exits.
    pub fn finish(self) -> bool {
        unsafe { os_disk_pair_retire_v1() }
    }
}

impl Drop for Admission {
    fn drop(&mut self) {
        // SAFETY: begin reserves the unique BSP-local bracket.
        unsafe { os_disk_pair_retire_v1(); }
    }
}
