// Trusted preparation takes immutable kernel snapshots, never user
// addresses. Each optional built-in has distinct admission and enters
// the shared word dispatcher only after its hardware gate disconnected.
use core::{mem::size_of, ptr};
use super::{create, Entry, Guard, Record, Space, Start, IMAGE, INVALID, NO_RETURN};
use super::native_arch::Layout;
use super::native_values::{Binding, Plan, Prepared, wire};
use super::user_copy::{Buffer, Placement, COPY_BYTES};

#[cfg(os_native_wait_diag)]
#[path = "native_family.rs"]
pub(super) mod family;

#[cfg(os_installed_monotonic)]
#[path = "installed_monotonic.rs"]
mod monotonic;

// The same subset for INFO and actual samples. Existing active-session
// checks still precede both; this is not an identity or a new grant.
#[cfg(os_installed_monotonic)]
pub(super) fn monotonic_app(r: &Record) -> bool {
    #[cfg(os_installed_command)]
    if r.command { return true; }
    r.shell
}

const NATIVE_EXITED: u32 = 0x101; // outside the wire WAIT reason namespace
const HEADER: usize = size_of::<wire::Entry>();
const CAPACITY: usize = HEADER + wire::START_MAX as usize;

#[repr(C)]
struct Info {
    root: u64, entry: u64, stack_top: u64,
    image_pages: u32, stack_pages: u32, table_pages: u32, loads: u32,
}
const _: () = assert!(size_of::<Info>() == 40 && size_of::<Buffer>() == COPY_BYTES);
extern "C" {
    static os_process_tick_hz_v1: u32;
    fn os_ticks() -> u64;
    fn os_thread_exit() -> !;
    fn os_native_prepare_v1(binding: Binding, start: *const u8, bytes: u32,
                            out: *mut u8, capacity: u32) -> Prepared;
    fn os_native_decode_v1(call: wire::Call) -> Plan;
    fn os_user_space_query_v1(space: Space) -> Info;
    fn os_user_space_native_current_v1(space: Space, task: u64) -> Placement;
    fn os_user_copy_to_v1(space: Space, address: u64, bytes: usize, source: Buffer) -> u32;
}

// Independent of the staging owner and the process wait key. This identity
// is never handed to a task or derived from an inspection result.
pub(super) fn sealed(index: usize, token: u64) -> Space {
    static OWNERS: [u8; super::CAPACITY] = [1; super::CAPACITY];
    Space { owner: OWNERS.as_ptr().wrapping_add(index).cast(), token }
}

fn valid_size(bytes: u32) -> bool {
    (HEADER + wire::START_MIN as usize..=CAPACITY).contains(&(bytes as usize))
}

// Query verifies owner, generation, all mappings and the *kernel* root.
// A nonzero diagnostic root is never returned to the task or activated.
fn layout(space: Space, bytes: u32) -> Option<Layout> {
    if !valid_size(bytes) { return None; }
    let info = unsafe { os_user_space_query_v1(space) };
    if info.root == 0 { return None; }
    Layout::new(info.entry, info.stack_top, info.stack_pages, bytes)
}

pub(super) struct Input {
    start: *const u8, bytes: u32,
    #[cfg(os_native_gate)]
    pub(super) clock: bool,
    #[cfg(os_native_wait_diag)]
    pub(super) role: family::Role,
    #[cfg(os_native_handles)]
    pub(super) request: Option<super::native_handles::Request>,
}
impl Input {
    // Inactive preparation never inherits a built-in role or channel.
    pub(super) fn plain(start: *const u8, bytes: u32) -> Self {
        Self { start, bytes,
            #[cfg(os_native_gate)]
            clock: false,
            #[cfg(os_native_wait_diag)]
            role: family::Role::None,
            #[cfg(os_native_handles)]
            request: None }
    }

    #[cfg(os_native_handles)]
    pub(super) fn channel(start: *const u8, bytes: u32, request: super::native_handles::Request) -> Self {
        Self { request: Some(request), ..Self::plain(start, bytes) }
    }
}
// Avoid placing a 4160-byte temporary on each short kernel worker stack.
// The ledger guard excludes other producers and no borrow crosses dispatch.
pub(super) struct Scratch([u8; CAPACITY]);
impl Scratch {
    pub(super) const fn empty() -> Self { Self([0; CAPACITY]) }

