//! Cloudflare D1 — `POST /accounts/{acct}/d1/database/{db}/query` with
//! `{sql, params}` (single) or `{batch:[…]}` (one request for N
//! statements). Params are strings per the API reference; SQLite's type
//! affinity converts them back on comparison/insert.

use super::*;

pub(super) fn exec(conn: &Conn, stmts: &[(String, Vec<Val>)]) -> Result<Vec<Step>, String> {
    let url = if conn.base.ends_with("/query") {
        conn.base.clone()
    } else {
        format!("{}/query", conn.base)
    };
    let body = if stmts.len() == 1 {
        let (sql, args) = &stmts[0];
        format!(
            "{{\"sql\":{},\"params\":{}}}",
            json::serialize(&Val::Str(sql.clone())),
            params_json(args)
        )
    } else {
        let mut batch = String::from("{\"batch\":[");
        for (i, (sql, args)) in stmts.iter().enumerate() {
            if i > 0 {
                batch.push(',');
            }
            batch.push_str(&format!(
                "{{\"sql\":{},\"params\":{}}}",
                json::serialize(&Val::Str(sql.clone())),
                params_json(args)
            ));
        }
        batch.push_str("]}");
        batch
    };
    let retry_safe = all_read(stmts);
    let (status, resp) = http_post(&url, &bearer_headers(&conn.token), &body, retry_safe)?;
    parse_response(status, &resp, stmts.len())
}

/// D1's `params` are `array of string` (null rides as JSON null).
fn params_json(args: &[Val]) -> String {
    let mut out = String::from("[");
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        match a {
            Val::Null => out.push_str("null"),
            Val::Bool(b) => {
                out.push_str(&json::serialize(&Val::Str(String::from(
                    if *b { "1" } else { "0" },
                ))))
            }
            Val::Num(n) => out.push_str(&json::serialize(&Val::Str(num_text(*n)))),
            Val::Str(s) => out.push_str(&json::serialize(&Val::Str(s.clone()))),
            other => out.push_str(&json::serialize(&Val::Str(json::serialize(other)))),
        }
    }
    out.push(']');
    out
}

fn parse_response(status: i32, body: &str, n_stmts: usize) -> Result<Vec<Step>, String> {
    let bad = || format!("unexpected d1 response: {}", head(body, 200));
    let v = json::parse(body).map_err(|_| bad())?;
    let root = match v {
        Val::Obj(o) => o,
        _ => return Err(bad()),
    };
    // Top-level errors carry the failure on both 2xx and 4xx.
    if let Some(Val::Arr(errs)) = root.get("errors") {
        if !errs.is_empty() {
            let msgs: Vec<String> = errs
                .iter()
                .filter_map(|e| match e {
                    Val::Obj(o) => o.get("message").map(|m| match m {
                        Val::Str(s) => s.clone(),
                        other => json::serialize(other),
                    }),
                    Val::Str(s) => Some(s.clone()),
                    _ => None,
                })
                .collect();
            if !msgs.is_empty() {
                return Err(format!("d1 error: {}", msgs.join("; ")));
            }
        }
    }
    if root.get("success") == Some(&Val::Bool(false)) {
        return Err(format!("d1 error: {}", head(body, 200)));
    }
    let items = match root.get("result") {
        Some(Val::Arr(a)) => a,
        _ => {
            if !(200..300).contains(&status) {
                return Err(format!("d1 http {}: {}", status, head(body, 200)));
            }
            return Err(bad());
        }
    };
    if items.len() != n_stmts {
        return Err(format!(
            "d1 returned {} results for {} statements",
            items.len(),
            n_stmts
        ));
    }
    let mut steps = Vec::new();
    for item in items {
        let ro = match item {
            Val::Obj(o) => o,
            _ => return Err(bad()),
        };
        if ro.get("success") == Some(&Val::Bool(false)) {
            return Err(format!("d1 error: {}", head(body, 200)));
        }
        let affected = match ro.get("meta") {
            Some(Val::Obj(m)) => m.get("changes").and_then(num_i64).unwrap_or(0),
            _ => 0,
        };
        // Row-objects: columns from the first row's keys, values by name.
        let rows_v = match ro.get("results") {
            Some(Val::Arr(a)) => a.clone(),
            _ => Vec::new(),
        };
        steps.push(step_from_objects(&rows_v, affected));
    }
    Ok(steps)
}

