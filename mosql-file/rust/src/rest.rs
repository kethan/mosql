//! `GET|POST|PUT|PATCH|DELETE /api/v1/{collection}[/{id}]` — a Feathers /
//! uflite-compatible REST face over the same stdio engine as `POST /query`.
//!
//! Route table (a client written against uflite services drops straight in):
//!
//! * `GET    /api/v1/health` — liveness, same body as `/health`.
//! * `GET    /api/v1/{c}` — `find` with Feathers flat query params
//!   (`field=v`, `field[$op]=v`, `$limit`, `$skip`, `$sort[f]=±1`,
//!   `$select[]=f`, `$or[0][f][$op]=v`) → `200` with a plain array, or the
//!   `{total,limit,skip,data}` page object when serve runs with `--paginate`
//!   (Feathers `paginate.default` / `paginate.max`).
//! * `POST   /api/v1/{c}` — `insert`; body is one object or an array → `201`
//!   with the created document(s), `_id` assigned by the engine.
//! * `GET    /api/v1/{c}/{id}` — `find-one {_id:id}` → `200` row | `404`.
//! * `PUT    /api/v1/{c}/{id}` — full replace as **one** `update-one`:
//!   `$set` = body, `$unset` = every other field except `_id` (path identity
//!   wins; `_id` never changes). Single atomic rewrite — never delete+insert.
//!   `404` when the row is missing (create with `POST`).
//! * `PATCH  /api/v1/{c}/{id}` — `update-one` with `$set` = body → `200` row.
//! * `DELETE /api/v1/{c}/{id}` — `delete-one {_id}` → `200` with the removed
//!   row (Feathers returns what it deleted).
//!
//! Errors use the Feathers envelope `{"name","message","code"}` with a real
//! HTTP status. Collection names are single path segments resolved like
//! `--db` does (known extension as-is, otherwise probe `RESOLVE_ORDER` plus
//! `.jsonl`, defaulting to `.ndjson` for a brand-new collection).
//!
//! Query values are coerced (`"18"` → number, `"true"` → bool, leading-zero
//! ids like `"007"` stay strings) because REST carries everything as text
//! while file cells are typed; exact string matching stays one `POST /query`
//! away. `$regex` / `$type` / `$options` values are never coerced.

use alloc::string::String;
use alloc::vec::Vec;

use crate::codec::Format;
use crate::json::{self, Obj, Val};
use crate::stdio;
use crate::store::{self, RESOLVE_ORDER};
use crate::sys;

/// One REST reply: full status phrase, JSON body, optional `Allow` header.
pub struct Response {
    pub status: &'static str,
    pub body: String,
    pub allow: Option<&'static str>,
}

/// Feathers pagination settings (`serve --paginate` / `--paginate-max`).
/// `Some` switches `GET /{c}` from a plain array to the page object
/// `{total,limit,skip,data}`; `None` (the default) keeps the uflite shape.
#[derive(Clone, Copy)]
pub struct Pagination {
    /// `paginate.default` — page size when `$limit` is absent.
    pub default: i64,
    /// `paginate.max` — caps the effective `$limit` even when higher.
    pub max: Option<i64>,
}

const HEALTH: &str = "{\"ok\":true,\"service\":\"mosql-file\"}";

/// Handle one REST request. `verb` is GET/POST/PUT/PATCH/DELETE (HEAD arrives
/// as GET), `path` the raw target path, `raw_query` the query string without
/// `?`, `body` the already-read request body. Pagination is off (plain array).
pub fn handle(verb: &str, path: &str, raw_query: &str, body: &[u8]) -> Response {
    handle_with_pagination(verb, path, raw_query, body, None)
}

/// [`handle`] with the server's Feathers pagination config threaded through
/// to `find`.
pub fn handle_with_pagination(
    verb: &str,
    path: &str,
    raw_query: &str,
    body: &[u8],
    paginate: Option<Pagination>,
) -> Response {
    handle_with_target(verb, path, raw_query, body, paginate, None)
}

/// [`handle_with_pagination`] with a remote serverless-DB target threaded to
/// every route. The op-objects the handlers build are the same grammar the
/// CLI sends, so they execute through `remote::execute_target` instead of the local
/// store; `target: None` selects the local-file backend (the default).
pub fn handle_with_target(
    verb: &str,
    path: &str,
    raw_query: &str,
    body: &[u8],
    paginate: Option<Pagination>,
    target: Option<&str>,
) -> Response {
    // Fragments are never sent by clients; strip defensively.
    let path = match path.find('#') {
        Some(i) => &path[..i],
        None => path,
    };
    let after = match path.strip_prefix("/api/v1") {
        Some(r) => r,
        None => return fail404(),
    };
    if after == "/health" || after == "/health/" {
        return match verb {
            "GET" => out("200 OK", String::from(HEALTH), None),
            _ => method_not_allowed("GET, HEAD"),
        };
    }
    let segs: Vec<&str> = after.trim_start_matches('/').split('/').collect();
    if segs.len() > 2 || segs[0].is_empty() {
        return fail404();
    }
    let collection = match percent_decode(segs[0], false) {
        Ok(c) => c,
        Err(e) => return bad(&e),
    };
    if let Err(e) = check_collection(&collection) {
        return bad(&e);
    }
    if segs.len() == 1 {
        return match verb {
            "GET" => list(target, &collection, raw_query, paginate),
            "POST" => create(target, &collection, body),
            _ => method_not_allowed("GET, HEAD, POST"),
        };
    }
    let id = match percent_decode(segs[1], false) {
        Ok(i) => i,
        Err(e) => return bad(&e),
    };
    if id.is_empty() {
        return bad("id must not be empty");
    }
    match verb {
        "GET" => get(target, &collection, &id, raw_query),
        "PUT" => replace(target, &collection, &id, raw_query, body),
        "PATCH" => patch(target, &collection, &id, raw_query, body),
        "DELETE" => remove(target, &collection, &id, raw_query),
        _ => method_not_allowed("GET, HEAD, PUT, PATCH, DELETE"),
    }
}

