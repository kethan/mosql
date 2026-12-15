//! The mandatory fault-injection tests (SPEC §8.1–8.3, 8.5).

use fastmongo::columns::Collection;
use fastmongo::json::{self, Json};
use fastmongo::store::{Db, Mode};
use fastmongo::tx::StagedOp;
use fastmongo::wal;
use std::io::Write;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("fm-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).expect("tmpdir");
    d
}

fn doc(s: &str) -> Json {
    json::parse(s.as_bytes()).expect("test json")
}

/// §8.1 — three committed transactions survive, a half-written fourth does not.
#[test]
fn torn_wal_write_rolls_back_only_the_torn_tx() {
    let d = tmpdir("torn");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..3 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"v":{}}}"#, i, i))).expect("stage");
            tx.commit().expect("commit");
        }
    }
    let frame = wal::encode_frame(
        99,
        &[StagedOp {
            kind: fastmongo::tx::OpKind::Insert,
            coll: "t".into(),
            payload: doc(r#"{"_id":99,"v":99}"#),
        }],
    );
    {
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).expect("append");
        f.write_all(&frame[..frame.len() / 2]).expect("torn write");
        f.sync_all().expect("sync");
    }
    let db = Db::open(&path, Mode::ReadWrite).expect("reopen");
    let c = db.coll("t").expect("collection");
    assert_eq!(c.live, 3, "committed transactions must survive");
    assert!(db.torn_bytes > 0, "torn tail must be reported");
    for i in 0..3 {
        assert!(c.find_row(&doc(&i.to_string())).is_some());
    }
    assert!(c.find_row(&doc("99")).is_none(), "torn tx must be invisible");
    drop(db);
    // The file stays writable after recovery.
    let mut db = Db::open(&path, Mode::ReadWrite).expect("reopen 2");
    let mut tx = db.begin();
    tx.insert("t", doc(r#"{"_id":100}"#)).expect("stage");
    tx.commit().expect("commit after recovery");
    drop(db);
    let db = Db::open(&path, Mode::ReadWrite).expect("reopen 3");
    assert_eq!(db.coll("t").map(|c| c.live), Some(4));
    let _ = std::fs::remove_dir_all(&d);
}

/// §8.2 — a leftover tmp file from a crashed compaction is never read.
#[test]
fn interrupted_compaction_leaves_live_file_intact() {
    let d = tmpdir("compact");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..2 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"v":"v{}"}}"#, i, i))).expect("stage");
            tx.commit().expect("commit");
        }
    }
    let tmp = d.join("app.fdb.tmp");
    std::fs::write(&tmp, b"FDB1\x01\x00\x00\x00garbage from a dead process").expect("plant tmp");
    let before = std::fs::read(&path).expect("read live");

    let db = Db::open(&path, Mode::ReadWrite).expect("open over stale tmp");
    assert_eq!(db.coll("t").map(|c| c.live), Some(2));
    assert_eq!(std::fs::read(&path).expect("reread"), before, "open must not rewrite the live file");
    drop(db);

    let mut db = Db::open(&path, Mode::ReadWrite).expect("open for compaction");
    db.compact().expect("compaction over stale tmp");
    drop(db);
    let db = Db::open(&path, Mode::ReadWrite).expect("open after compaction");
    assert_eq!(db.coll("t").map(|c| c.live), Some(2));
    assert!(!tmp.exists(), "tmp is consumed by the rename");
    let _ = std::fs::remove_dir_all(&d);
}

