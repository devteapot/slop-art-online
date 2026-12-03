#!/usr/bin/env python3
"""Frozen stop-rule guard for Neural-Body Round 2 (docs/NEURAL_BODY_ROUND2.md §2).

Enforces every frozen stop rule in code, including Round 2's mandatory no-refund /
suicide-exploit check (`STOP_REFUND_EXPLOIT`), single-shot `ep11`–`ep20` evaluation lock
(`STOP_EVAL_REUSE`), all-8 perception-parity laws check (`STOP_REPLAY_DIVERGENCE`), and
`WINDOW-216` gate (`STOP_WINDOW_216`). Dry-run via `--dry-run-stops` before the first step.
"""
import argparse
import fcntl
import hashlib
import json
import os
import shutil
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
BATTLE_LOCK = Path.home() / "slop-mq" / "battle.lock"
WINDOW_216 = Path.home() / "slop-mq" / "WINDOW-216"

PARITY_LAWS = [
    "perceived_threat_on",
    "perceived_can_on",
    "perceived_sound_on",
    "perceived_commotion_on",
    "perceived_holds_on",
    "perceived_private_on",
    "outsider_parity",
    "prompt_parity",
]

# Frozen thresholds.
MIN_FREE_MEM_GIB = 40.0
MIN_FREE_DISK_GIB = 60.0
MAX_CAPTURE_MIB = 512.0
MAX_DECISION_P95_MS = 50.0
MAX_LAPSE_SHARE = 0.05
MAX_TOO_MANY_INPUTS_SHARE = 0.10
MAX_COLLECTED_DECISIONS = 160_000
MAX_TRAIN_EPOCHS = 40
MAX_EVAL_EPISODES = 10


class StopRuleViolation(RuntimeError):
    def __init__(self, code: str, detail: str):
        self.code = code
        self.detail = detail
        super().__init__(f"{code}: {detail}")


def check_window_216(window_active: bool | None = None):
    """STOP_WINDOW_216: never start builds or heavy runs while ~/slop-mq/WINDOW-216 exists."""
    active = WINDOW_216.exists() if window_active is None else window_active
    if active:
        raise StopRuleViolation("STOP_WINDOW_216", f"{WINDOW_216} is active; clean 216 measurement window in progress")


def wait_for_window_216():
    """Poll every 2 minutes in the foreground until ~/slop-mq/WINDOW-216 disappears."""
    while WINDOW_216.exists():
        print(f"[guard] {WINDOW_216} exists; waiting 120s before re-checking...", flush=True)
        time.sleep(120)


def check_no_cuda():
    """STOP_BUDGET_CAP: CPU-only Round 2 — forbid CUDA modules/env."""
    for mod in ("torch", "cupy", "numba.cuda"):
        if mod in sys.modules:
            raise StopRuleViolation("STOP_BUDGET_CAP", f"forbidden GPU module imported: {mod}")
    if os.environ.get("LIVING_BODY_ALLOW_CUDA") == "1":
        raise StopRuleViolation("STOP_BUDGET_CAP", "CUDA explicitly requested in CPU-only Round 2")


def check_battle_lock(lock_path: Path = BATTLE_LOCK):
    """STOP_BUDGET_CAP: never run measurements while ~/slop-mq/battle.lock is held."""
    if not lock_path.exists():
        return
    with lock_path.open("r+") as f:
        try:
            fcntl.flock(f.fileno(), fcntl.LOCK_EX | fcntl.LOCK_NB)
            fcntl.flock(f.fileno(), fcntl.LOCK_UN)
        except BlockingIOError:
            raise StopRuleViolation("STOP_BUDGET_CAP", f"{lock_path} is currently held by another measurement")


def mem_available_gib() -> float:
    with open("/proc/meminfo") as f:
        for line in f:
            if line.startswith("MemAvailable:"):
                return int(line.split()[1]) / (1024.0 * 1024.0)
    return 0.0


def disk_free_gib(path: Path = Path.home()) -> float:
    st = shutil.disk_usage(path)
    return st.free / (1024.0 ** 3)


def dir_size_mib(path: Path) -> float:
    if not path.exists():
        return 0.0
    total = 0
    for p in path.rglob("*"):
        if p.is_file():
            total += p.stat().st_size
    return total / (1024.0 * 1024.0)