// ---------------------------------------------------------------- route ops

fn list(target: Option<&str>, collection: &str, raw_query: &str, paginate: Option<Pagination>) -> Response {
    let qs = match parse_qs(raw_query) {
        Ok(q) => q,
        Err(e) => return bad(&e),
    };
    let file = source(target, collection);
    if let Some(pag) = paginate {
        return list_page(target, &file, qs, pag);
    }
    let mut o = Obj::new();
    o.insert(String::from("op"), Val::Str(String::from("find")));
    o.insert(String::from("query"), Val::Obj(qs.query));
    if let Some(v) = qs.limit {
        o.insert(String::from("limit"), Val::int(v));
    }
    if let Some(v) = qs.skip {
        o.insert(String::from("skip"), Val::int(v));
    }
    if let Some(v) = qs.sort {
        o.insert(String::from("sort"), v);
    }
    if let Some(v) = qs.select {
        o.insert(String::from("select"), v);
    }
    match run(target, &file, o) {
        Ok(v) => out("200 OK", json::serialize(&v), None),
        Err(e) => engine_err(e),
    }
}

/// Feathers paginated find: `count` for the window-free total, `find` for the
/// page — the same COUNT + SELECT pair every Feathers adapter issues. The
/// response keys follow the documented order (`total,limit,skip,data`), so
/// the bytes match what a feathers-memory client expects.
fn list_page(target: Option<&str>, file: &str, qs: Qs, pag: Pagination) -> Response {
    let mut limit = qs.limit.unwrap_or(pag.default);
    let skip = qs.skip.unwrap_or(0);
    if limit < 0 || skip < 0 {
        return bad("$limit and $skip must not be negative");
    }
    if let Some(m) = pag.max {
        if limit > m {
            limit = m;
        }
    }

    // total = matches before the window: no limit/skip/sort (a sort would
    // force a full load, and neither changes how many rows match).
    let mut c = Obj::new();
    c.insert(String::from("op"), Val::Str(String::from("count")));
    c.insert(String::from("query"), Val::Obj(qs.query.clone()));
    let total = match run(target, file, c) {
        Ok(v) => v.as_i64().unwrap_or(0),
        Err(e) => return engine_err(e),
    };

    // data = the page itself.
    let mut o = Obj::new();
    o.insert(String::from("op"), Val::Str(String::from("find")));
    o.insert(String::from("query"), Val::Obj(qs.query));
    o.insert(String::from("limit"), Val::int(limit));
    o.insert(String::from("skip"), Val::int(skip));
    if let Some(v) = qs.sort {
        o.insert(String::from("sort"), v);
    }
    if let Some(v) = qs.select {
        o.insert(String::from("select"), v);
    }
    let data = match run(target, file, o) {
        Ok(v) => v,
        Err(e) => return engine_err(e),
    };

    let mut body = String::from("{\"total\":");
    body.push_str(&json::serialize(&Val::int(total)));
    body.push_str(",\"limit\":");
    body.push_str(&json::serialize(&Val::int(limit)));
    body.push_str(",\"skip\":");
    body.push_str(&json::serialize(&Val::int(skip)));
    body.push_str(",\"data\":");
    body.push_str(&json::serialize(&data));
    body.push('}');
    out("200 OK", body, None)
}

fn create(target: Option<&str>, collection: &str, body: &[u8]) -> Response {
    let v = match parse_body(body) {
        Ok(v) => v,
        Err(e) => return bad(&e),
    };
    let single = match &v {
        Val::Obj(_) => true,
        Val::Arr(a) => {
            if a.is_empty() {
                return bad("body array must not be empty");
            }
            false
        }
        _ => return bad("body must be a JSON object or array"),
    };
    let file = source(target, collection);
    let mut o = Obj::new();
    o.insert(String::from("op"), Val::Str(String::from("insert")));
    o.insert(String::from("returning"), Val::Str(String::from("*")));
    if single {
        o.insert(String::from("doc"), v);
    } else {
        o.insert(String::from("docs"), v);
    }
    match run(target, &file, o) {
        Ok(data) => {
            let docs = data
                .as_obj()
                .and_then(|d| d.get("documents"))
                .and_then(|d| d.as_arr())
                .cloned()
                .unwrap_or_default();
            let payload = if single {
                docs.into_iter().next().unwrap_or(Val::Null)
            } else {
                Val::Arr(docs)
            };
            out("201 Created", json::serialize(&payload), None)
        }
        Err(e) => engine_err(e),
    }
}

fn get(target: Option<&str>, collection: &str, id: &str, raw_query: &str) -> Response {
    let qs = match parse_qs(raw_query) {
        Ok(q) => q,
        Err(e) => return bad(&e),
    };
    let file = source(target, collection);
    let mut q = qs.query;
    q.insert(String::from("_id"), coerce(id, None));
    let mut o = Obj::new();
    o.insert(String::from("op"), Val::Str(String::from("find-one")));
    o.insert(String::from("query"), Val::Obj(q));
    if let Some(v) = qs.select {
        o.insert(String::from("select"), v);
    }
    match run(target, &file, o) {
        Ok(Val::Null) => fail404(),
        Ok(v) => out("200 OK", json::serialize(&v), None),
        Err(e) => engine_err(e),
    }
}

