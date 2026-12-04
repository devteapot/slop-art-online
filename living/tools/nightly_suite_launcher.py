#!/usr/bin/env python3
"""Fetch and run the nightly suite, keeping one atomic last-good runner on disk."""
import argparse
import json
import os
import re
import subprocess
import sys
import tempfile
from pathlib import Path

SOURCE = "living/tools/nightly_suite.py"
CACHE_MARKER = b"\n# nightly runner commit: "
SCRIPT = Path(__file__).resolve()


def git(repo, *args):
    return subprocess.run(["git", "-C", repo, *args], capture_output=True, check=True).stdout


def refresh(repo, cache):
    try:
        git(repo, "fetch", "origin", "main")
    except (OSError, subprocess.CalledProcessError) as err:
        raise RuntimeError(f"fetch failed: {reason(err)}") from err
    try:
        sha = git(repo, "rev-parse", "--verify", "FETCH_HEAD^{commit}").strip().decode("ascii")
        source = git(repo, "show", f"{sha}:{SOURCE}")
        compile(source, SOURCE, "exec")
        # Commit and code travel together, even if a refresh is interrupted.
        with tempfile.NamedTemporaryFile(dir=cache.parent, delete=False) as tmp:
            stage = Path(tmp.name)
            try:
                tmp.write(source + CACHE_MARKER + sha.encode("ascii") + b"\n")
                tmp.close()
                stage.replace(cache)
            finally:
                stage.unlink(missing_ok=True)
        return sha
    except (OSError, subprocess.CalledProcessError, SyntaxError) as err:
        raise RuntimeError(f"extraction failed: {reason(err)}") from err


def reason(err):
    if isinstance(err, subprocess.CalledProcessError):
        return " ".join(err.stderr.decode(errors="replace").split()) or str(err)
    return str(err)


def cached_sha(cache):
    match = re.search(re.escape(CACHE_MARKER) + rb"([0-9a-f]{40}|[0-9a-f]{64})\n\Z", cache.read_bytes())
    if not match:
        raise ValueError(f"{cache} has no commit provenance")
    return match[1].decode("ascii")


def launch(repo, cache, args):
    failure = None
    try:
        sha = refresh(repo, cache)
    except RuntimeError as err:
        failure = str(err)
        try:
            sha = cached_sha(cache)
        except (OSError, ValueError) as unavailable:
            raise SystemExit(f"nightly: {failure}; no last good runner: {unavailable}") from unavailable
    env = dict(os.environ, SLOP_NIGHTLY_RUNNER=json.dumps({"commit": sha, "fallback": failure}))
    # Keep the systemd PID and its signal handling in the runner.
    os.execve(sys.executable, [sys.executable, str(cache), "run", "--repo", repo, *args], env)


