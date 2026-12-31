// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

use crate::color::{colorize, ColorWhen, Palette, PaletteError};
use crate::params::{parse_params, Format, MissingFile, Params};
use crate::utils::{report_failure_to_read_input_file, strip_trailing_cr};
use crate::{context_diff, dir_diff, ed_diff, ifdef_diff, normal_diff, side_diff, unified_diff};
use std::env::ArgsOs;
use std::ffi::OsString;
use std::fs;
use std::io::{self, stdout, IsTerminal, Read, Write};
use std::iter::Peekable;
use std::path::Path;
use std::process::ExitCode;

/// The result of a comparison, from best to worst, so that the outcome of
/// several comparisons is their maximum.
#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Outcome {
    Identical,
    Different,
    Trouble,
}

// Exit codes are documented at
// https://www.gnu.org/software/diffutils/manual/html_node/Invoking-diff.html.
//     An exit status of 0 means no differences were found,
//     1 means some differences were found,
//     and 2 means trouble.
impl From<Outcome> for ExitCode {
    fn from(outcome: Outcome) -> Self {
        match outcome {
            Outcome::Identical => Self::SUCCESS,
            Outcome::Different => Self::from(1),
            Outcome::Trouble => Self::from(2),
        }
    }
}

pub fn main(opts: Peekable<ArgsOs>) -> ExitCode {
    let (mut params, option_args) = match parse_params(opts) {
        Ok(parsed) => parsed,
        Err(error) => {
            eprintln!("{error}");
            return ExitCode::from(2);
        }
    };
    // --ignore-matching-lines is only implemented for some formats so far;
    // fail instead of silently ignoring the option with the other ones.
    if !params.ignore_matching_lines.is_empty()
        && !matches!(
            params.format,
            Format::Normal | Format::Unified | Format::Context
        )
    {
        eprintln!("--ignore-matching-lines is not supported with this output format yet");
        return ExitCode::from(2);
    }
    // diff - FILE with a directory on stdin => diff DIRECTORY/FILE FILE
    if params.from == "-" && params.to != "-" {
        if let Some(from) = stdin_directory_entry(&params.to) {
            params.from = from;
        }
    }
    // Standard input that is not a directory has no entry to compare with
    // one in the directory operand.
    let stdin_against_directory = (params.from == "-" && Path::new(&params.to).is_dir())
        || (params.to == "-" && Path::new(&params.from).is_dir());
    if stdin_against_directory && !stdin_is_directory() {
        eprintln!(
            "{}: cannot compare '-' to a directory",
            params.executable.to_string_lossy()
        );
        return ExitCode::from(2);
    }
    let both_directories = Path::new(&params.from).is_dir() && Path::new(&params.to).is_dir();
    // #ifdef output merges two files into one, which two directories can't be.
    if both_directories && params.format == Format::Ifdef {
        eprintln!(
            "{}: -D option not supported with directories",
            params.executable.to_string_lossy()
        );
        return ExitCode::from(2);
    }
    // Directories, and files whose symbolic links are not followed, are
    // compared by type before their contents.
    let compare_types =
        params.from != "-" && params.to != "-" && (both_directories || params.no_dereference);
    let outcome = if compare_types {
        dir_diff::compare(&params, &option_args)
    } else {
        compare_files(&params, None)
    };
    outcome.into()
}

