#!/usr/bin/env python3
"""The navigation arenas' driver (docs/MOVEMENT_MIND.md §4, built as §4.1 says).

  living/tools/nav_arena.py ARENA --run core-nav-… [--variant V …] [--law off|on …]
                            [--subject body|click …] [--reps 5] [--out DIR]

ARENA is n1 (unfamiliar town), n2 (blocked route), n3 (moving crowd) or n4 (chase and flight).
The run is a published verify-core run on the island seed (`verify.py launch --run core-nav-…
--seed island`), on a scratch server: LIVING_STDB_URL / LIVING_STDB_CONTAINER as verify.py.
Never a paused reference world, never the trial server while the merge gate runs.
The driver pauses the borrowed scratch world on exit. Its launcher still owns deletion.

Each phase (arena, variant, law, subject kind) uses fresh subjects: spawned adults (`body`, a
walk ordered with `mind_act`) or player identities that join and click (`click`, `human_act`).
Fixtures are characters acting through the ordinary skills (a gate-keeper closes a gate, walkers
walk, a chaser chases). Nothing is installed in a subject and the subject is told nothing.

Writes, per phase, `<out>/<arena>-<variant>-<law>-<subject>/`:
  walks.jsonl     one line per walk: who, start, goal, the order's authority time, arrival or
                  timeout, the goto outcome told, prior known cells in the arena box, the true
                  optimal from `nav_optimal`, the belief snapshot file
  belief-*.json   the subject's known_ground, remembered gates and the world's ground edits at
                  the order (what `nav_optimal` reads for the known-map optimal)
  bodies.jsonl    transaction updates for the cast's body, queued acts, activity and steering
  stimuli.jsonl   what the driver did and when (authority time), with the clock's spread
  bench.json      `bench.py` over the phase: tick spans (`tick.motion`), body writes
  phase.json      the setup: sites, laws, cast, guards (known_ground rows and bytes)
`living/tools/nav_report.py` computes the measures from these folders.
"""
import argparse
import json
import math
import os
import random
import re
import subprocess
import sys
import threading
import time
from contextlib import contextmanager
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / ".agents/skills/verify-core/scripts"))
sys.path.insert(0, str(ROOT / "living/tools"))
import input_latency  # noqa: E402
import scenes  # noqa: E402
import walk_times  # noqa: E402
import world_delete  # noqa: E402
from nav_report import path_crosses  # noqa: E402

STDB = str(ROOT / "living/tools/stdb")
TARGET = Path(os.environ.get("CARGO_TARGET_DIR", str(ROOT / "living/target")))
BLOCKS = (2, 4, 7, 8, 9)  # water, rock, wall, drop, low: not walked
OPAQUE = (4, 7)  # rock and wall stop sight
ARRIVE_M = 2.5


def ensure_nav_optimal():
    """Return the `nav_optimal` example binary in `TARGET`, building it if absent or older than
    `living/rules` sources (so a fresh private CARGO_TARGET_DIR works without a manual pre-build)."""
    exe = TARGET / "release/examples/nav_optimal"
    newest = max((p.stat().st_mtime for p in (ROOT / "living/rules").rglob("*.rs")), default=0.0)
    if exe.exists() and exe.stat().st_mtime >= newest:
        return exe
    slot = Path.home() / "slop-mq/build-slot"
    cmd = ([str(slot)] if slot.exists() and os.access(slot, os.X_OK) else []) + [
        "cargo", "build", "--release", "--locked",
        "--manifest-path", str(ROOT / "living/Cargo.toml"),
        "-p", "living-rules", "--example", "nav_optimal",
    ]
    env = dict(os.environ, CARGO_TARGET_DIR=str(TARGET))
    out = subprocess.run(cmd, cwd=ROOT, env=env, capture_output=True, text=True, timeout=1800)
    if out.returncode:
        raise RuntimeError(f"build nav_optimal (exit {out.returncode}): {out.stderr[-600:]}")
    return exe


def log(*a):
    print(time.strftime("%H:%M:%S"), *a, flush=True)


