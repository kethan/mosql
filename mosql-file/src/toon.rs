//! TOON (Token-Oriented Object Notation) codec — spec **v4.4 working draft**
//! (<https://github.com/toon-format/spec>).
//!
//! Decode and canonical encode with the default spec options: `indentSize` 2,
//! document delimiter comma, strict decoding. The conformance fixtures from
//! the spec repository are vendored under `tests/fixtures/toon/` and driven by
//! `tests/spec.rs`.
//!
//! Encoder output follows §13.1 (canonical form: no trailing newline, no
//! comments, declared lengths, quote rules from §7.2/§7.3, canonical numbers).
//! Decoder deviations from strict, documented where they occur:
//! * blank lines inside a header span error (§12) via [`Parser::spans`];
//!   non-strict (`strict: false`) fixture cases are skipped by the test harness.

use alloc::string::String;
use alloc::vec::Vec;

use crate::json::{self, Obj, Val};

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// Decode a file into mosql rows: a root array expands to one row per element
/// (non-objects wrap as `{"$0": …}`), anything else is one row. An empty file
/// is zero rows.
pub fn decode_rows(text: &str) -> Result<Vec<Val>, String> {
    if text.trim().is_empty() {
        return Ok(Vec::new());
    }
    let root = decode_value(text)?;
    let mut docs = Vec::new();
    match root {
        Val::Arr(items) => {
            for item in items {
                docs.push(crate::codec::normalize_doc(item));
            }
        }
        other => docs.push(crate::codec::normalize_doc(other)),
    }
    Ok(docs)
}

/// Decode a whole TOON document to its root value (spec fixtures compare
/// against this shape).
pub fn decode_value(text: &str) -> Result<Val, String> {
    let lines = prep(text)?;
    let mut p = Parser { lines: &lines, i: 0, spans: 0 };
    p.parse_root()
}

/// One prepared line: blank lines are kept (span rules need them), comment
/// lines are dropped, trailing spaces are stripped, indentation is validated.
struct TLine {
    depth: usize,
    content: String,
    blank: bool,
}

/// §12 line preparation: BOM, CRLF, trailing spaces, comments, indentation.
fn prep(text: &str) -> Result<Vec<TLine>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut out = Vec::new();
    for raw_line in text.split('\n') {
        let raw = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let raw = raw.trim_end_matches(' ');
        if raw.is_empty() {
            out.push(TLine { depth: 0, content: String::new(), blank: true });
            continue;
        }
        // Full-line comments only: first non-space character is '#'. Only
        // spaces may precede it (a tab-indented '#' is data, then fails the
        // indentation check below).
        let spaces = raw.len() - raw.trim_start_matches(' ').len();
        if raw.as_bytes()[spaces] == b'#' {
            continue;
        }
        if raw.as_bytes()[spaces] == b'\t' {
            return Err(alloc::format!("toon: tab in indentation: {:?}", raw));
        }
        if spaces % 2 != 0 {
            return Err(alloc::format!("toon: indentation is not a multiple of 2: {:?}", raw));
        }
        // `content` is the line WITHOUT its indentation: every predicate
        // (list item, header key, row) reads it as text, and `depth` carries
        // the structural level separately.
        out.push(TLine {
            depth: spaces / 2,
            content: String::from(&raw[spaces..]),
            blank: false,
        });
    }
    Ok(out)
}

