//! A deployment-only observation, never a lease, a mount or an issuer.
//! Validate a pre-approved Site against two actual controller bindings
//! and the installed inventory. No discovery by label, order or content.
use crate::{Guid, Report, Row, DISKS};
use crate::home_layout::{Drive, Partition, Site, ESP, LINUX};
use core::mem::{offset_of, size_of, MaybeUninit};

#[cfg(os_home_pair_entry)]
pub mod entry;

const VIRTIO: u8 = 1;
const RO: u32 = 16;
const FLUSH: u32 = 32;
// Read-only C projection. No raw PIO, DMA, controller or process handles.
#[repr(C)]
#[derive(Clone, Copy, PartialEq, Eq)]
struct Link {
    route: u64, identity: u64, io_generation: u64,
    epoch: u32, sectors: u32, capabilities: u32, reserved: u32,
}
#[repr(C)]
#[derive(PartialEq, Eq)]
struct Links { links: [Link; 2] }

#[repr(C)]
struct Disk {
    identity: u64, epoch: u32, sectors: u32,
    bus: u8, device: u8, function: u8, port: u8, transport: u8, reserved: [u8; 3],
}
#[repr(C)]
struct Inventory { gpt: Report, disks: [Disk; DISKS] }

const _: () = assert!(
    size_of::<Links>() == 80 && offset_of!(Link, capabilities) == 32 &&
    size_of::<Disk>() == 24 && offset_of!(Disk, transport) == 20 &&
    size_of::<Inventory>() == 1072 && offset_of!(Inventory, disks) == 976
);

extern "C" {
    fn os_disk_installed_pair_links_v1(out: *mut Links) -> bool;
    fn os_disk_installed_pair_inventory_v1(out: *mut Inventory) -> bool;
}

impl Link {
    fn matches(&self, d: &Drive) -> bool {
        self.route == d.route && self.identity == d.identity &&
            self.io_generation == d.io_generation && self.epoch == d.epoch &&
            self.sectors == d.sectors && d.sector_bytes == 512 && self.reserved == 0 &&
            self.capabilities == if d.read_only { RO } else { FLUSH }
    }

    fn current(&self, d: &Disk) -> bool {
        d.transport == VIRTIO && d.port == 0 && d.device < 32 && d.function < 8 &&
            d.reserved == [0; 3] && d.identity == self.identity &&
            d.epoch == self.epoch && d.sectors == self.sectors &&
            self.route == (0x10000 | u64::from(d.bus) << 8 |
                          u64::from(d.device) << 3 | u64::from(d.function))
    }
}

fn present(rows: &[Row], ordinal: u32, p: Partition, kind: Guid) -> bool {
    rows.iter().any(|r| r.ordinal == ordinal && r.number == p.slot && r.id == p.id &&
        r.kind == kind && r.first == u64::from(p.first) && r.sectors == u64::from(p.blocks) * 8)
}

impl Links {
    unsafe fn read() -> Option<Self> {
        let mut out = MaybeUninit::uninit();
        // SAFETY: caller serializes both queues. C only borrows its aligned
        // output, initializes all fields on success, and retains nothing.
        unsafe { os_disk_installed_pair_links_v1(out.as_mut_ptr()).then(|| out.assume_init()) }
    }

    fn order(&self, site: &Site) -> Option<(usize, usize)> {
        let f = &site.fence;
        let [a, b] = &self.links;
        if a.io_generation == b.io_generation { return None; }
        if a.matches(&f.system) && b.matches(&f.data) { Some((0, 1)) }
        else if b.matches(&f.system) && a.matches(&f.data) { Some((1, 0)) }
        else { None }
    }

    fn matches(&self, site: &Site, sample: &Inventory) -> bool {
        let Some((system, data)) = self.order(site) else { return false; };
        let f = &site.fence;
        let Some(home) = f.home else { return false; };
        let g = &sample.gpt;
        let Some(rows) = g.rows.get(..g.shown as usize) else { return false; };
        let (s, h) = (system as u32 + 1, data as u32 + 1);
        g.count == 2 && g.shown == g.total && rows.len() == 2 + usize::from(f.esp.is_some()) &&
            g.transport == [VIRTIO, VIRTIO, 0, 0] &&
            self.links.iter().zip(&sample.disks).all(|(l, d)| l.current(d)) &&
            g.disks.get(system) == Some(&f.system.disk) && g.disks.get(data) == Some(&f.data.disk) &&
            present(rows, s, f.root.partition, LINUX) && present(rows, h, home.partition, LINUX) &&
            f.esp.is_none_or(|e| present(rows, s, e, ESP))
    }
}

/// A single watch of the independently supplied boot-local bindings.
/// It exports no discovered values. A failed observation is terminal.
pub struct Watch<'a> { site: &'a Site, original: Links, lost: bool }

impl<'a> Watch<'a> {
    /// # Safety
    /// The trusted controller owner holds exclusive serialized BSP access
    /// to the installed inventory in interruptible thread context. Both
    /// devices are fixed; the Site is independent of these observations.
    pub unsafe fn begin(site: &'a Site) -> Option<Self> {
        let mut w = unsafe { Self::bind(site)? };
        unsafe { w.current() }.then_some(w)
    }

    // Private until the first successful full inventory sample.
    unsafe fn bind(site: &'a Site) -> Option<Self> {
        if !site.valid() { return None; }
        let original = unsafe { Links::read()? };
        original.order(site)?;
        Some(Self { site, original, lost: false })
    }

    /// # Safety
    /// Same BSP, ownership and non-reentrancy requirements as begin.
    /// A true result describes this sample only; it cannot certify a
    /// filesystem, physical separation, write authority or persistence.
    pub unsafe fn current(&mut self) -> bool {
        unsafe { self.sample(&mut MaybeUninit::uninit()) }
    }

    unsafe fn sample(&mut self, sample: &mut MaybeUninit<Inventory>) -> bool {
        if self.lost { return false; }
        self.lost = true;
        // SAFETY: synchronous driver, exclusive caller as above. Inventory
        // implements the installed C v1 layout, initialized on success.
        unsafe {
            if Links::read().as_ref() != Some(&self.original) ||
                !os_disk_installed_pair_inventory_v1(sample.as_mut_ptr()) ||
                !self.original.matches(self.site, sample.assume_init_ref()) ||
                Links::read().as_ref() != Some(&self.original) { return false; }
        }
        self.lost = false;
        true
    }
}
