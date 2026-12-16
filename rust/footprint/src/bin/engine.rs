//! The in-memory engine as well: the documents it keeps, the operators it
//! evaluates and the stages it runs.

use mosql::memory::{Collection, CollectionOptions};
use mosql::parse_json;

fn main() {
    let people = Collection::new(
        "users",
        vec![parse_json(r#"{"name": "Ada", "age": 36}"#).unwrap()],
        CollectionOptions::default(),
    );
    let found = people
        .find(&parse_json(r#"{"age": {"$gte": 18}}"#).unwrap())
        .to_vec()
        .unwrap();
    println!("{}", found.len());
}
