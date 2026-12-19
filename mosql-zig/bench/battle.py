#!/usr/bin/env python3
"""Battle harness: wall time + peak RSS, min-of-3, per-op fresh process.

The Rust column comes from mosql-file's own dispatch-only CI bench
(`::notice title=bench::` on the same corpus — bench/gen.py). This runs
the zig contenders on the identical corpus on this machine.
"""
import resource
import subprocess
import sys
import time

CORPUS = "/tmp/bench/users.ndjson"
ZIG = "zig-out/bin/mosql-zig"
TM = "../tinymongo/zig-out/bin/tinymongo"
RUNS = 3

OPS = [
    # rust-comparable (mirrors rust.yml Benchmark (2M rows), ndjson pair)
    ("ndjson count {city:Pure}", [ZIG, CORPUS, "count", '{"city":"Pune"}']),
    ("ndjson count {}", [ZIG, CORPUS, "count", "{}"]),
    # mosql-zig extras
    ("ndjson find {}", [ZIG, CORPUS, "find", "{}"]),
    ("ndjson find age>60", [ZIG, CORPUS, "find", '{"age":{"$gt":60}}']),
    ("ndjson find-one user999999", [ZIG, CORPUS, "find-one", '{"name":"user999999"}']),
    ("ndjson distinct city", [ZIG, CORPUS, "distinct", "city"]),
    ("ndjson find sort+limit100", [ZIG, CORPUS, "find", "{}", "--sort", '{"age":-1}', "--limit", "100"]),
    # tinymongo (CLI returns the full scan regardless of spec — noted)
    ("tm find all", [TM, CORPUS, "find", "{}"]),
]


def single(argv):
    """Child mode: one op, min-of-RUNS, print 'best_dt maxrss'."""
    best = None
    peak = 0
    for _ in range(RUNS):
        t0 = time.perf_counter()
        with open("/dev/null", "wb") as devnull:
            rc = subprocess.run(argv, stdout=devnull, stderr=subprocess.PIPE)
        dt = time.perf_counter() - t0
        if rc.returncode != 0:
            print("ERR", rc.stderr[:300].decode(errors="replace"))
            return
        rss = resource.getrusage(resource.RUSAGE_CHILDREN).ru_maxrss
        peak = max(peak, rss)
        if best is None or dt < best:
            best = dt
    print(f"{best:.4f} {peak}")


def main():
    if len(sys.argv) > 1 and sys.argv[1] == "--single":
        single(OPS[int(sys.argv[2])][1])
        return
    print(f"corpus: {CORPUS}  runs/op: {RUNS} (min reported)")
    print(f"{'op':30} {'best s':>8} {'rows/s':>12} {'peak RSS':>10}")
    for i, (label, _) in enumerate(OPS):
        r = subprocess.run([sys.executable, __file__, "--single", str(i)],
                           capture_output=True, text=True)
        out = r.stdout.strip().split()
        if not out or out[0] == "ERR":
            print(f"{label:30} ERROR: {r.stdout.strip() or r.stderr.strip()[:200]}")
            continue
        best, peak = float(out[0]), int(out[1])
        rows = 2_000_000 / best if best else 0
        print(f"{label:30} {best:8.3f} {rows:12,.0f} {peak // 1024:8d} MB")


if __name__ == "__main__":
    main()
