// Fixed-role service children. A request records only the kernel's
// decision, never an image, user pointer, supplied PID or IPC capability.
use super::*;
use super::calls::{err, ok, read};
use core::{ffi::c_void, ptr};
use crate::Store;
#[cfg(os_installed_authority)]
#[path = "installed_authority.rs"]
mod authority;
#[cfg(os_installed_authority)]
pub(super) use authority::resident_slots;
#[path = "installed_child_io.rs"]
mod io;
pub(crate) use io::{dispatch, sampled};
pub(super) use io::parent_io;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Five { input: u64, output: u64, error: u64, send: u64, recv: u64 }
impl Five {
    fn handles(self) -> wire::Handles {
        wire::Handles { input: self.input, output: self.output, error: self.error,
                        send: self.send, recv: self.recv }
    }
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Grant {
    init: Identity, worker: Identity, local: Five, objects: Five,
    image: u64, reader: u64, query: u64, ready_recv: u64, stop_send: u64,
    role: u32, reserved: u32,
}
type Notify = unsafe extern "C" fn(Owner);
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Authority {
    version: u32, size: u32,
    reserve: Option<unsafe extern "C" fn(Identity, Owner, u32) -> bool>,
    current: Option<unsafe extern "C" fn(u32) -> Grant>,
    commit: Option<Notify>, release: Option<Notify>, write: Option<Perform>,
}
const _: () = assert!(size_of::<Grant>() == 320 && size_of::<Authority>() == 48);

type Stage = unsafe extern "C" fn(Epoch, u32, *const u8, usize) -> bool;
extern "C" {
    fn os_installed_borrow_child_v1(epoch: Epoch, parent: u64, role: u32, stage: Stage) -> bool;
    fn os_scheduler_installed_reserve_v1(space: Space, role: u32) -> u64;
    fn os_scheduler_installed_console_v1() -> bool;
    fn os_scheduler_installed_parked_v1(task: u64, space: Space, queue: *const c_void) -> bool;
    fn os_user_space_installed_seal_v1(space: Space, owner: *const c_void,
                                      reaper: *const c_void, task: u64, role: u32) -> bool;
    pub(super) fn os_user_space_installed_live_v1(space: Space, task: u64, role: u32) -> bool;
}

fn role(n: usize) -> u32 {
    match n { 0 => 6, 1 => 3, 2 => 5, _ => invariant() }
}
fn number(role: u32) -> usize {
    match role { 6 => 0, 3 => 1, 5 => 2, _ => invariant() }
}
fn digest(n: usize) -> Digest {
    Digest(match n { 0 => PINS[4].1, 1 => PINS[1].1, 2 => PINS[3].1, _ => invariant() })
}
pub(super) fn arguments(n: usize) -> &'static [u8] {
    match n {
        0 => b"\x01\0\x16\0\x01\0\0\0\x0c\0/sbin/mountd",
        1 => b"\x01\0\x17\0\x01\0\0\0\x0d\0/sbin/deviced",
        2 => b"\x01\0\x16\0\x01\0\0\0\x0c\0/sbin/logind",
        _ => invariant(),
    }
}

fn distinct(a: Identity, b: Identity) -> bool {
    a.owner.pid != b.owner.pid && a.owner.task != b.owner.task &&
        a.owner.space != b.owner.space && a.owner.principal != b.owner.principal &&
        a.uid != b.uid && a.gid != b.gid
}

