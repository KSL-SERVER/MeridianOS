// Optional MHO1: one authenticated installed shell, one pending request,
// one linear writer. The media provider is separate, see installed_output.h.
// The non-recursive BSP process guard protects every ledger transition.
use super::{invariant, os_installed_init_source_open_v1, process_native, Binding, Claim,
    Guard, Member, Owner, Space, Subject, LIMIT, NONE, OK};
use crate::{native_values::{wire, Plan}, user_copy};
use core::{mem::{offset_of, size_of}, ptr};

const REQUEST: usize = 56;
const ANSWER: usize = 24;
const MAGIC: [u8; 4] = *b"MHO1";
const DELEGATE: u32 = 1;
const WRITE: u32 = 2;
const COLLECTED: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Job {
    binding: Binding, writer: u64, child: Subject, output: u64,
    mode: u32, length: u32, name: [u8; 32],
}
impl Job {
    fn same(&self, b: &Self) -> bool {
        self.writer == b.writer && self.child == b.child && self.output == b.output &&
        self.mode == b.mode && self.length == b.length &&
        self.name.iter().zip(&b.name).all(|(x,y)| x == y) && self.binding.same(&b.binding)
    }
}

type Step = unsafe extern "C" fn(*const Job) -> bool;
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Source {
    version: u32, size: u32,
    offer: Option<unsafe extern "C" fn(*const Claim) -> bool>,
    stage: Option<Step>,
    advance: Option<unsafe extern "C" fn(*const Job, u32, *const u8, u32) -> bool>,
    finish: Option<Step>,
    abort: Option<unsafe extern "C" fn(*const Job)>,
}
// Also checked by the independently compiled HOME callback provider.
// The provider flattens Claim.grant into fields beginning at session.
const _: () = assert!(size_of::<Claim>() == 344 && offset_of!(Claim, grant) == 280 &&
    size_of::<Binding>() == 384 && offset_of!(Binding, pty) == 376 &&
    size_of::<Job>() == 472 && offset_of!(Job, writer) == 384 && offset_of!(Job, child) == 392 &&
    offset_of!(Job, output) == 424 && offset_of!(Job, mode) == 432 &&
    offset_of!(Job, length) == 436 && offset_of!(Job, name) == 440 &&
    size_of::<Source>() == 48 && offset_of!(Source, offer) == 8 && offset_of!(Source, stage) == 16 &&
    offset_of!(Source, advance) == 24 && offset_of!(Source, finish) == 32 && offset_of!(Source, abort) == 40 &&
    wire::IPC_BYTES == 64 && wire::IO_BYTES as usize == user_copy::COPY_BYTES);
extern "C" {
    fn os_user_copy_from_v1(space: Space, address: u64, bytes: usize) -> user_copy::Read;
    fn os_user_space_shell_reply_v1(space: Space, task: u64, session: u64, pty: u64,
        address: u64, reply: *const [u8; ANSWER]) -> bool;
}

#[derive(Clone, Copy, PartialEq)]
enum Phase { Idle, Opening, Ready, Builtin, Child, Detached, Collected, Closing, Failed }

pub(in crate::native_sessions) struct State {
    source: Option<Source>, send: u64, recv: u64, sequence: u64,
    reply: Option<[u8; ANSWER]>, job: Option<Job>, phase: Phase, accepted: u32,
}
impl State {
    pub(super) const EMPTY: Self = Self { source: None, send: 0, recv: 0, sequence: 0,
        reply: None, job: None, phase: Phase::Idle, accepted: 0 };

    pub(super) fn bind(&mut self, h: wire::Handles) {
        self.send = h.send;
        self.recv = h.recv;
    }

    fn fail(&mut self) {
        if let Some(j) = self.job.as_ref() {
            // Unlocked calls own their stream until they return. A failed
            // stream retains an inert record for the shell's ABANDON.
            if !matches!(self.phase, Phase::Opening | Phase::Closing | Phase::Failed) {
                let Some(abort) = self.source.and_then(|p| p.abort) else { invariant(); };
                unsafe { abort(j); }
            }
            self.phase = Phase::Failed;
        }
    }
    fn discard(&mut self) {
        self.fail();
        self.job = None;
        self.accepted = 0;
        self.phase = Phase::Idle;
    }
    pub(super) fn revoke(&mut self) {
        self.discard();
        *self = Self { source: self.source, ..Self::EMPTY };
    }

    fn advance(&mut self, op: u32, data: &[u8]) -> bool {
        let Some(j) = self.job.as_ref() else { return false; };
        let Some(step) = self.source.and_then(|p| p.advance) else { invariant(); };
        let bytes = if data.is_empty() { ptr::null() } else { data.as_ptr() };
        if !unsafe { step(j, op, bytes, data.len() as u32) } {
            self.fail();
            return false;
        }
        true
    }

