//! `fastmongo` CLI (SPEC §7).
//!
//! ```text
//! fastmongo --file app.fdb                    interactive shell
//! fastmongo --file app.fdb -e '<cmd>'         one-liner
//! fastmongo --file app.fdb --run q.json:name  pipeline from a file
//! fastmongo --file app.fdb ingest data.ndjson --coll clicks
//! fastmongo --file app.fdb compact
//! ```
//!
//! Output is NDJSON on stdout; errors are `{"error":{...}}` on stderr, exit 2.

use fastmongo::engine::{self, Filter, Stage};
use fastmongo::json::{self, Json};
use fastmongo::store::{Db, Mode};
use fastmongo::DbError;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match run(&args) {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            report(&e);
            ExitCode::from(2)
        }
    }
}

fn report(e: &DbError) {
    let kind = match e {
        DbError::Io(_) => "io",
        DbError::Corrupt(_) => "corrupt",
        DbError::DatabaseLocked { .. } => "locked",
        DbError::DuplicateId(_) => "duplicate_id",
        DbError::NotFound(_) => "not_found",
        DbError::InvalidFilter(_) => "invalid_filter",
        DbError::UnsupportedPipeline(_) => "unsupported_pipeline",
        DbError::UnsupportedField(_) => "unsupported_field",
        DbError::TypeConflict { .. } => "type_conflict",
    };
    let mut s = String::from("{\"error\":{\"kind\":\"");
    s.push_str(kind);
    s.push_str("\",\"message\":");
    json::write_json(&Json::Str(e.to_string()), &mut s);
    s.push_str("}}");
    eprintln!("{}", s);
}

struct Args {
    file: Option<PathBuf>,
    expr: Option<String>,
    run: Option<String>,
    rest: Vec<String>,
}

fn parse_args(args: &[String]) -> Result<Args, DbError> {
    let mut a = Args { file: None, expr: None, run: None, rest: Vec::new() };
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        match arg.as_str() {
            "--file" | "-f" => {
                i += 1;
                a.file = args.get(i).map(PathBuf::from);
            }
            "-e" | "--exec" => {
                i += 1;
                a.expr = args.get(i).cloned();
            }
            "--run" => {
                i += 1;
                a.run = args.get(i).cloned();
            }
            other => a.rest.push(other.to_string()),
        }
        i += 1;
    }
    if a.file.is_none() {
        return Err(DbError::InvalidFilter(
            "usage: fastmongo --file <db> [-e <cmd> | --run file.json:name | ingest <ndjson> --coll <c> | compact]"
                .into(),
        ));
    }
    Ok(a)
}

fn run(args: &[String]) -> Result<(), DbError> {
    // `--version` / `--help` must work without `--file`: a user asking what
    // this binary is should not have to name a database first.
    if args.iter().any(|a| a == "--version" || a == "-V") {
        println!("fastmongo {}", env!("CARGO_PKG_VERSION"));
        return Ok(());
    }
    if args.iter().any(|a| a == "--help" || a == "-h") {
        print!("{}", USAGE);
        return Ok(());
    }
    let a = parse_args(args)?;
    let path = match a.file.as_ref() {
        Some(p) => p.clone(),
        None => return Err(DbError::InvalidFilter("--file is required".into())),
    };
    match a.rest.first().map(String::as_str) {
        // `compact` is the only command that needs no shell.
        Some("compact") => {
            let mut db = Db::open(&path, Mode::ReadWrite)?;
            let stats = db.compact()?;
            let line = format!(
                "{{\"compacted\":true,\"bytes\":{},\"live_rows\":{},\"collections\":{}}}",
                stats.bytes, stats.live_rows, stats.collections
            );
            println!("{}", line);
            Ok(())
        }
        Some("ingest") => {
            let file = a
                .rest
                .get(1)
                .ok_or_else(|| DbError::InvalidFilter("ingest needs a file".into()))?;
            let coll = flag(&a.rest, "--coll").unwrap_or_else(|| "docs".to_string());
            let bytes = std::fs::read(file)?;
            let mut db = Db::open(&path, Mode::ReadWrite)?;
            let stats = db.ingest(&coll, &bytes)?;
            println!(
                "{{\"ingested\":{},\"errors\":{},\"frames\":{}}}",
                stats.docs, stats.errors, stats.frames
            );
            Ok(())
        }
        _ => {
            if let Some(cmd) = a.expr {
                let mut db = Db::open(&path, Mode::ReadWrite)?;
                exec(&mut db, &cmd)
            } else if let Some(spec) = a.run {
                let mut db = Db::open(&path, Mode::ReadWrite)?;
                exec_file(&mut db, &spec)
            } else {
                let mut db = Db::open(&path, Mode::ReadWrite)?;
                shell(&mut db)
            }
        }
    }
}