impl Grant {
    fn valid(&self, m: &Member, n: usize, owner: Owner, state: &State) -> bool {
        let w = self.worker;
        if n >= 3 || self.role != role(n) || self.reserved != 0 || self.init != m.identity ||
            w.epoch != m.identity.epoch || w.owner != owner || w.digest != digest(n) ||
            !(1..1000).contains(&w.uid) || !(1..1000).contains(&w.gid) ||
            !distinct(w, m.identity) || w.generation == 0 || state.jobs.iter().flatten().any(|g|
                !distinct(w, g.worker) || (self.query != 0 && self.query == g.query)) { return false; }
        let i = (n+1)*5;
        let login = n == 2;
        let expected = Five {
            input: if login { m.objects[0] } else { 0 },
            output: if login { m.objects[1] } else { 0 },
            error: m.objects[2], send: m.objects[i+1], recv: m.objects[i+4],
        };
        if self.objects != expected || self.image != m.objects[i] ||
            self.ready_recv != m.local[i+2] || self.stop_send != m.local[i+3] { return false; }
        let h = self.local;
        if login {
            if self.reader != 0 || self.query != 0 { return false; }
        } else if self.reader != 1 || self.query == 0 || m.objects.contains(&self.query) ||
            h.input != 0 || h.output != 0 || self.ready_recv == 1 || self.stop_send == 1 { return false; }
        let values = [h.error, h.send, h.recv, h.input, h.output];
        values.iter().take(if login {5} else {3}).enumerate().all(|(i, &v)|
            v != 0 && v != self.reader && !m.local.contains(&v) &&
            values.iter().take(i).all(|prev| *prev != v))
    }
}

#[derive(Clone, Copy, PartialEq)]
struct Ticket { serial: u64, init: Identity, n: usize }
pub(crate) struct State {
    source: Option<Authority>, last: u64, jobs: [Option<Grant>; 3], revoked: [bool; 3],
    seq: u64, ticket: Option<Ticket>, staged: u64, result: Option<wire::Reply>, io: io::State,
    supervised: bool,
}
impl State {
    pub(super) const EMPTY: Self = Self {
        source: None, last: 0, jobs: [None; 3], revoked: [false; 3],
        seq: 0, ticket: None, staged: 0, result: None, io: io::State::EMPTY, supervised: false,
    };

    pub(crate) fn detach(&mut self, r: &Record) {
        let n = number(r.worker);
        let Some(g) = self.jobs.get_mut(n).and_then(Option::take) else { invariant(); };
        if g.worker.owner != Owner::of(r) { invariant(); }
        self.io.detach(n);
        let Some(drop_owner) = self.source.and_then(|s| s.release) else { invariant(); };
        unsafe { drop_owner(g.worker.owner); }
    }
}

/// # Safety
/// Register permanent, independently authorized service account and
/// object providers before publication. No runtime registration path.
#[no_mangle]
pub unsafe extern "C" fn os_process_installed_children_v1(source: Authority) -> bool {
    if source.version != 1 || source.size as usize != size_of::<Authority>() ||
       source.reserve.is_none() || source.current.is_none() || source.commit.is_none() ||
       source.release.is_none() || source.write.is_none() || !os_installed_init_source_open_v1() {
        return false;
    }
    {
        let Some(mut g) = Guard::enter() else { return false; };
        if !g.supervisor || g.store().issued != 0 || g.store().first.workers.source.is_some() {
            return false;
        }
    }
    if !io::register() { return false; }
    let Some(mut g) = Guard::enter() else { invariant(); };
    if !g.supervisor || g.store().first.workers.source.replace(source).is_some() { invariant(); }
    true
}

fn parent(s: &mut Store) -> Option<Member> {
    let m = s.first.member?;
    let r = &s.slots[0];
    let owner = m.identity.owner;
    if !s.first.returned || s.first.revoked || !r.initial || r.worker != 0 ||
        r.clock || r.parent != SUPERVISOR || r.reason != NO_RETURN || owner != Owner::of(r) ||
        !unsafe { os_scheduler_process_live_v1(owner.task) &&
                  os_user_space_installed_live_v1(sealed(0, owner.space), owner.task, 4) } ||
        !m.matches(s.first.source?) {
        s.first.revoked = true;
        return None;
    }
    Some(m)
}

fn mapped(s: &Store, grant: Grant) -> Option<Space> {
    let owner = grant.worker.owner;
    let (i,r) = s.slots.iter().enumerate().find(|(_,r)| Owner::of(r) == owner)?;
    let space = sealed(i, r.space);
    if r.parent != grant.init.owner.pid || r.worker != grant.role || r.initial || r.clock ||
       r.reason != NO_RETURN || r.native_bytes == 0 || !r.owned_by(ptr::null()) { return None; }
    #[cfg(os_native_wait_diag)]
    if r.family.role.is_program() { return None; }
    unsafe {
        (os_scheduler_process_live_v1(owner.task) &&
         os_user_space_installed_live_v1(space, owner.task, r.worker)).then_some(space)
    }
}

