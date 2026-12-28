// One private PML4 branch. Image: 512 GiB .. +16 MiB; the following
// directory slot holds a small descending stack with both guards unmapped.
// Only the supervisor branches are shared with the kernel.
use core::ptr;
use super::{early_plan::Plan, os_panic, os_user_frame_alloc_v1, os_user_frame_free_v1,
            os_user_frame_owned_v1, Info, CONFLICT, IMAGE_PAGES, NO_MEMORY, STACK_PAGES,
            UNAVAILABLE, RANGE, LIMIT, PERMISSION, user_copy::{Buffer, COPY_BYTES}};

const PAGE: u64 = 4096;
const COUNT: usize = 512;
const BASE: u64 = 1 << 39;
const IMAGE_TABLES: usize = 8;
const TABLES: usize = IMAGE_TABLES + 1;
const STACK_TOP: u64 = BASE + (TABLES as u64 * COUNT as u64 - 1) * PAGE;
const STACK_LOW: u64 = STACK_TOP - STACK_PAGES as u64 * PAGE;
const ADDRESS: u64 = 0x000f_ffff_ffff_f000;
const PRESENT: u64 = 1;
const WRITE: u64 = 2;
const USER: u64 = 4;
const ACCESSED: u64 = 32;
const DIRTY: u64 = 64;
const NX: u64 = 1 << 63;
const BRANCH: u64 = PRESENT | WRITE | USER;
const _: () = assert!(STACK_PAGES + 2 <= COUNT && TABLES <= COUNT);

extern "C" {
    // Returns zero unless *the kernel* is current with NXE and WP active.
    fn os_arch_user_kernel_root_v1() -> u64;
    #[cfg(os_native_gate)]
    pub(super) fn os_x86_native_turn_v1(root: u64, state: &mut super::native_frame::Frame) -> u32;
}

#[derive(Clone, Copy)]
struct Leaf { va: u64, entry: u64 }

#[derive(Clone, Copy)]
struct Fragment { pa: u64, offset: usize, bytes: usize }
// Only the validated map creates a span and no runtime operation publishes
// it. Cap is less than one page, so at most two fragments suffice.
pub(super) struct CopySpan {
    fragments: [Fragment; 2],
}
impl CopySpan {
    // The caller validated a full message's writable span and the prefix
    // length before entry. Never write padding past the delivered prefix.
    #[cfg(any(os_native_handles, os_installed_init))]
    pub(super) unsafe fn write_message(&self, input: &[u8; 64],
                                       bytes: usize) {
        for f in &self.fragments {
            if f.offset >= bytes || f.bytes == 0 { continue; }
            let n = f.bytes.min(bytes - f.offset);
            ptr::copy_nonoverlapping(input.as_ptr().add(f.offset), f.pa as *mut u8, n);
        }
    }
    pub(super) unsafe fn read_into(&self, output: &mut Buffer) {
        for f in self.fragments.iter().filter(|f| f.bytes != 0) {
            ptr::copy_nonoverlapping(f.pa as *const u8, output.data.as_mut_ptr().add(f.offset), f.bytes);
        }
    }
    pub(super) unsafe fn write_from(&self, input: &Buffer) {
        for f in self.fragments.iter().filter(|f| f.bytes != 0) {
            ptr::copy_nonoverlapping(input.data.as_ptr().add(f.offset), f.pa as *mut u8, f.bytes);
        }
    }
}
const _: () = assert!(COPY_BYTES <= PAGE as usize);

// Kernel-only journal. No user byte, intermediate PTE or externally
// supplied pointer ever serves as the free list, even on partial failure.
pub(super) struct Map {
    root: u64, pdpt: u64, directory: u64, tables: [u64; TABLES],
    leaves: [Leaf; IMAGE_PAGES + STACK_PAGES],
}

unsafe fn read(frame: u64, index: usize) -> u64 {
    ptr::read_volatile((frame as *const u64).add(index))
}

unsafe fn write(frame: u64, index: usize, value: u64) {
    ptr::write_volatile((frame as *mut u64).add(index), value);
}

fn branch(frame: u64) -> u64 { if frame == 0 { 0 } else { frame | BRANCH } }

fn same(actual: u64, expected: u64, leaf: bool) -> bool {
    if expected == 0 { return actual == 0; }
    let dirty = if leaf && expected & WRITE != 0 { DIRTY } else { 0 };
    (actual ^ expected) & !(ACCESSED | dirty) == 0
}

unsafe fn allocate(table: bool) -> Result<u64, u32> {
    let frame = os_user_frame_alloc_v1(table);
    if frame == 0 { Err(NO_MEMORY) } else { Ok(frame) }
}

