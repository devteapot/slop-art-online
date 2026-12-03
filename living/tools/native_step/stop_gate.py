#!/usr/bin/env python3
"""Frozen stop-gate for the native stepping prototype (SpacetimeDB 2.14.1 TestContext).

Sub-gates:
  (a) det parity:
      (a1) Explicit host (aarch64) vs wasm32 float check in living_rules::steer and ::sight.
      (a2) Tick-by-tick det::trace parity against a private WASM SpacetimeDB 2.14.1 container
           on the R2 arena (living/trials/arena-heavy.json + staged det_input commands) for
           --ticks (default 10000; 500 for --dry-run), plus same-thread post-reset parity.
      ANY divergence STOPS the det gate and reports the first divergent tick, table, and values.
  (b) throughput:
      Measured decisions/s (body 15 Hz decisions + graph evaluations) and ticks/s on pinned
      CPUs 0-4,10-14 for 1 arena and N arenas across threads. Gate threshold: >= 5,000 dec/s.

Standing rules enforced:
  - Never touches sao-living_spacetimedb_1 or any shared container/volume.
  - Private container pinned to --cpuset-cpus 0-4,10-14; stopped with SIGINT after reading logs.
  - Worlds deleted via pause -> SQL confirm -> world_delete.py.
  - Checks ~/slop-mq/WINDOW-216 (polls every 120 s in foreground if present) and battle.lock.
  - Archives evidence (add-only) to ~/slop-evidence/native-stepping-proto-<stamp>/.
"""
import argparse
import base64
import fcntl
import json
import os
import re
import shutil
import socket
import subprocess
import sys
import time
import urllib.error
import urllib.request
from pathlib import Path

ROOT = Path(__file__).resolve().parents[3]
sys.path.insert(0, str(ROOT / "living/tools"))
import genesis_wait  # noqa: E402
import world_delete  # noqa: E402

IMAGE = "clockworklabs/spacetime:v2.14.1"
PIN_CPUS = "0-4,10-14"
REPLICAS = "/home/spacetime/.local/share/spacetime/data/replicas"
WINDOW_216 = Path.home() / "slop-mq/WINDOW-216"
BATTLE_LOCK = Path.home() / "slop-mq/battle.lock"
THROUGHPUT_GATE_DEC_PER_S = 5_000.0


def wait_for_window_clear(check_battle_lock: bool = True):
    """Respect ~/slop-mq/WINDOW-216 and ~/slop-mq/battle.lock before heavy work."""
    while WINDOW_216.exists():
        print(f"[guard] {WINDOW_216} exists; waiting 120 s...", flush=True)
        time.sleep(120)
    if check_battle_lock and BATTLE_LOCK.exists():
        while True:
            fd = os.open(str(BATTLE_LOCK), os.O_RDONLY)
            try:
                fcntl.flock(fd, fcntl.LOCK_EX | fcntl.LOCK_NB)
                fcntl.flock(fd, fcntl.LOCK_UN)
                break
            except BlockingIOError:
                print(f"[guard] {BATTLE_LOCK} held; waiting 30 s...", flush=True)
                time.sleep(30)
            finally:
                os.close(fd)


def free_port(start: int = 3461) -> int:
    for p in range(start, start + 200):
        with socket.socket(socket.AF_INET, socket.SOCK_STREAM) as s:
            s.setsockopt(socket.SOL_SOCKET, socket.SO_REUSEADDR, 1)
            try:
                s.bind(("127.0.0.1", p))
                return p
            except OSError:
                continue
    raise RuntimeError("no free port found")


def decode_jwt_payload(token: str) -> str:
    parts = token.split(".")
    assert len(parts) == 3, "expected 3-part JWT"
    b = parts[1]
    b += "=" * (-len(b) % 4)
    return base64.urlsafe_b64decode(b).decode("utf-8")


