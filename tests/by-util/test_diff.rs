// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

use diffutilslib::assert_diff_eq;

use rstest::rstest;
use std::fs::File;
use uutests::{at_and_ts, new_ucmd};

#[rstest]
fn version(#[values("-v", "--version")] arg: &str) {
    new_ucmd!().arg(arg).succeeds().stdout_only(format!(
        "diff (uutils diffutils) {}\n",
        env!("CARGO_PKG_VERSION")
    ));
}

#[rstest]
fn no_differences(#[values(&[][..], &["-u"], &["-c"], &["-e"])] format: &[&str]) {
    let (at, ts) = at_and_ts!();
    at.touch("file");
    ts.ucmd()
        .args(format)
        .args(&["file", "file"])
        .succeeds()
        .no_stdout();
}

const SIDE_BY_SIDE_CASES: [(&[u8], &[u8], i32); 9] = [
    (b"alpha\n", b"alpha\n", 0),
    (b"alpha\n", b"alpha\nbeta\n", 1),
    (b"alpha\n", b"bravo\n", 1),
    (b"alpha", b"alpha\n", 1),
    (b"alpha", b"alpha", 0),
    (b"\xff\n", b"\xfe\n", 1),
    (b"", b"alpha\n", 1),
    (b"alpha\n", b"", 1),
    (b"", b"", 0),
];

#[test]
fn side_by_side_exit_status() {
    let (at, ts) = at_and_ts!();
    for (left_content, right_content, code) in SIDE_BY_SIDE_CASES {
        at.write_bytes("left", left_content);
        at.write_bytes("right", right_content);
        for options in [&["-y"][..], &["-y", "--width=40"]] {
            ts.ucmd()
                .args(options)
                .args(&["left", "right"])
                .run()
                .code_is(code)
                .no_stderr();
        }
    }
}

#[test]
fn side_by_side_brief() {
    let (at, ts) = at_and_ts!();
    for (left_content, right_content, code) in SIDE_BY_SIDE_CASES {
        at.write_bytes("left", left_content);
        at.write_bytes("right", right_content);
        let expected = if code == 1 {
            "Files left and right differ\n"
        } else {
            ""
        };
        ts.ucmd()
            .args(&["-y", "-q", "left", "right"])
            .run()
            .code_is(code)
            .stdout_is(expected)
            .no_stderr();
    }
}

#[test]
fn side_by_side_report_identical_files() {
    let (at, ts) = at_and_ts!();
    let identical = "Files left and right are identical\n";
    for (left_content, right_content, code) in SIDE_BY_SIDE_CASES {
        at.write_bytes("left", left_content);
        at.write_bytes("right", right_content);
        let result = ts.ucmd().args(&["-y", "-s", "left", "right"]).run();
        result.code_is(code).no_stderr();
        if code == 0 {
            result.stdout_str_check(|stdout| stdout.ends_with(identical));
        } else {
            assert!(!result
                .stdout()
                .windows(identical.len())
                .any(|window| window == identical.as_bytes()));
        }
    }
}

// In a directory comparison every pair of files gets its header, also when
// the files are identical or empty.
#[test]
fn side_by_side_directories() {
    let (at, ts) = at_and_ts!();
    for dir in ["a", "b"] {
        at.mkdir(dir);
        at.write(format!("{dir}/same"), "same\n");
        at.touch(format!("{dir}/empty"));
    }
    at.write("a/only", "x\n");
    let s = std::path::MAIN_SEPARATOR;

    ts.ucmd()
        .args(&["-r", "-y", "-W", "30", "a", "b"])
        .fails_with_code(1)
        .stdout_is(format!(
            "diff -r -y -W 30 a{s}empty b{s}empty\n\
             Only in a: only\n\
             diff -r -y -W 30 a{s}same b{s}same\nsame\t\tsame\n"
        ));

    at.write("a/diff", "alpha\n");
    at.write("b/diff", "bravo\n");
    ts.ucmd()
        .args(&["-r", "-y", "-W", "30", "a", "b"])
        .fails_with_code(1)
        .stdout_contains(format!("diff -r -y -W 30 a{s}diff b{s}diff\n"))
        .stdout_contains(format!("diff -r -y -W 30 a{s}empty b{s}empty\n"));
}

#[test]
fn side_by_side_missing_file() {
    let (at, ts) = at_and_ts!();
    at.write("left", "alpha\n");

    #[cfg(not(windows))]
    let error_message = "No such file or directory";
    #[cfg(windows)]
    let error_message = "The system cannot find the file specified.";

    ts.ucmd()
        .args(&["-y", "left", "right"])
        .fails_with_code(2)
        .no_stdout()
        .stderr_is(format!("diff: right: {error_message}\n"));
}

// The same file, then two files with the same content.
#[rstest]
fn no_differences_report_identical_files(
    #[values(&[][..], &["-u"], &["-c"], &["-e"])] format: &[&str],
    #[values("file1", "file2")] second: &str,
) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "foo\n");
    ts.ucmd()
        .args(format)
        .args(&["-s", "file1", second])
        .succeeds()
        .stdout_is(format!("Files file1 and {second} are identical\n"));
}

// Side by side output still shows the lines of two identical files.
#[test]
fn no_differences_side_by_side() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\nbar\n");
    at.write("file2", "foo\nbar\n");
    ts.ucmd()
        .args(&["-y", "--width=40", "file1", "file2"])
        .succeeds()
        .stdout_is("foo\t\t   foo\nbar\t\t   bar\n");
}

// Ifdef output of two identical files is the file itself.
#[test]
fn no_differences_ifdef() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\nbar\n");
    at.write("file2", "foo\nbar\n");
    ts.ucmd()
        .args(&["-D", "X", "file1", "file2"])
        .succeeds()
        .stdout_is("foo\nbar\n");
    ts.ucmd()
        .args(&["-D", "X", "-s", "file1", "file2"])
        .succeeds()
        .stdout_is("foo\nbar\nFiles file1 and file2 are identical\n");
}

// Comparing a file with itself still prints its lines in side by side and
// ifdef output.
#[test]
fn same_file_prints_lines() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\nbar\n");
    ts.ucmd()
        .args(&["-D", "X", "file1", "file1"])
        .succeeds()
        .stdout_is("foo\nbar\n");
    ts.ucmd()
        .args(&["-y", "--width=40", "file1", "file1"])
        .succeeds()
        .stdout_is("foo\t\t   foo\nbar\t\t   bar\n");
    ts.ucmd()
        .args(&["-u", "file1", "file1"])
        .succeeds()
        .no_stdout();
}

// Standard input given as both files is read once and compared with itself,
// so side by side and ifdef output print its lines, as GNU diff does.
#[test]
fn stdin_twice_ifdef_prints_lines() {
    new_ucmd!()
        .args(&["-D", "X", "-", "-"])
        .pipe_in("foo\nbar\n")
        .succeeds()
        .stdout_is("foo\nbar\n");
}

#[test]
fn stdin_twice_side_by_side_prints_lines() {
    new_ucmd!()
        .args(&["-y", "--width=40", "-", "-"])
        .pipe_in("foo\nbar\n")
        .succeeds()
        .stdout_is("foo\t\t   foo\nbar\t\t   bar\n");
}

#[test]
fn stdin_twice_normal_prints_nothing() {
    new_ucmd!()
        .args(&["-", "-"])
        .pipe_in("foo\nbar\n")
        // without lines to print, standard input is not read
        .ignore_stdin_write_error()
        .succeeds()
        .no_stdout();
}

#[rstest]
fn differences(#[values(&[][..], &["-u"], &["-c"], &["-e"])] format: &[&str]) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "bar\n");
    ts.ucmd()
        .args(format)
        .args(&["file1", "file2"])
        .fails_with_code(1)
        .stdout_check(|s| !s.is_empty());
}

#[rstest]
fn differences_brief(#[values(&[][..], &["-u"], &["-c"], &["-e"])] format: &[&str]) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "bar\n");
    ts.ucmd()
        .args(format)
        .args(&["-q", "file1", "file2"])
        .fails_with_code(1)
        .stdout_is("Files file1 and file2 differ\n");
}

// An ed script cannot say that a newline is missing, so `-e` writes the
// script anyway, treating the last line as if it had its newline, then warns
// about each file that lacks one (#332).
#[rstest]
#[case::both("foo", "bar", "1c\nbar\n.\n", "file1 file2")]
#[case::from("a\nb", "a\nc\n", "2c\nc\n.\n", "file1")]
#[case::to("a\nb\n", "a\nc", "2c\nc\n.\n", "file2")]
#[case::only_the_newline("a\n", "a", "", "file2")]
#[case::same_content("a\nb", "a\nb", "", "file1 file2")]
#[case::from_empty("", "a\nb", "0a\na\nb\n.\n", "file2")]
fn missing_newline_ed(
    #[case] from: &str,
    #[case] to: &str,
    #[case] script: &str,
    #[case] warned: &str,
) {
    let (at, ts) = at_and_ts!();
    at.write("file1", from);
    at.write("file2", to);
    let warnings: String = warned
        .split(' ')
        .map(|name| format!("diff: {name}: No newline at end of file\n\n"))
        .collect();
    ts.ucmd()
        .args(&["-e", "file1", "file2"])
        .fails_with_code(2)
        .stdout_is(script)
        .stderr_is(warnings);
}

#[test]
fn missing_newline_ed_brief() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "a\nb");
    at.write("file2", "a\nc\n");
    ts.ucmd()
        .args(&["-e", "-q", "file1", "file2"])
        .fails_with_code(2)
        .stdout_is("Files file1 and file2 differ\n")
        .stderr_is("diff: file1: No newline at end of file\n\n");
}

#[test]
fn huge_tabsize() {
    new_ucmd!()
        .args(&["--tabsize=18446744073709551615", "foo", "bar"])
        .fails_with_code(2)
        .no_stdout()
        .stderr_contains("invalid tabsize «18446744073709551615»");
}

#[rstest]
#[case::second(&["file1", "-"], "bar\n", "--- file1\tTIMESTAMP\n+++ -\tTIMESTAMP\n")]
#[case::first(&["-", "file2"], "foo\n", "--- -\tTIMESTAMP\n+++ file2\tTIMESTAMP\n")]
fn read_from_stdin(#[case] operands: &[&str], #[case] input: &str, #[case] headers: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "bar\n");

    let result = ts
        .ucmd()
        .arg("-u")
        .args(operands)
        .pipe_in(input)
        .fails_with_code(1);
    assert_diff_eq!(
        result.stdout(),
        format!("{headers}@@ -1 +1 @@\n-foo\n+bar\n")
    );
}

