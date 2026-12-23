// Read-only FAT long directory entry decoding, independent of mount policy.
// Format reference: Microsoft FAT Specification, "FAT Long Directory Entries".
const RECORD: usize = 32;
const UNITS_PER_RECORD: usize = 13;
const MAX_RECORDS: usize = 512 / RECORD - 1; // reserve the following short slot
const LAST: u8 = 0x40;
const LONG: u8 = 0x0f;
const OFFSETS: [usize; UNITS_PER_RECORD] = [1, 3, 5, 7, 9, 14, 16, 18, 20, 22, 24, 28, 30];

// A single-sector chain may represent 195 UTF-16 units, each at most three
// UTF-8 bytes on average (a surrogate pair is four bytes for two units).
pub(crate) const DISPLAY_BYTES: usize = MAX_RECORDS * UNITS_PER_RECORD * 3;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum DisplayName<'a> {
    Short(&'a [u8]),
    Long(&'a [u8]),
}

fn record(sector: &[u8; 512], slot: usize) -> Option<&[u8; RECORD]> {
    sector.chunks_exact(RECORD).nth(slot)?.try_into().ok()
}

fn short_chars(part: &[u8]) -> Option<&[u8]> {
    let end = part.iter().take_while(|&&c| c != b' ').count();
    let name = part.get(..end)?;
    let padding = part.get(end..)?;
    if !name.iter().all(|&c| matches!(c, b'A'..=b'Z' | b'0'..=b'9' |
        b'$' | b'%' | b'\'' | b'-' | b'_' | b'@' | b'~' | b'`' | b'!' |
        b'(' | b')' | b'{' | b'}' | b'^' | b'#' | b'&'))
        || !padding.iter().all(|&c| c == b' ') {
        return None;
    }
    Some(name)
}

fn short_name(short: &[u8; RECORD]) -> Option<(&[u8], &[u8])> {
    // Only ordinary files and directories, not labels or long-name slots.
    if short[11] & !0x37 != 0 || short[0] == 0xe5 { return None; }
    let stem = short_chars(&short[..8])?;
    if stem.is_empty() { return None; }
    Some((stem, short_chars(&short[8..11])?))
}

fn long_units(sector: &[u8; 512], slot: usize, short: &[u8; RECORD],
              units: &mut [u16; MAX_RECORDS * UNITS_PER_RECORD]) -> Option<usize> {
    let checksum = short[..11].iter()
        .fold(0u8, |sum, &byte| sum.rotate_right(1).wrapping_add(byte));
    // Walk back from the matching short entry, so ordinal 1 already
    // carries the first 13 code units. Never read past this input sector.
    for (i, dst) in units.chunks_exact_mut(UNITS_PER_RECORD).enumerate() {
        let e = record(sector, slot.checked_sub(i + 1)?)?;
        let ord = (i + 1) as u8;
        let last = e[0] == (ord | LAST);
        if (!last && e[0] != ord) || e[11] != LONG || e[12] != 0
            || e[13] != checksum || e[26] != 0 || e[27] != 0 {
            return None;
        }
        for (d, off) in dst.iter_mut().zip(OFFSETS) {
            let bytes = e.get(off..off + 2)?.try_into().ok()?;
            *d = u16::from_le_bytes(bytes);
        }
        let end = dst.iter().position(|&c| c == 0).unwrap_or(UNITS_PER_RECORD);
        if dst.iter().take(end).any(|&c| c == 0xffff) { return None; }
        if last {
            // An exact multiple of 13 has no terminator. Otherwise the
            // highest ordinal must add text, one NUL, then only 0xffff.
            if end == 0 || !dst.iter().skip(end + 1).all(|&c| c == 0xffff) {
                return None;
            }
            return Some(i * UNITS_PER_RECORD + end);
        }
        if end != UNITS_PER_RECORD { return None; }
    }
    None
}

fn decode_utf8(units: &[u16], out: &mut [u8; DISPLAY_BYTES]) -> Option<usize> {
    let mut used = 0;
    let mut last = ' ';
    for scalar in core::char::decode_utf16(units.iter().copied()) {
        let scalar = scalar.ok()?;
        if matches!(scalar as u32, 0..=31 | 127..=159) || matches!(scalar, '"' | '*' | '/' | ':' | '<' | '>' | '?' | '\\' | '|') {
            return None;
        }
        let mut bytes = [0; 4];
        let bytes = scalar.encode_utf8(&mut bytes).as_bytes();
        let end = used + bytes.len();
        for (dst, &byte) in out.get_mut(used..end)?.iter_mut().zip(bytes) { *dst = byte; }
        used = end;
        last = scalar;
    }
    if matches!(last, '.' | ' ') { return None; }
    Some(used)
}

/// Display a short entry and, if fully valid, its contiguous same-sector
/// LFN prefix. A missing/bad/unrepresentable prefix uses the legal ASCII
/// 8.3 spelling. An absent, unsupported or invalid short entry yields None.
/// Output storage is cleared, then contains exactly the selected UTF-8 bytes.
/// Neither form is a path, identity, access decision, or proof of ownership.
pub(crate) fn display_name<'a>(sector: &[u8; 512], slot: usize,
                                out: &'a mut [u8; DISPLAY_BYTES]) -> Option<DisplayName<'a>> {
    out.fill(0);
    if sector.chunks_exact(RECORD).take(slot).any(|e| e[0] == 0) { return None; }
    let short = record(sector, slot)?;
    let (stem, ext) = short_name(short)?;
    let mut units = [0; MAX_RECORDS * UNITS_PER_RECORD];
    if let Some(len) = long_units(sector, slot, short, &mut units)
        .and_then(|n| decode_utf8(units.get(..n)?, out)) {
        return out.get(..len).map(DisplayName::Long);
    }
    out.fill(0);
    let len = if ext.is_empty() { stem.len() } else {
        *out.get_mut(stem.len())? = b'.';
        let end = stem.len() + 1 + ext.len();
        for (dst, &byte) in out.get_mut(stem.len() + 1..end)?.iter_mut().zip(ext) { *dst = byte; }
        end
    };
    for (dst, &byte) in out.get_mut(..stem.len())?.iter_mut().zip(stem) { *dst = byte; }
    out.get(..len).map(DisplayName::Short)
}
