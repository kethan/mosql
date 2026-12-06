//! Tests for the BOM fix and the column projection.
//!
//! These drive the *streaming* path deliberately: `decode()` already stripped a
//! BOM, which is why the bug only ever showed up through `find`/`find-one` on a
//! real file. Most cases go through `scan_file_filtered` -- the function the
//! CLI actually calls -- and the end-to-end block goes through
//! `store::execute`, one level higher.
//!
//! Note that `scan_file_filtered` applies a *prefilter*: the plan can only rule
//! rows out, never rule them in. Anything asserting a query result therefore
//! runs `engine::matches` on what the scan yields, exactly as `store.rs` does.

use crate::codec::{self, Format, ReadOpts};
use crate::columns::Projection;
use crate::json::{self, Val};
use crate::prefilter;
use alloc::string::String;
use alloc::vec::Vec;
use std::io::Write;

const BOM: &str = "\u{feff}";

/// Write `body` to a fresh temp file with the given extension.
fn temp_file(tag: &str, ext: &str, body: &str) -> (String, std::path::PathBuf) {
    // Every call gets its own directory. Tests run in parallel, so two subtests
    // that share a `tag` would otherwise race on the same `data.<ext>`: one
    // removes the file while the other is still reading it.
    static SEQ: core::sync::atomic::AtomicU32 = core::sync::atomic::AtomicU32::new(0);
    let seq = SEQ.fetch_add(1, core::sync::atomic::Ordering::Relaxed);
    let dir = std::env::temp_dir().join(alloc::format!("mosql-n-{}-{}-{}", tag, std::process::id(), seq));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(alloc::format!("data.{}", ext));
    let mut f = std::fs::File::create(&path).unwrap();
    f.write_all(body.as_bytes()).unwrap();
    f.sync_all().unwrap();
    (path.to_string_lossy().into_owned(), path)
}

fn query(s: &str) -> Val {
    json::parse(s).unwrap()
}

/// Collect every document that actually matches `q`, the way the CLI does.
///
/// `scan_file_filtered` takes a *prefilter*: a plan only rules rows out, it
/// never decides a row is a match. `store.rs` therefore calls
/// `engine::matches` on whatever survives the scan. Tests that want "the query
/// result" have to do the same, or they measure the prefilter instead.
fn scan_all(path: &str, format: Format, q: &str) -> Vec<Val> {
    let want = query(q);
    let plan = prefilter::compile(&want);
    let mut out = Vec::new();
    codec::scan_file_filtered(path, format, &ReadOpts::default(), None, Some(&plan), &mut |d: &Val| {
        if crate::engine::matches(d, &want)? {
            out.push(d.clone());
        }
        Ok(codec::Flow::Continue)
    })
    .unwrap();
    out
}

/// The repro from the bug report, as a file body.
const REPRO: &str = "id,city,status,amount\n1,Bengaluru,PENDING,117\n500,Chennai,CANCELLED,3600\n";

// ---------------------------------------------------------------------------
// The bug: a UTF-8 BOM must not become part of the first column's name.
// ---------------------------------------------------------------------------

