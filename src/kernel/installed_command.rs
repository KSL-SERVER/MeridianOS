// Optional ordinary foreground program. Only a redeemed installed shell
// may use its local image reference. No name, public snapshot or PID can
// supply either code or authority. All state is guarded by process::Guard.
use super::{invariant, os_installed_sha256_v1, process_native, reaper, retire, Claim,
    Epoch, Guard, Lease, Member, Owner, Record, Space, Stage, ARGS, IDENTITY, NO_RETURN, OK,
    SUPERVISOR};
use crate::{native_sessions::CHILDREN, native_values::{wire, Plan}, process_init::COMMAND, user_copy};
use core::{cell::UnsafeCell, ffi::c_void, mem::size_of, ptr};

const MAX: usize = 8192;
const OUT: u32 = 2;
static STAGING: u8 = 7;

// Kept outside the five-role policy table. Both the reader and the
// process ledger must agree on this independently built program.
#[no_mangle]
pub static os_installed_command_pin_v1: [u8; 32] = COMMAND;

extern "C" {
    fn os_installed_borrow_command_v1(epoch: Epoch, init: u64, stage: Stage) -> bool;
    fn os_scheduler_command_reserve_v1(leader: u64, space: Space) -> u64;
    fn os_scheduler_command_finish_v1(leader: u64, task: u64, space: Space, commit: bool);
    fn os_user_space_command_seal_v1(parent: Space, leader: u64, output: u64, space: Space,
        owner: *const c_void, reaper: *const c_void, task: u64, streams: Lease) -> bool;
    #[cfg(os_installed_output)]
    fn os_user_space_home_command_seal_v1(parent: Space, leader: u64, output: u64, space: Space,
        owner: *const c_void, reaper: *const c_void, task: u64, streams: Lease) -> bool;
    fn os_user_space_command_live_v1(space: Space, task: u64, streams: Lease) -> bool;
    fn os_user_copy_from_v1(space: Space, address: u64, bytes: usize) -> user_copy::Read;
}

// One immutable copy per installed session; no VFS operation while the
// caller's process guard, user input or scheduler reservation is held.
pub(super) struct Image { id: u64, local: u64, len: usize, data: [u8; MAX] }
impl Image {
    pub(super) const EMPTY: Self = Self { id: 0, local: 0, len: 0, data: [0; MAX] };

    pub(super) fn clear(&mut self) {
        self.local = 0;
        self.id = 0;
        self.len = 0;
        self.data.fill(0);
    }

    pub(super) fn arguments(&self, login: &Claim) -> Result<Option<[u8; 46]>, u32> {
        if login.grant.flags & CHILDREN == 0 {
            return if self.local == 0 { Ok(None) } else { Err(IDENTITY) };
        }
        if self.id != login.grant.session || self.local == 0 || !(1..=MAX).contains(&self.len) {
            return Err(IDENTITY);
        }
        // Preserve the ordinary shell name and -i. The third argument
        // locates the reference, does not create it or encode a PID.
        let mut out = [0; 46];
        for (dst, src) in out.iter_mut().zip(ARGS) { *dst = *src; }
        out[2] = out.len() as u8;
        out[4] = 3;
        out[24] = 20;
        let mut value = self.local;
        for byte in out[26..].iter_mut().rev() {
            *byte = b'0' + (value % 10) as u8;
            value /= 10;
        }
        Ok(Some(out))
    }
}

fn pinned(data: &[u8]) -> bool {
    let mut hash = [0; 32];
    (1..=MAX).contains(&data.len()) &&
        unsafe { os_installed_sha256_v1(data.as_ptr(), data.len() as u32, &mut hash) } &&
        hash.iter().zip(&COMMAND).all(|(a,b)| a == b)
}

pub(super) fn prepare(login: &Claim) -> bool {
    login.grant.flags & CHILDREN == 0 ||
        unsafe { os_installed_borrow_command_v1(login.logind.epoch, login.init.owner.pid, stage) }
}