def check_resources(
    capture_dir: Path | None = None,
    mem_gib: float | None = None,
    disk_gib: float | None = None,
    cap_mib: float | None = None,
):
    """STOP_RESOURCE: enforce memory >= 40 GiB, disk >= 60 GiB, capture <= 512 MiB."""
    m = mem_available_gib() if mem_gib is None else mem_gib
    if m < MIN_FREE_MEM_GIB:
        raise StopRuleViolation("STOP_RESOURCE", f"MemAvailable {m:.1f} GiB < {MIN_FREE_MEM_GIB} GiB floor")
    d = disk_free_gib() if disk_gib is None else disk_gib
    if d < MIN_FREE_DISK_GIB:
        raise StopRuleViolation("STOP_RESOURCE", f"Free disk {d:.1f} GiB < {MIN_FREE_DISK_GIB} GiB floor")
    if capture_dir is not None or cap_mib is not None:
        c = dir_size_mib(capture_dir) if cap_mib is None else cap_mib
        if c > MAX_CAPTURE_MIB:
            raise StopRuleViolation("STOP_RESOURCE", f"Capture dir {c:.1f} MiB > {MAX_CAPTURE_MIB} MiB limit")


def check_plumbing_encounters(replicate_exposures: list[int]):
    """STOP_NO_ENCOUNTER: stop after 2 replicates if neither yields >= 1 exposure."""
    if len(replicate_exposures) >= 2 and all(e < 1 for e in replicate_exposures[:2]):
        raise StopRuleViolation(
            "STOP_NO_ENCOUNTER",
            f"first two replicates yielded {replicate_exposures[:2]} scoreable exposures (< 1)",
        )


def check_plan_and_hashes(
    plan_path: Path,
    expected_plan_sha: str,
    skills_sha: str,
    expected_skills_sha: str,
):
    """STOP_HASH_MISMATCH: verify frozen plan SHA-256 and skills.rhai SHA-256."""
    actual_plan = hashlib.sha256(plan_path.read_bytes()).hexdigest()
    if actual_plan != expected_plan_sha:
        raise StopRuleViolation("STOP_HASH_MISMATCH", f"plan hash {actual_plan[:12]} != expected {expected_plan_sha[:12]}")
    if skills_sha != expected_skills_sha:
        raise StopRuleViolation("STOP_HASH_MISMATCH", f"skills.rhai hash {skills_sha[:12]} != expected {expected_skills_sha[:12]}")


def check_leakage(body_tests_ok: bool, leaked_frames: int = 0, ast_priv_kept: int = 0):
    """STOP_LEAKAGE: fail on body unit tests (leakage/permutation/mask), leaked frames, or AST-privileged teachers."""
    if not body_tests_ok:
        raise StopRuleViolation("STOP_LEAKAGE", "body::{encode,policy,net}::tests failed")
    if leaked_frames > 0:
        raise StopRuleViolation("STOP_LEAKAGE", f"detected {leaked_frames} leaked perception frames")
    if ast_priv_kept > 0:
        raise StopRuleViolation("STOP_LEAKAGE", f"AST-privileged teacher graphs were not excluded ({ast_priv_kept})")


def check_replay_and_laws(
    hash_a: str,
    hash_b: str,
    body_delegate_on: bool = True,
    parity_laws_on: list[str] | None = None,
    fov_on: bool = False,
    expected_fov_on: bool = False,
):
    """STOP_REPLAY_DIVERGENCE: deterministic forward pass & all 8 phase-1 parity laws check."""
    if hash_a != hash_b:
        raise StopRuleViolation("STOP_REPLAY_DIVERGENCE", f"deterministic forward-pass hash {hash_a} != {hash_b}")
    if not body_delegate_on:
        raise StopRuleViolation("STOP_REPLAY_DIVERGENCE", "body_delegate_on law drifted off")
    if fov_on != expected_fov_on:
        raise StopRuleViolation("STOP_REPLAY_DIVERGENCE", f"fov_on={fov_on} != expected {expected_fov_on}")
    laws_set = set(parity_laws_on if parity_laws_on is not None else PARITY_LAWS)
    missing = [l for l in PARITY_LAWS if l not in laws_set]
    if missing:
        raise StopRuleViolation("STOP_REPLAY_DIVERGENCE", f"missing phase-1 parity laws: {missing}")


