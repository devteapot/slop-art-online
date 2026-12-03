#!/usr/bin/env python3
"""Where a baked clip file's elbows sit: per clip, in the rest-relative UpperChest frame, each
arm's upper-arm abduction from straight down (+ outward, degrees), the elbow's lateral offset from
the shoulder and from the torso centerline (cm, + outward), the elbow's outward bow from the
shoulder-to-hand line (cm), and the upper arm's internal twist (+ turns the elbow outward, degrees).

    python3 living/tools/characters/arm_check.py lookdev/anim/own-clips.glb [--json OUT] [--at 1.0]
    python3 living/tools/characters/arm_check.py BEFORE.glb --against AFTER.glb

The rest pose has identity rotations on the J_Bip bones, facing −Z, +X right, +Y up, with the arms
straight along ±X. Evaluating forward kinematics in the UpperChest frame removes whole-body heading
and torso sway so standing, turning and gait clips compare directly. Plain Python, no dependencies.
"""

import argparse
import json
import math
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from merge_primitives import read_accessor, read_glb  # noqa: E402

FPS = 30
ARM_BONES = ("Shoulder", "UpperArm", "LowerArm", "Hand")


def qmul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (
        aw * bx + ax * bw + ay * bz - az * by,
        aw * by - ax * bz + ay * bw + az * bx,
        aw * bz + ax * by - ay * bx + az * bw,
        aw * bw - ax * bx - ay * by - az * bz,
    )


def qconj(q):
    return (-q[0], -q[1], -q[2], q[3])


def qrot(q, v):
    x, y, z, w = q
    u = (x, y, z)
    c1 = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
    c2 = (u[1] * c1[2] - u[2] * c1[1], u[2] * c1[0] - u[0] * c1[2], u[0] * c1[1] - u[1] * c1[0])
    return (v[0] + 2 * (w * c1[0] + c2[0]), v[1] + 2 * (w * c1[1] + c2[1]), v[2] + 2 * (w * c1[2] + c2[2]))


def vsub(a, b):
    return (a[0] - b[0], a[1] - b[1], a[2] - b[2])


def vadd(a, b):
    return (a[0] + b[0], a[1] + b[1], a[2] + b[2])


def vdot(a, b):
    return a[0] * b[0] + a[1] * b[1] + a[2] * b[2]


def sample(times, values, t):
    """A rotation track's value at time t (normalised lerp between keys, as the client blends)."""
    n = 4
    if t <= times[0]:
        return tuple(values[:n])
    for k in range(1, len(times)):
        if t <= times[k]:
            f = (t - times[k - 1]) / max(times[k] - times[k - 1], 1e-9)
            p, q = values[n * (k - 1) : n * k], values[n * k : n * k + n]
            if sum(x * y for x, y in zip(p, q)) < 0:
                q = [-y for y in q]
            r = [x + (y - x) * f for x, y in zip(p, q)]
            m = math.sqrt(sum(x * x for x in r)) or 1.0
            return tuple(x / m for x in r)
    return tuple(values[-n:])


