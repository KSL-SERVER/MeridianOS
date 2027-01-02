// Only the resident process ledger produces storage requests. The
// private rendezvous never hands a storage lease, raw capability, mapped
// pointer or user address to a scheduler callback or storage provider.
use super::*;
use wire::{CLOSED, DENIED, IO, LIMIT};
#[cfg(os_installed_mount_trace)]
use crate::installed_mount_trace as trace;

#[path = "installed_storage_ipc.rs"]
mod ipc;
#[path = "installed_loan_wait.rs"]
mod loan;
#[cfg(os_installed_verifier)]
#[path = "installed_login_open.rs"]
mod opening;
#[cfg(os_installed_verifier)]
use opening::Admission;
fn failed() -> ! { invariant() }

const BIND: u32 = 0;
#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
struct Actor { owner: Owner, uid: u32, gid: u32, digest: Digest }
impl From<Identity> for Actor {
    fn from(i: Identity) -> Self {
        Self { owner: i.owner, uid: i.uid, gid: i.gid, digest: i.digest }
    }
}
#[repr(C)]
struct Lease {
    generation: u64, epoch: Epoch, init: Actor, worker: Actor,
    reader: u64, error: u64, ready_send: u64, stop_recv: u64, ready_recv: u64, stop_send: u64,
    role: u32, reserved: u32,
}
#[repr(C)]
#[derive(Clone, Copy)]
struct Offer {
    serial: u64, generation: u64, handle: u64, deadline: u64, current: Actor,
    role: u32, op: u32, bytes: u32, reserved: u32, data: [u8; 8],
}
#[repr(C)]
struct Answer { status: u32, bytes: u32, data: [u8; 184] }
#[repr(C)]
struct Source {
    version: u32, size: u32,
    live: unsafe extern "C" fn(u32) -> Lease,
    pending: unsafe extern "C" fn() -> Offer,
    finish: unsafe extern "C" fn(u64, *const Answer),
}
const _: () = assert!(size_of::<Actor>() == 72 && size_of::<Lease>() == 224 &&
    size_of::<Offer>() == 128 && size_of::<Answer>() == 192 && size_of::<Source>() == 32);

extern "C" {
    fn os_installed_storage_source_v1(source: Source) -> bool;
    fn os_boot_storage_step_v1() -> bool;
    fn os_ticks() -> u64;
    static os_process_tick_hz_v1: u32;
    fn os_native_reply_valid_v1(call: wire::Call, reply: wire::Reply) -> bool;
    fn os_user_space_installed_output_v1(space: Space, task: u64, role: u32, queue: *const c_void,
        address: u64, capacity: u32, bytes: u32, data: *const u8) -> bool;
}

pub(super) unsafe fn register() -> bool {
    os_installed_storage_source_v1(Source { version: 1, size: size_of::<Source>() as u32,
                                            live: lease, pending, finish })
}

// Called synchronously by Registry::step, only while the external
// console owns the sole BSP preemption hold. The caller of step retains
// no ledger borrow. There is no asynchronous access from an ISR.
unsafe extern "C" fn lease(role: u32) -> Lease {
    if !os_scheduler_installed_console_v1() || !matches!(role,1 | 2) {
        return core::mem::zeroed();
    }
    let Some(g) = live(&mut *crate::BSP.0.get(), (role - 1) as usize) else {
        return core::mem::zeroed();
    };
    Lease {
        generation: g.worker.generation, epoch: g.init.epoch,
        init: g.init.into(), worker: g.worker.into(), reader: g.reader,
        error: g.local.error, ready_send: g.local.send, stop_recv: g.local.recv,
        ready_recv: g.ready_recv, stop_send: g.stop_send, role, reserved: 0,
    }
}

#[derive(Clone, Copy)]
struct Exchange {
    caller: usize, n: usize, address: u64, capacity: u32, deadline: u64,
    offer: Offer, reply: Option<wire::Reply>, sleeping: bool,
    #[cfg(os_installed_mount_trace)]
    turn: trace::Turn,
}
static QUEUES: [u8; 4] = [6; 4];
fn wait_key(caller: usize) -> *const c_void {
    QUEUES.as_ptr().wrapping_add(caller).cast()
}
impl Exchange {
    #[cfg(not(os_installed_verifier))]
    fn runtime(&self) -> bool { false }

    fn login_open(&self) -> bool {
        cfg!(os_installed_verifier) && self.n == 2 && self.offer.op == wire::WRITE && !self.runtime()
    }

    fn login_read(&self) -> bool {
        cfg!(all(os_installed_login_files, os_native_streams)) &&
            self.n == 2 && self.offer.op == wire::READ && !self.runtime()
    }

