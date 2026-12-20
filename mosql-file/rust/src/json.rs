//! Strict + relaxed JSON parser and serializer (pure `core`/`alloc`).
//!
//! The parser accepts ordinary RFC-8259 JSON and a friendly "relaxed" dialect
//! that makes shell command lines bearable on Windows CMD / PowerShell:
//!
//! * unquoted object keys   — `{status: 'ACTIVE'}`
//! * single-quoted strings  — `{'name': 'O\'Brien'}`
//! * trailing commas        — `{"age": 1,}`
//! * bare words as strings  — `{status: ACTIVE}` (fallback only)
//!
//! Numbers are kept as `f64`; integers are printed back without a fraction.

use alloc::string::String;
use alloc::vec::Vec;

use crate::sys;

/// Object storage: insertion-ordered, flat, linear lookup.
///
/// Documents hold a handful of fields, which is the worst case for the
/// byte-comparing binary search and node-swapping a tree map performs on every
/// insert and lookup. A flat `Vec` of pairs is several times faster here.
pub type Pairs = Vec<(String, Val)>;

#[derive(Clone, Debug, Default)]
pub struct Obj(pub Pairs);

impl Obj {
    #[inline]
    pub fn new() -> Obj {
        Obj(Vec::new())
    }
    #[inline]
    pub fn len(&self) -> usize {
        self.0.len()
    }
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
    /// Linear lookup: documents hold few fields, so this beats a tree.
    #[inline]
    pub fn get(&self, key: &str) -> Option<&Val> {
        self.0.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    #[inline]
    pub fn get_mut(&mut self, key: &str) -> Option<&mut Val> {
        self.0.iter_mut().find(|(k, _)| k == key).map(|(_, v)| v)
    }
    #[inline]
    pub fn contains_key(&self, key: &str) -> bool {
        self.get(key).is_some()
    }
    /// Insert or overwrite, keeping first-insertion order.
    #[inline]
    pub fn insert(&mut self, key: String, val: Val) -> Option<Val> {
        match self.get_mut(&key) {
            Some(slot) => Some(core::mem::replace(slot, val)),
            None => {
                self.0.push((key, val));
                None
            }
        }
    }
    #[inline]
    pub fn get_or_insert<F: FnOnce() -> Val>(&mut self, key: String, make: F) -> &mut Val {
        let at = match self.0.iter().position(|(k, _)| *k == key) {
            Some(at) => at,
            None => {
                self.0.push((key, make()));
                self.0.len() - 1
            }
        };
        &mut self.0[at].1
    }
    pub fn remove(&mut self, key: &str) -> Option<Val> {
        let at = self.0.iter().position(|(k, _)| k == key)?;
        Some(self.0.remove(at).1)
    }
    pub fn clear(&mut self) {
        self.0.clear();
    }
    pub fn keys(&self) -> impl Iterator<Item = &String> {
        self.0.iter().map(|(k, _)| k)
    }
    pub fn values(&self) -> impl Iterator<Item = &Val> {
        self.0.iter().map(|(_, v)| v)
    }
    pub fn iter(&self) -> core::slice::Iter<'_, (String, Val)> {
        self.0.iter()
    }
    pub fn iter_mut(&mut self) -> core::slice::IterMut<'_, (String, Val)> {
        self.0.iter_mut()
    }
    pub fn retain(&mut self, mut f: impl FnMut(&String, &mut Val) -> bool) {
        self.0.retain_mut(|(k, v)| f(k, v));
    }
    pub fn sort_by<F: FnMut(&(String, Val), &(String, Val)) -> core::cmp::Ordering>(&mut self, f: F) {
        self.0.sort_by(f);
    }
    /// Field names in output order: requested projection first, then the rest
    /// alphabetically (the order the map this replaced produced).
    pub fn ordered_keys(&self, preferred: &[String]) -> Vec<String> {
        let mut keys: Vec<String> = Vec::with_capacity(self.len());
        for k in preferred {
            if self.contains_key(k) && !keys.iter().any(|x| x == k) {
                keys.push(k.clone());
            }
        }
        let mut rest: Vec<&String> = self.keys().filter(|k| !keys.iter().any(|x| x == *k)).collect();
        rest.sort_unstable();
        keys.extend(rest.into_iter().cloned());
        keys
    }
}

impl PartialEq for Obj {
    fn eq(&self, other: &Obj) -> bool {
        self.0 == other.0
    }
}

impl core::ops::Index<&str> for Obj {
    type Output = Val;
    fn index(&self, key: &str) -> &Val {
        match self.get(key) {
            Some(v) => v,
            None => panic!("no field {}", key),
        }
    }
}

impl core::iter::FromIterator<(String, Val)> for Obj {
    fn from_iter<I: IntoIterator<Item = (String, Val)>>(it: I) -> Obj {
        let mut o = Obj::new();
        for (k, v) in it {
            o.insert(k, v);
        }
        o
    }
}

