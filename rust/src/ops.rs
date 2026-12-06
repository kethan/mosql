//! Filter, expression and update operators — a direct port of the JS operator
//! tables. Every generated fragment is byte-identical to the JS implementation.

use crate::error::{Error, Result};
use crate::escape::{escape, write_escaped};
use crate::json_path::{batch_json_update, json_path, json_update, Cast, JsonOp};
use crate::validate;
use crate::value::Value;
use crate::Db;
use alloc::string::{String, ToString};
use alloc::vec::Vec;

/// The operator, written into a buffer the caller already owns.
///
/// The SQL builder writes into one string rather than making one per
/// fragment: a query with five conditions used to make a dozen
/// intermediate strings, and the allocations cost more than the parsing.
pub fn write_filter_op(out: &mut String, op: &str, v: &Value, db: Db, f: &str) -> Result<()> {
    match op {
        "$eq" => write_cmp(out, v, db, "=", f),
        "$ne" => write_cmp(out, v, db, "!=", f),
        "$gt" => write_cmp(out, v, db, ">", f),
        "$gte" => write_cmp(out, v, db, ">=", f),
        "$lt" => write_cmp(out, v, db, "<", f),
        "$lte" => write_cmp(out, v, db, "<=", f),

        "$in" => {
            let arr = validate::arr(v, "$in")?;
            if arr.is_empty() {
                out.push_str("= 1 AND 1 = 0");
                return Ok(());
            }
            // MongoDB: $in matches when the field equals any member, and a
            // `null` member also matches documents where the field is absent.
            // SQL has no absent column, so NULL covers it. `IN (NULL)` is never
            // true, so the null member has to be hoisted into its own `IS NULL`
            // branch.
            let has_null = arr.iter().any(|x| x.is_null());
            let rest: Vec<&Value> = arr.iter().filter(|x| !x.is_null()).collect();
            if !has_null {
                out.push_str("IN (");
                write_in_list(out, &rest, db)?;
                out.push(')');
                return Ok(());
            }
            if rest.is_empty() {
                out.push_str(f);
                out.push_str(" IS NULL");
                return Ok(());
            }
            out.push('(');
            out.push_str(f);
            out.push_str(" IN (");
            write_in_list(out, &rest, db)?;
            out.push_str(") OR ");
            out.push_str(f);
            out.push_str(" IS NULL)");
            Ok(())
        }
        "$nin" => {
            let arr = validate::arr(v, "$nin")?;
            if arr.is_empty() {
                out.push_str("= 1 OR 1 = 1");
                return Ok(());
            }
            // $nin is "not any of these". MongoDB is null-safe here: a document
            // whose field is null (or missing) does NOT match $nin unless null
            // is listed. `NOT IN (10)` is never true for NULL, so the field has
            // to be tested first.
            let has_null = arr.iter().any(|x| x.is_null());
            let rest: Vec<&Value> = arr.iter().filter(|x| !x.is_null()).collect();
            if has_null {
                // null is explicitly excluded, so only non-null values outside
                // the list match.
                if rest.is_empty() {
                    out.push_str(f);
                    out.push_str(" IS NOT NULL");
                    return Ok(());
                }
                out.push('(');
                out.push_str(f);
                out.push_str(" IS NOT NULL AND ");
                out.push_str(f);
                out.push_str(" NOT IN (");
                write_in_list(out, &rest, db)?;
                out.push_str("))");
                return Ok(());
            }
            // NULL beats NOT IN (NULL), so a null value has to be matched
            // explicitly: MongoDB returns such documents because null != 10.
            out.push('(');
            out.push_str(f);
            out.push_str(" IS NULL OR ");
            out.push_str(f);
            out.push_str(" NOT IN (");
            write_in_list(out, &rest, db)?;
            out.push_str("))");
            Ok(())
        }

        "$like" => {
            out.push_str("LIKE ");
            write_escaped(out, v, db)
        }
        "$ilike" => {
            if db == Db::Pg {
                out.push_str("ILIKE ");
            } else {
                out.push_str("LIKE LOWER(");
                write_escaped(out, v, db)?;
                out.push(')');
                return Ok(());
            }
            write_escaped(out, v, db)
        }
        "$nilike" => {
            if db == Db::Pg {
                out.push_str("NOT ILIKE ");
            } else {
                out.push_str("NOT LIKE LOWER(");
                write_escaped(out, v, db)?;
                out.push(')');
                return Ok(());
            }
            write_escaped(out, v, db)
        }
        "$nlike" => {
            out.push_str("NOT LIKE ");
            write_escaped(out, v, db)
        }

        "$regex" => {
            let p = v.to_js_string();
            if p.encode_utf16().count() > 1000 {
                return Err(Error::new("Regex pattern too long (max 1000 chars)"));
            }
            if db == Db::Sqlite {
                let like = if p.starts_with('^') && p.ends_with('$') {
                    p[1..p.len() - 1].to_string()
                } else if let Some(rest) = p.strip_prefix('^') {
                    format!("{}%", rest)
                } else if let Some(rest) = p.strip_suffix('$') {
                    format!("%{}", rest)
                } else {
                    format!("%{}%", p.replace(".*", ""))
                };
                out.push_str("LIKE ");
                return write_escaped(out, &Value::Str(like), db);
            }
            out.push_str(if db == Db::Pg { "~ " } else { "REGEXP " });
            write_escaped(out, &Value::Str(p), db)
        }

        "$exists" => {
            out.push_str(if v.is_truthy() {
                "IS NOT NULL"
            } else {
                "IS NULL"
            });
            Ok(())
        }

        "$between" => {
            let arr = v
                .as_array()
                .ok_or_else(|| Error::new("$between requires [min, max]"))?;
            if arr.len() != 2 {
                return Err(Error::new("$between requires [min, max]"));
            }
            out.push_str("BETWEEN ");
            write_escaped(out, &arr[0], db)?;
            out.push_str(" AND ");
            write_escaped(out, &arr[1], db)
        }

        "$mod" => {
            let arr = v
                .as_array()
                .ok_or_else(|| Error::new("$mod requires [divisor, remainder]"))?;
            if arr.len() != 2 {
                return Err(Error::new("$mod requires [divisor, remainder]"));
            }
            out.push_str("% ");
            out.push_str(&arr[0].to_js_string());
            out.push_str(" = ");
            out.push_str(&arr[1].to_js_string());
            Ok(())
        }

        _ => Err(Error::new(format!("Unknown operator: {}", op))),
    }
}

