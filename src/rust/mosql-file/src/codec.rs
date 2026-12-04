//! File-format codecs: `ndjson`, `json`, `csv`, `tsv`, `txt`.
//!
//! Every format is decoded into a `Vec<Val::Obj>` (a "table") and encoded back
//! the same way. CSV/TSV parsing is RFC-4180 compliant (quoted commas, escaped
//! `""` quotes and newlines inside quotes); TXT splits whitespace or a custom
//! delimiter. Mutating operations persist through [`save_atomic`], which writes
//! `<path>.tmp.<pid>` and renames it over the target.

use alloc::collections::BTreeMap;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

use crate::json::{self, Val};
use crate::sys;

/// Flat-file formats understood by the tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ndjson,
    Json,
    Csv,
    Tsv,
    Txt,
}

impl Format {
    pub fn from_extension(ext: &str) -> Option<Format> {
        match ext.to_ascii_lowercase().as_str() {
            "ndjson" | "jsonl" => Some(Format::Ndjson),
            "json" => Some(Format::Json),
            "csv" => Some(Format::Csv),
            "tsv" => Some(Format::Tsv),
            "txt" => Some(Format::Txt),
            _ => None,
        }
    }

    pub fn from_name(name: &str) -> Option<Format> {
        match name.to_ascii_lowercase().as_str() {
            "ndjson" | "jsonl" => Some(Format::Ndjson),
            "json" => Some(Format::Json),
            "csv" => Some(Format::Csv),
            "tsv" => Some(Format::Tsv),
            "txt" => Some(Format::Txt),
            _ => None,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Format::Ndjson => "ndjson",
            Format::Json => "json",
            Format::Csv => "csv",
            Format::Tsv => "tsv",
            Format::Txt => "txt",
        }
    }

    pub fn name(self) -> &'static str {
        self.extension()
    }

    /// Formats addressed by rows+header (a "flat table").
    pub fn is_flat(self) -> bool {
        matches!(self, Format::Csv | Format::Tsv | Format::Txt)
    }

    /// Auto-inject `_id` on insert (opt-in for tabular formats).
    pub fn auto_id_default(self) -> bool {
        matches!(self, Format::Ndjson | Format::Json | Format::Txt)
    }
}

/// Decoder options shared by the CLI and the `--stdio` engine.
#[derive(Clone, Debug)]
pub struct ReadOpts {
    pub delimiter: Option<char>,
    pub no_header: bool,
    pub raw: bool,
    /// `--raw` only applies to input: numbers added by updates must still be
    /// written as numbers even though loaded cells stay strings.
    pub raw_input_only: bool,
}

impl Default for ReadOpts {
    fn default() -> Self {
        ReadOpts { delimiter: None, no_header: false, raw: false, raw_input_only: true }
    }
}

/// Encoder options.
#[derive(Clone, Debug)]
pub struct WriteOpts {
    pub delimiter: Option<char>,
    pub header: bool,
}

impl Default for WriteOpts {
    fn default() -> Self {
        WriteOpts { delimiter: None, header: true }
    }
}

/// A decoded table plus the header order (None for document formats).
pub struct Table {
    pub docs: Vec<Val>,
    pub header: Option<Vec<String>>,
    pub format: Format,
}

impl Table {
    fn docs_only(docs: Vec<Val>, format: Format) -> Table {
        Table { docs, header: None, format }
    }

    /// Document formats have no explicit header, but the discovered key order
    /// is still tracked so CLI output can follow the file's field order.
    fn with_header(docs: Vec<Val>, order: Vec<String>, format: Format) -> Table {
        let header = if order.is_empty() { None } else { Some(order) };
        Table { docs, header, format }
    }
}

// ---------------------------------------------------------------------------
// Decoding
// ---------------------------------------------------------------------------

