// Bounded pre-commit root candidate. No boot policy or mount tree here.
use super::*;

const TRIAL_PATH_MAX: usize = 256;
const MISMATCH: i32 = -17;
const CONFLICT: i32 = -13;
const UNVERIFIED: i32 = -16;
const UNSUPPORTED: i32 = -14;
const PARTUUID_LEN: usize = 36;
const FS_UUID_LEN: usize = 16;

#[repr(C)]
pub struct Check {
    path: *const u8,
    expected: *const u8,
    path_len: u32,
    expected_len: u32,
}

#[repr(C)]
pub struct Request {
    owner: u64,
    previous: u64,
    partuuid: *const u8,
    partuuid_len: u32,
    reserved: u32,
    checks: [Check; 2],
}

pub(super) struct Trial {
    owner: u64,
    token: u64,
    lengths: [usize; 2],
    paths: [[u8; TRIAL_PATH_MAX]; 2],
    files: [Snapshot; 2],
    unix: [UnixMeta; 2],
    disk_ready: bool,
    partuuid: [u8; PARTUUID_LEN],
    fsuuid: [u8; FS_UUID_LEN],
}

pub(super) struct Binding {
    owner: u64,
    trial: u64,
    token: u64,
}

impl Binding {
    pub(super) const EMPTY: Self = Self { owner: 0, trial: 0, token: 0 };

    pub(super) fn active(&self) -> bool { self.token != 0 }
}

impl Trial {
    pub(super) const EMPTY: Self = Self {
        owner: 0, token: 0, lengths: [0; 2],
        paths: [[0; TRIAL_PATH_MAX]; 2], files: [const { Snapshot::EMPTY }; 2], unix: [UnixMeta::EMPTY; 2],
        disk_ready: false, partuuid: [0; PARTUUID_LEN], fsuuid: [0; FS_UUID_LEN],
    };

    fn require(&self, owner: u64, token: u64) -> i32 {
        if owner == 0 || token == 0 { return INVALID; }
        if self.token != token { return STALE; }
        if self.owner != owner { return OWNER; }
        OK
    }
}

unsafe fn path_bytes<'a>(path: *const u8, len: u32) -> Option<&'a [u8]> {
    if path.is_null() || !(2..=TRIAL_PATH_MAX as u32).contains(&len) { return None; }
    let bytes = unsafe { core::slice::from_raw_parts(path, len as usize) };
    (canonical(bytes) && bytes.iter().all(|b| (b'!'..=b'~').contains(b))).then_some(bytes)
}

fn same(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x == y)
}

