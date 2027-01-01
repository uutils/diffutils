// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

// spell-checker:ignore Myers

//! Line-level comparison that stays usable on large inputs.
//!
//! `diff::slice` fills a table with one cell for every pair of lines, which is
//! fine for small files but asks for terabytes of memory for two files with a
//! few million lines each. [`diff_slices`] keeps using it while that table is
//! small, so the output for ordinary inputs does not change, and switches to a
//! linear-space algorithm (Myers' middle snake) for the rest. Like GNU diff,
//! that algorithm stops looking for a shortest edit script when it gets too
//! expensive, and settles for a correct but possibly longer one.

use std::collections::HashMap;

/// Largest number of table cells for which `diff::slice` is still used.
const DIRECT_LIMIT: usize = 1 << 24;

/// Number of edits after which the search for a shortest edit script gives up
/// and takes the best partial result. It grows with the square root of the
/// input size and never falls below 4096, as in GNU diff.
fn default_cost_limit(total_len: usize) -> usize {
    let mut limit = 1usize;
    let mut rest = total_len;
    while rest > 0 {
        rest >>= 2;
        limit <<= 1;
    }
    limit.max(4096)
}

/// Lengths of the start and of the end that both inputs share.
fn shared_ends<T: PartialEq>(left: &[T], right: &[T]) -> (usize, usize) {
    let leading = left.iter().zip(right).take_while(|(l, r)| l == r).count();
    let trailing = left[leading..]
        .iter()
        .rev()
        .zip(right[leading..].iter().rev())
        .take_while(|(l, r)| l == r)
        .count();
    (leading, trailing)
}

/// Compares two sequences of lines and returns the same kind of result as
/// `diff::slice`: every line of `left` and `right`, tagged as removed, added
/// or common, in order.
///
/// `key` gives the bytes that decide whether two lines are equal. It must agree
/// with `PartialEq`.
pub fn diff_slices<'a, T, K>(left: &'a [T], right: &'a [T], key: K) -> Vec<diff::Result<&'a T>>
where
    T: PartialEq,
    K: Fn(&T) -> &[u8],
{
    // `diff::slice` skips the lines both inputs share at the start and at the
    // end, and fills its table only for what is left. Do the same here, so that
    // similar files need a small table however long they are.
    let (leading, trailing) = shared_ends(left, right);
    let middle_left = &left[leading..left.len() - trailing];
    let middle_right = &right[leading..right.len() - trailing];

    let middle = if (middle_left.len() + 1).saturating_mul(middle_right.len() + 1) <= DIRECT_LIMIT {
        diff::slice(middle_left, middle_right)
    } else {
        diff_linear_space(middle_left, middle_right, key, None)
    };

    let mut out = Vec::with_capacity(left.len().max(right.len()));
    out.extend(
        left[..leading]
            .iter()
            .zip(&right[..leading])
            .map(|(l, r)| diff::Result::Both(l, r)),
    );
    out.extend(middle);
    out.extend(
        left[left.len() - trailing..]
            .iter()
            .zip(&right[right.len() - trailing..])
            .map(|(l, r)| diff::Result::Both(l, r)),
    );
    out
}

/// The linear-space path of [`diff_slices`], without the size check.
/// `cost_limit` replaces the default limit on the search effort.
fn diff_linear_space<'a, T, K>(
    left: &'a [T],
    right: &'a [T],
    key: K,
    cost_limit: Option<usize>,
) -> Vec<diff::Result<&'a T>>
where
    K: Fn(&T) -> &[u8],
{
    let pairs = common_pairs(left, right, &key, cost_limit);
    let mut out = Vec::with_capacity(left.len() + right.len() - pairs.len());
    let (mut i, mut j) = (0, 0);
    // The last step has no common pair: it flushes what follows the final one.
    for (pi, pj) in pairs
        .iter()
        .copied()
        .chain(std::iter::once((left.len(), right.len())))
    {
        // Removed lines come before added lines, as in `diff::slice`.
        out.extend(left[i..pi].iter().map(diff::Result::Left));
        out.extend(right[j..pj].iter().map(diff::Result::Right));
        if pi < left.len() {
            out.push(diff::Result::Both(&left[pi], &right[pj]));
        }
        i = pi + 1;
        j = pj + 1;
    }
    out
}