    pub(super) unsafe fn stage(&mut self, space: Space, pid: u64, input: Input,
                               #[cfg(os_native_handles)] local: Option<wire::Handles>) -> Result<u32, u32> {
        let handles = wire::Handles { input: 0, output: 0, error: 0, send: 0, recv: 0 };
        #[cfg(os_native_handles)]
        let handles = local.unwrap_or(handles);
        self.stage_bound(space, pid, input, handles)
    }

    pub(super) unsafe fn stage_bound(&mut self, space: Space, pid: u64, input: Input,
                                    handles: wire::Handles) -> Result<u32, u32> {
        let binding = Binding { pid, tick_hz: os_process_tick_hz_v1, reserved: 0, handles };
        let prepared = os_native_prepare_v1(binding, input.start, input.bytes,
                                             self.0.as_mut_ptr(), CAPACITY as u32);
        // Wipe the entire space on every outcome, including a partial copy
        // into an unpublished map. The next caller sees zero padding.
        let copied = if prepared.status == wire::OK &&
            input.bytes.checked_add(HEADER as u32) == Some(prepared.bytes) {
            self.commit(space, prepared.bytes)
        } else { Err(INVALID) };
        for byte in &mut self.0 { ptr::write_volatile(byte, 0); }
        copied.map(|()| prepared.bytes)
    }

