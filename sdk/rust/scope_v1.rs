//! Raw x86-64 SysV FFI for the optional Meridian scope SDK, ABI v1.
//! See include/meridian/scope.h and share/meridian/SCOPE.md.
//! This module uses only core and is suitable for a no_std caller.

use core::ffi::c_void;

pub const SCOPE_ABI_V1: u32 = 1;
pub const SCOPE_CAPACITY_V1: usize = 8;
pub const SCOPE_NO_STEP_V1: u32 = u32::MAX;
pub const SCOPE_OK_V1: u32 = 0;
pub const SCOPE_INVALID_V1: u32 = 1;
pub const SCOPE_LIMIT_V1: u32 = 2;
pub const SCOPE_INIT_FAILED_V1: u32 = 3;
pub const SCOPE_WORK_FAILED_V1: u32 = 4;
pub const SCOPE_CLEANUP_FAILED_V1: u32 = 5;

/// Nullable C function pointer. A plan requires a non-null callback in each
/// action position. A callback must not unwind or otherwise exit nonlocally.
pub type ScopeActionV1 = Option<unsafe extern "C" fn(context: *mut c_void) -> i32>;

#[repr(C)]
pub struct ScopeStepV1 {
    pub init: ScopeActionV1,
    pub cleanup: ScopeActionV1,
    pub context: *mut c_void,
}

#[repr(C)]
pub struct ScopeResultV1 {
    pub status: u32,
    pub initialized: u32,
    pub init_step: u32,
    pub cleanup_step: u32,
    pub action_code: i32,
    pub cleanup_code: i32,
}

extern "C" {
    /// Run a synchronous bounded plan; use the bundled C++ archive to link.
    ///
    /// # Safety
    ///
    /// Supply a readable, properly aligned plan of count initialized entries
    /// (null only for an empty plan), and make each context valid for every
    /// callback that uses it. Keep storage alive through the call and uphold
    /// Rust's aliasing rules when a callback dereferences an opaque context.
    /// All invoked callbacks must return normally; no panic, foreign exception,
    /// or nonlocal jump may cross this ABI. No lifetimes are enforced here.
    pub fn meridian_scope_run_v1(
        steps: *const ScopeStepV1,
        count: usize,
        work: ScopeActionV1,
        work_context: *mut c_void,
    ) -> ScopeResultV1;
}
