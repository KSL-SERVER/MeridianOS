// Optional, isolated terminal for an already authenticated session. The
// supervisor alone operates the master; each ordinary process sees only
// its own explicitly issued directions. No connection to the console.
use core::ffi::c_void;
use super::{current, err, invariant, os_scheduler_process_live_v1, process_native, publish,
            Entry, Guard, Ledger, Member, Owner, Start, CAPACITY, CONTEXT, EMPTY, IDENTITY,
            INVALID, NO_RETURN, OK, SUPERVISOR};
use crate::{native_delivery as delivery, native_stream as pty, native_values::{Plan, wire},
            os_thread_park_v1, os_thread_wake_v1, Space, LIMIT, PARK_WAKE, PARK_CANCEL, PARK_TIMEOUT};
use pty::{Api, Data, Handle, Lease, Read};
use wire::{Handles, Reply};

#[cfg(os_installed_init)]
#[path = "installed_session.rs"]
pub(crate) mod installed;

const MOD_PTY: u32 = 14; // include/os/module_services.h
const PREFIX: u32 = core::mem::size_of::<Api>() as u32;
const _: () = assert!(wire::IO_BYTES as usize == crate::user_copy::COPY_BYTES);

#[repr(C)]
struct Module { api: *const Api, token: u64 }
extern "C" {
    fn os_module_acquire_v1(id: u32, version: u32, size: u32, out: &mut Module) -> i32;
    fn os_module_release_v1(token: u64) -> i32;
    fn os_user_space_native_stream_v1(space: Space, task: u64, x: pty::Transfer) -> delivery::Receipt;
}
impl Module {
    fn api(&self) -> &Api { unsafe { &*self.api } }
    fn acquire() -> Result<Self, u32> {
        let mut m = Self { api: core::ptr::null(), token: 0 };
        let status = unsafe { os_module_acquire_v1(MOD_PTY, 1, PREFIX, &mut m) };
        if status != 0 { return Err(if status == -2 { LIMIT } else { IDENTITY }); }
        // The registry checked the version and size of this immutable
        // prefix. Absence of a required operation is not a usable pair.
        if m.api.is_null() || m.token == 0 { invariant(); }
        let a = m.api();
        if a.version != 1 || a.size < PREFIX || a.open.is_none() || a.write.is_none() ||
            a.read.is_none() || a.close.is_none() || a.set_input.is_none() { return Err(IDENTITY); }
        Ok(m)
    }
}
impl Drop for Module {
    fn drop(&mut self) {
        if self.token != 0 && unsafe { os_module_release_v1(self.token) } != 0 { invariant(); }
    }
}

// The supervisor holds one module reference per live pair, not one
// per waiter. No registry operation from a worker or across a callback.
pub(super) struct Terminal {
    module: Module, id: u64, generation: u64, master: *const c_void, slave: *const c_void,
}
impl Terminal {
    fn open(i: usize, id: u64, mode: u32) -> Result<Self, u32> {
        static MASTERS: [u8; CAPACITY] = [3; CAPACITY];
        static SLAVES: [u8; CAPACITY] = [4; CAPACITY];
        let master = MASTERS.as_ptr().wrapping_add(i).cast();
        let slave = SLAVES.as_ptr().wrapping_add(i).cast();
        let module = Module::acquire()?;
        let pair = unsafe { module.api().open.ok_or(IDENTITY)?(master, slave) };
        if pair.status != pty::OK {
            return Err(if pair.status == pty::LIMIT { LIMIT } else { IDENTITY });
        }
        let generation = pair.master.generation;
        if pair.reserved != 0 || generation == 0 || pair.slave.generation != generation ||
            pair.master.side != 1 || pair.slave.side != 2 || pair.master.reserved | pair.slave.reserved != 0 {
            invariant();
        }
        let t = Self { module, id, generation, master, slave };
        let status = unsafe { t.module.api().set_input.ok_or(IDENTITY)?(slave, pair.slave, mode) };
        if status != pty::OK { return Err(INVALID); }
        Ok(t)
    }
    fn side(&self, side: u32) -> Handle { Handle { generation: self.generation, side, reserved: 0 } }
    fn close(&mut self, side: u32) {
        let handle = self.side(side);
        let who = if side == 1 { &mut self.master } else { &mut self.slave };
        if who.is_null() { return; }
        let Some(close) = self.module.api().close else { invariant(); };
        if unsafe { close(*who, handle) } != pty::OK { invariant(); }
        *who = core::ptr::null();
    }
}
impl Drop for Terminal {
    fn drop(&mut self) { self.close(2); self.close(1); }
}