    fn commit(&self, space: Space, bytes: u32) -> Result<(), u32> {
        let target = layout(space, bytes).ok_or(IMAGE)?;
        // Bytes above the record are alignment padding, initially zero
        // and wiped together with the record on every use.
        let data = self.0.get(..target.span).ok_or(IMAGE)?;
        let mut address = target.sp;
        for chunk in data.chunks(COPY_BYTES) {
            let mut buf = Buffer { data: [0; COPY_BYTES] };
            // SAFETY: chunk fits the disjoint inline buffer by construction.
            unsafe {
                ptr::copy_nonoverlapping(chunk.as_ptr(), buf.data.as_mut_ptr(), chunk.len());
                if os_user_copy_to_v1(space, address, chunk.len(), buf) != super::OK {
                    return Err(IMAGE);
                }
            }
            address += chunk.len() as u64; // bounded above by the checked stack top
        }
        Ok(())
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_process_native_prepare_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>,
) -> Start {
    create(image, bytes, continuation, ptr::null(), Some(Input::plain(start, start_bytes)))
}

// Only a prepared running worker outside the private kernel service
// bridge. Recheck its space on each use; never trust argv or the header.
pub(super) fn current(g: &mut Guard) -> Option<(&mut Record, Layout)> {
    if g.supervisor { return None; }
    let task = g.task;
    let (index, r) = g.store().slots.iter_mut().enumerate().find(|(_, r)| r.task == task)?;
    if !valid_size(r.native_bytes) || r.entry.is_some() || r.reason != NO_RETURN ||
        !r.owned_by(ptr::null()) || r.pid == 0 || r.principal == 0 { return None; }
    let p = unsafe { os_user_space_native_current_v1(sealed(index, r.space), task) };
    if p.reserved != 0 { return None; }
    let values = Layout::new(p.entry, p.top, p.pages, r.native_bytes)?;
    Some((r, values))
}

pub(super) fn current_layout() -> Option<Layout> {
    let mut guard = Guard::enter()?;
    Some(current(&mut guard)?.1)
}

#[no_mangle]
pub extern "C" fn os_process_native_dispatch_v1(call: wire::Call) -> wire::Reply {
    dispatch(call, false)
}

fn dispatch(call: wire::Call, _gate: bool) -> wire::Reply {
    let error = |status: u32| wire::Reply { status: u64::from(status), value: 0 };
    let Some(mut g) = Guard::enter() else { return error(wire::DENIED); };
    let Some((r, _)) = current(&mut g) else { return error(wire::DENIED); };
    #[cfg(os_native_gate)]
    if r.executable() != _gate { return error(wire::DENIED); }
    #[cfg(all(os_installed_init, os_native_streams))]
    let shell = r.shell;
    #[cfg(os_installed_command)]
    let command = r.command;
    let plan = unsafe { os_native_decode_v1(call) };
    if plan.status != wire::OK { return error(plan.status); }
    #[cfg(os_installed_sleep)]
    if plan.operation == wire::SLEEP_UNTIL && !command { return error(wire::UNAVAILABLE); }
    #[cfg(os_installed_monotonic)]
    if plan.operation == wire::MONOTONIC_NS && !monotonic_app(r) { return error(wire::UNAVAILABLE); }
    #[cfg(os_installed_hostname)]
    if plan.operation == wire::HOSTNAME && !shell { return error(wire::UNAVAILABLE); }
    #[cfg(os_installed_init)]
    if r.initial {
        if !crate::process_init::active(&mut g) { return error(wire::DENIED); }
        if !matches!(plan.operation, wire::PID | wire::TICKS | wire::EXIT) {
            return crate::process_init::dispatch(&mut g, call, plan);
        }
    } else if r.worker != 0 {
        if !crate::process_init::children::active(&mut g) { return error(wire::DENIED); }
        if plan.operation == wire::TICKS { crate::process_init::children::sampled(&mut g); }
        if !matches!(plan.operation, wire::PID | wire::TICKS | wire::EXIT) {
            return crate::process_init::children::dispatch(&mut g, call, plan);
        }
    }
    #[cfg(all(os_installed_init, os_native_streams))]
    if shell && !crate::native_sessions::pty::installed::active(&mut g) {
        return error(wire::DENIED);
    }
    #[cfg(os_installed_hostname)]
    if shell && plan.operation == wire::HOSTNAME {
        return match crate::native_sessions::pty::installed::hostname_word(&mut g, plan.subject) {
            Some(value) => wire::Reply { status: 0, value },
            None => error(wire::UNAVAILABLE),
        };
    }
    #[cfg(os_installed_command)]
    {
        use crate::native_sessions::pty::installed::command as program;
        if command && !program::active(&mut g) { return error(wire::DENIED); }
        #[cfg(os_installed_sleep)]
        if plan.operation == wire::SLEEP_UNTIL { return program::sleep(&mut g, plan.deadline); }
        #[cfg(os_installed_command_ipc)]
        if shell || command {
            use crate::native_sessions::pty::installed::ipc;
            if let Some(reply) = ipc::dispatch(&mut g, shell, &plan) { return reply; }
        }
        #[cfg(os_installed_output)]
        {
            use crate::native_sessions::pty::installed::output;
            if (shell || command) && output::owns(&mut g, shell, &plan) {
                return output::dispatch(g, &plan);
            }
        }
        if shell {
            if let Some(reply) = program::dispatch(&mut g, &plan) { return reply; }
        }
    }
    #[cfg(os_installed_init)]
    let Some(r) = g.bound() else { return error(wire::DENIED); };
    #[cfg(os_native_wait_diag)]
    if r.family.role.is_program() {
        match plan.operation {
            wire::INFO => return family::info(r),
            wire::SPAWN => return family::spawn(&mut g, plan),
            wire::WAIT => return family::wait(&mut g, plan),
            #[cfg(os_native_wait_ipc)]
            wire::SEND | wire::RECV | wire::CLOSE => return family::ipc::call(&mut g, plan),
            _ => (),
        }
    }
    let value = match plan.operation {
        wire::INFO => {
            let base = (1 << wire::INFO) | (1 << wire::PID) | (1 << wire::TICKS) | (1 << wire::EXIT);
            #[cfg(os_native_handles)]
            if super::native_handles::bindings(&mut g).is_some() {
                let channel = (1 << wire::CLOSE) | (1 << wire::SEND) | (1 << wire::RECV);
                return wire::Reply { status: 0, value: base | channel };
            }
            #[cfg(os_native_streams)]
            let base = base | super::native_sessions::pty::operations(&mut g);
            #[cfg(os_installed_command_ipc)]
            let base = if command { base | super::native_sessions::pty::installed::ipc::operations(&mut g, false) }
                else { base };
            #[cfg(os_installed_output)]
            let base = if shell { base | super::native_sessions::pty::installed::output::operations(&mut g) }
                else { base };
            base
        }
        #[cfg(os_native_streams)]
        wire::READ | wire::WRITE => return super::native_sessions::pty::mapped(&mut g, plan),
        #[cfg(os_native_handles)]
        wire::CLOSE | wire::SEND | wire::RECV => {
            #[cfg(os_native_streams)]
            if plan.operation == wire::CLOSE && super::native_handles::bindings(&mut g).is_none() {
                return super::native_sessions::pty::mapped(&mut g, plan);
            }
            return super::native_handles::mapped(&mut g, plan);
        }
        wire::PID => r.pid,
        #[cfg(os_installed_monotonic)]
        wire::MONOTONIC_NS => return monotonic::read(plan.subject),
        wire::TICKS => {
            let now = unsafe { os_ticks() };
            #[cfg(os_installed_mount_trace)]
            if r.worker == crate::process_init::PINS[4].0 { // pinned mountd
                crate::installed_mount_trace::clock(now);
            }
            now
        }
        wire::EXIT => {
            // Only the departure FIFO can make the result waitable.
            r.reason = NATIVE_EXITED;
            r.value = plan.subject as u32;
            drop(g);
            unsafe { os_thread_exit() }
        }
        _ => return error(wire::UNAVAILABLE),
    };
    wire::Reply { status: 0, value }
}

#[cfg(os_native_gate)]
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct Usage { timer: u64, resumed: u64, preempted: u64, calls: u64 }
#[cfg(os_native_gate)]
impl Usage {
    pub(super) const EMPTY: Self = Self { timer: 0, resumed: 0, preempted: 0, calls: 0 };

