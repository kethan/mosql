//! Read-only YAML codec (documented subset) — `.yaml` / `.yml` files decode
//! into rows; **writing is refused** (see `codec::save_atomic`): a YAML file
//! is usually hand-maintained configuration, and a round-trip would silently
//! drop comments, anchors and formatting.
//!
//! Subset supported (enough for compose/k8s/CI-style files):
//!
//! * multi-document files — `---` / `...` separate documents; each document
//!   becomes row(s) exactly like `json` (an array expands to one row per
//!   element, anything else is one row, scalars wrap as `{"$0": …}`)
//! * block mappings and block sequences, including the compact `- key: value`
//!   form; nested by indentation (spaces only — tabs in indentation error)
//! * flow collections on one line: `[a, b]`, `{k: v}`
//! * plain, `'single'` and `"double"` scalars; `|` / `>` block scalars with
//!   `-` / `+` chomping
//! * scalar coercion: `null`/`~`, `true`/`false` (any case), the YAML 1.1
//!   booleans `yes`/`no`/`on`/`off`, JSON numbers, `0x` hex, `0o` octal
//! * full-line comments (`# …`) outside quotes
//!
//! Deliberately rejected with a line number (a wrong answer is worse than an
//! error): anchors/aliases (`&x`, `*x`), tags (`!!str`), multi-line plain
//! scalars, and any construct outside the subset above.
//!
//! `--raw` does not apply: like `json`, document types are always parsed.

use alloc::string::String;
use alloc::vec::Vec;

use crate::json::{self, Obj, Val};

/// One physical source line, pre-split for the block parser.
struct Line {
    /// 1-based source line number, for errors.
    no: usize,
    /// Leading space count (tabs in indentation are rejected up front).
    ind: usize,
    /// The line without its newline, comment stripped and right-trimmed.
    /// Empty for blank / comment-only lines.
    content: String,
    /// The line without its newline, comment intact — block scalars read this.
    raw: String,
}

/// Decode a whole YAML file into rows (the `Table` shape lives in `codec`).
pub fn decode_rows(text: &str) -> Result<Vec<Val>, String> {
    let mut docs: Vec<Val> = Vec::new();
    for doc in decode_docs(text)? {
        match doc {
            // An array document expands to one row per element, like `json`.
            Val::Arr(items) => {
                for item in items {
                    docs.push(crate::codec::normalize_doc(item));
                }
            }
            other => docs.push(crate::codec::normalize_doc(other)),
        }
    }
    Ok(docs)
}

/// Decode every document of a YAML file (null documents — empty `---`
/// segments — are skipped; they carry no queryable content).
pub fn decode_docs(text: &str) -> Result<Vec<Val>, String> {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let lines = split_lines(text)?;
    let mut docs: Vec<Val> = Vec::new();
    let mut seg: Vec<Line> = Vec::new();
    let end = |seg: &mut Vec<Line>, docs: &mut Vec<Val>| -> Result<(), String> {
        if seg.iter().any(|l| !l.content.is_empty()) {
            let v = parse_segment(seg)?;
            if !matches!(v, Val::Null) {
                docs.push(v);
            }
        }
        seg.clear();
        Ok(())
    };
    for line in lines {
        let c = line.content.trim();
        if c == "---" || c == "..." {
            end(&mut seg, &mut docs)?;
        } else {
            seg.push(line);
        }
    }
    end(&mut seg, &mut docs)?;
    Ok(docs)
}

/// Split into physical lines with indentation and comment-stripped views.
fn split_lines(text: &str) -> Result<Vec<Line>, String> {
    let mut out = Vec::new();
    for (n, raw_line) in text.split('\n').enumerate() {
        let raw = raw_line.strip_suffix('\r').unwrap_or(raw_line);
        let spaces = raw.len() - raw.trim_start_matches(' ').len();
        // A tab where indentation belongs (first non-space byte) is invalid;
        // a tab after content is ordinary text.
        if raw.as_bytes().get(spaces) == Some(&b'\t') {
            return Err(alloc::format!("yaml line {}: tab in indentation", n + 1));
        }
        let body = &raw[spaces..];
        let content = trim_end(strip_comment(body));
        out.push(Line { no: n + 1, ind: spaces, content: String::from(content), raw: String::from(raw) });
    }
    Ok(out)
}

