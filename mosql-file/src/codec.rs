//! File-format codecs: `ndjson`, `json`, `csv`, `tsv`, `txt`.
//!
//! Every format is decoded into a `Vec<Val::Obj>` (a "table") and encoded back
//! the same way. CSV/TSV parsing is RFC-4180 compliant (quoted commas, escaped
//! `""` quotes and newlines inside quotes); TXT splits whitespace or a custom
//! delimiter. Mutating operations persist through [`save_atomic`], which writes
//! `<path>.tmp.<pid>` and renames it over the target.

use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;

use crate::json::{self, Obj, Val};
use crate::sys;

/// Flat-file formats understood by the tool.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Ndjson,
    Json,
    Csv,
    Tsv,
    Txt,
    /// YAML (v1 read-only: decoded whole, writes refused in `save_atomic`).
    Yaml,
    /// TOON (read-write; spec v4.4 working draft).
    Toon,
}

impl Format {
    pub fn from_extension(ext: &str) -> Option<Format> {
        match ext.to_ascii_lowercase().as_str() {
            "ndjson" | "jsonl" => Some(Format::Ndjson),
            "json" => Some(Format::Json),
            "csv" => Some(Format::Csv),
            "tsv" => Some(Format::Tsv),
            "txt" => Some(Format::Txt),
            "yaml" | "yml" => Some(Format::Yaml),
            "toon" => Some(Format::Toon),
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
            "yaml" | "yml" => Some(Format::Yaml),
            "toon" => Some(Format::Toon),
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
            Format::Yaml => "yaml",
            Format::Toon => "toon",
        }
    }

    pub fn name(self) -> &'static str {
        self.extension()
    }

    /// Formats addressed by rows+header (a "flat table").
    pub fn is_flat(self) -> bool {
        matches!(self, Format::Csv | Format::Tsv | Format::Txt)
    }
}

/// Decoder options shared by the CLI and the `--stdio` engine.
#[derive(Clone, Debug)]
pub struct ReadOpts {
    pub delimiter: Option<char>,
    pub no_header: bool,
    pub raw: bool,
    /// `--raw` only applies to input: numbers added by updates must still be
    /// written as numbers even though loaded cells remain strings.
    pub raw_input_only: bool,
    /// Upper bound on decoded rows (`Some(n)` lets flat-file scans stop early).
    pub max_rows: Option<usize>,
}

impl Default for ReadOpts {
    fn default() -> Self {
        ReadOpts { delimiter: None, no_header: false, raw: false, raw_input_only: true, max_rows: None }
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
        Format::Ndjson => {
            let mut docs: Vec<Val> = Vec::new();
            let (header, _, _) =
                scan_source(crate::sys::FileSource::Memory(text.as_bytes().to_vec()), format, opts, None, &mut |doc: &Val| {
                    docs.push(doc.clone());
                    Ok(Flow::Continue)
                })?;
            Ok(Table { docs, header, format })
        }
        Format::Json => decode_json(text),
        Format::Yaml => Ok(table_of(crate::yaml::decode_rows(text)?, Format::Yaml)),
        Format::Toon => Ok(table_of(crate::toon::decode_rows(text)?, Format::Toon)),
        Format::Csv | Format::Tsv | Format::Txt => {
            // There is exactly one CSV/TSV/TXT reader: it streams from a file or
            // from an in-memory buffer.
            let mut docs: Vec<Val> = Vec::new();
            let source = crate::sys::FileSource::Memory(text.as_bytes().to_vec());
            let (header, _, _) = scan_source(source, format, opts, None, &mut |doc: &Val| {
                docs.push(doc.clone());
                Ok(Flow::Continue)
            })?;
            Ok(Table { docs, header, format })
        }
    }
}

/// Read only the header/metadata of a file without decoding its rows.
///
/// Returns `None` when the format carries its header in the first parsed
/// document (`json`, or `ndjson` whose rows all start on line 1).
pub fn header_of(path: &str, format: Format, opts: &ReadOpts) -> Result<Option<Vec<String>>, String> {
    match format {
        Format::Csv | Format::Tsv => {
            // The header is known after the very first record.
            let mut header: Option<Vec<String>> = None;
            if let Ok((scanned, _, _)) = scan_file(path, format, opts, Some(1), &mut |_doc: &Val| Ok(Flow::Continue)) {
                header = scanned;
            }
            if header.is_none() {
                let bytes = sys::read_file_prefix(path, 64 * 1024)?;
                header = ctx_header(format, &bytes, opts)?.or_else(|| decode(&bytes, format, opts).ok().and_then(|t| t.header));
            }
            Ok(header)
        }
        _ => Ok(None),
    }
}

fn ctx_header(format: Format, bytes: &[u8], opts: &ReadOpts) -> Result<Option<Vec<String>>, String> {
    match format {
        Format::Csv | Format::Tsv => {
            let text = String::from_utf8_lossy(bytes);
            let delimiter = if format == Format::Tsv { '\t' } else { opts.delimiter.unwrap_or(',') };
            let mut rows = parse_delimited(&text, delimiter).into_iter();
            let header = if opts.no_header { None } else { rows.next() };
            Ok(match header {
                Some(h) => Some(h),
                None => None,
            })
        }
        _ => Ok(None),
    }
}

/// Stream a file, calling `on_doc` for each decoded document.
///
/// Flat formats (NDJSON/CSV/TSV/TXT) are read line-by-line so peak memory stays
/// proportional to one row rather than the whole table. Returns the header (for
/// flat formats), the number of documents visited and whether the file was read
/// to the end.
pub fn scan_file(
    path: &str,
    format: Format,
    opts: &ReadOpts,
    max_rows: Option<usize>,
    on_doc: &mut dyn FnMut(&Val) -> Result<Flow, String>,
) -> Result<(Option<Vec<String>>, usize, bool), String> {
    scan_file_filtered(path, format, opts, max_rows, None, on_doc)
}