/// Compares the files `params.from` and `params.to`, printing their
/// differences. When the files differ, `header` is printed first unless only
/// a brief report is requested.
pub fn compare_files(params: &Params, header: Option<&[u8]>) -> Outcome {
    let maybe_report_identical_files = || {
        if params.report_identical_files {
            let (from, to) = params.names();
            println!(
                "Files {} and {} are identical",
                from.to_string_lossy(),
                to.to_string_lossy(),
            );
        }
    };
    // Side by side and ifdef output print the lines of identical files, so
    // they still need the contents.
    let prints_identical_lines = matches!(params.format, Format::SideBySide | Format::Ifdef);
    // standard input given twice is compared with itself
    let stdin_twice = params.from == "-" && params.to == "-";
    // if from and to are the same file, no need to perform any comparison
    if !prints_identical_lines
        && (stdin_twice || same_file::is_same_file(&params.from, &params.to).unwrap_or(false))
    {
        maybe_report_identical_files();
        return Outcome::Identical;
    }

    // read files
    fn read_file_contents(filepath: &OsString) -> io::Result<Vec<u8>> {
        if filepath == "-" {
            let mut content = Vec::new();
            io::stdin().read_to_end(&mut content).and(Ok(content))
        } else {
            fs::read(filepath)
        }
    }
    let mut io_error = false;
    let mut from_missing = false;
    let mut to_missing = false;
    let from_content = match read_file_contents(&params.from) {
        Ok(from_content) => from_content,
        Err(e)
            if e.kind() == io::ErrorKind::NotFound && params.missing_file != MissingFile::Error =>
        {
            from_missing = true;
            vec![]
        }
        Err(e) => {
            report_failure_to_read_input_file(&params.executable, &params.from, &e);
            io_error = true;
            vec![]
        }
    };
    let to_content = if stdin_twice {
        // standard input can only be read once
        from_content.clone()
    } else {
        match read_file_contents(&params.to) {
            Ok(to_content) => to_content,
            Err(e)
                if e.kind() == io::ErrorKind::NotFound
                    && params.missing_file == MissingFile::Empty =>
            {
                to_missing = true;
                vec![]
            }
            Err(e) => {
                report_failure_to_read_input_file(&params.executable, &params.to, &e);
                io_error = true;
                vec![]
            }
        }
    };
    if io_error {
        return Outcome::Trouble;
    }
    let (from_content, to_content) = if params.strip_trailing_cr {
        (
            strip_trailing_cr(&from_content),
            strip_trailing_cr(&to_content),
        )
    } else {
        (from_content, to_content)
    };

    // identical contents need no diff, unless side by side or ifdef output
    // shows their lines or an ed script warns about a missing newline
    if from_content == to_content && !prints_identical_lines && params.format != Format::Ed {
        maybe_report_identical_files();
        return Outcome::Identical;
    }

    if !params.text && (is_binary(&from_content) || is_binary(&to_content)) {
        if from_content == to_content {
            maybe_report_identical_files();
            return Outcome::Identical;
        }
        print_files_differ(
            if params.brief {
                "Files"
            } else {
                "Binary files"
            },
            params,
        );
        return Outcome::Different;
    }

    let params = &Params {
        from_missing,
        to_missing,
        ..params.clone()
    };

    let mut ifdef_differs = false;
    let mut side_by_side_different = false;
    let mut dropped_hunk = false;
    // run diff
    let result: Vec<u8> = match params.format {
        Format::Normal => {
            let (res, dropped) = normal_diff::diff(&from_content, &to_content, params);
            dropped_hunk = dropped;
            res
        }
        Format::Unified => unified_diff::diff(&from_content, &to_content, params),
        Format::Context => context_diff::diff(&from_content, &to_content, params),
        Format::Ed => ed_diff::diff(&from_content, &to_content, params),
        Format::Ifdef => {
            let (res, differs) = ifdef_diff::diff(&from_content, &to_content, params);
            ifdef_differs = differs;
            res
        }
        // Side by side output is streamed, unless a header may have to come
        // first.
        Format::SideBySide => {
            side_by_side_different = if params.brief {
                side_diff::diff(&from_content, &to_content, &mut io::sink(), params)
            } else {
                match header {
                    None => {
                        side_diff::diff(&from_content, &to_content, &mut stdout().lock(), params)
                    }
                    Some(header) => {
                        let mut output = Vec::new();
                        let different =
                            side_diff::diff(&from_content, &to_content, &mut output, params);
                        if different {
                            output.splice(0..0, header.iter().copied());
                        }
                        if stdout().write_all(&output).is_err() {
                            return Outcome::Trouble;
                        }
                        different
                    }
                }
            };
            Vec::new()
        }
    };
    let differs = match params.format {
        Format::Ifdef => ifdef_differs,
        Format::SideBySide => side_by_side_different,
        _ => !result.is_empty(),
    };
    if params.brief {
        if differs {
            print_files_differ("Files", params);
        }
    } else if params.format != Format::SideBySide {
        let header = if !differs {
            &[][..]
        } else {
            header.unwrap_or_default()
        };
        let colored =
            output_palette(params).map(|palette| colorize(&result, params.format, &palette));
        let mut stdout = stdout().lock();
        let written = stdout
            .write_all(header)
            .and_then(|()| stdout.write_all(colored.as_deref().unwrap_or(&result)))
            .and_then(|()| stdout.flush());
        if let Err(error) = written {
            // A reader that went away, as with `| head`, is not worth a message.
            if error.kind() != io::ErrorKind::BrokenPipe {
                report_failure_to_read_input_file(
                    &params.executable,
                    &OsString::from("standard output"),
                    &error,
                );
            }
            return Outcome::Trouble;
        }
    }
    // An ed script cannot say that a file's last line lacks its newline, so,
    // like GNU diff, write the script anyway, then warn about each such file
    // and report trouble.
    if params.format == Format::Ed {
        let mut missing_newline = false;
        for (name, content) in [(&params.from, &from_content), (&params.to, &to_content)] {
            if content.last().is_some_and(|&byte| byte != b'\n') {
                eprintln!(
                    "{}: {}: No newline at end of file\n",
                    params.executable.to_string_lossy(),
                    name.to_string_lossy()
                );
                missing_newline = true;
            }
        }
        if missing_newline {
            return Outcome::Trouble;
        }
    }
    if !differs {
        if dropped_hunk {
            // Every hunk was dropped by --ignore-matching-lines, but the
            // files still differ, so report differences (exit status 1).
            Outcome::Different
        } else {
            maybe_report_identical_files();
            Outcome::Identical
        }
    } else {
        Outcome::Different
    }
}

