// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

use std::io::Write;

use crate::params::Params;
use crate::utils::{compare_lines, comparison_lines, do_write_line, is_ignored_change};

/// Returns the RCS-format output: `dLINE COUNT` deletes COUNT lines from LINE
/// on, and `aLINE COUNT` adds the COUNT lines that follow after LINE. All line
/// numbers are those of the first file.
#[must_use]
pub fn diff(expected: &[u8], actual: &[u8], params: &Params) -> Vec<u8> {
    // See https://www.gnu.org/software/diffutils/manual/html_node/RCS.html
    // for details on the syntax of the RCS format.
    let split_lines = |content| {
        let mut lines = comparison_lines(content, params);
        let missing_nl = lines.pop_if(|line| line.raw.is_empty()).is_none();
        (lines, missing_nl)
    };
    let (expected_lines, expected_missing_nl) = split_lines(expected);
    let (actual_lines, actual_missing_nl) = split_lines(actual);
    let edits = compare_lines(
        &expected_lines,
        &actual_lines,
        expected_missing_nl,
        actual_missing_nl,
    );

    let mut output = Vec::new();
    // the number of lines of the first file before the current change
    let mut lines_before = 0;
    let is_common = |edit: &diff::Result<_>| matches!(edit, diff::Result::Both(..));
    for chunk in edits.chunk_by(|a, b| is_common(a) == is_common(b)) {
        if is_common(&chunk[0]) {
            lines_before += chunk.len();
            continue;
        }
        let added: Vec<_> = chunk
            .iter()
            .filter_map(|edit| match edit {
                diff::Result::Right(line) => Some(*line),
                _ => None,
            })
            .collect();
        let deleted_count = chunk.len() - added.len();
        let first_deleted = lines_before + 1;
        lines_before += deleted_count;
        if is_ignored_change(chunk, &params.ignore_matching_lines) {
            continue;
        }
        if params.brief {
            return b"\0".to_vec();
        }
        if deleted_count != 0 {
            writeln!(&mut output, "d{first_deleted} {deleted_count}").unwrap();
        }
        if !added.is_empty() {
            writeln!(&mut output, "a{lines_before} {}", added.len()).unwrap();
        }
        for line in added {
            do_write_line(&mut output, line, params.expand_tabs, params.tabsize, b"").unwrap();
            // The format has no marker for a missing newline: the last line is
            // written without one too.
            let is_last = actual_lines
                .last()
                .is_some_and(|last| std::ptr::eq(line, last));
            if !(is_last && actual_missing_nl) {
                output.push(b'\n');
            }
        }
    }
    output
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    /// Applies an RCS-format script to `from`.
    fn apply(from: &[u8], script: &[u8]) -> Vec<u8> {
        let from: Vec<&[u8]> = from.split_inclusive(|&b| b == b'\n').collect();
        let mut script = script.split_inclusive(|&b| b == b'\n');
        let mut result = Vec::new();
        let mut copied = 0;
        while let Some(command) = script.next() {
            let (kind, numbers) = std::str::from_utf8(command).unwrap().split_at(1);
            let (line, count) = numbers.trim_end().split_once(' ').unwrap();
            let line: usize = line.parse().unwrap();
            let count: usize = count.parse().unwrap();
            if kind == "d" {
                result.extend(&from[copied..line - 1]);
                copied = line - 1 + count;
            } else {
                assert_eq!(kind, "a");
                if line > copied {
                    result.extend(&from[copied..line]);
                    copied = line;
                }
                result.extend(script.by_ref().take(count));
            }
        }
        result.extend(&from[copied..]);
        result.concat()
    }

    #[rstest]
    #[case::changed_line(b"a\n", b"b\n", b"d1 1\na1 1\nb\n")]
    #[case::added(b"a\nd\n", b"a\nb\nc\nd\n", b"a1 2\nb\nc\n")]
    #[case::deleted(b"a\nb\nc\nd\n", b"a\nd\n", b"d2 2\n")]
    // The line numbers of later changes are not shifted by earlier ones.
    #[case::several(b"a\nb\nc\nd\n", b"a\nX\nY\nd\ne\n", b"d2 2\na3 2\nX\nY\na4 1\ne\n")]
    #[case::from_empty(b"", b"a\nb\n", b"a0 2\na\nb\n")]
    #[case::to_empty(b"a\nb\n", b"", b"d1 2\n")]
    #[case::empty_line_added(b"", b"\n", b"a0 1\n\n")]
    // Unlike in an ed script, a line holding just "." is not special.
    #[case::lone_dot(b"a\n", b".\n", b"d1 1\na1 1\n.\n")]
    #[case::missing_nl_both(b"foo", b"bar", b"d1 1\na1 1\nbar")]
    #[case::missing_nl_to(b"a\n", b"a", b"d1 1\na1 1\na")]
    #[case::missing_nl_from(b"a", b"a\n", b"d1 1\na1 1\na\n")]
    #[case::missing_nl_same(b"a\nb", b"a\nb", b"")]
    fn test_basic(#[case] from: &[u8], #[case] to: &[u8], #[case] expected: &[u8]) {
        assert_eq!(diff(from, to, &Params::default()), expected);
        assert_eq!(apply(from, expected), to);
    }

    // Every pair of files of up to four lines out of two, with and without a
    // final newline.
    #[test]
    fn test_permutations() {
        let mut files = vec![Vec::new()];
        for length in 1..=4 {
            for bits in 0..1 << length {
                let lines: Vec<&str> = (0..length)
                    .map(|i| if bits >> i & 1 == 0 { "a" } else { "b" })
                    .collect();
                let text = lines.join("\n").into_bytes();
                files.push([&text[..], b"\n"].concat());
                files.push(text);
            }
        }
        for from in &files {
            for to in &files {
                let script = diff(from, to, &Params::default());
                assert_eq!(&apply(from, &script), to, "{from:?} {script:?}");
                assert_eq!(script.is_empty(), from == to);
            }
        }
    }
}
