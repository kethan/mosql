//! Neon — HTTP `/sql`: `{query, params}` with `$1..$n` placeholders, or
//! `{queries:[…]}` for a batch (one non-interactive transaction). We ask
//! for `Neon-Array-Mode` + `Neon-Raw-Text-Output` exactly like the official
//! driver, so rows come back as arrays of text and we cast by `dataTypeID`.
//! Also speaks the same protocol on Xata's `/sql` proxy and Layerbase's
//! `api.cloud.layerbase.dev/sql` (both documented as wire-compatible).

use super::*;

pub(super) fn exec(conn: &Conn, stmts: &[(String, Vec<Val>)]) -> Result<Vec<Step>, String> {
    let url = if conn.base.ends_with("/sql") {
        conn.base.clone()
    } else {
        format!("{}/sql", conn.base)
    };
    let body = if stmts.len() == 1 {
        let (sql, args) = &stmts[0];
        single_body(sql, args)?
    } else {
        let mut qs = String::from("{\"queries\":[");
        for (i, (sql, args)) in stmts.iter().enumerate() {
            if i > 0 {
                qs.push(',');
            }
            qs.push_str(&single_body(sql, args)?);
        }
        qs.push_str("]}");
        qs
    };
    let retry_safe = all_read(stmts);
    let (status, resp) = http_post(&url, &headers(conn), &body, retry_safe)?;
    parse_response(status, &resp, stmts.len())
}

fn headers(conn: &Conn) -> String {
    let mut h = String::from("Content-Type: application/json\r\n");
    if conn.token.starts_with("postgres://") || conn.token.starts_with("postgresql://") {
        h.push_str(&format!("Neon-Connection-String: {}\r\n", conn.token));
    } else {
        h.push_str(&format!("Authorization: Bearer {}\r\n", conn.token));
    }
    // Raw text + array mode: the shape documented by the official driver.
    h.push_str("Neon-Array-Mode: true\r\n");
    h.push_str("Neon-Raw-Text-Output: true\r\n");
    h
}

/// `?` → `$1..$n` (placeholders only — quoted regions are skipped).
fn pg_sql(sql: &str) -> Result<(String, usize), String> {
    map_placeholders(sql, |i| format!("${}", i + 1))
}

fn single_body(sql: &str, args: &[Val]) -> Result<String, String> {
    let (pg, n) = pg_sql(sql)?;
    if n != args.len() {
        return Err(format!(
            "internal: statement has {} placeholders but {} arguments",
            n,
            args.len()
        ));
    }
    let mut params = String::from("[");
    for (i, a) in args.iter().enumerate() {
        if i > 0 {
            params.push(',');
        }
        params.push_str(&json::serialize(a));
    }
    params.push(']');
    Ok(format!(
        "{{\"query\":{},\"params\":{}}}",
        json::serialize(&Val::Str(pg)),
        params
    ))
}

fn parse_response(status: i32, body: &str, n_stmts: usize) -> Result<Vec<Step>, String> {
    if status == 400 {
        // Neon returns JSON {message, …} for SQL errors on 400.
        let msg = json::parse(body).ok().and_then(|v| match v {
            Val::Obj(o) => o.get("message").map(|m| match m {
                Val::Str(s) => s.clone(),
                other => json::serialize(other),
            }),
            _ => None,
        });
        return Err(format!(
            "neon error: {}",
            msg.unwrap_or_else(|| head(body, 200))
        ));
    }
    if !(200..300).contains(&status) {
        return Err(format!("neon http {}: {}", status, head(body, 200)));
    }
    let bad = || format!("unexpected neon response: {}", head(body, 200));
    let v = json::parse(body).map_err(|_| bad())?;
    let items: Vec<Val> = match &v {
        Val::Obj(o) => match o.get("results") {
            Some(Val::Arr(a)) => a.clone(),
            _ => vec![v.clone()],
        },
        _ => return Err(bad()),
    };
    if items.len() != n_stmts {
        return Err(format!(
            "neon returned {} results for {} statements",
            items.len(),
            n_stmts
        ));
    }
    let mut steps = Vec::new();
    for item in items {
        steps.push(step_from_result(item)?);
    }
    Ok(steps)
}

fn step_from_result(item: Val) -> Result<Step, String> {
    let o = match item {
        Val::Obj(o) => o,
        _ => return Err(String::from("unexpected neon result entry")),
    };
    let mut cols: Vec<String> = Vec::new();
    let mut oids: Vec<i64> = Vec::new();
    if let Some(Val::Arr(fields)) = o.get("fields") {
        for f in fields {
            if let Val::Obj(fo) = f {
                cols.push(
                    fo.get("name")
                        .and_then(as_str)
                        .unwrap_or("")
                        .to_string(),
                );
                oids.push(fo.get("dataTypeID").and_then(num_i64).unwrap_or(0));
            }
        }
    }
    let mut rows: Vec<Vec<Val>> = Vec::new();
    if let Some(Val::Arr(rr)) = o.get("rows") {
        for r in rr {
            match r {
                Val::Arr(cells) => {
                    let row = cells
                        .iter()
                        .enumerate()
                        .map(|(i, c)| cast_pg(oids.get(i).copied().unwrap_or(0), c.clone()))
                        .collect();
                    rows.push(row);
                }
                Val::Obj(map) => {
                    // Defensive: object rows (JSON mode) by column name.
                    let row = cols
                        .iter()
                        .map(|c| map.get(c).cloned().unwrap_or(Val::Null))
                        .collect();
                    rows.push(row);
                }
                _ => {}
            }
        }
    }
    let affected = o.get("rowCount").and_then(num_i64).unwrap_or(rows.len() as i64);
    Ok(Step {
        cols,
        rows,
        affected,
    })
}