/// Both `find` and `find-one` share one code path, so if the first column
/// resolves, both work. This is the case that returned `[]`/`null`.
#[test]
fn bom_csv_finds_first_column() {
    let (path, raw_path) = temp_file("bom-first", "csv", &alloc::format!("{}{}", BOM, REPRO));
    let hits = scan_all(&path, Format::Csv, r#"{"id": 500}"#);
    assert_eq!(hits.len(), 1, "BOM-prefixed CSV lost its first column");
    let row = hits[0].as_obj().unwrap();
    assert_eq!(row["id"].as_f64(), Some(500.0));
    assert_eq!(row["city"].as_str(), Some("Chennai"));
    assert_eq!(row["status"].as_str(), Some("CANCELLED"));
    assert_eq!(row["amount"].as_f64(), Some(3600.0));
    let _ = std::fs::remove_file(raw_path);
}

/// A BOM must not leak into the value of the first cell either.
#[test]
fn bom_does_not_leak_into_first_value() {
    let (path, raw_path) = temp_file("bom-value", "csv", &alloc::format!("{}{}", BOM, REPRO));
    let hits = scan_all(&path, Format::Csv, r#"{"city": "Bengaluru"}"#);
    assert_eq!(hits.len(), 1);
    let row = hits[0].as_obj().unwrap();
    // The value, not just the key, has to be clean of U+FEFF.
    assert_eq!(row["id"].as_f64(), Some(1.0), "BOM survived into the first cell");
    let _ = std::fs::remove_file(raw_path);
}

/// The header reported to the caller is the contract `--no-header` and the
/// writers rely on, so it must be BOM-free too.
#[test]
fn bom_header_is_stripped() {
    let (path, raw_path) = temp_file("bom-header", "csv", &alloc::format!("{}{}", BOM, REPRO));
    let (header, _, _) = codec::scan_file(&path, Format::Csv, &ReadOpts::default(), None, &mut |_d: &Val| {
        Ok(codec::Flow::Continue)
    })
    .unwrap();
    assert_eq!(header.unwrap()[0], "id");
    let _ = std::fs::remove_file(raw_path);
}

/// A BOM on a file whose first line is blank still attaches to the first
/// *content* line, not to line 1 by number.
#[test]
fn bom_after_leading_blank_line() {
    let body = alloc::format!("{bom}\n{rest}", bom = BOM, rest = REPRO);
    let (path, raw_path) = temp_file("bom-blank", "csv", &body);
    let hits = scan_all(&path, Format::Csv, r#"{"id": 500}"#);
    assert_eq!(hits.len(), 1);
    let _ = std::fs::remove_file(raw_path);
}

/// No BOM at all must keep working, and a BOM in the *middle* of the file is
/// data, not a marker to strip.
#[test]
fn bom_is_not_stripped_midfile() {
    let body = "id,city\n1,Chennai\n2,\u{feff}Bengaluru\n";
    let (path, raw_path) = temp_file("bom-mid", "csv", body);
    let hits = scan_all(&path, Format::Csv, r#"{"id": 2}"#);
    assert_eq!(hits.len(), 1);
    let row = hits[0].as_obj().unwrap();
    assert_eq!(row["city"].as_str(), Some("\u{feff}Bengaluru"));
    let _ = std::fs::remove_file(raw_path);
}

// ---------------------------------------------------------------------------
// The quote-free splitter must agree with the RFC-4180 reader.
// ---------------------------------------------------------------------------

/// Differential test: one body with quoting, one without, both must decode to
/// exactly the same table. This is what makes the fast path safe.
#[test]
fn plain_splitter_agrees_with_rfc4180() {
    // No quotes: the fast path is taken.
    let plain = "a,b,c\n1,2,3\n4,,6\n\n7,8,9\n";
    // The same data with one cell quoted, forcing the general reader.
    let quoted = "a,b,c\n\"1\",2,3\n4,,6\n\n7,8,9\n";
    let a = codec::parse_delimited(plain, ',');
    let b = codec::parse_delimited(quoted, ',');
    assert_eq!(a, b, "plain split and RFC-4180 reader disagree");

    // CRLF, and a chunk with no trailing newline.
    let crlf = "a,b\r\n1,2\r\n";
    assert_eq!(
        codec::parse_delimited(crlf, ','),
        alloc::vec![
            alloc::vec![String::from("a"), String::from("b")],
            alloc::vec![String::from("1"), String::from("2")],
        ]
    );
    let no_tail = "a,b\n1,2";
    assert_eq!(codec::parse_delimited(no_tail, ',').len(), 2);

    // A lone CR is a record terminator for the general reader; the fast path
    // must not be taken there.
    let lone_cr = "a,b\r1,2\r";
    let rows = codec::parse_delimited(lone_cr, ',');
    assert_eq!(rows.len(), 2, "lone CR was not treated as a line break");
    assert_eq!(rows[1][0], "1");
}

/// Quoted cells, embedded newlines and escaped quotes all still work.
#[test]
fn quoted_cells_survive_the_splitter() {
    let text = "a,b\n\"x,y\",\"line1\nline2\"\n\"he said \"\"hi\"\"\",z\n";
    let rows = codec::parse_delimited(text, ',');
    assert_eq!(rows.len(), 3);
    assert_eq!(rows[1][0], "x,y");
    assert_eq!(rows[1][1], "line1\nline2");
    assert_eq!(rows[2][0], "he said \"hi\"");
}

// ---------------------------------------------------------------------------
// First column, middle column, every flat format.
// ---------------------------------------------------------------------------

/// The acceptance test: the same two queries must match on the first and a
/// middle column, in CSV, TSV and NDJSON, with and without a BOM.
#[test]
fn first_and_middle_column_match_across_formats() {
    struct Case {
        tag: &'static str,
        ext: &'static str,
        format: Format,
        body: &'static str,
    }
    let cases = [
        Case { tag: "csv", ext: "csv", format: Format::Csv, body: REPRO },
        Case { tag: "tsv", ext: "tsv", format: Format::Tsv, body: "id\tcity\tstatus\tamount\n1\tBengaluru\tPENDING\t117\n500\tChennai\tCANCELLED\t3600\n" },
        Case {
            tag: "ndjson",
            ext: "ndjson",
            format: Format::Ndjson,
            body: "{\"id\":1,\"city\":\"Bengaluru\",\"status\":\"PENDING\",\"amount\":117}\n{\"id\":500,\"city\":\"Chennai\",\"status\":\"CANCELLED\",\"amount\":3600}\n",
        },
    ];
    for case in cases {
        for with_bom in [false, true] {
            let body = if with_bom {
                alloc::format!("{}{}", BOM, case.body)
            } else {
                String::from(case.body)
            };
            let label = alloc::format!("{}{}", case.tag, if with_bom { "+bom" } else { "" });
            let (path, raw_path) = temp_file(case.tag, case.ext, &body);
            let path = path.as_str();

            // First column.
            let hits = scan_all(path, case.format, r#"{"id": 500}"#);
            assert_eq!(hits.len(), 1, "{}: first column query missed", label);
            assert_eq!(
                hits[0].as_obj().unwrap()["city"].as_str(),
                Some("Chennai"),
                "{}: wrong row for first column",
                label
            );

            // Middle column.
            let hits = scan_all(path, case.format, r#"{"city": "Chennai"}"#);
            assert_eq!(hits.len(), 1, "{}: middle column query missed", label);
            assert_eq!(
                hits[0].as_obj().unwrap()["id"].as_f64(),
                Some(500.0),
                "{}: wrong row for middle column",
                label
            );

            // Last column, for good measure.
            let hits = scan_all(path, case.format, r#"{"amount": 117}"#);
            assert_eq!(hits.len(), 1, "{}: last column query missed", label);

            // A query for a value that is not there must still match nothing.
            let hits = scan_all(path, case.format, r#"{"city": "Nowhere"}"#);
            assert!(hits.is_empty(), "{}: matched a value that is not present", label);

            let _ = std::fs::remove_file(raw_path);
        }
    }
}

// ---------------------------------------------------------------------------
// The projection must not change any answer.
// ---------------------------------------------------------------------------

const QUERIES: &[&str] = &[
    r#"{"id": 500}"#,
    r#"{"city": "Chennai"}"#,
    r#"{"amount": {"$gt": 200}}"#,
    r#"{"amount": {"$gte": 117, "$lt": 3600}}"#,
    r#"{"status": {"$in": ["PENDING", "HOLD"]}}"#,
    r#"{"status": {"$nin": ["PENDING"]}}"#,
    r#"{"city": {"$ne": "Chennai"}}"#,
    r#"{"city": {"$regex": "enn"}}"#,
    r#"{"city": {"$regex": "CHENNAI", "$options": "i"}}"#,
    r#"{"id": {"$exists": true}}"#,
    r#"{"missing": null}"#,
    r#"{"$and": [{"city": "Chennai"}, {"amount": 3600}]}"#,
    r#"{"$or": [{"id": 1}, {"id": 500}]}"#,
    r#"{"$nor": [{"id": 1}]}"#,
    r#"{"id": {"$not": {"$gt": 100}}}"#,
    r#"{"$expr": {"$gt": ["$amount", 1000]}}"#,
    r#"{}"#,
    "null",
];

/// Whatever the projection does, the documents handed to the callback must be
/// identical to the ones an unprojected scan produces. This is the test that
/// makes the optimization safe to ship.
#[test]
fn projection_never_changes_the_answer() {
    for ext_body in [
        ("csv", REPRO),
        (
            "tsv",
            "id\tcity\tstatus\tamount\n1\tBengaluru\tPENDING\t117\n500\tChennai\tCANCELLED\t3600\n",
        ),
        (
            "csv",
            "id,city,status,amount\n1,Bengaluru,PENDING,117\n500,Chennai,CANCELLED,3600\n7,Chennai,OPEN,0\n",
        ),
    ] {
        let (ext, body) = ext_body;
        let format = if ext == "tsv" { Format::Tsv } else { Format::Csv };
        let (path, raw_path) = temp_file("equiv", ext, body);

        for q in QUERIES {
            let projected = scan_all(&path, format, q);
            // Same scan with no plan at all: no prefilter, no projection.
            let mut plain = Vec::new();
            codec::scan_file(&path, format, &ReadOpts::default(), None, &mut |d: &Val| {
                plain.push(d.clone());
                Ok(codec::Flow::Continue)
            })
            .unwrap();
            let want = query(q);
            let plain: Vec<Val> = plain
                .into_iter()
                .filter(|d| crate::engine::matches(d, &want).unwrap())
                .collect();
            // `projected` already had `matches` applied inside `scan_all`.
            assert_eq!(
                projected.len(),
                plain.len(),
                "{} {}: projected scan returned a different number of rows",
                ext,
                q
            );
            for (a, b) in projected.iter().zip(plain.iter()) {
                assert_eq!(
                    crate::json::serialize(a),
                    crate::json::serialize(b),
                    "{} {}: projected scan returned a different document",
                    ext,
                    q
                );
            }
        }
        let _ = std::fs::remove_file(raw_path);
    }
}

/// `try_line` judges a raw line without splitting it. It must never disagree
/// with `matches_row` on the split row, and it must decline (return `None`)
/// whenever it cannot be sure -- a quoted line, a lone CR, a short row.
#[test]
fn try_line_agrees_with_the_split_path() {
    let header = header();
    let lines = [
        "500,Chennai,CANCELLED,3600",
        "1,Bengaluru,PENDING,117",
        "1,Chennai",                      // short row
        "500,Chennai,CANCELLED",          // short by one
        "500,Chennai,,3600",              // empty middle cell
        ",Chennai,CANCELLED,3600",        // empty first cell
        "500,\"Chennai\",CANCELLED,3600", // quoted
    ];
    for q in QUERIES {
        let want = query(q);
        let proj = match Projection::compile(&want, &header, ',') {
            Some(p) => p,
            None => continue,
        };
        let mut scratch = proj.scratch();
        let mut cells: Vec<String> = Vec::new();
        for line in lines {
            let by_line = proj.try_line(&mut cells, &mut scratch, &want, line, false);
            // The independent path: split the line, then test the whole row.
            let row: Vec<String> = codec::parse_delimited(line, ',').into_iter().next().unwrap_or_default();
            let by_split = proj.matches_row(&mut scratch, &want, &row, false).unwrap();
            match by_line {
                // `try_line` declined: no claim to check.
                None => {}
                Some(got) => {
                    assert_eq!(
                        got.unwrap(),
                        by_split,
                        "{q} on {line:?}: try_line disagreed with the split path"
                    );
                }
            }
        }
    }
}

/// The line-level shortcut must bail out on anything it cannot judge.
#[test]
fn try_line_declines_ambiguous_lines() {
    let header = header();
    let proj = Projection::compile(&query(r#"{"amount": 3600}"#), &header, ',').unwrap();
    let want = query(r#"{"amount": 3600}"#);
    let mut scratch = proj.scratch();
    let mut cells: Vec<String> = Vec::new();

    // Quoted: cell text is not raw text.
    assert!(proj
        .try_line(&mut cells, &mut scratch, &want, "1,Chennai,X,\"3600\"", false)
        .is_none());
    // Short: cannot tell absent from null.
    assert!(proj
        .try_line(&mut cells, &mut scratch, &want, "1,Chennai,X", false)
        .is_none());
    // A plain match and a plain miss are both judged.
    assert_eq!(
        proj.try_line(&mut cells, &mut scratch, &want, "1,Chennai,X,3600", false)
            .unwrap()
            .unwrap(),
        true
    );
    assert_eq!(
        proj.try_line(&mut cells, &mut scratch, &want, "1,Chennai,X,1", false)
            .unwrap()
            .unwrap(),
        false
    );
}

/// `--raw` leaves cells as strings, which changes what a query matches. The
/// projection has to coerce the same way or numeric queries would start
/// hitting string cells.
#[test]
fn projection_honours_raw() {
    let (path, raw_path) = temp_file("raw", "csv", REPRO);
    let plan = prefilter::compile(&query(r#"{"amount": 3600}"#));
    let opts = ReadOpts {
        raw: true,
        ..ReadOpts::default()
    };
    let mut hits = 0;
    codec::scan_file_filtered(&path, Format::Csv, &opts, None, Some(&plan), &mut |_d: &Val| {
        hits += 1;
        Ok(codec::Flow::Continue)
    })
    .unwrap();
    // With `--raw` the cell is the string "3600", so a numeric query misses --
    // exactly as it does without the projection.
    assert_eq!(hits, 0);

    let mut string_hits = 0;
    let plan = prefilter::compile(&query(r#"{"amount": "3600"}"#));
    codec::scan_file_filtered(&path, Format::Csv, &opts, None, Some(&plan), &mut |_d: &Val| {
        string_hits += 1;
        Ok(codec::Flow::Continue)
    })
    .unwrap();
    assert_eq!(string_hits, 1);
    let _ = std::fs::remove_file(raw_path);
}

/// A row shorter than the header must be tested the way the row builder would
/// build it: the missing field is simply absent.
#[test]
fn projection_handles_short_rows() {
    let (path, raw_path) = temp_file("short", "csv", "id,city,status\n1,Chennai\n2,Bengaluru,OPEN\n");
    let hits = scan_all(&path, Format::Csv, r#"{"id": 1}"#);
    assert_eq!(hits.len(), 1);
    let row = hits[0].as_obj().unwrap();
    assert!(!row.contains_key("status"), "short row grew a status field");

    // `{"status": null}` matches a missing field in Mongo semantics.
    let hits = scan_all(&path, Format::Csv, r#"{"status": null}"#);
    assert_eq!(hits.len(), 1, "null must match a missing field");
    let _ = std::fs::remove_file(raw_path);
}

/// Headerless files name their columns `$1`…`$n`, so the projection must
/// resolve positional keys to indices too -- and `$text`/`$expr` style keys
/// must still be handed to the engine so its own error surfaces.
#[test]
fn projection_handles_positional_columns() {
    let headerless: Vec<String> = alloc::vec![String::from("$1"), String::from("$2"), String::from("$3"),];
    let p = Projection::compile(&query(r#"{"$2": "Chennai"}"#), &headerless, ',').unwrap();
    assert_eq!(p.width(), 1);

    // Not positional: an operator the engine should reject, not a column.
    assert!(Projection::compile(&query(r#"{"$text": "x"}"#), &headerless, ',').is_none());
    assert!(Projection::compile(&query(r#"{"$bogus": 1}"#), &headerless, ',').is_none());

    // End to end: `--no-header` + a positional query, with a BOM.
    use crate::store::{self, Request, Target};
    let body = alloc::format!("{}500,Chennai,CANCELLED\n1,Bengaluru,PENDING\n", BOM);
    let (path, raw_path) = temp_file("nohead", "csv", &body);
    let mut req = Request::new(Target::File { path: path.clone() }, "find-one");
    req.query = query(r#"{"$2": "Chennai"}"#);
    req.opts.no_header = true;
    let got = store::execute(&req).unwrap();
    assert_eq!(got.as_obj().unwrap()["$1"].as_f64(), Some(500.0));
    assert_eq!(got.as_obj().unwrap()["$2"].as_str(), Some("Chennai"));

    // Headerless + BOM: the BOM must not end up glued to the first value.
    let body = alloc::format!("{}500,Chennai\n", BOM);
    let (path, raw_path2) = temp_file("nohead-bom", "csv", &body);
    let mut req = Request::new(Target::File { path: path.clone() }, "find-one");
    req.query = query(r#"{"$1": 500}"#);
    req.opts.no_header = true;
    let got = store::execute(&req).unwrap();
    assert_eq!(got.as_obj().unwrap()["$1"].as_f64(), Some(500.0));

    let _ = std::fs::remove_file(raw_path);
    let _ = std::fs::remove_file(raw_path2);
}

/// A duplicated header name: the row builder keeps the last value, so the
/// projection must read the last column too.
#[test]
fn projection_matches_last_duplicate_column() {
    let (path, raw_path) = temp_file("dup", "csv", "a,b,a\n1,2,3\n4,5,6\n");
    let hits = scan_all(&path, Format::Csv, r#"{"a": 3}"#);
    assert_eq!(hits.len(), 1, "duplicate header column resolved to the wrong one");
    let hits = scan_all(&path, Format::Csv, r#"{"a": 1}"#);
    assert!(hits.is_empty(), "read the first duplicate instead of the last");
    let _ = std::fs::remove_file(raw_path);
}

// ---------------------------------------------------------------------------
// The record counter must agree with decoding.
// ---------------------------------------------------------------------------

/// `count {}` on a delimited file now counts records byte-wise instead of
/// building a document per row. The count has to stay exactly what decoding
/// produces, so this compares the two on the awkward shapes: quoted newlines,
/// escaped quotes, CRLF, blank lines, whitespace-only lines, no trailing
/// newline, empty file.
#[test]
fn count_delimited_agrees_with_decoding() {
    let cases: &[&str] = &[
        "a,b\n1,2\n3,4\n",
        "a,b\n1,2\n3,4",                   // no trailing newline
        "a,b\r\n1,2\r\n",                  // CRLF
        "a,b\n\"x\ny\",2\n",               // quoted newline
        "a,b\n\"he said \"\"hi\"\"\",2\n", // escaped quotes
        "a,b\n\n1,2\n",                    // blank line inside
        "\n\na,b\n1,2\n",                  // leading blanks
        "a\n1\n2\n3\n",
        "a,b,c\n",    // header only
        "",           // empty file
        "a,b\n1,\n",  // trailing empty cell
        "a,b\n , \n", // whitespace-only line is a record
        "a,b\n\"q\",2\n\"r\",3\n",
    ];
    for (i, body) in cases.iter().enumerate() {
        let (path, raw_path) = temp_file("cnt", "csv", body);
        // What decoding says.
        let mut decoded = 0usize;
        let _ = codec::scan_file(&path, Format::Csv, &ReadOpts::default(), None, &mut |_d: &Val| {
            decoded += 1;
            Ok(codec::Flow::Continue)
        })
        .unwrap();
        let counted = codec::count_records(&path, Format::Csv).unwrap();
        assert_eq!(counted, decoded, "case {} {:?}: count disagreed with decode", i, body);
        let _ = std::fs::remove_file(raw_path);
    }
}

/// Regression: `read_line_buffered` used to hand out the final unterminated
/// line forever. `pos`/`len` still pointed at it after the refill returned
/// EOF, so every later call returned the same bytes and `Ok(true)`, and any
/// caller looping to EOF spun until the CI job timed out (it did: 32 minutes).
///
/// A file whose last line has no `\n` is the trigger, which is why the older
/// counter test (every body ended in `\n`) never saw it.
#[test]
fn scan_file_terminates_without_a_trailing_newline() {
    for body in ["a,b\n1,2\n3,4", "a,b\n1,2", "x", "a,b\n1,2\n3,4\n"] {
        let (path, raw_path) = temp_file("noterm", "csv", body);
        let mut rows = 0usize;
        codec::scan_file(&path, Format::Csv, &ReadOpts::default(), None, &mut |_d: &Val| {
            rows += 1;
            Ok(codec::Flow::Continue)
        })
        .expect("scan_file must terminate and succeed");
        // header + data rows, minus the header
        let expected = body.matches('\n').count() + usize::from(!body.ends_with('\n'));
        assert_eq!(
            rows,
            expected.saturating_sub(1),
            "{:?}: wrong row count (and it must not hang)",
            body
        );
        let _ = std::fs::remove_file(raw_path);
    }
}

/// The same, for TSV, and for a file with no trailing newline at all.
#[test]
fn count_delimited_handles_tsv() {
    let (path, raw_path) = temp_file("cnt-tsv", "tsv", "a\tb\n1\t2\n3\t4\n");
    assert_eq!(codec::count_records(&path, Format::Tsv).unwrap(), 2);
    let _ = std::fs::remove_file(raw_path);
}

// ---------------------------------------------------------------------------
// End to end, through the same executor the CLI uses.
// ---------------------------------------------------------------------------

/// The bug report, verbatim: `find-one '{id: 500}'` on a BOM CSV must return
/// the Chennai row rather than null. This goes through `store::execute`, which
/// is what `cli.rs` calls, so it covers the whole path including `find-one`'s
/// limit handling.
#[test]
fn find_one_finds_first_column_in_bom_csv() {
    use crate::store::{self, Request, Target};
    let (path, raw_path) = temp_file("e2e", "csv", &alloc::format!("{}{}", BOM, REPRO));

    let req = |op: &str, q: &str| Request {
        target: Target::File { path: path.clone() },
        op: String::from(op),
        query: query(q),
        ..Request::new(Target::File { path: path.clone() }, op)
    };

    // find-one: the exact failing case.
    let got = store::execute(&req("find-one", r#"{"id": 500}"#)).unwrap();
    let row = got.as_obj().expect("find-one returned null");
    assert_eq!(row["id"].as_f64(), Some(500.0));
    assert_eq!(row["city"].as_str(), Some("Chennai"));
    assert_eq!(row["status"].as_str(), Some("CANCELLED"));
    assert_eq!(row["amount"].as_f64(), Some(3600.0));

    // find: the same query as a list.
    let got = store::execute(&req("find", r#"{"id": 500}"#)).unwrap();
    let rows = got.as_arr().expect("find did not return an array");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].as_obj().unwrap()["city"].as_str(), Some("Chennai"));

    // A middle column, same file.
    let got = store::execute(&req("find-one", r#"{"city": "Chennai"}"#)).unwrap();
    assert_eq!(got.as_obj().unwrap()["id"].as_f64(), Some(500.0));

    // A value that is not there is still null, not a false hit.
    let got = store::execute(&req("find-one", r#"{"city": "Nowhere"}"#)).unwrap();
    assert!(got.is_null(), "find-one invented a row");

    // count must agree with the number of rows find returns.
    let got = store::execute(&req("count", r#"{"status": "PENDING"}"#)).unwrap();
    assert_eq!(got.as_f64(), Some(1.0));

    let _ = std::fs::remove_file(raw_path);
}

/// The same end-to-end check for TSV and NDJSON, first and middle columns.
#[test]
fn find_one_works_across_formats() {
    use crate::store::{self, Request, Target};
    let cases = [
        ("tsv", "id\tcity\tstatus\tamount\n1\tBengaluru\tPENDING\t117\n500\tChennai\tCANCELLED\t3600\n"),
        ("ndjson", "{\"id\":1,\"city\":\"Bengaluru\",\"status\":\"PENDING\",\"amount\":117}\n{\"id\":500,\"city\":\"Chennai\",\"status\":\"CANCELLED\",\"amount\":3600}\n"),
    ];
    for (tag, body) in cases {
        for with_bom in [false, true] {
            let full = if with_bom {
                alloc::format!("{}{}", BOM, body)
            } else {
                String::from(body)
            };
            let label = alloc::format!("{}{}", tag, if with_bom { "+bom" } else { "" });
            // The extension is what selects the format for the executor.
            let (path, raw_path) = temp_file(tag, tag, &full);
            let req = |q: &str| Request {
                op: String::from("find-one"),
                query: query(q),
                ..Request::new(Target::File { path: path.clone() }, "find-one")
            };
            let got = store::execute(&req(r#"{"id": 500}"#)).unwrap();
            assert_eq!(
                got.as_obj().unwrap()["city"].as_str(),
                Some("Chennai"),
                "{}: first column",
                label
            );
            let got = store::execute(&req(r#"{"city": "Bengaluru"}"#)).unwrap();
            assert_eq!(
                got.as_obj().unwrap()["id"].as_f64(),
                Some(1.0),
                "{}: middle column",
                label
            );
            let _ = std::fs::remove_file(raw_path);
        }
    }
}

// ---------------------------------------------------------------------------
// Projection compilation, in isolation.
// ---------------------------------------------------------------------------

fn header() -> Vec<String> {
    alloc::vec![
        String::from("id"),
        String::from("city"),
        String::from("status"),
        String::from("amount"),
    ]
}

#[test]
fn projection_resolves_first_and_middle_columns() {
    let p = Projection::compile(&query(r#"{"id": 500}"#), &header(), ',').unwrap();
    assert_eq!(p.width(), 1);
    let p = Projection::compile(&query(r#"{"city": "Chennai"}"#), &header(), ',').unwrap();
    assert_eq!(p.width(), 1);
}

#[test]
fn projection_covers_logical_operators() {
    let p = Projection::compile(&query(r#"{"$or": [{"id": 1}, {"city": "X"}]}"#), &header(), ',').unwrap();
    assert_eq!(p.width(), 2);
    let p = Projection::compile(&query(r#"{"$and": [{"id": 1, "city": "X"}]}"#), &header(), ',').unwrap();
    assert_eq!(p.width(), 2);
}

/// Shapes the projection cannot represent must disable it, never approximate
/// it. A dotted path is the important one: it needs a nested object.
#[test]
fn projection_rejects_unrepresentable_queries() {
    for q in [
        r#"{"a.b": 1}"#,
        r#"{"$expr": {"$gt": ["$amount", 1]}}"#,
        r#"{"$where": "true"}"#,
        r#"{"unknown_field": 1}"#,
        r#"{"": 1}"#,
    ] {
        assert!(
            Projection::compile(&query(q), &header(), ',').is_none(),
            "{} should not be projected",
            q
        );
    }
}

/// `{}` and `null` match everything, so there is nothing to project.
#[test]
fn projection_rejects_match_all() {
    assert!(Projection::compile(&query("{}"), &header(), ',').is_none());
    assert!(Projection::compile(&query("null"), &header(), ',').is_none());
}

/// The projection must agree with `engine::matches` on a scratch doc it built
/// itself -- the property the whole optimization rests on.
#[test]
fn projection_agrees_with_engine() {
    let header = header();
    let row: Vec<String> = alloc::vec![
        String::from("500"),
        String::from("Chennai"),
        String::from("CANCELLED"),
        String::from("3600"),
    ];
    // The full document, built the way the slow path builds it.
    let mut full = crate::json::Obj::new();
    for (i, cell) in row.iter().enumerate() {
        full.insert(header[i].clone(), codec::coerce_cell(cell));
    }
    let full = Val::Obj(full);

    for q in QUERIES {
        let want = query(q);
        let expected = crate::engine::matches(&full, &want).unwrap();
        match Projection::compile(&want, &header, ',') {
            Some(p) => {
                let mut scratch = p.scratch();
                let got = p.matches_row(&mut scratch, &want, &row, false).unwrap();
                assert_eq!(got, expected, "projection disagreed with the engine on {}", q);
            }
            // Not projectable is fine; the scan then uses the full row.
            None => {}
        }
    }
}
