//! Non-panicking recursive-descent JSON parser and NDJSON writer.
//!
//! SPEC §2 C3 and §6.6: this module never unwraps, never indexes without a
//! bounds check, and caps nesting so hostile input cannot blow the stack.
//! Kept deliberately compact (the whole parser is < 150 lines).

use crate::DbError;

/// A parsed JSON value. Objects keep document order.
#[derive(Debug, Clone, PartialEq)]
pub enum Json {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Arr(Vec<Json>),
    Obj(Vec<(String, Json)>),
}

impl Json {
    pub fn get(&self, key: &str) -> Option<&Json> {
        match self {
            Json::Obj(kv) => kv.iter().find(|(k, _)| k == key).map(|(_, v)| v),
            _ => None,
        }
    }
    /// The object's key/value pairs; empty for non-objects.
    pub fn fields(&self) -> &[(String, Json)] {
        match self {
            Json::Obj(kv) => kv,
            _ => &[],
        }
    }
    pub fn as_i64(&self) -> Option<i64> {
        match *self {
            Json::Int(i) => Some(i),
            Json::Float(f) if f.is_finite() && f == f.trunc() && f.abs() <= i64::MAX as f64 => {
                Some(f as i64)
            }
            _ => None,
        }
    }
    pub fn as_f64(&self) -> Option<f64> {
        match *self {
            Json::Int(i) => Some(i as f64),
            Json::Float(f) => Some(f),
            _ => None,
        }
    }
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Json::Str(s) => Some(s),
            _ => None,
        }
    }
}

const MAX_DEPTH: u8 = 64;

/// Parse one complete JSON value from `bytes`, rejecting trailing data.
pub fn parse(bytes: &[u8]) -> Result<Json, DbError> {
    let mut p = Parser { b: bytes, i: 0 };
    p.ws();
    let v = p.value(0)?;
    p.ws();
    if p.i != bytes.len() {
        return Err(p.err("trailing data"));
    }
    Ok(v)
}

/// Parse every non-blank line as one JSON value (NDJSON).
pub fn parse_ndjson(bytes: &[u8]) -> Result<Vec<Json>, DbError> {
    let mut out = Vec::new();
    for line in bytes.split(|b| *b == b'\n') {
        if line.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        out.push(parse(line)?);
    }
    Ok(out)
}

struct Parser<'a> {
    b: &'a [u8],
    i: usize,
}

impl<'a> Parser<'a> {
    fn err(&self, msg: &str) -> DbError {
        DbError::InvalidFilter(format!("json at byte {}: {}", self.i, msg))
    }
    fn peek(&self) -> Option<u8> {
        self.b.get(self.i).copied()
    }
    fn ws(&mut self) {
        while let Some(c) = self.peek() {
            if matches!(c, b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            } else {
                break;
            }
        }
    }
    fn eat(&mut self, c: u8) -> bool {
        if self.peek() == Some(c) {
            self.i += 1;
            true
        } else {
            false
        }
    }
    fn value(&mut self, depth: u8) -> Result<Json, DbError> {
        if depth > MAX_DEPTH {
            return Err(self.err("nesting too deep"));
        }
        match self.peek() {
            None => Err(self.err("unexpected end")),
            Some(b'{') => self.object(depth),
            Some(b'[') => self.array(depth),
            Some(b'"') => Ok(Json::Str(self.string()?)),
            Some(b't') => self.lit(b"true", Json::Bool(true)),
            Some(b'f') => self.lit(b"false", Json::Bool(false)),
            Some(b'n') => self.lit(b"null", Json::Null),
            Some(c) if c == b'-' || c.is_ascii_digit() => self.number(),
            Some(_) => Err(self.err("unexpected byte")),
        }
    }
    fn lit(&mut self, w: &[u8], v: Json) -> Result<Json, DbError> {
        let end = self.i.saturating_add(w.len());
        match self.b.get(self.i..end) {
            Some(got) if got == w => {
                self.i = end;
                Ok(v)
            }
            _ => Err(self.err("bad literal")),
        }
    }
    fn object(&mut self, depth: u8) -> Result<Json, DbError> {
        self.i += 1;
        let mut kv = Vec::new();
        self.ws();
        if self.eat(b'}') {
            return Ok(Json::Obj(kv));
        }
        loop {
            self.ws();
            if self.peek() != Some(b'"') {
                return Err(self.err("expected object key"));
            }
            let k = self.string()?;
            self.ws();
            if !self.eat(b':') {
                return Err(self.err("expected ':'"));
            }
            self.ws();
            kv.push((k, self.value(depth + 1)?));
            self.ws();
            if self.eat(b',') {
                continue;
            }
            return if self.eat(b'}') { Ok(Json::Obj(kv)) } else { Err(self.err("expected ',' or '}'")) };
        }
    }
    fn array(&mut self, depth: u8) -> Result<Json, DbError> {
        self.i += 1;
        let mut items = Vec::new();
        self.ws();
        if self.eat(b']') {
            return Ok(Json::Arr(items));
        }
        loop {
            self.ws();
            items.push(self.value(depth + 1)?);
            self.ws();
            if self.eat(b',') {
                continue;
            }
            return if self.eat(b']') { Ok(Json::Arr(items)) } else { Err(self.err("expected ',' or ']'")) };
        }
    }
    fn string(&mut self) -> Result<String, DbError> {
        self.i += 1;
        let mut out = String::new();
        loop {
            let start = self.i;
            while let Some(c) = self.peek() {
                if c == b'"' || c == b'\\' || c < 0x20 {
                    break;
                }
                self.i += 1;
            }
            let chunk = self.b.get(start..self.i).ok_or_else(|| self.err("eof in string"))?;
            out.push_str(std::str::from_utf8(chunk).map_err(|_| self.err("invalid utf-8"))?);
            match self.peek() {
                Some(b'"') => {
                    self.i += 1;
                    return Ok(out);
                }
                Some(b'\\') => {
                    self.i += 1;
                    out.push(self.escape()?);
                }
                Some(_) => return Err(self.err("control byte in string")),
                None => return Err(self.err("unterminated string")),
            }
        }
    }
    fn escape(&mut self) -> Result<char, DbError> {
        let e = self.peek().ok_or_else(|| self.err("eof in escape"))?;
        self.i += 1;
        match e {
            b'"' => Ok('"'),
            b'\\' => Ok('\\'),
            b'/' => Ok('/'),
            b'b' => Ok('\u{8}'),
            b'f' => Ok('\u{c}'),
            b'n' => Ok('\n'),
            b'r' => Ok('\r'),
            b't' => Ok('\t'),
            b'u' => {
                let hi = self.hex4()?;
                let cp = if (0xD800..0xDC00).contains(&hi) {
                    if !(self.eat(b'\\') && self.eat(b'u')) {
                        return Err(self.err("lone high surrogate"));
                    }
                    let lo = self.hex4()?;
                    if !(0xDC00..0xE000).contains(&lo) {
                        return Err(self.err("bad low surrogate"));
                    }
                    0x1_0000 + ((hi as u32 - 0xD800) << 10) + (lo as u32 - 0xDC00)
                } else {
                    hi as u32
                };
                char::from_u32(cp).ok_or_else(|| self.err("bad codepoint"))
            }
            _ => Err(self.err("bad escape")),
        }
    }
    fn hex4(&mut self) -> Result<u16, DbError> {
        let mut v: u16 = 0;
        for _ in 0..4 {
            let c = self.peek().ok_or_else(|| self.err("eof in \\u"))?;
            self.i += 1;
            let d = match c {
                b'0'..=b'9' => c - b'0',
                b'a'..=b'f' => c - b'a' + 10,
                b'A'..=b'F' => c - b'A' + 10,
                _ => return Err(self.err("bad hex digit")),
            };
            v = (v << 4) | d as u16;
        }
        Ok(v)
    }
    fn number(&mut self) -> Result<Json, DbError> {
        let start = self.i;
        let _ = self.eat(b'-');
        let mut is_float = false;
        let mut digits = 0usize;
        while let Some(c) = self.peek() {
            match c {
                b'0'..=b'9' => {
                    digits += 1;
                    self.i += 1;
                }
                b'.' | b'e' | b'E' | b'+' | b'-' => {
                    is_float = true;
                    self.i += 1;
                }
                _ => break,
            }
        }
        if digits == 0 {
            return Err(self.err("expected digits"));
        }
        let tok = self.b.get(start..self.i).ok_or_else(|| self.err("eof in number"))?;
        let s = std::str::from_utf8(tok).map_err(|_| self.err("bad number"))?;
        if !is_float {
            if let Ok(i) = s.parse::<i64>() {
                return Ok(Json::Int(i));
            }
        }
        let f = s.parse::<f64>().map_err(|_| self.err("bad number"))?;
        if !f.is_finite() {
            return Err(self.err("non-finite number"));
        }
        Ok(Json::Float(f))
    }
}