/// [`scan_file`] with a query prefilter: lines that provably cannot match are
/// skipped without being JSON-parsed.
pub fn scan_file_filtered(
    path: &str,
    format: Format,
    opts: &ReadOpts,
    max_rows: Option<usize>,
    plan: Option<&crate::prefilter::Plan>,
    on_doc: &mut dyn FnMut(&Val) -> Result<Flow, String>,
) -> Result<(Option<Vec<String>>, usize, bool), String> {
    if matches!(format, Format::Json | Format::Yaml | Format::Toon) {
        let bytes = sys::read_file(path)?;
        return scan_source_filtered(sys::FileSource::Memory(bytes), format, opts, max_rows, plan, on_doc);
    }
    // A full scan of an NDJSON file is dominated by per-chunk read syscalls
    // (~66 MB at 64 KB per call). One buffered read is ~20 ms and lets the line
    // splitter run over a flat buffer, so prefer it whenever the scan is not
    // expected to stop early.
    if format == Format::Ndjson && max_rows.is_none() {
        if let Ok(bytes) = sys::read_file(path) {
            return scan_source_filtered(sys::FileSource::Memory(bytes), format, opts, max_rows, plan, on_doc);
        }
    }
    let file = sys::open_lines(path)?;
    scan_source_filtered(file, format, opts, max_rows, plan, on_doc)
}

pub fn scan_source(
    source: sys::FileSource,
    format: Format,
    opts: &ReadOpts,
    max_rows: Option<usize>,
    on_doc: &mut dyn FnMut(&Val) -> Result<Flow, String>,
) -> Result<(Option<Vec<String>>, usize, bool), String> {
    scan_source_filtered(source, format, opts, max_rows, None, on_doc)
}

