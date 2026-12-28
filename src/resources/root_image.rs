// Publish only one new, private Linux host file. No device selection.
// All names and permissions are built in: the verified plan contributes
// the filesystem UUIDs, but never formatter arguments, paths or programs.
#[cfg(not(target_os = "linux"))]
compile_error!("the offline root image receiver requires a Linux host");

use super::uefi_image::{Carrier, Parameters};
use meridian_installed_root::{Volume, system_manifest::{LAYOUT, MANIFEST_MODE, MANIFEST_PATH, SIZE}};
use meridian_root_probe::root_readback::{self, Member, IMAGE_BYTES};
#[cfg(mrd_offline_login)]
use root_readback::LoginVolume;
use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt, PermissionsExt},
    process::{Child, Command, Stdio},
};

const FINAL: &str = "root.ext4";
const DISK: &str = "uefi.raw";
const RAW: &str = ".root.ext4.work/carrier";
const STAGE: &str = ".root.ext4.work";
const TEMP: &str = ".root.ext4.work/volume";
const HOME: &str = ".root.ext4.work/home";

// The second filesystem cannot be populated from the system file list.
#[derive(Clone, Copy)]
enum Contents<'a> {
    Root(&'a [Member<'a>]),
    EmptyHome,
    #[cfg(mrd_offline_login)]
    Sample(LoginVolume, &'a [Member<'a>]),
}

impl Contents<'_> {
    fn path(self) -> &'static str {
        match self {
            Self::EmptyHome => HOME,
            #[cfg(mrd_offline_login)]
            Self::Sample(LoginVolume::Home, _) => HOME,
            _ => TEMP,
        }
    }

    fn matches(self, data: &[u8], uuid: [u8; 16]) -> bool {
        match self {
            Self::Root(entries) => root_readback::matches(data, uuid, entries),
            Self::EmptyHome => root_readback::empty_home(data, uuid),
            #[cfg(mrd_offline_login)]
            Self::Sample(volume, entries) => volume.empty_slots(data, uuid, entries),
        }
    }
}

fn require(ok: bool, message: &'static str) -> io::Result<()> {
    if ok { Ok(()) } else { Err(io::Error::other(message)) }
}

fn private_workspace() -> io::Result<Metadata> {
    let owner = fs::metadata(".")?;
    // Refuse root, set-ID callers, capabilities and missing procfs.
    let status = fs::read_to_string("/proc/self/status")?;
    let field = |key: &str| status.lines().find_map(|s| s.strip_prefix(key)).map(str::trim);
    let same = |key, id: u32| id != 0 && field(key).is_some_and(|value|
        value.split_whitespace().map(str::parse::<u32>).eq(core::iter::repeat_n(Ok(id), 4)));
    let plain = ["CapInh:", "CapPrm:", "CapEff:", "CapAmb:"].into_iter().all(|key|
        field(key).and_then(|s| u64::from_str_radix(s, 16).ok()) == Some(0));
    require(plain && owner.mode() & 0o7777 == 0o700 && same("Uid:", owner.uid()) && same("Gid:", owner.gid()),
        "root image requires an unprivileged owner of an exclusive 0700 workspace")?;
    Ok(owner)
}

fn absent(path: &str) -> io::Result<()> {
    match fs::symlink_metadata(path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(e),
        Ok(_) => Err(io::Error::new(io::ErrorKind::AlreadyExists, "root image path already exists")),
    }
}

fn same_file(meta: &Metadata, original: &Metadata) -> bool {
    meta.is_file() && meta.dev() == original.dev() && meta.ino() == original.ino() &&
        meta.uid() == original.uid() && meta.gid() == original.gid()
}

fn check_file(path: &str, original: &Metadata, mode: u32, bytes: usize) -> io::Result<()> {
    let named = fs::symlink_metadata(path)?;
    require(same_file(&named, original) && named.mode() & 0o7777 == mode &&
        named.nlink() == 1 && named.len() == bytes as u64, "root image file changed")
}

