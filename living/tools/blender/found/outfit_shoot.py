"""Capture the harbour outfit and controls through the unmodified game viewer.

    python3 outfit_shoot.py ASSETS CAPTURES REACH

ASSETS lives under living/game/assets/view, with none, tunic, shirt, on, off
and long subdirectories as made by outfit_batch.sh. REACH contains the matching
held poses from outfit_reach.py. Use a fresh directory for each run. A completed
capture with the same inputs can be reused after interruption.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess

from body_sheet import EYE, ENV, FIGURES, LOOKDEV, METRES, PLAY, ROOT, VIEW
from cloth_probe import reach_copy
from cloth_sheet import REACH_FRAME
from head_sheet import sha256
from outfit_crowd import crowd
from pack_play import read_glb, write_glb
import render_lock

NAMES = tuple(name for name, _ in FIGURES)
BINARY = ROOT / ".local/head-sheet-target/release/living-game"
SIZE = 1400
STILL = ("idle@1/front", "idle@1/90:0", "idle@1/180:0", "idle@1/135:0", "idle@1/45:0")
# Same key times as the clothing sheet (furthest thigh, upper arm and chest).
MOTION = ("walk@0.4/90:0", "walk@0.4/135:0", "run@0.167/40:0", "run@0.167/115:0",
          "sit_ground@0/90:0", "sit_ground@0/40:0", "sit_ground@0/front",
          "sword_slash@0.5/front", "sword_slash@0.5/135:0")
RAISED = ("sword_overhead@0.867/front", "sword_overhead@0.867/135:0",
          "wave@1.667/front", "two_arm_reach@0.5/front")
MIDDLE = ("idle@1/middle@180", "idle@1/middle@40", "idle@1/middle@135")
GAME = MIDDLE + ("idle@1/near@0", "idle@1/middle@0", "idle@1/near@180", "walk@0.4/near@180", "idle@1/far@0")
CORRECTED = ("corrected@0.5/front", "corrected@0.5/-45:0", "corrected@0.5/45:0",
             "corrected@0.5/90:0", "worst@0.5/front")
CROWD = ("middle@180", "middle@40")
CUTS = ("tunic", "shirt", "on", "off")
MIXED = ("on", "shirt", "off", "tunic", "on")
FINISH = ("idle@1/front", "idle@1/45:0", "idle@1/90:0")
FINISH_SLOTS = {"wax": "Foundation_top_CLOTH", "leather": "Foundation_shoes_CLOTH",
                "brass": "Foundation_band_CLOTH"}
COLLAR = ("idle@1/90:0", "idle@1/135:0", "idle@1/180:0",
          "run@0.167/115:0", "sit_ground@0/135:0")
GROUND = ("sit_ground_down_f@1.933/135:0", "sit_ground_down_f@2.333/135:0", "death@2.733/90:0")


def capture(folder, files, shots, frame=(METRES, EYE), bind=False):
    """Take a fresh lock per camera group. Keep evidence of the render inputs."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("LIVING_GAME_", "LIVING_VIEW_"))}
    settings = LOOKDEV | {
        "LIVING_GAME_VIEW_ENV": ENV, "LIVING_GAME_VIEW_CLIP": "bind" if bind else "idle",
        "LIVING_GAME_SIZE": f"{SIZE}x{SIZE}" if frame else f"{PLAY[0]}x{PLAY[1]}",
        "LIVING_GAME_VIEW_SHOTS": ",".join(shots), "LIVING_GAME_VIEW_PLATE": "1",
        "LIVING_GAME_VIEW_ORTHO": "1" if frame else "0", "LIVING_VIEW_BLINK": "1",
    }
    if frame:
        settings.update(LIVING_GAME_VIEW_ORTHO_M=str(frame[0]), LIVING_GAME_VIEW_ORTHO_Y=str(frame[1]))
    env.update(settings, LIVING_GAME_VIEW_OUT=str(folder),
               LIVING_GAME_VIEW=",".join(str(f.relative_to(ROOT)) for f in files), RUST_LOG="warn")
    if shots in (CORRECTED, RAISED):
        env["LIVING_GAME_VIEW_JOINTS"] = str(folder / "joints.jsonl")
    inputs = {path.name: sha256(path) for f in files for path in
              ([f] if bind else [f, f.with_suffix(".face.png")])}
    stamp = folder / "inputs.json"
    job = {"settings": settings, "sha256": inputs}
    if stamp.exists():
        if json.loads(stamp.read_text()) != job:
            raise ValueError(f"{folder} has different inputs. Use a new capture directory.")
        return
    print(folder, "×", len(files) * len(shots), flush=True)
    with render_lock.shared(f"outfit shoot {folder.relative_to(folder.parents[2])}"):
        folder.mkdir(parents=True, exist_ok=True)
        subprocess.run([BINARY], cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL)
        for f in files:
            report = json.loads((folder / f.stem / "report.json").read_text())
            if report.get("error") or not report["triangles"]:
                raise ValueError(f"asset viewer did not load {f}")
            if len(list((folder / f.stem).glob("*.plate.png"))) != len(shots):
                raise ValueError(f"incomplete photographs for {f}")
        stamp.write_text(json.dumps(job, indent=2) + "\n")


