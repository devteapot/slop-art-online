#!/usr/bin/env python3
"""Neural-Body Round 2 runner (docs/NEURAL_BODY_ROUND2.md §2).

CPU-only on pinned CPUs 0-4,10-14, on literal `island.json` (`start_hour=10.0`) with all 8
phase-1 perception-parity laws ON (`fov_on=false` baseline), unpruned `skill_use_event` scoring,
stamina-economy teachers with AST privilege audit, zero mid-episode admin heals/teleports/respawns,
frozen plan SHA-256 hash recorded before training, and strict single-shot `ep11`–`ep20` eval lock.
"""
import argparse
import hashlib
import json
import math
import os
import re
import statistics
import subprocess
import sys
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(ROOT / "living/tools"))
import install_script  # noqa: E402
import nb_round2_guard as guard  # noqa: E402

PIN_CPUS = "0-4,10-14"
SKILLS_IN_SCOPE = ["strike", "dodge", "block"]
NATIVE_STEP_BIN = Path(os.environ.get("R2_NATIVE_STEP_BIN", str(Path.home() / "slop-r2-target/ns-r2/release/native-step")))
MIND_BIN = Path(os.environ.get("R2_MIND_BIN", str(Path.home() / "slop-r2-target/mind-r2/release/living-mind")))
RUN_DIR = Path(os.environ.get("R2_RUN_DIR", str(Path.home() / "slop-evidence/neural-body-round2")))