// In the sample-only mode both PE and early image must also be
// read-only single files belonging to this same private workspace.
#[cfg(mrd_offline_login)]
pub(super) fn input(path: &str, file: &File, bytes: u64) -> io::Result<()> {
    let owner = private_workspace()?;
    let meta = file.metadata()?;
    require(meta.dev() == owner.dev() && meta.uid() == owner.uid() && meta.gid() == owner.gid() &&
        meta.is_file() && meta.nlink() == 1 && meta.mode() & 0o7777 == 0o444 && meta.len() == bytes,
        "login preflight requires a private read-only receiver input")?;
    check_file(path, &meta, 0o444, usize::try_from(bytes).map_err(io::Error::other)?)
}

// The platform tools and their configuration are trusted installation
// prerequisites. Never search the receiver tree, PATH or an input archive.
fn trusted(path: &str) -> io::Result<()> {
    let meta = fs::symlink_metadata(path)?;
    require(meta.is_file() && meta.uid() == 0 && meta.mode() & 0o6022 == 0,
        "expected trusted host tools and configuration")
}

fn command(path: &str) -> io::Result<Command> {
    trusted(path)?;
    let mut cmd = Command::new(path);
    cmd.env_clear().env("LC_ALL", "C").env("PATH", "/usr/sbin:/usr/bin");
    Ok(cmd)
}

pub(crate) fn checksum() -> io::Result<Child> {
    command("/usr/bin/sha256sum")?.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()
}

fn tool(name: &str) -> io::Result<Command> {
    let config = "/etc/mke2fs.conf";
    trusted(config)?;
    let mut cmd = command(&format!("/usr/sbin/{name}"))?;
    cmd.env("MKE2FS_CONFIG", config);
    Ok(cmd)
}

fn run(source: Contents<'_>, original: &Metadata, name: &str, args: &[&str], input: Option<&[u8]>) -> io::Result<()> {
    let mode = if name == "e2fsck" { 0o400 } else { 0o600 };
    check_file(source.path(), original, mode, IMAGE_BYTES)?;
    let file = std::path::Path::new(source.path()).file_name().ok_or_else(|| io::Error::other("missing volume name"))?;
    let mut child = tool(name)?.current_dir(STAGE).args(args).arg(file)
        .stdin(if input.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::null()).stderr(Stdio::null()).spawn()?;
    let sent = match (input, child.stdin.take()) {
        (Some(bytes), Some(mut pipe)) => pipe.write_all(bytes),
        (None, None) => Ok(()),
        _ => Err(io::Error::other("missing formatter input pipe")),
    };
    let status = child.wait()?;
    sent?;
    if !status.success() { return Err(io::Error::other(format!("{name}: root image rejected"))); }
    check_file(source.path(), original, mode, IMAGE_BYTES)
}

// Minimal in-memory ustar stream for mke2fs -d -. Numeric IDs are zero;
// no host paths, links, extended headers, timestamps or arbitrary names.
fn archive(entries: &[Member<'_>], late: &str) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    for item in entries {
        // Create one directory only after removing lost+found so ".."
        // keeps a 12-byte record. The formatter supplies the root itself.
        if item.path == "/" || item.path == late { continue; }
        let name = item.path.strip_prefix('/').ok_or_else(|| io::Error::other("invalid root member"))?;
        require(name.len() < 100 && name.split('/').all(|s| !matches!(s, "" | "." | "..") &&
            s.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'.' | b'-' | b'_'))),
            "invalid built-in root member")?;
        let mut h = [0u8; 512];
        h[..name.len()].copy_from_slice(name.as_bytes());
        if item.body.is_none() { h[name.len()] = b'/'; }
        let data = item.body.unwrap_or_default();
        require(item.body.is_none() || (1..=65536).contains(&data.len()), "invalid root member length")?;
        h[100..107].copy_from_slice(format!("{:07o}", item.mode).as_bytes());
        h[108..115].fill(b'0');
        h[116..123].fill(b'0');
        h[124..135].copy_from_slice(format!("{:011o}", data.len()).as_bytes());
        h[136..147].fill(b'0');
        h[148..156].fill(b' ');
        h[156] = if item.body.is_none() { b'5' } else { b'0' };
        h[257..263].copy_from_slice(b"ustar\0");
        h[263..265].copy_from_slice(b"00");
        let sum = h.iter().map(|&v| u32::from(v)).sum::<u32>();
        h[148..154].copy_from_slice(format!("{sum:06o}").as_bytes());
        h[154] = 0;
        bytes.extend_from_slice(&h);
        bytes.extend_from_slice(data);
        bytes.resize(bytes.len().next_multiple_of(512), 0);
    }
    bytes.extend_from_slice(&[0; 1024]);
    Ok(bytes)
}