/// Decode raw file bytes in `format`.
pub fn decode(bytes: &[u8], format: Format, opts: &ReadOpts) -> Result<Table, String> {
    let text = String::from_utf8_lossy(bytes);
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    match format {
        Format::Ndjson => decode_ndjson(text),
        Format::Json => decode_json(text),
        Format::Csv => decode_delimited(text, ',', opts),
        Format::Tsv => decode_delimited(text, '\t', opts),
        Format::Txt => decode_txt(text, opts),
    }
}

fn decode_ndjson(text: &str) -> Result<Table, String> {
    let mut docs: Vec<Val> = Vec::new();
    let mut order: Vec<String> = Vec::new();
    for (idx, line) in text.split('\n').enumerate() {
        let line = line.trim_matches(|c: char| c == '\r' || c.is_whitespace());
        if line.is_empty() {
            continue;
        }
        let v = json::parse(line).map_err(|e| alloc::format!("line {}: {}", idx + 1, e))?;
        let doc = normalize_doc(v);
        if let Val::Obj(map) = &doc {
            for k in map.keys() {
                if !order.iter().any(|x| x == k) {
                    order.push(k.clone());
                }
            }
        }
        docs.push(doc);
    }
    Ok(Table::with_header(docs, order, Format::Ndjson))
}

fn decode_json(text: &str) -> Result<Table, String> {
    if text.trim().is_empty() {
        return Ok(Table::docs_only(Vec::new(), Format::Json));
    }
    let v = json::parse(text)?;
    let docs: Vec<Val> = match v {
        Val::Arr(items) => items.into_iter().map(normalize_doc).collect(),
        other => alloc::vec![normalize_doc(other)],
    };
    let mut order: Vec<String> = Vec::new();
    for doc in &docs {
        if let Val::Obj(map) = doc {
            for k in map.keys() {
                if !order.iter().any(|x| x == k) {
                    order.push(k.clone());
                }
            }
        }
    }
    Ok(Table::with_header(docs, order, Format::Json))
}

/// Documents must be objects; bare scalars in arrays get wrapped as `{"$0": v}`
/// the same way TXT rows do so nothing is silently dropped.
fn normalize_doc(v: Val) -> Val {
    match v {
        Val::Obj(_) => v,
        other => {
            let mut m = BTreeMap::new();
            m.insert(String::from("$0"), other);
            Val::Obj(m)
        }
    }
}

fn decode_delimited(text: &str, delimiter: char, opts: &ReadOpts) -> Result<Table, String> {
    let format = if delimiter == '\t' { Format::Tsv } else { Format::Csv };
    let rows = parse_delimited(text, delimiter);
    let mut rows = rows.into_iter();
    let header = if opts.no_header {
        match rows.next() {
            Some(first) => {
                // Still consume the first record to know the column count.
                rows = {
                    let rest: Vec<Vec<String>> = rows.collect();
                    let mut all = Vec::with_capacity(rest.len() + 1);
                    all.push(first);
                    all.extend(rest);
                    all.into_iter()
                };
                None
            }
            None => None,
        }
    } else {
        rows.next()
    };

    let mut docs = Vec::new();
    let mut collected: Vec<Vec<String>> = Vec::new();
    for row in rows {
        if row.len() == 1 && row[0].is_empty() {
            continue; // blank line
        }
        collected.push(row);
    }

    let field_names: Vec<String> = match &header {
        Some(h) => h.clone(),
        None => {
            let width = collected.iter().map(|r| r.len()).max().unwrap_or(0);
            (1..=width).map(|i| {
                let mut s = String::from("$");
                sys::push_u64(&mut s, i as u64);
                s
            }).collect()
        }
    };

    for row in collected {
        let mut m = BTreeMap::new();
        for (i, cell) in row.into_iter().enumerate() {
            let key = match field_names.get(i) {
                Some(k) => k.clone(),
                None => {
                    let mut s = String::from("$");
                    sys::push_u64(&mut s, (i + 1) as u64);
                    s
                }
            };
            let val = if opts.raw { Val::Str(cell) } else { coerce_cell(&cell) };
            m.insert(key, val);
        }
        docs.push(Val::Obj(m));
    }
    Ok(Table { docs, header: Some(field_names), format })
}

