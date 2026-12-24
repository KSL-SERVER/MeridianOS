#![no_std]

// Single-BSP synchronization policy. All queue/object mutations occur with
// the versioned scheduler guard held. No Rust reference to a shared object
// survives a call that can park this thread and let another one mutate it.
use core::ptr::{addr_of, addr_of_mut, write};

const CAPACITY: usize = 8;
const HELD: usize = 8;
const WAKE: u32 = 1;
const TIMEOUT: u32 = 2;
const CANCEL: u32 = 3;

extern "C" {
    fn os_thread_current_v1() -> u64;
    fn os_thread_mutex_slots_v1(id: u64, handoff: *const Queue, capacity: usize) -> *mut [usize; HELD];
    fn os_thread_mutex_fault_v1() -> !;
    fn os_thread_mutex_edge_v1(key: *mut usize, deadline: *mut u64) -> u64;
    fn os_clock_counter_v1() -> u64;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_thread_can_park_v1() -> bool;
    fn os_thread_sync_park_v1(queue: *const Queue, deadline: u64, mutex_wait: bool) -> u32;
    fn os_thread_wake_v1(id: u64, queue: *const Queue, cancel: bool) -> bool;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Queue {
    ids: [u64; CAPACITY],
    count: u32,
    reserved: u8,
    relocks: u8,
}

impl Queue {
    const EMPTY: Self = Self { ids: [0; CAPACITY], count: 0, reserved: 0, relocks: 0 };

    fn room(&self) -> bool {
        self.count as usize + (self.reserved as usize) < CAPACITY
    }

    unsafe fn remove(q: *mut Self, i: usize) {
        // Caller has checked that i is a currently occupied slot.
        let mut queue = q.read();
        let count = queue.count as usize;
        if i >= count || count > CAPACITY {
            return;
        }
        // SAFETY: guard held; i < count <= CAPACITY, ranges can overlap.
        let slots = queue.ids.as_mut_ptr();
        core::ptr::copy(slots.add(i + 1), slots.add(i), count - i - 1);
        slots.add(count - 1).write(0);
        // Compact the non-cancellable relock bitmap with the corresponding IDs.
        let lower = (1u8 << i) - 1;
        queue.relocks = (queue.relocks & lower) | ((queue.relocks >> 1) & !lower);
        queue.count -= 1;
        q.write(queue);
    }

    unsafe fn remove_id(q: *mut Self, id: u64) {
        let queue = q.read();
        if let Some(i) = queue.ids.iter().take(queue.count as usize).position(|&v| v == id) {
            Self::remove(q, i);
        }
    }

    unsafe fn enqueue(q: *mut Self, id: u64, relock: bool) -> bool {
        let mut queue = q.read();
        let i = queue.count as usize;
        if i >= CAPACITY || !queue.room() {
            return false;
        }
        queue.ids[i] = id;
        if relock {
            queue.relocks |= 1 << i;
        }
        queue.count += 1;
        q.write(queue);
        true
    }

    unsafe fn park(q: *mut Self, id: u64, deadline: u64, mutex_wait: bool) -> SyncResult {
        let result = os_thread_sync_park_v1(q, deadline, mutex_wait);
        // A signaler can remove the ID while this thread is asleep. Timeouts
        // must not consume a permit, even before the expired thread runs.
        Self::remove_id(q, id);
        match result {
            WAKE => SyncResult::Ok,
            TIMEOUT => SyncResult::Timeout,
            CANCEL => SyncResult::Cancelled,
            _ => SyncResult::Invalid,
        }
    }

    unsafe fn wait(q: *mut Self, deadline: u64, mutex_wait: bool) -> SyncResult {
        let id = os_thread_current_v1();
        if id == 0 {
            SyncResult::Invalid
        } else if !Self::enqueue(q, id, false) {
            SyncResult::Full
        } else {
            Self::park(q, id, deadline, mutex_wait)
        }
    }

    unsafe fn grant(q: *mut Self) -> u64 {
        Self::grant_with(q, |id| os_thread_wake_v1(id, q, false))
    }

    unsafe fn grant_with(q: *mut Self, mut wake: impl FnMut(u64) -> bool) -> u64 {
        loop {
            let queue = q.read();
            if queue.count == 0 || queue.count as usize > CAPACITY {
                return 0;
            }
            let id = queue.ids[0];
            Self::remove(q, 0);
            if wake(id) {
                return id;
            }
        }
    }

    unsafe fn cancel(q: *mut Self, id: u64) -> bool {
        if id == 0 || !os_preempt_disable_v1() {
            return false;
        }
        let queue = q.read();
        let mut cancelled = false;
        if queue.count as usize <= CAPACITY {
            if let Some(i) = queue.ids.iter().take(queue.count as usize).position(|&v| v == id) {
                if queue.relocks & (1 << i) == 0 {
                    cancelled = os_thread_wake_v1(id, q, true);
                    Self::remove(q, i);
                }
            }
        }
        os_preempt_enable_v1();
        cancelled
    }
}

#[repr(C)]
pub struct Semaphore {
    queue: Queue,
    value: u32,
    limit: u32,
}
#[repr(C)]
pub struct Mutex {
    queue: Queue, // First in repr(C): parked queue and held ledger use the same key.
    owner: u64,
    initialized: bool,
}
#[repr(C)]
pub struct Condition {
    queue: Queue,
    mutex: *mut Mutex,
}
#[repr(C)]
pub enum SyncResult {
    Ok,
    Timeout,
    Cancelled,
    Full,
    Invalid,
}

const _: () = assert!(CAPACITY == u8::BITS as usize);
const _: () = assert!(core::mem::size_of::<Queue>() == 72);
const _: () = assert!(core::mem::size_of::<Semaphore>() == 80);
const _: () = assert!(core::mem::size_of::<Mutex>() == 88);
// The scheduler matches the parked queue identity to the held lock key.
const _: () = assert!(core::mem::offset_of!(Mutex, queue) == 0);
const _: () = assert!(core::mem::size_of::<Condition>() == 80);

// This checks representation only; trusted callers supply live storage.
fn valid<T>(p: *mut T) -> bool {
    !p.is_null() && p.is_aligned()
}

#[no_mangle]
pub unsafe extern "C" fn os_semaphore_init_v1(s: *mut Semaphore, limit: u32, initial: u32) -> bool {
    if !valid(s) || limit == 0 || initial > limit {
        return false;
    }
    write(s, Semaphore { queue: Queue::EMPTY, value: initial, limit });
    true
}

#[no_mangle]
pub unsafe extern "C" fn os_semaphore_take_v1(s: *mut Semaphore, deadline: u64) -> SyncResult {
    if !valid(s) || addr_of!((*s).limit).read() == 0 || !os_preempt_disable_v1() {
        return SyncResult::Invalid;
    }
    let value = addr_of_mut!((*s).value);
    let previous = value.read();
    let result = if previous != 0 {
        value.write(previous - 1);
        SyncResult::Ok
    } else {
        Queue::wait(addr_of_mut!((*s).queue), deadline, false)
    };
    os_preempt_enable_v1();
    result
}

#[no_mangle]
pub unsafe extern "C" fn os_semaphore_give_v1(s: *mut Semaphore) -> bool {
    if !valid(s) || addr_of!((*s).limit).read() == 0 || !os_preempt_disable_v1() {
        return false;
    }
    let mut given = true;
    if Queue::grant(addr_of_mut!((*s).queue)) == 0 {
        let value = addr_of_mut!((*s).value);
        let current = value.read();
        if current >= addr_of!((*s).limit).read() {
            given = false;
        } else {
            value.write(current + 1);
        }
    }
    os_preempt_enable_v1();
    given
}

#[no_mangle]
pub unsafe extern "C" fn os_semaphore_cancel_v1(s: *mut Semaphore, waiter: u64) -> bool {
    valid(s) && addr_of!((*s).limit).read() != 0 && Queue::cancel(addr_of_mut!((*s).queue), waiter)
}

// One ledger per thread, zero for vacant. Use addresses as identity only.
// All ownership changes, including condition release and reacquisition,
// happen under the same guard as the owner field and any FIFO wake.
unsafe fn set_owner(m: *mut Mutex, next: u64) {
    let owner = addr_of_mut!((*m).owner);
    let old = owner.read();
    let key = m.addr();
    if old != 0 {
        let slots = &mut *os_thread_mutex_slots_v1(old, core::ptr::null(), HELD);
        let Some(slot) = slots.iter_mut().find(|p| **p == key) else {
            os_thread_mutex_fault_v1();
        };
        *slot = 0;
    }
    if next != 0 {
        let handoff = if old == 0 { core::ptr::null() } else { addr_of!((*m).queue) };
        let slots = &mut *os_thread_mutex_slots_v1(next, handoff, HELD);
        // A parked thread cannot spend its preflighted space. A condition
        // waiter also freed a slot when it gave up its associated mutex.
        if slots.contains(&key) {
            os_thread_mutex_fault_v1();
        }
        let Some(slot) = slots.iter_mut().find(|p| **p == 0) else {
            os_thread_mutex_fault_v1();
        };
        *slot = key;
    }
    owner.write(next);
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_init_v1(m: *mut Mutex) -> bool {
    if !valid(m) {
        return false;
    }
    write(m, Mutex { queue: Queue::EMPTY, owner: 0, initialized: true });
    true
}

// One outgoing wait per thread, at most 128 published slots on the BSP.
// A repeated, unrelated chain can never reach us. Only a complete path
// back to this caller proves a loop. Recheck the earliest finite deadline
// at the end because PIT ticks continue under the guard.
unsafe fn closes_cycle(mut key: usize, first: u64, me: u64, mut until: u64) -> bool {
    for hop in 0..128 {
        let mut expiry = u64::MAX;
        let owner = os_thread_mutex_edge_v1(&mut key, &mut expiry);
        if owner == 0 || (hop == 0 && owner != first) { return false; }
        if owner == me { return until == u64::MAX || os_clock_counter_v1() < until; }
        until = until.min(expiry);
    }
    false
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_lock_v1(m: *mut Mutex, deadline: u64) -> SyncResult {
    if !valid(m) || !addr_of!((*m).initialized).read() || !os_preempt_disable_v1() {
        return SyncResult::Invalid;
    }
    let me = os_thread_current_v1();
    let owner = addr_of_mut!((*m).owner);
    let previous = owner.read();
    if me == 0 || previous == me {
        os_preempt_enable_v1();
        return SyncResult::Invalid;
    }
    let held = os_thread_mutex_slots_v1(me, core::ptr::null(), HELD);
    let occupied = (*held).iter().filter(|&&key| key != 0).count();
    let result = if occupied == HELD {
        SyncResult::Full
    } else if previous == 0 {
        set_owner(m, me);
        SyncResult::Ok
    } else if !(*m).queue.room() {
        SyncResult::Full
    } else if !os_thread_can_park_v1() {
        SyncResult::Invalid
    } else if deadline != u64::MAX && os_clock_counter_v1() >= deadline {
        SyncResult::Timeout
    } else if occupied != 0 && closes_cycle(m.addr(), previous, me, deadline) {
        SyncResult::Invalid
    } else {
        Queue::wait(addr_of_mut!((*m).queue), deadline, true)
    };
    os_preempt_enable_v1();
    result
}

unsafe fn handoff(m: *mut Mutex) {
    // Direct handoff before the guard drops: no newcomer steals the lock.
    set_owner(m, Queue::grant(addr_of_mut!((*m).queue)));
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_unlock_v1(m: *mut Mutex) -> bool {
    if !valid(m) || !addr_of!((*m).initialized).read() || !os_preempt_disable_v1() {
        return false;
    }
    let me = os_thread_current_v1();
    let owner = addr_of_mut!((*m).owner);
    let owned = me != 0 && owner.read() == me;
    if owned {
        handoff(m);
    }
    os_preempt_enable_v1();
    owned
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_cancel_v1(m: *mut Mutex, waiter: u64) -> bool {
    valid(m) && addr_of!((*m).initialized).read() && Queue::cancel(addr_of_mut!((*m).queue), waiter)
}

#[no_mangle]
pub unsafe extern "C" fn os_condition_init_v1(c: *mut Condition, m: *mut Mutex) -> bool {
    if !valid(c) || !valid(m)
        || c.addr().wrapping_sub(m.addr()) < core::mem::size_of::<Mutex>()
        || m.addr().wrapping_sub(c.addr()) < core::mem::size_of::<Condition>()
        || !addr_of!((*m).initialized).read()
    {
        return false;
    }
    write(c, Condition { queue: Queue::EMPTY, mutex: m });
    true
}

// Both the binding and the initialized flag are immutable for the lifetime
// of the condition. As for Mutex, callers supply live, initialized storage.
unsafe fn binding(c: *mut Condition) -> Option<*mut Mutex> {
    if !valid(c) {
        return None;
    }
    let m = addr_of!((*c).mutex).read();
    (valid(m) && addr_of!((*m).initialized).read()).then_some(m)
}

unsafe fn wait_locked(c: *mut Condition, m: *mut Mutex, deadline: u64) -> SyncResult {
    let id = os_thread_current_v1();
    let owner = addr_of_mut!((*m).owner);
    if !os_thread_can_park_v1() || owner.read() != id {
        return SyncResult::Invalid;
    }

    let held = os_thread_mutex_slots_v1(id, core::ptr::null(), HELD);
    if (*held).iter().any(|&key| key != 0 && key != m.addr()) || repair_owned(id).is_some() {
        return SyncResult::Invalid;
    }
    let condition = addr_of_mut!((*c).queue);
    let lock = addr_of_mut!((*m).queue);
    if !lock.read().room() || !Queue::enqueue(condition, id, false) {
        return SyncResult::Full;
    }
    // count + reserved <= CAPACITY even if all conditions wake together.
    // Keep the reservation until this thread actually runs, including the
    // interval after a waker removes its ID or the scheduler expires it.
    let reserved = addr_of_mut!((*lock).reserved);
    reserved.write(reserved.read() + 1);
    handoff(m);
    // The handoff may ready a signaler. The guard makes the scheduler's
    // atomic park the first point at which that signaler can run.
    let outcome = Queue::park(condition, id, deadline, false);

    reserved.write(reserved.read() - 1);
    if owner.read() == 0 {
        set_owner(m, id);
        return outcome;
    }
    // Consume our guaranteed slot, never a second timeout or cancellation.
    // Reject protocol corruption rather than reporting an unowned success.
    if !Queue::enqueue(lock, id, true)
        || !matches!(Queue::park(lock, id, u64::MAX, true), SyncResult::Ok)
        || owner.read() != id
    {
        return SyncResult::Invalid;
    }
    outcome
}

#[no_mangle]
pub unsafe extern "C" fn os_condition_wait_v1(c: *mut Condition, deadline: u64) -> SyncResult {
    let Some(m) = binding(c) else { return SyncResult::Invalid };
    if !os_preempt_disable_v1() {
        return SyncResult::Invalid;
    }
    let result = wait_locked(c, m, deadline);
    os_preempt_enable_v1();
    result
}

unsafe fn notify(c: *mut Condition, all: bool) -> u32 {
    let Some(m) = binding(c) else { return 0 };
    if !os_preempt_disable_v1() {
        return 0;
    }
    let mut woken = 0;
    let id = os_thread_current_v1();
    if id != 0 && addr_of!((*m).owner).read() == id {
        while Queue::grant(addr_of_mut!((*c).queue)) != 0 {
            woken += 1;
            if !all {
                break;
            }
        }
    }
    os_preempt_enable_v1();
    woken
}

#[no_mangle]
pub unsafe extern "C" fn os_condition_signal_v1(c: *mut Condition) -> bool {
    notify(c, false) != 0
}

#[no_mangle]
pub unsafe extern "C" fn os_condition_broadcast_v1(c: *mut Condition) -> u32 {
    notify(c, true)
}

#[no_mangle]
pub unsafe extern "C" fn os_condition_cancel_v1(c: *mut Condition, waiter: u64) -> bool {
    binding(c).is_some() && Queue::cancel(addr_of_mut!((*c).queue), waiter)
}

// Opt-in only. The owner may have returned from its entry point (and lost
// its locals), so recovery uses only live kernel-owned registry storage.
const REPAIR_LOCKS: usize = 8;
#[repr(u8)]
#[derive(Clone, Copy)]
enum Consistency { Clean, NeedsRepair, Unrecoverable }

struct RepairMutex {
    queue: Queue,
    token: u64,
    owner: u64,
    pending: u8, // includes woken callers that have yet to leave lock()
    state: Consistency,
}
impl RepairMutex {
    const EMPTY: Self = Self {
        queue: Queue::EMPTY, token: 0, owner: 0, pending: 0, state: Consistency::Clean,
    };
}
static mut REPAIRS: [RepairMutex; REPAIR_LOCKS] = [const { RepairMutex::EMPTY }; REPAIR_LOCKS];
static mut NEXT_REPAIR: u64 = 1;

#[repr(C)]
pub enum RepairResult {
    Ok, Timeout, Cancelled, Full, Invalid, OwnerDead, NotRecoverable,
}

extern "C" {
    fn os_thread_repair_cooperative_v1() -> bool;
    fn os_thread_repair_wake_locked_v1(id: u64, queue: *const Queue) -> bool;
}

unsafe fn repair_find(token: u64) -> Option<*mut RepairMutex> {
    (token != 0).then_some(())?;
    let first = addr_of_mut!(REPAIRS).cast::<RepairMutex>();
    (0..REPAIR_LOCKS).map(|i| first.add(i)).find(|&m| addr_of!((*m).token).read() == token)
}

unsafe fn repair_owned(owner: u64) -> Option<*mut RepairMutex> {
    let first = addr_of_mut!(REPAIRS).cast::<RepairMutex>();
    (0..REPAIR_LOCKS).map(|i| first.add(i)).find(|&m| addr_of!((*m).owner).read() == owner)
}

unsafe fn repair_guard<T>(token: u64, failed: T, op: impl FnOnce(*mut RepairMutex) -> T) -> T {
    if token == 0 || !os_thread_repair_cooperative_v1() || !os_preempt_disable_v1() {
        return failed;
    }
    let result = repair_find(token).map_or(failed, op);
    os_preempt_enable_v1();
    result
}

#[no_mangle]
pub unsafe extern "C" fn os_repair_mutex_create_v1() -> u64 {
    if !os_thread_repair_cooperative_v1() || !os_preempt_disable_v1() {
        return 0;
    }
    let first = addr_of_mut!(REPAIRS).cast::<RepairMutex>();
    let next = addr_of_mut!(NEXT_REPAIR);
    let mut token = next.read();
    if token != 0 {
        if let Some(m) = (0..REPAIR_LOCKS).map(|i| first.add(i))
            .find(|&m| addr_of!((*m).token).read() == 0)
        {
            m.write(RepairMutex { token, ..RepairMutex::EMPTY });
            next.write(token.wrapping_add(1)); // zero means exhausted, never wrap back
        } else {
            token = 0;
        }
    }
    os_preempt_enable_v1();
    token
}

#[no_mangle]
pub unsafe extern "C" fn os_repair_mutex_destroy_v1(token: u64) -> bool {
    repair_guard(token, false, |m| {
        if addr_of!((*m).owner).read() != 0 || addr_of!((*m).pending).read() != 0 {
            return false;
        }
        if addr_of!((*m).queue.count).read() != 0 {
            os_thread_mutex_fault_v1();
        }
        m.write(RepairMutex::EMPTY);
        true
    })
}

unsafe fn repair_result(m: *mut RepairMutex, me: u64) -> RepairResult {
    let state = addr_of!((*m).state).read();
    if !matches!(state, Consistency::Unrecoverable) && addr_of!((*m).owner).read() != me {
        os_thread_mutex_fault_v1();
    }
    match state {
        Consistency::Clean => RepairResult::Ok,
        Consistency::NeedsRepair => RepairResult::OwnerDead,
        Consistency::Unrecoverable => RepairResult::NotRecoverable,
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_repair_mutex_lock_v1(token: u64, deadline: u64) -> RepairResult {
    repair_guard(token, RepairResult::Invalid, |m| {
        let me = os_thread_current_v1();
        let owner = addr_of_mut!((*m).owner);
        if !os_thread_can_park_v1() || me == 0 || repair_owned(me).is_some() {
            return RepairResult::Invalid;
        }
        if matches!(addr_of!((*m).state).read(), Consistency::Unrecoverable) {
            return RepairResult::NotRecoverable;
        }
        if owner.read() == 0 {
            owner.write(me);
            return repair_result(m, me);
        }
        let pending = addr_of_mut!((*m).pending);
        let q = addr_of_mut!((*m).queue);
        if pending.read() as usize >= CAPACITY || !Queue::enqueue(q, me, false) {
            return RepairResult::Full;
        }
        pending.write(pending.read() + 1);
        let outcome = Queue::park(q, me, deadline, false);
        pending.write(pending.read() - 1);
        match outcome {
            SyncResult::Ok => repair_result(m, me),
            SyncResult::Timeout => RepairResult::Timeout,
            SyncResult::Cancelled => RepairResult::Cancelled,
            _ => RepairResult::Invalid,
        }
    })
}

#[no_mangle]
pub unsafe extern "C" fn os_repair_mutex_mark_consistent_v1(token: u64) -> bool {
    repair_guard(token, false, |m| {
        let state = addr_of_mut!((*m).state);
        if addr_of!((*m).owner).read() != os_thread_current_v1() ||
            !matches!(state.read(), Consistency::NeedsRepair)
        {
            return false;
        }
        state.write(Consistency::Clean);
        true
    })
}

#[no_mangle]
pub unsafe extern "C" fn os_repair_mutex_unlock_v1(token: u64) -> bool {
    repair_guard(token, false, |m| {
        let owner = addr_of_mut!((*m).owner);
        if owner.read() != os_thread_current_v1() {
            return false;
        }
        let q = addr_of_mut!((*m).queue);
        let state = addr_of_mut!((*m).state);
        if matches!(state.read(), Consistency::NeedsRepair) {
            state.write(Consistency::Unrecoverable);
            owner.write(0);
            // Same wake reason, but terminal state never grants ownership.
            while Queue::grant(q) != 0 {}
        } else {
            owner.write(Queue::grant(q));
        }
        true
    })
}

#[no_mangle]
pub unsafe extern "C" fn os_repair_mutex_cancel_v1(token: u64, waiter: u64) -> bool {
    repair_guard(token, false, |m| Queue::cancel(addr_of_mut!((*m).queue), waiter))
}

#[no_mangle]
pub unsafe extern "C" fn os_repair_mutex_depart_locked_v1(id: u64) {
    let Some(m) = repair_owned(id) else { return };
    let state = addr_of_mut!((*m).state);
    let q = addr_of_mut!((*m).queue);
    let owner = addr_of_mut!((*m).owner);
    state.write(Consistency::NeedsRepair);
    owner.write(Queue::grant_with(q, |waiter| os_thread_repair_wake_locked_v1(waiter, q)));
}
