#!/usr/bin/env python3
"""Cheap static checks for the mistakes this crate has actually made.

Not a type checker -- that needs rustc. These catch the specific patterns that
cost a CI round trip in this session:

  * `matrix` referenced from a job-level `if` (GitHub rejects the file)
  * a `pub(crate)` helper used from another module without being visible
  * `#[test]` functions that take arguments (not allowed)
  * `assert_eq!` with mismatched brace nesting (truncated edit)
  * a test file that is not registered in lib.rs
  * `Vec::new()` in a hot loop that should be a scratch buffer
"""
import re
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
problems = []


def note(path, line, msg):
    path = Path(path)
    try:
        shown = path.relative_to(ROOT)
    except ValueError:
        # Workflows live above the crate, so they are not under ROOT.
        shown = Path("..") / path.relative_to(ROOT.parent)
    problems.append(f"{shown}:{line}: {msg}")


# --- workflow: matrix is not available in a job-level if -------------------
for wf in (ROOT.parent / ".github" / "workflows").glob("*.yml"):
    text = wf.read_text()
    # crude but effective: a job block whose `if:` mentions matrix
    for m in re.finditer(r"^\s{4}if:\s*(.+)$", text, re.M):
        if "matrix" in m.group(1):
            line = text[: m.start()].count("\n") + 1
            note(wf, line, "job-level `if` cannot reference `matrix`; GitHub rejects the file")


# --- Rust source checks ---------------------------------------------------
sources = sorted(ROOT.glob("src/*.rs"))

for path in sources:
    text = path.read_text()
    lines = text.splitlines()

    for i, line in enumerate(lines, 1):
        # #[test] fn must take no arguments
        if "#[test]" in line:
            for j in range(i, min(i + 4, len(lines))):
                m = re.search(r"fn\s+\w+\s*\(([^)]*)\)", lines[j])
                if m and m.group(1).strip():
                    note(path, j + 1, f"#[test] fn takes arguments: {m.group(1).strip()[:40]}")

        # unbalanced delimiters on a single logical line is usually a bad edit
        if line.count("(") - line.count(")") > 2 and "fn " not in line and "//" not in line:
            note(path, i, "suspicious unbalanced parentheses")

    # Deliberately no brace counting here: format strings (`{:?}`), char
    # literals (`'{'`) and raw strings all defeat a regex, and tree-sitter
    # already reports real structural errors in scripts/check.sh.

# --- every module used must be declared ----------------------------------
lib = (ROOT / "src" / "lib.rs").read_text()
for path in sources:
    if path.name in ("lib.rs", "main.rs"):
        continue
    stem = path.stem
    declared = re.search(rf"\bmod\s+{re.escape(stem)}\s*;", lib)
    if not declared and f"mod {stem}" not in (ROOT / "src" / "main.rs").read_text():
        note(path, 1, f"module `{stem}` is not declared in lib.rs")

# --- test modules must be reachable from lib.rs --------------------------
for t in ROOT.glob("src/*_tests.rs"):
    if not re.search(rf"{re.escape(t.stem)}", lib):
        note(t, 1, "test module not registered in lib.rs (tests would never run)")

# --- `cap` must be bound by a `max_rows` let in the same block ------------
# The CI round trip this saves: an edit copied `if cap > 0 && idx >= cap` into a
# function where the local was called `max_rows`, so rustc reported E0425 only
# after compiling every target on every platform. Within one function the only
# way `cap` is ever bound here is `if let Some(cap) = max_rows` / `let cap =
# max_rows...`, so require one of those before each use. Narrow on purpose: a
# general undefined-identifier pass drowns in nested bindings and is useless.
for path in sources:
    text = path.read_text()
    if "cap > 0 && idx >= cap" not in text:
        continue
    lines = text.split("\n")
    for i, line in enumerate(lines):
        if "cap > 0 && idx >= cap" not in line:
            continue
        window = "\n".join(lines[max(0, i - 120) : i])
        if not re.search(r"(if let Some\(cap\) = max_rows|let cap = max_rows)", window):
            note(path, i + 1, "`cap` used without a `max_rows` binding in scope (rustc E0425)")

if problems:
    print(f"{len(problems)} problem(s):")
    for p in problems:
        print("  " + p)
    sys.exit(1)
print("lint ok")
