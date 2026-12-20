//! Target resolution (database directory vs single file vs stdin) and the
//! request executor shared by the CLI and the persistent `--stdio` loop.

use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::codec::{self, Format, ReadOpts, Table, WriteOpts};
use crate::engine;
use crate::json::{self, Obj, Val};
use crate::sys;

/// Order in which a collection name resolves to a file inside `--db <dir>`.
pub const RESOLVE_ORDER: [Format; 5] = [Format::Ndjson, Format::Csv, Format::Tsv, Format::Json, Format::Txt];

/// Where a command reads/writes.
#[derive(Clone, Debug)]
pub enum Target {
    /// `--db <dir> <collection>`
    Db { dir: String, collection: String },
    /// `<file>` (or `-` for stdin).
    File { path: String },
}

impl Target {
    pub fn is_stdin(&self) -> bool {
        matches!(self, Target::File { path } if path == "-")
    }
}

/// Format / behaviour switches collected from CLI flags or the JSON request.
#[derive(Clone, Debug)]
pub struct Options {
    pub select: Option<Val>,
    pub sort: Option<Val>,
    pub skip: Option<i64>,
    pub limit: Option<i64>,
    pub distinct: bool,
    pub upsert: bool,
    pub allow_delete_all: bool,
    pub returning: Option<Val>,
    pub in_format: Option<Format>,
    pub out_format: Option<Format>,
    pub create_format: Option<Format>,
    pub delimiter: Option<char>,
    pub no_header: bool,
    pub raw: bool,
    pub auto_id: bool,
    pub no_id: bool,
    pub dry_run: bool,
    /// `--write <path>`: send results to a file instead of stdout. The format
    /// comes from the path's extension when `--out` is not given.
    pub write_to: Option<String>,
    /// `--sample <n>`: rows `schema` reads before it stops.
    pub sample: Option<i64>,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            select: None,
            sort: None,
            skip: None,
            limit: None,
            distinct: false,
            upsert: false,
            allow_delete_all: false,
            returning: None,
            in_format: None,
            out_format: None,
            create_format: None,
            delimiter: None,
            no_header: false,
            raw: false,
            auto_id: false,
            no_id: false,
            dry_run: false,
            write_to: None,
            sample: None,
        }
    }
}

impl Options {
    fn read_opts(&self) -> ReadOpts {
        ReadOpts {
            delimiter: self.delimiter,
            no_header: self.no_header,
            raw: self.raw,
            raw_input_only: true,
            max_rows: None,
        }
    }

    fn write_opts(&self) -> WriteOpts {
        WriteOpts { delimiter: self.delimiter, header: !self.no_header }
    }
}

/// One command, whether it came from argv or from a `--stdio` JSON line.
#[derive(Clone, Debug)]
pub struct Request {
    pub target: Target,
    pub op: String,
    pub query: Val,
    pub update: Option<Val>,
    pub doc: Option<Val>,
    pub docs: Option<Val>,
    pub pipeline: Option<Val>,
    pub field: Option<String>,
    pub opts: Options,
}

impl Request {
    pub fn new(target: Target, op: &str) -> Request {
        Request {
            target,
            op: String::from(op),
            query: Val::obj(),
            update: None,
            doc: None,
            docs: None,
            pipeline: None,
            field: None,
            opts: Options::default(),
        }
    }
}

/// A resolved on-disk location plus its loaded table.
struct Loaded {
    path: Option<String>,
    table: Table,
}

const COLLECTIONS_COMMAND: &str = "collections";
const DROP_COMMAND: &str = "drop";

/// Run `collections` for a database directory.
pub fn list_collections(dir: &str) -> Result<Val, String> {
    if !sys::is_dir(dir) {
        return Err(alloc::format!("database directory '{}' does not exist", dir));
    }
    let mut names: Vec<String> = Vec::new();
    for entry in sys::list_dir(dir)? {
        let ext = sys::extension(&entry);
        if Format::from_extension(&ext).is_none() {
            continue;
        }
        // `strip_extension` keeps the directory prefix; what we want here is
        // the collection *name*. `list_dir` yields bare names today, so this
        // only mattered on Windows — where `C:\Temp\db\a.ndjson` has no `.`
        // before `ndjson` in the *path* sense and came back whole.
        let base = sys::strip_extension(&sys::file_name(&entry));
        if base.ends_with(".tmp") || base.contains(".tmp.") {
            continue;
        }
        if !names.iter().any(|n| n == &base) {
            names.push(base);
        }
    }
    names.sort();
    Ok(Val::Arr(names.into_iter().map(Val::Str).collect()))
}

/// Delete the resolved file for `<collection>` inside `dir`.
pub fn drop_collection(dir: &str, collection: &str) -> Result<Val, String> {
    let path = resolve_existing(dir, collection)?;
    match path {
        Some(p) => {
            sys::remove_file(&p)?;
            Ok(Val::object(vec![("dropped", Val::Bool(true))]))
        }
        None => Err(alloc::format!("collection '{}' not found in '{}'", collection, dir)),
    }
}

fn resolve_existing(dir: &str, collection: &str) -> Result<Option<String>, String> {
    if collection.is_empty() {
        return Err(String::from("collection name must not be empty"));
    }
    for format in RESOLVE_ORDER {
        let candidate = sys::join(dir, &alloc::format!("{}.{}", collection, format.extension()));
        if sys::is_file(&candidate) {
            return Ok(Some(candidate));
        }
    }
    Ok(None)
}

fn resolve(state: &Request) -> Result<(Option<String>, Format, bool), String> {
    match &state.target {
        Target::File { path } if path == "-" => {
            // `-` reads from stdin; `--in` (or `--format`/`--out`) says how to
            // parse it, otherwise the first character decides: `{`/`[` is JSON,
            // anything else is whitespace-separated text.
            let format = state
                .opts
                .in_format
                .or(state.opts.create_format)
                .or(state.opts.out_format)
                .unwrap_or(Format::Ndjson);
            Ok((None, format, true))
        }
        Target::File { path } => {
            let ext = sys::extension(path);
            let format = Format::from_extension(&ext)
                .or(state.opts.create_format)
                .or(state.opts.in_format)
                .ok_or_else(|| {
                    alloc::format!(
                        "cannot infer format of '{}' (use --format ndjson|json|csv|tsv|txt)",
                        path
                    )
                })?;
            Ok((Some(path.clone()), format, sys::is_file(path)))
        }
        Target::Db { dir, collection } => {
            if let Some(found) = resolve_existing(dir, collection)? {
                let format = Format::from_extension(&sys::extension(&found)).unwrap_or(Format::Ndjson);
                return Ok((Some(found), format, true));
            }
            let format = state.opts.create_format.unwrap_or(Format::Ndjson);
            let path = sys::join(dir, &alloc::format!("{}.{}", collection, format.extension()));
            Ok((Some(path), format, false))
        }
    }
}

fn load(state: &Request) -> Result<Loaded, String> {
    let (path, format, exists) = resolve(state)?;
    let read_opts = state.opts.read_opts();
    if !exists {
        return Ok(Loaded { path, table: Table { docs: Vec::new(), header: None, format } });
    }
    let table = match &path {
        None => {
            // stdin
            let text = sys::read_stdin_to_string()?;
            codec::decode(text.as_bytes(), format, &read_opts)?
        }
        Some(p) => {
            let bytes = sys::read_file(p)?;
            codec::decode(&bytes, format, &read_opts)?
        }
    };
    Ok(Loaded { path, table })
}

fn persist(state: &Request, loaded: &Loaded, docs: Vec<Val>, header: Option<Vec<String>>) -> Result<(), String> {
    if state.opts.dry_run {
        return Ok(());
    }
    let path = match &loaded.path {
        Some(p) => p.clone(),
        None => return Err(String::from("cannot write to stdin")),
    };
    // Auto-create the database directory (and parents) on write.
    if let Target::Db { dir, .. } = &state.target {
        sys::create_dir_all(dir)?;
    }
    let table = Table { docs, header, format: loaded.table.format };
    codec::save_atomic(&path, &table, &state.opts.write_opts())
}

/// True when the query matches every document (`{}` / null).
pub fn is_empty_query(query: &Val) -> bool {
    match query {
        Val::Null => true,
        Val::Obj(m) => m.is_empty(),
        _ => false,
    }
}

