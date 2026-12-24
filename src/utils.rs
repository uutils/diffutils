// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

use crate::bre::Bre;
use crate::params::{IgnoreWhiteSpace, Params};
use regex::Regex;
use std::{
    borrow::Cow,
    ffi::{OsStr, OsString},
    io::Write,
};
use unicode_width::UnicodeWidthStr;

/// Write the input line to an output stream, replacing tabs by spaces.
/// Correctly handle multi-bytes characters.
/// The spaces are written in small chunks, so a huge tab size does not
/// need a huge buffer.
/// This assumes that line does not contain any line breaks (if it does, the result is undefined).
///
/// The column moves the way it would on a terminal: a carriage return goes
/// back to the start of the line, and `marker` (the `< ` or `! ` in front of
/// the line) is written again after it when more text follows. A backspace
/// goes one column back, or is dropped at the start of the line, and other
/// control characters take no room.
pub fn do_expand_tabs<W: Write>(
    output: &mut W,
    line: &[u8],
    tabsize: usize,
    marker: &[u8],
) -> std::io::Result<()> {
    const SPACES: [u8; 64] = [b' '; 64];
    let mut column = 0;
    let mut rest = line;
    while !rest.is_empty() {
        let text_len = rest
            .iter()
            .position(u8::is_ascii_control)
            .unwrap_or(rest.len());
        let (text, after) = rest.split_at(text_len);
        column += text_width(text);
        output.write_all(text)?;
        let Some((&control, after)) = after.split_first() else {
            break;
        };
        match control {
            b'\t' => {
                let mut spaces = tabsize - column % tabsize;
                column += spaces;
                while spaces > 0 {
                    let n = spaces.min(SPACES.len());
                    output.write_all(&SPACES[..n])?;
                    spaces -= n;
                }
            }
            b'\r' => {
                column = 0;
                output.write_all(&[control])?;
                if !after.is_empty() {
                    output.write_all(marker)?;
                }
            }
            b'\x08' if column == 0 => {}
            b'\x08' => {
                column -= 1;
                output.write_all(&[control])?;
            }
            _ => output.write_all(&[control])?,
        }
        rest = after;
    }
    Ok(())
}

/// Number of columns `text` takes, where bytes that are not valid UTF-8 take
/// one column each and control characters none.
fn text_width(text: &[u8]) -> usize {
    text.utf8_chunks()
        .map(|chunk| {
            let valid: usize = chunk
                .valid()
                .split(char::is_control)
                .map(UnicodeWidthStr::width)
                .sum();
            valid + chunk.invalid().len()
        })
        .sum()
}

/// Write `marker` (the `< ` or `! ` in front of the line, possibly empty) and
/// then a single line to an output stream, expanding tabs to space if necessary.
/// This assumes that line does not contain any line breaks
/// (if it does and tabs are to be expanded to spaces, the result is undefined).
pub fn do_write_line<W: Write>(
    output: &mut W,
    line: &[u8],
    expand_tabs: bool,
    tabsize: usize,
    marker: &[u8],
) -> std::io::Result<()> {
    output.write_all(marker)?;
    if expand_tabs {
        do_expand_tabs(output, line, tabsize, marker)
    } else {
        output.write_all(line)
    }
}

/// Returns the line with tabs expanded according to `tabsize` and terminal column rules.
fn expand_tabs_to_vec(line: &[u8], tabsize: usize) -> Vec<u8> {
    let mut expanded = Vec::with_capacity(line.len());
    let _ = do_expand_tabs(&mut expanded, line, tabsize, b"");
    expanded
}

/// Removes the carriage return from every line that ends in "\r\n", for
/// `--strip-trailing-cr`.
pub fn strip_trailing_cr(content: &[u8]) -> Vec<u8> {
    let mut stripped = Vec::with_capacity(content.len());
    for line in content.split_inclusive(|&c| c == b'\n') {
        match line.strip_suffix(b"\r\n") {
            Some(text) => {
                stripped.extend_from_slice(text);
                stripped.push(b'\n');
            }
            None => stripped.extend_from_slice(line),
        }
    }
    stripped
}

/// A line of text for diff comparison that can optionally ignore differences
/// caused by tab expansion (-E / --ignore-tab-expansion), case (-i) or white
/// space (-Z, -b, -w).
#[derive(Debug)]
pub struct ComparisonLine<'a> {
    pub raw: &'a [u8],
    key: Cow<'a, [u8]>,
}

