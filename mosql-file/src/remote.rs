//! `--target <name>` — remote serverless-DB backends (feature `remote`).
//!
//! P1 ships one backend: **Turso** (libSQL) over its HTTPS `/v2/pipeline`
//! API, carried by tiny-net's `tn_http_request` C ABI (system libcurl does
//! the TLS). Targets live in `./mosql-targets.json`:
//!
//! ```json
//! { "turso-prod": { "type": "turso", "url": "https://db-org.turso.io", "token": "..." } }
//! ```
//!
//! Usage keeps the file grammar — the positional slot becomes the table:
//!
//! ```text
//! mosql-file users --target turso-prod find '{age:{"$gt":20}}' --limit 10
//! mosql-file users --target turso-prod insert '{name:"ada"}'
//! ```
//!
//! Query strategy (P1): predicates push down to **parameterised SQL** —
//! values are never interpolated — and update operators keep full parity via
//! read-modify-write through the existing engine. Operators SQL cannot carry
//! are refused with a clear error rather than silently fetched.
//!
//! Known P1 gaps (documented, tested): `$ne`/`$nin` exclude SQL NULL rows
//! where MongoDB matches missing fields; `count --distinct` is refused;
//! `aggregate`/`distinct`/`schema`/`serve` are file-only.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::cli;
use crate::engine;
use crate::json::{self, Obj, Val};
use crate::store::{self, Options, Request, Target};
use crate::sys;

// ---------------------------------------------------------------------------
// tiny-net FFI — caller-owned buffers, no cross-boundary allocation.
// ---------------------------------------------------------------------------

extern "C" {
    fn tn_http_request(
        method_ptr: *const u8,
        method_len: usize,
        is_https: bool,
        host_ptr: *const u8,
        host_len: usize,
        port: u32,
        path_ptr: *const u8,
        path_len: usize,
        headers_ptr: *const u8,
        headers_len: usize,
        body_ptr: *const u8,
        body_len: usize,
        timeout_ms: u32,
        out_ptr: *mut u8,
        out_cap: usize,
    ) -> i32;
    fn tn_http_last_body_len() -> i32;
}

const HTTP_TIMEOUT_MS: u32 = 30_000;
const RESPONSE_CAP: usize = 8 * 1024 * 1024;

/// Parsed `http(s)://host[:port][/path][?query]`.
struct UrlParts {
    https: bool,
    host: String,
    port: u32,
    path: String,
}

fn parse_url(url: &str) -> Result<UrlParts, String> {
    let (scheme, rest) = url
        .split_once("://")
        .ok_or_else(|| String::from("url must start with http:// or https://"))?;
    let https = match scheme {
        "https" => true,
        "http" => false,
        other => return Err(format!("unsupported url scheme '{}'", other)),
    };
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, "/"),
    };
    if authority.contains('[') {
        return Err(String::from("ipv6 hosts are not supported in target urls yet"));
    }
    let (host, port) = match authority.rsplit_once(':') {
        Some((h, p)) => (
            String::from(h),
            p.parse::<u32>()
                .map_err(|_| format!("bad port '{}' in url", p))?,
        ),
        None => (String::from(authority), if https { 443 } else { 80 }),
    };
    if host.is_empty() {
        return Err(String::from("url has no host"));
    }
    Ok(UrlParts {
        https,
        host,
        port,
        path: String::from(path),
    })
}

/// POST `body` to `url` with the given raw headers. Returns
/// `(status, response_body)`. When `retry_safe` (reads only) and the
/// response did not fit the buffer, grows and retries — mutations never
/// retry, a too-large response is an error instead of a double write.
fn http_post(url: &str, headers: &str, body: &str, retry_safe: bool) -> Result<(i32, String), String> {
    let u = parse_url(url)?;
    let mut cap: usize = 256 * 1024;
    loop {
        let mut buf = alloc::vec![0u8; cap];
        // SAFETY: all pointers are valid for their lengths; the buffer is
        // exclusively owned for the duration of the call.
        let status = unsafe {
            tn_http_request(
                b"POST".as_ptr(),
                4,
                u.https,
                u.host.as_ptr(),
                u.host.len(),
                u.port,
                u.path.as_ptr(),
                u.path.len(),
                headers.as_ptr(),
                headers.len(),
                body.as_ptr(),
                body.len(),
                HTTP_TIMEOUT_MS,
                buf.as_mut_ptr(),
                buf.len(),
            )
        };
        if status < 0 {
            let why = match status {
                -1 => "http client init failed",
                -2 => "url too long",
                -3 => "network request failed",
                -4 => "could not read http status",
                _ => "no http status",
            };
            return Err(format!("{} (tiny-net code {})", why, status));
        }
        let full = unsafe { tn_http_last_body_len() } as usize;
        if full > cap {
            if !retry_safe || cap >= RESPONSE_CAP {
                return Err(format!("response too large ({} bytes)", full));
            }
            cap = core::cmp::min(full.next_power_of_two(), RESPONSE_CAP);
            continue;
        }
        buf.truncate(full);
        let text =
            String::from_utf8(buf).map_err(|_| String::from("response was not valid utf-8"))?;
        return Ok((status, text));
    }
}

// ---------------------------------------------------------------------------
// Target configuration
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Conn {
    /// Base url without a trailing slash (scheme://host[:port][/prefix]).
    base: String,
    token: String,
}

impl Conn {
    fn auth_headers(&self) -> String {
        format!(
            "Authorization: Bearer {}\r\nContent-Type: application/json\r\n",
            self.token
        )
    }
}

fn as_str(v: &Val) -> Option<&str> {
    match v {
        Val::Str(s) => Some(s.as_str()),
        _ => None,
    }
}

fn load_conn(name: &str) -> Result<Conn, String> {
    let bytes = sys::read_file("mosql-targets.json").map_err(|_| {
        format!(
            "cannot read ./mosql-targets.json — create it with {{\"{}\":{{\"type\":\"turso\",\"url\":\"https://…\",\"token\":\"…\"}}}}",
            name
        )
    })?;
    let text =
        String::from_utf8(bytes).map_err(|_| String::from("mosql-targets.json is not utf-8"))?;
    conn_from_json(name, &text)
}

