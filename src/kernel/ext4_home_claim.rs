//! Shared HOME inode metadata. No I/O or authorization.
#![forbid(unsafe_code)]
use core::num::NonZeroU64;

// Standard trusted.meridian.home, inline on a 256-byte inode. One
// canonical entry only. No external value, hash, ACL or other xattrs.
// The in-inode value offset is relative to the first entry at byte 164.
pub(crate) fn set_claim(raw: &mut [u8], claim: NonZeroU64) {
    const KEY: &[u8] = b"meridian.home";
    raw[160..].fill(0);
    raw[160..164].copy_from_slice(&0xea020000u32.to_le_bytes());
    raw[164] = KEY.len() as u8;
    raw[165] = 4; // trusted.
    raw[166..168].copy_from_slice(&84u16.to_le_bytes());
    raw[172..176].copy_from_slice(&8u32.to_le_bytes());
    raw[180..180 + KEY.len()].copy_from_slice(KEY);
    raw[248..256].copy_from_slice(&claim.get().to_le_bytes());
}

pub(crate) fn inline_claim(raw: &[u8; 256]) -> Option<NonZeroU64> {
    let id = NonZeroU64::new(u64::from_le_bytes(raw[248..].try_into().ok()?))?;
    let mut canonical = [0; 256];
    set_claim(&mut canonical, id);
    crate::same_name(&raw[160..], &canonical[160..]).then_some(id)
}