fn replace(target: Option<&str>, collection: &str, id: &str, raw_query: &str, body: &[u8]) -> Response {
    let qs = match parse_qs(raw_query) {
        Ok(q) => q,
        Err(e) => return bad(&e),
    };
    let body_obj = match parse_body(body) {
        Ok(Val::Obj(o)) => o,
        Ok(_) => return bad("body must be a JSON object"),
        Err(e) => return bad(&e),
    };
    let file = source(target, collection);
    let idv = coerce(id, None);
    let mut q = qs.query.clone();
    q.insert(String::from("_id"), idv.clone());
    // One streaming read: proves the row exists (else 404) and names the
    // fields the replace must `$unset`.
    let existing = match run_find_one(target, &file, &q, None) {
        Ok(Some(doc)) => doc,
        Ok(None) => return fail404(),
        Err(e) => return engine_err(e),
    };
    let mut set = Obj::new();
    let mut unset = Obj::new();
    if let Val::Obj(old) = &existing {
        for (k, _) in &old.0 {
            if k != "_id" && body_obj.get(k).is_none() {
                unset.insert(k.clone(), Val::Str(String::new()));
            }
        }
    }
    for (k, val) in body_obj.0 {
        if k == "_id" {
            continue; // identity comes from the path, never the body
        }
        set.insert(k, val);
    }
    let mut update = Obj::new();
    update.insert(String::from("$set"), Val::Obj(set));
    if !unset.0.is_empty() {
        update.insert(String::from("$unset"), Val::Obj(unset));
    }
    update_to_doc(target, &file, q, update)
}

fn patch(target: Option<&str>, collection: &str, id: &str, raw_query: &str, body: &[u8]) -> Response {
    let qs = match parse_qs(raw_query) {
        Ok(q) => q,
        Err(e) => return bad(&e),
    };
    let body_obj = match parse_body(body) {
        Ok(Val::Obj(o)) => o,
        Ok(_) => return bad("body must be a JSON object"),
        Err(e) => return bad(&e),
    };
    let file = source(target, collection);
    let mut q = qs.query;
    q.insert(String::from("_id"), coerce(id, None));
    // Existence probe first: a missing file must answer 404, not an
    // "cannot open" IO error from the update below.
    match run_find_one(target, &file, &q, None) {
        Ok(Some(_)) => {}
        Ok(None) => return fail404(),
        Err(e) => return engine_err(e),
    }
    let mut set = Obj::new();
    for (k, val) in body_obj.0 {
        if k == "_id" {
            continue;
        }
        set.insert(k, val);
    }
    let mut update = Obj::new();
    update.insert(String::from("$set"), Val::Obj(set));
    update_to_doc(target, &file, q, update)
}

fn remove(target: Option<&str>, collection: &str, id: &str, raw_query: &str) -> Response {
    let qs = match parse_qs(raw_query) {
        Ok(q) => q,
        Err(e) => return bad(&e),
    };
    let file = source(target, collection);
    let mut q = qs.query;
    q.insert(String::from("_id"), coerce(id, None));
    match run_find_one(target, &file, &q, None) {
        Ok(Some(_)) => {}
        Ok(None) => return fail404(),
        Err(e) => return engine_err(e),
    }
    let mut o = Obj::new();
    o.insert(String::from("op"), Val::Str(String::from("delete-one")));
    o.insert(String::from("query"), Val::Obj(q));
    o.insert(String::from("returning"), Val::Str(String::from("*")));
    match run(target, &file, o) {
        Ok(data) => doc_from(&data, "deletedCount"),
        Err(e) => engine_err(e),
    }
}

// -------------------------------------------------------------- engine glue

fn run(target: Option<&str>, file: &str, mut obj: Obj) -> Result<Val, String> {
    obj.insert(String::from("file"), Val::Str(String::from(file)));
    let req = stdio::build_request(&Val::Obj(obj))?;
    #[cfg(feature = "remote")]
    if let Some(t) = target {
        return crate::remote::execute_target(t, &req);
    }
    #[cfg(not(feature = "remote"))]
    let _ = target;
    Ok(store::execute_full(&req)?.data)
}

/// `find-one` with the row's absence expressed as `Ok(None)` rather than an
/// error (a missing file reads as "no rows", which is exactly right here).
fn run_find_one(
    target: Option<&str>,
    file: &str,
    q: &Obj,
    select: Option<Val>,
) -> Result<Option<Val>, String> {
    let mut o = Obj::new();
    o.insert(String::from("op"), Val::Str(String::from("find-one")));
    o.insert(String::from("query"), Val::Obj(q.clone()));
    if let Some(s) = select {
        o.insert(String::from("select"), s);
    }
    match run(target, file, o)? {
        Val::Null => Ok(None),
        v => Ok(Some(v)),
    }
}

/// Run `update-one` and unwrap `documents[0]`; `matchedCount == 0` is a 404.
fn update_to_doc(target: Option<&str>, file: &str, q: Obj, update: Obj) -> Response {
    let mut o = Obj::new();
    o.insert(String::from("op"), Val::Str(String::from("update-one")));
    o.insert(String::from("query"), Val::Obj(q));
    o.insert(String::from("update"), Val::Obj(update));
    o.insert(String::from("returning"), Val::Str(String::from("*")));
    match run(target, file, o) {
        Ok(data) => doc_from(&data, "matchedCount"),
        Err(e) => engine_err(e),
    }
}

/// Unwrap a `{matchedCount|deletedCount, documents:[…]}` result: zero matches
/// is a 404, otherwise the first document is the response body.
fn doc_from(data: &Val, counter: &str) -> Response {
    let obj = match data.as_obj() {
        Some(o) => o,
        None => return fail500("engine returned an unexpected result"),
    };
    let n = obj.get(counter).and_then(|v| v.as_i64()).unwrap_or(0);
    if n == 0 {
        return fail404();
    }
    match obj.get("documents").and_then(|d| d.as_arr()).and_then(|a| a.first()) {
        Some(doc) => out("200 OK", json::serialize(doc), None),
        None => fail500("engine did not return the affected document"),
    }
}

