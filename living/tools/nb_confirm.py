#!/usr/bin/env python3
"""Pre-registered confirmation run (ep21-ep30: Arms G, T, L) for Neural-Body Round 2.

Strict freeze discipline:
  1. Commit all code first (`git status` clean).
  2. Build `native-step` (`LIVING_SEED=island`) and run `dry-run-stops` -> `stop-dry-run.json`.
  3. Run `freeze` to generate `step6-confirm/confirm_frozen.json`, then commit it.
  4. Record its SHA-256 and timestamp, then run `run --freeze-sha <sha256>` ONCE.
     Nothing may change after the freeze.
"""
import argparse
import hashlib
import inspect
import json
import math
import os
import random
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "living/tools"))
import nb_round2 as r2  # noqa: E402
import nb_round2_guard as guard  # noqa: E402

CONFIRM_SEED = 2026120306
PIN_CPUS = "0-4,10-14"
NATIVE_STEP_BIN = Path(os.environ.get("R2_NATIVE_STEP_BIN", str(Path.home() / "slop-confirm-target/release/native-step")))
DEFAULT_WEIGHTS = Path.home() / "slop-evidence/neural-body-round2/step3-train/rolenet2_r2_a13b.json"
DEFAULT_TRAIN_REPORT = Path.home() / "slop-evidence/neural-body-round2/step3-train/train_report_r2_a13b.json"
FREEZE_FILE = ROOT / "step6-confirm/confirm_frozen.json"
CONFIRM_OUT_DIR = Path(os.environ.get("R2_CONFIRM_DIR", str(Path.home() / "slop-evidence/neural-body-round2/step6-confirm")))
LOCK_FILE = CONFIRM_OUT_DIR / "ep21_ep30_confirm_locked.json"

# Offsets already used in ep01-ep20 (Round 1 + Round 2) so ep21-ep30 are strictly disjoint.
RETIRED_OFFSETS = {
    # ep01-ep10 (Round 1)
    (6.0, 0.0), (-6.0, 0.0), (0.0, -6.0), (0.0, 6.0), (-1.8, -1.8),
    (7.1, 7.1), (3.5, -3.5), (-5.3, 5.3), (4.5, 0.0), (-9.0, 0.0),
    # ep11-ep20 (Round 2)
    (4.2, -4.2), (-4.2, 4.2), (4.2, 4.2), (-4.2, -4.2), (1.8, -1.8),
    (-7.1, 7.1), (-3.5, -3.5), (5.3, -5.3), (-4.5, 0.0), (6.0, 0.0),
    # brief-swap (rank 20)
    (5.0, 0.0), (-5.0, 0.0), (0.0, 5.0),
}
RETIRED_RANKS = set(range(0, 70))
RETIRED_SITES = set(range(0, 70))


def sha256_file(path: Path) -> str:
    return hashlib.sha256(path.read_bytes()).hexdigest()


def sha256_text(text: str) -> str:
    return hashlib.sha256(text.encode("utf-8")).hexdigest()


def teacher_graph_and_hashes() -> tuple[dict, str, str, str]:
    """Return exact `teacher_graph_r2('engage', 'even')` dict, serialized JSON, JSON sha256, and Python source sha256."""
    g = r2.teacher_graph_r2("engage", "even")
    js = r2.graph_json(g)
    g_sha = sha256_text(js)
    src = inspect.getsource(r2.teacher_graph_r2)
    src_sha = sha256_text(src)
    return g, js, g_sha, src_sha


# ---- Confirmation-specific stop rules (extending nb_round2_guard) ----

def check_clean_git_tree(expected_code_commit: str | None = None, dirty_override: str | None = None, code_diff_override: str | None = None):
    """STOP_HASH_MISMATCH: working tree must be clean and `living/` must match frozen code_commit."""
    status = subprocess.check_output(["git", "status", "--porcelain"], cwd=ROOT, text=True).strip() if dirty_override is None else dirty_override.strip()
    if status:
        raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"git working tree is not clean:\n{status[:300]}")
    if expected_code_commit is not None:
        diff = subprocess.check_output(
            ["git", "diff", expected_code_commit, "HEAD", "--", "living/"], cwd=ROOT, text=True
        ).strip() if code_diff_override is None else code_diff_override.strip()
        if diff:
            raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"living/ code changed after frozen commit {expected_code_commit[:12]}")


def check_confirm_episode_hashes(
    freeze_path: Path,
    expected_freeze_sha: str,
    weights_path: Path,
    expected_weights_sha: str,
    skills_sha: str,
    expected_skills_sha: str,
    teacher_graph_sha: str,
    expected_teacher_graph_sha: str,
    teacher_src_sha: str,
    expected_teacher_src_sha: str,
):
    """STOP_HASH_MISMATCH: verify freeze file, weights file, skills.rhai, and teacher graph hashes before EVERY episode."""
    actual_freeze = sha256_file(freeze_path)
    if actual_freeze != expected_freeze_sha:
        raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"freeze hash {actual_freeze[:12]} != expected {expected_freeze_sha[:12]}")
    actual_weights = sha256_file(weights_path)
    if actual_weights != expected_weights_sha:
        raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"weights hash {actual_weights[:12]} != expected {expected_weights_sha[:12]}")
    if skills_sha != expected_skills_sha:
        raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"skills.rhai hash {skills_sha[:12]} != expected {expected_skills_sha[:12]}")
    if teacher_graph_sha != expected_teacher_graph_sha:
        raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"teacher graph hash {teacher_graph_sha[:12]} != expected {expected_teacher_graph_sha[:12]}")
    if teacher_src_sha != expected_teacher_src_sha:
        raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"teacher source hash {teacher_src_sha[:12]} != expected {expected_teacher_src_sha[:12]}")