// Never merge a kernel mapping into the user branch. Even if lower-level
// permissions change, a supervisor-only top entry blocks all CPL3 access.
unsafe fn shared(kernel: u64, i: usize) -> Option<u64> {
    let value = read(kernel, i);
    if value == 0 { return Some(0); }
    if i == 1 || value & ADDRESS == 0 ||
        value & !(ADDRESS | ACCESSED) != (PRESENT | WRITE) { return None; }
    Some(value)
}

impl Map {
    pub(super) const fn empty() -> Self {
        Self { root: 0, pdpt: 0, directory: 0, tables: [0; TABLES],
               leaves: [Leaf { va: 0, entry: 0 }; IMAGE_PAGES + STACK_PAGES] }
    }

    fn frames(&self) -> impl Iterator<Item = (u64, bool)> + '_ {
        [self.root, self.pdpt, self.directory].into_iter()
            .chain(self.tables.iter().copied()).map(|pa| (pa, true))
            .chain(self.leaves.iter().map(|p| (p.entry & ADDRESS, false)))
            .filter(|&(pa, _)| pa != 0)
    }

    #[cfg(os_native_context)]
    pub(super) fn placement(&self, entry: u64) -> super::Placement {
        super::Placement { entry, top: STACK_TOP, pages: STACK_PAGES as u32, reserved: 0 }
    }

    // Only immediately after intact(). A saved RIP must be in an owned
    // executable, read-only leaf, RSP inside the checked guarded stack.
    #[cfg(os_native_gate)]
    pub(super) fn resume_root(&self, state: &super::native_frame::Frame) -> Option<u64> {
        if !(STACK_LOW..=STACK_TOP).contains(&state.rsp) { return None; }
        let page = state.rip & !(PAGE - 1);
        self.leaves.iter().any(|p| p.va == page &&
            p.entry & (NX | WRITE | USER | PRESENT) == USER | PRESENT).then_some(self.root)
    }

    pub(super) fn info(&self, entry: u64, loads: u32) -> Info {
        Info {
            root: self.root, entry, stack_top: STACK_TOP, loads,
            image_pages: (self.leaves.iter().filter(|p| p.entry != 0).count() - STACK_PAGES) as u32,
            stack_pages: STACK_PAGES as u32,
            table_pages: 3 + self.tables.iter().filter(|&&pa| pa != 0).count() as u32,
        }
    }

    unsafe fn page(&mut self, va: u64, flags: u32, data: *const u8, bytes: usize)
        -> Result<(), u32> {
        let access = match flags { 4 => NX, 5 => 0, 6 => WRITE | NX, _ => return Err(CONFLICT) };
        if va < BASE || va >= STACK_TOP || va % PAGE != 0 || bytes > PAGE as usize {
            return Err(CONFLICT);
        }
        let index = ((va - BASE) >> 21) as usize;
        if index == IMAGE_TABLES && (va < STACK_LOW || flags != 6 || bytes != 0) {
            return Err(CONFLICT);
        }
        let table = self.tables.get_mut(index).ok_or(CONFLICT)?;
        if *table == 0 {
            *table = allocate(true)?;
            write(self.directory, index, branch(*table));
        }
        let offset = (va / PAGE) as usize % COUNT;
        let leaf = self.leaves.iter_mut().find(|p| p.entry == 0).ok_or(CONFLICT)?;
        if read(*table, offset) != 0 { return Err(CONFLICT); }
        let pa = allocate(false)?;
        let entry = pa | PRESENT | USER | access;
        *leaf = Leaf { va, entry };
        // All frames arrive zeroed, including BSS, segment padding and stack.
        if bytes != 0 { ptr::copy_nonoverlapping(data, pa as *mut u8, bytes); }
        write(*table, offset, entry);
        Ok(())
    }

    pub(super) unsafe fn build(&mut self, data: *const u8, plan: &Plan) -> Result<(), u32> {
        let kernel = os_arch_user_kernel_root_v1();
        if kernel == 0 { return Err(UNAVAILABLE); }
        self.root = allocate(true)?;
        for i in 0..COUNT {
            write(self.root, i, shared(kernel, i).ok_or(CONFLICT)?);
        }
        self.pdpt = allocate(true)?;
        self.directory = allocate(true)?;
        write(self.root, 1, branch(self.pdpt));
        write(self.pdpt, 0, branch(self.directory));
        for load in plan.loads.iter().take(plan.count as usize) {
            let mut offset = 0;
            while offset < load.memory_bytes as u64 {
                let bytes = (load.file_bytes as u64).saturating_sub(offset).min(PAGE);
                let source = if bytes == 0 { data } else {
                    data.add(load.offset as usize + offset as usize)
                };
                self.page(load.address + offset, load.flags, source, bytes as usize)?;
                offset += PAGE;
            }
        }
        for i in 0..STACK_PAGES {
            self.page(STACK_LOW + i as u64 * PAGE, 6, data, 0)?;
        }
        if !self.intact() { return Err(CONFLICT); }
        Ok(())
    }

    // Preflight every owned frame, then all entries, including the unused
    // levels and both stack guards. Walk only known journal frame addresses.
    pub(super) unsafe fn intact(&self) -> bool {
        let kernel = os_arch_user_kernel_root_v1();
        if kernel == 0 || self.root == 0 || self.pdpt == 0 || self.directory == 0 ||
            !self.frames().all(|(pa, table)| os_user_frame_owned_v1(pa, table)) { return false; }
        for i in 0..COUNT {
            let Some(common) = shared(kernel, i) else { return false; };
            let top = if i == 1 { branch(self.pdpt) } else { common };
            let middle = if i == 0 { branch(self.directory) } else { 0 };
            let bottom = branch(self.tables.get(i).copied().unwrap_or(0));
            if !same(read(self.root, i), top, false) ||
                !same(read(self.pdpt, i), middle, false) ||
                !same(read(self.directory, i), bottom, false) { return false; }
        }
        // The ELF and stack leaves are sorted by VA. Match the next
        // journal entry only within the unvisited part of this table.
        // Leave unmatched entries pending: even a stale or duplicate VA
        // must not skip a volatile read or pass the final tail check.
        let mut leaves = self.leaves.iter().filter(|p| p.entry != 0);
        let mut next = leaves.next();
        for (i, &table) in self.tables.iter().enumerate() {
            if table == 0 { continue; }
            let base = BASE + (i * COUNT) as u64 * PAGE;
            let mut j = 0;
            loop {
                let (end, entry) = match next {
                    Some(p) if p.va % PAGE == 0 && p.va >= base + j as u64 * PAGE &&
                        p.va < base + COUNT as u64 * PAGE =>
                        (((p.va - base) / PAGE) as usize, p.entry),
                    _ => (COUNT, 0),
                };
                while j < end {
                    if read(table, j) != 0 { return false; }
                    j += 1;
                }
                if j == COUNT { break; }
                if !same(read(table, j), entry, true) { return false; }
                j += 1;
                next = leaves.next();
            }
        }
        next.is_none()
    }

    // Store::find has matched the owner/generation and checked the whole
    // private tree (including all U/S ancestors, actual PTEs and the
    // allocator frame types). Resolve only from that same private journal.
    pub(super) fn copy_span(&self, address: u64, bytes: usize, write: bool)
        -> Result<CopySpan, u32> {
        let mut fragments = [Fragment { pa: 0, offset: 0, bytes: 0 }; 2];
        if bytes > COPY_BYTES { return Err(LIMIT); }
        if bytes == 0 { return Ok(CopySpan { fragments }); }
        let end = address.checked_add(bytes as u64).ok_or(RANGE)?;
        if address < BASE || end > STACK_TOP { return Err(RANGE); }
        let mut va = address;
        for frag in &mut fragments {
            if va == end { break; }
            let page = va & !(PAGE - 1);
            let delta = va - page;
            let leaf = self.leaves.iter().find(|p| p.va == page && p.entry != 0).ok_or(RANGE)?;
            if leaf.entry & (PRESENT | USER) != PRESENT | USER ||
                (write && leaf.entry & WRITE == 0) { return Err(PERMISSION); }
            let len = (end - va).min(PAGE - delta);
            *frag = Fragment { pa: (leaf.entry & ADDRESS) + delta,
                               offset: (va - address) as usize, bytes: len as usize };
            va += len;
        }
        if va != end { return Err(RANGE); }
        Ok(CopySpan { fragments })
    }

    pub(super) unsafe fn discard(&mut self) {
        if self.root == 0 { return; }
        // Never reclaim an active root. No PCIDs, global user mappings or
        // remote CPUs. Clear the root before freeing any reachable frame.
        if os_arch_user_kernel_root_v1() == 0 ||
            !self.frames().all(|(pa, table)| os_user_frame_owned_v1(pa, table)) {
            os_panic(c"user space frame ownership".as_ptr());
        }
        for (pa, table) in self.frames() {
            if !os_user_frame_free_v1(pa, table) { os_panic(c"user space reclaim".as_ptr()); }
        }
        *self = Self::empty();
    }
}
