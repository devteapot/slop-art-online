#!/usr/bin/env python3
"""Photograph the foundation's bodies in the game, in the look-dev light, and compose the body
stage's judging sheets.

    body_sheet.py ASSETS OUT.png [--commit C]

ASSETS holds `near/NAME.glb` and `far/NAME.glb` with their sidecars, below living/game/assets/view,
for the five mixes (mixes.sh) and the base at the two build extremes, `heavy` and `slim`
(builds.sh). Two pages come out, seven columns each:

- OUT.png, the figures: every body whole at one scale, front, side and back, shaded and in
  silhouette; the play camera (58 degrees down) at Near and Middle, at the screen's own pixels;
  the far level whole and at Middle.
- OUT-joins.png, the joins and the motion: the neck from three sides, the shoulders, a wrist and
  hand, the hips and knees; then the frames of idle, walk, run and the ground sit in which a joint
  is furthest from its rest (the upper arm, the thigh, the knee), near level, and the walk's far.

The light is the look-dev scene's (living/tools/lookdev_shoot.py): Cullet's atmosphere at noon,
clear weather, the clock stopped, the look-dev look. Whole and close tiles are level orthographic,
one scale per row; OUT.json lists every tile. Each run of the game takes the render lock.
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
sys.path[:0] = [str(TOOLS), str(TOOLS / "board"), str(Path(__file__).resolve().parent)]

import glb  # noqa: E402
from head_sheet import sha256  # noqa: E402
from merge_primitives import read_glb  # noqa: E402
import render_lock  # noqa: E402

FIGURES = (("base", "base"), ("woman", "woman"), ("man", "man"), ("elder", "elder"), ("child", "child"),
           ("heavy", "base · heavy"), ("slim", "base · slim"))
SIZE, METRES, EYE = 1800, 2.15, 1.02  # an orthographic photograph: pixels, metres high, the middle's height
PLAY = (1600, 900)
ENV = "cullet"
LOOKDEV = {
    "LIVING_GAME_VIEW_ATMO": "1", "LIVING_GAME_HOUR": "12", "LIVING_GAME_DAY_MINUTES": "0",
    "LIVING_GAME_WEATHER": "clear", "LIVING_GAME_LOOK": "lookdev",
}
W, GAP, LABEL = 236, 8, 26  # a tile's width, the gutter, a label's height
WHOLE = (1.0, 2.0)  # a whole figure's tile in metres
STRIDE = (1.24, 2.0)  # a moving figure's
PAPER, INK = (230, 231, 229), (33, 45, 53)


def render(captures, files, shots, ortho=True):
    """One run of the game: every file at every shot, with plates, one folder per file."""
    env = {k: v for k, v in os.environ.items() if not k.startswith(("LIVING_GAME_", "LIVING_VIEW_"))}
    env.update(LOOKDEV)
    env.update(
        CARGO_BUILD_JOBS="8", CARGO_TARGET_DIR=str(ROOT / ".local/head-sheet-target"),
        LIVING_GAME_SIZE=f"{SIZE}x{SIZE}" if ortho else f"{PLAY[0]}x{PLAY[1]}",
        LIVING_GAME_VIEW_SHOTS=",".join(shots), LIVING_GAME_VIEW_CLIP="idle", LIVING_GAME_VIEW_PLATE="1",
        LIVING_GAME_VIEW_ORTHO="1" if ortho else "0", LIVING_GAME_VIEW_ORTHO_M=str(METRES), LIVING_GAME_VIEW_ORTHO_Y=str(EYE),
    )
    lock = Path.home() / ".local/state/slop-build/gate.lock"
    lock.parent.mkdir(parents=True, exist_ok=True)
    # The render lock is taken for each run, so a waiting gate gets in between.
    with render_lock.shared(f"body_sheet {captures.name}"):
        subprocess.run(
            ["flock", "-s", str(lock), str(TOOLS / "view_assets.sh"), str(captures), ",".join(str(f) for f in files), ENV],
            cwd=ROOT, env=env, check=True, stdout=subprocess.DEVNULL,
        )
    for f in files:
        report = json.loads((captures / f.stem / "report.json").read_text())
        if report.get("error") or report["triangles"] == 0:
            raise ValueError(f"asset viewer did not load {f}")


def furthest(doc, buf, clip, joint):
    """The time in a clip at which a joint is turned furthest from its rest, and by how much."""
    node = next(i for i, n in enumerate(doc["nodes"]) if n.get("name") == joint)
    rest = np.array(doc["nodes"][node].get("rotation", [0, 0, 0, 1.0]))
    take = next(a for a in doc["animations"] if a["name"] == clip)
    for channel in take["channels"]:
        if channel["target"].get("node") == node and channel["target"]["path"] == "rotation":
            sampler = take["samplers"][channel["sampler"]]
            times = glb.accessor(doc, buf, sampler["input"]).ravel()
            turns = glb.accessor(doc, buf, sampler["output"]).reshape(-1, 4).astype(float)
            if len(turns) == 3 * len(times):  # cubic splines carry tangents
                turns = turns[1::3]
            angle = 2 * np.degrees(np.arccos(np.clip(np.abs(turns @ rest), 0, 1)))
            k = int(angle.argmax())
            return round(float(times[k]), 3), round(float(angle[k]), 1)
    raise ValueError(f"{clip} does not turn {joint}")


class Photo:
    """One photograph, its plate and where the figure is in it."""

    def __init__(self, folder, index):
        found = [p for p in folder.glob(f"{index:02d}-*.png") if not p.name.endswith(".plate.png")]
        if len(found) != 1:
            raise ValueError(f"expected exactly one screenshot {index:02d} in {folder}")
        self.path = found[0]
        self.image = Image.open(self.path).convert("RGB")
        plate = Image.open(self.path.with_suffix(".plate.png")).convert("RGB")
        self.mask = np.abs(np.asarray(self.image, np.int16) - np.asarray(plate, np.int16)).max(2) > 8
        rows = np.flatnonzero(self.mask.sum(1) >= 5)
        columns = np.flatnonzero(self.mask.sum(0) >= 5)
        if not rows.size or not columns.size:
            raise ValueError(f"no figure in {self.path}")
        self.top, self.bottom, self.left, self.right = int(rows[0]), int(rows[-1]), int(columns[0]), int(columns[-1])
        meta = self.path.with_suffix(".ortho.json")
        self.meta = json.loads(meta.read_text()) if meta.is_file() else None
        self.scale = self.meta["px_per_m"] if self.meta else None
        self.ground = self.meta["ground_row_px"] if self.meta else None

    @property
    def middle(self):
        return (self.left + self.right) / 2

    def head_middle(self):
        head = self.mask[self.top : self.top + round(0.2 * self.scale)]
        columns = np.flatnonzero(head.sum(0) >= 3)
        return (columns[0] + columns[-1]) / 2

    def tile(self, box, size, silhouette=False):
        box = tuple(round(v) for v in box)
        source = Image.fromarray(np.where(self.mask[..., None], INK, PAPER).astype(np.uint8)) if silhouette else self.image
        return source.crop(box).resize(size, Image.Resampling.LANCZOS), box

    def whole(self, metres=WHOLE, silhouette=False):
        s, (wide, high) = self.scale, metres
        box = (self.middle - wide / 2 * s, self.ground - (high - 0.04) * s, self.middle + wide / 2 * s, self.ground + 0.04 * s)
        return self.tile(box, (W, round(W * high / wide)), silhouette)

    def under_crown(self, metres, down):
        """A square starting `down` metres under the crown, centred on the head."""
        s = self.scale
        left, top = self.head_middle() - metres / 2 * s, self.top + down * s
        return self.tile((left, top, left + metres * s, top + metres * s), (W, W))

    def hand(self, metres=0.36):
        """A square on the hand at the picture's left. Down the figure's left edge the arm hangs clear
        of the body, so the edge steps in to the thigh under the fingertips."""
        s = self.scale
        solid = self.mask[:, :-3] & self.mask[:, 1:-2] & self.mask[:, 2:-1] & self.mask[:, 3:]
        edge = np.where(solid.any(1), solid.argmax(1), solid.shape[1])
        high = self.ground - self.top
        tip = next((r for r in range(round(self.top + 0.3 * high), round(self.ground - 0.2 * high))
                    if edge[r + 3] - edge[r] > 0.025 * s), None)
        if tip is None:  # a hand that rests on the thigh: the fingertips of a figure standing idle
            tip = round(self.ground - 0.4 * high)
        x = np.median(edge[tip - round(0.15 * s) : tip + 1]) + 0.05 * s
        y = tip - 0.12 * s
        return self.tile((x - metres / 2 * s, y - metres / 2 * s, x + metres / 2 * s, y + metres / 2 * s), (W, W))

    def legs(self, metres=1.0):
        s = self.scale
        return self.tile((self.middle - metres / 2 * s, self.ground - (metres - 0.02) * s, self.middle + metres / 2 * s, self.ground + 0.02 * s), (W, W))

    def play(self):
        """The figure at the screen's own pixels."""
        w, h = self.image.size
        x = min(max((self.left + self.right) // 2 - W // 2, 0), w - W)
        y = min(max((self.top + self.bottom) // 2 - W // 2, 0), h - W)
        return self.tile((x, y, x + W, y + W), (W, W))


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("assets", type=Path, help="directory with near/ and far/ below living/game/assets/view")
    parser.add_argument("output", type=Path)
    parser.add_argument("--commit", help="generator commit to label (defaults to HEAD)")
    parser.add_argument("--captures", type=Path, help="keep the photographs here; a group already there is not taken again")
    a = parser.parse_args()
    assets = a.assets.resolve()
    if not assets.is_relative_to(VIEW.resolve()):
        parser.error("assets must be below living/game/assets/view")
    commit = subprocess.check_output(["git", "rev-parse", "--verify", f"{a.commit or 'HEAD'}^{{commit}}"], cwd=ROOT, text=True).strip()
    sources = {level: [assets / level / f"{name}.glb" for name, _ in FIGURES] for level in ("near", "far")}
    for f in sources["near"] + sources["far"]:
        if not f.is_file() or not f.with_suffix(".face.png").is_file():
            parser.error(f"expected {f} and its .face.png sidecar")

    doc, buf = read_glb(sources["near"][0])
    arm = furthest(doc, buf, "idle", "J_Bip_L_UpperArm")
    stride = {clip: furthest(doc, buf, clip, "J_Bip_L_UpperLeg") for clip in ("walk", "run", "sit_ground")}
    knee = furthest(doc, buf, "run", "J_Bip_L_LowerLeg")

    # One run of the game per group: (level, shots, orthographic)
    groups = {
        "still": ("near", ["idle@1/front", "idle@1/90:0", "idle@1/180:0", "idle@1/135:0"], True),
        "motion": ("near", [f"idle@{arm[0]}/40:0", f"walk@{stride['walk'][0]}/90:0", f"walk@{stride['walk'][0]}/135:0",
                            f"run@{knee[0]}/90:0", f"run@{stride['run'][0]}/40:0",
                            f"sit_ground@{stride['sit_ground'][0]}/90:0", f"sit_ground@{stride['sit_ground'][0]}/40:0"], True),
        "far": ("far", ["idle@1/front", "idle@1/180:0", f"walk@{stride['walk'][0]}/90:0"], True),
        "play": ("near", ["idle@1/near@0", "idle@1/middle@0"], False),
        "play-far": ("far", ["idle@1/middle@0"], False),
    }
    whole = lambda p: p.whole()
    outline = lambda p: p.whole(silhouette=True)
    moving = lambda p: p.whole(STRIDE)
    # page -> sections -> rows of (label, group, shot index, tile maker, metres across the tile or None)
    pages = {
        "": [
            ("Whole figures at one scale · idle clip · near level · level orthographic", [
                ("front", "still", 0, whole, WHOLE[0]), ("front · silhouette", "still", 0, outline, WHOLE[0]),
                ("side", "still", 1, whole, WHOLE[0]), ("side · silhouette", "still", 1, outline, WHOLE[0]),
                ("back", "still", 2, whole, WHOLE[0])]),
            ("The play camera, 58° down · the screen's own pixels", [
                ("Near", "play", 0, Photo.play, None), ("Middle", "play", 1, Photo.play, None),
                ("Middle · far level", "play-far", 0, Photo.play, None)]),
            ("Far level · whole figures", [("front", "far", 0, whole, WHOLE[0]), ("back", "far", 1, whole, WHOLE[0])]),
        ],
        "-joins": [
            ("Joins close up · idle clip · near level", [
                ("neck · front", "still", 0, lambda p: p.under_crown(0.40, 0.10), 0.40),
                ("neck · side", "still", 1, lambda p: p.under_crown(0.40, 0.10), 0.40),
                ("neck · back three-quarter", "still", 3, lambda p: p.under_crown(0.40, 0.10), 0.40),
                ("shoulders · front", "still", 0, lambda p: p.under_crown(0.74, -0.04), 0.74),
                ("shoulders · back", "still", 2, lambda p: p.under_crown(0.74, -0.04), 0.74),
                ("wrist and hand · front", "still", 0, Photo.hand, 0.36),
                ("hips and knees · front", "still", 0, Photo.legs, 1.0),
                ("hips and knees · side", "still", 1, Photo.legs, 1.0)]),
            ("Motion · the frame in which a joint is furthest from its rest · near level", [
                (f"idle @{arm[0]} s · upper arm {arm[1]}°", "motion", 0, moving, STRIDE[0]),
                (f"walk @{stride['walk'][0]} s · thigh {stride['walk'][1]}° · side", "motion", 1, moving, STRIDE[0]),
                ("walk · same frame · back three-quarter", "motion", 2, moving, STRIDE[0]),
                (f"run @{knee[0]} s · knee {knee[1]}° · side", "motion", 3, moving, STRIDE[0]),
                (f"run @{stride['run'][0]} s · thigh {stride['run'][1]}°", "motion", 4, moving, STRIDE[0]),
                (f"sit_ground @{stride['sit_ground'][0]} s · side", "motion", 5, moving, STRIDE[0]),
                ("sit_ground · same frame · three-quarter", "motion", 6, moving, STRIDE[0])]),
            ("Far level · motion", [(f"walk @{stride['walk'][0]} s · side", "far", 2, moving, STRIDE[0])]),
        ],
    }

    (ROOT / ".local").mkdir(exist_ok=True)
    manifest = []
    with tempfile.TemporaryDirectory(prefix="body-sheet-", dir=VIEW) as staged, \
         tempfile.TemporaryDirectory(prefix="body-sheet-", dir=ROOT / ".local") as shots:
        staged, captures = Path(staged), (a.captures.resolve() if a.captures else Path(shots))
        # The viewer holds the eyes open by rewriting the files it shows: it is given copies.
        copies = {}
        for level in ("near", "far"):
            (staged / level).mkdir()
            copies[level] = []
            for f in sources[level]:
                for part in (f, f.with_suffix(".face.png")):
                    shutil.copyfile(part, staged / level / part.name)
                copies[level].append(staged / level / f.name)
        for group, (level, group_shots, ortho) in groups.items():
            if not (captures / group / "done").is_file():
                shutil.rmtree(captures / group, ignore_errors=True)
                render(captures / group, copies[level], group_shots, ortho)
                (captures / group / "done").write_text(",".join(group_shots) + "\n")

        try:
            font = ImageFont.truetype("DejaVuSans.ttf", 13)
            header = ImageFont.truetype("DejaVuSans-Bold.ttf", 17)
        except OSError:
            font = header = ImageFont.load_default()
        pitch = W + GAP
        photos = {}
        for suffix, sections in pages.items():
            output = a.output.with_name(a.output.stem + suffix + ".png")
            sheet = Image.new("RGB", (GAP + len(FIGURES) * pitch, 16000), (28, 30, 34))
            draw = ImageDraw.Draw(sheet)
            y = GAP
            for title, rows in sections:
                draw.text((GAP, y + 5), title, font=header, fill="white")
                y += 32
                for label, group, index, make, metres in rows:
                    level, group_shots, ortho = groups[group]
                    tall = 0
                    for column, (name, shown) in enumerate(FIGURES):
                        key = (group, name, index)
                        if key not in photos:
                            photos[key] = Photo(captures / group / name, index)
                        photo = photos[key]
                        tile, box = make(photo)
                        x = GAP + column * pitch
                        draw.text((x + 3, y + 5), f"{shown} · {label}"[:38], font=font, fill="white")
                        sheet.paste(tile, (x, y + LABEL))
                        tall = max(tall, tile.height)
                        manifest.append({
                            "page": output.name, "figure": shown, "view": label, "level": level, "shot": group_shots[index],
                            "projection": "level orthographic" if ortho else "play camera", "capture_px_per_m": photo.scale,
                            "tile_metres_across": metres, "crop_px": list(box), "sheet_xy_px": [x, y + LABEL],
                        })
                    y += tall + LABEL + GAP
            output.parent.mkdir(parents=True, exist_ok=True)
            sheet.crop((0, 0, sheet.width, y)).save(output)
            print(f"Wrote {output}")
    record = {
        "commit": commit,
        "light": {"scene": "look-dev (lookdev_shoot.py's characters stage)", "LIVING_GAME_VIEW_ENV": ENV} | LOOKDEV,
        "inputs_sha256": {f"{f.parent.name}/{f.name}": sha256(f) for f in sources["near"] + sources["far"]},
        "frames": {"idle upper arm": arm, "run knee": knee} | {f"{clip} thigh": v for clip, v in stride.items()},
        "tiles": manifest,
    }
    a.output.with_suffix(".json").write_text(json.dumps(record, indent=2) + "\n")
    print(f"Wrote {a.output.with_suffix('.json')}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"body_sheet: {error}")
