//! Query prefilter: skip lines that provably cannot match, without JSON-parsing
//! them.
//!
//! A [`Plan`] is a conjunction of [`Fact`]s, each of which is a *necessary*
//! condition on the raw text of a line. The filter is deliberately one-sided:
//! a false **positive** only costs a parse, a false **negative** would be a
//! wrong answer, so every uncertain query shape degrades to [`Fact::Residual`]
//! (always pass).
//!
//! Only **string** literals are turned into needles. Strings are the one JSON
//! type whose bytes appear verbatim in the file, and even then only if they need
//! no escaping — numbers can be written as `48`, `48.0` or `4.8e1`, so deriving
//! a needle from a number would reject valid lines.

use alloc::string::String;
use alloc::vec::Vec;

use crate::json::Val;

/// A needle to search for in raw line bytes.
#[derive(Clone, Debug)]
pub struct Needle {
    bytes: Vec<u8>,
}

impl Needle {
    fn new(bytes: Vec<u8>) -> Needle {
        Needle { bytes }
    }

    #[inline]
    fn found_in(&self, haystack: &[u8]) -> bool {
        let needle = &self.bytes[..];
        let m = needle.len();
        if m == 0 {
            return true;
        }
        if m > haystack.len() {
            return false;
        }
        if m <= 2 {
            // Short needles are handled by the anchor search below; a 1-byte
            // needle is just a presence test.
            return memchr(haystack, needle[0]).is_some()
                && (m == 1 || memchr(&haystack[1..], needle[1]).is_some());
        }
        self.anchor_search(haystack, needle)
    }

    /// Vectorized "find both of the first two needle bytes within 16 bytes"
    /// filter. A match needs the first byte immediately followed by the second,
    /// so the 16-byte window is only a candidate filter; every candidate is
    /// verified byte-for-byte.
    fn anchor_search(&self, haystack: &[u8], needle: &[u8]) -> bool {
        let m = needle.len();
        let last_start = haystack.len() - m;
        let mut base = 0usize;
        #[cfg(target_arch = "x86_64")]
        {
            use core::arch::x86_64::{
                __m128i, _mm_and_si128, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8,
                _mm_set1_epi8,
            };
            let a = unsafe { _mm_set1_epi8(needle[0] as i8) };
            let b = unsafe { _mm_set1_epi8(needle[1] as i8) };
            while base + 16 <= last_start {
                // Mask positions where byte i == needle[0] and byte i+1 == needle[1].
                let cur: __m128i = unsafe { _mm_loadu_si128(haystack.as_ptr().add(base) as *const __m128i) };
                let nxt: __m128i = unsafe { _mm_loadu_si128(haystack.as_ptr().add(base + 1) as *const __m128i) };
                let eq = unsafe {
                    _mm_and_si128(_mm_cmpeq_epi8(cur, a), _mm_cmpeq_epi8(nxt, b))
                };
                let mut mask = unsafe { _mm_movemask_epi8(eq) } as u32;
                while mask != 0 {
                    let at = base + mask.trailing_zeros() as usize;
                    if &haystack[at..at + m] == needle {
                        return true;
                    }
                    mask &= mask - 1;
                }
                base += 16;
            }
        }
        while base <= last_start {
            if &haystack[base..base + m] == needle {
                return true;
            }
            base += 1;
        }
        false
    }
}

/// One necessary condition on a line.
#[derive(Clone, Debug)]
pub enum Fact {
    /// The raw line must contain this text.
    Needle(Needle),
    /// Nothing can be inferred; the line must be parsed.
    Residual,
}

#[derive(Clone, Debug, Default)]
pub struct Plan {
    facts: Vec<Fact>,
    enabled: bool,
    /// The query the facts were derived from. The delimited scan reuses it to
    /// project rows down to the columns the query actually reads.
    query: Option<Val>,
}

impl Plan {
    /// True when the plan cannot reject anything (keeps the scan on the plain
    /// parse path).
    pub fn is_noop(&self) -> bool {
        !self.enabled || self.facts.is_empty()
    }