fn trim_end(s: &str) -> &str {
    s.trim_end_matches(' ')
}

/// Remove a trailing comment: `#` at the start of the content or after
/// whitespace, outside a quoted span.
fn strip_comment(s: &str) -> &str {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        match quote {
            Some(q) => {
                if q == b'"' && c == b'\\' {
                    i += 2;
                    continue;
                }
                if c == q {
                    if q == b'\'' && b.get(i + 1) == Some(&b'\'') {
                        i += 2;
                        continue;
                    }
                    quote = None;
                }
            }
            None => {
                if c == b'#' && (i == 0 || b[i - 1] == b' ' || b[i - 1] == b'\t') {
                    return &s[..i];
                }
                if (c == b'"' || c == b'\'') && (i == 0 || b[i - 1] == b' ' || b[i - 1] == b'\t' || b[i - 1] == b':' || b[i - 1] == b',') {
                    quote = Some(c);
                }
            }
        }
        i += 1;
    }
    s
}

fn is_blank(l: &Line) -> bool {
    l.content.is_empty()
}

/// Advance past blank (blank or comment-only) lines.
fn skip_blanks(lines: &[Line], i: &mut usize) {
    while *i < lines.len() && is_blank(&lines[*i]) {
        *i += 1;
    }
}

/// First unquoted `:` that YAML treats as a mapping separator (end of line or
/// followed by a space). Returns its byte offset.
fn key_colon(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0usize;
    let mut quote: Option<u8> = None;
    while i < b.len() {
        let c = b[i];
        match quote {
            Some(q) => {
                if q == b'"' && c == b'\\' {
                    i += 2;
                    continue;
                }
                if c == q {
                    if q == b'\'' && b.get(i + 1) == Some(&b'\'') {
                        i += 2;
                        continue;
                    }
                    quote = None;
                }
            }
            None => {
                if c == b':' && (i + 1 == b.len() || b[i + 1] == b' ' || b[i + 1] == b'\t') {
                    return Some(i);
                }
                if (c == b'"' || c == b'\'') && (i == 0 || b[i - 1] == b' ' || b[i - 1] == b'\t') {
                    quote = Some(c);
                }
            }
        }
        i += 1;
    }
    None
}

fn is_seq_item(content: &str) -> bool {
    content == "-" || content.starts_with("- ")
}

/// Parse one document's content lines into a value.
fn parse_segment(lines: &[Line]) -> Result<Val, String> {
    let mut i = 0usize;
    skip_blanks(lines, &mut i);
    if i >= lines.len() {
        return Ok(Val::Null);
    }
    let base = lines[i].ind;
    let v = if is_seq_item(&lines[i].content) {
        parse_seq(lines, &mut i, base)?
    } else if key_colon(&lines[i].content).is_some() {
        parse_map(lines, &mut i, base)?
    } else {
        // A single scalar document.
        let v = parse_scalar(&lines[i].content, lines[i].no)?;
        i += 1;
        v
    };
    skip_blanks(lines, &mut i);
    if i < lines.len() {
        return Err(alloc::format!("yaml line {}: unexpected content after document", lines[i].no));
    }
    Ok(v)
}

/// The block that belongs to an empty value (`key:` / `- `): lines indented
/// past `parent`. Returns `Val::Null` when nothing follows.
fn parse_child(lines: &[Line], i: &mut usize, parent: usize) -> Result<Val, String> {
    skip_blanks(lines, i);
    if *i >= lines.len() || lines[*i].ind <= parent {
        return Ok(Val::Null);
    }
    let indent = lines[*i].ind;
    if is_seq_item(&lines[*i].content) {
        parse_seq(lines, i, indent)
    } else if key_colon(&lines[*i].content).is_some() {
        parse_map(lines, i, indent)
    } else {
        Err(alloc::format!(
            "yaml line {}: unsupported block content (multi-line plain scalars are not supported)",
            lines[*i].no
        ))
    }
}

