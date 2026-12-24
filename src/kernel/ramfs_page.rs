// One exclusive identity-mapped frame, never lent to users or a device.
// RAMFS and VFS use this only from their serialized kernel context (not IRQ).
use core::ptr::NonNull;
use super::vfs_read_abi::{FileStamp, BYTES_MAX};

pub(super) const PAGE: usize = 4096; // OS_PAGE_SIZE
pub(super) const MISS: i32 = 3; // private page lookup only
pub(super) const MAX_KEYS: usize = 8;

// Internal RAMFS provider ABI. A key describes the sole file page at
// offset zero, never the physical address or authority to access a file.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Key {
    pub(super) stamp: FileStamp,
    pub(super) size: u32,
    pub(super) reserved: u32,
}

impl Key {
    pub(super) const EMPTY: Self = Self { stamp: FileStamp::EMPTY, size: 0, reserved: 0 };

    pub(super) fn large(&self) -> bool {
        (BYTES_MAX + 1..=PAGE).contains(&(self.size as usize)) && self.reserved == 0
    }
}

const _: () = assert!(core::mem::size_of::<Key>() == 24 &&
                      core::mem::offset_of!(Key, size) == 16);

unsafe extern "C" {
    fn os_page_alloc() -> u64;
    fn os_page_free(address: u64) -> bool;
}

pub(super) struct Page(NonNull<[u8; PAGE]>);

impl Page {
    pub(super) fn allocate() -> Option<Self> {
        // SAFETY: the physical allocator hands us a unique, aligned, mapped
        // page or zero. Initialize all bytes before forming any references.
        let base = NonNull::new(unsafe { os_page_alloc() } as *mut [u8; PAGE])?;
        unsafe { base.as_ptr().write_bytes(0, 1); }
        Some(Self(base))
    }

    pub(super) fn data(&self) -> &[u8; PAGE] {
        // SAFETY: the allocation is live and initialized for this borrow.
        unsafe { self.0.as_ref() }
    }

    pub(super) fn data_mut(&mut self) -> &mut [u8; PAGE] {
        // SAFETY: Page is the sole owner; no references escape this borrow.
        unsafe { self.0.as_mut() }
    }
}

impl Drop for Page {
    // Keep the volatile sweep out of every individual error/close path.
    #[inline(never)]
    fn drop(&mut self) {
        // SAFETY: dropping the only owner ends every borrow. Scrub before
        // returning exactly the original frame to the physical allocator.
        unsafe {
            let ptr = self.0.as_ptr().cast::<u64>();
            for i in 0..PAGE / 8 { ptr.add(i).write_volatile(0); }
            os_page_free(ptr as u64);
        }
    }
}
