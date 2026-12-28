#![no_std]

// Single-BSP ownership of a private process task. Only explicitly admitted
// roles may execute. No process principal or kernel address in a
// caller-visible result. See process.h for the trusted entry contract.
use core::{cell::UnsafeCell, ffi::{c_char, c_void}, mem::size_of};

#[cfg(os_service_tasks)]
mod process_service;
#[cfg(os_native_sessions)]
mod native_sessions;
#[cfg(os_native_streams)]
pub mod native_stream;
#[cfg(os_native_context)]
mod process_native;
#[cfg(os_native_handles)]
mod native_handles;
#[cfg(os_native_handles)]
pub mod native_delivery;
#[cfg(os_native_handles)]
mod native_channel;
#[cfg(os_native_context)]
pub mod native_values;
#[cfg(os_native_context)]
pub mod user_copy;
#[cfg(all(os_native_context, target_arch = "x86_64"))]
#[path = "../arch/x86_64/native_context.rs"]
mod native_arch;
#[cfg(all(os_native_gate, target_arch = "x86_64"))]
#[path = "../arch/x86_64/native_frame.rs"]
pub mod native_frame;
#[cfg(os_installed_init)]
mod process_init;
#[cfg(os_installed_mount_trace)]
mod installed_mount_trace;

#[cfg(os_installed_init)]
const CAPACITY: usize = process_init::PROCESS_SLOTS;
#[cfg(not(os_installed_init))]
const CAPACITY: usize = 4;
const SUPERVISOR: u64 = 0; // Permanent console only, not a process ID.
const OK: u32 = 0;
const CONTEXT: u32 = 1;
const INVALID: u32 = 2;
const LIMIT: u32 = 3;
const IDENTITY: u32 = 4;
const IMAGE: u32 = 5;
const THREAD: u32 = 6;
const PENDING: u32 = 7;
const TIMEOUT: u32 = 8;
const CANCELLED: u32 = 9;
const RETRY: u32 = 10;
const RETURNED: u32 = 1;
const NO_RETURN: u32 = 2;
const PARK_WAKE: u32 = 1;
const PARK_TIMEOUT: u32 = 2;
const PARK_CANCEL: u32 = 3;

