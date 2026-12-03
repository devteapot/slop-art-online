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


def opening_faces(face, row, tag, seam, mat, anchors):
    """Subdivide the join into its raised edge, underturn and remaining surface."""
    result = []
    name, trim = seam
    upper = {k[2]: k for k in face if k[1] == row + 1}
    lower = {k[2]: k for k in face if k[1] == row}
    rings = [lower]
    for j in (0, 1):
        ring = {q: (name, tag, j, q) for q in lower}
        for q, key in ring.items():
            anchors[key] = lower[q]
        rings.append(ring)
    rings.append(upper)
    for j in range(3):
        quad = [rings[j + (k[1] != row)][k[2]] for k in face]
        strip = trim if j < 2 else mat
        if name == "belt":
            strip = ("shoes", "band", "top")[j]
        result.append((quad, strip))
    return result


def riding_hem(face, anchors):
    result = []
    # Sew the underturn to the next legging ring. The back of the knee
    # can fold into a seat without an independent shell over the thigh.
    side = face[0][0]
    current = face
    for row, material in ((1, "top"), (2, "band"), (3, "band")):
        layer = []
        for key in current:
            if key[0] == side and key[1] == 2:
                seam = ("skirt", side, row, key[2])
                anchors[seam] = (side, 1, key[2])
                layer.append(seam)
            else:
                layer.append(key)
        sector = {k[2] for k in face}
        panel = sector <= {0, 1, 2, 3} or sector <= {5, 6, 7, 8}
        result.append((layer, material if panel else "shorts"))
        current = [("skirt", side, row, key[-1]) if key[0] != side or key[1] == 1 else key for key in current]
    result.append((current, "shorts"))
    return result


def apron_faces(anchors):
    result = []
    # A lined split apron falls from the sash. Closing the thin shell
    # makes its front, hem and vent legible from either side in motion.
    for side in ("L", "RL"):

        def key(row, col, lining):
            return ("apron", side, row, col, lining)

        for row in range(5):
            for col in range(4):
                for lining in (0, 1):
                    anchor = ("T", 2 - row, col) if row < 2 else ("L", 1, col)
                    anchors[key(row, col, lining)] = mkey(anchor) if side == "RL" else anchor
            if row:
                for col in range(3):
                    loop = ((row - 1, col), (row - 1, col + 1), (row, col + 1), (row, col))
                    for lining in (0, 1):
                        face = [key(r, j, lining) for r, j in loop]
                        result.append((face, "band" if row == 4 else "overcloth"))
        border = (
            [(0, i) for i in range(4)]
            + [(r, 3) for r in range(1, 5)]
            + [(4, i) for i in range(2, -1, -1)]
            + [(r, 0) for r in range(3, 0, -1)]
        )
        for (r, i), (s, j) in zip(border, border[1:] + border[:1]):
            result.append(([key(r, i, 0), key(s, j, 0), key(s, j, 1), key(r, i, 1)], "overcloth"))
    return result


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
            result.extend(riding_hem(face, anchors))
        else:
            result.append((face, mat))
    # A small open brass clasp makes the leather sash read at play distance.
    # Four closed bars share the corners, leaving the leather visible through it.
    for corner in range(4):
        next_corner = (corner + 1) % 4
        for rail in range(4):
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
    if outfit == "tunic":
        result.extend(apron_faces(anchors))
    return result, anchors