// Exact additional loan only, after the independently approved shell
// was staged but before either component or the PTY was published.
unsafe extern "C" fn stage(epoch: Epoch, role: u32, image: *const u8, bytes: usize) -> bool {
    if role != 0 || image.is_null() || !(1..=MAX).contains(&bytes) { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor { return false; }
    let s = &g.store().sessions.installed;
    let (Some(source), Some(login)) = (s.source, s.pending) else { return false; };
    if s.image.local != 0 || s.live.is_some() || s.staged.is_none() ||
        login.grant.flags & CHILDREN == 0 || login.logind.epoch != epoch ||
        !login.held(&mut g, source) { return false; }
    let data = core::slice::from_raw_parts(image, bytes);
    if !pinned(data) { return false; }
    let Ok(local) = g.store().handles.issue() else { return false; };
    let dst = &mut g.store().sessions.installed.image;
    let Some(target) = dst.data.get_mut(..bytes) else { return false; };
    ptr::copy_nonoverlapping(data.as_ptr(), target.as_mut_ptr(), bytes);
    dst.id = login.grant.session;
    dst.local = local;
    dst.len = bytes;
    true
}

fn mapping(g: &mut Guard, owner: Owner, child: bool) -> Option<Space> {
    let i = g.store().slots.iter().position(|r| r.command == child && r.shell != child &&
        !r.initial && r.worker == 0 && !r.clock && Owner::of(r) == owner)?;
    Some(process_native::sealed(i, owner.space))
}

// Recheck the ordinary child's real task, mapping and membership afresh
// before every hardware turn and every decoded request.
pub(crate) fn active(g: &mut Guard) -> bool {
    let Some(m) = super::super::current(g).map(|v| v.member) else { return false; };
    let Some(space) = mapping(g, m.own, true) else { return false; };
    m.own != m.leader && m.original.flags & CHILDREN != 0 && m.streams.session == m.original.session &&
        unsafe { os_user_space_command_live_v1(space, m.own.task, m.streams) }
}

// A separate queue identity: no PTY, IPC or process-WAIT wake can end
// the sleep. The scheduler binds this key to the actual current task.
#[cfg(os_installed_sleep)]
static SLEEP_QUEUE: u8 = 13;

#[cfg(os_installed_sleep)]
pub(in crate::native_sessions) fn wake_sleep(task: u64) {
    if task != 0 {
        unsafe { crate::os_thread_wake_v1(task, ptr::addr_of!(SLEEP_QUEUE).cast(), true); }
    }
}

#[cfg(os_installed_sleep)]
pub(crate) fn sleep(g: &mut Guard, deadline: u64) -> wire::Reply {
    // The dispatcher already verified the installed command role, actual
    // active binding and hardware gate. Park holds the same guard but no
    // ledger borrows. Expiry at entry or while parked is normal success.
    let reason = unsafe { crate::os_thread_park_v1(ptr::addr_of!(SLEEP_QUEUE).cast(), deadline) };
    let status = if !active(g) { wire::DENIED } else {
        match reason {
            crate::PARK_TIMEOUT => wire::OK,
            crate::PARK_CANCEL => wire::CANCELLED,
            _ => wire::IO,
        }
    };
    wire::Reply { status: u64::from(status), value: 0 }
}

fn leader(g: &mut Guard) -> Option<(Member, Space)> {
    let m = super::super::current(g)?.member;
    let space = mapping(g, m.own, false)?;
    (m.own == m.leader && m.original.flags & CHILDREN != 0).then_some((m, space))
}

fn reply(result: Result<u64, u32>) -> wire::Reply {
    match result {
        Ok(value) => wire::Reply { status: 0, value },
        Err(status) => wire::Reply { status: status.into(), value: 0 },
    }
}

// Only the actual shell dispatches here. Return None for its ordinary
// PTY operations, and for the entire nondelegating session profile.
pub(crate) fn dispatch(g: &mut Guard, plan: &Plan) -> Option<wire::Reply> {
    if !matches!(plan.operation, wire::INFO | wire::SPAWN | wire::WAIT | wire::CLOSE) { return None; }
    let (m, parent) = leader(g)?;
    let image = &g.store().sessions.installed.image;
    let issued = image.local != 0 && image.id == m.original.session;
    let same = issued && image.local == plan.subject;
    let result = match plan.operation {
        wire::INFO => {
            let mut mask = 15 | (1 << wire::WAIT) | super::super::operations(g);
            if issued { mask |= (1 << wire::SPAWN) | (1 << wire::CLOSE); }
            #[cfg(os_installed_output)]
            { mask |= super::output::operations(g); }
            #[cfg(os_installed_command_ipc)]
            { mask |= super::ipc::operations(g, true); }
            Ok(mask)
        }
        wire::CLOSE if same => {
            g.store().sessions.installed.image.clear();
            Ok(0)
        }
        wire::WAIT => wait(g, plan),
        wire::SPAWN if same => spawn(g, m, parent, plan),
        wire::SPAWN => Err(wire::HANDLE),
        _ => return None,
    };
    Some(reply(result))
}

// The one nonrecursive BSP guard covers capture, staging and the wipe.
struct Snapshot(UnsafeCell<[u8; wire::START_MAX as usize]>);
unsafe impl Sync for Snapshot {}
static START: Snapshot = Snapshot(UnsafeCell::new([0; wire::START_MAX as usize]));

fn read(space: Space, mut address: u64, dst: &mut [u8]) -> Result<(), u32> {
    for chunk in dst.chunks_mut(user_copy::COPY_BYTES) {
        // Span addition was checked independently by the D-028 decoder.
        let r = unsafe { os_user_copy_from_v1(space, address, chunk.len()) };
        if r.status != OK || r.bytes as usize != chunk.len() { return Err(wire::RANGE); }
        unsafe { ptr::copy_nonoverlapping(r.buffer.data.as_ptr(), chunk.as_mut_ptr(), chunk.len()); }
        address += chunk.len() as u64;
    }
    Ok(())
}

fn terminal(g: &mut Guard, m: Member) -> bool {
    let Some(t) = g.store().sessions.terminal(m.original.session) else { return false; };
    m.streams.session == t.id && t.generation == m.streams.generation &&
        m.streams.local[1] != 0 && !t.master.is_null() && !t.slave.is_null()
}

fn spawn(g: &mut Guard, m: Member, parent: Space, plan: &Plan) -> Result<u64, u32> {
    if !terminal(g, m) { return Err(wire::DENIED); }
    if g.store().slots.iter().any(|r| r.command && r.parent == m.own.pid) {
        return Err(wire::LIMIT);
    }
    // Exactly one authorized output. Never inherit stdin, stderr, a
    // service handle, image or receive right. A separately authorized
    // session may also explicitly delegate a command-only SEND.
    let mut inherit = [0; size_of::<wire::Handles>()];
    read(parent, plan.inherit, &mut inherit)?;
    #[cfg(os_installed_output)]
    let (local, redirected) = {
        let mut word = [0; 8];
        for (dst, src) in word.iter_mut().zip(inherit.iter().skip(8)) { *dst = *src; }
        let local = u64::from_le_bytes(word);
        (local, super::output::target(g, m, local)?)
    };
    #[cfg(not(os_installed_output))]
    let local = m.streams.local[1];
    let mut wanted = [0; 40];
    for (b, n) in wanted.iter_mut().skip(8).zip(local.to_le_bytes()) { *b = n; }
    #[cfg(os_installed_command_ipc)]
    let delegated = super::ipc::authorize(g, m, &inherit, &mut wanted)?;
    #[cfg(all(os_installed_command_ipc, os_installed_output))]
    if delegated && redirected { return Err(wire::DENIED); }
    if inherit.iter().zip(&wanted).any(|(a,b)| a != b) { return Err(wire::DENIED); }
    let args = unsafe { &mut *START.0.get() }.get_mut(..plan.bytes as usize).ok_or(wire::INVALID)?;
    let result = read(parent, plan.address, args).and_then(|()| {
        let streams = Lease::issue(g, m.original.session, m.streams.generation, OUT)
            .map_err(|_| wire::LIMIT)?;
        #[cfg(os_installed_command_ipc)]
        let send = if delegated { g.store().handles.issue()? } else { 0 };
        unsafe { publish(g, m, parent, args, streams, #[cfg(os_installed_output)] redirected,
                           #[cfg(os_installed_command_ipc)] send) }
    });
    for byte in args { unsafe { ptr::write_volatile(byte, 0); } }
    result
}

// The scheduler reserves a real, unpublished CPU worker. No operation
// after sealing may fail. Failure erases the entire staged map and retires
// the independent IPC principal; no PID, grant or zombie remains.
#[inline(never)]
unsafe fn publish(g: &mut Guard, m: Member, parent: Space, args: &[u8], streams: Lease,
                  #[cfg(os_installed_output)] redirected: bool,
                  #[cfg(os_installed_command_ipc)] send: u64)
    -> Result<u64, u32> {
    let store = g.store();
    let pid = store.issued.checked_add(1).ok_or(wire::LIMIT)?;
    let i = store.slots.iter().position(|r| r.pid == 0).ok_or(wire::LIMIT)?;
    let image = &store.sessions.installed.image;
    let data = image.data.get(..image.len).filter(|s| pinned(s)).ok_or(wire::IMAGE)?;
    let owner = ptr::addr_of!(STAGING).cast();
    let made = crate::os_user_space_create_v1(owner, data.as_ptr(), data.len());
    if made.status != OK { return Err(if made.status == 2 { wire::IMAGE } else { wire::LIMIT }); }
    let stage = made.space;
    if stage.owner != owner || stage.token == 0 { invariant(); }
    let cancel = |reason| {
        if !crate::os_user_space_destroy_v1(stage) { invariant(); }
        Err(reason)
    };
    let input = process_native::Input::plain(args.as_ptr(), args.len() as u32);
    let handles = streams.handles();
    #[cfg(os_installed_command_ipc)]
    let handles = wire::Handles { send, ..handles };
    let native_bytes = match store.scratch.stage_bound(stage, pid, input, handles) {
        Ok(n) => n,
        Err(crate::INVALID) => return cancel(wire::INVALID),
        Err(_) => return cancel(wire::IMAGE),
    };
    let peer = crate::os_ipc_register_v1();
    if peer.status != OK { return cancel(wire::LIMIT); }
    if peer.token == 0 || peer.reserved != 0 { invariant(); }
    let target = process_native::sealed(i, stage.token);
    let task = os_scheduler_command_reserve_v1(m.own.task, target);
    if task == 0 {
        retire(peer.token);
        return cancel(wire::LIMIT);
    }
    let valid = leader(g).is_some_and(|(v,_)| v.own == m.own &&
        v.streams.local.iter().zip(&m.streams.local).all(|(a,b)| a == b)) && terminal(g, m);
    #[cfg(os_installed_command_ipc)]
    let mail = if valid {
        let child = Owner { pid, task, space: target.token, principal: peer.token };
        match super::ipc::prepare(g, m, stage, target, child, send) {
            Ok(value) => value,
            Err(e) => {
                os_scheduler_command_finish_v1(m.own.task, task, target, false);
                retire(peer.token);
                return cancel(e);
            }
        }
    } else { None };
    type Seal = unsafe extern "C" fn(Space, u64, u64, Space,
        *const c_void, *const c_void, u64, Lease) -> bool;
    let seal: Seal = os_user_space_command_seal_v1;
    #[cfg(os_installed_output)]
    let (valid, seal): (bool, Seal) = if redirected {
        let child = super::Subject { pid, task, space: target.token, principal: peer.token };
        (valid && super::output::delegate(g, m, child, streams.local[1]),
            os_user_space_home_command_seal_v1)
    } else { (valid, seal) };
    if !valid || !seal(parent, m.own.task, m.streams.local[1], stage,
            target.owner, reaper(i), task, streams) {
        #[cfg(os_installed_output)]
        if redirected { super::output::cancelled(g); }
        os_scheduler_command_finish_v1(m.own.task, task, target, false);
        retire(peer.token);
        return cancel(wire::DENIED);
    }
    let record = Record { pid, parent: m.own.pid, task, principal: peer.token, space: target.token,
        entry: Some(process_native::builtin::run), reason: NO_RETURN, native_bytes, command: true,
        ..crate::EMPTY };
    #[cfg(os_installed_command_ipc)]
    if let Some(prepared) = mail { prepared.publish(g); }
    let s = g.store();
    let Some(child) = s.sessions.slots.get_mut(i) else { invariant(); };
    if child.own != Owner::NONE { invariant(); }
    *child = Member { own: Owner::of(&record), streams, ..m };
    let Some(slot) = s.slots.get_mut(i) else { invariant(); };
    *slot = record;
    s.issued = pid;
    os_scheduler_command_finish_v1(m.own.task, task, target, true);
    Ok(pid)
}

fn wait(g: &mut Guard, plan: &Plan) -> Result<u64, u32> {
    #[cfg(os_installed_command_trace)]
    let mut woke = false;
    loop {
        let (m,_) = leader(g).ok_or(wire::DENIED)?;
        let (i, r) = g.store().slots.iter_mut().enumerate().find(|(_, r)|
            r.pid == plan.subject && r.parent == m.own.pid && r.command &&
            r.owned_by(ptr::null()) && r.native_bytes != 0).ok_or(wire::CHILD)?;
        if r.task == 0 {
            let reason = match r.reason {
                0x101 => wire::EXITED,
                0x103 if r.value == 0 => wire::FAULT,
                0x102 | NO_RETURN if r.value == 0 => wire::TERMINATED,
                _ => return Err(wire::UNAVAILABLE),
            };
            // Do not credit a deferred cleanup, a polling WAIT, or a
            // successful retry after cancellation as an observed wake.
            #[cfg(os_installed_command_trace)]
            let observed = if plan.deadline == wire::FOREVER && r.space == 0 &&
                reason == wire::EXITED && r.value == 0 {
                r.usage.switched().map(|switched| switched && woke)
            } else { None };
            if !crate::release(i, r) { return Err(wire::RETRY); }
            let result = (u64::from(reason) << 32) | u64::from(r.value);
            *r = crate::EMPTY;
            #[cfg(os_installed_command_trace)]
            super::ipc::trace::collected(g, m, plan.subject, observed);
            #[cfg(os_installed_output)]
            super::output::collected(g, m, plan.subject, result);
            return Ok(result);
        }
        if plan.deadline == 0 { return Err(wire::AGAIN); }
        // One installed leader, one foreground child. Under the same guard
        // register only its wait key, never a record borrow across park.
        if g.store().sessions.installed.waiting.replace(i).is_some() { invariant(); }
        let result = unsafe { crate::os_thread_park_v1(crate::key(i), plan.deadline) };
        g.store().sessions.installed.waiting = None;
        match result {
            crate::PARK_WAKE => {
                #[cfg(os_installed_command_trace)]
                { woke = true; }
            }
            crate::PARK_TIMEOUT => return Err(wire::TIMEOUT),
            crate::PARK_CANCEL => return Err(wire::CANCELLED),
            _ => return Err(wire::DENIED),
        }
    }
}

// Parent exit transfers wait ownership to the supervisor. Never reap a
// live shell's child. Do not offer the terminal to a new session yet.
pub(super) fn collect_orphans(g: &mut Guard) -> bool {
    if !g.supervisor { return false; }
    let mut done = true;
    for (i, r) in g.store().slots.iter_mut().enumerate() {
        if !r.command || r.parent != SUPERVISOR { continue; }
        if r.task == 0 && crate::release(i, r) { *r = crate::EMPTY; }
        else { done = false; }
    }
    done
}
