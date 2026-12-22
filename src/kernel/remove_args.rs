// Internal provider parser. The Shell expands globs, handles GNU options
// and passes one literal operand at a time. This also serves direct callers.
pub(super) struct Remove<'a> {
    pub(super) path: &'a [u8],
    pub(super) recursive: bool,
    pub(super) force: bool,
    pub(super) directory: bool,
}

pub(super) fn parse(mut args: &[u8]) -> Option<Remove<'_>> {
    let (mut recursive, mut force, mut directory) = (false, false, false);
    let (path, trailing) = loop {
        let (token, rest) = super::word(args);
        match token {
            b"--" => break super::word(rest),
            [b'-', flags @ ..] if !flags.is_empty() => {
                for c in flags {
                    match c {
                        b'r' | b'R' => recursive = true,
                        b'f' => force = true,
                        b'd' => directory = true,
                        _ => return None,
                    }
                }
                args = rest;
            }
            _ => break (token, rest),
        }
    };
    // Dot and dot-dot must never be removed, even with -f.
    let last = path.rsplit(|&c| c == b'/').find(|s| !s.is_empty())?;
    if !trailing.is_empty() || matches!(last, b"." | b"..") { return None; }
    Some(Remove { path, recursive, force, directory })
}
