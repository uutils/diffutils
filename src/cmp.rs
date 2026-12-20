// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

use crate::utils::{format_failure_to_read_input_file, is_posix_locale};
use std::env::ArgsOs;
use std::ffi::OsString;
use std::io::{BufRead, BufReader, BufWriter, Read, Write};
use std::iter::Peekable;
use std::process::ExitCode;
use std::{cmp, fs, io};

#[cfg(unix)]
use std::os::fd::{AsRawFd, FromRawFd};

#[cfg(unix)]
use std::os::unix::fs::MetadataExt;

/// for --bytes, so really large number limits can be expressed, like 1Y.
pub type BytesLimitU64 = u64;
// ignore initial is currently limited to u64, as take(skip) is used.
pub type SkipU64 = u64;

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Params {
    executable: OsString,
    from: OsString,
    to: OsString,
    print_bytes: bool,
    skip_a: Option<SkipU64>,
    skip_b: Option<SkipU64>,
    max_bytes: Option<BytesLimitU64>,
    verbose: bool,
    quiet: bool,
    help: bool,
    version: bool,
}

#[inline]
fn usage_string(executable: &str) -> String {
    format!("Usage: {executable} <from> <to>")
}

#[cfg(unix)]
fn is_stdout_dev_null() -> bool {
    let Ok(dev_null) = fs::metadata("/dev/null") else {
        return false;
    };

    let stdout_fd = io::stdout().lock().as_raw_fd();

    // SAFETY: we have exclusive access to stdout right now.
    let stdout_file = unsafe { fs::File::from_raw_fd(stdout_fd) };
    let Ok(stdout) = stdout_file.metadata() else {
        return false;
    };

    let is_dev_null = stdout.dev() == dev_null.dev() && stdout.ino() == dev_null.ino();

    // Don't let File close the fd. It's unfortunate that File doesn't have a leak_fd().
    std::mem::forget(stdout_file);

    is_dev_null
}

#[cfg(not(any(unix, target_os = "windows")))]
fn is_stdout_dev_null() -> bool {
    false
}

/// The multiplier for a size suffix of --ignore-initial or --bytes.
///
/// A unit letter (`k` or `K`, `M`, `G`, `T`, `P`, `E`, `Z`, `Y`) alone or
/// followed by `iB` is a power of 1024; followed by `B` it is a power of 1000.
fn size_suffix_multiplier(suffix: &str) -> Option<SkipU64> {
    let mut chars = suffix.chars();
    let exponent = match chars.next()? {
        'k' | 'K' => 1,
        'M' => 2,
        'G' => 3,
        'T' => 4,
        'P' => 5,
        'E' => 6,
        'Z' => 7,
        'Y' => 8,
        _ => return None,
    };
    let base: SkipU64 = match chars.as_str() {
        "" | "iB" => 1_024,
        "B" => 1_000,
        _ => return None,
    };
    // TODO saturating does not mimic GNU cmp behavior for values that do not
    // fit, it should be an error.
    Some(base.checked_pow(exponent).unwrap_or(SkipU64::MAX))
}