    fn receipt(&mut self, sequence: u64, status: u32, writer: u64) {
        let mut b = [0; ANSWER];
        for (dst, src) in b.iter_mut().zip(MAGIC.into_iter().chain(status.to_le_bytes())
            .chain(writer.to_le_bytes()).chain(sequence.to_le_bytes())) { *dst = src; }
        self.sequence = sequence;
        self.reply = Some(b);
    }
}

fn state(g: &mut Guard) -> &mut State { &mut g.store().sessions.installed.output }

/// # Safety
/// Only an independent, trusted, permanent provider following installed_output.h.
#[no_mangle]
pub unsafe extern "C" fn os_process_home_source_v1(source: Source) -> bool {
    if source.version != 1 || source.size as usize != size_of::<Source>() ||
        source.offer.is_none() || source.stage.is_none() || source.advance.is_none() ||
        source.finish.is_none() || source.abort.is_none() ||
        !os_installed_init_source_open_v1() { return false; }
    let Some(mut g) = Guard::enter() else { return false; };
    if !g.supervisor || g.store().issued != 0 || state(&mut g).source.is_some() { return false; }
    state(&mut g).source = Some(source);
    true
}

pub(super) fn pair(g: &mut Guard, claim: &Claim, mut h: wire::Handles) -> Result<wire::Handles,u32> {
    if (claim.grant.uid, claim.grant.gid) == (1000,1000) &&
        state(g).source.and_then(|p| p.offer).is_some_and(|offer| unsafe { offer(claim) }) {
        h.send = g.store().handles.issue().map_err(|_| LIMIT)?;
        h.recv = g.store().handles.issue().map_err(|_| LIMIT)?;
    }
    Ok(h)
}

pub(crate) fn operations(g: &mut Guard) -> u64 {
    let s = state(g);
    let mut mask = 0;
    if s.send != 0 { mask |= 1 << wire::SEND; }
    if s.recv != 0 { mask |= 1 << wire::RECV; }
    if mask != 0 { mask |= 1 << wire::CLOSE; }
    mask
}

fn subject(o: Owner) -> Subject {
    Subject { pid: o.pid, task: o.task, space: o.space, principal: o.principal }
}

fn current(g: &mut Guard, j: &Job) -> bool {
    let Some(m) = super::super::current(g).map(|v| v.member) else { return false; };
    if m.own != m.leader || subject(m.own) != j.binding.leader ||
        !g.store().sessions.installed.live.as_ref().is_some_and(|b| b.same(&j.binding)) { return false; }
    let s = state(g);
    s.send != 0 && s.recv != 0 && matches!(s.phase, Phase::Opening | Phase::Closing) &&
        s.job.as_ref().is_some_and(|held| held.same(j))
}

/// # Safety
/// The pointer is a stable kernel copy supplied to stage or finish.
/// Never available from a user address or a different kernel task.
#[no_mangle]
pub unsafe extern "C" fn os_process_home_current_v1(job: *const Job) -> bool {
    let Some(job) = job.as_ref() else { return false; };
    Guard::enter().is_some_and(|mut g| current(&mut g, job))
}

// Handover contains only copied values. Do not park with a borrowed
// process record, staging map, command buffer, PTY or output reference.
#[inline(never)]
fn transfer(mut g: Guard, opening: bool, sequence: u64) -> Result<u64,u32> {
    let Some(j) = state(&mut g).job else { invariant(); };
    let Some(p) = state(&mut g).source else { return Err(wire::UNAVAILABLE); };
    let Some(step) = (if opening { p.stage } else { p.finish }) else { invariant(); };
    drop(g);
    let success = unsafe { step(&j) };
    let Some(mut g) = Guard::enter() else { invariant(); };
    if !current(&mut g, &j) {
        if opening && success {
            let Some(abort) = p.abort else { invariant(); };
            unsafe { abort(&j); }
        }
        return Err(wire::DENIED);
    }
    let s = state(&mut g);
    if opening && success {
        s.phase = Phase::Ready;
        s.receipt(sequence, wire::OK, j.writer);
    } else {
        s.job = None;
        s.accepted = 0;
        s.phase = Phase::Idle;
        let status = if success { wire::OK } else if opening { wire::DENIED } else { wire::IO };
        s.receipt(sequence, status, 0);
    }
    Ok(REQUEST as u64)
}

enum Action { Reply(u64), Transfer(bool, u64) }