/// First unquoted `:` (a `"` opens a quoted span wherever it occurs, §5.2).
fn first_colon(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut quoted = false;
    while i < b.len() {
        match b[i] {
            b'\\' if quoted => i += 1,
            b'"' => quoted = !quoted,
            b':' if !quoted => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

/// First unquoted occurrence of `c`.
fn first_unquoted(s: &str, c: u8) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut quoted = false;
    while i < b.len() {
        match b[i] {
            b'\\' if quoted => i += 1,
            b'"' => quoted = !quoted,
            x if x == c && !quoted => return Some(i),
            _ => {}
        }
        i += 1;
    }
    None
}

fn is_list_item(content: &str) -> bool {
    content == "-" || content.starts_with("- ")
}

/// Line class 4: an unquoted bracket segment before the first unquoted colon.
fn header_candidate(content: &str) -> bool {
    match (first_unquoted(content, b'['), first_colon(content)) {
        (Some(b), Some(c)) => b < c,
        _ => false,
    }
}

struct Field {
    name: String,
    group: Option<Vec<Field>>,
}

struct Header {
    key: Option<String>,
    count: usize,
    keyed: bool,
    delim: char,
    fields: Option<Vec<Field>>,
    inline: String,
}

struct Parser<'a> {
    lines: &'a [TLine],
    i: usize,
    /// Open array-header spans whose body has started (§12 blank rules).
    spans: usize,
}

impl<'a> Parser<'a> {
    fn line(&self) -> Option<&'a TLine> {
        self.lines.get(self.i)
    }

    // -- root -------------------------------------------------------------

    fn parse_root(&mut self) -> Result<Val, String> {
        self.skip_blanks();
        let first = match self.line() {
            None => return Ok(Val::Obj(Obj::new())),
            Some(l) => l,
        };
        if first.depth != 0 {
            return Err(String::from("toon: root line is indented"));
        }
        let content = first.content.clone();
        if content == "[]" {
            self.i += 1;
            self.trailing()?;
            return Ok(Val::Arr(Vec::new()));
        }
        if header_candidate(&content) {
            let h = parse_header(&content)?;
            if h.key.is_some() {
                // A keyed/header line at the root with a key is an object
                // field, handled by the object path below.
                return self.parse_object(0);
            }
            self.i += 1; // header line
            let v = self.parse_array_body(0, &h)?;
            self.trailing()?;
            return Ok(v);
        }
        if first_colon(&content).is_some() {
            return self.parse_object(0);
        }
        // Single root primitive.
        let v = typed(&content)?;
        self.i += 1;
        self.trailing()?;
        Ok(v)
    }

    /// After a root array / keyed root / primitive: only blanks may follow.
    fn trailing(&mut self) -> Result<(), String> {
        self.skip_blanks();
        if self.i < self.lines.len() {
            return Err(String::from("toon: trailing content after the root form"));
        }
        Ok(())
    }

    // -- blank handling ---------------------------------------------------

    fn skip_blanks(&mut self) {
        while let Some(l) = self.line() {
            if l.blank {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    // -- objects ----------------------------------------------------------

    fn parse_object(&mut self, depth: usize) -> Result<Val, String> {
        let mut obj = Obj::new();
        loop {
            // Position may be at blanks: find the next content line.
            let mut j = self.i;
            while let Some(l) = self.lines.get(j) {
                if l.blank {
                    j += 1;
                } else {
                    break;
                }
            }
            let next = match self.lines.get(j) {
                None => {
                    self.i = j;
                    break;
                }
                Some(l) => l,
            };
            if next.depth < depth {
                // Scope ends; leave any blanks for the enclosing scope.
                break;
            }
            if j > self.i && self.spans > 0 {
                return Err(String::from("toon: blank line inside a header span"));
            }
            self.i = j;
            let content = next.content.clone();
            if next.depth > depth {
                return Err(alloc::format!("toon: over-indented line: {:?}", content));
            }
            if header_candidate(&content) {
                let h = parse_header(&content)?;
                // Clone the key: `h` itself is still needed below.
                let key = match h.key.clone() {
                    Some(k) => k,
                    None => return Err(String::from("toon: keyless array header in object field position")),
                };
                if obj.get(&key).is_some() {
                    return Err(alloc::format!("toon: duplicate key {:?}", key));
                }
                self.i += 1; // header line
                let v = self.parse_array_body(depth, &h)?;
                obj.0.push((key, v));
            } else if let Some(colon) = first_colon(&content) {
                let key = key_token(&content[..colon])?;
                if obj.get(&key).is_some() {
                    return Err(alloc::format!("toon: duplicate key {:?}", key));
                }
                self.i += 1;
                let rest = content[colon + 1..].trim_matches(' ');
                let v = if rest.is_empty() {
                    self.nested_object(depth)?
                } else if rest == "[]" {
                    Val::Arr(Vec::new())
                } else {
                    typed(rest)?
                };
                obj.0.push((key, v));
            } else if is_list_item(&content) {
                // No colon: a list item cannot appear at object depth. With a
                // colon the line is a key-value line whose key starts with
                // `- ` (§: "a hyphen-leading line outside a list is kv").
                return Err(alloc::format!("toon: list item where a field was expected: {:?}", content));
            } else {
                return Err(alloc::format!("toon: expected 'key: value': {:?}", content));
            }
        }
        Ok(Val::Obj(obj))
    }

    /// The value of a `key:` line with nothing after the colon: a nested
    /// object at depth + 1, or `{}` when nothing follows (§8).
    fn nested_object(&mut self, depth: usize) -> Result<Val, String> {
        let mut j = self.i;
        while let Some(l) = self.lines.get(j) {
            if l.blank {
                j += 1;
            } else {
                break;
            }
        }
        match self.lines.get(j) {
            Some(l) if l.depth == depth + 1 => {
                if j > self.i && self.spans > 0 {
                    return Err(String::from("toon: blank line inside a header span"));
                }
                self.i = j;
                self.parse_object(depth + 1)
            }
            Some(l) if l.depth > depth + 1 => {
                Err(alloc::format!("toon: depth jump: {:?}", l.content))
            }
            _ => {
                // Nothing (or a sibling/shallower line): empty object. Blanks
                // at EOF are consumed; blanks before a sibling stay put.
                if self.lines.get(j).is_none() {
                    self.i = j;
                }
                Ok(Val::Obj(Obj::new()))
            }
        }
    }

    // -- arrays -----------------------------------------------------------

    /// Consume the header line at the cursor plus its body. `hdepth` is the
    /// depth of the line the header text stands on; the body is at `hdepth + 1`
    /// (a list-item first field passes its conceptual field depth, so its body
    /// lands at hyphen depth + 2 per §10).
    fn parse_array_body(&mut self, hdepth: usize, h: &Header) -> Result<Val, String> {
        // The cursor sits just PAST the header line: `parse_root` and
        // `parse_object` advance before calling (they still need the line's
        // text), while `parse_list_item` already consumed the hyphen line.
        let body = hdepth + 1;

        if h.fields.is_none() && !h.inline.is_empty() {
            // Inline primitive array on the header line (§9.1).
            let cells = split_delim(&h.inline, h.delim);
            let mut out = Vec::new();
            for c in cells {
                out.push(typed(c)?);
            }
            if out.len() != h.count {
                return Err(alloc::format!(
                    "toon: inline array has {} values, header declares {}",
                    out.len(),
                    h.count
                ));
            }
            return Ok(Val::Arr(out));
        }

        let mut out: Vec<Val> = Vec::new();
        let mut entries: Vec<(String, Val)> = Vec::new();
        let mut opened = false;
        loop {
            // Blank-line lookahead inside the body (§12).
            let mut j = self.i;
            while let Some(l) = self.lines.get(j) {
                if l.blank {
                    j += 1;
                } else {
                    break;
                }
            }
            let next = match self.lines.get(j) {
                None => {
                    self.i = j;
                    break;
                }
                Some(l) => l,
            };
            if next.depth != body {
                break;
            }
            let content = next.content.as_str();
            let qualifies = if h.fields.is_some() {
                if h.keyed {
                    if first_colon(content).is_none() {
                        return Err(alloc::format!(
                            "toon: line without a colon at entry depth: {:?}",
                            content
                        ));
                    }
                    true
                } else {
                    row_qualifies(content, h.delim)
                }
            } else {
                is_list_item(content)
            };
            if !qualifies {
                break;
            }
            if j > self.i && self.spans > 0 {
                return Err(String::from("toon: blank line inside a header span"));
            }
            self.i = j;
            if !opened {
                self.spans += 1;
                opened = true;
            }
            if h.keyed {
                let (ek, row) = self.parse_row(content, h)?;
                let ek = ek.ok_or_else(|| String::from("toon: entry row without a key"))?;
                if entries.iter().any(|(k, _)| *k == ek) {
                    return Err(alloc::format!("toon: duplicate entry key {:?}", ek));
                }
                entries.push((ek, row));
            } else if h.fields.is_some() {
                let (_, row) = self.parse_row(content, h)?;
                out.push(row);
            } else {
                out.push(self.parse_list_item(body)?);
            }
        }
        if opened {
            self.spans -= 1;
        }
        if h.keyed {
            if entries.len() != h.count {
                return Err(alloc::format!(
                    "toon: body has {} entries, header declares {}",
                    entries.len(),
                    h.count
                ));
            }
            let mut obj = Obj::new();
            for (k, v) in entries {
                obj.0.push((k, v));
            }
            return Ok(Val::Obj(obj));
        }
        if out.len() != h.count {
            return Err(alloc::format!(
                "toon: body has {} entries, header declares {}",
                out.len(),
                h.count
            ));
        }
        Ok(Val::Arr(out))
    }

    /// One tabular row or keyed entry row: `(entry key, row object)` — the
    /// entry key is `None` for plain tabular rows.
    fn parse_row(&mut self, content: &str, h: &Header) -> Result<(Option<String>, Val), String> {
        self.i += 1;
        let leaf = leaf_count(h.fields.as_deref().unwrap_or(&[]));
        if h.keyed {
            let colon = first_colon(content)
                .ok_or_else(|| String::from("toon: entry row without a colon"))?;
            let key = key_token(&content[..colon])?;
            let rest = content[colon + 1..].trim_matches(' ');
            let cells_src: Vec<&str> = if rest.is_empty() {
                Vec::new()
            } else {
                split_delim(rest, h.delim)
            };
            let cells = typed_cells(cells_src)?;
            if cells.len() != leaf {
                return Err(alloc::format!(
                    "toon: entry row has {} cells, header declares {}",
                    cells.len(),
                    leaf
                ));
            }
            return Ok((Some(key), Val::Obj(build_row(h.fields.as_deref().unwrap_or(&[]), &cells)?)));
        }
        let cells = typed_cells(split_delim(content, h.delim))?;
        if cells.len() != leaf {
            return Err(alloc::format!(
                "toon: row has {} cells, header declares {}",
                cells.len(),
                leaf
            ));
        }
        Ok((None, Val::Obj(build_row(h.fields.as_deref().unwrap_or(&[]), &cells)?)))
    }

    /// One list item at `item_depth` (cursor at the `- …` line).
    fn parse_list_item(&mut self, item_depth: usize) -> Result<Val, String> {
        let content = self.line().map(|l| l.content.clone()).unwrap_or_default();
        self.i += 1;
        // Remainder after the marker and its spaces (spaces only, §12).
        let after = &content[1..];
        let spaces = after.len() - after.trim_start_matches(' ').len();
        if after.as_bytes().get(spaces) == Some(&b'\t') {
            return Err(String::from("toon: tab after a list-item hyphen"));
        }
        let rest = &after[spaces..];
        if rest.is_empty() {
            return Ok(Val::Obj(Obj::new()));
        }
        if rest == "[]" {
            return Ok(Val::Arr(Vec::new()));
        }
        if header_candidate(rest) {
            let h = parse_header(rest)?;
            match h.key {
                None => {
                    if h.fields.is_some() {
                        return Err(String::from(
                            "toon: keyless fields-bearing header as a list item",
                        ));
                    }
                    self.parse_array_body(item_depth, &h)
                }
                Some(ref key) => {
                    let key = key.clone();
                    // First field of a list-item object on the hyphen line
                    // (§10): the field stands at depth + 1, its scope at +2.
                    let field_depth = item_depth + 1;
                    let v = self.parse_array_body(field_depth, &h)?;
                    let mut obj = Obj::new();
                    obj.0.push((key, v));
                    self.merge_item_fields(&mut obj, field_depth)?;
                    Ok(Val::Obj(obj))
                }
            }
        } else if let Some(colon) = first_colon(rest) {
            let key = key_token(&rest[..colon])?;
            let value_raw = rest[colon + 1..].trim_matches(' ');
            let field_depth = item_depth + 1;
            let v = if value_raw.is_empty() {
                // First field opens a scope: content at hyphen depth + 2.
                self.nested_at(item_depth + 2)?
            } else if value_raw == "[]" {
                Val::Arr(Vec::new())
            } else {
                typed(value_raw)?
            };
            let mut obj = Obj::new();
            obj.0.push((key, v));
            self.merge_item_fields(&mut obj, field_depth)?;
            Ok(Val::Obj(obj))
        } else {
            typed(rest)
        }
    }

    /// Remaining fields of a list-item object after its first field.
    fn merge_item_fields(&mut self, obj: &mut Obj, field_depth: usize) -> Result<(), String> {
        let more = self.parse_object(field_depth)?;
        if let Val::Obj(m) = more {
            for (k, v) in m.0 {
                if obj.get(&k).is_some() {
                    return Err(alloc::format!("toon: duplicate key {:?}", k));
                }
                obj.0.push((k, v));
            }
        }
        Ok(())
    }

    /// Like `nested_object`, but for a scope at an explicit depth (the first
    /// field of a list item opens its content at hyphen depth + 2).
    fn nested_at(&mut self, depth: usize) -> Result<Val, String> {
        let mut j = self.i;
        while let Some(l) = self.lines.get(j) {
            if l.blank {
                j += 1;
            } else {
                break;
            }
        }
        match self.lines.get(j) {
            Some(l) if l.depth == depth => {
                if j > self.i && self.spans > 0 {
                    return Err(String::from("toon: blank line inside a header span"));
                }
                self.i = j;
                self.parse_object(depth)
            }
            Some(l) if l.depth > depth => Err(alloc::format!("toon: depth jump: {:?}", l.content)),
            _ => {
                if self.lines.get(j).is_none() {
                    self.i = j;
                }
                Ok(Val::Obj(Obj::new()))
            }
        }
    }
}

/// §9.3 row disambiguation at row depth.
fn row_qualifies(content: &str, delim: char) -> bool {
    let colon = first_colon(content);
    let d = first_unquoted(content, delim as u8);
    match (colon, d) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(c), Some(dq)) => dq < c,
    }
}

/// Walk the header's field list, consuming cells depth-first (§9.3).
fn build_row(fields: &[Field], cells: &[Val]) -> Result<Obj, String> {
    let mut idx = 0usize;
    let mut obj = Obj::new();
    build_into(fields, cells, &mut idx, &mut obj)?;
    Ok(obj)
}

fn build_into(fields: &[Field], cells: &[Val], idx: &mut usize, obj: &mut Obj) -> Result<(), String> {
    for f in fields {
        match &f.group {
            None => {
                let v = cells
                    .get(*idx)
                    .ok_or_else(|| String::from("toon: row ran out of cells"))?
                    .clone();
                *idx += 1;
                obj.0.push((f.name.clone(), v));
            }
            Some(sub) => {
                let mut nested = Obj::new();
                build_into(sub, cells, idx, &mut nested)?;
                obj.0.push((f.name.clone(), Val::Obj(nested)));
            }
        }
    }
    Ok(())
}

fn leaf_count(fields: &[Field]) -> usize {
    fields
        .iter()
        .map(|f| match &f.group {
            None => 1,
            Some(sub) => leaf_count(sub),
        })
        .sum()
}

fn typed_cells<'a>(src: Vec<&'a str>) -> Result<Vec<Val>, String> {
    let mut out = Vec::new();
    for c in src {
        out.push(typed(c)?);
    }
    Ok(out)
}