// The private recipe knows nothing about executable paths or the
// workspace. Only format() runs its fixed steps on the new file.
fn populate(uuid: [u8; 16], source: Contents<'_>,
            mut step: impl FnMut(&str, &[&str], Option<&[u8]>) -> io::Result<()>) -> io::Result<()> {
    let mut id = String::new();
    for (i, v) in uuid.iter().enumerate() {
        if matches!(i, 4 | 6 | 8 | 10) { id.push('-'); }
        id.push_str(&format!("{v:02x}"));
    }
    let features = "none,filetype,extent,64bit,extra_isize,metadata_csum";
    #[cfg(mrd_offline_login)]
    let features = match source {
        Contents::Sample(volume, _) if volume.attributes() =>
            "none,filetype,extent,64bit,extra_isize,metadata_csum,ext_attr",
        _ => features,
    };
    let mut args = vec!["-q", "-t", "ext4", "-b", "4096", "-I", "256", "-N", "4096",
        "-E", "root_owner=0:0,root_perms=0755,lazy_itable_init=0,nodiscard",
        "-O", features, "-U", id.as_str()];
    let input = match source {
        Contents::Root(entries) => Some(archive(entries, "/home")?),
        Contents::EmptyHome => None,
        #[cfg(mrd_offline_login)]
        Contents::Sample(LoginVolume::Home, _) => None,
        #[cfg(mrd_offline_login)]
        Contents::Sample(_, entries) => Some(archive(entries, "/root")?),
    };
    if input.is_some() { args.extend(["-d", "-"]); }
    step("mke2fs", &args, input.as_deref())?;
    step("debugfs", &["-w", "-R", "rmdir /lost+found"], None)?;
    if matches!(source, Contents::Root(_)) {
        step("debugfs", &["-w", "-R", "mkdir /home"], None)?;
    }
    #[cfg(mrd_offline_login)]
    if matches!(source, Contents::Sample(LoginVolume::RootA | LoginVolume::RootB, _)) {
        // Removing lost+found usually frees inode 11. Never let /home
        // or either protected anchor take it: ext4_login requires >=12.
        step("debugfs", &["-w", "-R", "mkdir /root"], None)?;
        step("debugfs", &["-w", "-R", "set_inode_field /root mode 040700"], None)?;
    }
    Ok(())
}

fn format(file: &File, original: &Metadata, uuid: [u8; 16], source: Contents<'_>) -> io::Result<()> {
    file.set_len(IMAGE_BYTES as u64)?;
    populate(uuid, source, |name, args, input| run(source, original, name, args, input))?;
    file.set_permissions(Permissions::from_mode(0o400))?;
    file.sync_all()?;
    run(source, original, "e2fsck", &["-fn"], None)
}

fn prepare(owner: &Metadata, slot: &mut Option<Metadata>, uuid: [u8; 16], source: Contents<'_>) -> io::Result<Vec<u8>> {
    let path = source.path();
    let file = create(path, owner, slot)?;
    let original = slot.as_ref().ok_or_else(|| io::Error::other("missing volume"))?;
    format(&file, original, uuid, source)?;
    drop(file);
    let mut file = File::open(path)?;
    require(same_file(&file.metadata()?, original), "filesystem readback identity mismatch")?;
    let mut data = Vec::new();
    data.try_reserve_exact(IMAGE_BYTES).map_err(io::Error::other)?;
    data.resize(IMAGE_BYTES, 0);
    file.read_exact(&mut data)?;
    require(file.read(&mut [0])? == 0 && source.matches(&data, uuid),
        "filesystem does not match its expected contents and deployment profile")?;
    check_file(path, original, 0o400, IMAGE_BYTES)?;
    Ok(data)
}

