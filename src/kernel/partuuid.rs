#![no_std]

#[cfg(all(os_home_pair_reopen, any(not(os_home_pair_account), not(os_home_pair_admission))))]
compile_error!("saved HOME verification requires a pinned account and two-source admission");

#[cfg(all(os_home_pair_admission, not(os_home_pair_owner)))]
compile_error!("transport admission requires the single-use paired bootstrap");

#[cfg(all(os_home_pair_account, not(os_home_pair_owner)))]
compile_error!("locked account review requires the single-use paired bootstrap");

#[cfg(all(os_home_pair_owner, not(os_home_pair_system)))]
compile_error!("bootstrap ownership requires isolated paired system inspection");

#[cfg(all(os_home_pair_system, any(not(os_home_pair_entry), os_home_provider,
          os_installed_selection, os_installed_command, os_installed_broker,
          os_home_callbacks, os_installed_output, os_installed_authority)))]
compile_error!("paired system inspection requires the isolated read-only preflight");

// S3-DISK: bounded read-only GPT diagnostics. The Stage 2 menu's four
// visible rows and primary-only probe cannot establish global uniqueness.
use core::{cell::UnsafeCell, slice, sync::atomic::{AtomicBool, Ordering}};

#[cfg(any(os_home_provider, os_home_pair_entry))]
#[path = "home_provider/layout.rs"]
mod home_layout;
#[cfg(all(os_home_provider, any(os_gpt_copy_diag, os_installed_system)))]
compile_error!("HOME output provider requires a separate partition library");
#[cfg(all(os_home_provider, not(any(os_gpt_copy_diag, os_installed_system))))]
pub mod home_provider;
#[cfg(all(os_home_callbacks, not(os_home_provider)))]
compile_error!("HOME callbacks require the independent HOME provider");
#[cfg(all(os_home_callbacks, os_home_provider, not(any(os_gpt_copy_diag, os_installed_system))))]
pub mod home_callbacks;

#[cfg(os_gpt_copy_diag)]
mod gpt_copy_diag;

#[cfg(all(os_home_pair, any(not(any(os_home_provider, os_home_pair_entry)),
                              os_installed_selection, os_installed_broker)))]
compile_error!("dual-media HOME requires an isolated provider or preflight, never installed selection");

#[cfg(all(os_home_pair_entry, any(not(os_home_pair_watch), os_home_provider, os_home_callbacks,
                                  os_installed_system, os_installed_login_files, os_gpt_copy_diag)))]
compile_error!("dual-media preflight requires the isolated watch");
// Watch needs its own strict GPT scanner exported to the driver. The
// callback library deliberately does not export a C scanner.
#[cfg(all(os_home_pair_watch, os_home_callbacks))]
compile_error!("build HOME observation and the callback adapter as separate libraries");

#[cfg(all(os_home_pair_watch, not(os_home_pair)))]
compile_error!("transport observation requires the isolated dual-media HOME library");
#[cfg(all(os_home_pair_watch, os_home_pair, any(os_home_provider, os_home_pair_entry)))]
pub mod home_pair_watch;

const DISKS: usize = 4;
const ENTRIES: usize = 128;
const ROWS: usize = 16;
type Guid = [u8; 16];
type Read = unsafe extern "C" fn(u32, u32, u32) -> *const u8;

#[repr(u32)]
pub enum Status { Ok, Invalid, Missing, Conflict, BadTable, Incomplete }
use Status::{BadTable, Conflict, Incomplete, Invalid, Missing};

#[repr(C)]
#[derive(Clone, Copy)]
struct Row {
    first: u64, sectors: u64, ordinal: u32, number: u32,
    id: Guid, kind: Guid,
}

#[repr(C)]
pub struct Report {
    total: u32, shown: u32, count: u32, transport: [u8; DISKS],
    disks: [Guid; DISKS],
    rows: [Row; ROWS],
}

const _: () = assert!(size_of::<Row>() == 56 && size_of::<Report>() == 976);