#[cfg(unix)]
#[test]
fn read_from_dev_stdin() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");

    let result = ts
        .ucmd()
        .args(&["-u", "file1", "/dev/stdin"])
        .pipe_in("bar\n")
        .fails_with_code(1);
    assert_diff_eq!(
        result.stdout(),
        "--- file1\tTIMESTAMP\n+++ /dev/stdin\tTIMESTAMP\n@@ -1 +1 @@\n-foo\n+bar\n"
    );
}

#[test]
fn both_from_stdin() {
    new_ucmd!().args(&["-u", "-", "-"]).succeeds().no_stdout();
}

#[rstest]
fn missing_file_as_empty(#[values("-N", "--new-file", "--unidirectional-new-file")] option: &str) {
    let (at, ts) = at_and_ts!();
    at.write("present", "kiwi\nmango\n");

    ts.ucmd()
        .args(&[option, "absent", "present"])
        .fails_with_code(1)
        .stdout_is("0a1,2\n> kiwi\n> mango\n");
}

#[rstest]
#[case::new_file(&["-N", "present", "absent"], 1, "1,2d0\n< kiwi\n< mango\n")]
// Only a missing first operand is accepted here.
#[case::unidirectional(&["--unidirectional-new-file", "present", "absent"], 2, "")]
// Without the option, a missing file is trouble.
#[case::no_option(&["absent", "present"], 2, "")]
fn missing_second_file(#[case] args: &[&str], #[case] code: i32, #[case] expected: &str) {
    let (at, ts) = at_and_ts!();
    at.write("present", "kiwi\nmango\n");

    ts.ucmd().args(args).run().code_is(code).stdout_is(expected);
}

// TZ is not honored on Windows.
#[cfg(unix)]
#[rstest]
#[case::unified_c(
    "-u",
    "C",
    ["---", "+++"],
    "1970-01-01 00:00:00.000000000 +0000",
    "2009-02-13 23:31:30.250000000 +0000"
)]
#[case::context_utf8(
    "-c",
    "en_US.UTF-8",
    ["***", "---"],
    "1970-01-01 00:00:00.000000000 +0000",
    "2009-02-13 23:31:30.250000000 +0000"
)]
#[case::context_c(
    "-c",
    "C",
    ["***", "---"],
    "Thu Jan  1 00:00:00 1970",
    "Fri Feb 13 23:31:30 2009"
)]
fn missing_file_header_timestamp(
    #[case] format: &str,
    #[case] locale: &str,
    #[case] markers: [&str; 2],
    #[case] epoch: &str,
    #[case] timestamp: &str,
    // --unidirectional-new-file only accepts a missing first operand.
    #[values(
        ("-N", false),
        ("--new-file", false),
        ("--unidirectional-new-file", false),
        ("-N", true),
        ("--new-file", true)
    )]
    option_and_reverse: (&str, bool),
    #[values(false, true)] recursive: bool,
) {
    let (option, reverse) = option_and_reverse;
    let (at, ts) = at_and_ts!();
    at.mkdir("left");
    at.mkdir_all("right/nested");
    at.write("right/nested/file", "kiwi\n");
    let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_234_567_890_250);
    File::options()
        .write(true)
        .open(at.plus("right/nested/file"))
        .unwrap()
        .set_modified(mtime)
        .unwrap();
    let absent = "left/nested/file";
    let present = "right/nested/file";

    let headers = if reverse {
        format!(
            "{} {present}\t{timestamp}\n{} {absent}\t{epoch}\n",
            markers[0], markers[1]
        )
    } else {
        format!(
            "{} {absent}\t{epoch}\n{} {present}\t{timestamp}\n",
            markers[0], markers[1]
        )
    };
    let (from, to) = if recursive {
        ("left", "right")
    } else {
        (absent, present)
    };
    let mut cmd = ts.ucmd();
    cmd.env("TZ", "UTC0")
        .env("LC_ALL", locale)
        .arg(format)
        .arg(option);
    if recursive {
        cmd.arg("-r");
    }
    cmd.arg(if reverse { to } else { from })
        .arg(if reverse { from } else { to })
        .fails_with_code(1)
        .no_stderr()
        .stdout_contains(&headers);
}

#[rstest]
fn missing_file_as_empty_keeps_stdin_timestamp(
    #[values("-u", "-c")] format: &str,
    #[values(["-", "file"], ["file", "-"])] operands: [&str; 2],
) {
    let (at, ts) = at_and_ts!();
    at.write("file", "file\n");

    ts.ucmd()
        .args(&[format, "-N"])
        .args(&operands)
        .pipe_in("stdin\n")
        .fails_with_code(1)
        .no_stderr()
        .stdout_does_not_contain("1970");
}

#[test]
fn binary_files() {
    let (at, ts) = at_and_ts!();
    at.write_bytes("left.bin", b"header\x00\x7fpayload-one\n");
    at.write_bytes("right.bin", b"header\x00\x7fpayload-two\n");

    ts.ucmd()
        .args(&["left.bin", "right.bin"])
        .fails_with_code(1)
        .stdout_only("Binary files left.bin and right.bin differ\n");

    // Identical binary inputs are not reported.
    ts.ucmd()
        .args(&["left.bin", "-"])
        .pipe_in(b"header\x00\x7fpayload-one\n".to_vec())
        .succeeds()
        .no_stdout();

    // -q keeps its usual wording.
    ts.ucmd()
        .args(&["-q", "left.bin", "right.bin"])
        .fails_with_code(1)
        .stdout_only("Files left.bin and right.bin differ\n");
}

// -a and --text force a line-by-line comparison.
#[rstest]
fn binary_files_as_text(#[values("-a", "--text")] option: &str) {
    let (at, ts) = at_and_ts!();
    at.write_bytes("left.bin", b"header\x00\x7fpayload-one\n");
    at.write_bytes("right.bin", b"header\x00\x7fpayload-two\n");

    ts.ucmd()
        .args(&[option, "left.bin", "right.bin"])
        .fails_with_code(1)
        .stdout_str_check(|s| s.starts_with("1c1\n"));
}

#[cfg(any(target_os = "linux", target_os = "android"))]
#[test]
fn stdin_is_directory() {
    let (at, ts) = at_and_ts!();
    at.mkdir("dir");
    at.write("dir/notes", "alpha\n");
    at.write("notes", "beta\n");

    // The directory itself must be standard input, not its contents.
    ts.ucmd()
        .args(&["-", "notes"])
        .set_stdin(File::open(at.plus("dir")).unwrap())
        .fails_with_code(1)
        .stdout_is("1c1\n< alpha\n---\n> beta\n");
}

// Standard input that is not a directory can't be compared with a directory.
#[rstest]
#[case::stdin_first(&["-", "dir"])]
#[case::stdin_second(&["dir", "-"])]
#[case::brief(&["-q", "dir", "-"])]
#[case::new_file(&["-N", "-", "dir"])]
fn stdin_compared_with_directory(#[case] args: &[&str]) {
    let (at, ts) = at_and_ts!();
    at.mkdir("dir");
    at.write("dir/notes", "alpha\n");
    ts.ucmd()
        .args(args)
        .pipe_in("alpha\n")
        .fails_with_code(2)
        .no_stdout()
        .stderr_is("diff: cannot compare '-' to a directory\n");
}

const PLAIN: &str = "2c2\n< rain\n---\n> snow\n";
const COLORED: &str = "\x1b[36m2c2\x1b[0m\n\x1b[31m< rain\x1b[0m\n---\n\x1b[32m> snow\x1b[0m\n";

#[rstest]
#[case::always(&["--color=always"], None, COLORED)]
#[case::palette(
    &["--color=always", "--palette=de=4:ad=7"],
    None,
    "\x1b[36m2c2\x1b[0m\n\x1b[4m< rain\x1b[0m\n---\n\x1b[7m> snow\x1b[0m\n"
)]
#[case::palette_before_color(
    &["--palette", "ln=1", "--color=always"],
    None,
    "\x1b[1m2c2\x1b[0m\n\x1b[31m< rain\x1b[0m\n---\n\x1b[32m> snow\x1b[0m\n"
)]
// Standard output is not a terminal here, and TERM=dumb never gets colors.
#[case::auto_not_a_terminal(&["--color"], Some("dumb"), PLAIN)]
#[case::auto_dumb_terminal(&["--color=auto", "---presume-output-tty"], Some("dumb"), PLAIN)]
// Like GNU diff, an unset TERM does not disable --color=auto on a terminal.
#[case::auto_unset_term(&["--color=auto", "---presume-output-tty"], None, COLORED)]
fn color(#[case] options: &[&str], #[case] term: Option<&str>, #[case] expected: &str) {
    let (at, ts) = at_and_ts!();
    at.write("old", "sun\nrain\n");
    at.write("new", "sun\nsnow\n");

    // The environment of the command is cleared, so TERM is only set here.
    let mut cmd = ts.ucmd();
    if let Some(term) = term {
        cmd.env("TERM", term);
    }
    cmd.args(options)
        .args(&["old", "new"])
        .fails_with_code(1)
        .stdout_only(expected);
}

// An invalid palette is reported and disables colors.
#[test]
fn color_invalid_palette() {
    let (at, ts) = at_and_ts!();
    at.write("old", "sun\nrain\n");
    at.write("new", "sun\nsnow\n");

    ts.ucmd()
        .args(&["--color=always", "--palette=up=1", "old", "new"])
        .fails_with_code(1)
        .stdout_is(PLAIN)
        .stderr_contains("unrecognized prefix: up");
}

#[rstest]
#[case::invalid_value("--color=sometimes", "invalid color 'sometimes'")]
#[case::misspelled("--colour", "unrecognized option '--colour'")]
fn color_bad_option(#[case] option: &str, #[case] error: &str) {
    let (at, ts) = at_and_ts!();
    at.write("old", "sun\nrain\n");
    at.write("new", "sun\nsnow\n");

    ts.ucmd()
        .args(&[option, "old", "new"])
        .fails_with_code(2)
        .stderr_contains(error);
}