impl<'a> IntoIterator for &'a Obj {
    type Item = &'a (String, Val);
    type IntoIter = core::slice::Iter<'a, (String, Val)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter()
    }
}

impl<'a> IntoIterator for &'a mut Obj {
    type Item = &'a mut (String, Val);
    type IntoIter = core::slice::IterMut<'a, (String, Val)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.iter_mut()
    }
}

impl IntoIterator for Obj {
    type Item = (String, Val);
    type IntoIter = alloc::vec::IntoIter<(String, Val)>;
    fn into_iter(self) -> Self::IntoIter {
        self.0.into_iter()
    }
}

/// A string produced by the parser: a slice of the parse arena, or an owned
/// `String` when escapes forced a rebuild.
pub enum Key<'a> {
    Borrowed(&'a str),
    Owned(String),
}

impl Key<'_> {
    #[inline]
    pub fn into_string(self) -> String {
        match self {
            Key::Borrowed(s) => String::from(s),
            Key::Owned(s) => s,
        }
    }
}

/// Bump arena for one document parse.
///
/// Every small heap block costs ~100 ns on this allocator, and a document needs
/// one per field name — more than the parsing itself. The arena hands out
/// sub-slices of a single `Vec`, and `parse` copies what escapes before the
/// buffer is dropped.
pub struct Arena {
    buf: Vec<u8>,
    used: usize,
}

impl Arena {
    pub fn new(hint: usize) -> Arena {
        Arena { buf: Vec::with_capacity(hint.max(256)), used: 0 }
    }

    /// Reserve `len` bytes and copy `src` into them.
    fn alloc_str(&mut self, src: &[u8]) -> &str {
        let len = src.len();
        if self.used + len > self.buf.len() {
            self.buf.resize((self.used + len).max(self.buf.len() * 2), 0);
        }
        let at = self.used;
        self.buf[at..at + len].copy_from_slice(src);
        self.used += len;
        // SAFETY: `src` is valid UTF-8 and the bytes were just copied.
        unsafe { core::str::from_utf8_unchecked(&self.buf[at..at + len]) }
    }
}

/// The unified JSON value used by every layer of the tool.
#[derive(Clone, Debug, PartialEq)]
pub enum Val {
    Null,
    Bool(bool),
    Num(f64),
    Str(String),
    Arr(Vec<Val>),
    Obj(Obj),
}

impl Val {
    /// `Val` from any `&str`.
    pub fn str(s: &str) -> Val {
        Val::Str(String::from(s))
    }

    /// `Val` from any integer.
    pub fn int(n: i64) -> Val {
        Val::Num(n as f64)
    }

    /// Empty object.
    pub fn obj() -> Val {
        Val::Obj(Obj::new())
    }

