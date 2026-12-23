// Trusted serialized VFS callers only; no generic route, disk or loader.
use super::{capture_snapshot, os_vfs_provider_snapshot_v1, with_state, Slot, State, OWNER, RAMFS, STALE};
use super::vfs_read_abi::{absolute_path, canonical, valid_out, INVALID, IO, OK, RANGE};

const TRANSFER: usize = 64;
const END: i32 = 1;

#[repr(C)]
pub struct Fd { generation: u64 }
#[repr(C)]
pub struct Opened { fd: Fd, size: u32, reserved: u32 }
#[repr(C)]
pub struct Read { status: i32, bytes: u32, data: [u8; TRANSFER] }
const _: () = assert!(core::mem::size_of::<Fd>() == 8 &&
                     core::mem::size_of::<Opened>() == 16 && core::mem::size_of::<Read>() == 72);

fn find(state: &mut State, owner: u64, fd: Fd) -> Result<&mut Slot, i32> {
    if owner == 0 || fd.generation == 0 { return Err(INVALID); }
    let slot = state.slots.iter_mut().find(|s| s.token == fd.generation && s.cursor.is_some()).ok_or(STALE)?;
    if slot.owner != owner { return Err(OWNER); }
    if slot.backend != RAMFS { return Err(IO); }
    Ok(slot)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_ramfs_fd_open_v1(owner: u64, path: *const u8, len: u32, out: *mut Opened) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Opened { fd: Fd { generation: 0 }, size: 0, reserved: 0 }); }
    if owner == 0 { return INVALID; }
    let Some(path) = (unsafe { absolute_path(path, len) }) else { return INVALID; };
    if !canonical(path) || matches!(path, b"/mnt" | b"/mnt/data") ||
        path.starts_with(b"/mnt/data/") {
        return INVALID;
    }
    with_state(|state| {
        let slot = match capture_snapshot(&mut state.slots, &mut state.issued, owner, RAMFS,
            |file, _| unsafe { os_vfs_provider_snapshot_v1(RAMFS, path.as_ptr(), len, file) }) {
            Ok(slot) => slot, Err(e) => return e,
        };
        slot.cursor = Some(0);
        unsafe { out.write(Opened { fd: Fd { generation: slot.token }, size: slot.file.len, reserved: 0 }); }
        OK
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_ramfs_fd_read_v1(owner: u64, fd: Fd, len: u32) -> Read {
    let mut out = Read { status: OK, bytes: 0, data: [0; TRANSFER] };
    if !(1..=TRANSFER as u32).contains(&len) { out.status = RANGE; return out; }
    out.status = with_state(|state| {
        let slot = match find(state, owner, fd) { Ok(slot) => slot, Err(e) => return e };
        let Some(offset) = slot.cursor else { return STALE; };
        let bytes = match slot.window(u64::from(offset), len) { Ok(bytes) => bytes, Err(e) => return e };
        if bytes.is_empty() { return END; }
        let Some(dst) = out.data.get_mut(..bytes.len()) else { return IO; };
        dst.copy_from_slice(bytes);
        out.bytes = dst.len() as u32;
        // offset and returned length together are bounded by the file size.
        slot.cursor = Some(offset + out.bytes);
        OK
    });
    out
}

#[unsafe(no_mangle)]
pub extern "C" fn os_ramfs_fd_close_v1(owner: u64, fd: Fd) -> i32 {
    with_state(|state| match find(state, owner, fd) {
        Ok(slot) => { *slot = Slot::EMPTY; OK }
        Err(e) => e,
    })
}
