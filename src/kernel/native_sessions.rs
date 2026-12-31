// D-028: optional, kernel-private ordinary identity bindings. The process
// ledger is the only writer. No password, account database or disk access.
use super::{create_locked, invariant, process_native, Entry, Guard, Record, Start,
            CAPACITY, CONTEXT, IDENTITY, INVALID, NO_RETURN, OK, SUPERVISOR};
use core::{mem::size_of, ptr};

#[cfg(os_native_streams)]
#[path = "native_session_pty.rs"]
pub(super) mod pty;

const CHILDREN: u32 = 1;
const GROUPS: usize = 7;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Grant {
    session: u64, view: u64, uid: u32, gid: u32, extra: [u32; GROUPS],
    count: u32, umask: u32, flags: u32,
}
#[repr(C)]
pub struct Effective { status: u32, reserved: u32, grant: Grant }
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    version: u32, size: u32,
    ready_view: Option<unsafe extern "C" fn() -> u64>,
    approved: Option<unsafe extern "C" fn(u64) -> Grant>,
}
const _: () = assert!(size_of::<Grant>() == 64 && size_of::<Effective>() == 72 &&
                     size_of::<Source>() == 24);
extern "C" { fn os_scheduler_process_live_v1(task: u64) -> bool; }

impl Grant {
    const EMPTY: Self = Self { session: 0, view: 0, uid: 0, gid: 0,
        extra: [0; GROUPS], count: 0, umask: 0, flags: 0 };

    fn valid(&self) -> bool {
        let ordinary = |n| (1000..u32::MAX).contains(&n);
        if !ordinary(self.uid) || !ordinary(self.gid) || self.umask > 0o777 ||
           self.flags & !CHILDREN != 0 || self.count > GROUPS as u32 { return false; }
        let mut last = 0;
        for (i, &g) in self.extra.iter().enumerate() {
            if i < self.count as usize {
                if !ordinary(g) || g <= last || g == self.gid { return false; }
                last = g;
            } else if g != 0 { return false; }
        }
        true
    }

    fn same(&self, other: &Self) -> bool {
        self.session == other.session && self.view == other.view &&
        self.uid == other.uid && self.gid == other.gid && self.count == other.count &&
        self.umask == other.umask && self.flags == other.flags &&
        self.extra.iter().zip(other.extra.iter()).all(|(a, b)| a == b)
    }
}

