// Codec for inert RAMFS catalogue data. Only the original replace
// operation commits; the encoder just reads one live generation.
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

// The caller supplies the only staging buffer. No references to the
// catalogue or its physical row order escape the service call.
#[repr(C)]
#[derive(Default)]
pub(super) struct Encoded { generation: u64, status: u32, len: u32 }
const _: () = assert!(core::mem::size_of::<Encoded>() == 16);

// Bound the complete v1 text, including full-width IDs, names and LF.
const _: () = assert!(b"MRDP:1\nend\n".len()
    + super::GROUPS * (b"group:4294967294:\n".len() + NAME - 1)
    + super::USERS * (b"user:4294967294:4294967294:\n".len() + NAME - 1) <= MAX_BYTES as usize);

struct Writer<'a>(core::slice::IterMut<'a, u8>);

impl Writer<'_> {
    fn put(&mut self, b: u8) -> Result<(), u32> {
        *self.0.next().ok_or(LIMIT)? = b;
        Ok(())
    }

    fn text(&mut self, bytes: &[u8]) -> Result<(), u32> {
        for &b in bytes { self.put(b)?; }
        Ok(())
    }

    fn id(&mut self, mut n: u32) -> Result<(), u32> {
        let mut digits = [0u8; 10];
        for digit in digits.iter_mut().rev() {
            *digit = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 { break; }
        }
        for b in digits { if b != 0 { self.put(b)?; } }
        self.put(b':')
    }

    fn name(&mut self, bytes: &[u8; NAME]) -> Result<(), u32> {
        for &b in bytes {
            if b == 0 { return self.put(b'\n'); }
            self.put(b)?;
        }
        Err(INVALID)
    }
}

// Each namespace has at most eight validated rows with unique, nonzero
// IDs. Picking the next ID avoids a copy or an in-place sort of live data.
fn by_id<T>(rows: &[T], id: impl Fn(&T) -> u32,
            mut emit: impl FnMut(&T) -> Result<(), u32>) -> Result<(), u32> {
    let mut last = 0;
    for _ in rows {
        let row = rows.iter().filter(|r| id(r) > last).min_by_key(|r| id(r)).ok_or(INVALID)?;
        emit(row)?;
        last = id(row);
    }
    Ok(())
}

fn encode(rows: &Rows, dst: &mut [u8]) -> Result<u32, u32> {
    // The existing decoder requires a user, even for an otherwise valid catalogue.
    if rows.accounts == 0 { return Err(super::NOT_FOUND); }
    let capacity = dst.len();
    let mut w = Writer(dst.iter_mut());
    w.text(b"MRDP:1\n")?;
    let groups = rows.group.get(..rows.groups as usize).ok_or(LIMIT)?;
    by_id(groups, |g| g.gid, |g| {
        w.text(b"group:")?;
        w.id(g.gid)?;
        w.name(&g.name)
    })?;
    let users = rows.users.get(..rows.accounts as usize).ok_or(LIMIT)?;
    by_id(users, |u| u.uid, |u| {
        w.text(b"user:")?;
        w.id(u.uid)?;
        w.id(u.primary_gid)?;
        w.name(&u.name)
    })?;
    w.text(b"end\n")?;
    Ok((capacity - w.0.len()) as u32)
}

/// # Safety
/// The trusted serialized caller holds the module reference and supplies
/// a writable, exclusive kernel span disjoint from all provider storage.
#[unsafe(no_mangle)]
pub(super) unsafe extern "C" fn os_accounts_seed_encode_v1(
    expected: u64, bytes: *mut u8, capacity: u32,
) -> Encoded {
    if bytes.is_null() || capacity == 0 || capacity > MAX_BYTES {
        return Encoded { status: INVALID, ..Encoded::default() };
    }
    unsafe { core::ptr::write_bytes(bytes, 0, capacity as usize); }
    let dst = unsafe { core::slice::from_raw_parts_mut(bytes, capacity as usize) };
    let result = unsafe { super::service(|s| {
        if expected == 0 { return Err(INVALID); }
        if expected != s.generation { return Err(super::STALE); }
        encode(&s.rows, dst)
    }) };
    match result {
        Ok(len) => Encoded { generation: expected, status: OK, len },
        Err(status) => {
            dst.fill(0);
            Encoded { status, ..Encoded::default() }
        }
    }
}