fn flag(args: &[String], name: &str) -> Option<String> {
    args.iter().position(|a| a == name).and_then(|i| args.get(i + 1)).cloned()
}

/// Split a command line into at most `n` fields, ignoring spaces that are
/// inside JSON strings or nested braces/brackets.
///
/// A plain `splitn(4, ' ')` truncates any argument containing a space, so
/// `insert users {"name":"Ann Lee"}` used to parse the argument as
/// `{"name":"Ann` and fail with a confusing JSON error. The shell has already
/// done its own quoting by the time a line arrives here, so this only needs to
/// respect JSON's own quoting.
fn split_args(line: &str, n: usize) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut in_str = false;
    let mut escaped = false;
    for ch in line.chars() {
        if in_str {
            cur.push(ch);
            if escaped {
                escaped = false;
            } else if ch == '\\' {
                escaped = true;
            } else if ch == '"' {
                in_str = false;
            }
            continue;
        }
        match ch {
            '"' => {
                in_str = true;
                cur.push(ch);
            }
            '{' | '[' => {
                depth += 1;
                cur.push(ch);
            }
            '}' | ']' => {
                depth -= 1;
                cur.push(ch);
            }
            // Spaces inside the final field are content: that field holds the
            // whole rest of the line, so `insert t {"a": 1}` keeps its space.
            ' ' if depth == 0 && out.len() + 1 >= n => cur.push(ch),
            ' ' if depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    let trimmed = cur.trim_matches(' ').to_string();
    if !trimmed.is_empty() {
        out.push(trimmed);
    }
    out
}

// Raw string: the help text contains dollar operators and double quotes in
// its examples. Escaping both inside a normal literal is how an invalid
// character escape got in here and failed to compile.
const USAGE: &str = r#"fastmongo -- embedded, crash-safe, single-file document database

USAGE:
  fastmongo --file <db.fdb> -e '<command>'     run one command
  fastmongo --file <db.fdb>                    interactive shell
  fastmongo --file <db.fdb> <command> ...      compact | ingest | stats

COMMANDS (shell and -e):
  insert <coll> <doc>              insert one document (JSON)
  find <coll> <filter>             print matching documents
  count <coll> <filter>            print the match count
  aggregate <coll> <pipeline>      $match / $group / $unwind / $lookup / $sort / $limit
  updateOne <coll> <filter> <upd>  $set one document
  deleteOne <coll> <filter>        delete one document
  createIndex <coll> <field>       build an equality index and persist it
  dropIndex <coll> <field>         remove an index
  indexes <coll>                   list indexed fields
  compact                          rewrite the snapshot, drop tombstones
  stats                            collection and WAL counters

EXAMPLES:
  fastmongo --file app.fdb -e 'insert users {"_id":1,"city":"Pune"}'
  fastmongo --file app.fdb -e 'createIndex users city'
  fastmongo --file app.fdb -e 'find users {"city":"Pune"}'

Indexes are equality indexes on one top-level field. The definition is stored
in the file; the index itself is rebuilt from the columns on open.
"#;

/// Best-of-`reps` wall time in ms for a closure returning a count.
fn best_ms<F: FnMut() -> usize>(reps: usize, mut f: F) -> f64 {
    let mut best = f64::MAX;
    for _ in 0..reps {
        let t = std::time::Instant::now();
        let n = f();
        std::hint::black_box(n);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        if ms < best {
            best = ms;
        }
    }
    best
}

/// Same, also returning the count from the fastest run.
fn best_ms_n<F: FnMut() -> usize>(reps: usize, mut f: F) -> (f64, usize) {
    let mut best = f64::MAX;
    let mut n_best = 0;
    for _ in 0..reps {
        let t = std::time::Instant::now();
        let n = f();
        std::hint::black_box(n);
        let ms = t.elapsed().as_secs_f64() * 1000.0;
        if ms < best {
            best = ms;
            n_best = n;
        }
    }
    (best, n_best)
}

fn ratio(scan: f64, indexed: f64) -> f64 {
    if indexed > 0.0 {
        scan / indexed
    } else {
        0.0
    }
}

/// A row index in the middle of the corpus, for picking a probe value that
/// exists without compiling a filter per row.
fn c_live_mid(rows: usize) -> usize {
    rows / 2
}

/// One command: `find <coll> <filter-json>`, `aggregate <coll> <pipeline>`,
/// `insert <coll> <doc>`, `updateOne ...`, `deleteOne ...`, `createIndex
/// <coll> <field>`, `dropIndex`, `indexes`, `compact`, `stats`.
fn exec(db: &mut Db, line: &str) -> Result<(), DbError> {
    let parts = split_args(line, 4);
    let cmd = parts.first().map(String::as_str).unwrap_or("");
    let coll = parts.get(1).map(String::as_str).unwrap_or("");
    let arg = parts.get(2).map(String::as_str).unwrap_or("");
    let rest = parts.get(3).map(String::as_str).unwrap_or("");
    match cmd {
        "" => Ok(()),
        // In-process timings: open once, then query N times. This is the
        // number that describes the engine; the per-query CLI figures include
        // process start plus full snapshot decode every time.
        "bench" => {
            let reps = rest.split_whitespace().next().and_then(|v| v.parse().ok()).unwrap_or(5usize);
            let f = engine::compile_filter(&json::parse(br#"{"city":"Pune"}"#)?)?;
            let all = engine::compile_filter(&json::parse(b"{}")?)?;
            // Existence check only: no borrow is held, because `create_index`
            // below needs `&mut db`.
            if db.coll(coll).is_none() {
                return Ok(());
            }
            let live_rows = db.coll(coll).map_or(0, |c| c.live);
            let mut best = f64::MAX;
            for _ in 0..reps {
                let Some(c) = db.coll(coll) else { break };
                let t = std::time::Instant::now();
                let n = engine::rows(c, &f).count();
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                std::hint::black_box(n);
                if ms < best {
                    best = ms;
                }
            }
            println!("{{\"count_pune_ms\":{:.3},\"rows\":{}}}", best, live_rows);
            let mut best = f64::MAX;
            for _ in 0..reps {
                let Some(c) = db.coll(coll) else { break };
                let t = std::time::Instant::now();
                let n = engine::rows(c, &all).count();
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                std::hint::black_box(n);
                if ms < best {
                    best = ms;
                }
            }
            println!("{{\"count_all_ms\":{:.3}}}", best);


            let mut best = f64::MAX;
            let mut rows_out = 0usize;
            for _ in 0..reps {
                let Some(c) = db.coll(coll) else { break };
                let t = std::time::Instant::now();
                let n = engine::find(c, &f).count();
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                std::hint::black_box(n);
                rows_out = n;
                if ms < best {
                    best = ms;
                }
            }
            println!("{{\"find_all_ms\":{:.3},\"rows\":{}}}", best, rows_out);

            let pipe = engine::compile_pipeline(&json::parse(
                br#"[{"$match":{"city":"Pune"}},{"$group":{"_id":"$city","n":{"$sum":1}}}]"#,
            )?)?;
            let mut best = f64::MAX;
            for _ in 0..reps {
                let Some(c) = db.coll(coll) else { break };
                let t = std::time::Instant::now();
                let n = engine::aggregate_with_lookup(c, &pipe, |name| db.coll(name))?.len();
                let ms = t.elapsed().as_secs_f64() * 1000.0;
                std::hint::black_box(n);
                if ms < best {
                    best = ms;
                }
            }
            println!("{{\"aggregate_ms\":{:.3}}}", best);

            // Index vs scan, measured on THIS corpus in THIS process.
            //
            // TWO shapes, because they are different claims:
            //   point  -- `name` is unique, so exactly one row matches. This
            //             is the case ARCHITECTURE.md called ~1000x.
            //   group  -- `city` matches ~12.5% of rows. A selective index
            //             cannot help much here, and saying so is more honest
            //             than only reporting the flattering shape.
            //
            // The first version of this benchmark measured only `city` and
            // reported 1.3x against a doc claim of ~1000x. The claim was
            // about a point lookup; the benchmark was not.
            {
                // Pick a probe value that actually matches one row, rather
                // than assuming `user{rows/2}` survived compaction. If none of
                // the candidates match, the point-lookup comparison is
                // meaningless, so say so instead of timing a query that
                // returns nothing (which would look infinitely fast).
                let mid = c_live_mid(live_rows);
                let mut pf = None;
                let mut probe_val = String::new();
                for cand in [mid, 0, live_rows.saturating_sub(1), mid / 2] {
                    let probe = format!(r#"{{"name":"user{}"}}"#, cand);
                    let f2 = engine::compile_filter(&json::parse(probe.as_bytes())?)?;
                    let hits = db.coll(coll).map_or(0, |c| engine::rows(c, &f2).count());
                    if hits == 1 {
                        pf = Some(f2);
                        probe_val = format!("user{}", cand);
                        break;
                    }
                }
                let Some(pf) = pf else {
                    println!("{{\"point_error\":\"no unique name found to probe\"}}");
                    return Ok(());
                };

                let scan_point = best_ms(reps, || {
                    let Some(cc) = db.coll(coll) else { return 0 };
                    engine::rows(cc, &pf).count()
                });
                let scan_group = best_ms(reps, || {
                    let Some(cc) = db.coll(coll) else { return 0 };
                    engine::rows(cc, &f).count()
                });

                let needs_index = db
                    .coll(coll)
                    .map_or(true, |c| !c.index_names.iter().any(|n| n == "name"));
                if needs_index {
                    // Report rather than swallow: a silent `let _` would make
                    // "the index was not faster" and "the index failed to
                    // build" print the same thing.
                    if let Err(e) = db.create_index(coll, "name") {
                        println!("{{\"index_error\":\"{}\"}}", e);
                        return Ok(());
                    }
                }

                let (idx_point, point_rows) = best_ms_n(reps, || {
                    let Some(cc) = db.coll(coll) else { return 0 };
                    engine::rows(cc, &pf).count()
                });
                let idx_group = best_ms(reps, || {
                    let Some(cc) = db.coll(coll) else { return 0 };
                    engine::rows(cc, &f).count()
                });

                println!(
                    "{{\"point_probe\":\"{}\",\"point_scan_ms\":{:.4},\"point_indexed_ms\":{:.4},\"point_ratio\":{:.1},\"point_rows\":{},\"group_scan_ms\":{:.4},\"group_indexed_ms\":{:.4},\"group_ratio\":{:.1}}}",
                    probe_val,
                    scan_point,
                    idx_point,
                    ratio(scan_point, idx_point),
                    point_rows,
                    scan_group,
                    idx_group,
                    ratio(scan_group, idx_group)
                );
            }            Ok(())
        }
        "stats" => {
            let cols = db.colls.len();
            let rows: usize = db.colls.values().map(|c| c.live).sum();
            println!(
                "{{\"collections\":{},\"live_rows\":{},\"wal_frames\":{},\"torn_bytes\":{}}}",
                cols, rows, db.wal_frames, db.torn_bytes
            );
            Ok(())
        }
        "compact" => {
            let s = db.compact()?;
            println!("{{\"ok\":true,\"bytes\":{},\"live_rows\":{}}}", s.bytes, s.live_rows);
            Ok(())
        }
        "insert" => {
            let doc = json::parse(arg.as_bytes())?;
            let mut tx = db.begin();
            tx.insert(coll, doc)?;
            let n = tx.commit()?;
            println!("{{\"inserted\":{}}}", n);
            Ok(())
        }
        "count" => {
            let t0 = std::time::Instant::now();
            let filter_json = if arg.is_empty() { "{}" } else { arg };
            let f = engine::compile_filter(&json::parse(filter_json.as_bytes())?)?;
            let t_compile = t0.elapsed();
            let Some(c) = db.coll(coll) else {
                println!("0");
                return Ok(());
            };
            let t1 = std::time::Instant::now();
            let n = engine::rows(c, &f).count();
            let t_scan = t1.elapsed();
            if std::env::var_os("FM_PROFILE").is_some() {
                eprintln!(
                    "count: compile {:.1} ms, scan {:.1} ms, rows {}",
                    t_compile.as_secs_f64() * 1000.0,
                    t_scan.as_secs_f64() * 1000.0,
                    n
                );
            }
            println!("{}", n);
            Ok(())
        }
        "find" => {
            let filter_json = if arg.is_empty() { "{}" } else { arg };
            let f = engine::compile_filter(&json::parse(filter_json.as_bytes())?)?;
            let Some(c) = db.coll(coll) else {
                return Ok(());
            };
            // `find <coll> <filter> --limit N` stops the scan early.
            let limit = rest
                .split_whitespace()
                .position(|t| t == "--limit")
                .and_then(|i| rest.split_whitespace().nth(i + 1))
                .and_then(|v| v.parse::<usize>().ok());
            let out = std::io::stdout();
            let mut lock = out.lock();
            let mut it = engine::find(c, &f);
            let mut n = 0usize;
            while let Some(doc) = it.next() {
                let mut s = String::new();
                json::write_json(&doc, &mut s);
                let _ = writeln!(lock, "{}", s);
                n += 1;
                if limit.is_some_and(|l| n >= l) {
                    break;
                }
            }
            Ok(())
        }
        "aggregate" => {
            let stages = engine::compile_pipeline(&json::parse(arg.as_bytes())?)?;
            let Some(c) = db.coll(coll) else {
                return Ok(());
            };
            let out = engine::aggregate_with_lookup(c, &stages, |name| db.coll(name))?;
            for doc in out {
                let mut s = String::new();
                json::write_json(&doc, &mut s);
                println!("{}", s);
            }
            Ok(())
        }
        // `updateOne <coll> <filter> <update>` — Mongo's `{$set: {...}}` form,
        // `$unset` via a null value (SPEC §4.1). The filter selects the row; a
        // filter matching more than one row is refused rather than silently
        // updating an arbitrary one (MongoDB picks one, which v1 declines).
        "updateOne" => {
            let filter_json = if arg.is_empty() { "{}" } else { arg };
            let f = engine::compile_filter(&json::parse(filter_json.as_bytes())?)?;
            let update = json::parse(rest.as_bytes())?;
            // Accept both `{"$set":{...}}` and a bare field map.
            let Json::Obj(kv) = update else {
                return Err(DbError::InvalidFilter(
                    "updateOne wants {\"$set\": {...}} or a plain field map".into(),
                ));
            };
            let mut fields = if kv.iter().any(|(k, _)| k == "$set") {
                // Mixing `$set` with plain fields is ambiguous; MongoDB
                // rejects it too.
                if kv.len() != 1 {
                    return Err(DbError::InvalidFilter(
                        "$set must be the only key in an update".into(),
                    ));
                }
                match kv.into_iter().next() {
                    Some((_, Json::Obj(pairs))) => pairs,
                    _ => {
                        return Err(DbError::InvalidFilter("$set wants an object".into()));
                    }
                }
            } else if kv.iter().any(|(k, _)| k.starts_with('$')) {
                return Err(DbError::InvalidFilter(
                    "updateOne supports $set only in v1".into(),
                ));
            } else {
                kv
            };
            // Scope the read borrow: `begin()` needs &mut db, so the id and the
            // ambiguity verdict must be owned before the immutable borrow ends.
            let (doc, more) = {
                let Some(c) = db.coll(coll) else {
                    return Err(DbError::NotFound(format!("no collection {}", coll)));
                };
                let mut it = engine::find(c, &f);
                // Left to right: first row, then "is there a second?".
                (it.next(), it.next().is_some())
            };
            let Some(doc) = doc else {
                println!("{{\"matched\":0,\"modified\":0}}");
                return Ok(());
            };
            let Some(id) = doc.get("_id").cloned() else {
                return Err(DbError::NotFound("document has no _id".into()));
            };
            if more {
                return Err(DbError::InvalidFilter(
                    "filter matches more than one document; updateMany is not in v1".into(),
                ));
            }
            // `_id` is the primary key: setting it to its current value is a
            // no-op, but re-pointing it would orphan the WAL update payload
            // (which addresses the row by _id). `set_field` refuses either way,
            // so drop a same-value `_id` instead of forwarding it.
            // Re-pointing `_id` would orphan the WAL update payload, which
            // addresses the row by `_id`. Setting it to its current value is a
            // no-op, and `set_field` rejects any write to it, so drop it.
            if let Some(pos) = fields.iter().position(|(k, _)| k == "_id") {
                let same = matches!(fields.get(pos), Some((_, v)) if *v == id);
                if !same {
                    return Err(DbError::InvalidFilter("_id is immutable".into()));
                }
                fields.remove(pos);
            }
            let mut tx = db.begin();
            tx.update_one(coll, id, &fields)?;
            tx.commit()?;
            println!("{{\"matched\":1,\"modified\":1}}");
            Ok(())
        }
        // `deleteOne <coll> <filter>` — same single-row contract.
        "createIndex" => {
            if coll.is_empty() || arg.is_empty() {
                return Err(DbError::InvalidFilter(
                    "createIndex needs <coll> <field>".into(),
                ));
            }
            db.create_index(coll, arg)?;
            println!(
                "{{\"created\":\"{}\",\"collection\":\"{}\",\"field\":\"{}\"}}",
                "index", coll, arg
            );
            Ok(())
        }
        "dropIndex" => {
            if coll.is_empty() || arg.is_empty() {
                return Err(DbError::InvalidFilter("dropIndex needs <coll> <field>".into()));
            }
            let had = db.drop_index(coll, arg)?;
            println!(
                "{{\"dropped\":{},\"collection\":\"{}\",\"field\":\"{}\"}}",
                had, coll, arg
            );
            Ok(())
        }
        "indexes" => {
            let Some(c) = db.coll(coll) else {
                return Err(DbError::NotFound(format!("no collection {}", coll)));
            };
            let mut names = c.index_names.clone();
            names.sort();
            let list: Vec<String> = names.iter().map(|n| format!("\"{}\"", n)).collect();
            println!("{{\"indexes\":[{}]}}", list.join(","));
            Ok(())
        }
        "deleteOne" => {
            let filter_json = if arg.is_empty() { "{}" } else { arg };
            let f = engine::compile_filter(&json::parse(filter_json.as_bytes())?)?;
            let (doc, more) = {
                let Some(c) = db.coll(coll) else {
                    println!("{{\"deleted\":0}}");
                    return Ok(());
                };
                let mut it = engine::find(c, &f);
                (it.next(), it.next().is_some())
            };
            let Some(doc) = doc else {
                println!("{{\"deleted\":0}}");
                return Ok(());
            };
            let Some(id) = doc.get("_id").cloned() else {
                return Err(DbError::NotFound("document has no _id".into()));
            };
            if more {
                return Err(DbError::InvalidFilter(
                    "filter matches more than one document; deleteMany is not in v1".into(),
                ));
            }
            let mut tx = db.begin();
            tx.delete_one(coll, id)?;
            tx.commit()?;
            println!("{{\"deleted\":1}}");
            Ok(())
        }
        other => Err(DbError::InvalidFilter(format!("unknown command {}", other))),
    }
}

fn exec_file(db: &mut Db, spec: &str) -> Result<(), DbError> {
    let (file, name) = match spec.split_once(':') {
        Some((f, n)) => (f, n),
        None => (spec, ""),
    };
    let text = std::fs::read_to_string(file)?;
    let root = json::parse(text.as_bytes())?;
    let query = if name.is_empty() { Some(root) } else { pick(&root, name) };
    let doc = query.ok_or_else(|| DbError::InvalidFilter(format!("no query named {}", name)))?;
    // A query file is `{"name": {"coll": "c", "aggregate": [...] } }`.
    let coll = doc.get("coll").and_then(|v| v.as_str()).unwrap_or("docs");
    if let Some(stages) = doc.get("aggregate") {
        let compiled: Vec<Stage> = engine::compile_pipeline(stages)?;
        let Some(c) = db.coll(coll) else { return Ok(()) };
        for out in engine::aggregate_with_lookup(c, &compiled, |name| db.coll(name))? {
            let mut s = String::new();
            json::write_json(&out, &mut s);
            println!("{}", s);
        }
        return Ok(());
    }
    let filter: Filter = engine::compile_filter(doc.get("find").unwrap_or(&Json::Obj(Vec::new())))?;
    let Some(c) = db.coll(coll) else { return Ok(()) };
    for out in engine::find(c, &filter) {
        let mut s = String::new();
        json::write_json(&out, &mut s);
        println!("{}", s);
    }
    Ok(())
}

fn pick<'a>(root: &'a Json, name: &str) -> Option<Json> {
    root.get(name).cloned()
}

fn shell(db: &mut Db) -> Result<(), DbError> {
    let stdin = std::io::stdin();
    let mut line = String::new();
    loop {
        print!("fastmongo> ");
        let _ = std::io::stdout().flush();
        line.clear();
        let n = stdin.lock().read_line(&mut line).map_err(DbError::Io)?;
        if n == 0 {
            println!();
            return Ok(());
        }
        let cmd = line.trim();
        if cmd == "quit" || cmd == "exit" || cmd == "\\q" {
            return Ok(());
        }
        if let Err(e) = exec(db, cmd) {
            report(&e);
        }
    }
}

#[allow(dead_code)]
fn _path_is_used(p: &Path) -> &Path {
    p
}

#[cfg(test)]
mod split_tests {
    use super::split_args;

    /// The bug this function exists to fix: a space inside a JSON string used
    /// to truncate the argument.
    #[test]
    fn keeps_spaces_inside_strings() {
        let v = split_args(r#"insert users {"_id":1,"name":"Ann Lee"}"#, 4);
        assert_eq!(v.len(), 3);
        assert_eq!(v.get(1).map(String::as_str), Some("users"));
        assert_eq!(v.get(2).map(String::as_str), Some(r#"{"_id":1,"name":"Ann Lee"}"#));
    }

    /// The tail field is the whole rest of the line, spaces included.
    #[test]
    fn final_field_keeps_inner_spaces() {
        let v = split_args(r#"updateOne t {"_id":1} {"$set": {"a": 1}}"#, 4);
        assert_eq!(v.len(), 4);
        assert_eq!(v.get(3).map(String::as_str), Some(r#"{"$set": {"a": 1}}"#));
    }

    /// A quoted brace must not change depth.
    #[test]
    fn braces_inside_strings_do_not_nest() {
        let v = split_args(r#"insert t {"k":"}{"}"#, 4);
        assert_eq!(v.len(), 3, "quoted braces confused the depth counter");
    }

    /// An escaped quote does not end the string.
    #[test]
    fn escaped_quote_is_not_a_terminator() {
        let v = split_args(r#"find t {"name":"A \"B\" C"}"#, 4);
        assert_eq!(v.len(), 3);
        assert_eq!(v.get(2).map(String::as_str), Some(r#"{"name":"A \"B\" C"}"#));
    }

    #[test]
    fn short_lines_yield_only_what_was_given() {
        assert_eq!(split_args("compact", 4).len(), 1);
        assert!(split_args("", 4).is_empty());
        assert!(split_args("   ", 4).is_empty());
    }

    /// `find t {} --limit 20` keeps the flag and its value in the tail.
    #[test]
    fn limit_flag_stays_in_tail() {
        let v = split_args(r#"find t {} --limit 20"#, 4);
        assert_eq!(v.get(3).map(String::as_str), Some("--limit 20"));
    }
}
