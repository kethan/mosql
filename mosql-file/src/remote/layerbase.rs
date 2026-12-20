//! Layerbase — unified HTTP query API: `POST /v1/databases/:id/query` with
//! `{"query": "<sql>"}` and a Bearer `sk_…` key (account or per-database).
//! The service takes a complete SQL string only, so `?` becomes an escaped
//! literal via the inline path; dialect comes from the target's `dialect`
//! field (postgres default, mysql, sqlite). Response:
//! `{columns:[…], rows:[[…]], rowCount:N}`. Queries are capped at 10240
//! characters by the service — we check before sending.
//!
//! Layerbase also exposes wire-compatible Neon (`api.cloud.layerbase.dev/sql`)
//! and PlanetScale (`psUrl`) endpoints; targets for those use `type:
//! "neon"` / `"planetscale"` with Layerbase urls instead.

use super::*;

/// Service-side cap documented by Layerbase.
const QUERY_CAP: usize = 10240;

pub(super) fn exec(conn: &Conn, stmts: &[(String, Vec<Val>)]) -> Result<Vec<Step>, String> {
    let url = if conn.base.ends_with("/query") {
        conn.base.clone()
    } else {
        format!("{}/query", conn.base)
    };
    let headers = bearer_headers(&conn.token);
    let retry_safe = all_read(stmts);
    let mut steps = Vec::new();
    for (sql, args) in stmts {
        let inlined = inline_stmt(&conn.dialect, sql, args)?;
        let chars = inlined.chars().count();
        if chars > QUERY_CAP {
            return Err(format!(
                "layerbase query is {} characters; the service caps queries at {}",
                chars, QUERY_CAP
            ));
        }
        let body = format!(
            "{{\"query\":{}}}",
            json::serialize(&Val::Str(inlined))
        );
        let (status, resp) = http_post(&url, &headers, &body, retry_safe)?;
        steps.push(parse_response(status, &resp)?);
    }
    Ok(steps)
}

fn parse_response(status: i32, body: &str) -> Result<Step, String> {
    let bad = || format!("unexpected layerbase response: {}", head(body, 200));
    let v = json::parse(body).map_err(|_| bad())?;
    let root = match v {
        Val::Obj(o) => o,
        _ => return Err(bad()),
    };
    // Errors return {"error": "…"} (with a machine-readable code sometimes).
    if let Some(err) = root.get("error") {
        let msg = match err {
            Val::Str(s) => s.clone(),
            other => json::serialize(other),
        };
        return Err(format!("layerbase error: {}", msg));
    }
    if !(200..300).contains(&status) {
        return Err(format!("layerbase http {}: {}", status, head(body, 200)));
    }
    let mut cols: Vec<String> = Vec::new();
    if let Some(Val::Arr(cc)) = root.get("columns") {
        for c in cc {
            if let Val::Str(s) = c {
                cols.push(s.clone());
            }
        }
    }
    let mut rows: Vec<Vec<Val>> = Vec::new();
    if let Some(Val::Arr(rr)) = root.get("rows") {
        for r in rr {
            if let Val::Arr(cells) = r {
                rows.push(cells.clone());
            }
        }
    }
    let affected = root.get("rowCount").and_then(num_i64).unwrap_or(rows.len() as i64);
    Ok(Step {
        cols,
        rows,
        affected,
    })
}

#[cfg(test)]
mod tests {
    use super::super::mock_one;
    use super::super::test_conn;
    use super::*;

    #[test]
    fn parses_columns_rows_rowcount() {
        let body = r#"{"columns":["id","email"],"rows":[[1,"ada@example.com"],[2,"grace@example.com"]],"rowCount":2}"#;
        let step = parse_response(200, body).unwrap();
        assert_eq!(step.cols, vec!["id", "email"]);
        assert_eq!(step.rows.len(), 2);
        assert_eq!(step.rows[0][0], Val::Num(1.0));
        assert_eq!(step.rows[0][1], Val::Str(String::from("ada@example.com")));
        assert_eq!(step.affected, 2);

        let err = parse_response(404, r#"{"error":"Database not found","code":"not_found"}"#)
            .unwrap_err();
        assert!(err.contains("Database not found"), "err={}", err);
    }

    #[test]
    fn refuses_oversize_queries_before_sending() {
        let (base, _h) = mock_one("/never", &[], "{}");
        let conn = test_conn(Provider::Layerbase, base, Dialect::postgres());
        let big = format!("SELECT '{}'", "x".repeat(QUERY_CAP));
        let err = exec(&conn, &[(big, Vec::new())]).unwrap_err();
        assert!(err.contains("caps queries at 10240"), "err={}", err);
        // (the mock thread never gets a connection; dropping the join handle
        // is fine — it stays blocked on accept until the test process ends.)
    }

    #[test]
    fn roundtrips_through_the_mock() {
        let respond = r#"{"columns":["n"],"rows":[[7]],"rowCount":1}"#;
        let (base, h) = mock_one(
            "/v1/databases/db-1/query",
            &[
                ("headers", "Authorization: Bearer sk_test"),
                ("body", "\"query\":\"SELECT 7 AS n\""),
            ],
            respond,
        );
        // Production config carries the database path in the base url; exec
        // only appends /query.
        let mut conn = test_conn(
            Provider::Layerbase,
            format!("{}/v1/databases/db-1", base),
            Dialect::postgres(),
        );
        conn.token = String::from("sk_test");
        let steps = exec(&conn, &[(String::from("SELECT 7 AS n"), Vec::new())]).unwrap();
        h.join().unwrap();
        assert_eq!(steps[0].rows[0][0], Val::Num(7.0));
    }

    #[test]
    fn dialect_controls_quoting_and_literals() {
        let mysql = test_conn(Provider::Layerbase, String::from("http://x"), Dialect::mysql());
        let inlined = inline_stmt(
            &mysql.dialect,
            "SELECT * FROM `t` WHERE `n` = ?",
            &[Val::Num(1.0)],
        )
        .unwrap();
        assert_eq!(inlined, "SELECT * FROM `t` WHERE `n` = 1");
        let pg = test_conn(Provider::Layerbase, String::from("http://x"), Dialect::postgres());
        let inlined = inline_stmt(
            &pg.dialect,
            r#"SELECT * FROM "t" WHERE "n" = ?"#,
            &[Val::Bool(true)],
        )
        .unwrap();
        assert_eq!(inlined, r#"SELECT * FROM "t" WHERE "n" = TRUE"#);
        // MySQL's LIMIT-all differs from SQLite's -1.
        assert_eq!(mysql.dialect.limit_all(), "18446744073709551615");
        assert_eq!(pg.dialect.limit_all(), "ALL");
    }
}