static READ_WAIT: u8 = 4;
static WRITE_WAIT: u8 = 5;
fn key(writing: bool) -> *const c_void {
    if writing { core::ptr::addr_of!(WRITE_WAIT).cast() } else { core::ptr::addr_of!(READ_WAIT).cast() }
}
fn wake(task: u64, writing: bool, cancel: bool) -> bool {
    unsafe { os_thread_wake_v1(task, key(writing), cancel) }
}
impl Ledger {
    fn terminal(&mut self, id: u64) -> Option<&mut Terminal> {
        self.terminals.iter_mut().flatten().find(|t| t.id == id)
    }
    fn notify(&self, id: u64, writing: bool) {
        for m in &self.slots {
            if m.streams.session == id && id != 0 { wake(m.own.task, writing, false); }
        }
    }
    pub(super) fn wake_streams(&self, id: u64) { self.notify(id, false); self.notify(id, true); }
    fn input_busy(&self, id: u64) -> bool {
        self.slots.iter().any(|m| m.streams.session == id && m.own != m.leader && m.streams.local[0] != 0)
    }
    fn close_unused(&mut self, id: u64) {
        if !self.slots.iter().any(|m| m.streams.session == id && m.streams.valid()) {
            if let Some(t) = self.terminal(id) { t.close(2); }
        }
    }
    // Only on the permanent supervisor. A revoked worker cannot touch
    // the terminal again; the next poll disposes of both rings and lease.
    pub(super) fn cleanup(&mut self, id: u64) {
        if id == 0 { return; }
        if self.slots.iter().any(|m| m.original.session == id && m.leader == m.own) {
            self.close_unused(id);
        } else if let Some(slot) = self.terminals.iter_mut().find(|s| s.as_ref().is_some_and(|t| t.id == id)) {
            *slot = None;
        }
    }
}

// Validate the original approval even when every reader is parked and
// no byte is arriving. Do not keep any ledger borrow across the lookup.
fn refresh(g: &mut Guard, id: u64) -> bool {
    let s = g.store();
    let Some(m) = s.sessions.slots.iter().find(|m| m.streams.session == id && m.own == m.leader)
        .copied() else { s.sessions.cleanup(id); return false; };
    let live = s.slots.iter().any(|r| Owner::of(r) == m.own && r.parent == SUPERVISOR &&
        r.reason == NO_RETURN) && unsafe { os_scheduler_process_live_v1(m.own.task) };
    if live && super::authorized(g, m) {
        return true;
    }
    let sessions = &mut g.store().sessions;
    sessions.revoke(id);
    sessions.cleanup(id);
    false
}
pub(crate) fn poll(g: &mut Guard) {
    for i in 0..CAPACITY {
        if let Some(id) = g.store().sessions.terminals.get(i).and_then(|t| t.as_ref()).map(|t| t.id) {
            refresh(g, id);
        }
    }
}

impl Lease {
    pub(crate) fn handles(self) -> Handles {
        let [input, output, error] = self.local;
        Handles { input, output, error, send: 0, recv: 0 }
    }
    fn issue(g: &mut Guard, session: u64, generation: u64, mask: u32) -> Result<Self, u32> {
        let mut local = [0; 3];
        for (i, slot) in local.iter_mut().enumerate() {
            if mask & (1 << i) != 0 { *slot = g.store().handles.issue().map_err(|_| LIMIT)?; }
        }
        Ok(Self { session, generation, local })
    }
}

// Trusted absolute session ID from the login owner, never an image
// name or process number. Keep the pair private until publication.
#[no_mangle]
pub unsafe extern "C" fn os_process_session_pty_open_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>, id: u64, mask: u32, mode: u32,
) -> Start {
    if !(1..=7).contains(&mask) || mode > 3 || (mask & 1 == 0 && mode != 0) { return err(INVALID); }
    let Some(mut g) = Guard::enter() else { return err(CONTEXT); };
    if !g.supervisor { return err(CONTEXT); }
    let s = &g.store().sessions;
    if id <= s.last { return err(IDENTITY); }
    let Some(index) = s.terminals.iter().position(Option::is_none) else { return err(LIMIT); };
    let source = s.source;
    let Some(original) = source.and_then(|a| a.lookup(id)) else { return err(IDENTITY); };
    let t = match Terminal::open(index, id, mode) { Ok(t) => t, Err(e) => return err(e) };
    let streams = match Lease::issue(&mut g, id, t.generation, mask) {
        Ok(l) => l, Err(e) => return err(e),
    };
    let result = publish(&mut g, image, bytes, process_native::Input::plain(start, start_bytes),
                         continuation, Member { original, streams, ..EMPTY });
    if result.status == OK {
        let Some(slot @ None) = g.store().sessions.terminals.get_mut(index) else { invariant(); };
        *slot = Some(t);
    }
    result
}