pub fn scan_source_filtered(
    source: sys::FileSource,
    format: Format,
    opts: &ReadOpts,
    max_rows: Option<usize>,
    plan: Option<&crate::prefilter::Plan>,
    on_doc: &mut dyn FnMut(&Val) -> Result<Flow, String>,
) -> Result<(Option<Vec<String>>, usize, bool), String>
{
    // Whole-text formats (`.json`, `.yaml`, `.toon`): decode it whole (only
    // reachable with a memory source — `scan_file_filtered` slurps the file).
    if matches!(format, Format::Json | Format::Yaml | Format::Toon) {
        if let sys::FileSource::Memory(bytes) = source {
            let table = decode(&bytes, format, opts)?;
            let total = table.docs.len();
            for doc in &table.docs {
                on_doc(doc)?;
            }
            return Ok((table.header, total, true));
        }
        return Err(String::from("internal: whole-text formats need a memory source"));
    }

    if format == Format::Ndjson {
        if let Some(plan) = plan {
            // Chunked fast path: one vectorized needle pass per 256 KB window,
            // then frame the lines inside it by hand. It needs the whole buffer
            // in memory, so an fd falls through to the incremental loop below.
            if matches!(source, sys::FileSource::Memory(_)) {
                // The inner `Result` is `Err(())` only for a non-memory source,
                // which the `matches!` above has already excluded.
                if let Ok(result) = scan_ndjson_chunked(source, plan, max_rows, on_doc)? {
                    return Ok(result);
                }
                return Err(String::from("internal: chunked scan rejected a memory source"));
            }
        }
    }

    let mut lines = sys::LineStream::new(source);
    let mut header: Option<Vec<String>> = None;
    let mut buf = String::new();
    let mut visited = 0usize;
    let mut truncated = false;
    let mut line_no = 0usize;
    let mut idx = 0usize;

    // Whether the first content line has been seen (BOM stripping target).
    let mut saw_content = false;

    // Delimited state
    let mut field_names: Vec<String> = Vec::new();
    // Query fields resolved to column indices, plus the scratch doc they are
    // written into. Built once, after the header line is read.
    // (projection, scratch doc, scratch cell vector)
    let mut projection: Option<(crate::columns::Projection, Val, Vec<String>)> = None;
    // The query the prefilter plan was compiled from, if any. It rides along on
    // the plan so the scan signature does not need a parameter just for it.
    let query: Option<&Val> = plan.and_then(|p| p.query());
    let mut pending: Vec<Vec<String>> = Vec::new();
    let mut pending_width: usize = 0;
    let delimiter = match format {
        Format::Tsv => '\t',
        Format::Csv => opts.delimiter.unwrap_or(','),
        _ => '\t',
    };

    if format == Format::Ndjson {
        // Fast path: raw line slices, no per-line `String` copy.
        while let Some(raw) = lines.next_line()? {
            line_no += 1;
            let mut line = match core::str::from_utf8(raw) {
                Ok(l) => l.trim_matches(|c: char| c == '\r' || c == '\n'),
                Err(_) => return Err(alloc::format!("line {}: invalid UTF-8", line_no)),
            };
            // See the delimited reader below: strip before the empty check so a
            // BOM-only line is treated as blank.
            if !saw_content {
                line = line.strip_prefix('\u{feff}').unwrap_or(line);
            }
            if line.is_empty() {
                continue;
            }
            saw_content = true;
            if let Some(plan) = plan {
                if !plan.may_match_bytes(line.as_bytes()) {
                    continue;
                }
            }
            let v = match json::parse(line) {
                Ok(v) => v,
                Err(e) => {
                    // A crash mid-append leaves a half-written final record
                    // with no trailing newline: it never completed, so it
                    // never existed — drop it. A bad line with more data
                    // after it is real corruption and still fails loudly.
                    let msg = alloc::format!("line {}: {}", line_no, e);
                    if lines.next_line()?.is_none() {
                        continue;
                    }
                    return Err(msg);
                }
            };
            let doc = normalize_doc(v);
            if header.is_none() {
                if let Val::Obj(map) = &doc {
                    header = Some(map.keys().cloned().collect());
                }
            }
            visited += 1;
            if on_doc(&doc)? == Flow::Break {
                truncated = true;
                break;
            }
            idx += 1;
            if let Some(cap) = max_rows {
                if cap > 0 && idx >= cap {
                    truncated = true;
                    break;
                }
            }
        }
        return Ok((header, visited, !truncated));
    }

    loop {
        let got = lines.read_line(&mut buf)?;
        if !got {
            break;
        }
        line_no += 1;
        let mut line = buf.trim_matches(|c: char| c == '\r' || c == '\n');
        // A UTF-8 BOM must be dropped from the first *content* line, or the
        // first column name becomes "\u{feff}id" and every query for `id`
        // misses. `decode()` strips it up front, but the streaming path only
        // trimmed line endings -- so `find`/`find-one` over a BOM-prefixed
        // file silently saw no first column at all.
        //
        // Doing this *before* the empty check means a stray BOM on its own
        // line counts as a blank line rather than an empty header, and the
        // flag stays unset so the real header is still the one stripped.
        if !saw_content {
            line = line.strip_prefix('\u{feff}').unwrap_or(line);
        }
        if line.is_empty() {
            continue;
        }
        saw_content = true;
        match format {
            Format::Ndjson => {
                // Window: skip lines that cannot match before paying for JSON.
                if let Some(plan) = plan {
                    if !plan.may_match_bytes(line.as_bytes()) {
                        continue;
                    }
                }
                let v = match json::parse(line) {
                    Ok(v) => v,
                    Err(e) => {
                        // Same torn-tail rule as the fast path: an
                        // unterminated final record at EOF is crash damage.
                        let msg = alloc::format!("line {}: {}", line_no, e);
                        let mut peek = alloc::string::String::new();
                        if !lines.read_line(&mut peek)? {
                            continue;
                        }
                        return Err(msg);
                    }
                };
                let doc = normalize_doc(v);
                if header.is_none() {
                    if let Val::Obj(map) = &doc {
                        header = Some(map.keys().cloned().collect());
                    }
                }
                visited += 1;
                // Honour the callback's stop. `max_rows` is a bound on
                // *scanned* rows, but the caller's decision to stop is about
                // *matched* ones -- the query is evaluated inside the
                // callback. Dropping this meant a capped scan only stopped at
                // the row bound, which for a selective filter is far too late.
                if on_doc(&doc)?.into_flow() == Flow::Break {
                    truncated = true;
                    break;
                }
                idx += 1;
            }
            Format::Csv | Format::Tsv => {
                // Cheapest test first: judge the raw line against the queried
                // columns without splitting it. This is the hot path for a
                // projected scan -- on a 55 MB CSV it is ~4.6x faster than
                // splitting every cell just to look at one of them.
                if let (Some((proj, scratch, cells)), Some(q)) = (projection.as_mut(), query) {
                    match proj.try_line(cells, scratch, q, line, opts.raw) {
                        Some(Ok(false)) => {
                            visited += 1;
                            continue;
                        }
                        Some(Ok(true)) => {
                            // The query passes on the projected columns; fall
                            // through and build the row for the callback.
                        }
                        Some(Err(e)) => return Err(alloc::format!("line {}: {}", line_no, e)),
                        // Could not judge it from the raw line; the split below
                        // will decide.
                        None => {}
                    }
                }
                // Use the same RFC-4180 reader by re-parsing this chunk; a
                // quoted cell containing a newline is stitched until balanced.
                let mut chunk = alloc::string::String::from(line);
                while !quotes_balanced(&chunk) {
                    let mut more = alloc::string::String::new();
                    if !lines.read_line(&mut more)? {
                        break;
                    }
                    chunk.push('\n');
                    chunk.push_str(more.trim_end_matches(|c| c == '\r' || c == '\n'));
                }
                let mut rows_now = parse_delimited(&chunk, delimiter);
                pending_width = pending_width.max(rows_now.len());
                pending.append(&mut rows_now);
                // First record is the header unless --no-header.
                if header.is_none() {
                    let first = pending.first().cloned();
                    match first {
                        Some(h) if !opts.no_header => {
                            field_names = h;
                            pending.remove(0);
                        }
                        Some(_) => {
                            let width = pending.iter().map(|r| r.len()).max().unwrap_or(0);
                            field_names = (1..=width)
                                .map(|i| {
                                    let mut s = alloc::string::String::from("$");
                                    sys::push_u64(&mut s, i as u64);
                                    s
                                })
                                .collect();
                        }
                        None => {}
                    }
                    header = Some(field_names.clone());
                    // Resolve the query's fields to column positions once, now
                    // that the header is known, so rows can be tested without
                    // building (and throwing away) a full document each time.
                    if let Some(q) = query {
                        if let Some(p) = crate::columns::Projection::compile(q, &field_names, delimiter) {
                            let scratch = p.scratch();
                            projection = Some((p, scratch, Vec::new()));
                        }
                    }
                }
                for row in pending.drain(..) {
                    if row.len() == 1 && row[0].is_empty() {
                        continue;
                    }
                    // Test the projected columns first: when they already rule
                    // the row out, the full document (a cloned key per cell) is
                    // never built at all.
                    if let (Some((proj, scratch, _)), Some(q)) = (projection.as_mut(), query) {
                        let ok = match proj.matches_row(scratch, q, &row, opts.raw) {
                            Ok(ok) => ok,
                            // A malformed query must fail here exactly as it
                            // would in the callback below.
                            Err(e) => return Err(alloc::format!("line {}: {}", line_no, e)),
                        };
                        if !ok {
                            visited += 1;
                            continue;
                        }
                    }
                    let mut m = Obj::new();
                    for (i, cell) in row.into_iter().enumerate() {
                        let key = match field_names.get(i) {
                            Some(k) => k.clone(),
                            None => {
                                let mut s = alloc::string::String::from("$");
                                sys::push_u64(&mut s, (i + 1) as u64);
                                s
                            }
                        };
                        let val = if opts.raw { Val::Str(cell) } else { coerce_cell(&cell) };
                        m.insert(key, val);
                    }
                    let doc = Val::Obj(m);
                    visited += 1;
                    // Same as the NDJSON branch: the stop signal comes from the
                    // callback, because only it has evaluated the query. The
                    // row bound below is a backstop, not the trigger.
                    if on_doc(&doc)?.into_flow() == Flow::Break {
                        truncated = true;
                        // Leaves the `for` over the rows decoded from this
                        // line; the check below then ends the scan. Breaking
                        // only this loop would go on reading lines and calling
                        // the callback, which has already said it is done.
                        break;
                    }
                    idx += 1;
                }
            }
            Format::Txt => {
                let mut m = Obj::new();
                m.insert(alloc::string::String::from("$0"), Val::Str(alloc::string::String::from(line)));
                let fields: Vec<&str> = match opts.delimiter {
                    Some(d) => line.split(d).collect(),
                    None => line.split_whitespace().collect(),
                };
                for (i, cell) in fields.iter().enumerate() {
                    let mut key = alloc::string::String::from("$");
                    sys::push_u64(&mut key, (i + 1) as u64);
                    let val = if opts.raw { Val::Str(alloc::string::String::from(*cell)) } else { coerce_cell(cell) };
                    m.insert(key, val);
                }
                let doc = Val::Obj(m);
                visited += 1;
                if on_doc(&doc)?.into_flow() == Flow::Break {
                    truncated = true;
                    break;
                }
                idx += 1;
            }
            Format::Json | Format::Yaml | Format::Toon => unreachable!(),
        }
        if truncated {
            // An inner `break` (the callback's Flow::Break) only leaves the
            // per-line loop; the scan itself has to end here.
            break;
        }
        if let Some(cap) = max_rows {
            if cap > 0 && idx >= cap {
                truncated = true;
                break;
            }
        }
        let _ = line_no;
    }
    Ok((header, visited, !truncated))
}

