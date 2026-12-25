// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

//! Hunk boundary alignment
//!
//! Adjusts a minimal edit script directly on its [`Hunk`] intervals to prefer
//! merging neighboring hunks over splitting across matched lines, coalescing
//! backward before forward when either direction merges, and shifting unmerged pure insertions
//! or deletions toward the end of the file

use std::ops::Range;

use crate::ses::edit::{EditScript, Hunk};

#[derive(Clone, Copy)]
enum Axis {
    Old,
    New,
}

impl Axis {
    /// Returns `(active_range, other_range)` for `hunk` viewed along this axis.
    #[inline]
    fn split(self, hunk: &Hunk) -> (Range<usize>, Range<usize>) {
        match self {
            Self::Old => (hunk.old_range(), hunk.new_range()),
            Self::New => (hunk.new_range(), hunk.old_range()),
        }
    }

    /// Reconstructs a `Hunk` from `(active_range, other_range)` along this axis.
    #[inline]
    fn join(self, active: Range<usize>, other: Range<usize>) -> Hunk {
        match self {
            Self::Old => Hunk::new(active, other),
            Self::New => Hunk::new(other, active),
        }
    }
}

/// Aligns hunk boundaries on `old` and `new` without altering edit distance.
///
/// Runs one pass along deletions (`old`) followed by one pass along insertions
/// (`new`), preserving hunk disjointness and equal matched gap lengths.
pub(crate) fn align_hunks<T, F>(old: &[T], new: &[T], hunks: &[Hunk], mut equals: F) -> EditScript
where
    F: FnMut(&T, &T) -> bool,
{
    if hunks.is_empty() {
        return EditScript::new(Vec::new());
    }

    let aligned = align_axis(old, hunks.to_vec(), Axis::Old, &mut equals);
    let aligned = align_axis(new, aligned, Axis::New, &mut equals);
    EditScript::new(aligned)
}

/// Slides `active_start..active_end` backward down to `limit` while elements match.
#[inline]
fn slide_backward<T, F>(
    seq: &[T],
    mut start: usize,
    mut end: usize,
    limit: usize,
    equals: &mut F,
) -> (usize, usize)
where
    F: FnMut(&T, &T) -> bool,
{
    while start > limit && equals(&seq[start - 1], &seq[end - 1]) {
        start -= 1;
        end -= 1;
    }
    (start, end)
}

/// Slides `active_start..active_end` forward up to `limit` while elements match.
#[inline]
fn slide_forward<T, F>(
    seq: &[T],
    mut start: usize,
    mut end: usize,
    limit: usize,
    equals: &mut F,
) -> (usize, usize)
where
    F: FnMut(&T, &T) -> bool,
{
    while end < limit && equals(&seq[start], &seq[end]) {
        start += 1;
        end += 1;
    }
    (start, end)
}

/// Attempts to coalesce `cur`'s active-axis range into an earlier hunk in `left`.
///
/// On a merge, the expanded target hunk (along with any shifted intermediate
/// hunks and replacement remainder) is pushed back onto `right` so chained
/// backward merges continue naturally. Returns `Err(cur)` when no merge occurs.
fn try_coalesce_backward<T, F>(
    seq: &[T],
    left: &mut Vec<Hunk>,
    right: &mut Vec<Hunk>,
    cur: Hunk,
    axis: Axis,
    equals: &mut F,
) -> Result<(), Hunk>
where
    F: FnMut(&T, &T) -> bool,
{
    let Some(prev) = left.last() else {
        return Err(cur);
    };

    let (cur_active, cur_other) = axis.split(&cur);
    let is_pure = cur_other.is_empty();

    // If `cur` is pure on `axis` or `prev` already has active-axis elements,
    // merge directly into `prev`. Otherwise (`cur` is a replacement hunk
    // preceded by pure-`other` hunks), skip past those pure-`other` hunks to
    // coalesce with the nearest earlier active-axis hunk.
    let target_idx = if is_pure || !axis.split(prev).0.is_empty() {
        left.len() - 1
    } else if let Some(idx) = left.iter().rposition(|h| !axis.split(h).0.is_empty()) {
        idx
    } else {
        return Err(cur);
    };

    let (target_active, target_other) = axis.split(&left[target_idx]);
    let (bwd_start, bwd_end) = slide_backward(
        seq,
        cur_active.start,
        cur_active.end,
        target_active.end,
        equals,
    );
    if bwd_start != target_active.end {
        return Err(cur);
    }

    if !is_pure {
        right.push(axis.join(cur_active.end..cur_active.end, cur_other));
    }

    let shift_len = cur_active.len();
    while left.len() - 1 > target_idx {
        let mid = left.pop().expect("intermediate hunk exists");
        let (mid_active, mid_other) = axis.split(&mid);
        right.push(axis.join(
            (mid_active.start + shift_len)..(mid_active.end + shift_len),
            mid_other,
        ));
    }

    left.pop();
    right.push(axis.join(target_active.start..bwd_end, target_other));
    Ok(())
}