def stage(files, folder, raised):
    """Add the probe's held reach on a copy or stage exact solver results."""
    folder.mkdir(parents=True, exist_ok=True)
    staged = []
    for source in files:
        dest = folder / source.name
        if raised:
            reach_copy(source, dest, reset=True)
        else:
            shutil.copyfile(source, dest)
        shutil.copyfile(source.with_suffix(".face.png"), dest.with_suffix(".face.png"))
        staged.append(dest)
    return staged


def finishes(source, folder):
    """Same model, same colours. Change only the material factors for the controls.

    The isolated draws and the second unmodified pass measure the highlights
    in the viewer. Only the complete model and all-matte control go on the sheet.
    """
    folder.mkdir(parents=True, exist_ok=True)
    files = []
    for mode in ("coat", "matte", *FINISH_SLOTS, "repeat"):
        dest = folder / (mode + ".glb")
        if mode in ("coat", "repeat"):
            shutil.copyfile(source, dest)
        else:
            doc, buf = read_glb(source)
            for m in doc["materials"]:
                if m["name"].endswith("_CLOTH") and m["name"] != FINISH_SLOTS.get(mode):
                    m["pbrMetallicRoughness"].update(roughnessFactor=.91, metallicFactor=0)
            write_glb(dest, doc, buf)
        shutil.copyfile(source.with_suffix(".face.png"), dest.with_suffix(".face.png"))
        files.append(dest)
    return files


def shoot(assets, captures, reach, cuts):
    if not assets.is_relative_to(VIEW.resolve()):
        raise ValueError(f"expected source files under {VIEW}")
    props = assets / "_photos"
    for cut in (name for name in cuts if name in ("none", *CUTS)):
        for lod in ("near", "far"):
            out = captures / cut / lod
            files = [assets / cut / lod / (name + ".glb") for name in NAMES]
            if cut == "none":
                capture(out / "still", files, STILL[:3])
                continue
            if cut in ("tunic", "shirt"):
                if lod == "near":
                    capture(out / "still", files, STILL[:3])
                    capture(out / "play", files, MIDDLE, None)
                    if cut == "tunic":
                        capture(out / "details", files, STILL[3:])
                continue
            capture(out / "still", files, STILL)
            capture(out / "play", files, GAME, None)
            capture(out / "motion", files, MOTION)
            with render_lock.shared(f"outfit reach copy {cut} {lod}"):
                staged = stage(files, props / cut / lod / "stretch", True)
            capture(out / "stretch", staged, RAISED, REACH_FRAME)

    if "ground" in cuts:
        for cut in ("shirt", "on"):
            for lod in ("near", "far"):
                files = [assets / cut / lod / (name + ".glb") for name in NAMES]
                capture(captures / cut / lod / "ground", files, GROUND, (2.65, .66))
    if "finish" in cuts:
        for lod in ("near", "far"):
            group = Path("on") / lod / "finish"
            with render_lock.shared(f"outfit finish controls {lod}"):
                staged = finishes(assets / "on" / lod / "base.glb", props / group)
            capture(captures / group, staged, FINISH)
            files = [assets / "long" / lod / (name + ".glb") for name in ("base", "woman")]
            capture(captures / "long" / lod / "collar", files, COLLAR)

    if "crowd" in cuts:
        with render_lock.shared("outfit stage crowd"):
            folder = props / "crowd"
            folder.mkdir(parents=True, exist_ok=True)
            groups = []
            for name in (*CUTS, "mixed"):
                selected = MIXED if name == "mixed" else [name] * 5
                files = [assets / cut / "near" / (mix + ".glb") for cut, mix in zip(selected, NAMES)]
                groups.append(folder / (name + ".glb"))
                crowd(files, groups[-1])
        capture(captures / "crowd", groups, CROWD, None, bind=True)
    if "solver" in cuts:
        for cut in ("none", *CUTS):
            for lod in (("near", "far") if cut in ("on", "off") else ("near",)):
                cases = {"tunic": ("man",), "shirt": ("woman",)}.get(cut, ("man", "woman"))
                files = [reach / cut / lod / (case + ".glb") for case in cases]
                for f in files:
                    record = json.loads(f.with_suffix(".json").read_text())
                    assert sha256(assets / cut / lod / f.name) == record["source_sha256"]
                    assert sha256(f) == record["held_sha256"]
                with render_lock.shared(f"outfit solver copy {cut} {lod}"):
                    staged = stage(files, props / cut / lod / "solver", False)
                capture(captures / cut / lod / "solver", staged, CORRECTED)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    for field in ("assets", "captures", "reach"):
        parser.add_argument(field, type=Path)
    jobs = ("none", *CUTS, "crowd", "solver", "finish", "ground")
    parser.add_argument("--only", choices=jobs, nargs="+", default=jobs)
    args = parser.parse_args()
    shoot(args.assets.resolve(), args.captures.resolve(), args.reach.resolve(), args.only)