class World:
    """The arena's world: tiles, sites, the clock, calls and rows."""

    def __init__(self, run, scene=None):
        self.s = scene if scene is not None else scenes.Scene(run, "nav")
        self.owner = walk_times.owner_token()
        self.s.token = self.owner
        self.run = run
        self.input_latency = False
        w = self.s.rows("SELECT width, height FROM world")[0]
        self.W, self.H = w["width"], w["height"]
        self.tiles = bytearray(self.W * self.H)
        for row in self.s.rows("SELECT * FROM terrain_chunk"):
            data = row["tiles"]
            data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
            cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
            for k, t in enumerate(data):
                x, y = cx * 16 + k % 16, cy * 16 + k // 16
                if x < self.W and y < self.H:
                    self.tiles[y * self.W + x] = t
        self.tiles_file = self.s.out / "nav-tiles.bin"
        self.tiles_file.write_bytes(bytes(self.tiles))

    # ---- ground ----
    def tile(self, x, y):
        x, y = int(math.floor(x)), int(math.floor(y))
        if not (0 <= x < self.W and 0 <= y < self.H):
            return 4
        return self.tiles[y * self.W + x]

    def walk(self, x, y, shut=()):
        return self.tile(x, y) not in BLOCKS and (int(x), int(y)) not in shut

    def nearest_walkable(self, p, shut=(), within=12):
        cx, cy = int(math.floor(p[0])), int(math.floor(p[1]))
        for r in range(within + 1):
            best = None
            for dy in range(-r, r + 1):
                for dx in range(-r, r + 1):
                    if max(abs(dx), abs(dy)) != r:
                        continue
                    q = (cx + dx + 0.5, cy + dy + 0.5)
                    # Room on every side, so a body's centre can stand there.
                    if all(self.walk(q[0] + i, q[1] + j, shut) for i in (-1, 0, 1) for j in (-1, 0, 1)):
                        d = math.dist(q, p)
                        if best is None or d < best[0]:
                            best = (d, q)
            if best:
                return best[1]
        return None

    def line_clear(self, a, b):
        n = int(math.dist(a, b) * 2) + 1
        return all(self.tile(a[0] + (b[0] - a[0]) * k / n, a[1] + (b[1] - a[1]) * k / n) not in OPAQUE for k in range(n + 1))

    # ---- calls and rows ----
    def now(self):
        return self.s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def call(self, reducer, *args, check=True):
        return self.s.http_call(reducer, list(args), check=check)

    def rows(self, q):
        return self.s.http_rows(q)

    def law(self, name, value):
        scenes.set_law(self.s, name, value)

    def law_value(self, name):
        return scenes.law_value(self.s, name)

    def meta(self):
        """What the report needs of the world in every phase.json."""
        return {"tiles_file": str(self.tiles_file), "W": self.W, "H": self.H,
                "laws": {k: self.law_value(k) for k in ("nav_belief", "ground_sight_m", "unknown_cost", "road_speed", "known_cells_pass", "mind_act_replaces")}}

    def bodies(self, ids):
        if not ids:
            return {}
        q = " OR ".join(f"id = {i}" for i in ids)
        return {b["id"]: b for b in self.rows(f"SELECT * FROM body WHERE {q}")}

    def pos(self, b, at=None):
        return walk_times.pose(b, at if at is not None else time.time() * 1000)

    def people(self, n):
        before = {c["id"] for c in self.rows("SELECT id FROM character")}
        for k in range(0, n, 50):
            self.call("spawn_crowd", min(50, n - k), True)
        made = sorted(c["id"] for c in self.rows("SELECT id FROM character") if c["id"] not in before)
        for a in made:
            self.call("set_behavior", a, json.dumps({"wait": 3600}))
        return made

    def known_rows(self, actor):
        return self.rows(f"SELECT * FROM known_ground WHERE actor = {actor}")

    def snapshot(self, actor, path):
        """What `nav_optimal` needs of a walker's belief, as it is now."""

        def ints(v):
            if isinstance(v, str):
                return list(bytes.fromhex(v.removeprefix("0x")))
            return list(v)

        known = [{"block": r["block"], "cells": ints(r["cells"]), "seen_at": ints(r["seen_at"])} for r in self.known_rows(actor)]
        gates = {g["id"]: g for g in self.rows("SELECT * FROM gate")}
        seen = [[gates[r["target"]]["x"], gates[r["target"]]["y"], r["state"] == 1] for r in self.rows(f"SELECT * FROM remembered WHERE observer = {actor}") if r["target"] in gates]
        edits = [{"chunk": e["chunk"], "epoch": e["id"], "tile": e["tile"], "before": e["before"]} for e in self.rows("SELECT * FROM ground_edit")]
        snap = {"known": known, "gates_seen": seen, "edits": edits}
        Path(path).write_text(json.dumps(snap))
        return snap

    def shut_tiles(self):
        return [[g["x"], g["y"]] for g in self.rows("SELECT * FROM gate") if not g["open"]]

    def cells_in_box(self, actor, box):
        """Known 4 m cells of `actor` inside box (x0, y0, x1, y1)."""
        n = 0
        for r in self.known_rows(actor):
            cells = r["cells"]
            cells = list(bytes.fromhex(cells.removeprefix("0x"))) if isinstance(cells, str) else list(cells)
            block = r["block"]
            bx, by = block & 0xFFFF, block >> 16
            for slot in range(64):
                mask = cells[2 * slot] | (cells[2 * slot + 1] << 8) if 2 * slot + 1 < len(cells) else 0
                if not mask:
                    continue
                cx, cy = bx * 8 + slot % 8, by * 8 + slot // 8
                for bit in range(16):
                    if mask >> bit & 1:
                        x, y = cx * 16 + (bit % 4) * 4 + 2, cy * 16 + (bit // 4) * 4 + 2
                        if box[0] <= x <= box[2] and box[1] <= y <= box[3]:
                            n += 1
        return n

    def optimal(self, walks, shut):
        """True-map optimal per walk (`nav_optimal`, no belief): time and length in metres."""
        q = [{"start": w["start"], "goal": w["goal"], "shut": shut, "known": [], "edits": [], "gates_seen": [], "road_speed": self.road, "unknown_cost": self.unknown, "path": w.get("path", False)} for w in walks]
        f = self.s.out / f"nav-opt-{time.time_ns()}.json"
        f.write_text(json.dumps(q))
        out = subprocess.run([str(ensure_nav_optimal()), str(self.tiles_file), str(self.W), str(self.H), str(f)], capture_output=True, text=True, timeout=600)
        if out.returncode:
            raise RuntimeError(f"nav_optimal: {out.stderr[-400:]}")
        return [json.loads(l) for l in out.stdout.splitlines() if l.startswith("{")]


class Phase:
    """One phase's recording: a body subscription, the stimulus log, bench alongside."""

    def __init__(self, world, folder, ids, seconds, bench=True, known_ids=(), bench_seconds=90, record_acts=False, gates=()):
        self.w, self.dir = world, Path(folder)
        self.dir.mkdir(parents=True, exist_ok=True)
        self.stim = (self.dir / "stimuli.jsonl").open("a")
        q = "SELECT * FROM body WHERE " + " OR ".join(f"id = {i}" for i in ids) if len(ids) <= 60 else "SELECT * FROM body"
        queries = [q]
        if record_acts:
            actors = " OR ".join(f"actor = {i}" for i in known_ids)
            subjects = " OR ".join(f"id = {i}" for i in known_ids)
            queries += [f"SELECT * FROM act_queue WHERE {actors}",
                        f"SELECT * FROM activity WHERE {subjects}",
                        f"SELECT * FROM steer WHERE {subjects}"]
        if known_ids:
            where = " OR ".join(f"actor = {i}" for i in known_ids)
            queries.append("SELECT * FROM known_ground WHERE " + where)
        if gates:
            queries.extend(f"SELECT * FROM remembered WHERE observer = {actor} AND target = {gate}"
                           for actor in known_ids for gate in gates)
        self.started_ms = time.time_ns() // 1_000_000
        with (self.dir / "bodies.jsonl").open("w") as output, (self.dir / "subscribe.log").open("w") as errors:
            self.sub = subprocess.Popen(
                [STDB, "subscribe", "-s", "local", world.s.db, *queries, "-t", str(int(seconds)), "--print-initial-update"],
                stdout=subprocess.PIPE if world.input_latency else output, stderr=errors, text=world.input_latency,
            )
        self.reader = None
        if world.input_latency:
            self.reader = threading.Thread(target=self.record_updates)
            self.reader.start()
        self.bench = None
        if bench:
            # A fixed window from the phase's start (its busiest walking), left to finish.
            self.bench = subprocess.Popen([sys.executable, str(ROOT / "living/tools/bench.py"), "--db", world.s.db, "--seconds", str(bench_seconds), "--body-writes"],
                                          stdout=(self.dir / "bench.txt").open("w"), stderr=subprocess.STDOUT, env={**os.environ, "LIVING_STDB": STDB})
        time.sleep(1.5)

    def record_updates(self):
        # This is after CLI decode, SDK apply and printing. It is a receipt upper bound.
        with self.sub.stdout as pipe, (self.dir / "bodies.jsonl").open("w") as output:
            for line in pipe:
                at = input_latency.epoch_ms()
                if line.startswith("{"):
                    try:
                        update = json.loads(line)
                    except ValueError:
                        pass
                    else:
                        update["input_latency_read_ms"] = at
                        line = json.dumps(update) + "\n"
                output.write(line)

    def mark(self, what, **kw):
        t0 = self.w.now()
        rec = {"what": what, "wall_ms": int(time.time() * 1000), "clock_ms": t0, **kw}
        self.stim.write(json.dumps(rec) + "\n")
        self.stim.flush()

    def close(self):
        self.stim.close()
        if self.bench:
            try:
                self.bench.wait(240)
            except subprocess.TimeoutExpired:
                pass
        for p in (self.sub, self.bench):
            if p and p.poll() is None:
                p.terminate()
                try:
                    p.wait(10)
                except subprocess.TimeoutExpired:
                    p.kill()
                    p.wait(timeout=10)
        if self.reader:
            self.reader.join()
            input_latency.capture_authority(walk_times.URL, self.w.s.db, self.w.owner,
                                            self.dir / "input-latency-authority.jsonl", self.started_ms)


def route_exits(world, folder, walks):
    """Join terminal planner diagnostics to scored walks by actor and authority timestamp."""
    pattern = re.compile(r"route_exit actor=(\d+) at_ms=(\d+) reason=(\w+)")
    exits = []
    log_path = folder / "route-exits.jsonl"
    # Read after the phase so diagnostics include refusals before the bench begins.
    with subprocess.Popen([STDB, "logs", "-s", "local", world.s.db],
                          stdout=subprocess.PIPE, text=True) as logs:
        for line in logs.stdout:
            match = pattern.search(line)
            if not match:
                continue
            actor, stamp, reason = match.groups()
            actor, stamp = int(actor), int(stamp)
            for walk in walks:
                if actor == walk["subject"] and walk["order_ms"][0] <= stamp <= walk["end_ms"]:
                    exits.append({"subject": actor, "walk": walk["walk"], "at_ms": stamp, "reason": reason})
    if logs.returncode != 0:
        raise RuntimeError(f"route diagnostics reader exited {logs.returncode}")
    log_path.write_text("".join(json.dumps(row) + "\n" for row in exits))


class Subject:
    """A walker: a spawned adult ordered with `mind_act` (body), or a player who clicks."""

    def __init__(self, world, kind, name, id=None):
        self.w, self.kind = world, kind
        if kind == "click":
            self.p = walk_times.Walker(world.s.db, world.owner, name)
            self.id = self.p.id
        else:
            self.id = id

    def go(self, at, run=False):
        node = {"do": "goto", "target": {"at": [round(at[0], 2), round(at[1], 2)]}}
        if run:
            node["run"] = True
        if self.kind == "click":
            code, body = walk_times.http(f"/v1/database/{self.w.s.db}/call/human_act", [json.dumps(node)], self.p.token)
            if code != 200:
                raise RuntimeError(f"human_act {code}: {body[:200]}")
        else:
            self.w.call("mind_act", self.id, [json.dumps(node)], "nav-arena")

    def keepalive(self):
        if self.kind == "click":
            self.p.keepalive()


def subjects(world, kind, n, tag):
    if kind == "click":
        return [Subject(world, "click", f"Nav{tag}{k}") for k in range(n)]
    return [Subject(world, "body", None, i) for i in world.people(n)]


def spread(world, centre, n, across, step=6.0, shut=()):
    """`n` starts `step` apart along the direction `across` (a unit vector) through `centre`."""
    out = []
    for k in range(n):
        off = (k - (n - 1) / 2) * step
        p = world.nearest_walkable((centre[0] + across[0] * off, centre[1] + across[1] * off), shut)
        out.append(p or centre)
    return out


def walks_to(world, phase, subs, legs, law, timeout_x=3.0, extra_s=20.0, run=False, box=None, record=None, after_dispatch=None):
    """Walk every subject through its `legs` (a list per subject of lists of points: one walk's
    waypoints, the last its goal), all at once, each walk ordered when the last ended. Returns
    the walk records."""
    out = []
    state = []
    shut = world.shut_tiles()
    for sub, walks in zip(subs, legs):
        state.append({"sub": sub, "walks": walks, "k": -1, "wp": 0, "rec": None})

    def order(st):
        st["k"] += 1
        st["wp"] = 0
        if st["k"] >= len(st["walks"]):
            st["rec"] = None
            return
        sub = st["sub"]
        b = world.bodies([sub.id])[sub.id]
        here = world.pos(b)
        pts = st["walks"][st["k"]]
        goal = pts[-1]
        opt = world.optimal([{"start": list(here), "goal": list(goal)}], shut)[0]
        snapf = phase.dir / f"belief-{sub.id}-{st['k']}.json"
        world.snapshot(sub.id, snapf)
        order_trace = {}
        if world.input_latency:
            clock = world.s.http_rows("SELECT tick, last_ms FROM clock")[0]
            t0 = clock["last_ms"]
            order_trace = {"stimulus_tick": clock["tick"]}
        else:
            t0 = world.now()
        send_ms = time.time_ns() / 1_000_000
        sub.go(pts[0], run)
        ack_ms = time.time_ns() / 1_000_000
        t1 = world.now()
        true_s = (opt["true"]["time_m"] / 1.3) if opt.get("true") else None
        st["rec"] = {"subject": sub.id, "kind": sub.kind, "law": law, "walk": st["k"], "start": [round(here[0], 2), round(here[1], 2)], "goal": [round(goal[0], 2), round(goal[1], 2)], "shut_tiles": shut,
                     "order_send_wall_ms": send_ms, "order_ack_wall_ms": ack_ms,
                     "waypoints": [[round(p[0], 2), round(p[1], 2)] for p in pts[:-1]], "order_ms": [t0, t1], **order_trace, "true": opt.get("true"), "belief_file": snapf.name,
                     "prior_cells_in_box": world.cells_in_box(sub.id, box) if box else None, "deadline_s": (timeout_x * true_s + extra_s) if true_s else 240.0}
        phase.mark("order", subject=sub.id, walk=st["k"], to=pts[0], goal=goal, kind=sub.kind)

    pending = iter(state)
    next_subject = next(pending, None)
    next_start = time.monotonic()
    while next_subject is not None or any(st["rec"] for st in state):
        if next_subject is not None and time.monotonic() >= next_start:
            order(next_subject)
            next_subject = next(pending, None)
            next_start = time.monotonic() + 2
        live = [st for st in state if st["rec"]]
        bodies = world.bodies([st["sub"].id for st in live])
        t = time.time() * 1000
        if after_dispatch and next_subject is None:
            after_dispatch(bodies)
            after_dispatch = None
        for st in live:
            sub, rec = st["sub"], st["rec"]
            sub.keepalive()
            b = bodies.get(sub.id)
            if not b:
                rec.update(outcome="no body", end_ms=world.now())
                out.append(rec)
                order(st)
                continue
            here = world.pos(b, t)
            pts = st["walks"][st["k"]]
            target = pts[st["wp"]]
            # A walk told as failed ends there (the body stands; that is not being stuck).
            failed = None
            if int(t / 400) % 5 == 0:
                for e in world.rows(f"SELECT id, at_ms, kind, text FROM experience WHERE observer = {sub.id}"):
                    if e["kind"] == "act" and e["at_ms"] >= rec["order_ms"][0] and "did not work out" in e["text"] and "goto" in e["text"]:
                        failed = e
            if failed and math.dist(here, pts[-1]) > ARRIVE_M:
                rec.update(outcome="failed", end_ms=failed["at_ms"], failure=failed["text"], end=[round(here[0], 2), round(here[1], 2)], left_m=round(math.dist(here, pts[-1]), 2))
            elif math.dist(here, target) <= ARRIVE_M:
                if st["wp"] + 1 < len(pts):
                    st["wp"] += 1
                    sub.go(pts[st["wp"]], run)
                    phase.mark("waypoint", subject=sub.id, walk=st["k"], to=pts[st["wp"]])
                    continue
                rec.update(outcome="arrived", end_ms=world.now(), end=[round(here[0], 2), round(here[1], 2)])
            elif (world.now() - rec["order_ms"][1]) / 1000 > rec["deadline_s"]:
                rec.update(outcome="timeout", end_ms=world.now(), end=[round(here[0], 2), round(here[1], 2)], left_m=round(math.dist(here, pts[-1]), 2))
            else:
                continue
            told = world.rows(f"SELECT id, at_ms, kind, text FROM experience WHERE observer = {sub.id}")
            rec["told"] = [e["text"] for e in sorted(told, key=lambda e: e["id"]) if e["at_ms"] >= rec["order_ms"][0] and e["kind"] == "act"][-3:]
            if record:
                record(rec)
            out.append(rec)
            order(st)
        time.sleep(0.4)
    with (phase.dir / "walks.jsonl").open("a") as f:
        for r in out:
            f.write(json.dumps(r) + "\n")
    return out


# ---- sites ----

def town(world, community):
    st = next(s for s in world.rows("SELECT * FROM settlement") if s["community"] == community)
    return (st["x"], st["y"]), st["radius_m"]


def gate_groups(world, community):
    tiles = [(g["x"], g["y"], g["id"]) for g in world.rows("SELECT * FROM gate") if g["community"] == community]
    left = {(x, y): i for x, y, i in tiles}
    groups = []
    while left:
        (x, y), i = left.popitem()
        grp, todo = [(x, y, i)], [(x, y)]
        while todo:
            a, b = todo.pop()
            for dx in (-1, 0, 1):
                for dy in (-1, 0, 1):
                    q = (a + dx, b + dy)
                    if q in left:
                        grp.append((q[0], q[1], left.pop(q)))
                        todo.append(q)
        cx = sum(g[0] for g in grp) / len(grp) + 0.5
        cy = sum(g[1] for g in grp) / len(grp) + 0.5
        groups.append({"centre": (cx, cy), "tiles": [(g[0], g[1]) for g in grp], "ids": [g[2] for g in grp]})
    return groups


def outside(world, centre, gate, metres):
    d = math.dist(gate, centre) or 1.0
    u = ((gate[0] - centre[0]) / d, (gate[1] - centre[1]) / d)
    return world.nearest_walkable((gate[0] + u[0] * metres, gate[1] + u[1] * metres)), u


def structure_near(world, kind, centre, radius):
    rows = [s for s in world.rows(f"SELECT * FROM structure WHERE kind = '{kind}'") if math.dist((s["x"], s["y"]), centre) <= radius]
    rows.sort(key=lambda s: math.dist((s["x"], s["y"]), centre))
    return rows


def through(world, start, goal, shut, parts=3):
    """Waypoints along the true optimal path from start to goal, at 1/parts, 2/parts …"""
    q = [{"start": list(start), "goal": list(goal), "shut": shut, "known": [], "edits": [], "gates_seen": [], "road_speed": world.road, "unknown_cost": world.unknown, "path": True}]
    f = world.s.out / f"nav-path-{time.time_ns()}.json"
    f.write_text(json.dumps(q))
    out = subprocess.run([str(ensure_nav_optimal()), str(world.tiles_file), str(world.W), str(world.H), str(f)], capture_output=True, text=True, timeout=600)
    r = json.loads(next(l for l in out.stdout.splitlines() if l.startswith("{")))
    path = (r.get("true") or {}).get("path") or []
    if len(path) < parts + 1:
        return []
    return [world.nearest_walkable((path[len(path) * k // parts][0] + 0.5, path[len(path) * k // parts][1] + 0.5)) for k in range(1, parts)]


# ---- arenas ----

def n1(world, out, variant, law, kind, reps):
    """N1 unfamiliar town: from outside the south gate, three places in turn."""
    if variant == "c":
        centre, radius = town(world, 7)  # Kettlebridge, on its terraces
        start, _ = outside(world, centre, (centre[0] - radius * 0.7, centre[1] + radius * 0.7), radius * 0.45)
        inn = structure_near(world, "inn", centre, radius) or structure_near(world, "hall", centre, radius)
        far = structure_near(world, "house", centre, radius)
        goals = [(inn[0]["x"], inn[0]["y"]), centre, (far[-1]["x"], far[-1]["y"])]
        box = (centre[0] - radius - 40, centre[1] - radius - 40, centre[0] + radius + 40, centre[1] + radius + 40)
    else:
        centre, radius = town(world, 1)  # Brackenford
        groups = gate_groups(world, 1)
        south = max(groups, key=lambda g: g["centre"][1])
        north = min(groups, key=lambda g: g["centre"][1])
        start, _ = outside(world, centre, south["centre"], 10)
        inn = structure_near(world, "inn", centre, radius)
        goals = [(inn[0]["x"], inn[0]["y"]), centre, north["centre"]]
        box = (centre[0] - radius - 40, centre[1] - radius - 40, centre[0] + radius + 40, centre[1] + radius + 40)
    goals = [world.nearest_walkable(g) for g in goals]
    told = list(goals)
    if variant == "d":
        rng = random.Random(6)
        for _ in range(64):
            a = rng.uniform(0, 2 * math.pi)
            p = world.nearest_walkable((goals[1][0] + 6 * math.cos(a), goals[1][1] + 6 * math.sin(a)), within=1)
            if p and 5.0 <= math.dist(p, goals[1]) <= 7.0:
                told[1] = p
                break
    world.law("nav_belief", law == "on")
    subs = subjects(world, kind, reps, f"n1{variant}{law}")
    if world.input_latency:
        world.law("latency_nav_from", min(sub.id for sub in subs))
    d = math.dist(start, centre) or 1.0
    across = (-(centre[1] - start[1]) / d, (centre[0] - start[0]) / d)
    starts = spread(world, start, reps, across)
    for sub, p in zip(subs, starts):
        world.call("place_at", sub.id, p[0], p[1])
    time.sleep(3.0)
    folder = Path(out) / f"n1-{variant}-{law}-{kind}"
    phase = Phase(world, folder, [s.id for s in subs], 1500, known_ids=[s.id for s in subs], record_acts=True)
    shut = world.shut_tiles()
    legs = []
    for p in starts:
        walks, here = [], p
        for g in told:
            wps = through(world, here, g, shut) if variant == "b" else []
            walks.append([*wps, g])
            here = g
        legs.append(walks)
    (folder / "phase.json").write_text(json.dumps({"arena": "n1", "variant": variant, "law": law, "kind": kind, "start": start, "starts": starts, "goals": goals, "told": told, "box": box,
                                                   "subjects": [s.id for s in subs], **world.meta()}, indent=1))
    recs = walks_to(world, phase, subs, legs, law, box=box)
    phase.close()
    route_exits(world, folder, recs)
    guards(world, folder, [s.id for s in subs])
    return recs


def keeper_act(world, keeper, gid, tile, skill):
    centre = (tile[0] + 0.5, tile[1] + 0.5)
    shut = {tuple(p) for p in world.shut_tiles()}
    adjacent = [(centre[0] + dx, centre[1] + dy) for dx, dy in ((1, 0), (0, 1), (-1, 0), (0, -1), (1, 1), (1, -1), (-1, 1), (-1, -1))]
    p = next((q for q in adjacent if world.walk(*q, shut) and world.line_clear(q, centre)), None)
    if p is None:
        p = world.nearest_walkable(centre)
    placement = world.call("place_at", keeper, p[0], p[1], check=False)
    if placement.returncode != 0:
        if placement.returncode != 504:
            raise RuntimeError(f"placing gate keeper #{keeper} failed: {placement.stdout}")
        # A durability timeout can still commit. Confirm the position before giving an order.
        end = time.monotonic() + 5
        while time.monotonic() < end:
            body = world.bodies([keeper]).get(keeper)
            if body and math.dist(world.pos(body), p) < 0.1:
                break
            time.sleep(0.25)
        else:
            raise RuntimeError(f"gate keeper #{keeper} placement could not be confirmed")
    time.sleep(0.6)
    result = world.call("mind_act", keeper, [json.dumps({"do": skill, "target": {"id": gid}})], "nav-arena", check=False)
    if result.returncode not in (0, 504):
        raise RuntimeError(f"{skill} gate #{gid} failed: {result.stdout}")


def set_gate(world, keeper, group, open_, subjects=()):
    refresh = time.monotonic()
    pending = list(zip(group["ids"], group["tiles"]))
    for _ in range(2):
        retry = []
        for gid, tile in pending:
            if time.monotonic() >= refresh:
                for sub in subjects:
                    sub.keepalive()
                refresh = time.monotonic() + 15
            if world.rows(f"SELECT open FROM gate WHERE id = {gid}")[0]["open"] == open_:
                continue
            keeper_act(world, keeper, gid, tile, "open" if open_ else "close")
            end = time.monotonic() + 12
            while time.monotonic() < end:
                if world.rows(f"SELECT open FROM gate WHERE id = {gid}")[0]["open"] == open_:
                    break
                time.sleep(0.3)
            else:
                retry.append((gid, tile))
        if not retry:
            break
        pending = retry
    return all(g["open"] == open_ for g in world.rows("SELECT * FROM gate") if g["id"] in group["ids"])


def n2(world, out, variant, law, kind, reps):
    """N2 blocked route: a route walked once, its gate shut out of sight, the walk again."""
    centre, radius = town(world, 1)
    groups = gate_groups(world, 1)
    a = max(groups, key=lambda g: g["centre"][1])
    b = min((g for g in groups if g is not a), key=lambda g: math.dist(g["centre"], a["centre"]))
    start, u = outside(world, centre, a["centre"], 10)
    goal = world.nearest_walkable(centre)
    b_out, _ = outside(world, centre, b["centre"], 10)
    far = world.nearest_walkable((a["centre"][0] + u[0] * 75, a["centre"][1] + u[1] * 75), within=20)
    keeper = next(m["member"] for m in world.rows("SELECT * FROM membership WHERE community = 1") if world.bodies([m["member"]]))
    world.call("set_behavior", keeper, json.dumps({"wait": 3600}))
    mid_close = variant == "mid-close"
    if not set_gate(world, keeper, a, True) and mid_close:
        raise RuntimeError("N2 mid-close requires gate A to start open")
    if mid_close:
        # Leave a channel through the gate group and close it during the walk.
        # Closing the whole group one tile at a time lets walkers reach it
        # before the final tile shuts. Use a local destination so the initial
        # walking leg includes the gate.
        start, _ = outside(world, centre, a["centre"], 38)
        far = start
        goal, _ = outside(world, centre, a["centre"], -10)
        shut = world.shut_tiles()
        request = {"start": start, "goal": goal, "path": True}
        route = world.optimal([request], shut)[0]["true"]
        opening = set(map(tuple, route["path"])) & set(map(tuple, a["tiles"])) if route else set()
        if not opening:
            raise RuntimeError("N2 mid-close setup has no open route through gate A")
        # Preserve the adjacent tiles needed for diagonal steps in the route.
        for p, q in zip(route["path"], route["path"][1:]):
            if p[0] != q[0] and p[1] != q[1]:
                opening.update(((p[0], q[1]), (q[0], p[1])))
        channel = [(gid, tile) for gid, tile in zip(a["ids"], a["tiles"]) if tuple(tile) in opening]
        rest = [(gid, tile) for gid, tile in zip(a["ids"], a["tiles"]) if tuple(tile) not in opening]
        if not set_gate(world, keeper, {"ids": [gid for gid, _ in rest],
                                       "tiles": [tile for _, tile in rest]}, False):
            raise RuntimeError("N2 mid-close could not prepare the remaining gate tiles")
        a = {**a, "ids": [gid for gid, _ in channel], "tiles": [tile for _, tile in channel]}
        if not world.optimal([request], world.shut_tiles() + a["tiles"])[0]["true"]:
            raise RuntimeError("N2 mid-close needs a reachable alternative with the channel shut")
    world.law("nav_belief", law == "on")
    subs = subjects(world, kind, reps, f"n2{variant}{law}")
    if world.input_latency:
        world.law("latency_nav_from", min(sub.id for sub in subs))
    across = (-u[1], u[0])
    starts = spread(world, start, reps, across, step=2 if mid_close else 6.0)
    for sub, p in zip(subs, starts):
        world.call("place_at", sub.id, p[0], p[1])
    time.sleep(3.0)
    folder = Path(out) / f"n2-{variant}-{law}-{kind}"
    warmup = Phase(world, folder / "warmup", [s.id for s in subs] + [keeper], 1800, bench=False)
    box = (centre[0] - radius - 80, centre[1] - radius - 80, centre[0] + radius + 80, centre[1] + radius + 80)
    # Warm-up: start → goal → start (through gate A); lead variant A through the second gate too.
    alternative = [[b["centre"], b_out], [b["centre"], goal]] if variant == "a" else []
    warm = [[[goal], [p]] + alternative for p in starts]
    warmup.mark("warmup")
    warmups = walks_to(world, warmup, subs, warm, law, box=box)
    warmup.close()
    # Out of sight of gate A: 75 m out along its road.
    fars = starts if mid_close else spread(world, far, reps, across)
    for sub, p in zip(subs, fars):
        world.call("place_at", sub.id, p[0], p[1])
    time.sleep(2.0)
    gate_trace_start = time.time_ns() // 1_000_000
    ok = None if mid_close else set_gate(world, keeper, a, False, subs)
    shut_ms = None if mid_close else world.now()
    reopened = None
    if variant == "c":
        # Let each subject see the closed gate, then open it out of their sight.
        near, _ = outside(world, centre, a["centre"], 3)
        closed = {tuple(tile) for tile in world.shut_tiles()}
        viewpoints = spread(world, near, reps, across, shut=closed)
        for sub, p in zip(subs, viewpoints):
            sub.keepalive()
            world.call("place_at", sub.id, p[0], p[1])
            sub.go(p)
        time.sleep(5.0)
        for sub, p in zip(subs, fars):
            world.call("place_at", sub.id, p[0], p[1])
        reopened = set_gate(world, keeper, a, True, subs)
    world.call("place_at", keeper, goal[0], goal[1])
    remembered_open, remembered_alternative = {}, {}
    for sub in subs:
        r = world.rows(f"SELECT * FROM remembered WHERE observer = {sub.id}")
        remembered_open[sub.id] = sorted(x["state"] for x in r if x["target"] in a["ids"])
        remembered_alternative[sub.id] = sorted(x["state"] for x in r if x["target"] in b["ids"])

    phase = Phase(world, folder, [s.id for s in subs] + [keeper], 1800,
                  known_ids=[s.id for s in subs], record_acts=True,
                  gates=a["ids"] if mid_close else ())
    phase.started_ms = gate_trace_start
    if not mid_close:
        phase.mark("gate shut", gate=a["ids"], tiles=a["tiles"], all_shut=ok, completed_ms=shut_ms)
    if variant == "c":
        phase.mark("gate reopened", gate=a["ids"], ok=reopened)
    (folder / "phase.json").write_text(json.dumps({"arena": "n2", "variant": variant, "law": law, "kind": kind, "gate_a": a, "gate_b": b, "start": start, "far": far, "goal": goal,
                                                   "keeper": keeper, "subjects": [s.id for s in subs], "remembered_a_states_at_order": remembered_open,
                                                   "remembered_b_states_at_order": remembered_alternative, "gate_a_shut_at_test_start": ok if variant != "c" else None,
                                                   "gate_a_reopened_at_test_start": reopened, "bench_window": "test",
                                                   "calendar": world.rows("SELECT epoch_ms, day_ms FROM world")[0],
                                                   "warmups_arrived": sum(w["outcome"] == "arrived" for w in warmups), "warmups": len(warmups), "box": box,
                                                   **world.meta()}, indent=1, default=list))
    def close_after_dispatch(bodies):
        # The queued body order may take a graph slot to start. Verify every route
        # approaches the open gate before asking the keeper to close it.
        verified = {}
        started = time.monotonic()
        gate_tiles = {tuple(tile) for tile in a["tiles"]}
        while True:
            now = world.now()
            verified = {
                actor: path_crosses(world.pos(body, now), body["path"], gate_tiles)
                and math.hypot(body["vx"], body["vy"]) > 0.05
                for actor, body in bodies.items()
            }
            if all(verified.get(s.id) for s in subs) or time.monotonic() - started >= 6:
                break
            time.sleep(0.2)
            bodies = world.bodies([s.id for s in subs])
        phase.mark("before gate close", routes=verified, bodies=bodies)
        if not any(verified.values()):
            log("N2 mid-close: no dispatched route crosses the open channel")
            return
        all_shut = set_gate(world, keeper, a, False, subs)
        closed = [[g["x"], g["y"], g["changed_ms"]] for g in world.rows("SELECT * FROM gate")
                  if g["id"] in a["ids"] and not g["open"]]
        stamps = [stamp for _, _, stamp in closed]
        phase.mark("gate shut", gate=a["ids"], tiles=a["tiles"], all_shut=all_shut,
                   closed_tiles=closed, started_ms=min(stamps, default=None),
                   completed_ms=max(stamps, default=None))

    phase.mark("test walks")
    try:
        recs = walks_to(world, phase, subs, [[[goal]] for _ in subs], law, box=box,
                        after_dispatch=close_after_dispatch if mid_close else None)
    finally:
        phase.close()
    route_exits(world, folder, recs)
    guards(world, folder, [s.id for s in subs])
    return recs


def guards(world, folder, ids):
    rows = world.rows("SELECT * FROM known_ground")
    mine = [r for r in rows if r["actor"] in ids]

    def size(value):
        return len(value.removeprefix("0x")) // 2 if isinstance(value, str) else len(value)

    g = {"known_ground_rows": len(rows), "known_ground_rows_subjects": len(mine),
         "ground_edits": len(world.rows("SELECT id FROM ground_edit"))}
    g["known_ground_payload_bytes"] = sum(size(r["cells"]) + size(r["seen_at"]) for r in rows)
    g["subject_cells_bytes"] = sum(size(r["cells"]) + size(r["seen_at"]) for r in mine)
    (Path(folder) / "guards.json").write_text(json.dumps(g, indent=1))


def open_square(world, centre, size, within):
    """The centre of a size × size square of walkable tiles nearest `centre` (within `within`)."""
    best = None
    half = size // 2
    for r in range(0, int(within), 2):
        for k in range(max(1, int(2 * math.pi * r / 2))):
            a = 2 * math.pi * k / max(1, int(2 * math.pi * r / 2))
            c = (int(centre[0] + r * math.cos(a)), int(centre[1] + r * math.sin(a)))
            if all(world.walk(c[0] + i + 0.5, c[1] + j + 0.5) for i in range(-half, half + 1) for j in range(-half, half + 1)):
                return (c[0] + 0.5, c[1] + 0.5)
    return best


def goto_node(at, run=False):
    return {"do": {"skill": "goto", "target": {"at": [round(at[0], 2), round(at[1], 2)]}, "run": run}}


def person_sight(hour):
    # The shipped senses law for people without torches.
    return 11.0 if 6.0 <= hour < 20.0 else 6.0


def wait_for_light(world, light, subs):
    """Start a chase with at least 70 real seconds before the next light change."""
    if not light:
        return
    logged = False
    _, day_ms = scenes.world_hour(world.s)
    deadline = time.monotonic() + 2 * day_ms / 1000
    while True:
        hour, day_ms = scenes.world_hour(world.s)
        day = person_sight(hour) == 11
        change = 20 if day else (30 if hour >= 20 else 6)
        if light == ("day" if day else "night") and (change - hour) * day_ms / 24 >= 70_000:
            return
        if time.monotonic() >= deadline:
            raise RuntimeError(f"world clock did not reach a usable {light} window")
        if not logged:
            log(f"  waiting for {light}, world hour {hour:.2f}")
            logged = True
        for sub in subs:
            sub.keepalive()
        time.sleep(15)


def n3(world, out, variant, law, kind, reps):
    """N3 moving crowd: the subject crosses two opposing streams at adult walk pace."""
    n = 200 if variant == "w200" else 50
    centre, radius = town(world, 1)
    sq = open_square(world, centre, 32, radius) or open_square(world, centre, 32, 600)
    half = 15
    if not hasattr(world, "crowd"):
        world.crowd = []
    if len(world.crowd) < n:
        world.crowd += world.people(n - len(world.crowd))
    walkers = world.crowd[:n]
    lanes = {0: sq[1] - 4.0, 1: sq[1] + 4.0}
    rng = random.Random(3)
    for k, wid in enumerate(walkers):
        lane = k % 2
        y = lanes[lane] + rng.uniform(-2.5, 2.5)
        x = sq[0] + rng.uniform(-half, half)
        world.call("place_at", wid, x, y)
        a, b = (sq[0] - half, y), (sq[0] + half, y)
        if lane == 1:
            a, b = b, a
        if variant == "stop" and lane == 1:
            node = {"seq": [goto_node((sq[0] + rng.uniform(-6, 6), y)), {"wait": 3600}]}
        else:
            node = {"seq": [goto_node(b), goto_node(a)] * 30}
        world.call("set_behavior", wid, json.dumps(node))
    # Idle walkers past n stay out of the square.
    for wid in world.crowd[n:]:
        world.call("set_behavior", wid, json.dumps({"wait": 3600}))
        world.call("place_at", wid, sq[0] + 60, sq[1] + 60)
    world.law("nav_belief", law == "on")
    subs = subjects(world, kind, reps, f"n3{variant}{law}")
    starts = spread(world, (sq[0], sq[1] - half - 3), reps, (1.0, 0.0))
    goals = [world.nearest_walkable((p[0], sq[1] + half + 3)) for p in starts]
    for sub, p in zip(subs, starts):
        world.call("place_at", sub.id, p[0], p[1])
    time.sleep(6.0)
    folder = Path(out) / f"n3-{variant}-{law}-{kind}"
    phase = Phase(world, folder, [s.id for s in subs] + walkers, 900, known_ids=[s.id for s in subs])
    (folder / "phase.json").write_text(json.dumps({"arena": "n3", "variant": variant, "law": law, "kind": kind, "square": sq, "half": half, "walkers": walkers, "lanes": lanes,
                                                   "subjects": [s.id for s in subs], "starts": starts, "goals": goals, **world.meta()}, indent=1))
    recs = []
    # Three crossings each: there, back, there.
    legs = [[[g], [p], [g]] for p, g in zip(starts, goals)]
    recs = walks_to(world, phase, subs, legs, law, run=(variant == "run"))
    phase.close()
    for wid in walkers:
        world.call("set_behavior", wid, json.dumps({"wait": 3600}))
    guards(world, folder, [s.id for s in subs])
    return recs


def edge_spot(world, centre, radius, avoid):
    """Outside the town wall, away from gates: a point 8 m out from the wall with open field
    beyond; returns (spot, outward unit, wall point)."""
    for k in range(64):
        a = 2 * math.pi * k / 64
        u = (math.cos(a), math.sin(a))
        wall = None
        for r in range(int(radius * 0.4), int(radius * 1.4)):
            p = (centre[0] + u[0] * r, centre[1] + u[1] * r)
            if world.tile(*p) == 7:
                wall = p
            elif wall and world.walk(*p):
                break
        if not wall or any(math.dist(wall, g) < 40 for g in avoid):
            continue
        spot = (wall[0] + u[0] * 8, wall[1] + u[1] * 8)
        if all(world.walk(spot[0] + u[0] * d + u[1] * t, spot[1] + u[1] * d - u[0] * t) for d in range(-5, 30) for t in (-14, -7, 0, 7, 14)):
            return spot, u, wall
    return None


def pursuit_sites(world, centre, radius, reps):
    """Short routes with a reachable turn behind opaque ground, at day or night sight range."""
    def clear_walk(a, b):
        steps = math.ceil(math.dist(a, b) * 3)
        return all(world.walk(a[0] + (b[0] - a[0]) * i / steps, a[1] + (b[1] - a[1]) * i / steps)
                   for i in range(steps + 1))

    cx, cy = map(int, centre)
    edge = math.ceil(radius * 1.25)
    points = [(x + 0.5, y + 0.5) for y in range(cy - edge, cy + edge, 2) for x in range(cx - edge, cx + edge, 2)]
    random.Random(41).shuffle(points)
    sites = []
    for p in points:
        if not 0.45 * radius <= math.dist(p, centre) <= edge or not world.walk(*p):
            continue
        if any(math.dist(p, other[0]) < 34 for other in sites):
            continue
        for k in range(8):
            angle = k * math.pi / 4
            dx, dy = math.cos(angle), math.sin(angle)
            c = (p[0] + 5 * dx, p[1] + 5 * dy)
            midway = (p[0] + 2.6 * dx, p[1] + 2.6 * dy)
            if not clear_walk(p, c):
                continue
            for side in (-1, 1):
                q = (c[0] - side * 4 * dy, c[1] + side * 4 * dx)
                if clear_walk(c, q) and not world.line_clear(p, q) and not world.line_clear(midway, q):
                    sites.append((p, c, q))
                    break
            if sites and sites[-1][0] == p:
                break
        if len(sites) == reps:
            return sites
    raise RuntimeError(f"found {len(sites)} of {reps} required pursuit corners")


def n4(world, out, variant, law, kind, reps):
    """N4 chase and flight at a town edge: `fu`/`fk` flight from a chaser (ground unknown or
    known), `pu`/`pk` the subject pursuing a fixture round a corner. Night is when the world's
    clock says (the hour is recorded); no clock is changed."""
    centre, radius = town(world, 1)
    flight = variant in ("fu", "fk")
    gates = [g["centre"] for g in gate_groups(world, 1)]
    found = edge_spot(world, centre, radius, gates)
    if not found:
        raise RuntimeError("no town edge with open field away from gates")
    spot, u, wall = found
    tang = (-u[1], u[0])
    sites = None if flight else pursuit_sites(world, centre, radius, reps)
    world.law("nav_belief", law == "on")
    subs = subjects(world, kind, reps, f"n4{variant}{law}{world.light or ''}")
    fixtures = world.people(reps)
    suffix = f"-{world.light}" if world.light else ""
    folder = Path(out) / f"n4-{variant}-{law}-{kind}{suffix}"
    starts = []
    for k, (sub, fx) in enumerate(zip(subs, fixtures)):
        # Each pair along the wall, 40 m apart, so pairs do not meet.
        base = (spot[0] + tang[0] * (k - (reps - 1) / 2) * 40, spot[1] + tang[1] * (k - (reps - 1) / 2) * 40)
        p = world.nearest_walkable(base) if flight else sites[k][0]
        starts.append(p)
        world.call("place_at", sub.id, p[0], p[1])
    missing_after_warmup = set()
    if variant in ("fk", "pk"):
        # Warm-up: a walk out into the field and back, so the ground around is known.
        if flight:
            warm = [[[world.nearest_walkable((p[0] + u[0] * 25, p[1] + u[1] * 25))], [world.nearest_walkable((p[0] + tang[0] * 18, p[1] + tang[1] * 18))], [p]] for p in starts]
        else:
            warm = [[[c, q], [c, p]] for p, c, q in sites]
        tmp = Phase(world, folder / "warmup", [s.id for s in subs], 600, bench=False)
        walks_to(world, tmp, subs, warm, law)
        tmp.close()
        survivors = world.bodies([s.id for s in subs])
        for sub, p in zip(subs, starts):
            if sub.id in survivors:
                world.call("place_at", sub.id, p[0], p[1])
            else:
                missing_after_warmup.add(sub.id)
    wait_for_light(world, world.light, subs)
    phase = Phase(world, folder, [s.id for s in subs] + fixtures, 600, known_ids=[s.id for s in subs], bench_seconds=60)
    hour = scenes.world_hour(world.s)[0]
    sight = person_sight(hour)
    meta = {"arena": "n4", "variant": variant, "law": law, "kind": kind, "spot": spot, "outward": u, "wall": wall, "hour": round(hour, 2), "light": "day" if sight == 11.0 else "night", "subjects": [s.id for s in subs],
            "fixtures": fixtures, "starts": starts, "pursuit_sites": sites, "missing_after_warmup": sorted(missing_after_warmup),
            "sight_m": sight, "flee_clear": world.law_value("flee_clear"), **world.meta()}
    recs = []
    for k, (sub, fx, p) in enumerate(zip(subs, fixtures, starts)):
        if flight:
            c = world.nearest_walkable((p[0] + tang[0] * 12, p[1] + tang[1] * 12))
        else:
            c = sites[k][1]
        world.call("place_at", fx, c[0], c[1])
    time.sleep(2.0)
    t0 = world.now()
    starts_ms = {}
    for k, (sub, fx, p) in enumerate(zip(subs, fixtures, starts)):
        if sub.id in missing_after_warmup:
            continue
        if flight:
            # Close the initial 12 m gap until the subject can see its pursuer.
            world.call("set_behavior", fx, json.dumps(goto_node(p, True)))
        else:
            # The fixture walks just round the corner and waits out of the initial line of sight.
            world.call("set_behavior", fx, json.dumps({"seq": [goto_node(sites[k][2]), {"wait": 600}]}))
            if sub.kind == "body":
                chase = {"do": {"skill": "close_in", "target": {"id": fx}, "distance": 1.2, "run": True}}
                world.call("set_behavior", sub.id, json.dumps({"seq": [chase, {"wait": 600}]}))
            starts_ms[sub.id] = t0
    phase.mark("start", variant=variant)
    end = time.monotonic() + 60
    clicks = {s.id: 0 for s in subs if s.kind == "click"}
    id_filter = " OR ".join(f"id = {s.id}" for s in subs)
    intents = []
    while time.monotonic() < end:
        bodies = world.bodies([s.id for s in subs] + fixtures)
        steering = world.rows(f"SELECT id, goal, target, gx, gy, keep, unseen_ms FROM steer WHERE {id_filter}")
        intents.append({"at_ms": world.now(), "steer": steering})
        for sub, fx in zip(subs, fixtures):
            if sub.id in missing_after_warmup:
                continue
            sub.keepalive()
            if flight and sub.id not in starts_ms and sub.id in bodies and fx in bodies:
                me, him = world.pos(bodies[sub.id]), world.pos(bodies[fx])
                if math.dist(me, him) <= sight and world.line_clear(me, him):
                    starts_ms[sub.id] = world.now()
                    chase = {"do": {"skill": "close_in", "target": {"id": sub.id}, "distance": 1, "run": True}}
                    world.call("set_behavior", fx, json.dumps(chase))
                    if sub.kind == "body":
                        flee = {"do": {"skill": "flee", "target": {"id": fx}}}
                        world.call("set_behavior", sub.id, json.dumps({"seq": [flee, {"wait": 600}]}))
                    phase.mark("chase seen", subject=sub.id, fixture=fx)
            if sub.kind == "click" and flight and sub.id in starts_ms and time.monotonic() - clicks.get(sub.id, 0) > 1.0 and sub.id in bodies and fx in bodies:
                me, him = world.pos(bodies[sub.id]), world.pos(bodies[fx])
                d = math.dist(me, him)
                if 0 < d <= sight and world.line_clear(me, him):
                    away = (me[0] + (me[0] - him[0]) / d * 30, me[1] + (me[1] - him[1]) / d * 30)
                    sub.go(away, True)
                    phase.mark("click", subject=sub.id, to=away)
                clicks[sub.id] = time.monotonic()
            elif sub.kind == "click" and not flight and time.monotonic() - clicks.get(sub.id, 0) > 1.0 and sub.id in bodies and fx in bodies:
                # A player pursues by clicking where it sees the fixture, else where it last saw it
                # (a clear line within the shipped senses range).
                me, him = world.pos(bodies[sub.id]), world.pos(bodies[fx])
                if math.dist(me, him) <= sight and world.line_clear(me, him):
                    sub.go(him, True)
                    phase.mark("click", subject=sub.id, to=him, seen=True)
                clicks[sub.id] = time.monotonic()
        time.sleep(0.25)
    with (folder / "intents.jsonl").open("w") as stream:
        for sample in intents:
            stream.write(json.dumps(sample) + "\n")
    for sub, fx in zip(subs, fixtures):
        told = world.rows(f"SELECT id, at_ms, kind, text FROM experience WHERE observer = {sub.id}")
        rec = {"subject": sub.id, "fixture": fx, "kind": sub.kind, "law": law, "walk": 0, "start_ms": starts_ms.get(sub.id), "end_ms": world.now(),
               "told": [e["text"] for e in sorted(told, key=lambda e: e["id"]) if e["at_ms"] >= t0 and e["kind"] in ("act", "own")]}
        recs.append(rec)
        world.call("set_behavior", fx, json.dumps({"wait": 3600}))
        if sub.kind == "body" and sub.id not in missing_after_warmup:
            world.call("set_behavior", sub.id, json.dumps({"wait": 3600}))
    with (folder / "walks.jsonl").open("a") as f:
        for r in recs:
            f.write(json.dumps(r) + "\n")
    (folder / "phase.json").write_text(json.dumps(meta, indent=1))
    phase.close()
    guards(world, folder, [s.id for s in subs])
    return recs


ARENAS = {"n1": (n1, ["a", "b", "c", "d"]), "n2": (n2, ["a", "b", "c", "mid-close"]), "n3": (n3, ["w50", "w200", "stop", "run"]), "n4": (n4, ["fu", "fk", "pu", "pk"])}


@contextmanager
def paused_on_exit(run):
    scene = scenes.Scene(run, "nav")

    def status(result):
        if not result.returncode:
            return 200
        return 404 if "404 Not Found" in (result.stderr or "") else 0

    def read():
        result = scene.command("sql", "-s", "local", scene.db, "SELECT paused FROM world", check=False)
        return status(result), result.stdout

    try:
        yield World(run, scene)
    finally:
        state, why = world_delete.pause_confirmed(
            lambda: status(scene.call("set_paused", True, check=False)), read)
        if state not in ("paused", "gone"):
            raise RuntimeError(f"{scene.db}: {why}")


def main():
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("arena", choices=sorted(ARENAS))
    ap.add_argument("--run", required=True)
    ap.add_argument("--variant", action="append")
    ap.add_argument("--law", action="append", choices=["off", "on"])
    ap.add_argument("--subject", action="append", choices=["body", "click"])
    ap.add_argument("--reps", type=int, default=5)
    ap.add_argument("--light", choices=["day", "night"], help="N4 only: select one light condition (default: both)")
    ap.add_argument("--out")
    ap.add_argument("--input-latency", action="store_true", help="record N1/N2 authority and observer timings")
    ap.add_argument("--world-law", action="append", default=[], metavar="NAME=VALUE",
                    help="set a world law (JSON value) before the phases, e.g. mind_act_replaces=true (docs/INPUT_LATENCY.md); phase.json records it")
    a = ap.parse_args()
    if a.light and a.arena != "n4":
        ap.error("--light is only available for N4")
    if a.input_latency and a.arena not in ("n1", "n2"):
        ap.error("--input-latency supports N1 and N2")
    fn, variants = ARENAS[a.arena]
    with paused_on_exit(a.run) as world:
        world.input_latency = a.input_latency
        for law in a.world_law:
            name, value = law.split("=", 1)
            world.law(name, json.loads(value))
        world.road = float(world.law_value("road_speed") or 1.4)
        world.unknown = float(world.law_value("unknown_cost") or 1.5)
        out = Path(a.out or ROOT / ".local/living/nav" / a.run)
        out.mkdir(parents=True, exist_ok=True)
        lights = [a.light] if a.light or a.arena != "n4" else ["day", "night"]
        for v in a.variant or list(variants):
            for light in lights:
                world.light = light
                for law in a.law or ["off", "on"]:
                    for kind in a.subject or ["body", "click"]:
                        log(f"{a.arena} {v} {law} {kind}" + (f" {light}" if light else ""))
                        recs = fn(world, out, v, law, kind, a.reps)
                        if a.arena == "n4":
                            started = sum(r["start_ms"] is not None for r in recs)
                            log(f"  {started}/{len(recs)} chases started")
                        else:
                            arrived = sum(r.get("outcome") == "arrived" for r in recs)
                            log(f"  {arrived}/{len(recs)} arrived")
        world.law("nav_belief", False)
        if a.input_latency:
            world.law("latency_nav_from", 0)


if __name__ == "__main__":
    main()
