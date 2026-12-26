// Explicit D-029 system-package path. The legacy envelope actions keep
// accepting opaque bytes, but those are never a fallback here.
use super::{artifact, fields, publish, regular, report, sha256, verify_artifact, version};
use meridian_installed_root::{
    system_manifest::{Manifest, FILE_COUNT, LAYOUT, MANIFEST_MODE, MANIFEST_PATH, SIZE},
    Artifact, Deployment,
};
use std::{fs, io::{self, Read}, os::unix::fs::MetadataExt, path::Path};

const NAME: &str = "system.manifest";
const PLAN_MAX: u64 = 1024;

fn plan(text: &str) -> Option<Manifest> {
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let version = version(lines.next()?.strip_prefix("MRDSYS 1 ")?)?;
    let kernel = artifact(lines.next()?, "kernel ")?;
    let early = artifact(lines.next()?, "early ")?;
    let mut files = [Artifact { bytes: 0, sha256: [0; 32] }; FILE_COUNT];
    let mut roles = LAYOUT.iter().filter_map(|e| e.role);
    for dest in &mut files {
        let (name, value) = lines.next()?.split_once(' ')?;
        if name != roles.next()? { return None; }
        let (count, hash) = value.split_once(' ')?;
        *dest = fields(count, hash)?;
    }
    if lines.next().is_some() || roles.next().is_some() { return None; }
    Some(Manifest { version, kernel, early, files })
}

// This is a private packaging tree, never a mount point. Rely on an
// exclusive trusted workspace: no concurrent directory or file changes.
// Check each literal ancestor before using any descendant; a directory
// listing is only compared with the allowlist, never opened by its names.
fn tree(manifest: &Manifest, installed_copy: Option<Artifact>) -> io::Result<()> {
    let owner = fs::metadata(".")?;
    if owner.mode() & 0o7777 != 0o700 { return Err(io::Error::other("expected a private 0700 workspace")); }
    let check = |path: &str, mode: u16, directory: bool| -> io::Result<()> {
        let m = fs::symlink_metadata(path).map_err(|e| io::Error::new(e.kind(), format!("{path}: {e}")))?;
        let correct_type = if directory { m.is_dir() } else { m.is_file() && m.nlink() == 1 };
        if !correct_type || m.mode() & 0o7777 != u32::from(mode) || m.dev() != owner.dev() ||
            m.uid() != owner.uid() || m.gid() != owner.gid() {
            return Err(io::Error::other(format!("{path}: packaging metadata mismatch")));
        }
        Ok(())
    };
    let mut files = manifest.files.iter();
    for entry in &LAYOUT {
        let path = if entry.path == "/" { String::from("root") } else { format!("root{}", entry.path) };
        check(&path, entry.mode, entry.role.is_none())?;
        if entry.role.is_some() {
            let item = files.next().ok_or_else(|| io::Error::other("missing file slot"))?;
            verify_artifact(&path, *item)?;
        } else {
            for child in fs::read_dir(&path)? {
                let name = child?.file_name();
                let known = LAYOUT.iter().map(|e| e.path)
                    .chain(installed_copy.map(|_| MANIFEST_PATH)).any(|candidate| {
                        let p = Path::new(candidate);
                        p.parent() == Some(Path::new(entry.path)) && p.file_name() == Some(&name)
                    });
                if !known { return Err(io::Error::other(format!("{path}: unexpected entry"))); }
            }
        }
    }
    if files.next().is_some() { return Err(io::Error::other("unused file slot")); }
    if let Some(copy) = installed_copy {
        let path = format!("root{MANIFEST_PATH}");
        check(&path, MANIFEST_MODE, false)?;
        verify_artifact(&path, copy)?;
    }
    Ok(())
}

fn read(path: &str) -> io::Result<[u8; SIZE]> {
    let mut file = regular(path, SIZE as u64)?;
    if file.metadata()?.mode() & 0o7777 != u32::from(MANIFEST_MODE) {
        return Err(io::Error::other("expected read-only system manifest"));
    }
    let mut data = [0; SIZE];
    file.read_exact(&mut data)?;
    Ok(data)
}

pub fn create() -> io::Result<()> {
    let mut text = String::new();
    io::stdin().take(PLAN_MAX + 1).read_to_string(&mut text)?;
    if text.len() as u64 > PLAN_MAX { return Err(io::Error::other("system plan exceeds 1024 bytes")); }
    let spec = plan(&text).ok_or_else(|| io::Error::other("invalid system plan syntax or missing role"))?;
    let data = spec.encode().ok_or_else(|| io::Error::other("invalid system build or file declaration"))?;
    verify_artifact("kernel.base", spec.kernel)?;
    verify_artifact("early.img", spec.early)?;
    tree(&spec, None)?;
    let item = Artifact { bytes: SIZE as u64, sha256: sha256(&data[..])? };
    publish(NAME, ".system.manifest.pending", &data, |path| {
        if read(path)? != data { return Err(io::Error::other("manifest readback mismatch")); }
        Ok(())
    })?;
    report("manifest", item)
}

pub fn check(expected: &Deployment) -> io::Result<()> {
    let data = read(NAME)?;
    let manifest = Manifest::decode(&data, expected, |bytes| sha256(bytes).ok())
        .ok_or_else(|| io::Error::other("system manifest does not match canonical deployment"))?;
    tree(&manifest, Some(expected.manifest))
}