type Fill = unsafe extern "C" fn(*const Request, *mut Snapshot, *mut u8, *mut UnixMeta) -> i32;
pub(super) type DiskRead = unsafe extern "C" fn(*const u8, *const u8, *const u8, u32, *mut Snapshot, *mut UnixMeta) -> i32;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_select_trial_impl_v1(
    req: *const Request, token: *mut u64, fill: Option<Fill>,
) -> i32 {
    if !valid_out(token) { return INVALID; }
    unsafe { token.write(0); }
    if !valid_out(req.cast_mut()) { return INVALID; }
    let request = unsafe { &*req };
    if request.owner == 0 || request.reserved != 0 ||
        request.partuuid.is_null() || request.partuuid_len != PARTUUID_LEN as u32 { return INVALID; }
    let mut paths = [&[][..]; 2];
    let mut expected = [&[][..]; 2];
    for ((path, contents), check) in paths.iter_mut().zip(expected.iter_mut()).zip(&request.checks) {
        let Some(bytes) = (unsafe { path_bytes(check.path, check.path_len) }) else { return INVALID; };
        // Require a directory ancestor of each file; the provider then
        // checks traversal and permissions in the existing ext4 profile.
        if !bytes.iter().skip(1).any(|&b| b == b'/') || check.expected.is_null() ||
            !(1..=BYTES_MAX as u32).contains(&check.expected_len) { return INVALID; }
        *path = bytes;
        *contents = unsafe { core::slice::from_raw_parts(check.expected, check.expected_len as usize) };
    }
    if same(paths[0], paths[1]) { return INVALID; }
    let Some(fill) = fill else { return UNAVAILABLE; };
    with_state(|state| {
        if state.binding.active() { return BUSY; }
        if state.trial.token != request.previous { return STALE; }
        if state.trial.token != 0 && state.trial.owner != request.owner { return OWNER; }
        let Some(next) = state.issued.checked_add(1) else { return FULL; };
        let mut candidate = Trial::EMPTY;
        let status = unsafe { fill(req, candidate.files.as_mut_ptr(), candidate.fsuuid.as_mut_ptr(), candidate.unix.as_mut_ptr()) };
        if status != OK { return status; }
        if !candidate.unix.iter().all(UnixMeta::valid_ext4) { return IO; }
        for (((file, dst), used), (path, known)) in candidate.files.iter().zip(&mut candidate.paths)
            .zip(&mut candidate.lengths).zip(paths.into_iter().zip(expected)) {
            let Some(bytes) = file.bytes.get(..file.len as usize) else { return IO; };
            if !same(bytes, known) { return MISMATCH; }
            let Some(target) = dst.get_mut(..path.len()) else { return INVALID; };
            target.copy_from_slice(path);
            *used = path.len();
        }
        if candidate.fsuuid.iter().all(|&b| b == 0) || candidate.fsuuid.iter().all(|&b| b == 255) {
            return UNVERIFIED;
        }
        candidate.partuuid.copy_from_slice(unsafe {
            core::slice::from_raw_parts(request.partuuid, PARTUUID_LEN)
        });
        candidate.disk_ready = true;
        candidate.owner = request.owner;
        candidate.token = next;
        state.trial = candidate;
        state.issued = next;
        unsafe { token.write(next); }
        OK
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_trial_v1(
    owner: u64, trial: u64, flags: u32, path: *const u8, len: u32, out: *mut Opened,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Opened { token: 0, size: 0, reserved: 0 }); }
    if matches!(flags, 2 | 3) { return READ_ONLY; }
    if flags != 1 { return INVALID; }
    let Some(path) = (unsafe { path_bytes(path, len) }) else { return INVALID; };
    with_state(|state| {
        let status = state.trial.require(owner, trial);
        if status != OK { return status; }
        let file = state.trial.paths.iter().zip(&state.trial.lengths)
            .zip(state.trial.files.iter().zip(&state.trial.unix))
            .find(|((p,n),_)| p.get(..**n).is_some_and(|cached| same(cached, path)));
        let Some((_, (file, unix))) = file else { return NOT_FOUND; };
        let Some(bytes) = file.bytes.get(..file.len as usize) else { return IO; };
        publish_snapshot(&mut state.slots, &mut state.issued, owner, EXT4, out, |dst, meta| {
            *meta = *unix;
            dst.set(bytes)
        })
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_clear_trial_v1(owner: u64, trial: u64) -> i32 {
    with_state(|state| {
        let status = state.trial.require(owner, trial);
        if status == OK {
            if state.binding.active() { return BUSY; }
            state.trial = Trial::EMPTY;
        }
        status
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_open_trial_disk_impl_v1(
    owner: u64, trial: u64, flags: u32, path: *const u8, len: u32,
    out: *mut Opened, read: Option<DiskRead>,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(Opened { token: 0, size: 0, reserved: 0 }); }
    if matches!(flags, 2 | 3) { return READ_ONLY; }
    if flags != 1 { return INVALID; }
    let Some(path) = (unsafe { path_bytes(path, len) }) else { return INVALID; };
    let Some(read) = read else { return UNAVAILABLE; };
    with_state(|state| {
        let status = state.trial.require(owner, trial);
        if status != OK { return status; }
        disk_open(state, owner, path, out, read)
    })
}

pub(super) fn revoke_on_failure(trial: &mut Trial, status: i32) {
    if matches!(status, UNVERIFIED | CONFLICT | IO | UNAVAILABLE | MISMATCH) {
        trial.disk_ready = false;
        trial.partuuid = [0; PARTUUID_LEN];
        trial.fsuuid = [0; FS_UUID_LEN];
    }
}

fn disk_open(state: &mut State, owner: u64, path: &[u8], out: *mut Opened, read: DiskRead) -> i32 {
    if !state.trial.disk_ready { return UNVERIFIED; }
    let partuuid = state.trial.partuuid.as_ptr();
    let fsuuid = state.trial.fsuuid.as_ptr();
    let status = publish_snapshot(&mut state.slots, &mut state.issued, owner, EXT4, out, |dst, meta| unsafe {
        read(partuuid, fsuuid, path.as_ptr(), path.len() as u32, dst, meta)
    });
    revoke_on_failure(&mut state.trial, status);
    status
}

pub(super) fn bound_dir_identity(state: &State) -> Result<([u8; PARTUUID_LEN], [u8; FS_UUID_LEN]), i32> {
    if state.binding.trial != state.trial.token || !state.trial.disk_ready { return Err(UNVERIFIED); }
    Ok((state.trial.partuuid, state.trial.fsuuid))
}

pub(super) fn open_bound(state: &mut State, owner: u64, path: &[u8],
                          out: *mut Opened, read: Option<DiskRead>) -> i32 {
    if state.binding.trial != state.trial.token || !state.trial.disk_ready { return UNVERIFIED; }
    // Directory objects are not provided by the bounded file profile.
    if path == b"/" { return UNSUPPORTED; }
    let Some(read) = read else { return UNAVAILABLE; };
    disk_open(state, owner, path, out, read)
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_bind_root_impl_v1(
    owner: u64, trial: u64, out: *mut u64, read: Option<DiskRead>,
) -> i32 {
    if !valid_out(out) { return INVALID; }
    unsafe { out.write(0); }
    let Some(read) = read else { return UNAVAILABLE; };
    with_state(|state| {
        let status = state.trial.require(owner, trial);
        if status != OK { return status; }
        if state.binding.active() { return BUSY; }
        if !state.trial.disk_ready { return UNVERIFIED; }
        let Some(next) = state.issued.checked_add(1) else { return FULL; };
        // Revalidate identity and both known files immediately before the
        // transition. These are two bounded visits, not a disk snapshot.
        let mut verified = Snapshot::EMPTY;
        for ((path, len), cached) in state.trial.paths.iter().zip(&state.trial.lengths).zip(&state.trial.files) {
            let mut meta = UnixMeta::EMPTY;
            let rc = unsafe { read(state.trial.partuuid.as_ptr(), state.trial.fsuuid.as_ptr(),
                                  path.as_ptr(), *len as u32, &mut verified, &mut meta) };
            let status = if rc != OK { rc } else {
                match (verified.bytes.get(..verified.len as usize), cached.bytes.get(..cached.len as usize)) {
                    (Some(actual), Some(expected)) if same(actual, expected) => OK,
                    (Some(_), Some(_)) => MISMATCH,
                    _ => IO,
                }
            };
            if status != OK {
                revoke_on_failure(&mut state.trial, status);
                return status;
            }
        }
        state.binding = Binding { owner, trial, token: next };
        state.issued = next;
        unsafe { out.write(next); }
        OK
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_unbind_root_v1(owner: u64, binding: u64) -> i32 {
    if owner == 0 || binding == 0 { return INVALID; }
    with_state(|state| {
        if state.binding.token != binding { return STALE; }
        if state.binding.owner != owner { return OWNER; }
        state.binding = Binding::EMPTY;
        OK
    })
}