fn normalize_projection(spec: Option<&Val>) -> Option<Val> {
    let spec = spec?;
    match spec {
        Val::Str(s) if s.trim() == "*" => None,
        Val::Str(s) => {
            let trimmed = s.trim();
            if trimmed.starts_with('{') || trimmed.starts_with('[') {
                if let Ok(parsed) = json::parse(trimmed) {
                    return Some(parsed);
                }
            }
            let mut names: Vec<Val> = Vec::new();
            for part in trimmed.split(',') {
                let name = part.trim();
                if !name.is_empty() {
                    names.push(Val::Str(String::from(name)));
                }
            }
            if names.is_empty() {
                None
            } else if names.len() == 1 {
                let mut m = Obj::new();
                if let Val::Str(name) = &names[0] {
                    m.insert(name.clone(), Val::int(1));
                }
                Some(Val::Obj(m))
            } else {
                Some(Val::Arr(names))
            }
        }
        Val::Arr(_) | Val::Obj(_) => Some(spec.clone()),
        _ => None,
    }
}

fn returning_projection(opts: &Options) -> Option<Val> {
    normalize_projection(opts.returning.as_ref())
}

fn wants_returning(opts: &Options) -> bool {
    opts.returning.is_some()
}

/// Longest-possible `_id` counter shared by `insert` calls in one process.
static mut ID_COUNTER: u64 = 0;

/// Generate a 24-character lowercase hex id (timestamp + pid + counter + mix).
pub fn gen_id() -> String {
    let millis = sys::now_millis();
    let counter = unsafe {
        ID_COUNTER = ID_COUNTER.wrapping_add(1);
        ID_COUNTER
    };
    let pid = sys::pid() as u64;
    let mut mix = millis
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .wrapping_add(pid.wrapping_mul(0xC2B2_AE3D_27D4_EB4F))
        .wrapping_add(counter.wrapping_mul(0x1656_67B1_9E37_79F9));
    let mut out = String::with_capacity(24);
    push_hex(&mut out, ((millis / 1000) & 0xFFFF_FFFF) as u32, 8);
    push_hex(&mut out, (pid & 0xFFFF) as u32, 4);
    push_hex(&mut out, (counter & 0xFFFF) as u32, 4);
    // Two more 32-bit mixes for the remaining 8 hex chars.
    push_hex(&mut out, (mix >> 32) as u32, 4);
    mix ^= mix >> 29;
    push_hex(&mut out, (mix.wrapping_mul(0xBF58_476D_1CE4_E5B9) >> 32) as u32, 4);
    out
}

fn push_hex(out: &mut String, value: u32, width: usize) {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    for i in (0..width).rev() {
        let nibble = ((value >> (i * 4)) & 0xF) as usize;
        out.push(HEX[nibble] as char);
    }
}

/// Decide whether `_id` should be auto-generated for this insert/upsert.
fn auto_id_enabled(state: &Request, loaded: &Loaded) -> bool {
    if state.opts.no_id {
        return false;
    }
    if state.opts.auto_id {
        return true;
    }
    match loaded.table.format {
        Format::Ndjson | Format::Json => true,
        // Tabular formats have no `_id` unless the file declares one. TXT never
        // does: it is positional, so there is nowhere to put the field.
        Format::Csv | Format::Tsv => loaded
            .table
            .header
            .as_ref()
            .map(|h| h.iter().any(|k| k == "_id"))
            .unwrap_or(false),
        Format::Txt => false,
    }
}

fn ensure_id(state: &Request, loaded: &Loaded, doc: &mut Val) {
    if !auto_id_enabled(state, loaded) {
        return;
    }
    if let Val::Obj(map) = doc {
        let needs = map.get("_id").map(|v| v.is_null()).unwrap_or(true);
        if needs {
            map.insert(String::from("_id"), Val::Str(gen_id()));
        }
    }
}

/// Field order implied by a projection (array order is preserved, objects are
/// alphabetical because JSON objects are unordered).
fn projection_order(proj: &Val) -> Vec<String> {
    match proj {
        Val::Arr(items) => items.iter().filter_map(|v| v.as_str().map(String::from)).collect(),
        Val::Obj(map) => map.keys().cloned().collect(),
        _ => Vec::new(),
    }
}

fn apply_select(state: &Request, docs: Vec<Val>, header: Option<&[String]>) -> Result<Vec<Val>, String> {
    let mut out = match normalize_projection(state.opts.select.as_ref()) {
        None => docs,
        Some(proj) => {
            let preferred = projection_order(&proj);
            let mut out = Vec::with_capacity(docs.len());
            for doc in &docs {
                let mut projected = engine::project(doc, &proj)?;
                if !preferred.is_empty() {
                    engine::reorder_keys(&mut projected, &preferred);
                }
                out.push(projected);
            }
            out
        }
    };
    if state.opts.select.is_none() {
        // Keep the on-disk column order for flat files (`$1,$2,…` order matters)
        // and the discovered key order for document formats.
        if let Some(order) = header {
            if !order.is_empty() {
                for doc in out.iter_mut() {
                    engine::reorder_keys(doc, order);
                }
            }
        }
    }
    Ok(out)
}

fn apply_window(state: &Request, mut docs: Vec<Val>) -> Result<Vec<Val>, String> {
    if let Some(sort) = &state.opts.sort {
        let keys = engine::parse_sort(sort)?;
        engine::sort_docs(&mut docs, &keys);
    }
    // `--distinct` deduplicates *before* the window — SQL SELECT DISTINCT
    // order (unique set, then OFFSET/LIMIT) — so `--limit n` returns n
    // unique docs and `find-one --distinct` sees the deduped stream.
    if state.opts.distinct {
        dedupe(&mut docs);
    }
    if let Some(skip) = state.opts.skip {
        if skip > 0 {
            docs = docs.into_iter().skip(skip as usize).collect();
        }
    }
    if let Some(limit) = state.opts.limit {
        if limit >= 0 {
            docs.truncate(limit as usize);
        }
    }
    Ok(docs)
}

/// Result of one command: the payload plus the field order it should be printed in.
pub struct Outcome {
    pub data: Val,
    pub order: Option<Vec<String>>,
    /// Set by `schema`: printed as an aligned table rather than JSON.
    pub schema: Option<crate::schema::Schema>,
}

impl Outcome {
    fn plain(data: Val) -> Outcome {
        Outcome { data, order: None, schema: None }
    }

    /// `schema` carries the summary itself so the printer can render a table;
    /// `data` stays a plain object for `--out json` / `--stdio` consumers.
    fn schema(summary: crate::schema::Schema) -> Outcome {
        let data = summary.to_val();
        Outcome { data, order: None, schema: Some(summary) }
    }

    fn ordered(data: Val, order: Option<Vec<String>>) -> Outcome {
        Outcome { data, order, schema: None }
    }
}

/// Execute one command and return just the data payload.
pub fn execute(state: &Request) -> Result<Val, String> {
    execute_full(state).map(|o| o.data)
}

/// Execute one command, also reporting the field order to use when rendering.
pub fn execute_full(state: &Request) -> Result<Outcome, String> {
    let op = state.op.as_str();
    match op {
        COLLECTIONS_COMMAND | DROP_COMMAND => {
            let dir = match &state.target {
                Target::Db { dir, .. } => dir.clone(),
                Target::File { path } => {
                    return Err(alloc::format!(
                        "'{}' requires --db <directory> (got file target '{}')",
                        op,
                        path
                    ))
                }
            };
            let data = if op == COLLECTIONS_COMMAND {
                list_collections(&dir)?
            } else {
                let collection = match &state.target {
                    Target::Db { collection, .. } => collection.clone(),
                    _ => String::new(),
                };
                drop_collection(&dir, &collection)?
            };
            Ok(Outcome::plain(data))
        }
        "find" | "find-one" | "count" | "distinct" => read_op(state),
        "schema" => schema_op(state),
        "aggregate" => aggregate_op(state),
        "insert" | "insert-one" | "insert-many" => insert_op(state),
        "update" | "update-one" => update_op(state, op == "update-one"),
        "delete" | "delete-one" => delete_op(state, op == "delete-one"),
        other => Err(alloc::format!("unknown command '{}'", other)),
    }
}

