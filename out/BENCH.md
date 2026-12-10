# fastmongo bench, 1000000 rows

runner: 4 cpus, 15983 MB
date: 2026-12-10T11:08:45Z

```
corpus: 1000000 rows
ndjson: 81.6 MB

checking answers agree before timing anything ...
  python reference: Pune=124942 all=1000000

=== fastmongo ===
  ingest (once)                        8043.67 ms   124,321 docs/s
      commit[10000 ops, first frame] encode 5.9 valid 2.9 validate 3.9 write 0.7 sync 1.5 replay 19.1 ms
      col _id      int    rows  1000000     0.9 ms
      col name     dict   rows  1000000    61.5 ms
      col age      int    rows  1000000     4.4 ms
      col city     dict   rows  1000000     2.1 ms
      col role     dict   rows  1000000     2.1 ms
      col active   bool   rows  1000000     0.4 ms
      compact: vacuum 709.9 encode 34.4 write+fsync+rename 37.5 verify 401.5 ms
    ingest: 1000000 docs
      parse          1200.1 ms (   833244 docs/s)
      validate+id     584.9 ms
      stage            36.0 ms
      commit         4046.5 ms (   247128 docs/s)
      compact        1567.7 ms
      total          7570.1 ms (   132098 docs/s)
  cold open + count                     589.64 ms   
      col _id      int    rows  1000000     4.4 ms
      col name     dict   rows  1000000    70.0 ms
      col age      int    rows  1000000     4.0 ms
      col city     dict   rows  1000000     2.0 ms
      col role     dict   rows  1000000     2.2 ms
      col active   bool   rows  1000000     0.3 ms
    open: 42764118 bytes, read 23.5 ms, decode 406.0 ms (of which rebuild_pk 75.5 ms), total 429.5 ms (95 MB/s)
    count: compile 0.0 ms, scan 5.8 ms, rows 124942
  count Pune                            563.73 ms   
  count all                             555.49 ms   
  find limit 20                         568.15 ms   
  find all (materialize)                849.08 ms   
  aggregate $group                      540.68 ms   
  snapshot: 40.8 MB

  in-process (open once, then query):
    count_pune_ms                       5.47 ms
    count_all_ms                        6.17 ms
    find_all_ms                       120.43 ms
    aggregate_ms                        5.72 ms
    point_scan_ms                       3.63 ms
    point_indexed_ms                    0.00 ms
    group_scan_ms                       5.56 ms
    group_indexed_ms                    5.54 ms
    index vs scan, point lookup (user500000):
      scan                            3.6269 ms
      indexed                         0.0004 ms
      speedup                         9044.5x  (1 row matched)
    index vs scan, group (city, ~12% of rows):
      scan                            5.5555 ms
      indexed                         5.5385 ms
      speedup                            1.0x

=== mosql-file (no load step; re-reads the file per query) ===
  count Pune                            248.90 ms   
  count all                             109.96 ms   
  find limit 20                          55.37 ms   
  find all (materialize)                483.57 ms   
  aggregate $group                     1202.36 ms   
  source: 81.6 MB ndjson (no load step)

=== sqlite (in-process, PRIMARY KEY) ===
  insert (once, no commit per row)     1856.41 ms   
  count Pune                             59.36 ms   
  count all                               8.68 ms   
  find limit 20                           0.03 ms   
  find all (materialize)                168.22 ms   
  aggregate $group                      363.58 ms   
  file: 32.7 MB

notes:
  * fastmongo pays ingest once above; per-query numbers still include
    process start, WAL replay and snapshot decode (no daemon).
  * mosql-file has no load step and no index: every query re-parses.
  * sqlite is in-process here, so it has no process-start cost;
    fastmongo/mosql-file spawn a binary per query. That is the CLI
    tax, and it is reported, not hidden.
```