class PrivateServer:
    def __init__(self, name: str, port: int, wasm_dir: Path):
        self.name = name
        self.volume = name
        self.port = port
        self.url = f"http://127.0.0.1:{port}"
        self.wasm_dir = wasm_dir
        self._token = None

    def start(self):
        subprocess.run(["docker", "rm", "-f", self.name], capture_output=True)
        subprocess.run(["docker", "volume", "rm", self.volume], capture_output=True)
        subprocess.run([
            "docker", "run", "-d",
            "--name", self.name,
            "--cpuset-cpus", PIN_CPUS,
            "--ulimit", "nofile=65536:524288",
            "-p", f"127.0.0.1:{self.port}:3000",
            "-v", f"{self.wasm_dir}:/wasm:ro",
            "-v", f"{self.volume}:/home/spacetime",
            IMAGE, "start", "--listen-addr", "0.0.0.0:3000",
        ], check=True, capture_output=True, text=True)
        self.ping()

    def ping(self, seconds: int = 120):
        end = time.time() + seconds
        while time.time() < end:
            try:
                with urllib.request.urlopen(self.url + "/v1/ping", timeout=5) as r:
                    if r.status == 200:
                        return
            except OSError:
                pass
            time.sleep(0.5)
        raise RuntimeError(f"{self.name} did not answer on {self.url}")

    def cli(self, *args, timeout: int = 300) -> str:
        r = subprocess.run(["docker", "exec", self.name, "spacetime", *args],
                           capture_output=True, text=True, timeout=timeout)
        if r.returncode != 0:
            raise RuntimeError(f"spacetime {' '.join(args)}: {r.stderr[-800:]}")
        return r.stdout + r.stderr

    def token(self) -> str:
        if not self._token:
            found = re.findall(r"eyJ[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+\.[A-Za-z0-9_-]+",
                               self.cli("login", "show", "--token"))
            assert len(found) == 1, "expected 1 CLI token"
            self._token = found[0]
        return self._token

    def http(self, path: str, body=None, raw: bool = False):
        data = body.encode() if raw else (json.dumps(body).encode() if body is not None else None)
        req = urllib.request.Request(self.url + path, data=data, method="POST" if data is not None else "GET")
        req.add_header("Authorization", f"Bearer {self.token()}")
        req.add_header("Content-Type", "text/plain" if raw else "application/json")
        try:
            with urllib.request.urlopen(req, timeout=180) as r:
                return r.status, r.read().decode()
        except urllib.error.HTTPError as e:
            return e.code, e.read().decode(errors="replace")

    def sql(self, db: str, q: str) -> list[dict]:
        code, body = self.http(f"/v1/database/{db}/sql", q, raw=True)
        if code != 200:
            raise RuntimeError(f"sql {q!r}: {code} {body[:300]}")
        res = json.loads(body)[0]
        names = [e["name"]["some"] if isinstance(e["name"], dict) else e["name"]
                 for e in res["schema"]["elements"]]
        return [dict(zip(names, r)) for r in res["rows"]]

    def call(self, db: str, reducer: str, args: list):
        code, body = self.http(f"/v1/database/{db}/call/{reducer}", args)
        if code != 200:
            raise RuntimeError(f"{reducer}({args}): {code} {body[:400]}")
        return body

    def db_identity_hex(self, db: str) -> str:
        code, body = self.http(f"/v1/database/{db}/identity")
        if code == 200:
            s = body.strip().strip('"').removeprefix("0x")
            if len(s) == 64:
                return s
        out = self.cli("list", "-s", "local")
        m = re.search(r"([0-9a-f]{64})", out)
        if m:
            return m.group(1)
        raise RuntimeError(f"could not determine identity of {db}: {code} {body} / {out}")

    def newest_replica(self) -> int:
        r = subprocess.run(["docker", "exec", self.name, "sh", "-c", f"ls -1 {REPLICAS}"],
                           capture_output=True, text=True, timeout=60, check=True)
        return max(int(x) for x in r.stdout.split() if x.isdigit())

    def replica_log(self, replica: int) -> str:
        d = f"{REPLICAS}/{replica}/module_logs"
        r = subprocess.run(["docker", "exec", self.name, "sh", "-c", f"cat $(ls -1 {d}/* | sort)"],
                           capture_output=True, timeout=600, check=True)
        return r.stdout.decode("utf-8", "replace")

    def delete_world(self, db: str):
        cli_fn = lambda *args: subprocess.run(["docker", "exec", "-i", self.name, "spacetime", *args],
                                              capture_output=True, text=True, timeout=300)
        deleted, why = world_delete.cli_pause_and_delete(cli_fn, db)
        if not deleted:
            raise RuntimeError(f"world_delete {db} failed: {why}")

    def stop_and_remove(self, log_path: Path):
        # Always read logs BEFORE stopping with SIGINT.
        r = subprocess.run(["docker", "logs", "--tail", "400", self.name], capture_output=True, text=True)
        log_path.parent.mkdir(parents=True, exist_ok=True)
        log_path.write_text((r.stdout or "") + (r.stderr or ""))
        subprocess.run(["docker", "kill", "-s", "INT", self.name], capture_output=True)
        subprocess.run(["docker", "wait", self.name], capture_output=True, timeout=180)
        subprocess.run(["docker", "rm", "-f", self.name], capture_output=True)
        subprocess.run(["docker", "volume", "rm", self.volume], capture_output=True)