/// Field order implied by a projection: the caller's order for arrays and
/// comma lists; alphabetical for JSON objects (JSON objects are unordered).
fn select_order(spec: Option<&Val>) -> Option<Vec<String>> {
    let spec = spec?;
    let mut order: Vec<String> = Vec::new();
    match spec {
        Val::Arr(items) => {
            for item in items {
                // Nested specs are objects; only flat names define a top-level order.
                if let Val::Str(name) = item {
                    order.push(name.trim_start_matches('-').trim_start_matches('+').into());
                }
            }
        }
        // JSON objects are unordered by definition, so their (sorted) key order
        // is the only stable choice.
        Val::Obj(map) => order.extend(map.keys().cloned()),
        Val::Str(s) if s.trim() == "*" => return None,
        Val::Str(s) => {
            for part in s.split(',') {
                let name = part.trim().trim_start_matches('-').trim_start_matches('+').trim();
                if !name.is_empty() {
                    order.push(String::from(name));
                }
            }
        }
        _ => return None,
    }
    Some(order)
}

/// `schema`: describe the file in one streaming pass.
///
/// The `Outcome` carries both forms: `data` is the `Val::Obj` that `--out
/// json`, `--out ndjson` and `--stdio` consume, and `schema` is the same
/// summary for the human-readable table the CLI prints by default. Rows are
/// never held: memory is proportional to field count, and `sample` caps how
/// many of them are read.
fn schema_op(state: &Request) -> Result<Outcome, String> {
    let (path, format, exists) = resolve(state)?;
    if !exists {
        return Err(alloc::format!("no such file: '{}'", path.unwrap_or_default()));
    }
    let path = path.ok_or_else(|| String::from("schema requires a file on disk (not stdin)"))?;
    let sample = match state.opts.sample {
        Some(n) if n > 0 => n as usize,
        Some(_) => return Err(String::from("--sample expects a positive number of rows")),
        None => crate::schema::DEFAULT_SAMPLE,
    };
    // `read_opts()` carries the format flags (`--raw`, `-d`, `--no-header`);
    // the row cap travels separately as `sample`.
    let opts = state.opts.read_opts();
    let summary = crate::schema::of_file(&path, format, &opts, sample)?;
    Ok(Outcome::schema(summary))
}

fn read_op(state: &Request) -> Result<Outcome, String> {
    let (path, format, exists) = resolve(state)?;
    let header_hint = match &path {
        Some(p) => codec::header_of(p, format, &state.opts.read_opts()).ok().flatten(),
        None => None,
    };
    let order = select_order(state.opts.select.as_ref()).or(header_hint.clone());
    let query = &state.query;

    // (bisect)
    // Everything that does not stream through the scan below: `distinct`,
    // `--distinct`, sorts without a limit, and stdin.
    let full_load = || -> Result<Outcome, String> {
        let loaded = load(state)?;
        let mut matched: Vec<Val> = Vec::new();
        for doc in &loaded.table.docs {
            if engine::matches(doc, query)? {
                matched.push(doc.clone());
            }
        }
        finish_windowed(state, matched, order.clone(), loaded.table.header.as_deref(), header_hint.clone())
    };
    if needs_all_docs(state) {
        return full_load();
    }
    if !exists {
        return finish_windowed(state, Vec::new(), order, header_hint.as_deref(), header_hint.clone());
    }
    let path = match path {
        Some(p) => p,
        None => return full_load(),
    };

    // Early exit: no sort + no distinct + no histogram means we can stop as soon
    // as we will be able to produce the requested number of rows (the safety
    // factor covers documents that may not be unique / mismatching leftovers).
    // `find-one` implies `limit 1`.
    let effective_limit = if state.op == "find-one" {
        Some(state.opts.limit.unwrap_or(1).min(1))
    } else {
        state.opts.limit
    };
    // Sorting is parsed before the scan so `matched_cap` can tell whether an
    // early stop is allowed: with a sort or a distinct, the whole file has to
    // be read before the answer is known.
    let sort_keys = match (&state.opts.sort, state.opts.distinct) {
        (Some(spec), false) => Some(engine::parse_sort(spec)?),
        _ => None,
    };
    // Stop deciding once the window is full -- in the *callback*, on the
    // matched count.
    //
    // This must NOT be pushed down as the scan's max_rows. That bound counts
    // rows *scanned*, while the query is evaluated here, in the callback, so a
    // scan capped at skip+limit stops after that many rows of the file, not
    // that many matches. `find {even:true} --limit 3` then returns two rows.
    // For `find-one {id:500}` the old +1 slack was just enough to hide it on a
    // two-row fixture; without the slack the scan stopped on the header's first
    // data row and returned null. Before that, the same +1 made find-one read
    // the whole 2M-row file hunting for a match it had already found.
    //
    // So: one stop condition, where the predicate is known. The callback checks
    // it before pushing, so it collects at most `cap` documents -- exactly
    // skip+limit, which is all the window needs.
    let matched_cap = if sort_keys.is_none() && !state.opts.distinct && !state.opts.upsert {
        effective_limit
            .filter(|l| *l >= 0)
            .map(|limit| state.opts.skip.unwrap_or(0).max(0) as usize + limit as usize)
    } else {
        None
    };
    // Bounded top-K: sorting with a limit never needs more than skip+limit rows
    // in RAM (the common `--sort … --limit N` shape on large files).
    let heap_keep = match (&sort_keys, state.opts.limit) {
        (Some(_), Some(l)) if l >= 0 => {
            Some(state.opts.skip.unwrap_or(0).max(0) as usize + l as usize)
        }
        _ => None,
    };

    // A count of everything only needs the number of records, so skip decoding
    // entirely (still format-aware: blank lines are not records).
    if state.op == "count" && engine::is_match_all(query) && !state.opts.distinct {
        let mut n = codec::count_records(&path, format)?;
        if let Some(skip) = state.opts.skip {
            if skip > 0 {
                n = n.saturating_sub(skip as usize);
            }
        }
        let n = match state.opts.limit {
            Some(l) if l >= 0 => n.min(l as usize),
            _ => n,
        };
        return Ok(Outcome::plain(Val::int(n as i64)));
    }

    // Skip JSON parsing for lines the query provably cannot match.
    let plan = crate::prefilter::compile(query);
    let mut matched: Vec<Val> = Vec::new();
    let mut hist: alloc::collections::BTreeSet<String> = alloc::collections::BTreeSet::new();
    let mut matched_count = 0usize;
    let (_, _, _complete) = codec::scan_file_filtered(
        &path,
        format,
        &state.opts.read_opts(),
        // No row cap: only the callback knows how many rows have *matched*.
        None,
        Some(&plan),
        &mut |doc: &Val| -> Result<codec::Flow, String> {
            if engine::matches(doc, query)? {
                matched_count += 1;
                match state.op.as_str() {
                    // `count --limit N` reports min(matches, N), so once N
                    // matches are in hand the rest of the file cannot change
                    // the answer. This arm used to be empty, so a limited count
                    // still read to EOF while a limited find stopped early.
                    "count" => {
                        if let Some(limit) = effective_limit {
                            if limit >= 0 && matched_count as i64 >= limit {
                                return Ok(crate::codec::Flow::Break);
                            }
                        }
                    }
                    "distinct" => {
                        let field = state.field.as_deref().unwrap_or("");
                        for value in engine::distinct_one(doc, field) {
                            hist.insert(value.to_json());
                        }
                    }
                    _ => {
                        matched.push(doc.clone());
                        // Full? Stop. This has to be checked *after* pushing:
                        // testing before the push means the scan only stops on
                        // one match more than it needs, so a query with exactly
                        // the required number of matches -- `find-one` on a
                        // unique id, most obviously -- reads to EOF. That is
                        // precisely the 2M-row read that made find-one {id:500}
                        // take 454 ms for a row in the first five hundred.
                        if let Some(cap) = matched_cap {
                            if matched.len() >= cap {
                                // The window is full: nothing later in the file
                                // can change the answer, so stop reading.
                                return Ok(crate::codec::Flow::Break);
                            }
                        }
                        if let (Some(keep), Some(keys)) = (heap_keep, sort_keys.as_ref()) {
                            if matched.len() >= keep.saturating_mul(2).max(1024) {
                                engine::top_k(&mut matched, keys, keep);
                            }
                        }
                    }
                }
            }
            Ok(crate::codec::Flow::Continue)
        },
    )?;
    if let (Some(keep), Some(keys)) = (heap_keep, sort_keys.as_ref()) {
        engine::top_k(&mut matched, keys, keep);
    }

    match state.op.as_str() {
        "count" => {
            // The window over matches is skip-then-limit (README: count
            // respects --skip/--limit); the scan already stops at skip+limit.
            if let Some(skip) = state.opts.skip {
                if skip > 0 {
                    matched_count = matched_count.saturating_sub(skip as usize);
                }
            }
            if let Some(limit) = state.opts.limit {
                if limit >= 0 && matched_count > limit as usize {
                    matched_count = limit as usize;
                }
            }
            Ok(Outcome::plain(Val::int(matched_count as i64)))
        }
        "distinct" => {
            let mut vals: Vec<Val> = Vec::with_capacity(hist.len());
            for key in hist {
                if let Ok(v) = json::parse(&key) {
                    vals.push(v);
                }
            }
            Ok(Outcome::plain(Val::Arr(vals)))
        }
        _ => {
            let header = header_hint.clone();
            finish_windowed(state, matched, order, header_hint.as_deref(), header)
        }
    }
}

