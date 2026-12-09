//! JSON path extraction and in-place JSON updates — a direct port of
//! `jsonPath`, `jsonUpdate` and `batchJSONUpdate` from the JS source.

use crate::error::{Error, Result};
use crate::escape::escape;
use crate::validate;
use crate::value::{to_json, Object, Value};
use crate::Db;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cast {
    None,
    Numeric,
    Int,
    Boolean,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JsonOp {
    Set,
    Inc,
    Mul,
    Remove,
}

/// `a.0.b` -> `a[0].b` (JS `PATTERN.NUM = /\.(\d+)/g`).
///
/// The rule is the regular expression's, not the segment's: a dot followed by
/// digits becomes a bracketed index, and everything else is left alone. So
/// `a.0.b` is `a[0].b`, `a.0b` is `a[0]b`, and a path whose only segment is a
/// number -- `profile.0` -- keeps the dot, because the pattern needs one to
/// match: SQLite reads `$.0` as the key "0", and `$.[0]` is not a path it
/// accepts at all.
fn bracket_numeric(path: &str) -> String {
    let bytes = path.as_bytes();
    let mut out = String::with_capacity(path.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'.' {
            let mut j = i + 1;
            while j < bytes.len() && bytes[j].is_ascii_digit() {
                j += 1;
            }
            if j > i + 1 {
                out.push('[');
                out.push_str(&path[i + 1..j]);
                out.push(']');
                i = j;
                continue;
            }
        }
        let ch = path[i..].chars().next().unwrap_or('\u{fffd}');
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

/// One path segment, checked before it is interpolated into a SQL literal.
///
/// Every JSON path segment ends up inside a SQL *string literal* (`'$.a.b'`,
/// `'{a,b}'`), so a segment containing a quote or a closing brace can end that
/// literal and splice SQL:
///
///   filter({ "profile.x') OR 1=1 --": { $gt: 1 } })
///     -> json_extract(profile, '$.x') OR 1=1 --') > 1
///
/// The first segment is validated as an identifier; the rest were interpolated
/// raw. This rejects the characters that can change the structure of the
/// surrounding SQL while leaving ordinary keys -- including spaces, hyphens
/// and non-ASCII -- legal. Not an allowlist: JSON keys are unconstrained and
/// restricting them to `[\w-]` would break valid documents.
///
/// `$` is rejected because SQLite and MySQL parse `'$.a'` as a path, so a `$`
/// inside a key is ambiguous with the path syntax rather than a name.
fn json_seg(seg: &str) -> Result<&str> {
    let bad = seg.is_empty()
        || seg.contains('$')
        || seg.chars().any(|c| {
            matches!(
                c,
                '\'' | '"' | '`' | '\\' | ';' | '(' | ')' | '{' | '}' | '[' | ']' | ','
            ) || (c as u32) < 0x20
                || (c as u32) == 0x7f
        });
    if bad {
        return Err(Error::new(format!("Invalid JSON path segment: {}", seg)));
    }
    Ok(seg)
}

pub fn json_path(path: &str, db: Db, cast: Cast) -> Result<String> {
    if path.is_empty() {
        return Ok(String::new());
    }
    let mut it = path.split('.');
    let col = it.next().unwrap_or("");
    let rest: Vec<&str> = it.collect();
    if rest.is_empty() {
        return validate::col(col, db);
    }
    // Validate before anything is interpolated: a segment that survives here
    // is safe in every output shape below (the SQL string and the pg array
    // literal), so the check is done once.
    let rest: Vec<&str> = rest
        .iter()
        .map(|s| json_seg(s))
        .collect::<Result<Vec<_>>>()?;

    let a = rest.join(",");
    let b = format!("$.{}", bracket_numeric(&rest.join(".")));

    match db {
        Db::Pg => {
            let x = format!("({}::jsonb #>> '{{{}}}')", validate::col(col, db)?, a);
            Ok(match cast {
                Cast::Numeric => format!("({})::numeric", x),
                Cast::Int => format!("({})::int", x),
                Cast::Boolean => format!("({})::boolean", x),
                Cast::None => x,
            })
        }
        Db::Mysql => {
            let x = format!(
                "JSON_UNQUOTE(JSON_EXTRACT({}, '{}'))",
                validate::col(col, db)?,
                b
            );
            Ok(match cast {
                Cast::Numeric => format!("CAST({} AS DECIMAL(20,6))", x),
                Cast::Int => format!("CAST({} AS SIGNED)", x),
                _ => x,
            })
        }
        Db::Sqlite => Ok(format!(
            "json_extract({}, '{}')",
            validate::col(col, db)?,
            b
        )),
    }
}

/// The same, written into a buffer the caller already owns.
pub fn write_json_path(out: &mut String, path: &str, db: Db, cast: Cast) -> Result<()> {
    if path.is_empty() {
        return Ok(());
    }
    let mut it = path.split('.');
    let col = it.next().unwrap_or("");
    let rest: Vec<&str> = it.collect();
    if rest.is_empty() {
        out.push_str(&validate::col(col, db)?);
        return Ok(());
    }
    // The same rule as `json_path`: these segments are interpolated into
    // string literals by every branch below.
    let rest: Vec<&str> = rest
        .iter()
        .map(|s| json_seg(s))
        .collect::<Result<Vec<_>>>()?;

    let a = rest.join(",");
    let b = format!("$.{}", bracket_numeric(&rest.join(".")));

    match db {
        Db::Pg => {
            // A cast wraps the extraction once more: the original writes
            // `((col::jsonb #>> '{a}'))::numeric`.
            if cast != Cast::None {
                out.push('(');
            }
            out.push('(');
            out.push_str(&validate::col(col, db)?);
            out.push_str("::jsonb #>> '{");
            out.push_str(&a);
            out.push_str("}')");
            if cast != Cast::None {
                out.push(')');
                match cast {
                    Cast::Numeric => out.push_str("::numeric"),
                    Cast::Int => out.push_str("::int"),
                    Cast::Boolean => out.push_str("::boolean"),
                    Cast::None => {}
                }
            }
        }
        Db::Mysql => {
            // A numeric or an integer cast wraps the extraction:
            // `CAST(JSON_UNQUOTE(...) AS ...)`. A boolean one does not:
            // the original reads a boolean as the extraction itself.
            if matches!(cast, Cast::Numeric | Cast::Int) {
                out.push_str("CAST(");
            }
            out.push_str("JSON_UNQUOTE(JSON_EXTRACT(");
            out.push_str(&validate::col(col, db)?);
            out.push_str(", '");
            out.push_str(&b);
            out.push_str("'))");
            match cast {
                Cast::Numeric => out.push_str(" AS DECIMAL(20,6))"),
                Cast::Int => out.push_str(" AS SIGNED)"),
                _ => {}
            }
        }
        Db::Sqlite => {
            out.push_str("json_extract(");
            out.push_str(&validate::col(col, db)?);
            out.push_str(", '");
            out.push_str(&b);
            out.push_str("')");
        }
    }
    Ok(())
}

fn build_val(v: &Value, db: Db) -> Result<String> {
    if v.is_null() {
        return Ok("NULL".to_string());
    }
    if v.is_object() || v.is_array() {
        let j = to_json(v).replace('\'', "''");
        return Ok(match db {
            Db::Pg => format!("'{}'::jsonb", j),
            Db::Mysql => format!("CAST('{}' AS JSON)", j),
            Db::Sqlite => format!("json('{}')", j),
        });
    }
    Ok(match db {
        // to_jsonb() is polymorphic, so an untyped SQL literal ('Nice' from a
        // string) makes Postgres reject the statement with "could not
        // determine polymorphic type". Numbers and booleans carry their own
        // type.
        Db::Pg => match v {
            Value::Str(_) => format!("to_jsonb({}::text)", escape(v, db)?),
            _ => format!("to_jsonb({})", escape(v, db)?),
        },
        _ => escape(v, db)?,
    })
}

pub fn json_update(path: &str, value: &Value, db: Db, op: JsonOp) -> Result<Option<String>> {
    let mut it = path.split('.');
    let col = it.next().unwrap_or("");
    let rest: Vec<&str> = it.collect();
    if rest.is_empty() {
        return Ok(None);
    }
    // Same rule as `json_path`: these segments are interpolated into string
    // literals by every branch below.
    let rest: Vec<&str> = rest
        .iter()
        .map(|s| json_seg(s))
        .collect::<Result<Vec<_>>>()?;

    let c = validate::col(col, db)?;
    let a = rest.join(",");
    let b = format!("$.{}", rest.join("."));

    let extract = match db {
        Db::Pg => format!(
            "COALESCE(({}::jsonb #>> '{{{}}}')::numeric, {})",
            c,
            a,
            if op == JsonOp::Mul { 1 } else { 0 }
        ),
        Db::Mysql => format!(
            "COALESCE(JSON_EXTRACT({}, '{}'), {})",
            c,
            b,
            if op == JsonOp::Mul { 1 } else { 0 }
        ),
        Db::Sqlite => format!(
            "COALESCE(json_extract({}, '{}'), {})",
            c,
            b,
            if op == JsonOp::Mul { 1 } else { 0 }
        ),
    };

    if op == JsonOp::Remove {
        return Ok(Some(match db {
            Db::Pg => format!("{} = {}::jsonb #- '{{{}}}'", c, c, a),
            Db::Mysql => format!("{} = JSON_REMOVE({}, '{}')", c, c, b),
            Db::Sqlite => format!("{} = json_remove({}, '{}')", c, c, b),
        }));
    }

    if matches!(op, JsonOp::Inc | JsonOp::Mul) {
        let sign = if op == JsonOp::Inc { "+" } else { "*" };
        let x = format!("{} {} {}", extract, sign, escape(value, db)?);
        return Ok(Some(match db {
            Db::Pg => format!(
                "{} = jsonb_set({}::jsonb, '{{{}}}', to_jsonb({}), true)",
                c, c, a, x
            ),
            Db::Mysql => format!("{} = JSON_SET({}, '{}', {})", c, c, b, x),
            Db::Sqlite => format!("{} = json_set({}, '{}', {})", c, c, b, x),
        }));
    }

    let jv = build_val(value, db)?;
    Ok(Some(match db {
        Db::Pg => format!(
            "{} = jsonb_set(COALESCE({}::jsonb, '{{}}'::jsonb), '{{{}}}', {}, true)",
            c, c, a, jv
        ),
        Db::Mysql => format!("{} = JSON_SET(COALESCE({}, '{{}}'), '{}', {})", c, c, b, jv),
        Db::Sqlite => format!("{} = json_set(COALESCE({}, '{{}}'), '{}', {})", c, c, b, jv),
    }))
}

/// Group dotted `$set` fields per column and emit one JSON_SET per column.
pub fn batch_json_update(fields: &Object, db: Db) -> Result<Vec<String>> {
    let mut by_col: Vec<(String, Vec<(String, Value)>)> = Vec::new();
    let mut regular: Vec<(String, Value)> = Vec::new();

    for (path, value) in fields.iter() {
        if path.contains('.') {
            let col = path.split('.').next().unwrap_or("").to_string();
            match by_col.iter_mut().find(|(c, _)| *c == col) {
                Some((_, entries)) => entries.push((path.clone(), value.clone())),
                None => by_col.push((col, vec![(path.clone(), value.clone())])),
            }
        } else {
            regular.push((path.clone(), value.clone()));
        }
    }

    let mut out: Vec<String> = Vec::new();

    for (k, v) in &regular {
        out.push(format!("{} = {}", validate::col(k, db)?, escape(v, db)?));
    }

    for (col, paths) in &by_col {
        if paths.len() == 1 {
            if let Some(sql) = json_update(&paths[0].0, &paths[0].1, db, JsonOp::Set)? {
                out.push(sql);
            }
        } else if db == Db::Sqlite || db == Db::Mysql {
            let func = if db == Db::Mysql {
                "JSON_SET"
            } else {
                "json_set"
            };
            let mut pairs = Vec::new();
            for (path, value) in paths {
                // The path is interpolated into a SQL string literal, so every
                // segment is checked before it is used.
                let segs: Vec<&str> = path
                    .split('.')
                    .skip(1)
                    .map(|s| json_seg(s))
                    .collect::<Result<Vec<_>>>()?;
                let jp = format!("$.{}", segs.join("."));
                let val = if value.is_object_like() {
                    match db {
                        Db::Mysql => format!("CAST('{}' AS JSON)", to_json(value)),
                        Db::Sqlite => format!("json('{}')", to_json(value)),
                        Db::Pg => format!("'{}'::jsonb", to_json(value)),
                    }
                } else {
                    escape(value, db)?
                };
                pairs.push(format!("'{}', {}", jp, val));
            }
            out.push(format!(
                "{} = {}(COALESCE({}, '{{}}'), {})",
                validate::col(col, db)?,
                func,
                validate::col(col, db)?,
                pairs.join(", ")
            ));
        } else {
            let mut x = format!(
                "COALESCE({}::jsonb, '{{}}'::jsonb)",
                validate::col(col, db)?
            );
            for (path, value) in paths {
                let jp = path.split('.').skip(1).collect::<Vec<_>>().join(",");
                let val = if value.is_object_like() {
                    format!("'{}'::jsonb", to_json(value))
                } else {
                    format!("to_jsonb({})", escape(value, db)?)
                };
                x = format!("jsonb_set({}, '{{{}}}', {}, true)", x, jp, val);
            }
            out.push(format!("{} = {}", validate::col(col, db)?, x));
        }
    }

    Ok(out)
}
