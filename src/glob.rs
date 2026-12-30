// This file is part of the uutils diffutils package.
//
// For the full copyright and license information, please view the LICENSE-*
// files that was distributed with this source code.

//! The shell patterns that `-x` and `-X` take.

/// A shell pattern, which has to match a whole file name. Unlike in the shell,
/// wildcards also match a leading period.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Glob {
    pattern: Vec<char>,
    ignore_case: bool,
}

impl Glob {
    pub fn new(pattern: &[u8], ignore_case: bool) -> Self {
        Self {
            pattern: to_chars(pattern),
            ignore_case,
        }
    }

    pub fn is_match(&self, name: &[u8]) -> bool {
        let name = to_chars(name);
        let mut name = name.as_slice();
        let mut pattern = self.pattern.as_slice();
        // What follows the last `*`, and the name from where that was tried.
        let mut retry = None;
        loop {
            if pattern.is_empty() && name.is_empty() {
                return true;
            }
            if let ['*', after @ ..] = pattern {
                pattern = after;
                retry = Some((pattern, name));
            } else if let Some(after) = name.first().and_then(|&c| self.match_one(pattern, c)) {
                pattern = after;
                name = &name[1..];
            } else if let Some((after_star, [_, later @ ..])) = retry {
                (pattern, name) = (after_star, later);
                retry = Some((pattern, name));
            } else {
                return false;
            }
        }
    }

    /// Matches `c` with the start of `pattern`, and returns the rest of the pattern.
    fn match_one<'a>(&self, pattern: &'a [char], c: char) -> Option<&'a [char]> {
        let (&first, after) = pattern.split_first()?;
        let (found, after) = match (first, after) {
            ('?', _) => (true, after),
            ('\\', [quoted, after @ ..]) => (self.fold(*quoted) == self.fold(c), after),
            // Without its closing bracket, `[` stands for itself.
            ('[', _) => self.match_set(after, c).unwrap_or((c == '[', after)),
            _ => (self.fold(first) == self.fold(c), after),
        };
        found.then_some(after)
    }

    /// Whether `c` is in the bracket expression that `set` starts with, its `[`
    /// left out, and what follows its `]`.
    fn match_set<'a>(&self, mut set: &'a [char], c: char) -> Option<(bool, &'a [char])> {
        let negated = matches!(set, ['!' | '^', ..]);
        if negated {
            set = &set[1..];
        }
        let mut found = false;
        let mut is_first = true;
        loop {
            match set {
                [']', after @ ..] if !is_first => return Some((found != negated, after)),
                ['[', ':', class @ ..] if class_length(class).is_some() => {
                    let end = class_length(class)?;
                    let Some(in_class) = is_in_class(c, &class[..end]) else {
                        // An unknown class matches nothing, not even with `!`.
                        return Some((false, set));
                    };
                    found |= in_class;
                    set = &class[end + 2..];
                }
                _ => {
                    let (low, mut after) = set_char(set)?;
                    let mut high = low;
                    if let ['-', end @ ..] = after {
                        if !end.starts_with(&[']']) {
                            (high, after) = set_char(end)?;
                        }
                    }
                    found |= (self.fold(low)..=self.fold(high)).contains(&self.fold(c));
                    set = after;
                }
            }
            is_first = false;
        }
    }

    fn fold(&self, c: char) -> char {
        let mut lowercase = c.to_lowercase();
        match (self.ignore_case, lowercase.next(), lowercase.next()) {
            (true, Some(lower), None) => lower,
            _ => c,
        }
    }
}

/// Decodes UTF-8. Any other byte becomes a private use character, so that only
/// wildcards and the same byte match it.
fn to_chars(bytes: &[u8]) -> Vec<char> {
    let mut chars = Vec::new();
    for chunk in bytes.utf8_chunks() {
        chars.extend(chunk.valid().chars());
        let invalid = chunk.invalid().iter();
        chars.extend(invalid.filter_map(|&byte| char::from_u32(0xF_0000 + u32::from(byte))));
    }
    chars
}