/// Type coercion for CSV/TSV/TXT cells (disabled by `--raw`).
pub fn coerce_cell(cell: &str) -> Val {
    let t = cell.trim();
    if t.is_empty() {
        return Val::Null;
    }
    if t.eq_ignore_ascii_case("true") {
        return Val::Bool(true);
    }
    if t.eq_ignore_ascii_case("false") {
        return Val::Bool(false);
    }
    if t.eq_ignore_ascii_case("null") {
        return Val::Null;
    }
    if let Some(n) = json::parse_f64(t) {
        return Val::Num(n);
    }
    Val::Str(String::from(t))
}

fn decode_txt(text: &str, opts: &ReadOpts) -> Result<Table, String> {
    let mut docs = Vec::new();
    for raw in text.split('\n') {
        let line = raw.trim_end_matches('\r');
        if line.is_empty() {
            continue;
        }
        let mut m = BTreeMap::new();
        m.insert(String::from("$0"), Val::Str(String::from(line)));
        let fields: Vec<&str> = match opts.delimiter {
            Some(d) => line.split(d).collect(),
            None => line.split_whitespace().collect(),
        };
        for (i, cell) in fields.iter().enumerate() {
            let mut key = String::from("$");
            sys::push_u64(&mut key, (i + 1) as u64);
            let val = if opts.raw {
                Val::Str(String::from(*cell))
            } else {
                coerce_cell(cell)
            };
            m.insert(key, val);
        }
        docs.push(Val::Obj(m));
    }
    Ok(Table::docs_only(docs, Format::Txt))
}

/// RFC-4180 record splitter. Returns rows of raw cell text.
pub fn parse_delimited(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let chars: Vec<char> = text.chars().collect();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut cell = String::new();
    let mut in_quotes = false;
    let mut i = 0usize;
    let mut field_started = false;
    while i < chars.len() {
        let c = chars[i];
        if in_quotes {
            if c == '"' {
                if chars.get(i + 1) == Some(&'"') {
                    cell.push('"');
                    i += 2;
                    continue;
                }
                in_quotes = false;
                i += 1;
                continue;
            }
            cell.push(c);
            i += 1;
            continue;
        }
        if c == '"' && !field_started {
            in_quotes = true;
            field_started = true;
            i += 1;
            continue;
        }
        if c == delimiter {
            row.push(cell.clone());
            cell.clear();
            field_started = false;
            i += 1;
            continue;
        }
        if c == '\r' {
            // CRLF line ending
            if chars.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            row.push(cell.clone());
            cell.clear();
            rows.push(core::mem::take(&mut row));
            field_started = false;
            i += 1;
            continue;
        }
        if c == '\n' {
            row.push(cell.clone());
            cell.clear();
            rows.push(core::mem::take(&mut row));
            field_started = false;
            i += 1;
            continue;
        }
        cell.push(c);
        field_started = true;
        i += 1;
    }
    if !cell.is_empty() || !row.is_empty() {
        row.push(cell);
        rows.push(row);
    }
    rows
}

// ---------------------------------------------------------------------------
// Encoding
// ---------------------------------------------------------------------------

/// Encode a table to the bytes that will be written to disk.
pub fn encode(table: &Table, opts: &WriteOpts) -> Vec<u8> {
    let text = match table.format {
        Format::Ndjson => encode_ndjson(&table.docs),
        Format::Json => encode_json(&table.docs),
        Format::Csv => encode_delimited(&table.docs, table.header.as_deref(), ',', opts),
        Format::Tsv => encode_delimited(&table.docs, table.header.as_deref(), '\t', opts),
        Format::Txt => encode_txt(&table.docs, opts),
    };
    text.into_bytes()
}

fn encode_ndjson(docs: &[Val]) -> String {
    let mut out = String::new();
    for doc in docs {
        out.push_str(&json::serialize(doc));
        out.push('\n');
    }
    out
}

