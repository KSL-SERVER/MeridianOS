// Single-boot issuer. Only this deployment console can install it. It
// owns resource lifetimes; the process ledger owns PIDs, stacks, maps,
// and the child's actual VFS loan. Never borrow that ledger in a callback.
use super::*;
use core::{cell::UnsafeCell, sync::atomic::{AtomicBool, Ordering}};
use wire::{CLOSED, DENIED, IO, LIMIT};
#[path = "installed_providers.rs"]
mod providers;
use providers::{Credentials, Security, Terminal};
#[path = "installed_storage_ipc.rs"]
mod ipc;
#[path = "installed_supervisor.rs"]
mod supervisor;
use supervisor::{Output, Control};

fn failed() -> ! { invariant() }
const ABSENT: u32 = 0;
const NO_CONSOLE: u32 = 1;
const NO_CREDENTIALS: u32 = 2;
const STARTING: u32 = 3;
const READY: u32 = 4;
const STOPPING: u32 = 5;
const REVOKED: u32 = 6;

// Deployment-only kernel policy. Non-login service IDs in their own
// reserved range, never borrowed from a root-owned executable, account
// catalog or caller. Only a live full binding has service privileges.
const POLICY: [(u32,u32);4] = [(4,996), (6,997), (3,998), (5,999)];
const _: () = {
    let mut i = 0;
    while i < POLICY.len() {
        assert!(POLICY[i].0 == PINS[ROLES[i]].0 && POLICY[i].1 != 0 && POLICY[i].1 < 1000);
        if i != 0 { assert!(POLICY[i-1].1 < POLICY[i].1); }
        i += 1;
    }
};

// The reader compares its five actual verified images with the issuer's
// independent build pins as well, before publishing the approval bit.
#[no_mangle]
pub static os_installed_policy_pins_v1: [[u8;32];5] =
    [PINS[0].1,PINS[1].1,PINS[2].1,PINS[3].1,PINS[4].1];

extern "C" {
    fn os_scheduler_installed_reserved_v1(task: u64, space: Space, role: u32) -> bool;
    fn os_scheduler_native_current_v1(task: u64, space: Space) -> bool;
    fn os_ipc_installed_live_v1(principal: u64) -> bool;
    fn os_ticks() -> u64;
}

#[derive(Clone, Copy)]
struct Task { id: Identity, index: usize, role: u32 }
impl Task {
    fn claim(owner: Owner, epoch: Epoch, generation: u64, role_index: usize) -> Option<Self> {
        let &(role,account) = POLICY.get(role_index)?;
        if owner.pid == 0 || owner.task == 0 || owner.space == 0 || owner.principal == 0 ||
           !unsafe { os_ipc_installed_live_v1(owner.principal) } { return None; }
        // Checked against the actual reserved task, including the sealed
        // owner address selected privately by the process ledger.
        let index = (0..PROCESS_SLOTS).find(|&i| (i == 0) == (role == 4) &&
            unsafe { os_scheduler_installed_reserved_v1(owner.task,sealed(i,owner.space),role) })?;
        let id = Identity { epoch, owner, uid: account, gid: account, generation,
                            digest: Digest(PINS.get(*ROLES.get(role_index)?)?.1) };
        Some(Self { id, index, role })
    }

    fn held(self) -> bool {
        let o = self.id.owner;
        let space = sealed(self.index,o.space);
        unsafe {
            os_ipc_installed_live_v1(o.principal) &&
               (os_scheduler_installed_reserved_v1(o.task,space,self.role) ||
                (os_scheduler_process_live_v1(o.task) &&
                 os_user_space_installed_live_v1(space,o.task,self.role)))
        }
    }

    fn executing(self) -> bool {
        let o = self.id.owner;
        unsafe { os_scheduler_native_current_v1(o.task,sealed(self.index,o.space)) }
    }
}

