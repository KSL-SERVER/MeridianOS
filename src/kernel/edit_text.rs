// The maintenance editor's ASCII draft operations. Shared by RAMFS and FAT32
// as private source, with no change to either provider's storage or save path.
const HELP: (&str, &str, &str) = (
    "Append text | :n number  :r N [text] replace  :i N [text] insert  :d [N] delete\n:p print  :clear erase  :wq save  :q cancel  :: literal colon\n",
    "追加文本 | :n 行号  :r N [文本] 改行  :i N [文本] 加行  :d [N] 删除\n:p 查看  :clear 清空  :wq 保存  :q 取消  :: 输入 :\n",
    "追加文字 | :n 行號  :r N [文字] 改行  :i N [文字] 加行  :d [N] 刪除\n:p 查看  :clear 清空  :wq 儲存  :q 取消  :: 輸入 :\n",
);
const INVALID: (&str, &str, &str) = (
    "Invalid line number or arguments. Draft unchanged.\n",
    "行号或参数无效，原文保留。\n", "行號或參數無效，原文保留。\n",
);
#[cfg(not(os_ramfs_pages))]
const TOO_LARGE: (&str, &str, &str) = (
    "File exceeds 1024 bytes. Line rejected.\n",
    "文件超过 1024 字节，本行未写入。\n", "檔案超過 1024 位元組，本行未寫入。\n",
);
#[cfg(os_ramfs_pages)]
const TOO_LARGE: (&str, &str, &str) = (
    "File exceeds 4096 bytes. Line rejected.\n",
    "文件超过 4096 字节，本行未写入。\n", "檔案超過 4096 位元組，本行未寫入。\n",
);
const EMPTY: (&str, &str, &str) = ("(empty)\n", "（空）\n", "（空）\n");

fn message(lang: u32, text: (&'static str, &'static str, &'static str)) -> &'static [u8] {
    match lang { 2 => text.1, 3 => text.2, _ => text.0 }.as_bytes()
}

pub(super) fn help(lang: u32) -> &'static [u8] { message(lang, HELP) }

fn number(n: usize, emit: &mut impl FnMut(&[u8])) {
    if n >= 10 { number(n / 10, emit); }
    emit(&[b'0' + (n % 10) as u8]);
}

// Each LF ends one row, including when its text is empty; a nonempty
// unterminated suffix is a row too. There is no phantom row after a final LF.
fn lines(body: &[u8]) -> impl Iterator<Item = &[u8]> {
    body.split_inclusive(|&byte| byte == b'\n')
}

fn numbered(body: &[u8], lang: u32, mut emit: impl FnMut(&[u8])) {
    if body.is_empty() { emit(message(lang, EMPTY)); }
    for (i, row) in lines(body).enumerate() {
        number(i + 1, &mut emit);
        emit(b": ");
        emit(row);
        if row.last() != Some(&b'\n') { emit(b"\n"); }
    }
}

#[derive(Clone, Copy)]
enum Change<'a> { Clear, Last, Delete(usize), Replace(usize, &'a [u8]), Insert(usize, &'a [u8]), Append(&'a [u8]) }

fn parse(line: &[u8]) -> Option<Change<'_>> {
    match line {
        b":clear" => Some(Change::Clear),
        b":d" => Some(Change::Last),
        [b':', b':', ..] => Some(Change::Append(line.get(1..)?)),
        [b':', b'n', b' ', ..] => None,
        [b':', op @ (b'd' | b'i' | b'r'), rest @ ..] if rest.is_empty() || rest.first() == Some(&b' ') => {
            let mut tail = rest;
            while let [b' ', more @ ..] = tail { tail = more; }
            let mut row = 0usize;
            let start = tail.len();
            while let [d @ b'0'..=b'9', more @ ..] = tail {
                row = row.checked_mul(10)?.checked_add(usize::from(*d - b'0'))?;
                tail = more;
            }
            if row == 0 || tail.len() == start { return None; }
            let text = match tail { [] => tail, [b' ', rest @ ..] => rest, _ => return None };
            match op {
                b'd' if text.iter().all(|&b| b == b' ') => Some(Change::Delete(row)),
                b'i' => Some(Change::Insert(row, text)),
                b'r' => Some(Change::Replace(row, text)),
                _ => None,
            }
        }
        _ => Some(Change::Append(line)),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Rejected { Invalid, TooLarge }

fn span(body: &[u8], row: usize, allow_append: bool) -> Option<(usize, usize)> {
    let mut first = 0;
    let mut count = 0;
    for bytes in lines(body) {
        count += 1;
        let end = first + bytes.len();
        if count == row { return Some((first, end)); }
        first = end;
    }
    (allow_append && count + 1 == row).then_some((first, first))
}

fn apply(data: &mut [u8], used: &mut usize, change: Change<'_>) -> Result<(), Rejected> {
    let body = data.get(..*used).ok_or(Rejected::Invalid)?;
    let (first, end, text, lead, trail) = match change {
        Change::Clear => (0, *used, b"".as_slice(), false, false),
        Change::Last => {
            let first = body.len() - lines(body).last().map_or(0, |row| row.len());
            (first, *used, b"".as_slice(), false, false)
        }
        Change::Delete(row) => {
            let (first, end) = span(body, row, false).ok_or(Rejected::Invalid)?;
            (first, end, b"".as_slice(), false, false)
        }
        Change::Replace(row, text) => {
            let (first, end) = span(body, row, false).ok_or(Rejected::Invalid)?;
            // Keep the old final-LF state unless an empty replacement needs
            // a separator to represent an actual final empty row.
            let trail = text.is_empty() || body.get(end - 1) == Some(&b'\n');
            (first, end, text, false, trail)
        }
        Change::Insert(row, text) => {
            let (first, _) = span(body, row, true).ok_or(Rejected::Invalid)?;
            let lead = first == *used && body.last().is_some_and(|&b| b != b'\n');
            (first, first, text, lead, true)
        }
        Change::Append(text) => {
            (*used, *used, text, body.last().is_some_and(|&b| b != b'\n'), true)
        }
    };
    let insert = text.len().checked_add(usize::from(lead) + usize::from(trail)).ok_or(Rejected::TooLarge)?;
    let new_used = (*used - (end - first)).checked_add(insert).ok_or(Rejected::TooLarge)?;
    if new_used > data.len() { return Err(Rejected::TooLarge); }
    let next = first + insert;
    // SAFETY: first <= end <= *used <= data.len(), and next plus the
    // remaining suffix length is new_used <= data.len(). The suffix ranges
    // may overlap. The separate input slice cannot alias this mutable draft.
    // All checks finish before the first byte is changed.
    unsafe {
        let base = data.as_mut_ptr();
        core::ptr::copy(base.add(end), base.add(next), *used - end);
        if lead { base.add(first).write(b'\n'); }
        core::ptr::copy_nonoverlapping(text.as_ptr(), base.add(first + usize::from(lead)), text.len());
        if trail { base.add(next - 1).write(b'\n'); }
    }
    *used = new_used;
    Ok(())
}

pub(super) fn command(data: &mut [u8], used: &mut usize, line: &[u8], lang: u32, mut emit: impl FnMut(&[u8])) {
    if line == b":n" {
        numbered(data.get(..*used).unwrap_or_default(), lang, emit);
        return;
    }
    match parse(line).ok_or(Rejected::Invalid).and_then(|change| apply(data, used, change)) {
        Ok(()) => (),
        Err(Rejected::Invalid) => emit(message(lang, INVALID)),
        Err(Rejected::TooLarge) => emit(message(lang, TOO_LARGE)),
    }
}
