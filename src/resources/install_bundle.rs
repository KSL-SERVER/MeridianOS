#![forbid(unsafe_code)]

// Offline D-029 producer. The independent plan is data, never a source of
// paths, program names, command-line options or inferred defaults.
use meridian_installed_root::{Artifact, Deployment, Volume, SIZE, VERSION_BYTES};
use std::{
    env, fs::{self, File, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    process::{Command, ExitCode},
};

const RECORD: &str = "installed-root.v1";
const TEMP: &str = ".installed-root.v1.pending";
const PLAN_MAX: u64 = 512;

fn hex<const N: usize>(text: &str, uuid: bool) -> Option<[u8; N]> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    let mut input = text.bytes();
    let mut bytes = [0; N];
    for (i, b) in bytes.iter_mut().enumerate() {
        if uuid && matches!(i, 4 | 6 | 8 | 10) && input.next() != Some(b'-') { return None; }
        *b = digit(input.next()?)? << 4 | digit(input.next()?)?;
    }
    input.next().is_none().then_some(bytes)
}

fn artifact(line: &str, role: &str) -> Option<Artifact> {
    let (count, sha) = line.strip_prefix(role)?.split_once(' ')?;
    if count.starts_with('0') || !count.bytes().all(|v| v.is_ascii_digit()) { return None; }
    Some(Artifact { bytes: count.parse().ok()?, sha256: hex(sha, false)? })
}

fn volume(text: &str) -> Option<Volume> {
    let (part, fs) = text.split_once(' ')?;
    Some(Volume { partuuid: hex(part, true)?, fs_uuid: hex(fs, true)? })
}

fn plan(text: &str) -> Option<Deployment> {
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let name = lines.next()?.strip_prefix("MRDROOT 1 ")?.as_bytes();
    if !name.iter().all(u8::is_ascii_graphic) { return None; }
    let mut version = [0; VERSION_BYTES];
    version.get_mut(..name.len())?.copy_from_slice(name);
    let item = Deployment {
        version,
        kernel: artifact(lines.next()?, "kernel ")?,
        early: artifact(lines.next()?, "early ")?,
        manifest: artifact(lines.next()?, "manifest ")?,
        root: volume(lines.next()?.strip_prefix("root ")?)?,
        home: match lines.next()? {
            "home A" => None,
            line => Some(volume(line.strip_prefix("home B ")?)?),
        },
    };
    lines.next().is_none().then_some(item)
}

fn regular(path: &str, bytes: u64) -> io::Result<File> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.nlink() != 1 || meta.len() != bytes {
        return Err(io::Error::other(format!("{path}: expected a single regular file of {bytes} bytes")));
    }
    File::open(path)
}

fn verify_artifact(path: &str, expected: Artifact) -> io::Result<()> {
    let file = regular(path, expected.bytes)?;
    let result = Command::new("sha256sum").env("LC_ALL", "C").stdin(file).output()?;
    let digest = std::str::from_utf8(&result.stdout).ok()
        .and_then(|s| s.strip_suffix("  -\n"))
        .and_then(|s| hex(s, false));
    if !result.status.success() || digest != Some(expected.sha256) {
        return Err(io::Error::other(format!("{path}: SHA-256 check failed")));
    }
    Ok(())
}

fn verify_record(path: &str, expected: &Deployment) -> io::Result<()> {
    let mut file = regular(path, SIZE as u64)?;
    let mut data = [0; SIZE];
    file.read_exact(&mut data)?;
    if file.metadata()?.mode() & 0o7777 != 0o444 || Deployment::decode(&data).as_ref() != Some(expected) {
        return Err(io::Error::other("expected read-only record matching the independent plan"));
    }
    Ok(())
}

fn publish(bytes: &[u8; SIZE], expected: &Deployment) -> io::Result<()> {
    // Require an exclusive workspace. Never truncate an existing file and
    // never publish the name until the private copy has been read back.
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(TEMP)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.set_permissions(Permissions::from_mode(0o444))?;
        file.sync_all()?;
        drop(file);
        verify_record(TEMP, expected)?;
        fs::hard_link(TEMP, RECORD)
    })();
    result.and(fs::remove_file(TEMP))
}

fn run() -> io::Result<()> {
    let mut args = env::args_os().skip(1);
    let packing = match (args.next().as_deref().and_then(|a| a.to_str()), args.next()) {
        (Some("pack"), None) => true,
        (Some("check"), None) => false,
        _ => return Err(io::Error::other("usage: mrd-installed-root pack|check < approved.plan")),
    };
    let mut text = String::new();
    io::stdin().take(PLAN_MAX + 1).read_to_string(&mut text)?;
    if text.len() as u64 > PLAN_MAX { return Err(io::Error::other("plan exceeds 512 bytes")); }
    let expected = plan(&text).ok_or_else(|| io::Error::other("invalid deployment plan syntax"))?;
    let bytes = expected.encode().ok_or_else(|| io::Error::other("invalid version, artifact or volume identity"))?;
    if !packing { verify_record(RECORD, &expected)?; }
    verify_artifact("kernel.base", expected.kernel)?;
    verify_artifact("early.img", expected.early)?;
    verify_artifact("system.manifest", expected.manifest)?;
    if packing { publish(&bytes, &expected)?; }
    Ok(())
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("mrd-installed-root: {error}");
            ExitCode::FAILURE
        }
    }
}
