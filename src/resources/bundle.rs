// Offline producer for the existing, configured TTY tables. Not a firmware
// program. All generated C tokens are fixed punctuation or numeric literals.
mod profile;
use meridian_manifest as m;
use std::{env, ffi::{c_char, CStr}, io::{self, Read, Write}, process::ExitCode};

extern "C" {
    fn os_catalog_checksum_v1(p: *const u8, n: u32) -> u32;
    fn os_catalog_license_v1() -> *const c_char;
    fn os_catalog_glyph_v1(index: u32, rows: *mut u16) -> u16;
    fn os_catalog_count_v1() -> u32;
    fn os_catalog_string_v1(index: u32, lang: u32) -> *const c_char;
}

fn sum(b: &[u8]) -> u32 {
    // Every record passed here has already been bounded to <= 64 KiB.
    unsafe { os_catalog_checksum_v1(b.as_ptr(), b.len() as u32) }
}

fn require(ok: bool) -> io::Result<()> {
    if ok { Ok(()) } else { Err(io::ErrorKind::InvalidData.into()) }
}

fn source() -> io::Result<(Vec<u8>, Vec<u8>, u32)> {
    // SAFETY: catalog.c supplies only pointers to static NUL-terminated
    // literals compiled from this checkout. None come from the input file.
    let license = unsafe { os_catalog_license_v1() };
    require(!license.is_null())?;
    let mut font = unsafe {
        std::slice::from_raw_parts(license.cast::<u8>(), m::LICENSE)
    }.to_vec();
    require(CStr::from_bytes_with_nul(&font).is_ok())?;
    let mut previous = 0;
    for i in 0..m::GLYPHS {
        let mut rows = [0u16; 16];
        let code = unsafe { os_catalog_glyph_v1(i, rows.as_mut_ptr()) };
        require(code > previous && (0x800..0xfffe).contains(&code) &&
                char::from_u32(u32::from(code)).is_some())?;
        previous = code;
        font.extend(code.to_le_bytes());
        for row in rows { font.extend(row.to_le_bytes()); }
    }
    let count = unsafe { os_catalog_count_v1() };
    require((1..=m::MAX_MESSAGES).contains(&count))?;
    let mut messages = Vec::new();
    for i in 0..count {
        for lang in 0..3 {
            let p = unsafe { os_catalog_string_v1(i, lang) };
            require(!p.is_null())?;
            let bytes = unsafe { CStr::from_ptr(p) }.to_bytes();
            require(!bytes.is_empty() && std::str::from_utf8(bytes).is_ok() &&
                    (lang != 0 || bytes.is_ascii()) &&
                    bytes.iter().all(|&b| b == b'\n' || (b >= 32 && b != 127)))?;
            require(bytes.len() < m::LIMIT - m::HEADER - font.len() - messages.len())?;
            messages.extend(bytes);
            messages.push(0);
        }
    }
    Ok((font, messages, count))
}

fn bundle(src: &m::Catalog<'_>) -> Vec<u8> {
    let size = m::HEADER + src.font.len() + src.messages.len();
    let mut out = Vec::with_capacity(size);
    out.extend(m::MAGIC);
    out.extend(1u16.to_le_bytes());
    out.extend((m::HEADER as u16).to_le_bytes());
    for n in [size as u32, 2, 0] { out.extend(n.to_le_bytes()); }
    let mut offset = m::HEADER;
    for (tag, payload, count) in [(b"FONT", src.font, m::GLYPHS), (b"LANG", src.messages, src.count)] {
        out.extend(tag);
        for n in [offset as u32, payload.len() as u32, count, sum(payload)] {
            out.extend(n.to_le_bytes());
        }
        offset += payload.len();
    }
    out.extend(src.font);
    out.extend(src.messages);
    out
}

// Use three octal digits per byte. Even quotes, '#' and backslashes in the
// original text cannot become C syntax, identifiers, or adjacent escape digits.
fn literal(out: &mut impl Write, b: &[u8]) -> io::Result<()> {
    out.write_all(b"\"")?;
    for v in b { write!(out, "\\{v:03o}")?; }
    out.write_all(b"\"")
}

fn font_table(out: &mut impl Write, data: &[u8]) -> io::Result<()> {
    for part in data[..m::LICENSE - 1].chunks(48) {
        literal(out, part)?;
        out.write_all(b"\n")?;
    }
    out.write_all(b", {\n")?;
    for row in data[m::LICENSE..].chunks_exact(34) {
        write!(out, "{{{},{{", u16::from_le_bytes([row[0], row[1]]))?;
        for pair in row[2..].chunks_exact(2) {
            write!(out, "{},", u16::from_le_bytes([pair[0], pair[1]]))?;
        }
        out.write_all(b"}},\n")?;
    }
    out.write_all(b"}\n")
}

fn locale_table(out: &mut impl Write, data: &[u8]) -> io::Result<()> {
    for (n, s) in data[..data.len()-1].split(|&b| b == 0).enumerate() {
        if n % 3 == 0 { out.write_all(b"{")?; }
        literal(out, s)?;
        if n % 3 == 2 { out.write_all(b"},\n")?; } else { out.write_all(b",")?; }
    }
    Ok(())
}

fn run(mode: &str) -> io::Result<()> {
    let (font, messages, count) = source()?;
    let trusted = m::Catalog { font: &font, messages: &messages, count };
    if matches!(mode, "fat16" | "fat32") {
        return profile::check(io::stdin().lock(), mode == "fat16", &bundle(&trusted));
    }
    let mut bytes = Vec::new();
    if mode == "pack" {
        bytes = bundle(&trusted);
    } else {
        io::stdin().lock().take((m::LIMIT + 1) as u64).read_to_end(&mut bytes)?;
    }
    let checked = m::verify(&bytes, trusted, sum).ok_or(io::ErrorKind::InvalidData)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    match mode {
        "pack" => out.write_all(&bytes)?,
        "check" => (),
        "header" => {
            writeln!(out, "#define MRD_DATA_BYTES {}u", bytes.len())?;
            write!(out, "static const uint8_t expected_header[] = {{")?;
            for byte in &bytes[..m::HEADER] { write!(out, "{byte},")?; }
            writeln!(out, "}};")?;
        }
        "font" => font_table(&mut out, checked.font)?,
        "locale" => locale_table(&mut out, checked.messages)?,
        _ => return Err(io::ErrorKind::InvalidInput.into()),
    }
    out.flush()
}

fn main() -> ExitCode {
    let mut args = env::args_os().skip(1);
    let mode = args.next().and_then(|s| s.into_string().ok()).unwrap_or_default();
    if args.next().is_some() || !matches!(&*mode, "pack" | "check" | "header" | "fat16" | "fat32" | "font" | "locale") {
        eprintln!("usage: mrd-resource pack|check|header|fat16|fat32|font|locale (stdin/stdout)");
        return ExitCode::from(2);
    }
    if let Err(e) = run(&mode) {
        eprintln!("mrd-resource: {mode} failed: {e}");
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