    #[cfg(os_installed_mount_trace)]
    fn trace_check(&self, io: &mut State, now: u64) {
        if self.caller != 1 || !matches!(self.offer.op,BIND | wire::READ) { return; }
        // pending() checks a copy. Keep its original handoff for checked(),
        // but carry the first clock to the next call on the live ticket.
        if self.n == 0 && self.offer.op == wire::READ && self.offer.bytes == 184 &&
           io.selected == Some(1) {
            if let Some(slot) = &mut io.slots[1] {
                if slot.offer.serial == self.offer.serial && slot.offer.generation == self.offer.generation {
                    slot.turn.pending(now);
                }
            }
        }
        trace::checked(now,self.turn);
    }

    fn check(&self, s: &mut Store) -> Result<Space,u32> {
        let g = live(s,self.n).ok_or(DENIED)?;
        let actor = self.offer.current.owner;
        let task = actor.task;
        let space = if self.caller == 0 && actor == g.init.owner {
            sealed(0,actor.space)
        } else if self.caller == self.n+1 && actor == g.worker.owner {
            mapped(s,g).ok_or(DENIED)?
        } else { return Err(DENIED); };
        if g.worker.generation != self.offer.generation ||
           !unsafe { os_scheduler_installed_parked_v1(task,space,wait_key(self.caller)) } {
            return Err(DENIED);
        }
        if self.deadline != 0 {
            let now = unsafe { os_ticks() };
            #[cfg(os_installed_mount_trace)]
            self.trace_check(&mut s.first.workers.io,now);
            if now >= self.deadline { return Err(wire::TIMEOUT); }
        }
        let command = self.login_open() || (self.runtime() && self.offer.op == wire::WRITE);
        if self.offer.op != wire::SEND && !command && !self.output(space,0,ptr::null()) {
            return Err(wire::RANGE);
        }
        Ok(space)
    }

    fn output(&self, space: Space, bytes: u32, data: *const u8) -> bool {
        let kind = if self.caller == 0 { 4 } else { role(self.n) };
        unsafe {
            os_user_space_installed_output_v1(space,self.offer.current.owner.task,kind,
                wait_key(self.caller),self.address,self.capacity,bytes,data)
        }
    }

    fn complete(&self, s: &mut Store, space: Space, answer: &Answer) -> wire::Reply {
        if answer.status != 0 { return err(answer.status); }
        let n = answer.bytes;
        match self.offer.op {
            BIND if n == 160 => {
                let Some(bound) = s.first.workers.io.bound.get_mut(self.n) else { invariant(); };
                *bound = true;
            }
            wire::READ if n == self.capacity => (),
            wire::SEND if n == self.capacity => return ok(n.into()),
            wire::RECV if self.caller == 0 && n == 8 && answer.data[..8] == *b"ready-v1" => {
                let Some(m) = s.first.member.as_mut() else { invariant(); };
                m.ready |= 1 << self.n;
            }
            wire::RECV if self.caller != 0 && n == 7 && answer.data[..7] == *b"stop-v1" => (),
            _ => invariant(),
        }
        if !self.output(space,n,answer.data.as_ptr()) { invariant(); }
        ok(n.into())
    }
}