// Keep the 16 KiB primary copy, all used IDs and current disk's intervals
// off the kernel stack. No allocation, recursion or wait for another scan.
struct Scratch {
    primary: [u8; ENTRIES * 128],
    ids: [Guid; DISKS * ENTRIES],
    ranges: [(u64, u64); ENTRIES],
}
struct Workspace(UnsafeCell<Scratch>);
// SAFETY: the only borrow is serialized by BUSY, including on callback reentry.
unsafe impl Sync for Workspace {}
static BUSY: AtomicBool = AtomicBool::new(false);
static WORK: Workspace = Workspace(UnsafeCell::new(Scratch {
    primary: [0; ENTRIES * 128],
    ids: [[0; 16]; DISKS * ENTRIES],
    ranges: [(0, 0); ENTRIES],
}));

fn valid(id: Guid) -> bool { id != [0; 16] && id != [0xff; 16] }

fn parse(text: &[u8]) -> Result<Guid, Status> {
    fn nibble(c: u8) -> Result<u8, Status> {
        match c {
            b'0'..=b'9' => Ok(c - b'0'),
            b'a'..=b'f' => Ok(c - b'a' + 10),
            b'A'..=b'F' => Ok(c - b'A' + 10),
            _ => Err(Invalid),
        }
    }
    let mut id = [0; 16];
    let mut input = text.iter().copied();
    for (i, byte) in id.iter_mut().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) && input.next() != Some(b'-') { return Err(Invalid); }
        *byte = nibble(input.next().ok_or(Invalid)?)? << 4 | nibble(input.next().ok_or(Invalid)?)?;
    }
    if input.next().is_some() || !valid(id) { return Err(Invalid); }
    Ok(id)
}

fn field<const N: usize>(bytes: &[u8], at: usize) -> Result<[u8; N], Status> {
    bytes.get(at..at + N).and_then(|v| v.try_into().ok()).ok_or(BadTable)
}

fn guid(bytes: &[u8], at: usize) -> Result<Guid, Status> {
    let mut id: Guid = field(bytes, at)?;
    id[..4].reverse();
    id[4..6].reverse();
    id[6..8].reverse();
    Ok(id)
}

fn le32(b: &[u8], at: usize) -> Result<u32, Status> { Ok(u32::from_le_bytes(field(b, at)?)) }
fn le64(b: &[u8], at: usize) -> Result<u64, Status> { Ok(u64::from_le_bytes(field(b, at)?)) }
fn empty(b: &[u8]) -> bool { b.iter().all(|&x| x == 0) }

// IEEE CRC-32 (not the Castagnoli polynomial used by x86 CRC32).
#[inline(always)]
const fn advance_byte(mut value: u32) -> u32 {
    let mut bits = 8;
    while bits != 0 {
        value = (value >> 1) ^ if value & 1 != 0 { 0xedb88320 } else { 0 };
        bits -= 1;
    }
    value
}

// Only the installed service broker repeats a complete GPT scan within
// each observation. Keep the 1 KiB read-only table out of ordinary / Live.
#[cfg(os_installed_broker)]
static GPT_CRC: [u32; 256] = {
    let mut table = [0; 256];
    let mut i = 0;
    while i < table.len() {
        table[i] = advance_byte(i as u32);
        i += 1;
    }
    table
};

#[inline(always)]
fn crc32_extend(mut crc: u32, bytes: &[u8]) -> u32 {
    for &b in bytes {
        let value = crc ^ u32::from(b);
        #[cfg(os_installed_broker)]
        { crc = (value >> 8) ^ GPT_CRC[value as u8 as usize]; }
        #[cfg(not(os_installed_broker))]
        { crc = advance_byte(value); }
    }
    crc
}

fn crc32(bytes: &[u8]) -> u32 { !crc32_extend(u32::MAX, bytes) }

