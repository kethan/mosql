//! JSON, read and written by `serde_json`.
//!
//! The value model stays this crate's own — an [`Object`] is an ordered map,
//! a number is either an `i64` or an `f64` — but the reading and the writing
//! are `serde_json`'s, which is the fastest JSON implementation in Rust and
//! the one everything else agrees with.
//!
//! Two things are worth saying about how the two meet.
//!
//! The first is that nothing is converted. `serde_json` can parse into its
//! own `Value`, and turning that into this crate's would mean building a
//! second tree — which costs as much as the parse. So this crate
//! implements `Deserialize` for its own `Value`, and `serde_json`'s scanner
//! fills it in directly.
//!
//! The second is the numbers. JavaScript writes `1` for the double `1.0`, and
//! `1e+21` for `1e21`; the shortest round-trip form of a double writes `1.0`
//! and `1e21`. The two are not the same text, and the SQL this crate
//! generates embeds the text, so the JavaScript form is the one that is
//! written. A float is therefore written as a raw JSON number rather than as
//! a `f64`.

use alloc::string::{String, ToString};
use alloc::vec::Vec;
use core::fmt;

use serde::de::{MapAccess, SeqAccess, Visitor};
use serde::ser::{SerializeMap, SerializeSeq};
use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::{Error, Result};
use crate::value::{fmt_number, Object, Value};

/// The name `serde_json` recognises a raw value by.
const RAW_VALUE: &str = "$serde_json::private::RawValue";

// ------------------------------------------------------------------ reading ---

/// Read a JSON document.
pub fn parse(input: &str) -> Result<Value> {
    serde_json::from_str::<Value>(input).map_err(|e| Error::new(e.to_string()))
}

impl<'de> Deserialize<'de> for Value {
    fn deserialize<D>(deserializer: D) -> core::result::Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(ValueVisitor)
    }
}

/// Builds a [`Value`] from whatever the scanner found.
struct ValueVisitor;

impl<'de> Visitor<'de> for ValueVisitor {
    type Value = Value;

    fn expecting(&self, formatter: &mut fmt::Formatter) -> fmt::Result {
        formatter.write_str("a JSON value")
    }

    fn visit_bool<E>(self, v: bool) -> core::result::Result<Value, E> {
        Ok(Value::Bool(v))
    }

    fn visit_i64<E>(self, v: i64) -> core::result::Result<Value, E> {
        Ok(Value::Int(v))
    }

    fn visit_u64<E>(self, v: u64) -> core::result::Result<Value, E> {
        // A whole number too large for an `i64` is a double, exactly as
        // it is in JavaScript.
        Ok(match i64::try_from(v) {
            Ok(i) => Value::Int(i),
            Err(_) => Value::Float(v as f64),
        })
    }

    fn visit_f64<E>(self, v: f64) -> core::result::Result<Value, E> {
        Ok(Value::Float(v))
    }

    fn visit_str<E>(self, v: &str) -> core::result::Result<Value, E> {
        Ok(Value::Str(v.to_string()))
    }

    fn visit_string<E>(self, v: String) -> core::result::Result<Value, E> {
        Ok(Value::Str(v))
    }

    fn visit_none<E>(self) -> core::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_unit<E>(self) -> core::result::Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_some<D>(self, deserializer: D) -> core::result::Result<Value, D::Error>
    where
        D: Deserializer<'de>,
    {
        deserializer.deserialize_any(self)
    }

    fn visit_seq<A>(self, mut seq: A) -> core::result::Result<Value, A::Error>
    where
        A: SeqAccess<'de>,
    {
        let mut items = Vec::with_capacity(seq.size_hint().unwrap_or(0));
        while let Some(item) = seq.next_element()? {
            items.push(item);
        }
        Ok(Value::Array(items))
    }

    fn visit_map<A>(self, mut map: A) -> core::result::Result<Value, A::Error>
    where
        A: MapAccess<'de>,
    {
        // The keys arrive in the order they were written, which is what
        // this crate promises. A repeated key replaces the earlier value
        // where it stands, as it does in JavaScript.
        let mut object = Object::new();
        while let Some((key, value)) = map.next_entry::<String, Value>()? {
            object.set(key, value);
        }
        Ok(Value::Object(object))
    }
}

// ------------------------------------------------------------------ writing ---

/// Write a JSON document.
pub fn write(value: &Value) -> String {
    let bytes = serde_json::to_vec(value).unwrap_or_else(|_| write_by_hand(value).into_bytes());
    // The bytes came out of a JSON writer, so they are UTF-8 by
    // construction: every string it wrote was a `&str`.
    unsafe { String::from_utf8_unchecked(bytes) }
}

impl Serialize for Value {
    fn serialize<S>(&self, serializer: S) -> core::result::Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        match self {
            Value::Null => serializer.serialize_unit(),
            Value::Bool(b) => serializer.serialize_bool(*b),
            Value::Int(i) => serializer.serialize_i64(*i),
            Value::Float(f) => {
                if f.is_finite() {
                    // JavaScript's own form of the number, which is not the
                    // shortest round-trip form.
                    let text = fmt_number(*f);
                    match serde_json::value::RawValue::from_string(text) {
                        Ok(raw) => serializer.serialize_newtype_struct(RAW_VALUE, &*raw),
                        Err(_) => serializer.serialize_f64(*f),
                    }
                } else {
                    // JSON has no way to write a NaN or an infinity.
                    serializer.serialize_unit()
                }
            }
            Value::Str(s) => serializer.serialize_str(s),
            Value::Date(d) => serializer.serialize_str(d),
            Value::Array(items) => {
                let mut seq = serializer.serialize_seq(Some(items.len()))?;
                for item in items {
                    seq.serialize_element(item)?;
                }
                seq.end()
            }
            Value::Object(object) => {
                let mut map = serializer.serialize_map(Some(object.entries.len()))?;
                for (key, value) in &object.entries {
                    map.serialize_entry(key, value)?;
                }
                map.end()
            }
        }
    }
}

/// Write a JSON document without `serde_json`.
///
/// Nothing reaches this: every variant of [`Value`] can be written. It is
/// here so that a value which somehow cannot be written still produces
/// JSON rather than nothing at all.
fn write_by_hand(value: &Value) -> String {
    let mut out = String::new();
    write_value(value, &mut out);
    out
}

fn write_value(value: &Value, out: &mut String) {
    match value {
        Value::Null => out.push_str("null"),
        Value::Bool(true) => out.push_str("true"),
        Value::Bool(false) => out.push_str("false"),
        Value::Int(i) => out.push_str(&i.to_string()),
        Value::Float(f) => {
            if f.is_finite() {
                out.push_str(&fmt_number(*f));
            } else {
                out.push_str("null");
            }
        }
        Value::Str(s) => write_string(s, out),
        Value::Date(d) => write_string(d, out),
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_value(item, out);
            }
            out.push(']');
        }
        Value::Object(object) => {
            out.push('{');
            for (i, (key, value)) in object.entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_string(key, out);
                out.push(':');
                write_value(value, out);
            }
            out.push('}');
        }
    }
}

fn write_string(text: &str, out: &mut String) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            '\u{8}' => out.push_str("\\b"),
            '\u{c}' => out.push_str("\\f"),
            c if (c as u32) < 0x20 => {
                out.push_str(&alloc::format!("\\u{:04x}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}