pub(super) struct State {
    #[cfg(all(os_installed_login_files, os_native_streams))]
    login_wait: Option<(u64,u64)>,
    #[cfg(all(os_installed_login_files, os_native_streams))]
    login_end: u64,
    #[cfg(all(os_installed_login_files, os_native_streams))]
    assigned: bool,
    #[cfg(os_installed_verifier)]
    admission: Option<Admission>,
    drain: loan::Wait,
    seq: u64, selected: Option<usize>, slots: [Option<Exchange>; 4],
    attempted: [bool; 2], bound: [bool; 2], login: Option<ipc::Pipes>,
}
impl State {
    pub(super) const EMPTY: Self = Self {
        #[cfg(all(os_installed_login_files, os_native_streams))]
        login_wait: None,
        #[cfg(all(os_installed_login_files, os_native_streams))]
        login_end: 0,
        #[cfg(all(os_installed_login_files, os_native_streams))]
        assigned: false,
        #[cfg(os_installed_verifier)]
        admission: None,
        drain: loan::Wait::EMPTY, seq: 0, selected: None, slots: [None;4], attempted: [false;2], bound: [false;2], login: None,
    };
    pub(super) fn before_loan(&mut self, t: Ticket, m: &Member, jobs: &[Option<Grant>;3]) {
        self.drain = loan::Wait::begin(t.serial,t.n,m.ready,|n,bytes| {
            let job = jobs.get(n)?.as_ref()?;
            let x = self.slots.get(n+1)?.as_ref()?;
            let o = &x.offer;
            if job.init != t.init || job.role != role(n) ||
               m.children.get(n) != Some(&job.worker.owner.pid) ||
               self.bound.get(n) != Some(&true) || x.reply.is_some() || x.sleeping ||
               x.n != n || x.caller != n+1 || x.capacity != bytes || o.bytes != bytes ||
               o.op != wire::READ || o.role != n as u32+1 || o.handle != job.reader ||
               o.reserved != 0 || o.data != [0;8] || o.deadline != x.deadline ||
               o.generation != job.worker.generation || o.current != job.worker.into() {
                return None;
            }
            Some(loan::Read { serial: o.serial, generation: o.generation, end: x.deadline })
        });
    }
    pub(super) fn defer(&mut self, t: Ticket, jobs: &[Option<Grant>;3]) -> bool {
        self.drain.defer(t.serial,t.n,|| unsafe { (os_ticks(),os_process_tick_hz_v1) },
            |n,serial| {
                if let Some(id) = serial {
                    let x = self.slots.get(n+1)?.as_ref()?;
                    if x.offer.serial != id || x.reply.is_some() || x.sleeping { return None; }
                }
                Some(jobs.get(n)?.as_ref()?.worker.generation)
            })
    }
    pub(super) fn end_loan_wait(&mut self) { self.drain = loan::Wait::EMPTY; }
    pub(super) fn reserve(&mut self, n: usize, grant: &Grant) -> Result<(),u32> {
        if n == 2 {
            self.login = Some(ipc::Pipes::new(grant.init.owner.principal,grant.worker.owner.principal)?);
        }
        Ok(())
    }
    pub(super) fn rollback(&mut self, n: usize) {
        if n == 2 {
            self.login = None;
            #[cfg(os_installed_verifier)]
            { self.admission = None; }
        }
    }
    fn login_signal(&mut self, stop: bool) -> Result<&mut ipc::Signal,u32> {
        let pipes = self.login.as_mut().ok_or(DENIED)?;
        #[cfg(os_installed_authority)]
        if !pipes.connected() { return Err(DENIED); }
        Ok(if stop { &mut pipes.stop } else { &mut pipes.ready })
    }
    pub(super) fn login_open(&self) -> bool {
        self.login.as_ref().is_some_and(|p| {
            #[cfg(os_installed_authority)]
            if !p.connected() { return false; }
            p.ready.delivered() && p.stop.open_for_send()
        })
    }
    pub(super) fn detach(&mut self,n: usize) {
        if self.slots.get(n+1).is_none_or(Option::is_some) { invariant(); }
        self.drain.retire(n);
        self.rollback(n);
    }
    fn selected(&self) -> Option<Exchange> { *self.slots.get(self.selected?)? }
    fn reply(&mut self,x: Exchange,r: wire::Reply) {
        let Some(slot) = self.slots.get_mut(x.caller).and_then(Option::as_mut) else { invariant(); };
        if slot.offer.serial != x.offer.serial || slot.reply.replace(r).is_some() { invariant(); }
    }
}

unsafe extern "C" fn pending() -> Offer {
    if !os_scheduler_installed_console_v1() { return core::mem::zeroed(); }
    let s = &mut *crate::BSP.0.get();
    let Some(x) = s.first.workers.io.selected() else { return core::mem::zeroed(); };
    if x.n >= 2 || x.reply.is_some() { return core::mem::zeroed(); }
    // This runs once before I/O and again after. A timeout or withdrawal
    // on the second call must prevent the registry's apply(), in particular
    // for a one-shot BIND whose internal transport has no deadline.
    #[cfg(os_installed_mount_trace)]
    if x.caller == 1 && matches!(x.offer.op,BIND | wire::READ) { trace::checking(); }
    if let Err(code) = x.check(s) {
        s.first.workers.io.reply(x,err(code));
        return core::mem::zeroed();
    }
    x.offer
}

unsafe extern "C" fn finish(serial: u64, answer: *const Answer) {
    if !os_scheduler_installed_console_v1() || answer.is_null() { invariant(); }
    let s = &mut *crate::BSP.0.get();
    let Some(x) = s.first.workers.io.selected() else { invariant(); };
    if x.n >= 2 || x.offer.serial != serial || x.reply.is_some() { invariant(); }
    // The final pending check was the linearization point. A timer
    // interrupt after apply must not turn a committed send into a failure.
    let reply = match (Exchange { deadline: 0, ..x }).check(s) {
        Ok(space) => x.complete(s,space,&*answer),
        Err(code) => err(code),
    };
    s.first.workers.io.reply(x,reply);
}

// A metadata loan, never a BIND to a storage reader. No process guard,
// private provider reference or mapped destination survives the loan.
#[cfg(all(os_installed_login_files, os_native_streams))]
#[path = "installed_login_frame.rs"]
mod frame;
#[cfg(all(os_installed_login_files, os_native_streams))]
#[derive(PartialEq)]
struct Assignment {
    grant: Grant, mount: u64, device: u64, root: u64, home: u64, alias: u64, end: u64,
}
#[cfg(all(os_installed_login_files, os_native_streams))]
impl Assignment {
    fn open(s: &Store) -> bool {
        let w = &s.first.workers;
        !w.supervised && s.first.member.is_some_and(|m| m.ready == 3) &&
            s.sessions.login_source() && w.io.bound == [true,true] &&
            w.io.login.as_ref().is_some_and(|p| p.connected() &&
                p.ready.open_for_send() && p.stop.open_for_send())
    }

