// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

use core::cmp::{max, min};
use diff::Result;
use std::{io::Write, vec};
use unicode_width::UnicodeWidthChar;

use crate::params::Params;
use crate::utils::comparison_lines_inclusive;

const GUTTER_WIDTH_MIN: usize = 3;

struct CharIter<'a> {
    current: &'a [u8],
}

struct Config {
    sdiff_half_width: usize,
    sdiff_column_two_offset: usize,
    tab_size: usize,
    expanded: bool,
    separator_pos: usize,
}

impl<'a> From<&'a [u8]> for CharIter<'a> {
    fn from(value: &'a [u8]) -> Self {
        CharIter { current: value }
    }
}

impl<'a> Iterator for CharIter<'a> {
    // (bytes for the next char, visible width). The width is None when the
    // bytes are not a character.
    type Item = (&'a [u8], Option<usize>);

    fn next(&mut self) -> Option<Self::Item> {
        let max = self.current.len().min(4);

        // We reached the end.
        if max == 0 {
            return None;
        }

        // Try to find the next utf-8 character, if present in the next 4 bytes.
        let mut index = 1;
        let mut view = &self.current[..index];
        let mut char = str::from_utf8(view);
        while char.is_err() {
            index += 1;
            if index > max {
                break;
            }
            view = &self.current[..index];
            char = str::from_utf8(view)
        }

        match char {
            Ok(c) => {
                self.current = self
                    .current
                    .get(view.len()..)
                    .unwrap_or(&self.current[0..0]);
                // A control character has no width, it does not move the column.
                let width = c.chars().next().and_then(UnicodeWidthChar::width);
                Some((view, Some(width.unwrap_or(0))))
            }
            Err(_) => {
                // We did not find an utf-8 char within the next 4 bytes, return the single byte.
                self.current = &self.current[1..];
                Some((&view[..1], None))
            }
        }
    }
}

impl Config {
    pub fn new(full_width: usize, tab_size: usize, expanded: bool) -> Self {
        // diff uses this calculation to calculate the size of a half line
        // based on the options passed (like -w, -t, etc.). It's actually
        // pretty useless, because we (actually) don't have any size modifiers
        // that can change this, however I just want to leave the calculate
        // here, since it's not very clear and may cause some confusion

        let w = full_width as isize;
        let t = tab_size as isize;
        let t_plus_g = t + GUTTER_WIDTH_MIN as isize;
        let unaligned_off = (w >> 1) + (t_plus_g >> 1) + (w & t_plus_g & 1);
        let off = unaligned_off - unaligned_off % t;
        let hw = max(0, min(off - GUTTER_WIDTH_MIN as isize, w - off)) as usize;
        let c2o = if hw != 0 { off as usize } else { w as usize };

        Self {
            expanded,
            sdiff_column_two_offset: c2o,
            tab_size,
            sdiff_half_width: hw,
            separator_pos: ((hw + c2o - 1) >> 1),
        }
    }
}

fn format_tabs_and_spaces<T: Write>(
    from: usize,
    to: usize,
    config: &Config,
    buf: &mut T,
) -> std::io::Result<()> {
    let expanded = config.expanded;
    let tab_size = config.tab_size;
    let mut current = from;

    if current > to {
        return Ok(());
    }

    if expanded {
        while current < to {
            buf.write_all(b" ")?;
            current += 1;
        }
        return Ok(());
    }

    while current + (tab_size - current % tab_size) <= to {
        let next_tab = current + (tab_size - current % tab_size);
        buf.write_all(b"\t")?;
        current = next_tab;
    }

    while current < to {
        buf.write_all(b" ")?;
        current += 1;
    }

    Ok(())
}

// Print the text of one half of a row, cut at out_bound columns, and return
// the column where the output stopped. indent is the column the half starts
// at, a carriage return goes back to it.
fn print_half_line<T: Write>(
    line: &[u8],
    indent: usize,
    out_bound: usize,
    config: &Config,
    buf: &mut T,
) -> std::io::Result<usize> {
    let expanded = config.expanded;
    let tab_size = config.tab_size;

    // in_position is the column the text has reached, out_position the one
    // the output has. They part once something is cut.
    let mut in_position: usize = 0;
    let mut out_position: usize = 0;

    for (char, width) in CharIter::from(line) {
        match char {
            b"\t" => {
                let spaces = tab_size - in_position % tab_size;

                if in_position == out_position {
                    let tabstop = out_position.saturating_add(spaces);

                    if expanded {
                        while out_position < min(tabstop, out_bound) {
                            buf.write_all(b" ")?;
                            out_position += 1;
                        }
                    } else if tabstop < out_bound {
                        out_position = tabstop;
                        buf.write_all(b"\t")?;
                    }
                }

                in_position = in_position.saturating_add(spaces);
            }
            b"\n" => {
                break;
            }
            b"\r" => {
                buf.write_all(b"\r")?;
                format_tabs_and_spaces(0, indent, config, buf)?;
                in_position = 0;
                out_position = 0;
            }
            b"\x08" => {
                if in_position != 0 {
                    in_position -= 1;

                    if in_position < out_bound {
                        if out_position <= in_position {
                            // make up for a tab that was cut
                            while out_position < in_position {
                                buf.write_all(b" ")?;
                                out_position += 1;
                            }
                        } else {
                            out_position = in_position;
                            buf.write_all(char)?;
                        }
                    }
                }
            }
            b"\0" | b"\x0C" | b"\x0B" => {
                if in_position < out_bound {
                    buf.write_all(char)?;
                }
            }
            _ => match width {
                Some(width) => {
                    in_position = in_position.saturating_add(width);

                    if in_position <= out_bound {
                        out_position = in_position;
                        buf.write_all(char)?;
                    }
                }
                None => {
                    if in_position < out_bound {
                        buf.write_all(char)?;
                    }
                }
            },
        }
    }

    Ok(out_position)
}

fn push_output<T: Write>(
    left_ln: &[u8],
    right_ln: &[u8],
    symbol: u8,
    output: &mut T,
    config: &Config,
) -> std::io::Result<()> {
    if left_ln.is_empty() && right_ln.is_empty() {
        writeln!(output)?;
        return Ok(());
    }

    let half_width = config.sdiff_half_width;
    let column_two_offset = config.sdiff_column_two_offset;
    let separator_pos = config.separator_pos;
    let put_new_line = true; // should be false when | is allowed

    // this involves a lot of the '|' mark, however, as it is not active,
    // it is better to deactivate it as it introduces visual bug if
    // the line is empty.
    // if !left_ln.is_empty() {
    //     put_new_line = put_new_line || (left_ln.last() == Some(&b'\n'));
    // }
    // if !right_ln.is_empty() {
    //     put_new_line = put_new_line || (right_ln.last() == Some(&b'\n'));
    // }

    // Every padding starts at the column the output is at, so a short or a
    // blank left line never leaves the right one out of place.
    let mut column = 0;

    if !left_ln.is_empty() {
        column = print_half_line(left_ln, 0, half_width, config, output)?;
    }

    if symbol != b' ' {
        // The marker sits at the middle of the gutter.
        format_tabs_and_spaces(column, separator_pos, config, output)?;
        output.write_all(&[symbol])?;
        column = separator_pos + 1;
    }

    // A blank right line is not padded, the row ends where it is.
    if !right_ln.is_empty() && right_ln[0] != b'\n' {
        format_tabs_and_spaces(column, column_two_offset, config, output)?;
        print_half_line(right_ln, column_two_offset, half_width, config, output)?;
    }

    if put_new_line {
        writeln!(output)?;
    }

    Ok(())
}

pub fn diff<T: Write>(
    from_file: &[u8],
    to_file: &[u8],
    output: &mut T,
    params: &Params,
) -> Vec<u8> {
    //      ^ The left file  ^ The right file

    let mut left_lines = comparison_lines_inclusive(from_file, params);
    let mut right_lines = comparison_lines_inclusive(to_file, params);
    let config = Config::new(params.width, params.tabsize, params.expand_tabs);

    if left_lines.last().is_some_and(|l| l.raw.is_empty()) {
        left_lines.pop();
    }

    if right_lines.last().is_some_and(|l| l.raw.is_empty()) {
        right_lines.pop();
    }

    /*
    DISCLAIMER:
    Currently the diff engine does not produce results like the diff engine used in GNU diff,
    so some results may be inaccurate. For example, the line difference marker "|", according
    to the GNU documentation, appears when the same lines (only the actual line, although the
    relative line may change the result, so occasionally '|' markers appear with the same lines)
    are different but exist in both files. In the current solution the same result cannot be
    obtained because the diff engine does not return Both if both exist but are different,
    but instead returns a Left and a Right for each one, implying that two lines were added
    and deleted. Furthermore, the GNU diff program apparently stores some internal state
    (this internal state is just a note about how the diff engine works) about the lines.
    For example, an added or removed line directly counts in the line query of the original
    lines to be printed in the output. Because of this imbalance caused by additions and
    deletions, the characters ( and ) are introduced. They basically represent lines without
    context, which have lost their pair in the other file due to additions or deletions. Anyway,
    my goal with this disclaimer is to warn that for some reason, whether it's the diff engine's
    inability to determine and predict/precalculate the result of GNU's sdiff, with this software it's
    not possible to reproduce results that are 100% faithful to GNU's, however, the basic premise
    e of side diff of showing added and removed lines and creating edit scripts is totally possible.
    More studies are needed to cover GNU diff side by side with 100% accuracy, which is one of
    the goals of this project : )
    */
    for result in diff::slice(&left_lines, &right_lines) {
        match result {
            Result::Left(left_ln) => push_output(left_ln.raw, b"", b'<', output, &config).unwrap(),
            Result::Right(right_ln) => {
                push_output(b"", right_ln.raw, b'>', output, &config).unwrap()
            }
            Result::Both(left_ln, right_ln) => {
                push_output(left_ln.raw, right_ln.raw, b' ', output, &config).unwrap()
            }
        }
    }

    vec![]
}

#[cfg(test)]
mod tests {
    const DEF_TAB_SIZE: usize = 4;

