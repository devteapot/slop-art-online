#!/usr/bin/env python3
"""Photograph the foundation's clothes in the game, in the look-dev light, and compose the clothing
stage's judging sheets.

    cloth_sheet.py ASSETS OUT.png [--body ASSETS] [--commit C] [--captures DIR]

ASSETS holds `near/NAME.glb` and `far/NAME.glb` with their sidecars, below living/game/assets/view,
for the five mixes (mixes.sh) and the base at the two build extremes (builds.sh), dressed. --body
names the same figures undressed (the generator's placeholder singlet and shorts); without it the
dressed figures are their own reference, which is the stage's baseline. Two pages come out, seven
columns each:

- OUT.png, the figures: every figure whole at one scale, front, side and back, shaded and in
  silhouette, the silhouettes with the undressed body's outline drawn over them, so what a garment
  adds shows; the play camera (58 degrees down) at Near and Middle, at the screen's own pixels;
  the far level whole and at Middle.
- OUT-edges.png, the garment's edges and the motion: the neckline, the sleeves and armpits, the
  waist, the lower hem at the thigh and the shoe tops, close up; then the frames where cloth fails
  first: the arm at its highest (sword_overhead, wave), the widest stride of walk and run, the
  ground sit, and the furthest twist of sword_slash; the far level's walk and sit.

The light, the photographs and the tiles are body_sheet.py's: the look-dev scene, level
orthographic, one scale per row; OUT.json lists every tile. Each run of the game takes the render
lock.
"""

import argparse
import json
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile

import numpy as np
from PIL import Image, ImageDraw, ImageFont

sys.path.insert(0, str(Path(__file__).resolve().parent))

from cloth_probe import reach_copy
import render_lock
import body_sheet  # noqa: E402
from body_sheet import ENV, FIGURES, GAP, LABEL, LOOKDEV, ROOT, STRIDE, VIEW, W, WHOLE, Photo, furthest  # noqa: E402
from head_sheet import sha256  # noqa: E402
from merge_primitives import read_glb  # noqa: E402

REACH = (1.24, 2.5)  # a figure with its arms up: the tile in metres
REACH_FRAME = (2.75, 1.30)  # and its photograph: metres high, the middle's height
BODY_LINE = (236, 120, 40)  # the undressed body's outline on a silhouette


def render(captures, files, shots, ortho=True, frame=None):
    """body_sheet.render, on another orthographic frame when a figure reaches out of the usual one."""
    usual = body_sheet.METRES, body_sheet.EYE
    try:
        if frame:
            body_sheet.METRES, body_sheet.EYE = frame
        body_sheet.render(captures, files, shots, ortho)
    finally:
        body_sheet.METRES, body_sheet.EYE = usual


def first_turn(doc, buf, clip, joints):
    """furthest() for the joint among JOINTS that turns furthest in CLIP: (joint, time, degrees)."""
    found = []
    for joint in joints:
        try:
            found.append((furthest(doc, buf, clip, joint)[1], joint, *furthest(doc, buf, clip, joint)))
        except ValueError:
            pass
    if not found:
        raise ValueError(f"{clip} turns none of {joints}")
    _, joint, time, angle = max(found)
    return joint, time, angle


def at_height(photo, share, metres):
    """A square METRES across, centred on the figure at SHARE of its height above the ground."""
    s = photo.scale
    y = photo.ground - share * (photo.ground - photo.top)
    return photo.tile((photo.middle - metres / 2 * s, y - metres / 2 * s, photo.middle + metres / 2 * s, y + metres / 2 * s), (W, W))


def feet(photo, metres=0.5):
    s = photo.scale
    return photo.tile((photo.middle - metres / 2 * s, photo.ground - (metres - 0.04) * s, photo.middle + metres / 2 * s, photo.ground + 0.04 * s), (W, W))


