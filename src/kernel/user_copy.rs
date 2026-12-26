// Internal C ABI: inline data only, never a caller-provided kernel pointer
// or a user virtual address treated as a kernel pointer.
pub const COPY_BYTES: usize = 256;

#[repr(C)]
pub struct Buffer { pub data: [u8; COPY_BYTES] }

#[repr(C)]
pub struct Read {
    pub status: u32,
    pub bytes: u32,
    pub buffer: Buffer,
}

// Sealed native placement is deliberately not os_user_space_info_v1:
// it never carries a page-table address or a claim to resume execution.
#[cfg(os_native_context)]
#[repr(C)]
#[derive(Default)]
pub struct Placement { pub entry: u64, pub top: u64, pub pages: u32, pub reserved: u32 }
#[cfg(os_native_context)]
const _: () = assert!(core::mem::size_of::<Placement>() == 24);
