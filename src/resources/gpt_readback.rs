// Host only. Independently decode the two complete copies with the
// normal reader, then require exactly the expected A or B rows.
#![forbid(unsafe_code)]
use super::*;

fn check(raw: &[u8], disk: Guid, esp: Guid, root: Guid, home: Option<Guid>) -> Result<(), Status> {
    let bytes = |lba: usize, n: usize| raw.get(lba * 512..(lba + n) * 512).ok_or(BadTable);
    let (length, last, backup, unused) = if home.is_some() {
        (201326592, 393215, 393183, 384)
    } else {
        (134217728, 262143, 262111, 256)
    };
    if raw.len() != length || !protective(&field(raw, 0)?, last)? { return Err(BadTable); }
    let primary = header(field(raw, 512)?, last, false)?;
    if primary != header(field(raw, last as usize * 512)?, last, true)? ||
        primary.id != disk || primary.first != 2048 || primary.last != backup as u64 - 1 { return Err(BadTable); }
    let table = bytes(2, 32)?;
    if crc32(table) != primary.checksum || table != bytes(backup, 32)? ||
        !empty(&table[unused..]) { return Err(BadTable); }
    let efi = parse(b"c12a7328-f81f-11d2-ba4b-00a0c93ec93b")?;
    let linux = parse(b"0fc63daf-8483-4772-8e79-3d69d8477de4")?;
    let ids = [Some(disk), Some(esp), Some(root), home];
    for (i, item) in ids.iter().enumerate() {
        if item.is_some_and(|id| !valid(id) || id == efi || id == linux || ids[..i].contains(item)) {
            return Err(BadTable);
        }
    }
    let rows = [
        (efi, esp, 2048, 129023, "Meridian OS"),
        (linux, root, 129024, 260095, "Meridian Root"),
    ].into_iter().chain(home.map(|id| (linux, id, 260096, 391167, "Meridian Home")));
    for (row, (kind, id, first, end, name)) in table.chunks_exact(128).zip(rows) {
        let label = row[56..].chunks_exact(2).map(|p| u16::from_le_bytes([p[0], p[1]]));
        if guid(row, 0)? != kind || guid(row, 16)? != id || le64(row, 32)? != first ||
            le64(row, 40)? != end || le64(row, 48)? != 0 ||
            !label.eq(name.encode_utf16().chain(core::iter::repeat(0)).take(36)) { return Err(BadTable); }
    }
    Ok(())
}

// Walk the one supported FAT32 tree and the cluster chain. The caller
// separately compares every byte, including all padding and unused slots.
fn efi(vol: &[u8], pe: &[u8]) -> Result<usize, Status> {
    if vol.len() != 126976 * 512 || vol[11..17] != [0, 2, 1, 32, 0, 2] ||
        le32(vol, 28)? != 2048 || le32(vol, 32)? != 126976 || le32(vol, 36)? != 1024 ||
        le32(vol, 44)? != 2 || vol[48..52] != [1, 0, 6, 0] || vol[510..512] != [85, 170] ||
        vol[..1024] != vol[6 * 512..8 * 512] { return Err(BadTable); }
    let fat = &vol[32 * 512..1056 * 512];
    if fat != &vol[1056 * 512..2080 * 512] || le32(fat, 0)? != 0x0ffffff8 ||
        le32(fat, 4)? != 0x0fffffff { return Err(BadTable); }
    // Derive the data region and file cluster from the checked BPB and
    // directory rows, not from the boot loader's proposed physical LBA.
    let reserved = u16::from_le_bytes(field(vol, 14)?);
    let data = usize::from(reserved) + usize::from(vol[16]) * le32(vol, 36)? as usize;
    let mut cluster = le32(vol, 44)? as usize;
    for (slot, name, kind, next, size) in [
        (0, b"EFI        ", 16, 3, 0),
        (2, b"BOOT       ", 16, 4, 0),
        (2, b"BOOTX64 EFI", 32, 5, pe.len()),
    ] {
        let at = (data + cluster - 2) * 512 + slot * 32;
        let row = &vol[at..at + 32];
        if &row[..11] != name || row[11] != kind || row[20..22] != [0, 0] ||
            row[26..28] != [next, 0] || le32(row, 28)? as usize != size ||
            le32(fat, cluster * 4)? != 0x0fffffff { return Err(BadTable); }
        cluster = usize::from(row[26]);
    }
    if !(512..=33554432).contains(&pe.len()) { return Err(BadTable); }
    let first = data + cluster - 2;
    for (i, chunk) in pe.chunks(512).enumerate() {
        let at = (data + cluster - 2) * 512;
        let last = i + 1 == pe.len().div_ceil(512);
        let next = if last { 0x0fffffff } else { (cluster + 1) as u32 };
        if vol.get(at..at + chunk.len()) != Some(chunk) || le32(fat, cluster * 4)? != next {
            return Err(BadTable);
        }
        cluster += 1;
    }
    Ok(first)
}

// Return the one contiguous extent only after verifying both GPT copies,
// the FAT mirrors, every link, the end of chain and the actual file bytes.
pub fn extent(raw: &[u8], disk: Guid, esp: Guid, root: Guid, home: Option<Guid>,
              pe: &[u8]) -> Option<(usize, usize)> {
    check(raw, disk, esp, root, home).ok()?;
    let start = usize::try_from(le64(raw, 1024 + 32).ok()?).ok()?;
    let end = usize::try_from(le64(raw, 1024 + 40).ok()?).ok()?.checked_add(1)?;
    let body = efi(raw.get(start.checked_mul(512)?..end.checked_mul(512)?)?, pe).ok()?;
    let first = start.checked_add(body)?;
    let count = pe.len().div_ceil(512);
    (first.checked_add(count)? <= end).then_some((first, count))
}

pub fn matches(raw: &[u8], disk: Guid, esp: Guid, root: Guid, home: Option<Guid>, pe: &[u8]) -> bool {
    extent(raw, disk, esp, root, home, pe).is_some()
}