impl<'a> ComparisonLine<'a> {
    /// `posix` is whether `--ignore-case` folds only ASCII letters (see
    /// [`lowercase_key`]); it is looked up once per file, not per line.
    fn new(raw: &'a [u8], params: &Params, posix: bool) -> Self {
        let expanded =
            if params.ignore_tab_expansion && (raw.contains(&b'\t') || raw.contains(&b'\x08')) {
                Cow::Owned(expand_tabs_to_vec(raw, params.tabsize))
            } else {
                Cow::Borrowed(raw)
            };
        let folded = if params.ignore_case {
            Cow::Owned(lowercase_key(&expanded, posix))
        } else {
            expanded
        };
        let key = match params.ignore_white_space {
            IgnoreWhiteSpace::None => folded,
            IgnoreWhiteSpace::Trailing => Cow::Owned(trim_trailing_white_space(&folded).to_vec()),
            IgnoreWhiteSpace::Change => Cow::Owned(squeeze_white_space(&folded)),
            IgnoreWhiteSpace::All => Cow::Owned(remove_white_space(&folded)),
        };
        Self { raw, key }
    }
}

fn ignore_case_is_posix(params: &Params) -> bool {
    params.ignore_case && is_posix_locale("LC_CTYPE")
}

/// Wraps `lines` for comparison according to `params`.
fn wrap_lines<'a>(
    lines: impl Iterator<Item = &'a [u8]>,
    params: &Params,
) -> Vec<ComparisonLine<'a>> {
    // Usually nothing is ignored; check that once per file, not per line.
    if params.compares_lines_as_is() {
        return lines
            .map(|raw| ComparisonLine {
                raw,
                key: Cow::Borrowed(raw),
            })
            .collect();
    }
    let posix = ignore_case_is_posix(params);
    lines
        .map(|line| ComparisonLine::new(line, params, posix))
        .collect()
}

/// Splits `content` into lines wrapped for comparison according to `params`.
pub fn comparison_lines<'a>(content: &'a [u8], params: &Params) -> Vec<ComparisonLine<'a>> {
    wrap_lines(content.split(|&c| c == b'\n'), params)
}

/// Splits `content` into inclusive lines (preserving trailing newlines) wrapped for comparison.
pub fn comparison_lines_inclusive<'a>(
    content: &'a [u8],
    params: &Params,
) -> Vec<ComparisonLine<'a>> {
    wrap_lines(content.split_inclusive(|&c| c == b'\n'), params)
}

impl<'a> std::ops::Deref for ComparisonLine<'a> {
    type Target = [u8];
    fn deref(&self) -> &Self::Target {
        self.raw
    }
}

impl<'a> PartialEq for ComparisonLine<'a> {
    fn eq(&self, other: &Self) -> bool {
        self.key == other.key
    }
}

/// Compares lines like [`diff::slice`], except that when only one of two
/// common lines lacks its newline, they are a deletion and an insertion.
/// `expected_missing_nl` and `actual_missing_nl` tell whether the last line of
/// each file lacks its newline.
pub fn compare_lines<'a, 'b>(
    expected: &'b [ComparisonLine<'a>],
    actual: &'b [ComparisonLine<'a>],
    expected_missing_nl: bool,
    actual_missing_nl: bool,
) -> Vec<diff::Result<&'b ComparisonLine<'a>>> {
    let mut edits = diff::slice(expected, actual);
    if expected_missing_nl || actual_missing_nl {
        let is_last = |line, lines: &'b [ComparisonLine<'a>]| {
            lines.last().is_some_and(|last| std::ptr::eq(line, last))
        };
        let change = edits.iter().rposition(|edit| match edit {
            diff::Result::Both(old, new) => {
                (expected_missing_nl && is_last(*old, expected))
                    != (actual_missing_nl && is_last(*new, actual))
            }
            _ => false,
        });
        if let Some(index) = change {
            if let diff::Result::Both(old, new) = edits[index] {
                edits.splice(
                    index..=index,
                    [diff::Result::Left(old), diff::Result::Right(new)],
                );
            }
        }
    }
    edits
}

