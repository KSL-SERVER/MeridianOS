// Private RAMFS-only sequential view over the VFS directory snapshot pool.
use super::{absolute_path, fill_slot, os_vfs_provider_directory_v1, ramfs_fd_path, resolve,
            valid_out, with_state, DirEntry, Slot, INVALID, NAME_MAX, OK, RAMFS, RANGE, STALE};

#[repr(C)]
pub struct Fd { generation: u64 }
#[repr(C)]
pub struct Opened { fd: Fd, count: u32, reserved: u32 }
#[repr(C)]
pub struct Read { status: i32, reserved: u32, entry: DirEntry }
const _: () = assert!(core::mem::size_of::<Fd>() == 8 &&
                     core::mem::size_of::<Opened>() == 16 && core::mem::size_of::<Read>() == 48);

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_dir_fd_open_v1(
    owner: u64, path: *const u8, len: u32, out: *mut Opened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Opened { fd: Fd { generation: 0 }, count: 0, reserved: 0 }); }
    if owner == 0 { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    if !ramfs_fd_path(path) || path == b"/dev" || path.starts_with(b"/dev/") { return INVALID; }
    with_state(|state| {
        let slot = match fill_slot(state, owner,
            |dst| unsafe { os_vfs_provider_directory_v1(RAMFS, path.as_ptr(), len, dst) }) {
            Ok(slot) => slot, Err(rc) => return rc,
        };
        slot.cursor = Some(0);
        unsafe { out.write(Opened {
            fd: Fd { generation: slot.token }, count: slot.contents.count, reserved: 0,
        }); }
        OK
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_ramfs_dir_fd_next_v1(owner: u64, fd: Fd, name_capacity: u32) -> Read {
    let mut result = Read { status: OK, reserved: 0, entry: DirEntry::EMPTY };
    if name_capacity as usize > NAME_MAX { result.status = RANGE; return result; }
    result.status = with_state(|state| {
        let slot = match resolve(state, owner, fd.generation, false) {
            Ok(slot) => slot, Err(rc) => return rc,
        };
        let Some(cursor) = slot.cursor else { return STALE; };
        let entry = match slot.entry(cursor) { Ok(entry) => entry, Err(rc) => return rc };
        if entry.len > name_capacity { return RANGE; }
        result.entry = entry;
        slot.cursor = Some(cursor + 1);  // offset was strictly below the <=32 entry count
        OK
    });
    result
}

#[unsafe(no_mangle)]
pub extern "C" fn os_ramfs_dir_fd_close_v1(owner: u64, fd: Fd) -> i32 {
    with_state(|state| match resolve(state, owner, fd.generation, false) {
        Ok(slot) => { *slot = Slot::EMPTY; OK }
        Err(rc) => rc,
    })
}