fn conn_from_json(name: &str, text: &str) -> Result<Conn, String> {
    let v = json::parse(text).map_err(|e| format!("mosql-targets.json: {}", e))?;
    let root = match v {
        Val::Obj(o) => o,
        _ => return Err(String::from("mosql-targets.json must be a JSON object")),
    };
    let entry = root
        .get(name)
        .ok_or_else(|| format!("target '{}' not found in ./mosql-targets.json", name))?;
    let eo = match entry {
        Val::Obj(o) => o,
        _ => return Err(format!("target '{}' must be an object", name)),
    };
    let kind = match eo.get("type") {
        Some(t) => as_str(t).ok_or_else(|| format!("target '{}' type must be a string", name))?,
        None => "turso",
    };
    if kind != "turso" {
        return Err(format!(
            "target type '{}' is not supported yet (supported: turso)",
            kind
        ));
    }
    let url = eo
        .get("url")
        .and_then(as_str)
        .ok_or_else(|| format!("target '{}' needs a url", name))?;
    let token = eo
        .get("token")
        .and_then(as_str)
        .ok_or_else(|| format!("target '{}' needs a token", name))?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!(
            "target '{}' url must start with http:// or https://",
            name
        ));
    }
    // Header injection hygiene: a token with CR/LF could forge headers.
    let token: String = token.chars().filter(|c| *c != '\r' && *c != '\n').collect();
    Ok(Conn {
        base: String::from(url.trim_end_matches('/')),
        token,
    })
}

// ---------------------------------------------------------------------------
// /v2/pipeline execution
// ---------------------------------------------------------------------------

#[derive(Debug)]
struct Step {
    cols: Vec<String>,
    rows: Vec<Vec<Val>>,
    affected: i64,
}

fn is_read_sql(sql: &str) -> bool {
    let u = sql.trim_start();
    u.starts_with("SELECT") || u.starts_with("PRAGMA")
}

/// Build the `/v2/pipeline` request body (pure — unit-tested).
fn build_pipeline(stmts: &[(String, Vec<Val>)]) -> String {
    let mut reqs = String::from("[");
    for (i, (sql, args)) in stmts.iter().enumerate() {
        if i > 0 {
            reqs.push(',');
        }
        reqs.push_str("{\"type\":\"execute\",\"stmt\":{\"sql\":");
        reqs.push_str(&json::serialize(&Val::Str(sql.clone())));
        reqs.push_str(",\"args\":[");
        for (j, a) in args.iter().enumerate() {
            if j > 0 {
                reqs.push(',');
            }
            reqs.push_str(&json::serialize(a));
        }
        reqs.push_str("]}}");
    }
    reqs.push_str(",{\"type\":\"close\"}]");
    format!("{{\"requests\":{}}}", reqs)
}

fn execute(conn: &Conn, stmts: &[(String, Vec<Val>)]) -> Result<Vec<Step>, String> {
    if stmts.is_empty() {
        return Err(String::from("no statements to execute"));
    }
    let payload = build_pipeline(stmts);
    let url = format!("{}/v2/pipeline", conn.base);
    let retry_safe = stmts.iter().all(|(s, _)| is_read_sql(s));
    let (status, body) = http_post(&url, &conn.auth_headers(), &payload, retry_safe)?;
    if !(200..300).contains(&status) {
        return Err(format!("turso http {}: {}", status, head(&body, 200)));
    }
    parse_pipeline(&body)
}

fn head(s: &str, n: usize) -> String {
    if s.len() <= n {
        String::from(s)
    } else {
        let mut end = n;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        format!("{}…", &s[..end])
    }
}

fn num_i64(v: &Val) -> Option<i64> {
    match v {
        Val::Num(n) => Some(*n as i64),
        Val::Str(s) => s.parse::<i64>().ok(),
        _ => None,
    }
}

/// Response cells arrive either raw or wrapped (`{type,value}` — the shape
/// the pipeline API uses for typed values). Unwrap defensively: both forms
/// have been observed in the wild, and a wrong guess here would corrupt
/// every row.
fn normalize_cell(v: Val) -> Val {
    if let Val::Obj(o) = &v {
        if let Some(t) = o.get("type") {
            let raw = o.get("value").cloned().unwrap_or(Val::Null);
            return match as_str(t).unwrap_or("") {
                "null" => Val::Null,
                "integer" | "float" => match raw {
                    Val::Num(_) => raw,
                    Val::Str(s) => s.parse::<f64>().map(Val::Num).unwrap_or(Val::Str(s)),
                    other => other,
                },
                _ => raw,
            };
        }
        if let Some(val) = o.get("value") {
            return val.clone();
        }
    }
    v
}

fn cols_of(v: Option<&Val>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(Val::Arr(a)) = v {
        for c in a {
            match c {
                Val::Str(s) => out.push(s.clone()),
                Val::Obj(o) => {
                    if let Some(n) = o.get("name").and_then(as_str) {
                        out.push(String::from(n));
                    }
                }
                other => out.push(json::serialize(other)),
            }
        }
    }
    out
}