/// Whether every line matches at least one of the `-I` patterns, so that a
/// change made of these lines is to be ignored.
pub fn all_lines_match<'a>(lines: impl IntoIterator<Item = &'a [u8]>, patterns: &[Bre]) -> bool {
    !patterns.is_empty()
        && lines
            .into_iter()
            .all(|line| patterns.iter().any(|pattern| pattern.is_match(line)))
}

/// Whether the change starting at the first of `edits` is to be ignored because
/// all its lines match the `-I` patterns.
pub fn is_ignored_change(edits: &[diff::Result<&ComparisonLine>], patterns: &[Bre]) -> bool {
    let lines = edits.iter().map_while(|edit| match edit {
        diff::Result::Left(line) | diff::Result::Right(line) => Some(line.raw),
        diff::Result::Both(..) => None,
    });
    all_lines_match(lines, patterns)
}

/// The largest number of common lines before a change that still lets it join
/// the previous hunk of the context or unified format. Like GNU diff, that is
/// twice the context size, but an ignored change only joins a hunk that already
/// reaches it with its trailing context.
pub fn max_hunk_gap(context_size: usize, ignored: bool) -> usize {
    if ignored {
        context_size.saturating_sub(1)
    } else {
        2 * context_size
    }
}

/// The marker to write before a line of the normal, context or unified
/// format: `prefix`, without its trailing blanks if `line` is empty and
/// `--suppress-blank-empty` is given.
pub fn line_prefix<'a>(prefix: &'a [u8], line: &[u8], params: &Params) -> &'a [u8] {
    if params.suppress_blank_empty && line.is_empty() {
        prefix.trim_ascii_end()
    } else {
        prefix
    }
}

/// Quotes a file name for the headers of the diff output: a name containing
/// spaces, double quotes, backslashes, control characters or non-ASCII bytes
/// is written between double quotes with C-style escapes, other names are
/// written as is. On Windows, backslashes separate path components and are
/// left alone.
#[must_use]
pub fn quote_file_name(name: &[u8]) -> Cow<'_, [u8]> {
    const SPECIAL_BACKSLASH: bool = cfg!(not(windows));
    let needs_quotes = |byte: u8| {
        byte <= b' ' || byte == b'"' || (byte == b'\\' && SPECIAL_BACKSLASH) || byte >= 0x80
    };
    if !name.iter().copied().any(needs_quotes) {
        return Cow::Borrowed(name);
    }
    let mut quoted = Vec::with_capacity(name.len() + 8);
    quoted.push(b'"');
    for &byte in name {
        let escape = match byte {
            b'"' => b'"',
            b'\\' if SPECIAL_BACKSLASH => b'\\',
            0x07 => b'a',
            0x08 => b'b',
            b'\t' => b't',
            b'\n' => b'n',
            0x0b => b'v',
            0x0c => b'f',
            b'\r' => b'r',
            b' ' => {
                quoted.push(b' ');
                continue;
            }
            byte if needs_quotes(byte) => {
                quoted.extend_from_slice(format!("\\{byte:03o}").as_bytes());
                continue;
            }
            byte => {
                quoted.push(byte);
                continue;
            }
        };
        quoted.extend_from_slice(&[b'\\', escape]);
    }
    quoted.push(b'"');
    Cow::Owned(quoted)
}

/// Appends a file header line of the context or unified formats, such as
/// `--- name\ttimestamp`, to `output`. A label replaces both the name and the
/// timestamp, and is written as it is, without quoting.
pub fn write_file_header(
    output: &mut Vec<u8>,
    marker: &str,
    name: &OsStr,
    label: Option<&OsStr>,
    timestamp: &str,
) {
    output.extend_from_slice(marker.as_bytes());
    output.push(b' ');
    if let Some(label) = label {
        output.extend_from_slice(label.as_encoded_bytes());
    } else {
        output.extend_from_slice(&quote_file_name(name.as_encoded_bytes()));
        output.push(b'\t');
        output.extend_from_slice(timestamp.as_bytes());
    }
    output.push(b'\n');
}

/// Puts `name` between single quotes, writing a quote in it as `'\''`.
#[must_use]
pub fn single_quote(name: &[u8]) -> Vec<u8> {
    let mut quoted = Vec::with_capacity(name.len() + 2);
    quoted.push(b'\'');
    for &byte in name {
        if byte == b'\'' {
            quoted.extend_from_slice(br"'\''");
        } else {
            quoted.push(byte);
        }
    }
    quoted.push(b'\'');
    quoted
}