/// Parse a block sequence whose items sit at exactly `indent`.
fn parse_seq(lines: &[Line], i: &mut usize, indent: usize) -> Result<Val, String> {
    let mut out: Vec<Val> = Vec::new();
    loop {
        skip_blanks(lines, i);
        if *i >= lines.len() {
            break;
        }
        let l = &lines[*i];
        if l.ind < indent {
            break;
        }
        if l.ind > indent {
            return Err(alloc::format!("yaml line {}: bad indentation in sequence", l.no));
        }
        if !is_seq_item(&l.content) {
            break;
        }
        let no = l.no;
        let rest = if l.content == "-" { "" } else { l.content[2..].trim_start() };
        *i += 1;
        if rest.is_empty() {
            out.push(parse_child(lines, i, indent)?);
        } else if rest.starts_with('-') && (rest.len() == 1 || rest.as_bytes()[1] == b' ') {
            return Err(alloc::format!("yaml line {}: compact nested sequences are not supported", no));
        } else if rest.starts_with('|') || rest.starts_with('>') {
            let raw = block_scalar(lines, i, indent, rest, no)?;
            out.push(Val::Str(raw));
        } else if rest.starts_with('[') || rest.starts_with('{') {
            out.push(parse_flow(rest, no)?);
        } else if key_colon(rest).is_some() {
            // Compact mapping on the dash line: `- key: value`, siblings at
            // indent + 2 (the width of "- ").
            let inner = indent + 2;
            let colon = key_colon(rest).unwrap();
            let key = unquote_key(trim_end(&rest[..colon]), no)?;
            let value_raw = rest[colon + 1..].trim();
            let v = if value_raw.is_empty() {
                parse_child(lines, i, inner)?
            } else if value_raw.starts_with('|') || value_raw.starts_with('>') {
                Val::Str(block_scalar(lines, i, inner, value_raw, no)?)
            } else if value_raw.starts_with('&') || value_raw.starts_with('*') || value_raw.starts_with('!') {
                return Err(alloc::format!("yaml line {}: anchors, aliases and tags are not supported", no));
            } else {
                parse_scalar(value_raw, no)?
            };
            let mut obj = Obj::new();
            obj.0.push((key, v));
            // Sibling entries of the same item.
            let more = parse_map(lines, i, inner)?;
            if let Val::Obj(m) = more {
                for (k2, v2) in m.0 {
                    if obj.get(&k2).is_some() {
                        return Err(alloc::format!("yaml line {}: duplicate key '{}'", no, k2));
                    }
                    obj.0.push((k2, v2));
                }
            }
            out.push(Val::Obj(obj));
        } else {
            out.push(parse_scalar(rest, no)?);
        }
    }
    Ok(Val::Arr(out))
}

/// Unquote a mapping key (quoted keys must be complete tokens).
fn unquote_key(raw: &str, no: usize) -> Result<String, String> {
    if raw.starts_with('"') {
        let (s, used) = parse_dq(raw, 0, no)?;
        if trim_end(&raw[used..]).is_empty() {
            return Ok(s);
        }
        return Err(alloc::format!("yaml line {}: trailing characters after quoted key", no));
    }
    if raw.starts_with('\'') {
        let (s, used) = parse_sq(raw, 0, no)?;
        if trim_end(&raw[used..]).is_empty() {
            return Ok(s);
        }
        return Err(alloc::format!("yaml line {}: trailing characters after quoted key", no));
    }
    if raw.is_empty() {
        return Err(alloc::format!("yaml line {}: empty key", no));
    }
    if raw.starts_with('&') || raw.starts_with('*') || raw.starts_with('!') {
        return Err(alloc::format!("yaml line {}: anchors, aliases and tags are not supported", no));
    }
    Ok(String::from(raw))
}

