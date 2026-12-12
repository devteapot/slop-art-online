"""Compose the outfit photographs from outfit_shoot.py. Never rescale play views.

    python3 outfit_sheet.py CAPTURES REACH docs/char-found/climb-2.png

The crop record goes in CAPTURES/manifests for outfit_evidence.py. Only the
grey and orange-outline rows use anything but the game's own colours.
"""

import argparse
from functools import lru_cache
import json
from pathlib import Path

import numpy as np
from PIL import Image, ImageDraw, ImageFont, ImageOps

from body_sheet import FIGURES, GAP, Photo, W
from cloth_sheet import at_height, feet, outlined
from outfit_shoot import CUTS, GROUND
import render_lock

NAMES = [name for name, _ in FIGURES]
LABELS = [shown.capitalize() for _, shown in FIGURES]
CUT = {"tunic": "Madder tunic", "shirt": "Moss shirt", "on": "Oilskin with apron",
       "off": "Oilskin without apron", "none": "Bare", "mixed": "Mixed group"}
LEVEL = {"near": "L2", "far": "L1"}
INK, TEXT, ACCENT, LIGHT = "#152431", "#f7f4e7", "#ffba62", "#bed3db"


def font(size, bold=False):
    weight = "Bold" if bold else "Regular"
    try:
        return ImageFont.truetype(f"/usr/share/fonts/urw-base35/NimbusSans-{weight}.otf", size)
    except OSError:
        return ImageFont.load_default(size=size)


class Page:
    def __init__(self, captures, title, caption, cols=7, width=W):
        self.captures = captures
        self.manifest = []
        self.cols, self.width = cols, width
        self.image = Image.new("RGB", (GAP + (width + GAP) * cols, 11500), INK)
        self.draw = ImageDraw.Draw(self.image)
        self.draw.text((GAP, 16), title, font=font(30, True), fill=TEXT)
        self.draw.text((self.image.width - GAP, 20), "CHAR-FOUND    /    HARBOUR    /    CULLET AT NOON",
                       font=font(15, True), fill=ACCENT, anchor="ra")
        self.draw.text((GAP, 54), caption, font=font(17), fill=LIGHT)
        self.y = 82

    def section(self, text):
        self.draw.line((GAP, self.y, self.image.width - GAP, self.y), fill="#45606a", width=1)
        self.draw.text((GAP, self.y + 13), text, font=font(22, True), fill=ACCENT)
        self.y += 42

    def row(self, title, items, labels=LABELS, grey=False):
        """One label above a row, with the column names repeated for tall sheets."""
        assert self.cols == len(labels) == len(items)
        self.draw.text((GAP, self.y + 3), title, font=font(17, True), fill=TEXT)
        self.y += 25
        record = {"row": title, "tiles": []}
        height = None
        for i, (label, (photo, (tile, box))) in enumerate(zip(labels, items)):
            assert tile.width == self.width and height in (None, tile.height)
            assert 0 <= box[0] < box[2] <= photo.image.width, (photo.path, box)
            assert 0 <= box[1] < box[3] <= photo.image.height, (photo.path, box)
            height = tile.height
            x = GAP + (self.width + GAP) * i
            mono = grey is True or (isinstance(grey, tuple) and i in grey)
            if mono:
                tile = ImageOps.grayscale(tile)
            self.image.paste(tile, (x, self.y))
            self.draw.text((x, self.y + height + 6), label, font=font(14), fill=LIGHT)
            record["tiles"].append({"source": str(photo.path.relative_to(self.captures)),
                                     "crop": box, "frame": [x, self.y, *tile.size], "grey": mono})
        self.manifest.append(record)
        self.y += height + 29

    def figures(self, title, cut, lod, group, index, make, grey=False):
        files = self.captures / cut / lod / group
        items = []
        for name in NAMES:
            p = photograph(files / name, index)
            if make == "outline":
                tile = outlined(p, photograph(self.captures / "none" / lod / "still" / name, index))
            else:
                tile = make(p)
            items.append((p, tile))
        self.row(title, items, grey=grey)
        if make == "outline":
            for tile, name in zip(self.manifest[-1]["tiles"], NAMES):
                body = photograph(self.captures / "none" / lod / "still" / name, index)
                tile["outline"] = str(body.path.relative_to(self.captures))

    def save(self, output):
        assert self.y <= self.image.height, self.y
        output.parent.mkdir(exist_ok=True, parents=True)
        page = self.image.crop((0, 0, self.image.width, self.y))
        page.save(output)
        path = self.captures / "manifests" / output.with_suffix(".json").name
        path.parent.mkdir(exist_ok=True)
        path.write_text(json.dumps(self.manifest, separators=(",", ":")) + "\n")
        print(output, page.size, sum(len(row["tiles"]) for row in self.manifest), "tiles", flush=True)


