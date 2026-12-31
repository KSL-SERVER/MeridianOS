// The installed console can request only the first process. No image
// parameter, path, delegated raw IPC credential or ordinary session.
use super::{invariant, key, reaper, retire, process_native::{self, sealed}, native_values::{wire, Plan},
    Guard, Record, Space, Start, CONTEXT, EMPTY, IDENTITY, IMAGE, LIMIT, NO_RETURN, OK, SUPERVISOR, THREAD};
use core::mem::size_of;
#[path = "../resources/installed_pins.rs"]
mod pins;
pub(crate) use pins::PINS;
#[cfg(os_installed_command)]
pub(crate) use pins::COMMAND;
#[path = "init_values.rs"]
pub(crate) mod values;
pub(super) use values::PROCESS_SLOTS;
use values::*;
#[path = "process_init_calls.rs"]
mod calls;
pub(super) use calls::dispatch;
#[path = "installed_children.rs"]
pub(crate) mod children;

const COUNT: usize = 20;
const ROLES: [usize; 4] = [2, 4, 1, 3]; // init, mountd, deviced, logind
const _: () = assert!(PINS[2].0 == 4 && PINS[4].0 == 6 && PINS[1].0 == 3 && PINS[3].0 == 5);

#[repr(C)]
pub struct Slot {
    owner: Owner, epoch: Epoch, generation: u64, local: u64, object: u64,
    role: u32, kind: u32, digest: Digest,
}
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    version: u32, size: u32,
    reserve: Option<unsafe extern "C" fn(Owner, Epoch) -> bool>,
    current: Option<unsafe extern "C" fn() -> Identity>,
    slot: Option<unsafe extern "C" fn(u32) -> Slot>,
    release: Option<unsafe extern "C" fn(Owner)>,
    perform: Option<Perform>,
    poll: Option<unsafe extern "C" fn(Identity, u64, u32) -> u32>,
}
const _: () = assert!(size_of::<Slot>() == 112 && size_of::<Source>() == 56);

type Loan = unsafe extern "C" fn(Epoch, *const u8, usize) -> Start;
extern "C" {
    fn os_installed_borrow_init_v1(launch: Loan) -> Start;
    fn os_installed_init_source_open_v1() -> bool;
    fn os_thread_yield();
    fn os_installed_storage_committed_v1(epoch: Epoch) -> bool;
    fn os_installed_sha256_v1(data: *const u8, length: u32, out: *mut [u8; 32]) -> bool;
    fn os_scheduler_init_reserve_v1(space: Space) -> u64;
    fn os_scheduler_init_finish_v1(task: u64, space: Space, commit: bool);
    fn os_scheduler_process_live_v1(task: u64) -> bool;
    fn os_user_space_init_seal_v1(space: Space, owner: *const core::ffi::c_void,
                                 reaper: *const core::ffi::c_void, task: u64) -> bool;
}

impl Owner {
    fn of(r: &Record) -> Self {
        Self { pid: r.pid, task: r.task, space: r.space, principal: r.principal }
    }
}
#[derive(Clone, Copy)]
struct Member {
    identity: Identity, local: [u64; COUNT], objects: [u64; COUNT],
    children: [u64; 3], ready: u32,
}

impl Source {
    fn drop_owner(self, owner: Owner) {
        let Some(release) = self.release else { invariant(); };
        unsafe { release(owner); }
    }

    // Every value comes from the permanent providers, not from the entry
    // block. A live generation is immutable, including the object behind
    // each number. No registry or process borrow over a provider call.
    #[inline(never)]
    fn inspect(self, owner: Owner, epoch: Epoch) -> Option<Member> {
        if !unsafe { os_installed_storage_committed_v1(epoch) } { return None; }
        let current = self.current?;
        let identity = unsafe { current() };
        if identity.epoch != epoch || identity.owner != owner || identity.generation == 0 ||
           !(1..1000).contains(&identity.uid) || !(1..1000).contains(&identity.gid) ||
           identity.digest != Digest(PINS[2].1) { return None; }
        let mut m = Member { identity, local: [0; COUNT], objects: [0; COUNT],
                             children: [0; 3], ready: 0 };
        // A deployment may only opt in by registering both one-shot
        // tables. Never fall back to a second source on a failed batch.
        #[cfg(os_installed_authority)]
        let filled = children::resident_slots(&mut m)?;
        #[cfg(not(os_installed_authority))]
        let filled = false;
        if !filled {
            let slot = self.slot?;
            m.read_slots(|i| Some(unsafe { slot(i as u32) }))?;
        }
        (identity == unsafe { current() } && unsafe { os_installed_storage_committed_v1(epoch) })
            .then_some(m)
    }
}