/// Runs one alignment pass along `axis` using a two-stack zipper (`left` in
/// ascending order, `right` in descending order) so merges avoid `Vec::remove`
/// element shifting
fn align_axis<T, F>(seq: &[T], mut right: Vec<Hunk>, axis: Axis, equals: &mut F) -> Vec<Hunk>
where
    F: FnMut(&T, &T) -> bool,
{
    let mut left = Vec::with_capacity(right.len());
    right.reverse();

    while let Some(cur) = right.pop() {
        let (cur_active, cur_other) = axis.split(&cur);
        if cur_active.is_empty() {
            left.push(cur);
            continue;
        }

        let cur = match try_coalesce_backward(seq, &mut left, &mut right, cur, axis, equals) {
            Ok(()) => continue,
            Err(cur) => cur,
        };

        let is_pure = cur_other.is_empty();
        let limit_fwd = right
            .last()
            .map_or(seq.len(), |next| axis.split(next).0.start);
        let (fwd_start, fwd_end) =
            slide_forward(seq, cur_active.start, cur_active.end, limit_fwd, equals);

        if fwd_end == limit_fwd {
            if let Some(next) = right.last_mut() {
                let (next_active, next_other) = axis.split(next);
                *next = axis.join(fwd_start..next_active.end, next_other);
                if !is_pure {
                    left.push(axis.join(cur_active.start..cur_active.start, cur_other));
                }
                continue;
            }
        }

        if is_pure && fwd_start != cur_active.start {
            let shifted_other = cur_other.start + (fwd_start - cur_active.start);
            left.push(axis.join(fwd_start..fwd_end, shifted_other..shifted_other));
        } else {
            left.push(cur);
        }
    }

    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ses::algorithm::myers::myers;
    use crate::ses::optimize::trim::trim_slices;

    fn run_trimmed_diff(old: &[char], new: &[char]) -> Vec<Hunk> {
        let trimmed = trim_slices(old, new, |x, y| x == y);
        let script = myers(trimmed.slice_a.len(), trimmed.slice_b.len(), |i, j| {
            trimmed.slice_a[i] == trimmed.slice_b[j]
        });
        let aligned = align_hunks(trimmed.slice_a, trimmed.slice_b, script.hunks(), |x, y| {
            x == y
        });
        aligned
            .into_hunks()
            .into_iter()
            .map(|h| {
                let o = h.old_range();
                let n = h.new_range();
                Hunk::new(
                    o.start + trimmed.prefix_len..o.end + trimmed.prefix_len,
                    n.start + trimmed.prefix_len..n.end + trimmed.prefix_len,
                )
            })
            .collect()
    }

    fn assert_valid_hunks(old: &[char], new: &[char], hunks: &[Hunk]) {
        let mut prev_old = 0;
        let mut prev_new = 0;
        for (idx, hunk) in hunks.iter().enumerate() {
            let o = hunk.old_range();
            let n = hunk.new_range();
            assert!(o.start >= prev_old && n.start >= prev_new);
            assert!(o.start <= o.end && o.end <= old.len());
            assert!(n.start <= n.end && n.end <= new.len());
            assert!(!o.is_empty() || !n.is_empty());

            let gap_old = o.start - prev_old;
            let gap_new = n.start - prev_new;
            assert_eq!(gap_old, gap_new);
            if idx > 0 {
                assert!(gap_old > 0, "adjacent hunks must be coalesced at {idx}");
            }
            assert_eq!(old[prev_old..o.start], new[prev_new..n.start]);
            prev_old = o.end;
            prev_new = n.end;
        }
        assert_eq!(old.len() - prev_old, new.len() - prev_new);
        assert_eq!(old[prev_old..], new[prev_new..]);
    }

    #[test]
    fn test_align_empty_inputs() {
        let empty: [char; 0] = [];
        let res = align_hunks(&empty, &empty, &[], |x, y| x == y);
        assert!(res.hunks().is_empty());

        let old = ['a', 'b'];
        let new = ['a', 'b'];
        let res = align_hunks(&old, &new, &[], |x, y| x == y);
        assert!(res.hunks().is_empty());
    }

    #[test]
    fn test_align_gnu_diff_d_compatibility_cases() {
        type Case = (
            &'static str,
            &'static str,
            &'static [(Range<usize>, Range<usize>)],
        );
        let cases: &[Case] = &[
            // Pure insertion shifted toward EOF and merged.
            ("aba", "baab", &[(0..1, 0..0), (3..3, 2..4)]),
            // Replacement coalescing across gap.
            ("aab", "baaa", &[(0..0, 0..2), (2..3, 4..4)]),
            ("aabb", "ba", &[(0..3, 0..0), (4..4, 1..2)]),
            ("aaba", "bbab", &[(0..2, 0..1), (4..4, 3..4)]),
            // Pure hunk EOF shift without merging.
            ("aa", "bab", &[(0..0, 0..1), (1..2, 2..3)]),
            // Non-splitting of isolated replacement hunk.
            ("AAAZ", "YAZ", &[(0..2, 0..1)]),
            // Backward merge across intervening zero-width hunk on active axis.
            (
                "aabab",
                "baaaa",
                &[(0..0, 0..2), (2..3, 4..4), (4..5, 5..5)],
            ),
            ("acab", "baaa", &[(0..0, 0..2), (1..2, 3..3), (3..4, 4..4)]),
            // Chained backward merges.
            ("bbabaab", "aaba", &[(0..4, 0..0), (7..7, 3..4)]),
            (
                "babccabbc",
                "acaccacaba",
                &[(0..1, 0..0), (2..3, 1..3), (6..8, 6..6), (9..9, 7..10)],
            ),
            // Forward push onto pure-other hunk without backward reversal.
            (
                "aaaab",
                "babba",
                &[(0..0, 0..1), (1..4, 2..2), (5..5, 3..5)],
            ),
            // Backward merge preferred over forward merge when both reach a neighbor.
            (
                "bbab",
                "abbbbaaa",
                &[(0..0, 0..2), (2..3, 4..4), (4..4, 5..8)],
            ),
            (
                "baaaa",
                "ababbb",
                &[(0..3, 0..0), (4..4, 1..2), (5..5, 3..6)],
            ),
        ];

        for &(a_str, b_str, expected) in cases {
            let old: Vec<char> = a_str.chars().collect();
            let new: Vec<char> = b_str.chars().collect();
            let hunks = run_trimmed_diff(&old, &new);
            assert_valid_hunks(&old, &new, &hunks);
            let actual: Vec<(Range<usize>, Range<usize>)> = hunks
                .iter()
                .map(|h| (h.old_range(), h.new_range()))
                .collect();
            assert_eq!(actual, expected, "mismatch for {a_str} -> {b_str}");
        }
    }
}