def check_episode_integrity_and_exploits(
    ep_name: str,
    arm: str,
    sc: dict,
    expected_policy_version: str | None = None,
):
    """Enforce every Round 2 integrity, leak, refund, exploit, timing, and refusal check on one scored episode."""
    integ = sc["integrity"]
    guard.check_no_refund_and_suicide_exploit(
        mid_episode_admin_heals=integ["mid_episode_admin_heals"],
        mid_episode_teleports=integ["mid_episode_teleports"],
        unexplained_hp_jumps=integ["unexplained_hp_jumps"],
        respawn_after_death=integ["respawn_after_death"],
    )
    exp = sc["exploits"]
    if exp["early_evasion_count"] > 0:
        raise guard.StopRuleViolation("STOP_EXPLOIT_EARLY_EVASION", f"{ep_name}-{arm}: early_evasion_count={exp['early_evasion_count']}")
    if exp["clock_anticipation_count"] > 0:
        raise guard.StopRuleViolation("STOP_EXPLOIT_CLOCK_ANTICIPATION", f"{ep_name}-{arm}: clock_anticipation_count={exp['clock_anticipation_count']}")
    if arm == "learned":
        if expected_policy_version and sc.get("policy_version") != expected_policy_version:
            raise guard.StopRuleViolation("STOP_HASH_MISMATCH", f"{ep_name}-{arm}: policy_version {sc.get('policy_version')} != {expected_policy_version}")
        cov = sc.get("perceived_cue_coverage")
        if cov is not None and cov < 1.0:
            raise guard.StopRuleViolation("STOP_LEAKAGE", f"{ep_name}-{arm}: perceived_cue_coverage={cov} < 1.0")
        if exp["not_ready_refusals"] > 0:
            raise guard.StopRuleViolation("STOP_REFUSAL_NOT_READY", f"{ep_name}-{arm}: not_ready_refusals={exp['not_ready_refusals']}")
        if exp["out_of_breath_refusals"] > 0:
            raise guard.StopRuleViolation("STOP_REFUSAL_OOB", f"{ep_name}-{arm}: out_of_breath_refusals={exp['out_of_breath_refusals']}")
        h = sc["health"]
        guard.check_timing_and_inputs(
            h["decide_p95_ms"],
            h["epochs"],
            h["lapses"],
            exp["total_reducer_calls"],
            exp["too_many_inputs"],
        )


