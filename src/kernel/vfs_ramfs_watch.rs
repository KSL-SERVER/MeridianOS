// Private typed adapter: each slot tracks one exact file or directory path.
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

struct Watch {
    kind: Kind,
    owner: u64,
    set: u64,
    source: u64,
    revision: u64,
    level: u32,
    len: usize,
    path: [u8; PATH_MAX],
}

const CAPACITY: usize = if cfg!(os_ramfs_multi_watch) { 4 } else { 1 };

pub(super) struct Watches([Watch; CAPACITY]);

impl Watches {
    pub(super) const EMPTY: Self = Self([const { Watch::EMPTY }; CAPACITY]);

    fn vacant(&mut self, kind: Kind, owner: u64, set: u64, path: &[u8]) -> Result<&mut Watch, u32> {
        // A retired source is reclaimed lazily. Check the whole pool for
        // duplicates even if an earlier slot was already free.
        for w in &mut self.0 {
            match w.refresh() {
                Ok(()) if CAPACITY == 1 ||
                    (w.owner == owner && w.set == set && w.kind == kind && w.matches(path)) =>
                    return Err(BUSY),
                Ok(()) | Err(STALE) => (),
                Err(other) => return Err(other),
            }
        }
        self.0.iter_mut().find(|w| w.source == 0).ok_or(BUSY)
    }

    fn select(&mut self, kind: Kind, owner: u64, set: u64, source: u64) -> Result<&mut Watch, u32> {
        if owner == 0 || set == 0 || source == 0 { return Err(INVALID); }
        let w = self.0.iter_mut().find(|w| w.set == set && w.source == source).ok_or(STALE)?;
        if w.owner != owner { return Err(DENIED); }
        if w.kind != kind { return Err(STALE); }
        w.refresh()?;
        Ok(w)
    }

    pub(super) fn committed(&mut self, file: &[u8], created: bool) {
        for w in &mut self.0 { w.committed(file, created); }
    }

    #[cfg(os_ramfs_rename)]
    pub(super) fn renamed(&mut self, from: &[u8], to: &[u8]) {
        for w in &mut self.0 { w.renamed(from, to); }
    }

    #[cfg(os_ramfs_delete_notify)]
    pub(super) fn removed(&mut self, file: &[u8]) {
        for w in &mut self.0 { w.removed(file); }
    }

    fn stop(&mut self) {
        for w in &mut self.0 { w.stop(); }
    }
}

impl Watch {
    const EMPTY: Self = Self {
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

    fn matches(&self, path: &[u8]) -> bool {
        // The length excludes padded tail. Do not require a hosted memcmp.
        self.source != 0 && self.len == path.len() &&
            self.path.iter().zip(path).all(|(a, b)| a == b)
    }

    fn parent_matches(&self, file: &[u8]) -> bool {
        file.iter().rposition(|&b| b == b'/').and_then(|n| file.get(..n.max(1)))
            .is_some_and(|parent| self.matches(parent))
    }

    fn committed(&mut self, file: &[u8], created: bool) {
        let matched = match self.kind {
            Kind::File => self.matches(file),
            Kind::Directory => created && self.parent_matches(file),
        };
        if matched { self.advance(); }
    }

    #[cfg(os_ramfs_rename)]
    fn renamed(&mut self, from: &[u8], to: &[u8]) {
        let matched = match self.kind {
            Kind::File => self.matches(from) || self.matches(to),
            Kind::Directory => self.parent_matches(from) || self.parent_matches(to),
        };
        // Match the transaction, not its two names. One watched parent
        // containing both endpoints still advances exactly once.
        if matched { self.advance(); }
    }

    #[cfg(os_ramfs_delete_notify)]
    fn removed(&mut self, file: &[u8]) {
        let matched = match self.kind {
            Kind::File => self.matches(file),
            Kind::Directory => self.parent_matches(file),
        };
        if matched { self.advance(); }
    }

    // Keep the publication and retirement code shared across mutations.
    #[inline(never)]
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

fn request<T>(f: impl FnOnce(&mut Watches) -> Result<T, u32>) -> Result<T, u32> {
    if !unsafe { os_scheduler_service_context_v1() } { return Err(CONTEXT); }
    guarded(|| try_state(|s| f(&mut s.watch)).unwrap_or(Err(BUSY))).unwrap_or(Err(CONTEXT))
}

/// # Safety
/// Private RAMFS commit receipt, readable only for this synchronous call.
/// A direct child may extend past the maximum watchable parent path.
#[cfg(os_ramfs_shell_commit)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_ramfs_shell_committed_v1(path: *const u8, len: u32, created: bool) {
    use super::vfs_read_abi as vfs;
    if path.is_null() || len as usize > PATH_MAX + 1 + NAME_MAX { return; }
    let file = unsafe { core::slice::from_raw_parts(path, len as usize) };
    if vfs::ramfs_file_path(file) != vfs::OK { return; }
    let _ = request(|pool| { pool.committed(file, created); Ok(()) });
}

fn watch_path(kind: Kind, path: &[u8]) -> bool {
    if !ramfs_fd_path(path) || path == b"/dev" || path.starts_with(b"/dev/") {
        return false;
    }
    if path == b"/" { return kind == Kind::Directory; }
    path.get(1..).is_some_and(|tail| tail.split(|&c| c == b'/').all(|name| name.len() <= NAME_MAX))
}

unsafe fn bind(kind: Kind, owner: u64, set: u64, path: *const u8, len: u32) -> Token {
    let result = request(|pool| {
        if owner == 0 || set == 0 { return Err(INVALID); }
        let Some(path) = (unsafe { absolute_path(path, len) }) else { return Err(INVALID); };
        if !watch_path(kind, path) { return Err(INVALID); }
        if !unsafe { os_vfs_root_ready_v1() } { return Err(CLOSED); }
        // Prepare a complete path copy before occupying any event slot.
        let mut fresh = Watch { kind, owner, set, revision: 1, len: path.len(), ..Watch::EMPTY };
        fresh.path.get_mut(..path.len()).ok_or(INVALID)?.copy_from_slice(path);
        let w = pool.vacant(kind, owner, set, path)?;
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
    request(|pool| {
        let w = pool.select(kind, owner, set, source)?;
        Ok(Revision { revision: w.revision, status: OK, pending: u32::from(w.level == READABLE) })
    }).unwrap_or_else(|status| Revision { revision: 0, status, pending: 0 })
}

fn ack(kind: Kind, owner: u64, set: u64, source: u64, seen: u64) -> u32 {
    request(|pool| {
        let w = pool.select(kind, owner, set, source)?;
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