@lru_cache(maxsize=24)
def photograph(folder, index):
    if not (folder.parent / "inputs.json").exists():
        raise ValueError(f"{folder} has no completed camera group")
    return Photo(folder, index)


def native(photo, width=W, height=W):
    """Keep Middle at the actual pixel scale. A cast shadow can extend below the feet."""
    x = round(photo.middle) - width // 2
    y = min((photo.top + photo.bottom - height) // 2, photo.top - 8)
    assert 0 <= x <= photo.image.width - width and 0 <= y <= photo.image.height - height
    return photo.tile((x, y, x + width, y + height), (width, height))


def level(p, width=1.28, height=2.0, pixels=W):
    """A fixed metric frame per row. Keep the ground and stay inside the plate."""
    w, h = round(width * p.scale), round(height * p.scale)
    x = int(np.clip(round(p.middle - w / 2), 0, p.image.width - w))
    y = min(round(p.ground + .045 * p.scale), p.image.height)
    assert x + w <= p.image.width and h <= y
    return p.tile((x, y - h, x + w, y), (pixels, round(pixels * height / width)))


def stills(captures, lod):
    page = Page(captures, "Harbour oilskin    /    " + LEVEL[lod],
                "Idle at 1 s. The orange line tracks the matching undressed body. "
                "Near and Middle show native pixels from the 1600 × 900 game camera at 58°.")
    for cut in ("on", "off"):
        page.section(CUT[cut])
        for style in ("colour", "outline"):
            for i, angle in enumerate(("Front", "Profile", "Back")):
                make = Photo.whole if style == "colour" else "outline"
                page.figures(f"{angle}   /   {style}", cut, lod, "still", i, make)
        for i, label in ((3, "Near   /   front"), (6, "Near   /   walk at 0.4 s, back"),
                         (0, "Middle   /   back"), (1, "Middle   /   front three-quarter")):
            height = {3: W, 6: 268}.get(i, 184)
            page.figures(label, cut, lod, "play", i, lambda p: native(p, W, height))
    return page


def motion(captures, lod):
    page = Page(captures, "Motion    /    " + LEVEL[lod],
                "Original clips with no clearance correction. The last row uses the same held two-arm reach "
                "as the crossing probe. Each row has a common scale.")
    moving = lambda p: level(p, 1.42, 2.0)
    seated = lambda p: level(p, 1.22, 1.14)
    raised = lambda p: level(p, 1.56, 2.52)
    for cut in ("on", "off"):
        page.section(CUT[cut])
        for i, title, make in (
            (0, "Walk at 0.4 s   /   side", moving), (1, "Walk   /   back three-quarter", moving),
            (2, "Run at 0.167 s   /   front three-quarter", moving), (3, "Run   /   rear at 115°", moving),
            (4, "Ground sit at 0 s   /   side", seated), (5, "Ground sit   /   three-quarter", seated),
            (6, "Ground sit   /   lap", lambda p: level(p, .78, .78)),
            (7, "Slash at 0.5 s   /   front", moving), (8, "Slash   /   back three-quarter", moving),
        ):
            page.figures(title, cut, lod, "motion", i, make)
        for i, title in enumerate(("Overhead at 0.867 s   /   front", "Overhead   /   back three-quarter",
                                   "Wave at 1.667 s", "Two-arm reach")):
            page.figures(title, cut, lod, "stretch", i, raised)
    return page


def grey(captures):
    page = Page(captures, "Silhouettes in grey    /    L2",
                "Matched bodies, hair and idle frame. Grey preserves the value breaks of each costume. "
                "Middle views at 58° retain the game's own pixels.")
    for group, i, title in (("play", 0, "Middle   /   back"), ("play", 2, "Middle   /   rear three-quarter"),
                            ("play", 1, "Middle   /   front three-quarter"), ("still", 0, "Level   /   front"),
                            ("still", 2, "Level   /   back")):
        page.section(title)
        for cut in CUTS:
            make = (lambda p: native(p, W, 184)) if group == "play" else Photo.whole
            page.figures(CUT[cut], cut, "near", group, i, make, grey=True)
    return page


def crowd(captures):
    width = 460
    page = Page(captures, "Harbour crowd    /    58° Middle",
                "Five L2 figures drawn together at idle, 1 s. Native pixels. Front order from left to right "
                "is base, woman, man, elder, child. The back view reverses the order.", 4, width)
    for cut in (*CUTS, "mixed"):
        label = CUT[cut] if cut != "mixed" else "Mixed group   /   oilskin with apron, shirt, oilskin, tunic, oilskin with apron"
        items = []
        for i in (0, 0, 1, 1):
            p = photograph(captures / "crowd" / cut, i)
            assert p.right - p.left < width and p.bottom - p.top < 324
            items.append((p, native(p, width, 324)))
        page.row(label, items, ("Back", "Back in grey", "Front three-quarter", "Front three-quarter in grey"),
                 grey=(1, 3))
    return page


def turns(captures):
    page = Page(captures, "Turn and distance",
                "Two level three-quarter views per export, then the same costumes at play distance. "
                "The 58° views are native crops from Near, Middle and Far.")
    for lod in LEVEL:
        for cut in ("on", "off"):
            page.section(f"{CUT[cut]}    /    {LEVEL[lod]}")
            for i, label in ((4, "Front at 45°"), (3, "Back at 135°")):
                page.figures(label, cut, lod, "still", i, Photo.whole)
            for i, label, h in ((5, "Near   /   back", 268), (2, "Middle   /   rear three-quarter", 166),
                                (4, "Middle   /   front", 136), (7, "Far   /   front", 104)):
                page.figures(label, cut, lod, "play", i, lambda p: native(p, W, h))
    return page


def edges(captures):
    page = Page(captures, "Construction and edges",
                "Level crops across the seven mixes. The last rows are the unchanged madder tunic, "
                "including the back seam and the overlapping gold border.")
    page.section("Storm flap, collar and rolled sleeves    /    L2")
    for i, label, y in ((0, "Neck and offset closure", .754), (1, "Profile and cuff", .625),
                        (2, "Raised collar and nape", .754), (3, "Shoulder return", .754),
                        (4, "Turned cuffs and fly", .625)):
        page.figures(label, "on", "near", "still", i, lambda p: at_height(p, y, .74))
    page.section("Split tails and removable canvas    /    L2")
    for cut in ("on", "off"):
        for i, angle in ((0, "front"), (2, "back"), (3, "rear three-quarter")):
            page.figures(f"{CUT[cut]}   /   {angle}", cut, "near", "still", i, lambda p: at_height(p, .545, .55))
    page.section("Boot line and articulation    /    L2")
    for i, label in ((0, "Boot fronts"), (1, "Boot profiles")):
        page.figures(label, "on", "near", "still", i, lambda p: feet(p, .665))
    page.figures("Run   /   flexed arm and cuff", "on", "near", "motion", 2, lambda p: at_height(p, .715, .77))
    page.figures("Ground sit   /   shin and ankle", "on", "near", "motion", 5, lambda p: feet(p, .77))
    page.section("Bindings and returns    /    L1")
    for i, label, share, wide in ((1, "Cuff", .614, .68), (0, "Apron", .545, .55), (2, "Back ties", .545, .55)):
        page.figures(label, "on", "far", "still", i, lambda p: at_height(p, share, wide))
    page.section("Main control    /    madder tunic, L2")
    page.figures("Back belt", "tunic", "near", "still", 2, lambda p: at_height(p, .56, .48))
    for group, i, title in (("still", 0, "Front"), ("details", 1, "Front three-quarter"),
                            ("details", 0, "Rear three-quarter"), ("still", 2, "Back")):
        page.figures(f"Gold hem   /   {title}", "tunic", "near", group, i, lambda p: at_height(p, .42, .56))
    return page


def ground(captures, reach):
    """Matched key times and a separate whole-take mesh minimum per export."""
    page = Page(captures, "Floor contact    /    shirt and oilskin",
                "Orange ticks mark the sole at rest. Labels give each full clip's lowest sampled mesh height "
                "relative to that floor. The views show fixed times.")
    for lod in LEVEL:
        page.section(f"Seating transition and fall    /    {LEVEL[lod]}")
        for i, shot in enumerate(GROUND):
            clip, time = shot.split("/")[0].split("@")
            width, height = (2.34, 1.10) if clip == "death" else (1.45, 1.20)
            for cut in ("shirt", "on"):
                folder = reach.parent / ("main/shirt" if cut == "shirt" else "on") / "checks"
                items, labels = [], []
                for name, label in zip(NAMES, LABELS):
                    report = json.loads((folder / f"{name}-{lod}-clips.json").read_text())
                    mm = round(1000 * report[clip]["lowest_m"])
                    labels.append(f"{label}   /   {mm:+d} mm")
                    p = photograph(captures / cut / lod / "ground" / name, i)
                    w, h = width * p.scale, height * p.scale
                    x = np.clip(p.middle - w / 2, 0, p.image.width - w)
                    y = p.ground + .14 * p.scale
                    items.append((p, p.tile((x, y - h, x + w, y), (W, round(W * height / width)))))
                page.row(f"{CUT[cut]}    /    {clip} at {time} s", items, labels)
                # Put the reference only in the gutters. Use the actual
                # camera metadata and the rounded crop of each photograph.
                for (p, _), tile in zip(items, page.manifest[-1]["tiles"]):
                    x, y, w, h = tile["frame"]
                    left, top, right, bottom = tile["crop"]
                    floor = y + round(h * (p.ground - top) / (bottom - top))
                    tile["rest_floor_row"] = floor
                    for a in (x - GAP, x + w):
                        page.draw.line((a, floor, a + GAP - 1, floor), fill=ACCENT, width=2)
    return page


def finishes(captures):
    width = 386
    page = Page(captures, "Wax, canvas, leather and brass",
                "Same cut and light in every pair. The control restores roughness 0.91 and zero metal. "
                "The coat keeps the canvas matte.", cols=4, width=width)

    def square(p, share, metres):
        half = p.scale * metres / 2
        x = p.middle
        y = p.ground - share * (p.ground - p.top)
        return p.tile((x - half, y - half, x + half, y + half), (width, width))

    for lod in ("near", "far"):
        page.section(f"Base in the look-dev sun    /    {LEVEL[lod]}")
        directory = captures / "on" / lod / "finish"
        for label, shots, make in (
            ("Full cut", (0, 1), lambda p: level(p, 1.06, 1.96, width)),
            ("Shoulder roll and toggles", (0, 1), lambda p: square(p, .755, .58)),
            ("Sleeve return, buckle and apron", (0, 2), lambda p: square(p, .565, .68)),
            ("Turned boot tops and toes", (0, 2), lambda p: square(p, .158, .66)),
        ):
            items, labels = [], []
            for i in shots:
                for mode in ("matte", "coat"):
                    p = photograph(directory / mode, i)
                    items.append((p, make(p)))
                    labels.append(("Front", "Three-quarter", "Profile")[i] +
                                  ("   /   matte control" if mode == "matte" else "   /   oilskin"))
            page.row(label, items, labels)

    page.section("Long hair over the standing collar    /    full oilskin")
    for i, label in enumerate(("Profile", "Rear three-quarter", "Back", "Run at 0.167 s", "Ground sit at 0 s")):
        items, labels = [], []
        for name in ("base", "woman"):
            for lod in ("near", "far"):
                p = photograph(captures / "long" / lod / "collar" / name, i)
                s = p.scale * .71
                x, y = p.head_middle() - s / 2, p.top - .035 * p.scale
                items.append((p, p.tile((x, y, x + s, y + s), (width, width))))
                labels.append(f"{name.capitalize()}   /   {LEVEL[lod]}")
        page.row(label, items, labels)
    return page


def contact(p, name, size):
    """Project the real viewer's forearm or palm centre into this orthographic shot."""
    records = (p.path.parents[1] / "joints.jsonl").read_text().splitlines()
    match, = [j for j in map(json.loads, records) if j["shot"] in p.path.name and Path(j["file"]).stem == name]
    joints = ("R_LowerArm", "R_Hand") if name == "man" else ("L_Hand", "L_Middle1")
    centre = np.mean([match["joints"]["J_Bip_" + key] for key in joints], axis=0) * [-1, 1, -1]
    yaw = np.deg2rad(p.meta["yaw_deg"])
    dx = (centre - p.meta["frame_middle_m"]) @ [np.cos(yaw), 0, -np.sin(yaw)]
    x = round(p.image.width / 2 + dx * p.scale) - size // 2
    y = round(p.ground - centre[1] * p.scale) - size // 2
    assert 0 <= x <= p.image.width - size and 0 <= y <= p.image.height - size
    return p.tile((x, y, x + size, y + size), (size, size))


def clearance(captures, reach):
    width = 324
    page = Page(captures, "Clothed reach    /    corrected at 60 Hz",
                "arm_clear.py with clearance and smoothing on. Skin counts show the pictured frame and peak over "
                "13 samples. The coat also has a sleeve peak. Close-ups retain native pixels.",
                6, width)
    for name, old, joint in (("man", "tunic", "Right forearm and thigh"),
                             ("woman", "shirt", "Left hand and hip")):
        cases = [("none", "near"), (old, "near"), ("on", "near"), ("off", "near"), ("on", "far"), ("off", "far")]
        results = [json.loads((reach / cut / lod / (name + ".json")).read_text()) for cut, lod in cases]
        clip = results[0]["clip"]
        frame = results[0]["fixed_frame"]
        assert all(r["fixed_frame"] == frame and r["clip"] == clip and r["clearance"] for r in results)
        page.section(f"{name.capitalize()}    /    {joint}    /    {clip}, frame {frame}")
        labels = [f"{CUT[cut]} {LEVEL[lod]}   ·   {r['fixed_crossings']} now, {r['peak']} peak" +
                  (f", {r['sleeve_peak']} sleeve" if r.get("sleeve_peak") is not None else "")
                  for (cut, lod), r in zip(cases, results)]
        for i, label, close in (
            (0, "Front", False), (2, "Three-quarter", False), (0, "Front detail", True),
            (2, "Three-quarter detail", True), ((1 if name == "man" else 3), "Reverse detail" if name == "man" else "Profile detail", True)
        ):
            items = []
            for cut, lod in cases:
                p = photograph(captures / cut / lod / "solver" / name, i)
                tile = contact(p, name, width) if close else level(p, 1.3, 1.16 if name == "man" else 1.87, width)
                items.append((p, tile))
            page.row(label, items, labels)
    return page


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for arg in ("captures", "reach", "output"):
        parser.add_argument(arg, type=Path)
    pages = {"near": lambda c: stills(c, "near"), "far": lambda c: stills(c, "far"),
             "motion": lambda c: motion(c, "near"), "motion-far": lambda c: motion(c, "far"),
             "turns": turns, "grey": grey, "crowd": crowd, "edges": edges,
             "reach": lambda c: clearance(c, args.reach), "ground": lambda c: ground(c, args.reach),
             "finishes": finishes}
    parser.add_argument("--only", choices=pages, nargs="+", default=list(pages))
    args = parser.parse_args()
    for name in args.only:
        output = args.output if name == "near" else args.output.with_stem(f"{args.output.stem}-{name}")
        with render_lock.shared(f"outfit compose {name}"):
            page = pages[name](args.captures)
            page.save(output)
            photograph.cache_clear()


if __name__ == "__main__":
    main()