fn quotes_balanced(text: &str) -> bool {
    let mut quoted = false;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'"' {
            if i + 1 < bytes.len() && bytes[i + 1] == b'"' {
                i += 2;
                continue;
            }
            quoted = !quoted;
        }
        i += 1;
    }
    !quoted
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

/// Build a [`Table`] from whole-document rows, taking the column order from
/// the first appearance of each key across the docs (same rule as JSON).
fn table_of(docs: Vec<Val>, format: Format) -> Table {
    if docs.is_empty() {
        return Table::docs_only(Vec::new(), format);
    }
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
    Table::with_header(docs, order, format)
}

/// Documents must be objects; bare scalars in arrays get wrapped as `{"$0": v}`
/// the same way TXT rows do so nothing is silently dropped.
pub(crate) fn normalize_doc(v: Val) -> Val {
    match v {
        Val::Obj(_) => v,
        other => {
            let mut m = Obj::new();
            m.insert(String::from("$0"), other);
            Val::Obj(m)
        }
    }
}

/// Coerce a cell exactly as the row builder does, honouring `--raw`.
///
/// The streamed projection and the full row builder must agree cell for cell,
/// or a projected match could disagree with the unprojected one. Keeping the
/// branch in one function is what guarantees that.
#[inline]
pub fn coerce_cell_raw(cell: &str, raw: bool) -> Val {
    if raw {
        Val::Str(String::from(cell))
    } else {
        coerce_cell(cell)
    }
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


/// True when `bytes` holds a CR that is not part of a CRLF pair.
pub(crate) fn has_lone_cr(bytes: &[u8]) -> bool {
    for (i, b) in bytes.iter().enumerate() {
        if *b == b'\r' && bytes.get(i + 1) != Some(&b'\n') {
            return true;
        }
    }
    false
}

/// Split unquoted delimited text, without the RFC-4180 machinery.
///
/// Only valid when `text` contains no `"` -- [`parse_delimited`] checks that
/// before calling. Line endings (LF and CRLF) and blank-line skipping match
/// the general reader, so both paths agree row for row.
fn parse_delimited_plain(text: &str, delimiter: char) -> Vec<Vec<String>> {
    let mut rows: Vec<Vec<String>> = Vec::new();
    // `split_terminator` drops only the empty piece after a trailing newline;
    // a blank line inside the data still yields the `[""]` row the general
    // reader produces, so the two paths stay interchangeable.
    for line in text.split_terminator('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        rows.push(line.split(delimiter).map(String::from).collect());
    }
    rows
}

/// RFC-4180 record splitter. Returns rows of raw cell text.
pub fn parse_delimited(text: &str, delimiter: char) -> Vec<Vec<String>> {
    // Fast path: no `"` anywhere means no quoting to honour, so a plain split
    // is equivalent -- and skips both the `Vec<char>` copy and the per-char
    // state machine. This is the common case for machine-written CSV/TSV.
    //
    // A lone CR is the one shape the plain splitter cannot reproduce: the
    // general reader treats it as a record terminator on its own, which no
    // per-line split does. Those (rare) chunks take the slow path.
    if !text.as_bytes().contains(&b'"') && !has_lone_cr(text.as_bytes()) {
        return parse_delimited_plain(text, delimiter);
    }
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
        // `save_atomic` refuses YAML writes before this is reachable; a panic
        // (abort in release) must never truncate the target file.
        Format::Yaml => unreachable!("yaml is read-only"),
        Format::Toon => crate::toon::encode_rows(&table.docs),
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
            // `$0` is the line as written, and it wins whenever it is present:
            // that keeps an untouched row byte-identical, including spacing a
            // re-split could not reproduce. Mutations keep `$0` in step through
            // [`sync_txt_row`], which rebuilds it from the cells -- so a `$set`
            // on `$2` is already reflected here by the time we encode.
            match map.get("$0") {
                Some(Val::Str(raw)) => {
                    out.push_str(raw);
                    out.push('\n');
                }
                _ => {
                    let cells = txt_cells(map);
                    out.push_str(&cells.join(&delim.to_string()));
                    out.push('\n');
                }
            }
        } else {
            out.push_str(&cell_text(Some(doc)));
            out.push('\n');
        }
    }
    out
}

/// The `$1..$n` values of a TXT row, in field order.
///
/// `$0` is deliberately excluded: it is the whole line, and `is_positional_key`
/// accepts it (`$` followed by a digit). Including it would make it both the
/// first cell and the line, duplicating the row.
fn txt_field_values(map: &Obj) -> Vec<&Val> {
    let mut fields: Vec<&(String, Val)> = map
        .iter()
        .filter(|(k, _)| k.as_str() != "$0" && is_positional_key(k))
        .collect();
    fields.sort_by_key(|(k, _)| k[1..].parse::<u64>().unwrap_or(0));
    fields.into_iter().map(|(_, v)| v).collect()
}

/// The `$1..$n` cells of a TXT row, in field order, rendered as text.
fn txt_cells(map: &Obj) -> Vec<String> {
    txt_field_values(map).into_iter().map(|v| cell_text(Some(v))).collect()
}

/// Split a raw TXT line the same way the reader does.
fn split_line(line: &str, delim: char, explicit: bool) -> Vec<String> {
    if explicit {
        line.split(delim).map(String::from).collect()
    } else {
        line.split_whitespace().map(String::from).collect()
    }
}