/// The list inside `IN (...)`.
///
/// The parentheses are the caller's: `$in` and `$nin` wrap the list in their
/// own predicate, so this writes only the members.
fn write_in_list(out: &mut String, items: &[&Value], db: Db) -> Result<()> {
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push_str(", ");
        }
        write_escaped(out, item, db)?;
    }
    Ok(())
}

/// A comparison, with MongoDB's NULL semantics.
///
/// `$ne` must also match rows where the column is NULL: MongoDB treats a null
/// or missing value as "not equal to 10", while SQL's `!=` yields NULL and
/// drops the row. `IS NULL OR !=` restores the MongoDB meaning. The other
/// comparisons keep plain SQL semantics, which already agree (NULL never
/// satisfies >, <, ...).
fn write_cmp(out: &mut String, v: &Value, db: Db, op: &str, f: &str) -> Result<()> {
    if v.is_null() {
        return match op {
            "=" => {
                out.push_str("IS NULL");
                Ok(())
            }
            "!=" => {
                out.push_str("IS NOT NULL");
                Ok(())
            }
            _ => {
                out.push_str(op);
                out.push(' ');
                write_escaped(out, v, db)
            }
        };
    }
    if op == "!=" {
        out.push_str("IS NULL OR ");
        out.push_str(f);
        out.push_str(" != ");
        return write_escaped(out, v, db);
    }
    out.push_str(op);
    out.push(' ');
    write_escaped(out, v, db)
}

fn join_args(
    args: &[Value],
    expr: &mut dyn FnMut(&Value) -> Result<String>,
) -> Result<Vec<String>> {
    let mut out = Vec::with_capacity(args.len());
    for a in args {
        out.push(expr(a)?);
    }
    Ok(out)
}

