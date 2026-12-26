// Private service/ledger glue. The non-null stable owner address is only
// matched, never dereferenced or handed to a task. It isn't a credential
// against hostile kernel code. Ordinary waits always use the null owner.
use super::{c_void, spawn, wait, Entry, Guard, Start, Wait, INVALID, RETURNED, SUPERVISOR};

extern "C" {
    fn os_scheduler_process_live_v1(task: u64) -> bool;
}

#[derive(Clone, Copy)]
pub(super) struct Binding {
    pub(super) owner: *const c_void,
    ready: bool,
    stop: bool,
}
impl Binding {
    pub(super) const fn new(owner: *const c_void) -> Self {
        Self { owner, ready: false, stop: false }
    }
}

// Workers can only signal or observe their own still-bound generation.
// No caller-supplied PID, service number or copied receipt is accepted.
#[no_mangle]
pub extern "C" fn os_service_task_ready_v1() -> bool {
    let Some(mut g) = Guard::enter() else { return false; };
    let Some(r) = g.bound() else { return false; };
    if r.service.owner.is_null() || r.service.stop || r.service.ready { return false; }
    r.service.ready = true;
    true
}

#[no_mangle]
pub extern "C" fn os_service_task_stopping_v1() -> bool {
    Guard::enter().is_some_and(|mut g| g.bound().is_some_and(|r| r.service.stop))
}

#[no_mangle]
pub unsafe extern "C" fn os_process_service_spawn_v1(owner: *const c_void, data: *const u8,
                                                      bytes: usize, entry: Option<Entry>) -> Start {
    if owner.is_null() { return Start { pid: 0, status: INVALID, reserved: 0 }; }
    spawn(data, bytes, entry, owner)
}

// 0 wrong context or association, 1 starting, 2 ready, 3 departed (may
// still await off-stack collection). A stop is only a cooperative request.
#[no_mangle]
pub extern "C" fn os_process_service_state_v1(owner: *const c_void, pid: u64, stop: bool) -> u32 {
    let Some(mut g) = Guard::enter() else { return 0; };
    if !g.supervisor || owner.is_null() || pid == 0 { return 0; }
    let Some(r) = g.store().slots.iter_mut().find(|r| r.pid == pid && r.parent == SUPERVISOR &&
                                                  r.owned_by(owner)) else { return 0; };
    // A context switch can occur while the finished callback unwinds
    // the ledger guard, just before the scheduler marks its task EXITED.
    if r.task == 0 || r.reason == RETURNED ||
        !unsafe { os_scheduler_process_live_v1(r.task) } { return 3; }
    r.service.stop |= stop;
    if r.service.ready { 2 } else { 1 }
}

#[no_mangle]
pub extern "C" fn os_process_service_wait_v1(owner: *const c_void, pid: u64) -> Wait {
    if owner.is_null() { return Wait { status: INVALID, reason: 0, value: 0, reserved: 0 }; }
    wait(pid, 0, owner)
}
