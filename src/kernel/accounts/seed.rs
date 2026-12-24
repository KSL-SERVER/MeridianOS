// Decoder for explicitly selected, inert RAMFS catalogue data. No access
// to the live directory here: only the original replace operation commits.
use super::{Rows, INVALID, LIMIT, NAME, OK, VERSION};

const FORMAT: u32 = 0x102;
const MAX_BYTES: u32 = 1024;

fn number(input: &mut &[u8]) -> Result<u32, u32> {
    if !matches!(input.first(), Some(b'1'..=b'9')) { return Err(FORMAT); }
    let mut value = 0u32;
    while let Some((&b, tail)) = input.split_first() {
        *input = tail;
        if b == b':' { return Ok(value); }
        if !b.is_ascii_digit() { return Err(FORMAT); }
        value = value.checked_mul(10).and_then(|v| v.checked_add(u32::from(b - b'0')))
            .ok_or(FORMAT)?;
    }
    Err(FORMAT)
}

fn name(input: &[u8], dest: &mut [u8; NAME]) -> Result<(), u32> {
    // Reject even trailing NUL: the directory's zero padding must never
    // be confused with an extra byte supplied by a text record.
    if input.is_empty() || input.len() >= NAME || input.iter().any(|&b| b == 0 || b == b':') {
        return Err(FORMAT);
    }
    for (dst, &b) in dest.iter_mut().zip(input) { *dst = b; }
    Ok(())
}

// A short byte walk avoids importing a hosted memcmp in size builds.
fn after<'a>(mut bytes: &'a [u8], tag: &[u8]) -> Option<&'a [u8]> {
    for &expected in tag {
        let (&b, tail) = bytes.split_first()?;
        if b != expected { return None; }
        bytes = tail;
    }
    Some(bytes)
}

fn decode(text: &[u8], rows: &mut Rows) -> Result<(), u32> {
    let tagged = after(text, b"MRDP:").ok_or(FORMAT)?;
    let records = after(tagged, b"1\n").ok_or(VERSION)?;
    let [body @ .., b'\n', b'e', b'n', b'd', b'\n'] = records else { return Err(FORMAT); };
    for line in body.split(|&b| b == b'\n') {
        if let Some(mut rest) = after(line, b"group:") {
            let group = rows.group.get_mut(rows.groups as usize).ok_or(LIMIT)?;
            group.gid = number(&mut rest)?;
            name(rest, &mut group.name)?;
            rows.groups += 1;
        } else if let Some(mut rest) = after(line, b"user:") {
            let user = rows.users.get_mut(rows.accounts as usize).ok_or(LIMIT)?;
            user.uid = number(&mut rest)?;
            user.primary_gid = number(&mut rest)?;
            name(rest, &mut user.name)?;
            rows.accounts += 1;
        } else {
            return Err(FORMAT);
        }
    }
    // A missing primary group is rejected by Rows::validate at replacement.
    if rows.accounts == 0 { return Err(FORMAT); }
    Ok(())
}

/// # Safety
/// The adapter supplies a readable bounded snapshot and disjoint, aligned,
/// zero-initialized staging rows. It discards staging on every failure.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn os_accounts_seed_decode_v1(
    bytes: *const u8, len: u32, out: *mut Rows,
) -> u32 {
    if bytes.is_null() || out.is_null() || !out.is_aligned() { return INVALID; }
    if len > MAX_BYTES { return LIMIT; }
    let text = unsafe { core::slice::from_raw_parts(bytes, len as usize) };
    decode(text, unsafe { &mut *out }).err().unwrap_or(OK)
}