/// Parse a block mapping whose entries sit at exactly `indent`.
fn parse_map(lines: &[Line], i: &mut usize, indent: usize) -> Result<Val, String> {
    let mut obj = Obj::new();
    loop {
        skip_blanks(lines, i);
        if *i >= lines.len() {
            break;
        }
        let l = &lines[*i];
        if l.ind < indent {
            break;
        }
        if l.ind > indent {
            return Err(alloc::format!("yaml line {}: bad indentation in mapping", l.no));
        }
        if is_seq_item(&l.content) {
            break;
        }
        let no = l.no;
        let content = l.content.clone();
        let colon = match key_colon(&content) {
            Some(c) => c,
            None => return Err(alloc::format!("yaml line {}: expected 'key: value'", no)),
        };
        let key_raw = trim_end(&content[..colon]);
        let key = unquote_key(key_raw, no)?;
        if obj.get(&key).is_some() {
            return Err(alloc::format!("yaml line {}: duplicate key '{}'", no, key));
        }
        let rest = content[colon + 1..].trim();
        *i += 1;
        let value = if rest.is_empty() {
            parse_child(lines, i, indent)?
        } else if rest.starts_with('|') || rest.starts_with('>') {
            Val::Str(block_scalar(lines, i, indent, rest, no)?)
        } else if rest.starts_with('&') || rest.starts_with('*') || rest.starts_with('!') {
            return Err(alloc::format!("yaml line {}: anchors, aliases and tags are not supported", no));
        } else {
            parse_scalar(rest, no)?
        };
        obj.0.push((key, value));
    }
    Ok(Val::Obj(obj))
}

/// Read a `|` / `>` block scalar: content lines are indented past `parent`.
fn block_scalar(lines: &[Line], i: &mut usize, parent: usize, header: &str, no: usize) -> Result<String, String> {
    let style = header.as_bytes()[0];
    let opts = &header[1..];
    let mut chomp = b'c'; // clip
    let mut explicit = 0usize;
    for c in opts.bytes() {
        match c {
            b'-' | b'+' => chomp = c,
            b'0'..=b'9' => explicit = explicit * 10 + (c - b'0') as usize,
            b' ' => {}
            _ => return Err(alloc::format!("yaml line {}: bad block scalar header", no)),
        }
    }
    // Leading blanks belong to the block only when real content follows.
    let mut probe = *i;
    skip_blanks(lines, &mut probe);
    if probe >= lines.len() || lines[probe].ind <= parent {
        *i = probe;
        return Ok(String::new());
    }
    let content_ind = if explicit > 0 { parent + explicit } else { lines[probe].ind };
    if lines[probe].ind < content_ind {
        return Err(alloc::format!("yaml line {}: bad block scalar indentation", lines[probe].no));
    }
    let mut j = probe;
    let mut body: Vec<String> = Vec::new();
    let mut trailing_blanks = 0usize;
    while j < lines.len() {
        let l = &lines[j];
        if is_blank(l) {
            body.push(String::new());
            trailing_blanks += 1;
            j += 1;
            continue;
        }
        if l.ind <= parent {
            break;
        }
        if l.ind < content_ind {
            return Err(alloc::format!("yaml line {}: bad block scalar indentation", l.no));
        }
        trailing_blanks = 0;
        body.push(String::from(trim_start_n(&l.raw, content_ind)));
        j += 1;
    }
    // Trailing blank lines are structure of the *next* block; drop them.
    while body.last().map(|s| s.is_empty()).unwrap_or(false) {
        body.pop();
        trailing_blanks -= 1;
    }
    *i = j;
    let text = if style == b'>' { fold(&body) } else { body.join("\n") };
    if text.is_empty() {
        return Ok(String::new());
    }
    match chomp {
        b'-' => Ok(text),
        b'+' => {
            let mut s = text;
            for _ in 0..=trailing_blanks {
                s.push('\n');
            }
            Ok(s)
        }
        _ => {
            let mut s = text;
            s.push('\n');
            Ok(s)
        }
    }
}

