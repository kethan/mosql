//! The JSON layer's contract.
//!
//! The scanner and the writer are `serde_json`'s; the value model is this
//! crate's own. These are the places where the two have to agree, and they
//! are the places where the JavaScript implementation is the oracle: the
//! keys of an object keep their order, a whole number stays an integer, and
//! a float is written the way JavaScript writes it.

use mosql::{parse_json, to_json, Value};

/// The keys of an object keep the order they were written in.
#[test]
fn object_keys_keep_their_order() {
    let value = parse_json(r#"{"zebra":1,"apple":2,"mango":3}"#).unwrap();
    assert_eq!(
        value.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["zebra", "apple", "mango"]
    );
    assert_eq!(to_json(&value), r#"{"zebra":1,"apple":2,"mango":3}"#);
}

/// A repeated key replaces the earlier value where it stands, the way a
/// JavaScript object does.
#[test]
fn a_repeated_key_keeps_its_place() {
    let value = parse_json(r#"{"a":1,"b":2,"a":3}"#).unwrap();
    assert_eq!(
        value.as_object().unwrap().keys().collect::<Vec<_>>(),
        ["a", "b"]
    );
    assert_eq!(to_json(&value), r#"{"a":3,"b":2}"#);
}

/// A whole number is an integer; anything with a fraction or an exponent is
/// a double.
#[test]
fn numbers_keep_their_kind() {
    assert_eq!(parse_json("42").unwrap(), Value::Int(42));
    assert_eq!(parse_json("-42").unwrap(), Value::Int(-42));
    assert_eq!(parse_json("42.0").unwrap(), Value::Float(42.0));
    assert_eq!(parse_json("4.2e1").unwrap(), Value::Float(42.0));
    assert_eq!(parse_json("42e0").unwrap(), Value::Float(42.0));
    // Beyond the range of an `i64`, a number is a double, as it is in
    // JavaScript.
    assert_eq!(
        parse_json("9007199254740993").unwrap(),
        Value::Int(9007199254740993)
    );
    assert_eq!(
        parse_json("18446744073709551615").unwrap(),
        Value::Float(18446744073709551615.0)
    );
}

/// A float is written the way JavaScript writes it: `1` and not `1.0`, and
/// `1e+21` and not `1e21`. The text ends up inside the SQL, so it has to be
/// the same text.
#[test]
fn floats_are_written_the_javascript_way() {
    let cases = [
        (1.0, "1"),
        (1.5, "1.5"),
        (-0.0, "-0"),
        (100.0, "100"),
        (1e21, "1e+21"),
        (1e-7, "1e-7"),
        (0.1 + 0.2, "0.30000000000000004"),
    ];
    for (number, text) in cases {
        assert_eq!(to_json(&Value::Float(number)), text, "for {number}");
    }
}

/// JSON has no way to write a NaN or an infinity, so they are written as
/// `null` — the same thing JavaScript's `JSON.stringify` does.
#[test]
fn a_number_that_is_not_a_number_is_null() {
    assert_eq!(to_json(&Value::Float(f64::NAN)), "null");
    assert_eq!(to_json(&Value::Float(f64::INFINITY)), "null");
    assert_eq!(to_json(&Value::Float(f64::NEG_INFINITY)), "null");
}

/// The escapes are the ones `JSON.stringify` writes.
#[test]
fn strings_are_escaped_the_javascript_way() {
    let value = parse_json(r#""a\"b\\c\nd\te\r\u0001""#).unwrap();
    assert_eq!(value, Value::str("a\"b\\c\nd\te\r\u{1}"));
    assert_eq!(to_json(&value), "\"a\\\"b\\\\c\\nd\\te\\r\\u0001\"");
}

/// A document survives the round trip unchanged, key order and all.
#[test]
fn a_document_survives_the_round_trip() {
    let text = r#"{"id":"u_8f2a91c4","active":true,"score":99.5,"count":42,"nothing":null,"tags":["math","engine"],"address":{"city":"London","geo":{"lat":51.5237,"lon":-0.1585}}}"#;
    let value = parse_json(text).unwrap();
    assert_eq!(to_json(&value), text);
}

/// A document that goes through `serde_json` keeps its key order there as
/// well. That is what `preserve_order` is for: without it `serde_json`'s
/// maps are sorted, and the column order of an `INSERT` would change.
#[test]
fn a_document_keeps_its_order_through_serde_json() {
    let value = parse_json(r#"{"zebra":1,"apple":2,"mango":3}"#).unwrap();
    let through = serde_json::to_value(&value).unwrap();
    assert_eq!(through.to_string(), r#"{"zebra":1,"apple":2,"mango":3}"#);
}

/// The two documents are equal when they hold the same pairs in the same
/// order. `{"a":1,"b":2}` and `{"b":2,"a":1}` are not the same document:
/// the order is part of what the document says.
#[test]
fn the_order_is_part_of_the_document() {
    let one = parse_json(r#"{"a":1,"b":2}"#).unwrap();
    let two = parse_json(r#"{"b":2,"a":1}"#).unwrap();
    assert_ne!(one, two);
    assert_eq!(one, parse_json(r#"{"a":1,"b":2}"#).unwrap());
}

/// An empty document is an empty object, and a document that is not JSON is
/// an error.
#[test]
fn empty_and_broken() {
    assert_eq!(parse_json("{}").unwrap().as_object().unwrap().len(), 0);
    assert_eq!(parse_json("[]").unwrap(), Value::Array(vec![]));
    assert!(parse_json("").is_err());
    assert!(parse_json("{").is_err());
    assert!(parse_json(r#"{"a":}"#).is_err());
    assert!(parse_json("1 2").is_err());
}
