"""Take the dev-box render lock shared, after any pending or running render gate.

    with render_lock.shared("head sheet: neutral angles"):
        ...render or regenerate...

    python3 render_lock.py [--what NAME] -- CMD...   # for shell scripts; exits with CMD's code
    python3 render_lock.py --total                   # the waits logged so far

The merge queue holds ~/.local/state/slop-build/render.lock exclusively for each gate and
creates render.pending beside it while it waits, so new shared holders queue behind a waiting
gate. Shared holders run together; a gate waits for those already inside. Take the lock for one
render or regeneration step at a time, never around a step that takes it itself: an inner
holder would wait on a pending gate that is waiting for the outer one.

Same semantics as living/tools/render_shared.sh (~/.local/share/slop-tools/render-shared).
SLOP_RENDER_LOCK names another lock file. Each wait is appended to
~/.local/state/fable-char/render-waits.log (SLOP_RENDER_WAITS names another file) as
ISO time, what, seconds waited, and "pending" or "held", tab-separated.
"""

from contextlib import contextmanager
from datetime import datetime
import fcntl
import os
from pathlib import Path
import sys
import time

POLL = 10.0  # seconds between looks at the pending file


def lock_path():
    return Path(os.environ.get("SLOP_RENDER_LOCK") or Path.home() / ".local/state/slop-build/render.lock")


def pending_path(lock):
    name = str(lock)
    return Path((name[:-5] if name.endswith(".lock") else name) + ".pending")


def waits_path():
    return Path(os.environ.get("SLOP_RENDER_WAITS") or Path.home() / ".local/state/fable-char/render-waits.log")


def say(text):
    print(f"render_lock: {text}", file=sys.stderr, flush=True)


def note(what, seconds, kind):
    """One line per wait; a log that cannot be written never stops the work."""
    try:
        log = waits_path()
        log.parent.mkdir(parents=True, exist_ok=True)
        line = f"{datetime.now().astimezone().isoformat(timespec='seconds')}\t{what}\t{seconds:.1f}\t{kind}\n"
        with open(log, "a") as f:
            f.write(line)
    except OSError as error:
        say(f"could not log the wait: {error}")


def acquire(what):
    """Wait out a pending gate, then a running one; return the open descriptor holding the lock shared."""
    what = " ".join(str(what).split())
    lock = lock_path()
    pending = pending_path(lock)
    if pending.exists():
        say(f"a render gate is pending; waiting ({what})")
        start = time.monotonic()
        while pending.exists():
            time.sleep(POLL)
        waited = time.monotonic() - start
        say(f"waited {waited:.0f} s for the pending gate")
        note(what, waited, "pending")
    lock.parent.mkdir(parents=True, exist_ok=True)
    fd = os.open(lock, os.O_WRONLY | os.O_APPEND | os.O_CREAT, 0o644)
    try:
        try:
            fcntl.flock(fd, fcntl.LOCK_SH | fcntl.LOCK_NB)
        except BlockingIOError:
            say(f"a render gate is running; waiting ({what})")
            start = time.monotonic()
            fcntl.flock(fd, fcntl.LOCK_SH)
            waited = time.monotonic() - start
            say(f"waited {waited:.0f} s")
            note(what, waited, "held")
    except BaseException:
        os.close(fd)
        raise
    return fd


@contextmanager
def shared(what):
    """Hold the render lock shared for the block."""
    fd = acquire(what)
    try:
        yield
    finally:
        os.close(fd)  # closing the only descriptor of this open file releases the lock


def total():
    """(waits, seconds, seconds by kind) from the wait log."""
    count, by_kind = 0, {}
    try:
        lines = waits_path().read_text().splitlines()
    except FileNotFoundError:
        lines = []
    for line in lines:
        parts = line.split("\t")
        if len(parts) == 4:
            count += 1
            by_kind[parts[3]] = by_kind.get(parts[3], 0.0) + float(parts[2])
    return count, sum(by_kind.values()), by_kind


def main(argv):
    if argv == ["--total"]:
        count, seconds, by_kind = total()
        kinds = ", ".join(f"{kind} {value / 60:.1f} min" for kind, value in sorted(by_kind.items()))
        print(f"{count} waits, {seconds / 60:.1f} min" + (f" ({kinds})" if kinds else "") + f": {waits_path()}")
        return 0
    what = None
    if len(argv) >= 2 and argv[0] == "--what":
        what, argv = argv[1], argv[2:]
    if len(argv) < 2 or argv[0] != "--":
        print("usage: render_lock.py [--what NAME] -- CMD... | render_lock.py --total", file=sys.stderr)
        return 2
    command = argv[1:]
    fd = acquire(what or " ".join(command))
    os.set_inheritable(fd, True)  # as the shell helper: the command itself holds the lock until it exits
    try:
        os.execvp(command[0], command)
    except OSError as error:
        say(f"{command[0]}: {error}")
        return 127 if isinstance(error, FileNotFoundError) else 126


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