fn trim_start_n(raw: &str, n: usize) -> &str {
    let b = raw.as_bytes();
    let mut k = 0usize;
    while k < n && k < b.len() && (b[k] == b' ' || b[k] == b'\t') {
        k += 1;
    }
    &raw[k..]
}

/// Fold a `>` block: single newlines between text become spaces, blank lines
/// become newlines.
fn fold(body: &[String]) -> String {
    let mut out = String::new();
    let mut first = true;
    let mut prev_empty = false;
    for l in body {
        if l.is_empty() {
            if !first && !prev_empty {
                out.push('\n');
            }
            prev_empty = true;
        } else {
            if !first && !prev_empty {
                out.push(' ');
            }
            out.push_str(l);
            prev_empty = false;
        }
        first = false;
    }
    out
}

/// Parse an inline value: flow collection, quoted string, or plain scalar.
fn parse_scalar(s: &str, no: usize) -> Result<Val, String> {
    let s = s.trim();
    if s.starts_with('&') || s.starts_with('*') || s.starts_with('!') {
        return Err(alloc::format!("yaml line {}: anchors, aliases and tags are not supported", no));
    }
    if s.starts_with('[') || s.starts_with('{') {
        return parse_flow(s, no);
    }
    if s.starts_with('"') {
        let (text, used) = parse_dq(s, 0, no)?;
        if !s[used..].trim().is_empty() {
            return Err(alloc::format!("yaml line {}: trailing characters after quoted value", no));
        }
        return Ok(Val::Str(text));
    }
    if s.starts_with('\'') {
        let (text, used) = parse_sq(s, 0, no)?;
        if !s[used..].trim().is_empty() {
            return Err(alloc::format!("yaml line {}: trailing characters after quoted value", no));
        }
        return Ok(Val::Str(text));
    }
    Ok(coerce_plain(s))
}

/// YAML 1.2 core scalars plus the YAML 1.1 boolean words config files use.
fn coerce_plain(s: &str) -> Val {
    match s {
        "" | "~" | "null" | "Null" | "NULL" => return Val::Null,
        "true" | "True" | "TRUE" => return Val::Bool(true),
        "false" | "False" | "FALSE" => return Val::Bool(false),
        "yes" | "Yes" | "YES" | "on" | "On" | "ON" => return Val::Bool(true),
        "no" | "No" | "NO" | "off" | "Off" | "OFF" => return Val::Bool(false),
        _ => {}
    }
    if is_json_num(s) {
        if let Some(n) = json::parse_f64(s) {
            return Val::Num(n);
        }
    }
    if let Some(hex) = s.strip_prefix("0x") {
        if !hex.is_empty() && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
            if let Ok(v) = i64::from_str_radix(hex, 16) {
                return Val::Num(v as f64);
            }
        }
    }
    if let Some(oct) = s.strip_prefix("0o") {
        if !oct.is_empty() && oct.bytes().all(|c| (b'0'..=b'7').contains(&c)) {
            if let Ok(v) = i64::from_str_radix(oct, 8) {
                return Val::Num(v as f64);
            }
        }
    }
    Val::Str(String::from(s))
}

/// Does `s` match the JSON number grammar (RFC 8259 §6)?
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

/// Parse a single-line flow collection (`[…]` / `{…}`).
fn parse_flow(s: &str, no: usize) -> Result<Val, String> {
    let b = s.as_bytes();
    let mut pos = 0usize;
    let v = flow_value(s, &mut pos, no)?;
    skip_spaces(b, &mut pos);
    if pos != b.len() {
        return Err(alloc::format!("yaml line {}: trailing characters after flow collection", no));
    }
    Ok(v)
}

fn skip_spaces(b: &[u8], pos: &mut usize) {
    while *pos < b.len() && (b[*pos] == b' ' || b[*pos] == b'\t') {
        *pos += 1;
    }
}