/// Does this command need every matching document in memory at once?
fn needs_all_docs(state: &Request) -> bool {
    // A sort with a finite limit keeps only skip+limit rows (bounded top-K),
    // so it does not need the whole table in memory.
    let sort_with_limit = state.opts.sort.is_some()
        && !state.opts.distinct
        && state.opts.limit.filter(|l| *l >= 0).is_some();
    !sort_with_limit && (state.opts.sort.is_some() || state.opts.distinct)
}

fn finish_windowed(
    state: &Request,
    matched: Vec<Val>,
    order: Option<Vec<String>>,
    header: Option<&[String]>,
    header_owned: Option<Vec<String>>,
) -> Result<Outcome, String> {
    match state.op.as_str() {
        "count" => {
            // The same window as find (sort → dedupe → skip → limit), so
            // `count` and `find` can never disagree about which rows count.
            let window = apply_window(state, matched)?;
            Ok(Outcome::plain(Val::int(window.len() as i64)))
        }
        "distinct" => {
            let field = state.field.clone().ok_or_else(|| String::from("distinct requires a field name"))?;
            let window = apply_window(state, matched)?;
            let vals = engine::distinct(&window, &field);
            Ok(Outcome::plain(Val::Arr(vals)))
        }
        _ if state.op == "find-one" => {
            let mut window = apply_window(state, matched)?;
            if window.is_empty() {
                return Ok(Outcome::ordered(Val::Null, order.or(header_owned)));
            }
            window.truncate(1);
            let projected = apply_select(state, window, header)?;
            Ok(Outcome::ordered(projected.into_iter().next().unwrap_or(Val::Null), order.or(header_owned)))
        }
        _ => {
            let window = apply_window(state, matched)?;
            let projected = apply_select(state, window, header)?;
            Ok(Outcome::ordered(Val::Arr(projected), order.or(header_owned)))
        }
    }
}

pub(crate) fn dedupe(docs: &mut Vec<Val>) {
    let mut seen = alloc::collections::BTreeSet::new();
    let mut kept = Vec::with_capacity(docs.len());
    for doc in docs.drain(..) {
        if seen.insert(json::serialize(&doc)) {
            kept.push(doc);
        }
    }
    *docs = kept;
}

/// Load every document of `collection` for a `$lookup` join.
///
/// Free function rather than a closure so the borrowed `dir`/`read_opts` stay
/// tied to `aggregate_op`'s frame: a closure capturing `Option<String>` by
/// reference would be moved into `aggregate_with` and can be needed again when
/// the pipeline is re-run.
fn lookup_docs(dir: Option<&str>, read_opts: &ReadOpts, collection: &str) -> Result<Vec<Val>, String> {
    let dir = dir.ok_or_else(|| String::from("$lookup needs --db <dir> to find the `from` collection"))?;
    let found = resolve_existing(dir, collection)?
        .ok_or_else(|| alloc::format!("$lookup: collection '{}' not found in '{}'", collection, dir))?;
    Ok(codec::load_file(&found, read_opts)?.docs)
}

fn aggregate_op(state: &Request) -> Result<Outcome, String> {
    let pipeline = state
        .pipeline
        .as_ref()
        .ok_or_else(|| String::from("aggregate requires a pipeline array"))?;
    let order = select_order(state.opts.select.as_ref());
    let (path, format, exists) = resolve(state)?;

    // `$lookup.from` is a collection name, resolvable only against a `--db`
    // directory. A file target still runs every other stage; `$lookup` then
    // reports the missing directory instead of an empty join.
    let dir = match &state.target {
        Target::Db { dir, .. } => Some(dir.clone()),
        _ => None,
    };
    let read_opts = state.opts.read_opts();

    if !exists {
        // Each call site gets its own closure: a closure is moved into
        // `aggregate_with`, so one value cannot serve two invocations.
        let join = |collection: &str| lookup_docs(dir.as_deref(), &read_opts, collection);
        let out = engine::aggregate_with(Vec::new(), pipeline, Some(join))?;
        return Ok(Outcome::ordered(Val::Arr(out), order));
    }

    // Stream the input when the pipeline can be fed incrementally: a leading
    // `$match` followed by `$group`/`$count`/`$project`/`$unwind`/`$sort`/
    // `$skip`/`$limit` that do not need the *input* in memory. `$group` folds
    // rows into accumulators, so memory stays proportional to the group count.
    if let Some(path) = &path {
        match codec::stream_aggregate(path, format, &state.opts.read_opts(), pipeline) {
            Ok(Some(out)) => {
                let out = apply_select(state, out, None)?;
                return Ok(Outcome::ordered(Val::Arr(out), order));
            }
            Ok(None) => {}
            Err(e) => return Err(e),
        }
    }

    let loaded = load(state)?;
    let header = loaded.table.header.clone();
    let join = |collection: &str| lookup_docs(dir.as_deref(), &read_opts, collection);
    let out = engine::aggregate_with(loaded.table.docs, pipeline, Some(join))?;
    let out = apply_select(state, out, header.as_deref())?;
    Ok(Outcome::ordered(Val::Arr(out), order))
}

fn collect_insert_docs(state: &Request) -> Result<Vec<Val>, String> {
    let mut docs: Vec<Val> = Vec::new();
    if let Some(docs_val) = &state.docs {
        push_docs(&mut docs, docs_val)?;
    }
    if let Some(doc_val) = &state.doc {
        push_docs(&mut docs, doc_val)?;
    }
    if docs.is_empty() {
        return Err(String::from("insert requires a document or an array of documents"));
    }
    Ok(docs)
}

fn push_docs(out: &mut Vec<Val>, v: &Val) -> Result<(), String> {
    match v {
        Val::Arr(items) => {
            for item in items {
                if !matches!(item, Val::Obj(_)) {
                    return Err(String::from("insert documents must be JSON objects"));
                }
                out.push(item.clone());
            }
        }
        Val::Obj(_) => out.push(v.clone()),
        _ => return Err(String::from("insert documents must be JSON objects")),
    }
    Ok(())
}