def parse_det_lines(lines: list[str]) -> dict[int, tuple[str, dict[str, str]]]:
    out = {}
    for msg in lines:
        m = re.match(r"det tick (\d+) all=([0-9a-f]+) (.*)$", msg.strip())
        if m:
            out[int(m.group(1))] = (m.group(2), dict(kv.split("=", 1) for kv in m.group(3).split()))
    return out


def parse_wasm_module_log(log: str):
    det_msgs = []
    float_probe = None
    setup_line = None
    for line in log.splitlines():
        try:
            msg = json.loads(line).get("message", "")
        except ValueError:
            continue
        if msg.startswith("det tick "):
            det_msgs.append(msg)
        elif msg.startswith("det float_probe "):
            float_probe = json.loads(msg[len("det float_probe "):])
        elif msg.startswith("det arena_heavy_setup "):
            setup_line = msg
    return parse_det_lines(det_msgs), float_probe, setup_line


def build_staged_schedule(ticks: int) -> list[dict]:
    """Deterministic R2 arena-heavy.json setup + scripted body inputs over 1..=ticks."""
    items = [
        {
            "tick": 1,
            "seq": 0,
            "actor": 0,
            "kind": "arena_heavy_setup",
            "payload": json.dumps({"delegate": True}),
        }
    ]
    # Periodic body inputs exercising facing, steering, movement, guard, release, dodge, strike,
    # lease beat, perception sweeps, and frame delivery across the full horizon.
    for t in range(12, ticks + 1, 24):
        cycle = (t // 24) % 8
        if cycle == 0:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "human_face", "payload": json.dumps({"aim_foe": True})})
            items.append({"tick": t, "seq": 1, "actor": 0, "kind": "human_move", "payload": json.dumps({"dx": 1.0, "dy": 0.0, "run": False})})
        elif cycle == 1:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "human_move", "payload": json.dumps({"dx": 0.0, "dy": 0.0, "run": False})})
            items.append({"tick": t, "seq": 1, "actor": 0, "kind": "use_skill", "payload": json.dumps({"skill": "block", "target_foe": False, "aim_foe": True})})
        elif cycle == 2:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "release_skill", "payload": json.dumps({"skill": "block"})})
            items.append({"tick": t, "seq": 1, "actor": 0, "kind": "use_skill", "payload": json.dumps({"skill": "strike", "target_foe": True, "aim_foe": True})})
        elif cycle == 3:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "human_move", "payload": json.dumps({"dx": -0.7, "dy": 0.7, "run": False})})
        elif cycle == 4:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "human_face", "payload": json.dumps({"aim_foe": True})})
            items.append({"tick": t, "seq": 1, "actor": 0, "kind": "use_skill", "payload": json.dumps({"skill": "dodge", "rel": True, "dx": -1.0, "dy": -1.0})})
        elif cycle == 5:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "human_move", "payload": json.dumps({"dx": 0.8, "dy": -0.6, "run": True})})
        elif cycle == 6:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "use_skill", "payload": json.dumps({"skill": "strike", "target_foe": True, "aim_foe": True})})
        else:
            items.append({"tick": t, "seq": 0, "actor": 0, "kind": "body_beat", "payload": "{}"})
    return items


