// Private typed adapter: one exact path shared by the two watch modes.
use core::ffi::c_char;
use super::{try_state, os_vfs_root_ready_v1};
use super::vfs_read_abi::{absolute_path, ramfs_fd_path, NAME_MAX, PATH_MAX};

const OK: u32 = 0;
const CONTEXT: u32 = 1;
const INVALID: u32 = 2;
const STALE: u32 = 3;
const DENIED: u32 = 4;
const BUSY: u32 = 9;
const CLOSED: u32 = 11;
const READABLE: u32 = 1;
const SOURCE_CLOSED: u32 = 8;

#[repr(C)]
pub struct Token { token: u64, status: u32, reserved: u32 }
#[repr(C)]
pub struct Revision { revision: u64, status: u32, pending: u32 }

unsafe extern "C" {
    fn os_scheduler_service_context_v1() -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_panic(message: *const c_char) -> !;
    fn os_vfs_provider_probe_ramfs_dir_v1(path: *const u8, len: u32) -> i32;
    fn os_event_ramfs_bind_v1(owner: u64, set: u64) -> Token;
    fn os_event_ramfs_level_v1(owner: u64, set: u64, source: u64, flags: u32) -> u32;
}

#[derive(Clone, Copy, PartialEq)]
enum Kind { File, Directory }

pub(super) struct Watch {
    kind: Kind,
    owner: u64,
    set: u64,
    source: u64,
    revision: u64,
    level: u32,
    len: usize,
    path: [u8; PATH_MAX],
}

impl Watch {
    pub(super) const EMPTY: Self = Self {
        kind: Kind::File, owner: 0, set: 0, source: 0, revision: 0, level: 0, len: 0, path: [0; PATH_MAX],
    };

    fn refresh(&mut self) -> Result<(), u32> {
        if self.source == 0 { return Err(STALE); }
        let status = unsafe { os_event_ramfs_level_v1(self.owner, self.set, self.source, self.level) };
        if status == STALE || (status == OK && self.level == SOURCE_CLOSED) {
            *self = Self::EMPTY;
            return Err(STALE);
        }
        if status != OK { return Err(status); }
        Ok(())
    }

    fn select(&mut self, kind: Kind, owner: u64, set: u64, source: u64) -> Result<(), u32> {
        if owner == 0 || set == 0 || source == 0 { return Err(INVALID); }
        if self.set != set || self.source != source { return Err(STALE); }
        if self.owner != owner { return Err(DENIED); }
        if self.kind != kind { return Err(STALE); }
        // Also detects removal/close without holding a reference to the set.
        self.refresh()
    }

    fn matches(&self, path: &[u8]) -> bool {
        // The length excludes padded tail. Do not require a hosted memcmp.
        self.source != 0 && self.len == path.len() &&
            self.path.iter().zip(path).all(|(a, b)| a == b)
    }

    fn parent_matches(&self, file: &[u8]) -> bool {
        file.iter().rposition(|&b| b == b'/').and_then(|n| file.get(..n.max(1)))
            .is_some_and(|parent| self.matches(parent))
    }

    pub(super) fn committed(&mut self, file: &[u8], created: bool) {
        let matched = match self.kind {
            Kind::File => self.matches(file),
            Kind::Directory => created && self.parent_matches(file),
        };
        if matched { self.advance(); }
    }

    #[cfg(os_ramfs_rename)]
    pub(super) fn renamed(&mut self, from: &[u8], to: &[u8]) {
        let matched = match self.kind {
            Kind::File => self.matches(from) || self.matches(to),
            Kind::Directory => self.parent_matches(from) || self.parent_matches(to),
        };
        // Match the transaction, not its two names. One watched parent
        // containing both endpoints still advances exactly once.
        if matched { self.advance(); }
    }

    #[cfg(os_ramfs_delete_notify)]
    pub(super) fn removed(&mut self, file: &[u8]) {
        let matched = match self.kind {
            Kind::File => self.matches(file),
            Kind::Directory => self.parent_matches(file),
        };
        if matched { self.advance(); }
    }

    fn advance(&mut self) {
        // Do not wrap or silently acknowledge a newer commit. No error
        // from a notification is returned to a writer after its commit.
        if self.level == SOURCE_CLOSED {
            let _ = self.refresh();
            return;
        }
        if let Some(next) = self.revision.checked_add(1) {
            self.revision = next;
            self.level = READABLE;
        } else {
            self.level = SOURCE_CLOSED;
        }
        let _ = self.refresh();
    }

    fn stop(&mut self) {
        if self.source != 0 {
            self.level = SOURCE_CLOSED;
            // With a still-live set and the outer guard, the typed level
            // accepts this transition; detached sets are already stale.
            let _ = self.refresh();
        }
    }
}

