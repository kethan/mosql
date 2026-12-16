//! The query builder: a document in, a statement out.

use mosql::{parse_json, Builder, Db};

fn main() {
    let query = parse_json(r#"{"age": {"$gte": 18}}"#).unwrap();
    let sql = Builder::full()
        .collection("users", Db::Pg)
        .unwrap()
        .find(&query, None)
        .unwrap()
        .to_sql()
        .unwrap();
    println!("{sql}");
}