// With -t, the column moves like on a terminal: back to the start after a
// carriage return, where the line marker is printed again, and one back for
// a backspace. Other control characters take no room.
#[test]
fn expand_tabs_after_control_characters() {
    let (at, ts) = at_and_ts!();
    at.write(
        "old",
        "ab\rc\t1\nabc\x08d\t1\n\x08x\t1\na\x01\x1bb\t1\nend\r\n",
    );
    at.write(
        "new",
        "ab\rc\t2\nabc\x08d\t2\n\x08x\t2\na\x01\x1bb\t2\nend\r\n",
    );
    let diff = |format: &str| {
        ts.ucmd()
            .args(&["-t", format, "old", "new"])
            .fails_with_code(1)
    };

    diff("--normal").stdout_only(
        "1,4c1,4\n\
         < ab\r< c       1\n\
         < abc\x08d     1\n\
         < x       1\n\
         < a\x01\x1bb      1\n\
         ---\n\
         > ab\r> c       2\n\
         > abc\x08d     2\n\
         > x       2\n\
         > a\x01\x1bb      2\n",
    );
    // The unified format does not repeat its marker.
    diff("-U0").stdout_str_check(|s| {
        s.ends_with(
            "@@ -1,4 +1,4 @@\n\
         -ab\rc       1\n\
         -abc\x08d     1\n\
         -x       1\n\
         -a\x01\x1bb      1\n\
         +ab\rc       2\n\
         +abc\x08d     2\n\
         +x       2\n\
         +a\x01\x1bb      2\n",
        )
    });
    diff("-C0").stdout_str_check(|s| {
        s.ends_with(
            "*** 1,4 ****\n\
         ! ab\r! c       1\n\
         ! abc\x08d     1\n\
         ! x       1\n\
         ! a\x01\x1bb      1\n\
         --- 1,4 ----\n\
         ! ab\r! c       2\n\
         ! abc\x08d     2\n\
         ! x       2\n\
         ! a\x01\x1bb      2\n",
        )
    });
}

#[cfg(target_os = "linux")]
#[test]
fn write_error() {
    let (at, ts) = at_and_ts!();
    at.write("old", "left\n");
    at.write("new", "right\n");

    ts.ucmd()
        .args(&["old", "new"])
        .set_stdout(File::create("/dev/full").unwrap())
        .fails_with_code(2)
        .stderr_is("diff: standard output: No space left on device\n");
}

const TRADITIONAL: &str = "Fri Feb 13 23:31:30 2009";
const ISO: &str = "2009-02-13 23:31:30.250000000 +0000";

// LC_ALL overrides LC_TIME, which overrides LANG; empty values are unset.
// TZ is not honored on Windows.
#[cfg(unix)]
#[rstest]
#[case::lc_all_c(&[("LC_ALL", "C")], TRADITIONAL)]
#[case::lc_all_posix(&[("LC_ALL", "POSIX"), ("LC_TIME", "en_US.UTF-8")], TRADITIONAL)]
#[case::lc_all_utf8(&[("LC_ALL", "en_US.UTF-8"), ("LC_TIME", "C")], ISO)]
#[case::lc_time_c(&[("LC_TIME", "C"), ("LANG", "en_US.UTF-8")], TRADITIONAL)]
#[case::lc_time_utf8(&[("LC_TIME", "en_US.UTF-8"), ("LANG", "C")], ISO)]
#[case::lang_posix(&[("LC_ALL", ""), ("LC_TIME", ""), ("LANG", "POSIX")], TRADITIONAL)]
#[case::lang_utf8(&[("LANG", "fr_FR.UTF-8")], ISO)]
fn context_timestamp_follows_time_locale(
    #[case] variables: &[(&str, &str)],
    #[case] timestamp: &str,
) {
    let (at, ts) = at_and_ts!();
    at.write("old", "left\n");
    at.write("new", "right\n");
    // 2009-02-13 23:31:30.25 UTC
    let mtime = std::time::UNIX_EPOCH + std::time::Duration::from_millis(1_234_567_890_250);
    for path in ["old", "new"] {
        File::options()
            .write(true)
            .open(at.plus(path))
            .unwrap()
            .set_modified(mtime)
            .unwrap();
    }

    let expected = format!("*** old\t{timestamp}\n--- new\t{timestamp}\n");
    // The command starts with a cleared environment except for the
    // LC_ALL=C default, which an empty value unsets.
    ts.ucmd()
        .env("TZ", "UTC0")
        .env("LC_ALL", "")
        .envs(variables.iter().copied())
        .args(&["-c", "old", "new"])
        .fails_with_code(1)
        .stdout_str_check(|s| s.starts_with(&expected));
}

#[test]
fn compare_directories() {
    let (at, ts) = at_and_ts!();
    let left = "left";
    let right = "right";
    for dir in [left, right] {
        at.mkdir_all(format!("{dir}/nested/inner"));
        at.write(format!("{dir}/equal"), "same\n");
    }
    at.write("left/changed", "old\n");
    at.write("right/changed", "new\n");
    at.write("left/nested/inner/deep", "one\n");
    at.write("right/nested/inner/deep", "two\n");
    at.write("left/gone", "bye\n");
    at.write("right/added", "hi\n");
    at.write("left/kind", "file\n");
    at.mkdir("right/kind");
    // Entry names are joined to the directories with the native separator.
    let s = std::path::MAIN_SEPARATOR;

    ts.ucmd()
        .args(&[left, right])
        .fails_with_code(1)
        .stdout_is(format!(
            "Only in {right}: added\n\
             diff {left}{s}changed {right}{s}changed\n1c1\n< old\n---\n> new\n\
             Only in {left}: gone\n\
             File {left}{s}kind is a regular file while file {right}{s}kind is a directory\n\
             Common subdirectories: {left}{s}nested and {right}{s}nested\n"
        ));

    // Options are repeated as given in the headers, and trailing slashes
    // do not end up in the compared paths.
    ts.ucmd()
        .args(&["-r", "-q", &format!("{left}/"), right])
        .fails_with_code(1)
        .stdout_is(format!(
            "Only in {right}: added\n\
             Files {left}{s}changed and {right}{s}changed differ\n\
             Only in {left}/: gone\n\
             File {left}{s}kind is a regular file while file {right}{s}kind is a directory\n\
             Files {left}{s}nested{s}inner{s}deep and {right}{s}nested{s}inner{s}deep differ\n"
        ));

    ts.ucmd()
        .args(&["-N", "-r", "-e", left, right])
        .fails_with_code(1)
        .stdout_is(format!(
            "diff -N -r -e {left}{s}added {right}{s}added\n0a\nhi\n.\n\
             diff -N -r -e {left}{s}changed {right}{s}changed\n1c\nnew\n.\n\
             diff -N -r -e {left}{s}gone {right}{s}gone\n1d\n\
             File {left}{s}kind is a regular file while file {right}{s}kind is a directory\n\
             diff -N -r -e {left}{s}nested{s}inner{s}deep {right}{s}nested{s}inner{s}deep\n1c\ntwo\n.\n"
        ));

    // -s reports the identical files, but a directory is not compared with
    // itself.
    ts.ucmd()
        .args(&["-r", "-s", left, left])
        .succeeds()
        .no_stdout();

    let copy = "copy";
    at.mkdir_all("copy/nested/inner");
    at.write("copy/changed", "old\n");
    at.write("copy/equal", "same\n");
    at.write("copy/nested/inner/deep", "one\n");
    ts.ucmd()
        .args(&["-r", "-s", left, copy])
        .fails_with_code(1)
        .stdout_is(format!(
            "Files {left}{s}changed and {copy}{s}changed are identical\n\
             Files {left}{s}equal and {copy}{s}equal are identical\n\
             Only in {left}: gone\n\
             Only in {left}: kind\n\
             Files {left}{s}nested{s}inner{s}deep and {copy}{s}nested{s}inner{s}deep are identical\n"
        ));
}

#[cfg(unix)]
#[test]
fn compare_directories_special_entries() {
    let (at, ts) = at_and_ts!();
    for dir in ["one", "two"] {
        at.mkdir_all(format!("{dir}/tools/bin"));
        // Links to the same directory are not compared.
        at.relative_symlink_dir("..", format!("{dir}/parent"));
        at.mkfifo(format!("{dir}/queue"));
    }
    at.write("one/tools/bin/run", "go\n");
    std::fs::remove_dir_all(at.plus("two/tools")).unwrap();

    ts.ucmd()
        .args(&["-N", "one", "two"])
        .fails_with_code(1)
        .stdout_is(
            "File one/queue is a fifo while file two/queue is a fifo\n\
             Common subdirectories: one/tools and two/tools\n",
        );

    ts.ucmd()
        .args(&["-r", "-N", "one", "two"])
        .fails_with_code(1)
        .stdout_is(
            "File one/queue is a fifo while file two/queue is a fifo\n\
             diff -r -N one/tools/bin/run two/tools/bin/run\n1d0\n< go\n",
        );

    // A link back to a directory being compared is reported.
    at.relative_symlink_dir("..", "one/tools/again");
    at.mkdir("two/tools");
    at.relative_symlink_dir("..", "two/tools/again");
    ts.ucmd()
        .args(&["-r", "one", "two"])
        .fails_with_code(2)
        .stdout_contains("Only in one/tools: bin\n")
        .stderr_is("diff: one/tools/again: recursive directory loop\n");
}

// A link back to a parent is only a loop when the other side loops too, or
// has nothing there: a real directory on the other side ends the recursion.
#[cfg(unix)]
#[test]
fn recursive_loop_on_one_side_only() {
    let (at, ts) = at_and_ts!();
    at.mkdir_all("one/sub");
    at.mkdir_all("two/sub/loop");
    at.relative_symlink_dir("..", "one/sub/loop");

    for (from, to) in [("one", "two"), ("two", "one")] {
        ts.ucmd()
            .args(&["-r", from, to])
            .fails_with_code(1)
            .stdout_only("Only in one/sub/loop: sub\n");
    }

    // With -N a missing directory is compared as an empty one, which would
    // never end the recursion.
    std::fs::remove_dir(at.plus("two/sub/loop")).unwrap();
    for (from, to) in [("one", "two"), ("two", "one")] {
        ts.ucmd()
            .args(&["-r", "-N", from, to])
            .fails_with_code(2)
            .stderr_is("diff: one/sub/loop: recursive directory loop\n");
    }

    // Each side is checked against its own ancestors: here the links lead to
    // the top of the other side, and only loop one level further down.
    std::fs::remove_file(at.plus("one/sub/loop")).unwrap();
    at.relative_symlink_dir("../../two", "one/sub/loop");
    at.relative_symlink_dir("../../one", "two/sub/loop");
    ts.ucmd()
        .args(&["-r", "one", "two"])
        .fails_with_code(2)
        .stderr_is("diff: one/sub/loop/sub/loop: recursive directory loop\n");
}