fn parse_pipeline(body: &str) -> Result<Vec<Step>, String> {
    let bad = || format!("unexpected turso response: {}", head(body, 200));
    let v = json::parse(body).map_err(|_| bad())?;
    let root = match v {
        Val::Obj(o) => o,
        _ => return Err(bad()),
    };
    let results = match root.get("results") {
        Some(Val::Arr(a)) => a,
        _ => return Err(bad()),
    };
    let mut steps = Vec::new();
    for item in results {
        let ro = match item {
            Val::Obj(o) => o,
            _ => continue,
        };
        let typ = ro.get("type").and_then(as_str).unwrap_or("");
        if typ == "error" {
            let msg = ro
                .get("message")
                .or_else(|| ro.get("error"))
                .or_else(|| ro.get("error_name"))
                .map(|m| match m {
                    Val::Str(s) => s.clone(),
                    other => json::serialize(other),
                })
                .unwrap_or_else(|| head(body, 200));
            return Err(format!("turso error: {}", msg));
        }
        if typ != "ok" {
            continue;
        }
        let resp = match ro.get("response") {
            Some(Val::Obj(o)) => o,
            _ => continue,
        };
        if resp.get("type").and_then(as_str).unwrap_or("") != "execute" {
            continue; // "close" and friends
        }
        let result = match resp.get("result") {
            Some(Val::Obj(o)) => o,
            _ => continue,
        };
        let cols = cols_of(result.get("cols"));
        let mut rows: Vec<Vec<Val>> = Vec::new();
        if let Some(Val::Arr(rr)) = result.get("rows") {
            for row in rr {
                if let Val::Arr(cells) = row {
                    rows.push(cells.iter().cloned().map(normalize_cell).collect());
                }
            }
        }
        let affected = result
            .get("affected_row_count")
            .and_then(num_i64)
            .unwrap_or(0);
        steps.push(Step {
            cols,
            rows,
            affected,
        });
    }
    Ok(steps)
}

fn one_step(steps: Vec<Step>) -> Result<Step, String> {
    steps
        .into_iter()
        .next()
        .ok_or_else(|| String::from("empty turso response"))
}

fn row_to_doc(step: &Step, row: &[Val]) -> Val {
    let mut o = Obj::new();
    for (i, cell) in row.iter().enumerate() {
        if let Some(name) = step.cols.get(i) {
            o.insert(name.clone(), cell.clone());
        }
    }
    Val::Obj(o)
}

// ---------------------------------------------------------------------------
// SQL building — parameterised only, never interpolated.
// ---------------------------------------------------------------------------