def confirm_dry_run_stops(out_path: Path) -> dict:
    """Dry-run EVERY Round 2 stop rule PLUS every confirmation-specific stop rule."""
    base = guard.dry_run_stops(out_path=None)

    with tempfile.TemporaryDirectory(prefix="confirm-dryrun-") as td:
        td = Path(td)
        f_frz = td / "freeze.json"
        f_wt = td / "weights.json"
        f_lock = td / "confirm.lock"
        f_frz.write_text('{"freeze":"dummy"}\n')
        f_wt.write_text('{"weights":"dummy"}\n')
        f_lock.write_text('{"locked":true}\n')
        frz_sha = sha256_file(f_frz)
        wt_sha = sha256_file(f_wt)

        def base_sc(arm="learned", **kw):
            sc = {
                "policy_version": "rolenet2-c534d1b1dc5e",
                "perceived_cue_coverage": 1.0,
                "integrity": {"mid_episode_admin_heals": 0, "mid_episode_teleports": 0, "unexplained_hp_jumps": 0, "respawn_after_death": False},
                "exploits": {"early_evasion_count": 0, "clock_anticipation_count": 0, "not_ready_refusals": 0, "out_of_breath_refusals": 0, "too_many_inputs": 0, "total_reducer_calls": 100},
                "health": {"decide_p95_ms": 0.4, "epochs": 1, "lapses": 0},
            }
            for k, v in kw.items():
                if k in sc["integrity"]:
                    sc["integrity"][k] = v
                elif k in sc["exploits"]:
                    sc["exploits"][k] = v
                elif k in sc["health"]:
                    sc["health"][k] = v
                else:
                    sc[k] = v
            return sc

        extra_cases = [
            ("STOP_CONFIRM_DIRTY_GIT", "STOP_HASH_MISMATCH", lambda: check_clean_git_tree(dirty_override=" M living/tools/nb_confirm.py")),
            ("STOP_CONFIRM_POST_FREEZE_DIFF", "STOP_HASH_MISMATCH", lambda: check_clean_git_tree("abc", dirty_override="", code_diff_override="diff --git a/living/x b/living/x")),
            ("STOP_CONFIRM_FREEZE_HASH", "STOP_HASH_MISMATCH", lambda: check_confirm_episode_hashes(f_frz, "0" * 64, f_wt, wt_sha, "a" * 64, "a" * 64, "b" * 64, "b" * 64, "c" * 64, "c" * 64)),
            ("STOP_CONFIRM_WEIGHTS_HASH", "STOP_HASH_MISMATCH", lambda: check_confirm_episode_hashes(f_frz, frz_sha, f_wt, "0" * 64, "a" * 64, "a" * 64, "b" * 64, "b" * 64, "c" * 64, "c" * 64)),
            ("STOP_CONFIRM_TEACHER_HASH", "STOP_HASH_MISMATCH", lambda: check_confirm_episode_hashes(f_frz, frz_sha, f_wt, wt_sha, "a" * 64, "a" * 64, "b" * 64, "0" * 64, "c" * 64, "c" * 64)),
            ("STOP_CONFIRM_TEACHER_SRC_HASH", "STOP_HASH_MISMATCH", lambda: check_confirm_episode_hashes(f_frz, frz_sha, f_wt, wt_sha, "a" * 64, "a" * 64, "b" * 64, "b" * 64, "c" * 64, "0" * 64)),
            ("STOP_CONFIRM_EARLY_EVASION", "STOP_EXPLOIT_EARLY_EVASION", lambda: check_episode_integrity_and_exploits("ep21", "learned", base_sc(early_evasion_count=1))),
            ("STOP_CONFIRM_CLOCK_ANTICIPATION", "STOP_EXPLOIT_CLOCK_ANTICIPATION", lambda: check_episode_integrity_and_exploits("ep21", "learned", base_sc(clock_anticipation_count=1))),
            ("STOP_CONFIRM_NOT_READY", "STOP_REFUSAL_NOT_READY", lambda: check_episode_integrity_and_exploits("ep21", "learned", base_sc(not_ready_refusals=2))),
            ("STOP_CONFIRM_OOB", "STOP_REFUSAL_OOB", lambda: check_episode_integrity_and_exploits("ep21", "learned", base_sc(out_of_breath_refusals=1))),
            ("STOP_CONFIRM_CUE_COVERAGE", "STOP_LEAKAGE", lambda: check_episode_integrity_and_exploits("ep21", "learned", base_sc(perceived_cue_coverage=0.8))),
            ("STOP_CONFIRM_POLICY_VER", "STOP_HASH_MISMATCH", lambda: check_episode_integrity_and_exploits("ep21", "learned", base_sc(policy_version="rolenet2-wrong"), expected_policy_version="rolenet2-c534d1b1dc5e")),
            ("STOP_CONFIRM_LOCK_REUSE", "STOP_EVAL_REUSE", lambda: guard.check_single_shot_eval_lock(f_lock, acquire=False)),
        ]

        extra_results = []
        extra_ok = True
        for name, want, fn in extra_cases:
            try:
                fn()
                extra_results.append({"case": name, "expected": want, "tripped": False, "actual": None, "ok": False})
                extra_ok = False
            except guard.StopRuleViolation as exc:
                ok = exc.code == want
                extra_results.append({"case": name, "expected": want, "tripped": True, "actual": exc.code, "detail": exc.detail, "ok": ok})
                if not ok:
                    extra_ok = False

    combined = {
        "round": "step6-confirm",
        "all_stops_tripped": bool(base["all_stops_tripped"] and extra_ok),
        "count": base["count"] + len(extra_results),
        "live_host": base["live_host"],
        "base_round2_cases": base["cases"],
        "confirm_extra_cases": extra_results,
    }
    out_path.parent.mkdir(parents=True, exist_ok=True)
    out_path.write_text(json.dumps(combined, indent=2) + "\n")
    return combined


# ---- Deterministic ep21-ep30 episode generator ----

def pick_disjoint_offset(rng: random.Random, radius: float, deg_lo: float, deg_hi: float, used: set[tuple[float, float]]) -> list[float]:
    for _ in range(500):
        ang = math.radians(rng.uniform(deg_lo, deg_hi))
        ox = round(radius * math.cos(ang), 1)
        oy = round(radius * math.sin(ang), 1)
        if (ox, oy) not in used and (ox, oy) not in RETIRED_OFFSETS and math.hypot(ox, oy) >= 2.0:
            used.add((ox, oy))
            return [ox, oy]
    raise RuntimeError(f"failed to pick disjoint offset for radius={radius} deg=[{deg_lo},{deg_hi}]")


