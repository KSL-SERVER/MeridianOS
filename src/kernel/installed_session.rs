// Trusted post-redemption transaction. A checked password, an image,
// an account name, or even a ready logind alone cannot grant a session.
use super::{err, invariant, process_native, Guard, Lease, Member, Owner, Start, Terminal,
    CONTEXT, IDENTITY, NO_RETURN, OK, SUPERVISOR};
use super::super::Grant;
use crate::{reaper, retire, Record, Space, IMAGE, LIMIT, THREAD};
use crate::process_init::{children::{ready_login, Login}, values::{Epoch, Identity, Owner as Subject}};
use core::{ffi::c_void, mem::size_of, ptr};

#[cfg(os_installed_hostname)]
#[path = "installed_hostname.rs"]
mod hostname;
#[cfg(os_installed_command)]
#[path = "installed_command.rs"]
pub(crate) mod command;
#[cfg(os_installed_command_ipc)]
#[path = "installed_command_ipc.rs"]
pub(crate) mod ipc;
#[cfg(os_installed_output)]
#[path = "installed_output.rs"]
pub(crate) mod output;

const SHELL: u32 = 1; // MRDSYS fixed role
const LINE_ECHO: u32 = 2; // fresh ordinary PTY, never the secure input buffer
const ARGS: &[u8] = b"\x01\0\x18\0\x02\0\0\0\x0a\0/bin/mrdsh\x02\0-i";
const NONE: Subject = Subject { pid: 0, task: 0, space: 0, principal: 0 };
static STAGING: u8 = 5; // neither a live address-space owner nor a wait key

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Claim {
    init: Identity, logind: Identity, input: u64, output: u64, error: u64, root: u64, home: u64,
    terminal: u64, request: u64, claim: u64, account: u64, password: u64, deadline: u64,
    grant: Grant,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Binding { login: Claim, leader: Subject, pty: u64 }

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    version: u32, size: u32,
    take: Option<unsafe extern "C" fn(*mut Claim) -> bool>,
    current: Option<unsafe extern "C" fn() -> Binding>,
    commit: Option<unsafe extern "C" fn(*const Binding) -> bool>,
    release: Option<unsafe extern "C" fn(*const Claim)>,
}
const _: () = assert!(size_of::<Claim>() == 344 && size_of::<Binding>() == 384 &&
    size_of::<Source>() == 40 && ARGS.len() == 24);

type Stage = unsafe extern "C" fn(Epoch, u32, *const u8, usize) -> bool;
extern "C" {
    fn os_installed_init_source_open_v1() -> bool;
    fn os_installed_borrow_shell_v1(epoch: Epoch, init: u64, stage: Stage) -> bool;
    fn os_scheduler_installed_reserve_v1(space: Space, role: u32) -> u64;
    fn os_scheduler_init_finish_v1(task: u64, space: Space, commit: bool);
    fn os_user_space_shell_seal_v1(space: Space, owner: *const c_void,
        reaper: *const c_void, task: u64, streams: Lease) -> bool;
    fn os_user_space_shell_live_v1(space: Space, task: u64, session: u64, pty: u64) -> bool;
    fn os_installed_sha256_v1(data: *const u8, length: u32, out: *mut [u8; 32]) -> bool;
    fn os_ticks() -> u64;
    static os_process_tick_hz_v1: u32;
}

pub(in crate::native_sessions) struct State {
    #[cfg(os_installed_command)]
    image: command::Image,
    #[cfg(os_installed_command)]
    waiting: Option<usize>, // direct child's process slot, only while the shell parks
    #[cfg(os_installed_command_ipc)]
    pub(in crate::native_sessions) ipc: ipc::State,
    #[cfg(os_installed_output)]
    pub(in crate::native_sessions) output: output::State,
    #[cfg(os_installed_hostname)]
    name: hostname::Name,
    #[cfg(os_installed_verifier)]
    synchronous: bool,
    source: Option<Source>, service: u64, sequence: u64,
    pending: Option<Claim>, staged: Option<Space>, live: Option<Binding>,
}
impl State {
    pub(in crate::native_sessions) const EMPTY: Self = Self {
        #[cfg(os_installed_command)]
        image: command::Image::EMPTY,
        #[cfg(os_installed_command)]
        waiting: None,
        #[cfg(os_installed_command_ipc)]
        ipc: ipc::State::EMPTY,
        #[cfg(os_installed_output)]
        output: output::State::EMPTY,
        #[cfg(os_installed_hostname)]
        name: hostname::Name::EMPTY,
        #[cfg(os_installed_verifier)]
        synchronous: false,
        source: None, service: 0, sequence: 0, pending: None, staged: None, live: None,
    };
    pub(in crate::native_sessions) fn registered(&self) -> bool { self.source.is_some() }