fn qi(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

/// A Turso pipeline typed argument: `{type,value}` (values ride as strings
/// for integers/floats so JSON's float parsing cannot lose precision).
fn to_arg(v: &Val) -> Val {
    let mut o = Obj::new();
    let (typ, value) = match v {
        Val::Null => ("null", Val::Null),
        Val::Bool(b) => (
            "integer",
            Val::Str(String::from(if *b { "1" } else { "0" })),
        ),
        Val::Num(n) => {
            let n = *n;
            // Integer-valued f64 within i64 (the cast round-trips) →
            // INTEGER with an exact string value; else TEXT so a float is
            // never read back as an integer. No std float methods here:
            // fract/abs are std-only and this must compile in the no_std
            // release build (the test build links std and hides that).
            if n >= i64::MIN as f64
                && n < 9_223_372_036_854_775_808.0 // 2^63: the as-i64 saturation edge
                && n == (n as i64) as f64
            {
                ("integer", Val::Str(format!("{}", n as i64)))
            } else {
                ("float", Val::Str(format!("{}", n)))
            }
        }
        Val::Str(s) => ("text", Val::Str(s.clone())),
        Val::Arr(_) | Val::Obj(_) => ("text", Val::Str(json::serialize(v))),
    };
    o.insert(String::from("type"), Val::str(typ));
    o.insert(String::from("value"), value);
    Val::Obj(o)
}

fn where_clause(query: &Val, args: &mut Vec<Val>) -> Result<String, String> {
    match query {
        Val::Obj(map) => {
            if map.is_empty() {
                return Ok(String::new());
            }
            let mut parts: Vec<String> = Vec::new();
            for (k, v) in map.iter() {
                match k.as_str() {
                    "$and" | "$or" => {
                        let arr = match v {
                            Val::Arr(a) => a,
                            _ => return Err(format!("{} expects an array", k)),
                        };
                        if arr.is_empty() {
                            // MongoDB: $and [] matches all, $or [] matches none.
                            parts.push(String::from(if k == "$and" { "1" } else { "0" }));
                            continue;
                        }
                        let mut inner = Vec::new();
                        for item in arr {
                            inner.push(where_clause(item, args)?);
                        }
                        let sep = if k == "$and" { " AND " } else { " OR " };
                        parts.push(format!("({})", inner.join(sep)));
                    }
                    op if op.starts_with('$') => {
                        return Err(format!(
                            "query operator '{}' is not supported with --target yet",
                            op
                        ))
                    }
                    field => parts.push(field_cond(field, v, args)?),
                }
            }
            Ok(parts.join(" AND "))
        }
        _ => Err(String::from("query must be a JSON object")),
    }
}

fn field_cond(field: &str, cond: &Val, args: &mut Vec<Val>) -> Result<String, String> {
    let col = qi(field);
    if let Val::Obj(map) = cond {
        if map.keys().any(|k| k.starts_with('$')) {
            let mut parts = Vec::new();
            for (op, v) in map.iter() {
                match op.as_str() {
                    "$eq" => {
                        args.push(to_arg(v));
                        parts.push(format!("{} = ?", col));
                    }
                    "$ne" => {
                        args.push(to_arg(v));
                        parts.push(format!("{} <> ?", col));
                    }
                    "$gt" => {
                        args.push(to_arg(v));
                        parts.push(format!("{} > ?", col));
                    }
                    "$gte" => {
                        args.push(to_arg(v));
                        parts.push(format!("{} >= ?", col));
                    }
                    "$lt" => {
                        args.push(to_arg(v));
                        parts.push(format!("{} < ?", col));
                    }
                    "$lte" => {
                        args.push(to_arg(v));
                        parts.push(format!("{} <= ?", col));
                    }
                    "$in" => {
                        let arr = match v {
                            Val::Arr(a) => a,
                            _ => return Err(String::from("$in expects an array")),
                        };
                        if arr.is_empty() {
                            parts.push(String::from("0")); // matches nothing
                            continue;
                        }
                        let mut ph = Vec::new();
                        for item in arr {
                            args.push(to_arg(item));
                            ph.push(String::from("?"));
                        }
                        parts.push(format!("{} IN ({})", col, ph.join(", ")));
                    }
                    "$nin" => {
                        let arr = match v {
                            Val::Arr(a) => a,
                            _ => return Err(String::from("$nin expects an array")),
                        };
                        if arr.is_empty() {
                            parts.push(String::from("1")); // matches everything
                            continue;
                        }
                        let mut ph = Vec::new();
                        for item in arr {
                            args.push(to_arg(item));
                            ph.push(String::from("?"));
                        }
                        parts.push(format!("{} NOT IN ({})", col, ph.join(", ")));
                    }
                    "$exists" => {
                        let want = match v {
                            Val::Bool(b) => *b,
                            _ => return Err(String::from("$exists expects true or false")),
                        };
                        parts.push(if want {
                            format!("{} IS NOT NULL", col)
                        } else {
                            format!("{} IS NULL", col)
                        });
                    }
                    other => {
                        return Err(format!(
                            "query operator '{}' is not supported with --target yet",
                            other
                        ))
                    }
                }
            }
            return Ok(format!("({})", parts.join(" AND ")));
        }
    }
    match cond {
        // MongoDB {a:null} matches missing-or-null; SQL needs IS NULL.
        Val::Null => Ok(format!("{} IS NULL", col)),
        _ => {
            args.push(to_arg(cond));
            Ok(format!("{} = ?", col))
        }
    }
}

fn order_clause(sort: Option<&Val>) -> Result<String, String> {
    let spec = match sort {
        None => return Ok(String::new()),
        Some(s) => s,
    };
    match spec {
        Val::Obj(map) if map.is_empty() => Ok(String::new()),
        Val::Obj(map) => {
            let mut parts = Vec::new();
            for (k, v) in map.iter() {
                let dir = match v {
                    Val::Num(n) if *n < 0.0 => "DESC",
                    _ => "ASC",
                };
                parts.push(format!("{} {}", qi(k), dir));
            }
            Ok(format!(" ORDER BY {}", parts.join(", ")))
        }
        _ => Err(String::from("--sort must be a JSON object")),
    }
}

// ---------------------------------------------------------------------------
// Schema probe + mutation statements
// ---------------------------------------------------------------------------

fn table_columns(conn: &Conn, table: &str) -> Result<Vec<String>, String> {
    let sql = format!("PRAGMA table_info({})", qi(table));
    let steps = execute(conn, &[(sql, Vec::new())])?;
    let step = steps
        .into_iter()
        .next()
        .ok_or_else(|| format!("table '{}' not found in target", table))?;
    let mut cols = Vec::new();
    for row in &step.rows {
        // PRAGMA table_info rows: [cid, name, type, notnull, dflt_value, pk]
        if let Some(Val::Str(name)) = row.get(1) {
            cols.push(name.clone());
        }
    }
    if cols.is_empty() {
        return Err(format!("table '{}' not found in target", table));
    }
    Ok(cols)
}

fn insert_stmt(table: &str, doc: &Val, cols: &[String]) -> Result<(String, Vec<Val>), String> {
    let map = match doc {
        Val::Obj(o) => o,
        _ => return Err(String::from("insert requires documents (JSON objects)")),
    };
    if map.is_empty() {
        return Ok((format!("INSERT INTO {} DEFAULT VALUES", qi(table)), Vec::new()));
    }
    let mut names: Vec<&String> = Vec::new();
    for k in map.keys() {
        if !cols.iter().any(|c| c == k) {
            return Err(format!(
                "document key '{}' is not a column of table '{}'",
                k, table
            ));
        }
        names.push(k);
    }
    let mut sql = format!("INSERT INTO {} (", qi(table));
    let mut ph = Vec::new();
    let mut args = Vec::new();
    for (i, k) in names.iter().enumerate() {
        if i > 0 {
            sql.push_str(", ");
        }
        sql.push_str(&qi(k));
        ph.push(String::from("?"));
        args.push(to_arg(map.get(k).unwrap_or(&Val::Null)));
    }
    sql.push_str(") VALUES (");
    sql.push_str(&ph.join(", "));
    sql.push(')');
    Ok((sql, args))
}

/// Write-back for one updated row. SET covers *every* column except `_id`
/// (missing keys become NULL) so the row mirrors file-mode replace
/// semantics, including `$unset`. A changed `_id` updates the key itself.
fn update_stmt(
    table: &str,
    row_id: &Val,
    next: &Val,
    cols: &[String],
) -> Result<(String, Vec<Val>), String> {
    let map = match next {
        Val::Obj(o) => o,
        _ => return Err(String::from("update produced a non-object document")),
    };
    for k in map.keys() {
        if k != "_id" && !cols.iter().any(|c| c == k) {
            return Err(format!(
                "document key '{}' is not a column of table '{}'",
                k, table
            ));
        }
    }
    let mut set = Vec::new();
    let mut args = Vec::new();
    for col in cols {
        if col == "_id" {
            continue;
        }
        set.push(format!("{} = ?", qi(col)));
        args.push(to_arg(map.get(col).unwrap_or(&Val::Null)));
    }
    if set.is_empty() {
        return Ok((String::new(), Vec::new())); // nothing to write
    }
    args.push(to_arg(row_id));
    Ok((
        format!(
            "UPDATE {} SET {} WHERE \"_id\" = ?",
            qi(table),
            set.join(", ")
        ),
        args,
    ))
}

// ---------------------------------------------------------------------------
// Local plans (pure — engine-backed, unit-tested)
// ---------------------------------------------------------------------------

struct UpdatePlan {
    matched: usize,
    modified: usize,
    upserted: usize,
    affected: Vec<Val>,
    /// (original row id, next document) for rows whose write-back differs.
    changed: Vec<(Val, Val)>,
    upsert_doc: Option<Val>,
}

fn ensure_remote_id(opts: &Options, doc: &mut Val) {
    if opts.no_id {
        return;
    }
    if opts.auto_id || engine::get_path(doc, "_id").is_none() {
        if let Val::Obj(o) = doc {
            o.insert(String::from("_id"), Val::str(&store::gen_id()));
        }
    }
}

/// Mirror of `store::update_op`'s matching loop over already-fetched rows.
fn plan_update(
    docs: &[Val],
    query: &Val,
    update: &Val,
    single: bool,
    opts: &Options,
) -> Result<UpdatePlan, String> {
    let returning = opts.returning.as_ref();
    let mut p = UpdatePlan {
        matched: 0,
        modified: 0,
        upserted: 0,
        affected: Vec::new(),
        changed: Vec::new(),
        upsert_doc: None,
    };
    for doc in docs {
        p.matched += 1;
        if single && p.matched > 1 {
            p.matched -= 1;
            break;
        }
        let row_id = engine::get_path(doc, "_id").cloned().ok_or_else(|| {
            format!(
                "row without an _id cannot be updated with --target ({})",
                head(&json::serialize(doc), 80)
            )
        })?;
        let mut next = doc.clone();
        let changed = engine::apply_update(&mut next, update)?;
        if changed {
            p.modified += 1;
            p.changed.push((row_id, next.clone()));
        }
        match returning {
            Some(proj) => p.affected.push(engine::project(&next, proj)?),
            None => p.affected.push(next.clone()),
        }
    }
    if p.matched == 0 && opts.upsert {
        let mut new_doc = engine::build_upsert_doc(query, update)?;
        ensure_remote_id(opts, &mut new_doc);
        match returning {
            Some(proj) => p.affected.push(engine::project(&new_doc, proj)?),
            None => p.affected.push(new_doc.clone()),
        }
        p.upsert_doc = Some(new_doc);
        p.upserted = 1;
    }
    Ok(p)
}

fn push_docs(out: &mut Vec<Val>, v: &Val) {
    match v {
        Val::Arr(a) => out.extend(a.iter().cloned()),
        other => out.push(other.clone()),
    }
}

fn is_empty_query(q: &Val) -> bool {
    matches!(q, Val::Obj(o) if o.is_empty())
}

// ---------------------------------------------------------------------------
// Commands
// ---------------------------------------------------------------------------

fn fetch_docs(conn: &Conn, table: &str, req: &Request, one: bool) -> Result<Vec<Val>, String> {
    let mut args: Vec<Val> = Vec::new();
    let mut sql = format!("SELECT * FROM {}", qi(table));
    let w = where_clause(&req.query, &mut args)?;
    if !w.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&w);
    }
    sql.push_str(&order_clause(req.opts.sort.as_ref())?);
    let distinct = req.opts.distinct;
    if one && !distinct {
        sql.push_str(" LIMIT 1");
    }
    if !distinct && !one {
        // Window push-down: SQL applies WHERE → ORDER → LIMIT → OFFSET,
        // the same order the file engine applies match → window.
        let limit = req.opts.limit;
        let skip = req.opts.skip.unwrap_or(0);
        match limit {
            Some(l) if l >= 0 => {
                sql.push_str(&format!(" LIMIT {}", l));
                if skip > 0 {
                    sql.push_str(&format!(" OFFSET {}", skip));
                }
            }
            _ => {
                if skip > 0 {
                    sql.push_str(" LIMIT -1");
                    sql.push_str(&format!(" OFFSET {}", skip));
                }
            }
        }
    }
    let steps = execute(conn, &[(sql, args)])?;
    let step = one_step(steps)?;
    let mut docs: Vec<Val> = step.rows.iter().map(|r| row_to_doc(&step, r)).collect();
    if distinct {
        // Dedupe by serialized document (file-mode dedupes whole docs).
        let mut seen: Vec<String> = Vec::new();
        let mut out = Vec::new();
        for d in docs {
            let key = json::serialize(&d);
            if !seen.iter().any(|s| *s == key) {
                seen.push(key);
                out.push(d);
            }
        }
        docs = out;
        if one {
            docs.truncate(1);
        } else {
            let skip = req.opts.skip.unwrap_or(0).max(0) as usize;
            if skip > 0 {
                let n = core::cmp::min(skip, docs.len());
                docs.drain(..n);
            }
            if let Some(l) = req.opts.limit {
                if l >= 0 {
                    docs.truncate(l as usize);
                }
            }
        }
    }
    if let Some(proj) = &req.opts.select {
        let mut out = Vec::with_capacity(docs.len());
        for d in &docs {
            out.push(engine::project(d, proj)?);
        }
        docs = out;
    }
    Ok(docs)
}

