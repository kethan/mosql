//! Turso (libSQL) — HTTPS `/v2/pipeline`, typed `{type,value}` arguments.

use super::*;

/// A Turso pipeline typed argument: `{type,value}` (values ride as strings
/// for integers/floats so JSON's float parsing cannot lose precision).
pub(super) fn to_arg(v: &Val) -> Val {
    let mut o = Obj::new();
    let (typ, value) = match v {
        Val::Null => ("null", Val::Null),
        Val::Bool(b) => (
            "integer",
            Val::Str(String::from(if *b { "1" } else { "0" })),
        ),
        Val::Num(n) => {
            let n = *n;
            if n.is_nan() || n.is_infinite() {
                ("null", Val::Null)
            } else if n >= i64::MIN as f64
                && n < 9_223_372_036_854_775_808.0 // 2^63: the as-i64 saturation edge
                && n == (n as i64) as f64
            {
                ("integer", Val::Str(format!("{}", n as i64)))
            } else {
                ("float", Val::Str(format!("{}", n)))
            }
        }
        Val::Str(s) => ("text", Val::Str(s.clone())),
        Val::Arr(_) | Val::Obj(_) => ("text", Val::Str(json::serialize(v))),
    };
    o.insert(String::from("type"), Val::str(typ));
    o.insert(String::from("value"), value);
    Val::Obj(o)
}

pub(super) fn exec(conn: &Conn, stmts: &[(String, Vec<Val>)]) -> Result<Vec<Step>, String> {
    let payload = build_pipeline(stmts);
    let url = format!("{}/v2/pipeline", conn.base);
    let retry_safe = all_read(stmts);
    let (status, body) = http_post(&url, &bearer_headers(&conn.token), &payload, retry_safe)?;
    if !(200..300).contains(&status) {
        return Err(format!("turso http {}: {}", status, head(&body, 200)));
    }
    parse_pipeline(&body)
}

/// Build the `/v2/pipeline` request body (pure — unit-tested). Arguments
/// arrive raw from the builders and become typed here.
pub(super) fn build_pipeline(stmts: &[(String, Vec<Val>)]) -> String {
    let mut reqs = String::from("[");
    for (i, (sql, args)) in stmts.iter().enumerate() {
        if i > 0 {
            reqs.push(',');
        }
        reqs.push_str("{\"type\":\"execute\",\"stmt\":{\"sql\":");
        reqs.push_str(&json::serialize(&Val::Str(sql.clone())));
        reqs.push_str(",\"args\":[");
        for (j, a) in args.iter().enumerate() {
            if j > 0 {
                reqs.push(',');
            }
            reqs.push_str(&json::serialize(&to_arg(a)));
        }
        reqs.push_str("]}}");
    }
    reqs.push_str(",{\"type\":\"close\"}]");
    format!("{{\"requests\":{}}}", reqs)
}

/// Response cells arrive either raw or wrapped (`{type,value}` — the shape
/// the pipeline API uses for typed values). Unwrap defensively: both forms
/// have been observed in the wild, and a wrong guess here would corrupt
/// every row.
fn normalize_cell(v: Val) -> Val {
    if let Val::Obj(o) = &v {
        if let Some(t) = o.get("type") {
            let raw = o.get("value").cloned().unwrap_or(Val::Null);
            return match as_str(t).unwrap_or("") {
                "null" => Val::Null,
                "integer" | "float" => match raw {
                    Val::Num(_) => raw,
                    Val::Str(s) => s.parse::<f64>().map(Val::Num).unwrap_or(Val::Str(s)),
                    other => other,
                },
                _ => raw,
            };
        }
        if let Some(val) = o.get("value") {
            return val.clone();
        }
    }
    v
}

fn cols_of(v: Option<&Val>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(Val::Arr(a)) = v {
        for c in a {
            match c {
                Val::Str(s) => out.push(s.clone()),
                Val::Obj(o) => {
                    if let Some(n) = o.get("name").and_then(as_str) {
                        out.push(String::from(n));
                    }
                }
                other => out.push(json::serialize(other)),
            }
        }
    }
    out
}

pub(super) fn parse_pipeline(body: &str) -> Result<Vec<Step>, String> {
    let bad = || format!("unexpected turso response: {}", head(body, 200));
    let v = json::parse(body).map_err(|_| bad())?;
    let root = match v {
        Val::Obj(o) => o,
        _ => return Err(bad()),
    };
    let results = match root.get("results") {
        Some(Val::Arr(a)) => a,
        _ => return Err(bad()),
    };
    let mut steps = Vec::new();
    for item in results {
        let ro = match item {
            Val::Obj(o) => o,
            _ => continue,
        };
        let typ = ro.get("type").and_then(as_str).unwrap_or("");
        if typ == "error" {
            let msg = ro
                .get("message")
                .or_else(|| ro.get("error"))
                .or_else(|| ro.get("error_name"))
                .map(|m| match m {
                    Val::Str(s) => s.clone(),
                    other => json::serialize(other),
                })
                .unwrap_or_else(|| head(body, 200));
            return Err(format!("turso error: {}", msg));
        }
        if typ != "ok" {
            continue;
        }
        let resp = match ro.get("response") {
            Some(Val::Obj(o)) => o,
            _ => continue,
        };
        if resp.get("type").and_then(as_str).unwrap_or("") != "execute" {
            continue; // "close" and friends
        }
        let result = match resp.get("result") {
            Some(Val::Obj(o)) => o,
            _ => continue,
        };
        let cols = cols_of(result.get("cols"));
        let mut rows: Vec<Vec<Val>> = Vec::new();
        if let Some(Val::Arr(rr)) = result.get("rows") {
            for row in rr {
                if let Val::Arr(cells) = row {
                    rows.push(cells.iter().cloned().map(normalize_cell).collect());
                }
            }
        }
        let affected = result
            .get("affected_row_count")
            .and_then(num_i64)
            .unwrap_or(0);
        steps.push(Step {
            cols,
            rows,
            affected,
        });
    }
    Ok(steps)
}
