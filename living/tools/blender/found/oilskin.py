"""Short working oilskin. The vented shirt supplies the underlayer and its walking fit.

Coverage is specified on the cage. A covered piece replaces the shirt surface
between its two seams. At a free edge we fold back to the exposed shirt. The
fastenings and detachable canvas are fitted on the subdivided, mixed surface.
"""

import math

import numpy as np

from cage import ARMALPHA, LEGPHI, NT, lerp, srgb
from clothing import tailor

# Cutting names are useful through subdivision. Collapse them back onto the
# original four garment draws at export, splitting only the colours at a seam.
# A colour name selects one of the four dyes. Hex swatches are undyed goods.
PIECES = {
    "skirt": ("top", "#20516b"),
    "skirt_edge": ("top", "#c37534"),
    "storm": ("top", "band"),
    "edge": ("top", "#a14c21"),
    "lining": ("top", "#152637"),
    "canvas": ("top", "#ded3af"),
    "cord": ("top", "#a03e2d"),
    "welt": ("top", "#0c2434"),
    "brass": ("top", "#ffc465"),
    "turn_edge": ("top", "#374962"),
    "turn": ("band", "#c2d7d4"),
    "collar_edge": ("band", "band"),
    "sash": ("band", "#862d24"),
    "shirt_edge": ("band", "#272631"),
    "shirt": ("top", "#433e50"),
    "boot_turn": ("shoes", "#975538"),
    "boot_welt": ("shoes", "#321f22"),
    "strap": ("shoes", "#b57342"),
}


def cut(shirt, anchors):
    """Cover selected shirt quads, inserting the same cross-section on both sides."""
    result = []
    for face, material in shirt:
        row = None
        tags = {k[0].removeprefix("R") for k in face}
        if "clasp" in tags:
            continue  # the offset fastenings are fitted after subdivision
        if tags == {"T", "A"}:
            material = "storm"
        if len(tags) == 1 and len(face) == 4 and len(face[0]) == 3:
            tag = face[0][0]
            row = min(k[1] for k in face)
            if (tag == "T" and 7 <= row <= 10) or (tags == {"A"} and row == 1):
                material = "storm"
            if tags == {"L"} and row in (7, 8):
                material = "shoes"
        if "belt" in tags and material == "band":
            material = "sash"
        if "shirthem" in tags and material == "band":
            material = "shirt_edge"
        if "boot" in tags:
            # The strap spans the ankle. Reuse the two rings either side of
            # the shirt's narrow piping rather than subdividing the piping.
            if not any(k[0] in ("L", "RL") and k[1] == 9 for k in face):
                continue
            face = [(k[1], 10, k[-1]) if k[0] == "boot" else k for k in face]
            material = "strap"

        # (lower, upper) maps to successive pieces and the attachment of each
        # inserted ring. The order follows the original face, also on the right.
        recipe = None
        if tags == {"T"} and row == 6:
            recipe = ("T", 6, 7, ("top", "edge"), ("rain",))
        elif tags == {"T", "collar"} and ("T", 11) in [k[:2] for k in face]:
            recipe = ("T", 11, "collar", ("top", "collar_edge", "lining"), ("stand", "fold"))
        elif tags == {"T", "collar"}:
            material = "lining"
        elif tags == {"T", "shirthem"} and material == "top":
            recipe = ("T", "shirthem", 2, ("shirt", "lining", "skirt", "top"), ("vent", "tail", "flare"))
        elif tags == {"A"} and row == 2:
            recipe = (tag, 2, 3, ("edge", "lining", "top"), ("drip", "under"))
        elif "cuff" in tags and material == "band":
            tag = next(k[0] for k in face if k[0] in ("A", "RA"))
            recipe = (tag, 3, "cuff", ("lining", "turn", "turn_edge"), ("roll", "return"))
        elif tags == {"L"} and row == 7:
            recipe = (tag, 7, 8, ("boot_welt", "boot_turn", "boot_welt", "shoes"),
                      ("lip", "flap", "welt"))
        if recipe is None:
            result.append((face, material))
            continue
        tag, lo, hi, cloth, inserts = recipe

        def row_key(r, q):
            return (tag, r, q) if isinstance(r, int) else (r, tag, 0, q)

        for q in sorted({k[-1] for k in face}):
            for name in inserts:
                anchor = hi if name == "rain" else lo
                if name in ("stand", "fold"):
                    anchor = 12
                anchors[row_key(name, q)] = (tag, anchor if isinstance(anchor, int) else 1, q)
        rows = [lo, *inserts, hi]
        for a, b, piece in zip(rows, rows[1:], cloth):
            result.append(([row_key(a if k == row_key(lo, k[-1]) else b, k[-1]) for k in face], piece))
    return result