    #[cfg(any(os_installed_output, os_installed_command_ipc))]
    pub(super) fn disconnect(&mut self, id: u64) {
        if self.live.is_some_and(|b| b.login.grant.session == id) {
            #[cfg(os_installed_output)]
            self.output.revoke();
            #[cfg(os_installed_command_ipc)]
            self.ipc.revoke();
        }
    }

    pub(in crate::native_sessions) fn revoke(&mut self, id: u64) {
        if self.live.is_some_and(|b| b.login.grant.session == id) {
            let (Some(binding), Some(source)) = (self.live.take(), self.source) else { invariant(); };
            #[cfg(os_installed_command)]
            {
                self.image.clear();
                // Stream and mailbox wakes cannot release a process WAIT.
                // Ask the original leader to recheck, without claiming a
                // child exit or overriding an earlier timeout/cancellation.
                if let Some(i) = self.waiting.take() {
                    unsafe { crate::os_thread_wake_v1(binding.leader.task, crate::key(i), false); }
                }
            }
            #[cfg(os_installed_output)]
            self.output.revoke();
            #[cfg(os_installed_command_ipc)]
            self.ipc.revoke();
            #[cfg(os_installed_hostname)]
            { self.name = hostname::Name::EMPTY; }
            source.cancel(&binding.login);
        }
    }
}

impl Source {
    fn cancel(self, login: &Claim) {
        let Some(release) = self.release else { invariant(); };
        unsafe { release(login); }
    }
    // Finish comparing the complete callback result before re-entering
    // the service chain. A HOME read may already be deep in the VFS.
    #[inline(never)]
    fn confirms(self, expected: &Binding) -> bool {
        let Some(current) = self.current else { return false; };
        let actual = unsafe { current() };
        actual.same(expected)
    }

    fn matches(self, g: &mut Guard, expected: &Binding) -> bool {
        if !self.confirms(expected) { return false; }
        let Some(ready) = ready_login(g.store()) else { return false; };
        expected.login.belongs_to(ready)
    }
}
impl Binding {
    fn same(&self, other: &Self) -> bool {
        let (a, b) = (&self.login, &other.login);
        self.leader == other.leader && self.pty == other.pty &&
            a.init == b.init && a.logind == b.logind && a.input == b.input &&
            a.output == b.output && a.error == b.error && a.root == b.root && a.home == b.home &&
            a.terminal == b.terminal && a.request == b.request && a.claim == b.claim &&
            a.account == b.account && a.password == b.password && a.deadline == b.deadline &&
            a.grant.same(&b.grant)
    }
}

impl Claim {
    fn belongs_to(&self, ready: Login) -> bool {
        ready.init == self.init && ready.worker == self.logind && ready.input == self.input &&
            ready.output == self.output && ready.error == self.error && ready.root == self.root &&
            ready.home == self.home
    }
    fn timely(&self) -> bool {
        let now = unsafe { os_ticks() };
        self.deadline != u64::MAX && now < self.deadline &&
            self.deadline - now <= 30 * u64::from(unsafe { os_process_tick_hz_v1 })
    }
    fn held(&self, g: &mut Guard, source: Source) -> bool {
        source.matches(g, &Binding { login: *self, leader: NONE, pty: 0 }) && self.timely()
    }
}

