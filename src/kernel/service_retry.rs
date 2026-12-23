#![no_std]

// Caller-owned arithmetic policy, deliberately not a service supervisor.
const SLOTS: usize = 3;
const VERSION: u32 = 1;
const CRITICAL: u32 = 1;
const OK: u32 = 0;
const INVALID: u32 = 1;
const STALE: u32 = 2;
const CLOCK: u32 = 3;
const ORDER: u32 = 4;
const EXHAUSTED: u32 = 5;
const ACTIVE: u32 = 1;
const WAITING: u32 = 2;
const PENDING: u32 = 3;
const QUIET: u32 = 4;
const REPORT_ONLY: u32 = 5;
const POLL: u32 = 1;
const FAILED: u32 = 2;
const HEALTHY: u32 = 3;
const COMPLETED: u32 = 4;
const CANCELLED: u32 = 5;
const ADVICE_FAILED: u32 = 6;
const NONE: u32 = 0;
const COOLDOWN: u32 = 1;
const RATE_LIMIT: u32 = 2;
const BOTH: u32 = 3;
const ADVISE: u32 = 4;
const AWAIT_RESULT: u32 = 5;
const CRITICAL_REPORT: u32 = 6;
const UNAVAILABLE: u32 = 7;

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Config { cooldown: u64, window: u64, version: u32, size: u32, limit: u32, flags: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
pub struct State {
    policy: Config, tick: u64, failed_at: u64, generation: u64, attempts: [u64; SLOTS],
    phase: u32, count: u32, last_failure: u32, reserved: u32,
}
#[repr(C)]
pub struct Event { tick: u64, generation: u64, kind: u32, failure_code: u32 }
#[repr(C)]
pub struct Outcome { next: State, remaining: u64, advice: u64, status: u32, decision: u32 }

const _: () = assert!(size_of::<Config>() == 32 && size_of::<State>() == 96 &&
                      size_of::<Event>() == 24 && size_of::<Outcome>() == 120);
const EMPTY: State = State {
    policy: Config { cooldown: 0, window: 0, version: 0, size: 0, limit: 0, flags: 0 },
    tick: 0, failed_at: 0, generation: 0, attempts: [0; SLOTS],
    phase: 0, count: 0, last_failure: 0, reserved: 0,
};

impl Config {
    fn valid(self) -> bool {
        self.version == VERSION && self.size as usize == size_of::<Self>() &&
        self.cooldown != 0 && self.window != 0 && self.limit != 0 &&
        self.limit as usize <= SLOTS && self.flags & !CRITICAL == 0
    }
}

impl State {
    fn valid(self) -> bool {
        if !self.policy.valid() || self.generation == 0 || self.reserved != 0 ||
            self.count > self.policy.limit || self.failed_at > self.tick ||
            !(ACTIVE..=REPORT_ONLY).contains(&self.phase) ||
            (self.phase != WAITING && self.failed_at != 0) ||
            (matches!(self.phase, WAITING | PENDING | REPORT_ONLY) && self.last_failure == 0) ||
            (self.phase == PENDING && self.count == 0) { return false; }
        if self.policy.flags == CRITICAL {
            if self.count != 0 || matches!(self.phase, WAITING | PENDING) { return false; }
        } else if self.phase == REPORT_ONLY {
            return false;
        }
        let mut previous = 0;
        for (i, &tick) in self.attempts.iter().enumerate() {
            if i < self.count as usize {
                if tick <= previous || tick > self.tick { return false; }
                previous = tick;
            } else if tick != 0 { return false; }
        }
        true
    }

    fn report(self, decision: u32) -> Outcome {
        Outcome { next: self, remaining: 0, advice: 0, status: OK, decision }
    }

    fn reject(self, status: u32) -> Outcome {
        Outcome { next: self, remaining: 0, advice: 0, status, decision: UNAVAILABLE }
    }

    fn wait_or_advise(mut self, old: Self) -> Outcome {
        let cool = self.policy.cooldown.saturating_sub(self.tick - self.failed_at);
        let mut kept = [0u64; SLOTS];
        let mut count = 0;
        for &when in self.attempts.iter().take(self.count as usize) {
            if self.tick - when < self.policy.window {
                let Some(slot) = kept.get_mut(count) else { return old.reject(INVALID); };
                *slot = when;
                count += 1;
            }
        }
        let rate = if count == self.policy.limit as usize {
            self.policy.window - (self.tick - kept[0])
        } else { 0 };
        let decision = match (cool != 0, rate != 0) {
            (true, true) => BOTH,
            (true, false) => COOLDOWN,
            (false, true) => RATE_LIMIT,
            (false, false) => ADVISE,
        };
        if decision != ADVISE {
            return Outcome { remaining: cool.max(rate), ..self.report(decision) };
        }
        let Some(next) = self.generation.checked_add(1) else { return old.reject(EXHAUSTED); };
        let Some(slot) = kept.get_mut(count) else { return old.reject(INVALID); };
        *slot = self.tick;
        self.attempts = kept;
        self.count = (count + 1) as u32;
        self.generation = next;
        self.failed_at = 0;
        self.phase = PENDING;
        Outcome { advice: next, ..self.report(ADVISE) }
    }
}

#[no_mangle]
pub extern "C" fn os_service_retry_begin_v1(policy: Config, generation: u64, tick: u64) -> Outcome {
    if !policy.valid() || generation == 0 { return EMPTY.reject(INVALID); }
    State { policy, generation, tick, phase: ACTIVE, ..EMPTY }.report(NONE)
}

#[no_mangle]
pub extern "C" fn os_service_retry_step_v1(old: State, event: Event) -> Outcome {
    if !old.valid() || event.generation == 0 || !(POLL..=ADVICE_FAILED).contains(&event.kind) ||
        (event.failure_code != 0) != matches!(event.kind, FAILED | ADVICE_FAILED) {
        return old.reject(INVALID);
    }
    if event.generation != old.generation { return old.reject(STALE); }
    if event.tick < old.tick { return old.reject(CLOCK); }

    let mut next = State { tick: event.tick, ..old };
    match event.kind {
        FAILED | ADVICE_FAILED if (event.kind == FAILED && old.phase == ACTIVE) ||
                                  (event.kind == ADVICE_FAILED && old.phase == PENDING) => {
            next.last_failure = event.failure_code;
            if old.policy.flags == CRITICAL {
                next.phase = REPORT_ONLY;
            } else {
                next.failed_at = event.tick;
                next.phase = WAITING;
            }
        }
        HEALTHY if old.phase == PENDING => next.phase = ACTIVE,
        COMPLETED if old.phase == ACTIVE => next.phase = QUIET,
        CANCELLED if old.phase != QUIET => {
            next.phase = QUIET;
            next.failed_at = 0;
        }
        POLL => {}
        _ => return old.reject(ORDER),
    }

    match next.phase {
        WAITING => next.wait_or_advise(old), // A newly reported failure has positive cooldown.
        PENDING => next.report(AWAIT_RESULT),
        REPORT_ONLY => next.report(CRITICAL_REPORT),
        _ => next.report(NONE),
    }
}
