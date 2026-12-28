// Host only. Independently decode the two complete copies with the
// normal reader, then require exactly the two expected rows for layout A.
#![forbid(unsafe_code)]
use super::*;

fn check(raw: &[u8], disk: Guid, esp: Guid, root: Guid) -> Result<(), Status> {
    let bytes = |lba: usize, n: usize| raw.get(lba * 512..(lba + n) * 512).ok_or(BadTable);
    if raw.len() != 134217728 || !protective(&field(raw, 0)?, 262143)? ||
        !valid(esp) || !valid(root) || disk == esp || disk == root || esp == root { return Err(BadTable); }
    let primary = header(field(raw, 512)?, 262143, false)?;
    if primary != header(field(raw, 262143 * 512)?, 262143, true)? ||
        primary.id != disk || primary.first != 2048 || primary.last != 262110 { return Err(BadTable); }
    let table = bytes(2, 32)?;
    if crc32(table) != primary.checksum || table != bytes(262111, 32)? ||
        !empty(&table[256..]) { return Err(BadTable); }
    for (row, (kind, id, first, end)) in table.chunks_exact(128).zip([
        (b"c12a7328-f81f-11d2-ba4b-00a0c93ec93b", esp, 2048, 129023),
        (b"0fc63daf-8483-4772-8e79-3d69d8477de4", root, 129024, 260095),
    ]) {
        if guid(row, 0)? != parse(kind)? || guid(row, 16)? != id || le64(row, 32)? != first ||
            le64(row, 40)? != end || le64(row, 48)? != 0 { return Err(BadTable); }
    }
    Ok(())
}

// Walk the one supported FAT32 tree and the cluster chain. The caller
// separately compares every byte, including all padding and unused slots.
fn efi(vol: &[u8], pe: &[u8]) -> Result<(), Status> {
    if vol.len() != 126976 * 512 || vol[11..17] != [0, 2, 1, 32, 0, 2] ||
        le32(vol, 28)? != 2048 || le32(vol, 32)? != 126976 || le32(vol, 36)? != 1024 ||
        le32(vol, 44)? != 2 || vol[48..52] != [1, 0, 6, 0] || vol[510..512] != [85, 170] ||
        vol[..1024] != vol[6 * 512..8 * 512] { return Err(BadTable); }
    let fat = &vol[32 * 512..1056 * 512];
    if fat != &vol[1056 * 512..2080 * 512] || le32(fat, 0)? != 0x0ffffff8 ||
        le32(fat, 4)? != 0x0fffffff { return Err(BadTable); }
    let mut cluster = 2;
    for (slot, name, kind, next, size) in [
        (0, b"EFI        ", 16, 3, 0),
        (2, b"BOOT       ", 16, 4, 0),
        (2, b"BOOTX64 EFI", 32, 5, pe.len()),
    ] {
        let at = (2078 + cluster) * 512 + slot * 32;
        let row = &vol[at..at + 32];
        if &row[..11] != name || row[11] != kind || row[20..22] != [0, 0] ||
            row[26..28] != [next, 0] || le32(row, 28)? as usize != size ||
            le32(fat, cluster * 4)? != 0x0fffffff { return Err(BadTable); }
        cluster = usize::from(next);
    }
    if !(512..=33554432).contains(&pe.len()) { return Err(BadTable); }
    for (i, chunk) in pe.chunks(512).enumerate() {
        let at = (2078 + cluster) * 512;
        let last = i + 1 == pe.len().div_ceil(512);
        let next = if last { 0x0fffffff } else { (cluster + 1) as u32 };
        if vol.get(at..at + chunk.len()) != Some(chunk) || le32(fat, cluster * 4)? != next {
            return Err(BadTable);
        }
        cluster += 1;
    }
    Ok(())
}

pub fn matches(raw: &[u8], disk: Guid, esp: Guid, root: Guid, pe: &[u8]) -> bool {
    check(raw, disk, esp, root).is_ok() && efi(&raw[2048 * 512..129024 * 512], pe).is_ok()
}
