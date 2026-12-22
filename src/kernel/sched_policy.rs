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

#[no_mangle]
pub extern "C" fn os_slice_init_v1(s: &mut Slice, priority: u32) -> bool {
    if priority > 3 {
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

const TICK: u32 = 0;
const HOLD: u32 = 1;
const RELEASE: u32 = 2;
const RESTART: u32 = 3;

const INVALID: u32 = 0;
const CONTINUE: u32 = 1;
const DISPATCH: u32 = 2;

// A zero budget latches expiration inside critical sections. On the
// outermost release the caller must dispatch *before* enabling interrupts.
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