def fit(v, shirt_anchors, level):
    arms = {(side, r): np.array([v[side, r, q] for q in range(10)])
            for side in ("A", "RA") for r in range(1, 5)}
    tailor(v, shirt_anchors, "shirt", level)
    for q in range(NT):
        angle = math.tau * q / NT
        lateral, front = math.sin(angle), math.cos(angle)
        outward = np.array([lateral, -front, 0.])
        # A long V across the shoulder blades. Carry the slope into the ribs
        # so the fold is made of broad planes even on the coarser lattice.
        fall = (.087 * max(0, 1 - abs(8 - q) / 3) if front < 0
                else .034 * max(0, 1 - min(q, NT - q) / 3))
        for r, amount in ((5, .28), (6, .76), (7, 1), (8, .36)):
            v["T", r, q][2] -= fall * amount
        for r, extra in ((4, .007), (5, .010), (6, .009), (7, .023), (8, .020), (9, .017), (10, .016)):
            v["T", r, q] += extra * outward * abs(front)
        v["T", 10, q][2] += .017 * lateral**2
        v["rain", "T", 0, q] = v["T", 7, q] - .014 * outward * abs(front) - [0, 0, .009]

        # The collar opens low at the throat, rises on either side of the
        # jaw, then flares back. Its inside returns to the shirt's neck.
        root = v["T", 11, q]
        root += outward * .021 - [0, 0, .024 + .012 * max(front, 0)**4]
        high = .054 + .009 * lateral**2 - .054 * max(front, 0)**2
        lip = root + outward * .025 + [0, 0, high]
        v["stand", "T", 0, q] = lip
        v["fold", "T", 0, q] = lip - outward * .012 + [0, 0, .009]
        v["collar", "T", 0, q] = root - outward * .015 + [0, 0, .018]

        # Divide the coat at the spine and in front. Above the shirt vents
        # the two pointed skirts kick out only inside the arc of the hands.
        seam = v["shirthem", "T", 0, q]
        belt = v["T", 2, q]
        notch = (.91, .08, .20, .45, .68)[min(q % 8, 8 - q % 8)]
        inner = lerp(seam, belt, notch)
        reach = abs(front)**3 * (1 if q % 8 else .22)
        outer = inner + outward * (.008 + .022 * reach) * abs(front)
        if front < 0:
            # The lining must turn outside the seat. Keep the low points
            # close to the spine and shorten the tails toward the fingers.
            dist = abs(8 - q)
            inner[1] += (.004, .011, .004, 0., 0.)[dist]
            outer[1] += (.006, .048, .008, 0., 0.)[dist]
            outer[0] -= (.0, .019, .008, 0., 0.)[dist] * np.sign(lateral)
            outer[2] -= (.012, .165, .023, .004, 0.)[dist]
        else:
            outer[2] -= .047 * reach
        v["vent", "T", 0, q] = inner
        v["tail", "T", 0, q] = outer
        flare = lerp(outer, belt, .48)
        if front < 0:
            flare[1] = inner[1] + (.012, .037, .008, 0., 0.)[dist]
            flare[2] = lerp(inner[2], belt[2], .32)
        v["flare", "T", 0, q] = flare

    for side in ("A", "RA"):
        first, cap, sleeve, elbow = (arms[side, r] for r in range(1, 5))
        along = (elbow - cap).mean(axis=0)
        axis = along / np.linalg.norm(along)
        for q, a in enumerate(ARMALPHA):
            outer = max(0, math.cos(math.radians(a)))
            flex = max(0, -math.sin(math.radians(a)))
            arm = cap[q] - cap.mean(axis=0)
            # The cape drops over the shoulder and stands away from the
            # sleeve. Taper toward the axilla instead of widening it.
            v[side, 1, q] += (first[q] - first.mean(axis=0)) * (.11 + .30 * outer)
            end = cap[q] + arm * (.17 + .78 * outer) + axis * (.023 * outer - .012 - .018 * flex)
            v[side, 2, q] = end
            v["drip", side, 0, q] = end + .012 * axis - arm * .06
            v["under", side, 0, q] = cap[q] + arm * .11 + axis * (.004 - .017 * flex)

            radial = sleeve[q] - sleeve.mean(axis=0)
            high = lerp(cap[q], sleeve[q], .53 - .45 * flex)
            low = lerp(cap[q], sleeve[q], 1.18 - .88 * flex)
            v[side, 3, q] = high + radial * .12
            v["roll", side, 0, q] = high + radial * (.34 + .14 * outer - .24 * flex) - .006 * axis
            v["return", side, 0, q] = low + radial * (.27 + .10 * outer - .23 * flex)
            v["cuff", side, 0, q] = low - .003 * axis

    for side in ("L", "RL"):
        for q, a in enumerate(LEGPHI):
            outside = max(0., math.sin(math.radians(a)))
            sign = 1 if side == "L" else -1
            v[side, 1, q][0] -= sign * .014 * outside**3
            # Trim the rear quarter at the high thigh and ease the dart out
            # before the knee. The outer line carries into the rolled boot.
            rear = {5: 1., 6: .87, 7: .11}.get(q, 0.)
            v[side, 1, q][1] -= .022 * rear
            v[side, 2, q][1] -= .010 * rear
            v[side, 2, q][0] -= sign * .004 * outside**3
            v[side, 9, q][2] -= .010
        for r, ease in ((8, .24), (9, .25), (10, .26), (11, .13), (12, .14), (13, .14), (14, .16)):
            center = np.mean([v[side, r, q] for q in range(10)], axis=0)
            for q in range(10):
                p = v[side, r, q]
                p[0] += ease * (p[0] - center[0])
                if r <= 11:
                    p[1] += ease * (p[1] - center[1])
                elif r >= 12:
                    p[2] += .014 * max(0, math.cos(math.radians(LEGPHI[q])))
        center = np.mean([v[side, 7, q] for q in range(10)], axis=0)
        for q, a in enumerate(LEGPHI):
            outside = math.sin(math.radians(a))
            calf = v[side, 7, q]
            calf[2] += .026 * outside
            radial = (calf - center) * [1, 1, 0]
            depth = .15 + .10 * outside
            v["lip", side, 0, q] = calf + depth * radial + [0, 0, .005]
            v["flap", side, 0, q] = calf + (depth + .04) * radial - [0, 0, .051]
            v["welt", side, 0, q] = calf - .12 * radial - [0, 0, .044]


