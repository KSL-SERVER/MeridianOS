// Optional D-028 parent/child exercise. No loader or console argument.
// Only the ledger assigns these roles, when admitting the exact built-ins.
use core::{cell::UnsafeCell, mem::size_of, ptr};
use super::{builtin, current, sealed, wire, Guard, Input, Plan, Record, Space, Start, NATIVE_EXITED};
use crate::{create, create_locked, invariant, key, native_arch, release, user_copy, EMPTY};

#[cfg(os_native_wait_ipc)]
#[path = "native_family_ipc.rs"]
pub(crate) mod ipc;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Role { None, Parent, Child }

impl Role {
    pub(crate) fn is_program(self) -> bool { self != Self::None }

    pub(crate) fn admits(self, g: &mut Guard, data: *const u8, bytes: usize) -> bool {
        let image = match self {
            Self::Parent if g.supervisor => native_arch::PARENT,
            Self::Child if current(g).is_some_and(|(r, _)| r.family.may_start()) => native_arch::CHILD,
            _ => return false,
        };
        data == image.as_ptr() && bytes == image.len()
    }
}

// The parent's single local image slot is passed as argv[1]. The numeral
// has no authority outside this role, is never recycled, and has no link to
// a child PID, filename, IPC grant or the content of the child's arguments.
const IMAGE_HANDLE: u64 = 7;
#[derive(Clone, Copy)]
pub(crate) struct Family {
    pub(crate) role: Role,
    trace: Trace,
    turns: Turns,
    #[cfg(os_native_wait_ipc)]
    ipc: ipc::Counts,
}
impl Family {
    pub(crate) const EMPTY: Self = Self::new(Role::None);
    pub(crate) const fn new(role: Role) -> Self {
        Self { role, trace: Trace::EMPTY, turns: Turns::EMPTY,
               #[cfg(os_native_wait_ipc)] ipc: ipc::Counts::EMPTY }
    }
    fn may_start(&self) -> bool { self.role == Role::Parent && self.trace.child == 0 }
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Trace {
    child: u64, result: u64, wakes: u64, calls: u64, child_calls: u64, repeated: u64,
}
impl Trace {
    const EMPTY: Self = Self { child: 0, result: 0, wakes: 0, calls: 0, child_calls: 0, repeated: 0 };
}
const _: () = assert!(size_of::<Trace>() == 48);

#[no_mangle]
pub extern "C" fn os_process_native_wait_pair_v1() -> Start {
    const ARGS: &[u8; 17] = b"\x01\0\x11\0\x02\0\0\0\x04\0wait\x01\x00\x37";
    const _: () = assert!(ARGS[16] == b'0' + IMAGE_HANDLE as u8);
    let input = Input { start: ARGS.as_ptr(), bytes: ARGS.len() as u32, clock: false,
                        role: Role::Parent,
                        #[cfg(all(os_native_handles, not(os_native_wait_ipc)))] request: None,
                        #[cfg(os_native_wait_ipc)] request: Some(ipc::open()) };
    let image = native_arch::PARENT;
    unsafe { create(image.as_ptr(), image.len(), Some(builtin::run), ptr::null(), Some(input)) }
}

// Only the supervisor can inspect this bounded diagnostic through the
// parent's own record. It never owns or consumes a live parent's child.
#[no_mangle]
pub extern "C" fn os_process_native_wait_trace_v1(pid: u64) -> Trace {
    let Some(mut g) = Guard::enter() else { return Trace::EMPTY; };
    if !g.supervisor || pid == 0 { return Trace::EMPTY; }
    g.store().slots.iter().find(|r| r.pid == pid && r.parent == crate::SUPERVISOR &&
        r.family.role == Role::Parent).map_or(Trace::EMPTY, |r| Trace {
            calls: r.usage.calls, ..r.family.trace
        })
}

// Capture the child's counters before its slot is recycled. The parent
// neither supplies the counts nor gains a way to query them. Keep the v1
// wait and IPC trace layouts unchanged.
#[repr(C)]
#[derive(Clone, Copy)]
pub(crate) struct Turns { timer: u64, resumed: u64, preempted: u64 }
impl Turns {
    const EMPTY: Self = Self { timer: 0, resumed: 0, preempted: 0 };
}
const _: () = assert!(size_of::<Turns>() == 24);

#[no_mangle]
pub extern "C" fn os_process_native_wait_turns_v1(parent: u64) -> Turns {
    let Some(mut g) = Guard::enter() else { return Turns::EMPTY; };
    if !g.supervisor || parent == 0 { return Turns::EMPTY; }
    g.store().slots.iter().find(|r| r.pid == parent && r.parent == crate::SUPERVISOR &&
        r.family.role == Role::Parent && r.task == 0 && r.reason == NATIVE_EXITED &&
        r.family.trace.child != 0 && r.family.trace.result >> 32 == u64::from(wire::EXITED) &&
        r.family.trace.result as u32 == r.value).map_or(Turns::EMPTY, |r| r.family.turns)
}

fn ok(value: u64) -> wire::Reply { wire::Reply { status: 0, value } }
fn error(status: u32) -> wire::Reply { wire::Reply { status: status.into(), value: 0 } }

pub(super) fn info(r: &Record) -> wire::Reply {
    let base = (1 << wire::INFO) | (1 << wire::PID) | (1 << wire::TICKS) | (1 << wire::EXIT);
    let base = base | (1 << wire::WAIT);
    #[cfg(os_native_wait_ipc)]
    let base = base | r.family.role.operations();
    ok(if r.family.role == Role::Parent { base | (1 << wire::SPAWN) } else { base })
}

// Separate from both the user's pages and the launcher's output buffer.
// SAFETY: the same single nonrecursive BSP guard covers input capture,
// synchronous staging and the wipe. No callback, dispatch or IRQ user.
struct Snapshot(UnsafeCell<[u8; wire::START_MAX as usize]>);
unsafe impl Sync for Snapshot {}
static START: Snapshot = Snapshot(UnsafeCell::new([0; wire::START_MAX as usize]));

extern "C" {
    fn os_user_copy_from_v1(space: Space, address: u64, bytes: usize) -> user_copy::Read;
}

fn read(space: Space, mut address: u64, dst: &mut [u8]) -> Result<(), u32> {
    for chunk in dst.chunks_mut(user_copy::COPY_BYTES) {
        // The decoder already checked nonzero address and nonwrapping end.
        let item = unsafe { os_user_copy_from_v1(space, address, chunk.len()) };
        if item.status != crate::OK || item.bytes as usize != chunk.len() { return Err(wire::RANGE); }
        unsafe { ptr::copy_nonoverlapping(item.buffer.data.as_ptr(), chunk.as_mut_ptr(), chunk.len()); }
        address += chunk.len() as u64;
    }
    Ok(())
}

pub(super) fn spawn(g: &mut Guard, plan: Plan) -> wire::Reply {
    let task = g.task;
    let Some((r, _)) = current(g) else { return error(wire::DENIED); };
    if r.family.role != Role::Parent { return error(wire::UNAVAILABLE); }
    if !r.family.may_start() || plan.subject != IMAGE_HANDLE { return error(wire::HANDLE); }
    let token = r.space;
    let Some(i) = g.store().slots.iter().position(|r| r.task == task) else { invariant(); };
    let space = sealed(i, token);
    let mut inherit = [0; size_of::<wire::Handles>()];
    if let Err(e) = read(space, plan.inherit, &mut inherit) { return error(e); }
    #[cfg(not(os_native_wait_ipc))]
    if inherit.iter().any(|&v| v != 0) { return error(wire::DENIED); }
    #[cfg(os_native_wait_ipc)]
    let grant = match ipc::inherit(g, &inherit) { Ok(v) => v, Err(e) => return error(e) };
    let Some(args) = (unsafe { &mut *START.0.get() }).get_mut(..plan.bytes as usize)
        else { return error(wire::INVALID); };
    let result = read(space, plan.address, args).map(|()| {
        let input = Input { start: args.as_ptr(), bytes: plan.bytes, clock: false, role: Role::Child,
                            #[cfg(all(os_native_handles, not(os_native_wait_ipc)))] request: None,
                            #[cfg(os_native_wait_ipc)] request: Some(grant) };
        let image = native_arch::CHILD;
        unsafe { create_locked(g, image.as_ptr(), image.len(), Some(builtin::run), ptr::null(),
                               Some(input), #[cfg(os_native_streams)] crate::native_stream::Lease::NONE) }
    });
    for b in args { unsafe { ptr::write_volatile(b, 0); } }
    let launched = match result { Ok(s) => s, Err(e) => return error(e) };
    match launched.status {
        crate::OK => {
            let Some(parent) = g.bound() else { invariant(); };
            if launched.pid == 0 || !parent.family.may_start() { invariant(); }
            // Only successful publication consumes the one-use image slot.
            parent.family.trace.child = launched.pid;
            ok(launched.pid)
        }
        crate::LIMIT | crate::IDENTITY | crate::THREAD => error(wire::LIMIT),
        crate::IMAGE => error(wire::IMAGE),
        crate::INVALID => error(wire::INVALID),
        _ => error(wire::DENIED),
    }
}

// No observer may take a private callback's result as a native exit. Only
// a published child stopped by this gate can have a controlled termination.
fn outcome(r: &Record) -> Option<u64> {
    let reason = match r.reason {
        NATIVE_EXITED => wire::EXITED,
        builtin::FAULT if r.value == 0 => wire::FAULT,
        builtin::UNAVAILABLE | crate::NO_RETURN if r.value == 0 => wire::TERMINATED,
        _ => return None,
    };
    Some((u64::from(reason) << 32) | u64::from(r.value))
}

pub(super) fn wait(g: &mut Guard, plan: Plan) -> wire::Reply {
    let mut woke = false;
    loop {
        // Recheck the running stack, current space lease, role and direct
        // ancestry on every pass. No ledger or mapping borrow crosses park.
        let Some((p, _)) = current(g) else { return error(wire::DENIED); };
        if p.family.role != Role::Parent { return error(wire::CHILD); }
        let parent = p.pid;
        let trace = &mut p.family.trace;
        if woke { trace.wakes = trace.wakes.saturating_add(1); }
        if plan.subject != trace.child { return error(wire::CHILD); }
        if trace.result != 0 {
            trace.repeated = trace.repeated.saturating_add(1);
            return error(wire::CHILD);
        }
        let Some((i, r)) = g.store().slots.iter_mut().enumerate().find(|(_, r)|
            r.pid == plan.subject && r.parent == parent && r.family.role == Role::Child &&
            r.owned_by(ptr::null()) && r.native_bytes != 0 && !r.clock)
            else { return error(wire::CHILD); };
        if r.task == 0 {
            let Some(result) = outcome(r) else { return error(wire::UNAVAILABLE); };
            if !release(i, r) { return error(wire::RETRY); }
            let usage = r.usage;
            #[cfg(os_native_wait_ipc)]
            let counts = r.family.ipc;
            *r = EMPTY;
            let Some(p) = g.bound() else { invariant(); };
            #[cfg(os_native_wait_ipc)]
            p.family.ipc.child(counts);
            p.family.trace.child_calls = usage.calls;
            if result >> 32 == u64::from(wire::EXITED) {
                p.family.turns = Turns { timer: usage.timer, resumed: usage.resumed,
                                         preempted: usage.preempted };
            }
            p.family.trace.result = result;
            return ok(result);
        }
        if plan.deadline == 0 { return error(wire::AGAIN); }
        match unsafe { crate::os_thread_park_v1(key(i), plan.deadline) } {
            crate::PARK_WAKE => woke = true,
            crate::PARK_TIMEOUT => return error(wire::TIMEOUT),
            crate::PARK_CANCEL => return error(wire::CANCELLED),
            _ => return error(wire::DENIED),
        }
    }
}
