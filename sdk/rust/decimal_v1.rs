//! Counted ASCII decimal conversion, independent of the OS runtime.
pub const DECIMAL_ABI_V1: u32 = 1;
pub const DECIMAL_MAX_V1: usize = 64;
pub const DECIMAL_OK_V1: u32 = 0;
pub const DECIMAL_INVALID_V1: u32 = 1;
pub const DECIMAL_SYNTAX_V1: u32 = 2;
pub const DECIMAL_RANGE_V1: u32 = 3;

#[repr(C)]
pub struct DecimalU64V1 {
    pub value: u64,
    pub status: u32,
    pub reserved: u32,
}
#[repr(C)]
pub struct DecimalI64V1 {
    pub value: i64,
    pub status: u32,
    pub reserved: u32,
}

const _: () = {
    assert!(core::mem::size_of::<DecimalU64V1>() == 16);
    assert!(core::mem::size_of::<DecimalI64V1>() == 16);
    assert!(core::mem::offset_of!(DecimalU64V1, status) == 8);
    assert!(core::mem::offset_of!(DecimalI64V1, reserved) == 12);
};

extern "C" {
    /// For a nonnull pointer and length 1..=64, supply a stable readable span.
    pub fn meridian_parse_u64_dec_v1(src: *const u8, length: usize) -> DecimalU64V1;
    /// Same buffer contract as meridian_parse_u64_dec_v1; accepts leading '-'.
    pub fn meridian_parse_i64_dec_v1(src: *const u8, length: usize) -> DecimalI64V1;
}

pub fn parse_u64(bytes: &[u8]) -> Result<u64, u32> {
    // SAFETY: the immutable slice stays live during the synchronous read.
    let out = unsafe { meridian_parse_u64_dec_v1(bytes.as_ptr(), bytes.len()) };
    if out.status == DECIMAL_OK_V1 { Ok(out.value) } else { Err(out.status) }
}

pub fn parse_i64(bytes: &[u8]) -> Result<i64, u32> {
    // SAFETY: the immutable slice stays live during the synchronous read.
    let out = unsafe { meridian_parse_i64_dec_v1(bytes.as_ptr(), bytes.len()) };
    if out.status == DECIMAL_OK_V1 { Ok(out.value) } else { Err(out.status) }
}