fn create(path: &str, owner: &Metadata, slot: &mut Option<Metadata>) -> io::Result<File> {
    let file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(path)?;
    let meta = slot.insert(file.metadata()?);
    require(meta.is_file() && meta.uid() == owner.uid() && meta.gid() == owner.gid() &&
        meta.dev() == owner.dev(), "invalid private image staging file")?;
    check_file(path, meta, 0o600, 0)?;
    Ok(file)
}

fn check_stage(owner: &Metadata) -> io::Result<()> {
    let stage = fs::symlink_metadata(STAGE)?;
    require(stage.is_dir() && stage.mode() & 0o7777 == 0o700 && stage.dev() == owner.dev() &&
        stage.uid() == owner.uid() && stage.gid() == owner.gid(), "invalid private staging directory")
}

fn clear_stage<const N: usize>(items: [(&str, &Option<Metadata>); N]) -> io::Result<()> {
    for (path, item) in items {
        if let Some(meta) = item {
            require(same_file(&fs::symlink_metadata(path)?, meta), "image staging file changed")?;
            fs::remove_file(path)?;
        }
    }
    fs::remove_dir(STAGE)?;
    absent(STAGE)
}

fn materialize(uuid: [u8; 16], entries: &[Member<'_>], disk: Option<&Carrier<'_>>) -> io::Result<()> {
    let owner = private_workspace()?;
    let (target, bytes) = disk.map_or((FINAL, IMAGE_BYTES), |c| (DISK, c.bytes()));
    #[cfg(mrd_offline_dual)]
    let target = if disk.is_some_and(Carrier::dual) {
        // Do not leave an older output alongside the new bootable disk.
        absent(FINAL)?;
        absent(DISK)?;
        "dual.raw"
    } else { target };
    if disk.and_then(Carrier::home_uuid).is_some() {
        require(entries.iter().any(|m| m.path == "/home" && m.mode == 0o755 && m.body.is_none()) &&
            !entries.iter().any(|m| m.path.starts_with("/home/")), "B requires an empty ROOT mount point")?;
    }
    absent(target)?;
    fs::DirBuilder::new().mode(0o700).create(STAGE)?;
    let mut original = None;
    let mut separate = None;
    let mut raw = None;
    let mut linked = false;
    let result = (|| {
        check_stage(&owner)?;
        let checked = prepare(&owner, &mut original, uuid, Contents::Root(entries))?;
        // Publish one link only, never an intermediate ROOT or HOME.
        // Use the checked buffers, not names supplied by a caller.
        if let Some(carrier) = disk {
            let home = carrier.home_uuid().map(|id|
                prepare(&owner, &mut separate, id, Contents::EmptyHome)).transpose()?;
            let mut out = create(RAW, &owner, &mut raw)?;
            let staged = raw.as_ref().ok_or_else(|| io::Error::other("missing carrier"))?;
            carrier.write(&mut out, &checked, home.as_deref())?;
            out.set_permissions(Permissions::from_mode(0o400))?;
            out.sync_all()?;
            drop(out);
            check_file(RAW, staged, 0o400, bytes)?;
            let mut verify = File::open(RAW)?;
            require(same_file(&verify.metadata()?, staged), "UEFI carrier identity changed")?;
            carrier.readback(&mut verify, &checked, home.as_deref(), entries)?;
            check_file(RAW, staged, 0o400, bytes)?;
            fs::hard_link(RAW, target)?;
        } else {
            fs::hard_link(TEMP, FINAL)?;
        }
        linked = true;
        Ok(())
    })();
    let published = if disk.is_some() { raw.as_ref() } else { original.as_ref() };
    let cleanup: io::Result<()> = (|| {
        clear_stage([(RAW, &raw), (HOME, &separate), (TEMP, &original)])?;
        if linked {
            check_file(target, published.ok_or_else(|| io::Error::other("missing image"))?, 0o400, bytes)?;
            File::open(".")?.sync_all()?;
        }
        Ok(())
    })();
    if cleanup.is_err() && linked {
        if let Some(meta) = published {
            require(same_file(&fs::symlink_metadata(target)?, meta), "image publication changed")?;
            fs::remove_file(target)?;
        }
    }
    cleanup.map_err(|e| io::Error::new(e.kind(), format!("root image cleanup or sync failed: {e}")))?;
    result
}

// Only the strict receiver calls this after the independent check, using
// the original buffers. Standalone ROOT still has no PE or GPT entry.
pub(super) fn publish(root: Volume, home: Option<Volume>, files: &[Vec<u8>],
                     canonical: &[u8; SIZE], disk: Option<(Parameters, &[u8])>) -> io::Result<()> {
    require(disk.is_some() || home.is_none(), "a separate HOME requires a full B carrier")?;
    let carrier = disk.map(|(ids, pe)| Carrier::new(ids, root, home, pe)).transpose()?;
    let entries = layout(files, canonical)?;
    #[cfg(mrd_offline_dirs)]
    let entries = with_system_dirs(entries);
    materialize(root.fs_uuid, &entries, carrier.as_ref())
}

// These are empty directories on a new ROOT only. They are never
// members of the receiver, MRDSYS, a login sample or a separate HOME.
#[cfg(mrd_offline_dirs)]
fn with_system_dirs(mut entries: Vec<Member<'_>>) -> Vec<Member<'_>> {
    entries.extend(root_readback::SYSTEM_DIRS.map(|path| Member { path, mode: 0o755, body: None }));
    entries
}

fn layout<'a>(files: &'a [Vec<u8>], canonical: &'a [u8; SIZE]) -> io::Result<Vec<Member<'a>>> {
    let mut data = files.iter().map(Vec::as_slice);
    let mut entries = Vec::new();
    let missing = || io::Error::other("incomplete checked root file set");
    for row in &LAYOUT {
        let body = if row.role.is_some() { Some(data.next().ok_or_else(missing)?) } else { None };
        entries.push(Member { path: row.path, mode: row.mode, body });
    }
    entries.push(Member { path: MANIFEST_PATH, mode: MANIFEST_MODE, body: Some(canonical) });
    #[cfg(os_installed_command)]
    entries.push(Member { path: "/bin/mrdargs", mode: 0o555, body: Some(data.next().ok_or_else(missing)?) });
    require(data.next().is_none(), "unexpected root file")?;
    entries.push(Member { path: "/root", mode: 0o700, body: None });
    entries.push(Member { path: "/home", mode: 0o755, body: None });
    Ok(entries)
}

// Strict receiver only. Never consume account material, borrow a previous
// volume or fall through to the publisher. Both samples are disposable.
#[cfg(mrd_offline_login)]
pub(super) fn preflight(root: Volume, home: Option<Volume>, files: &[Vec<u8>],
                       canonical: &[u8; SIZE]) -> io::Result<()> {
    let owner = private_workspace()?;
    for path in [FINAL, DISK, "dual.raw"] { absent(path)?; }
    let mut entries = layout(files, canonical)?;
    for path in ["/accounts", "/credentials"] {
        entries.push(Member { path, mode: 0o700, body: None });
    }
    let role = if home.is_some() { LoginVolume::RootB } else { LoginVolume::RootA };
    let mut original = None;
    let mut separate = None;
    fs::DirBuilder::new().mode(0o700).create(STAGE)?;
    let result = (|| {
        check_stage(&owner)?;
        drop(prepare(&owner, &mut original, root.fs_uuid, Contents::Sample(role, &entries))?);
        if let Some(volume) = home {
            let empty = [Member { path: "/", mode: 0o755, body: None }];
            drop(prepare(&owner, &mut separate, volume.fs_uuid, Contents::Sample(LoginVolume::Home, &empty))?);
        }
        Ok(())
    })();
    clear_stage([(HOME, &separate), (TEMP, &original)])?;
    File::open(".")?.sync_all()?;
    result
}