pub fn parse_params<I: Iterator<Item = OsString>>(mut opts: Peekable<I>) -> Result<Params, String> {
    let executable = opts.next().ok_or("Usage: <exe> <from> <to>".to_string())?;
    let executable_str = executable.to_string_lossy().to_string();

    // Sizes for --ignore-initial and --bytes, with the same unit suffixes.
    // Like GNU cmp, numbers are read as C integers: leading whitespace and a
    // single '+' are allowed, "0x" means hexadecimal, "0b" binary, and any
    // other leading '0' octal.
    let parse_size = |param: &str, option: &str, desc: &str| -> Result<SkipU64, String> {
        let whole = param;
        let param = param.trim_start_matches(|c| matches!(c, ' ' | '\t'..='\r'));
        let param = param.strip_prefix('+').unwrap_or(param);
        let (radix, param) = if let Some(hex) = param
            .strip_prefix("0x")
            .or_else(|| param.strip_prefix("0X"))
        {
            (16, hex)
        } else if let Some(bin) = param
            .strip_prefix("0b")
            .or_else(|| param.strip_prefix("0B"))
        {
            (2, bin)
        } else if param.starts_with('0') {
            (8, param)
        } else {
            (10, param)
        };
        let suffix_start = param
            .find(|c: char| !c.is_digit(radix))
            .unwrap_or(param.len());
        let (digits, suffix) = param.split_at(suffix_start);
        let invalid = || format!("{executable_str}: invalid --{option} value '{desc}'");

        // A suffix on its own, such as "KiB", stands for one unit.
        let num = if !suffix.is_empty() && suffix == whole {
            1
        } else {
            match SkipU64::from_str_radix(digits, radix) {
                Ok(num) => num,
                Err(e) if *e.kind() == std::num::IntErrorKind::PosOverflow => SkipU64::MAX,
                Err(_) => return Err(invalid()),
            }
        };

        if suffix.is_empty() {
            return Ok(num);
        }
        let multiplier = size_suffix_multiplier(suffix).ok_or_else(invalid)?;
        Ok(num.checked_mul(multiplier).unwrap_or(SkipU64::MAX))
    };

    let mut params = Params {
        executable,
        ..Default::default()
    };
    let mut from = None;
    let mut to = None;
    let mut skip_pos1 = None;
    let mut skip_pos2 = None;
    while let Some(param) = opts.next() {
        if param == "--" {
            break;
        }
        if param == "-" {
            if from.is_none() {
                from = Some(param);
            } else if to.is_none() {
                to = Some(param);
            } else {
                return Err(usage_string(&executable_str));
            }
            continue;
        }
        if param == "-b" || param == "--print-bytes" {
            params.print_bytes = true;
            continue;
        }
        if param == "-l" || param == "--verbose" {
            params.verbose = true;
            continue;
        }
        if param == "-lb" || param == "-bl" {
            params.print_bytes = true;
            params.verbose = true;
            continue;
        }

        let param_str = param.to_string_lossy().to_string();
        if param == "-n" || param_str.starts_with("--bytes=") {
            let max_bytes = if param == "-n" {
                opts.next()
                    .ok_or_else(|| usage_string(&executable_str))?
                    .to_string_lossy()
                    .to_string()
            } else {
                let (_, arg) = param_str.split_once('=').unwrap();
                arg.to_string()
            };
            params.max_bytes = Some(parse_size(&max_bytes, "bytes", &max_bytes)?);
            continue;
        }
        if param == "-i" || param_str.starts_with("--ignore-initial=") {
            let skip_desc = if param == "-i" {
                opts.next()
                    .ok_or_else(|| usage_string(&executable_str))?
                    .to_string_lossy()
                    .to_string()
            } else {
                let (_, arg) = param_str.split_once('=').unwrap();
                arg.to_string()
            };
            let (skip_a, skip_b) = if let Some((skip_a, skip_b)) = skip_desc.split_once(':') {
                (
                    parse_size(skip_a, "ignore-initial", &skip_desc)?,
                    parse_size(skip_b, "ignore-initial", &skip_desc)?,
                )
            } else {
                let skip = parse_size(&skip_desc, "ignore-initial", &skip_desc)?;
                (skip, skip)
            };
            params.skip_a = params.skip_a.max(Some(skip_a));
            params.skip_b = params.skip_b.max(Some(skip_b));
            continue;
        }
        if param == "-s" || param == "--quiet" || param == "--silent" {
            params.quiet = true;
            continue;
        }
        if param == "--help" {
            params.help = true;
            return Ok(params);
        }
        if param == "-v" || param == "--version" {
            params.version = true;
            return Ok(params);
        }
        if param_str.starts_with('-') {
            return Err(format!("unrecognized option '{}'", param.to_string_lossy()));
        }
        if from.is_none() {
            from = Some(param);
        } else if to.is_none() {
            to = Some(param);
        } else if skip_pos1.is_none() {
            skip_pos1 = Some(parse_size(&param_str, "ignore-initial", &param_str)?);
        } else if skip_pos2.is_none() {
            skip_pos2 = Some(parse_size(&param_str, "ignore-initial", &param_str)?);
        } else {
            return Err(usage_string(&executable_str));
        }
    }

    // Do as GNU cmp, and completely disable printing if we are
    // outputting to /dev/null.
    #[cfg(not(target_os = "windows"))]
    if is_stdout_dev_null() {
        params.quiet = true;
        params.verbose = false;
        params.print_bytes = false;
    }

    if params.quiet && params.verbose {
        return Err(format!(
            "{executable_str}: options -l and -s are incompatible"
        ));
    }

    params.from = if let Some(from) = from {
        from
    } else if let Some(param) = opts.next() {
        param
    } else {
        return Err(usage_string(&executable_str));
    };
    params.to = if let Some(to) = to {
        to
    } else if let Some(param) = opts.next() {
        param
    } else {
        OsString::from("-")
    };

    if skip_pos1.is_none() {
        if let Some(param) = opts.next() {
            let param_str = param.to_string_lossy().to_string();
            skip_pos1 = Some(parse_size(&param_str, "ignore-initial", &param_str)?);
        }
    }
    if skip_pos2.is_none() {
        if let Some(param) = opts.next() {
            let param_str = param.to_string_lossy().to_string();
            skip_pos2 = Some(parse_size(&param_str, "ignore-initial", &param_str)?);
        }
    }

    // Like GNU cmp, use the larger of the -i value and the positional skip.
    params.skip_a = params.skip_a.max(skip_pos1);
    params.skip_b = params.skip_b.max(skip_pos2);

    Ok(params)
}

