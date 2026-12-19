#!/usr/bin/env python3
"""Benchmark mosql-file: two builds, same machine, same workloads.

Usage: bench.py <binary_a> <binary_b> [--scale N]

Scenarios cover process startup, reads (scan/filter/project/sort/aggregate),
writes (bulk insert, update), codecs (CSV encode) and schema. Every mutating
scenario rebuilds a fresh database directory OUTSIDE the timed region.
Median of N reps after one untimed warmup; stdout is discarded so terminal
rendering never pollutes the measurement.
"""
import json
import os
import random
import shutil
import statistics
import subprocess
import sys
import tempfile
import time

REPS = {"startup": 15, "read": 5, "write": 3}
CITIES = ["chennai", "mumbai", "delhi", "bangalore", "pune", "kolkata", "hyderabad", "cochin"]
N_BASE = 50_000
N_INS = 10_000


def gen_doc(i, rng):
    return {
        "_id": "%024x" % (i * 2654435761 % (1 << 96)),
        "name": "user-%d" % i,
        "age": rng.randint(18, 80),
        "city": CITIES[i % len(CITIES)],
        "score": round(rng.uniform(0, 100), 2),
        "active": (i % 3) != 0,
        "tags": [["a", "b", "c"][i % 3], "t%d" % (i % 7)],
        "meta": {"zip": 600000 + (i % 99999), "level": i % 5},
    }


def write_ndjson(path, docs):
    with open(path, "w") as f:
        for d in docs:
            f.write(json.dumps(d, separators=(",", ":")) + "\n")


def write_json_array(path, docs):
    with open(path, "w") as f:
        json.dump(docs, f, separators=(",", ":"))


def run(bin_path, args, cwd):
    with open(os.devnull, "wb") as devnull:
        p = subprocess.run(
            [bin_path] + args,
            cwd=cwd,
            stdout=devnull,
            stderr=subprocess.PIPE,
        )
    if p.returncode != 0:
        sys.stderr.write("FAILED rc=%d: %s %s\n%s\n" % (
            p.returncode, bin_path, " ".join(args), p.stderr.decode("utf8", "replace")))
        sys.exit(1)
    return p


def timed(bin_path, args, cwd, reps, warmup=1):
    for _ in range(warmup):
        run(bin_path, args, cwd)
    times = []
    for _ in range(reps):
        t0 = time.perf_counter()
        run(bin_path, args, cwd)
        times.append((time.perf_counter() - t0) * 1000.0)
    return statistics.median(times), min(times)


def fresh_db(src_db, dst_db):
    if os.path.exists(dst_db):
        shutil.rmtree(dst_db)
    shutil.copytree(src_db, dst_db)