    use super::*;
    use rstest::rstest;

    mod format_tabs_and_spaces {
        use super::*;

        #[rstest]
        #[case::expanded_false(0, 5, false, b"\t ")]
        #[case::expanded_true(0, 5, true, b"     ")]
        #[case::from_greater_than_to(6, 5, false, b"")]
        #[case::from_non_zero_position(2, 7, false, b"\t   ")]
        #[case::multiple_full_tabs_needed(0, 12, false, b"\t\t\t")]
        #[case::uneven_tab_boundary_with_spaces(3, 10, false, b"\t\t  ")]
        #[case::expanded_true_with_offset(3, 9, true, b"      ")]
        #[case::exact_tab_boundary_from_midpoint(4, 8, false, b"\t")]
        #[case::mixed_tabs_and_spaces_edge_case(5, 9, false, b"\t ")]
        #[case::minimal_gap_with_tab(7, 8, false, b"\t")]
        #[case::expanded_false_with_tab_at_end(6, 8, false, b"\t")]
        fn format(
            #[case] from: usize,
            #[case] to: usize,
            #[case] expanded: bool,
            #[case] expected: &[u8],
        ) {
            let config = Config {
                sdiff_half_width: 60,
                tab_size: DEF_TAB_SIZE,
                expanded,
                sdiff_column_two_offset: 0,
                separator_pos: 0,
            };
            let mut buf = vec![];
            format_tabs_and_spaces(from, to, &config, &mut buf).unwrap();
            assert_eq!(buf, expected);
        }
    }

