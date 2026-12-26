#![no_std]
#![forbid(unsafe_code)]

// D-029: the installed PE and its readers share bytes, not a Rust layout.
// This codec does not select media, verify a PE or confer trust on a record.
pub const SIZE: usize = 256;
pub const VERSION_BYTES: usize = 48;
const MAGIC: &[u8; 8] = b"MRDROOT\0";
const MACHINE: u16 = 0x8664;
const GPT_EXT4: u8 = 1;

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Artifact {
    pub bytes: u64,
    pub sha256: [u8; 32],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Volume {
    // Both in printed UUID order, including the first three GPT fields.
    pub partuuid: [u8; 16],
    pub fs_uuid: [u8; 16],
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Deployment {
    pub version: [u8; VERSION_BYTES],
    pub kernel: Artifact,
    pub early: Artifact,
    pub manifest: Artifact,
    pub root: Volume,
    pub home: Option<Volume>,
}

fn version_len(field: &[u8; VERSION_BYTES]) -> Option<usize> {
    let len = field.iter().position(|&b| b == 0).unwrap_or(field.len());
    if field[len..].iter().any(|&b| b != 0) { return None; }
    let name = &field[..len];
    if name != b"dev" {
        let mut parts = name.strip_prefix(b"v")?.split(|&b| b == b'.');
        for _ in 0..3 {
            let part = parts.next()?;
            if part.is_empty() || !part.iter().all(u8::is_ascii_digit) { return None; }
        }
        if parts.next().is_some() { return None; }
    }
    Some(len)
}

impl Deployment {
    pub fn encode(&self) -> Option<[u8; SIZE]> {
        let mut data = [0; SIZE];
        data[..8].copy_from_slice(MAGIC);
        data[8..10].copy_from_slice(&1u16.to_le_bytes());
        data[10..12].copy_from_slice(&(SIZE as u16).to_le_bytes());
        data[12..14].copy_from_slice(&MACHINE.to_le_bytes());
        data[14] = GPT_EXT4;
        data[15] = if self.home.is_some() { 2 } else { 1 };
        data[16] = version_len(&self.version)? as u8;
        data[24..72].copy_from_slice(&self.version);

        // Limits for the three offline envelopes, not mapped memory sizes.
        for (start, item, limit) in [(72, self.kernel, 32 << 20), (112, self.early, 16 << 20),
                                     (152, self.manifest, 1 << 20)] {
            if !(1..=limit).contains(&item.bytes) || item.sha256.iter().all(|&b| b == 0) { return None; }
            data.get_mut(start..start + 8)?.copy_from_slice(&item.bytes.to_le_bytes());
            data.get_mut(start + 8..start + 40)?.copy_from_slice(&item.sha256);
        }
        let mut ids = [self.root.partuuid, self.root.fs_uuid, [0; 16], [0; 16]];
        if let Some(home) = self.home {
            ids[2] = home.partuuid;
            ids[3] = home.fs_uuid;
        }
        let count = if self.home.is_some() { 4 } else { 2 };
        for (i, id) in ids[..count].iter().enumerate() {
            if *id == [0; 16] || *id == [0xff; 16] || ids[..i].contains(id) { return None; }
            let start = 192 + i * 16;
            data[start..start + 16].copy_from_slice(id);
        }
        Some(data)
    }

    /// Canonical syntax only. An independent authority must bind the bytes
    /// to the correct deployment before the contained identities are used.
    pub fn decode(input: &[u8]) -> Option<Self> {
        fn artifact(data: &[u8]) -> Option<Artifact> {
            Some(Artifact {
                bytes: u64::from_le_bytes(data[..8].try_into().ok()?),
                sha256: data[8..].try_into().ok()?,
            })
        }
        fn volume(data: &[u8]) -> Option<Volume> {
            Some(Volume {
                partuuid: data[..16].try_into().ok()?,
                fs_uuid: data[16..].try_into().ok()?,
            })
        }
        let data: &[u8; SIZE] = input.try_into().ok()?;
        let item = Self {
            version: data[24..72].try_into().ok()?,
            kernel: artifact(&data[72..112])?,
            early: artifact(&data[112..152])?,
            manifest: artifact(&data[152..192])?,
            root: volume(&data[192..224])?,
            home: match data[15] {
                1 => None,
                2 => Some(volume(&data[224..256])?),
                _ => return None,
            },
        };
        // Includes magic, profile, exact version length, zero padding,
        // reserved bytes and absence of independent HOME identities in A.
        // Also compiled into the freestanding PE without a libc memcmp.
        item.encode()?.iter().zip(data).all(|(a, b)| a == b).then_some(item)
    }
}

// Enabled for explicit system packaging and the deployment-only ext4 reader.
#[cfg(mrd_system_manifest_v1)]
pub mod system_manifest;