    #[cfg(os_installed_command_trace)]
    pub(crate) fn switched(self) -> Option<bool> {
        // INFO, PID, SEND, CLOSE, EXIT are the shortest eligible sequence.
        (self.preempted <= self.timer && self.timer < u64::MAX &&
            self.resumed == self.timer && (5..u64::MAX).contains(&self.calls))
            .then_some(self.preempted != 0)
    }
}

#[cfg(os_native_clock_fx)]
#[repr(C)]
#[derive(Clone, Copy)]
pub struct FxTrace { switches: u64, peer: u64 }

#[cfg(os_native_clock_fx)]
#[derive(Clone, Copy)]
pub(super) struct FxWindow {
    begin: Option<u64>, pending: u64, trace: FxTrace,
}
#[cfg(os_native_clock_fx)]
impl FxWindow {
    pub(super) const EMPTY: Self = Self {
        begin: None, pending: 0, trace: FxTrace { switches: 0, peer: 0 },
    };

    // Called under the original worker guard only after a verified trap.
    // The fixed sampler establishes its markers before INFO, then checks
    // them after every successful query, including the final TICKS.
    fn observe(g: &mut Guard, selector: u64) {
        let Some(r) = g.bound() else { crate::invariant(); };
        if !r.clock || r.parent != crate::SUPERVISOR { return; }
        if selector == (wire::TAG | wire::INFO as u64) && r.usage.calls == 1 {
            r.fx_window.begin = Some(r.usage.preempted);
        } else if let Some(begin) = r.fx_window.begin {
            if selector == (wire::TAG | wire::TICKS as u64) {
                r.fx_window.trace = FxTrace {
                    switches: r.usage.preempted.saturating_sub(begin),
                    peer: r.fx_window.pending,
                };
            } else if selector != (wire::TAG | wire::PID as u64) { return; }
        } else { return; }
        // A peer query alone is insufficient: the observer must then
        // execute its own TICKS before this PID appears in its trace.
        let pid = r.pid;
        for other in &mut g.store().slots {
            if other.clock && other.parent == crate::SUPERVISOR && other.pid != pid &&
                other.reason == NO_RETURN && other.fx_window.begin.is_some() &&
                other.fx_window.pending == 0 {
                other.fx_window.pending = pid;
            }
        }
    }
}

#[cfg(os_native_clock_fx)]
#[no_mangle]
pub extern "C" fn os_process_native_clock_fx_v1(pid: u64) -> FxTrace {
    let Some(mut g) = Guard::enter() else { return FxWindow::EMPTY.trace; };
    if !g.supervisor || pid == 0 { return FxWindow::EMPTY.trace; }
    g.store().slots.iter().find(|r| r.clock && r.parent == crate::SUPERVISOR &&
        r.pid == pid && r.task == 0 && r.reason == NATIVE_EXITED && r.value >= 8)
        .map_or(FxWindow::EMPTY.trace, |r| r.fx_window.trace)
}

#[cfg(os_native_gate)]
pub(super) mod builtin {
    use super::*;
    use crate::{invariant, native_arch::CLOCK, native_frame::{self, Frame}};
    pub(super) const UNAVAILABLE: u32 = 0x102;
    pub(super) const FAULT: u32 = 0x103;
    extern "C" {
        fn os_user_space_native_turn_v1(space: Space, task: u64, frame: &mut Frame) -> u32;
        fn os_scheduler_native_switches_v1() -> u64;
    }

    // No image or callback parameter. Only this registration can set the
    // clock bit. The generic preparation path never inherits it.
    #[no_mangle]
    pub extern "C" fn os_process_native_clock_v1() -> Start {
        static ARGS: &[u8] = b"\x01\0\x0f\0\x01\0\0\0\x05\0clock";
        let input = Input { start: ARGS.as_ptr(), bytes: ARGS.len() as u32, clock: true,
            #[cfg(os_native_wait_diag)]
            role: family::Role::None,
            #[cfg(os_native_handles)]
            request: None };
        unsafe { create(CLOCK.as_ptr(), CLOCK.len(), Some(run), ptr::null(), Some(input)) }
    }