/// Gives each distinct line an id, so that lines compare as integers.
fn classify<'a, T, K>(lines: &'a [T], key: &K, ids: &mut HashMap<&'a [u8], u32>) -> Vec<u32>
where
    K: Fn(&T) -> &[u8],
{
    lines
        .iter()
        .map(|line| {
            let next = ids.len() as u32;
            *ids.entry(key(line)).or_insert(next)
        })
        .collect()
}

/// Returns the index pairs `(i, j)` of a common subsequence of `left` and
/// `right`, in increasing order. It is a longest one unless the search hits
/// the cost limit.
fn common_pairs<T, K>(
    left: &[T],
    right: &[T],
    key: &K,
    cost_limit: Option<usize>,
) -> Vec<(usize, usize)>
where
    K: Fn(&T) -> &[u8],
{
    let mut ids = HashMap::new();
    let a = classify(left, key, &mut ids);
    let b = classify(right, key, &mut ids);

    // `diff_slices` has already removed the lines both inputs share at the
    // start and at the end, and `Myers::conquer` removes any that appear once
    // lines without a partner are gone.
    //
    // A line that the other file does not have cannot be common. Leaving these
    // lines out shrinks the problem a lot when the files differ much.
    let mut in_a = vec![false; ids.len()];
    let mut in_b = vec![false; ids.len()];
    for &id in &a {
        in_a[id as usize] = true;
    }
    for &id in &b {
        in_b[id as usize] = true;
    }
    let keep_a: Vec<usize> = (0..a.len()).filter(|&i| in_b[a[i] as usize]).collect();
    let keep_b: Vec<usize> = (0..b.len()).filter(|&j| in_a[b[j] as usize]).collect();
    let reduced_a: Vec<u32> = keep_a.iter().map(|&i| a[i]).collect();
    let reduced_b: Vec<u32> = keep_b.iter().map(|&j| b[j]).collect();

    let mut myers = Myers::new(&reduced_a, &reduced_b, cost_limit);
    myers.conquer(0, reduced_a.len(), 0, reduced_b.len());
    myers
        .out
        .into_iter()
        .map(|(i, j)| (keep_a[i], keep_b[j]))
        .collect()
}

/// Longest common subsequence in linear space, by splitting the problem at the
/// middle of a shortest edit script (Myers, "An O(ND) Difference Algorithm and
/// Its Variations", 1986).
///
/// When a search needs more than `cost_limit` edits, it splits at the point
/// that the furthest reaching path has got to instead. The result is still a
/// common subsequence, but it may be shorter than the longest one.
struct Myers<'s> {
    a: &'s [u32],
    b: &'s [u32],
    cost_limit: usize,
    forward: Vec<isize>,
    backward: Vec<isize>,
    out: Vec<(usize, usize)>,
}

impl<'s> Myers<'s> {
    fn new(a: &'s [u32], b: &'s [u32], cost_limit: Option<usize>) -> Self {
        Self {
            a,
            b,
            cost_limit: cost_limit.unwrap_or_else(|| default_cost_limit(a.len() + b.len())),
            forward: Vec::new(),
            backward: Vec::new(),
            out: Vec::new(),
        }
    }

    /// Adds the common pairs of `a[a_lo..a_hi]` and `b[b_lo..b_hi]` to `out`.
    fn conquer(&mut self, mut a_lo: usize, a_hi: usize, mut b_lo: usize, b_hi: usize) {
        while a_lo < a_hi && b_lo < b_hi && self.a[a_lo] == self.b[b_lo] {
            self.out.push((a_lo, b_lo));
            a_lo += 1;
            b_lo += 1;
        }
        let (mut a_end, mut b_end) = (a_hi, b_hi);
        while a_lo < a_end && b_lo < b_end && self.a[a_end - 1] == self.b[b_end - 1] {
            a_end -= 1;
            b_end -= 1;
        }
        if a_lo < a_end && b_lo < b_end {
            let (x, y) = self.split(a_lo, a_end, b_lo, b_end);
            self.conquer(a_lo, x, b_lo, y);
            self.conquer(x, a_end, y, b_end);
        }
        for offset in 0..(a_hi - a_end) {
            self.out.push((a_end + offset, b_end + offset));
        }
    }