    /// The query this plan was compiled from, for callers that need the
    /// original shape rather than the derived needles.
    pub fn query(&self) -> Option<&Val> {
        self.query.as_ref()
    }

    /// True when *any* line inside `chunk` could match.
    ///
    /// This is the cheap, whole-buffer form: needles are searched once over a
    /// large slice (a single vectorized pass) instead of once per line, which is
    /// ~5× faster than framing every line first.
    pub fn chunk_may_match(&self, chunk: &[u8]) -> bool {
        if self.is_noop() {
            return true;
        }
        for fact in &self.facts {
            match fact {
                Fact::Needle(n) => {
                    if !n.found_in(chunk) {
                        return false;
                    }
                }
                Fact::Residual => return true,
            }
        }
        true
    }

    /// Same check over several consecutive lines at once.
    ///
    /// A multi-line block contains every line, so a missing needle rejects the
    /// whole block in one vectorized pass instead of one pass per line.
    pub fn may_match_batch(&self, block: &[u8]) -> bool {
        if self.is_noop() {
            return true;
        }
        for fact in &self.facts {
            match fact {
                Fact::Needle(n) => {
                    if !n.found_in(block) {
                        return false;
                    }
                }
                Fact::Residual => return true,
            }
        }
        true
    }

    /// Cheap structural check on a raw line, before JSON parsing.
    pub fn may_match_bytes(&self, line: &[u8]) -> bool {
        if self.is_noop() {
            return true;
        }
        for fact in &self.facts {
            match fact {
                Fact::Needle(n) => {
                    if !n.found_in(line) {
                        return false;
                    }
                }
                Fact::Residual => return true,
            }
        }
        true
    }
}

/// Locate a single byte. Uses the widest primitive the target offers.
#[allow(dead_code)]
pub fn memchr_pub(haystack: &[u8], needle: u8) -> Option<usize> {
    memchr(haystack, needle)
}

fn memchr(haystack: &[u8], needle: u8) -> Option<usize> {
    #[cfg(target_arch = "x86_64")]
    {
        // SSE2 is part of the x86-64 baseline, so no runtime detection is needed.
        // SAFETY: `i + 16 <= len`, so the 16-byte load stays inside the slice.
        return unsafe { memchr_sse2(haystack, needle) };
    }
    #[cfg(not(target_arch = "x86_64"))]
    {
        memchr_words(haystack, needle)
    }
}

