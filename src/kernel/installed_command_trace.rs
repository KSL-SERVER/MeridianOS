// One-shot observation in a protected boot experiment. No process lookup
// API, grants, message bytes, time source or changes to the scheduling path.
use super::{state, wire, Guard, Member, Owner, Writer};

#[derive(Clone, Copy, PartialEq)]
enum Phase { New, Info, Output, Sent, Closed, Reaped, Waited, Received, Drained, Prompt }

#[derive(Clone, Copy)]
struct Trial { writer: Writer, spawned: bool, observed: bool, phase: Phase }

pub(super) struct Observation { armed: bool, trial: Option<Trial> }

impl Observation {
    pub(super) const NEW: Self = Self { armed: true, trial: None };

    // A second delegation or a new session never reuses the first proof.
    pub(super) fn retired(&self) -> Self { Self { armed: self.armed, trial: None } }
    pub(super) fn published(&mut self, writer: Writer) {
        self.trial = self.armed.then_some(Trial {
            writer, spawned: false, observed: false, phase: Phase::New,
        });
        self.armed = false;
    }
}

// Keep only scalar metadata until the next authenticated turn. Never save
// user pointers or the submitted buffers, even for malformed requests.
pub(crate) struct Completed { op: u32, local: u64, size: u64, reply: wire::Reply }
impl Completed {
    pub(crate) fn new(call: wire::Call, reply: wire::Reply) -> Self {
        let op = call.selector as u32;
        let local = match op {
            wire::WAIT | wire::CLOSE | wire::WRITE | wire::SEND | wire::RECV => call.a,
            _ => 0,
        };
        let size = match op {
            wire::WRITE => call.c,
            wire::SEND | wire::RECV if call.d == 0 => call.c,
            _ => 0,
        };
        Self { op, local, size, reply }
    }
}

// Called under the normal pre-turn guard, not during user execution.
// Taking the trial first makes every unexpected result terminal, including
// CANCELLED/RETRY followed by a later, otherwise successful WAIT.
pub(crate) fn returned(g: &mut Guard, done: Completed) {
    use Phase::*;
    let Some(mut t) = state(g).trace.trial.take() else { return; };
    let Some(owner) = g.bound().map(|r| Owner::of(r)) else { return; };
    let Some(m) = g.store().sessions.slots.iter().find(|m| m.own == owner).copied() else { return; };
    let s = state(g);
    if !s.belongs(m) || s.locals.inbox == 0 || s.locals.delegate == 0 { return; }
    let Completed { op, local, size, reply: wire::Reply { status, value } } = done;
    let queued = s.pipe.as_ref().is_some_and(|p| p.pending == 1);
    let sender = t.writer.child;
    if owner == sender {
        t.phase = match (t.phase, op, status, value) {
            (New, wire::INFO, 0, _) => Info,
            (Info, wire::PID, 0, id) if id == sender.pid => Output,
            (Output, wire::WRITE, 0, n) if local == m.streams.local[1] && n > 0 && n <= size => Output,
            (Output, wire::SEND, 0, 8) if local == t.writer.local && size == 8 && queued &&
                s.writer.is_some_and(|w| w.child == owner && w.local == local) => Sent,
            (Sent, wire::CLOSE, 0, 0) if local == t.writer.local && queued && s.writer.is_none() => Closed,
            _ => return,
        };
    } else if owner == s.parent {
        t.phase = match (t.phase, op, status, value) {
            // The child can run before the parent resumes from SPAWN.
            (_, wire::SPAWN, 0, id) if !t.spawned && id == sender.pid => {
                t.spawned = true;
                t.phase
            }
            (Reaped, wire::WAIT, 0, exit) if local == sender.pid &&
                exit == u64::from(wire::EXITED) << 32 && queued => Waited,
            (Waited, wire::RECV, 0, 8) if local == s.locals.inbox &&
                size == u64::from(wire::IPC_BYTES) && s.pipe.is_none() => Received,
            (Received, wire::RECV, closed, 0) if closed == u64::from(wire::CLOSED) &&
                local == s.locals.inbox && size == u64::from(wire::IPC_BYTES) && s.pipe.is_none() => Drained,
            // The pinned interactive shell reports a protocol failure
            // before its next seven-byte prompt. Reject short writes too.
            (Drained, wire::WRITE, 0, 7) if local == m.streams.local[2] && size == 7 => Prompt,
            _ => return,
        };
    } else { return; }
    s.trace.trial = Some(t);
}

pub(in crate::native_sessions) fn collected(g: &mut Guard, m: Member, pid: u64, observed: Option<bool>) {
    let s = state(g);
    let Some(mut t) = s.trace.trial.take() else { return; };
    let Some(observed) = observed else { return; };
    if s.belongs(m) && s.parent == m.own && t.spawned &&
        t.writer.child.pid == pid && t.phase == Phase::Closed {
        t.phase = Phase::Reaped;
        t.observed = observed;
        s.trace.trial = Some(t);
    }
}

pub(crate) struct Report(bool);
impl Report {
    pub(crate) fn log(self) {
        extern "C" { fn os_log(text: *const core::ffi::c_char); }
        let line = if self.0 {
            c"INSTALLED QA: command preempt-resume wait-exit ipc-drain\n"
        } else {
            c"INSTALLED QA: command preemption or blocked WAIT unverified\n"
        };
        unsafe { os_log(line.as_ptr()); }
    }
}

// Only the permanent supervisor, immediately after pty::poll has renewed
// each registered leader, its mapping, session and PTY under this guard.
// Revocation and hangup already discarded the trial in the same pass.
pub(crate) fn after_refresh(g: &mut Guard) -> Option<Report> {
    if !g.supervisor { return None; }
    let s = state(g);
    let trial = s.trace.trial?;
    if trial.phase != Phase::Prompt { return None; }
    s.trace.trial = None;
    let (id, generation, parent) = (s.session, s.pty, s.parent);
    if s.writer.is_some() || s.pipe.is_some() || id == 0 || generation == 0 { return None; }
    let store = g.store();
    if store.slots.iter().any(|r| r.command) ||
        !store.sessions.slots.iter().any(|m| m.own == parent && m.own == m.leader &&
            m.streams.session == id && m.streams.generation == generation) { return None; }
    let t = store.sessions.terminal(id)?;
    (t.generation == generation && !t.master.is_null() && !t.slave.is_null())
        .then_some(Report(trial.observed))
}
