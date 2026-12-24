#![no_std]

// The same bounded reader can be built without a heap or an operating system.
// A checksum detects damage. Only an exact match to *trusted* build inputs
// permits consumption; the file is never an authority on what to display.
pub const MAGIC: &[u8; 8] = b"MRDRES\0\0";
pub const HEADER: usize = 64;
pub const LIMIT: usize = 65536;
pub const LICENSE: usize = 4250;
pub const GLYPHS: u32 = 504;
pub const FONT_SIZE: usize = LICENSE + GLYPHS as usize * 34;
pub const MAX_MESSAGES: u32 = 512;

pub struct Catalog<'a> {
    pub font: &'a [u8],
    pub messages: &'a [u8],
    pub count: u32,
}

fn word(src: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(src.get(at..at.checked_add(4)?)?.try_into().ok()?))
}

fn entry<'a>(
    input: &'a [u8], index: usize, tag: &[u8; 4], offset: usize,
    trusted: &[u8], count: u32, checksum: fn(&[u8]) -> u32,
) -> Option<&'a [u8]> {
    let header = input.get(index..index.checked_add(20)?)?;
    let end = offset.checked_add(trusted.len())?;
    if header.get(..4)? != tag || word(header, 4)? as usize != offset ||
        word(header, 8)? as usize != trusted.len() || word(header, 12)? != count {
        return None;
    }
    let data = input.get(offset..end)?;
    if checksum(data) != word(header, 16)? || data != trusted { return None; }
    Some(data)
}

/// Decode the two exact contiguous records for this build. No paths, pointers,
/// executable flags, optional fields, trailing bytes or partial publication.
pub fn verify<'a>(
    input: &'a [u8], expected: Catalog<'_>, checksum: fn(&[u8]) -> u32,
) -> Option<Catalog<'a>> {
    let start = HEADER + FONT_SIZE;
    if !(HEADER..=LIMIT).contains(&input.len()) || input.get(..8)? != MAGIC ||
        input.get(8..12)? != [1, 0, HEADER as u8, 0] ||
        word(input, 12)? as usize != input.len() ||
        word(input, 16)? != 2 || word(input, 20)? != 0 ||
        expected.font.len() != FONT_SIZE ||
        !(1..=MAX_MESSAGES).contains(&expected.count) || expected.messages.is_empty() ||
        start.checked_add(expected.messages.len())? != input.len() {
        return None;
    }
    let font = entry(input, 24, b"FONT", HEADER, expected.font, GLYPHS, checksum)?;
    let messages = entry(input, 44, b"LANG", start, expected.messages, expected.count, checksum)?;
    Some(Catalog { font, messages, count: expected.count })
}
