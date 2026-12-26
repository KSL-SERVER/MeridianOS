// Private companion to service_plan: state and tickets only, no execution.
use core::{cell::UnsafeCell, mem::size_of};
use super::{calculate, Plan, Proposal};

#[cfg(os_service_tasks)]
#[path = "service_tasks.rs"]
mod tasks;

const SESSIONS: usize = 4;
// Public result values.
const OK: u32 = 0;
const CONTEXT: u32 = 1;
const INVALID: u32 = 2;
const STALE: u32 = 3;
const DENIED: u32 = 4;
const LIMIT: u32 = 5;
const BUSY: u32 = 6;
const EMPTY: u32 = 7;
const BAD_PLAN: u32 = 8;
const BLOCKED: u32 = 9;
// Public phase, reason and action values.
const IDLE: u32 = 0;
const STARTING: u32 = 1;
const HEALTHY: u32 = 2;
const DRAINING: u32 = 3;
const DRAINED: u32 = 4;
const STOP_BLOCKED: u32 = 5;
const NO_REASON: u32 = 0;
const CANCEL_REQUESTED: u32 = 1;
const START_FAILED: u32 = 2;
const START: u32 = 1;
const STOP: u32 = 2;

extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
}

#[repr(C)]
pub struct Token { session: u64, status: u32, reserved: u32 }
#[repr(C)]
pub struct Submission { run: u64, status: u32, plan_status: u32, service: u32, dependency: u32 }
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Receipt { run: u64, ticket: u64, id: u32, action: u32 }
const NONE: Receipt = Receipt { run: 0, ticket: 0, id: 0, action: 0 };
#[repr(C)]
pub struct Claim { status: u32, optional_gap: u32, receipt: Receipt }
#[repr(C)]
pub struct View {
    run: u64, last_healthy_run: u64,
    status: u32, phase: u32, reason: u32, count: u32, started: u32,
    start_failure_id: u32, start_failure_code: u32, stop_failure_id: u32, stop_failure_code: u32,
    reserved: u32, inflight: Receipt,
}
#[repr(C)]
pub struct History { run: u64, status: u32, reserved: u32, plan: Plan }
const _: () = assert!(size_of::<Token>() == 16 && size_of::<Submission>() == 24 &&
    size_of::<Receipt>() == 24 && size_of::<Claim>() == 32 && size_of::<View>() == 80 &&
    size_of::<History>() == 176);

#[derive(Clone, Copy)]
struct Session {
    token: u64,
    owner: u64,
    run: u64,
    issued_step: u64,
    plan: Plan,
    last_healthy_run: u64,
    last_healthy: Plan,
    phase: u32,
    reason: u32,
    started: u32,
    start_failure: (u32, u32),
    stop_failure: (u32, u32),
    inflight: Receipt,
}
const NO_PLAN: Plan = Plan::new(OK, 0, 0);
const NO_SESSION: Session = Session {
    token: 0, owner: 0, run: 0, issued_step: 0, plan: NO_PLAN, last_healthy_run: 0,
    last_healthy: NO_PLAN, phase: IDLE, reason: NO_REASON, started: 0,
    start_failure: (0, 0), stop_failure: (0, 0), inflight: NONE,
};

impl Session {
    fn for_run(&mut self, run: u64) -> Result<&mut Self, u32> {
        if run == 0 { Err(INVALID) }
        else if self.run != run { Err(STALE) }
        else { Ok(self) }
    }

    fn available(&self) -> bool {
        self.inflight == NONE && self.started == 0 && self.phase != STARTING &&
            self.phase != DRAINING && self.phase != STOP_BLOCKED
    }

    fn begin(&mut self, run: u64, plan: Plan) {
        self.run = run;
        self.issued_step = 0;
        self.plan = plan;
        self.phase = STARTING;
        self.reason = NO_REASON;
        self.start_failure = (0, 0);
        self.stop_failure = (0, 0);
        if plan.count == 0 { self.confirm_healthy(); }
    }

    fn confirm_healthy(&mut self) {
        self.last_healthy_run = self.run;
        self.last_healthy = self.plan;
        self.phase = HEALTHY;
    }