fn step_from_objects(items: &[Val], affected: i64) -> Step {
    let mut cols: Vec<String> = Vec::new();
    if let Some(Val::Obj(first)) = items.first() {
        for (k, _) in first.iter() {
            cols.push(k.clone());
        }
    }
    let rows: Vec<Vec<Val>> = items
        .iter()
        .map(|it| match it {
            Val::Obj(o) => cols
                .iter()
                .map(|c| o.get(c).cloned().unwrap_or(Val::Null))
                .collect(),
            _ => cols.iter().map(|_| Val::Null).collect(),
        })
        .collect();
    Step {
        cols,
        rows,
        affected,
    }
}

#[cfg(test)]
mod tests {
    use super::super::mock_one;
    use super::super::test_conn;
    use super::*;

    #[test]
    fn params_are_strings() {
        assert_eq!(
            params_json(&[Val::Num(42.0), Val::Bool(false), Val::Null, Val::str("x")]),
            r#"["42","0",null,"x"]"#
        );
    }

    #[test]
    fn parses_row_objects_and_errors() {
        let ok = r#"{"errors":[],"messages":[],"success":true,
            "result":[{"results":[{"_id":"a","age":36}],"meta":{"changes":0},"success":true}]}"#;
        let steps = parse_response(200, ok, 1).unwrap();
        assert_eq!(steps[0].cols, vec!["_id", "age"]);
        assert_eq!(steps[0].rows[0][1], Val::Num(36.0));

        let body = {
            let mut m = Obj::new();
            m.insert(String::from("changes"), Val::Num(3.0));
            let mut rr = Obj::new();
            rr.insert(String::from("results"), Val::Arr(Vec::new()));
            rr.insert(String::from("meta"), Val::Obj(m));
            let mut r = Obj::new();
            r.insert(String::from("success"), Val::Bool(true));
            r.insert(String::from("result"), Val::Arr(vec![Val::Obj(rr)]));
            r.insert(String::from("errors"), Val::Arr(Vec::new()));
            json::serialize(&Val::Obj(r))
        };
        let steps = parse_response(200, &body, 1).unwrap();
        assert_eq!(steps[0].affected, 3);

        let err =
            parse_response(400, r#"{"errors":[{"code":1,"message":"no such table: nope"}],"success":false,"result":null}"#, 1)
                .unwrap_err();
        assert!(err.contains("no such table: nope"), "err={}", err);
    }

    #[test]
    fn batch_bodies_and_roundtrip() {
        // Two statements → one batch request.
        let respond = r#"{"errors":[],"success":true,"result":[
            {"results":[],"meta":{"changes":0},"success":true},
            {"results":[{"n":1}],"meta":{"changes":1},"success":true}]}"#;
        let (base, h) = mock_one(
            "/query",
            &[
                ("headers", "Authorization: Bearer test-token"),
                ("body", "\"batch\":["),
                ("body", "\"sql\":\"INSERT INTO \\\"t\\\" VALUES (?)\""),
                ("body", "\"params\":[\"5\"]"),
            ],
            respond,
        );
        let conn = test_conn(Provider::D1, base, Dialect::sqlite());
        let steps = exec(
            &conn,
            &[
                (String::from("INSERT INTO \"t\" VALUES (?)"), vec![Val::Num(5.0)]),
                (String::from("SELECT 1 AS n"), Vec::new()),
            ],
        )
        .unwrap();
        h.join().unwrap();
        assert_eq!(steps[1].rows[0][0], Val::Num(1.0));
        assert_eq!(steps[1].affected, 1);
    }
}