def readout(path, at_s):
    j, binary = read_glb(path)
    nodes = j["nodes"]
    idx = {n.get("name", ""): i for i, n in enumerate(nodes)}
    parent = {c: i for i, n in enumerate(nodes) for c in n.get("children", [])}
    trans = [tuple(float(x) for x in n.get("translation", (0.0, 0.0, 0.0))) for n in nodes]
    rest_q = [tuple(float(x) for x in n.get("rotation", (0.0, 0.0, 0.0, 1.0))) for n in nodes]

    chest_i = idx["J_Bip_C_UpperChest"]
    chains = {}
    needed = set()
    for side in ("L", "R"):
        arm_is = [idx[f"J_Bip_{side}_{b}"] for b in ARM_BONES]
        chains[side] = arm_is
        for bi in arm_is:
            cur = bi
            while cur is not None and cur != chest_i:
                needed.add(cur)
                cur = parent.get(cur)

    def chest_fk(tracks, t):
        """Rotations and positions of the arm chain relative to J_Bip_C_UpperChest."""
        rot = {chest_i: (0.0, 0.0, 0.0, 1.0)}
        pos = {chest_i: (0.0, 0.0, 0.0)}

        def visit(i):
            if i in rot:
                return
            p = parent[i]
            visit(p)
            q = sample(*tracks[i], t) if i in tracks else rest_q[i]
            rot[i] = qmul(rot[p], q)
            pos[i] = vadd(pos[p], qrot(rot[p], trans[i]))

        for bi in needed:
            visit(bi)
        return rot, pos

    out = {}
    for an in j.get("animations", []):
        tracks = {}
        end = 0.0
        for ch in an["channels"]:
            if ch["target"]["path"] != "rotation":
                continue
            ni = ch["target"]["node"]
            if ni not in needed:
                continue
            s = an["samplers"][ch["sampler"]]
            t, _ = read_accessor(j, binary, s["input"])
            v, _ = read_accessor(j, binary, s["output"])
            tracks[ni] = (list(t), list(v))
            end = max(end, t[-1])
        if not tracks:
            continue
        n = max(1, int(round(end * FPS)))
        k_at = min(n, int(round(min(at_s, end) * FPS)))
        acc = {s: {k: [] for k in ("abd", "el_sh", "el_torso", "bow", "tw", "eb")} for s in ("L", "R")}
        for k in range(n + 1):
            t = min(end, k / FPS)
            rot, pos = chest_fk(tracks, t)
            for side, sgn in (("L", -1.0), ("R", 1.0)):
                _, ua_i, la_i, hd_i = chains[side]
                p_sh, p_el, p_hd = pos[ua_i], pos[la_i], pos[hd_i]
                ua = vsub(p_el, p_sh)
                fa = vsub(p_hd, p_el)
                abd = math.degrees(math.atan2(sgn * ua[0], -ua[1]))
                el_sh = sgn * (p_el[0] - p_sh[0]) * 100.0
                el_torso = sgn * p_el[0] * 100.0
                sh_hd = vsub(p_hd, p_sh)
                denom = max(vdot(sh_hd, sh_hd), 1e-9)
                frac = vdot(ua, sh_hd) / denom
                proj_x = p_sh[0] + sh_hd[0] * frac
                bow = sgn * (p_el[0] - proj_x) * 100.0
                ua_l = math.sqrt(max(vdot(ua, ua), 1e-12))
                fa_l = math.sqrt(max(vdot(fa, fa), 1e-12))
                eb = math.degrees(math.acos(max(-1.0, min(1.0, vdot(ua, fa) / (ua_l * fa_l)))))
                # UpperArm internal twist: rest forward (−Z) rotated by UpperArm in chest frame.
                # Positive twists the front of the elbow inward (elbow points outward).
                fwd_ua = qrot(rot[ua_i], (0.0, 0.0, -1.0))
                tw = math.degrees(math.atan2(-sgn * fwd_ua[0], -fwd_ua[2]))
                acc[side]["abd"].append(abd)
                acc[side]["el_sh"].append(el_sh)
                acc[side]["el_torso"].append(el_torso)
                acc[side]["bow"].append(bow)
                acc[side]["tw"].append(tw)
                acc[side]["eb"].append(eb)
        mean = lambda xs: sum(xs) / len(xs)
        row = {"seconds": round(end, 3)}
        for side in ("L", "R"):
            a = acc[side]
            row[side] = {
                "abd_mean": round(mean(a["abd"]), 2),
                "abd_at": round(a["abd"][k_at], 2),
                "el_sh_cm": round(mean(a["el_sh"]), 2),
                "el_torso_cm": round(mean(a["el_torso"]), 2),
                "bow_cm": round(mean(a["bow"]), 2),
                "bow_at_cm": round(a["bow"][k_at], 2),
                "tw_mean": round(mean(a["tw"]), 2),
                "eb_mean": round(mean(a["eb"]), 1),
            }
        out[an.get("name", "?")] = row
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("glb")
    ap.add_argument("--against", help="a second file (after) to print beside the first (before)")
    ap.add_argument("--at", type=float, default=1.0, help="seconds for the @t columns")
    ap.add_argument("--clips", default="", help="comma list of clips to show (default: all)")
    ap.add_argument("--json", help="write the readout(s) here")
    a = ap.parse_args()
    before = readout(a.glb, a.at)
    after = readout(a.against, a.at) if a.against else None
    wanted = [c.strip() for c in a.clips.split(",") if c.strip()] if a.clips else None

    def pick(d):
        return {c: d[c] for c in wanted if c in d} if wanted else d

    b_show = pick(before)
    a_show = pick(after) if after is not None else None
    if a_show is None:
        print(
            f"{'clip':24s} {'s':>5s} | {'L abd':>6s} {'R abd':>6s} | {'L elSh':>6s} {'R elSh':>6s} | "
            f"{'L trs':>6s} {'R trs':>6s} | {'L bow':>6s} {'R bow':>6s} | {'L tw':>6s} {'R tw':>6s} | {'L eb':>4s} {'R eb':>4s}"
        )
        for c, r in b_show.items():
            L, R = r["L"], r["R"]
            print(
                f"{c:24s} {r['seconds']:5.2f} | {L['abd_mean']:+6.1f} {R['abd_mean']:+6.1f} | "
                f"{L['el_sh_cm']:+6.1f} {R['el_sh_cm']:+6.1f} | {L['el_torso_cm']:+6.1f} {R['el_torso_cm']:+6.1f} | "
                f"{L['bow_cm']:+6.1f} {R['bow_cm']:+6.1f} | {L['tw_mean']:+6.1f} {R['tw_mean']:+6.1f} | "
                f"{L['eb_mean']:4.0f} {R['eb_mean']:4.0f}"
            )
    else:
        print(
            f"{'clip':22s} | {'before abd L/R':>14s} {'elSh L/R':>11s} {'bow L/R':>11s} | "
            f"{'after abd L/R':>14s} {'elSh L/R':>11s} {'bow L/R':>11s} | {'dAbd L/R':>11s} {'dBow L/R':>11s}"
        )
        names = list(b_show) + [c for c in a_show if c not in b_show]
        for c in names:
            b, f = b_show.get(c), a_show.get(c)
            fmt = lambda r: (
                f"{r['L']['abd_mean']:+6.1f}/{r['R']['abd_mean']:+6.1f} "
                f"{r['L']['el_sh_cm']:+5.1f}/{r['R']['el_sh_cm']:+5.1f} "
                f"{r['L']['bow_cm']:+5.1f}/{r['R']['bow_cm']:+5.1f}"
                if r
                else f"{'-':>14s} {'-':>11s} {'-':>11s}"
            )
            if b and f:
                da = f"{f['L']['abd_mean'] - b['L']['abd_mean']:+5.1f}/{f['R']['abd_mean'] - b['R']['abd_mean']:+5.1f}"
                db = f"{f['L']['bow_cm'] - b['L']['bow_cm']:+5.1f}/{f['R']['bow_cm'] - b['R']['bow_cm']:+5.1f}"
            else:
                da, db = f"{'-':>11s}", f"{'-':>11s}"
            print(f"{c:22s} | {fmt(b)} | {fmt(f)} | {da} {db}")
    if a.json:
        json.dump({"before": before, "after": after} if after is not None else before, open(a.json, "w"), indent=1)


if __name__ == "__main__":
    main()