#[test]
fn directory_name_matching() {
    let (at, ts) = at_and_ts!();
    let left = "left";
    let right = "right";
    at.mkdir_all("left/lib");
    at.mkdir_all("right/lib");
    for name in ["Readme", "notes", "lib/early"] {
        at.write(format!("{left}/{name}"), "v1\n");
    }
    for name in ["readme", "Notes", "Todo", "lib/EARLY"] {
        at.write(format!("{right}/{name}"), "v1\n");
    }
    // Names differing only by case can only coexist on case-sensitive file
    // systems; there, they pair in byte order.
    at.write("left/README", "v1\n");
    let case_sensitive = std::fs::read_dir(at.plus(left)).unwrap().count() == 4;
    let unpaired_readme = if case_sensitive {
        format!("Only in {left}: Readme\n")
    } else {
        String::new()
    };
    let s = std::path::MAIN_SEPARATOR;

    ts.ucmd()
        .args(&["-r", "--ignore-file-name-case", left, right])
        .fails_with_code(1)
        .stdout_is(format!("{unpaired_readme}Only in {right}: Todo\n"));

    // -S only skips names at the top level.
    ts.ucmd()
        .args(&["-r", "-S", "l", left, right])
        .fails_with_code(1)
        .stdout_is(format!(
            "Only in {right}{s}lib: EARLY\nOnly in {left}{s}lib: early\n\
             Only in {left}: notes\nOnly in {right}: readme\n"
        ));

    // The starting name is matched regardless of case too.
    ts.ucmd()
        .args(&[
            "--starting-file=NOTES",
            "--ignore-file-name-case",
            left,
            right,
        ])
        .fails_with_code(1)
        .stdout_is(format!("{unpaired_readme}Only in {right}: Todo\n"));

    // A file compared with a directory finds its counterpart regardless of case.
    ts.ucmd()
        .args(&["--ignore-file-name-case", &format!("{left}{s}notes"), right])
        .succeeds()
        .no_stdout();
}

// Among names differing only by case, the one that is the same on both sides
// is the counterpart, whichever sorts first.
#[test]
fn ignore_file_name_case_prefers_exact_match() {
    let (at, ts) = at_and_ts!();
    at.mkdir("one");
    at.mkdir("two");
    at.write("one/f", "same\n");
    at.write("two/f", "same\n");
    at.write("two/F", "other\n");
    if std::fs::read_dir(at.plus("two")).unwrap().count() != 2 {
        // The file system is not case-sensitive.
        return;
    }

    for (from, to, only_in) in [("one", "two", "two"), ("two", "one", "two")] {
        ts.ucmd()
            .args(&["-r", "--ignore-file-name-case", from, to])
            .fails_with_code(1)
            .stdout_only(format!("Only in {only_in}: F\n"));
    }
}

#[test]
fn ignore_file_name_case_reports_unpaired_after_pairs() {
    let (at, ts) = at_and_ts!();
    at.mkdir("one");
    at.mkdir("two");
    at.write("one/B", "1\n");
    at.write("one/b", "1\n");
    at.write("two/b", "2\n");
    at.write("one/c", "1\n");
    at.write("two/C", "2\n");
    at.write("two/c", "2\n");
    if std::fs::read_dir(at.plus("one")).unwrap().count() != 3 {
        // The file system is not case-sensitive.
        return;
    }

    ts.ucmd()
        .args(&["-r", "--ignore-file-name-case", "one", "two"])
        .fails_with_code(1)
        .stdout_only(concat!(
            "diff -r --ignore-file-name-case one/b two/b\n",
            "1c1\n< 1\n---\n> 2\n",
            "Only in one: B\n",
            "diff -r --ignore-file-name-case one/c two/c\n",
            "1c1\n< 1\n---\n> 2\n",
            "Only in two: C\n",
        ));
}

#[cfg(unix)]
#[test]
fn no_dereference() {
    let (at, ts) = at_and_ts!();
    at.write("plain", "text\n");
    at.write("other", "text\n");
    at.relative_symlink_file("plain", "to-plain");
    at.relative_symlink_file("plain", "also-to-plain");
    at.relative_symlink_file("other", "to-other");

    ts.ucmd()
        .args(&["plain", "to-other"])
        .succeeds()
        .no_stdout();

    ts.ucmd()
        .args(&["--no-dereference", "plain", "to-other"])
        .fails_with_code(1)
        .stdout_is("File plain is a regular file while file to-other is a symbolic link\n");

    ts.ucmd()
        .args(&["--no-dereference", "to-plain", "also-to-plain"])
        .succeeds()
        .no_stdout();

    ts.ucmd()
        .args(&["--no-dereference", "to-plain", "to-other"])
        .fails_with_code(1)
        .stdout_is("Symbolic links 'to-plain' -> 'plain' and 'to-other' -> 'other' differ\n");

    // In directories, dangling links are entries like any other.
    at.mkdir("left");
    at.mkdir("right");
    at.relative_symlink_file("missing", "left/dangling");
    at.relative_symlink_file("../plain", "right/dangling");
    ts.ucmd()
        .args(&["-r", "--no-dereference", "left", "right"])
        .fails_with_code(1)
        .stdout_is(
            "Symbolic links 'left/dangling' -> 'missing' and 'right/dangling' -> '../plain' differ\n",
        );

    ts.ucmd()
        .args(&["-r", "left", "right"])
        .fails_with_code(2)
        .stderr_contains("dangling: No such file or directory");

    // Links with the same target are identical files.
    ts.ucmd()
        .args(&["-s", "--no-dereference", "to-plain", "also-to-plain"])
        .succeeds()
        .stdout_is("Files to-plain and also-to-plain are identical\n");

    // A file compared with a directory is looked up in it, and that entry is
    // not followed either.
    at.write("left/plain", "text\n");
    at.relative_symlink_file("../other", "left/to-other");
    ts.ucmd()
        .args(&["--no-dereference", "plain", "left"])
        .succeeds()
        .no_stdout();

    ts.ucmd()
        .args(&["--no-dereference", "left", "to-other"])
        .fails_with_code(1)
        .stdout_is(
            "Symbolic links 'left/to-other' -> '../other' and 'to-other' -> 'other' differ\n",
        );
}

#[test]
fn compare_file_to_directory() {
    let (at, ts) = at_and_ts!();
    at.mkdir("d");
    at.write("a", "a\n");
    at.write("d/a", "da\n");
    // The name is joined to the directory with the native separator.
    let da = format!("d{}a", std::path::MAIN_SEPARATOR);

    let result = ts.ucmd().args(&["-u", "d", "a"]).fails_with_code(1);
    assert_diff_eq!(
        result.stdout(),
        format!("--- {da}\tTIMESTAMP\n+++ a\tTIMESTAMP\n@@ -1 +1 @@\n-da\n+a\n")
    );

    let result = ts.ucmd().args(&["-u", "a", "d"]).fails_with_code(1);
    assert_diff_eq!(
        result.stdout(),
        format!("--- a\tTIMESTAMP\n+++ {da}\tTIMESTAMP\n@@ -1 +1 @@\n-a\n+da\n")
    );
}

// A directory compared with something that is not a regular file, like a
// character device, is still compared through its entry of the same name.
#[cfg(unix)]
#[test]
fn compare_device_to_directory() {
    let (at, ts) = at_and_ts!();
    at.mkdir("d");
    at.write("d/null", "da\n");

    ts.ucmd()
        .args(&["d", "/dev/null"])
        .fails_with_code(1)
        .stdout_is("1d0\n< da\n");

    ts.ucmd()
        .args(&["/dev/null", "d"])
        .fails_with_code(1)
        .stdout_is("0a1\n> da\n");

    // With -N, a missing entry compares as empty.
    at.mkdir("empty");
    ts.ucmd()
        .args(&["-N", "empty", "/dev/null"])
        .succeeds()
        .no_output();
}

// Regression for #269: the `-y` gutter marker must sit at the middle of the gutter.
#[rstest]
// --expand-tabs: padding is spaces.
#[case::expand_tabs(&["--expand-tabs"], "aa                 <\n                   >    bb\n")]
// Default (expand_tabs: false): padding goes through the tab path.
#[case::tabs(&[], "aa\t\t   <\n\t\t   >\tbb\n")]
fn sdiff_gutter_marker_column(#[case] options: &[&str], #[case] expected: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "aa\n");
    at.write("file2", "bb\n");

    ts.ucmd()
        .args(&["-y", "--width=40"])
        .args(options)
        .args(&["file1", "file2"])
        .run()
        .stdout_is(expected);
}

// The last row ends without a newline when neither side has one; every other
// row is terminated, even if it holds an unterminated line.
#[rstest]
#[case::added("a\n", "a\nb", "a\t\t\t\t\t\t\t\ta\n\t\t\t\t\t\t\t      >\tb")]
#[case::deleted("a\nb", "a\n", "a\t\t\t\t\t\t\t\ta\nb\t\t\t\t\t\t\t      <")]
#[case::followed_by_another_row(
    "a\nb",
    "a\nc\n",
    "a\t\t\t\t\t\t\t\ta\nb\t\t\t\t\t\t\t      <\n\t\t\t\t\t\t\t      >\tc\n"
)]
fn sdiff_last_line_without_newline(#[case] old: &str, #[case] new: &str, #[case] expected: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", old);
    at.write("file2", new);

    ts.ucmd()
        .arg("-y")
        .args(&["file1", "file2"])
        .run()
        .stdout_is(expected);
}

#[rstest]
#[case::delete_and_append(
    "north\neast\nsouth\nwest\n",
    "north\nsouth\nwest\nup\ndown\n",
    "2d1\n< east\n4a4,5\n> up\n> down\n"
)]
#[case::append_to_empty("", "north\n", "0a1\n> north\n")]
#[case::append_one(
    "north\neast\nsouth\nwest\n",
    "north\neast\nsouth\nwest\nup\n",
    "4a5\n> up\n"
)]
fn normal_format_single_line_ranges(#[case] old: &str, #[case] new: &str, #[case] expected: &str) {
    let (at, ts) = at_and_ts!();
    at.write("old", old);
    at.write("new", new);

    ts.ucmd()
        .args(&["old", "new"])
        .fails_with_code(1)
        .stdout_is(expected);
}