    // The original five-second init receive bounds the handoff even
    // when the worker supplies a later deadline. Neither operation is
    // consumed here. Init may not yet have returned from the spawn.
    fn parent_wait(s: &Store, grant: &Grant) -> Result<Exchange,u32> {
        let wait = s.first.workers.io.slots[0].ok_or(wire::AGAIN)?;
        let r = &wait.offer;
        if wait.caller != 0 || wait.n != 2 || r.current != grant.init.into() ||
           r.op != wire::RECV || r.handle != grant.ready_recv || wait.capacity != 64 ||
           r.bytes != 64 || r.role != 3 || r.reserved != 0 || r.data != [0;8] ||
           wait.deadline == 0 || wait.deadline == u64::MAX || r.deadline != wait.deadline ||
           wait.reply.is_some_and(|a| !wait.sleeping || a.status != u64::from(wire::AGAIN)) {
            return Err(DENIED);
        }
        Ok(wait)
    }

    fn waiting(s: &mut Store, grant: &Grant) -> Result<u64,u32> {
        let wait = Self::parent_wait(s,grant)?;
        let r = &wait.offer;
        wait.check(s)?;
        // A failed output or delayed VFS loan cannot splice in a new
        // parent wait, even one carrying the same absolute deadline.
        let key = (r.serial,wait.deadline);
        let io = &mut s.first.workers.io;
        if *io.login_wait.get_or_insert(key) != key { return Err(DENIED); }
        Ok(wait.deadline)
    }

    fn inspect(s: &mut Store, x: Exchange) -> Result<(Self,Space),u32> {
        let space = x.check(s)?;
        let w = &s.first.workers;
        let r = &x.offer;
        let grant = w.jobs[2].ok_or(DENIED)?;
        if !Self::open(s) || w.io.assigned || w.io.login_end != x.deadline ||
           x.caller != 3 || x.n != 2 || x.capacity != 184 || x.deadline == 0 ||
           x.deadline == u64::MAX || r.deadline != x.deadline || r.op != wire::READ ||
           r.handle != grant.local.input || r.current != grant.worker.into() ||
           r.bytes != 184 || r.role != 3 || r.reserved != 0 || r.data != [0;8] ||
           w.io.selected().is_none_or(|q| q.offer.serial != r.serial || q.reply.is_some()) {
            return Err(DENIED);
        }
        let mount = w.jobs[0].ok_or(DENIED)?.worker.generation;
        let device = w.jobs[1].ok_or(DENIED)?.worker.generation;
        let end = Self::waiting(s,&grant)?.min(x.deadline);
        let alias = authority::starting_login(&grant,false).ok_or(DENIED)?;
        let epoch = grant.init.epoch;
        let Mounts { root,home } = unsafe { os_installed_storage_mounts_v1(epoch) };
        if epoch.view == 0 || epoch.view >= epoch.inventory || epoch.inventory >= root ||
           (home != 0 && home <= root) || root.max(home) >= alias || alias >= grant.worker.generation {
            return Err(DENIED);
        }
        if unsafe { os_ticks() } >= end { return Err(wire::TIMEOUT); }
        Ok((Self { grant,mount,device,root,home,alias,end },space))
    }

    #[inline(never)]
    fn borrow(x: Exchange) -> Result<(Self,[[u8;64];2]),u32> {
        extern "C" {
            fn os_boot_login_volumes_v1(epoch: Epoch, init: u64, mount: u64, device: u64,
                                         root: u64, home: u64, end: u64, ids: *mut [[u8;64];2]) -> bool;
        }
        let a = {
            let mut g = Guard::enter().ok_or(DENIED)?;
            if !g.supervisor { return Err(DENIED); }
            Self::inspect(g.store(),x)?.0
        };
        let mut ids = [[0;64];2];
        let init = a.grant.init;
        let ok = unsafe { os_boot_login_volumes_v1(init.epoch,init.owner.pid,a.mount,a.device,
                                                    a.root,a.home,a.end,&mut ids) };
        if unsafe { os_ticks() } >= a.end { return Err(wire::TIMEOUT); }
        if !ok { return Err(IO); }
        Ok((a,ids))
    }

    #[inline(never)]
    fn finish(s: &mut Store, x: Exchange, loan: Result<(Self,[[u8;64];2]),u32>) -> Result<u64,u32> {
        let (before,ids) = loan?;
        let (a,space) = Self::inspect(s,x)?;
        let hz = unsafe { os_process_tick_hz_v1 };
        if before != a || hz == 0 || !ids[0].iter().zip(&ids[1]).all(|(p,q)| p == q) {
            return Err(DENIED);
        }
        let data = frame::encode(hz,a.grant.worker.generation,a.alias,a.grant.init.epoch.view,
                                 a.root,a.home,&ids);
        if !unsafe { os_installed_storage_committed_v1(a.grant.init.epoch) } { return Err(DENIED); }
        if unsafe { os_ticks() } >= a.end { return Err(wire::TIMEOUT); }
        if !x.output(space,184,data.as_ptr()) { return Err(wire::RANGE); }
        s.first.workers.io.assigned = true;
        s.first.workers.io.login_end = a.end;
        #[cfg(os_installed_verifier)]
        { s.first.workers.io.admission = Some(Admission::new(a,x.deadline)); }
        Ok(184)
    }
}

