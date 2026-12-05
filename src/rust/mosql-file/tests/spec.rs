//! End-to-end checks for the behaviours called out in the project spec.
//!
//! These exercise the library directly and (when a binary has been built) also
//! shell out to it, so the suite is useful with or without `--release`.
//!
//! Run with `cargo t` (alias for `cargo test --features std-panic`): the
//! integration-test crate links `std`, so the library's own `#[panic_handler]`
//! must be off. `cargo test` alone works for the unit tests in `src/`.

use std::path::{Path, PathBuf};
use std::process::Command;

use mosql_file::codec::{self, Format, ReadOpts};
use mosql_file::engine;
use mosql_file::json::{self, Val};
use mosql_file::store::{self, Request, Target};

fn parse(text: &str) -> Val {
    json::parse(text).expect("valid relaxed JSON")
}

fn temp_dir(tag: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("mosql-file-spec-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn binary() -> Option<PathBuf> {
    let exe = if cfg!(windows) { "mosql-file.exe" } else { "mosql-file" };
    let candidates = [Path::new("target/release").join(exe), Path::new("target/debug").join(exe)];
    candidates.into_iter().find(|p| p.exists())
}

fn db_request(dir: &Path, collection: &str, op: &str) -> Request {
    Request::new(
        Target::Db { dir: dir.to_string_lossy().into_owned(), collection: collection.into() },
        op,
    )
}

#[test]
fn csv_quoted_commas_and_header_auto_expansion() {
    let dir = temp_dir("csv");
    let path = dir.join("people.csv");
    std::fs::write(&path, "name,note\n\"Doe, John\",greets\nAnn,plain\n").unwrap();
    let path_str = path.to_string_lossy().into_owned();

    // A quoted comma stays inside one cell.
    let mut find = Request::new(Target::File { path: path_str.clone() }, "find");
    find.query = parse(r#"{"name":"Doe, John"}"#);
    let rows = store::execute(&find).unwrap();
    assert_eq!(rows.as_arr().unwrap().len(), 1);

    // `$set` with a brand-new column appends it to the header on save.
    let mut update = Request::new(Target::File { path: path_str.clone() }, "update");
    update.query = parse(r#"{"name":"Ann"}"#);
    update.update = Some(parse(r#"{"$set":{"city":"Chennai"}}"#));
    store::execute(&update).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(written.lines().next().unwrap_or("<no first line>"), "name,note,city", "whole file: {:?}", written);
    assert_eq!(written.lines().nth(2).unwrap_or("<no third line>"), "Ann,plain,Chennai", "whole file: {:?}", written);

    // Output keeps the file's column order (not alphabetical).
    let mut find = Request::new(Target::File { path: path_str.clone() }, "find");
    find.query = parse(r#"{"name":"Ann"}"#);
    find.opts.out_format = Some(Format::Json);
    let outcome = store::execute_full(&find).unwrap();
    // Documents themselves are BTreeMaps, so the order travels alongside them.
    assert_eq!(outcome.order.as_deref(), Some(&["name".to_string(), "note".to_string(), "city".to_string()][..]));
    let rendered = store::render_output_ordered(
        &outcome.data,
        &find.opts,
        outcome.order.as_deref(),
    )
    .unwrap();
    assert_eq!(rendered.trim(), r#"[{"name":"Ann","note":"plain","city":"Chennai"}]"#);

    // `--out csv` follows the same order.
    find.opts.out_format = Some(Format::Csv);
    let rendered =
        store::render_output_ordered(&outcome.data, &find.opts, outcome.order.as_deref()).unwrap();
    assert_eq!(rendered, "name,note,city\nAnn,plain,Chennai\n");
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn no_header_queries_use_dollar_fields() {
    let dir = temp_dir("noheader");
    let path = dir.join("rows.csv");
    std::fs::write(&path, "Ann,42\nBob,7\n").unwrap();
    let mut find = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "find");
    find.opts.no_header = true;
    find.query = parse(r#"{"$2":{"$lt":10}}"#);
    let rows = store::execute(&find).unwrap();
    let arr = rows.as_arr().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].as_obj().unwrap()["$1"].as_str(), Some("Bob"));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn empty_delete_is_rejected_unless_allowed() {
    let dir = temp_dir("guard");
    let mut insert = db_request(&dir, "t", "insert");
    insert.docs = Some(parse(r#"[{"a":1},{"a":2}]"#));
    store::execute(&insert).unwrap();

    let mut delete = db_request(&dir, "t", "delete");
    delete.query = Val::obj();
    assert!(store::execute(&delete).is_err());

    delete.opts.allow_delete_all = true;
    let out = store::execute(&delete).unwrap();
    assert_eq!(out.as_obj().unwrap()["deletedCount"].as_i64(), Some(2));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn upsert_returning_and_distinct() {
    let dir = temp_dir("upsert");
    let mut update = db_request(&dir, "players", "update");
    update.query = parse(r#"{"player":"ann"}"#);
    update.update = Some(parse(r#"{"$set":{"best":9},"$inc":{"runs":2}}"#));
    update.opts.upsert = true;
    update.opts.returning = Some(parse(r#"["player","best","runs"]"#));
    let out = store::execute(&update).unwrap();
    let obj = out.as_obj().unwrap();
    assert_eq!(obj["upsertedCount"].as_i64(), Some(1));
    let docs = obj["documents"].as_arr().unwrap();
    assert_eq!(docs.len(), 1);
    let doc = docs[0].as_obj().unwrap();
    assert_eq!(doc["player"].as_str(), Some("ann"));
    assert_eq!(doc["best"].as_f64(), Some(9.0));
    assert_eq!(doc["runs"].as_f64(), Some(2.0));

    let mut insert = db_request(&dir, "players", "insert");
    insert.docs = Some(parse(r#"[{"player":"bob","team":"red"},{"player":"cara","team":"red"}]"#));
    store::execute(&insert).unwrap();

    let mut distinct = db_request(&dir, "players", "distinct");
    distinct.field = Some("team".into());
    let out = store::execute(&distinct).unwrap();
    assert_eq!(out.to_json(), r#"["red"]"#);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn multi_stage_aggregation() {
    let dir = temp_dir("agg");
    let path = dir.join("sales.ndjson");
    std::fs::write(
        &path,
        r#"{"region":"east","amount":10,"year":2024}
{"region":"east","amount":25,"year":2024}
{"region":"west","amount":40,"year":2024}
{"region":"east","amount":99,"year":2023}
"#,
    )
    .unwrap();
    let mut agg = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "aggregate");
    agg.pipeline = Some(parse(
        r#"[{"$match":{"year":2024}},
            {"$group":{"_id":"$region","total":{"$sum":"$amount"},"n":{"$sum":1}}},
            {"$sort":{"total":-1}},
            {"$limit":1}]"#,
    ));
    let out = store::execute(&agg).unwrap();
    let rows = out.as_arr().unwrap();
    assert_eq!(rows.len(), 1);
    let row = rows[0].as_obj().unwrap();
    assert_eq!(row["_id"].as_str(), Some("west"));
    assert_eq!(row["total"].as_f64(), Some(40.0));
    assert_eq!(row["n"].as_f64(), Some(1.0));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn database_directory_mode_lists_creates_and_drops() {
    let dir = temp_dir("db");
    let mut insert = db_request(&dir, "users", "insert");
    insert.doc = Some(parse(r#"{"name":"Ann"}"#));
    store::execute(&insert).unwrap();
    assert!(dir.join("users.ndjson").exists(), "insert auto-creates <collection>.ndjson");

    let mut insert = db_request(&dir, "orders", "insert");
    insert.doc = Some(parse(r#"{"total":5}"#));
    insert.opts.create_format = Some(Format::Json);
    store::execute(&insert).unwrap();
    assert!(dir.join("orders.json").exists());

    let listed = store::execute(&db_request(&dir, "", "collections")).unwrap();
    assert_eq!(listed.to_json(), r#"["orders","users"]"#);

    let dropped = store::execute(&db_request(&dir, "users", "drop")).unwrap();
    assert_eq!(dropped.to_json(), r#"{"dropped":true}"#);
    assert!(!dir.join("users.ndjson").exists());
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn stdio_roundtrip_handles_several_commands() {
    let dir = temp_dir("stdio");
    let db = dir.to_string_lossy().into_owned();
    let script = format!(
        concat!(
            "{{\"id\":1,\"db\":\"{db}\",\"collection\":\"c\",\"op\":\"insert\",\"docs\":[{{\"v\":1}},{{\"v\":2}}]}}\n",
            "{{\"id\":2,\"db\":\"{db}\",\"collection\":\"c\",\"op\":\"count\"}}\n",
            "{{\"id\":3,\"db\":\"{db}\",\"collection\":\"c\",\"op\":\"update\",\"query\":{{\"v\":1}},\"update\":{{\"$inc\":{{\"v\":10}}}}}}\n",
            "{{\"id\":4,\"db\":\"{db}\",\"collection\":\"c\",\"op\":\"find\",\"query\":{{\"v\":{{\"$gt\":5}}}}}}\n"
        ),
        db = db
    );

    let responses: Vec<String> = script
        .lines()
        .map(mosql_file::stdio::handle_line)
        .filter(|l| !l.is_empty())
        .collect();
    assert_eq!(responses.len(), 4);
    for (i, line) in responses.iter().enumerate() {
        let v = parse(line);
        let obj = v.as_obj().unwrap();
        assert_eq!(obj["ok"], Val::Bool(true), "command {} failed: {}", i + 1, line);
    }
    let last = parse(&responses[3]);
    let data = last.as_obj().unwrap()["data"].as_arr().unwrap();
    assert_eq!(data.len(), 1);
    let doc = data[0].as_obj().unwrap();
    assert_eq!(doc["v"].as_f64(), Some(11.0));
    assert_eq!(doc["_id"].as_str().map(str::len), Some(24));
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn binary_cli_contract_when_built() {
    let bin = match binary() {
        Some(bin) => bin,
        None => return, // library tests above cover the same ground
    };
    let dir = temp_dir("bin");
    let db = dir.join("shop");

    let ok = Command::new(&bin)
        .args(["--db", db.to_str().unwrap(), "users", "insert", r#"{"name":"Ann","age":30}"#])
        .output()
        .unwrap();
    assert!(ok.status.success());

    let listed = Command::new(&bin)
        .args(["--db", db.to_str().unwrap(), "collections"])
        .output()
        .unwrap();
    assert_eq!(String::from_utf8_lossy(&listed.stdout).trim(), r#"["users"]"#);

    let refused = Command::new(&bin)
        .args(["--db", db.to_str().unwrap(), "users", "delete", "{}"])
        .output()
        .unwrap();
    assert!(!refused.status.success(), "empty delete must exit non-zero");

    let allowed = Command::new(&bin)
        .args(["--db", db.to_str().unwrap(), "users", "delete", "{}", "--allow-delete-all"])
        .output()
        .unwrap();
    assert!(allowed.status.success());

    // Only the release artifact is bound by the budget. `cargo test` on a fresh
    // checkout produces `target/debug`, which is ~1.5 MB, so measuring whatever
    // binary happens to exist made this assertion fail for the wrong reason.
    if bin.components().any(|c| c.as_os_str() == "release") {
        let size = std::fs::metadata(&bin).map(|m| m.len()).unwrap_or(0);
        assert!(size < 300 * 1024, "binary is {} bytes (limit 300 KB)", size);
    }
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn codecs_roundtrip_all_formats() {
    let rows = vec![parse(r#"{"a":1,"b":"x"}"#), parse(r#"{"a":2,"b":"y,z"}"#)];
    let table = codec::Table { docs: rows, header: None, format: Format::Csv };
    let encoded = codec::encode(&table, &codec::WriteOpts::default());
    let decoded = codec::decode(&encoded, Format::Csv, &ReadOpts::default()).unwrap();
    assert_eq!(decoded.docs.len(), 2);
    assert_eq!(decoded.docs[1].as_obj().unwrap()["b"].as_str(), Some("y,z"));

    let table = codec::Table { docs: decoded.docs, header: None, format: Format::Ndjson };
    let encoded = codec::encode(&table, &codec::WriteOpts::default());
    let decoded = codec::decode(&encoded, Format::Ndjson, &ReadOpts::default()).unwrap();
    assert_eq!(decoded.docs.len(), 2);

    let table = codec::Table { docs: decoded.docs, header: None, format: Format::Json };
    let encoded = codec::encode(&table, &codec::WriteOpts::default());
    assert!(encoded.starts_with(b"[\n"));
    let decoded = codec::decode(&encoded, Format::Json, &ReadOpts::default()).unwrap();
    assert_eq!(decoded.docs.len(), 2);
}

#[test]
fn dry_run_never_touches_disk() {
    let dir = temp_dir("dry");
    let path = dir.join("d.ndjson");
    std::fs::write(&path, "{\"_id\":\"1\",\"v\":1}\n").unwrap();
    let before = std::fs::read_to_string(&path).unwrap();
    let mut delete = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "delete");
    delete.query = parse(r#"{"_id":"1"}"#);
    delete.opts.dry_run = true;
    let out = store::execute(&delete).unwrap();
    assert_eq!(out.as_obj().unwrap()["deletedCount"].as_i64(), Some(1));
    assert_eq!(std::fs::read_to_string(&path).unwrap(), before);
    let _ = std::fs::remove_dir_all(&dir);
}

#[test]
fn regex_operator_and_expr_field_compare() {
    let docs = vec![parse(r#"{"name":"Ann","spent":120,"budget":100}"#)];
    let query =
        parse(r#"{"$and":[{"name":{"$regex":"^an","$options":"i"}},{"$expr":{"$gt":["$spent","$budget"]}}]}"#);
    let matched: Vec<_> = docs.into_iter().filter(|d| engine::matches(d, &query).unwrap()).collect();
    assert_eq!(matched.len(), 1);
}