#[rstest]
#[case::single_line_deletion(
    "red\norange\nyellow\ngreen\nblue\n",
    "red\norange\nyellow\nblue\n",
    "4d\n"
)]
#[case::range_deletion("red\norange\nyellow\ngreen\nblue\n", "red\nblue\n", "2,4d\n")]
// GNU diff starts from the end of the file, so every command uses the line
// numbers of the original file.
#[case::deletions_last_to_first("a\nb\nc\nd\ne\n", "b\nd\n", "5d\n3d\n1d\n")]
#[case::appends_last_to_first("a\nb\n", "X\na\nb\nY\n", "2a\nY\n.\n0a\nX\n.\n")]
#[case::change_after_deletion("a\nb\nc\nd\n", "a\nX\nY\nc\n", "4d\n2c\nX\nY\n.\n")]
// A "." line is written as "..", then s/.// fixes it. Like GNU diff, no empty
// "a" command follows when it is the last line of the hunk.
#[case::dot_line_appended("a\nb\n", "a\nb\n.\n", "2a\n..\n.\ns/.//\n")]
#[case::dot_lines_changed("a\nb\n", ".\n.\nb\n", "1c\n..\n.\ns/.//\na\n..\n.\ns/.//\n")]
#[case::dot_line_in_change("a\nb\n", "a\n.\nc\n", "2c\n..\n.\ns/.//\na\nc\n.\n")]
fn ed_format(#[case] old: &str, #[case] new: &str, #[case] expected: &str) {
    let (at, ts) = at_and_ts!();
    at.write("old", old);
    at.write("new", new);

    ts.ucmd()
        .args(&["-e", "old", "new"])
        .fails_with_code(1)
        .stdout_is(expected);
}

#[test]
fn largest_context_length_wins_issue_340() {
    // The case from issue #340, GNU diff merges both changes into one hunk.
    let (at, ts) = at_and_ts!();
    at.write("old", "a\nb\nc\nd\ne\nf\ng\nh\n");
    at.write("new", "a\nB\nc\nd\ne\nf\nG\nh\n");
    ts.ucmd()
        .args(&["-U1", "-u", "old", "new"])
        .fails_with_code(1)
        .stdout_contains("\n@@ -1,8 +1,8 @@\n");
}

// With one changed line in the middle, the hunk header shows how many lines
// of context were used.
#[rstest]
#[case::unified_then_bare(&["-U1", "-u"], "\n@@ -7,7 +7,7 @@\n")]
#[case::bare_then_unified(&["-u", "-U1"], "\n@@ -7,7 +7,7 @@\n")]
#[case::larger_unified(&["-U5", "-u"], "\n@@ -5,11 +5,11 @@\n")]
#[case::two_unified(&["-U2", "-U1"], "\n@@ -8,5 +8,5 @@\n")]
#[case::long_unified(&["--unified=1", "--unified"], "\n@@ -7,7 +7,7 @@\n")]
#[case::number_u(&["-5u"], "\n@@ -5,11 +5,11 @@\n")]
#[case::context_then_bare(&["-C1", "-c"], "\n*** 7,13 ****\n")]
#[case::long_context_then_bare(&["--context=1", "--context"], "\n*** 7,13 ****\n")]
#[case::bare_then_long_context(&["--context", "--context=1"], "\n*** 7,13 ****\n")]
#[case::number_c(&["-5c"], "\n*** 5,15 ****\n")]
fn largest_context_length_wins(#[case] options: &[&str], #[case] header: &str) {
    let (at, ts) = at_and_ts!();
    let lines: String = (1..=20).map(|i| format!("{i}\n")).collect();
    at.write("old", &lines);
    at.write("new", &lines.replace("\n10\n", "\nX\n"));
    ts.ucmd()
        .args(options)
        .args(&["old", "new"])
        .fails_with_code(1)
        .stdout_contains(header);
}

#[test]
fn function_lines() {
    let (at, ts) = at_and_ts!();
    at.write(
        "old.c",
        "int zero;\nstatic int twice(int n)\n{\n  int r;\n  r = n * 2;\n  return r;\n}\n",
    );
    at.write(
        "new.c",
        "int zero;\nstatic int twice(int n)\n{\n  int r;\n  r = n + n;\n  return r;\n}\n",
    );

    // -p defaults to the context format and shows the enclosing C function.
    ts.ucmd()
        .args(&["-p", "-C1", "old.c", "new.c"])
        .fails_with_code(1)
        .stdout_contains("\n*************** static int twice(int n)\n*** 4,6 ****\n");

    ts.ucmd()
        .args(&["-U0", "-F", "^int", "old.c", "new.c"])
        .fails_with_code(1)
        .stdout_str_check(|s| s.ends_with("@@ -5 +5 @@ int zero;\n-  r = n * 2;\n+  r = n + n;\n"));

    ts.ucmd()
        .args(&["-u", "-F", "\\(", "old.c", "new.c"])
        .fails_with_code(2)
        .stderr_is("diff: '\\(': Unmatched ( or \\(\n");
}

#[rstest]
fn ignore_matching_lines(
    #[values(
        &["-I", "3"][..],
        &["-I3"],
        &["--ignore-matching-lines", "3"],
        &["--ignore-matching-lines=3"]
    )]
    args: &[&str],
) {
    let (at, ts) = at_and_ts!();
    at.write("a", "1a\n2\n3a\n");
    at.write("b", "1b\n2\n3b\n");
    ts.ucmd()
        .args(args)
        .args(&["a", "b"])
        .fails_with_code(1)
        .stdout_is("1c1\n< 1a\n---\n> 1b\n");
}

#[test]
fn ignore_matching_lines_invalid_re() {
    let (at, ts) = at_and_ts!();
    at.write("a", "1a\n2\n3a\n");
    at.write("b", "1b\n2\n3b\n");
    ts.ucmd()
        .args(&["-Ix", "-I\\", "a", "b"])
        .fails_with_code(2)
        .no_stdout()
        .stderr_contains("'\\': Trailing backslash");
}

// GNU diff exits with 0 when every change is ignored, in all formats.
#[rstest]
fn ignore_matching_lines_all_filtered(
    #[values("--normal", "-u", "-c")] format: &str,
    #[values("-a", "-q")] report: &str,
) {
    let (at, ts) = at_and_ts!();
    at.write("a", "1a\n2\n3a\n");
    at.write("b", "1b\n2\n3b\n");
    ts.ucmd()
        .args(&[format, report, "-I", "1", "-I", "3", "a", "b"])
        .succeeds()
        .no_stdout();
}

// -E already makes the tab-expanded line equal, so there is no hunk for
// -I to drop: the exit status must stay 0 instead of guessing from -I
// being set.
#[test]
fn ignore_matching_lines_no_hunks_because_of_ignore_tab_expansion() {
    let (at, ts) = at_and_ts!();
    at.write("a", "x\ty\n");
    at.write("b", "x       y\n");
    ts.ucmd()
        .args(&["-E", "-I", "x", "a", "b"])
        .succeeds()
        .no_stdout();
}

#[test]
fn ignore_matching_lines_pure_add() {
    let (at, ts) = at_and_ts!();
    at.write("a", "1\n2\n");
    at.write("b", "1\n2\n3x\n");
    ts.ucmd()
        .args(&["-I", "3x", "a", "b"])
        .succeeds()
        .no_stdout();
}

#[test]
fn ignore_matching_lines_pure_delete() {
    let (at, ts) = at_and_ts!();
    at.write("a", "1\n3x\n2\n");
    at.write("b", "1\n2\n");
    ts.ucmd()
        .args(&["-I", "3x", "a", "b"])
        .succeeds()
        .no_stdout();
}

// The first change is ignored, the second one is not.
#[test]
fn ignore_matching_lines_brief() {
    let (at, ts) = at_and_ts!();
    at.write("a", "1a\n2\n3a\n");
    at.write("b", "1b\n2\n3b\n");
    ts.ucmd()
        .args(&["-q", "-I", "1", "a", "b"])
        .fails_with_code(1)
        .stdout_is("Files a and b differ\n");
}

#[test]
fn ignore_matching_lines_unsupported_format() {
    let (at, ts) = at_and_ts!();
    at.write("a", "1\n");
    at.write("b", "2\n");
    ts.ucmd()
        .args(&["-y", "-I", "1", "a", "b"])
        .fails_with_code(2)
        .no_stdout()
        .stderr_contains("--ignore-matching-lines");
}

// An ignored change shows up in the unified and context formats when it is
// within the context of another change.
#[rstest]
#[case::unified("-u", "@@ -1,4 +1,4 @@\n-1a\n+1b\n 2\n-3a\n+3b\n 4\n")]
#[case::context(
    "-c",
    "***************\n*** 1,4 ****\n! 1a\n  2\n! 3a\n  4\n--- 1,4 ----\n! 1b\n  2\n! 3b\n  4\n"
)]
fn ignore_matching_lines_keeps_ignored_changes_in_context(
    #[case] format: &str,
    #[case] expected: &str,
) {
    let (at, ts) = at_and_ts!();
    at.write("a", "1a\n2\n3a\n4\n");
    at.write("b", "1b\n2\n3b\n4\n");
    ts.ucmd()
        .args(&[format, "-I", "3", "a", "b"])
        .fails_with_code(1)
        .stdout_str_check(|s| s.ends_with(expected));
}

