//! Zero-bloat pattern matcher used by `$regex`.
//!
//! This is deliberately *not* a regular-expression engine. It understands the
//! tiny subset that people actually type on a command line:
//!
//! ```text
//!   ^            start anchor (only meaningful as the first character)
//!   $            end anchor   (only meaningful as the last character)
//!   .            any single character
//!   *            zero or more of the previous character
//!   ?            zero or one of the previous character
//!   +            one or more of the previous character
//!   literal      any other rune matches itself
//!   \x           escapes the next rune (\* matches a literal '*')
//!   [abc] [a-z] [^x]   simple character classes
//! ```
//!
//! With `i` in `$options` the comparison is ASCII case-insensitive.
//! Implementation is a compact greedy backtracking matcher (~60 lines of
//! logic) — no NFA/DFA tables, no allocations per call.

use alloc::vec::Vec;

/// Match `pattern` against `text` honouring `^`/`$` anchors.
///
/// Quantifiers are only recognised after a literal/`.`/class atom; a leading
/// `?`/`*`/`+` is a literal (so `^a?c$` behaves like the glob people expect).
pub fn is_match(pattern: &str, text: &str, ignore_case: bool) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let (pat, start_anchor, end_anchor) = strip_anchors(&pat);
    let hay: Vec<char> = text.chars().collect();

    if start_anchor && end_anchor {
        return match_here(pat, 0, &hay, 0, ignore_case, true);
    }
    if start_anchor {
        return match_here(pat, 0, &hay, 0, ignore_case, false);
    }
    if end_anchor {
        for start in 0..=hay.len() {
            if match_here(pat, 0, &hay, start, ignore_case, true) {
                return true;
            }
        }
        return false;
    }
    for start in 0..=hay.len() {
        if match_here(pat, 0, &hay, start, ignore_case, false) {
            return true;
        }
    }
    false
}

fn strip_anchors(pat: &[char]) -> (&[char], bool, bool) {
    let mut slice = pat;
    let mut start = false;
    let mut end = false;
    if let Some((&first, rest)) = slice.split_first() {
        if first == '^' {
            start = true;
            slice = rest;
        }
    }
    if let Some((&last, rest)) = slice.split_last() {
        if last == '$' && !rest.is_empty() && rest.last() != Some(&'\\') {
            end = true;
            slice = rest;
        }
    }
    (slice, start, end)
}

/// A single pattern element: either a literal/class atom or one of the
/// quantifiers applied to the preceding atom.
#[derive(Clone)]
enum Atom {
    Any,
    Lit(char),
    Class(Vec<(char, char)>, bool),
}