/// Quotes a command line argument the way a shell would need it, for the
/// headers that repeat the options of a directory comparison.
#[must_use]
pub fn quote_shell_argument(arg: &[u8]) -> Cow<'_, [u8]> {
    const SPECIAL: &[u8] = b"^*?!=()|&;<>`\\'\"$[";
    let is_special = |byte: &u8| *byte <= b' ' || *byte == 0x7f || SPECIAL.contains(byte);
    let special_start = matches!(arg.first(), Some(b'~' | b'#'));
    if !special_start && !arg.iter().any(is_special) && !arg.is_empty() {
        return Cow::Borrowed(arg);
    }
    let mut quoted = Vec::with_capacity(arg.len() + 2);
    let only_single_quotes = arg
        .iter()
        .filter(|byte| is_special(byte))
        .all(|&byte| byte == b'\'');
    if arg.contains(&b'\'') && only_single_quotes {
        quoted.push(b'"');
        quoted.extend_from_slice(arg);
        quoted.push(b'"');
    } else {
        quoted.push(b'\'');
        for &byte in arg {
            if byte == b'\'' {
                quoted.extend_from_slice(b"'\\''");
            } else {
                quoted.push(byte);
            }
        }
        quoted.push(b'\'');
    }
    Cow::Owned(quoted)
}

/// Returns whether both paths lead to the same file.
///
/// On Unix this compares what stat() reports and never opens the files:
/// opening a FIFO just to identify it would take its writer away from the
/// read that follows.
pub fn is_same_file(from: &OsStr, to: &OsStr) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        match (std::fs::metadata(from), std::fs::metadata(to)) {
            (Ok(from), Ok(to)) => from.dev() == to.dev() && from.ino() == to.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        same_file::is_same_file(from, to).unwrap_or(false)
    }
}

/// Returns `name` in lowercase, to match file names ignoring case.
pub fn fold_file_name_case(name: &OsStr) -> Vec<u8> {
    match name.to_str() {
        Some(name) => name.to_lowercase().into_bytes(),
        None => name.as_encoded_bytes().to_ascii_lowercase(),
    }
}

/// Finds the lines shown after hunk headers by `-F` and `-p`: the nearest
/// line of the old file preceding a hunk that matches one of the patterns.
pub struct FunctionLineFinder<'a> {
    lines: Vec<&'a [u8]>,
    patterns: &'a [Bre],
    /// Index of the first line not examined yet.
    next_line: usize,
    last_match: Option<&'a [u8]>,
}

impl<'a> FunctionLineFinder<'a> {
    /// Maximum number of bytes of a function line that are shown.
    const MAX_WIDTH: usize = 40;

    /// Returns `None` when there are no patterns, so no function lines.
    pub fn new(old_text: &'a [u8], patterns: &'a [Bre]) -> Option<Self> {
        if patterns.is_empty() {
            return None;
        }
        Some(Self {
            lines: old_text.split(|&byte| byte == b'\n').collect(),
            patterns,
            next_line: 0,
            last_match: None,
        })
    }

    /// Returns the text to show after the header of a hunk starting at
    /// `first_line` (1-based) of the old file, if any. Hunks must be queried
    /// in increasing order.
    pub fn find(&mut self, first_line: usize) -> Option<Vec<u8>> {
        let end = first_line.saturating_sub(1).min(self.lines.len());
        for line in &self.lines[self.next_line.min(end)..end] {
            if self.patterns.iter().any(|pattern| pattern.is_match(line)) {
                self.last_match = Some(line);
            }
        }
        self.next_line = self.next_line.max(end);
        let line = self.last_match?;
        let start = line
            .iter()
            .position(|&byte| !is_white_space(byte))
            .unwrap_or(line.len());
        let line = &line[start..];
        let line = &line[..line.len().min(Self::MAX_WIDTH)];
        Some(trim_trailing_white_space(line).to_vec())
    }
}

/// How a modification time is rendered in a diff header.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum TimestampStyle {
    /// `2026-03-05 07:08:09.500000000 +0100`
    Iso,
    /// `Thu Mar  5 07:08:09 2026`
    Traditional,
}