    #[no_mangle]
    pub extern "C" fn os_process_native_clock_usage_v1(pid: u64) -> Usage {
        let Some(mut g) = Guard::enter() else { return Usage::EMPTY; };
        if !g.supervisor || pid == 0 { return Usage::EMPTY; }
        g.store().slots.iter().find(|r| r.pid == pid && r.clock && r.parent == crate::SUPERVISOR)
            .map_or(Usage::EMPTY, |r| r.usage)
    }

    fn guard() -> Guard { Guard::enter().unwrap_or_else(|| invariant()) }

    fn stop(reason: u32) -> ! {
        let mut g = guard();
        let Some(r) = g.bound() else { invariant(); };
        if !r.executable() || r.reason != NO_RETURN { invariant(); }
        r.reason = reason;
        r.value = 0;
        drop(g);
        unsafe { os_thread_exit() }
    }

    pub(crate) unsafe extern "C" fn run() -> u32 {
        let mut g = guard();
        let Some((r, layout)) = current(&mut g) else { drop(g); stop(UNAVAILABLE); };
        if !r.executable() { invariant(); }
        let mut frame = layout.first_frame();
        let mut pending_timer = false;
        #[cfg(os_installed_command_trace)]
        use crate::native_sessions::pty::installed::ipc::trace;
        #[cfg(os_installed_command_trace)]
        let mut previous = None;
        drop(g);
        loop {
            let mut g = guard();
            let task = g.task;
            let Some((i, r)) = g.store().slots.iter().enumerate().find(|(_, r)| r.task == task)
                else { invariant(); };
            if !r.executable() || r.reason != NO_RETURN || r.entry.is_some() || !r.owned_by(ptr::null()) ||
                !valid_size(r.native_bytes) || r.pid == 0 || r.principal == 0 { invariant(); }
            let space = sealed(i, r.space);
            #[cfg(all(os_installed_init, os_native_streams))]
            let shell = r.shell;
            #[cfg(os_installed_command)]
            let command = r.command;
            #[cfg(os_installed_init)]
            let approved = if r.initial { crate::process_init::active(&mut g) }
                else { r.worker == 0 || crate::process_init::children::active(&mut g) };
            #[cfg(all(os_installed_init, os_native_streams))]
            let approved = approved && (!shell || crate::native_sessions::pty::installed::active(&mut g));
            #[cfg(os_installed_command)]
            let approved = approved && (!command || crate::native_sessions::pty::installed::command::active(&mut g));
            #[cfg(os_installed_init)]
            if !approved {
                drop(g);
                stop(UNAVAILABLE);
            }
            // Process a completed call only on its original stack, after
            // rechecking the exact task, mapping and session. No extra guard.
            #[cfg(os_installed_command_trace)]
            if let Some(done) = previous.take() { trace::returned(&mut g, done); }
            // No store borrow across execution. The guard pins this worker
            // until the HAL returns and the manager revokes activation.
            let result = os_user_space_native_turn_v1(space, task, &mut frame);
            // Count a resume only after the next verified user trap, not
            // merely because a kernel thread was selected to run.
            if matches!(result, native_frame::CALL | native_frame::INTERRUPT | native_frame::TIMER) {
                let Some(r) = g.bound() else { invariant(); };
                let u = &mut r.usage;
                if pending_timer { u.resumed = u.resumed.saturating_add(1); }
                pending_timer = result == native_frame::TIMER;
                if pending_timer { u.timer = u.timer.saturating_add(1); }
                if result == native_frame::CALL { u.calls = u.calls.saturating_add(1); }
                u.preempted = os_scheduler_native_switches_v1();
                #[cfg(os_native_clock_fx)]
                if result == native_frame::CALL { FxWindow::observe(&mut g, frame.words().selector); }
            }
            drop(g); // an expired user turn can dispatch here, never on RSP0
            match result {
                native_frame::CALL => {
                    let call = frame.words();
                    let result = dispatch(call, true);
                    #[cfg(os_installed_command_trace)]
                    if shell || command { previous = Some(trace::Completed::new(call, result)); }
                    frame.reply(result);
                }
                native_frame::INTERRUPT | native_frame::TIMER => (),
                native_frame::FAULT => stop(FAULT),
                _ => stop(UNAVAILABLE),
            }
        }
    }
}