def main():
    args = sys.argv[1:]
    if len(args) < 2:
        print(__doc__)
        return 2
    bins = {"A": os.path.abspath(args[0]), "B": os.path.abspath(args[1])}
    labels = {"A": os.path.basename(args[0]) + " (A)", "B": os.path.basename(args[1]) + " (B)"}

    work = tempfile.mkdtemp(prefix="mosql-bench-")
    rng = random.Random(42)

    # --- fixtures (untimed) -------------------------------------------------
    print("generating fixtures: %d docs baseline, %d docs insert..." % (N_BASE, N_INS), flush=True)
    base_db = os.path.join(work, "base")
    os.makedirs(base_db)
    write_ndjson(os.path.join(base_db, "users.ndjson"),
                 [gen_doc(i, rng) for i in range(N_BASE)])
    ins_path = os.path.join(work, "ins10k.json")
    write_json_array(ins_path, [gen_doc(N_BASE + i, rng) for i in range(N_INS)])
    empty_db = os.path.join(work, "empty")
    os.makedirs(empty_db)
    base_mb = os.path.getsize(os.path.join(base_db, "users.ndjson")) / 1e6
    print("baseline: %.1f MB" % base_mb, flush=True)

    # scenario table: (name, kind, args-for-binary, fresh_db_per_rep?)
    # args are built against db path placeholders
    scenarios = [
        ("startup --version",      "startup", ["--version"],                          None),
        ("collections (empty db)", "startup", ["--db", "{empty}", "collections"],      "empty"),
        ("find score>=70 (scan)",  "read",    ["--db", "{base}", "users", "find",
                                               '{"score":{"$gte":70}}'],              None),
        ("find + projection",      "read",    ["--db", "{base}", "users", "find",
                                               '{"active":true}', '{"name":1,"age":1}'], None),
        ("find sort+limit top20",  "read",    ["--db", "{base}", "users", "find", "{}",
                                               "--sort", '{"score":-1}', "--limit", "20"], None),
        ("count age>=18",          "read",    ["--db", "{base}", "users", "count",
                                               '{"age":{"$gte":18}}'],                None),
        ("distinct city",          "read",    ["--db", "{base}", "users", "distinct",
                                               "city", '{"active":true}'],            None),
        ("aggregate group-by",     "read",    ["--db", "{base}", "users", "aggregate",
                                               '[{"$match":{"active":true}},'
                                               '{"$group":{"_id":"$city",'
                                               '"n":{"$sum":1},"avg":{"$avg":"$score"}}}]'], None),
        ("schema (streaming)",     "read",    ["--db", "{base}", "users", "schema"],   None),
        ("insert 10k @file",       "write",   ["--db", "{work}", "bulk", "insert",
                                               "@" + ins_path],                       "bulk"),
        ("update age<30 $inc",     "write",   ["--db", "{base}", "users", "update",
                                               '{"age":{"$lt":30}}',
                                               '{"$inc":{"score":1}}'],                "base"),
        ("find --out csv (50k)",   "write",   ["--db", "{base}", "users", "find", "{}",
                                               "--out", "csv"],                       None),
    ]

    def build_args(template, work, base, empty):
        out = []
        for a in template:
            out.append(a.replace("{work}", work).replace("{base}", base).replace("{empty}", empty))
        return out

    results = []
    for name, kind, template, fresh in scenarios:
        reps = REPS[kind]
        med = {}
        for key in ("A", "B"):
            # per-rep fresh copy for mutating scenarios
            if fresh == "base":
                # time each rep on its own fresh copy, manually
                for _ in range(1):  # warmup on a throwaway copy
                    fresh_db(base_db, base_db + ".w")
                    run(bins[key], build_args(template, work, base_db + ".w", empty_db), work)
                times = []
                for _ in range(reps):
                    fresh_db(base_db, base_db + ".w")
                    t0 = time.perf_counter()
                    run(bins[key], build_args(template, work, base_db + ".w", empty_db), work)
                    times.append((time.perf_counter() - t0) * 1000.0)
                shutil.rmtree(base_db + ".w", ignore_errors=True)
                med[key] = (statistics.median(times), min(times))
            elif fresh == "bulk":
                for _ in range(1):
                    if os.path.exists(os.path.join(work, "bulk")):
                        shutil.rmtree(os.path.join(work, "bulk"))
                    os.makedirs(os.path.join(work, "bulk"))
                    run(bins[key], build_args(template, work, base_db, empty_db), work)
                times = []
                for _ in range(reps):
                    if os.path.exists(os.path.join(work, "bulk")):
                        shutil.rmtree(os.path.join(work, "bulk"))
                    os.makedirs(os.path.join(work, "bulk"))
                    t0 = time.perf_counter()
                    run(bins[key], build_args(template, work, base_db, empty_db), work)
                    times.append((time.perf_counter() - t0) * 1000.0)
                med[key] = (statistics.median(times), min(times))
            elif fresh == "empty":
                med[key] = timed(bins[key], build_args(template, work, base_db, empty_db), work, reps)
            else:
                med[key] = timed(bins[key], build_args(template, work, base_db, empty_db), work, reps)
        results.append((name, med["A"], med["B"]))
        print("done: %s (A=%.1fms B=%.1fms)" % (name, med["A"][0], med["B"][0]), flush=True)

    # --- report -------------------------------------------------------------
    size_a = os.path.getsize(bins["A"])
    size_b = os.path.getsize(bins["B"])
    lines = []
    lines.append("mosql-file benchmark — median ms of %d/%d/%d reps (startup/read/write), lower is better"
                 % (REPS["startup"], REPS["read"], REPS["write"]))
    lines.append("A = %s (%d bytes)" % (labels["A"], size_a))
    lines.append("B = %s (%d bytes)" % (labels["B"], size_b))
    lines.append("")
    lines.append("| scenario | A (ms) | B (ms) | B/A |")
    lines.append("|---|---:|---:|---:|")
    wins = {"A": 0, "B": 0}
    for name, a, b in results:
        ratio = b[0] / a[0] if a[0] > 0 else 0
        if b[0] < a[0]:
            wins["B"] += 1
        else:
            wins["A"] += 1
        lines.append("| %s | %.1f | %.1f | %.2fx |" % (name, a[0], b[0], ratio))
    lines.append("")
    lines.append("scenario wins: A=%d  B=%d" % (wins["A"], wins["B"]))
    text = "\n".join(lines)
    print("")
    print(text)
    with open(os.path.join(work, "results.md"), "w") as f:
        f.write(text + "\n")
    # emit machine-readable notices (one per scenario) for CI annotations
    for name, a, b in results:
        print("BENCH_RESULT\t%s\t%.1f\t%.1f" % (name, a[0], b[0]))
    shutil.rmtree(work, ignore_errors=True)
    return 0


if __name__ == "__main__":
    sys.exit(main())