pub fn expr_op(
    op: &str,
    args: &[Value],
    db: Db,
    expr: &mut dyn FnMut(&Value) -> Result<String>,
) -> Result<String> {
    match op {
        // Arithmetic
        "$add" => {
            let parts = join_args(args, expr)?;
            Ok(format!("({})", parts.join(" + ")))
        }
        "$subtract" => {
            let parts = join_args(args, expr)?;
            Ok(format!("({})", parts.join(" - ")))
        }
        "$multiply" => {
            let parts = join_args(args, expr)?;
            Ok(format!("({})", parts.join(" * ")))
        }
        "$divide" => Ok(format!(
            "({} * 1.0 / NULLIF({}, 0))",
            expr(&args[0])?,
            expr(&args[1])?
        )),
        "$mod" => Ok(format!("({} % {})", expr(&args[0])?, expr(&args[1])?)),
        "$abs" => Ok(format!("ABS({})", expr(&args[0])?)),
        "$ceil" => Ok(format!("CEIL({})", expr(&args[0])?)),
        "$floor" => Ok(format!("FLOOR({})", expr(&args[0])?)),
        "$round" => {
            let n = expr(&args[0])?;
            let p = match args.get(1) {
                Some(v) => expr(v)?,
                None => "0".to_string(),
            };
            Ok(format!("ROUND({}, {})", n, p))
        }
        "$pow" => Ok(format!("POWER({}, {})", expr(&args[0])?, expr(&args[1])?)),
        "$sqrt" => Ok(format!("SQRT({})", expr(&args[0])?)),

        // String
        "$concat" => {
            let parts = join_args(args, expr)?;
            Ok(if db == Db::Pg || db == Db::Mysql {
                format!("CONCAT({})", parts.join(", "))
            } else {
                format!("({})", parts.join(" || "))
            })
        }
        "$upper" => Ok(format!("UPPER({})", expr(&args[0])?)),
        "$lower" => Ok(format!("LOWER({})", expr(&args[0])?)),
        "$substr" => {
            let s = expr(&args[0])?;
            let st = format!("({} + 1)", expr(&args[1])?);
            match args.get(2) {
                Some(l) => Ok(format!("SUBSTRING({}, {}, {})", s, st, expr(l)?)),
                None => Ok(format!("SUBSTRING({}, {})", s, st)),
            }
        }
        "$trim" => Ok(format!("TRIM({})", expr(&args[0])?)),
        "$ltrim" => Ok(format!("LTRIM({})", expr(&args[0])?)),
        "$rtrim" => Ok(format!("RTRIM({})", expr(&args[0])?)),
        "$strLen" => Ok(format!("LENGTH({})", expr(&args[0])?)),
        "$replace" => Ok(format!(
            "REPLACE({}, {}, {})",
            expr(&args[0])?,
            expr(&args[1])?,
            expr(&args[2])?
        )),

        // Aggregates
        "$sum" => {
            if args.first().and_then(|v| v.as_f64()) == Some(1.0) {
                Ok("COUNT(*)".to_string())
            } else {
                Ok(format!("SUM({})", expr(&args[0])?))
            }
        }
        "$avg" => {
            let x = format!("AVG({})", expr(&args[0])?);
            Ok(if db == Db::Mysql {
                format!("CAST({} AS DOUBLE)", x)
            } else {
                x
            })
        }
        "$min" => {
            if args.len() == 1 {
                Ok(format!("MIN({})", expr(&args[0])?))
            } else {
                let parts = join_args(args, expr)?;
                Ok(if db == Db::Sqlite {
                    format!("MIN({})", parts.join(", "))
                } else {
                    format!("LEAST({})", parts.join(", "))
                })
            }
        }
        "$max" => {
            if args.len() == 1 {
                Ok(format!("MAX({})", expr(&args[0])?))
            } else {
                let parts = join_args(args, expr)?;
                Ok(if db == Db::Sqlite {
                    format!("MAX({})", parts.join(", "))
                } else {
                    format!("GREATEST({})", parts.join(", "))
                })
            }
        }
        "$count" => Ok("COUNT(*)".to_string()),
        "$stdDevPop" => Ok(format!("STDDEV_POP({})", expr(&args[0])?)),
        "$stdDevSamp" => Ok(format!("STDDEV_SAMP({})", expr(&args[0])?)),

        // Comparison
        "$eq" => Ok(format!("({} = {})", expr(&args[0])?, expr(&args[1])?)),
        "$ne" => Ok(format!("({} <> {})", expr(&args[0])?, expr(&args[1])?)),
        "$gt" => Ok(format!("({} > {})", expr(&args[0])?, expr(&args[1])?)),
        "$gte" => Ok(format!("({} >= {})", expr(&args[0])?, expr(&args[1])?)),
        "$lt" => Ok(format!("({} < {})", expr(&args[0])?, expr(&args[1])?)),
        "$lte" => Ok(format!("({} <= {})", expr(&args[0])?, expr(&args[1])?)),
        "$cmp" => {
            let x = expr(&args[0])?;
            let y = expr(&args[1])?;
            Ok(format!(
                "CASE WHEN {x} < {y} THEN -1 WHEN {x} > {y} THEN 1 ELSE 0 END"
            ))
        }

        // Array
        "$in" => {
            if args.len() != 2 || !args[1].is_array() {
                return Err(Error::new("$in requires [value, array]"));
            }
            let items = args[1].as_array().unwrap();
            let parts = join_args(items, expr)?;
            Ok(format!("({} IN ({}))", expr(&args[0])?, parts.join(", ")))
        }
        "$nin" => {
            if args.len() != 2 || !args[1].is_array() {
                return Err(Error::new("$nin requires [value, array]"));
            }
            let items = args[1].as_array().unwrap();
            let parts = join_args(items, expr)?;
            Ok(format!(
                "({} NOT IN ({}))",
                expr(&args[0])?,
                parts.join(", ")
            ))
        }
        "$size" => {
            let f = expr(&args[0])?;
            Ok(match db {
                Db::Pg => format!("jsonb_array_length({}::jsonb)", f),
                Db::Mysql => format!("JSON_LENGTH({})", f),
                Db::Sqlite => format!("json_array_length({})", f),
            })
        }

        // Logical
        "$and" => {
            let parts = join_args(args, expr)?;
            Ok(format!("({})", parts.join(" AND ")))
        }
        "$or" => {
            let parts = join_args(args, expr)?;
            Ok(format!("({})", parts.join(" OR ")))
        }
        "$not" => Ok(format!("(NOT {})", expr(&args[0])?)),

        // Conditional
        "$cond" => {
            if args.len() != 3 {
                return Err(Error::new("$cond requires [condition, then, else]"));
            }
            Ok(format!(
                "CASE WHEN {} THEN {} ELSE {} END",
                expr(&args[0])?,
                expr(&args[1])?,
                expr(&args[2])?
            ))
        }
        "$ifNull" => Ok(format!(
            "COALESCE({}, {})",
            expr(&args[0])?,
            expr(&args[1])?
        )),
        "$switch" => {
            let cfg = &args[0];
            let branches = match cfg.get("branches") {
                Some(b) if b.is_array() => b.as_array().unwrap().clone(),
                _ => {
                    return Err(Error::new(
                        "$switch requires {branches: [...], default: ...}",
                    ))
                }
            };
            let mut parts = Vec::with_capacity(branches.len());
            for b in &branches {
                let case = match b.get("case") {
                    Some(c) if c.is_truthy() => c.clone(),
                    _ => return Err(Error::new("Branch needs {case, then}")),
                };
                let then = match b.get("then") {
                    Some(t) if t.is_truthy() => t.clone(),
                    _ => return Err(Error::new("Branch needs {case, then}")),
                };
                parts.push(format!("WHEN {} THEN {}", expr(&case)?, expr(&then)?));
            }
            let def = match cfg.get("default") {
                Some(d) => expr(d)?,
                None => "NULL".to_string(),
            };
            Ok(format!("CASE {} ELSE {} END", parts.join(" "), def))
        }
        "$exists" => {
            if args.len() != 2 {
                return Err(Error::new("$exists requires [field, boolean]"));
            }
            Ok(format!(
                "({} {})",
                expr(&args[0])?,
                if args[1].is_truthy() {
                    "IS NOT NULL"
                } else {
                    "IS NULL"
                }
            ))
        }

        // Date / time
        "$year" => date_extract(db, &args[0], expr, "YEAR", "%Y"),
        "$month" => date_extract(db, &args[0], expr, "MONTH", "%m"),
        "$dayOfMonth" => date_extract(db, &args[0], expr, "DAY", "%d"),
        "$dayOfWeek" => {
            let d = expr(&args[0])?;
            Ok(match db {
                Db::Pg => format!("EXTRACT(DOW FROM {}) + 1", d),
                Db::Mysql => format!("DAYOFWEEK({})", d),
                Db::Sqlite => format!("CAST(strftime('%w', {}) AS INTEGER) + 1", d),
            })
        }
        "$hour" => date_extract(db, &args[0], expr, "HOUR", "%H"),
        "$minute" => date_extract(db, &args[0], expr, "MINUTE", "%M"),
        "$second" => date_extract(db, &args[0], expr, "SECOND", "%S"),
        "$week" => date_extract(db, &args[0], expr, "WEEK", "%W"),

        // Type conversion
        "$toString" => Ok(match db {
            Db::Mysql => format!("CAST({} AS CHAR)", expr(&args[0])?),
            _ => format!("CAST({} AS TEXT)", expr(&args[0])?),
        }),
        "$toInt" => Ok(match db {
            Db::Mysql => format!("CAST({} AS SIGNED)", expr(&args[0])?),
            _ => format!("CAST({} AS INTEGER)", expr(&args[0])?),
        }),
        "$toDouble" => {
            let x = expr(&args[0])?;
            Ok(match db {
                Db::Pg => format!("CAST({} AS DOUBLE PRECISION)", x),
                Db::Mysql => format!("CAST({} AS DECIMAL(20,6))", x),
                Db::Sqlite => format!("CAST({} AS REAL)", x),
            })
        }
        "$toBool" => Ok(match db {
            Db::Mysql => format!("IF({}, 1, 0)", expr(&args[0])?),
            _ => format!("CAST({} AS BOOLEAN)", expr(&args[0])?),
        }),
        "$toDate" => Ok(match db {
            Db::Sqlite => format!("datetime({})", expr(&args[0])?),
            Db::Mysql => format!("CAST({} AS DATETIME)", expr(&args[0])?),
            Db::Pg => format!("CAST({} AS TIMESTAMP)", expr(&args[0])?),
        }),

        // Literal
        "$literal" => escape(&args[0], Db::Sqlite),

        _ => Err(Error::new(format!("Unknown expression operator: {}", op))),
    }
}

