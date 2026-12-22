// The Shell confirms protected paths and expands wildcards before sending
// one exact operand per call. Providers never interpret wildcard characters.
// In particular, the caller may use "--" for a name starting with '-'.
pub(super) struct Remove<'a> {
    pub(super) path: &'a [u8],
    pub(super) recursive: bool,
    pub(super) force: bool,
}

pub(super) fn parse(mut args: &[u8]) -> Option<Remove<'_>> {
    let (mut recursive, mut force) = (false, false);
    let (path, trailing) = loop {
        let (token, rest) = super::word(args);
        match token {
            b"--" => break super::word(rest),
            [b'-', flags @ ..] if !flags.is_empty() => {
                for c in flags {
                    match c {
                        b'r' | b'R' => recursive = true,
                        b'f' => force = true,
                        _ => return None,
                    }
                }
                args = rest;
            }
            _ => break (token, rest),
        }
    };
    // Reject structural names even with -f and even if an earlier path
    // component is missing. Never delete the resolved parent of "foo/..".
    let last = path.rsplit(|&c| c == b'/').find(|s| !s.is_empty())?;
    if !trailing.is_empty() || matches!(last, b"." | b"..") { return None; }
    Some(Remove { path, recursive, force })
}
