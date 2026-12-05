//! A tiny, dependency-free JSON value model.
//!
//! The JavaScript implementation works on plain JS values, which gives it two
//! properties that matter for SQL parity:
//!
//! * object keys keep **insertion order** (`INSERT INTO t (a, b)` must not become `(b, a)`),
//! * numbers are IEEE-754 doubles whose `String()` form is used verbatim in SQL.
//!
//! `Value` reproduces both. It also carries a `Date` variant so the Rust API can
//! express the `new Date()` values the JS builder accepts from user code.

use crate::error::Result;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Object {
    pub entries: Vec<(String, Value)>,
}

impl Object {
    pub fn new() -> Self {
        Object {
            entries: Vec::new(),
        }
    }

    pub fn get(&self, key: &str) -> Option<&Value> {
        self.entries.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn get_mut(&mut self, key: &str) -> Option<&mut Value> {
        self.entries
            .iter_mut()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
    }

    /// Remove a key, preserving the position of the others.
    pub fn remove(&mut self, key: &str) -> Option<Value> {
        let idx = self.entries.iter().position(|(k, _)| k == key)?;
        Some(self.entries.remove(idx).1)
    }

    /// Insert or replace, keeping the original position (JS object semantics).
    pub fn set(&mut self, key: impl Into<String>, value: Value) {
        let key = key.into();
        if let Some(slot) = self.entries.iter_mut().find(|(k, _)| *k == key) {
            slot.1 = value;
        } else {
            self.entries.push((key, value));
        }
    }

    pub fn iter(&self) -> core::slice::Iter<'_, (String, Value)> {
        self.entries.iter()
    }

    pub fn keys(&self) -> impl Iterator<Item = &str> {
        self.entries.iter().map(|(k, _)| k.as_str())
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn first(&self) -> Option<&(String, Value)> {
        self.entries.first()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Array(Vec<Value>),
    Object(Object),
    /// ISO-8601 instant, e.g. `"2024-01-02T03:04:05.000Z"`.
    Date(String),
}

impl Value {
    pub fn object() -> Value {
        Value::Object(Object::new())
    }

    pub fn str(s: impl Into<String>) -> Value {
        Value::Str(s.into())
    }

    /// JS `obj[key]` — only plain objects are indexable.
    pub fn get(&self, key: &str) -> Option<&Value> {
        match self {
            Value::Object(o) => o.get(key),
            _ => None,
        }
    }

    pub fn as_object(&self) -> Option<&Object> {
        match self {
            Value::Object(o) => Some(o),
            _ => None,
        }
    }

    pub fn as_array(&self) -> Option<&Vec<Value>> {
        match self {
            Value::Array(a) => Some(a),
            _ => None,
        }
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Value::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Value::Str(s) => Some(s),
            _ => None,
        }
    }

    /// `isObject` from the JS source: a plain object (not an array, not null).
    pub fn is_object(&self) -> bool {
        matches!(self, Value::Object(_))
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Value::Array(_))
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Value::Null)
    }

    /// `typeof v === 'object'` — true for objects, arrays and null.
    pub fn is_object_like(&self) -> bool {
        matches!(
            self,
            Value::Object(_) | Value::Array(_) | Value::Null | Value::Date(_)
        )
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// JS truthiness.
    pub fn is_truthy(&self) -> bool {
        match self {
            Value::Null => false,
            Value::Bool(b) => *b,
            Value::Int(i) => *i != 0,
            Value::Float(f) => *f != 0.0 && !f.is_nan(),
            Value::Str(s) => !s.is_empty(),
            Value::Array(_) | Value::Object(_) | Value::Date(_) => true,
        }
    }

    /// JS `String(value)` — used by the builder for raw interpolation.
    pub fn to_js_string(&self) -> String {
        match self {
            Value::Null => "null".to_string(),
            Value::Bool(b) => b.to_string(),
            Value::Int(i) => i.to_string(),
            Value::Float(f) => fmt_number(*f),
            Value::Str(s) => s.clone(),
            Value::Date(d) => d.clone(),
            Value::Array(a) => a
                .iter()
                .map(|v| match v {
                    Value::Null => String::new(),
                    other => other.to_js_string(),
                })
                .collect::<Vec<_>>()
                .join(","),
            Value::Object(_) => "[object Object]".to_string(),
        }
    }

    /// `Number(value)` — only the coercions the builder relies on.
    pub fn to_number(&self) -> Option<f64> {
        match self {
            Value::Int(i) => Some(*i as f64),
            Value::Float(f) => Some(*f),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            Value::Null => Some(0.0),
            Value::Str(s) => Some(parse_js_number(s)),
            Value::Array(a) => {
                if a.is_empty() {
                    Some(0.0)
                } else if a.len() == 1 {
                    a[0].to_number()
                } else {
                    Some(f64::NAN)
                }
            }
            Value::Object(_) | Value::Date(_) => Some(f64::NAN),
        }
    }
}

