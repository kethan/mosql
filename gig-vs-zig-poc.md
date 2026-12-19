# Gig vs Zig — small perf POC (2026-12-16)

Two micro-benchmarks, identical algorithm in `.zig` and `.gig`, outputs verified
identical across all 8 binaries. Min of 5 runs, 2-core sandbox box.

## What Gig claims about speed

Nothing numeric. Checked gig-lang.org home, `/gig-vs-zig.html`, `/status.html`:
no benchmark numbers anywhere. Claims are "zero runtime/GC", "O(1) self tail
loops", backends "Ready". LLVM backend explicitly **not linked yet**
("integration planned"). Their own README: "Gig is early."

## Speed results

| Benchmark | zig LLVM (ReleaseFast) | zig self-hosted (-fno-llvm) | Gig native | Gig C11 (gcc -O2) |
|---|---|---|---|---|
| xorshift 500M loop | **1.015 s** | 1.880 s | 2.215 s | **1.018 s** |
| fib(35) recursion | **0.027 s** | 0.075 s | 0.103 s | 0.045 s |

- Gig native ≈ zig's self-hosted backend + ~18% safety/lowering overhead —
  consistent with "no LLVM yet".
- Gig's C backend + gcc -O2 matches zig-LLVM on the loop. **This is Gig's
  fast path today.**
- Gig `-O ReleaseFast` currently does nothing for its native backend
  (Debug 2.204 s vs ReleaseFast 2.191 s — noise).

## Size results (xorshift binary)

| Variant | text (real code) | raw file | stripped | time |
|---|---|---|---|---|
| zig ReleaseFast (LLVM) | 490,533 | 3,874,192 | 511,192 | 1.015 s |
| zig ReleaseSmall (LLVM) | 115,930 | 136,472 | 136,472 | 1.023 s |
| zig self-hosted | 1,340,463 | 7,710,468 | 1,699,896 | 1.880 s |
| **Gig native** | **18,887** | 164,206 | **28,912** | 2.215 s |
| **Gig C11 (gcc -O2)** | **3,228** | 14,872 | **12,920** | 1.018 s |

- Raw zig ReleaseFast looks huge (3.9 MB) but most of it is symbols —
  strip → 511 KB. Real code comparison is `text`.
- Gig native has **6× less machine code than zig's own ReleaseSmall**
  (19 KB vs 116 KB) and 26× less than ReleaseFast.
- Zig's floor (~116 KB) = std runtime: panic machinery, fmt/print, start,
  compiler-rt — all pulled by one `std.debug.print`. Gig's runtime is raw
  syscalls + tiny panic.
- Gig C output: **3.2 KB of code at zig-LLVM speed.**
- Caveat: benches use almost no std (no alloc). Real programs grow both sides;
  Gig's std is tree-shaken per use (their std port ~62.9k LOC, in progress).

## Reproduce

Sources: `/tmp/poc/bench{1,2}.{zig,gig}` (this box; `/tmp` may not persist).
Toolchain: zig 0.17.1 (`/tmp/zigvenv`), gig 0.1.0-dev built from
github.com/UBIDECO/gig (`zig build --maxrss 8000000000 -Dno-lib`).

- zig: `zig build-exe -O ReleaseFast [-fno-llvm] -femit-bin=out bench1.zig`
- gig native: `gig build-exe -O ReleaseFast --zig-lib-dir <gig>/lib bench1.gig`
- gig C: `gig build-exe -ofmt=c ... bench1.gig` then
  `cc -w -O2 -I<gig>/lib -nostartfiles -static -fno-stack-protector -fno-strict-aliasing out.c`
  (flags copied from their test/gig/runner.zig)