pub(super) fn guarded<T>(f: impl FnOnce() -> T) -> Option<T> {
    unsafe {
        if !os_preempt_disable_v1() { return None; }
        let value = f();
        if !os_preempt_enable_v1() { os_panic(c"RAMFS watch guard".as_ptr()); }
        Some(value)
    }
}

fn request<T>(f: impl FnOnce(&mut Watch) -> Result<T, u32>) -> Result<T, u32> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(CONTEXT); }
    guarded(|| try_state(|s| f(&mut s.watch)).unwrap_or(Err(BUSY))).unwrap_or(Err(CONTEXT))
}

fn watch_path(kind: Kind, path: &[u8]) -> bool {
    if !ramfs_fd_path(path) || path == b"/dev" || path.starts_with(b"/dev/") {
        return false;
    }
    if path == b"/" { return kind == Kind::Directory; }
    path.get(1..).is_some_and(|tail| tail.split(|&c| c == b'/').all(|name| name.len() <= NAME_MAX))
}

unsafe fn bind(kind: Kind, owner: u64, set: u64, path: *const u8, len: u32) -> Token {
    let result = request(|w| {
        if owner == 0 || set == 0 { return Err(INVALID); }
        let Some(path) = (unsafe { absolute_path(path, len) }) else { return Err(INVALID); };
        if !watch_path(kind, path) { return Err(INVALID); }
        if !unsafe { os_vfs_root_ready_v1() } { return Err(CLOSED); }
        // Prepare a complete path copy before occupying any event slot.
        let mut fresh = Watch { kind, owner, set, revision: 1, len: path.len(), ..Watch::EMPTY };
        fresh.path.get_mut(..path.len()).ok_or(INVALID)?.copy_from_slice(path);
        match w.refresh() {
            Ok(()) => return Err(BUSY),
            Err(STALE) => (),
            Err(other) => return Err(other),
        }
        // A directory must exist when bound; later matching is by logical
        // canonical path. No enumeration or retained provider reference.
        if kind == Kind::Directory {
            use super::vfs_read_abi as vfs;
            match unsafe { os_vfs_provider_probe_ramfs_dir_v1(path.as_ptr(), len) } {
                vfs::OK => (),
                vfs::BUSY => return Err(BUSY),
                vfs::UNAVAILABLE => return Err(CLOSED),
                _ => return Err(INVALID),
            }
        }
        let result = unsafe { os_event_ramfs_bind_v1(owner, set) };
        if result.status != OK { return Err(result.status); }
        fresh.source = result.token;
        *w = fresh;
        Ok(result)
    });
    result.unwrap_or_else(|status| Token { token: 0, status, reserved: 0 })
}

fn revision(kind: Kind, owner: u64, set: u64, source: u64) -> Revision {
    request(|w| {
        w.select(kind, owner, set, source)?;
        Ok(Revision { revision: w.revision, status: OK, pending: u32::from(w.level == READABLE) })
    }).unwrap_or_else(|status| Revision { revision: 0, status, pending: 0 })
}

fn ack(kind: Kind, owner: u64, set: u64, source: u64, seen: u64) -> u32 {
    request(|w| {
        w.select(kind, owner, set, source)?;
        if w.revision != seen { return Err(STALE); }
        // Preserve the prior readiness if an unexpected provider failure
        // prevents confirming the clear. A stale update detaches the watch.
        let previous = w.level;
        w.level = 0;
        let result = w.refresh();
        if result.is_err() && w.source != 0 { w.level = previous; }
        result
    }).err().unwrap_or(OK)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_watch_ramfs_file_v1(owner: u64, set: u64, path: *const u8, len: u32) -> Token {
    unsafe { bind(Kind::File, owner, set, path, len) }
}
#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_ramfs_file_revision_v1(owner: u64, set: u64, source: u64) -> Revision {
    revision(Kind::File, owner, set, source)
}
#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_ack_ramfs_file_v1(owner: u64, set: u64, source: u64, seen: u64) -> u32 {
    ack(Kind::File, owner, set, source, seen)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_watch_ramfs_directory_v1(owner: u64, set: u64, path: *const u8, len: u32) -> Token {
    unsafe { bind(Kind::Directory, owner, set, path, len) }
}
#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_ramfs_directory_revision_v1(owner: u64, set: u64, source: u64) -> Revision {
    revision(Kind::Directory, owner, set, source)
}
#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_ack_ramfs_directory_v1(owner: u64, set: u64, source: u64, seen: u64) -> u32 {
    ack(Kind::Directory, owner, set, source, seen)
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_ramfs_watch_stop_v1() {
    // Registry fini may not reenter the registry. This only accesses the
    // existing VFS and event state, never the file provider.
    let _ = guarded(|| try_state(|s| s.watch.stop()));
}
