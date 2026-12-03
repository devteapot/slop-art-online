#!/usr/bin/env python3
"""How far each clip pitches the head: the gaze of J_Bip_C_Head against the horizon.

    python3 living/tools/blender/found/head_pitch.py RIG_OR_CHARACTER.glb [--clips idle,walk] [--json OUT]

Forward kinematics of the file's own takes, with numpy alone. For every take it reports the
head joint's pitch away from its bind orientation, in degrees, positive looking up: the median
over the take, its range, and how much of it the chest, neck and head joints each add. The
foundation head is modelled level in the bind pose, so this is the pitch of the face in play.
`pitches(..., extremes=True)` also gives the times at which the head lies furthest back and
furthest forward on the chest (hair_sheet.py photographs those frames).
"""

import argparse
import json
import sys
from pathlib import Path

import numpy as np

TOOLS = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(TOOLS), str(TOOLS / "board")]
import glb
from merge_primitives import read_glb


def quat_matrix(q):
    x, y, z, w = np.moveaxis(np.asarray(q, float), -1, 0)
    return np.stack([
        np.stack([1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)], -1),
        np.stack([2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)], -1),
        np.stack([2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)], -1),
    ], -2)


def pitches(doc, buf, times=24, extremes=False):
    nodes = doc["nodes"]
    parent = {c: i for i, n in enumerate(nodes) for c in n.get("children", [])}
    name = {n.get("name"): i for i, n in enumerate(nodes)}
    head = name["J_Bip_C_Head"]
    chain = [head]
    while chain[-1] in parent:
        chain.append(parent[chain[-1]])
    chain = chain[::-1]
    rest = {i: np.array(nodes[i].get("rotation", [0, 0, 0, 1.0])) for i in chain}

    def world(rot, upto=None):
        m = np.eye(3)
        for i in chain:
            m = m @ quat_matrix(rot[i])
            if i == upto:
                break
        return m

    bind = {i: world(rest, i) for i in chain}

    def pitch(m, b):
        # the bind's level forward, carried by the joint's turn away from bind
        f = m @ b.T @ np.array([0.0, 0.0, -1.0])  # the rig faces -Z
        return np.degrees(np.arcsin(np.clip(f[1], -1, 1)))

    out = {}
    for anim in doc["animations"]:
        tracks = {}
        t0, t1 = np.inf, -np.inf
        for ch in anim["channels"]:
            if ch["target"]["path"] != "rotation" or ch["target"]["node"] not in rest:
                continue
            s = anim["samplers"][ch["sampler"]]
            t, q = glb.accessor(doc, buf, s["input"]), glb.accessor(doc, buf, s["output"])
            tracks[ch["target"]["node"]] = (np.asarray(t, float), np.asarray(q, float))
            t0, t1 = min(t0, t[0]), max(t1, t[-1])
        rows = []
        stamps = np.linspace(t0, t1, times)
        for t in stamps:
            rot = dict(rest)
            for i, (ts, qs) in tracks.items():
                q = qs[np.abs(ts - t).argmin()]
                rot[i] = q / np.linalg.norm(q)
            marks = [pitch(world(rot, name[j]), bind[name[j]]) for j in ("J_Bip_C_UpperChest", "J_Bip_C_Neck", "J_Bip_C_Head")]
            rows.append(marks)
        rows = np.array(rows)
        med = np.median(rows, 0)
        out[anim.get("name", str(len(out)))] = {
            "head_pitch_deg": round(float(med[2]), 2), "min": round(float(rows[:, 2].min()), 2), "max": round(float(rows[:, 2].max()), 2),
            "chest": round(float(med[0]), 2), "neck_adds": round(float(med[1] - med[0]), 2), "head_adds": round(float(med[2] - med[1]), 2),
        }
        if extremes:
            # where the head is furthest back and furthest forward on the chest: the frames in
            # which hair meets the collar and the back, or hangs clear of the face
            bend = rows[:, 2] - rows[:, 0]
            out[anim.get("name", str(len(out) - 1))] |= {
                "back_s": round(float(np.ravel(stamps[bend.argmax()] - stamps[0])[0]), 3), "back_deg": round(float(bend.max()), 2),
                "forward_s": round(float(np.ravel(stamps[bend.argmin()] - stamps[0])[0]), 3), "forward_deg": round(float(bend.min()), 2),
            }
    return out


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    p.add_argument("glb", type=Path)
    p.add_argument("--clips", help="comma-separated take names; all by default")
    p.add_argument("--json", type=Path)
    a = p.parse_args()
    doc, buf = read_glb(a.glb)
    out = pitches(doc, buf)
    if a.clips:
        out = {k: out[k] for k in a.clips.split(",")}
    for k, v in out.items():
        print(f"{k:26s} head {v['head_pitch_deg']:+6.2f}  ({v['min']:+6.2f} .. {v['max']:+6.2f})   chest {v['chest']:+6.2f}  neck {v['neck_adds']:+.2f}  head {v['head_adds']:+.2f}")
    if a.json:
        a.json.write_text(json.dumps(out, indent=2) + "\n")


if __name__ == "__main__":
    main()