// Login gets two real, private, one-use directions only. This is not
// the login provider, a password channel or a way to start a session.
fn control(s: &mut Store, x: Exchange) -> wire::Reply {
    let space = match x.check(s) { Ok(v) => v, Err(e) => return err(e) };
    let sending = x.offer.op == wire::SEND;
    #[cfg(os_installed_verifier)]
    let mut provision = None;
    #[cfg(all(os_installed_login_files, os_native_streams))]
    if sending && x.caller == 3 {
        // A bare SEND cannot substitute for the same worker's handoff.
        let w = &s.first.workers;
        let Some(grant) = w.jobs[2] else { return err(DENIED); };
        if !w.io.assigned || !Assignment::open(s) ||
           authority::starting_login(&grant,false).is_none() { return err(DENIED); }
        let end = w.io.login_end;
        if let Err(e) = Assignment::waiting(s,&grant) { return err(e); }
        if unsafe { os_ticks() } >= end { return err(wire::TIMEOUT); }
        #[cfg(os_installed_verifier)]
        {
            // The original worker must also have a complete independent
            // runtime. AUTH-OPEN alone still cannot admit a READY.
            provision = Admission::supported(s,grant,false);
            if provision.is_none() { return err(DENIED); }
        }
    }
    let signal = match s.first.workers.io.login_signal(sending == (x.caller == 0)) {
        Ok(v) => v, Err(e) => return err(e),
    };
    if sending {
        if let Err(e) = signal.send(x.capacity,x.offer.data) { return err(e); }
        #[cfg(os_installed_verifier)]
        if let Some(p) = provision { Admission::sent(s,p); }
        return ok(x.capacity.into());
    }
    if signal.delivered() { return err(CLOSED); }
    if !signal.queued() { return err(wire::AGAIN); }
    let (n,text) = match signal.receive() { Ok(v) => v, Err(e) => return err(e) };
    let mut a = Answer { status: 0, bytes: n, data: [0;184] };
    for (dst, b) in a.data.iter_mut().zip(text) { *dst = b; }
    x.complete(s,space,&a)
}

fn wake(x: &Exchange) {
    if !unsafe { crate::os_thread_wake_v1(x.offer.current.owner.task,wait_key(x.caller),false) } {
        invariant();
    }
}

// An empty bounded receive has already had its FIFO turn. Keep its
// answer and original park, not a second outstanding storage request.
// Recheck authorization, the parked mapping, deadline and entire output
// on every console pass, including idle refreshes. A matching SEND only
// prompts the caller to retry; it cannot deliver data or set ready bits.
fn revisit(s: &mut Store, selected: Option<&Exchange>) {
    for caller in 0..s.first.workers.io.slots.len() {
        let Some(x) = s.first.workers.io.slots[caller] else { continue; };
        if !x.sleeping { continue; }
        let check = x.check(s).and_then(|_| {
            if x.n == 2 {
                // The private pair is local. Inspect the exact receive
                // direction after validation, not a proposed SEND.
                let signal = s.first.workers.io.login_signal(caller != 0)?;
                if signal.delivered() { return Err(CLOSED); }
                return Ok(signal.queued());
            }
            Ok(selected.is_some_and(|y| y.offer.op == wire::SEND &&
                y.n == x.n && y.caller != caller && y.offer.generation == x.offer.generation))
        });
        if matches!(check,Ok(false)) { continue; }
        let Some(slot) = &mut s.first.workers.io.slots[caller] else { invariant(); };
        slot.sleeping = false;
        if let Err(e) = check { slot.reply = Some(err(e)); }
        wake(&x);
    }
}

