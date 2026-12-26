// Shared value layouts for the kernel codec and process ledger.
// Keep in lockstep with include/os/native_abi.h and the SDK.
#[path = "../../sdk/rust/native_v1.rs"]
pub mod wire;
use core::mem::size_of;
use wire::Handles;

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