// No generic provider lookup or caller-selected session can stand in for
// the protected reservation. The process ledger already matched the real
// leader and the sealed map, or observed the actual supervisor-owned PTY.
pub(in crate::native_sessions) fn authorized(g: &mut Guard, m: Member) -> bool {
    let state = &g.store().sessions.installed;
    let (Some(binding), Some(source)) = (state.live, state.source) else { return false; };
    let owner = binding.leader;
    let Some(index) = g.store().slots.iter().position(|r| r.shell && Owner::of(r) == m.leader)
        else { return false; };
    let sealed = process_native::sealed(index, owner.space);
    m.leader == (Owner { pid: owner.pid, task: owner.task, space: owner.space,
                         principal: owner.principal }) &&
        m.original.same(&binding.login.grant) &&
        ((m.own != m.leader && m.streams.session == 0) ||
            (m.streams.session == m.original.session && m.streams.generation == binding.pty)) &&
        unsafe { os_user_space_shell_live_v1(sealed, owner.task, m.original.session, binding.pty) } &&
        source.matches(g, &binding)
}

// Before each user turn and each call, including turns without I/O.
pub(crate) fn active(g: &mut Guard) -> bool {
    super::current(g).is_some_and(|v| v.member.own == v.member.leader)
}

// Same installed-only leader and live PTY as normal output. No access
// via the generic session source, command child, or an arbitrary label.
#[cfg(os_installed_hostname)]
pub(crate) fn hostname_word(g: &mut Guard, index: u64) -> Option<u64> {
    let m = super::current(g)?.member;
    if m.own != m.leader || m.streams.local[1] == 0 { return None; }
    let s = &mut g.store().sessions;
    let t = s.terminal(m.original.session)?;
    if t.generation != m.streams.generation || t.master.is_null() || t.slave.is_null() {
        return None;
    }
    s.installed.name.word(m.original.session, m.original.view, index)
}

