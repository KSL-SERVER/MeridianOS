// Shared no_std lexer for the SDK lines example and the native Shell.
// No program lookup, file access or ambient environment.
use core::{mem, slice};
use super::{bytes_v1 as bytes, start_data_v1 as data, start_pack_v1 as pack};
use super::start_pack_v1::StartFieldV1 as Field;

const _: () = assert!(bytes::BYTES_ABI_V1 == 1);
const _: () = assert!(data::START_DATA_ABI_V1 == 1 && pack::START_PACK_ABI_V1 == 1);
const MAX: usize = data::START_BYTES_V1;
const INVALID: u32 = 1;
const SYNTAX: u32 = 2;
const LIMIT: u32 = 3;
const VARIABLES: u32 = 4;
const REPLACE: u32 = 1;
const APPEND: u32 = 2;

#[repr(C)]
#[derive(Default)]
struct Target {
    mode: u32,
    offset: u32,
    length: u32,
}

#[repr(C)]
#[derive(Default)]
pub struct Plan {
    status: u32,
    size: u32,
    target: Target,
}

#[repr(C)]
pub struct Workspace {
    block: [u8; MAX],
    words: [u8; MAX],
}
const _: () = assert!(mem::size_of::<Plan>() == 20 && mem::offset_of!(Plan, target) == 8);
const _: () = assert!(mem::size_of::<Workspace>() == 2 * MAX);

fn blank(c: u8) -> bool {
    matches!(c, b' ' | b'\t')
}

fn skip(mut tail: &[u8]) -> &[u8] {
    while let [b' ' | b'\t', rest @ ..] = tail {
        tail = rest;
    }
    tail
}

// The SDK example requires absolute paths. The Shell can also name a
// file relative to its session directory; neither spelling grants rights.
fn target(tail: &[u8], total: usize, shell: bool) -> Result<Target, u32> {
    let (mode, rest) = match tail {
        [b'>', b'>', b' ' | b'\t', rest @ ..] => (APPEND, rest),
        [b'>', b' ' | b'\t', rest @ ..] => (REPLACE, rest),
        _ => return Err(SYNTAX),
    };
    let path = skip(rest);
    let length = path.iter().take_while(|&&c| !blank(c)).count();
    let (name, extra) = path.split_at_checked(length).ok_or(SYNTAX)?;
    let components = match name.strip_prefix(b"/") {
        Some(path) => path,
        None if shell => name,
        None => return Err(SYNTAX),
    };
    for part in components.split(|&c| c == b'/') {
        if matches!(part, b"" | b"." | b"..")
            || !part.iter().all(|&c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'_' | b'-'))
        {
            return Err(SYNTAX);
        }
    }
    if !skip(extra).is_empty() {
        return Err(SYNTAX);
    }
    Ok(Target { mode, offset: (total - path.len()) as u32, length: length as u32 })
}

// The caller has consumed '$'. Never put the replacement back in the lexer.
fn expand<'a>(
    tail: &mut &[u8], env: &'a [u8], last: Option<&'a [u8]>,
) -> Result<&'a [u8], u32> {
    if let (Some(code), [b'?', rest @ ..]) = (last, *tail) {
        *tail = rest;
        return Ok(code);
    }
    if let [b'$', rest @ ..] = *tail {
        *tail = rest;
        return Ok(b"$");
    }
    let braced = tail.strip_prefix(b"{");
    let key = braced.unwrap_or(*tail);
    let length = key.iter().take_while(|&&c| c.is_ascii_alphanumeric() || c == b'_').count();
    let (name, rest) = key.split_at_checked(length).ok_or(SYNTAX)?;
    *tail = if braced.is_some() {
        rest.strip_prefix(b"}").ok_or(SYNTAX)?
    } else {
        rest
    };
    // The SDK checks the identifier, including the first byte and name limit.
    match data::environment(env, name) {
        Ok(value) => Ok(value),
        Err(data::START_MISSING_V1) => Ok(b""),
        Err(_) => Err(SYNTAX),
    }
}

