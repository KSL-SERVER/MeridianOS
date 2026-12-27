#![no_std]

// Deployment-only. Link two reviewed, independent Rust sources or
// decline without opening a disk. No enrollment or stand-in ships here.
#[cfg(any(not(os_installed_pair_review), os_installed_selection, os_installed_system,
          os_installed_init, os_installed_authority, os_installed_command, os_installed_broker,
          os_home_provider, os_home_callbacks, os_installed_output, os_installed_login_files,
          os_ext4_ordered, os_installed_command_ipc, os_native_gate, os_service_tasks))]
compile_error!("paired review requires the isolated read-only deployment entry");

use core::{ffi::{c_char, c_void}, sync::atomic::{AtomicBool, Ordering}};

static ATTEMPTED: AtomicBool = AtomicBool::new(false);

#[cfg(os_pair_sources)]
unsafe fn review(info: *const c_void) -> *const c_char {
    use meridian_provider::home_pair_watch::entry::{Site, system::{Authority, owner::Bootstrap}};

    // Keep large protected records out of the early boot stack. The
    // external source retains its own state, not a copy per nested call.
    fn small<A: Authority>(_: &A) {
        const { assert!(size_of::<A>() <= 64 && size_of::<A::Lock>() <= 64 &&
                        align_of::<A>() <= 16 && align_of::<A::Lock>() <= 16); }
    }

    extern "C" {
        fn os_disk_pair_prepare_v1() -> bool;
    }

    // Negotiation is NOT enrollment. The two trusted sources independently
    // bind pre-approved physical devices to this boot's protected queue
    // lifetimes. Neither receives any candidate bytes or comparison values.
    if !unsafe { os_disk_pair_prepare_v1() } { return c"pair controllers unavailable".as_ptr(); }
    let Some(site): Option<&'static Site> = meridian_pair_enrollment::site_v1() else {
        return c"pair enrollment unavailable".as_ptr();
    };
    let Some(owner) = meridian_pair_custody::take_v1() else {
        return c"pair custody unavailable".as_ptr();
    };
    small(&owner);
    // SAFETY: original resident info, immutable Site, no callback outside
    // this BSP invocation. The external Authority must uphold physical
    // separation, expiry and actual exclusion through final guard drop.
    let Some(slot) = (unsafe { Bootstrap::reserve(info, site, owner) }) else {
        return c"pair reservation rejected".as_ptr();
    };
    let ok = slot.publish().is_some_and(|mut view| {
        let current = view.current();
        view.retire();
        current
    });
    slot.revoke();
    if ok { core::ptr::null() } else { c"pair verification rejected".as_ptr() }
}

/// # Safety
/// Only the resident installed entry, with the validated immutable
/// boot_info after scheduler and IOMMU setup. One interruptible BSP
/// thread. NULL means a *retired* observation, never a live capability.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_boot_pair_review_v1(info: *const c_void) -> *const c_char {
    if ATTEMPTED.swap(true, Ordering::AcqRel) || info.is_null() || !info.cast::<u64>().is_aligned() {
        return c"pair review refused".as_ptr();
    }
    #[cfg(os_pair_sources)]
    return unsafe { review(info) };
    #[cfg(not(os_pair_sources))]
    c"independent pair sources unavailable".as_ptr()
}