    /// Finds a point `(x, y)` on a shortest edit script of
    /// `a[a_lo..a_hi]` and `b[b_lo..b_hi]` that lies strictly inside both
    /// ranges, so that both halves are smaller than the whole.
    fn split(&mut self, a_lo: usize, a_hi: usize, b_lo: usize, b_hi: usize) -> (usize, usize) {
        let a = &self.a[a_lo..a_hi];
        let b = &self.b[b_lo..b_hi];
        let n = a.len() as isize;
        let m = b.len() as isize;
        let delta = n - m;
        let odd = delta & 1 != 0;
        let max_d = (n + m + 1) / 2 + 1;
        let offset = max_d + 1;
        let size = (2 * max_d + 3) as usize;
        self.forward.clear();
        self.forward.resize(size, 0);
        self.backward.clear();
        self.backward.resize(size, 0);
        let (forward, backward) = (&mut self.forward, &mut self.backward);

        for d in 0..max_d {
            if d as usize > self.cost_limit {
                if let Some((x, y)) = furthest_point(forward, backward, offset, d, n, m) {
                    return (a_lo + x as usize, b_lo + y as usize);
                }
            }
            // Furthest reaching paths from the start, on diagonals -d..=d.
            let mut k = -d;
            while k <= d {
                let idx = (k + offset) as usize;
                let mut x = if k == -d || (k != d && forward[idx - 1] < forward[idx + 1]) {
                    forward[idx + 1]
                } else {
                    forward[idx - 1] + 1
                };
                let mut y = x - k;
                let (start_x, start_y) = (x, y);
                while x < n && y < m && a[x as usize] == b[y as usize] {
                    x += 1;
                    y += 1;
                }
                forward[idx] = x;
                if odd {
                    let reverse_k = delta - k;
                    if (-(d - 1)..=(d - 1)).contains(&reverse_k)
                        && x + backward[(reverse_k + offset) as usize] >= n
                        && start_x <= n
                        && start_y <= m
                    {
                        return (a_lo + start_x as usize, b_lo + start_y as usize);
                    }
                }
                k += 2;
            }
            // Furthest reaching paths from the end, on diagonals -d..=d.
            let mut k = -d;
            while k <= d {
                let idx = (k + offset) as usize;
                let mut x = if k == -d || (k != d && backward[idx - 1] < backward[idx + 1]) {
                    backward[idx + 1]
                } else {
                    backward[idx - 1] + 1
                };
                let mut y = x - k;
                while x < n && y < m && a[(n - x - 1) as usize] == b[(m - y - 1) as usize] {
                    x += 1;
                    y += 1;
                }
                backward[idx] = x;
                if !odd {
                    let forward_k = delta - k;
                    if (-d..=d).contains(&forward_k)
                        && x + forward[(forward_k + offset) as usize] >= n
                        && x <= n
                        && y <= m
                    {
                        return (a_lo + (n - x) as usize, b_lo + (m - y) as usize);
                    }
                }
                k += 2;
            }
        }
        // A shortest edit script always has a middle, so the loop returns.
        unreachable!("no middle snake found");
    }
}