fn cmd_find(conn: &Conn, table: &str, req: &Request) -> Result<Val, String> {
    let one = req.op == "find-one";
    let docs = fetch_docs(conn, table, req, one)?;
    if one {
        return Ok(docs.into_iter().next().unwrap_or(Val::Null));
    }
    Ok(Val::Arr(docs))
}

fn cmd_count(conn: &Conn, table: &str, req: &Request) -> Result<Val, String> {
    if req.opts.distinct {
        return Err(String::from(
            "count --distinct is not supported with --target yet",
        ));
    }
    let mut args: Vec<Val> = Vec::new();
    let mut sql = format!("SELECT COUNT(*) AS n FROM {}", qi(table));
    let w = where_clause(&req.query, &mut args)?;
    if !w.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&w);
    }
    let steps = execute(conn, &[(sql, args)])?;
    let step = one_step(steps)?;
    let mut n = step
        .rows
        .first()
        .and_then(|r| r.first())
        .and_then(num_i64)
        .unwrap_or(0);
    // File-mode contract: count caps at --limit and ignores --skip.
    if let Some(l) = req.opts.limit {
        if l >= 0 && n > l {
            n = l;
        }
    }
    Ok(Val::int(n))
}

fn cmd_insert(conn: &Conn, table: &str, req: &Request) -> Result<Val, String> {
    let mut docs: Vec<Val> = Vec::new();
    if let Some(d) = &req.docs {
        push_docs(&mut docs, d);
    }
    if let Some(d) = &req.doc {
        push_docs(&mut docs, d);
    }
    if docs.is_empty() {
        return Err(String::from(
            "insert requires a document or an array of documents",
        ));
    }
    for d in docs.iter_mut() {
        ensure_remote_id(&req.opts, d);
    }
    let cols = table_columns(conn, table)?;
    let mut stmts: Vec<(String, Vec<Val>)> = Vec::new();
    for d in &docs {
        stmts.push(insert_stmt(table, d, &cols)?);
    }
    let ids: Vec<Val> = docs
        .iter()
        .map(|d| engine::get_path(d, "_id").cloned().unwrap_or(Val::Null))
        .collect();
    let returning = req.opts.returning.as_ref();
    let inserted: Vec<Val> = match returning {
        Some(proj) => {
            let mut out = Vec::with_capacity(docs.len());
            for d in &docs {
                out.push(engine::project(d, proj)?);
            }
            out
        }
        None => docs.clone(),
    };
    let mut result = Obj::new();
    result.insert(String::from("insertedCount"), Val::int(ids.len() as i64));
    result.insert(String::from("insertedIds"), Val::Arr(ids));
    if returning.is_some() {
        result.insert(String::from("documents"), Val::Arr(inserted));
    }
    if req.opts.dry_run {
        result.insert(String::from("dryRun"), Val::Bool(true));
        return Ok(Val::Obj(result));
    }
    execute(conn, &stmts)?;
    Ok(Val::Obj(result))
}

