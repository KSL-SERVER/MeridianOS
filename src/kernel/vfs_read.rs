#![no_std]

use core::{cell::UnsafeCell, ffi::c_void, sync::atomic::{AtomicBool, Ordering}};
#[allow(dead_code)]
mod vfs_read_abi;
mod vfs_trial;
mod vfs_dir;
#[cfg(os_ramfs_pages)]
mod ramfs_page;
#[cfg(os_ramfs_pages)]
mod vfs_ramfs_cache;
#[cfg(os_ramfs_fds)]
mod ramfs_fd;
#[cfg(os_ramfs_notify)]
mod vfs_ramfs_watch;
use vfs_trial::{Binding, DiskRead, Trial};
use vfs_read_abi::*;

const OWNER: i32 = -11;
const HANDLES: usize = 8;

#[repr(C)]
pub struct Opened {
    token: u64,
    size: u32,
    reserved: u32,
}

const EXT4: u32 = 3;
const UNIX_FIELDS: u32 = 7;
#[cfg(os_vfs_ext4_data)]
const EXT4_DATA_MAX: usize = 8192;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct UnixMeta {
    supported: u32,
    uid: u32,
    gid: u32,
    mode: u32,
}

impl UnixMeta {
    const EMPTY: Self = Self { supported: 0, uid: 0, gid: 0, mode: 0 };

    fn valid_ext4(&self) -> bool { self.supported == UNIX_FIELDS && self.mode <= 0o7777 }
}

#[repr(C)]
pub struct Stat {
    size: u32,
    backend: u32,
    unix: UnixMeta,
}

impl Stat {
    const EMPTY: Self = Self { size: 0, backend: 0, unix: UnixMeta::EMPTY };
}

struct Slot {
    token: u64,
    owner: u64,
    file: Snapshot,
    // Only one live slot can own the private ext4 buffer. Its fixed
    // Snapshot remains empty; never put an oversized length in that ABI.
    #[cfg(os_vfs_ext4_data)]
    data_len: u32,
    #[cfg(os_ramfs_pages)]
    page: Option<vfs_ramfs_cache::Pin>,
    backend: u32,
    unix: UnixMeta,
    // None identifies the unchanged positional snapshot interface.
    #[cfg(os_ramfs_fds)]
    cursor: Option<u32>,
}

impl Slot {
    const EMPTY: Self = Self { token: 0, owner: 0, file: Snapshot::EMPTY,
                              #[cfg(os_vfs_ext4_data)]
                              data_len: 0,
                              #[cfg(os_ramfs_pages)]
                              page: None,
                              backend: 0, unix: UnixMeta::EMPTY,
                              #[cfg(os_ramfs_fds)]
                              cursor: None };

    fn size(&self) -> u32 {
        #[cfg(os_vfs_ext4_data)]
        if self.data_len != 0 { return self.data_len; }
        #[cfg(os_ramfs_pages)]
        if let Some(pin) = &self.page { return pin.size(); }
        self.file.len
    }

    #[cfg_attr(os_ramfs_pages, inline(never))]
    fn window<'a>(&'a self, offset: u64, len: u32,
                  #[cfg(os_vfs_ext4_data)] data: &'a [u8],
                  #[cfg(os_ramfs_pages)] pages: &'a vfs_ramfs_cache::Pages) -> Result<&'a [u8], i32> {
        let size = u64::from(self.size());
        if offset > size { return Err(RANGE); }
        let start = offset as usize;
        let n = u64::from(len).min(size - offset) as usize;
        #[cfg(os_vfs_ext4_data)]
        if self.data_len != 0 { return data.get(start..start + n).ok_or(IO); }
        #[cfg(os_ramfs_pages)]
        if let Some(pin) = &self.page {
            return pin.bytes(pages, self.owner)?.get(start..start + n).ok_or(IO);
        }
        self.file.bytes.get(start..start + n).ok_or(IO)
    }

    #[cfg_attr(os_ramfs_pages, inline(never))]
    fn close(&mut self, #[cfg(os_ramfs_pages)] pages: &mut vfs_ramfs_cache::Pages) -> i32 {
        #[cfg(os_ramfs_pages)]
        if let Some(pin) = &self.page {
            if let Err(e) = pin.release(pages, self.owner) { return e; }
        }
        *self = Slot::EMPTY;
        OK
    }

    // Nonzero tokens are unique across both handle kinds. Reject a wrong
    // namespace before checking the owner, just as for an expired token.
    #[inline(never)]
    fn find(slots: &mut [Slot; HANDLES], owner: u64, token: u64,
            positional: bool) -> Result<&mut Slot, i32> {
        if token == 0 || owner == 0 { return Err(INVALID); }
        let slot = slots.iter_mut().find(|s| s.token == token).ok_or(STALE)?;
        if slot.positional() != positional { return Err(STALE); }
        if slot.owner != owner { return Err(OWNER); }
        Ok(slot)
    }

    fn positional(&self) -> bool {
        #[cfg(os_ramfs_fds)]
        { self.cursor.is_none() }
        #[cfg(not(os_ramfs_fds))]
        { true }
    }
}

