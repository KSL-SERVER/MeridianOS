// Explicit D-029 system-package path. The legacy envelope actions keep
// accepting opaque bytes, but those are never a fallback here.
use super::{artifact, fields, publish, regular, report, sha256, verify_artifact, version};
use meridian_installed_root::{
    system_manifest::{Manifest, FILE_COUNT, LAYOUT, MANIFEST_MODE, MANIFEST_PATH, SIZE},
    Artifact, Deployment,
};
use std::{fs, io::{self, Read}, os::unix::fs::MetadataExt, path::Path};

#[cfg(mrd_pinned_programs)]
#[path = "installed_pins.rs"]
mod pins;

// In the strict tool, a self-consistent plan and tree are not enough.
// Match the independent build of the *unsealed* PE, its early image,
// all five fixed roles, and the three read-only distribution inputs.
#[cfg(mrd_pinned_programs)]
fn check_build(manifest: &Manifest) -> io::Result<()> {
    use pins::decode;
    const KERNEL: [u8; 32] = decode(env!("MERIDIAN_DEPLOYED_KERNEL_SHA256"));
    const EARLY: [u8; 32] = decode(env!("MERIDIAN_DEPLOYED_EARLY_SHA256"));
    const DATA: [(u32, [u8; 32]); 3] = [
        (2, decode(env!("MERIDIAN_DEPLOYED_DEFAULTS_SHA256"))),
        (7, decode(env!("MERIDIAN_DEPLOYED_LICENSE_SHA256"))),
        (8, decode(env!("MERIDIAN_DEPLOYED_TTY_SHA256"))),
    ];
    if Some(manifest.version) != version(env!("MERIDIAN_DEPLOYED_VERSION")) ||
        manifest.kernel.sha256 != KERNEL || manifest.early.sha256 != EARLY {
        return Err(io::Error::other("deployment build does not match this tool"));
    }
    for &(role, digest) in pins::PINS.iter().chain(&DATA) {
        let index = (role - 1) as usize;
        let file = &manifest.files[index];
        let row = LAYOUT.iter().filter(|entry| entry.role.is_some()).nth(index)
            .ok_or_else(|| io::Error::other("missing MRDSYS layout entry"))?;
        let executable = pins::PINS.iter().any(|p| p.0 == role);
        let limit = if role == 2 { 1024 } else { 65536 };
        if (row.mode == 0o555) != executable || file.sha256 != digest || file.bytes > limit {
            return Err(io::Error::other(format!("MRDSYS role {role}: wrong build or size")));
        }
    }
    Ok(())
}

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

