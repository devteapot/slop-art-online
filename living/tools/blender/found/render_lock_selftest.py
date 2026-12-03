"""Known-answer test for render_lock.py on a scratch lock (SLOP_RENDER_LOCK) and a scratch wait log.

    python3 render_lock_selftest.py

A gate is another process holding the lock exclusively; a pending gate is the .pending file.
The cases: (a) shared() blocks until an exclusive holder releases; (b) it blocks while .pending
exists; (c) with neither it enters at once; (d) two shared() holders run together; then a gate
waits for shared work already inside, the command form passes the command's exit code and holds
the lock for the command, and the wait log has one line per wait.
"""

import fcntl
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import threading
import time

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))

import render_lock  # noqa: E402

TOOL = str(HERE / "render_lock.py")
FAILED = []


def check(name, seconds, low, high, extra=""):
    ok = low <= seconds <= high
    print(f"{'PASS' if ok else 'FAIL'}  {name} ({seconds:.1f} s, expected {low:g}-{high:g}){extra}")
    if not ok:
        FAILED.append(name)


def expect(name, ok, detail):
    print(f"{'PASS' if ok else 'FAIL'}  {name} ({detail})")
    if not ok:
        FAILED.append(name)


def gate(lock, seconds):
    """Another process holds the lock exclusively for SECONDS; returns once it has it."""
    code = (
        "import fcntl, sys, time\n"
        "f = open(sys.argv[1], 'a')\n"
        "fcntl.flock(f, fcntl.LOCK_EX)\n"
        "print('held', flush=True)\n"
        "time.sleep(float(sys.argv[2]))\n"
    )
    p = subprocess.Popen([sys.executable, "-c", code, str(lock), str(seconds)], stdout=subprocess.PIPE, text=True)
    p.stdout.readline()
    return p


def timed_shared(what):
    start = time.monotonic()
    with render_lock.shared(what):
        return time.monotonic() - start


def main():
    with tempfile.TemporaryDirectory(prefix="render-lock-selftest-") as tmp:
        lock = Path(tmp) / "render.lock"
        pending = Path(tmp) / "render.pending"
        waits = Path(tmp) / "waits.log"
        os.environ["SLOP_RENDER_LOCK"] = str(lock)
        os.environ["SLOP_RENDER_WAITS"] = str(waits)
        expect("the pending file sits beside the lock", render_lock.pending_path(lock) == pending, pending.name)

        # (a) an exclusive holder: shared() blocks until it releases
        holder = gate(lock, 4)
        waited = timed_shared("selftest a")
        holder.wait()
        check("(a) shared() waits while a gate holds the lock", waited, 3, 5)

        # (b) a pending gate: shared() blocks until the file goes (polled every 10 s)
        pending.touch()
        threading.Timer(12, pending.unlink).start()
        waited = timed_shared("selftest b")
        check("(b) shared() waits while a gate is pending", waited, 11.5, 22)

        # (c) neither: at once, and nothing logged
        lines_before = len(waits.read_text().splitlines())
        waited = timed_shared("selftest c")
        check("(c) shared() enters at once when free", waited, 0, 0.5)
        expect("(c) an immediate entry logs no wait", len(waits.read_text().splitlines()) == lines_before, f"{lines_before} lines")

        # (d) two shared holders, each 3 s, overlap
        start = time.monotonic()
        both = [subprocess.Popen([sys.executable, TOOL, "--what", f"selftest d{i}", "--", "sleep", "3"]) for i in (1, 2)]
        codes = [p.wait() for p in both]
        check("(d) two shared holders run together", time.monotonic() - start, 3, 4.5, f", exit codes {codes}")

        # a gate waits for shared work already inside, also in the command form (the command holds the lock)
        inside = subprocess.Popen([sys.executable, TOOL, "--", "sleep", "4"])
        time.sleep(1)
        start = time.monotonic()
        with open(lock, "a") as f:
            fcntl.flock(f, fcntl.LOCK_EX)
        inside.wait()
        check("a gate waits for shared work already inside", time.monotonic() - start, 2.5, 4)

        code = subprocess.run([sys.executable, TOOL, "--", "sh", "-c", "exit 7"]).returncode
        expect("the command form passes the command's exit code", code == 7, f"exit {code}")
        code = subprocess.run([sys.executable, TOOL], stderr=subprocess.DEVNULL).returncode
        expect("no command is a usage error", code == 2, f"exit {code}")

        rows = [line.split("\t") for line in waits.read_text().splitlines()]
        kinds = [(r[1], r[3]) for r in rows]
        expect("the wait log has one line per wait", kinds == [("selftest a", "held"), ("selftest b", "pending")], str(kinds))
        seconds = [float(r[2]) for r in rows]
        expect("the logged seconds are the waits", 3 <= seconds[0] <= 5 and 11.5 <= seconds[1] <= 22, str(seconds))
        count, total, by_kind = render_lock.total()
        expect("the total adds them up", count == 2 and abs(total - sum(seconds)) < 0.01, f"{count} waits, {total:.1f} s")
    print("render_lock selftest: " + ("FAILED: " + "; ".join(FAILED) if FAILED else "all passed"))
    return 1 if FAILED else 0


if __name__ == "__main__":
    sys.exit(main())