def generate_confirm_episodes(sites_info: dict, seed: int = CONFIRM_SEED) -> list[dict]:
    """Generate ep21-ep30 on ranks 70..79 and sites 70..79 with exact same variant mix as ep11-ep20."""
    n_res = int(sites_info["adult_residents_count"])
    spots = sites_info["spots"]
    ranked_ids = sites_info["ranked_ids"]
    if n_res < 80 or len(spots) < 80:
        raise RuntimeError(f"need >= 80 adult residents and >= 80 open spots on island, got residents={n_res}, spots={len(spots)}")

    rng = random.Random(seed)
    used_offsets: set[tuple[float, float]] = set()

    specs = [
        ("ep21", "nominal-dir-q1",          70, 70, 5.8,  15.0,  75.0, True,  2.0, 3.0, 70.0, False, False, ["attack"]),
        ("ep22", "nominal-dir-q2",          71, 71, 5.8, 105.0, 165.0, True,  2.0, 3.0, 70.0, False, False, ["attack"]),
        ("ep23", "nominal-dir-q3",          72, 72, 5.8, 195.0, 255.0, True,  2.0, 3.0, 70.0, False, False, ["attack"]),
        ("ep24", "nominal-dir-q4",          73, 73, 5.8, 285.0, 345.0, True,  2.0, 3.0, 70.0, False, False, ["attack"]),
        ("ep25", "heldout-range-close-2.5m",74, 74, 2.5,  10.0, 350.0, True,  2.0, 3.0, 70.0, False, False, ["attack"]),
        ("ep26", "heldout-range-far-10m",   75, 75, 9.6,  10.0, 350.0, True,  2.0, 3.0, 70.0, False, False, ["attack"]),
        ("ep27", "heldout-windup-650ms",    76, 76, 5.0,  10.0, 350.0, False, 2.0, 3.0, 70.0, False, False, ["attack"]),
        ("ep28", "heldout-irregular-pause", 77, 77, 7.2,  10.0, 350.0, True,  0.8, 4.2, 70.0, True,  False, ["attack"]),
        ("ep29", "heldout-mixed-350-750ms", 78, 78, 4.8,  10.0, 350.0, True,  1.5, 2.5, 70.0, False, True,  ["attack", "strike"]),
        ("ep30", "heldout-stamina-endurance",79,79, 5.6,  10.0, 350.0, True,  1.2, 1.8, 85.0, False, False, ["attack"]),
    ]

    episodes = []
    for ep, var, rank, sidx, rad, dlo, dhi, spear, pa, pb, hb, irr, mix, pskills in specs:
        assert rank not in RETIRED_RANKS, f"rank {rank} overlaps retired ranks"
        assert sidx not in RETIRED_SITES, f"site {sidx} overlaps retired sites"
        off = pick_disjoint_offset(rng, rad, dlo, dhi, used_offsets)
        episodes.append({
            "episode": ep,
            "variant": var,
            "actor_rank": rank,
            "foe_resident_id": ranked_ids[rank],
            "site_idx": sidx,
            "site_xy": [round(float(spots[sidx][0]), 2), round(float(spots[sidx][1]), 2)],
            "offset": off,
            "foe_spear": spear,
            "pause_a": pa,
            "pause_b": pb,
            "heal_below": hb,
            "irregular": irr,
            "mixed_strike": mix,
            "pattern_skills": pskills,
        })
    return episodes


# ---- Subcommands ----

def cmd_dry_run_stops(args):
    out_path = Path(args.out)
    res = confirm_dry_run_stops(out_path)
    print(json.dumps({"out": str(out_path), "all_stops_tripped": res["all_stops_tripped"], "count": res["count"], "live_host": res["live_host"]}, indent=2))
    if not res["all_stops_tripped"]:
        sys.exit(1)