fn encode_json(docs: &[Val]) -> String {
    if docs.is_empty() {
        return String::from("[]\n");
    }
    let mut out = String::new();
    out.push_str("[\n");
    for (i, doc) in docs.iter().enumerate() {
        out.push_str(&json::serialize_pretty(doc, 2));
        if i + 1 < docs.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push_str("]\n");
    out
}

/// Header used for a flat table: the stored header (if any) plus every new
/// field discovered in the documents, in first-seen order.
///
/// Documents are ordinary objects (`BTreeMap`, i.e. alphabetically ordered), so
/// newly discovered fields are scanned in document order across *all* rows
/// rather than per-row key order, which keeps appended columns stable.
pub fn union_header(docs: &[Val], stored: Option<&[String]>) -> Vec<String> {
    let mut header: Vec<String> = Vec::new();
    if let Some(h) = stored {
        for k in h {
            if !header.contains(k) {
                header.push(k.clone());
            }
        }
    }
    // Fields added by updates are recorded in `$`-prefixed order first when the
    // header is empty; otherwise document order is good enough.
    for doc in docs {
        if let Val::Obj(map) = doc {
            for k in map.keys() {
                if !header.contains(k) {
                    header.push(k.clone());
                }
            }
        }
    }
    header
}

/// Canonical field order for a flat table: the header on disk wins, then any
/// field not yet in the header in alphabetical order.
pub fn refresh_header(docs: &[Val], stored: Option<&[String]>) -> Option<Vec<String>> {
    stored?;
    Some(union_header(docs, stored))
}

fn encode_delimited(docs: &[Val], header: Option<&[String]>, delimiter: char, opts: &WriteOpts) -> String {
    // Column order: explicit header first (the on-disk schema), then newly
    // introduced fields. The remember-order slot only refines document order
    // when there is no header at all.
    let header = union_header(docs, header);
    let mut out = String::new();
    if opts.header {
        let line: Vec<String> = header.iter().map(|h| quote_cell(h, delimiter)).collect();
        out.push_str(&line.join(&delimiter.to_string()));
        out.push('\n');
    }
    for doc in docs {
        let cells: Vec<String> = header
            .iter()
            .map(|k| {
                let v = crate::engine::get_path(doc, k);
                quote_cell(&cell_text(v), delimiter)
            })
            .collect();
        out.push_str(&cells.join(&delimiter.to_string()));
        out.push('\n');
    }
    out
}

/// Render a cell value as text (booleans lowercase, null empty, numbers plain).
pub fn cell_text(v: Option<&Val>) -> String {
    match v {
        None | Some(Val::Null) => String::new(),
        Some(Val::Bool(true)) => String::from("true"),
        Some(Val::Bool(false)) => String::from("false"),
        Some(Val::Num(n)) => {
            let mut s = String::new();
            json::write_number(&mut s, *n);
            s
        }
        Some(Val::Str(s)) => s.clone(),
        Some(other) => json::serialize(other),
    }
}

fn quote_cell(text: &str, delimiter: char) -> String {
    let needs_quotes = text.contains(delimiter)
        || text.contains('"')
        || text.contains('\n')
        || text.contains('\r');
    if !needs_quotes {
        return String::from(text);
    }
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        if c == '"' {
            out.push('"');
        }
        out.push(c);
    }
    out.push('"');
    out
}

fn encode_txt(docs: &[Val], opts: &WriteOpts) -> String {
    let delim = opts.delimiter.unwrap_or(' ');
    let mut out = String::new();
    for doc in docs {
        if let Val::Obj(map) = doc {
            if let Some(raw) = map.get("$0") {
                if let Val::Str(s) = raw {
                    out.push_str(s);
                    out.push('\n');
                    continue;
                }
            }
            // Re-render from the numbered fields.
            let mut fields: Vec<(&String, &Val)> = map
                .iter()
                .filter(|(k, _)| k.len() > 1 && k.starts_with('$') && k[1..].bytes().all(|b| b.is_ascii_digit()))
                .collect();
            fields.sort_by_key(|(k, _)| k[1..].parse::<u64>().unwrap_or(0));
            let cells: Vec<String> = fields.iter().map(|(_, v)| cell_text(Some(v))).collect();
            out.push_str(&cells.join(&delim.to_string()));
            out.push('\n');
        } else {
            out.push_str(&cell_text(Some(doc)));
            out.push('\n');
        }
    }
    out
}

