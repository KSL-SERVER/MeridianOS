#![no_std]

// A deliberately small ELF64 profile for the first native x86-64 program.
// Little-endian fields, no section table, no interpreter or relocations.
use core::{mem::size_of, ptr};

#[path = "../../kernel/early_plan.rs"]
mod early_plan;
use early_plan::{Load, Plan, MAX_LOADS};
const MAX_BYTES: usize = 65536;
const PAGE: u64 = 4096;
// One experimental window beyond low RAM. Planning reserves nothing;
// never use a plan as proof that a process address range is available.
const BASE: u64 = 1 << 39;
const LIMIT: u64 = BASE + (16 << 20);

#[repr(C)]
struct Header {
    ident: u64,
    padding: u64,
    kind: u16,
    machine: u16,
    version: u32,
    entry: u64,
    phoff: u64,
    shoff: u64,
    flags: u32,
    ehsize: u16,
    phentsize: u16,
    phnum: u16,
    shentsize: u16,
    shnum: u16,
    shstrndx: u16,
}

#[repr(C)]
struct Program {
    kind: u32,
    flags: u32,
    offset: u64,
    address: u64,
    physical: u64,
    file: u64,
    memory: u64,
    align: u64,
}

const _: () = assert!(size_of::<Header>() == 64 && size_of::<Program>() == 56);
const _: () = assert!(size_of::<Load>() == 24 && size_of::<Plan>() == 208);
const EMPTY: Plan = Plan {
    entry: 0, count: 0, pages: 0,
    loads: [Load { address: 0, offset: 0, file_bytes: 0, memory_bytes: 0, flags: 0 }; MAX_LOADS],
};

// SAFETY: trusted kernel input is one readable, immutable span, never a
// user pointer. Unaligned reads only after bounding the entire table.
// No references or addresses into that span escape the call.
#[no_mangle]
pub unsafe extern "C" fn os_early_elf_plan_v1(data: *const u8, bytes: usize) -> Plan {
    if data.is_null() || bytes < size_of::<Header>() || bytes > MAX_BYTES
        || (data as usize).checked_add(bytes).is_none() {
        return EMPTY;
    }
    let h = ptr::read_unaligned(data.cast::<Header>());
    if h.ident != u64::from_le_bytes(*b"\x7fELF\x02\x01\x01\0") || h.padding != 0
        || h.kind != 2 || h.machine != 62 || h.version != 1 || h.flags != 0
        || h.ehsize != 64 || h.phoff != 64 || h.phentsize != 56
        || h.phnum == 0 || h.phnum as usize > MAX_LOADS || h.shoff != 0
        || h.shentsize != 0 || h.shnum != 0 || h.shstrndx != 0 {
        return EMPTY;
    }
    let table_end = h.phoff + h.phnum as u64 * 56;
    let size = bytes as u64;
    if table_end > size { return EMPTY; }

    let mut plan = EMPTY;
    let mut next_va = BASE;
    let mut file_end = 0;
    for (i, load) in plan.loads.iter_mut().take(h.phnum as usize).enumerate() {
        let ph = data.add(size_of::<Header>() + i * size_of::<Program>());
        let p = ptr::read_unaligned(ph.cast::<Program>());
        // Sorted, page-aligned PT_LOAD only. No shared VA pages or file
        // aliases. Subtract only after checking each corresponding start.
        if p.kind != 1 || !matches!(p.flags, 4 | 5 | 6) || p.physical != 0
            || p.align != PAGE || p.address % PAGE != 0 || p.offset % PAGE != 0
            || p.address < next_va || p.address >= LIMIT || p.memory == 0
            || p.memory > LIMIT - p.address || p.file > p.memory
            || p.offset < file_end || p.offset > size || p.file > size - p.offset
            || (i == 0 && (p.offset != 0 || p.file < table_end || p.flags == 6)) {
            return EMPTY;
        }
        if p.flags == 5 && h.entry >= p.address && h.entry - p.address < p.file
            && p.offset + (h.entry - p.address) >= table_end {
            plan.entry = h.entry;
        }
        let pages = p.memory.div_ceil(PAGE);
        next_va = p.address + pages * PAGE;
        file_end = p.offset + p.file;
        plan.pages += pages as u32;
        *load = Load {
            address: p.address,
            offset: p.offset as u32,
            file_bytes: p.file as u32,
            memory_bytes: p.memory as u32,
            flags: p.flags,
        };
    }
    if plan.entry == 0 || file_end != size { return EMPTY; }
    plan.count = h.phnum as u32;
    plan
}

// Safe host adapter for the deployment tool. Do not duplicate this
// architecture's ELF rules in the package parser or expose a load plan.
#[cfg(mrd_pinned_programs)]
pub fn deployment_program(data: &[u8]) -> bool {
    // SAFETY: the complete immutable slice remains live for this call.
    let plan = unsafe { os_early_elf_plan_v1(data.as_ptr(), data.len()) };
    plan.count != 0 && (1..=64).contains(&plan.pages)
}