type Entry = unsafe extern "C" fn() -> u32;
#[repr(C)]
pub struct Start { pid: u64, status: u32, reserved: u32 }
#[repr(C)]
pub struct Wait { status: u32, reason: u32, value: u32, reserved: u32 }
#[repr(C)]
struct Principal { token: u64, status: u32, reserved: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Space { owner: *const c_void, token: u64 }
#[repr(C)]
struct Created { space: Space, status: u32, reserved: u32 }
const _: () = assert!(size_of::<Start>() == 16 && size_of::<Wait>() == 16 &&
    size_of::<Principal>() == 16 && size_of::<Space>() == 16 && size_of::<Created>() == 24);

extern "C" {
    fn os_thread_current_v1() -> u64;
    fn os_scheduler_service_context_v1() -> bool;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_thread_can_park_v1() -> bool;
    fn os_thread_park_v1(queue: *const c_void, deadline: u64) -> u32;
    fn os_thread_wake_v1(task: u64, queue: *const c_void, cancel: bool) -> bool;
    fn os_scheduler_process_start_v1() -> u64;
    fn os_scheduler_process_collect_v1() -> u64;
    fn os_ipc_register_v1() -> Principal;
    fn os_ipc_retire_v1(principal: u64) -> u32;
    fn os_user_space_create_v1(owner: *const c_void, data: *const u8, bytes: usize) -> Created;
    fn os_user_space_destroy_v1(space: Space) -> bool;
    #[cfg(os_native_context)]
    fn os_user_space_native_start_v1(space: Space, owner: *const c_void, reaper: *const c_void) -> u64;
    #[cfg(os_native_handles)]
    fn os_user_space_native_channel_start_v1(space: Space, owner: *const c_void,
        reaper: *const c_void, lease: native_delivery::Lease) -> u64;
    #[cfg(os_native_streams)]
    fn os_user_space_native_stream_start_v1(space: Space, owner: *const c_void,
        reaper: *const c_void, streams: native_stream::Lease) -> u64;
    #[cfg(os_native_wait_ipc)]
    fn os_user_space_native_pair_start_v1(space: Space, owner: *const c_void,
        reaper: *const c_void, lease: native_delivery::Lease, side: u32) -> u64;
    #[cfg(os_native_gate)]
    fn os_user_space_native_clock_start_v1(space: Space, owner: *const c_void, reaper: *const c_void) -> u64;
    #[cfg(os_native_context)]
    fn os_user_space_native_release_v1(space: Space, reaper: *const c_void) -> bool;
    fn os_panic(why: *const c_char) -> !;
}

#[cold]
fn invariant() -> ! { unsafe { os_panic(c"process ownership lost".as_ptr()) } }

// A nonzero PID owns its slot until a successful wait. A nonzero task
// owns the stack and IPC principal, even after it has stopped running.
// A detached slot with a remaining space token needs a cleanup retry.
#[derive(Clone, Copy)]
struct Record {
    pid: u64, parent: u64, task: u64, principal: u64, space: u64,
    entry: Option<Entry>, reason: u32, value: u32,
    #[cfg(os_native_context)]
    native_bytes: u32, // zero unless the v1 record was committed to this space
    #[cfg(os_installed_init)]
    initial: bool,
    #[cfg(os_installed_init)]
    worker: u32, // fixed MRDSYS role, never selected by argv
    #[cfg(all(os_installed_init, os_native_streams))]
    shell: bool, // separate ordinary session, never a service role
    #[cfg(os_installed_command)]
    command: bool, // explicit child, not the session leader or a service
    #[cfg(os_native_gate)]
    clock: bool, // explicit admission, never inferred from a name, ELF or callback
    #[cfg(os_native_wait_diag)]
    family: process_native::family::Family,
    #[cfg(os_native_gate)]
    usage: process_native::Usage,
    #[cfg(os_native_clock_fx)]
    fx_window: process_native::FxWindow,
    #[cfg(os_service_tasks)]
    service: process_service::Binding,
}
impl Record {
    #[cfg(os_native_gate)]
    fn executable(&self) -> bool {
        #[cfg(os_native_wait_diag)]
        if self.family.role.is_program() { return true; }
        #[cfg(os_installed_init)]
        if self.initial || self.worker != 0 { return true; }
        #[cfg(all(os_installed_init, os_native_streams))]
        if self.shell { return true; }
        #[cfg(os_installed_command)]
        if self.command { return true; }
        self.clock
    }
    fn owned_by(&self, owner: *const c_void) -> bool {
        #[cfg(os_service_tasks)]
        { self.service.owner == owner }
        #[cfg(not(os_service_tasks))]
        { owner.is_null() }
    }
}
const EMPTY: Record = Record {
    pid: 0, parent: 0, task: 0, principal: 0, space: 0, entry: None, reason: 0, value: 0,
    #[cfg(os_native_context)]
    native_bytes: 0,
    #[cfg(os_installed_init)]
    initial: false,
    #[cfg(os_installed_init)]
    worker: 0,
    #[cfg(all(os_installed_init, os_native_streams))]
    shell: false,
    #[cfg(os_installed_command)]
    command: false,
    #[cfg(os_native_gate)]
    clock: false,
    #[cfg(os_native_wait_diag)]
    family: process_native::family::Family::EMPTY,
    #[cfg(os_native_gate)]
    usage: process_native::Usage::EMPTY,
    #[cfg(os_native_clock_fx)]
    fx_window: process_native::FxWindow::EMPTY,
    #[cfg(os_service_tasks)]
    service: process_service::Binding::new(core::ptr::null()),
};
struct Store {
    issued: u64, slots: [Record; CAPACITY],
    #[cfg(os_installed_init)]
    first: process_init::Ledger,
    #[cfg(os_native_sessions)]
    sessions: native_sessions::Ledger,
    #[cfg(os_native_context)]
    scratch: process_native::Scratch,
    #[cfg(os_native_handles)]
    handles: native_handles::Ledger,
}
struct Bsp(UnsafeCell<Store>);
// SAFETY: one guarded BSP thread at a time. No IRQ/NMI accesses these
// records. No Store reference crosses park, dispatch or a task entry.
unsafe impl Sync for Bsp {}
static BSP: Bsp = Bsp(UnsafeCell::new(Store {
    issued: 0, slots: [EMPTY; CAPACITY],
    #[cfg(os_installed_init)]
    first: process_init::Ledger::EMPTY,
    #[cfg(os_native_sessions)]
    sessions: native_sessions::Ledger::new(),
    #[cfg(os_native_context)]
    scratch: process_native::Scratch::empty(),
    #[cfg(os_native_handles)]
    handles: native_handles::Ledger::new(),
}));
// Stable, non-borrowed queue/staging identities, never dereferenced. A
// native task receives a separate private owner on publication. Slot reuse
// requires prior space destruction and a completed parent wait.
static KEYS: [u8; CAPACITY] = [0; CAPACITY];
fn key(index: usize) -> *const c_void { KEYS.as_ptr().wrapping_add(index).cast() }

// Only the ledger's detached cleanup path can present this identity. It
// never goes to staging, the scheduler, a continuation or a wait result.
#[cfg(os_native_context)]
fn reaper(index: usize) -> *const c_void {
    static REAPERS: [u8; CAPACITY] = [2; CAPACITY];
    REAPERS.as_ptr().wrapping_add(index).cast()
}

struct Guard { supervisor: bool, task: u64 }
impl Guard {
    fn enter() -> Option<Self> {
        unsafe {
            let supervisor = os_scheduler_service_context_v1();
            let task = os_thread_current_v1();
            if task == 0 || !os_preempt_disable_v1() { return None; }
            let guard = Self { supervisor, task };
            // In particular, no recursion while another guard owns Store.
            os_thread_can_park_v1().then_some(guard)
        }
    }
    fn store(&mut self) -> &mut Store { unsafe { &mut *BSP.0.get() } }
    fn bound(&mut self) -> Option<&mut Record> {
        let task = self.task;
        self.store().slots.iter_mut().find(|r| r.task == task)
    }
    fn caller(&mut self) -> Option<u64> {
        if self.supervisor { Some(SUPERVISOR) } else { self.bound().map(|r| r.pid) }
    }
}
impl Drop for Guard {
    fn drop(&mut self) {
        if !unsafe { os_preempt_enable_v1() } { invariant(); }
    }
}

fn retire(principal: u64) {
    if unsafe { os_ipc_retire_v1(principal) } != OK { invariant(); }
}
fn release(index: usize, r: &mut Record) -> bool {
    if r.space == 0 { return true; }
    if r.task != 0 || r.principal != 0 { return false; }
    let ordinary = || unsafe { os_user_space_destroy_v1(Space { owner: key(index), token: r.space }) };
    #[cfg(not(os_native_context))]
    let released = ordinary();
    #[cfg(os_native_context)]
    let released = if r.native_bytes == 0 { ordinary() } else {
        unsafe { os_user_space_native_release_v1(process_native::sealed(index, r.space), reaper(index)) }
    };
    if !released { return false; }
    r.space = 0;
    true
}

#[no_mangle]
pub extern "C" fn os_process_current_v1() -> u64 {
    Guard::enter().and_then(|mut g| g.caller()).unwrap_or(0)
}

// SAFETY: immutable kernel span (user_space.h), permanent trusted kernel
// entry. No reference to this span is stored or passed to the new task.
#[no_mangle]
pub unsafe extern "C" fn os_process_spawn_v1(data: *const u8, bytes: usize,
                                             entry: Option<Entry>) -> Start {
    spawn(data, bytes, entry, core::ptr::null())
}

unsafe fn spawn(data: *const u8, bytes: usize, entry: Option<Entry>, owner: *const c_void) -> Start {
    create(data, bytes, entry, owner, #[cfg(os_native_context)] None)
}

unsafe fn create(data: *const u8, bytes: usize, entry: Option<Entry>, owner: *const c_void,
                 #[cfg(os_native_context)] input: Option<process_native::Input>) -> Start {
    let Some(mut g) = Guard::enter() else { return Start { pid: 0, status: CONTEXT, reserved: 0 }; };
    create_locked(&mut g, data, bytes, entry, owner, #[cfg(os_native_context)] input,
                  #[cfg(os_native_streams)] native_stream::Lease::NONE)
}

// The same guard covers the caller's authorization, all fallible staging
// and publication. No user pointer or ledger borrow can cross this call.
// Only a validated session constructor supplies a nonempty stream lease.
// A built-in, service, ordinary preparation or channel cannot opt itself in.
unsafe fn create_locked(g: &mut Guard, data: *const u8, bytes: usize, entry: Option<Entry>,
                        owner: *const c_void, #[cfg(os_native_context)] input: Option<process_native::Input>,
                        #[cfg(os_native_streams)] streams: native_stream::Lease) -> Start {
    let err = |status| Start { pid: 0, status, reserved: 0 };
    let Some(parent) = g.caller() else { return err(CONTEXT); };
    if !owner.is_null() && !g.supervisor { return err(CONTEXT); }
    if entry.is_none() || data.is_null() || bytes == 0 { return err(INVALID); }
    #[cfg(os_native_gate)]
    let clock = input.as_ref().is_some_and(|v| v.clock);
    #[cfg(os_native_gate)]
    if clock && (!g.supervisor || !owner.is_null() || data != native_arch::CLOCK.as_ptr() ||
                 bytes != native_arch::CLOCK.len()) { return err(CONTEXT); }
    #[cfg(os_native_wait_diag)]
    let role = input.as_ref().map_or(process_native::family::Role::None, |v| v.role);
    #[cfg(os_native_wait_diag)]
    if role.is_program() && (clock || !owner.is_null() || !role.admits(g, data, bytes)) {
        return err(CONTEXT);
    }
    #[cfg(os_native_wait_ipc)]
    if !role.channel(input.as_ref().and_then(|v| v.request)) { return err(CONTEXT); }
    #[cfg(os_native_streams)]
    if !streams.empty() {
        if !owner.is_null() || !streams.valid() || !input.as_ref().is_some_and(|v| v.request.is_none()) {
            return err(CONTEXT);
        }
        #[cfg(os_native_gate)]
        if clock { return err(CONTEXT); }
        #[cfg(os_native_wait_diag)]
        if role.is_program() { return err(CONTEXT); }
    }
    #[cfg(os_native_handles)]
    let approval = match input.as_ref().and_then(|v| v.request) {
        Some(request) => {
            #[cfg(os_native_gate)]
            if clock { return err(CONTEXT); }
            #[cfg(all(os_native_wait_diag, not(os_native_wait_ipc)))]
            if role.is_program() { return err(CONTEXT); }
            let Ok(a) = native_handles::approve(g, request) else { return err(CONTEXT); };
            Some(a)
        }
        None => None,
    };
    let s = g.store();
    let Some(pid) = s.issued.checked_add(1) else { return err(LIMIT); };
    let Some((i, slot)) = s.slots.iter_mut().enumerate().find(|(_, r)| r.pid == 0)
        else { return err(LIMIT); };

    let peer = os_ipc_register_v1();
    if peer.status != OK { return err(IDENTITY); }
    if peer.token == 0 { invariant(); }
    let created = os_user_space_create_v1(key(i), data, bytes);
    if created.status != OK {
        retire(peer.token);
        return err(IMAGE);
    }
    if created.space.owner != key(i) || created.space.token == 0 { invariant(); }
    let rollback = |status| {
        if !os_user_space_destroy_v1(created.space) { invariant(); }
        retire(peer.token);
        err(status)
    };
    #[cfg(os_native_handles)]
    let staged = match approval {
        Some(a) => match s.handles.stage(a, i, pid, peer.token, created.space.token) {
            Ok(staged) => Some(staged),
            Err(native_values::wire::LIMIT) => return rollback(LIMIT),
            Err(native_values::wire::IO) => return rollback(IDENTITY),
            Err(_) => return rollback(INVALID),
        },
        None => None,
    };
    #[cfg(os_native_context)]
    let native_bytes = match input {
        Some(input) => match s.scratch.stage(created.space, pid, input,
            #[cfg(all(os_native_handles, not(os_native_streams)))] staged.as_ref().map(|s| s.handles()),
            #[cfg(os_native_streams)] if streams.valid() { Some(streams.handles()) }
                                      else { staged.as_ref().map(|s| s.handles()) }) {
            Ok(length) => length,
            Err(status) => {
                #[cfg(os_native_handles)]
                drop(staged); // revoke the provisional grant before the principal
                return rollback(status);
            },
        },
        None => 0,
    };
    // The guard spans all fallible preparation and the final association.
    // No ordinary joiner can take this task even after the guard drops.
    #[cfg(not(os_native_context))]
    let task = os_scheduler_process_start_v1();
    #[cfg(os_native_context)]
    let task = if native_bytes == 0 { os_scheduler_process_start_v1() } else {
        let sealed = process_native::sealed(i, created.space.token);
        let publish = os_user_space_native_start_v1;
        #[cfg(os_native_gate)]
        let execute = clock;
        #[cfg(all(os_native_wait_diag, not(os_native_wait_ipc)))]
        let execute = execute || role.is_program();
        #[cfg(os_native_gate)]
        let publish = if execute { os_user_space_native_clock_start_v1 } else { publish };
        let ordinary = || publish(created.space, sealed.owner, reaper(i));
        #[cfg(not(os_native_handles))]
        { ordinary() }
        #[cfg(os_native_handles)]
        match staged.as_ref().and_then(|s| s.lease()) {
            // A family role requires both independent approvals. No
            // fallback to a generic, callback-only or clock path.
            #[cfg(os_native_wait_ipc)]
            Some(lease) if role.is_program() => os_user_space_native_pair_start_v1(
                created.space, sealed.owner, reaper(i), lease, role.side()),
            #[cfg(os_native_wait_ipc)]
            None if role.is_program() => 0,
            Some(lease) => os_user_space_native_channel_start_v1(
                created.space, sealed.owner, reaper(i), lease),
            #[cfg(os_native_streams)]
            None if streams.valid() => os_user_space_native_stream_start_v1(
                created.space, sealed.owner, reaper(i), streams),
            None => ordinary(),
        }
    };
    if task == 0 {
        #[cfg(os_native_handles)]
        drop(staged);
        return rollback(THREAD);
    }
    *slot = Record { pid, parent, task, principal: peer.token, space: created.space.token,
                     entry, reason: NO_RETURN, value: 0,
                     #[cfg(os_native_context)]
                     native_bytes,
                     #[cfg(os_installed_init)]
                     initial: false,
                     #[cfg(os_installed_init)]
                     worker: 0,
                     #[cfg(all(os_installed_init, os_native_streams))]
                     shell: false,
                     #[cfg(os_installed_command)]
                     command: false,
                     #[cfg(os_native_gate)]
                     clock,
                     #[cfg(os_native_wait_diag)]
                     family: process_native::family::Family::new(role),
                     #[cfg(os_native_gate)]
                     usage: process_native::Usage::EMPTY,
                     #[cfg(os_native_clock_fx)]
                     fx_window: process_native::FxWindow::EMPTY,
                     #[cfg(os_service_tasks)]
                     service: process_service::Binding::new(owner) };
    #[cfg(os_native_handles)]
    if let Some(staged) = staged { staged.commit(slot); }
    s.issued = pid;
    Start { pid, status: OK, reserved: 0 }
}

#[no_mangle]
pub unsafe extern "C" fn os_process_run_v1() {
    let Some(mut guard) = Guard::enter() else { invariant(); };
    let Some(r) = guard.bound() else { invariant(); };
    let Some(entry) = r.entry.take() else { invariant(); };
    #[cfg(os_native_context)]
    if r.native_bytes != 0 && process_native::current(&mut guard).is_none() {
        return; // no continuation; NO_RETURN, then ordinary detached cleanup
    }
    drop(guard);
    let value = entry();
    let Some(mut g) = Guard::enter() else { invariant(); };
    let Some(r) = g.bound() else { invariant(); };
    r.reason = RETURNED;
    r.value = value;
    // Not yet waitable: return through the normal scheduler exit checks.
}

#[no_mangle]
pub extern "C" fn os_process_child_after_v1(after: u64) -> u64 {
    let Some(mut g) = Guard::enter() else { return 0; };
    let Some(caller) = g.caller() else { return 0; };
    g.store().slots.iter().filter(|r| r.pid > after && r.parent == caller &&
                                  r.owned_by(core::ptr::null()))
        .map(|r| r.pid).min().unwrap_or(0)
}

fn signal(s: &Store, index: usize, parent: u64, cancel: bool) -> bool {
    if parent == SUPERVISOR { return false; }
    let Some(p) = s.slots.iter().find(|r| r.pid == parent && r.task != 0) else { return false; };
    unsafe { os_thread_wake_v1(p.task, key(index), cancel) }
}

#[no_mangle]
pub extern "C" fn os_process_cancel_wait_v1(child: u64) -> bool {
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || child == 0 { return false; }
    let s = g.store();
    let Some((i, r)) = s.slots.iter().enumerate().find(|(_, r)| r.pid == child)
        else { return false; };
    signal(s, i, r.parent, true)
}

#[no_mangle]
pub extern "C" fn os_process_poll_v1() -> bool {
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor { return false; }
    // Only the permanent service, already off the old stack, can pop this
    // FIFO. The exact task first ceases to exist in the scheduler.
    #[cfg(os_native_streams)]
    native_sessions::pty::poll(&mut g);
    let task = unsafe { os_scheduler_process_collect_v1() };
    if task == 0 {
        #[cfg(os_installed_command_trace)]
        {
            // Only consume a report under the guard of the existing PTY
            // refresh. Log off guard, never call an issuer a second time.
            let report = native_sessions::pty::installed::ipc::trace::after_refresh(&mut g);
            drop(g);
            if let Some(message) = report { message.log(); }
        }
        return false;
    }
    let s = g.store();
    let Some((i, r)) = s.slots.iter_mut().enumerate().find(|(_, r)| r.task == task)
        else { invariant(); };
    let (pid, parent) = (r.pid, r.parent);
    #[cfg(os_installed_init)]
    if r.initial { s.first.detach(r); }
    #[cfg(os_installed_init)]
    if r.worker != 0 { s.first.workers.detach(r); }
    #[cfg(os_native_sessions)]
    s.sessions.detach(i, r);
    #[cfg(os_native_handles)]
    s.handles.detach(i, r);
    retire(r.principal);
    r.principal = 0;
    r.task = 0;
    // Failed preflight retains the generation and exit result. A later
    // wait can retry only space destruction, never task or IPC retirement.
    release(i, r);
    for child in &mut s.slots {
        if child.parent == pid { child.parent = SUPERVISOR; }
    }
    signal(s, i, parent, false);
    true
}

#[no_mangle]
pub extern "C" fn os_process_wait_v1(child: u64, deadline: u64) -> Wait {
    wait(child, deadline, core::ptr::null())
}

fn wait(child: u64, deadline: u64, owner: *const c_void) -> Wait {
    let err = |status| Wait { status, reason: 0, value: 0, reserved: 0 };
    let Some(mut g) = Guard::enter() else { return err(CONTEXT); };
    if !owner.is_null() && !g.supervisor { return err(CONTEXT); }
    if g.supervisor && deadline != 0 { return err(CONTEXT); }
    let Some(caller) = g.caller() else { return err(CONTEXT); };
    if child == 0 { return err(INVALID); }
    loop {
        let Some((i, r)) = g.store().slots.iter_mut().enumerate()
            .find(|(_, r)| r.pid == child && r.parent == caller && r.owned_by(owner))
            else { return err(INVALID); };
        if r.task == 0 {
            if !release(i, r) { return err(RETRY); }
            let wait = Wait { status: OK, reason: r.reason, value: r.value, reserved: 0 };
            *r = EMPTY;
            return wait;
        }
        if deadline == 0 { return err(PENDING); }
        // The check and the scheduler's park are covered by the same
        // guard. No Rust ledger reference survives the context switch.
        match unsafe { os_thread_park_v1(key(i), deadline) } {
            PARK_WAKE => (),
            PARK_TIMEOUT => return err(TIMEOUT),
            PARK_CANCEL => return err(CANCELLED),
            _ => return err(CONTEXT),
        }
    }
}