/// Split on the active delimiter, preserving empty tokens and quoted spans
/// (a `"` opens a quoted span wherever it occurs, §5.2).
fn split_delim(s: &str, delim: char) -> Vec<&str> {
    let b = s.as_bytes();
    let d = delim as u8;
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut quoted = false;
    while i < b.len() {
        match b[i] {
            b'\\' if quoted => i += 1,
            b'"' => quoted = !quoted,
            x if x == d && !quoted => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&s[start..]);
    out
}

/// Decode a value token: quoted strings stay strings, unquoted tokens type
/// per §4 (JSON number grammar, `true`/`false`/`null`).
fn typed(tok: &str) -> Result<Val, String> {
    let t = tok.trim_matches(' ');
    if t.starts_with('"') {
        return Ok(Val::Str(unquote(t)?));
    }
    match t {
        "true" => return Ok(Val::Bool(true)),
        "false" => return Ok(Val::Bool(false)),
        "null" => return Ok(Val::Null),
        _ => {}
    }
    if is_json_num(t) {
        if let Some(n) = json::parse_f64(t) {
            return Ok(Val::Num(n));
        }
    }
    Ok(Val::Str(String::from(t)))
}

/// Unescape a complete quoted token (§7.1); the closing quote must be the
/// last character.
fn unquote(t: &str) -> Result<String, String> {
    let b = t.as_bytes();
    let mut i = 1usize;
    let mut out = String::new();
    while i < b.len() {
        match b[i] {
            b'"' => {
                if i + 1 != b.len() {
                    return Err(String::from("toon: characters after a closing quote"));
                }
                return Ok(out);
            }
            b'\\' => {
                i += 1;
                if i >= b.len() {
                    break;
                }
                match b[i] {
                    b'\\' => out.push('\\'),
                    b'"' => out.push('"'),
                    b'n' => out.push('\n'),
                    b'r' => out.push('\r'),
                    b't' => out.push('\t'),
                    b'u' => {
                        if i + 4 >= b.len() {
                            return Err(String::from("toon: truncated \\u escape"));
                        }
                        let hex = &t[i + 1..i + 5];
                        if !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                            return Err(String::from("toon: invalid \\u escape"));
                        }
                        let cp = u32::from_str_radix(hex, 16)
                            .map_err(|_| String::from("toon: invalid \\u escape"))?;
                        if (0xD800..=0xDFFF).contains(&cp) {
                            return Err(String::from("toon: surrogate code point in escape"));
                        }
                        out.push(
                            char::from_u32(cp).ok_or_else(|| String::from("toon: invalid \\u escape"))?,
                        );
                        i += 4;
                    }
                    _ => return Err(String::from("toon: invalid escape sequence")),
                }
            }
            _ => {
                let start = i;
                while i < b.len() && b[i] != b'"' && b[i] != b'\\' {
                    i += 1;
                }
                out.push_str(&t[start..i]);
                continue;
            }
        }
        i += 1;
    }
    Err(String::from("toon: unterminated string"))
}

