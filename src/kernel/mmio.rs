#![no_std]

// A single exclusive, temporary observation slot. Never handles permanent
// mappings or accepts a virtual address from a caller.
use core::{cell::UnsafeCell, ffi::c_void, ptr};

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Lease {
    owner: *const c_void,
    token: u64,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct Info {
    physical: u64,
    bytes: usize,
    flags: u32,
}

const NONE: Lease = Lease { owner: ptr::null(), token: 0 };
const EMPTY: Info = Info { physical: 0, bytes: 0, flags: 0 };
const BUSY: u32 = 8;

#[derive(Clone, Copy)]
struct Slot {
    lease: Lease,
    info: Info,
    issued: u64,
}

struct Bsp(UnsafeCell<Slot>);
// SAFETY: IRQ/NMI handlers never enter; scheduler guard serializes BSP
// operations. Only value copies, not references, span a reader callback.
unsafe impl Sync for Bsp {}
static STATE: Bsp = Bsp(UnsafeCell::new(Slot { lease: NONE, info: EMPTY, issued: 0 }));

type Reader = unsafe extern "C" fn(usize, usize, *mut c_void) -> bool;
extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_arch_mmio_install_v1(owner: *const c_void, physical: u64, bytes: usize) -> u32;
    fn os_arch_mmio_view_v1(physical: u64) -> usize;
    fn os_arch_mmio_remove_v1(physical: u64) -> bool;
}

fn guarded<T>(f: impl FnOnce(*mut Slot) -> Option<T>) -> Option<T> {
    unsafe {
        if !os_preempt_disable_v1() { return None; }
        let result = f(STATE.0.get());
        os_preempt_enable_v1();
        result
    }
}

impl Slot {
    fn valid(self, lease: Lease) -> bool {
        lease.token != 0 && self.lease == lease
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_mmio_map_ro_v1(owner: *const c_void, physical: u64, bytes: usize) -> Lease {
    if owner.is_null() || bytes == 0 || physical.checked_add(bytes as u64).is_none() {
        return NONE;
    }
    guarded(|slot| {
        if (*slot).lease.token != 0 { return None; }
        let token = (*slot).issued.checked_add(1)?;
        let flags = os_arch_mmio_install_v1(owner, physical, bytes);
        if flags == 0 { return None; }
        let lease = Lease { owner, token };
        *slot = Slot { lease, info: Info { physical, bytes, flags }, issued: token };
        Some(lease)
    }).unwrap_or(NONE)
}

#[no_mangle]
pub unsafe extern "C" fn os_mmio_query_v1(lease: Lease) -> Info {
    guarded(|slot| {
        let s = *slot;
        if !s.valid(lease) || os_arch_mmio_view_v1(s.info.physical) == 0 { return None; }
        Some(s.info)
    }).unwrap_or(EMPTY)
}

#[no_mangle]
pub unsafe extern "C" fn os_mmio_observe_v1(lease: Lease, read: Option<Reader>,
                                              context: *mut c_void) -> bool {
    guarded(|slot| {
        let read = read?;
        let s = *slot;
        if !s.valid(lease) || s.info.flags & BUSY != 0 { return None; }
        let base = os_arch_mmio_view_v1(s.info.physical);
        if base == 0 { return None; }
        (*slot).info.flags |= BUSY;
        let result = read(base, s.info.bytes, context);
        (*slot).info.flags &= !BUSY;
        Some(result)
    }).unwrap_or(false)
}

#[no_mangle]
pub unsafe extern "C" fn os_mmio_unmap_v1(lease: Lease) -> bool {
    guarded(|slot| {
        let s = *slot;
        if !s.valid(lease) || s.info.flags & BUSY != 0 ||
            !os_arch_mmio_remove_v1(s.info.physical) { return None; }
        *slot = Slot { lease: NONE, info: EMPTY, issued: s.issued };
        Some(())
    }).is_some()
}
