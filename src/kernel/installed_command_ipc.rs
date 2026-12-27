// D-028, installed ordinary session only. The shell owns a private inbox
// and a separate send-delegation locator. Each selected foreground child
// gets a fresh local SEND; no endpoint token is visible in user space.
use super::{invariant, os_installed_init_source_open_v1, process_native, retire,
    Claim, Guard, Member, Owner, Space, LIMIT};
use crate::{native_delivery as io, native_sessions::CHILDREN,
    native_values::{wire, Plan}, Principal};
use core::{ffi::c_void, ptr};

#[cfg(os_installed_command_policy)]
#[path = "installed_command_policy.rs"]
mod policy;

#[cfg(os_installed_command_trace)]
#[path = "installed_command_trace.rs"]
pub(crate) mod trace;

type Allow = unsafe extern "C" fn(session: u64, view: u64) -> bool;
extern "C" {
    fn os_ipc_open_v1(owner: u64) -> Principal;
    fn os_ipc_grant_v1(owner: u64, endpoint: u64, principal: u64, side: u32) -> Principal;
    fn os_ipc_revoke_v1(owner: u64, endpoint: u64, side: u32) -> u32;
    fn os_user_space_command_stage_ipc_v1(stage: Space, owner: *const c_void, task: u64,
        leader: u64, lease: io::Lease) -> bool;
    fn os_user_space_native_message_v1(space: Space, task: u64, x: io::Transfer) -> io::Receipt;
}
const _: () = assert!(wire::IPC_BYTES as usize == io::BYTES);
static QUEUE: u8 = 9;
fn key() -> *const c_void { ptr::addr_of!(QUEUE).cast() }
fn wake(task: u64, cancel: bool) -> bool {
    unsafe { crate::os_thread_wake_v1(task, key(), cancel) }
}

// Only the private manager owns the endpoint. Drop also rolls back a
// partially granted pair and wipes any unread data on receiver loss.
struct Manager(u64);
impl Drop for Manager {
    fn drop(&mut self) { retire(self.0); }
}
struct Pipe { manager: Manager, endpoint: u64, recv: u64, send: u64, pending: u32 }
#[derive(Clone, Copy)]
struct Writer { child: Owner, local: u64 }
#[derive(Clone, Copy)]
pub(super) struct Locals { delegate: u64, inbox: u64 }

pub(in crate::native_sessions) struct State {
    allow: Option<Allow>, parent: Owner, session: u64, pty: u64,
    locals: Locals, writer: Option<Writer>, pipe: Option<Pipe>,
    #[cfg(os_installed_command_trace)]
    trace: trace::Observation,
}
impl State {
    pub(super) const EMPTY: Self = Self {
        allow: None, parent: Owner::NONE, session: 0, pty: 0,
        locals: Locals { delegate: 0, inbox: 0 }, writer: None, pipe: None,
        #[cfg(os_installed_command_trace)]
        trace: trace::Observation::NEW,
    };

    fn belongs(&self, m: Member) -> bool {
        self.parent == m.leader && self.session == m.original.session &&
            self.session == m.streams.session && self.pty == m.streams.generation &&
            m.original.flags & CHILDREN != 0
    }

    pub(super) fn bind(&mut self, parent: Owner, session: u64, pty: u64, locals: Option<Locals>) {
        if self.parent != Owner::NONE { invariant(); }
        if let Some(locals) = locals {
            *self = Self { allow: self.allow, parent, session, pty, locals,
                #[cfg(os_installed_command_trace)]
                trace: self.trace.retired(),
                ..Self::EMPTY };
        }
    }

    // Closing the parent side always discards the old manager, including
    // the FIFO. The permanent supervisor policy is not a session right.
    pub(super) fn revoke(&mut self) {
        if let Some(w) = self.writer { wake(w.child.task, false); }
        if self.parent != Owner::NONE { wake(self.parent.task, false); }
        *self = Self { allow: self.allow,
            #[cfg(os_installed_command_trace)]
            trace: self.trace.retired(),
            ..Self::EMPTY };
    }

    fn close_send(&mut self) {
        self.writer = None;
        if let Some(p) = &self.pipe {
            if unsafe { os_ipc_revoke_v1(p.manager.0, p.endpoint, io::SEND) } != io::IPC_OK {
                invariant();
            }
            if p.pending == 0 { self.pipe = None; }
        }
        wake(self.parent.task, false);
    }

    pub(in crate::native_sessions) fn detached(&mut self, m: Member) {
        if self.writer.is_some_and(|w| w.child == m.own) {
            if !self.belongs(m) { invariant(); }
            self.close_send();
        }
    }
}
fn state(g: &mut Guard) -> &mut State { &mut g.store().sessions.installed.ipc }

