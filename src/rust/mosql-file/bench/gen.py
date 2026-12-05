#!/usr/bin/env python3
"""Generate a deterministic benchmark corpus (no dependencies).

    python3 bench/gen.py /tmp/mosql-bench          # 200k rows per table
    python3 bench/gen.py /tmp/mosql-bench 1000000   # 1M rows
"""
import json, os, random, sys

out = sys.argv[1] if len(sys.argv) > 1 else "/tmp/mosql-bench"
n = int(sys.argv[2]) if len(sys.argv) > 2 else 200_000
os.makedirs(out, exist_ok=True)
random.seed(7)
cities = ["Chennai", "Mumbai", "Delhi", "Bengaluru", "Pune", "Kochi", "Madurai", "Jaipur"]
roles = ["admin", "editor", "viewer", "ops"]

with open(os.path.join(out, "users.ndjson"), "w") as f:
    for i in range(n):
        f.write(json.dumps({"name": f"user{i}", "age": random.randint(18, 80),
                            "city": random.choice(cities), "role": random.choice(roles),
                            "active": random.random() < 0.5}) + "\n")

with open(os.path.join(out, "big.csv"), "w") as f:
    f.write("id,name,city,amount,active\n")
    for i in range(n):
        f.write('%d,rec%d,%s,%.2f,%s\n' % (i, i, random.choice(cities),
                                           random.uniform(1, 900), random.choice(["true", "false"])))
print("wrote %s/users.ndjson and %s/big.csv (%d rows each)" % (out, out, n))
