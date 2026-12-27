// A detached, non-sensitive observation for one already authorized shell.
// No login, storage or PTY authority derives from these bytes.
use crate::native_values::{hostname_bytes, wire::HOSTNAME_BYTES};
use core::mem::{offset_of, size_of};

#[repr(C)]
struct Defaults {
    view: u64, locale: u32, reserved: u32, hostname: [u8; HOSTNAME_BYTES],
}
const _: () = assert!(size_of::<Defaults>() == 80 && offset_of!(Defaults, hostname) == 16);
extern "C" { fn os_boot_defaults_v1() -> Defaults; }

pub(super) struct Name {
    session: u64, view: u64, bytes: [u8; HOSTNAME_BYTES],
}
impl Name {
    pub(super) const EMPTY: Self = Self { session: 0, view: 0, bytes: [0; HOSTNAME_BYTES] };

    // Console only, outside both the program loan and process guard.
    // The getter checks the mounted view. The ordinary handoff must
    // still confirm the original binding before making this visible.
    pub(super) fn capture(session: u64, view: u64) -> Self {
        let d = unsafe { os_boot_defaults_v1() };
        if session == 0 || view == 0 || d.view != view || d.reserved != 0 ||
            !(1..=3).contains(&d.locale) || !hostname_bytes(&d.hostname, true, true) {
            return Self::EMPTY;
        }
        Self { session, view, bytes: d.hostname }
    }

    // The caller rechecks the live leader and original view on *each*
    // request. No caller-supplied session ID, view number or pointer.
    pub(super) fn word(&self, session: u64, view: u64, index: u64) -> Option<u64> {
        if session == 0 || self.session != session || self.view != view ||
            index >= (HOSTNAME_BYTES / 8) as u64 { return None; }
        let chunk = self.bytes.chunks_exact(8).nth(index as usize)?;
        Some(u64::from_le_bytes(chunk.try_into().ok()?))
    }
}
