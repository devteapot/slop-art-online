#!/usr/bin/env python3
"""Where a baked clip file's heads point: per clip, the head's pitch above level (the cumulative
Hips → Spine → Chest → UpperChest → Neck → Head rotation applied to the rest's forward axis), and
the Neck's and the Head's own local pitch, in degrees (+ is up, chin raised).

    python3 living/tools/characters/gaze_check.py lookdev/anim/own-clips.glb [--json OUT] [--at 1.0]
    python3 living/tools/characters/gaze_check.py BEFORE.glb --against AFTER.glb

The rest pose looks level along the file's forward axis (rest rotations are identity on the
J_Bip bones), so the cumulative pitch is the gaze's elevation relative to the rest, whatever the
body's heading. Columns: the mean over the clip, the value at `--at` seconds (clamped to the
clip), the 10th and 90th percentiles over frames sampled at 30 fps, and the mean local pitch of
`J_Bip_C_Neck` and `J_Bip_C_Head` (a pitch about the bone's own lateral axis, from the swing of
its forward axis). `--against` prints both files side by side with the change in the mean.
`--max-level DEG` exits 1 when a clip named by `--level` (comma list) has a mean head pitch whose
size is over DEG. See docs/CHARACTERS.md, "The head's level".
Plain Python, no dependencies.
"""

import argparse
import json
import math
import os
import sys

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
from merge_primitives import read_accessor, read_glb  # noqa: E402

CHAIN = ["Hips", "Spine", "Chest", "UpperChest", "Neck", "Head"]
FPS = 30


def qmul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return (aw * bx + ax * bw + ay * bz - az * by, aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw, aw * bw - ax * bx - ay * by - az * bz)


def qrot(q, v):
    x, y, z, w = q
    u = (x, y, z)
    c1 = (u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0])
    c2 = (u[1] * c1[2] - u[2] * c1[1], u[2] * c1[0] - u[0] * c1[2], u[0] * c1[1] - u[1] * c1[0])
    return tuple(v[i] + 2 * (w * c1[i] + c2[i]) for i in range(3))


def elevation(v):
    return math.degrees(math.atan2(v[1], math.hypot(v[0], v[2])))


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


def forward_axis(j):
    """The file's forward: VRoid (VRM 0.x) characters face −Z; a node `forward` extra overrides."""
    return (0.0, 0.0, -1.0)


def readout(path, at_s):
    j, binary = read_glb(path)
    names = {i: n.get("name", "") for i, n in enumerate(j["nodes"])}
    fwd = forward_axis(j)
    out = {}
    for an in j.get("animations", []):
        tracks = {}
        end = 0.0
        for ch in an["channels"]:
            if ch["target"]["path"] != "rotation":
                continue
            nm = names.get(ch["target"]["node"], "")
            if not nm.startswith("J_Bip_C_"):
                continue
            s = an["samplers"][ch["sampler"]]
            t, _ = read_accessor(j, binary, s["input"])
            v, _ = read_accessor(j, binary, s["output"])
            tracks[nm[len("J_Bip_C_"):]] = (list(t), list(v))
            end = max(end, t[-1])
        if "Head" not in tracks:
            continue
        n = max(1, int(round(end * FPS)))
        cum, neck, head = [], [], []
        for k in range(n + 1):
            t = min(end, k / FPS)
            q = (0.0, 0.0, 0.0, 1.0)
            local = {}
            for b in CHAIN:
                if b in tracks:
                    local[b] = sample(*tracks[b], t)
                    q = qmul(q, local[b])
            cum.append(elevation(qrot(q, fwd)))
            neck.append(elevation(qrot(local.get("Neck", (0, 0, 0, 1)), fwd)))
            head.append(elevation(qrot(local["Head"], fwd)))
        k_at = min(n, int(round(min(at_s, end) * FPS)))
        srt = sorted(cum)
        pct = lambda p: srt[min(len(srt) - 1, int(p * (len(srt) - 1) + 0.5))]
        out[an.get("name", "?")] = {
            "seconds": round(end, 3),
            "head_mean": round(sum(cum) / len(cum), 2),
            "head_at": round(cum[k_at], 2),
            "head_p10": round(pct(0.1), 2),
            "head_p90": round(pct(0.9), 2),
            "neck_local_mean": round(sum(neck) / len(neck), 2),
            "head_local_mean": round(sum(head) / len(head), 2),
        }
    return out


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("glb")
    ap.add_argument("--against", help="a second file (after) to print beside the first (before)")
    ap.add_argument("--at", type=float, default=1.0, help="seconds for the head_at column")
    ap.add_argument("--json", help="write the readout(s) here")
    ap.add_argument("--level", default="", help="comma list of clips that must look level")
    ap.add_argument("--max-level", type=float, default=None, help="largest |mean head pitch| for --level clips")
    a = ap.parse_args()
    before = readout(a.glb, a.at)
    after = readout(a.against, a.at) if a.against else None
    if after is None:
        print(f"{'clip':24s} {'s':>5s} {'head mean':>9s} {'@' + str(a.at) + 's':>7s} {'p10':>6s} {'p90':>6s} {'Neck':>6s} {'Head':>6s}")
        for c, r in before.items():
            print(f"{c:24s} {r['seconds']:5.2f} {r['head_mean']:+9.1f} {r['head_at']:+7.1f} {r['head_p10']:+6.1f} {r['head_p90']:+6.1f} "
                  f"{r['neck_local_mean']:+6.1f} {r['head_local_mean']:+6.1f}")
    else:
        print(f"{'clip':24s} | {'head mean':>9s} {'@' + str(a.at) + 's':>6s} {'Neck':>6s} {'Head':>6s} | "
              f"{'head mean':>9s} {'@' + str(a.at) + 's':>6s} {'Neck':>6s} {'Head':>6s} | {'change':>6s}")
        for c in list(before) + [c for c in after if c not in before]:
            b, f = before.get(c), after.get(c)
            cell = lambda r: (f"{r['head_mean']:+9.1f} {r['head_at']:+6.1f} {r['neck_local_mean']:+6.1f} {r['head_local_mean']:+6.1f}"
                              if r else f"{'-':>9s} {'-':>6s} {'-':>6s} {'-':>6s}")
            d = f"{f['head_mean'] - b['head_mean']:+6.1f}" if b and f else f"{'-':>6s}"
            print(f"{c:24s} | {cell(b)} | {cell(f)} | {d}")
    if a.json:
        json.dump({"before": before, "after": after} if after else before, open(a.json, "w"), indent=1)
    if a.max_level is not None:
        check = after if after is not None else before
        bad = [c for c in a.level.split(",") if c and c in check and abs(check[c]["head_mean"]) > a.max_level]
        missing = [c for c in a.level.split(",") if c and c not in check]
        for c in bad:
            print(f"gaze_check: {c} mean head pitch {check[c]['head_mean']:+.1f} deg, over {a.max_level}")
        for c in missing:
            print(f"gaze_check: {c} is not in the file")
        if bad or missing:
            sys.exit(1)


if __name__ == "__main__":
    main()