fn parse_body(body: &[u8]) -> Result<Val, String> {
    let text = core::str::from_utf8(body).map_err(|_| String::from("body must be UTF-8 JSON"))?;
    json::parse(text)
}

// -------------------------------------------------------------- collection

fn check_collection(c: &str) -> Result<(), String> {
    if c.is_empty() {
        return Err(String::from("collection name must not be empty"));
    }
    if c == "." || c == ".." || c.contains('/') || c.contains('\\') || c.contains('\0') {
        return Err(String::from("collection must be a single path segment"));
    }
    Ok(())
}

/// Map a collection name onto a file: a known extension is used as-is, an
/// extensionless name probes the `--db` resolution order (plus `.jsonl`),
/// and a brand-new collection defaults to `.ndjson`.
/// The file (or, under `serve --target`, the table name) a collection maps
/// to. Target mode skips resolution entirely — the collection name *is* the
/// remote table.
fn source(target: Option<&str>, collection: &str) -> String {
    #[cfg(feature = "remote")]
    if target.is_some() {
        return String::from(collection);
    }
    #[cfg(not(feature = "remote"))]
    let _ = target;
    resolve_collection(collection)
}

fn resolve_collection(name: &str) -> String {
    let ext = sys::extension(name);
    if !ext.is_empty() && Format::from_name(&ext).is_some() {
        return String::from(name);
    }
    for fmt in RESOLVE_ORDER.iter() {
        let cand = join_ext(name, fmt.extension());
        if sys::realpath(&cand).is_ok() {
            return cand;
        }
    }
    let jsonl = join_ext(name, "jsonl");
    if sys::realpath(&jsonl).is_ok() {
        return jsonl;
    }
    join_ext(name, "ndjson")
}

/// `name.ext` by concatenation — `format!` per candidate is dead weight in
/// a size-budgeted binary.
fn join_ext(name: &str, ext: &str) -> String {
    let mut s = String::with_capacity(name.len() + ext.len() + 1);
    s.push_str(name);
    s.push('.');
    s.push_str(ext);
    s
}

// ------------------------------------------------------------- query string

/// Feathers-style flat query params split into filters and window options.
#[derive(Default)]
struct Qs {
    query: Obj,
    limit: Option<i64>,
    skip: Option<i64>,
    sort: Option<Val>,
    select: Option<Val>,
}

fn parse_qs(raw: &str) -> Result<Qs, String> {
    let mut root = Val::Obj(Obj::new());
    if !raw.is_empty() {
        for pair in raw.split('&') {
            if pair.is_empty() {
                continue;
            }
            let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
            let key = percent_decode(k, true)?;
            let val = percent_decode(v, true)?;
            let (base, parts) = split_key(&key)?;
            if base.is_empty() {
                return Err(String::from("empty parameter name"));
            }
            let leaf_op = parts
                .last()
                .map(|s| s.as_str())
                .filter(|s| s.starts_with('$'));
            let leaf = coerce(&val, leaf_op);
            let mut path: Vec<String> = Vec::with_capacity(parts.len() + 1);
            path.push(base);
            path.extend(parts);
            set_path(&mut root, &path, leaf)?;
        }
    }
    let root = match root {
        Val::Obj(o) => o,
        _ => return Err(String::from("conflicting query parameters")),
    };
    let mut qs = Qs::default();
    for (k, v) in root.0 {
        match k.as_str() {
            "$limit" => {
                qs.limit = Some(
                    v.as_i64()
                        .ok_or_else(|| String::from("$limit must be an integer"))?,
                )
            }
            "$skip" => {
                qs.skip = Some(
                    v.as_i64()
                        .ok_or_else(|| String::from("$skip must be an integer"))?,
                )
            }
            "$sort" => {
                if !matches!(&v, Val::Obj(o) if !o.0.is_empty()) {
                    return Err(String::from("$sort must map fields to 1 or -1"));
                }
                qs.sort = Some(v);
            }
            "$select" => {
                let names = match v {
                    Val::Str(s) => vec_one(s),
                    Val::Arr(items) => {
                        for it in &items {
                            if it.as_str().is_none() {
                                return Err(String::from("$select must be field names"));
                            }
                        }
                        items
                    }
                    _ => return Err(String::from("$select must be field names")),
                };
                if names.is_empty() {
                    return Err(String::from("$select must be field names"));
                }
                qs.select = Some(Val::Arr(names));
            }
            _ => {
                qs.query.insert(k, v);
            }
        }
    }
    Ok(qs)
}

fn vec_one(s: String) -> Vec<Val> {
    let mut v = Vec::with_capacity(1);
    v.push(Val::Str(s));
    v
}

/// Split `key` into its base name and bracket tokens:
/// `$sort[age]` → (`$sort`, [`age`]); `a[0][b]` → (`a`, [`0`, `b`]).
fn split_key(key: &str) -> Result<(String, Vec<String>), String> {
    let open = match key.find('[') {
        Some(i) => i,
        None => return Ok((String::from(key), Vec::new())),
    };
    let base = String::from(&key[..open]);
    let mut parts = Vec::new();
    let mut rest = &key[open..];
    while rest.starts_with('[') {
        let close = rest
            .find(']')
            .ok_or_else(|| String::from("malformed parameter (missing ']')"))?;
        parts.push(String::from(&rest[1..close]));
        rest = &rest[close + 1..];
    }
    if !rest.is_empty() {
        return Err(String::from("malformed parameter (stray characters after ']')"));
    }
    Ok((base, parts))
}