/// RFC 8259 number grammar (§4): anything else that looks numeric is a string.
fn is_json_num(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0usize;
    if i < b.len() && b[i] == b'-' {
        i += 1;
    }
    if i >= b.len() {
        return false;
    }
    if b[i] == b'0' {
        i += 1;
    } else if (b'1'..=b'9').contains(&b[i]) {
        i += 1;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return false;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        if i >= b.len() || !b[i].is_ascii_digit() {
            return false;
        }
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        if i >= b.len() || !b[i].is_ascii_digit() {
            return false;
        }
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
    }
    i == b.len()
}

/// Key token before a key-value or entry-row colon (§7.4): surrounding spaces
/// trimmed; a quoted token must be complete.
fn key_token(raw: &str) -> Result<String, String> {
    let t = raw.trim_matches(' ');
    if t.starts_with('"') {
        return unquote(t);
    }
    Ok(String::from(t))
}

/// Parse a header line (§6). The caller has already classified it as a header.
fn parse_header(content: &str) -> Result<Header, String> {
    let b = content.as_bytes();
    let bi = first_unquoted(content, b'[').ok_or_else(|| String::from("toon: not a header"))?;
    let key_part = &content[..bi];
    if key_part.ends_with(' ') || key_part.ends_with('\t') {
        return Err(String::from("toon: whitespace between a key and its bracket segment"));
    }
    let key = if key_part.is_empty() {
        None
    } else {
        Some(key_token(key_part)?)
    };

    // bracket segment: [length [:] [delim] ]
    let mut i = bi + 1;
    let count = if i < b.len() && b[i] == b'0' {
        i += 1;
        0usize
    } else if i < b.len() && (b'1'..=b'9').contains(&b[i]) {
        let start = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        content[start..i]
            .parse::<usize>()
            .unwrap_or(usize::MAX) // beyond range: count will not match
    } else {
        return Err(String::from("toon: bad bracket length"));
    };
    let keyed = if i < b.len() && b[i] == b':' {
        i += 1;
        true
    } else {
        false
    };
    let delim = if i < b.len() && b[i] == b'\t' {
        i += 1;
        '\t'
    } else if i < b.len() && b[i] == b'|' {
        i += 1;
        '|'
    } else {
        ','
    };
    if i >= b.len() || b[i] != b']' {
        return Err(String::from("toon: malformed bracket segment"));
    }
    i += 1;

    let mut fields: Option<Vec<Field>> = None;
    let mut inline = String::new();
    if i < b.len() && b[i] == b'{' {
        // Field list: match braces, ignoring quoted spans.
        let start = i + 1;
        let mut depth = 1usize;
        let mut j = start;
        let mut quoted = false;
        while j < b.len() {
            match b[j] {
                b'\\' if quoted => j += 1,
                b'"' => quoted = !quoted,
                b'{' if !quoted => depth += 1,
                b'}' if !quoted => {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
                _ => {}
            }
            j += 1;
        }
        if depth != 0 || j >= b.len() {
            return Err(String::from("toon: unmatched brace in field list"));
        }
        fields = Some(parse_fields(&content[start..j], delim)?);
        i = j + 1;
        if i >= b.len() || b[i] != b':' {
            return Err(String::from("toon: expected ':' after the field list"));
        }
        i += 1;
        if !content[i..].trim_matches(' ').is_empty() {
            return Err(String::from("toon: inline content after a fields-bearing header"));
        }
    } else {
        if i >= b.len() || b[i] != b':' {
            return Err(String::from("toon: expected ':' after the bracket segment"));
        }
        i += 1;
        inline = String::from(content[i..].trim_matches(' '));
        if keyed {
            return Err(String::from("toon: keyed header without a field list"));
        }
    }
    Ok(Header { key, count, keyed, delim, fields, inline })
}

/// Parse a header's field list: entries split on the active delimiter, each
/// optionally carrying a nested group (§6, §9.3).
fn parse_fields(s: &str, delim: char) -> Result<Vec<Field>, String> {
    let entries = split_fields(s, delim);
    if entries.is_empty() {
        return Err(String::from("toon: empty field list"));
    }
    let mut out: Vec<Field> = Vec::new();
    for entry in entries {
        let raw = entry.trim_matches(' ');
        if raw.is_empty() {
            return Err(String::from("toon: empty field entry"));
        }
        let (name_raw, group_src) = if raw.starts_with('"') {
            // Quoted name, then optional group.
            let b = raw.as_bytes();
            let mut i = 1usize;
            let mut closed = false;
            while i < b.len() {
                match b[i] {
                    b'\\' => i += 1,
                    b'"' => {
                        closed = true;
                        i += 1;
                        break;
                    }
                    _ => {}
                }
                i += 1;
            }
            if !closed {
                return Err(String::from("toon: unterminated quoted field name"));
            }
            let rest = &raw[i..];
            if rest.is_empty() {
                (&raw[..i], None)
            } else if rest.starts_with('{') {
                if rest.ends_with('}') {
                    (&raw[..i], Some(&rest[1..rest.len() - 1]))
                } else {
                    return Err(String::from("toon: unmatched brace in field list"));
                }
            } else {
                return Err(String::from("toon: characters after a quoted field name"));
            }
        } else {
            // Unquoted name up to an unquoted '{'.
            let mut end = None;
            let b = raw.as_bytes();
            for (k, c) in b.iter().enumerate() {
                if *c == b'{' {
                    end = Some(k);
                    break;
                }
            }
            match end {
                None => (raw, None),
                Some(k) => {
                    let name = &raw[..k];
                    if name.ends_with(' ') || name.ends_with('\t') {
                        return Err(String::from(
                            "toon: whitespace between a field name and its nested group",
                        ));
                    }
                    let group = raw[k + 1..]
                        .strip_suffix('}')
                        .ok_or_else(|| String::from("toon: unmatched brace in field list"))?;
                    (name, Some(group))
                }
            }
        };
        // The name (when unquoted) must not carry another delimiter char.
        if !name_raw.starts_with('"') {
            for c in name_raw.bytes() {
                let is_delim = c == b',' || c == b'\t' || c == b'|';
                if is_delim && c != delim as u8 {
                    return Err(String::from(
                        "toon: unquoted delimiter in field list does not match the header",
                    ));
                }
            }
        }
        let name = key_token(name_raw)?;
        // A quoted name may be empty (`{"": …}`); an unquoted one may not.
        if name.is_empty() && !name_raw.starts_with('"') {
            return Err(String::from("toon: field entry without a name"));
        }
        if out.iter().any(|f| f.name == name) {
            return Err(alloc::format!("toon: duplicate field name {:?}", name));
        }
        let group = match group_src {
            Some(g) => Some(parse_fields(g, delim)?),
            None => None,
        };
        out.push(Field { name, group });
    }
    Ok(out)
}

/// Split a field list at top-level active delimiters (quotes and nested
/// braces respected).
fn split_fields(s: &str, delim: char) -> Vec<&str> {
    let b = s.as_bytes();
    let d = delim as u8;
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut i = 0usize;
    let mut depth = 0usize;
    let mut quoted = false;
    while i < b.len() {
        match b[i] {
            b'\\' if quoted => i += 1,
            b'"' => quoted = !quoted,
            b'{' if !quoted => depth += 1,
            b'}' if !quoted => depth = depth.saturating_sub(1),
            x if x == d && !quoted && depth == 0 => {
                out.push(&s[start..i]);
                start = i + 1;
            }
            _ => {}
        }
        i += 1;
    }
    out.push(&s[start..]);
    out
}

// ---------------------------------------------------------------------------
// Encoding (§13.1 encoder checklist; document delimiter = comma)
// ---------------------------------------------------------------------------

/// Encode a root value to canonical TOON (no trailing newline).
pub fn encode_value(v: &Val) -> String {
    let mut out = String::new();
    match v {
        Val::Obj(obj) => {
            if let Some(fields) = keyed_fields(obj) {
                enc_keyed(&mut out, obj, &fields, 0, 1, "");
            } else {
                enc_obj_body(&mut out, obj, 0);
            }
        }
        Val::Arr(items) => {
            if items.is_empty() {
                out.push_str("[]");
            } else {
                // Root header at depth 0, rows/items at depth 1.
                enc_array_body(&mut out, items, 0, None, 1);
            }
        }
        prim => {
            let mut s = enc_prim(prim);
            if starts_with_bom(prim) {
                s = enc_quoted(&as_str(prim));
            }
            out.push_str(&s);
        }
    }
    // §12: no trailing newline.
    while out.ends_with('\n') {
        out.pop();
    }
    out
}

/// Encode mosql rows as a root array (used by `codec::encode`).
pub fn encode_rows(docs: &[Val]) -> String {
    encode_value(&Val::Arr(docs.to_vec()))
}

fn starts_with_bom(v: &Val) -> bool {
    matches!(v, Val::Str(s) if s.starts_with('\u{feff}'))
}

fn as_str(v: &Val) -> String {
    match v {
        Val::Str(s) => s.clone(),
        _ => String::new(),
    }
}

fn line(out: &mut String, depth: usize, text: &str) {
    for _ in 0..depth {
        out.push_str("  ");
    }
    out.push_str(text);
    out.push('\n');
}

/// Canonical number form (§2): `0`, shortest round-trip digits, no exponent
/// from Rust's Display; non-finite → `null`; `-0` → `0`.
fn enc_num(n: f64) -> String {
    if !n.is_finite() {
        return String::from("null");
    }
    if n == 0.0 {
        return String::from("0");
    }
    alloc::format!("{}", n)
}

fn enc_prim(v: &Val) -> String {
    match v {
        Val::Null => String::from("null"),
        Val::Bool(true) => String::from("true"),
        Val::Bool(false) => String::from("false"),
        Val::Num(n) => enc_num(*n),
        Val::Str(s) => {
            if needs_quote(s) {
                enc_quoted(s)
            } else {
                s.clone()
            }
        }
        _ => String::from("null"),
    }
}

/// §7.2 quoting rules for string values (document delimiter = comma).
fn needs_quote(s: &str) -> bool {
    if s.is_empty() {
        return true;
    }
    let b = s.as_bytes();
    if b[0] == b' ' || b[0] == b'\t' || b[b.len() - 1] == b' ' || b[b.len() - 1] == b'\t' {
        return true;
    }
    if s == "true" || s == "false" || s == "null" {
        return true;
    }
    if numeric_like(s) {
        return true;
    }
    for c in s.chars() {
        match c {
            ':' | '"' | '\\' | '[' | ']' | '{' | '}' | ',' => return true,
            c if (c as u32) < 0x20 => return true,
            _ => {}
        }
    }
    s.starts_with('-') || s.starts_with('#')
}

/// `/^[+-]?[0-9]+(\.[0-9]+)?(e[+-]?[0-9]+)?$/i` (§7.2).
fn numeric_like(s: &str) -> bool {
    let b = s.as_bytes();
    let mut i = 0usize;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let digits_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits_start {
        return false;
    }
    if i < b.len() && b[i] == b'.' {
        i += 1;
        let frac = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == frac {
            return false;
        }
    }
    if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
        i += 1;
        if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
            i += 1;
        }
        let exp = i;
        while i < b.len() && b[i].is_ascii_digit() {
            i += 1;
        }
        if i == exp {
            return false;
        }
    }
    i == b.len()
}

