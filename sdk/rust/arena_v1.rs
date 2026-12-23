//! Raw x86-64 SysV FFI for the optional caller-buffer arena, ABI v1.
//! See include/meridian/arena.h and share/meridian/ARENA.md.
//! Uses core only; there is no safe reference or global allocator wrapper.

use core::ffi::c_void;

pub const ARENA_ABI_V1: u32 = 1;
pub const ARENA_CAPACITY_V1: usize = 65536;
pub const ARENA_ALIGNMENT_V1: usize = 4096;
pub const ARENA_OK_V1: u32 = 0;
pub const ARENA_INVALID_V1: u32 = 1;
pub const ARENA_FULL_V1: u32 = 2;

#[repr(C)]
pub struct ArenaV1 {
    pub base: *mut u8,
    pub capacity: usize,
    pub used: usize,
}

#[repr(C)]
pub struct ArenaResultV1 {
    pub address: *mut c_void,
    pub status: u32,
    pub reserved: u32,
}

extern "C" {
    /// The caller supplies distinct live writable state and backing storage.
    /// State may be uninitialized for init. No overlapping live borrows or
    /// shared accesses. Success invalidates any former allocations.
    pub fn meridian_arena_init_v1(arena: *mut ArenaV1, storage: *mut c_void, capacity: usize) -> u32;
    /// Exclusive initialized state and live backing required; returns a raw
    /// subspan with the requested alignment or a null pointer on failure.
    pub fn meridian_arena_alloc_v1(arena: *mut ArenaV1, bytes: usize, alignment: usize) -> ArenaResultV1;
    /// End every borrowed allocation before rewinding. This does not wipe or
    /// drop values, and the caller still owns the backing storage.
    pub fn meridian_arena_reset_v1(arena: *mut ArenaV1) -> u32;
}