/// # Safety
/// Permanent trusted deployment policy only, see installed_command_ipc.h.
#[no_mangle]
pub unsafe extern "C" fn os_process_command_ipc_policy_v1(allow: Option<Allow>) -> bool {
    if allow.is_none() || !os_installed_init_source_open_v1() { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().issued != 0 || state(&mut g).allow.is_some() { return false; }
    state(&mut g).allow = allow;
    true
}

#[no_mangle]
pub extern "C" fn os_process_command_ipc_cancel_v1(session: u64, side: u32) -> bool {
    let Some(mut g) = super::super::supervisor(session) else { return false; };
    let s = state(&mut g);
    if s.session != session { return false; }
    match side {
        io::RECV => wake(s.parent.task, true),
        io::SEND => s.writer.is_some_and(|w| wake(w.child.task, true)),
        _ => false,
    }
}

pub(super) fn offer(g: &mut Guard, login: &Claim) -> Result<Option<Locals>, u32> {
    let grant = login.grant;
    if grant.flags & CHILDREN == 0 { return Ok(None); }
    #[cfg(os_installed_command_policy)]
    if !policy::matches_account(login.claim, login.account, grant.uid, grant.gid) {
        return Ok(None);
    }
    if !state(g).allow.is_some_and(|allow| unsafe { allow(grant.session, grant.view) }) {
        return Ok(None);
    }
    let mut issue = || g.store().handles.issue().map_err(|_| LIMIT);
    Ok(Some(Locals { delegate: issue()?, inbox: issue()? }))
}

impl Locals {
    // Additional locators, not startup IPC slots (which may hold MHO1).
    pub(super) fn arguments(self, original: &[u8; 46]) -> [u8; 90] {
        let mut out = [0; 90];
        for (a,b) in out.iter_mut().zip(original) { *a = *b; }
        out[2] = 90;
        out[4] = 5;
        out[46] = 20;
        out[68] = 20;
        let decimal = |slot: &mut [u8], mut id: u64| {
            for b in slot.iter_mut().rev() {
                *b = b'0' + (id % 10) as u8;
                id /= 10;
            }
        };
        decimal(&mut out[48..68], self.delegate);
        decimal(&mut out[70..], self.inbox);
        out
    }

    pub(super) fn stage(self, stage: Space, owner: *const c_void, task: u64, principal: u64) -> bool {
        let lease = io::Lease { principal, local: self.inbox, side: io::RECV, reserved: 0 };
        unsafe { os_user_space_command_stage_ipc_v1(stage, owner, task, 0, lease) }
    }
}

// A subsequent command must not inherit the previous sender's queue.
// WAIT alone never publishes a fresh sender over uncollected data.
fn available(s: &State, m: Member) -> bool {
    s.belongs(m) && m.own == s.parent && s.locals.delegate != 0 && s.locals.inbox != 0 &&
        s.writer.is_none() && s.pipe.is_none()
}

pub(super) fn authorize(g: &mut Guard, m: Member, supplied: &[u8; 40],
                        whitelist: &mut [u8; 40]) -> Result<bool, u32> {
    let mut word = [0; 8];
    for (a,b) in word.iter_mut().zip(supplied.iter().skip(24)) { *a = *b; }
    let local = u64::from_le_bytes(word);
    if local == 0 { return Ok(false); }
    let s = state(g);
    if !available(s, m) || local != s.locals.delegate { return Err(wire::DENIED); }
    for (a,b) in whitelist.iter_mut().skip(24).zip(word) { *a = b; }
    Ok(true)
}

fn token(p: Principal) -> Result<u64, u32> {
    const IPC_LIMIT: u32 = 5;
    if p.status == IPC_LIMIT { return Err(wire::LIMIT); }
    if p.status != io::IPC_OK { return Err(wire::IO); }
    if p.token == 0 || p.reserved != 0 { invariant(); }
    Ok(p.token)
}

pub(super) struct Prepared(Pipe, Writer);
pub(super) fn prepare(g: &mut Guard, m: Member, stage: Space, target: Space,
                      child: Owner, local: u64) -> Result<Option<Prepared>, u32> {
    if local == 0 { return Ok(None); }
    if !available(state(g), m) { return Err(wire::DENIED); }
    let lease = io::Lease { principal: child.principal, local, side: io::SEND, reserved: 0 };
    if !unsafe { os_user_space_command_stage_ipc_v1(stage, target.owner, child.task, m.own.task, lease) } {
        return Err(wire::DENIED);
    }
    let manager = Manager(token(unsafe { crate::os_ipc_register_v1() })?);
    let endpoint = token(unsafe { os_ipc_open_v1(manager.0) })?;
    let grant = |who, side| token(unsafe { os_ipc_grant_v1(manager.0, endpoint, who, side) });
    let recv = grant(m.own.principal, io::RECV)?;
    let send = grant(child.principal, io::SEND)?;
    Ok(Some(Prepared(Pipe { manager, endpoint, recv, send, pending: 0 }, Writer { child, local })))
}
impl Prepared {
    pub(super) fn publish(self, g: &mut Guard) {
        let s = state(g);
        if s.writer.is_some() || s.pipe.is_some() { invariant(); }
        s.pipe = Some(self.0);
        s.writer = Some(self.1);
        #[cfg(os_installed_command_trace)]
        s.trace.published(self.1);
    }
}

pub(crate) fn operations(g: &mut Guard, leader: bool) -> u64 {
    let s = state(g);
    if leader && s.locals.inbox != 0 { (1 << wire::RECV) | (1 << wire::CLOSE) }
    else if leader && s.locals.delegate != 0 { 1 << wire::CLOSE }
    else if !leader && s.writer.is_some() { (1 << wire::SEND) | (1 << wire::CLOSE) }
    else { 0 }
}

fn attempt(g: &mut Guard, leader: bool, p: &Plan) -> Result<u64, u32> {
    // Recheck the original session, parent, sealed task and PTY generation
    // on every attempt, including after an actual scheduler wake.
    let m = super::super::current(g).ok_or(wire::DENIED)?.member;
    let i = g.store().slots.iter().position(|r| Owner::of(r) == m.own &&
        r.shell == leader && r.command != leader).ok_or(wire::DENIED)?;
    let space = process_native::sealed(i, m.own.space);
    let s = state(g);
    if !s.belongs(m) || (m.own == s.parent) != leader { return Err(wire::DENIED); }
    let close = p.operation == wire::CLOSE;
    let side = if leader {
        if p.subject == s.locals.delegate {
            if !close { return Err(wire::DENIED); }
            s.locals.delegate = 0;
            return Ok(0);
        }
        if p.subject != s.locals.inbox { return Err(wire::HANDLE); }
        if close {
            s.locals.inbox = 0;
            s.pipe = None;
            if let Some(w) = s.writer { wake(w.child.task, false); }
            return Ok(0);
        }
        if p.operation != wire::RECV { return Err(wire::DENIED); }
        io::RECV
    } else {
        if !s.writer.is_some_and(|w| w.child == m.own && w.local == p.subject) {
            return Err(wire::HANDLE);
        }
        if close { s.close_send(); return Ok(0); }
        if p.operation != wire::SEND { return Err(wire::DENIED); }
        io::SEND
    };
    let pipe = s.pipe.as_mut().ok_or(wire::CLOSED)?;
    let x = io::Transfer {
        lease: io::Lease { principal: m.own.principal, local: p.subject, side, reserved: 0 },
        endpoint: pipe.endpoint, grant: if leader { pipe.recv } else { pipe.send },
        address: p.address, bytes: p.bytes, reserved: 0,
    };
    let r = unsafe { os_user_space_native_message_v1(space, m.own.task, x) };
    match r.status {
        io::DELIVERED => {
            if leader {
                let Some(left) = pipe.pending.checked_sub(1) else { invariant(); };
                pipe.pending = left;
                if let Some(w) = s.writer { wake(w.child.task, false); }
                else if left == 0 { s.pipe = None; }
            } else {
                pipe.pending += 1;
                wake(s.parent.task, false);
            }
            Ok(r.bytes.into())
        }
        io::BAD_LEASE => Err(wire::DENIED),
        io::BAD_BUFFER => Err(wire::RANGE),
        io::NOT_READY => Err(wire::AGAIN),
        _ => Err(wire::IO),
    }
}

pub(crate) fn dispatch(g: &mut Guard, leader: bool, p: &Plan) -> Option<wire::Reply> {
    if !matches!(p.operation, wire::SEND | wire::RECV | wire::CLOSE) || p.subject == 0 {
        return None;
    }
    let s = state(g);
    if leader {
        if p.subject != s.locals.inbox && p.subject != s.locals.delegate { return None; }
    } else if !s.writer.is_some_and(|w| w.local == p.subject) { return None; }
    let error = |status: u32| wire::Reply { status: status.into(), value: 0 };
    loop {
        match attempt(g, leader, p) {
            Ok(value) => return Some(wire::Reply { status: 0, value }),
            Err(wire::AGAIN) if p.deadline != 0 => (),
            Err(status) => return Some(error(status)),
        }
        // The guard protects atomic park and the same absolute deadline.
        // No Pipe, mapping, session or user buffer borrow spans a switch.
        match unsafe { crate::os_thread_park_v1(key(), p.deadline) } {
            crate::PARK_WAKE => (),
            crate::PARK_TIMEOUT => return Some(error(wire::TIMEOUT)),
            crate::PARK_CANCEL => return Some(error(wire::CANCELLED)),
            _ => return Some(error(wire::IO)),
        }
    }
}
