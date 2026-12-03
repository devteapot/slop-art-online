"""Pattern pieces in rest-cage coordinates. All dimensions follow the morphed rings."""

import math

import numpy as np

from cage import NT

PALETTES = {
    # woven cloth, sash and edging, hose, leather
    "madder": ("#a94e40", "#d9a463", "#433e50", "#58382e"),
    "woad": ("#466c86", "#d9b570", "#424958", "#5a4035"),
    "moss": ("#657653", "#e0ae78", "#453e40", "#553d31"),
}


def opening_faces(face, row, tag, seam, mat, anchors):
    """Subdivide the join into its raised edge, underturn and remaining surface."""
    result = []
    name, trim = seam
    upper = {k[2]: k for k in face if k[1] == row + 1}
    lower = {k[2]: k for k in face if k[1] == row}
    bevel = {q: (name, tag, 0, q) for q in lower}
    anchors.update({key: lower[q] for q, key in bevel.items()})
    for start, end, material in ((lower, bevel, "shoes" if name == "belt" else trim),
                                 (bevel, upper, mat)):
        result.append(([(start if k[1] == row else end)[k[2]] for k in face], material))
    return result


def panel_hem(face, anchors):
    side = face[0][0]
    lip = {k[2]: ("skirt", side, 0, k[2]) for k in face}
    anchors.update({key: (side, 1, q) for q, key in lip.items()})
    return [
        ([k if k[1] == 1 else lip[k[2]] for k in face], "band"),
        ([lip[k[2]] if k[1] == 1 else k for k in face], "shorts"),
    ]


def pattern(faces, outfit):
    openings = {
        ("T", 2): ("belt", "band"),
        ("T", 11): ("collar", "band"),
        ("A", 3): ("cuff", "band"),
        ("L", 9): ("boot", "shoes"),
    }
    if outfit == "shirt":
        openings["T", 1] = ("shirthem", "band")
    result = []
    anchors = {}
    for face, mat in faces:
        tags = {k[0].removeprefix("R") for k in face}
        if tags == {"T"}:
            row = min(k[1] for k in face)
            if row <= 11:
                mat = "top" if row not in (2, 11) else "band"
                if outfit == "shirt" and row == 0:
                    mat = "shorts"
        if tags == {"A"}:
            row = min(k[1] for k in face)
            if row in (1, 2):
                mat = "top"
        if "L" in tags and mat == "skin":
            mat = "shorts"
        # Sew two close support rings around each opening. Both follow the
        # opening's joint and return under the outer edge before meeting skin.
        tag = face[0][0]
        if len(tags) == 1 and len(face) == 4 and all(len(k) == 3 for k in face):
            row = min(k[1] for k in face)
            seam = openings.get((tag.removeprefix("R"), row))
            if seam and {k[1] for k in face} == {row, row + 1}:
                result.extend(opening_faces(face, row, tag, seam, mat, anchors))
                continue
        # A riding tunic opens high over each outside hip. Front and back
        # panels share the thigh surface above their hem, with no second
        # layer underneath that can shear through in a deep seated fold.
        if outfit == "tunic" and "L" in tags and "T" in tags:
            thigh = [k for k in face if k[0] in ("L", "RL")]
            if len(thigh) == 2:
                mat = "top"
        if outfit == "tunic" and any(k[0] in ("C", "RC") for k in face):
            mat = "top"
        if outfit == "tunic" and tags == {"L"} and {k[1] for k in face} == {1, 2}:
            result.extend(panel_hem(face, anchors))
        else:
            result.append((face, mat))
    # A small open brass clasp makes the leather sash read at play distance.
    # Four closed bars share the corners, leaving the leather visible through it.
    for corner in range(4):
        next_corner = (corner + 1) % 4
        for rail in (0,):
            next_rail = (rail + 1) % 4
            buckle = [
                ("clasp", "T", c, r)
                for c, r in (
                    (corner, rail),
                    (next_corner, rail),
                    (next_corner, next_rail),
                    (corner, next_rail),
                )
            ]
            for key in buckle:
                anchors[key] = ("T", 2, 0)
            result.append((buckle, "band"))
    return result, anchors


