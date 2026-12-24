// Read-only SDK data, not a process ABI. Pair with meridian/start_data.h.
pub const START_DATA_ABI_V1: u32 = 1;
pub const START_BYTES_V1: usize = 4096;
pub const START_ARGS_V1: usize = 64;
pub const START_VARS_V1: usize = 64;
pub const START_NAME_V1: usize = 64;

pub const START_OK_V1: u32 = 0;
pub const START_INVALID_V1: u32 = 1;
pub const START_MALFORMED_V1: u32 = 2;
pub const START_VERSION_V1: u32 = 3;
pub const START_MISSING_V1: u32 = 4;

#[repr(C)]
pub struct StartResultV1 {
    pub status: u32,
    pub argc: u16,
    pub envc: u16,
    pub offset: u32,
    pub length: u32,
}
const _: () = assert!(core::mem::size_of::<StartResultV1>() == 16);
const _: () = assert!(core::mem::offset_of!(StartResultV1, argc) == 4);
const _: () = assert!(core::mem::offset_of!(StartResultV1, offset) == 8);

extern "C" {
    /// # Safety
    /// Provide a readable, stable block. Index zero is the first argument.
    pub fn meridian_start_arg_v1(data: *const u8, size: usize, index: usize) -> StartResultV1;

    /// # Safety
    /// Both spans must be readable and stable. The name excludes '='.
    pub fn meridian_start_env_v1(
        data: *const u8,
        size: usize,
        name: *const u8,
        name_length: usize,
    ) -> StartResultV1;
}

fn value(data: &[u8], result: StartResultV1) -> Result<&[u8], u32> {
    if result.status != START_OK_V1 {
        return Err(result.status);
    }
    data.get(result.offset as usize..)
        .and_then(|tail| tail.get(..result.length as usize))
        .ok_or(START_INVALID_V1)
}

/// Return the selected argument, even if it is empty. No implied program name.
pub fn argument(data: &[u8], index: usize) -> Result<&[u8], u32> {
    // SAFETY: the immutable slice stays live through this synchronous call.
    let result = unsafe { meridian_start_arg_v1(data.as_ptr(), data.len(), index) };
    value(data, result)
}

/// Borrow a value from data, never from the query name or the host.
pub fn environment<'a>(data: &'a [u8], name: &[u8]) -> Result<&'a [u8], u32> {
    // SAFETY: both immutable slices span the full lengths passed to C.
    let result = unsafe {
        meridian_start_env_v1(data.as_ptr(), data.len(), name.as_ptr(), name.len())
    };
    value(data, result)
}