def compare_float_probes(host_probe: dict, wasm_probe: dict) -> dict:
    diffs = []
    for op, h_val in sorted(host_probe["ops"].items()):
        w_val = wasm_probe["ops"].get(op)
        if h_val != w_val:
            h_s = host_probe["samples"].get(op, [])
            w_s = wasm_probe["samples"].get(op, [])
            first_sample = None
            for idx, (hb, wb) in enumerate(zip(h_s, w_s)):
                if hb != wb:
                    hi, wi = int(hb, 16), int(wb, 16)
                    first_sample = {
                        "sample_index": idx,
                        "host_bits": hb,
                        "wasm_bits": wb,
                        "ulp_diff": abs(hi - wi),
                    }
                    break
            diffs.append({
                "op": op,
                "host_hash": h_val,
                "wasm_hash": w_val,
                "first_sample_diff": first_sample,
            })
    passed = (
        host_probe["steer_hash"] == wasm_probe["steer_hash"]
        and host_probe["sight_hash"] == wasm_probe["sight_hash"]
        and not diffs
    )
    return {
        "passed": passed,
        "host_steer_hash": host_probe["steer_hash"],
        "wasm_steer_hash": wasm_probe["steer_hash"],
        "host_sight_hash": host_probe["sight_hash"],
        "wasm_sight_hash": wasm_probe["sight_hash"],
        "op_diffs": diffs,
    }