impl Source {
    // SAFETY: the registered authorities are permanent BSP providers.
    // Neither callback runs while any ledger reference is live.
    fn lookup(self, id: u64) -> Option<Grant> {
        if id == 0 { return None; }
        let view = unsafe { self.ready_view?() };
        if view == 0 { return None; }
        let g = unsafe { self.approved?(id) };
        (g.view == view && g.session == id && g.valid()).then_some(g)
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct Owner { pid: u64, task: u64, space: u64, principal: u64 }
impl Owner {
    const NONE: Self = Self { pid: 0, task: 0, space: 0, principal: 0 };
    fn of(r: &Record) -> Self {
        Self { pid: r.pid, task: r.task, space: r.space, principal: r.principal }
    }
}
#[derive(Clone, Copy)]
struct Member {
    own: Owner, leader: Owner, original: Grant, mask: u32,
    #[cfg(os_native_streams)]
    streams: crate::native_stream::Lease,
}
const EMPTY: Member = Member {
    own: Owner::NONE, leader: Owner::NONE, original: Grant::EMPTY, mask: 0,
    #[cfg(os_native_streams)]
    streams: crate::native_stream::Lease::NONE,
};

pub(super) struct Ledger {
    source: Option<Source>, last: u64, slots: [Member; CAPACITY],
    #[cfg(os_native_streams)]
    terminals: [Option<pty::Terminal>; CAPACITY],
    #[cfg(all(os_installed_init, os_native_streams))]
    installed: pty::installed::State,
}
impl Ledger {
    pub(super) const fn new() -> Self {
        Self { source: None, last: 0, slots: [EMPTY; CAPACITY],
               #[cfg(os_native_streams)]
               terminals: [const { None }; CAPACITY],
               #[cfg(all(os_installed_init, os_native_streams))]
               installed: pty::installed::State::EMPTY }
    }
    #[cfg(all(os_installed_login_files, os_native_streams))]
    pub(crate) fn login_source(&self) -> bool {
        self.source.is_none() && self.installed.registered()
    }
    fn revoke(&mut self, id: u64) -> bool {
        if id == 0 { return false; }
        #[cfg(os_native_streams)]
        self.wake_streams(id);
        #[cfg(all(os_installed_init, os_native_streams))]
        self.installed.revoke(id);
        let mut changed = false;
        for slot in &mut self.slots {
            if slot.original.session == id {
                #[cfg(os_installed_sleep)]
                pty::installed::command::wake_sleep(slot.own.task);
                *slot = EMPTY;
                changed = true;
            }
        }
        changed
    }
    pub(super) fn detach(&mut self, index: usize, r: &Record) {
        let Some(slot) = self.slots.get_mut(index) else { invariant(); };
        if slot.own == Owner::NONE { return; }
        if slot.own != Owner::of(r) { invariant(); }
        let id = slot.original.session;
        #[cfg(os_installed_output)]
        if r.command {
            pty::installed::output::detached(&mut self.installed.output, *slot, r.reason, r.value);
        }
        #[cfg(os_installed_command_ipc)]
        if r.command { self.installed.ipc.detached(*slot); }
        if slot.own == slot.leader { self.revoke(id); } else { *slot = EMPTY; }
        #[cfg(os_native_streams)]
        self.cleanup(id);
    }
}

// A usable binding borrows the same guard until the child is published.
// Private and non-Copy: neither the guard nor the right to delegate can be
// returned by the diagnostic interface, stored in a record or carried over
// a scheduler switch.
struct Verified<'a> { guard: &'a mut Guard, member: Member }

impl Verified<'_> {
    fn diagnostic(self) -> Grant {
        let m = self.member;
        let mut grant = m.original;
        if m.own != m.leader { grant.flags = 0; grant.umask |= m.mask; }
        grant
    }

    unsafe fn child(self, image: *const u8, bytes: usize, input: process_native::Input,
                    continuation: Option<Entry>, mask: u32,
                    #[cfg(os_native_streams)] streams: crate::native_stream::Lease) -> Start {
        let m = self.member;
        if m.own != m.leader || m.original.flags & CHILDREN == 0 { return err(IDENTITY); }
        publish(self.guard, image, bytes, input, continuation, Member {
            mask, #[cfg(os_native_streams)] streams, ..m
        })
    }
}

// Never satisfy a deployment reservation from a generic source or let
// a generic session be mistaken for a role-approved installed program.
fn authorized(g: &mut Guard, member: Member) -> bool {
    #[cfg(all(os_installed_init, os_native_streams))]
    if g.store().sessions.installed.registered() {
        return pty::installed::authorized(g, member);
    }
    let source = g.store().sessions.source;
    source.and_then(|a| a.lookup(member.original.session))
        .is_some_and(|a| member.original.same(&a))
}

// Check the actual current task, sealed mapping generation and ledger owner.
// A returned or EXITED leader invalidates every child before off-stack reap.
fn current(g: &mut Guard) -> Option<Verified<'_>> {
    let (r, _) = process_native::current(g)?;
    let (owner, parent) = (Owner::of(r), r.parent);
    let s = g.store();
    let m = *s.sessions.slots.iter().find(|m| m.own == owner)?;
    let expected_parent = if m.own == m.leader { SUPERVISOR } else { m.leader.pid };
    let live = parent == expected_parent && s.slots.iter().any(|r|
        r.parent == SUPERVISOR && r.task != 0 && Owner::of(r) == m.leader &&
        r.entry.is_none() && r.reason == NO_RETURN);
    if !live || !unsafe { os_scheduler_process_live_v1(m.leader.task) } ||
       !authorized(g, m) {
        g.store().sessions.revoke(m.original.session);
        return None;
    }
    Some(Verified { guard: g, member: m })
}