/// # Safety
/// Register only trusted permanent providers conforming to installed_session.h.
#[no_mangle]
pub unsafe extern "C" fn os_process_login_source_v1(source: Source) -> bool {
    register(source, #[cfg(os_installed_verifier)] false)
}

// Same table, disjoint admission. An ordinary poll cannot consume an
// offer owned by the private synchronous dispatcher, or vice versa.
#[cfg(os_installed_verifier)]
#[no_mangle]
unsafe extern "C" fn os_process_login_issuer_v1(source: Source) -> bool {
    register(source, true)
}

unsafe fn register(source: Source, #[cfg(os_installed_verifier)] synchronous: bool) -> bool {
    if source.version != 1 || source.size as usize != size_of::<Source>() ||
        source.take.is_none() || source.current.is_none() || source.commit.is_none() ||
        source.release.is_none() || !os_installed_init_source_open_v1() { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().issued != 0 { return false; }
    let sessions = &mut g.store().sessions;
    if sessions.source.is_some() || sessions.installed.registered() { return false; }
    #[cfg(os_installed_verifier)]
    { sessions.installed.synchronous = synchronous; }
    sessions.installed.source = Some(source);
    true
}

// No generic session source or previous issuance can qualify. This
// reports static registration only, never a live approval or session.
#[cfg(os_installed_login_files)]
#[no_mangle]
pub extern "C" fn os_process_login_source_registered_v1() -> bool {
    if !unsafe { os_installed_init_source_open_v1() } { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().issued != 0 { return false; }
    let sessions = &g.store().sessions;
    sessions.source.is_none() && sessions.installed.registered()
}

fn reserve(g: &mut Guard, #[cfg(os_installed_verifier)] expected: Option<&Claim>)
    -> Option<(Source, Claim)> {
    if !g.supervisor || g.store().slots.iter().any(|r| r.shell && r.task != 0) { return None; }
    let s = &g.store().sessions.installed;
    if s.pending.is_some() || s.staged.is_some() || s.live.is_some() { return None; }
    #[cfg(os_installed_verifier)]
    if s.synchronous != expected.is_some() { return None; }
    let source = s.source?;
    let ready = ready_login(g.store())?;
    // All-zero is an invalid claim; even a partial write fails closed.
    let mut login: Claim = unsafe { core::mem::zeroed() };
    if !unsafe { source.take?(&mut login) } { return None; }
    #[cfg(os_installed_verifier)]
    if let Some(original) = expected {
        let actual = Binding { login, leader: NONE, pty: 0 };
        if !actual.same(&Binding { login: *original, ..actual }) {
            source.cancel(&login);
            return None;
        }
    }
    let s = &g.store().sessions;
    let service = login.logind.generation;
    if login.grant.session <= s.last || login.grant.view != login.logind.epoch.view ||
        !login.grant.valid() || login.root == 0 || login.terminal == 0 ||
        login.request == 0 || login.claim == 0 || login.account == 0 || login.password == 0 ||
        service < s.installed.service ||
        (service == s.installed.service && login.request <= s.installed.sequence) ||
        !login.belongs_to(ready) {
        source.cancel(&login);
        return None;
    }
    // Never retry a consumed reservation, even after rollback. A fresh
    // request may be offered only after the provider has finished cleanup.
    let s = &mut g.store().sessions;
    s.last = login.grant.session;
    s.installed.service = service;
    s.installed.sequence = login.request;
    if !login.held(g, source) {
        source.cancel(&login);
        return None;
    }
    g.store().sessions.installed.pending = Some(login);
    Some((source, login))
}

// Only the fixed installed VFS loan reaches this function. Construct a
// private, non-runnable map of those exact bytes. No process, principal,
// terminal, or raw image pointer outlives this phase on failure.
unsafe extern "C" fn stage(epoch: Epoch, role: u32, image: *const u8, bytes: usize) -> bool {
    if role != SHELL || image.is_null() || !(1..=65536).contains(&bytes) { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor { return false; }
    let s = &g.store().sessions.installed;
    let (Some(source), Some(login)) = (s.source, s.pending) else { return false; };
    if s.staged.is_some() || login.logind.epoch != epoch || !login.held(&mut g, source) {
        return false;
    }
    let mut hash = [0; 32];
    let (kind, expected) = crate::process_init::PINS[0];
    if kind != SHELL || !os_installed_sha256_v1(image, bytes as u32, &mut hash) ||
        hash.iter().zip(&expected).any(|(a,b)| a != b) { return false; }
    let owner = ptr::addr_of!(STAGING).cast();
    let made = crate::os_user_space_create_v1(owner, image, bytes);
    if made.status != OK { return false; }
    if made.space.owner != owner || made.space.token == 0 { invariant(); }
    g.store().sessions.installed.staged = Some(made.space);
    true
}

// Sole automatic owner: never compete with init for child exits. The
// console polls again after a failed release or a still-running leader.
pub(crate) fn poll() {
    let pid = {
        let Some(mut g) = Guard::enter() else { return; };
        if !g.supervisor || !g.store().sessions.installed.registered() { return; }
        #[cfg(os_installed_command)]
        if !command::collect_orphans(&mut g) { return; }
        g.store().slots.iter().find(|r| r.shell).map(|r| r.pid)
    };
    if let Some(pid) = pid {
        let status = crate::os_process_wait_v1(pid, 0).status;
        if !matches!(status, OK | crate::PENDING | crate::RETRY) { invariant(); }
    } else {
        let _ = open(#[cfg(os_installed_verifier)] None);
    }
}

// Called only by the permanent issuer for its own pending transfer.
// The expected claim is compared, never used to construct a session.
#[cfg(os_installed_verifier)]
#[no_mangle]
extern "C" fn os_process_login_publish_v1(expected: Option<&Claim>) -> bool {
    expected.is_some() && open(expected).status == OK
}

fn open(#[cfg(os_installed_verifier)] expected: Option<&Claim>) -> Start {
    if !unsafe { crate::os_scheduler_service_context_v1() } { return err(CONTEXT); }
    let Some((source, login)) = Guard::enter().and_then(|mut g|
        reserve(&mut g, #[cfg(os_installed_verifier)] expected))
        else { return err(IDENTITY); };
    // No process guard, authority borrow or user pointers across VFS.
    let ok = unsafe { os_installed_borrow_shell_v1(login.logind.epoch, login.init.owner.pid, stage) };
    #[cfg(os_installed_command)]
    let ok = ok && command::prepare(&login);
    #[cfg(os_installed_hostname)]
    let name = if ok { hostname::Name::capture(login.grant.session, login.grant.view) }
        else { hostname::Name::EMPTY };
    let Some(mut g) = Guard::enter() else { invariant(); };
    if !g.supervisor { invariant(); }
    let state = &mut g.store().sessions.installed;
    let Some(pending) = state.pending.take() else { invariant(); };
    if pending.grant.session != login.grant.session { invariant(); }
    let staged = state.staged.take();
    let mut status = IDENTITY;
    if let Some(space) = staged {
        if ok && login.held(&mut g, source) {
            match unsafe { publish(&mut g, source, login, space, #[cfg(os_installed_hostname)] name) } {
                Ok(started) => return started,
                Err(e) => status = e,
            }
        }
        if !unsafe { crate::os_user_space_destroy_v1(space) } { invariant(); }
    }
    #[cfg(os_installed_command)]
    g.store().sessions.installed.image.clear();
    source.cancel(&login);
    err(status)
}

// Same guard from final authentication through the first runnable state.
// All staging rollback precedes sealing. Dropping a temporary terminal
// closes both ends and returns the registry reference, even on error.
#[inline(never)]
unsafe fn publish(g: &mut Guard, source: Source, login: Claim, staging: Space,
                  #[cfg(os_installed_hostname)] name: hostname::Name)
    -> Result<Start, u32> {
    let store = g.store();
    let pid = store.issued.checked_add(1).ok_or(LIMIT)?;
    let i = store.slots.iter().position(|r| r.pid == 0).ok_or(LIMIT)?;
    let index = store.sessions.terminals.iter().position(Option::is_none).ok_or(LIMIT)?;
    let id = login.grant.session;
    let terminal = Terminal::open(index, id, LINE_ECHO)?;
    let streams = Lease::issue(g, id, terminal.generation, 7)?;
    #[cfg(os_installed_command)]
    let extended = g.store().sessions.installed.image.arguments(&login)?;
    #[cfg(os_installed_command)]
    let block = extended.as_ref().map_or(ARGS, |data| &data[..]);
    #[cfg(not(os_installed_command))]
    let block = ARGS;
    #[cfg(os_installed_command_ipc)]
    let mail = ipc::offer(g, &login)?;
    #[cfg(os_installed_command_ipc)]
    let extra = mail.zip(extended.as_ref()).map(|(ids, base)| ids.arguments(base));
    #[cfg(os_installed_command_ipc)]
    let block = extra.as_ref().map_or(block, |data| &data[..]);
    let args = process_native::Input::plain(block.as_ptr(), block.len() as u32);
    let handles = streams.handles();
    #[cfg(os_installed_output)]
    let handles = output::pair(g, &login, handles)?;
    let native_bytes = g.store().scratch.stage_bound(staging, pid, args, handles)?;
    let peer = crate::os_ipc_register_v1();
    if peer.status != OK { return Err(IDENTITY); }
    if peer.token == 0 || peer.reserved != 0 { invariant(); }
    let target = process_native::sealed(i, staging.token);
    let task = os_scheduler_installed_reserve_v1(target, SHELL);
    let leader = Subject { pid, task, space: target.token, principal: peer.token };
    let binding = Binding { login, leader, pty: terminal.generation };
    let mut status = if task == 0 { THREAD } else { OK };
    #[cfg(os_installed_command_ipc)]
    if status == OK && mail.is_some_and(|ids| !ids.stage(staging, target.owner, task, peer.token)) {
        status = IMAGE;
    }
    if status == OK {
        status = if !login.held(g, source) || !source.commit.is_some_and(|commit| commit(&binding)) ||
                !source.matches(g, &binding) || !login.timely() { IDENTITY }
            else if !os_user_space_shell_seal_v1(staging, target.owner, reaper(i), task, streams) { IMAGE }
            else { OK };
    }
    if status != OK {
        if task != 0 { os_scheduler_init_finish_v1(task, target, false); }
        retire(peer.token);
        return Err(status);
    }
    let store = g.store();
    let record = Record { pid, parent: SUPERVISOR, task, principal: peer.token, space: target.token,
        entry: Some(process_native::builtin::run), reason: NO_RETURN, native_bytes, shell: true,
        ..crate::EMPTY };
    let own = Owner::of(&record);
    let Some(slot @ None) = store.sessions.terminals.get_mut(index) else { invariant(); };
    *slot = Some(terminal);
    let Some(member) = store.sessions.slots.get_mut(i) else { invariant(); };
    if member.own != Owner::NONE { invariant(); }
    *member = Member { own, leader: own, original: login.grant, mask: 0, streams };
    #[cfg(os_installed_output)]
    store.sessions.installed.output.bind(handles);
    #[cfg(os_installed_command_ipc)]
    store.sessions.installed.ipc.bind(own, id, binding.pty, mail);
    #[cfg(os_installed_hostname)]
    { store.sessions.installed.name = name; }
    store.sessions.installed.live = Some(binding);
    let Some(slot) = store.slots.get_mut(i) else { invariant(); };
    *slot = record;
    store.issued = pid;
    os_scheduler_init_finish_v1(task, target, true);
    #[cfg(os_installed_verifier)]
    if g.store().sessions.installed.synchronous && !published(g, i, &binding, streams) {
        // Irreversible seal and publication. Only normal supervised
        // retirement may now release the task, its principal and map.
        let s = &mut g.store().sessions;
        s.revoke(id);
        s.cleanup(id);
        return Ok(err(IDENTITY));
    }
    Ok(Start { pid, status: OK, reserved: 0 })
}

// Only at the real publication point, after scheduler admission and
// before releasing this guard. Compare the exact streams just sealed,
// not merely a nonzero PTY generation or a callback's provisional bind.
#[cfg(os_installed_verifier)]
#[inline(never)]
fn published(g: &mut Guard, index: usize, expected: &Binding, streams: Lease) -> bool {
    extern "C" {
        fn os_user_space_shell_streams_v1(space: Space, task: u64, streams: Lease) -> bool;
        fn os_ipc_installed_live_v1(principal: u64) -> bool;
    }
    let s = g.store();
    let Some(r) = s.slots.get(index) else { return false; };
    let Some(&m) = s.sessions.slots.get(index) else { return false; };
    let Some(b) = s.sessions.installed.live else { return false; };
    if !r.shell || r.reason != NO_RETURN || r.parent != SUPERVISOR || r.native_bytes == 0 ||
        m.own != Owner::of(r) || m.own != m.leader || !b.same(expected) ||
        m.streams.local != streams.local ||
        !unsafe { super::os_scheduler_process_live_v1(r.task) && os_ipc_installed_live_v1(r.principal) &&
            os_user_space_shell_streams_v1(process_native::sealed(index, r.space), r.task, streams) } { return false; }
    let Some(t) = s.sessions.terminal(b.login.grant.session) else { return false; };
    t.generation == b.pty && !t.master.is_null() && !t.slave.is_null() &&
        authorized(g, m) && b.login.timely()
}

// Private resident poll. A surviving session must still have its own
// live, authorized leader; the old password deadline does not cap it.
// A zero query is exclusively a drain fence for this single terminal.
#[cfg(os_installed_verifier)]
#[no_mangle]
extern "C" fn os_process_login_observe_v1(id: u64) -> bool {
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor { return false; }
    let s = g.store();
    let state = &s.sessions.installed;
    if !state.synchronous || state.source.is_none() ||
        state.pending.is_some() || state.staged.is_some() { return false; }
    if id == 0 {
        return state.live.is_none() && s.slots.iter().all(|r| !r.shell) &&
            s.sessions.slots.iter().all(|m| m.original.session == 0) &&
            s.sessions.terminals.iter().all(Option::is_none);
    }
    let Some(b) = state.live.filter(|b| b.login.grant.session == id) else { return false; };
    let leader = Owner { pid:b.leader.pid, task:b.leader.task,
                         space:b.leader.space, principal:b.leader.principal };
    extern "C" { fn os_ipc_installed_live_v1(principal: u64) -> bool; }
    let Some(index) = s.slots.iter().position(|r| r.shell && r.reason == NO_RETURN &&
        r.parent == SUPERVISOR && r.native_bytes != 0 && Owner::of(r) == leader &&
        unsafe { super::os_scheduler_process_live_v1(r.task) && os_ipc_installed_live_v1(r.principal) })
        else { return false; };
    let Some(&member) = s.sessions.slots.get(index) else { return false; };
    // Later CLOSEs may narrow the member's directions. The original
    // terminal, however, must still be intact on the ledger.
    let Some(t) = s.sessions.terminal(id) else { return false; };
    t.generation == b.pty && !t.master.is_null() && !t.slave.is_null() &&
        member.own == leader && member.leader == member.own && authorized(&mut g, member)
}