/// Insert `leaf` at `path` inside `node`, creating objects/arrays on the way.
/// Repeated leaf keys become arrays (`a=1&a=2`, `tag[$in]=a&tag[$in]=b`).
fn set_path(node: &mut Val, path: &[String], leaf: Val) -> Result<(), String> {
    let tok = &path[0];
    if path.len() == 1 {
        if tok.is_empty() {
            return match node {
                Val::Arr(a) => {
                    a.push(leaf);
                    Ok(())
                }
                _ => Err(String::from("[] append target is not an array")),
            };
        }
        if is_index(tok) {
            return set_index(node, tok, leaf);
        }
        return match node {
            Val::Obj(o) => {
                set_key(o, tok, leaf);
                Ok(())
            }
            _ => Err(String::from("conflicting query parameters")),
        };
    }
    let next = &path[1];
    let want_arr = next.is_empty() || is_index(next);
    if tok.is_empty() {
        return Err(String::from("[] append in the middle of a parameter path"));
    }
    if is_index(tok) {
        let i = index_of(tok)?;
        let arr = match node {
            Val::Arr(a) => a,
            _ => return Err(String::from("conflicting query parameters")),
        };
        while arr.len() <= i {
            arr.push(Val::Null);
        }
        if matches!(arr[i], Val::Null) {
            arr[i] = if want_arr { Val::Arr(Vec::new()) } else { Val::Obj(Obj::new()) };
        } else {
            ensure_kind(&arr[i], want_arr)?;
        }
        return set_path(&mut arr[i], &path[1..], leaf);
    }
    let obj = match node {
        Val::Obj(o) => o,
        _ => return Err(String::from("conflicting query parameters")),
    };
    if obj.get(tok).is_none() {
        obj.insert(
            String::from(tok),
            if want_arr { Val::Arr(Vec::new()) } else { Val::Obj(Obj::new()) },
        );
    }
    let slot = obj
        .get_mut(tok)
        .ok_or_else(|| String::from("conflicting query parameters"))?;
    ensure_kind(slot, want_arr)?;
    set_path(slot, &path[1..], leaf)
}

fn set_key(obj: &mut Obj, tok: &str, leaf: Val) {
    match obj.get_mut(tok) {
        Some(Val::Arr(a)) => a.push(leaf),
        Some(slot) => {
            let old = core::mem::replace(slot, Val::Null);
            let mut pair = Vec::with_capacity(2);
            pair.push(old);
            pair.push(leaf);
            *slot = Val::Arr(pair);
        }
        None => {
            obj.insert(String::from(tok), leaf);
        }
    }
}

fn set_index(node: &mut Val, tok: &str, leaf: Val) -> Result<(), String> {
    let i = index_of(tok)?;
    let arr = match node {
        Val::Arr(a) => a,
        _ => return Err(String::from("conflicting query parameters")),
    };
    while arr.len() <= i {
        arr.push(Val::Null);
    }
    arr[i] = leaf;
    Ok(())
}

fn ensure_kind(slot: &Val, want_arr: bool) -> Result<(), String> {
    match (want_arr, slot) {
        (true, Val::Arr(_)) | (false, Val::Obj(_)) => Ok(()),
        _ => Err(String::from("conflicting query parameters")),
    }
}

fn is_index(tok: &str) -> bool {
    !tok.is_empty() && tok.bytes().all(|b| b.is_ascii_digit())
}

/// Numeric bracket token → array index, bounded so `$or[999999999]` cannot
/// pad a gigabyte of nulls from a URL.
fn index_of(tok: &str) -> Result<usize, String> {
    let i: usize = tok
        .parse()
        .map_err(|_| String::from("invalid array index"))?;
    if i > 1024 {
        return Err(String::from("array index too large (max 1024)"));
    }
    Ok(i)
}

/// REST query values arrive as text; file cells are typed. Coerce the usual
/// literals so `?age[$gte]=18` matches a numeric column — except the ops
/// whose values are patterns/names, and leading-zero ids like `"007"`.
///
/// Parsing goes through the engine's own relaxed `json::parse` (already in
/// the binary, EOF-checked) rather than `str::parse::<f64>`: pulling core's
/// float FromStr into a size-budgeted binary costs tens of KB for one call.
fn coerce(s: &str, op: Option<&str>) -> Val {
    if let Some(o) = op {
        if o == "$regex" || o == "$type" || o == "$options" {
            return Val::Str(String::from(s));
        }
    }
    let digits = s.strip_prefix('-').unwrap_or(s);
    if s.is_empty()
        || (digits.len() > 1 && digits.starts_with('0') && digits.bytes().all(|b| b.is_ascii_digit()))
    {
        return Val::Str(String::from(s));
    }
    match json::parse(s) {
        Ok(v @ Val::Num(_)) | Ok(v @ Val::Bool(_)) | Ok(v @ Val::Null) => v,
        _ => Val::Str(String::from(s)),
    }
}

// --------------------------------------------------------------- responses

fn out(status: &'static str, body: String, allow: Option<&'static str>) -> Response {
    Response {
        status,
        body,
        allow,
    }
}

fn fail(status: &'static str, code: i64, name: &str, message: &str) -> Response {
    let mut o = Obj::new();
    o.insert(String::from("name"), Val::Str(String::from(name)));
    o.insert(String::from("message"), Val::Str(String::from(message)));
    o.insert(String::from("code"), Val::int(code));
    out(status, json::serialize(&Val::Obj(o)), None)
}

fn fail404() -> Response {
    fail("404 Not Found", 404, "NotFound", "not found")
}

fn fail500(message: &str) -> Response {
    fail("500 Internal Server Error", 500, "GeneralError", message)
}

fn bad(message: &str) -> Response {
    fail("400 Bad Request", 400, "BadRequest", message)
}

