// Permanent-console loan through the actual deployment VFS. The caller
// owns one scrubbed kernel destination until this observation is complete.
use super::*;
use super::super::super::{LOGIN_FILES, Records};

#[repr(C)]
pub struct Files { epoch: Epoch, root: u64, home: u64, ids: [u8;64], records: Records }
const _: () = assert!(size_of::<Files>() == 400 && size_of::<Records>() == 304);

extern "C" {
    fn os_process_boot_login_eligible_v1(epoch: Epoch) -> bool;
}

fn checked(view: &Mounted, seals: &mut [Seal;2], out: &mut Files) -> bool {
    // Reuse the five original pins, seal and protected slot. Never
    // mint new fingerprints, or switch the selected volume on failure.
    let images = IMAGES.0.get();
    let confirmed = unsafe {
        let paired = view.programs(seals,&mut *images).is_some_and(|r| r.all_paired()) &&
                     approved(view,&*images);
        images.write_bytes(0,1);
        paired
    };
    if !confirmed || !view.check_storage(seals) { return false; }
    for home in [false,true] {
        if home && view.item.home.is_none() { break; }
        let mut r = view.request(&mut seals[usize::from(home)],home,LOGIN_FILES);
        r.file = ptr::from_mut(&mut out.records).cast();
        if view.run(&r) != 0 { return false; }
    }
    view.check_storage(seals)
}

/// # Safety
/// Only the protected deployment adapter, holding the original VFS
/// reference and an exclusive aligned private slot scrubbed on failure.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_load_login_v1(epoch: Epoch, out: *mut Files) -> bool {
    if !os_scheduler_service_context_v1() || out.is_null() || !out.is_aligned() ||
        !os_process_boot_login_eligible_v1(epoch) { return false; }
    exclusive(false, |s| {
        let (Some(pins),Some(view)) = (s.registry.pins,&s.mounted) else { return false; };
        if s.registry.source.is_none() || pins.epoch != epoch || epoch.view == 0 ||
           epoch != os_installed_storage_epoch_v1() || !REGISTERED.load(Ordering::Acquire) ||
           RETIRED.load(Ordering::Acquire) { return false; }
        let out = &mut *out;
        if !checked(view,&mut s.seals,out) || epoch != os_installed_storage_epoch_v1() ||
           !REGISTERED.load(Ordering::Acquire) || RETIRED.load(Ordering::Acquire) {
            s.retire();
            return false;
        }
        out.epoch = epoch;
        out.root = view.generation.root;
        out.home = view.generation.home;
        for (d,v) in out.ids.iter_mut().zip(&view.record[192..]) { *d = *v; }
        true
    })
}

// This is NOT the protected record loan. Only two sets of public mount
// identities leave this adapter. Refresh both existing storage workers;
// the login task never acquires either worker's reader or private query.
struct Volumes {
    epoch: Epoch, init: u64, mount: u64, device: u64, root: u64, home: u64, end: u64,
}
impl Volumes {
    fn current(&self, registry: &mut Registry, view: &Mounted) -> bool {
        let _hold = Hold::take();
        let (Some(pins),Some(live)) = (registry.pins,registry.source.and_then(|s| s.live))
            else { return false; };
        let g = &view.generation;
        if !os_installed_storage_committed_v1(self.epoch) || RETIRED.load(Ordering::Acquire) ||
           pins.epoch != self.epoch || g.view != self.epoch.view || g.inventory != self.epoch.inventory ||
           g.root != self.root || g.home != self.home || registry.init_pid != self.init || self.init == 0 {
            return false;
        }
        registry.refresh(&pins,live);
        let valid = |a: &Attached, role, generation| {
            let l = &a.lease;
            a.ready() && a.sequence != 0 && l.role == role && l.generation == generation &&
                l.init.pid == self.init && Some(l.init) == registry.leader
        };
        registry.mount.as_ref().is_some_and(|a| valid(a,MOUNT,self.mount)) &&
            registry.device.as_ref().is_some_and(|a| valid(a,DEVICE,self.device)) &&
            self.end != u64::MAX && unsafe { os_ticks() } < self.end
    }
}

/// # Safety
/// Unguarded permanent console, acquired installed VFS and one exclusive
/// kernel slot. Never called with a user address or a retained ledger borrow.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_installed_login_volumes_v1(
    epoch: Epoch, init: u64, mount: u64, device: u64, root: u64, home: u64,
    end: u64, ids: *mut [[u8;64];2],
) -> bool {
    extern "C" { static os_installed_root_slot_v1: [u8;256]; }
    if !os_scheduler_service_context_v1() || ids.is_null() { return false; }
    let r = Volumes { epoch,init,mount,device,root,home,end };
    exclusive(false, |s| {
        let Some(view) = &s.mounted else { return false; };
        if !r.current(&mut s.registry,view) { return false; }
        let pinned = &os_installed_root_slot_v1;
        if !pinned.iter().zip(&view.record).all(|(a,b)| a == b) { s.retire(); return false; }
        // Dropping the short hold may have scheduled another task.
        if os_ticks() >= end { return false; }
        // No guard across the actual observation. The storage transcript
        // and sequence numbers still belong to mountd/deviced.
        let Some((sample,_)) = view.sample(&mut s.seals,1) else { s.retire(); return false; };
        if !r.current(&mut s.registry,view) { return false; }
        let [a,b] = sample.anchors;
        let output = &mut *ids;
        output[0].copy_from_slice(&pinned[192..]);
        for (dst, id) in output[1].chunks_exact_mut(16).zip([a.partuuid,a.fs_uuid,b.partuuid,b.fs_uuid]) {
            dst.copy_from_slice(&id);
        }
        true
    })
}