fn flow_value(s: &str, pos: &mut usize, no: usize) -> Result<Val, String> {
    let b = s.as_bytes();
    skip_spaces(b, pos);
    if *pos >= b.len() {
        return Err(alloc::format!("yaml line {}: unexpected end of flow collection", no));
    }
    match b[*pos] {
        b'[' => {
            *pos += 1;
            let mut out: Vec<Val> = Vec::new();
            loop {
                skip_spaces(b, pos);
                if *pos >= b.len() {
                    return Err(alloc::format!("yaml line {}: unterminated flow sequence", no));
                }
                if b[*pos] == b']' {
                    *pos += 1;
                    break;
                }
                out.push(flow_value(s, pos, no)?);
                skip_spaces(b, pos);
                if *pos < b.len() && b[*pos] == b',' {
                    *pos += 1;
                } else if *pos < b.len() && b[*pos] == b']' {
                    *pos += 1;
                    break;
                } else {
                    return Err(alloc::format!("yaml line {}: expected ',' or ']' in flow sequence", no));
                }
            }
            Ok(Val::Arr(out))
        }
        b'{' => {
            *pos += 1;
            let mut obj = Obj::new();
            loop {
                skip_spaces(b, pos);
                if *pos >= b.len() {
                    return Err(alloc::format!("yaml line {}: unterminated flow mapping", no));
                }
                if b[*pos] == b'}' {
                    *pos += 1;
                    break;
                }
                let key = flow_key(s, pos, no)?;
                skip_spaces(b, pos);
                if *pos >= b.len() || b[*pos] != b':' {
                    return Err(alloc::format!("yaml line {}: expected ':' in flow mapping", no));
                }
                *pos += 1;
                let v = flow_value(s, pos, no)?;
                if obj.get(&key).is_some() {
                    return Err(alloc::format!("yaml line {}: duplicate key '{}'", no, key));
                }
                obj.0.push((key, v));
                skip_spaces(b, pos);
                if *pos < b.len() && b[*pos] == b',' {
                    *pos += 1;
                } else if *pos < b.len() && b[*pos] == b'}' {
                    *pos += 1;
                    break;
                } else {
                    return Err(alloc::format!("yaml line {}: expected ',' or '}}' in flow mapping", no));
                }
            }
            Ok(Val::Obj(obj))
        }
        b'"' => {
            let (text, used) = parse_dq(s, *pos, no)?;
            *pos += used;
            Ok(Val::Str(text))
        }
        b'\'' => {
            let (text, used) = parse_sq(s, *pos, no)?;
            *pos += used;
            Ok(Val::Str(text))
        }
        _ => {
            // Plain flow scalars run to the next structural character; a `:`
            // inside them is ordinary text (`http://x`).
            let start = *pos;
            while *pos < b.len() && !matches!(b[*pos], b',' | b']' | b'}') {
                *pos += 1;
            }
            let tok = s[start..*pos].trim();
            if tok.is_empty() {
                Ok(Val::Null)
            } else {
                Ok(coerce_plain(tok))
            }
        }
    }
}

fn flow_key(s: &str, pos: &mut usize, no: usize) -> Result<String, String> {
    let b = s.as_bytes();
    skip_spaces(b, pos);
    if *pos < b.len() && b[*pos] == b'"' {
        let (text, used) = parse_dq(s, *pos, no)?;
        *pos += used;
        return Ok(text);
    }
    if *pos < b.len() && b[*pos] == b'\'' {
        let (text, used) = parse_sq(s, *pos, no)?;
        *pos += used;
        return Ok(text);
    }
    let start = *pos;
    while *pos < b.len() && !matches!(b[*pos], b':' | b',' | b'}' | b']') {
        *pos += 1;
    }
    let key = s[start..*pos].trim();
    if key.is_empty() {
        return Err(alloc::format!("yaml line {}: empty flow key", no));
    }
    Ok(String::from(key))
}