/// Try the append fast path for a pure insert.
///
/// Returns `Ok(true)` when the documents were appended and the caller must not
/// run the read-modify-write path. Returns `Ok(false)` to fall back: JSON
/// arrays cannot be appended to, `--dry-run` must not touch the file, and the
/// stdin target has no path. A brand-new file gets its header (CSV/TSV) or
/// nothing (NDJSON) before the records.
///
/// `_id` uniqueness is **not** checked here — scanning for duplicates would
/// read the whole file, which is the cost this path exists to avoid. See the
/// README's "one writer, no unique index" note.
fn try_append(state: &Request, docs: &[Val]) -> Result<bool, String> {
    if state.opts.dry_run {
        return Ok(false);
    }
    let (path, format, exists) = resolve(state)?;
    let Some(path) = path else { return Ok(false) };
    if !codec::can_append(format) {
        return Ok(false);
    }
    if let Target::Db { dir, .. } = &state.target {
        sys::create_dir_all(dir)?;
    }
    let write_opts = state.opts.write_opts();
    let existing_header = if exists {
        codec::header_of(&path, format, &state.opts.read_opts())?
    } else {
        None
    };
    // An existing non-empty file gets rows only; a new (or zero-byte) one needs
    // a complete encode so CSV/TSV carry exactly one header line.
    let mut payload = if exists && sys::file_size(&path) > 0 {
        codec::encode_append(docs, format, existing_header.as_deref(), &write_opts)
    } else {
        let table = Table { docs: docs.to_vec(), header: existing_header, format };
        codec::encode(&table, &write_opts)
    };
    // A file whose last record is not newline-terminated (hand-edited, or
    // written by a tool that omits it) would have the new record welded onto
    // the old one: `{"a":1}` + `{"a":2}` is one corrupt line, not two rows.
    // Only for the append case -- the full encode starts at offset 0.
    if exists && sys::file_size(&path) > 0 && sys::tail_byte(&path) != Some(b'\n') {
        // A final record with no newline is either hand-edited (valid JSON —
        // keep it and terminate it) or a crash mid-append (half a record —
        // fall through to the read-modify-write path, which rewrites the file
        // without the torn tail, atomically).
        if format == codec::Format::Ndjson && !last_record_parses(&path) {
            return Ok(false);
        }
        payload.insert(0, b'\n');
    }
    sys::append_file(&path, &payload)?;
    Ok(true)
}

/// Does the unterminated final record of an NDJSON file parse?
///
/// `false` means a torn tail: invalid UTF-8 cut mid-character, or JSON that
/// stops halfway — damage from a crash while appending. Only reached when the
/// file does not end in a newline, so a healthy append path never pays for it.
fn last_record_parses(path: &str) -> bool {
    let Ok(data) = sys::read_file(path) else { return true; };
    let seg = match data.iter().rposition(|b| *b == b'\n') {
        Some(i) => &data[i + 1..],
        None => &data[..],
    };
    let text = match core::str::from_utf8(seg) {
        Ok(t) => t.trim_matches(|c: char| c == '\r' || c == '\n'),
        Err(_) => return false,
    };
    if text.is_empty() {
        return true;
    }
    json::parse(text).is_ok()
}

fn insert_op(state: &Request) -> Result<Outcome, String> {
    let mut docs = collect_insert_docs(state)?;
    // The append path needs the same generated `_id`s the rewrite path would
    // produce, so `ensure_id` runs against a header-only view of the target.
    // CSV/TSV only get an `_id` when the file already declares one, so the
    // probe carries the real header rather than `None` — otherwise appending
    // to a `.csv` would drop the `_id` the rewrite path would have generated.
    let (path, format, exists) = resolve(state)?;
    let probe_header = match (&path, exists) {
        (Some(p), true) => codec::header_of(p, format, &state.opts.read_opts()).ok().flatten(),
        _ => None,
    };
    let probe = Loaded {
        path: None,
        table: Table { docs: Vec::new(), header: probe_header, format },
    };
    for doc in docs.iter_mut() {
        ensure_id(state, &probe, doc);
    }
    let ids: Vec<Val> = docs
        .iter()
        .map(|d| engine::get_path(d, "_id").cloned().unwrap_or(Val::Null))
        .collect();
    let returning = returning_projection(&state.opts);
    let inserted: Vec<Val> = match &returning {
        Some(proj) => {
            let mut out = Vec::with_capacity(docs.len());
            for doc in &docs {
                out.push(engine::project(doc, proj)?);
            }
            out
        }
        None => docs.clone(),
    };
    let mut result = Obj::new();
    result.insert(String::from("insertedCount"), Val::int(ids.len() as i64));
    result.insert(String::from("insertedIds"), Val::Arr(ids));
    if wants_returning(&state.opts) {
        result.insert(String::from("documents"), Val::Arr(inserted));
    }
    if state.opts.dry_run {
        result.insert(String::from("dryRun"), Val::Bool(true));
        return Ok(Outcome::plain(Val::Obj(result)));
    }
    if try_append(state, &docs)? {
        return Ok(Outcome::plain(Val::Obj(result)));
    }

    let mut loaded = load(state)?;
    for doc in docs.iter_mut() {
        ensure_id(state, &loaded, doc);
    }
    let existing = core::mem::take(&mut loaded.table.docs);
    let mut all = existing;
    all.extend(docs);
    let header = loaded.table.header.clone();
    persist(state, &loaded, all, header)?;
    Ok(Outcome::plain(Val::Obj(result)))
}

fn update_op(state: &Request, single: bool) -> Result<Outcome, String> {
    let update = state
        .update
        .as_ref()
        .ok_or_else(|| String::from("update requires an update document"))?;
    if is_empty_query(&state.query) && !state.opts.allow_delete_all {
        // Updates with an empty query are allowed by MongoDB; the safety guard
        // only covers deletes. Nothing to do here.
    }
    let mut loaded = load(state)?;
    let returning = returning_projection(&state.opts);
    let mut docs = core::mem::take(&mut loaded.table.docs);
    let mut matched = 0usize;
    let mut modified = 0usize;
    let mut affected: Vec<Val> = Vec::new();

    for doc in docs.iter_mut() {
        let is_match = engine::matches(doc, &state.query)?;
        if !is_match {
            continue;
        }
        matched += 1;
        if single && matched > 1 {
            matched -= 1;
            break;
        }
        let mut next = doc.clone();
        let changed = engine::apply_update(&mut next, update)?;
        if changed {
            modified += 1;
            // TXT keeps the raw line in `$0` and the cells in `$1..$n`. A
            // `$set` on a cell updates only the cells, so rebuild the line or
            // the write would put the pre-edit text back.
            if loaded.table.format == Format::Txt {
                codec::sync_txt_row(&mut next, state.opts.delimiter);
            }
        }
        *doc = next;
        match &returning {
            Some(proj) => affected.push(engine::project(doc, proj)?),
            None => affected.push(doc.clone()),
        }
    }

    let mut upserted = 0usize;
    if matched == 0 && state.opts.upsert {
        let mut new_doc = engine::build_upsert_doc(&state.query, update)?;
        ensure_id(state, &loaded, &mut new_doc);
        match &returning {
            Some(proj) => affected.push(engine::project(&new_doc, proj)?),
            None => affected.push(new_doc.clone()),
        }
        docs.push(new_doc);
        upserted = 1;
    }

    let header = loaded.table.header.clone();
    persist(state, &loaded, docs, header)?;

    let mut result = Obj::new();
    result.insert(String::from("matchedCount"), Val::int(matched as i64));
    result.insert(String::from("modifiedCount"), Val::int(modified as i64));
    result.insert(String::from("upsertedCount"), Val::int(upserted as i64));
    if wants_returning(&state.opts) {
        result.insert(String::from("documents"), Val::Arr(affected));
    }
    if state.opts.dry_run {
        result.insert(String::from("dryRun"), Val::Bool(true));
    }
    Ok(Outcome::plain(Val::Obj(result)))
}

fn delete_op(state: &Request, single: bool) -> Result<Outcome, String> {
    if is_empty_query(&state.query) && !state.opts.allow_delete_all {
        return Err(String::from(
            "refusing to delete with an empty query — pass --allow-delete-all to confirm",
        ));
    }
    let mut loaded = load(state)?;
    let returning = returning_projection(&state.opts);
    let mut docs = core::mem::take(&mut loaded.table.docs);
    let mut kept: Vec<Val> = Vec::with_capacity(docs.len());
    let mut removed: Vec<Val> = Vec::new();
    for doc in docs.drain(..) {
        let is_match = engine::matches(&doc, &state.query)?;
        if is_match && (!single || removed.is_empty()) {
            match &returning {
                Some(proj) => removed.push(engine::project(&doc, proj)?),
                None => removed.push(doc),
            }
        } else {
            kept.push(doc);
        }
    }
    let deleted = removed.len();
    let header = loaded.table.header.clone();
    persist(state, &loaded, kept, header)?;

    let mut result = Obj::new();
    result.insert(String::from("deletedCount"), Val::int(deleted as i64));
    if wants_returning(&state.opts) {
        result.insert(String::from("documents"), Val::Arr(removed));
    }
    if state.opts.dry_run {
        result.insert(String::from("dryRun"), Val::Bool(true));
    }
    Ok(Outcome::plain(Val::Obj(result)))
}