    /// Build an object from field/value pairs.
    pub fn object(pairs: Vec<(&str, Val)>) -> Val {
        let mut m = Obj::new();
        for (k, v) in pairs {
            m.insert(String::from(k), v);
        }
        Val::Obj(m)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Val::Null)
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Val::Str(s) => Some(s),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Val::Num(n) => Some(*n),
            _ => None,
        }
    }

    /// Numeric value for arithmetic, decoding a numeric *string* too.
    ///
    /// `as_f64` deliberately refuses strings, but a column read with `--raw`
    /// holds "30" rather than 30. Using `as_f64` there made `$inc` treat the
    /// cell as absent and reset it to `0 + delta`, silently destroying the
    /// column. Booleans are not numbers here: `true + 1` is not meaningful and
    /// would only mask a wrong assumption.
    pub fn numeric_value(&self) -> Option<f64> {
        match self {
            Val::Num(n) => Some(*n),
            Val::Str(s) => parse_f64(s.trim()),
            _ => None,
        }
    }

    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Val::Num(n) => Some(*n as i64),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Val::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_arr(&self) -> Option<&Vec<Val>> {
        match self {
            Val::Arr(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_obj(&self) -> Option<&Obj> {
        match self {
            Val::Obj(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_obj_mut(&mut self) -> Option<&mut Obj> {
        match self {
            Val::Obj(o) => Some(o),
            _ => None,
        }
    }

    /// MongoDB-style type name (`"number"`, `"string"`, `"bool"`, `"array"`,
    /// `"object"`, `"null"`, `"undefined"`).
    pub fn type_name(&self) -> &'static str {
        match self {
            Val::Null => "null",
            Val::Bool(_) => "bool",
            Val::Num(_) => "number",
            Val::Str(_) => "string",
            Val::Arr(_) => "array",
            Val::Obj(_) => "object",
        }
    }

    /// Truthiness used by `$cond` / `$and` / `$or`: false/0/null/empty are falsy.
    pub fn truthy(&self) -> bool {
        match self {
            Val::Null => false,
            Val::Bool(b) => *b,
            Val::Num(n) => *n != 0.0 && !n.is_nan(),
            Val::Str(s) => !s.is_empty(),
            Val::Arr(a) => !a.is_empty(),
            Val::Obj(o) => !o.is_empty(),
        }
    }

    /// Compact serialization helper.
    pub fn to_json(&self) -> String {
        serialize(self)
    }

    /// Pretty (2-space indented) serialization helper.
    pub fn to_json_pretty(&self) -> String {
        serialize_pretty(self, 0)
    }
}

// ---------------------------------------------------------------------------
// Parsing
// ---------------------------------------------------------------------------

/// Parse strict or relaxed JSON.
pub fn parse(text: &str) -> Result<Val, String> {
    let mut arena = Arena::new(text.len());
    let mut p = Parser { s: text.as_bytes(), i: 0, arena: &mut arena as *mut Arena };
    p.skip_ws();
    let v = p.parse_value()?;
    p.skip_ws();
    if p.i < p.s.len() {
        return Err(p.err("trailing characters after JSON value"));
    }
    Ok(v)
}

/// Parse a JSON document, returning a helpful error string on failure.
pub fn parse_labeled(text: &str, label: &str) -> Result<Val, String> {
    parse(text).map_err(|e| alloc::format!("{}: {}", label, e))
}

struct Parser<'a> {
    s: &'a [u8],
    i: usize,
    arena: *mut Arena,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &str) -> String {
        let mut out = String::from("invalid JSON at byte ");
        sys::push_u64(&mut out, self.i as u64);
        out.push_str(": ");
        out.push_str(msg);
        out
    }

    fn peek(&self) -> Option<u8> {
        self.s.get(self.i).copied()
    }

    fn bump(&mut self) -> Option<u8> {
        let c = self.peek();
        if c.is_some() {
            self.i += 1;
        }
        c
    }

    fn skip_ws(&mut self) {
        while let Some(c) = self.peek() {
            if c == b' ' || c == b'\t' || c == b'\n' || c == b'\r' {
                self.i += 1;
            } else if c == b'/' && self.s.get(self.i + 1) == Some(&b'/') {
                // tolerate // line comments (relaxed mode convenience)
                while let Some(c) = self.peek() {
                    self.i += 1;
                    if c == b'\n' {
                        break;
                    }
                }
            } else if c == b'#' {
                while let Some(c) = self.peek() {
                    self.i += 1;
                    if c == b'\n' {
                        break;
                    }
                }
            } else {
                break;
            }
        }
    }

    fn parse_value(&mut self) -> Result<Val, String> {
        match self.peek() {
            None => Err(self.err("unexpected end of input")),
            Some(b'{') => self.parse_object(),
            Some(b'[') => self.parse_array(),
            Some(b'"') | Some(b'\'') => Ok(Val::Str(
                // Value strings are copied out: they outlive the arena.
                self.parse_string()?.into_string()
            )),
            Some(b't') | Some(b'T') => self.parse_literal("true", Val::Bool(true)),
            Some(b'f') | Some(b'F') => self.parse_literal("false", Val::Bool(false)),
            Some(b'n') | Some(b'N') => self.parse_null(),
            Some(c) if c == b'-' || c == b'+' || c == b'.' || c.is_ascii_digit() => self.parse_number(),
            Some(_) => {
                // Bare word: relaxed mode treats it as a string.
                let word = self.parse_bare_word();
                if word.is_empty() {
                    return Err(self.err("unexpected character"));
                }
                Ok(Val::Str(word))
            }
        }
    }

    fn parse_literal(&mut self, word: &str, val: Val) -> Result<Val, String> {
        let start = self.i;
        for expected in word.bytes() {
            match self.bump() {
                Some(c) if c.eq_ignore_ascii_case(&expected) => {}
                _ => {
                    self.i = start;
                    let bare = self.parse_bare_word();
                    if bare.is_empty() {
                        return Err(self.err("invalid literal"));
                    }
                    return Ok(Val::Str(bare));
                }
            }
        }
        Ok(val)
    }

    fn parse_null(&mut self) -> Result<Val, String> {
        let start = self.i;
        for expected in b"null" {
            match self.bump() {
                Some(c) if c.eq_ignore_ascii_case(&expected) => {}
                _ => {
                    self.i = start;
                    let bare = self.parse_bare_word();
                    if bare.is_empty() {
                        return Err(self.err("invalid literal"));
                    }
                    return Ok(Val::Str(bare));
                }
            }
        }
        Ok(Val::Null)
    }

    fn parse_bare_word(&mut self) -> String {
        let start = self.i;
        while let Some(c) = self.peek() {
            if c.is_ascii_alphanumeric() || c == b'_' || c == b'$' || c == b'-' || c == b'.' || c == b'+' {
                self.i += 1;
            } else if c >= 0x80 {
                // pass multi-byte UTF-8 through untouched
                self.i += 1;
            } else {
                break;
            }
        }
        String::from_utf8_lossy(&self.s[start..self.i]).into_owned()
    }

    fn parse_number(&mut self) -> Result<Val, String> {
        let start = self.i;
        if matches!(self.peek(), Some(b'+') | Some(b'-')) {
            self.i += 1;
        }
        let mut seen_dot = false;
        let mut seen_exp = false;
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => self.i += 1,
                b'.' if !seen_dot && !seen_exp => {
                    seen_dot = true;
                    self.i += 1;
                }
                b'e' | b'E' if !seen_exp => {
                    seen_exp = true;
                    self.i += 1;
                    if matches!(self.peek(), Some(b'+') | Some(b'-')) {
                        self.i += 1;
                    }
                }
                _ => break,
            }
        }
        let raw = &self.s[start..self.i];
        let text = core::str::from_utf8(raw).unwrap_or("0");
        match parse_f64(text) {
            Some(n) => Ok(Val::Num(n)),
            None => Err(self.err("invalid number")),
        }
    }

    fn parse_object(&mut self) -> Result<Val, String> {
        self.bump(); // {
        let mut map: Obj = Obj::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => return Err(self.err("unterminated object")),
                Some(b'}') => {
                    self.bump();
                    return Ok(Val::Obj(map));
                }
                _ => {}
            }
            let key = match self.peek() {
                Some(b'"') | Some(b'\'') => self.parse_string()?.into_string(),
                _ => {
                    let w = self.parse_bare_word();
                    if w.is_empty() {
                        return Err(self.err("expected object key"));
                    }
                    // `1` or `true` used as a key still works as text.
                    let t = w.trim();
                    if t.len() == w.len() { w } else { String::from(t) }
                }
            };
            self.skip_ws();
            match self.peek() {
                Some(b':') => {
                    self.bump();
                }
                Some(b'=') => {
                    self.bump();
                    if self.peek() == Some(b'>') || self.peek() == Some(b'=') {
                        self.bump();
                    }
                }
                _ => return Err(self.err("expected ':' after object key")),
            }
            self.skip_ws();
            let val = self.parse_value()?;
            map.insert(key, val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.bump();
                }
                Some(b'}') => {
                    self.bump();
                    return Ok(Val::Obj(map));
                }
                _ => return Err(self.err("expected ',' or '}' in object")),
            }
        }
    }

    fn parse_array(&mut self) -> Result<Val, String> {
        self.bump(); // [
        let mut items = Vec::new();
        loop {
            self.skip_ws();
            match self.peek() {
                None => return Err(self.err("unterminated array")),
                Some(b']') => {
                    self.bump();
                    return Ok(Val::Arr(items));
                }
                _ => {}
            }
            let val = self.parse_value()?;
            items.push(val);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.bump();
                }
                Some(b']') => {
                    self.bump();
                    return Ok(Val::Arr(items));
                }
                _ => return Err(self.err("expected ',' or ']' in array")),
            }
        }
    }

    fn parse_string(&mut self) -> Result<Key<'static>, String> {
        let quote = self.bump().unwrap_or(b'"');
        let bytes = self.s;
        let start = self.i;
        let mut i = start;
        // Fast path: scan to the closing quote; anything without escapes or
        // multibyte characters becomes a single copy + single allocation.
        while i < bytes.len() {
            let c = bytes[i];
            if c == quote {
                let raw = &bytes[start..i];
                let text = match core::str::from_utf8(raw) {
                    Ok(t) => t,
                    Err(_) => return Err(self.err("invalid UTF-8 in string")),
                };
                self.i = i + 1;
                // One bump allocation for the whole document instead of a heap
                // block per field (see `Arena`).
                let slot = unsafe { &mut *self.arena }.alloc_str(text.as_bytes());
                // SAFETY: the arena outlives every value built from this parse
                // (`parse` copies borrowed strings out before it drops it).
                return Ok(Key::Borrowed(unsafe {
                    core::mem::transmute::<&str, &'static str>(slot)
                }));
            }
            if c == b'\\' || c >= 0x80 {
                break;
            }
            i += 1;
        }
        // Slow path: escapes and/or multi-byte UTF-8. Keep the prefix already
        // scanned, then fall back to byte-wise decoding.
        self.i = i;
        let mut out = String::from_utf8_lossy(&bytes[start..i]).into_owned();
        loop {
            let c = match self.bump() {
                Some(c) => c,
                None => return Err(self.err("unterminated string")),
            };
            if c == quote {
                return Ok(Key::Owned(out));
            }
            if c == b'\\' {
                let esc = match self.bump() {
                    Some(e) => e,
                    None => return Err(self.err("unterminated escape")),
                };
                match esc {
                    b'"' => out.push('"'),
                    b'\'' => out.push('\''),
                    b'\\' => out.push('\\'),
                    b'/' => out.push('/'),
                    b'n' => out.push('\n'),
                    b't' => out.push('\t'),
                    b'r' => out.push('\r'),
                    b'b' => out.push('\u{8}'),
                    b'f' => out.push('\u{c}'),
                    b'u' => {
                        let cp = self.read_hex4()?;
                        if (0xD800..0xDC00).contains(&cp) {
                            // high surrogate — expect a matching low surrogate
                            let mut low = 0u32;
                            if self.peek() == Some(b'\\') && self.s.get(self.i + 1) == Some(&b'u') {
                                self.i += 2;
                                low = self.read_hex4()?;
                            }
                            let combined = if (0xDC00..0xE000).contains(&low) {
                                0x10000 + ((cp - 0xD800) << 10) + (low - 0xDC00)
                            } else {
                                0xFFFD
                            };
                            out.push(char::from_u32(combined).unwrap_or('\u{FFFD}'));
                        } else {
                            out.push(char::from_u32(cp).unwrap_or('\u{FFFD}'));
                        }
                    }
                    b'0' => out.push('\0'),
                    other => {
                        // Unknown escape: keep the escaped char literally.
                        out.push(other as char);
                    }
                }
                continue;
            }
            if c < 0x80 {
                out.push(c as char);
            } else {
                // Re-decode the multi-byte UTF-8 sequence.
                let start = self.i - 1;
                let len = utf8_len(c);
                let end = (start + len).min(self.s.len());
                self.i = end;
                out.push_str(&String::from_utf8_lossy(&self.s[start..end]));
            }
        }
    }

    fn read_hex4(&mut self) -> Result<u32, String> {
        let mut v: u32 = 0;
        for _ in 0..4 {
            let c = self.bump().ok_or_else(|| self.err("truncated \\u escape"))?;
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => return Err(self.err("invalid \\u escape")),
            };
            v = (v << 4) | d as u32;
        }
        Ok(v)
    }
}