    mod print_half_line {
        use super::*;

        #[rstest]
        #[case::text_that_fits(b"abc", 0, 10, false, b"abc", 3)]
        #[case::empty_line(b"", 0, 10, false, b"", 0)]
        #[case::stops_at_the_newline(b"abc\ndef", 0, 10, false, b"abc", 3)]
        #[case::cut_at_the_bound(b"abcdef", 0, 4, false, b"abcd", 4)]
        #[case::zero_bound(b"abc", 0, 0, false, b"", 0)]
        #[case::tab_inside_the_bound(b"a\tb", 0, 16, false, b"a\tb", 9)]
        // The text after a cut tab is past the bound, even without the tab.
        #[case::tab_reaching_the_bound(b"a\tb", 0, 8, false, b"a", 1)]
        #[case::leading_tab_reaching_the_bound(b"\tab", 0, 8, false, b"", 0)]
        #[case::only_the_first_cut_tab_counts(b"a\t\t\tb", 0, 12, false, b"a\t", 8)]
        #[case::expanded_tab(b"a\tb", 0, 16, true, b"a       b", 9)]
        #[case::expanded_tab_stops_at_the_bound(b"a\tb", 0, 5, true, b"a    ", 5)]
        #[case::wide_characters("日本語".as_bytes(), 0, 5, false, "日本".as_bytes(), 4)]
        #[case::zero_width_character_at_the_bound(
            "abc\u{301}d".as_bytes(),
            0,
            3,
            false,
            "abc\u{301}".as_bytes(),
            3
        )]
        // Bytes that are not a character take no column.
        #[case::invalid_byte_inside_the_bound(b"caf\xE9!", 0, 4, false, b"caf\xE9!", 4)]
        #[case::invalid_byte_at_the_bound(b"cafe\xE9", 0, 4, false, b"cafe", 4)]
        #[case::control_characters(b"a\0\x0C\x0B\x07b", 0, 2, false, b"a\0\x0C\x0B\x07b", 2)]
        #[case::carriage_return_left(b"ab\rcd", 0, 10, false, b"ab\rcd", 2)]
        #[case::carriage_return_right(b"ab\rcd", 16, 10, false, b"ab\r\t\tcd", 2)]
        #[case::carriage_return_right_expanded(b"ab\rcd", 3, 10, true, b"ab\r   cd", 2)]
        #[case::carriage_return_starts_the_bound_over(b"abcdef\rghi", 0, 4, false, b"abcd\rghi", 3)]
        #[case::backspace(b"ab\x08c", 0, 10, false, b"ab\x08c", 2)]
        #[case::backspace_at_start(b"\x08a", 0, 10, false, b"a", 1)]
        #[case::backspace_after_a_cut_tab(b"a\t\x08b", 0, 8, false, b"a      b", 8)]
        fn output(
            #[case] line: &[u8],
            #[case] indent: usize,
            #[case] out_bound: usize,
            #[case] expanded: bool,
            #[case] expected: &[u8],
            #[case] expected_column: usize,
        ) {
            let config = Config {
                sdiff_half_width: out_bound,
                sdiff_column_two_offset: indent,
                tab_size: 8,
                expanded,
                separator_pos: 0,
            };
            let mut buf = vec![];
            let column = print_half_line(line, indent, out_bound, &config, &mut buf).unwrap();
            assert_eq!(buf, expected);
            assert_eq!(column, expected_column);
        }
    }

    mod push_output {
        // almost all behavior of the push_output was tested with tests on print_half_line

        use super::*;

        impl Default for Config {
            fn default() -> Self {
                Config::new(130, 8, false)
            }
        }

        #[rstest]
        #[case::left_empty_right_not_added("", "bar", b'>', false, "\t\t\t\t\t\t\t      >\tbar\n")]
        #[case::right_empty_left_not_del("bar", "", b'>', false, "bar\t\t\t\t\t\t\t      >\n")]
        #[case::both_empty("", "", b' ', false, "\n")]
        #[case::output_cut_with_maximization(
            &"a".repeat(62),
            &"a".repeat(62),
            b' ',
            false,
            &format!("{0}\t{0}\n", "a".repeat(61))
        )]
        #[case::both_lines_non_empty_with_space_symbol_max_tabs(
            "left",
            "right",
            b' ',
            false,
            "left\t\t\t\t\t\t\t\tright\n"
        )]
        // impossible case, just to use different symbol
        #[case::non_space_symbol_with_padding(
            "data",
            "",
            b'<',
            false,
            "data\t\t\t\t\t\t\t      <\n"
        )]
        #[case::lines_exceeding_half_width(
            &"a".repeat(100),
            &"b".repeat(100),
            b' ',
            false,
            &format!("{}\t{}\n", "a".repeat(61), "b".repeat(61))
        )]
        #[case::tabs_in_lines_expanded(
            "\tleft",
            "\tright",
            b' ',
            true,
            &format!("{:<61}   {}\n", "        left", "        right")
        )]
        #[case::unicode_characters("áéíóú", "😀😃😄", b' ', false, "áéíóú\t\t\t\t\t\t\t\t😀😃😄\n")]
        fn output(
            #[case] left_ln: &str,
            #[case] right_ln: &str,
            #[case] symbol: u8,
            #[case] expanded: bool,
            #[case] expected: &str,
        ) {
            let config = Config {
                expanded,
                ..Config::default()
            };
            let mut buf = vec![];
            push_output(
                left_ln.as_bytes(),
                right_ln.as_bytes(),
                symbol,
                &mut buf,
                &config,
            )
            .unwrap();
            assert_eq!(buf, expected.as_bytes());
        }
    }

    mod diff {
        /*
        Probably this hole section should be refactored when complete sdiff
        arrives. I would say that these tests are more to document the
        behavior of the engine than to actually test whether it is right,
        because it is right, but right up to its limitations.
        */

        use super::*;

        fn generate_params() -> Params {
            Params {
                tabsize: 8,
                expand_tabs: false,
                width: 130,
                ..Default::default()
            }
        }

        fn contains_string(vec: &[u8], s: &str) -> usize {
            let pattern = s.as_bytes();
            vec.windows(pattern.len()).filter(|s| s == &pattern).count()
        }

        fn calc_lines(input: &[u8]) -> usize {
            input.iter().filter(|&&c| c == b'\n').count()
        }

        #[rstest]
        #[case::equal_lines("equal", "equal", 1, 0, 0, &[("equal", 2)])]
        #[case::different_lines("eq", "ne", 2, 1, 1, &[("eq", 1), ("ne", 1)])]
        #[case::added_line("", "new line", 1, 0, 1, &[("new line", 1)])]
        #[case::removed_line("old line", "", 1, 1, 0, &[("old line", 1)])]
        #[case::multiple_changes("line1\nline2\nline3", "line1\nmodified\nline4", 5, 2, 2, &[])]
        #[case::unicode_and_special_chars(
            "á\t€",
            "€\t😊",
            2,
            1,
            1,
            &[("á", 1), ("€", 2), ("😊", 1)]
        )]
        #[case::mixed_whitespace("  \tspaces", "\t\t tabs", 2, 1, 1, &[("spaces", 1), ("tabs", 1)])]
        #[case::partially_matching_lines("match\nchange", "match\nupdated", 3, 1, 1, &[("match", 2)])]
        #[case::interleaved_add_remove(
            "A\nB\nC\nD",
            "B\nX\nD\nY",
            7,
            3,
            3,
            &[("A", 1), ("X", 1), ("Y", 1)]
        )]
        #[case::swapped_lines("1\n2\n3\n4", "4\n3\n2\n1", 7, 3, 3, &[])]
        #[case::gap_between_changes(
            "Start\nKeep1\nRemove\nKeep2\nEnd",
            "Start\nNew1\nKeep1\nKeep2\nNew2\nEnd",
            7,
            1,
            2,
            &[("Remove", 1), ("New1", 1), ("New2", 1)]
        )]
        #[case::mixed_operations_complex(
            "Same\nOld1\nSameMid\nOld2\nSameEnd",
            "Same\nNew1\nSameMid\nNew2\nNew3\nSameEnd",
            8,
            2,
            3,
            &[]
        )]
        #[case::insert_remove_middle(
            "Header\nContent1\nFooter",
            "Header\nContent2\nFooter",
            4,
            1,
            1,
            &[("Content1", 1), ("Content2", 1)]
        )]
        #[case::multiple_adjacent_changes("A\nB\nC\nD\nE", "A\nX\nY\nD\nZ", 8, 3, 3, &[])]
        fn output(
            #[case] from_file: &str,
            #[case] to_file: &str,
            #[case] lines: usize,
            #[case] removed: usize,
            #[case] added: usize,
            #[case] words: &[(&str, usize)],
        ) {
            let params = generate_params();
            let mut output = vec![];
            diff(
                from_file.as_bytes(),
                to_file.as_bytes(),
                &mut output,
                &params,
            );

            assert_eq!(calc_lines(&output), lines);
            assert_eq!(contains_string(&output, "<"), removed);
            assert_eq!(contains_string(&output, ">"), added);
            for (word, count) in words {
                assert_eq!(contains_string(&output, word), *count, "{word:?}");
            }
        }

        #[rstest]
        #[case::common_lines(
            "a\nb\nc\n",
            "a\nB\nc\n",
            40,
            false,
            "a\t\t\ta\nb\t\t   <\n\t\t   >\tB\nc\t\t\tc\n"
        )]
        #[case::common_lines_expanded(
            "a\nb\nc\n",
            "a\nB\nc\n",
            40,
            true,
            &format!("{0:24}a\n{1:19}<\n{2:19}>    B\n{3:24}c\n", "a", "b", "", "c")
        )]
        #[case::common_blank_line(
            "a\n\nc\n",
            "a\n\nc\n",
            130,
            false,
            "a\t\t\t\t\t\t\t\ta\n\nc\t\t\t\t\t\t\t\tc\n"
        )]
        #[case::common_blank_line_expanded(
            "a\n\nc\n",
            "a\n\nc\n",
            40,
            true,
            &format!("{0:24}a\n\n{1:24}c\n", "a", "c")
        )]
        #[case::tab_reaching_the_end_of_the_right_half(
            "  \tspaces\n",
            "\t\t tabs\n",
            40,
            false,
            "  \tspaces\t   <\n\t\t   >\t\t\n"
        )]
        fn rows(
            #[case] from_file: &str,
            #[case] to_file: &str,
            #[case] width: usize,
            #[case] expand_tabs: bool,
            #[case] expected: &str,
        ) {
            let params = Params {
                width,
                expand_tabs,
                ..generate_params()
            };
            let mut output = vec![];
            diff(
                from_file.as_bytes(),
                to_file.as_bytes(),
                &mut output,
                &params,
            );
            assert_eq!(String::from_utf8(output).unwrap(), expected);
        }

        // Regression for #269: the `-y` marker must sit at the gutter middle at any width.
        #[test]
        fn test_gutter_marker_column_wide_gutter() {
            let params = Params {
                tabsize: 8,
                expand_tabs: true,
                width: 40,
                ..Default::default()
            };
            let mut output = vec![];
            diff(b"aa\n", b"", &mut output, &params);
            let text = String::from_utf8(output).unwrap();
            let line = text.lines().next().unwrap();
            assert_eq!(
                line.find('<'),
                Some(19),
                "gutter marker '<' should be at column 19 for --width=40, got: {line:?}"
            );
        }

        #[test]
        fn test_empty_files() {
            let params = generate_params();
            let mut output = vec![];
            diff(b"", b"", &mut output, &params);
            assert_eq!(output, vec![]);
        }
    }

    mod config {
        use super::*;

        #[rstest]
        #[case::full_width_80_tab_4(80, 4, false, 37, 40, 38)]
        // (16 + 24 - 1) / 2 = 19.5
        #[case::full_width_40_tab_8(40, 8, true, 16, 24, 19)]
        #[case::full_width_30_tab_2(30, 2, false, 13, 16, 14)]
        #[case::small_width_10_tab_4(10, 4, false, 2, 8, 4)]
        #[case::minimal_width_3_tab_4(3, 4, false, 0, 3, 1)]
        #[case::odd_width_7_tab_3(7, 3, false, 1, 6, 3)]
        // `tab_size + GUTTER_WIDTH_MIN` must not overflow `isize`.
        #[case::max_tab_size(130, crate::params::MAX_TABSIZE, false, 0, 130, 64)]
        #[case::tab_size_larger_than_width(5, 10, false, 0, 5, 2)]
        fn new(
            #[case] full_width: usize,
            #[case] tab_size: usize,
            #[case] expanded: bool,
            #[case] half_width: usize,
            #[case] column_two_offset: usize,
            #[case] separator_pos: usize,
        ) {
            let config = Config::new(full_width, tab_size, expanded);
            assert_eq!(config.sdiff_half_width, half_width);
            assert_eq!(config.sdiff_column_two_offset, column_two_offset);
            assert_eq!(config.separator_pos, separator_pos);
        }
    }
}