/// `Number(string)` — enough of the spec for `$limit`, `$skip`, `$mod`, ...
fn parse_js_number(s: &str) -> f64 {
    let t = s.trim();
    if t.is_empty() {
        return 0.0;
    }
    let lower = t.to_ascii_lowercase();
    match lower.as_str() {
        "infinity" | "+infinity" => return f64::INFINITY,
        "-infinity" => return f64::NEG_INFINITY,
        _ => {}
    }
    if let Some(hex) = lower.strip_prefix("0x") {
        return i64::from_str_radix(hex, 16)
            .map(|v| v as f64)
            .unwrap_or(f64::NAN);
    }
    t.parse::<f64>().unwrap_or(f64::NAN)
}

/// Format a float exactly like JavaScript's `String(number)`.
///
/// JS switches to exponential notation at `1e21` and below `1e-6`, always keeps a
/// sign on the exponent and never emits a trailing `.0`.
pub fn fmt_number(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_string();
    }
    if x.is_infinite() {
        return if x > 0.0 {
            "Infinity".to_string()
        } else {
            "-Infinity".to_string()
        };
    }
    let a = x.abs();
    if a != 0.0 && !(1e-6..1e21).contains(&a) {
        let s = format!("{:e}", x); // "1e21", "1.5e-7", "-2.5e20"
        let (mantissa, exp) = match s.split_once('e') {
            Some((m, e)) => (m.to_string(), e.parse::<i32>().unwrap_or(0)),
            None => (s, 0),
        };
        let mantissa = match mantissa.strip_suffix(".0") {
            Some(m) => m.to_string(),
            None => mantissa,
        };
        format!("{}e{}{}", mantissa, if exp >= 0 { "+" } else { "" }, exp)
    } else {
        format!("{}", x)
    }
}

// ---------------------------------------------------------------------------
// JSON writing
// ---------------------------------------------------------------------------

/// Write a JSON document, compact, the way `JSON.stringify` writes one.
///
/// The writer is `serde_json`'s; the value it writes is this crate's own.
/// A float is written in JavaScript's form rather than the shortest one that
/// round-trips, because the text ends up inside the SQL this crate
/// generates.
pub fn to_json(value: &Value) -> String {
    crate::json::write(value)
}

// ---------------------------------------------------------------------------
// JSON parsing
// ---------------------------------------------------------------------------

/// Canonical representation of a JavaScript number: integral values inside the
/// safe range become [`Value::Int`], everything else [`Value::Float`]. This
/// matches what `parse_json` produces, so a value read directly from JS
/// behaves identically to the same value parsed from JSON.
///
/// Only the Node-API converter needs it; the wasm build reads JSON instead. It
/// is gated exactly like `node_api`, its only caller, so that a default build
/// neither compiles it nor — on Windows — tries to link a bridge that is not
/// there.
#[cfg(all(not(target_arch = "wasm32"), feature = "napi"))]
pub fn from_f64(x: f64) -> Value {
    if x.is_finite() && crate::float::fract(x) == 0.0 && x.abs() < 9.007_199_254_740_992e15 {
        Value::Int(x as i64)
    } else {
        Value::Float(x)
    }
}

/// Parse a JSON document.
///
/// The scanner is `serde_json`'s. The value it builds is this crate's own:
/// an object keeps the order of its keys, a whole number stays an integer,
/// and a float keeps the double it was written as.
pub fn parse_json(input: &str) -> Result<Value> {
    crate::json::parse(input)
}