// An ignored change (x) after another one (k) is left out once the trailing
// context stops short of it, while one before it is shown up to twice the
// context size away. The context of the two hunks may then overlap.
#[rstest]
#[case::before(
    1,
    "x\n2\n3\nk\n5\n",
    "X\n2\n3\nK\n5\n",
    &["@@ -1,5 +1,5 @@"],
    &["*** 1,5 ****", "--- 1,5 ----"]
)]
#[case::too_far_before(
    1,
    "x\n2\n3\n4\nk\n6\n",
    "X\n2\n3\n4\nK\n6\n",
    &["@@ -4,3 +4,3 @@"],
    &["*** 4,6 ****", "--- 4,6 ----"]
)]
#[case::after(
    2,
    "k\n2\nx\n4\n",
    "K\n2\nX\n4\n",
    &["@@ -1,4 +1,4 @@"],
    &["*** 1,4 ****", "--- 1,4 ----"]
)]
#[case::too_far_after(
    1,
    "k\n2\nx\n4\n",
    "K\n2\nX\n4\n",
    &["@@ -1,2 +1,2 @@"],
    &["*** 1,2 ****", "--- 1,2 ----"]
)]
#[case::overlap(
    1,
    "k\n2\nx\n4\nk\n",
    "K\n2\nX\n4\nK\n",
    &["@@ -1,2 +1,2 @@", "@@ -2,4 +2,4 @@"],
    &["*** 1,2 ****", "--- 1,2 ----", "*** 2,5 ****", "--- 2,5 ----"]
)]
#[case::no_context(
    0,
    "x\n2\nk\n",
    "X\n2\nK\n",
    &["@@ -3 +3 @@"],
    &["*** 3 ****", "--- 3 ----"]
)]
#[case::left_out_lines_still_count(
    1,
    "x\n2\n3\n4\nk\n",
    "2\n3\n4\nK\n",
    &["@@ -4,2 +3,2 @@"],
    &["*** 4,5 ****", "--- 3,4 ----"]
)]
#[case::missing_newline(
    1,
    "x\n2\n3\n4\nk",
    "X\n2\n3\n4\nk\n",
    &["@@ -4,2 +4,2 @@"],
    &["*** 4,5 ****", "--- 4,5 ----"]
)]
fn ignore_matching_lines_hunks(
    #[case] context: usize,
    #[case] from: &str,
    #[case] to: &str,
    #[case] unified: &[&str],
    #[case] context_format: &[&str],
) {
    let (at, ts) = at_and_ts!();
    at.write("a", from);
    at.write("b", to);
    for (option, expected) in [("-U", unified), ("-C", context_format)] {
        ts.ucmd()
            .args(&["-I", "[xX]", &format!("{option}{context}"), "a", "b"])
            .fails_with_code(1)
            .stdout_str_check(|s| {
                // skip the two lines with the file names
                let headers: Vec<&str> = s
                    .lines()
                    .skip(2)
                    .filter(|line| {
                        line.starts_with("@@") || line.ends_with(" ****") || line.ends_with(" ----")
                    })
                    .collect();
                headers == expected
            });
    }
}

// A function line is cut at 40 bytes, even inside a multi-byte character.
#[test]
fn function_line_is_cut_at_40_bytes() {
    let (at, ts) = at_and_ts!();
    let function_line = format!("func_{}()", "é".repeat(40));
    at.write("old", &format!("{function_line}\n1\n2\n3\n4\n5\n6\n"));
    at.write("new", &format!("{function_line}\n1\n2\n3\n4\nX\n6\n"));

    let mut expected = b"@@ -3,5 +3,5 @@ ".to_vec();
    expected.extend(&function_line.as_bytes()[..40]);
    expected.push(b'\n');

    let result = ts
        .ucmd()
        .args(&["-u", "-p", "old", "new"])
        .fails_with_code(1);
    let header = result
        .stdout()
        .split_inclusive(|&byte| byte == b'\n')
        .nth(2);
    assert_eq!(header, Some(expected.as_slice()));
}

// Vertical tabs count as white space around a function line, as they do for
// C's isspace().
#[test]
fn function_line_vertical_tabs_are_trimmed() {
    let (at, ts) = at_and_ts!();
    at.write("old", "\x0b\x0c fg() \t\x0c\r\x0b\n1\n2\n3\n4\n5\n6\n");
    at.write("new", "\x0b\x0c fg() \t\x0c\r\x0b\n1\n2\n3\n4\nX\n6\n");

    ts.ucmd()
        .args(&["-u", "-F", "fg", "old", "new"])
        .fails_with_code(1)
        .stdout_contains("\n@@ -3,5 +3,5 @@ fg()\n");
    ts.ucmd()
        .args(&["-c", "-F", "fg", "old", "new"])
        .fails_with_code(1)
        .stdout_contains("\n*************** fg()\n");
}

#[cfg(unix)]
#[test]
fn quoted_file_names() {
    let (at, ts) = at_and_ts!();
    at.write("my notes", "draft\n");
    at.write("final\tv2", "done\n");
    at.write("plain$name", "done\n");

    ts.ucmd()
        .args(&["-u", "my notes", "final\tv2"])
        .fails_with_code(1)
        .stdout_matches(
            &regex::Regex::new("^--- \"my notes\"\t[^\n]*\n\\+\\+\\+ \"final\\\\tv2\"\t").unwrap(),
        );

    // Names without special characters are left alone.
    ts.ucmd()
        .args(&["-c", "my notes", "plain$name"])
        .fails_with_code(1)
        .stdout_contains("\n--- plain$name\t");

    // The diff -r header quotes the options for the shell and the names as
    // in the other headers.
    for (side, content) in [("one", "a\n"), ("two", "b\n")] {
        at.mkdir(side);
        at.write(format!("{side}/my file"), content);
    }
    ts.ucmd()
        .args(&["-r", "-F", "my func", "one", "two"])
        .fails_with_code(1)
        .stdout_is("diff -r -F 'my func' \"one/my file\" \"two/my file\"\n1c1\n< a\n---\n> b\n");
}

#[rstest]
#[case::after_double_dash(&["--", "old", "new", "extra"])]
#[case::without_double_dash(&["old", "new", "extra"])]
fn extra_operand(#[case] args: &[&str]) {
    let (at, ts) = at_and_ts!();
    at.write("old", "a\nb\n");
    at.write("new", "a\nc\n");
    ts.ucmd()
        .args(args)
        .fails_with_code(2)
        .no_stdout()
        .stderr_is("diff: extra operand 'extra'\ndiff: Try 'diff --help' for more information.\n");
}

#[rstest]
#[case::unified("-u", "@@ -1,5 +1,5 @@\n 1\n-2\n+X\n 3\n 4\n 5\n")]
#[case::context(
    "-c",
    "*** 1,5 ****\n  1\n! 2\n  3\n  4\n  5\n--- 1,5 ----\n  1\n! X\n  3\n  4\n  5\n"
)]
// the last line is still shown when it is within the trailing context
#[case::up_to_last_line("-U5", "@@ -1,7 +1,7 @@\n 1\n-2\n+X\n 3\n 4\n 5\n 6\n 7\n")]
#[case::last_line(
    "-U6",
    "@@ -1,8 +1,8 @@\n 1\n-2\n+X\n 3\n 4\n 5\n 6\n 7\n 8\n\\ No newline at end of file\n"
)]
fn trailing_context_without_final_newlines(#[case] format: &str, #[case] hunk: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "1\n2\n3\n4\n5\n6\n7\n8");
    at.write("file2", "1\nX\n3\n4\n5\n6\n7\n8");

    ts.ucmd()
        .args(&[format, "file1", "file2"])
        .fails_with_code(1)
        .stdout_str_check(|s| s.ends_with(hunk));
}

#[rstest]
#[case::normal("--normal", "1d0\n<\n4c3,4\n< b\n---\n> c\n>\n")]
#[case::unified("-u", "@@ -1,4 +1,4 @@\n-\n a\n\n-b\n+c\n+\n")]
#[case::context("-c", "*** 1,4 ****\n-\n  a\n\n! b\n--- 1,4 ----\n  a\n\n! c\n!\n")]
fn suppress_blank_empty(#[case] format: &str, #[case] hunk: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "\na\n\nb\n");
    at.write("file2", "a\n\nc\n\n");

    ts.ucmd()
        .args(&[format, "--suppress-blank-empty", "file1", "file2"])
        .fails_with_code(1)
        .stdout_str_check(|s| s.ends_with(hunk));
}

#[rstest]
#[case::unified(
    &["-u", "--label", "a/x", "--label=b/x"],
    "--- a/x\n+++ b/x\n@@ -1 +1 @@\n-foo\n+bar\n"
)]
#[case::context(
    &["-c", "-L", "old", "-Lnew"],
    "*** old\n--- new\n***************\n*** 1 ****\n! foo\n--- 1 ----\n! bar\n"
)]
#[case::brief(&["-q", "-L", "old", "-L", "new"], "Files old and new differ\n")]
#[case::space(
    &["-u", "-L", "old name", "-L", "new"],
    "--- old name\n+++ new\n@@ -1 +1 @@\n-foo\n+bar\n"
)]
fn labels_replace_file_names(#[case] options: &[&str], #[case] expected: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "bar\n");
    ts.ucmd()
        .args(options)
        .args(&["file1", "file2"])
        .fails_with_code(1)
        .stdout_is(expected);
}

#[test]
fn labels_replace_identical_file_names() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "foo\n");
    ts.ucmd()
        .args(&["-s", "-L", "old", "-L", "new", "file1", "file2"])
        .succeeds()
        .stdout_is("Files old and new are identical\n");
}

#[test]
fn labels_replace_file_names_in_directories() {
    let (at, ts) = at_and_ts!();
    at.mkdir("a");
    at.mkdir("b");
    at.write("a/f", "foo\n");
    at.write("b/f", "bar\n");
    ts.ucmd()
        .args(&["-r", "-u", "-L", "old", "-L", "new", "a", "b"])
        .fails_with_code(1)
        .stdout_is("diff -r -u -L old -L new old new\n--- old\n+++ new\n@@ -1 +1 @@\n-foo\n+bar\n");
}

#[rstest]
#[case::too_many(&["-L", "a", "-L", "b", "-L", "c", "file1", "file2"], "too many file label options")]
#[case::missing_argument(&["file1", "file2", "-L"], "option '-L' requires an argument")]
fn label_errors(#[case] args: &[&str], #[case] error: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "bar\n");
    ts.ucmd()
        .args(args)
        .fails_with_code(2)
        .stderr_contains(error);
}

