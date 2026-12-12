//! Persistent `--stdio` JSON-RPC loop.
//!
//! Reads one JSON command per line from stdin and writes exactly one JSON
//! response per line to stdout:
//!
//! ```text
//! request : {"id": 1, "db": "./shop", "collection": "users", "op": "find",
//!            "query": {"age": {"$gte": 18}}, "select": ["name","age"],
//!            "sort": {"age": -1}, "skip": 0, "limit": 10}
//! success : {"id": 1, "ok": true, "data": [...]}
//! error   : {"id": 1, "ok": false, "error": "..."}
//! ```
//!
//! `"file": "./users.csv"` may be used instead of `"db"` + `"collection"`.
//! Extra top-level request keys (`query`, `select`, `sort`, `skip`, `limit`,
//! `distinct`, `upsert`, `allowDeleteAll`, `returning`, `pipeline`, `update`,
//! `doc`, `docs`, `field`, `noId`, `autoId`, `raw`, `noHeader`, `delimiter`,
//! `dryRun`, `sample`) map onto the same options the CLI flags set.

use alloc::string::String;
use alloc::vec::Vec;

use crate::codec::Format;
use crate::json::{self, Obj, Val};
use crate::store::{self, Request, Target};
use crate::sys;

/// Handle one request line; returns the response line (without newline).
pub fn handle_line(line: &str) -> String {
    handle_line_target(line, None)
}

/// [`handle_line`] with an optional remote target: when set, the request
/// runs against the serverless DB (`remote::execute_target`) instead of the local
/// store — the wire protocol and response bytes are identical either way.
pub fn handle_line_target(line: &str, target: Option<&str>) -> String {
    #[cfg(not(feature = "remote"))]
    let _ = target;
    let trimmed = line.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let parsed = match json::parse(trimmed) {
        Ok(v) => v,
        Err(e) => return error_response(&Val::Null, &alloc::format!("invalid JSON request: {}", e)),
    };
    let id = parsed.as_obj().and_then(|o| o.get("id")).cloned().unwrap_or(Val::Null);
    match build_request(&parsed) {
        Ok(req) => {
            #[cfg(feature = "remote")]
            if let Some(t) = target {
                return match crate::remote::execute_target(t, &req) {
                    Ok(data) => success_response(&id, &data, None),
                    Err(e) => error_response(&id, &e),
                };
            }
            match store::execute_full(&req) {
                Ok(outcome) => success_response(&id, &outcome.data, outcome.order.as_deref()),
                Err(e) => error_response(&id, &e),
            }
        }
        Err(e) => error_response(&id, &e),
    }
}

fn success_response(id: &Val, data: &Val, order: Option<&[String]>) -> String {
    let mut out = String::from("{\"id\":");
    out.push_str(&json::serialize(id));
    out.push_str(",\"ok\":true,\"data\":");
    match order {
        Some(order) if !order.is_empty() => out.push_str(&json::serialize_in_order(data, order)),
        _ => out.push_str(&json::serialize(data)),
    }
    out.push('}');
    out
}

fn error_response(id: &Val, message: &str) -> String {
    let mut out = String::from("{\"id\":");
    out.push_str(&json::serialize(id));
    out.push_str(",\"ok\":false,\"error\":");
    json::write_string(&mut out, message);
    out.push('}');
    out
}