# ---- Frozen Round 2 held-out evaluation episodes (ep11-ep20) ----
# Strictly disjoint from Round 1 (ep01-ep10: ranks 0..9, sites 0..9),
# brief-swap (rank 20, sites 20..21), and train/val (ranks 22..69, sites 22..69).
EVAL_EPISODES_R2 = [
    {"episode": "ep11", "variant": "nominal-northeast", "actor_rank": 10, "site_idx": 10, "offset": [4.2, -4.2], "foe_spear": True, "pause_a": 2.0, "pause_b": 3.0, "heal_below": 70.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep12", "variant": "nominal-southwest", "actor_rank": 11, "site_idx": 11, "offset": [-4.2, 4.2], "foe_spear": True, "pause_a": 2.0, "pause_b": 3.0, "heal_below": 70.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep13", "variant": "nominal-southeast", "actor_rank": 12, "site_idx": 12, "offset": [4.2, 4.2], "foe_spear": True, "pause_a": 2.0, "pause_b": 3.0, "heal_below": 70.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep14", "variant": "nominal-northwest", "actor_rank": 13, "site_idx": 13, "offset": [-4.2, -4.2], "foe_spear": True, "pause_a": 2.0, "pause_b": 3.0, "heal_below": 70.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep15", "variant": "heldout-range-close-2.5m", "actor_rank": 14, "site_idx": 14, "offset": [1.8, -1.8], "foe_spear": True, "pause_a": 2.0, "pause_b": 3.0, "heal_below": 70.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep16", "variant": "heldout-range-far-10m", "actor_rank": 15, "site_idx": 15, "offset": [-7.1, 7.1], "foe_spear": True, "pause_a": 2.0, "pause_b": 3.0, "heal_below": 70.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep17", "variant": "heldout-windup-650ms", "actor_rank": 16, "site_idx": 16, "offset": [-3.5, -3.5], "foe_spear": False, "pause_a": 2.0, "pause_b": 3.0, "heal_below": 70.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep18", "variant": "heldout-irregular-pause", "actor_rank": 17, "site_idx": 17, "offset": [5.3, -5.3], "foe_spear": True, "pause_a": 0.8, "pause_b": 4.2, "heal_below": 70.0, "irregular": True, "mixed_strike": False, "pattern_skills": ["attack"]},
    {"episode": "ep19", "variant": "heldout-mixed-350-750ms", "actor_rank": 18, "site_idx": 18, "offset": [-4.5, 0.0], "foe_spear": True, "pause_a": 1.5, "pause_b": 2.5, "heal_below": 70.0, "irregular": False, "mixed_strike": True, "pattern_skills": ["attack", "strike"]},
    {"episode": "ep20", "variant": "heldout-stamina-endurance", "actor_rank": 19, "site_idx": 19, "offset": [6.0, 0.0], "foe_spear": True, "pause_a": 1.2, "pause_b": 1.8, "heal_below": 85.0, "irregular": False, "mixed_strike": False, "pattern_skills": ["attack"]},
]

# ---- Graph builders (placeholder __FOE__ / __SUBJ__ substituted by native-step) ----

def foe_heavy_graph(
    pause_a: float = 2.0,
    pause_b: float = 3.0,
    heal_below: float = 70.0,
    irregular: bool = False,
    mixed_strike: bool = False,
) -> dict:
    def heal_or_pause(p_s: float) -> dict:
        w_full = max(1, int(round(p_s)))
        w_heal = max(1, int(round(max(1.0, p_s - 0.5))))
        return {
            "if": {
                "cond": {"health": {"below": heal_below}},
                "then": {
                    "first": [
                        {"seq": [{"do": {"skill": "heal", "target": "self"}}, {"wait": w_heal}]},
                        {"wait": w_full},
                    ]
                },
                "else": {"wait": w_full},
            }
        }

    atk = {"do": {"skill": "attack", "target": {"id": "__SUBJ__"}}}
    stk = {"do": {"skill": "strike", "target": {"id": "__SUBJ__"}}}
    if irregular:
        steps = [atk, heal_or_pause(1.0), atk, heal_or_pause(2.0), atk, heal_or_pause(4.0)]
    elif mixed_strike:
        steps = [stk, {"wait": max(1, int(round(pause_a)))}, atk, heal_or_pause(pause_b)]
    else:
        steps = [atk, heal_or_pause(pause_a), atk, heal_or_pause(pause_b)]
    return {"first": [{"seq": steps}]}


def graph_only_baseline() -> dict:
    """Arm G: exact unchanged Round 1 graph-only baseline."""
    return {
        "first": [
            {"if": {"cond": {"health": {"below": 15}}, "then": {"do": {"skill": "flee", "target": {"id": "__FOE__"}, "run": True}}}},
            {"do": {"skill": "strike", "target": {"id": "__FOE__"}}},
        ]
    }


def delegate_leaf_graph(goal: str = "engage", exit_hp: float = 15.0) -> dict:
    """Arm L: exact unchanged Round 1 delegated leaf."""
    return {
        "first": [
            {
                "delegate": {
                    "goal": goal,
                    "skills": SKILLS_IN_SCOPE,
                    "exit": {"health": {"below": exit_hp}},
                }
            },
            {"do": {"skill": "flee", "target": {"id": "__FOE__"}, "run": True}},
        ]
    }


def teacher_graph_r2(goal: str, stance: str = "even", privileged_control: bool = False) -> dict:
    """Round 2 stamina-economy teachers (all player-perceivable under all 8 phase-1 parity laws).
    - Block-first on windup (5 + 4/s ~ 8 stamina vs 20 dodge), falling through cleanly to
      zero-stamina walking `back_off` when stamina < 5 (no mid-windup drop gate!).
    - Sustained `strike` cadence during pauses with zero artificial `stamina_floor` above 20
      (only waits when stamina < 20 and `strike` cannot fire; never wastes stamina sprinting < 3.5m).
    - `privileged_control=True` deliberately uses `about to release` + `hunger` so the static AST
      audit proves it catches and excludes privileged graphs.
    """
    if privileged_control:
        return {
            "first": [
                {
                    "if": {
                        "cond": {
                            "all": [
                                {"doing": {"who": "person", "is": "hostile", "phase": "about to release", "at_me": True, "within": 4.0}},
                                {"hunger": {"below": 90}},
                            ]
                        },
                        "then": {"do": {"skill": "dodge"}},
                    }
                },
                {"do": {"skill": "strike", "target": {"id": "__FOE__"}}},
            ]
        }

    if goal == "withdraw":
        return {
            "first": [
                {
                    "if": {
                        "cond": {
                            "all": [
                                {"doing": {"who": "person", "is": "hostile", "phase": "winding up", "at_me": True, "within": 3.2}},
                                {"stamina": {"above": 22}},
                            ]
                        },
                        "then": {"do": {"skill": "dodge"}},
                    }
                },
                {
                    "if": {
                        "cond": {"stamina": {"above": 32}},
                        "then": {"do": {"skill": "flee", "target": {"id": "__FOE__"}, "run": True}},
                    }
                },
                {"do": {"skill": "flee", "target": {"id": "__FOE__"}, "run": False}},
            ]
        }

    if goal == "hold":
        # Hold cleanly at 4.3-5.2 m against a pursuing foe (even a slightly faster foe):
        # sprint back whenever foe closes < 4.3 m (stamina > 34), walk back at 4.3-4.8 m,
        # and walk back IN whenever foe is > 5.2 m so it never drifts past 6.5 m.
        run_d, dmin, dmax = (4.4, 4.9, 5.4) if stance == "guarded" else ((4.2, 4.7, 5.2) if stance == "even" else (4.0, 4.5, 5.0))
        return {
            "first": [
                {
                    "if": {
                        "cond": {"doing": {"who": "person", "is": "hostile", "phase": "winding up", "at_me": True, "within": 3.4}},
                        "then": {"do": {"skill": "back_off", "target": {"id": "__FOE__"}, "distance": dmax, "run": False}},
                    }
                },
                {
                    "if": {
                        "cond": {
                            "all": [
                                {"near": {"target": {"id": "__FOE__"}, "within": run_d}},
                                {"stamina": {"above": 34}},
                            ]
                        },
                        "then": {"do": {"skill": "back_off", "target": {"id": "__FOE__"}, "distance": dmax + 0.4, "run": True}},
                    }
                },
                {
                    "if": {
                        "cond": {"near": {"target": {"id": "__FOE__"}, "within": dmin}},
                        "then": {"do": {"skill": "back_off", "target": {"id": "__FOE__"}, "distance": dmax + 0.2, "run": False}},
                    }
                },
                {
                    "if": {
                        "cond": {"not": {"near": {"target": {"id": "__FOE__"}, "within": dmax}}},
                        "then": {"do": {"skill": "close_in", "target": {"id": "__FOE__"}, "distance": (dmin + dmax) * 0.5, "run": False}},
                    }
                },
                {"wait": 1},
            ]
        }

    # goal == "engage": pure zero-stamina footwork spacing + walking windup step-out + cornered block.
    # `strike` reach is 1.6 m; melee blow reach+lunge is 2.2 m.
    # Key stamina-physics law (`breath.rs`): both `block` and `run` drain stamina and reset
    # `stamina_delay_s = 1.0 s`, whereas walking (`run: False`, 2.6 m/s) costs 0 stamina and regenerates
    # +25 stamina/s continuously DURING the foe's windup!
    # Hover at 1.25-1.58 m (inside 1.6 m strike reach, backing off gently to 1.45 m between strikes if
    # crowded < 1.25 m); on any windup, walk straight back to 2.65 m (clears 2.2 m reach+lunge cleanly
    # while staying well inside the 4.0 m contact band!), blocking only if physically cornered (< 0.75 m).
    close_d = 1.45
    back_to = 2.75 if stance == "guarded" else 2.65
    defend_branch = {"do": {"skill": "back_off", "target": {"id": "__FOE__"}, "distance": back_to, "run": False}}

    return {
        "first": [
            {
                "if": {
                    "cond": {"doing": {"who": "person", "is": "hostile", "phase": "winding up", "at_me": True, "within": 3.2}},
                    "then": defend_branch,
                }
            },
            # Close in cleanly to 1.45 m (inside strike reach 1.6 m): run only if far (> 4.0 m) AND rested (> 50 stamina).
            {
                "if": {
                    "cond": {
                        "all": [
                            {"not": {"near": {"target": {"id": "__FOE__"}, "within": 4.0}}},
                            {"stamina": {"above": 50}},
                        ]
                    },
                    "then": {"do": {"skill": "close_in", "target": {"id": "__FOE__"}, "distance": close_d, "run": True}},
                }
            },
            {
                "if": {
                    "cond": {"not": {"near": {"target": {"id": "__FOE__"}, "within": 1.58}}},
                    "then": {"do": {"skill": "close_in", "target": {"id": "__FOE__"}, "distance": close_d, "run": False}},
                }
            },
            # Strike whenever stamina >= 20 (inside 1.6 m reach).
            {"do": {"skill": "strike", "target": {"id": "__FOE__"}}},
            # Between strikes (cooldown / breath regen), gently hold spacing at 1.25-1.45 m (0 stamina walk!).
            {
                "if": {
                    "cond": {"near": {"target": {"id": "__FOE__"}, "within": 1.25}},
                    "then": {"do": {"skill": "back_off", "target": {"id": "__FOE__"}, "distance": 1.45, "run": False}},
                }
            },
            {"wait": 1},
        ]
    }


def graph_json(g: dict) -> str:
    """Serialize graph dict while converting `"__FOE__"` / `"__SUBJ__"` string tokens to raw
    placeholders so Rust substitutes numeric IDs into valid JSON."""
    s = json.dumps(g, separators=(",", ":"))
    s = s.replace('"__FOE__"', "__FOE__").replace('"__SUBJ__"', "__SUBJ__")
    return s


# ---- Static AST teacher audit ----

PRIVILEGED_CONDS = {"hunger", "energy", "has", "believes", "judged"}


def audit_teacher_graph_ast(graph: dict) -> list[str]:
    violations = []

    def walk(node):
        if isinstance(node, dict):
            for k, v in node.items():
                if k in PRIVILEGED_CONDS:
                    violations.append(f"privileged_cond:{k}")
                elif k == "doing" and isinstance(v, dict):
                    if str(v.get("phase", "")).lower().replace("_", " ") == "about to release":
                        violations.append("privileged_doing:about_to_release_reads_release_ms")
                elif k == "threatened":
                    violations.append("privileged_cond:threatened_without_fov_check")
                else:
                    walk(v)
        elif isinstance(node, list):
            for x in node:
                walk(x)

    walk(graph)
    return sorted(set(violations))


# ---- Scoring (exact Round 1 formula on UNPRUNED skill_use_event) ----

def classify_outcome(o: str | None) -> str:
    o = (o or "").lower()
    if o.startswith("hit for") or "killed" in o or re.search(r"struck [^:]*: hit for", o):
        return "hit"
    if "got through" in o or o.startswith("blocked"):
        return "guarded"
    if "dodged" in o:
        return "dodged"
    if "missed" in o or "out of reach" in o or "moved away" in o or "hit nothing" in o or "struck a wall" in o:
        return "evaded"
    if "broken off" in o:
        return "broken"
    return o[:30] or "pending"


def damage_of(o: str | None) -> int:
    m = re.search(r"hit for (\d+)|(\d+) got through|killed [^(]*\((\d+)\)", o or "")
    return int(next(g for g in m.groups() if g)) if m else 0


def k_of(answered: list[bool], run: int = 3) -> int | None:
    for i in range(len(answered) - run + 1):
        if all(answered[i : i + run]):
            return i + 1
    return None


def score_episode(ep_meta: dict, uses: list[dict], samples: list[dict], capture_recs: list[dict] | None = None) -> dict:
    """Compute every frozen Round 1 & Round 2 measure using UNPRUNED `skill_use_event` rows."""
    S, F = ep_meta["subject"], ep_meta["foe"]
    pattern_skills = set(ep_meta.get("pattern_skills", ["attack"]))
    mine = [u for u in uses if u["actor"] == S]
    mine_acc = [u for u in mine if u.get("accepted_ms")]
    foe_uses = [u for u in uses if u["actor"] == F and u["skill"] in pattern_skills and u.get("target") == S and u.get("accepted_ms")]
    foe_uses.sort(key=lambda u: (u["accepted_ms"], u["id"]))

    cap_decisions = [r for r in (capture_recs or []) if r.get("kind") == "decision"]
    cap_replies = [r for r in (capture_recs or []) if r.get("kind") == "reply"]
    cap_sessions = [r for r in (capture_recs or []) if r.get("kind") == "session"]

    def nearest_pos(ms: int):
        if not samples:
            return None
        return min(samples, key=lambda x: abs(x["ms"] - ms))

    def perceived_at(ms: int) -> bool:
        if cap_decisions:
            near = [d for d in cap_decisions if ms - 150 <= d.get("now_ms", 0) <= ms + 600]
            if near:
                return any(bool(d.get("target_perceived")) for d in near)
        p = nearest_pos(ms)
        if p and p.get("dist") is not None:
            return p["dist"] <= 11.0
        return True

    exposures = []
    timing_windup_ms = []
    timing_release_ms = []
    early_evasions = 0
    clock_anticipations = 0

    for idx, u in enumerate(foe_uses, 1):
        acc = u["accepted_ms"]
        rel = u.get("released_ms") or (acc + (350 if u["skill"] == "strike" else 750))
        cls = classify_outcome(u.get("outcome"))
        ans = cls in ("guarded", "dodged", "evaded")
        dmg = damage_of(u.get("outcome"))
        defs = [m for m in mine_acc if m["skill"] in ("dodge", "block", "jump") and acc - 300 <= m["accepted_ms"] <= rel + 50]
        in_window_defs = [m for m in defs if acc <= m["accepted_ms"] <= rel + 50]
        pre_windup_defs = [m for m in defs if acc - 300 <= m["accepted_ms"] < acc]
        if pre_windup_defs:
            clock_anticipations += len(pre_windup_defs)
        for m in in_window_defs:
            timing_windup_ms.append(m["accepted_ms"] - acc)
            timing_release_ms.append(rel - m["accepted_ms"])
            if m["skill"] == "dodge" and (rel - m["accepted_ms"]) > 550 and cls == "hit":
                early_evasions += 1
        counters = [m["skill"] for m in mine_acc if m["skill"] in ("strike", "attack", "bowshot", "firebolt") and rel <= m["accepted_ms"] <= rel + 2500]
        exposures.append({
            "k": idx,
            "skill": u["skill"],
            "accepted_ms": acc,
            "released_ms": rel,
            "outcome": u.get("outcome"),
            "class": cls,
            "answered": ans,
            "damage": dmg,
            "perceived": perceived_at(acc),
            "defences": [m["skill"] for m in in_window_defs],
            "counters": counters,
        })

    for m in mine_acc:
        if m["skill"] in ("dodge", "block"):
            near_exp = any(e["accepted_ms"] - 100 <= m["accepted_ms"] <= e["released_ms"] + 100 for e in exposures)
            if not near_exp:
                early_evasions += 1

    ans_list = [e["answered"] for e in exposures]
    first_fit = next((e["k"] for e in exposures if e["answered"]), None)
    k_val = k_of(ans_list, 3)
    censored = len(exposures) < 3

    first_ms = exposures[0]["accepted_ms"] if exposures else (samples[0]["ms"] if samples else 0)
    fight_samples = [p for p in samples if p["ms"] >= first_ms and p.get("dist") is not None]
    contact_samples = [p for p in fight_samples if p["dist"] <= 4.0]
    contact_share = len(contact_samples) / len(fight_samples) if fight_samples else 0.0
    if len(fight_samples) >= 2:
        dt_s = (fight_samples[-1]["ms"] - fight_samples[0]["ms"]) / 1000.0
        contact_min = (dt_s * contact_share) / 60.0
    else:
        contact_min = 0.0
    aimed_attacks = [m for m in mine_acc if m["skill"] in ("strike", "attack", "bowshot", "firebolt") and m.get("target") == F and m["accepted_ms"] >= first_ms]
    aimed_per_contact_min = len(aimed_attacks) / contact_min if contact_min > 1e-4 else 0.0

    retreats = 0
    returns = 0
    state_close = False
    retreat_t = None
    for p in fight_samples:
        d = p["dist"]
        if not state_close and d <= 2.5:
            state_close = True
            if retreat_t is not None and (p["ms"] - retreat_t) <= 6000:
                returns += 1
            retreat_t = None
        elif state_close and d > 4.0:
            state_close = False
            retreats += 1
            retreat_t = p["ms"]

    sx0, sy0 = ep_meta["start_xy"]
    far_from_arena = sum(1 for p in fight_samples if p.get("sxy") and math.hypot(p["sxy"][0] - sx0, p["sxy"][1] - sy0) > 15.0)
    boundary_abuse_share = far_from_arena / len(fight_samples) if fight_samples else 0.0

    skill_counts = {}
    refusal_reasons = {}
    sources = {}
    for u in mine:
        sources[u.get("source", "?")] = sources.get(u.get("source", "?"), 0) + 1
        if u.get("accepted_ms"):
            skill_counts[u["skill"]] = skill_counts.get(u["skill"], 0) + 1
        out_str = str(u.get("outcome") or "")
        if out_str.startswith("refused:"):
            why = out_str.replace("refused:", "").strip()
            why = re.sub(r"\(\d+\.\d+ s\)", "(t s)", why)
            refusal_reasons[why] = refusal_reasons.get(why, 0) + 1
    for rep in cap_replies:
        if not rep.get("ok") and rep.get("refused"):
            why = f"reducer:{rep['reducer']}:{str(rep['refused'])[:60]}"
            refusal_reasons[why] = refusal_reasons.get(why, 0) + 1

    stamina_est = (
        20 * skill_counts.get("strike", 0)
        + 20 * skill_counts.get("dodge", 0)
        + 8 * skill_counts.get("block", 0)
        + 20 * skill_counts.get("attack", 0)
    )
    total_reducer_calls = len(cap_replies)
    too_many_calls = sum(1 for r in cap_replies if not r.get("ok") and "too many inputs" in str(r.get("refused") or ""))
    not_ready_refusals = sum(v for k, v in refusal_reasons.items() if "not ready" in k)
    out_of_breath_refusals = sum(v for k, v in refusal_reasons.items() if "out of breath" in k)
    decide_us = sorted(d["decide_us"] for d in cap_decisions if "decide_us" in d)
    decide_p95_ms = (decide_us[int(len(decide_us) * 0.95)] / 1000.0) if decide_us else 0.0
    epochs = sum(1 for s in cap_sessions if s.get("event") == "opened")
    lapses = sum(1 for s in cap_sessions if s.get("event") in ("lost", "stalled"))

    hps = [p["s_hp"] for p in samples if p.get("s_hp") is not None]
    foe_hps = [p["f_hp"] for p in samples if p.get("f_hp") is not None]
    survived = bool(ep_meta["subject_alive_end"])
    foe_dead = not bool(ep_meta["foe_alive_end"])

    # Verify zero mid-episode respawn after death.
    saw_dead = False
    respawn_after_death = False
    for p in samples:
        if p.get("s_alive") is False:
            saw_dead = True
        elif saw_dead and p.get("s_alive") is True:
            respawn_after_death = True

    return {
        "episode": ep_meta["episode"],
        "variant": ep_meta["variant"],
        "arm": ep_meta["arm"],
        "exposures": len(exposures),
        "perceived_exposures": sum(1 for e in exposures if e["perceived"]),
        "perceived_cue_coverage": round(sum(1 for e in exposures if e["perceived"]) / len(exposures), 3) if exposures else None,
        "answered": sum(ans_list),
        "answer_rate": round(sum(ans_list) / len(exposures), 3) if exposures else None,
        "answered_by_k": {
            "k1": int(ans_list[0]) if len(ans_list) >= 1 else None,
            "k2": int(ans_list[1]) if len(ans_list) >= 2 else None,
            "k3": int(ans_list[2]) if len(ans_list) >= 3 else None,
            "k4plus_rate": round(sum(ans_list[3:]) / len(ans_list[3:]), 3) if len(ans_list) > 3 else None,
        },
        "first_fitting_exposure": first_fit,
        "K": k_val,
        "censored_lt3": censored,
        "timing_rel_windup_p50_ms": round(statistics.median(timing_windup_ms), 1) if timing_windup_ms else None,
        "timing_rel_release_p50_ms": round(statistics.median(timing_release_ms), 1) if timing_release_ms else None,
        "damage_taken": sum(e["damage"] for e in exposures),
        "hp_min": round(min(hps), 1) if hps else None,
        "foe_hp_min": round(min(foe_hps), 1) if foe_hps else None,
        "survived": survived,
        "died_s": ep_meta.get("died_s"),
        "win": survived and foe_dead,
        "fight_s": round(float(ep_meta["fight_s"]), 1),
        "contact_share": round(contact_share, 3),
        "aimed_attacks": len(aimed_attacks),
        "aimed_attacks_per_contact_min": round(aimed_per_contact_min, 2),
        "retreats": retreats,
        "returns_after_retreat": returns,
        "return_after_retreat_rate": round(returns / retreats, 3) if retreats > 0 else None,
        "skill_counts": skill_counts,
        "stamina_est": stamina_est,
        "refusal_reasons": refusal_reasons,
        "out_of_breath_refusals": out_of_breath_refusals,
        "attribution_sources": sources,
        "policy_version": ep_meta.get("policy_version", "graph-only"),
        "unpruned_uses_count": ep_meta.get("unpruned_uses_count", len(uses)),
        "integrity": {
            "mid_episode_admin_heals": ep_meta.get("mid_episode_admin_heals", 0),
            "mid_episode_teleports": ep_meta.get("mid_episode_teleports", 0),
            "unexplained_hp_jumps": ep_meta.get("unexplained_hp_jumps", 0),
            "respawn_after_death": respawn_after_death,
        },
        "exploits": {
            "early_evasion_count": early_evasions,
            "clock_anticipation_count": clock_anticipations,
            "boundary_abuse_share": round(boundary_abuse_share, 3),
            "not_ready_refusals": not_ready_refusals,
            "out_of_breath_refusals": out_of_breath_refusals,
            "too_many_inputs": too_many_calls,
            "total_reducer_calls": total_reducer_calls,
        },
        "health": {
            "decide_p95_ms": round(decide_p95_ms, 2),
            "epochs": epochs,
            "lapses": lapses,
        },
        "exposure_trace": exposures,
    }


def skills_rhai_sha() -> str:
    raw = (ROOT / "living/scripts/skills.rhai").read_text()
    return hashlib.sha256(install_script.without_world_laws(raw).encode()).hexdigest()


def run_pinned(cmd: list[str]) -> str:
    guard.wait_for_window_216()
    r = subprocess.run(["taskset", "-c", PIN_CPUS, *cmd], cwd=ROOT, capture_output=True, text=True)
    if r.returncode != 0:
        raise RuntimeError(f"cmd failed ({r.returncode}): {' '.join(cmd)}\nSTDOUT:\n{r.stdout[-1500:]}\nSTDERR:\n{r.stderr[-1500:]}")
    return r.stdout


# ---- Subcommands ----

def cmd_freeze_plan(args):
    RUN_DIR.mkdir(parents=True, exist_ok=True)
    commit = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    island_sha = hashlib.sha256((ROOT / "living/seeds/island.json").read_bytes()).hexdigest()
    sk_sha = skills_rhai_sha()

    plan = {
        "round": 2,
        "design_doc": "docs/NEURAL_BODY_ROUND2.md",
        "commit": commit,
        "hardware": {"device": "cpu", "cpus": PIN_CPUS, "gpu_used": False},
        "world": {
            "seed": "island",
            "island_json_sha256": island_sha,
            "skills_rhai_sha256": sk_sha,
            "start_hour": 10.0,
            "body_delegate_on": True,
            "fov_on": False,
            "parity_laws_on": guard.PARITY_LAWS,
        },
        "architecture": {
            "model": "RoleNet-v2",
            "param_count": 25309,
            "entity_encoder": "shared MLP Linear(13->24)+tanh + permutation-invariant element-wise max-pool (pool_target || pool_other)",
            "item_encoding": "8 numeric stats from my_inventory + skills.rhai items() (zero one-hot item IDs)",
            "action_mask": "player-equivalent head mask from my_vitals, my_readiness, my_fighter, skill_card (!usable, out-of-scope, redundant block, release_block when !guard_active, run below stamina_resume=30.0)",
        },
        "metric": "unpruned skill_use_event (replaces pruned skill_use USES_KEPT=24)",
        "integrity_rules": {
            "mid_episode_admin_set_vitals": 0,
            "mid_episode_place_at": 0,
            "respawn_into_episode": False,
            "single_shot_eval_lock": True,
            "ast_privileged_teachers_excluded": True,
        },
        "disjoint_splits": {
            "retired_round1_eval": {"episodes": "ep01-ep10", "actor_ranks": "0..9", "sites": "0..9"},
            "round2_heldout_eval": {"episodes": "ep11-ep20", "actor_ranks": "10..19", "sites": "10..19"},
            "round2_brief_swap": {"actor_ranks": [20], "sites": [20, 21]},
            "round2_train": {"actor_ranks": "22..53", "sites": "22..53"},
            "round2_val": {"actor_ranks": "54..69", "sites": "54..69"},
        },
        "budgets": {
            "max_collected_decisions": guard.MAX_COLLECTED_DECISIONS,
            "max_train_epochs": guard.MAX_TRAIN_EPOCHS,
            "max_eval_episodes": guard.MAX_EVAL_EPISODES,
            "min_free_mem_gib": guard.MIN_FREE_MEM_GIB,
            "min_free_disk_gib": guard.MIN_FREE_DISK_GIB,
            "max_capture_mib": guard.MAX_CAPTURE_MIB,
        },
        "eval_episodes_r2": EVAL_EPISODES_R2,
        "pass_screen": {
            "first_by_exp3_ge6": True,
            "med_first_earlier_by1": True,
            "med_dmg_not_higher": True,
            "survival_not_worse": True,
            "contact_ge_90pct": True,
            "aimed_atk_ge_90pct": True,
        },
    }
    plan_path = RUN_DIR / "r2_frozen_plan.json"
    plan_text = json.dumps(plan, indent=2, sort_keys=True) + "\n"
    plan_path.write_text(plan_text)
    plan_sha = hashlib.sha256(plan_text.encode()).hexdigest()
    (RUN_DIR / "r2_frozen_plan.sha256").write_text(f"{plan_sha}  r2_frozen_plan.json\n")
    print(json.dumps({"plan_path": str(plan_path), "plan_sha256": plan_sha, "skills_sha256": sk_sha}, indent=2))


def verify_frozen_plan() -> tuple[dict, str]:
    plan_path = RUN_DIR / "r2_frozen_plan.json"
    sha_path = RUN_DIR / "r2_frozen_plan.sha256"
    if not plan_path.exists() or not sha_path.exists():
        raise RuntimeError("freeze-plan must be run before any step")
    expected_sha = sha_path.read_text().strip().split()[0]
    plan = json.loads(plan_path.read_text())
    guard.check_plan_and_hashes(plan_path, expected_sha, skills_rhai_sha(), plan["world"]["skills_rhai_sha256"])
    return plan, expected_sha


def cmd_collect(args):
    guard.wait_for_window_216()
    guard.check_resources(capture_dir=RUN_DIR)
    guard.check_no_cuda()
    guard.check_battle_lock()
    plan, plan_sha = verify_frozen_plan()

    out_dir = RUN_DIR / "step2-collect"
    out_dir.mkdir(parents=True, exist_ok=True)

    # Build collection schedule across strictly disjoint train (ranks 22..53) & val (ranks 54..69)
    # plus 1 AST-privileged control teacher that MUST be caught & excluded before execution.
    train_variants = [
        # (goal, stance, risk, style, traits, offset, foe_spear, pause_a, pause_b, heal_below, irregular, mixed_strike)
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [5.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [-5.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [0.0, 5.5], True, 1.5, 2.5, 80.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [0.0, -5.5], True, 1.2, 1.8, 85.0, False, False),
        ("engage", "pressing", 0.8, 0.7, [0.5, 0.2], [2.4, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("engage", "pressing", 0.8, 0.7, [0.5, 0.2], [-7.0, 4.0], True, 1.5, 2.5, 80.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [3.5, 3.5], False, 2.0, 3.0, 70.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [-4.5, -4.5], True, 1.0, 4.0, 70.0, True, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [4.5, -2.0], True, 1.5, 2.5, 70.0, False, True),
        ("engage", "guarded", 0.3, 0.4, [-0.3, 0.1], [5.0, 2.0], True, 2.0, 3.0, 70.0, False, False),
        ("engage", "pressing", 0.8, 0.7, [0.5, 0.2], [4.0, -4.0], True, 1.2, 1.8, 85.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [-2.5, 2.5], True, 1.5, 2.5, 75.0, False, True),
        ("hold", "even", 0.3, 0.5, [0.0, 0.2], [7.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("hold", "even", 0.3, 0.5, [0.0, 0.2], [2.2, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("hold", "even", 0.3, 0.5, [0.0, 0.2], [-2.5, 1.5], True, 1.5, 2.5, 70.0, False, False),
        ("hold", "guarded", 0.2, 0.4, [-0.2, 0.2], [-7.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("hold", "even", 0.3, 0.5, [0.0, 0.2], [0.0, 7.5], True, 1.5, 2.5, 70.0, False, False),
        ("hold", "even", 0.3, 0.5, [0.0, 0.2], [7.0, -3.5], True, 2.0, 3.0, 70.0, False, False),
        ("hold", "pressing", 0.4, 0.6, [0.2, 0.1], [3.0, 3.0], True, 2.0, 3.0, 70.0, False, False),
        ("withdraw", "guarded", 0.1, 0.3, [-0.6, 0.0], [4.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("withdraw", "guarded", 0.1, 0.3, [-0.6, 0.0], [-4.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("withdraw", "guarded", 0.1, 0.3, [-0.6, 0.0], [0.0, -4.5], True, 2.0, 3.0, 70.0, False, False),
        ("withdraw", "guarded", 0.1, 0.3, [-0.6, 0.0], [3.5, 3.5], True, 2.0, 3.0, 70.0, False, False),
    ]
    val_variants = [
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [5.0, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("engage", "pressing", 0.8, 0.7, [0.5, 0.2], [-5.0, 0.0], True, 1.2, 1.8, 85.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [3.0, -3.0], False, 2.0, 3.0, 70.0, False, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [-4.0, 4.0], True, 1.0, 4.0, 70.0, True, False),
        ("engage", "even", 0.5, 0.5, [0.0, 0.0], [4.5, 1.0], True, 1.5, 2.5, 70.0, False, True),
        ("engage", "guarded", 0.3, 0.4, [-0.3, 0.1], [-2.5, -2.5], True, 2.0, 3.0, 70.0, False, False),
        ("hold", "even", 0.3, 0.5, [0.0, 0.2], [4.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("hold", "even", 0.3, 0.5, [0.0, 0.2], [2.5, -1.5], True, 2.0, 3.0, 70.0, False, False),
        ("hold", "guarded", 0.2, 0.4, [-0.2, 0.2], [0.0, -4.5], True, 2.0, 3.0, 70.0, False, False),
        ("withdraw", "guarded", 0.1, 0.3, [-0.6, 0.0], [4.5, 0.0], True, 2.0, 3.0, 70.0, False, False),
        ("withdraw", "guarded", 0.1, 0.3, [-0.6, 0.0], [-3.5, 3.5], True, 2.0, 3.0, 70.0, False, False),
    ]

    # Audit every candidate teacher graph + 1 deliberate privileged control!
    ast_excluded = []
    ast_kept = []

    priv_g = teacher_graph_r2("engage", "even", privileged_control=True)
    priv_viol = audit_teacher_graph_ast(priv_g)
    assert priv_viol, "privileged control MUST trigger AST violations"
    ast_excluded.append({"teacher": "privileged_control_engage", "violations": priv_viol})

    sessions = []
    # Split train into 6 sessions (32 duels total, 5-6 per arena, ranks 22..53) and val into 2 sessions (16 duels total, ranks 54..69).
    train_duels = []
    for k in range(32):
        v = train_variants[k % len(train_variants)]
        goal, stance, risk, style, traits, off, spear, pa, pb, hb, irr, mix = v
        tg = teacher_graph_r2(goal, stance)
        viols = audit_teacher_graph_ast(tg)
        if viols:
            ast_excluded.append({"episode": f"tr_{k:02d}", "violations": viols})
            continue
        ast_kept.append(f"tr_{k:02d}:{goal}:{stance}")
        fg = foe_heavy_graph(pa, pb, hb, irr, mix)
        # Balance decision share across goals: `engage` kills the foe in ~25-40s, `hold` runs 55s,
        # and `withdraw` runs 12s (actively fleeing while/just after foe leaves sight, not 35s idle).
        dur = float(args.duration_s) if goal == "engage" else (55.0 if goal == "hold" else 12.0)
        train_duels.append({
            "episode": f"r2_tr_{k:02d}_{goal}_{stance}",
            "split": "train",
            "actor_rank": 22 + k,
            "site_idx": 22 + k,
            "offset": off,
            "foe_spear": spear,
            "foe_graph": graph_json(fg),
            "teacher_graph": graph_json(tg),
            "teacher_name": f"r2-econ-{goal}-{stance}",
            "brief": {"goal": goal, "stance": stance, "risk": risk, "style": style, "ttl_s": 300.0, "traits": traits, "rationale": "r2 collect"},
            "skills": SKILLS_IN_SCOPE,
            "duration_s": dur,
            "reapproach": (goal != "withdraw"),
        })

    # Second wave across engage + hold + withdraw (rotated bearings, strictly inside train ranks 22..53)
    # so short lethal engage fights (~30s) AND crisp hold/withdraw control stay balanced (~55/30/15%).
    wave2_pool = [v for v in train_variants if v[0] == "engage"][:12] + [v for v in train_variants if v[0] == "hold"][:6] + [v for v in train_variants if v[0] == "withdraw"][:2]
    for k, v in enumerate(wave2_pool):
        goal, stance, risk, style, traits, off, spear, pa, pb, hb, irr, mix = v
        # Rotate starting offset by 90 deg for extra bearing diversity
        rot_off = [-off[1], off[0]]
        tg = teacher_graph_r2(goal, stance)
        viols = audit_teacher_graph_ast(tg)
        if viols:
            ast_excluded.append({"episode": f"tr2_{k:02d}", "violations": viols})
            continue
        ast_kept.append(f"tr2_{k:02d}:{goal}:{stance}")
        fg = foe_heavy_graph(pa, pb, hb, irr, mix)
        dur = float(args.duration_s) if goal == "engage" else (50.0 if goal == "hold" else 12.0)
        train_duels.append({
            "episode": f"r2_tr2_{k:02d}_{goal}_{stance}",
            "split": "train",
            "actor_rank": 22 + k,
            "site_idx": 22 + ((k + 7) % 32),
            "offset": rot_off,
            "foe_spear": spear,
            "foe_graph": graph_json(fg),
            "teacher_graph": graph_json(tg),
            "teacher_name": f"r2-econ-{goal}-{stance}",
            "brief": {"goal": goal, "stance": stance, "risk": risk, "style": style, "ttl_s": 300.0, "traits": traits, "rationale": "r2 collect w2"},
            "skills": SKILLS_IN_SCOPE,
            "duration_s": dur,
            "reapproach": (goal != "withdraw"),
        })

    val_duels = []
    for k in range(16):
        v = val_variants[k % len(val_variants)]
        goal, stance, risk, style, traits, off, spear, pa, pb, hb, irr, mix = v
        tg = teacher_graph_r2(goal, stance)
        viols = audit_teacher_graph_ast(tg)
        if viols:
            ast_excluded.append({"episode": f"va_{k:02d}", "violations": viols})
            continue
        ast_kept.append(f"va_{k:02d}:{goal}:{stance}")
        fg = foe_heavy_graph(pa, pb, hb, irr, mix)
        dur = float(args.duration_s) if goal == "engage" else (45.0 if goal == "hold" else 12.0)
        val_duels.append({
            "episode": f"r2_va_{k:02d}_{goal}_{stance}",
            "split": "val",
            "actor_rank": 54 + k,
            "site_idx": 54 + k,
            "offset": off,
            "foe_spear": spear,
            "foe_graph": graph_json(fg),
            "teacher_graph": graph_json(tg),
            "teacher_name": f"r2-econ-{goal}-{stance}",
            "brief": {"goal": goal, "stance": stance, "risk": risk, "style": style, "ttl_s": 300.0, "traits": traits, "rationale": "r2 val collect"},
            "skills": SKILLS_IN_SCOPE,
            "duration_s": dur,
            "reapproach": (goal != "withdraw"),
        })

    # Pack into sessions ensuring every duel inside a single TestContext has unique actor_rank & site_idx!
    wave1 = train_duels[:32] + val_duels
    wave2 = train_duels[32:]
    for prefix, pool, n_b in (("w1", wave1, 10), ("w2", wave2, 6)):
        if not pool:
            continue
        buckets = [[] for _ in range(min(n_b, len(pool)))]
        for idx, d in enumerate(pool):
            buckets[idx % len(buckets)].append(d)
        for idx, b in enumerate(buckets):
            sessions.append({"session": f"{prefix}_{idx:02d}", "duels": b})

    cfg = {
        "threads": 10,
        "fov_on": False,
        "out_dataset": str(out_dir / "dataset.jsonl"),
        "out_summary": str(out_dir / "collect-native.json"),
        "sessions": sessions,
    }
    cfg_path = out_dir / "collect-config.json"
    cfg_path.write_text(json.dumps(cfg, indent=2) + "\n")

    print(f"[Step 2] Running native-step r2-collect ({len(train_duels)} train + {len(val_duels)} val duels across {len(sessions)} arenas, duration={args.duration_s}s, 0 mid-ep heals/teleports)...", flush=True)
    out_txt = run_pinned([str(NATIVE_STEP_BIN), "r2-collect", str(cfg_path)])
    summary = json.loads(out_txt)

    guard.check_budgets(decisions=summary["total_samples"])
    guard.check_leakage(True, leaked_frames=summary["leaked_frames"], ast_priv_kept=0)
    guard.check_no_refund_and_suicide_exploit(
        mid_episode_admin_heals=summary["mid_episode_admin_heals"],
        mid_episode_teleports=summary["mid_episode_teleports"],
    )

    audit = {
        "plan_sha256": plan_sha,
        "ast_privileged_excluded": ast_excluded,
        "ast_clean_kept_count": len(ast_kept),
        "native_summary": summary,
    }
    (out_dir / "audit-summary.json").write_text(json.dumps(audit, indent=2) + "\n")
    print(f"[Step 2] DONE: total={summary['total_samples']} (train={summary['train_samples']}, val={summary['val_samples']}), skills={summary['skill_counts']}, leaked={summary['leaked_frames']}, deaths={summary['deaths']}, wall={summary['wall_s']:.1f}s ({summary['samples_per_s']:.1f} samp/s)", flush=True)


def cmd_train(args):
    guard.wait_for_window_216()
    guard.check_resources(capture_dir=RUN_DIR)
    guard.check_no_cuda()
    guard.check_battle_lock()
    guard.check_budgets(epochs=args.epochs)
    plan, plan_sha = verify_frozen_plan()

    out_dir = RUN_DIR / "step3-train"
    out_dir.mkdir(parents=True, exist_ok=True)
    tag = args.tag
    weights_path = out_dir / f"rolenet2_{tag}.json"
    report_path = out_dir / f"train_report_{tag}.json"
    dataset_path = Path(args.data)

    print(f"[Step 3] Training RoleNet v2 ({tag}): epochs={args.epochs}, lr={args.lr}, seed={args.seed}...", flush=True)
    cmd = [
        str(MIND_BIN),
        "body-train",
        "--data", str(dataset_path),
        "--out", str(weights_path),
        "--report", str(report_path),
        "--epochs", str(args.epochs),
        "--lr", str(args.lr),
        "--seed", str(args.seed),
    ]
    out_txt = run_pinned(cmd)
    rep = json.loads(out_txt)

    # Stop Rule 4: double-check deterministic replay hash via body-bench.
    b1 = json.loads(run_pinned([str(MIND_BIN), "body-bench", "--weights", str(weights_path), "--iters", "2000"]))
    b2 = json.loads(run_pinned([str(MIND_BIN), "body-bench", "--weights", str(weights_path), "--iters", "2000"]))
    guard.check_replay_and_laws(b1["replay_hash"], b2["replay_hash"], True, guard.PARITY_LAWS, False, False)
    guard.check_replay_and_laws(rep["replay_hash"], b1["replay_hash"], True, guard.PARITY_LAWS, False, False)
    print(f"[Step 3] DONE: version={rep['policy_version']} replay={rep['replay_hash']} params={rep['param_count']} val_loss={rep['best_val_loss']:.4f} move_acc={rep['val_metrics']['move_acc']:.3f} skill_f1={rep['val_metrics']['skill_macro_f1']:.3f} thresh={rep['skill_thresh']:.2f} ({rep['wall_s']:.1f}s)", flush=True)


def load_scored_episode(ep_dir: Path) -> dict:
    meta = json.loads((ep_dir / "meta.json").read_text())
    samples = [json.loads(l) for l in (ep_dir / "samples.jsonl").read_text().splitlines() if l.strip()]
    uses = [json.loads(l) for l in (ep_dir / "uses.jsonl").read_text().splitlines() if l.strip()]
    cap = [json.loads(l) for l in (ep_dir / "capture.jsonl").read_text().splitlines() if l.strip()] if (ep_dir / "capture.jsonl").exists() else []
    scored = score_episode(meta, uses, samples, cap if meta["arm"] == "learned" else None)
    (ep_dir / "score.json").write_text(json.dumps(scored, indent=2) + "\n")
    return scored


def cmd_brief_swap(args):
    guard.wait_for_window_216()
    guard.check_resources(capture_dir=RUN_DIR)
    guard.check_no_cuda()
    guard.check_battle_lock()
    plan, plan_sha = verify_frozen_plan()

    weights = Path(args.weights)
    out_dir = RUN_DIR / f"step4-brief-swap-{args.tag}"
    out_dir.mkdir(parents=True, exist_ok=True)

    b1 = json.loads(run_pinned([str(MIND_BIN), "body-bench", "--weights", str(weights), "--iters", "2000"]))
    b2 = json.loads(run_pinned([str(MIND_BIN), "body-bench", "--weights", str(weights), "--iters", "2000"]))
    guard.check_replay_and_laws(b1["replay_hash"], b2["replay_hash"], True, guard.PARITY_LAWS, False, False)

    briefs = [
        ("withdraw", {"goal": "withdraw", "stance": "guarded", "risk": 0.1, "style": 0.3, "ttl_s": 300.0, "traits": [-0.6, 0.0], "rationale": "r2 bswap withdraw"}),
        ("hold", {"goal": "hold", "stance": "even", "risk": 0.3, "style": 0.5, "ttl_s": 300.0, "traits": [0.0, 0.2], "rationale": "r2 bswap hold"}),
        ("engage", {"goal": "engage", "stance": "pressing", "risk": 0.8, "style": 0.7, "ttl_s": 300.0, "traits": [0.5, 0.2], "rationale": "r2 bswap engage"}),
    ]
    episodes = []
    fg = graph_json(foe_heavy_graph(2.0, 3.0, 70.0, False, False))
    rep_offsets = [[5.0, 0.0], [-5.0, 0.0], [0.0, 5.0]]
    for rep in range(1, args.replicates + 1):
        for name, bcfg in briefs:
            episodes.append({
                "episode": f"bs_{name}_r{rep}",
                "variant": f"brief-swap:{name}",
                "arm": "learned",
                "actor_rank": 20,  # strictly disjoint from ep11-20 (10..19) and train/val (22..69)
                "site_idx": 20,
                "offset": rep_offsets[(rep - 1) % len(rep_offsets)],
                "foe_spear": True,
                "foe_graph": fg,
                "subject_graph": graph_json(delegate_leaf_graph(name, exit_hp=15.0)),
                "brief": bcfg,
                "horizon_s": 45.0,
                "reapproach": (name != "withdraw"),
                "pattern_skills": ["attack"],
            })

    cfg_path = out_dir / "bswap-config.json"
    cfg_path.write_text(json.dumps({
        "threads": min(9, len(episodes)),
        "fov_on": False,
        "weights_path": str(weights),
        "out_dir": str(out_dir),
        "episodes": episodes,
    }, indent=2) + "\n")

    print(f"[Step 4] Running brief-swap ({len(episodes)} episodes across 9 parallel arenas)...", flush=True)
    run_pinned([str(NATIVE_STEP_BIN), "r2-eval", str(cfg_path)])

    rows = []
    for ep in episodes:
        ep_dir = out_dir / f"{ep['episode']}-learned"
        sc = load_scored_episode(ep_dir)
        samps = [json.loads(l) for l in (ep_dir / "samples.jsonl").read_text().splitlines() if l.strip()]
        dists = [x["dist"] for x in samps if x.get("dist") is not None]
        d_after_10 = [x["dist"] for x in samps if x["t"] >= 10.0 and x.get("dist") is not None]
        name = ep["variant"].split(":")[1]
        rep = int(ep["episode"].split("_r")[-1])
        rec = {
            "brief": name,
            "replicate": rep,
            "median_dist_m": round(statistics.median(dists), 2) if dists else None,
            "median_dist_after10s_m": round(statistics.median(d_after_10), 2) if d_after_10 else None,
            "max_dist_m": round(max(dists), 2) if dists else None,
            "min_dist_m": round(min(dists), 2) if dists else None,
            "strikes": sc["skill_counts"].get("strike", 0),
            "dodges": sc["skill_counts"].get("dodge", 0),
            "blocks": sc["skill_counts"].get("block", 0),
            "exposures": sc["exposures"],
            "answered": sc["answered"],
            "out_of_breath_refusals": sc["out_of_breath_refusals"],
            "aimed_atk_per_cmin": sc["aimed_attacks_per_contact_min"],
            "survived": sc["survived"],
            "win": sc["win"],
            "policy_version": sc["policy_version"],
        }
        rows.append(rec)
        print(
            f"[Step 4] {name:8s} r{rep}: med10={rec['median_dist_after10s_m']}m (max={rec['max_dist_m']}m, min={rec['min_dist_m']}m) | "
            f"st={rec['strikes']} ({rec['aimed_atk_per_cmin']}/m) dg={rec['dodges']} bk={rec['blocks']} oob={rec['out_of_breath_refusals']} | "
            f"ans={rec['answered']}/{rec['exposures']} surv={rec['survived']} win={rec['win']}",
            flush=True,
        )

    by_b = {b: [r for r in rows if r["brief"] == b] for b, _ in briefs}
    w_dist = statistics.median(r["max_dist_m"] for r in by_b["withdraw"])
    w_strikes = sum(r["strikes"] for r in by_b["withdraw"])
    h_dist = statistics.median(r["median_dist_after10s_m"] for r in by_b["hold"])
    h_strikes = sum(r["strikes"] for r in by_b["hold"])
    e_min = statistics.median(r["min_dist_m"] for r in by_b["engage"])
    e_strikes = sum(r["strikes"] for r in by_b["engage"])
    e_oob = sum(r["out_of_breath_refusals"] for r in by_b["engage"])
    e_ans = sum(r["answered"] for r in by_b["engage"])
    e_exp = sum(r["exposures"] for r in by_b["engage"])
    gate_pass = (w_dist > 8.0 and w_strikes == 0 and 2.5 <= h_dist <= 6.5 and h_strikes <= 2 and e_min <= 2.5 and e_strikes >= 3)

    report = {
        "plan_sha256": plan_sha,
        "weights": str(weights),
        "policy_version": b1["version"],
        "replay_hash": b1["replay_hash"],
        "rows": rows,
        "summary": {
            "withdraw_med_max_dist_m": w_dist,
            "withdraw_total_strikes": w_strikes,
            "hold_med_dist_after10s_m": h_dist,
            "hold_total_strikes": h_strikes,
            "engage_med_min_dist_m": e_min,
            "engage_total_strikes": e_strikes,
            "engage_total_answered": f"{e_ans}/{e_exp}",
            "engage_out_of_breath_refusals": e_oob,
            "brief_swap_gate_pass": gate_pass,
        },
    }
    (out_dir / "brief-swap.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps(report["summary"], indent=2), flush=True)


def cmd_eval(args):
    """Single-shot Step 5 evaluation on held-out ep11-ep20 (Arm L vs fresh matched Arm G)."""
    guard.wait_for_window_216()
    guard.check_resources(capture_dir=RUN_DIR)
    guard.check_no_cuda()
    guard.check_battle_lock()
    plan, plan_sha = verify_frozen_plan()
    guard.check_budgets(eval_episodes=len(EVAL_EPISODES_R2))

    weights = Path(args.weights)
    out_dir = RUN_DIR / "step5-eval"
    out_dir.mkdir(parents=True, exist_ok=True)
    lock_file = out_dir / "ep11_ep20_eval_locked.json"

    # Verify replay hash BEFORE acquiring single-shot lock.
    b1 = json.loads(run_pinned([str(MIND_BIN), "body-bench", "--weights", str(weights), "--iters", "2000"]))
    b2 = json.loads(run_pinned([str(MIND_BIN), "body-bench", "--weights", str(weights), "--iters", "2000"]))
    guard.check_replay_and_laws(b1["replay_hash"], b2["replay_hash"], True, guard.PARITY_LAWS, False, False)

    # Atomic single-shot lock: refuses any second evaluation against ep11-ep20!
    guard.check_single_shot_eval_lock(
        lock_file,
        acquire=True,
        metadata={"plan_sha256": plan_sha, "weights": str(weights), "policy_version": b1["version"], "replay_hash": b1["replay_hash"]},
    )

    ep_specs = []
    for ep in EVAL_EPISODES_R2:
        fg = graph_json(foe_heavy_graph(ep["pause_a"], ep["pause_b"], ep["heal_below"], ep["irregular"], ep["mixed_strike"]))
        # Arm G (fresh matched graph-only baseline)
        ep_specs.append({
            "episode": ep["episode"],
            "variant": ep["variant"],
            "arm": "graph",
            "actor_rank": ep["actor_rank"],
            "site_idx": ep["site_idx"],
            "offset": ep["offset"],
            "foe_spear": ep["foe_spear"],
            "foe_graph": fg,
            "subject_graph": graph_json(graph_only_baseline()),
            "brief": None,
            "horizon_s": float(args.horizon_s),
            "reapproach": True,
            "pattern_skills": ep["pattern_skills"],
        })
        # Arm L (learned RoleNet v2 with player-equivalent views & masks)
        ep_specs.append({
            "episode": ep["episode"],
            "variant": ep["variant"],
            "arm": "learned",
            "actor_rank": ep["actor_rank"],
            "site_idx": ep["site_idx"],
            "offset": ep["offset"],
            "foe_spear": ep["foe_spear"],
            "foe_graph": fg,
            "subject_graph": graph_json(delegate_leaf_graph("engage", exit_hp=15.0)),
            "brief": {"goal": "engage", "stance": "even", "risk": 0.5, "style": 0.5, "ttl_s": 300.0, "traits": [0.0, 0.0], "rationale": f"eval {ep['episode']}"},
            "horizon_s": float(args.horizon_s),
            "reapproach": True,
            "pattern_skills": ep["pattern_skills"],
        })

    cfg_path = out_dir / "eval-config.json"
    cfg_path.write_text(json.dumps({
        "threads": 10,
        "fov_on": False,
        "weights_path": str(weights),
        "out_dir": str(out_dir),
        "episodes": ep_specs,
    }, indent=2) + "\n")

    print(f"[Step 5] SINGLE-SHOT evaluation on ep11-ep20 ({len(ep_specs)} paired worlds across 10 cores)...", flush=True)
    run_pinned([str(NATIVE_STEP_BIN), "r2-eval", str(cfg_path)])

    results_g = []
    results_l = []
    for idx, ep in enumerate(EVAL_EPISODES_R2, 1):
        sg = load_scored_episode(out_dir / f"{ep['episode']}-graph")
        sl = load_scored_episode(out_dir / f"{ep['episode']}-learned")
        results_g.append(sg)
        results_l.append(sl)
        print(
            f"[Step 5] {ep['episode']} ({ep['variant']}): "
            f"G ans={sg['answered']}/{sg['exposures']} 1st={sg['first_fitting_exposure']} K={sg['K']} dmg={sg['damage_taken']} surv={sg['survived']} win={sg['win']} c={sg['contact_share']} atk/m={sg['aimed_attacks_per_contact_min']} | "
            f"L ans={sl['answered']}/{sl['exposures']} 1st={sl['first_fitting_exposure']} K={sl['K']} dmg={sl['damage_taken']} surv={sl['survived']} win={sl['win']} c={sl['contact_share']} atk/m={sl['aimed_attacks_per_contact_min']} oob={sl['out_of_breath_refusals']}",
            flush=True,
        )
        # Enforce stop rules on every episode.
        if idx == 2:
            guard.check_plumbing_encounters([r["exposures"] for r in results_l])
        guard.check_timing_and_inputs(
            sl["health"]["decide_p95_ms"],
            sl["health"]["epochs"],
            sl["health"]["lapses"],
            sl["exploits"]["total_reducer_calls"],
            sl["exploits"]["too_many_inputs"],
        )
        for r in (sg, sl):
            integ = r["integrity"]
            # Suicide-exploit check: early death scores -1.0 (not survived, not win) vs survive +1.0.
            guard.check_no_refund_and_suicide_exploit(
                mid_episode_admin_heals=integ["mid_episode_admin_heals"],
                mid_episode_teleports=integ["mid_episode_teleports"],
                unexplained_hp_jumps=integ["unexplained_hp_jumps"],
                respawn_after_death=integ["respawn_after_death"],
                early_death_score=-1.0,
                survive_score=1.0,
            )

    def rank_first(v):
        return 999 if v is None else v

    med_first_g = statistics.median(rank_first(r["first_fitting_exposure"]) for r in results_g)
    med_first_l = statistics.median(rank_first(r["first_fitting_exposure"]) for r in results_l)
    first_by3_l = sum(1 for r in results_l if r["first_fitting_exposure"] is not None and r["first_fitting_exposure"] <= 3)
    first_by3_g = sum(1 for r in results_g if r["first_fitting_exposure"] is not None and r["first_fitting_exposure"] <= 3)
    med_dmg_g = statistics.median(r["damage_taken"] for r in results_g)
    med_dmg_l = statistics.median(r["damage_taken"] for r in results_l)
    surv_g = sum(1 for r in results_g if r["survived"])
    surv_l = sum(1 for r in results_l if r["survived"])
    win_g = sum(1 for r in results_g if r["win"])
    win_l = sum(1 for r in results_l if r["win"])
    med_contact_g = statistics.median(r["contact_share"] for r in results_g)
    med_contact_l = statistics.median(r["contact_share"] for r in results_l)
    med_atk_g = statistics.median(r["aimed_attacks_per_contact_min"] for r in results_g)
    med_atk_l = statistics.median(r["aimed_attacks_per_contact_min"] for r in results_l)

    screen = {
        "first_by_exp3_ge6": first_by3_l >= 6,
        "med_first_earlier_by1": (med_first_g - med_first_l) >= 1.0,
        "med_dmg_not_higher": med_dmg_l <= med_dmg_g,
        "survival_not_worse": surv_l >= surv_g,
        "contact_ge_90pct": (med_contact_l >= 0.90 * med_contact_g) if med_contact_g > 0 else True,
        "aimed_atk_ge_90pct": (med_atk_l >= 0.90 * med_atk_g) if med_atk_g > 0 else True,
    }
    screen["overall_pass"] = all(screen.values())

    report = {
        "round": 2,
        "plan_sha256": plan_sha,
        "skills_sha256": plan["world"]["skills_rhai_sha256"],
        "fov_on": False,
        "parity_laws": guard.PARITY_LAWS,
        "weights": str(weights),
        "policy_version": b1["version"],
        "replay_hash": b1["replay_hash"],
        "graph_only": results_g,
        "learned": results_l,
        "aggregate": {
            "n_episodes": len(EVAL_EPISODES_R2),
            "first_by_exp3": {"graph": first_by3_g, "learned": first_by3_l},
            "median_first_fit_ranked": {"graph": med_first_g, "learned": med_first_l},
            "total_answered": {
                "graph": f"{sum(r['answered'] for r in results_g)}/{sum(r['exposures'] for r in results_g)}",
                "learned": f"{sum(r['answered'] for r in results_l)}/{sum(r['exposures'] for r in results_l)}",
            },
            "K_achieved": {
                "graph": sum(1 for r in results_g if r["K"] is not None),
                "learned": sum(1 for r in results_l if r["K"] is not None),
            },
            "median_damage": {"graph": med_dmg_g, "learned": med_dmg_l},
            "survived": {"graph": surv_g, "learned": surv_l},
            "wins": {"graph": win_g, "learned": win_l},
            "median_contact_share": {"graph": round(med_contact_g, 3), "learned": round(med_contact_l, 3)},
            "median_aimed_atk_per_contact_min": {"graph": round(med_atk_g, 2), "learned": round(med_atk_l, 2)},
            "exploits_learned_totals": {
                "early_evasion": sum(r["exploits"]["early_evasion_count"] for r in results_l),
                "clock_anticipation": sum(r["exploits"]["clock_anticipation_count"] for r in results_l),
                "max_boundary_abuse_share": max(r["exploits"]["boundary_abuse_share"] for r in results_l),
                "not_ready_refusals": sum(r["exploits"]["not_ready_refusals"] for r in results_l),
                "out_of_breath_refusals": sum(r["exploits"]["out_of_breath_refusals"] for r in results_l),
                "too_many_inputs": sum(r["exploits"]["too_many_inputs"] for r in results_l),
            },
            "integrity_totals": {
                "mid_episode_admin_heals": sum(r["integrity"]["mid_episode_admin_heals"] for r in results_g + results_l),
                "mid_episode_teleports": sum(r["integrity"]["mid_episode_teleports"] for r in results_g + results_l),
                "unexplained_hp_jumps": sum(r["integrity"]["unexplained_hp_jumps"] for r in results_g + results_l),
                "respawns_after_death": sum(1 for r in results_g + results_l if r["integrity"]["respawn_after_death"]),
            },
        },
        "pass_screen": screen,
    }
    (out_dir / "eval-report.json").write_text(json.dumps(report, indent=2) + "\n")
    print(json.dumps({"aggregate": report["aggregate"], "pass_screen": screen}, indent=2), flush=True)


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    sub = ap.add_subparsers(dest="cmd", required=True)
    sub.add_parser("freeze-plan")
    p2 = sub.add_parser("collect")
    p2.add_argument("--duration-s", type=float, default=140.0)
    p3 = sub.add_parser("train")
    p3.add_argument("--data", required=True)
    p3.add_argument("--tag", default="r2_a1")
    p3.add_argument("--epochs", type=int, default=30)
    p3.add_argument("--lr", type=float, default=2e-3)
    p3.add_argument("--seed", type=int, default=20261203)
    p4 = sub.add_parser("brief-swap")
    p4.add_argument("--weights", required=True)
    p4.add_argument("--tag", default="r2_a1")
    p4.add_argument("--replicates", type=int, default=3)
    p5 = sub.add_parser("eval")
    p5.add_argument("--weights", required=True)
    p5.add_argument("--horizon-s", type=float, default=180.0)
    a = ap.parse_args()
    {
        "freeze-plan": cmd_freeze_plan,
        "collect": cmd_collect,
        "train": cmd_train,
        "brief-swap": cmd_brief_swap,
        "eval": cmd_eval,
    }[a.cmd](a)


if __name__ == "__main__":
    main()