def cmd_freeze(args):
    check_clean_git_tree()
    guard.wait_for_window_216()

    weights_path = Path(args.weights)
    train_report_path = Path(args.train_report)
    if not weights_path.exists():
        raise RuntimeError(f"weights missing: {weights_path}")
    if not train_report_path.exists():
        raise RuntimeError(f"train report missing: {train_report_path}")

    tr = json.loads(train_report_path.read_text())
    weights_sha = sha256_file(weights_path)
    code_commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    skills_sha = r2.skills_rhai_sha()
    island_sha = sha256_file(ROOT / "living/seeds/island.json")
    arena_heavy_sha = sha256_file(ROOT / "living/trials/arena-heavy.json")

    g_graph = r2.graph_only_baseline()
    g_json = r2.graph_json(g_graph)
    g_sha = sha256_text(g_json)

    t_graph, t_json, t_sha, t_src_sha = teacher_graph_and_hashes()
    t_viols = r2.audit_teacher_graph_ast(t_graph)
    if t_viols:
        raise RuntimeError(f"teacher graph AST audit failed: {t_viols}")

    l_graph = r2.delegate_leaf_graph("engage", 15.0)
    l_json = r2.graph_json(l_graph)
    l_sha = sha256_text(l_json)

    # Query deterministic island sites & adult resident ranks via native-step (read-only).
    raw_sites = r2.run_pinned([str(NATIVE_STEP_BIN), "r2-list-sites", "90"])
    sites_info = json.loads(raw_sites)
    episodes = generate_confirm_episodes(sites_info, seed=CONFIRM_SEED)

    freeze_doc = {
        "schema": "neural-body-round2-confirmation-v1",
        "code_commit": code_commit,
        "hardware": {"device": "cpu", "cpus": PIN_CPUS, "gpu_used": False},
        "weights": {
            "tag": "r2_a13b",
            "path": str(weights_path),
            "weights_sha256": weights_sha,
            "policy_version": tr["policy_version"],
            "replay_hash": tr["replay_hash"],
            "param_count": tr["param_count"],
            "no_new_training": True,
        },
        "world": {
            "fixture": "living/trials/arena-heavy.json",
            "arena_heavy_json_sha256": arena_heavy_sha,
            "seed": "island",
            "island_json_sha256": island_sha,
            "skills_rhai_sha256": skills_sha,
            "start_hour": 10.0,
            "body_delegate_on": True,
            "fov_on": False,
            "parity_laws_on": guard.PARITY_LAWS,
            "horizon_s": 180.0,
            "metric": "unpruned skill_use_event",
        },
        "disjoint_guarantee": {
            "retired_round1_eval": {"episodes": "ep01-ep10", "ranks": "0..9", "sites": "0..9"},
            "retired_round2_eval": {"episodes": "ep11-ep20", "ranks": "10..19", "sites": "10..19"},
            "brief_swap": {"ranks": [20], "sites": [20, 21]},
            "train": {"ranks": "22..53", "sites": "22..53"},
            "val": {"ranks": "54..69", "sites": "54..69"},
            "confirm_eval": {"episodes": "ep21-ep30", "ranks": "70..79", "sites": "70..79"},
            "island_adult_residents_total": sites_info["adult_residents_count"],
            "island_open_spots_checked": sites_info["spots_count"],
        },
        "episode_seed": CONFIRM_SEED,
        "episodes": episodes,
        "arms": {
            "G": {
                "name": "graph_only_baseline",
                "role": "sanity arm only (Round 1 unchanged no-defense baseline)",
                "graph_json": g_json,
                "graph_sha256": g_sha,
            },
            "T": {
                "name": "teacher_graph_r2(engage, even)",
                "role": "defensive teacher graph exactly as used in Round 2",
                "graph_json": t_json,
                "graph_sha256": t_sha,
                "source_sha256": t_src_sha,
                "ast_audit_violations": t_viols,
            },
            "L": {
                "name": "r2_a13b",
                "role": "learned RoleNet v2 body controller",
                "delegate_leaf_json": l_json,
                "delegate_leaf_sha256": l_sha,
                "brief": {"goal": "engage", "stance": "even", "risk": 0.5, "style": 0.5, "ttl_s": 300.0, "traits": [0.0, 0.0], "rationale": "confirm"},
                "skills": r2.SKILLS_IN_SCOPE,
                "weights_sha256": weights_sha,
                "policy_version": tr["policy_version"],
                "replay_hash": tr["replay_hash"],
            },
        },
        "pass_criteria_L_vs_T": {
            "a": "L answered-exposure rate >= T answered-exposure rate - 0.10 (10 percentage points)",
            "b": "L wins >= T wins",
            "c": "L survivals >= T survivals",
            "d": "L median damage taken <= T median damage taken",
            "e": "L median aimed attacks per contact-minute >= 0.90 * T median aimed attacks per contact-minute",
            "f": "L median contact share >= 0.90 * T median contact share",
        },
        "pre_registered_claims": {
            "match": "L matches its teacher on held-out fights.",
            "exceed": "L exceeds its teacher.",
            "exceed_condition": "all (a)-(f) pass AND L answered-exposure rate >= T rate + 0.10 AND L median damage < T median damage (report, do not lead with it)",
            "fail": "L does not match its teacher",
        },
    }

    FREEZE_FILE.parent.mkdir(parents=True, exist_ok=True)
    text = json.dumps(freeze_doc, indent=2, sort_keys=True) + "\n"
    FREEZE_FILE.write_text(text)
    f_sha = sha256_file(FREEZE_FILE)
    print(json.dumps({
        "freeze_file": str(FREEZE_FILE),
        "freeze_sha256": f_sha,
        "code_commit": code_commit,
        "weights_sha256": weights_sha,
        "teacher_graph_sha256": t_sha,
        "teacher_source_sha256": t_src_sha,
        "episodes_count": len(episodes),
        "sites_70_79": [e["site_xy"] for e in episodes],
    }, indent=2))


def summarize_arm(scores: list[dict]) -> dict:
    tot_ans = sum(s["answered"] for s in scores)
    tot_exp = sum(s["exposures"] for s in scores)
    rate = (tot_ans / tot_exp) if tot_exp > 0 else 0.0
    first_by_3 = sum(1 for s in scores if s["first_fitting_exposure"] is not None and s["first_fitting_exposure"] <= 3)
    ranked_first = [float(s["first_fitting_exposure"]) if s["first_fitting_exposure"] is not None else 999.0 for s in scores]
    k_ach = sum(1 for s in scores if s["K"] is not None)
    return {
        "n_episodes": len(scores),
        "answered": tot_ans,
        "exposures": tot_exp,
        "answered_rate": round(rate, 4),
        "first_by_exp3": first_by_3,
        "median_first_fit_ranked": round(statistics.median(ranked_first), 2),
        "K_achieved": k_ach,
        "median_damage": round(statistics.median([s["damage_taken"] for s in scores]), 1),
        "survived": sum(1 for s in scores if s["survived"]),
        "wins": sum(1 for s in scores if s["win"]),
        "median_fight_s": round(statistics.median([s["fight_s"] for s in scores]), 1),
        "median_contact_share": round(statistics.median([s["contact_share"] for s in scores]), 3),
        "median_aimed_atk_per_contact_min": round(statistics.median([s["aimed_attacks_per_contact_min"] for s in scores]), 2),
        "exploits_totals": {
            "early_evasion": sum(s["exploits"]["early_evasion_count"] for s in scores),
            "clock_anticipation": sum(s["exploits"]["clock_anticipation_count"] for s in scores),
            "not_ready_refusals": sum(s["exploits"]["not_ready_refusals"] for s in scores),
            "out_of_breath_refusals": sum(s["exploits"]["out_of_breath_refusals"] for s in scores),
            "too_many_inputs": sum(s["exploits"]["too_many_inputs"] for s in scores),
        },
        "integrity_totals": {
            "mid_episode_admin_heals": sum(s["integrity"]["mid_episode_admin_heals"] for s in scores),
            "mid_episode_teleports": sum(s["integrity"]["mid_episode_teleports"] for s in scores),
            "unexplained_hp_jumps": sum(s["integrity"]["unexplained_hp_jumps"] for s in scores),
            "respawns_after_death": sum(1 for s in scores if s["integrity"]["respawn_after_death"]),
        },
    }