struct State {
    issued: u64,
    trial: Trial,
    binding: Binding,
    dirs: [vfs_dir::Slot; vfs_dir::HANDLES],
    slots: [Slot; HANDLES],
    #[cfg(os_vfs_ext4_data)]
    data: [u8; EXT4_DATA_MAX],
    #[cfg(os_ramfs_pages)]
    pages: vfs_ramfs_cache::Pages,
    #[cfg(os_ramfs_notify)]
    watch: vfs_ramfs_watch::Watches,
}

struct Cell(UnsafeCell<State>);
// LOCK owns the only access to this global. APIs still share the same
// serialized context as the module registry and filesystem backends.
unsafe impl Sync for Cell {}
static STATE: Cell = Cell(UnsafeCell::new(State {
    issued: 0, trial: Trial::EMPTY, binding: Binding::EMPTY,
    slots: [const { Slot::EMPTY }; HANDLES],
    #[cfg(os_vfs_ext4_data)]
    data: [0; EXT4_DATA_MAX],
    #[cfg(os_ramfs_pages)]
    pages: vfs_ramfs_cache::Pages::EMPTY,
    dirs: [const { vfs_dir::Slot::EMPTY }; vfs_dir::HANDLES],
    #[cfg(os_ramfs_notify)]
    watch: vfs_ramfs_watch::Watches::EMPTY,
}));
static LOCK: AtomicBool = AtomicBool::new(false);
// Not a provider reference or a memory-publication flag. Enable, lookup and
// provider stop share the serialized BSP contract. The registry can clear
// this latch without taking the VFS lock or altering any retained snapshot.
static DATA_MOUNTED: AtomicBool = AtomicBool::new(false);

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_data_stopped_v1() {
    DATA_MOUNTED.store(false, Ordering::Relaxed);
}

fn try_state<T>(f: impl FnOnce(&mut State) -> T) -> Option<T> {
    if LOCK.swap(true, Ordering::Acquire) { return None; }
    let rc = f(unsafe { &mut *STATE.0.get() });
    LOCK.store(false, Ordering::Release);
    Some(rc)
}

fn with_state(f: impl FnOnce(&mut State) -> i32) -> i32 { try_state(f).unwrap_or(BUSY) }

unsafe extern "C" {
    fn os_vfs_root_ready_v1() -> bool;
    #[cfg(any(os_ramfs_rename, os_ramfs_conditional, os_vfs_ext4_data, os_installed_selection))]
    fn os_scheduler_service_context_v1() -> bool;
    #[cfg(os_vfs_ext4_data)]
    fn os_vfs_provider_ext4_data_v1(
        key: *const u8, uuid: *const u8, path: *const u8, len: u32, data: *mut u8,
        capacity: u32, size: *mut u32, meta: *mut UnixMeta,
    ) -> i32;
    #[cfg(os_ramfs_conditional)]
    fn os_vfs_provider_replace_current_v1(path: *const u8, len: u32,
                                          expected: *const FileStamp,
                                          bytes: *const u8, bytes_len: u32) -> i32;
    #[cfg(os_ramfs_rename)]
    fn os_vfs_provider_rename_noreplace_v1(from: *const u8, from_len: u32,
                                           to: *const u8, to_len: u32) -> i32;
    #[cfg(os_ramfs_rename)]
    fn os_vfs_provider_rename_replace_v1(from: *const u8, from_len: u32,
                                         to: *const u8, to_len: u32) -> i32;
    fn os_vfs_provider_snapshot_v1(backend: u32, path: *const u8, len: u32, file: *mut Snapshot) -> i32;
    #[cfg(not(os_ramfs_notify))]
    fn os_vfs_provider_atomic_write_v1(mode: u32, path: *const u8, len: u32,
                                       bytes: *const u8, bytes_len: u32) -> i32;
    #[cfg(os_ramfs_notify)]
    fn os_vfs_provider_atomic_write_result_v1(mode: u32, path: *const u8, len: u32,
                                              bytes: *const u8, bytes_len: u32) -> WriteResult;
}