/// Returns the length of a class name up to its `:]`. Without that, the `[:` in
/// front of it are ordinary characters.
fn class_length(class: &[char]) -> Option<usize> {
    class.windows(2).position(|w| w == [':', ']'])
}

fn set_char(set: &[char]) -> Option<(char, &[char])> {
    match set {
        ['[', '.', c, '.', ']', after @ ..] | ['[', '=', c, '=', ']', after @ ..] => {
            Some((*c, after))
        }
        ['\\', quoted, after @ ..] => Some((*quoted, after)),
        [c, after @ ..] => Some((*c, after)),
        [] => None,
    }
}

fn is_in_class(c: char, class: &[char]) -> Option<bool> {
    Some(match class.iter().collect::<String>().as_str() {
        "alnum" => c.is_alphanumeric(),
        "alpha" => c.is_alphabetic(),
        "blank" => c == ' ' || c == '\t',
        "cntrl" => c.is_control(),
        "digit" => c.is_ascii_digit(),
        "graph" => !c.is_whitespace() && !c.is_control(),
        "lower" => c.is_lowercase(),
        "print" => !c.is_control(),
        "punct" => c.is_ascii_punctuation(),
        "space" => c.is_whitespace(),
        "upper" => c.is_uppercase(),
        "xdigit" => c.is_ascii_hexdigit(),
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use pretty_assertions::assert_eq;
    use rstest::rstest;

    #[rstest]
    #[case::whole_name("a", "ab", false)]
    #[case::empty("", "a", false)]
    #[case::star_leading_period("*.o", ".o", true)]
    #[case::two_stars("*b*d", "abcbcd", true)]
    #[case::question_mark("?", "é", true)]
    #[case::question_mark_one_character("?", "ab", false)]
    #[case::other_operators("a.(b)+$", "a.(b)+$", true)]
    #[case::period("a.o", "axo", false)]
    #[case::bracket("*.[ao]", "x.a", true)]
    #[case::class("[[:digit:]]", "1", true)]
    #[case::unknown_class("[[:vowel:]]", "[a]", false)]
    #[case::unterminated_class("[[:a]", ":", true)]
    #[case::collating_symbol("[[.-.][=k=]]", "-", true)]
    #[case::equivalence_class("[[.-.][=k=]]", "k", true)]
    #[case::negated("[!a-c]", "b", false)]
    #[case::negated_caret("[^a]", "b", true)]
    #[case::escape_in_bracket(r"[\]]", "]", true)]
    #[case::escaped_dash(r"[a\-c]", "b", false)]
    #[case::dash_after_range("[a-z-_]", "_", true)]
    #[case::two_dashes("[a-z--a]", "a", true)]
    #[case::reversed_range("[z-a]", "m", false)]
    #[case::unterminated("[a*", "[ab", true)]
    #[case::escape(r"\*", "*", true)]
    #[case::escape_no_match(r"\*", "a", false)]
    #[case::case_sensitive("*.O", "a.o", false)]
    fn matches(#[case] pattern: &str, #[case] name: &str, #[case] expected: bool) {
        let glob = Glob::new(pattern.as_bytes(), false);
        assert_eq!(glob.is_match(name.as_bytes()), expected);
    }

    #[rstest]
    #[case::star(b"*.O", b"\xff\n.o", true)]
    #[case::question_mark(b"?", b"\xff", true)]
    #[case::negated(b"[!n]*", b"\xffa", true)]
    #[case::same_byte(b"caf\xe9", b"caf\xe9", true)]
    #[case::other_byte(b"caf\xe9", b"caf\xe8", false)]
    fn matches_any_bytes(#[case] pattern: &[u8], #[case] name: &[u8], #[case] expected: bool) {
        assert_eq!(Glob::new(pattern, true).is_match(name), expected);
    }
}
