// Write explicit start_data.h blocks. No allocation, process or host environment.
pub const START_PACK_ABI_V1: u32 = 1;
pub const START_PACK_OK_V1: u32 = 0;
pub const START_PACK_INVALID_V1: u32 = 1;
pub const START_PACK_MALFORMED_V1: u32 = 2;
pub const START_PACK_SHORT_V1: u32 = 3;

// Keep the fields private even when this file is included into a caller's module.
mod field {
    use core::marker::PhantomData;

    /// One argument or complete NAME=value, with no terminator.
    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct StartFieldV1<'a> {
        data: *const u8,
        length: usize,
        borrow: PhantomData<&'a [u8]>,
    }

    impl<'a> StartFieldV1<'a> {
        pub fn new(bytes: &'a [u8]) -> Self {
            Self { data: bytes.as_ptr(), length: bytes.len(), borrow: PhantomData }
        }
    }

    const _: () = assert!(core::mem::size_of::<StartFieldV1<'_>>() == 16);
    const _: () = assert!(core::mem::offset_of!(StartFieldV1<'_>, length) == 8);
}
pub use self::field::StartFieldV1;

#[repr(C)]
pub struct StartPackResultV1 {
    pub status: u32,
    pub size: u32,
}
const _: () = assert!(core::mem::size_of::<StartPackResultV1>() == 8);
const _: () = assert!(core::mem::offset_of!(StartPackResultV1, size) == 4);

extern "C" {
    /// # Safety
    /// Provide stable readable arrays and fields, disjoint from writable dst.
    /// Null pointers are allowed only for zero capacity, count or length.
    pub fn meridian_start_pack_v1(
        dst: *mut u8, capacity: usize,
        args: *const StartFieldV1<'_>, argc: usize,
        vars: *const StartFieldV1<'_>, envc: usize,
    ) -> StartPackResultV1;
}

/// Build a block in dst. Names must be strictly ordered. On error dst is
/// unchanged; SHORT reports the required byte count, other errors report 0.
pub fn pack<'a>(
    dst: &'a mut [u8],
    args: &[StartFieldV1<'_>],
    vars: &[StartFieldV1<'_>],
) -> Result<&'a [u8], StartPackResultV1> {
    // SAFETY: the fields borrow their bytes for the call. The output slice
    // is exclusive and C neither retains pointers nor writes on error.
    let result = unsafe {
        meridian_start_pack_v1(
            dst.as_mut_ptr(), dst.len(), args.as_ptr(), args.len(), vars.as_ptr(), vars.len(),
        )
    };
    if result.status != START_PACK_OK_V1 {
        return Err(result);
    }
    dst.get(..result.size as usize).ok_or(StartPackResultV1 {
        status: START_PACK_INVALID_V1,
        size: 0,
    })
}