impl Member {
    // Identical checks for scalar providers and the resident issuer.
    // Local scratch only: no process borrow, new guard or live cache.
    fn read_slots(&mut self, describe: impl Fn(usize) -> Option<Slot>) -> Option<()> {
        let identity = self.identity;
        for i in 0..COUNT {
            let slot = describe(i)?;
            let &(role, hash) = PINS.get(ROLES[i / 5])?;
            let kind = if i < 5 { i + 1 } else { 6 + i % 5 };
            if slot.owner != identity.owner || slot.epoch != identity.epoch ||
               slot.generation != identity.generation || slot.role != role ||
               slot.digest != Digest(hash) || slot.kind != kind as u32 ||
               slot.object == 0 || slot.local == 0 { return None; }
            for j in 0..i {
                let pair = matches!(kind, 8 | 10) && j + 1 == i;
                if self.local[j] == slot.local || (self.objects[j] == slot.object) != pair { return None; }
            }
            self.local[i] = slot.local;
            self.objects[i] = slot.object;
        }
        Some(())
    }

    fn matches(&self, source: Source) -> bool {
        source.inspect(self.identity.owner, self.identity.epoch).as_ref().is_some_and(|other|
            other.identity == self.identity && other.local.iter().zip(&self.local).all(|(a,b)| a == b) &&
            other.objects.iter().zip(&self.objects).all(|(a,b)| a == b))
    }
    fn handles(&self) -> wire::Handles {
        wire::Handles { input: self.local[0], output: self.local[1], error: self.local[2],
                        send: self.local[3], recv: self.local[4] }
    }
    // Ordinary D-028 start_data: argv[0], then 15 fixed-width local
    // indices. Never serialize owner IDs, resource IDs, digests or tokens.
    fn arguments(&self) -> [u8; 290] {
        let mut data = [0; 290];
        let prefix = b"\x01\0\x22\x01\x10\0\0\0\x0a\0/sbin/init";
        for (b, p) in data.iter_mut().zip(prefix) { *b = *p; }
        for i in 0..15 {
            let offset = 20 + 18 * i;
            data[offset] = 16;
            let n = self.local[5 + i];
            for j in 0..16 {
                data[offset + 17 - j] = b"0123456789abcdef"[((n >> (j * 4)) & 15) as usize];
            }
        }
        data
    }
}

#[derive(Clone, Copy)]
struct Waiting { key: usize, subject: u64, op: u32 }

pub(super) struct Ledger {
    pub(super) workers: children::State,
    source: Option<Source>, last: u64, member: Option<Member>,
    returned: bool, revoked: bool, waiting: Option<Waiting>,
}
impl Ledger {
    pub(super) const EMPTY: Self = Self {
        workers: children::State::EMPTY,
        source: None, last: 0, member: None, returned: false, revoked: false, waiting: None,
    };
    pub(super) fn detach(&mut self, r: &Record) {
        let (Some(m), Some(source)) = (self.member.take(), self.source) else { invariant(); };
        if m.identity.owner != Owner::of(r) || self.waiting.is_some() { invariant(); }
        source.drop_owner(m.identity.owner);
    }
}