/// Raw-text cell → Val by PostgreSQL type OID (text mode from the server).
fn cast_pg(oid: i64, v: Val) -> Val {
    match v {
        Val::Str(s) => match oid {
            16 => Val::Bool(matches!(
                s.as_str(),
                "t" | "true" | "y" | "yes" | "on" | "1"
            )),
            20 | 21 | 23 | 26 => s
                .parse::<i64>()
                .map(|n| Val::Num(n as f64))
                .unwrap_or(Val::Str(s)),
            700 | 701 | 1700 => s.parse::<f64>().map(Val::Num).unwrap_or(Val::Str(s)),
            114 | 3802 => json::parse(&s).unwrap_or(Val::Str(s)),
            _ => Val::Str(s),
        },
        other => other, // server ignored raw-text; JSON values pass through
    }
}

#[cfg(test)]
mod tests {
    use super::super::mock_one;
    use super::super::test_conn;
    use super::*;

    #[test]
    fn renumbers_placeholders_but_skips_quoted_regions() {
        assert_eq!(
            pg_sql(r#"SELECT * FROM "t" WHERE "a" = ? AND b = ?"#).unwrap().0,
            r#"SELECT * FROM "t" WHERE "a" = $1 AND b = $2"#
        );
        // A `?` inside an identifier is not a placeholder.
        assert_eq!(
            pg_sql(r#"SELECT "weird?" FROM t WHERE x = ?"#).unwrap().0,
            r#"SELECT "weird?" FROM t WHERE x = $1"#
        );
        // Count mismatch is an error, never a silent drop.
        let err = single_body("SELECT ?", &[]).unwrap_err();
        assert!(err.contains("1 placeholders but 0"), "err={}", err);
    }

    #[test]
    fn body_carries_json_params() {
        let body = single_body(
            "SELECT * FROM t WHERE a = ? AND b = ?",
            &[Val::str("x"), Val::Num(42.0)],
        )
        .unwrap();
        assert!(body.contains("\"params\":[\"x\",42]"), "body={}", body);
        let body = single_body("INSERT INTO t VALUES (?)", &[Val::Bool(true)]).unwrap();
        assert!(body.contains("\"params\":[true]"), "body={}", body);
    }

    #[test]
    fn parses_text_mode_single_and_batch() {
        let single = r#"{"fields":[{"name":"ok","dataTypeID":16},{"name":"n","dataTypeID":21},
            {"name":"x","dataTypeID":701},{"name":"j","dataTypeID":114}],
            "rows":[["t","7","1.5","{\"a\":1}"]],"rowCount":1}"#;
        let steps = parse_response(200, single, 1).unwrap();
        assert_eq!(steps[0].cols, vec!["ok", "n", "x", "j"]);
        assert_eq!(steps[0].rows[0][0], Val::Bool(true));
        assert_eq!(steps[0].rows[0][1], Val::Num(7.0));
        assert_eq!(steps[0].rows[0][2], Val::Num(1.5));
        assert_eq!(
            steps[0].rows[0][3],
            json::parse(r#"{"a":1}"#).unwrap()
        );
        assert_eq!(steps[0].affected, 1);

        let batch = r#"{"results":[
            {"fields":[{"name":"a","dataTypeID":23}],"rows":[[1]],"rowCount":1},
            {"fields":[],"rows":[],"rowCount":2}]}"#;
        let steps = parse_response(200, batch, 2).unwrap();
        assert_eq!(steps.len(), 2);
        assert_eq!(steps[1].affected, 2);

        let err = parse_response(200, batch, 1).unwrap_err();
        assert!(err.contains("2 results for 1"), "err={}", err);
    }

    #[test]
    fn surfaces_sql_errors() {
        let err = parse_response(400, r#"{"message":"relation \"nope\" does not exist"}"#, 1)
            .unwrap_err();
        assert!(err.contains("relation \"nope\""), "err={}", err);
        let err = parse_response(503, "unavailable", 1).unwrap_err();
        assert!(err.contains("neon http 503"), "err={}", err);
    }

    /// Full round-trip through the FFI: url, auth headers, body, parse.
    #[test]
    fn roundtrips_through_the_mock() {
        let respond = r#"{"fields":[{"name":"n","dataTypeID":23}],"rows":[[7]],"rowCount":1}"#;
        let (base, h) = mock_one(
            "/sql",
            &[
                ("headers", "Neon-Connection-String: postgresql://u@h/db"),
                ("headers", "Neon-Array-Mode: true"),
                ("body", "\"query\":\"SELECT * FROM \\\"t\\\" WHERE \\\"a\\\" = $1\""),
                ("body", "\"params\":[5]"),
            ],
            respond,
        );
        let mut conn = test_conn(Provider::Neon, base, Dialect::postgres());
        conn.token = String::from("postgresql://u@h/db");
        let steps = exec(
            &conn,
            &[(
                String::from("SELECT * FROM \"t\" WHERE \"a\" = ?"),
                vec![Val::Num(5.0)],
            )],
        )
        .unwrap();
        h.join().unwrap();
        assert_eq!(steps[0].rows[0][0], Val::Num(7.0));
    }
}