/// Translate one JSON object into a [`Request`].
pub fn build_request(v: &Val) -> Result<Request, String> {
    let obj = v.as_obj().ok_or_else(|| String::from("request must be a JSON object"))?;
    let op = obj
        .get("op")
        .and_then(|o| o.as_str())
        .map(String::from)
        .or_else(|| obj.get("command").and_then(|o| o.as_str()).map(String::from))
        .ok_or_else(|| String::from("request requires \"op\""))?;
    // Directory-level commands address the database, not a document in it, so
    // `collection` is optional for them (it names the collection to drop).
    // `schema` resolves like a read op, so it needs db+collection or `file`.
    let dir_level = op == "collections" || op == "drop";
    let target = match obj.get("file").and_then(|f| f.as_str()) {
        Some(path) => Target::File { path: String::from(path) },
        None => {
            let dir = obj
                .get("db")
                .and_then(|d| d.as_str())
                .ok_or_else(|| String::from("request requires \"db\" + \"collection\" or \"file\""))?;
            let collection = match obj.get("collection").and_then(|c| c.as_str()) {
                Some(c) => String::from(c),
                None if dir_level => String::new(),
                None => return Err(String::from("request requires \"collection\" when \"db\" is set")),
            };
            Target::Db { dir: String::from(dir), collection }
        }
    };
    let mut req = Request::new(target, &op);
    if let Some(q) = obj.get("query") {
        req.query = q.clone();
    }
    req.update = obj.get("update").cloned();
    req.doc = obj.get("doc").cloned();
    req.docs = obj.get("docs").cloned();
    req.pipeline = obj.get("pipeline").cloned();
    req.field = obj.get("field").and_then(|f| f.as_str()).map(String::from);

    let opts = &mut req.opts;
    opts.select = obj.get("select").cloned();
    opts.sort = obj.get("sort").cloned();
    opts.skip = obj.get("skip").and_then(|s| s.as_i64());
    opts.limit = obj.get("limit").and_then(|l| l.as_i64());
    opts.distinct = flag(obj, "distinct");
    opts.upsert = flag(obj, "upsert");
    opts.allow_delete_all = flag(obj, "allowDeleteAll") || flag(obj, "allow_delete_all");
    opts.returning = obj.get("returning").cloned();
    opts.raw = flag(obj, "raw");
    opts.no_header = flag(obj, "noHeader") || flag(obj, "no_header");
    opts.auto_id = flag(obj, "autoId") || flag(obj, "auto_id");
    opts.no_id = flag(obj, "noId") || flag(obj, "no_id");
    opts.dry_run = flag(obj, "dryRun") || flag(obj, "dry_run");
    if let Some(delim) = obj.get("delimiter").and_then(|d| d.as_str()) {
        opts.delimiter = delim.chars().next();
    }
    opts.sample = obj.get("sample").and_then(|s| s.as_i64());
    opts.in_format = obj.get("in").and_then(|f| f.as_str()).and_then(Format::from_name);
    opts.out_format = obj.get("out").and_then(|f| f.as_str()).and_then(Format::from_name);
    let format_name = match obj.get("format").and_then(|f| f.as_str()) {
        Some(name) => Some(String::from(name)),
        None => {
            // Derive from a file target extension so inserts into `x.csv` work.
            obj.get("file").and_then(|f| f.as_str()).and_then(|p| {
                let ext = sys::extension(p);
                if ext.is_empty() { None } else { Some(ext) }
            })
        }
    };
    if let Some(name) = format_name {
        let fmt = Format::from_name(&name).ok_or_else(|| alloc::format!("unknown format '{}'", name))?;
        opts.create_format = Some(fmt);
    }
    Ok(req)
}

fn flag(obj: &Obj, key: &str) -> bool {
    match obj.get(key) {
        Some(Val::Bool(b)) => *b,
        Some(Val::Num(n)) => *n != 0.0,
        Some(Val::Str(s)) => s == "true" || s == "1",
        _ => false,
    }
}