// Oldest serial first, at most one storage observation per pass. The
// registry also needs an idle refresh to release its own IPC managers
// after a task has left. No ledger guard crosses this call.
pub(super) fn poll() {
    #[cfg(os_installed_mount_trace)]
    let turn = trace::take_turn();
    let (selected,sleeping) = {
        let Some(mut g) = Guard::enter() else { return; };
        if !g.supervisor || g.store().first.workers.source.is_none() { return; }
        let s = g.store();
        let io = &mut s.first.workers.io;
        if io.selected.is_some() { invariant(); }
        let sleeping = io.slots.iter().flatten().any(|x| x.sleeping);
        let choice = io.slots.iter().flatten().filter(|x| x.reply.is_none())
            .min_by_key(|x| x.offer.serial).copied();
        if let Some(x) = choice {
            io.selected = Some(x.caller);
            #[cfg(os_installed_mount_trace)]
            if x.caller != 1 { trace::another(); }
            else if let Some(slot) = &mut io.slots[1] {
                // Freeze only on the selected ticket. pending() will read
                // this same slot and check the live generation before use.
                slot.turn.select(turn);
            }
            // Init may be the first to poll. That does not confer BIND.
            if x.n == 2 && !x.login_read() && !x.login_open() && !x.runtime() {
                let r = control(s,x);
                s.first.workers.io.reply(x,r);
            } else if x.caller == 0 && io.bound.get(x.n) == Some(&false) {
                let r = match x.check(s) { Ok(_) => err(wire::AGAIN), Err(e) => err(e) };
                s.first.workers.io.reply(x,r);
            }
        }
        (choice,sleeping)
    };
    #[cfg(all(os_installed_login_files, os_native_streams))]
    let loan = selected.filter(Exchange::login_read).map(Assignment::borrow);
    #[cfg(all(os_installed_login_files, os_native_streams))]
    let ordinary = loan.is_none();
    #[cfg(not(all(os_installed_login_files, os_native_streams)))]
    let ordinary = true;
    #[cfg(os_installed_verifier)]
    let opening = selected.filter(Exchange::login_open).map(Admission::probe);
    #[cfg(os_installed_verifier)]
    let runtime = selected.filter(Exchange::runtime).map(Admission::drive);
    let delivered = ordinary && !selected.is_some_and(|x| x.login_open() || x.runtime()) &&
        unsafe { os_boot_storage_step_v1() };
    if selected.is_none() && !sleeping { return; }
    let Some(mut g) = Guard::enter() else { invariant(); };
    if !g.supervisor { invariant(); }
    let s = g.store();
    #[cfg(all(os_installed_login_files, os_native_streams))]
    if let (Some(x),Some(loan)) = (selected,loan) {
        let reply = Assignment::finish(s,x,loan).map_or_else(err,ok);
        s.first.workers.io.reply(x,reply);
    }
    #[cfg(os_installed_verifier)]
    if let (Some(x),Some(result)) = (selected,opening) {
        let reply = Admission::finish(s,x,result).map_or_else(err,ok);
        s.first.workers.io.reply(x,reply);
    }
    #[cfg(os_installed_verifier)]
    if let (Some(x),Some(result)) = (selected,runtime) {
        let reply = Admission::complete(s,x,result).map_or_else(err,ok);
        s.first.workers.io.reply(x,reply);
    }
    if let Some(x) = &selected { complete_poll(s,*x,delivered); }
    // Include an empty receive armed by this very pass. Its first check
    // preceded the VFS return; the deadline or authority can already
    // have changed. No second storage request or implicit delivery.
    revisit(s,selected.as_ref());
}

fn complete_poll(s: &mut Store, x: Exchange, delivered: bool) {
    let w = &mut s.first.workers.io;
    let Some(now) = w.selected() else { invariant(); };
    if now.offer.serial != x.offer.serial { invariant(); }
    w.selected = None;
    if now.reply.is_none() { w.reply(x,err(DENIED)); }
    // Never let a failed VFS release serve as an authorization.
    // Role 5 READ already did the final epoch check immediately
    // before its one-shot copy, in this same guard, after VFS return.
    if now.reply.is_some_and(|r| r.status == 0) && !x.login_read() &&
       ((x.n < 2 && !delivered) || !unsafe { os_installed_storage_committed_v1(s.first.member.map_or(
           Epoch {view:0,inventory:0},|m| m.identity.epoch)) }) {
        let Some(slot) = w.slots.get_mut(x.caller).and_then(Option::as_mut) else { invariant(); };
        slot.reply = Some(err(DENIED));
    }
    if x.n < 2 && x.caller == x.n+1 {
        let reply = w.slots.get(x.caller).and_then(Option::as_ref).and_then(|a| a.reply);
        let result = match (delivered,x.offer.op,reply) {
            (true,wire::READ,Some(r)) if r.status == 0 => loan::Completion::Read(r.value),
            (true,wire::RECV,Some(r)) if x.deadline == 0 &&
                r.status == u64::from(wire::AGAIN) && r.value == 0 => loan::Completion::EmptyStop,
            _ => loan::Completion::Failed,
        };
        w.drain.finish(x.n,x.offer.serial,x.offer.generation,result);
    }
    // Only bounded, empty READY/STOP receives can stay parked.
    // No SEND can race the arm: this is the only console, under one hold.
    if x.n < 3 && x.offer.op == wire::RECV && x.deadline != 0 &&
       now.reply.is_some_and(|r| r.status == u64::from(wire::AGAIN) && r.value == 0) {
        // Login uses its own IPC pair, not the VFS broker. Only init's
        // pre-BIND poll is local for storage; a bound receive still
        // needs a successful VFS return.
        let local = x.n == 2 || (x.caller == 0 && w.bound.get(x.n) == Some(&false));
        let Some(slot) = w.slots.get_mut(x.caller).and_then(Option::as_mut) else { invariant(); };
        if !delivered && !local {
            slot.reply = Some(err(DENIED));
            wake(&x);
        } else {
            slot.sleeping = true;
        }
    } else {
        wake(&x);
    }
}