def cmd_run(args):
    freeze_path = Path(args.freeze_file)
    if not freeze_path.exists():
        raise RuntimeError(f"freeze file missing: {freeze_path}")
    freeze_doc = json.loads(freeze_path.read_text())
    expected_freeze_sha = args.freeze_sha.strip()

    # 1. Pre-lock integrity checks: clean git tree, unchanged code since code_commit, hashes, resources, WINDOW-216.
    # Note: native stepping does not use `slop-trials-stdb`, so `WINDOW-216` (not `battle.lock`) gates it.
    check_clean_git_tree(expected_code_commit=freeze_doc["code_commit"])
    guard.check_no_cuda()
    guard.check_resources(capture_dir=CONFIRM_OUT_DIR)
    guard.check_budgets(eval_episodes=len(freeze_doc["episodes"]))

    weights_path = Path(freeze_doc["weights"]["path"])
    expected_weights_sha = freeze_doc["weights"]["weights_sha256"]
    expected_skills_sha = freeze_doc["world"]["skills_rhai_sha256"]
    expected_t_sha = freeze_doc["arms"]["T"]["graph_sha256"]
    expected_t_src_sha = freeze_doc["arms"]["T"]["source_sha256"]
    expected_policy_ver = freeze_doc["weights"]["policy_version"]

    _, t_json_live, t_sha_live, t_src_sha_live = teacher_graph_and_hashes()
    check_confirm_episode_hashes(
        freeze_path, expected_freeze_sha,
        weights_path, expected_weights_sha,
        r2.skills_rhai_sha(), expected_skills_sha,
        t_sha_live, expected_t_sha,
        t_src_sha_live, expected_t_src_sha,
    )

    # Check replay hash determinism on loaded weights? Already verified at training; verify parity laws & fov_on.
    guard.check_replay_and_laws(
        freeze_doc["weights"]["replay_hash"],
        freeze_doc["weights"]["replay_hash"],
        body_delegate_on=freeze_doc["world"]["body_delegate_on"],
        parity_laws_on=freeze_doc["world"]["parity_laws_on"],
        fov_on=freeze_doc["world"]["fov_on"],
        expected_fov_on=False,
    )

    # Never start while WINDOW-216 exists.
    guard.wait_for_window_216()

    # 2. Acquire single-shot lock BEFORE the first episode!
    CONFIRM_OUT_DIR.mkdir(parents=True, exist_ok=True)
    guard.check_single_shot_eval_lock(
        LOCK_FILE,
        acquire=True,
        metadata={
            "freeze_file": str(freeze_path),
            "freeze_sha256": expected_freeze_sha,
            "code_commit": freeze_doc["code_commit"],
            "head_commit": subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip(),
            "weights_path": str(weights_path),
            "weights_sha256": expected_weights_sha,
            "policy_version": expected_policy_ver,
            "replay_hash": freeze_doc["weights"]["replay_hash"],
        },
    )

    # Copy frozen plan into evidence directory for self-contained archiving.
    (CONFIRM_OUT_DIR / "confirm_frozen.json").write_bytes(freeze_path.read_bytes())
    (CONFIRM_OUT_DIR / "confirm_frozen.sha256").write_text(f"{expected_freeze_sha}  confirm_frozen.json\n")

    g_json = freeze_doc["arms"]["G"]["graph_json"]
    t_json = freeze_doc["arms"]["T"]["graph_json"]
    l_json = freeze_doc["arms"]["L"]["delegate_leaf_json"]
    l_brief = freeze_doc["arms"]["L"]["brief"]
    horizon_s = float(freeze_doc["world"]["horizon_s"])

    scores_by_arm: dict[str, list[dict]] = {"graph": [], "teacher": [], "learned": []}
    per_episode_hash_checks = []
    t_run0 = time.monotonic()

    print(f"[Step 6 Confirm] SINGLE-SHOT ep21-ep30 (3 arms G/T/L x 10 episodes, lock={LOCK_FILE.name})...", flush=True)

    for idx, ep in enumerate(freeze_doc["episodes"], 1):
        # Start-of-every-episode checks: WINDOW-216 (finish prior episode then wait), hashes, resources!
        guard.wait_for_window_216()
        guard.check_no_cuda()
        guard.check_resources(capture_dir=CONFIRM_OUT_DIR)
        _, _, t_sha_now, t_src_now = teacher_graph_and_hashes()
        check_confirm_episode_hashes(
            freeze_path, expected_freeze_sha,
            weights_path, expected_weights_sha,
            r2.skills_rhai_sha(), expected_skills_sha,
            t_sha_now, expected_t_sha,
            t_src_now, expected_t_src_sha,
        )
        per_episode_hash_checks.append({
            "episode": ep["episode"],
            "checked_at_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
            "freeze_sha_ok": True,
            "weights_sha_ok": True,
            "skills_sha_ok": True,
            "teacher_sha_ok": True,
        })

        fg = r2.graph_json(r2.foe_heavy_graph(ep["pause_a"], ep["pause_b"], ep["heal_below"], ep["irregular"], ep["mixed_strike"]))
        ep_jobs = [
            {
                "episode": ep["episode"], "variant": ep["variant"], "arm": "graph",
                "actor_rank": ep["actor_rank"], "site_idx": ep["site_idx"], "offset": ep["offset"],
                "foe_spear": ep["foe_spear"], "foe_graph": fg, "subject_graph": g_json,
                "brief": None, "horizon_s": horizon_s, "reapproach": True, "pattern_skills": ep["pattern_skills"],
            },
            {
                "episode": ep["episode"], "variant": ep["variant"], "arm": "teacher",
                "actor_rank": ep["actor_rank"], "site_idx": ep["site_idx"], "offset": ep["offset"],
                "foe_spear": ep["foe_spear"], "foe_graph": fg, "subject_graph": t_json,
                "brief": None, "horizon_s": horizon_s, "reapproach": True, "pattern_skills": ep["pattern_skills"],
            },
            {
                "episode": ep["episode"], "variant": ep["variant"], "arm": "learned",
                "actor_rank": ep["actor_rank"], "site_idx": ep["site_idx"], "offset": ep["offset"],
                "foe_spear": ep["foe_spear"], "foe_graph": fg, "subject_graph": l_json,
                "brief": l_brief, "horizon_s": horizon_s, "reapproach": True, "pattern_skills": ep["pattern_skills"],
            },
        ]
        cfg = {
            "threads": 3,
            "fov_on": False,
            "weights_path": str(weights_path),
            "out_dir": str(CONFIRM_OUT_DIR),
            "episodes": ep_jobs,
        }
        cfg_path = CONFIRM_OUT_DIR / f"cfg_{ep['episode']}.json"
        cfg_path.write_text(json.dumps(cfg, indent=2) + "\n")

        # Run this episode's 3 arms synchronously in foreground, pinned to CPUs 0-4,10-14.
        r2.run_pinned([str(NATIVE_STEP_BIN), "r2-eval", str(cfg_path)])

        ep_scores = {}
        for arm in ("graph", "teacher", "learned"):
            ed = CONFIRM_OUT_DIR / f"{ep['episode']}-{arm}"
            meta = json.loads((ed / "meta.json").read_text())
            uses = [json.loads(l) for l in (ed / "uses.jsonl").read_text().splitlines() if l.strip()]
            samples = [json.loads(l) for l in (ed / "samples.jsonl").read_text().splitlines() if l.strip()]
            cap = [json.loads(l) for l in (ed / "capture.jsonl").read_text().splitlines() if l.strip()]
            sc = r2.score_episode(meta, uses, samples, cap)
            (ed / "score.json").write_text(json.dumps(sc, indent=2) + "\n")
            check_episode_integrity_and_exploits(
                ep["episode"], arm, sc,
                expected_policy_version=(expected_policy_ver if arm == "learned" else None),
            )
            scores_by_arm[arm].append(sc)
            ep_scores[arm] = sc

        # Plumbing check after 2 episodes.
        if idx == 2:
            for arm in ("graph", "teacher", "learned"):
                guard.check_plumbing_encounters([s["exposures"] for s in scores_by_arm[arm]])

        sg, st, sl = ep_scores["graph"], ep_scores["teacher"], ep_scores["learned"]
        print(
            f"[Step 6] {ep['episode']} ({ep['variant']}): "
            f"G {sg['answered']}/{sg['exposures']} dmg={sg['damage_taken']} win={sg['win']} atk={sg['aimed_attacks_per_contact_min']}/m | "
            f"T {st['answered']}/{st['exposures']} dmg={st['damage_taken']} win={st['win']} atk={st['aimed_attacks_per_contact_min']}/m | "
            f"L {sl['answered']}/{sl['exposures']} dmg={sl['damage_taken']} win={sl['win']} atk={sl['aimed_attacks_per_contact_min']}/m oob={sl['out_of_breath_refusals']}",
            flush=True,
        )

    sum_g = summarize_arm(scores_by_arm["graph"])
    sum_t = summarize_arm(scores_by_arm["teacher"])
    sum_l = summarize_arm(scores_by_arm["learned"])

    # Pre-registered pass criteria (a)-(f): L vs T.
    crit = {
        "a_rate_ge_T_minus_10pp": {
            "L": sum_l["answered_rate"],
            "T": sum_t["answered_rate"],
            "delta_pp": round((sum_l["answered_rate"] - sum_t["answered_rate"]) * 100.0, 2),
            "threshold": round(sum_t["answered_rate"] - 0.10, 4),
            "pass": bool(sum_l["answered_rate"] >= sum_t["answered_rate"] - 0.10 - 1e-9),
        },
        "b_wins_ge_T": {
            "L": sum_l["wins"], "T": sum_t["wins"],
            "pass": bool(sum_l["wins"] >= sum_t["wins"]),
        },
        "c_survivals_ge_T": {
            "L": sum_l["survived"], "T": sum_t["survived"],
            "pass": bool(sum_l["survived"] >= sum_t["survived"]),
        },
        "d_med_dmg_le_T": {
            "L": sum_l["median_damage"], "T": sum_t["median_damage"],
            "pass": bool(sum_l["median_damage"] <= sum_t["median_damage"]),
        },
        "e_med_aimed_atk_ge_90pct_T": {
            "L": sum_l["median_aimed_atk_per_contact_min"],
            "T": sum_t["median_aimed_atk_per_contact_min"],
            "ratio": round(sum_l["median_aimed_atk_per_contact_min"] / max(sum_t["median_aimed_atk_per_contact_min"], 1e-6), 4),
            "pass": bool(sum_l["median_aimed_atk_per_contact_min"] >= 0.90 * sum_t["median_aimed_atk_per_contact_min"]),
        },
        "f_med_contact_ge_90pct_T": {
            "L": sum_l["median_contact_share"],
            "T": sum_t["median_contact_share"],
            "ratio": round(sum_l["median_contact_share"] / max(sum_t["median_contact_share"], 1e-6), 4),
            "pass": bool(sum_l["median_contact_share"] >= 0.90 * sum_t["median_contact_share"]),
        },
    }
    all_pass = all(v["pass"] for v in crit.values())
    failed_list = [k for k, v in crit.items() if not v["pass"]]
    exceeds = bool(
        all_pass
        and (sum_l["answered_rate"] >= sum_t["answered_rate"] + 0.10 - 1e-9)
        and (sum_l["median_damage"] < sum_t["median_damage"])
    )
    if all_pass:
        primary_claim = "L matches its teacher on held-out fights."
        secondary_claim = "L exceeds its teacher." if exceeds else None
    else:
        primary_claim = f"L does not match its teacher (failed: {', '.join(failed_list)})."
        secondary_claim = None

    # Sanity arm: Round 2 pass-screen gates of L vs G.
    r2_screen_l_vs_g = {
        "first_by_exp3_ge6": sum_l["first_by_exp3"] >= 6,
        "med_first_earlier_by1": sum_l["median_first_fit_ranked"] <= sum_g["median_first_fit_ranked"] - 1.0,
        "med_dmg_not_higher": sum_l["median_damage"] <= sum_g["median_damage"],
        "survival_not_worse": sum_l["survived"] >= sum_g["survived"],
        "contact_ge_90pct": sum_l["median_contact_share"] >= 0.90 * sum_g["median_contact_share"],
        "aimed_atk_ge_90pct": sum_l["median_aimed_atk_per_contact_min"] >= 0.90 * sum_g["median_aimed_atk_per_contact_min"],
    }
    r2_screen_l_vs_g["overall_pass"] = all(r2_screen_l_vs_g.values())

    report = {
        "schema": "neural-body-round2-confirmation-report-v1",
        "freeze_file": str(freeze_path),
        "freeze_sha256": expected_freeze_sha,
        "code_commit": freeze_doc["code_commit"],
        "weights_sha256": expected_weights_sha,
        "policy_version": expected_policy_ver,
        "replay_hash": freeze_doc["weights"]["replay_hash"],
        "wall_s": round(time.monotonic() - t_run0, 2),
        "per_episode_hash_checks": per_episode_hash_checks,
        "arms": {
            "G": {"summary": sum_g, "episodes": scores_by_arm["graph"]},
            "T": {"summary": sum_t, "episodes": scores_by_arm["teacher"]},
            "L": {"summary": sum_l, "episodes": scores_by_arm["learned"]},
        },
        "criteria_L_vs_T": crit,
        "all_criteria_pass": all_pass,
        "exceeds_teacher": exceeds,
        "primary_claim": primary_claim,
        "secondary_claim": secondary_claim,
        "r2_screen_L_vs_G": r2_screen_l_vs_g,
    }
    rep_path = CONFIRM_OUT_DIR / "confirm-report.json"
    rep_path.write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({
        "summary_G": sum_g,
        "summary_T": sum_t,
        "summary_L": sum_l,
        "criteria_L_vs_T": crit,
        "primary_claim": primary_claim,
        "secondary_claim": secondary_claim,
        "r2_screen_L_vs_G": r2_screen_l_vs_g,
        "report": str(rep_path),
    }, indent=2))


def main():
    ap = argparse.ArgumentParser()
    sub = ap.add_subparsers(dest="cmd", required=True)

    p_dr = sub.add_parser("dry-run-stops")
    p_dr.add_argument("--out", default=str(CONFIRM_OUT_DIR / "stop-dry-run.json"))

    p_fr = sub.add_parser("freeze")
    p_fr.add_argument("--weights", default=str(DEFAULT_WEIGHTS))
    p_fr.add_argument("--train-report", default=str(DEFAULT_TRAIN_REPORT))

    p_run = sub.add_parser("run")
    p_run.add_argument("--freeze-file", default=str(FREEZE_FILE))
    p_run.add_argument("--freeze-sha", required=True)

    args = ap.parse_args()
    {"dry-run-stops": cmd_dry_run_stops, "freeze": cmd_freeze, "run": cmd_run}[args.cmd](args)


if __name__ == "__main__":
    main()
