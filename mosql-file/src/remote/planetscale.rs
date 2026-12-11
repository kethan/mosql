//! PlanetScale — Connect-RPC JSON over `POST /psdb.v1alpha1.Database/Execute`
//! with `Authorization: Basic`. The wire takes a **complete SQL string**
//! (the official database-js rejects query parameters), so `?` becomes an
//! escaped literal via the inline path. Rows arrive in Vitess text-protocol
//! form: `{fields:[{name,type}], rows:[{lengths:[…], values:<base64>}]}` —
//! negative length = NULL — and are cast by field type exactly like
//! database-js (`INT64`/`DECIMAL`/dates stay strings, small ints/floats
//! become numbers, `JSON` is parsed).

use super::*;

pub(super) fn exec(conn: &Conn, stmts: &[(String, Vec<Val>)]) -> Result<Vec<Step>, String> {
    let url = if conn.base.contains("psdb.v1alpha1") {
        conn.base.clone()
    } else {
        format!("{}/psdb.v1alpha1.Database/Execute", conn.base)
    };
    let auth = format!(
        "Authorization: Basic {}\r\nContent-Type: application/json\r\n",
        b64_encode(&format!("{}:{}", conn.user, conn.password))
    );
    let retry_safe = all_read(stmts);
    let mut steps = Vec::new();
    for (sql, args) in stmts {
        let inlined = inline_stmt(&conn.dialect, sql, args)?;
        let body = request_body(&inlined);
        let (status, resp) = http_post(&url, &auth, &body, retry_safe)?;
        steps.push(parse_response(status, &resp)?);
    }
    Ok(steps)
}

fn request_body(inlined_sql: &str) -> String {
    format!(
        "{{\"query\":{},\"session\":null}}",
        json::serialize(&Val::Str(String::from(inlined_sql)))
    )
}

fn parse_response(status: i32, body: &str) -> Result<Step, String> {
    let bad = || format!("unexpected planetscale response: {}", head(body, 200));
    let v = json::parse(body).map_err(|_| bad())?;
    let root = match v {
        Val::Obj(o) => o,
        _ => return Err(bad()),
    };
    // The API carries {error:{message,code}} on 2xx and non-2xx alike.
    if let Some(err) = root.get("error") {
        let msg = match err {
            Val::Obj(o) => o
                .get("message")
                .map(|m| match m {
                    Val::Str(s) => s.clone(),
                    other => json::serialize(other),
                })
                .unwrap_or_else(|| head(body, 200)),
            Val::Str(s) => s.clone(),
            other => json::serialize(other),
        };
        return Err(format!("planetscale error: {}", msg));
    }
    if !(200..300).contains(&status) {
        return Err(format!("planetscale http {}: {}", status, head(body, 200)));
    }
    let result = match root.get("result") {
        Some(Val::Obj(o)) => o.clone(),
        _ => return Ok(empty_step()), // BEGIN/COMMIT style results
    };
    let mut cols: Vec<String> = Vec::new();
    let mut types: Vec<String> = Vec::new();
    if let Some(Val::Arr(fields)) = result.get("fields") {
        for f in fields {
            if let Val::Obj(fo) = f {
                cols.push(String::from(fo.get("name").and_then(as_str).unwrap_or("")));
                types.push(String::from(fo.get("type").and_then(as_str).unwrap_or("")));
            }
        }
    }
    let rows = decode_rows(&result, &types)?;
    let affected = result
        .get("rowsAffected")
        .and_then(num_i64)
        .unwrap_or(0);
    Ok(Step {
        cols,
        rows,
        affected,
    })
}

fn empty_step() -> Step {
    Step {
        cols: Vec::new(),
        rows: Vec::new(),
        affected: 0,
    }
}

/// Vitess text-protocol rows: base64 `values` split by `lengths`
/// (negative = NULL), then cast by field type like database-js.
fn decode_rows(result: &Obj, types: &[String]) -> Result<Vec<Vec<Val>>, String> {
    let mut rows = Vec::new();
    let raw = match result.get("rows") {
        Some(Val::Arr(a)) => a,
        _ => return Ok(rows),
    };
    for r in raw {
        let ro = match r {
            Val::Obj(o) => o,
            _ => continue,
        };
        let mut lengths: Vec<i64> = Vec::new();
        if let Some(Val::Arr(ll)) = ro.get("lengths") {
            for w in ll {
                lengths.push(num_i64(w).unwrap_or(-1));
            }
        }
        let bytes = match ro.get("values").and_then(as_str) {
            Some(s) => b64_decode(s)?,
            None => Vec::new(),
        };
        let mut off = 0usize;
        let mut row = Vec::with_capacity(lengths.len());
        for (i, w) in lengths.iter().enumerate() {
            if *w < 0 {
                row.push(Val::Null);
                continue;
            }
            let w = *w as usize;
            if off + w > bytes.len() {
                return Err(String::from("planetscale row payload shorter than lengths"));
            }
            let cell = String::from_utf8_lossy(&bytes[off..off + w]).into_owned();
            off += w;
            row.push(cast_ps(types.get(i).map(|s| s.as_str()).unwrap_or(""), cell));
        }
        rows.push(row);
    }
    Ok(rows)
}