fn utf8_len(first: u8) -> usize {
    if first < 0x80 {
        1
    } else if first < 0xE0 {
        2
    } else if first < 0xF0 {
        3
    } else {
        4
    }
}

/// Locale-independent `f64` parser used by the JSON layer, CSV type coercion
/// and the update operators (mirrors what `str::parse::<f64>` accepts).
pub fn parse_f64(s: &str) -> Option<f64> {
    let b = s.as_bytes();
    if b.is_empty() {
        return None;
    }
    let mut i = 0usize;
    let mut neg = false;
    match b[i] {
        b'-' => {
            neg = true;
            i += 1;
        }
        b'+' => i += 1,
        _ => {}
    }
    // A u128 mantissa holds 38 digits exactly, so a single correctly-rounded
    // int->f64 conversion covers every integer a JSON document realistically
    // carries (u64's 19-digit cap double-rounded 1.2345678901234568e20 into
    // 1.2345678901234567e20). Digits past the cap still carry magnitude via
    // `extra_exp` (dropping them silently turned 10^20 into 10^18).
    let mut mant: u128 = 0;
    let mut digits = 0usize;
    let mut any = false;
    let mut extra_exp = 0i32;
    while i < b.len() && b[i].is_ascii_digit() {
        any = true;
        if digits < 38 {
            mant = mant * 10 + (b[i] - b'0') as u128;
            digits += 1;
        } else {
            extra_exp += 1;
        }
        i += 1;
    }
    let mut frac_scale = 1.0f64;
    if i < b.len() && b[i] == b'.' {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            any = true;
            if digits < 38 {
                mant = mant * 10 + (b[i] - b'0') as u128;
                digits += 1;
                frac_scale *= 10.0;
            }
            i += 1;
        }
    }
    if !any {
        return None;
    }
    let mut value = mant as f64 / frac_scale;
    for _ in 0..extra_exp {
        value *= 10.0;
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        let mut exp_neg = false;
        match b.get(i) {
            Some(b'-') => {
                exp_neg = true;
                i += 1;
            }
            Some(b'+') => i += 1,
            _ => {}
        }
        let mut exp: i32 = 0;
        let mut exp_digits = 0;
        while i < b.len() && b[i].is_ascii_digit() {
            if exp < 100_000 {
                exp = exp * 10 + (b[i] - b'0') as i32;
            }
            exp_digits += 1;
            i += 1;
        }
        if exp_digits == 0 {
            return None;
        }
        if exp_neg {
            exp = -exp;
        }
        value *= pow10(exp);
    }
    if i != b.len() {
        return None;
    }
    Some(if neg { -value } else { value })
}

