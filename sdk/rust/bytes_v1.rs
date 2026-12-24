// FFI declarations for the freestanding SDK's versioned byte functions.
// See include/meridian/{abi,bytes}.h for the contract. These are unsafe
// operations on caller-owned spans, not checked slices or syscall bindings.
use core::ffi::{c_char, c_int, c_void};

pub const BYTES_ABI_V1: u32 = 1;

extern "C" {
    pub fn meridian_memcpy_v1(dst: *mut c_void, src: *const c_void, count: usize) -> *mut c_void;
    pub fn meridian_memset_v1(dst: *mut c_void, value: c_int, count: usize) -> *mut c_void;
    pub fn meridian_memcmp_v1(lhs: *const c_void, rhs: *const c_void, count: usize) -> c_int;
    pub fn meridian_strnlen_v1(s: *const c_char, limit: usize) -> usize;
}

// Additive byte-library extension. Pair this file with its own archive.
pub const BYTES_TEXT_ABI_V1: u32 = 1;
pub const STRCOPY_OK_V1: u32 = 0;
pub const STRCOPY_INVALID_V1: u32 = 1;
pub const STRCOPY_UNTERMINATED_V1: u32 = 2;
pub const STRCOPY_SHORT_V1: u32 = 3;

#[repr(C)]
pub struct StrcopyResultV1 {
    /// Bytes before NUL for OK or SHORT; zero otherwise.
    pub length: usize,
    pub status: u32,
    pub reserved: u32,
}

extern "C" {
    /// # Safety
    /// Provide readable source and writable destination spans of count
    /// bytes. Overlap is allowed; use raw pointers, not aliased references.
    /// At zero length either pointer may be null. Returns dst.
    pub fn meridian_memmove_v1(dst: *mut c_void, src: *const c_void, count: usize) -> *mut c_void;

    /// # Safety
    /// Keep src readable through its first NUL or limit. Supply writable
    /// storage for the complete copy if it fits. The raw spans may overlap.
    /// Use null with zero capacity to measure. Failure never modifies dst.
    pub fn meridian_strcopy_v1(
        dst: *mut c_char,
        capacity: usize,
        src: *const c_char,
        limit: usize,
    ) -> StrcopyResultV1;
}
