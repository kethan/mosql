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

/// The scan stops early once `skip + limit` documents have *matched*, so the
/// stop has to be provably answer-preserving, and it has to count the right
/// thing. It is not an optimisation detail: getting it wrong changes the
/// answer, not just the speed.
///
/// History, because both failure modes are easy to reintroduce:
///   * `skip + limit + 1` as a *scan* bound: find-one kept reading the whole
///     file after its only match, waiting for a second one to fill the slot.
///     Correct answers, ~4000x the work.
///   * `skip + limit` as a *scan* bound: the bound counts rows *scanned*, so
///     `find {filter} --limit 3` stopped after three rows of the file and
///     returned however many of them matched -- two, in the case below. The
///     older +1 had hidden this on short fixtures.
///
/// The stop now lives in the callback, which is the only place the matched
/// count is known.
#[test]
fn limit_and_skip_return_the_same_rows_with_early_stop() {
    let dir = temp_dir("earlystop");
    let path = dir.join("rows.csv");
    // 30 rows, ids unique so a filter matches exactly once.
    let mut body = String::from("id,v\n");
    for i in 0..30 {
        body.push_str(&format!("{},{}\n", i, i * 2));
    }
    std::fs::write(&path, &body).unwrap();
    let target = Target::File { path: path.to_string_lossy().into_owned() };

    let run = |op: &str, query: &str, limit: Option<i64>, skip: Option<i64>| {
        let mut req = Request::new(target.clone(), op);
        req.query = parse(query);
        req.opts.limit = limit;
        req.opts.skip = skip;
        store::execute(&req).unwrap()
    };

    for skip in 0..5i64 {
        for limit in 0..5i64 {
            // A match on every row: the cap has to cut a list that continues.
            let got = run("find", "{}", Some(limit), Some(skip));
            let arr = got.as_arr().unwrap();
            let want: Vec<i64> = (skip..skip + limit).collect();
            let ids: Vec<i64> = arr
                .iter()
                .map(|d| d.as_obj().unwrap()["id"].as_i64().unwrap())
                .collect();
            assert_eq!(ids, want, "skip={} limit={}", skip, limit);

            // A filter with a single match: this is the find-one shape that
            // used to scan to EOF for a second match that did not exist.
            let one = run("find-one", r#"{"id":7}"#, None, None);
            assert_eq!(one.as_obj().unwrap()["v"].as_i64(), Some(14));
        }
    }

    // Selective filter + limit: the scan bound must count matches, not rows.
    // Half the rows match, so a `skip + limit` bound on *scanned* rows stops
    // after too few matches and returns a short page.
    let page = run("find", r#"{"v":{"$lt":10}}"#, Some(3), None);
    let ids: Vec<i64> = page
        .as_arr()
        .unwrap()
        .iter()
        .map(|d| d.as_obj().unwrap()["id"].as_i64().unwrap())
        .collect();
    // v = 2*id, so v < 10 is ids 0..=4 -- five matches for a limit of three.
    assert_eq!(ids, vec![0, 1, 2]);

    // count --limit N reports min(matches, N), and must stop scanning once N
    // matches are in hand. The arm used to be empty, so a limited count read to
    // EOF while a limited find stopped early.
    let limited = run("count", r#"{"v":{"$lt":10}}"#, Some(3), None);
    assert_eq!(limited.as_i64(), Some(3), "count --limit 3 over five matches");
    let unlim = run("count", r#"{"v":{"$lt":10}}"#, None, None);
    assert_eq!(unlim.as_i64(), Some(5), "count without a limit sees all five");

    // A filter that skips the first row: `v` is `2 * id`, so `{"$gt":0}`
    // excludes `id:0` and the first two *matches* are ids 1 and 2. Skipping two
    // matches therefore starts at id 3 -- skip counts matches, not file rows.
    let many = run("find", r#"{"v":{"$gt":0}}"#, Some(3), Some(2));
    let ids: Vec<i64> = many
        .as_arr()
        .unwrap()
        .iter()
        .map(|d| d.as_obj().unwrap()["id"].as_i64().unwrap())
        .collect();
    assert_eq!(ids, vec![3, 4, 5]);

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

    // `schema` end to end: a table by default, JSON when asked, and the
    // numbers in it are checked rather than just "it ran".
    std::fs::write(
        dir.join("logs.ndjson"),
        "{\"level\":\"info\",\"ms\":3}\n{\"level\":\"warn\",\"ms\":11}\n{\"level\":\"info\",\"ms\":7}\n",
    )
    .unwrap();
    let table = Command::new(&bin)
        .args([dir.join("logs.ndjson").to_str().unwrap(), "schema"])
        .output()
        .unwrap();
    assert!(table.status.success());
    let out = String::from_utf8_lossy(&table.stdout);
    assert!(out.contains("3 rows"), "row count missing: {out}");
    assert!(out.contains("level"), "field missing: {out}");
    assert!(out.contains("always"), "presence column missing: {out}");
    // 3 .. 11 is the range of `ms`; a wrong range here means wrong min/max.
    assert!(out.contains("3 … 11"), "numeric range wrong: {out}");
    assert!(out.contains("\"info\" | \"warn\""), "distinct values wrong: {out}");

    let as_json = Command::new(&bin)
        .args([dir.join("logs.ndjson").to_str().unwrap(), "schema", "--out", "json"])
        .output()
        .unwrap();
    assert!(as_json.status.success());
    let v = parse(&String::from_utf8_lossy(&as_json.stdout));
    let obj = v.as_obj().expect("--out json must emit an object");
    assert_eq!(obj["rows"], Val::Num(3.0));
    assert_eq!(obj["sampled"], Val::Bool(false));

    // Only the release artifact is bound by the budget. `cargo test` on a fresh
    // checkout produces `target/debug`, which is ~1.5 MB, so measuring whatever
    // binary happens to exist made this assertion fail for the wrong reason.
    if bin.components().any(|c| c.as_os_str() == "release") {
        let size = std::fs::metadata(&bin).map(|m| m.len()).unwrap_or(0);
        assert!(size < 350_000, "binary is {} bytes (limit 350 KB)", size);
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

// ---------------------------------------------------------------------------
// One matrix, every format
//
// The format-specific tests elsewhere each prove one codec in isolation. These
// drive the *same* operations through all five formats, because the bugs that
// reach users are the ones where a format behaves differently from its peers
// -- quoting, type coercion, header handling -- not where it fails outright.
// ---------------------------------------------------------------------------

/// Every format the CLI accepts, with a seed document set and the file name to
/// write it under. TXT is included but only in the tests that can round-trip
/// it, since its one-line-one-record model cannot represent arbitrary fields.
const ALL_FORMATS: &[(&str, Format)] = &[
    ("ndjson", Format::Ndjson),
    ("jsonl", Format::Ndjson),
    ("json", Format::Json),
    ("csv", Format::Csv),
    ("tsv", Format::Tsv),
    ("txt", Format::Txt),
    ("yaml", Format::Yaml),
    ("toon", Format::Toon),
];

/// The formats that carry field *names*, so `{"city": "Paris"}` means the same
/// thing on every one of them.
///
/// TXT is excluded: it is positional (`$0` raw line, `$1`, `$2`, ...), so a
/// named-field query has nothing to match. TXT is covered on its own terms
/// below, and its write path is guarded in `codec::save_atomic`.
const NAMED_FORMATS: &[(&str, Format)] = &[
    ("ndjson", Format::Ndjson),
    ("jsonl", Format::Ndjson),
    ("json", Format::Json),
    ("csv", Format::Csv),
    ("tsv", Format::Tsv),
    ("toon", Format::Toon),
];

fn seed() -> Vec<Val> {
    vec![
        parse(r#"{"name":"Ann","city":"Paris","age":30}"#),
        parse(r#"{"name":"Bob","city":"London","age":15}"#),
        parse(r#"{"name":"Cleo","city":"Paris","age":41}"#),
    ]
}

/// Write a collection in `format` and find it again, through the store layer.
#[test]
fn every_format_can_be_written_and_read_back() {
    for &(ext, fmt) in NAMED_FORMATS {
        let dir = temp_dir(&format!("matrix-roundtrip-{ext}"));
        let path = dir.join(format!("people.{ext}"));
        let docs = seed();
        let table = codec::Table { docs, header: None, format: fmt };
        let bytes = codec::encode(&table, &codec::WriteOpts::default());
        mosql_file::sys::write_file(&path.to_string_lossy(), &bytes).unwrap();

        let back = codec::load_file(&path.to_string_lossy(), &ReadOpts::default()).unwrap();
        assert_eq!(back.docs.len(), 3, "{ext} lost rows on round-trip");
        assert_eq!(back.docs[0].as_obj().unwrap()["name"].as_str(), Some("Ann"), "{ext} lost a field value");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The same filter, run through every format, must select the same rows.
#[test]
fn every_format_answers_the_same_filter() {
    for &(ext, fmt) in NAMED_FORMATS {
        let dir = temp_dir(&format!("matrix-filter-{ext}"));
        let path = dir.join(format!("people.{ext}"));
        let table = codec::Table { docs: seed(), header: None, format: fmt };
        mosql_file::sys::write_file(
            &path.to_string_lossy(),
            &codec::encode(&table, &codec::WriteOpts::default()),
        )
        .unwrap();

        let mut req = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "find");
        req.query = parse(r#"{"city":"Paris"}"#);
        let rows = store::execute(&req).unwrap();
        assert_eq!(rows.as_arr().unwrap().len(), 2, "{ext}: city filter selected the wrong rows");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// Numeric comparison must not be string comparison. A format that leaves
/// numbers as text silently sorts and compares wrong, and CSV/TXT are the
/// formats most likely to do it.
#[test]
fn every_format_compares_numbers_not_strings() {
    for &(ext, fmt) in NAMED_FORMATS {
        let dir = temp_dir(&format!("matrix-numeric-{ext}"));
        let path = dir.join(format!("people.{ext}"));
        let table = codec::Table { docs: seed(), header: None, format: fmt };
        mosql_file::sys::write_file(
            &path.to_string_lossy(),
            &codec::encode(&table, &codec::WriteOpts::default()),
        )
        .unwrap();

        // Nought to 100: if "30" were compared as text, "15" < "30" still
        // holds, so use a query that separates text order from number order.
        let mut req = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "find");
        req.query = parse(r#"{"age":{"$gt":9}}"#);
        let rows = store::execute(&req).unwrap();
        // Text comparison would match "15" but not "9" vs 15 confusion; number
        // comparison matches all three, none of which is a single digit.
        assert_eq!(rows.as_arr().unwrap().len(), 3, "{ext}: $gt compared text, not numbers");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// TXT
//
// TXT is the one format with no field names: each line is a raw string (`$0`)
// plus its split cells (`$1`, `$2`, ...). It therefore cannot take part in the
// named-field matrix above, but it must still be covered on its own terms --
// it is a documented format (`is_flat`) and the only one whose rows can be
// edited in place without a header.
// ---------------------------------------------------------------------------

/// Which formats inject `_id` on insert is part of the contract, and it used
/// to be declared in two places that disagreed: `Format::auto_id_default()`
/// claimed txt does, while `store::auto_id_enabled` (the code that runs) said
/// it does not. The stray definition is gone; this pins the behaviour.
#[test]
fn auto_id_is_injected_only_for_document_formats() {
    let cases: &[(&str, &str, Format, bool)] = &[
        // document formats always carry _id
        ("a", r#"[{"name":"Ann"}]"#, Format::Ndjson, true),
        ("b", r#"[{"name":"Ann"}]"#, Format::Json, true),
        // tabular formats only when the file declares an _id column
        ("c", "", Format::Csv, false),
        ("d", "", Format::Tsv, false),
        // txt is positional: there is no field to put an _id in
        ("e", "", Format::Txt, false),
        // toon is a document format like json
        ("f", "id: 1\n", Format::Toon, true),
    ];
    for &(tag, body, format, expect_id) in cases {
        let dir = temp_dir(&format!("auto-id-{tag}"));
        let path = dir.join(format!("t.{}", format.extension()));
        std::fs::write(&path, body).unwrap();
        let mut insert = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "insert");
        // Positional fields keep the txt write guard from rejecting the insert.
        insert.doc = Some(match format {
            Format::Ndjson | Format::Json | Format::Toon => parse(r#"{"name":"Ann"}"#),
            _ => parse(r#"{"$1":"Ann"}"#),
        });
        insert.opts.returning = Some(Val::str("*"));
        let out = store::execute(&insert).unwrap();
        let doc = out.as_obj().unwrap()["documents"].as_arr().unwrap()[0].clone();
        let has_id = doc.as_obj().unwrap().get("_id").is_some();
        assert_eq!(has_id, expect_id, "{:?} injected _id = {}", format, has_id);
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// A TXT file survives a mutate-and-persist cycle.
///
/// This is the case the format exists for, and the one a header-based writer
/// breaks: the row is re-emitted from `$0` verbatim, so a value containing the
/// default single-space delimiter still comes back byte-identical.
#[test]
fn txt_survives_a_mutate_and_persist_cycle() {
    let dir = temp_dir("txt-mutate");
    let path = dir.join("notes.txt");
    std::fs::write(&path, "alice 30 admin\nbob 41 ops\n").unwrap();
    let path_str = path.to_string_lossy().into_owned();

    // `$2` is the age cell; `>= 40` must match only the second row.
    let mut find = Request::new(Target::File { path: path_str.clone() }, "find");
    find.query = parse(r#"{"$2":{"$gte":40}}"#);
    let rows = store::execute(&find).unwrap();
    assert_eq!(rows.as_arr().unwrap().len(), 1);
    assert_eq!(rows.as_arr().unwrap()[0].as_obj().unwrap()["$1"].as_str(), Some("bob"));

    // Delete the first row through the store and confirm the file is rewritten
    // with the surviving line intact -- not blanked, and not re-headered.
    let mut delete = Request::new(Target::File { path: path_str.clone() }, "delete");
    delete.query = parse(r#"{"$1":"alice"}"#);
    store::execute(&delete).unwrap();
    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(written, "bob 41 ops\n", "txt rewrite lost or reshaped the row: {:?}", written);

    // And it still reads back as one row.
    let mut find = Request::new(Target::File { path: path_str }, "find");
    find.query = parse("{}");
    assert_eq!(store::execute(&find).unwrap().as_arr().unwrap().len(), 1);
    let _ = std::fs::remove_dir_all(&dir);
}

/// `$set` on a positional cell must be persisted.
///
/// `$0` (raw line) and `$1..$n` (cells) are two views of one row. Before this,
/// `encode_txt` emitted `$0` whenever it was present and ignored the cells, so
/// an update reported `modifiedCount: 1` and wrote the old line straight back.
#[test]
fn txt_update_of_a_cell_is_persisted() {
    let dir = temp_dir("txt-set");
    let path = dir.join("log.txt");
    std::fs::write(&path, "2026-12-05 ERROR 503 /api/checkout\n2026-12-05 INFO 200 /api/health\n").unwrap();
    let path_str = path.to_string_lossy().into_owned();

    let mut update = Request::new(Target::File { path: path_str.clone() }, "update");
    update.query = parse(r#"{"$2":"ERROR"}"#);
    update.update = Some(parse(r#"{"$set":{"$2":"ACK"}}"#));
    store::execute(&update).unwrap();

    let written = std::fs::read_to_string(&path).unwrap();
    assert_eq!(
        written,
        "2026-12-05 ACK 503 /api/checkout\n2026-12-05 INFO 200 /api/health\n",
        "the $set did not reach the file"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Positional columns are reachable from aggregation expressions via `$$n`.
///
/// A single `$` in an expression means "field reference", and it is stripped
/// before the lookup -- `"$3"` becomes the path `3`, which is not a key. TXT
/// keys are literally `"$3"`, so `"$$3"` escapes the dollar and addresses it.
#[test]
fn txt_positional_columns_work_in_aggregation() {
    let dir = temp_dir("txt-agg");
    let path = dir.join("log.txt");
    std::fs::write(&path, "2026-12-05 ERROR 503 /api/checkout\n2026-12-05 ERROR 500 /api/orders\n2026-12-05 INFO 200 /api/health\n").unwrap();
    let path_str = path.to_string_lossy().into_owned();

    // Group by the status-code column.
    let mut agg = Request::new(Target::File { path: path_str.clone() }, "aggregate");
    agg.pipeline = Some(parse(r#"[{"$group":{"_id":"$$3","count":{"$count":1}}},{"$sort":{"_id":1}}]"#));
    let rows = store::execute(&agg).unwrap();
    let arr = rows.as_arr().unwrap();
    // Three distinct codes (503, 500, 200): a single "$3" would strip to the
    // path "3" and collapse all three rows into one null group.
    assert_eq!(arr.len(), 3, "$$ is required to address a positional column: {arr:?}");
    let ids: Vec<f64> = arr.iter().map(|r| r.as_obj().unwrap()["_id"].as_f64().unwrap()).collect();
    assert_eq!(ids, vec![200.0, 500.0, 503.0], "grouped by the status column, ascending");

    // `$$1` addresses the date column, the same on all three rows.
    let mut agg = Request::new(Target::File { path: path_str }, "aggregate");
    agg.pipeline = Some(parse(r#"[{"$group":{"_id":"$$1","rows":{"$count":1}}}]"#));
    let rows = store::execute(&agg).unwrap();
    let arr = rows.as_arr().unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0].as_obj().unwrap()["rows"].as_i64(), Some(3));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Writing named fields to a `.txt` target is refused, not silently blanked.
///
/// `encode_txt` can only re-emit rows it decoded itself (positional keys). A
/// document keyed by ordinary names encodes to an empty line, and the reader
/// skips empty lines -- so before this guard existed, inserting into a `.txt`
/// collection destroyed it and still reported success.
#[test]
fn txt_write_rejects_named_fields_instead_of_blanking_the_file() {
    let dir = temp_dir("txt-guard");
    let path = dir.join("people.txt");
    let path_str = path.to_string_lossy().into_owned();
    std::fs::write(&path, "alice 30\n").unwrap();

    let mut insert = Request::new(Target::File { path: path_str.clone() }, "insert");
    insert.doc = Some(parse(r#"{"name":"bob","age":41}"#));
    let err = store::execute(&insert).expect_err("named fields must not be written to .txt");
    assert!(
        err.contains("positional") || err.contains("named fields"),
        "the error must explain why, got: {err}"
    );

    // The original file is untouched: a refused write must not have truncated it.
    assert_eq!(
        std::fs::read_to_string(&path).unwrap(),
        "alice 30\n",
        "a rejected write must leave the file as it was"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// The positional round-trip that the named-field matrix cannot express: a TXT
/// table encoded from its own decode is byte-stable.
#[test]
fn txt_round_trips_positionally() {
    let body = "alice 30 admin\nbob 41 ops\n";
    let table = codec::decode(body.as_bytes(), Format::Txt, &ReadOpts::default()).unwrap();
    let out = codec::encode(&table, &codec::WriteOpts::default());
    assert_eq!(String::from_utf8(out).unwrap(), body);

    // save_atomic -- the path mutations take -- accepts the same table.
    let dir = temp_dir("txt-roundtrip");
    let path = dir.join("rows.txt");
    let path_str = path.to_string_lossy().into_owned();
    codec::save_atomic(&path_str, &table, &codec::WriteOpts::default()).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), body);
    let _ = std::fs::remove_dir_all(&dir);
}

/// A field containing the delimiter must survive. This is where CSV/TXT
/// writers usually break, and it is format-specific by nature.
#[test]
fn every_format_survives_its_own_delimiter_in_a_value() {
    let cases: &[(&str, Format, &str)] = &[
        ("csv", Format::Csv, "a,b"),
        ("tsv", Format::Tsv, "a\tb"),
        ("ndjson", Format::Ndjson, "a,b"),
        ("json", Format::Json, "a,b"),
        ("toon", Format::Toon, "a,b"),
    ];
    for &(ext, fmt, tricky) in cases {
        let dir = temp_dir(&format!("matrix-delim-{ext}"));
        let path = dir.join(format!("tricky.{ext}"));
        let docs = vec![parse(&format!(r#"{{"id":1,"text":"{tricky}"}}"#))];
        let table = codec::Table { docs, header: None, format: fmt };
        mosql_file::sys::write_file(
            &path.to_string_lossy(),
            &codec::encode(&table, &codec::WriteOpts::default()),
        )
        .unwrap();
        let back = codec::load_file(&path.to_string_lossy(), &ReadOpts::default()).unwrap();
        assert_eq!(
            back.docs[0].as_obj().unwrap()["text"].as_str(),
            Some(tricky),
            "{ext} corrupted a value containing its own delimiter"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}

/// The `.jsonl` extension is an alias for ndjson. It is accepted by
/// from_extension but had no end-to-end coverage, so a regression in the alias
/// would only show up in a user's file.
#[test]
fn jsonl_extension_is_ndjson() {
    let dir = temp_dir("jsonl-alias");
    let path = dir.join("rows.jsonl");
    std::fs::write(&path, "{\"a\":1}\n{\"a\":2}\n").unwrap();
    let table = codec::load_file(&path.to_string_lossy(), &ReadOpts::default()).unwrap();
    assert_eq!(table.docs.len(), 2);
    assert_eq!(table.docs[1].as_obj().unwrap()["a"].as_f64(), Some(2.0));
    let _ = std::fs::remove_dir_all(&dir);
}

/// Extension matching must be case-insensitive: a file called ROWS.CSV is a
/// CSV file on every platform that preserves case, and on Windows the shell
/// hands through whatever the user typed.
#[test]
fn extension_matching_is_case_insensitive() {
    assert_eq!(Format::from_extension("CSV"), Some(Format::Csv));
    assert_eq!(Format::from_extension("Json"), Some(Format::Json));
    assert_eq!(Format::from_extension("NdJson"), Some(Format::Ndjson));
    assert_eq!(Format::from_extension("TXT"), Some(Format::Txt));
    assert_eq!(Format::from_extension("parquet"), None);
}

/// An empty file is not an error -- it is zero rows. Every format must agree,
/// because a collection created but never written looks exactly like this.
#[test]
fn every_format_reads_an_empty_file_as_no_rows() {
    for &(ext, fmt) in ALL_FORMATS {
        let dir = temp_dir(&format!("matrix-empty-{ext}"));
        let path = dir.join(format!("empty.{ext}"));
        std::fs::write(&path, b"").unwrap();
        // Strict on purpose: every reader returns Ok(empty) for empty input
        // (decode_json special-cases it). Tolerating an Err here would hide
        // the one thing this test exists to catch -- a format disagreeing.
        let table = codec::decode(b"", fmt, &ReadOpts::default())
            .unwrap_or_else(|e| panic!("{ext}: empty file should decode, got {e}"));
        assert_eq!(table.docs.len(), 0, "{ext}: an empty file should decode as zero rows");
        let _ = std::fs::remove_dir_all(&dir);
    }
}

// ---------------------------------------------------------------------------
// Cell coercion, and the --raw escape hatch
//
// coerce_cell() decides what a CSV/TSV/TXT cell *means*. It is the difference
// between {"age": 30} and {"age": "30"}, so a wrong answer changes every
// comparison downstream rather than producing an obvious error.
// ---------------------------------------------------------------------------

#[test]
fn cell_coercion_covers_the_documented_forms() {
    use codec::coerce_cell;
    assert_eq!(coerce_cell("30"), Val::Num(30.0));
    assert_eq!(coerce_cell("-4.5"), Val::Num(-4.5));
    assert_eq!(coerce_cell("  7  "), Val::Num(7.0), "surrounding space should not stop coercion");
    assert_eq!(coerce_cell("true"), Val::Bool(true));
    assert_eq!(coerce_cell("TRUE"), Val::Bool(true), "case-insensitive");
    assert_eq!(coerce_cell("False"), Val::Bool(false));
    assert_eq!(coerce_cell("null"), Val::Null);
    assert_eq!(coerce_cell(""), Val::Null, "an empty cell is null, not an empty string");
    assert_eq!(coerce_cell("   "), Val::Null);
    // Things that merely look numeric must stay strings.
    assert_eq!(coerce_cell("12abc"), Val::Str(String::from("12abc")));
    assert_eq!(coerce_cell("1e"), Val::Str(String::from("1e")));
    assert_eq!(coerce_cell("0x10"), Val::Str(String::from("0x10")));
    assert_eq!(coerce_cell("NaN"), Val::Str(String::from("NaN")), "not a JSON number");
    // Leading zeros ARE coerced: parse_f64() has no leading-zero rule, so a
    // zip code of 01234 becomes the number 1234 and prints back as "1234".
    // Pinned deliberately -- it is a real limitation of the cell model, and
    // --raw is the documented way to keep such columns as text.
    assert_eq!(coerce_cell("01234"), Val::Num(1234.0));
    let opts = ReadOpts { raw: true, ..ReadOpts::default() };
    let kept = codec::decode(b"zip\n01234\n", Format::Csv, &opts).unwrap();
    assert_eq!(kept.docs[0].as_obj().unwrap()["zip"].as_str(), Some("01234"), "--raw must preserve a leading zero");
}

#[test]
fn raw_keeps_every_cell_a_string() {
    let csv = b"id,age,flag\n1,30,true\n";
    let typed = codec::decode(csv, Format::Csv, &ReadOpts::default()).unwrap();
    let row = typed.docs[0].as_obj().unwrap();
    assert_eq!(row["age"].as_f64(), Some(30.0));
    assert_eq!(row["flag"].as_bool(), Some(true));

    let opts = ReadOpts { raw: true, ..ReadOpts::default() };
    let raw = codec::decode(csv, Format::Csv, &opts).unwrap();
    let row = raw.docs[0].as_obj().unwrap();
    assert_eq!(row["age"].as_str(), Some("30"), "--raw must not coerce numbers");
    assert_eq!(row["flag"].as_str(), Some("true"), "--raw must not coerce booleans");
}

/// `--raw` is an *input* option. A number produced by an update must still be
/// written as a number, or every write after a raw read degrades the file to
/// all-strings and the damage is silent.
///
/// This also pins a bug it found: `$inc` used `as_f64()`, which returns None
/// for a string, so a raw-loaded "30" was treated as absent and the column was
/// reset to `0 + 1`. A numeric string must take part in arithmetic.
#[test]
fn raw_input_does_not_make_update_results_strings() {
    let dir = temp_dir("raw-input-only");
    let path = dir.join("t.csv");
    std::fs::write(&path, "id,age\n1,30\n").unwrap();

    let mut req = Request::new(Target::File { path: path.to_string_lossy().into_owned() }, "update");
    // The read path takes raw from the request's own options.
    req.opts.raw = true;
    req.query = parse(r#"{"id":"1"}"#);
    req.update = Some(parse(r#"{"$inc":{"age":1}}"#));
    store::execute_full(&req).unwrap();

    // Re-read *typed*: the incremented value must be the number 31. Under the
    // as_f64 bug it was written as 1, because the raw cell reported as absent.
    let back = codec::load_file(&path.to_string_lossy(), &ReadOpts::default()).unwrap();
    assert_eq!(
        back.docs[0].as_obj().unwrap()["age"].as_f64(),
        Some(31.0),
        "a $inc over a raw-loaded numeric column must add to it, not reset it"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

// ---------------------------------------------------------------------------
// Failure paths: what a user sees when they point the tool at the wrong thing
// ---------------------------------------------------------------------------

/// An unsupported extension must fail loudly rather than guess a format.
/// Guessing is how a .parquet gets treated as CSV and silently mangled.
#[test]
fn unknown_extension_is_rejected_with_a_clear_message() {
    let dir = temp_dir("unknown-ext");
    let path = dir.join("data.parquet");
    std::fs::write(&path, b"whatever").unwrap();
    // No expect_err(): that needs `Table: Debug`, and the table does not
    // derive it (it holds no meaningful Debug form). Match instead.
    let err = match codec::load_file(&path.to_string_lossy(), &ReadOpts::default()) {
        Ok(_) => panic!("a .parquet must not be silently treated as CSV"),
        Err(e) => e,
    };
    assert!(
        err.contains("parquet") || err.to_lowercase().contains("unsupported") || err.to_lowercase().contains("unknown"),
        "error should name the problem, got: {err}"
    );
    let _ = std::fs::remove_dir_all(&dir);
}

/// Malformed input reports an error rather than returning partial rows that
/// look complete.
#[test]
fn malformed_json_is_an_error_not_silent_truncation() {
    let err = codec::decode(b"[{\"a\":1},", Format::Json, &ReadOpts::default());
    assert!(err.is_err(), "truncated JSON must not decode to a partial table");
}

/// Addresses and other comma-heavy values are the classic CSV trap. Quoted
/// fields must survive a full write/read cycle with the commas intact.
#[test]
fn csv_preserves_quoted_commas_and_quotes() {
    let csv = "name,address\n\"Ann\",\"1 Main St, Apt 2\"\n\"Bob\",\"He said \"\"hi\"\"\"\n";
    let table = codec::decode(csv.as_bytes(), Format::Csv, &ReadOpts::default()).unwrap();
    assert_eq!(table.docs[0].as_obj().unwrap()["address"].as_str(), Some("1 Main St, Apt 2"));
    assert_eq!(table.docs[1].as_obj().unwrap()["address"].as_str(), Some("He said \"hi\""));

    // Re-encoding and re-reading must be a fixed point.
    let out = codec::encode(&table, &codec::WriteOpts::default());
    let again = codec::decode(&out, Format::Csv, &ReadOpts::default()).unwrap();
    assert_eq!(again.docs.len(), 2);
    assert_eq!(again.docs[1].as_obj().unwrap()["address"].as_str(), Some("He said \"hi\""));
}

/// A UTF-8 BOM is what Excel writes. It must not become part of the first
/// column's name, which would make every query against that column miss.
#[test]
fn utf8_bom_is_stripped_from_the_first_header() {
    let csv = "\u{feff}id,name\n1,Ann\n";
    let table = codec::decode(csv.as_bytes(), Format::Csv, &ReadOpts::default()).unwrap();
    let row = table.docs[0].as_obj().unwrap();
    assert!(row.contains_key("id"), "BOM leaked into the first column name: {:?}", row.keys().collect::<Vec<_>>());
}

/// Range queries do not see a numeric string as a number.
///
/// Without `--raw` this never comes up: cells are coerced, so `age` is 30 and
/// `$gt: 9` compares 30 > 9. With `--raw` the column stays the string "30", and
/// `compare_cmp` requires both sides to be numbers, so the query matches
/// nothing at all.
///
/// This pins the current behaviour deliberately. "Matches nothing" is a
/// confusing answer to `$gt: 9` on a numeric column, but changing it means
/// deciding whether `--raw` should still coerce for comparison -- a product
/// decision, not a bug fix. Pinning it makes a future change visible.
#[test]
fn raw_cells_do_not_participate_in_range_comparisons() {
    let csv = b"id,age\n1,30\n2,15\n";
    let range = parse(r#"{"age":{"$gt":9}}"#);

    let typed = codec::decode(csv, Format::Csv, &ReadOpts::default()).unwrap();
    assert!(
        engine::matches(&typed.docs[0], &range).unwrap(),
        "typed: 30 should be greater than 9"
    );

    let opts = ReadOpts { raw: true, ..ReadOpts::default() };
    let raw = codec::decode(csv, Format::Csv, &opts).unwrap();
    assert_eq!(raw.docs[0].as_obj().unwrap()["age"].as_str(), Some("30"), "raw keeps the cell as text");
    assert!(
        !engine::matches(&raw.docs[0], &range).unwrap(),
        "current behaviour: a raw numeric string does not satisfy a numeric range"
    );
}


// ---------------------------------------------------------------------------
// YAML (v1): read-only input format
// ---------------------------------------------------------------------------

/// YAML is the one format mosql reads but never writes. Every mutation and
/// every `--write`/`--out` targeting YAML must refuse with a clear error and
/// leave the file byte-for-byte untouched — a partial write would corrupt the
/// collection.
#[test]
fn yaml_is_read_only() {
    let dir = temp_dir("yaml-readonly");
    let path = dir.join("data.yaml");
    let body = "---\nid: 1\nname: Ada\n---\nid: 2\nname: Bob\n";
    std::fs::write(&path, body).unwrap();
    let target = || Target::File { path: path.to_string_lossy().into_owned() };

    // Reads (queries) work.
    let mut find = Request::new(target(), "find");
    find.query = parse(r#"{"name":"Bob"}"#);
    let rows = store::execute(&find).unwrap();
    assert_eq!(rows.as_arr().unwrap().len(), 1, "yaml query should match one row");

    // insert refuses…
    let mut insert = Request::new(target(), "insert");
    insert.doc = Some(parse(r#"{"id":3,"name":"Cleo"}"#));
    let err = store::execute(&insert).unwrap_err();
    assert!(err.contains("read-only"), "insert error should say read-only: {err}");
    // …update refuses…
    let mut upd = Request::new(target(), "update");
    upd.query = parse(r#"{"id":1}"#);
    upd.update = Some(parse(r#"{"$set":{"name":"X"}}"#));
    let err = store::execute(&upd).unwrap_err();
    assert!(err.contains("read-only"), "update error should say read-only: {err}");
    // …and delete refuses.
    let mut del = Request::new(target(), "delete");
    del.query = parse(r#"{"id":1}"#);
    let err = store::execute(&del).unwrap_err();
    assert!(err.contains("read-only"), "delete error should say read-only: {err}");

    // The file is untouched by all three attempts.
    assert_eq!(std::fs::read_to_string(&path).unwrap(), body, "yaml file must not be modified");

    // The direct persist guard refuses too (the choke point all writes share).
    let table = codec::Table { docs: seed(), header: None, format: Format::Yaml };
    let err = codec::save_atomic(&path.to_string_lossy(), &table, &codec::WriteOpts::default())
        .unwrap_err();
    assert!(err.contains("read-only"), "save_atomic error should say read-only: {err}");
    assert_eq!(std::fs::read_to_string(&path).unwrap(), body, "yaml file must not be modified");
    let _ = std::fs::remove_dir_all(&dir);
}

/// YAML reads: multi-document files become rows, block/flow syntax decodes,
/// comments are stripped, and unsupported constructs fail loudly.
#[test]
fn yaml_decodes_documents_to_rows() {
    let text = "---\nid: 1\nname: Ada\ntags:\n  - a\n  - b\nnote: |\n  line1\n  line2\n# trailing comment\n---\nid: 2\nname: Bob\n";
    let table = codec::decode(text.as_bytes(), Format::Yaml, &ReadOpts::default()).unwrap();
    assert_eq!(table.docs.len(), 2, "two documents -> two rows");
    let row0 = table.docs[0].as_obj().unwrap();
    assert_eq!(row0["name"].as_str(), Some("Ada"));
    let tags = row0["tags"].as_arr().unwrap();
    assert_eq!(tags.len(), 2);
    assert_eq!(tags[1].as_str(), Some("b"));
    assert_eq!(row0["note"].as_str(), Some("line1\nline2\n"), "block scalar keeps its newlines");
    assert_eq!(table.docs[1].as_obj().unwrap()["id"].as_f64(), Some(2.0));

    // A single (document) file is one row even without `---`.
    let single = codec::decode(b"a: 1\nb: [1, 2]\n", Format::Yaml, &ReadOpts::default()).unwrap();
    assert_eq!(single.docs.len(), 1);
    assert_eq!(single.docs[0].as_obj().unwrap()["b"].as_arr().unwrap().len(), 2);

    // Anchors/aliases/tags are an explicit error with the line number.
    // `.err()` instead of `.unwrap_err()`: `Table` has no `Debug` impl.
    let err = codec::decode(b"base: &a 1\ncopy: *a\n", Format::Yaml, &ReadOpts::default())
        .err()
        .expect("anchors must be rejected");
    assert!(err.contains("anchor") || err.contains("alias"), "anchor error: {err}");

    // Tab indentation is refused with a line number, not silently accepted.
    let err = codec::decode(b"a:\n\tb: 1\n", Format::Yaml, &ReadOpts::default())
        .err()
        .expect("tab indentation must be rejected");
    assert!(err.contains("line 2"), "tab error should carry a line number: {err}");
    let _ = std::fs::remove_dir_all(&temp_dir("yaml-decode"));
}

// ---------------------------------------------------------------------------
// TOON (spec v4.4): round-trips and the official conformance fixtures
// ---------------------------------------------------------------------------

/// Encode -> decode is the identity for every array form, comments are
/// stripped on read, and numbers come back canonical.
#[test]
fn toon_roundtrips_canonically() {
    let docs = vec![
        parse(r#"{"id":1,"name":"Ada","score":1.5}"#),
        parse(r#"{"id":2,"name":"Bob","score":2}"#),
    ];
    let text = mosql_file::toon::encode_rows(&docs);
    assert_eq!(text, "[2]{id,name,score}:\n  1,Ada,1.5\n  2,Bob,2");
    let back = mosql_file::toon::decode_rows(&text).unwrap();
    assert_eq!(back, docs, "tabular round-trip must be the identity");

    // Keyed tabular (§9.5) decodes to an object keyed by the entry keys.
    let keyed = mosql_file::toon::decode_value("[2:]{age,city}:\n  alice: 30,Berlin\n  bob: 25,Oslo")
        .unwrap();
    let obj = keyed.as_obj().unwrap();
    assert_eq!(obj["alice"].as_obj().unwrap()["age"].as_f64(), Some(30.0));
    assert_eq!(obj["bob"].as_obj().unwrap()["city"].as_str(), Some("Oslo"));

    // List form and inline arrays round-trip too.
    let rows = vec![parse(r#"{"a":1,"b":[1,2]}"#), parse(r#"{"a":2,"b":[]}"#)];
    let text = mosql_file::toon::encode_rows(&rows);
    let back = mosql_file::toon::decode_rows(&text).unwrap();
    assert_eq!(back, rows, "list/inline round-trip must be the identity");

    // Full-line comments are stripped on read; canonical numbers survive.
    let v = mosql_file::toon::decode_value("# heading\nk: 1\n").unwrap();
    assert_eq!(v.as_obj().unwrap()["k"].as_f64(), Some(1.0));
    assert_eq!(mosql_file::toon::encode_value(&Val::Num(-0.0)), "0");
    assert_eq!(mosql_file::toon::encode_value(&Val::Arr(Vec::new())), "[]");
    assert_eq!(mosql_file::toon::encode_value(&Val::Obj(mosql_file::json::Obj::new())), "");
}

fn fixture_deep_eq(a: &Val, b: &Val) -> bool {
    match (a, b) {
        (Val::Obj(x), Val::Obj(y)) => {
            x.len() == y.len()
                && x.iter().all(|(k, v)| y.get(k).map(|w| fixture_deep_eq(v, w)).unwrap_or(false))
        }
        (Val::Arr(x), Val::Arr(y)) => {
            x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| fixture_deep_eq(p, q))
        }
        (x, y) => x == y,
    }
}

/// Skip cases that exercise non-default spec options (the mosql codec hard-
/// codes indentSize 2, strict, and the comma document delimiter).
fn fixture_skipped(t: &Val) -> bool {
    let Some(obj) = t.as_obj() else { return false };
    let Some(opts) = obj.get("options").and_then(|o| o.as_obj()) else { return false };
    if let Some(v) = opts.get("indentSize") {
        if v.as_f64() != Some(2.0) {
            return true;
        }
    }
    if let Some(v) = opts.get("strict") {
        if v.as_bool() != Some(true) {
            return true;
        }
    }
    if let Some(v) = opts.get("delimiter") {
        if v.as_str() != Some(",") {
            return true;
        }
    }
    false
}

/// Drive the vendored official TOON conformance suite (23 files from
/// `toon-format/spec`, MIT). Decode cases assert values or errors; encode
/// cases assert the exact canonical text.
#[test]
fn toon_official_conformance_fixtures() {
    use mosql_file::toon;
    let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/toon");
    let mut checked = 0usize;
    let mut skipped = 0usize;
    // Collect instead of asserting on the first mismatch: one CI round then
    // shows every failing case (the job log is not readable remotely).
    let mut failures: Vec<String> = Vec::new();
    let note = |tag: String, msg: String, failures: &mut Vec<String>| {
        if failures.len() < 40 {
            failures.push(format!("{tag}: {msg}"));
        }
    };

    let mut decode_files: Vec<PathBuf> = std::fs::read_dir(base.join("decode"))
        .expect("vendored decode fixtures")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    decode_files.sort();
    assert!(decode_files.len() >= 10, "decode fixtures missing");
    for f in decode_files {
        let file_tag = String::from(f.file_name().unwrap().to_str().unwrap());
        let spec = json::parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let tests = spec.as_obj().unwrap().get("tests").unwrap().as_arr().unwrap().clone();
        for t in &tests {
            let name = t.as_obj().unwrap().get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let tag = format!("decode/{file_tag}::{name}");
            if fixture_skipped(t) {
                skipped += 1;
                continue;
            }
            let input = t.as_obj().unwrap().get("input").and_then(|v| v.as_str()).unwrap_or("");
            let should_err = t
                .as_obj()
                .unwrap()
                .get("shouldError")
                .and_then(|v| v.as_bool())
                .unwrap_or(false);
            let result = toon::decode_value(input);
            if should_err {
                if result.is_ok() {
                    note(tag, String::from("expected an error, got ok"), &mut failures);
                }
            } else {
                match result {
                    Ok(got) => {
                        let expected =
                            t.as_obj().unwrap().get("expected").cloned().unwrap_or(Val::Null);
                        if !fixture_deep_eq(&got, &expected) {
                            let msg = format!(
                                "got {} expected {}",
                                json::serialize(&got),
                                json::serialize(&expected)
                            );
                            note(tag, msg, &mut failures);
                        }
                    }
                    Err(e) => note(tag, e, &mut failures),
                }
            }
            checked += 1;
        }
    }

    let mut encode_files: Vec<PathBuf> = std::fs::read_dir(base.join("encode"))
        .expect("vendored encode fixtures")
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("json"))
        .collect();
    encode_files.sort();
    assert!(encode_files.len() >= 6, "encode fixtures missing");
    for f in encode_files {
        let file_tag = String::from(f.file_name().unwrap().to_str().unwrap());
        let spec = json::parse(&std::fs::read_to_string(&f).unwrap()).unwrap();
        let tests = spec.as_obj().unwrap().get("tests").unwrap().as_arr().unwrap().clone();
        for t in &tests {
            let name = t.as_obj().unwrap().get("name").and_then(|v| v.as_str()).unwrap_or("?");
            let tag = format!("encode/{file_tag}::{name}");
            if fixture_skipped(t) {
                skipped += 1;
                continue;
            }
            let input = t.as_obj().unwrap().get("input").cloned().unwrap_or(Val::Null);
            let expected = t
                .as_obj()
                .unwrap()
                .get("expected")
                .and_then(|v| v.as_str())
                .unwrap_or("");
            let got = toon::encode_value(&input);
            if got.trim_end_matches('\n') != expected.trim_end_matches('\n') {
                let msg = format!("got {:?} expected {:?}", got, expected);
                note(tag, msg, &mut failures);
            }
            checked += 1;
        }
    }

    assert!(
        checked > 250,
        "only {checked} fixture cases ran ({skipped} skipped) — the walk is broken"
    );
    assert!(
        failures.is_empty(),
        "{} conformance case(s) failed:\n{}",
        failures.len(),
        failures.join("\n")
    );
}
