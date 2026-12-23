// Bounded pre-commit root candidate. No boot policy or mount tree here.
use super::*;

const TRIAL_PATH_MAX: usize = 256;
const MISMATCH: i32 = -17;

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
}

impl Trial {
    pub(super) const EMPTY: Self = Self {
        owner: 0, token: 0, lengths: [0; 2],
        paths: [[0; TRIAL_PATH_MAX]; 2], files: [const { Snapshot::EMPTY }; 2],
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

type Fill = unsafe extern "C" fn(*const Request, *mut Snapshot) -> i32;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_vfs_select_trial_impl_v1(
    req: *const Request, token: *mut u64, fill: Option<Fill>,
) -> i32 {
    if !valid_out(token) { return INVALID; }
    unsafe { token.write(0); }
    if !valid_out(req.cast_mut()) { return INVALID; }
    let request = unsafe { &*req };
    if request.owner == 0 || request.reserved != 0 ||
        request.partuuid.is_null() || request.partuuid_len != 36 { return INVALID; }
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
        if state.trial.token != request.previous { return STALE; }
        if state.trial.token != 0 && state.trial.owner != request.owner { return OWNER; }
        let Some(next) = state.issued.checked_add(1) else { return FULL; };
        let mut candidate = Trial::EMPTY;
        let status = unsafe { fill(req, candidate.files.as_mut_ptr()) };
        if status != OK { return status; }
        for (((file, dst), used), (path, known)) in candidate.files.iter().zip(&mut candidate.paths)
            .zip(&mut candidate.lengths).zip(paths.into_iter().zip(expected)) {
            let Some(bytes) = file.bytes.get(..file.len as usize) else { return IO; };
            if !same(bytes, known) { return MISMATCH; }
            let Some(target) = dst.get_mut(..path.len()) else { return INVALID; };
            target.copy_from_slice(path);
            *used = path.len();
        }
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
        let file = state.trial.paths.iter().zip(&state.trial.lengths).zip(&state.trial.files)
            .find(|((p,n),_)| p.get(..**n).is_some_and(|cached| same(cached, path)));
        let Some((_, file)) = file else { return NOT_FOUND; };
        let Some(bytes) = file.bytes.get(..file.len as usize) else { return IO; };
        publish_snapshot(&mut state.slots, &mut state.issued, owner, out, |dst| dst.set(bytes))
    })
}

#[unsafe(no_mangle)]
pub extern "C" fn os_vfs_clear_trial_v1(owner: u64, trial: u64) -> i32 {
    with_state(|state| {
        let status = state.trial.require(owner, trial);
        if status == OK { state.trial = Trial::EMPTY; }
        status
    })
}