/// Rebuild a TXT row's `$0` line from its `$1..$n` cells after a mutation.
///
/// `$0` is the raw line and `$1..$n` are its cells: two views of the same row.
/// A `$set` touches one of them, so after applying an update the two disagree
/// and the stale `$0` would win on write. Rebuilding `$0` here keeps them in
/// step. A row whose `$0` is not a string (built by a caller, not decoded from
/// a line) is left alone -- there is nothing to keep in step with.
pub fn sync_txt_row(doc: &mut Val, delimiter: Option<char>) {
    let delim = delimiter.unwrap_or(' ');
    if let Val::Obj(map) = doc {
        let raw_line = match map.get("$0") {
            // No raw line to keep in step with (a caller-built document).
            Some(Val::Str(s)) => s.clone(),
            _ => return,
        };
        let line = {
            let values = txt_field_values(map);
            if values.is_empty() {
                // A row with only `$0`: nothing to rebuild the line from, and
                // overwriting it with "" would blank the line.
                return;
            }
            // `$0` is also the record of how each cell was *written*, which a
            // value alone cannot reproduce: the file's "250.00" coerces to
            // 250, and re-rendering it would silently rewrite the row as
            // "250". Keep the original text for every cell whose value did not
            // change, so editing one field does not reformat the others.
            let original = split_line(&raw_line, delim, delimiter.is_some());
            let mut cells: Vec<String> = Vec::with_capacity(values.len());
            for (i, v) in values.iter().enumerate() {
                match original.get(i) {
                    Some(raw) if &coerce_cell(raw) == *v => cells.push(raw.clone()),
                    _ => cells.push(cell_text(Some(*v))),
                }
            }
            cells.join(&delim.to_string())
        };
        map.insert(String::from("$0"), Val::Str(line));
    }
}

/// How a scan visitor wants to continue.
///
/// `Break` means "no further document can change the answer" — a `find` that
/// already holds `skip + limit` rows, for instance. Returning it lets the
/// scanner stop reading, which is the difference between parsing a whole file
/// to answer `--limit 5` and parsing five matching lines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Flow {
    Continue,
    Break,
}

/// The common case: a visitor that never stops early.
impl From<()> for Flow {
    fn from(_: ()) -> Flow {
        Flow::Continue
    }
}

/// Lets existing `Result<(), String>` visitors keep working unchanged.
pub trait HasRows {
    fn into_flow(self) -> Flow;
}

impl HasRows for () {
    fn into_flow(self) -> Flow {
        Flow::Continue
    }
}

impl HasRows for Flow {
    fn into_flow(self) -> Flow {
        self
    }
}

// ---------------------------------------------------------------------------
// Loading & atomic saving
// ---------------------------------------------------------------------------

/// Load `path` detecting the format from its extension.
pub fn load_file(path: &str, opts: &ReadOpts) -> Result<Table, String> {
    let ext = sys::extension(path);
    let format = Format::from_extension(&ext).ok_or_else(|| {
        alloc::format!(
            "unsupported file extension '.{}' (expected ndjson, jsonl, json, csv, tsv, txt, yaml/yml or toon)",
            ext
        )
    })?;
    let bytes = sys::read_file(path)?;
    decode(&bytes, format, opts)
}

/// True when `docs` carry named fields rather than TXT's positional `$1..$n`.
///
/// TXT is the one format with no field names: a row is a raw line (`$0`) plus
/// its split cells (`$1`, `$2`, ...). `encode_txt` can therefore only re-emit
/// rows it decoded itself. A document whose keys are ordinary names would
/// encode to an *empty* line, and the reader skips empty lines -- the entire
/// collection would come back as zero rows. Refuse instead of losing it.
fn txt_has_named_fields(docs: &[Val]) -> bool {
    docs.iter().any(|doc| match doc {
        Val::Obj(map) => map.iter().any(|(k, _)| !(k == "$0" || is_positional_key(k))),
        _ => false,
    })
}

/// `$1`, `$2`, ... -- the cells `encode_txt` re-joins.
fn is_positional_key(k: &str) -> bool {
    k.len() > 1 && k.starts_with('$') && k[1..].bytes().all(|b| b.is_ascii_digit())
}

/// True when appending rows to this format is a pure suffix write.
///
/// NDJSON is one document per line, and CSV/TSV/JSON-lines are a header plus
/// records, so a new row is `encode(row)` appended at end-of-file. JSON arrays
/// are excluded: their closing `]` is real bytes that an append would strand
/// after the new record.
pub fn can_append(format: Format) -> bool {
    matches!(format, Format::Ndjson | Format::Csv | Format::Tsv)
}

/// Encode `docs` as **rows only**, for appending to an existing file.
///
/// `header` is the on-disk column order for CSV/TSV (from [`header_of`]) and is
/// ignored for NDJSON. The header line is deliberately suppressed: the file
/// already carries one, and [`encode_delimited`] would otherwise repeat it at
/// the append point and corrupt every subsequent read. A brand-new file must
/// therefore be written with [`encode`] instead, which emits header + rows.
pub fn encode_append(docs: &[Val], format: Format, header: Option<&[String]>, opts: &WriteOpts) -> Vec<u8> {
    let rows_only = WriteOpts { delimiter: opts.delimiter, header: false };
    match format {
        Format::Ndjson => encode_ndjson(docs).into_bytes(),
        Format::Csv => encode_delimited(docs, header, ',', &rows_only).into_bytes(),
        Format::Tsv => encode_delimited(docs, header, '\t', &rows_only).into_bytes(),
        // `can_append` gates this; TXT is positional, JSON/YAML are single
        // documents and TOON is canonically re-encoded whole.
        Format::Json | Format::Txt | Format::Yaml | Format::Toon => Vec::new(),
    }
}

