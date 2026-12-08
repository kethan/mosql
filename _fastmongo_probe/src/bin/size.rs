//! Size probe. Six progressively larger "shapes" of the same crate are compiled
//! to separate binaries so the marginal cost of each subsystem is visible.
//!
//!   size-null      fn main() {}                      (std floor)
//!   size-cli       arg parse + println + fsync/flock  (CLI + syscalls + libc)
//!   size-json      + JSON parser (json.rs)
//!   size-columns   + column store + 1024-bit engine (columns.rs, engine.rs)
//!   size-wal       + WAL framing + snapshot codec + flock (wal.rs, store.rs, lock.rs)
//!   size-full      everything, wired like the real CLI would be

use fm_probe::{columns, engine, json, lock, store, wal};
use std::env;
use std::path::Path;

fn main() {
    let args: Vec<String> = env::args().collect();
    let mode = args.get(1).map(|s| s.as_str()).unwrap_or("full");
    match mode {
        "null" => {}
        "cli" => {
            // One line of output, one fsync, one flock round-trip: the core of
            // any useful CLI subcommand.
            let path = env::temp_dir().join("fm-probe-cli.lock");
            match lock::FileLock::acquire(&path) {
                Ok(_l) => {
                    println!("ok");
                    let _ = store::sync_dir(&path);
                }
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(1);
                }
            }
        }
        "json" => {
            let mut buf = String::new();
            for a in &args[2..] {
                match json::parse(a.as_bytes()) {
                    Ok(v) => json::write_json(&v, &mut buf),
                    Err(e) => eprintln!("{}", e),
                }
            }
            if args.len() < 3 {
                let sample = br#"{"a":1,"b":[1.5,null,"x\n\u00e9"],"c":{"d":true}}"#;
                match json::parse(sample) {
                    Ok(v) => json::write_json(&v, &mut buf),
                    Err(e) => eprintln!("{}", e),
                }
            }
            print!("{}", buf);
        }
        "columns" => {
            let mut c = columns::Collection::new("t");
            let docs = [
                r#"{"_id":1,"name":"a","n":3}"#,
                r#"{"_id":2,"name":"b","n":4}"#,
                r#"{"_id":3,"name":"a","n":5}"#,
            ];
            for d in docs {
                if let Ok(j) = json::parse(d.as_bytes()) {
                    let _ = c.insert(&j);
                }
            }
            let q = json::parse(br#"{"name":"a"}"#).unwrap_or(json::Json::Null);
            let f = engine::compile_filter(&q);
            match f {
                Ok(f) => {
                    let rows = engine::find(&c, &f);
                    let mut s = String::new();
                    for r in &rows {
                        json::write_json(r, &mut s);
                        s.push('\n');
                    }
                    print!("{}", s);
                }
                Err(e) => eprintln!("{}", e),
            }
        }
        "wal" => {
            let dir = env::temp_dir().join(format!("fm-probe-{}", std::process::id()));
            let _ = std::fs::create_dir_all(&dir);
            let path = dir.join("app.fdb");
            let _ = std::fs::remove_file(&path);
            match store::Db::open(&path, true) {
                Ok(mut db) => {
                    let doc = json::parse(br#"{"_id":1,"k":"v"}"#).unwrap_or(json::Json::Null);
                    let ops = vec![(1u8, "t".to_string(), doc)];
                    if let Err(e) = db.commit(1, &ops) {
                        eprintln!("{}", e);
                    }
                    if let Err(e) = db.compact() {
                        eprintln!("{}", e);
                    }
                    println!("wal-ok");
                }
                Err(e) => {
                    eprintln!("{}", e);
                    std::process::exit(1);
                }
            }
            let _ = std::fs::remove_dir_all(&dir);
        }
        _ => {
            let _ = wal::fnv1a(b"x");
            let _ = json::parse(b"1");
            let mut c = columns::Collection::new("x");
            let _ = c.insert(&json::Json::Null);
            let _ = engine::compile_filter(&json::Json::Null);
            let _ = lock::FileLock::acquire(Path::new("/tmp/fm-probe-full.lock"));
            let _ = store::Db::open(Path::new("/tmp/fm-probe-none.fdb"), false);
            println!("full");
        }
    }
}
