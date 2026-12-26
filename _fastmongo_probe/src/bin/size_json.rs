//! Size step 2: + the hand-written JSON parser and NDJSON writer.
use fm_probe::json;

fn main() {
    let sample = br#"{"a":1,"b":[1.5,null,"x\n\u00e9"],"c":{"d":true}}"#;
    let mut out = String::new();
    match json::parse(sample) {
        Ok(v) => json::write_json(&v, &mut out),
        Err(e) => eprintln!("{}", e),
    }
    print!("{}", out);
}