fn cmd_update(conn: &Conn, table: &str, req: &Request, single: bool) -> Result<Val, String> {
    let update = req
        .update
        .as_ref()
        .ok_or_else(|| String::from("update requires an update document"))?;
    let docs = fetch_docs(conn, table, req, single)?;
    let plan = plan_update(&docs, &req.query, update, single, &req.opts)?;

    let mut result = Obj::new();
    result.insert(
        String::from("matchedCount"),
        Val::int(plan.matched as i64),
    );
    result.insert(
        String::from("modifiedCount"),
        Val::int(plan.modified as i64),
    );
    result.insert(
        String::from("upsertedCount"),
        Val::int(plan.upserted as i64),
    );
    if req.opts.returning.is_some() {
        result.insert(String::from("documents"), Val::Arr(plan.affected));
    }
    if req.opts.dry_run {
        result.insert(String::from("dryRun"), Val::Bool(true));
        return Ok(Val::Obj(result));
    }
    if !plan.changed.is_empty() || plan.upsert_doc.is_some() {
        let cols = table_columns(conn, table)?;
        if !cols.iter().any(|c| c == "_id") {
            return Err(format!(
                "table '{}' needs an _id column for update with --target",
                table
            ));
        }
        let mut stmts: Vec<(String, Vec<Val>)> = Vec::new();
        for (row_id, next) in &plan.changed {
            let (sql, args) = update_stmt(table, row_id, next, &cols)?;
            if !sql.is_empty() {
                stmts.push((sql, args));
            }
        }
        if let Some(new_doc) = &plan.upsert_doc {
            stmts.push(insert_stmt(table, new_doc, &cols)?);
        }
        if !stmts.is_empty() {
            execute(conn, &stmts)?;
        }
    }
    Ok(Val::Obj(result))
}

fn cmd_delete(conn: &Conn, table: &str, req: &Request, single: bool) -> Result<Val, String> {
    if is_empty_query(&req.query) && !req.opts.allow_delete_all {
        return Err(String::from(
            "refusing to delete with an empty query — pass --allow-delete-all to confirm",
        ));
    }
    let docs = fetch_docs(conn, table, req, single)?;
    let returning = req.opts.returning.as_ref();
    let removed: Vec<Val> = match returning {
        Some(proj) => {
            let mut out = Vec::with_capacity(docs.len());
            for d in &docs {
                out.push(engine::project(d, proj)?);
            }
            out
        }
        None => docs.clone(),
    };
    let deleted = docs.len();
    let mut result = Obj::new();
    result.insert(String::from("deletedCount"), Val::int(deleted as i64));
    if returning.is_some() {
        result.insert(String::from("documents"), Val::Arr(removed));
    }
    if req.opts.dry_run {
        result.insert(String::from("dryRun"), Val::Bool(true));
        return Ok(Val::Obj(result));
    }
    if deleted > 0 {
        if single {
            // Precise single-row delete by id (SQLite has no DELETE … LIMIT).
            let id = engine::get_path(&docs[0], "_id")
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "row without an _id cannot be deleted with --target (table '{}')",
                        table
                    )
                })?;
            let stmt = format!("DELETE FROM {} WHERE \"_id\" = ?", qi(table));
            execute(conn, &[(stmt, vec![to_arg(&id)])])?;
        } else {
            let mut args: Vec<Val> = Vec::new();
            let w = where_clause(&req.query, &mut args)?;
            let sql = if w.is_empty() {
                format!("DELETE FROM {}", qi(table))
            } else {
                format!("DELETE FROM {} WHERE {}", qi(table), w)
            };
            execute(conn, &[(sql, args)])?;
        }
    }
    Ok(Val::Obj(result))
}

// ---------------------------------------------------------------------------
// Entry point (called from `cli::run`)
// ---------------------------------------------------------------------------