def coat_weights(anchor, original):
    """Keep the rib cage up as the arms settle below the storm flap."""
    if anchor[0] == "T" and 5 <= anchor[1] <= 8:
        transfer = (.12, .31, .34, .18)[anchor[1] - 5]
        result = original.copy()
        for bone, amount in original.items():
            if bone.endswith("UpperArm"):
                result[bone] -= transfer * amount
                result["J_Bip_C_UpperChest"] += transfer * amount
        return result
    return original


def trouser_rise(p, js, ws, triangles, materials, names, hip, stride):
    """A fitted trouser side with a longer transition from waistband to thigh.

    The short shirt's outer thigh moves as one with the leg from the first
    ring down. Ease into that rotation across the rise, leaving the medial
    gusset and knee weights alone. Measure down the mixed figure's own leg.
    """
    material = list(materials).index("shorts")
    ids = np.unique([f for f, m in triangles if m == material])
    x, y, z = p[ids].T
    drop = (hip - y) / stride
    fade = np.clip((drop + .048) / .085, 0, 1) * np.clip((.33 - drop) / .065, 0, 1)
    fade *= np.clip((z + .070) / .040, 0, 1) * np.clip((abs(x) - .060) / .050, 0, 1)
    take = fade > 0
    idx = ids[take]
    left = names.index("J_Bip_L_UpperLeg")
    right = names.index("J_Bip_R_UpperLeg")
    leg = np.where(x[take] < 0, left, right)
    original = np.sum(ws[idx] * np.isin(js[idx], [left, right]), axis=1)
    share = np.interp(drop[take], [-.02, .035, .08, .13, .19, .25], [0, .06, .12, .33, .83, .97])
    fitted = lerp(original, share, fade[take])
    js[idx] = 0
    ws[idx] = 0
    js[idx, 0] = leg
    js[idx, 1] = names.index("J_Bip_C_Hips")
    ws[idx, 0] = fitted
    ws[idx, 1] = 1 - fitted