struct Disk { index: u32, count: u32, read: Read }
impl Disk {
    // Borrow the transport's one staging buffer only until the next read.
    fn blocks<const N: usize>(&mut self, lba: u32) -> Result<&[u8; N], Status> {
        const { assert!(N == 512 || N == 128 * ENTRIES); }
        let blocks = (N / 512) as u32;
        if lba >= self.count || blocks > self.count - lba { return Err(BadTable); }
        // SAFETY: the provider returns N initialized bytes on success.
        unsafe { (self.read)(self.index, lba, blocks).cast::<[u8; N]>().as_ref().ok_or(Incomplete) }
    }
}

// Recognize only zero or a well-formed non-protective primary MBR as
// non-GPT. Never ignore a hybrid MBR or an orphan header at either end.
fn protective(mbr: &[u8; 512], last: u32) -> Result<bool, Status> {
    if empty(mbr) { return Ok(false); }
    if mbr[510] != 0x55 || mbr[511] != 0xaa { return Err(BadTable); }
    if mbr[450] == 0xee {
        if !empty(&mbr[444..447]) || mbr[447..450] != [0, 2, 0] || empty(&mbr[451..454]) ||
            le32(mbr, 454)? != 1 || le32(mbr, 458)? != last ||
            !empty(&mbr[462..510]) { return Err(BadTable); }
        return Ok(true);
    }
    let mut ranges = [(0u64, 0u64); 4];
    for (i, p) in mbr[446..510].chunks_exact(16).enumerate() {
        if empty(p) { continue; }
        let first = u64::from(le32(p, 8)?);
        let limit = first + u64::from(le32(p, 12)?);
        if !matches!(p[0], 0 | 0x80) || matches!(p[4], 0 | 0xee) || first == 0 ||
            limit <= first || limit > 1 + u64::from(last) ||
            ranges.iter().any(|&(a, b)| first < b && a < limit) { return Err(BadTable); }
        *ranges.get_mut(i).ok_or(BadTable)? = (first, limit);
    }
    Ok(false)
}

#[derive(PartialEq)]
struct Header { first: u64, last: u64, id: Guid, checksum: u32 }

fn header(mut h: [u8; 512], last: u32, backup: bool) -> Result<Header, Status> {
    let crc = le32(&h, 16)?;
    h[16..20].fill(0);
    let here = if backup { last } else { 1 };
    let peer = if backup { 1 } else { last };
    let table = if backup { last - 32 } else { 2 };
    let id = guid(&h, 56)?;
    let first = le64(&h, 40)?;
    let end = le64(&h, 48)?;
    if &h[..8] != b"EFI PART" || le32(&h, 8)? != 0x10000 || le32(&h, 12)? != 92 ||
        crc32(&h[..92]) != crc || le32(&h, 20)? != 0 || !empty(&h[92..]) ||
        le64(&h, 24)? != u64::from(here) || le64(&h, 32)? != u64::from(peer) ||
        !valid(id) || first < 34 || first > end || end > u64::from(last - 33) ||
        le64(&h, 72)? != u64::from(table) || le32(&h, 80)? != ENTRIES as u32 ||
        le32(&h, 84)? != 128 { return Err(BadTable); }
    Ok(Header { first, last: end, id, checksum: le32(&h, 88)? })
}