/// Serialize as compact JSON (the NDJSON writer, SPEC §7).
pub fn write_json(v: &Json, out: &mut String) {
    use std::fmt::Write;
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(i) => {
            let _ = write!(out, "{}", i);
        }
        Json::Float(f) => {
            if f.is_finite() {
                let _ = write!(out, "{}", f);
            } else {
                out.push_str("null");
            }
        }
        Json::Str(s) => {
            out.push('"');
            for ch in s.chars() {
                match ch {
                    '"' => out.push_str("\\\""),
                    '\\' => out.push_str("\\\\"),
                    '\n' => out.push_str("\\n"),
                    '\r' => out.push_str("\\r"),
                    '\t' => out.push_str("\\t"),
                    c if (c as u32) < 0x20 => {
                        let _ = write!(out, "\\u{:04x}", c as u32);
                    }
                    c => out.push(c),
                }
            }
            out.push('"');
        }
        Json::Arr(items) => {
            out.push('[');
            for (i, it) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(it, out);
            }
            out.push(']');
        }
        Json::Obj(kv) => {
            out.push('{');
            for (i, (k, val)) in kv.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_json(&Json::Str(k.clone()), out);
                out.push(':');
                write_json(val, out);
            }
            out.push('}');
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_escapes_and_surrogates() {
        let src = br#"{"a":"x\n\u00e9\ud83d\ude00","b":[1,2.5,null,true],"c":{}}"#;
        let v = parse(src).expect("valid json");
        let mut out = String::new();
        write_json(&v, &mut out);
        let back = parse(out.as_bytes()).expect("re-parsed");
        assert_eq!(back.get("a").and_then(|x| x.as_str()), Some("x\n\u{e9}\u{1f600}"));
    }

    #[test]
    fn rejects_malformed_without_panicking() {
        for bad in [
            &b""[..], b"{", b"{\"a\"", b"{\"a\":}", b"[1,]", b"\"unterminated",
            b"tru", b"1e", b"--1", b"{\"a\":1}x", &[0xff, 0xfe], b"\"\\u00\"",
        ] {
            assert!(parse(bad).is_err(), "accepted malformed input: {:?}", bad);
        }
    }

    #[test]
    fn depth_is_capped() {
        let deep = "[".repeat(200);
        assert!(parse(deep.as_bytes()).is_err());
    }

    #[test]
    fn ndjson_skips_blank_lines() {
        let got = parse_ndjson(b"{\"a\":1}\n\n{\"a\":2}\n").expect("ndjson");
        assert_eq!(got.len(), 2);
    }
}
