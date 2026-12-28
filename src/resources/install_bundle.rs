#![forbid(unsafe_code)]

#[cfg(all(mrd_offline_login, not(all(mrd_offline_root, mrd_pinned_programs))))]
compile_error!("login volume preflight requires the strict offline image receiver");

// Offline D-029 producer. The independent plan is data, never a source of
// paths, program names, command-line options or inferred defaults.
mod install_pe;
mod system_package;

use meridian_installed_root::{Artifact, Deployment, Volume, SIZE, VERSION_BYTES};
use std::{
    env, fs::{self, File, OpenOptions, Permissions},
    io::{self, Read, Write},
    os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt},
    process::ExitCode,
};
#[cfg(not(mrd_offline_root))] use std::process::{Command, Stdio};

// The compiled profile, not argv[0], determines the diagnostic name.
const TOOL: &str = if cfg!(mrd_pinned_programs) {
    "mrd-installed-programs"
} else {
    "mrd-installed-root"
};
const RECORD: &str = "installed-root.v1";
const SEALED: &str = "kernel.sealed";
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
    fields(count, sha)
}

fn fields(count: &str, sha: &str) -> Option<Artifact> {
    if count.starts_with('0') || !count.bytes().all(|v| v.is_ascii_digit()) { return None; }
    Some(Artifact { bytes: count.parse().ok()?, sha256: hex(sha, false)? })
}

fn volume(text: &str) -> Option<Volume> {
    let (part, fs) = text.split_once(' ')?;
    Some(Volume { partuuid: hex(part, true)?, fs_uuid: hex(fs, true)? })
}

fn version(text: &str) -> Option<[u8; VERSION_BYTES]> {
    let name = text.as_bytes();
    if !name.iter().all(u8::is_ascii_graphic) { return None; }
    let mut version = [0; VERSION_BYTES];
    version.get_mut(..name.len())?.copy_from_slice(name);
    Some(version)
}

