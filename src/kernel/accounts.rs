#![no_std]
use core::{cell::UnsafeCell, ffi::c_void, mem::size_of};

const USERS: usize = 8;
const GROUPS: usize = 8;
const NAME: usize = 24;
const OK: u32 = 0;
const UNAVAILABLE: u32 = 1;
const VERSION: u32 = 2;
const INVALID: u32 = 3;
const STALE: u32 = 4;
const DUPLICATE: u32 = 5;
const NO_GROUP: u32 = 6;
const NOT_FOUND: u32 = 7;
const LIMIT: u32 = 8;

#[repr(C)]
#[derive(Clone, Copy)]
struct User { name: [u8; NAME], uid: u32, primary_gid: u32 }
#[repr(C)]
#[derive(Clone, Copy)]
struct Group { name: [u8; NAME], gid: u32, reserved: u32 }
const EMPTY_USER: User = User { name: [0; NAME], uid: 0, primary_gid: 0 };
const EMPTY_GROUP: Group = Group { name: [0; NAME], gid: 0, reserved: 0 };
#[repr(C)]
struct Rows { accounts: u32, groups: u32, users: [User; USERS], group: [Group; GROUPS] }
const EMPTY: Rows = Rows { accounts: 0, groups: 0, users: [EMPTY_USER; USERS], group: [EMPTY_GROUP; GROUPS] };

#[repr(C)]
pub struct Proposal { version: u32, size: u32, expected: u64, rows: Rows }
#[repr(C)]
#[derive(Default)]
pub struct Head { generation: u64, status: u32, accounts: u32, groups: u32, reserved: u32 }
#[repr(C)]
pub struct Query { generation: u64, kind: u32, id: u32, name: [u8; NAME] }
#[repr(C)]
#[derive(Default)]
pub struct Entry {
    generation: u64, status: u32, kind: u32, id: u32, primary_gid: u32, name: [u8; NAME]
}
const _: () = assert!(size_of::<Proposal>() == 536 && size_of::<Head>() == 24 &&
                     size_of::<Query>() == 40 && size_of::<Entry>() == 48);

struct Store { issued: u64, generation: u64, rows: Rows }
struct Bsp(UnsafeCell<Store>);
// SAFETY: only the cooperative BSP service accesses this value. No calls
// that can dispatch or reenter while it is borrowed; not reachable from IRQs.
unsafe impl Sync for Bsp {}
static STATE: Bsp = Bsp(UnsafeCell::new(Store { issued: 0, generation: 0, rows: EMPTY }));
extern "C" { fn os_scheduler_service_context_v1() -> bool; }

// Fixed-size comparisons compile without a hosted libc memcmp import.
fn equal_name(a: &[u8; NAME], b: &[u8; NAME]) -> bool {
    a.iter().zip(b).fold(0u8, |unequal, (&x, &y)| unequal | (x ^ y)) == 0
}
fn empty_name(a: &[u8; NAME]) -> bool { a.iter().fold(0u8, |any, &x| any | x) == 0 }

fn valid_id(id: u32) -> bool { id != 0 && id != u32::MAX }

fn valid_name(s: &[u8; NAME]) -> bool {
    let Some((&first, tail)) = s.split_first() else { return false; };
    if !first.is_ascii_lowercase() { return false; }
    let mut end = false;
    for &x in tail {
        match x {
            0 => end = true,
            b'a'..=b'z' | b'0'..=b'9' | b'_' | b'-' if !end => (),
            _ => return false,
        }
    }
    end
}
impl Rows {
    fn validate(&self) -> Result<(), u32> {
        let ng = self.groups as usize;
        let nu = self.accounts as usize;
        let groups = self.group.get(..ng).ok_or(LIMIT)?;
        let users = self.users.get(..nu).ok_or(LIMIT)?;
        if self.group.iter().skip(ng).any(|g| g.gid != 0 || g.reserved != 0 || !empty_name(&g.name)) ||
           self.users.iter().skip(nu).any(|u| u.uid != 0 || u.primary_gid != 0 || !empty_name(&u.name)) { return Err(INVALID); }
        for (i, group) in groups.iter().enumerate() {
            if !valid_id(group.gid) || group.reserved != 0 || !valid_name(&group.name) { return Err(INVALID); }
            if groups.iter().take(i).any(|g| g.gid == group.gid || equal_name(&g.name, &group.name)) { return Err(DUPLICATE); }
        }
        for (i, user) in users.iter().enumerate() {
            if !valid_id(user.uid) || !valid_id(user.primary_gid) || !valid_name(&user.name) { return Err(INVALID); }
            if users.iter().take(i).any(|u| u.uid == user.uid || equal_name(&u.name, &user.name)) { return Err(DUPLICATE); }
            if !groups.iter().any(|g| g.gid == user.primary_gid) { return Err(NO_GROUP); }
        }
        Ok(())
    }
}

