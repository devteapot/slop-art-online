#!/usr/bin/env python3
"""Assert core behavior through the authority on a shared-harness scratch run."""
import argparse
import importlib.util
import datetime
import json
import math
import re
import subprocess
import os
import time
import urllib.error
import urllib.request
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parents[4]
sys.path.insert(0, str(ROOT / "living/tools"))
from law_values import own_laws  # noqa: E402
from verify_credentials import private_dir, redact  # noqa: E402

STDB = ROOT / "living/tools/stdb"
BASE = ROOT / ".local/living/verify"


class Scene:
    def __init__(self, run, name):
        # gate-*: the merge's scene gate (living/tools/scene_gate.py), databases verify-gate-*.
        if not re.fullmatch(r"(core|gate)-[a-z0-9-]+", run):
            raise ValueError("use a core-* (or the scene gate's gate-*) run name with lowercase letters, digits and hyphens")
        self.out = BASE / run
        state = json.loads((self.out / "state.json").read_text())
        self.db = state["db"]
        if self.db != "verify-" + run or not state.get("published"):
            raise ValueError("use a published core-* or gate-* run created by verify.py launch")
        self.name = name
        self.results = {}
        self.log = self.out / f"{name}-actions.jsonl"

    def command(self, *args, check=True):
        r = subprocess.run([str(STDB), *args], capture_output=True, text=True, timeout=180)
        with self.log.open("a") as f:
            f.write(json.dumps({"at_ms": time.time_ns() // 1_000_000, "args": [redact(arg) for arg in args],
                                "exit": r.returncode, "stdout": redact(r.stdout), "stderr": redact(r.stderr)}) + "\n")
        if check and r.returncode:
            raise RuntimeError(f"stdb {args[0]} failed: {redact(r.stderr)[-500:]}")
        return r

    def call(self, reducer, *args, check=True):
        enc = [json.dumps(a) for a in args]
        if sum(map(len, enc)) > 64_000:
            return self.http_call(reducer, list(args), check)
        return self.command("call", "-s", "local", self.db, reducer, *enc, check=check)

    def http_call(self, reducer, args, check=True):
        """A call too big for the command line (a script is past the 128 KiB one argument may
        hold), over HTTP as the world admin (the CLI's identity)."""
        if not getattr(self, "token", None):
            out = self.command("login", "show", "--token").stdout
            self.token = next(line.rsplit(" is ", 1)[1].strip() for line in out.splitlines() if "auth token" in line and " is " in line)
        url = os.environ.get("LIVING_STDB_URL", "http://127.0.0.1:3300").rstrip("/")
        req = urllib.request.Request(f"{url}/v1/database/{self.db}/call/{reducer}", data=json.dumps(args).encode(), method="POST")
        req.add_header("Content-Type", "application/json")
        req.add_header("Authorization", f"Bearer {self.token}")
        try:
            with urllib.request.urlopen(req, timeout=180) as r:
                code, body = r.status, r.read().decode()
        except urllib.error.HTTPError as e:
            code, body = e.code, e.read().decode()
        safe_body = redact(body, (self.token,))
        with self.log.open("a") as f:
            f.write(json.dumps({"at_ms": time.time_ns() // 1_000_000, "args": ["call (http)", self.db, reducer, f"{len(json.dumps(args))} bytes"], "exit": 0 if code == 200 else 1, "stdout": safe_body, "stderr": ""}) + "\n")
        if check and code != 200:
            raise RuntimeError(f"{reducer} over HTTP failed: {code} {safe_body[-500:]}")
        return subprocess.CompletedProcess([reducer], 0 if code == 200 else 1, body, "")

    def http_rows(self, query, *, token=None):
        """Rows over HTTP as the world admin by default (no CLI process per call: tens of ms, for polling a
        moment such as a windup starting)."""
        if token is None and not getattr(self, "token", None):
            out = self.command("login", "show", "--token").stdout
            self.token = next(line.rsplit(" is ", 1)[1].strip() for line in out.splitlines() if "auth token" in line and " is " in line)
        url = os.environ.get("LIVING_STDB_URL", "http://127.0.0.1:3300").rstrip("/")
        req = urllib.request.Request(f"{url}/v1/database/{self.db}/sql", data=query.encode(), method="POST")
        req.add_header("Authorization", f"Bearer {token or self.token}")
        with urllib.request.urlopen(req, timeout=30) as r:
            table = json.loads(r.read().decode())[-1]
        names = [e["name"]["some"] for e in table["schema"]["elements"]]
        return [dict(zip(names, row)) for row in table["rows"]]

    def rows(self, query, label=None):
        r = self.command("sql", "--format", "json", "-s", "local", self.db, query)
        response = json.loads(next(line for line in r.stdout.splitlines() if line.startswith("[")))
        table = response[-1]
        names = [e["name"]["some"] for e in table["schema"]["elements"]]
        rows = [dict(zip(names, row)) for row in table["rows"]]
        if label:
            (self.out / f"{self.name}-{label}.json").write_text(redact(json.dumps(rows, indent=2)) + "\n")
        return rows

    def expect(self, name, passed, detail=None, fatal=True, known=False):
        status = ("XPASS" if passed else "XFAIL") if known else ("PASS" if passed else "FAIL")
        self.results[name] = {"passed": bool(passed), "status": status, "detail": detail}
        print(status + " " + name, flush=True)
        if not passed and fatal:
            raise AssertionError(f"{name}: {detail}")

    def wait(self, predicate, seconds=30, every=0.5):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            value = predicate()
            if value:
                return value
            time.sleep(every)
        raise TimeoutError(f"{self.name}: condition did not become true in {seconds} s")

    def graph(self, actor, node):
        self.call("set_behavior", actor, json.dumps(node))
        self.rows(f"SELECT * FROM brain WHERE id = {actor}", f"installed-graph-{actor}-{time.time_ns()}")

    def act(self, actor, node):
        self.call("mind_act", actor, [json.dumps(node)], "verify-core")

    def people(self, n):
        before = {c["id"] for c in self.rows("SELECT id FROM character")}
        self.call("spawn_crowd", n, True)
        made = [c["id"] for c in self.rows("SELECT id, name FROM character") if c["id"] not in before]
        self.expect("scene actors created", len(made) == n, made)
        for actor in made:
            self.graph(actor, {"wait": 120})
        return made

    def vitals(self, actor, label=None):
        return self.rows(f"SELECT * FROM vitals WHERE id = {actor}", label)[0]

    def needs(self, actor, label):
        v = self.vitals(actor)
        now = self.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        m = max(0, now - v["at_ms"]) / 60000
        n = {k: max(0, min(v[k] + v[k + "_rate"] * m, v["max_hp"] if k == "hp" else 100))
             for k in ("hp", "hunger", "energy")}
        (self.out / f"{self.name}-{label}.json").write_text(json.dumps({"vitals": v, "now_ms": now, "needs": n}, indent=2) + "\n")
        return n

    def inventory(self, actor, label=None):
        return {r["item"]: r["qty"] for r in self.rows(f"SELECT item, qty FROM inventory WHERE owner = {actor}", label)}

    def story(self, kind, actor, label=None):
        return self.rows(f"SELECT * FROM chronicle WHERE kind = '{kind}' AND a = {actor}", label)

    def told(self, actor, words, kind="act"):
        return [r for r in self.rows(f"SELECT kind, text FROM experience WHERE observer = {actor}")
                if r["kind"] == kind and words in r["text"]]


def tick(s):
    a, b = s.people(2)
    s.call("place_near", b, a)
    # Use authority timestamps and a longer window to average brief scheduling stalls.
    cadence_window = 20
    c0 = s.rows("SELECT * FROM clock", "clock-before")[0]
    time.sleep(cadence_window)
    c1 = s.rows("SELECT * FROM clock", "clock-after")[0]
    seconds = (c1["last_ms"] - c0["last_ms"]) / 1000
    ticks = c1["tick"] - c0["tick"]
    hz = ticks / seconds if seconds > 0 else 0.0
    s.expect("nominal 60 Hz ticks advance", seconds >= cadence_window - 2 and 50 <= hz <= 65,
             {"hz": hz, "seconds": seconds, "ticks": ticks})
    stats0 = s.rows("SELECT * FROM stats", "stats-before")[0]
    time.sleep(2)
    stats1 = s.rows("SELECT * FROM stats", "stats-after")[0]
    s.expect("housekeeping refreshes stats", stats1["at_ms"] > stats0["at_ms"] and stats1["ticks"] > stats0["ticks"])
    s.call("grant_items", a, "stone", 1)
    s.graph(a, {"first": [{"do": "rest"}]})
    s.wait(lambda: s.rows(f"SELECT skill FROM activity WHERE id = {a}")[0]["skill"] == "rest")
    # The giver's wait is 10 s, not 3 (2026-11-22): each poll is a CLI call (about 0.8 s under a
    # gate), and the first poll came 3.6 s after the graph was installed, after a 3 s wait had
    # ended, so the scene never saw it (gate 1122175431, batch 54). 10 s also keeps the pause
    # inside the wait, which a 3 s wait missed once (rates-2).
    s.graph(a, {"seq": [{"wait": 10}, {"do": "give", "target": {"id": b}, "item": "stone"}, {"wait": 120}]})
    s.wait(lambda: any(r["skill"] == "wait" and r["qty"] == 10 for r in s.rows(f"SELECT skill, qty FROM activity WHERE id = {a}")))
    s.call("set_paused", True)
    try:
        paused0 = s.rows("SELECT * FROM clock", "paused-clock-before")
        slow0 = s.rows("SELECT * FROM stats", "paused-stats-before")
        activity0 = s.rows(f"SELECT * FROM activity WHERE id = {a}", "paused-activity-before")
        time.sleep(5)
        paused1 = s.rows("SELECT * FROM clock", "paused-clock-after")
        slow1 = s.rows("SELECT * FROM stats", "paused-stats-after")
        activity1 = s.rows(f"SELECT * FROM activity WHERE id = {a}", "paused-activity-after")
        s.expect("pause stops ticks, housekeeping and completion", paused0 == paused1 and slow0 == slow1
                 and activity0 == activity1 and s.inventory(b).get("stone", 0) == 0)
    finally:
        s.call("set_paused", False)
    s.wait(lambda: s.inventory(b).get("stone", 0) == 1)
    s.expect("resume completes overdue work", bool(s.story("give", a, "resumed-gift")))
    s.call("set_profile", True)
    try:
        time.sleep(1)
    finally:
        s.call("set_profile", False)
    r = s.command("logs", "-s", "local", s.db)
    (s.out / "tick-profile.txt").write_text(redact(r.stdout))
    s.expect("profile emits actual tick spans", 'tick' in r.stdout and ('µs' in r.stdout or 'us' in r.stdout), s.db)


def person_pace():
    """The rules' `person_pace` law (a person's need rates against real time; 1.0 before iter-11)."""
    m = re.search(r"fn person_pace\(x\) \{ ([0-9.]+) \}", (Path(__file__).resolve().parents[4] / "living/scripts/skills.rhai").read_text())
    return float(m.group(1)) if m else 1.0


def needs(s):
    a = s.people(1)[0]
    k = person_pace()
    s.wait(lambda: s.vitals(a)["hunger_rate"] > 0)
    n0 = s.needs(a, "idle-before")
    time.sleep(8)
    n1 = s.needs(a, "idle-after")
    s.expect("hunger rises and idle energy falls", n1["hunger"] > n0["hunger"] + 0.4 * k and n1["energy"] < n0["energy"] - 0.1 * k, {"person_pace": k})
    s.graph(a, {"first": [{"do": "rest"}]})
    s.wait(lambda: s.vitals(a)["energy_rate"] > 0)
    rest0 = s.needs(a, "rest-before")
    time.sleep(8)
    rest1 = s.needs(a, "rest-after")
    s.expect("rest recovers energy over time", rest1["energy"] > rest0["energy"] + 0.4 * k)
    s.call("grant_items", a, "cooked_meat", 1)
    before = s.needs(a, "eat-before")
    s.graph(a, {"seq": [{"do": "eat", "item": "cooked_meat"}, {"wait": 120}]})
    s.wait(lambda: s.inventory(a).get("cooked_meat", 0) == 0)
    after = s.needs(a, "eat-after")
    s.expect("eating consumes food and reduces hunger", after["hunger"] < before["hunger"] - 10)
    w = s.rows("SELECT * FROM world", "world")[0]
    def night():
        now = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        hour = ((now - w["epoch_ms"] + w["day_ms"] * 7 // 24) % w["day_ms"]) / w["day_ms"] * 24
        return hour >= 20 or hour < 6
    print("Waiting for the real night boundary; no world clock is changed.", flush=True)
    s.wait(night, seconds=730, every=5)
    s.graph(a, {"first": [{"do": "rest"}]})
    s.wait(lambda: s.vitals(a)["rate_key"] & 2)
    cold = s.vitals(a, "cold")
    s.expect("actor is exposed to night cold", not cold["rate_key"] & (64 | 128))
    s.call("grant_items", a, "cloak", 1)
    s.graph(a, {"first": [{"do": "rest"}]})
    # The new rest resets the key to 0 before the needs are next read; wait for the key that
    # holds the cloak (bit 10) while still resting (bit 9) at night (bit 1), not that reset.
    s.wait(lambda: (s.vitals(a)["rate_key"] & (1024 | 512 | 2)) == (1024 | 512 | 2))
    warm = s.vitals(a, "cloaked")
    # An ordinary night's cold tires (1.5 a minute times `person_pace`, divided by the body's
    # hardiness gene) and does not hurt; only winter nights and nights in the rain do
    # (docs/SEEDED_LIVES.md).
    hardy = hardiness(s, a)
    s.expect("cloak removes the cold's tiring", abs(warm["energy_rate"] - cold["energy_rate"] - 1.5 * k / hardy) < 0.05,
             {"cold_energy_rate": cold["energy_rate"], "cloaked_energy_rate": warm["energy_rate"], "hardiness": hardy, "person_pace": k})
    s.expect("an ordinary night's cold does not hurt", abs(warm["hp_rate"] - cold["hp_rate"]) < 0.05,
             {"cold_hp_rate": cold["hp_rate"], "cloaked_hp_rate": warm["hp_rate"]})


def hardiness(s, actor):
    """The body's hardiness gene (1.0 when it has none)."""
    g = s.rows(f"SELECT genes FROM genome WHERE id = {actor}")
    return float(json.loads(g[0]["genes"]).get("hardiness", 1.0)) if g else 1.0


def seize(s):
    a, b, witness = s.people(3)
    s.call("place_near", b, a)
    s.call("place_near", witness, a)
    s.call("grant_items", b, "stone", 4)
    s.act(a, {"do": "seize", "target": {"id": b}, "item": "stone", "qty": 2})
    s.wait(lambda: s.told(a, "has not given in"))
    s.expect("seize refuses an unyielded healthy person", s.inventory(b, "refused-victim").get("stone") == 4
             and s.inventory(a, "refused-actor").get("stone", 0) == 0 and not s.story("seize", a))
    s.graph(b, {"seq": [{"do": "yield", "target": {"id": a}}, {"wait": 120}]})
    s.wait(lambda: s.story("yield", b))
    s.act(a, {"do": "seize", "target": {"id": b}, "item": "stone", "qty": 2})
    time.sleep(4)
    yielded = s.inventory(a).get("stone", 0) == 2
    s.rows(f"SELECT kind, text FROM experience WHERE observer = {a}", "yielded-seize-feedback")
    s.story("yield", b, "yield")
    s.expect("seize accepts a yielded healthy person", yielded,
             "act.rs skill_ctx must fill target.yielded_ago for seize; skills.rhai seize_check needs it.", fatal=False)
    if not yielded:
        s.call("grant_items", a, "spear", 1)
        # Blows do their full damage: stop striking once b is badly hurt (below the seize line).
        s.graph(a, {"first": [{"do": {"skill": "attack", "target": {"id": b}}}, {"wait": 1}]})
        s.wait(lambda: s.vitals(b)["hp"] / s.vitals(b)["max_hp"] < 0.3, seconds=65, every=0.1)
        s.graph(a, {"wait": 120})
        s.wait(lambda: all(r["skill"] != "attack" for r in s.rows(f"SELECT skill FROM activity WHERE id = {a}")))
        s.vitals(b, "beaten")
        s.act(a, {"do": "seize", "target": {"id": b}, "item": "stone", "qty": 2})
        s.wait(lambda: s.story("seize", a))
    s.expect("seize transfers exactly the requested quantity", s.inventory(b, "victim-after").get("stone") == 2
             and s.inventory(a, "actor-after").get("stone") == 2)
    s.expect("victim and witness perceive the force", bool(s.wait(lambda: s.told(b, "by force", "seize")))
             and bool(s.wait(lambda: s.told(witness, "by force", "seize"))))
    s.rows(f"SELECT kind, text FROM experience WHERE observer = {b}", "victim-feedback")
    s.rows(f"SELECT kind, text FROM experience WHERE observer = {witness}", "witness-feedback")
    s.story("seize", a, "chronicle")
    previous = max(r["at_ms"] for r in s.story("yield", b))
    s.call("grant_items", a, "spear", 1)
    # Yield checks refuse a repeat until the 20 s yield expires. Wait for a fresh yield, then
    # stage the first landed blow to be lethal. Repeated blows can run past the yield window.
    s.graph(b, {"first": [{"seq": [{"do": "yield", "target": {"id": a}}, {"wait": 5}]}]})
    renewed = s.wait(lambda: [r for r in s.story("yield", b) if r["at_ms"] > previous], seconds=30)[-1]
    s.http_call("admin_set_vitals", [b, 1.0])
    # An attack can land a fatal blow during a yield, and striking the yielded is news.
    s.graph(a, {"first": [{"do": {"skill": "attack", "target": {"id": b}}}, {"wait": 1}]})
    s.wait(lambda: not s.rows(f"SELECT alive FROM character WHERE id = {b}")[0]["alive"], seconds=90)
    dead = s.rows(f"SELECT * FROM character WHERE id = {b}", "killed")[0]
    news = [r for r in s.story("attack", a, "struck-yielded")
            if r["at_ms"] >= renewed["at_ms"] and "had yielded" in r["text"]]
    killing = s.story("killing", a, "killing")
    s.expect("a blow can kill someone who yielded, and striking them is news",
             "after yielding" in dead["cause"] and bool(killing) and bool(news),
             {"cause": dead["cause"], "yield": renewed, "killing": killing, "news": news})


def perceived_can(s):
    """A graph's `can` under the `perceived_can_on` law (perception parity,
    docs/PERCEPTION_PARITY_AUDIT.md): decided on what the actor perceives, as a player's client
    decides (`TargetFacts::perceived`), while the act itself is still checked on the truth. On an
    open line W stands beside T, who carries 3 meat and lacks something no one gathers (an arrow) and yields in W's sight. W's
    probe asks `can seize` T's meat, then that thing, and walks north (yes) or south (no). Law off
    (control, the leak): meat yes, the other no, so `can` tells W what T carries. Law on: yes to
    both (what T carries is not seen); W's seize of it is then refused truthfully (T does
    not have them) and T keeps its meat. Then U, carrying meat, yields while W stands 16 m off
    (out of sight); W is brought beside U within the yield's 20 s: law on, `can seize` is no (the
    yield was not seen, U is not hurt); law off, yes (the private yield). About 3 minutes."""
    people = {c["id"] for c in s.rows("SELECT id, kind FROM character WHERE alive = true") if c["kind"] == "person"}
    line = open_line(s, length=24, avoid=[(b["x"], b["y"]) for b in s.rows("SELECT id, x, y FROM body") if b["id"] in people])
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    w, t, u = cast = s.people(3)
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"W": w, "T": t, "U": u}) + "\n")
    rounds = iter(range(1000))
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def probe(target, item, label):
        """W's answer to `can seize` `item` from `target`: a walk 3 m north for yes, 3 m south for
        no, read from W's `activity` row (a walk has no cooldown and is never "already" done);
        W is put back where it stood afterwards."""
        b = s.rows(f"SELECT x, y FROM body WHERE id = {w}")[0]
        x, y = b["x"], b["y"]
        yes, no = [x, y + 3.0], [x, y - 3.0]
        s.graph(w, {"seq": [{"if": {"cond": {"can": {"skill": "seize", "target": {"id": target}, "item": item}},
                                    "then": {"do": {"skill": "goto", "target": {"at": yes}}},
                                    "else": {"do": {"skill": "goto", "target": {"at": no}}}}},
                            {"wait": 60 + next(rounds)}]})

        def answer():
            for r in s.http_rows(f"SELECT * FROM activity WHERE id = {w}"):
                t = r["target"]
                tx, ty = (t["x"], t["y"]) if isinstance(t, dict) else (t[2], t[3])
                if r["skill"] == "goto" and math.dist((tx, ty), yes) < 0.6:
                    return True
                if r["skill"] == "goto" and math.dist((tx, ty), no) < 0.6:
                    return False
            return None

        got = s.wait(lambda: (answer(),) if answer() is not None else None, seconds=20, every=0.2)[0]
        s.rows(f"SELECT * FROM activity WHERE id = {w}", f"probe-{label}")
        s.graph(w, {"wait": 60 + next(rounds)})
        s.call("place_at", w, x, y)
        time.sleep(0.5)
        return got

    def yield_now(who):
        """`who` yields (no one hurt it, so to no one): seen by whoever watches."""
        before = max([r["at_ms"] for r in s.story("yield", who)] or [0])
        s.graph(who, {"seq": [{"do": "yield"}, {"wait": 120 + next(rounds)}]})
        s.wait(lambda: [r for r in s.story("yield", who) if r["at_ms"] > before])
        return time.monotonic()

    try:
        for c in cast:
            s.graph(c, {"wait": 120 + next(rounds)})
        set_law(s, "perceived_can_on", False)
        s.call("place_at", w, line[10][0], line[10][1])
        s.call("place_at", t, line[11][0], line[11][1])
        s.call("place_at", u, line[23][0], line[23][1])
        s.call("grant_items", t, "meat", 3)
        s.call("grant_items", u, "meat", 3)
        time.sleep(46)  # a body is not second-guessed for 45 s after arrival (`brain.rs`)
        first = yield_now(t)
        s.expect("W saw T yield (a yield line in W's experience)", s.wait(lambda: s.told(w, "", "yield"), seconds=10), s.told(w, "", "yield"))
        # What T lacks: something no one gathers in a minute (T may have picked some food meanwhile).
        held = s.inventory(t, "t-before")
        lack = next(i for i in ("arrow", "salve", "obsidian", "hide", "flint") if not held.get(i))
        off = {i: probe(t, i, f"off-{i}") for i in ("meat", lack)}
        s.expect(f"law off: can seize T's meat yes, {lack} no (can reveals what T carries: the leak)", off == {"meat": True, lack: False}, {"answers": off, "held": held})
        set_law(s, "perceived_can_on", True)
        s.wait(lambda: own_laws(s.rows).get("perceived_can_on") == "true", 10)
        # A fresh yield in W's sight (the first is past its 20 s; a yield is not renewed while it holds).
        time.sleep(max(0.0, 21.0 - (time.monotonic() - first)))
        yield_now(t)
        on = {i: probe(t, i, f"on-{i}") for i in ("meat", lack)}
        s.expect(f"law on: can seize yes for meat and for {lack} (what T carries is not seen)", on == {"meat": True, lack: True}, on)
        t0 = now()
        s.act(w, {"do": "seize", "target": {"id": t}, "item": lack})
        s.wait(lambda: s.told(w, "does not have"), seconds=20)
        s.expect(f"law on: the seize of {lack} is refused truthfully, and T keeps its meat", s.inventory(t, "t-after").get("meat") == held.get("meat") and not s.inventory(w, "w-after").get(lack),
                 s.told(w, "does not have"))

        # An unseen yield: U yields while W is 13 m off, beyond the day's sight.
        s.graph(w, {"wait": 120 + next(rounds)})
        yielded = yield_now(u)
        s.call("place_at", w, line[22][0], line[22][1])
        time.sleep(1.5)
        s.expect("W saw no yield by U", not [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {w} AND kind = 'yield'") if r["subject"] == u])
        unseen_on = probe(u, "meat", "unseen-on")
        set_law(s, "perceived_can_on", False)
        s.wait(lambda: own_laws(s.rows).get("perceived_can_on") == "false", 10)
        unseen_off = probe(u, "meat", "unseen-off")
        inside = time.monotonic() - yielded < 19.0
        s.expect("unseen yield: law on can seize no, law off yes (the private yield), within the yield's 20 s",
                 inside and unseen_on is False and unseen_off is True, {"on": unseen_on, "off": unseen_off, "s_after_yield": round(time.monotonic() - yielded, 1)})
    finally:
        set_law(s, "perceived_can_on", False, check=False)
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})
        off_the_line(s, line, cast, dy=64)


def death_names(s):
    """A community member killed by an outsider in front of another member and a bystander.

    Who knew the dead by name when they died still names them in the death percept and at
    the remains; the killer reads the death as done by "you"; the bystander, who never knew
    either, reads strangers (`die`, `witnessed`, `perception::knows_name`)."""
    victim, member, killer, bystander = s.people(4)
    names = {c["id"]: c["name"] for c in s.rows("SELECT id, name FROM character")}
    vname, kname = names[victim], names[killer]
    community = f"Verify Hollow {victim}"
    s.act(victim, {"do": "found", "text": community})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {victim}"))
    s.call("place_near", member, victim)
    s.act(member, {"do": "join", "target": {"id": victim}})
    s.wait(lambda: s.rows(f"SELECT * FROM join_request WHERE asker = {member}"))
    s.act(victim, {"do": "welcome", "target": {"id": member}})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {member}"))
    s.rows(f"SELECT * FROM membership WHERE member = {victim} OR member = {member}", "membership-before")
    s.expect("the two share a community and the others belong to none",
             len({m["community"] for m in s.rows(f"SELECT community FROM membership WHERE member = {victim} OR member = {member}")}) == 1
             and not s.rows(f"SELECT * FROM membership WHERE member = {killer} OR member = {bystander}"))
    for w in (killer, bystander):
        s.call("place_near", w, victim)
    s.call("grant_items", killer, "spear", 1)
    # As in the play-test: the victim gives in, and the blows go on to death.
    s.graph(victim, {"seq": [{"do": "yield", "target": {"id": killer}}, {"wait": 120}]})
    s.wait(lambda: s.story("yield", victim))
    s.graph(killer, {"first": [{"do": {"skill": "attack", "target": {"id": victim}}}, {"wait": 1}]})
    s.wait(lambda: not s.rows(f"SELECT alive FROM character WHERE id = {victim}")[0]["alive"], seconds=90)
    s.graph(killer, {"wait": 120})
    dead = s.rows(f"SELECT * FROM character WHERE id = {victim}", "killed")[0]
    s.rows(f"SELECT * FROM membership WHERE member = {victim} OR member = {member}", "membership-after")
    known = s.rows(f"SELECT * FROM acquaintance WHERE known = {victim}", "acquaintance-after")
    s.expect("the surviving member keeps the dead's name as an acquaintance, and no one else gains it",
             sorted(r["observer"] for r in known) == [member], known, fatal=False)
    deaths = {w: s.wait(lambda w=w: [r["text"] for r in s.rows(f"SELECT kind, text FROM experience WHERE observer = {w}") if r["kind"] == "death"], seconds=20)
              for w in (member, killer, bystander)}
    # The remains are noticed when each mind next looks round (`brain.rs`, structures).
    remains = {w: s.wait(lambda w=w: [r["text"] for r in s.rows(f"SELECT kind, text FROM experience WHERE observer = {w}") if r["kind"] == "saw" and "remains of" in r["text"]], seconds=60)
               for w in (member, bystander)}
    texts = {"victim": vname, "killer": kname, "death": {names[w]: t for w, t in deaths.items()}, "remains": {names[w]: t for w, t in remains.items()}}
    (s.out / f"{s.name}-texts.json").write_text(json.dumps(texts, indent=2) + "\n")
    print(json.dumps(texts, indent=2), flush=True)
    s.expect("the victim yielded before the killing blow", "after yielding" in dead["cause"], dead["cause"], fatal=False)
    s.expect("a member who saw it names the dead in the death percept",
             any(t.startswith(vname + " was killed by a stranger") for t in deaths[member]), deaths[member], fatal=False)
    s.expect("a member names the dead at the remains", any(f"the remains of {vname}" in t for t in remains[member]), remains[member], fatal=False)
    s.expect("the killer reads the death as done by you",
             any(t.endswith("was killed by you") or "was killed by you after yielding" in t for t in deaths[killer]) and not any(kname in t for t in deaths[killer]),
             deaths[killer], fatal=False)
    s.expect("a bystander who knew neither reads strangers",
             any(t.startswith("A stranger was killed by a stranger") for t in deaths[bystander]) and any("the remains of a stranger" in t for t in remains[bystander]),
             {"death": deaths[bystander], "remains": remains[bystander]}, fatal=False)


def health_seen(s):
    """Another's health reaches a fighter as the band everyone sees, never as a number, except
    while the fighter's own appraisal of them holds (docs/PERCEPTION.md, `perception::health_seen`).

    Strangers fight in pairs; the scene plays the mind's part by reading each pending
    `deliberation` (fight reports, `act::fight_report`, arrive there) and skipping it, so the
    next report can come. Pair one fights once (band words); then a graph's `health_of` on it
    reads the band's middle, and B's exact health once A appraises B. Pair two: C appraises D
    and they fight within the 20 s reveal (exact for C, band for D), then fight again after it
    ends (band). Each pair fights at most twice so no one dies of the scene."""
    thought = {"kind": "verify", "summary": "scripted acknowledgement, no model",
               "detail": "", "latency_ms": 0, "tokens": 0, "model": "none", "reference": "verify-core-health-seen"}
    a, b, c, d = s.people(4)
    s.call("place_near", b, a)
    s.call("place_near", c, a)
    s.call("place_near", d, c)
    reports, seen = [], set()
    exact_re = re.compile(r"they have (\d+) of (\d+) health\.$")
    words = ("unhurt", "scratched", "hurt", "badly hurt", "barely standing")
    pair = {a: b, b: a, c: d, d: c}

    def drain(phase):
        for row in s.rows(f"SELECT * FROM deliberation WHERE actor = {a} OR actor = {b} OR actor = {c} OR actor = {d}"):
            for line in row["reason"].splitlines():
                key = (row["actor"], line, row["updated_ms"])
                if line.startswith("The fight with") and key not in seen:
                    seen.add(key)
                    reports.append({"phase": phase, "actor": row["actor"], "text": line, "at_ms": row["updated_ms"],
                                    "revealed": [r["what"] for r in s.rows(f"SELECT * FROM reveal WHERE observer = {row['actor']}")]})
            s.call("mind_skip", row["actor"], row["updated_ms"], thought)

    def fight(x, y, phase, want, seconds=40):
        s.graph(x, {"first": [{"do": {"skill": "attack", "target": {"id": y}}}, {"wait": 1}]})
        s.graph(y, {"first": [{"do": {"skill": "attack", "target": {"id": x}}}, {"wait": 1}]})
        end = time.monotonic() + seconds
        while time.monotonic() < end and not want():
            drain(phase)
            time.sleep(0.4)
        for z in (x, y):
            s.graph(z, {"wait": 120})
        time.sleep(1.5)
        drain(phase)

    def of(phase, actor):
        return [r for r in reports if r["phase"] == phase and r["actor"] == actor]

    def band_only(r):
        return any(r["text"].endswith(f"they look {w}.") for w in words) and not exact_re.search(r["text"]) and "%" not in r["text"]

    def alive(*ids):
        return all(s.rows(f"SELECT alive FROM character WHERE id = {i}")[0]["alive"] for i in ids)

    drain("before")
    fight(a, b, "band", lambda: of("band", a) and of("band", b))
    s.expect("fight reports reach both fighters", of("band", a) and of("band", b), reports, fatal=False)
    s.expect("without an appraisal, fight reports carry the band's words, no number",
             of("band", a) and all(band_only(r) for r in reports if r["phase"] == "band"), [r["text"] for r in reports], fatal=False)

    s.act(c, {"do": "appraise", "target": {"id": d}})
    look = s.wait(lambda: s.told(c, "over:", "appraise"), seconds=20)
    reveal = s.wait(lambda: s.rows(f"SELECT * FROM reveal WHERE observer = {c} AND target = {d}", "reveal"), seconds=10)[0]
    s.expect("appraise tells exact health and starts a 20 s reveal",
             re.search(r"over: \d+ of \d+ health\.$", look[-1]["text"]) is not None, look[-1]["text"])
    max_d = round(s.vitals(d)["max_hp"])
    fight(c, d, "appraised", lambda: of("appraised", c), seconds=16)
    inside = [r for r in of("appraised", c) if r["at_ms"] < reveal["until_ms"]]
    s.expect("while C's appraisal holds, C's fight report gives D's exact health",
             inside and all(exact_re.search(r["text"]) and int(exact_re.search(r["text"]).group(2)) == max_d for r in inside),
             {"reports": [r["text"] for r in of("appraised", c)], "until_ms": reveal["until_ms"]}, fatal=False)
    s.expect("D, who appraised no one, still gets only C's band", all(band_only(r) for r in of("appraised", d)),
             [r["text"] for r in of("appraised", d)], fatal=False)
    s.wait(lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"] > reveal["until_ms"] + 1500, seconds=30)
    s.wait(lambda: not s.rows(f"SELECT * FROM reveal WHERE observer = {c}"), seconds=10)
    s.expect("C and D alive for the fight after the reveal", alive(c, d))
    fight(c, d, "after", lambda: of("after", c), seconds=40)
    s.expect("after the reveal ends, C's reports are back to the band", of("after", c) and all(band_only(r) for r in of("after", c)),
             [r["text"] for r in of("after", c)], fatal=False)
    (s.out / f"{s.name}-reports.json").write_text(json.dumps(reports, indent=2) + "\n")
    print(json.dumps([[r["phase"], r["actor"], r["text"]] for r in reports], indent=2), flush=True)

    # A graph's health_of reads the same perception: a threshold between B's exact share and
    # its band's middle tells which one the condition saw. A person's non-urgent think is
    # dropped within its think_min_s (20 s) of the last deliberation unless one is pending:
    # wait it out once, then leave the request pending so the second ask joins it.
    time.sleep(21)
    s.expect("A and B alive for health_of", alive(a, b))
    v = s.vitals(b)
    pct = s.needs(b, "health-of-b")["hp"] / v["max_hp"] * 100
    band = 4 if pct >= 90 else 3 if pct >= 65 else 2 if pct >= 40 else 1 if pct >= 20 else 0
    middle = {4: 95, 3: 77, 2: 52, 1: 30, 0: 10}[band]
    if abs(middle - pct) < 4 or min(abs(pct - e) for e in (20, 40, 65, 90)) < 2:
        s.expect("health_of: B's exact share is clear of its band's edges and middle", False,
                 {"pct": pct, "middle": middle}, fatal=False, known=True)
        return
    thr = (pct + middle) / 2
    exact_says = "below" if pct < thr else "above"
    band_says = "below" if middle < thr else "above"

    def asked(label):
        s.graph(a, {"if": {"cond": {"health_of": {"target": {"id": b}, "below": thr}},
                           "then": {"think": f"verify health_of {label} below"},
                           "else": {"think": f"verify health_of {label} above"}}})
        row = s.wait(lambda: [r for r in s.rows(f"SELECT * FROM deliberation WHERE actor = {a}") if f"verify health_of {label}" in r["reason"]], seconds=30)[0]
        s.graph(a, {"wait": 120})
        return "below" if f"verify health_of {label} below" in row["reason"] else "above"
    plain = asked("plain")
    s.expect("health_of without an appraisal reads the band's middle", plain == band_says,
             {"pct": round(pct, 1), "band": band, "middle": middle, "below": round(thr, 1), "said": plain}, fatal=False)
    s.act(a, {"do": "appraise", "target": {"id": b}})
    s.wait(lambda: s.rows(f"SELECT * FROM reveal WHERE observer = {a} AND target = {b}"), seconds=20)
    shown = asked("appraised")
    s.expect("health_of during an appraisal reads exact health", shown == exact_says,
             {"pct": round(pct, 1), "below": round(thr, 1), "said": shown}, fatal=False)


def lifecycle(s):
    w = s.rows("SELECT * FROM world", "world")[0]
    s.expect("compressed lifecycle seed selected", w["run"] == "s1-acts" and w["life_pace"] < 0.1)
    people = s.rows("SELECT * FROM character WHERE kind = 'person'", "before")
    before_ids = {c["id"] for c in people}
    infant = next((c for c in people if c["alive"] and c["stage"] == 0), None)
    s.expect("seed has a living infant", infant is not None)
    adults = [c["id"] for c in people if c["alive"] and c["stage"] == 2]
    a, b = adults[:2]
    for actor in (a, b, infant["id"]):
        s.graph(actor, {"first": [{"do": "rest"}]})
    s.call("place_near", b, a)
    s.call("place_structure", a, "shelter")
    for actor in (a, b):
        s.call("grant_items", actor, "cooked_meat", 2)
        s.graph(actor, {"seq": [{"do": "eat", "item": "cooked_meat"}, {"wait": 120}]})
        s.wait(lambda actor=actor: s.needs(actor, f"fed-{actor}")["hunger"] < 60)
    s.act(a, {"do": "conceive", "target": {"id": b}})
    time.sleep(3)
    s.act(b, {"do": "conceive", "target": {"id": a}})
    expected = s.wait(lambda: s.rows(f"SELECT * FROM expecting WHERE a = {a}", "expecting"))
    timeout = max(10, (expected[0]["due_ms"] - time.time_ns() // 1_000_000) / 1000 + 10)
    child = s.wait(lambda: [c for c in s.rows(f"SELECT * FROM character WHERE parent_a = {a} AND parent_b = {b}")
                           if c["id"] not in before_ids], seconds=timeout, every=2)[0]
    s.rows(f"SELECT * FROM character WHERE id = {child['id']}", "born")
    s.expect("birth creates a new living infant with both parents", child["alive"] and child["stage"] == 0
             and child["birth_age_days"] == 0 and child["id"] not in {c["id"] for c in people})
    s.expect("birth consumes pregnancy and starts rearing", not s.rows(f"SELECT * FROM expecting WHERE a = {a}")
             and len(s.rows(f"SELECT * FROM rearing WHERE id = {a}", "rearing")) == 1)
    s.expect("birth writes the child's chronicle", bool(s.story("birth", child["id"], "birth-chronicle")))
    aged = s.wait(lambda: [c for c in s.rows(f"SELECT * FROM character WHERE id = {infant['id']}") if c["stage"] == 1], seconds=450, every=2)
    s.expect("housekeeping advances infant to child", bool(aged) and bool(s.story("life", infant["id"], "grew")))
    s.rows(f"SELECT * FROM character WHERE id = {infant['id']}", "aged")


def grazing(s, deer=None):
    if deer is None:
        animals = s.rows("SELECT * FROM character WHERE kind = 'deer'", "deer-before")
        deer = next(c["id"] for c in animals if c["alive"])
        for c in s.rows("SELECT * FROM character"):
            if c["alive"]:
                s.graph(c["id"], {"wait": 120})
    rejected = s.call("set_behavior", deer, json.dumps({"do": "craft", "item": "spear"}), check=False)
    s.expect("deer body refuses human crafting", rejected.returncode != 0 and "cannot craft" in rejected.stderr)
    before = s.needs(deer, "graze-before")
    s.graph(deer, {"first": [{"do": "graze"}]})
    s.wait(lambda: any(r["skill"] == "graze" for r in s.rows(f"SELECT skill FROM activity WHERE id = {deer}")))
    s.rows(f"SELECT * FROM activity WHERE id = {deer}", "grazing")
    # Grazing is shown (`graze_shows` in skills.rhai): a `doing` row anyone in view sees.
    shown = s.wait(lambda: s.rows(f"SELECT * FROM doing WHERE id = {deer}", "graze-doing"), seconds=10)
    s.expect("grazing has a visible doing row", bool(shown), shown)
    s.wait(lambda: s.needs(deer, "graze-after")["hunger"] < before["hunger"] - 10, seconds=15)
    s.expect("grazing actually reduces hunger", True)


def wildlife(s):
    animals = s.rows("SELECT * FROM character WHERE kind = 'deer'", "deer-before")
    wolves = s.rows("SELECT * FROM character WHERE kind = 'wolf'", "wolves-before")
    for c in s.rows("SELECT * FROM character"):
        if c["alive"]:
            s.graph(c["id"], {"wait": 120})
    s.expect("world contains both wildlife kinds", any(c["alive"] for c in animals) and any(c["alive"] for c in wolves))
    deer = next(c["id"] for c in animals if c["alive"])
    grazing(s, deer)
    for c in animals:
        if c["alive"]:
            s.call("kill", c["id"], "verify-core migration floor")
    s.expect("deer floor starts below its threshold", not s.rows("SELECT id FROM character WHERE kind = 'deer' AND alive = true", "empty"))
    print("Waiting for the actual deer migration cooldown and minute housekeeping boundary.", flush=True)
    arrival(s)


def arrival(s):
    empty = s.out / "wildlife-empty.json"
    s.expect("deer extinction evidence is retained", empty.exists() and json.loads(empty.read_text()) == [])
    founders = "SELECT * FROM character WHERE kind = 'deer' AND alive = true AND parent_a = 0 AND parent_b = 0"
    newcomers = s.wait(lambda: s.rows(founders), seconds=1270, every=10)
    s.rows(founders, "newcomers")
    s.expect("migration creates five adult founders", len(newcomers) == 5 and all(c["stage"] == 2 and c["parent_a"] == 0 and c["parent_b"] == 0 for c in newcomers), newcomers)
    w = s.rows("SELECT * FROM world")[0]
    for c in newcomers:
        body = s.rows(f"SELECT * FROM body WHERE id = {c['id']}", f"arrival-body-{c['id']}")[0]
        x, y = c["home_x"], c["home_y"]
        chunk = s.rows(f"SELECT tiles FROM terrain_chunk WHERE id = {(int(y)//16 << 16) | int(x)//16}")[0]["tiles"]
        if isinstance(chunk, str):
            chunk = bytes.fromhex(chunk.removeprefix("0x"))
        ground = chunk[(int(y) % 16) * 16 + int(x) % 16]
        s.expect(f"newcomer {c['id']} lands near an edge on grass", min(x, y, w["width"]-x, w["height"]-y) <= 15.5 and ground == 0)
        s.graph(c["id"], {"wait": 120})
    story = s.rows("SELECT * FROM chronicle WHERE kind = 'arrival'", "chronicle")
    s.expect("migration writes the deer arrival story", any("deer" in c["text"] for c in story), story)
    ids = {c["id"] for c in newcomers}
    time.sleep(65)
    after = s.rows(founders, "cooldown")
    # The cooldown is about no second group coming in; a newcomer may meet a wolf meanwhile
    # (the scene's waits are over by the time the migration comes), so its death is recorded.
    fates = s.rows("SELECT id, alive, cause FROM character WHERE " + " OR ".join(f"id = {i}" for i in sorted(ids)), "cooldown-newcomers")
    s.expect("cooldown prevents another group below the floor", {c["id"] for c in after} <= ids, {"other_founders": sorted({c["id"] for c in after} - ids), "newcomers_dead": [c for c in fates if not c["alive"]]})


def infant(s):
    """One infant, two parents, a caring witness and two fallback adults; no minds."""
    if s.resume_infant:
        cast = json.loads((s.out / "infant-cast.json").read_text())
        infant_cries(s, **cast)
        return
    w = s.rows("SELECT * FROM world", "world")[0]
    s.expect("long-lived infant fixture selected", w["run"] == "verify-infant" and w["life_pace"] == 1)
    people = s.rows("SELECT * FROM character WHERE id <= 5", "cast-before")
    baby = next(c for c in people if c["alive"] and c["stage"] == 0)
    a, b = baby["parent_a"], baby["parent_b"]
    carers = [c["id"] for c in people if c["stage"] >= 2 and c["id"] not in (a, b)]
    s.expect("two adult parents and two fallback carers", len(carers) == 2 and all(
        any(c["id"] == p and c["stage"] >= 2 for c in people) for p in (a, b)))
    witness, warm_anchor = s.people(2)
    for c in s.rows("SELECT * FROM character"):
        s.graph(c["id"], {"first": [{"do": "rest"}]})
    # The caring witness would have been eligible alongside parents before this change.
    s.call("mind_update", witness, {"persona": None, "relations": [{"other": baby["id"],
        "trust": 50, "affinity": 50, "label": "care", "note": "verification fixture"}],
        "beliefs": None, "judgments": [], "places": [], "thought": None, "replace": True, "cues": None})
    for actor in (b, witness):
        s.call("place_near", actor, a)
    s.call("place_near", baby["id"], a)
    # The warm anchor stands well beyond the cry's hearing (12 m), placed there: where
    # spawn_crowd puts it is anywhere from 25 m (seen 26.98 and 28.68 against the 30 m check).
    pa = s.rows(f"SELECT x, y FROM body WHERE id = {a}")[0]
    for dx, dy in ((40, 0), (-40, 0), (0, 40), (0, -40), (32, 32), (-32, -32), (32, -32), (-32, 32)):
        if s.call("place_at", warm_anchor, pa["x"] + dx, pa["y"] + dy, check=False).returncode == 0:
            break
    s.call("place_structure", warm_anchor, "shelter")
    s.rows("SELECT * FROM relation", "relations")
    positions = {r["id"]: r for r in s.rows("SELECT * FROM body", "positions-before")}
    remote = math.hypot(positions[a]["x"] - positions[warm_anchor]["x"], positions[a]["y"] - positions[warm_anchor]["y"])
    s.expect("warm anchor lies outside crying hearing", remote > 30, remote)

    thought = {"kind": "verify", "summary": "scripted acknowledgement, no model",
        "detail": "", "latency_ms": 0, "tokens": 0, "model": "none", "reference": "verify-core-infant"}
    def clear(d):
        s.call("mind_skip", d["actor"], d["updated_ms"], thought)
    def requests(label=None):
        return s.rows("SELECT * FROM deliberation", label)
    def scene_for(parent, label):
        s.graph(parent, {"think": "verify-core infant looks " + label})
        d = s.wait(lambda: [d for d in requests() if d["actor"] == parent and label in d["reason"]], seconds=60)[0]
        scene = json.loads(d["scene"])
        (s.out / f"infant-{label}-scene.json").write_text(json.dumps(scene, indent=2) + "\n")
        visible = next(c for c in scene["creatures"] if c["id"] == baby["id"])
        clear(d)
        s.graph(parent, {"first": [{"do": "rest"}]})
        return visible.get("looks", "")
    def night_and_no_healing():
        now = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        hour = ((now - w["epoch_ms"] + w["day_ms"] * 7 // 24) % w["day_ms"]) / w["day_ms"] * 24
        v = s.vitals(baby["id"])
        hunger = v["hunger"] + v["hunger_rate"] * max(0, now - v["at_ms"]) / 60000
        return (20 <= hour < 22 or hour < 2) and 70 <= hunger < 95
    print("Waiting for real night with infant hunger >=70 (no healing), so health shows only the cold.", flush=True)
    # Hunger rises at the rules' pace (`person_pace`): a slower pace means a longer wait.
    s.wait(night_and_no_healing, seconds=2100 / person_pace(), every=5)
    s.expect("infant is still alive and infant", s.rows(f"SELECT stage, alive FROM character WHERE id = {baby['id']}")[0] == {"stage": 0, "alive": True})
    s.call("place_near", baby["id"], warm_anchor)
    s.call("place_near", a, baby["id"])
    s.wait(lambda: s.vitals(baby["id"])["rate_key"] & 128)
    warm = s.vitals(baby["id"], "sheltered-vitals")
    warm_looks = scene_for(a, "sheltered")
    s.call("place_near", baby["id"], b)
    s.call("place_near", a, baby["id"])
    s.wait(lambda: not s.vitals(baby["id"])["rate_key"] & (64 | 128))
    cold = s.vitals(baby["id"], "exposed-vitals")
    cold_looks = scene_for(b, "exposed")
    # A summer night's cold tires and does not hurt (docs/SEEDED_LIVES.md); only winter nights
    # and nights in the rain do.
    s.expect("a summer night's cold does not hurt the exposed infant", abs(warm["hp_rate"] - cold["hp_rate"]) < 0.05 and cold["hp_rate"] >= 0,
             {"sheltered": warm["hp_rate"], "exposed": cold["hp_rate"]})
    if not s.baseline:
        s.expect("parent sees warm shelter and cold exposure",
                 "warm" in warm_looks and "cold" in cold_looks,
                 {"sheltered_looks": warm_looks, "exposed_looks": cold_looks})
    n0 = s.needs(baby["id"], "cold-before")
    time.sleep(8)
    n1 = s.needs(baby["id"], "cold-after")
    s.expect("the exposed infant keeps its health on a summer night", n1["hp"] >= n0["hp"] - 0.05)

    cast = {"baby": baby, "a": a, "b": b, "carers": carers, "witness": witness, "warm_anchor": warm_anchor}
    (s.out / "infant-cast.json").write_text(json.dumps(cast, indent=2) + "\n")
    infant_cries(s, **cast)


def infant_cries(s, baby, a, b, carers, witness, warm_anchor):
    thought = {"kind": "verify", "summary": "scripted acknowledgement, no model",
        "detail": "", "latency_ms": 0, "tokens": 0, "model": "none", "reference": "verify-core-infant"}
    def clear(d):
        s.call("mind_skip", d["actor"], d["updated_ms"], thought)
    def requests(label=None):
        return s.rows("SELECT * FROM deliberation", label)
    # Adults must not introduce starvation/injury alarms into the infant's requests.
    for actor in (a, b, witness, *carers):
        s.call("grant_items", actor, "cooked_meat", 3)
        for _ in range(3):
            before = s.inventory(actor).get("cooked_meat", 0)
            s.act(actor, {"do": "eat", "item": "cooked_meat"})
            s.wait(lambda actor=actor, before=before: s.inventory(actor).get("cooked_meat", 0) < before)
        s.needs(actor, f"fed-adult-{actor}")

    # Park every fallback carer by the remote warm anchor during the parents phase.
    for actor in carers:
        s.call("place_near", actor, warm_anchor)
    s.call("place_near", a, baby["id"])
    s.call("place_near", b, baby["id"])
    s.call("place_near", witness, baby["id"])
    for actor in (a, b, witness):
        s.graph(actor, {"first": [{"do": "rest"}]})
    # Keep hunger as the only cause across dawn, without patching food or energy.
    s.call("grant_items", baby["id"], "cloak", 1)
    # Feed only enough to keep hunger as the sole physical cause throughout the window.
    s.graph(baby["id"], {"first": [{"do": "rest"}]})
    hunger = s.needs(baby["id"], "before-cry-food")["hunger"]
    count = max(0, math.ceil((hunger - 54) / 12))
    s.call("grant_items", baby["id"], "berries", count)
    for _ in range(count):
        before = s.inventory(baby["id"]).get("berries", 0)
        s.act(baby["id"], {"do": "eat", "item": "berries"})
        s.wait(lambda before=before: s.inventory(baby["id"]).get("berries", 0) < before)
    time.sleep(3)
    s.wait(lambda: 55 < s.needs(baby["id"], "hunger-ready")["hunger"] < 80, seconds=300 / person_pace(), every=2)
    for d in requests():
        clear(d)
    time.sleep(21)
    hunger = s.needs(baby["id"], "measurement-start")["hunger"]
    s.expect("infant has room for a stable hunger-only measurement", 55 < hunger < 80, hunger)
    start = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.graph(baby["id"], {"seq": [{"do": "signal", "item": "cry"}, {"wait": 6}]})
    events, initial = [], {}
    seen = set()
    cause = None
    unrelated = None
    unrelated_reason = "verify-core unrelated reminder request"
    inject_at = time.monotonic() + 60
    end = time.monotonic() + 250
    while time.monotonic() < end:
        if not s.baseline and unrelated is None and a in initial and time.monotonic() >= inject_at:
            s.graph(a, {"think": unrelated_reason})
            unrelated = s.wait(lambda: [d for d in requests() if d["actor"] == a
                and unrelated_reason in d["reason"]], seconds=30)[0]
            s.expect("answered parent has an unrelated pending request before reminder",
                     "crying" not in unrelated["reason"], unrelated)
            (s.out / "infant-unrelated-pending.json").write_text(json.dumps(unrelated, indent=2) + "\n")
            s.graph(a, {"first": [{"do": "rest"}]})
        rows = {d["actor"]: d for d in requests()}
        if s.baseline:
            heard = s.rows(f"SELECT * FROM experience WHERE subject = {baby['id']} AND kind = 'signal'")
            stamps = [(e["observer"], e["at_ms"]) for e in heard if e["at_ms"] >= start and "crying" in e["text"]]
        else:
            state = s.rows(f"SELECT * FROM infant_cry WHERE infant = {baby['id']}")
            stamps = [tuple(p) for p in state[0]["prompted"]] if state else []
            if state:
                cause = state[0]["needs"] if cause is None else cause
                if state[0]["needs"] != cause or cause != [[0, []]]:
                    s.expect("cry cause remains hunger alone", False, state[0]["needs"])
        for actor, stamp in stamps:
            key = (actor, stamp)
            d = rows.get(actor)
            if key in seen or stamp < start or not d or baby["name"] not in d["reason"] or "crying" not in d["reason"]:
                continue
            if s.baseline and not d["requested_ms"] <= stamp <= d["updated_ms"]:
                continue
            event = {"at_ms": stamp, "actor": actor, "kind": "created" if d["requested_ms"] == stamp else "merged", "request": d}
            events.append(event)
            seen.add(key)
            initial.setdefault(actor, d)
            with (s.out / "infant-prompt-events.jsonl").open("a") as f:
                f.write(json.dumps(event) + "\n")
            s.rows("SELECT * FROM deliberation", f"requests-{len(events)}")
            if actor == a:
                clear(d)
        with (s.out / "infant-request-observations.jsonl").open("a") as f:
            f.write(json.dumps({"at_ms": time.time_ns() // 1_000_000, "requests": list(rows.values())}) + "\n")
        time.sleep(1)
    finish = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    metrics = {"baseline": s.baseline, "infants": 1, "run_count": 1, "start_ms": start,
        "finish_ms": finish, "minutes": (finish-start)/60000, "created": sum(e["kind"] == "created" for e in events),
        "merged": sum(e["kind"] == "merged" for e in events), "events": len(events),
        "prompts_per_infant_minute": len(events) * 60000 / (finish-start),
        "recipient_counts": {str(actor): sum(e["actor"] == actor for e in events) for actor in sorted(initial)}}
    (s.out / "infant-prompt-rate.json").write_text(json.dumps(metrics, indent=2) + "\n")
    s.needs(baby["id"], "measurement-end")
    requests("parents-final-requests")
    s.rows("SELECT * FROM experience", "parents-experiences")
    if not s.baseline:
        cry = s.rows(f"SELECT * FROM infant_cry WHERE infant = {baby['id']}", "cry-state")
        s.expect("only parents receive crying deliberations", set(initial) == {a, b}, metrics)
        s.expect("same-cause pending cry is never re-triggered", sum(e["actor"] == b for e in events) == 1, metrics)
        a_events = [e for e in events if e["actor"] == a]
        gaps = [(r["at_ms"]-l["at_ms"])/1000 for l,r in zip(a_events,a_events[1:])]
        s.expect("answered parent receives 120-second reminders", len(gaps) >= 1 and all(120 <= gap <= 128 for gap in gaps), gaps)
        s.expect("due reminder merges into the unrelated pending request", unrelated is not None and any(
            e["kind"] == "merged" and e["request"]["requested_ms"] == unrelated["requested_ms"]
            and unrelated_reason in e["request"]["reason"] for e in a_events), a_events)
        s.expect("cry cause stays unchanged for over 120 seconds", bool(cry) and cry[0]["needs"] == [[0, []]] and finish - start > 120_000, cry)
        s.expect("caring witness receives experience without deliberation", bool(s.told(witness, "crying", "signal")) and witness not in initial)

    # Parents and witness leave hearing; two eligible carers remain at different distances.
    for actor in (a, b, witness):
        s.call("place_near", actor, warm_anchor)
    for d in requests():
        clear(d)
    s.call("place_near", carers[0], baby["id"])
    s.call("place_near", carers[1], carers[0])
    positions = {r["id"]: r for r in s.rows("SELECT * FROM body", "fallback-positions")}
    def distance(actor):
        return math.hypot(positions[actor]["x"] - positions[baby["id"]]["x"], positions[actor]["y"] - positions[baby["id"]]["y"])
    s.expect("parents leave hearing and carers have unequal nearby distances", all(distance(p) > 12 for p in (a, b, witness))
             and distance(carers[0]) < distance(carers[1]) <= 12, {str(p): distance(p) for p in (a, b, witness, *carers)})
    # The cry names the baby only to one who knows its name (fix-kill-name: every told line
    # names others as the teller perceives them); a fallback carer may know it only as "a baby".
    cried = lambda r: "crying" in r and (baby["name"] in r or "a baby" in r.lower())
    fallback = s.wait(lambda: [d for d in requests() if cried(d["reason"])], seconds=55)
    time.sleep(3)
    fallback = [d for d in requests("fallback-requests") if cried(d["reason"])]
    if not s.baseline:
        s.expect("exactly the nearest caring adult receives fallback", {d["actor"] for d in fallback} == {carers[0]}, fallback)
    s.rows("SELECT * FROM experience", "fallback-experiences")


def skirmish(s):
    """Graph-driven fighters use the starter skills through the same rules as players
    (docs/COMBAT.md): two sides of 10, strike in reach, bow shots at range, block or dodge when
    threatened, heal when hurt. Asserts accepted uses from graphs, missiles that struck, the
    timing gate (cooldowns), fighter bands, and deaths through the ordinary death rule."""
    before = {c["id"] for c in s.rows("SELECT id FROM character")}
    t0 = int(time.time() * 1000)
    s.call("spawn_skirmish", 20, 16.0)
    made = [c["id"] for c in s.rows("SELECT id, name FROM character") if c["id"] not in before]
    s.expect("skirmish fighters created", len(made) == 20, made)
    def uses():
        return s.rows("SELECT * FROM skill_use")
    s.wait(lambda: len([u for u in uses() if u["actor"] in made and u["accepted_ms"] > 0]) >= 30, seconds=60, every=2)
    time.sleep(20)
    u = [x for x in s.rows("SELECT * FROM skill_use", "uses") if x["actor"] in made]
    by = {}
    for x in u:
        by.setdefault(x["skill"], []).append(x)
    s.expect("graphs use the starter skills", {"strike", "bowshot"} <= set(by) and len(set(by) & {"block", "dodge", "heal"}) >= 1,
             {k: len(v) for k, v in by.items()})
    s.expect("graph uses are recorded from acceptance, source graph", all(x["source"] == "graph" and x["accepted_ms"] >= t0 for x in u), len(u))
    struck = [x for x in by.get("bowshot", []) if x["outcome"].startswith("struck")]
    s.expect("arrows fly and strike bodies on their path", len(struck) >= 1, [x["outcome"] for x in by.get("bowshot", [])][:6])
    # Cooldowns hold for graphs too: no two accepted uses of a skill by one actor closer than its cooldown.
    cards = {c["skill"]: c["cooldown_ms"] for c in s.rows("SELECT * FROM skill_card", "cards")}
    tight = []
    for actor in made:
        for skill, cd in cards.items():
            ts = sorted(x["accepted_ms"] for x in u if x["actor"] == actor and x["skill"] == skill and x["accepted_ms"])
            tight += [(actor, skill, b - a) for a, b in zip(ts, ts[1:]) if b - a < cd]
    s.expect("cooldowns hold for graph-driven fighters", not tight, tight[:5])
    f = s.rows("SELECT * FROM fighter", "fighters")
    s.expect("fighters show a health band", any(x["id"] in made and x["band"] < 4 for x in f), [(x["id"], x["band"]) for x in f if x["id"] in made][:8])
    s.wait(lambda: any(not c["alive"] for c in s.rows("SELECT id, alive FROM character") if c["id"] in made), seconds=120, every=3)
    dead = [c for c in s.rows("SELECT id, alive, cause FROM character", "after") if c["id"] in made and not c["alive"]]
    s.expect("skirmish deaths through the death rule", dead and all(c["cause"].startswith("killed by") for c in dead), [c["cause"] for c in dead][:5])
    gone = {c["id"] for c in dead}
    s.expect("the dead leave no fighter or readiness rows", not [x for x in s.rows("SELECT id FROM fighter") + s.rows("SELECT id FROM readiness") if x["id"] in gone])


SIDES_FIGHTERS = 60
SIDES_WINDOW_MS = 60_000
SIDES_FIRST_FALL_MS = 30_000
RECORD_COMMUNITY = 1 << 40  # living_rules::records::COMMUNITY: a record party that is a community


def sides_battle(s):
    """The battle fixture `spawn_battle_sides` (docs/BATTLE_LAWS.md) on Cullet's arrival plaza
    (`--seed cullet`): 60 spear fighters in 2 sides, each side a community with an `enemy`
    stance record toward the other, targeting the nearest person of an enemy side. Over 60 s of
    authority time: the stance records outlive record housekeeping (they were written due at 0
    and dropped in the first second, sides-battle-fix), fighters fall within 30 s, no skill use
    of a fighter targets a resident or its own side (every use seen: `skill_use` polled each
    second, which keeps the last 24 per actor), no resident dies, and each side mixes block and
    dodge evenly (within one; by id parity a whole side blocked, sides-mixed-defence)."""
    s.http_call("set_paused", [True])
    try:
        before = {c["id"] for c in s.rows("SELECT id FROM character")}
        s.call("spawn_battle_sides", SIDES_FIGHTERS, 2)
        chars = s.rows("SELECT id, name, kind, alive, born_ms, died_ms, cause FROM character", "spawned")
        made = {c["id"] for c in chars if c["id"] not in before}
        s.expect("sides fighters created", len(made) == SIDES_FIGHTERS, len(made))
        residents = {c["id"] for c in chars if c["id"] not in made and c["alive"] and c["kind"] == "person"}
        sides = {c["id"]: c["name"] for c in s.rows("SELECT id, name FROM community") if c["name"] in ("Side A", "Side B")}
        s.expect("two side communities", len(sides) == 2, sides)
        side = {m["member"]: m["community"] for m in s.rows("SELECT member, community FROM membership") if m["community"] in sides}
        s.expect("every fighter is a member of one side", all(f in side for f in made), sorted(made - set(side))[:8])
        # Each side mixes block and dodge (sides-mixed-defence): by id parity with the side by
        # creation order, one whole side blocked and the other dodged. Read right after the spawn,
        # before any mind could replace a graph.
        defence = {}
        for b in s.rows("SELECT id, graph FROM brain"):
            if b["id"] in made:
                g = str(b["graph"])
                defence[b["id"]] = "dodge" if re.search(r'"skill"\s*:\s*"dodge"', g) else "block" if re.search(r'"skill"\s*:\s*"block"', g) else "?"
        (s.out / f"{s.name}-defence.json").write_text(json.dumps({str(f): [side.get(f), defence.get(f)] for f in sorted(made)}, indent=1) + "\n")
        per_side = {sides[c]: {d: sum(1 for f in made if side.get(f) == c and defence.get(f) == d) for d in ("block", "dodge", "?")} for c in sides}
        print("sides_battle defence by side: " + json.dumps(per_side), flush=True)
        s.expect("each side mixes block and dodge within one (not one defence per side)",
                 all(v["?"] == 0 and v["block"] > 0 and v["dodge"] > 0 and abs(v["block"] - v["dodge"]) <= 1 for v in per_side.values()),
                 per_side, fatal=False)

    finally:
        s.http_call("set_paused", [False])
    born = min(c["born_ms"] for c in chars if c["id"] in made)
    start = s.wait(lambda: next((r["last_ms"] for r in s.http_rows("SELECT last_ms FROM clock")
                                 if r["last_ms"] > born), None), 30, every=0.05)

    def stances():
        parties = s.http_rows("SELECT record, party, role FROM record_party")
        ours = {p["record"] for p in parties if p["role"] == "holder" and p["party"] - RECORD_COMMUNITY in sides and p["party"] >= RECORD_COMMUNITY}
        return [r for r in s.http_rows("SELECT id, kind, open, due_ms, terms FROM record") if r["id"] in ours]

    uses = {}
    gaps = []
    dead = {}
    stance_at_3s = None
    now = start
    while now < start + SIDES_WINDOW_MS:
        time.sleep(1)
        now = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]
        by_actor = {}
        for u in s.http_rows("SELECT * FROM skill_use"):
            if u["actor"] in made:
                by_actor.setdefault(u["actor"], []).append(u)
        for actor, rows in by_actor.items():
            # The table keeps 24 uses an actor: a full set none of which was seen, after some were, may hide uses.
            if len(rows) >= 24 and any(u["actor"] == actor for u in uses.values()) and not any(u["id"] in uses for u in rows):
                gaps.append((actor, now))
            for u in rows:
                uses[u["id"]] = u
        for c in s.http_rows("SELECT id, alive, died_ms, cause FROM character"):
            if not c["alive"] and (c["id"] in made or c["id"] in residents) and c["id"] not in dead:
                dead[c["id"]] = c
        if stance_at_3s is None and now >= start + 3000:
            stance_at_3s = stances()
    (s.out / f"{s.name}-uses.json").write_text(json.dumps(sorted(uses.values(), key=lambda u: u["id"]), indent=1) + "\n")
    (s.out / f"{s.name}-dead.json").write_text(json.dumps(list(dead.values()), indent=1) + "\n")

    fallen = [c for c in dead.values() if c["id"] in made]
    by30 = [c for c in fallen if c["died_ms"] - start <= SIDES_FIRST_FALL_MS]
    res_dead = [c for c in dead.values() if c["id"] in residents]
    aimed = [u for u in uses.values() if u["target"]]
    at_residents = [u for u in aimed if u["target"] in residents]
    at_own = [u for u in aimed if u["target"] in made and side.get(u["target"]) == side.get(u["actor"])]
    at_other = [u for u in aimed if u["target"] not in made and u["target"] not in residents]
    accepted = [u for u in uses.values() if u["accepted_ms"]]
    summary = {"fighters": len(made), "sides": len(sides), "residents": len(residents), "uses": len(uses),
               "accepted": len(accepted), "aimed": len(aimed), "fallen_by_30s": len(by30), "fallen_by_60s": len(fallen),
               "residents_dead": len(res_dead), "window_s": round((now - start) / 1000, 1)}
    (s.out / f"{s.name}-summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print("sides_battle: " + json.dumps(summary), flush=True)
    s.expect("the enemy stance records outlive record housekeeping (open, never due, 3 s after the spawn)",
             stance_at_3s is not None and len(stance_at_3s) == 2 and all(r["open"] and r["due_ms"] == 2**64 - 1 for r in stance_at_3s),
             stance_at_3s, fatal=False)
    s.expect("every use was seen (no full window of unseen uses)", not gaps, gaps[:5], fatal=False)
    s.expect("fighters fall within 30 s", len(by30) > 0, summary, fatal=False)
    s.expect("fighters use their skills on someone", len(aimed) > 0, summary, fatal=False)
    s.expect("no use targets a resident", not at_residents, at_residents[:5], fatal=False)
    s.expect("no use targets the fighter's own side", not at_own, at_own[:5], fatal=False)
    s.expect("no use targets anyone outside the battle", not at_other, at_other[:5], fatal=False)
    s.expect("no resident dies over 60 s", not res_dead, res_dead[:5], fatal=False)


def relation_fight(s):
    """Whom one fights (relation-fight, docs/WORLD_RULES.md "Whom one fights"): a graph's `nearest
    relation: enemy` takes, in order, what the character said (`mind_fight`: enemy or spare),
    then a personal relation that decides (trust -25 or less or a hostile label; 25 or more or a
    friendly one), then its community's stance. A minded walker A founds `Side A`, and
    `spawn_battle_sides` makes Side B's fighters its people's enemies (held still). A's graph
    attacks the nearest enemy; each stage reads whom its attacks aim at (`skill_use`):
    1. a neutral relation row ("stranger", trust 0, as E5's minds wrote) does not mask the war;
    2. a truce (trust 40, "truce-keeper") on the nearer one holds: A goes past it to the farther;
    3. `spare` said over a hostile row (trust -60, "enemy") holds the same way;
    4. a person of no side is no enemy until A says `enemy`, then A attacks them.
    Also: `mind_fight` refuses a word other than enemy, spare or "", and takes "" back. All under
    the `relation_fight_on` law (on by default since relation-fight-on, 2026-11-26), set on here
    explicitly; first, set off, the neutral row still hides the war (the rule before 2026-11-23).
    The law is set back to its shipped value (on) at the end, even on failure."""
    a, r = s.people(2)
    if s.rows(f"SELECT * FROM membership WHERE member = {a}"):
        s.act(a, {"do": "leave"})
        s.wait(lambda: not s.rows(f"SELECT * FROM membership WHERE member = {a}"), 20)
    s.act(a, {"do": "found", "text": "Side A"})
    s.expect("A founds Side A", s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {a}"), 30), a)
    s.expect("the resident R is of no community", not s.rows(f"SELECT * FROM membership WHERE member = {r}"), r)
    home = s.rows(f"SELECT x, y FROM body WHERE id = {a}")[0]
    ax, ay = home["x"], home["y"]
    idle = {"wait": 120}
    attack = {"first": [{"do": {"skill": "attack", "target": {"nearest": {"kind": "person", "relation": "enemy"}}}}, {"wait": 1}]}

    def fighters(n):
        before = {c["id"] for c in s.http_rows("SELECT id FROM character")}
        s.call("spawn_battle_sides", n, 2)
        names = {c["id"]: c["name"] for c in s.http_rows("SELECT id, name FROM character") if c["id"] not in before}
        for f in names:
            s.graph(f, idle)
        return [f for f, n_ in sorted(names.items()) if n_.startswith("B")]

    def feel(other, trust, label, note):
        update = {"persona": {"none": []}, "relations": [{"other": other, "trust": float(trust), "affinity": 0.0, "label": label, "note": note}],
                  "beliefs": {"none": []}, "judgments": [], "places": [], "thought": {"none": []}, "replace": False, "cues": {"none": []}}
        s.call("mind_update", a, update)

    def aimed(seconds, before):
        """Whom A's attacks aimed at over `seconds` (every use seen, polled twice a second), not
        counting the uses in `before` (the table keeps an actor's last 24)."""
        seen = {}
        end = time.time() + seconds
        while time.time() < end:
            for u in s.http_rows(f"SELECT * FROM skill_use WHERE actor = {a}"):
                if u["skill"] == "attack" and u["target"] and u["id"] not in before:
                    seen[u["id"]] = u["target"]
            time.sleep(0.5)
        return sorted(set(seen.values()))

    def stage(name, near, far=None):
        s.call("place_at", near, ax + 1.5, ay)
        if far:
            s.call("place_at", far, ax - 3.5, ay)
        # The graph first, then the teleport: a new graph waits for the activity under way (A's
        # 120 s wait) to end, and a placement ends it.
        before = {u["id"] for u in s.http_rows(f"SELECT * FROM skill_use WHERE actor = {a}")}
        s.graph(a, attack)
        s.call("place_at", a, ax, ay)
        got = aimed(10, before)
        s.graph(a, idle)
        s.call("place_at", a, ax, ay)
        print(f"relation_fight {name}: A aimed at {got} (near {near}, far {far})", flush=True)
        return got

    # 0. Law off (the rule before 2026-11-23), set explicitly: a neutral row hides the war.
    set_law(s, "relation_fight_on", False)
    b0, = fighters(2)
    feel(b0, 0, "stranger", "a man standing a tile west of me, no word yet")
    got = stage("law off, neutral row", b0)
    s.expect("law off: a neutral relation row still hides the community's war (A does not attack B0)", got == [], got, fatal=False)
    s.call("kill", b0, "verify-core relation_fight")
    set_law(s, "relation_fight_on", True)
    try:
        relation_fight_on(s, a, r, fighters, feel, stage)
    finally:
        # Back to the shipped value (on since relation-fight-on).
        set_law(s, "relation_fight_on", True, check=False)
    s.call("set_behavior", r, json.dumps(idle))


def relation_fight_on(s, a, r, fighters, feel, stage):
    """`relation_fight`'s stages under the law (see there)."""
    # 1. A neutral row does not mask the war.
    b1, = fighters(2)
    feel(b1, 0, "stranger", "a man standing a tile west of me, no word yet")
    got = stage("neutral row", b1)
    s.expect("a neutral relation row (stranger, trust 0) leaves the community's war: A attacks B1", got == [b1], got, fatal=False)
    s.call("kill", b1, "verify-core relation_fight")
    # 2. A truce on the nearer one holds.
    b2, b3 = fighters(4)
    feel(b2, 40, "truce-keeper", "called truce and gave me their name")
    got = stage("truce", b2, b3)
    s.expect("a truce (trust 40, truce-keeper) holds: A goes past the nearer B2 to B3", got == [b3], got, fatal=False)
    s.call("kill", b2, "verify-core relation_fight")
    s.call("kill", b3, "verify-core relation_fight")
    # 3. `spare` said over a hostile row holds.
    b4, b5 = fighters(4)
    feel(b4, -60, "enemy", "struck me twice")
    refused = s.call("mind_fight", a, [{"other": b4, "fight": "never"}], check=False)
    s.expect("mind_fight refuses a word other than enemy, spare or empty", refused.returncode != 0 and "enemy, spare or empty" in refused.stderr + refused.stdout,
             (refused.stderr + refused.stdout)[-200:], fatal=False)
    s.call("mind_fight", a, [{"other": b4, "fight": "spare"}])
    said = [f for f in s.rows("SELECT * FROM relation_fight") if f["actor"] == a and f["other"] == b4]
    s.expect("spare is written as the mind's", said and said[0]["fight"] == "spare" and said[0]["by"] == "mind", said, fatal=False)
    got = stage("spare over a hostile row", b4, b5)
    s.expect("spare said over a hostile row (trust -60, enemy) holds: A goes past the nearer B4 to B5", got == [b5], got, fatal=False)
    s.call("kill", b4, "verify-core relation_fight")
    s.call("kill", b5, "verify-core relation_fight")
    # 4. A person of no side: no enemy until A says so.
    got = stage("no side, nothing said", r)
    s.expect("a person of no community, nothing said: not attacked", got == [], got, fatal=False)
    s.call("mind_fight", a, [{"other": r, "fight": "enemy"}])
    got = stage("no side, enemy said", r)
    s.expect("an explicit enemy is attacked without any community stance", got == [r], got, fatal=False)
    s.call("mind_fight", a, [{"other": r, "fight": ""}])
    left = [f for f in s.rows("SELECT * FROM relation_fight") if f["actor"] == a and f["other"] == r]
    s.expect("\"\" takes back what was said (no row left)", not left, left, fatal=False)


LAYOUT_SEEDS = (1001, 1002)


def sides_layout(s):
    """The fixed-layout battle fixture `spawn_battle_sides_layout(n, sides, layout_seed, deal)`
    (docs/BATTLE_LAWS.md, docs/SIDE_ASYMMETRY.md) on Cullet's plaza, with the world paused so
    nobody moves: 60 fighters in 2 sides, spawned five times. Seed 1001 with deal 0, then deal 1,
    then deal 0 again, seed 1002 with deal 0, and an odd `n` (refused). Deal 1 is deal 0's mirror:
    fighter j of Side A stands where fighter j of Side B stood, and the other way round, with the
    same defence on each place; the same seed and deal gives the same places; another seed gives
    other places. Each spawn makes its own fighters, side members with spears and the combat
    graph, and adds an open `enemy` stance record each way. Runs after `sides_battle` on its world
    (that scene counts every person it did not spawn as a resident)."""
    s.call("set_paused", True)
    s_name = {}

    def spawn(label, seed, deal):
        before = {c["id"] for c in s.http_rows("SELECT id FROM character")}
        s.call("spawn_battle_sides_layout", SIDES_FIGHTERS, 2, seed, deal)
        # The first spawn on a world without them makes the side communities.
        s_name.update({c["id"]: c["name"] for c in s.http_rows("SELECT id, name FROM community")})
        chars = {c["id"]: c["name"] for c in s.http_rows("SELECT id, name FROM character") if c["id"] not in before}
        bodies = {b["id"]: (b["x"], b["y"]) for b in s.http_rows("SELECT id, x, y FROM body") if b["id"] in chars}
        side = {}
        for m in s.http_rows("SELECT member, community FROM membership"):
            if m["member"] in chars:
                side[m["member"]] = s_name.get(m["community"], "?")
        defence = {}
        for b in s.http_rows("SELECT id, graph FROM brain"):
            if b["id"] in chars:
                g = str(b["graph"])
                defence[b["id"]] = "dodge" if '"skill":"dodge"' in g.replace(" ", "") else "block" if '"skill":"block"' in g.replace(" ", "") else "?"
        spears = {i["owner"] for i in s.http_rows("SELECT owner, item, qty FROM inventory") if i["item"] == "spear" and i["owner"] in chars}
        by_name = {chars[i]: {"id": i, "at": bodies.get(i), "side": side.get(i), "defence": defence.get(i)} for i in chars}
        (s.out / f"{s.name}-{label}.json").write_text(json.dumps(by_name, indent=1, sort_keys=True) + "\n")
        s.expect(f"{label}: {SIDES_FIGHTERS} fighters, every one placed, of its side and armed",
                 len(chars) == SIDES_FIGHTERS and len(bodies) == SIDES_FIGHTERS and all(v["side"] == "Side " + n[0] for n, v in by_name.items())
                 and len(spears) == SIDES_FIGHTERS, {"made": len(chars), "placed": len(bodies), "spears": len(spears)})
        return by_name

    a = spawn("seed1001-deal0", LAYOUT_SEEDS[0], 0)
    b = spawn("seed1001-deal1", LAYOUT_SEEDS[0], 1)
    again = spawn("seed1001-deal0-again", LAYOUT_SEEDS[0], 0)
    other = spawn("seed1002-deal0", LAYOUT_SEEDS[1], 0)
    half = SIDES_FIGHTERS // 2
    pairs = [(f"A{j}", f"B{j}") for j in range(1, half + 1)]
    mirrored = [(x, y) for x, y in pairs if a[x]["at"] == b[y]["at"] and a[y]["at"] == b[x]["at"]]
    same_defence = [(x, y) for x, y in pairs if a[x]["defence"] == b[y]["defence"] == b[x]["defence"] == a[y]["defence"]]
    print("sides_layout: " + json.dumps({"mirrored_pairs": len(mirrored), "pairs": len(pairs), "same_defence": len(same_defence),
                                         "A1_deal0": a["A1"]["at"], "B1_deal1": b["B1"]["at"], "B1_deal0": a["B1"]["at"], "A1_deal1": b["A1"]["at"]}), flush=True)
    s.expect("deal 1 mirrors deal 0: each side stands on the other's places, fighter by fighter", len(mirrored) == len(pairs),
             [p for p in pairs if p not in mirrored][:5], fatal=False)
    s.expect("the same defence on each place in both deals (block and dodge by fighter index)", len(same_defence) == len(pairs),
             [p for p in pairs if p not in same_defence][:5], fatal=False)
    per_side = {sd: {d: sum(1 for n, v in a.items() if v["side"] == sd and v["defence"] == d) for d in ("block", "dodge", "?")} for sd in ("Side A", "Side B")}
    s.expect("each side mixes block and dodge evenly", all(v["?"] == 0 and v["block"] == v["dodge"] == half // 2 for v in per_side.values())
             if half % 2 == 0 else all(v["?"] == 0 and abs(v["block"] - v["dodge"]) <= 1 for v in per_side.values()), per_side, fatal=False)
    s.expect("the same seed and deal give the same places", all(a[n]["at"] == again[n]["at"] for n in a), [n for n in a if a[n]["at"] != again[n]["at"]][:5], fatal=False)
    s.expect("another seed gives other places", sum(1 for n in a if a[n]["at"] == other[n]["at"]) == 0,
             [n for n in a if a[n]["at"] == other[n]["at"]][:5], fatal=False)
    places = [v["at"] for v in a.values()]
    s.expect("the places are distinct draws in the 14 m box", len(set(places)) == len(places), len(set(places)), fatal=False)
    refused = s.call("spawn_battle_sides_layout", SIDES_FIGHTERS + 1, 2, LAYOUT_SEEDS[0], 0, check=False)
    s.expect("an n that is not a multiple of the sides is refused", refused.returncode != 0 and "multiple" in (refused.stderr + refused.stdout),
             (refused.stderr + refused.stdout)[-300:], fatal=False)
    parties = s.http_rows("SELECT record, party, role FROM record_party")
    community_ids = {i for i, n in s_name.items() if n in ("Side A", "Side B")}
    holders = {p["record"] for p in parties if p["role"] == "holder" and p["party"] >= RECORD_COMMUNITY and p["party"] - RECORD_COMMUNITY in community_ids}
    stances = [r for r in s.http_rows("SELECT id, kind, open, due_ms, terms FROM record") if r["id"] in holders and r["kind"] == "stance"]
    s.expect("each spawn adds an open enemy stance record each way, never due", len(stances) >= 8 and all(r["open"] and r["due_ms"] == 2**64 - 1 and '"enemy"' in r["terms"] for r in stances),
             len(stances), fatal=False)


def wall_geometry(s):
    """Tile centres on this world's own map: an `eye` tile, a `hidden` one at most 4 tiles away
    on one axis with only rock or wall between (within even night sight), and an `open` one
    3 tiles the other way with open ground between."""
    w = s.rows("SELECT width, height FROM world")[0]
    W, H = w["width"], w["height"]
    tiles = bytearray(W * H)
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        for k, t in enumerate(data):
            x, y = cx * 16 + k % 16, cy * 16 + k // 16
            if x < W and y < H:
                tiles[y * W + x] = t
    at = lambda x, y: tiles[y * W + x] if 0 <= x < W and 0 <= y < H else 4
    walk = lambda x, y: at(x, y) not in (2, 4, 7, 8, 9)
    for y in range(4, H - 4):
        for x in range(4, W - 4):
            if not walk(x, y):
                continue
            for dx, dy in [(1, 0), (0, 1)]:
                for gap in (1, 2, 3):
                    bx, by = x + (gap + 1) * dx, y + (gap + 1) * dy
                    if walk(bx, by) and all(at(x + i * dx, y + i * dy) in (4, 7) for i in range(1, gap + 1)) \
                            and all(walk(x - i * dx, y - i * dy) for i in range(1, 4)):
                        return {"eye": (x + .5, y + .5), "hidden": (bx + .5, by + .5), "open": (x - 3 * dx + .5, y - 3 * dy + .5)}
    raise RuntimeError("no wall geometry on this map")


def sight(s):
    """Minds and behaviour graphs see by the players' rule (docs/PERCEPTION.md, "Minds see what
    their character sees"): sight and a clear sight line. A fight at one spot is watched by a
    resident in the open and one behind rock or a wall, both within sight: the open one's
    graph sees the attacker and waves at it, and it witnesses the fight; the hidden one does
    neither. Admin `place_at` and `set_behavior` set the scene."""
    spots = wall_geometry(s)
    (s.out / f"{s.name}-spots.json").write_text(json.dumps(spots, indent=2) + "\n")
    attacker, victim, open_eye, hidden_eye = s.people(4)
    fight = spots["eye"]
    s.call("place_at", attacker, fight[0], fight[1])
    s.call("place_at", victim, fight[0] + 0.0, fight[1] + 0.0)
    s.call("place_at", open_eye, *spots["open"])
    s.call("place_at", hidden_eye, *spots["hidden"])
    watch = lambda: {"first": {"label": "watch", "children": [
        {"if": {"cond": {"sees": {"id": attacker}}, "then": {"do": {"skill": "wave", "target": {"id": attacker}}}}},
        {"wait": 3}]}}
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.graph(open_eye, watch())
    s.graph(hidden_eye, watch())
    s.graph(attacker, {"do": {"skill": "attack", "target": {"id": victim}}})
    time.sleep(8)
    uses = [u for u in s.rows("SELECT * FROM skill_use", "uses") if u["at_ms"] >= t0 and u["skill"] == "wave"]
    s.expect("a graph in the open sees the attacker (waves at it)", any(u["actor"] == open_eye and u["target"] == attacker for u in uses), uses)
    s.expect("a graph behind rock or a wall does not see it", not any(u["actor"] == hidden_eye for u in uses), uses)
    fights = {e: [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {e}", f"experience-{e}") if r["kind"] == "fight" and r["at_ms"] >= t0] for e in (open_eye, hidden_eye)}
    s.expect("the resident in the open witnesses the fight", fights[open_eye], fights[open_eye][:2])
    s.expect("the resident behind the wall does not", not fights[hidden_eye], fights[hidden_eye][:2])
    attacked = s.rows(f"SELECT * FROM chronicle WHERE kind = 'attack' AND a = {attacker}", "attack-story")
    s.expect("the fight happened (chronicle)", attacked, attacked[:1])



def perceived_holds(s):
    """A graph's `holds` under the `perceived_holds_on` law (perception parity,
    docs/PERCEPTION_PARITY_AUDIT.md, `stores.rs`): what a store holds is known only from looking
    inside it, beside it (`seen_store`), never from 4 m off. On an open line W stands 4 m from a
    storage S of H's, alone in W's sight; W's probe asks `sees nearest storage holds meat` and
    walks 3 m north (yes) or south (no). Law off (control, the leak): no while S is empty, yes as
    soon as H stores meat in it (W sees H, not inside S). Law on, W never having looked inside: yes with
    meat in S and yes with S empty (worth a look; the answer no longer depends on what W cannot
    see), and W has no `seen_store` row. W is brought beside S (S empty): its row says empty, and
    from 4 m the probe says no; H stores meat while W stands 4 m off: still no (the refill was
    not looked into), while the law off says yes; W beside S again: yes, and from 4 m yes. About 4 minutes."""
    people = {c["id"] for c in s.rows("SELECT id, kind FROM character WHERE alive = true") if c["kind"] == "person"}
    things = [(b["x"], b["y"]) for b in s.rows("SELECT id, x, y FROM body") if b["id"] in people]
    things += [(t["x"], t["y"]) for t in s.rows("SELECT x, y FROM structure")]
    line = open_line(s, length=24, avoid=things)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    w, h = cast = s.people(2)
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"W": w, "H": h}) + "\n")
    rounds = iter(range(1000))
    stand = line[8]

    def probe(label):
        """W's answer to `sees nearest storage holds meat`: a walk 3 m north for yes, 3 m south
        for no, read from W's `activity` row; W is put back where it stood afterwards."""
        b = s.rows(f"SELECT x, y FROM body WHERE id = {w}")[0]
        x, y = b["x"], b["y"]
        yes, no = [x, y + 3.0], [x, y - 3.0]
        s.graph(w, {"seq": [{"if": {"cond": {"sees": {"nearest": {"kind": "storage", "holds": "meat"}}},
                                    "then": {"do": {"skill": "goto", "target": {"at": yes}}},
                                    "else": {"do": {"skill": "goto", "target": {"at": no}}}}},
                            {"wait": 60 + next(rounds)}]})

        def answer():
            for r in s.http_rows(f"SELECT * FROM activity WHERE id = {w}"):
                t = r["target"]
                tx, ty = (t["x"], t["y"]) if isinstance(t, dict) else (t[2], t[3])
                if r["skill"] == "goto" and math.dist((tx, ty), yes) < 0.6:
                    return True
                if r["skill"] == "goto" and math.dist((tx, ty), no) < 0.6:
                    return False
            return None

        got = s.wait(lambda: (answer(),) if answer() is not None else None, seconds=20, every=0.2)[0]
        s.rows(f"SELECT * FROM activity WHERE id = {w}", f"probe-{label}")
        s.graph(w, {"wait": 60 + next(rounds)})
        s.call("place_at", w, x, y)
        time.sleep(0.5)
        return got

    def store_meat(label):
        s.call("grant_items", h, "meat", 3)
        s.act(h, {"do": "store", "target": {"id": store}, "item": "meat", "qty": 3})
        s.wait(lambda: held().get("meat", 0) >= 3, seconds=20)
        held(label)

    def take_meat(label):
        s.act(h, {"do": "take", "target": {"id": store}, "item": "meat", "qty": held().get("meat", 0)})
        s.wait(lambda: not held().get("meat"), seconds=20)
        held(label)

    def held(label=None):
        return {r["item"]: r["qty"] for r in s.rows(f"SELECT item, qty FROM inventory WHERE owner = {(1 << 40) | store}", label and f"store-{label}")}

    def row(label):
        rs = s.rows(f"SELECT * FROM seen_store WHERE actor = {w}", f"seen-{label}")
        return [r for r in rs if r["structure"] == store]

    def beside(label, ready):
        """W stands 1 m from S until its noticing looks inside (`ready` of its row), then back at 4 m."""
        s.call("place_at", w, line[11][0] - 0.2, line[11][1])
        try:
            s.wait(lambda: ready(row(label)), seconds=15, every=0.5)
        except TimeoutError:
            pass
        got = row(label)
        s.call("place_at", w, stand[0], stand[1])
        time.sleep(0.5)
        return got

    try:
        for c in cast:
            s.graph(c, {"wait": 120 + next(rounds)})
        set_law(s, "perceived_holds_on", False)
        s.call("place_at", w, stand[0], stand[1])
        s.call("place_at", h, line[11][0], line[11][1])
        s.call("place_structure", h, "storage")
        store = max(r["id"] for r in s.rows(f"SELECT id FROM structure WHERE owner = {h}"))
        sx = s.rows(f"SELECT x, y FROM structure WHERE id = {store}")[0]
        (s.out / f"{s.name}-store.json").write_text(json.dumps({"id": store, **sx}) + "\n")
        others = [t for t in s.rows("SELECT id, kind, x, y FROM structure") if t["kind"] in ("storage", "store") and t["id"] != store and math.dist((t["x"], t["y"]), stand) < 30]
        s.expect("S is the only storage within 30 m of W", not others, others)
        s.call("place_at", h, line[13][0], line[13][1])
        time.sleep(46)  # a body is not second-guessed for 45 s after arrival (`brain.rs`)

        empty_off = probe("off-empty")
        store_meat("off-full")
        full_off = probe("off-full")
        s.expect("law off: no while S is empty, yes once meat is in it, from 4 m (the leak)", empty_off is False and full_off is True, {"empty": empty_off, "full": full_off})

        set_law(s, "perceived_holds_on", True)
        s.wait(lambda: own_laws(s.rows).get("perceived_holds_on") == "true", 10)
        full_on = probe("on-full-unlooked")
        take_meat("on-empty")
        empty_on = probe("on-empty-unlooked")
        s.expect("law on, never looked inside: yes with meat in S and yes with S empty (worth a look), and W has no seen_store row",
                 full_on is True and empty_on is True and not row("unlooked"), {"full": full_on, "empty": empty_on})

        seen = beside("looked-empty", lambda r: r and not r[0]["items"])
        s.expect("law on: beside S, W's look writes what it holds (nothing)", len(seen) == 1 and not seen[0]["items"], seen)
        after_look = probe("on-looked-empty")
        s.expect("law on: from 4 m after looking inside an empty S, no", after_look is False, after_look)
        store_meat("on-refill")
        unseen_refill = probe("on-unseen-refill")
        s.expect("law on: H's refill, W 4 m off and not looking inside, is not known (still no), and W's row still says empty",
                 unseen_refill is False and not row("after-refill")[0]["items"], {"answer": unseen_refill})
        set_law(s, "perceived_holds_on", False)
        s.wait(lambda: own_laws(s.rows).get("perceived_holds_on") == "false", 10)
        control = probe("off-refill")
        s.expect("law off (control): the same refill, yes", control is True, control)
        set_law(s, "perceived_holds_on", True)
        s.wait(lambda: own_laws(s.rows).get("perceived_holds_on") == "true", 10)
        seen = beside("looked-full", lambda r: r and "meat" in r[0]["items"])
        s.expect("law on: beside S again, W's row says 3 meat", len(seen) == 1 and dict(zip(seen[0]["items"], seen[0]["qty"])).get("meat") == 3, seen)
        remembered = probe("on-looked-full")
        s.expect("law on: from 4 m after seeing the meat, yes", remembered is True, remembered)
    finally:
        set_law(s, "perceived_holds_on", False, check=False)
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})
        off_the_line(s, line, cast, dy=68)


def compass8(a, b):
    """The rules' `sight::compass8`: which of eight ways `b` lies from `a` (0 north, clockwise;
    north is -y)."""
    ang = math.degrees(math.atan2(b[0] - a[0], -(b[1] - a[1])))
    return int(((ang + 360.0 + 22.5) % 360.0) // 45.0) % 8


def heard_band(d, near_m, close_m):
    """The rules' `sight::heard_band`: 0 near, 1 close, 2 far."""
    return 0 if d <= near_m else 1 if d <= close_m else 2


def heard_point(a, b, near_m, close_m, hearing):
    """The rules' `sight::heard_point`: the point on `b`'s compass way from `a` at the middle of
    its band (what a player's `heard_sounds` row says: way and band)."""
    way = math.radians(compass8(a, b) * 45.0)
    close_m = max(close_m, near_m)
    band = heard_band(math.dist(a, b), near_m, close_m)
    d = near_m * 0.5 if band == 0 else (near_m + close_m) * 0.5 if band == 1 else close_m + max(hearing - close_m, 2.0) * 0.5
    return (a[0] + d * math.sin(way), a[1] - d * math.cos(way))


def perceived_sound(s):
    """A graph's sound under the `perceived_sound_on` law (perception parity,
    docs/PERCEPTION_PARITY_AUDIT.md, the `Target::Sound` row; `brain.rs` `heard_at`,
    `sight::heard_point`). With sight on a field (`fov_on`), a listener L on an open line faces
    east; S stands behind it to the west, off the line where the map lets it, out of its field and
    its near ring and within its hearing: heard, not seen. L's graph turns to the `sound`, asks
    whether the sound is `near` within a distance between where S is and where its band's middle
    is, and, after S speaks, turns to the `speaker`. Law off (the leak): L turns to exactly where
    S stands, and `near` measures that. Law on: L turns to the point a player's `heard_sounds` row
    gives (S's compass way at its band's middle: a way and a band, nothing finer), and `near`
    measures that. About 2 minutes."""
    line = open_line(s)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    walk = walkable(s)
    lis, src = cast = s.people(2)
    e = line[12]
    # S behind L: 6 tiles west, and 2 tiles off the line where the map has ground there.
    off = next((d for d in (2, -2, 1, -1) if walk(int(line[6][0]), int(line[6][1] + d))), 0)
    spot = (line[6][0], line[6][1] + off)
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"L": lis, "S": src, "L_at": e, "S_at": spot}) + "\n")
    rounds = iter(range(1000))
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    near_m, close_m = law_value(s, "heard_near_m"), law_value(s, "heard_close_m")

    def pos(c):
        b = s.http_rows(f"SELECT x, y FROM body WHERE id = {c}")[0]
        return (b["x"], b["y"])

    def place():
        s.call("place_at", lis, e[0], e[1])
        s.call("place_at", src, spot[0], spot[1])
        s.graph(src, {"wait": 60 + next(rounds)})
        # L faces east, away from S.
        s.graph(lis, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [e[0] + 4.0, e[1]]}}}, {"wait": 0.1}]}, {"wait": 60 + next(rounds)}]})
        time.sleep(2.0)
        return pos(lis), pos(src)

    def faced(tag, t0):
        """L's first `face` after `t0`: the point it turned to."""
        def got():
            for r in s.http_rows(f"SELECT * FROM activity WHERE id = {lis}"):
                t = r["target"]
                if r["skill"] == "face" and r["started_ms"] >= t0:
                    return r, ((t["x"], t["y"]) if isinstance(t, dict) else (t[2], t[3]))
            return None
        r, p = s.wait(got, seconds=15, every=0.1)
        (s.out / f"{s.name}-face-{tag}.json").write_text(json.dumps(r, indent=2) + "\n")
        return p

    def said(tag, t0):
        rows = s.wait(lambda: [r for r in s.rows(f"SELECT * FROM chronicle WHERE kind = 'speech' AND a = {lis}") if r["at_ms"] >= t0 and tag in r["text"]] or None, seconds=20, every=0.5)
        (s.out / f"{s.name}-said-{tag}.json").write_text(json.dumps(rows, indent=2) + "\n")
        return rows[0]["text"]

    def case(law):
        out = {}
        l_at, s_at = place()
        exact, heard = s_at, heard_point(l_at, s_at, near_m, close_m, 9.0)
        out["L"], out["S"], out["heard_point"] = l_at, s_at, heard
        out["way_band"] = (compass8(l_at, s_at), heard_band(math.dist(l_at, s_at), near_m, close_m))
        # The sound, as a target the body acts on.
        t0 = now()
        s.graph(lis, {"seq": [{"do": {"skill": "face", "target": "sound"}}, {"wait": 60 + next(rounds)}]})
        out["sound"] = faced(f"{law}-sound", t0)
        # The sound in a condition: `near` within the middle of the two distances.
        l_at, s_at = place()
        within = round((math.dist(l_at, s_at) + math.dist(l_at, heard)) / 2, 2)
        tag = f"ps{next(rounds)}"
        t0 = now()
        s.graph(lis, {"seq": [{"if": {"cond": {"near": {"target": "sound", "within": within}}, "then": {"say": f"{tag} near"}, "else": {"say": f"{tag} not near"}}}, {"wait": 60 + next(rounds)}]})
        out["within"], out["near"] = within, said(tag, t0)
        # An unseen speaker: S speaks, L turns to the speaker.
        place()
        t0 = now()
        s.graph(src, {"seq": [{"say": {"text": f"ps{next(rounds)} hello"}}, {"wait": 60 + next(rounds)}]})
        s.wait(lambda: [r for r in s.rows(f"SELECT * FROM chronicle WHERE kind = 'speech' AND a = {src}") if r["at_ms"] >= t0] or None, seconds=20, every=0.5)
        t1 = now()
        s.graph(lis, {"seq": [{"do": {"skill": "face", "target": "speaker"}}, {"wait": 60 + next(rounds)}]})
        out["speaker"] = faced(f"{law}-speaker", t1)
        (s.out / f"{s.name}-case-{law}.json").write_text(json.dumps(out, indent=2) + "\n")
        return out

    close = lambda p, q, tol=0.35: math.dist(p, q) <= tol
    try:
        for c in cast:
            s.graph(c, {"wait": 120 + next(rounds)})
        set_law(s, "fov_on", True)
        set_law(s, "perceived_sound_on", False)
        got = case("off")
        # Only a creature heard and not seen is a sound: S resolving as one is S out of L's sight.
        s.expect("law off, target: L turns to exactly where S stands (S heard and not seen; the leak)", close(got["sound"], got["S"]), got)
        s.expect("law off, condition: `near` measures S's exact distance", " near" in got["near"] and " not near" not in got["near"], got)
        s.expect("law off, an unseen speaker: L turns to exactly where S stands", close(got["speaker"], got["S"]), got)
        set_law(s, "perceived_sound_on", True)
        s.wait(lambda: own_laws(s.rows).get("perceived_sound_on") == "true", 10)
        got = case("on")
        s.expect("law on, target: L turns to S's way and band (the point a player's heard_sounds row gives), not to S",
                 close(got["sound"], got["heard_point"], 0.05) and not close(got["sound"], got["S"], 1.0), got)
        s.expect("law on: the point keeps S's way and band and nothing finer",
                 (compass8(got["L"], got["sound"]), heard_band(math.dist(got["L"], got["sound"]), near_m, close_m)) == tuple(got["way_band"]), got)
        s.expect("law on, condition: `near` measures the band's middle", " not near" in got["near"], got)
        s.expect("law on, an unseen speaker: L turns to the speaker's way and band, not to S",
                 close(got["speaker"], got["heard_point"], 0.05) and not close(got["speaker"], got["S"], 1.0), got)
    finally:
        set_law(s, "perceived_sound_on", False, check=False)
        set_law(s, "fov_on", False, check=False)
        for k, c in enumerate(cast):
            s.graph(c, {"wait": 60 + next(rounds)})
            s.call("place_at", c, line[0][0] + 60 + 2 * k, line[0][1] + 48, check=False)


def perceived_private(s):
    """Facts no player has a view of, under the `perceived_private_on` law (perception parity,
    docs/PERCEPTION_PARITY_AUDIT.md, the `brain::alerts` `sole` row): "you alone know how to …"
    came from a scan of everyone's know-how. A grown person P, calm, is given a technique no one
    alive knows (`grant_know_how`). Law on: in 75 s P is told nothing of it (the check runs about
    once a minute). Law off (the leak, the control on the same person): within 75 s P feels "You
    alone know how to <it>". About 3 minutes."""
    rounds = iter(range(1000))
    (p,) = cast = s.people(1)
    known = {r["technique"] for r in s.rows("SELECT technique FROM know_how")}
    tech = None
    for t in ("pottery", "weaving", "smoking", "planting", "writing", "cloak", "spear", "fire", "cooking", "tanning", "net", "bow"):
        if t in known:
            continue
        if s.call("grant_know_how", p, t, check=False).returncode == 0:
            tech = t
            break
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"P": p, "technique": tech, "known_before": sorted(known)}) + "\n")
    s.expect("P was given a technique no one alive knows", tech is not None, sorted(known))
    s.call("admin_set_vitals", p, 100.0)
    alone = lambda: [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {p}") if r["kind"] == "feeling" and "You alone know how to" in r["text"]]
    try:
        s.graph(p, {"wait": 120 + next(rounds)})
        set_law(s, "perceived_private_on", True)
        s.wait(lambda: own_laws(s.rows).get("perceived_private_on") == "true", 10)
        s.needs(p, "needs-on")
        time.sleep(75)
        told = alone()
        (s.out / f"{s.name}-feelings-on.json").write_text(json.dumps(told, indent=2) + "\n")
        s.expect(f"law on: in 75 s P, alone knowing {tech}, is told nothing of it", not told, told)
        set_law(s, "perceived_private_on", False)
        s.wait(lambda: own_laws(s.rows).get("perceived_private_on") == "false", 10)
        s.needs(p, "needs-off")
        told = s.wait(lambda: alone() or None, seconds=75, every=2)
        (s.out / f"{s.name}-feelings-off.json").write_text(json.dumps(told, indent=2) + "\n")
        s.expect(f"law off (the leak): P feels it alone knows {tech}, from everyone's know-how", any(tech in r["text"] for r in told), told)
    finally:
        set_law(s, "perceived_private_on", False, check=False)
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})


def perceived_commotion(s):
    """A graph's `commotion` under the `perceived_commotion_on` law (perception parity,
    docs/PERCEPTION_PARITY_AUDIT.md, `town::commotion_seen`): a fight draws only those who
    perceive it. On this map's own wall geometry (`wall_geometry`, as `sight`), a fight at `eye`
    is watched by O in the open 3 tiles off and by X behind 1 to 3 tiles of rock or wall, both
    within sight. Each one's routine walks to the commotion, as a target (`sees commotion`) or
    as a desire's weight (`commotion`). Each case is one first blow (attackers A and B take turns,
    so every blow is a fight's first and writes its chronicle line). Law off (control, the leak):
    both go, X through the wall. Law on: O goes, X does not. About 3 minutes."""
    spots = wall_geometry(s)
    (s.out / f"{s.name}-spots.json").write_text(json.dumps(spots, indent=2) + "\n")
    a, b, victim, o, x = cast = s.people(5)
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"A": a, "B": b, "victim": victim, "O": o, "X": x}) + "\n")
    fight = spots["eye"]
    home = {a: (fight[0], fight[1]), b: (fight[0], fight[1]), victim: (fight[0], fight[1]), o: tuple(spots["open"]), x: tuple(spots["hidden"])}
    rounds = iter(range(1000))
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def place():
        for c, at in home.items():
            s.call("place_at", c, at[0], at[1])

    def routine(how):
        if how == "target":
            return {"first": {"label": "commotion", "children": [
                {"if": {"cond": {"sees": "commotion"}, "then": {"do": {"skill": "goto", "target": "commotion"}}}},
                {"wait": 0.2 + 0.001 * next(rounds)}]}}
        return {"desires": [{"want": "look", "weight": {"base": 0.0, "commotion": 2.0}, "do": {"do": {"skill": "goto", "target": "commotion"}}},
                            {"want": "stand", "weight": {"base": 1.0}, "do": {"wait": 0.2 + 0.001 * next(rounds)}}]}

    def went(who, t0):
        """Whether `who` set off toward the fight: a `goto` aimed within 2.5 m of it, or its body
        off its spot by more than 0.6 m (O stands 3 m off: its walk can end between two polls)."""
        for r in s.http_rows(f"SELECT * FROM activity WHERE id = {who}"):
            t = r["target"]
            tx, ty = (t["x"], t["y"]) if isinstance(t, dict) else (t[2], t[3])
            if r["skill"] == "goto" and math.dist((tx, ty), fight) < 2.5:
                return True
        b = s.http_rows(f"SELECT x, y FROM body WHERE id = {who}")
        return bool(b) and math.dist((b[0]["x"], b[0]["y"]), home[who]) > 0.6

    def case(law, how, attacker):
        place()
        for c in (o, x):
            s.graph(c, routine(how))
        time.sleep(1.5)
        t0 = now()
        s.graph(attacker, {"seq": [{"do": {"skill": "attack", "target": {"id": victim}}}, {"wait": 60 + next(rounds)}]})
        line = s.wait(lambda: [r for r in s.story("attack", attacker) if r["at_ms"] >= t0 and r["b"] == victim] or None, seconds=20, every=0.5)[0]
        seen = {o: False, x: False}
        end = time.monotonic() + 5.0
        while time.monotonic() < end and not all(seen.values()):
            for c in seen:
                seen[c] = seen[c] or went(c, t0)
            time.sleep(0.2)
        for c in (o, x):
            s.rows(f"SELECT * FROM activity WHERE id = {c}", f"activity-{law}-{how}-{c}")
            s.graph(c, {"wait": 60 + next(rounds)})
        s.graph(attacker, {"wait": 60 + next(rounds)})
        s.call("admin_set_vitals", victim, 100.0, check=False)
        # The chronicle line draws for 8 s (`COMMOTION_MS`): the next case starts after it.
        time.sleep(9)
        return line, seen

    try:
        for c in cast:
            s.graph(c, {"wait": 120 + next(rounds)})
        set_law(s, "perceived_commotion_on", False)
        place()
        time.sleep(46)  # a body is not second-guessed for 45 s after arrival (`brain.rs`)
        turn = iter([a, b] * 4)
        for how in ("target", "weight"):
            line, seen = case("off", how, next(turn))
            s.expect(f"law off, {how}: O in the open and X behind the wall both go to the fight (X through the wall: the leak)", seen[o] and seen[x], {"line": line, "went": seen})
        set_law(s, "perceived_commotion_on", True)
        s.wait(lambda: own_laws(s.rows).get("perceived_commotion_on") == "true", 10)
        for how in ("target", "weight"):
            line, seen = case("on", how, next(turn))
            s.expect(f"law on, {how}: O goes to the fight, X behind the wall does not", seen[o] and not seen[x], {"line": line, "went": seen})
        fights = {e: [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {e}", f"experience-{e}") if r["kind"] == "fight"] for e in (o, x)}
        s.expect("O witnessed the fights and X none (the perception path agrees)", fights[o] and not fights[x], {k: v[:2] for k, v in fights.items()})
    finally:
        set_law(s, "perceived_commotion_on", False, check=False)
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})
            s.call("place_at", c, fight[0] + 40 + 2 * cast.index(c), fight[1] + 40, check=False)


def drop_geometry(s, cls=8):
    """On this world's own map: an `eye` tile and an `across` one on one axis with only tiles of
    class `cls` (8 a drop, 9 a low thing; 1 to 3 of them) between and walkable ground behind each
    for 3 tiles, away from the obstacle's ends (it runs on across the line for 2 tiles each way, 1
    for a low thing), so the way round is not a step past its end. Returns the spots and a tile
    lookup."""
    w = s.rows("SELECT width, height FROM world")[0]
    W, H = w["width"], w["height"]
    tiles = bytearray([4]) * (W * H)
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        for k, t in enumerate(data):
            x, y = cx * 16 + k % 16, cy * 16 + k // 16
            if x < W and y < H:
                tiles[y * W + x] = t
    at = lambda x, y: tiles[y * W + x] if 0 <= x < W and 0 <= y < H else 4
    walk = lambda x, y: at(x, y) not in (2, 4, 7, 8, 9)
    for y in range(4, H - 4):
        for x in range(4, W - 4):
            if at(x, y) != cls:
                continue
            ext = 2 if cls == 8 else 1
            for dx, dy in [(1, 0), (0, 1)]:
                if not walk(x - dx, y - dy) or not all(at(x + k * dy, y + k * dx) == cls for k in range(-ext, ext + 1)):
                    continue
                for gap in (1, 2, 3):
                    bx, by = x + gap * dx, y + gap * dy
                    if walk(bx, by) and all(at(x + i * dx, y + i * dy) == cls for i in range(gap)) \
                            and all(walk(x - i * dx, y - i * dy) and walk(bx + i * dx, by + i * dy) for i in range(1, 4)):
                        return {"eye": (x - 2 * dx + .5, y - 2 * dy + .5), "across": (bx + 2 * dx + .5, by + 2 * dy + .5), "drop": [(x + i * dx, y + i * dy) for i in range(gap)]}, at
    raise RuntimeError(f"no {'drop' if cls == 8 else 'low'} geometry on this map")


def drop(s):
    """A drop between two ground levels (tile 8, `Terrain::Drop`) blocks the foot, not the eye
    (docs/PERCEPTION.md). A fight on one side is watched from the other: the watcher's graph sees
    the attacker and waves at it, and it witnesses the fight. Then a person on the far side is
    sent (`goto`) to the fight's spot: its body never stands on a drop tile, and the route the
    authority keeps for it (`body.path`, from where it is) never crosses one; it goes round (by a
    stair or the drop's end) or is refused. On a world with
    drops (`--seed plan-test` or `island`). Admin `place_at` and `set_behavior` set the scene.
    As the `low` scene the same is driven over low tiles (9: a cart, an open stall, a well, a
    building's overhang: open at eye height, `LandParams.sight` and the table's `eye_cells`) on
    an `island` run."""
    what = "drop" if s.name == "drop" else "low thing"
    spots, at = drop_geometry(s, 8 if s.name == "drop" else 9)
    (s.out / f"{s.name}-spots.json").write_text(json.dumps(spots, indent=2) + "\n")
    attacker, victim, watcher, walker = s.people(4)
    fight = spots["eye"]
    s.call("place_at", attacker, *fight)
    s.call("place_at", victim, *fight)
    s.call("place_at", watcher, *spots["across"])
    s.call("place_at", walker, spots["across"][0] + 1.0, spots["across"][1])
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.graph(watcher, {"first": {"label": "watch", "children": [
        {"if": {"cond": {"sees": {"id": attacker}}, "then": {"do": {"skill": "wave", "target": {"id": attacker}}}}},
        {"wait": 3}]}})
    s.graph(attacker, {"do": {"skill": "attack", "target": {"id": victim}}})
    time.sleep(8)
    uses = [u for u in s.rows("SELECT * FROM skill_use", "uses") if u["at_ms"] >= t0 and u["skill"] == "wave"]
    s.expect(f"a graph across the {what} sees the attacker (waves at it)", any(u["actor"] == watcher and u["target"] == attacker for u in uses), uses, fatal=False)
    fights = [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {watcher}", "experience-watcher") if r["kind"] == "fight" and r["at_ms"] >= t0]
    s.expect(f"the resident across the {what} witnesses the fight", fights, fights[:2], fatal=False)
    s.expect("the fight happened (chronicle)", s.rows(f"SELECT * FROM chronicle WHERE kind = 'attack' AND a = {attacker}", "attack-story"))
    s.graph(attacker, {"wait": 120})
    # The walker is sent across: steering and routing keep it off the drop.
    start = body_at(s, walker)
    s.graph(walker, {"seq": [{"do": {"skill": "goto", "target": {"at": list(fight)}}}, {"wait": 300}]})
    pts, routes = [], []
    end = time.monotonic() + 12
    while time.monotonic() < end:
        row = s.rows(f"SELECT x, y, t_ms, vx, vy, next_ms, path FROM body WHERE id = {walker}")[0]
        here = body_at(s, walker, row=row)
        pts.append(here)
        corners = [(w["x"], w["y"]) if isinstance(w, dict) else (w[0], w[1]) for w in row["path"]]
        routes.append([here] + corners)
        time.sleep(0.25)
    is_blocked = lambda q: at(math.floor(q[0]), math.floor(q[1])) in (2, 4, 7, 8, 9)
    blocked = [q for q in pts if is_blocked(q)]
    # The route ahead, walked in 0.1 m steps: no leg crosses a blocked tile.
    def crosses(a, b):
        n = max(1, math.ceil(math.dist(a, b) / 0.1))
        return any(is_blocked((a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n)) for i in range(n + 1))
    jumps = [(r[i], r[i + 1]) for r in routes for i in range(len(r) - 1) if crosses(r[i], r[i + 1])]
    goto = [u for u in s.rows(f"SELECT * FROM skill_use WHERE actor = {walker}", "walker-uses") if u["skill"] == "goto" and u["at_ms"] >= t0]
    (s.out / f"{s.name}-walk.json").write_text(json.dumps({"start": start, "trail": pts, "routes": routes, "uses": goto}, indent=1) + "\n")
    s.expect(f"a walk across the {what} never stands on it, and its route never crosses it", pts and not blocked and not jumps,
             {"start": start, "end": pts[-1] if pts else None, "walked_m": round(sum(math.dist(a, b) for a, b in zip(pts, pts[1:])), 1), "goto": [u["outcome"] for u in goto][-1:], "route_corners": max((len(r) - 1 for r in routes), default=0), "blocked": blocked[:5], "crossing_legs": jumps[:3]})


def open_line(s, length=16, avoid=()):
    """A row of `length` walkable tiles on this world's map, west to east, with nothing that
    blocks sight on it: the tile centres from its west end. With `avoid`, the row starts more
    than 10 m from each of those points."""
    w = s.rows("SELECT width, height FROM world")[0]
    W, H = w["width"], w["height"]
    tiles = bytearray(W * H)
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        for k, t in enumerate(data):
            x, y = cx * 16 + k % 16, cy * 16 + k // 16
            if x < W and y < H:
                tiles[y * W + x] = t
    walk = lambda x, y: 0 <= x < W and 0 <= y < H and tiles[y * W + x] not in (2, 4, 7, 8, 9)
    for y in range(8, H - 8, 3):
        for x in range(8, W - length - 8, 2):
            if all(walk(x + i, y + d) for i in range(length) for d in (-1, 0, 1)) and all(math.dist((x + .5, y + .5), q) > 10 for q in avoid):
                return [(x + i + .5, y + .5) for i in range(length)]
    raise RuntimeError("no open line on this map")


def walkable(s):
    """Whether a tile is walkable on this world's map (`open_line`'s test)."""
    w = s.rows("SELECT width, height FROM world")[0]
    W, H = w["width"], w["height"]
    tiles = bytearray(W * H)
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        for k, t in enumerate(data):
            x, y = cx * 16 + k % 16, cy * 16 + k // 16
            if x < W and y < H:
                tiles[y * W + x] = t
    return lambda x, y: 0 <= x < W and 0 <= y < H and tiles[y * W + x] not in (2, 4, 7, 8, 9)


def world_hour(s):
    w = s.rows("SELECT epoch_ms, day_ms FROM world")[0]
    now = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    day = w["day_ms"]
    return ((now - w["epoch_ms"] + day * 7 // 24) % day) / day * 24, day


def senses(s):
    """Sight and hearing are the script's `senses(a)` law per creature (docs/WORLD_RULES.md,
    "Laws"): by day one sees 11 m, at night 6, with a torch 9; speech carries 9 m. Watchers
    stand 5, 8, 10 and 13 m from a subject on an open line; each one's graph faces the subject
    when it `sees` it. Then installed overlays change the law, as a floor or a passive would:
    day sight 14 m (and its reach with it), and a world where it is always dark for the eyes,
    where a torch in the pack is the difference at 8 m. Hearing: the subject speaks; listeners
    at 8 and 10 m, then with hearing 12. The shipped script is installed again at the end."""
    line = open_line(s)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    subject, *watchers = s.people(5)
    for w in watchers:
        s.graph(w, {"wait": 1})
    dists = [5, 8, 10, 13]
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()

    def overlay(**fns):
        src = shipped
        for name in fns:
            src = src.replace(f"fn {name}(", f"fn base_{name}(", 1)
        return src + "\n" + "\n".join(fns.values()) + "\n"

    def place():
        s.call("place_at", subject, *line[0])
        for w, d in zip(watchers, dists):
            s.call("place_at", w, *line[d])

    def seen(label, want):
        place()
        s.graph(subject, {"wait": 300})
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        # A watcher that sees the subject faces it, then turns away (east), so the next look is a
        # real turn again ("you already face it" refuses a turn to where one faces).
        for w, d in zip(watchers, dists):
            away = {"do": {"skill": "face", "target": {"at": [line[d][0] + 4.0, line[d][1]]}}}
            s.graph(w, {"first": {"label": "watch", "children": [
                {"seq": [{"if": {"cond": {"sees": {"id": subject}}, "then": {"do": {"skill": "face", "target": {"id": subject}}}}}, away]},
                away,
                {"wait": 2}]}})
        # Graphs start at each body's own evaluation slot: wait until the expected watchers have
        # faced the subject (at most 30 s), then 4 s more for any that should not.
        def faced():
            uses = [u for u in s.rows("SELECT * FROM skill_use", f"uses-{label}") if u["at_ms"] >= t0 and u["skill"] == "face" and u["target"] == subject]
            return sorted(d for w, d in zip(watchers, dists) if any(u["actor"] == w for u in uses))
        end = time.monotonic() + 30
        while time.monotonic() < end and not set(want) <= set(faced()):
            time.sleep(1)
        time.sleep(4)
        got = faced()
        # Short waits between phases: a body in a long wait is looked at again only when it ends.
        for w in watchers:
            s.graph(w, {"wait": 1})
        return got

    def heard(label):
        place()
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        s.graph(subject, {"seq": [{"say": f"Can you hear me? ({label})"}, {"wait": 300}]})
        time.sleep(4)
        got = []
        for w, d in zip(watchers, dists):
            rows = [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {w}") if r["kind"] == "speech" and r["at_ms"] >= t0]
            if rows:
                got.append(d)
        s.graph(subject, {"wait": 300})
        return got

    def light():
        hour, day = world_hour(s)
        # Keep a margin of 25 s of world time from dusk and dawn.
        margin = 25_000 / day * 24
        if any(abs(hour - b) < margin for b in (6.0, 20.0)):
            time.sleep(30)
            hour, day = world_hour(s)
        return "night" if not 6.0 <= hour < 20.0 else "day"

    try:
        now = light()
        want = [5, 8, 10] if now == "day" else [5]
        got = seen("shipped", want)
        s.expect(f"shipped law ({now}): seen within {11 if now == 'day' else 6} m", got == want, {"seen": got, "want": want, "light": now})
        got = heard("shipped")
        s.expect("shipped law: speech heard within 9 m", got == [5, 8], got)

        s.call("install_script", overlay(sight_in='fn sight_in(light) { if light == "day" { 14.0 } else { base_sight_in(light) } }',
                                         hearing_of_people="fn hearing_of_people() { 12.0 }"))
        now = light()
        want = [5, 8, 10, 13] if now == "day" else [5]
        got = seen("day14", want)
        s.expect(f"an installed law changes sight, and its reach with it ({now})", got == want, {"seen": got, "want": want, "light": now})
        got = heard("hear12")
        s.expect("an installed law changes hearing: 10 m heard at 12", got == [5, 8, 10], got)

        s.call("install_script", overlay(light_of='fn light_of(a) { if inv(a, "torch") > 0 { "torch" } else { "night" } }'))
        got = seen("dark", [5])
        s.expect("always dark for the eyes: seen within 6 m", got == [5], got)
        s.call("grant_items", watchers[1], "torch", 1)
        s.call("grant_items", watchers[2], "torch", 1)
        got = seen("torch", [5, 8])
        s.expect("a torch in the pack: 8 m seen, 10 m not (9 m with a torch)", got == [5, 8], got)
    finally:
        s.call("install_script", shipped)


def set_law(s, name, value, check=True):
    """Change a law on the running world (`set_world_law`, admin)."""
    return s.call("set_world_law", name, json.dumps(value), check=check)


def fov(s):
    """Sight that depends on facing (docs/PERCEPTION.md, "The field of view"), switched by the
    world's `fov_on` law through `set_world_law` on a running world. A watcher stands on an open
    line facing east with someone 5 m ahead, 5 m behind and 1.5 m behind; its graph turns where it
    is told and says whom it `sees`. Off (as shipped): all three, as before. On: ahead and the one
    within the near ring, not the one behind; facing west, the reverse. Off again: all three.
    Every change is in `law_change` and the chronicle, and the installed script carries the
    values. Then a duel from behind: a strike from the one behind at the watcher facing away,
    whose graph guards when `threatened`. With the field on and the starting near ring (3 m, 2 m in
    the dark) the striker 1 m behind is within the ring, seen, and guarded against; with a near
    ring of 0.5 m (`set_world_law fov_near_m`, `fov_near_dark_m`) the windup is not seen, there is
    no guard, and the blow lands (a backstab). Off, it guards as before. Two onlookers 4 m off face
    toward the duel and away from it (4 and 5 m off on the line): with the field on only the one
    facing it witnesses it."""
    line = open_line(s)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    eye, ahead, behind, close, w_toward, w_away = s.people(6)
    e = line[7]
    places = {eye: e, ahead: line[12], behind: line[2], close: (e[0] - 1.5, e[1])}
    names = {ahead: "ahead", behind: "behind", close: "close"}
    rounds = iter(range(1000))

    def place():
        for c, p in places.items():
            s.call("place_at", c, p[0], p[1])

    def probe(label, way):
        """The watcher turns to face `way` (+1 east, -1 west), then says whom it sees."""
        place()
        tag = f"{label}-{next(rounds)}"
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        # One line every 2 s at most (speaking faster is refused).
        tell = [x for c, n in names.items() for x in ({"if": {"cond": {"sees": {"id": c}}, "then": {"say": f"{tag} sees {n}"}, "else": {"say": f"{tag} not {n}"}}}, {"wait": 2.2})]
        s.graph(eye, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [e[0] + 4.0 * way, e[1]]}}}, {"wait": 0.1}]}, {"wait": 1.5}, *tell, {"wait": 300}]})

        def said():
            rows = [r for r in s.rows(f"SELECT * FROM chronicle WHERE kind = 'speech' AND a = {eye}") if r["at_ms"] >= t0 and tag in r["text"]]
            return rows if len(rows) >= len(names) else None
        rows = s.wait(said, seconds=40, every=1)
        (s.out / f"{s.name}-said-{tag}.json").write_text(json.dumps(rows, indent=2) + "\n")
        return {n: any(f"{tag} sees {n}" in r["text"] for r in rows) for n in names.values()}

    shipped = s.rows("SELECT revision FROM script WHERE name = 'skills'")[0]["revision"]
    try:
        got = probe("off", +1)
        s.expect("off (as shipped): seen all round, as before", got == {"ahead": True, "behind": True, "close": True}, got)
        r = set_law(s, "no_such_law", True, check=False)
        s.expect("set_world_law refuses a name that is no law", r.returncode != 0 and "not a law" in (r.stderr + r.stdout), (r.stderr + r.stdout)[-300:])
        r = set_law(s, "fov_on", 2, check=False)
        s.expect("set_world_law refuses a value of another kind", r.returncode != 0 and "true or false" in (r.stderr + r.stdout), (r.stderr + r.stdout)[-300:])
        set_law(s, "fov_on", True)
        script = s.rows("SELECT revision, source FROM script WHERE name = 'skills'")[0]
        s.expect("the installed script carries the world's law values, at a new revision",
                 script["revision"] > shipped and re.search(r"fn world_law_values\(\) \{ #\{[^}]*\bfov_on: true\b", script["source"]) is not None, script["revision"])
        changes = s.rows("SELECT * FROM law_change", "law-changes")
        s.expect("the change is recorded (name, old, new, when, who, revision)",
                 any(c["name"] == "fov_on" and c["old"] == "false" and c["new"] == "true" and c["at_ms"] > 0 and c["revision"] == script["revision"] for c in changes), changes)
        story = [r for r in s.rows("SELECT * FROM chronicle WHERE kind = 'law'", "law-story")]
        s.expect("and in the chronicle", any("fov_on changed from false to true" in r["text"] for r in story), story)
        got = probe("on-east", +1)
        s.expect("on, facing east: ahead and the near ring, not behind", got == {"ahead": True, "behind": False, "close": True}, got)
        got = probe("on-west", -1)
        s.expect("on, facing west: behind seen, ahead not", got == {"ahead": False, "behind": True, "close": True}, got)

        # A duel from behind. The watcher faces east; the one behind (1 m west) strikes it.
        last_blow = [-1000.0]

        def duel(label):
            places[behind] = (e[0] - 1.0, e[1])
            place()
            s.call("place_at", ahead, *line[15])
            # Onlookers on the open line east of the duel, 4 and 5 m off: one faces it (west),
            # one faces away (east).
            s.call("place_at", w_toward, *line[11])
            s.call("place_at", w_away, *line[12])
            for w, at in ((w_toward, line[7]), (w_away, line[15])):
                s.graph(w, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [at[0], at[1]]}}}, {"wait": 0.1}]}, {"wait": 60 + next(rounds)}]})
            s.graph(eye, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [e[0] + 4.0, e[1]]}}}, {"wait": 0.1}]}, {"wait": 300}]})
            time.sleep(2)
            # Then it guards whenever it is threatened (a graph runs again from its root).
            s.graph(eye, {"first": {"label": "guard", "children": [{"if": {"cond": {"threatened": True}, "then": {"do": {"skill": "block"}}}}, {"wait": 0.2}]}})
            time.sleep(3)
            # Witnesses are told a fight's first blow: one more than 30 s after the attacker last
            # hurt the victim (`act.rs` `first_blow`).
            time.sleep(max(0.0, 31.0 - (time.monotonic() - last_blow[0])))
            t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
            # The striker turns to where the watcher stands first: with a field it must see its
            # target to strike it (a target it cannot see does not resolve). A graph of its own
            # each time (the same graph again would not start over; a wait is held to 120 s).
            s.graph(behind, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [e[0], e[1]]}}}, {"wait": 0.1}]},
                                     {"do": {"skill": "strike", "target": {"id": eye}}}, {"wait": 60 + next(rounds)}]})
            def struck():
                u = [x for x in s.rows("SELECT * FROM skill_use") if x["at_ms"] >= t0 and x["actor"] == behind and x["skill"] == "strike" and x["outcome"]]
                return u or None
            strikes = s.wait(struck, seconds=30, every=1)
            last_blow[0] = time.monotonic()
            # Short waits from now on, so the next round's graph is taken at once.
            s.graph(behind, {"wait": 1.0 + 0.01 * next(rounds)})
            # Onlookers' lines are folded (`witness_fold_ms`): told when each one's window ends.
            time.sleep(1 + law_value(s, "witness_fold_ms") / 1000)
            uses = [x for x in s.rows("SELECT * FROM skill_use", f"duel-uses-{label}") if x["at_ms"] >= t0]
            guards = [x for x in uses if x["actor"] == eye and x["skill"] in ("block", "dodge")]
            seen = {w: [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {w}", f"duel-exp-{label}-{w}") if r["kind"] == "fight" and r["at_ms"] >= t0] for w in (w_toward, w_away)}
            return strikes, guards, seen

        # With the starting values the one striking from 1 m behind is within the near ring
        # (3 m all round, 2 m in the dark): seen, so the guard goes up.
        strikes, guards, seen = duel("on")
        s.expect("on (near ring 3 m, 2 m dark): a strike from 1 m behind is within the ring, seen, guarded", guards, [x["outcome"] for x in strikes])
        s.expect("on: the onlooker facing the duel witnesses it", seen[w_toward], seen[w_toward][:1])
        s.expect("on: the onlooker facing away does not", not seen[w_away], seen[w_away][:1])
        # A near ring under a strike's reach (a law value): the windup from behind is not seen,
        # no guard, and the blow lands: a backstab.
        set_law(s, "fov_near_m", 0.5)
        set_law(s, "fov_near_dark_m", 0.5)
        keep_behind = places[behind]
        places[behind] = line[2]
        got = probe("on-near", +1)
        s.expect("on (near ring 0.5 m, a law value): 1.5 m behind is not seen", got == {"ahead": True, "behind": False, "close": False}, got)
        places[behind] = keep_behind
        strikes, guards, seen = duel("on-near")
        s.expect("on (near ring 0.5 m): a windup from behind is not seen (no guard)", not guards, guards)
        s.expect("on (near ring 0.5 m): the blow from behind lands", any(x["outcome"].startswith("struck") or "hit" in x["outcome"] for x in strikes), [x["outcome"] for x in strikes])
        set_law(s, "fov_near_m", 3.0)
        set_law(s, "fov_near_dark_m", 2.0)

        set_law(s, "fov_on", False)
        places[behind] = line[2]
        got = probe("off-again", +1)
        s.expect("off again: seen all round, as before", got == {"ahead": True, "behind": True, "close": True}, got)
        strikes, guards, seen = duel("off")
        s.expect("off: the one struck from behind guards, as before", guards, [x["outcome"] for x in strikes])
        s.expect("off: both onlookers witness it, as before", seen[w_toward] and seen[w_away], {k: len(v) for k, v in seen.items()})
    finally:
        set_law(s, "fov_on", False, check=False)
        set_law(s, "fov_near_m", 3.0, check=False)
        set_law(s, "fov_near_dark_m", 2.0, check=False)
        # Off the shared open line: later scenes (doing) count who stands near its west end.
        for k, who in enumerate((eye, ahead, behind, close, w_toward, w_away)):
            s.call("place_at", who, line[0][0] + 60 + 2 * k, line[0][1] + 44, check=False)


def doing(s):
    """What one character perceives another doing, for AI bodies (docs/PERCEPTION.md, "Activity
    derived from the body"): its activity's label, unchanged by the derivation from the body,
    which applies only to a body moving under motion intent (a player's movement keys; no AI
    body steers that way), with a creature target named as O perceives it (first-sight-crowd).
    On an open line an observer O stands at the west end; W1 walks to O (goto), W2 walks in from
    10 m to a spot near O (goto a point), F follows S, S stands by. O's graph thinks (a `think`
    leaf), which writes O's deliberation scene: W1 reads "goto → you", F "follow → a stranger"
    (S, whose name O does not know), W2 its point, S wait, and none of their bodies steers by
    direction (`steer.goal` 3). About a minute: the observer can ask for a deliberation only 45 s
    after it arrives."""
    line = open_line(s)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    obs, w1, w2, f, st = s.people(5)
    born = time.monotonic()
    s.call("place_at", obs, *line[0])
    s.call("place_at", w1, *line[10])
    s.call("place_at", w2, line[10][0], line[10][1] + 1.0)
    s.call("place_at", f, line[9][0], line[9][1] - 1.0)
    s.call("place_at", st, line[4][0], line[4][1] + 1.0)
    # A `think` leaf asks only when the last deliberation is over 45 s old (`brain.rs`: a fresh
    # decision is not second-guessed), and newcomers count from their arrival.
    time.sleep(max(1.5, 47.0 - (time.monotonic() - born)))
    near = list(line[1])
    s.graph(w2, {"seq": [{"do": {"skill": "goto", "target": {"at": [near[0], near[1] + 1.0]}}}, {"wait": 300}]})
    s.graph(f, {"seq": [{"do": {"skill": "follow", "target": {"id": st}}}, {"wait": 300}]})
    s.graph(w1, {"seq": [{"do": {"skill": "goto", "target": {"id": obs}}}, {"wait": 300}]})
    stamp = lambda: next((d["updated_ms"] for d in s.rows(f"SELECT actor, updated_ms FROM deliberation WHERE actor = {obs}")), -1)
    before = stamp()
    s.call("set_behavior", obs, json.dumps({"seq": [{"think": "a look around"}, {"wait": 300}]}))
    row = s.wait(lambda: next((d for d in s.rows(f"SELECT * FROM deliberation WHERE actor = {obs}") if d["updated_ms"] > before), None), 15)
    acts = {a["id"]: a for a in s.rows("SELECT id, skill, label, phase FROM activity", "activities") if a["id"] in (w1, w2, f, st)}
    steer = s.rows("SELECT id, goal FROM steer", "steer")
    scene = json.loads(row["scene"])
    (s.out / f"{s.name}-scene.json").write_text(json.dumps(scene, indent=1, ensure_ascii=False) + "\n")
    seen = {c["id"]: c.get("doing") for c in scene.get("creatures", [])}
    named = {w1: "you", f: "a stranger"}
    want = {i: (a["label"].rsplit(" → ", 1)[0] + " → " + named[i]) if i in named and " → " in a["label"] else a["label"] for i, a in acts.items()}
    s.expect("the scene's doing is each AI body's activity, its creature target named as O perceives it", all(seen.get(i) == want[i] for i in acts if i in seen) and len(seen.keys() & acts.keys()) >= 3, {"seen": seen, "want": want, "labels": {i: a["label"] for i, a in acts.items()}})
    s.expect("a walk to a place reads goto → (x,y)", (seen.get(w2) or "").startswith("goto → ("), seen.get(w2))
    s.expect("a follow of someone O does not know reads follow → a stranger", seen.get(f) == "follow → a stranger", seen.get(f))
    s.expect("standing by reads wait", seen.get(st) == "wait", seen.get(st))
    s.expect("a walk to the observer reads goto → you", seen.get(w1) == "goto → you", {"seen": seen.get(w1), "activity": acts.get(w1)}, fatal=False)
    s.expect("no AI body steers by direction (motion intent)", not [r for r in steer if r["goal"] == 3 and r["id"] in (obs, w1, w2, f, st)], [r for r in steer if r["id"] in (w1, w2, f, st)])


def moves(s):
    """How a creature moves besides its walk is the script's `motion(a)` law: a flight at 1.15
    times the walk (`run: false`; a flight runs by default, at the `run_share` law), turning on the spot at
    6 rad/s. A person walks off (its cruising speed is its walk), then flees a second person
    (1.15 times that, then at a run), then turns to face someone behind it (the body row's turn rate). An installed overlay with a flight of 2 and turning at 3
    shows both changed; the shipped script is installed again at the end."""
    line = open_line(s)
    a, b = s.people(2)
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()

    def body(label):
        return s.rows(f"SELECT * FROM body WHERE id = {a}", label)[0]

    def measure(label):
        s.call("place_at", a, *line[3])
        s.call("place_at", b, *line[0])
        time.sleep(1)
        s.graph(a, {"seq": [{"do": {"skill": "goto", "target": {"at": [line[15][0], line[15][1]]}}}, {"wait": 300}]})
        time.sleep(1.5)
        walk = body(f"{label}-walk")["speed"]
        s.call("place_at", a, *line[3])
        s.graph(a, {"seq": [{"do": {"skill": "flee", "target": {"id": b}, "run": False}}, {"wait": 300}]})
        time.sleep(1.5)
        flee = body(f"{label}-flee")["speed"]
        # A flight runs by default (breath permitting, docs/STAMINA.md): the run's share.
        s.graph(a, {"wait": 300})
        time.sleep(1.0)
        s.call("place_at", a, *line[3])
        s.graph(a, {"seq": [{"do": {"skill": "flee", "target": {"id": b}}}, {"wait": 300}]})
        time.sleep(1.5)
        fled = body(f"{label}-flee-run")["speed"]
        s.graph(a, {"wait": 300})
        time.sleep(2.5)
        h = body(f"{label}-stand")["heading"]
        here = body_at(s, a)
        s.call("place_at", b, here[0] - 3 * math.cos(h), here[1] - 3 * math.sin(h))
        time.sleep(0.5)
        s.graph(a, {"seq": [{"do": {"skill": "face", "target": {"id": b}}}, {"wait": 300}]})
        time.sleep(2)
        turn = abs(body(f"{label}-face")["turn"])
        return {"walk": walk, "flee": flee, "ratio": round(flee / walk, 3) if walk else None, "run_ratio": round(fled / walk, 3) if walk else None, "turn": round(turn, 3)}

    try:
        got = measure("shipped")
        s.expect("shipped law: a flight that does not run is 1.15 times the walk", got["ratio"] and abs(got["ratio"] - 1.15) < 0.02, got)
        share = law_value(s, "run_share")
        s.expect("a flight runs by default, at the run_share law times the walk", got["run_ratio"] and abs(got["run_ratio"] - share) < 0.02, {**got, "run_share": share})
        s.expect("shipped law: turning on the spot at 6 rad/s", abs(got["turn"] - 6.0) < 0.01, got)
        src = shipped.replace("fn motion(a)", "fn base_motion(a)", 1) + "\nfn motion(a) { let m = base_motion(a); m.flee = 2.0; m.turn_rate = 3.0; m }\n"
        s.call("install_script", src)
        got = measure("overlay")
        s.expect("an installed law changes the flight: 2 times the walk", got["ratio"] and abs(got["ratio"] - 2.0) < 0.03, got)
        s.expect("an installed law changes turning: 3 rad/s", abs(got["turn"] - 3.0) < 0.01, got)
    finally:
        s.call("install_script", shipped)


def law_value(s, name):
    """A world law in force: the world's own value (`law_override`, or `world_law` on an older
    module: `living/tools/law_values.py`), else the installed script's `laws()` number."""
    def val(v):
        v = str(v).strip().strip('"')
        return {"true": True, "false": False}[v] if v in ("true", "false") else float(v)
    own = own_laws(s.rows)
    if name in own:
        return val(own[name])
    src = s.rows("SELECT source FROM script WHERE name = 'skills'")[0]["source"]
    # A world's own values block (`world_law_values`, a seed's `laws`) comes before laws().
    m = re.search(r"\b" + name + r": (true|false|[0-9.]+)", src)
    return val(m.group(1))


def body_at(s, actor, now=None, row=None):
    """A body's position now, from its segment (straight-line; turns are short)."""
    b = row or s.rows(f"SELECT x, y, t_ms, vx, vy, next_ms FROM body WHERE id = {actor}")[0]
    now = now or s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    t = max(0, min(now, b["next_ms"]) - b["t_ms"]) / 1000
    return (b["x"] + b["vx"] * t, b["y"] + b["vy"] * t)


def apart(s, a, b):
    """Distance between two bodies at one moment (one query for both and the clock)."""
    rows = s.rows(f"SELECT id, x, y, t_ms, vx, vy, next_ms FROM body WHERE id = {a} OR id = {b}")
    now = max(r["t_ms"] for r in rows)
    now = max(now, s.rows("SELECT last_ms FROM clock")[0]["last_ms"])
    at = {r["id"]: body_at(s, r["id"], now, r) for r in rows}
    return round(math.dist(at[a], at[b]), 2)


def breath_now(v, now):
    """A pool's level now from the vitals row (living_rules::pools::level): `stamina` anchored at
    `at_ms`, changing by `stamina_rate` a second from `max(at_ms, stamina_from_ms)`."""
    def level(pool):
        start = max(v["at_ms"], v[pool + "_from_ms"])
        return max(0.0, min(v[pool] + v[pool + "_rate"] * max(0, now - start) / 1000, v[pool + "_max"]))
    return level("stamina"), level("focus")


def stamina(s):
    """Breath and focus (docs/STAMINA.md) through the authority, for graph-driven bodies, with the
    shipped laws and world laws changed on the running world (`set_world_law`). A person's run is
    the `run_share` law times its walk and drains breath (the vitals row's rate, written once when the run starts);
    when breath runs out the body walks (the row says the refill starts a second later) and runs
    again at 30; a body standing refills with no row written; a dodge takes 20 breath and no
    tiredness worth the name; too little breath refuses it ("out of breath"); fire takes mana and
    the fourth bolt in 12 s is refused ("not enough mana"); a held guard drains 4 a second and
    drops; tiredness caps breath (75 at energy 17.5); a wolf charges at 1.5 times its walk and a
    deer flees at a run; `walk_base` changes the walk."""
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    law = lambda name, value: s.call("set_world_law", name, json.dumps(value))
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    line = open_line(s, length=64)
    a, b = s.people(2)
    s.call("place_at", b, line[0][0], line[0][1] + 30)
    try:
        # The walk: the body's cruising speed walking to the far end, then at a run.
        s.call("place_at", a, *line[0])
        time.sleep(0.5)
        s.graph(a, {"seq": [{"do": {"skill": "goto", "target": {"at": list(line[-1])}}}, {"wait": 300}]})
        time.sleep(1.0)
        walk = s.rows(f"SELECT speed FROM body WHERE id = {a}", "walk")[0]["speed"]
        s.graph(a, {"wait": 300})
        time.sleep(4)
        # A drain that empties in about 7 s instead of 25 (a world law changed on the running
        # world), so the 64 m line holds a run to empty, its walk and a second run of about 2 s
        # even for a fast runner (genes: 5.5 m/s at run 1.65); at 10 one reached the line's end
        # 0.45 s into the second run and the sampled rows missed its drain.
        law("stamina_run", 14.0)
        s.call("place_at", a, *line[0])
        time.sleep(3)
        v0 = s.vitals(a, "before-run")
        s.expect("a body standing has its breath full and no drain", abs(breath_now(v0, now())[0] - v0["stamina_max"]) < 0.5 and v0["stamina_rate"] >= 0, v0)
        s.graph(a, {"seq": [{"do": {"skill": "goto", "target": {"at": list(line[-1])}, "run": True}}, {"wait": 300}]})
        samples = []
        end = time.monotonic() + 20
        while time.monotonic() < end:
            rows = s.rows(f"SELECT * FROM body WHERE id = {a}")
            v = s.vitals(a)
            samples.append({"t": now(), "speed": rows[0]["speed"], "vx": rows[0]["vx"], "vy": rows[0]["vy"], "running": rows[0]["running"], "vitals": v})
            if rows[0]["vx"] == 0 and rows[0]["vy"] == 0 and len(samples) > 5:
                break
            time.sleep(0.25)
        (s.out / f"{s.name}-run-samples.json").write_text(json.dumps(samples, indent=1) + "\n")
        speeds = [x["speed"] for x in samples]
        run = max(speeds)
        share = law_value(s, "run_share")
        s.expect("a person runs the run_share law times its walk", walk and abs(run / walk - share) < 0.02, {"walk": walk, "run": run, "run_share": share})
        draining = [x for x in samples if x["vitals"]["stamina_rate"] < 0]
        s.expect("the run drains breath at the law's rate, from the row's anchor", draining and all(abs(x["vitals"]["stamina_rate"] + 14.0) < 1e-3 and x["vitals"]["stamina_from_ms"] == x["vitals"]["at_ms"] for x in draining), draining[:1])
        winded = [i for i, x in enumerate(samples) if i and samples[i - 1]["speed"] > walk * 1.5 and abs(x["speed"] - walk) < 0.05]
        s.expect("out of breath, the run becomes a walk", winded, speeds)
        w = samples[winded[0]]["vitals"]
        s.expect("the row says breath comes back a second after it ran out, at 25 a second", abs(w["stamina"]) < 0.5 and abs(w["stamina_rate"] - 25.0) < 1e-3 and 0 < w["stamina_from_ms"] - w["at_ms"] <= 1000, w)
        # Timed by the rows themselves (the samples come about a second apart): the drain starts
        # again, from 30, 2.2 s after the row said breath ran out.
        resumed = [x["vitals"] for i, x in enumerate(samples) if i > winded[0] and x["vitals"]["stamina_rate"] < 0]
        again = [i for i, x in enumerate(samples) if i > winded[0] and x["speed"] > walk * 1.5]
        s.expect("it runs again once it has 30 breath back, 2.2 s after it ran out", resumed and again and abs(resumed[0]["stamina"] - 30.0) < 0.6 and 2100 <= resumed[0]["at_ms"] - w["at_ms"] <= 2400,
                 {"winded_row": w["at_ms"], "resumed_row": resumed[0] if resumed else None, "running_again_sample": samples[again[0]]["t"] if again else None})
        # `body.running` (what a client draws): true at the run's speed, false walking out of breath.
        fast = [x for x in samples if x["speed"] > walk * 1.5 and (x["vx"] or x["vy"])]
        slow = [x for x in samples if abs(x["speed"] - walk) < 0.05 and (x["vx"] or x["vy"])]
        s.expect("body.running says running at a run and walking out of breath", fast and slow and all(x["running"] for x in fast) and not any(x["running"] for x in slow),
                 {"running_at_run": [x["running"] for x in fast], "running_walking": [x["running"] for x in slow]})
        writes = sorted({x["vitals"]["at_ms"] for x in samples})
        s.expect("the row is written at the run's edges only, not every tick", len(writes) <= 8, writes)
        s.wait(lambda: s.rows(f"SELECT vx, vy FROM body WHERE id = {a}")[0]["vx"] == 0, seconds=20)
        law("stamina_run", 4.0)
        time.sleep(1.5)
        # Refill without writes: the row stays as it is while breath comes back.
        r0 = s.vitals(a, "refill-0")
        time.sleep(3)
        r1 = s.vitals(a, "refill-1")
        s.expect("standing, breath comes back with no row written", r0 == r1 and breath_now(r1, now())[0] > breath_now(r0, r0["at_ms"])[0] - 0.01 and r1["stamina_rate"] > 0, {"row": r1, "now": breath_now(r1, now())})
        e_spent = v0["energy"] - s.needs(a, "after-run")["energy"]
        s.expect("breath spent tires a little (0.02 a point), not by itself much", 0.5 < e_spent < 6.0, {"energy_spent": e_spent})
        # A dodge: 20 breath, its refill a second after.
        time.sleep(5)
        n0 = s.needs(a, "before-dodge")
        s.graph(a, {"seq": [{"do": "dodge"}, {"wait": 300}]})
        d = s.wait(lambda: next((v for v in [s.vitals(a)] if v["stamina_rate"] > 0 and v["stamina"] < v["stamina_max"] - 10), None), seconds=10, every=0.2)
        s.expect("a dodge takes 20 breath; it comes back from a second later", abs(d["stamina_max"] - d["stamina"] - 20.0) < 0.6 and 0 < d["stamina_from_ms"] - d["at_ms"] <= 1000, d)
        n1 = s.needs(a, "after-dodge")
        s.expect("a dodge costs no tiredness but its spillover", n0["energy"] - n1["energy"] < 0.6, {"before": n0["energy"], "after": n1["energy"]})
        # Too little breath: a world where breath holds 15 refuses a dodge (20), not a jump (10).
        law("stamina_max", 15.0)
        c, = s.people(1)
        cv = s.vitals(c, "small-breath")
        s.expect("a body comes into the world with its breath at the law's cap", abs(cv["stamina"] - 15.0) < 0.01 and cv["stamina_max"] == 15.0, cv)
        t0 = now()
        s.graph(c, {"seq": [{"do": "dodge"}, {"wait": 300}]})
        s.wait(lambda: s.told(c, "out of breath", kind="own") or s.told(c, "out of breath"), seconds=10)
        told = [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {c}", "refused") if "out of breath" in r["text"] and r["at_ms"] >= t0]
        s.expect("too little breath refuses a dodge: out of breath", told, told[:2])
        s.graph(c, {"seq": [{"do": "jump"}, {"wait": 300}]})
        j = s.wait(lambda: next((v for v in [s.vitals(c)] if v["stamina"] < 14.0), None), seconds=10, every=0.2)
        s.expect("a jump with enough breath goes, taking 10", abs(j["stamina"] - 5.0) < 0.6, j)
        law("stamina_max", 100.0)
        # Tiredness caps breath: a body come into the world at energy 17.5 has 75.
        law("spawn_energy", 17.5)
        t, = s.people(1)
        tv = s.vitals(t, "tired-breath")
        s.expect("tiredness caps breath: 75 at energy 17.5", abs(tv["stamina_max"] - 75.0) < 0.6 and abs(tv["stamina"] - tv["stamina_max"]) < 0.01, tv)
        law("spawn_energy", 85.0)
        # Fire takes mana: three bolts from full, a fourth if 4 s of refill came back in time (30
        # each, 3 a second from 2 s after each), then refused.
        s.call("grant_know_how", a, "fire_bolt")
        aim = [line[-1][0], line[-1][1] + 6]
        t0 = now()
        s.graph(a, {"seq": [{"do": {"skill": "firebolt", "target": {"at": aim}}}, {"wait": 4.2}, {"do": {"skill": "firebolt", "target": {"at": aim}}}, {"wait": 4.2},
                            {"do": {"skill": "firebolt", "target": {"at": aim}}}, {"wait": 4.2}, {"do": {"skill": "firebolt", "target": {"at": aim}}}, {"wait": 4.2},
                            {"do": {"skill": "firebolt", "target": {"at": aim}}}, {"wait": 300}]})
        s.wait(lambda: [r for r in s.rows(f"SELECT text, at_ms FROM experience WHERE observer = {a}") if "not enough mana" in r["text"] and r["at_ms"] >= t0], seconds=35)
        bolts = [u for u in s.rows(f"SELECT * FROM skill_use WHERE actor = {a}", "bolts") if u["skill"] == "firebolt" and u["at_ms"] >= t0 and u["accepted_ms"] > 0]
        fv = s.vitals(a, "after-bolts")
        s.expect("three or four fire bolts from full, then refused: not enough mana", len(bolts) in (3, 4), [(u["at_ms"], u["outcome"]) for u in bolts])
        s.expect("the bolts took mana, not breath or tiredness", fv["focus"] < 30.0 and fv["focus_rate"] == 3.0, fv)
        # A held guard: 4 breath a second while up, 5 at the release, then the refill.
        time.sleep(6)
        s.graph(a, {"seq": [{"do": {"skill": "block", "qty": 3000}}, {"wait": 300}]})
        g = s.wait(lambda: next((v for v in [s.vitals(a)] if v["stamina_rate"] < 0), None), seconds=5, every=0.1)
        s.expect("a held guard drains 4 breath a second", abs(g["stamina_rate"] + 4.0) < 1e-3, g)
        e = s.wait(lambda: next((v for v in [s.vitals(a)] if v["stamina_rate"] > 0 and v["stamina_from_ms"] > g["at_ms"]), None), seconds=8, every=0.2)
        s.expect("the guard drops and breath comes back after the delay: 3 s held, 12 + 5 taken", abs(e["stamina_max"] - e["stamina"] - 17.0) < 1.5 and 0 < e["stamina_from_ms"] - e["at_ms"] <= 1000, e)
        # The narrow walk law: a setting of 3.0 walks 3.0 / 2.6 as fast.
        law("walk_base", 3.0)
        s.call("place_at", a, *line[0])
        time.sleep(0.5)
        s.graph(a, {"seq": [{"do": {"skill": "goto", "target": {"at": list(line[-1])}}}, {"wait": 300}]})
        time.sleep(1.0)
        faster = s.rows(f"SELECT speed FROM body WHERE id = {a}", "walk-3")[0]["speed"]
        s.expect("walk_base 3.0 walks 3.0 / 2.6 as fast, through the same move_speed", abs(faster / walk - 3.0 / 2.6) < 0.02, {"walk": walk, "walk_3": faster})
        law("walk_base", 2.6)
        # Animals: a wolf charges at a run (1.5 times its walk), a deer flees at a run.
        wolf = next((c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'wolf' AND alive = true")), None)
        deer = next((c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'deer' AND alive = true")), None)
        if wolf and deer:
            s.graph(wolf, {"wait": 300})
            s.graph(deer, {"wait": 300})
            s.call("place_at", wolf, *line[0])
            s.call("place_at", deer, *line[-1])
            time.sleep(1)
            s.graph(wolf, {"seq": [{"do": {"skill": "goto", "target": {"at": list(line[-1])}}}, {"wait": 300}]})
            time.sleep(1)
            wolf_walk = s.rows(f"SELECT speed FROM body WHERE id = {wolf}")[0]["speed"]
            s.call("place_at", wolf, *line[0])
            s.graph(wolf, {"seq": [{"do": {"skill": "attack", "target": {"id": deer}}}, {"wait": 300}]})
            time.sleep(1)
            charge = s.rows(f"SELECT speed FROM body WHERE id = {wolf}", "wolf-charge")[0]["speed"]
            s.expect("a wolf charges at a run: 1.5 times its walk", wolf_walk and abs(charge / wolf_walk - 1.5) < 0.03, {"walk": wolf_walk, "charge": charge})
            s.graph(wolf, {"wait": 300})
            s.call("place_at", wolf, line[-1][0] - 5, line[-1][1])
            s.call("place_at", deer, *line[-1])
            time.sleep(0.5)
            s.graph(deer, {"seq": [{"do": {"skill": "flee", "target": {"id": wolf}}}, {"wait": 300}]})
            time.sleep(1)
            fled = s.rows(f"SELECT speed FROM body WHERE id = {deer}", "deer-flight")[0]["speed"]
            s.expect("a deer flees at a run (1.5 times a deer's walk of 3.7, by its genes)", 3.7 * 1.5 * 0.7 < fled < 3.7 * 1.5 * 1.3, fled)
        else:
            s.expect("the world has a wolf and a deer for the animals' run", False, {"wolf": wolf, "deer": deer}, fatal=False)
    finally:
        for name, value in (("stamina_run", 4.0), ("stamina_max", 100.0), ("spawn_energy", 85.0), ("walk_base", 2.6)):
            law(name, value)


def fights(s):
    """How long a fight between equals lasts under the world's laws (health, damage, breath and
    the run): graph-driven 1v1s, the same graphs on any module (docs/STAMINA.md, "Fight length").
    Each side strikes the other (a wolf attacks) and flees below 20% of its health; in `pp-dodge`
    and `pw` a person also dodges a blow it sees coming, at 0.15 a look of its graph (about half
    the windups: a graph that dodged every one was never hit). `pp-trade` trades blows, no dodge.
    A fight runs from the first blow to a death or a flight (the first `flee`), or `FIGHT_S` (90)
    seconds; after a flight the scene watches 20 s more: caught (hurt again or killed) or clear
    (12 m off). `fights-results.json`: per fight its type, length, blows made and landed by each
    side, dodges, how it ended, and the flight's outcome. `FIGHTS` (5) of each type."""
    import statistics, collections
    n = int(os.environ.get("FIGHTS", "5"))
    limit = float(os.environ.get("FIGHT_S", "90"))
    line = open_line(s, length=16)
    out = []

    def graph(other, flee_below, melee="strike", dodge=True):
        return {"first": [
            {"if": {"cond": {"all": [{"hurt_within": 30}, {"health": {"below": flee_below}}]}, "then": {"do": {"skill": "flee", "target": {"id": other}}}}}]
            + ([{"if": {"cond": {"all": [{"threatened": True}, {"chance": 0.15}]}, "then": {"do": "dodge"}}}] if dodge else [])
            + [{"do": {"skill": melee, "target": {"id": other}}}]}

    def fight(kind, a, b, melee_b, dodge=True):
        va, vb = s.vitals(a), s.vitals(b)
        s.call("place_at", a, *line[6])
        s.call("place_at", b, *line[8])
        time.sleep(1.0)
        t_start = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        s.graph(a, graph(b, 0.2 * va["max_hp"], dodge=dodge))
        s.graph(b, graph(a, 0.2 * vb["max_hp"], melee_b, dodge=dodge and melee_b == "strike"))
        first, end, how, fled, fled_at, flight = None, None, "timeout", None, None, None
        seen_uses, trail = {}, []
        t0 = time.monotonic()
        while time.monotonic() - t0 < limit + 40:
            now = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
            alive = {c["id"]: c["alive"] for c in s.rows(f"SELECT id, alive FROM character WHERE id = {a} OR id = {b}")}
            hp = {v["id"]: round(v["hp"] + v["hp_rate"] * max(0, now - v["at_ms"]) / 60000, 1) for v in s.rows(f"SELECT id, hp, hp_rate, at_ms FROM vitals WHERE id = {a} OR id = {b}")}
            d = apart(s, a, b) if all(alive.values()) else None
            acts = {x["id"]: x["skill"] for x in s.rows(f"SELECT id, skill FROM activity WHERE id = {a} OR id = {b}")}
            trail.append({"t": now, "hp": hp, "d": d, "acts": acts})
            for u in s.rows(f"SELECT * FROM skill_use WHERE actor = {a} OR actor = {b}"):
                if u["at_ms"] >= t_start:
                    seen_uses[u["id"]] = u
            if first is None:
                used = [u["accepted_ms"] for u in seen_uses.values() if u["accepted_ms"] and u["skill"] in ("strike", "attack", "dodge")]
                first = min(used) if used else None
            dead = [x for x in (a, b) if not alive.get(x)]
            if fled is None:
                if dead:
                    end, how = now, "death"
                    break
                runner = next((x for x in (a, b) if acts.get(x) == "flee"), None)
                if runner:
                    fled, fled_at, end, how = runner, now, now, "flight"
                    fled_hp = hp.get(runner)
                elif first and now - first > limit * 1000:
                    end = now
                    break
            else:
                # After a flight: caught (hurt again, or dead) or clear.
                if dead or hp.get(fled, 0) < fled_hp - 2:
                    flight = "caught" + (" and killed" if dead else "")
                    break
                if d is not None and d > 12:
                    flight = "clear"
                    break
                if now - fled_at > 20000:
                    flight = "neither in 20 s"
                    break
            time.sleep(0.3)
        for x in (a, b):
            s.graph(x, {"wait": 300})
        time.sleep(1.0)
        for u in s.rows(f"SELECT * FROM skill_use WHERE actor = {a} OR actor = {b}"):
            if u["at_ms"] >= t_start:
                seen_uses[u["id"]] = u
        uses = [u for u in seen_uses.values() if u["at_ms"] <= (end or 1e18)]
        blows = lambda who: [u for u in uses if u["actor"] == who and u["skill"] in ("strike", "attack") and u["accepted_ms"]]
        landed = lambda who: [u for u in blows(who) if u["outcome"].startswith("hit") or "killed" in u["outcome"]]
        r = {"type": kind, "a": a, "b": b, "seconds": round((end - first) / 1000, 1) if first and end else None,
             "ended": how + ({a: " of A", b: " of B"}.get(fled, "") if how == "flight" else ""), "flight": flight,
             "blows": [len(blows(a)), len(blows(b))], "landed": [len(landed(a)), len(landed(b))],
             "dodges": len([u for u in uses if u["skill"] == "dodge" and u["accepted_ms"]]),
             "exchanges": len(blows(a)) + len(blows(b)), "refused": [u["outcome"] for u in uses if not u["accepted_ms"] and u["outcome"]][:6],
             "hp_end": trail[-1]["hp"] if trail else None, "max_hp": [va["max_hp"], vb["max_hp"]]}
        print(json.dumps(r), flush=True)
        out.append(r)
        (s.out / f"{s.name}-trail-{kind}-{a}-{b}.json").write_text(json.dumps(trail) + "\n")

    types = os.environ.get("FIGHT_TYPES", "pp-dodge,pp-trade,pw").split(",")
    for k in range(n if "pp-dodge" in types else 0):
        a, b = s.people(2)
        fight("pp-dodge", a, b, "strike")
    for k in range(n if "pp-trade" in types else 0):
        a, b = s.people(2)
        fight("pp-trade", a, b, "strike", dodge=False)
    wolves = [] if "pw" not in types else [c["id"] for c in s.rows("SELECT id, stage FROM character WHERE kind = 'wolf' AND alive = true") if c["stage"] >= 2]
    for k in range(min(n, len(wolves))):
        p, = s.people(1)
        # A bold wolf (as a seed's hostile pack is), so it attacks a healthy adult, not only back.
        s.call("set_background", wolves[k], json.dumps({"pack": "verify fights", "bold": True}, separators=(",", ":")))
        fight("pw", p, wolves[k], "attack")
    (s.out / f"{s.name}-results.json").write_text(json.dumps(out, indent=1) + "\n")
    for kind in ("pp-dodge", "pp-trade", "pw"):
        f = [r for r in out if r["type"] == kind and r["seconds"] is not None]
        if f:
            secs = sorted(r["seconds"] for r in f)
            print(f"{kind}: {len(f)} fights, median {statistics.median(secs)} s (range {secs[0]}-{secs[-1]}), exchanges median {statistics.median(r['exchanges'] for r in f)}, "
                  f"ends {dict(collections.Counter(r['ended'] for r in f))}, flights {dict(collections.Counter(r['flight'] for r in f if r['flight']))}", flush=True)
    s.expect("the fights happened", any(r["seconds"] for r in out), [r["seconds"] for r in out])


def chase(s):
    """A pursuer goes for a person 5 m away who goes off along an open 64 m line, running (`goto`
    with `run: true`, while breath lasts, then walking) or walking; a chase ends when the prey
    reaches the line's end (`prey_away_s`: it never turns back into the pursuer) or at `CHASE_S`:
    a bold wolf (`attack`, charging at a run by its `motion` law) and, with `PURSUERS` naming it,
    a person (`attack` with `run: true`). Per chase: `caught_s`, when the gap is first down to the
    pursuer's catch distance (its attack's reach and its lunge: a wolf 3.2 m, a person 2 m), and
    `blow_s`, when its first blow starts (its `skill_use` row: within reach of a moving target),
    with whether the prey was still moving then; or neither before the line's end. `CHASES` (4) of
    each, `PURSUERS` (`wolf`; `wolf,person` for both), `MODES` (`run,walk`); a wolf is used once
    (a world has about a dozen grown); `chase-chases.json`. The runner and the
    wolf go at their `motion` laws (`run_share`, `wolf_run`): set them with `set_world_law` to
    measure another pairing."""
    import statistics
    n = int(os.environ.get("CHASES", "4"))
    limit = float(os.environ.get("CHASE_S", "30"))
    pursuers = [x.strip() for x in os.environ.get("PURSUERS", "wolf").split(",") if x.strip()]
    modes = [x.strip() for x in os.environ.get("MODES", "run,walk").split(",") if x.strip()]
    line = open_line(s, length=64)
    wolves = [c["id"] for c in s.rows("SELECT id, stage FROM character WHERE kind = 'wolf' AND alive = true") if c["stage"] >= 2]
    clock = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    out = []
    used = set()

    def fresh_wolf():
        """A grown wolf not used yet in this scene, unhurt and with full breath (a wolf that has
        just chased is winded and tired: `fights`' "wolves are reused")."""
        alive = {c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'wolf' AND alive = true")}
        for w in wolves:
            if w in used or w not in alive:
                continue
            v = s.vitals(w)
            if v["hp"] >= v["max_hp"] - 1e-3 and v["stamina"] >= v["stamina_max"] - 1e-3:
                used.add(w)
                return w
        return None

    for who in pursuers:
        catch = 3.2 if who == "wolf" else 2.0
        for mode in modes:
            for k in range(n):
                if who == "wolf":
                    w = fresh_wolf()
                    if w is None:
                        print(f"no fresh wolf left for {who} vs {mode} #{k}", flush=True)
                        continue
                    s.call("set_background", w, json.dumps({"pack": "verify chase", "bold": True}, separators=(",", ":")))
                    p, = s.people(1)
                else:
                    w, p = s.people(2)
                s.graph(w, {"wait": 300})
                s.call("place_at", p, *line[8])
                s.call("place_at", w, *line[3])
                time.sleep(1.0)
                # The pursuer first: at night (6 m sight) prey already off would be out of sight.
                s.graph(w, {"do": {"skill": "attack", "target": {"id": p}, **({"run": True} if who == "person" else {})}})
                s.graph(p, {"seq": [{"do": {"skill": "goto", "target": {"at": list(line[63])}, "run": mode == "run"}}, {"wait": 300}]})
                t0 = clock()
                hour = round(world_hour(s)[0], 1)
                caught, blow, d, speeds, gaps, prey_moving, away = None, None, None, [], [], None, None
                while True:
                    now = clock()
                    b = {r["id"]: r for r in s.rows(f"SELECT id, vx, vy FROM body WHERE id = {p} OR id = {w}")}
                    speeds.append({x: round(math.hypot(b[x]["vx"], b[x]["vy"]), 2) for x in b})
                    d = apart(s, p, w)
                    gaps.append((now - t0, d))
                    if caught is None and d <= catch:
                        caught = round((now - t0) / 1000, 1)
                    uses = [u for u in s.rows(f"SELECT skill, at_ms FROM skill_use WHERE actor = {w}") if u["skill"] == "attack" and u["at_ms"] >= t0]
                    if uses:
                        blow = round((min(u["at_ms"] for u in uses) - t0) / 1000, 1)
                        prey_moving = speeds[-1].get(p, 0) > 0.3
                        break
                    if body_at(s, p, now)[0] >= line[62][0]:
                        away = round((now - t0) / 1000, 1)
                        break
                    if now - t0 > limit * 1000:
                        break
                    time.sleep(0.15)
                s.graph(p, {"wait": 300})
                s.graph(w, {"wait": 300})
                s.call("place_at", w, *line[0])
                s.call("place_at", p, line[20][0], line[20][1] + 1)
                moving = lambda x: [sp[x] for sp in speeds if sp.get(x, 0) > 0.3]
                med = lambda v: round(statistics.median(v), 2) if v else 0
                late = [g for t, g in gaps if t > 3000]
                r = {"pursuer": who, "mode": mode, "person": p, "chaser": w, "caught_s": caught, "blow_s": blow, "prey_moving_at_blow": prey_moving, "prey_away_s": away, "hour": hour,
                     "gap_end": d, "gap_min_after_3s": min(late) if late else None,
                     "person_speed_med": med(moving(p)), "chaser_speed_med": med(moving(w))}
                print(json.dumps(r), flush=True)
                out.append(r)
                time.sleep(3)
    (s.out / f"{s.name}-chases.json").write_text(json.dumps(out, indent=1) + "\n")
    for who in pursuers:
        for mode in modes:
            rs = [r for r in out if r["pursuer"] == who and r["mode"] == mode]
            for key in ("caught_s", "blow_s"):
                got = sorted(r[key] for r in rs if r[key] is not None)
                print(f"{who} vs {mode}: {key} {len(got)} of {len(rs)}, median {round(statistics.median(got), 1) if got else None} s, range {got[:1] + got[-1:]}", flush=True)
    s.expect("the chases happened", out, len(out))

def flee(s):
    """A deer flees a wolf 6 tiles off: it runs away from the wolf (the distance only grows)
    until it is `flee_clear` (9) tiles farther than it began. Before 2026-11-10 the goal ran
    from a point 9 tiles beyond the deer, so the deer ran at the wolf. Needs a world with deer
    and wolves (`--seed stage1-acts`)."""
    for c in s.rows("SELECT id, alive FROM character"):
        if c["alive"]:
            s.graph(c["id"], {"wait": 300})
    deer = [c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'deer' AND alive = true")]
    wolf = next(c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'wolf' AND alive = true"))
    s.expect("world has deer and a wolf", bool(deer) and bool(wolf), {"deer": deer[:4], "wolf": wolf})
    track, start = [], None
    for d in deer[:6]:
        here = body_at(s, d)
        s.call("place_at", wolf, here[0] + 6.0, here[1])
        time.sleep(0.5)
        w = body_at(s, wolf)
        start = math.dist(body_at(s, d), w)
        if not 4.5 <= start <= 7.5:
            continue
        # Flight is real-time behaviour: a graph runs it (a one-off act may not).
        s.graph(d, {"seq": [{"do": {"skill": "flee", "target": {"id": wolf}}}, {"wait": 300}]})
        t0 = time.monotonic()
        track, seen, goal = [], False, None
        while time.monotonic() - t0 < 15:
            track.append(apart(s, d, wolf))
            act = s.rows(f"SELECT skill FROM activity WHERE id = {d}")
            fleeing = any(r["skill"] == "flee" for r in act)
            if fleeing and goal is None:
                goal = s.rows(f"SELECT goal, target, gx, gy, keep FROM steer WHERE id = {d}", "steer")[0]
            seen = seen or fleeing
            if seen and not fleeing:
                break
        track.append(apart(s, d, wolf))
        if goal is not None:
            break
        # Never started: nowhere to run from here (told "cornered"); try another deer.
        s.graph(d, {"wait": 300})
    (s.out / f"{s.name}-track.json").write_text(json.dumps({"deer": d, "wolf": wolf, "start": start, "track": track}, indent=2) + "\n")
    s.rows(f"SELECT * FROM experience WHERE observer = {d}", "deer-feedback")
    s.expect("the flight steers away from the wolf itself", goal and goal["goal"] == 4 and goal["target"] == wolf, goal)
    falls = [(a, b) for a, b in zip(track, track[1:]) if b < a - 0.3]
    s.expect("the distance to the wolf never falls while fleeing", track and not falls, {"start": start, "track": track, "falls": falls})
    s.expect("the flight ends about flee_clear farther than it began", track and track[-1] >= start + 7.0, {"start": start, "end": track[-1] if track else None})



def wall_spots(s, n=4):
    """Points where a flight straight away from a threat runs into an inside corner within a
    few metres: walkable, the way `d` blocked within 3.5 m and the way 45° round from it within
    4.5 m, while a way 90° round has 9 m of open ground and 6 m behind (where the threat stands)
    is open. Up to `n`, at least 30 m apart: (point, way)."""
    W, H, walk = tile_grid(s)

    def run(x, y, h, m):
        c, sn = math.cos(h), math.sin(h)
        k = 0.25
        while k <= m:
            if not (walk(x + c * k, y + sn * k) and walk(x + c * (k + 0.25), y + sn * (k + 0.25))):
                return k - 0.25
            k += 0.25
        return m

    out = []
    for y in range(12, H - 12, 2):
        for x in range(12, W - 12, 2):
            if any(math.dist((x, y), q) < 30 for q, _ in out):
                continue
            px, py = x + 0.5, y + 0.5
            if not walk(px, py):
                continue
            for k in range(8):
                d = k * math.pi / 4
                for turn in (math.pi / 4, -math.pi / 4):
                    if run(px, py, d, 4.0) <= 3.5 and run(px, py, d + turn, 5.0) <= 4.5 and run(px, py, d - 2 * turn, 9.0) >= 9.0 and run(px, py, d + math.pi, 6.5) >= 6.5:
                        out.append(((px, py), d))
                        break
                if out and out[-1][0] == (px, py):
                    break
            if len(out) >= n:
                return out
    return out


def flee_wall(s):
    """A person flees another into an inside corner (the way straight away blocked within
    3.5 m, the way 45° round it too) with an open side, first from a threat standing still, then
    from one walking after it (`goto` the fleer): the flight takes the open side
    (`steer::flee_way`) and gets clear, never "cornered" and never closing on the
    threat by more than a stride. Default seed (the map's edge, water and town walls)."""
    for c in s.rows("SELECT id, alive FROM character"):
        if c["alive"]:
            s.graph(c["id"], {"wait": 300})
    people = [c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'person' AND alive = true")]
    spots = wall_spots(s)
    W, H, _ = tile_grid(s)
    opaque = set()
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        opaque.update((cx * 16 + k % 16, cy * 16 + k // 16) for k, t in enumerate(data) if t in (4, 7))

    def in_sight(a, b):
        n = max(1, int(math.dist(a, b) * 4))
        return math.dist(a, b) <= 11.0 and not any((int(a[0] + (b[0] - a[0]) * i / n), int(a[1] + (b[1] - a[1]) * i / n)) in opaque for i in range(n + 1))
    s.expect("the map has inside corners with an open side", len(spots) >= 2, {"spots": spots})
    s.expect("two people for each corner", len(people) >= 2 * len(spots), {"people": len(people)})
    results = []
    flights = [(i, spot, mode) for mode in ("still", "chasing") for i, spot in enumerate(spots)]
    for i, ((px, py), d), mode in flights:
        f, t = people[2 * i], people[2 * i + 1]
        s.graph(t, {"wait": 300})
        s.call("place_at", f, px, py)
        s.call("place_at", t, px - 5.0 * math.cos(d), py - 5.0 * math.sin(d))
        time.sleep(0.6)
        start = apart(s, f, t)
        began = body_at(s, t)
        since = max([r["id"] for r in s.rows(f"SELECT id FROM experience WHERE observer = {f}")] or [0])
        s.graph(f, {"seq": [{"do": {"skill": "flee", "target": {"id": t}}}, {"wait": 300}]})
        if mode == "chasing":
            # The threat walks after the fleer (held by sight: out of sight, to where it saw it).
            s.graph(t, {"seq": [{"do": {"skill": "goto", "target": {"id": f}}}, {"wait": 300}]})
        t0 = time.monotonic()
        track, seen, goal, steps = [], False, None, []
        # Distances while the flight is under way (a chaser closes in again once it stops).
        while time.monotonic() - t0 < 15:
            gap = apart(s, f, t)
            fleeing = any(r["skill"] == "flee" for r in s.rows(f"SELECT skill FROM activity WHERE id = {f}"))
            if fleeing and goal is None:
                goal = s.rows(f"SELECT goal, target, gx, gy, keep FROM steer WHERE id = {f}", "steer")[0]
            seen = seen or fleeing
            if seen and not fleeing:
                break
            track.append(gap)
            steps.append((body_at(s, f), body_at(s, t)))
            time.sleep(0.3)
        track = track or [apart(s, f, t)]
        # A plan step's failure is told at the graph's next evaluation.
        time.sleep(1.5)
        told = [r["text"] for r in s.rows(f"SELECT id, text FROM experience WHERE observer = {f}") if r["id"] > since]
        cornered = any("cornered" in x for x in told)
        seen_at_end = in_sight(body_at(s, f), body_at(s, t))
        # Where the flight took it, from where the threat stood when it began (the samples are
        # sparse on a loaded server, and a chaser closes in again once the flight stops).
        got = round(math.dist(body_at(s, f), began), 2)
        # The fleer's own move between two samples, held against where the threat stood at the first:
        # a chaser walking after it closes the gap by its own walk (about a metre at an inside
        # corner, where the flight must go sideways), which sparse samples on a loaded server read as
        # one fall (gate-1123054454-95edfc: 5.5 -> 4.47 m in one of 17 samples, against 23-26 elsewhere).
        falls = [(round(math.dist(f0, th), 2), round(math.dist(f1, th), 2)) for (f0, th), (f1, _) in zip(steps, steps[1:])
                 if math.dist(f1, th) < math.dist(f0, th) - 1.0]
        results.append({"mode": mode, "spot": [px, py], "way": round(d, 3), "fleer": f, "threat": t, "start": start, "end": max(track), "got": got, "cornered": cornered, "seen_at_end": seen_at_end, "falls": falls, "goal": goal, "told": told[-4:], "track": track,
                        "steps": [[[round(v, 2) for v in a], [round(v, 2) for v in b]] for a, b in steps]})
        s.graph(f, {"wait": 300})
        s.graph(t, {"wait": 300})
    (s.out / f"{s.name}-flights.json").write_text(json.dumps(results, indent=2) + "\n")
    for mode in ("still", "chasing"):
        print(f"{mode}: " + "; ".join(f"{r['spot']} {r['start']} -> {r['got']}{' cornered' if r['cornered'] else ''}" for r in results if r["mode"] == mode))
    s.expect("no flight is cornered, from a threat standing or walking after it", all(not r["cornered"] for r in results), [(r["mode"], r["spot"], r["told"]) for r in results if r["cornered"]])
    # A flight ends `flee_clear` (9 m) farther from the threat, or from where it last saw it.
    s.expect("every flight gets clear: it stops at least 6 m farther from where the threat began", all(r["got"] >= r["start"] + 6.0 for r in results), [(r["mode"], r["spot"], r["start"], r["got"]) for r in results])
    s.expect("no flight closes on the threat by more than a stride", all(not r["falls"] for r in results), [(r["spot"], r["falls"]) for r in results if r["falls"]])


def opaque_tiles(s):
    """The tiles that hide what is behind them (rock and walls, `Terrain::opaque`)."""
    out = set()
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        out.update((cx * 16 + k % 16, cy * 16 + k // 16) for k, t in enumerate(data) if t in (4, 7))
    return out


def hidden_spots(s, n=2):
    """Setups for a pursuit that loses its target behind a wall: `a` (the pursuer) and `b` 6 m
    off with a clear line between them, and `c` 9–13 m from `a`, walkable, with a wall or rock on
    the lines from both `a` and `b` (so the target, moved there, is out of sight from where it was
    last seen too) and at least 6 m from `b`. Up to `n`, 40 m apart."""
    W, H, walk = tile_grid(s)
    op = opaque_tiles(s)

    def clear(p, q):
        k = max(1, int(math.dist(p, q) * 4))
        return not any((int(p[0] + (q[0] - p[0]) * i / k), int(p[1] + (q[1] - p[1]) * i / k)) in op for i in range(k + 1))

    def walk_line(p, q):
        k = max(1, int(math.dist(p, q) * 4))
        return all(walk(p[0] + (q[0] - p[0]) * i / k, p[1] + (q[1] - p[1]) * i / k) for i in range(k + 1))

    out = []
    for y in range(16, H - 16, 3):
        for x in range(16, W - 16, 3):
            a = (x + 0.5, y + 0.5)
            if not walk(*a) or any(math.dist(a, q[0]) < 40 for q in out):
                continue
            for k in range(8):
                u = k * math.pi / 4
                b = (a[0] + 6 * math.cos(u), a[1] + 6 * math.sin(u))
                if not walk_line(a, b) or not clear(a, b):
                    continue
                c = None
                for r in (10.0, 12.0, 9.0, 13.0):
                    for j in range(24):
                        v = j * math.pi / 12
                        q = (int(a[0] + r * math.cos(v)) + 0.5, int(a[1] + r * math.sin(v)) + 0.5)
                        if walk(*q) and math.dist(q, b) >= 6 and not clear(a, q) and not clear(b, q):
                            c = q
                            break
                    if c:
                        break
                if c:
                    out.append((a, b, c))
                    break
            if len(out) >= n:
                return out
    return out


def pursue_last_seen(s):
    """Nothing is tracked out of sight (docs/MOVEMENT_MIND.md, `pursue-last-seen`).
    A pursuit: a person walks after another (`goto` them) who is then moved behind a wall 9–13 m
    away, out of sight from the pursuer and from where it was last seen. The pursuer goes to the
    last-seen place, does not find them, and is told "lost sight of them"; it never goes for where
    they really are. A flight: a person flees another who is then moved 40 m off, out of sight; the
    flight runs on from where the threat was last seen until it is `flee_clear` (9 m) farther from
    there. Default seed."""
    for c in s.rows("SELECT id, alive FROM character"):
        if c["alive"]:
            s.graph(c["id"], {"wait": 300})
    people = [c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'person' AND alive = true")]
    setups = hidden_spots(s)
    s.expect("the map has a wall to hide behind", len(setups) >= 1, {"setups": setups})
    def steering(actor, target, goal):
        rows = s.http_rows(f"SELECT goal, target, gx, gy, unseen_ms FROM steer WHERE id = {actor}")
        return next((r for r in rows if r["goal"] == goal and r["target"] == target
                     and r["unseen_ms"] == 0), None)

    chases = []
    for i, (a, b, c) in enumerate(setups):
        p, t = people[2 * i], people[2 * i + 1]
        s.call("place_at", p, *a)
        s.call("place_at", t, *b)
        time.sleep(0.6)
        since = max([r["id"] for r in s.rows(f"SELECT id FROM experience WHERE observer = {p}")] or [0])
        s.graph(p, {"seq": [{"do": {"skill": "goto", "target": {"id": t}}}, {"wait": 300}]})
        visible = s.wait(lambda: steering(p, t, 2), 30, every=0.05)
        last = (visible["gx"], visible["gy"])
        s.http_call("place_at", [t, *c])
        hid = body_at(s, t)
        t0 = time.monotonic()
        track, goals, nearest_c = [], [], 99.0
        while time.monotonic() - t0 < 14:
            me = body_at(s, p)
            track.append([round(me[0], 2), round(me[1], 2)])
            nearest_c = min(nearest_c, math.dist(me, hid))
            g = s.rows(f"SELECT goal, gx, gy FROM steer WHERE id = {p}")
            goals.append(g[0] if g else None)
            if not any(r["skill"] == "goto" for r in s.rows(f"SELECT skill FROM activity WHERE id = {p}")):
                break
            time.sleep(0.4)
        # A plan step's failure is told at the graph's next evaluation: wait for it a little.
        for _ in range(12):
            time.sleep(0.5)
            told = [r["text"] for r in s.rows(f"SELECT id, text FROM experience WHERE observer = {p}") if r["id"] > since]
            if any("lost sight of them" in x for x in told):
                break
        end = body_at(s, p)
        chases.append({"pursuer": p, "target": t, "a": a, "b": b, "c": c, "last_seen": last, "hidden_at": hid, "end": end, "end_to_last_seen": round(math.dist(end, last), 2), "nearest_to_hidden": round(nearest_c, 2), "told": [x for x in told if "lost sight" in x] or told[-3:], "goals": goals, "track": track})
        s.graph(p, {"wait": 300})
    (s.out / f"{s.name}-chases.json").write_text(json.dumps(chases, indent=2) + "\n")
    s.expect("the pursuer goes to where it last saw them (ends within 3 m of it)", all(r["end_to_last_seen"] <= 3.0 for r in chases), [(r["last_seen"], r["end"], r["end_to_last_seen"]) for r in chases])
    s.expect("it never goes for where they are behind the wall (stays over 4 m from them)", all(r["nearest_to_hidden"] > 4.0 for r in chases), [(r["hidden_at"], r["nearest_to_hidden"]) for r in chases])
    s.expect("its steering aims only at the last-seen place", all(all(g is None or g["goal"] != 2 or math.dist((g["gx"], g["gy"]), r["last_seen"]) <= 1.5 for g in r["goals"]) for r in chases), [r["goals"] for r in chases])
    s.expect("it is told it lost sight of them", all(any("lost sight of them" in x for x in r["told"]) for r in chases), [r["told"] for r in chases])
    # A flight from a threat that goes out of sight.
    f, t = people[-1], people[-2]
    spot = open_patch(s, size=24)
    s.call("place_at", f, *spot)
    s.call("place_at", t, spot[0] - 5.0, spot[1])
    time.sleep(0.6)
    start = apart(s, f, t)
    s.graph(f, {"seq": [{"do": {"skill": "flee", "target": {"id": t}}}, {"wait": 300}]})
    visible = s.wait(lambda: steering(f, t, 4), 30, every=0.05)
    last = (visible["gx"], visible["gy"])
    far = (spot[0] - 40.0, spot[1]) if spot[0] > 50 else (spot[0] + 40.0, spot[1])
    s.http_call("place_at", [t, *far])
    t0 = time.monotonic()
    while time.monotonic() - t0 < 12:
        if not any(r["skill"] == "flee" for r in s.rows(f"SELECT skill FROM activity WHERE id = {f}")):
            break
        time.sleep(0.4)
    end = body_at(s, f)
    flight = {"fleer": f, "threat": t, "start": start, "last_seen": last, "moved_to": far, "end": end, "from_last_seen": round(math.dist(end, last), 2)}
    (s.out / f"{s.name}-flight.json").write_text(json.dumps(flight, indent=2) + "\n")
    s.expect("the flight runs on from where the threat was last seen until clear of it", flight["from_last_seen"] >= start + 7.0, flight)


def known_cells(s, actor):
    """A character's known ground: the set of (cell x, cell y) it has marked (4 m cells), from its
    `known_ground` rows (docs/MOVEMENT_MIND.md, step 3)."""
    out = set()
    for r in s.rows(f"SELECT block, cells FROM known_ground WHERE actor = {actor}"):
        data = r["cells"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        bx, by = r["block"] & 0xFFFF, r["block"] >> 16
        for slot in range(64):
            mask = int.from_bytes(data[2 * slot:2 * slot + 2], "little")
            cx, cy = bx * 8 + slot % 8, by * 8 + slot // 8
            for bit in range(16):
                if mask >> bit & 1:
                    out.add((cx * 4 + bit % 4, cy * 4 + bit // 4))
    return out


# `known::FLUSH_MS`: an actor's dirty blocks are persisted one per 5.5 s, oldest first, at its looks
# (about every 0.9 s), so a newly seen block can wait behind older ones (nav-planner).
KNOWN_SETTLE_S = 7.0


def known_settled(s, actor, want=lambda m: True, limit=75.0):
    """`actor`'s persisted known ground once `want(cells)` holds and two reads a write interval
    apart agree (its queue is drained); the last read if that never happens within `limit` s."""
    t0, last = time.monotonic(), None
    while True:
        marked = known_cells(s, actor)
        if want(marked) and marked == last:
            return marked
        if time.monotonic() - t0 > limit:
            return marked
        last = marked if want(marked) else None
        time.sleep(KNOWN_SETTLE_S)


def cell(p):
    """The 4 m cell of a point."""
    return (int(p[0]) // 4, int(p[1]) // 4)


def known_ground(s):
    """Known ground (docs/MOVEMENT_MIND.md, step 3): every character marks the 4 m cells it sees,
    out to `ground_sight_m` (24 by day) with the one sight rule, at its noticing cadence, written
    one block per 5.5 s per actor, oldest first: open ground within about 20 m is marked and nothing
    past about 30 m; a cell behind a wall is not, the wall's side toward it is; a player's character
    marks too; with `known_cells_pass` set, a look marks at most that many and later looks take the
    rest (none dropped); the rows go at death. Residents stand still for it (a wait graph) and their
    earlier ground is persisted before they are placed, so the rows read are this look's. Default
    seed."""
    s.expect("ground is seen 24 m off by day (shipped)", law_value(s, "ground_sight_m") == 24, law_value(s, "ground_sight_m"))
    p, q, r = s.people(3)
    for who in (p, q, r):
        s.graph(who, {"wait": 600})
    before = known_settled(s, p)
    spot = open_patch(s, size=60)
    s.call("place_at", p, *spot)
    time.sleep(1.0)
    here = body_at(s, p)
    near = {(x, y) for x in range(cell(here)[0] - 6, cell(here)[0] + 7) for y in range(cell(here)[1] - 6, cell(here)[1] + 7) if math.dist((x * 4 + 2, y * 4 + 2), here) <= 20}
    marked = known_settled(s, p, lambda m: near <= m)
    # Only what it marked here: its earlier ground (where it was spawned and walked) was persisted before.
    far = {c for c in marked - before if 30 < math.dist((c[0] * 4 + 2, c[1] * 4 + 2), here) <= 40}
    s.expect("open ground within 20 m is marked", near <= marked, {"missing": sorted(near - marked)[:8], "marked": len(marked)})
    s.expect("nothing 30-40 m off in the open is marked (ground is seen 24 m off)", not far, sorted(far)[:8])
    # Behind a wall.
    setups = hidden_spots(s, n=1)
    s.expect("the map has a wall to look past", bool(setups), setups)
    a, b, c = setups[0]
    s.call("place_at", q, *a)
    seen_q = known_settled(s, q, lambda m: cell(b) in m)
    W, H, walk = tile_grid(s)
    s.expect("the cell in sight is marked, the one behind the wall is not", cell(b) in seen_q and cell(c) not in seen_q, {"a": a, "b": b, "c": c, "b_marked": cell(b) in seen_q, "c_marked": cell(c) in seen_q})
    # A player's character, by the same rule.
    st = json.loads((s.out / "state.json").read_text())
    verify = [str(ROOT / ".agents/skills/verify/scripts/verify.py")]
    subprocess.run(["python3", *verify, "player", "--run", st["run"], "join", "Groundling"], check=False, capture_output=True)
    st = json.loads((s.out / "state.json").read_text())
    me = s.wait(lambda: next(iter(s.rows(f"SELECT id FROM character WHERE controller = 0x{st['identity']}")), None))["id"]
    spot2 = open_patch(s, size=40, avoid=[spot])
    s.call("place_at", me, *spot2)
    time.sleep(1.0)
    mine = known_settled(s, me, lambda m: cell(body_at(s, me)) in m and len(m) >= 40)
    s.expect("a player's character marks the ground it sees too", cell(body_at(s, me)) in mine and len(mine) >= 40, {"cells": len(mine)})
    # The cap: at most N a look, the rest later, none dropped. Its earlier ground persisted first,
    # so the spot's block is the only one queued; the rate counts only cells new since then (it
    # may have seen ground round the new spot before).
    before_r = known_settled(s, r)
    set_law(s, "known_cells_pass", 5)
    spot3 = open_patch(s, size=60, avoid=[spot, spot2])
    s.call("place_at", r, *spot3)
    t0 = time.monotonic()
    counts = []
    # Only the cells round the new spot: it also marked where it was spawned.
    round_here = lambda: len({c for c in known_cells(s, r) if math.dist((c[0] * 4 + 2, c[1] * 4 + 2), spot3) <= 30})
    new_here = lambda: len({c for c in known_cells(s, r) - before_r if math.dist((c[0] * 4 + 2, c[1] * 4 + 2), spot3) <= 30})
    while time.monotonic() - t0 < 22:
        time.sleep(2.0)
        counts.append((round(time.monotonic() - t0, 1), new_here()))
    capped = round_here()
    set_law(s, "known_cells_pass", 0)
    known_settled(s, r, lambda m: len({c for c in m if math.dist((c[0] * 4 + 2, c[1] * 4 + 2), spot3) <= 30}) >= 100)
    full = round_here()
    (s.out / f"{s.name}-cap.json").write_text(json.dumps({"counts": counts, "known_before": len(before_r), "capped": capped, "full": full}) + "\n")
    s.expect("capped at 5 a look: the count grows look by look, no faster", counts[-1][1] > 0 and all(n <= 5 * (t / 0.9 + 1) for t, n in counts) and counts[-1][1] > counts[0][1], counts)
    s.expect("uncapped again, the rest are marked (none dropped)", full > capped and full >= 100, {"capped": capped, "full": full})
    # Death.
    s.call("kill", r, "verify known ground at death")
    time.sleep(1.0)
    s.expect("its known ground goes at death", not s.rows(f"SELECT id FROM known_ground WHERE actor = {r}"), r)


def unseen_obstacle(s):
    """A walk that meets an obstacle it cannot see from its start: from `a`, the straight line to
    `g` (60 m off, walkable) is open for its first 26 m (more than ground is seen) and first blocked
    30-50 m along. Returns (a, g, where blocked) or None."""
    W, H, walk = tile_grid(s)

    def first_block(p, h, m):
        k = 0.5
        while k <= m:
            x, y = p[0] + math.cos(h) * k, p[1] + math.sin(h) * k
            if not walk(x, y):
                return k
            k += 0.5
        return None

    for y in range(70, H - 70, 6):
        for x in range(70, W - 70, 6):
            a = (x + 0.5, y + 0.5)
            if not walk(*a):
                continue
            for k in range(16):
                h = k * math.pi / 8
                fb = first_block(a, h, 60)
                g = (a[0] + math.cos(h) * 60, a[1] + math.sin(h) * 60)
                if fb and 30 <= fb <= 50 and walk(*g) and all(walk(a[0] + math.cos(h) * j + math.sin(h) * side, a[1] + math.sin(h) * j - math.cos(h) * side) for j in range(0, 27) for side in (-1, 0, 1)):
                    return a, (int(g[0]) + 0.5, int(g[1]) + 0.5), fb
    return None


def nav_belief(s):
    """Walks over what the walker has seen (the `nav_belief` law, docs/MOVEMENT_MIND.md, step 3):
    from a start whose straight way to a goal 60 m off is blocked 30-50 m along, beyond what it can
    see, a walker planning over belief sets off straight into the unknown (its first leg's turns
    stay near the straight line), while one planning on the land as it is turns at once; the
    believer sees the obstacle on the way, plans again and arrives. The law is off again after."""
    found = unseen_obstacle(s)
    s.expect("the map has an obstacle out of sight on a straight way", bool(found), found)
    a, g, fb = found
    w_true, w_belief = s.people(2)

    def off_line(pts, upto):
        """How far the path from `a` through `pts` strays from the straight line to `g`, over its
        first `upto` metres."""
        hx, hy = g[0] - a[0], g[1] - a[1]
        n = math.hypot(hx, hy)
        worst, walked, prev = 0.0, 0.0, a
        for q in pts:
            seg = math.dist(prev, q)
            for k in range(1, int(seg * 4) + 1):
                if walked + k / 4 > upto:
                    return round(worst, 2)
                t = (k / 4) / seg
                px, py = prev[0] + (q[0] - prev[0]) * t, prev[1] + (q[1] - prev[1]) * t
                worst = max(worst, abs((px - a[0]) * hy - (py - a[1]) * hx) / n)
            walked += seg
            prev = q
        return round(worst, 2)

    out = {}
    for who, law in ((w_true, False), (w_belief, True)):
        set_law(s, "nav_belief", law)
        s.call("place_at", who, *a)
        time.sleep(2.0)
        s.act(who, {"do": "goto", "target": {"at": [g[0], g[1]]}})
        time.sleep(0.6)
        body = s.rows(f"SELECT path, speed FROM body WHERE id = {who}")[0]
        path = body["path"]
        pts = [(c["x"], c["y"]) if isinstance(c, dict) else (c[0], c[1]) for c in path]
        # Only the stretch before the obstacle tells: past it both must go round.
        out[law] = {"first_leg": pts[:6], "off_line_before_obstacle": off_line(pts, fb - 2) if pts else None, "corners": len(pts)}
        if not law:
            s.graph(who, {"wait": 120})
    # The world fixture's detour is about 175 m. Budget 200 m plus 20% for
    # steering and replans, without shortening the old window for faster walkers.
    # The last body read is the believer's cruise speed. If it has no positive
    # speed, let the existing arrival assertion decide within the same hard cap.
    walk_speed = body["speed"]
    timeout = min(240.0, max(90.0, 200.0 / walk_speed * 1.2)) if walk_speed > 0 else 240.0
    deadline = time.monotonic() + timeout
    paths, arrived = [], False
    while time.monotonic() < deadline:
        b = s.rows(f"SELECT path FROM body WHERE id = {w_belief}")[0]["path"]
        key = json.dumps(b)
        if not paths or paths[-1] != key:
            paths.append(key)
        if math.dist(body_at(s, w_belief), g) < 2.5:
            arrived = True
            break
        time.sleep(1.0)
    set_law(s, "nav_belief", False)
    out["replans"] = len(paths) - 1
    out["arrived"] = arrived
    out["obstacle_at_m"] = fb
    out["walk_speed_m_s"] = walk_speed
    out["arrival_timeout_s"] = timeout
    (s.out / f"{s.name}-walks.json").write_text(json.dumps(out, indent=2) + "\n")
    s.expect("over belief, the first leg goes straight on into the unseen (within 2 m of the line before the obstacle)",
             out[True]["off_line_before_obstacle"] is not None and out[True]["off_line_before_obstacle"] <= 2.0, out[True])
    s.expect("on the land as it is, the first leg turns before the obstacle (over 2 m off the line)",
             out[False]["off_line_before_obstacle"] is not None and out[False]["off_line_before_obstacle"] > 2.0, out[False])
    s.expect("the believer plans again on the way and arrives", arrived and out["replans"] >= 1, {"arrived": arrived, "replans": out["replans"]})


def open_patch(s, size=14, avoid=()):
    """The centre of a `size` × `size` square of walkable tiles (nothing that blocks sight or the
    foot in it), for movement that needs room on every side; with `avoid`, more than 12 m from
    each of those points."""
    W, H, walk = tile_grid(s)
    half = size // 2
    for y in range(half + 4, H - half - 4, 4):
        for x in range(half + 4, W - half - 4, 4):
            if any(math.dist((x, y), q) <= 12 + half for q in avoid):
                continue
            if all(walk(x + i, y + j) for i in range(-half, half + 1) for j in range(-half, half + 1)):
                return (x + 0.5, y + 0.5)
    raise RuntimeError(f"no open {size} m square on this map")


def facing_now(b, now):
    """Which way a body faces at `now` (`living_rules::steer::facing`): its heading along its
    segment's turn, plus its facing offset along its own turn."""
    dt = max(0, min(now, b["next_ms"]) - b["t_ms"]) / 1000
    h = b["heading"] + b["turn"] * min(dt, b["turn_s"])
    off = b["face_off"] + b["face_turn"] * min(max(dt, 0), b["face_turn_s"])
    return h + off


def angle_off(a, b):
    """The angle between two directions, 0..π."""
    return abs((a - b + math.pi) % (2 * math.pi) - math.pi)


def intents(s):
    """Movement intents (docs/COMBAT_MIND.md §3.3, features/steering.md "Movement intents"):
    graph leaves for any controller, on the same steering as a player's keys. On an open line:
    `keep_distance` (3–6 m) holds its band against a walker coming at it, then re-aims when the
    walker turns away; `close_in` with `run: true` catches a walker at the run's speed, draining
    breath, and ends within its distance; `back_off` reaches its distance and stands facing what
    it backed from; `follow` (3 m) trails a walker out and back. In an open square: `circle`
    (4 m, left, then right) keeps its radius and its side, and re-aims when the centre moves.
    Then a target taken out of sight ends a keep_distance after the `lost_after_s` law with "lost
    sight of them", and an unseen target, oneself and a band upside down are refused."""
    line = open_line(s, length=44)
    a, b = s.people(2)
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    # People walk at their own pace (their genes): a body cannot keep away from, or keep up
    # with, a faster one at a walk, as a player cannot. The faster of the two holds and follows.
    pace = {}
    for i, k in ((a, 1), (b, 2)):
        s.call("place_at", i, line[0][0], line[0][1] + (-1) ** k)
        s.graph(i, {"do": {"skill": "goto", "target": {"at": [line[30][0], line[0][1] + (-1) ** k]}}})
    time.sleep(1.2)
    for i in (a, b):
        pace[i] = s.rows(f"SELECT speed FROM body WHERE id = {i}")[0]["speed"]
    if pace[b] > pace[a]:
        a, b = b, a
    (s.out / f"{s.name}-paces.json").write_text(json.dumps({"holder": a, "walker": b, "walk": pace}, indent=1) + "\n")
    y0 = line[0][1]
    lost = law_value(s, "lost_after_s")

    def rowsof(*ids):
        return {r["id"]: r for r in s.rows("SELECT * FROM body WHERE " + " OR ".join(f"id = {i}" for i in ids))}

    def sample():
        t = now()
        r = rowsof(a, b)
        pa, pb = body_at(s, a, t, r[a]), body_at(s, b, t, r[b])
        act = s.rows(f"SELECT skill FROM activity WHERE id = {a}")
        return {"t": t, "a": [round(pa[0], 2), round(pa[1], 2)], "b": [round(pb[0], 2), round(pb[1], 2)],
                "gap": round(math.dist(pa, pb), 2), "speed_a": round(math.hypot(r[a]["vx"], r[a]["vy"]), 2), "cruise_a": round(r[a]["speed"], 3),
                "running": r[a]["running"], "facing_off": round(angle_off(facing_now(r[a], t), math.atan2(pb[1] - pa[1], pb[0] - pa[0])), 3),
                "act": act[0]["skill"] if act else None}

    def watch(label, seconds, until=None):
        out, end = [], time.monotonic() + seconds
        while time.monotonic() < end:
            out.append(sample())
            if until and until(out[-1]):
                break
            time.sleep(0.1)
        (s.out / f"{s.name}-{label}.json").write_text(json.dumps(out, indent=1) + "\n")
        return out

    def still(*ids):
        for i in ids:
            s.graph(i, {"wait": 300})

    def settled(seconds=8):
        """The holder's state once it has stood for two looks running (or after `seconds`)."""
        last, end = None, time.monotonic() + seconds
        while time.monotonic() < end:
            x = sample()
            if x["speed_a"] == 0 and last is not None and last["speed_a"] == 0:
                return x
            last = x
            time.sleep(0.3)
        return sample()

    def put(i, x, y):
        s.call("place_at", i, x, y)

    # 1. keep_distance against a walker coming at it.
    still(a, b)
    put(b, *line[2])
    put(a, line[6][0] + 0.5, y0)
    time.sleep(1.0)
    s.graph(a, {"seq": [{"do": {"skill": "keep_distance", "target": {"id": b}, "min": 3, "max": 6, "qty": 60}}, {"wait": 300}]})
    time.sleep(1.0)
    st = s.rows(f"SELECT goal, target, keep, far, flags FROM steer WHERE id = {a}", "keep-steer")[0]
    s.expect("keep_distance is a band goal held to the walker by sight", st["goal"] == 5 and st["target"] == b and abs(st["keep"] - 3) < 1e-3 and abs(st["far"] - 6) < 1e-3 and st["flags"] & 128, st)
    start_a = body_at(s, a)
    s.graph(b, {"do": {"skill": "goto", "target": {"at": list(line[36])}}})
    track = watch("keep-approach", 16, until=lambda x: x["b"][0] >= line[36][0] - 0.3 and x["speed_a"] == 0)
    end = settled()
    moving = [x for x in track if x["b"][0] > line[3][0]]
    s.expect("held its band against the walker: never nearer than 2 m (the band's 3 m less a look's reaction)", moving and min(x["gap"] for x in moving) >= 2.0,
             {"min_gap": min((x["gap"] for x in moving), default=None), "samples": len(moving)})
    s.expect("it backed off: walked over 10 m away along the line", end["a"][0] - start_a[0] > 10, {"start": start_a, "end": end["a"]})
    s.expect("the walker stopped: it stands in the band facing it", 2.8 <= end["gap"] <= 6.2 and end["speed_a"] == 0 and end["facing_off"] < 0.45, end)
    # Re-aims as the target moves: the walker turns and goes back down the line; the holder
    # follows it there (both put back on the open line, a band well within night sight).
    still(a, b)
    put(a, *line[40])
    put(b, *line[37])
    time.sleep(1.5)
    s.graph(a, {"seq": [{"do": {"skill": "keep_distance", "target": {"id": b}, "min": 2.5, "max": 4.5, "qty": 60}}, {"wait": 300}]})
    time.sleep(1.0)
    end = sample()
    s.graph(b, {"do": {"skill": "goto", "target": {"at": list(line[16])}}})
    track = watch("keep-reaim", 14, until=lambda x: x["b"][0] <= line[16][0] + 0.3 and x["speed_a"] == 0)
    end2 = settled()
    s.expect("re-aims at the walker as it goes back: follows it down the line and stands in the band", end2["a"][0] < end["a"][0] - 15 and 2.3 <= end2["gap"] <= 4.7,
             {"before": end["a"], "after": end2["a"], "gap": end2["gap"]})

    # 2. close_in at a run on a walker going away: the run's speed, breath drains, ends within 2 m.
    still(a, b)
    put(a, *line[1])
    put(b, *line[6])
    time.sleep(1.5)
    # 5 m apart (within sight by night too), the walker going away at a walk.
    s.graph(a, {"seq": [{"do": {"skill": "close_in", "target": {"id": b}, "distance": 1, "run": True}}, {"wait": 300}]})
    s.graph(b, {"do": {"skill": "goto", "target": {"at": list(line[43])}}})
    time.sleep(0.6)
    v = s.vitals(a, "close-vitals-running")
    track = watch("close-in", 14, until=lambda x: x["act"] == "wait")
    # The cruising speed on the row (what steering moves it at; the velocity is lower while it
    # slows in near its distance, and a catch from 5 m lasts about a second).
    runs = [x["cruise_a"] for x in track if x["act"] == "close_in" and x["running"]]
    share = law_value(s, "run_share")
    s.expect("close_in with run: true runs at run_share times its own walk", runs and abs(max(runs) / pace[a] - share) < 0.1,
             {"run_speed": max(runs, default=None), "own_walk": pace[a], "run_share": share})
    s.expect("the run drains breath (the vitals row's rate, as for anyone's run)", v["stamina_rate"] < 0, {"stamina_rate": v["stamina_rate"], "stamina": v["stamina"]})
    done = track[-1]
    s.expect("close_in ends within its distance of the walker, re-aimed at it all the way", done["act"] == "wait" and done["gap"] <= 1.6, done)
    time.sleep(1.5)
    v2 = s.vitals(a, "close-vitals-after")
    s.expect("standing again, breath comes back", v2["stamina_rate"] >= 0, {"stamina_rate": v2["stamina_rate"]})

    # 3. back_off to 7 m, then stand facing it.
    still(a, b)
    put(b, *line[22])
    put(a, *line[20])
    time.sleep(1.5)
    s.graph(a, {"seq": [{"do": {"skill": "back_off", "target": {"id": b}, "distance": 7}}, {"wait": 300}]})
    time.sleep(0.6)
    st = s.rows(f"SELECT goal, target, keep, flags FROM steer WHERE id = {a}", "back-steer")[0]
    track = watch("back-off", 8, until=lambda x: x["act"] == "wait")
    time.sleep(1.0)
    end = settled()
    s.expect("back_off steers away from the creature, held by sight", st["goal"] in (4, 0) and st["flags"] & 128 and abs(st["keep"] - 7) < 1e-3, st)
    s.expect("back_off reaches its distance and is done", track[-1]["act"] == "wait" and end["gap"] >= 6.9, {"end": end, "last": track[-1]})
    s.expect("it stands facing what it backed from", end["speed_a"] == 0 and end["facing_off"] < 0.3, end)

    # 4. follow at 3 m: trails a walker out, then back the other way.
    still(a, b)
    put(a, *line[1])
    put(b, *line[4])
    time.sleep(1.5)
    s.graph(a, {"seq": [{"do": {"skill": "follow", "target": {"id": b}, "distance": 3, "qty": 40}}, {"wait": 300}]})
    s.graph(b, {"seq": [{"do": {"skill": "goto", "target": {"at": list(line[34])}}}, {"wait": 1}, {"do": {"skill": "goto", "target": {"at": list(line[8])}}}, {"wait": 300}]})
    went = []
    out = watch("follow", 34, until=lambda x: went.append(x["b"][0] > line[30][0]) or (any(went) and x["b"][0] <= line[8][0] + 0.3 and x["speed_a"] == 0))
    outward = [x for x in out if line[10][0] < x["b"][0] < line[32][0] and x["b"][0] > x["a"][0]]
    gaps = sorted(x["gap"] for x in outward)
    turn = max(out, key=lambda x: x["a"][0])
    # The follower sets off up to a look (1 s for a still target) after the walker and gains
    # only what its own walk has over the walker's (`intents-paces.json`): it trails a little
    # beyond its 3 m, never falling back.
    s.expect("follow trails the walker out near its distance (median 2.5–5.5 m, never over 6.5)", gaps and 2.5 <= gaps[len(gaps) // 2] <= 5.5 and gaps[-1] <= 6.5,
             {"median": gaps[len(gaps) // 2] if gaps else None, "max": gaps[-1] if gaps else None, "n": len(gaps)})
    s.expect("follow re-aims when the walker turns back: it comes back down the line after it", out[-1]["a"][0] < turn["a"][0] - 10, {"farthest": turn["a"], "end": out[-1]["a"]})

    # 5. circle at 4 m in an open square, left then right; the centre moves and it re-aims.
    still(a, b)
    c = open_patch(s, 16)
    put(b, *c)
    put(a, c[0] + 4, c[1])
    time.sleep(1.5)
    s.graph(a, {"seq": [{"do": {"skill": "circle", "target": {"id": b}, "radius": 4, "side": "left", "qty": 60}}, {"wait": 300}]})

    def orbit(label, seconds):
        out = watch(label, seconds)
        swept, last = 0.0, None
        for x in out:
            ang = math.atan2(x["a"][1] - x["b"][1], x["a"][0] - x["b"][0])
            if last is not None:
                swept += (ang - last + math.pi) % (2 * math.pi) - math.pi
            last = ang
        settled = out[len(out) // 4:]
        return out, swept, max((abs(x["gap"] - 4) for x in settled), default=None)

    out, swept, worst = orbit("circle-left", 12)
    s.expect("circle keeps its radius: within 0.8 m of 4 m once going", worst is not None and worst <= 0.8, {"worst": worst})
    s.expect("circle goes round to the left (facing it; the angle about it falling): over half a turn", swept < -math.pi, {"swept_rad": round(swept, 2)})
    s.expect("circling, it faces the centre as far as walking allows (look_walk_deg)", max(x["facing_off"] for x in out[len(out) // 2:]) < math.radians(law_value(s, "look_walk_deg") - 60) + 0.35,
             {"worst_facing_off": max(x["facing_off"] for x in out[len(out) // 2:])})
    s.graph(b, {"do": {"skill": "goto", "target": {"at": [c[0] - 3, c[1]]}}})
    out, _, _ = orbit("circle-moved", 9)
    late = out[len(out) // 2:]
    s.expect("the centre moved 3 m: the circle follows it (within 1 m of 4 m from where it is now)", late and max(abs(x["gap"] - 4) for x in late) <= 1.0, {"gaps": [x["gap"] for x in late]})
    s.graph(a, {"seq": [{"do": {"skill": "circle", "target": {"id": b}, "radius": 4, "side": "right", "qty": 60}}, {"wait": 300}]})
    out, swept, _ = orbit("circle-right", 8)
    s.expect("circle to the right goes the other way round", swept > math.pi / 2, {"swept_rad": round(swept, 2)})

    # 6. Out of sight: the target taken 40 m off ends a keep_distance after lost_after_s.
    s.graph(a, {"seq": [{"do": {"skill": "keep_distance", "target": {"id": b}, "min": 3, "max": 6, "qty": 60}}, {"wait": 300}]})
    time.sleep(1.0)
    still(b)
    gone = open_patch(s, 6, avoid=[c, body_at(s, a)])
    t0 = now()
    put(b, *gone)
    told = s.wait(lambda: [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}") if r["kind"] == "own" and "lost sight of them" in r["text"] and r["at_ms"] >= t0], seconds=lost + 8, every=0.25)
    ended = (told[0]["at_ms"] - t0) / 1000
    s.expect(f"a target out of sight ends it after lost_after_s ({lost} s): 'lost sight of them'", lost - 0.3 <= ended <= lost + 1.5,
             {"after_s": round(ended, 2), "gone_m": round(math.dist(gone, c), 1), "told": told[0]["text"]})

    # 7. Refusals, told truthfully: an unseen target (a mind's one-off close_in), oneself, a
    # band upside down (refused by the grammar, naming the fix).
    s.graph(a, {"wait": 300})
    s.act(a, {"do": "close_in", "target": {"id": b}, "distance": 2})
    unseen = s.wait(lambda: s.told(a, "in sight", kind="act"), seconds=10)
    s.expect("a one-off close_in toward someone out of sight is refused: not in sight", unseen, [t["text"] for t in unseen][-1:])
    put(b, c[0] + 2, c[1])
    put(a, *c)
    time.sleep(1.0)
    s.graph(a, {"seq": [{"do": {"skill": "circle", "target": "self", "radius": 3}}, {"wait": 300}]})
    time.sleep(1.5)
    selfish = s.told(a, "not yourself", kind="own")
    s.expect("refused toward oneself", selfish, [t["text"] for t in s.rows(f"SELECT kind, text FROM experience WHERE observer = {a}")][-3:])
    r = s.call("set_behavior", a, json.dumps({"do": {"skill": "keep_distance", "target": {"id": b}, "min": 6, "max": 3}}), check=False)
    s.expect("a band upside down is refused by the grammar, naming the fix", r.returncode != 0 and "beyond" in (r.stdout + r.stderr), (r.stdout + r.stderr)[-300:])
    still(a, b)


def intents_cost(s):
    """What movement intents cost the tick (features/steering.md "Movement intents"): `N`
    (default 16) people stand still, then each circles (4 m) or keeps a 3–6 m band from a
    partner who walks back and forth, for `SECONDS` (default 20) each. With the module's
    profiling on, the `tick.motion` span (the steering updates) and the `stats.motions` count
    give the steering updates a second and the time per update; `intents_cost-cost.json`."""
    from datetime import datetime, timezone
    n = int(os.environ.get("N", "16"))
    secs = float(os.environ.get("SECONDS", "20"))
    people = s.people(2 * n)
    holders, partners = people[:n], people[n:]
    centre = open_patch(s, 10)
    spots = []
    taken = [centre]
    for k in range(n):
        p = open_patch(s, 10, avoid=taken)
        taken.append(p)
        spots.append(p)

    def stats():
        return s.rows("SELECT motions, ticks FROM stats")[0]

    def window(label):
        s.call("set_profile", True)
        t0, k0 = time.time(), stats()
        time.sleep(secs)
        t1, k1 = time.time(), stats()
        s.call("set_profile", False)
        logs = s.command("logs", "-s", "local", s.db, "-n", str(int(secs * 60 * 12 + 4000))).stdout
        spent = 0.0
        for m in re.finditer(r'^(\S+Z)\s.*Timing span "tick\.motion": ([\d.]+)(µs|ms|s)\b', logs, re.M):
            stamp = m.group(1)[:26].rstrip("Z")
            at = datetime.strptime(stamp, "%Y-%m-%dT%H:%M:%S.%f" if "." in stamp else "%Y-%m-%dT%H:%M:%S").replace(tzinfo=timezone.utc).timestamp()
            if t0 <= at <= t1:
                spent += float(m.group(2)) * {"µs": 1e-3, "ms": 1.0, "s": 1e3}[m.group(3)]
        dt = t1 - t0
        out = {"label": label, "seconds": round(dt, 1), "motions_per_s": round((k1["motions"] - k0["motions"]) / dt, 1), "motion_ms_per_s": round(spent / dt, 3)}
        print(json.dumps(out), flush=True)
        return out

    for h, p, at in zip(holders, partners, spots):
        s.graph(h, {"wait": 300})
        s.graph(p, {"wait": 300})
        s.call("place_at", p, *at)
        s.call("place_at", h, at[0] + 4, at[1])
    time.sleep(2)
    base = window("standing")
    for k, (h, p, at) in enumerate(zip(holders, partners, spots)):
        if k % 2:
            s.graph(p, {"seq": [{"do": {"skill": "goto", "target": {"at": [at[0] - 3, at[1]]}}}, {"do": {"skill": "goto", "target": {"at": [at[0] + 3, at[1]]}}}]})
            s.graph(h, {"do": {"skill": "keep_distance", "target": {"id": p}, "min": 3, "max": 6, "qty": 600}})
        else:
            s.graph(h, {"do": {"skill": "circle", "target": {"id": p}, "radius": 4, "qty": 600}})
    time.sleep(2)
    held = window("intents")
    walkers = n // 2
    extra_updates = held["motions_per_s"] - base["motions_per_s"]
    extra_ms = held["motion_ms_per_s"] - base["motion_ms_per_s"]
    res = {"n_holders": n, "walking_partners": walkers, "standing": base, "intents": held,
           "updates_per_s_per_intent": round(extra_updates / n, 2),
           "us_per_update": round(1000 * extra_ms / max(extra_updates, 1), 1),
           "motion_ms_per_s_per_intent": round(extra_ms / n, 4)}
    (s.out / f"{s.name}-cost.json").write_text(json.dumps(res, indent=1) + "\n")
    print(json.dumps(res), flush=True)
    for x in people:
        s.graph(x, {"wait": 300})
    s.expect("the intents ran and were measured", held["motions_per_s"] > base["motions_per_s"], res)


def food(s):
    """\"food\" is anything the rules give nutrition: a person carrying only smoked fish has
    food, and eats and gives it as \"food\" (before 2026-11-10 `best_food` listed five foods and
    missed smoked ones, so `has food` held while eat/give/store/take of food failed)."""
    a, b = s.people(2)
    s.call("place_near", b, a)
    s.call("grant_items", a, "smoked_fish", 2)
    before = s.needs(a, "before")["hunger"]
    s.act(a, {"do": "eat", "item": "food"})
    s.wait(lambda: s.inventory(a).get("smoked_fish", 0) == 1, seconds=15)
    s.expect("eat food eats the smoked fish and feeds", s.needs(a, "after-eat")["hunger"] <= max(0, before - 10), s.inventory(a, "after-eat"))
    s.act(a, {"do": "give", "item": "food", "target": {"id": b}})
    s.wait(lambda: s.inventory(b).get("smoked_fish", 0) == 1, seconds=20)
    s.expect("give food hands over the smoked fish", s.inventory(a, "giver-after").get("smoked_fish", 0) == 0 and s.inventory(b, "taker-after").get("smoked_fish") == 1)
    # The most nourishing first: cooked meat (42) over smoked fish (24) over berries (12).
    s.call("grant_items", a, "smoked_fish", 1)
    s.call("grant_items", a, "cooked_meat", 1)
    held = s.inventory(a, "before-best")
    s.act(a, {"do": "eat", "item": "food"})
    s.wait(lambda: s.inventory(a).get("cooked_meat", 0) == 0, seconds=15)
    after = s.inventory(a, "after-best")
    s.expect("eat food picks the most nourishing food held", after.get("smoked_fish") == held.get("smoked_fish")
             and after.get("berries", 0) == held.get("berries", 0), {"before": held, "after": after})


def teach(s):
    """Every know-how can be taught, not only what experimenting can reveal: a person who
    knows fire_bolt and wound_tending teaches each to a learner (before 2026-11-11
    `teach_check` checked `techniques()`, the materials' discoveries, and refused both as "no
    technique called …"). A thing is still refused, with what makes it."""
    a, b = s.people(2)
    s.call("place_near", b, a)
    for t in ("fire_bolt", "wound_tending"):
        s.call("grant_know_how", a, t)
    for t in ("fire_bolt", "wound_tending"):
        s.act(a, {"do": "teach", "item": t, "target": {"id": b}})
        known = lambda: [k for k in s.rows(f"SELECT * FROM know_how WHERE actor = {b}") if k["technique"] == t]
        try:
            row = s.wait(known, seconds=40)
        except TimeoutError:
            row = []
        s.expect(f"a knower teaches {t}", row and "taught by" in row[0]["source"], {"learner": s.rows(f"SELECT * FROM know_how WHERE actor = {b}", f"learner-{t}"), "teacher told": [r["text"] for r in s.rows(f"SELECT kind, text FROM experience WHERE observer = {a}") if t in r["text"]]}, fatal=False)
        s.expect(f"the learner is told it was taught {t}", s.told(b, f"taught you {t}", "learned"), [r["text"] for r in s.rows(f"SELECT kind, text FROM experience WHERE observer = {b}") if t in r["text"]], fatal=False)
    s.act(a, {"do": "teach", "item": "leather", "target": {"id": b}})
    try:
        why = s.wait(lambda: [r["text"] for r in s.rows(f"SELECT kind, text FROM experience WHERE observer = {a}") if "leather is a thing, not a technique" in r["text"]], seconds=15)
    except TimeoutError:
        why = []
    s.expect("a thing is refused with what makes it", why, why, fatal=False)


def refusal(s):
    """A routine whose action is refused as it would start is counted and told like any
    failure: its `routine_stat` counts it with the reason, the character is told once (not
    every second while the graph retries), and `fails` counts it. Before 2026-11-10 a refusal
    at start left no trace while the graph retried it every second."""
    a, = s.people(1)
    s.call("mind_routines", a, [{"name": "snack", "graph": json.dumps({"do": {"skill": "eat", "item": "cooked_meat"}})}])
    routine = next(r for r in s.rows(f"SELECT id, name FROM routine WHERE actor = {a}") if r["name"] == "snack")
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.graph(a, {"seq": [{"routine": "snack"}, {"wait": 1}]})
    time.sleep(10)
    stat = s.rows(f"SELECT * FROM routine_stat WHERE id = {routine['id']}", "routine-stat")
    s.expect("the routine's statistics count the refused start, with its reason", stat and stat[0]["failed"] >= 1 and stat[0]["last_fail"], stat)
    told = [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}", "feedback") if r["kind"] == "own" and r["at_ms"] >= t0 and "cooked_meat" in r["text"]]
    s.expect("the character is told once in the repeat window, not every retry", len(told) == 1, told)
    st = s.rows(f"SELECT fails, status FROM mind_state WHERE id = {a}", "mind-state")[0]
    s.expect("the refusal counts in fails", st["fails"] >= 1, st)


# Rules with short hours for the dealings scene, composed as a floor composes its laws
# (living_rules::floors::compose): each replaced base function keeps its body as base_NAME.
SHORT_HOURS = {
    "due_by_dark": "fn due_by_dark(a) { 1.0 }",
    "proposal_h": "fn proposal_h(x) { 1.5 }",
    "demand_h": "fn demand_h(x) { 1.0 }",
    "kept_h": "fn kept_h(x) { 2.0 }",
}


def compose(base, overlay):
    # As `floors::compose`: an overlay that replaces `status_of` alone is asked it whole, the base's
    # parts kept as `base_status_parts` (docs/STATUS_PARTS.md).
    names = list(overlay) + (["status_parts"] if "status_of" in overlay and "status_parts" not in overlay else [])
    for name in names:
        base = base.replace(f"fn {name}(", f"fn base_{name}(")
    return base + "\n" + "\n".join(overlay.values()) + "\n"


def dealings(s):
    """Agreements, demands and regard, built in the rules on the engine's records."""
    src = compose((ROOT / "living/scripts/skills.rhai").read_text(), SHORT_HOURS)
    s.call("install_script", src)
    hour_s = s.rows("SELECT day_ms FROM world")[0]["day_ms"] / 24000
    a, b, c, d = s.people(4)
    for x in (b, c, d):
        s.call("place_near", x, a)
    s.call("grant_items", a, "berries", 6)
    s.call("grant_items", b, "wood", 8)
    s.call("place_structure", a, "storage")
    store = max(r["id"] for r in s.rows(f"SELECT id FROM structure WHERE owner = {a}"))

    def records(label=None):
        return s.rows("SELECT * FROM record", label)

    def record_of(kind, by):
        rs = [r for r in records() if r["kind"] == kind and r["by"] == by]
        return max(rs, key=lambda r: r["id"]) if rs else None

    # Kept: A offers 2 berries for 3 wood stacked at its store; B accepts, stores the wood and
    # A pays. Each step is counted by the rules' hooks and each side is told.
    s.act(a, {"do": "offer_terms", "target": {"id": b}, "item": "berries", "qty": 2, "want": "wood", "want_qty": 3, "text": "stack it in my store"})
    offered = s.wait(lambda: record_of("agreement", a))
    s.expect("terms make an offered agreement record", offered["status"] == "offered" and offered["open"], offered)
    s.expect("the other side is told the terms", bool(s.wait(lambda: s.told(b, "proposes an agreement", "record"))))
    s.act(b, {"do": "accept", "target": {"id": a}})
    s.wait(lambda: record_of("agreement", a)["status"] == "agreed")
    s.expect("accepting makes it agreed and tells the proposer", bool(s.wait(lambda: s.told(a, "accepted your terms", "record"))))
    s.act(b, {"do": "store", "target": {"id": store}, "item": "wood", "qty": 3})
    owed = s.wait(lambda: s.told(a, "You owe them 2 berries", "record"), seconds=40)
    s.expect("work stored in the proposer's store counts and the debt is told", bool(owed),
             json.loads(record_of("agreement", a)["terms"]))
    s.act(a, {"do": "give", "target": {"id": b}, "item": "berries", "qty": 2})
    kept = s.wait(lambda: record_of("agreement", a)["status"] == "kept" and record_of("agreement", a), seconds=40)
    s.expect("paying keeps it on both sides", not kept["open"] and bool(s.told(b, "kept on both sides", "record")), kept)
    records("kept")

    # Broken: B offers 2 wood for 1 berry; A accepts; B delivers; A never pays.
    s.act(b, {"do": "offer_terms", "target": {"id": a}, "item": "wood", "qty": 2, "want": "berries", "want_qty": 1})
    s.wait(lambda: (record_of("agreement", b) or {}).get("status") == "offered")
    s.act(a, {"do": "accept", "target": {"id": b}})
    s.wait(lambda: record_of("agreement", b)["status"] == "agreed")
    s.act(b, {"do": "give", "target": {"id": a}, "item": "wood", "qty": 2})
    s.wait(lambda: json.loads(record_of("agreement", b)["terms"])["from_done"] == 2, seconds=30)
    broken = s.wait(lambda: record_of("agreement", b)["status"] == "broken" and record_of("agreement", b), seconds=hour_s * 3 + 20)
    s.expect("unpaid by the due hour, it is broken and both sides are told",
             bool(s.told(b, "they broke your agreement", "record")) and bool(s.told(a, "you broke your agreement", "record")), broken)

    # Lapsed and not taken: C and D agree and neither delivers; D's own terms are never taken up.
    s.act(c, {"do": "offer_terms", "target": {"id": d}, "item": "berries", "qty": 1, "want": "stone", "want_qty": 1})
    s.wait(lambda: record_of("agreement", c))
    s.act(d, {"do": "accept", "target": {"id": c}})
    s.wait(lambda: record_of("agreement", c)["status"] == "agreed")
    s.act(d, {"do": "offer_terms", "target": {"id": c}, "item": "stone", "qty": 1, "want": "fiber", "want_qty": 1})
    s.wait(lambda: s.wait(lambda: record_of("agreement", c)["status"] == "lapsed", seconds=hour_s * 3 + 20))
    s.expect("neither side delivering, it lapses and both are told",
             bool(s.told(c, "has lapsed", "record")) and bool(s.told(d, "has lapsed", "record")))
    s.wait(lambda: s.told(d, "did not take up your terms", "record"), seconds=hour_s * 3 + 20)
    s.expect("terms not accepted lapse and the proposer is told", True)

    # Demands: one paid with a give, one not paid. Refusing is not an act.
    s.call("grant_items", c, "berries", 3)
    s.act(a, {"do": "demand", "target": {"id": c}, "item": "berries", "qty": 2, "text": "the gate-due"})
    s.wait(lambda: s.told(c, "demands 2 berries of you", "record"))
    s.expect("a demand is told to its target, and onlookers see it", bool(s.wait(lambda: s.told(d, "demanded 2 berries of", "record"))))
    s.act(c, {"do": "give", "target": {"id": a}, "item": "berries", "qty": 2})
    met = s.wait(lambda: (record_of("demand", a) or {}).get("status") == "met" and record_of("demand", a), seconds=40)
    s.expect("a demand paid by a give is met and the demander told", bool(s.told(a, "paid the 2 berries you demanded", "record")), met)
    s.act(b, {"do": "demand", "target": {"id": d}, "item": "stone", "qty": 1})
    unpaid = s.wait(lambda: (record_of("demand", b) or {}).get("status") == "unpaid" and record_of("demand", b), seconds=hour_s * 2 + 20)
    s.expect("a demand not paid falls due unpaid; both are told",
             bool(s.told(b, "has not paid the 1 stone", "record")) and bool(s.told(d, "You did not pay", "record")), unpaid)
    records("after")
    s.expect("records are bounded: closed ones are dropped after their keep",
             bool(s.wait(lambda: not [r for r in records() if r["kind"] == "agreement" and r["by"] == a], seconds=hour_s * 3 + 30)))

    # Regard: the seed's stance records read by a relation filter. A resident of a community that
    # holds another as "rival town" waves at that town's resident, not at a neighbour.
    stances = [r for r in records("regard") if r["kind"] == "regard"]
    s.expect("the seed's regard records exist", len(stances) >= 10, len(stances))
    comm = {c["name"]: c["id"] for c in s.rows("SELECT id, name FROM community")}
    members = s.rows("SELECT community, member FROM membership")
    alive = {c["id"] for c in s.rows("SELECT id FROM character WHERE alive = true")}
    of = lambda name: [m["member"] for m in members if m["community"] == comm.get(name) and m["member"] in alive]
    brack, kettle = of("Brackenford"), of("Kettlebridge")
    s.expect("both towns have residents", len(brack) >= 2 and len(kettle) >= 1, (len(brack), len(kettle)))
    host, neighbour, rival = brack[0], brack[1], kettle[0]
    s.call("place_near", neighbour, host)
    s.call("place_near", rival, host)
    s.graph(rival, {"wait": 120})
    s.graph(neighbour, {"wait": 120})
    s.graph(host, {"first": [{"do": {"skill": "wave", "target": {"nearest": {"kind": "person", "relation": "rival town"}}}}, {"wait": 60}]})
    waved = s.wait(lambda: [r for r in s.rows(f"SELECT * FROM skill_use WHERE actor = {host}") if r["skill"] == "wave"], seconds=30)
    s.rows(f"SELECT * FROM skill_use WHERE actor = {host}", "regard-wave")
    s.expect("a relation filter reads the community's regard", any(r.get("target") == rival for r in waved), waved)
    s.call("install_script", (ROOT / "living/scripts/skills.rhai").read_text())


def answers(s):
    """Accept and decline name what they answer (docs/WORLD_RULES.md, "Answering"): a trade
    offer (`"offer": id`) or a proposal of terms (`"record": id`). Named, exactly that is taken
    or refused with the reason; without a name, accept takes what it always took (terms first,
    then the trade). Decline ends the offer or proposal, its maker is told (kind `record`) and
    an onlooker sees it."""
    a, b, c, d = s.people(4)
    for x in (b, c, d):
        s.call("place_near", x, a)
    s.call("grant_items", a, "berries", 6)
    s.call("grant_items", b, "wood", 6)

    def offer_of(maker):
        rows = [o for o in s.rows("SELECT * FROM trade_offer") if o["from"] == maker]
        return rows[0] if rows else None

    def proposal_of(maker, to):
        rs = [r for r in s.rows("SELECT * FROM record") if r["kind"] == "agreement" and r["by"] == maker]
        rs = [r for r in rs if any(p["party"] == to for p in s.rows(f"SELECT * FROM record_party WHERE record = {r['id']}"))]
        return max(rs, key=lambda r: r["id"]) if rs else None

    def refused(actor, words, since):
        return [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {actor}")
                if r["at_ms"] >= since and "did not work out" in r["text"] and words in r["text"]]

    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    # A proposes terms to B and offers a trade too: B accepts the trade by its id, though the
    # terms stand (before, an accept toward A took the terms first).
    s.act(a, {"do": "offer_terms", "target": {"id": b}, "item": "berries", "qty": 2, "want": "wood", "want_qty": 3})
    terms = s.wait(lambda: proposal_of(a, b))
    s.act(a, {"do": "offer", "target": {"id": b}, "item": "berries", "qty": 2, "want": "wood", "want_qty": 1})
    trade = s.wait(lambda: offer_of(a))
    s.rows("SELECT * FROM trade_offer", "standing")
    wood0 = s.inventory(a).get("wood", 0)
    s.act(b, {"do": "accept", "target": {"id": a}, "offer": trade["id"]})
    s.wait(lambda: offer_of(a) is None, seconds=20)
    s.expect("accept with an offer id takes that trade, though terms stand",
             s.inventory(a, "after-named-accept").get("wood", 0) == wood0 + 1 and proposal_of(a, b)["status"] == "offered", proposal_of(a, b))

    # Wrong references are refused with the rules' reasons.
    t0 = now()
    s.act(b, {"do": "accept", "target": {"id": a}, "offer": trade["id"]})
    s.expect("an offer already taken is refused: gone", bool(s.wait(lambda: refused(b, "that offer is gone", t0), seconds=20)))
    s.act(a, {"do": "offer", "target": {"id": b}, "item": "berries", "qty": 1, "want": "wood", "want_qty": 1})
    first = s.wait(lambda: offer_of(a))
    s.act(a, {"do": "offer", "target": {"id": b}, "item": "berries", "qty": 3, "want": "wood", "want_qty": 1})
    s.wait(lambda: (offer_of(a) or {}).get("id", first["id"]) != first["id"])
    t0 = now()
    s.act(b, {"do": "accept", "target": {"id": a}, "offer": first["id"]})
    s.expect("an offer replaced since is refused with the new terms", bool(s.wait(lambda: refused(b, "they have changed their offer: now their 3 berries for your 1 wood", t0), seconds=20)))
    t0 = now()
    s.act(c, {"do": "accept", "target": {"id": a}, "offer": offer_of(a)["id"]})
    s.expect("someone else's offer is refused: not addressed to you", bool(s.wait(lambda: refused(c, "that offer is not addressed to you", t0), seconds=20)))
    t0 = now()
    s.act(b, {"do": "accept", "target": {"id": a}, "record": terms["id"] + 100000})
    s.expect("a proposal no longer there, with other terms standing, is refused with those terms",
             bool(s.wait(lambda: refused(b, "they have changed their terms: now you give 3 wood, they give 2 berries", t0), seconds=20)))
    t0 = now()
    s.act(a, {"do": "accept", "target": {"id": b}, "record": terms["id"]})
    s.expect("one's own proposal is refused: not addressed to you", bool(s.wait(lambda: refused(a, "that proposal is not addressed to you", t0), seconds=20)))

    # Decline the standing trade by its id: it ends, A is told, D (beside them) sees it.
    standing = offer_of(a)
    t0 = now()
    s.act(b, {"do": "decline", "target": {"id": a}, "offer": standing["id"]})
    s.wait(lambda: offer_of(a) is None, seconds=20)
    told = s.wait(lambda: s.told(a, "declined your offer of 3 berries for 1 wood.", "record"), seconds=20)
    s.expect("decline ends the offer and its maker is told", offer_of(a) is None and bool(told), told)
    seen = s.wait(lambda: s.told(d, "turned down", "record"), seconds=20)
    s.expect("an onlooker sees the decline", bool(seen), seen)
    s.expect("the decline is the decliner's own outcome", bool(s.wait(lambda: s.told(b, "eclined", "act"), seconds=10)),
             s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {b}", "decliner"))

    # Decline the terms by their record id: declined, closed, the proposer told.
    s.act(b, {"do": "decline", "target": {"id": a}, "record": terms["id"]})
    closed = s.wait(lambda: (lambda r: r if r and r["status"] == "declined" else None)(proposal_of(a, b)), seconds=20)
    s.expect("decline closes the proposal as declined", closed and not closed["open"], closed)
    s.expect("the proposer is told the terms were declined", bool(s.wait(lambda: s.told(a, "declined your terms: you give 2 berries, they give 3 wood.", "record"), seconds=20)))
    t0 = now()
    s.act(b, {"do": "accept", "target": {"id": a}, "record": terms["id"]})
    s.expect("a declined proposal cannot be accepted after", bool(s.wait(lambda: refused(b, "that proposal was declined", t0), seconds=20)))
    t0 = now()
    s.act(b, {"do": "accept", "target": {"id": a}, "record": terms["id"] + 100000})
    s.expect("a proposal that does not exist, nothing standing, is refused: gone", bool(s.wait(lambda: refused(b, "that proposal is gone", t0), seconds=20)))
    t0 = now()
    s.act(b, {"do": "decline", "target": {"id": a}})
    s.expect("decline with nothing standing is refused", bool(s.wait(lambda: refused(b, "they have no standing offer for you", t0), seconds=20)))

    # Without a reference, accept is what it was: terms first (C proposes to D and offers a
    # trade; D's plain accept agrees the terms and leaves the trade standing).
    s.call("grant_items", c, "berries", 2)
    s.act(c, {"do": "offer_terms", "target": {"id": d}, "item": "berries", "qty": 1, "want": "stone", "want_qty": 1})
    s.wait(lambda: proposal_of(c, d))
    s.act(c, {"do": "offer", "target": {"id": d}, "item": "berries", "qty": 1, "want": "wood", "want_qty": 1})
    s.wait(lambda: offer_of(c))
    s.act(d, {"do": "accept", "target": {"id": c}})
    agreed = s.wait(lambda: (lambda r: r if r and r["status"] == "agreed" else None)(proposal_of(c, d)), seconds=20)
    s.expect("a plain accept takes the terms first, as before", agreed and offer_of(c) is not None, {"terms": agreed, "trade": offer_of(c)})
    # And a plain decline then ends the trade (the one a plain accept would take now).
    s.act(d, {"do": "decline", "target": {"id": c}})
    s.wait(lambda: offer_of(c) is None, seconds=20)
    s.expect("a plain decline ends what a plain accept would take", offer_of(c) is None and bool(s.told(c, "declined your offer of 1 berries for 1 wood.", "record")))
    s.rows("SELECT * FROM record", "records-after")


# Remains lie 3 game hours here: 90 real seconds on the 12-minute day (`remains_h`, turned into
# real time for the world's day by the engine).
REMAINS_H = 3


def carcass_law(kind):
    """What the shipped script gives a kind's remains: the `carcass` trait of its row in
    `kinds()` (read by the `carcass(kind)` law)."""
    src = (ROOT / "living/scripts/skills.rhai").read_text()
    m = re.search(r'name:\s*"%s"[^\n]*?carcass:\s*#\{([^}]*)\}' % kind, src)
    return {k: int(v) for k, v in re.findall(r"(\w+):\s*(\d+)", m.group(1))} if m else {}


def remains(s):
    """Every death leaves remains with the `carcass` law's items; a kill feeds nobody by itself;
    any creature beside the remains takes from them; they are gone after `remains_h` (game hours); a wander
    keeps its heading (the `motion` law's `wander_turn`, `wander_keep_s`). Needs a world with deer and wolves (stage1-acts)."""
    src = compose((ROOT / "living/scripts/skills.rhai").read_text(), {"remains_h": f"fn remains_h(kind) {{ {REMAINS_H}.0 }}"})
    s.call("install_script", src)
    for c in s.rows("SELECT id FROM character WHERE alive = true"):
        s.graph(c["id"], {"wait": 600})
    deer = [c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'deer' AND alive = true")]
    wolves = [c["id"] for c in s.rows("SELECT id FROM character WHERE kind = 'wolf' AND alive = true")]
    s.expect("world has two deer and three wolves", len(deer) >= 2 and len(wolves) >= 3, {"deer": deer, "wolves": wolves})
    law = carcass_law("deer")
    s.expect("the carcass law gives a deer meat and hide", law.get("meat", 0) > 0 and law.get("hide", 0) > 0, law)

    def remains_of(victim, label=None):
        rows = s.rows(f"SELECT * FROM structure WHERE kind = 'remains' AND owner = {victim}", label)
        return rows[0] if rows else None

    def held(structure):
        return {r["item"]: r["qty"] for r in s.rows(f"SELECT item, qty FROM inventory WHERE owner = {(1 << 40) | structure}")}

    # A death that is no kill (an admin's) leaves remains too, due under the law.
    a = deer[0]
    s.call("kill", a, "verify-core remains")
    r_a = s.wait(lambda: remains_of(a, "admin-death-remains"), seconds=10)
    s.expect("a deer's death leaves remains holding the carcass law's items", held(r_a["id"]) == law, held(r_a["id"]))
    rot = s.rows(f"SELECT * FROM rot WHERE structure = {r_a['id']}", "admin-death-rot")
    s.expect("its remains are due after the remains_h law, in real time for the day", len(rot) == 1 and rot[0]["due_ms"] - r_a["built_ms"] == REMAINS_H * s.rows("SELECT day_ms FROM world")[0]["day_ms"] // 24, rot)

    # A wolf's kill: the carcass goes into the remains, not into the killer's pack. Pick a deer
    # far from the first carcass so both wolves take from this kill under `nearest remains`.
    deer_at = {d["id"]: (d["x"], d["y"]) for d in s.rows("SELECT id, x, y FROM body") if d["id"] in deer[1:]}
    b = max(deer[1:], key=lambda d: math.dist(deer_at[d], (r_a["x"], r_a["y"])))
    killer, other, walker = wolves[0], wolves[1], wolves[2]
    s.call("place_near", killer, b)
    before = s.inventory(killer, "killer-before")
    s.graph(killer, {"first": [{"do": "attack", "target": {"id": b}}, {"wait": 1}]})
    r_b = s.wait(lambda: remains_of(b, "kill-remains"), seconds=150, every=1)
    s.graph(killer, {"wait": 600})
    victim = s.rows(f"SELECT alive, cause FROM character WHERE id = {b}", "kill-victim")[0]
    s.expect("the wolf killed the deer", not victim["alive"] and "killed by" in victim["cause"], victim)
    after = s.inventory(killer, "killer-after")
    s.expect("a kill puts nothing in the killer's pack", after.get("meat", 0) == before.get("meat", 0) and after.get("hide", 0) == before.get("hide", 0), {"before": before, "after": after})
    s.expect("the kill's remains hold the carcass law's items", held(r_b["id"]) == law, held(r_b["id"]))

    # The killer and another wolf both take meat from the one carcass.
    s.call("place_near", other, killer)
    for w in (killer, other):
        s.graph(w, {"first": [{"if": {"not": {"has": {"item": "meat"}}}, "then": {"do": "take", "target": {"nearest": "remains"}, "item": "meat"}}, {"wait": 2}]})
    s.wait(lambda: all(s.inventory(w).get("meat", 0) >= 1 for w in (killer, other)), seconds=30, every=1)
    left = held(r_b["id"])
    s.expect("two wolves take meat from one kill", left.get("meat", 0) == law["meat"] - 2, {"left": left, "killer": s.inventory(killer, "killer-took"), "other": s.inventory(other, "other-took")})
    for w in (killer, other):
        s.graph(w, {"wait": 600})

    # A wander keeps roughly its heading between waits (the wander laws).
    s.graph(walker, {"seq": [{"do": "wander"}, {"wait": 3}]})
    stops, last = [], None
    end = time.monotonic() + 75
    while time.monotonic() < end:
        b_ = s.rows(f"SELECT x, y, vx, vy FROM body WHERE id = {walker}")[0]
        if b_["vx"] == 0 and b_["vy"] == 0 and (last is None or math.dist(last, (b_["x"], b_["y"])) > 1.5):
            last = (b_["x"], b_["y"])
            stops.append(last)
        time.sleep(0.5)
    s.graph(walker, {"wait": 600})
    legs = [math.atan2(q[1] - p_[1], q[0] - p_[0]) for p_, q in zip(stops, stops[1:])]
    turns = [abs((b2 - b1 + math.pi) % (2 * math.pi) - math.pi) for b1, b2 in zip(legs, legs[1:])]
    kept = sum(t <= 1.6 for t in turns)
    (s.out / f"{s.name}-wander.json").write_text(json.dumps({"stops": stops, "turns_rad": turns}, indent=2) + "\n")
    # Uniform random headings would turn by at most 1.6 rad about half the time.
    s.expect("a wander keeps its heading between waits", len(turns) >= 5 and kept >= 0.8 * len(turns), {"turns": len(turns), "within_1.6_rad": kept})

    # Remains are gone once due, with what was left in them (housekeeping runs each minute).
    due = rot[0]["due_ms"]
    wait_s = max(0, due - s.rows("SELECT last_ms FROM clock")[0]["last_ms"]) / 1000 + 70
    s.wait(lambda: remains_of(a) is None, seconds=wait_s + 30, every=5)
    s.expect("remains are gone after their time, with their items and rot row",
             remains_of(a, "expired") is None and not held(r_a["id"]) and not s.rows(f"SELECT * FROM rot WHERE structure = {r_a['id']}"), r_a)
    s.call("install_script", (ROOT / "living/scripts/skills.rhai").read_text())


def sex_seen_bound(s):
    """What a mind remembers of a person's body (`sex_seen`) is bounded like the knowledge it
    belongs to (growth-fix-2): a minded observer that made out two people at full sight holds a
    row for each; when one of them dies, the rows about them go once their remains are gone
    (`remains_h`, short here), and the row about the living one stays. Default seed."""
    src = compose((ROOT / "living/scripts/skills.rhai").read_text(), {"remains_h": f"fn remains_h(kind) {{ {REMAINS_H}.0 }}"})
    s.call("install_script", src)
    a, b, c = s.people(3)
    s.call("place_near", b, a)
    s.call("place_near", c, a)
    pair = lambda o, k, label=None: s.rows(f"SELECT * FROM sex_seen WHERE observer = {o} AND known = {k}", label)
    s.wait(lambda: pair(a, b) and pair(a, c), seconds=90, every=1)
    s.expect("a minded observer remembers the bodies of two people it made out", bool(pair(a, b, "seen-b")) and bool(pair(a, c, "seen-c")),
             {"b": pair(a, b), "c": pair(a, c)})
    s.call("kill", b, "verify-core sex_seen")
    remains = lambda label=None: s.rows(f"SELECT * FROM structure WHERE kind = 'remains' AND owner = {b}", label)
    r = s.wait(lambda: remains(), seconds=10)
    s.expect("the dead leaves remains", bool(r), r)
    s.expect("while the remains lie, the observer still remembers the dead's body", bool(pair(a, b, "seen-b-remains")), pair(a, b))
    rot = s.rows(f"SELECT * FROM rot WHERE structure = {r[0]['id']}", "rot")
    wait_s = max(0, rot[0]["due_ms"] - s.rows("SELECT last_ms FROM clock")[0]["last_ms"]) / 1000 + 70
    s.wait(lambda: not remains(), seconds=wait_s + 30, every=5)
    s.expect("the remains are gone after their time", not remains("expired"), remains())
    gone = s.rows(f"SELECT * FROM sex_seen WHERE known = {b}", "about-b-after")
    s.expect("with the remains gone, no one remembers the dead's body", not gone, gone)
    s.expect("the row about the living one stays", bool(pair(a, c, "seen-c-after")), pair(a, c))
    s.call("install_script", (ROOT / "living/scripts/skills.rhai").read_text())


FAM_CREATURE = 2 << 40


def familiar_regard(s):
    """What a character forgets first under the `familiar_regard` law, and the dead with their
    remains (familiar-cap, docs/BOUNDED_RETENTION.md §3.1; `brain::prune_familiar`). Default seed.
    The laws `familiar_limit` 16 (checked every 8 new rows) and `familiar_regard` on, set on the
    running world. O founds a community and K1 joins it (O knows K1's name); O's mind writes a
    relation about K2 (never named). K1, K2 and twelve strangers (batch 1) stand in O's sight on an
    open line, then go far off; after 95 s (past `FAMILIAR_KEEP_MS` and `SEEN_MS`) twelve more
    strangers (batch 2) come into sight, pushing O over the limit. Checks: O's rows about K1 and
    K2, and their `sex_seen` rows, stay; batch 1 strangers are forgotten (rows and `sex_seen`),
    batch 2 (in view) kept. A forgotten stranger X brought back is a first sight again (honest
    forgetting: a "For the first time you see" line naming X) and K1 is not. A cue on a forgotten
    stranger is refused "you do not remember seeing #N" (with the law off: "you have never seen
    #N"), one on K2 accepted. Then a batch 2 stranger Y is killed: under the law, once its remains
    are gone (`remains_h` 3 game hours, 90 s here) no one's `familiar` row about Y is left. The
    laws, the shipped script and the line are restored at the end."""
    line = clear_line(s)
    o, k1, k2, *crowd = s.people(27)
    batch1, batch2 = crowd[:12], crowd[12:]
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    try:
        familiar_regard_on(s, line, o, k1, k2, batch1, batch2)
    finally:
        set_law(s, "familiar_regard", False, check=False)
        set_law(s, "familiar_limit", 2048, check=False)
        s.call("install_script", shipped, check=False)
        off_the_line(s, line, [o, k1, k2, *crowd], dy=46)


def familiar_regard_on(s, line, o, k1, k2, batch1, batch2):
    s.call("place_at", o, *line[0])
    s.act(o, {"do": "found", "text": f"Verify Regard {o}"})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {o}"))
    s.call("place_near", k1, o)
    s.act(k1, {"do": "join", "target": {"id": o}})
    s.wait(lambda: s.rows(f"SELECT * FROM join_request WHERE asker = {k1}"))
    s.act(o, {"do": "welcome", "target": {"id": k1}})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {k1}"))
    s.call("mind_update", o, {"persona": None, "relations": [{"other": k2, "trust": 5, "affinity": 5, "label": "kind face", "note": "verification fixture: seen, never named"}],
                              "beliefs": None, "judgments": [], "places": [], "thought": None, "replace": False, "cues": None})
    set_law(s, "familiar_limit", 16)
    set_law(s, "familiar_regard", True)
    laws = {r["name"]: r["value"] for r in s.rows("SELECT * FROM law_override", "laws")}
    s.expect("the laws are set on the running world", str(laws.get("familiar_limit")).startswith("16") and str(laws.get("familiar_regard")) == "true", laws)
    fam = lambda: {r["thing"] - FAM_CREATURE for r in s.rows(f"SELECT thing FROM familiar WHERE actor = {o}") if r["thing"] >> 40 == 2}
    sex = lambda: {r["known"] for r in s.rows(f"SELECT known FROM sex_seen WHERE observer = {o}")}
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    spots = [(dx, dy) for dx in range(1, 8) for dy in (-1.5, 1.5)]
    # Phase 1: K1, K2 and batch 1 in O's sight.
    for who, (dx, dy) in zip([k1, k2, *batch1], spots):
        s.call("place_at", who, line[dx][0], line[dx][1] + dy)
    s.wait(lambda: {k1, k2, *batch1} <= fam(), seconds=40, every=2)
    s.wait(lambda: {k1, k2} <= sex(), seconds=20, every=2)
    seen1 = fam()
    s.rows(f"SELECT * FROM familiar WHERE actor = {o}", "familiar-phase1")
    s.expect("O made out K1, K2 and the twelve of batch 1 (familiar and sex_seen rows)", {k1, k2, *batch1} <= seen1 and {k1, k2} <= sex(), sorted(seen1))
    off_the_line(s, line, [k1, k2, *batch1], dy=44)
    time.sleep(95)
    # Phase 2: batch 2 in sight; O goes over the limit.
    for who, (dx, dy) in zip(batch2, spots):
        s.call("place_at", who, line[dx][0], line[dx][1] + dy)
    s.wait(lambda: set(batch2) <= fam(), seconds=40, every=2)
    time.sleep(4)
    after = fam()
    rows = s.rows(f"SELECT * FROM familiar WHERE actor = {o}", "familiar-phase2")
    forgotten = [x for x in batch1 if x not in after]
    s.expect("O is held near its limit (16, checked every 8 new rows)", len(rows) <= 16 + 8, len(rows))
    s.expect("K1 (its community: it knows the name) and K2 (a relation) are spared", {k1, k2} <= after, sorted(after))
    s.expect("batch 1's strangers, out of sight 95 s, are forgotten first (at least half)", len(forgotten) >= 6, {"forgotten": forgotten})
    s.expect("batch 2, in view, is kept", set(batch2) <= after, sorted(after))
    sx = sex()
    s.expect("what O saw of the forgotten strangers' bodies goes with them; K1's and K2's stays", not (set(forgotten) & sx) and {k1, k2} <= sx, sorted(sx))
    # A forgotten stranger X back in sight: a first sight again; K1 back: none.
    x = forgotten[0]
    t3 = now()
    s.call("place_at", x, line[8][0], line[8][1] - 1.5)
    s.call("place_at", k1, line[8][0], line[8][1] + 1.5)
    def firsts():
        return [r for r in s.rows(f"SELECT at_ms, subject, object, text FROM experience WHERE observer = {o}") if r["at_ms"] >= t3 and "first time you see" in r["text"]]
    again = s.wait(lambda: [r for r in firsts() if x in (r["subject"], r["object"])], seconds=30, every=2)
    s.rows(f"SELECT * FROM experience WHERE observer = {o}", "experiences-after-return")
    s.expect("the forgotten stranger X is a first sight again (honest forgetting)", bool(again), again)
    time.sleep(4)
    k1_lines = [r for r in s.rows(f"SELECT at_ms, subject, object, text FROM experience WHERE observer = {o}") if r["at_ms"] >= t3 and k1 in (r["subject"], r["object"])]
    s.expect("K1, remembered, is no first sight and no 'again after a long time'", not any("first time" in r["text"] or "after a long time" in r["text"] for r in k1_lines), k1_lines)
    # Cues: on a forgotten stranger refused in honest words, on K2 accepted.
    gone = next((g for g in forgotten[1:] if g not in fam()), None)
    s.expect("another forgotten stranger is still forgotten", gone is not None, forgotten)
    set_cues(s, o, [cue("goal:verify_regard_gone", who_id=gone), cue("goal:verify_regard_k2", who_id=k2)])
    refusals = {r["for_key"]: r["refused"] for r in s.rows(f"SELECT for_key, refused FROM cue WHERE actor = {o}", "cues-regard")}
    s.expect("a cue on a forgotten stranger: 'you do not remember seeing'", refusals.get("goal:verify_regard_gone") == f"you do not remember seeing #{gone}", refusals)
    s.expect("a cue on K2 (a relation) is accepted", refusals.get("goal:verify_regard_k2") == "", refusals)
    set_law(s, "familiar_regard", False)
    set_cues(s, o, [cue("goal:verify_regard_gone", who_id=gone), cue("goal:verify_regard_k2", who_id=k2)])
    refusals = {r["for_key"]: r["refused"] for r in s.rows(f"SELECT for_key, refused FROM cue WHERE actor = {o}", "cues-plain")}
    s.expect("with the law off the old words: 'you have never seen'", refusals.get("goal:verify_regard_gone") == f"you have never seen #{gone}", refusals)
    set_law(s, "familiar_regard", True)
    set_cues(s, o, [])
    # The dead: Y of batch 2 is killed; with its remains gone, no one is familiar with it.
    s.call("install_script", compose((ROOT / "living/scripts/skills.rhai").read_text(), {"remains_h": f"fn remains_h(kind) {{ {REMAINS_H}.0 }}"}))
    y = batch2[0]
    s.call("kill", y, "verify-core familiar_regard")
    remains = lambda label=None: s.rows(f"SELECT * FROM structure WHERE kind = 'remains' AND owner = {y}", label)
    r = s.wait(lambda: remains(), seconds=10)
    about = lambda label=None: s.rows(f"SELECT * FROM familiar WHERE thing = {FAM_CREATURE | y}", label)
    s.expect("while Y's remains lie, those who saw it are still familiar with it", bool(about("about-y-remains")), len(about()))
    rot = s.rows(f"SELECT * FROM rot WHERE structure = {r[0]['id']}", "rot")
    wait_s = max(0, rot[0]["due_ms"] - now()) / 1000 + 30
    s.wait(lambda: not remains(), seconds=wait_s + 30, every=5)
    s.expect("with Y's remains gone, no one's familiar row about Y is left", not about("about-y-after"), about())


def family_laws(s):
    """The laws of starting a family and of the longing for a child (docs/TRIALS.md, "Births
    that keep a settlement's numbers"). An installed overlay sets `conceive_roof` true and
    `conceive_food` 6: two fresh adults in the open are refused for the roof, then (by a
    shelter) for the food they carry, then, carrying 3 berries each, start a family. Then laws()
    with `longing_after_min` 0.1 and `longing_food` 3: by day, a calm adult carrying 4 berries
    feels the longing for a child and one carrying nothing does not, until `longing_food` is 0.
    The shipped script is installed again at the end."""
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    a, b, c, d = s.people(4)
    built = [(r["x"], r["y"]) for r in s.rows("SELECT x, y FROM structure", "structures")]
    line = open_line(s, avoid=built)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    for who, at in ((a, 0), (b, 1), (c, 8), (d, 12)):
        s.call("place_at", who, *line[at])
        s.graph(who, {"first": [{"do": "rest"}]})
    try:
        s.call("install_script", compose(shipped, {"conceive_food": "fn conceive_food() { 6 }", "conceive_roof": "fn conceive_roof() { true }"}))
        for who in (a, b):
            for item, qty in s.inventory(who).items():
                if qty:
                    s.act(who, {"do": "drop", "item": item, "qty": qty})
        time.sleep(3)
        s.expect("the two carry no food", not any(s.inventory(a).values()) and not any(s.inventory(b).values()), [s.inventory(a), s.inventory(b)])
        s.act(a, {"do": "conceive", "target": {"id": b}})
        roof = s.wait(lambda: s.told(a, "not under a roof"), seconds=20)
        s.expect("conceive_roof: refused in the open", bool(roof), roof)
        s.call("place_structure", a, "shelter")
        s.act(a, {"do": "conceive", "target": {"id": b}})
        food = s.wait(lambda: s.told(a, "not enough food put by"), seconds=20)
        s.expect("conceive_food: refused by a shelter with no food carried", "carry 0, a family needs 6" in food[-1]["text"], food[-1])
        s.call("grant_items", a, "berries", 3)
        s.call("grant_items", b, "berries", 3)
        s.act(a, {"do": "conceive", "target": {"id": b}})
        time.sleep(3)
        s.act(b, {"do": "conceive", "target": {"id": a}})
        expecting = s.wait(lambda: s.rows(f"SELECT * FROM expecting WHERE a = {a} OR b = {a}", "expecting"), seconds=20)
        s.expect("with 6 food between them and a roof, they start a family", bool(expecting), expecting)
        longing = shipped.replace("longing_after_min: 20.0, longing_food: 0.0", "longing_after_min: 0.1, longing_food: LONGING_FOOD")
        s.expect("the shipped laws() has the longing values", longing != shipped)
        # Empty-handed before the law can make the longing felt (it is a rising edge: felt
        # once while it holds, so a moment with food in hand would already count).
        for item, qty in s.inventory(d).items():
            if qty:
                s.act(d, {"do": "drop", "item": item, "qty": qty})
        s.wait(lambda: not any(s.inventory(d).values()), seconds=20)
        s.call("grant_items", c, "berries", 4)
        s.call("install_script", longing.replace("LONGING_FOOD", "3.0"))
        hour, day = world_hour(s)
        if hour >= 19.5 or hour < 6:
            wait_s = ((6 - hour) % 24) / 24 * day / 1000 + 5
            print(f"Waiting {wait_s:.0f} s for day (world hour {hour:.1f}).", flush=True)
            time.sleep(wait_s)
        felt = s.wait(lambda: s.told(c, "You long for", kind="feeling"), seconds=90, every=2)
        s.expect("longing_food 3: an adult carrying 4 food longs for a child", bool(felt), felt)
        time.sleep(20)
        s.expect("longing_food 3: an adult carrying nothing does not", not s.told(d, "You long for", kind="feeling"), s.inventory(d))
        s.call("install_script", longing.replace("LONGING_FOOD", "0.0"))
        felt = s.wait(lambda: s.told(d, "You long for", kind="feeling"), seconds=90, every=2)
        s.expect("longing_food 0: the same adult then longs for a child", bool(felt), felt)
        s.rows(f"SELECT * FROM experience WHERE observer = {c} OR observer = {d}", "longing-experiences")
    finally:
        s.call("install_script", shipped)


def tile_grid(s):
    """This world's tiles: (width, height, bytes), and whether a tile can be walked."""
    w = s.rows("SELECT width, height FROM world")[0]
    W, H = w["width"], w["height"]
    tiles = bytearray(W * H)
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        for k, t in enumerate(data):
            x, y = cx * 16 + k % 16, cy * 16 + k // 16
            if x < W and y < H:
                tiles[y * W + x] = t
    return W, H, lambda x, y: 0 <= x < W and 0 <= y < H and tiles[int(y) * W + int(x)] not in (2, 4, 7, 8, 9)


def open_ray(s, length):
    """Points 0, 1, ..., `length` metres along a straight ray in any of 32 directions, over open
    ground with nothing that blocks sight on it or beside it (a small map has no long east-west
    line)."""
    W, H, walk = tile_grid(s)
    for k in range(32):
        t = k * math.pi / 16
        dx, dy = math.cos(t), math.sin(t)
        for y in range(4, H - 4, 3):
            for x in range(4, W - 4, 3):
                pts = [(x + 0.5 + dx * i, y + 0.5 + dy * i) for i in range(length + 1)]
                if all(walk(px + ox, py + oy) for px, py in pts for ox, oy in ((0, 0), (-dy, dx), (dy, -dx))):
                    return pts
    raise RuntimeError(f"no open {length} m ray on this map")


def law_number(src, fn, key=None):
    """A number a law gives, read from the overlay's source (`fn known_within() { 24.0 }`, or
    one arm of `sight_in`)."""
    body = re.search(r"fn " + fn + r"\([^)]*\) \{(.*?)\}\n", src, re.S).group(1)
    arm = (r"_ => " if key == "_" else r'"' + key + r'" => ') if key else ""
    m = re.search(arm + r"([0-9.]+)", body)
    return float(m.group(1))


def laws(s):
    """A world created from a seed with its own laws (a `laws_file` overlay, docs/CULLET_RULES.md;
    the `cullet-laws` seed): its day length is the seed's, its laws are the composed overlay, its
    need rates are written per game hour and turned into real time for its day, and its sight is
    the overlay's: by day far (figures seen to the day sight), names only within the knowing
    distance, and at night the dark's sight, lamplight and a carried light. Then a body outside
    on an ordinary night. Waits for the real night (no clock is changed)."""
    w = s.rows("SELECT * FROM world", "world")[0]
    seed = json.loads((ROOT / "living/seeds" / f"{json.loads((s.out / 'state.json').read_text())['seed']}.json").read_text())
    src = (ROOT / "living/seeds" / seed["laws_file"]).read_text()
    s.expect("the world's day is the seed's day_minutes", w["day_ms"] == round(seed["day_minutes"] * 60000), {"day_ms": w["day_ms"], "day_minutes": seed["day_minutes"]})
    script = s.rows("SELECT name, revision, source FROM script")[0]
    # The authority appends the world's own law values (the seed's `rules`) after the overlay
    # (`install_script.WORLD_LAW_MARK`); the overlay is what comes before them.
    from install_script import without_world_laws  # noqa: E402
    over = without_world_laws(script["source"]).split("// ---- floor overlay ----", 1)
    s.expect("the installed script is the shipped one with the seed's laws composed over it",
             len(over) == 2 and over[1].strip() == src.strip() and "fn base_rates(a)" in over[0] and "fn base_senses(a)" in over[0], {"revision": script["revision"]})
    hour_ms = w["day_ms"] / 24
    day, dark, torch = law_number(src, "sight_in", "day"), law_number(src, "sight_in", "_"), law_number(src, "sight_in", "torch")
    known, lamp_seen, carried = law_number(src, "known_within"), law_number(src, "lamplight_seen"), law_number(src, "carried_light_seen")

    # Rates: a person awake by day under the law's per-hour numbers, in real minutes.
    a = s.people(1)[0]
    s.wait(lambda: s.vitals(a)["hunger_rate"] > 0)
    v = s.vitals(a, "awake-vitals")
    g = s.rows(f"SELECT genes FROM genome WHERE id = {a}")
    genes = json.loads(g[0]["genes"]) if g else {}
    per_min = 60000 / hour_ms
    want_h = law_number(src, "hunger_awake") * per_min * genes.get("appetite", 1.0)
    want_e = -abs(law_number(src, "energy_awake")) * per_min / genes.get("endurance", 1.0)
    s.expect("need rates are the law's per game hour, in real time for this day", abs(v["hunger_rate"] - want_h) < 0.02 and abs(v["energy_rate"] - want_e) < 0.02,
             {"hunger_rate": v["hunger_rate"], "want": want_h, "energy_rate": v["energy_rate"], "want_energy": want_e, "genes": genes})

    # A player and figures on one open line.
    st = json.loads((s.out / "state.json").read_text())
    verify = [str(ROOT / ".agents/skills/verify/scripts/verify.py")]
    # A player of an earlier attempt on this run keeps its living character.
    subprocess.run(["python3", *verify, "player", "--run", st["run"], "join", "Watcher"], check=False, capture_output=True)
    st = json.loads((s.out / "state.json").read_text())
    viewer = st["identity"]
    # A call as the player hands back a character the world's minds took over meanwhile.
    subprocess.run(["python3", *verify, "player", "--run", st["run"], "move", "0", "0"], check=False, capture_output=True)
    me = s.wait(lambda: next(iter(s.rows(f"SELECT id FROM character WHERE controller = 0x{viewer}")), None))["id"]
    span = int(day) + 6
    line = open_ray(s, span)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    near, mid, far, beyond = 10, int(known) + 6, int(day) - 2, int(day) + 4
    figures = s.people(4)
    for f in figures:
        s.graph(f, {"wait": 300})
    talker = figures[0]
    name = s.rows(f"SELECT name FROM character WHERE id = {talker}")[0]["name"]

    def place(at):
        s.call("place_at", me, *line[0])
        for f, d in zip(figures, at):
            x, y = d if isinstance(d, tuple) else line[d]
            s.call("place_at", f, x, y)

    def scene(label, seconds=3):
        # A call as the player keeps its person present: after the `takeover_s` law (30 s)
        # without one the world's minds take the character over and nobody is swept for it.
        subprocess.run(["python3", *verify, "player", "--run", st["run"], "move", "0", "0"], check=False, capture_output=True)
        time.sleep(seconds)
        seen = {r["body"] for r in s.rows(f"SELECT body FROM perceived WHERE viewer = 0x{viewer}", f"perceived-{label}")}
        shown = {r["body"]: r for r in s.rows(f"SELECT body, name, label, band FROM projected WHERE viewer = 0x{viewer}", f"projected-{label}")}
        return seen, shown

    def hour():
        return world_hour(s)[0]
    dark_now = 21.0 <= hour() or hour() < 5.0
    if dark_now:
        # Started at night (a rerun): the day checks need the world's morning.
        print("SKIP the day checks: it is night; launch afresh for them", flush=True)
    else:
        # The talker says its name beside the player: the player knows it from then on.
        place([3, mid, far, beyond])
        s.graph(talker, {"seq": [{"say": f"I am {name}."}, {"wait": 300}]})
        s.wait(lambda: s.rows(f"SELECT * FROM acquaintance WHERE observer = {me} AND known = {talker}"), seconds=20)
        seen, shown = scene("day")
        s.expect(f"by day figures are seen to {day:g} m", {talker, figures[1], figures[2]} <= seen and figures[3] not in seen,
                 {"seen": sorted(seen), "at": {figures[1]: mid, figures[2]: far, figures[3]: beyond}})
        s.expect(f"a figure beyond {known:g} m is not known (no name, no health band)", shown.get(figures[1], {}).get("band") == 255 and not shown.get(figures[1], {}).get("name"), shown.get(figures[1]))
        place([int(known) - 4, mid, far, beyond])
        seen, shown = scene("known-near", 2)
        s.expect(f"someone one knows is named within {known:g} m", shown.get(talker, {}).get("name") == name and shown.get(talker, {}).get("band", 255) != 255, shown.get(talker))
        place([int(known) + 4, mid, far, beyond])
        seen, shown = scene("known-far", 2)
        s.expect(f"and only a figure beyond {known:g} m", talker in seen and shown.get(talker, {}).get("name") == "" and shown.get(talker, {}).get("label") != name, shown.get(talker))

    # The night: fully dark an hour after dusk.
    print("Waiting for full dark (21:00 by the world's clock); no clock is changed.", flush=True)
    s.wait(lambda: 21.0 <= hour() or hour() < 5.0, seconds=int(16 * hour_ms / 1000) + 60, every=10)
    # The lamp and an open line of sight from it.
    lamp = next(iter(s.rows("SELECT x, y FROM structure WHERE kind = 'lamp'")), None)
    W, H, walk = tile_grid(s)
    def clear(a, b):
        n = int(math.dist(a, b) * 2) + 1
        return all(walk(a[0] + (b[0] - a[0]) * i / n, a[1] + (b[1] - a[1]) * i / n) for i in range(n + 1))
    lit = None
    if lamp:
        far_lit = (lamp_seen + dark) / 2
        for k in range(32):
            t = k * math.pi / 16
            o = (lamp["x"] + 1.5 * math.cos(t), lamp["y"] + 1.5 * math.sin(t))
            e = (o[0] + far_lit * math.cos(t), o[1] + far_lit * math.sin(t))
            if clear(o, e) and walk(*o) and walk(*e):
                lit = (o, e)
                break
    s.expect("the seed has a lamp with an open line of sight from it", lit is not None, lamp)
    gap = int((dark + torch) / 2)
    s.call("grant_items", figures[2], "torch", 1)
    place([gap - 4, gap + 2, int(carried) - 4, beyond])
    seen, shown = scene("night")
    s.expect(f"in the dark one sees {dark:g} m: {gap - 4} m seen, {gap + 2} m not", figures[0] in seen and figures[1] not in seen, {"seen": sorted(seen)})
    s.expect(f"a figure carrying a light is seen from {carried:g} m", figures[2] in seen, {"seen": sorted(seen), "at": int(carried) - 4})
    (o, e) = lit
    s.call("place_at", figures[3], *o)
    s.call("place_at", me, *e)
    seen, shown = scene("lamplight")
    d = math.dist(o, e)
    s.expect(f"someone standing in lamplight is seen from {lamp_seen:g} m ({d:.0f} m off, beyond the dark's {dark:g})", figures[3] in seen, {"seen": sorted(seen), "dist": d})
    # The same distance from the player the other way, far from any light: not seen.
    mirror = (2 * e[0] - o[0], 2 * e[1] - o[1])
    if walk(*mirror) and clear(e, mirror):
        s.call("place_at", figures[3], *mirror)
        seen, shown = scene("dark-same-distance")
        s.expect("the same distance off in the dark, away from the lamp, is not seen", figures[3] not in seen, {"seen": sorted(seen), "at": mirror})
    else:
        print("SKIP the mirrored dark spot is not open ground with a clear line", flush=True)

    # An ordinary night outside: no cold harm and no cold tiring under these laws.
    out = s.people(1)[0]
    s.graph(out, {"first": [{"do": "rest"}]})
    s.wait(lambda: s.vitals(out)["rate_key"] & 2, seconds=60)
    night = s.vitals(out, "night-out")
    s.expect("an ordinary night outside costs no health", night["hp_rate"] >= 0, night)


def audience(s):
    """Who heard a line (the `speech_audience` law; perceive.rs `speak`, the private `audience`
    table; on by default since 2026-11-11). With the law turned off a line writes nothing. On,
    a line writes one row: each person who heard it (within hearing, not beyond), the distance to
    them and how far off the speaker's facing they stood; a row older than 60 s is deleted by the
    next line. The shipped script is installed again at the end."""
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    s.expect("the shipped laws() keeps who heard a line", shipped.count("speech_audience: true,") == 1)
    a, b, c, far = s.people(4)
    line = open_line(s)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    # West to east: the speaker, one 1 m east, one 4 m east, one 13 m east (beyond hearing).
    for who, at in ((a, 1), (b, 2), (c, 5), (far, 14)):
        s.call("place_at", who, *line[at])
        s.graph(who, {"wait": 120})
    s.act(a, {"do": "face", "target": {"id": c}})
    time.sleep(3)
    thought = {"kind": "verify", "summary": "verify-core audience", "detail": "", "latency_ms": 0, "tokens": 0, "model": "", "reference": "verify-core"}
    say = lambda text: (s.call("mind_say", a, text, 0, "", 0, thought), time.sleep(2.2))
    hearers = lambda row: {(h["id"] if isinstance(h, dict) else h[0]): (h["d"], h["off"]) if isinstance(h, dict) else (h[1], h[2]) for h in row["hearers"]}
    try:
        s.call("install_script", shipped.replace("speech_audience: true,", "speech_audience: false,"))
        time.sleep(2.2)
        say("verify audience while the law is off")
        # The speaker's rows only: lines said earlier on a shared world (the gate's speech group runs
        # `say` and `heard_first` first) keep their rows until a later line comes 60 s on.
        s.expect("law off: a line writes no audience row", not s.rows(f"SELECT * FROM audience WHERE speaker = {a}", "audience-off"))
        s.call("install_script", shipped)
        time.sleep(2.2)
        say("verify audience while the law is on")
        rows = s.rows(f"SELECT * FROM audience WHERE speaker = {a}", "audience-on")
        s.expect("law on: one row for the line, said to no one", len(rows) == 1 and rows[0]["to"] == 0, rows)
        h = hearers(rows[0])
        s.expect("the hearers within hearing are in it, the one beyond is not", b in h and c in h and far not in h, h)
        s.expect("distances to the hearers", abs(h[b][0] - 1.0) < 0.4 and abs(h[c][0] - 4.0) < 0.4, h)
        s.expect("both stand ahead of the speaker, who faces east", h[b][1] < 0.35 and h[c][1] < 0.35, h)
        time.sleep(61)
        say("verify audience a minute later")
        later = s.rows(f"SELECT * FROM audience WHERE speaker = {a}", "audience-later")
        s.expect("a row older than a minute is deleted by the next line", [r["id"] for r in later] != [rows[0]["id"]] and rows[0]["id"] not in [r["id"] for r in later] and len(later) == 1, later)
    finally:
        s.call("install_script", shipped)


THOUGHT = {"kind": "deliberate", "summary": "verify-core say scene", "detail": "", "latency_ms": 0, "tokens": 0, "model": "fake", "reference": ""}


def say(s):
    """A graph's `say` to a person by id speaks, in every written form and through both install
    paths (admin `set_behavior`, and `mind_install` as a mind delivers it), like a `do` to the
    same id. A line that cannot be said yet waits for the speaker's turn instead of being lost:
    two installs back to back, or two lines in one sequence, are both spoken (before
    fix-graph-say-id the 2 s speaking limit refused the second, and the node's 45 s mark, set
    before speaking, then skipped it silently). A say that cannot be spoken (its listener out of
    sight) tells the speaker why, as other failed leaves do. A say node repeated in a looping
    graph is still paced to once per 45 s."""
    a, b, far = s.people(3)
    line = open_line(s)
    s.call("place_at", a, *line[4])
    s.call("place_at", b, *line[7])
    s.call("place_at", far, line[0][0] + 80, line[0][1])
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"speaker": a, "listener": b, "far": far, "hour": world_hour(s)}, indent=2) + "\n")
    hold = {"wait": 60}
    n = [0]

    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def lines(t0, label=None):
        return [r for r in s.rows(f"SELECT * FROM chronicle WHERE kind = 'speech' AND a = {a}", label) if r["at_ms"] >= t0]

    def install(path, node):
        if path == "set_behavior":
            s.graph(a, node)
        else:
            s.call("mind_install", a, json.dumps(node), "verify say", "", 0, 0, THOUGHT)
            s.rows(f"SELECT * FROM brain WHERE id = {a}", f"installed-graph-{a}-{time.time_ns()}")

    def heard(text, t0, seconds=8):
        try:
            return s.wait(lambda: [r for r in lines(t0) if text in r["text"]], seconds=seconds)
        except TimeoutError:
            return []

    forms = {
        "canonical": lambda t, to: {"say": {"text": t, "to": to}},
        "flat": lambda t, to: {"say": t, "to": to},
        "do": lambda t, to: {"do": "say", "text": t, "target": to},
        "do-object": lambda t, to: {"do": {"skill": "say", "text": t, "to": to}},
    }
    targets = {"id": {"id": b}, "bare-id": b, "nearest": {"nearest": {"kind": "person"}}}
    # Each line has words of its own. `mind_install` makes a mind's plan, whose say node does not
    # say nearly the line (shared-word Jaccard 0.6 or more) its speaker said to the same person
    # within 45 s (say-once, `speech::said_to_recently`); lines differing only in their number and
    # form ("Morning, line 14 (canonical, bare-id, mind_install).") were held back as repeats of
    # the last one spoken (8 of 12 on main 5655887af). Any two of these share under 0.3.
    phrases = [
        "Fresh bread waits beside ovens", "Cold rivers carry silver trout", "Winter wolves howl past midnight",
        "Golden barley sways under wind", "Tired horses drink from troughs", "Bright lanterns glow along alleys",
        "Old sailors mend torn nets", "Quiet monks copy ancient scrolls", "Heavy rain floods lower fields",
        "Young goats climb steep cliffs", "Smiths hammer glowing iron bars", "Merchants weigh copper coins carefully",
        "Pale moonlight touches distant hills", "Children chase painted kites", "Weavers spin blue wool slowly",
        "Hunters track deer through ferns", "Bees gather nectar among clover", "Potters shape wet clay bowls",
        "Owls watch mice beneath barns", "Farmers plough dark muddy soil", "Sparrows nest inside thatched roofs",
        "Fishermen haul crabs ashore early", "Shepherds count woolly lambs twice", "Candles flicker behind chapel windows",
    ]
    for path in ("set_behavior", "mind_install"):
        for form, make in forms.items():
            for tname, to in targets.items():
                n[0] += 1
                text = f"{phrases[n[0] - 1]} (line {n[0]}, {form}, {tname}, {path})."
                t0 = now()
                install(path, {"seq": [make(text, to), hold]})
                got = heard(text, t0)
                want_b = b if tname != "nearest" else None
                s.expect(f"{path} {form} to {tname} speaks", got and (want_b is None or got[0]["b"] == want_b), got[:1], fatal=False)
                time.sleep(2.5)

    # A do to the same id (the comparison in the report): wave, and strike where the seed has it.
    t0 = now()
    s.graph(a, {"seq": [{"do": "wave", "target": {"id": b}}, hold]})
    time.sleep(4)
    uses = [u for u in s.rows(f"SELECT * FROM skill_use WHERE actor = {a}", "wave-uses") if u["at_ms"] >= t0]
    s.expect("do wave to the same id acts", any(u["skill"] == "wave" and u["target"] == b for u in uses), uses[:2], fatal=False)

    # Two installs back to back: the second line comes within the speaking limit.
    first, second = "Back to back, first.", "Back to back, second."
    t0 = now()
    s.graph(a, {"seq": [{"say": {"text": first, "to": {"id": b}}}, hold]})
    s.graph(a, {"seq": [{"say": {"text": second, "to": {"id": b}}}, hold]})
    s.expect("back-to-back installs: the first line is spoken", heard(first, t0), lines(t0)[:2], fatal=False)
    s.expect("back-to-back installs: the second line is spoken too", heard(second, t0, 10), lines(t0, "back-to-back")[:3], fatal=False)
    time.sleep(2.5)

    # Two lines in one sequence.
    one, two = "Two lines: hello.", "Two lines: welcome to town."
    t0 = now()
    s.graph(a, {"seq": [{"say": {"text": one, "to": {"id": b}}}, {"say": {"text": two, "to": {"id": b}}}, hold]})
    s.expect("a sequence of two lines speaks the first", heard(one, t0), lines(t0)[:2], fatal=False)
    s.expect("a sequence of two lines speaks the second", heard(two, t0, 10), lines(t0, "two-lines")[:3], fatal=False)
    time.sleep(2.5)

    # Ids are not words: a line naming people by the `#<id>` a mind is shown them by is heard as
    # the speaker refers to them (`normalize::spoken_without_ids`, applied by `speech::speak`).
    # r2e's minds said three such lines (docs/TRIALS.md).
    idline = f"Watch out, #{b} is here, and the archer #{far} too."
    t0 = now()
    install("mind_install", {"seq": [{"say": {"text": idline, "to": {"id": b}}}, hold]})
    got = heard("Watch out,", t0)
    said_text = got[0]["text"] if got else ""
    s.expect("a line naming people by id is spoken without the ids", bool(got) and f"#{b}" not in said_text and f"#{far}" not in said_text and "and the archer too." in said_text, got[:1], fatal=False)
    told_b = [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {b}", "id-line-heard") if r["at_ms"] >= t0 and "Watch out," in r["text"]]
    s.expect("the listener hears it without the ids", len(told_b) >= 1 and all(f"#{b}" not in r["text"] and f"#{far}" not in r["text"] for r in told_b), told_b[:2], fatal=False)
    kept = [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}", "id-line-kept") if r["at_ms"] >= t0 and r["kind"] == "spoken_as"]
    s.expect("the speaker keeps what it wrote beside what was said (spoken_as)", len(kept) == 1 and idline in kept[0]["text"] and "and the archer too." in kept[0]["text"], kept, fatal=False)
    time.sleep(2.5)

    # Out of sight: not spoken, and the speaker is told why.
    lost = "Can you hear me over there?"
    t0 = now()
    s.graph(a, {"seq": [{"say": {"text": lost, "to": {"id": far}}}, hold]})
    time.sleep(5)
    s.expect("a line to someone out of sight is not spoken", not [r for r in lines(t0) if lost in r["text"]], lines(t0)[:2], fatal=False)
    told = [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}", "out-of-sight-feedback") if r["kind"] == "own" and r["at_ms"] >= t0 and lost in r["text"]]
    s.expect("the speaker is told the line could not be said", len(told) == 1, told, fatal=False)
    time.sleep(2.5)

    # Pacing: a say in a looping graph speaks once per 45 s, not every pass.
    paced = "Still here, still here."
    t0 = now()
    s.graph(a, {"first": [{"seq": [{"say": {"text": paced, "to": {"id": b}}}, {"wait": 2}]}]})
    time.sleep(12)
    said = [r for r in lines(t0, "paced") if paced in r["text"]]
    s.expect("a looping say is paced (spoken once in 12 s)", len(said) == 1 and " (×" not in said[0]["text"], said, fatal=False)

    if any(c["skill"] == "strike" for c in s.rows("SELECT skill FROM skill_card")):
        t0 = now()
        s.graph(a, {"seq": [{"do": "strike", "target": {"id": b}}, hold]})
        time.sleep(4)
        uses = [u for u in s.rows(f"SELECT * FROM skill_use WHERE actor = {a}", "strike-uses") if u["at_ms"] >= t0]
        s.expect("do strike to the same id acts", any(u["skill"] == "strike" and u["target"] == b for u in uses), uses[:2], fatal=False)
    s.graph(a, {"wait": 120})
    s.rows(f"SELECT * FROM experience WHERE observer = {a}", "speaker-experience")
    s.rows(f"SELECT * FROM chronicle WHERE kind = 'speech' AND a = {a}", "speech")
    # Off the shared open line: later scenes (doing) count who stands near its west end.
    for k, who in enumerate((a, b)):
        s.call("place_at", who, line[0][0] + 60 + 2 * k, line[0][1] + 40)



def alarms(s):
    """A body's alarms are the world's `status_of` law's (docs/WORLD_RULES.md, "The body: meters
    and statuses"): an overlay adds a status with an alarm to every body; a person the minds hold
    is told it once while it lasts (a `body` line), asked to think with its words ("Your body:
    …"), and told again only after it has ended and begun again. A meter naming a field the vitals
    row lacks is refused at install. The shipped script is installed again at the end."""
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    word = "You feel the verify alarm."
    status = 'fn status_of(a) { let out = base_status_of(a); out.push(#{ name: "verify", tone: "warn", text: "Verify", alarm: "%s", salience: 0.6, think: "always" }); out }' % word
    on = compose(shipped, {"status_of": status})
    a = s.people(1)[0]
    try:
        s.expect("the shipped law gives no such alarm", not s.told(a, word, "body"))
        s.call("install_script", on)
        s.wait(lambda: s.told(a, word, "body"), seconds=30)
        time.sleep(6)
        once = s.told(a, word, "body")
        s.expect("an alarm the law gives is told once while it lasts", len(once) == 1, once)
        reasons = s.rows(f"SELECT reason FROM deliberation WHERE actor = {a}", "alarm-requests")
        s.expect("think: always asks the mind to think, in the alarm's words", any(f"Your body: {word}" in r["reason"] for r in reasons), reasons)
        s.call("install_script", shipped)
        time.sleep(5)
        s.call("install_script", on)
        s.wait(lambda: len(s.told(a, word, "body")) >= 2, seconds=30)
        s.expect("ended and begun again, it is told again", len(s.told(a, word, "body")) == 2, s.told(a, word, "body"))
        # (a meter of its own name over a field the row lacks: `stamina` is a shipped meter
        # and a row field since stamina-1, so it no longer tests this)
        bad = compose(shipped, {"meters": 'fn meters() { base_meters() + [#{ name: "thirst", value: "thirst", max: 100.0 }] }'})
        r = s.call("install_script", bad, check=False)
        out = (r.stdout or "") + (r.stderr or "")
        s.expect("a meter naming a field the vitals row lacks is refused at install", r.returncode != 0 and "not a my_vitals field" in out, out[-300:])
    finally:
        s.call("install_script", shipped)


def sleeper(s):
    """A sleeping body's mind thinks only on what wakes it (perceive.rs `Wake`, the `slumber`
    table). Any other reason to think waits in its `slumber` row, through the moments between two
    sleeps of one rest, and is asked for, after "You woke up.", once the body wakes. Being
    attacked wakes it at once whoever plays it: the sleep stops, it is told why, and its mind is
    asked with the waking reason first and what waited after it. No mind runs here, so requests
    stay pending in `deliberation`."""
    a, b = s.people(2)
    marker = "verify sleeper thought"
    pending = lambda label=None: "\n".join(r["reason"] for r in s.rows(f"SELECT reason FROM deliberation WHERE actor = {a}", label))
    slumber = lambda label=None: s.rows(f"SELECT * FROM slumber WHERE actor = {a}", label)
    sleeping = lambda: [x for x in s.rows(f"SELECT skill FROM activity WHERE id = {a}") if x["skill"] == "sleep"]
    # A rest of short sleeps (5 s rested) with a think between them: the think comes in the gap,
    # where the body has no sleep act and still sleeps.
    s.graph(a, {"seq": [{"do": "sleep"}, {"think": marker}]})
    s.wait(lambda: slumber(), seconds=20)
    # (a think node asks once the deliberation clock has settled 45 s, brain.rs)
    s.wait(lambda: any(marker in r["reason"] for r in slumber()), seconds=90, every=1)
    row = slumber("deferred")[0]
    s.expect("a reason that arrives while asleep waits in slumber, not in deliberation", marker not in pending("pending-asleep"), row)
    s.wait(lambda: sleeping(), seconds=10)
    s.expect("the body sleeps on through the gap between two sleeps", bool(slumber()), row)
    # It wakes on its own (its graph gives it something else to do): told, and asked then.
    s.graph(a, {"wait": 120})
    s.wait(lambda: not slumber(), seconds=20)
    reason = s.wait(lambda: (lambda p: p if "You woke up." in p and marker in p else None)(pending("pending-woke")), seconds=20)
    s.expect("on waking, the waited reasons are asked after \"You woke up.\"", reason.index("You woke up.") < reason.index(marker), reason)
    s.expect("the sleeper is told it woke", bool(s.told(a, "You woke up.", "body")))
    # Asleep again, and attacked: woken at once with the attack as the reason.
    s.graph(a, {"seq": [{"do": "sleep"}, {"think": marker + " again"}]})
    # (a think node asks at most every 90 s, brain.rs)
    s.wait(lambda: any((marker + " again") in r["reason"] for r in slumber()), seconds=150, every=1)
    s.graph(b, {"wait": 120})
    s.call("place_near", b, a)
    # (an attack is graph behaviour, not a one-off act; the sleeper is the one beside it)
    s.graph(b, {"do": "attack", "target": {"nearest": "person"}})
    s.wait(lambda: s.told(a, "You woke up: ", "body"), seconds=30)
    reason = s.wait(lambda: (lambda p: p if "You woke up: " in p and "attacking you" in p else None)(pending("pending-attacked")), seconds=10)
    s.expect("an attack wakes a sleeper and its mind is asked why it woke", "attacking you" in reason.split("You woke up: ", 1)[1].split("\n")[0], reason)
    s.expect("what waited is asked with the waking reason", (marker + " again") in reason, reason)
    broke = [e for e in s.rows(f"SELECT text FROM experience WHERE observer = {a} AND kind = 'body'", "woken") if e["text"].startswith("You woke up: ")]
    s.expect("it is told it woke and why", "attacking you" in broke[0]["text"], broke)
    s.graph(b, {"wait": 120})
    s.graph(a, {"wait": 120})
    sleeper_cue(s)
    sleeper_sounds(s)


def sleeper_cue(s):
    """An attention cue does not wake a sleeper (a sleeping body is not watching): under `cues_on`,
    a cue of a sleeper's mind (an unknown person near its bed) that begins to match fires, and
    its thought waits in `slumber` like any other reason; no request is made and the body sleeps
    on. Woken, its mind is asked with the cue's line after "You woke up."."""
    line = clear_line(s)
    o, n = s.people(2)
    s.call("place_at", n, line[0][0] + 80, line[0][1] + 60)
    s.graph(n, {"wait": 300})
    s.call("place_at", o, *line[0])
    bed = {"name": "verify bed", "x": line[0][0], "y": line[0][1]}
    rows = lambda: s.rows(f"SELECT * FROM cue WHERE actor = {o}")
    slumber = lambda label=None: s.rows(f"SELECT * FROM slumber WHERE actor = {o}", label)
    pending = lambda label=None: "\n".join(r["reason"] for r in s.rows(f"SELECT reason FROM deliberation WHERE actor = {o}", label))
    try:
        set_law(s, "cues_on", True)
        set_cues(s, o, [cue("stance:verify_watch", who="unknown", at="verify bed", within=20.0)], [bed])
        s.wait(lambda: own_laws(s.rows).get("cues_on") == "true", 10)
        s.graph(o, {"seq": [{"do": "sleep"}]})
        s.wait(lambda: slumber(), seconds=20)
        s.call("place_at", n, line[2][0], line[2][1] + 1.0)
        s.wait(lambda: rows() and rows()[0]["fires"] >= 1, seconds=20)
        time.sleep(2)
        kept = slumber("cue-asleep")
        s.expect("a cue that matches for a sleeper fires and its thought waits in slumber", kept and WHY in kept[0]["reason"], kept)
        s.expect("no request is made while it sleeps", WHY not in pending("cue-pending-asleep"), pending())
        woken = [e for e in s.rows(f"SELECT text FROM experience WHERE observer = {o} AND kind = 'body'") if e["text"].startswith("You woke up: ")]
        s.expect("the cue does not wake the body", bool(slumber()) and not woken, woken)
        s.graph(o, {"wait": 300})
        reason = s.wait(lambda: (lambda p: p if "You woke up." in p and WHY in p else None)(pending("cue-pending-woke")), seconds=20)
        s.expect("woken, its mind is asked with the cue's line after \"You woke up.\"", reason.index("You woke up.") < reason.index(WHY), reason)
    finally:
        set_law(s, "cues_on", False, check=False)
        set_cues(s, o, [])
        s.graph(o, {"wait": 300})
        # (off the open line, so a later scene's cues and sight see no one of this one)
        off_the_line(s, line, [o, n], dy=56)


def sleeper_sounds(s):
    """What wakes a sleeper by sound (perceive::wakes): a sound at least `wake_loudness` loud (its
    spec's `loudness`: a way of speaking, a signal, a blow) within `wake_reach` metres, whoever
    plays the sleeper and whoever made the sound. A baby's cry wakes its parent and a stranger at
    the same distance; a quiet line does not wake, a called name does, and the quiet line is told
    on waking as heard while asleep; a fight 3 m away wakes, one beyond the reach does not.
    Needs a world with an infant (the infant fixture)."""
    babies = [c for c in s.rows("SELECT * FROM character WHERE stage = 0", "babies") if c["alive"] and c["kind"] == "person"]
    s.expect("a world with an infant (the infant fixture)", bool(babies), len(babies))
    baby = babies[0]
    parent = baby["parent_a"]
    line = open_line(s, 40)
    x0, y = line[0]
    park = lambda who, k: s.call("place_at", who, line[30 + k][0], y)
    adults = s.people(6)
    speaker, z_line, f1, f2, z_near, z_far = adults
    stranger = adults[0]
    for who in [baby["id"], parent] + adults:
        s.graph(who, {"wait": 120})
    for k, who in enumerate(adults):
        park(who, k)
    slumber = lambda who: s.rows(f"SELECT * FROM slumber WHERE actor = {who}")
    def sleep(who):
        s.graph(who, {"seq": [{"do": "sleep"}]})
        s.wait(lambda: slumber(who), seconds=20)
    def woke(who, words, seconds=60):
        def found():
            told = [e for e in s.rows(f"SELECT text FROM experience WHERE observer = {who} AND kind = 'body'") if e["text"].startswith("You woke up: ") and words in e["text"]]
            return told
        try:
            return s.wait(found, seconds=seconds, every=1)
        except TimeoutError:
            return []
    # A parent 3 m from its crying baby wakes.
    s.call("place_at", baby["id"], x0, y)
    s.call("place_at", parent, x0 + 3, y)
    sleep(parent)
    s.graph(baby["id"], {"do": {"skill": "signal", "item": "cry"}})
    told = woke(parent, "crying")
    s.graph(baby["id"], {"wait": 120})
    s.expect("a parent 3 m from its crying baby wakes, told why", bool(told), told)
    s.graph(parent, {"wait": 120})
    s.call("place_at", parent, line[36][0], y)
    # A stranger at the same distance wakes too (the cry comes again after 45 s at most).
    s.call("place_at", stranger, x0 + 3, y)
    sleep(stranger)
    s.graph(baby["id"], {"do": {"skill": "signal", "item": "cry"}})
    told = woke(stranger, "crying", seconds=75)
    s.graph(baby["id"], {"wait": 120})
    s.expect("a stranger 3 m from someone else's crying baby wakes too", bool(told), told)
    s.graph(stranger, {"wait": 120})
    park(stranger, 0)
    s.call("place_at", baby["id"], line[38][0], y)
    # A quiet line does not wake; a called name does, and the quiet line is then told as heard asleep.
    names = {c["id"]: c["name"] for c in s.rows("SELECT id, name FROM character")}
    s.call("place_at", z_line, x0 + 3, y)
    s.call("place_at", speaker, x0, y)
    sleep(z_line)
    quiet = f"{names[z_line]}, are you awake? verify quiet line"
    s.call("mind_say", speaker, quiet, z_line, "", 0, THOUGHT)
    time.sleep(2.2)
    # A quiet line to the room that names the sleeper: kept too, with how it was said
    # (speech-address) in the sleeper's own labels.
    s.call("mind_say", speaker, f"{names[z_line]}, the boat is in. verify room line", 0, "", 0, THOUGHT)
    time.sleep(4)
    kept = s.rows(f"SELECT * FROM heard_asleep WHERE actor = {z_line}", "heard-asleep")
    told_now = [e for e in s.rows(f"SELECT kind, text FROM experience WHERE observer = {z_line}") if "verify quiet line" in e["text"]]
    s.expect("a quiet line to a sleeper does not wake it", bool(slumber(z_line)) and not woke(z_line, "", seconds=1), slumber(z_line))
    s.expect("the line waits for its waking, untold", any("verify quiet line" in r["text"] for r in kept) and not told_now, {"kept": kept, "told": told_now})
    s.call("mind_say", speaker, f"{names[z_line]}!", z_line, "call", 0, THOUGHT)
    told = woke(z_line, "calls out", seconds=15)
    s.expect("a called name wakes the sleeper, told why", bool(told), told)
    heard = [e for e in s.rows(f"SELECT kind, text FROM experience WHERE observer = {z_line}", "heard-on-waking") if "verify quiet line" in e["text"]]
    s.expect("on waking, the quiet line is told as heard while asleep", len(heard) == 1 and heard[0]["kind"] == "heard_asleep" and heard[0]["text"].startswith("While you slept, you heard: "), heard)
    room = [e for e in s.rows(f"SELECT kind, text FROM experience WHERE observer = {z_line}", "heard-room-on-waking") if "verify room line" in e["text"]]
    s.expect("a line to the room heard asleep is told with how it was said, in the sleeper's labels", len(room) == 1 and room[0]["kind"] == "heard_asleep" and "to the room, naming you" in room[0]["text"], room)
    s.expect("nothing is left waiting", not s.rows(f"SELECT * FROM heard_asleep WHERE actor = {z_line}"))
    for who in (speaker, z_line):
        s.graph(who, {"wait": 120})
    park(speaker, 1); park(z_line, 2)
    # A fight 3 m away wakes; one beyond the reach (wake_reach, 8 m by default) does not.
    s.call("place_at", f1, x0, y)
    s.call("place_at", f2, x0 + 1, y)
    s.call("place_at", z_near, x0 + 4, y)
    s.call("place_at", z_far, x0 + 13, y)
    sleep(z_near)
    sleep(z_far)
    s.graph(f1, {"do": "attack", "target": {"nearest": "person"}})
    told = woke(z_near, "fight", seconds=30)
    time.sleep(3)
    s.graph(f1, {"wait": 120})
    s.graph(f2, {"wait": 120})
    s.expect("a fight 3 m away wakes a sleeper", bool(told), told)
    s.expect("a fight 12 m away (beyond the reach) does not", bool(slumber(z_far)) and not woke(z_far, "", seconds=1), slumber(z_far))
    # (off the open line, so a later scene finds no one of this one on it)
    off_the_line(s, line, adults + [baby["id"], parent], dy=56)


def world_tiles(s):
    """This world's tiles (`terrain_chunk`) and a walkable test by tile code (water, rock,
    wall, drop and low tiles are not walkable; off the map is rock)."""
    w = s.rows("SELECT width, height FROM world")[0]
    W, H = w["width"], w["height"]
    tiles = bytearray(W * H)
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        for k, t in enumerate(data):
            x, y = cx * 16 + k % 16, cy * 16 + k // 16
            if x < W and y < H:
                tiles[y * W + x] = t
    at = lambda x, y: tiles[y * W + x] if 0 <= x < W and 0 <= y < H else 4
    return W, H, at, lambda x, y: at(x, y) not in (2, 4, 7, 8, 9)


def old_snap(walk, x, y):
    """The tile the pre-fix `place_at` chose (`Map::nearest_walkable`: rings outward, first
    walkable tile in row order), for the evidence."""
    tx, ty = math.floor(x), math.floor(y)
    for r in range(12):
        for dy in range(-r, r + 1):
            for dx in range(-r, r + 1):
                if (abs(dx) == r or abs(dy) == r) and walk(tx + dx, ty + dy):
                    return (tx + dx, ty + dy)
    return None


PLACE_RADIUS = 6.0


def placement(s):
    """Admin placement (`place_near`, `place_at`) puts a body on the nearest free walkable tile:
    walkable, and no other body on it, within 6 m (`PLACE_RADIUS` in living/authority/src/lib.rs),
    and refuses when there is none. `place_near` beside a target whose east tile is an obstacle
    lands on a walkable tile of the target's ground and the body then walks (`goto`) away; two
    `place_at` requests 1.9 m apart that the old nearest-walkable snapping put on one tile land
    on two; a request with no free walkable tile within the radius is refused."""
    W, H, at, walk = world_tiles(s)
    tile = lambda p: (math.floor(p[0]), math.floor(p[1]))
    # A target tile with an obstacle (rock, wall or water) east and open ground west of it,
    # more than 10 m from every body (the world's people, an earlier attempt's actors).
    now = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    others = [body_at(s, None, now, row=b) for b in s.rows("SELECT x, y, t_ms, vx, vy, next_ms FROM body")]
    spot = next(((x, y) for y in range(8, H - 8) for x in range(12, W - 8)
                 if walk(x, y) and at(x + 1, y) in (2, 4, 7)
                 and all(math.dist((x + .5, y + .5), o) > 10 for o in others)
                 and all(walk(x - i, y + d) for i in range(1, 7) for d in (-1, 0, 1))), None)
    if spot is None:
        raise RuntimeError("no walkable tile with an obstacle east of it on this map")
    # Two requests 1.9 m apart that the old snapping put on one tile, a few metres off.
    pair = None
    for y in range(4, H - 4):
        for x in range(4, W - 4):
            if walk(x, y):
                continue
            p = (x + .5, y + .5)
            for q in ((p[0] + 1.9, p[1]), (p[0], p[1] + 1.9)):
                o = old_snap(walk, *p)
                if not walk(*tile(q)) and o is not None and o == old_snap(walk, *q) \
                        and max(math.dist(r, (o[0] + .5, o[1] + .5)) for r in (p, q)) <= 2.5:
                    pair = (p, q)
                    break
            if pair:
                break
        if pair:
            break
    # A point with no walkable tile within the radius: deep water or rock if the map has it,
    # else off the map's edge (off the map is rock).
    deep = next(((x + .5, y + .5) for y in range(0, H, 2) for x in range(0, W, 2)
                 if not any(walk(x + dx, y + dy) for dy in range(-7, 8) for dx in range(-7, 8))), (-20.0, -20.0))
    (s.out / f"{s.name}-spots.json").write_text(json.dumps({"target": spot, "pair": pair, "deep": deep,
        "old_pair_tiles": [old_snap(walk, *p) for p in pair] if pair else None}, indent=2) + "\n")
    target, near, c, d, e = s.people(5)
    s.call("place_at", target, spot[0] + .5, spot[1] + .5)
    s.expect("place_at on a free walkable tile puts the body on that tile's centre",
             body_at(s, target) == (spot[0] + .5, spot[1] + .5), body_at(s, target))
    s.call("place_near", near, target)
    p = body_at(s, near)
    s.expect("place_near beside an obstacle lands on a walkable tile, not the target's own",
             walk(*tile(p)) and tile(p) != spot and tile(p) != (spot[0] + 1, spot[1]) and math.dist(p, (spot[0] + .5, spot[1] + .5)) <= PLACE_RADIUS + .5,
             {"placed": p, "tile_code": at(*tile(p)), "obstacle": (spot[0] + 1, spot[1]), "obstacle_code": at(spot[0] + 1, spot[1])})
    goal = (spot[0] - 5 + .5, spot[1] + .5)
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.graph(near, {"seq": [{"do": {"skill": "goto", "target": {"at": list(goal)}}}, {"wait": 300}]})
    s.wait(lambda: math.dist(body_at(s, near), goal) < 1.0, seconds=20)
    uses = [u for u in s.rows(f"SELECT * FROM skill_use WHERE actor = {near}", "near-uses") if u["skill"] == "goto" and u["at_ms"] >= t0]
    s.expect("the placed body can then goto (it walks 5 m away)", math.dist(body_at(s, near), goal) < 1.0
             and not any("could not get there" in (u["outcome"] or "") or "blocked" in (u["outcome"] or "") for u in uses),
             {"at": body_at(s, near), "goal": goal, "goto": [u["outcome"] for u in uses]})
    s.call("place_near", e, target)
    pe = body_at(s, e)
    s.expect("a second place_near beside the same target takes another free tile",
             walk(*tile(pe)) and tile(pe) not in (spot, tile(body_at(s, near))), {"placed": pe})
    if pair:
        s.call("place_at", c, *pair[0])
        s.call("place_at", d, *pair[1])
        pc, pd = body_at(s, c), body_at(s, d)
        s.expect("two place_at requests 1.9 m apart land on different free walkable tiles",
                 tile(pc) != tile(pd) and walk(*tile(pc)) and walk(*tile(pd)),
                 {"requests": pair, "placed": [pc, pd], "old_snap": [old_snap(walk, *q) for q in pair]})
    else:
        s.expect("this map has two requests 1.9 m apart the old snapping joined", False, "none found", fatal=False)
    before = body_at(s, c)
    r = s.call("place_at", c, *deep, check=False)
    out = (r.stdout or "") + (r.stderr or "")
    s.expect("a request with no free walkable tile within 6 m is refused, and the body stays",
             r.returncode != 0 and "no free walkable tile within 6 m" in out and body_at(s, c) == before,
             {"request": deep, "exit": r.returncode, "error": out[-300:]})


def clear_line(s):
    """An open line more than 10 m from every person now in the world: scenes before this one
    (`doing`, ...) leave their actors on the first open line, and these scenes count who is in
    sight."""
    people = {c["id"] for c in s.rows("SELECT id, kind FROM character WHERE alive = true") if c["kind"] == "person"}
    return open_line(s, avoid=[(b["x"], b["y"]) for b in s.rows("SELECT id, x, y FROM body") if b["id"] in people])


def off_the_line(s, line, actors, dy=40):
    """Move a scene's actors far off its open line (as `say` does), so that the scenes after it,
    which find the same line, do not find them on it."""
    for k, who in enumerate(actors):
        s.call("place_at", who, line[0][0] + 60 + 2 * k, line[0][1] + dy, check=False)


def crowd_sight(s):
    """Everyone in sight is perceived (docs/STRANGERS.md, decision 3; `brain.rs` `noticed`): in a
    crowd (more than 6 people in sight) a person seen for the first time is still told, first
    sights of one look sharing one line ("For the first time you see a stranger, 2 tiles east;
    and ..."), and each gets its `familiar` row. On an open line an observer O stands among 8
    minded strangers within 4.5 m (a crowd of 9), then two more are brought in. Measures the
    first-sight lines (count, characters) for the before/after record; `--baseline` on a build
    from before the fix records them without asserting (there: none in a crowd)."""
    line = clear_line(s)
    obs, *crowd = s.people(9)
    try:
        crowd_sight_on(s, line, obs, crowd)
    finally:
        off_the_line(s, line, [obs, *crowd, *getattr(s, "crowd_new", [])], dy=44)


def crowd_sight_on(s, line, obs, crowd):
    spots = [(dx, dy) for dx in (1, 2, 3, 4) for dy in (-1.0, 1.0)]
    # Counted from before the placing: since novelty is looked for once a second (BATTLE_SCALE
    # fix 2), the first look often falls while the crowd is still being placed.
    t_place = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.call("place_at", obs, *line[0])
    for a, (dx, dy) in zip(crowd, spots):
        s.call("place_at", a, line[dx][0], line[dx][1] + dy)
    t1 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    time.sleep(10)
    fam = lambda ids: {r["thing"] & 0xFFFFFFFF for r in s.rows(f"SELECT thing FROM familiar WHERE actor = {obs}") if r["thing"] >> 40 == 2} & set(ids)
    firsts = lambda since: [r for r in s.rows(f"SELECT id, at_ms, kind, subject, object, text, salience FROM experience WHERE observer = {obs}") if r["at_ms"] >= since and "first time you see" in r["text"]]
    exps = s.rows(f"SELECT id, at_ms, kind, subject, object, text FROM experience WHERE observer = {obs}", "experiences-crowd")
    lines1 = firsts(t_place)
    parts1 = sum(len(r["text"].split("; ")) for r in lines1)
    m1 = {"lines": len(lines1), "chars": sum(len(r["text"]) for r in lines1), "people_named": parts1, "crowd_line": any("among a crowd" in r["text"] for r in exps), "texts": [r["text"] for r in lines1]}
    print("MEASURE crowd of 9 (8 new to O):", json.dumps(m1), flush=True)
    # Two more, brought in from wherever they were spawned (out of O's sight).
    new = s.crowd_new = s.people(2)
    t2 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.call("place_at", new[0], line[5][0], line[5][1] - 1.0)
    s.call("place_at", new[1], line[5][0], line[5][1] + 1.0)
    time.sleep(10)
    lines2 = [r for r in firsts(t2) if r["at_ms"] >= t2]
    named2 = {i for r in lines2 for i in (r["subject"], r["object"]) if i in new}
    parts2 = sum(len(r["text"].split("; ")) for r in lines2)
    m2 = {"lines": len(lines2), "chars": sum(len(r["text"]) for r in lines2), "people_named": parts2, "both_by_id": sorted(named2), "texts": [r["text"] for r in lines2]}
    print("MEASURE two more among 10 (2 new to O):", json.dumps(m2), flush=True)
    (s.out / f"{s.name}-measure.json").write_text(json.dumps({"crowd_of_9": m1, "two_more": m2, "observer": obs, "crowd": crowd, "new": new}, indent=1) + "\n")
    if getattr(s, "baseline", False):
        print("BASELINE: recorded, not asserted", flush=True)
        return
    s.expect("the crowd is a crowd (more than 6 people in sight)", m1["crowd_line"], m1)
    s.expect("all 8 first seen in the crowd are told", parts1 >= 8, m1)
    s.expect("first sights of one look share a line (fewer lines than people)", 1 <= len(lines1) < 8, m1)
    s.expect("each of the 8 has its familiar row", fam(crowd) == set(crowd), sorted(fam(crowd)))
    s.expect("the two seen for the first time among 10 are both mentioned", parts2 >= 2 and named2 == set(new), m2)
    s.expect("both have their familiar rows", fam(new) == set(new), sorted(fam(new)))


FAR = "someone too far away to make out"


def stranger_filter(s):
    """What a graph's `relation: "stranger"` matches (docs/STRANGERS.md section 3), and how a
    person too far away to make out is perceived (far-label). With the world's `stranger_by_name`
    law off, "stranger" is someone with no relation row (or one labelled "stranger"); on, someone
    whose name one does not know (`perception::knows_name`). On an open line O stands at the west
    end; A, of O's community with no relation row, 2 m east; N, unknown to O but with a relation
    row O's mind wrote ("wary"), 3 m east; F, of O's community, 5 m east. O's graph waves at the
    nearest stranger: off at A, on at N. Then an overlay of `perceived_of` (as Cullet's law: who
    someone is only within 4 m, `far` beyond) is installed: O's scene shows F as "someone too far
    away to make out" with its id, no name and no `community`; with the law on and N gone, O's
    graph finds no stranger and does not wave at F; a relation "stranger" O's mind writes about F
    (whose name O knows) is not written, one about N is; an unknown U placed 5 m away gets no
    first sight until brought within 4 m. The law and the shipped script are restored at the end."""
    line = clear_line(s)
    o, a, n, f = s.people(4)
    s.act(o, {"do": "found", "text": f"Verify Strand {o}"})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {o}"))
    for m in (a, f):
        s.call("place_near", m, o)
        s.act(m, {"do": "join", "target": {"id": o}})
        s.wait(lambda m=m: s.rows(f"SELECT * FROM join_request WHERE asker = {m}"))
        s.act(o, {"do": "welcome", "target": {"id": m}})
        s.wait(lambda m=m: s.rows(f"SELECT * FROM membership WHERE member = {m}"))
    s.call("mind_update", o, {"persona": None, "relations": [{"other": n, "trust": -10, "affinity": -5, "label": "wary", "note": "verification fixture: seen, never named"}],
                              "beliefs": None, "judgments": [], "places": [], "thought": None, "replace": False, "cues": None})
    s.rows(f"SELECT * FROM relation WHERE actor = {o}", "relations")
    for who, k in ((o, 0), (a, 2), (n, 3), (f, 5)):
        s.call("place_at", who, *line[k])
    for x in (a, n, f):
        s.graph(x, {"wait": 300})
    sel = {"nearest": {"kind": "person", "relation": "stranger"}}
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    extra = []

    def waved_at(wait=20):
        since = now()
        s.graph(o, {"seq": [{"do": "wave", "target": sel}, {"wait": 300}]})
        rows = s.wait(lambda: [r for r in s.rows(f"SELECT * FROM skill_use WHERE actor = {o}") if r["skill"] == "wave" and r["at_ms"] >= since], wait)
        return rows[0]["target"]

    def scene():
        stamp = lambda: next((d["updated_ms"] for d in s.rows(f"SELECT actor, updated_ms FROM deliberation WHERE actor = {o}")), -1)
        before = stamp()
        end = time.monotonic() + 75
        while time.monotonic() < end:
            # A `think` leaf asks only 45 s after the last deliberation, so it is installed again.
            s.call("set_behavior", o, json.dumps({"seq": [{"think": "a look around"}, {"wait": 300}]}))
            row = next((d for d in s.rows(f"SELECT * FROM deliberation WHERE actor = {o}") if d["updated_ms"] > before), None)
            if row:
                sc = json.loads(row["scene"])
                (s.out / f"{s.name}-scene-far.json").write_text(json.dumps(sc, indent=1, ensure_ascii=False) + "\n")
                return {c["id"]: c for c in sc.get("creatures", [])}
            time.sleep(5)
        raise TimeoutError("no deliberation scene for O in 75 s")
    try:
        off = waved_at()
        s.expect("law off: the nearest stranger is A, of O's community with no relation row", off == a, {"waved_at": off, "A": a, "N": n})
        set_law(s, "stranger_by_name", True)
        s.wait(lambda: own_laws(s.rows).get("stranger_by_name") == "true", 10)
        on = waved_at()
        s.expect("law on: the nearest stranger is N, whose name O does not know (its relation row does not count)", on == n, {"waved_at": on, "A": a, "N": n})
        # Too far away to make out: who someone is only within 4 m (as Cullet's law within 24 m).
        far_law = 'fn perceived_of(p) { let r = base_perceived_of(p); if !p.self && p.dist > 4.0 { r.name = false; r.health = "none"; r.far = true; } r }'
        s.call("install_script", compose(shipped, {"perceived_of": far_law}))
        seen = scene()
        # Since far-handle the far figure is named by a handle of the sighting, never F's id.
        far_entries = [c for c in seen.values() if c.get("who") == FAR]
        fe, ae, ne = (far_entries[0] if far_entries else {}), seen.get(a, {}), seen.get(n, {})
        s.expect("far: F (known, 5 m) is someone too far away to make out, under a handle (not its id), no name and no community",
                 fe.get("who") == FAR and "name" not in fe and "community" not in fe and fe.get("id", 0) >= 1_000_000_000 and f not in seen, {"far": fe, "ids": sorted(seen)})
        s.expect("near: A keeps its name and community; N is a stranger", ae.get("name") and ae.get("community") == "yours" and ne.get("who") == "a stranger" and "community" not in ne, {"A": ae, "N": ne})
        # The filter (law on) never matches a known neighbour, however far.
        s.call("place_at", n, line[0][0] + 70, line[0][1] + 52)
        since = now()
        s.graph(o, {"seq": [{"do": "wave", "target": sel}, {"wait": 300}]})
        time.sleep(8)
        waves = [r for r in s.rows(f"SELECT * FROM skill_use WHERE actor = {o}") if r["skill"] == "wave" and r["at_ms"] >= since]
        s.expect("law on, N gone: no stranger in sight, F (far, known) is not waved at", not waves, waves)
        # No "stranger" relation about someone whose name one knows, however they were seen.
        s.call("mind_update", o, {"persona": None, "relations": [{"other": f, "trust": 0, "affinity": 0, "label": "stranger", "note": "verification fixture: a figure far off"},
                                                                  {"other": n, "trust": 0, "affinity": 0, "label": "stranger", "note": "verification fixture: never named"}],
                                  "beliefs": None, "judgments": [], "places": [], "thought": None, "replace": False, "cues": None})
        rel = {r["other"]: r["label"] for r in s.rows(f"SELECT * FROM relation WHERE actor = {o}", "relations-after")}
        s.expect("a relation \"stranger\" to F (known by name) is not written; to N (unknown) it is", "stranger" not in rel.get(f, "") and rel.get(n) == "stranger", rel)
        # A first sight waits until someone can be made out.
        u = s.people(1)[0]
        extra.append(u)
        t0 = now()
        s.call("place_at", u, line[5][0], line[5][1] + 1.0)
        time.sleep(8)
        firsts = lambda: [r for r in s.rows(f"SELECT at_ms, subject, object, text FROM experience WHERE observer = {o}") if r["at_ms"] >= t0 and "first time you see" in r["text"] and u in (r["subject"], r["object"])]
        early = firsts()
        s.call("place_at", u, line[2][0], line[2][1] - 1.0)
        # Within 25 s: the far figure is looked at again 5 s after each look, on O's own look slot.
        try:
            late = s.wait(firsts, 25) if not early else early
        except TimeoutError:
            late = []
        bodies = {b["id"]: (b["x"], b["y"]) for b in s.rows(f"SELECT id, x, y FROM body WHERE id = {o} OR id = {u}")}
        gap = math.dist(bodies[o], bodies[u]) if o in bodies and u in bodies else None
        s.expect("U at 5 m (too far to make out) gets no first sight; within 4 m it does, as a stranger",
                 not early and late and "a stranger" in late[0]["text"] and FAR not in late[0]["text"], {"at_5m": early, "at_2m": late, "o_to_u_m": gap})
    finally:
        s.call("install_script", shipped, check=False)
        set_law(s, "stranger_by_name", False, check=False)
        off_the_line(s, line, [o, a, n, f] + extra, dy=50)



WHY = "verify-core fixture: the words of O's own mind, quoted as written"


def cue(for_key, **kw):
    """A `CueIn` as the mind service projects it (docs/ATTENTION.md)."""
    c = {"for_key": for_key, "why": WHY, "who_id": 0, "who": "", "doing": "", "phase": "", "thing": "", "at": "", "within": 0.0, "near_me": 0.0, "source": "verify-core"}
    c.update(kw)
    return c


def fired_subject(f):
    """A `CueFire` as SQL's JSON gives it: `[subject, at_ms]`."""
    return f[0] if isinstance(f, list) else f["subject"]


def set_cues(s, actor, cues, places=()):
    s.call("mind_update", actor, {"persona": None, "relations": [], "beliefs": None, "judgments": [], "places": list(places),
                                  "thought": None, "replace": False, "cues": {"some": cues}})


def cues(s):
    """Attention cues (docs/ATTENTION.md; `brain.rs` `Ev::cues`, `mind.rs` `set_cues`). O's mind
    writes (through `mind_update`, as the mind service does) a cue on "a person whose name I do not
    know, within 20 m of my place verify yard". With the `cues_on` law off nothing is matched.
    On: N (unknown to O) coming within 3 m gives exactly one `noticed` experience, quoting the
    mind's own `why` verbatim, and one deliberation request with that line; N leaving and coming
    back within `cue_cooldown_s` gives nothing; U (another unknown) coming in within `cue_gap_s`
    of that fire is told only once the gap has passed. Under a `perceived_of` overlay that makes
    anyone beyond 4 m too far away to make out, V (unknown) at 6 m and K (O's community, cued by
    id) at 6 m match nothing; V at 2 m does. Cues the world cannot watch for are kept with their
    reason in `refused`. The laws, the script and O's cues are restored at the end."""
    line = clear_line(s)
    o, k, n, u, v = s.people(5)
    s.act(o, {"do": "found", "text": f"Verify Watch {o}"})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {o}"))
    s.call("place_near", k, o)
    s.act(k, {"do": "join", "target": {"id": o}})
    s.wait(lambda: s.rows(f"SELECT * FROM join_request WHERE asker = {k}"))
    s.act(o, {"do": "welcome", "target": {"id": k}})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {k}"))
    away = lambda who, j=0: s.call("place_at", who, line[0][0] + 80 + 2 * j, line[0][1] + 60)
    for j, who in enumerate((k, n, u, v)):
        away(who, j)
        s.graph(who, {"wait": 300})
    s.call("place_at", o, *line[0])
    s.graph(o, {"wait": 300})
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    noticed = lambda since: [r for r in s.rows(f"SELECT id, at_ms, kind, subject, object, text, salience FROM experience WHERE observer = {o}") if r["kind"] == "noticed" and r["at_ms"] >= since]
    rows = lambda: s.rows(f"SELECT * FROM cue WHERE actor = {o}")
    yard = {"name": "verify yard", "x": line[0][0], "y": line[0][1]}
    try:
        set_law(s, "cues_on", False)
        set_cues(s, o, [cue("stance:verify_watch", who="unknown", at="verify yard", within=20.0)], [yard])
        r = rows()
        s.expect("the cue is kept, watched (no refusal)", len(r) == 1 and r[0]["refused"] == "" and r[0]["who"] == "unknown", r)
        t0 = now()
        s.call("place_at", n, line[2][0], line[2][1] + 1.0)
        time.sleep(6)
        s.expect("law off: nothing is matched", not noticed(t0) and rows()[0]["fires"] == 0, noticed(t0))
        away(n, 1)
        time.sleep(2)
        set_law(s, "cues_on", True)
        set_law(s, "cue_gap_s", 15)
        s.wait(lambda: own_laws(s.rows).get("cues_on") == "true", 10)
        t1 = now()
        s.call("place_at", n, line[2][0], line[2][1] + 1.0)
        got = s.wait(lambda: noticed(t1), 10)
        time.sleep(4)
        got = noticed(t1)
        s.expect("law on: N coming in gives exactly one noticed line, about N", len(got) == 1 and got[0]["subject"] == n, got)
        s.expect("the line quotes the mind's own words verbatim", f'"{WHY}"' in got[0]["text"] and abs(got[0]["salience"] - 0.65) < 1e-6, got[0]["text"])
        d = s.rows(f"SELECT * FROM deliberation WHERE actor = {o}", "deliberation-after-fire")
        s.expect("and asks O to think, with that line as the reason", d and WHY in d[0]["reason"], d)
        s.expect("the cue counts its fire", rows()[0]["fires"] == 1 and [fired_subject(f) for f in rows()[0]["fired"]] == [n], rows())
        fire1 = got[0]["at_ms"]
        # Cooldown: N leaves and comes back; U (unknown too) comes in while the gap holds.
        away(n, 1)
        time.sleep(2.5)
        s.call("place_at", n, line[2][0], line[2][1] + 1.0)
        s.call("place_at", u, line[3][0], line[3][1] - 1.0)
        late = s.wait(lambda: [x for x in noticed(t1) if x["at_ms"] > fire1], 25)
        s.expect("N back within the cooldown is not told again", late and n not in (late[0]["subject"], late[0]["object"]), late)
        s.expect("U is told only once the gap (15 s) since the last fire has passed", late and late[0]["subject"] == u and late[0]["at_ms"] - fire1 >= 15_000, {"fire1": fire1, "late": late})
        time.sleep(3)
        s.expect("one line per fire: two in all", len(noticed(t1)) == 2, noticed(t1))
        # Far figures: who someone is only within 4 m.
        for who in (n, u):
            away(who, 2)
        set_law(s, "cue_gap_s", 0)
        far_law = 'fn perceived_of(p) { let r = base_perceived_of(p); if !p.self && p.dist > 4.0 { r.name = false; r.health = "none"; r.far = true; } r }'
        s.call("install_script", compose(shipped, {"perceived_of": far_law}))
        set_cues(s, o, [cue("stance:verify_watch", who="unknown"), cue("goal:verify_kin", who_id=k)])
        time.sleep(2)
        t2 = now()
        s.call("place_at", v, line[6][0], line[6][1])
        s.call("place_at", k, line[6][0], line[6][1] - 1.5)
        time.sleep(6)
        s.expect("far: V (unknown) and K (cued by id) 6 m away, too far to make out, match nothing", not noticed(t2), noticed(t2))
        s.call("place_at", v, line[2][0], line[2][1] - 1.0)
        near = s.wait(lambda: noticed(t2), 10)
        s.expect("V within 4 m is told", near and near[0]["subject"] == v, near)
        # What the world cannot watch for is kept, refused, with its reason.
        set_cues(s, o, [cue("stance:x", at="no such place"), cue("stance:x", who="wolf", phase="dancing"), cue("stance:x", who="dragon"),
                        cue("stance:x", thing="no_such_kind"), cue("stance:x", doing="strike"), cue("x", who="wolf"), cue("stance:x", who="wolf", doing="strike", phase="winding up")])
        ref = [c["refused"] for c in sorted(rows(), key=lambda c: c["id"])]
        s.expect("refusals: unknown place, no such phase, no such creature, no such thing, a deed with no doer, serving nothing; a wolf winding up a strike is watched",
                 len(ref) == 7 and all(ref[:6]) and ref[6] == "" and "no place" in ref[0] and "not a phase" in ref[1] and "dragon" in ref[2] and "no_such_kind" in ref[3], ref)
        set_cues(s, o, [])
        s.expect("an empty set clears the cues", not rows(), rows())
    finally:
        s.call("install_script", shipped, check=False)
        set_law(s, "cues_on", False, check=False)
        set_law(s, "cue_gap_s", 60, check=False)
        set_cues(s, o, [])
        off_the_line(s, line, [o, k, n, u, v], dy=56)

def regard_check(s):
    """The shared answers (docs/ATTENTION.md, "Cost"; `perception.rs` `with_answers`) equal
    fresh ones. With the `regard_cache_check` law on, every answer the transaction's cache gives
    (whether one knows a target's name, the `perceived_of` answer) is computed afresh too and any
    difference logged and counted (`regard answers: ... compared=N differed=M`, one line a
    second). Drives what asks: first sights in a crowd (`crowd_sight`), the stranger filter and
    the far label under an overlay (`stranger_filter`), cues (`cues`), and on a world with the
    bow (the island) the told lines naming others (`outcomes`); then a fight watched by minded
    onlookers while one says its name to another (an introduction mid-run). Passes when many
    answers were compared and none differed. The law is restored at the end."""
    t0 = time.time()
    set_law(s, "regard_cache_check", True)
    try:
        crowd_sight(s)
        stranger_filter(s)
        cues(s)
        if any(c["skill"] == "bowshot" for c in s.rows("SELECT skill FROM skill_card")):
            outcomes(s)
        line = clear_line(s)
        a, b, *watch = s.people(6)
        s.call("place_at", a, *line[1])
        s.call("place_at", b, line[2][0], line[2][1])
        for k, w in enumerate(watch):
            s.call("place_at", w, line[4 + k][0], line[4 + k][1] + 1.5)
        s.graph(a, {"first": [{"do": {"skill": "attack", "target": {"id": b}}}]})
        s.graph(b, {"first": [{"do": {"skill": "attack", "target": {"id": a}}}]})
        time.sleep(4)
        name = next(c["name"] for c in s.rows(f"SELECT id, name FROM character WHERE id = {watch[0]}"))
        s.graph(watch[0], {"seq": [{"say": {"text": f"I am {name}.", "to": watch[1]}}, {"wait": 60}]})
        time.sleep(8)
        off_the_line(s, line, [a, b, *watch], dy=60)
        time.sleep(2)
    finally:
        set_law(s, "regard_cache_check", False, check=False)
    logs = s.command("logs", "-s", "local", s.db, "-n", "400000").stdout
    compared = differed = hits = 0
    for m in re.finditer(r'regard answers: hits=(\d+) computed=(\d+) compared=(\d+) differed=(\d+)', logs):
        hits += int(m.group(1))
        compared += int(m.group(3))
        differed += int(m.group(4))
    errors = [l for l in logs.splitlines() if "regard cache:" in l][:10]
    told = s.rows(f"SELECT * FROM acquaintance WHERE observer = {watch[1]}", "regard-check-acquaintance")
    (s.out / f"{s.name}-regard-check.json").write_text(json.dumps({"hits": hits, "compared": compared, "differed": differed, "errors": errors, "introduced": told, "seconds": round(time.time() - t0)}, indent=1) + "\n")
    print(f"MEASURE regard answers: hits {hits}, compared {compared}, differed {differed}", flush=True)
    s.expect("the introduction happened mid-run (an acquaintance row)", any(r.get("known") == watch[0] for r in told), told, fatal=False)
    s.expect("many shared answers were compared with fresh ones", compared >= 1000, {"compared": compared, "hits": hits})
    s.expect("no shared answer differed from a fresh one", differed == 0 and not errors, errors)



def doing_seen(s):
    """What someone is visibly doing, and how far into it (docs/PERCEPTION.md, "What someone is
    visibly doing"; docs/COMBAT_MIND.md §3.2): a graph's `doing` condition and the scene's
    `visibly`, read from the `fighter` and `doing` rows a player's client draws, under the same
    sight rules. On an open line W stands facing east; A 2 m ahead, B 2 m behind, F 5 m ahead
    with Y beside it, G 14 m ahead (beyond the day's 11 m sight) with Z beside it. An overlay of
    `perceived_of` makes anyone beyond 3 m too far away to make out (as Cullet's law beyond 24 m).
    With sight on a field (`fov_on`, near ring 0.5 m): W's routine dodges when a person in sight is
    about to release a hostile move at it; A's attack (a 650 ms windup) is dodged in the second
    half of its windup, and W's scene (a `think` in the same branch) shows A `visibly` attacking,
    about to release, at you; B's attack from behind (outside the field) is not dodged. With the
    field off, W's routine dodges when a person in sight holds up a guard: F's guard 5 m off
    triggers it and W's scene shows F as someone too far away to make out, holding a block;
    G's guard beyond sight does not. A dodge is committed (committed-moves): with the field on it
    runs its course though the dash turns W's back on A, and the blow misses. About two minutes
    (a `think` waits 45 s from arrival)."""
    people = {c["id"] for c in s.rows("SELECT id, kind FROM character WHERE alive = true") if c["kind"] == "person"}
    line = open_line(s, length=20, avoid=[(b["x"], b["y"]) for b in s.rows("SELECT id, x, y FROM body") if b["id"] in people])
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    born = time.monotonic()
    w, a, b, f, y, g, z = cast = s.people(7)
    e = line[2]
    home = {w: e, a: line[4], b: line[0], f: line[7], y: line[8], g: line[16], z: line[17]}
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"W": w, "A": a, "B": b, "F": f, "Y": y, "G": g, "Z": z}) + "\n")
    rounds = iter(range(1000))
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()

    def place():
        for c, at in home.items():
            s.call("place_at", c, at[0], at[1])

    def facing_east():
        s.graph(w, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [e[0] + 4.0, e[1]]}}}, {"wait": 0.1}]}, {"wait": 60 + next(rounds)}]})
        time.sleep(2)

    def routine(tag, cond):
        # A graph of its own each time (the same graph again would not start over).
        s.graph(w, {"first": {"label": "doing-seen", "children": [
            {"if": {"cond": {"doing": cond}, "then": {"seq": [{"think": f"doing_seen {tag}"}, {"do": "dodge"}]}}},
            {"wait": 0.2 + 0.001 * next(rounds)}]}})

    def uses(t0, label):
        return [x for x in s.rows("SELECT * FROM skill_use", f"uses-{label}") if x["at_ms"] >= t0]

    def scene_since(t0, label):
        row = next((d for d in s.rows(f"SELECT * FROM deliberation WHERE actor = {w}") if d["updated_ms"] >= t0), None)
        if not row:
            return None
        sc = json.loads(row["scene"])
        (s.out / f"{s.name}-scene-{label}.json").write_text(json.dumps(sc, indent=1, ensure_ascii=False) + "\n")
        return {c["id"]: c for c in sc.get("creatures", [])}

    def attack(who, target, label):
        """`who` turns to `target` and attacks it once; its use, once it has an outcome."""
        t0 = now()
        at = home[target]
        s.graph(who, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [at[0], at[1]]}}}, {"wait": 0.1}]},
                              {"do": {"skill": "attack", "target": {"id": target}}}, {"wait": 60 + next(rounds)}]})
        done = s.wait(lambda: [x for x in s.rows("SELECT * FROM skill_use") if x["at_ms"] >= t0 and x["actor"] == who and x["skill"] == "attack" and x["outcome"]] or None, seconds=30, every=1)
        s.graph(who, {"wait": 1.0 + 0.01 * next(rounds)})
        time.sleep(1)
        return t0, done[0], uses(t0, label)

    at_me = {"who": "person", "is": "hostile", "phase": "about to release", "at_me": True}
    try:
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})
        place()
        s.call("install_script", compose(shipped, {"perceived_of": 'fn perceived_of(p) { let r = base_perceived_of(p); if !p.self && p.dist > 3.0 { r.name = false; r.health = "none"; r.far = true; } r }'}))
        set_law(s, "fov_on", True)
        set_law(s, "fov_near_m", 0.5)
        set_law(s, "fov_near_dark_m", 0.5)
        # A `think` asks only 45 s after arrival (`brain.rs`: a fresh decision is not second-guessed).
        time.sleep(max(1.0, 47.0 - (time.monotonic() - born)))

        # 1. In front, in the field: the routine dodges in the second half of the windup.
        place()
        facing_east()
        routine("front", at_me)
        time.sleep(1)
        t0, use, got = attack(a, w, "front")
        dodges = [x for x in got if x["actor"] == w and x["skill"] == "dodge"]
        wind = (use["accepted_ms"], use["released_ms"])
        half = wind[0] + (wind[1] - wind[0]) / 2
        s.expect("front (field on): W's routine dodges A's attack", dodges, {"attack": use, "dodges": dodges})
        s.expect("front (field on): the dodge starts in the second half of the windup (about to release), not before",
                 wind[0] > 0 and half - 1 <= dodges[0]["at_ms"] <= wind[1], {"windup": wind, "half": half, "dodge_at": dodges[0]["at_ms"]})
        # A dodge is committed (committed-moves): the dash turns W's back on A and the routine's
        # condition stops holding, but the dodge runs its course and the blow misses. Before,
        # it was broken off about 66 ms in and the blow landed.
        s.expect("front (field on): the dodge runs its course though A leaves the field (committed), and the blow misses",
                 dodges[0]["outcome"] == "made way" and "hit" not in use["outcome"], {"dodge": dodges[0]["outcome"], "attack": use["outcome"]})
        # 2. Behind, outside the field (near ring 0.5 m): not seen, not dodged.
        place()
        facing_east()
        routine("behind", at_me)
        time.sleep(1)
        t0, use, got = attack(b, w, "behind")
        dodges = [x for x in got if x["actor"] == w and x["skill"] == "dodge"]
        s.expect("behind: B's attack from outside the field is not dodged", use["accepted_ms"] > 0 and not dodges, {"attack": use, "dodges": dodges})

        # 3. Field off (sight all round): the same routine against A again; nothing turns A out
        # of sight, the dodge carries through, and W's scene (taken by the branch's `think`, the
        # last request: no blow lands to ask again) shows what W saw.
        set_law(s, "fov_on", False)
        place()
        facing_east()
        routine("front-all-round", at_me)
        time.sleep(1)
        t0, use, got = attack(a, w, "front-all-round")
        dodges = [x for x in got if x["actor"] == w and x["skill"] == "dodge"]
        wind = (use["accepted_ms"], use["released_ms"])
        half = wind[0] + (wind[1] - wind[0]) / 2
        s.expect("front (all round): the dodge starts in the second half of the windup", dodges and wind[0] > 0 and half - 1 <= dodges[0]["at_ms"] <= wind[1],
                 {"windup": wind, "half": half, "dodges": dodges})
        s.expect("front (all round): A's blow does not land", "hit" not in use["outcome"], {"attack": use["outcome"], "dodge": dodges[0]["outcome"] if dodges else None}, fatal=False)
        seen = s.wait(lambda: scene_since(t0, "front"), seconds=10)
        v = seen.get(a, {}).get("visibly")
        s.expect("front: W's scene shows A visibly attacking, about to release, at you", v == {"is": "attack", "phase": "about to release", "at": "you"}, seen.get(a))

        # 4. F, 5 m off and too far to make out, holds up a guard: seen, and W reacts. A guard is
        # aimed at nobody; its `at` is "you" only when F happens to face W (its drawn aim).
        place()
        guard = {"who": "person", "is": "guard", "phase": "holding"}
        routine("far", guard)
        t0 = now()
        s.graph(f, {"first": [{"do": {"skill": "block", "qty": 5000}}]})
        got = s.wait(lambda: [x for x in uses(t0, "far") if x["actor"] == w and x["skill"] == "dodge"] or None, seconds=15)
        s.expect("far: F's guard 5 m off (seen) triggers W's routine", got, got[:1])
        seen = s.wait(lambda: scene_since(t0, "far"), seconds=10)
        # The mind's scene uses W's sighting handle for F while F is too far to make out.
        handles = s.rows(f"SELECT id FROM far_handle WHERE observer = {w} AND target = {f}", "far-handles")
        fe = next((seen[1_000_000_000 + h["id"]] for h in handles if 1_000_000_000 + h["id"] in seen), {})
        s.expect("far: W's scene shows F as someone too far away to make out, visibly holding a block",
                 f not in seen and fe.get("who") == FAR and "name" not in fe and {k: v for k, v in (fe.get("visibly") or {}).items() if k != "at"} == {"is": "block", "phase": "holding"}
                 and (fe.get("visibly") or {}).get("at", "you") == "you", fe)
        s.graph(f, {"wait": 60 + next(rounds)})
        time.sleep(1.5)

        # 5. G's guard 14 m off, beyond sight: nothing.
        place()
        routine("beyond", guard)
        t0 = now()
        s.graph(g, {"first": [{"do": {"skill": "block", "qty": 5000}}]})
        time.sleep(6)
        got = uses(t0, "beyond")
        blocks = [x for x in got if x["actor"] == g and x["skill"] == "block"]
        dodges = [x for x in got if x["actor"] == w and x["skill"] == "dodge"]
        s.expect("beyond sight: G's guard (14 m) does not trigger W's routine", blocks and not dodges, {"blocks": len(blocks), "dodges": dodges})
    finally:
        s.call("install_script", shipped, check=False)
        set_law(s, "fov_on", False, check=False)
        set_law(s, "fov_near_m", 3.0, check=False)
        set_law(s, "fov_near_dark_m", 2.0, check=False)
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})
        off_the_line(s, line, cast, dy=56)


def perceived_threat(s):
    """`threatened` under the `perceived_threat_on` law (perception parity,
    docs/PERCEPTION_PARITY_AUDIT.md): read from what the character perceives (a hostile move
    winding up at it, or a menace, by someone in its scene), never from the private
    `activity.victim` of someone unseen. On an open line W faces east, A 2 m ahead, B 2 m behind,
    with sight on a field (`fov_on`, near ring 0.5 m) so B is unseen. W's routine dodges when
    `threatened`, as a graph condition (`cond`) or as a desire's weight (`weight`). Law off
    (control): A's attack is dodged by both; B's attack from behind is not dodged by the condition
    (its old fov gate) but is by the weight (the leak: the weight never checked sight). Law on: A's
    attack and A's threat are dodged by both; B's attack and B's threat by neither. About 4
    minutes."""
    people = {c["id"] for c in s.rows("SELECT id, kind FROM character WHERE alive = true") if c["kind"] == "person"}
    line = open_line(s, length=12, avoid=[(b["x"], b["y"]) for b in s.rows("SELECT id, x, y FROM body") if b["id"] in people])
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    w, a, b = cast = s.people(3)
    e = line[4]
    home = {w: e, a: line[6], b: line[2]}
    (s.out / f"{s.name}-cast.json").write_text(json.dumps({"W": w, "A": a, "B": b}) + "\n")
    rounds = iter(range(1000))
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def place():
        for c, at in home.items():
            s.call("place_at", c, at[0], at[1])

    def routine(how):
        # A graph of its own each time (the same graph again would not start over); W faces east first.
        face = {"first": [{"do": {"skill": "face", "target": {"at": [e[0] + 4.0, e[1]]}}}, {"wait": 0.1}]}
        if how == "cond":
            body = {"first": {"label": "threat", "children": [{"if": {"cond": {"threatened": True}, "then": {"do": "dodge"}}}, {"wait": 0.2 + 0.001 * next(rounds)}]}}
        else:
            body = {"desires": [{"want": "evade", "weight": {"base": 0.0, "threatened": 2.0}, "do": {"do": "dodge"}},
                                {"want": "stand", "weight": {"base": 1.0}, "do": {"wait": 0.2 + 0.001 * next(rounds)}}]}
        # Desires are scored only at a graph's top: W turns first, then takes the routine.
        s.graph(w, {"seq": [face, {"wait": 60 + next(rounds)}]})
        time.sleep(2)
        s.graph(w, body)
        time.sleep(1)

    def case(law, how, who, skill):
        place()
        routine(how)
        t0 = now()
        at = home[w]
        s.graph(who, {"seq": [{"first": [{"do": {"skill": "face", "target": {"at": [at[0], at[1]]}}}, {"wait": 0.1}]},
                              {"do": {"skill": skill, "target": {"id": w}}}, {"wait": 60 + next(rounds)}]})
        if skill == "threaten":
            # A menace is no timed move (no `skill_use` row): its chronicle line, written as it begins.
            done = s.wait(lambda: [dict(x, accepted_ms=x["at_ms"]) for x in s.story("threat", who) if x["at_ms"] >= t0 and x["b"] == w] or None, seconds=30, every=1)
        else:
            done = s.wait(lambda: [x for x in s.rows("SELECT * FROM skill_use") if x["at_ms"] >= t0 and x["actor"] == who and x["skill"] == skill and x["outcome"]] or None, seconds=30, every=1)
        time.sleep(0.5 if skill == "attack" else 2.5)
        uses = [x for x in s.rows("SELECT * FROM skill_use", f"uses-{law}-{how}-{skill}-{who}") if x["at_ms"] >= t0]
        s.graph(who, {"wait": 60 + next(rounds)})
        s.graph(w, {"wait": 60 + next(rounds)})
        time.sleep(1.5)
        return done[0], [x for x in uses if x["actor"] == w and x["skill"] == "dodge"]

    try:
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})
        set_law(s, "fov_on", True)
        set_law(s, "fov_near_m", 0.5)
        set_law(s, "fov_near_dark_m", 0.5)
        set_law(s, "perceived_threat_on", False)
        # A body is not second-guessed for 45 s after arrival (`brain.rs`).
        time.sleep(46)
        for how in ("cond", "weight"):
            use, dodges = case("off", how, a, "attack")
            s.expect(f"law off, {how}: A's attack in sight is dodged", use["accepted_ms"] > 0 and dodges, {"attack": use, "dodges": dodges})
        use, dodges = case("off", "cond", b, "attack")
        s.expect("law off, cond: B's attack from behind (unseen) is not dodged (the condition's fov gate)", use["accepted_ms"] > 0 and not dodges, {"attack": use, "dodges": dodges})
        use, dodges = case("off", "weight", b, "attack")
        s.expect("law off, weight: B's attack from behind (unseen) is dodged: the leak, the weight never checked sight", use["accepted_ms"] > 0 and dodges, {"attack": use, "dodges": dodges})

        set_law(s, "perceived_threat_on", True)
        s.wait(lambda: own_laws(s.rows).get("perceived_threat_on") == "true", 10)
        for how in ("cond", "weight"):
            for skill in ("attack", "threaten"):
                use, dodges = case("on", how, a, skill)
                s.expect(f"law on, {how}: A's {skill} in sight is dodged", use["accepted_ms"] > 0 and dodges, {skill: use, "dodges": dodges})
                use, dodges = case("on", how, b, skill)
                s.expect(f"law on, {how}: B's {skill} from behind (unseen) gives no threatened", use["accepted_ms"] > 0 and not dodges, {skill: use, "dodges": dodges})
    finally:
        set_law(s, "perceived_threat_on", False, check=False)
        set_law(s, "fov_on", False, check=False)
        set_law(s, "fov_near_m", 3.0, check=False)
        set_law(s, "fov_near_dark_m", 2.0, check=False)
        for c in cast:
            s.graph(c, {"wait": 60 + next(rounds)})
        off_the_line(s, line, cast, dy=60)



def committed(s):
    """A committed move runs its whole course whoever controls the body (committed-moves; the
    `committed` trait of `<skill>_combat()`, `combat::committed`), and ends early only by
    something physical. On the world's map (`wall_geometry`): P stands a tile back from a wall
    and its routine dodges toward it: the rules cut the dash at the wall (the farthest free point
    with a clear line), so it covers about half its length and ends in about half its time;
    the same dodge the open way covers its whole length. Then W winds up an attack on Y and is
    killed (admin `kill`) inside its 650 ms windup: the attack never releases, Y takes no blow.
    (No rule staggers on a hit today, so a blow does not end a committed move.) Last, a routine
    that dodges while it stands (`{"moving": false}`, a condition the dash itself ends), in a
    fight (a threat engages it, so its graph is looked at about 15 times a second): the dodge
    runs its course; then the world's own laws make the dodge uncommitted (an overlay through
    `floors::compose`, `install_script.py`'s `compose_laws`, installed by the admin), and the same
    routine's dodge is broken off as its condition stops holding, while a jump stays committed.

    Staging (fix-committed-staging): every check has characters of its own, spawned for it and
    set to wait; the spots it uses are first cleared of every other body (an earlier run's actors
    stay where they were left, and `place_at` would put the next one beside them), and each body
    is read back where it was put, standing, with its breath full, before the check starts. The
    shipped script is installed first when the world runs another (an interrupted run's overlay)
    and again at the end. The kill is timed off W's windup as the authority shows it (its
    `fighter` row, read over HTTP), not a fixed sleep."""
    geo = wall_geometry(s)
    (s.out / f"{s.name}-geometry.json").write_text(json.dumps(geo) + "\n")
    eye, hidden, opened = geo["eye"], geo["hidden"], geo["open"]
    ax, ay = (hidden[0] - eye[0], hidden[1] - eye[1])
    n = math.hypot(ax, ay)
    ux, uy = ax / n, ay / n
    back = (eye[0] - ux, eye[1] - uy)
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    rounds = iter(range(1000))
    spots = [back, opened, eye, hidden, (back[0] - 4 * ux, back[1] - 4 * uy)]
    tool = importlib.util.spec_from_file_location("install_script", ROOT / "living/tools/install_script.py")
    inst = importlib.util.module_from_spec(tool)
    tool.loader.exec_module(inst)
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    cast = []

    def at_of(c):
        b = s.rows(f"SELECT x, y FROM body WHERE id = {c}")[0]
        return (b["x"], b["y"])

    def fresh(k):
        made = s.people(k)
        cast.extend(made)
        return made

    def clear(keep):
        """Every body within 7 m of the scene's spots but `keep` goes 60 m off (earlier runs' actors
        and residents who wandered in)."""
        bodies = s.rows("SELECT id, x, y FROM body")
        alive = {c["id"] for c in s.rows("SELECT id, alive FROM character") if c["alive"]}
        for k, b in enumerate(x for x in bodies if x["id"] in alive and x["id"] not in keep and any(math.dist((x["x"], x["y"]), q) < 7 for q in spots)):
            s.graph(b["id"], {"wait": 120})
            s.call("place_at", b["id"], opened[0] + 60 + 2 * (k % 10), opened[1] + 50 + 2 * (k // 10), check=False)

    def stage(who, at, label):
        """`who` waits at `at` (exactly: read back), standing, breath full."""
        s.graph(who, {"wait": 30 + next(rounds)})
        s.call("place_at", who, *at)
        def settled():
            b = s.rows(f"SELECT x, y, vx, vy FROM body WHERE id = {who}")[0]
            v = s.vitals(who)
            full = breath_now(v, now())[0] >= v["stamina_max"] - 0.5
            return math.dist((b["x"], b["y"]), at) < 0.3 and b["vx"] == 0 and b["vy"] == 0 and full
        s.wait(settled, 10, every=0.5)
        (s.out / f"{s.name}-staged-{label}-{who}.json").write_text(json.dumps({"at": at_of(who), "vitals": s.vitals(who)}, indent=2) + "\n")

    def use_of(t0, who, skill, seconds=15):
        return s.wait(lambda: [x for x in s.rows("SELECT * FROM skill_use") if x["at_ms"] >= t0 and x["actor"] == who and x["skill"] == skill and x["outcome"]] or None, seconds)[0]

    def dash(label, toward):
        p = fresh(1)[0]
        clear({p})
        stage(p, back, label)
        start = at_of(p)
        t0 = now()
        s.graph(p, {"seq": [{"do": {"skill": "dodge", "target": {"at": [toward[0], toward[1]]}}}, {"wait": 30 + next(rounds)}]})
        u = use_of(t0, p, "dodge")
        time.sleep(0.5)
        end = at_of(p)
        out = {"actor": p, "start": start, "end": end, "moved": round(math.dist(start, end), 2), "ms": u["outcome_ms"] - u["accepted_ms"], "outcome": u["outcome"]}
        (s.out / f"{s.name}-dash-{label}.json").write_text(json.dumps({"use": u, **out}, indent=2) + "\n")
        return out

    def engaged(who):
        st = s.http_rows(f"SELECT fast_until FROM mind_state WHERE id = {who}")
        clock = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]
        return next((r["fast_until"] for r in st if r["fast_until"] > clock + 1500), None)

    def standing(label, skill):
        """A fresh P in a fight (a fresh Z threatens it), its routine doing `skill` while it stands."""
        p, z = fresh(2)
        clear({p, z})
        stage(p, opened, label)
        s.call("place_near", z, p)
        t0 = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]
        threat = {"seq": [{"do": {"skill": "threaten", "target": {"id": p}}},
                          {"wait": 30 + next(rounds)}]}
        s.http_call("set_behavior", [z, json.dumps(threat)])
        fast_until = s.wait(lambda: engaged(p), 30, every=0.05)
        routine = {"first": {"label": f"standing-{label}", "children": [
            {"if": {"cond": {"moving": False}, "then": {"do": skill}}},
            {"wait": 0.2 + 0.001 * next(rounds)}]}}
        s.http_call("set_behavior", [p, json.dumps(routine)])
        u = use_of(t0, p, skill)
        s.expect(f"{label}: P is in a fight (its graph is looked at at fight cadence)",
                 0 < u["accepted_ms"] < fast_until,
                 {"fast_until": fast_until, "accepted_ms": u["accepted_ms"]})
        s.graph(p, {"wait": 30 + next(rounds)})
        (s.out / f"{s.name}-standing-{label}.json").write_text(json.dumps(u, indent=2) + "\n")
        return u

    def script_is(src):
        return s.rows("SELECT source FROM script WHERE name = 'skills'")[0]["source"].strip() == src.strip()

    try:
        if not script_is(shipped):
            s.call("install_script", shipped)
            time.sleep(1.5)
        full = dash("open", (back[0] - 4 * ux, back[1] - 4 * uy))
        s.expect("a dodge the open way covers its whole length (2.6 m) in about 0.5 s", full["outcome"] == "made way" and full["moved"] > 2.2 and 400 <= full["ms"] <= 650, full)
        walled = dash("wall", hidden)
        s.expect("a dodge toward a wall ends early, at the wall (shorter and sooner than the open one)",
                 walled["outcome"] == "made way" and walled["moved"] < full["moved"] - 0.8 and walled["ms"] < full["ms"] - 100, {"wall": walled, "open": full})

        # Death inside a committed windup: the attack never releases. A fresh pair each try; the
        # kill goes as soon as W's windup shows (its `fighter` row), well inside 650 ms.
        code = next(c["code"] for c in s.rows("SELECT skill, code FROM skill_card") if c["skill"] == "attack")
        tries = []
        for k in range(3):
            w, y = fresh(2)
            clear({w, y})
            stage(w, opened, f"death-{k}")
            s.call("place_near", y, w)
            s.graph(y, {"wait": 60})
            time.sleep(0.5)
            hp0 = s.vitals(y)["hp"]
            t0 = now()
            s.http_call("set_behavior", [w, json.dumps({"seq": [{"do": {"skill": "attack", "target": {"id": y}}}, {"wait": 30 + next(rounds)}]})])
            end = time.monotonic() + 5
            seen = None
            while time.monotonic() < end and not seen:
                f = s.http_rows(f"SELECT act, act_ms, release_ms FROM fighter WHERE id = {w}")
                seen = next((r for r in f if r["act"] == code and r["act_ms"] >= t0), None)
            if seen:
                s.http_call("kill", [w, "verify: killed inside a windup"])
                killed_ms = now()
            time.sleep(1.5)
            use = next((x for x in s.rows("SELECT * FROM skill_use", f"death-uses-{k}") if x["at_ms"] >= t0 and x["actor"] == w and x["skill"] == "attack"), None)
            dead = s.rows(f"SELECT alive, cause FROM character WHERE id = {w}")[0]
            hit = [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {y}") if r["at_ms"] >= t0 and r["subject"] == w and "attacked you" in r["text"]]
            tries.append({"windup": seen, "use": use, "dead": dead, "hit": hit, "y_hp": [hp0, s.vitals(y)["hp"]]})
            if seen and use:
                break
        last = tries[-1]
        use = last["use"]
        s.expect("death inside a committed windup ends it: the attack never releases and lands nothing",
                 last["windup"] and use and use["accepted_ms"] > 0 and use["released_ms"] == 0 and not last["dead"]["alive"] and not last["hit"] and last["y_hp"][1] >= last["y_hp"][0] - 0.01,
                 {"tries": tries})

        # A condition the dash ends: shipped, the dodge runs on; uncommitted by the world's laws,
        # it is broken off; the jump, still committed there, runs on.
        u = standing("shipped", "dodge")
        s.expect("shipped: a routine's dodge runs its course though the condition that started it (standing) stops holding", u["outcome"] == "made way", u)
        s.call("install_script", inst.compose_laws(shipped, "fn dodge_combat() { let s = base_dodge_combat(); s.committed = false; s }"))
        src = s.rows("SELECT source FROM script WHERE name = 'skills'")[0]["source"]
        s.expect("the world's laws make the dodge uncommitted (an overlay over the shipped script)", "base_dodge_combat" in src and "s.committed = false" in src, len(src))
        time.sleep(1.5)
        u = standing("uncommitted", "dodge")
        s.expect("uncommitted by the world's laws: the same routine's dodge is broken off as its condition stops holding", u["outcome"].startswith("broken off"), u)
        j = standing("jump", "jump")
        s.expect("the jump, still committed in that world, runs its course", j["outcome"] == "made way", j)
    finally:
        s.call("install_script", shipped, check=False)
        # Off the spots, so the next run on this world finds them clear.
        for k, c in enumerate(cast):
            s.call("set_behavior", c, json.dumps({"wait": 120}), check=False)
            s.call("place_at", c, opened[0] + 60 + 2 * (k % 10), opened[1] + 50 + 2 * (k // 10), check=False)


def doing_cost(s):
    """What the `doing` condition costs in a crowded fight (docs/PERCEPTION.md, "What someone is
    visibly doing", cost): `spawn_battle` packs N spear fighters within 14 m; each attacks the
    nearest person and defends when threatened. Two windows of `living/tools/bench.py` (profiling
    spans): the battle's own graphs (`threatened`), then the same graphs with the guard read from
    `{"doing": {"who": "person", "is": "hostile", "phase": "about to release", "at_me": true}}`.
    Reports `brain.doing` (count, p50, p99, ms/s), `brain.scene` and the tick in each. No pass
    mark: a measurement. N from DOING_COST_N (default 100), seconds from DOING_COST_S (20)."""
    n = int(os.environ.get("DOING_COST_N", "100"))
    secs = int(os.environ.get("DOING_COST_S", "20"))
    before = {c["id"] for c in s.rows("SELECT id FROM character")}
    s.call("spawn_battle", n)
    fighters = [c["id"] for c in s.rows("SELECT id, name FROM character") if c["id"] not in before and c["name"].startswith("Fighter")]
    s.expect("the battle's fighters are spawned", len(fighters) >= n * 0.9, len(fighters))

    def bench(label):
        r = subprocess.run(["python3", str(ROOT / "living/tools/bench.py"), "--db", s.db, "--seconds", str(secs), "--settle", "2", "--log-lines", str(secs * 4000 + 20000)],
                           capture_output=True, text=True, timeout=secs * 6 + 300)
        (s.out / f"{s.name}-bench-{label}.txt").write_text(r.stdout + r.stderr)
        rep = json.loads(r.stdout[r.stdout.index("{"):])
        (s.out / f"{s.name}-bench-{label}.json").write_text(json.dumps(rep, indent=2) + "\n")
        return rep

    def pick(rep):
        sp = rep.get("spans_ms", {})
        return {"tick_ms": rep.get("tick_ms"), "evals_per_s": rep.get("evals_per_s"), "combat": rep.get("combat"), **{k: sp.get(k) for k in ("brain.doing", "brain.scene", "tick.combat")}}

    base = bench("threatened")
    for fid in fighters:
        defend = "dodge" if fid % 2 == 0 else "block"
        s.call("set_behavior", fid, json.dumps({"first": {"label": "combat", "children": [
            {"if": {"cond": {"doing": {"who": "person", "is": "hostile", "phase": "about to release", "at_me": True}}, "then": {"do": {"skill": defend}}}},
            {"do": {"skill": "attack", "target": {"nearest": "person"}}}]}}))
    s.rows(f"SELECT * FROM brain WHERE id = {fighters[0]}", "installed-graph")
    arm = bench("doing")
    out = {"fighters": len(fighters), "seconds": secs, "threatened": pick(base), "doing": pick(arm),
           "graph_scenes": {"threatened": base.get("graph_scenes"), "doing": arm.get("graph_scenes")}}
    (s.out / f"{s.name}-cost.json").write_text(json.dumps(out, indent=2) + "\n")
    print(json.dumps(out, indent=2), flush=True)
    s.expect("the doing condition was evaluated and timed", (arm.get("spans_ms", {}).get("brain.doing") or {}).get("n", 0) > 0, out["doing"])
    for fid in fighters:
        s.call("set_behavior", fid, json.dumps({"wait": 300}), check=False)


def open_ground(s, actor, west, east, south, north, used):
    """Stand `actor` on open ground for a scene laid out round it: every tile from `west` m west to
    `east` m east and `south` to `north` m in y of the spot walkable with no body on it, the spot
    30 m and more from those in `used` (appended). Scenes that placed others at fixed offsets from
    where `spawn_crowd` dropped the actor put them on rock or water at times, and `place_at` then
    moved them up to 6 m (outcomes' far target behind rock on the island, gate-1123043533-a3bfe2);
    returns the actor's position."""
    W, H, at, walk = world_tiles(s)
    taken = {(math.floor(b["x"]), math.floor(b["y"])) for b in s.rows("SELECT x, y FROM body")}
    for y in range(south + 8, H - north - 8, 3):
        for x in range(west + 8, W - east - 8, 2):
            if any(math.dist((x + .5, y + .5), q) < 30 for q in used):
                continue
            if all(walk(x + i, y + d) and (x + i, y + d) not in taken for d in range(-south, north + 1) for i in range(-west, east + 1)):
                used.append((x + .5, y + .5))
                s.call("place_at", actor, x + .5, y + .5)
                time.sleep(0.5)
                return body_at(s, actor)
    raise RuntimeError("no open ground for the scene on this map")


def outcomes(s):
    """Whoever strikes or shoots is told how it came out (the `force_outcomes` law,
    docs/COMBAT_MIND.md §3.1). Before 2026-11-11 a mind-held archer was never told how its
    arrow went (0 of 10 tries in the wolves trials), while `attack` reported "hit for 7".
    Three minded people (`spawn_crowd`, no mind service): an archer shoots a still target 4.5 m
    off (told "struck …: hit for N" when the arrow lands), a striker beside the target strikes
    it (told "hit for N"), the archer looses at an empty point past its sight (told it came to
    nothing), and with the law off a hit is not told."""
    a, b, c = s.people(3)
    # Earlier scenes on the same world (a duel's strikes in `fov`) leave outcome lines of their own.
    t_scene = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    used = []
    here = open_ground(s, a, 21, 6, 1, 2, used)
    # 4.5 m: within sight by night too (6 m), so the archer sees its target at any hour.
    s.call("place_at", b, here[0] + 4.5, here[1])
    s.call("place_at", c, here[0] + 4.5, here[1] + 1.2)
    s.call("grant_items", a, "bow", 1)
    s.call("grant_items", a, "arrow", 20)
    time.sleep(1.0)
    gap = apart(s, a, b)
    s.expect("archer and target 4-8 m apart, in the open", 4.0 <= gap <= 8.0, gap)

    def own(actor, words):
        return [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {actor}") if r["kind"] == "own" and words in r["text"]]

    s.graph(a, {"seq": [{"do": {"skill": "bowshot", "target": {"id": b}}}, {"wait": 60}]})
    hit = s.wait(lambda: own(a, "You finished: bowshot") or own(a, "You failed to bowshot"), seconds=20)
    s.rows(f"SELECT * FROM experience WHERE observer = {a}", "archer-told")
    s.rows(f"SELECT * FROM skill_use WHERE actor = {a}", "archer-uses")
    s.expect("the archer is told its arrow struck the target, with the damage",
             any("struck" in r["text"] and ("hit for" in r["text"] or "got through" in r["text"]) for r in hit), [r["text"] for r in hit])

    s.graph(c, {"seq": [{"do": {"skill": "strike", "target": {"id": b}}}, {"wait": 60}]})
    blow = s.wait(lambda: own(c, "You finished: strike") or own(c, "You failed to strike"), seconds=20)
    s.rows(f"SELECT * FROM experience WHERE observer = {c}", "striker-told")
    s.expect("the striker is told its blow's outcome", any("hit for" in r["text"] or "got through" in r["text"] for r in blow), [r["text"] for r in blow])

    # An arrow loosed at an empty point 20 m off (beyond day sight, 11 m) comes to nothing.
    far = (here[0] - 20.0, here[1])
    s.graph(a, {"seq": [{"do": {"skill": "bowshot", "target": {"at": [far[0], far[1]]}}}, {"wait": 60}]})
    gone = s.wait(lambda: [r for r in own(a, "You failed to bowshot") if any(w in r["text"] for w in ("out of your sight", "hit nothing", "struck a wall"))], seconds=20)
    s.expect("an arrow that reaches no one is told as coming to nothing", bool(gone), [r["text"] for r in gone])

    # Bounded to the maker: every outcome line in the world for these moves is the archer's or
    # the striker's own, never a bystander's or the target's.
    lines = [r for r in s.rows("SELECT observer, kind, text, at_ms FROM experience", "outcome-lines")
             if r["kind"] == "own" and r["at_ms"] >= t_scene and any(r["text"].startswith(p) for p in ("You finished: bowshot", "You failed to bowshot", "You finished: strike", "You failed to strike"))]
    s.expect("outcome lines reach the one who made the move only",
             lines and all((r["observer"] == a) == ("bowshot" in r["text"]) and r["observer"] in (a, c) for r in lines),
             sorted({(r["observer"], r["text"][:40]) for r in lines}))

    # The switch: with the law off, a hit is not told (the archer's lines stay as they were).
    set_law(s, "force_outcomes", False)
    before = len(own(a, "You finished: bowshot"))
    s.graph(a, {"seq": [{"do": {"skill": "bowshot", "target": {"id": b}}}, {"wait": 60}]})
    s.wait(lambda: [u for u in s.rows(f"SELECT outcome FROM skill_use WHERE actor = {a}") if u["outcome"].startswith("struck")][1:], seconds=20)
    time.sleep(1.0)
    after = len(own(a, "You finished: bowshot"))
    s.rows(f"SELECT * FROM skill_use WHERE actor = {a}", "archer-uses-law-off")
    set_law(s, "force_outcomes", True)
    s.expect("with force_outcomes off, a hit is not told", after == before, {"before": before, "after": after})

    names_told(s, used)
    missiles_told(s, used)


def missiles_told(s, used=None):
    """A hit by a missile is told as a shot, never as an attack (fix-missile-told): to the one
    struck, by the shooter as it perceives them when it sees them ("A stranger shot you with an
    arrow: hit for 7"), else by the missile alone ("An arrow struck you from somewhere you could
    not see: hit for 7"); to a witness the same way ("A stranger shot a stranger with an
    arrow"). The missile is named by its skill's `called` (`<skill>_missile`). Four strangers:
    an archer, a target 4.5 m off (within night sight) with a witness beside it, and a far target 19 m off (past day
    sight, within the bow's 22 m) shot at by a point aim. No line any of them is told about the
    arrows says "attacked", and the unseen shot names no one."""
    a, b, w, f = s.people(4)
    here = open_ground(s, a, 1, 20, 7, 2, [] if used is None else used)
    # 4.5 m: within sight by night too (6 m); the far target stays past day sight (11 m), and
    # the line to it passes 1.4 m clear of the near target and the witness.
    s.call("place_at", b, here[0] + 4.5, here[1])
    s.call("place_at", w, here[0] + 4.5, here[1] + 1.5)
    s.call("place_at", f, here[0] + 19.0, here[1] - 6.0)
    s.call("grant_items", a, "bow", 1)
    s.call("grant_items", a, "arrow", 20)
    time.sleep(1.0)
    names = {c["id"]: c["name"] for c in s.rows("SELECT id, name FROM character") if c["id"] in (a, b, w, f)}

    def lines(obs):
        return s.rows(f"SELECT kind, subject, text FROM experience WHERE observer = {obs}")

    s.graph(a, {"seq": [{"do": {"skill": "bowshot", "target": {"id": b}}}, {"wait": 60}]})
    struck = s.wait(lambda: [r for r in lines(b) if r["kind"] == "attacked"], seconds=20)
    s.rows(f"SELECT * FROM experience WHERE observer = {b}", "shot-victim-told")
    s.expect("the one struck is told it was shot with an arrow, by the shooter as it sees them",
             any(re.match(r"^(A stranger|Someone[^:]*) shot you with an arrow: (hit for \d+|blocked, \d+ got through)$", r["text"]) and r["subject"] == a for r in struck),
             [r["text"] for r in struck])
    seen = s.wait(lambda: [r for r in lines(w) if r["kind"] == "fight"], seconds=10)
    s.rows(f"SELECT * FROM experience WHERE observer = {w}", "shot-witness-told")
    s.expect("a witness who sees the shooter is told it shot the one struck with an arrow",
             any(re.search(r"shot .* with an arrow", r["text"]) for r in seen), [r["text"] for r in seen])

    s.graph(a, {"seq": [{"do": {"skill": "bowshot", "target": {"at": [here[0] + 19.0, here[1] - 6.0]}}}, {"wait": 60}]})
    far = s.wait(lambda: [r for r in lines(f) if r["kind"] == "attacked"], seconds=20)
    s.rows(f"SELECT * FROM experience WHERE observer = {f}", "unseen-victim-told")
    s.rows(f"SELECT * FROM skill_use WHERE actor = {a}", "archer-uses")
    s.expect("one struck by an unseen shooter is told only the arrow, from somewhere it could not see",
             any(re.match(r"^An arrow struck you from somewhere you could not see: (hit for \d+|blocked, \d+ got through)$", r["text"]) and r["subject"] == 0 for r in far),
             [(r["text"], r["subject"]) for r in far])
    told = [r for o in (b, w, f) for r in lines(o) if r["kind"] in ("attacked", "fight", "combat")]
    s.expect("no line about the arrows says \"attacked\", or a name its hearer was not told",
             told and not [r for r in told if "attacked" in r["text"] or any(n in r["text"] for n in names.values())],
             [r["text"] for r in told])


def names_told(s, used=None):
    """Every told line names others as the teller perceives them (fix-kill-name): a name it was
    told, else "a stranger" (or "a baby", the far label), never a real name it does not know.
    Four strangers (`spawn_crowd`) act on each other through the ordinary acts: a gift, an offer
    and its acceptance (a trade), a demand, teaching, a bow shot, and a melee strike until the
    one struck dies, with a fourth standing by as witness. Then no line any of them was told,
    and no outcome in their `skill_use`, carries the name of one of the others it has not been
    introduced to (`acquaintance`). Before fix-kill-name a melee kill read "killed Agnes Fenner",
    and an arrow's record "struck Wren"."""
    p, q, r, w = s.people(4)
    here = open_ground(s, p, 1, 3, 1, 3, [] if used is None else used)
    for who, (dx, dy) in ((q, (1.2, 0.0)), (r, (0.0, 1.2)), (w, (2.5, 2.5))):
        s.call("place_at", who, here[0] + dx, here[1] + dy)
    s.call("grant_items", p, "stone", 3)
    s.call("grant_items", p, "spear", 1)
    s.call("grant_items", p, "bow", 1)
    s.call("grant_items", p, "arrow", 10)
    s.call("grant_items", q, "berries", 3)
    s.call("grant_items", r, "berries", 3)
    s.call("grant_know_how", p, "fire")
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    time.sleep(1.0)
    s.act(p, {"do": "give", "target": {"id": q}, "item": "stone", "qty": 1})
    s.act(p, {"do": "offer", "target": {"id": q}, "item": "stone", "qty": 1, "want": "berries", "want_qty": 1})
    time.sleep(3.0)
    s.act(q, {"do": "accept", "target": {"id": p}})
    s.act(p, {"do": "demand", "target": {"id": r}, "item": "berries", "qty": 1, "text": "a toll"})
    time.sleep(3.0)
    s.act(p, {"do": "teach", "target": {"id": q}, "item": "fire"})
    # Teaching takes a while: wait for its outcome (done or not) before the next scene.
    s.wait(lambda: [e for e in s.rows(f"SELECT kind, text FROM experience WHERE observer = {p}") if e["kind"] == "act" and "teach" in e["text"]], seconds=90, every=2)
    # A shot at the witness-to-be, then the strike that kills r, the witness standing by.
    s.graph(p, {"seq": [{"do": {"skill": "bowshot", "target": {"id": w}}}, {"wait": 60}]})
    time.sleep(3.0)
    s.call("place_at", w, here[0] + 2.5, here[1] + 2.5)
    s.graph(p, {"seq": [{"do": {"skill": "strike", "target": {"id": r}}}, {"wait": 1}]})
    s.wait(lambda: not [c for c in s.rows(f"SELECT id, alive FROM character WHERE id = {r}") if c["alive"]], seconds=120, every=2)
    s.graph(p, {"wait": 60})
    time.sleep(2.0)
    people = {c["id"]: c["name"] for c in s.rows("SELECT id, name FROM character") if c["id"] in (p, q, r, w)}
    known = {(a["observer"], a["known"]) for a in s.rows("SELECT * FROM acquaintance") if a["observer"] in people}
    lines = [e for e in s.rows("SELECT id, observer, kind, text, at_ms FROM experience", "names-lines") if e["observer"] in people and e["at_ms"] >= t0]
    uses = [u for u in s.rows("SELECT id, actor, skill, outcome FROM skill_use", "names-uses") if u["actor"] in people]

    def leaks(observer, text):
        return [n for i, n in people.items() if i != observer and (observer, i) not in known and re.search(rf"\b{re.escape(n)}\b", text or "")]
    bad = [(e["observer"], e["kind"], e["text"][:120], leaks(e["observer"], e["text"])) for e in lines if leaks(e["observer"], e["text"])]
    bad += [(u["actor"], "skill_use:" + u["skill"], (u["outcome"] or "")[:120], leaks(u["actor"], u["outcome"])) for u in uses if leaks(u["actor"], u["outcome"])]
    kill = [e["text"] for e in lines if e["observer"] == p and e["kind"] == "own" and "killed" in e["text"]]
    seen_death = [e["text"] for e in lines if e["observer"] == w and "killed" in e["text"]]
    told = {k: [e["text"][:90] for e in lines if k in e["text"]][:3] for k in ("gave", "offer", "traded", "demand", "taught", "teach", "bowshot", "strike", "killed")}
    (s.out / f"{s.name}-names.json").write_text(json.dumps({"people": people, "known": sorted(known), "told_p": told, "kill": kill, "witness": seen_death, "leaks": bad}, indent=1) + "\n")
    s.expect("the killer is told the kill (a melee kill of a stranger)", bool(kill), [e["text"] for e in lines if e["observer"] == p][-8:])
    s.expect("the witness is told of the death", bool(seen_death), [e["text"] for e in lines if e["observer"] == w][-8:])
    s.expect("no told line or own outcome names someone the teller does not know", not bad, bad[:8])


def owners(s):
    """Whose a structure is, and what places are called, reach only those who know (owner-known,
    docs/PERCEPTION.md). On a world with an authored plan (`--seed plan-test`, or `cullet`):
    the public `land` row's params carry none of the seed's lot, spot or street names, which the
    private `land_plan` keeps; a newcomer standing at a resident's house is told only "house" (no
    `by` or `home_of` in its deliberation scene, no "built by" in what it notices, the owner's
    name nowhere), while the owner, and someone of the owner's community, are told whose it is."""
    seed = json.loads((ROOT / "living/seeds" / f"{json.loads((s.out / 'state.json').read_text())['seed']}.json").read_text())
    plan = seed["map"]["params"]["plans"][0]
    names = sorted({l["name"] for l in plan["lots"] if l.get("name")} | {sp["name"] for l in plan["lots"] for sp in l.get("spots", [])} | {st["id"] for st in plan.get("streets", []) if st.get("id")})
    public = s.rows("SELECT params FROM land", "land-public")[0]["params"]
    private = s.rows("SELECT params FROM land_plan", "land-private")
    s.expect("the public land row carries none of the seed's lot, spot or street names", not [n for n in names if f'"{n}"' in public], [n for n in names if f'"{n}"' in public][:6])
    s.expect("land_plan (private) keeps the full parameters with the names", private and all(f'"{n}"' in private[0]["params"] for n in names[:5]), len(private))
    s.expect("the public land row is no bigger than the full parameters (no defaults written out)", private and len(public) <= len(private[0]["params"]), f"{len(public)} vs {len(private[0]['params']) if private else None} bytes")
    people = {c["id"]: c for c in s.rows("SELECT id, name, alive, kind FROM character")}
    owned = [h for h in s.rows("SELECT id, kind, owner, x, y FROM structure", "owned") if h["owner"] and h["kind"] != "remains" and people.get(h["owner"], {}).get("alive")]
    houses = sorted(owned, key=lambda h: h["kind"] != "house")
    s.expect("a structure with a living owner", bool(houses), len(houses))
    members = {m["member"]: m["community"] for m in s.rows("SELECT member, community FROM membership")}
    house = next((h for h in houses if h["owner"] in members and any(o != h["owner"] and c == members[h["owner"]] and people.get(o, {}).get("alive") and people[o]["kind"] == "person" for o, c in members.items())), houses[0])
    owner = house["owner"]
    owner_name = people[owner]["name"]
    fellow = next((o for o, c in members.items() if o != owner and c == members.get(owner) and people.get(o, {}).get("alive") and people[o]["kind"] == "person"), None)

    def scene_of(who, marker):
        s.call("place_at", who, house["x"] + 1.5, house["y"] + 1.5)
        time.sleep(1.0)
        s.call("set_behavior", who, json.dumps({"think": f"I finished my plan. verify owners {marker}"}))
        row = s.wait(lambda: s.rows(f"SELECT * FROM deliberation WHERE actor = {who}"), seconds=60, every=2)[0]
        (s.out / f"{s.name}-scene-{marker}.json").write_text(row["scene"] + "\n")
        scene = json.loads(row["scene"])
        entry = next((x for x in scene.get("structures", []) if x.get("id") == house["id"]), None)
        s.call("set_behavior", who, json.dumps({"wait": 120}))
        return scene, entry, row["scene"]

    newcomer = s.people(1)[0]
    scene, entry, text = scene_of(newcomer, "newcomer")
    s.expect("the newcomer's scene shows the structure without whose it is", entry is not None and "by" not in entry and "home_of" not in entry, entry)
    noticed = [e["text"] for e in s.rows(f"SELECT kind, text FROM experience WHERE observer = {newcomer}") if house["kind"] in e["text"]]
    s.expect("the newcomer's own lines and scene never name the owner", owner_name not in text and not [t for t in noticed if owner_name in t or "built by" in t], noticed[:4])
    scene, entry, _ = scene_of(owner, "owner")
    s.expect("the owner is told the structure is its own", entry is not None and ("home_of" in entry or "by" in entry), entry)
    if fellow:
        scene, entry, _ = scene_of(fellow, "fellow")
        s.expect("someone of the owner's community is told whose it is, by name", entry is not None and owner_name in (entry.get("home_of"), entry.get("by")), {"entry": entry, "owner": owner_name})
    owners_away(s, house, owner, owner_name, fellow, newcomer)


FAR = "someone too far away to make out"


def owners_away(s, house, owner, owner_name, fellow, newcomer):
    """Where the owner stands never matters (house-owner-label, docs/PERCEPTION.md "Whose a thing
    is"): whether one can make someone out is about the person in sight, never their house. An
    overlay of the world's script makes anyone past 4 m too far away to make out (as Cullet's
    `perceived_of` does past 24 m) and lets a storage show its owner (`shows_owner`). With the owner
    50 m off: the fellow's scene still names the house's owner (`home_of`, `by`); a campfire the
    owner built is noticed by the fellow as "built by <owner>" and by the newcomer with no owner;
    the owner's storage, which shows its owner, is named to the newcomer too; and the newcomer's
    theft from it is witnessed by the fellow as taken "from <owner>'s storage". Those lines carry
    the owner by id (never a far figure's handle), and a line that does not name the owner does not
    carry them (subject 0). The world's own script is installed again at the end."""
    if not fellow:
        s.expect("someone of the owner's community, for the away checks", False, "no fellow in the owner's community")
    base = s.rows("SELECT source FROM script")[0]["source"]
    far_law = 'fn perceived_of(p) { let r = base_perceived_of(p); if !p.self && p.dist > 4.0 { r.name = false; r.health = "none"; r.far = true; } r }'
    shows = 'fn structures() { let l = base_structures(); for i in 0..l.len() { if l[i].name == "storage" { l[i].shows_owner = true; } } l }'
    overlay = base.replace("fn perceived_of(p)", "fn base_perceived_of(p)", 1).replace("fn structures()", "fn base_structures()", 1) + "\n" + far_law + "\n" + shows + "\n"
    (s.out / f"{s.name}-overlay.rhai").write_text(overlay)
    hx, hy = house["x"], house["y"]
    try:
        s.call("install_script", overlay)
        for who in (owner, fellow, newcomer):
            s.graph(who, {"wait": 300})
        # The two onlookers far apart, so neither notices the owner's new things before its turn.
        s.call("place_at", fellow, hx + 1.5, hy - 40.0)
        s.call("place_at", newcomer, hx + 1.5, hy + 40.0)
        s.call("place_at", owner, hx + 1.5, hy + 1.5)
        time.sleep(1.0)
        s.call("place_structure", owner, "campfire")
        s.call("grant_items", owner, "berries", 3)
        s.call("place_at", owner, hx + 1.5, hy + 4.0)
        s.call("place_structure", owner, "storage")
        mine = {r["kind"]: r for r in sorted(s.rows(f"SELECT * FROM structure WHERE owner = {owner}", "owner-structures"), key=lambda r: r["id"])}
        fire, store = mine.get("campfire"), mine.get("storage")
        s.expect("the owner's new campfire and storage", fire and store, list(mine))
        s.act(owner, {"do": "store", "item": "berries", "qty": 3, "target": {"id": store["id"]}})
        s.wait(lambda: [e for e in s.rows(f"SELECT kind, text FROM experience WHERE observer = {owner}") if e["kind"] == "act" and "stored 3 berries" in e["text"]], seconds=30)
        s.call("place_at", owner, hx + 50.0, hy)
        time.sleep(1.5)
        ob = s.rows(f"SELECT * FROM body WHERE id = {owner}")[0]
        s.expect("the owner is far from its house (50 m)", abs(ob["x"] - hx) > 40, ob)

        def scene_at(who, marker, x, y):
            since = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
            s.call("place_at", who, x, y)
            time.sleep(1.5)
            s.call("set_behavior", who, json.dumps({"think": f"I finished my plan. verify owners {marker}"}))
            row = s.wait(lambda: s.rows(f"SELECT * FROM deliberation WHERE actor = {who}"), seconds=60, every=2)[0]
            (s.out / f"{s.name}-scene-{marker}.json").write_text(row["scene"] + "\n")
            s.call("set_behavior", who, json.dumps({"wait": 300}))
            rows = [e for e in s.rows(f"SELECT at_ms, kind, subject, object, text FROM experience WHERE observer = {who}") if e["at_ms"] >= since]
            (s.out / f"{s.name}-lines-{marker}.json").write_text(json.dumps(rows, indent=1) + "\n")
            scene_at.rows = rows
            return json.loads(row["scene"]), [e["text"] for e in rows]

        scene, lines = scene_at(fellow, "fellow-away", hx + 1.5, hy + 2.5)
        by_id = {x.get("id"): x for x in scene.get("structures", [])}
        h = by_id.get(house["id"], {})
        s.expect("owner away: the fellow's scene still names the house's owner", h.get("home_of") == owner_name and h.get("by") == owner_name, h)
        s.expect("owner away: no structure in the fellow's scene is labelled by a far figure", not [x for x in scene.get("structures", []) if FAR in json.dumps(x)], [x for x in scene.get("structures", []) if FAR in json.dumps(x)])
        s.expect("owner away: the fellow notices the owner's campfire as built by them, by name", any(f"campfire built by {owner_name}" in t for t in lines), [t for t in lines if "campfire" in t])
        s.expect("the fellow's notice line is about the owner by id, not a far figure's handle", [e["subject"] for e in scene_at.rows if "campfire built by" in e["text"]] == [owner], [e for e in scene_at.rows if "campfire" in e["text"]])
        # The newcomer, a stranger to the owner, beside the fellow: it watches the theft too.
        scene, lines = scene_at(newcomer, "newcomer-away", hx + 2.0, hy + 3.5)
        by_id = {x.get("id"): x for x in scene.get("structures", [])}
        s.expect("a stranger's house stays unnamed to the newcomer", "home_of" not in by_id.get(house["id"], {}) and "by" not in by_id.get(house["id"], {}), by_id.get(house["id"]))
        s.expect("the newcomer notices the campfire with no owner", any("campfire" in t for t in lines) and not any(f"campfire built by" in t for t in lines), [t for t in lines if "campfire" in t])
        s.expect("an owner the line does not name is not tied to it (subject 0)", [e["subject"] for e in scene_at.rows if e["text"].startswith("You notice a campfire")] == [0], [e for e in scene_at.rows if "campfire" in e["text"]])
        s.expect("a storage that shows its owner (shows_owner) names the owner to the newcomer", by_id.get(store["id"], {}).get("by") == owner_name, by_id.get(store["id"]))
        s.expect("the newcomer notices the storage as built by the owner, by name", any(f"storage built by {owner_name}" in t for t in lines), [t for t in lines if "storage" in t])
        since = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        # Place the fellow beside the newcomer (on the same side of the house wall, in sight of
        # the store): a fixed +y offset snaps behind a north-facing house's wall.
        s.call("place_near", fellow, newcomer)
        s.act(newcomer, {"do": "take", "item": "berries", "qty": 1, "target": {"id": store["id"]}})
        seen = s.wait(lambda: [e["text"] for e in s.rows(f"SELECT at_ms, kind, text FROM experience WHERE observer = {fellow}") if e["at_ms"] >= since and e["kind"] == "took"], seconds=40)
        (s.out / f"{s.name}-theft-seen.json").write_text(json.dumps(seen, indent=1) + "\n")
        s.expect("owner away: the fellow sees the berries taken from the owner's storage, by name", any(f"from {owner_name}'s storage" in t for t in seen), seen)
        took = [e for e in s.rows(f"SELECT at_ms, kind, subject, object, text FROM experience WHERE observer = {fellow}", "theft-rows") if e["at_ms"] >= since and e["kind"] == "took"]
        s.expect("the theft line's object is the owner by id, not a far figure's handle", took and all(e["object"] == owner for e in took), took)
    finally:
        s.call("install_script", base, check=False)



def apart_intent(s):
    """`apart` on the movement intents (docs/PACK_MIND.md, A5): bodies holding `keep_distance`
    3-5 m from one standing person, bunched on one side at the start, spread round it when each
    also keeps `apart` m from others of its own kind it sees, and stay bunched without it. The
    same for four people and for four wolves (any kind; a wolf's `keep_distance` is no attack,
    so no dare applies). Also: `apart` is refused on an intent that does not take it and out of
    its range, and with no one of its kind near a body holds its band as before."""
    c = open_patch(s, 16)
    centre, *ring = s.people(5)
    s.graph(centre, {"wait": 300})
    s.call("place_at", centre, *c)
    # Awake ones: a sleeper (a `slumber` row or a sleep under way) keeps lying where it is,
    # whatever graph it is given, until something wakes it.
    sleeping = {r["actor"] for r in s.rows("SELECT actor FROM slumber")} | {r["id"] for r in s.rows("SELECT id, skill FROM activity") if r["skill"] == "sleep"}
    wolves = [w["id"] for w in s.rows("SELECT id, stage FROM character WHERE kind = 'wolf' AND alive = true") if w["stage"] >= 2 and w["id"] not in sleeping][:4]
    s.expect("four grown wolves, awake, to use", len(wolves) == 4, {"awake": wolves, "asleep": sorted(sleeping)})
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    starts = [(-4.0, 0.0), (-4.0, 0.8), (-4.3, -0.7), (-3.7, 0.4)]

    def coverage(ids):
        t = now()
        cx, cy = body_at(s, centre, t)
        b = sorted(math.atan2(body_at(s, i, t)[1] - cy, body_at(s, i, t)[0] - cx) % (2 * math.pi) for i in ids)
        gaps = [b[k + 1] - b[k] for k in range(len(b) - 1)] + [b[0] + 2 * math.pi - b[-1]]
        dists = [math.dist(body_at(s, i, t), (cx, cy)) for i in ids]
        near = min(math.dist(body_at(s, i, t), body_at(s, j, t)) for i in ids for j in ids if i < j)
        return {"coverage": round(math.degrees(2 * math.pi - max(gaps)), 1), "dists": [round(d, 2) for d in dists], "nearest_pair": round(near, 2)}

    out = {}
    for kind, ids in (("people", ring), ("wolves", wolves)):
        for arm, extra in (("without", {}), ("apart4", {"apart": 4}), ("apart6", {"apart": 6})):
            for i, (dx, dy) in zip(ids, starts):
                s.graph(i, {"wait": 300})
                s.call("place_at", i, c[0] + dx, c[1] + dy)
            time.sleep(1.5)
            for i in ids:
                s.graph(i, {"do": {"skill": "keep_distance", "target": {"id": centre}, "min": 3, "max": 5, "qty": 60, **extra}})
            time.sleep(14)
            out[f"{kind}-{arm}"] = coverage(ids)
            for i in ids:
                s.graph(i, {"wait": 300})
            for i in ids:
                s.call("place_at", i, c[0] + 12, c[1] + 12 + ids.index(i))
            time.sleep(0.5)
    (s.out / f"{s.name}-apart.json").write_text(json.dumps(out, indent=1) + "\n")
    for kind in ("people", "wolves"):
        w0, w4, w6 = out[f"{kind}-without"], out[f"{kind}-apart4"], out[f"{kind}-apart6"]
        s.expect(f"{kind}: without apart they stay bunched on one side (coverage under 90°)", w0["coverage"] < 90, w0)
        s.expect(f"{kind}: apart 4 spreads them round it (coverage at least 150°, nearest pair at least 3 m)", w4["coverage"] >= 150 and w4["nearest_pair"] >= 3.0, w4)
        s.expect(f"{kind}: apart 6 spreads them wider than apart 4", w6["coverage"] > w4["coverage"], {"apart4": w4["coverage"], "apart6": w6["coverage"]})
        s.expect(f"{kind}: with apart each still holds its band (2.5-5.5 m)", all(2.5 <= d <= 5.5 for d in w4["dists"] + w6["dists"]), {"apart4": w4["dists"], "apart6": w6["dists"]})
    # Refusals: apart on an intent that does not take it, and out of its range.
    a = ring[0]
    for node, words in (({"do": {"skill": "back_off", "target": {"id": centre}, "apart": 4}}, "`apart` is for"),
                        ({"do": {"skill": "circle", "target": {"id": centre}, "apart": 0.5}}, "from 1 to 12")):
        r = s.call("set_behavior", a, json.dumps(node), check=False)
        said = (r.stdout or "") + (r.stderr or "")
        s.expect(f"refused: {words}", r.returncode != 0 and words in said, (r.returncode, said[-300:]))


def howl_reach(s):
    """A howl carries by its loudness (docs/PACK_MIND.md, decision 2): the shipped howl has no
    range of its own but loudness 2, so it reaches twice each listener's hearing (18 m on a world
    whose people hear 9 m), and, as loud as a shout, it wakes a sleeper within `wake_reach`
    (`wake_loudness` 2). On an open line: a wolf howls; a person asleep 6 m off wakes, told the
    howl; one awake 15 m off hears it; one 25 m off does not."""
    line = open_line(s, length=30)
    hearing = law_value(s, "wake_reach")
    sleeping = {r["actor"] for r in s.rows("SELECT actor FROM slumber")} | {r["id"] for r in s.rows("SELECT id, skill FROM activity") if r["skill"] == "sleep"}
    wolf = next(w["id"] for w in s.rows("SELECT id, stage FROM character WHERE kind = 'wolf' AND alive = true") if w["stage"] >= 2 and w["id"] not in sleeping)
    near, mid, far = s.people(3)
    s.graph(wolf, {"wait": 300})
    s.call("place_at", wolf, *line[0])
    s.call("place_at", near, *line[6])
    s.call("place_at", mid, *line[15])
    s.call("place_at", far, *line[25])
    s.graph(near, {"seq": [{"do": "sleep"}, {"wait": 300}]})
    # (`hearing` above is the wake reach: a loud sound wakes a sleeper within it)
    s.wait(lambda: s.rows(f"SELECT * FROM slumber WHERE actor = {near}"), seconds=30)
    s.graph(wolf, {"seq": [{"do": {"skill": "signal", "item": "howl"}}, {"wait": 300}]})
    s.wait(lambda: s.told(mid, "a long howl", "signal"), seconds=20)
    time.sleep(3)
    heard = {who: [r["text"] for r in s.told(i, "a long howl", "signal")] for who, i in (("6 m, asleep", near), ("15 m", mid), ("25 m", far))}
    (s.out / f"{s.name}-heard.json").write_text(json.dumps({"heard": heard, "wake_reach": hearing}, indent=1) + "\n")
    s.expect("a person 15 m off hears the howl (within twice the island's 9 m)", bool(heard["15 m"]), heard)
    s.expect("a person 25 m off does not (beyond 18 m)", not heard["25 m"], heard)
    # (its graph, a sleep then a wait, may lay it down again once woken: what shows the waking
    # is the line it is told, naming the howl)
    woke = [t for t in s.told(near, "You woke up: ", "body") if "a long howl" in t["text"]]
    s.expect("a sleeper 6 m off wakes, told of the howl", bool(woke), s.told(near, "You woke up", "body"))


def pack_reflex(s):
    """The wolves' spacing reflex, a world law (`pack_reflex`, docs/PACK_MIND.md): while it is
    on (the shipped value), every hunt in a wolf's starting graph (an attack on the nearest
    person or deer) sits beside the desire "keep apart from mates" (`keep_distance` 3-5 m from
    the prey with `apart` 4); with the law off, none does. Three install paths: a seed's pack
    (`packs[].instinct`, `wolf_bold`: the brain), a grown founding wolf's ways (`give_ways`,
    repertoire.json: its `hunt` routine), a young founding wolf's instinct (`wolf`: the brain).
    A newborn's `wolf_young` is never given it. Run it on `--seed pack-reflex-on` (expects the
    reflex) and `--seed pack-reflex-off` (expects none): it reads the law's value from the world."""
    on = law_value(s, "pack_reflex")
    bg = {r["id"]: r["text"] for r in s.rows("SELECT id, text FROM background")}
    wolves = s.rows("SELECT id, stage FROM character WHERE kind = 'wolf' AND alive = true")
    brains = {r["id"]: r for r in s.rows("SELECT id, graph, plan FROM brain")}
    hunts = {r["actor"]: r["graph"] for r in s.rows("SELECT actor, name, graph FROM routine") if r["name"] == "hunt"}
    seen = {"pack": [], "grown founders (hunt routine)": [], "young founders": [], "newborns": []}
    for w in wolves:
        b = brains.get(w["id"], {})
        if '"bold":true' in bg.get(w["id"], ""):
            key, g = "pack", b.get("graph", "")
        elif w["stage"] == 0:
            key, g = "newborns", b.get("graph", "")
        elif w["id"] in hunts:
            key, g = "grown founders (hunt routine)", hunts[w["id"]]
        else:
            key, g = "young founders", b.get("graph", "")
        seen[key].append({"id": w["id"], "stage": w["stage"], "reflexes": g.count("keep apart from mates"), "apart": '"apart"' in g, "plan": b.get("plan", "")[:40]})
    (s.out / f"{s.name}-wolves.json").write_text(json.dumps({"law": on, "wolves": seen}, indent=1) + "\n")
    s.expect("the world has a bold pack and grown founding wolves to check", bool(seen["pack"]) and bool(seen["grown founders (hunt routine)"]), {k: len(v) for k, v in seen.items()})
    checked = [x for k in ("pack", "grown founders (hunt routine)", "young founders") for x in seen[k]]
    if on:
        for k in ("pack", "grown founders (hunt routine)", "young founders"):
            s.expect(f"law on: {k}: the reflex beside both hunts (people and deer)", all(x["reflexes"] == 2 and x["apart"] for x in seen[k]), seen[k])
    else:
        s.expect("law off: no wolf's starting graph or hunt routine carries the reflex", all(x["reflexes"] == 0 for x in checked), seen)
    s.expect("a newborn's instinct (wolf_young) never carries it", all(x["reflexes"] == 0 for x in seen["newborns"]), seen["newborns"])

SCENES = {"say": say, "skirmish": skirmish, "infant": infant, "tick": tick, "needs": needs, "seize": seize, "lifecycle": lifecycle, "wildlife": wildlife, "grazing": grazing, "arrival": arrival, "sight": sight, "dealings": dealings, "answers": answers, "flee": flee, "flee_wall": flee_wall, "food": food, "refusal": refusal, "teach": teach, "senses": senses, "moves": moves, "remains": remains, "laws": laws, "doing": doing, "death-names": death_names, "drop": drop, "low": drop, "family_laws": family_laws, "fov": fov, "placement": placement, "alarms": alarms, "health_seen": health_seen, "audience": audience, "outcomes": outcomes, "crowd_sight": crowd_sight, "stranger_filter": stranger_filter, "cues": cues, "regard_check": regard_check, "pursue_last_seen": pursue_last_seen}


def goods(s):
    """Goods are script data matched by trait, and fires eat fuel (docs/WORLD_RULES.md, "Goods,
    recipes and fuel"), on the goods fixture: Cullet's goods (the goods section of
    living/seeds/worlds/cullet/laws.rhai) composed over the shipped rules; kelp, peat and sand gathered from nodes placed beside a
    person; kelp burnt to ash at a hearth fed with peat; ash and sand melted to glass at a
    furnace, drawing a unit of its fuel; the hearth going out on its own, refusing what needs it
    burning, and lit again only by someone who knows fire; warmth only while it burns; a seeded
    fishing ground whose three spots share one stock."""
    # The fixture names Cullet's laws (`laws_file`), its goods among them: composed over the
    # shipped script and installed when the world was created, with the seed's own hearth (12
    # units of peat, lit from creation) and a kelp bed among its resource nodes.
    src = s.rows("SELECT source FROM script")[0]["source"]
    s.expect("the world was made with Cullet's laws and goods", "fn goods_structures()" in src and "fn recipes()" in src.split("---- floor overlay ----")[-1])
    hour_ms = s.rows("SELECT day_ms FROM world")[0]["day_ms"] / 24
    seeded = [r for r in s.rows("SELECT * FROM structure", "seeded-structures") if r["kind"] == "hearth"]
    clock = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.expect("the seed's hearth with fuel is lit from creation, for its fuel's burn", len(seeded) == 1 and clock < seeded[0]["lit_until_ms"] <= clock + 12 * 2 * hour_ms + 1000, {"hearth": seeded, "now": clock})
    s.expect("the seed placed a node of a kind its laws add (a kelp bed)", any(r["kind"] == "kelp_bed" for r in s.rows("SELECT kind FROM resource_node")))

    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def structure(kind, owner):
        return max((r for r in s.rows(f"SELECT * FROM structure WHERE owner = {owner}") if r["kind"] == kind), key=lambda r: r["id"])

    def node(kind):
        return max((r for r in s.rows("SELECT * FROM resource_node") if r["kind"] == kind), key=lambda r: r["id"])

    def acts(actor, *nodes):
        s.call("mind_act", actor, [json.dumps(n) for n in nodes], "verify-core")

    def heard(actor, words, since):
        return [r["text"] for r in s.rows(f"SELECT text, at_ms FROM experience WHERE observer = {actor}") if r["at_ms"] >= since and words in r["text"]]

    def near_fire(actor):
        # The needs' state key keeps whether the body is warmed by a fire (brain.rs, bit 6).
        return bool(s.vitals(actor)["rate_key"] & (1 << 6))

    people = [c["id"] for c in s.rows("SELECT id, kind FROM character") if c["kind"] == "person"]
    s.expect("the fixture's three people", len(people) == 3, people)
    knows = {p: [k["technique"] for k in s.rows(f"SELECT technique FROM know_how WHERE actor = {p}")] for p in people}
    unlit = [p for p in people if "fire" not in knows[p]]
    s.expect("someone who does not know fire", unlit, knows)
    b = unlit[0]
    a, c = [p for p in people if p != b][:2]
    for p in people:
        s.graph(p, {"wait": 120})
    # A clear spot by the seeded fishing ground; the furnace stands 9 m off, in sight, beyond the
    # reach of its warmth (6 m) from the one warmed by the hearth.
    s.call("place_at", a, 42.5, 42.0)
    s.call("place_near", c, a)
    s.call("place_structure", a, "hearth")
    ax, ay = body_at(s, a)
    s.call("place_at", b, ax + 9.0, ay)
    s.call("place_structure", b, "furnace")
    s.call("place_near", b, a)
    hearth, furnace = structure("hearth", a), structure("furnace", b)
    s.expect("a placed fire that burns fuel starts out", hearth["lit_until_ms"] == 0 and furnace["lit_until_ms"] == 0, [hearth, furnace])
    for kind, dx, dy in (("kelp_bed", 0.0, 1.0), ("peat_bank", 1.0, 1.0), ("sand_bank", 0.0, 2.0)):
        s.call("place_resource", a, kind, dx, dy, 0.0, 0)
    s.call("grant_know_how", a, "fire")
    s.call("grant_know_how", a, "glassmaking")
    s.call("grant_know_how", a, "cooking")

    # Gather: each node gives what its kind yields.
    # At most four acts wait at a time (rules::acts::MAX_QUEUED).
    for kind, item, n in (("kelp_bed", "kelp", 4), ("peat_bank", "peat", 4), ("peat_bank", "peat", 8), ("sand_bank", "sand", 2)):
        have = s.inventory(a).get(item, 0)
        acts(a, *[{"do": "gather", "target": {"nearest": kind}}] * (n - have))
        s.wait(lambda: s.inventory(a).get(item, 0) >= n, seconds=60, every=1)
    inv = s.inventory(a, "gathered")
    s.expect("kelp, peat and sand are gathered from their nodes", inv.get("kelp") == 4 and inv.get("peat") == 8 and inv.get("sand") == 2, inv)
    kelp = node("kelp_bed")
    s.expect("the kelp bed holds what was taken less", kelp["amount"] <= kelp["max"] - 4 + 0.5, kelp)

    # The hearth is out: what needs it burning is refused, and nobody is warmed by it.
    t0 = now()
    acts(a, {"do": "make", "item": "ash", "target": {"nearest": "hearth"}})
    s.wait(lambda: heard(a, "did not work out", t0), seconds=20)
    s.expect("making ash at an out hearth is refused", heard(a, "is out: feed it first", t0), heard(a, "", t0))
    time.sleep(3)
    s.expect("an out hearth warms nobody", not near_fire(c), s.vitals(c, "cold-before"))

    # Fed one peat, it is lit for one unit at its rate (0.5 a game hour: two game hours).
    t0 = now()
    acts(a, {"do": "feed", "item": "peat", "qty": 1, "target": {"nearest": "hearth"}})
    s.wait(lambda: structure("hearth", a)["lit_until_ms"] > 0, seconds=20)
    lit = structure("hearth", a)
    expect_ms = 2 * hour_ms
    s.expect("feeding lights the hearth: lit_until_ms is one unit's burn ahead", abs(lit["lit_until_ms"] - t0 - expect_ms) < 6000, {"lit_until_ms": lit["lit_until_ms"], "fed_after": t0, "unit_ms": expect_ms})
    s.expect("the peat fed is gone from the pack", s.inventory(a, "after-feed").get("peat") == 7)
    s.expect("lighting it is seen", [r for r in s.rows(f"SELECT kind, text FROM experience WHERE observer = {c}", "lit-witness") if "lit the hearth" in r["text"]])
    s.expect("a lit hearth warms those beside it", s.wait(lambda: near_fire(c), seconds=20, every=1), s.vitals(c, "warm-lit"))
    s.rows(f"SELECT id, kind, lit_until_ms FROM structure WHERE id = {lit['id']}", "hearth-lit")

    # Kelp burnt to ash at the burning hearth.
    acts(a, {"do": "make", "item": "ash", "target": {"nearest": "hearth"}})
    s.wait(lambda: s.inventory(a).get("ash", 0) == 1, seconds=30)
    inv = s.inventory(a, "after-ash")
    s.expect("four kelp burnt to one ash at the hearth", inv.get("ash") == 1 and inv.get("kelp", 0) == 0, inv)

    # Ash and sand melted into glass at the furnace, with a unit of its fuel.
    acts(a, {"do": "feed", "item": "peat", "qty": 5, "target": {"nearest": "furnace"}})
    s.wait(lambda: structure("furnace", b)["lit_until_ms"] > 0, seconds=60)
    fed = structure("furnace", b)["lit_until_ms"]
    # Glass is melted in a crucible the glassmaker holds and keeps (goods-3, a recipe's
    # `tools`): refused without one, in the rules' words naming it, and no fuel drawn.
    t0 = now()
    acts(a, {"do": "make", "item": "glass", "target": {"nearest": "furnace"}})
    s.wait(lambda: heard(a, "did not work out", t0), seconds=20)
    s.expect("glass without a crucible is refused, naming the tool", heard(a, "glass is made with a crucible in your pack, not used up", t0), heard(a, "", t0))
    s.expect("the refusal drew no fuel", structure("furnace", b)["lit_until_ms"] == fed)
    s.call("grant_items", a, "crucible", 1)
    acts(a, {"do": "make", "item": "glass", "target": {"nearest": "furnace"}})
    # Others see the work while it lasts (`make_shows`, goods-2): a `doing` row at the furnace.
    card = {r["skill"]: r["code"] for r in s.rows("SELECT skill, code FROM act_card", "act-cards")}
    s.expect("making and feeding are shown skills (act_card)", "make" in card and "feed" in card, card)
    work = s.wait(lambda: [r for r in s.rows(f"SELECT * FROM doing WHERE id = {a}") if r["code"] == card["make"]], seconds=20)
    fx, fy = structure("furnace", b)["x"], structure("furnace", b)["y"]
    s.expect("making glass is seen at the furnace while it lasts (doing)", abs(work[0]["x"] - fx) < 0.01 and abs(work[0]["y"] - fy) < 0.01, {"doing": work, "furnace": [fx, fy]})
    s.wait(lambda: s.inventory(a).get("glass", 0) == 1, seconds=60)
    inv = s.inventory(a, "after-glass")
    after = structure("furnace", b)
    unit = hour_ms / 3
    s.expect("an alkali and two sand make glass at the burning furnace", inv.get("glass") == 1 and inv.get("ash", 0) == 0 and inv.get("sand", 0) == 0, inv)
    s.expect("the crucible is held, not used up", inv.get("crucible") == 1, inv)
    s.expect("the glass took one unit of the furnace's fuel", abs((fed - after["lit_until_ms"]) - unit) < 1500, {"fed_until": fed, "after_until": after["lit_until_ms"], "unit_ms": unit})

    # The hearth burns down on its own: nothing is written until someone feeds it again.
    until = structure("hearth", a)["lit_until_ms"]
    s.wait(lambda: now() > until + 1000, seconds=int(expect_ms / 1000) + 60, every=2)
    out = structure("hearth", a)
    s.expect("the hearth is out once its fuel is spent (its row unchanged)", out["lit_until_ms"] == until and now() > until, out)
    s.expect("an out hearth warms nobody again", s.wait(lambda: not near_fire(c), seconds=30, every=1), s.vitals(c, "cold-after"))
    t0 = now()
    acts(a, {"do": "give", "item": "peat", "qty": 1, "target": {"id": b}})
    s.wait(lambda: s.inventory(b).get("peat", 0) == 1, seconds=20)
    acts(b, {"do": "feed", "item": "peat", "qty": 1, "target": {"nearest": "hearth"}})
    s.wait(lambda: heard(b, "did not work out", t0), seconds=20)
    s.expect("someone who does not know fire cannot light it", heard(b, "you don't know how to light a fire", t0), heard(b, "", t0))
    s.expect("and the hearth stays out", structure("hearth", a)["lit_until_ms"] == until)
    acts(a, {"do": "feed", "item": "peat", "qty": 1, "target": {"nearest": "hearth"}})
    s.wait(lambda: structure("hearth", a)["lit_until_ms"] > until, seconds=20)
    s.expect("someone who knows fire lights it again", structure("hearth", a)["lit_until_ms"] > now())


def stock(s):
    """A seeded fishing ground (the goods fixture's `resource_nodes`): three spots share one
    stock of 3 fish, held by the first; fishing one spot empties the others."""
    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def heard(actor, words, since):
        return [r["text"] for r in s.rows(f"SELECT text, at_ms FROM experience WHERE observer = {actor}") if r["at_ms"] >= since and words in r["text"]]

    def acts(actor, *nodes):
        s.call("mind_act", actor, [json.dumps(n) for n in nodes], "verify-core")

    c, = s.people(1)
    # The valley grows wild fishing spots of its own (pool 0); the seeded ground's are pooled.
    spots = sorted((r for r in s.rows("SELECT * FROM resource_node", "fishing-ground") if r["kind"] == "fishing_spot" and r["pool"] != 0), key=lambda r: r["id"])
    head = spots[0]
    s.expect("the seed's pooled spots draw on the first one's stock", len(spots) == 3 and head["pool"] == head["id"] and all(r["pool"] == head["id"] for r in spots[1:]) and head["max"] == 3, spots)
    s.call("place_at", c, spots[1]["x"], spots[1]["y"] + 1.0)
    # Node ids and creature ids are separate sequences: aim at the nearest spot, not an id.
    acts(c, *[{"do": "gather", "target": {"nearest": "fishing_spot"}}] * 3)
    s.wait(lambda: s.inventory(c).get("fish", 0) >= 3, seconds=60)
    s.call("place_at", c, spots[2]["x"], spots[2]["y"] + 1.0)
    t0 = now()
    acts(c, {"do": "gather", "target": {"nearest": "fishing_spot"}})
    s.wait(lambda: heard(c, "did not work out", t0), seconds=30)
    stock = s.rows(f"SELECT * FROM resource_node WHERE id = {head['id']}", "stock-after")[0]
    s.expect("three fish from one spot empty the shared stock", s.inventory(c, "fisher").get("fish") == 3 and stock["amount"] < 1.0, stock)
    s.expect("another spot of the same ground is depleted too", heard(c, "depleted", t0), heard(c, "", t0))


# How long the decay scene watches, in game hours (`--game-hours`; a whole day by default).
DECAY_HOURS = 24.0


def decay(s):
    """Rates written in game time run in real time for the world's day (docs/CULLET_RULES.md,
    rates-2), on a world with its own day and laws (`cullet-laws`: a 48-minute day): raw fish in a
    pack and in a storage spoils at the laws' `spoil_per_h` turned into real minutes, once a real
    minute (a storage at its `kept_spoil` share), and an emptied greens bed regrows its kind's
    `regrow_per_h` a game hour, kept per real minute in the node's `regen`. Watches for
    `--game-hours` (default a whole game day, 48 real minutes on Cullet); no clock is changed."""
    w = s.rows("SELECT * FROM world", "world")[0]
    hour_ms = w["day_ms"] / 24
    seed = json.loads((ROOT / "living/seeds" / f"{json.loads((s.out / 'state.json').read_text())['seed']}.json").read_text())
    src = (ROOT / "living/seeds" / seed["laws_file"]).read_text()
    per_min = 60000 / hour_ms
    fish_min = law_number(src, "spoil_per_h", "fish") * per_min
    kept = 1.0 / 3.0  # the shipped `kept_spoil` (Cullet keeps it)

    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def heard(actor, words, since):
        return [r["text"] for r in s.rows(f"SELECT text, at_ms FROM experience WHERE observer = {actor}") if r["at_ms"] >= since and words in r["text"]]

    def acts(actor, *nodes):
        s.call("mind_act", actor, [json.dumps(n) for n in nodes], "verify-core")

    def empty(actor, kind):
        """Gather from the nearest node of a kind until it is depleted; how many were taken."""
        got = 0
        for _ in range(12):
            t0, before = now(), sum(s.inventory(actor).values())
            acts(actor, *[{"do": "gather", "target": {"nearest": kind}}] * 4)
            try:
                s.wait(lambda: heard(actor, "depleted", t0) or sum(s.inventory(actor).values()) >= before + 4, seconds=60, every=1)
            except TimeoutError:
                pass
            time.sleep(2)
            got += sum(s.inventory(actor).values()) - before
            # A spent node is not `nearest` any more: "no nearest ... in sight", not "depleted".
            if heard(actor, "depleted", t0) or heard(actor, f"no nearest {kind}", t0):
                return got
        return got

    a, b = s.people(2)
    for p in (a, b):
        s.graph(p, {"wait": 3600})
    s.call("place_near", b, a)
    # Raw fish: 1,000 in a pack, 100 put in a storage beside it (a storage holds its kind's `holds`, 120;
    # a `{"id": n}` target names a creature, so the storage is aimed at as the nearest).
    s.call("place_structure", b, "storage")
    store = max((r for r in s.rows(f"SELECT * FROM structure WHERE owner = {b}") if r["kind"] == "storage"), key=lambda r: r["id"])
    s.call("grant_items", b, "fish", 100)
    t0 = now()
    acts(b, {"do": "store", "item": "fish", "qty": 100, "target": {"nearest": "storage"}})
    owner = (1 << 40) | store["id"]
    held = lambda: {r["item"]: r["qty"] for r in s.rows(f"SELECT item, qty FROM inventory WHERE owner = {owner}")}
    try:
        s.wait(lambda: held().get("fish", 0) >= 90, seconds=60, every=1)
    except TimeoutError:
        s.expect("the fish are stored", False, heard(b, "", t0))
    s.call("grant_items", a, "fish", 1000)
    t_fish = now()
    stored0 = held().get("fish", 0)
    # A greens bed placed beside the pair, emptied, to regrow.
    s.call("place_resource", a, "greens_bed", 2.0, 0.0, 0.0, 0)
    bed = max((r for r in s.rows("SELECT * FROM resource_node") if r["kind"] == "greens_bed"), key=lambda r: r["id"])
    regrow_h = float(re.search(r'name:\s*"greens_bed"[^\n]*?regrow_per_h:\s*([\d.]+)', src).group(1))
    s.expect("a node's regen is its kind's regrow_per_h in real minutes for the day", abs(bed["regen"] - regrow_h * per_min) < 1e-6, {"regen": bed["regen"], "regrow_per_h": regrow_h, "per_real_minute": regrow_h * per_min})
    took = empty(b, "greens_bed")
    t_empty = now()
    left = s.rows(f"SELECT * FROM resource_node WHERE id = {bed['id']}", "bed-emptied")[0]
    # The bed's own row says it is spent; the pack is no count (spoiling and eating shrink it).
    s.expect("the bed is emptied by gathering", left["amount"] < 1.0 and left["at_ms"] > bed["at_ms"], {"took_into_pack": took, "row": left})

    # Watch, sampling the stacks every few real minutes.
    watch_ms = DECAY_HOURS * hour_ms
    samples = []
    while now() < t_fish + watch_ms:
        samples.append({"at_ms": now(), "carried": s.inventory(a).get("fish", 0), "stored": held().get("fish", 0)})
        time.sleep(min(180, max(5, (t_fish + watch_ms - now()) / 1000)))
    t1 = now()
    carried, stored = s.inventory(a, "fish-after").get("fish", 0), held().get("fish", 0)
    samples.append({"at_ms": t1, "carried": carried, "stored": stored})
    (s.out / "decay-samples.json").write_text(json.dumps(samples, indent=1) + "\n")
    # Once a real minute each stack loses its share in expectation (the fraction by chance):
    # after k sweeps a stack holds about q (1 - r)^k; k is the real minutes passed, give or take
    # one, and each sweep's chance adds at most one.
    mins = (t1 - t_fish) / 60000

    def band(q, r):
        ks = [max(0, int(mins) - 1), int(mins) + 1]
        return min(q * (1 - r) ** k for k in ks) - mins - 2, max(q * (1 - r) ** k for k in ks) + mins + 2

    lo, hi = band(1000, fish_min)
    s.expect(f"raw fish carried over {DECAY_HOURS:g} game hours spoils at spoil_per_h in real time ({fish_min:.4f} a real minute)", lo <= carried <= hi, {"carried": carried, "band": [round(lo, 1), round(hi, 1)], "real_minutes": round(mins, 2), "share_left": carried / 1000})
    lo, hi = band(stored0, fish_min * kept)
    s.expect("raw fish in a storage spoils at a third of that", lo <= stored <= hi, {"stored": stored, "from": stored0, "band": [round(lo, 1), round(hi, 1)], "share_left": stored / max(1, stored0)})

    # Regrowth, read from the bed's own row: one gathering beside it takes one unit and writes
    # what it held then less one (`Effect::Harvest`), so what it had regrown is the new amount
    # plus one, against its regen times the real minutes since it was emptied (growing time:
    # not winter). Gathering more would count other beds too (`nearest` walks on to the wild
    # ones once this one is spent).
    t0 = now()
    acts(b, {"do": "gather", "target": {"nearest": "greens_bed"}})
    s.wait(lambda: s.rows(f"SELECT at_ms FROM resource_node WHERE id = {bed['id']}")[0]["at_ms"] > left["at_ms"] or heard(b, "did not work out", t0), seconds=60, every=1)
    row = s.rows(f"SELECT * FROM resource_node WHERE id = {bed['id']}", "bed-regrown")[0]
    had = row["amount"] + 1.0
    grown = left["amount"] + left["regen"] * (row["at_ms"] - left["at_ms"]) / 60000
    s.expect(f"the emptied bed regrew regrow_per_h a game hour over {DECAY_HOURS:g} game hours (growing time)", row["at_ms"] > left["at_ms"] and abs(had - min(grown, left["max"])) < 0.01,
             {"had": round(had, 4), "expected": round(grown, 4), "game_hours": round((row["at_ms"] - left["at_ms"]) / hour_ms, 3), "row": row})


def winter(s):
    """Regrowth by season is a value on each resource kind (docs/CULLET_RULES.md, "Winter";
    rules-3), on the winter fixture (winter.json: Cullet's laws on a 4-minute day and a 4-day
    year, no wild nodes): in a Cullet winter a fishing spot keeps regrowing at its kind's winter
    share (0.75 of `regrow_per_h`), and a root plot, which rests, regrows nothing. Waits for the
    world's own winter (about 11 real minutes after creation); no clock is changed."""
    w = s.rows("SELECT * FROM world", "world")[0]
    day, epoch, year = w["day_ms"], w["epoch_ms"], max(4, w["year_days"])
    src = (ROOT / "living/seeds/worlds/cullet/laws.rhai").read_text()
    shares = {k: float(v) for k, v in re.findall(r"(\w+): ([\d.]+)", re.search(r"fn winter_regrowth\(\)\s*\{([^}]*)\}", src).group(1))}
    s.expect("the world has Cullet's laws on a short day and year", "fn winter_regrowth()" in s.rows("SELECT source FROM script")[0]["source"] and day == 4 * 60000 and year == 4, w)
    # The seasons are quarters of the year from day 1's midnight (the world starts at 07:00).
    origin = epoch - day * 7 // 24
    winter0, winter1 = origin + day * year * 3 // 4, origin + day * year

    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def heard(actor, words, since):
        return [r["text"] for r in s.rows(f"SELECT text, at_ms FROM experience WHERE observer = {actor}") if r["at_ms"] >= since and words in r["text"]]

    def acts(actor, *nodes):
        s.call("mind_act", actor, [json.dumps(n) for n in nodes], "verify-core")

    def node(kind):
        return max((r for r in s.rows("SELECT * FROM resource_node") if r["kind"] == kind), key=lambda r: r["id"])

    def empty(actor, n):
        """Gather at node `n` one at a time until its own row holds less than one. Read the row:
        a node under one unit is not `nearest` any more ("no nearest ... in sight", not
        "depleted"), and spoiling shrinks the pack, so neither words nor the pack can tell."""
        row = lambda: s.rows(f"SELECT * FROM resource_node WHERE id = {n['id']}")[0]
        for _ in range(20):
            before, t0 = row(), now()
            if before["amount"] < 1.0 and before["at_ms"] >= winter0:
                return
            acts(actor, {"do": "gather", "target": {"nearest": n["kind"]}})
            try:
                s.wait(lambda: row()["at_ms"] > before["at_ms"] or heard(actor, "did not work out", t0), seconds=30, every=0.5)
            except TimeoutError:
                pass
        raise AssertionError(f"the {n['kind']} was not emptied")

    a, = s.people(1)
    # Everyone waits: the fixture's band would forage from the placed nodes, hungry on a 4-minute day.
    for p in [c["id"] for c in s.rows("SELECT id, kind FROM character") if c["kind"] == "person"]:
        s.graph(p, {"wait": 3600})
    s.call("place_resource", a, "fishing_spot", 1.0, 0.0, 0.0, 0)
    s.call("place_resource", a, "root_plot", 0.0, 1.5, 0.0, 0)
    fish, roots = node("fishing_spot"), node("root_plot")
    s.expect("a placed fishing spot and root plot, with their kinds' regen", fish["regen"] > 0 and roots["regen"] > 0, [fish, roots])
    print(f"waiting {max(0, winter0 - now()) / 1000:.0f} s for winter", flush=True)
    s.wait(lambda: now() >= winter0 + 2000, seconds=max(60, (winter0 - now()) / 1000 + 120), every=5)
    s.expect("it is winter in the world (the calendar's last quarter)", winter0 <= now() < winter1, {"now": now(), "winter": [winter0, winter1]})
    # Empty both in winter, the root plot first: it is checked last, once its full rate would
    # have grown more than a unit (so a refusal means it rested), the fishing spot 45 s after it.
    empty(a, roots)
    empty(a, fish)
    left = {k: s.rows(f"SELECT * FROM resource_node WHERE id = {n['id']}", f"{k}-emptied")[0] for k, n in (("fishing_spot", fish), ("root_plot", roots))}
    s.expect("both nodes are emptied in winter", all(r["amount"] < 1.0 for r in left.values()) and all(r["at_ms"] >= winter0 for r in left.values()), left)
    s.wait(lambda: now() >= left["fishing_spot"]["at_ms"] + 45_000, seconds=90, every=2)
    s.expect("still winter", now() < winter1 - 15_000, {"now": now(), "winter_ends": winter1})
    # One gathering at each: the fishing spot gives what it regrew at its winter share (the row
    # holds what it had less one), the root plot refuses, depleted, its row unchanged.
    t0 = now()
    acts(a, {"do": "gather", "target": {"nearest": "fishing_spot"}})
    s.wait(lambda: s.rows(f"SELECT at_ms FROM resource_node WHERE id = {fish['id']}")[0]["at_ms"] > left["fishing_spot"]["at_ms"] or heard(a, "did not work out", t0), seconds=60, every=1)
    row = s.rows(f"SELECT * FROM resource_node WHERE id = {fish['id']}", "fishing_spot-regrown")[0]
    lf = left["fishing_spot"]
    had = row["amount"] + 1.0
    share = shares["fishing_spot"]
    grown = lf["amount"] + lf["regen"] * share * (row["at_ms"] - lf["at_ms"]) / 60000
    s.expect(f"a fishing spot regrows in a Cullet winter, at {share:g} of its rate", row["at_ms"] > lf["at_ms"] and abs(had - min(grown, lf["max"])) < 0.01,
             {"had": round(had, 4), "expected": round(grown, 4), "at_full_rate": round(lf["amount"] + lf["regen"] * (row["at_ms"] - lf["at_ms"]) / 60000, 4), "game_hours": round((row["at_ms"] - lf["at_ms"]) / (day / 24), 3), "row": row})
    lr = left["root_plot"]
    full = lambda: lr["regen"] * (now() - lr["at_ms"]) / 60000
    s.wait(lambda: full() >= 1.5 or now() >= winter1 - 12_000, seconds=240, every=1)
    t0 = now()
    acts(a, {"do": "gather", "target": {"nearest": "root_plot"}})
    # A node under one unit is not `nearest`: the gathering is refused ("no nearest root_plot").
    s.wait(lambda: heard(a, "did not work out", t0) or s.rows(f"SELECT at_ms FROM resource_node WHERE id = {roots['id']}")[0]["at_ms"] > lr["at_ms"], seconds=60, every=1)
    rrow = s.rows(f"SELECT * FROM resource_node WHERE id = {roots['id']}", "root_plot-after")[0]
    grown_full = round(full(), 3)
    s.expect(f"a root plot regrows nothing in a Cullet winter (share {shares['root_plot']:g}), where its full rate would have grown a unit", now() < winter1 and grown_full >= 1.0 and heard(a, "did not work out", t0) and rrow["at_ms"] == lr["at_ms"] and rrow["amount"] < 1.0,
             {"heard": heard(a, "", t0), "row": rrow, "would_have_grown_at_full_rate": grown_full, "winter_left_ms": winter1 - now()})


def making(s):
    """Crafting, cooking and smoking are recipes of one table made by one mechanism (recipes-1,
    docs/WORLD_RULES.md "One table of what is made"), on the goods fixture (Cullet's laws, whose
    recipes() is base_recipes() + its own): a person cooks fish at the seeded hearth that burns
    peat, by an act and by an old behaviour graph naming `cook`; is refused smoking and crafting
    a spear in the old words until they know how; then smokes meat and crafts a spear. Cooking at
    a fire that eats fuel draws none of it."""
    src = s.rows("SELECT source FROM script")[0]["source"]
    overlay = src.split("---- floor overlay ----")[-1]
    s.expect("the world was made with Cullet's laws over the shipped recipes", "for r in base_recipes()" in overlay and "fn craft_making()" in src)
    hearth = next(r for r in s.rows("SELECT * FROM structure", "seeded-structures") if r["kind"] == "hearth")

    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def heard(actor, words, since):
        return [r["text"] for r in s.rows(f"SELECT text, at_ms FROM experience WHERE observer = {actor}") if r["at_ms"] >= since and words in r["text"]]

    people = [c["id"] for c in s.rows("SELECT id, kind FROM character") if c["kind"] == "person"]
    a = people[0]
    for p in people:
        s.graph(p, {"wait": 120})
    s.call("place_at", a, hearth["x"] - 1.0, hearth["y"])
    s.call("grant_know_how", a, "cooking")
    for item, n in (("fish", 2), ("meat", 1), ("wood", 2), ("stone", 1)):
        s.call("grant_items", a, item, n)
    before = s.inventory(a, "before")
    lit_before = s.rows(f"SELECT lit_until_ms FROM structure WHERE id = {hearth['id']}")[0]["lit_until_ms"]
    s.expect("the seeded hearth burns", lit_before > now(), {"lit_until_ms": lit_before, "now": now()})

    # Cooking by an act, then by an old graph naming the skill as before.
    s.act(a, {"do": "cook", "item": "fish", "target": {"nearest": "hearth"}})
    s.wait(lambda: s.inventory(a).get("cooked_fish", 0) >= 1, seconds=30)
    inv = s.inventory(a, "cooked-by-act")
    s.expect("cook fish at a burning hearth makes cooked fish from one fish", inv.get("cooked_fish") == 1 and inv.get("fish") == before["fish"] - 1, inv)
    s.graph(a, {"seq": [{"do": "cook", "item": "fish", "target": {"nearest": "hearth"}}, {"wait": 120}]})
    s.wait(lambda: s.inventory(a).get("cooked_fish", 0) >= 2, seconds=30)
    inv = s.inventory(a, "cooked-by-graph")
    s.expect("an old graph naming cook still cooks", inv.get("cooked_fish") == 2 and inv.get("fish", 0) == 0, inv)
    lit_after = s.rows(f"SELECT lit_until_ms FROM structure WHERE id = {hearth['id']}", "hearth-after-cooking")[0]["lit_until_ms"]
    s.expect("cooking draws no fuel from the hearth", lit_after == lit_before, {"before": lit_before, "after": lit_after})

    # Refused in the old words until known (one act at a time: a second `mind_act` replaces an
    # active act under `act_replace_on`).
    t0 = now()
    s.graph(a, {"wait": 120})
    s.act(a, {"do": "smoke", "item": "meat", "target": {"nearest": "hearth"}})
    s.wait(lambda: len(heard(a, "did not work out", t0)) >= 1, seconds=30)
    s.act(a, {"do": "craft", "item": "spear"})
    s.wait(lambda: len(heard(a, "did not work out", t0)) >= 2, seconds=30)
    s.expect("smoking unknown is refused as before", heard(a, "you don't know how to smoke food", t0), heard(a, "", t0))
    s.expect("crafting a spear unknown is refused as before", heard(a, "you don't know how to make a spear", t0), heard(a, "", t0))

    s.call("grant_know_how", a, "smoking")
    s.call("grant_know_how", a, "spear")
    s.act(a, {"do": "smoke", "item": "meat", "target": {"nearest": "hearth"}})
    s.wait(lambda: s.inventory(a).get("smoked_meat", 0) >= 1, seconds=60)
    s.act(a, {"do": "craft", "item": "spear"})
    s.wait(lambda: s.inventory(a).get("spear", 0) >= 1, seconds=60)
    inv = s.inventory(a, "after")
    s.expect("smoke meat makes smoked meat; craft spear uses 2 wood and 1 stone", inv.get("smoked_meat") == 1 and inv.get("meat", 0) == 0 and inv.get("spear") == 1 and inv.get("wood", 0) == before.get("wood", 0) - 2 and inv.get("stone", 0) == before.get("stone", 0) - 1, {"before": before, "after": inv})


def workplace(s):
    """A workplace built from materials and a recipe that needs a tool held (goods-3,
    docs/GOODS.md), on the goods fixture (Cullet's laws): someone who does not know masonry is
    refused building a hearth; knowing it, they build one from 4 stone and 2 clay (used up)
    where they stand, out until fed; they light it; rendering lamp oil there is refused without
    a vessel, in the rules' words naming it; with a pot (a vessel by its trait, not by name) the
    oil is rendered from two fish and the pot is kept."""
    src = s.rows("SELECT source FROM script")[0]["source"]
    s.expect("the world was made with Cullet's built kinds and tools", "fn built_here()" in src and "tools: #{ vessel: 1 }" in src)

    def now():
        return s.rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def heard(actor, words, since):
        return [r["text"] for r in s.rows(f"SELECT text, at_ms FROM experience WHERE observer = {actor}") if r["at_ms"] >= since and words in r["text"]]

    people = [c["id"] for c in s.rows("SELECT id, kind FROM character") if c["kind"] == "person"]
    a = people[-1]
    for p in people:
        s.graph(p, {"wait": 120})
    s.call("place_at", a, 36.5, 46.0)
    for item, n in (("stone", 4), ("clay", 2), ("peat", 2), ("fish", 4)):
        s.call("grant_items", a, item, n)
    s.call("grant_know_how", a, "fire")
    hearths = lambda: [r for r in s.rows(f"SELECT * FROM structure WHERE owner = {a}") if r["kind"] == "hearth"]
    before = len(hearths())

    # Building a hearth takes masonry: refused, in the build rule's words.
    t0 = now()
    s.act(a, {"do": "build", "item": "hearth"})
    s.wait(lambda: heard(a, "did not work out", t0), seconds=30)
    s.expect("building a hearth without masonry is refused", heard(a, "you don't know how to build a hearth", t0), heard(a, "", t0))
    s.call("grant_know_how", a, "masonry")
    s.act(a, {"do": "build", "item": "hearth"})
    s.wait(lambda: len(hearths()) > before, seconds=60)
    built = max(hearths(), key=lambda r: r["id"])
    inv = s.inventory(a, "after-build")
    x, y = body_at(s, a)
    s.expect("the hearth is built from 4 stone and 2 clay where they stand", inv.get("stone", 0) == 0 and inv.get("clay", 0) == 0 and abs(built["x"] - x) < 1.5 and abs(built["y"] - y) < 1.5, {"inv": inv, "hearth": built, "at": [x, y]})
    s.expect("a built hearth starts out", built["lit_until_ms"] == 0, built)
    s.expect("its building is in the chronicle", [r for r in s.story("build", a, "build-story") if "hearth" in r.get("text", "")])
    s.act(a, {"do": "feed", "item": "peat", "qty": 2, "target": {"nearest": "hearth"}})
    s.wait(lambda: any(r["lit_until_ms"] > now() for r in hearths()), seconds=30)

    # Lamp oil is rendered in a vessel the renderer keeps: refused without one.
    t0 = now()
    s.act(a, {"do": "make", "item": "lamp_oil", "target": {"nearest": "hearth"}})
    s.wait(lambda: heard(a, "did not work out", t0), seconds=30)
    s.expect("rendering oil without a vessel is refused, naming it", heard(a, "lamp_oil is made with a vessel in your pack, not used up", t0), heard(a, "", t0))
    s.call("grant_items", a, "pot", 1)
    before = s.inventory(a, "before-oil")
    s.act(a, {"do": "make", "item": "lamp_oil", "target": {"nearest": "hearth"}})
    s.wait(lambda: s.inventory(a).get("lamp_oil", 0) > before.get("lamp_oil", 0), seconds=60)
    inv = s.inventory(a, "after-oil")
    s.expect("two fish rendered to lamp oil with a pot, the pot kept", inv.get("lamp_oil", 0) == before.get("lamp_oil", 0) + 1 and inv.get("fish", 0) == before.get("fish", 0) - 2 and inv.get("pot") == 1, {"before": before, "after": inv})


SCENES["sex_seen_bound"] = sex_seen_bound
SCENES["familiar_regard"] = familiar_regard
SCENES["goods"] = goods
SCENES["perceived_holds"] = perceived_holds
SCENES["perceived_sound"] = perceived_sound
SCENES["perceived_private"] = perceived_private
SCENES["perceived_commotion"] = perceived_commotion
SCENES["workplace"] = workplace
SCENES["making"] = making
SCENES["stock"] = stock
SCENES["decay"] = decay
SCENES["winter"] = winter
SCENES["stamina"] = stamina
SCENES["fights"] = fights
SCENES["chase"] = chase
SCENES["doing_seen"] = doing_seen
SCENES["perceived_threat"] = perceived_threat
SCENES["perceived_can"] = perceived_can
SCENES["committed"] = committed
SCENES["doing_cost"] = doing_cost
SCENES["owners"] = owners
SCENES["intents"] = intents
SCENES["apart"] = apart_intent
SCENES["howl_reach"] = howl_reach
SCENES["pack_reflex"] = pack_reflex
SCENES["known_ground"] = known_ground
SCENES["nav_belief"] = nav_belief
SCENES["intents_cost"] = intents_cost
SCENES["sleeper"] = sleeper



def alert_after_hit(s):
    """A body does not fall asleep in a fight (the script's `sleep_check`, the same for every
    controller): struck within the `alert_after_hit_s` law (15 s) it is refused, "you cannot sleep:
    you were struck moments ago", and sleeps once that has passed; with the one who struck it within
    `wake_reach` and the fight on (struck within 30 s, the fact `hurt_by_near`, law
    `alert_while_attacker_near`) it is refused, "you cannot sleep: someone who struck you is close",
    until they go. A refused sleep fails its routine. And every blow wakes a sleeping victim, not only
    a fight's first (`perceive::wake_struck`): with both laws off a struck body sleeps again at once,
    and the fight's second blow wakes it. The laws are restored at the end."""
    line = clear_line(s)
    a, b = s.people(2)
    struck = lambda: s.rows(f"SELECT hurt_ms, hurt_by FROM vitals WHERE id = {a}")[0]
    sleeping = lambda: [x for x in s.rows(f"SELECT skill, phase FROM activity WHERE id = {a}") if x["skill"] == "sleep"]
    told = lambda words, since=0: [e for e in s.rows(f"SELECT text, at_ms, kind FROM experience WHERE observer = {a}") if words in e["text"] and e["at_ms"] >= since]
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    def blow(seconds=20):
        """b, beside a, strikes it once; returns the blow's time."""
        before = struck()["hurt_ms"]
        s.call("place_at", b, line[1][0], line[1][1])
        s.graph(b, {"seq": [{"do": "attack", "target": {"nearest": "person"}}, {"wait": 300}]})
        s.wait(lambda: struck()["hurt_ms"] > before, seconds=seconds, every=0.3)
        s.graph(b, {"wait": 300})
        return struck()["hurt_ms"]
    try:
        s.call("place_at", a, *line[0])
        s.graph(a, {"wait": 300})
        # 1. Struck: sleep refused for 15 s, then allowed (b walks off at once).
        t = blow()
        s.call("place_at", b, line[0][0] + 30, line[0][1])
        s.graph(a, {"seq": [{"do": "sleep"}]})
        refused = s.wait(lambda: told("you cannot sleep: you were struck moments ago", t), seconds=10)
        time.sleep(max(0.0, (t + 12_000 - now()) / 1000))
        s.expect("struck: a sleep is refused, in the body fact's words", bool(refused) and not sleeping(), refused)
        s.expect("and not slept for the law's 15 s", not sleeping() and not s.rows(f"SELECT * FROM slumber WHERE actor = {a}"), now() - t)
        s.wait(lambda: sleeping(), seconds=15, every=0.5)
        began = now()
        s.expect("once 15 s have passed it sleeps", 15_000 <= began - t < 25_000, began - t)
        s.graph(a, {"wait": 300})
        s.wait(lambda: not sleeping(), seconds=10)
        # 2. The one who struck stays close: refused past 15 s, while the fight is on; allowed once they go.
        t = blow()
        s.call("place_at", b, line[2][0], line[2][1])
        s.graph(a, {"seq": [{"do": "sleep"}]})
        time.sleep(max(0.0, (t + 18_000 - now()) / 1000))
        near = told("you cannot sleep: someone who struck you is close", t)
        s.expect("past 15 s, with the one who struck within reach: refused, in the body fact's words", bool(near) and not sleeping(), near)
        s.call("place_at", b, line[0][0] + 30, line[0][1])
        s.wait(lambda: sleeping(), seconds=12, every=0.5)
        s.expect("they go beyond reach: it sleeps, the fight still within 30 s", now() - t < 30_000, now() - t)
        s.graph(a, {"wait": 300})
        s.wait(lambda: not sleeping(), seconds=10)
        # 3. Every blow wakes a sleeper: both laws off, so a struck body sleeps again at once.
        set_law(s, "alert_after_hit_s", 0)
        set_law(s, "alert_while_attacker_near", False)
        time.sleep(31)  # the last fight is over: the next blow is a new fight's first
        s.graph(a, {"seq": [{"do": "sleep"}]})
        s.wait(lambda: sleeping(), seconds=15)
        t1 = blow()
        s.wait(lambda: told("You woke up: ", t1), seconds=10)
        s.call("place_at", b, line[0][0] + 30, line[0][1])
        s.wait(lambda: sleeping(), seconds=15)
        t2 = blow()
        s.expect("the fight's second blow is not its first (within 30 s)", t2 - t1 < 30_000, t2 - t1)
        woke = s.wait(lambda: told("You woke up: ", t2), seconds=10)
        s.expect("and wakes the sleeper, told why", bool(woke) and woke[0]["kind"] == "body" and "attacking you" in woke[0]["text"], woke)
    finally:
        set_law(s, "alert_after_hit_s", 15, check=False)
        set_law(s, "alert_while_attacker_near", True, check=False)
        for who in (a, b):
            s.graph(who, {"wait": 300})
        off_the_line(s, line, [a, b], dy=56)


SCENES["alert_after_hit"] = alert_after_hit
SCENES["sides_battle"] = sides_battle
SCENES["relation_fight"] = relation_fight
SCENES["sides_layout"] = sides_layout



# ---- body sex (sex-1, docs/LIVING_CORE.md "Body sex") ------------------------------------------
SEX_SALT = 0x5E70F00D0B0D1E55
SEX_SEED = ROOT / ".local/living/verify/sex-family.json"


def sex_pick(seed, i, share=0.5):
    """`living_rules::sex::pick`, recomputed: female when splitmix64((seed ^ SALT) ^ id * 0x9E37…)
    >> 11, over 2^53, is below the share."""
    M = (1 << 64) - 1
    z = (((int(seed) ^ SEX_SALT) ^ ((i * 0x9E3779B97F4A7C15) & M)) + 0x9E3779B97F4A7C15) & M
    z = ((z ^ (z >> 30)) * 0xBF58476D1CE4E5B9) & M
    z = ((z ^ (z >> 27)) * 0x94D049BB133111EB) & M
    z ^= z >> 31
    return 1 if (z >> 11) / float(1 << 53) < share else 2


def sex_family_seed():
    """stage1-acts (one family at a compressed pace: a child is carried about 2.6 real minutes)
    with the band members' sexes given for the grown and left to the world for the young
    (`SeedMember.sex`). Launch the scene's run with `--seed <this path without .json>`."""
    seed = json.loads((ROOT / "living/seeds/stage1-acts.json").read_text())
    seed["run"] = "sex-family"
    for m, x in zip(seed["bands"][0]["family"], ["f", "m", "f", "f", "m"]):
        m["sex"] = x
    SEX_SEED.parent.mkdir(parents=True, exist_ok=True)
    SEX_SEED.write_text(json.dumps(seed, indent=1) + "\n")
    return seed


def body_sex(s):
    """Body sex as a world fact (sex-1). On the family seed (`sex_family_seed`; `scenes.py
    sex-seed` writes it): every person has one `sex` row and no animal has one; the grown band
    members have the seed's sexes and the young the world's pick (recomputed here); newcomers
    (`spawn_crowd`) take the pick under `female_share()` 1.0, 0.0 and the shipped 0.5. Kin words
    by sex: a child's "Mother" names its female parent and not its male one, "Father" the other way,
    "parent" both. `conceive_needs_pair()`: on, two women are refused ("a family is started by a
    woman and a man") and a woman and a man start one; off (shipped), two women start one. Each
    child born has the world's pick for its id. The shipped script is installed again at the end."""
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    w = s.rows("SELECT seed, run FROM world", "world")[0]
    s.expect("the family seed is in force", w["run"] == "sex-family", w)
    seed = int(w["seed"])
    sex_of = lambda: {r["id"]: r["sex"] for r in s.rows("SELECT * FROM sex", "sex-rows")}
    people = s.rows("SELECT id, name, kind, stage, parent_a, parent_b, alive, born_ms FROM character", "characters")
    persons = [c for c in people if c["kind"] == "person"]
    sexes = sex_of()
    s.expect("every person has a sex row (1 or 2) and no animal has one", all(sexes.get(c["id"]) in (1, 2) for c in persons) and set(sexes) <= {c["id"] for c in persons},
             {"people": len(persons), "rows": len(sexes)})
    family = sorted(persons, key=lambda c: c["id"])
    grown = [c for c in family if c["stage"] >= 2][:5]
    young = [c for c in family if c["stage"] < 2]
    s.expect("the grown band members have the seed's sexes (f, m, f, f, m)", [sexes[c["id"]] for c in grown] == [1, 2, 1, 1, 2], [(c["id"], sexes[c["id"]]) for c in grown])
    s.expect("the young (no sex in the seed) have the world's pick", all(sexes[c["id"]] == sex_pick(seed, c["id"]) for c in young), [(c["id"], sexes[c["id"]], sex_pick(seed, c["id"])) for c in young])
    try:
        # female_share: newcomers by the law in force.
        made = {}
        for share in (1.0, 0.0):
            s.call("install_script", compose(shipped, {"female_share": f"fn female_share() {{ {share} }}"}))
            made[share] = s.people(4)
        s.call("install_script", shipped)
        made[0.5] = s.people(6)
        sexes = sex_of()
        for share, ids in made.items():
            want = [sex_pick(seed, i, share) for i in ids]
            s.expect(f"female_share {share}: each newcomer has the world's pick for its id", [sexes.get(i) for i in ids] == want, {"ids": ids, "got": [sexes.get(i) for i in ids], "want": want})
        s.expect("female_share 1.0 makes women and 0.0 men", all(sexes[i] == 1 for i in made[1.0]) and all(sexes[i] == 2 for i in made[0.0]))

        # Kin words by sex: the band's children are the first two non-elder adults' (a man and a woman).
        child = next((c for c in young if c["stage"] == 1 and c["parent_a"] and c["parent_b"]), None)
        s.expect("the family has a child with both parents", child is not None, young)
        mother, father = sorted((child["parent_a"], child["parent_b"]), key=lambda i: sexes[i])
        s.expect("its parents are a woman and a man", (sexes[mother], sexes[father]) == (1, 2))
        line = open_line(s)
        for who, at in ((child["id"], 4), (mother, 5), (father, 6)):
            s.call("place_at", who, *line[at])
            s.graph(who, {"wait": 120})
        def named(who, marker):
            # "naming you", or "naming Edda and you" when two are named.
            return [e for e in s.rows(f"SELECT kind, text FROM experience WHERE observer = {who}") if marker in e["text"] and re.search(r"naming [^:“]*\byou\b", e["text"])]
        for words, marker, yes, no in (("Mother, come and see.", "verify kin mother", [mother], [father]), ("Father, come and see.", "verify kin father", [father], [mother]), ("Ask a parent.", "verify kin parent", [mother, father], [])):
            s.call("mind_say", child["id"], f"{words} {marker}", 0, "", 0, THOUGHT)
            time.sleep(2.5)
            got = {i: bool(named(i, marker)) for i in yes + no}
            s.expect(f"kin words by sex: {words!r} names {['the mother' if i == mother else 'the father' for i in yes]} and not {['the mother' if i == mother else 'the father' for i in no]}",
                     all(got[i] for i in yes) and not any(got[i] for i in no), got)

        # conceive_needs_pair: two women from the share-1.0 newcomers, the family's mother and father.
        w1, w2 = made[1.0][:2]
        for who, at in ((w1, 9), (w2, 10)):
            s.call("place_at", who, *line[at])
        for who in (w1, w2, mother, father):
            s.call("grant_items", who, "cooked_meat", 2)
            s.graph(who, {"seq": [{"do": "eat", "item": "cooked_meat"}, {"wait": 120}]})
        for who in (w1, w2, mother, father):
            s.wait(lambda who=who: s.needs(who, f"fed-{who}")["hunger"] < 60, seconds=60)
        s.call("install_script", compose(shipped, {"conceive_needs_pair": "fn conceive_needs_pair() { true }"}))
        s.act(w1, {"do": "conceive", "target": {"id": w2}})
        refused = s.wait(lambda: s.told(w1, "a family is started by a woman and a man"), seconds=20)
        s.expect("conceive_needs_pair on: two women are refused, told why", bool(refused), refused)
        s.act(mother, {"do": "conceive", "target": {"id": father}})
        time.sleep(3)
        s.act(father, {"do": "conceive", "target": {"id": mother}})
        pair = s.wait(lambda: s.rows(f"SELECT * FROM expecting WHERE a = {mother} OR b = {mother}", "expecting-pair"), seconds=30)
        s.expect("conceive_needs_pair on: a woman and a man start a family", bool(pair), pair)
        s.call("install_script", shipped)
        s.act(w1, {"do": "conceive", "target": {"id": w2}})
        time.sleep(3)
        s.act(w2, {"do": "conceive", "target": {"id": w1}})
        same = s.wait(lambda: s.rows(f"SELECT * FROM expecting WHERE a = {w1} OR b = {w1}", "expecting-same"), seconds=30)
        s.expect("conceive_needs_pair off (shipped): two women start a family", bool(same), same)
        before = {c["id"] for c in s.rows("SELECT id FROM character")}
        due = max(r["due_ms"] for r in pair + same)
        wait_s = max(10, (due - time.time_ns() // 1_000_000) / 1000 + 20)
        born = s.wait(lambda: [c for c in s.rows("SELECT id, parent_a, parent_b FROM character") if c["id"] not in before and {c["parent_a"], c["parent_b"]} & {mother, w1}] if len([c for c in s.rows("SELECT id, parent_a, parent_b FROM character") if c["id"] not in before and {c["parent_a"], c["parent_b"]} & {mother, w1}]) >= 2 else None, seconds=wait_s, every=3)
        sexes = sex_of()
        s.expect("each child born has a sex row, the world's pick for its id", all(sexes.get(c["id"]) == sex_pick(seed, c["id"]) for c in born), [(c["id"], sexes.get(c["id"]), sex_pick(seed, c["id"])) for c in born])
        s.rows("SELECT * FROM sex", "sex-after")
    finally:
        s.call("install_script", shipped)

REST_MS = 8000  # rest_duration in living/scripts/skills.rhai


def doing_watch(s, who, seconds, every=0.02):
    """Samples of `who`'s `doing` row over HTTP for `seconds` (about every 20 ms): (local ms, row
    or None, the authority's clock when sampled)."""
    out = []
    end = time.monotonic() + seconds
    while time.monotonic() < end:
        rows = s.http_rows(f"SELECT * FROM doing WHERE id = {who}")
        out.append((time.time_ns() // 1_000_000, rows[0] if rows else None))
        time.sleep(every)
    return out


def doing_renewals(samples):
    """What a run of samples shows: each renewal (the row's end moved on to a new rest's, the row
    held, past its end, between them), with the authority's gap between the old
    rest's end and the next one's start (its end less the rest's 8 s): the pacing, which the
    hold must leave as it was; whether the start (`since_ms`) was kept; how many samples saw the
    row held; and the longest stretch the row was absent (local ms, from the last sample with a
    row to the next)."""
    renewals, last, held = [], None, 0
    for at, row in samples:
        if row is None:
            continue
        if row["until_ms"] < at:
            # Past its end and still there: held until the next evaluation (local and authority
            # clocks are the host's).
            held += 1
        if last is not None and row["until_ms"] != last["until_ms"]:
            renewals.append({"old_until": last["until_ms"], "new_since": row["since_ms"], "new_until": row["until_ms"],
                             "gap_ms": (row["until_ms"] - REST_MS) - last["until_ms"], "since_kept": row["since_ms"] == last["since_ms"]})
        last = row
    misses = [i for i, (_, r) in enumerate(samples) if r is None]
    longest, i = 0, 0
    while i < len(samples):
        if samples[i][1] is None:
            j = i
            while j < len(samples) and samples[j][1] is None:
                j += 1
            if i > 0 and j < len(samples):
                longest = max(longest, samples[j][0] - samples[i - 1][0])
            i = j
        else:
            i += 1
    steps = [samples[k + 1][0] - samples[k][0] for k in range(len(samples) - 1)]
    step = sorted(steps)[len(steps) // 2] if steps else None
    return {"renewals": renewals, "samples": len(samples), "missing_samples": len(misses), "held_samples": held, "longest_absent_ms": longest, "median_sample_ms": step}


def doing_renew(s):
    """A rest renewed in place (doing-renew): a resident whose only desire is to rest rests 8 s at a
    time, and each rest that finishes is followed by the next at the body's next evaluation, as
    before (about a second later here: the pacing is unchanged). Its `doing` row stays: held as it
    was (past its end) between two rests, then renewed in place. Polled about every 20 ms
    for 34 s (three renewals or more): no sample lacks it, the gap between a rest's end and the
    next one's start is the old one (median 500 ms or more, none past 1.1 s), and the row keeps
    its `since_ms` (one rest going on). A rest under a `first` root renews the same way.
    A real change still shows at once: a graph that walks the resident off ends the rest, and the
    row is gone while it walks (walking is not shown), within a second of the install. With the
    `renew_in_place` law off the old way comes back: the row is absent after each rest.
    `--baseline` (a build before doing-renew) records the same without asserting the renewal:
    there the row is absent for a while after each rest (about 1 s) and a new rest starts anew."""
    line = open_line(s, avoid=[(b["x"], b["y"]) for b in s.rows("SELECT x, y FROM body")])
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    rester, other = s.people(2)
    s.call("place_at", rester, *line[2])
    s.call("place_at", other, *line[12])
    results = {}
    for root, graph in (("desires", {"desires": [{"want": "rest", "weight": {"base": 1.0}, "do": {"do": "rest"}}]}),
                        ("first", {"first": [{"do": "rest"}]})):
        s.graph(rester, graph)
        s.wait(lambda: s.http_rows(f"SELECT * FROM doing WHERE id = {rester}"), 10, 0.1)
        samples = doing_watch(s, rester, 34 if root == "desires" else 18)
        (s.out / f"{s.name}-samples-{root}.json").write_text(json.dumps(samples) + "\n")
        got = doing_renewals(samples)
        results[root] = got
        (s.out / f"{s.name}-renewals-{root}.json").write_text(json.dumps(got, indent=1) + "\n")
        print(json.dumps({root: {k: v for k, v in got.items() if k != "renewals"}, "gaps_ms": [r["gap_ms"] for r in got["renewals"]], "since_kept": [r["since_kept"] for r in got["renewals"]]}), flush=True)
        want = 3 if root == "desires" else 1
        enough = len(got["renewals"]) >= want
        if s.baseline:
            s.expect(f"baseline ({root}): renewals seen", enough, got["renewals"], fatal=False)
            continue
        s.expect(f"{root}: the rest was renewed {want} times or more", enough, len(got["renewals"]))
        s.expect(f"{root}: no sample lacks the doing row (none absent 100 ms or more)", got["missing_samples"] == 0 and got["longest_absent_ms"] < 100, {k: got[k] for k in ("missing_samples", "longest_absent_ms", "median_sample_ms")})
        gaps = sorted(r["gap_ms"] for r in got["renewals"])
        s.expect(f"{root}: the pacing is the old one: each next rest begins at the body's next evaluation (median 500 ms or more, none past 1.1 s), the row held between", gaps and gaps[len(gaps) // 2] >= 500 and gaps[-1] <= 1100 and got["held_samples"] > 0, {"gaps_ms": gaps, "held_samples": got["held_samples"]})
        s.expect(f"{root}: a renewed rest keeps its since_ms (one rest going on)", all(r["since_kept"] for r in got["renewals"]), got["renewals"])
    # A real change: walked off, the rest ends and the row goes at once.
    row = s.http_rows(f"SELECT * FROM doing WHERE id = {rester}")
    sent = time.time_ns() // 1_000_000
    s.call("set_behavior", rester, json.dumps({"seq": [{"do": {"skill": "goto", "target": {"at": list(line[14])}}}, {"wait": 300}]}))
    after = doing_watch(s, rester, 2.0)
    (s.out / f"{s.name}-samples-walk.json").write_text(json.dumps(after) + "\n")
    gone = next((at for at, r in after if r is None), None)
    act = s.rows(f"SELECT id, skill, phase, started_ms FROM activity WHERE id = {rester}", "walk-activity")
    back = [at for at, r in after if r is not None and gone is not None and at > gone]
    detail = {"row_before": row, "gone_after_ms": None if gone is None else gone - sent, "activity": act, "row_again": len(back)}
    print(json.dumps({"walk": detail}), flush=True)
    s.expect("rest → walk: the doing row is gone within a second of the new graph", gone is not None and gone - sent < 1000, detail)
    s.expect("rest → walk: it walks (goto) and nothing is shown while it does", bool(act) and act[0]["skill"] == "goto" and not back, detail)
    off = None
    if not s.baseline:
        # The switch: with the `renew_in_place` law off, each rest starts afresh at the next
        # evaluation, as before doing-renew (the row is absent meanwhile).
        set_law(s, "renew_in_place", False)
        try:
            s.graph(rester, {"desires": [{"want": "rest", "weight": {"base": 1.0}, "do": {"do": "rest"}}]})
            s.wait(lambda: s.http_rows(f"SELECT * FROM doing WHERE id = {rester}"), 10, 0.1)
            samples = doing_watch(s, rester, 18)
            (s.out / f"{s.name}-samples-law-off.json").write_text(json.dumps(samples) + "\n")
            off = doing_renewals(samples)
            print(json.dumps({"law_off": {k: v for k, v in off.items() if k != "renewals"}, "gaps_ms": [r["gap_ms"] for r in off["renewals"]]}), flush=True)
            s.expect("renew_in_place off: the row is absent after each rest, and the next starts afresh", off["renewals"] and off["missing_samples"] > 0 and not any(r["since_kept"] for r in off["renewals"]), off)
        finally:
            set_law(s, "renew_in_place", True)
    (s.out / f"{s.name}-summary.json").write_text(json.dumps({"results": {k: {kk: vv for kk, vv in v.items()} for k, v in results.items()}, "walk": detail, "law_off": off}, indent=1) + "\n")
    # Off the shared open line, standing: later scenes (doing) place their own people on it.
    for k, who in enumerate((rester, other)):
        s.graph(who, {"wait": 120})
        s.call("place_at", who, line[0][0] + 60 + 2 * k, line[0][1] + 40, check=False)


SCENES["doing_renew"] = doing_renew


def main():
    import sys
    if sys.argv[1:2] == ["sex-seed"]:
        # The `sex` scene's seed (sex-1): writes it and says how to launch with it.
        sex_family_seed()
        print(f"wrote {SEX_SEED}; launch with --seed {SEX_SEED.with_suffix('')}")
        return 0
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("scene", choices=SCENES)
    ap.add_argument("--run", required=True)
    ap.add_argument("--baseline", action="store_true", help="measure pre-change infant authority without new-policy assertions")
    ap.add_argument("--resume-infant", action="store_true", help="rerun cry checks from the retained thermal checkpoint")
    ap.add_argument("--game-hours", type=float, default=DECAY_HOURS, help="decay: game hours to watch (default a whole game day)")
    a = ap.parse_args()
    globals()["DECAY_HOURS"] = a.game_hours
    s = Scene(a.run, a.scene)
    s.baseline = a.baseline
    s.resume_infant = a.resume_infant
    error = None
    try:
        SCENES[a.scene](s)
    except Exception as e:
        error = f"{type(e).__name__}: {e}"
        print(error, flush=True)
    finally:
        (s.out / f"{a.scene}-results.json").write_text(json.dumps({"db": s.db, "checks": s.results, "error": error}, indent=2) + "\n")
    return int(error is not None or any(r["status"] in {"FAIL", "XPASS"} for r in s.results.values()))


def wall_by(s):
    """A walkable tile, the next one along an axis walkable and the one after it wall or rock, and
    the tile beside the first (a quarter turn) walkable, away from people: the tile, the axis
    toward the wall, and the side."""
    w = s.rows("SELECT width, height FROM world")[0]
    W, H = w["width"], w["height"]
    tiles = bytearray(W * H)
    for row in s.rows("SELECT * FROM terrain_chunk"):
        data = row["tiles"]
        data = bytes.fromhex(data.removeprefix("0x")) if isinstance(data, str) else bytes(data)
        cx, cy = row["id"] & 0xFFFF, row["id"] >> 16
        for k, t in enumerate(data):
            tx, ty = cx * 16 + k % 16, cy * 16 + k // 16
            if tx < W and ty < H:
                tiles[ty * W + tx] = t
    at = lambda x, y: tiles[y * W + x] if 0 <= x < W and 0 <= y < H else 4
    walk = lambda x, y: at(x, y) not in (2, 4, 7, 8, 9)
    bodies = [(b["x"], b["y"]) for b in s.rows("SELECT x, y FROM body")]
    for y in range(6, H - 6):
        for x in range(6, W - 6):
            if not walk(x, y) or any(math.dist((x + .5, y + .5), q) < 8 for q in bodies):
                continue
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                if walk(x + dx, y + dy) and at(x + 2 * dx, y + 2 * dy) in (4, 7) and walk(x - dy, y + dx) and walk(x - dy + dx, y + dx + dy):
                    return (x, y), (dx, dy), (-dy, dx)
    raise RuntimeError("no wall to dodge into on this map")


def dodge_told(s):
    """A dodge's told outcome gives its real reason, and a cooldown's refusals are told once
    (fix-dodge-told; docs/COMBAT.md "A dodge over before the blow came"). Two strangers 1.2 m
    apart in the open. A dodges, toward B, as soon as B's heavy blow (`attack`, a spear) winds up
    at it: its dash is over before the blow releases, the blow lands, and A is told "You failed to
    dodge: it was over before the blow came", once, with its `skill_use` saying so. Then A's
    routine retries a dodge every tick for 4 s: "dodge is not ready yet" is told at most once per
    cooldown (one more than the dodges made), while the routine's `routine_stat` counts every
    refusal (recorded in full)."""
    # A stands two tiles short of a wall (`wall_by`), B beside A. A's dodge, aimed at the wall,
    # has room for half of its 2.6 m (`begin`: as far as there is room), so it ends 1.6 m from B,
    # within the blow's reach (1.4 m and the 0.6 m lunge), and the blow lands after it.
    (x, y), (dx, dy), (sx, sy) = wall_by(s)
    a, b = s.people(2)
    at_a = (x + 0.5, y + 0.5)
    s.call("place_at", a, at_a[0], at_a[1])
    s.call("place_at", b, at_a[0] + sx, at_a[1] + sy)
    s.call("grant_items", b, "spear", 1)
    time.sleep(1.0)
    clock = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.graph(a, {"first": [{"if": {"cond": {"doing": {"is": "attack", "phase": "winding up", "at_me": True}}, "then": {"do": {"skill": "dodge", "target": {"at": [at_a[0] + 3.0 * dx, at_a[1] + 3.0 * dy]}}}}}, {"wait": 0.2}]})
    t0 = clock()
    s.graph(b, {"seq": [{"do": {"skill": "attack", "target": {"id": a}}}, {"wait": 60}]})
    told = lambda t, words: [r for r in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}") if r["at_ms"] >= t and words in r["text"]]
    early = s.wait(lambda: told(t0, "it was over before the blow came"), seconds=20)
    uses = [u for u in s.rows("SELECT * FROM skill_use", "early-uses") if u["at_ms"] >= t0 and u["actor"] in (a, b)]
    s.rows(f"SELECT * FROM experience WHERE observer = {a}", "early-told")
    blow = [u for u in uses if u["actor"] == b and u["skill"] == "attack"]
    dodge = [u for u in uses if u["actor"] == a and u["skill"] == "dodge"]
    s.expect("a dodge made at the windup is over before the blow, and the blow lands", blow and blow[-1]["outcome"].startswith("hit for") and dodge and dodge[-1]["accepted_ms"],
             {"blow": [(u["accepted_ms"], u["released_ms"], u["outcome"]) for u in blow], "dodge": [(u["accepted_ms"], u["outcome_ms"], u["outcome"]) for u in dodge]})
    s.expect("the dodger is told its dodge was over before the blow came, once, and its use says so",
             [r["text"] for r in early] == ["You failed to dodge: it was over before the blow came"] and any(u["outcome"] == "made way: it was over before the blow came" for u in dodge),
             {"told": [r["text"] for r in early], "dodge": [u["outcome"] for u in dodge]})
    # A routine retrying a dodge every tick for 4 s.
    s.graph(b, {"wait": 60})
    # As r2c's plans did: a dodge whose condition holds and nothing else, so the graph starts it
    # again on the next tick after each one and is refused until it is ready.
    s.call("mind_routines", a, [{"name": "hop", "graph": json.dumps({"if": {"cond": {"chance": 1.0}}, "then": {"do": "dodge"}})}])
    routine = next(r for r in s.rows(f"SELECT id, name FROM routine WHERE actor = {a}") if r["name"] == "hop")
    s.http_call("place_near", [b, a])
    s.http_call("set_behavior", [b, json.dumps({"seq": [
        {"do": {"skill": "threaten", "target": {"id": a}}}, {"wait": 61}]})])
    def fight_cadence():
        now = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]
        rows = s.http_rows(f"SELECT fast_until FROM mind_state WHERE id = {a}")
        return rows and rows[0]["fast_until"] > now + 5_000

    s.wait(fight_cadence, 20, every=0.05)
    t1 = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.http_call("set_behavior", [a, json.dumps({"routine": "hop"})])
    time.sleep(4.0)
    s.http_call("set_behavior", [a, json.dumps({"wait": 60})])
    waiting = told(t1, "dodge is not ready yet")
    made = [u for u in s.rows("SELECT * FROM skill_use", "streak-uses") if u["actor"] == a and u["skill"] == "dodge" and u["at_ms"] >= t1 and u["accepted_ms"]]
    stat = s.rows(f"SELECT * FROM routine_stat WHERE id = {routine['id']}", "streak-stat")
    s.expect("a dodge refused while it is not ready is told at most once per cooldown, not once a tick",
             made and 1 <= len(waiting) <= len(made) + 1, {"told": [r["text"] for r in waiting], "dodges": len(made)})
    s.expect("every refusal is still recorded (the routine's stat counts more refusals than were told)",
             stat and stat[0]["failed"] > len(waiting), {"stat": stat, "told": len(waiting)})


SCENES["dodge_told"] = dodge_told


def seen_again(s):
    """The fast lane's triggers (docs/FAST_LANE.md), on the authority alone (no mind service):
    with `fast_lane_on` and `fast_lane_inflight` 0 nothing is issued, so a character's `fast_ask`
    row keeps its newest trigger and can be read. Polled every 0.1 s.

    - A blow taken: the row's reason is the victim's own line for it ("A stranger attacked you …").
    - The repeat: B (a spear) strikes at A with its heavy blow over and over; A dodges every
      windup it sees (its own graph), so the blows miss and the reason is not overwritten. The
      reason "<B as A perceives it> winds up an attack at you" first appears at B's N-th windup at
      A, N the `seen_again_n` law (3 as shipped; then 2 on a fresh pair after the law is changed).
    - Nothing counts or repeats in words: no reason, and no experience of A's, says "again" or how
      many times.
    - Not seen, not counted: with `fov_on`, C faces away from D, who shoots it from 8 m behind;
      C's reason is only ever its struck line, never "winds up"."""
    set_law(s, "fast_lane_on", True)
    set_law(s, "fast_lane_inflight", 0)
    set_law(s, "fast_lane_stale_s", 600)
    people = {c["id"] for c in s.rows("SELECT id, kind FROM character WHERE alive = true") if c["kind"] == "person"}
    line = open_line(s, length=16, avoid=[(b["x"], b["y"]) for b in s.rows("SELECT id, x, y FROM body") if b["id"] in people])
    count_words = re.compile(r"again|\btimes?\b|\(×|\d+(st|nd|rd|th) time")

    def pair(n, at):
        a, b = s.people(2)
        s.call("place_at", a, at[0], at[1])
        s.call("place_at", b, at[0] + 1.2, at[1])
        s.call("grant_items", b, "spear", 1)
        time.sleep(1.0)
        s.graph(a, {"first": [{"if": {"cond": {"doing": {"is": "attack", "phase": "winding up", "at_me": True}}, "then": {"do": "dodge"}}}, {"wait": 0.2}]})
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        s.graph(b, {"first": [{"do": {"skill": "attack", "target": {"id": a}}}, {"wait": 0.5}]})
        seen, end, first = [], time.monotonic() + 45, None
        while time.monotonic() < end and first is None:
            r = s.rows(f"SELECT reason, trigger_ms FROM fast_ask WHERE actor = {a}")
            if r and (not seen or seen[-1] != r[0]["reason"]):
                seen.append(r[0]["reason"])
            if r and "winds up" in r[0]["reason"]:
                windups = [u for u in s.rows(f"SELECT skill, accepted_ms, target FROM skill_use WHERE actor = {b}") if u["skill"] == "attack" and u["target"] == a and u["accepted_ms"] and u["accepted_ms"] <= r[0]["trigger_ms"]]
                first = len(windups)
            time.sleep(0.1)
        s.graph(b, {"wait": 60})
        s.graph(a, {"wait": 60})
        told = [e["text"] for e in s.rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}") if e["at_ms"] >= t0]
        (s.out / f"{s.name}-pair-{n}.json").write_text(json.dumps({"a": a, "b": b, "reasons": seen, "windups_at_first": first, "told": told}, indent=1) + "\n")
        return seen, first, told

    seen, first, told = pair(3, line[2])
    s.expect("the repeat trigger: the reason first says B winds up an attack at A at B's 3rd windup at A (seen_again_n 3)",
             first is not None and first % 3 == 0 and first >= 3, {"windups_when_first_seen": first, "reasons": seen})
    s.expect("a reason is the event as perceived, with no count and no \"again\"",
             seen and all(not count_words.search(x) for x in seen if "winds up" in x) and all("again" not in x for x in seen), seen)
    s.expect("nothing A was told counts B's moves or says \"again\" about them",
             not [t for t in told if re.search(r"again \(|\d+ times|\(×", t)], [t for t in told if "again" in t or "times" in t][:5])
    set_law(s, "seen_again_n", 2)
    seen2, first2, _ = pair(2, line[8])
    s.expect("with the law at 2, the reason first comes at the 2nd windup", first2 is not None and first2 % 2 == 0 and first2 >= 2 and first2 < 4, {"windups_when_first_seen": first2, "reasons": seen2})
    set_law(s, "seen_again_n", 3)
    # Not seen, not counted: facing away (fov_on), shot from behind.
    set_law(s, "fov_on", True)
    c, d = s.people(2)
    at = line[13]
    s.call("place_at", c, at[0], at[1])
    s.call("place_at", d, at[0] + 8.0, at[1])
    s.call("grant_items", d, "bow", 1)
    s.call("grant_items", d, "arrow", 30)
    s.graph(c, {"seq": [{"do": {"skill": "face", "target": {"at": [at[0] - 5.0, at[1]]}}}, {"wait": 60}]})
    time.sleep(1.5)
    # D turns to C first (with fov_on it sees only the way it faces), then shoots again and again.
    s.graph(d, {"seq": [{"do": {"skill": "face", "target": {"at": [at[0], at[1]]}}}, {"wait": 60}]})
    time.sleep(1.5)
    s.graph(d, {"first": [{"do": {"skill": "bowshot", "target": {"id": c}}}, {"wait": 0.3}]})
    reasons, end = [], time.monotonic() + 15
    while time.monotonic() < end:
        r = s.rows(f"SELECT reason FROM fast_ask WHERE actor = {c}")
        if r and (not reasons or reasons[-1] != r[0]["reason"]):
            reasons.append(r[0]["reason"])
        time.sleep(0.1)
    s.graph(d, {"wait": 60})
    shots = [u for u in s.rows(f"SELECT skill, accepted_ms, target FROM skill_use WHERE actor = {d}") if u["skill"] == "bowshot" and u["target"] == c and u["accepted_ms"]]
    set_law(s, "fov_on", False)
    s.expect("a move the victim does not see is not counted: shot from behind, its reasons are only its struck lines",
             len(shots) >= 4 and reasons and not [x for x in reasons if "winds up" in x], {"shots": len(shots), "reasons": reasons})
    set_law(s, "fast_lane_on", False)
    set_law(s, "fast_lane_inflight", 4)
    set_law(s, "fast_lane_stale_s", 8)



SCENES["seen_again"] = seen_again


FIRST = "For the first time you see "
FS_TALK = {"kind": "talk", "summary": "verify-core first_sight: K says its name", "detail": "", "latency_ms": 0, "tokens": 0, "model": "fake", "reference": ""}
THOUGHT = {"kind": "deliberate", "summary": "verify-core first_sight: a thought taken", "detail": "", "latency_ms": 0, "tokens": 0, "model": "fake", "reference": ""}


def first_sight(s):
    """A first sight of someone one cannot place asks for one thought (docs/FIRST_SIGHT.md; the
    `first_sight_thinks` law, `brain.rs` `first_sight_asks`). No mind runs here: a thought is
    stood in for by `mind_skip` (the request is cleared and the mind counts as having just
    thought). With the law off, U1 seen for the first time is told and asks nothing. On:
    - U2, first seen within `think_min_s` of a thought, is refused, owed, and asked again at a
      later look while in sight: one request, its reason the first-sight line word for word;
    - U3, first seen once `think_min_s` has passed but within `first_sight_gap_s` of that
      request, asks nothing, then or later (dropped, not owed);
    - under a `perceived_of` overlay (who someone is only within 4 m), V (unknown) at 6 m gets
      no first sight and asks nothing; K (who told O its name from afar) brought within 4 m is a
      first sight that asks nothing; V within 4 m asks, its reason naming only V's part;
    - V leaving and coming back asks nothing (once per first sight);
    - a sleeping O does not see W (no line, no `familiar` row, nothing in `slumber`); awake,
      W's first sight is told and asks;
    - with `cues_on` and a cue on someone unknown, X's first sight and the cue's fire are one
      pending request holding both lines.
    The laws, the script and O's cues are restored at the end."""
    line = clear_line(s)
    o, k, u1, u2, u3, v, w, x = s.people(8)
    others = (k, u1, u2, u3, v, w, x)
    away = lambda who, j=0: s.call("place_at", who, line[0][0] + 80 + 2 * j, line[0][1] + 60)
    for j, who in enumerate(others):
        away(who, j)
        s.graph(who, {"wait": 300})
    s.call("place_at", o, *line[0])
    s.graph(o, {"wait": 300})
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    name = lambda who: s.rows(f"SELECT name FROM character WHERE id = {who}")[0]["name"]
    firsts = lambda since: [r for r in s.rows(f"SELECT id, at_ms, subject, object, text FROM experience WHERE observer = {o}") if r["at_ms"] >= since and r["text"].startswith(FIRST)]
    about = lambda who, since: [r for r in firsts(since) if who in (r["subject"], r["object"])]
    pending = lambda label=None: "\n".join(r["reason"] for r in s.rows(f"SELECT reason FROM deliberation WHERE actor = {o}", label))
    asks = lambda label=None: [l for l in pending(label).split("\n") if l.startswith(FIRST)]
    familiar = lambda who: any((r["thing"] & 0xFFFFFFFF) == who and r["thing"] >> 40 == 2 for r in s.rows(f"SELECT thing FROM familiar WHERE actor = {o}"))
    near = lambda who, i, dy=1.0: s.call("place_at", who, line[i][0], line[i][1] + dy)

    def think_now():
        s.call("mind_skip", o, now() + 60_000, THOUGHT)
        s.wait(lambda: not s.rows(f"SELECT actor FROM deliberation WHERE actor = {o}"), 10)
        return now()

    s.expect("none of the scene's people is familiar to O yet", not any(familiar(p) for p in others), [p for p in others if familiar(p)])
    try:
        # Off.
        set_law(s, "first_sight_thinks", False)
        think_now()
        t0 = now()
        near(u1, 2)
        s.wait(lambda: about(u1, t0), 10)
        time.sleep(3)
        s.expect("law off: U1's first sight is told", len(about(u1, t0)) == 1, firsts(t0))
        s.expect("law off: it asks for no thought", not asks("off"), pending())
        away(u1, 1)
        # On: refused within think_min_s, owed, asked again while in sight.
        set_law(s, "first_sight_thinks", True)
        set_law(s, "first_sight_gap_s", 40)
        s.wait(lambda: own_laws(s.rows).get("first_sight_thinks") == "true", 10)
        t1 = think_now()
        near(u2, 2)
        seen = s.wait(lambda: about(u2, t1), 10)
        time.sleep(3)
        s.expect("on: within think_min_s (20 s) of a thought the request is refused", not asks("refused"), pending())
        got = s.wait(lambda: asks(), 30)
        s.expect("owed and asked again at a later look, after think_min_s", now() - t1 >= 19_000, {"t1": t1, "now": now()})
        s.expect("one request for U2's first sight", len(got) == 1, got)
        s.expect("its reason is the first-sight line word for word", got[0] == seen[0]["text"], {"reason": got[0], "line": seen[0]["text"]})
        asked1 = now()
        # The gap: U3 once think_min_s has passed but within 40 s of U2's request.
        think_now()
        time.sleep(21)
        t3 = now()
        near(u3, 3, -1.0)
        s.wait(lambda: about(u3, t3), 10)
        time.sleep(3)
        s.expect("within first_sight_gap_s: U3's first sight is told and asks nothing", not asks("gap"), pending())
        s.wait(lambda: now() - asked1 > 45_000, 40, every=1)
        s.expect("dropped, not owed: nothing once the gap has passed either", not asks("gap-after"), pending())
        for who in (u2, u3):
            away(who, 2)
        # Far and named.
        set_law(s, "first_sight_gap_s", 0)
        far_law = 'fn perceived_of(p) { let r = base_perceived_of(p); if !p.self && p.dist > 4.0 { r.name = false; r.health = "none"; r.far = true; } r }'
        s.call("install_script", compose(shipped, {"perceived_of": far_law}))
        set_law(s, "first_sight_thinks", True)
        set_law(s, "first_sight_gap_s", 0)
        t4 = think_now()
        time.sleep(21)
        near(v, 6)
        near(k, 7, -1.0)
        s.call("mind_say", k, f"I am {name(k)}.", 0, "", 0, FS_TALK)
        s.wait(lambda: s.rows(f"SELECT * FROM acquaintance WHERE observer = {o} AND known = {k}"), 10)
        time.sleep(6)
        s.expect("far: V and K 6-7 m off, too far to make out, get no first sight", not about(v, t4) and not about(k, t4), firsts(t4))
        s.expect("far: they ask nothing", not asks("far"), pending())
        s.expect("far: no familiar rows for them", not familiar(v) and not familiar(k))
        near(k, 2, -1.0)
        s.wait(lambda: about(k, t4), 15)
        time.sleep(2)
        s.expect("K, whose name O knows, made out: a first sight naming K", name(k) in about(k, t4)[0]["text"], about(k, t4))
        s.expect("a first sight of someone O can place asks nothing", not asks("named"), pending())
        near(v, 3)
        seen = s.wait(lambda: about(v, t4), 15)
        got = s.wait(lambda: asks(), 10)
        s.expect("V made out: asks, with V's line", len(got) == 1 and got[0] == seen[0]["text"] and "a stranger" in got[0] and name(k) not in got[0], {"asks": got, "line": seen})
        # Once per first sight.
        think_now()
        away(v, 3)
        time.sleep(3)
        t5 = now()
        near(v, 3)
        time.sleep(25)
        s.expect("V back: no new first sight and no request", not about(v, t5) and not asks("again"), {"firsts": firsts(t5), "pending": pending()})
        away(v, 3)
        away(k, 4)
        s.call("install_script", shipped)
        set_law(s, "first_sight_thinks", True)
        set_law(s, "first_sight_gap_s", 0)
        # A sleeper does not see someone it cannot place for the first time.
        think_now()
        s.graph(o, {"seq": [{"do": "sleep"}]})
        s.wait(lambda: s.rows(f"SELECT * FROM slumber WHERE actor = {o}"), 20)
        time.sleep(21)
        t6 = now()
        near(w, 2)
        time.sleep(6)
        slept = "\n".join(r["reason"] for r in s.rows(f"SELECT reason FROM slumber WHERE actor = {o}", "slumber-asleep"))
        s.expect("asleep: W gets no first-sight line", not about(w, t6), firsts(t6))
        s.expect("asleep: no familiar row for W", not familiar(w))
        s.expect("asleep: nothing waits in slumber and nothing is asked", FIRST not in slept and not asks("asleep"), {"slumber": slept, "pending": pending()})
        s.graph(o, {"wait": 300})
        s.wait(lambda: not s.rows(f"SELECT * FROM slumber WHERE actor = {o}"), 20)
        seen = s.wait(lambda: about(w, t6), 15)
        got = s.wait(lambda: asks(), 30)
        s.expect("awake: W's first sight is told and asks", len(got) == 1 and got[0] == seen[0]["text"], {"asks": got, "line": seen, "pending": pending()})
        away(w, 5)
        # One thought with a matching cue.
        set_law(s, "cues_on", True)
        set_cues(s, o, [cue("stance:verify_watch", who="unknown")])
        think_now()
        time.sleep(21)
        t7 = now()
        near(x, 2)
        s.wait(lambda: about(x, t7), 10)
        both = s.wait(lambda: (lambda p: p if WHY in p and FIRST in p else None)(pending("cue-and-first-sight")), 15)
        s.expect("with a matching cue: the cue's line and the first sight are one request", len(s.rows(f"SELECT actor FROM deliberation WHERE actor = {o}")) == 1 and len(asks()) == 1, both)
    finally:
        s.call("install_script", shipped, check=False)
        set_law(s, "first_sight_thinks", False, check=False)
        set_law(s, "first_sight_gap_s", 300, check=False)
        set_law(s, "cues_on", False, check=False)
        set_cues(s, o, [])
        s.graph(o, {"wait": 300})
        off_the_line(s, line, [o, *others], dy=58)



def profile_diag(s, seconds):
    """The authority's diagnostic counts per second over a profiled window (`common::diag`)."""
    t0 = time.time()
    s.call("set_profile", True)
    time.sleep(seconds)
    s.call("set_profile", False)
    logs = s.command("logs", "-s", "local", s.db, "-n", "200000").stdout
    total, n = {}, 0
    for m in re.finditer(r"^(\S+)Z?\s.*diag: (\{.*\})\s*$", logs, re.M):
        stamp = m.group(1).rstrip("Z")[:26]
        try:
            at = time.mktime(time.strptime(stamp.split(".")[0], "%Y-%m-%dT%H:%M:%S")) - time.timezone
        except ValueError:
            continue
        if at + 1 < t0:
            continue
        n += 1
        for k, v in json.loads(m.group(2)).items():
            total[k] = total.get(k, 0) + v
    return {k: round(v / max(n, 1), 1) for k, v in total.items()}, n


def familiar_dense(s):
    """Familiarity forgets by age only, never what is in view (docs/BATTLE_SCALE.md, fix 1;
    `brain.rs` `prune_familiar`, `FAMILIAR_LIMIT` 2,048). O stands among about 360 people (well
    over the old cap of 256), placed round it within 8 m and standing still, for 150 s: past the
    rows' 30 s touch and 60 s keep. Each of them O can see is told once and has one familiarity
    row (none forgotten and made again: under the old cap the rows past 256 were evicted while in
    view, and those people were told again). The rows are made over a minute or two: a look tells
    a crowd's first sights a few at a time, once a second."""
    line = clear_line(s)
    o = s.people(1)[0]
    s.call("place_at", o, *line[4])
    before = {c["id"] for c in s.rows("SELECT id FROM character")}
    s.call("spawn_crowd", 360, False)
    crowd = [c["id"] for c in s.rows("SELECT id FROM character") if c["id"] not in before]
    cx, cy = line[4]
    for k, who in enumerate(crowd):
        ring, step = 1.2 + (k // 30) * 0.55, (k % 30) / 30 * 2 * math.pi
        s.call("place_at", who, cx + ring * math.cos(step), cy + ring * math.sin(step), check=False)
        s.call("set_behavior", who, json.dumps({"wait": 600}), check=False)
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    time.sleep(150)
    fam = [r for r in s.rows(f"SELECT thing, first_ms, last_ms, times FROM familiar WHERE actor = {o}") if r["thing"] >> 40 == 2 and (r["thing"] & 0xFFFFFFFF) in set(crowd)]
    distinct = len({r["thing"] for r in fam})
    firsts = [r for r in s.rows(f"SELECT at_ms, text FROM experience WHERE observer = {o}") if "first time you see" in r["text"]]
    told = sum(len(r["text"].split("; ")) for r in firsts)
    # Tellings name everyone O sees for the first time, a scene's actors parked within sight
    # included: they are counted against all of O's rows of people, not the crowd's alone.
    people_rows = [r for r in s.rows(f"SELECT thing, first_ms FROM familiar WHERE actor = {o}") if r["thing"] >> 40 == 2]
    spread = (max(r["first_ms"] for r in fam) - min(r["first_ms"] for r in fam)) if fam else None
    m = {"crowd": len(crowd), "familiar_rows": len(fam), "distinct": distinct, "told": told, "people_rows": len(people_rows), "first_ms_spread_ms": spread, "t_place": t0}
    (s.out / f"{s.name}-familiar-dense.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        s.expect("O knows more of them than the old cap (256), each by one row", len(fam) > 256, m)
        # A look tells a crowd's first sights a few at a time (FIRST_SIGHTS_PER_LINE), once a
        # second, so the rows are made over a minute or two; one forgotten and made again would be
        # a second row or a second telling.
        s.expect("one row per person: none forgotten and made again", distinct == len(fam), m)
        s.expect("each is told as a first sight exactly once (as many tellings as rows)", told == len(people_rows), m)
    finally:
        off_the_line(s, line, [o] + crowd[:40], dy=64)
        for who in crowd:
            s.call("kill", who, "verify familiar_dense done", check=False)


def notice_rate(s):
    """What is new is looked for at most once a second per character (fix 2; `brain.rs` `after`,
    `NOTICE_MS`): with a fight among minded people waking and fast-evaluating them, the noticing
    passes a second stay at most one per 0.9 s for each minded character (`NOTICE_MS`, a little under
    the 1 Hz slot), while evaluations run far above them."""
    line = clear_line(s)
    people = s.people(10)
    fighters, watchers = people[:4], people[4:]
    for k, who in enumerate(people):
        s.call("place_at", who, line[2 + k % 5][0], line[2 + k % 5][1] + (1.0 if k >= 5 else -1.0))
    for a, b in ((fighters[0], fighters[1]), (fighters[2], fighters[3])):
        s.graph(a, {"first": [{"do": {"skill": "attack", "target": {"id": b}}}, {"wait": 1}]})
        s.graph(b, {"first": [{"do": {"skill": "attack", "target": {"id": a}}}, {"wait": 1}]})
    time.sleep(2)
    try:
        d, secs = profile_diag(s, 12)
        minded = sum(1 for c in s.rows("SELECT id, ai, alive, stage FROM character") if c["ai"] and c["alive"] and c["stage"] >= 1)
        evals = d.get("eval:wake", 0) + d.get("eval:combat", 0) + d.get("eval:slot", 0)
        m = {"seconds": secs, "noticed_per_s": d.get("noticed", 0), "evals_per_s": evals, "minded": minded, "diag": {k: v for k, v in d.items() if k.startswith(("eval:", "noticed", "familiar"))}}
        (s.out / f"{s.name}-notice-rate.json").write_text(json.dumps(m, indent=1) + "\n")
        print("MEASURE", json.dumps(m), flush=True)
        s.expect("the counts were read (a profiled window)", secs >= 8, m)
        # At most one look per 0.9 s per character (NOTICE_MS, a little under the 1 Hz slot): 1.11 a second.
        s.expect("noticing about once a second per minded character, never more than once per 0.9 s", d.get("noticed", 0) <= minded / 0.9 + 2, m)
        s.expect("evaluations run well above the noticing passes", evals >= 1.3 * max(d.get("noticed", 0), 1), m)
    finally:
        for who in people:
            s.graph(who, {"wait": 300})
        off_the_line(s, line, people, dy=66)


def witness_wake(s):
    """A bystander is woken by what it sees at most once per `witness_wake_ms` (fix 3;
    `common::wake_bystander`), and still reacts within that bound; a party is woken at once. B
    stands beside V and has appraised V (exact health); B's graph waves at V once V is hurt. Five
    decoy fights start in B's sight one after another, so B's wakes are held back; then A
    strikes V. Unfolded, every percept is written at once (B's line about A and V comes with V's own). B
    waves within `witness_wake_ms` (plus 100 ms) of the blow; V, struck (a party), within 100 ms
    of its hurt; and wakes were held back meanwhile (`wake:deferred`). With fights folded
    (`witness_fold_ms`, fix 4) B's line holding the blow comes within its fold window, the wake
    still at the blow."""
    line = clear_line(s)
    ppl = s.people(13)
    a, v, b = ppl[0], ppl[1], ppl[2]
    decoys = [(ppl[3 + 2 * k], ppl[4 + 2 * k]) for k in range(5)]
    ms = law_value(s, "witness_wake_ms")
    s.call("place_at", v, *line[3])
    s.call("place_at", b, line[3][0], line[3][1] + 1.2)
    s.call("place_at", a, line[2][0], line[2][1] - 0.5)
    for k, (c, d) in enumerate(decoys):
        s.call("place_at", c, line[6 + k][0], line[6 + k][1] + 2.5)
        s.call("place_at", d, line[6 + k][0] + 0.8, line[6 + k][1] + 2.5)
    for who in ppl:
        s.graph(who, {"wait": 300})
    s.act(b, {"do": "appraise", "target": {"id": v}})
    s.wait(lambda: s.told(b, "over:", "appraise"), seconds=20)
    s.graph(b, {"first": [{"if": {"cond": {"health_of": {"target": {"id": v}, "below": 99}}, "then": {"do": {"skill": "wave", "target": {"id": v}}}}}, {"wait": 60}]})
    s.graph(v, {"first": [{"if": {"cond": {"hurt_within": 3}, "then": {"do": {"skill": "wave", "target": {"id": a}}}}}, {"wait": 60}]})
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.call("set_profile", True)
    try:
        for c, d in decoys:
            s.graph(c, {"first": [{"do": {"skill": "attack", "target": {"id": d}}}, {"wait": 60}]})
        s.graph(a, {"first": [{"do": {"skill": "attack", "target": {"id": v}}}, {"wait": 60}]})
        hurt = s.wait(lambda: [r for r in s.rows(f"SELECT at_ms, kind, subject, text FROM experience WHERE observer = {v}") if r["kind"] == "attacked" and r["at_ms"] >= t0], seconds=20)
        time.sleep(3)
    finally:
        s.call("set_profile", False)
    seen = [r for r in s.rows(f"SELECT at_ms, kind, subject, object, text FROM experience WHERE observer = {b}") if r["kind"] == "fight" and r["at_ms"] >= t0]
    # Folded (`witness_fold_ms`, fix 4): B's line holding the blow on V comes when B's window ends
    # and names V by B's anchor for them; unfolded, its own line comes with V's hurt.
    fold = law_value(s, "witness_fold_ms")
    about_v = [r for r in seen if ((f"#{v})" in r["text"] and r["at_ms"] >= hurt[0]["at_ms"]) if fold > 0 else r["object"] == v)]
    uses = s.rows("SELECT actor, skill, at_ms FROM skill_use")
    wave_b = sorted(u["at_ms"] for u in uses if u["actor"] == b and u["skill"] == "wave" and u["at_ms"] >= t0)
    wave_v = sorted(u["at_ms"] for u in uses if u["actor"] == v and u["skill"] == "wave" and u["at_ms"] >= t0)
    t_hurt = hurt[0]["at_ms"]
    logs = s.command("logs", "-s", "local", s.db, "-n", "100000").stdout
    deferred = sum(int(x) for x in re.findall(r'"wake:deferred":(\d+)', logs))
    m = {"witness_wake_ms": ms, "witness_fold_ms": fold, "t_hurt": t_hurt, "b_fight_lines": len(seen), "b_line_about_v": about_v[:1], "b_wave_after_ms": (wave_b[0] - t_hurt) if wave_b else None,
         "v_wave_after_ms": (wave_v[0] - t_hurt) if wave_v else None, "wakes_held_back": deferred}
    (s.out / f"{s.name}-witness-wake.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        if fold > 0:
            s.expect(f"B saw the decoy fights and A's blow on V, folded: told within witness_fold_ms ({fold:.0f} ms)", len(seen) >= 1 and about_v and 0 < about_v[0]["at_ms"] - t_hurt <= fold + 100, m)
        else:
            s.expect("B saw the decoy fights and A's blow on V, each told at once", len(seen) >= 3 and about_v and about_v[0]["at_ms"] == t_hurt, m)
        s.expect("wakes were held back meanwhile (bystanders coalesced)", deferred > 0, m)
        s.expect(f"B, a bystander, reacts within witness_wake_ms ({ms} ms) of the blow on its neighbour", wave_b and 0 <= wave_b[0] - t_hurt <= ms + 100, m)
        s.expect("V, struck (a party), reacts at once (within 100 ms)", wave_v and 0 <= wave_v[0] - t_hurt <= 100, m)
    finally:
        for who in ppl:
            s.graph(who, {"wait": 300})
        off_the_line(s, line, ppl, dy=68)


BLOWS = re.compile(r"(\d+) (?:blow|shot)s? \(([^)]*)\)")


def folded_blows(text):
    """The blows a folded line counts (`living_rules::fold::line`): (blows, landed, blocked,
    dodged, missed, fell) summed over its sentences."""
    total = {"blows": 0, "landed": 0, "blocked": 0, "dodged": 0, "missed": 0}
    for n, parts in BLOWS.findall(text):
        total["blows"] += int(n)
        for part in parts.split(", "):
            k, word = part.split(" ", 1)
            total[word] += int(k)
    total["fell"] = text.count(" fell.")
    return total


def witness_fold(s):
    """What an onlooker sees of fights it is not party to is told as one folded line per
    `witness_fold_ms` (docs/BATTLE_SCALE.md, fix 4; `fold.rs`). On an open line O stands between
    two fights: A strikes V, who stands still, until V falls; C strikes D, who blocks when
    threatened. Every blow O could see is in its lines: the blows its lines count, landed and
    blocked, equal the `fight_seen` rows naming O (read while the fights go on), at most the
    strikes the rules resolved (`skill_use` outcomes), and V's fall is told. O gets at most one fight line per window, the first within the window of
    the first blow. Neither of the two in a blow is among its onlookers (`fight_seen`), and
    D's own lines come at each blow. With `witness_fold_ms` 0, a fight's first blow is told to O
    at once on its own line, as before."""
    line = clear_line(s)
    ppl = s.people(6)
    a, v, o, c, d, e = ppl
    fold = law_value(s, "witness_fold_ms")
    s.call("place_at", o, *line[3])
    s.call("place_at", a, line[2][0], line[2][1] + 1.0)
    s.call("place_at", v, line[2][0] + 0.8, line[2][1] + 1.0)
    s.call("place_at", c, line[4][0], line[4][1] + 1.0)
    s.call("place_at", d, line[4][0] + 0.8, line[4][1] + 1.0)
    s.call("place_at", e, line[5][0], line[5][1] + 3.0)
    for who in ppl:
        s.graph(who, {"wait": 300})
    s.call("grant_items", a, "spear", 1)
    s.graph(d, {"first": [{"if": {"cond": {"threatened": True}, "then": {"do": {"skill": "block"}}}}, {"wait": 60}]})
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    s.graph(c, {"first": [{"do": {"skill": "attack", "target": {"id": d}}}, {"wait": 60}]})
    s.graph(a, {"first": [{"do": {"skill": "attack", "target": {"id": v}}}, {"wait": 60}]})
    # The pending blows, read while the fights go on: who could see each.
    rows, start = [], time.time()
    while time.time() - start < 90:
        rows += [r for r in s.rows("SELECT * FROM fight_seen") if r["id"] not in {x["id"] for x in rows}]
        if not s.rows(f"SELECT alive FROM character WHERE id = {v}")[0]["alive"]:
            break
        time.sleep(0.3)
    s.graph(c, {"wait": 300})
    # A blow already winding up lands after the stop; its row is read before it is told.
    end = time.time() + 3
    while time.time() < end:
        rows += [r for r in s.rows("SELECT * FROM fight_seen") if r["id"] not in {x["id"] for x in rows}]
        time.sleep(0.3)
    time.sleep(fold / 1000 + 1)
    t1 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    exp = lambda who: [r for r in s.rows(f"SELECT at_ms, kind, subject, object, text FROM experience WHERE observer = {who}") if t0 <= r["at_ms"] <= t1]
    o_lines = [r for r in exp(o) if r["kind"] == "fight"]
    # The blows struck, as the rules resolved them (each strike's `skill_use` outcome: "hit for 9",
    # "blocked, 1 got through", "killed …", "dodged", "missed"); V's own lines go with V's death.
    struck = [u for u in s.rows("SELECT * FROM skill_use") if (u["actor"], u["target"]) in ((a, v), (c, d)) and t0 <= u["outcome_ms"] <= t1
              and re.match(r"(hit for|blocked|killed|dodged|missed)", u["outcome"] or "")]
    d_own = [r for r in exp(d) if r["subject"] == c and r["kind"] in ("attacked", "combat")]
    o_sum = folded_blows(" ".join(r["text"] for r in o_lines))
    first_blow = min([u["outcome_ms"] for u in struck], default=None)
    rows = [r for r in rows if (r["attacker"], r["victim"]) in ((a, v), (c, d))]
    onlookers = [x & 0x7FFFFFFF for r in rows for x in r["onlookers"]]
    m = {"witness_fold_ms": fold, "o_lines": [r["text"] for r in o_lines][:6], "o_line_count": len(o_lines), "o_counted": o_sum,
         "struck": len(struck), "struck_landed": sum(1 for u in struck if u["outcome"].startswith(("hit", "killed"))), "struck_blocked": sum(1 for u in struck if u["outcome"].startswith("blocked")),
         "d_told": len(d_own), "v_dead": not s.rows(f"SELECT alive FROM character WHERE id = {v}")[0]["alive"],
         "rows_read": len(rows), "first_line_after_ms": (o_lines[0]["at_ms"] - first_blow) if o_lines and first_blow else None,
         "seconds": round((t1 - t0) / 1000, 1)}
    (s.out / f"{s.name}-witness-fold.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        s.expect("the fights happened: V fell, and D blocked", m["v_dead"] and any("You blocked" in r["text"] for r in d_own), m)
        # Every blow O could see: the rows naming O (O's facing may hide some), at most every strike.
        o_rows = [r for r in rows if o in [x & 0x7FFFFFFF for x in r["onlookers"]]]
        m["o_rows"] = len(o_rows)
        # The rows are read by polling, so a few may go unread under load: a lower bound. When O
        # was among every row read, it saw the fights whole, and its lines count every strike.
        whole = len(o_rows) == len(rows)
        exact = o_sum["blows"] == m["struck"] and o_sum["landed"] == m["struck_landed"] and o_sum["blocked"] == m["struck_blocked"]
        s.expect("every blow O could see is in its folded lines, each with its outcome",
                 len(o_rows) <= o_sum["blows"] <= m["struck"] and o_sum["blocked"] >= 1 and (exact if whole else True), m)
        s.expect("O's lines say V fell, once", o_sum["fell"] == 1 and any("fell" in r["text"] and ("attacked" in r["text"] or "kept on at" in r["text"]) for r in o_lines), m)
        s.expect("folded: fewer lines than blows, at most one a window", 0 < len(o_lines) < o_sum["blows"] and len(o_lines) <= (t1 - t0) / fold + 2, m)
        s.expect(f"O's first line comes within witness_fold_ms ({fold:.0f} ms) of the first blow", m["first_line_after_ms"] is not None and 0 < m["first_line_after_ms"] <= fold + 100, m)
        s.expect("O saw most blows, and neither of the two in a blow is among its onlookers (the other fight's pair may be)",
                 rows and len(o_rows) * 2 >= len(rows) and not any({r["attacker"], r["victim"]} & {x & 0x7FFFFFFF for x in r["onlookers"]} for r in rows),
                 {"rows": len(rows), "onlookers": sorted(set(onlookers))})
        s.expect("D was told of each blow at it at once (its own lines, not folded)", len([r for r in d_own if r["kind"] == "attacked"]) == m["struck_blocked"] and not any("blow" in r["text"] and f"#{d})" in r["text"] for r in exp(d) if r["kind"] == "fight"), m)
        # As before, with the law at 0: a fight's first blow is told to O at once, on its own line.
        s.call("set_world_law", "witness_fold_ms", "0")
        try:
            t2 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
            s.graph(e, {"first": [{"do": {"skill": "attack", "target": {"id": c}}}, {"wait": 60}]})
            hit = s.wait(lambda: [r for r in s.rows(f"SELECT at_ms, kind, subject FROM experience WHERE observer = {c}") if r["at_ms"] >= t2 and r["subject"] == e and r["kind"] in ("attacked", "combat")], seconds=20)
            time.sleep(1)
            unfolded = [r for r in s.rows(f"SELECT at_ms, kind, text FROM experience WHERE observer = {o}") if r["at_ms"] >= t2 and r["kind"] == "fight"]
            s.expect("with witness_fold_ms 0, O is told the first blow at once on its own line", unfolded and unfolded[0]["at_ms"] == hit[0]["at_ms"] and "attacked" in unfolded[0]["text"] and "blow" not in unfolded[0]["text"], unfolded[:2])
        finally:
            s.call("set_world_law", "witness_fold_ms", str(int(fold)))
    finally:
        for who in ppl:
            if who != v:
                s.graph(who, {"wait": 300})
        off_the_line(s, line, [x for x in ppl if x != v], dy=72)

SCENES["first_sight"] = first_sight


SCENES["familiar_dense"] = familiar_dense
SCENES["notice_rate"] = notice_rate
SCENES["witness_wake"] = witness_wake
SCENES["witness_fold"] = witness_fold


HF_TALK = {"kind": "talk", "summary": "verify-core heard_first: L speaks", "detail": "", "latency_ms": 0, "tokens": 0, "model": "fake", "reference": ""}


def hf_decided(latency_ms):
    """A deliberation's thought whose model calls took `latency_ms` (its decision read its scene that long ago)."""
    return {"kind": "deliberate", "summary": "verify-core heard_first: O decides", "detail": "", "latency_ms": latency_ms, "tokens": 0, "model": "fake", "reference": ""}


def heard_first(s):
    """A line a mind decided to say to someone, coming due after it heard another address them
    since its decision read its scene, waits under the `heard_first_rethinks` law
    (docs/FIRST_SIGHT.md, "Crowds"; `speech::addressed_by_another`, `held_for_another`): it is
    not said, the speaker is told ("You had not yet said … when you heard: …") and its mind is
    asked to think again with that line as the reason. On an open line O, L and U stand within
    3 m. No mind runs: O's decisions are delivered as the mind service delivers them
    (`mind_say` carrying on, `mind_install` with a `say`), with the thought's latency standing
    for when the decision read its scene. Checks:
    - law off: after L says a line to U, O's line to U from a decision made 10 s before is said;
    - law on: the same through `mind_say` and through `mind_install` is held, told and asked for;
    - a decision made after L's line (latency 0: its prompt was built after it) is said;
    - a line to U with nobody else speaking is said;
    - a plan's say node to U (a mind's install) that comes due after L addressed U is held;
    - L's line to someone else (not U) holds nothing.
    The law is restored at the end."""
    line = clear_line(s)
    o, l, u, k = s.people(4)
    for i, who in enumerate((o, l, u, k)):
        s.call("place_at", who, line[2 * i][0], line[2 * i][1])
        s.graph(who, {"wait": 300})
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    said_by = lambda who, since: [c for c in s.rows(f"SELECT at_ms, kind, a, b, text FROM chronicle WHERE kind = 'speech'") if c["a"] == who and c["at_ms"] >= since]
    unsaid = lambda since: [e for e in s.rows(f"SELECT at_ms, kind, text FROM experience WHERE observer = {o}") if e["kind"] == "unsaid" and e["at_ms"] >= since]
    pending = lambda: "\n".join(r["reason"] for r in s.rows(f"SELECT reason FROM deliberation WHERE actor = {o}"))
    clear = lambda: s.call("mind_skip", o, now() + 60_000, hf_decided(0))

    def l_says(text, to):
        s.call("mind_say", l, text, to, "", 0, HF_TALK)
        time.sleep(2.3)

    try:
        # Off.
        set_law(s, "heard_first_rethinks", False)
        clear()
        t0 = now()
        l_says("Morning to you, stranger. verify hf L1", u)
        s.call("mind_say", o, "Who are you? verify hf O1", u, "", t0 - 10_000, hf_decided(10_000))
        time.sleep(2.3)
        s.expect("law off: O's line after L's is said", any("verify hf O1" in c["text"] for c in said_by(o, t0)), said_by(o, t0))
        # On: mind_say (a deliberation carrying on).
        set_law(s, "heard_first_rethinks", True)
        s.wait(lambda: own_laws(s.rows).get("heard_first_rethinks") == "true", 10)
        clear()
        t1 = now()
        l_says("Good day, friend. verify hf L2", u)
        s.call("mind_say", o, "Who are you? verify hf O2", u, "", t1 - 10_000, hf_decided(10_000))
        time.sleep(1.5)
        s.expect("on (mind_say): O's line is not said", not any("verify hf O2" in c["text"] for c in said_by(o, t1)), said_by(o, t1))
        told = unsaid(t1)
        s.expect("O is told what it had not said and the line it heard", told and "verify hf O2" in told[0]["text"] and "verify hf L2" in told[0]["text"] and told[0]["text"].startswith("You had not yet said"), told)
        s.expect("O's mind is asked to think, with that as the reason", told and told[0]["text"] in pending(), pending())
        # On: mind_install (a new plan with its own line).
        clear()
        t2 = now()
        l_says("You'll be new here. verify hf L3", u)
        s.call("mind_install", o, json.dumps({"wait": 300}), "verify hf plan", "Welcome. verify hf O3", u, t2 - 10_000, hf_decided(10_000))
        time.sleep(1.5)
        s.expect("on (mind_install): the install's line is not said", not any("verify hf O3" in c["text"] for c in said_by(o, t2)), said_by(o, t2))
        s.expect("and is told and asked for", any("verify hf O3" in e["text"] for e in unsaid(t2)) and "verify hf O3" in pending(), {"told": unsaid(t2), "pending": pending()})
        # A decision made after L's line (its calls began after it): said.
        clear()
        t3 = now()
        l_says("Fair weather. verify hf L4", u)
        s.call("mind_say", o, "And who might you be? verify hf O4", u, "", now(), hf_decided(0))
        time.sleep(2.3)
        s.expect("a decision whose prompt came after L's line: said", any("verify hf O4" in c["text"] for c in said_by(o, t3)), said_by(o, t3))
        # Nobody else speaking: said (past the 10 s window of the lines above).
        time.sleep(11)
        clear()
        t4 = now()
        s.call("mind_say", o, "Still here? verify hf O5", u, "", t4 - 10_000, hf_decided(10_000))
        time.sleep(2.3)
        s.expect("no one else spoke to U: said", any("verify hf O5" in c["text"] for c in said_by(o, t4)), said_by(o, t4))
        # L speaks to K, not U: nothing held (past the window of L's earlier lines to U).
        time.sleep(11)
        clear()
        t5 = now()
        l_says("K, the nets. verify hf L6", k)
        s.call("mind_say", o, "Name yourself. verify hf O6", u, "", t5 - 10_000, hf_decided(10_000))
        time.sleep(2.3)
        s.expect("L's line to K holds nothing of O's line to U", any("verify hf O6" in c["text"] for c in said_by(o, t5)), said_by(o, t5))
        # A plan's say node, coming due after L addressed U.
        clear()
        t6 = now()
        plan = {"seq": [{"wait": 4}, {"say": {"text": "Where from? verify hf O7", "to": {"id": u}}}, {"wait": 300}]}
        s.call("mind_install", o, json.dumps(plan), "verify hf say node", "", 0, now(), hf_decided(0))
        time.sleep(1.0)
        l_says("Come in from the rain. verify hf L7", u)
        time.sleep(4)
        s.expect("a plan's say node after L's line to U is not said", not any("verify hf O7" in c["text"] for c in said_by(o, t6)), said_by(o, t6))
        s.expect("and is told and asked for", any("verify hf O7" in e["text"] for e in unsaid(t6)) and "verify hf O7" in pending(), {"told": unsaid(t6), "pending": pending()})
        (s.out / f"{s.name}-told.json").write_text(json.dumps({"unsaid": unsaid(t1), "pending": pending()}, indent=1, ensure_ascii=False) + "\n")
    finally:
        set_law(s, "heard_first_rethinks", False, check=False)
        for who in (o, l, u, k):
            s.graph(who, {"wait": 300})
        off_the_line(s, line, [o, l, u, k], dy=62)


SCENES["heard_first"] = heard_first


def sweep_kept(s):
    """A player's rows under a law that reads distance are each what projecting it afresh gives
    (docs/PERCEPTION.md, "The perceived set"; `perception::kept_sweep`). On a world whose
    `perceived_of` reads `p.dist` (Cullet's `known_within`, 24 m), the sweep keeps what each row
    was projected from and projects it again only when that changed. With the
    `regard_cache_check` law on, every kept sweep compares every row of the player with a fresh
    projection and counts differences (`sweep kept: kept=… projected=… full=… compared=…
    differed=…`, one line a second). On an open ray a player watches, for about 50 s: two walkers
    going back and forth across the cut (20 m and 28 m), a pair fighting at 6 m (bands, the
    frames' and blows' writes to rows), one of them appraised by the player (a reveal, exact
    health), a stranger telling the player its name, the player learning a technique, and a
    death in sight (admin `kill`). Passes when rows were kept, many compared, and none differed.
    Needs a seed whose law reads distance (`--seed cullet`); the law is restored at the end."""
    src = s.rows("SELECT source FROM script")[0]["source"]
    known = law_number(src, "known_within") if "fn known_within()" in src else None
    s.expect("the world's perceived_of reads distance (a seed like Cullet's)", known is not None, None)
    st = json.loads((s.out / "state.json").read_text())
    verify = [str(ROOT / ".agents/skills/verify/scripts/verify.py")]
    subprocess.run(["python3", *verify, "player", "--run", st["run"], "join", "Sweeper"], check=False, capture_output=True)
    st = json.loads((s.out / "state.json").read_text())
    viewer = st["identity"]
    present = lambda: subprocess.run(["python3", *verify, "player", "--run", st["run"], "move", "0", "0"], check=False, capture_output=True)
    present()
    me = s.wait(lambda: next(iter(s.rows(f"SELECT id FROM character WHERE controller = 0x{viewer}")), None))["id"]
    ray = open_ray(s, int(known) + 8)
    (s.out / f"{s.name}-ray.json").write_text(json.dumps(ray) + "\n")
    walk_a, walk_b, fight_a, fight_b, talker, dying = s.people(6)
    set_law(s, "regard_cache_check", True)
    t0 = time.time()
    try:
        s.call("place_at", me, *ray[0])
        s.call("place_at", walk_a, *ray[int(known) - 4])
        s.call("place_at", walk_b, *ray[int(known) + 4])
        s.call("place_at", fight_a, *ray[6])
        s.call("place_at", fight_b, *ray[7])
        s.call("place_at", talker, *ray[3])
        s.call("place_at", dying, *ray[10])
        _sweep_face(s, ray[1])
        name = s.rows(f"SELECT name FROM character WHERE id = {talker}")[0]["name"]
        for k in range(6):
            present()
            near, far = ray[int(known) - 4], ray[int(known) + 4]
            s.graph(walk_a, {"seq": [{"do": {"skill": "goto", "target": {"at": list(far if k % 2 == 0 else near)}}}, {"wait": 60}]})
            s.graph(walk_b, {"seq": [{"do": {"skill": "goto", "target": {"at": list(near if k % 2 == 0 else far)}}}, {"wait": 60}]})
            if k == 0:
                s.graph(fight_a, {"first": [{"do": {"skill": "attack", "target": {"id": fight_b}}}, {"wait": 1}]})
                s.graph(fight_b, {"first": [{"do": {"skill": "attack", "target": {"id": fight_a}}}, {"wait": 1}]})
            if k == 1:
                subprocess.run(["python3", *verify, "player", "--run", st["run"], "act", json.dumps({"do": {"skill": "appraise", "target": {"id": fight_a}}})], check=False, capture_output=True)
                s.graph(talker, {"seq": [{"say": f"I am {name}."}, {"wait": 300}]})
            if k == 2:
                s.call("grant_know_how", me, "wound_tending")
            if k == 3:
                s.call("kill", dying, "verify sweep_kept")
                for f in (fight_a, fight_b):
                    s.graph(f, {"wait": 120})
            time.sleep(8)
    finally:
        set_law(s, "regard_cache_check", False, check=False)
        for who in (walk_a, walk_b, fight_a, fight_b, talker):
            s.graph(who, {"wait": 120})
        off_the_line(s, ray, [me, walk_a, walk_b, fight_a, fight_b, talker], dy=50)
    logs = s.command("logs", "-s", "local", s.db, "-n", "400000").stdout
    kept = [tuple(int(x) for x in m.groups()) for m in re.finditer(r"sweep kept: kept=(\d+) projected=(\d+) full=(\d+) compared=(\d+) differed=(\d+)", logs)]
    total = dict(zip(("kept", "projected", "full", "compared", "differed"), [sum(k[i] for k in kept) for i in range(5)]))
    errors = [l for l in logs.splitlines() if "sweep kept: #" in l][:10]
    told = s.rows(f"SELECT * FROM acquaintance WHERE observer = {me} AND known = {talker}")
    revealed = s.rows(f"SELECT * FROM chronicle WHERE kind = 'attack' AND a = {fight_a}")
    (s.out / f"{s.name}-sweep-kept.json").write_text(json.dumps({**total, "errors": errors, "told": told, "seconds": round(time.time() - t0)}, indent=1) + "\n")
    print(f"MEASURE sweep kept: {total}", flush=True)
    s.expect("the talker told the player its name mid-run", bool(told), told, fatal=False)
    s.expect("the pair fought in sight", bool(revealed), None, fatal=False)
    s.expect("rows were kept across sweeps (the kept path ran)", total["kept"] > 0 and total["projected"] > 0, total)
    s.expect("many rows were compared with fresh projections", total["compared"] >= 1000, total)
    s.expect("no row differed from a fresh projection", total["differed"] == 0 and not errors, errors)


SCENES["sweep_kept"] = sweep_kept


def battle_cheap(s):
    """The fighters' cheaper paths change nothing a fighter perceives or does (docs/BATTLE_SCALE.md,
    battle-cheap). A battle of 12 minded people on an open line, a campfire and a shelter among
    them and three dead lying there (remains), with each path's diagnostic law on: every move's
    check before it starts is also asked with the whole context (`check_ctx_check`), every alarm
    answer kept is also asked of the law (`alarm_cells_check`), and warmth is also worked out from
    a full copy (`warmth_check`). For 60 s of strikes, blocks, heals and refusals ("out of breath")
    each diagnostic counts how often it compared and how often the two differed. The case named
    asserts its path: compared many times, never differed (and, for the alarms, most answers
    kept)."""
    which = s.name
    line = clear_line(s)
    ppl = s.people(15)
    fighters, dead = ppl[:12], ppl[12:]
    for k, who in enumerate(fighters):
        s.call("place_at", who, line[2 + k % 6][0], line[2 + k % 6][1] + (k // 6) * 1.4)
    for k, who in enumerate(dead):
        s.call("place_at", who, line[3 + k][0], line[3 + k][1] + 2.6)
    s.call("place_structure", fighters[0], "campfire")
    s.call("place_structure", fighters[6], "shelter")
    for who in dead:
        s.call("kill", who, "verify-core battle_cheap: remains to lie among the fighters")
    for who in fighters:
        s.call("grant_know_how", who, "wound_tending")
        s.graph(who, {"first": [
            {"if": {"cond": {"health": {"below": 50}}, "then": {"do": {"skill": "heal", "target": "self"}}}},
            {"if": {"cond": {"threatened": True}, "then": {"do": {"skill": "dodge" if who % 2 == 0 else "block"}}}},
            {"do": {"skill": "strike", "target": {"nearest": "person"}}}]})
    for law in ("check_ctx_check", "alarm_cells_check", "warmth_check"):
        set_law(s, law, True)
    s.call("set_profile", True)
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    # The server log's own stamps (UTC) bound this case's `diag:` lines: earlier cases on the
    # same world left theirs.
    since = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
    try:
        time.sleep(60)
    finally:
        s.call("set_profile", False)
        for law in ("check_ctx_check", "alarm_cells_check", "warmth_check"):
            set_law(s, law, False)
    logs = "\n".join(l for l in s.command("logs", "-s", "local", s.db, "-n", "200000").stdout.splitlines() if l[:19] >= since and "diag:" in l)
    count = lambda key: sum(int(x) for x in re.findall(rf'"{re.escape(key)}":(\d+)', logs))
    uses = [u for u in s.rows("SELECT actor, skill, outcome, at_ms FROM skill_use") if u["at_ms"] >= t0 and u["actor"] in fighters]
    m = {k: count(k) for k in ("check_ctx:checked", "check_ctx:differed", "alarm:kept", "alarm:checked", "alarm:asked", "alarm:differed", "warmth:checked", "warmth:differed")}
    m["uses"] = len(uses)
    m["strikes_landed"] = sum(1 for u in uses if u["skill"] == "strike" and (u["outcome"] or "").startswith(("hit", "blocked", "killed")))
    m["out_of_breath"] = sum(1 for u in uses if "out of breath" in (u["outcome"] or ""))
    m["remains"] = len([r for r in s.rows("SELECT id, kind FROM structure") if r["kind"] == "remains"])
    (s.out / f"{s.name}-battle-cheap.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        s.expect("a battle went on: strikes landed, and some were refused for want of breath or tried again", m["strikes_landed"] >= 10, m)
        if which == "cheap_check_ctx":
            s.expect("every move's check on its plan's fields gave the whole context's answer", m["check_ctx:checked"] >= 100 and m["check_ctx:differed"] == 0, m)
        elif which == "cheap_alarms":
            s.expect("every kept alarm answer was the law's, and most answers were kept", m["alarm:checked"] == m["alarm:kept"] and m["alarm:kept"] > m["alarm:asked"] and m["alarm:differed"] == 0, m)
        elif which == "cheap_warmth":
            s.expect("warmth among remains, a fire and a shelter came out the same both ways", m["warmth:checked"] >= 100 and m["warmth:differed"] == 0 and m["remains"] >= 3, m)
    finally:
        for who in fighters:
            s.graph(who, {"wait": 300})
        off_the_line(s, line, fighters, dy=76)


SCENES["cheap_check_ctx"] = battle_cheap
SCENES["cheap_alarms"] = battle_cheap
SCENES["cheap_warmth"] = battle_cheap


def status_parts(s):
    """The body's statuses asked by their parts (`status_parts`, docs/STATUS_PARTS.md) are the whole
    `status_of`'s, for every status the shipped law has, and the `status_parts` law off asks the law
    whole again (the rollback). Eight minded fighters on an open line (strikes, dodges, blocks, heals:
    hurt, in combat, out of breath, recovering) and eight bodies beside them set by admin fixtures
    (`admin_set_vitals` for health; owner SQL for hunger and energy, as the verify-ui noon fixtures
    set the clock): starving, very hungry and exhausted, hungry and spent, peckish and tired, fed and
    hurt, well rested and badly hurt, barely alive; the world's clock moved to its night (owner SQL
    through `verify.py sql`, which records the epoch) and rain set (`set_weather`), so those out in it
    lose health: freezing, wasting. With `status_parts_check` on for 75 s every ask by the parts is
    also asked of the whole law with the whole body (`status_parts:checked`, `:differed`), and each
    status the compared asks gave is counted (`status_parts:has:<name>`). Then 25 s with
    `status_parts` off: no ask goes by the parts (`eval:status_parts_asked`) and the whole law
    answers (`eval:status_run`, `eval:status_memo`). Every law is put back."""
    import subprocess as sp
    line = clear_line(s)
    ppl = s.people(16)
    fighters, bodies = ppl[:8], ppl[8:]
    for k, who in enumerate(fighters):
        s.call("place_at", who, line[2 + k % 4][0], line[2 + k % 4][1] + (k // 4) * 1.4)
        s.call("grant_know_how", who, "wound_tending")
        s.graph(who, {"first": [
            {"if": {"cond": {"health": {"below": 50}}, "then": {"do": {"skill": "heal", "target": "self"}}}},
            {"if": {"cond": {"threatened": True}, "then": {"do": {"skill": "dodge" if who % 2 == 0 else "block"}}}},
            {"do": {"skill": "strike", "target": {"nearest": "person"}}}]})
    for k, who in enumerate(bodies):
        s.call("place_at", who, line[8 + k % 6][0], line[8 + k % 6][1] + 3.0 + (k // 6) * 1.4)
        s.graph(who, {"wait": 300})
    # (hunger, energy, health) of each body: every band of the three meters among them.
    fixtures = [(99, 60, None), (85, 5, None), (60, 0, None), (45, 20, None), (10, 40, 50), (30, 90, 25), (20, 70, 10), (70, 15, 70)]
    clock = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    for who, (hunger, energy, hp) in zip(bodies, fixtures):
        if hp is not None:
            s.call("admin_set_vitals", who, float(hp))
        s.command("sql", "-s", "local", s.db, f"UPDATE vitals SET hunger = {float(hunger)}, energy = {float(energy)}, at_ms = {clock()}, rate_key = 0 WHERE id = {who}")
    s.rows("SELECT * FROM vitals", "fixtures")
    # The world's night, now: its clock moved by owner SQL through the harness (which records the
    # epoch for cleanup), and rain.
    w = s.rows("SELECT epoch_ms, day_ms FROM world", "world-before")[0]
    now = clock()
    epoch = now - w["day_ms"] * 16 // 24
    verify = str(ROOT / ".agents/skills/verify/scripts/verify.py")
    r = sp.run(["python3", verify, "sql", "--run", s.out.name, f"UPDATE world SET epoch_ms = {epoch} WHERE id = 0"], capture_output=True, text=True)
    s.expect("the world's clock moved to its night", r.returncode == 0, r.stderr[-300:])
    s.call("set_weather", True, 600)
    for law in ("status_parts_check",):
        set_law(s, law, True)
    s.call("set_profile", True)
    windows = {}
    t0 = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
    try:
        time.sleep(75)
        t1 = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
        set_law(s, "status_parts_check", False)
        set_law(s, "status_parts", False)
        time.sleep(3)
        t2 = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
        time.sleep(25)
        t3 = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
    finally:
        s.call("set_profile", False)
        set_law(s, "status_parts_check", False)
        set_law(s, "status_parts", True)
        s.call("set_weather", False, 0)
    s.rows("SELECT * FROM vitals", "after")
    logs = s.command("logs", "-s", "local", s.db, "-n", "400000").stdout.splitlines()
    def window(a, b):
        text = "\n".join(l for l in logs if a <= l[:19] < b and "diag:" in l)
        keys = set(re.findall(r'"([^"]+)":\d+', text))
        return {k: sum(int(x) for x in re.findall(rf'"{re.escape(k)}":(\d+)', text)) for k in keys}
    check, whole = window(t0, t1), window(t2, t3)
    errors = [l for l in logs if t0 <= l[:19] and "status_parts of" in l][:10]
    has = {k.split(":", 2)[2]: n for k, n in check.items() if k.startswith("status_parts:has:")}
    g = lambda m, k: m.get(k, 0)
    m = {"check": {k: v for k, v in sorted(check.items()) if k.startswith(("status_parts", "eval:status", "alarm:"))},
         "whole": {k: v for k, v in sorted(whole.items()) if k.startswith(("status_parts", "eval:status", "alarm:"))},
         "has": has, "errors": errors, "windows": [t0, t1, t2, t3]}
    (s.out / f"{s.name}-status-parts.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps({"check": m["check"], "whole": m["whole"], "has": has}), flush=True)
    families = {
        "hunger": ("starving", "very_hungry", "hungry", "peckish", "fed", "not_hungry"),
        "energy": ("spent", "exhausted", "tired", "a_little_tired", "rested", "well_rested"),
        "health": ("barely_alive", "badly_hurt", "hurt", "a_little_hurt", "unhurt"),
        "cold": ("freezing",), "combat": ("in_combat",), "breath": ("out_of_breath",), "slowed": ("slowed",),
        "mending": ("wasting", "recovering")}
    try:
        s.expect("many asks by the parts were also asked of the whole law, and none differed",
                 g(check, "status_parts:checked") >= 500 and g(check, "status_parts:differed") == 0 and not errors,
                 {"checked": g(check, "status_parts:checked"), "differed": g(check, "status_parts:differed"), "errors": errors})
        s.expect("the compared asks gave a status of every part", all(any(has.get(n, 0) > 0 for n in names) for names in families.values()),
                 {f: [n for n in names if has.get(n, 0)] for f, names in families.items()})
        s.expect("every band of hunger, energy and health was compared, and both wasting and recovering",
                 all(has.get(n, 0) > 0 for names in families.values() for n in names), sorted(n for names in families.values() for n in names if not has.get(n, 0)))
        s.expect("kept parts answered most part asks", g(check, "eval:status_part_memo") > g(check, "eval:status_part_run") > 0, m["check"])
        s.expect("status_parts off: the law asked whole, nothing by the parts",
                 g(whole, "eval:status_calls") > 0 and g(whole, "eval:status_parts_asked") == 0 and g(whole, "eval:status_run") + g(whole, "eval:status_memo") == g(whole, "eval:status_calls"), m["whole"])
    finally:
        for who in ppl:
            s.graph(who, {"wait": 300})
        off_the_line(s, line, ppl, dy=80)


SCENES["status_parts"] = status_parts


def _sweep_face(s, pt):
    """Turn the run's player to face `pt` (needed on Cullet, where fov_on narrows sight off facing)."""
    st = json.loads((s.out / "state.json").read_text())
    verify = str(ROOT / ".agents/skills/verify/scripts/verify.py")
    subprocess.run(["python3", verify, "player", "--run", st["run"], "act",
                    json.dumps({"do": {"skill": "face", "target": {"at": list(pt)}}})],
                   check=False, capture_output=True)
    time.sleep(0.8)


def _sweep_player(s, name):
    """The run's player, joined and present, and its character id (as `sweep_kept`)."""
    st = json.loads((s.out / "state.json").read_text())
    verify = [str(ROOT / ".agents/skills/verify/scripts/verify.py")]
    subprocess.run(["python3", *verify, "player", "--run", st["run"], "join", name], check=False, capture_output=True)
    st = json.loads((s.out / "state.json").read_text())
    viewer = st["identity"]
    present = lambda: subprocess.run(["python3", *verify, "player", "--run", st["run"], "move", "0", "0"], check=False, capture_output=True)
    present()
    me = s.wait(lambda: next(iter(s.rows(f"SELECT id FROM character WHERE controller = 0x{viewer}")), None))["id"]
    return me, viewer, present


def _sweep_counts(s, since_line=0):
    """The `sweep kept` report lines of the world's log from line `since_line` on: totals, the
    instances that reported, and error lines naming a differing row."""
    lines = s.command("logs", "-s", "local", s.db, "-n", "400000").stdout.splitlines()
    kept = [m.groups() for m in (re.search(r"sweep kept: kept=(\d+) projected=(\d+) full=(\d+) compared=(\d+) differed=(\d+)(?: instance=(-?\d+))?", l) for l in lines[since_line:]) if m]
    total = dict(zip(("kept", "projected", "full", "compared", "differed"), [sum(int(k[i]) for k in kept) for i in range(5)]))
    instances = sorted({k[5] for k in kept if k[5]})
    errors = [l for l in lines[since_line:] if "sweep kept: #" in l][:10]
    return total, instances, errors, lines[since_line:]


def _http(path, body, token=None):
    url = os.environ.get("LIVING_STDB_URL", "http://127.0.0.1:3300").rstrip("/")
    req = urllib.request.Request(url + path, data=json.dumps(body).encode(), method="POST")
    req.add_header("Content-Type", "application/json")
    if token:
        req.add_header("Authorization", f"Bearer {token}")
    try:
        with urllib.request.urlopen(req, timeout=60) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()


def sweep_rollback(s):
    """Nothing the perception sweep keeps in module memory outlives a transaction that rolled back
    (docs/PERCEPTION.md, "Module memory and rollback"). SpacetimeDB 2.14.1 rolls back a failed
    reducer's rows and keeps its instance's memory when it returns an error, and replaces the
    instance when it traps. On a world whose law reads distance (Cullet), a player watches
    strangers on an open ray with `regard_cache_check` on, while the `memory_test` law makes one
    step fail after it has written: (1) every tick fails after its sweep while two strangers are
    moved across the 24 m cut (the sweeps that saw them cross roll back); (2) every tick panics
    after its sweep while they cross back (the instance is replaced); (3) `place_at` fails after
    moving a stranger across the cut; (4) `kill` fails after the death; (5) a newcomer's `join`
    fails after its sweep, then joins. After each, later sweeps compare every row with a fresh
    projection. Passes when each failure happened and was rolled back, the kept state was cleared
    after the failed ticks, a trap gave a new instance, and no row differed. A sweep that kept
    what a rolled-back tick saw (the guard on the committed tick removed) fails it. Needs a seed
    whose law reads distance (`--seed cullet`)."""
    src = s.rows("SELECT source FROM script")[0]["source"]
    known = law_number(src, "known_within") if "fn known_within()" in src else None
    s.expect("the world's perceived_of reads distance (a seed like Cullet's)", known is not None, None)
    near, far = int(known) - 4, int(known) + 4
    me, viewer, present = _sweep_player(s, "Rollback")
    ray = open_ray(s, far + 2)
    a, b, c, d = s.people(4)
    since = len(s.command("logs", "-s", "local", s.db, "-n", "400000").stdout.splitlines())
    body = lambda who: s.rows(f"SELECT x, y FROM body WHERE id = {who}")[0]
    alive = lambda who: s.rows(f"SELECT alive FROM character WHERE id = {who}")[0]["alive"]
    set_law(s, "regard_cache_check", True)
    done = {}
    try:
        s.call("place_at", me, *ray[0])
        s.call("place_at", a, *ray[near])
        s.call("place_at", b, *ray[far])
        s.call("place_at", c, *ray[6])
        s.call("place_at", d, *ray[3])
        _sweep_face(s, ray[1])
        present()
        time.sleep(3)
        # (1) Ticks fail after their sweep while a and b cross the cut.
        set_law(s, "memory_test", 1)
        time.sleep(0.4)
        s.call("place_at", a, *ray[far])
        s.call("place_at", b, *ray[near])
        time.sleep(1.5)
        set_law(s, "memory_test", 0)
        present()
        time.sleep(3)
        # (2) Ticks panic after their sweep while they cross back.
        set_law(s, "memory_test", 2)
        time.sleep(0.4)
        s.call("place_at", a, *ray[near])
        s.call("place_at", b, *ray[far])
        time.sleep(1.5)
        set_law(s, "memory_test", 0)
        present()
        time.sleep(4)
        # (3) place_at fails after moving a across the cut: it stays where it was.
        set_law(s, "memory_test", 3)
        before = body(a)
        r = s.call("place_at", a, *ray[far], check=False)
        after = body(a)
        done["place"] = r.returncode != 0 and abs(after["x"] - before["x"]) < 0.01 and abs(after["y"] - before["y"]) < 0.01
        set_law(s, "memory_test", 0)
        present()
        time.sleep(2)
        # (4) kill fails after the death: c lives.
        set_law(s, "memory_test", 4)
        r = s.call("kill", c, "verify sweep_rollback", check=False)
        done["kill"] = r.returncode != 0 and alive(c)
        set_law(s, "memory_test", 0)
        present()
        time.sleep(2)
        # (5) A newcomer's join fails after its sweep, then succeeds.
        token = json.loads(_http("/v1/identity", {})[1])["token"]
        set_law(s, "memory_test", 5)
        code1, _ = _http(f"/v1/database/{s.db}/call/join", ["Latecomer"], token)
        set_law(s, "memory_test", 0)
        code2, _ = _http(f"/v1/database/{s.db}/call/join", ["Latecomer"], token)
        done["join"] = code1 != 200 and code2 == 200
        present()
        time.sleep(3)
    finally:
        set_law(s, "memory_test", 0, check=False)
        set_law(s, "regard_cache_check", False, check=False)
        off_the_line(s, ray, [me, a, b, c, d], dy=54)
    total, instances, errors, lines = _sweep_counts(s, since)
    failed = {n: sum(f"memory_test {n}:" in l for l in lines) for n in (1, 2, 3, 4, 5)}
    cleared = sum("sweep kept: cleared at tick" in l for l in lines)
    (s.out / f"{s.name}-sweep-rollback.json").write_text(json.dumps({**total, "instances": instances, "failed": failed, "cleared": cleared, "done": done, "errors": errors}, indent=1) + "\n")
    print(f"MEASURE sweep rollback: {total}, failures {failed}, kept state cleared {cleared} times, instances {len(instances)}", flush=True)
    s.expect("(1) ticks failed after their sweep, and the kept state was cleared after them", failed[1] >= 3 and cleared >= 1, {"failed": failed, "cleared": cleared})
    s.expect("(2) ticks panicked after their sweep, and a new instance reported", failed[2] >= 1 and len(instances) >= 2, {"failed": failed, "instances": instances})
    s.expect("(3) place_at failed after moving, and the body did not move", done.get("place") and failed[3] >= 1, done)
    s.expect("(4) kill failed after the death, and the character lives", done.get("kill") and failed[4] >= 1, done)
    s.expect("(5) join failed after its sweep, then joined", done.get("join") and failed[5] >= 1, done)
    s.expect("many rows were compared with fresh projections", total["compared"] >= 500, total)
    s.expect("no row differed from a fresh projection", total["differed"] == 0 and not errors, errors)


SCENES["sweep_rollback"] = sweep_rollback


def sweep_marks(s):
    """A change made by a reducer outside the tick reaches a player's kept rows through committed
    data, not module memory (docs/PERCEPTION.md, "Module memory and rollback"): an introduction
    writes the hearer's `knowledge_epoch` row, which the sweep reads by primary key. On a world
    whose law reads distance (Cullet), with `regard_cache_check` on and the `memory_test` law at 6
    (the marks kept in module memory are dropped, as if the reducer had run in another instance),
    a held stranger 3 m from a player says its name to the player through `mind_say` (a reducer,
    not the tick). Passes when the player's row of the stranger carries the name within a second
    (five sweeps; one sweep is 200 ms), the stranger was a stranger before, and no row differed.
    A sweep that learnt of the introduction only from a mark in memory fails it: the row keeps "a
    stranger" until the next full re-projection, about 30 s later."""
    src = s.rows("SELECT source FROM script")[0]["source"]
    s.expect("the world's perceived_of reads distance (a seed like Cullet's)", "fn known_within()" in src, None)
    me, viewer, present = _sweep_player(s, "Marks")
    line = clear_line(s)
    (stranger,) = s.people(1)
    name = s.rows(f"SELECT name FROM character WHERE id = {stranger}")[0]["name"]
    since = len(s.command("logs", "-s", "local", s.db, "-n", "400000").stdout.splitlines())
    row = lambda: next(iter(s.http_rows(f"SELECT name, label FROM projected WHERE viewer = 0x{viewer} AND body = {stranger}")), {})
    set_law(s, "regard_cache_check", True)
    try:
        s.call("place_at", me, *line[0])
        s.call("place_at", stranger, *line[3])
        present()
        time.sleep(3)
        before = row()
        set_law(s, "memory_test", 6)
        time.sleep(0.5)
        now = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        t0 = time.monotonic()
        s.call("mind_say", stranger, f"I am {name}.", me, "", now, hf_decided(0))
        named_after = None
        while time.monotonic() - t0 < 5.0:
            if row().get("name") == name:
                named_after = round(time.monotonic() - t0, 2)
                break
            time.sleep(0.05)
        told = s.rows(f"SELECT * FROM acquaintance WHERE observer = {me} AND known = {stranger}")
        epoch = s.rows(f"SELECT * FROM knowledge_epoch WHERE id = {me}")
        time.sleep(1)
    finally:
        set_law(s, "memory_test", 0, check=False)
        set_law(s, "regard_cache_check", False, check=False)
        off_the_line(s, line, [me, stranger], dy=58)
    total, instances, errors, _ = _sweep_counts(s, since)
    (s.out / f"{s.name}-sweep-marks.json").write_text(json.dumps({"before": before, "named_after_s": named_after, "told": told, "epoch": epoch, **total, "errors": errors}, indent=1) + "\n")
    print(f"MEASURE sweep marks: named after {named_after} s, {total}", flush=True)
    s.expect("before: the stranger is a stranger to the player", before.get("label") == "a stranger" and not before.get("name"), before)
    s.expect("the introduction happened (an acquaintance row) and moved the player's knowledge_epoch row", bool(told) and bool(epoch), {"told": told, "epoch": epoch})
    s.expect("the player's row carries the name within a second, memory marks dropped", named_after is not None and named_after <= 1.0, {"named_after_s": named_after})
    s.expect("no row differed from a fresh projection", total["differed"] == 0 and not errors, errors)


SCENES["sweep_marks"] = sweep_marks


def admin_vitals(s):
    """`admin_set_vitals(id, hp)` (admin only): sets a living body's health, more than its maximum
    being its maximum, and chronicles each use as an `admin` line; a health of 0 or less, or a dead
    character, is refused and writes nothing. Trial timelines use it to start an arena's meetings at
    full health (docs/COMBAT_MIND.md §5.4); verify-client checks that no other identity may call it."""
    a = s.people(1)[0]
    hp = lambda label: s.rows(f"SELECT * FROM vitals WHERE id = {a}", label)[0]
    admin_lines = lambda label: [c for c in s.rows(f"SELECT * FROM chronicle WHERE a = {a}", label) if c["kind"] == "admin"]
    s.call("admin_set_vitals", a, 40.0)
    v = hp("vitals-40")
    s.expect("health set to 40", abs(v["hp"] - 40.0) < 0.5, v["hp"])
    s.call("admin_set_vitals", a, 1000.0)
    v = hp("vitals-max")
    s.expect("more than the maximum is the maximum", abs(v["hp"] - v["max_hp"]) < 0.01, [v["hp"], v["max_hp"]])
    lines = admin_lines("admin-lines")
    s.expect("each use is an admin chronicle line", len(lines) == 2 and "health 40 ->" not in lines[0]["text"] and "-> 40" in lines[0]["text"] and f"-> {v['max_hp']:.0f}" in lines[1]["text"], [c["text"] for c in lines])
    # (a negative value cannot be passed through the admin CLI, which reads "-5" as a flag)
    for bad in (0.0,):
        r = s.call("admin_set_vitals", a, bad, check=False)
        out = (r.stdout or "") + (r.stderr or "")
        s.expect(f"a health of {bad:g} is refused", r.returncode != 0 and "health must be above 0" in out, out[-200:])
    s.expect("a refused call writes nothing", len(admin_lines("admin-lines-after")) == 2 and abs(hp("vitals-after")["hp"] - v["max_hp"]) < 0.5)
    s.call("kill", a, "verify admin_vitals")
    r = s.call("admin_set_vitals", a, 50.0, check=False)
    out = (r.stdout or "") + (r.stderr or "")
    s.expect("a dead character is refused", r.returncode != 0 and "no living character" in out, out[-200:])


SCENES["admin_vitals"] = admin_vitals


def scene_lazy(s):
    """A body's scene worked out only as far as each reader asks (docs/BATTLE_SCALE.md,
    scene-lazy; the `scene_lazy` law) gives the answers of the whole scene. 12 fighters on an open
    line strike the nearest person, guard when threatened and heal when hurt, with
    `scene_lazy_check` on: every nearest pick and every creature looked up by id is also worked
    out from the whole scene, and a difference counted (`diag:` `scene_lazy:differed`). 40 s with
    sight all round, then 40 s with sight by facing (`fov_on`: the threat is seen only from in
    front, and the heard list counts), then 20 s with `scene_lazy` off: the whole scene is
    worked out at once again and the battle goes on."""
    line = clear_line(s)
    fighters = s.people(12)
    for k, who in enumerate(fighters):
        s.call("place_at", who, line[2 + k % 6][0], line[2 + k % 6][1] + (k // 6) * 1.4)
    for who in fighters:
        s.call("grant_know_how", who, "wound_tending")
        s.graph(who, {"first": [
            {"if": {"cond": {"health": {"below": 50}}, "then": {"do": {"skill": "heal", "target": "self"}}}},
            {"if": {"cond": {"threatened": True}, "then": {"do": {"skill": "dodge" if who % 2 == 0 else "block"}}}},
            {"do": {"skill": "strike", "target": {"nearest": "person"}}}]})
    # The world's own fov_on, else the shipped script's (off).
    fov0 = str(own_laws(s.rows).get("fov_on", "")).lower() == "true"

    def window(secs):
        # Counts gathered while profiling stopped are reported when it starts again, in the
        # first `diag:` line: the window counts from 2 s after it starts.
        s.call("set_profile", True)
        time.sleep(2)
        since = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        try:
            time.sleep(secs)
        finally:
            s.call("set_profile", False)
        logs = "\n".join(l for l in s.command("logs", "-s", "local", s.db, "-n", "200000").stdout.splitlines() if l[:19] >= since and "diag:" in l)
        count = lambda key: sum(int(x) for x in re.findall(rf'"{re.escape(key)}":(\d+)', logs))
        m = {k: count(k) for k in ("scene_lazy:checked", "scene_lazy:differed", "scene:first", "scene:by_id", "scene:all", "scene:sight_tests")}
        uses = [u for u in s.rows("SELECT actor, skill, outcome, at_ms FROM skill_use") if u["at_ms"] >= t0 and u["actor"] in fighters]
        m["strikes_landed"] = sum(1 for u in uses if u["skill"] == "strike" and (u["outcome"] or "").startswith(("hit", "blocked", "killed")))
        return m

    set_law(s, "scene_lazy_check", True)
    try:
        round_ = window(40)
        set_law(s, "fov_on", True)
        facing = window(40)
        set_law(s, "fov_on", fov0)
        set_law(s, "scene_lazy", False)
        off = window(20)
    finally:
        set_law(s, "scene_lazy", True)
        set_law(s, "scene_lazy_check", False)
        set_law(s, "fov_on", fov0)
    m = {"all_round": round_, "facing": facing, "off": off}
    (s.out / f"{s.name}-scene-lazy.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        for name, w in (("sight all round", round_), ("sight by facing", facing)):
            s.expect(f"{name}: a battle went on (strikes landed)", w["strikes_landed"] >= 5, w)
            s.expect(f"{name}: every lazy answer was the whole scene's (compared many times, none differed)", w["scene_lazy:checked"] >= 200 and w["scene_lazy:differed"] == 0, w)
        s.expect("by facing, creatures were looked up by id (the threat seen from in front)", facing["scene:by_id"] > 0, facing)
        s.expect("with scene_lazy off, no lazy answer, and the battle goes on", off["scene:first"] == 0 and off["scene:by_id"] == 0 and off["strikes_landed"] >= 2, off)
    finally:
        for who in fighters:
            s.graph(who, {"wait": 300})
        off_the_line(s, line, fighters, dy=78)


SCENES["scene_lazy"] = scene_lazy
SCENES["sex"] = body_sex

def diag_totals(s, t0):
    """The authority's `diag:` counts (`common::diag`) summed over the lines logged since `t0`."""
    logs = s.command("logs", "-s", "local", s.db, "-n", "200000").stdout
    total = {}
    for m in re.finditer(r"^(\S+)Z?\s.*diag: (\{.*\})\s*$", logs, re.M):
        try:
            at = time.mktime(time.strptime(m.group(1).rstrip("Z")[:19], "%Y-%m-%dT%H:%M:%S")) - time.timezone
        except ValueError:
            continue
        if at + 1 >= t0:
            for k, v in json.loads(m.group(2)).items():
                total[k] = total.get(k, 0) + v
    return total


def fast_diag(s):
    """The fast lane's profiling counters (`fast:*` in the `diag:` lines; docs/FAST_LANE.md, the
    battle run's plan). No mind service: the scene answers as the minds' controller does. Two
    victims struck over and over by two spearmen, under laws that make each counter fire:
    - in flight 1, rate 10: one victim's row is issued, the other's waits behind the cap
      (`cap_inflight`) and goes stale after 3 s (`stale`); an issued row nobody answers expires
      after two stale windows (`expired`); blows on a row already waiting or served are merged
      (`merged`); a struck line is a trigger (`trigger_struck`), each issue `issued`;
    - rate 0.2, in flight 5: waiting rows stop on an empty bucket (`cap_rate`);
    - answers: `mind_fast_done` (`kept`), `mind_patch` on an unchanged plan (`installed`) and after
      the plan changed (`refused`).
    Nothing is counted while profiling is off (a window after it shows no `fast:` keys)."""
    set_law(s, "fast_lane_on", True)
    set_law(s, "fast_lane_inflight", 1)
    set_law(s, "fast_lane_rate", 10)
    set_law(s, "fast_lane_stale_s", 3)
    set_law(s, "fast_lane_gap_s", 2)
    people = {c["id"] for c in s.rows("SELECT id, kind FROM character WHERE alive = true") if c["kind"] == "person"}
    line = open_line(s, length=16, avoid=[(b["x"], b["y"]) for b in s.rows("SELECT id, x, y FROM body") if b["id"] in people])
    a1, b1, a2, b2 = s.people(4)
    for a, b, at in ((a1, b1, line[3]), (a2, b2, line[11])):
        s.call("place_at", a, at[0], at[1])
        s.call("place_at", b, at[0] + 1.2, at[1])
        s.call("grant_items", b, "spear", 1)
        s.call("admin_set_vitals", a, 1000.0)
    time.sleep(1.0)
    row = lambda a: (s.rows(f"SELECT * FROM fast_ask WHERE actor = {a}") or [None])[0]

    def issued_after(a, after, seconds=20):
        end = time.monotonic() + seconds
        while time.monotonic() < end:
            r = row(a)
            if r and r["issued_ms"] and r["issued_ms"] > after:
                return r
            time.sleep(0.1)
        return None

    def topped(seconds):
        """Wait, keeping both victims alive under the blows (an admin set, not care)."""
        end = time.monotonic() + seconds
        while True:
            for a in (a1, a2):
                s.call("admin_set_vitals", a, 1000.0, check=False)
            if time.monotonic() >= end:
                return
            time.sleep(min(4.0, max(0.0, end - time.monotonic())))

    t0 = time.time()
    s.call("set_profile", True)
    try:
        for a, b in ((a1, b1), (a2, b2)):
            s.graph(a, {"wait": 300})
            s.graph(b, {"first": [{"do": {"skill": "strike", "target": {"id": a}}}, {"wait": 2.0}]})
        topped(18)
        set_law(s, "fast_lane_rate", 0.2)
        set_law(s, "fast_lane_inflight", 5)
        topped(10)
        set_law(s, "fast_lane_rate", 10)
        set_law(s, "fast_lane_stale_s", 600)
        # The answers, as a mind would give them.
        topped(0)
        r = issued_after(a1, 0)
        kept = s.call("mind_fast_done", a1, r["issued_ms"], {**THOUGHT, "kind": "fast", "summary": "kept: verify"}, check=False) if r else None
        r2 = issued_after(a1, r["issued_ms"] if r else 0)
        patch = {"first": [{"if": {"cond": {"threatened": True}, "then": {"do": "dodge"}}}, {"wait": 0.5}]}
        installed = s.call("mind_patch", a1, "combat", json.dumps(patch), r2["issued_ms"], {**THOUGHT, "kind": "fast", "summary": "verify patch"}, check=False) if r2 else None
        topped(0)
        r3 = issued_after(a1, r2["issued_ms"] if r2 else 0)
        if r3:
            s.call("mind_install", a1, json.dumps({"wait": 300}), "verify changed plan", "", 0, 0, THOUGHT)
            refused = s.call("mind_patch", a1, "combat", json.dumps(patch), r3["issued_ms"], {**THOUGHT, "kind": "fast", "summary": "verify patch"}, check=False)
        else:
            refused = None
        time.sleep(2.5)
    finally:
        for b in (b1, b2):
            s.graph(b, {"wait": 60})
        s.call("set_profile", False)
        for name, v in (("fast_lane_inflight", 4), ("fast_lane_rate", 2), ("fast_lane_stale_s", 8), ("fast_lane_gap_s", 6)):
            set_law(s, name, v)
    total = diag_totals(s, t0)
    fast = {k: v for k, v in total.items() if k.startswith("fast:")}
    (s.out / f"{s.name}-fast-diag.json").write_text(json.dumps({"fast": fast, "answers": {"kept": bool(kept and kept.returncode == 0), "installed": bool(installed and installed.returncode == 0), "refused": bool(refused and refused.returncode == 0)}}, indent=1) + "\n")
    s.expect("blows taken are counted as triggers", fast.get("fast:trigger_struck", 0) > 0, fast)
    s.expect("blows on a row already waiting or served are merged", fast.get("fast:merged", 0) > 0, fast)
    s.expect("rows are issued and counted", fast.get("fast:issued", 0) >= 3, fast)
    s.expect("with one in flight, the other victim waits behind the cap", fast.get("fast:cap_inflight", 0) > 0, fast)
    s.expect("a row left waiting past the stale window is dropped and counted", fast.get("fast:stale", 0) > 0, fast)
    s.expect("an issued row nobody answers expires and is counted", fast.get("fast:expired", 0) > 0, fast)
    s.expect("at 0.2 a second, waiting rows stop on an empty bucket", fast.get("fast:cap_rate", 0) > 0, fast)
    s.expect("an answer with no change is counted as kept", fast.get("fast:kept", 0) >= 1, fast)
    s.expect("a patch on an unchanged plan is counted as installed", fast.get("fast:installed", 0) >= 1, fast)
    s.expect("a patch after the plan changed is counted as refused", fast.get("fast:refused", 0) >= 1, fast)
    topped(3)
    t1 = time.time()
    s.graph(b1, {"first": [{"do": {"skill": "strike", "target": {"id": a1}}}, {"wait": 2.0}]})
    time.sleep(5)
    s.graph(b1, {"wait": 60})
    after = {k: v for k, v in diag_totals(s, t1).items() if k.startswith("fast:")}
    s.expect("nothing is counted while profiling is off", not after, after)
    set_law(s, "fast_lane_on", False)
    for a, b in ((a1, b1), (a2, b2)):
        s.graph(a, {"wait": 60})
    off_the_line(s, line, [a1, b1, a2, b2], dy=62)


SCENES["fast_diag"] = fast_diag


def diag_window(s, secs, keys):
    """Profile for `secs` and sum the `diag:` counts of `keys` logged in that time. Counts
    gathered while profiling was off are reported when it starts again, in the first `diag:`
    line: the window counts from 2 s after it starts. Returns (counts, clock ms at the start)."""
    s.call("set_profile", True)
    time.sleep(2)
    since = datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%S")
    t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    try:
        time.sleep(secs)
    finally:
        s.call("set_profile", False)
    logs = "\n".join(l for l in s.command("logs", "-s", "local", s.db, "-n", "200000").stdout.splitlines() if l[:19] >= since and "diag:" in l)
    errors = [l for l in s.command("logs", "-s", "local", s.db, "-n", "200000").stdout.splitlines() if l[:19] >= since and "differs from" in l]
    count = lambda key: sum(int(x) for x in re.findall(rf'"{re.escape(key)}":(\d+)', logs))
    m = {k: count(k) for k in keys}
    m["differs_logged"] = len(errors)
    if errors:
        with (s.out / f"{s.name}-differs.txt").open("a") as f:
            f.write("\n".join(errors) + "\n")
    return m, t0


def chronicle_recent(s):
    """The chronicle's repeat check read from its newest entries (docs/BATTLE_SCALE.md,
    battle-exact-2 E; the `chronicle_recent` law) finds the newest 40 entries of the last two
    minutes that reading all of them finds. 12 people on an open line each say six lines in turn,
    over and over (a line said again within two minutes and among the newest 40 is one entry
    with a count, "(×n)"), with `chronicle_recent_check` on: each check also reads the whole two
    minutes and compares (`diag:` `chronicle_recent:differed`). Both of its reads are used: the
    newest rows when they hold 40, the whole window when they do not. 60 s, then 30 s with
    `chronicle_recent` off: every row of the two minutes is read again and lines are still
    written and counted."""
    line = clear_line(s)
    talkers = s.people(16)
    for k, who in enumerate(talkers):
        s.call("place_at", who, line[2 + k % 8][0], line[2 + k % 8][1] + (k // 8) * 1.4)
    import threading, concurrent.futures
    stop = threading.Event()

    def talk():
        # A say node speaks at most once per 45 s; an install clears its mark, so each talker's
        # line is installed again every 2 s, one of two in turn.
        n = 0
        with concurrent.futures.ThreadPoolExecutor(max_workers=8) as pool:
            while not stop.is_set():
                t = time.time()
                list(pool.map(lambda kw: s.call("set_behavior", kw[1], json.dumps({"seq": [{"say": f"{'Ho' if (n + kw[0]) % 2 else 'Hey'} {kw[0]}."}, {"wait": 300}]}), check=False), enumerate(talkers)))
                n += 1
                time.sleep(max(0.0, 2.0 - (time.time() - t)))

    keys = ("chronicle_recent:checked", "chronicle_recent:differed", "chronicle_recent:narrow", "chronicle_recent:whole")
    set_law(s, "chronicle_recent_check", True)
    talking = threading.Thread(target=talk, daemon=True)
    talking.start()
    try:
        on, t_on = diag_window(s, 60, keys)
        set_law(s, "chronicle_recent", False)
        off, t_off = diag_window(s, 30, keys)
    finally:
        stop.set()
        talking.join()
        set_law(s, "chronicle_recent", True)
        set_law(s, "chronicle_recent_check", False)
        for who in talkers:
            s.graph(who, {"wait": 300})
    # A repeat moves its entry to when it was last said, so entries are counted at the end: all
    # the talkers' entries, those with a count, and the last said while the law was off.
    rows = [r for r in s.rows("SELECT id, at_ms, kind, a, text FROM chronicle WHERE kind = 'speech'", "speech") if r["a"] in talkers]
    on["rows"] = len(rows)
    on["counted"] = sum(1 for r in rows if " (×" in r["text"])
    off["said_while_off"] = sum(1 for r in rows if r["at_ms"] >= t_off)
    m = {"on": on, "off": off}
    (s.out / f"{s.name}-chronicle-recent.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        s.expect("lines were written and repeats counted into one entry", on["rows"] >= 20 and on["counted"] >= 3, on)
        s.expect("every newest-first read was the whole read's (compared many times, none differed)", on["chronicle_recent:checked"] >= 60 and on["chronicle_recent:differed"] == 0 and on["differs_logged"] == 0, on)
        s.expect("both reads were used: the newest rows, and the whole window when they held fewer than 40", on["chronicle_recent:narrow"] > 0 and on["chronicle_recent:whole"] > 0, on)
        s.expect("with chronicle_recent off, the whole two minutes are read and lines still written", off["chronicle_recent:narrow"] == 0 and off["chronicle_recent:whole"] == 0 and off["chronicle_recent:checked"] == 0 and off["said_while_off"] >= 5, off)
    finally:
        off_the_line(s, line, talkers, dy=84)


SCENES["chronicle_recent"] = chronicle_recent


def notice_inplace(s):
    """Noticing read in place (docs/BATTLE_SCALE.md, battle-exact-2 C1; the `notice_inplace`
    law) marks and asks about the same structures, in the same order, as the full list does, and
    says the same lines. 8 people walk back and forth along an open line among structures, while
    a builder puts up a new one every 3 s beside them, with `notice_inplace_check` on: each look
    also splits the structures in sight from the full list and compares (`diag:`
    `notice_inplace:differed`). 45 s, then 20 s with `notice_inplace` off: the full list is built
    at every look, and new structures are still noticed."""
    line = clear_line(s)
    lookers = s.people(8)
    builder = s.people(1)[0]
    west, east = line[1], line[-2]
    for k, who in enumerate(lookers):
        s.call("place_at", who, line[2 + k][0], line[2 + k][1] + 1.0)
        a, b = (west, east) if k % 2 == 0 else (east, west)
        s.graph(who, {"seq": [{"do": {"skill": "goto", "target": {"at": list(a)}}}, {"wait": 0.5}, {"do": {"skill": "goto", "target": {"at": list(b)}}}, {"wait": 0.5}]})
    s.graph(builder, {"wait": 300})
    kinds = ["shelter", "storage"]
    placed = []

    def build(n, t_end, near=False):
        # Use a separate strip for the second window so its structures are within sight and
        # more than 1.5 tiles from the first window's structures of the same kind and owner.
        k = 0
        while time.time() < t_end and k < n:
            x = line[k % len(line)][0]
            y = line[0][1] + ((-1.5 if k % 2 == 0 else 3.5) if near else (-4.0 if k % 2 == 0 else 6.0))
            s.call("place_at", builder, x, y, check=False)
            if s.call("place_structure", builder, kinds[k % 2], check=False).returncode == 0:
                placed.append((x, y))
            k += 1
            time.sleep(3)

    keys = ("notice_inplace:checked", "notice_inplace:differed", "notice_inplace:listed", "noticed")
    set_law(s, "notice_inplace_check", True)
    import threading
    try:
        t = threading.Thread(target=build, args=(14, time.time() + 47))
        t.start()
        on, t_on = diag_window(s, 45, keys)
        t.join()
        set_law(s, "notice_inplace", False)
        t = threading.Thread(target=build, args=(6, time.time() + 22), kwargs={"near": True})
        t.start()
        off, t_off = diag_window(s, 20, keys)
        t.join()
    finally:
        set_law(s, "notice_inplace", True)
        set_law(s, "notice_inplace_check", False)
        for who in lookers:
            s.graph(who, {"wait": 300})
    seen = [e for e in s.rows("SELECT observer, at_ms, text FROM experience WHERE kind = 'saw'", "noticed") if e["observer"] in lookers and e["text"].startswith("You notice a")]
    on["lines"] = sum(1 for e in seen if t_on <= e["at_ms"] < t_off)
    off["lines"] = sum(1 for e in seen if e["at_ms"] >= t_off)
    on["placed"] = len(placed)
    m = {"on": on, "off": off}
    (s.out / f"{s.name}-notice-inplace.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        s.expect("structures were put up in view and noticed", on["placed"] >= 5 and on["lines"] >= 5, on)
        s.expect("every in-place look was the full list's (compared many times, none differed)", on["notice_inplace:checked"] >= 100 and on["notice_inplace:differed"] == 0 and on["differs_logged"] == 0, on)
        s.expect("the full list was built only for looks that found something new", 0 < on["notice_inplace:listed"] < on["notice_inplace:checked"], on)
        s.expect("with notice_inplace off, no in-place look, and new structures are still noticed", off["notice_inplace:checked"] == 0 and off["notice_inplace:listed"] == 0 and off["lines"] >= 1, off)
    finally:
        off_the_line(s, line, lookers + [builder], dy=90)


SCENES["notice_inplace"] = notice_inplace


def notice_delta(s):
    """A look checks only what is new since the last look (docs/BATTLE_SCALE.md, C2; the
    `notice_delta` law): structures in sight at the character's last look within 45 s (its
    `last_look` row) are passed over, and each one passed over is already familiar. 8 people walk
    back and forth along an open line among structures and four people's remains, while a builder
    puts up a new one every 3 s; one walker is taken 120 m away for 50 s and brought back: what it
    sees again is outside its last look's disc and checked again. (A look comes about once a
    second, so a last look older than 45 s, checked whole, is a first look or one after a gap.) `notice_delta_check` on: every structure passed over is
    checked to have its `familiar` row (`diag:` `notice_delta:differed`). 50 s, then 20 s with
    `notice_delta` off: every structure in sight is checked again and new ones still noticed."""
    line = clear_line(s)
    lookers = s.people(8)
    builder = s.people(1)[0]
    dead = s.people(4)
    west, east = line[1], line[-2]
    for k, who in enumerate(dead):
        s.call("place_at", who, line[3 + 3 * k][0], line[0][1] - 2.0)
        s.call("kill", who, "scene: notice_delta remains", check=False)
    for k, who in enumerate(lookers):
        s.call("place_at", who, line[2 + k][0], line[2 + k][1] + 1.0)
        a, b = (west, east) if k % 2 == 0 else (east, west)
        s.graph(who, {"seq": [{"do": {"skill": "goto", "target": {"at": list(a)}}}, {"wait": 0.5}, {"do": {"skill": "goto", "target": {"at": list(b)}}}, {"wait": 0.5}]})
    s.graph(builder, {"wait": 300})
    kinds = ["shelter", "storage"]
    placed = []

    def build(n, t_end, k=0, near=False):
        # Each spot once (a tile beside a familiar one of its kind and owner is part of it); the
        # second window's spots between the first's and the line.
        n += k
        while time.time() < t_end and k < n:
            x = line[k % len(line)][0]
            y = line[0][1] + ((-2.5 if k % 2 == 0 else 3.5) if near else (-5.0 if k % 2 == 0 else 6.0))
            s.call("place_at", builder, x, y, check=False)
            if s.call("place_structure", builder, kinds[k % 2], check=False).returncode == 0:
                placed.append((x, y))
            k += 1
            time.sleep(3)

    away = lookers[0]

    def wander_off():
        # Away past the last look's 45 s, then back among it all.
        time.sleep(5)
        s.call("place_at", away, line[0][0] + 120, line[0][1] + 40, check=False)
        time.sleep(50)
        s.call("place_at", away, line[4][0], line[4][1] + 1.0, check=False)

    keys = ("notice_delta:incremental", "notice_delta:whole", "notice_delta:passed", "notice_delta:checked", "notice_delta:differed", "noticed")
    set_law(s, "notice_delta_check", True)
    import threading
    try:
        threads = [threading.Thread(target=build, args=(16, time.time() + 52)), threading.Thread(target=wander_off)]
        for t in threads:
            t.start()
        on, t_on = diag_window(s, 50, keys)
        for t in threads:
            t.join()
        set_law(s, "notice_delta", False)
        t = threading.Thread(target=build, args=(6, time.time() + 22, 0, True))
        t.start()
        off, t_off = diag_window(s, 20, keys)
        t.join()
    finally:
        set_law(s, "notice_delta", True)
        set_law(s, "notice_delta_check", False)
        for who in lookers:
            s.graph(who, {"wait": 300})
    seen = [e for e in s.rows("SELECT observer, at_ms, text FROM experience WHERE kind = 'saw'", "noticed") if e["observer"] in lookers and e["text"].startswith("You notice")]
    on["lines"] = sum(1 for e in seen if t_on <= e["at_ms"] < t_off)
    on["remains_lines"] = sum(1 for e in seen if "remains" in e["text"])
    off["lines"] = sum(1 for e in seen if e["at_ms"] >= t_off)
    on["placed"] = len(placed)
    looks = {r["id"]: r for r in s.rows("SELECT * FROM last_look", "last-look")}
    on["last_look_rows"] = sum(1 for x in lookers if x in looks)
    m = {"on": on, "off": off}
    (s.out / f"{s.name}-notice-delta.json").write_text(json.dumps(m, indent=1) + "\n")
    print("MEASURE", json.dumps(m), flush=True)
    try:
        s.expect("structures were put up in view, the remains noticed, and new ones told", on["placed"] >= 5 and on["lines"] >= 5 and on["remains_lines"] >= 1, on)
        s.expect("looks were incremental, and passed over structures looked at already", on["notice_delta:incremental"] > 100 and on["notice_delta:passed"] > on["notice_delta:incremental"], on)
        s.expect("every structure passed over was already familiar (checked many times, none was not)", on["notice_delta:checked"] >= 1000 and on["notice_delta:differed"] == 0 and on["differs_logged"] == 0, on)
        s.expect("each walker's last look is a row", on["last_look_rows"] == len(lookers), on)
        s.expect("with notice_delta off, no look passes anything over, and new structures are still noticed", off["notice_delta:incremental"] == 0 and off["notice_delta:passed"] == 0 and off["lines"] >= 1, off)
    finally:
        off_the_line(s, line, lookers + [builder], dy=96)


SCENES["notice_delta"] = notice_delta


def stage_seen_remains(s, observers, dead, line):
    """Introduce the first two people, then leave the bodies together before observers arrive."""
    at = line[5]
    away = (at[0], at[1] + 45)
    names = {row["id"]: row["name"] for row in s.rows("SELECT id, name FROM character")}
    for i, who in enumerate(observers):
        s.call("place_at", who, at[0] - 1 + i, at[1])
    for i, who in enumerate(dead[:2]):
        s.call("place_at", who, at[0] + 2 + i, at[1])
        s.call("mind_say", who, f"I am {names[who]}.", 0, "", 0, FS_TALK)
        for observer in observers:
            s.wait(lambda: s.rows(f"SELECT id FROM acquaintance WHERE observer = {observer} AND known = {who}"), 8)
    for who in observers:
        s.call("place_at", who, *away)
    for i, who in enumerate(dead):
        x = at[0] + (1 + i % 5)
        y = at[1] + (i // 5 % 3 - 1)
        s.call("place_at", who, x, y)
        s.call("kill", who, "seen remains fixture")
    return at, away, [names[who] for who in dead[:2]]


def seen_remains(s):
    if (s.out / "seen-remains-field.json").exists():
        raise RuntimeError("use a fresh world for the seen remains fixture")
    line = clear_line(s)
    observer, legacy, builder, extra, *dead = s.people(24)
    for who in (observer, legacy, builder, extra, *dead):
        s.graph(who, {"wait": 300})
    for who in (builder, extra):
        s.call("place_at", who, line[-1][0], line[-1][1] + 45)
    at, away, names = stage_seen_remains(s, (observer, legacy), dead, line)
    bodies = [r for r in s.rows("SELECT * FROM structure WHERE kind = 'remains'", "field")
              if r["owner"] in dead]
    (s.out / "seen-remains-field.json").write_text(json.dumps(bodies, indent=2))
    s.expect("field has 20 individual bodies", len(bodies) == 20, bodies)

    def lines(actor, label):
        return [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {actor} AND kind = 'saw'", label)
                if r["text"].startswith("You notice")]

    def remains(actor, label):
        return [r for r in lines(actor, label) if "remains" in r["text"]]

    def first(actor, label):
        s.call("place_at", actor, *at)
        got = s.wait(lambda: (rows if len(rows := remains(actor, label)) >= 3 else None), 15)
        folded = [r for r in got if r["text"].startswith("You notice the remains of 18 strangers around you, the nearest ")]
        s.expect(label + " has two named lines and one exact counted line",
                 len(got) == 3 and len(folded) == 1 and
                 all(any(name in r["text"] and r["subject"] for r in got) for name in names), got)
        s.expect(label + " counted experience has no person id and lies on a body",
                 folded[0]["subject"] == folded[0]["object"] == 0 and abs(folded[0]["salience"] - 0.8) < 0.001
                 and any((r["x"], r["y"]) == (folded[0]["x"], folded[0]["y"]) for r in bodies), folded)
        return got

    def legacy_rows(actor):
        return [r for r in s.rows(f"SELECT thing FROM familiar WHERE actor = {actor}", "legacy-familiar")
                if r["thing"] in {3 << 40 | body["id"] for body in bodies}]

    def blocks(actor):
        return s.rows(f"SELECT * FROM seen_structures WHERE actor = {actor}", "seen-blocks")

    set_law(s, "seen_ranges_check", True)
    set_law(s, "notice_delta_check", True)
    s.call("set_profile", True)
    stamp = time.time()
    try:
        got = first(observer, "ranges-on")
        s.expect("diagnostic keeps the corresponding legacy rows", len(legacy_rows(observer)) == 20)
        s.expect("ranges are stored in at most two block rows here", 1 <= len(blocks(observer)) <= 2)
        s.call("place_at", observer, *away)
        time.sleep(3)
        s.call("place_at", observer, *at)
        time.sleep(3)
        s.expect("return to the field does not repeat any remains line", remains(observer, "returned") == got)
        diagnostics = diag_totals(s, stamp)
        s.expect("ranges and C2 comparisons ran with no differences",
                 diagnostics.get("seen_ranges:checked", 0) >= 20 and
                 diagnostics.get("notice_delta:checked", 0) >= 20 and
                 diagnostics.get("seen_ranges:differed", 0) == diagnostics.get("notice_delta:differed", 0) == 0,
                 diagnostics)
    finally:
        s.call("set_profile", False)
        set_law(s, "notice_delta_check", False)
        set_law(s, "seen_ranges_check", False)

    s.call("place_at", observer, *away)
    set_law(s, "seen_ranges", False)
    first(legacy, "ranges-off")
    s.expect("law off records each field body in familiarity", len(legacy_rows(legacy)) == 20)
    set_law(s, "seen_ranges", True)
    s.wait(lambda: not legacy_rows(legacy), 15)
    s.expect("migration drained the rows and did not repeat the lines",
             1 <= len(blocks(legacy)) <= 2 and len(remains(legacy, "migrated-remains")) == 3)
    s.call("place_at", legacy, *away)

    s.call("place_at", observer, *at)
    s.call("place_at", extra, at[0] + 2, at[1] - 1)
    s.call("kill", extra, "one new body")
    fresh = s.wait(lambda: [r for r in remains(observer, "one-new") if r["subject"] == extra], 12)
    s.expect("one new body gets its own line", len(fresh) == 1 and fresh[0]["text"].startswith("You notice a remains"), fresh)
    s.call("place_at", builder, at[0] + 3, at[1] + 1)
    s.call("place_structure", builder, "shelter")
    fresh = s.wait(lambda: [r for r in lines(observer, "shelter") if r["text"].startswith("You notice a shelter")], 12)
    s.expect("the new shelter is noticed once", len(fresh) == 1, fresh)
    s.call("kill", observer, "seen ranges death cleanup")
    s.expect("death deletes the observer's block rows", not blocks(observer))


SCENES["seen_remains"] = seen_remains


def seen_remains_gaze(s):
    """Seen ranges and the counted remains line under Cullet's shipped cover and gaze laws
    (`--seed cullet`, by day). Structures are taken within the observer's sight radius, which the
    gaze band scales (Near 0.6, Middle 1.0 of 48 m by day); cover traces only people. An observer
    in Near is told one counted line for the strangers' bodies within Near. Middle brings the
    outer bodies within reach: one more counted line, counting only those. Going back to Near and
    to Middle again, and then to Far, repeats nothing."""
    law = s.rows("SELECT * FROM cover_law")
    s.expect("Cullet's cover law is on", bool(law) and law[0]["cover_sight_on"], law)
    hour, day = world_hour(s)
    if not 7.5 <= hour < 18.5:
        wait_s = ((7.5 - hour) % 24) / 24 * day / 1000
        print(f"waiting {wait_s:.0f} s for daylight (hour {hour:.1f})", flush=True)
        time.sleep(wait_s + 5)
    observer, *dead = s.people(12)
    for who in (observer, *dead):
        s.graph(who, {"wait": 600})
    centre = clear_line(s)[0]
    walk = walkable(s)
    # Somewhere walkable well beyond Far (62 m by day) while the bodies are staged.
    away = next(spot for step in range(72) for reach in (110, 90, 75)
                if walk(int((spot := (centre[0] + reach * math.cos(step * math.pi / 36),
                                      centre[1] + reach * math.sin(step * math.pi / 36)))[0]), int(spot[1])))
    s.call("place_at", observer, *away)
    s.act(observer, {"do": "gaze", "band": "near"})
    s.wait(lambda: s.rows(f"SELECT * FROM attention WHERE id = {observer} AND band = 2"), 10)
    picked = []
    for i, who in enumerate(dead):
        reach = 14 if i % 2 == 0 else 38
        # Around the ring from this body's own angle, the first walkable tile clear of the others
        # (Cullet's streets leave gaps between houses).
        for step in range(72):
            angle = i * 2 * math.pi / len(dead) + step * math.pi / 36
            spot = (centre[0] + reach * math.cos(angle), centre[1] + reach * math.sin(angle))
            if walk(int(spot[0]), int(spot[1])) and all(math.dist(spot, q) > 2 for q in picked):
                break
        else:
            raise RuntimeError(f"no walkable tile {reach} m from {centre}")
        picked.append(spot)
        s.call("place_at", who, *spot)
        s.call("kill", who, "seen remains gaze fixture")
    s.call("place_at", observer, *centre)
    at = s.rows(f"SELECT x, y FROM body WHERE id = {observer}")[0]
    at = (at["x"], at["y"])
    bodies = [r for r in s.rows("SELECT * FROM structure WHERE kind = 'remains'", "field") if r["owner"] in dead]
    dist = {r["id"]: math.dist(at, (r["x"], r["y"])) for r in bodies}
    near_r, middle_r = 48 * 0.6, 48.0
    inner = [i for i, d in dist.items() if d <= near_r]
    outer = [i for i, d in dist.items() if near_r < d <= middle_r]
    s.expect("field of 11 bodies, none within 2 m of a band edge, split between Near and Middle",
             len(bodies) == 11 and inner and outer and len(inner) + len(outer) == 11 and
             all(abs(d - near_r) > 2 and abs(d - middle_r) > 2 for d in dist.values()),
             {"at": at, "dist": dist})

    def remains(label):
        return [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {observer} AND kind = 'saw'", label)
                if r["text"].startswith("You notice") and "remains" in r["text"]]

    def counted(n):
        return f"You notice the remains of {n} strangers around you, the nearest "

    got = s.wait(lambda: remains("near"), 15)
    time.sleep(3)
    got = remains("near")
    s.expect(f"Near: one counted line for the {len(inner)} bodies within {near_r:.1f} m",
             len(got) == 1 and got[0]["text"].startswith(counted(len(inner))), got)
    s.act(observer, {"do": "gaze", "band": "middle"})
    s.wait(lambda: s.rows(f"SELECT * FROM attention WHERE id = {observer} AND band = 0"), 10)
    s.wait(lambda: len(remains("middle")) >= 2, 15)
    time.sleep(3)
    got = remains("middle")
    s.expect(f"Middle: one more counted line, for only the {len(outer)} bodies it brought within reach",
             len(got) == 2 and got[1]["text"].startswith(counted(len(outer))), got)
    for band, code in (("near", 2), ("middle", 0), ("far", 1)):
        time.sleep(1)
        s.act(observer, {"do": "gaze", "band": band})
        s.wait(lambda: s.rows(f"SELECT * FROM attention WHERE id = {observer} AND band = {code}"), 10)
        time.sleep(3)
    s.expect("Near, Middle and Far again repeat no remains line", remains("again") == got, remains("again"))
    ranges = [r["ranges"] for r in s.rows(f"SELECT * FROM seen_structures WHERE actor = {observer}", "seen-blocks")]
    pairs = [(rs[k], rs[k + 1]) for rs in ranges for k in range(0, len(rs), 2)]
    s.expect("the observer's ranges hold every field body",
             all(any(a <= id <= b for a, b in pairs) for id in dist), {"ranges": ranges, "bodies": sorted(dist)})
    s.call("place_at", observer, *away)


SCENES["seen_remains_gaze"] = seen_remains_gaze


def deliberate_activity(s, actor):
    rows = s.http_rows(f"SELECT skill, node, started_ms, target FROM activity WHERE id = {actor}")
    return (rows or [None])[0]


def is_deliberate_walk(activity, point):
    return (activity is not None and activity["skill"] == "goto" and activity["node"] == 65534
            and activity["target"] == [4, 0, *point])


def act_experiences(s, actor):
    return s.http_rows(f"SELECT id, kind, text, at_ms FROM experience WHERE observer = {actor}")


def act_replace(s):
    """A mind's act under way and the next one it decides (docs/INPUT_LATENCY.md, "Mind acts
    replace"; features/acts.md). With `mind_act_replaces` off (the control; on as shipped since
    2026-11-22) the next waits in
    `act_queue` for the walk under way to end. On, it replaces the walk as a player's command does
    (`acts::submit_player`): the walk is broken off with no outcome told, what waited is dropped,
    and the new act starts in the same transaction. A gaze change alone, or an act that cannot be
    read, replaces nothing. The law is set back to its shipped value (on) at the end."""
    a, = s.people(1)
    line = open_line(s, 30)
    start, far, back = line[0], line[-1], line[14]
    goto = lambda p: {"do": "goto", "target": {"at": [p[0], p[1]]}}
    doing = lambda: (s.http_rows(f"SELECT skill, node, started_ms, label FROM activity WHERE id = {a}") or [None])[0]
    queued = lambda: s.http_rows(f"SELECT id, node FROM act_queue WHERE actor = {a}")
    told = lambda: [r["text"] for r in s.rows(f"SELECT kind, text FROM experience WHERE observer = {a}") if r["kind"] == "act"]

    def walking_far():
        s.call("place_at", a, *start)
        time.sleep(0.5)
        s.act(a, goto(far))
        return s.wait(lambda: (d := doing()) and d["skill"] == "goto" and d["node"] == 65534 and d, 10)

    set_law(s, "mind_act_replaces", False)
    first = walking_far()
    time.sleep(1.0)
    s.act(a, goto(back))
    now = doing()
    s.expect("off: the next act waits while the walk is under way", now and now["started_ms"] == first["started_ms"] and len(queued()) == 1,
             {"first": first, "now": now, "queue": queued()})
    s.wait(lambda: (d := doing()) and d["started_ms"] != first["started_ms"] and d, 40)
    s.expect("off: it starts once the walk has ended, with the walk's outcome told", any("decided: goto" in t for t in told()), told())

    set_law(s, "mind_act_replaces", True)
    # Counted from here: `place_at` breaks off a walk still under way, told (act.rs `relocated`).
    first = walking_far()
    before = len(told())
    time.sleep(1.0)
    s.call("mind_act", a, [json.dumps(goto(back)), json.dumps(goto(far))], "verify-core")
    time.sleep(0.2)
    s.call("mind_act", a, [json.dumps(goto(start))], "verify-core")
    now = doing()
    s.expect("on: the next act replaces the walk at once and drops what waited", now and now["started_ms"] != first["started_ms"] and now["skill"] == "goto" and not queued(),
             {"first": first, "now": now, "queue": queued()})
    s.expect("on: the broken-off walks are told nothing (as a player's command is)", not any("did not work out: goto" in t for t in told()[before:]), told()[before:])
    # Stage the last check on a full-length walk with time for two separate calls.
    s.call("place_at", a, *start)
    pose, = s.http_rows(f"SELECT x, y FROM body WHERE id = {a}")
    distance = math.dist((pose["x"], pose["y"]), far)
    if distance < 28:
        raise AssertionError(f"no-op walk staging: expected at least 28 m to {far}, got {distance:.2f} m from {pose}")
    s.http_call("mind_act", [a, [json.dumps(goto(far))], "verify-core"])
    try:
        under_way = s.wait(lambda: is_deliberate_walk((d := deliberate_activity(s, a)), far) and d,
                           10, 0.05)
    except TimeoutError as exc:
        raise TimeoutError(f"no-op walk staging: goto {far} never observed active from {pose}") from exc
    observations = []
    for command in ({"do": "gaze", "band": "middle"}, {"do": "no_such_skill"}):
        s.http_call("mind_act", [a, [json.dumps(command)], "verify-core"])
        now = deliberate_activity(s, a)
        observations.append({"command": command, "activity": now})
        if now != under_way:
            observations[-1]["experiences"] = [r for r in act_experiences(s, a)
                                               if r["at_ms"] >= under_way["started_ms"]]
            break
    s.expect("on: a gaze change or an unreadable act replaces nothing",
             len(observations) == 2 and all(row["activity"] == under_way for row in observations),
             {"pose": pose, "distance": distance, "under_way": under_way, "after_each_call": observations})
    set_law(s, "mind_act_replaces", True)
    s.graph(a, {"wait": 120})


SCENES["act_replace"] = act_replace

def act_gaps(s):
    """The three gaps a replacing act had for a player and, under `mind_act_replaces`, for a mind
    (docs/INPUT_LATENCY.md, "Act replacement gaps"), driven here through a mind's `mind_act`
    (verify-player `act_gaps.py` drives the same through `human_act`), each beside its law off:

    1. `act_replace_checks`: a replacement refused as it would start (eating cooked meat one does
       not carry) leaves the walk under way running and is told; off, the walk is broken off first
       and the body stands idle.
    2. `act_input_cost`: a burst of 40 acts sent at once is cut at the input bucket (`input_burst`
       15 plus what `input_hz` 30/s refills during the burst), the rest refused "too many inputs"
       with nothing written; a second later acts go through again; off, all 40 go through.
    3. `act_turned_back`: seven alternating walks on a fresh actor give six replacements
       within 3 s each. The sixth in 20 s is told, "You keep turning back and forth"; off, nothing is told.
    4. `act_same_continues` (on as shipped since 2026-11-22): the same walk again while it runs goes on (its start
       unchanged); off, it starts over.

    `mind_act_replaces` is on for the scene; every law is set back at the end."""
    a, = s.people(1)
    line = open_line(s, 30)
    start, far, back = line[0], line[-1], line[14]
    goto = lambda p: {"do": "goto", "target": {"at": [p[0], p[1]]}}
    eat = {"do": {"skill": "eat", "item": "cooked_meat"}}
    doing = lambda: (s.http_rows(f"SELECT skill, node, started_ms, label FROM activity WHERE id = {a}") or [None])[0]
    told = lambda: [r for r in s.http_rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}")]

    def walking_far():
        s.call("place_at", a, *start)
        time.sleep(0.5)
        s.act(a, goto(far))
        return s.wait(lambda: (d := doing()) and d["skill"] == "goto" and d["node"] == 65534 and d, 10)

    set_law(s, "mind_act_replaces", True)
    try:
        # 1. A refused replacement.
        for checks in (True, False):
            set_law(s, "act_replace_checks", checks)
            first = walking_far()
            n = len(told())
            time.sleep(0.5)
            s.act(a, eat)
            now = doing()
            refusal = [r["text"] for r in told()[n:] if r["kind"] == "act" and "cooked_meat" in r["text"]]
            if checks:
                s.expect("checks on: a refused replacement leaves the walk under way running", now and now["started_ms"] == first["started_ms"] and now["skill"] == "goto", {"first": first, "now": now})
            else:
                s.expect("checks off (control): the walk is broken off before the refusal, the body idle", not now or now["started_ms"] != first["started_ms"], {"first": first, "now": now})
            s.expect(f"checks {'on' if checks else 'off'}: the refusal is told", any("did not work out" in t for t in refusal), refusal)
        set_law(s, "act_replace_checks", True)

        # 2. The input bucket.
        import concurrent.futures
        def burst(n):
            body = [json.dumps(goto(far))]
            t0 = time.monotonic()
            with concurrent.futures.ThreadPoolExecutor(n) as pool:
                res = list(pool.map(lambda _: s.http_call("mind_act", [a, body, "verify-core"], check=False), range(n)))
            return [(r.returncode, r.stdout.strip()) for r in res], time.monotonic() - t0
        for cost in (True, False):
            set_law(s, "act_input_cost", cost)
            s.call("place_at", a, *start)
            time.sleep(1.5)  # the bucket full again
            res, secs = burst(40)
            ok = sum(1 for c, _ in res if c == 0)
            refused = [b for c, b in res if c != 0]
            detail = {"accepted": ok, "refused": len(refused), "burst_s": round(secs, 3), "refusals": sorted(set(refused))[:3]}
            if cost:
                s.expect("input cost on: a burst of 40 acts is cut at the bucket (15 plus 30/s refill), the rest refused 'too many inputs'",
                         15 <= ok <= 15 + 30 * secs + 1 and refused and all("too many inputs" in b for b in refused), detail)
                time.sleep(1.0)
                again = s.http_call("mind_act", [a, [json.dumps(goto(back))], "verify-core"], check=False)
                s.expect("input cost on: a second later an act goes through again", again.returncode == 0, again.stdout.strip())
            else:
                s.expect("input cost off (control): all 40 go through", ok == 40 and not refused, detail)
        set_law(s, "act_input_cost", True)

        # 3. Isolate each arm from the turn that the bucket recovery may have started.
        for counted in (False, True):
            set_law(s, "act_turned_back", counted)
            dither = stage_turns(s, line, counted)
            if counted:
                s.expect("turned back on: seven walks given up for one the other way are noticed and told once", len(dither) == 1, dither)
            else:
                s.expect("turned back off (control): nothing is told", not dither, dither)

        # 4. The same act again.
        for same in (True, False):
            set_law(s, "act_same_continues", same)
            first = walking_far()
            time.sleep(1.0)
            s.act(a, goto(far))
            now = doing()
            if same:
                s.expect("same continues on: the same walk again goes on (its start unchanged)", now and now["started_ms"] == first["started_ms"], {"first": first, "now": now})
            else:
                s.expect("same continues off (control): the same walk again starts over", now and now["started_ms"] != first["started_ms"] and now["skill"] == "goto", {"first": first, "now": now})
    finally:
        for law, value in (("mind_act_replaces", True), ("act_replace_checks", True), ("act_input_cost", True), ("act_turned_back", True), ("act_same_continues", True)):
            set_law(s, law, value, check=False)
        s.graph(a, {"wait": 120})


SCENES["act_gaps"] = act_gaps


def stage_turns(s, line, counted):
    """Drive six qualifying replacements and return the new turn notices from that actor."""
    arm = "on" if counted else "off"
    evidence = s.out / f"{s.name}-turns-{arm}.json"
    attempts = []
    deadline = time.monotonic() + 45
    reason = "no time left to spawn a fresh walker"
    while time.monotonic() < deadline:
        walker, = s.people(1)
        s.call("place_at", walker, *line[14])
        before = {r["id"] for r in act_experiences(s, walker)}
        walks = []
        attempt = {"actor": walker, "walks": walks}
        attempts.append(attempt)
        try:
            for i in range(7):
                if time.monotonic() >= deadline:
                    reason = f"deadline before walk {i + 1}/7"
                    break
                point = line[-1] if i % 2 == 0 else line[0]
                command = {"do": "goto", "target": {"at": list(point)}}
                s.http_call("mind_act", [walker, [json.dumps(command)], "verify-core"])
                activity = deliberate_activity(s, walker)
                walks.append({"point": point, "activity": activity})
                if not is_deliberate_walk(activity, point):
                    raise AssertionError(f"turn staging ({arm}): walk {i + 1}/7 to {point} did not start: {activity}")
                if i:
                    interval = activity["started_ms"] - walks[-2]["activity"]["started_ms"]
                    elapsed = activity["started_ms"] - walks[1]["activity"]["started_ms"]
                    if interval >= 3000 or elapsed > 20000:
                        reason = f"walk {i + 1}/7 missed the turn window ({interval} ms since last start, {elapsed} ms since first turn)"
                        break
            else:
                new = [r for r in act_experiences(s, walker) if r["id"] not in before]
                attempt["experiences"] = new
                if any(r["kind"] == "act" and "goto" in r["text"] and
                       r["at_ms"] <= walks[-1]["activity"]["started_ms"] for r in new):
                    raise AssertionError(f"turn staging ({arm}): a prior walk ended during the sequence; see {evidence}")
                return [r for r in new if r["kind"] == "self" and "turning back and forth" in r["text"]]
            attempt["restage"] = reason
        finally:
            evidence.write_text(json.dumps(attempts, indent=2) + "\n")
    raise TimeoutError(f"turn staging ({arm}): six qualifying replacements not staged in 45 s: {reason}; see {evidence}")


def far_spot(s, at, lo=40.0, hi=70.0):
    """A walkable tile `lo`..`hi` m from `at` (beyond any day's sight from it)."""
    W, H, walk = tile_grid(s)
    for r in range(int(lo), int(hi), 3):
        for k in range(24):
            x, y = at[0] + r * math.cos(k * math.pi / 12), at[1] + r * math.sin(k * math.pi / 12)
            if all(walk(x + i, y + j) for i in (-1, 0, 1) for j in (-1, 0, 1)):
                return (int(x) + 0.5, int(y) + 0.5)
    raise RuntimeError("no far walkable spot")


def truthful_refusals(s):
    """Truthful refusals (docs/TRUTHFUL_REFUSALS.md; `brain.rs`
    `Ev::unresolved`, `living_rules::acts::parse`): an act's refusal, and a graph leaf's failure,
    say what actually happened, each beside a control. A's acts go through `mind_act` (a mind's
    path; verify-player `refusals.py` drives the same through `human_act`).

    1. Not acts, named for what they are (code `unreadable`): speech, a graph node, a skill that
       does not exist, keys that are neither.
    2. Roles nobody fills for A now (code `unknown`): attacker, speaker, hailer, suitor, partner,
       parent ("nobody has hurt you in the last minute", ...).
    3. A place name A does not hold (code `unknown`, "you know no place called ..."), also one only
       B holds (own rows only); controls: A's own place, and `{"place": "home"}` with no "home"
       row walks to A's own home position.
    4. Sight (code `unseen`, "<label> is not in sight", no raw `#C`) for C beyond sight; control:
       a wave at B beside A is done.
    5. B killed beside A: "<Label> is dead: their remains lie in sight" (code `refused`); C killed
       out of sight stays "<label> is not in sight" (a death not seen is not told).
    6. A bush beside A stripped bare: gathering the nearest berry bush is refused "every berry bush
       in sight is bare" (code `refused`); control: before, the same act starts.
    7. Graph leaves: a `goto` to an unknown place leaves A "stuck: goto: you know no place called
       ..."; a `say` to the speaker with no one speaking is told "nobody has spoken to you".
    """
    bushes = [(r["x"], r["y"]) for r in s.rows("SELECT x, y, kind FROM resource_node") if r["kind"] == "berry_bush"]
    center = open_patch(s, 10, avoid=bushes)
    a, b, c = s.people(3)
    s.call("place_at", a, *center)
    s.call("place_at", b, center[0] + 2.0, center[1])
    far = far_spot(s, center)
    s.call("place_at", c, *far)
    time.sleep(1.0)
    # A mind's outcome is its `act` line (the `act_outcome` row with its code is a played
    # character's: verify-player `refusals.py` checks the codes).
    outs = lambda: [r for r in s.http_rows(f"SELECT id, kind, text FROM experience WHERE observer = {a}") if r["kind"] == "act"]
    last = lambda: max([r["id"] for r in s.http_rows(f"SELECT id FROM experience WHERE observer = {a}")] or [0])
    evidence = {"a": a, "b": b, "c": c, "center": center, "far": far}
    bad = lambda r: "did not work out" in r["text"] or "could not" in r["text"]

    def refused(node, code, why, name, starts=False):
        """`code`: the outcome code a player's row carries for it (the line is the same)."""
        mark = last()
        s.act(a, node)
        got = s.wait(lambda: [r for r in outs() if r["id"] > mark and bad(r)], 8)[-1]
        evidence[name] = {"node": node, "line": got, "code_for_a_player": code}
        text = got["text"]
        ok = (why in text) if starts else (text.endswith(f": {why}.") or text.endswith(f": {why}"))
        s.expect(f"{name}: told \"{why}\"", ok and "in sight" not in text.replace(why, ""), got)
        time.sleep(0.3)
        return got

    def started(node, skill, name, goal=None):
        mark = last()
        s.act(a, node)
        act = s.wait(lambda: [d for d in s.http_rows(f"SELECT skill, node FROM activity WHERE id = {a}") if d["skill"] == skill and d["node"] == 65534], 8)
        no = [r for r in outs() if r["id"] > mark and bad(r)]
        steer = s.http_rows(f"SELECT goal, gx, gy FROM steer WHERE id = {a}")
        evidence[name] = {"node": node, "activity": act, "refusals": no, "steer": steer}
        s.expect(f"{name} (control): it starts, nothing refused", act and not no, evidence[name])
        if goal:
            s.expect(f"{name}: the walk's goal is {goal[0]:.1f}, {goal[1]:.1f}", steer and math.dist((steer[0]["gx"], steer[0]["gy"]), goal) < 1.5, evidence[name])
        s.call("place_at", a, *center)
        time.sleep(0.8)

    try:
        # 1. Not acts.
        refused({"say": "Stop!"}, "unreadable", "`say` is speech, not an act: speak it instead", "speech")
        refused({"wait": 20}, "unreadable", "`wait` is a behavior-graph node, not a one-off act", "graph node", starts=True)
        refused({"do": "call", "speech": "Stop!"}, "unreadable", "`call` is not a skill, so not an act", "unknown skill")
        refused({"act": {"do": "wave", "target": {"id": b}}}, "unreadable", "`act`: neither a skill nor a behavior-graph node", "wrapper", starts=True)
        # 2. Roles nobody fills.
        wave = lambda t: {"do": "wave", "target": t}
        refused(wave("attacker"), "unknown", "nobody has hurt you in the last minute", "attacker")
        refused(wave("speaker"), "unknown", "nobody has spoken to you in the last minute", "speaker")
        refused(wave("hailer"), "unknown", "nobody has greeted you in the last minute", "hailer")
        refused(wave("suitor"), "unknown", "nobody has offered to start a family with you lately", "suitor")
        refused(wave("partner"), "unknown", "you have no partner (the other parent of your youngest child)", "partner")
        me = s.rows(f"SELECT parent_a, parent_b, home_x, home_y FROM character WHERE id = {a}")[0]
        if me["parent_a"] == 0 and me["parent_b"] == 0:
            refused(wave("parent"), "unknown", "you have no parent", "parent")
        # 3. Places: own rows only.
        well = (center[0] + 4.0, center[1])
        s.call("mind_update", a, {"persona": None, "relations": [], "beliefs": None, "judgments": [], "places": [{"name": "verify well", "x": well[0], "y": well[1]}], "thought": None, "replace": False, "cues": None})
        s.call("mind_update", b, {"persona": None, "relations": [], "beliefs": None, "judgments": [], "places": [{"name": "verify b only", "x": well[0], "y": well[1] + 2}], "thought": None, "replace": False, "cues": None})
        goto = lambda name: {"do": "goto", "target": {"place": name}}
        refused(goto("verify nowhere"), "unknown", 'you know no place called "verify nowhere"', "unknown place")
        refused(goto("verify b only"), "unknown", 'you know no place called "verify b only"', "another's place")
        refused(goto("2 berry bush around [432, 226]"), "unknown", 'you know no place called "2 berry bush around [432, 226]"', "a remembered resource line")
        # 4. Sight.
        chars = {r["id"]: r for r in s.rows("SELECT id, name, stage, parent_a, parent_b FROM character")}
        acqs = {(r["observer"], r["known"]) for r in s.rows("SELECT observer, known FROM acquaintance")}
        mems = {r["member"]: r["community"] for r in s.rows("SELECT member, community FROM membership")}
        def known_label(x):
            ma, mx = chars[a], chars[x]
            kin = x in (ma["parent_a"], ma["parent_b"]) or a in (mx["parent_a"], mx["parent_b"])
            comm = a in mems and mems.get(a) == mems.get(x)
            if (a, x) in acqs or kin or comm:
                return mx["name"]
            return {0: "a baby", 1: "a child", 3: "an old stranger"}.get(mx["stage"], "a stranger")
        lbl_b, lbl_c = known_label(b), known_label(c)
        lbl_b_cap = lbl_b[:1].upper() + lbl_b[1:]
        refused(wave({"id": c}), "unseen", f"{lbl_c} is not in sight", "beyond sight")
        mark = last()
        s.act(a, wave({"id": b}))
        done = s.wait(lambda: [r for r in outs() if r["id"] > mark], 10)
        evidence["wave at b"] = done
        s.expect("a wave at B beside A (control): done", done[-1]["text"].startswith("You did what you had decided"), done)
        # 3 (controls).
        started(goto("verify well"), "goto", "A's own place", goal=well)
        if any(r["name"].lower() == "home" for r in s.rows(f"SELECT name FROM place WHERE actor = {a}")):
            s.expect("A has no \"home\" row (the home control needs none)", False, me)
        s.call("place_at", a, *center)
        started(goto("home"), "goto", "{\"place\": \"home\"} without a home row: A's own home", goal=(me["home_x"], me["home_y"]))
        # 7. Graph leaves.
        s.graph(a, {"do": "goto", "target": {"place": "verify nowhere"}})
        st = s.wait(lambda: [r for r in s.http_rows(f"SELECT status FROM mind_state WHERE id = {a}") if "you know no place called" in r["status"]], 8)
        evidence["graph leaf"] = st
        s.expect("graph leaf: stuck, 'goto: you know no place called \"verify nowhere\"'", st[0]["status"] == 'stuck: goto: you know no place called "verify nowhere"', st)
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        s.graph(a, {"say": {"text": "Verify hello", "to": "speaker"}})
        try:
            own = s.wait(lambda: [r for r in s.http_rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {a}") if r["kind"] == "own" and r["at_ms"] >= t0 and "nobody has spoken to you" in r["text"]], 8)
        except TimeoutError:
            # Missed once in the gate (gate-say-path step 1, gate-1123072442-8633b3) and never in 76
            # fresh worlds since (refusal-tell): keep what decides whether the line is written
            # (`act::refused`: the failure's mark in `marks`, news only outside `repeat_failure_s`;
            # `tell`: A a mind's, alive, not an infant), so a next miss names its cause.
            mark = 2166136261
            for byte in 'say "Verify hello"nobody has spoken to you in the last minute'.encode():
                mark = ((mark ^ byte) * 16777619) & 0xFFFFFFFF
            evidence["say leaf missed"] = {
                "t0": t0, "failure_mark": 0xE000 + mark % 0x1000,
                "mind_state": s.http_rows(f"SELECT * FROM mind_state WHERE id = {a}"),
                "character": s.http_rows(f"SELECT id, ai, alive, stage, controller FROM character WHERE id = {a}"),
                "activity": s.http_rows(f"SELECT * FROM activity WHERE id = {a}"),
                "brain": s.http_rows(f"SELECT * FROM brain WHERE id = {a}"),
                "experience": s.http_rows(f"SELECT id, kind, text, at_ms FROM experience WHERE observer = {a}"),
                "clock": s.http_rows("SELECT last_ms, tick FROM clock"),
            }
            own = []
        evidence["say leaf"] = own
        s.expect("say leaf: told 'nobody has spoken to you in the last minute'", own, own)
        s.graph(a, {"wait": 120})
        s.call("place_at", a, *center)
        # 6. Bare.
        s.call("place_resource", a, "berry_bush", 0.0, 3.0, 0.0, 0)
        bush = s.wait(lambda: [r for r in s.rows("SELECT id, kind, x, y, amount FROM resource_node") if r["kind"] == "berry_bush" and math.dist((r["x"], r["y"]), (center[0], center[1] + 3.0)) < 2.0], 5)[0]
        evidence["bush"] = bush
        started({"do": "gather", "target": {"nearest": "berry_bush"}}, "gather", "gather the nearest berry bush while it has berries")
        s.graph(a, {"first": [{"do": "gather", "target": {"id": bush["id"]}}, {"wait": 1}]})
        s.wait(lambda: [r for r in s.http_rows(f"SELECT amount FROM resource_node WHERE id = {bush['id']}") if r["amount"] < 1.0], 60)
        s.graph(a, {"wait": 120})
        time.sleep(1.0)
        refused({"do": "gather", "target": {"nearest": "berry_bush"}}, "refused", "every berry bush in sight is bare", "bare bush")
        # 5. Dead.
        s.call("kill", b, "verify truthful refusals")
        s.wait(lambda: [r for r in s.rows("SELECT owner, kind FROM structure") if r["kind"] == "remains" and r["owner"] == b], 8)
        refused(wave({"id": b}), "refused", f"{lbl_b_cap} is dead: their remains lie in sight", "dead in sight")
        s.call("kill", c, "verify truthful refusals")
        refused(wave({"id": c}), "unseen", f"{lbl_c} is not in sight", "dead out of sight")
    finally:
        (s.out / f"{s.name}-evidence.json").write_text(json.dumps(evidence, indent=1, default=str) + "\n")
        s.graph(a, {"wait": 120})


SCENES["truthful_refusals"] = truthful_refusals


def heed(s):
    """Heed for AI characters (docs/ATTENTION_E4.md; docs/ATTENTION_BUDGET.md v2.1), behind the
    value-only law `heed_on`, beside its control (the law off, as shipped). On an open line an
    observer O stands with six people 1-3.5 m east of it, a striker S 4 m east and an onlooker W
    5 m east (within a said line's reach, and within sight by night): 8 others in O's sight. Each character's capacity is fixed per phase by an installed
    `heed_capacity` that returns a number for O, S and W (the shipped formula for everyone else).

    - **Off:** O's graph `sees` S and `count`s 8 people, as before.
    - **On, O's capacity 2:** O sees no S by id (S is in its throng), still counts 8 (a throng is
      counted), and its deliberation scene lists at most its 2 individuals with the rest as
      anonymous `throngs` lines (no throng member's id anywhere in the scene).
    - **Forced contact, O's capacity 0, S's 2:** S strikes O twice. O guards whenever it is
      `threatened`. Off: the first windup is seen and blocked. On: the first is from S in O's
      throng: not foreseen, it lands; the blow is contact, so S is an individual for
      `heed_contact_s` and the second windup is seen and blocked. The module log (the diagnostic
      law `heed_trace` on) says so (`heed blow … heeded_at_windup=0`, then `=1`) and holds no
      `heed invariant` line.
    - **Lines name no throng member (W's capacity 0):** the line W hears O say is "someone in the
      throng", with no id; off, it names O.
    - **The combat feed's rule** (docs/ATTENTION_BUDGET.md "Built"): W, at capacity 0, gets no
      fight line for S's strikes on O (both in its throng: the blow reaches it only as its throng
      lines); off, its line names them. Then W keeps track of S by a policy of its own (`mind_heed`,
      `{"who": S}`, capacity 1): its line names S and tells O as "someone in the throng".

    The shipped script is restored and the law set off at the end."""
    line = clear_line(s)
    (s.out / f"{s.name}-line.json").write_text(json.dumps(line) + "\n")
    o, S, W, *others = s.people(9)
    born = time.monotonic()
    shipped = (ROOT / "living/scripts/skills.rhai").read_text()

    def caps(**fixed):
        ids = {"o": o, "S": S, "W": W}
        head = "".join(f"\n    if a.actor.id == {ids[k]} {{ return {float(v)}; }}" for k, v in fixed.items())
        src = shipped.replace("fn heed_capacity(a) {", "fn heed_capacity(a) {" + head, 1)
        assert src != shipped
        s.call("install_script", src)

    def place():
        s.call("place_at", o, *line[0])
        for k, c in enumerate(others):
            s.call("place_at", c, line[1 + k // 2][0] + 0.5 * (k % 2), line[1 + k // 2][1] + (1.0 if k % 2 else -1.0))
        s.call("place_at", S, *line[4])
        s.call("place_at", W, *line[5])
        for c in others:
            s.graph(c, {"wait": 300})
        s.graph(W, {"wait": 300})

    rounds = iter(range(1000))

    def probe(label):
        """O says whether it sees S and whether it counts 8 people (one line every 2.2 s)."""
        tag = f"{label}-{next(rounds)}"
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        tell = [{"if": {"cond": {"sees": {"id": S}}, "then": {"say": f"{tag} sees S"}, "else": {"say": f"{tag} not S"}}}, {"wait": 2.2},
                {"if": {"cond": {"count": {"of": {"kind": "person"}, "at_least": 8}}, "then": {"say": f"{tag} counts 8"}, "else": {"say": f"{tag} counts fewer"}}}, {"wait": 2.2}]
        s.graph(o, {"seq": [{"wait": 1.5}, *tell, {"wait": 300}]})

        def said():
            rows = [r for r in s.rows(f"SELECT * FROM chronicle WHERE kind = 'speech' AND a = {o}") if r["at_ms"] >= t0 and tag in r["text"]]
            return rows if len(rows) >= 2 else None
        rows = s.wait(said, seconds=40, every=1)
        (s.out / f"{s.name}-said-{tag}.json").write_text(json.dumps(rows, indent=2) + "\n")
        return {"sees_S": any(f"{tag} sees S" in r["text"] for r in rows), "counts_8": any(f"{tag} counts 8" in r["text"] for r in rows), "t0": t0, "tag": tag}

    def duel(label):
        """S strikes O twice; O blocks whenever threatened. The two strikes' outcomes."""
        s.call("place_at", S, line[0][0] + 1.0, line[0][1])
        s.graph(o, {"first": {"label": "guard", "children": [{"if": {"cond": {"threatened": True}, "then": {"do": {"skill": "block"}}}}, {"wait": 0.2}]}})
        time.sleep(3)
        t0 = s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
        s.graph(S, {"seq": [{"do": {"skill": "strike", "target": {"id": o}}}, {"wait": 0.3}, {"do": {"skill": "strike", "target": {"id": o}}}, {"wait": 60 + next(rounds)}]})

        def struck():
            u = [x for x in s.rows("SELECT * FROM skill_use") if x["at_ms"] >= t0 and x["actor"] == S and x["skill"] == "strike" and x["outcome"]]
            return u if len(u) >= 2 else None
        strikes = sorted(s.wait(struck, seconds=30, every=1), key=lambda x: x["at_ms"])
        s.graph(S, {"wait": 1.0 + 0.01 * next(rounds)})
        time.sleep(1.5 + law_value(s, "witness_fold_ms") / 1000)
        uses = [x for x in s.rows("SELECT * FROM skill_use", f"duel-uses-{label}") if x["at_ms"] >= t0]
        blocks = [x for x in uses if x["actor"] == o and x["skill"] == "block"]
        seen = [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {W}", f"duel-exp-{label}") if r["at_ms"] >= t0]
        return {"outcomes": [x["outcome"] for x in strikes[:2]], "blocks": len(blocks), "t0": t0}, seen

    blocked = lambda out: "blocked" in (out or "")
    try:
        place()
        caps(o=2, S=2, W=0)
        got = probe("off")
        s.expect("off (as shipped): O sees S and counts 8 people", got["sees_S"] and got["counts_8"], got)
        heard_off = [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {W}") if r["at_ms"] >= got["t0"] and got["tag"] in r["text"]]
        s.expect("off: W hears O's line from O by id", heard_off and all(r["subject"] == o for r in heard_off), heard_off)
        set_law(s, "heed_on", True)
        time.sleep(2.5)
        got = probe("on-cap2")
        s.expect("on, O's capacity 2: S is in O's throng (not seen by id)", not got["sees_S"], got)
        s.expect("on: a throng's numbers are perceived (O still counts 8 people)", got["counts_8"], got)
        heard_on = [r for r in s.rows(f"SELECT * FROM experience WHERE observer = {W}", "heard-on") if r["at_ms"] >= got["t0"] and got["tag"] in r["text"]]
        s.expect("on, W's capacity 0: O's line is heard from someone in the throng, with no id",
                 heard_on and all(r["subject"] == 0 and "someone in the throng" in r["text"].lower() for r in heard_on), heard_on)
        # O's deliberation scene: individuals listed, the rest in `throngs`, no throng member's id.
        time.sleep(max(1.5, 47.0 - (time.monotonic() - born)))
        stamp = lambda: next((d["updated_ms"] for d in s.rows(f"SELECT actor, updated_ms FROM deliberation WHERE actor = {o}")), -1)
        before = stamp()
        s.call("set_behavior", o, json.dumps({"seq": [{"think": "a look around"}, {"wait": 300}]}))
        row = s.wait(lambda: next((d for d in s.rows(f"SELECT * FROM deliberation WHERE actor = {o}") if d["updated_ms"] > before), None), 20)
        scene = json.loads(row["scene"])
        (s.out / f"{s.name}-scene-on.json").write_text(json.dumps(scene, indent=1, ensure_ascii=False) + "\n")
        listed = [c.get("id") for c in scene.get("creatures", [])]
        throngs = scene.get("throngs", [])
        about = sum(t.get("about", 0) for t in throngs)
        s.expect("on: the scene lists at most O's 2 individuals", len(listed) <= 2, listed)
        s.expect("on: the rest are anonymous throng lines (count, direction, spread, heading, activity)",
                 throngs and about >= 8 - len(listed) - 1 and all({"dir", "dist", "about", "across", "moving", "visibly", "kinds"} <= set(t) for t in throngs), throngs)
        hidden = [c for c in [S, W, *others] if c not in listed]
        text = row["scene"]
        s.expect("on: no throng member's id appears in the scene", not any(re.search(rf'"id":\s*{c}\b|#{c}\b', text) for c in hidden), hidden)
        s.expect("on: no player in the throng, so no level-of-detail mark", "_stage" not in scene, list(scene))

        # Forced contact. Off first (the control), then on, with the E4 diagnostic lines logged.
        set_law(s, "heed_trace", True)
        set_law(s, "heed_on", False)
        caps(o=0, S=2, W=0)
        off, seen_off = duel("off")
        s.expect("off: O blocks the first strike (seen coming) and the second", blocked(off["outcomes"][0]) and blocked(off["outcomes"][1]), off)
        fight_off = [r for r in seen_off if r["kind"] == "fight"]
        s.expect("off: W's fight line names S and O", fight_off and any(r["subject"] in (S, o) for r in fight_off), fight_off)
        time.sleep(31)
        set_law(s, "heed_on", True)
        time.sleep(2.5)
        on, seen_on = duel("on")
        s.expect("on, O's capacity 0: the first strike, from O's throng, is not foreseen and lands", not blocked(on["outcomes"][0]), on)
        s.expect("on: its contact makes S an individual: the second strike is seen coming and blocked", blocked(on["outcomes"][1]), on)
        fight_on = [r for r in seen_on if r["kind"] == "fight"]
        s.expect("on, W's capacity 0: no fight line for a blow between two of W's throng (the feed's rule)", not fight_on, fight_on)
        logs = s.command("logs", "-s", "local", s.db).stdout
        (s.out / f"{s.name}-module-log.txt").write_text(redact(logs))
        blows = [l for l in logs.splitlines() if f"heed blow a={S} v={o}" in l]
        s.expect("the module log: the first blow's maker was not an individual at its windup, the second was",
                 len(blows) >= 2 and "heeded_at_windup=0" in blows[-2] and "heeded_at_windup=1" in blows[-1], blows[-4:])
        s.expect("no invisible repeated blow (no `heed invariant` line)", "heed invariant" not in logs, [l for l in logs.splitlines() if "heed invariant" in l][:5])

        # One party an individual, the other in the throng: W keeps track of S by its own policy
        # (`mind_heed`, the admin controls these minded characters), with one place.
        s.call("mind_heed", W, json.dumps({"heed": [{"if": {"who": S}, "why": "verify"}]}))
        caps(o=0, S=2, W=1)
        time.sleep(31)
        _, seen_one = duel("one")
        fight_one = [r for r in seen_one if r["kind"] == "fight"]
        s.expect("on, W keeps track of S only: its fight line names S and tells O as someone in the throng",
                 fight_one and any(r["subject"] == S for r in fight_one)
                 and all(r["object"] == 0 and "someone in the throng" in r["text"].lower() for r in fight_one), fight_one)
        s.call("mind_heed", W, json.dumps("instinct"))
    finally:
        set_law(s, "heed_on", False, check=False)
        set_law(s, "heed_trace", False, check=False)
        s.call("install_script", shipped, check=False)
        off_the_line(s, line, [o, S, W, *others], dy=48)


SCENES["heed"] = heed


GROUND_THOUGHT = {"kind": "deliberate", "summary": "verify-core ground_goto", "detail": "", "latency_ms": 0, "tokens": 0, "model": "fake", "reference": ""}
GRASS_TILE, FOREST_TILE = 0, 1


def ground_edges(at, W, H, kind, other, need, run=10, sep=30.0):
    """Tiles of `kind` at the edge of a body of it (the tile behind is `kind` too), each with a
    direction in which `run` tiles of `other`, and the tiles either side of them, lie straight
    out: from a start on that run the nearest tile of `kind` is this one. At least `sep` m apart;
    the first `need` found, scanning every third tile."""
    found = []
    for y in range(run + 2, H - run - 2, 3):
        for x in range(run + 2, W - run - 2, 3):
            if at(x, y) != kind:
                continue
            for dx, dy in ((1, 0), (-1, 0), (0, 1), (0, -1)):
                if at(x - dx, y - dy) != kind:
                    continue
                px, py = -dy, dx
                if not all(at(x + dx * k + px * j, y + dy * k + py * j) == other for k in range(1, run + 1) for j in (-1, 0, 1)):
                    continue
                if all((x - fx) ** 2 + (y - fy) ** 2 >= sep * sep for fx, fy, _, _ in found):
                    found.append((x, y, dx, dy))
                    break
            if len(found) >= need:
                return found
    return found


def ground_goto(s):
    """A `goto` to a kind of ground (`{"nearest": "forest"}`, `{"nearest": "grass"}`) ends with the
    walker standing on that ground, so work chained after it that is done where one stands
    succeeds at its first attempt: goto forest then clear, goto grass then plant. Each start is
    on the other ground at the edge of the kind, on a tile straight out from the nearest tile of
    it or one beside that line (`place_at` stands a body on a tile's centre): 1 m from that
    tile's centre (the edge of the forest: the final approach, `slow_radius` 1.2 m, begins at
    once), 1.4 m (diagonal), and 2 to 6 m (8 m can be beyond sight at dusk: "stuck: goto:
    no nearest forest in sight"). Three controllers: a graph the admin installs
    (`set_behavior`), a mind's plan (`mind_install`) and a player (`human_act` goto, then clear
    or plant once the goto's outcome says it is done, as a client does). A first attempt passes
    when no refusal in the rules' words ("there is no forest to clear where you stand",
    "nothing grows here") was told and the work took effect (2 wood; a `plant` chronicle row).
    Before goto-arrival a goto reported its arrival as its final approach began (`FLAG_EARLY`),
    so the work could start on the ground beside."""
    W, H, at, _walk = world_tiles(s)
    starts = [(1, 0), (1, 1), (2, 0), (2, 1), (3, 0), (4, 1), (5, 0), (6, 0)]
    player_starts = [(1, 0), (1, 1), (2, 0), (4, 0)]
    tasks = {
        # task: (kind walked to, its tile, the tile started on, the refusal's words)
        "clear": ("forest", FOREST_TILE, GRASS_TILE, "no forest to clear where you stand"),
        "plant": ("grass", GRASS_TILE, FOREST_TILE, "nothing grows here"),
    }
    names = {GRASS_TILE: "grass", FOREST_TILE: "forest"}
    jobs = [(task, path, k) for task in tasks for path in ("set_behavior", "mind_install") for k in starts]
    edges = {}
    for task, (_, kind, other, _) in tasks.items():
        need = sum(1 for j in jobs if j[0] == task) + len(player_starts)
        edges[task] = ground_edges(at, W, H, kind, other, need)
        s.expect(f"{task}: {need} edges of {names[kind]} found", len(edges[task]) >= need, len(edges[task]))
    used = {t: 0 for t in tasks}

    def trial(who, task, path, k):
        x, y, dx, dy = edges[task][used[task]]
        used[task] += 1
        along, side = k
        start = (x + 0.5 + dx * along - dy * side, y + 0.5 + dy * along + dx * side)
        return {"actor": who, "task": task, "path": path, "start_tiles": list(k), "tile": [x, y], "start": start}

    def under(who):
        """Where `who` is now (its body row is a segment from `x`, `y` at `t_ms`) and the tile
        code under it."""
        b = s.http_rows(f"SELECT x, y, t_ms, vx, vy, next_ms FROM body WHERE id = {who}")[0]
        now_ms = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]
        t = max(0, min(now_ms, b["next_ms"]) - b["t_ms"]) / 1000.0
        p = (b["x"] + b["vx"] * t, b["y"] + b["vy"] * t)
        return p, at(math.floor(p[0]), math.floor(p[1]))

    def wood(who):
        return sum(r["qty"] for r in s.http_rows(f"SELECT item, qty FROM inventory WHERE owner = {who}") if r["item"] == "wood")

    def placed(p):
        pos, code = under(p["actor"])
        p["placed"], p["placed_on"] = [round(v, 2) for v in pos], names.get(code, code)
        p["d"] = round(math.dist(pos, (p["tile"][0] + 0.5, p["tile"][1] + 0.5)), 2)
        p["wood_before"] = wood(p["actor"])
        p["t0"] = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]

    def watch(group, seconds):
        """Each actor's first attempt at its task as it is seen: the moment its activity is seen
        under way (with the ground under it then), or a refusal in the rules' words, first."""
        ids = {p["actor"] for p in group}
        end = time.monotonic() + seconds
        while time.monotonic() < end and any("first" not in p for p in group):
            t_min = min(p["t0"] for p in group)
            acts = {r["id"]: r for r in s.http_rows("SELECT id, skill, started_ms, ends_ms FROM activity WHERE phase = 1 AND (" + " OR ".join(f"id = {i}" for i in sorted(ids)) + ")")}
            told = s.http_rows(f"SELECT observer, text, at_ms FROM experience WHERE at_ms >= {t_min} AND (" + " OR ".join(f"observer = {i}" for i in sorted(ids)) + ")")
            for p in group:
                if "first" in p:
                    continue
                refused = [r for r in told if r["observer"] == p["actor"] and r["at_ms"] >= p["t0"] and tasks[p["task"]][3] in r["text"]]
                a = acts.get(p["actor"])
                if refused or (a and a["skill"] == p["task"]):
                    p["first"] = "refused" if refused else "under way"
                    if a and a["skill"] == p["task"]:
                        p["work_activity"] = a
                    if refused:
                        p["refusal"] = refused[0]["text"]
                    pos, code = under(p["actor"])
                    p["seen_at"], p["seen_on"] = [round(v, 2) for v in pos], names.get(code, code)
            time.sleep(0.2)
        for p in group:
            p.setdefault("first", "not seen")

    def settle(group):
        """After the work ends: its effect, and every terrain refusal
        in the rules' words told since the install."""
        plants = s.http_rows("SELECT a, at_ms FROM chronicle WHERE kind = 'plant'")
        for p in group:
            if p["task"] == "clear":
                p["effect"] = wood(p["actor"]) >= p["wood_before"] + 2
            else:
                p["effect"] = any(r["a"] == p["actor"] and r["at_ms"] >= p["t0"] for r in plants)
            p["refusals"] = len([r for r in s.http_rows(f"SELECT text, at_ms FROM experience WHERE observer = {p['actor']}") if r["at_ms"] >= p["t0"] and tasks[p["task"]][3] in r["text"]])

    # Graphs: every actor at once, each at its own edge (30 m apart and more).
    actors = s.people(len(jobs))
    plan = [trial(who, *job) for who, job in zip(actors, jobs)]
    for p in plan:
        if p["task"] == "plant":
            s.call("grant_know_how", p["actor"], "planting")
            s.call("grant_items", p["actor"], "berries", 4)
        s.call("place_at", p["actor"], *p["start"])
    time.sleep(2)
    for p in plan:
        placed(p)
        graph = {"seq": [{"do": {"skill": "goto", "target": {"nearest": tasks[p["task"]][0]}}}, {"do": p["task"]}, {"wait": 120}]}
        if p["path"] == "set_behavior":
            s.call("set_behavior", p["actor"], json.dumps(graph))
        else:
            s.call("mind_install", p["actor"], json.dumps(graph), "verify ground_goto", "", 0, 0, GROUND_THOUGHT)
    watch(plan, 45)
    # Graph work has no player outcome. Wait for the observed activity instances to leave.
    active = {p["actor"]: p["work_activity"] for p in plan if "work_activity" in p}
    if active:
        def graphs_finished():
            for r in s.http_rows("SELECT id, skill, started_ms FROM activity WHERE " + " OR ".join(f"id = {i}" for i in sorted(active))):
                a = active[r["id"]]
                if (r["skill"], r["started_ms"]) == (a["skill"], a["started_ms"]):
                    return False
            return True

        duration = max(a["ends_ms"] - a["started_ms"] for a in active.values())
        s.wait(graphs_finished, seconds=duration / 1000 + 5, every=0.2)
    settle(plan)
    for p in plan:
        s.graph(p["actor"], {"wait": 300})

    # A player: the goto, then the work once the goto's outcome says it is done.
    # HTTP does not keep a connection open. The slowest untrained clearing knack can
    # reach the default 30 s takeover boundary; leave the player in control while waiting.
    set_law(s, "takeover_s", 120)
    st = json.loads((s.out / "state.json").read_text())
    verify = [str(ROOT / ".agents/skills/verify/scripts/verify.py")]
    me, _viewer, present = _sweep_player(s, "Groundling")
    player_token = json.loads((private_dir(ROOT) / f"{st['run']}-players.json").read_text())["token"]
    s.call("grant_know_how", me, "planting")

    def player_act(node):
        r = subprocess.run(["python3", *verify, "player", "--run", st["run"], "act", json.dumps(node)],
                           check=False, capture_output=True, text=True)
        return (redact((r.stderr or r.stdout).strip(), (player_token,))
                or f"player command exited {r.returncode}") if r.returncode else None

    def outcome(skill, since):
        rows = s.http_rows(f"SELECT * FROM my_act_outcomes WHERE skill = '{skill}' AND at_ms >= {since}",
                           token=player_token)
        return min(rows, key=lambda r: r["id"], default=None)

    def await_work(p):
        task = p["task"]
        # The start gets its own bound. Once performing, use the actual deadline, which
        # includes knack, practice and equipment, plus room for tick/SQL scheduling.
        deadline = time.monotonic() + 10
        while time.monotonic() < deadline:
            rows = s.http_rows(f"SELECT id, skill, started_ms, ends_ms FROM activity WHERE id = {me} AND phase = 1")
            a = rows[0] if rows else None
            if "work_activity" not in p and a and a["skill"] == task and a["started_ms"] >= p["work_since"]:
                p["work_activity"] = a
                p["first"] = "under way"
                pos, code = under(me)
                p["seen_at"], p["seen_on"] = [round(v, 2) for v in pos], names.get(code, code)
                deadline = time.monotonic() + (a["ends_ms"] - a["started_ms"]) / 1000 + 5
            done = outcome(task, p["work_since"])
            if done:
                p["work_outcome"] = done
                p.setdefault("first", "completed before observation" if done["ok"] else "refused")
                return None if done["ok"] else f'{done["code"]}: {done["why"] or done["what"]}'
            if "work_activity" in p and (not a or (a["skill"], a["started_ms"]) !=
                                         (task, p["work_activity"]["started_ms"])):
                # Activity is read before the outcome, so a committed completion would
                # already be visible. Replacement can be silent; do not invent a refusal.
                return "activity ended or was replaced without a player outcome"
            time.sleep(0.1)
        p["stop_trials"] = True
        return "timed out waiting for the activity or its player outcome"

    played = []
    for task in tasks:
        for k in player_starts:
            p = trial(me, task, "human_act", k)
            if task == "plant":
                s.call("grant_items", me, "berries", 4)
            s.call("place_at", me, *p["start"])
            present()
            time.sleep(1.5)
            placed(p)
            p["goto_error"] = player_act({"do": "goto", "target": {"nearest": tasks[task][0]}})
            if p["goto_error"] is None:
                try:
                    p["goto_outcome"] = s.wait(lambda: outcome("goto", p["t0"]), 30, 0.1)
                except TimeoutError:
                    p["goto_error"] = "timed out waiting for the goto outcome"
                    p["stop_trials"] = True
            if p.get("goto_outcome", {}).get("ok"):
                pos, code = under(me)
                p["at_goto_done"], p["on_goto_done"] = [round(v, 2) for v in pos], names.get(code, code)
                p["work_since"] = s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]
                p["work_error"] = player_act({"do": task}) or await_work(p)
                p.setdefault("first", "not seen")
                settle([p])
            else:
                p["first"], p["effect"], p["refusals"] = "goto not done", False, 0
            played.append(p)
            if p.get("stop_trials"):
                break
        if played[-1].get("stop_trials"):
            break

    (s.out / f"{s.name}-trials.json").write_text(json.dumps(plan + played, indent=1, default=str) + "\n")
    for p in plan + played:
        extra = f"; the goto done on {p['on_goto_done']}" if p.get("on_goto_done") else ""
        terminal = p.get("work_error") or p.get("goto_error") or (p.get("goto_outcome") or {}).get("why")
        if terminal:
            extra += f"; {terminal}"
        print(f"  {p['path']:12} {p['task']} from {p['d']:.2f} m on {p['placed_on']}{extra}: first seen {p['first']}"
              f"{' on ' + str(p.get('seen_on')) if p.get('seen_on') else ''}; refusals {p['refusals']}; effect {p['effect']}", flush=True)
    for task, (kind, *_rest) in tasks.items():
        for path in ("set_behavior", "mind_install", "human_act"):
            group = [p for p in plan + played if p["task"] == task and p["path"] == path]
            first = [p for p in group if p["refusals"] == 0 and p["effect"]
                     and (path != "human_act" or p.get("work_outcome", {}).get("ok") and not p.get("work_error"))]
            expected = len(player_starts) if path == "human_act" else len(starts)
            s.expect(f"{path}: goto {kind} then {task} succeeds at the first attempt ({len(first)}/{expected})",
                     len(first) == expected, group, fatal=False)
            seen = [p for p in group if p["first"] == "under way"]
            s.expect(f"{path}: each {task} seen under way stands on {kind} ({sum(p['seen_on'] == kind for p in seen)}/{len(seen)})",
                     len(seen) == expected and all(p["seen_on"] == kind for p in seen),
                     [(p["d"], p.get("seen_on")) for p in group], fatal=False)
            if path == "human_act":
                done = [p for p in group if p.get("on_goto_done")]
                s.expect(f"human_act: the goto to {kind} is done only standing on {kind} ({sum(p['on_goto_done'] == kind for p in done)}/{expected})",
                         len(done) == expected and all(p["on_goto_done"] == kind for p in done), [(p["d"], p.get("on_goto_done")) for p in group], fatal=False)


def bond_decline(s):
    """Declining and withdrawing a bond (courting / family) offer through `decline`:
    - Receiver declines by id (`{"do":"decline","target":{"id":maker},"bond":id}`) while a
      trade offer also stands (the bond goes, the trade stays); maker is told (`kind="record"`),
      decliner gets its outcome (`kind="act"`), onlooker witnesses "turned down".
    - Third party trying to decline or withdraw someone else's bond offer is refused
      ("that offer is not yours"); stale id refused ("that offer is gone").
    - Receiver declines via behavior graph targeting `"suitor"` (unnamed).
    - Maker withdraws their own offer by id (wrong target refused "that offer is not with them")
      and unnamed; receiver is told ("withdrew their offer to start a family.").
    - Expired bond offer (past `bond_window_s`, within the 60 s row-retention grace) refused
      with "that offer has expired" for both receiver and maker."""
    # Spawn fresh well-fed adults so hunger never blocks `conceive`.
    before = {c["id"] for c in s.rows("SELECT id FROM character")}
    s.call("spawn_crowd", 4, True)
    people = sorted(c["id"] for c in s.rows("SELECT id FROM character") if c["id"] not in before)
    a, b, c, d = people[:4]
    for x in (a, b, c, d):
        s.graph(x, {"wait": 120})
    for x in (b, c, d):
        s.call("place_near", x, a)
    s.call("grant_items", a, "berries", 4)
    s.call("grant_items", b, "wood", 4)
    time.sleep(1.0)

    def bond_of(maker, to=None):
        rows = [o for o in s.http_rows("SELECT * FROM bond_offer") if o["from"] == maker and (to is None or o["to"] == to)]
        return max(rows, key=lambda o: o["id"]) if rows else None

    def trade_of(maker):
        rows = [o for o in s.http_rows("SELECT * FROM trade_offer") if o["from"] == maker]
        return max(rows, key=lambda o: o["id"]) if rows else None

    def refused(actor, words, since):
        return [r for r in s.http_rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {actor}")
                if r["at_ms"] >= since and "did not work out" in r["text"] and words in r["text"]]

    def told_since(actor, words, since, kind="record"):
        return [r for r in s.http_rows(f"SELECT kind, text, at_ms FROM experience WHERE observer = {actor}")
                if r["at_ms"] >= since and r["kind"] == kind and words in r["text"]]

    def now():
        return s.http_rows("SELECT last_ms FROM clock")[0]["last_ms"]

    # 1. A offers both a bond and a trade to B; C cannot decline A's bond; B declines bond by id,
    #    trade stays, maker told, onlooker witnesses, decliner gets outcome.
    s.act(a, {"do": "conceive", "target": {"id": b}})
    bo = s.wait(lambda: bond_of(a, b), seconds=20)
    s.expect("A makes a standing bond offer to B", bo is not None, bo)
    s.act(a, {"do": "offer", "target": {"id": b}, "item": "berries", "qty": 1, "want": "wood", "want_qty": 1})
    tr = s.wait(lambda: trade_of(a), seconds=20)
    s.rows("SELECT * FROM bond_offer", "standing-bond")

    t0 = now()
    s.act(c, {"do": "decline", "target": {"id": a}, "bond": bo["id"]})
    s.expect("third party cannot decline/withdraw someone else's bond offer",
             bool(s.wait(lambda: refused(c, "that offer is not yours", t0), seconds=20)) and bond_of(a, b) is not None,
             bond_of(a, b))

    t0 = now()
    s.act(b, {"do": "decline", "target": {"id": a}, "bond": bo["id"]})
    s.wait(lambda: bond_of(a, b) is None, seconds=20)
    told = s.wait(lambda: told_since(a, "declined your offer to start a family.", t0, "record"), seconds=20)
    seen = s.wait(lambda: told_since(d, "turned down", t0, "record"), seconds=20)
    out = s.wait(lambda: told_since(b, "offer to start a family", t0, "act"), seconds=15)
    s.expect("decline by bond id removes bond_offer while trade_offer stands",
             bond_of(a, b) is None and trade_of(a) is not None, {"bond": bond_of(a, b), "trade": trade_of(a)})
    s.expect("maker is told receiver declined (kind record)", bool(told), told)
    s.expect("onlooker witnesses bond decline", bool(seen), seen)
    s.expect("decliner receives act outcome", bool(out), out)

    t0 = now()
    s.act(b, {"do": "decline", "target": {"id": a}, "bond": bo["id"]})
    s.expect("declining a deleted bond offer is refused: gone",
             bool(s.wait(lambda: refused(b, "that offer is gone", t0), seconds=20)))

    # Clear A's trade offer so unnamed decline tests hit bond_offer cleanly.
    s.act(b, {"do": "decline", "target": {"id": a}, "offer": tr["id"]})
    s.wait(lambda: trade_of(a) is None, seconds=20)

    # 2. Decline via behavior graph targeting `"suitor"` (unnamed).
    s.act(a, {"do": "conceive", "target": {"id": b}})
    bo2 = s.wait(lambda: bond_of(a, b), seconds=20)
    t0 = now()
    s.graph(b, {"seq": [{"do": {"skill": "decline", "target": "suitor"}}, {"wait": 120}]})
    s.wait(lambda: bond_of(a, b) is None, seconds=20)
    told2 = s.wait(lambda: told_since(a, "declined your offer to start a family.", t0, "record"), seconds=20)
    s.expect("graph decline toward suitor removes bond_offer and tells maker",
             bo2 is not None and bond_of(a, b) is None and bool(told2), told2)
    s.graph(b, {"wait": 120})

    # 3. Maker withdraws own bond offer (wrong target refused, by id works, unnamed works).
    s.act(a, {"do": "conceive", "target": {"id": b}})
    bo3 = s.wait(lambda: bond_of(a, b), seconds=20)
    t0 = now()
    s.act(a, {"do": "decline", "target": {"id": c}, "bond": bo3["id"]})
    s.expect("withdrawing toward the wrong person is refused: not with them",
             bool(s.wait(lambda: refused(a, "that offer is not with them", t0), seconds=20)) and bond_of(a, b) is not None,
             bond_of(a, b))

    t0 = now()
    s.act(a, {"do": "decline", "target": {"id": b}, "bond": bo3["id"]})
    s.wait(lambda: bond_of(a, b) is None, seconds=20)
    withdrawn = s.wait(lambda: told_since(b, "withdrew their offer to start a family.", t0, "record"), seconds=20)
    w_out = s.wait(lambda: told_since(a, "Withdrew your offer to start a family", t0, "act"), seconds=15)
    s.expect("withdraw by id deletes bond_offer and tells receiver",
             bond_of(a, b) is None and bool(withdrawn), withdrawn)
    s.expect("maker receives withdraw act outcome labelled withdraw (not decline)",
             bool(w_out) and "withdraw → person" in w_out[-1]["text"] and "decline →" not in w_out[-1]["text"], w_out)

    s.act(a, {"do": "conceive", "target": {"id": b}})
    bo4 = s.wait(lambda: bond_of(a, b), seconds=20)
    t0 = now()
    s.act(a, {"do": "decline", "target": {"id": b}})
    s.wait(lambda: bond_of(a, b) is None, seconds=20)
    withdrawn2 = s.wait(lambda: told_since(b, "withdrew their offer to start a family.", t0, "record"), seconds=20)
    s.expect("unnamed decline by maker withdraws own bond_offer and tells receiver",
             bo4 is not None and bond_of(a, b) is None and bool(withdrawn2), withdrawn2)

    # 3b. Out-of-sight withdraw (unnamed and by id) succeeds without sight or approach;
    #     declining someone else's incoming offer out of sight is still refused without raw `#id`.
    a_pos = [(r["x"], r["y"]) for r in s.http_rows(f"SELECT x, y FROM body WHERE id = {a}")][0]
    far = far_spot(s, a_pos)
    s.act(a, {"do": "conceive", "target": {"id": b}})
    bo_far1 = s.wait(lambda: bond_of(a, b), seconds=20)
    s.call("place_at", b, *far)
    time.sleep(0.8)
    t0 = now()
    s.act(a, {"do": "decline", "target": {"id": b}})
    s.wait(lambda: bond_of(a, b) is None, seconds=20)
    w_far_b = s.wait(lambda: told_since(b, "withdrew their offer to start a family.", t0, "record"), seconds=20)
    w_far_a = s.wait(lambda: told_since(a, "Withdrew your offer to start a family", t0, "act"), seconds=15)
    a_pos_after = [(r["x"], r["y"]) for r in s.http_rows(f"SELECT x, y FROM body WHERE id = {a}")][0]
    s.expect("out-of-sight unnamed withdraw deletes bond_offer, tells receiver, does not walk, labelled withdraw",
             bo_far1 is not None and bond_of(a, b) is None and bool(w_far_b)
             and bool(w_far_a) and "withdraw → person" in w_far_a[-1]["text"]
             and math.dist(a_pos, a_pos_after) < 1.0,
             {"a": w_far_a, "b": w_far_b, "moved": math.dist(a_pos, a_pos_after)})

    s.call("place_near", b, a)
    time.sleep(0.8)
    s.act(a, {"do": "conceive", "target": {"id": b}})
    bo_far2 = s.wait(lambda: bond_of(a, b), seconds=20)
    s.call("place_at", b, *far)
    time.sleep(0.8)
    t0 = now()
    s.act(b, {"do": "decline", "target": {"id": a}, "bond": bo_far2["id"]})
    unseen_ref = s.wait(lambda: refused(b, "is not in sight", t0), seconds=20)
    s.expect("out-of-sight incoming decline is refused without raw #id and keeps offer",
             bool(unseen_ref) and f"#{a} " not in unseen_ref[-1]["text"].split(": ", 2)[-1]
             and bond_of(a, b) is not None, unseen_ref)
    t0 = now()
    s.act(a, {"do": "decline", "target": {"id": b}, "bond": bo_far2["id"]})
    s.wait(lambda: bond_of(a, b) is None, seconds=20)
    w_far_b2 = s.wait(lambda: told_since(b, "withdrew their offer to start a family.", t0, "record"), seconds=20)
    s.expect("out-of-sight withdraw by bond id deletes bond_offer and tells receiver",
             bond_of(a, b) is None and bool(w_far_b2), w_far_b2)
    s.call("place_near", b, a)
    time.sleep(0.8)

    # 4. Expired bond offer (past bond_window_s, before 60 s row drop) is refused as expired.
    try:
        s.call("set_world_law", "bond_window_s", "2", "verify bond_decline expiry")
        s.act(a, {"do": "conceive", "target": {"id": b}})
        bo5 = s.wait(lambda: bond_of(a, b), seconds=20)
        time.sleep(3.5)
        t0 = now()
        s.act(b, {"do": "decline", "target": {"id": a}, "bond": bo5["id"]})
        s.expect("declining an expired bond offer is refused: expired",
                 bool(s.wait(lambda: refused(b, "that offer has expired", t0), seconds=20)))
        t0 = now()
        s.act(a, {"do": "decline", "target": {"id": b}, "bond": bo5["id"]})
        s.expect("withdrawing an expired bond offer is refused: expired",
                 bool(s.wait(lambda: refused(a, "that offer has expired", t0), seconds=20)))
    finally:
        s.call("set_world_law", "bond_window_s", "120", "restore bond_window_s")
    s.rows("SELECT * FROM bond_offer", "bond-after")


SCENES["bond_decline"] = bond_decline
SCENES["ground_goto"] = ground_goto


def outsider(s):
    """Perception parity for `outsider`, relation-filtered `count`, and `heed` candidate relations
    under the `outsider_parity` world law (default off).

    1. Law off: a community guard with a `relation: "outsider"` graph threatens an unknown stranger
       of another community (or no community) by hidden membership, never its fellow member.
    2. Law on: the same guard does NOT threaten unknown strangers (0 threats).
    3. Law on after introduction (`mind_say` creating `acquaintance`): the guard now threatens the
       known non-member, never the remaining unknown stranger or its fellow member.
    4. Throng count restriction (`heed_on`, capacity 2, 7 people within 4 m all labelled `friend`):
       plain `count` (`at_least: 7`) holds both off and on; relation-filtered `count`
       (`relation: "friend"`, `at_least: 5`) holds with `outsider_parity` off (tests throng) and
       fails with `outsider_parity` on (`at_most: 2` holds: only perceived individuals are tested).
    """
    line = clear_line(s)
    g, m, u1, u2, *crowd = s.people(8)
    names = {c["id"]: c["name"] for c in s.rows("SELECT id, name FROM character")}
    s.act(g, {"do": "found", "text": f"Verify Guard {g}"})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {g}"))
    s.call("place_near", m, g)
    s.act(m, {"do": "join", "target": {"id": g}})
    s.wait(lambda: s.rows(f"SELECT * FROM join_request WHERE asker = {m}"))
    s.act(g, {"do": "welcome", "target": {"id": m}})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {m}"))
    # u1 belongs to a different community (hidden membership); u2 belongs to none.
    s.act(u1, {"do": "found", "text": f"Verify Other {u1}"})
    s.wait(lambda: s.rows(f"SELECT * FROM membership WHERE member = {u1}"))

    shipped = (ROOT / "living/scripts/skills.rhai").read_text()
    now = lambda: s.rows("SELECT last_ms FROM clock")[0]["last_ms"]
    talk_thought = {"kind": "talk", "summary": "verify outsider", "detail": "", "latency_ms": 0, "tokens": 0, "model": "", "reference": ""}
    guard_graph = {"first": [
        {"if": {"cond": {"near": {"target": {"nearest": {"kind": "person", "relation": "outsider"}}, "within": 6}},
                "then": {"do": {"skill": "threaten", "target": {"nearest": {"kind": "person", "relation": "outsider"}}}}}},
        {"wait": 120},
    ]}
    rounds = iter(range(1000))

    def place_guard_stage():
        s.call("place_at", g, *line[0])
        s.call("place_at", m, *line[1])
        s.call("place_at", u1, *line[2])
        s.call("place_at", u2, *line[3])
        for k, c in enumerate(crowd):
            s.call("place_at", c, line[0][0] + 45.0 + k, line[0][1])
            s.graph(c, {"wait": 300})
        for x in (m, u1, u2):
            s.graph(x, {"wait": 300})

    def threats_since(t0):
        return [r for r in s.rows(f"SELECT * FROM chronicle WHERE kind = 'threat' AND a = {g}") if r["at_ms"] >= t0]

    def probe_counts(label):
        tag = f"oc-{label}-{next(rounds)}"
        t0 = now()
        tell = [
            {"if": {"cond": {"count": {"of": {"kind": "person"}, "at_least": 7}}, "then": {"say": f"{tag} plain7"}, "else": {"say": f"{tag} plainlt7"}}},
            {"wait": 2.2},
            {"if": {"cond": {"count": {"of": {"kind": "person", "relation": "friend"}, "at_least": 5}}, "then": {"say": f"{tag} rel5"}, "else": {"say": f"{tag} rellt5"}}},
            {"wait": 2.2},
            {"if": {"cond": {"count": {"of": {"kind": "person", "relation": "friend"}, "at_most": 2}}, "then": {"say": f"{tag} relle2"}, "else": {"say": f"{tag} relgt2"}}},
            {"wait": 2.2},
        ]
        s.graph(g, {"seq": [{"wait": 1.5}, *tell, {"wait": 300}]})
        rows = s.wait(lambda: r if len(r := [x for x in s.rows(f"SELECT * FROM chronicle WHERE kind = 'speech' AND a = {g}") if x["at_ms"] >= t0 and tag in x["text"]]) >= 3 else None, seconds=40, every=1)
        (s.out / f"{s.name}-counts-{tag}.json").write_text(json.dumps(rows, indent=2) + "\n")
        txt = " | ".join(r["text"] for r in rows)
        return {"plain7": f"{tag} plain7" in txt, "rel5": f"{tag} rel5" in txt, "relle2": f"{tag} relle2" in txt, "text": txt}

    try:
        place_guard_stage()
        # 1. Law OFF: guard threatens unknown stranger u1 or u2 by hidden membership.
        t0 = now()
        s.graph(g, guard_graph)
        off_uses = s.wait(lambda: threats_since(t0), seconds=20, every=0.5)
        off_targets = {u["b"] for u in off_uses}
        s.expect("law off: guard threatens unknown stranger by hidden membership (never fellow member)",
                 bool(off_targets & {u1, u2}) and m not in off_targets, {"targets": sorted(off_targets), "u1": u1, "u2": u2, "m": m})

        # 2. Law ON: guard does NOT threaten unknown strangers u1 or u2.
        s.graph(g, {"wait": 120})
        set_law(s, "outsider_parity", True)
        s.wait(lambda: own_laws(s.rows).get("outsider_parity") == "true", 10)
        place_guard_stage()
        t1 = now()
        s.graph(g, guard_graph)
        time.sleep(8)
        on_unknown_uses = threats_since(t1)
        s.expect("law on: guard does not threaten unknown strangers by hidden membership",
                 len(on_unknown_uses) == 0, on_unknown_uses)

        # 3. Law ON after u1 introduces itself: guard threatens known non-member u1 only.
        s.call("mind_say", u1, f"I am {names[u1]}, from across the river.", g, "say", 0, talk_thought)
        s.wait(lambda: s.rows(f"SELECT * FROM acquaintance WHERE observer = {g} AND known = {u1}"), seconds=20)
        t2 = now()
        s.graph(g, {"first": [
            {"if": {"cond": {"near": {"target": {"nearest": {"kind": "person", "relation": "outsider"}}, "within": 6}},
                    "then": {"do": {"skill": "threaten", "target": {"nearest": {"kind": "person", "relation": "outsider"}}}}}},
            {"wait": 121},
        ]})
        known_uses = s.wait(lambda: threats_since(t2), seconds=20, every=0.5)
        known_targets = {u["b"] for u in known_uses}
        s.expect("law on after introduction: guard threatens known outsider u1 (never u2 or fellow member)",
                 u1 in known_targets and u2 not in known_targets and m not in known_targets,
                 {"targets": sorted(known_targets), "u1": u1, "u2": u2, "m": m})

        # 4. Throng count restriction: heed_on with g capacity 2, 7 friends within 4 m.
        all_seven = [m, u1, u2, *crowd]
        s.call("mind_update", g, {
            "persona": None,
            "relations": [{"other": x, "trust": 60, "affinity": 40, "label": "friend", "note": "verify outsider throng"} for x in all_seven],
            "beliefs": None, "judgments": [], "places": [], "thought": None, "replace": False, "cues": None,
        })
        for k, x in enumerate(all_seven):
            s.call("place_at", x, line[1 + k // 2][0] + 0.4 * (k % 2), line[1 + k // 2][1] + (0.8 if k % 2 else -0.8))
            s.graph(x, {"wait": 300})
        src = shipped.replace("fn heed_capacity(a) {", f"fn heed_capacity(a) {{\n    if a.actor.id == {g} {{ return 2.0; }}", 1)
        assert src != shipped
        s.call("install_script", src)
        set_law(s, "heed_on", True)
        set_law(s, "outsider_parity", False)
        s.wait(lambda: own_laws(s.rows).get("heed_on") == "true" and own_laws(s.rows).get("outsider_parity") == "false", 10)
        c_off = probe_counts("off")
        s.expect("heed on, outsider_parity off: plain count sees 7 and relation count tests throng (>=5)",
                 c_off["plain7"] and c_off["rel5"], c_off)

        set_law(s, "outsider_parity", True)
        s.wait(lambda: own_laws(s.rows).get("outsider_parity") == "true", 10)
        c_on = probe_counts("on")
        s.expect("heed on, outsider_parity on: plain count still sees 7, relation count tests individuals only (<=2)",
                 c_on["plain7"] and not c_on["rel5"] and c_on["relle2"], c_on)
    finally:
        off_the_line(s, line, [g, m, u1, u2, *crowd])
        s.call("install_script", shipped, check=False)
        set_law(s, "outsider_parity", False, check=False)
        set_law(s, "heed_on", False, check=False)


SCENES["outsider"] = outsider

if __name__ == "__main__":
    raise SystemExit(main())