def outlined(photo, body):
    """The figure's silhouette with the undressed body's outline over it, at the body's own place."""
    tile, box = photo.whole(silhouette=True)
    mask = body.mask
    inside = mask.copy()
    inside[1:-1, 1:-1] = mask[1:-1, 1:-1] & mask[:-2, 1:-1] & mask[2:, 1:-1] & mask[1:-1, :-2] & mask[1:-1, 2:]
    edge = mask & ~inside
    for _ in range(2):  # wide enough to survive the tile's reduction
        grown = edge.copy()
        grown[1:] |= edge[:-1]
        grown[:-1] |= edge[1:]
        grown[:, 1:] |= edge[:, :-1]
        grown[:, :-1] |= edge[:, 1:]
        edge = grown
    # Both photographs put the ground at the same row and the figure about its own middle.
    dx, dy = round(photo.middle - body.middle), round(photo.ground - body.ground)
    line = Image.fromarray(edge.astype(np.uint8) * 255).crop((box[0] - dx, box[1] - dy, box[2] - dx, box[3] - dy))
    line = line.resize(tile.size, Image.Resampling.LANCZOS)
    tile.paste(Image.new("RGB", tile.size, BODY_LINE), (0, 0), line)
    return tile, box


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("assets", type=Path, help="directory with near/ and far/ below living/game/assets/view")
    parser.add_argument("output", type=Path)
    parser.add_argument("--body", type=Path, help="the same figures undressed, for the outline on the silhouettes")
    parser.add_argument("--commit", help="generator commit to label (defaults to HEAD)")
    parser.add_argument("--captures", type=Path, help="keep the photographs here; a group already there is not taken again")
    parser.add_argument("--shirt-palette", choices=("woad","moss","madder"), default="woad")
    parser.add_argument("--shirt", type=Path, help="directory with the alternative shirt and trousers at near level")
    parser.add_argument("--long", type=Path, help="base GLB fitted with long hair, in place of its bob for the nape row")
    parser.add_argument("--evidence", type=Path, help="measurement JSON containing printed_rows")
    a = parser.parse_args()
    assets = a.assets.resolve()
    undressed = a.body.resolve() if a.body else assets
    for folder in {assets, undressed}:
        if not folder.is_relative_to(VIEW.resolve()):
            parser.error("assets must be below living/game/assets/view")
    commit = subprocess.check_output(["git", "rev-parse", "--verify", f"{a.commit or 'HEAD'}^{{commit}}"], cwd=ROOT, text=True).strip()
    sources = {level: [assets / level / f"{name}.glb" for name, _ in FIGURES] for level in ("near", "far")}
    sources["body"] = [undressed / "near" / f"{name}.glb" for name, _ in FIGURES]
    sources["raised"] = sources["near"]
    if a.shirt:
        sources["shirt"] = [a.shirt.resolve() / f.name for f in sources["near"]]
    if a.long:
        sources["nape"] = [a.long.resolve(), *sources["near"][1:]]
    for f in sources["near"] + sources["far"] + sources["body"]:
        if not f.is_file() or not f.with_suffix(".face.png").is_file():
            parser.error(f"expected {f} and its .face.png sidecar")

    doc, buf = read_glb(sources["near"][0])
    arms = ["J_Bip_L_UpperArm", "J_Bip_R_UpperArm"]
    over = first_turn(doc, buf, "sword_overhead", arms)
    wave = first_turn(doc, buf, "wave", arms)
    stride = {clip: furthest(doc, buf, clip, "J_Bip_L_UpperLeg") for clip in ("walk", "run", "sit_ground")}
    twist = first_turn(doc, buf, "sword_slash", ["J_Bip_C_UpperChest", "J_Bip_C_Chest", "J_Bip_C_Spine"])

    # One run of the game per group: (level, shots, orthographic, another frame or None)
    groups = {
        "still": ("near", ["idle@1/front", "idle@1/90:0", "idle@1/180:0", "idle@1/135:0"], True, None),
        "motion": ("near", [f"walk@{stride['walk'][0]}/90:0", f"walk@{stride['walk'][0]}/135:0", f"run@{stride['run'][0]}/40:0",
                            f"sit_ground@{stride['sit_ground'][0]}/90:0", f"sit_ground@{stride['sit_ground'][0]}/40:0",
                            f"sword_slash@{twist[1]}/front", f"sword_slash@{twist[1]}/135:0"], True, None),
        "reach": ("near", [f"sword_overhead@{over[1]}/front", f"sword_overhead@{over[1]}/135:0", f"wave@{wave[1]}/front"], True, REACH_FRAME),
        "far": ("far", ["idle@1/front", "idle@1/180:0", f"walk@{stride['walk'][0]}/90:0", f"sit_ground@{stride['sit_ground'][0]}/40:0"], True, None),
        "play": ("near", ["idle@1/near@0", "idle@1/middle@0", f"walk@{stride['walk'][0]}/near@180", f"walk@{stride['walk'][0]}/near@90"], False, None),
        "raised": ("raised", ["two_arm_reach@0.5/front"], True, REACH_FRAME),
        "play-far": ("far", ["idle@1/middle@0", "idle@1/far@0"], False, None),
    }
    if a.shirt:
        groups["shirt"] = ("shirt", ["idle@1/front", "idle@1/90:0", f"run@{stride['run'][0]}/40:0", f"sit_ground@{stride['sit_ground'][0]}/40:0"], True, None)
    if a.long:
        groups["nape"] = ("nape", ["idle@1/150:0"], True, None)
    if undressed != assets:
        groups["body"] = ("body", ["idle@1/front", "idle@1/90:0", "idle@1/180:0"], True, None)
    reference = "body" if undressed != assets else "still"
    whole = lambda p: p.whole()
    moving = lambda p: p.whole(STRIDE)
    reaching = lambda p: p.whole(REACH)
    # page -> sections -> rows of (label, group, shot index, tile maker, metres across the tile or None)
    pages = {
        "": [
            ("Whole figures at one scale · idle clip · near level · level orthographic · the orange line is the undressed body", [
                ("front", "still", 0, whole, WHOLE[0]), ("front · silhouette", "still", 0, "outlined", WHOLE[0]),
                ("side", "still", 1, whole, WHOLE[0]), ("side · silhouette", "still", 1, "outlined", WHOLE[0]),
                ("back", "still", 2, whole, WHOLE[0]), ("back · silhouette", "still", 2, "outlined", WHOLE[0])]),
            ("The play camera, 58° down · the screen's own pixels", [
                ("Near", "play", 0, Photo.play, None), ("Middle", "play", 1, Photo.play, None),
                ("walk · back", "play", 2, Photo.play, None), ("walk · side", "play", 3, Photo.play, None),
                ("Middle · far level", "play-far", 0, Photo.play, None),
                ("Far · far level", "play-far", 1, Photo.play, None)]),
            ("Far level · whole figures", [("front", "far", 0, whole, WHOLE[0]), ("back", "far", 1, whole, WHOLE[0])]),
        ],
        "-edges": [
            ("The garment's edges close up · idle clip · near level", [
                ("neckline · front", "still", 0, lambda p: p.under_crown(0.40, 0.10), 0.40),
                ("neckline · back three-quarter", "still", 3, lambda p: p.under_crown(0.40, 0.10), 0.40),
                ("sleeves and armpits · front", "still", 0, lambda p: p.under_crown(0.74, -0.04), 0.74),
                ("sleeves and armpits · back", "still", 2, lambda p: p.under_crown(0.74, -0.04), 0.74),
                ("waist · front", "still", 0, lambda p: at_height(p, 0.56, 0.56), 0.56),
                ("waist · side", "still", 1, lambda p: at_height(p, 0.56, 0.56), 0.56),
                ("lower hem · front", "still", 0, lambda p: at_height(p, 0.42, 0.56), 0.56),
                ("lower hem · back three-quarter", "still", 3, lambda p: at_height(p, 0.42, 0.56), 0.56),
                ("shoe tops · front", "still", 0, feet, 0.5), ("shoe tops · side", "still", 1, feet, 0.5)]),
            ("Motion · where cloth fails first · near level", [
                ("both arms overhead", "raised", 0, reaching, REACH[0]),
                ("lap · sit", "motion", 4, lambda p: at_height(p, .32, .62), .62),
                ("thigh hem · run", "motion", 2, lambda p: at_height(p, .44, .68), .68),
                (f"sword_overhead @{over[1]} s · arm {over[2]}°", "reach", 0, reaching, REACH[0]),
                ("sword_overhead · same frame · back three-quarter", "reach", 1, reaching, REACH[0]),
                (f"wave @{wave[1]} s · arm {wave[2]}°", "reach", 2, reaching, REACH[0]),
                (f"walk @{stride['walk'][0]} s · thigh {stride['walk'][1]}° · side", "motion", 0, moving, STRIDE[0]),
                ("walk · same frame · back three-quarter", "motion", 1, moving, STRIDE[0]),
                (f"run @{stride['run'][0]} s · thigh {stride['run'][1]}°", "motion", 2, moving, STRIDE[0]),
                (f"sit_ground @{stride['sit_ground'][0]} s · side", "motion", 3, moving, STRIDE[0]),
                ("sit_ground · same frame · three-quarter", "motion", 4, moving, STRIDE[0]),
                (f"sword_slash @{twist[1]} s · twist {twist[2]}°", "motion", 5, moving, STRIDE[0]),
                ("sword_slash · same frame · back three-quarter", "motion", 6, moving, STRIDE[0])]),
            ("Far level · motion", [
                (f"walk @{stride['walk'][0]} s · side", "far", 2, moving, STRIDE[0]),
                (f"sit_ground @{stride['sit_ground'][0]} s · three-quarter", "far", 3, moving, STRIDE[0])]),
        ],
    }

    if a.shirt:
        pages[""].append((f"Shirt and trousers · {a.shirt_palette} palette", [
            ("front", "shirt", 0, whole, WHOLE[0]), ("front silhouette", "shirt", 0, "outlined", WHOLE[0]),
            ("side silhouette", "shirt", 1, "outlined", WHOLE[0]), ("run", "shirt", 2, moving, STRIDE[0]),
            ("ground sit", "shirt", 3, moving, STRIDE[0])]))
    if a.long:
        pages["-edges"][0][1].append(("nape · long hair on base", "nape", 0, lambda p: p.under_crown(.50, .09), .50))
    evidence = json.loads(a.evidence.read_text()) if a.evidence else {}
    (ROOT / ".local").mkdir(exist_ok=True)
    manifest = []
    with tempfile.TemporaryDirectory(prefix="cloth-sheet-", dir=VIEW) as staged, \
         tempfile.TemporaryDirectory(prefix="cloth-sheet-", dir=ROOT / ".local") as shots:
        staged, captures = Path(staged), (a.captures.resolve() if a.captures else Path(shots))
        # The viewer holds the eyes open by rewriting the files it shows: it is given copies.
        copies = {}
        for level in sources:
            (staged / level).mkdir()
            copies[level] = []
            for f in sources[level]:
                for part in (f, f.with_suffix(".face.png")):
                    shutil.copyfile(part, staged / level / part.name)
                copies[level].append(staged / level / f.name)
        with render_lock.shared("clothing sheet two-arm reach copies"):
            for f in copies["raised"]:
                reach_copy(f, f)
        # Identify the files the renderer actually receives. The generator can
        # start another run in the source directory while these copies render.
        staged_hashes = {level: {f.name: sha256(f) for f in files} for level, files in copies.items()}
        sidecars = {level: {f.name: sha256(f.with_suffix(".face.png")) for f in files} for level,files in copies.items()}
        for group, (level, group_shots, ortho, frame) in groups.items():
            stamp = json.dumps({"files":staged_hashes[level], "face":sidecars[level], "shots":group_shots,
                                "ortho":ortho, "frame":frame, "look":LOOKDEV, "env":ENV},sort_keys=True)
            marker = captures / group / "done"
            if not marker.is_file() or marker.read_text() != stamp:
                shutil.rmtree(captures / group, ignore_errors=True)
                render(captures / group, copies[level], group_shots, ortho, frame)
                marker.write_text(stamp)

        try:
            font = ImageFont.truetype("DejaVuSans.ttf", 13)
            header = ImageFont.truetype("DejaVuSans-Bold.ttf", 17)
            table_font = ImageFont.truetype("DejaVuSansMono.ttf", 13)
        except OSError:
            font = header = table_font = ImageFont.load_default()
        pitch = W + GAP
        photos = {}

        def photo(group, name, index):
            key = (group, name, index)
            if key not in photos:
                photos[key] = Photo(captures / group / name, index)
            return photos[key]

        with render_lock.shared("clothing sheet composition"):
            for suffix, sections in pages.items():
                output = a.output.with_name(a.output.stem + suffix + ".png")
                sheet = Image.new("RGB", (GAP + len(FIGURES) * pitch, 16000), (28, 30, 34))
                draw = ImageDraw.Draw(sheet)
                y = GAP
                for line in evidence.get("printed_rows", []):
                    draw.text((GAP, y), line, font=table_font, fill="white")
                    y += 20
                for title, rows in sections:
                    draw.text((GAP, y + 5), title, font=header, fill="white")
                    y += 32
                    for label, group, index, make, metres in rows:
                        level, group_shots, ortho, frame = groups[group]
                        tall = 0
                        for column, (name, shown) in enumerate(FIGURES):
                            taken = photo(group, name, index)
                            if make == "outlined":
                                tile, box = outlined(taken, photo(reference, name, index))
                            else:
                                tile, box = make(taken)
                            x = GAP + column * pitch
                            draw.text((x + 3, y + 5), f"{shown} · {label}"[:38], font=font, fill="white")
                            sheet.paste(tile, (x, y + LABEL))
                            tall = max(tall, tile.height)
                            manifest.append({
                                "page": output.name, "figure": shown, "view": label, "level": level, "shot": group_shots[index],
                                "projection": "level orthographic" if ortho else "play camera", "capture_px_per_m": taken.scale,
                                "tile_metres_across": metres, "crop_px": list(box), "sheet_xy_px": [x, y + LABEL],
                            })
                        y += tall + LABEL + GAP
                output.parent.mkdir(parents=True, exist_ok=True)
                sheet.crop((0, 0, sheet.width, y)).save(output)
                print(f"Wrote {output}")
    record = {
        "commit": commit,
        "light": {"scene": "look-dev (lookdev_shoot.py's characters stage)", "LIVING_GAME_VIEW_ENV": ENV} | LOOKDEV,
        "undressed_reference": "the figures themselves" if undressed == assets else str(undressed.relative_to(VIEW.resolve())),
        "inputs_sha256": {f"{level}/{name}": digest for level in ("near","far") for name,digest in staged_hashes[level].items()},
        "frames": {"sword_overhead arm": over, "wave arm": wave, "sword_slash twist": twist} | {f"{clip} thigh": v for clip, v in stride.items()},
        "tiles": manifest,
        "measurements": evidence,
        "variant_sha256": {group: staged_hashes[group] for group in ("shirt","nape") if group in staged_hashes},
    }
    a.output.with_suffix(".json").write_text(json.dumps(record, indent=2) + "\n")
    print(f"Wrote {a.output.with_suffix('.json')}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"cloth_sheet: {error}")
