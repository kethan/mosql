//! Size step 3: + the column store and the 1024-bit mask engine.
use fm_probe::{columns, engine, json};

fn main() {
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
    let q = json::parse(br#"{"name":"a","n":{"$gte":1}}"#).unwrap_or(json::Json::Null);
    match engine::compile_filter(&q) {
        Ok(f) => {
            let mut s = String::new();
            for r in engine::find(&c, &f) {
                json::write_json(&r, &mut s);
                s.push('\n');
            }
            print!("{}", s);
        }
        Err(e) => eprintln!("{}", e),
    }
}
