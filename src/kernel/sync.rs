#![no_std]

// Single-BSP synchronization policy. All queue/object mutations occur with
// the versioned scheduler guard held. No Rust reference to a shared object
// survives a call that can park this thread and let another one mutate it.
use core::ptr::{addr_of, addr_of_mut, write};

const CAPACITY: usize = 8;
const WAKE: u32 = 1;
const TIMEOUT: u32 = 2;
const CANCEL: u32 = 3;

extern "C" {
    fn os_thread_current_v1() -> u64;
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_thread_park_v1(queue: *const Queue, deadline: u64) -> u32;
    fn os_thread_wake_v1(id: u64, queue: *const Queue, cancel: bool) -> bool;
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Queue {
    ids: [u64; CAPACITY],
    count: u32,
}

impl Queue {
    const EMPTY: Self = Self { ids: [0; CAPACITY], count: 0 };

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
        queue.count -= 1;
        q.write(queue);
    }

    unsafe fn remove_id(q: *mut Self, id: u64) {
        let queue = q.read();
        if let Some(i) = queue.ids.iter().take(queue.count as usize).position(|&v| v == id) {
            Self::remove(q, i);
        }
    }

    unsafe fn wait(q: *mut Self, deadline: u64) -> SyncResult {
        {
            let mut queue = q.read();
            if queue.count as usize >= CAPACITY {
                return SyncResult::Full;
            }
            let id = os_thread_current_v1();
            if id == 0 {
                return SyncResult::Invalid;
            }
            queue.ids[queue.count as usize] = id;
            queue.count += 1;
            q.write(queue);
        }
        let result = os_thread_park_v1(q, deadline);
        // A signaler can remove the ID while this thread is asleep. Timeouts
        // must not consume a permit, even before the expired thread runs.
        Self::remove_id(q, os_thread_current_v1());
        match result {
            WAKE => SyncResult::Ok,
            TIMEOUT => SyncResult::Timeout,
            CANCEL => SyncResult::Cancelled,
            _ => SyncResult::Invalid,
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
                cancelled = os_thread_wake_v1(id, q, true);
                Self::remove(q, i);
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
pub enum SyncResult {
    Ok,
    Timeout,
    Cancelled,
    Full,
    Invalid,
}

const _: () = assert!(core::mem::size_of::<Queue>() == 72);
const _: () = assert!(core::mem::size_of::<Semaphore>() == 80);
const _: () = assert!(core::mem::size_of::<Mutex>() == 88);

#[no_mangle]
pub unsafe extern "C" fn os_semaphore_init_v1(s: *mut Semaphore, limit: u32, initial: u32) -> bool {
    if s.is_null() || limit == 0 || initial > limit {
        return false;
    }
    write(s, Semaphore { queue: Queue::EMPTY, value: initial, limit });
    true
}

#[no_mangle]
pub unsafe extern "C" fn os_semaphore_take_v1(s: *mut Semaphore, deadline: u64) -> SyncResult {
    if s.is_null() || addr_of!((*s).limit).read() == 0 || !os_preempt_disable_v1() {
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
    if s.is_null() || addr_of!((*s).limit).read() == 0 || !os_preempt_disable_v1() {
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
    !s.is_null() && addr_of!((*s).limit).read() != 0 && Queue::cancel(addr_of_mut!((*s).queue), waiter)
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_init_v1(m: *mut Mutex) -> bool {
    if m.is_null() {
        return false;
    }
    write(m, Mutex { queue: Queue::EMPTY, owner: 0, initialized: true });
    true
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_lock_v1(m: *mut Mutex, deadline: u64) -> SyncResult {
    if m.is_null() || !addr_of!((*m).initialized).read() || !os_preempt_disable_v1() {
        return SyncResult::Invalid;
    }
    let me = os_thread_current_v1();
    let owner = addr_of_mut!((*m).owner);
    let previous = owner.read();
    let result = if me == 0 || previous == me {
        SyncResult::Invalid
    } else if previous == 0 {
        owner.write(me);
        SyncResult::Ok
    } else {
        Queue::wait(addr_of_mut!((*m).queue), deadline)
    };
    os_preempt_enable_v1();
    result
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_unlock_v1(m: *mut Mutex) -> bool {
    if m.is_null() || !addr_of!((*m).initialized).read() || !os_preempt_disable_v1() {
        return false;
    }
    let me = os_thread_current_v1();
    let owner = addr_of_mut!((*m).owner);
    let owned = me != 0 && owner.read() == me;
    if owned {
        // Direct handoff before the guard drops: no newcomer steals the lock.
        owner.write(Queue::grant(addr_of_mut!((*m).queue)));
    }
    os_preempt_enable_v1();
    owned
}

#[no_mangle]
pub unsafe extern "C" fn os_mutex_cancel_v1(m: *mut Mutex, waiter: u64) -> bool {
    !m.is_null() && addr_of!((*m).initialized).read() && Queue::cancel(addr_of_mut!((*m).queue), waiter)
}