fn method_not_allowed(allow: &'static str) -> Response {
    let mut r = fail(
        "405 Method Not Allowed",
        405,
        "MethodNotAllowed",
        "method not allowed",
    );
    r.allow = Some(allow);
    r
}

/// Coarse error triage: file/row absence → 404, anything the caller sent
/// wrong → 400, everything else (permissions, IO) → 500.
fn engine_err(e: String) -> Response {
    let lc = e.to_ascii_lowercase();
    if lc.contains("not found") || lc.contains("no such file") {
        fail("404 Not Found", 404, "NotFound", &e)
    } else if ["requires", "invalid", "unknown", "refusing", "must ", "malformed", "non-utf-8", "unexpected", "empty parameter", "conflicting"]
        .iter()
        .any(|w| lc.contains(w))
    {
        fail("400 Bad Request", 400, "BadRequest", &e)
    } else {
        fail("500 Internal Server Error", 500, "GeneralError", &e)
    }
}

/// Percent-decode one path or query component. `+` is a literal plus in
/// paths and a space in query strings.
fn percent_decode(s: &str, plus_as_space: bool) -> Result<String, String> {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' => {
                if i + 2 >= bytes.len() {
                    return Err(String::from("truncated percent-encoding"));
                }
                let hi = hex_val(bytes[i + 1])?;
                let lo = hex_val(bytes[i + 2])?;
                out.push((hi << 4) | lo);
                i += 3;
            }
            b'+' if plus_as_space => {
                out.push(b' ');
                i += 1;
            }
            c => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8(out).map_err(|_| String::from("not valid UTF-8"))
}

/// One hex digit of a percent-escape, by table rather than `from_str_radix`.
fn hex_val(b: u8) -> Result<u8, String> {
    match b {
        b'0'..=b'9' => Ok(b - b'0'),
        b'a'..=b'f' => Ok(b - b'a' + 10),
        b'A'..=b'F' => Ok(b - b'A' + 10),
        _ => Err(String::from("invalid percent-encoding")),
    }
}

// -------------------------------------------------------------------- tests

#[cfg(test)]
mod tests {
    use super::*;
    use alloc::format;

    fn parse(q: &str) -> Qs {
        parse_qs(q).expect("query must parse")
    }

    #[test]
    fn qs_equality_and_operators() {
        let qs = parse("a=1&b[$gt]=2&name=Ann");
        assert_eq!(qs.query.get("a"), Some(&Val::int(1)));
        let b = qs.query.get("b").and_then(|v| v.as_obj()).expect("b object");
        assert_eq!(b.get("$gt"), Some(&Val::int(2)));
        assert_eq!(qs.query.get("name"), Some(&Val::Str(String::from("Ann"))));
    }

    #[test]
    fn qs_window_options_split_out_of_filters() {
        let qs = parse("$limit=10&$skip=5&$sort[age]=-1&$select[]=n&$select[]=a");
        assert_eq!(qs.limit, Some(10));
        assert_eq!(qs.skip, Some(5));
        let sort = qs.sort.expect("sort").as_obj().expect("sort object").clone();
        assert_eq!(sort.get("age"), Some(&Val::int(-1)));
        let sel = qs.select.expect("select").as_arr().expect("select array").clone();
        assert_eq!(sel.len(), 2);
        assert_eq!(sel[0], Val::Str(String::from("n")));
        // No $-keys left in the filter object.
        assert!(qs.query.0.iter().all(|(k, _)| !k.starts_with('$')));
    }

    #[test]
    fn qs_repeated_keys_and_in_operator() {
        let qs = parse("tag[$in]=a&tag[$in]=b&flag=true");
        let tag = qs.query.get("tag").and_then(|v| v.as_obj()).expect("tag");
        let arr = tag.get("$in").and_then(|v| v.as_arr()).expect("$in array");
        assert_eq!(arr.len(), 2);
        assert_eq!(qs.query.get("flag"), Some(&Val::Bool(true)));
        let qs2 = parse("x=1&x=2");
        let arr2 = qs2.query.get("x").and_then(|v| v.as_arr()).expect("x array");
        assert_eq!(arr2.len(), 2);
    }

    #[test]
    fn qs_or_nesting_and_leading_zero_ids() {
        let qs = parse("$or[0][archived][$ne]=true&$or[1][room]=2");
        let or = qs
            .query
            .get("$or")
            .and_then(|v| v.as_arr())
            .expect("$or array");
        assert_eq!(or.len(), 2);
        let first = or[0].as_obj().expect("first branch");
        let arch = first.get("archived").and_then(|v| v.as_obj()).expect("archived");
        assert_eq!(arch.get("$ne"), Some(&Val::Bool(true)));
        // Leading-zero identifiers stay strings; plain numerics coerce.
        let qs2 = parse("id=007&age=18&name=0.5");
        assert_eq!(qs2.query.get("id"), Some(&Val::Str(String::from("007"))));
        assert_eq!(qs2.query.get("age"), Some(&Val::int(18)));
        assert_eq!(qs2.query.get("name"), Some(&Val::Num(0.5)));
        // Pattern values are never coerced.
        let qs3 = parse("n[$regex]=123");
        let n = qs3.query.get("n").and_then(|v| v.as_obj()).expect("n");
        assert_eq!(n.get("$regex"), Some(&Val::Str(String::from("123"))));
    }

    #[test]
    fn qs_rejects_nonsense() {
        assert!(parse_qs("$limit=abc").is_err());
        assert!(parse_qs("$sort=age").is_err());
        assert!(parse_qs("a[$gt=1").is_err());
        assert!(parse_qs("$or[999999][x]=1").is_err());
        assert!(parse_qs("%zz=1").is_err());
    }

