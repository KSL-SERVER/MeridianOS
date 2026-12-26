// D-029 immutable files profile. Included in the no_std deployment codec
// only when explicitly selected. Host paths and hashing stay outside it.
use super::{version_len, Artifact, Deployment, VERSION_BYTES};

const HEADER: usize = 144;
const ROW: usize = 96;
pub const FILE_COUNT: usize = 8;
pub const SIZE: usize = HEADER + ROW * LAYOUT.len();
pub const MANIFEST_PATH: &str = "/usr/share/meridian/system.manifest";
pub const MANIFEST_MODE: u16 = 0o444;
const EMPTY: Artifact = Artifact { bytes: 0, sha256: [0; 32] };

pub struct Entry {
    pub path: &'static str,
    pub mode: u16,
    // None for a directory. File role numbers follow the order below.
    pub role: Option<&'static str>,
}

const fn dir(path: &'static str) -> Entry { Entry { path, mode: 0o755, role: None } }
const fn file(path: &'static str, mode: u16, role: &'static str) -> Entry {
    Entry { path, mode, role: Some(role) }
}

// Bytewise order, with parents before descendants. Always use these
// literals for lookups, never a path copied from a manifest or a plan.
// Directory rows describe the directory itself, not mutable descendants.
pub const LAYOUT: [Entry; 16] = [
    dir("/"),
    dir("/bin"),
    file("/bin/mrdsh", 0o555, "shell"),
    dir("/etc"),
    dir("/etc/meridian"),
    file("/etc/meridian/defaults.conf", 0o644, "defaults"),
    dir("/sbin"),
    file("/sbin/deviced", 0o555, "device"),
    file("/sbin/init", 0o555, "init"),
    file("/sbin/logind", 0o555, "login"),
    file("/sbin/mountd", 0o555, "mount"),
    dir("/usr"),
    dir("/usr/share"),
    dir("/usr/share/meridian"),
    file("/usr/share/meridian/LICENSE", 0o444, "license"),
    file("/usr/share/meridian/MERIDIAN.RSC", 0o444, "tty"),
];

pub struct Manifest {
    pub version: [u8; VERSION_BYTES],
    pub kernel: Artifact,
    pub early: Artifact,
    pub files: [Artifact; FILE_COUNT],
}

fn put(field: &mut [u8], item: Artifact, limit: u64) -> Option<()> {
    let field: &mut [u8; 40] = field.try_into().ok()?;
    // Keep the deployed codec freestanding: no hosted memcmp import.
    if !(1..=limit).contains(&item.bytes) || item.sha256.iter().all(|&x| x == 0) { return None; }
    field[..8].copy_from_slice(&item.bytes.to_le_bytes());
    field[8..].copy_from_slice(&item.sha256);
    Some(())
}

impl Manifest {
    pub fn encode(&self) -> Option<[u8; SIZE]> {
        let mut out = [0; SIZE];
        out[..8].copy_from_slice(b"MRDSYS\0\0");
        out[8..10].copy_from_slice(&1u16.to_le_bytes());
        out[10..12].copy_from_slice(&(ROW as u16).to_le_bytes());
        out[12..14].copy_from_slice(&(LAYOUT.len() as u16).to_le_bytes());
        out[14] = version_len(&self.version)? as u8;
        out[16..64].copy_from_slice(&self.version);
        put(&mut out[64..104], self.kernel, 32 << 20)?;
        put(&mut out[104..144], self.early, 16 << 20)?;

        let mut files = self.files.iter().enumerate();
        for (spec, row) in LAYOUT.iter().zip(out[HEADER..].chunks_exact_mut(ROW)) {
            row[0] = 1;
            if spec.role.is_some() {
                let (index, item) = files.next()?;
                row[0] = 2;
                row[1] = (index + 1) as u8;
                put(&mut row[16..56], *item, 4 << 20)?;
            }
            row[2..4].copy_from_slice(&spec.mode.to_le_bytes());
            // UID/GID = 0:0. Reserved fields, directory lengths and digests,
            // and the unused tail of every path are zero.
            let path = row[56..].get_mut(..spec.path.len())?;
            for (dest, byte) in path.iter_mut().zip(spec.path.bytes()) { *dest = byte; }
        }
        files.next().is_none().then_some(out)
    }

    /// The caller supplies an independently checked deployment and an
    /// established digest implementation. Even a matching digest must not
    /// make an opaque file, a different build or a partial layout usable.
    /// This validates the declaration, not the files on a filesystem.
    pub fn decode(
        input: &[u8], expected: &Deployment,
        digest: impl FnOnce(&[u8]) -> Option<[u8; 32]>,
    ) -> Option<Self> {
        let data: &[u8; SIZE] = input.try_into().ok()?;
        expected.encode()?;
        if expected.manifest.bytes != SIZE as u64 ||
            digest(data)?.iter().zip(&expected.manifest.sha256).any(|(a, b)| a != b) { return None; }

        // Only the eight length/digest pairs vary independently. Rebuild
        // every other byte from the approved build and the fixed layout.
        let mut files = [EMPTY; FILE_COUNT];
        let mut slots = files.iter_mut();
        for (spec, row) in LAYOUT.iter().zip(data[HEADER..].chunks_exact(ROW)) {
            if spec.role.is_some() {
                *slots.next()? = Artifact {
                    bytes: u64::from_le_bytes(row[16..24].try_into().ok()?),
                    sha256: row[24..56].try_into().ok()?,
                };
            }
        }
        let result = Self {
            version: expected.version, kernel: expected.kernel, early: expected.early, files,
        };
        result.canonical(data)?.then_some(result)
    }

    // Keep the two full-size encodings off the caller's boot stack frame.
    #[inline(never)]
    fn canonical(&self, data: &[u8; SIZE]) -> Option<bool> {
        Some(self.encode()?.iter().zip(data).all(|(a, b)| a == b))
    }
}
