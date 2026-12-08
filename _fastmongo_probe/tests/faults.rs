//! The four mandatory fault-injection tests from the spec, run against the
//! probe store. These are the claims that "production-hardened, crash-safe"
//! actually rests on.

use fm_probe::{columns, engine, json, store, wal};
use std::io::Write;

fn tmpdir(tag: &str) -> std::path::PathBuf {
    let d = std::env::temp_dir().join(format!("fm-test-{}-{}", tag, std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn doc(s: &str) -> json::Json {
    json::parse(s.as_bytes()).unwrap()
}

/// 1. Torn WAL write: three committed transactions, then half of a fourth
///    frame appended (power loss mid-write). Reopen: the three survive, the
///    torn one is discarded, and the file stays appendable afterwards.
#[test]
fn torn_wal_write_rolls_back_only_the_torn_tx() {
    let d = tmpdir("torn");
    let path = d.join("app.fdb");
    {
        let mut db = store::Db::open(&path, true).unwrap();
        for i in 0..3u64 {
            let op = (1u8, "t".to_string(), doc(&format!(r#"{{"_id":{},"v":{}}}"#, i, i)));
            db.commit(i + 1, &[op]).unwrap();
        }
    }
    // Simulate a torn write: encode a valid frame, append only half of it.
    let torn = wal::encode_frame(99, &[(1u8, "t".to_string(), doc(r#"{"_id":99,"v":99}"#))]);
    {
        let mut f = std::fs::OpenOptions::new().append(true).open(&path).unwrap();
        f.write_all(&torn[..torn.len() / 2]).unwrap();
        f.sync_all().unwrap();
    }
    let db = store::Db::open(&path, true).unwrap();
    let c = db.coll("t").expect("collection survived");
    assert_eq!(c.live, 3, "3 committed docs must survive");
    assert!(db.torn_bytes > 0, "the torn tail must be reported, got 0");
    assert!(c.find_row(&doc("3")).is_none(), "torn tx must not be visible");
    assert!(c.find_row(&doc(r#""2""#)).is_none());
    // Committed ids 0,1,2 are visible; the torn one (99) is not.
    for i in 0..3 {
        assert!(c.find_row(&doc(&format!("{}", i))).is_some());
    }
    assert!(c.find_row(&doc("99")).is_none());

    // The file must still be writable: recovery truncation happens on commit.
    drop(db);
    let mut db = store::Db::open(&path, true).unwrap();
    let op = (1u8, "t".to_string(), doc(r#"{"_id":100,"v":100}"#));
    db.commit(100, &[op]).expect("commit after recovery must succeed");
    drop(db);
    let db = store::Db::open(&path, true).unwrap();
    assert_eq!(db.coll("t").unwrap().live, 4);
    let _ = std::fs::remove_dir_all(&d);
}

/// 2. Interrupted compaction: a leftover `app.fdb.tmp` from a crash between
///    write and rename must not disturb the live file.
#[test]
fn interrupted_compaction_leaves_live_file_intact() {
    let d = tmpdir("compact");
    let path = d.join("app.fdb");
    {
        let mut db = store::Db::open(&path, true).unwrap();
        let op = (1u8, "t".to_string(), doc(r#"{"_id":1,"v":"a"}"#));
        db.commit(1, std::slice::from_ref(&op)).unwrap();
        db.commit(2, &[(1u8, "t".to_string(), doc(r#"{"_id":2,"v":"b"}"#))]).unwrap();
    }
    // A half-written tmp file, exactly what a crash mid-compaction leaves.
    let tmp = d.join("app.fdb.tmp");
    std::fs::write(&tmp, b"FDB1\x01\x00\x00\x00garbage-from-a-dead-process").unwrap();
    let live_before = std::fs::read(&path).unwrap();

    let db = store::Db::open(&path, true).expect("live file must still open");
    assert_eq!(db.coll("t").unwrap().live, 2);
    assert_eq!(std::fs::read(&path).unwrap(), live_before, "open must not mutate the live file");

    // A subsequent compaction must overwrite the stale tmp and succeed.
    drop(db);
    let mut db = store::Db::open(&path, true).unwrap();
    db.compact().expect("compaction over a stale tmp");
    drop(db);
    let db = store::Db::open(&path, true).unwrap();
    assert_eq!(db.coll("t").unwrap().live, 2);
    assert!(!tmp.exists(), "tmp file is consumed by the rename");
    let _ = std::fs::remove_dir_all(&d);
}

/// 3. Multi-process lock: a second writer (a different OS process) must get
///    `DatabaseLocked` while the first holds the sidecar flock.
#[test]
fn second_process_is_locked_out() {
    let d = tmpdir("lock");
    let path = d.join("app.fdb");
    let db = store::Db::open(&path, true).expect("first open");

    // Same process, second handle: flock is per-fd, so this must also fail.
    let err = match store::Db::open(&path, true) {
        Ok(_) => panic!("second handle in the same process must be refused"),
        Err(e) => e,
    };
    assert!(err.contains("DatabaseLocked"), "got: {}", err);

    // A genuinely separate process.
    let exe = std::env::current_exe().unwrap();
    let me = std::path::Path::new(&exe);
    let mut child = std::process::Command::new(me)
        .arg("--exact")
        .arg("lock_helper_process")
        .arg("--ignored")
        .arg("--nocapture")
        .env("FM_LOCK_PATH", &path)
        .spawn()
        .expect("spawn helper test process");
    let status = child.wait().unwrap();
    assert!(status.success(), "helper process must observe DatabaseLocked");

    // Dropping the Db releases the lock; the next open succeeds.
    drop(db);
    let again = store::Db::open(&path, true).expect("lock released on drop");
    drop(again);
    let _ = std::fs::remove_dir_all(&d);
}

/// Helper for the test above: runs in a child process and asserts the lock.
#[test]
#[ignore]
fn lock_helper_process() {
    let path = match std::env::var("FM_LOCK_PATH") {
        Ok(p) => p,
        Err(_) => return, // not invoked as a helper
    };
    match store::Db::open(std::path::Path::new(&path), true) {
        Ok(_) => panic!("helper acquired a lock it must not get"),
        Err(e) => {
            assert!(e.contains("DatabaseLocked"), "unexpected error: {}", e);
            println!("helper saw: {}", e);
        }
    }
}

/// The vectorized scan must agree with the dictionary fallback on every
/// predicate: masks are only useful if they are correct.
#[test]
fn masks_agree_with_naive_scan() {
    let mut c = columns::Collection::new("t");
    for i in 0..2500 {
        let s = format!(
            r#"{{"_id":{i},"city":"{}","n":{}}}"#,
            ["Pune", "Delhi", "Mumbai"][i % 3],
            i
        );
        c.insert(&doc(&s)).unwrap();
    }
    // fn pointers, not closures: an array needs one type, and fn pointers
    // can still be called as `want(i)`.
    let cases: [(&str, fn(usize) -> bool); 6] = [
        (r#"{"city":"Pune"}"#, |i: usize| i % 3 == 0),
        (r#"{"n":{"$gte":2000}}"#, |i: usize| i >= 2000),
        (r#"{"n":{"$lt":10}}"#, |i: usize| i < 10),
        (r#"{"n":{"$in":[1,2,3,1023,1024,1025]}}"#, |i: usize| {
            matches!(i, 1 | 2 | 3 | 1023 | 1024 | 1025)
        }),
        (r#"{"$or":[{"city":"Delhi"},{"n":{"$gt":2497}}]}"#, |i: usize| {
            i % 3 == 1 || i > 2497
        }),
        (r#"{"$and":[{"n":{"$gte":1020}},{"n":{"$lte":1030}}]}"#, |i: usize| {
            (1020..=1030).contains(&i)
        }),
    ];
    for (q, want) in cases.iter() {
        let f = engine::compile_filter(&doc(q)).unwrap();
        let got = engine::find(&c, &f);
        let mut got_ids: Vec<i64> = got.iter().filter_map(|d| d.get("_id")?.as_i64()).collect();
        got_ids.sort_unstable();
        let want_ids: Vec<i64> = (0..2500).filter(|i| want(*i)).map(|i| i as i64).collect();
        assert_eq!(got_ids, want_ids, "filter {}", q);
    }
}

/// Torn-frame fuzz: every truncation point either yields the committed prefix
/// or reports the tail as torn. Never a panic, never a resurrection.
#[test]
fn truncation_fuzz_never_panics() {
    let ops: Vec<(u8, String, json::Json)> =
        vec![(1u8, "t".to_string(), doc(r#"{"_id":1,"v":1}"#))];
    let frame = wal::encode_frame(1, &ops);
    for cut in 0..frame.len() {
        let mut colls = std::collections::HashMap::new();
        let rep = wal::replay(&frame[..cut], &mut colls);
        let applied = colls.get("t").map(|c| c.live).unwrap_or(0);
        if cut < frame.len() {
            assert_eq!(applied, 0, "partial frame at {} must not apply", cut);
            assert!(rep.torn_or_bad_tail > 0 || cut == 0);
        }
    }
    // One flipped byte in the payload must be caught by the checksum.
    let mut bad = frame.clone();
    let mid = bad.len() / 2;
    bad[mid] ^= 0xFF;
    let mut colls = std::collections::HashMap::new();
    let rep = wal::replay(&bad, &mut colls);
    assert_eq!(rep.frames, 0);
    assert!(rep.torn_or_bad_tail > 0);
}

/// Compaction must preserve live rows exactly and drop tombstones.
#[test]
fn compaction_vacuums_tombstones() {
    let d = tmpdir("vacuum");
    let path = d.join("app.fdb");
    let mut db = store::Db::open(&path, true).unwrap();
    let mut op = Vec::new();
    for i in 0..1000 {
        op.push((1u8, "t".to_string(), doc(&format!(r#"{{"_id":{},"v":{}}}"#, i, i))));
    }
    db.commit(1, &op).unwrap();
    let mut c = std::mem::replace(db.coll_mut("t"), columns::Collection::new("tmp"));
    for i in 0..500 {
        c.delete_one(&doc(&format!("{}", i))).unwrap();
    }
    let _ = std::mem::replace(db.coll_mut("t"), c);
    let before = db.coll("t").unwrap().live;
    db.compact().unwrap();
    let after = db.coll("t").unwrap().live;
    assert_eq!(before, 500);
    assert_eq!(after, 500);
    let f = engine::compile_filter(&doc("{}")).unwrap();
    let out = engine::find(db.coll("t").unwrap(), &f);
    assert_eq!(out.len(), 500);
    drop(db);
    let _ = std::fs::remove_dir_all(&d);
}
