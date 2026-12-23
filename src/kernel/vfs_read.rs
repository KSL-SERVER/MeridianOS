#![no_std]

use core::{cell::UnsafeCell, ffi::c_void, sync::atomic::{AtomicBool, Ordering}};
#[allow(dead_code)]
mod vfs_read_abi;
use vfs_read_abi::*;

const READ_ONLY: i32 = -2;
const RANGE: i32 = -8;
const FULL: i32 = -9;
const STALE: i32 = -10;
const OWNER: i32 = -11;
const HANDLES: usize = 8;

#[repr(C)]
pub struct Opened {
    token: u64,
    size: u32,
    reserved: u32,
}

struct Slot {
    token: u64,
    owner: u64,
    file: Snapshot,
}

impl Slot {
    const EMPTY: Self = Self { token: 0, owner: 0, file: Snapshot::EMPTY };
}

struct State {
    issued: u64,
    slots: [Slot; HANDLES],
}

impl State {
    fn find(&mut self, owner: u64, token: u64) -> Result<&mut Slot, i32> {
        if token == 0 || owner == 0 { return Err(INVALID); }
        let slot = self.slots.iter_mut().find(|s| s.token == token).ok_or(STALE)?;
        if slot.owner != owner { return Err(OWNER); }
        Ok(slot)
    }
}

struct Cell(UnsafeCell<State>);
// LOCK owns the only access to this global. APIs still share the same
// serialized context as the module registry and filesystem backends.
unsafe impl Sync for Cell {}
static STATE: Cell = Cell(UnsafeCell::new(State { issued: 0, slots: [const { Slot::EMPTY }; HANDLES] }));
static LOCK: AtomicBool = AtomicBool::new(false);

fn with_state(f: impl FnOnce(&mut State) -> i32) -> i32 {
    if LOCK.swap(true, Ordering::Acquire) { return BUSY; }
    let rc = f(unsafe { &mut *STATE.0.get() });
    LOCK.store(false, Ordering::Release);
    rc
}

unsafe extern "C" {
    fn os_vfs_provider_snapshot_v1(backend: u32, path: *const u8, len: u32, file: *mut Snapshot) -> i32;
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_reset_v1() {
    // Registry callbacks are serialized with all VFS callers. Keep the
    // issuance counter across stops; fail closed rather than wrap.
    let _ = with_state(|state| {
        for slot in &mut state.slots { *slot = Slot::EMPTY; }
        OK
    });
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_v1(
    owner: u64, backend: u32, flags: u32, path: *const u8, len: u32, out: *mut Opened,
) -> i32 {
    if owner == 0 || !matches!(backend, 1 | 2) || !valid_out(out) { return INVALID; }
    if matches!(flags, 2 | 3) { return READ_ONLY; }
    if flags != 1 || unsafe { absolute_path(path, len) }.is_none() { return INVALID; }
    with_state(|state| {
        let Some(slot) = state.slots.iter_mut().find(|s| s.token == 0) else { return FULL; };
        let Some(token) = state.issued.checked_add(1) else { return FULL; };
        let rc = unsafe { os_vfs_provider_snapshot_v1(backend, path, len, &mut slot.file) };
        if rc != OK || slot.file.len as usize > BYTES_MAX {
            slot.file = Snapshot::EMPTY;
            return if rc == OK { IO } else { rc };
        }
        slot.owner = owner;
        slot.token = token;
        state.issued = token;
        unsafe { out.write(Opened { token, size: slot.file.len, reserved: 0 }); }
        OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_read_v1(
    owner: u64, token: u64, offset: u64, dst: *mut c_void, len: u32, got: *mut u32,
) -> i32 {
    if !valid_out(got) || (len != 0 && dst.is_null()) { return INVALID; }
    if len as usize > BYTES_MAX { return RANGE; }
    with_state(|state| {
        let slot = match state.find(owner, token) { Ok(slot) => slot, Err(e) => return e };
        let size = slot.file.len as u64;
        if offset > size { return RANGE; }
        let n = u64::from(len).min(size - offset) as usize;
        if n != 0 {
            let start = offset as usize;
            let Some(bytes) = slot.file.bytes.get(start..start + n) else { return IO; };
            unsafe { core::ptr::copy_nonoverlapping(bytes.as_ptr(), dst.cast::<u8>(), n); }
        }
        unsafe { got.write(n as u32); }
        OK
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_close_v1(owner: u64, token: u64) -> i32 {
    with_state(|state| match state.find(owner, token) {
        Ok(slot) => { *slot = Slot::EMPTY; OK }
        Err(e) => e,
    })
}
