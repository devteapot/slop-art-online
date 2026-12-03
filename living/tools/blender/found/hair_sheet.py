#!/usr/bin/env python3
"""Photograph the foundation's hair in the game and compose its judging sheet.

    hair_sheet.py ASSETS OUT.png --bodies WORK [--commit C]

ASSETS holds `near/MIX.glb` and `far/MIX.glb` with their sidecars (mixes.sh writes them) and lies
below living/game/assets/view; WORK holds the bodies `MIX-body-l2.glb` that mixes.sh leaves, from
which the sheet builds one person in every style. The sheet has, for the five mixes:

- the back and the back three-quarter in the idle clip (the head sheet's play-camera rows show
  the crown from above);
- the clips' extreme frames: the frame of idle, talk, walk and run in which the head lies furthest
  back on the chest (head_pitch.py finds it), from the side with the shoulders and the collar in
  view, and the run's frame with the head furthest forward, from behind;
- the game's character path (the bind pose, where the hair's own lighting and ring are drawn);
- the far level, from behind and in the run;
- one person in each style, and the numbers that keep an elder's hair.

Every tile is level orthographic at one scale per section; OUT.json lists the shots.
"""

import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw, ImageFont

TOOLS = Path(__file__).resolve().parents[2]
ROOT = TOOLS.parents[1]
VIEW = ROOT / "living/game/assets/view"
sys.path[:0] = [str(TOOLS), str(Path(__file__).resolve().parent)]

import head_pitch  # noqa: E402
from head_sheet import sha256  # noqa: E402
from merge_primitives import read_glb  # noqa: E402
import render_lock  # noqa: E402

MIXES = ("base", "woman", "man", "elder", "child")
SIZE, METRES = 1800, 2.15  # the photographs: pixels and metres across
TILE, LABEL, GAP = 320, 26, 8
HEAD_M, WIDE_M = 0.42, 0.74  # a tile's width in the world: the head, or the head with the shoulders
# One person in every style: (label, mix, head.py's arguments).
VARIANTS = (
    ("base · short", "base", ["--hair", "short"]),
    ("base · tail", "base", ["--hair", "tail"]),
    ("base · spiky", "base", ["--hair", "spiky"]),
    ("base · mop", "base", ["--hair", "mop"]),
    ("woman · bob", "woman", ["--hair", "bob"]),
    ("elder · receding (bald=0)", "elder", ["--hair-set", "bald=0"]),
    ("elder · thinning (bald=0.5, recede=0.3)", "elder", ["--hair-set", "bald=0.5,recede=0.3"]),
    ("woman · short", "woman", ["--hair", "short"]),
    ("man · short", "man", ["--hair", "short"]),
    ("child · tail", "child", ["--hair", "tail"]),
)