/// Returns whether the locale selected for `category` (e.g. `LC_TIME`) is the
/// POSIX one, following the `LC_ALL` > category > `LANG` precedence, where an
/// empty variable counts as unset.
pub fn is_posix_locale(category: &str) -> bool {
    let locale = ["LC_ALL", category, "LANG"]
        .into_iter()
        .find_map(|name| std::env::var(name).ok().filter(|value| !value.is_empty()))
        .unwrap_or_else(|| "C".to_string());
    locale == "C" || locale == "POSIX"
}

/// Retrieves the modification time of the input file specified by file path
/// A file that was `missing` and compared as empty is dated at the Unix Epoch.
/// If an error occurs, it returns the current system time
pub fn get_modification_time(file_path: &str, style: TimestampStyle, missing: bool) -> String {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    let modification_time: SystemTime = if missing {
        UNIX_EPOCH
    } else {
        fs::metadata(file_path)
            .and_then(|m| m.modified())
            .unwrap_or(SystemTime::now())
    };

    let zoned =
        jiff::ZonedDateTime::try_from(modification_time).unwrap_or(jiff::ZonedDateTime::now());
    let format = match style {
        TimestampStyle::Iso => "%Y-%m-%d %H:%M:%S.%9f %z",
        TimestampStyle::Traditional => "%a %b %e %H:%M:%S %Y",
    };
    zoned.strftime(format).to_string()
}

pub fn format_failure_to_read_input_file(
    executable: &OsString,
    filepath: &OsString,
    error: &std::io::Error,
) -> String {
    // std::io::Error's display trait outputs "{detail} (os error {code})"
    // but we want only the {detail} (error string) part
    let error_code_re = Regex::new(r"\ \(os\ error\ \d+\)$").unwrap();
    format!(
        "{}: {}: {}",
        executable.to_string_lossy(),
        filepath.to_string_lossy(),
        error_code_re.replace(error.to_string().as_str(), ""),
    )
}

pub fn report_failure_to_read_input_file(
    executable: &OsString,
    filepath: &OsString,
    error: &std::io::Error,
) {
    eprintln!(
        "{}",
        format_failure_to_read_input_file(executable, filepath, error)
    );
}

#[cfg(test)]
pub mod testcmds {
    // Command construction wrapper that provides some validation and non-obscure, "fail fast"
    // feedback and error messages.
    use std::any::Any;
    use std::io::Write;
    use std::panic::catch_unwind;
    use std::process::{Command, Stdio};
    use std::sync::LazyLock;

    pub struct CmdFactory {
        cmd: &'static str,
        validated_once: LazyLock<Result<(), String>>,
        validate: fn(&CmdFactory) -> (),
    }

    impl CmdFactory {
        pub fn command(&self) -> Command {
            match &*self.validated_once {
                Ok(()) => Command::new(self.cmd),
                Err(errmsg) => panic!(
                    "'{}' validation failed in earlier thread/test: {}",
                    self.cmd, errmsg
                ),
            }
        }
        // "self" is not compatible with static initialization
        fn try_catch_validate(cmd: &CmdFactory) -> Result<(), String> {
            // Note catch_unwind() does _not_ hide error messages, stack traces, etc.
            catch_unwind(|| {
                (cmd.validate)(cmd);
            })
            .map_err(find_panic_message)
        }
    }

    fn find_panic_message(payload: Box<dyn Any + Send>) -> String {
        // https://github.com/rust-lang/rust/blob/1.95.0/library/std/src/panicking.rs#L771
        if let Some(&s) = payload.downcast_ref::<&'static str>() {
            String::from(s)
        } else if let Some(s) = payload.downcast_ref::<String>() {
            s.clone()
        } else {
            format!(
                "Unusual panic payload type {:?}, look for the first thread/test that failed",
                (*payload).type_id(),
            )
        }
    }

    pub static PATCH_CMD: CmdFactory = CmdFactory {
        cmd: if cfg!(target_os = "macos") {
            "gpatch" // brew install gpatch
        } else {
            "patch"
        },
        validated_once: LazyLock::new(|| CmdFactory::try_catch_validate(&PATCH_CMD)),

        validate: (|myself| {
            let output = Command::new(myself.cmd)
                .arg("--version")
                .output()
                .unwrap_or_else(|e| panic!("`{} --version` failed: {e:?}", myself.cmd));
            // Non-GNU versions have subtle differences. When some newlines are missing in some test
            // patches, the macOS version can even stall the whole test run.
            assert!(output.stdout.starts_with(b"GNU patch"));
            assert!(output.status.success());
        }),
    };

    pub static ED_CMD: CmdFactory = CmdFactory {
        cmd: "ed",
        validated_once: LazyLock::new(|| CmdFactory::try_catch_validate(&ED_CMD)),

        validate: (|myself| {
            let mut child = Command::new(myself.cmd)
                .arg("!echo hello_ed")
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("Failed to start 'ed' command");

            let mut stdin = child.stdin.take().unwrap();
            writeln!(stdin, "1p\nq").expect("Failed to send command to 'ed'");

            let output = child
                .wait_with_output()
                .expect("Failed to read 'ed' stdout");
            assert_eq!(String::from_utf8_lossy(&output.stdout), "9\nhello_ed\n");
        }),
    };
}