/// database-js cast semantics: INT64/UINT64/DECIMAL/dates stay strings,
/// smaller ints and floats become numbers, JSON is parsed.
fn cast_ps(type_name: &str, s: String) -> Val {
    match type_name {
        "INT64" | "UINT64" | "DECIMAL" | "DATETIME" | "DATE" | "TIMESTAMP" | "TIME" => {
            Val::Str(s)
        }
        "INT8" | "INT16" | "INT24" | "INT32" | "UINT8" | "UINT16" | "UINT24" | "UINT32"
        | "YEAR" => s
            .parse::<i64>()
            .map(|n| Val::Num(n as f64))
            .unwrap_or(Val::Str(s)),
        "FLOAT32" | "FLOAT64" => s.parse::<f64>().map(Val::Num).unwrap_or(Val::Str(s)),
        "JSON" => json::parse(&s).unwrap_or(Val::Str(s)),
        _ => Val::Str(s),
    }
}

#[cfg(test)]
mod tests {
    use super::super::mock_one;
    use super::super::test_conn;
    use super::*;

    #[test]
    fn basic_auth_header_matches_database_js() {
        // btoa("u:p") == dTpw
        assert_eq!(b64_encode("u:p"), "dTpw");
        assert_eq!(b64_encode("user:pa ss"), "dXNlcjpwYSBzcw==");
    }

    #[test]
    fn inlines_sql_into_the_request_body() {
        let d = Dialect::mysql();
        let inlined = inline_stmt(
            &d,
            "SELECT * FROM `t` WHERE `name` = ? AND `age` > ?",
            &[Val::str("o'hara"), Val::Num(30.0)],
        )
        .unwrap();
        assert_eq!(
            inlined,
            "SELECT * FROM `t` WHERE `name` = 'o''hara' AND `age` > 30"
        );
        let body = request_body(&inlined);
        assert!(body.ends_with("\"session\":null}"), "body={}", body);
        assert!(body.contains("o''hara"), "body={}", body);
    }

    #[test]
    fn mysql_backslashes_are_escaped_in_literals() {
        let d = Dialect::mysql();
        assert_eq!(sql_literal(&d, &Val::str("a\\b")), "'a\\\\b'");
        let p = Dialect::postgres();
        assert_eq!(sql_literal(&p, &Val::str("a\\b")), "'a\\b'");
    }

    #[test]
    fn decodes_vitess_rows_and_casts_by_type() {
        // values = base64("42|7.5|2024-01-01|hello") split by lengths;
        // lengths = [2, 3, 10, 5] — and a -1 for NULL.
        let joined = "427.52024-01-01hello";
        let encoded = b64_encode(joined);
        let types: Vec<String> = ["INT32", "FLOAT64", "DATE", "TEXT", "INT64"]
            .iter()
            .map(|s| String::from(*s))
            .collect();
        let mut ro = Obj::new();
        let mut lengths = Vec::new();
        for w in [2i64, 3, 10, 5, -1] {
            lengths.push(if w < 0 {
                Val::int(w)
            } else {
                Val::int(w)
            });
        }
        ro.insert(String::from("lengths"), Val::Arr(lengths));
        ro.insert(String::from("values"), Val::str(&encoded));
        let mut result = Obj::new();
        result.insert(String::from("rows"), Val::Arr(vec![Val::Obj(ro)]));
        let rows = decode_rows(&result, &types).unwrap();
        assert_eq!(rows[0][0], Val::Num(42.0));
        assert_eq!(rows[0][1], Val::Num(7.5));
        assert_eq!(rows[0][2], Val::Str(String::from("2024-01-01")));
        assert_eq!(rows[0][3], Val::Str(String::from("hello")));
        assert_eq!(rows[0][4], Val::Null);

        // `values` is base64 of the concatenated raw field bytes.
        let body = format!(
            r#"{{"result":{{"fields":[{{"name":"id","type":"INT32"}}],
            "rows":[{{"lengths":["2"],"values":"{}"}}],"rowsAffected":"1"}}}}"#,
            b64_encode("42")
        );
        let step = parse_response(200, &body).unwrap();
        assert_eq!(step.cols, vec!["id"]);
        assert_eq!(step.rows[0][0], Val::Num(42.0));
        assert_eq!(step.affected, 1);

        let err = parse_response(400, r#"{"error":{"message":"Unknown table 'x'","code":"UNKNOWN"}}"#)
            .unwrap_err();
        assert!(err.contains("Unknown table 'x'"), "err={}", err);
    }

    #[test]
    fn roundtrips_through_the_mock() {
        let encoded = b64_encode("7");
        let respond = format!(
            r#"{{"session":null,"result":{{"fields":[{{"name":"n","type":"INT32"}}],
            "rows":[{{"lengths":["1"],"values":"{}"}}],"rowsAffected":"0"}}}}"#,
            encoded
        );
        let (base, h) = mock_one(
            "/psdb.v1alpha1.Database/Execute",
            &[
                ("headers", "Authorization: Basic dTpw"),
                ("body", "\"query\":\"SELECT 7 AS n\""),
                ("body", "\"session\":null"),
            ],
            &respond,
        );
        let mut conn = test_conn(Provider::PlanetScale, base, Dialect::mysql());
        conn.user = String::from("u");
        conn.password = String::from("p");
        let steps = exec(&conn, &[(String::from("SELECT 7 AS n"), Vec::new())]).unwrap();
        h.join().unwrap();
        assert_eq!(steps[0].rows[0][0], Val::Num(7.0));
    }
}