/// Run the persistent loop until EOF. Returns the number of processed commands.
pub fn run() -> Result<usize, String> {
    let mut reader = sys::LineReader::new();
    let mut count = 0usize;
    while let Some(line) = reader.next_line() {
        if line.trim().is_empty() {
            continue;
        }
        let response = handle_line(&line);
        if response.is_empty() {
            continue;
        }
        let mut bytes = Vec::with_capacity(response.len() + 1);
        bytes.extend_from_slice(response.as_bytes());
        bytes.push(b'\n');
        sys::stdout_write(&bytes);
        count += 1;
    }
    Ok(count)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;

    #[test]
    fn find_over_db_returns_ok_response() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-stdio-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("users.ndjson");
        std::fs::write(&file, "{\"_id\":\"1\",\"name\":\"Ann\",\"age\":30}\n{\"_id\":\"2\",\"name\":\"Bob\",\"age\":15}\n").unwrap();

        // Escape the path as a JSON string: a Windows path is full of
        // backslashes, and `C:\Users\...` inside a JSON literal is an invalid
        // escape (`\U`), so the request never parsed and the test failed on
        // Windows while passing on Unix.
        let db = alloc::format!("{}", dir.display()).replace('\\', "\\\\");
        let line = alloc::format!(
            r#"{{"id":1,"db":"{}","collection":"users","op":"find","query":{{"age":{{"$gte":18}}}},"select":["name"]}}"#,
            db
        );
        let response = handle_line(&line);
        let v = parse(&response).unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["id"], Val::Num(1.0));
        assert_eq!(obj["ok"], Val::Bool(true));
        assert_eq!(obj["data"].to_json(), r#"[{"_id":"1","name":"Ann"}]"#);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn error_response_for_bad_request() {
        let response = handle_line(r#"{"id":7,"op":"find"}"#);
        let v = parse(&response).unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["id"], Val::Num(7.0));
        assert_eq!(obj["ok"], Val::Bool(false));
        assert!(obj["error"].as_str().unwrap().contains("db"));
    }

    /// A `Path` rendered as the *inside* of a JSON string.
    ///
    /// On Windows the temp directory is `C:\Users\...`, and a bare `\U` is an
    /// invalid JSON escape, so `to_string_lossy()` alone produces a request the
    /// parser rejects. Escaping backslashes here keeps these tests meaningful on
    /// every platform instead of passing only where `/` is the separator.
    fn json_path(p: &std::path::Path) -> alloc::string::String {
        p.to_string_lossy().replace('\\', "\\\\")
    }

    #[test]
    fn operations_via_file_target() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-stdio-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("data.ndjson");
        let file_str = json_path(&file);

        let insert = alloc::format!(
            r#"{{"id":"i","file":"{}","op":"insert","doc":{{"_id":"a","v":1}}}}"#,
            file_str
        );
        let v = parse(&handle_line(&insert)).unwrap();
        assert_eq!(v.as_obj().unwrap()["ok"], Val::Bool(true));

        let update = alloc::format!(
            r#"{{"id":"u","file":"{}","op":"update","query":{{"_id":"a"}},"update":{{"$set":{{"v":2}}}},"returning":"v"}}"#,
            file_str
        );
        let v = parse(&handle_line(&update)).unwrap();
        let data = v.as_obj().unwrap()["data"].as_obj().unwrap();
        assert_eq!(data["modifiedCount"].as_i64(), Some(1));
        assert_eq!(data["documents"].to_json(), r#"[{"_id":"a","v":2}]"#);

        let count = alloc::format!(r#"{{"id":"c","file":"{}","op":"count","query":{{}}}}"#, file_str);
        let v = parse(&handle_line(&count)).unwrap();
        assert_eq!(v.as_obj().unwrap()["data"].as_i64(), Some(1));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn schema_describes_a_file_over_stdio() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-stdio-schema-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("s.ndjson");
        std::fs::write(
            &file,
            "{\"name\":\"a\",\"age\":1}\n{\"name\":\"b\",\"age\":2,\"extra\":\"x\"}\n",
        )
        .unwrap();

        let line = alloc::format!(r#"{{"id":"s","file":"{}","op":"schema"}}"#, json_path(&file));
        let v = parse(&handle_line(&line)).unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["ok"], Val::Bool(true));
        let data = obj["data"].as_obj().unwrap();
        assert_eq!(data["rows"], Val::Num(2.0));
        // `age` is present in both rows, `extra` in one: present counts differ.
        let fields = data["fields"].as_arr().unwrap();
        let age = fields.iter().find(|f| f.as_obj().unwrap()["field"].as_str() == Some("age")).unwrap();
        assert_eq!(age.as_obj().unwrap()["min"], Val::Num(1.0));
        assert_eq!(age.as_obj().unwrap()["max"], Val::Num(2.0));
    }

    #[test]
    fn collections_and_drop_need_no_collection_field() {
        // Both address the database directory rather than a document in it, so
        // `collection` must stay optional or they are unreachable over stdio.
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-stdio-dirlvl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("things.ndjson");
        std::fs::write(&file, "{\"_id\":\"a\"}\n").unwrap();

        let listing = alloc::format!(r#"{{"id":"l","db":"{}","op":"collections"}}"#, json_path(&dir));
        let v = parse(&handle_line(&listing)).unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["ok"], Val::Bool(true));
        assert_eq!(obj["data"].to_json(), r#"["things"]"#);

        let drop = alloc::format!(
            r#"{{"id":"d","db":"{}","collection":"things","op":"drop"}}"#,
            json_path(&dir)
        );
        let v = parse(&handle_line(&drop)).unwrap();
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["ok"], Val::Bool(true));
        assert_eq!(obj["data"].to_json(), r#"{"dropped":true}"#);
        assert!(!file.exists());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn aggregate_via_pipeline_field() {
        let dir = std::env::temp_dir().join(alloc::format!("mosql-file-stdio-agg-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("sales.ndjson");
        std::fs::write(&file, "{\"region\":\"east\",\"amount\":10}\n{\"region\":\"east\",\"amount\":25}\n{\"region\":\"west\",\"amount\":5}\n").unwrap();

        let line = alloc::format!(
            r#"{{"id":3,"file":"{}","op":"aggregate","pipeline":[{{"$group":{{"_id":"$region","total":{{"$sum":"$amount"}}}}}},{{"$sort":{{"total":-1}}}}]}}"#,
            json_path(&file)
        );
        let v = parse(&handle_line(&line)).unwrap();
        assert_eq!(
            v.as_obj().unwrap()["data"].to_json(),
            r#"[{"_id":"east","total":35},{"_id":"west","total":5}]"#
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[cfg(feature = "remote")]
    #[test]
    fn query_protocol_dispatches_to_target() {
        let out = handle_line_target(
            r#"{"op":"find","file":"people","query":{}}"#,
            Some("no-such-target"),
        );
        assert!(out.contains("\"ok\":false"), "{}", out);
        assert!(out.contains("mosql-targets.json"), "{}", out);
        // Without a target the protocol is unchanged.
        let local = handle_line(r#"{"op":"find","file":"people","query":{}}"#);
        assert!(!local.contains("mosql-targets.json"), "{}", local);
    }
}
