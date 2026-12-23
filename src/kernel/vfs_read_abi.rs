// Keep in sync with include/os/vfs_read.h.
pub const OK: i32 = 0;
pub const INVALID: i32 = -1;
pub const UNAVAILABLE: i32 = -3;
pub const NOT_FOUND: i32 = -4;
pub const IS_DIR: i32 = -5;
pub const NOT_DIR: i32 = -6;
pub const IO: i32 = -7;
pub const BUSY: i32 = -12;
pub const BYTES_MAX: usize = 1024;
pub const PATH_MAX: usize = 127;

#[repr(C)]
pub struct Snapshot {
    pub len: u32,
    pub bytes: [u8; BYTES_MAX],
}

impl Snapshot {
    pub const EMPTY: Self = Self { len: 0, bytes: [0; BYTES_MAX] };

    pub fn set(&mut self, bytes: &[u8]) -> i32 {
        let Some(dst) = self.bytes.get_mut(..bytes.len()) else { return IO; };
        dst.copy_from_slice(bytes);
        self.len = bytes.len() as u32;
        OK
    }
}

/// The caller supplies a readable span for the duration of the call.
pub unsafe fn absolute_path<'a>(path: *const u8, len: u32) -> Option<&'a [u8]> {
    if path.is_null() || len == 0 || len as usize > PATH_MAX { return None; }
    let path = unsafe { core::slice::from_raw_parts(path, len as usize) };
    (path.first() == Some(&b'/') && path.iter().all(|b| (b'!'..=b'~').contains(b))).then_some(path)
}

pub fn valid_out<T>(p: *mut T) -> bool { !p.is_null() && p.is_aligned() }