/// §7.1 escapes inside a quoted token.
fn enc_quoted(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 => out.push_str(&alloc::format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// §7.3 key encoding: unquoted only when it matches the identifier pattern.
fn qkey(k: &str) -> String {
    let b = k.as_bytes();
    let ok = !b.is_empty()
        && (b[0].is_ascii_alphabetic() || b[0] == b'_')
        && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_' || *c == b'.');
    if ok {
        String::from(k)
    } else {
        enc_quoted(k)
    }
}

/// Column classification (§9.3): every element an object with ≥1 key, the same
/// key set, and every column uniform-primitive or nested-uniform. Returns the
/// field list in the first object's key order.
fn tabular_fields(items: &[Val]) -> Option<Vec<Field>> {
    let first = match items.first()? {
        Val::Obj(o) => o,
        _ => return None,
    };
    if first.is_empty() {
        return None;
    }
    let keys: Vec<&String> = first.iter().map(|(k, _)| k).collect();
    for item in items {
        let o = match item {
            Val::Obj(o) => o,
            _ => return None,
        };
        if o.len() != keys.len() || keys.iter().any(|k| o.get(k).is_none()) {
            return None;
        }
    }
    let mut fields = Vec::new();
    for k in &keys {
        fields.push(column_field(k, items)?);
    }
    Some(fields)
}

fn column_field(key: &str, items: &[Val]) -> Option<Field> {
    // All values at `key` across items.
    let mut values = Vec::new();
    for item in items {
        let o = match item {
            Val::Obj(o) => o,
            _ => return None,
        };
        values.push(o.get(key)?);
    }
    if values.iter().all(|v| is_prim(v)) {
        return Some(Field { name: String::from(key), group: None });
    }
    // Nested-uniform: all non-empty objects with the same key set.
    let objs: Vec<&Obj> = values
        .iter()
        .filter_map(|v| match v {
            Val::Obj(o) if !o.is_empty() => Some(o),
            _ => None,
        })
        .collect();
    if objs.len() != values.len() {
        return None;
    }
    let sub_keys: Vec<String> = objs[0].iter().map(|(k, _)| k.clone()).collect();
    if sub_keys.is_empty() {
        return None;
    }
    for o in &objs {
        if o.len() != sub_keys.len() || sub_keys.iter().any(|k| o.get(k).is_none()) {
            return None;
        }
    }
    let mut group = Vec::new();
    for k in &sub_keys {
        let mut sub_items: Vec<Val> = Vec::new();
        for o in &objs {
            sub_items.push(Val::Obj((*o).clone()));
        }
        group.push(column_field(k, &sub_items)?);
    }
    Some(Field { name: String::from(key), group: Some(group) })
}

fn is_prim(v: &Val) -> bool {
    matches!(v, Val::Null | Val::Bool(_) | Val::Num(_) | Val::Str(_))
}

/// Cells of one row: depth-first pre-order walk of the field list (§9.3).
fn row_cells(fields: &[Field], row: &Obj, out: &mut Vec<String>) -> Result<(), String> {
    for f in fields {
        match &f.group {
            None => {
                let v = row
                    .get(&f.name)
                    .ok_or_else(|| String::from("toon: row missing a tabular field"))?;
                out.push(enc_prim(v));
            }
            Some(sub) => {
                let nested = row
                    .get(&f.name)
                    .ok_or_else(|| String::from("toon: row missing a nested group"))?;
                let nested = match nested {
                    Val::Obj(o) => o,
                    _ => return Err(String::from("toon: nested group value is not an object")),
                };
                row_cells(sub, nested, out)?;
            }
        }
    }
    Ok(())
}

fn fields_header(fields: &[Field]) -> String {
    let mut s = String::new();
    for (i, f) in fields.iter().enumerate() {
        if i > 0 {
            s.push(',');
        }
        s.push_str(&qkey(&f.name));
        if let Some(g) = &f.group {
            s.push('{');
            s.push_str(&fields_header(g));
            s.push('}');
        }
    }
    s
}

/// Emit `key[N…]: …` / `[N…]: …` plus body for an array at `line_depth`,
/// body at `body_depth` (they differ only for a list-item first field).
fn enc_array_body(out: &mut String, items: &[Val], line_depth: usize, key: Option<&str>, body_depth: usize) {
    let prefix = match key {
        Some(k) => qkey(k),
        None => String::new(),
    };
    if items.is_empty() {
        // §9.1: `key: []` (field) / `[]` (root).
        if let Some(k) = key {
            line(out, line_depth, &alloc::format!("{}: []", k));
        } else {
            line(out, line_depth, "[]");
        }
        return;
    }
    if let Some(fields) = tabular_fields(items) {
        // Tabular form (§9.3): keyless only at root — callers guarantee that.
        let head = alloc::format!("{}[{}]{{{}}}:", prefix, items.len(), fields_header(&fields));
        line(out, line_depth, &head);
        for item in items {
            let row = match item {
                Val::Obj(o) => o,
                _ => return, // unreachable when tabular_fields succeeded
            };
            let mut cells = Vec::new();
            if row_cells(&fields, row, &mut cells).is_err() {
                return; // unreachable
            }
            line(out, body_depth, &cells.join(","));
        }
        return;
    }
    if items.iter().all(is_prim) {
        // Inline primitive array (§9.1).
        let vals: Vec<String> = items.iter().map(enc_prim).collect();
        let head = alloc::format!("{}[{}]: {}", prefix, items.len(), vals.join(","));
        line(out, line_depth, &head);
        return;
    }
    // List form (§9.4).
    let head = alloc::format!("{}[{}]:", prefix, items.len());
    line(out, line_depth, &head);
    for item in items {
        enc_list_item(out, item, body_depth);
    }
}

/// One list item at `item_depth` (§9.2, §9.4, §10).
fn enc_list_item(out: &mut String, v: &Val, item_depth: usize) {
    match v {
        Val::Obj(obj) => {
            if obj.is_empty() {
                line(out, item_depth, "-");
                return;
            }
            // First field on the hyphen line (§10).
            let mut iter = obj.iter();
            let (k, first) = iter.next().unwrap();
            let prefix = alloc::format!("- {}", qkey(k));
            // §10: the first field's line stands on the hyphen, its scope
            // content at hyphen depth + 2, sibling fields at depth + 1.
            enc_field_at(out, k, first, item_depth, item_depth + 2, &prefix);
            for (k2, v2) in iter {
                enc_field(out, k2, v2, item_depth + 1);
            }
        }
        Val::Arr(items) => {
            if items.is_empty() {
                // §9.2: `- [0]:` (never `- []`).
                line(out, item_depth, "- [0]:");
            } else if items.iter().all(is_prim) {
                let vals: Vec<String> = items.iter().map(enc_prim).collect();
                line(out, item_depth, &alloc::format!("- [{}]: {}", items.len(), vals.join(",")));
            } else {
                line(out, item_depth, &alloc::format!("- [{}]:", items.len()));
                for item in items {
                    enc_list_item(out, item, item_depth + 1);
                }
            }
        }
        prim => line(out, item_depth, &alloc::format!("- {}", enc_prim(prim))),
    }
}

/// A field at `line_depth` (body at `line_depth + 1`); `prefix` replaces the
/// key on the line itself (the `- ` list-item form).
fn enc_field(out: &mut String, key: &str, v: &Val, line_depth: usize) {
    enc_field_at(out, key, v, line_depth, line_depth + 1, &qkey(key));
}

fn enc_field_at(
    out: &mut String,
    key: &str,
    v: &Val,
    line_depth: usize,
    body_depth: usize,
    prefix: &str,
) {
    match v {
        Val::Obj(obj) => {
            if obj.is_empty() {
                line(out, line_depth, &alloc::format!("{}:", prefix));
                return;
            }
            // Keyed tabular detection (§9.5) in field position.
            if let Some(fields) = keyed_fields(obj) {
                enc_keyed(out, obj, &fields, line_depth, body_depth, prefix);
                return;
            }
            line(out, line_depth, &alloc::format!("{}:", prefix));
            enc_obj_body(out, obj, body_depth);
        }
        Val::Arr(items) => {
            if items.is_empty() {
                line(out, line_depth, &alloc::format!("{}: []", prefix));
                return;
            }
            if let Some(fields) = tabular_fields(items) {
                let head = alloc::format!("{}[{}]{{{}}}:", prefix, items.len(), fields_header(&fields));
                line(out, line_depth, &head);
                for item in items {
                    let row = match item {
                        Val::Obj(o) => o,
                        _ => return,
                    };
                    let mut cells = Vec::new();
                    if row_cells(&fields, row, &mut cells).is_err() {
                        return;
                    }
                    line(out, body_depth, &cells.join(","));
                }
                return;
            }
            if items.iter().all(is_prim) {
                let vals: Vec<String> = items.iter().map(enc_prim).collect();
                line(
                    out,
                    line_depth,
                    &alloc::format!("{}[{}]: {}", prefix, items.len(), vals.join(",")),
                );
                return;
            }
            line(out, line_depth, &alloc::format!("{}[{}]:", prefix, items.len()));
            for item in items {
                enc_list_item(out, item, body_depth);
            }
        }
        prim => line(out, line_depth, &alloc::format!("{}: {}", prefix, enc_prim(prim))),
    }
}

/// Non-root object body: fields at `depth`.
fn enc_obj_body(out: &mut String, obj: &Obj, depth: usize) {
    for (k, v) in obj.iter() {
        enc_field(out, k, v, depth);
    }
}

/// Keyed tabular detection (§9.5): ≥2 entries, all values the same non-empty
/// object shape with uniform columns.
fn keyed_fields(obj: &Obj) -> Option<Vec<Field>> {
    if obj.len() < 2 {
        return None;
    }
    let mut values: Vec<Val> = Vec::new();
    for (_, v) in obj.iter() {
        match v {
            Val::Obj(o) if !o.is_empty() => values.push(v.clone()),
            _ => return None,
        }
    }
    // Same key set across entry values.
    let first = match &values[0] {
        Val::Obj(o) => o,
        _ => return None,
    };
    let keys: Vec<String> = first.iter().map(|(k, _)| k.clone()).collect();
    for v in &values {
        let o = match v {
            Val::Obj(o) => o,
            _ => return None,
        };
        if o.len() != keys.len() || keys.iter().any(|k| o.get(k).is_none()) {
            return None;
        }
    }
    let mut fields = Vec::new();
    for k in &keys {
        fields.push(column_field(k, &values)?);
    }
    Some(fields)
}

fn enc_keyed(
    out: &mut String,
    obj: &Obj,
    fields: &[Field],
    line_depth: usize,
    body_depth: usize,
    prefix: &str,
) {
    let head = alloc::format!("{}[{}:]{{{}}}:", prefix, obj.len(), fields_header(fields));
    line(out, line_depth, &head);
    for (ek, ev) in obj.iter() {
        let o = match ev {
            Val::Obj(o) => o,
            _ => return,
        };
        let mut cells = Vec::new();
        if row_cells(fields, o, &mut cells).is_err() {
            return;
        }
        line(out, body_depth, &alloc::format!("{}: {}", qkey(ek), cells.join(",")));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn v(text: &str) -> Val {
        decode_value(text).unwrap()
    }

    #[test]
    fn empty_document_is_an_empty_object() {
        assert!(matches!(decode_value("").unwrap(), Val::Obj(o) if o.is_empty()));
        assert!(decode_rows("").unwrap().is_empty());
        assert!(matches!(decode_value("# only a comment\n").unwrap(), Val::Obj(o) if o.is_empty()));
    }

    #[test]
    fn root_object_and_primitives() {
        let o = v("id: 123\nname: Ada\nactive: true").as_obj().unwrap().clone();
        assert_eq!(o["id"].as_f64(), Some(123.0));
        assert_eq!(o["name"].as_str(), Some("Ada"));
        assert_eq!(o["active"].as_bool(), Some(true));
        assert_eq!(v("hello").as_str(), Some("hello"));
        assert_eq!(v("42").as_f64(), Some(42.0));
        assert!(matches!(v("[]"), Val::Arr(a) if a.is_empty()));
    }

    #[test]
    fn root_tabular_array_is_rows() {
        // A keyless root header is an array document -> one row per element.
        let rows = decode_rows("[2]{id,name}:\n  1,Ada\n  2,Bob").unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[1].as_obj().unwrap()["name"].as_str(), Some("Bob"));
        // With a key the root is an object -> exactly one row holding the array.
        let rows = decode_rows("users[2]{id,name}:\n  1,Ada\n  2,Bob").unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].as_obj().unwrap()["users"].as_arr().unwrap().len(),
            2
        );
    }

    #[test]
    fn inline_and_list_arrays() {
        let o = v("tags[3]: admin,ops,dev\npairs[2]:\n  - [2]: 1,2\n  - [2]: 3,4")
            .as_obj()
            .unwrap()
            .clone();
        assert_eq!(o["tags"].as_arr().unwrap().len(), 3);
        let pairs = o["pairs"].as_arr().unwrap();
        assert_eq!(pairs[0].as_arr().unwrap()[1].as_f64(), Some(2.0));
    }

    #[test]
    fn nested_objects_and_groups() {
        let o = v("orders[2]{id,customer{name,country},total}:\n  1,Ada,DK,99\n  2,Bob,UK,149")
            .as_obj()
            .unwrap()
            .clone();
        let orders = o["orders"].as_arr().unwrap();
        let ada = orders[0].as_obj().unwrap();
        assert_eq!(ada["customer"].as_obj().unwrap()["country"].as_str(), Some("DK"));
        assert_eq!(ada["total"].as_f64(), Some(99.0));
    }

    #[test]
    fn keyed_tabular_root() {
        let o = v("[2:]{age,city}:\n  alice: 30,Berlin\n  bob: 25,Oslo")
            .as_obj()
            .unwrap()
            .clone();
        assert_eq!(o["alice"].as_obj().unwrap()["age"].as_f64(), Some(30.0));
        assert_eq!(o["bob"].as_obj().unwrap()["city"].as_str(), Some("Oslo"));
    }

    #[test]
    fn list_item_objects_and_comments() {
        let o = v("items[2]:\n  # note\n  - id: 1\n    name: First\n  - id: 2\n    name: Second")
            .as_obj()
            .unwrap()
            .clone();
        let items = o["items"].as_arr().unwrap();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].as_obj().unwrap()["name"].as_str(), Some("First"));
    }

    #[test]
    fn blank_inside_span_errors_but_root_blanks_are_fine() {
        assert!(decode_value("items[2]:\n  - a\n\n  - b").is_err());
        assert!(decode_value("a: 1\n\nb: 2").is_ok());
        assert!(decode_value("items[2]:\n\n  - a\n  - b").is_ok());
        assert!(decode_value("a: 1\n\n").is_ok());
    }

    #[test]
    fn count_and_width_mismatches_error() {
        assert!(decode_value("items[2]:\n  - a").is_err());
        assert!(decode_value("t[1]{a,b}:\n  1").is_err());
        assert!(decode_value("t[1]{a}:\n  1,2").is_err());
    }

    #[test]
    fn quoted_and_typed_tokens() {
        let o = v("a: \"42\"\nb: 05\nc: 1.5000\nd: -0").as_obj().unwrap().clone();
        assert_eq!(o["a"].as_str(), Some("42"));
        assert_eq!(o["b"].as_str(), Some("05"));
        assert_eq!(o["c"].as_f64(), Some(1.5));
        assert_eq!(o["d"].as_f64(), Some(0.0));
    }

    #[test]
    fn trailing_content_after_root_array_errors() {
        assert!(decode_value("[1]:\n  a\nb: 1").is_err());
    }

    #[test]
    fn encode_round_trips_rows() {
        let rows = alloc::vec![
            crate::json::parse(r#"{"id":1,"name":"Ada"}"#).unwrap(),
            crate::json::parse(r#"{"id":2,"name":"Bob"}"#).unwrap(),
        ];
        let text = encode_rows(&rows);
        assert_eq!(text, "[2]{id,name}:\n  1,Ada\n  2,Bob");
        let back = decode_rows(&text).unwrap();
        assert_eq!(back.len(), 2);
        assert_eq!(back[0].as_obj().unwrap()["id"].as_f64(), Some(1.0));
    }

    #[test]
    fn encode_quotes_and_canonical_numbers() {
        assert_eq!(encode_value(&crate::json::parse(r#"{"a":"x,y"}"#).unwrap()), "a: \"x,y\"");
        assert_eq!(encode_value(&crate::json::parse(r#"{"n":1.5}"#).unwrap()), "n: 1.5");
        assert_eq!(encode_value(&Val::Num(-0.0)), "0");
        assert_eq!(encode_value(&Val::Arr(Vec::new())), "[]");
        assert_eq!(encode_value(&Val::Obj(Obj::new())), "");
    }

    #[test]
    fn encode_list_form_for_non_uniform_arrays() {
        let rows = alloc::vec![crate::json::parse(r#"{"a":1}"#).unwrap(), crate::json::parse(r#"{"a":2,"b":"x"}"#).unwrap()];
        let text = encode_rows(&rows);
        assert_eq!(text, "[2]:\n  - a: 1\n  - a: 2\n    b: x");
        let back = decode_rows(&text).unwrap();
        assert_eq!(back.len(), 2);
    }
}