/// §8.3 — a genuinely separate process must see `DatabaseLocked`.
#[test]
fn second_process_is_locked_out() {
    let d = tmpdir("lock");
    let path = d.join("app.fdb");
    let db = Db::open(&path, Mode::ReadWrite).expect("first open");

    let err = match Db::open(&path, Mode::ReadWrite) {
        Ok(_) => panic!("second handle must be refused"),
        Err(e) => e,
    };
    assert!(err.to_string().contains("DatabaseLocked"), "got: {}", err);

    let exe = std::env::current_exe().expect("test exe");
    let mut child = std::process::Command::new(exe)
        .args(["--exact", "lock_helper_process", "--ignored", "--nocapture"])
        .env("FM_LOCK_PATH", &path)
        .spawn()
        .expect("spawn helper");
    let status = child.wait().expect("wait helper");
    assert!(status.success(), "child must observe DatabaseLocked");

    drop(db);
    let again = Db::open(&path, Mode::ReadWrite).expect("lock released on drop");
    drop(again);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
#[ignore]
fn lock_helper_process() {
    let Ok(p) = std::env::var("FM_LOCK_PATH") else { return };
    match Db::open(std::path::Path::new(&p), Mode::ReadWrite) {
        Ok(_) => panic!("helper acquired a lock it must not get"),
        Err(e) => assert!(e.to_string().contains("DatabaseLocked"), "unexpected: {}", e),
    }
}

/// §8.1 fuzz — every truncation point is rejected without panicking.
#[test]
fn truncation_fuzz_never_panics() {
    let frame = wal::encode_frame(
        1,
        &[StagedOp {
            kind: fastmongo::tx::OpKind::Insert,
            coll: "t".into(),
            payload: doc(r#"{"_id":1}"#),
        }],
    );
    for cut in 0..frame.len() {
        let mut colls = std::collections::HashMap::new();
        let rep = wal::replay(&frame[..cut], &mut colls);
        assert_eq!(rep.frames, 0, "partial frame at {} applied", cut);
        assert_eq!(colls.get("t").map(Collection::live_rows).unwrap_or(0), 0);
    }
}

/// §8.5 — mask results must equal a naive scan for every operator.
#[test]
fn masks_agree_with_naive_scan() {
    use fastmongo::engine;
    let d = tmpdir("masks");
    let path = d.join("app.fdb");
    let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
    let mut tx = db.begin();
    for i in 0..2500 {
        let city = ["Pune", "Delhi", "Mumbai"][i % 3];
        tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}","n":{}}}"#, i, city, i)))
            .expect("stage");
    }
    tx.commit().expect("commit");
    let cases: [(&str, fn(usize) -> bool); 5] = [
        (r#"{"city":"Pune"}"#, |i| i % 3 == 0),
        (r#"{"n":{"$gte":2000}}"#, |i| i >= 2000),
        (r#"{"n":{"$in":[1,1023,1024,1025]}}"#, |i| matches!(i, 1 | 1023 | 1024 | 1025)),
        (r#"{"$or":[{"city":"Delhi"},{"n":{"$gt":2497}}]}"#, |i| i % 3 == 1 || i > 2497),
        (r#"{"n":{"$gte":1020,"$lte":1030}}"#, |i| (1020..=1030).contains(&i)),
    ];
    let c = db.coll("t").expect("collection");
    for (q, want) in cases {
        let f = engine::compile_filter(&doc(q)).expect("compile");
        let mut got: Vec<i64> = engine::find_all(c, &f)
            .iter()
            .filter_map(|d| d.get("_id").and_then(Json::as_i64))
            .collect();
        got.sort_unstable();
        let expect: Vec<i64> = (0..2500).filter(|i| want(*i)).map(|i| i as i64).collect();
        if got != expect {
            let missing: Vec<i64> = expect.iter().copied().filter(|x| !got.contains(x)).take(5).collect();
            let extra: Vec<i64> = got.iter().copied().filter(|x| !expect.contains(x)).take(5).collect();
            panic!(
                "filter {}: got {} rows, want {}; missing {:?}; extra {:?}",
                q,
                got.len(),
                expect.len(),
                missing,
                extra
            );
        }
    }
    drop(db);
    let _ = std::fs::remove_dir_all(&d);
}

/// §8.5 — tombstones and compaction keep the live invariant.
#[test]
fn compaction_vacuums_tombstones() {
    let d = tmpdir("vacuum");
    let path = d.join("app.fdb");
    let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
    let mut tx = db.begin();
    for i in 0..1000 {
        tx.insert("t", doc(&format!(r#"{{"_id":{},"v":{}}}"#, i, i))).expect("stage");
    }
    tx.commit().expect("commit");
    let mut tx = db.begin();
    for i in 0..500 {
        tx.delete_one("t", doc(&i.to_string())).expect("stage delete");
    }
    tx.commit().expect("commit deletes");
    assert_eq!(db.coll("t").map(|c| c.live), Some(500));
    assert!(db.coll("t").map(Collection::invariant_holds).unwrap_or(false));
    db.compact().expect("compact");
    let c = db.coll("t").expect("collection");
    assert_eq!(c.live, 500);
    assert_eq!(c.rows, 500, "vacuum drops tombstoned rows");
    assert!(c.invariant_holds());
    drop(db);
    let _ = std::fs::remove_dir_all(&d);
}

/// §4.2 — ingest must actually persist the rows, and count them.
///
/// This is the test that would have caught the silent-loss bug: `ingest`
/// reported `errors` per row but the CLI printed only a JSON summary, so a
/// corpus with no `_id` was discarded one row at a time and every later query
/// returned nothing.
#[test]
fn ingest_persists_every_row_without_ids() {
    let d = tmpdir("ingest");
    let path = d.join("app.fdb");
    let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
    let mut ndjson = String::new();
    for i in 0..2500 {
        ndjson.push_str(&format!("{{\"v\":{},\"city\":\"Pune\"}}\n", i));
    }
    let stats = db.ingest("t", ndjson.as_bytes()).expect("ingest");
    assert_eq!(stats.docs, 2500, "every row must be accepted");
    assert_eq!(stats.errors, 0, "no row may be silently dropped");
    assert_eq!(db.coll("t").map(|c| c.live), Some(2500));
    drop(db);

    // And it must survive a reopen: the WAL frame, not just the in-memory tree.
    let db = Db::open(&path, Mode::ReadOnly).expect("reopen");
    assert_eq!(db.coll("t").map(|c| c.live), Some(2500), "rows must be durable");
    let _ = std::fs::remove_dir_all(&d);
}

/// A duplicate `_id` inside one ingest batch must not roll back its neighbours.
#[test]
fn ingest_duplicate_is_counted_not_fatal() {
    let d = tmpdir("ingest-dup");
    let path = d.join("app.fdb");
    let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
    let ndjson = "{\"_id\":1,\"v\":1}\n{\"_id\":1,\"v\":2}\n{\"_id\":2,\"v\":3}\n";
    let stats = db.ingest("t", ndjson.as_bytes()).expect("ingest");
    assert_eq!(stats.docs, 2, "two distinct ids");
    assert_eq!(stats.errors, 1, "the repeat is an error, not a rollback");
    assert_eq!(db.coll("t").map(|c| c.live), Some(2));
    drop(db);
    let _ = std::fs::remove_dir_all(&d);
}

/// §6.3 — a commit after compaction must land at the END of the new file.
///
/// The old `File` handle kept its pre-compaction write offset, so the first
/// commit after a compact was appended at a stale position and lost.
#[test]
fn commit_after_compact_is_durable() {
    let d = tmpdir("compact-then-commit");
    let path = d.join("app.fdb");
    let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
    let mut tx = db.begin();
    for i in 0..100 {
        tx.insert("t", doc(&format!(r#"{{"_id":{}}}"#, i))).expect("stage");
    }
    tx.commit().expect("commit");
    db.compact().expect("compact");
    let mut tx = db.begin();
    tx.insert("t", doc(r#"{"_id":999}"#)).expect("stage after compact");
    tx.commit().expect("commit after compact");
    drop(db);

    let db = Db::open(&path, Mode::ReadOnly).expect("reopen");
    let c = db.coll("t").expect("collection");
    assert_eq!(c.live, 101, "the post-compaction insert must survive reopen");
    assert!(c.invariant_holds());
    drop(db);
    let _ = std::fs::remove_dir_all(&d);
}

/// A rejected insert must not leave a phantom row in the columns.
#[test]
fn duplicate_insert_does_not_grow_the_table() {
    let d = tmpdir("dup-insert");
    let path = d.join("app.fdb");
    let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
    let mut tx = db.begin();
    tx.insert("t", doc(r#"{"_id":1,"v":1}"#)).expect("stage");
    tx.commit().expect("commit");
    let rows_before = db.coll("t").map(|c| c.rows).unwrap_or(0);

    let mut tx = db.begin();
    tx.insert("t", doc(r#"{"_id":1,"v":2}"#)).expect("stage");
    assert!(tx.commit().is_err(), "duplicate _id must be rejected");

    let c = db.coll("t").expect("collection");
    assert_eq!(c.rows, rows_before, "no phantom column row");
    assert_eq!(c.live, 1);
    assert!(c.invariant_holds());
    drop(db);
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// CLI end-to-end (SPEC §7). These run the real binary so the coverage matches
// what a user actually types, not just the library API.
// ---------------------------------------------------------------------------

/// Run the CLI and return (exit_code, stdout, stderr).
fn cli(args: &[&str]) -> (i32, String, String) {
    let exe = env!("CARGO_BIN_EXE_fastmongo");
    let out = std::process::Command::new(exe)
        .args(args)
        .output()
        .expect("spawn fastmongo");
    (
        out.status.code().unwrap_or(-1),
        String::from_utf8_lossy(&out.stdout).into_owned(),
        String::from_utf8_lossy(&out.stderr).into_owned(),
    )
}

/// `insert` must accept a document containing spaces.
///
/// The old dispatcher split on the first three spaces, so
/// `{"name":"Ann Lee"}` was truncated to `{"name":"Ann` and failed with a
/// confusing JSON error.
#[test]
fn cli_insert_accepts_documents_with_spaces() {
    let d = tmpdir("cli-spaces");
    let path = d.join("app.fdb");
    let p = path.to_str().unwrap();

    let (code, _, err) = cli(&["--file", p, "-e", r#"insert users {"_id":1,"name":"Ann Lee"}"#]);
    assert_eq!(code, 0, "insert failed: {}", err);

    let (code, out, err) = cli(&["--file", p, "-e", r#"find users {"_id":1}"#]);
    assert_eq!(code, 0, "find failed: {}", err);
    assert!(out.contains("Ann Lee"), "name was mangled: {}", out);
    let _ = std::fs::remove_dir_all(&d);
}

/// `updateOne` from the CLI: changes the field, survives reopen.
#[test]
fn cli_update_one_persists() {
    let d = tmpdir("cli-update");
    let path = d.join("app.fdb");
    let p = path.to_str().unwrap();

    cli(&["--file", p, "-e", r#"insert t {"_id":1,"city":"Pune","n":1}"#]);
    cli(&["--file", p, "-e", r#"insert t {"_id":2,"city":"Delhi","n":2}"#]);

    let (code, out, err) = cli(&["--file", p, "-e", r#"updateOne t {"_id":1} {"$set":{"city":"Mumbai"}}"#]);
    assert_eq!(code, 0, "updateOne failed: {}", err);
    assert!(out.contains(r#""modified":1"#), "unexpected output: {}", out);

    // Reopened: the change must be in the WAL, not just memory.
    let (_, out, _) = cli(&["--file", p, "-e", r#"find t {"_id":1}"#]);
    assert!(out.contains("Mumbai"), "update lost on reopen: {}", out);
    assert!(!out.contains("Pune"), "old value survived: {}", out);
    // The other document is untouched.
    let (_, out2, _) = cli(&["--file", p, "-e", r#"find t {"_id":2}"#]);
    assert!(out2.contains("Delhi"));
    let _ = std::fs::remove_dir_all(&d);
}

/// `deleteOne` from the CLI removes exactly one row, durably.
#[test]
fn cli_delete_one_persists() {
    let d = tmpdir("cli-delete");
    let path = d.join("app.fdb");
    let p = path.to_str().unwrap();

    cli(&["--file", p, "-e", r#"insert t {"_id":1,"v":"a"}"#]);
    cli(&["--file", p, "-e", r#"insert t {"_id":2,"v":"b"}"#]);

    let (code, out, err) = cli(&["--file", p, "-e", r#"deleteOne t {"_id":1}"#]);
    assert_eq!(code, 0, "deleteOne failed: {}", err);
    assert!(out.contains(r#""deleted":1"#), "unexpected output: {}", out);

    let (_, count_all, _) = cli(&["--file", p, "-e", "count t {}"]);
    assert_eq!(count_all.trim(), "1", "exactly one row should remain");
    let (_, gone, _) = cli(&["--file", p, "-e", r#"count t {"_id":1}"#]);
    assert_eq!(gone.trim(), "0", "deleted row still visible");
    let _ = std::fs::remove_dir_all(&d);
}

/// A filter matching several rows must be refused, not silently truncated.
///
/// MongoDB's `updateOne` picks one arbitrarily. Silently modifying an
/// arbitrary document is worse than an error, so v1 refuses.
#[test]
fn cli_update_refuses_ambiguous_filter() {
    let d = tmpdir("cli-ambiguous");
    let path = d.join("app.fdb");
    let p = path.to_str().unwrap();

    cli(&["--file", p, "-e", r#"insert t {"_id":1,"city":"Pune"}"#]);
    cli(&["--file", p, "-e", r#"insert t {"_id":2,"city":"Pune"}"#]);

    let (code, _, err) = cli(&["--file", p, "-e", r#"updateOne t {"city":"Pune"} {"$set":{"city":"X"}}"#]);
    assert_ne!(code, 0, "ambiguous filter must fail");
    assert!(
        err.contains("more than one"),
        "error should explain why: {}",
        err
    );
    // Nothing changed.
    let (_, out, _) = cli(&["--file", p, "-e", r#"count t {"city":"Pune"}"#]);
    assert_eq!(out.trim(), "2");
    let _ = std::fs::remove_dir_all(&d);
}

/// Updating a missing row reports 0 rather than failing.
#[test]
fn cli_update_missing_reports_zero() {
    let d = tmpdir("cli-update-miss");
    let path = d.join("app.fdb");
    let p = path.to_str().unwrap();
    cli(&["--file", p, "-e", r#"insert t {"_id":1}"#]);
    let (code, out, _) = cli(&["--file", p, "-e", r#"updateOne t {"_id":999} {"$set":{"a":1}}"#]);
    assert_eq!(code, 0);
    assert!(out.contains(r#""matched":0"#), "got {}", out);
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// `_id` shape and nested `$set` values.
//
// `_id` is a Dict column and `id_hash` maps every object/array/null id to the
// same constant, so a nested id used to insert "successfully" (stored as null)
// and make the *next* nested id fail with a misleading `DuplicateId`.
// `$set` had the mirror-image bug: nested values were silently stored as null.
// ---------------------------------------------------------------------------

/// A nested `_id` must be refused, not stored as a null cell.
#[test]
fn nested_id_is_rejected() {
    let d = tmpdir("nested-id");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        // Staging is not validation: `insert` only records the op, so the
        // shape error must surface at commit -- before the frame is written.
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":{"a":1},"v":1}"#)).expect("staged");
        let err = tx.commit().err().expect("nested _id must be refused at commit");
        assert!(
            matches!(err, fastmongo::DbError::UnsupportedField(_)),
            "expected UnsupportedField, got {:?}",
            err
        );
        // Nothing was written, so nothing replays on reopen.
        assert_eq!(db.coll("t").map_or(0, |c| c.live), 0, "no row may survive");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// The bug had a sequel: a second nested `_id` reported `DuplicateId` because
/// every non-scalar id shares one hash. Both must be refused as shape errors,
/// and neither may collide with the other.
#[test]
fn two_different_nested_ids_do_not_collide() {
    let d = tmpdir("nested-id-collide");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for body in [r#"{"_id":{"a":1},"v":1}"#, r#"{"_id":{"a":2},"v":2}"#] {
            let mut tx = db.begin();
            tx.insert("t", doc(body)).expect("staged");
            let err = tx.commit().err().expect("must be refused at commit");
            assert!(
                matches!(err, fastmongo::DbError::UnsupportedField(_)),
                "nested _id reported {:?}, expected UnsupportedField (not DuplicateId)",
                err
            );
        }
        // Nothing was written: the collection is still empty.
        assert_eq!(db.coll("t").map_or(0, |c| c.live), 0, "no row may survive");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A null `_id` is the same class of bug: it hashes to the shared constant.
#[test]
fn null_id_is_rejected() {
    let d = tmpdir("null-id");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":null,"v":1}"#)).expect("staged");
        let err = tx.commit().err().expect("refused at commit");
        assert!(matches!(err, fastmongo::DbError::UnsupportedField(_)));
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Scalar ids of every supported type still work.
#[test]
fn scalar_ids_still_accepted() {
    let d = tmpdir("scalar-id");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for body in [
            r#"{"_id":1,"v":"int"}"#,
            r#"{"_id":"k","v":"str"}"#,
            r#"{"_id":1.5,"v":"float"}"#,
            r#"{"_id":true,"v":"bool"}"#,
        ] {
            let mut tx = db.begin();
            tx.insert("t", doc(body)).expect("scalar id must stage");
            tx.commit().expect("commit");
        }
        assert_eq!(db.coll("t").map_or(0, |c| c.live), 4);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A nested `$set` value becomes dotted columns, not a silent null.
#[test]
fn nested_set_value_is_flattened() {
    let d = tmpdir("nested-set");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"x":"before"}"#)).expect("stage");
        tx.commit().expect("commit");

        // Nested `$set` is now legal (it flattens to "x.a"). Arrays are not.
        let mut tx = db.begin();
        tx.update_one("t", doc("1"), &[("x".to_string(), doc(r#"{"a":1}"#))])
            .expect("staged");
        tx.commit().expect("nested set must apply");

        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"x.a":1}"#)).expect("filter"),
        );
        assert_eq!(out.len(), 1, "nested $set did not write column x.a");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `$set` of `_id` must be refused even when the value is scalar.
#[test]
fn set_of_id_is_rejected() {
    let d = tmpdir("set-id");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"x":1}"#)).expect("stage");
        tx.commit().expect("commit");
        let mut tx = db.begin();
        tx.update_one("t", doc("1"), &[("_id".to_string(), doc("2"))])
            .expect("staged");
        let err = tx.commit().err().expect("_id set must be refused at commit");
        assert!(matches!(err, fastmongo::DbError::UnsupportedField(_)));
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Ingest must refuse a nested `_id` too, before the frame is built.
#[test]
fn ingest_refuses_nested_id() {
    let d = tmpdir("ingest-nested-id");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let nd = b"{\"_id\":{\"a\":1},\"v\":1}\n";
        // Ingest does not abort on a bad row: it skips it and counts it, so
        // one poison document cannot fail a 10k-row batch. The row must not
        // reach the frame.
        let stats = db.ingest("t", nd).expect("ingest runs");
        assert_eq!(stats.errors, 1, "nested _id must be counted as an error");
        assert_eq!(stats.docs, 0, "nested _id must not be written");
        assert_eq!(db.coll("t").map_or(0, |c| c.live), 0, "no row may survive");
    }
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// Nested objects, flattened to dotted column names (NESTED.md option A).
//
// Nesting is a *naming* problem: {"user":{"name":"Ann"}} is column
// "user.name". No new column type, no format change, and the scan path is
// untouched -- which is why this costs no performance.
// ---------------------------------------------------------------------------

/// The core round-trip: nested in, nested out, values intact.
#[test]
fn nested_document_round_trips() {
    let d = tmpdir("nested-rt");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"user":{"name":"Ann Lee","age":30}}"#))
            .expect("stage");
        tx.commit().expect("commit");
    }
    {
        // Reopen: the shape must survive the WAL, not just exist in memory.
        let db = Db::open(&path, Mode::ReadOnly).expect("reopen");
        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":1}"#)).expect("filter"),
        );
        let first = out.first().expect("row survives");
        let mut s = String::new();
        json::write_json(first, &mut s);
        assert!(s.contains("Ann Lee"), "value lost: {}", s);
        // Nested shape preserved, not flattened into a literal dotted key.
        assert!(s.contains(r#""user":{"name":"Ann Lee""#), "not re-nested: {}", s);
        assert!(!s.contains(r#""user.name""#), "dotted key leaked: {}", s);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Deep nesting collapses to one path and comes back.
#[test]
fn deep_nesting_round_trips() {
    let d = tmpdir("nested-deep");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"a":{"b":{"c":{"d":42}}}}"#)).expect("stage");
        tx.commit().expect("commit");

        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"a.b.c.d":42}"#)).expect("filter"),
        );
        assert_eq!(out.len(), 1, "dotted path must resolve like a column");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A filter on a dotted path works exactly like a filter on a flat column.
#[test]
fn dotted_path_is_queryable() {
    let d = tmpdir("nested-query");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for (i, city) in ["Pune", "Delhi", "Pune"].iter().enumerate() {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"loc":{{"city":"{}"}}}}"#, i, city)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        let c = db.coll("t").expect("coll");
        let n = fastmongo::engine::rows(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"loc.city":"Pune"}"#)).expect("filter"),
        )
        .count();
        assert_eq!(n, 2, "dotted filter selected the wrong rows");
        // And $group can use it too.
        let pipe = fastmongo::engine::compile_pipeline(
            &doc(r#"[{"$group":{"_id":"$loc.city","n":{"$sum":1}}}]"#),
        )
        .expect("pipeline");
        let out = fastmongo::engine::aggregate(c, &pipe).expect("aggregate");
        assert_eq!(out.len(), 2, "expected two groups, got {}", out.len());
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A key containing '.' is ambiguous with a path and must be refused.
#[test]
fn dotted_key_is_rejected() {
    let d = tmpdir("nested-dotkey");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"a.b":1}"#)).expect("staged");
        let err = tx.commit().err().expect("dotted key must be refused");
        assert!(
            matches!(err, fastmongo::DbError::UnsupportedField(_)),
            "expected UnsupportedField, got {:?}",
            err
        );
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Arrays inside a *nested object* are stored as dotted array columns.
#[test]
fn nested_array_is_stored() {
    let d = tmpdir("nested-array");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"a":{"b":[1,2]}}"#)).expect("staged");
        tx.commit().expect("commit");
        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":1}"#)).expect("filter"),
        );
        let mut s = String::new();
        json::write_json(out.first().expect("row"), &mut s);
        assert!(s.contains(r#"{"b":[1,2]}"#), "nested array lost: {}", s);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `$set` with a nested object writes dotted columns, and read-back re-nests.
#[test]
fn nested_set_is_flattened() {
    let d = tmpdir("nested-set-write");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"user":{"name":"Ann"}}"#)).expect("stage");
        tx.commit().expect("commit");

        let mut tx = db.begin();
        tx.update_one("t", doc("1"), &[("user".to_string(), doc(r#"{"name":"Bob","age":7}"#))])
            .expect("stage");
        tx.commit().expect("commit");

        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":1}"#)).expect("filter"),
        );
        let first = out.first().expect("row survives");
        let mut s = String::new();
        json::write_json(first, &mut s);
        assert!(s.contains("Bob"), "$set did not apply: {}", s);
        assert!(!s.contains("Ann"), "old value survived: {}", s);
        assert!(s.contains("\"age\":7"), "new nested field missing: {}", s);
    }
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// Arrays of scalars (format v2): "SQLite for documents", tag 4.
//
// Stored as offsets + a typed child column, so `tags[0]` is a slice rather
// than a per-row allocation. Query operators on array *content* are not
// implemented yet; these tests pin storage and round-trip only.
// ---------------------------------------------------------------------------

/// Arrays survive a write, a reopen and a compaction.
#[test]
fn arrays_round_trip_through_reopen_and_compact() {
    let d = tmpdir("arr-rt");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for (id, tags) in [
            (1, r#"["a","b"]"#),
            (2, r#"[]"#),
            (3, r#"["c"]"#),
        ] {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"tags":{}}}"#, id, tags)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        db.compact().expect("compact");
    }
    {
        let db = Db::open(&path, Mode::ReadOnly).expect("reopen");
        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":3}"#)).expect("filter"),
        );
        let mut s = String::new();
        json::write_json(out.first().expect("row"), &mut s);
        assert!(s.contains(r#""tags":["c"]"#), "array lost: {}", s);

        // An empty array is a value, not a missing field.
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":2}"#)).expect("filter"),
        );
        let mut s = String::new();
        json::write_json(out.first().expect("row"), &mut s);
        assert!(s.contains(r#""tags":[]"#), "empty array became null: {}", s);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Arrays of each scalar type store and read back.
#[test]
fn arrays_of_each_scalar_type() {
    let d = tmpdir("arr-types");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"i":[1,2,3],"f":[1.5,2.5],"b":[true,false],"s":["x","y"]}"#))
            .expect("stage");
        tx.commit().expect("commit");

        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":1}"#)).expect("filter"),
        );
        let mut s = String::new();
        json::write_json(out.first().expect("row"), &mut s);
        for want in [r#""i":[1,2,3]"#, r#""f":[1.5,2.5]"#, r#""b":[true,false]"#, r#""s":["x","y"]"#] {
            assert!(s.contains(want), "missing {}\nfull: {}", want, s);
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Rows without the field, next to rows with arrays, do not shift offsets.
#[test]
fn missing_field_does_not_corrupt_neighbouring_arrays() {
    let d = tmpdir("arr-sparse");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"tags":["a","b","c"]}"#)).expect("stage");
        tx.commit().expect("commit");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":2,"other":1}"#)).expect("stage");
        tx.commit().expect("commit");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":3,"tags":["z"]}"#)).expect("stage");
        tx.commit().expect("commit");

        let c = db.coll("t").expect("coll");
        for (id, want) in [(1, r#"["a","b","c"]"#), (3, r#"["z"]"#)] {
            let out = fastmongo::engine::find_all(
                c,
                &fastmongo::engine::compile_filter(&doc(&format!(r#"{{"_id":{}}}"#, id)))
                    .expect("filter"),
            );
            let mut s = String::new();
            json::write_json(out.first().expect("row"), &mut s);
            assert!(s.contains(want), "row {} has {}", id, s);
        }
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// One-level object arrays round-trip, while nested arrays are rejected.
#[test]
fn object_arrays_round_trip_but_nested_arrays_are_refused() {
    let d = tmpdir("arr-obj");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"a":[{"b":1,"nested":{"c":"x"}},{"b":2}]}"#)).expect("staged");
        tx.commit().expect("object array commit");
        let c = db.coll("t").expect("collection");
        let filter = fastmongo::engine::compile_filter(&doc(r#"{"_id":1}"#)).expect("filter");
        let rows = fastmongo::engine::find_all(c, &filter);
        let mut out = String::new();
        json::write_json(rows.first().expect("row"), &mut out);
        assert!(out.contains(r#""a":[{"b":1,"nested":{"c":"x"}},{"b":2}]"#), "round-trip: {}", out);

        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":2,"a":[[1,2]]}"#)).expect("stage nested array");
        let err = tx.commit().err().expect("nested array must be refused before write");
        assert!(matches!(err, fastmongo::DbError::UnsupportedField(_)), "got {:?}", err);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `$set` of an array replaces the whole cell.
#[test]
fn array_set_replaces_the_cell() {
    let d = tmpdir("arr-set");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"tags":["a"]}"#)).expect("stage");
        tx.commit().expect("commit");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":2,"tags":["b","c"]}"#)).expect("stage");
        tx.commit().expect("commit");

        let mut tx = db.begin();
        tx.update_one("t", doc("1"), &[("tags".to_string(), doc(r#"["x","y","z"]"#))])
            .expect("stage");
        tx.commit().expect("commit");

        let c = db.coll("t").expect("coll");
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":1}"#)).expect("filter"),
        );
        let mut s = String::new();
        json::write_json(out.first().expect("row"), &mut s);
        assert!(s.contains(r#"["x","y","z"]"#), "set failed: {}", s);

        // The *other* row's array must be untouched: the rebuild re-encodes
        // the whole column, so this is the check that it did not clobber.
        let out = fastmongo::engine::find_all(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"_id":2}"#)).expect("filter"),
        );
        let mut s2 = String::new();
        json::write_json(out.first().expect("row"), &mut s2);
        assert!(s2.contains(r#"["b","c"]"#), "neighbour clobbered: {}", s2);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A v1 file (no arrays) still opens and is rewritten as v2.
#[test]
fn v1_file_still_opens() {
    let d = tmpdir("arr-v1compat");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"x":1}"#)).expect("stage");
        tx.commit().expect("commit");
    }
    // Rewrite the header version to 1, as a pre-array build would have written.
    {
        let mut f = std::fs::OpenOptions::new().read(true).write(true).open(&path).expect("open file");
        let mut h = [0u8; 32];
        use std::io::{Read, Seek, SeekFrom, Write as _};
        f.seek(SeekFrom::Start(0)).expect("seek");
        f.read_exact(&mut h).expect("read header");
        h[4..8].copy_from_slice(&1u32.to_le_bytes());
        let crc = fastmongo::wal::crc32c(&h[0..28]);
        h[28..32].copy_from_slice(&crc.to_le_bytes());
        f.seek(SeekFrom::Start(0)).expect("seek");
        f.write_all(&h).expect("write header");
    }
    {
        let db = Db::open(&path, Mode::ReadOnly).expect("v1 must still open");
        assert_eq!(db.coll("t").map_or(0, |c| c.live), 1);
    }
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// Secondary equality indexes: the fix for "every query is a full scan".
//
// These tests assert on `Rows::examined`, not on a wall-clock time, so they
// cannot pass while the engine secretly scans.
// ---------------------------------------------------------------------------


/// An indexed equality looks at the matching rows, not the whole collection.
#[test]
fn indexed_lookup_examines_only_matches() {
    let n = 500;
    let d = tmpdir("idx-examined");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..n {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}"}}"#, i, i % 100)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        let c = db.coll_mut("t").expect("coll");
        c.ensure_index("city");
        let f = fastmongo::engine::compile_filter(&doc(r#"{"city":"7"}"#)).expect("filter");
        let mut it = fastmongo::engine::rows(c, &f);
        let mut got = 0;
        while it.next().is_some() {
            got += 1;
        }
        assert_eq!(got, 5, "500 rows, 5 with city 7");
        // The whole point: 5 rows examined, not 500.
        assert_eq!(it.examined, 5, "index not used: examined {}", it.examined);
        assert!(it.examined < n, "examined {} of {} rows", it.examined, n);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Without an index the same query examines everything: the fallback is real.
#[test]
fn unindexed_lookup_still_scans() {
    let d = tmpdir("idx-nofallback");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..200 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}"}}"#, i, i % 100)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        let c = db.coll("t").expect("coll");
        let f = fastmongo::engine::compile_filter(&doc(r#"{"city":"7"}"#)).expect("filter");
        let mut it = fastmongo::engine::rows(c, &f);
        let mut got = 0;
        while it.next().is_some() {
            got += 1;
        }
        assert_eq!(got, 2);
        let rows = db.coll("t").map_or(0, |c| c.rows);
        assert_eq!(
            it.examined, rows,
            "unindexed path must examine every row, examined {} of {}",
            it.examined, rows
        );
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// The index must agree with the scan, including after inserts and deletes.
#[test]
fn index_stays_correct_after_writes() {
    let d = tmpdir("idx-maint");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..50 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}"}}"#, i, i % 5)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        db.coll_mut("t").expect("coll").ensure_index("city");

        // Delete every row with city 0, then confirm the index no longer
        // offers them.
        for i in (0..50).step_by(5) {
            let mut tx = db.begin();
            tx.delete_one("t", doc(&i.to_string())).expect("stage");
            tx.commit().expect("commit");
        }
        let c = db.coll("t").expect("coll");
        let f = fastmongo::engine::compile_filter(&doc(r#"{"city":"0"}"#)).expect("filter");
        let n = fastmongo::engine::rows(c, &f).count();
        assert_eq!(n, 0, "deleted rows still returned by the index");

        // An insert after the index exists must be picked up. Same handle: a
        // second `Db::open` on the same file is refused by the flock, which is
        // the lock working, not a bug.
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":999,"city":"0"}"#)).expect("stage");
        tx.commit().expect("commit");
        db.coll_mut("t").expect("coll").ensure_index("city");
        let c = db.coll("t").expect("coll");
        let n = fastmongo::engine::rows(
            c,
            &fastmongo::engine::compile_filter(&doc(r#"{"city":"0"}"#)).expect("filter"),
        )
        .count();
        assert_eq!(n, 1, "new row not indexed");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// An indexed query and a full scan must return exactly the same rows.
#[test]
fn index_matches_full_scan() {
    let d = tmpdir("idx-agree");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..300 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}","n":{}}}"#, i, i % 7, i)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        let f = fastmongo::engine::compile_filter(&doc(r#"{"city":"3"}"#)).expect("filter");
        let scan: Vec<usize> = {
            let c = db.coll("t").expect("coll");
            fastmongo::engine::rows(c, &f).collect()
        };
        db.coll_mut("t").expect("coll").ensure_index("city");
        let indexed: Vec<usize> = {
            let c = db.coll("t").expect("coll");
            fastmongo::engine::rows(c, &f).collect()
        };
        assert_eq!(scan, indexed, "index and scan disagree");
        assert!(!indexed.is_empty());
        // Ascending order is part of the contract (deterministic output).
        assert!(indexed.windows(2).all(|w| w[0] < w[1]), "rows not ascending");
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `$in` is answered from the index too.
#[test]
fn index_answers_in_predicate() {
    let d = tmpdir("idx-in");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..400 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}"}}"#, i, i % 100)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        let c = db.coll_mut("t").expect("coll");
        c.ensure_index("city");
        let f = fastmongo::engine::compile_filter(&doc(r#"{"city":{"$in":["1","2"]}}"#))
            .expect("filter");
        let mut it = fastmongo::engine::rows(c, &f);
        let mut got = 0;
        while it.next().is_some() {
            got += 1;
        }
        assert_eq!(got, 8, "400 rows, 4 each of 2 values");
        assert_eq!(it.examined, 8, "index not used for $in");
    }
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// Array content operators ($size, $all, membership, $elemMatch).
//
// These were the biggest functional hole: arrays stored and round-tripped but
// no query could see inside them. `{tags: "rust"}` was a silent no-match.
// ---------------------------------------------------------------------------

fn arr_db(tag: &str) -> (std::path::PathBuf, std::path::PathBuf) {
    let d = tmpdir(tag);
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let docs = [
            r#"{"_id":1,"tags":["rust","db"],"n":[1,2,3]}"#,
            r#"{"_id":2,"tags":["rust"],"n":[4,5]}"#,
            r#"{"_id":3,"tags":[],"n":[]}"#,
            r#"{"_id":4,"tags":["go","web"],"n":[10]}"#,
        ];
        for s in docs {
            let mut tx = db.begin();
            tx.insert("t", doc(s)).expect("stage");
            tx.commit().expect("commit");
        }
    }
    (d, path)
}

fn ids_matching(path: &std::path::Path, filter: &str) -> Vec<i64> {
    let db = Db::open(path, Mode::ReadOnly).expect("open");
    let c = db.coll("t").expect("coll");
    let f = fastmongo::engine::compile_filter(&doc(filter)).expect("filter");
    let mut out: Vec<i64> = Vec::new();
    for row in fastmongo::engine::rows(c, &f) {
        // `row_json` is the public reader; `Col::value_json` is crate-private.
        if let Some(id) = c.row_json(row).get("_id").and_then(|v| v.as_i64()) {
            out.push(id);
        }
    }
    out.sort_unstable();
    out
}

/// A bare scalar against an array field means "some element equals it".
#[test]
fn array_membership_matches_an_element() {
    let (d, p) = arr_db("op-member");
    assert_eq!(ids_matching(&p, r#"{"tags":"rust"}"#), vec![1, 2]);
    assert_eq!(ids_matching(&p, r#"{"tags":"go"}"#), vec![4]);
    assert_eq!(ids_matching(&p, r#"{"tags":"nope"}"#), Vec::<i64>::new());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn array_size_counts_elements() {
    let (d, p) = arr_db("op-size");
    // tags: id1 [rust,db]=2, id2 [rust]=1, id3 []=0, id4 [go,web]=2
    assert_eq!(ids_matching(&p, r#"{"tags":{"$size":2}}"#), vec![1, 4]);
    assert_eq!(ids_matching(&p, r#"{"tags":{"$size":1}}"#), vec![2]);
    // An empty array is present and has size 0 -- distinct from null.
    assert_eq!(ids_matching(&p, r#"{"tags":{"$size":0}}"#), vec![3]);
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn array_all_requires_every_value() {
    let (d, p) = arr_db("op-all");
    assert_eq!(ids_matching(&p, r#"{"tags":{"$all":["rust","db"]}}"#), vec![1]);
    assert_eq!(ids_matching(&p, r#"{"tags":{"$all":["rust"]}}"#), vec![1, 2]);
    assert_eq!(ids_matching(&p, r#"{"tags":{"$all":["rust","go"]}}"#), Vec::<i64>::new());
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn array_elem_match_applies_the_operator() {
    let (d, p) = arr_db("op-elem");
    // n has an element > 3: ids 2 (4,5) and 4 (10).
    assert_eq!(ids_matching(&p, r#"{"n":{"$elemMatch":{"$gt":3}}}"#), vec![2, 4]);
    assert_eq!(ids_matching(&p, r#"{"n":{"$elemMatch":{"$lt":2}}}"#), vec![1]);
    // Empty arrays never elemMatch.
    assert_eq!(ids_matching(&p, r#"{"n":{"$elemMatch":{"$gt":0}}}"#), vec![1, 2, 4]);
    let _ = std::fs::remove_dir_all(&d);
}

/// `$ne` on an array means "no element equals", matching Mongo.
#[test]
fn array_ne_is_absence() {
    let (d, p) = arr_db("op-ne");
    assert_eq!(ids_matching(&p, r#"{"tags":{"$ne":"rust"}}"#), vec![3, 4]);
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// Persisted index definitions.
// ---------------------------------------------------------------------------

/// createIndex survives a close/reopen, and still accelerates the query.
#[test]
fn index_definition_persists_across_reopen() {
    let d = tmpdir("idx-persist");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..300 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}"}}"#, i, i % 100)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        db.create_index("t", "city").expect("createIndex");
        assert_eq!(db.coll("t").map_or(0, |c| c.index_names.len()), 1);
    }
    // Fresh process: the definition must come back from the snapshot.
    {
        let db = Db::open(&path, Mode::ReadOnly).expect("reopen");
        let c = db.coll("t").expect("coll");
        assert_eq!(c.index_names, vec!["city".to_string()], "definition lost");
        assert!(!c.indexes.is_empty(), "index map not rebuilt on open");
        let f = fastmongo::engine::compile_filter(&doc(r#"{"city":"7"}"#)).expect("filter");
        let mut it = fastmongo::engine::rows(c, &f);
        let mut n = 0;
        while it.next().is_some() {
            n += 1;
        }
        assert_eq!(n, 3);
        assert_eq!(it.examined, 3, "persisted index did not accelerate the query");
    }
    let _ = std::fs::remove_dir_all(&d);
}

#[test]
fn drop_index_persists_and_stops_accelerating() {
    let d = tmpdir("idx-drop");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for i in 0..200 {
            let mut tx = db.begin();
            tx.insert("t", doc(&format!(r#"{{"_id":{},"city":"{}"}}"#, i, i % 50)))
                .expect("stage");
            tx.commit().expect("commit");
        }
        db.create_index("t", "city").expect("createIndex");
        assert!(db.drop_index("t", "city").expect("drop"));
        assert!(!db.drop_index("t", "city").expect("drop again"));
    }
    {
        let db = Db::open(&path, Mode::ReadOnly).expect("reopen");
        let c = db.coll("t").expect("coll");
        assert!(c.index_names.is_empty(), "drop did not persist");
        let f = fastmongo::engine::compile_filter(&doc(r#"{"city":"7"}"#)).expect("filter");
        let mut it = fastmongo::engine::rows(c, &f);
        let matches = it.by_ref().count();
        assert_eq!(matches, 4, "200 rows, city 7 appears 4 times");
        // No index: every row examined again. Asserted as "the whole
        // collection", not a literal, so it stays true if the fixture or the
        // vacuum changes the row count.
        let rows = db.coll("t").map_or(0, |c| c.rows);
        assert_eq!(
            it.examined, rows,
            "dropped index still accelerated the query: examined {} of {}",
            it.examined, rows
        );
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// A v1 snapshot (no index block) still opens: the dual-read contract.
#[test]
fn v1_snapshot_without_index_block_still_opens() {
    let d = tmpdir("idx-v1");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        tx.insert("t", doc(r#"{"_id":1,"city":"Pune"}"#)).expect("stage");
        tx.commit().expect("commit");
    }
    // Force snapshot format 1: the header field at h[16..20].
    {
        use std::io::{Read, Seek, SeekFrom, Write as _};
        let mut f = std::fs::OpenOptions::new()
            .read(true)
            .write(true)
            .open(&path)
            .expect("open file");
        let mut h = [0u8; 32];
        f.seek(SeekFrom::Start(0)).expect("seek");
        f.read_exact(&mut h).expect("read header");
        h[16..20].copy_from_slice(&1u32.to_le_bytes());
        let crc = fastmongo::wal::crc32c(&h[0..28]);
        h[28..32].copy_from_slice(&crc.to_le_bytes());
        f.seek(SeekFrom::Start(0)).expect("seek");
        f.write_all(&h).expect("write header");
    }
    {
        let db = Db::open(&path, Mode::ReadOnly).expect("format 1 must still open");
        assert_eq!(db.coll("t").map_or(0, |c| c.live), 1);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `$exists:false` must return rows where the field is ABSENT.
///
/// This was inverted in `pred_mask`: it answered "present" for "does not
/// exist", and no test covered it, so it shipped wrong.
#[test]
fn exists_false_returns_absent_rows() {
    let d = tmpdir("op-exists");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        // `_id` is on every row; `x` only on the first and third.
        for s in [
            r#"{"_id":1,"x":10}"#,
            r#"{"_id":2}"#,
            r#"{"_id":3,"x":30}"#,
            r#"{"_id":4}"#,
        ] {
            let mut tx = db.begin();
            tx.insert("t", doc(s)).expect("stage");
            tx.commit().expect("commit");
        }
    }
    {
        let db = Db::open(&path, Mode::ReadOnly).expect("open");
        let c = db.coll("t").expect("coll");
        let ids = |q: &str| -> Vec<i64> {
            let f = fastmongo::engine::compile_filter(&doc(q)).expect("filter");
            let mut v: Vec<i64> = fastmongo::engine::rows(c, &f)
                .filter_map(|r| c.row_json(r).get("_id").and_then(|i| i.as_i64()))
                .collect();
            v.sort_unstable();
            v
        };
        assert_eq!(ids(r#"{"x":{"$exists":true}}"#), vec![1, 3]);
        assert_eq!(ids(r#"{"x":{"$exists":false}}"#), vec![2, 4], "$exists:false is inverted");
    }
    let _ = std::fs::remove_dir_all(&d);
}

// ---------------------------------------------------------------------------
// The CLI itself.
//
// Everything above tests `Db` methods. A CLI user types command strings, and
// that surface had no test at all -- which is how `createIndex` shipped with
// no callers, and how the help text shipped with an invalid escape. These
// spawn the real binary and use the real argument syntax.
// ---------------------------------------------------------------------------

/// The full CLI path: insert, createIndex, find, list, drop, reopen.
///
/// Uses the shared `cli(args)` helper: a second helper with the same name was
/// a compile error, which is the sort of thing a test that never ran cannot
/// tell you.
#[test]
fn cli_create_index_and_query() {
    let d = tmpdir("cli-index");
    let path = d.join("app.fdb");
    let file = path.to_str().expect("path");
    let run = |cmd: &str| -> (i32, String, String) {
        cli(&["--file", file, "-e", cmd])
    };
    for i in 0..40 {
        let (code, out, err) = run(&format!(
            r#"insert t {{"_id":{},"city":"{}"}}"#,
            i,
            i % 4
        ));
        assert_eq!(code, 0, "insert failed: {}{}", out, err);
    }
    let (code, out, err) = run("createIndex t city");
    assert_eq!(code, 0, "createIndex failed: {}{}", out, err);
    assert!(out.contains("\"created\""), "unexpected output: {}", out);

    let (code, out, _) = run("indexes t");
    assert_eq!(code, 0);
    assert!(out.contains("\"city\""), "index not listed: {}", out);

    let (code, out, err) = run(r#"count t {"city":"2"}"#);
    assert_eq!(code, 0, "count failed: {}", err);
    // `count` prints a bare integer, so compare exactly: "10" is a substring
    // of "100" and a contains() assertion would pass on the wrong answer.
    assert_eq!(out.trim(), "10", "40 rows / 4 cities = 10");

    let (code, out, err) = run("dropIndex t city");
    assert_eq!(code, 0, "dropIndex failed: {}", err);
    assert!(out.contains("\"dropped\":true"), "output: {}", out);

    let (_, out, _) = run("indexes t");
    assert!(!out.contains("city"), "index still listed: {}", out);
    let _ = std::fs::remove_dir_all(&d);
}

/// `--version` and `--help` work with no `--file`.
#[test]
fn cli_version_and_help_need_no_file() {
    let (code, out, _) = cli(&["--version"]);
    assert_eq!(code, 0, "--version must exit 0");
    assert!(!out.is_empty(), "--version printed nothing");
    let (code, help, _) = cli(&["--help"]);
    assert_eq!(code, 0, "--help must exit 0");
    for cmd in ["createIndex", "dropIndex", "indexes", "aggregate", "$set"] {
        assert!(help.contains(cmd), "help omits {}", cmd);
    }
}

/// Array operators through the CLI, which is how a user meets them.
#[test]
fn cli_array_operators() {
    let d = tmpdir("cli-array");
    let path = d.join("app.fdb");
    let file = path.to_str().expect("path");
    let run = |cmd: &str| -> (i32, String, String) {
        cli(&["--file", file, "-e", cmd])
    };
    for (i, tags) in [
        r#"["rust","db"]"#,
        r#"["rust"]"#,
        r#"[]"#,
        r#"["go"]"#,
    ]
    .iter()
    .enumerate()
    {
        let (code, out, err) = run(&format!(
            r#"insert t {{"_id":{},"tags":{}}}"#,
            i,
            tags
        ));
        assert_eq!(code, 0, "insert failed: {}{}", out, err);
    }
    let (_, out, _) = run(r#"count t {"tags":"rust"}"#);
    assert_eq!(out.trim(), "2", "membership");
    let (_, out, _) = run(r#"count t {"tags":{"$size":0}}"#);
    assert_eq!(out.trim(), "1", "$size 0");
    let (_, out, _) = run(r#"count t {"tags":{"$elemMatch":{"$eq":"go"}}}"#);
    assert_eq!(out.trim(), "1", "$elemMatch");
    let _ = std::fs::remove_dir_all(&d);
}

/// A reopened database must answer dictionary-column queries from the map.
///
/// The map was built only on the insert path, so after a reopen every
/// `{name: "..."}` filter fell back to `dict.iter().position(..)` -- a linear
/// scan of the whole dictionary, once per chunk. On a 1M-entry column that
/// took 18.9 s for one filter instead of 3.2 ms.
///
/// A timing assertion would be flaky, so this asserts the structure the fast
/// path depends on: after decode, every Dict column has a populated lookup.
#[test]
fn reopened_dict_columns_have_their_lookup_map() {
    let d = tmpdir("dict-lookup");
    let path = d.join("app.fdb");
    // Enough distinct strings that a linear fallback would be obvious, and
    // more rows than one 1024-row chunk so the per-chunk cost multiplied.
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        let mut tx = db.begin();
        for i in 0..3000 {
            tx.insert("t", doc(&format!(r#"{{"_id":{},"name":"user{}"}}"#, i, i)))
                .expect("stage");
        }
        tx.commit().expect("commit");
    }
    {
        let db = Db::open(&path, Mode::ReadOnly).expect("reopen");
        let c = db.coll("t").expect("coll");
        let col = c.col("name").expect("name column");
        assert!(
            col.lookup_is_populated(),
            "dict lookup map is empty after decode: filters will linear-scan the dictionary"
        );
        // And the query still answers correctly through that path.
        let f = fastmongo::engine::compile_filter(&doc(r#"{"name":"user1234"}"#)).expect("filter");
        assert_eq!(fastmongo::engine::rows(c, &f).count(), 1);
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// Object `$elemMatch` binds all nested predicates to one stored element.
#[test]
fn object_elem_match_preserves_element_identity() {
    let d = tmpdir("obj-elem-match");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for body in [
            r#"{"_id":1,"items":[{"sku":"x","qty":2,"details":{"active":true}},{"sku":"y","qty":9}]}"#,
            r#"{"_id":2,"items":[{"sku":"x","qty":9}]}"#,
            r#"{"_id":3,"items":[{"sku":"y","qty":2}]}"#,
        ] {
            let mut tx = db.begin();
            tx.insert("t", doc(body)).expect("stage");
            tx.commit().expect("commit");
        }
        let c = db.coll("t").expect("collection");
        let filter = fastmongo::engine::compile_filter(&doc(
            r#"{"items":{"$elemMatch":{"sku":"x","qty":{"$gte":5}}}}"#,
        )).expect("filter");
        let rows = fastmongo::engine::find_all(c, &filter);
        assert_eq!(rows.len(), 1, "conditions must match the same item");
        assert_eq!(rows[0].get("_id").and_then(Json::as_i64), Some(2));

        let nested = fastmongo::engine::compile_filter(&doc(
            r#"{"items":{"$elemMatch":{"sku":"x","details.active":true}}}"#,
        )).expect("nested object-array filter");
        let nested_rows = fastmongo::engine::find_all(c, &nested);
        assert_eq!(nested_rows.len(), 1);
        assert_eq!(nested_rows[0].get("_id").and_then(Json::as_i64), Some(1));
    }
    let _ = std::fs::remove_dir_all(&d);
}

/// `$unwind` and scoped equality `$lookup` compose with match/project stages.
#[test]
fn unwind_match_project_and_equality_lookup_run_in_order() {
    let d = tmpdir("pipeline-unwind-lookup");
    let path = d.join("app.fdb");
    {
        let mut db = Db::open(&path, Mode::ReadWrite).expect("open");
        for body in [
            r#"{"_id":1,"lines":[{"sku":"a","qty":1},{"sku":"b","qty":5}]}"#,
            r#"{"_id":2,"lines":[{"sku":"a","qty":8}]}"#,
        ] {
            let mut tx = db.begin();
            tx.insert("orders", doc(body)).expect("stage order");
            tx.commit().expect("commit order");
        }
        for body in [
            r#"{"_id":11,"sku":"a","name":"Alpha"}"#,
            r#"{"_id":12,"sku":"b","name":"Beta"}"#,
        ] {
            let mut tx = db.begin();
            tx.insert("catalog", doc(body)).expect("stage catalog");
            tx.commit().expect("commit catalog");
        }
        let pipeline = fastmongo::engine::compile_pipeline(&doc(
            r#"[{"$unwind":"$lines"},{"$match":{"lines.qty":{"$gte":5}}},{"$lookup":{"from":"catalog","localField":"lines.sku","foreignField":"sku","as":"product"}},{"$project":{"order":"$_id","qty":"$lines.qty","product":"$product"}}]"#,
        )).expect("pipeline");
        let orders = db.coll("orders").expect("orders");
        let out = fastmongo::engine::aggregate_with_lookup(orders, &pipeline, |name| db.coll(name))
            .expect("aggregate");
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].get("order").and_then(Json::as_i64), Some(1));
        assert_eq!(out[0].get("qty").and_then(Json::as_i64), Some(5));
        let product = out[0].get("product").and_then(|v| match v { Json::Arr(a) => a.first(), _ => None }).expect("joined product");
        assert_eq!(product.get("name").and_then(Json::as_str), Some("Beta"));
        assert_eq!(out[1].get("order").and_then(Json::as_i64), Some(2));
    }
    let _ = std::fs::remove_dir_all(&d);
}