#[cfg(os_ramfs_notify)]
#[repr(C)]
struct WriteResult { status: i32, created: u32 }

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_reset_v1() {
    // Registry callbacks are serialized with all VFS callers. Keep the
    // issuance counter across stops; fail closed rather than wrap.
    let _ = with_state(|state| {
        DATA_MOUNTED.store(false, Ordering::Relaxed);
        state.trial = Trial::EMPTY;
        // An explicit binding is a namespace policy, not a descriptor.
        // Leave it latched but dead after stop/restart until explicit unbind.
        for slot in &mut state.slots { *slot = Slot::EMPTY; }
        #[cfg(os_vfs_ext4_data)]
        state.data.fill(0);
        #[cfg(os_ramfs_pages)]
        { state.pages = vfs_ramfs_cache::Pages::EMPTY; }
        for dir in &mut state.dirs { *dir = vfs_dir::Slot::EMPTY; }
        OK
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_v1(
    owner: u64, backend: u32, flags: u32, path: *const u8, len: u32, out: *mut Opened,
) -> i32 {
    if owner == 0 || !matches!(backend, RAMFS | DATA) || !valid_out(out) { return INVALID; }
    if matches!(flags, 2 | 3) { return READ_ONLY; }
    if flags != 1 { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    with_state(|state| snapshot_open(state, owner, backend, path, out))
}

fn snapshot_open(state: &mut State, owner: u64, backend: u32, path: &[u8], out: *mut Opened) -> i32 {
    let slot = match capture_regular(state, owner, backend, path) {
        Ok(slot) => slot, Err(e) => return e,
    };
    unsafe { out.write(Opened { token: slot.token, size: slot.size(), reserved: 0 }); }
    OK
}

fn capture_regular<'a>(state: &'a mut State, owner: u64, backend: u32, path: &[u8]) -> Result<&'a mut Slot, i32> {
    #[cfg(os_ramfs_pages)]
    let mut large = None;
    let slot = capture_snapshot(&mut state.slots, &mut state.issued, owner, backend, |file, _| {
        let len = path.len() as u32;
        let rc = unsafe { os_vfs_provider_snapshot_v1(backend, path.as_ptr(), len, file) };
        #[cfg(os_ramfs_pages)]
        if rc == RANGE && backend == RAMFS {
            // A validated RAMFS page and an empty fixed prefix leave no
            // fallible work between obtaining the pin and publication.
            *file = Snapshot::EMPTY;
            large = match state.pages.capture(owner, path) {
                Ok(pin) => Some(pin), Err(e) => return e,
            };
            return OK;
        }
        rc
    })?;
    #[cfg(os_ramfs_pages)]
    { slot.page = large; }
    Ok(slot)
}

fn publish_snapshot(slots: &mut [Slot; HANDLES], issued: &mut u64, owner: u64, backend: u32,
                    out: *mut Opened, fill: impl FnOnce(&mut Snapshot, &mut UnixMeta) -> i32) -> i32 {
    let slot = match capture_snapshot(slots, issued, owner, backend, fill) {
        Ok(slot) => slot, Err(e) => return e,
    };
    unsafe { out.write(Opened { token: slot.token, size: slot.size(), reserved: 0 }); }
    OK
}

// Caller holds the VFS state lock through capture and handle publication.
// Only the bounded VFS pool owns data; a sequential client adds no copy.
fn capture_snapshot<'a>(slots: &'a mut [Slot; HANDLES], issued: &mut u64, owner: u64, backend: u32,
                        fill: impl FnOnce(&mut Snapshot, &mut UnixMeta) -> i32) -> Result<&'a mut Slot, i32> {
    let slot = slots.iter_mut().find(|s| s.token == 0).ok_or(FULL)?;
    let token = issued.checked_add(1).ok_or(FULL)?;
    let rc = fill(&mut slot.file, &mut slot.unix);
    if rc != OK || slot.file.len as usize > BYTES_MAX || (backend == EXT4 && !slot.unix.valid_ext4()) {
        *slot = Slot::EMPTY;
        return Err(if rc == OK { IO } else { rc });
    }
    slot.owner = owner;
    slot.backend = backend;
    if backend != EXT4 { slot.unix = UnixMeta::EMPTY; }
    slot.token = token;
    *issued = token;
    Ok(slot)
}

