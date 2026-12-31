//! Private fixed-program handoff decoder. Only a successful request to the
//! protected kernel provider can supply provenance. Bytes alone, even if
//! well formed, neither create an Installed assignment nor enable READY.
use super::{Binding, Result, Unavailable};
use core::num::{NonZeroU32, NonZeroU64};
use first_account::{Deployment, HomeLocation, Mount, View, Volume};

pub const BYTES: usize = 184;

#[derive(Clone, Copy, Eq, PartialEq)]
pub struct Handoff {
    expected: Deployment,
    binding: Binding,
}

impl Handoff {
    pub fn expected(&self) -> Deployment { self.expected }

    pub fn binding(&self) -> Binding { self.binding }

    /// Parse only the authenticated channel's public metadata. The caller
    /// must separately check that the protected READ actually returned all
    /// bytes to this task and that the original authorization remains live.
    pub fn decode(bytes: &[u8], hz: NonZeroU32) -> Result<Self> {
        let b: &[u8; BYTES] = bytes.try_into().map_err(|_| Unavailable)?;
        if u16::from_le_bytes(field(b, 0)) != 1 ||
            u16::from_le_bytes(field(b, 2)) != BYTES as u16 ||
            u16::from_le_bytes(field(b, 4)) != 5 ||
            u32::from_le_bytes(field(b, 8)) != hz.get() ||
            field::<4>(b, 12) != [0; 4]
        {
            return Err(Unavailable);
        }
        let service = nonzero(b, 16)?;
        let terminal = nonzero(b, 24)?;
        let view = nonzero(b, 32)?;
        let root = nonzero(b, 40)?;
        let home = u64::from_le_bytes(field(b, 48));
        if !(view < root && root < terminal && terminal < service) { return Err(Unavailable); }
        let pinned_root = volume(b, 56);
        let current_root = Mount { volume: volume(b, 120), view_generation: view,
                                   mount_generation: root };
        let (expected_home, current_home) = match u16::from_le_bytes(field(b, 6)) {
            1 if home == 0 && field::<32>(b, 88) == [0; 32] &&
                    field::<32>(b, 152) == [0; 32] => (None, HomeLocation::InRoot),
            2 if root.get() < home && home < terminal.get() => {
                let mount_generation = NonZeroU64::new(home).ok_or(Unavailable)?;
                (Some(volume(b, 88)), HomeLocation::Mounted(Mount {
                    volume: volume(b, 152), view_generation: view, mount_generation,
                }))
            }
            _ => return Err(Unavailable),
        };
        let expected = Deployment { root: pinned_root, home: expected_home };
        let current = View { root: current_root, home: current_home };
        expected.validate(current).map_err(|_| Unavailable)?;
        Ok(Self { expected, binding: Binding { service, terminal, view: current, tick_hz: hz } })
    }
}

fn field<const N: usize>(bytes: &[u8; BYTES], at: usize) -> [u8; N] {
    let mut out = [0; N];
    out.copy_from_slice(&bytes[at..at + N]);
    out
}

fn nonzero(bytes: &[u8; BYTES], at: usize) -> Result<NonZeroU64> {
    NonZeroU64::new(u64::from_le_bytes(field(bytes, at))).ok_or(Unavailable)
}

fn volume(bytes: &[u8; BYTES], at: usize) -> Volume {
    Volume { partuuid: field(bytes, at), fs_uuid: field(bytes, at + 16) }
}