// Bind reservations to unique numbers in one non-recycled namespace.
// This is not IPC token generation. Actual transport grants never leave
// the supervisor, the child control ledger, or the storage broker.
struct Slots { local: [u64;COUNT], objects: [u64;COUNT] }
impl Slots {
    fn allocate(book: &mut Book) -> Option<Self> {
        let mut slots = Self { local: [0;COUNT], objects: [0;COUNT] };
        let mut object = 0;
        for (i,(local,obj)) in slots.local.iter_mut().zip(&mut slots.objects).enumerate() {
            *local = book.next()?;
            if i < 5 || !matches!(i%5,2|4) { object = book.next()?; }
            *obj = object;
        }
        Some(slots)
    }

    fn describe(&self, id: Identity, index: usize) -> Option<Slot> {
        let &(role,hash) = PINS.get(*ROLES.get(index/5)?)?;
        Some(Slot {
            owner: id.owner, epoch: id.epoch, generation: id.generation,
            local: *self.local.get(index)?, object: *self.objects.get(index)?,
            role, kind: if index < 5 { index as u32+1 } else { 6+(index%5) as u32 },
            digest: Digest(hash),
        })
    }
}

struct Group {
    init: Task, slots: Slots, security: Security, control: Control,
    #[cfg(all(os_installed_login_files, os_native_streams))]
    terminal_label: u64,
    issued: usize,
}
#[derive(Clone,Copy)]
struct Job { task: Task, grant: Grant, committed: bool }

struct Book {
    terminal: Option<Terminal>, credentials: Option<Credentials>,
    frozen: bool, installed: bool, attempted: bool, last: u64, status: u32,
    group: Option<Group>, jobs: [Option<Job>;3], output: Output,
}
impl Book {
    const EMPTY: Self = Self {
        terminal: None, credentials: None, frozen: false, installed: false,
        attempted: false, last: 0, status: ABSENT,
        group: None, jobs: [None;3], output: Output::EMPTY,
    };
    fn next(&mut self) -> Option<u64> {
        self.last = self.last.checked_add(1)?;
        Some(self.last)
    }

    fn open(&mut self, owner: Owner, epoch: Epoch) -> Result<Group,u32> {
        if !self.installed || self.attempted || !unsafe { os_scheduler_installed_console_v1() } ||
           !unsafe { os_installed_storage_committed_v1(epoch) } { return Err(REVOKED); }
        self.attempted = true;
        let m = unsafe { os_installed_storage_mounts_v1(epoch) };
        if epoch.inventory == 0 || epoch.inventory == epoch.view || m.root == 0 ||
           m.home == m.root || [epoch.view,epoch.inventory].iter().any(|&v| v == m.root || v == m.home) {
            return Err(REVOKED);
        }
        self.last = epoch.view.max(epoch.inventory).max(m.root).max(m.home);
        let init = Task::claim(owner,epoch,self.next().ok_or(REVOKED)?,0).ok_or(REVOKED)?;
        let slots = Slots::allocate(self).ok_or(REVOKED)?;
        let control = Control::open(owner.principal).ok_or(REVOKED)?;
        let security = Security::acquire(self,init.id,m.root,m.home,&slots)?;
        Ok(Group { init, slots, control,
            #[cfg(all(os_installed_login_files, os_native_streams))]
            terminal_label: security.label(self).ok_or(REVOKED)?,
            security, issued: 0 })
    }

    // Losing any root dependency poisons this boot, even if a provider
    // later presents the same values. Tear down outside provider calls;
    // never leave active grants for another task to inherit.
    fn current(&mut self) -> Option<&mut Group> {
        let group = self.group.as_mut()?;
        if self.status == REVOKED { return None; }
        if !group.init.held() || !group.security.current() || !group.control.connected() {
            self.status = REVOKED;
            return None;
        }
        Some(group)
    }