impl Store {
    fn publish(&mut self, rows: Rows) -> Result<(), u32> {
        let generation = self.issued.checked_add(1).ok_or(LIMIT)?;
        self.rows = rows;
        self.issued = generation;
        self.generation = generation;
        Ok(())
    }
    fn replace(&mut self, p: Proposal) -> Result<(), u32> {
        if p.version != 1 { return Err(VERSION); }
        if p.size as usize != size_of::<Proposal>() { return Err(INVALID); }
        if p.expected != self.generation { return Err(STALE); }
        p.rows.validate()?;
        self.publish(p.rows)
    }
    fn lookup(&self, q: Query) -> Result<Entry, u32> {
        if q.generation != self.generation { return Err(STALE); }
        if q.id == 0 {
            if !valid_name(&q.name) { return Err(INVALID); }
        } else if !valid_id(q.id) || !empty_name(&q.name) { return Err(INVALID); }
        let matches = |id, name: &[u8; NAME]| if q.id == 0 { equal_name(&q.name, name) } else { q.id == id };
        let (id, primary_gid, name) = match q.kind {
            1 => {
                let u = self.rows.users.iter().take(self.rows.accounts as usize)
                    .find(|u| matches(u.uid, &u.name)).ok_or(NOT_FOUND)?;
                (u.uid, u.primary_gid, u.name)
            }
            2 => {
                let g = self.rows.group.iter().take(self.rows.groups as usize)
                    .find(|g| matches(g.gid, &g.name)).ok_or(NOT_FOUND)?;
                (g.gid, 0, g.name)
            }
            _ => return Err(INVALID),
        };
        Ok(Entry { generation: self.generation, status: OK, kind: q.kind, id, primary_gid, name })
    }
}

unsafe fn service<T>(f: impl FnOnce(&mut Store) -> Result<T, u32>) -> Result<T, u32> {
    if !os_scheduler_service_context_v1() { return Err(UNAVAILABLE); }
    let s = &mut *STATE.0.get();
    if s.generation == 0 { return Err(UNAVAILABLE); }
    f(s)
}

#[no_mangle]
pub unsafe extern "C" fn os_accounts_init_v1(_: *mut c_void, _: *const *const c_void, deps: usize) -> bool {
    if deps != 0 || !os_scheduler_service_context_v1() { return false; }
    let s = &mut *STATE.0.get();
    s.generation == 0 && s.publish(EMPTY).is_ok()
}

#[no_mangle]
pub unsafe extern "C" fn os_accounts_fini_v1(_: *mut c_void) {
    if os_scheduler_service_context_v1() {
        let s = &mut *STATE.0.get();
        s.rows = EMPTY;
        s.generation = 0;
    }
}

#[no_mangle]
pub unsafe extern "C" fn os_accounts_head_v1() -> Head {
    service(|s| Ok(Head { generation: s.generation, status: OK, accounts: s.rows.accounts,
        groups: s.rows.groups, reserved: 0 })).unwrap_or(Head { status: UNAVAILABLE, ..Head::default() })
}

#[no_mangle]
pub unsafe extern "C" fn os_accounts_replace_v1(p: Proposal) -> u32 {
    service(|s| s.replace(p)).err().unwrap_or(OK)
}

#[no_mangle]
pub unsafe extern "C" fn os_accounts_lookup_v1(q: Query) -> Entry {
    match service(|s| s.lookup(q)) {
        Ok(entry) => entry,
        Err(status) => Entry { status, ..Entry::default() },
    }
}

#[cfg(os_account_seed)]
#[path = "accounts/seed.rs"]
mod seed;