/// Returns the palette to colorize the output with, or `None` when the
/// output is not to be colorized. An invalid `--palette` is reported and
/// disables colors.
fn output_palette(params: &Params) -> Option<Palette> {
    let enabled = match params.color {
        ColorWhen::Never => false,
        ColorWhen::Always => true,
        ColorWhen::Auto => {
            (params.presume_output_tty || stdout().is_terminal())
                && std::env::var_os("TERM").is_none_or(|term| term != "dumb")
        }
    };
    if !enabled {
        return None;
    }
    let Some(spec) = &params.palette else {
        return Some(Palette::default());
    };
    let executable = params.executable.to_string_lossy();
    match Palette::parse(spec) {
        Ok(palette) => Some(palette),
        Err(error) => {
            if let PaletteError::UnrecognizedPrefix(prefix) = error {
                eprintln!("{executable}: unrecognized prefix: {prefix}");
            }
            eprintln!("{executable}: unparsable value for --palette");
            None
        }
    }
}

/// Number of leading bytes inspected when deciding whether an input is binary.
const BINARY_PROBE_LEN: usize = 16 * 1024;

/// An input is treated as binary when a NUL byte occurs near its start.
fn is_binary(content: &[u8]) -> bool {
    content[..content.len().min(BINARY_PROBE_LEN)].contains(&0)
}

/// Print the one-line summary used instead of the differences, `kind` naming
/// what was compared.
fn print_files_differ(kind: &str, params: &Params) {
    let (from, to) = params.names();
    println!(
        "{kind} {} and {} differ",
        from.to_string_lossy(),
        to.to_string_lossy()
    );
}

/// When standard input is a directory, returns the path of the entry in it
/// that has the same name as `other`, provided `other` is not a directory.
/// Entries are reached through `/dev/fd/0`, which only names the directory
/// itself where it links to the open file, as with Linux procfs.
#[cfg(any(target_os = "linux", target_os = "android"))]
fn stdin_directory_entry(other: &OsString) -> Option<OsString> {
    let other = Path::new(other);
    if !stdin_is_directory() || other.is_dir() {
        return None;
    }
    Some(
        Path::new("/dev/fd/0")
            .join(other.file_name()?)
            .into_os_string(),
    )
}

#[cfg(not(any(target_os = "linux", target_os = "android")))]
fn stdin_directory_entry(_other: &OsString) -> Option<OsString> {
    None
}

#[cfg(unix)]
fn stdin_is_directory() -> bool {
    use std::os::fd::AsFd;

    io::stdin()
        .as_fd()
        .try_clone_to_owned()
        .ok()
        .and_then(|fd| fs::File::from(fd).metadata().ok())
        .is_some_and(|metadata| metadata.is_dir())
}

#[cfg(not(unix))]
fn stdin_is_directory() -> bool {
    false
}