    fn job(&mut self, n: usize) -> Option<Job> {
        if n == 2 {
            let j = self.jobs[2].as_ref()?;
            if j.task.role != 5 || j.grant.role != j.task.role || j.grant.worker != j.task.id ||
               !self.group.as_ref()?.security.covers(&j.grant) {
                self.status = REVOKED;
                return None;
            }
        }
        let init = self.current()?.init.id;
        for (i,entry) in self.jobs.iter().enumerate().take(n+1) {
            let j = (*entry)?;
            if j.grant.init != init || !j.task.held() || (i != n && !j.committed) {
                return None;
            }
            if i == n { return Some(j); }
        }
        None
    }

    fn child(&mut self, init: Identity, owner: Owner, n: usize) -> Option<Job> {
        if self.status != STARTING || !unsafe { os_scheduler_installed_console_v1() } { return None; }
        let g = self.current()?;
        if g.init.id != init || g.issued != n || n >= 3 { return None; }
        // One-use delegation, including a failed attempted transfer.
        g.issued += 1;
        if n > 0 && !self.job(n-1)?.committed { return None; }
        let task = Task::claim(owner,init.epoch,self.next()?,n+1)?;
        let worker = task.id;
        if !distinct(worker,init) || self.jobs.iter().flatten().any(|j|
            !distinct(worker,j.task.id) || j.task.index == task.index) { return None; }
        let login = n == 2;
        let local = Five {
            input: if login { self.next()? } else { 0 },
            output: if login { self.next()? } else { 0 },
            error: self.next()?, send: self.next()?, recv: self.next()?,
        };
        let query = if login { 0 } else { self.next()? };
        let g = self.current()?;
        let i = (n+1)*5;
        let objects = Five {
            input: if login { g.slots.objects[0] } else { 0 },
            output: if login { g.slots.objects[1] } else { 0 },
            error: g.slots.objects[2], send: *g.slots.objects.get(i+1)?,
            recv: *g.slots.objects.get(i+4)?,
        };
        let grant = Grant {
            init, worker, local, objects, image: *g.slots.objects.get(i)?,
            reader: u64::from(!login), query, ready_recv: *g.slots.local.get(i+2)?,
            stop_send: *g.slots.local.get(i+3)?, role: task.role, reserved: 0,
        };
        if login {
            if !g.security.bind(worker) { return None; }
            if self.current().is_none() {
                if let Some(group) = &mut self.group { group.security.detach(); }
                return None;
            }
        }
        Some(Job { task, grant, committed: false })
    }

    fn retire(&mut self) {
        self.status = REVOKED;
        self.group = None;
        self.jobs = [None;3];
        self.output.clear();
    }
}

struct Resident(UnsafeCell<Book>);
// SAFETY: BSP only, single guard, no ISR access. Nested entries are
// refused before borrowing the issuer. No references cross a return.
unsafe impl Sync for Resident {}
static RESIDENT: Resident = Resident(UnsafeCell::new(Book::EMPTY));
static BUSY: AtomicBool = AtomicBool::new(false);

fn access<T>(fallback: T, f: impl FnOnce(&mut Book) -> T) -> T {
    if !unsafe { crate::os_thread_can_park_v1() } || BUSY.swap(true,Ordering::Acquire) {
        return fallback;
    }
    let result = f(unsafe { &mut *RESIDENT.0.get() });
    BUSY.store(false,Ordering::Release);
    result
}

fn console<T:Copy>(fallback: T, f: impl FnOnce(&mut Book) -> T) -> T {
    let Some(g) = Guard::enter() else { return fallback; };
    if !g.supervisor { return fallback; }
    access(fallback,f)
}