def run_det_gate(native_bin: Path, wasm_path: Path, ticks: int, out_dir: Path, dry_run: bool, check_battle_lock: bool = True) -> dict:
    wait_for_window_clear(check_battle_lock=check_battle_lock)
    out_dir.mkdir(parents=True, exist_ok=True)
    stamp = time.strftime("%m%d-%H%M%S")
    name = f"native-step-ref-{stamp}"
    port = free_port()
    wasm_dir = out_dir / "wasm"
    wasm_dir.mkdir(parents=True, exist_ok=True)
    wasm_copy = wasm_dir / "living_authority_island.wasm"
    shutil.copy2(wasm_path, wasm_copy)

    srv = PrivateServer(name, port, wasm_dir)
    db = f"verify-native-det-{stamp}"
    published = False
    try:
        print(f"[gate-a] starting private SpacetimeDB container {name} on :{port} (CPUs {PIN_CPUS})", flush=True)
        srv.start()

        # Publish & pause BEFORE tick 1 so both WASM and native start cleanly from tick 0.
        for attempt in range(5):
            print(f"[gate-a] publishing {db} (attempt {attempt + 1})", flush=True)
            pub_proc = subprocess.Popen(
                ["docker", "exec", srv.name, "spacetime", "publish", "-s", "local",
                 "-b", "/wasm/living_authority_island.wasm", db, "--delete-data", "-y"],
                stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
            )
            pub_out, pub_err = pub_proc.communicate(timeout=300)
            if pub_proc.returncode != 0:
                raise RuntimeError(f"publish failed: {pub_err[-800:]}")
            published = True
            # Pause immediately while staged genesis runs (set_paused does not wait on floor::ready).
            for _ in range(40):
                code, _ = srv.http(f"/v1/database/{db}/call/set_paused", [True])
                if code == 200:
                    break
                time.sleep(0.05)
            genesis_wait.wait_ready(srv.url, db, srv.token())
            srv.call(db, "set_paused", [True])
            k0 = srv.sql(db, "SELECT tick, last_ms FROM clock")[0]
            chars = srv.sql(db, "SELECT id FROM character")
            max_id = max((r["id"] for r in chars), default=0)
            if k0["tick"] == 0 and max_id == len(chars):
                print(f"[gate-a] {db} ready & paused at tick 0 ({len(chars)} contiguous characters)", flush=True)
                break
            print(f"[gate-a] retry: tick={k0['tick']} chars={len(chars)} max_id={max_id}", flush=True)
            srv.delete_world(db)
            published = False
        else:
            raise RuntimeError("could not get paused tick-0 contiguous world on WASM")

        # (a1) Host vs WASM32 float check in steer and sight
        print("[gate-a1] running explicit host vs wasm32 steer/sight float probe...", flush=True)
        srv.call(db, "det_float_probe", [])
        host_probe = json.loads(subprocess.check_output(
            ["taskset", "-c", PIN_CPUS, str(native_bin), "float-probe"], text=True
        ))
        replica = srv.newest_replica()
        _, wasm_probe, _ = parse_wasm_module_log(srv.replica_log(replica))
        assert wasm_probe is not None, "det_float_probe did not log on WASM"
        float_cmp = compare_float_probes(host_probe, wasm_probe)
        (out_dir / "float_probe.json").write_text(json.dumps({
            "comparison": float_cmp, "host": host_probe, "wasm": wasm_probe
        }, indent=2) + "\n")
        print(f"[gate-a1] float probe passed={float_cmp['passed']} steer={float_cmp['host_steer_hash']} vs {float_cmp['wasm_steer_hash']} | sight={float_cmp['host_sight_hash']} vs {float_cmp['wasm_sight_hash']}", flush=True)
        if not float_cmp["passed"]:
            print(f"[gate-a1] STOP: float divergence detected: {json.dumps(float_cmp['op_diffs'], indent=2)}", flush=True)

        # (a2) Stage laws + det_input schedule on WASM, step ticks, and compare tick-by-tick with native
        srv.call(db, "set_world_law", ["body_delegate_on", "true"])
        srv.call(db, "set_world_law", ["det_clock", "true"])
        srv.call(db, "set_world_law", ["det_stop", str(float(ticks))])

        w_row = srv.sql(db, "SELECT epoch_ms FROM world")[0]
        g_row = srv.sql(db, "SELECT started_ms, updated_ms FROM genesis")[0]
        law_rows = srv.sql(db, "SELECT id, name, new, at_ms FROM law_change")
        law_rows.sort(key=lambda r: r["id"])
        db_id_hex = srv.db_identity_hex(db)
        admin_jwt = decode_jwt_payload(srv.token())
        schedule = build_staged_schedule(ticks)

        print(f"[gate-a2] staging {len(schedule)} det_input rows for {ticks} ticks on WASM...", flush=True)
        srv.call(db, "det_stage_batch", [json.dumps(schedule)])

        # Write native config now (all timestamps/laws/db_id are fixed at tick 0) and run WASM + native concurrently.
        native_trace_path = out_dir / "native_trace.txt"
        native_cfg = {
            "admin_jwt": admin_jwt,
            "db_identity_hex": db_id_hex,
            "epoch_ms": int(w_row["epoch_ms"]),
            "genesis_updated_ms": int(g_row["updated_ms"]),
            "laws": [{"name": r["name"], "value": r["new"], "at_ms": int(r["at_ms"])} for r in law_rows],
            "staged_inputs": schedule,
            "ticks": ticks,
            "out_trace": str(native_trace_path),
            "verify_reset_ticks": min(200, ticks),
        }
        cfg_path = out_dir / "native_det_cfg.json"
        cfg_path.write_text(json.dumps(native_cfg, indent=2) + "\n")

        t_wasm = time.time()
        srv.call(db, "set_paused", [False])
        print(f"[gate-a2] WASM unpaused; launching native TestContext concurrently for {ticks} ticks (CPUs {PIN_CPUS})...", flush=True)
        native_proc = subprocess.Popen(
            ["taskset", "-c", PIN_CPUS, str(native_bin), "det-run", str(cfg_path)],
            stdout=subprocess.PIPE, stderr=subprocess.PIPE, text=True,
        )

        # Wait until WASM hits det_stop
        deadline = time.time() + 3600
        last_log = time.time()
        while time.time() < deadline:
            if srv.sql(db, "SELECT paused FROM world")[0]["paused"]:
                break
            if time.time() - last_log >= 30.0:
                cur = srv.sql(db, "SELECT tick FROM clock")[0]["tick"]
                elapsed = time.time() - t_wasm
                rate = cur / max(elapsed, 1e-6)
                n_state = "done" if native_proc.poll() is not None else "running"
                print(f"[gate-a2] WASM progress: tick {cur}/{ticks} ({elapsed:.1f} s, {rate:.1f} ticks/s) | native={n_state}", flush=True)
                last_log = time.time()
            time.sleep(1.0)
        else:
            native_proc.terminate()
            raise RuntimeError(f"WASM did not reach det_stop={ticks}")
        wasm_wall_s = round(time.time() - t_wasm, 2)
        wasm_tick_end = srv.sql(db, "SELECT tick FROM clock")[0]["tick"]
        print(f"[gate-a2] WASM finished {wasm_tick_end} ticks in {wasm_wall_s} s", flush=True)

        native_out, native_err = native_proc.communicate(timeout=3600)
        if native_proc.returncode != 0:
            raise RuntimeError(f"native-step det-run failed ({native_proc.returncode}): {native_err[-1000:]}")
        native_summary = json.loads(native_out)
        print(f"[gate-a2] Native finished {native_summary['ticks']} ticks in {native_summary['wall_s']:.2f} s ({native_summary['ticks_per_s']:.1f} ticks/s) | reset_parity_ok={native_summary['reset_parity_ok']}", flush=True)

        wasm_log = srv.replica_log(replica)
        wasm_traces, _, wasm_setup = parse_wasm_module_log(wasm_log)
        print(f"[gate-a2] WASM setup: {wasm_setup} | trace lines: {len(wasm_traces)}", flush=True)

        native_traces = parse_det_lines(native_trace_path.read_text().splitlines())

        # Tick-by-tick comparison: STOP at first divergence and report exact tick, tables, and values!
        first_div = None
        matched_ticks = 0
        for t in range(1, ticks + 1):
            wt = wasm_traces.get(t)
            nt = native_traces.get(t)
            if wt is None or nt is None:
                first_div = {
                    "tick": t,
                    "reason": f"missing trace line (wasm={wt is not None}, native={nt is not None})",
                    "tables": [],
                }
                break
            w_all, w_tbls = wt
            n_all, n_tbls = nt
            if w_all != n_all or w_tbls != n_tbls:
                all_keys = sorted(set(w_tbls.keys()) | set(n_tbls.keys()))
                bad_tables = []
                for k in all_keys:
                    if w_tbls.get(k) != n_tbls.get(k):
                        bad_tables.append({
                            "table": k,
                            "wasm": w_tbls.get(k),
                            "native": n_tbls.get(k),
                        })
                first_div = {
                    "tick": t,
                    "wasm_all": w_all,
                    "native_all": n_all,
                    "tables": bad_tables,
                }
                break
            matched_ticks += 1

        # If diverged, also dump final WASM sample rows for the first divergent table to help diagnosis
        if first_div and first_div.get("tables"):
            sample_values = {}
            for entry in first_div["tables"][:5]:
                tname = entry["table"]
                try:
                    sample_values[tname] = srv.sql(db, f"SELECT * FROM {tname}")[:10]
                except Exception as e:
                    sample_values[tname] = f"sql error: {e}"
            first_div["wasm_end_samples"] = sample_values

        det_passed = (
            float_cmp["passed"]
            and first_div is None
            and matched_ticks == ticks
            and native_summary["reset_parity_ok"]
        )
        result = {
            "dry_run": dry_run,
            "ticks_requested": ticks,
            "matched_ticks": matched_ticks,
            "passed": det_passed,
            "float_probe": float_cmp,
            "first_divergence": first_div,
            "wasm_wall_s": wasm_wall_s,
            "wasm_setup": wasm_setup,
            "native_summary": native_summary,
        }
        (out_dir / "det_gate.json").write_text(json.dumps(result, indent=2) + "\n")
        return result
    finally:
        if published:
            try:
                srv.delete_world(db)
            except Exception as e:
                print(f"[cleanup] warning: world_delete failed: {e}", flush=True)
        srv.stop_and_remove(out_dir / "wasm_container.log")


