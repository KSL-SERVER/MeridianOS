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