def garment_weights(key, anchor, point, outfit, original):
    """Skin the floating edges and the trouser rise at their actual attachments."""
    if key[0] == "apron" and key[2] >= 1:
        side = "R" if key[1] == "RL" else "L"
        share = 0.55 if key[2] == 1 else 0.98
        return {f"J_Bip_{side}_UpperLeg": share, "J_Bip_C_Hips": 1 - share}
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
        width = max(abs(v["T", r, 4][0] - center[0]), 0.001)
        waist_intake = -0.20 if r <= 2 else (-0.09 if r < 8 else 0.012)
        for p in ring:
            lateral = abs(p[0] - center[0]) / (width * 0.80)
            if r in (0, 1):
                p[2] += (0.083 if r == 0 else 0.045) * min(1, lateral) ** 2
            p[1] += (p[1] - center[1]) * ease
            p[0] += (p[0] - center[0]) * waist_intake
    if outfit == "tunic":
        for tag in ("L", "RL"):
            for q in range(10):
                # The skirt rises at the outside seam, above the low wrist in
                # an arms-down stride. The front and rear tails retain their fall.
                p = v[tag, 1, q]
                lateral = max(0, math.cos((q - 4) * math.pi / 5))
                p[0] *= 1 - 0.17 * lateral
                p[2] += 0.065 * lateral
                # Raise the outside quarters into the vent. The long centre
                # portion hangs vertically while fingertips clear the sides.
                hip = v["T", 0, (q if tag == "L" else -q) % NT]
                vent = max(0, 1 - abs(q - 4) / 4)
                p += (0.68 * vent) * (hip - p)
                # The outside of the thigh seam lies above the widest arc
                # of the hand. The saddle and its medial volume remain full.
                width = abs(p[0])
                side_fraction = min(1.0, width / max(0.001, abs(v["T", 0, 4][0])))
                p[0] *= 1 - 0.32 * side_fraction
                p[2] = min(p[2] + 0.084 * side_fraction, hip[2] - 0.032)
    if outfit == "shirt":
        for tag in ("L", "RL"):
            for r in range(2, 9):
                ring = [v[tag, r, q] for q in range(10)]
                center = np.mean(ring, axis=0)
                for p in ring:
                    p[:2] += (p - center)[:2] * (0.14 if r in (3, 4, 7, 8) else 0.10)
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
        if name == "apron":
            sign = 1 if side == "L" else -1
            pelvis = v["T", 1, 4][0]
            p = v[anchor].copy()
            if row < 2:
                p[0] = sign * pelvis * (0.014 + 0.53 * i / 3)
                p[1] = v["T", 2 - row, 0][1] * (
                    1.035 + 0.035 * math.sin(math.pi * i / 3) - 0.08 * (i / 3) ** 2
                )
                if row == 0:
                    p[2] += 0.003
            else:
                vent = 0.014 if row == 2 else 0.12
                p[0] = sign * pelvis * (vent + (0.524 - vent) * i / 3)
                thigh_front = min(v[side, r, j][1] for r in (1, 2) for j in (0, 1, 2, 3))
                # The inner vent drops into the valley between the thighs.
                # Only the outer columns need the full front thigh depth.
                inner = v["T", 0, 0][1] * (0.78 if row == 2 else 1.12)
                outer = min(v["T", 0, 0][1], thigh_front) - pelvis * 0.105
                t = (0.0, 0.83, 1.0, 0.98)[i]
                p[1] = inner * (1 - t) + outer * t
                p[2] = v["T", 0, 0][2] - pelvis * ((0.28, 0.85, 0.91)[row - 2] - 0.12 * (i / 3) ** 2)
            # Narrow turned lining, recessed behind the face.
            p[1] += key[4] * pelvis * 0.028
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
                radial[0] *= 0.10
            distances = (0.40, 0.46) if name == "belt" else (0.13, 0.15)
            v[key] = v[anchor] + distances[row] * travel + (offset, turn)[row] * radial
            continue
        p = v[anchor].copy()
        lower = v[side, 2, i]
        center = np.mean([v[side, 1, q] for q in range(10)], axis=0)
        radial = p - center
        slit = abs(math.sin(math.radians((i - 1.5) * 36)))
        fall = (0.30, 0.38, 0.39)[row - 1] * (1 - 0.85 * slit**3)
        p += fall * (lower - p)
        p[1] += radial[1] * ((0.18, 0.19, 0.035)[row - 1] + 0.055 * math.cos(i * math.pi / 2))
        v[key] = p
