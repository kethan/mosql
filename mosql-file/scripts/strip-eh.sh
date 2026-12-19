#!/usr/bin/env bash
# Drop .eh_frame / .eh_frame_hdr from an ELF binary — ≈50 KB (14%) of a
# panic=abort crate that never unwinds (no std backtrace, no C++ crossing
# Rust frames, single-threaded, nothing calls glibc backtrace()).
#
# Why post-link instead of a link flag:
#   * `-C force-unwind-tables=no` is a no-op on x86_64-unknown-linux-gnu —
#     the target keeps emitting the tables (measured: byte-identical);
#   * rust-lld (rustc's default linker driver) rejects `--remove-section`.
#
# Usage: scripts/strip-eh.sh <elf-binary>   (no-op on non-ELF / missing tools)
set -euo pipefail
bin="${1:?usage: strip-eh.sh <elf-binary>}"
[ -f "$bin" ] || { echo "strip-eh: $bin missing" >&2; exit 1; }
command -v objcopy >/dev/null || { echo "strip-eh: no objcopy, leaving $bin as-is" >&2; exit 0; }
# ELF magic: PE (Windows) and Mach-O (macOS) keep their own unwind data —
# Windows SEH (.pdata) is load-bearing, macOS unwind info is compact.
head -c 4 "$bin" | grep -q $'\x7fELF' || exit 0
before=$(wc -c < "$bin")
objcopy --remove-section=.eh_frame --remove-section=.eh_frame_hdr "$bin"
after=$(wc -c < "$bin")
echo "strip-eh: $bin $before -> $after bytes (-$((before - after)))"