fn word<'a>(
    tail: &mut &[u8],
    env: &[u8],
    storage: &'a mut [u8],
    last: Option<&[u8]>,
) -> Result<(&'a [u8], &'a mut [u8]), u32> {
    let mut quote = 0;
    let mut used = 0;
    while let Some((&byte, rest)) = tail.split_first() {
        let mut c = byte;
        *tail = rest;
        if quote == 0 {
            if blank(c) {
                break;
            }
            if matches!(c, b'\'' | b'"') {
                quote = c;
                continue;
            }
            if matches!(c, b'>' | b'<' | b'|' | b'&' | b';' | b'`') {
                return Err(SYNTAX);
            }
        } else if quote == c {
            quote = 0;
            continue;
        }
        if quote != b'\'' && c == b'$' {
            for &byte in expand(tail, env, last)? {
                *storage.get_mut(used).ok_or(LIMIT)? = byte;
                used += 1;
            }
            continue;
        }
        if quote != b'\'' && c == b'\\' {
            let (&next, rest) = tail.split_first().ok_or(SYNTAX)?;
            c = next;
            *tail = rest;
        }
        *storage.get_mut(used).ok_or(LIMIT)? = c;
        used += 1;
    }
    if quote != 0 {
        return Err(SYNTAX);
    }
    let (value, free) = storage.split_at_mut_checked(used).ok_or(LIMIT)?;
    Ok((value, free))
}

fn parse(
    mut tail: &[u8], vars: &[Field<'_>], ws: &mut Workspace, shell: bool, last: Option<&[u8]>,
) -> Result<Plan, u32> {
    if tail.iter().any(|&c| c.is_ascii_control() && c != b'\t') {
        return Err(SYNTAX);
    }
    // Validate all variables, even unreferenced ones, with the actual SDK.
    let env = pack::pack(&mut ws.block, &[], vars).map_err(|_| VARIABLES)?;
    let last = if shell { last } else { None };
    // Only an original whole comment line is blank. Never strip an
    // argument, part of a redirect, or a '#' supplied by expansion.
    if last.is_some() && skip(tail).starts_with(b"#") {
        tail = &[];
    }
    let total = tail.len();
    let mut args = [Field::new(&[]); data::START_ARGS_V1];
    let mut count = 0;
    let mut free = ws.words.as_mut_slice();
    let mut output = Target::default();
    loop {
        tail = skip(tail);
        if tail.is_empty() {
            break;
        }
        if tail.starts_with(b">") {
            output = target(tail, total, shell)?;
            break;
        }
        let slot = args.get_mut(count).ok_or(LIMIT)?;
        let (value, rest) = word(&mut tail, env, free, last)?;
        *slot = Field::new(value);
        free = rest;
        count += 1;
    }
    // Arguments now borrow only ws.words. Reuse the variable block for
    // the self-contained, length-checked result.
    let fields = args.get(..count).ok_or(LIMIT)?;
    // Builtins such as NAME=value must still work when the inherited
    // environment is full. The Shell packs vars with argv at spawn time.
    let exported = if shell { &[] } else { vars };
    let block = pack::pack(&mut ws.block, fields, exported).map_err(|_| LIMIT)?;
    Ok(Plan { status: 0, size: block.len() as u32, target: output })
}

/// # Safety
/// Input spans are stable and readable, the aligned field table follows
/// start_pack.h, and workspace is exclusive and disjoint.
pub unsafe fn parse_v1(
    tail: *const u8,
    length: usize,
    vars: *const Field<'_>,
    envc: usize,
    workspace: *mut Workspace,
    shell: bool,
) -> Plan {
    unsafe { parse_with_status_v1(tail, length, vars, envc, workspace, shell, None) }
}

/// # Safety
/// Same input and workspace contract as parse_v1. Only the Shell has a
/// completed command status; the SDK example retains its original grammar.
pub(super) unsafe fn parse_with_status_v1(
    tail: *const u8,
    length: usize,
    vars: *const Field<'_>,
    envc: usize,
    workspace: *mut Workspace,
    shell: bool,
    last: Option<&[u8]>,
) -> Plan {
    let fail = |status| Plan { status, ..Plan::default() };
    if workspace.is_null() {
        return fail(INVALID);
    }
    // The C caller need not preinitialize its scratch space.
    unsafe { bytes::meridian_memset_v1(workspace.cast(), 0, mem::size_of::<Workspace>()) };
    if (tail.is_null() && length != 0) || (vars.is_null() && envc != 0) {
        return fail(INVALID);
    }
    if length > MAX || envc > data::START_VARS_V1 {
        return fail(LIMIT);
    }
    // Even a zero-length Rust slice requires a non-null aligned pointer.
    let line = if length == 0 { &[] } else { unsafe { slice::from_raw_parts(tail, length) } };
    let fields = if envc == 0 { &[] } else { unsafe { slice::from_raw_parts(vars, envc) } };
    match parse(line, fields, unsafe { &mut *workspace }, shell, last) {
        Ok(plan) => {
            unsafe { bytes::meridian_memset_v1((*workspace).words.as_mut_ptr().cast(), 0, MAX) };
            plan
        }
        Err(status) => {
            unsafe { bytes::meridian_memset_v1(workspace.cast(), 0, mem::size_of::<Workspace>()) };
            fail(status)
        }
    }
}