fn plan(text: &str) -> Option<Deployment> {
    let mut lines = text.strip_suffix('\n')?.split('\n');
    let item = Deployment {
        version: version(lines.next()?.strip_prefix("MRDROOT 1 ")?)?,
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
fn sha256(mut source: impl Read) -> io::Result<[u8; 32]> {
    #[cfg(not(mrd_offline_root))]
    let mut child = Command::new("sha256sum").env("LC_ALL", "C")
        .stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    #[cfg(mrd_offline_root)] let mut child = system_package::checksum()?;
    let sent = match child.stdin.take() {
        Some(mut sink) => io::copy(&mut source, &mut sink),
        None => Err(io::Error::other("missing sha256sum input pipe")),
    };
    let result = child.wait_with_output()?;
    sent?;
    if !result.status.success() { return Err(io::Error::other("sha256sum failed")); }
    std::str::from_utf8(&result.stdout).ok()
        .and_then(|s| s.strip_suffix("  -\n"))
        .and_then(|s| hex(s, false))
        .ok_or_else(|| io::Error::other("invalid sha256sum result"))
}

fn verify_artifact(path: &str, expected: Artifact) -> io::Result<()> {
    if sha256(regular(path, expected.bytes)?)? != expected.sha256 {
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

fn publish(path: &str, pending: &str, bytes: &[u8],
           check: impl FnOnce(&str) -> io::Result<()>) -> io::Result<()> {
    // Require an exclusive workspace. Never truncate an existing file and
    // never publish the name until the private copy has been read back.
    let mut file = OpenOptions::new().write(true).create_new(true).mode(0o600).open(pending)?;
    let result = (|| {
        file.write_all(bytes)?;
        file.set_permissions(Permissions::from_mode(0o444))?;
        file.sync_all()?;
        drop(file);
        check(pending)?;
        fs::hard_link(pending, path)
    })();
    result.and(fs::remove_file(pending))
}

fn slot(image: &[u8]) -> io::Result<usize> {
    install_pe::locate(image)
        .filter(|&(_, _, end)| end <= image.len())
        .map(|(offset, _, _)| offset)
        .ok_or_else(|| io::Error::other("expected a deployment PE with one .mrdroot slot"))
}

fn verify_sealed(path: &str, receipt: Artifact, base: Artifact, record: &[u8; SIZE],
                 #[cfg(mrd_offline_root)] keep: Option<&mut system_package::ImageRequest>) -> io::Result<()> {
    if receipt.bytes != base.bytes { return Err(io::Error::other("sealed PE length differs from plan")); }
    let mut file = regular(path, base.bytes)?;
    #[cfg(mrd_offline_login)]
    if let Some(req) = keep.as_ref() { req.guard(path, &file, base.bytes)?; }
    if file.metadata()?.mode() & 0o7777 != 0o444 { return Err(io::Error::other("expected read-only PE")); }
    let mut image = vec![0; base.bytes as usize];
    file.read_exact(&mut image)?;
    if sha256(&image[..])? != receipt.sha256 { return Err(io::Error::other("sealed PE SHA-256 check failed")); }
    let at = slot(&image)?;
    if &image[at..at + SIZE] != record { return Err(io::Error::other("deployment record differs from plan")); }

    // Hash the original file layout, including all padding, without
    // changing the input or substituting bytes from another PE.
    let original = image[..at].chain(&[0; SIZE][..]).chain(&image[at + SIZE..]);
    if sha256(original)? != base.sha256 { return Err(io::Error::other("base PE SHA-256 check failed")); }
    #[cfg(mrd_offline_root)]
    if let Some(req) = keep {
        check_end(path, &mut file, base.bytes)?;
        #[cfg(mrd_offline_login)] req.guard(path, &file, base.bytes)?;
        req.pe = image;
    }
    Ok(())
}
fn seal(base: Artifact, record: &[u8; SIZE]) -> io::Result<()> {
    let mut image = vec![0; base.bytes as usize];
    regular("kernel.base", base.bytes)?.read_exact(&mut image)?;
    let at = slot(&image)?;
    let body = &mut image[at..at + SIZE];
    if body != [0; SIZE] { return Err(io::Error::other("expected a zero-filled .mrdroot slot")); }
    body.copy_from_slice(record);
    let receipt = Artifact { bytes: base.bytes, sha256: sha256(&image[..])? };
    publish(SEALED, ".kernel.sealed.pending", &image,
            |path| verify_sealed(path, receipt, base, record, #[cfg(mrd_offline_root)] None))?;
    report("sealed", receipt)
}

fn report(role: &str, receipt: Artifact) -> io::Result<()> {
    let mut out = io::stdout().lock();
    write!(out, "{role} {} ", receipt.bytes)?;
    for b in receipt.sha256 { write!(out, "{b:02x}")?; }
    writeln!(out)
}

enum Action { Pack, Check, Seal, Verify(Artifact) }

fn run() -> io::Result<()> {
    let usage = || io::Error::other(format!(
        "usage: {TOOL} manifest < system.plan\n\
         or: {TOOL} (pack|check|check-system|seal|verify BYTES SHA256|verify-system BYTES SHA256) < approved.plan"));
    let args: Vec<_> = env::args_os().skip(1).take(ARG_LIMIT).collect();
    let args = args.as_slice(); // one extra slot rejects trailing arguments
    // Retain the same checked PE for both image variants.
    #[cfg(mrd_offline_root)] let (args, mut image) = system_package::image_option(args)?;
    #[cfg(mrd_pinned_programs)] let (args, show_layout) = match args {
        [cmd, _, _, flag] if cmd == "verify-system" && flag == "--target-layout" => (&args[..3], true),
        _ => (args, false),
    };
    let (action, system) = match args {
        [cmd] if cmd == "manifest" => return system_package::create(),
        [cmd] if cmd == "pack" => (Action::Pack, false),
        [cmd] if cmd == "check" || cmd == "check-system" => (Action::Check, cmd == "check-system"),
        [cmd] if cmd == "seal" => (Action::Seal, false),
        [cmd, count, sha] if cmd == "verify" || cmd == "verify-system" => {
            let receipt = fields(count.to_str().ok_or_else(usage)?, sha.to_str().ok_or_else(usage)?);
            (Action::Verify(receipt.ok_or_else(usage)?), cmd == "verify-system")
        }
        _ => return Err(usage()),
    };
    let mut text = String::new();
    io::stdin().take(PLAN_MAX + 1).read_to_string(&mut text)?;
    if text.len() as u64 > PLAN_MAX { return Err(io::Error::other("plan exceeds 512 bytes")); }
    let expected = plan(&text).ok_or_else(|| io::Error::other("invalid deployment plan syntax"))?;
    let bytes = expected.encode().ok_or_else(|| io::Error::other("invalid version, artifact or volume identity"))?;
    if let Action::Verify(receipt) = action {
        verify_sealed(SEALED, receipt, expected.kernel, &bytes, #[cfg(mrd_offline_root)] image.as_mut())?;
    } else {
        if matches!(action, Action::Check | Action::Seal) { verify_record(RECORD, &expected)?; }
        verify_artifact("kernel.base", expected.kernel)?;
    }
    verify_early("early.img", expected.early, #[cfg(mrd_offline_root)] image.as_ref())?;
    // The build-specific tool has no opaque fallback, even for pack,
    // seal or a receiver using the shorter check / verify spelling.
    if system || cfg!(mrd_pinned_programs) {
        system_package::check(&expected, #[cfg(mrd_offline_root)] image)?;
    } else {
        verify_artifact("system.manifest", expected.manifest)?;
    }
    match action {
        Action::Pack => publish(RECORD, ".installed-root.v1.pending", &bytes,
                                |path| verify_record(path, &expected)),
        Action::Seal => seal(expected.kernel, &bytes),
        #[cfg(mrd_pinned_programs)]
        Action::Verify(_) if show_layout => {
            let rows = system_package::target_layout(expected.home.is_some())?;
            let mut out = io::stdout().lock();
            out.write_all(&rows)?;
            out.flush()
        }
        Action::Check | Action::Verify(_) => Ok(()),
    }
}

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{TOOL}: {error}");
            ExitCode::FAILURE
        }
    }
}

// Keep the same plan-bounded PE (at most 32 MiB), not a path. Check EOF
// and that both names still refer to the handles used for those reads.
// This is not a substitute for the exclusive receiver directory.
#[cfg(mrd_offline_root)]
fn check_end(path: &str, file: &mut File, bytes: u64) -> io::Result<()> {
    let named = fs::symlink_metadata(path)?;
    let opened = file.metadata()?;
    if file.read(&mut [0])? != 0 || !named.is_file() || !opened.is_file() ||
        named.dev() != opened.dev() || named.ino() != opened.ino() ||
        opened.nlink() != 1 || opened.len() != bytes || named.len() != bytes {
        return Err(io::Error::other(format!("{path}: receiver input changed")));
    }
    Ok(())
}

#[cfg(not(mrd_offline_root))]
use verify_artifact as verify_early;

#[cfg(mrd_offline_root)]
fn verify_early(path: &str, spec: Artifact, root_pe: Option<&system_package::ImageRequest>) -> io::Result<()> {
    let Some(req) = root_pe else { return verify_artifact(path, spec); };
    let embedded = install_pe::embedded_early(&req.pe)
        .filter(|bytes| bytes.len() as u64 == spec.bytes)
        .ok_or_else(|| io::Error::other("expected one matching read-only .early section"))?;
    let mut file = regular(path, spec.bytes)?;
    #[cfg(mrd_offline_login)] req.guard(path, &file, spec.bytes)?;
    let mut data = vec![0; embedded.len()];
    file.read_exact(&mut data)?;
    check_end(path, &mut file, spec.bytes)?;
    #[cfg(mrd_offline_login)] req.guard(path, &file, spec.bytes)?;
    if sha256(&data[..])? != spec.sha256 || data != embedded {
        return Err(io::Error::other("early.img does not match the plan and embedded image"));
    }
    Ok(())
}

#[cfg(not(mrd_offline_root))] const ARG_LIMIT: usize = 5;
#[cfg(mrd_offline_root)] const ARG_LIMIT: usize = 10;