def piece_indices(material, materials, triangles, base):
    """Fold panel IDs into the existing draws. Keep one colour per corner."""
    slots = list(materials)
    colours = list(materials.values())
    for slot, colour in PIECES.values():
        slots.append(slot)
        colours.append(materials.get(colour, colour))
    name = slots[material]
    chosen = [(tri, k) for tri, k in triangles if slots[k] == name]
    ids = np.asarray([t for t, _ in chosen])
    if name in ("skin", "face"):
        used, local = np.unique(ids.ravel(), return_inverse=True)
        return used, local, None
    tags = np.array([k for _, k in chosen])
    if name == "top":
        # Pick up the first complete row of quads above the underturn.
        # Both triangles of a quad touch at least one of its hem vertices.
        names = [*materials, *PIECES]
        skirt = tags == names.index("skirt")
        seam = np.intersect1d(ids[skirt], ids[tags == names.index("lining")])
        tags[skirt & np.isin(ids, seam).any(axis=1)] = names.index("skirt_edge")
    keys, local = np.unique((ids + tags[:, None] * len(base)).ravel(), return_inverse=True)
    tag, used = np.divmod(keys, len(base))
    rgb = np.asarray([srgb(c)[:3] for c in colours])[tag]
    if name == "shoes":
        # The outsole follows the ankle's bind height on every mix.
        rgb *= np.interp(base[used, 1], [.010, .020, .025], [.15, .25, 1.])[:, None]
    return used, local, rgb