// Require an exclusive staging tree, no mount points. Check literal
// ancestors first; never open names taken from a directory listing.
fn tree(manifest: &Manifest, installed_copy: Option<Artifact>,
        #[cfg(mrd_pinned_programs)] canonical: Option<&[u8; SIZE]>,
        #[cfg(mrd_offline_root)] mut bodies: Option<&mut Vec<Vec<u8>>>) -> io::Result<()> {
    #[cfg(mrd_pinned_programs)]
    check_build(manifest)?;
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
            #[cfg(mrd_pinned_programs)]
            {
                let data = member(&path, &owner, entry.mode, item.bytes)?;
                let matches = sha256(&data[..])? == item.sha256;
                if entry.mode == 0o555 {
                    if !matches || !meridian_elf::deployment_program(&data) {
                        return Err(io::Error::other(format!("{path}: program build or static ELF mismatch"))); }
                } else if !matches { return Err(io::Error::other(format!("{path}: SHA-256 check failed"))); }
                #[cfg(mrd_offline_root)] if let Some(all) = bodies.as_deref_mut() { all.push(data); }
            }
            #[cfg(not(mrd_pinned_programs))]
            verify_artifact(&path, *item)?;
        } else {
            for child in fs::read_dir(&path)? {
                let name = child?.file_name();
                let known = LAYOUT.iter().map(|e| e.path)
                    .chain(installed_copy.map(|_| MANIFEST_PATH)).any(|candidate| {
                        let p = Path::new(candidate);
                        p.parent() == Some(Path::new(entry.path)) && p.file_name() == Some(&name)
                    });
                #[cfg(os_installed_command)]
                let known = known || (entry.path == "/bin" && name == "mrdargs");
                if !known { return Err(io::Error::other(format!("{path}: unexpected entry"))); }
            }
        }
    }
    if files.next().is_some() { return Err(io::Error::other("unused file slot")); }
    #[cfg(os_installed_command)]
    {
        // The extra program is bound separately from the MRDSYS roles.
        let path = "root/bin/mrdargs";
        check(path, 0o555, false)?;
        let size = fs::symlink_metadata(path)?.len();
        if !(1..=8192).contains(&size) {
            return Err(io::Error::other("mrdargs: invalid size"));
        }
        let data = member(path, &owner, 0o555, size)?;
        if sha256(&data[..])? != pins::COMMAND || !meridian_elf::deployment_program(&data) {
            return Err(io::Error::other("mrdargs: program build or static ELF mismatch"));
        }
        #[cfg(mrd_offline_root)] if let Some(all) = bodies.as_deref_mut() { all.push(data); }
    }
    #[cfg(mrd_pinned_programs)] let check_copy = |path: &str, item| compare_copy(path, &owner, item, canonical);
    if let Some(copy) = installed_copy {
        let path = format!("root{MANIFEST_PATH}");
        check(&path, MANIFEST_MODE, false)?;
        check_copy(&path, copy)?;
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
    tree(&spec, None, #[cfg(mrd_pinned_programs)] None, #[cfg(mrd_offline_root)] None)?;
    let item = Artifact { bytes: SIZE as u64, sha256: sha256(&data[..])? };
    publish(NAME, ".system.manifest.pending", &data, |path| {
        if read(path)? != data { return Err(io::Error::other("manifest readback mismatch")); }
        Ok(())
    })?;
    report("manifest", item)
}

pub fn check(expected: &Deployment, #[cfg(mrd_offline_root)] image: Option<ImageRequest>) -> io::Result<()> {
    let data = input(NAME, #[cfg(mrd_offline_root)] &image)?;
    let manifest = Manifest::decode(&data, expected, |bytes| sha256(bytes).ok())
        .ok_or_else(|| io::Error::other("system manifest does not match canonical deployment"))?;
    #[cfg(mrd_offline_root)] if let Some(req) = image { return produce(expected, &manifest, &data, req); }
    tree(&manifest, Some(expected.manifest), #[cfg(mrd_pinned_programs)] Some(&data), #[cfg(mrd_offline_root)] None)
}

// Describe the new target without receiver names, content or identities.
#[cfg(mrd_pinned_programs)]
pub(super) fn target_layout(separate_home: bool) -> io::Result<Vec<u8>> {
    use std::io::Write;
    let mut rows = Vec::new();
    let roots = LAYOUT.len() + 3 + usize::from(cfg!(os_installed_command));
    #[cfg(not(mrd_offline_dirs))]
    writeln!(rows, "MRD-TARGET-LAYOUT\t1\tHOME={}\tROOT={roots}", u8::from(separate_home))?;
    #[cfg(mrd_offline_dirs)] {
        writeln!(rows, "MRD-TARGET-LAYOUT\t2\tHOME={}\tROOT={}", u8::from(separate_home),
            roots + meridian_root_probe::root_readback::SYSTEM_DIRS.len())?;
    }
    // Never make the complete A layout a prefix of B.
    if separate_home { rows.extend_from_slice(b"HOME\tdir\t0755\t.\n"); }
    let mut root = |path: &'static str, mode: u16, directory: bool| {
        let name = match path.strip_prefix('/') {
            Some("") => ".",
            Some(p) if p.split('/').all(|s| !matches!(s, "" | "." | "..") &&
                s.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b'_'))) => p,
            _ => return Err(io::Error::other("invalid built-in target path")),
        };
        let kind = if directory { "dir" } else { "file" };
        writeln!(rows, "ROOT\t{kind}\t{mode:04o}\t{name}")
    };
    for entry in &LAYOUT { root(entry.path, entry.mode, entry.role.is_none())?; }
    root(MANIFEST_PATH, MANIFEST_MODE, false)?;
    #[cfg(os_installed_command)]
    root("/bin/mrdargs", 0o555, false)?;
    root("/home", 0o755, true)?;
    root("/root", 0o700, true)?;
    #[cfg(mrd_offline_dirs)]
    for path in meridian_root_probe::root_readback::SYSTEM_DIRS { root(path, 0o755, true)?; }
    Ok(rows)
}

// Preserve the generic tool's streaming check and larger file limits.
#[cfg(not(mrd_pinned_programs))]
use super::verify_artifact as check_copy;

#[cfg(mrd_pinned_programs)]
fn compare_copy(path: &str, owner: &fs::Metadata, item: Artifact,
                canonical: Option<&[u8; SIZE]>) -> io::Result<()> {
    let bytes = member(path, owner, MANIFEST_MODE, item.bytes)?;
    if sha256(&bytes[..])? != item.sha256 {
        return Err(io::Error::other(format!("{path}: SHA-256 check failed")));
    }
    if canonical.is_none_or(|expected| expected[..] != bytes[..]) {
        return Err(io::Error::other("tree manifest differs from the verified manifest"));
    }
    Ok(())
}

