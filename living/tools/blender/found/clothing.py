"""Pattern pieces in rest-cage coordinates. All dimensions follow the morphed rings."""

import math

import numpy as np

from cage import NT, mkey

PALETTES = {
    # woven cloth, sash and edging, hose, leather
    "madder": ("#a94e40", "#d9a463", "#433e50", "#58382e"),
    "woad": ("#466c86", "#d9b570", "#424958", "#5a4035"),
    "moss": ("#657653", "#e0ae78", "#453e40", "#553d31"),
}


def pattern(faces, outfit):
    result = []
    anchors = {}
    for face, mat in faces:
        tags = {k[0].removeprefix("R") for k in face}
        if tags == {"T"}:
            row = min(k[1] for k in face)
            if row <= 11:
                mat = "top" if row not in (2, 11) else "band"
        if tags == {"A"}:
            row = min(k[1] for k in face)
            if row in (1, 2):
                mat = "top" if row == 1 else "band"
        if "L" in tags and mat == "skin":
            mat = "shorts"
        result.append((face, mat))

    if outfit == "tunic":
        # Separate left and right skirts have a vent over each medial thigh.
        # The edge turns under along a final close row weighted to the same thigh.
        for side in ("L", "R"):
            for row in range(5):
                for i in range(9):
                    key = ("skirt", side, row, i)
                    anchor = ("T", 2 if row == 0 else 0, i) if row < 2 else ("L", 1, i)
                    anchors[key] = mkey(anchor) if side == "R" else anchor
                if row:
                    for i in range(8):
                        quad = [("skirt", side, r, q) for r, q in
                                ((row-1, i), (row-1, i+1), (row, i+1), (row, i))]
                        result.append((quad if side == "L" else quad[::-1], "band" if row >= 3 else "top"))
    return result, anchors


def tailor(v, anchors):
    for tag in ("A", "RA"):
        for r, ease in ((1, .14), (2, .30), (3, .32)):
            ring = [v[tag, r, i] for i in range(10)]
            center = np.mean(ring, axis=0)
            for p in ring:
                p[:] += (p - center) * ease
    for r, ease in enumerate((.05, .08, .04, .055, .16, .12, .09, .07, .05, .04, .035, .12)):
        ring = [v["T", r, i] for i in range(NT)]
        center = np.mean(ring, axis=0)
        for p in ring:
            p[:2] += (p - center)[:2] * ease
    for key, anchor in anchors.items():
        _, side, row, i = key
        p = v[anchor].copy()
        if row >= 2:
            leg = "L" if side == "L" else "RL"
            center = np.mean([v[leg, 1, q] for q in range(10)], axis=0)
            radial = p - center
            ease = (.35, .37, .25)[row-2] + .065 * math.cos(i * math.pi / 2)
            p[:2] += radial[:2] * ease
            p[2] += abs(radial[1]) * .075 + (.012, -.001, .002)[row-2]
        else:
            p[:2] *= 1.015 if row == 0 else 1.12
        v[key] = p
