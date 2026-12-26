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