    fn settle_drain(&mut self) {
        self.phase = if self.started == 0 && self.inflight == NONE { DRAINED } else { DRAINING };
    }

    fn claim(&mut self) -> Result<Claim, u32> {
        if self.inflight != NONE { return Err(BUSY); }
        let (index, action) = match self.phase {
            STARTING if self.started < self.plan.count => (self.started, START),
            DRAINING if self.started != 0 => (self.started - 1, STOP),
            STOP_BLOCKED => return Err(BLOCKED),
            _ => return Err(EMPTY),
        };
        let step = self.plan.start.get(index as usize).ok_or(INVALID)?;
        let ticket = self.issued_step.checked_add(1).ok_or(LIMIT)?;
        let receipt = Receipt { run: self.run, ticket, id: step.id, action };
        self.issued_step = ticket;
        self.inflight = receipt;
        Ok(Claim { status: OK, optional_gap: if action == START { step.optional_gap } else { 0 },
                   receipt })
    }

    fn report(&mut self, receipt: Receipt, failure: u32) -> Result<(), u32> {
        if receipt.run == 0 || receipt.ticket == 0 { return Err(INVALID); }
        if self.inflight == NONE || self.inflight.run != receipt.run ||
            self.inflight.ticket != receipt.ticket { return Err(STALE); }
        if self.inflight != receipt { return Err(INVALID); }

        self.inflight = NONE;
        if receipt.action == START {
            if failure != 0 {
                self.reason = START_FAILED;
                self.start_failure = (receipt.id, failure);
                self.settle_drain();
            } else {
                self.started += 1;
                if self.phase == DRAINING {
                    // A late success during cancellation is part of cleanup,
                    // even when it was the last planned start.
                    self.settle_drain();
                } else if self.started == self.plan.count {
                    self.confirm_healthy();
                }
            }
        } else if failure != 0 {
            self.stop_failure = (receipt.id, failure);
            self.phase = STOP_BLOCKED;
        } else {
            self.started -= 1;
            self.settle_drain();
        }
        Ok(())
    }

    fn cancel(&mut self) -> Result<(), u32> {
        match self.phase {
            STARTING | HEALTHY => {
                self.reason = CANCEL_REQUESTED;
                self.settle_drain();
                Ok(())
            }
            DRAINING | STOP_BLOCKED => Ok(()), // Can't bypass a blocked stop.
            _ => Err(EMPTY),
        }
    }

    fn view(&self, status: u32) -> View {
        View {
            run: self.run, last_healthy_run: self.last_healthy_run, status,
            phase: self.phase, reason: self.reason, count: self.plan.count, started: self.started,
            start_failure_id: self.start_failure.0, start_failure_code: self.start_failure.1,
            stop_failure_id: self.stop_failure.0, stop_failure_code: self.stop_failure.1,
            reserved: 0, inflight: self.inflight,
        }
    }
}

struct State { issued: u64, sessions: [Session; SESSIONS] }
struct Bsp(UnsafeCell<State>);
// SAFETY: all access is guarded on the BSP. No reference leaves a guard,
// and nothing in this component invokes external callbacks or blocks.
unsafe impl Sync for Bsp {}
static BSP: Bsp = Bsp(UnsafeCell::new(State { issued: 0, sessions: [NO_SESSION; SESSIONS] }));

fn guarded<T>(owner: u64, f: impl FnOnce(&mut State) -> Result<T, u32>) -> Result<T, u32> {
    if owner == 0 { return Err(INVALID); }
    unsafe {
        if !os_preempt_disable_v1() { return Err(CONTEXT); }
        let result = f(&mut *BSP.0.get());
        os_preempt_enable_v1();
        result
    }
}

impl State {
    fn find(&mut self, owner: u64, token: u64) -> Result<&mut Session, u32> {
        Self::lookup(&mut self.sessions, owner, token)
    }

    fn lookup(sessions: &mut [Session; SESSIONS], owner: u64, token: u64) -> Result<&mut Session, u32> {
        if token == 0 { return Err(INVALID); }
        let slot = sessions.iter_mut().find(|s| s.token == token).ok_or(STALE)?;
        if slot.owner != owner { Err(DENIED) } else { Ok(slot) }
    }
}