/// # Safety
/// Only resident, independently authorized service providers may register.
/// No operation below is reachable by passing a table to a user program.
#[no_mangle]
pub unsafe extern "C" fn os_process_init_source_v1(source: Source) -> bool {
    if source.version != 1 || source.size as usize != size_of::<Source>() ||
       source.reserve.is_none() || source.current.is_none() || source.slot.is_none() ||
       source.release.is_none() || source.perform.is_none() || source.poll.is_none() ||
       !os_installed_init_source_open_v1() { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().issued != 0 || g.store().first.source.is_some() { return false; }
    g.store().first.source = Some(source);
    true
}

fn error(status: u32) -> Start { Start { pid: 0, status, reserved: 0 } }

#[no_mangle]
pub extern "C" fn os_process_installed_init_v1() -> Start {
    if !unsafe { super::os_scheduler_service_context_v1() } { return error(CONTEXT); }
    // The callback itself is private. Only the paired view lends an
    // image; its VFS reference and exclusive loan survive to our return.
    let result = unsafe { os_installed_borrow_init_v1(launch) };
    if result.pid != 0 {
        // Do not let a pending timer at guard release run the user image
        // while it is still lent, before VFS release and PID commitment.
        let Some(mut g) = Guard::enter() else { invariant(); };
        let Some(m) = g.store().first.member else { invariant(); };
        if !g.supervisor || m.identity.owner.pid != result.pid || g.store().first.returned {
            invariant();
        }
        g.store().first.returned = true;
    }
    result
}

unsafe extern "C" fn run() -> u32 {
    loop {
        let Some(mut g) = Guard::enter() else { invariant(); };
        if !g.bound().is_some_and(|r| r.initial) { invariant(); }
        if g.store().first.returned { break; }
        drop(g);
        os_thread_yield();
    }
    process_native::builtin::run()
}

unsafe extern "C" fn launch(epoch: Epoch, image: *const u8, bytes: usize) -> Start {
    let Some(mut g) = Guard::enter() else { return error(CONTEXT); };
    if !g.supervisor || g.store().issued != 0 || g.store().first.member.is_some() ||
        g.store().slots.iter().any(|r| r.pid != 0) { return error(CONTEXT); }
    let Some(source) = g.store().first.source else { return error(IDENTITY); };
    if epoch.view == 0 || epoch.inventory == 0 || epoch.inventory == epoch.view ||
        !os_installed_storage_committed_v1(epoch) { return error(IDENTITY); }
    let mut digest = Digest([0; 32]);
    if image.is_null() || !(1..=65536).contains(&bytes) ||
       !os_installed_sha256_v1(image, bytes as u32, &mut digest.0) ||
       digest != Digest(PINS[2].1) { return error(IMAGE); }

    // Only the first transaction can use the empty ledger. The PID is
    // assigned by the ledger. No permission depends on its numeric value.
    let Some(pid) = g.store().issued.checked_add(1) else { return error(LIMIT); };
    let peer = super::os_ipc_register_v1();
    if peer.status != OK { return error(IDENTITY); }
    if peer.token == 0 || peer.reserved != 0 { invariant(); }
    let made = super::os_user_space_create_v1(key(0), image, bytes);
    if made.status != OK { retire(peer.token); return error(IMAGE); }
    if made.space.owner != key(0) || made.space.token == 0 { invariant(); }
    let target = sealed(0, made.space.token);
    let task = os_scheduler_init_reserve_v1(target);
    let owner = Owner { pid, task, space: target.token, principal: peer.token };
    let attempt = if task == 0 { Err(THREAD) }
        else { prepare(&mut g, source, epoch, owner, made.space, target) };
    let (m, native_bytes) = match attempt {
        Err(status) => {
            if task != 0 {
                source.drop_owner(owner);
                os_scheduler_init_finish_v1(task, target, false);
            }
            if !super::os_user_space_destroy_v1(made.space) { invariant(); }
            retire(peer.token);
            return error(status);
        }
        Ok(v) => v,
    };
    // No fallible work after exclusive map transfer, no scheduling until
    // both ledgers and the scheduler have published the same identity.
    let store = g.store();
    store.first.member = Some(m);
    store.slots[0] = Record {
        pid, parent: SUPERVISOR, task, principal: peer.token, space: target.token,
        entry: Some(run), reason: NO_RETURN, native_bytes,
        initial: true, ..EMPTY
    };
    store.issued = pid;
    os_scheduler_init_finish_v1(task, target, true);
    Start { pid, status: OK, reserved: 0 }
}

#[inline(never)]
unsafe fn prepare(g: &mut Guard, source: Source, epoch: Epoch, owner: Owner,
                  staging: Space, target: Space) -> Result<(Member, u32), u32> {
    if !source.reserve.ok_or(IDENTITY)?(owner, epoch) { return Err(IDENTITY); }
    let m = source.inspect(owner, epoch).ok_or(IDENTITY)?;
    if m.identity.generation <= g.store().first.last { return Err(IDENTITY); }
    g.store().first.last = m.identity.generation;
    let args = m.arguments();
    let input = process_native::Input::plain(args.as_ptr(), args.len() as u32);
    let bytes = g.store().scratch.stage_bound(staging, owner.pid, input, m.handles())?;
    if !m.matches(source) { return Err(IDENTITY); }
    if !os_user_space_init_seal_v1(staging, target.owner, reaper(0), owner.task) { return Err(IMAGE); }
    Ok((m, bytes))
}

// Called with the existing single guard, before each actual turn and
// again when dispatching after the gate has restored the kernel root.
pub(super) fn active(g: &mut Guard) -> bool {
    let Some((r, _)) = process_native::current(g) else { return false; };
    if !r.initial || r.parent != SUPERVISOR || r.clock { return false; }
    let owner = Owner::of(r);
    let l = &g.store().first;
    let (Some(m), Some(source)) = (l.member, l.source) else { return false; };
    let ok = l.returned && !l.revoked && m.identity.owner == owner &&
        unsafe { os_scheduler_process_live_v1(owner.task) &&
                 children::os_user_space_installed_live_v1(sealed(0,owner.space),owner.task,4) } &&
        m.matches(source);
    if !ok { g.store().first.revoked = true; }
    ok
}

// Console-side level check. No process ledger or mutable mapping borrow
// survives across park. Timers/cancellation compete through the ordinary
// scheduler, and stale authority breaks even an indefinite child wait.
#[no_mangle]
pub extern "C" fn os_process_init_poll_v1() {
    if !unsafe { super::os_scheduler_service_context_v1() } { return; }
    children::poll();
    #[cfg(os_native_streams)]
    crate::native_sessions::pty::installed::poll();
    let Some(mut g) = Guard::enter() else { return; };
    let l = &g.store().first;
    let Some(w) = l.waiting else { return; };
    let (Some(m), Some(source)) = (l.member, l.source) else { invariant(); };
    let cancel = if l.revoked || !m.matches(source) {
        g.store().first.revoked = true;
        true
    } else {
        if w.op == wire::WAIT { return; } // ordinary collection wakes this
        let Some(poll) = source.poll else { invariant(); };
        match unsafe { poll(m.identity, w.subject, w.op) } {
            0 => return,
            1 => false,
            2 => true,
            _ => invariant(),
        }
    };
    unsafe { super::os_thread_wake_v1(m.identity.owner.task, key(w.key), cancel); }
}
