// Only the VFS lock can lend or retire a snapshot. A page is live exactly
// while one or more of the eight handle slots pin it. No retained idle
// entries, mutable RAMFS aliases, owner changes or new handle namespace.
use super::{ramfs_page::{Key, Page, MAX_KEYS, MISS, PAGE}, HANDLES};
use super::vfs_read_abi::{FileStamp, FULL, IO, OK};

const _: () = assert!(HANDLES == MAX_KEYS);

unsafe extern "C" {
    fn os_vfs_provider_ramfs_cache_v1(
        path: *const u8, len: u32, dst: *mut u8, capacity: u32,
        known: *const Key, count: u32, out: *mut Key,
    ) -> i32;
}

struct Entry {
    page: Page,
    key: Key,
    owner: u64,
    pins: u8,
}

pub(super) struct Pages([Option<Entry>; HANDLES]);

// Not Copy or Clone. One pin per published large snapshot. The first
// token may close before any of its peers without moving the Page.
pub(super) struct Pin { index: usize, key: Key }

impl Pin {
    pub(super) fn size(&self) -> u32 { self.key.size }

    fn matches(&self, entry: &Entry, owner: u64) -> bool {
        entry.owner == owner && self.key == entry.key && entry.pins != 0
    }

    pub(super) fn bytes<'a>(&self, pages: &'a Pages, owner: u64) -> Result<&'a [u8], i32> {
        let entry = pages.0.get(self.index).and_then(Option::as_ref).ok_or(IO)?;
        if !self.matches(entry, owner) { return Err(IO); }
        entry.page.data().get(..self.key.size as usize).ok_or(IO)
    }

    pub(super) fn release(&self, pages: &mut Pages, owner: u64) -> Result<(), i32> {
        let cell = pages.0.get_mut(self.index).ok_or(IO)?;
        let entry = cell.as_mut().ok_or(IO)?;
        if !self.matches(entry, owner) { return Err(IO); }
        entry.pins -= 1;
        if entry.pins == 0 { *cell = None; } // Page::drop scrubs the frame.
        Ok(())
    }
}

impl Pages {
    pub(super) const EMPTY: Self = Self([const { None }; HANDLES]);

    // Only called after reserving a handle and validating the original
    // open, path and provider's large-file result. Cache failures cannot
    // override a prior error. No pin changes until the provider is released.
    pub(super) fn capture(&mut self, owner: u64, path: &[u8]) -> Result<Pin, i32> {
        let mut known = [Key::EMPTY; MAX_KEYS];
        let mut locations = [0u8; MAX_KEYS];
        let mut count = 0;
        let mut vacancy = None;
        for (index, cell) in self.0.iter().enumerate() {
            let Some(entry) = cell else { vacancy = Some(index); continue; };
            if entry.owner == owner && entry.key.stamp.valid() {
                *known.get_mut(count).ok_or(IO)? = entry.key;
                *locations.get_mut(count).ok_or(IO)? = index as u8;
                count += 1;
            }
        }
        let mut key = Key::EMPTY;
        if count != 0 {
            // The provider sees only this owner's candidates and checks
            // the complete current identity/revision/length at offset 0.
            let rc = unsafe { os_vfs_provider_ramfs_cache_v1(
                path.as_ptr(), path.len() as u32, core::ptr::null_mut(), 0,
                known.as_ptr(), count as u32, &mut key) };
            if rc == OK {
                if !key.stamp.valid() || !key.large() { return Err(IO); }
                let position = known.get(..count).ok_or(IO)?.iter()
                    .position(|candidate| *candidate == key).ok_or(IO)?;
                let index = *locations.get(position).ok_or(IO)? as usize;
                let entry = self.0.get_mut(index).and_then(Option::as_mut).ok_or(IO)?;
                let pin = Pin { index, key };
                if !pin.matches(entry, owner) || entry.pins as usize >= HANDLES { return Err(IO); }
                entry.pins += 1;
                return Ok(pin);
            }
            if rc != MISS { return Err(if rc < 0 { rc } else { IO }); }
        }

        let index = vacancy.ok_or(FULL)?;
        let cell = self.0.get_mut(index).ok_or(IO)?;
        let mut page = Page::allocate().ok_or(FULL)?;
        // Fill and stamp this new page in one RAMFS operation. The path
        // may have changed since comparison; never splice in older bytes.
        key = Key::EMPTY;
        let rc = unsafe { os_vfs_provider_ramfs_cache_v1(
            path.as_ptr(), path.len() as u32, page.data_mut().as_mut_ptr(), PAGE as u32,
            core::ptr::null(), 0, &mut key) };
        if rc != OK { return Err(if rc < 0 { rc } else { IO }); }
        // Only the old, unstamped page provider can return an empty stamp.
        if !key.large() || !(key.stamp.valid() || key.stamp == FileStamp::EMPTY) { return Err(IO); }
        *cell = Some(Entry { owner, page, key, pins: 1 });
        Ok(Pin { index, key })
    }
}
