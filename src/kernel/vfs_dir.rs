// Bounded directory snapshots. No new mount objects or on-disk format.
use super::*;
#[cfg(os_ramfs_dir_fds)]
mod ramfs_dir_fd;

const END: i32 = 1;
const UNSUPPORTED: i32 = -14;
pub(super) const HANDLES: usize = 4;

#[repr(C)]
pub struct DirOpened {
    token: u64,
    count: u32,
    backend: u32,
}

impl DirOpened {
    const EMPTY: Self = Self { token: 0, count: 0, backend: 0 };
}

pub(super) struct Slot {
    owner: u64,
    token: u64,
    contents: DirCapture,
    #[cfg(os_ramfs_dir_fds)]
    cursor: Option<u32>,
}

impl Slot {
    pub(super) const EMPTY: Self = Self {
        owner: 0, token: 0, contents: DirCapture::EMPTY,
        #[cfg(os_ramfs_dir_fds)]
        cursor: None,
    };

    fn positional(&self) -> bool {
        #[cfg(os_ramfs_dir_fds)]
        { self.cursor.is_none() }
        #[cfg(not(os_ramfs_dir_fds))]
        { true }
    }

    fn entry(&self, index: u32) -> Result<DirEntry, i32> {
        if index == self.contents.count { return Err(END); }
        if index > self.contents.count { return Err(RANGE); }
        self.contents.entries.get(index as usize).copied().ok_or(IO)
    }
}

unsafe extern "C" {
    fn os_vfs_provider_directory_v1(backend: u32, path: *const u8, len: u32, out: *mut DirCapture) -> i32;
}

fn capture(state: &mut State, owner: u64, backend: u32, out: *mut DirOpened,
           fill: impl FnOnce(&mut DirCapture) -> i32) -> i32 {
    let slot = match fill_slot(state, owner, fill) { Ok(slot) => slot, Err(rc) => return rc };
    unsafe { out.write(DirOpened { token: slot.token, count: slot.contents.count, backend }); }
    OK
}

// Existing snapshot pool is the sole owner of all directory records. The
// caller retains the VFS lock until the final mode/descriptor is published.
fn fill_slot(state: &mut State, owner: u64,
             fill: impl FnOnce(&mut DirCapture) -> i32) -> Result<&mut Slot, i32> {
    let slot = state.dirs.iter_mut().find(|slot| slot.token == 0).ok_or(FULL)?;
    let next = state.issued.checked_add(1).ok_or(FULL)?;
    let rc = fill(&mut slot.contents);
    if rc != OK || slot.contents.count as usize > DIR_ENTRIES || !slot.contents.valid() {
        let oversized = slot.contents.count as usize > DIR_ENTRIES;
        *slot = Slot::EMPTY;
        return Err(if rc != OK { rc } else if oversized { FULL } else { IO });
    }
    slot.owner = owner;
    slot.token = next;
    state.issued = next;
    Ok(slot)
}

fn legacy_capture(state: &mut State, owner: u64, backend: u32, path: &[u8], out: *mut DirOpened) -> i32 {
    capture(state, owner, backend, out, |dst| unsafe {
        os_vfs_provider_directory_v1(backend, path.as_ptr(), path.len() as u32, dst)
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_dir_v1(
    owner: u64, backend: u32, path: *const u8, len: u32, out: *mut DirOpened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(DirOpened::EMPTY); }
    if owner == 0 || !matches!(backend, RAMFS | DATA) { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    with_state(|state| legacy_capture(state, owner, backend, path, out))
}

#[cfg(os_installed_selection)]
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_installed_dir_v1(
    owner: u64, path: *const u8, len: u32, out: *mut DirOpened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(DirOpened::EMPTY); }
    if owner == 0 { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    if !canonical(path) { return INVALID; }
    installed_capture(|state| capture(state, owner, EXT4, out, |dst| unsafe {
        os_installed_lookup_v1(path.as_ptr(), len, core::ptr::null_mut(), core::ptr::null_mut(), dst)
    }))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_dir_path_v1(
    owner: u64, path: *const u8, len: u32, out: *mut DirOpened,
) -> i32 {
    unsafe { os_vfs_open_dir_path_impl_v1(owner, path, len, out, None) }
}

type DiskDirRead = unsafe extern "C" fn(*const u8, *const u8, *const u8, u32, *mut DirCapture) -> i32;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_dir_path_impl_v1(
    owner: u64, path: *const u8, len: u32, out: *mut DirOpened, read: Option<DiskDirRead>,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(DirOpened::EMPTY); }
    if owner == 0 { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    if !canonical(path) { return INVALID; }
    with_state(|state| {
        if state.binding.active() {
            let (key, uuid) = match vfs_trial::bound_dir_identity(state) {
                Ok(identity) => identity,
                Err(rc) => return rc,
            };
            let Some(read) = read else { return UNSUPPORTED; };
            let rc = capture(state, owner, EXT4, out, |dst| unsafe {
                read(key.as_ptr(), uuid.as_ptr(), path.as_ptr(), path.len() as u32, dst)
            });
            vfs_trial::revoke_on_failure(&mut state.trial, rc);
            return rc;
        }
        match legacy_route(path) {
            Ok((backend, path)) => legacy_capture(state, owner, backend, path, out),
            Err(IS_DIR) => UNSUPPORTED, // /mnt is a synthetic routing anchor
            Err(rc) => rc,
        }
    })
}

fn resolve(state: &mut State, owner: u64, token: u64, positional: bool) -> Result<&mut Slot, i32> {
    if owner == 0 || token == 0 { return Err(INVALID); }
    let slot = state.dirs.iter_mut().find(|slot| slot.token == token && slot.positional() == positional).ok_or(STALE)?;
    if slot.owner != owner { return Err(OWNER); }
    Ok(slot)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_read_dir_entry_v1(
    owner: u64, token: u64, index: u32, out: *mut DirEntry,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(DirEntry::EMPTY); }
    with_state(|state| {
        let slot = match resolve(state, owner, token, true) {
            Ok(slot) => slot, Err(rc) => return rc,
        };
        match slot.entry(index) {
            Ok(entry) => { unsafe { out.write(entry); } OK }
            Err(rc) => rc,
        }
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_close_dir_v1(owner: u64, token: u64) -> i32 {
    with_state(|state| match resolve(state, owner, token, true) {
        Ok(slot) => { *slot = Slot::EMPTY; OK }
        Err(rc) => rc,
    })
}