    #[test]
    fn routes_classify_and_validate() {
        // Health is GET-only.
        let r = handle("GET", "/api/v1/health", "", b"");
        assert_eq!(r.status, "200 OK");
        assert!(r.body.contains("mosql-file"));
        let r = handle("POST", "/api/v1/health", "", b"{}");
        assert_eq!(r.status, "405 Method Not Allowed");
        assert_eq!(r.allow, Some("GET, HEAD"));
        // Collection level: GET+POST only; item level: GET/PUT/PATCH/DELETE.
        let r = handle("PUT", "/api/v1/notes", "", b"{}");
        assert_eq!(r.status, "405 Method Not Allowed");
        assert_eq!(r.allow, Some("GET, HEAD, POST"));
        let r = handle("POST", "/api/v1/notes/abc", "", b"{}");
        assert_eq!(r.status, "405 Method Not Allowed");
        assert_eq!(r.allow, Some("GET, HEAD, PUT, PATCH, DELETE"));
        // Nested paths and traversal are not collections.
        assert_eq!(handle("GET", "/api/v1/a/b/c", "", b"").status, "404 Not Found");
        assert_eq!(handle("GET", "/api/v1", "", b"").status, "404 Not Found");
        assert_eq!(
            handle("GET", "/api/v1/..%2Fx", "", b"").status,
            "400 Bad Request"
        );
        assert_eq!(
            handle("GET", "/api/v1/notes/", "", b"").status,
            "400 Bad Request"
        );
        // Non-API paths never reach this layer.
        assert_eq!(handle("GET", "/health", "", b"").status, "404 Not Found");
    }

