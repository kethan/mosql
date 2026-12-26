//! Size step 5: every module reachable, wired like the real CLI would be:
//! open, begin/commit a transaction, find, aggregate, compact.
use fm_probe::{engine, json, store};

fn main() {
    let dir = std::env::temp_dir().join(format!("fm-probe-full-{}", std::process::id()));
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("app.fdb");
    let _ = std::fs::remove_file(&path);
    let mut db = match store::Db::open(&path, true) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("{}", e);
            std::process::exit(1);
        }
    };
    let doc = json::parse(br#"{"_id":1,"city":"Pune","amount":2.5}"#).unwrap_or(json::Json::Null);
    if let Err(e) = db.commit(1, &[(1u8, "clicks".to_string(), doc)]) {
        eprintln!("{}", e);
    }
    let q = json::parse(br#"{"city":"Pune"}"#).unwrap_or(json::Json::Null);
    if let (Ok(f), Some(c)) = (engine::compile_filter(&q), db.coll("clicks")) {
        println!("{} rows", engine::find(c, &f).len());
    }
    let pipe = json::parse(br#"[{"$group":{"_id":"$city","n":{"$sum":1}}}]"#).unwrap_or(json::Json::Null);
    if let (Ok(stages), Some(c)) = (engine::compile_pipeline(&pipe), db.coll("clicks")) {
        println!("{} groups", engine::aggregate(c, &stages).map(|g| g.len()).unwrap_or(0));
    }
    if let Err(e) = db.compact() {
        eprintln!("{}", e);
    }
    drop(db);
    let _ = std::fs::remove_dir_all(&dir);
    println!("full");
}
