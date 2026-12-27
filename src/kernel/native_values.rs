// Shared value layouts for the kernel codec and process ledger.
// Keep in lockstep with include/os/native_abi.h and the SDK.
#[path = "../../sdk/rust/native_v1.rs"]
pub mod wire;
use core::mem::size_of;
use wire::Handles;

// Check either a complete fixed-size label or one little-endian word.
// A word cannot validate a neighboring word or attest to its source.
#[cfg(os_installed_hostname)]
pub(crate) fn hostname_bytes(bytes: &[u8], first: bool, last: bool) -> bool {
    if first && bytes.first().is_none_or(|&c| c == 0 || c == b'-') { return false; }
    let mut padding = false;
    let mut previous = 0;
    for &c in bytes {
        if c == 0 {
            if previous == b'-' { return false; }
            padding = true;
        } else if padding || !(c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-') {
            return false;
        }
        previous = c;
    }
    !last || padding
}

#[repr(C)]
#[derive(Default)]
pub struct Plan {
    pub status: u32, pub operation: u32,
    pub subject: u64, pub deadline: u64, pub address: u64,
    pub bytes: u32, pub direction: u32, pub inherit: u64,
}

#[repr(C)]
pub struct Binding {
    pub pid: u64, pub tick_hz: u32, pub reserved: u32, pub handles: Handles,
}

#[repr(C)]
#[derive(Default)]
pub struct Prepared { pub status: u32, pub bytes: u32, pub argc: u32, pub envc: u32 }

const _: () = assert!(size_of::<Plan>() == 48 && size_of::<Binding>() == 56 &&
                     size_of::<Prepared>() == 16);