fn pow10(exp: i32) -> f64 {
    let mut result = 1.0f64;
    let mut base = 10.0f64;
    let mut e = exp.unsigned_abs();
    while e > 0 {
        if e & 1 == 1 {
            result *= base;
        }
        base *= base;
        e >>= 1;
    }
    if exp < 0 {
        1.0 / result
    } else {
        result
    }
}

// ---------------------------------------------------------------------------
// Serialization
// ---------------------------------------------------------------------------

/// Field order to prefer per object, as recorded while decoding a table.
///
/// Documents store keys in a `BTreeMap` (alphabetical) so lookups stay O(log n);
/// the original column order is kept here so CLI output matches the file.
static OUTPUT_ORDER: crate::sys::GlobalSlot<Vec<String>> = crate::sys::GlobalSlot::new(Vec::new());

/// Record the file's field order for subsequent [`serialize_ordered`] calls.
pub fn set_output_order(order: Vec<String>) {
    crate::sys::with_slot(&OUTPUT_ORDER, |slot| *slot = order);
}

fn ordered_keys(map: &Obj) -> Vec<String> {
    let preferred = crate::sys::with_slot(&OUTPUT_ORDER, |slot| slot.clone());
    map.ordered_keys(&preferred)
}

/// Compact JSON serialization (no whitespace).
pub fn serialize(v: &Val) -> String {
    let mut out = String::new();
    write_value(&mut out, v);
    out
}

