//! 5M-document benchmark: generation -> parse -> ingest -> query -> compact.
//!
//! The corpus is a DuckDB-style clicks table: mostly-flat documents with a few
//! dictionary strings, a high-cardinality string and numeric measures.
//! RSS is sampled from /proc/self/statm after ingest (the number that decides
//! whether 5M docs inside the size budget is possible at all).

use fm_probe::{columns, engine, json, store};
use std::io::Write;
use std::time::Instant;

fn rss_kb() -> u64 {
    let s = std::fs::read_to_string("/proc/self/statm").unwrap_or_default();
    let pages: u64 = s.split_whitespace().nth(1).and_then(|x| x.parse().ok()).unwrap_or(0);
    pages * 4 // 4 KiB pages
}

const CITIES: [&str; 8] = ["Pune", "Delhi", "Mumbai", "Chennai", "Kolkata", "Jaipur", "Surat", "Nagpur"];
const TIERS: [&str; 4] = ["free", "pro", "team", "enterprise"];

fn generate(n: usize, path: &std::path::Path) -> u64 {
    use std::io::BufWriter;
    let f = std::fs::File::create(path).unwrap();
    let mut w = BufWriter::with_capacity(1 << 20, f);
    let mut bytes = 0u64;
    let mut line = String::with_capacity(128);
    for i in 0..n {
        line.clear();
        let city = CITIES[i % CITIES.len()];
        let tier = TIERS[(i / 7) % TIERS.len()];
        let mut h: u64 = (i as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        h ^= h >> 33;
        h = h.wrapping_mul(0xff51_afd7_ed55_8ccd);
        let uid = h % 100_000;
        let amount = ((i % 97) as f64) * 0.25 + 0.5;
        use std::fmt::Write as _;
        let _ = write!(
            line,
            r#"{{"_id":"{i:08}","city":"{city}","tier":"{tier}","uid":{uid},"amount":{amount:.2},"score":{},"active":{},"created":1700000000}}"#,
            (i % 1000) as i64,
            if i % 3 == 0 { "true" } else { "false" },
            i = i
        );
        line.push('\n');
        bytes += line.len() as u64;
        let _ = w.write_all(line.as_bytes());
    }
    let _ = w.flush();
    bytes
}

fn main() {
    println!("machine: {} cpus, {} MB ram, {}", cpus(), mem_mb(), kernel());
    let n: usize = std::env::args()
        .nth(1)
        .and_then(|x| x.parse().ok())
        .unwrap_or(5_000_000);
    let dir = std::env::temp_dir().join("fm-bench");
    let _ = std::fs::remove_dir_all(&dir);
    let _ = std::fs::create_dir_all(&dir);
    let ndjson = dir.join("data.ndjson");
    let dbpath = dir.join("app.fdb");

    let base_rss = rss_kb();
    let t0 = Instant::now();
    let bytes = generate(n, &ndjson);
    let gen_ms = t0.elapsed().as_millis();
    println!("gen: {} docs, {:.1} MB ndjson in {} ms", n, bytes as f64 / 1e6, gen_ms);

    let t0 = Instant::now();
    let raw = std::fs::read(&ndjson).unwrap_or_default();
    let read_ms = t0.elapsed().as_millis();
    println!("read: {:.1} MB in {} ms", raw.len() as f64 / 1e6, read_ms);

    let t0 = Instant::now();
    let docs = match fm_probe::wal::parse_ndjson(&raw) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("parse failed: {}", e);
            std::process::exit(1);
        }
    };
    let parse_ms = t0.elapsed().as_millis();
    println!("parse: {} docs in {} ms ({:.0} MB/s)", n, parse_ms, bytes as f64 / 1e6 / (parse_ms as f64 / 1000.0));
    drop(raw);

    let t0 = Instant::now();
    let mut c = columns::Collection::new("clicks");
    let mut errs = 0u64;
    for d in &docs {
        if c.insert(d).is_err() {
            errs += 1;
        }
    }
    let ingest_ms = t0.elapsed().as_millis();
    println!("ingest: {} docs in {} ms ({:.0} docs/s), {} conflicts, {} errs", n, ingest_ms, n as f64 / (ingest_ms as f64 / 1000.0), c.type_conflicts, errs);
    drop(docs);
    let after_ingest_rss = rss_kb();
    println!(
        "rss: {:.1} MB resident after ingest ({:.1} bytes/doc incl. everything)",
        after_ingest_rss as f64 / 1024.0,
        (after_ingest_rss as f64 * 1024.0) / n as f64
    );
    println!("heap (column payloads + masks + pk, lower bound): {:.1} MB", c.heap_bytes() as f64 / 1e6);

    // ---- query: $match + $group + $sort, best of 10 ----
    let filter = json::parse(br#"{"tier":{"$in":["pro","team"]},"amount":{"$gte":5.0}}"#).unwrap_or(json::Json::Null);
    let pipeline = json::parse(
        br#"[{"$match":{"tier":{"$in":["pro","team"]},"amount":{"$gte":5.0}}},
             {"$group":{"_id":"$city","n":{"$sum":1},"rev":{"$sum":"$amount"}}},
             {"$sort":{"rev":-1}}]"#,
    )
    .unwrap_or(json::Json::Null);
    let stages = match engine::compile_pipeline(&pipeline) {
        Ok(s) => s,
        Err(e) => {
            eprintln!("pipeline: {}", e);
            std::process::exit(1);
        }
    };
    let f = match engine::compile_filter(&filter) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("filter: {}", e);
            std::process::exit(1);
        }
    };
    let mut best_find = u128::MAX;
    let mut rows_out = 0usize;
    for _ in 0..10 {
        let t = Instant::now();
        let out = engine::find(&c, &f);
        best_find = best_find.min(t.elapsed().as_micros());
        rows_out = out.len();
    }
    let mut best_agg = u128::MAX;
    let mut groups: Vec<json::Json> = Vec::new();
    let mut first_ms = 0u128;
    for i in 0..10 {
        let t = Instant::now();
        match engine::aggregate(&c, &stages) {
            Ok(g) => groups = g,
            Err(e) => {
                eprintln!("aggregate: {}", e);
                std::process::exit(1);
            }
        }
        let us = t.elapsed().as_micros();
        if i == 0 {
            first_ms = us;
        }
        best_agg = best_agg.min(us);
    }
    println!("find (mask scan + materialize {} rows): best {} ms", rows_out, best_find as f64 / 1000.0);
    println!("aggregate $match+$group+$sort: first {} ms, best {} ms ({} groups)", first_ms as f64 / 1000.0, best_agg as f64 / 1000.0, groups.len());
    let mut s = String::new();
    for g in groups.iter().take(3) {
        json::write_json(g, &mut s);
        s.push(' ');
    }
    println!("  top: {}", s);

    // ---- commit one transaction through the WAL, then compact ----
    let mut db = match store::Db::open(&dbpath, true) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("db open: {}", e);
            std::process::exit(1);
        }
    };
    let t = Instant::now();
    let doc = json::parse(br#"{"_id":"pin","city":"Pune","tier":"pro","uid":1,"amount":1.0,"score":1,"active":true,"created":1}"#)
        .unwrap_or(json::Json::Null);
    let _ = db.commit(1, &[(1u8, "clicks".to_string(), doc)]);
    println!("wal commit (fsync): {} ms", t.elapsed().as_micros() as f64 / 1000.0);

    // Populate the store honestly: insert the same documents through the
    // collection API, then let compaction vacuum and serialize them.
    let docs2 = match std::fs::read(&ndjson) {
        Ok(b) => fm_probe::wal::parse_ndjson(&b).unwrap_or_default(),
        Err(_) => Vec::new(),
    };
    let mut inserted = 0usize;
    {
        let dst = db.coll_mut("clicks");
        for d in &docs2 {
            if dst.insert(d).is_ok() {
                inserted += 1;
            }
        }
    }
    drop(docs2);
    println!("db loaded: {} docs before compaction", inserted);
    drop(c);

    let t = Instant::now();
    let stats = match db.compact() {
        Ok(s) => s,
        Err(e) => {
            eprintln!("compact: {}", e);
            std::process::exit(1);
        }
    };
    let compact_ms = t.elapsed().as_millis();
    println!(
        "compact: {} ms -> {:.1} MB snapshot, {} live rows, {} collections",
        compact_ms,
        stats.bytes as f64 / 1e6,
        stats.live_rows,
        db.colls.len()
    );
    let after_compact_rss = rss_kb();
    println!("rss: {:.1} MB after compaction (base was {:.1} MB)", after_compact_rss as f64 / 1024.0, base_rss as f64 / 1024.0);

    // ---- restart: reopen and re-scan to verify durability ----
    drop(db);
    let t = Instant::now();
    let db2 = match store::Db::open(&dbpath, true) {
        Ok(d) => d,
        Err(e) => {
            eprintln!("reopen: {}", e);
            std::process::exit(1);
        }
    };
    let open_ms = t.elapsed().as_millis();
    let live = db2.coll("clicks").map(|c| c.live).unwrap_or(0);
    let t = Instant::now();
    let f2 = match engine::compile_filter(&filter) {
        Ok(f) => f,
        Err(e) => {
            eprintln!("filter: {}", e);
            std::process::exit(1);
        }
    };
    let n2 = db2.coll("clicks").map(|c| engine::find(c, &f2).len()).unwrap_or(0);
    println!(
        "restart: open {} ms, {} live rows, find matched {} in {} ms",
        open_ms,
        live,
        n2,
        t.elapsed().as_millis()
    );

    // Machine-readable footer consumed by the workflow.
    println!(
        "RESULT n={} gen_ms={} parse_ms={} ingest_ms={} find_ms={:.2} agg_first_ms={:.2} agg_best_ms={:.2} compact_ms={} open_ms={} rss_mb={:.1} snapshot_mb={:.1}",
        n,
        gen_ms,
        parse_ms,
        ingest_ms,
        best_find as f64 / 1000.0,
        first_ms as f64 / 1000.0,
        best_agg as f64 / 1000.0,
        compact_ms,
        open_ms,
        after_compact_rss as f64 / 1024.0,
        stats.bytes as f64 / 1e6
    );
}

fn cpus() -> usize {
    std::fs::read_to_string("/proc/cpuinfo")
        .map(|s| s.lines().filter(|l| l.starts_with("processor")).count())
        .unwrap_or(0)
}
fn mem_mb() -> u64 {
    std::fs::read_to_string("/proc/meminfo")
        .ok()
        .and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("MemTotal"))
                .and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok())
        })
        .map(|kb| kb / 1024)
        .unwrap_or(0)
}
fn kernel() -> String {
    std::fs::read_to_string("/proc/sys/kernel/osrelease")
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}
