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
    anchors.update({key: (side, 3, q) for q, key in lip.items()})
    return [
        ([k if k[1] == 3 else lip[k[2]] for k in face], "band"),
        ([lip[k[2]] if k[1] == 3 else k for k in face], "shorts"),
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
        # Each opening carries one bevel between its cloth and trim.
        tag = face[0][0]
        if len(tags) == 1 and len(face) == 4 and all(len(k) == 3 for k in face):
            row = min(k[1] for k in face)
            seam = openings.get((tag.removeprefix("R"), row))
            if seam and {k[1] for k in face} == {row, row + 1}:
                result.extend(opening_faces(face, row, tag, seam, mat, anchors))
                continue
        # The side panels share the upper thigh down to the binding.
        # The four free gores overlap at centre front and centre back.
        if outfit == "tunic" and "L" in tags and "T" in tags:
            thigh = [k for k in face if k[0] in ("L", "RL")]
            if len(thigh) == 2:
                mat = "top"
        if outfit == "tunic" and any(k[0] in ("C", "RC") for k in face):
            mat = "top"
        if outfit == "tunic" and tags == {"L"} and {k[1] for k in face} in ({1, 2}, {2, 3}):
            mat = "top"
        if outfit == "tunic" and tags == {"L"} and {k[1] for k in face} == {3, 4}:
            result.extend(panel_hem(face, anchors))
        else:
            result.append((face, mat))
    # A small open brass clasp makes the leather sash read at play distance.
    # Four quads share corners and leave leather visible through the centre.
    for corner in range(4):
        next_corner = (corner + 1) % 4
        buckle = [("clasp", "T", c, rail) for c, rail in
                  ((corner, 0), (next_corner, 0), (next_corner, 1), (corner, 1))]
        anchors.update({key: ("T", 2, 0) for key in buckle})
        result.append((buckle, "band"))
    if outfit == "tunic":
        for side in ("L", "RL"):
            for face_side, slots in (("front", (0, 1, 2)), ("back", (8, 7, 6))):
                def corner(r, j):
                    return ("gore", side, r, j, face_side)
                for r in range(4):
                    for j,q in enumerate(slots):
                        key = corner(r, j)
                        anchors[key] = (side, (1, 2, 3, 3)[r], q)
                    if r:
                        for j in range(2):
                            face = [corner(r-1,j),corner(r,j),corner(r,j+1),corner(r-1,j+1)]
                            if (face_side == "front") == (side == "L"):
                                face.reverse()
                            result.append((face, "band" if r==3 else "top"))
    return result, anchors


def garment_weights(key, anchor, point, outfit, original):
    """Skin the floating edges and the trouser rise at their actual attachments."""
    if key[0] == "gore":
        joint = "R" if key[1]=="RL" else "L"
        share = (0.38, 0.70, 0.74, 0.74)[key[2]]
        return {f"J_Bip_{joint}_UpperLeg":share,"J_Bip_C_Hips":1-share}
    if key[0] == "cuff" or anchor[0] in ("A","RA") and anchor[1] in (2,3):
        side = "R" if anchor[0] == "RA" else "L"
        return {f"J_Bip_{side}_UpperArm": 1.0}

    # Both sides of the turned shirt hem stay on the waistband as the
    # trouser gusset folds below. This keeps the trim length in the sit.
    if outfit == "shirt" and anchor[0] == "T" and anchor[1] in (0, 1):
        return {"J_Bip_C_Hips": 1.0}
    if outfit == "shirt" and anchor[0] in ("C", "RC"):
        return {"J_Bip_C_Hips": 1.0}
    if outfit == "tunic" and anchor[0] in ("L", "RL") and anchor[1] == 3:
        side = "R" if anchor[0] == "RL" else "L"
        return {f"J_Bip_{side}_UpperLeg": 1.0}
    if anchor[0] in ("L", "RL") and anchor[1] in (1, 2):
        side = "R" if anchor[0] == "RL" else "L"
        if outfit == "shirt":
            # The waistband holds the rise at the pelvis while the thighs
            # fold below it. Keep the medial gusset with that waistband.
            share = np.interp(abs(point[0]), [0.016, 0.055, 0.10], [0.12, 0.76, 0.98])
            if anchor[2] in (0, 1, 2, 3):
                share *= 0.10
            if anchor[1] == 2:
                share = 0.32 + 0.68 * share
            return {f"J_Bip_{side}_UpperLeg": share, "J_Bip_C_Hips": 1 - share}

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
        for q, p in enumerate(ring):
            if r < 3:
                if outfit == "shirt" and r in (0, 1):
                    angle = q * math.tau / NT
                    lateral = math.sin(angle)
                    p[0] += 0.006 * lateral**3
                    if r == 1:
                        # The longer front and back tails turn up at the side
                        # vent. Ease the rolled edge around the polygonal hip.
                        arc = abs(lateral)
                        curvature = v["T", 0, q] + v["T", 2, q] - 2 * p
                        p[:2] += 0.67 * arc**2 * curvature[:2]
                        p[2] += 0.060 * arc**4 - 0.031 * (1 - arc**2)
                        depth = p[1] - center[1]
                        p[1] += 0.006 * depth / max(abs(depth), 0.01) * (1 - arc**2)
                continue
            lateral = abs(math.sin(q * 2 * math.pi / NT))
            side_ease = ease * (1 - lateral**4) if r <= 7 else ease
            if 5 <= r <= 8:
                side_ease -= 0.09 * lateral**4
            p[0] += (p[0] - center[0]) * side_ease
            p[1] += (p[1] - center[1]) * ease

    if outfit == "tunic":
        for tag in ("L", "RL"):
            ring = [v[tag, 3, q] for q in range(10)]
            center = np.mean(ring, axis=0)
            for q, p in enumerate(ring):
                vent = max(0, 1 - abs(q - 4) / 2)
                radial = p - center
                fold = 0.18 + 0.085 * math.cos(q * math.pi)
                p[0] += radial[0] * (fold + 0.32*vent)
                p[1] += radial[1] * (fold if q<=4 else 0.02)
                if q in (0, 8):
                    p[1] += radial[1] * 0.28
                if q == 9:
                    p[0] = math.copysign(max(abs(p[0]), 0.028), center[0])
                p[2] += (0.53 + 0.35 * vent) * (v[tag, 2, q][2] - p[2])
    if outfit == "shirt":
        for tag in ("L", "RL"):
            for r in range(2, 9):
                ring = [v[tag, r, q] for q in range(10)]
                center = np.mean(ring, axis=0)
                for p in ring:
                    p[:2] += (p - center)[:2] * (0.07 if r in (3, 4, 7, 8) else 0.055)
    for key, anchor in anchors.items():
        name, side, row, i = key[:4]
        if name == "gore":
            front = key[4] == "front"
            sign = 1 if side == "L" else -1
            r = (1, 2, 3, 3)[row]
            radius = abs(v["T", 0, 4][0])
            p = v[anchor].copy()
            rail = v[side,r,1 if front else 7]
            # Each free centre edge crosses the bind midline to overlap
            # its partner when both thighs angle apart in a standing pose.
            p[0] = sign*radius*((-0.02,-0.18,-0.26,-0.26)[row],0.14,0.43)[i]
            p[1] = rail[1]*(0.94 if row==0 else (1.055 if i<2 else 1.01))
            p[2] = rail[2] + radius*(0.47 if row==0 else (0.07 if row==2 else 0))
            if row>=2:
                p[2] += radius * (0.28 if i==0 else (0.19 if i==1 else 0.08))
            v[key] = p
            continue
        if name == "clasp":
            belt_height = v["T", 3, 0][2] - v["T", 2, 0][2]
            width = abs(v["T", 2, 4][0])
            p = v["T", 2, 0].copy()
            x, z = ((-1, -1), (1, -1), (1, 1), (-1, 1))[row]
            outer = i == 0
            p[0] += x * width * (0.20 if outer else 0.115)
            p[2] += belt_height * (0.23 + z * (0.21 if outer else 0.105))
            p[1] -= width * 0.116
            v[key] = p
            continue
        if name != "skirt":
            tag, r, q = anchor
            count = NT if tag == "T" else 10
            center = np.mean([v[tag, r, j] for j in range(count)], axis=0)
            radial = v[anchor] - center
            if tag == "T" or tag.endswith("L"):
                radial[2] = 0
            offset = {
                "belt": 0.10,
                "collar": 0.16,
                "boot": 0.18,
                "cuff": 0.145,
                "shirthem": 0.13,
            }[name]
            # Tops run upwards; legs and arms run outwards from the trunk.
            travel = v[tag, r + 1, q] - v[anchor]
            if name == "shirthem":
                radial[0] *= 0.8
                radial[1] *= 1 - math.sin(q * math.tau / NT)**2
            if name in ("belt", "shirthem"):
                side_arc = abs(math.sin(q * 2 * math.pi / NT))
                radial[0] *= 1 - side_arc ** 3
            distance = 0.40 if name == "belt" else 0.13
            v[key] = v[anchor] + distance * travel + offset * radial
            continue
        p = v[anchor].copy()
        lower = v[side, 4, i]
        center = np.mean([v[side, 3, q] for q in range(10)], axis=0)
        radial = p - center
        p += 0.09 * (lower - p)
        p[:2] += radial[:2] * 0.025
        v[key] = p


def fit_shirt_vent(points, js, ws, names, reference, poses):
    """Shape the right hip vent over the body's walking arc with the binding held at the waist."""
    from mathutils.bvhtree import BVHTree

    body, faces, body_js, body_ws = reference
    trunk = np.array([name.endswith(("_UpperLeg", "_Hips", "_Spine", "_Chest")) for name in names])
    faces = faces[trunk[body_js[:, 0]][faces].all(axis=1)]
    surface = BVHTree.FromPolygons(body.tolist(), faces.tolist(), all_triangles=True)

    def smoothstep(x):
        x = np.clip(x, 0, 1)
        return x*x*(3-2*x)

    x, y = points[:, 0], points[:, 1]
    strength = smoothstep((x - 0.07)/0.04) * smoothstep((y - 0.76)/0.065) * smoothstep((1.03 - y)/0.055)
    offsets = np.zeros_like(points)
    for i in np.flatnonzero(strength * trunk[js[:, 0]]):
        near, _, k, distance = surface.find_nearest(points[i], 0.06)
        if near is None:
            continue
        tri = faces[k]
        a, b, c = body[tri]
        u, v = np.linalg.lstsq(np.array([b-a, c-a]).T, np.asarray(near)-a, rcond=None)[0]
        barycentric = np.array([1-u-v, u, v])
        body_matrices = np.einsum("ij,tijkl->tikl", body_ws[tri], poses[:, body_js[tri]])
        body_pose = np.einsum("i,tijk,ik->tj", barycentric, body_matrices,
                              np.column_stack((body[tri], np.ones(3))))
        fabric = np.einsum("j,tjkl->tkl", ws[i], poses[:, js[i]])
        fitted = np.linalg.solve(fabric, body_pose[..., None])[:, :3, 0].mean(axis=0)
        delta = strength[i] * (fitted - points[i])
        offsets[i] = delta * min(1.0, 0.008 / max(np.linalg.norm(delta), 1e-10))
    return offsets