#[no_mangle]
pub unsafe extern "C" fn os_process_session_pty_child_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>, extra_mask: u32, inherit: Handles,
) -> Start {
    if extra_mask > 0o777 || inherit.send | inherit.recv != 0 { return err(INVALID); }
    let Some(mut g) = Guard::enter() else { return err(CONTEXT); };
    let Some(verified) = current(&mut g) else { return err(IDENTITY); };
    let m = verified.member;
    if m.own != m.leader || m.original.flags & super::CHILDREN == 0 { return err(IDENTITY); }
    let mut mask = 0;
    for (i, (h, local)) in [inherit.input, inherit.output, inherit.error].into_iter()
        .zip(m.streams.local).enumerate() {
        if h == 0 { continue; }
        if h != local { return err(IDENTITY); }
        mask |= 1 << i;
    }
    let streams = if mask == 0 { Lease::NONE } else {
        let s = &mut verified.guard.store().sessions;
        if mask & 1 != 0 && s.input_busy(m.original.session) { return err(IDENTITY); }
        let Some(t) = s.terminal(m.original.session) else { return err(IDENTITY); };
        if t.generation != m.streams.generation || t.slave.is_null() || t.master.is_null() {
            return err(IDENTITY);
        }
        match Lease::issue(verified.guard, m.original.session, m.streams.generation, mask) {
            Ok(l) => l, Err(e) => return err(e),
        }
    };
    verified.child(image, bytes, process_native::Input::plain(start, start_bytes), continuation,
                   extra_mask, streams)
}

#[no_mangle]
pub extern "C" fn os_process_session_pty_handles_v1() -> Handles {
    Guard::enter().and_then(|mut g| current(&mut g).map(|v| v.member.streams))
        .unwrap_or(Lease::NONE).handles()
}

pub(crate) fn operations(g: &mut Guard) -> u64 {
    let Some(v) = current(g) else { return 0; };
    let [i, o, e] = v.member.streams.local;
    let mut mask = 0;
    if i != 0 { mask |= 1 << wire::READ; }
    if o | e != 0 { mask |= 1 << wire::WRITE; }
    if mask != 0 { mask |= 1 << wire::CLOSE; }
    #[cfg(os_installed_monotonic)]
    if v.guard.bound().is_some_and(|r| process_native::monotonic_app(r)) {
        mask |= 1 << wire::MONOTONIC_NS;
    }
    #[cfg(os_installed_sleep)]
    if v.guard.bound().is_some_and(|r| r.command) {
        mask |= 1 << wire::SLEEP_UNTIL;
    }
    // Both ordinary and command-enabled installed leaders use this
    // INFO path. Support does not imply that a label was published.
    #[cfg(os_installed_hostname)]
    if o != 0 && v.member.own == v.member.leader && v.guard.store().sessions.installed.registered() {
        mask |= 1 << wire::HOSTNAME;
    }
    mask
}

fn attempt(g: &mut Guard, plan: &Plan) -> Result<u64, u32> {
    let m = current(g).ok_or(wire::DENIED)?.member;
    let st = m.streams;
    let writing = st.writing(plan.subject).ok_or(wire::HANDLE)?;
    let s = &mut g.store().sessions;
    let index = s.slots.iter().position(|x| x.own == m.own).ok_or(wire::DENIED)?;
    if plan.operation == wire::CLOSE {
        let Some(slot) = s.slots.get_mut(index) else { invariant(); };
        let Some(n) = slot.streams.local.iter_mut().find(|n| **n == plan.subject) else { invariant(); };
        *n = 0;
        #[cfg(any(os_installed_output, os_installed_command_ipc))]
        if m.own == m.leader { s.installed.disconnect(st.session); }
        s.close_unused(st.session);
        return Ok(0);
    }
    if writing != (plan.operation == wire::WRITE) ||
        (!writing && m.own == m.leader && s.input_busy(st.session)) { return Err(wire::DENIED); }
    let t = s.terminal(m.original.session).ok_or(wire::DENIED)?;
    if t.generation != st.generation || st.session != t.id || t.slave.is_null() {
        return Err(wire::DENIED);
    }
    let x = pty::Transfer {
        api: t.module.api, owner: t.slave, slave: t.side(2), session: t.id, local: plan.subject,
        address: plan.address, bytes: plan.bytes, writing: u32::from(writing),
    };
    let space = process_native::sealed(index, m.own.space);
    let r = unsafe { os_user_space_native_stream_v1(space, m.own.task, x) };
    match r.status {
        delivery::DELIVERED => Ok(r.bytes.into()),
        delivery::BAD_LEASE => Err(wire::DENIED),
        delivery::BAD_BUFFER => Err(wire::RANGE),
        delivery::NOT_READY => Err(wire::AGAIN),
        pty::HANGUP => Err(wire::CLOSED),
        _ => Err(wire::IO),
    }
}