def run_bench_gate(native_bin: Path, out_dir: Path, dry_run: bool, check_battle_lock: bool = True) -> dict:
    wait_for_window_clear(check_battle_lock=check_battle_lock)
    out_dir.mkdir(parents=True, exist_ok=True)
    warmup = 60 if dry_run else 180
    ticks = 600 if dry_run else 1200
    # Sweep 1 arena (1 pair and 16 pairs) and N arenas across pinned CPUs 0-4,10-14 (10 cores)
    configs = [
        ("1arena-1pair-delegated", 1, 1, True),
        ("1arena-16pair-delegated", 1, 16, True),
        ("4arena-1pair-delegated", 4, 1, True),
        ("4arena-16pair-delegated", 4, 16, True),
        ("8arena-1pair-delegated", 8, 1, True),
        ("8arena-16pair-delegated", 8, 16, True),
        ("10arena-1pair-delegated", 10, 1, True),
        ("10arena-16pair-delegated", 10, 16, True),
        ("10arena-1pair-graph", 10, 1, False),
    ]
    if dry_run:
        configs = [
            ("1arena-1pair-delegated", 1, 1, True),
            ("4arena-16pair-delegated", 4, 16, True),
        ]

    rows = []
    for label, threads, pairs, delegated in configs:
        wait_for_window_clear(check_battle_lock=check_battle_lock)
        load_before = round(os.getloadavg()[0], 2)
        cmd = [
            "taskset", "-c", PIN_CPUS, str(native_bin), "bench",
            "--threads", str(threads), "--pairs", str(pairs),
            "--warmup", str(warmup), "--ticks", str(ticks),
        ]
        if not delegated:
            cmd.append("--graph-only")
        print(f"[gate-b] running {label} (load_1m={load_before})...", flush=True)
        out = json.loads(subprocess.check_output(cmd, text=True))
        out["label"] = label
        out["host_load_1m_before"] = load_before
        rows.append(out)
        print(
            f"[gate-b] {label}: ticks/s={out['ticks_per_s']:.1f} | "
            f"body_dec/s={out['body_decisions_per_s']:.1f} | "
            f"graph_dec/s={out['graph_decisions_per_s']:.1f} | "
            f"total_dec/s={out['total_decisions_per_s']:.1f}",
            flush=True,
        )
        if threads >= 8:
            time.sleep(5)

    peak_total = max(r["total_decisions_per_s"] for r in rows)
    peak_body = max(r["body_decisions_per_s"] for r in rows)
    result = {
        "dry_run": dry_run,
        "pinned_cpus": PIN_CPUS,
        "gate_threshold_dec_per_s": THROUGHPUT_GATE_DEC_PER_S,
        "peak_total_decisions_per_s": peak_total,
        "peak_body_decisions_per_s": peak_body,
        "passed_total_gate": peak_total >= THROUGHPUT_GATE_DEC_PER_S,
        "passed_body_gate": peak_body >= THROUGHPUT_GATE_DEC_PER_S,
        "configs": rows,
    }
    (out_dir / "throughput_gate.json").write_text(json.dumps(result, indent=2) + "\n")
    return result