fn scan(capacities: &[u32], read: Read, key: Option<Guid>, out: &mut Report,
        work: &mut Scratch) -> Result<(), Status> {
    out.count = capacities.len() as u32;
    for (i, &count) in capacities.iter().enumerate() {
        if count < 68 { return Err(Incomplete); }
        let mut disk = Disk { index: i as u32, count, read };
        let last = count - 1;
        let gpt = protective(disk.blocks(0)?, last)?;
        let primary = *disk.blocks::<512>(1)?;
        let backup = *disk.blocks::<512>(last)?;
        if !gpt {
            if &primary[..8] == b"EFI PART" || &backup[..8] == b"EFI PART" { return Err(BadTable); }
            continue;
        }
        let h = header(primary, last, false)?;
        if h != header(backup, last, true)? { return Err(BadTable); }
        work.primary.copy_from_slice(disk.blocks::<{ ENTRIES * 128 }>(2)?);
        let other = disk.blocks::<{ ENTRIES * 128 }>(last - 32)?;
        if crc32(&work.primary) != h.checksum ||
            !work.primary.iter().zip(other).all(|(a, b)| a == b) { return Err(BadTable); }

        // A disk GUID is never an acceptable alias for a PARTUUID.
        if out.disks.contains(&h.id) || work.ids.iter().take(out.total as usize).any(|&x| x == h.id) {
            return Err(Conflict);
        }
        *out.disks.get_mut(i).ok_or(Incomplete)? = h.id;
        let mut used = 0;
        for (slot, p) in work.primary.chunks_exact(128).enumerate() {
            if empty(p) { continue; }
            let kind = guid(p, 0)?;
            let id = guid(p, 16)?;
            let first = le64(p, 32)?;
            let end = le64(p, 40)?;
            // Pair inventory v1 has no attribute field. Require zero on
            // disk in the isolated watch build, before projecting a row.
            #[cfg(os_home_pair_watch)]
            if le64(p, 48)? != 0 { return Err(BadTable); }
            // Attribute bits 3..47 are reserved by GPT 1.0.
            if !valid(kind) || !valid(id) || le64(p, 48)? & 0x0000_ffff_ffff_fff8 != 0 ||
                first < h.first || end > h.last || first > end ||
                work.ranges.iter().take(used).any(|&(a, b)| first <= b && a <= end) {
                return Err(BadTable);
            }
            if out.disks.contains(&id) || work.ids.iter().take(out.total as usize).any(|&x| x == id) {
                return Err(Conflict);
            }
            *work.ranges.get_mut(used).ok_or(Incomplete)? = (first, end);
            used += 1;
            *work.ids.get_mut(out.total as usize).ok_or(Incomplete)? = id;
            out.total += 1;
            if key.is_some_and(|k| k != id) { continue; }
            if let Some(row) = out.rows.get_mut(out.shown as usize) {
                *row = Row { first, sectors: end - first + 1, ordinal: i as u32 + 1,
                             number: slot as u32 + 1, id, kind };
                out.shown += 1;
            }
        }
    }
    if key.is_some() && out.shown == 0 { return Err(Missing); }
    Ok(())
}

/// # Safety
/// Inputs are distinct, live kernel buffers of the stated sizes. The
/// provider lends only initialized metadata, never a DMA mapping.
#[cfg_attr(not(os_home_callbacks), no_mangle)]
pub unsafe extern "C" fn os_partuuid_scan_v1(
    capacities: *const u32, count: u32, read: Option<Read>, key: *const u8, length: u32,
    out: *mut Report,
) -> Status {
    if out.is_null() || !out.is_aligned() { return Invalid; }
    out.write_bytes(0, 1);
    if count as usize > DISKS || capacities.is_null() || !capacities.is_aligned() {
        return Incomplete;
    }
    let Some(read) = read else { return Incomplete };
    let key = match (key.is_null(), length) {
        (true, 0) => None,
        (false, 36) => match parse(slice::from_raw_parts(key, 36)) {
            Ok(k) => Some(k),
            Err(e) => return e,
        },
        _ => return Invalid,
    };
    if BUSY.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        return Incomplete;
    }
    // SAFETY: only this call holds the scratch reservation. No staged row
    // survives a later error, including conflicts beyond the visible rows.
    let result = scan(slice::from_raw_parts(capacities, count as usize), read, key,
                      &mut *out, &mut *WORK.0.get());
    BUSY.store(false, Ordering::Release);
    match result {
        Ok(()) => Status::Ok,
        Err(e) => { out.write_bytes(0, 1); e }
    }
}

// The host-only fixed image verifier needs the same GPT decoders.
#[cfg(mrd_offline_root)]
#[path = "../resources/gpt_readback.rs"]
pub mod gpt_readback;