/// Compact serialization that respects the field order recorded by
/// [`set_output_order`] (falls back to alphabetical order).
pub fn serialize_ordered(v: &Val) -> String {
    let mut out = String::new();
    write_ordered(&mut out, v);
    out
}

/// Pretty serialization that respects the recorded field order.
pub fn serialize_pretty_ordered(v: &Val, indent: usize) -> String {
    let mut out = String::new();
    write_pretty_ordered(&mut out, v, indent);
    out
}

fn write_pretty_ordered(out: &mut String, v: &Val, indent: usize) {
    match v {
        Val::Arr(items) if !items.is_empty() => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                push_indent(out, indent + 2);
                write_pretty_ordered(out, item, indent + 2);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push(']');
        }
        Val::Obj(map) if !map.is_empty() => {
            let keys = ordered_keys(map);
            out.push_str("{\n");
            for (i, k) in keys.iter().enumerate() {
                push_indent(out, indent + 2);
                write_string(out, k);
                out.push_str(": ");
                write_pretty_ordered(out, map.get(k).unwrap_or(&Val::Null), indent + 2);
                if i + 1 < keys.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push('}');
        }
        other => write_value(out, other),
    }
}

fn write_ordered(out: &mut String, v: &Val) {
    match v {
        Val::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_ordered(out, item);
            }
            out.push(']');
        }
        Val::Obj(map) => {
            out.push('{');
            for (i, k) in ordered_keys(map).iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(out, k);
                out.push(':');
                write_ordered(out, map.get(k).unwrap_or(&Val::Null));
            }
            out.push('}');
        }
        other => write_value(out, other),
    }
}

/// Serialize using an explicit key order: top-level keys are taken from
/// `order`, nested objects keep their own (recorded) order.
pub fn serialize_in_order(v: &Val, order: &[String]) -> String {
    let mut out = String::new();
    write_top_ordered(&mut out, v, order);
    out
}

/// Pretty variant of [`serialize_in_order`].
pub fn serialize_pretty_in_order(v: &Val, order: &[String], indent: usize) -> String {
    let mut out = String::new();
    write_top_pretty_ordered(&mut out, v, order, indent);
    out
}

fn write_top_ordered(out: &mut String, v: &Val, order: &[String]) {
    match v {
        Val::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_top_ordered(out, item, order);
            }
            out.push(']');
        }
        Val::Obj(map) => {
            out.push('{');
            for (i, k) in map.ordered_keys(order).iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(out, k);
                out.push(':');
                write_ordered(out, map.get(k).unwrap_or(&Val::Null));
            }
            out.push('}');
        }
        other => write_value(out, other),
    }
}

fn write_top_pretty_ordered(out: &mut String, v: &Val, order: &[String], indent: usize) {
    match v {
        Val::Arr(items) if !items.is_empty() => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                push_indent(out, indent + 2);
                write_top_pretty_ordered(out, item, order, indent + 2);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push(']');
        }
        Val::Obj(map) if !map.is_empty() => {
            let keys = map.ordered_keys(order);
            out.push_str("{\n");
            for (i, k) in keys.iter().enumerate() {
                push_indent(out, indent + 2);
                write_string(out, k);
                out.push_str(": ");
                write_pretty_ordered(out, map.get(k).unwrap_or(&Val::Null), indent + 2);
                if i + 1 < keys.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push('}');
        }
        other => write_value(out, other),
    }
}

/// Pretty JSON serialization with two-space indentation.
pub fn serialize_pretty(v: &Val, indent: usize) -> String {
    let mut out = String::new();
    write_pretty(&mut out, v, indent);
    out
}

fn write_value(out: &mut String, v: &Val) {
    match v {
        Val::Null => out.push_str("null"),
        Val::Bool(true) => out.push_str("true"),
        Val::Bool(false) => out.push_str("false"),
        Val::Num(n) => write_number(out, *n),
        Val::Str(s) => write_string(out, s),
        Val::Arr(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(out, item);
            }
            out.push(']');
        }
        Val::Obj(map) => {
            out.push('{');
            // Alphabetical, matching the ordered map this replaced, so output
            // stays byte-identical to earlier versions.
            let mut order: Vec<&str> = map.keys().map(|k| k.as_str()).collect();
            order.sort_unstable();
            for (i, k) in order.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(out, k);
                out.push(':');
                write_value(out, map.get(k).unwrap_or(&Val::Null));
            }
            out.push('}');
        }
    }
}