fn exchange(g: &mut Guard, n: usize, caller: usize, plan: &Plan, data: [u8;8]) -> wire::Reply {
    let binding = plan.operation == wire::READ && plan.bytes == 160;
    if plan.deadline == u64::MAX { return err(DENIED); }
    loop {
        let Some(grant) = live(g.store(),n) else { return err(DENIED); };
        let actor = if caller == 0 { grant.init } else { grant.worker };
        if actor.owner.task != g.task { return err(DENIED); }
        if plan.deadline != 0 {
            let now = unsafe { os_ticks() };
            #[cfg(os_installed_mount_trace)]
            if caller == 1 && plan.operation == wire::READ { trace::admit(binding,now,plan.deadline); }
            if now >= plan.deadline { return err(wire::TIMEOUT); }
        }
        let w = &mut g.store().first.workers.io;
        if binding {
            let Some(used) = w.attempted.get_mut(n) else { return err(DENIED); };
            if core::mem::replace(used,true) { return err(DENIED); }
        } else if caller != 0 && n < 2 && w.bound.get(n) != Some(&true) { return err(DENIED); }
        let Some(serial) = w.seq.checked_add(1) else { return err(LIMIT); };
        w.seq = serial;
        // BIND and both SEND directions are nonblocking inside the
        // provider. The caller's absolute bound still covers the offer.
        let offer = Offer {
            serial, generation: grant.worker.generation, current: actor.into(),
            role: n as u32 + 1, reserved: 0, data,
            op: if binding { BIND } else { plan.operation },
            handle: if binding { 0 } else { plan.subject },
            bytes: if binding { 0 } else { plan.bytes },
            deadline: if binding || plan.operation == wire::SEND { 0 } else { plan.deadline },
        };
        let x = Exchange { caller,n,address:plan.address,capacity:plan.bytes,
                           #[cfg(os_installed_mount_trace)]
                           turn:trace::Turn::Untracked,
                           deadline:plan.deadline,offer,reply:None,sleeping:false };
        let Some(slot) = w.slots.get_mut(caller) else { invariant(); };
        if slot.replace(x).is_some() { invariant(); }
        #[cfg(os_installed_mount_trace)]
        if caller == 1 && plan.operation == wire::READ {
            if let Some(x) = slot { x.turn = trace::queued(); }
        }
        let rc = unsafe { crate::os_thread_park_v1(wait_key(caller), u64::MAX) };
        let Some(done) = g.store().first.workers.io.slots.get_mut(caller).and_then(Option::take)
            else { invariant(); };
        if done.offer.serial != serial { invariant(); }
        #[cfg(os_installed_verifier)]
        if x.login_read() && (rc != crate::PARK_WAKE ||
            done.reply.is_none_or(|r| r.status != 0 || r.value != 184)) {
            // A copied frame is spent, but not delivered, on a lost
            // receipt. Do not leave it usable to enroll the worker.
            g.store().first.workers.io.admission = None;
        }
        #[cfg(os_installed_verifier)]
        if x.login_open() {
            let r = if rc == crate::PARK_WAKE { done.reply.unwrap_or_else(|| err(DENIED)) }
                    else { err(wire::CANCELLED) };
            return Admission::receive(g,serial,r);
        }
        if rc != crate::PARK_WAKE {
            if caller != 0 { g.store().first.workers.io.drain.retire(n); }
            return err(wire::CANCELLED);
        }
        let r = done.reply.unwrap_or_else(|| err(DENIED));
        #[cfg(os_installed_mount_trace)]
        if n == 0 && r.status == 0 {
            use trace::MountReply::{FirstRead,InitReceive,ReadySend};
            match (caller, plan.operation, plan.bytes, r.value) {
                (1, wire::READ, 184, 184)
                    if plan.subject == grant.reader && plan.deadline != 0 =>
                    trace::reply_seen(FirstRead),
                (1, wire::SEND, 8, 8)
                    if plan.subject == grant.local.send && plan.deadline == 0 &&
                        data == *b"ready-v1" =>
                    trace::reply_seen(ReadySend),
                (0, wire::RECV, 64, 8)
                    if plan.subject == grant.ready_recv && plan.deadline != 0 =>
                    trace::reply_seen(InitReceive),
                _ => (),
            }
        }
        if r.status != u64::from(wire::AGAIN) || plan.deadline == 0 ||
           !matches!(plan.operation,wire::RECV|wire::SEND) { return r; }
        // Finite caller, fresh serial, exact same deadline and actor.
    }
}

pub(in super::super) fn parent_io(g: &mut Guard, n: usize, plan: &Plan,
                                   bytes: &[u8;256]) -> wire::Reply {
    let Some(grant) = live(g.store(),n) else { return err(DENIED); };
    let mut data = [0;8];
    match plan.operation {
        wire::SEND if plan.subject == grant.stop_send && plan.bytes == 7 &&
            bytes[..7] == *b"stop-v1" => {
            if g.store().first.workers.jobs.iter().skip(n+1).any(Option::is_some) {
                return err(DENIED);
            }
            data = *b"stop-v1\0";
        }
        wire::RECV if plan.subject == grant.ready_recv && plan.bytes == 64 => (),
        _ => return err(DENIED),
    }
    exchange(g,n,0,plan,data)
}