/// `(atom, next index, atom came from syntax that accepts a quantifier)`.
fn atom_at(pat: &[char], idx: usize) -> (Atom, usize, bool) {
    match pat[idx] {
        // A stray quantifier only reaches here when it follows another
        // quantifier (`a*?`); treat it as a literal to stay predictable.
        '*' | '+' | '?' => (Atom::Lit(pat[idx]), idx + 1, true),
        '.' => (Atom::Any, idx + 1, true),
        '[' => {
            let mut i = idx + 1;
            let mut negated = false;
            if i < pat.len() && pat[i] == '^' {
                negated = true;
                i += 1;
            }
            let mut ranges = Vec::new();
            while i < pat.len() && pat[i] != ']' {
                let lo = if pat[i] == '\\' && i + 1 < pat.len() {
                    i += 1;
                    pat[i]
                } else {
                    pat[i]
                };
                i += 1;
                if i + 1 < pat.len() && pat[i] == '-' && pat[i + 1] != ']' {
                    let hi = pat[i + 1];
                    ranges.push((lo, hi));
                    i += 2;
                } else {
                    ranges.push((lo, lo));
                }
            }
            if i < pat.len() {
                i += 1; // consume ']'
            }
            (Atom::Class(ranges, negated), i, true)
        }
        '\\' if idx + 1 < pat.len() => (Atom::Lit(pat[idx + 1]), idx + 2, true),
        c => (Atom::Lit(c), idx + 1, true),
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Quant {
    One,
    ZeroOrOne,
    ZeroOrMore,
    OneOrMore,
}

fn quant_after(pat: &[char], idx: usize, atom_was_meta: bool) -> (Quant, usize) {
    // A quantifier must always follow a literal, `.`, a class or an escape —
    // including when that atom is itself a metacharacter written as a literal
    // (`?`, `*`, `+`).
    if !atom_was_meta {
        return (Quant::One, idx);
    }
    match pat.get(idx) {
        Some('?') => (Quant::ZeroOrOne, idx + 1),
        Some('*') => {
            let mut i = idx + 1;
            if pat.get(i) == Some(&'?') {
                i += 1;
            }
            (Quant::ZeroOrMore, i)
        }
        Some('+') => {
            let mut i = idx + 1;
            if pat.get(i) == Some(&'?') {
                i += 1;
            }
            (Quant::OneOrMore, i)
        }
        _ => (Quant::One, idx),
    }
}

fn char_eq(a: char, b: char, ignore_case: bool) -> bool {
    if a == b {
        return true;
    }
    if ignore_case {
        return fold_char(a) == fold_char(b);
    }
    false
}

/// ASCII case folding for chars outside ASCII (e.g. `É` ↔ `é`): use the
/// Unicode simple case mapping when it lands in the same "kind" of case.
fn fold_char(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let mut lower = c.to_lowercase();
    match (lower.next(), lower.next()) {
        (Some(l), None) => l,
        _ => c,
    }
}

fn atom_matches(atom: &Atom, c: char, ignore_case: bool) -> bool {
    match atom {
        Atom::Any => true,
        Atom::Lit(l) => char_eq(*l, c, ignore_case),
        Atom::Class(ranges, negated) => {
            let c = if ignore_case { fold_char(c) } else { c };
            let mut hit = false;
            for &(lo, hi) in ranges {
                let (lo, hi) = if ignore_case {
                    (fold_char(lo), fold_char(hi))
                } else {
                    (lo, hi)
                };
                if c >= lo && c <= hi {
                    hit = true;
                    break;
                }
            }
            hit != *negated
        }
    }
}

fn match_here(pat: &[char], p: usize, hay: &[char], h: usize, ic: bool, must_end: bool) -> bool {
    if p >= pat.len() {
        return !must_end || h == hay.len();
    }
    let (atom, next, atom_was_meta) = atom_at(pat, p);
    let (quant, next) = quant_after(pat, next, atom_was_meta);

    match quant {
        Quant::One => {
            h < hay.len() && atom_matches(&atom, hay[h], ic) && match_here(pat, next, hay, h + 1, ic, must_end)
        }
        Quant::ZeroOrOne => {
            if h < hay.len() && atom_matches(&atom, hay[h], ic) && match_here(pat, next, hay, h + 1, ic, must_end) {
                return true;
            }
            match_here(pat, next, hay, h, ic, must_end)
        }
        Quant::ZeroOrMore | Quant::OneOrMore => {
            // Greedy: consume all, then backtrack.
            let min = if quant == Quant::OneOrMore { 1 } else { 0 };
            let mut count = 0usize;
            while h + count < hay.len() && atom_matches(&atom, hay[h + count], ic) {
                count += 1;
            }
            if count < min {
                return false;
            }
            loop {
                if match_here(pat, next, hay, h + count, ic, must_end) {
                    return true;
                }
                if count == min {
                    return false;
                }
                count -= 1;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::is_match;

    #[test]
    fn literal_substrings() {
        assert!(is_match("act", "inactive", false));
        assert!(is_match("act", "ACTIVE", true));
        assert!(!is_match("act", "ACTIVE", false));
        assert!(!is_match("xyz", "abc", false));
    }

    #[test]
    fn anchors() {
        assert!(is_match("^ab", "abc", false));
        assert!(!is_match("^b", "abc", false));
        assert!(is_match("bc$", "abc", false));
        assert!(!is_match("b$", "abc", false));
        assert!(is_match("^abc$", "abc", false));
        assert!(!is_match("^abc$", "abcd", false));
    }

    #[test]
    fn wildcards() {
        assert!(is_match("^a.c$", "abc", false));
        assert!(is_match("^a.*c$", "abbbc", false));
        // `?` = zero or one of the preceding element
        assert!(is_match("^ab?c$", "ac", false));
        assert!(is_match("^ab?c$", "abc", false));
        assert!(!is_match("^ab?c$", "abbc", false));
        // `?` directly after a literal quantifies it; after nothing it is literal.
        assert!(is_match("^a\\?c$", "a?c", false));
        assert!(!is_match("^a\\?c$", "abc", false));
        assert!(is_match("^colou*r$", "color", false));
        assert!(is_match("^colou*r$", "colour", false));
        assert!(is_match("^colou*r$", "colouuuur", false));
    }

    #[test]
    fn classes() {
        assert!(is_match("^[a-c]x$", "bx", false));
        assert!(!is_match("^[a-c]x$", "dx", false));
        assert!(is_match("^[^0-9]+$", "abc", false));
        assert!(!is_match("^[^0-9]+$", "ab3", false));
    }

    #[test]
    fn escaped_metacharacters() {
        assert!(is_match(r"^\$$", "$", false));
        assert!(is_match(r"a\*b", "a*b", false));
        assert!(!is_match(r"a\*b", "axb", false));
    }

    #[test]
    fn case_insensitive_unicode_safe() {
        assert!(is_match("^É", "é", true));
        assert!(!is_match("^É", "é", false));
    }
}
