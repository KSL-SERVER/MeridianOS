// Borrow a complete D-028 x86-64 record. Pair with meridian/native_args.h.
use super::{native_v1::Entry, start_data_v1 as start};
use core::mem::size_of;

/// Validated argument cursor. The entry is data, not authority.
pub struct Arguments<'a> {
    entry: &'a Entry,
    data: &'a [u8],
    rest: &'a [u8],
    argc: u16,
    envc: u16,
    index: u16,
}

impl<'a> Arguments<'a> {
    /// Exclude stack padding. Check all records, even unrequested variables,
    /// before returning any field. Check required handles separately.
    pub fn open(record: &'a [u8]) -> Option<Self> {
        let bytes = u32::try_from(record.len()).ok()?;
        let (header, data) = record.split_at_checked(size_of::<Entry>())?;
        if header.as_ptr() as usize & 15 != 0 {
            return None;
        }
        // SAFETY: exact size and alignment checked above. The repr(C) header
        // contains only integer fields, all bit patterns valid on x86-64.
        // The immutable record also keeps the entire data slice live for C.
        let entry = unsafe { &*header.as_ptr().cast::<Entry>() };
        if !entry.valid(bytes) {
            return None;
        }
        // SAFETY: C only reads this complete stable slice during the call.
        let first = unsafe { start::meridian_start_arg_v1(data.as_ptr(), data.len(), 0) };
        if first.status != start::START_OK_V1 || first.length == 0 {
            return None;
        }
        Some(Self {
            entry, data, rest: data.get(8..)?, argc: first.argc, envc: first.envc, index: 0,
        })
    }

    pub fn entry(&self) -> &'a Entry { self.entry }
    pub fn argc(&self) -> u16 { self.argc }
    pub fn envc(&self) -> u16 { self.envc }

    /// Use the regular whole-block lookup without advancing the cursor.
    pub fn environment(&self, name: &[u8]) -> Result<&'a [u8], u32> {
        start::environment(self.data, name)
    }
}

impl<'a> Iterator for Arguments<'a> {
    type Item = &'a [u8];

    /// Includes argv[0]. Empty arguments are Some(&[]), never end of input.
    fn next(&mut self) -> Option<Self::Item> {
        if self.index >= self.argc {
            return None;
        }
        let (word, tail) = self.rest.split_first_chunk::<2>()?;
        let (arg, rest) = tail.split_at_checked(u16::from_le_bytes(*word) as usize)?;
        self.rest = rest;
        self.index += 1;
        Some(arg)
    }
}