// ---------------------------------------------------------------------------
// Loading & atomic saving
// ---------------------------------------------------------------------------

/// Load `path` detecting the format from its extension.
pub fn load_file(path: &str, opts: &ReadOpts) -> Result<Table, String> {
    let ext = sys::extension(path);
    let format = Format::from_extension(&ext).ok_or_else(|| {
        alloc::format!("unsupported file extension '.{}' (expected ndjson, jsonl, json, csv, tsv or txt)", ext)
    })?;
    let bytes = sys::read_file(path)?;
    decode(&bytes, format, opts)
}

/// Persist `table` atomically: write `<path>.tmp.<pid>`, flush, then rename.
pub fn save_atomic(path: &str, table: &Table, opts: &WriteOpts) -> Result<(), String> {
    let data = encode(table, opts);
    let mut tmp = String::from(path);
    tmp.push_str(".tmp.");
    sys::push_u64(&mut tmp, sys::pid() as u64);
    sys::write_file(&tmp, &data)?;
    if let Err(_e) = sys::rename_file(&tmp, path) {
        // Windows can refuse to replace an existing target — remove and retry.
        let _ = sys::remove_file(path);
        if let Err(e) = sys::rename_file(&tmp, path) {
            let _ = sys::remove_file(&tmp);
            return Err(e);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn csv_handles_quoted_commas_and_escaped_quotes() {
        let csv = "name,note\n\"Doe, John\",\"said \"\"hi\"\"\"\nAnn,plain\n";
        let table = decode(csv.as_bytes(), Format::Csv, &ReadOpts::default()).unwrap();
        assert_eq!(table.docs.len(), 2);
        let first = table.docs[0].as_obj().unwrap();
        assert_eq!(first["name"].as_str(), Some("Doe, John"));
        assert_eq!(first["note"].as_str(), Some("said \"hi\""));
        let second = table.docs[1].as_obj().unwrap();
        assert_eq!(second["name"].as_str(), Some("Ann"));
    }

    #[test]
    fn csv_newlines_inside_quotes() {
        let csv = "id,body\n1,\"line one\nline two\"\n2,ok\n";
        let table = decode(csv.as_bytes(), Format::Csv, &ReadOpts::default()).unwrap();
        assert_eq!(table.docs.len(), 2);
        assert_eq!(table.docs[0].as_obj().unwrap()["body"].as_str(), Some("line one\nline two"));
    }

    #[test]
    fn csv_coerces_types_unless_raw() {
        let csv = "a,b,c,d,e\n1,true,,3.5,text\n";
        let table = decode(csv.as_bytes(), Format::Csv, &ReadOpts::default()).unwrap();
        let row = table.docs[0].as_obj().unwrap();
        assert_eq!(row["a"], Val::Num(1.0));
        assert_eq!(row["b"], Val::Bool(true));
        assert_eq!(row["c"], Val::Null);
        assert_eq!(row["d"], Val::Num(3.5));
        assert_eq!(row["e"], Val::str("text"));

        let raw = ReadOpts { raw: true, ..ReadOpts::default() };
        let table = decode(csv.as_bytes(), Format::Csv, &raw).unwrap();
        let row = table.docs[0].as_obj().unwrap();
        assert_eq!(row["a"], Val::str("1"));
        assert_eq!(row["c"], Val::str(""));
    }

    #[test]
    fn csv_no_header_uses_numbered_fields() {
        let csv = "Ann,42\nBob,7\n";
        let opts = ReadOpts { no_header: true, ..ReadOpts::default() };
        let table = decode(csv.as_bytes(), Format::Csv, &opts).unwrap();
        assert_eq!(table.docs.len(), 2);
        assert_eq!(table.docs[0].as_obj().unwrap()["$1"].as_str(), Some("Ann"));
        assert_eq!(table.docs[0].as_obj().unwrap()["$2"], Val::Num(42.0));
    }

    #[test]
    fn csv_header_expands_on_new_fields() {
        let docs = alloc::vec![
            Val::object(alloc::vec![("a", Val::int(1)), ("b", Val::str("x"))]),
            Val::object(alloc::vec![("a", Val::int(2)), ("c", Val::Bool(true))]),
        ];
        let table = Table { docs, header: Some(alloc::vec![String::from("a"), String::from("b")]), format: Format::Csv };
        let out = String::from_utf8(encode(&table, &WriteOpts::default())).unwrap();
        assert_eq!(out.lines().next().unwrap(), "a,b,c");
        assert_eq!(out.lines().nth(1).unwrap(), "1,x,");
        assert_eq!(out.lines().nth(2).unwrap(), "2,,true");
    }

    #[test]
    fn tsv_round_trip() {
        let text = "id\tname\n1\tAnn\n";
        let table = decode(text.as_bytes(), Format::Tsv, &ReadOpts::default()).unwrap();
        let out = String::from_utf8(encode(&table, &WriteOpts::default())).unwrap();
        assert_eq!(out, "id\tname\n1\tAnn\n");
    }

    #[test]
    fn txt_splits_whitespace_and_custom_delimiter() {
        let table = decode(b"alice 30 admin\nbob 41 ops\n", Format::Txt, &ReadOpts::default()).unwrap();
        let row = table.docs[0].as_obj().unwrap();
        assert_eq!(row["$0"].as_str(), Some("alice 30 admin"));
        assert_eq!(row["$1"].as_str(), Some("alice"));
        assert_eq!(row["$2"], Val::Num(30.0));

        let opts = ReadOpts { delimiter: Some('|'), ..ReadOpts::default() };
        let table = decode(b"a|b|c\n", Format::Txt, &opts).unwrap();
        assert_eq!(table.docs[0].as_obj().unwrap()["$3"].as_str(), Some("c"));
    }

    #[test]
    fn ndjson_parses_and_skips_blank_lines() {
        let text = "{\"a\":1}\n\n{\"a\":2}\r\n";
        let table = decode(text.as_bytes(), Format::Ndjson, &ReadOpts::default()).unwrap();
        assert_eq!(table.docs.len(), 2);
        assert_eq!(table.docs[1].as_obj().unwrap()["a"], Val::Num(2.0));
    }

    #[test]
    fn json_single_object_wraps_into_array_and_writes_array() {
        let table = decode(b"{\"a\":1}", Format::Json, &ReadOpts::default()).unwrap();
        assert_eq!(table.docs.len(), 1);
        let out = String::from_utf8(encode(&table, &WriteOpts::default())).unwrap();
        assert!(out.starts_with("[\n"));
        assert!(out.trim_end().ends_with(']'));
    }

    #[test]
    fn atomic_save_round_trips_on_disk() {
        let dir = std::env::temp_dir().join("mosql-file-codec-tests");
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("people.csv");
        let path_str = path.to_string_lossy().into_owned();
        let mut table = decode(b"name,age\nAnn,30\n", Format::Csv, &ReadOpts::default()).unwrap();
        if let Val::Obj(map) = &mut table.docs[0] {
            map.insert(String::from("city"), Val::str("Chennai"));
        }
        save_atomic(&path_str, &table, &WriteOpts::default()).unwrap();
        let reloaded = load_file(&path_str, &ReadOpts::default()).unwrap();
        let row = reloaded.docs[0].as_obj().unwrap();
        assert_eq!(row["city"].as_str(), Some("Chennai"));
        let mut header: Vec<String> = reloaded.header.clone().unwrap();
        header.sort();
        assert_eq!(header, alloc::vec!["age", "city", "name"]);
        let _ = std::fs::remove_file(&path);
    }
}