#[test]
fn ignore_case() {
    let (at, ts) = at_and_ts!();
    at.write("i1", "Funky Stuff\n");
    at.write("i2", "fUNKy stuFf\n");
    for option in ["-i", "--ignore-case"] {
        ts.ucmd()
            .args(&[option, "i1", "i2"])
            .succeeds()
            .stdout_is("");
    }
    // Without -i the files still differ.
    ts.ucmd().args(&["i1", "i2"]).fails_with_code(1);

    // Overriding with --no-ignore-case
    ts.ucmd()
        .args(&["-i", "--no-ignore-case", "i1", "i2"])
        .fails_with_code(1);

    // Formats: unified, context, ed, side-by-side
    ts.ucmd()
        .args(&["-i", "-u", "i1", "i2"])
        .succeeds()
        .stdout_is("");
    ts.ucmd()
        .args(&["-i", "-c", "i1", "i2"])
        .succeeds()
        .stdout_is("");
    ts.ucmd()
        .args(&["-i", "-e", "i1", "i2"])
        .succeeds()
        .stdout_is("");
    ts.ucmd()
        .args(&["-i", "-y", "--width=40", "i1", "i2"])
        .succeeds()
        .stdout_is("Funky Stuff\t   fUNKy stuFf\n");

    // Unicode case folding: in UTF-8 locale, Unicode characters are folded
    let (at, ts) = at_and_ts!();
    at.write("u1", "AĀȀΆΑАӐḀἈＡ𐐀-Δ\n");
    at.write("u2", "aāȁάαаӑḁἀａ𐐨-δ\n");
    ts.ucmd()
        .env("LC_ALL", "en_US.UTF-8")
        .args(&["-i", "u1", "u2"])
        .succeeds()
        .stdout_is("");

    // In POSIX locale (LC_ALL=C), GNU diff only folds ASCII, so Unicode characters differ
    ts.ucmd()
        .env("LC_ALL", "C")
        .args(&["-i", "u1", "u2"])
        .fails_with_code(1);
    ts.ucmd().args(&["u1", "u2"]).fails_with_code(1);
}

#[test]
fn ignore_case_ifdef() {
    let (at, ts) = at_and_ts!();
    // Case-only differences are common lines: the first file's text is printed.
    at.write("d1", "a\nB\n");
    at.write("d2", "A\nb\n");
    ts.ucmd()
        .args(&["-i", "-D", "X", "d1", "d2"])
        .succeeds()
        .stdout_is("a\nB\n");
    ts.ucmd().args(&["-D", "X", "d1", "d2"]).fails_with_code(1);

    // A real change next to case-only differences.
    at.write("e1", "a\nB\nc\n");
    at.write("e2", "A\nb\nx\n");
    ts.ucmd()
        .args(&["-i", "-D", "X", "e1", "e2"])
        .fails_with_code(1)
        .stdout_is("a\nB\n#ifndef X\nc\n#else /* X */\nx\n#endif /* X */\n");
}

#[test]
fn ignore_case_context_lines() {
    let (at, ts) = at_and_ts!();
    at.write("c1", "COMMON LINE\ndiff1\n");
    at.write("c2", "common line\ndiff2\n");

    // Unified diff: common line differing only in case is emitted as context from from-file
    ts.ucmd()
        .args(&["-i", "-u", "c1", "c2"])
        .fails_with_code(1)
        .stdout_contains(" COMMON LINE\n-diff1\n+diff2\n");

    // Context diff: from-file hunk shows COMMON LINE, to-file hunk shows common line
    ts.ucmd()
        .args(&["-i", "-c", "c1", "c2"])
        .fails_with_code(1)
        .stdout_contains("  COMMON LINE\n! diff1\n--- 1,2 ----\n  common line\n! diff2\n");
}

#[rstest]
#[case::trailing(&["-Z"], 1)]
#[case::trailing_long(&["--ignore-trailing-space"], 1)]
#[case::change(&["-b"], 0)]
#[case::change_long(&["--ignore-space-change"], 0)]
#[case::all(&["-w"], 0)]
#[case::all_long(&["--ignore-all-space"], 0)]
#[case::change_and_trailing(&["-Z", "-b"], 0)]
fn ignore_white_space(#[case] options: &[&str], #[case] code: i32) {
    let (at, ts) = at_and_ts!();
    at.write("a", "int main()\n{\n  return 0; \n}\n");
    at.write("b", "int  main()\n{\n\treturn 0;\n}\n");
    let result = ts.ucmd().args(options).args(&["a", "b"]).run();
    result.code_is(code);
    if code == 0 {
        result.no_stdout();
    } else {
        result.stdout_is(
            "1c1\n< int main()\n---\n> int  main()\n3c3\n<   return 0; \n---\n> \treturn 0;\n",
        );
    }
}

// Each level ignores more: -Z only white space at the end of a line, -b also
// a change in its amount, -w all of it. \r, \v and \f are white space too.
#[rstest]
#[case::trailing("a\n", "a \t\r\x0b\x0c\n", &[true, true, true])]
#[case::amount("a b\n", "a \t b\n", &[false, true, true])]
#[case::leading(" a\n", "a\n", &[false, false, true])]
#[case::added("a b\n", "ab\n", &[false, false, true])]
#[case::backspace("a b\n", "a\x08b\n", &[false, false, false])]
fn ignore_white_space_levels(#[case] from: &str, #[case] to: &str, #[case] same: &[bool; 3]) {
    let (at, ts) = at_and_ts!();
    at.write("f", from);
    at.write("t", to);
    for (option, same) in ["-Z", "-b", "-w"].into_iter().zip(same) {
        ts.ucmd()
            .args(&[option, "f", "t"])
            .run()
            .code_is(if *same { 0 } else { 1 });
    }
}

#[test]
fn ignore_white_space_with_ignore_case() {
    let (at, ts) = at_and_ts!();
    at.write("f", "A B\n");
    at.write("t", "a  b\n");
    ts.ucmd()
        .args(&["-i", "-b", "f", "t"])
        .succeeds()
        .no_stdout();
    ts.ucmd().args(&["-b", "f", "t"]).fails_with_code(1);
}

// The newline at the end of a file is white space, so a last line without
// one matches the same line with one.
#[rstest]
fn ignore_white_space_missing_newline(
    #[values("-Z", "-b", "-w")] option: &str,
    #[values(&[][..], &["-u"], &["-c"], &["-q"], &["-D", "X"], &["-y"])] format: &[&str],
) {
    let (at, ts) = at_and_ts!();
    at.write("f", "a");
    at.write("t", "a\n");
    let result = ts
        .ucmd()
        .arg(option)
        .args(format)
        .args(&["f", "t"])
        .succeeds();
    // -y compares the lines with their newline, and prints them as common
    match format.first() {
        Some(&"-D") => result.stdout_is("a\n"),
        Some(&"-y") => result.stdout_is("a\t\t\t\t\t\t\t\ta\n"),
        _ => result.no_stdout(),
    };
}

// The common last line is shown with a missing newline marker on the side
// that lacks the newline.
#[rstest]
#[case::unified_from(&["-u"], "1\na", "2\na\n", "--- f\n+++ t\n@@ -1,2 +1,2 @@\n-1\n+2\n a\n\\ No newline at end of file\n")]
#[case::unified_to(&["-u"], "1\na\n", "2\na", "--- f\n+++ t\n@@ -1,2 +1,2 @@\n-1\n+2\n a\n")]
#[case::unified_more_lines(&["-u"], "a", "a\n\n", "--- f\n+++ t\n@@ -1 +1,2 @@\n a\n\\ No newline at end of file\n+\n")]
#[case::context_from(&["-c"], "1\na", "2\na\n", "*** f\n--- t\n***************\n*** 1,2 ****\n! 1\n  a\n\\ No newline at end of file\n--- 1,2 ----\n! 2\n  a\n")]
#[case::context_to(&["-c"], "1\na\n", "2\na", "*** f\n--- t\n***************\n*** 1,2 ****\n! 1\n  a\n--- 1,2 ----\n! 2\n  a\n\\ No newline at end of file\n")]
#[case::normal(&[], "1\na", "2\na\n", "1c1\n< 1\n---\n> 2\n")]
#[case::context_queued(&["-C1"], "x\n1\na", "y\n1\na\n\n", "*** f\n--- t\n***************\n*** 1,3 ****\n! x\n  1\n  a\n\\ No newline at end of file\n--- 1,4 ----\n! y\n  1\n  a\n+ \n")]
fn ignore_white_space_missing_newline_context(
    #[case] format: &[&str],
    #[case] from: &str,
    #[case] to: &str,
    #[case] expected: &str,
) {
    let (at, ts) = at_and_ts!();
    at.write("f", from);
    at.write("t", to);
    ts.ucmd()
        .arg("-b")
        .args(format)
        .args(&["--label", "f", "--label", "t", "f", "t"])
        .fails_with_code(1)
        .stdout_is(expected);
}

#[test]
fn width_option_forms() {
    let (at, ts) = at_and_ts!();
    at.write("w1", "x\n");
    at.write("w2", "y\n");
    for args in [
        &["-W", "20"][..],
        &["-W20"],
        &["--width", "20"],
        &["--width=20"],
    ] {
        ts.ucmd()
            .arg("-y")
            .args(args)
            .args(&["w1", "w2"])
            .fails_with_code(1)
            .stderr_is("")
            // Note: GNU diff side-by-side format prints changed lines side-by-side
            // (e.g. "x     |\ty\n", see #396), while uutils side_diff currently emits
            // diffs with '<' and '>'. We pin current behavior here.
            .stdout_is("x     <\n      >\ty\n");
    }
    ts.ucmd()
        .args(&["--tabsize", "4", "w1", "w2"])
        .fails_with_code(1);
}

#[rstest]
#[case::width_missing(&["file1", "file2", "-W"], "option '-W' requires an argument")]
#[case::width_long_missing(&["file1", "file2", "--width"], "option '--width' requires an argument")]
#[case::tabsize_missing(&["file1", "file2", "--tabsize"], "option '--tabsize' requires an argument")]
#[case::width_invalid_zero(&["-y", "-W", "0", "file1", "file2"], "invalid width «0»")]
#[case::width_invalid_text(&["-y", "--width", "abc", "file1", "file2"], "invalid width «abc»")]
#[case::tabsize_invalid_zero(&["--tabsize", "0", "file1", "file2"], "invalid tabsize «0»")]
#[case::tabsize_invalid_text(&["--tabsize", "foo", "file1", "file2"], "invalid tabsize «foo»")]
fn width_and_tabsize_errors(#[case] args: &[&str], #[case] error: &str) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "foo\n");
    at.write("file2", "bar\n");
    ts.ucmd()
        .args(args)
        .fails_with_code(2)
        .stderr_contains(error);
}