/// Used when the search is too expensive: the point inside an `n` by `m`
/// grid that the paths found so far, from either corner, have got furthest to.
/// `forward` and `backward` hold the paths of `d - 1` edits.
///
/// Returns `None` if that point is a corner, because splitting there would not
/// make the problem smaller.
fn furthest_point(
    forward: &[isize],
    backward: &[isize],
    offset: isize,
    d: isize,
    n: isize,
    m: isize,
) -> Option<(isize, isize)> {
    // (progress, x, y), with x and y measured from the start.
    let mut best_forward: Option<(isize, isize, isize)> = None;
    let mut best_backward: Option<(isize, isize, isize)> = None;
    for k in (-(d - 1)..=(d - 1)).step_by(2) {
        let idx = (k + offset) as usize;
        let (x, y) = (forward[idx], forward[idx] - k);
        if (0..=n).contains(&x)
            && (0..=m).contains(&y)
            && (x, y) != (n, m)
            && best_forward.is_none_or(|(progress, ..)| x + y > progress)
        {
            best_forward = Some((x + y, x, y));
        }
        let (x, y) = (backward[idx], backward[idx] - k);
        if (0..=n).contains(&x)
            && (0..=m).contains(&y)
            && (x, y) != (n, m)
            && best_backward.is_none_or(|(progress, ..)| x + y > progress)
        {
            best_backward = Some((x + y, n - x, m - y));
        }
    }
    match (best_forward, best_backward) {
        (Some((f, fx, fy)), Some((b, ..))) if f >= b => Some((fx, fy)),
        (_, Some((_, bx, by))) => Some((bx, by)),
        (Some((_, fx, fy)), None) => Some((fx, fy)),
        (None, None) => None,
    }
    .filter(|&point| point != (0, 0) && point != (n, m))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key<'a>(line: &'a &[u8]) -> &'a [u8] {
        line
    }

    /// Length of a longest common subsequence, by dynamic programming.
    fn lcs_len(a: &[u8], b: &[u8]) -> usize {
        let mut table = vec![vec![0usize; b.len() + 1]; a.len() + 1];
        for i in (0..a.len()).rev() {
            for j in (0..b.len()).rev() {
                table[i][j] = if a[i] == b[j] {
                    table[i + 1][j + 1] + 1
                } else {
                    table[i + 1][j].max(table[i][j + 1])
                };
            }
        }
        table[0][0]
    }

    /// Checks that the result rebuilds both inputs. Returns the number of
    /// common lines.
    fn check_valid(a: &[u8], b: &[u8], cost_limit: Option<usize>) -> usize {
        let left: Vec<&[u8]> = a.iter().map(std::slice::from_ref).collect();
        let right: Vec<&[u8]> = b.iter().map(std::slice::from_ref).collect();
        let result = diff_linear_space(&left, &right, key, cost_limit);
        let (mut rebuilt_left, mut rebuilt_right, mut common) = (Vec::new(), Vec::new(), 0);
        for item in &result {
            match item {
                diff::Result::Left(l) => rebuilt_left.push(l[0]),
                diff::Result::Right(r) => rebuilt_right.push(r[0]),
                diff::Result::Both(l, r) => {
                    assert_eq!(l, r);
                    rebuilt_left.push(l[0]);
                    rebuilt_right.push(r[0]);
                    common += 1;
                }
            }
        }
        assert_eq!(rebuilt_left, a, "left {a:?} {b:?}");
        assert_eq!(rebuilt_right, b, "right {a:?} {b:?}");
        common
    }

    /// Checks that `result` rebuilds both inputs and that its common lines are
    /// as many as a longest common subsequence has.
    fn check(a: &[u8], b: &[u8]) {
        let common = check_valid(a, b, None);
        assert_eq!(common, lcs_len(a, b), "not shortest: {a:?} {b:?}");
    }

    fn all_sequences(alphabet: u8, max_len: usize) -> Vec<Vec<u8>> {
        let mut all = vec![Vec::new()];
        let mut previous = vec![Vec::new()];
        for _ in 0..max_len {
            let mut next = Vec::new();
            for seq in &previous {
                for c in 0..alphabet {
                    let mut s = seq.clone();
                    s.push(c);
                    next.push(s);
                }
            }
            all.extend(next.iter().cloned());
            previous = next;
        }
        all
    }

    #[test]
    fn matches_a_longest_common_subsequence_on_all_short_inputs() {
        let sequences = all_sequences(3, 5);
        for a in &sequences {
            for b in &sequences {
                check(a, b);
            }
        }
    }

    #[test]
    fn matches_a_longest_common_subsequence_on_random_inputs() {
        // A small generator keeps the test the same on every run.
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        for _ in 0..2000 {
            let alphabet = 2 + next(8) as u8;
            let a: Vec<u8> = (0..next(70)).map(|_| next(alphabet as u64) as u8).collect();
            let b: Vec<u8> = (0..next(70)).map(|_| next(alphabet as u64) as u8).collect();
            check(&a, &b);
        }
    }

    #[test]
    fn a_cost_limit_still_gives_a_valid_result() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut next = move |bound: u64| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state % bound
        };
        for limit in [0, 1, 2, 5] {
            for _ in 0..1000 {
                let alphabet = 2 + next(8) as u8;
                let a: Vec<u8> = (0..next(70)).map(|_| next(alphabet as u64) as u8).collect();
                let b: Vec<u8> = (0..next(70)).map(|_| next(alphabet as u64) as u8).collect();
                let common = check_valid(&a, &b, Some(limit));
                assert!(common <= lcs_len(&a, &b));
            }
        }
    }

    #[test]
    fn large_files_that_share_many_lines_but_differ_much_finish() {
        // Every line occurs in both files, but in an unrelated order, so no
        // line can be left out and a shortest edit script is very long.
        let mut state = 0x2545_f491_4f6c_dd1d_u64;
        let mut next = move || {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % 50) as u8
        };
        let a: Vec<u8> = (0..50_000).map(|_| next()).collect();
        let b: Vec<u8> = (0..50_000).map(|_| next()).collect();
        let common = check_valid(&a, &b, None);
        assert!(common > 0);
    }

    #[test]
    fn small_inputs_use_the_same_result_as_diff_slice() {
        let left: Vec<&[u8]> = vec![b"a", b"b", b"c", b"a", b"b", b"b", b"a"];
        let right: Vec<&[u8]> = vec![b"c", b"b", b"a", b"b", b"a", b"c"];
        assert_eq!(diff_slices(&left, &right, key), diff::slice(&left, &right));
    }

    #[test]
    fn finds_the_start_and_end_that_both_inputs_share() {
        let same: Vec<&[u8]> = vec![b"x"; 100_000];
        assert_eq!(shared_ends(&same, &same), (100_000, 0));

        let mut changed = same.clone();
        changed[50_000] = b"y";
        assert_eq!(shared_ends(&same, &changed), (50_000, 49_999));

        let different: Vec<&[u8]> = vec![b"z"; 100_000];
        assert_eq!(shared_ends(&same, &different), (0, 0));
    }

    #[test]
    fn shared_start_and_end_give_the_same_result_as_diff_slice() {
        let left: Vec<&[u8]> = vec![b"s", b"s", b"a", b"b", b"c", b"e", b"e"];
        let right: Vec<&[u8]> = vec![b"s", b"s", b"b", b"d", b"c", b"e", b"e"];
        assert_eq!(diff_slices(&left, &right, key), diff::slice(&left, &right));
        assert_eq!(diff_slices(&left, &left, key), diff::slice(&left, &left));
    }

    #[test]
    fn two_files_without_common_lines_need_no_table() {
        // Their table would have 10^12 cells.
        let left: Vec<&[u8]> = vec![b""; 1_000_000];
        let right: Vec<&[u8]> = vec![b"z"; 1_000_000];
        let result = diff_slices(&left, &right, key);
        assert_eq!(result.len(), 2_000_000);
        assert!(matches!(result[0], diff::Result::Left(_)));
        assert!(matches!(result[1_999_999], diff::Result::Right(_)));
    }

    #[test]
    fn large_files_with_few_changes() {
        let lines: Vec<Vec<u8>> = (0..1_000_000u32)
            .map(|n| n.to_string().into_bytes())
            .collect();
        let left: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
        let mut right = left.clone();
        right.remove(10);
        right.insert(500_000, b"new");
        right.remove(999_990);
        let result = diff_slices(&left, &right, key);
        let common = result
            .iter()
            .filter(|r| matches!(r, diff::Result::Both(..)))
            .count();
        assert_eq!(common, 999_998);
        assert_eq!(result.len(), left.len() + right.len() - common);
    }
}