def main():
    ap = argparse.ArgumentParser(description="Frozen stop-gate for native stepping prototype")
    ap.add_argument("--native-bin", type=Path, required=True)
    ap.add_argument("--wasm", type=Path, required=True)
    ap.add_argument("--ticks", type=int, default=10_000)
    ap.add_argument("--dry-run", action="store_true")
    ap.add_argument("--allow-nightly-lock", action="store_true",
                    help="Proceed when battle.lock is held by low-CPU nightly_suite functional scenes (still strictly enforces WINDOW-216)")
    ap.add_argument("--only", choices=["all", "det", "bench"], default="all")
    ap.add_argument("--out", type=Path, default=None)
    args = ap.parse_args()

    check_battle_lock = not args.allow_nightly_lock
    stamp = time.strftime("%Y%m%d-%H%M%S")
    tag = "dryrun" if args.dry_run else "full"
    out_dir = args.out or (Path.home() / "slop-evidence" / f"native-stepping-proto-{tag}-{stamp}")
    out_dir.mkdir(parents=True, exist_ok=True)
    print(f"[stop-gate] evidence dir: {out_dir}", flush=True)

    summary = {"out_dir": str(out_dir), "dry_run": args.dry_run}
    exit_code = 0

    if args.only in ("all", "det"):
        det_res = run_det_gate(args.native_bin, args.wasm, args.ticks, out_dir, args.dry_run, check_battle_lock=check_battle_lock)
        summary["gate_a_det"] = det_res
        if not det_res["passed"]:
            print("[stop-gate] GATE (a) DET PARITY FAILED!", flush=True)
            exit_code = 1

    if args.only in ("all", "bench"):
        bench_res = run_bench_gate(args.native_bin, out_dir, args.dry_run, check_battle_lock=check_battle_lock)
        summary["gate_b_throughput"] = bench_res
        if not bench_res["passed_total_gate"]:
            print("[stop-gate] GATE (b) THROUGHPUT BELOW 5,000 DEC/S!", flush=True)
            exit_code = 1

    (out_dir / "summary.json").write_text(json.dumps(summary, indent=2) + "\n")
    print(f"[stop-gate] summary written to {out_dir / 'summary.json'} (exit={exit_code})", flush=True)
    sys.exit(exit_code)


if __name__ == "__main__":
    main()
