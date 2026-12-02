#!/usr/bin/env python3
"""Track the wall clock and judged sheets for one capped staged session."""

import argparse
import fcntl
import json
import math
import os
from pathlib import Path
import sys
import tempfile
import time


def finite(text):
    value = float(text)
    if not math.isfinite(value):
        raise argparse.ArgumentTypeError("expected a finite number")
    return value


def stage_list(text):
    stages = [stage.strip() for stage in text.split(",")]
    if not all(stages) or len(set(stages)) != len(stages):
        raise argparse.ArgumentTypeError("expected distinct, nonempty stage names")
    return stages


def stage_outcome(state):
    scores = [entry["score"] for entry in state["scores"]]
    if len(scores) >= 3 and max(scores[-2:]) <= max(scores[:-2]):
        return "stalled"
    cap = state["max_iters"]
    if cap is not None and len(scores) >= cap:
        return "iteration limit reached"
    return None


def finish_stage(state, outcome, now, note=""):
    stage = state["current_stage"]
    state["stage_history"].append(dict(
        stage=stage, outcome=outcome, ended_at=now, scores=state["scores"], note=note,
    ))
    next_index = len(state["stage_history"])
    stages = state["stages"]
    state["current_stage"] = stages[next_index] if next_index < len(stages) else None
    state["scores"] = []


def current_stage(state):
    stage = state["current_stage"]
    return f"Current stage: {stage}" if stage is not None else "Current stage: none (all stages finished)"


def save(path, state):
    with tempfile.NamedTemporaryFile(mode="w", dir=path.parent, delete=False) as temp:
        name = Path(temp.name)
        try:
            json.dump(state, temp, indent=2, allow_nan=False)
            temp.write("\n")
            temp.close()
            os.replace(name, path)
        finally:
            name.unlink(missing_ok=True)


def run(args, now):
    if args.command == "start":
        if args.hours <= 0 or (args.max_iters is not None and args.max_iters <= 0):
            raise ValueError("hours and max-iters must be positive")
        args.dir.mkdir(parents=True, exist_ok=True)
    path = args.dir / "session.json"
    if args.command != "start" and not path.is_file():
        raise ValueError(f"no session at {path}; run start first")
    with (args.dir / "session.lock").open("a") as lock:
        fcntl.flock(lock, fcntl.LOCK_EX)
        if args.command == "start":
            if path.exists():
                raise ValueError(f"session already started at {path}")
            save(path, dict(
                started_at=now, hours=args.hours, max_iters=args.max_iters,
                stages=args.stages, current_stage=args.stages[0], scores=[], stage_history=[],
            ))
            print(f"Started session at {path}")
            return 0

        state = json.loads(path.read_text())
        if "stages" not in state:
            state.update(stages=["head"], current_stage="head", stage_history=[])
            state.setdefault("max_iters", None)
            outcome = stage_outcome(state)
            if outcome:
                finish_stage(state, outcome, state["scores"][-1]["recorded_at"])

        elapsed = now - state["started_at"]
        timed_out = elapsed >= state["hours"] * 3600
        if args.command == "status":
            print(current_stage(state))
            scores = [entry["score"] for entry in state["scores"]]
            cap = state["max_iters"]
            print(f"Elapsed: {elapsed:.1f}s / {state['hours']:g}h")
            print(f"Iterations: {len(scores)}" + (f" / {cap}" if cap is not None else ""))
            print(f"Scores: {scores}")
            print(f"Best score: {max(scores) if scores else 'none'}")
            print(f"Wall clock limit: {'reached' if timed_out else 'clear'}")
            print("Stage history: " + json.dumps(state["stage_history"], indent=2))
            return 0

        stopped = []
        if state["current_stage"] is None:
            stopped.append("all stages finished")
        # Work started in time can still be scored or passed after the deadline.
        if args.command == "check" and timed_out:
            stopped.append("wall clock limit reached")
        if stopped or args.command == "check":
            print(current_stage(state))
        if stopped:
            print("Stop: " + ", ".join(stopped), file=sys.stderr)
            return 1
        if args.command == "check":
            print("Session may continue")
            return 0

        stage = state["current_stage"]
        if args.command == "record":
            state["scores"].append(dict(score=args.score, note=args.note, recorded_at=now))
            print(f"Recorded {stage} iteration {len(state['scores'])}: {args.score:g}")
            outcome = stage_outcome(state)
            note = ""
        else:
            outcome = "passed"
            note = args.note
        if outcome:
            finish_stage(state, outcome, now, note)
            print(f"Stage {stage} ended: {outcome}")
        save(path, state)
        print(current_stage(state))
        return 0


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    commands = parser.add_subparsers(dest="command", required=True)
    for command in ("start", "check", "record", "pass-stage", "status"):
        sub = commands.add_parser(command)
        sub.add_argument("--dir", required=True, type=Path)
        sub.add_argument("--now", type=finite, help="override Unix time for a dry run")
        if command == "start":
            sub.add_argument("--hours", type=finite, default=2)
            sub.add_argument("--stages", type=stage_list, default="head")
            sub.add_argument("--max-iters", type=int)
        if command == "record":
            sub.add_argument("--score", type=finite, required=True)
        if command in ("record", "pass-stage"):
            sub.add_argument("--note", default="")
    args = parser.parse_args()
    try:
        return run(args, time.time() if args.now is None else args.now)
    except (OSError, KeyError, TypeError, ValueError) as error:
        print(f"session_guard: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
