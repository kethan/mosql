//! Size step 4: + WAL framing, snapshot codec, crash-safe open and compaction.
use fm_probe::{json, store};

fn main() {
    let dir = std::env::temp_dir().join(format!("fm-probe-wal-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("app.fdb");
    let _ = std::fs::remove_file(&path);
    match store::Db::open(&path, true) {
        Ok(mut db) => {
            let doc = json::parse(br#"{"_id":1,"k":"v"}"#).unwrap_or(json::Json::Null);
            if let Err(e) = db.commit(1, &[(1u8, "t".to_string(), doc)]) {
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
