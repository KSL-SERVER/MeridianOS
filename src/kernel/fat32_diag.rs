#![no_std]

// Independent Live diagnostic, not the writable DATA state machine.
mod fat32_lfn;
use core::{ffi::c_void, ptr, slice};
use fat32_lfn::{display_name, DisplayName, DISPLAY_BYTES};

const OK: i32 = 0;
const INVALID: i32 = -1;
const IDENTITY: i32 = -3;
const UNSUPPORTED: i32 = -4;
const CORRUPT: i32 = -5;
const IO: i32 = -6;
const RANGE: i32 = -7;
const ROOT: u32 = 2;
const END: u32 = 0x0fff_fff8;
const MASK: u32 = 0x0fff_ffff;
const SECTOR: usize = 512;
const ROWS: usize = SECTOR / 32;
const MAX_SECTORS: u32 = 1_048_576; // bounded to 512 MiB
type Sector = [u8; SECTOR];

#[repr(C)]
pub struct View {
    ctx: *mut c_void,
    read: Option<unsafe extern "C" fn(*mut c_void, u32) -> *const u8>,
    sectors: u32,
}
#[repr(C)]
struct Row {
    name_len: u16,
    slot: u8,
    kind: u8,
    spelling: u8,
    short_raw: [u8; 11],
    name: [u8; DISPLAY_BYTES],
    reserved: u8,
}
#[repr(C)]
pub struct Snapshot {
    count: u32,
    serial: u32,
    rows: [Row; ROWS],
}

fn get(s: &[u8], i: usize) -> u8 { s.get(i).copied().unwrap_or(0) }
fn le16(s: &[u8], off: usize) -> u16 { u16::from_le_bytes([get(s, off), get(s, off + 1)]) }
fn le32(s: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([get(s, off), get(s, off + 1), get(s, off + 2), get(s, off + 3)])
}
fn exact(a: &[u8; SECTOR], b: &[u8; SECTOR]) -> bool {
    a.iter().zip(b).all(|(a,b)| a == b)
}
fn read_into(v: &View, lba: u32, out: &mut Sector) -> Result<(), i32> {
    if lba >= v.sectors { return Err(CORRUPT); }
    let data = unsafe { v.read.ok_or(INVALID)?(v.ctx, lba) };
    if data.is_null() { return Err(IO); }
    unsafe { ptr::copy_nonoverlapping(data, out.as_mut_ptr(), SECTOR); }
    Ok(())
}

struct Layout { reserved: u32, fat: u32, data: u32, end_cluster: u32, backup: u32 }
impl Layout {
    fn decode(boot: &Sector, sectors: u32, serial: u32) -> Result<Self, i32> {
        let reserved = u32::from(le16(boot, 14));
        let fat = le32(boot, 36);
        let backup = u32::from(le16(boot, 50));
        let info = u32::from(le16(boot, 48));
        if !matches!(boot[0], 0xeb | 0xe9) || le16(boot, 510) != 0xaa55
            || le16(boot, 11) != 512 || boot[13] != 1 || boot[16] != 2
            || le16(boot, 17) != 0 || le16(boot, 19) != 0 || boot[21] != 0xf8
            || le16(boot, 22) != 0 || le32(boot, 32) != sectors
            || le16(boot, 40) != 0 || le16(boot, 42) != 0 || le32(boot, 44) != ROOT
            || boot[66] != 0x29 || fat == 0 || reserved < 8 || backup <= 1
            || backup >= reserved || info == 0 || info >= reserved || info == backup {
            return Err(UNSUPPORTED);
        }
        if le32(boot, 67) != serial { return Err(IDENTITY); }
        let data = fat.checked_mul(2).and_then(|f| f.checked_add(reserved)).ok_or(CORRUPT)?;
        let clusters = sectors.checked_sub(data).ok_or(CORRUPT)?;
        if clusters < 65525 || fat.checked_mul(128).ok_or(CORRUPT)? < clusters + ROOT {
            return Err(CORRUPT);
        }
        Ok(Self {reserved, fat, data, end_cluster: clusters + ROOT, backup})
    }
    fn cluster(&self, c: u32) -> bool { (ROOT..self.end_cluster).contains(&c) }
    fn fat_entry(&self, v: &View, c: u32, a: &mut Sector, b: &mut Sector) -> Result<u32, i32> {
        let sector = c / 128;
        if sector >= self.fat { return Err(CORRUPT); }
        let off = (c % 128) as usize * 4;
        read_into(v, self.reserved + sector, a)?;
        read_into(v, self.reserved + self.fat + sector, b)?;
        if !exact(a,b) || (sector == 0 && (le32(a,0) & MASK != END || le32(a,4) & MASK < END)) {
            return Err(CORRUPT);
        }
        Ok(le32(a,off) & MASK)
    }
}