// Only the preflight of a fully registered issuer or the same ready
// logind group may borrow the protected files. This guard never spans I/O.
#[cfg(os_installed_login_files)]
#[no_mangle]
pub extern "C" fn os_process_boot_login_eligible_v1(epoch: Epoch) -> bool {
    let Some(mut guard) = Guard::enter() else { return false; };
    if !guard.supervisor || !unsafe { os_installed_storage_committed_v1(epoch) } { return false; }
    let proof = ready_login(guard.store());
    let eligible = access(false, |b| {
        if !b.installed || b.terminal.is_none() || b.credentials.is_none() { return false; }
        if !b.attempted { return b.status == ABSENT && b.group.is_none(); }
        if b.status != READY { return false; }
        let Some(l) = proof else { return false; };
        b.job(2).is_some_and(|j| j.committed && j.grant.init.epoch == epoch &&
            j.grant.init == l.init && j.grant.worker == l.worker)
    });
    // A group may still be live after the terminal has cancelled one
    // expired attempt. Recheck that exact loan after every group check,
    // outside the issuer borrow and under the same single BSP guard.
    #[cfg(os_installed_verifier)]
    if eligible {
        extern "C" { fn os_installed_verifier_record_v1(epoch: Epoch) -> bool; }
        return unsafe { os_installed_verifier_record_v1(epoch) };
    }
    eligible
}

unsafe extern "C" fn reserve(owner: Owner, epoch: Epoch) -> bool {
    access(false, |b| {
        if b.attempted || b.group.is_some() { return false; }
        match b.open(owner,epoch) {
            Ok(group) => {
                b.group = Some(group);
                b.status = STARTING;
                b.current().is_some()
            }
            Err(code) => { b.status = code; false }
        }
    })
}

unsafe extern "C" fn current() -> Identity {
    access(core::mem::zeroed(),|b| b.current().map_or(core::mem::zeroed(),|g| g.init.id))
}

unsafe extern "C" fn slot(index: u32) -> Slot {
    access(core::mem::zeroed(),|b| b.current().and_then(|g|
        g.slots.describe(g.init.id,index as usize)).unwrap_or_else(|| core::mem::zeroed()))
}

// The installed bit is committed only after our one-shot registration
// of both permanent tables. The ledger cannot switch providers. False
// therefore means an ordinary v1 source, not a failed resident lookup.
// Between the caller's two live checks, recheck this exact group, then
// describe its immutable slots in one borrow. No call out during the walk.
pub(in super::super) fn resident_slots(m: &mut Member) -> Option<bool> {
    access(None, |b| {
        if !b.installed { return Some(false); }
        let g = b.current()?;
        if g.init.id != m.identity { return None; }
        m.read_slots(|i| g.slots.describe(g.init.id,i))?;
        Some(true)
    })
}

unsafe extern "C" fn release(owner: Owner) {
    if !os_scheduler_installed_console_v1() { invariant(); }
    if !access(false, |b| {
        if b.group.as_ref().is_some_and(|g| g.init.id.owner == owner) { b.retire(); }
        true
    }) { invariant(); }
}

fn position(role: u32) -> Option<usize> {
    match role { 6 => Some(0), 3 => Some(1), 5 => Some(2), _ => None }
}

unsafe extern "C" fn reserve_child(init: Identity, worker: Owner, role: u32) -> bool {
    access(false, |b| {
        let Some(n) = position(role) else { return false; };
        let Some(job) = b.child(init,worker,n) else { return false; };
        let Some(cell) = b.jobs.get_mut(n) else { invariant(); };
        if cell.replace(job).is_some() { invariant(); }
        true
    })
}

unsafe extern "C" fn current_child(role: u32) -> Grant {
    access(core::mem::zeroed(),|b| position(role).and_then(|n| b.job(n))
        .map_or(core::mem::zeroed(),|j| j.grant))
}

// Set only after this issuer has installed both one-shot tables. Do
// not change the commit point of an independently registered authority.
pub(super) fn installed() -> Option<bool> {
    access(None, |b| Some(b.installed))
}

pub(super) fn committed_login(grant: &Grant) -> bool {
    access(false, |b| b.installed && b.status == STARTING &&
        b.job(2).is_some_and(|j| j.committed && j.grant == *grant))
}

// The caller first resolves the real process-ledger worker. Re-enter
// only the permanent issuer, never derive authority from the wire frame.
#[cfg(all(os_installed_login_files, os_native_streams))]
pub(super) fn starting_login(grant: &Grant, executing: bool) -> Option<u64> {
    starting(grant,executing,|g| Some(g.terminal_label))
}