fn date_extract(
    db: Db,
    arg: &Value,
    expr: &mut dyn FnMut(&Value) -> Result<String>,
    unit: &str,
    fmt: &str,
) -> Result<String> {
    let d = expr(arg)?;
    Ok(match db {
        Db::Pg => format!("EXTRACT({} FROM {})", unit, d),
        Db::Mysql => format!("{}({})", unit, d),
        Db::Sqlite => format!("CAST(strftime('{}', {}) AS INTEGER)", fmt, d),
    })
}

pub fn update_op(op: &str, fields: &crate::value::Object, db: Db) -> Result<Vec<String>> {
    match op {
        "$set" => batch_json_update(fields, db),

        "$inc" | "$mul" => {
            let kind = if op == "$inc" {
                JsonOp::Inc
            } else {
                JsonOp::Mul
            };
            let sign = if op == "$inc" { "+" } else { "*" };
            let mut out = Vec::new();
            for (k, v) in fields.iter() {
                if k.contains('.') {
                    if let Some(sql) = json_update(k, v, db, kind)? {
                        out.push(sql);
                    }
                } else {
                    let c = validate::col(k, db)?;
                    out.push(format!("{} = {} {} {}", c, c, sign, escape(v, db)?));
                }
            }
            Ok(out)
        }

        "$min" | "$max" => {
            let func = if db == Db::Sqlite {
                if op == "$min" {
                    "MIN"
                } else {
                    "MAX"
                }
            } else if op == "$min" {
                "LEAST"
            } else {
                "GREATEST"
            };
            let mut out = Vec::new();
            for (k, v) in fields.iter() {
                let dotted = k.contains('.');
                let field = if dotted {
                    json_path(k, db, Cast::Numeric)?
                } else {
                    validate::col(k, db)?
                };
                if dotted {
                    if let Some(sql) = json_update(k, v, db, JsonOp::Set)? {
                        out.push(sql);
                    }
                } else {
                    out.push(format!(
                        "{} = {}({}, {})",
                        field,
                        func,
                        field,
                        escape(v, db)?
                    ));
                }
            }
            Ok(out)
        }

        "$unset" => {
            let mut out = Vec::new();
            for (k, _) in fields.iter() {
                if k.contains('.') {
                    if let Some(sql) = json_update(k, &Value::Null, db, JsonOp::Remove)? {
                        out.push(sql);
                    }
                } else {
                    out.push(format!("{} = NULL", validate::col(k, db)?));
                }
            }
            Ok(out)
        }

        "$currentDate" => {
            let now = match db {
                Db::Pg => "CURRENT_TIMESTAMP",
                Db::Mysql => "NOW()",
                Db::Sqlite => "datetime('now')",
            };
            let mut out = Vec::new();
            for (k, _) in fields.iter() {
                if k.contains('.') {
                    if let Some(sql) =
                        json_update(k, &Value::Str(now.to_string()), db, JsonOp::Set)?
                    {
                        out.push(sql);
                    }
                } else {
                    out.push(format!("{} = {}", validate::col(k, db)?, now));
                }
            }
            Ok(out)
        }

        "$rename" => {
            let mut out = Vec::new();
            for (old, new) in fields.iter() {
                let new = new.as_str().unwrap_or_default().to_string();
                if old.contains('.') || new.contains('.') {
                    return Err(Error::new("$rename for JSON fields not supported"));
                }
                let o = validate::col(old, db)?;
                let n = validate::col(&new, db)?;
                out.push(format!("{} = {}", n, o));
                out.push(format!("{} = NULL", o));
            }
            Ok(out)
        }

        _ => Err(Error::new(format!("Unknown update operator: {}", op))),
    }
}