    /// Full CRUD against a real file, exercising the Feathers wire contract:
    /// 201-with-doc, plain-array find, 404s, PUT replace semantics, DELETE
    /// returning the removed row. The file lives in the CWD (collections are
    /// single segments by contract) under a pid-unique name, removed on the
    /// way in and out.
    #[test]
    fn crud_roundtrip_over_the_rest_contract() {
        let name = format!("mosql-rest-e2e-{}", std::process::id());
        let file = format!("{}.ndjson", name);
        let _ = std::fs::remove_file(&file);
        let base = format!("/api/v1/{}", name);

        // POST → 201 with the created document and its assigned _id.
        let r = handle("POST", &base, "", br#"{"title":"gym","done":false}"#);
        assert_eq!(r.status, "201 Created", "body: {}", r.body);
        let created = json::parse(&r.body).expect("201 body is JSON");
        let cobj = created.as_obj().expect("created is an object");
        let id = match cobj.get("_id") {
            Some(Val::Str(s)) => s.clone(),
            other => panic!("_id missing or not a string: {:?}", other),
        };
        assert_eq!(cobj.get("title"), Some(&Val::Str(String::from("gym"))));

        // GET list → plain array; GET item → the row.
        let r = handle("GET", &base, "", b"");
        assert_eq!(r.status, "200 OK");
        let rows = json::parse(&r.body).expect("list is JSON");
        assert_eq!(rows.as_arr().expect("array").len(), 1);
        let item = format!("{}/{}", base, id);
        let r = handle("GET", &item, "", b"");
        assert_eq!(r.status, "200 OK");
        let row = json::parse(&r.body).expect("row is JSON");
        assert_eq!(row.as_obj().unwrap().get("done"), Some(&Val::Bool(false)));

        // PATCH touches only the named fields.
        let r = handle("PATCH", &item, "", br#"{"done":true}"#);
        assert_eq!(r.status, "200 OK", "body: {}", r.body);
        let row = json::parse(&r.body).expect("patched row");
        let robj = row.as_obj().unwrap();
        assert_eq!(robj.get("done"), Some(&Val::Bool(true)));
        assert_eq!(robj.get("title"), Some(&Val::Str(String::from("gym"))));

        // PUT replaces: fields the body does not name are gone; _id survives.
        let r = handle("PUT", &item, "", br#"{"title":"run"}"#);
        assert_eq!(r.status, "200 OK", "body: {}", r.body);
        let row = json::parse(&r.body).expect("replaced row");
        let robj = row.as_obj().unwrap();
        assert_eq!(robj.get("title"), Some(&Val::Str(String::from("run"))));
        assert!(
            robj.get("done").is_none(),
            "PUT must drop fields the body did not name: {:?}",
            robj
        );
        assert_eq!(robj.get("_id"), Some(&Val::Str(id.clone())));

        // Windowing: $limit and $sort ride the find call.
        let r = handle("POST", &base, "", br#"{"title":"aaa"}"#);
        assert_eq!(r.status, "201 Created");
        let r = handle("GET", &base, "$limit=1&$sort[title]=-1", b"");
        let rows = json::parse(&r.body).expect("list").as_arr().unwrap().clone();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].as_obj().unwrap().get("title"),
            Some(&Val::Str(String::from("run")))
        );

        // DELETE returns the removed row; a second delete is a 404.
        let r = handle("DELETE", &item, "", b"");
        assert_eq!(r.status, "200 OK", "body: {}", r.body);
        let gone = json::parse(&r.body).expect("removed row");
        assert_eq!(gone.as_obj().unwrap().get("title"), Some(&Val::Str(String::from("run"))));
        let r = handle("DELETE", &item, "", b"");
        assert_eq!(r.status, "404 Not Found");
        let r = handle("GET", &item, "", b"");
        assert_eq!(r.status, "404 Not Found");

        // Missing rows and missing files are 404s, not IO errors.
        let r = handle("PUT", &format!("{}/nope", base), "", br#"{"a":1}"#);
        assert_eq!(r.status, "404 Not Found");
        let ghost = format!("/api/v1/mosql-rest-ghost-{}", std::process::id());
        let r = handle("GET", &format!("{}/x", ghost), "", b"");
        assert_eq!(r.status, "404 Not Found");
        let r = handle("GET", &ghost, "", b"");
        assert_eq!(r.status, "200 OK");
        assert_eq!(json::parse(&r.body).unwrap().as_arr().unwrap().len(), 0);

        // Client mistakes carry the Feathers envelope and a real status.
        let r = handle("GET", &base, "$limit=abc", b"");
        assert_eq!(r.status, "400 Bad Request");
        let env = json::parse(&r.body).unwrap();
        let eobj = env.as_obj().unwrap();
        assert_eq!(eobj.get("code"), Some(&Val::int(400)));
        assert!(eobj.get("message").is_some() && eobj.get("name").is_some());
        let r = handle("POST", &base, "", b"{not json");
        assert_eq!(r.status, "400 Bad Request");

        let _ = std::fs::remove_file(&file);
    }

    /// Feathers pagination: `--paginate` flips find from a plain array to the
    /// `{total,limit,skip,data}` page object — total counts matches before the
    /// window, `$limit` defaults to `paginate.default`, `paginate.max` caps
    /// it, `$limit=0` stays count-only, and the key order is Feathers'.
    #[test]
    fn pagination_returns_the_feathers_page_object() {
        let name = format!("mosql-rest-page-{}", std::process::id());
        let file = format!("{}.ndjson", name);
        let _ = std::fs::remove_file(&file);
        let base = format!("/api/v1/{}", name);
        let pag = Some(Pagination {
            default: 2,
            max: Some(3),
        });

        for i in 0..5 {
            let doc = format!("{{\"n\":{}}}", i);
            let r = handle("POST", &base, "", doc.as_bytes());
            assert_eq!(r.status, "201 Created", "body: {}", r.body);
        }

        // Default window: total counts all 5, data holds paginate.default=2.
        let r = handle_with_pagination("GET", &base, "", b"", pag);
        assert_eq!(r.status, "200 OK", "body: {}", r.body);
        assert!(
            r.body.starts_with("{\"total\":"),
            "Feathers key order expected: {}",
            r.body
        );
        let page = json::parse(&r.body).expect("page is JSON");
        let pobj = page.as_obj().expect("page object");
        assert_eq!(pobj.get("total"), Some(&Val::int(5)));
        assert_eq!(pobj.get("limit"), Some(&Val::int(2)));
        assert_eq!(pobj.get("skip"), Some(&Val::int(0)));
        assert_eq!(
            pobj.get("data").and_then(|v| v.as_arr()).map(|a| a.len()),
            Some(2)
        );

        // $skip pages forward; total stays window-free.
        let r = handle_with_pagination("GET", &base, "$skip=4", b"", pag);
        let page = json::parse(&r.body).expect("page");
        let pobj = page.as_obj().unwrap();
        assert_eq!(pobj.get("total"), Some(&Val::int(5)));
        assert_eq!(pobj.get("skip"), Some(&Val::int(4)));
        assert_eq!(
            pobj.get("data").and_then(|v| v.as_arr()).map(|a| a.len()),
            Some(1)
        );

        // $limit above paginate.max is clamped to max.
        let r = handle_with_pagination("GET", &base, "$limit=99", b"", pag);
        let page = json::parse(&r.body).expect("page");
        let pobj = page.as_obj().unwrap();
        assert_eq!(pobj.get("limit"), Some(&Val::int(3)));
        assert_eq!(
            pobj.get("data").and_then(|v| v.as_arr()).map(|a| a.len()),
            Some(3)
        );

        // $limit=0 is count-only: total intact, empty data.
        let r = handle_with_pagination("GET", &base, "$limit=0", b"", pag);
        let page = json::parse(&r.body).expect("page");
        let pobj = page.as_obj().unwrap();
        assert_eq!(pobj.get("total"), Some(&Val::int(5)));
        assert_eq!(pobj.get("limit"), Some(&Val::int(0)));
        assert_eq!(
            pobj.get("data").and_then(|v| v.as_arr()).map(|a| a.len()),
            Some(0)
        );

        // total counts the filter, not the file.
        let r = handle_with_pagination("GET", &base, "n[$gte]=3", b"", pag);
        let page = json::parse(&r.body).expect("page");
        let pobj = page.as_obj().unwrap();
        assert_eq!(pobj.get("total"), Some(&Val::int(2)));

        // Negative window values are a 400, not a silent clamp.
        let r = handle_with_pagination("GET", &base, "$limit=-1", b"", pag);
        assert_eq!(r.status, "400 Bad Request");
        let r = handle_with_pagination("GET", &base, "$skip=-2", b"", pag);
        assert_eq!(r.status, "400 Bad Request");

        // Pagination off (the default) keeps the plain-array contract.
        let r = handle("GET", &base, "", b"");
        assert_eq!(r.status, "200 OK");
        assert!(
            json::parse(&r.body).expect("array").as_arr().is_some(),
            "no pagination must stay a plain array: {}",
            r.body
        );

        let _ = std::fs::remove_file(&file);
    }

    #[cfg(feature = "remote")]
    #[test]
    fn target_mode_dispatches_to_the_remote_path() {
        // With a target set, the request must reach remote::execute_target and come
        // back with its config error — proving the target threaded through
        // every handler layer. (No ./mosql-targets.json exists in the test
        // cwd, and none is created.)
        let r = handle_with_target(
            "GET",
            "/api/v1/people",
            "",
            &[],
            None,
            Some("no-such-target"),
        );
        assert!(
            r.body.contains("mosql-targets.json"),
            "target did not reach remote: {}",
            r.body
        );
        // The local path stays local: same route, no config error.
        let local = handle_with_pagination("GET", "/api/v1/people", "", &[], None);
        assert!(
            !local.body.contains("mosql-targets.json"),
            "local path leaked into remote: {}",
            local.body
        );
    }
}