// The original grant (all fields) must still be issued. Losing a
// prerequisite revokes later workers too, never the reverse.
pub(super) fn live(s: &mut Store, n: usize) -> Option<Grant> {
    let m = parent(s)?;
    check_workers(s, &m, n)
}

// The parent re-reads the full slot table. Finish that check before
// making any copies of the worker or the issuer's current grant.
#[inline(never)]
fn check_workers(s: &mut Store, m: &Member, n: usize) -> Option<Grant> {
    let current = s.first.workers.source?.current?;
    for j in 0..=n {
        let grant = (*s.first.workers.jobs.get(j)?)?;
        let revoked = *s.first.workers.revoked.get(j)?;
        if revoked || grant.init != m.identity || *m.children.get(j)? != grant.worker.owner.pid ||
           (j < n && m.ready & (1 << j) == 0) || mapped(s,grant).is_none() ||
           unsafe { current(grant.role) } != grant {
            *s.first.workers.revoked.get_mut(j)? = true;
            return None;
        }
        if j == n { return Some(grant); }
    }
    None
}

pub(crate) fn active(g: &mut Guard) -> bool {
    let Some((r,_)) = process_native::current(g) else { return false; };
    let (owner,n) = (Owner::of(r), number(r.worker));
    live(g.store(),n).is_some_and(|grant| grant.worker.owner == owner)
}

#[repr(C)]
struct Mounts { root: u64, home: u64 }
extern "C" { fn os_installed_storage_mounts_v1(epoch: Epoch) -> Mounts; }

// Snapshot for the protected session owner only. It must additionally
// resolve the authenticated ordinary identity, real terminal lease and
// session generation. These are object IDs, not local indices or grants.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Login {
    pub(crate) init: Identity, pub(crate) worker: Identity,
    pub(crate) input: u64, pub(crate) output: u64, pub(crate) error: u64,
    pub(crate) root: u64, pub(crate) home: u64,
}

pub(crate) fn ready_login(s: &mut Store) -> Option<Login> {
    if !s.first.workers.supervised || !s.first.workers.io.login_open() ||
        s.first.member?.ready != 7 { return None; }
    let grant = live(s,2)?;
    let mounts = unsafe { os_installed_storage_mounts_v1(grant.init.epoch) };
    if mounts.root == 0 || mounts.home == mounts.root { return None; }
    Some(Login {
        init: grant.init, worker: grant.worker,
        input: grant.objects.input, output: grant.objects.output, error: grant.objects.error,
        root: mounts.root, home: mounts.home,
    })
}

pub(super) fn supervisor(s: &mut Store, ready: bool) {
    s.first.workers.supervised = ready;
    if ready && ready_login(s).is_none() { s.first.workers.supervised = false; }
}

// Stop ordinary admission without changing service grants or shutdown IPC.
// Only the exact boot init whose admission was decided may be closed.
#[cfg(os_installed_authority)]
pub(crate) fn close_login(s: &mut Store, init: Identity) {
    if s.first.member.is_some_and(|m| m.identity == init) {
        s.first.workers.supervised = false;
    }
}

static LAUNCH: u8 = 4;
static LOAN: u8 = 5;
fn queue() -> *const c_void { ptr::addr_of!(LAUNCH).cast() }
fn staging(token: u64) -> Space { Space { owner: ptr::addr_of!(LOAN).cast(), token } }

// Only after the one-argument and exact inheritance comparison. One
// private rendezvous for this single-threaded init; no caller's borrow
// of the ledger, context or user mapping survives the park.
pub(super) fn spawn(g: &mut Guard, m: &Member, n: usize) -> wire::Reply {
    let w = &mut g.store().first.workers;
    if w.source.is_none() { return err(wire::UNAVAILABLE); }
    if w.ticket.is_some() || w.staged != 0 || w.result.is_some() { return err(wire::DENIED); }
    let Some(serial) = w.seq.checked_add(1) else { return err(wire::LIMIT); };
    w.seq = serial;
    let ticket = Ticket { serial, init: m.identity, n };
    w.io.before_loan(ticket,m,&w.jobs);
    w.ticket = Some(ticket);
    let rc = unsafe { crate::os_thread_park_v1(queue(), u64::MAX) };
    let w = &mut g.store().first.workers;
    if w.ticket.take() != Some(ticket) || w.staged != 0 { invariant(); }
    w.io.end_loan_wait();
    let reply = w.result.take();
    if rc != crate::PARK_WAKE { return err(wire::CANCELLED); }
    reply.unwrap_or_else(|| err(wire::DENIED))
}