def garment_weights(key, anchor, point, outfit, original):
    """Skin the floating edges and the trouser rise at their actual attachments."""
    if key[0] == "cuff" or anchor[0] in ("A","RA") and anchor[1] in (2,3):
        side = "R" if anchor[0] == "RA" else "L"
        return {f"J_Bip_{side}_UpperArm": 1.0}

    if outfit == "shirt" and anchor[0] in ("C", "RC"):
        return {"J_Bip_C_Hips": 1.0}
    if anchor[0] == "T" and anchor[1] in (0, 1):
        if outfit == "shirt":
            return {"J_Bip_C_Hips": 1.0}
        lateral = abs(np.sin(anchor[2] * 2 * np.pi / NT))
        share = (0.54 + 0.44 * lateral) if anchor[1] == 0 else (0.14 + 0.24 * lateral)
        side_mix = np.clip(0.5 + point[0] / 0.13, 0, 1)
        return {
            "J_Bip_C_Hips": 1 - share,
            "J_Bip_L_UpperLeg": share * side_mix,
            "J_Bip_R_UpperLeg": share * (1 - side_mix),
        }
    if anchor[0] in ("L", "RL") and anchor[1] in (1, 2):
        side = "R" if anchor[0] == "RL" else "L"
        if outfit == "shirt":
            # The waistband holds the rise at the pelvis while the thighs
            # fold below it. Keep the medial gusset with that waistband.
            share = np.interp(abs(point[0]), [0.016, 0.055, 0.10], [0.12, 0.76, 0.98])
            if anchor[1] == 2:
                share = 0.42 + 0.58 * share
            return {f"J_Bip_{side}_UpperLeg": share, "J_Bip_C_Hips": 1 - share}
        if anchor[1] == 1:
            return {f"J_Bip_{side}_UpperLeg": 0.98, "J_Bip_C_Hips": 0.02}
    return original


def tailor(v, anchors, outfit):
    for tag in ("A", "RA"):
        for q in range(10):
            # Leave flexion room behind the elbow. Both sides of the short
            # cuff follow the upper arm, proximal to the forearm fold.
            v[tag, 3, q] = 0.88 * v[tag, 2, q] + 0.12 * v[tag, 3, q]
        for r, ease in ((1, 0.06), (2, 0.10), (3, 0.12)):
            ring = [v[tag, r, i] for i in range(10)]
            center = np.mean(ring, axis=0)
            for p in ring:
                p[:] += (p - center) * ease
    for r, ease in enumerate(
        (0.02, 0.04, 0.045, 0.025, 0.09, 0.065, 0.050, 0.04, 0.034, 0.032, 0.030, 0.085)
    ):
        ring = [v["T", r, i] for i in range(NT)]
        center = np.mean(ring, axis=0)
        for p in ring:
            p[:2] += (p - center)[:2] * ease
            if outfit == "shirt" and r == 1:
                p[2] -= 0.016
    if outfit == "tunic":
        for tag in ("L", "RL"):
            ring = [v[tag, 1, q] for q in range(10)]
            center = np.mean(ring, axis=0)
            for q, p in enumerate(ring):
                # The outer side vent rises between the front and back pleats.
                vent = max(0, 1 - abs(q - 4) / 2)
                radial = p - center
                fold = 0.12 + 0.085 * math.cos(q * math.pi)
                p[:2] += radial[:2] * fold
                p[2] += (0.32 - 0.65 * vent) * (v[tag, 2, q][2] - p[2])
    if outfit == "shirt":
        for tag in ("L", "RL"):
            for r in range(2, 9):
                ring = [v[tag, r, q] for q in range(10)]
                center = np.mean(ring, axis=0)
                for p in ring:
                    p[:2] += (p - center)[:2] * (0.07 if r in (3, 4, 7, 8) else 0.055)
    for key, anchor in anchors.items():
        name, side, row, i = key[:4]
        if name == "clasp":
            belt_height = v["T", 3, 0][2] - v["T", 2, 0][2]
            width = abs(v["T", 2, 4][0])
            p = v["T", 2, 0].copy()
            x, z = ((-1, -1), (1, -1), (1, 1), (-1, 1))[row]
            outer = i in (0, 3)
            top = i in (0, 1)
            p[0] += x * width * (0.20 if outer else 0.115)
            p[2] += belt_height * (0.23 + z * (0.21 if outer else 0.105))
            p[1] -= width * (0.116 if top else 0.086)
            v[key] = p
            continue
        if name != "skirt":
            tag, r, q = anchor
            count = NT if tag == "T" else 10
            center = np.mean([v[tag, r, j] for j in range(count)], axis=0)
            radial = v[anchor] - center
            if tag == "T" or tag.endswith("L"):
                radial[2] = 0
            offset, turn = {
                "belt": (0.10, 0.015),
                "collar": (0.16, 0.02),
                "boot": (0.18, 0.01),
                "cuff": (0.145, 0.005),
                "shirthem": (0.13, 0.01),
            }[name]
            # Tops run upwards; legs and arms run outwards from the trunk.
            travel = v[tag, r + 1, q] - v[anchor]
            if name == "shirthem":
                radial[0] *= 0.8
            distances = (0.40, 0.46) if name == "belt" else (0.13, 0.15)
            v[key] = v[anchor] + distances[row] * travel + (offset, turn)[row] * radial
            continue
        p = v[anchor].copy()
        lower = v[side, 2, i]
        center = np.mean([v[side, 1, q] for q in range(10)], axis=0)
        radial = p - center
        p += 0.09 * (lower - p)
        p[:2] += radial[:2] * 0.025
        v[key] = p
