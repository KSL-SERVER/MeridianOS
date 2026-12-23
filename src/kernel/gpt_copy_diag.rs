// Optional Live-only GPT observation. Share the PARTUUID parser's fixed
// profile and serialized scratch, never its publishing/lookup path.
use super::{crc32, crc32_extend, empty, guid, header, le32, le64, protective, valid,
            Header, Scratch, BUSY, WORK};
use core::{ffi::c_void, sync::atomic::Ordering};

type Read = unsafe extern "C" fn(*mut c_void, u32) -> *const [u8; 512];

#[repr(u32)]
pub enum Status { Ok, Invalid, Unavailable, Io = 4 }

#[repr(u32)]
#[derive(Clone, Copy)]
enum Pmbr { Unread, Protective, Absent, Invalid, Io }

#[repr(u32)]
#[derive(Clone, Copy, PartialEq)]
enum Side {
    Unchecked, Passed, Signature, Unsupported, HeaderCrc, HeaderFields,
    ArrayCrc, Entries, HeaderIo, ArrayIo,
}

impl Side {
    fn io(self) -> bool { matches!(self, Self::HeaderIo | Self::ArrayIo) }
    fn failed(self) -> bool {
        matches!(self, Self::Signature | Self::HeaderCrc | Self::HeaderFields |
                       Self::ArrayCrc | Self::Entries)
    }
}

#[repr(u32)]
enum Consistency { NotDecided, Agree, PrimaryOnly, BackupOnly, Disagree, NeitherPassed }

#[repr(C)]
pub struct Report { pmbr: Pmbr, primary: Side, backup: Side, consistency: Consistency }

impl Report {
    const EMPTY: Self = Self { pmbr: Pmbr::Unread, primary: Side::Unchecked,
                               backup: Side::Unchecked, consistency: Consistency::NotDecided };
}

const _: () = assert!(size_of::<Report>() == 16);

struct Disk { read: Read, context: *mut c_void }
impl Disk {
    fn sector(&mut self, lba: u32) -> Option<&[u8; 512]> {
        // SAFETY: caller supplies the synchronous contract; its loan is
        // bounded by this borrow, which ends before the next read.
        unsafe { (self.read)(self.context, lba).as_ref() }
    }
}

fn check_header(mut sector: [u8; 512], last: u32, backup: bool) -> Result<Header, Side> {
    if &sector[..8] != b"EFI PART" { return Err(Side::Signature); }
    let size = le32(&sector, 12).map_err(|_| Side::HeaderFields)?;
    if !(92..=512).contains(&size) { return Err(Side::HeaderFields); }
    if size != 92 || le32(&sector, 8).ok() != Some(0x10000) { return Err(Side::Unsupported); }
    let stored = le32(&sector, 16).map_err(|_| Side::HeaderFields)?;
    sector[16..20].fill(0);
    if crc32(&sector[..92]) != stored { return Err(Side::HeaderCrc); }
    sector[16..20].copy_from_slice(&stored.to_le_bytes());

    let here = if backup { last } else { 1 };
    let peer = if backup { 1 } else { last };
    if le64(&sector, 24).ok() != Some(u64::from(here)) || le64(&sector, 32).ok() != Some(u64::from(peer)) {
        return Err(Side::HeaderFields);
    }
    let table = le64(&sector, 72).map_err(|_| Side::HeaderFields)?;
    if table <= 1 || table >= u64::from(last) { return Err(Side::HeaderFields); }
    if table != u64::from(if backup { last - 32 } else { 2 }) ||
        le32(&sector, 80).ok() != Some(128) || le32(&sector, 84).ok() != Some(128) {
        return Err(Side::Unsupported);
    }
    header(sector, last, backup).map_err(|_| Side::HeaderFields)
}

fn entry(p: &[u8], h: &Header, work: &mut Scratch, used: &mut usize) -> Option<()> {
    if empty(p) { return Some(()); }
    let kind = guid(p, 0).ok()?;
    let id = guid(p, 16).ok()?;
    let first = le64(p, 32).ok()?;
    let last = le64(p, 40).ok()?;
    if !valid(kind) || !valid(id) || id == h.id ||
        le64(p, 48).ok()? & 0x0000_ffff_ffff_fff8 != 0 ||
        first < h.first || first > last || last > h.last ||
        work.ranges.iter().take(*used).any(|&(a, b)| first <= b && a <= last) ||
        work.ids.iter().take(*used).any(|&other| id == other) { return None; }
    *work.ranges.get_mut(*used)? = (first, last);
    *work.ids.get_mut(*used)? = id;
    *used += 1;
    Some(())
}