/// Double-quoted scalar starting at `pos`; returns (text, bytes consumed).
fn parse_dq(s: &str, pos: usize, no: usize) -> Result<(String, usize), String> {
    let b = s.as_bytes();
    let mut i = pos + 1;
    let mut out = String::new();
    while i < b.len() {
        match b[i] {
            b'"' => return Ok((out, i + 1)),
            b'\\' => {
                i += 1;
                if i >= b.len() {
                    break;
                }
                match b[i] {
                    b'\\' => out.push('\\'),
                    b'"' => out.push('"'),
                    b'n' => out.push('\n'),
                    b't' => out.push('\t'),
                    b'r' => out.push('\r'),
                    b'0' => out.push('\0'),
                    b'u' => {
                        if i + 4 >= b.len() {
                            return Err(alloc::format!("yaml line {}: bad \\u escape", no));
                        }
                        let hex = &s[i + 1..i + 5];
                        let cp = u32::from_str_radix(hex, 16)
                            .map_err(|_| alloc::format!("yaml line {}: bad \\u escape", no))?;
                        if (0xD800..=0xDFFF).contains(&cp) {
                            return Err(alloc::format!("yaml line {}: surrogate escape", no));
                        }
                        out.push(
                            char::from_u32(cp)
                                .ok_or_else(|| alloc::format!("yaml line {}: bad \\u escape", no))?,
                        );
                        i += 4;
                    }
                    _ => return Err(alloc::format!("yaml line {}: unsupported escape", no)),
                }
                i += 1;
            }
            _ => {
                let start = i;
                while i < b.len() && b[i] != b'"' && b[i] != b'\\' {
                    i += 1;
                }
                out.push_str(&s[start..i]);
            }
        }
    }
    Err(alloc::format!("yaml line {}: unterminated quoted value", no))
}