pub(crate) fn mapped(g: &mut Guard, plan: Plan) -> Reply {
    let err = |status: u32| Reply { status: status.into(), value: 0 };
    let task = g.task;
    if !g.store().sessions.slots.iter().any(|m| m.own.task == task && m.streams.session != 0) {
        return err(wire::UNAVAILABLE);
    }
    loop {
        match attempt(g, &plan) {
            Ok(value) => return Reply { status: 0, value },
            Err(wire::AGAIN) if plan.deadline != 0 => (),
            Err(e) => return err(e),
        }
        // Same outer guard through atomic registration; no session,
        // provider reference or user mapping borrow crosses the switch.
        match unsafe { os_thread_park_v1(key(plan.operation == wire::WRITE), plan.deadline) } {
            PARK_WAKE => (),
            PARK_TIMEOUT => return err(wire::TIMEOUT),
            PARK_CANCEL => return err(wire::CANCELLED),
            _ => return err(wire::IO),
        }
    }
}

fn supervisor(id: u64) -> Option<Guard> {
    let mut g = Guard::enter()?;
    (g.supervisor && id != 0 && refresh(&mut g, id)).then_some(g)
}
#[no_mangle]
pub extern "C" fn os_process_session_pty_input_v1(id: u64, n: u32, data: Data) -> u32 {
    let Some(mut g) = supervisor(id) else { return pty::OWNER; };
    let s = &mut g.store().sessions;
    if !s.slots.iter().any(|m| m.streams.session == id && m.streams.local[0] != 0) {
        return pty::CLOSED;
    }
    let Some(t) = s.terminal(id) else { return pty::OWNER; };
    if t.master.is_null() { return pty::CLOSED; }
    let Some(write) = t.module.api().write else { invariant(); };
    let status = unsafe { write(t.master, t.side(1), n, data) };
    if status == pty::OK { s.notify(id, false); }
    status
}

#[no_mangle]
pub extern "C" fn os_process_session_pty_output_v1(id: u64, n: u32) -> Read {
    let err = |status| Read { status, bytes: 0, payload: Data { data: [0; pty::BYTES] } };
    let Some(mut g) = supervisor(id) else { return err(pty::OWNER); };
    let s = &mut g.store().sessions;
    let Some(t) = s.terminal(id) else { return err(pty::OWNER); };
    if t.master.is_null() { return err(pty::CLOSED); }
    let Some(read) = t.module.api().read else { invariant(); };
    let r = unsafe { read(t.master, t.side(1), n) };
    if r.status == pty::OK { s.notify(id, true); }
    r
}

#[no_mangle]
pub extern "C" fn os_process_session_pty_hangup_v1(id: u64) -> u32 {
    let Some(mut g) = supervisor(id) else { return pty::OWNER; };
    let s = &mut g.store().sessions;
    let Some(t) = s.terminal(id) else { return pty::OWNER; };
    if t.master.is_null() { return pty::CLOSED; }
    t.close(1);
    #[cfg(any(os_installed_output, os_installed_command_ipc))]
    s.installed.disconnect(id);
    s.wake_streams(id);
    pty::OK
}

#[no_mangle]
pub extern "C" fn os_process_session_pty_cancel_v1(pid: u64) -> bool {
    let Some(mut g) = Guard::enter() else { return false; };
    g.supervisor && pid != 0 && g.store().sessions.slots.iter()
        .find(|m| m.own.pid == pid && m.streams.session != 0)
        .is_some_and(|m| wake(m.own.task, false, true) || wake(m.own.task, true, true))
}