class Fastenings:
    """Attach pattern points to dressed triangles, with a little outward ease.

    The chosen triangle is on the dressed mix. Reuse its barycentric coordinates
    on each identity shape, including for the normals and the skin weights.
    """

    def __init__(self, base, targets, triangles, materials, mix):
        from cage import MORPHS

        self.names = [*materials, *PIECES]
        self.start = len(base)
        self.rest = base.copy()
        for name, (delta, _) in zip(MORPHS, targets):
            self.rest += mix.get(name, 0) * delta
        self.cloth = np.array([face for face, k in triangles if self.names[k] not in ("skin", "face")])
        self.sewn = []
        self.faces = []
        self.canvas_normals = {}

    def project(self, pose=None):
        from mathutils.bvhtree import BVHTree

        p = self.rest
        if pose is not None:
            p = np.einsum("vij,vj->vi", pose[:, :3, :3], p) + pose[:, :3, 3]
        self.p = p
        center = p[self.cloth].mean(axis=1)
        self.surface = self.cloth[abs(center[:, 0]) < .19]
        self.tree = BVHTree.FromPolygons(p.tolist(), self.surface.tolist(), all_triangles=True)
        self.back = False

    def point(self, x, y, lift):
        direction = -1. if self.back else 1.
        hit, _, index, _ = self.tree.ray_cast((x, y, -.50 * direction), (0., 0., direction))
        if hit is None:
            raise ValueError(f"unattached oilskin point at {x:.4f}, {y:.4f}")
        tri = self.surface[index]
        a, b, c = self.p[tri]
        u, v = np.linalg.solve(np.stack((b - a, c - a), axis=1)[:2], np.array([x, y]) - a[:2])
        weights = np.clip([1-u-v, u, v], 0, 1)
        self.sewn.append((tri, weights / weights.sum(), direction * lift))
        return self.start + len(self.sewn) - 1

    def strip(self, prev, row, cloth):
        if self.back:
            prev, row = row, prev
        for a, b, c, d in zip(prev, prev[1:], row[1:], row):
            self.faces.extend([([a, b, c], self.names.index(cloth)), ([a, c, d], self.names.index(cloth))])

    def add_to(self, base, normals, js, ws, targets, triangles):
        tri, weights, lifts = map(np.array, zip(*self.sewn))

        def extend(values):
            return np.vstack((values, np.einsum("ni,nij->nj", weights, values[tri])))

        points = extend(base)
        points[self.start:, 2] -= lifts
        # A joint can appear in three different slots across the triangle.
        blend = np.zeros((len(tri), int(js.max()) + 1))
        rows = np.arange(len(tri))[:, None, None]
        np.add.at(blend, (rows, js[tri]), weights[:, :, None] * ws[tri])
        joints = np.argsort(-blend, axis=1)[:, :4]
        wt = np.take_along_axis(blend, joints, axis=1)
        wt /= wt.sum(axis=1, keepdims=True)
        normals = extend(normals)
        targets = [(extend(delta), extend(dn)) for delta, dn in targets]
        # One continuous cloth plane over the crease at the coat opening.
        # Inheriting its turned-under hem normals leaves dark flecks on canvas.
        if self.canvas_normals:
            ids = list(self.canvas_normals)
            new = np.array(list(self.canvas_normals.values()))
            normals[ids] = new / np.linalg.norm(new, axis=1, keepdims=True)
            for _, dn in targets:
                dn[ids] = 0
        return points, normals, np.vstack((js, joints)), np.vstack((ws, wt)), targets, triangles + self.faces


def fasten(front, top, waist, width, level):
    """Diagonal overlap and three brass frogs on the off-centre fly."""
    def xy(t):
        return (min(.40 * width, .071 * (1 - t)), waist + (top - waist) * t)

    rows = 22 if level == 2 else 13
    prev = None
    for t in np.linspace(1., 0., rows):
        x, y = xy(t)
        row = [front.point(x + dx, y, .002) for dx in (-.006, .006)]
        if prev:
            front.strip(prev, row, "welt")
        prev = row
    for t in (.69, .445, .20):
        x, y = xy(t)
        # Leather pull tabs with cut corners, standing proud of the seam.
        shape = ((-.057, .005), (-.046, .014), (-.017, .014), (.015, .014), (.027, .005))
        rows = [[front.point(x + dx, y + dy, .004) for dy in (-half, half)] for dx, half in shape]
        for a, b in zip(rows, rows[1:]):
            front.strip(a, b, "lining")
        # Return the cut edge into the leather, including in profile.
        if level == 2:
            rim = [r[1] for r in rows] + [r[0] for r in reversed(rows)]
            base = [front.point(x + dx, y + half, -.001) for dx, half in shape]
            base += [front.point(x + dx, y - half, -.001) for dx, half in reversed(shape)]
            front.strip(base + base[:1], rim + rim[:1], "welt")
        for dx in (-.039, .009):
            centre = front.point(x + dx, y, .010)
            n = 8 if level == 2 else 5
            ring = [front.point(x + dx + .010 * math.cos(a), y - .010 * math.sin(a), .005)
                    for a in np.arange(n) * math.tau / n]
            for a, b in zip(ring, ring[1:] + ring[:1]):
                front.faces.append(([centre, a, b], front.names.index("brass")))