// ---------------------------------------------------------------------------
// Output formatting (CLI `stdout`)
// ---------------------------------------------------------------------------

/// Render a response `Val` using `--out` (`json` default, `ndjson`, `csv`, `tsv`).
/// Field order for CLI output, derived from the payload itself (alphabetical
/// for object payloads, first-seen document order for arrays).
pub fn payload_order(data: &Val) -> Vec<String> {
    let mut order: Vec<String> = Vec::new();
    match data {
        Val::Arr(items) => {
            for item in items {
                if let Val::Obj(map) = item {
                    for k in map.keys() {
                        if !order.iter().any(|x| x == k) {
                            order.push(k.clone());
                        }
                    }
                }
            }
        }
        Val::Obj(map) => {
            for k in map.keys() {
                if !order.iter().any(|x| x == k) {
                    order.push(k.clone());
                }
            }
        }
        _ => {}
    }
    order
}

pub fn render_output(data: &Val, opts: &Options) -> Result<String, String> {
    render_output_ordered(data, opts, None)
}

/// Render with an explicit field order (falls back to [`payload_order`]).
pub fn render_output_ordered(data: &Val, opts: &Options, order: Option<&[String]>) -> Result<String, String> {
    let format = opts.out_format.unwrap_or(Format::Json);
    let mut order = order.map(|o| o.to_vec()).unwrap_or_else(|| payload_order(data));
    // Make sure every key present in the payload is represented.
    if let Val::Arr(items) = data {
        for item in items {
            if let Val::Obj(map) = item {
                for k in map.keys() {
                    if !order.iter().any(|x| x == k) {
                        order.push(k.clone());
                    }
                }
            }
        }
    } else if let Val::Obj(map) = data {
        for k in map.keys() {
            if !order.iter().any(|x| x == k) {
                order.push(k.clone());
            }
        }
    }
    let mut text = String::new();
    match format {
        Format::Json => {
            text.push_str(&json::serialize_in_order(data, &order));
            text.push('\n');
        }
        Format::Ndjson => match data {
            Val::Arr(items) => {
                for item in items {
                    text.push_str(&json::serialize_in_order(item, &order));
                    text.push('\n');
                }
            }
            other => {
                text.push_str(&json::serialize_in_order(other, &order));
                text.push('\n');
            }
        },
        Format::Csv | Format::Tsv => {
            let docs: Vec<Val> = match data {
                Val::Arr(items) => items.clone(),
                other => vec![other.clone()],
            };
            let table = Table {
                docs,
                header: Some(order.clone()),
                format: if format == Format::Csv { Format::Csv } else { Format::Tsv },
            };
            let bytes = codec::encode(&table, &opts.write_opts());
            text.push_str(&String::from_utf8_lossy(&bytes));
        }
        Format::Txt => return Err(String::from("--out supports json, ndjson, csv and tsv")),
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    fn tmpdir(name: &str) -> String {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-store-{}-{}", name, std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir.to_string_lossy().into_owned()
    }

    fn db_req(dir: &str, collection: &str, op: &str) -> Request {
        Request::new(Target::Db { dir: String::from(dir), collection: String::from(collection) }, op)
    }

    #[test]
    fn insert_after_a_torn_tail_rewrites_cleanly() {
        // Crash mid-append: the final record is half-written. The next insert
        // must take the atomic-rewrite fallback, dropping the torn tail rather
        // than welding onto it — the file ends up whole and parses cleanly.
        let dir = tmpdir("torn-tail");
        let p = std::path::Path::new(&dir).join("t.ndjson");
        std::fs::write(&p, "{\"_id\":\"a\",\"v\":1}\n{\"_id\":\"b\",\"v\":").unwrap();
        let p = p.to_string_lossy().into_owned();

        let mut insert = Request::new(Target::File { path: p.clone() }, "insert");
        insert.doc = Some(json::parse(r#"{"_id":"c","v":3}"#).unwrap());
        execute(&insert).unwrap();

        let raw = std::fs::read_to_string(&p).unwrap();
        assert!(!raw.contains("\"b\""), "torn tail survived: {}", raw);
        let mut find = Request::new(Target::File { path: p.clone() }, "find");
        find.query = json::parse("{}").unwrap();
        let rows = execute(&find).unwrap();
        assert_eq!(rows.as_arr().unwrap().len(), 2, "rows: {}", raw);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn generated_ids_are_24_lowercase_hex_and_unique() {
        let a = gen_id();
        let b = gen_id();
        assert_eq!(a.len(), 24);
        assert!(a.chars().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase()));
        assert_ne!(a, b);
    }

    #[test]
    fn insert_find_update_delete_roundtrip() {
        let dir = tmpdir("crud");
        let mut insert = db_req(&dir, "users", "insert");
        insert.doc = Some(parse(r#"{"name":"Ann","age":30}"#).unwrap());
        let out = execute(&insert).unwrap();
        let count = out.as_obj().unwrap()["insertedCount"].as_i64().unwrap();
        assert_eq!(count, 1);
        assert!(sys::is_file(&sys::join(&dir, "users.ndjson")));

        let mut find = db_req(&dir, "users", "find");
        find.query = parse(r#"{"age":{"$gte":18}}"#).unwrap();
        let out = execute(&find).unwrap();
        let docs = out.as_arr().unwrap();
        assert_eq!(docs.len(), 1);
        let id = docs[0].as_obj().unwrap()["_id"].as_str().unwrap();
        assert_eq!(id.len(), 24);

        let mut update = db_req(&dir, "users", "update");
        update.query = parse(r#"{"name":"Ann"}"#).unwrap();
        update.update = Some(parse(r#"{"$set":{"active":true}}"#).unwrap());
        let out = execute(&update).unwrap();
        assert_eq!(out.as_obj().unwrap()["modifiedCount"].as_i64(), Some(1));

        let mut delete = db_req(&dir, "users", "delete");
        delete.query = parse(r#"{"name":"Ann"}"#).unwrap();
        let out = execute(&delete).unwrap();
        assert_eq!(out.as_obj().unwrap()["deletedCount"].as_i64(), Some(1));

        let mut find = db_req(&dir, "users", "find");
        find.query = Val::obj();
        let out = execute(&find).unwrap();
        assert_eq!(out.as_arr().unwrap().len(), 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn delete_without_allow_flag_is_refused() {
        let dir = tmpdir("guard");
        let mut insert = db_req(&dir, "t", "insert");
        insert.doc = Some(parse(r#"{"a":1}"#).unwrap());
        execute(&insert).unwrap();

        let mut del = db_req(&dir, "t", "delete");
        del.query = Val::obj();
        assert!(execute(&del).is_err());

        del.opts.allow_delete_all = true;
        let out = execute(&del).unwrap();
        assert_eq!(out.as_obj().unwrap()["deletedCount"].as_i64(), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn upsert_creates_new_documents() {
        let dir = tmpdir("upsert");
        let mut update = db_req(&dir, "scores", "update");
        update.query = parse(r#"{"player":"ann"}"#).unwrap();
        update.update = Some(parse(r#"{"$set":{"best":42},"$inc":{"runs":1}}"#).unwrap());
        update.opts.upsert = true;
        let out = execute(&update).unwrap();
        assert_eq!(out.as_obj().unwrap()["upsertedCount"].as_i64(), Some(1));
        let mut find = db_req(&dir, "scores", "find");
        find.query = parse(r#"{"player":"ann"}"#).unwrap();
        let docs = execute(&find).unwrap();
        let doc = docs.as_arr().unwrap()[0].as_obj().unwrap();
        assert_eq!(doc["best"].as_f64(), Some(42.0));
        assert_eq!(doc["runs"].as_f64(), Some(1.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn collections_and_drop() {
        let dir = tmpdir("collections");
        for name in ["a", "b"] {
            let mut insert = db_req(&dir, name, "insert");
            insert.doc = Some(parse(r#"{"x":1}"#).unwrap());
            execute(&insert).unwrap();
        }
        // CI-only diagnostics: the Windows and macOS failures are both "the
        // listing came back empty", and neither platform is reachable from a
        // dev box. Print what the syscalls actually returned so the next run
        // narrows it instead of requiring another guess.
        let listed = list_collections(&dir).unwrap();
        assert_eq!(listed.to_json(), r#"["a","b"]"#);
        let out = drop_collection(&dir, "a").unwrap();
        assert_eq!(out.to_json(), r#"{"dropped":true}"#);
        assert!(!sys::is_file(&sys::join(&dir, "a.ndjson")));
        assert!(drop_collection(&dir, "missing").is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn returning_projection_controls_payload() {
        let dir = tmpdir("returning");
        let mut insert = db_req(&dir, "t", "insert");
        insert.doc = Some(parse(r#"{"name":"Ann","age":30}"#).unwrap());
        let out = execute(&insert).unwrap();
        assert!(out.as_obj().unwrap().get("documents").is_none());

        insert.opts.returning = Some(parse(r#"{"name":1,"_id":0}"#).unwrap());
        let out = execute(&insert).unwrap();
        let docs = out.as_obj().unwrap()["documents"].as_arr().unwrap();
        assert_eq!(docs[0].to_json(), r#"{"name":"Ann"}"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn render_output_supports_ndjson_csv() {
        let data = parse(r#"[{"a":1,"b":"x"},{"a":2,"b":"y"}]"#).unwrap();
        let opts = Options::default();
        assert_eq!(render_output(&data, &opts).unwrap(), "[{\"a\":1,\"b\":\"x\"},{\"a\":2,\"b\":\"y\"}]\n");

        let nd = Options { out_format: Some(Format::Ndjson), ..Options::default() };
        assert_eq!(render_output(&data, &nd).unwrap(), "{\"a\":1,\"b\":\"x\"}\n{\"a\":2,\"b\":\"y\"}\n");

        let csv = Options { out_format: Some(Format::Csv), ..Options::default() };
        assert_eq!(render_output(&data, &csv).unwrap(), "a,b\n1,x\n2,y\n");
    }

    #[test]
    fn early_exit_matches_full_scan() {
        let dir = tmpdir("early");
        let path = std::path::Path::new(&dir).join("rows.ndjson");
        let mut body = String::new();
        for i in 0..5000 {
            body.push_str(&alloc::format!("{{\"city\":\"{}\",\"n\":{}}}\n", if i % 7 == 0 { "Pune" } else { "Other" }, i));
        }
        std::fs::write(&path, body).unwrap();
        let p = path.to_string_lossy().into_owned();

        // count + limit must not degenerate into "count everything then clip"
        let mut count = Request::new(Target::File { path: p.clone() }, "count");
        count.query = json::parse(r#"{"city":"Pune"}"#).unwrap();
        assert_eq!(execute(&count).unwrap().as_i64(), Some(715));

        let mut capped = Request::new(Target::File { path: p.clone() }, "count");
        capped.query = json::parse(r#"{"city":"Pune"}"#).unwrap();
        capped.opts.limit = Some(10);
        assert_eq!(execute(&capped).unwrap().as_i64(), Some(10));

        // find --limit keeps only skip+limit rows and the same first row
        let mut find = Request::new(Target::File { path: p.clone() }, "find");
        find.query = json::parse(r#"{"city":"Pune"}"#).unwrap();
        find.opts.limit = Some(3);
        let out = execute(&find).unwrap();
        assert_eq!(out.as_arr().unwrap().len(), 3);
        assert_eq!(out.as_arr().unwrap()[0].as_obj().unwrap()["n"].as_f64(), Some(0.0));

        let p2 = p.clone();
        // top-K sort matches a full sort
        let mut sorted = Request::new(Target::File { path: p.clone() }, "find");
        sorted.opts.sort = Some(json::parse(r#"{"n":-1}"#).unwrap());
        sorted.opts.limit = Some(4);
        sorted.opts.select = Some(json::parse(r#"["n"]"#).unwrap());
        let got = execute(&sorted).unwrap();
        let ns: Vec<i64> = got.as_arr().unwrap().iter().map(|d| d.as_obj().unwrap()["n"].as_i64().unwrap()).collect();
        assert_eq!(ns, vec![4999, 4998, 4997, 4996]);

        // sort without a limit still returns every row
        let mut all = Request::new(Target::File { path: p2 }, "find");
        all.opts.sort = Some(json::parse(r#"{"n":1}"#).unwrap());
        assert_eq!(execute(&all).unwrap().as_arr().unwrap().len(), 5000);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn streaming_group_matches_in_memory_group() {
        let dir = tmpdir("group");
        let path = std::path::Path::new(&dir).join("sales.ndjson");
        let mut body = String::new();
        for i in 0..1000 {
            body.push_str(&alloc::format!("{{\"r\":\"{}\",\"amt\":{}}}\n", ["east", "west", "north"][i % 3], i));
        }
        std::fs::write(&path, body).unwrap();
        let mut agg = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "aggregate");
        agg.pipeline = Some(json::parse(
            r#"[{"$match":{"amt":{"$gte":0}}},{"$group":{"_id":"$r","n":{"$sum":1},"sum":{"$sum":"$amt"},"avg":{"$avg":"$amt"}}},{"$sort":{"_id":1}}]"#,
        ).unwrap());
        let out = execute(&agg).unwrap();
        let rows = out.as_arr().unwrap();
        assert_eq!(rows.len(), 3);
        let east = &rows[0].as_obj().unwrap();
        assert_eq!(east["_id"].as_str(), Some("east"));
        assert_eq!(east["n"].as_f64(), Some(334.0));
        assert_eq!(east["sum"].as_f64(), Some(166_833.0));
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -----------------------------------------------------------------
    // append fast path
    // -----------------------------------------------------------------

    #[test]
    fn insert_appends_ndjson_without_rewriting_existing_bytes() {
        let dir = tmpdir("append-ndjson");
        let path = std::path::Path::new(&dir).join("u.ndjson");
        std::fs::write(&path, "{\"_id\":\"a1\",\"name\":\"Ann\"}\n").unwrap();
        let before = std::fs::read(&path).unwrap();

        let p = path.to_string_lossy().into_owned();
        let mut ins = Request::new(Target::File { path: p.clone() }, "insert");
        ins.doc = Some(json::parse(r#"{"name":"Bob"}"#).unwrap());
        execute(&ins).unwrap();

        let after = std::fs::read(&path).unwrap();
        // The original bytes are untouched; the new record is a pure suffix.
        assert_eq!(&after[..before.len()], &before[..]);
        let rows: Vec<&[u8]> = after.split(|b| *b == b'\n').filter(|l| !l.is_empty()).collect();
        assert_eq!(rows.len(), 2);
        let last: Val = json::parse(core::str::from_utf8(rows[1]).unwrap()).unwrap();
        assert_eq!(last.as_obj().unwrap()["name"].as_str(), Some("Bob"));
        assert!(last.as_obj().unwrap().contains_key("_id"), "auto _id must be generated");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_terminates_a_file_that_lost_its_final_newline() {
        // Hand-edited files often lack the trailing newline. Appending blindly
        // would weld two records into one line, which decodes as a single
        // corrupt row -- silently, since the JSON parses as one object.
        let dir = tmpdir("append-no-nl");
        let path = std::path::Path::new(&dir).join("n.ndjson");
        std::fs::write(&path, "{\"a\":1}").unwrap();
        let p = path.to_string_lossy().into_owned();
        let mut ins = Request::new(Target::File { path: p.clone() }, "insert");
        ins.doc = Some(json::parse(r#"{"a":2}"#).unwrap());
        execute(&ins).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.trim_end().lines().count(), 2, "got {:?}", text);
        let decoded = codec::decode(text.as_bytes(), Format::Ndjson, &ReadOpts::default()).unwrap();
        assert_eq!(decoded.docs.len(), 2, "each record must survive as its own row");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_appends_csv_row_against_existing_header() {
        let dir = tmpdir("append-csv");
        let path = std::path::Path::new(&dir).join("t.csv");
        std::fs::write(&path, "name,age\nAnn,30\n").unwrap();

        let p = path.to_string_lossy().into_owned();
        let mut ins = Request::new(Target::File { path: p.clone() }, "insert");
        ins.doc = Some(json::parse(r#"{"name":"Bob","age":41}"#).unwrap());
        execute(&ins).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text, "name,age\nAnn,30\nBob,41\n", "header must not be repeated");
        // The stronger invariant: exactly one header line, and the file still
        // decodes to two rows. A duplicated header would make the second one a
        // data row and silently change every subsequent read.
        assert_eq!(text.matches("name,age").count(), 1);
        let decoded = codec::decode(text.as_bytes(), Format::Csv, &ReadOpts::default()).unwrap();
        assert_eq!(decoded.docs.len(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_into_missing_csv_writes_header_first() {
        let dir = tmpdir("append-csv-new");
        let path = std::path::Path::new(&dir).join("new.csv");

        let p = path.to_string_lossy().into_owned();
        let mut ins = Request::new(Target::File { path: p.clone() }, "insert");
        ins.doc = Some(json::parse(r#"{"name":"Ann","age":30}"#).unwrap());
        execute(&ins).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        assert!(text.starts_with("name,age\n") || text.starts_with("_id,"), "got {:?}", text);
        assert!(text.trim_end().lines().count() >= 2, "header plus one row");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn insert_into_json_array_still_rewrites() {
        // `.json` is an array, so it cannot be appended to; the rewrite path
        // must still produce a valid array.
        let dir = tmpdir("append-json");
        let path = std::path::Path::new(&dir).join("a.json");
        std::fs::write(&path, "[{\"_id\":\"a1\",\"n\":1}]").unwrap();

        let p = path.to_string_lossy().into_owned();
        let mut ins = Request::new(Target::File { path: p.clone() }, "insert");
        ins.doc = Some(json::parse(r#"{"n":2}"#).unwrap());
        execute(&ins).unwrap();

        let text = std::fs::read_to_string(&path).unwrap();
        let parsed: Val = json::parse(&text).unwrap();
        assert_eq!(parsed.as_arr().unwrap().len(), 2, "got {:?}", text);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn append_does_not_enforce_id_uniqueness() {
        // Documented behaviour: the append path cannot scan for duplicates.
        let dir = tmpdir("append-dup");
        let path = std::path::Path::new(&dir).join("d.ndjson");
        std::fs::write(&path, "{\"_id\":\"a1\"}\n").unwrap();
        let p = path.to_string_lossy().into_owned();
        let mut ins = Request::new(Target::File { path: p.clone() }, "insert");
        ins.doc = Some(json::parse(r#"{"_id":"a1"}"#).unwrap());
        execute(&ins).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        assert_eq!(text.matches("\"a1\"").count(), 2);
        let _ = std::fs::remove_dir_all(&dir);
    }

    // -----------------------------------------------------------------
    // $lookup
    // -----------------------------------------------------------------

    #[test]
    fn lookup_joins_two_collections_from_a_db_directory() {
        let dir = tmpdir("lookup");
        std::fs::write(std::path::Path::new(&dir).join("users.ndjson"), "{\"_id\":\"u1\",\"name\":\"Ann\"}\n{\"_id\":\"u2\",\"name\":\"Bob\"}\n").unwrap();
        std::fs::write(std::path::Path::new(&dir).join("orders.ndjson"), "{\"user\":\"u1\",\"amt\":10}\n{\"user\":\"u1\",\"amt\":20}\n{\"user\":\"u2\",\"amt\":5}\n").unwrap();

        let mut agg = db_req(&dir, "orders", "aggregate");
        agg.pipeline = Some(json::parse(
            r#"[{"$lookup":{"from":"users","localField":"user","foreignField":"_id","as":"who"}},{"$sort":{"amt":1}}]"#,
        ).unwrap());
        let out = execute(&agg).unwrap();
        let rows = out.as_arr().unwrap();
        assert_eq!(rows.len(), 3);
        let first = rows[0].as_obj().unwrap();
        let who = first["who"].as_arr().unwrap();
        assert_eq!(who.len(), 1);
        assert_eq!(who[0].as_obj().unwrap()["name"].as_str(), Some("Bob"));

        // Two orders for u1 each carry the same single joined user.
        let third = rows[2].as_obj().unwrap();
        assert_eq!(third["who"].as_arr().unwrap().len(), 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lookup_without_db_reports_why() {
        let dir = tmpdir("lookup-nodb");
        let path = std::path::Path::new(&dir).join("o.ndjson");
        std::fs::write(&path, "{\"user\":\"u1\"}\n").unwrap();
        let mut agg = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "aggregate");
        agg.pipeline = Some(json::parse(
            r#"[{"$lookup":{"from":"users","localField":"user","foreignField":"_id","as":"who"}}]"#,
        ).unwrap());
        let err = execute(&agg).unwrap_err();
        assert!(err.contains("--db"), "got {:?}", err);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lookup_result_is_an_array_reachable_by_numeric_path() {
        // `as` yields an array (as in MongoDB) and `get_path` only allows
        // numeric segments into arrays, so `$buyer.name` is null while
        // `$buyer.0.name` is the joined field. The README documents this, so
        // it is pinned here.
        let dir = tmpdir("lookup-idx");
        std::fs::write(std::path::Path::new(&dir).join("users.ndjson"), "{\"_id\":\"u1\",\"name\":\"Ann\"}\n").unwrap();
        std::fs::write(std::path::Path::new(&dir).join("orders.ndjson"), "{\"user\":\"u1\",\"amt\":10}\n").unwrap();

        let mut agg = db_req(&dir, "orders", "aggregate");
        agg.pipeline = Some(json::parse(
            r#"[{"$lookup":{"from":"users","localField":"user","foreignField":"_id","as":"who"}},{"$project":{"byIndex":"$who.0.name","byName":"$who.name"}}]"#,
        ).unwrap());
        let out = execute(&agg).unwrap();
        let row = out.as_arr().unwrap()[0].as_obj().unwrap();
        assert_eq!(row["byIndex"].as_str(), Some("Ann"));
        assert!(row["byName"].is_null(), "non-numeric path into an array must be null");

        // And a $match on the numeric path selects the row.
        let mut agg = db_req(&dir, "orders", "aggregate");
        agg.pipeline = Some(json::parse(
            r#"[{"$lookup":{"from":"users","localField":"user","foreignField":"_id","as":"who"}},{"$match":{"who.0.name":"Ann"}},{"$count":"n"}]"#,
        ).unwrap());
        let out = execute(&agg).unwrap();
        assert_eq!(out.as_arr().unwrap()[0].as_obj().unwrap()["n"].as_i64(), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn lookup_missing_collection_names_it() {
        let dir = tmpdir("lookup-missing");
        std::fs::write(std::path::Path::new(&dir).join("o.ndjson"), "{\"user\":\"u1\"}\n").unwrap();
        let mut agg = db_req(&dir, "o", "aggregate");
        agg.pipeline = Some(json::parse(
            r#"[{"$lookup":{"from":"nope","localField":"user","foreignField":"_id","as":"who"}}]"#,
        ).unwrap());
        let err = execute(&agg).unwrap_err();
        assert!(err.contains("nope"), "got {:?}", err);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn csv_and_txt_stream_identically_to_decode() {
        let dir = tmpdir("stream");
        let path = std::path::Path::new(&dir).join("t.csv");
        std::fs::write(&path, "a,b\n\"x,y\",2\n\"multi\nline\",3\n").unwrap();
        let bytes = std::fs::read(&path).unwrap();
        let legacy = codec::decode(&bytes, Format::Csv, &ReadOpts::default()).unwrap();
        let mut streamed: Vec<Val> = Vec::new();
        let (header, _, _) = codec::scan_file(
            &path.to_string_lossy(),
            Format::Csv,
            &ReadOpts::default(),
            None,
            &mut |d: &Val| {
                streamed.push(d.clone());
                Ok(crate::codec::Flow::Continue)
            },
        )
        .unwrap();
        assert_eq!(header, legacy.header);
        assert_eq!(streamed.len(), legacy.docs.len());
        for (a, b) in streamed.iter().zip(legacy.docs.iter()) {
            assert!(engine::values_equal(a, b));
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
