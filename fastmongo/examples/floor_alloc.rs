// std + heap allocation + a HashMap: the minimum any JSON store needs.
use std::collections::HashMap;
fn main() {
    let mut m: HashMap<String, u32> = HashMap::new();
    m.insert("k".to_string(), 1);
    let mut v: Vec<u8> = Vec::with_capacity(64);
    v.push(*m.get("k").unwrap_or(&0) as u8);
    print!("{}", v.len());
}
