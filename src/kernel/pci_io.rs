#![no_std]

// Exclusive ownership of admitted register windows, not a PCI BAR allocator.
// The HAL decides which firmware assignments these built-ins may use.
use core::{cell::UnsafeCell, ffi::c_void, ptr};

const PIO: u32 = 1;
const MMIO: u32 = 2;
const MMIO_RO: u32 = 3;

#[repr(C)]
pub struct Mem64Extent { first: u64, limit: u64, flags: u32, reserved: u32 }
const NO_EXTENT: Mem64Extent = Mem64Extent { first: 0, limit: 0, flags: 0, reserved: 0 };
const _: () = assert!(core::mem::size_of::<Mem64Extent>() == 24);

#[no_mangle]
pub extern "C" fn os_pci_mem64_normalize_v1(
    low: u32, high: u32, minimum_bytes: u64, physical_bits: u32,
) -> Mem64Extent {
    // Only type 2 (64-bit memory); bit 3 is a separate property.
    if low & 7 != 4 || minimum_bytes < 16 || !minimum_bytes.is_power_of_two() ||
        !(32..=52).contains(&physical_bits) { return NO_EXTENT; }
    let first = (u64::from(high) << 32) | u64::from(low & !15);
    if first == 0 || first & (minimum_bytes - 1) != 0 { return NO_EXTENT; }
    let Some(limit) = first.checked_add(minimum_bytes) else { return NO_EXTENT; };
    if limit > (1u64 << physical_bits) { return NO_EXTENT; }
    Mem64Extent { first, limit, flags: (low >> 3) & 1, reserved: 0 }
}


#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Function {
    bus: u8, dev: u8, function: u8, class: u8, subclass: u8, interface: u8,
    vendor: u16, device: u16,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Lease {
    owner: *const c_void,
    token: u64,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Window {
    first: u32, limit: u32, space: u32, bar: u32,
}

const NO_LEASE: Lease = Lease { owner: ptr::null(), token: 0 };
const NO_WINDOW: Window = Window { first: 0, limit: 0, space: 0, bar: 0 };

#[derive(Clone, Copy)]
struct Slot {
    pci: Function,
    lease: Lease,
    window: Window,
    raw: u32,
    bound: bool,
    extended: bool,
}

const EMPTY: Slot = Slot {
    pci: Function { bus: 0, dev: 0, function: 0, class: 0, subclass: 0, interface: 0,
                    vendor: 0, device: 0 },
    lease: NO_LEASE, window: NO_WINDOW, raw: 0, bound: false, extended: false,
};

struct Registry {
    slots: [Slot; 16],
    issued: u64,
}

struct Bsp(UnsafeCell<Registry>);
// SAFETY: interrupt/NMI callers excluded, preemption held across each
// borrow. Neither the PCI config reader nor page mapper yields or reenters.
unsafe impl Sync for Bsp {}
static STATE: Bsp = Bsp(UnsafeCell::new(Registry { slots: [EMPTY; 16], issued: 0 }));

extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_arch_pci_window_v1(pci: *const Function, bar: u32, raw: u32, extent: u32) -> Window;
    fn os_arch_pci_map_v1(first: u32, limit: u32) -> bool;
}

fn locked<T>(f: impl FnOnce(&mut Registry) -> Option<T>) -> Option<T> {
    unsafe {
        if !os_preempt_disable_v1() { return None; }
        let result = f(&mut *STATE.0.get());
        os_preempt_enable_v1();
        result
    }
}

impl Registry {
    fn lookup(&mut self, lease: Lease) -> Option<&mut Slot> {
        if lease.token == 0 { return None; }
        self.slots.iter_mut().find(|s| s.lease == lease)
    }

    fn conflict(&self, pci: Function, w: Window, except: u64) -> bool {
        self.slots.iter().any(|s| {
            if s.lease.token == 0 || s.lease.token == except { return false; }
            let p = s.pci;
            (p.bus == pci.bus && p.dev == pci.dev && p.function == pci.function) ||
                ((s.window.space == PIO) == (w.space == PIO) &&
                    s.window.first < w.limit && w.first < s.window.limit)
        })
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_pci_io_reserve_v1(pci: *const Function, owner: *const c_void,
                                               bar: u32, raw: u32) -> Lease {
    if pci.is_null() || !pci.is_aligned() || owner.is_null() { return NO_LEASE; }
    locked(|r| {
        let pci = pci.read();
        let w = os_arch_pci_window_v1(&pci, bar, raw, 0);
        if !matches!(w.space, PIO | MMIO | MMIO_RO) || w.bar != bar || w.first == 0 ||
            w.first >= w.limit || r.conflict(pci, w, 0) { return None; }
        let slot = r.slots.iter_mut().find(|s| s.lease.token == 0)?;
        let lease = Lease { owner, token: r.issued.checked_add(1)? };
        *slot = Slot { pci, lease, window: w, raw, bound: false, extended: false };
        r.issued = lease.token;
        Some(lease)
    }).unwrap_or(NO_LEASE)
}

#[no_mangle]
pub unsafe extern "C" fn os_pci_io_bind_v1(lease: Lease) -> bool {
    locked(|r| {
        let s = r.lookup(lease)?;
        let w = s.window;
        if s.bound || w.space == MMIO_RO || os_arch_pci_window_v1(&s.pci, w.bar, s.raw, 0) != w ||
            (w.space == MMIO && !os_arch_pci_map_v1(w.first, w.limit)) { return None; }
        s.bound = true;
        Some(())
    }).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn os_pci_io_pending_ro_v1(lease: Lease, first: u32, limit: u32) -> bool {
    locked(|r| {
        let s = r.lookup(lease)?;
        let w = s.window;
        if s.bound || w.space != MMIO_RO || w.first != first || w.limit != limit ||
            os_arch_pci_window_v1(&s.pci, w.bar, s.raw, 0) != w { return None; }
        Some(())
    }).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn os_pci_io_release_v1(lease: Lease) -> bool {
    locked(|r| {
        let s = r.lookup(lease)?;
        if s.bound { return None; }
        *s = EMPTY;
        Some(())
    }).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn os_pci_io_extend_v1(lease: Lease, extent: u32) -> bool {
    locked(|r| {
        let s = *r.lookup(lease)?;
        let old = s.window;
        if !s.bound || s.extended || old.space != MMIO || extent == 0 { return None; }
        let w = os_arch_pci_window_v1(&s.pci, old.bar, s.raw, extent);
        if w.space != old.space || w.bar != old.bar || w.first != old.first ||
            w.limit < old.limit || r.conflict(s.pci, w, lease.token) { return None; }
        let slot = r.lookup(lease)?;
        if w.limit != old.limit && !os_arch_pci_map_v1(old.limit, w.limit) { return None; }
        slot.window = w;
        slot.extended = true;
        Some(())
    }).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn os_pci_io_query_v1(pci: *const Function) -> Window {
    if pci.is_null() || !pci.is_aligned() { return NO_WINDOW; }
    locked(|r| {
        let pci = pci.read();
        r.slots.iter().find(|s| s.bound && s.pci == pci).map(|s| s.window)
    }).unwrap_or(NO_WINDOW)
}
