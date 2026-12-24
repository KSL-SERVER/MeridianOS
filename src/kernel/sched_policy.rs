#![no_std]

// BSP scheduler policy. The C context owner supplies an exclusive, initialized
// slice record with interrupts masked. No context switches while Rust borrows it.
// Weight controls the length of a turn, never eligibility for the next one.
#[repr(C)]
pub struct Slice {
    priority: u32,
    remaining: u32,
    depth: u32,
}

const MAX_WEIGHT: u32 = 3;

#[no_mangle]
pub extern "C" fn os_slice_init_v1(s: &mut Slice, priority: u32) -> bool {
    if priority > MAX_WEIGHT {
        return false;
    }
    *s = Slice { priority, remaining: priority, depth: 0 };
    true
}

// A single bit per runnable slot, excluding idle. Find the next slot after
// the current one, wrapping once. The empty mask yields the sentinel 32.
#[no_mangle]
pub extern "C" fn os_sched_pick_v1(ready: u32, current: u32) -> u32 {
    let later = ready & u32::MAX.checked_shl(current.saturating_add(1)).unwrap_or(0);
    (if later == 0 { ready } else { later }).trailing_zeros()
}

// Only an initial observation of an already exited worker has precedence
// over expiry. Once registered, a join must win at departure, not when the
// waiter next runs. MAX denotes the old unbounded operation even at MAX.
const JOIN_DEPARTING: u32 = 1;
const JOIN_ALREADY_EXITED: u32 = 2;
const JOIN_WAIT: u32 = 0;
const JOIN_EXPIRE: u32 = 1;
const JOIN_CLAIM: u32 = 2;

#[no_mangle]
pub extern "C" fn os_join_step_v1(deadline: u64, now: u64, event: u32) -> u32 {
    match event {
        JOIN_ALREADY_EXITED => JOIN_CLAIM,
        _ if deadline != u64::MAX && now >= deadline => JOIN_EXPIRE,
        JOIN_DEPARTING => JOIN_CLAIM,
        _ => JOIN_WAIT,
    }
}

const TICK: u32 = 0;
const HOLD: u32 = 1;
const RELEASE: u32 = 2;
const RESTART: u32 = 3;

const INVALID: u32 = 0;
const CONTINUE: u32 = 1;
const DISPATCH: u32 = 2;
const CHECK_MUTEX: u32 = 3;

// A zero budget latches expiration inside critical sections. On the
// outermost release the caller must resolve expiry before enabling IRQs.
// A voluntary block (including atomic park) starts a fresh turn on wakeup.
#[no_mangle]
pub extern "C" fn os_slice_step_v1(s: &mut Slice, event: u32) -> u32 {
    match event {
        TICK => s.remaining = s.remaining.saturating_sub(1),
        HOLD if s.depth < u32::MAX => s.depth += 1,
        RELEASE if s.depth != 0 => s.depth -= 1,
        RESTART => s.remaining = s.priority,
        _ => return INVALID,
    }
    if s.priority != 0 && s.remaining == 0 && s.depth == 0 {
        DISPATCH
    } else {
        CONTINUE
    }
}

// The BSP keeps the base budget expired while borrowing a turn. Recheck
// live waiters on each subsequent tick and final guard release, so unlock,
// expiry or cancellation can end the extension immediately. Count guarded
// ticks too: dropping the guard cannot mint an extra turn.
#[no_mangle]
pub extern "C" fn os_slice_turn_v1(s: &mut Slice, event: u32, charged: &mut u8) -> u32 {
    match event {
        TICK => *charged = charged.saturating_add(1),
        RESTART => *charged = 0,
        _ => {}
    }
    match os_slice_step_v1(s, event) {
        DISPATCH if u32::from(*charged) < MAX_WEIGHT => CHECK_MUTEX,
        action => action,
    }
}

#[cfg(os_sched_tty_budget)]
mod poll {
    // Private BSP state. Slot 0 is the cooperative console. The cursor is
    // a position in the ring, not a reference to a thread or its lifetime.
    #[repr(C)]
    pub struct Turn {
        start: u64,
        budget: u32,
        resume: u32,
    }

    #[no_mangle]
    pub extern "C" fn os_poll_arm_v1(turn: &mut Turn, samples: u64, worked: bool) {
        // A new poll must not overwrite the suspended worker cursor.
        turn.start = samples;
        // Idle polls still need to discover serial input. A complete 1-3
        // tick CPU turn may overshoot either threshold by two samples;
        // held guards and cooperative work have no such time bound.
        turn.budget = if worked { 8 } else { 10 };
    }

    #[no_mangle]
    pub extern "C" fn os_poll_choose_v1(
        turn: &mut Turn, samples: u64, old: u32, next: u32, eligible: bool,
    ) -> u32 {
        // The C picker already used the saved position on console departure.
        // Insert only *before* a later worker, never on an ordinary wrap.
        turn.resume = 0;
        let due = turn.budget != 0 && samples.saturating_sub(turn.start) >= u64::from(turn.budget);
        let choice = if eligible && next > old && due {
            turn.resume = old;
            0
        } else {
            next
        };
        if choice == 0 {
            turn.budget = 0; // Natural visits also consume the single ticket.
        }
        choice
    }
}