fn prepare_reader(
    path: &OsString,
    skip: &Option<SkipU64>,
    params: &Params,
) -> Result<Box<dyn BufRead>, String> {
    let mut reader: Box<dyn BufRead> = if path == "-" {
        Box::new(BufReader::new(io::stdin()))
    } else {
        let file = fs::File::open(path)
            .map_err(|e| format_failure_to_read_input_file(&params.executable, path, &e))?;
        Box::new(BufReader::new(file))
    };

    if let Some(skip) = skip {
        // cast as u64 must remain, because value of IgnInit data type could be changed.
        io::copy(&mut reader.by_ref().take(*skip), &mut io::sink())
            .map_err(|e| format_failure_to_read_input_file(&params.executable, path, &e))?;
    }

    Ok(reader)
}

/// Returns the size of `path` when it is a regular file, and `None` for standard input
/// (`-`), pipes, devices and paths that cannot be stat'ed.
fn regular_file_size(path: &OsString) -> Option<u64> {
    if path == "-" {
        return None;
    }
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() {
        return None;
    }

    Some(meta.len())
}

#[derive(Debug)]
pub enum Cmp {
    Equal,
    Different,
}

pub fn cmp(params: &Params) -> Result<Cmp, String> {
    let mut from = prepare_reader(&params.from, &params.skip_a, params)?;
    let mut to = prepare_reader(&params.to, &params.skip_b, params)?;

    let mut offset_width = params.max_bytes.unwrap_or(BytesLimitU64::MAX);

    let a_size = regular_file_size(&params.from);
    let b_size = regular_file_size(&params.to);

    // If the files have different sizes, we already know they are not identical. If we have not
    // been asked to show even the first difference, we can quit early.
    if let (Some(a_size), Some(b_size)) = (a_size, b_size) {
        if params.quiet && a_size != b_size {
            return Ok(Cmp::Different);
        }
    }

    // Like GNU cmp, size the offset column from every operand that is a regular file, so that
    // standard input or a pipe on one side does not widen it to the u64::MAX width. The offsets
    // count from the end of the skipped bytes.
    for (size, skip) in [(a_size, params.skip_a), (b_size, params.skip_b)] {
        if let Some(size) = size {
            let left = size.saturating_sub(skip.unwrap_or(0));
            offset_width = cmp::min(left, offset_width);
        }
    }

    let offset_width = 1 + offset_width.checked_ilog10().unwrap_or(1) as usize;

    // Capacity calc: at_byte width + 2 x 3-byte octal numbers + 2 x 4-byte value + 4 spaces
    let mut output = Vec::<u8>::with_capacity(offset_width + 3 * 2 + 4 * 2 + 4);

    let mut at_byte: BytesLimitU64 = 1;
    let mut at_line: u64 = 1;
    // Only the default report gives a line number: -s prints nothing and -l
    // prints byte offsets.
    let count_lines = !params.quiet && !params.verbose;
    let mut start_of_line = true;
    let mut stdout = BufWriter::new(io::stdout().lock());
    let mut compare = Cmp::Equal;
    loop {
        // Fill up our buffers.
        let from_buf = from
            .fill_buf()
            .map_err(|e| format_failure_to_read_input_file(&params.executable, &params.from, &e))?;

        let to_buf = to
            .fill_buf()
            .map_err(|e| format_failure_to_read_input_file(&params.executable, &params.to, &e))?;

        // Check for EOF conditions.
        if from_buf.is_empty() && to_buf.is_empty() {
            break;
        }

        if from_buf.is_empty() || to_buf.is_empty() {
            let eof_on = if from_buf.is_empty() {
                &params.from.to_string_lossy()
            } else {
                &params.to.to_string_lossy()
            };

            report_eof(at_byte, at_line, start_of_line, eof_on, params);
            return Ok(Cmp::Different);
        }

        // Fast path - for long files in which almost all bytes are the same we
        // can do a direct comparison to let the compiler optimize.
        let consumed = std::cmp::min(from_buf.len(), to_buf.len());
        if from_buf[..consumed] == to_buf[..consumed] {
            let last = from_buf[..consumed].last().unwrap();

            at_byte += consumed as BytesLimitU64;
            if count_lines {
                at_line += count_newlines(&from_buf[..consumed]);
            }

            start_of_line = *last == b'\n';

            if let Some(max_bytes) = params.max_bytes {
                if at_byte > max_bytes {
                    break;
                }
            }

            from.consume(consumed);
            to.consume(consumed);

            continue;
        }

        // Iterate over the buffers, the zip iterator will stop us as soon as the
        // first one runs out.
        for (&from_byte, &to_byte) in from_buf.iter().zip(to_buf.iter()) {
            if from_byte != to_byte {
                compare = Cmp::Different;

                if params.verbose {
                    format_verbose_difference(
                        from_byte,
                        to_byte,
                        at_byte,
                        offset_width,
                        &mut output,
                        params,
                    )?;
                    stdout.write_all(output.as_slice()).map_err(|e| {
                        format!(
                            "{}: error printing output: {e}",
                            params.executable.to_string_lossy()
                        )
                    })?;
                    output.clear();
                } else {
                    report_difference(from_byte, to_byte, at_byte, at_line, params);
                    return Ok(Cmp::Different);
                }
            }

            start_of_line = from_byte == b'\n';
            if start_of_line {
                at_line += 1;
            }

            at_byte += 1;

            if let Some(max_bytes) = params.max_bytes {
                if at_byte > max_bytes {
                    break;
                }
            }
        }

        // Notify our readers about the bytes we went over.
        from.consume(consumed);
        to.consume(consumed);
    }

    Ok(compare)
}