// Revalidate the opened member against the private staging directory
// and the literal path's inode. This does not replace exclusive staging.
#[cfg(mrd_pinned_programs)]
fn member(path: &str, owner: &fs::Metadata, mode: u16, bytes: u64) -> io::Result<Vec<u8>> {
    let named = fs::symlink_metadata(path)?;
    if !(1..=65536).contains(&bytes) || named.len() != bytes {
        return Err(io::Error::other(format!("{path}: expected a single regular file of {bytes} bytes")));
    }
    let same = |m: &fs::Metadata| {
        m.is_file() && m.nlink() == 1 && m.len() == bytes &&
        m.dev() == owner.dev() && m.ino() == named.ino() && m.mode() & 0o7777 == u32::from(mode) &&
        m.uid() == owner.uid() && m.gid() == owner.gid()
    };
    if !same(&named) {
        return Err(io::Error::other(format!("{path}: packaging metadata mismatch")));
    }
    let mut file = fs::File::open(path)?;
    if !same(&file.metadata()?) {
        return Err(io::Error::other(format!("{path}: member identity mismatch")));
    }
    let mut data = Vec::new();
    data.try_reserve_exact(bytes as usize).map_err(io::Error::other)?;
    data.resize(bytes as usize, 0);
    file.read_exact(&mut data)?;
    if file.read(&mut [0])? != 0 || !same(&file.metadata()?) {
        return Err(io::Error::other(format!("{path}: member changed while reading")));
    }
    Ok(data)
}

#[cfg(mrd_offline_root)]
#[path = "root_image.rs"]
mod root_image;

#[cfg(mrd_offline_root)]
pub(super) use root_image::checksum;

#[cfg(mrd_offline_root)]
#[path = "uefi_image.rs"]
mod uefi_image;

#[cfg(mrd_offline_root)]
enum Target {
    Root,
    Disk(uefi_image::Parameters),
    #[cfg(mrd_offline_login)]
    LoginPreflight,
}

#[cfg(mrd_offline_root)]
pub(super) struct ImageRequest {
    pub(super) pe: Vec<u8>,
    target: Target,
}

#[cfg(mrd_offline_login)]
impl ImageRequest {
    pub(super) fn guard(&self, path: &str, file: &fs::File, bytes: u64) -> io::Result<()> {
        if matches!(self.target, Target::LoginPreflight) { root_image::input(path, file, bytes)?; }
        Ok(())
    }
}

#[cfg(mrd_offline_root)]
pub(super) fn image_option(args: &[std::ffi::OsString]) -> io::Result<(&[std::ffi::OsString], Option<ImageRequest>)> {
    let target = match args {
        [cmd, _, _, flag] if cmd == "verify-system" && flag == "--root-image" => Target::Root,
        #[cfg(mrd_offline_login)]
        [cmd, _, _, flag] if cmd == "verify-system" && flag == "--preflight-login-volumes" => Target::LoginPreflight,
        [cmd, _, _, flag, disk, esp, sectors, first, tail @ ..] if cmd == "verify-system" && flag == "--uefi-image" =>
            Target::Disk(uefi_image::Parameters::parse(disk, esp, sectors, first, tail)?),
        #[cfg(mrd_offline_dual)]
        [cmd, _, _, flag, disk, esp, sectors, first, tail @ ..] if cmd == "verify-system" && flag == "--dual-image" => {
            let mut ids = uefi_image::Parameters::parse(disk, esp, sectors, first, tail)?;
            ids.dual = true;
            Target::Disk(ids)
        }
        _ => return Ok((args, None)),
    };
    Ok((&args[..3], Some(ImageRequest { pe: Vec::new(), target })))
}

#[cfg(mrd_offline_root)]
fn produce(expected: &Deployment, manifest: &Manifest, data: &[u8; SIZE], req: ImageRequest) -> io::Result<()> {
    let mut bodies = Vec::new();
    tree(manifest, Some(expected.manifest), Some(data), Some(&mut bodies))?;
    let disk = match req.target {
        Target::Root => None,
        Target::Disk(ids) => Some((ids, req.pe.as_slice())),
        #[cfg(mrd_offline_login)]
        Target::LoginPreflight => return root_image::preflight(expected.root, expected.home, &bodies, data),
    };
    root_image::publish(expected.root, expected.home, &bodies, data, disk)
}

#[cfg(not(mrd_offline_root))]
use self::read as input;

#[cfg(mrd_offline_root)]
fn input(path: &str, image: &Option<ImageRequest>) -> io::Result<[u8; SIZE]> {
    if image.as_ref().is_some_and(|v| !matches!(v.target, Target::Root)) {
        member(path, &fs::metadata(".")?, MANIFEST_MODE, SIZE as u64)?
            .try_into().map_err(|_| io::Error::other("invalid manifest length"))
    } else { read(path) }
}
