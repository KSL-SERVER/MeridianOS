// D-029: the fixed PE32+ layout of our x64 LLD build only. The offline
// producer and the installed kernel inspect the same headers. The
// shared locator reads no section data and keeps file offsets and RVAs distinct.
#![forbid(unsafe_code)]

use meridian_installed_root::SIZE;

const PAGE: usize = 4096;
const ALIGN: usize = 512;
const MAX_IMAGE: usize = 32 << 20;

fn word(data: &[u8], at: usize) -> usize {
    u16::from_le_bytes([data[at], data[at + 1]]) as usize
}

fn dword(data: &[u8], at: usize) -> usize {
    word(data, at) | (word(data, at + 2) << 16)
}

/// Return (file offset of the slot, RVA of the slot, required file extent).
/// The caller must check the extent against the offline file length and
/// validate memory residency separately before using an RVA.
pub fn locate(image: &[u8]) -> Option<(usize, usize, usize)> {
    let dos = image.get(..64)?;
    let pe = dword(dos, 60);
    if &dos[..2] != b"MZ" || !(64..=PAGE - 24).contains(&pe) { return None; }
    let coff = image.get(pe..pe + 24)?;
    let count = word(coff, 6);
    if &coff[..4] != b"PE\0\0" || word(coff, 4) != 0x8664 || !(1..=96).contains(&count) ||
       word(coff, 20) != 240 { return None; }

    let table = pe + 24 + 240;
    let opt = image.get(pe + 24..table)?;
    let span = dword(opt, 56);
    let headers = dword(opt, 60);
    if word(opt, 0) != 0x20b || word(opt, 68) != 10 || dword(opt, 32) != PAGE ||
       dword(opt, 36) != ALIGN || span > MAX_IMAGE || headers > PAGE ||
       headers % ALIGN != 0 || table + 40 * count > headers { return None; }

    // Check both spans before using a raw offset. Sections in this profile
    // occupy consecutive pages and consecutive file-aligned blocks. A
    // virtual-only tail (notably .data) never advances the file cursor.
    let mut file = headers;
    let mut rva = PAGE;
    let mut found = None;
    for row in image.get(table..table + 40 * count)?.chunks_exact(40) {
        let size = dword(row, 8);
        let raw = dword(row, 16);
        let offset = dword(row, 20);
        if size == 0 || size > span || dword(row, 12) != rva { return None; }
        let pages = size.div_ceil(PAGE) * PAGE;
        if raw > pages || raw % ALIGN != 0 || offset != (if raw == 0 { 0 } else { file }) ||
           rva + pages > span { return None; }
        if &row[..8] == b".mrdroot" {
            if found.is_some() || size != SIZE || raw != ALIGN ||
               dword(row, 36) != 0x4000_0040 { return None; }
            found = Some((file, rva));
        }
        file += raw;
        rva += pages;
    }
    if rva != span { return None; }
    // file starts at or below the first page, then advances by no more
    // than rva each time. The monotonically increasing end covers every
    // raw span; it need not include an optional offline overlay.
    let (offset, slot_rva) = found?;
    Some((offset, slot_rva, file))
}

// Only the strict offline ROOT request consumes section contents.
// Reuse the complete slot and PE layout checks before walking the same
// immutable rows. Match the resident .early profile in src/boot/pe.c,
// but use file offsets and exclude alignment padding, never an RVA.
#[cfg(mrd_offline_root)]
pub(super) fn embedded_early(image: &[u8]) -> Option<&[u8]> {
    let (_, _, end) = locate(image)?;
    let image = image.get(..end)?;
    let pe = dword(image, 60);
    let table = pe + 24 + word(image, pe + 20);
    let rows = image.get(table..table + 40 * word(image, pe + 6))?;
    let mut found = rows.chunks_exact(40).filter(|row| &row[..8] == b".early\0\0");
    let row = found.next()?;
    let bytes = dword(row, 8);
    if found.next().is_some() || bytes > 65536 || dword(row, 16) < bytes ||
        dword(row, 36) != 0x4000_0040 { return None; }
    let offset = dword(row, 20);
    image.get(offset..offset + bytes)
}