/// Counts the newlines in `buf`. Summing each chunk in a `u8` lets the compiler
/// compare many bytes at once, and a chunk of 255 bytes can't overflow it.
fn count_newlines(buf: &[u8]) -> u64 {
    buf.chunks(255)
        .map(|chunk| u64::from(chunk.iter().fold(0u8, |n, &b| n + u8::from(b == b'\n'))))
        .sum()
}

// Exit codes are documented at
// https://www.gnu.org/software/diffutils/manual/html_node/Invoking-cmp.html
//     An exit status of 0 means no differences were found,
//     1 means some differences were found,
//     and 2 means trouble.
pub fn main(opts: Peekable<ArgsOs>) -> ExitCode {
    let params = match parse_params(opts) {
        Ok(param) => param,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    if params.help {
        println!("{}", usage_string(&params.executable.to_string_lossy()));
        return ExitCode::SUCCESS;
    }

    if params.version {
        println!("cmp (uutils diffutils) {}", env!("CARGO_PKG_VERSION"));
        return ExitCode::SUCCESS;
    }

    if params.from == "-" && params.to == "-"
        || same_file::is_same_file(&params.from, &params.to).unwrap_or(false)
    {
        return ExitCode::SUCCESS;
    }

    match cmp(&params) {
        Ok(Cmp::Equal) => ExitCode::SUCCESS,
        Ok(Cmp::Different) => ExitCode::from(1),
        Err(e) => {
            if !params.quiet {
                eprintln!("{e}");
            }
            ExitCode::from(2)
        }
    }
}

#[inline]
fn format_octal(byte: u8, buf: &mut [u8; 3]) -> &str {
    *buf = *b"  0";

    let mut num = byte;
    let mut idx = 2; // Start at the last position in the buffer

    // Generate octal digits
    while num > 0 {
        buf[idx] = b'0' + num % 8;
        num /= 8;
        idx = idx.saturating_sub(1);
    }

    // SAFETY: the operations we do above always land within ascii range.
    unsafe { std::str::from_utf8_unchecked(&buf[..]) }
}

#[inline]
fn write_visible_byte(output: &mut Vec<u8>, byte: u8) -> usize {
    match byte {
        // Control characters: ^@, ^A, ..., ^_
        0..=31 => {
            output.push(b'^');
            output.push(byte + 64);
            2
        }
        // Printable ASCII (space through ~)
        32..=126 => {
            output.push(byte);
            1
        }
        // DEL: ^?
        127 => {
            output.extend_from_slice(b"^?");
            2
        }
        // High bytes with control equivalents: M-^@, M-^A, ..., M-^_
        128..=159 => {
            output.push(b'M');
            output.push(b'-');
            output.push(b'^');
            output.push(byte - 64);
            4
        }
        // High bytes: M-<space>, M-!, ..., M-~
        160..=254 => {
            output.push(b'M');
            output.push(b'-');
            output.push(byte - 128);
            3
        }
        // Byte 255: M-^?
        255 => {
            output.extend_from_slice(b"M-^?");
            4
        }
    }
}

/// Writes a byte in visible form with right-padding to 4 spaces.
#[inline]
fn write_visible_byte_padded(output: &mut Vec<u8>, byte: u8) {
    const SPACES: &[u8] = b"    ";
    const WIDTH: usize = SPACES.len();

    let display_width = write_visible_byte(output, byte);

    // Add right-padding spaces
    let padding = WIDTH.saturating_sub(display_width);
    output.extend_from_slice(&SPACES[..padding]);
}

/// Formats a byte as a visible string (for non-performance-critical path)
#[inline]
fn format_visible_byte(byte: u8) -> String {
    let mut result = Vec::with_capacity(4);
    write_visible_byte(&mut result, byte);
    // SAFETY: the checks and shifts in write_visible_byte match what cat and GNU
    // cmp do to ensure characters fall inside the ascii range.
    unsafe { String::from_utf8_unchecked(result) }
}

// This function has been optimized to not use the Rust fmt system, which
// leads to a massive speed up when processing large files: cuts the time
// for comparing 2 ~36MB completely different files in half on an M1 Max.
#[inline]
fn format_verbose_difference(
    from_byte: u8,
    to_byte: u8,
    at_byte: BytesLimitU64,
    offset_width: usize,
    output: &mut Vec<u8>,
    params: &Params,
) -> Result<(), String> {
    assert!(!params.quiet);

    let mut at_byte_buf = itoa::Buffer::new();
    let mut from_oct = [0u8; 3]; // for octal conversions
    let mut to_oct = [0u8; 3];

    if params.print_bytes {
        // "{:>width$} {:>3o} {:4} {:>3o} {}",
        let at_byte_str = at_byte_buf.format(at_byte);
        let at_byte_padding = offset_width.saturating_sub(at_byte_str.len());

        for _ in 0..at_byte_padding {
            output.push(b' ')
        }

        output.extend_from_slice(at_byte_str.as_bytes());

        output.push(b' ');

        output.extend_from_slice(format_octal(from_byte, &mut from_oct).as_bytes());

        output.push(b' ');

        write_visible_byte_padded(output, from_byte);

        output.push(b' ');

        output.extend_from_slice(format_octal(to_byte, &mut to_oct).as_bytes());

        output.push(b' ');

        write_visible_byte(output, to_byte);

        output.push(b'\n');
    } else {
        // "{:>width$} {:>3o} {:>3o}"
        let at_byte_str = at_byte_buf.format(at_byte);
        let at_byte_padding = offset_width.saturating_sub(at_byte_str.len());

        for _ in 0..at_byte_padding {
            output.push(b' ')
        }

        output.extend_from_slice(at_byte_str.as_bytes());

        output.push(b' ');

        output.extend_from_slice(format_octal(from_byte, &mut from_oct).as_bytes());

        output.push(b' ');

        output.extend_from_slice(format_octal(to_byte, &mut to_oct).as_bytes());

        output.push(b'\n');
    }

    Ok(())
}

#[inline]
fn report_eof(
    at_byte: BytesLimitU64,
    at_line: u64,
    start_of_line: bool,
    eof_on: &str,
    params: &Params,
) {
    if params.quiet {
        return;
    }

    if at_byte == 1 {
        eprintln!(
            "{}: EOF on '{}' which is empty",
            params.executable.to_string_lossy(),
            eof_on
        );
    } else if params.verbose {
        eprintln!(
            "{}: EOF on '{}' after byte {}",
            params.executable.to_string_lossy(),
            eof_on,
            at_byte - 1,
        );
    } else if start_of_line {
        eprintln!(
            "{}: EOF on '{}' after byte {}, line {}",
            params.executable.to_string_lossy(),
            eof_on,
            at_byte - 1,
            at_line - 1
        );
    } else {
        eprintln!(
            "{}: EOF on '{}' after byte {}, in line {}",
            params.executable.to_string_lossy(),
            eof_on,
            at_byte - 1,
            at_line
        );
    }
}

#[inline]
fn report_difference(
    from_byte: u8,
    to_byte: u8,
    at_byte: BytesLimitU64,
    at_line: u64,
    params: &Params,
) {
    if params.quiet {
        return;
    }

    let term = if is_posix_locale("LC_MESSAGES") && !params.print_bytes {
        "char"
    } else {
        "byte"
    };
    print!(
        "{} {} differ: {term} {}, line {}",
        params.from.to_string_lossy(),
        params.to.to_string_lossy(),
        at_byte,
        at_line
    );
    if params.print_bytes {
        print!(
            " is {:>3o} {} {:>3o} {}",
            from_byte,
            format_visible_byte(from_byte),
            to_byte,
            format_visible_byte(to_byte)
        );
    }
    println!();
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    fn os(s: &str) -> OsString {
        OsString::from(s)
    }

    fn parse(args: &[&str]) -> Result<Params, String> {
        parse_params(
            std::iter::once("cmp")
                .chain(args.iter().copied())
                .map(os)
                .peekable(),
        )
    }

    fn foo_bar() -> Params {
        Params {
            executable: os("cmp"),
            from: os("foo"),
            to: os("bar"),
            ..Default::default()
        }
    }

    #[rstest]
    #[case::alone(&["--help"])]
    #[case::with_operand(&["foo", "--help"])]
    #[case::before_invalid(&["--help", "--invalid"])]
    #[case::incompatible_options(&["-l", "-s", "--help"])]
    fn help(#[case] args: &[&str]) {
        let params = parse(args).unwrap();
        assert!(params.help);
        assert_eq!(params.executable, os("cmp"));
    }

    #[rstest]
    #[case::short(&["-v"])]
    #[case::long(&["--version"])]
    #[case::before_invalid(&["--version", "--invalid"])]
    fn version(#[case] args: &[&str]) {
        let params = parse(args).unwrap();
        assert!(params.version);
    }

    #[rstest]
    #[case::empty(b"".to_vec(), 0)]
    #[case::no_newline(b"no newline".to_vec(), 0)]
    // more than one 255-byte chunk of nothing but newlines
    #[case::only_newlines(vec![b'\n'; 1000], 1000)]
    #[case::mixed(b"ab\ncd\n".repeat(300), 600)]
    fn count_newlines_across_chunks(#[case] input: Vec<u8>, #[case] expected: u64) {
        assert_eq!(count_newlines(&input), expected);
    }

    #[rstest]
    #[case::positional_two_operands(&["foo", "bar"], foo_bar())]
    #[case::positional_default_to_stdin(&["foo"], Params { to: os("-"), ..foo_bar() })]
    #[case::positional_double_dash(&["foo", "--", "--help"], Params { to: os("--help"), ..foo_bar() })]
    #[case::positional_skip_a(&["foo", "bar", "1"], Params { skip_a: Some(1), skip_b: None, ..foo_bar() })]
    #[case::positional_skip_both(
        &["foo", "bar", "1", "2Y"],
        Params { skip_a: Some(1), skip_b: Some(SkipU64::MAX), ..foo_bar() },
    )]
    #[case::print_bytes_short(&["-b", "foo", "bar"], Params { print_bytes: true, ..foo_bar() })]
    #[case::print_bytes_long(&["--print-bytes", "foo", "bar"], Params { print_bytes: true, ..foo_bar() })]
    #[case::verbose_short(&["-l", "foo", "bar"], Params { verbose: true, ..foo_bar() })]
    #[case::verbose_long(&["--verbose", "foo", "bar"], Params { verbose: true, ..foo_bar() })]
    #[case::verbose_print_bytes_separate(
        &["-l", "-b", "foo", "bar"],
        Params { print_bytes: true, verbose: true, ..foo_bar() },
    )]
    #[case::verbose_print_bytes_lb(
        &["-lb", "foo", "bar"],
        Params { print_bytes: true, verbose: true, ..foo_bar() },
    )]
    #[case::verbose_print_bytes_bl(
        &["-bl", "foo", "bar"],
        Params { print_bytes: true, verbose: true, ..foo_bar() },
    )]
    #[case::quiet(&["-s", "foo", "bar"], Params { quiet: true, ..foo_bar() })]
    #[case::max_bytes_short(&["-n", "1", "foo", "bar"], Params { max_bytes: Some(1), ..foo_bar() })]
    #[case::max_bytes_long(&["--bytes=1", "foo", "bar"], Params { max_bytes: Some(1), ..foo_bar() })]
    #[case::max_bytes_overflow(
        &["--bytes=99999999999999999999999999999999999999999999999999999999999", "foo", "bar"],
        Params { max_bytes: Some(BytesLimitU64::MAX), ..foo_bar() },
    )]
    // Same unit suffixes as --ignore-initial
    #[case::max_bytes_kibi(&["-n", "1K", "foo", "bar"], Params { max_bytes: Some(1_024), ..foo_bar() })]
    #[case::max_bytes_kilo(&["--bytes=1kB", "foo", "bar"], Params { max_bytes: Some(1_000), ..foo_bar() })]
    #[case::max_bytes_mebi(&["--bytes=2M", "foo", "bar"], Params { max_bytes: Some(2_097_152), ..foo_bar() })]
    #[case::skip_short(&["-i", "1", "foo", "bar"], Params { skip_a: Some(1), skip_b: Some(1), ..foo_bar() })]
    #[case::skip_long(
        &["--ignore-initial=1", "foo", "bar"],
        Params { skip_a: Some(1), skip_b: Some(1), ..foo_bar() },
    )]
    #[case::skip_overflow(
        &["-i", "99999999999999999999999999999999999999999999999999999999999", "foo", "bar"],
        Params { skip_a: Some(SkipU64::MAX), skip_b: Some(SkipU64::MAX), ..foo_bar() },
    )]
    #[case::skip_pair(
        &["--ignore-initial=1:2", "foo", "bar"],
        Params { skip_a: Some(1), skip_b: Some(2), ..foo_bar() },
    )]
    // Uses the larger of the -i value and the positional skip, like GNU.
    #[case::skip_larger_positional(
        &["-i", "5:2", "foo", "bar", "3", "4"],
        Params { skip_a: Some(5), skip_b: Some(4), ..foo_bar() },
    )]
    #[case::skip_larger_positional_after_double_dash(
        &["-i", "1", "--", "foo", "bar", "6"],
        Params { skip_a: Some(6), skip_b: Some(1), ..foo_bar() },
    )]
    // Also the larger value when -i is given more than once.
    #[case::skip_larger_repeated(
        &["-i", "1", "--ignore-initial=2:0", "foo", "bar"],
        Params { skip_a: Some(2), skip_b: Some(1), ..foo_bar() },
    )]
    fn valid(#[case] args: &[&str], #[case] expected: Params) {
        assert_eq!(parse(args), Ok(expected));
    }

    #[test]
    fn skip_suffix_pair() {
        assert_eq!(
            Ok(Params {
                skip_a: Some(1_000_000_000),
                #[cfg(target_pointer_width = "32")]
                skip_b: Some((2_147_483_647.5 * 2.0) as usize),
                #[cfg(target_pointer_width = "64")]
                skip_b: Some(1_152_921_504_606_846_976 * 2),
                ..foo_bar()
            }),
            parse(&["--ignore-initial=1GB:2E", "foo", "bar"])
        );
    }

    // All special suffixes.
    #[rstest]
    #[case::kilo("kB", 1_000, 1)]
    #[case::kibi("K", 1_024, 1)]
    #[case::mega("MB", 1_000, 2)]
    #[case::mebi("M", 1_024, 2)]
    #[case::giga("GB", 1_000, 3)]
    #[case::gibi("G", 1_024, 3)]
    #[case::tera("TB", 1_000, 4)]
    #[case::tebi("T", 1_024, 4)]
    #[case::peta("PB", 1_000, 5)]
    #[case::pebi("P", 1_024, 5)]
    #[case::exa("EB", 1_000, 6)]
    #[case::exbi("E", 1_024, 6)]
    #[case::zetta("ZB", 1_000, 7)]
    #[case::zebi("Z", 1_024, 7)]
    #[case::yotta("YB", 1_000, 8)]
    #[case::yobi("Y", 1_024, 8)]
    #[case::kilo_upper("KB", 1_000, 1)]
    #[case::kibi_lower("k", 1_024, 1)]
    #[case::kibi_ib("KiB", 1_024, 1)]
    #[case::kibi_lower_ib("kiB", 1_024, 1)]
    #[case::mebi_ib("MiB", 1_024, 2)]
    #[case::gibi_ib("GiB", 1_024, 3)]
    #[case::tebi_ib("TiB", 1_024, 4)]
    #[case::pebi_ib("PiB", 1_024, 5)]
    #[case::exbi_ib("EiB", 1_024, 6)]
    #[case::zebi_ib("ZiB", 1_024, 7)]
    #[case::yobi_ib("YiB", 1_024, 8)]
    fn skip_suffixes(#[case] suffix: &str, #[case] base: SkipU64, #[case] exponent: u32) {
        let skip = format!("1{suffix}:2");
        assert_eq!(
            Ok(Params {
                skip_a: Some(base.checked_pow(exponent).unwrap_or(SkipU64::MAX)),
                skip_b: Some(2),
                ..foo_bar()
            }),
            parse(&["-i", &skip, "foo", "bar"])
        );
    }

    // A suffix without a number stands for one unit.
    #[rstest]
    #[case::kibi("KiB", 1_024)]
    #[case::kilo("kB", 1_000)]
    #[case::kibi_lower("k", 1_024)]
    #[case::mebi("M", 1_048_576)]
    fn bare_suffixes(#[case] value: &str, #[case] expected: SkipU64) {
        assert_eq!(
            Ok(Params {
                skip_a: Some(expected),
                skip_b: Some(expected),
                max_bytes: Some(expected),
                ..foo_bar()
            }),
            parse(&["-i", value, &format!("--bytes={value}"), "foo", "bar"])
        );
    }

    // C-style integer prefixes, as accepted by GNU cmp.
    #[rstest]
    #[case::octal("010", 8)]
    #[case::octal_16("020", 16)]
    #[case::octal_leading_zeros("000010", 8)]
    #[case::zero("0", 0)]
    #[case::double_zero("00", 0)]
    #[case::hex_lower("0x8", 8)]
    #[case::hex_upper("0X8", 8)]
    #[case::hex_letters("0xfF", 255)]
    #[case::binary_lower("0b10", 2)]
    #[case::binary_upper("0B1", 1)]
    #[case::binary_zero("0b0", 0)]
    #[case::plus("+8", 8)]
    #[case::plus_octal("+010", 8)]
    #[case::plus_hex("+0x8", 8)]
    #[case::plus_zero("+0", 0)]
    #[case::leading_space(" 8", 8)]
    #[case::leading_tab("\t8", 8)]
    #[case::leading_vertical_tab("\x0b8", 8)]
    #[case::leading_spaces_octal("  010", 8)]
    #[case::leading_space_plus(" +8", 8)]
    #[case::octal_kibi("010K", 8 * 1_024)]
    #[case::octal_kilo("010kB", 8_000)]
    #[case::hex_kibi("0x8K", 8_192)]
    #[case::hex_kilo("0X8kB", 8_000)]
    #[case::binary_kibi("0b10K", 2_048)]
    #[case::zero_kibi("0K", 0)]
    // "B" and "E" are hex digits, not suffixes, after "0x".
    #[case::hex_digit_b("0x8B", 0x8b)]
    #[case::hex_digits_eb("0x8EB", 0x8eb)]
    #[case::hex_overflow("0xFFFFFFFFFFFFFFFFFFFF", SkipU64::MAX)]
    fn prefixed_sizes(#[case] value: &str, #[case] expected: SkipU64) {
        let skip = Params {
            skip_a: Some(expected),
            skip_b: Some(expected),
            ..foo_bar()
        };
        assert_eq!(parse(&["-i", value, "foo", "bar"]), Ok(skip.clone()));
        assert_eq!(
            parse(&[&format!("--ignore-initial={value}"), "foo", "bar"]),
            Ok(skip.clone())
        );
        assert_eq!(parse(&["foo", "bar", value, value]), Ok(skip));
        let max_bytes = Params {
            max_bytes: Some(expected),
            ..foo_bar()
        };
        assert_eq!(parse(&["-n", value, "foo", "bar"]), Ok(max_bytes.clone()));
        assert_eq!(
            parse(&[&format!("--bytes={value}"), "foo", "bar"]),
            Ok(max_bytes)
        );
    }

    #[rstest]
    #[case::octal_skip_a("010:1", 8, 1)]
    #[case::octal_skip_b("0:010", 0, 8)]
    #[case::hex_and_binary("0x10:0b11", 16, 3)]
    #[case::suffixes("010K:0x1kB", 8_192, 1_000)]
    fn prefixed_skip_pair(#[case] value: &str, #[case] skip_a: SkipU64, #[case] skip_b: SkipU64) {
        assert_eq!(
            parse(&["-i", value, "foo", "bar"]),
            Ok(Params {
                skip_a: Some(skip_a),
                skip_b: Some(skip_b),
                ..foo_bar()
            })
        );
    }

    #[rstest]
    #[case::invalid_octal_8("08")]
    #[case::invalid_octal_9("09")]
    #[case::invalid_octal_suffix("08K")]
    #[case::bare_hex("0x")]
    #[case::bare_hex_upper("0X")]
    #[case::bare_hex_suffix("0xK")]
    #[case::invalid_hex("0xg")]
    #[case::bare_binary("0b")]
    #[case::bare_binary_upper("0B")]
    #[case::bare_binary_suffix("0bK")]
    #[case::invalid_binary("0b2")]
    #[case::octal_prefix("0o10")]
    #[case::double_plus("++8")]
    #[case::plus_space("+ 8")]
    #[case::only_plus("+")]
    #[case::only_space(" ")]
    #[case::empty("")]
    #[case::trailing_space("8 ")]
    #[case::trailing_x("8x")]
    fn invalid_prefixed_sizes(#[case] value: &str) {
        let skip_error = format!("cmp: invalid --ignore-initial value '{value}'");
        assert_eq!(parse(&["-i", value, "foo", "bar"]), Err(skip_error.clone()));
        assert_eq!(parse(&["foo", "bar", value]), Err(skip_error));
        assert_eq!(
            parse(&["-i", &format!("{value}:0"), "foo", "bar"]),
            Err(format!("cmp: invalid --ignore-initial value '{value}:0'"))
        );
        assert_eq!(
            parse(&["-n", value, "foo", "bar"]),
            Err(format!("cmp: invalid --bytes value '{value}'"))
        );
    }

    #[rstest]
    #[case::too_many_operands(&["foo", "bar", "1", "2", "3"], "Usage: cmp <from> <to>")]
    #[case::no_operand(&[], "Usage: cmp <from> <to>")]
    // Some options do not mix.
    #[case::verbose_and_quiet(&["-l", "-s", "foo", "bar"], "cmp: options -l and -s are incompatible")]
    #[case::invalid_bytes(&["--bytes=1x", "foo", "bar"], "cmp: invalid --bytes value '1x'")]
    #[case::invalid_skip_suffix(
        &["--ignore-initial=1mb", "foo", "bar"],
        "cmp: invalid --ignore-initial value '1mb'",
    )]
    #[case::invalid_skip_lower_mega(
        &["--ignore-initial=1m", "foo", "bar"],
        "cmp: invalid --ignore-initial value '1m'",
    )]
    #[case::invalid_skip_lower_ib(
        &["--ignore-initial=1Kib", "foo", "bar"],
        "cmp: invalid --ignore-initial value '1Kib'",
    )]
    #[case::invalid_skip_no_b(
        &["--ignore-initial=1Ki", "foo", "bar"],
        "cmp: invalid --ignore-initial value '1Ki'",
    )]
    #[case::invalid_skip_bare_ib(
        &["--ignore-initial=iB", "foo", "bar"],
        "cmp: invalid --ignore-initial value 'iB'",
    )]
    #[case::invalid_bytes_empty(&["--bytes=", "foo", "bar"], "cmp: invalid --bytes value ''")]
    #[case::invalid_skip_triple(
        &["--ignore-initial=1:2:3", "foo", "bar"],
        "cmp: invalid --ignore-initial value '1:2:3'",
    )]
    #[case::invalid_skip_negative(
        &["--ignore-initial=-1", "foo", "bar"],
        "cmp: invalid --ignore-initial value '-1'",
    )]
    fn invalid(#[case] args: &[&str], #[case] error: &str) {
        assert_eq!(parse(args), Err(error.to_string()));
    }
}