/// Persist `table` atomically: write `<path>.tmp.<pid>`, flush, then rename.
pub fn save_atomic(path: &str, table: &Table, opts: &WriteOpts) -> Result<(), String> {
    // YAML is a read-only input format in v1: every write path (insert, update,
    // delete, rename, `--write`) funnels through here, so this one guard
    // refuses all of them before a single byte is written.
    if table.format == Format::Yaml {
        return Err(String::from(
            "yaml files are read-only: mosql can query .yaml and .yml files but cannot write them. \
             Write ndjson, json, csv or tsv instead (e.g. --out data.ndjson).",
        ));
    }
    if table.format == Format::Txt && txt_has_named_fields(&table.docs) {
        return Err(String::from(
            "cannot write named fields to a .txt file: TXT is positional ($0 raw line, $1..$n cells). \
             Write ndjson, json, csv or tsv instead, or keep the -d delimiter form.",
        ));
    }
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
    // The bytes were fsynced by write_file; flush the directory entry too so
    // the rename survives power loss (a no-op where directories cannot sync).
    sys::fsync_dir(path);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ndjson_torn_tail_is_skipped() {
        // Crash mid-append: the final record is half-written and has no
        // newline. It never completed, so it never existed — reads drop it
        // instead of failing on line2.
        let table =
            decode(b"{\"a\":1}\n{\"b\":", Format::Ndjson, &ReadOpts::default()).unwrap();
        assert_eq!(table.docs.len(), 1);
        let s = json::serialize(&table.docs[0]);
        assert!(s.contains("\"a\":1"), "got: {}", s);
    }

    #[test]
    fn ndjson_middle_corruption_still_fails_loudly() {
        // Only the *final* record is treated as a torn tail; garbage with
        // more data after it is real corruption and keeps its line number.
        // `.err()` instead of `.unwrap_err()`: Table does not implement Debug.
        // The relaxed parser accepts bare words (`nope` -> "nope"), so the
        // corrupt line must be structurally broken: `{"x"` never terminates.
        let err = decode(
            b"{\"a\":1}\n{\"x\"\n{\"b\":2}\n",
            Format::Ndjson,
            &ReadOpts::default(),
        )
        .err()
        .expect("middle corruption must not decode");
        assert!(err.contains("line 2"), "unexpected error: {}", err);
    }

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

    /// TXT is positional: it can only write rows it decoded itself. Named
    /// fields would encode to an empty line, and empty lines read back as zero
    /// rows, so the write is refused rather than silently blanking the file.
    #[test]
    fn txt_write_refuses_named_fields() {
        let docs = alloc::vec![Val::object(alloc::vec![("name", Val::str("Ann"))])];
        let table = Table { docs, header: None, format: Format::Txt };
        let dir = std::env::temp_dir().join(alloc::format!("mosql-txt-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("people.txt");
        let path_str = path.to_string_lossy().into_owned();
        let err = save_atomic(&path_str, &table, &WriteOpts::default())
            .expect_err("named fields must not be written to .txt");
        assert!(err.contains("positional"), "error should say why: {err}");
        // Nothing was written, not even a truncated file.
        assert!(!std::path::Path::new(&path_str).exists(), "a refused write must not create the file");
        let _ = std::fs::remove_dir_all(&dir);
    }

    /// `sync_txt_row` is what makes a cell edit reach the file. `$0` is the
    /// whole line and the cells are `$1..$n`; `$set` on a cell leaves `$0`
    /// stale, and `encode_txt` prefers `$0`, so without this the pre-edit line
    /// would be written back and the update would vanish.
    #[test]
    fn txt_rewrites_the_line_when_a_cell_changes() {
        let mut table = decode(b"a 1 x\nb 2 y\n", Format::Txt, &ReadOpts::default()).unwrap();
        if let Val::Obj(map) = &mut table.docs[0] {
            map.insert(String::from("$2"), Val::Num(9.0));
        }
        sync_txt_row(&mut table.docs[0], None);
        let out = String::from_utf8(encode(&table, &WriteOpts::default())).unwrap();
        assert_eq!(out, "a 9 x\nb 2 y\n", "the edited cell must reach the output");
    }

    /// Editing one cell must not reformat the others. `250.00` and `007` are
    /// distinct *values* from `250` and `7`, and their text is only recoverable
    /// from `$0`, so the untouched cells keep their original spelling.
    #[test]
    fn txt_edit_keeps_other_cells_verbatim() {
        let mut table = decode(b"TXN902|2026-12-02|UPI|250.00|FAILED\n", Format::Txt,
                               &ReadOpts { delimiter: Some('|'), ..ReadOpts::default() }).unwrap();
        if let Val::Obj(map) = &mut table.docs[0] {
            map.insert(String::from("$5"), Val::str("RETRY"));
        }
        sync_txt_row(&mut table.docs[0], Some('|'));
        let out = String::from_utf8(encode(&table, &WriteOpts::default())).unwrap();
        assert_eq!(out, "TXN902|2026-12-02|UPI|250.00|RETRY\n",
                   "250.00 must not be rewritten as 250");

        // Same for a leading-zero code someone changed a *different* cell on.
        let mut table = decode(b"a 007 b\n", Format::Txt, &ReadOpts::default()).unwrap();
        if let Val::Obj(map) = &mut table.docs[0] {
            map.insert(String::from("$3"), Val::str("c"));
        }
        sync_txt_row(&mut table.docs[0], None);
        let out = String::from_utf8(encode(&table, &WriteOpts::default())).unwrap();
        assert_eq!(out, "a 007 c\n", "007 must survive an unrelated edit");
    }

    /// An untouched row still round-trips byte-identically -- the line is kept
    /// as written, not re-derived (which would normalise spacing that `$0`
    /// preserved).
    #[test]
    fn txt_keeps_untouched_lines_verbatim() {
        // Two spaces between cells: re-deriving would collapse them to one.
        let body = "a  1 x\nb 2 y\n";
        let table = decode(body.as_bytes(), Format::Txt, &ReadOpts::default()).unwrap();
        let out = String::from_utf8(encode(&table, &WriteOpts::default())).unwrap();
        assert_eq!(out, body, "an untouched row must keep its original spacing");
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

    /// `count_records` must agree with decoding for every format — including
    /// quoted CSV fields containing commas (a header must not be counted, and
    /// must not be subtracted twice either).
    #[test]
    fn count_records_matches_decoding() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-count-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cases: [(&str, &str, Format); 4] = [
            (
                "a.csv",
                "name,age,city\nAnn,30,Chennai\nBob,17,Madurai\n\"Doe, J\",44,Delhi\n",
                Format::Csv,
            ),
            ("b.ndjson", "{\"a\":1}\n\n{\"a\":2}\n{\"a\":3}\n", Format::Ndjson),
            ("c.tsv", "x\ty\n1\t2\n", Format::Tsv),
            ("d.txt", "one two\nthree four\n", Format::Txt),
        ];
        for (name, body, format) in cases {
            let path = dir.join(name);
            std::fs::write(&path, body).unwrap();
            let p = path.to_str().unwrap();
            let mut decoded = 0usize;
            scan_file(p, format, &ReadOpts::default(), None, &mut |_d| {
                decoded += 1;
                Ok(Flow::Continue)
            })
            .unwrap();
            assert_eq!(count_records(p, format).unwrap(), decoded, "count_records disagrees for {}", name);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Stream a pipeline whose leading stages can consume rows one at a time.
///
/// Returns `Ok(None)` when the pipeline starts with a stage that needs the whole
/// input in memory (`$sort`, `$group` without a preceding `$match`, `$unwind`
/// chains, …); the caller then falls back to [`decode`] + `engine::aggregate`.
///
/// The supported shape is: `$match`* `$group`? (`$sort`|`$skip`|`$limit`|
/// `$count`|`$project`)*. `$group` folds straight into accumulators, so peak
/// memory is the group count rather than the row count.
pub fn stream_aggregate(
    path: &str,
    format: Format,
    opts: &ReadOpts,
    pipeline: &Val,
) -> Result<Option<Vec<Val>>, String> {
    let stages = match pipeline.as_arr() {
        Some(s) => s,
        None => return Err(String::from("pipeline must be a JSON array")),
    };
    if stages.is_empty() {
        return Ok(None);
    }
    // Reject shapes the streaming path does not implement, up front.
    let mut seen_group = false;
    for stage in stages {
        let obj = match stage.as_obj() {
            Some(o) => o,
            None => return Err(String::from("each pipeline stage must be an object")),
        };
        if obj.len() != 1 {
            return Ok(None);
        }
        let op = obj.keys().next().map(String::as_str).unwrap_or("");
        match op {
            "$match" if !seen_group => {}
            "$group" if !seen_group => seen_group = true,
            "$sort" | "$skip" | "$limit" | "$count" | "$project" => {}
            _ => return Ok(None),
        }
    }

    // Collect matches (first `$match` chain) and fold `$group` incrementally.
    let mut hits: Vec<Val> = Vec::new();
    let mut grouped: Option<Vec<Val>> = None;
    let mut idx = 0usize;
    let mut match_stage: Option<Val> = None;
    while idx < stages.len() {
        let obj = stages[idx].as_obj().unwrap();
        let (op, arg) = obj.iter().next().unwrap();
        if op == "$match" {
            let combined = match match_stage.take() {
                None => arg.clone(),
                Some(prev) => Val::object(vec![(
                    "$and",
                    Val::Arr(vec![prev, arg.clone()]),
                )]),
            };
            match_stage = Some(combined);
            idx += 1;
            continue;
        }
        break;
    }

    // One prefilter for every scan below, derived from the combined `$match`.
    let plan = match &match_stage {
        Some(q) => crate::prefilter::compile(q),
        None => crate::prefilter::compile(&Val::Null),
    };

    // `$count` immediately after the match chain: stream and count.
    if idx + 1 == stages.len() {
        if let Some(obj) = stages[idx].as_obj() {
            if obj.keys().next().map(String::as_str) == Some("$count") {
                let n = core::cell::Cell::new(0i64);
                scan_file_filtered(path, format, opts, None, Some(&plan), &mut |doc: &Val| {
                    if let Some(query) = &match_stage {
                        if !crate::engine::matches(doc, query)? {
                            return Ok(Flow::Continue);
                        }
                    }
                    n.set(n.get() + 1);
                    Ok(Flow::Continue)
                })?;
                let field = obj.get("$count").and_then(|v| v.as_str()).unwrap_or("count").to_string();
                let out = if n.get() == 0 {
                    Vec::new()
                } else {
                    vec![Val::object(vec![(field.as_str(), Val::int(n.get()))])]
                };
                return Ok(Some(out));
            }
        }
    }

    let group_spec = if idx < stages.len() && stages[idx].as_obj().unwrap().keys().next().unwrap() == "$group" {
        let spec = stages[idx].as_obj().unwrap().get("$group").unwrap().clone();
        idx += 1;
        Some(spec)
    } else {
        None
    };

    if let Some(spec) = &group_spec {
        // Fold in one pass; `engine::group_fold` owns the accumulator logic.
        let mut folder = crate::engine::GroupFolder::new(spec)?;
        scan_file_filtered(path, format, opts, None, Some(&plan), &mut |doc: &Val| {
            if let Some(query) = &match_stage {
                if !crate::engine::matches(doc, query)? {
                    return Ok(Flow::Continue);
                }
            }
            folder.feed(doc)?;
            Ok(Flow::Continue)
        })?;
        grouped = Some(folder.finish()?);
    } else {
        scan_file_filtered(path, format, opts, None, Some(&plan), &mut |doc: &Val| {
            if let Some(query) = &match_stage {
                if !crate::engine::matches(doc, query)? {
                    return Ok(Flow::Continue);
                }
            }
            hits.push(doc.clone());
            Ok(Flow::Continue)
        })?;
    }

    let mut current = grouped.unwrap_or(hits);
    while idx < stages.len() {
        let obj = stages[idx].as_obj().unwrap();
        let (op, arg) = obj.iter().next().unwrap();
        current = match op.as_str() {
            "$project" => {
                let mut out = Vec::with_capacity(current.len());
                for doc in &current {
                    out.push(crate::engine::project(doc, arg)?);
                }
                out
            }
            "$sort" => {
                let keys = crate::engine::parse_sort(arg)?;
                crate::engine::sort_docs(&mut current, &keys);
                current
            }
            "$skip" => {
                let n = arg.as_i64().unwrap_or(0).max(0) as usize;
                current.into_iter().skip(n).collect()
            }
            "$limit" => {
                let n = arg.as_i64().unwrap_or(0).max(0) as usize;
                current.truncate(n);
                current
            }
            "$count" => {
                let field = arg.as_str().unwrap_or("count").to_string();
                if current.is_empty() {
                    Vec::new()
                } else {
                    vec![Val::object(vec![(field.as_str(), Val::int(current.len() as i64))])]
                }
            }
            other => return Err(alloc::format!("unsupported pipeline stage {}", other)),
        };
        idx += 1;
    }
    Ok(Some(current))
}




/// Number of records in a file, without decoding any of them.
///
/// NDJSON/JSON/TXT records are newline-delimited, so this is one buffer pass
/// (plus a handful of block reads for piped input) and a blank-line filter.
pub fn count_records(path: &str, format: Format) -> Result<usize, String> {
    match format {
        Format::Ndjson | Format::Txt => {
            if let Ok(data) = sys::read_file(path) {
                let mut n = 0usize;
                for line in data.split(|b| *b == b'\n') {
                    if line.iter().any(|b| !matches!(b, b' ' | b'\t' | b'\r')) {
                        n += 1;
                    }
                }
                return Ok(n);
            }
            let mut lines = sys::LineStream::new(sys::open_lines(path)?);
            let mut n = 0usize;
            while let Some(raw) = lines.next_line()? {
                if raw.iter().any(|b| !matches!(b, b' ' | b'\t' | b'\r')) {
                    n += 1;
                }
            }
            Ok(n)
        }
        // CSV/TSV: counting records needs only to know where records end, and
        // a record ends at a newline that is not inside quotes. That is a
        // byte scan -- no cells, no coercion, no `Val::Obj`. It used to go
        // through `scan_file`, which built every row just to bump a counter.
        Format::Csv => count_delimited(path, b',', true),
        Format::Tsv => count_delimited(path, b'\t', true),
        // Whole-text formats (JSON array, YAML docs, TOON root) hold N
        // documents, so they still have to be decoded.
        Format::Json | Format::Yaml | Format::Toon => {
            let opts = ReadOpts::default();
            let mut n = 0usize;
            scan_file(path, format, &opts, None, &mut |_d| {
                n += 1;
                Ok(Flow::Continue)
            })?;
            Ok(n)
        }
    }
}

/// Count records in a delimited file with a single byte pass.
///
/// Follows the reader's rules exactly: a record is terminated by an unquoted
/// newline or by a lone CR, `""` inside a quoted field is an escaped quote, and
/// blank lines are not records. `header` drops the first record.
///
/// The point is what it does *not* do: it never splits a line into cells, never
/// coerces a value and never allocates a document. For `count {}` that is the
/// difference between 38 MB/s and disk speed.
fn count_delimited(path: &str, delimiter: u8, header: bool) -> Result<usize, String> {
    // Deliberately ignores `--delimiter`: the delimiter does not affect where a
    // record ends (only a newline does), so the count is the same either way.
    let _ = delimiter;
    let data = match sys::read_file(path) {
        Ok(d) => d,
        // Streaming fallback for a file too big to map/read whole.
        Err(_) => {
            let mut lines = sys::LineStream::new(sys::open_lines(path)?);
            let mut n = 0usize;
            let mut quoted = false;
            while let Some(raw) = lines.next_line()? {
                for &b in raw {
                    if b == b'"' {
                        quoted = !quoted;
                    } else if (b == b'\n' || b == b'\r') && !quoted {
                        n += 1;
                    }
                }
                if !quoted && raw.last().map(|b| *b != b'\n' && *b != b'\r').unwrap_or(false) {
                    n += 1;
                }
            }
            return Ok(if header && n > 0 { n - 1 } else { n });
        }
    };
    let mut n = 0usize;
    let mut quoted = false;
    let mut in_record = false;
    let mut i = 0usize;
    while i < data.len() {
        let b = data[i];
        if b == b'"' {
            // A doubled quote inside a quoted field does not toggle the state.
            if quoted && i + 1 < data.len() && data[i + 1] == b'"' {
                i += 2;
                continue;
            }
            quoted = !quoted;
            in_record = true;
        } else if (b == b'\n' || b == b'\r') && !quoted {
            // CRLF: one terminator, not two.
            if b == b'\r' && i + 1 < data.len() && data[i + 1] == b'\n' {
                i += 1;
            }
            if in_record {
                n += 1;
                in_record = false;
            }
        } else {
            // Any other byte makes the line a record. A whitespace-only line
            // still is one: the reader yields a single cell containing spaces,
            // which only `--raw`-free coercion turns into null -- it is not
            // dropped, so counting must not drop it either.
            in_record = true;
        }
        i += 1;
    }
    // A final record with no trailing newline.
    if in_record {
        n += 1;
    }
    Ok(if header && n > 0 { n - 1 } else { n })
}

/// Scan NDJSON in large windows, filtering whole windows before framing lines.
///
/// Returns `Ok(None)` when the source is not an in-memory buffer.
fn scan_ndjson_chunked(
    source: sys::FileSource,
    plan: &crate::prefilter::Plan,
    max_rows: Option<usize>,
    on_doc: &mut dyn FnMut(&Val) -> Result<Flow, String>,
) -> Result<Result<(Option<Vec<String>>, usize, bool), ()>, String> {
    let data = match source {
        sys::FileSource::Memory(d) => d,
        _ => return Ok(Err(())),
    };
    let cap = max_rows.unwrap_or(0);
    let mut header: Option<Vec<String>> = None;
    let mut visited = 0usize;
    let mut idx = 0usize;
    let mut line_no = 0usize;
    let mut truncated = false;
    let mut saw_content = false;

    const WINDOW: usize = 256 * 1024;
    let mut start = 0usize;
    while start < data.len() {
        // Window boundary: never split a line, so extend to the next newline.
        let mut end = (start + WINDOW).min(data.len());
        if end < data.len() {
            match data[end..].iter().position(|b| *b == b'\n') {
                Some(i) => end += i + 1,
                None => end = data.len(),
            }
        }
        let window = &data[start..end];
        if plan.chunk_may_match(window) {
            let mut pos = 0usize;
            while pos < window.len() {
                // Vectorized newline search; `.position` is scalar and dominated
                // the loop before.
                let at = crate::prefilter::memchr_pub(&window[pos..], b'\n');
                let (line, next) = match at {
                    Some(i) => (&window[pos..pos + i], pos + i + 1),
                    None => (&window[pos..], window.len()),
                };
                pos = next;
                line_no += 1;
                let mut text = match core::str::from_utf8(line) {
                    Ok(t) => t.trim_matches(|c: char| c == '\r'),
                    Err(_) => return Err(alloc::format!("line {}: invalid UTF-8", line_no)),
                };
                // Same BOM rule as the incremental reader: only the first
                // content line can carry one, and JSON would reject it.
                if !saw_content {
                    text = text.strip_prefix('\u{feff}').unwrap_or(text);
                }
                if text.is_empty() {
                    continue;
                }
                saw_content = true;
                if !plan.may_match_bytes(text.as_bytes()) {
                    continue;
                }
                let v = match json::parse(text) {
                    Ok(v) => v,
                    Err(e) => {
                        let msg = alloc::format!("line {}: {}", line_no, e);
                        // No newline after this line in the final window:
                        // the torn tail of a crash mid-append — drop it.
                        if at.is_none() && end == data.len() {
                            continue;
                        }
                        return Err(msg);
                    }
                };
                let doc = normalize_doc(v);
                if header.is_none() {
                    if let Val::Obj(map) = &doc {
                        header = Some(map.keys().cloned().collect());
                    }
                }
                visited += 1;
                if on_doc(&doc)?.into_flow() == Flow::Break {
                    truncated = true;
                    break;
                }
                idx += 1;
                if cap > 0 && idx >= cap {
                    truncated = true;
                    break;
                }
            }
        } else {
            // Count the lines we skipped so error messages keep real line numbers.
            line_no += window.iter().filter(|b| **b == b'\n').count();
        }
        if truncated {
            break;
        }
        start = end;
    }
    Ok(Ok((header, visited, !truncated)))
}