/// Single-quoted scalar (`''` is a literal `'`).
fn parse_sq(s: &str, pos: usize, no: usize) -> Result<(String, usize), String> {
    let b = s.as_bytes();
    let mut i = pos + 1;
    let mut out = String::new();
    while i < b.len() {
        if b[i] == b'\'' {
            if b.get(i + 1) == Some(&b'\'') {
                out.push('\'');
                i += 2;
                continue;
            }
            return Ok((out, i + 1));
        }
        let start = i;
        while i < b.len() && b[i] != b'\'' {
            i += 1;
        }
        out.push_str(&s[start..i]);
    }
    Err(alloc::format!("yaml line {}: unterminated quoted value", no))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rows(text: &str) -> Vec<Val> {
        decode_rows(text).unwrap()
    }

    fn one(text: &str) -> Val {
        let mut r = rows(text);
        assert_eq!(r.len(), 1, "expected one row from {text:?}");
        r.pop().unwrap()
    }

    #[test]
    fn empty_file_is_zero_rows() {
        assert!(rows("").is_empty());
        assert!(rows("\n\n").is_empty());
        assert!(rows("# just a comment\n").is_empty());
    }

    #[test]
    fn single_mapping_is_one_row() {
        let v = one("name: Ada\nage: 36\nactive: true\n");
        let m = v.as_obj().unwrap();
        assert_eq!(m["name"].as_str(), Some("Ada"));
        assert_eq!(m["age"].as_f64(), Some(36.0));
        assert_eq!(m["active"].as_bool(), Some(true));
    }

    #[test]
    fn multi_document_files_expand_to_rows() {
        let r = rows("---\nid: 1\n---\nid: 2\n---\nid: 3\n");
        assert_eq!(r.len(), 3);
        assert_eq!(r[2].as_obj().unwrap()["id"].as_f64(), Some(3.0));
    }

    #[test]
    fn array_document_expands_like_json() {
        let r = rows("- id: 1\n- id: 2\n");
        assert_eq!(r.len(), 2);
        assert_eq!(r[1].as_obj().unwrap()["id"].as_f64(), Some(2.0));
    }

    #[test]
    fn nested_maps_and_sequences() {
        let v = one("db:\n  host: localhost\n  port: 5432\nreplicas:\n  - a\n  - b\n");
        let m = v.as_obj().unwrap();
        let db = m["db"].as_obj().unwrap();
        assert_eq!(db["host"].as_str(), Some("localhost"));
        assert_eq!(db["port"].as_f64(), Some(5432.0));
        let reps = m["replicas"].as_arr().unwrap();
        assert_eq!(reps.len(), 2);
        assert_eq!(reps[1].as_str(), Some("b"));
    }

    #[test]
    fn compact_sequence_of_mappings() {
        let v = one("services:\n  - name: web\n    port: 80\n  - name: api\n    port: 8080\n");
        let list = v.as_obj().unwrap()["services"].as_arr().unwrap();
        assert_eq!(list.len(), 2);
        assert_eq!(list[1].as_obj().unwrap()["port"].as_f64(), Some(8080.0));
    }

    #[test]
    fn comments_are_stripped_but_hashes_in_strings_survive() {
        let v = one("tag: '#hashtag'  # trailing comment\n# full line\nother: a # b\n");
        let m = v.as_obj().unwrap();
        assert_eq!(m["tag"].as_str(), Some("#hashtag"));
        assert_eq!(m["other"].as_str(), Some("a"));
    }

    #[test]
    fn quoted_scalars_stay_strings() {
        let v = one("a: \"42\"\nb: '7'\nc: 42\n");
        let m = v.as_obj().unwrap();
        assert_eq!(m["a"].as_str(), Some("42"));
        assert_eq!(m["b"].as_str(), Some("7"));
        assert_eq!(m["c"].as_f64(), Some(42.0));
    }

    #[test]
    fn yaml11_boolean_words_and_hex() {
        let v = one("a: yes\nb: off\nc: 0x1F\nd: null\n");
        let m = v.as_obj().unwrap();
        assert_eq!(m["a"].as_bool(), Some(true));
        assert_eq!(m["b"].as_bool(), Some(false));
        assert_eq!(m["c"].as_f64(), Some(31.0));
        assert!(matches!(m["d"], Val::Null));
    }

    #[test]
    fn flow_collections() {
        let v = one("tags: [a, b, c]\npoint: {x: 1, y: 2}\n");
        let m = v.as_obj().unwrap();
        assert_eq!(m["tags"].as_arr().unwrap().len(), 3);
        assert_eq!(m["point"].as_obj().unwrap()["y"].as_f64(), Some(2.0));
    }

    #[test]
    fn block_scalars_literal_and_folded() {
        let v = one("script: |\n  line1\n  line2\nfolded: >\n  a\n  b\n");
        let m = v.as_obj().unwrap();
        assert_eq!(m["script"].as_str(), Some("line1\nline2\n"));
        assert_eq!(m["folded"].as_str(), Some("a b\n"));
        let v2 = one("s: |-\n  x\n  y\n");
        assert_eq!(v2.as_obj().unwrap()["s"].as_str(), Some("x\ny"));
    }

    #[test]
    fn urls_and_colons_in_values() {
        let v = one("url: http://example.com/x\nnote: a: b\n");
        let m = v.as_obj().unwrap();
        assert_eq!(m["url"].as_str(), Some("http://example.com/x"));
        assert_eq!(m["note"].as_str(), Some("a: b"));
    }

    #[test]
    fn anchors_are_rejected_with_a_line_number() {
        let err = decode_rows("base: &x 1\n").unwrap_err();
        assert!(err.contains("line 1"), "{err}");
        assert!(err.contains("anchor"), "{err}");
        let err = decode_rows("ok: 1\nuse: *x\n").unwrap_err();
        assert!(err.contains("line 2"), "{err}");
    }

    #[test]
    fn duplicate_keys_error() {
        assert!(decode_rows("a: 1\na: 2\n").is_err());
    }

    #[test]
    fn scalar_document_wraps_as_dollar_zero() {
        let r = rows("hello\n");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].as_obj().unwrap()["$0"].as_str(), Some("hello"));
    }

    #[test]
    fn empty_values_are_null() {
        let v = one("a:\nb: 1\n");
        let m = v.as_obj().unwrap();
        assert!(matches!(m["a"], Val::Null));
    }
}
