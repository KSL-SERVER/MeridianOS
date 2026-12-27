// Optional deployment-only source for the existing private callback.
// No service or login request can choose the callback or update its scope.
use super::{os_installed_init_source_open_v1, os_process_command_ipc_policy_v1};
use crate::process_init::{COMMAND, PINS};
use core::sync::atomic::{AtomicU8, Ordering};

extern "C" {
    static os_installed_root_slot_v1: [u8; 256];
    static os_installed_command_scope_v1: [u8; 320];
}

const fn generation(text: &str) -> u64 {
    let d = text.as_bytes();
    assert!(!d.is_empty() && d.len() <= 20 && d[0] != b'0');
    let mut n = 0u64;
    let mut i = 0;
    while i < d.len() {
        assert!(d[i].is_ascii_digit());
        let digit = (d[i] - b'0') as u64;
        // Reject before arithmetic, including optimized builds without
        // overflow checks. A wrapped value must never alias an approval.
        assert!(n <= (u64::MAX - digit) / 10);
        n = n * 10 + digit;
        i += 1;
    }
    n
}
const CURRENT: u64 = generation(env!("MRD_COMMAND_GENERATION_V1"));
const PROFILE: u8 = cfg!(os_installed_output) as u8 | ((cfg!(os_installed_command_trace) as u8) << 1);

fn scope() -> &'static [u8; 320] {
    // SAFETY: a fixed-size read-only object in this deployment, never
    // a pointer borrowed from a file, a caller or the candidate volume.
    unsafe { &os_installed_command_scope_v1 }
}

fn word(p: &[u8; 320], offset: usize) -> u64 {
    let mut bytes = [0; 8];
    for (out, byte) in bytes.iter_mut().zip(p.iter().skip(offset)) { *out = *byte; }
    u64::from_le_bytes(bytes)
}

fn volumes(p: &[u8; 320]) -> bool {
    let ids = &p[64..128];
    for (n, id) in ids.chunks_exact(16).enumerate() {
        let empty = id.iter().all(|&b| b == 0);
        if p[9] == 1 && n >= 2 {
            if !empty { return false; }
        } else if empty || id.iter().all(|&b| b == 0xff) ||
            ids.chunks_exact(16).take(n).any(|prev| prev.iter().zip(id).all(|(a,b)| a == b)) {
            return false;
        }
    }
    true
}

// The deployment entry has already validated the resident D-029 record
// and checked MRDSYS. Bind to that layout and every volume, not a disk
// number. No self-reference to the PE or its manifest.
fn matches_build(p: &[u8; 320], root: &[u8; 256]) -> bool {
    if !p.iter().zip(b"MRDCMD1\0").all(|(a,b)| a == b) || p[8] != 1 ||
        !matches!(p[9], 1 | 2) || p[9] != root[15] || p[10] != 1 || p[11] != PROFILE ||
        p[12..16].iter().any(|&x| x != 0) || word(p, 16) != CURRENT ||
        [24,32,40,48].into_iter().any(|i| word(p, i) == 0) ||
        !volumes(p) || !p[64..128].iter().zip(&root[192..]).all(|(a,b)| a == b) { return false; }
    let ids = word(p, 56);
    if !(1000..u32::MAX).contains(&(ids as u32)) ||
       !(1000..u32::MAX).contains(&((ids >> 32) as u32)) { return false; }
    let mut hashes = p[128..].chunks_exact(32);
    PINS.iter().map(|(_,d)| d).chain([&COMMAND]).all(|pin|
        hashes.next().is_some_and(|h| h.iter().zip(pin).all(|(a,b)| a == b)))
}

const FRESH: u8 = 0;
const INSTALLING: u8 = 1;
const REGISTERED: u8 = 2;
const FAILED: u8 = 3;
static PHASE: AtomicU8 = AtomicU8::new(FRESH);

extern "C" fn allow(session: u64, view: u64) -> bool {
    PHASE.load(Ordering::Acquire) == REGISTERED &&
        session == word(scope(), 24) && view == word(scope(), 32)
}

// Defense in depth: a session ordinal is unique only within one boot.
// Compare the already redeemed subject, not the username or any secret.
pub(super) fn matches_account(creation: u64, revision: u64, uid: u32, gid: u32) -> bool {
    let p = scope();
    PHASE.load(Ordering::Acquire) == REGISTERED &&
        creation == word(p, 40) && revision == word(p, 48) &&
        (u64::from(uid) | u64::from(gid) << 32) == word(p, 56)
}

#[no_mangle]
pub extern "C" fn os_installed_command_register_v1() -> bool {
    if !unsafe { crate::os_scheduler_service_context_v1() } { return false; }
    // One attempt before publication. An unexpected nested or duplicate
    // attempt must not leave an eligible source on the boot path.
    if PHASE.compare_exchange(FRESH, INSTALLING, Ordering::AcqRel, Ordering::Acquire).is_err() ||
        !unsafe { os_installed_init_source_open_v1() } ||
        !matches_build(scope(), unsafe { &os_installed_root_slot_v1 }) ||
        !unsafe { os_process_command_ipc_policy_v1(Some(allow)) && os_installed_init_source_open_v1() } ||
        PHASE.compare_exchange(INSTALLING, REGISTERED, Ordering::AcqRel, Ordering::Acquire).is_err() {
        PHASE.store(FAILED, Ordering::Release);
        return false;
    }
    true
}