/// White space for `-Z`, `-b`, `-w` and `-F`: the bytes `isspace` accepts in
/// the C locale, which unlike `is_ascii_whitespace` include vertical tab. GNU
/// diff on Linux treats no other character as white space, not even in a UTF-8
/// locale.
fn is_white_space(byte: u8) -> bool {
    matches!(byte, b' ' | b'\t' | b'\n' | b'\x0b' | b'\x0c' | b'\r')
}

/// Drops the white space at the end of `line`.
fn trim_trailing_white_space(line: &[u8]) -> &[u8] {
    let end = line
        .iter()
        .rposition(|&byte| !is_white_space(byte))
        .map_or(0, |last| last + 1);
    &line[..end]
}

/// Drops the white space at the end of `line` and turns every other run of
/// white space into one space, for `-b`.
fn squeeze_white_space(line: &[u8]) -> Vec<u8> {
    let line = trim_trailing_white_space(line);
    let mut key = Vec::with_capacity(line.len());
    let mut in_white_space = false;
    for &byte in line {
        if !is_white_space(byte) {
            key.push(byte);
            in_white_space = false;
        } else if !in_white_space {
            key.push(b' ');
            in_white_space = true;
        }
    }
    key
}

/// Drops all the white space of `line`, for `-w`.
fn remove_white_space(line: &[u8]) -> Vec<u8> {
    let mut key = line.to_vec();
    key.retain(|&byte| !is_white_space(byte));
    key
}