#[no_mangle]
pub unsafe extern "C" fn os_process_session_source_v1(source: Source) -> bool {
    if source.version != 1 || source.size as usize != size_of::<Source>() ||
       source.ready_view.is_none() || source.approved.is_none() { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().sessions.source.is_some() { return false; }
    #[cfg(all(os_installed_init, os_native_streams))]
    if g.store().sessions.installed.registered() { return false; }
    g.store().sessions.source = Some(source);
    true
}

fn err(status: u32) -> Start { Start { pid: 0, status, reserved: 0 } }

// Same ledger guard from pre-approval through final binding. create_locked
// either rolls back all resources or returns the still-unrunnable main task.
// No fallible step after it succeeds, and never bind by a caller-supplied PID.
unsafe fn publish(g: &mut Guard, image: *const u8, bytes: usize, input: process_native::Input,
                  continuation: Option<Entry>, mut m: Member) -> Start {
    let started = create_locked(g, image, bytes, continuation, ptr::null(), Some(input),
        #[cfg(os_native_streams)] m.streams);
    if started.status != OK { return started; }
    let s = g.store();
    let Some((index, r)) = s.slots.iter().enumerate().find(|(_, r)| r.pid == started.pid)
        else { invariant(); };
    let Some(slot) = s.sessions.slots.get_mut(index) else { invariant(); };
    if slot.own != Owner::NONE || r.pid == 0 || r.task == 0 || r.space == 0 ||
       r.principal == 0 || r.native_bytes == 0 || r.entry.is_none() { invariant(); }
    // No session constructor can opt into a built-in role, a service,
    // or a different parent via a prepared image or startup block.
    #[cfg(os_native_gate)]
    if r.executable() { invariant(); }
    if !r.owned_by(ptr::null()) || r.parent != m.leader.pid { invariant(); }
    m.own = Owner::of(r);
    if m.leader == Owner::NONE {
        m.leader = m.own;
        s.sessions.last = m.original.session;
    }
    *slot = m;
    started
}

#[no_mangle]
pub unsafe extern "C" fn os_process_session_open_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>, id: u64,
) -> Start {
    let Some(mut g) = Guard::enter() else { return err(CONTEXT); };
    if !g.supervisor { return err(CONTEXT); }
    if id <= g.store().sessions.last { return err(IDENTITY); }
    let Some(source) = g.store().sessions.source else { return err(IDENTITY); };
    let Some(original) = source.lookup(id) else { return err(IDENTITY); };
    publish(&mut g, image, bytes, process_native::Input::plain(start, start_bytes),
            continuation, Member { original, ..EMPTY })
}

#[no_mangle]
pub unsafe extern "C" fn os_process_session_child_v1(
    image: *const u8, bytes: usize, start: *const u8, start_bytes: u32,
    continuation: Option<Entry>, mask: u32,
) -> Start {
    if mask > 0o777 { return err(INVALID); }
    let Some(mut g) = Guard::enter() else { return err(CONTEXT); };
    let Some(m) = current(&mut g) else { return err(IDENTITY); };
    m.child(image, bytes, process_native::Input::plain(start, start_bytes), continuation, mask,
            #[cfg(os_native_streams)] crate::native_stream::Lease::NONE)
}

#[no_mangle]
pub extern "C" fn os_process_session_current_v1() -> Effective {
    let Some(grant) = Guard::enter().and_then(|mut g| current(&mut g).map(Verified::diagnostic)) else {
        let grant = Grant { uid: u32::MAX, gid: u32::MAX, ..Grant::EMPTY };
        return Effective { status: IDENTITY, reserved: 0, grant };
    };
    Effective { status: OK, reserved: 0, grant }
}

#[no_mangle]
pub extern "C" fn os_process_session_revoke_v1(id: u64) -> bool {
    Guard::enter().is_some_and(|mut g| g.supervisor && {
        let s = &mut g.store().sessions;
        let changed = s.revoke(id);
        #[cfg(os_native_streams)]
        s.cleanup(id);
        changed
    })
}