fn capture(v: &View, serial: u32, out: &mut Snapshot) -> Result<(), i32> {
    if v.sectors > MAX_SECTORS || v.sectors < 65525 { return Err(UNSUPPORTED); }
    let mut boot = [0; SECTOR];
    let mut a = [0; SECTOR];
    let mut b = [0; SECTOR];
    read_into(v, 0, &mut boot)?;
    let layout = Layout::decode(&boot, v.sectors, serial)?;
    read_into(v, layout.backup, &mut a)?;
    if !exact(&boot, &a) { return Err(CORRUPT); }
    if layout.fat_entry(v, ROOT, &mut a, &mut b)? < END { return Err(UNSUPPORTED); }
    let mut dir = [0; SECTOR];
    read_into(v, layout.data, &mut dir)?;
    let mut owned = [0; ROWS];
    let mut count = 0;
    let mut label = false;
    let mut name_bytes = [0; DISPLAY_BYTES];
    for (slot, e) in dir.chunks_exact(32).enumerate() {
        match get(e, 0) { 0 => break, 0xe5 => continue, _ => {} }
        let attr = get(e, 11);
        if attr == 0x0f { continue; } // validated only by the paired-name parser
        let cluster = (u32::from(le16(e,20)) << 16) | u32::from(le16(e,26));
        let bytes = le32(e,28);
        if attr == 8 {
            if label || cluster != 0 || bytes != 0 ||
                !e.get(..11).is_some_and(|n| n.iter().all(|c| (0x20..=0x7e).contains(c))) {
                return Err(CORRUPT);
            }
            label = true;
            continue;
        }
        let folder = attr & 16 != 0;
        if attr & !0x37 != 0 || (folder && bytes != 0) { return Err(CORRUPT); }
        let (spelling, name) = match display_name(&dir, slot, &mut name_bytes).ok_or(UNSUPPORTED)? {
            DisplayName::Short(s) => (1, s),
            DisplayName::Long(s) => (2, s),
        };
        let short = e.get(..11).ok_or(CORRUPT)?;
        if out.rows.iter().take(count).any(|x| x.short_raw.iter().zip(short).all(|(a,b)| a == b)) {
            return Err(CORRUPT);
        }
        if folder || bytes != 0 {
            if cluster == ROOT || !layout.cluster(cluster) || owned.iter().take(count).any(|&c| c == cluster) {
                return Err(CORRUPT);
            }
            let n = layout.fat_entry(v, cluster, &mut a, &mut b)?;
            if n < END && (n == ROOT || n == cluster || !layout.cluster(n)) { return Err(CORRUPT); }
        } else if cluster != 0 { return Err(CORRUPT); }
        *owned.get_mut(count).ok_or(RANGE)? = cluster;
        let row = out.rows.get_mut(count).ok_or(RANGE)?;
        row.name_len = name.len() as u16;
        row.slot = slot as u8;
        row.kind = if folder {2} else {1};
        row.spelling = spelling;
        for (dst, &src) in row.name.iter_mut().zip(name) { *dst = src; }
        for (dst, &src) in row.short_raw.iter_mut().zip(short) { *dst = src; }
        count += 1;
    }
    // This detects specific metadata changes, not an atomic disk capture.
    read_into(v, layout.data, &mut a)?;
    read_into(v, 0, &mut b)?;
    if !exact(&dir,&a) || !exact(&boot,&b) { return Err(IDENTITY); }
    out.serial = serial;
    out.count = count as u32;
    Ok(())
}

/// # Safety
/// Valid, aligned unique output; the view and read-only borrowed sector
/// obey the C ABI. Callers retain exclusive access until return.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_diag_capture_v1(view: *const View, serial: u32,
                                                 out: *mut Snapshot) -> i32 {
    if out.is_null() || !out.is_aligned() { return INVALID; }
    unsafe { ptr::write_bytes(out, 0, 1); }
    if view.is_null() || !view.is_aligned() || serial == 0 { return INVALID; }
    match capture(unsafe { &*view }, serial, unsafe { &mut *out }) {
        Ok(()) => OK,
        Err(rc) => {
            unsafe { ptr::write_bytes(out, 0, 1); }
            rc
        }
    }
}

fn hex(n: u8) -> u8 { if n < 10 { b'0' + n } else { b'A' + n - 10 } }
fn plain(b: u8) -> bool { (0x20..=0x7e).contains(&b) && b != b'\\' }

/// # Safety
/// All claimed spans are valid and mutually non-overlapping. Supply an
/// immutable successful capture and exclusive dst/len for this call.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn os_fat32_diag_name_v1(snapshot: *const Snapshot, index: u32,
    format: u32, dst: *mut u8, cap: u32, len: *mut u32) -> i32 {
    if len.is_null() || !len.is_aligned() { return INVALID; }
    unsafe { len.write(0); }
    if cap as usize > 4 * DISPLAY_BYTES || (cap != 0 && dst.is_null()) { return INVALID; }
    let out = if cap == 0 { &mut [] } else { unsafe { slice::from_raw_parts_mut(dst, cap as usize) } };
    out.fill(0);
    if snapshot.is_null() || !snapshot.is_aligned() || !matches!(format, 1 | 2) { return INVALID; }
    let snapshot = unsafe { &*snapshot };
    if snapshot.serial == 0 || snapshot.count as usize > ROWS { return INVALID; }
    if index >= snapshot.count { return RANGE; }
    let Some(row) = snapshot.rows.get(index as usize) else { return INVALID; };
    let Some(name) = row.name.get(..row.name_len as usize) else { return INVALID; };
    if name.is_empty() { return INVALID; }
    let needed = if format == 1 { name.len() } else {
        name.iter().map(|&c| if plain(c) { 1 } else { 4 }).sum()
    };
    if needed > out.len() { return RANGE; }
    let mut dest = out.iter_mut();
    for &c in name {
        if format == 2 && !plain(c) {
            for (b,d) in [b'\\',b'x',hex(c >> 4),hex(c & 15)].into_iter().zip(&mut dest) { *d = b; }
        } else if let Some(d) = dest.next() { *d = c; }
    }
    unsafe { len.write(needed as u32); }
    OK
}
