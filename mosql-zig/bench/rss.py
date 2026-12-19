#!/usr/bin/env python3
"""Peak RSS (KB) of one command, via polled /proc/<pid>/status VmHWM.

Polling VmHWM avoids getrusage(RUSAGE_CHILDREN)'s fork-footprint floor:
the child's pre-exec phase can inherit the interpreter's RSS (~10 MB),
which would mask small binaries. exec starts a fresh mm, so VmHWM after
the first tick only counts the program under test.

Usage: rss.py <command> [args...]
"""
import subprocess
import sys
import time


def main() -> int:
    if len(sys.argv) < 2:
        print("usage: rss.py <command> [args...]", file=sys.stderr)
        return 2
    p = subprocess.Popen(
        sys.argv[1:], stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL
    )
    peak = 0
    time.sleep(0.01)  # let exec land; the first tick must not see the fork
    while p.poll() is None:
        try:
            with open(f"/proc/{p.pid}/status") as f:
                for line in f:
                    if line.startswith("VmHWM:"):
                        v = int(line.split()[1])
                        if v > peak:
                            peak = v
                        break
        except (FileNotFoundError, ProcessLookupError, ValueError, OSError):
            pass
        time.sleep(0.01)
    p.wait()
    print(peak)
    return 0


if __name__ == "__main__":
    sys.exit(main())