/// Parse an ISO-8601 instant into UTC fields.
pub fn parse_iso(s: &str) -> Option<(i32, u32, u32, u32, u32, u32, u32)> {
    let b = s.as_bytes();
    if b.len() < 10 {
        return None;
    }
    let num = |from: usize, to: usize| -> Option<i32> { s.get(from..to)?.parse::<i32>().ok() };
    let mut y = num(0, 4)?;
    let mut mo = num(5, 7)? as u32;
    let mut d = num(8, 10)? as u32;
    let (mut h, mut mi, mut sec, mut ms) = (0u32, 0u32, 0u32, 0u32);
    if b.len() >= 19 && (b[10] == b'T' || b[10] == b' ') {
        h = num(11, 13)? as u32;
        mi = num(14, 16)? as u32;
        sec = num(17, 19)? as u32;
        let mut i = 19;
        if b.get(i) == Some(&b'.') {
            i += 1;
            let start = i;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            let frac = &s[start..i];
            let mut v: u32 = frac.get(..3).unwrap_or("0").parse().unwrap_or(0);
            if frac.len() < 3 {
                for _ in frac.len()..3 {
                    v *= 10;
                }
            }
            ms = v;
        }
        // timezone
        if i < b.len() {
            match b[i] {
                b'Z' | b'z' => {}
                b'+' | b'-' => {
                    let sign = if b[i] == b'-' { -1 } else { 1 };
                    let oh = s
                        .get(i + 1..i + 3)
                        .and_then(|x| x.parse::<i32>().ok())
                        .unwrap_or(0);
                    let om = if b.len() >= i + 6 {
                        s.get(i + 4..i + 6)
                            .and_then(|x| x.parse::<i32>().ok())
                            .unwrap_or(0)
                    } else {
                        0
                    };
                    let offset_min = sign * (oh * 60 + om);
                    let total =
                        h as i64 * 3600 + mi as i64 * 60 + sec as i64 - offset_min as i64 * 60;
                    let days = total.div_euclid(86400);
                    let rem = total.rem_euclid(86400);
                    h = (rem / 3600) as u32;
                    mi = ((rem % 3600) / 60) as u32;
                    sec = (rem % 60) as u32;
                    if days != 0 {
                        let (yy, mm, dd) = shift_days(y, mo, d, days as i32);
                        y = yy;
                        mo = mm;
                        d = dd;
                    }
                }
                _ => {}
            }
        }
    }
    Some((y, mo, d, h, mi, sec, ms))
}

fn shift_days(y: i32, m: u32, d: u32, days: i32) -> (i32, u32, u32) {
    // civil_from_days / days_from_civil (Howard Hinnant's algorithm)
    fn days_from_civil(y: i32, m: u32, d: u32) -> i64 {
        let y = if m <= 2 { y - 1 } else { y } as i64;
        let era = if y >= 0 { y } else { y - 399 } / 400;
        let yoe = y - era * 400;
        let mp = (m as i64 + 9) % 12;
        let doy = (153 * mp + 2) / 5 + d as i64 - 1;
        let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
        era * 146097 + doe - 719468
    }
    fn civil_from_days(z: i64) -> (i32, u32, u32) {
        let z = z + 719468;
        let era = if z >= 0 { z } else { z - 146096 } / 146097;
        let doe = z - era * 146097;
        let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
        let y = yoe + era * 400;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
        let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
        (if m <= 2 { y + 1 } else { y } as i32, m, d)
    }
    civil_from_days(days_from_civil(y, m, d) + days as i64)
}

/// `new Date(...).toISOString()` — normalised to UTC with millisecond precision.
pub fn to_iso_string(date: &str) -> String {
    match parse_iso(date) {
        Some((y, mo, d, h, mi, s, ms)) => format!(
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}.{:03}Z",
            y, mo, d, h, mi, s, ms
        ),
        None => date.to_string(),
    }
}

/// MySQL needs `YYYY-MM-DD HH:MM:SS` in UTC.
pub fn to_mysql_datetime(date: &str) -> String {
    match parse_iso(date) {
        Some((y, mo, d, h, mi, s, _)) => {
            format!("{:04}-{:02}-{:02} {:02}:{:02}:{:02}", y, mo, d, h, mi, s)
        }
        None => date.to_string(),
    }
}
