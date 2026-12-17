//! `--target <name>` — remote serverless-DB backends (feature `remote`).
//!
//! Five providers share one command surface. The HTTP client is the
//! native transport in `./native.rs` (libcurl / CFNetwork / WinHTTP);
//! targets live in `./mosql-targets.json` (secrets never in argv):
//!
//! | `type`        | wire                                       | dialect  |
//! |---------------|--------------------------------------------|----------|
//! | `turso`       | libSQL HTTPS `/v2/pipeline` (typed args)   | sqlite   |
//! | `neon`        | Neon HTTP `/sql` (`$1..$n` params)         | postgres |
//! | `d1`          | Cloudflare D1 `/query` (string params)     | sqlite   |
//! | `planetscale` | Vitess `psdb…/Execute` (SQL inlined)       | mysql    |
//! | `layerbase`   | Layerbase `/databases/:id/query` (inlined) | config   |
//!
//! ```json
//! {
//!   "turso-prod": {"type":"turso","url":"https://db-org.turso.io","token":"…"},
//!   "neon-prod":  {"type":"neon","url":"https://ep-x.y.aws.neon.tech/sql","token":"postgresql://…"},
//!   "xata-prod":  {"type":"neon","url":"https://<workspace>.<region>.xata.sh/db/<db>:/sql","token":"…"},
//!   "d1-prod":    {"type":"d1","url":"https://api.cloudflare.com/client/v4/accounts/<acct>/d1/database/<db>","token":"…"},
//!   "ps-prod":    {"type":"planetscale","url":"https://aws.connect.psdb.cloud","user":"…","password":"…"},
//!   "lb-prod":    {"type":"layerbase","url":"https://cloud.layerbase.dev/v1/databases/<uuid>","token":"sk_…","dialect":"postgres"}
//! }
//! ```
//!
//! Usage keeps the file grammar — the positional slot becomes the table:
//!
//! ```text
//! mosql-file users --target turso-prod find '{age:{"$gt":20}}' --limit 10
//! mosql-file users --target neon-prod insert '{name:"ada"}'
//! ```
//!
//! Query strategy: predicates push down to **SQL** — parameterised where the
//! wire supports parameters (`turso`/`neon`/`d1`), inlined as escaped
//! literals where it does not (`planetscale`/`layerbase` take a complete
//! SQL string) — and update operators keep full parity via read-modify-write
//! through the existing engine. Operators SQL cannot carry are refused with
//! a clear error rather than silently fetched.
//!
//! Known gaps (documented, tested): `$ne`/`$nin` exclude SQL NULL rows where
//! MongoDB matches missing fields; `count --distinct` is refused;
//! `aggregate`/`distinct`/`schema`/`serve` are file-only; `planetscale` and
//! `layerbase` run multi-statement writes sequentially (not one
//! transaction); a `layerbase` query is capped at 10240 characters by the
//! service.

use alloc::format;
use alloc::string::String;
use alloc::vec;
use alloc::vec::Vec;

use crate::cli;
use crate::engine;
use crate::json::{self, Obj, Val};
use crate::store::{self, Options, Request, Target};
use crate::sys;

mod d1;
mod layerbase;
mod native;
mod neon;
mod planetscale;
mod turso;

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
    // Reads may re-establish a dropped connection; mutations never retry
    // (a network error after a write is ambiguous — the caller sees it).
    let mut net_retries: u32 = if retry_safe { 2 } else { 0 };
    loop {
        let mut buf = alloc::vec![0u8; cap];
        let (status, full) = native::request(
            "POST",
            u.https,
            &u.host,
            u.port,
            &u.path,
            headers,
            body.as_bytes(),
            HTTP_TIMEOUT_MS,
            &mut buf,
        );
        if status < 0 {
            if status == -3 && net_retries > 0 {
                net_retries -= 1;
                continue;
            }
            let why = match status {
                -1 => "http client init failed",
                -2 => "url too long",
                -3 => "network request failed",
                -4 => "could not read http status",
                -6 => "http client busy (concurrent request)",
                _ => "no http status",
            };
            return Err(format!("{} (http code {})", why, status));
        }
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
// Target configuration — provider, dialect, connection
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq)]
enum Provider {
    Turso,
    Neon,
    D1,
    PlanetScale,
    Layerbase,
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum DialectKind {
    Sqlite,
    Postgres,
    Mysql,
}

/// Identifier quoting + the handful of dialect forks our statements hit.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Dialect {
    kind: DialectKind,
}

impl Dialect {
    fn sqlite() -> Self {
        Dialect {
            kind: DialectKind::Sqlite,
        }
    }
    fn postgres() -> Self {
        Dialect {
            kind: DialectKind::Postgres,
        }
    }
    fn mysql() -> Self {
        Dialect {
            kind: DialectKind::Mysql,
        }
    }

    fn quote_char(&self) -> char {
        match self.kind {
            DialectKind::Mysql => '`',
            _ => '"',
        }
    }

    /// `LIMIT <x>` for "no limit" when OFFSET is present — file mode's
    /// `LIMIT -1` is SQLite-only (MySQL rejects it outright).
    fn limit_all(&self) -> &'static str {
        match self.kind {
            DialectKind::Sqlite => "-1",
            DialectKind::Postgres => "ALL",
            DialectKind::Mysql => "18446744073709551615",
        }
    }

    fn bool_lit(&self, b: bool) -> &'static str {
        match self.kind {
            DialectKind::Postgres => {
                if b {
                    "TRUE"
                } else {
                    "FALSE"
                }
            }
            _ => {
                if b {
                    "1"
                } else {
                    "0"
                }
            }
        }
    }

    /// Empty-document insert (MySQL rejects `DEFAULT VALUES`).
    fn insert_default(&self, table: &str) -> String {
        match self.kind {
            DialectKind::Mysql => format!("INSERT INTO {} () VALUES ()", qi(self, table)),
            _ => format!("INSERT INTO {} DEFAULT VALUES", qi(self, table)),
        }
    }

    /// Column discovery — one portable query per dialect family.
    fn columns_stmt(&self, table: &str) -> (String, Vec<Val>) {
        match self.kind {
            DialectKind::Sqlite => (
                format!("PRAGMA table_info({})", qi(self, table)),
                Vec::new(),
            ),
            DialectKind::Postgres => (
                String::from(
                    "SELECT column_name FROM information_schema.columns \
                     WHERE table_schema = 'public' AND table_name = ? \
                     ORDER BY ordinal_position",
                ),
                vec![Val::str(table)],
            ),
            DialectKind::Mysql => (
                String::from(
                    "SELECT column_name FROM information_schema.columns \
                     WHERE table_schema = DATABASE() AND table_name = ? \
                     ORDER BY ordinal_position",
                ),
                vec![Val::str(table)],
            ),
        }
    }
}

#[derive(Debug)]
struct Conn {
    provider: Provider,
    /// Base url without a trailing slash (scheme://host[:port][/path]).
    base: String,
    token: String,
    user: String,
    password: String,
    dialect: Dialect,
}

fn bearer_headers(token: &str) -> String {
    format!(
        "Authorization: Bearer {}\r\nContent-Type: application/json\r\n",
        token
    )
}

/// Header-injection hygiene: a secret with CR/LF could forge headers.
fn clean_secret(s: &str) -> String {
    s.chars().filter(|c| *c != '\r' && *c != '\n').collect()
}

/// Strip `user:pass@` from a url's authority so `parse_url` sees a plain
/// host; returns (cleaned url, user, password).
fn split_userinfo(url: &str) -> (String, String, String) {
    let Some(sc) = url.find("://") else {
        return (String::from(url), String::new(), String::new());
    };
    let start = sc + 3;
    let end = url[start..]
        .find('/')
        .map(|i| start + i)
        .unwrap_or(url.len());
    let authority = &url[start..end];
    let Some(at) = authority.rfind('@') else {
        return (String::from(url), String::new(), String::new());
    };
    let ui = &authority[..at];
    let (u, p) = match ui.split_once(':') {
        Some((u, p)) => (u, p),
        None => (ui, ""),
    };
    let mut cleaned = String::with_capacity(url.len());
    cleaned.push_str(&url[..start]);
    cleaned.push_str(&url[start + at + 1..]);
    (cleaned, String::from(u), String::from(p))
}