fn write_pretty(out: &mut String, v: &Val, indent: usize) {
    match v {
        Val::Arr(items) if !items.is_empty() => {
            out.push_str("[\n");
            for (i, item) in items.iter().enumerate() {
                push_indent(out, indent + 2);
                write_pretty(out, item, indent + 2);
                if i + 1 < items.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push(']');
        }
        Val::Obj(map) if !map.is_empty() => {
            out.push_str("{\n");
            for (i, (k, val)) in map.iter().enumerate() {
                push_indent(out, indent + 2);
                write_string(out, k);
                out.push_str(": ");
                write_pretty(out, val, indent + 2);
                if i + 1 < map.len() {
                    out.push(',');
                }
                out.push('\n');
            }
            push_indent(out, indent);
            out.push('}');
        }
        other => write_value(out, other),
    }
}

fn push_indent(out: &mut String, n: usize) {
    for _ in 0..n {
        out.push(' ');
    }
}

/// Print a number the way JavaScript/MongoDB shells do: integers stay integers,
/// everything else round-trips through `f64`.
pub fn write_number(out: &mut String, n: f64) {
    if !n.is_finite() {
        out.push_str("null");
        return;
    }
    if n == 0.0 {
        out.push('0');
        return;
    }
    if trunc_f64(n) == n && abs_f64(n) < 1e15 {
        push_i64_text(out, n as i64);
        return;
    }
    // Fixed notation for everyday magnitudes, scientific for extremes.
    let abs = abs_f64(n);
    if abs >= 1e-7 && abs < 1e21 {
        let mut buf = FmtBuf::new();
        buf.fixed(n, 15);
        out.push_str(buf.as_str());
    } else {
        let mut buf = FmtBuf::new();
        buf.scientific(n);
        out.push_str(buf.as_str());
    }
}

fn push_i64_text(out: &mut String, mut n: i64) {
    if n < 0 {
        out.push('-');
        n = -n;
    }
    let mut buf = [0u8; 20];
    let mut i = buf.len();
    loop {
        i -= 1;
        buf[i] = b'0' + (n % 10) as u8;
        n /= 10;
        if n == 0 {
            break;
        }
    }
    out.push_str(core::str::from_utf8(&buf[i..]).unwrap_or("0"));
}

/// Small scratch buffer that emulates `format!("{:.*}", digits, x)` without
/// pulling in the `format_args!` machinery (saves ~15 KB in the binary).
/// `pub(crate)`: `schema` formats its table through this too, so the binary
/// pays for float rendering exactly once.
pub(crate) struct FmtBuf {
    buf: [u8; 48],
    len: usize,
}

impl FmtBuf {
    pub(crate) fn new() -> Self {
        FmtBuf { buf: [0; 48], len: 0 }
    }

    pub(crate) fn as_str(&self) -> &str {
        core::str::from_utf8(&self.buf[..self.len]).unwrap_or("0")
    }

    fn push(&mut self, c: u8) {
        if self.len < self.buf.len() {
            self.buf[self.len] = c;
            self.len += 1;
        }
    }

    fn push_uint(&mut self, mut n: u64) {
        let mut digits = [0u8; 20];
        let mut i = digits.len();
        loop {
            i -= 1;
            digits[i] = b'0' + (n % 10) as u8;
            n /= 10;
            if n == 0 {
                break;
            }
        }
        for &d in &digits[i..] {
            self.push(d);
        }
    }

    /// Fixed-point rendering with up to `frac_digits` decimals (trailing zeros
    /// trimmed) — equivalent to `format!("{:.p$}", x)` with trimming.
    pub(crate) fn fixed(&mut self, x: f64, frac_digits: usize) {
        if x < 0.0 {
            self.push(b'-');
        }
        let abs = abs_f64(x);
        let mut int_part = trunc_f64(abs);
        let frac = abs - int_part;
        // Round to the requested precision.
        let scale = pow10_u64(frac_digits as u32);
        let mut scaled_frac = round_f64(frac * scale as f64) as u64;
        if scaled_frac >= scale {
            scaled_frac = 0;
            int_part += 1.0;
        }
        if int_part >= 1e18 {
            // Fall back to scientific for very large magnitudes.
            self.scientific(if x < 0.0 { -abs } else { abs });
            return;
        }
        self.push_uint(int_part as u64);
        // Trim trailing zeros of the fractional part.
        let mut digits: [u8; 20] = [0; 20];
        let mut n = scaled_frac;
        let mut count = frac_digits;
        while count > 0 {
            digits[count - 1] = b'0' + (n % 10) as u8;
            n /= 10;
            count -= 1;
        }
        let mut end = frac_digits;
        while end > 0 && digits[end - 1] == b'0' {
            end -= 1;
        }
        if end > 0 {
            self.push(b'.');
            for &d in &digits[..end] {
                self.push(d);
            }
        }
    }

    /// Scientific rendering like `1.234e18` (used for |x| outside the fixed range).
    pub(crate) fn scientific(&mut self, x: f64) {
        if x == 0.0 {
            self.push(b'0');
            return;
        }
        let mut exp: i32 = 0;
        let mut m = x;
        while abs_f64(m) >= 10.0 {
            m /= 10.0;
            exp += 1;
        }
        while abs_f64(m) < 1.0 {
            m *= 10.0;
            exp -= 1;
        }
        self.fixed(m, 6);
        self.push(b'e');
        if exp >= 0 {
            self.push(b'+');
        }
        self.push_uint(exp.unsigned_abs() as u64);
    }
}

/// `f64::trunc` without std's intrinsic plumbing.
fn trunc_f64(x: f64) -> f64 {
    if x == 0.0 || !x.is_finite() {
        return x;
    }
    if x > -1.0 && x < 1.0 {
        return 0.0;
    }
    // 2^52 is the largest exponent with a fractional part.
    let bounded = if abs_f64(x) >= 4503599627370496.0 {
        x
    } else {
        // Truncate toward zero using integer conversion of the absolute value.
        let a = abs_f64(x);
        let truncated = (a as u64) as f64;
        if x < 0.0 { -truncated } else { truncated }
    };
    bounded
}

fn abs_f64(x: f64) -> f64 {
    if x < 0.0 {
        -x
    } else {
        x
    }
}

fn round_f64(x: f64) -> f64 {
    if x >= 0.0 {
        trunc_f64(x + 0.5)
    } else {
        trunc_f64(x - 0.5)
    }
}

fn pow10_u64(exp: u32) -> u64 {
    let mut v = 1u64;
    for _ in 0..exp {
        v = v.wrapping_mul(10);
    }
    v
}

/// JSON string escaping.
pub fn write_string(out: &mut String, s: &str) {
    out.push('"');
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str("\\u");
                let n = c as u32;
                for shift in [12, 8, 4, 0] {
                    let d = (n >> shift) & 0xF;
                    out.push(core::char::from_digit(d, 16).unwrap_or('0'));
                }
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// Every JSON CLI argument may start with `@` to load the payload from a file.
pub fn load_arg(arg: &str) -> Result<Val, String> {
    if let Some(path) = arg.strip_prefix('@') {
        let bytes = sys::read_file(path).map_err(|e| alloc::format!("{} ({}): {}", "cannot read JSON file", path, e))?;
        let text = String::from_utf8_lossy(&bytes);
        parse_labeled(&text, path)
    } else {
        parse(arg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_strict_json() {
        let v = parse(r#"{"a":1,"b":[true,null,"x"],"c":{"d":-2.5}}"#).unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj.get("a").unwrap().as_f64(), Some(1.0));
        assert_eq!(obj.get("b").unwrap().as_arr().unwrap().len(), 3);
        assert_eq!(obj["c"].as_obj().unwrap()["d"].as_f64(), Some(-2.5));
    }

    #[test]
    fn parses_relaxed_json() {
        let v = parse("{status: 'ACTIVE', age: {$gte: 18}, tags:['a', 'b',],}").unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["status"].as_str(), Some("ACTIVE"));
        assert_eq!(obj["age"].as_obj().unwrap()["$gte"].as_f64(), Some(18.0));
        assert_eq!(obj["tags"].as_arr().unwrap().len(), 2);
    }

    #[test]
    fn parses_bare_words_and_escapes() {
        let v = parse("{status: ACTIVE, quote: 'it\\'s here'}").unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["status"].as_str(), Some("ACTIVE"));
        assert_eq!(obj["quote"].as_str(), Some("it's here"));
    }

    #[test]
    fn round_trips_numbers() {
        assert_eq!(Val::Num(3.0).to_json(), "3");
        assert_eq!(Val::Num(-0.5).to_json(), "-0.5");
        assert_eq!(Val::Num(1.25).to_json(), "1.25");
        assert_eq!(Val::Num(1234.5).to_json(), "1234.5");
        assert_eq!(Val::Num(1e21).to_json(), "1e+21");
        assert_eq!(parse("0.0000001").unwrap(), Val::Num(1e-7));
    }

    #[test]
    fn serializes_strings_escaping_quotes() {
        let v = Val::object(alloc::vec![("name", Val::str("Doe, \"John\""))]);
        assert_eq!(v.to_json(), r#"{"name":"Doe, \"John\""}"#);
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse("{\"a\": }").is_err());
        assert!(parse("[1,2").is_err());
        assert!(parse("{\"a\":1} extra").is_err());
    }

    #[test]
    fn parses_unicode_and_surrogates() {
        let v = parse(r#""\u00e9 \ud83d\ude00""#).unwrap();
        assert_eq!(v.as_str(), Some("é 😀"));
    }

    #[test]
    fn parses_at_file_payload() {
        // Uses the workspace temp file only in tests via the disk API.
        let path = std::env::temp_dir().join("mosql-file-json-arg.json");
        std::fs::write(&path, "{\"from\":\"file\"}").unwrap();
        let arg = alloc::format!("@{}", path.display());
        let v = load_arg(&arg).unwrap();
        assert_eq!(v.as_obj().unwrap()["from"].as_str(), Some("file"));
        let _ = std::fs::remove_file(&path);
    }
}