fn demand(s: &mut Store, t: Ticket) -> Option<Member> {
    if s.first.workers.ticket != Some(t) || s.first.workers.result.is_some() { return None; }
    let m = parent(s)?;
    let o = t.init.owner;
    if t.init != m.identity || *m.children.get(t.n)? != 0 ||
        !unsafe { os_scheduler_installed_parked_v1(o.task, sealed(0,o.space), queue()) } ||
        (0..t.n).any(|j| m.ready & (1 << j) == 0 || live(s,j).is_none()) { return None; }
    Some(m)
}

unsafe extern "C" fn stage(epoch: Epoch, kind: u32, data: *const u8, len: usize) -> bool {
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().first.workers.staged != 0 { return false; }
    let Some(t) = g.store().first.workers.ticket else { return false; };
    let mut hash = [0; 32];
    if epoch != t.init.epoch || kind != role(t.n) || data.is_null() || !(1..=65536).contains(&len) ||
       demand(g.store(),t).is_none() || !os_installed_sha256_v1(data,len as u32,&mut hash) ||
       Digest(hash) != digest(t.n) { return false; }
    let h = staging(0);
    let made = crate::os_user_space_create_v1(h.owner, data, len);
    if made.status != OK { return false; }
    if made.space.owner != h.owner || made.space.token == 0 { invariant(); }
    g.store().first.workers.staged = made.space.token;
    true
}

// No root loan or module reference remains. Prepare everything under
// the same single hold. A failed reserve can have partial authority;
// the caller must run release even on that path.
#[inline(never)]
unsafe fn prepare(s: &mut Store, t: Ticket, source: Authority, i: usize,
                  owner: Owner, target: Space, _early: bool) -> Result<(Grant,u32),u32> {
    let Some(reserve) = source.reserve else { invariant(); };
    let Some(current) = source.current else { invariant(); };
    let kind = role(t.n);
    if !reserve(t.init,owner,kind) { return Err(wire::DENIED); }
    let grant = current(kind);
    let m = demand(s,t).ok_or(wire::DENIED)?;
    if grant.worker.generation <= s.first.workers.last ||
       !grant.valid(&m,t.n,owner,&s.first.workers) { return Err(wire::DENIED); }
    s.first.workers.last = grant.worker.generation;
    s.first.workers.io.reserve(t.n,&grant)?;
    let args = arguments(t.n);
    let input = process_native::Input::plain(args.as_ptr(),args.len() as u32);
    let image = staging(target.token);
    let bytes = s.scratch.stage_bound(image,owner.pid,input,grant.local.handles())
        .map_err(|_| wire::IMAGE)?;
    if demand(s,t).is_none() || current(kind) != grant { return Err(wire::DENIED); }
    #[cfg(os_installed_authority)]
    if _early {
        // Only the resident issuer can roll a committed login job back
        // before seal. Recheck the parent and both independent providers
        // while the task is private and the staging owner can still abort.
        let Some(commit) = source.commit else { invariant(); };
        commit(owner);
        if demand(s,t).is_none() || !authority::committed_login(&grant) {
            return Err(wire::DENIED);
        }
    }
    if !os_user_space_installed_seal_v1(image,target.owner,reaper(i),owner.task,kind) {
        return Err(wire::IMAGE);
    }
    Ok((grant,bytes))
}