/// Lowercases `raw` for `--ignore-case`: ASCII only when `posix`, or when `raw` is not UTF-8.
fn lowercase_key(raw: &[u8], posix: bool) -> Vec<u8> {
    match std::str::from_utf8(raw) {
        Ok(s) if !posix => s.to_lowercase().into_bytes(),
        _ => raw.to_ascii_lowercase(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn white_space_keys() {
        let line = b" a \t\x0b b\r\x0c ";
        assert_eq!(trim_trailing_white_space(line), b" a \t\x0b b");
        assert_eq!(squeeze_white_space(line), b" a b");
        assert_eq!(remove_white_space(line), b"ab");
        assert_eq!(squeeze_white_space(b" \t\n"), b"");
    }

    mod ignore_case {
        use super::*;

        #[test]
        fn basics() {
            assert_eq!(
                lowercase_key(b"Funky Stuff", false),
                lowercase_key(b"fUNKy stuFf", false)
            );
            assert_eq!(
                lowercase_key(b"hello", false),
                lowercase_key(b"HELLO", false)
            );
            assert_ne!(
                lowercase_key(b"hello", false),
                lowercase_key(b"world", false)
            );
            assert_eq!(lowercase_key(b"", false), lowercase_key(b"", false));
        }

        #[test]
        fn unicode_case_folding() {
            let s1 = "AĀȀΆΑАӐḀἈＡ𐐀-Δ".as_bytes();
            let s2 = "aāȁάαаӑḁἀａ𐐨-δ".as_bytes();
            assert_eq!(lowercase_key(s1, false), lowercase_key(s2, false));
            assert_ne!(lowercase_key(s1, true), lowercase_key(s2, true));
        }

        #[test]
        fn non_utf8() {
            assert_eq!(
                lowercase_key(b"\xffa", false),
                lowercase_key(b"\xffA", false)
            );
            assert_ne!(
                lowercase_key(b"\xffa", false),
                lowercase_key(b"\xfeA", false)
            );
        }
    }

    mod expand_tabs {
        use super::*;
        use pretty_assertions::assert_eq;
        use rstest::rstest;

        #[rstest]
        #[case::no_tabs(b"foo barr   baz", 8, b"", b"foo barr   baz")]
        #[case::tabsize_8(b"foo\tbarr\tbaz", 8, b"", b"foo     barr    baz")]
        #[case::tabsize_5(b"foo\tbarr\tbaz", 5, b"", b"foo  barr baz")]
        #[case::tabsize_2(b"foo\tbarr\tbaz", 2, b"", b"foo barr  baz")]
        #[case::multibyte_chars("foo\tépée\tbaz".as_bytes(), 8, b"", "foo     épée    baz".as_bytes())]
        #[case::emoji("foo\t😉\tbaz".as_bytes(), 5, b"", "foo  😉   baz".as_bytes())]
        // Note: The Woman Scientist emoji (👩‍🔬) is a ZWJ sequence combining
        // the Woman emoji (👩) and the Microscope emoji (🔬). On supported platforms
        // it is displayed as a single emoji and has a print size of 2 columns.
        // Terminal emulators tend to not support this, and display the two emojis
        // side by side, thus accounting for a print size of 4 columns, but the
        // unicode_width crate reports a correct size of 2.
        #[case::zwj_sequence("foo\t👩‍🔬\tbaz".as_bytes(), 6, b"", "foo   👩‍🔬    baz".as_bytes())]
        // [240, 240, 152, 137] is an invalid UTF-8 sequence, so it is handled as 4 bytes
        #[case::invalid_utf8(
            &[240, 240, 152, 137, 9, 102, 111, 111],
            8,
            b"",
            &[240, 240, 152, 137, 32, 32, 32, 32, 102, 111, 111]
        )]
        // Only the invalid byte counts as a column, not the whole chunk.
        #[case::invalid_byte_before_valid_char(b"\xff\xc3\xa9\tx", 4, b"< ", b"\xff\xc3\xa9  x")]
        // A carriage return restarts the line behind the marker again.
        #[case::carriage_return(b"ab\rc\td", 8, b"< ", b"ab\r< c       d")]
        #[case::two_carriage_returns(b"ab\r\r\tc", 4, b"< ", b"ab\r< \r<     c")]
        #[case::trailing_carriage_return(b"ab\r", 8, b"< ", b"ab\r")]
        #[case::carriage_return_then_tab(b"x\r\ty\r", 4, b"< ", b"x\r<     y\r")]
        // A backspace moves one column back, but not before the start.
        #[case::backspace(b"abc\x08d\te", 8, b"< ", b"abc\x08d     e")]
        #[case::backspaces_at_start(b"\x08\x08x\ty", 8, b"< ", b"x       y")]
        #[case::backspace_at_start(b"\x08x", 8, b"< ", b"x")]
        // Other control characters, C1 ones included, take no room.
        #[case::control_chars(b"a\x01\x7f\x1bb\tc", 8, b"< ", b"a\x01\x7f\x1bb      c")]
        #[case::c1_control_char("a\u{80}b\tc".as_bytes(), 4, b"< ", "a\u{80}b  c".as_bytes())]
        fn expansion(
            #[case] line: &[u8],
            #[case] tabsize: usize,
            #[case] marker: &[u8],
            #[case] expected: &[u8],
        ) {
            let mut output = Vec::new();
            assert!(do_expand_tabs(&mut output, line, tabsize, marker).is_ok());
            assert_eq!(output, expected);
        }

        #[test]
        fn huge_tabsize() {
            // The spaces are streamed to the writer, so the largest accepted
            // tab size neither overflows nor needs a huge buffer up front.
            let mut buf = [0u8; 1000];
            let mut output = &mut buf[..];
            assert!(
                do_expand_tabs(&mut output, b"a\tb\tc", crate::params::MAX_TABSIZE, b"").is_err()
            );
            let mut expected = b"a".to_vec();
            expected.resize(1000, b' ');
            assert_eq!(buf[..], expected[..]);
        }
    }

    mod quoting {
        use super::*;
        use pretty_assertions::assert_eq;
        use rstest::rstest;

        #[rstest]
        #[case::plain(b"src/main.rs", "src/main.rs")]
        #[case::shell_specials(b"why?*$'#~", "why?*$'#~")]
        #[case::space(b"two words", r#""two words""#)]
        #[case::double_quotes(b"say \"hi\"", r#""say \"hi\"""#)]
        #[case::control_escapes(b"\x07\x08\t\n\x0b\x0c\r", r#""\a\b\t\n\v\f\r""#)]
        #[case::octal_escape(b"\x1bx\x7f", "\"\\033x\x7f\"")]
        #[case::non_ascii("caf\u{e9}".as_bytes(), r#""caf\303\251""#)]
        #[case::invalid_utf8(b"\xfe", r#""\376""#)]
        fn file_names(#[case] name: &[u8], #[case] expected: &str) {
            assert_eq!(quoted_name(name), expected);
        }

        #[test]
        fn file_names_with_backslashes() {
            if cfg!(windows) {
                assert_eq!(quoted_name(b"C:\\temp"), r"C:\temp");
                assert_eq!(quoted_name(b"C:\\my docs"), r#""C:\my docs""#);
            } else {
                assert_eq!(quoted_name(b"C:\\temp"), r#""C:\\temp""#);
            }
        }

        fn quoted_name(name: &[u8]) -> String {
            String::from_utf8(quote_file_name(name).into_owned()).unwrap()
        }

        #[rstest]
        #[case::option("-u", "-u")]
        #[case::safe_punctuation("a,b:c@d%e+f{g}h]/i.j", "a,b:c@d%e+f{g}h]/i.j")]
        #[case::tilde_and_hash_inside("x~#", "x~#")]
        #[case::leading_tilde("~x", "'~x'")]
        #[case::leading_hash("#x", "'#x'")]
        #[case::regex("^fn (main|init)", "'^fn (main|init)'")]
        #[case::equals_sign("--width=9", "'--width=9'")]
        #[case::empty("", "''")]
        #[case::single_quote("don't", "\"don't\"")]
        #[case::single_quote_and_dollar("don't $pay", "'don'\\''t $pay'")]
        fn shell_arguments(#[case] arg: &str, #[case] expected: &str) {
            let quoted = String::from_utf8(quote_shell_argument(arg.as_bytes()).into_owned());
            assert_eq!(quoted.unwrap(), expected);
        }

        #[rstest]
        #[case::plain(b"plain", b"'plain'")]
        #[case::single_quote(b"it's", br"'it'\''s'")]
        #[case::empty(b"", b"''")]
        fn single_quotes(#[case] text: &[u8], #[case] expected: &[u8]) {
            assert_eq!(single_quote(text), expected);
        }
    }

    mod write_line {
        use super::*;
        use pretty_assertions::assert_eq;
        use rstest::rstest;

        #[rstest]
        #[case::no_tabs("foo bar baz", false, "foo bar baz")]
        #[case::tab_kept("foo bar\tbaz", false, "foo bar\tbaz")]
        #[case::tab_expanded("foo bar\tbaz", true, "foo bar baz")]
        fn basics(#[case] line: &str, #[case] expand_tabs: bool, #[case] expected: &str) {
            let mut output: Vec<u8> = Vec::new();
            assert!(do_write_line(&mut output, line.as_bytes(), expand_tabs, 8, b"").is_ok());
            assert_eq!(output, expected.as_bytes());
        }
    }

    mod modification_time {
        use super::*;

        #[test]
        fn set_time() {
            use std::time::SystemTime;
            use tempfile::NamedTempFile;

            let temp = NamedTempFile::new().unwrap();
            // set file modification time equal to current time
            let current = SystemTime::now();
            let _ = temp.as_file().set_modified(current);

            // format current time
            let zoned = jiff::ZonedDateTime::try_from(current).unwrap();
            let current: String = zoned.strftime("%Y-%m-%d %H:%M:%S.%9f %z").to_string();

            // verify
            assert_eq!(
                current,
                get_modification_time(&temp.path().to_string_lossy(), TimestampStyle::Iso, false)
            );
        }

        #[test]
        fn invalid_file() {
            use std::time::SystemTime;

            let invalid_file = "target/utils/invalid-file";

            // store current time before calling `get_modification_time`
            // Because the file is invalid, it will return SystemTime::now()
            // which will be greater than previously saved time
            let current_time = jiff::Timestamp::try_from(SystemTime::now()).unwrap();
            let m_time: jiff::Timestamp = jiff::ZonedDateTime::strptime(
                "%Y-%m-%d %H:%M:%S.%9f %z",
                get_modification_time(invalid_file, TimestampStyle::Iso, false),
            )
            .unwrap()
            .timestamp();

            assert!(m_time > current_time);
        }
    }
}
