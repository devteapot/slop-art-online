"""Pattern pieces in rest-cage coordinates. All dimensions follow the morphed rings."""

import math

import numpy as np

from cage import NT

PALETTES = {
    # woven cloth, sash and edging, hose, leather
    "madder": ("#a94e40", "#d9a463", "#433e50", "#58382e"),
    "woad": ("#466c86", "#d9b570", "#424958", "#5a4035"),
    "moss": ("#657653", "#e0ae78", "#453e40", "#553d31"),
    "tide": ("#16415a", "#e99a2e", "#353443", "#593125"),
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
        if outfit == "tunic" and tags == {"L"} and {k[1] for k in face} in ({1, 2}, {2, 3}, {3, 4}):
            mat = "skirt_side"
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
            for face_side, slots in (("front", (0, 0, 1, 2, 3)), ("back", (8, 8, 7, 6, 5))):
                def corner(r, j):
                    return ("gore", side, r, j, face_side)
                for r in range(4):
                    for j, q in enumerate(slots):
                        anchors[corner(r,j)] = (side, (1, 1, 2, 2)[r], q)
                    if r:
                        for j in range(len(slots)-1):
                            face = [corner(r-1,j),corner(r,j),corner(r,j+1),corner(r-1,j+1)]
                            if (face_side == "front") == (side == "L"):
                                face.reverse()
                            result.append((face, "skirt_leaf"))
        # The underfold closes the centre seam between the thigh-borne
        # leaves. Its waist is sewn in and its lower corners float.
        for facing, q in (("front", 1), ("back", 7)):
            for r in range(4):
                for col in range(5):
                    key = ("underfold", "L", r, col, facing)
                    anchors[key] = ("L", 2, q)
                    if r and col:
                        face = [("underfold", "L", a, b, facing) for a, b in
                                ((r-1,col-1),(r,col-1),(r,col),(r-1,col))]
                        if facing == "front":
                            face.reverse()
                        result.append((face, "band" if r == 3 else "skirt_facing"))
    return result, anchors


def garment_weights(key, anchor, point, outfit, original):
    """Skin the floating edges and the trouser rise at their actual attachments."""
    if key[0] == "underfold":
        # The short recessed facing closes the centre between the moving leaves.
        return {"J_Bip_C_Hips": 1.0}
    if key[0] == "gore":
        joint = "R" if key[1]=="RL" else "L"
        share = (0.25, 0.50, 0.89, 0.89)[key[2]]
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


def tailor(v, anchors, outfit, level):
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
    neckline = (0.047, 0.066) if outfit == "tunic" else (0.030, 0.085)
    for r, ease in enumerate((0.02, 0.04, 0.045, 0.025, 0.09, 0.065, 0.050, 0.04, 0.034, 0.032, *neckline)):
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

    if outfit == "shirt":
        for tag in ("L", "RL"):
            for r in range(2, 9):
                ring = [v[tag, r, q] for q in range(10)]
                center = np.mean(ring, axis=0)
                for p in ring:
                    p[:2] += (p - center)[:2] * (0.07 if r in (3, 4, 7, 8) else 0.055)
    for key, anchor in anchors.items():
        name, side, row, i = key[:4]
        if name == "underfold":
            front = key[4] == "front"
            radius = abs(v["T", 0, 4][0])
            rail = v["L", 2, 1 if front else 7]
            top = v["T", 2, 0 if front else 8]
            p = rail.copy()
            p[0] = radius * (-0.3, -0.15, 0, 0.15, 0.3)[i]
            floor = rail[2] + 0.013
            if row == 0:
                p[1], p[2] = top[1] * 0.98, top[2] - 0.006
            else:
                p[1] = rail[1] * (0.8232, 0.84, 0.8652, 0.84, 0.8232)[i]
                p[2] = floor + (0.11, 0.013, 0)[row - 1]
            v[key] = p
            continue
        if name == "gore":
            front = key[4] == "front"
            sign = 1 if side == "L" else -1
            radius = abs(v["T", 0, 4][0])
            p = v[anchor].copy()
            rail = v[side, 2, 1 if front else 7]
            x = (-0.1, 0.07, 0.22, 0.38, 0.4)[i]
            p[0] = sign * radius * x
            if row == 0:
                top = v["T",2,0 if front else 8]
                p[1] = top[1] * (1.0, 1.01, 1.00, 0.97, 0.91)[i]
                p[2] = top[2] - 0.02 * radius
            else:
                p[1] = rail[1] * ((1.10, 1.17, 1.10, 1.05, 0.87) if front else
                                  (1.02, 1.13, 1.04, 0.91, 0.74))[i]
                hem = v[side,2,4][2] - 0.028
                p[2] = hem + ((0.12, 0.072, 0.063) if level > 1 else (0.12, 0.065, 0.05))[row - 1]
                if level > 1 and row >= 2 and front:
                    p[1] *= 0.97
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


def bind_skirt(height, base, normals, joints, weights, targets, triangles, materials, level, standing):
    """Cut the skirt on the limit surface so its side keeps the fitted thigh silhouette."""
    top, hose, band = (list(materials).index(name) for name in ("top", "shorts", "band"))
    side_material = len(materials)
    leaf, facing = side_material + 1, side_material + 2
    facing_ids = np.unique([f for f, m in triangles if m == facing])
    vertices = list(base)
    # On a near mesh the facing follows the front and back of the thigh.
    # At far resolution the same vent occupies less than one cage segment.
    lift = 0.0
    if level > 1:
        side = np.clip((np.abs(normals[:, 0]) - 0.28) / 0.40, 0, 1)
        lift = 0.025 * (1 - side**2 * (3 - 2*side))
        # The back branches turn away from the hanging fingers.
        free = np.clip((0.105 - np.abs(base[:, 0])) / 0.036, 0, 1)
        rear = np.clip((base[:, 2] + 0.025) / 0.045, 0, 1)
        lift *= 1 - rear**2 * (3 - 2*rear) * (1 - free**2 * (3 - 2*free))
    distance = list(base[:, 1] - height - lift)
    parents = []
    cuts = {}
    seams = set()
    result = []

    def intersection(a, b):
        if abs(distance[a]) < 1e-8:
            return a
        if abs(distance[b]) < 1e-8:
            return b
        key = (min(a, b), max(a, b))
        if key not in cuts:
            t = -distance[a] / (distance[b] - distance[a])
            cuts[key] = len(vertices)
            vertices.append(vertices[a] + t * (vertices[b] - vertices[a]))
            distance.append(0.0)
            parents.append((a, b, t))
        return cuts[key]

    for face, material in triangles:
        if material != side_material:
            result.append((face, top if material in (leaf, facing) else material))
            continue
        face = list(face)
        upper, lower = [], []
        for a, b in zip(face, face[1:] + face[:1]):
            ay, by = distance[a], distance[b]
            if ay >= 0:
                upper.append(a)
            if ay <= 0:
                lower.append(a)
            if min(ay, by) < 0 < max(ay, by):
                cut = intersection(a, b)
                upper.append(cut)
                lower.append(cut)
        for polygon, fabric in ((upper, top), (lower, hose)):
            for i in range(1, len(polygon) - 1):
                result.append(([polygon[0], polygon[i], polygon[i + 1]], fabric))
        for a, b in zip(upper, upper[1:] + upper[:1]):
            if a != b and max(abs(distance[i]) for i in (a, b)) < 1e-8:
                seams.add((a, b))

    def interpolate(array):
        out = list(array)
        out.extend(array[a] + t * (array[b] - array[a]) for a, b, t in parents)
        return np.asarray(out)

    # Joint slots can have different meanings at the two ends of a mesh edge.
    js, ws = list(joints), list(weights)
    for a, b, t in parents:
        influence = {}
        for source, factor in ((a, 1 - t), (b, t)):
            for joint, weight in zip(joints[source], weights[source]):
                influence[joint] = influence.get(joint, 0) + weight * factor
        ranked = sorted(influence, key=influence.get, reverse=True)[:4]
        padding = [0] * (4 - len(ranked))
        values = np.array([influence[joint] for joint in ranked] + padding)
        js.append(ranked + padding)
        ws.append(values / values.sum())

    base = np.asarray(vertices)
    normals = interpolate(normals)
    normals /= np.maximum(np.linalg.norm(normals, axis=1, keepdims=True), 1e-12)
    shapes = [(interpolate(delta), interpolate(dn)) for delta, dn in targets]
    # The turned edge shares the same skin weights across its width. The
    # centre pieces carry their own binding where they overlap this seam.
    minimum_x = 0.050 if level > 1 else 0.080
    outer = [(a, b) for a, b in sorted(seams)
             if abs((base[a, 0] + base[b, 0]) / 2) > minimum_x
             and abs((normals[a, 0] + normals[b, 0]) / 2) < 0.89]
    edge = np.array(sorted({i for pair in outer for i in pair}))
    new = {i: len(base) + k for k, i in enumerate(edge)}
    # Turn at right angles to the cut even as it curves round a vent.
    if level == 1:
        tangent = np.array([0., 1., 0.]) - normals[edge] * normals[edge, 1, None]
    else:
        along = np.zeros_like(base)
        for a, b in sorted(seams):
            direction = base[b] - base[a]
            direction /= max(np.linalg.norm(direction), 1e-10)
            along[a] += direction
            along[b] += direction
        tangent = np.cross(along[edge], normals[edge])
        tangent *= np.where(tangent[:, 1:2] < 0, -1., 1.)
    tangent /= np.maximum(np.linalg.norm(tangent, axis=1, keepdims=True), 1e-12)
    rim = base[edge] + 0.012 * tangent + 0.0007 * normals[edge]
    for a, b in outer:
        result.extend((([a, b, new[b]], band), ([a, new[b], new[a]], band)))

    def extend(array):
        array = np.asarray(array)
        return np.vstack((array, array[edge]))

    # Fit the woven border to the dressed standing silhouette. Its UVs follow
    # the existing skinned surface without an additional strip of triangles.
    posed = interpolate(standing)
    ceiling = standing[facing_ids, 1].min() + 0.12 * np.ptp(standing[:, 1])
    lower = np.asarray([f for f, m in result if m in (top, band) and
                        max(f) < len(base) and posed[f, 1].max() < ceiling])
    xgrid = np.linspace(posed[lower, 0].min(), posed[lower, 0].max(), 181)
    width = np.ptp(standing[:, 1]) * 0.011
    distance = np.empty(len(posed))
    for sign in (-1, 1):
        half = lower[base[lower, 2].mean(axis=1) * sign >= 0]
        xy = posed[half][:, :, :2]
        start = xy.reshape(-1, 2)
        end = np.roll(xy, -1, axis=1).reshape(-1, 2)
        delta = end - start
        outline = np.full(len(xgrid), np.nan)
        for k, x in enumerate(xgrid):
            hit = ((start[:, 0] - x) * (end[:, 0] - x) <= 0) & (abs(delta[:, 0]) > 1e-8)
            if hit.any():
                fraction = (x - start[hit, 0]) / delta[hit, 0]
                outline[k] = (start[hit, 1] + fraction * delta[hit, 1]).min()
        valid = np.isfinite(outline)
        outline = np.interp(xgrid, xgrid[valid], outline[valid])
        outline = np.convolve(np.pad(outline, 2, mode="edge"), [.1, .2, .4, .2, .1], mode="valid")
        # The facing sits behind the leaves. Carry the gold over their tips
        # across the lower contour behind the overlap.
        middle = np.interp(0, xgrid, outline)
        span = np.ptp(xgrid)
        weight = np.clip((0.33 - abs(xgrid) / span) / 0.20, 0, 1)
        weight = weight**2 * (3 - 2*weight)
        outline += np.maximum(middle + 0.002 - outline, 0) * weight
        mask = (base[:, 2] > 0) if sign > 0 else (base[:, 2] <= 0)
        distance[mask] = np.interp(posed[mask, 0], xgrid, outline) + width - posed[mask, 1]

    # Roll the rear shading toward the facing without changing cut positions.
    rear = np.unique([f for f, m in result if m in (top, band) and
                      max(f) < len(base) and base[f, 1].min() < height + .27 and
                      base[f, 1].max() > height - .04 and base[f, 2].max() > 0])
    blend = (np.clip((.145 - abs(base[rear, 0])) / .070, 0, 1) *
             np.clip(base[rear, 2] / .035, 0, 1))[:, None]
    direction = np.column_stack((base[rear, 0] * 2.5, np.full(len(rear), .15), np.ones(len(rear))))
    direction /= np.linalg.norm(direction, axis=1, keepdims=True)
    normals[rear] = normals[rear] * (1 - blend) + direction * blend
    normals[rear] /= np.maximum(np.linalg.norm(normals[rear], axis=1, keepdims=True), 1e-10)
    for _, dn in shapes:
        dn[rear] *= 1 - blend
    return (np.vstack((base, rim)), extend(normals), extend(js), extend(ws),
            [(extend(delta), extend(dn)) for delta, dn in shapes], result,
            np.concatenate((distance, distance[edge])))