def check_timing_and_inputs(
    decision_p95_ms: float,
    epochs: int,
    lapses: int,
    total_calls: int,
    too_many_inputs: int,
):
    """STOP_BUDGET_MISS: check decision loop p95, lease lapse share, input-bucket refusals."""
    if decision_p95_ms > MAX_DECISION_P95_MS:
        raise StopRuleViolation("STOP_BUDGET_MISS", f"decision p95 {decision_p95_ms:.1f} ms > {MAX_DECISION_P95_MS} ms")
    if epochs > 0 and (lapses / epochs) > MAX_LAPSE_SHARE:
        raise StopRuleViolation("STOP_BUDGET_MISS", f"lease lapses {lapses}/{epochs} ({100*lapses/epochs:.1f}%) > {100*MAX_LAPSE_SHARE:.0f}%")
    if total_calls > 0 and (too_many_inputs / total_calls) > MAX_TOO_MANY_INPUTS_SHARE:
        raise StopRuleViolation("STOP_BUDGET_MISS", f"too_many_inputs {too_many_inputs}/{total_calls} ({100*too_many_inputs/total_calls:.1f}%) > {100*MAX_TOO_MANY_INPUTS_SHARE:.0f}%")


def check_budgets(decisions: int = 0, epochs: int = 0, eval_episodes: int = 0):
    """STOP_BUDGET_CAP: hard caps on collection, training, and evaluation budgets."""
    check_no_cuda()
    if decisions > MAX_COLLECTED_DECISIONS:
        raise StopRuleViolation("STOP_BUDGET_CAP", f"collected decisions {decisions} > {MAX_COLLECTED_DECISIONS}")
    if epochs > MAX_TRAIN_EPOCHS:
        raise StopRuleViolation("STOP_BUDGET_CAP", f"training epochs {epochs} > {MAX_TRAIN_EPOCHS}")
    if eval_episodes > MAX_EVAL_EPISODES:
        raise StopRuleViolation("STOP_BUDGET_CAP", f"eval episodes {eval_episodes} > {MAX_EVAL_EPISODES}")


def check_no_refund_and_suicide_exploit(
    mid_episode_admin_heals: int = 0,
    mid_episode_teleports: int = 0,
    unexplained_hp_jumps: int = 0,
    respawn_after_death: bool = False,
    early_death_score: float = -1.0,
    survive_score: float = 1.0,
):
    """STOP_REFUND_EXPLOIT: ban mid-episode admin heals, teleports, unexplained HP jumps,
    respawn into an episode, or any scoring where early death beats surviving."""
    if mid_episode_admin_heals > 0:
        raise StopRuleViolation("STOP_REFUND_EXPLOIT", f"mid-episode admin_set_vitals called {mid_episode_admin_heals} times")
    if mid_episode_teleports > 0:
        raise StopRuleViolation("STOP_REFUND_EXPLOIT", f"mid-episode place_at called {mid_episode_teleports} times")
    if unexplained_hp_jumps > 0:
        raise StopRuleViolation("STOP_REFUND_EXPLOIT", f"detected {unexplained_hp_jumps} unexplained mid-episode HP jumps (> +2 HP without heal)")
    if respawn_after_death:
        raise StopRuleViolation("STOP_REFUND_EXPLOIT", "dead subject respawned or became alive mid-episode")
    if early_death_score >= survive_score:
        raise StopRuleViolation(
            "STOP_REFUND_EXPLOIT",
            f"suicide-exploit check failed: early death score {early_death_score} >= survive score {survive_score}",
        )


def check_single_shot_eval_lock(lock_file: Path, acquire: bool = False, metadata: dict | None = None):
    """STOP_EVAL_REUSE: enforce single-shot discipline on held-out ep11-ep20."""
    if lock_file.exists():
        raise StopRuleViolation("STOP_EVAL_REUSE", f"held-out ep11-ep20 already locked/consumed at {lock_file}")
    if acquire:
        lock_file.parent.mkdir(parents=True, exist_ok=True)
        payload = {"locked_at": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()), **(metadata or {})}
        # Atomic exclusive creation so concurrent invocations cannot bypass the lock.
        fd = os.open(str(lock_file), os.O_CREAT | os.O_EXCL | os.O_WRONLY, 0o444)
        with os.fdopen(fd, "w") as f:
            f.write(json.dumps(payload, indent=2) + "\n")