fn status(r: Result<(), u32>) -> u32 { r.err().unwrap_or(OK) }

#[no_mangle]
pub extern "C" fn os_service_order_open_v1(owner: u64) -> Token {
    match guarded(owner, |state| {
        let token = state.issued.checked_add(1).ok_or(LIMIT)?;
        let slot = state.sessions.iter_mut().find(|s| s.token == 0).ok_or(LIMIT)?;
        *slot = Session { token, owner, ..NO_SESSION };
        state.issued = token;
        Ok(token)
    }) {
        Ok(session) => Token { session, status: OK, reserved: 0 },
        Err(status) => Token { session: 0, status, reserved: 0 },
    }
}

#[no_mangle]
pub extern "C" fn os_service_order_release_v1(owner: u64, session: u64) -> u32 {
    status(guarded(owner, |state| {
        let slot = state.find(owner, session)?;
        if !slot.available() { return Err(BUSY); }
        *slot = NO_SESSION;
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn os_service_order_submit_v1(owner: u64, session: u64, proposal: Proposal) -> Submission {
    // Pure graph validation needs no guard. Recheck owner and active state
    // under the guard before changing any slots or publishing a generation.
    let candidate = calculate(&proposal);
    guarded(owner, |state| {
        let slot = State::lookup(&mut state.sessions, owner, session)?;
        if !slot.available() { return Err(BUSY); }
        let plan = match candidate {
            Ok(plan) => plan,
            Err(why) => return Ok(Submission { run: 0, status: BAD_PLAN, plan_status: why.status,
                                               service: why.service, dependency: why.dependency }),
        };
        let run = state.issued.checked_add(1).ok_or(LIMIT)?;
        slot.begin(run, plan);
        state.issued = run;
        Ok(Submission { run, status: OK, plan_status: OK, service: 0, dependency: 0 })
    }).unwrap_or_else(|status| Submission { run: 0, status, plan_status: 0, service: 0, dependency: 0 })
}

#[no_mangle]
pub extern "C" fn os_service_order_claim_v1(owner: u64, session: u64, run: u64) -> Claim {
    guarded(owner, |state| state.find(owner, session)?.for_run(run)?.claim())
        .unwrap_or_else(|status| Claim { status, optional_gap: 0, receipt: NONE })
}

#[no_mangle]
pub extern "C" fn os_service_order_report_v1(owner: u64, session: u64,
                                             receipt: Receipt, failure: u32) -> u32 {
    status(guarded(owner, |state| state.find(owner, session)?.report(receipt, failure)))
}

#[no_mangle]
pub extern "C" fn os_service_order_cancel_v1(owner: u64, session: u64, run: u64) -> u32 {
    status(guarded(owner, |state| state.find(owner, session)?.for_run(run)?.cancel()))
}

#[no_mangle]
pub extern "C" fn os_service_order_retry_stop_v1(owner: u64, session: u64, run: u64) -> u32 {
    status(guarded(owner, |state| {
        let slot = state.find(owner, session)?.for_run(run)?;
        if slot.phase != STOP_BLOCKED { return Err(EMPTY); }
        slot.phase = DRAINING;
        Ok(())
    }))
}

#[no_mangle]
pub extern "C" fn os_service_order_view_v1(owner: u64, session: u64) -> View {
    guarded(owner, |state| Ok(state.find(owner, session)?.view(OK)))
        .unwrap_or_else(|status| NO_SESSION.view(status))
}

#[no_mangle]
pub extern "C" fn os_service_order_last_healthy_v1(owner: u64, session: u64) -> History {
    guarded(owner, |state| {
        let slot = state.find(owner, session)?;
        if slot.last_healthy_run == 0 { return Err(EMPTY); }
        Ok(History { run: slot.last_healthy_run, status: OK, reserved: 0, plan: slot.last_healthy })
    }).unwrap_or_else(|status| History { run: 0, status, reserved: 0, plan: NO_PLAN })
}