type Ext4Fill = unsafe extern "C" fn(*const u8, u32, *const u8, u32, *mut Snapshot, *mut UnixMeta) -> i32;

// The C adapter pins the optional ext4 provider and only copies a result
// after the block service's partition identity recheck has succeeded.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_ext4_impl_v1(
    owner: u64, flags: u32, key: *const u8, key_len: u32,
    path: *const u8, path_len: u32, out: *mut Opened, fill: Option<Ext4Fill>,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Opened { token: 0, size: 0, reserved: 0 }); }
    if owner == 0 { return INVALID; }
    if matches!(flags, 2 | 3) { return READ_ONLY; }
    // Keep format validation in the ext4/partition provider. The bridge
    // checks only its fixed pointer/length limits.
    if flags != 1 || key.is_null() || key_len != 36 ||
        path.is_null() || !(2..=256).contains(&path_len) { return INVALID; }
    let Some(fill) = fill else { return UNAVAILABLE; };
    with_state(|state| publish_snapshot(&mut state.slots, &mut state.issued, owner, EXT4, out, |file, meta| unsafe {
        fill(key, key_len, path, path_len, file, meta)
    }))
}

/// # Safety
/// As for the explicit ext4 open, with a separate readable 16-byte FS UUID.
/// A single service call owns all spans until publication. Never cache by
/// UUID: a perfectly valid volume can have different bytes on the next open.
#[cfg(os_vfs_ext4_data)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_ext4_data_v1(
    owner: u64, flags: u32, key: *const u8, key_len: u32, uuid: *const [u8; 16],
    path: *const u8, path_len: u32, out: *mut Opened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Opened { token: 0, size: 0, reserved: 0 }); }
    if owner == 0 || !unsafe { os_scheduler_service_context_v1() } { return INVALID; }
    if matches!(flags, 2 | 3) { return READ_ONLY; }
    if flags != 1 || key.is_null() || key_len != 36 || uuid.is_null() ||
        path.is_null() || !(2..=256).contains(&path_len) { return INVALID; }
    let expected = unsafe { &*uuid };
    if *expected == [0; 16] || *expected == [255; 16] { return INVALID; }
    with_state(|state| {
        if state.slots.iter().any(|s| s.data_len != 0) { return FULL; }
        let mut size = 0;
        let slot = match capture_snapshot(&mut state.slots, &mut state.issued, owner, EXT4, |_, meta| {
            let rc = unsafe { os_vfs_provider_ext4_data_v1(
                key, expected.as_ptr(), path, path_len, state.data.as_mut_ptr(),
                EXT4_DATA_MAX as u32, &mut size, meta) };
            if rc == OK && !(1..=EXT4_DATA_MAX as u32).contains(&size) { return IO; }
            rc
        }) {
            Ok(slot) => slot,
            Err(e) => { state.data.fill(0); return e; }
        };
        slot.data_len = size;
        unsafe { out.write(Opened { token: slot.token, size, reserved: 0 }); }
        OK
    })
}

const RAMFS: u32 = 1;
const DATA: u32 = 2;
const DATA_PATH: &[u8] = b"/mnt/data";

