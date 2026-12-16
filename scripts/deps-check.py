#!/usr/bin/env python3
"""The dependency guard.

Every crate in this repository names the crates it depends on, and this
script is what holds them to it. It answers two questions:

  * which dependencies come from a registry, and at which version — the
    list has to be exactly the one the calling script wrote down, so
    that adding one is a deliberate act that shows up in the diff;
  * which crates the whole graph ends up carrying, so that the number of
    them is visible rather than implied.

The path dependencies are the repository's own crates. They are not
listed here: they are in the tree, and a change to one of them is a
change to this repository.

    python3 deps-check.py "<allow-list>"

The allow-list is one `name requirement` per line. An empty list means
"no dependency from a registry".
"""

import json
import os
import re
import subprocess
import sys


def direct_dependencies():
    """The dependencies this crate names, and where they come from."""
    cargo = os.environ.get("CARGO", "cargo")
    result = subprocess.run(
        [cargo, "metadata", "--no-deps", "--format-version", "1"],
        capture_output=True,
        text=True,
    )
    if result.returncode != 0:
        sys.stderr.write(result.stderr)
        sys.exit(1)
    package = json.loads(result.stdout)["packages"][0]
    registry = []
    for dep in package["dependencies"]:
        if dep.get("kind") is not None or dep.get("path"):
            continue
        registry.append(f"{dep['name']} {dep['req']}")
    return sorted(registry)


def resolved_crates():
    """Every crate in the graph that comes from a registry."""
    try:
        with open("Cargo.lock", encoding="utf-8") as handle:
            text = handle.read()
    except FileNotFoundError:
        return []
    crates = []
    for block in text.split("[[package]]")[1:]:
        name = re.search(r'^name = "(.+)"$', block, re.M)
        version = re.search(r'^version = "(.+)"$', block, re.M)
        source = re.search(r'^source = "(.+)"$', block, re.M)
        if name and version and source:
            crates.append(f"{name.group(1)} {version.group(1)}")
    return sorted(crates)


def main():
    if len(sys.argv) != 2:
        sys.stderr.write("usage: deps-check.py \"<allow-list>\"\n")
        return 2
    allowed = sorted(line.strip() for line in sys.argv[1].splitlines() if line.strip())
    found = direct_dependencies()

    if found != allowed:
        sys.stderr.write("verify: the dependencies from a registry are not the ones expected\n")
        for name in sorted(set(found) - set(allowed)):
            sys.stderr.write(f"  unexpected: {name}\n")
        for name in sorted(set(allowed) - set(found)):
            sys.stderr.write(f"  missing:    {name}\n")
        return 1

    if found:
        print("dependencies from a registry: " + ", ".join(n.split()[0] for n in found))
    else:
        print("dependencies from a registry: none")

    crates = resolved_crates()
    if crates:
        print(f"the graph carries {len(crates)} crates from a registry:")
        for crate in crates:
            print(f"  {crate}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