/// `&Val` → `Option<&str>` as a bare function: the adapter submodules import
/// it with `use super::*` and pass it as a value (`and_then(as_str)`), which
/// `Val::as_str` also satisfies — kept as its own fn for those call sites.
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
        Some(t) => t.as_str().ok_or_else(|| format!("target '{}' type must be a string", name))?,
        None => "turso",
    };
    let provider = match kind {
        "turso" => Provider::Turso,
        "neon" => Provider::Neon,
        "d1" => Provider::D1,
        "planetscale" => Provider::PlanetScale,
        "layerbase" => Provider::Layerbase,
        other => {
            return Err(format!(
                "target type '{}' is not supported yet (supported: turso, neon, d1, planetscale, layerbase)",
                other
            ))
        }
    };
    let url = eo
        .get("url")
        .and_then(as_str)
        .ok_or_else(|| format!("target '{}' needs a url", name))?;
    if !url.starts_with("http://") && !url.starts_with("https://") {
        return Err(format!(
            "target '{}' url must start with http:// or https://",
            name
        ));
    }
    let (url, url_user, url_pass) = split_userinfo(url);
    let token = eo.get("token").and_then(as_str).unwrap_or("");
    let user = match eo.get("user").and_then(as_str) {
        Some(u) => String::from(u),
        None => url_user,
    };
    let password = match eo.get("password").and_then(as_str) {
        Some(p) => String::from(p),
        None => url_pass,
    };
    match provider {
        Provider::PlanetScale => {
            if user.is_empty() || password.is_empty() {
                return Err(format!(
                    "target '{}' needs user and password (or user:pass@ in the url)",
                    name
                ));
            }
        }
        _ => {
            if token.is_empty() {
                return Err(format!("target '{}' needs a token", name));
            }
        }
    }
    let dialect = match provider {
        Provider::Turso | Provider::D1 => Dialect::sqlite(),
        Provider::Neon => Dialect::postgres(),
        Provider::PlanetScale => Dialect::mysql(),
        Provider::Layerbase => match eo.get("dialect").and_then(as_str) {
            None => Dialect::postgres(),
            Some("mysql") | Some("mariadb") => Dialect::mysql(),
            Some("sqlite") | Some("libsql") | Some("sqlite3") => Dialect::sqlite(),
            Some("postgres") | Some("postgresql") | Some("pg") => Dialect::postgres(),
            Some(other) => {
                return Err(format!(
                    "target '{}' dialect '{}' is not supported (use postgres, mysql, or sqlite)",
                    name, other
                ))
            }
        },
    };
    Ok(Conn {
        provider,
        base: String::from(url.trim_end_matches('/')),
        token: clean_secret(token),
        user: clean_secret(&user),
        password: clean_secret(&password),
        dialect,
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

fn all_read(stmts: &[(String, Vec<Val>)]) -> bool {
    stmts.iter().all(|(s, _)| is_read_sql(s))
}

fn execute(conn: &Conn, stmts: &[(String, Vec<Val>)]) -> Result<Vec<Step>, String> {
    if stmts.is_empty() {
        return Err(String::from("no statements to execute"));
    }
    match conn.provider {
        Provider::Turso => turso::exec(conn, stmts),
        Provider::Neon => neon::exec(conn, stmts),
        Provider::D1 => d1::exec(conn, stmts),
        Provider::PlanetScale => planetscale::exec(conn, stmts),
        Provider::Layerbase => layerbase::exec(conn, stmts),
    }
}

// ---------------------------------------------------------------------------
// Placeholder machinery — every statement here is generated in this module,
// so a `?` outside quotes is always a placeholder (identifier and literal
// regions are skipped). Parameterised providers renumber them; inline
// providers substitute escaped literals.
// ---------------------------------------------------------------------------

fn map_placeholders(
    sql: &str,
    mut f: impl FnMut(usize) -> String,
) -> Result<(String, usize), String> {
    let mut out = String::with_capacity(sql.len() + 16);
    let mut count = 0usize;
    let mut quote: Option<char> = None;
    let mut chars = sql.chars().peekable();
    while let Some(c) = chars.next() {
        match quote {
            Some(q) => {
                out.push(c);
                if c == q {
                    if chars.peek() == Some(&q) {
                        // Doubled quote stays inside the region.
                        if let Some(n) = chars.next() {
                            out.push(n);
                        }
                    } else {
                        quote = None;
                    }
                }
            }
            None => match c {
                '"' | '\'' | '`' => {
                    quote = Some(c);
                    out.push(c);
                }
                '?' => {
                    out.push_str(&f(count));
                    count += 1;
                }
                _ => out.push(c),
            },
        }
    }
    Ok((out, count))
}

/// Render a statement for providers whose wire takes a complete SQL string
/// (planetscale, layerbase): every `?` becomes an escaped literal.
fn inline_stmt(d: &Dialect, sql: &str, args: &[Val]) -> Result<String, String> {
    let bad = core::cell::Cell::new(false);
    let (out, n) = map_placeholders(sql, |k| match args.get(k) {
        Some(v) => sql_literal(d, v),
        None => {
            bad.set(true);
            String::from("?")
        }
    })?;
    if bad.get() || n != args.len() {
        return Err(format!(
            "internal: statement has {} placeholders but {} arguments",
            n,
            args.len()
        ));
    }
    Ok(out)
}

/// Integer-valued f64 within i64 (the cast round-trips) → plain integer
/// text; else the float's shortest round-trip form. No std float methods:
/// this must compile in the no_std release build.
fn num_text(n: f64) -> String {
    if n >= i64::MIN as f64
        && n < 9_223_372_036_854_775_808.0 // 2^63: the as-i64 saturation edge
        && n == (n as i64) as f64
    {
        format!("{}", n as i64)
    } else {
        format!("{}", n)
    }
}

fn sql_literal(d: &Dialect, v: &Val) -> String {
    match v {
        Val::Null => String::from("NULL"),
        Val::Bool(b) => String::from(d.bool_lit(*b)),
        Val::Num(n) => {
            // JSON never carries NaN/Inf; be defensive anyway.
            if n.is_nan() || n.is_infinite() {
                return String::from("NULL");
            }
            num_text(*n)
        }
        Val::Str(s) => quote_str(d, s),
        other => quote_str(d, &json::serialize(other)),
    }
}

fn quote_str(d: &Dialect, s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('\'');
    for c in s.chars() {
        if c == '\'' {
            out.push_str("''");
        } else if c == '\\' && d.kind == DialectKind::Mysql {
            // MySQL treats backslash as an escape unless NO_BACKSLASH_ESCAPES.
            out.push_str("\\\\");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// Standard base64 with padding (Basic auth, Vitess row payloads).
fn b64_encode(s: &str) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let bytes = s.as_bytes();
    let mut out = String::with_capacity((bytes.len() + 2) / 3 * 4);
    for chunk in bytes.chunks(3) {
        let b = [
            chunk[0],
            *chunk.get(1).unwrap_or(&0),
            *chunk.get(2).unwrap_or(&0),
        ];
        let n = (b[0] as u32) << 16 | (b[1] as u32) << 8 | b[2] as u32;
        out.push(T[(n >> 18) as usize & 63] as char);
        out.push(T[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 {
            T[(n >> 6) as usize & 63] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            T[n as usize & 63] as char
        } else {
            '='
        });
    }
    out
}

fn b64_decode(s: &str) -> Result<Vec<u8>, String> {
    fn val(c: u8) -> Result<u32, String> {
        match c {
            b'A'..=b'Z' => Ok((c - b'A') as u32),
            b'a'..=b'z' => Ok((c - b'a') as u32 + 26),
            b'0'..=b'9' => Ok((c - b'0') as u32 + 52),
            b'+' => Ok(62),
            b'/' => Ok(63),
            _ => Err(String::from("invalid base64 in response")),
        }
    }
    let mut out = Vec::with_capacity(s.len() / 4 * 3);
    let mut acc = 0u32;
    let mut bits = 0u32;
    for &c in s.as_bytes() {
        if c == b'=' || c == b'\n' || c == b'\r' || c == b' ' {
            continue;
        }
        acc = (acc << 6) | val(c)?;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((acc >> bits) as u8);
        }
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// One-shot mock HTTP server for the provider round-trip tests: asserts the
// request path / header / body substrings, then answers with `respond`.
// ---------------------------------------------------------------------------

#[cfg(test)]
fn mock_one(
    expect_path: &str,
    expect_in: &[(&str, &str)],
    respond: &str,
) -> (String, std::thread::JoinHandle<()>) {
    use std::io::{Read, Write};
    let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    let expect_path = String::from(expect_path);
    let expect_in: Vec<(String, String)> = expect_in
        .iter()
        .map(|(a, b)| (String::from(*a), String::from(*b)))
        .collect();
    let respond = String::from(respond);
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
        // Byte-level check with Debug output: a failed run must show exactly
        // what hit the socket, not an interpretation of it.
        let expect_line = format!("POST {} HTTP/1.1", expect_path);
        let got_line = head_text
            .split('\n')
            .next()
            .unwrap_or("")
            .trim_end_matches('\r');
        assert!(
            got_line.as_bytes() == expect_line.as_bytes(),
            "path mismatch: expected {:?} got {:?} (req_len={}, head_end={})",
            expect_line,
            got_line,
            req.len(),
            head_end
        );
        let mut content_len = 0usize;
        for line in head_text.lines() {
            let lower = line.to_ascii_lowercase();
            if let Some(v) = lower.strip_prefix("content-length:") {
                content_len = v.trim().parse().unwrap();
            }
        }
        let mut got = req.len() - (head_end + 4);
        while got < content_len {
            let n = sock.read(&mut buf).unwrap();
            assert!(n > 0, "request body truncated");
            req.extend_from_slice(&buf[..n]);
            got += n;
        }
        let body_text =
            String::from_utf8_lossy(&req[head_end + 4..head_end + 4 + content_len]).into_owned();
        for (which, needle) in &expect_in {
            let hay = if which == "body" {
                &body_text
            } else {
                &head_text
            };
            assert!(
                hay.contains(needle),
                "{} missing {:?} in:\n{}",
                which,
                needle,
                hay
            );
        }
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            respond.len(),
            respond
        );
        sock.write_all(resp.as_bytes()).unwrap();
    });
    (format!("http://{}", addr), handle)
}

#[cfg(test)]
fn test_conn(provider: Provider, base: String, dialect: Dialect) -> Conn {
    Conn {
        provider,
        base,
        token: String::from("test-token"),
        user: String::from("u"),
        password: String::from("p"),
        dialect,
    }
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

fn one_step(steps: Vec<Step>) -> Result<Step, String> {
    steps
        .into_iter()
        .next()
        .ok_or_else(|| String::from("empty response from target"))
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

fn qi(d: &Dialect, name: &str) -> String {
    let q = d.quote_char();
    let esc = name.replace(q, &format!("{}{}", q, q));
    format!("{}{}{}", q, esc, q)
}

fn where_clause(d: &Dialect, query: &Val, args: &mut Vec<Val>) -> Result<String, String> {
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
                            inner.push(where_clause(d, item, args)?);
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
                    field => parts.push(field_cond(d, field, v, args)?),
                }
            }
            Ok(parts.join(" AND "))
        }
        _ => Err(String::from("query must be a JSON object")),
    }
}

fn field_cond(d: &Dialect, field: &str, cond: &Val, args: &mut Vec<Val>) -> Result<String, String> {
    let col = qi(d, field);
    if let Val::Obj(map) = cond {
        if map.keys().any(|k| k.starts_with('$')) {
            let mut parts = Vec::new();
            for (op, v) in map.iter() {
                match op.as_str() {
                    "$eq" => {
                        args.push(v.clone());
                        parts.push(format!("{} = ?", col));
                    }
                    "$ne" => {
                        args.push(v.clone());
                        parts.push(format!("{} <> ?", col));
                    }
                    "$gt" => {
                        args.push(v.clone());
                        parts.push(format!("{} > ?", col));
                    }
                    "$gte" => {
                        args.push(v.clone());
                        parts.push(format!("{} >= ?", col));
                    }
                    "$lt" => {
                        args.push(v.clone());
                        parts.push(format!("{} < ?", col));
                    }
                    "$lte" => {
                        args.push(v.clone());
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
                            args.push(item.clone());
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
                            args.push(item.clone());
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
            args.push(cond.clone());
            Ok(format!("{} = ?", col))
        }
    }
}

fn order_clause(d: &Dialect, sort: Option<&Val>) -> Result<String, String> {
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
                parts.push(format!("{} {}", qi(d, k), dir));
            }
            Ok(format!(" ORDER BY {}", parts.join(", ")))
        }
        _ => Err(String::from("--sort must be a JSON object")),
    }
}

// ---------------------------------------------------------------------------
// Schema probe + mutation statements
// ---------------------------------------------------------------------------

// --- table-schema cache --------------------------------------------------
// Every mutation used to pay a round trip for `table_columns`; now one
// discovery per (target, table) per process. Keyed by the connection's base
// url so distinct targets (and the serial test suite) never share entries.
// Staleness self-heals: schema-shaped errors bust the entry and are retried
// once (see cmd_insert / cmd_update).
static SCHEMA_CACHE: sys::GlobalSlot<Vec<(String, Vec<String>)>> =
    sys::GlobalSlot::new(Vec::new());
const SCHEMA_CACHE_CAP: usize = 64;

fn schema_key(conn: &Conn, table: &str) -> String {
    let mut k = conn.base.clone();
    k.push('\u{0}');
    k.push_str(table);
    k
}

fn schema_cached(key: &str) -> Option<Vec<String>> {
    sys::with_slot(&SCHEMA_CACHE, |entries| {
        entries
            .iter()
            .find(|(k, _)| k.as_str() == key)
            .map(|(_, c)| c.clone())
    })
}

fn schema_store(key: String, cols: Vec<String>) {
    sys::with_slot(&SCHEMA_CACHE, |entries| {
        entries.retain(|(k, _)| k != &key);
        if entries.len() >= SCHEMA_CACHE_CAP {
            entries.remove(0);
        }
        entries.push((key, cols));
    });
}

fn schema_bust(key: &str) {
    sys::with_slot(&SCHEMA_CACHE, |entries| {
        entries.retain(|(k, _)| k.as_str() != key);
    });
}

/// Errors that mean "our idea of the table is wrong": a stale cached column
/// list (locally: a document key the real table gained; remotely: a column
/// or table that changed under us). Only these trigger bust-and-retry.
fn schema_smells(e: &str) -> bool {
    let lc = e.to_ascii_lowercase();
    [
        "no such column",
        "does not exist",
        "unknown column",
        "has no column named",
        "is not a column of table",
    ]
    .iter()
    .any(|w| lc.contains(w))
}

fn table_columns(conn: &Conn, table: &str) -> Result<Vec<String>, String> {
    let key = schema_key(conn, table);
    if let Some(cols) = schema_cached(&key) {
        return Ok(cols);
    }
    let (sql, args) = conn.dialect.columns_stmt(table);
    let steps = execute(conn, &[(sql, args)])?;
    let step = steps
        .into_iter()
        .next()
        .ok_or_else(|| format!("table '{}' not found in target", table))?;
    // PRAGMA rows carry a `name` column at index 1; information_schema
    // rows return just the column name (position 0).
    let idx = if let Some(i) = step.cols.iter().position(|c| c == "name") {
        i
    } else if !step.cols.is_empty() {
        0
    } else {
        return Err(format!("table '{}' not found in target", table));
    };
    let mut cols = Vec::new();
    for row in &step.rows {
        if let Some(Val::Str(name)) = row.get(idx) {
            cols.push(name.clone());
        }
    }
    if cols.is_empty() {
        return Err(format!("table '{}' not found in target", table));
    }
    schema_store(key, cols.clone());
    Ok(cols)
}

fn insert_stmt(d: &Dialect, table: &str, doc: &Val, cols: &[String]) -> Result<(String, Vec<Val>), String> {
    let map = match doc {
        Val::Obj(o) => o,
        _ => return Err(String::from("insert requires documents (JSON objects)")),
    };
    if map.is_empty() {
        return Ok((d.insert_default(table), Vec::new()));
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
    let mut sql = format!("INSERT INTO {} (", qi(d, table));
    let mut ph = Vec::new();
    let mut args = Vec::new();
    for (i, k) in names.iter().enumerate() {
        if i > 0 {
            sql.push_str(", ");
        }
        sql.push_str(&qi(d, k));
        ph.push(String::from("?"));
        args.push(map.get(k).cloned().unwrap_or(Val::Null));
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
    d: &Dialect,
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
        set.push(format!("{} = ?", qi(d, col)));
        args.push(map.get(col).cloned().unwrap_or(Val::Null));
    }
    if set.is_empty() {
        return Ok((String::new(), Vec::new())); // nothing to write
    }
    args.push(row_id.clone());
    Ok((
        format!(
            "UPDATE {} SET {} WHERE {} = ?",
            qi(d, table),
            set.join(", "),
            qi(d, "_id")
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
    let mut sql = format!("SELECT * FROM {}", qi(&conn.dialect, table));
    let w = where_clause(&conn.dialect, &req.query, &mut args)?;
    if !w.is_empty() {
        sql.push_str(" WHERE ");
        sql.push_str(&w);
    }
    sql.push_str(&order_clause(&conn.dialect, req.opts.sort.as_ref())?);
    let distinct = req.opts.distinct;
    if one && !distinct {
        sql.push_str(" LIMIT 1");
        // File mode applies --skip before taking the first row; SQL needs
        // the OFFSET here (the non-one window below pushes its own).
        if let Some(s) = req.opts.skip {
            if s > 0 {
                sql.push_str(&format!(" OFFSET {}", s));
            }
        }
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
                    sql.push_str(&format!(" LIMIT {}", conn.dialect.limit_all()));
                    sql.push_str(&format!(" OFFSET {}", skip));
                }
            }
        }
    }
    let steps = execute(conn, &[(sql, args)])?;
    let step = one_step(steps)?;
    let mut docs: Vec<Val> = step.rows.iter().map(|r| row_to_doc(&step, r)).collect();
    if distinct {
        // Same pipeline as file mode (`store::apply_window`): sort (pushed
        // to SQL) → dedupe → skip → limit, so `--limit n` yields n unique
        // docs and `find-one --distinct --skip` lands on the same row as
        // the file engine. Dedupe is the shared BTreeSet helper — the old
        // inline Vec + linear scan was O(n²) on large result sets.
        store::dedupe(&mut docs);
        let skip = req.opts.skip.unwrap_or(0).max(0) as usize;
        if skip > 0 {
            let n = core::cmp::min(skip, docs.len());
            docs.drain(..n);
        }
        if one {
            docs.truncate(1);
        } else if let Some(l) = req.opts.limit {
            if l >= 0 {
                docs.truncate(l as usize);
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
    let mut sql = format!("SELECT COUNT(*) AS n FROM {}", qi(&conn.dialect, table));
    let w = where_clause(&conn.dialect, &req.query, &mut args)?;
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
    // Same window as file mode: skip-then-limit over the match count.
    // `.max(0)`: `saturating_sub` on i64 only stops at i64::MIN, and a
    // skip past the end must answer 0, not a negative count.
    if let Some(s) = req.opts.skip {
        if s > 0 {
            n = n.saturating_sub(s).max(0);
        }
    }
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
    // Build from the cached column list; a schema-shaped failure busts the
    // entry and retries once. Build retries are always safe (nothing sent);
    // the execute retry is single-statement only so a partially-applied
    // multi-statement batch can never repeat.
    let key = schema_key(conn, table);
    let mut retried = false;
    let build = |cols: &[String]| -> Result<Vec<(String, Vec<Val>)>, String> {
        let mut out: Vec<(String, Vec<Val>)> = Vec::with_capacity(docs.len());
        for d in &docs {
            out.push(insert_stmt(&conn.dialect, table, d, cols)?);
        }
        Ok(out)
    };
    let mut stmts = loop {
        let cols = table_columns(conn, table)?;
        match build(&cols) {
            Ok(s) => break s,
            Err(e) if !retried && schema_smells(&e) => {
                retried = true;
                schema_bust(&key);
            }
            Err(e) => return Err(e),
        }
    };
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
    if let Err(e) = execute(conn, &stmts) {
        if !retried && stmts.len() == 1 && schema_smells(&e) {
            schema_bust(&key);
            let cols = table_columns(conn, table)?;
            stmts = build(&cols)?;
            execute(conn, &stmts)?;
        } else {
            return Err(e);
        }
    }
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
        let key = schema_key(conn, table);
        let mut retried = false;
        let build = |cols: &[String]| -> Result<Vec<(String, Vec<Val>)>, String> {
            let mut out: Vec<(String, Vec<Val>)> = Vec::new();
            for (row_id, next) in &plan.changed {
                let (sql, args) = update_stmt(&conn.dialect, table, row_id, next, cols)?;
                if !sql.is_empty() {
                    out.push((sql, args));
                }
            }
            if let Some(new_doc) = &plan.upsert_doc {
                out.push(insert_stmt(&conn.dialect, table, new_doc, cols)?);
            }
            Ok(out)
        };
        let mut stmts = loop {
            let cols = table_columns(conn, table)?;
            if !cols.iter().any(|c| c == "_id") {
                return Err(format!(
                    "table '{}' needs an _id column for update with --target",
                    table
                ));
            }
            match build(&cols) {
                Ok(s) => break s,
                Err(e) if !retried && schema_smells(&e) => {
                    retried = true;
                    schema_bust(&key);
                }
                Err(e) => return Err(e),
            }
        };
        if !stmts.is_empty() {
            if let Err(e) = execute(conn, &stmts) {
                if !retried && stmts.len() == 1 && schema_smells(&e) {
                    schema_bust(&key);
                    let cols = table_columns(conn, table)?;
                    let fresh = build(&cols)?;
                    execute(conn, &fresh)?;
                } else {
                    return Err(e);
                }
            }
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
            let stmt = format!("DELETE FROM {} WHERE {} = ?", qi(&conn.dialect, table), qi(&conn.dialect, "_id"));
            execute(conn, &[(stmt, vec![id])])?;
        } else {
            let mut args: Vec<Val> = Vec::new();
            let w = where_clause(&conn.dialect, &req.query, &mut args)?;
            let sql = if w.is_empty() {
                format!("DELETE FROM {}", qi(&conn.dialect, table))
            } else {
                format!("DELETE FROM {} WHERE {}", qi(&conn.dialect, table), w)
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
    let data = execute_target(target_name, req)?;
    Ok(cli::emit(&data, &req.opts, pretty, None))
}

/// Execute `req` against the named target and return the result data.
/// [`run`] is the CLI wrapper (it emits to stdout); `serve --target` and the
/// `/query` protocol call this directly to answer HTTP with the same bytes.
pub fn execute_target(target_name: &str, req: &Request) -> Result<Val, String> {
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
    exec_conn(&conn, &table, req)
}

/// The provider dispatch with the connection already loaded — testable
/// against a mock server without touching `./mosql-targets.json`.
fn exec_conn(conn: &Conn, table: &str, req: &Request) -> Result<Val, String> {
    match req.op.as_str() {
        "find" | "find-one" => cmd_find(conn, table, req),
        "count" => cmd_count(conn, table, req),
        "insert" | "insert-one" | "insert-many" => cmd_insert(conn, table, req),
        "update" | "update-one" => cmd_update(conn, table, req, req.op == "update-one"),
        "delete" | "delete-one" => cmd_delete(conn, table, req, req.op == "delete-one"),
        other => Err(format!(
            "command '{}' is not supported with --target yet",
            other
        )),
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::turso::{build_pipeline, parse_pipeline, to_arg};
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
    fn rest_shaped_requests_dispatch_through_exec_conn() {
        let _g = http_test_guard();
        // The exact op-objects `rest` builds (op/file/query/…) must compile
        // through stdio::build_request and dispatch over a provider wire —
        // this is the contract `serve --target` runs on.
        let respond = r#"{"columns":["_id","n"],"rows":[["r1",7]],"rowCount":1}"#;
        let (base, h) = mock_one(
            "/v1/databases/db-1/query",
            &[("headers", "Authorization: Bearer sk_test")],
            respond,
        );
        let mut conn = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base),
            Dialect::postgres(),
        );
        conn.token = String::from("sk_test");

        // find — what the REST list route sends.
        let mut o = Obj::new();
        o.insert(String::from("op"), Val::str("find"));
        o.insert(String::from("file"), Val::str("people"));
        o.insert(String::from("query"), Val::Obj(Obj::new()));
        let req = crate::stdio::build_request(&Val::Obj(o)).unwrap();
        let data = exec_conn(&conn, "people", &req).unwrap();
        let arr = data.as_arr().expect("find answers an array");
        assert_eq!(arr.len(), 1);
        assert_eq!(
            arr[0].as_obj().and_then(|d| d.get("_id")),
            Some(&Val::str("r1"))
        );
        h.join().unwrap();

        // find-one — what the REST get route sends.
        let (base2, h2) = mock_one(
            "/v1/databases/db-1/query",
            &[("headers", "Authorization: Bearer sk_test")],
            respond,
        );
        let mut conn2 = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base2),
            Dialect::postgres(),
        );
        conn2.token = String::from("sk_test");
        let mut o2 = Obj::new();
        o2.insert(String::from("op"), Val::str("find-one"));
        o2.insert(String::from("file"), Val::str("people"));
        let mut q = Obj::new();
        q.insert(String::from("_id"), Val::str("r1"));
        o2.insert(String::from("query"), Val::Obj(q));
        let req2 = crate::stdio::build_request(&Val::Obj(o2)).unwrap();
        let doc = exec_conn(&conn2, "people", &req2).unwrap();
        assert_eq!(doc.as_obj().and_then(|d| d.get("n")), Some(&Val::Num(7.0)));
        h2.join().unwrap();

        // An op the remote path does not know refuses by name.
        let mut o3 = Obj::new();
        o3.insert(String::from("op"), Val::str("aggregate"));
        o3.insert(String::from("file"), Val::str("people"));
        let req3 = crate::stdio::build_request(&Val::Obj(o3)).unwrap();
        let err = exec_conn(&conn, "people", &req3).unwrap_err();
        assert!(err.contains("not supported with --target"), "err={}", err);
    }

    /// The unified window (sort → dedupe → skip → limit) must behave the
    /// same against a wire as it does in the file engine: remote `find-one`
    /// pushes skip into SQL, remote `--distinct` dedupes before the window
    /// (shared `store::dedupe` — the old inline scan was O(n²)), and remote
    /// `count` applies skip-then-limit like every file-mode count path.
    #[test]
    fn window_matches_file_mode_semantics() {
        let _g = http_test_guard();

        // find-one --skip 2 → LIMIT 1 OFFSET 2 in the pushed SQL.
        let respond = r#"{"columns":["_id","n"],"rows":[["r3",3]],"rowCount":1}"#;
        let (base, h) = mock_one(
            "/v1/databases/db-1/query",
            &[
                ("headers", "Authorization: Bearer sk_test"),
                ("body", "LIMIT 1 OFFSET 2"),
            ],
            respond,
        );
        let mut conn = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base),
            Dialect::postgres(),
        );
        conn.token = String::from("sk_test");
        let mut o = Obj::new();
        o.insert(String::from("op"), Val::str("find-one"));
        o.insert(String::from("file"), Val::str("people"));
        o.insert(String::from("query"), Val::Obj(Obj::new()));
        o.insert(String::from("skip"), Val::int(2));
        let req = crate::stdio::build_request(&Val::Obj(o)).unwrap();
        let doc = exec_conn(&conn, "people", &req).unwrap();
        assert_eq!(
            doc.as_obj().and_then(|d| d.get("_id")),
            Some(&Val::str("r3"))
        );
        h.join().unwrap();

        // find --distinct --skip 1 --limit 2: r1 and r3 arrive twice each;
        // dedupe first → [r1, r2, r3], then the window → [r2, r3].
        // Window-first would answer [r1, r2]-after-dedupe of the raw head.
        let respond = r#"{"columns":["_id","g"],"rows":[["r1","a"],["r1","a"],["r2","a"],["r3","b"],["r3","b"]],"rowCount":5}"#;
        let (base2, h2) = mock_one(
            "/v1/databases/db-1/query",
            &[("headers", "Authorization: Bearer sk_test")],
            respond,
        );
        let mut conn2 = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base2),
            Dialect::postgres(),
        );
        conn2.token = String::from("sk_test");
        let mut o2 = Obj::new();
        o2.insert(String::from("op"), Val::str("find"));
        o2.insert(String::from("file"), Val::str("people"));
        o2.insert(String::from("query"), Val::Obj(Obj::new()));
        o2.insert(String::from("distinct"), Val::Bool(true));
        o2.insert(String::from("skip"), Val::int(1));
        o2.insert(String::from("limit"), Val::int(2));
        let req2 = crate::stdio::build_request(&Val::Obj(o2)).unwrap();
        let data = exec_conn(&conn2, "people", &req2).unwrap();
        let ids: Vec<&str> = data
            .as_arr()
            .unwrap()
            .iter()
            .map(|d| {
                d.as_obj()
                    .and_then(|x| x.get("_id"))
                    .and_then(|v| v.as_str())
                    .unwrap()
            })
            .collect();
        assert_eq!(ids, vec!["r2", "r3"], "dedupe must run before skip/limit");
        h2.join().unwrap();

        // count --skip 2 --limit 10 over COUNT(*)=7 → 5 (skip, then cap).
        let respond = r#"{"columns":["n"],"rows":[["7"]],"rowCount":1}"#;
        let (base3, h3) = mock_one(
            "/v1/databases/db-1/query",
            &[
                ("headers", "Authorization: Bearer sk_test"),
                ("body", "COUNT(*)"),
            ],
            respond,
        );
        let mut conn3 = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base3),
            Dialect::postgres(),
        );
        conn3.token = String::from("sk_test");
        let mut o3 = Obj::new();
        o3.insert(String::from("op"), Val::str("count"));
        o3.insert(String::from("file"), Val::str("people"));
        o3.insert(String::from("query"), Val::Obj(Obj::new()));
        o3.insert(String::from("skip"), Val::int(2));
        o3.insert(String::from("limit"), Val::int(10));
        let req3 = crate::stdio::build_request(&Val::Obj(o3)).unwrap();
        let n = exec_conn(&conn3, "people", &req3).unwrap();
        assert_eq!(n.as_i64(), Some(5), "count must apply skip then limit");
        h3.join().unwrap();

        // --skip past the end saturates to 0 instead of underflowing.
        let (base4, h4) = mock_one(
            "/v1/databases/db-1/query",
            &[("headers", "Authorization: Bearer sk_test")],
            respond,
        );
        let mut conn4 = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base4),
            Dialect::postgres(),
        );
        conn4.token = String::from("sk_test");
        let mut o4 = Obj::new();
        o4.insert(String::from("op"), Val::str("count"));
        o4.insert(String::from("file"), Val::str("people"));
        o4.insert(String::from("query"), Val::Obj(Obj::new()));
        o4.insert(String::from("skip"), Val::int(10));
        let req4 = crate::stdio::build_request(&Val::Obj(o4)).unwrap();
        let n4 = exec_conn(&conn4, "people", &req4).unwrap();
        assert_eq!(n4.as_i64(), Some(0), "skip past the end saturates to 0");
        h4.join().unwrap();
    }

    #[test]
    fn builds_where_pushdown() {
        let mut args = Vec::new();
        let q = json::parse(r#"{"age":{"$gt":20},"name":"ada"}"#).unwrap();
        let w = where_clause(&Dialect::postgres(), &q, &mut args).unwrap();
        assert_eq!(w, r#"("age" > ?) AND "name" = ?"#);
        assert_eq!(args.len(), 2);

        let mut args = Vec::new();
        let q = json::parse(r#"{"$or":[{"a":1},{"b":{"$in":[1,2]}}]}"#).unwrap();
        let w = where_clause(&Dialect::postgres(), &q, &mut args).unwrap();
        assert_eq!(w, r#"("a" = ? OR ("b" IN (?, ?)))"#);
        assert_eq!(args.len(), 3);

        let mut args = Vec::new();
        assert_eq!(where_clause(&Dialect::postgres(), &json::parse("{}").unwrap(), &mut args).unwrap(), "");
        assert!(args.is_empty());

        // Unsupported operators are refused, not silently fetched.
        let mut args = Vec::new();
        let q = json::parse(r#"{"name":{"$regex":"^a"}}"#).unwrap();
        let err = where_clause(&Dialect::postgres(), &q, &mut args).unwrap_err();
        assert!(err.contains("$regex"), "err={}", err);

        // $in: [] matches nothing; $nin: [] matches everything.
        let mut args = Vec::new();
        let q = json::parse(r#"{"a":{"$in":[]}}"#).unwrap();
        assert_eq!(where_clause(&Dialect::postgres(), &q, &mut args).unwrap(), "(0)");
        let mut args = Vec::new();
        let q = json::parse(r#"{"a":{"$nin":[]}}"#).unwrap();
        assert_eq!(where_clause(&Dialect::postgres(), &q, &mut args).unwrap(), "(1)");

        // null equality uses IS NULL (SQL `= NULL` never matches).
        let mut args = Vec::new();
        let q = json::parse(r#"{"a":null}"#).unwrap();
        assert_eq!(where_clause(&Dialect::postgres(), &q, &mut args).unwrap(), r#""a" IS NULL"#);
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
        assert_eq!(order_clause(&Dialect::postgres(), None).unwrap(), "");
        let s = json::parse(r#"{"age":-1,"name":1}"#).unwrap();
        assert_eq!(order_clause(&Dialect::postgres(), Some(&s)).unwrap(), r#" ORDER BY "age" DESC, "name" ASC"#);
        assert!(order_clause(&Dialect::postgres(), Some(&Val::str("age"))).is_err());
    }

    #[test]
    fn builds_insert_and_update_statements() {
        let cols = vec![String::from("_id"), String::from("name"), String::from("age")];
        let doc = json::parse(r#"{"_id":"abc","name":"ada","age":36}"#).unwrap();
        let (sql, args) = insert_stmt(&Dialect::postgres(), "users", &doc, &cols).unwrap();
        assert_eq!(sql, r#"INSERT INTO "users" ("_id", "name", "age") VALUES (?, ?, ?)"#);
        assert_eq!(args.len(), 3);

        // Unknown key → clear error, never a silent drop.
        let doc = json::parse(r#"{"_id":"x","nope":1}"#).unwrap();
        let err = insert_stmt(&Dialect::postgres(), "users", &doc, &cols).unwrap_err();
        assert!(err.contains("nope"), "err={}", err);

        // Write-back sets every column; a missing key becomes NULL.
        let next = json::parse(r#"{"_id":"abc","name":"ada"}"#).unwrap();
        let (sql, args) = update_stmt(&Dialect::postgres(), "users", &Val::str("abc"), &next, &cols).unwrap();
        assert_eq!(sql, r#"UPDATE "users" SET "name" = ?, "age" = ? WHERE "_id" = ?"#);
        assert_eq!(args.len(), 3);
        // args: name, age(NULL), id
        assert_eq!(args[1], Val::Null);
        assert_eq!(args[2], Val::str("abc"));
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
            vec![Val::Num(1.0)],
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
        let _g = http_test_guard();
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

    #[test]
    fn dialects_quote_and_limit_differently() {
        let pg = Dialect::postgres();
        let my = Dialect::mysql();
        let sq = Dialect::sqlite();
        assert_eq!(qi(&pg, "a\"b"), r#""a""b""#);
        assert_eq!(qi(&my, "a`b"), "`a``b`");
        assert_eq!(qi(&sq, "t"), r#""t""#);
        assert_eq!(pg.limit_all(), "ALL");
        assert_eq!(my.limit_all(), "18446744073709551615");
        assert_eq!(sq.limit_all(), "-1");
        assert_eq!(pg.insert_default("t"), r#"INSERT INTO "t" DEFAULT VALUES"#);
        assert_eq!(
            my.insert_default("t"),
            "INSERT INTO `t` () VALUES ()"
        );
        assert_eq!(pg.bool_lit(true), "TRUE");
        assert_eq!(my.bool_lit(true), "1");
    }

    #[test]
    fn inlines_literals_for_sql_string_wires() {
        let pg = Dialect::postgres();
        assert_eq!(sql_literal(&pg, &Val::Null), "NULL");
        assert_eq!(sql_literal(&pg, &Val::Bool(false)), "FALSE");
        assert_eq!(sql_literal(&pg, &Val::Num(42.0)), "42");
        assert_eq!(sql_literal(&pg, &Val::Num(1.5)), "1.5");
        assert_eq!(sql_literal(&pg, &Val::str("o'hara")), "'o''hara'");
        assert_eq!(
            sql_literal(&pg, &json::parse(r#"{"a":1}"#).unwrap()),
            "'{\"a\":1}'"
        );

        // Substitution walks past quoted regions and enforces the count.
        let out = inline_stmt(
            &pg,
            r#"UPDATE "t" SET "a" = ?, "b" = ? WHERE "c?" = ?"#,
            &[Val::Num(1.0), Val::str("x"), Val::Null],
        )
        .unwrap();
        assert_eq!(out, r#"UPDATE "t" SET "a" = 1, "b" = 'x' WHERE "c?" = NULL"#);
        let err = inline_stmt(&pg, "SELECT ?", &[]).unwrap_err();
        assert!(err.contains("1 placeholders but 0"), "err={}", err);
        let err = inline_stmt(&pg, "SELECT 1", &[Val::Num(1.0)]).unwrap_err();
        assert!(err.contains("0 placeholders but 1"), "err={}", err);
    }

    #[test]
    fn base64_roundtrips() {
        assert_eq!(b64_encode(""), "");
        assert_eq!(b64_encode("f"), "Zg==");
        assert_eq!(b64_encode("fo"), "Zm8=");
        assert_eq!(b64_encode("foo"), "Zm9v");
        assert_eq!(b64_encode("user:pa ss"), "dXNlcjpwYSBzcw==");
        assert_eq!(b64_decode("Zm9v").unwrap(), b"foo");
        assert_eq!(b64_decode("Zg==").unwrap(), b"f");
        assert!(b64_decode("!!").is_err());
    }

    #[test]
    fn splits_userinfo_out_of_urls() {
        let (u, user, pass) = split_userinfo("https://alice:s3cret@db.example.com:8080/path");
        assert_eq!(u, "https://db.example.com:8080/path");
        assert_eq!(user, "alice");
        assert_eq!(pass, "s3cret");
        let (u, user, pass) = split_userinfo("https://db.example.com/x");
        assert_eq!(u, "https://db.example.com/x");
        assert!(user.is_empty() && pass.is_empty());
    }

    #[test]
    fn loads_every_target_type() {
        let text = r#"{
            "t": {"type":"turso","url":"https://db-org.turso.io","token":"tok"},
            "n": {"type":"neon","url":"https://ep-x.y.aws.neon.tech/sql","token":"postgresql://u@h/db"},
            "x": {"type":"neon","url":"https://ws.region.xata.sh/db/main:/sql","token":"xk_1"},
            "d": {"type":"d1","url":"https://api.cloudflare.com/client/v4/accounts/a/d1/database/b","token":"cf"},
            "p": {"type":"planetscale","url":"https://user:pw@aws.connect.psdb.cloud"},
            "l": {"type":"layerbase","url":"https://cloud.layerbase.dev/v1/databases/uuid/","token":"sk_1","dialect":"mysql"}
        }"#;
        let c = conn_from_json("t", text).unwrap();
        assert_eq!(c.provider, Provider::Turso);
        assert_eq!(c.dialect, Dialect::sqlite());
        let c = conn_from_json("n", text).unwrap();
        assert_eq!(c.provider, Provider::Neon);
        assert_eq!(c.dialect, Dialect::postgres());
        assert_eq!(c.token, "postgresql://u@h/db");
        let c = conn_from_json("x", text).unwrap();
        assert_eq!(c.provider, Provider::Neon);
        let c = conn_from_json("d", text).unwrap();
        assert_eq!(c.provider, Provider::D1);
        let c = conn_from_json("p", text).unwrap();
        assert_eq!(c.provider, Provider::PlanetScale);
        assert_eq!(c.user, "user");
        assert_eq!(c.password, "pw");
        assert_eq!(c.base, "https://aws.connect.psdb.cloud");
        let c = conn_from_json("l", text).unwrap();
        assert_eq!(c.provider, Provider::Layerbase);
        assert_eq!(c.dialect, Dialect::mysql());
        assert_eq!(c.base, "https://cloud.layerbase.dev/v1/databases/uuid");

        // Unknown types name the full supported set.
        let err = conn_from_json("t", r#"{"t":{"type":"mongodb","url":"https://x","token":"y"}}"#)
            .unwrap_err();
        assert!(err.contains("mongodb"), "err={}", err);
        assert!(err.contains("planetscale"), "err={}", err);

        // planetscale needs credentials; layerbase dialects are validated.
        let err = conn_from_json(
            "p",
            r#"{"p":{"type":"planetscale","url":"https://aws.connect.psdb.cloud"}}"#,
        )
        .unwrap_err();
        assert!(err.contains("user and password"), "err={}", err);
        let err = conn_from_json(
            "l",
            r#"{"l":{"type":"layerbase","url":"https://x/v1/databases/i","token":"sk","dialect":"oracle"}}"#,
        )
        .unwrap_err();
        assert!(err.contains("oracle"), "err={}", err);
    }

    // --- battle-testing the HTTP layer ------------------------------------
    // The client keeps one process-wide curl handle (connection reuse) and
    // the schema cache lives in a process-wide slot, so every test that
    // touches HTTP serializes on this lock. CI runs with --test-threads=1
    // anyway; the lock keeps local parallel runs honest too.
    static HTTP_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    fn http_test_guard() -> std::sync::MutexGuard<'static, ()> {
        HTTP_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Accept loop: one thread per connection, `accepted` counts TCP
    /// handshakes (keep-alive evidence). The listener is bound by the caller
    /// so the client never races the bind.
    fn serve_conns<F>(
        listener: std::net::TcpListener,
        accepted: std::sync::Arc<std::sync::atomic::AtomicUsize>,
        handler: F,
    ) where
        F: Fn(std::net::TcpStream) + Send + Sync + 'static,
    {
        let handler = std::sync::Arc::new(handler);
        for s in listener.incoming() {
            let Ok(sock) = s else { continue };
            accepted.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            let h = std::sync::Arc::clone(&handler);
            std::thread::spawn(move || h(sock));
        }
    }

    /// Read one HTTP request (head + Content-Length body). An empty head
    /// means the peer closed without sending anything.
    fn read_req(stream: &mut std::net::TcpStream) -> (String, Vec<u8>) {
        let mut buf: Vec<u8> = Vec::new();
        let mut tmp = [0u8; 4096];
        let head_end = loop {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                return (String::new(), Vec::new());
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(p) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break p;
            }
        };
        let head = String::from_utf8_lossy(&buf[..head_end]).into_owned();
        let cl = head
            .lines()
            .find(|l| l.to_ascii_lowercase().starts_with("content-length:"))
            .and_then(|l| l.split(':').nth(1))
            .and_then(|v| v.trim().parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = buf[head_end + 4..].to_vec();
        while body.len() < cl {
            let n = stream.read(&mut tmp).unwrap_or(0);
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        (head, body)
    }

    /// What any mutation statement answers under the layerbase wire.
    const EMPTY_STEP: &str = r#"{"columns":[],"rows":[],"rowCount":1}"#;

    fn write_resp(stream: &mut std::net::TcpStream, body: &str) {
        let resp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{}",
            body.len(),
            body
        );
        let _ = stream.write_all(resp.as_bytes());
    }

    /// T1 — three requests must share one TCP connection: without handle
    /// reuse every request re-handshakes and the accept count goes to 3.
    #[test]
    fn t_http_connection_reuse() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let _g = http_test_guard();
        let accepted = Arc::new(AtomicUsize::new(0));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let a2 = Arc::clone(&accepted);
        std::thread::spawn(move || {
            serve_conns(listener, a2, |mut s: std::net::TcpStream| {
                loop {
                    let (h, _) = read_req(&mut s);
                    if h.is_empty() {
                        break;
                    }
                    write_resp(&mut s, "ok");
                }
            });
        });
        for path in ["/a", "/b", "/c"] {
            let (code, _) = http_post(&format!("{}{}", base, path), "", "", true)
                .unwrap_or_else(|e| panic!("{}: {}", path, e));
            assert_eq!(code, 200, "{}", path);
        }
        let n = accepted.load(Ordering::SeqCst);
        assert_eq!(
            n, 1,
            "keep-alive: three requests must share one connection, saw {} accepts",
            n
        );
    }

    /// T2 — a connection that dies before the response must be retried on a
    /// fresh one (reads are safe to repeat; mutations never retry).
    #[test]
    fn t_http_read_retry_after_dead_connection() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Arc;
        let _g = http_test_guard();
        let accepted = Arc::new(AtomicUsize::new(0));
        let first = Arc::new(AtomicBool::new(true));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (a2, f2) = (Arc::clone(&accepted), Arc::clone(&first));
        std::thread::spawn(move || {
            serve_conns(listener, a2, move |mut s: std::net::TcpStream| {
                let (h, _) = read_req(&mut s);
                if h.is_empty() {
                    return;
                }
                if f2.swap(false, Ordering::SeqCst) {
                    // Read-side failure: consume the request, then die
                    // without writing a single response byte.
                    drop(s);
                } else {
                    write_resp(&mut s, "pong");
                }
            });
        });
        let (code, text) = http_post(&format!("{}/x", base), "", "", true)
            .expect("a dropped connection must be retried, not surfaced");
        assert_eq!(code, 200);
        assert_eq!(text, "pong");
        let n = accepted.load(Ordering::SeqCst);
        assert!(n >= 2, "the retry reconnected ({} accepts)", n);
    }

    /// T3 — the client is single-flight: while one request owns the shared
    /// handle, a concurrent one is refused immediately with a busy error
    /// instead of queueing or crashing.
    #[test]
    fn t_http_client_busy_flag() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::{Duration, Instant};
        let _g = http_test_guard();
        let accepted = Arc::new(AtomicUsize::new(0));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let a2 = Arc::clone(&accepted);
        std::thread::spawn(move || {
            serve_conns(listener, a2, |mut s: std::net::TcpStream| {
                let (h, _) = read_req(&mut s);
                if h.is_empty() {
                    return;
                }
                // Hold the shared handle for six seconds.
                std::thread::sleep(Duration::from_secs(6));
                write_resp(&mut s, "ok");
            });
        });
        let b = base.clone();
        let held = std::thread::spawn(move || http_post(&format!("{}/hold", b), "", "", true));
        std::thread::sleep(Duration::from_millis(400));
        let t1 = Instant::now();
        let second = http_post(&format!("{}/second", base), "", "", true);
        let second_dt = t1.elapsed();
        let held = held.join().unwrap();
        assert_eq!(
            held.as_ref().map(|(c, _)| *c),
            Ok(200),
            "the held request still completes: {:?}",
            held
        );
        let err = second.expect_err("second request must be refused while the client is busy");
        assert!(err.contains("concurrent request"), "busy error: {err}");
        assert!(
            second_dt < Duration::from_secs(2),
            "busy refusal is immediate, took {:?}",
            second_dt
        );
    }

    /// T4 — schema cache: one discovery per table, a stale cached column
    /// list busts + refetches once (the {c} insert succeeds only through
    /// that retry), and the third insert is served entirely from cache.
    #[test]
    fn t_schema_cache_skips_queries_and_busts_on_stale() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let _g = http_test_guard();
        let accepted = Arc::new(AtomicUsize::new(0));
        let cols_seen = Arc::new(AtomicUsize::new(0));
        let inserts = Arc::new(AtomicUsize::new(0));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (c2, q2, i2) = (
            Arc::clone(&accepted),
            Arc::clone(&cols_seen),
            Arc::clone(&inserts),
        );
        std::thread::spawn(move || {
            serve_conns(listener, c2, move |mut s: std::net::TcpStream| {
                loop {
                    let (h, body) = read_req(&mut s);
                    if h.is_empty() {
                        break;
                    }
                    let path = String::from(h.split_whitespace().nth(1).unwrap_or(""));
                    let resp = if path.contains("/query") {
                        let sql = String::from_utf8_lossy(&body).to_ascii_lowercase();
                        if sql.contains("information_schema") {
                            // Discovery #1 serves (_id,a,b); the stale-bust
                            // refetch serves (_id,a,b,c) — the table "gained"
                            // a column between the two reads.
                            let n = q2.fetch_add(1, Ordering::SeqCst);
                            let cols: Vec<&str> = if n >= 1 {
                                vec!["_id", "a", "b", "c"]
                            } else {
                                vec!["_id", "a", "b"]
                            };
                            let rows = cols
                                .iter()
                                .map(|c| format!("[\"{}\"]", c))
                                .collect::<Vec<_>>()
                                .join(",");
                            format!(
                                "{{\"columns\":[\"column_name\"],\"rows\":[{}],\"rowCount\":{}}}",
                                rows,
                                cols.len()
                            )
                        } else {
                            i2.fetch_add(1, Ordering::SeqCst);
                            String::from(EMPTY_STEP)
                        }
                    } else {
                        String::from(EMPTY_STEP)
                    };
                    write_resp(&mut s, &resp);
                }
            });
        });
        let mut conn = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base),
            Dialect::postgres(),
        );
        conn.token = String::from("sk_test");
        let doc = |pairs: &[(&str, i64)]| {
            let mut d = Obj::new();
            for (k, v) in pairs {
                d.insert(String::from(*k), Val::int(*v));
            }
            Val::Obj(d)
        };
        let insert_req = |doc: Val| {
            let mut o = Obj::new();
            o.insert(String::from("op"), Val::str("insert"));
            o.insert(String::from("file"), Val::str("t"));
            o.insert(String::from("doc"), doc);
            crate::stdio::build_request(&Val::Obj(o)).unwrap()
        };
        // 1) discovery + write.
        let v1 = exec_conn(&conn, "t", &insert_req(doc(&[("a", 1)]))).unwrap();
        assert_eq!(
            v1.as_obj().and_then(|o| o.get("insertedCount")).and_then(|v| v.as_i64()),
            Some(1)
        );
        // 2) the cached list is stale (no c): the build fails locally, the
        //    cache busts, the refetch returns (a,b,c), the retry succeeds.
        let v2 = exec_conn(&conn, "t", &insert_req(doc(&[("a", 1), ("b", 2), ("c", 3)]))).unwrap();
        assert_eq!(
            v2.as_obj().and_then(|o| o.get("insertedCount")).and_then(|v| v.as_i64()),
            Some(1)
        );
        // 3) served entirely from cache — no discovery.
        let v3 = exec_conn(&conn, "t", &insert_req(doc(&[("a", 1)]))).unwrap();
        assert_eq!(
            v3.as_obj().and_then(|o| o.get("insertedCount")).and_then(|v| v.as_i64()),
            Some(1)
        );
        assert_eq!(
            inserts.load(Ordering::SeqCst),
            3,
            "all three inserts reached the server"
        );
        assert_eq!(
            cols_seen.load(Ordering::SeqCst),
            2,
            "one discovery + one bust refetch; insert3 came from cache"
        );
    }

    /// T5 — update runs end-to-end over the wire: fetch → discover →
    /// execute, with exactly one column discovery (the schema cache).
    #[test]
    fn t_update_executes_over_http() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        use std::sync::Arc;
        let _g = http_test_guard();
        let accepted = Arc::new(AtomicUsize::new(0));
        let cols_seen = Arc::new(AtomicUsize::new(0));
        let updates = Arc::new(AtomicUsize::new(0));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (c2, q2, u2) = (
            Arc::clone(&accepted),
            Arc::clone(&cols_seen),
            Arc::clone(&updates),
        );
        std::thread::spawn(move || {
            serve_conns(listener, c2, move |mut s: std::net::TcpStream| {
                loop {
                    let (h, body) = read_req(&mut s);
                    if h.is_empty() {
                        break;
                    }
                    let sql = String::from_utf8_lossy(&body).to_ascii_lowercase();
                    let resp = if sql.contains("information_schema") {
                        q2.fetch_add(1, Ordering::SeqCst);
                        String::from(
                            r#"{"columns":["column_name"],"rows":[["_id"],["a"],["b"]],"rowCount":3}"#,
                        )
                    } else if sql.contains("select") {
                        String::from(r#"{"columns":["_id","a","b"],"rows":[["r1",1,2]],"rowCount":1}"#)
                    } else {
                        u2.fetch_add(1, Ordering::SeqCst);
                        String::from(EMPTY_STEP)
                    };
                    write_resp(&mut s, &resp);
                }
            });
        });
        let mut conn = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base),
            Dialect::postgres(),
        );
        conn.token = String::from("sk_test");
        let mut o = Obj::new();
        o.insert(String::from("op"), Val::str("update"));
        o.insert(String::from("file"), Val::str("t"));
        o.insert(String::from("query"), Val::Obj(Obj::new()));
        let mut set = Obj::new();
        set.insert(String::from("a"), Val::int(5));
        let mut upd = Obj::new();
        upd.insert(String::from("$set"), Val::Obj(set));
        o.insert(String::from("update"), Val::Obj(upd));
        let req = crate::stdio::build_request(&Val::Obj(o)).unwrap();
        let v = exec_conn(&conn, "t", &req).unwrap();
        assert_eq!(
            v.as_obj().and_then(|o| o.get("modifiedCount")).and_then(|x| x.as_i64()),
            Some(1),
            "plan reports one modified document"
        );
        assert_eq!(
            cols_seen.load(Ordering::SeqCst),
            1,
            "one discovery for the update"
        );
        assert!(
            updates.load(Ordering::SeqCst) >= 1,
            "the UPDATE reached the server"
        );
    }

    /// Perf probe CI runs explicitly (`--ignored`): the four shapes the RTT
    /// analysis counts, timed over a local mock. Absolute numbers are
    /// loopback noise — the ratios are the signal (reconnect vs keep-alive,
    /// cold vs warm insert). No timing assertions; the structural ones below
    /// prove each phase actually took the path it claims.
    #[test]
    #[ignore]
    fn t_remote_rtt_bench() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use std::sync::Arc;
        use std::time::Instant;
        let _g = http_test_guard();
        let accepted = Arc::new(AtomicUsize::new(0));
        let cols_seen = Arc::new(AtomicUsize::new(0));
        let close_after = Arc::new(AtomicBool::new(false));
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let (c2, q2, k2) = (
            Arc::clone(&accepted),
            Arc::clone(&cols_seen),
            Arc::clone(&close_after),
        );
        std::thread::spawn(move || {
            serve_conns(listener, c2, move |mut s: std::net::TcpStream| {
                loop {
                    let (h, body) = read_req(&mut s);
                    if h.is_empty() {
                        break;
                    }
                    let sql = String::from_utf8_lossy(&body).to_ascii_lowercase();
                    let resp = if sql.contains("information_schema") {
                        q2.fetch_add(1, Ordering::SeqCst);
                        String::from(
                            r#"{"columns":["column_name"],"rows":[["_id"],["a"],["b"]],"rowCount":3}"#,
                        )
                    } else if sql.contains("select") {
                        String::from(
                            r#"{"columns":["_id","a","b"],"rows":[["r1",1,2]],"rowCount":1}"#,
                        )
                    } else {
                        String::from(EMPTY_STEP)
                    };
                    let close = k2.load(Ordering::SeqCst);
                    let head = if close {
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: "
                    } else {
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: "
                    };
                    let msg = format!("{}{}\r\n\r\n{}", head, resp.len(), resp);
                    let _ = s.write_all(msg.as_bytes());
                    if close {
                        break; // drop the socket: the next request must reconnect
                    }
                }
            });
        });
        let mut conn = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/bench", base),
            Dialect::postgres(),
        );
        conn.token = String::from("sk_test");
        let key = schema_key(&conn, "t");
        let doc = |n: i64| {
            let mut d = Obj::new();
            d.insert(String::from("a"), Val::int(n));
            Val::Obj(d)
        };
        let insert_req = |d: Val| {
            let mut o = Obj::new();
            o.insert(String::from("op"), Val::str("insert"));
            o.insert(String::from("file"), Val::str("t"));
            o.insert(String::from("doc"), d);
            crate::stdio::build_request(&Val::Obj(o)).unwrap()
        };
        let find_req = || {
            let mut o = Obj::new();
            o.insert(String::from("op"), Val::str("find"));
            o.insert(String::from("file"), Val::str("t"));
            o.insert(String::from("query"), Val::Obj(Obj::new()));
            crate::stdio::build_request(&Val::Obj(o)).unwrap()
        };
        const N: usize = 20;
        let per = |d: std::time::Duration| d.as_secs_f64() * 1000.0 / N as f64;

        // Warm-up: establish the pooled connection, prime the schema cache.
        exec_conn(&conn, "t", &find_req()).unwrap();
        exec_conn(&conn, "t", &insert_req(doc(0))).unwrap();

        let t = Instant::now();
        for _ in 1..=N {
            exec_conn(&conn, "t", &find_req()).unwrap();
        }
        let find_keep = per(t.elapsed());

        // Every response now says `Connection: close` → one handshake per op.
        close_after.store(true, Ordering::SeqCst);
        exec_conn(&conn, "t", &find_req()).unwrap(); // drains the pooled conn
        let accepts_before = accepted.load(Ordering::SeqCst);
        let t = Instant::now();
        for _ in 1..=N {
            exec_conn(&conn, "t", &find_req()).unwrap();
        }
        let find_re = per(t.elapsed());
        let reconnect_accepts = accepted.load(Ordering::SeqCst) - accepts_before;
        close_after.store(false, Ordering::SeqCst);

        // Warm inserts: schema cache hit → one statement, one round trip.
        let t = Instant::now();
        for i in 1..=N {
            exec_conn(&conn, "t", &insert_req(doc(i as i64))).unwrap();
        }
        let insert_warm = per(t.elapsed());

        // Cold inserts: bust the cache first → discovery + write, two RTTs.
        let cols_before = cols_seen.load(Ordering::SeqCst);
        let t = Instant::now();
        for i in 1..=N {
            schema_bust(&key);
            exec_conn(&conn, "t", &insert_req(doc(i as i64))).unwrap();
        }
        let insert_cold = per(t.elapsed());
        let cold_disc = cols_seen.load(Ordering::SeqCst) - cols_before;

        std::println!(
            "REMOTE BENCH find_keep_alive_avg={:.3}ms find_reconnect_avg={:.3}ms insert_warm_avg={:.3}ms insert_cold_avg={:.3}ms n={}",
            find_keep, find_re, insert_warm, insert_cold, N
        );
        // Structural proof the phases took their paths (no timing asserts —
        // CI machines lie about milliseconds, not about request counts).
        assert_eq!(reconnect_accepts, N, "each closed response forces one fresh accept");
        assert_eq!(cold_disc, N, "each busted insert re-discovers columns");
    }
}