fn check_side(disk: &mut Disk, last: u32, backup: bool, work: &mut Scratch, same: &mut bool)
    -> Result<Header, Side>
{
    let here = if backup { last } else { 1 };
    let start = if backup { last - 32 } else { 2 };
    let h = check_header(*disk.sector(here).ok_or(Side::HeaderIo)?, last, backup)?;
    let mut crc = u32::MAX;
    let mut semantic = true;
    let mut used = 0;
    for offset in 0..32u32 {
        let sector = disk.sector(start + offset).ok_or(Side::ArrayIo)?;
        crc = crc32_extend(crc, sector);
        let i = (offset as usize) * 512;
        // Both indices are bounded by the fixed 32-sector profile.
        let saved = work.primary.get_mut(i..i + 512).ok_or(Side::HeaderFields)?;
        if backup {
            if *same { *same = saved.iter().zip(sector).all(|(a, b)| a == b); }
        } else {
            saved.copy_from_slice(sector);
        }
        if semantic {
            for p in sector.chunks_exact(128) {
                if entry(p, &h, work, &mut used).is_none() {
                    semantic = false;
                    break;
                }
            }
        }
    }
    if !crc != h.checksum { return Err(Side::ArrayCrc); }
    if !semantic { return Err(Side::Entries); }
    Ok(h)
}

fn observe(disk: &mut Disk, last: u32, work: &mut Scratch, out: &mut Report) -> Status {
    let Some(mbr) = disk.sector(0) else {
        out.pmbr = Pmbr::Io;
        return Status::Io;
    };
    out.pmbr = match protective(mbr, last) {
        Ok(true) => Pmbr::Protective,
        Ok(false) => return { out.pmbr = Pmbr::Absent; Status::Ok },
        Err(_) => return { out.pmbr = Pmbr::Invalid; Status::Ok },
    };
    let mut same = false;
    let first = check_side(disk, last, false, work, &mut same);
    out.primary = first.as_ref().map(|_| Side::Passed).unwrap_or_else(|s| *s);
    if out.primary.io() {
        *out = Report { primary: out.primary, ..Report::EMPTY };
        return Status::Io;
    }

    same = first.is_ok();
    let second = check_side(disk, last, true, work, &mut same);
    out.backup = second.as_ref().map(|_| Side::Passed).unwrap_or_else(|s| *s);
    if out.backup.io() {
        // Preserve the failed stage, not any purported peer certification:
        // the transport may have stopped and cannot attest the endpoint.
        *out = Report { backup: out.backup, ..Report::EMPTY };
        return Status::Io;
    }

    out.consistency = match (first, second) {
        (Ok(a), Ok(b)) => if same && a == b { Consistency::Agree } else { Consistency::Disagree },
        (Ok(_), Err(b)) if b.failed() => Consistency::PrimaryOnly,
        (Err(a), Ok(_)) if a.failed() => Consistency::BackupOnly,
        (Err(a), Err(b)) if a.failed() && b.failed() => Consistency::NeitherPassed,
        _ => Consistency::NotDecided,
    };
    Status::Ok
}

/// # Safety
/// Output is a distinct kernel object; read lends up to one full sector.
#[no_mangle]
pub unsafe extern "C" fn os_gpt_copy_scan_v1(sectors: u32, read: Option<Read>,
                                               context: *mut c_void, out: *mut Report) -> Status {
    if out.is_null() || !out.is_aligned() { return Status::Invalid; }
    out.write(Report::EMPTY);
    let Some(read) = read else { return Status::Invalid; };
    if sectors < 68 { return Status::Invalid; }
    if BUSY.compare_exchange(false, true, Ordering::Acquire, Ordering::Relaxed).is_err() {
        return Status::Unavailable;
    }
    // Only this call holds the same scratch reservation as PARTUUID.
    let mut disk = Disk { read, context };
    let result = observe(&mut disk, sectors - 1, &mut *WORK.0.get(), &mut *out);
    BUSY.store(false, Ordering::Release);
    result
}