// The gate has already checked this worker. Each TICKS completes
// only its own observation, never the other storage worker's.
pub(crate) fn sampled(g: &mut Guard) {
    let task = g.task;
    let w = &mut g.store().first.workers;
    if let Some(n) = w.jobs.iter().take(2).position(|j|
        j.is_some_and(|m| m.worker.owner.task == task)) { w.io.drain.retire(n); }
}

pub(crate) fn dispatch(g: &mut Guard, call: wire::Call, plan: Plan) -> wire::Reply {
    let Some(r) = g.bound() else { return err(DENIED); };
    let n = number(r.worker);
    let Some(grant) = live(g.store(),n) else { return err(DENIED); };
    let Some(space) = mapped(g.store(),grant) else { return err(DENIED); };
    if n < 2 && !(plan.operation == wire::RECV && plan.subject == grant.local.recv &&
                   plan.bytes == 64 && plan.deadline == 0) {
        g.store().first.workers.io.drain.retire(n);
    }
    let mut data = [0;8];
    match plan.operation {
        wire::INFO => {
            let basic = 15 | (1<<wire::WRITE) | (1<<wire::SEND) | (1<<wire::RECV);
            #[cfg(all(os_installed_login_files, os_native_streams))]
            if n == 2 && !g.store().first.workers.io.assigned && Assignment::open(g.store()) &&
               authority::starting_login(&grant,true).is_some() {
                return ok(basic | (1<<wire::READ));
            }
            #[cfg(os_installed_verifier)]
            if n == 2 && (Admission::running(g.store()).is_some() ||
                          Admission::supported(g.store(),grant,true).is_some()) {
                return ok(basic | (1<<wire::READ));
            }
            return ok(if n == 2 { basic } else { basic | (1<<wire::READ) });
        }
        #[cfg(os_installed_verifier)]
        wire::READ | wire::WRITE if n == 2 && Admission::running(g.store()).is_some() &&
            ((plan.operation == wire::READ && plan.subject == grant.local.input) ||
             (plan.operation == wire::WRITE && plan.subject == grant.local.output)) => {
            return Admission::call(g,grant,space,plan);
        }
        #[cfg(os_installed_verifier)]
        wire::WRITE if n == 2 && plan.subject == grant.local.output => {
            return Admission::request(g,grant,space,plan);
        }
        wire::WRITE if plan.subject == grant.local.error => {
            let Some(write) = g.store().first.workers.source.and_then(|s| s.write)
                else { return err(DENIED); };
            let Some(data) = read(space,plan.address,plan.bytes as usize) else { return err(wire::RANGE); };
            let request = Request { identity:grant.worker, subject:plan.subject, deadline:plan.deadline,
                op:wire::WRITE, slot:2, bytes:plan.bytes, reserved:0, data };
            let reply = unsafe { write(&request) };
            let r = wire::Reply { status:reply.status, value:reply.value };
            if !unsafe { os_native_reply_valid_v1(call,r) } { invariant(); }
            return r;
        }
        #[cfg(all(os_installed_login_files, os_native_streams))]
        wire::READ if n == 2 && plan.subject == grant.local.input && plan.bytes == 184 &&
            plan.deadline != 0 && plan.deadline != u64::MAX => {
            if g.supervisor || g.task != grant.worker.owner.task || !Assignment::open(g.store()) ||
               authority::starting_login(&grant,true).is_none() { return err(DENIED); }
            let io = &mut g.store().first.workers.io;
            if io.assigned || (io.login_end != 0 && io.login_end != plan.deadline) { return err(DENIED); }
            if unsafe { os_ticks() } >= plan.deadline { return err(wire::TIMEOUT); }
            io.login_end = plan.deadline;
        }
        wire::READ if n < 2 && plan.subject == grant.reader && plan.deadline != 0 &&
            (plan.bytes == 160 || plan.bytes == if n == 0 {184} else {120}) => (),
        wire::SEND if plan.subject == grant.local.send && plan.bytes == 8 && plan.deadline == 0 => {
            let Some(bytes) = read(space,plan.address,8) else { return err(wire::RANGE); };
            if bytes[..8] != *b"ready-v1" { return err(DENIED); }
            #[cfg(os_installed_verifier)]
            if n == 2 && Admission::supported(g.store(),grant,true).is_none() { return err(DENIED); }
            data = *b"ready-v1";
        }
        wire::RECV if plan.subject == grant.local.recv && plan.bytes == 64 => (),
        _ => return err(DENIED),
    }
    let reply = exchange(g,n,n+1,&plan,data);
    #[cfg(os_installed_mount_trace)]
    if n == 0 && plan.operation == wire::READ { trace::returned(reply.status); }
    reply
}