// The snapshot provider resolves "/" as a directory only when it is
// accessible. No file bytes or media writes are needed for this probe.
fn probe_data() -> i32 {
    let mut unused = Snapshot::EMPTY;
    match unsafe { os_vfs_provider_snapshot_v1(DATA, b"/".as_ptr(), 1, &mut unused) } {
        IS_DIR => OK,
        OK => IO, // The provider cannot legitimately return a file for its root.
        rc => rc,
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_mount_data_v1(enable: u32) -> i32 {
    if enable > 1 { return INVALID; }
    with_state(|state| {
        if state.binding.active() { return BUSY; }
        let status = if enable == 0 { OK }
            else if unsafe { os_vfs_root_ready_v1() } { probe_data() }
            else { UNAVAILABLE };
        DATA_MOUNTED.store(enable != 0 && status == OK, Ordering::Relaxed);
        status
    })
}

#[cfg(os_installed_selection)]
unsafe extern "C" {
    fn os_installed_lookup_v1(path: *const u8, len: u32, file: *mut Snapshot,
                              meta: *mut UnixMeta, dir: *mut DirCapture) -> i32;
    fn os_installed_stop_v1();
}

// The deployment catalog does not expose legacy providers or release a
// lookup to the regular routing code. Use the same bounded token pool.
#[cfg(os_installed_selection)]
fn installed_capture(f: impl FnOnce(&mut State) -> i32) -> i32 {
    if !unsafe { os_scheduler_service_context_v1() } { return INVALID; }
    let rc = with_state(f);
    if rc == IO {
        // Observed media failure terminates this namespace generation.
        unsafe { os_installed_stop_v1(); }
        os_vfs_reset_v1();
    }
    rc
}

#[cfg(os_installed_selection)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_installed_v1(
    owner: u64, flags: u32, path: *const u8, len: u32, out: *mut Opened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Opened { token: 0, size: 0, reserved: 0 }); }
    if owner == 0 { return INVALID; }
    if matches!(flags, 2 | 3) { return READ_ONLY; }
    if flags != 1 { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    if !canonical(path) { return INVALID; }
    installed_capture(|state| publish_snapshot(&mut state.slots, &mut state.issued, owner, EXT4, out,
        |file, meta| unsafe { os_installed_lookup_v1(path.as_ptr(), len, file, meta, core::ptr::null_mut()) }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_path_v1(
    owner: u64, flags: u32, path: *const u8, len: u32, out: *mut Opened,
) -> i32 {
    unsafe { os_vfs_open_path_impl_v1(owner, flags, path, len, out, None) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_path_impl_v1(
    owner: u64, flags: u32, path: *const u8, len: u32, out: *mut Opened, read: Option<DiskRead>,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    with_state(|state| {
        if state.binding.active() {
            unsafe { out.write(Opened { token: 0, size: 0, reserved: 0 }); }
        }
        if owner == 0 { return INVALID; }
        if matches!(flags, 2 | 3) { return READ_ONLY; }
        if flags != 1 { return INVALID; }
        let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
        if !canonical(path) { return INVALID; }
        if state.binding.active() {
            return vfs_trial::open_bound(state, owner, path, out, read);
        }
        match legacy_route(path) {
            Ok((DATA, [b'/'])) => match probe_data() { OK => IS_DIR, rc => rc },
            Ok((backend, target)) => snapshot_open(state, owner, backend, target, out),
            Err(rc) => rc,
        }
    })
}

fn legacy_route(path: &[u8]) -> Result<(u32, &[u8]), i32> {
    if !unsafe { os_vfs_root_ready_v1() } { return Err(UNAVAILABLE); }
    if path == b"/mnt" { return Err(IS_DIR); }
    if let Some(suffix) = path.strip_prefix(DATA_PATH) {
        let target = match suffix {
            [] => b"/",
            [b'/', ..] => suffix,
            _ => return Ok((RAMFS, path)),
        };
        return if DATA_MOUNTED.load(Ordering::Relaxed) { Ok((DATA, target)) }
               else { Err(UNAVAILABLE) };
    }
    Ok((RAMFS, path))
}

/// # Safety
/// A trusted serialized kernel caller supplies valid, nonoverlapping
/// readable spans throughout the call and holds a VFS module reference.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_write_file_path_v1(
    owner: u64, mode: u32, path: *const u8, len: u32,
    bytes: *const u8, bytes_len: u32,
) -> i32 {
    if owner == 0 || !valid_write_mode(mode) { return INVALID; }
    unsafe { write_file_path(mode, path, len, bytes, bytes_len, None) }
}

/// # Safety
/// The trusted kernel caller holds VFS and supplies valid readable inputs.
#[cfg(os_ramfs_conditional)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_replace_ramfs_if_current_v1(
    owner: u64, path: *const u8, len: u32, expected: *const FileStamp,
    bytes: *const u8, bytes_len: u32,
) -> i32 {
    if owner == 0 || !unsafe { os_scheduler_service_context_v1() } { return INVALID; }
    let Some(stamp) = (unsafe { FileStamp::read(expected) }) else { return INVALID; };
    unsafe { write_file_path(WRITE_REPLACE_ONLY, path, len, bytes, bytes_len, Some(stamp)) }
}

unsafe fn write_file_path(mode: u32, path: *const u8, len: u32,
                          bytes: *const u8, bytes_len: u32, _expected: Option<FileStamp>) -> i32 {
    if bytes_len as usize > BYTES_MAX { return RANGE; }
    if bytes_len != 0 && bytes.is_null() { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    if !canonical(path) { return INVALID; }
    let write = || with_state(|state| {
        // Even a revoked or stopped binding protects the namespace.
        // Mutations must not inspect media or resurrect the RAMFS root.
        if state.binding.active() { return READ_ONLY; }
        match legacy_route(path) {
            Ok((RAMFS, target)) => {
                #[cfg(os_ramfs_conditional)]
                if let Some(want) = _expected {
                    let status = unsafe { os_vfs_provider_replace_current_v1(
                        target.as_ptr(), target.len() as u32, &want, bytes, bytes_len) };
                    #[cfg(os_ramfs_notify)]
                    if status == OK { state.watch.committed(target, false); }
                    return status;
                }
                #[cfg(os_ramfs_notify)]
                {
                    let result = unsafe { os_vfs_provider_atomic_write_result_v1(
                        mode, target.as_ptr(), target.len() as u32, bytes, bytes_len) };
                    if result.status == OK { state.watch.committed(target, result.created == 1); }
                    result.status
                }
                #[cfg(not(os_ramfs_notify))]
                unsafe {
                    os_vfs_provider_atomic_write_v1(mode, target.as_ptr(), target.len() as u32,
                                                     bytes, bytes_len)
                }
            },
            Ok(_) => READ_ONLY,
            Err(rc) => rc,
        }
    });
    // On the supported serialized BSP path, keep dispatch held until the
    // filesystem commit, notification and VFS lock release have all finished.
    #[cfg(os_ramfs_notify)]
    { vfs_ramfs_watch::guarded(write).unwrap_or(BUSY) }
    #[cfg(not(os_ramfs_notify))]
    { write() }
}

unsafe extern "C" {
    #[cfg(os_ramfs_delete_notify)]
    fn os_vfs_provider_remove_current_v1(path: *const u8, len: u32, expected: *const FileStamp) -> i32;
}

/// # Safety
/// The trusted kernel caller holds VFS and supplies valid readable inputs.
#[cfg(os_ramfs_delete_notify)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_remove_ramfs_if_current_v1(
    owner: u64, path: *const u8, len: u32, expected: *const FileStamp,
) -> i32 {
    if owner == 0 || !unsafe { os_scheduler_service_context_v1() } { return INVALID; }
    let Some(want) = (unsafe { FileStamp::read(expected) }) else { return INVALID; };
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    let check = ramfs_file_path(path);
    if check != OK { return check; }
    vfs_ramfs_watch::guarded(|| with_state(|state| {
        // Do not traverse a bound namespace or attempt any other provider.
        if state.binding.active() { return READ_ONLY; }
        if !unsafe { os_vfs_root_ready_v1() } { return UNAVAILABLE; }
        let status = unsafe { os_vfs_provider_remove_current_v1(path.as_ptr(), len, &want) };
        if status == OK { state.watch.removed(path); }
        status
    })).unwrap_or(BUSY)
}

/// # Safety
/// The trusted console service holds a VFS module reference and both path
/// spans are valid and immutable for this call.
#[cfg(os_ramfs_rename)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_rename_ramfs_noreplace_v1(
    owner: u64, from: *const u8, from_len: u32, to: *const u8, to_len: u32,
) -> i32 {
    unsafe { rename_ramfs(false, owner, from, from_len, to, to_len) }
}

/// # Safety
/// Trusted console service with a VFS reference and valid path spans.
#[cfg(os_ramfs_rename)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_rename_ramfs_replace_v1(
    owner: u64, from: *const u8, from_len: u32, to: *const u8, to_len: u32,
) -> i32 {
    unsafe { rename_ramfs(true, owner, from, from_len, to, to_len) }
}

#[cfg(os_ramfs_rename)]
unsafe fn rename_ramfs(replace: bool, owner: u64, from: *const u8, from_len: u32,
                       to: *const u8, to_len: u32) -> i32 {
    if owner == 0 || !unsafe { os_scheduler_service_context_v1() } { return INVALID; }
    let Some(from) = (unsafe { absolute_path(from, from_len) }) else { return INVALID; };
    let Some(to) = (unsafe { absolute_path(to, to_len) }) else { return INVALID; };
    for path in [from, to] {
        let status = ramfs_file_path(path);
        if status != OK { return status; }
    }
    let rename = || with_state(|state| {
        // A latched trial root protects the namespace even after its
        // provider/lease dies. Do not resolve through it or try another FS.
        if state.binding.active() { return READ_ONLY; }
        if !unsafe { os_vfs_root_ready_v1() } { return UNAVAILABLE; }
        let provider = if replace { os_vfs_provider_rename_replace_v1 }
                       else { os_vfs_provider_rename_noreplace_v1 };
        let status = unsafe { provider(from.as_ptr(), from_len, to.as_ptr(), to_len) };
        // Only the successful locked RAMFS transaction warrants this hint.
        // A withdrawn source or publication failure cannot undo the commit
        // or turn it into a failed rename. Each watch has its own revision.
        #[cfg(os_ramfs_notify)]
        if status == OK { state.watch.renamed(from, to); }
        status
    });
    // Do not let a woken worker run before the VFS lock is released.
    #[cfg(os_ramfs_notify)]
    { vfs_ramfs_watch::guarded(rename).unwrap_or(BUSY) }
    #[cfg(not(os_ramfs_notify))]
    { rename() }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_read_v1(
    owner: u64, token: u64, offset: u64, dst: *mut c_void, len: u32, got: *mut u32,
) -> i32 {
    if !valid_out(got) || (len != 0 && dst.is_null()) { return INVALID; }
    if len as usize > BYTES_MAX { return RANGE; }
    with_state(|state| {
        let slot = match Slot::find(&mut state.slots, owner, token, true) { Ok(slot) => slot, Err(e) => return e };
        let bytes = match slot.window(offset, len, #[cfg(os_vfs_ext4_data)] &state.data,
                                     #[cfg(os_ramfs_pages)] &state.pages) {
            Ok(bytes) => bytes, Err(e) => return e,
        };
        if !bytes.is_empty() {
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast::<u8>(), bytes.len()); }
        }
        unsafe { got.write(bytes.len() as u32); }
        OK
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_close_v1(owner: u64, token: u64) -> i32 {
    with_state(|state| match Slot::find(&mut state.slots, owner, token, true) {
        Ok(slot) => {
            #[cfg(os_vfs_ext4_data)]
            if slot.data_len != 0 { state.data.fill(0); }
            slot.close(#[cfg(os_ramfs_pages)] &mut state.pages)
        }
        Err(e) => e,
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_stat_snapshot_v1(owner: u64, token: u64, out: *mut Stat) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Stat::EMPTY); }
    with_state(|state| {
        let slot = match Slot::find(&mut state.slots, owner, token, true) { Ok(slot) => slot, Err(e) => return e };
        unsafe { out.write(Stat { size: slot.size(), backend: slot.backend, unix: slot.unix }); }
        OK
    })
}
