//! Borrowed byte arena for the matching meridian_arena_v1 archive.
//! This module needs only core and the adjacent raw binding.
use core::{cell::UnsafeCell, marker::PhantomData, mem::MaybeUninit, slice};

#[path = "arena_v1.rs"]
mod ffi;
pub use self::ffi::{
    ARENA_ABI_V1, ARENA_ALIGNMENT_V1, ARENA_CAPACITY_V1, ARENA_FULL_V1, ARENA_INVALID_V1, ARENA_OK_V1,
};

const _: () = assert!(ARENA_ABI_V1 == 1);

/// A single-threaded cursor over initialized, exclusively borrowed bytes.
/// The raw cursor contains a non-Send pointer; UnsafeCell also excludes Sync.
/// No data is cleared on reset or drop. This is not a global allocator.
pub struct Arena<'buf> {
    state: UnsafeCell<ffi::ArenaV1>,
    backing: PhantomData<&'buf mut [u8]>,
}

impl<'buf> Arena<'buf> {
    /// Borrow 1..=65536 bytes without clearing or taking ownership of them.
    pub fn new(storage: &'buf mut [u8]) -> Result<Self, u32> {
        let mut state = MaybeUninit::<ffi::ArenaV1>::uninit();
        let capacity = storage.len();
        let base = storage.as_mut_ptr();
        // SAFETY: the state and initialized backing are distinct and writable.
        // The C library rejects invalid sizes before accessing any bytes.
        let status = unsafe {
            ffi::meridian_arena_init_v1(state.as_mut_ptr(), base.cast(), capacity)
        };
        if status != ARENA_OK_V1 {
            return Err(status);
        }
        // SAFETY: successful init wrote every field and retained only the
        // backing pointer. The lifetime marker keeps that borrow exclusive.
        let state = unsafe { state.assume_init() };
        if state.base != base || state.capacity != capacity || state.used != 0 {
            return Err(ARENA_INVALID_V1);
        }
        Ok(Self {
            state: UnsafeCell::new(state),
            backing: PhantomData,
        })
    }

    /// Borrow a fresh, nonempty byte slice. Alignment is a power of two
    /// through 4096. Failure spends no capacity. Several slices may coexist.
    #[allow(clippy::mut_from_ref)] // Each call lends a distinct disjoint range.
    pub fn alloc(&self, bytes: usize, alignment: usize) -> Result<&mut [u8], u32> {
        let state = self.state.get();
        // SAFETY: this initialized cursor is private and not shared across
        // threads. Snapshot scalar bounds without borrowing the backing slice.
        let (base, capacity, used) = unsafe { ((*state).base, (*state).capacity, (*state).used) };
        // SAFETY: the synchronous v1 call never calls back or accesses earlier
        // allocations. Only the cursor is mutated through UnsafeCell.
        let result = unsafe { ffi::meridian_arena_alloc_v1(state, bytes, alignment) };
        if result.status != ARENA_OK_V1 {
            return Err(result.status);
        }

        // SAFETY: the same initialized cursor is still exclusively managed here.
        let end = unsafe { (*state).used };
        let start = end.checked_sub(bytes).ok_or(ARENA_INVALID_V1)?;
        let ptr = base.wrapping_add(start);
        if bytes == 0
            || start < used
            || end > capacity
            || result.address != ptr.cast()
            || !alignment.is_power_of_two()
            || alignment > ARENA_ALIGNMENT_V1
            || (ptr as usize) & (alignment - 1) != 0
        {
            return Err(ARENA_INVALID_V1);
        }

        // SAFETY: [start, end) is a fresh range within the original initialized
        // slice. No reuse until reset. Tie the borrow to &self, NOT to 'buf.
        Ok(unsafe { slice::from_raw_parts_mut(ptr, bytes) })
    }

    /// Rewind only after all earlier slice borrows have ended.
    pub fn reset(&mut self) -> Result<(), u32> {
        // SAFETY: exclusive access excludes any live allocation borrow.
        let status = unsafe { ffi::meridian_arena_reset_v1(self.state.get_mut()) };
        if status == ARENA_OK_V1 {
            Ok(())
        } else {
            Err(status)
        }
    }
}
