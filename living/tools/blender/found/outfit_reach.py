"""Measure the corrected reach with arm_clear.py and stage its exact poses for Bevy.

    python3 render_lock.py -- blender -b -t 3 --python-exit-code 1 \
        -P outfit_reach.py -- man.glb STAGED.glb --case man

Only the staged copy gets two held poses. The file being checked keeps all its
original clips. The fixed frames reproduce the controls in clothing.md.
"""

import argparse
import hashlib
import json
from pathlib import Path
import shutil
import sys

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1] / "characters")]
import arm_clear
from cloth_probe import crossings, marked_faces
from pack_play import append_np_accessor, read_glb, write_glb

CASES = {"man": ("sit_ground", 438), "woman": ("sword_slash", 49)}
FPS = 60


class Figure(arm_clear.Figure):
    """The solver asks for world matrices several times. Save only measured poses."""

    def world(self, chan):
        self.last = chan
        return super().world(chan)


class Record(arm_clear.Crossings):
    def __init__(self, fig):
        super().__init__(fig)
        self.poses = {}
        # arm_clear counts skin. Probe the new cloth below the elbow
        # separately at exactly the same instants, without changing its IK.
        parts = [p for node in fig.nodes if "mesh" in node and "skin" in node
                 for p in fig.doc["meshes"][node["mesh"]]["primitives"] if "JOINTS_0" in p["attributes"]]
        mats = np.concatenate([np.full(fig.doc["accessors"][p["indices"]]["count"] // 3, p["material"])
                               for p in parts])
        assert len(mats) == len(fig.faces)
        self.sleeve = marked_faces(parts, mats, "sleeveTriangles")
        self.sleeve_hits = []

    def count(self, points):
        self.poses[len(self.poses)] = self.fig.last.copy()
        if self.sleeve.any():
            hits = crossings(points, self.fig.faces, self.shell & ~self.sleeve, self.sleeve)
            self.sleeve_hits.append(len(hits))
        return super().count(points)


def hold(doc, buf, label, channels):
    t = append_np_accessor(doc, buf, [0., 1.], "SCALAR", with_minmax=True)
    clip = {"name": label, "samplers": [], "channels": []}
    for (node, path), v in sorted(channels.items()):
        kind = "VEC4" if path == "rotation" else "VEC3"
        values = append_np_accessor(doc, buf, np.array([v, v]), kind)
        clip["channels"].append({"sampler": len(clip["samplers"]), "target": {"node": node, "path": path}})
        clip["samplers"].append({"input": t, "output": values})
    doc["animations"].append(clip)


def measure(source, staged, case):
    clip, fixed = CASES[case]
    fig = Figure(source)
    cross = Record(fig)
    tracks, end = arm_clear.clip_tracks(source, fig)[clip]
    frames = {int(round(t * FPS)) for t in np.linspace(0, end, 13)}
    assert len(frames) == 13 and fixed in frames
    count = int(round(end * FPS)) + 1
    chans = (arm_clear.interp(tracks, min(f / FPS, end)) for f in range(count))
    rows, steps, raw_steps, peak, _ = arm_clear.play(fig, cross, chans, FPS, arm_clear, True, frames)
    assert len(rows) == len(cross.poses) == len(frames)
    if cross.sleeve.any():
        assert len(rows) == len(cross.sleeve_hits)
        for row, count in zip(rows, cross.sleeve_hits):
            row["sleeve_crossings"] = count
    high = max(rows, key=lambda row: row["crossings"])
    match = next(row for row in rows if row["frame"] == fixed)
    doc, buf = read_glb(source)
    for name, row in (("corrected", match), ("worst", high)):
        pose = cross.poses[rows.index(row)]
        hold(doc, buf, name, pose)
    staged.parent.mkdir(parents=True, exist_ok=True)
    write_glb(staged, doc, buf)
    shutil.copyfile(source.with_suffix(".face.png"), staged.with_suffix(".face.png"))
    result = {
        "source_sha256": hashlib.sha256(source.read_bytes()).hexdigest(),
        "held_sha256": hashlib.sha256(staged.read_bytes()).hexdigest(),
        "clip": clip, "fps": FPS, "frames": count, "clearance": True, "smooth": True,
        "fixed_frame": fixed, "fixed_crossings": match["crossings"],
        "sleeve_peak": max(cross.sleeve_hits, default=None),
        "peak_frame": high["frame"], "peak": high["crossings"],
        "inside_peak_all": max(sum(r["inside"].values()) for r in rows),
        "step_max_deg": max(steps.values()), "solved_step_max_deg": max(raw_steps.values()),
        "peak_deg": peak, "samples": rows,
    }
    staged.with_suffix(".json").write_text(json.dumps(result, indent=2) + "\n")
    print(source, "fixed", fixed, match["crossings"], "peak", high["frame"], high["crossings"],
          "inside", result["inside_peak_all"])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("source", type=Path)
    parser.add_argument("staged", type=Path)
    parser.add_argument("--case", required=True, choices=CASES)
    args = parser.parse_args(sys.argv[sys.argv.index("--") + 1:])
    if args.source.resolve() == args.staged.resolve():
        parser.error("use a separate staging directory")
    measure(args.source, args.staged, args.case)