def selftest():
    # The fixture runs the real record path but substitutes a no-op battle guard,
    # so the test needs neither the live lock nor a world.
    fixture = r'''
import contextlib, json, os, runpy, sys
from pathlib import Path
suite = runpy.run_path(REAL_RUNNER)
run = suite["cmd_run"]
run.__globals__["battle_lock"] = lambda *a: contextlib.nullcontext(False)
provenance = json.loads(os.environ["SLOP_NIGHTLY_RUNNER"])
# Exercise the real detached checkout at the pinned revision without starting a world.
run.__globals__["checkout"](sys.argv[sys.argv.index("--repo") + 1], provenance["commit"])
run.__globals__["main"]()
Path("EXECUTED").write_text(ENTRY)
'''
    with tempfile.TemporaryDirectory() as tmp:
        root = Path(tmp)
        upstream, repo, cache = root / "upstream", root / "repo", root / "nightly_suite.py"
        upstream.mkdir()
        git(upstream, "init", "-q", "-b", "main")
        script = upstream / SOURCE
        script.parent.mkdir(parents=True)

        def commit(entry):
            script.write_text(f"REAL_RUNNER = {str(SCRIPT.with_name('nightly_suite.py'))!r}\nENTRY = {entry!r}\n" + fixture)
            git(upstream, "add", SOURCE)
            git(upstream, "-c", "user.name=Nightly Test", "-c", "user.email=nightly@example.test",
                "-c", "commit.gpgsign=false", "commit", "-qm", entry)
            return git(upstream, "rev-parse", "HEAD").decode().strip()

        old = commit("stale-entry")
        git(root, "clone", "-q", str(upstream), str(repo))
        refresh(repo, cache)
        fresh = commit("fresh-entry")
        # Leave the local checkout deliberately stale and dirty.
        local = repo / SOURCE
        local.write_text("local edits\n")
        env = dict(os.environ, SLOP_NIGHTLY_STATE=str(root / "state"))

        def invoke(launcher=SCRIPT):
            subprocess.run([sys.executable, str(launcher), "run", "--repo", str(repo), "--cache", str(cache)],
                           cwd=root, env=env, check=True, capture_output=True, text=True)
            record, = (root / "state").glob("*/record.json")
            return ((root / "EXECUTED").read_text(), json.loads(record.read_text())["runner"],
                    record.with_suffix(".md").read_text(), record.with_name("nightly.log").read_text())

        def is_fresh(result):
            entry, runner, md, log = result
            return (entry == "fresh-entry" and runner["commit"] == fresh and runner["fallback"] is None
                    and all(fresh in output for output in (runner["note"], md, log)))

        bad = root / "known_bad.py"
        bad.write_text(SCRIPT.read_text().replace("sha = refresh(repo, cache)", "sha = cached_sha(cache)"))
        result = invoke(bad)
        assert result[0] == "stale-entry" and result[1]["commit"] == old and not is_fresh(result), result
        print("ok   known-bad launcher ignoring fetch is rejected")
        result = invoke()
        assert is_fresh(result), result
        assert git(repo, "rev-parse", "HEAD").decode().strip() == old
        assert git(repo, "symbolic-ref", "--short", "HEAD").strip() == b"main"
        assert local.read_text() == "local edits\n"
        print("ok   fetched runner and entry run without moving the local checkout")
        print("ok   fetched commit appears in record.json, record.md and nightly.log")

        def check_fallback(prefix):
            entry, runner, md, log = invoke()
            assert entry == "fresh-entry" and runner["commit"] == fresh and runner["fallback"].startswith(prefix), runner
            assert all("runner FALLBACK" in s and prefix in s and fresh in s for s in (runner["note"], md, log))
            assert git(root / "state/main", "rev-parse", "HEAD").decode().strip() == fresh

        script.write_text("invalid python!\n")
        git(upstream, "add", SOURCE)
        git(upstream, "-c", "user.name=Nightly Test", "-c", "user.email=nightly@example.test",
            "-c", "commit.gpgsign=false", "commit", "-qm", "broken extraction")
        check_fallback("extraction failed")
        print("ok   extraction failure preserves last good runner and records FALLBACK")

        git(repo, "remote", "set-url", "origin", str(root / "missing"))
        check_fallback("fetch failed")
        print("ok   fetch failure runs last good runner and records FALLBACK")
    print("nightly_suite_launcher selftest: all passed")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("command", choices=["run", "prepare", "selftest"])
    parser.add_argument("--repo")
    parser.add_argument("--cache", type=Path)
    args, runner_args = parser.parse_known_args()
    if args.command == "selftest" and not runner_args:
        return selftest()
    if not args.repo or args.cache is None:
        parser.error("--repo and --cache are required")
    if args.command == "run":
        launch(args.repo, args.cache, runner_args)
    elif args.command == "prepare" and not runner_args:
        try:
            refresh(args.repo, args.cache)
        except RuntimeError as err:
            parser.exit(1, f"nightly: {err}\n")
    else:
        parser.error("unexpected runner arguments")


if __name__ == "__main__":
    main()