def dry_run_stops(out_path: Path | None = None) -> dict:
    """Deliberately trip EVERY frozen Round 2 stop rule and verify each raises the expected code."""
    tmp_plan = Path("/tmp/nb_r2_guard_dummy_plan.json")
    tmp_lock = Path("/tmp/nb_r2_guard_dummy_eval.lock")
    tmp_plan.write_text('{"plan":"dummy"}\n')
    tmp_lock.write_text('{"locked":true}\n')
    dummy_sha = hashlib.sha256(tmp_plan.read_bytes()).hexdigest()

    cases = [
        ("STOP_WINDOW_216", lambda: check_window_216(window_active=True)),
        ("STOP_NO_ENCOUNTER", lambda: check_plumbing_encounters([0, 0])),
        ("STOP_LEAKAGE_TESTS", lambda: check_leakage(False, 0, 0)),
        ("STOP_LEAKAGE_FRAME", lambda: check_leakage(True, 3, 0)),
        ("STOP_LEAKAGE_AST_PRIV", lambda: check_leakage(True, 0, 1)),
        ("STOP_HASH_MISMATCH_PLAN", lambda: check_plan_and_hashes(tmp_plan, "0" * 64, "a" * 64, "a" * 64)),
        ("STOP_HASH_MISMATCH_SKILLS", lambda: check_plan_and_hashes(tmp_plan, dummy_sha, "a" * 64, "b" * 64)),
        ("STOP_REPLAY_DIVERGENCE_HASH", lambda: check_replay_and_laws("abc", "def", True, PARITY_LAWS, False, False)),
        ("STOP_REPLAY_DIVERGENCE_LAW", lambda: check_replay_and_laws("abc", "abc", False, PARITY_LAWS, False, False)),
        ("STOP_REPLAY_DIVERGENCE_PARITY", lambda: check_replay_and_laws("abc", "abc", True, PARITY_LAWS[:-1], False, False)),
        ("STOP_REPLAY_DIVERGENCE_FOV", lambda: check_replay_and_laws("abc", "abc", True, PARITY_LAWS, True, False)),
        ("STOP_BUDGET_MISS_P95", lambda: check_timing_and_inputs(65.0, 10, 0, 100, 0)),
        ("STOP_BUDGET_MISS_LAPSE", lambda: check_timing_and_inputs(5.0, 10, 1, 100, 0)),
        ("STOP_BUDGET_MISS_INPUTS", lambda: check_timing_and_inputs(5.0, 10, 0, 100, 15)),
        ("STOP_RESOURCE_MEM", lambda: check_resources(mem_gib=30.0, disk_gib=90.0, cap_mib=10.0)),
        ("STOP_RESOURCE_DISK", lambda: check_resources(mem_gib=80.0, disk_gib=45.0, cap_mib=10.0)),
        ("STOP_RESOURCE_CAPTURE", lambda: check_resources(mem_gib=80.0, disk_gib=90.0, cap_mib=600.0)),
        ("STOP_BUDGET_CAP_DECISIONS", lambda: check_budgets(decisions=200_000)),
        ("STOP_BUDGET_CAP_EPOCHS", lambda: check_budgets(epochs=50)),
        ("STOP_BUDGET_CAP_EVAL", lambda: check_budgets(eval_episodes=12)),
        ("STOP_REFUND_EXPLOIT_HEAL", lambda: check_no_refund_and_suicide_exploit(mid_episode_admin_heals=1)),
        ("STOP_REFUND_EXPLOIT_TELEPORT", lambda: check_no_refund_and_suicide_exploit(mid_episode_teleports=1)),
        ("STOP_REFUND_EXPLOIT_HP_JUMP", lambda: check_no_refund_and_suicide_exploit(unexplained_hp_jumps=1)),
        ("STOP_REFUND_EXPLOIT_RESPAWN", lambda: check_no_refund_and_suicide_exploit(respawn_after_death=True)),
        ("STOP_REFUND_EXPLOIT_SUICIDE", lambda: check_no_refund_and_suicide_exploit(early_death_score=1.0, survive_score=0.5)),
        ("STOP_EVAL_REUSE", lambda: check_single_shot_eval_lock(tmp_lock, acquire=False)),
    ]

    expected_codes = {
        "STOP_WINDOW_216": "STOP_WINDOW_216",
        "STOP_NO_ENCOUNTER": "STOP_NO_ENCOUNTER",
        "STOP_LEAKAGE_TESTS": "STOP_LEAKAGE",
        "STOP_LEAKAGE_FRAME": "STOP_LEAKAGE",
        "STOP_LEAKAGE_AST_PRIV": "STOP_LEAKAGE",
        "STOP_HASH_MISMATCH_PLAN": "STOP_HASH_MISMATCH",
        "STOP_HASH_MISMATCH_SKILLS": "STOP_HASH_MISMATCH",
        "STOP_REPLAY_DIVERGENCE_HASH": "STOP_REPLAY_DIVERGENCE",
        "STOP_REPLAY_DIVERGENCE_LAW": "STOP_REPLAY_DIVERGENCE",
        "STOP_REPLAY_DIVERGENCE_PARITY": "STOP_REPLAY_DIVERGENCE",
        "STOP_REPLAY_DIVERGENCE_FOV": "STOP_REPLAY_DIVERGENCE",
        "STOP_BUDGET_MISS_P95": "STOP_BUDGET_MISS",
        "STOP_BUDGET_MISS_LAPSE": "STOP_BUDGET_MISS",
        "STOP_BUDGET_MISS_INPUTS": "STOP_BUDGET_MISS",
        "STOP_RESOURCE_MEM": "STOP_RESOURCE",
        "STOP_RESOURCE_DISK": "STOP_RESOURCE",
        "STOP_RESOURCE_CAPTURE": "STOP_RESOURCE",
        "STOP_BUDGET_CAP_DECISIONS": "STOP_BUDGET_CAP",
        "STOP_BUDGET_CAP_EPOCHS": "STOP_BUDGET_CAP",
        "STOP_BUDGET_CAP_EVAL": "STOP_BUDGET_CAP",
        "STOP_REFUND_EXPLOIT_HEAL": "STOP_REFUND_EXPLOIT",
        "STOP_REFUND_EXPLOIT_TELEPORT": "STOP_REFUND_EXPLOIT",
        "STOP_REFUND_EXPLOIT_HP_JUMP": "STOP_REFUND_EXPLOIT",
        "STOP_REFUND_EXPLOIT_RESPAWN": "STOP_REFUND_EXPLOIT",
        "STOP_REFUND_EXPLOIT_SUICIDE": "STOP_REFUND_EXPLOIT",
        "STOP_EVAL_REUSE": "STOP_EVAL_REUSE",
    }

    results = []
    all_ok = True
    for name, fn in cases:
        want = expected_codes[name]
        try:
            fn()
            results.append({"case": name, "tripped": False, "error": "did not raise"})
            all_ok = False
        except StopRuleViolation as e:
            ok = e.code == want
            results.append({"case": name, "tripped": True, "code": e.code, "detail": e.detail, "ok": ok})
            if not ok:
                all_ok = False

    tmp_plan.unlink(missing_ok=True)
    tmp_lock.unlink(missing_ok=True)

    live = {"mem_available_gib": round(mem_available_gib(), 2), "disk_free_gib": round(disk_free_gib(), 2)}
    try:
        check_window_216()
        check_resources()
        check_no_cuda()
        check_battle_lock()
        live["healthy"] = True
    except StopRuleViolation as e:
        live["healthy"] = False
        live["violation"] = str(e)

    report = {"all_stops_tripped": all_ok, "count": len(results), "cases": results, "live_host": live}
    if out_path:
        out_path.parent.mkdir(parents=True, exist_ok=True)
        out_path.write_text(json.dumps(report, indent=2) + "\n")
    return report


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--dry-run-stops", action="store_true", help="trip every frozen Round 2 stop rule")
    ap.add_argument("--out", type=Path, help="write JSON report")
    a = ap.parse_args()
    if a.dry_run_stops:
        rep = dry_run_stops(a.out)
        print(json.dumps({"all_stops_tripped": rep["all_stops_tripped"], "count": rep["count"], "live_host": rep["live_host"]}, indent=2))
        return 0 if rep["all_stops_tripped"] else 1
    check_window_216()
    check_resources()
    check_no_cuda()
    check_battle_lock()
    print(json.dumps({"healthy": True, "mem_available_gib": round(mem_available_gib(), 2), "disk_free_gib": round(disk_free_gib(), 2)}))
    return 0


if __name__ == "__main__":
    sys.exit(main())