pub fn run(target_name: &str, req: &Request, pretty: bool) -> Result<i32, String> {
    let table = match &req.target {
        Target::File { path } if !path.is_empty() => path.clone(),
        Target::File { .. } => {
            return Err(String::from(
                "remote targets need a table name: mosql-file <table> --target <name> <command>",
            ))
        }
        Target::Db { .. } => {
            return Err(String::from(
                "--target does not combine with --db; pass a table name instead",
            ))
        }
    };
    let conn = load_conn(target_name)?;
    let data = match req.op.as_str() {
        "find" | "find-one" => cmd_find(&conn, &table, req)?,
        "count" => cmd_count(&conn, &table, req)?,
        "insert" | "insert-one" | "insert-many" => cmd_insert(&conn, &table, req)?,
        "update" | "update-one" => cmd_update(&conn, &table, req, req.op == "update-one")?,
        "delete" | "delete-one" => cmd_delete(&conn, &table, req, req.op == "delete-one")?,
        other => {
            return Err(format!(
                "command '{}' is not supported with --target yet",
                other
            ))
        }
    };
    Ok(cli::emit(&data, &req.opts, pretty, None))
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::{Read, Write};

    #[test]
    fn parses_urls() {
        let u = parse_url("https://db-org.turso.io/v2/pipeline").unwrap();
        assert!(u.https);
        assert_eq!(u.host, "db-org.turso.io");
        assert_eq!(u.port, 443);
        assert_eq!(u.path, "/v2/pipeline");

        let u = parse_url("http://127.0.0.1:8080/x?y=1").unwrap();
        assert!(!u.https);
        assert_eq!(u.host, "127.0.0.1");
        assert_eq!(u.port, 8080);
        assert_eq!(u.path, "/x?y=1");

        assert!(parse_url("ftp://x").is_err());
        assert!(parse_url("no-scheme").is_err());
    }

    #[test]
    fn builds_where_pushdown() {
        let mut args = Vec::new();
        let q = json::parse(r#"{"age":{"$gt":20},"name":"ada"}"#).unwrap();
        let w = where_clause(&q, &mut args).unwrap();
        assert_eq!(w, r#"("age" > ?) AND "name" = ?"#);
        assert_eq!(args.len(), 2);

        let mut args = Vec::new();
        let q = json::parse(r#"{"$or":[{"a":1},{"b":{"$in":[1,2]}}]}"#).unwrap();
        let w = where_clause(&q, &mut args).unwrap();
        assert_eq!(w, r#"("a" = ? OR ("b" IN (?, ?)))"#);
        assert_eq!(args.len(), 3);

        let mut args = Vec::new();
        assert_eq!(where_clause(&json::parse("{}").unwrap(), &mut args).unwrap(), "");
        assert!(args.is_empty());

        // Unsupported operators are refused, not silently fetched.
        let mut args = Vec::new();
        let q = json::parse(r#"{"name":{"$regex":"^a"}}"#).unwrap();
        let err = where_clause(&q, &mut args).unwrap_err();
        assert!(err.contains("$regex"), "err={}", err);

        // $in: [] matches nothing; $nin: [] matches everything.
        let mut args = Vec::new();
        let q = json::parse(r#"{"a":{"$in":[]}}"#).unwrap();
        assert_eq!(where_clause(&q, &mut args).unwrap(), "(0)");
        let mut args = Vec::new();
        let q = json::parse(r#"{"a":{"$nin":[]}}"#).unwrap();
        assert_eq!(where_clause(&q, &mut args).unwrap(), "(1)");

        // null equality uses IS NULL (SQL `= NULL` never matches).
        let mut args = Vec::new();
        let q = json::parse(r#"{"a":null}"#).unwrap();
        assert_eq!(where_clause(&q, &mut args).unwrap(), r#""a" IS NULL"#);
    }

    #[test]
    fn builds_typed_args() {
        let a = to_arg(&Val::Num(42.0));
        if let Val::Obj(o) = &a {
            assert_eq!(o.get("type"), Some(&Val::str("integer")));
            assert_eq!(o.get("value"), Some(&Val::str("42")));
        } else {
            panic!("arg must be an object");
        }
        let a = to_arg(&Val::Bool(true));
        if let Val::Obj(o) = &a {
            assert_eq!(o.get("value"), Some(&Val::str("1")));
        } else {
            panic!("arg must be an object");
        }
        let a = to_arg(&Val::Null);
        if let Val::Obj(o) = &a {
            assert_eq!(o.get("type"), Some(&Val::str("null")));
        } else {
            panic!("arg must be an object");
        }
        let a = to_arg(&Val::Arr(vec![Val::int(1)]));
        if let Val::Obj(o) = &a {
            assert_eq!(o.get("type"), Some(&Val::str("text")));
            assert_eq!(o.get("value"), Some(&Val::str("[1]")));
        } else {
            panic!("arg must be an object");
        }
    }

    #[test]
    fn builds_order_clause() {
        assert_eq!(order_clause(None).unwrap(), "");
        let s = json::parse(r#"{"age":-1,"name":1}"#).unwrap();
        assert_eq!(order_clause(Some(&s)).unwrap(), r#" ORDER BY "age" DESC, "name" ASC"#);
        assert!(order_clause(Some(&Val::str("age"))).is_err());
    }

    #[test]
    fn builds_insert_and_update_statements() {
        let cols = vec![String::from("_id"), String::from("name"), String::from("age")];
        let doc = json::parse(r#"{"_id":"abc","name":"ada","age":36}"#).unwrap();
        let (sql, args) = insert_stmt("users", &doc, &cols).unwrap();
        assert_eq!(sql, r#"INSERT INTO "users" ("_id", "name", "age") VALUES (?, ?, ?)"#);
        assert_eq!(args.len(), 3);

        // Unknown key → clear error, never a silent drop.
        let doc = json::parse(r#"{"_id":"x","nope":1}"#).unwrap();
        let err = insert_stmt("users", &doc, &cols).unwrap_err();
        assert!(err.contains("nope"), "err={}", err);

        // Write-back sets every column; a missing key becomes NULL.
        let next = json::parse(r#"{"_id":"abc","name":"ada"}"#).unwrap();
        let (sql, args) = update_stmt("users", &Val::str("abc"), &next, &cols).unwrap();
        assert_eq!(sql, r#"UPDATE "users" SET "name" = ?, "age" = ? WHERE "_id" = ?"#);
        assert_eq!(args.len(), 3);
        // args: name, age(NULL), id
        assert_eq!(args[1], to_arg(&Val::Null));
        assert_eq!(args[2], to_arg(&Val::str("abc")));
    }

    #[test]
    fn plans_updates_like_the_file_engine() {
        let docs = vec![
            json::parse(r#"{"_id":"a","age":20}"#).unwrap(),
            json::parse(r#"{"_id":"b","age":30}"#).unwrap(),
        ];
        let query = json::parse(r#"{"age":{"$gte":20}}"#).unwrap();
        let update = json::parse(r#"{"$set":{"age":21}}"#).unwrap();
        let plan = plan_update(&docs, &query, &update, false, &Options::default()).unwrap();
        assert_eq!(plan.matched, 2);
        assert_eq!(plan.modified, 2);
        assert_eq!(plan.upserted, 0);
        assert_eq!(plan.changed.len(), 2);
        assert_eq!(plan.affected.len(), 2); // affected includes unchanged matches

        // update-one stops after the first match.
        let plan = plan_update(&docs, &query, &update, true, &Options::default()).unwrap();
        assert_eq!(plan.matched, 1);
        assert_eq!(plan.changed.len(), 1);

        // upsert with no match builds the document.
        let q = json::parse(r#"{"name":"x"}"#).unwrap();
        let u = json::parse(r#"{"$set":{"age":1}}"#).unwrap();
        let mut opts = Options::default();
        opts.upsert = true;
        let plan = plan_update(&[], &q, &u, false, &opts).unwrap();
        assert_eq!(plan.matched, 0);
        assert_eq!(plan.upserted, 1);
        assert!(plan.upsert_doc.is_some());
    }

    #[test]
    fn parses_pipeline_responses() {
        // Typed-cell form.
        let body = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{
            "cols":[{"name":"_id"},{"name":"age"}],
            "rows":[[{"type":"text","value":"abc"},{"type":"integer","value":"42"}]],
            "affected_row_count":0}}},{"type":"ok","response":{"type":"close"}}]}"#;
        let steps = parse_pipeline(body).unwrap();
        assert_eq!(steps.len(), 1);
        assert_eq!(steps[0].cols, vec!["_id", "age"]);
        assert_eq!(steps[0].rows.len(), 1);
        assert_eq!(steps[0].rows[0][0], Val::str("abc"));
        assert_eq!(steps[0].rows[0][1], Val::Num(42.0));

        // Raw-cell form (defensive: both shapes have been observed).
        let body = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{
            "cols":["n"],"rows":[[5]],"affected_row_count":1}}}]}"#;
        let steps = parse_pipeline(body).unwrap();
        assert_eq!(steps[0].rows[0][0], Val::Num(5.0));
        assert_eq!(steps[0].affected, 1);

        // Error responses surface their message.
        let body = r#"{"results":[{"type":"error","error_name":"SQLiteError","message":"no such table: nope"}]}"#;
        let err = parse_pipeline(body).unwrap_err();
        assert!(err.contains("no such table: nope"), "err={}", err);
    }

    #[test]
    fn builds_pipeline_payload() {
        let stmts = vec![(
            String::from("SELECT * FROM \"t\" WHERE \"a\" = ?"),
            vec![to_arg(&Val::Num(1.0))],
        )];
        let p = build_pipeline(&stmts);
        assert!(p.starts_with("{\"requests\":[{\"type\":\"execute\",\"stmt\":{\"sql\":\"SELECT"));
        assert!(p.contains("\"args\":[{\"type\":\"integer\",\"value\":\"1\"}]"));
        assert!(p.ends_with(",{\"type\":\"close\"}]}"));
    }

    #[test]
    fn loads_targets_from_json() {
        let text = r#"{"p":{"type":"turso","url":"https://db-org.turso.io/","token":"tok"}}"#;
        let c = conn_from_json("p", text).unwrap();
        assert_eq!(c.base, "https://db-org.turso.io"); // trailing slash trimmed
        assert_eq!(c.token, "tok");
        assert!(conn_from_json("missing", text).is_err());
        let bad = r#"{"p":{"type":"postgres","url":"https://x","token":"t"}}"#;
        let err = conn_from_json("p", bad).unwrap_err();
        assert!(err.contains("postgres"), "err={}", err);
        // CRLF in a token is stripped (header-injection hygiene).
        let sneaky = r#"{"p":{"type":"turso","url":"http://x","token":"a\r\nX-Evil: 1"}}"#;
        let c = conn_from_json("p", sneaky).unwrap();
        assert!(!c.token.contains('\r') && !c.token.contains('\n'));
    }

    /// End-to-end over a local mock: FFI → libcurl → HTTP → parse. Proves
    /// the whole client stack without touching the network.
    #[test]
    fn http_post_roundtrip_via_tiny_net() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let body = r#"{"results":[{"type":"ok","response":{"type":"execute","result":{
            "cols":[{"name":"n"}],"rows":[[7]],"affected_row_count":0}}}]}"#;
        let expected_body = String::from(body);
        let handle = std::thread::spawn(move || {
            let (mut sock, _) = listener.accept().unwrap();
            let mut req: Vec<u8> = Vec::new();
            let mut buf = [0u8; 8192];
            let head_end = loop {
                let n = sock.read(&mut buf).unwrap();
                if n == 0 {
                    break usize::MAX;
                }
                req.extend_from_slice(&buf[..n]);
                if let Some(pos) = req.windows(4).position(|w| w == b"\r\n\r\n") {
                    break pos;
                }
            };
            assert_ne!(head_end, usize::MAX, "request never sent its headers");
            let head_text = String::from_utf8_lossy(&req[..head_end]).into_owned();
            let mut content_len = 0usize;
            for line in head_text.lines() {
                let lower = line.to_ascii_lowercase();
                if let Some(v) = lower.strip_prefix("content-length:") {
                    content_len = v.trim().parse().unwrap();
                }
            }
            // Drain the body (may already be buffered).
            let mut got = req.len() - (head_end + 4);
            while got < content_len {
                let n = sock.read(&mut buf).unwrap();
                assert!(n > 0, "request body truncated");
                got += n;
            }
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                expected_body.len(),
                expected_body
            );
            sock.write_all(resp.as_bytes()).unwrap();
        });

        let url = format!("http://{}/v2/pipeline", addr);
        let (status, got) = http_post(
            &url,
            "Content-Type: application/json\r\n",
            "{\"requests\":[]}",
            true,
        )
        .unwrap();
        assert_eq!(status, 200);
        let steps = parse_pipeline(&got).unwrap();
        assert_eq!(steps[0].rows[0][0], Val::Num(7.0));
        handle.join().unwrap();
    }
}