fn open(g: &mut Guard, m: Member, mode: u8, name: &[u8], sequence: u64) -> Result<Action,u32> {
    if !(1..=31).contains(&name.len()) || !name[0].is_ascii_alphanumeric() ||
        !name.iter().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')) {
        return Err(wire::INVALID);
    }
    if state(g).phase != Phase::Idle ||
        g.store().slots.iter().any(|r| r.command && r.parent == m.own.pid) {
        return Err(wire::DENIED);
    }
    let binding = g.store().sessions.installed.live.ok_or(wire::DENIED)?;
    let Ok(writer) = g.store().handles.issue() else {
        state(g).receipt(sequence, wire::LIMIT, 0);
        return Ok(Action::Reply(REQUEST as u64));
    };
    let mut j = Job { binding, writer, child: NONE, output: 0,
        mode: mode.into(), length: name.len() as u32, name: [0;32] };
    for (dst, src) in j.name.iter_mut().zip(name) { *dst = *src; }
    let s = state(g);
    s.phase = Phase::Opening;
    s.job = Some(j);
    Ok(Action::Transfer(true, sequence))
}

fn settle(g: &mut Guard, writer: u64, commit: bool, sequence: u64) -> Result<Action,u32> {
    let s = state(g);
    if !s.job.as_ref().is_some_and(|j| j.writer == writer) { return Err(wire::HANDLE); }
    if !commit || s.accepted == 0 || !matches!(s.phase, Phase::Builtin | Phase::Collected) {
        s.discard();
        s.receipt(sequence, if commit { wire::DENIED } else { wire::OK }, 0);
        return Ok(Action::Reply(REQUEST as u64));
    }
    s.phase = Phase::Closing; // no live writer or delegated reference
    Ok(Action::Transfer(false, sequence))
}

fn control(g: &mut Guard, m: Member, space: Space, plan: &Plan) -> Result<Action,u32> {
    let s = state(g);
    if plan.operation == wire::RECV {
        if plan.subject != s.recv { return Err(wire::HANDLE); }
        if plan.deadline != 0 || plan.bytes != wire::IPC_BYTES { return Err(wire::INVALID); }
        let Some(reply) = s.reply.as_ref() else { return Err(wire::AGAIN); };
        if !unsafe { os_user_space_shell_reply_v1(space, m.own.task, m.streams.session,
            m.streams.generation, plan.address, reply) } { return Err(wire::RANGE); }
        s.reply = None;
        return Ok(Action::Reply(ANSWER as u64));
    }
    if plan.subject != s.send { return Err(wire::HANDLE); }
    if s.recv == 0 { return Err(wire::CLOSED); }
    if s.reply.is_some() { return Err(wire::LIMIT); }
    if plan.bytes as usize != REQUEST || plan.deadline != u64::MAX { return Err(wire::INVALID); }
    let r = unsafe { os_user_copy_from_v1(space, plan.address, REQUEST) };
    if r.status != OK || r.bytes as usize != REQUEST { return Err(wire::RANGE); }
    let b = &r.buffer.data;
    let mut a = [0; 8];
    for (dst, src) in a.iter_mut().zip(b.iter().skip(8)) { *dst = *src; }
    let writer = u64::from_le_bytes(a);
    for (dst, src) in a.iter_mut().zip(b.iter().skip(16)) { *dst = *src; }
    let seq = u64::from_le_bytes(a);
    let n = b[5] as usize;
    if b.iter().zip(MAGIC).any(|(x,y)| *x != y) || b[6] | b[7] != 0 || n > 31 ||
        b.iter().take(REQUEST).skip(24+n).any(|x| *x != 0) ||
        s.sequence.checked_add(1) != Some(seq) { return Err(wire::INVALID); }
    match b[4] {
        1 | 2 if writer == 0 => open(g, m, b[4], b.get(24..24+n).ok_or(wire::INVALID)?, seq),
        3 | 4 if writer != 0 && n == 0 => settle(g, writer, b[4] == 4, seq),
        _ => Err(wire::INVALID),
    }
}

