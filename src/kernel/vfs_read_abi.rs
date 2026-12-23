// Keep in sync with include/os/vfs_read.h.
pub const OK: i32 = 0;
pub const INVALID: i32 = -1;
pub const READ_ONLY: i32 = -2;
pub const UNAVAILABLE: i32 = -3;
pub const NOT_FOUND: i32 = -4;
pub const IS_DIR: i32 = -5;
pub const NOT_DIR: i32 = -6;
pub const IO: i32 = -7;
pub const FULL: i32 = -9;
pub const STALE: i32 = -10;
pub const DIR_FULL: i32 = FULL;
pub const BUSY: i32 = -12;
pub const EXISTS: i32 = -18;
pub const RANGE: i32 = -8;
pub const BYTES_MAX: usize = 1024;
pub const PATH_MAX: usize = 127;
pub const WRITE_CREATE_ONLY: u32 = 1;
pub const WRITE_REPLACE_ONLY: u32 = 2;
pub const WRITE_OVERWRITE: u32 = 4;
pub const WRITE_APPEND: u32 = 8;

pub fn valid_write_mode(mode: u32) -> bool {
    matches!(mode, WRITE_CREATE_ONLY | WRITE_REPLACE_ONLY | WRITE_OVERWRITE | WRITE_APPEND)
}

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

#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct FileStamp { pub identity: u64, pub revision: u64 }

impl FileStamp {
    pub const EMPTY: Self = Self { identity: 0, revision: 0 };
    pub fn valid(self) -> bool { self.identity != 0 && self.revision != 0 }

    /// # Safety
    /// A nonnull aligned pointer is valid and readable for this call.
    pub unsafe fn read(p: *const Self) -> Option<Self> {
        if p.is_null() || !p.is_aligned() { return None; }
        let stamp = unsafe { p.read() };
        stamp.valid().then_some(stamp)
    }
}

#[repr(C)]
pub struct VersionedFile {
    pub stamp: FileStamp,
    pub len: u32,
    pub reserved: u32,
    pub bytes: [u8; BYTES_MAX],
}

const _: () = assert!(core::mem::size_of::<FileStamp>() == 16 &&
                     core::mem::size_of::<VersionedFile>() == 1048);

pub const DIR_ENTRIES: usize = 32;
pub const NAME_MAX: usize = 31;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct DirEntry {
    pub kind: u32,
    pub len: u32,
    name: [u8; NAME_MAX + 1],
}

impl DirEntry {
    pub const EMPTY: Self = Self { kind: 0, len: 0, name: [0; NAME_MAX + 1] };

    fn name(&self) -> Option<&[u8]> { self.name.get(..self.len as usize) }

    fn valid(&self) -> bool {
        matches!(self.kind, 1 | 2) && self.name().is_some_and(valid_name) &&
            self.name.get(self.len as usize..).is_some_and(|tail| tail.iter().all(|&b| b == 0))
    }
}

fn valid_name(name: &[u8]) -> bool {
    !name.is_empty() && name.len() <= NAME_MAX && name != b"." && name != b".." &&
        name.iter().all(|&b| (b'!'..=b'~').contains(&b) && b != b'/')
}

#[repr(C)]
pub struct DirCapture {
    pub count: u32,
    pub entries: [DirEntry; DIR_ENTRIES],
}

impl DirCapture {
    pub const EMPTY: Self = Self { count: 0, entries: [DirEntry::EMPTY; DIR_ENTRIES] };

    pub fn push(&mut self, name: &[u8], directory: bool) -> i32 {
        if !valid_name(name) { return IO; }
        let Some(slot) = self.entries.get_mut(self.count as usize) else { return DIR_FULL; };
        let Some(bytes) = slot.name.get_mut(..name.len()) else { return IO; };
        bytes.copy_from_slice(name);
        slot.kind = if directory { 2 } else { 1 };
        slot.len = name.len() as u32;
        self.count += 1;
        OK
    }

    pub fn valid(&self) -> bool {
        let Some(entries) = self.entries.get(..self.count as usize) else { return false; };
        for (i, entry) in entries.iter().enumerate() {
            if !entry.valid() { return false; }
            let Some(name) = entry.name() else { return false; };
            if entries.iter().take(i).filter_map(DirEntry::name)
                .any(|old| old.len() == name.len() && old.iter().zip(name).all(|(l,r)| l == r)) {
                return false;
            }
        }
        true
    }
}

/// The caller supplies a readable span for the duration of the call.
pub unsafe fn absolute_path<'a>(path: *const u8, len: u32) -> Option<&'a [u8]> {
    if path.is_null() || len == 0 || len as usize > PATH_MAX { return None; }
    let path = unsafe { core::slice::from_raw_parts(path, len as usize) };
    (path.first() == Some(&b'/') && path.iter().all(|b| (b'!'..=b'~').contains(b))).then_some(path)
}

pub fn canonical(path: &[u8]) -> bool {
    if path == b"/" { return true; }
    path.strip_prefix(b"/").is_some_and(|p|
        p.split(|&b| b == b'/').all(|c|
            !c.is_empty() && c != b"." && c != b".." && c.iter().all(|&b| b != b'\\')))
}

// The two sequential RAMFS adapters explicitly bypass namespace routing.
pub fn ramfs_fd_path(path: &[u8]) -> bool {
    canonical(path) && !matches!(path, b"/mnt" | b"/mnt/data") && !path.starts_with(b"/mnt/data/")
}

pub fn ramfs_file_path(path: &[u8]) -> i32 {
    if !canonical(path) || path == b"/" ||
       !path.get(1..).is_some_and(|tail| tail.split(|&c| c == b'/').all(valid_name)) { return INVALID; }
    // Deny even when these namespaces have no mounted provider. Do not
    // mistake similarly named RAMFS siblings for reserved components.
    for prefix in [b"/mnt".as_slice(), b"/dev", b"/proc", b"/sys", b"/boot"] {
        if path.strip_prefix(prefix).is_some_and(|p| p.is_empty() || p.first() == Some(&b'/')) {
            return READ_ONLY;
        }
    }
    OK
}

pub fn valid_out<T>(p: *mut T) -> bool { !p.is_null() && p.is_aligned() }
