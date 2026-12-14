# fastmongo bench, 1000000 rows

runner: 4 cpus, 15983 MB
date: 2026-12-14T12:33:34Z

```
corpus: 1000000 rows
ndjson: 81.6 MB

checking answers agree before timing anything ...
  python reference: Pune=124942 all=1000000

=== fastmongo ===
  ingest (once)                        7210.92 ms   138,679 docs/s
      commit[10000 ops, first frame] encode 5.2 valid 2.5 validate 2.1 write 0.3 sync 3.0 replay 14.9 ms
      col _id      int    rows  1000000     0.5 ms
      col name     dict   rows  1000000    47.7 ms
      col age      int    rows  1000000     2.9 ms
      col city     dict   rows  1000000     2.0 ms
      col role     dict   rows  1000000     1.7 ms
      col active   bool   rows  1000000     0.2 ms
      compact: vacuum 637.5 encode 28.4 write+fsync+rename 225.4 verify 368.4 ms
    ingest: 1000000 docs
      parse           959.4 ms (  1042300 docs/s)
      validate+id     491.1 ms
      stage            23.4 ms
      commit         3703.3 ms (   270028 docs/s)
      compact        1584.6 ms
      total          6878.1 ms (   145390 docs/s)
  cold open + count                     471.88 ms   
      col _id      int    rows  1000000     3.1 ms
      col name     dict   rows  1000000    50.0 ms
      col age      int    rows  1000000     3.2 ms
      col city     dict   rows  1000000     1.7 ms
      col role     dict   rows  1000000     1.8 ms
      col active   bool   rows  1000000     0.2 ms
    open: 42764118 bytes, read 17.1 ms, decode 359.0 ms (of which rebuild_pk 62.4 ms), total 376.1 ms (108 MB/s)
    count: compile 0.0 ms, scan 4.6 ms, rows 124942
  count Pune                            492.70 ms   
  count all                             502.47 ms   
  find limit 20                         504.23 ms   
  find all (materialize)                771.55 ms   
  aggregate $group                      546.07 ms   
  snapshot: 40.8 MB

  in-process (open once, then query):
    count_pune_ms                       4.45 ms
    count_all_ms                        4.73 ms
    find_all_ms                       100.17 ms
    aggregate_ms                        4.58 ms
    point_scan_ms                       2.72 ms
    point_indexed_ms                    0.00 ms
    group_scan_ms                       4.45 ms
    group_indexed_ms                    4.46 ms
    index vs scan, point lookup (user500000):
      scan                            2.7178 ms
      indexed                         0.0002 ms
      speedup                        12353.5x  (1 row matched)
    index vs scan, group (city, ~12% of rows):
      scan                            4.4521 ms
      indexed                         4.4633 ms
      speedup                            1.0x

=== mosql-file (no load step; re-reads the file per query) ===
  count Pune                            196.60 ms   
  count all                              87.53 ms   
  find limit 20                          46.92 ms   
  find all (materialize)                381.82 ms   
  aggregate $group                      912.15 ms   
  source: 81.6 MB ndjson (no load step)

=== sqlite (in-process, PRIMARY KEY) ===
  insert (once, no commit per row)     1501.51 ms   
  count Pune                             49.34 ms   
  count all                               8.93 ms   
  find limit 20                           0.02 ms   
  find all (materialize)                135.41 ms   
  aggregate $group                      280.94 ms   
  file: 32.7 MB

=== duckdb (in-process, file-backed, columnar) ===
  load (once, from ndjson)              337.78 ms   threads=4
  count Pune                              1.31 ms   
  count all                               0.28 ms   
  find limit 20                           0.60 ms   
  find all (materialize)                 77.98 ms   
  aggregate $group                        1.87 ms   
  create index on name (once)           341.86 ms   
  point lookup (indexed)                  0.43 ms   
  file: 42.8 MB, threads: 4 (default)

notes:
  * fastmongo pays ingest once above; per-query numbers still include
    process start, WAL replay and snapshot decode (no daemon).
  * mosql-file has no load step and no index: every query re-parses.
  * sqlite is in-process here, so it has no process-start cost;
    fastmongo/mosql-file spawn a binary per query. That is the CLI
    tax, and it is reported, not hidden.
  * duckdb is multi-threaded (threads= above) and columnar; fastmongo
    is single-threaded and mask-vectorized. DuckDB is the reference
    for what a mature columnar engine achieves on the same data, and
    it is expected to win on full scans. It has no MongoDB-style
    query language, no WAL/single-file crash-safety contract, and
    it is a ~40 MB shared library against a 515 KB static binary.
```