def buckle(front, x, y):
    """Octagonal brass frame with a leather tongue."""
    path = [(1., -.50), (.75, -1), (-.75, -1), (-1, -.5),
            (-1, .50), (-.75, 1), (.75, 1), (1, .5), (1, -.50)]
    outer = [front.point(x + .031 * u, y + .021 * v, .009) for u, v in path]
    inner = [front.point(x + .022 * u, y + .012 * v, .009) for u, v in path]
    front.strip(outer, inner, "brass")
    ifront = [front.point(x + .031 * u, y + .021 * v, -.001) for u, v in path]
    front.strip(ifront, outer, "welt")
    tongue = [[front.point(dx, y + dy, .005) for dy in (-.016, .016)]
              for dx in (x - .026, x, x + .026)]
    for a, b in zip(tongue, tongue[1:]):
        front.strip(a, b, "lining")


def work_apron(front, waist, width, level):
    """Short canvas waist apron. The clipped corners clear the flexing thighs."""
    columns = 11 if level == 2 else 7
    rows = 10 if level == 2 else 7
    prev = None
    for t in [*np.linspace(0, .78, rows), .84, .925, 1.]:
        row = []
        for u in np.linspace(0, 1, columns):
            x = width * (-.82 + 1.09 * u) + t * (-.005 + .040 * u)
            drop = t * (.138 + .056 * u - .035 * max(0, 1 - u * 4) - .034 * max(0, 6 * u - 5))
            lift = .007 + .004 * math.sin(math.pi * u) + .005 * min(1., drop / .12)
            row.append(front.point(x, waist - drop, lift))
            front.canvas_normals[row[-1]] = (.85 * (u - .64), -.08 * t, -1.)
        if prev:
            if t < .17:
                for i in range(columns - 1):
                    colour = "lining" if i in (0, columns - 2) else "canvas"
                    front.strip(prev[i:i + 2], row[i:i + 2], colour)
            else:
                front.strip(prev, row, "cord" if t == .925 else "canvas")
        prev = row


def apron_ties(back, y, width, level):
    """Two canvas ends gathered in a flat knot, offset to one side."""
    back.back = True
    anchor = -.32 * width
    for side in (-1, 1):
        prev = None
        for t in np.linspace(0, 1, 8 if level == 2 else 6):
            row = []
            for u in (-1, 0, 1):
                x = anchor + side * (.018 + (.32 if side < 0 else .125) * width * t) + u * .019
                drop = t * ((.090 if side < 0 else .115) + side * u * .012)
                row.append(back.point(x, y - drop, .009 + .004 * (1 - abs(u))))
            if prev:
                back.strip(prev, row, "cord" if .74 < t < .90 else "canvas")
            prev = row
    prev = None
    for dy, half, depth in ((.021, .021, .011), (.014, .030, .021), (-.015, .029, .020), (-.023, .017, .015)):
        row = [back.point(anchor + dx, y + dy, depth) for dx in (-half, 0., half)]
        if prev:
            back.strip(prev, row, "canvas")
        prev = row


def finish(base, normals, js, ws, targets, triangles, materials, mix, level, apron, idle):
    front = Fastenings(base, targets, triangles, materials, mix)
    front.project(idle)

    def piece(name):
        idx = front.names.index(name)
        return front.p[np.unique([t for t, k in triangles if k == idx])]

    belt = piece("sash")
    width = np.max(abs(belt[:, 0]))
    fasten(front, piece("collar_edge")[:, 1].min() - .002, belt[:, 1].max(), width, level)
    # Fit the sash details on the standing cage, clear of the arms.
    front.project()
    belt = piece("sash")
    width = np.max(abs(belt[:, 0]))
    buckle(front, .64 * width, belt[:, 1].max() - .031)
    start = len(front.faces)
    if apron:
        work_apron(front, belt[:, 1].min() + .039, width, level)
        apron_ties(front, belt[:, 1].min() + .020, width, level)
    return (*front.add_to(base, normals, js, ws, targets, triangles), len(front.faces) - start)