#[cfg(os_installed_verifier)]
pub(super) fn opening(grant: &Grant, executing: bool) -> Option<(u64,u64,u64)> {
    starting(grant,executing,|g| {
        let (terminal,key) = g.security.keys()?;
        Some((g.terminal_label,terminal,key))
    })
}

#[cfg(all(os_installed_login_files, os_native_streams))]
fn starting<T>(grant: &Grant, executing: bool, f: impl FnOnce(&Group)->Option<T>) -> Option<T> {
    access(None, |b| {
        if !b.installed || !b.frozen || !b.attempted || b.status != STARTING ||
            b.terminal.is_none() || b.credentials.is_none() { return None; }
        let j = b.job(2)?;
        if !j.committed || j.grant != *grant || (executing && !j.task.executing()) { return None; }
        let g = b.group.as_ref()?;
        if g.issued != 3 || !g.control.starting() { return None; }
        f(g)
    })
}

unsafe extern "C" fn commit_child(owner: Owner) {
    if !os_scheduler_installed_console_v1() || !access(false, |b| {
        let Some(j) = b.jobs.iter_mut().flatten().find(|j| j.task.id.owner == owner) else { return false; };
        if j.committed { return false; }
        j.committed = true;
        true
    }) { invariant(); }
}

unsafe extern "C" fn release_child(owner: Owner) {
    if !os_scheduler_installed_console_v1() { invariant(); }
    if !access(false, |b| {
        for (i,cell) in b.jobs.iter_mut().enumerate() {
            if cell.is_some_and(|j| j.task.id.owner == owner) {
                *cell = None;
                if i == 2 {
                    if let Some(g) = &mut b.group { g.security.detach(); }
                }
                break;
            }
        }
        // A partial reserve or an already revoked parent has no cell.
        true
    }) { invariant(); }
}

#[no_mangle]
pub extern "C" fn os_process_boot_authority_v1() -> bool {
    if !unsafe { os_installed_init_source_open_v1() } || !console(false, |b| {
        if b.frozen { return false; }
        b.frozen = true;
        true
    }) { return false; }
    let first = Source {
        version: 1, size: size_of::<Source>() as u32, reserve: Some(reserve),
        current: Some(current), slot: Some(slot), release: Some(release),
        perform: Some(supervisor::perform), poll: Some(supervisor::poll),
    };
    let children = Authority {
        version: 1, size: size_of::<Authority>() as u32, reserve: Some(reserve_child),
        current: Some(current_child), commit: Some(commit_child), release: Some(release_child),
        write: Some(supervisor::write_child),
    };
    // Never arm a partially registered issuer. The deployment entry must
    // refuse publication if either one-shot registration failed.
    if !unsafe { os_process_init_source_v1(first) && os_process_installed_children_v1(children) } {
        return false;
    }
    console(false, |b| { b.installed = true; true })
}

// Distinguish a queued READY (no collection yet) from actual supervisor
// receipt and orderly shutdown. The process ledger independently checks
// the original grant, mapping, mounted pair and init's child receipts.
#[cfg(os_installed_verifier)]
pub(super) fn runtime(grant: &Grant,p: &LoginOpen,executing: bool,closing: bool) -> Option<bool> {
    access(None, |b| {
        if !b.installed || !b.frozen || !b.attempted { return None; }
        let j = b.job(2)?;
        if !j.committed || j.grant != *grant || (executing && !j.task.executing()) { return None; }
        let g = b.group.as_ref()?;
        if g.issued != 3 || g.terminal_label != p.alias ||
            g.security.keys()? != (p.terminal,p.key) { return None; }
        match b.status {
            STARTING | READY | STOPPING if closing => Some(true),
            STARTING => Some(false),
            READY if g.control.running() => Some(true),
            _ => None,
        }
    })
}