#[test]
fn ignore_tab_expansion() {
    let (at, ts) = at_and_ts!();
    at.write("a", "a\tb\n");
    at.write("b", "a       b\n");

    // Without -E, they differ
    ts.ucmd().args(&["a", "b"]).fails_with_code(1);

    // With -E / --ignore-tab-expansion, treated as equal
    for option in ["-E", "--ignore-tab-expansion"] {
        ts.ucmd().args(&[option, "a", "b"]).succeeds().no_stdout();
        ts.ucmd()
            .args(&["-s", option, "a", "b"])
            .succeeds()
            .stdout_is("Files a and b are identical\n");
    }

    // Supported in multiple output formats
    for format in ["-u", "-c", "-e"] {
        ts.ucmd()
            .args(&["-E", format, "a", "b"])
            .succeeds()
            .no_stdout();
    }

    // Side-by-side format prints common lines with space gutter and exits 0
    ts.ucmd()
        .args(&["-E", "-y", "a", "b"])
        .succeeds()
        .stdout_contains("a\tb");
}

#[test]
fn strip_trailing_cr() {
    let (at, ts) = at_and_ts!();
    at.write("a", "x\r\ny\r\nz\r\n");
    at.write("b", "x\ny\nz\n");
    at.write("c", "x\r\nY\r\nz\r\n");

    ts.ucmd()
        .args(&["--strip-trailing-cr", "a", "b"])
        .succeeds()
        .no_stdout();
    ts.ucmd()
        .args(&["-q", "--strip-trailing-cr", "a", "b"])
        .succeeds()
        .no_stdout();
    ts.ucmd().args(&["a", "b"]).fails_with_code(1);

    // The carriage returns are not printed either.
    ts.ucmd()
        .args(&["--strip-trailing-cr", "c", "b"])
        .fails_with_code(1)
        .stdout_is("2c2\n< Y\n---\n> y\n");
    ts.ucmd()
        .args(&["--strip-trailing-cr", "-u", "-L", "c", "-L", "b", "c", "b"])
        .fails_with_code(1)
        .stdout_is("--- c\n+++ b\n@@ -1,3 +1,3 @@\n x\n-Y\n+y\n z\n");

    // Only a carriage return right before a newline is removed.
    at.write("d", "x\r\r\ny\r");
    at.write("e", "x\r\ny\r");
    ts.ucmd()
        .args(&["--strip-trailing-cr", "d", "e"])
        .fails_with_code(1)
        .stdout_is("1c1\n< x\r\n---\n> x\n");
}

#[test]
fn ignore_tab_expansion_custom_tabsize() {
    let (at, ts) = at_and_ts!();
    at.write("a", "a\tb\n");
    at.write("b_tab4", "a   b\n");
    at.write("b_tab8", "a       b\n");

    // With default tabsize 8, matches b_tab8
    ts.ucmd()
        .args(&["-E", "a", "b_tab8"])
        .succeeds()
        .no_stdout();

    // With --tabsize=4, matches b_tab4
    ts.ucmd()
        .args(&["-E", "--tabsize=4", "a", "b_tab4"])
        .succeeds()
        .no_stdout();

    ts.ucmd()
        .args(&["-E", "--tabsize=4", "a", "b_tab8"])
        .fails_with_code(1);
}

#[test]
fn ignore_tab_expansion_control_and_wide_chars() {
    let (at, ts) = at_and_ts!();
    at.write("old", "ab\rc\t1\n\x08x\t1\n中\t2\n");
    at.write("new", "ab\rc       1\nx       1\n中      2\n");

    ts.ucmd().args(&["-E", "old", "new"]).succeeds().no_stdout();
}

#[test]
fn ignore_tab_expansion_with_differing_files() {
    let (at, ts) = at_and_ts!();
    // In tabsize 8, 'header\t1' has 6 chars ('header') + 2 spaces to column 8.
    // So 'header\t1' expands to 'header  1'.
    at.write("d1", "header\t1\nold line\nfooter\t2\n");
    at.write("d2", "header  1\nnew line\nfooter  2\n");

    // Without -E, all 3 lines differ
    ts.ucmd()
        .args(&["-u", "d1", "d2"])
        .fails_with_code(1)
        .stdout_contains("-header\t1")
        .stdout_contains("+header  1")
        .stdout_contains("-old line")
        .stdout_contains("+new line")
        .stdout_contains("-footer\t2")
        .stdout_contains("+footer  2");

    // With -E, header and footer match as unchanged context lines
    ts.ucmd()
        .args(&["-E", "-u", "d1", "d2"])
        .fails_with_code(1)
        .stdout_contains(" header\t1\n-old line\n+new line\n footer\t2\n");
}

#[rstest]
#[case::separate(&["-D", "FOO"])]
#[case::joined(&["-DFOO"])]
#[case::long(&["--ifdef=FOO"])]
fn ifdef_diff_basic(#[case] flag: &[&str]) {
    let (at, ts) = at_and_ts!();
    at.write("file1", "a\nb\nc\n");
    at.write("file2", "a\nx\nc\n");
    ts.ucmd()
        .args(flag)
        .args(&["file1", "file2"])
        .fails_with_code(1)
        .stdout_is("a\n#ifndef FOO\nb\n#else /* FOO */\nx\n#endif /* FOO */\nc\n");
}

#[test]
fn ifdef_diff_identical() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "a\nb\nc\n");
    at.write("file2", "a\nb\nc\n");
    ts.ucmd()
        .args(&["-D", "FOO", "file1", "file2"])
        .succeeds()
        .stdout_is("a\nb\nc\n");
}

#[test]
fn ifdef_diff_identical_report() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "a\nb\nc\n");
    at.write("file2", "a\nb\nc\n");
    ts.ucmd()
        .args(&["-DFOO", "-s", "file1", "file2"])
        .succeeds()
        .stdout_is("a\nb\nc\nFiles file1 and file2 are identical\n");
}

#[test]
fn ifdef_diff_brief() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "a\nb\n");
    at.write("file2", "a\nx\n");
    ts.ucmd()
        .args(&["--ifdef=FOO", "-q", "file1", "file2"])
        .fails_with_code(1)
        .stdout_is("Files file1 and file2 differ\n");
}

#[test]
fn ifdef_diff_conflict_error() {
    let (at, ts) = at_and_ts!();
    at.write("file1", "a\n");
    at.write("file2", "b\n");
    ts.ucmd()
        .args(&["-D", "FOO", "-u", "file1", "file2"])
        .fails_with_code(2)
        .stderr_is("diff: conflicting output style options\ndiff: Try 'diff --help' for more information.\n");
}

// GNU diff refuses to write #ifdef output for two directories: there is no
// single merged file to write.
#[rstest]
#[case::separate(&["-D", "FOO"])]
#[case::joined(&["-DFOO"])]
#[case::long(&["--ifdef=FOO"])]
#[case::recursive(&["-r", "-DFOO"])]
#[case::brief(&["-q", "-DFOO"])]
fn ifdef_diff_directories_error(#[case] flags: &[&str]) {
    let (at, ts) = at_and_ts!();
    at.mkdir("left");
    at.mkdir("right");
    at.write("left/file", "a\n");
    at.write("right/file", "b\n");
    ts.ucmd()
        .args(flags)
        .args(&["left", "right"])
        .fails_with_code(2)
        .no_stdout()
        .stderr_contains("-D option not supported with directories");
}

#[test]
fn ifdef_diff_missing_newline() {
    let (at, ts) = at_and_ts!();
    // Identical files without trailing newline: GNU diff outputs with newline.
    at.write("f_nonl1", "a\nb");
    at.write("f_nonl2", "a\nb");
    ts.ucmd()
        .args(&["-DFOO", "f_nonl1", "f_nonl2"])
        .succeeds()
        .stdout_is("a\nb\n");

    // One side missing trailing newline, one side with newline.
    at.write("f_nl", "a\nb\n");
    ts.ucmd()
        .args(&["-DFOO", "f_nonl1", "f_nl"])
        .fails_with_code(1)
        .stdout_is("a\n#ifndef FOO\nb\n#else /* FOO */\nb\n#endif /* FOO */\n");

    // Both sides missing trailing newline, diff at EOF.
    at.write("f_nonl3", "a\nc");
    ts.ucmd()
        .args(&["-DFOO", "f_nonl1", "f_nonl3"])
        .fails_with_code(1)
        .stdout_is("a\n#ifndef FOO\nb\n#else /* FOO */\nc\n#endif /* FOO */\n");
}

#[cfg(unix)]
#[test]
fn ifdef_diff_non_utf8_macro() {
    use std::os::unix::ffi::OsStringExt;
    let (at, ts) = at_and_ts!();
    at.write("file1", "a\nb\n");
    at.write("file2", "a\nx\n");
    let macro_arg = std::ffi::OsString::from_vec(b"-DFOO\xffBAR".to_vec());
    let res = ts
        .ucmd()
        .arg(macro_arg)
        .args(&["file1", "file2"])
        .fails_with_code(1);
    assert_eq!(
        res.stdout(),
        b"a\n#ifndef FOO\xffBAR\nb\n#else /* FOO\xffBAR */\nx\n#endif /* FOO\xffBAR */\n"
    );
}

#[test]
fn ignore_case_with_ignore_tab_expansion() {
    let (at, ts) = at_and_ts!();
    at.write("a", "Hello\tWorld\n");
    at.write("b", "hello   world\n");
    ts.ucmd().args(&["-i", "a", "b"]).fails_with_code(1);
    ts.ucmd().args(&["-E", "a", "b"]).fails_with_code(1);
    ts.ucmd()
        .args(&["-i", "-E", "a", "b"])
        .succeeds()
        .no_stdout();
    ts.ucmd()
        .args(&["-i", "-E", "-u", "a", "b"])
        .succeeds()
        .no_stdout();
}

#[test]
fn unified_missing_newline_deletions_first() {
    let (at, ts) = at_and_ts!();
    at.write("n1", "1\n");
    at.write("n2", "0\n1");
    ts.ucmd()
        .args(&["-u", "n1", "n2"])
        .fails_with_code(1)
        .stdout_str_check(|s| {
            s.ends_with("@@ -1 +1,2 @@\n-1\n+0\n+1\n\\ No newline at end of file\n")
        });

    at.write("n3", "1");
    at.write("n4", "0\n1\n");
    ts.ucmd()
        .args(&["-u", "n3", "n4"])
        .fails_with_code(1)
        .stdout_str_check(|s| {
            s.ends_with("@@ -1 +1,2 @@\n-1\n\\ No newline at end of file\n+0\n+1\n")
        });
}