#[inline(never)]
unsafe fn publish(s: &mut Store, t: Ticket, token: u64) -> Result<u64,u32> {
    demand(s,t).ok_or(wire::DENIED)?;
    let source = s.first.workers.source.ok_or(wire::DENIED)?;
    #[cfg(os_installed_authority)]
    let early = t.n == 2 && authority::installed().ok_or(wire::DENIED)?;
    #[cfg(not(os_installed_authority))]
    let early = false;
    let i = s.slots.iter().position(|r| r.pid == 0).ok_or(wire::LIMIT)?;
    let pid = s.issued.checked_add(1).ok_or(wire::LIMIT)?;
    let peer = crate::os_ipc_register_v1();
    if peer.status != OK { return Err(wire::LIMIT); }
    if i == 0 || peer.token == 0 || peer.reserved != 0 { invariant(); }
    let target = sealed(i,token);
    let task = os_scheduler_installed_reserve_v1(target,role(t.n));
    if task == 0 { retire(peer.token); return Err(wire::LIMIT); }
    let owner = Owner { pid,task,space: token,principal: peer.token };
    let (grant,native_bytes) = match prepare(s,t,source,i,owner,target,early) {
        Err(code) => {
            let Some(release) = source.release else { invariant(); };
            s.first.workers.io.rollback(t.n);
            release(owner);
            os_scheduler_init_finish_v1(task,target,false);
            retire(peer.token);
            return Err(code);
        }
        Ok(v) => v,
    };
    // Seal was the last fallible step. Commit any remaining authority,
    // the relationship and the real task before waking init.
    let Some(commit) = source.commit else { invariant(); };
    let Some(r) = s.slots.get_mut(i) else { invariant(); };
    let Some(job) = s.first.workers.jobs.get_mut(t.n) else { invariant(); };
    let Some(member) = s.first.member.as_mut() else { invariant(); };
    let Some(child) = member.children.get_mut(t.n) else { invariant(); };
    if !early { commit(owner); }
    *child = pid;
    *job = Some(grant);
    *r = Record {
        pid, parent: t.init.owner.pid, task, principal: peer.token, space: token,
        entry: Some(process_native::builtin::run), reason: NO_RETURN, native_bytes,
        worker: grant.role, ..EMPTY
    };
    s.issued = pid;
    os_scheduler_init_finish_v1(task,target,true);
    Ok(pid)
}

fn launch() {
    let (ticket,valid) = {
        let Some(mut g) = Guard::enter() else { return; };
        let Some(t) = g.store().first.workers.ticket else { return; };
        if !g.supervisor || g.store().first.workers.result.is_some() { return; }
        let valid = demand(g.store(),t).is_some();
        if valid && matches!(t.n,1 | 2) {
            let w = &mut g.store().first.workers;
            if w.io.defer(t,&w.jobs) { return; }
        }
        (t,valid)
    };
    let parent = ticket.init;
    let borrowed = valid && unsafe {
        os_installed_borrow_child_v1(parent.epoch,parent.owner.pid,role(ticket.n),stage)
    };
    let Some(mut g) = Guard::enter() else { invariant(); };
    if !g.supervisor { invariant(); }
    let s = g.store();
    let token = core::mem::take(&mut s.first.workers.staged);
    let result = if borrowed && token != 0 { unsafe { publish(s,ticket,token) } }
                 else { Err(if valid { wire::IMAGE } else { wire::DENIED }) };
    if token != 0 && result.is_err() && !unsafe { crate::os_user_space_destroy_v1(staging(token)) } {
        invariant();
    }
    let w = &mut s.first.workers;
    if w.ticket != Some(ticket) { return; }
    w.result = Some(match result { Ok(pid) => ok(pid), Err(status) => err(status) });
    if !unsafe { crate::os_thread_wake_v1(parent.owner.task,queue(),false) } { invariant(); }
}

pub(super) fn poll() {
    launch();
    io::poll();
}

// After init leaves, every surviving worker fails the next turn check.
// Its parked requests still need one console pass, and its mapping must
// be released off-stack. Never take a normal child from a live parent.
#[no_mangle]
pub extern "C" fn os_process_installed_drained_v1() -> bool {
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().first.member.is_some() { return false; }
    #[cfg(os_native_streams)]
    if g.store().slots.iter().any(|r| r.shell) { return false; }
    #[cfg(os_installed_command)]
    if g.store().slots.iter().any(|r| r.command) { return false; }
    let mut done = true;
    for (i,r) in g.store().slots.iter_mut().enumerate() {
        if r.worker == 0 { continue; }
        if r.parent != SUPERVISOR || r.task != 0 || !crate::release(i,r) { done = false; }
        else { *r = EMPTY; }
    }
    done
}
