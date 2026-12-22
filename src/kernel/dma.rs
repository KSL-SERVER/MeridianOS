#![no_std]

// Trusted, coherent direct DMA; see include/os/dma.h. This registry enforces
// software ownership. It cannot prevent a device from accessing other RAM.
use core::{cell::UnsafeCell, ffi::c_void, ptr};

const DIRECT: u32 = 1;
const DIRECTIONS: u32 = 3;

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Device {
    owner: *const c_void,
    token: u64,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Buffer {
    cpu: *mut c_void,
    bytes: usize,
    token: u64,
}

#[repr(C)]
#[derive(Clone, Copy, PartialEq)]
pub struct Mapping {
    bus: u64,
    token: u64,
    bytes: usize,
    direction: u32,
    reserved: u32,
}

const NO_DEVICE: Device = Device { owner: ptr::null(), token: 0 };
const NO_BUFFER: Buffer = Buffer { cpu: ptr::null_mut(), bytes: 0, token: 0 };
const NO_MAP: Mapping = Mapping { bus: 0, token: 0, bytes: 0, direction: 0, reserved: 0 };

#[derive(Clone, Copy)]
struct Binding {
    dev: Device,
    requester: u32,
    limit: u64, // exclusive, page-aligned
}

#[derive(Clone, Copy)]
struct Allocation {
    dev: Device,
    buf: Buffer,
    alignment: usize,
    pages: usize,
    allowed: u32,
    active: Mapping,
}

const UNBOUND: Binding = Binding { dev: NO_DEVICE, requester: u32::MAX, limit: 0 };
const EMPTY: Allocation = Allocation {
    dev: NO_DEVICE, buf: NO_BUFFER, alignment: 0, pages: 0, allowed: 0, active: NO_MAP,
};

struct Registry {
    devices: [Binding; 16],
    buffers: [Allocation; 64],
    issued: u64,
}

struct Bsp(UnsafeCell<Registry>);
// SAFETY: no NMI/IRQ callers. Thread preemption is held across each borrow.
// HAL and frame allocator hooks cannot reenter the registry or yield.
unsafe impl Sync for Bsp {}
static STATE: Bsp = Bsp(UnsafeCell::new(Registry {
    devices: [UNBOUND; 16], buffers: [EMPTY; 64], issued: 0,
}));

extern "C" {
    fn os_preempt_disable_v1() -> bool;
    fn os_preempt_enable_v1() -> bool;
    fn os_arch_dma_requester_v1(pci: *const c_void) -> u32;
    fn os_arch_dma_publish_v1();
    fn os_arch_dma_collect_v1();
    fn os_dma_page_size_v1() -> usize;
    fn os_dma_pages_alloc_v1(pages: usize, align: usize, limit: u64) -> u64;
    fn os_dma_pages_free_v1(base: u64, pages: usize) -> bool;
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
    fn binding(&self, dev: Device) -> Option<&Binding> {
        if dev.token == 0 { return None; }
        self.devices.iter().find(|d| d.dev == dev)
    }

    fn allocation(&mut self, dev: Device, buf: Buffer) -> Option<&mut Allocation> {
        if dev.token == 0 || buf.token == 0 { return None; }
        self.buffers.iter_mut().find(|b| b.dev == dev && b.buf == buf)
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_dma_open_v1(pci: *const c_void, owner: *const c_void,
                                        bits: u32, mode: u32) -> Device {
    if pci.is_null() || owner.is_null() || mode != DIRECT || !(1..=64).contains(&bits) {
        return NO_DEVICE;
    }
    locked(|r| {
        let page = os_dma_page_size_v1() as u64;
        if !page.is_power_of_two() { return None; }
        // Direct mappings are allocated only from physical RAM admitted by
        // the frame allocator. Never round a partial page past the mask.
        let limit = 1u64.checked_shl(bits).unwrap_or(u64::MAX) & !(page - 1);
        if limit <= page { return None; }
        let requester = os_arch_dma_requester_v1(pci);
        if requester == u32::MAX || r.devices.iter().any(|d| d.requester == requester) {
            return None;
        }
        let slot = r.devices.iter_mut().find(|d| d.dev.token == 0)?;
        let dev = Device { owner, token: r.issued.checked_add(1)? };
        *slot = Binding { dev, requester, limit };
        r.issued = dev.token;
        Some(dev)
    }).unwrap_or(NO_DEVICE)
}

#[no_mangle]
pub unsafe extern "C" fn os_dma_close_v1(dev: Device) -> bool {
    locked(|r| {
        if dev.token == 0 || r.buffers.iter().any(|b| b.dev == dev) { return None; }
        let slot = r.devices.iter_mut().find(|d| d.dev == dev)?;
        *slot = UNBOUND;
        Some(())
    }).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn os_dma_alloc_v1(dev: Device, bytes: usize, alignment: usize,
                                         allowed: u32) -> Buffer {
    if bytes == 0 || !alignment.is_power_of_two() || allowed == 0 || allowed & !DIRECTIONS != 0 {
        return NO_BUFFER;
    }
    locked(|r| {
        let limit = r.binding(dev)?.limit;
        let page = os_dma_page_size_v1();
        if !page.is_power_of_two() { return None; }
        let pages = bytes.checked_add(page - 1)?.checked_div(page)?;
        let span = pages.checked_mul(page)? as u64;
        if span > limit { return None; }
        let slot = r.buffers.iter_mut().find(|b| b.buf.token == 0)?;
        let token = r.issued.checked_add(1)?;
        // The underlying allocator is all-or-nothing. No registry mutation
        // or token publication precedes successful allocation and validation.
        let base = os_dma_pages_alloc_v1(pages, alignment.checked_div(page)?.max(1), limit);
        if base == 0 { return None; }
        if base & ((alignment.max(page) - 1) as u64) != 0 || base > limit - span ||
            base > usize::MAX as u64 - (span - 1) {
            os_dma_pages_free_v1(base, pages);
            return None;
        }
        let buf = Buffer { cpu: base as *mut c_void, bytes, token };
        *slot = Allocation { dev, buf, alignment, pages, allowed, active: NO_MAP };
        r.issued = token;
        Some(buf)
    }).unwrap_or(NO_BUFFER)
}

#[no_mangle]
pub unsafe extern "C" fn os_dma_free_v1(dev: Device, buf: Buffer) -> bool {
    locked(|r| {
        let slot = r.allocation(dev, buf)?;
        if slot.active.token != 0 || !os_dma_pages_free_v1(buf.cpu as u64, slot.pages) {
            return None;
        }
        *slot = EMPTY;
        Some(())
    }).is_some()
}

#[no_mangle]
pub unsafe extern "C" fn os_dma_map_v1(dev: Device, buf: Buffer, offset: usize,
                                       bytes: usize, direction: u32) -> Mapping {
    locked(|r| {
        let token = r.issued.checked_add(1)?;
        let slot = r.allocation(dev, buf)?;
        if slot.active.token != 0 || direction == 0 || direction & !slot.allowed != 0 ||
            bytes == 0 || bytes > buf.bytes || offset > buf.bytes - bytes ||
            offset & (slot.alignment - 1) != 0 {
            return None;
        }
        // The complete backing run was checked against the device's mask.
        let mapping = Mapping { bus: buf.cpu as u64 + offset as u64, token, bytes, direction, reserved: 0 };
        os_arch_dma_publish_v1();
        slot.active = mapping;
        r.issued = token;
        Some(mapping)
    }).unwrap_or(NO_MAP)
}

#[no_mangle]
pub unsafe extern "C" fn os_dma_unmap_v1(dev: Device, buf: Buffer, mapping: Mapping) -> bool {
    locked(|r| {
        let slot = r.allocation(dev, buf)?;
        if mapping.token == 0 || slot.active != mapping { return None; }
        os_arch_dma_collect_v1();
        slot.active = NO_MAP;
        Some(())
    }).is_some()
}
