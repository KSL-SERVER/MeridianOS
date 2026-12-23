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
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_thread_can_park_v1() -> bool;
    fn os_thread_park_v1(queue: *const Queue, deadline: u64) -> u32;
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

    unsafe fn park(q: *mut Self, id: u64, deadline: u64) -> SyncResult {
        let result = os_thread_park_v1(q, deadline);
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

    unsafe fn wait(q: *mut Self, deadline: u64) -> SyncResult {
        let id = os_thread_current_v1();
        if id == 0 {
            SyncResult::Invalid
        } else if !Self::enqueue(q, id, false) {
            SyncResult::Full
        } else {
            Self::park(q, id, deadline)
        }
    }

    unsafe fn grant(q: *mut Self) -> u64 {
        loop {
            let queue = q.read();
            if queue.count == 0 || queue.count as usize > CAPACITY {
                return 0;
            }
            let id = queue.ids[0];
            Self::remove(q, 0);
            if os_thread_wake_v1(id, q, false) {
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
    queue: Queue,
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
        Queue::wait(addr_of_mut!((*s).queue), deadline)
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

#[no_mangle]
pub unsafe extern "C" fn os_mutex_lock_v1(m: *mut Mutex, deadline: u64) -> SyncResult {
    if !valid(m) || !addr_of!((*m).initialized).read() || !os_preempt_disable_v1() {
        return SyncResult::Invalid;
    }
    let me = os_thread_current_v1();
    let owner = addr_of_mut!((*m).owner);
    let previous = owner.read();
    let result = if me == 0 || previous == me {
        SyncResult::Invalid
    } else if !(*os_thread_mutex_slots_v1(me, core::ptr::null(), HELD)).contains(&0) {
        SyncResult::Full
    } else if previous == 0 {
        set_owner(m, me);
        SyncResult::Ok
    } else {
        Queue::wait(addr_of_mut!((*m).queue), deadline)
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
    if (*held).iter().any(|&key| key != 0 && key != m.addr()) {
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
    let outcome = Queue::park(condition, id, deadline);

    reserved.write(reserved.read() - 1);
    if owner.read() == 0 {
        set_owner(m, id);
        return outcome;
    }
    // Consume our guaranteed slot, never a second timeout or cancellation.
    // Reject protocol corruption rather than reporting an unowned success.
    if !Queue::enqueue(lock, id, true)
        || !matches!(Queue::park(lock, id, u64::MAX), SyncResult::Ok)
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
