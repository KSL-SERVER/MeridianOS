#![no_std]

// Kernel-internal v1: see include/os/irq.h. Only the BSP participates; no
// NMI users. One bit per owner ensures a busy device can't fill a work FIFO.
use core::{cell::UnsafeCell, ffi::c_void, ptr};

const LINES: usize = 16;
const OWNERS: usize = 4;
const _: () = assert!(LINES * OWNERS == u64::BITS as usize);
const SHARED: u32 = 1;
const HANDLED: u32 = 1;
const DEFER: u32 = 2;

extern "C" {
    fn os_arch_irq_vector_v1(line: u32) -> u32;
    fn os_arch_irq_set_enabled_v1(line: u32, enabled: bool);
    fn os_arch_irq_lock_v1() -> bool;
    fn os_arch_interrupts_enable_v1();
}

type Handler = unsafe extern "C" fn(*mut c_void, u32) -> u32;
type Work = unsafe extern "C" fn(*mut c_void, u32);

#[repr(C)]
pub struct Info {
    vector: u32,
    owners: u32,
    flags: u32,
    pending: u32,
    delivered: u64,
    unclaimed: u64,
}

const _: () = assert!(core::mem::size_of::<Info>() == 32);

#[derive(Clone, Copy)]
struct Slot {
    owner: *mut c_void,
    token: u64,
    handler: Option<Handler>,
    work: Option<Work>,
}
const EMPTY: Slot = Slot { owner: ptr::null_mut(), token: 0, handler: None, work: None };

#[derive(Clone, Copy)]
struct Line {
    slots: [Slot; OWNERS],
    flags: u32,
    delivered: u64,
    unclaimed: u64,
}

struct Registry {
    lines: [Line; LINES],
    issued: u64,
    pending: u64,
    running: u64,
    cursor: u32,
    dispatching: bool,
}

struct Bsp(UnsafeCell<Registry>);
// SAFETY: the only mutable access is inside locked(), with local IRQs masked.
// No callback or scheduler switch is allowed across a registry borrow.
unsafe impl Sync for Bsp {}
static BSP: Bsp = Bsp(UnsafeCell::new(Registry {
    lines: [Line { slots: [EMPTY; OWNERS], flags: 0, delivered: 0, unclaimed: 0 }; LINES],
    issued: 0, pending: 0, running: 0, cursor: 0, dispatching: false,
}));

fn locked<T>(f: impl FnOnce(&mut Registry, bool) -> T) -> T {
    unsafe {
        let enabled = os_arch_irq_lock_v1();
        let result = f(&mut *BSP.0.get(), enabled);
        if enabled {
            os_arch_interrupts_enable_v1();
        }
        result
    }
}

fn bit(line: u32, slot: usize) -> u64 {
    // Both indices came from successful bounded lookups.
    1 << (line as usize * OWNERS + slot)
}

#[no_mangle]
pub unsafe extern "C" fn os_irq_claim_v1(line: u32, flags: u32, owner: *mut c_void,
                                        handler: Option<Handler>, work: Option<Work>) -> u64 {
    if owner.is_null() || handler.is_none() || flags & !SHARED != 0 {
        return 0;
    }
    locked(|r, _| {
        let row = r.lines.get_mut(line as usize)?;
        if r.dispatching || os_arch_irq_vector_v1(line) == u32::MAX {
            return None;
        }
        let first = row.slots.iter().all(|s| s.token == 0);
        if !first && (flags != SHARED || row.flags != SHARED
                      || row.slots.iter().any(|s| s.owner == owner)) {
            return None;
        }
        let slot = row.slots.iter_mut().find(|s| s.token == 0)?;
        // Never wrap into a stale or zero token, even after slot reuse.
        r.issued = r.issued.checked_add(1)?;
        *slot = Slot { owner, token: r.issued, handler, work };
        row.flags = flags;
        if first {
            os_arch_irq_set_enabled_v1(line, true);
        }
        Some(r.issued)
    }).unwrap_or(0)
}

#[no_mangle]
pub unsafe extern "C" fn os_irq_release_v1(line: u32, owner: *mut c_void, token: u64) -> bool {
    if owner.is_null() || token == 0 {
        return false;
    }
    locked(|r, _| {
        let Some(row) = r.lines.get_mut(line as usize) else { return false };
        let Some((i, slot)) = row.slots.iter_mut().enumerate()
            .find(|(_, s)| s.token == token && s.owner == owner) else { return false };
        if r.dispatching || (r.pending | r.running) & bit(line, i) != 0 {
            return false;
        }
        *slot = EMPTY;
        if row.slots.iter().all(|s| s.token == 0) {
            os_arch_irq_set_enabled_v1(line, false);
            row.flags = 0;
        }
        true
    })
}

#[no_mangle]
pub unsafe extern "C" fn os_irq_query_v1(line: u32, out: *mut Info) -> bool {
    if out.is_null() || !out.is_aligned() {
        return false;
    }
    locked(|r, _| {
        let Some(row) = r.lines.get(line as usize) else { return false };
        let vector = os_arch_irq_vector_v1(line);
        if vector == u32::MAX {
            return false;
        }
        out.write(Info {
            vector,
            owners: row.slots.iter().filter(|s| s.token != 0).count() as u32,
            flags: row.flags,
            pending: (0..OWNERS).filter(|&i| r.pending & bit(line, i) != 0).count() as u32,
            delivered: row.delivered,
            unclaimed: row.unclaimed,
        });
        true
    })
}

#[no_mangle]
pub unsafe extern "C" fn os_irq_dispatch_v1(line: u32) -> bool {
    let Some(slots) = locked(|r, enabled| {
        let row = r.lines.get_mut(line as usize)?;
        if enabled || r.dispatching || os_arch_irq_vector_v1(line) == u32::MAX {
            return None;
        }
        r.dispatching = true;
        row.delivered = row.delivered.saturating_add(1);
        Some(row.slots)
    }) else { return false };

    // A shared interrupt may have multiple sources. Never short-circuit on
    // the first claimant. Invalid dispositions do not count as handled.
    let mut handled = false;
    let mut pending = 0;
    for (i, slot) in slots.iter().enumerate() {
        let Some(handler) = slot.handler else { continue };
        match handler(slot.owner, line) {
            HANDLED => handled = true,
            DEFER if slot.work.is_some() => {
                handled = true;
                pending |= bit(line, i);
            }
            _ => {}
        }
    }
    locked(|r, _| {
        r.pending |= pending;
        r.dispatching = false;
        if let Some(row) = r.lines.get_mut(line as usize) {
            if !handled {
                row.unclaimed = row.unclaimed.saturating_add(1);
            }
        }
    });
    handled
}

#[no_mangle]
pub unsafe extern "C" fn os_irq_poll_v1() -> bool {
    let Some((slot, work, line)) = locked(|r, enabled| {
        if !enabled || r.dispatching || r.running != 0 || r.pending == 0 {
            return None;
        }
        let offset = r.pending.rotate_right(r.cursor).trailing_zeros();
        let index = ((r.cursor + offset) % u64::BITS) as usize;
        let line = index / OWNERS;
        let slot = *r.lines.get(line)?.slots.get(index % OWNERS)?;
        let work = slot.work?;
        r.running = 1 << index;
        r.pending &= !r.running;
        r.cursor = (index as u32 + 1) % u64::BITS;
        Some((slot, work, line as u32))
    }) else { return false };

    // The running bit pins this owner. A fresh IRQ during work queues
    // another pass; clearing running must not erase that new request.
    work(slot.owner, line);
    locked(|r, _| r.running = 0);
    true
}