// The child never has a user-selectable file endpoint. Even after
// abandon, its mapping remains a non-PTY mapping until destroyed.
fn stream(g: &mut Guard, m: Member, space: Space, plan: &Plan) -> Result<u64,u32> {
    let child = m.own != m.leader;
    let s = state(g);
    if !child && plan.operation == wire::CLOSE && (plan.subject == s.send || plan.subject == s.recv) {
        if plan.subject == s.send { s.send = 0; } else { s.recv = 0; }
        s.discard();
        s.reply = None;
        return Ok(0);
    }
    let j = s.job.as_ref().ok_or(wire::HANDLE)?;
    if s.reply.is_some() { return Err(wire::DENIED); }
    if child {
        if j.child != subject(m.own) || j.output != plan.subject ||
            m.streams.local[1] != j.output || s.phase != Phase::Child { return Err(wire::HANDLE); }
    } else if j.binding.leader != subject(m.own) || j.writer != plan.subject {
        return Err(wire::HANDLE);
    }
    if plan.operation == wire::CLOSE {
        if child {
            let Some(member) = g.store().sessions.slots.iter_mut().find(|x| x.own == m.own)
                else { invariant(); };
            member.streams.local[1] = 0;
        } else { s.discard(); }
        return Ok(0);
    }
    if !child && !matches!(s.phase, Phase::Ready | Phase::Builtin) { return Err(wire::DENIED); }
    let n = plan.bytes as usize;
    let r = unsafe { os_user_copy_from_v1(space, plan.address, n) };
    if r.status != OK || r.bytes != plan.bytes || !(1..=user_copy::COPY_BYTES).contains(&n) {
        s.fail();
        return Err(wire::RANGE);
    }
    // The provider independently enforces any additional append prefix.
    if s.accepted > 4096 - plan.bytes {
        s.fail();
        return Err(wire::LIMIT);
    }
    if !s.advance(WRITE, r.buffer.data.get(..n).ok_or(wire::INVALID)?) { return Err(wire::IO); }
    s.accepted += plan.bytes;
    if !child { s.phase = Phase::Builtin; }
    Ok(n as u64)
}

pub(crate) fn owns(g: &mut Guard, shell: bool, plan: &Plan) -> bool {
    let s = state(g);
    match plan.operation {
        wire::SEND | wire::RECV => shell && (s.send != 0 || s.recv != 0),
        wire::WRITE | wire::CLOSE => {
            if shell && (plan.subject == s.send || plan.subject == s.recv) { return true; }
            s.job.as_ref().is_some_and(|j| plan.subject == if shell { j.writer } else { j.output })
        }
        _ => false,
    }
}

// Return the parsed action before entering the provider. Never retain
// a user-copy buffer or stack copy of the member during volume I/O.
#[inline(never)]
fn prepare(g: &mut Guard, plan: &Plan) -> Result<Action,u32> {
    let Some(m) = super::super::current(g).map(|v| v.member) else { return Err(wire::DENIED); };
    let Some(i) = g.store().slots.iter().position(|r| Owner::of(r) == m.own)
        else { return Err(wire::DENIED); };
    let space = process_native::sealed(i, m.own.space);
    if matches!(plan.operation, wire::SEND | wire::RECV) {
        if m.own != m.leader { return Err(wire::DENIED); }
        control(g, m, space, plan)
    } else { stream(g, m, space, plan).map(Action::Reply) }
}

pub(crate) fn dispatch(mut g: Guard, plan: &Plan) -> wire::Reply {
    let result = match prepare(&mut g, plan) {
        Ok(Action::Reply(value)) => Ok(value),
        Ok(Action::Transfer(opening, sequence)) => transfer(g, opening, sequence),
        Err(e) => Err(e),
    };
    match result {
        Ok(value) => wire::Reply { status: 0, value },
        Err(e) => wire::Reply { status: e.into(), value: 0 },
    }
}

// The exact inherited writer, not an arbitrary redirected PTY, must
// match the shell's sole pending job before command staging can start.
pub(super) fn target(g: &mut Guard, m: Member, local: u64) -> Result<bool,u32> {
    let s = state(g);
    if s.reply.is_some() { return Err(wire::DENIED); }
    if let Some(j) = &s.job {
        if s.phase == Phase::Ready && j.binding.leader == subject(m.own) &&
            local == j.writer { return Ok(true); }
    } else if local == m.streams.local[1] && local != 0 { return Ok(false); }
    Err(wire::DENIED)
}

pub(super) fn delegate(g: &mut Guard, m: Member, child: Subject, local: u64) -> bool {
    let s = state(g);
    let Some(j) = &mut s.job else { return false; };
    if s.phase != Phase::Ready || local == 0 || j.binding.leader != subject(m.own) { return false; }
    j.child = child;
    j.output = local;
    if !s.advance(DELEGATE, &[]) { return false; }
    s.phase = Phase::Child;
    true
}

pub(super) fn cancelled(g: &mut Guard) { state(g).fail(); }

pub(in crate::native_sessions) fn detached(s: &mut State, m: Member, reason: u32, value: u32) {
    if s.phase == Phase::Child && s.job.as_ref().is_some_and(|j| j.child == subject(m.own)) {
        if reason == 0x101 && value == 0 { s.phase = Phase::Detached; } else { s.fail(); }
    }
}

pub(super) fn collected(g: &mut Guard, m: Member, pid: u64, result: u64) {
    let s = state(g);
    if !s.job.as_ref().is_some_and(|j| j.binding.leader == subject(m.own) && j.child.pid == pid) {
        return;
    }
    if s.phase != Phase::Detached || result != (u64::from(wire::EXITED) << 32) { s.fail(); }
    else if s.advance(COLLECTED, &[]) { s.phase = Phase::Collected; }
}
