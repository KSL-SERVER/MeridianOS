// Bounded directory snapshots. No new mount objects or on-disk format.
use super::*;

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
}

impl Slot {
    pub(super) const EMPTY: Self = Self { owner: 0, token: 0, contents: DirCapture::EMPTY };
}

unsafe extern "C" {
    fn os_vfs_provider_directory_v1(backend: u32, path: *const u8, len: u32, out: *mut DirCapture) -> i32;
}

fn capture(state: &mut State, owner: u64, backend: u32, path: &[u8], out: *mut DirOpened) -> i32 {
    let Some(slot) = state.dirs.iter_mut().find(|slot| slot.token == 0) else { return FULL; };
    let Some(next) = state.issued.checked_add(1) else { return FULL; };
    let rc = unsafe { os_vfs_provider_directory_v1(backend, path.as_ptr(), path.len() as u32, &mut slot.contents) };
    if rc != OK || slot.contents.count as usize > DIR_ENTRIES || !slot.contents.valid() {
        let oversized = slot.contents.count as usize > DIR_ENTRIES;
        *slot = Slot::EMPTY;
        return if rc != OK { rc } else if oversized { FULL } else { IO };
    }
    slot.owner = owner;
    slot.token = next;
    state.issued = next;
    unsafe { out.write(DirOpened { token: next, count: slot.contents.count, backend }); }
    OK
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_dir_v1(
    owner: u64, backend: u32, path: *const u8, len: u32, out: *mut DirOpened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(DirOpened::EMPTY); }
    if owner == 0 || !matches!(backend, RAMFS | DATA) { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    with_state(|state| capture(state, owner, backend, path, out))
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_dir_path_v1(
    owner: u64, path: *const u8, len: u32, out: *mut DirOpened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(DirOpened::EMPTY); }
    if owner == 0 { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    if !canonical(path) { return INVALID; }
    with_state(|state| {
        if state.binding.active() { return vfs_trial::bound_dir_status(state); }
        match legacy_route(state, path) {
            Ok((backend, path)) => capture(state, owner, backend, path, out),
            Err(IS_DIR) => UNSUPPORTED, // /mnt is a synthetic routing anchor
            Err(rc) => rc,
        }
    })
}

fn resolve(state: &mut State, owner: u64, token: u64) -> Result<&mut Slot, i32> {
    if owner == 0 || token == 0 { return Err(INVALID); }
    let slot = state.dirs.iter_mut().find(|slot| slot.token == token).ok_or(STALE)?;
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
        let (rc, slot) = match resolve(state, owner, token) {
            Ok(slot) => (OK, slot),
            Err(rc) => return rc,
        };
        if index == slot.contents.count { return END; }
        if index > slot.contents.count { return RANGE; }
        let Some(entry) = slot.contents.entries.get(index as usize) else { return IO; };
        unsafe { out.write(*entry); }
        rc
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_close_dir_v1(owner: u64, token: u64) -> i32 {
    with_state(|state| match resolve(state, owner, token) {
        Ok(slot) => { *slot = Slot::EMPTY; OK }
        Err(rc) => rc,
    })
}