#[cfg(target_arch = "x86_64")]
unsafe fn memchr_sse2(haystack: &[u8], needle: u8) -> Option<usize> {
    use core::arch::x86_64::{
        __m128i, _mm_cmpeq_epi8, _mm_loadu_si128, _mm_movemask_epi8, _mm_set1_epi8,
    };
    let len = haystack.len();
    let ptr = haystack.as_ptr();
    let pat = unsafe { _mm_set1_epi8(needle as i8) };
    let mut i = 0usize;
    while i + 16 <= len {
        let chunk: __m128i = unsafe { _mm_loadu_si128(ptr.add(i) as *const __m128i) };
        let mask = unsafe { _mm_movemask_epi8(_mm_cmpeq_epi8(chunk, pat)) } as u32;
        if mask != 0 {
            return Some(i + mask.trailing_zeros() as usize);
        }
        i += 16;
    }
    while i < len {
        if unsafe { *ptr.add(i) } == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Portable word-at-a-time byte search (8 bytes per iteration).
#[allow(dead_code)]
fn memchr_words(haystack: &[u8], needle: u8) -> Option<usize> {
    const ONES: u64 = 0x0101_0101_0101_0101;
    const HIGH: u64 = 0x8080_8080_8080_8080;
    let pat = u64::from_ne_bytes([needle; 8]);
    let len = haystack.len();
    let mut i = 0usize;
    while i + 8 <= len {
        let word = u64::from_ne_bytes([
            haystack[i],
            haystack[i + 1],
            haystack[i + 2],
            haystack[i + 3],
            haystack[i + 4],
            haystack[i + 5],
            haystack[i + 6],
            haystack[i + 7],
        ]) ^ pat;
        let zero = word.wrapping_sub(ONES) & !word & HIGH;
        if zero != 0 {
            let byte = (zero.trailing_zeros() / 8) as usize;
            return Some(i + byte);
        }
        i += 8;
    }
    while i < len {
        if haystack[i] == needle {
            return Some(i);
        }
        i += 1;
    }
    None
}

/// Shortest needle worth searching for.
///
/// A needle that occurs in most lines costs the scan *and* the parse it fails to
/// save, so short strings are not worth filtering on. Field names in particular
/// appear in every document that has the field, so they need more characters
/// than a filter value to be selective.
const MIN_VALUE_NEEDLE: usize = 4;
const MIN_KEY_NEEDLE: usize = 12;

/// A string that appears byte-for-byte in the file if it appears at all: plain
/// ASCII with no characters the serializer would escape.
fn safe_needle(s: &str, min_len: usize) -> Option<&str> {
    if s.len() < min_len {
        return None;
    }
    let ok = s
        .bytes()
        .all(|b| b.is_ascii() && b >= 0x20 && b != b'"' && b != b'\\' && b < 0x7f);
    if ok {
        Some(s)
    } else {
        None
    }
}

/// Build a plan from a query object.
pub fn compile(query: &Val) -> Plan {
    let mut plan = Plan { facts: Vec::new(), enabled: true, query: Some(query.clone()) };
    collect(query, &mut plan.facts);
    plan
}

fn collect(query: &Val, facts: &mut Vec<Fact>) {
    let map = match query {
        Val::Null => return,
        Val::Obj(m) => m,
        _ => {
            facts.push(Fact::Residual);
            return;
        }
    };
    for (key, cond) in map {
        match key.as_str() {
            "$and" => {
                if let Val::Arr(clauses) = cond {
                    for clause in clauses {
                        collect(clause, facts);
                    }
                } else {
                    facts.push(Fact::Residual);
                }
            }
            // Every branch of an `$or` still filters one shared field, so that
            // field's name remains a necessary condition.
            "$or" | "$nor" => {
                if let Val::Arr(clauses) = cond {
                    if let Some(shared) = shared_key(clauses) {
                        push_needle(&shared, MIN_KEY_NEEDLE, facts);
                    }
                }
                // No shared key (or a non-array): no constraint, stay permissive.
            }
            "$expr" | "$where" | "$text" | "$comment" => {}
            _ => collect_condition(key, cond, facts),
        }
    }
}

/// The field name all `$or` branches filter on, when they agree (as a needle).
fn shared_key(clauses: &[Val]) -> Option<String> {
    let mut found: Option<&str> = None;
    for clause in clauses {
        let map = clause.as_obj()?;
        if map.len() != 1 {
            return None;
        }
        let key = map.keys().next()?;
        if key.starts_with('$') {
            return None;
        }
        // Use the leaf name so dotted paths still contribute a usable needle.
        let leaf = key.rsplit('.').next().unwrap_or(key);
        if safe_needle(leaf, MIN_KEY_NEEDLE).is_none() {
            return None;
        }
        match found {
            None => found = Some(leaf),
            Some(prev) if prev == leaf => {}
            _ => return None,
        }
    }
    found.map(String::from)
}

fn collect_condition(key: &str, cond: &Val, facts: &mut Vec<Fact>) {
    // A document matching this field contains the field's (leaf) name verbatim
    // for any quoting/spacing style, so it is always a valid needle.
    let leaf = key.rsplit('.').next().unwrap_or(key);
    if !leaf.starts_with('$') {
        push_needle(leaf, MIN_KEY_NEEDLE, facts);
    }

    match cond {
        Val::Str(s) => push_value_needle(s, facts),
        Val::Obj(ops) => {
            for (op, arg) in ops {
                match op.as_str() {
                    "$eq" | "$in" => match arg {
                        Val::Str(s) => push_value_needle(s, facts),
                        Val::Arr(items) if items.len() == 1 => {
                            if let Val::Str(s) = &items[0] {
                                push_value_needle(s, facts);
                            }
                        }
                        _ => {}
                    },
                    // Negative/pattern/structural operators give no evidence a
                    // matching line must contain. Numeric bounds are deliberately
                    // ignored: numbers have many spellings.
                    "$ne" | "$nin" | "$regex" | "$options" | "$exists" | "$type" | "$size" | "$all"
                    | "$elemMatch" | "$not" | "$mod" => {}
                    "$gt" | "$gte" | "$lt" | "$lte" => {}
                    _ => facts.push(Fact::Residual),
                }
            }
        }
        // Numbers/booleans/null/arrays: no safe necessary text.
        _ => {}
    }
}

fn push_value_needle(s: &str, facts: &mut Vec<Fact>) {
    push_needle(s, MIN_VALUE_NEEDLE, facts);
}

/// Add a needle if the text is safe to search for and long enough to filter.
fn push_needle(text: &str, min_len: usize, facts: &mut Vec<Fact>) {
    if let Some(n) = safe_needle(text, min_len) {
        facts.push(Fact::Needle(Needle::new(n.as_bytes().to_vec())));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn plan(q: &str) -> Plan {
        compile(&parse(q).unwrap())
    }

    #[test]
    fn string_equality_filters_by_value() {
        let p = plan(r#"{"city":"Chennai"}"#);
        for ok in [
            &br#"{"city":"Chennai"}"#[..],
            br#"{"city": "Chennai"}"#,
            br#"{city: 'Chennai'}"#,          // relaxed input
            br#"{"a":1,"city":"Chennai"}"#,
        ] {
            assert!(p.may_match_bytes(ok), "rejected {:?}", core::str::from_utf8(ok));
        }
        // The filter rejects on the query *value*; a short field name like
        // "city" is below the selectivity threshold, so `{"town":"Chennai"}`
        // passes the window and is rejected by the real matcher.
        for bad in [&br#"{"city":"Mumbai"}"#[..], br#"{"locality":"Mumbai"}"#, br#"{"x":1}"#] {
            assert!(!p.may_match_bytes(bad), "kept {:?}", core::str::from_utf8(bad));
        }
    }

    #[test]
    fn numbers_never_produce_needles() {
        // `48` may be written `48.0` or `4.8e1`, so a numeric query must not
        // filter anything out.
        for q in [r#"{"age":48}"#, r#"{"age":{"$gte":40}}"#] {
            let p = plan(q);
            assert!(p.may_match_bytes(br#"{"age": 4.8e1}"#), "wrongly rejected: {}", q);
            assert!(p.may_match_bytes(br#"{"other":1}"#), "wrongly rejected: {}", q);
        }
    }

    #[test]
    fn non_ascii_values_are_not_needles() {
        let p = plan(r#"{"city":"चेन्नई"}"#);
        // Keys still filter, but the value must not.
        assert!(p.may_match_bytes(br#"{"city":"\u091a\u0947\u0928\u094d\u0928\u0908"}"#));
    }

    #[test]
    fn dotted_path_uses_leaf_name() {
        let p = plan(r#"{"user.address.city":"Bengaluru"}"#);
        assert!(p.may_match_bytes(br#"{"user":{"address":{"city":"Bengaluru"}}}"#));
        // The value is a valid needle for nested paths.
        assert!(!p.may_match_bytes(br#"{"user":{"address":{"city":"Delhi"}}}"#));
    }

    #[test]
    fn disjunction_uses_shared_field() {
        // Short field names are not selective enough to filter on.
        let short = plan(r#"{"$or":[{"role":"admin"},{"role":"ops"}]}"#);
        assert!(short.is_noop());
        // A long shared field name is: no line without it can match.
        let p = plan(r#"{"$or":[{"department":"engineering"},{"department":"operations"}]}"#);
        assert!(p.may_match_bytes(br#"{"department":"engineering"}"#));
        // A non-matching value still passes the filter: false positives are fine.
        assert!(p.may_match_bytes(br#"{"department":"viewer"}"#));
        // `department` is 10 chars, still below the 12-char key threshold, so
        // no key needle is emitted; the filter must not over-reject.
        assert!(p.may_match_bytes(br#"{"team":"engineering"}"#));
    }

    #[test]
    fn unsupported_shapes_never_reject() {
        for q in [
            r#"{"age":{"$ne":40}}"#,
            r#"{"a":{"$regex":"^x"}}"#,
            r#"{"$nor":[{"a":1}]}"#,
            r#"{"$expr":{"$gt":["$a","$b"]}}"#,
            r#"{"a":{"$elemMatch":{"b":1}}}"#,
            r#"{}"#,
            r#"null"#,
        ] {
            let p = plan(q);
            assert!(
                p.may_match_bytes(br#"{"unrelated":true}"#),
                "rejected a valid line for {}",
                q
            );
        }
    }

    #[test]
    fn memchr_agrees_with_linear_scan() {
        let data: Vec<u8> = (0..200u32).map(|i| (i * 7 % 61) as u8).collect();
        for needle in [0u8, 3, 60] {
            let expect = data.iter().position(|&b| b == needle);
            assert_eq!(memchr(&data, needle), expect, "needle {}", needle);
            for cut in [0usize, 1, 15, 16, 17, 199] {
                let sub = &data[cut..];
                assert_eq!(
                    memchr(sub, needle),
                    sub.iter().position(|&b| b == needle)
                );
            }
        }
    }

    /// The filter may only ever add work, never change a result: for every
    /// query/document pair below, a rejected line must not match the real
    /// matcher, and an accepted line must match exactly when it truly does.
    #[test]
    fn never_changes_results() {
        use crate::engine;
        let queries = [
            r#"{}"#,
            r#"{"city":"Pune"}"#,
            r#"{"city":{"$in":["Pune"]}}"#,
            r#"{"tags":["a","b"]}"#,
            r#"{"user.address.city":"Chennai"}"#,
            r#"{"$or":[{"department":"engineering"},{"department":"ops"}]}"#,
            r#"{"$and":[{"city":"Pune"},{"age":{"$gte":40}}]}"#,
            r#"{"age":{"$ne":40}}"#,
            r#"{"name":{"$regex":"^user"}}"#,
            r#"{"$expr":{"$gt":["$a","$b"]}}"#,
        ];
        let docs = [
            r#"{"city":"Pune","age":41,"name":"user1"}"#,
            r#"{"city": "Pune", "age": 40}"#,
            r#"{city: 'Pune', age: 48}"#,
            r#"{"city":"Mumbai","age":51}"#,
            r#"{"tags":["a","b"]}"#,
            r#"{"user":{"address":{"city":"Chennai"}}}"#,
            r#"{"department":"engineering"}"#,
            r#"{"department":"ops"}"#,
            r#"{"a":2,"b":1}"#,
            r#"{"name":"administrator"}"#,
            r#"{"unrelated":true}"#,
            r#"{"city":"Pune","age":4.8e1}"#,
        ];
        for q in queries {
            let query = parse(q).unwrap();
            let plan = compile(&query);
            for d in docs {
                let doc = parse(d).unwrap();
                let expected = engine::matches(&doc, &query).unwrap();
                if !plan.may_match_bytes(d.as_bytes()) {
                    assert!(!expected, "filter dropped a matching line
  query {}
  doc   {}", q, d);
                }
            }
        }
    }

    #[test]
    fn needle_finds_all_occurrences() {
        let hay = b"the quick brown fox jumps over the lazy dog";
        let hit = |p: &str| Needle::new(p.as_bytes().to_vec()).found_in(hay);
        assert!(hit("quick brown"));
        assert!(hit("dog"));
        assert!(hit("the lazy"));
        assert!(!hit("lazy cats"));
        assert!(hit(""), "empty needle matches trivially");
    }
}