def render(captures, files, shots, clip="idle"):
    """Level orthographic photographs with plates, one folder per file."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("LIVING_GAME_", "LIVING_VIEW_"))}
    env.update(
        CARGO_BUILD_JOBS="8", CARGO_TARGET_DIR=str(ROOT / ".local/head-sheet-target"),
        LIVING_GAME_SIZE=f"{SIZE}x{SIZE}", LIVING_GAME_HOUR="11", LIVING_GAME_DAY_MINUTES="0",
        LIVING_GAME_VIEW_SHOTS=",".join(shots), LIVING_GAME_VIEW_CLIP=clip, LIVING_GAME_VIEW_PLATE="1",
        LIVING_GAME_VIEW_ORTHO="1", LIVING_GAME_VIEW_ORTHO_M=str(METRES), LIVING_GAME_VIEW_ORTHO_Y="1.02",
    )
    lock = Path.home() / ".local/state/slop-build/gate.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    # One run of the game per call: the render lock is taken for each, so a waiting gate gets in between.
    with render_lock.shared(f"hair_sheet {captures.name}"):
        subprocess.run(
            ["flock", "-s", str(lock), str(TOOLS / "view_assets.sh"), str(captures), ",".join(str(f) for f in files)],
            cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL,
        )
    for f in files:
        report = json.loads((captures / f.stem / "report.json").read_text())
        if report.get("error") or report["triangles"] == 0:
            raise ValueError(f"asset viewer did not load {f}")


def photo(folder, index):
    found = [p for p in folder.glob(f"{index:02d}-*.png") if not p.name.endswith(".plate.png")]
    if len(found) != 1:
        raise ValueError(f"expected exactly one screenshot {index:02d} in {folder}")
    return found[0]


def crop(path, metres):
    """A square of `metres` under the figure's crown, centred on the head."""
    meta = json.loads(path.with_suffix(".ortho.json").read_text())
    scale = meta["px_per_m"]
    shot = np.asarray(Image.open(path).convert("RGB"), dtype=np.int16)
    plate = np.asarray(Image.open(path.with_suffix(".plate.png")).convert("RGB"), dtype=np.int16)
    changed = np.abs(shot - plate).max(2) > 8
    rows = np.flatnonzero(changed.sum(1) >= 5)
    if not rows.size or rows[0] == 0:
        raise ValueError(f"figure absent or clipped at the top of {path}")
    head = changed[rows[0] : rows[0] + round(0.2 * scale)]
    columns = np.flatnonzero(head.sum(0) >= 3)
    side = round(metres * scale)
    left = round((columns[0] + columns[-1]) / 2) - side // 2
    top = int(rows[0]) - round(0.04 * scale)
    left, top = min(max(left, 0), shot.shape[1] - side), min(max(top, 0), shot.shape[0] - side)
    return (left, top, left + side, top + side), scale


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("assets", type=Path, help="directory with near/ and far/ below living/game/assets/view")
    parser.add_argument("output", type=Path)
    parser.add_argument("--bodies", type=Path, required=True, help="mixes.sh's work directory")
    parser.add_argument("--commit", help="generator commit to label (defaults to HEAD)")
    a = parser.parse_args()
    assets = a.assets.resolve()
    if not assets.is_relative_to(VIEW.resolve()):
        parser.error("assets must be below living/game/assets/view")
    commit = subprocess.check_output(["git", "rev-parse", "--verify", f"{a.commit or 'HEAD'}^{{commit}}"], cwd=ROOT, text=True).strip()
    sources = {level: [assets / level / f"{m}.glb" for m in MIXES] for level in ("near", "far")}
    for f in sources["near"] + sources["far"]:
        if not f.is_file() or not f.with_suffix(".face.png").is_file():
            parser.error(f"expected {f} and its .face.png sidecar")

    doc, buf = read_glb(sources["near"][0])
    takes = head_pitch.pitches(doc, buf, 48, extremes=True)
    back = {clip: takes[clip]["back_s"] for clip in ("idle", "talk", "walk", "run")}
    forward = takes["run"]["forward_s"]

    # (section, row label, capture set, shot index, tile's metres)
    near_shots = ["idle@1/180:0", "idle@1/135:0"]
    near_shots += [f"{clip}@{back[clip]}/90:0" for clip in back] + [f"run@{forward}/150:0", f"talk@{back['talk']}/150:0"]
    far_shots = ["idle@1/135:0", f"run@{back['run']}/90:0", f"talk@{back['talk']}/150:0"]
    bind_shots = ["three-quarter", "135:0"]
    variant_shots = ["idle@1/three-quarter", "idle@1/135:0"]
    sections = [
        ("Back and crown · idle clip · near level", [
            ("back", "near", 0, HEAD_M), ("back three-quarter", "near", 1, HEAD_M)]),
        ("The clips' extreme frames · near level · head furthest back on the chest, from the side; then from behind", [
            (f"idle @{back['idle']} s · {takes['idle']['back_deg']}° back", "near", 2, WIDE_M),
            (f"talk @{back['talk']} s · {takes['talk']['back_deg']}° back", "near", 3, WIDE_M),
            (f"walk @{back['walk']} s · {takes['walk']['back_deg']}° back", "near", 4, WIDE_M),
            (f"run @{back['run']} s · {takes['run']['back_deg']}° back", "near", 5, WIDE_M),
            (f"run @{forward} s · furthest forward · behind", "near", 6, WIDE_M),
            (f"talk @{back['talk']} s · furthest back · behind", "near", 7, WIDE_M)]),
        ("The game's character path · bind pose · the hair's own lighting, ring and outline", [
            ("three-quarter", "bind", 0, HEAD_M), ("back three-quarter", "bind", 1, HEAD_M)]),
        ("Far level", [
            ("back three-quarter · idle", "far", 0, HEAD_M), (f"run @{back['run']} s · side", "far", 1, WIDE_M),
            (f"talk @{back['talk']} s · behind", "far", 2, WIDE_M)]),
    ]

    (ROOT / ".local").mkdir(exist_ok=True)
    with tempfile.TemporaryDirectory(prefix="hair-sheet-", dir=VIEW) as staged, \
         tempfile.TemporaryDirectory(prefix="hair-sheet-", dir=ROOT / ".local") as shots:
        staged, captures = Path(staged), Path(shots)
        # The viewer holds the eyes open by rewriting the files it shows: it is given copies.
        near, far = ([], [])
        for level, copies in (("near", near), ("far", far)):
            (staged / level).mkdir()
            for f in sources[level]:
                for part in (f, f.with_suffix(".face.png")):
                    shutil.copyfile(part, staged / level / part.name)
                copies.append(staged / level / f.name)
        render(captures / "near", near, near_shots)
        render(captures / "far", far, far_shots)
        render(captures / "bind", near, bind_shots, clip="bind")
        variants = []
        for i, (label, mix, arguments) in enumerate(VARIANTS):
            out = staged / f"v{i}-{mix}.glb"
            with render_lock.shared(f"hair_sheet head.py {label}"):
                subprocess.run([sys.executable, str(Path(__file__).with_name("head.py")), str(a.bodies / f"{mix}-body-l2.glb"), str(out), *arguments],
                               check=True, stdout=subprocess.DEVNULL)
            variants.append(out)
        render(captures / "variants", variants, variant_shots)

        try:
            font = ImageFont.truetype("DejaVuSans.ttf", 13)
            header = ImageFont.truetype("DejaVuSans-Bold.ttf", 17)
        except OSError:
            font = header = ImageFont.load_default()
        pitch = TILE + GAP
        rows = sum(len(r) for _, r in sections) + 4
        height = GAP + (len(sections) + 1) * 32 + rows * (TILE + LABEL + GAP)
        sheet = Image.new("RGB", (GAP + 5 * pitch, height), (28, 30, 34))
        draw = ImageDraw.Draw(sheet)
        manifest = []

        def place(path, metres, column, y, label, **record):
            box, scale = crop(path, metres)
            with Image.open(path) as shot:
                tile = shot.convert("RGB").crop(box).resize((TILE, TILE), Image.Resampling.LANCZOS)
            x = GAP + column * pitch
            draw.text((x + 3, y + 5), label, font=font, fill="white")
            sheet.paste(tile, (x, y + LABEL))
            manifest.append(record | {"capture_px_per_m": scale, "tile_metres": metres, "crop_px": list(box), "sheet_xy_px": [x, y + LABEL]})

        y = GAP
        shot_names = {"near": near_shots, "far": far_shots, "bind": bind_shots}
        for title, lines in sections:
            draw.text((GAP, y + 5), title, font=header, fill="white")
            y += 32
            for label, group, index, metres in lines:
                for column, mix in enumerate(MIXES):
                    place(photo(captures / group / mix, index), metres, column, y, f"{mix} · {label}",
                          mix=mix, view=label, level="far" if group == "far" else "near", shot=shot_names[group][index],
                          drawn_as="character (bind pose)" if group == "bind" else "clip")
                y += TILE + LABEL + GAP
        draw.text((GAP, y + 5), "One person in each style · three-quarter and back three-quarter · idle clip · near level", font=header, fill="white")
        y += 32
        for first in (0, 5):
            for index, view in enumerate(("three-quarter", "back three-quarter")):
                for column in range(5):
                    label, mix, arguments = VARIANTS[first + column]
                    place(photo(captures / "variants" / variants[first + column].stem, index), HEAD_M, column, y, label,
                          mix=mix, view=view, level="near", shot=variant_shots[index], head_py=arguments, drawn_as="clip")
                y += TILE + LABEL + GAP
        a.output.parent.mkdir(parents=True, exist_ok=True)
        sheet.crop((0, 0, sheet.width, y)).save(a.output)
    record = {
        "commit": commit, "light_hour": 11,
        "inputs_sha256": {f"{f.parent.name}/{f.name}": sha256(f) for f in sources["near"] + sources["far"]},
        "extreme_frames": {clip: {k: takes[clip][k] for k in ("back_s", "back_deg", "forward_s", "forward_deg")} for clip in back},
        "shots": manifest,
    }
    a.output.with_suffix(".json").write_text(json.dumps(record, indent=2) + "\n")
    print(f"Wrote {a.output} and {a.output.with_suffix('.json')}")


if __name__ == "__main__":
    main()
