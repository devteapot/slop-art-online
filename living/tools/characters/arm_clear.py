#!/usr/bin/env python3
"""Arms into the body: how far a skinned figure's hands and forearms cross its hips and thighs
while it plays clips, before and after the game's arm clearance (`living/game/src/ik.rs`, "Arm
clearance").

    blender -b --python-exit-code 1 -P living/tools/characters/arm_clear.py -- FIGURE.glb [CLIPS.glb]
        [--clips-list walk,run,...] [--samples 13] [--clearance] [--json OUT]
        [--fps 60 [--solver OTHER_arm_clear.py] [--no-smooth]]
    python3 living/tools/characters/arm_clear.py --self-test

**Crossings** (`crossings`, the headline number) are the char-found arm probe's (dev-box, Astra,
2026-12-03, `.local/cloth3/arm_body.py`), reproduced exactly: the figure is posed by linear blend
skinning at 13 evenly spaced times of each clip (the nearest key; the clip's rotation and
translation channels by node name, from CLIPS.glb or the figure's own animations), and once more
in `two_arm_reach` (both upper arms turned 82° down from the T-pose: sin and cos of 41° written
as quaternion parts). A vertex belongs to the bone with its largest skin weight; the limb is the
forearm, hand and fingers. The shell is every skin and foundation-garment triangle (singlet,
band, shorts, shoes; near and far meshes alike) with no limb vertex whose rest height is between
0.6 and 1.16 m, the hips and thighs; the inner surface is every skin triangle wholly on the limb.
A sample's count is the limb vertices on the outer side of a limb triangle that crosses a shell
triangle, together with limb vertices registered under the shell at rest that have come out.
A clip's peak is its largest count. Blender's `mathutils` (BVH trees) is needed for it.

**Inside** (`inside`, for information): near-mesh limb vertices inside the closed skin (winding
number over one half; the body is every skin triangle with no arm vertex, the upper arm
included), by the bone of the nearest body vertex: `hips`, `thigh` (UpperLeg), `spine`, `shin`
(LowerLeg, Foot). It sees how deep a crossing goes, but not the garments' surface. `body` is the
crossing count without the forearm against its own upper arm (the elbow's inner fold, inside
the band only on a short figure such as the child).

`--clearance` poses the arms as the client does after its clearance pass: the same body shapes,
measured from the figure's own skinned vertices (all meshes, as the client sees them), and the
same swing of each upper arm about its shoulder (`clear_arm`, a line-for-line port of the
client's `ik::clear_arm`); the client's unit tests use the same numbers as `--self-test`.

`--fps 60` plays each clip frame by frame at that rate, interpolated as Bevy plays it, through the
clearance and the client's smoothing in time (`approach`, `ik::approach`), and reports for each
clip the largest change of the shown correction between two frames (`step_max_deg`) beside the
solved one's (`solved_step_max_deg`), and a per-frame trace; crossings and inside counts are taken
at the sample frames of the played arms. `--solver FILE` takes the clearance from another
`arm_clear.py` (an earlier version), `--no-smooth` shows the solve as it is.

Needs numpy (Blender's Python has it).
"""

import argparse
import json
import math
import os
import sys

import numpy as np

HERE = os.path.dirname(os.path.abspath(__file__))
sys.path.insert(0, os.path.join(HERE, ".."))
sys.path.insert(0, os.path.join(HERE, "..", "blender", "found"))
from merge_primitives import read_glb  # noqa: E402

FPS = 30
CLIPS = ("walk", "run", "sit_ground", "sword_slash")
FINGERS = ("Thumb", "Index", "Middle", "Ring", "Little")

# The clearance's constants: the client's `ik.rs` has the same values (ArmClear docs).
# Body parts the arms are kept out of: stacked cross-sections along each bone's local Y.
PARTS = ("J_Bip_C_Hips", "J_Bip_C_Spine", "J_Bip_L_UpperLeg", "J_Bip_R_UpperLeg", "J_Bip_L_LowerLeg", "J_Bip_R_LowerLeg")
STATIONS = 8
# Sectors around each station's centre.
SECTORS = 16
# Margin (m, world) the arms are kept clear of a part's surface; the push eases in over twice it.
MARGIN = 0.006
# Arm samples: one vertex per cell of this size (m, file units at bind) per arm.
CELL = 0.04
# How deep (fraction of the radius from the centre) a sample stops being trusted: wholly at the
# first, not at all at the second.
TRUST = (0.25, 0.45)
# A pass whose deepest push is under this (m) moves nothing: the arm is as good as clear.
STOP = 0.0005
# Passes per arm and frame, the most the upper arm turns and the elbow bends (radians), the
# weights of a turn and a bend (a radian of bend costs W_ELBOW / W_SHOULDER of a turn's), and the
# damping (m^2).
PASSES = 4
SHOULDER_MAX = math.radians(30.0)
ELBOW_MAX = math.radians(35.0)
W_SHOULDER = 1.0
W_ELBOW = 1.0
DAMP = 1e-4
# The elbow's share of a step fades out over the last ELBOW_SOFT before ELBOW_MAX, so reaching the
# limit hands the push to the shoulder gradually, not in one pass.
ELBOW_SOFT = math.radians(10.0)
# A part's vertex is left out of its section when a leg joint's blend can carry it this far (m,
# bind) from where the part's own bone puts it: the sum, over its other leg influences, of weight
# times its distance from the nearer of the two joints, a radian's turn of the joint between.
# Loose cloth (a tunic over the thighs, weighted partly to the hips) does not move with the thigh.
SLACK = 0.05
# A pose may take no sample deeper into a part than the clip has it (or than its surface, for a
# sample the clip has clear), by more than this (m).
DEEPER = 0.002
# The correction as put on the screen follows the solved one smoothly in time: exponentially, with
# this time constant (s), and never faster than ARM_RATE_UP (radians a second, per bone) while it
# grows (the arm getting out of the way: 4 degrees a frame at 60 fps) or ARM_RATE while it eases
# back or turns (2 degrees a frame).
ARM_TAU = 0.02
ARM_RATE = math.radians(120.0)
ARM_RATE_UP = math.radians(240.0)

NP_DTYPE = {5120: "<i1", 5121: "<u1", 5122: "<i2", 5123: "<u2", 5125: "<u4", 5126: "<f4"}
NCOMP = {"SCALAR": 1, "VEC2": 2, "VEC3": 3, "VEC4": 4, "MAT4": 16}


def accessor(doc, buf, i):
    a = doc["accessors"][i]
    comps = NCOMP[a["type"]]
    dt = np.dtype(NP_DTYPE[a["componentType"]])
    bv = doc["bufferViews"][a["bufferView"]]
    base = bv.get("byteOffset", 0) + a.get("byteOffset", 0)
    elem = dt.itemsize * comps
    stride = bv.get("byteStride") or elem
    if stride == elem:
        arr = np.frombuffer(bytes(buf), dtype=dt, count=a["count"] * comps, offset=base).copy()
    else:
        raw = np.frombuffer(bytes(buf), dtype=np.uint8)
        rows = [raw[base + k * stride : base + k * stride + elem].view(dt) for k in range(a["count"])]
        arr = np.concatenate(rows)
    arr = arr.astype(np.float64)
    if a.get("normalized"):
        arr /= float(np.iinfo(dt).max)
    return arr.reshape(a["count"], comps) if comps > 1 else arr


def quat_mat(q):
    x, y, z, w = q
    return np.array(
        [
            [1 - 2 * (y * y + z * z), 2 * (x * y - z * w), 2 * (x * z + y * w)],
            [2 * (x * y + z * w), 1 - 2 * (x * x + z * z), 2 * (y * z - x * w)],
            [2 * (x * z - y * w), 2 * (y * z + x * w), 1 - 2 * (x * x + y * y)],
        ]
    )


def qmul(a, b):
    ax, ay, az, aw = a
    bx, by, bz, bw = b
    return np.array(
        [
            aw * bx + ax * bw + ay * bz - az * by,
            aw * by - ax * bz + ay * bw + az * bx,
            aw * bz + ax * by - ay * bx + az * bw,
            aw * bw - ax * bx - ay * by - az * bz,
        ]
    )


def arc(a, b):
    """The shortest rotation taking unit vector a to unit vector b (glam's from_rotation_arc)."""
    d = float(np.dot(a, b))
    if d >= 1.0 - 1e-6:
        return np.array([0.0, 0.0, 0.0, 1.0])
    if d <= -1.0 + 1e-6:
        o = np.cross(a, [1.0, 0.0, 0.0])
        if np.linalg.norm(o) < 1e-3:
            o = np.cross(a, [0.0, 1.0, 0.0])
        o /= np.linalg.norm(o)
        return np.array([o[0], o[1], o[2], 0.0])
    c = np.cross(a, b)
    s = math.sqrt((1.0 + d) * 2.0)
    return np.array([c[0] / s, c[1] / s, c[2] / s, s * 0.5])


GARMENTS = ("Foundation_top_CLOTH", "Foundation_overcloth_CLOTH", "Foundation_band_CLOTH", "Foundation_shorts_CLOTH", "Foundation_shoes_CLOTH")


class Figure:
    def __init__(self, path):
        doc, buf = read_glb(path)
        self.doc, self.buf = doc, buf
        self.nodes = doc["nodes"]
        self.names = [n.get("name", "") for n in self.nodes]
        self.index = {n: i for i, n in enumerate(self.names)}
        self.parent = {c: i for i, n in enumerate(self.nodes) for c in n.get("children", [])}
        skin = doc["skins"][0]
        self.joints = skin["joints"]
        self.ibm = accessor(doc, buf, skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
        self.joint_names = [self.names[j] for j in self.joints]
        mats = doc.get("materials", [])
        pos, jo, we, faces, skinmask, shellmat, far = [], [], [], [], [], [], []
        off = 0
        for node in self.nodes:
            if "mesh" not in node or "skin" not in node:
                continue
            mesh = doc["meshes"][node["mesh"]]
            mw = mesh.get("weights", [])
            for prim in mesh["primitives"]:
                at = prim["attributes"]
                if "JOINTS_0" not in at:
                    continue
                p = accessor(doc, buf, at["POSITION"])
                for w, t in zip(mw, prim.get("targets", [])):
                    if w:
                        p = p + w * accessor(doc, buf, t["POSITION"])
                pos.append(p)
                jo.append(accessor(doc, buf, at["JOINTS_0"]).astype(int))
                we.append(accessor(doc, buf, at["WEIGHTS_0"]))
                tri = accessor(doc, buf, prim["indices"]).astype(int).reshape(-1, 3) + off
                faces.append(tri)
                name = mats[prim["material"]]["name"] if "material" in prim and mats else ""
                skinmask.append(np.full(len(tri), name.endswith("_SKIN")))
                shellmat.append(np.full(len(tri), name.endswith("_SKIN") or name in GARMENTS))
                far.append(np.full(len(p), node.get("name", "").startswith("Far")))
                off += len(p)
        self.points = np.concatenate(pos)
        self.jidx = np.concatenate(jo)
        self.w = np.concatenate(we)
        self.faces = np.concatenate(faces)
        self.skin_faces = np.concatenate(skinmask)
        self.shell_mat = np.concatenate(shellmat)
        self.far = np.concatenate(far)
        dom = self.jidx[np.arange(len(self.w)), self.w.argmax(1)]
        self.owner = np.array(self.joint_names)[dom]
        self.owner_j = dom
        bone = np.array([n.rsplit("_", 1)[-1] for n in self.owner])
        self.limb = np.array([any(k in n for k in ("LowerArm", "Hand") + FINGERS) for n in self.owner])
        self.arm = self.limb
        armish = self.limb | (bone == "UpperArm")
        near = ~self.far
        body_tri = self.skin_faces & ~armish[self.faces].any(1) & near[self.faces].all(1)
        self.body_faces = self.faces[body_tri]
        self.body_verts = np.unique(self.body_faces)
        region = np.full(len(self.owner), "", dtype=object)
        for i, b in enumerate(bone):
            if self.owner[i] == "J_Bip_C_Hips":
                region[i] = "hips"
            elif b == "UpperLeg":
                region[i] = "thigh"
            elif b in ("Spine", "Chest", "UpperChest"):
                region[i] = "spine"
            elif b in ("LowerLeg", "Foot", "ToeBase"):
                region[i] = "shin"
        self.region = region
        self.arm_verts = np.where(self.limb & near)[0]
        self.rest = self.skinned(self.world({}))

    def world(self, chan):
        """Each node's world 4x4 for channel values `chan` {(node, "rotation"|"translation"): v}."""
        out = {}

        def visit(i, parent):
            n = self.nodes[i]
            m = np.eye(4)
            q = chan.get((i, "rotation"), n.get("rotation", [0, 0, 0, 1]))
            m[:3, :3] = quat_mat(q) * np.array(n.get("scale", [1, 1, 1]))
            m[:3, 3] = chan.get((i, "translation"), n.get("translation", [0, 0, 0]))
            out[i] = parent @ m
            for c in n.get("children", []):
                visit(c, out[i])

        for r in self.doc["scenes"][self.doc.get("scene", 0)]["nodes"]:
            visit(r, np.eye(4))
        return out

    def skinned(self, world, which=None):
        pal = np.array([world[j] for j in self.joints]) @ self.ibm
        idx = slice(None) if which is None else which
        blend = np.einsum("vi,vijk->vjk", self.w[idx], pal[self.jidx[idx]])
        return np.einsum("vij,vj->vi", blend[:, :3, :3], self.points[idx]) + blend[:, :3, 3]


# --- Crossings (the char-found arm probe's count) --------------------------------------------


class Crossings:
    """Astra's arm_body.py count on one figure: shell, inner surface and the rest registration."""

    def __init__(self, fig):
        limb = fig.limb
        f = fig.faces
        keep = fig.shell_mat
        y = fig.rest[f, 1].mean(1)
        self.inner = keep & fig.skin_faces & limb[f].all(1)
        self.shell = keep & ~limb[f].any(1) & (y < 1.16) & (y > 0.6)
        self.fig = fig
        self.registration = self.covered(fig.rest)

    def covered(self, rest):
        from mathutils.bvhtree import BVHTree

        f = self.fig.faces
        shell = f[self.shell]
        tree = BVHTree.FromPolygons(rest.tolist(), shell.tolist(), all_triangles=True)
        records = []
        for i in np.unique(f[self.inner]):
            hit, normal, face, distance = tree.find_nearest(rest[i], 0.04)
            if hit is None or distance < 1e-6:
                continue
            if np.dot(rest[i] - hit, normal) < -0.995 * distance:
                records.append((i, face))
        pairs = np.asarray(records, dtype=int).reshape(-1, 2)
        return pairs[:, 0], shell[pairs[:, 1]]

    def crossings(self, points):
        from mathutils.bvhtree import BVHTree

        f = self.fig.faces
        v = points.tolist()
        shell, skin = f[self.shell], f[self.inner]
        left = BVHTree.FromPolygons(v, shell.tolist(), all_triangles=True)
        right = BVHTree.FromPolygons(v, skin.tolist(), all_triangles=True)
        pairs = np.asarray(left.overlap(right), dtype=int)
        if not len(pairs):
            return np.empty(0, dtype=int)
        a, b, c = points[shell[pairs[:, 0]]].transpose(1, 0, 2)
        normal = np.cross(b - a, c - a)
        normal /= np.maximum(np.linalg.norm(normal, axis=1, keepdims=True), 1e-12)
        ids = skin[pairs[:, 1]]
        distances = np.einsum("ijk,ik->ij", points[ids] - a[:, None], normal)
        crosses = (distances.min(1) < -1e-6) & (distances.max(1) > 1e-6)
        return np.unique(ids[crosses][distances[crosses] > 1e-6])

    def count(self, points):
        """The crossing limb vertices, and where (limb bone against the nearest shell bone)."""
        from mathutils.bvhtree import BVHTree

        ids, tris = self.registration
        if len(ids):
            a, b, c = points[tris].transpose(1, 0, 2)
            normal = np.cross(b - a, c - a)
            emerged = np.einsum("ij,ij->i", points[ids] - a, normal) > 1e-6 * np.linalg.norm(normal, axis=1)
            hits = np.union1d(ids[emerged], self.crossings(points))
        else:
            hits = self.crossings(points)
        where = {}
        if len(hits):
            shell = self.fig.faces[self.shell]
            tree = BVHTree.FromPolygons(points.tolist(), shell.tolist(), all_triangles=True)
            for vtx in hits:
                tri = shell[tree.find_nearest(points[vtx])[2]]
                names = self.fig.owner[tri].tolist()
                key = self.fig.owner[vtx] + " against " + max(names, key=names.count)
                where[key] = where.get(key, 0) + 1
        return len(hits), where


def winding(points, verts, faces):
    """Generalised winding number of a triangle soup at each point (chunked)."""
    out = np.zeros(len(points))
    a0, b0, c0 = verts[faces[:, 0]], verts[faces[:, 1]], verts[faces[:, 2]]
    for s in range(0, len(points), 64):
        p = points[s : s + 64, None, :]
        a, b, c = a0[None] - p, b0[None] - p, c0[None] - p
        la, lb, lc = (np.linalg.norm(x, axis=2) for x in (a, b, c))
        det = np.einsum("pij,pij->pi", a, np.cross(b, c))
        den = la * lb * lc + np.einsum("pij,pij->pi", a, b) * lc + np.einsum("pij,pij->pi", a, c) * lb + np.einsum("pij,pij->pi", b, c) * la
        out[s : s + 64] = np.arctan2(det, den).sum(1) / (2 * math.pi)
    return out


def nearest(points, queries, bound):
    """Distance and index of each query's nearest point within `bound` (inf beyond)."""
    try:
        from scipy.spatial import cKDTree

        return cKDTree(points).query(queries, distance_upper_bound=bound)
    except ImportError:
        from mathutils.kdtree import KDTree

        tree = KDTree(len(points))
        for i, p in enumerate(points):
            tree.insert(p, i)
        tree.balance()
        d = np.full(len(queries), np.inf)
        k = np.full(len(queries), len(points))
        for i, q in enumerate(queries):
            co, idx, dist = tree.find(q)
            if dist is not None and dist <= bound:
                d[i], k[i] = dist, idx
        return d, k


def inside_counts(fig, posed):
    """Near-mesh limb vertices inside the closed skin, by region of the nearest body vertex."""
    body = posed[fig.body_verts]
    arm = posed[fig.arm_verts]
    d, k = nearest(body, arm, 0.08)
    cand = np.where(np.isfinite(d))[0]
    counts = {"hips": 0, "thigh": 0, "spine": 0, "shin": 0}
    if not len(cand):
        return counts
    w = winding(arm[cand], posed, fig.body_faces)
    for i in cand[np.abs(w) > 0.5]:
        r = fig.region[fig.body_verts[k[i]]]
        if r in counts:
            counts[r] += 1
    return counts


# --- The clearance (a port of the client's ik.rs "Arm clearance") -----------------------------


def part_shape(local):
    """A part as stacked star-shaped cross-sections along its bone's local Y.

    STATIONS stations evenly over the 1st-99th percentile of the vertices' heights; each holds a
    centre (x, z: the middle of its vertices' extents) and SECTORS radii, the largest distance of
    any vertex from the centre within one station spacing up or down and one sector either side,
    so interpolating between stations and sectors never cuts inside a vertex. Returns
    {"y": (S,), "c": (S, 2), "r": (S, N), "lo", "hi"}."""
    y = local[:, 1]
    lo, hi = float(np.percentile(y, 1.0)), float(np.percentile(y, 99.0))
    h = (hi - lo) / STATIONS
    ys = lo + (np.arange(STATIONS) + 0.5) * h
    cs = np.zeros((STATIONS, 2))
    rs = np.zeros((STATIONS, SECTORS))
    have = np.zeros(STATIONS, bool)
    step = 2 * math.pi / SECTORS
    for k in range(STATIONS):
        sel = np.abs(y - ys[k]) <= h
        if sel.sum() < 8:
            continue
        x, z = local[sel, 0], local[sel, 2]
        cx, cz = (x.min() + x.max()) / 2, (z.min() + z.max()) / 2
        ang = np.arctan2(z - cz, x - cx)
        dist = np.hypot(x - cx, z - cz)
        for j in range(SECTORS):
            off = np.abs((ang - j * step + math.pi) % (2 * math.pi) - math.pi)
            near = off <= step
            rs[k, j] = dist[near].max() if near.any() else -1.0
        # A sector with no vertex takes its nearest filled neighbours' larger radius.
        for j in range(SECTORS):
            if rs[k, j] < 0:
                for d in range(1, SECTORS // 2 + 1):
                    cand = [rs[k, (j + d) % SECTORS], rs[k, (j - d) % SECTORS]]
                    if max(cand) >= 0:
                        rs[k, j] = max(cand)
                        break
        cs[k] = (cx, cz)
        have[k] = True
    for k in range(STATIONS):
        if not have[k]:
            n = min(np.where(have)[0], key=lambda i: abs(i - k))
            cs[k], rs[k] = cs[n], rs[n]
    return {"y": ys, "c": cs, "r": rs, "lo": lo, "hi": hi}


def section_at(shape, y):
    """(centre x, centre z, radii) of a part's cross-section at local height y, or None outside."""
    ys, cs, rs = shape["y"], shape["c"], shape["r"]
    if y <= ys[0] or y >= ys[-1]:
        k = 0 if y <= ys[0] else len(ys) - 1
        c, r = cs[k], rs[k]
        over = (shape["lo"] - y) if k == 0 else (y - shape["hi"])
        if over > 0:
            cap = 0.5 * float(r.min())
            t = over / max(cap, 1e-6)
            if t >= 1.0:
                return None
            r = r * math.sqrt(1.0 - t * t)
        return c[0], c[1], r
    k = min(int(np.searchsorted(ys, y, side="right")) - 1, len(ys) - 2)
    u = (y - ys[k]) / (ys[k + 1] - ys[k])
    c = cs[k] + (cs[k + 1] - cs[k]) * u
    return c[0], c[1], rs[k] + (rs[k + 1] - rs[k]) * u


def radius_at(radii, ang):
    """A cross-section's radius toward angle `ang` (radians, atan2(z, x)), between sectors."""
    f = (ang % (2 * math.pi)) / (2 * math.pi / SECTORS)
    j = int(f) % SECTORS
    u = f - int(f)
    return radii[j] + (radii[(j + 1) % SECTORS] - radii[j]) * u


def leg_slack(fig):
    """Each vertex's SLACK measure: over its influences other than its own bone where either is a
    leg bone (UpperLeg, LowerLeg, Foot, ToeBase), weight times the distance from the nearer of the
    two joints."""
    origin = np.array([np.linalg.inv(m)[:3, 3] for m in fig.ibm])
    legs = np.array([any(k in n for k in ("UpperLeg", "LowerLeg", "Foot", "ToeBase")) for n in fig.joint_names])
    own = fig.owner_j
    out = np.zeros(len(fig.points))
    for k in range(4):
        j, w = fig.jidx[:, k], fig.w[:, k]
        other = (j != own) & (w > 0) & (legs[j] | legs[own])
        d = np.minimum(np.linalg.norm(fig.points - origin[own], axis=1), np.linalg.norm(fig.points - origin[j], axis=1))
        out += np.where(other, w * d, 0.0)
    return out


def body_shapes(fig):
    """Each part's stacked sections in its joint's bind-local space, from its skinned vertices
    (those whose `leg_slack` is within SLACK)."""
    out = {}
    homog = np.c_[fig.points, np.ones(len(fig.points))]
    firm = leg_slack(fig) <= SLACK
    for name in PARTS:
        j = fig.joint_names.index(name)
        sel = (fig.owner_j == j) & firm
        local = (homog[sel] @ fig.ibm[j].T)[:, :3]
        out[name] = part_shape(local)
    return out


def arm_samples(fig, side):
    """The arm's samples: its forearm, hand and finger vertices (near and far meshes) on a CELL grid
    in bind space, in each cell the one farthest from the wrist, so fingertips are always among
    them. Returns vertex indices."""
    cand = np.where(fig.limb & np.char.startswith(fig.owner.astype(str), f"J_Bip_{side}_"))[0]
    wrist = np.linalg.inv(fig.ibm[fig.joint_names.index(f"J_Bip_{side}_Hand")])[:3, 3]
    cells = {}
    for i in cand:
        key = tuple(np.floor(fig.points[i] / CELL).astype(int))
        d = float(np.linalg.norm(fig.points[i] - wrist))
        if key not in cells or d > cells[key][0]:
            cells[key] = (d, i)
    return np.array(sorted(i for _, i in cells.values()))


def contact(shape, m, minv, p, margin):
    """How part (shape, world affine m, inverse minv) holds point p (world), or None when p is
    clear: (push, trust, full). The push (world) takes p out along the cross-section's radius to
    `margin` beyond its surface, eased in over the first 2 x margin (C1). `trust` (0 to 1) falls
    from 1 to 0 as p goes deeper than TRUST (55 % to 75 % of the radius in): deeper, the nearest way out may be
    through the far side, so the solve leaves it be. `full` is the radius there (world), what a
    point that deep counts for in the depth left. `depth` is how far (world) p is inside the
    surface itself (negative within the margin)."""
    q = minv[:3, :3] @ p + minv[:3, 3]
    sec = section_at(shape, q[1])
    if sec is None:
        return None
    cx, cz, radii = sec
    dx, dz = q[0] - cx, q[2] - cz
    d = math.hypot(dx, dz)
    if d < 1e-6:
        return None
    ux, uz = dx / d, dz / d
    # The world length of a unit local radius this way: inflation is in world metres.
    s = float(np.linalg.norm(m[:3, 0] * ux + m[:3, 2] * uz))
    r0 = radius_at(radii, math.atan2(dz, dx))
    r = r0 + 2 * margin / s
    if d >= r:
        return None
    depth = (r - d) * s
    push = depth * depth / (4 * margin) if depth < 2 * margin else depth - margin
    v = m[:3, 0] * ux + m[:3, 2] * uz
    t = min(1.0, max(0.0, (d / max(r0, 1e-6) - TRUST[0]) / (TRUST[1] - TRUST[0])))
    return v / s * push, t * t * (3 - 2 * t), r0 * s, (r0 - d) * s


def push_from(shape, m, minv, p, margin):
    """The world push that clears point p (world) of one part (`contact`'s push), or None."""
    c = contact(shape, m, minv, p, margin)
    return None if c is None else c[0]


def axis_angle(axis, ang):
    h = 0.5 * ang
    return np.array([axis[0] * math.sin(h), axis[1] * math.sin(h), axis[2] * math.sin(h), math.cos(h)])


def solve_step(r_s, r_e, axis_e, n, d, elbow):
    """The least weighted shoulder turn and elbow bend that move one point out by d along n: the
    damped least-norm solution of g . x = d, where g holds how far a unit turn about each shoulder
    axis (r_s x n) and a unit bend (n . (axis_e x r_e)) move the point along n. r_s and r_e are the
    point from the shoulder and the elbow; axis_e the elbow's bending axis (+ bends more). Returns
    (rotation vector, bend); the elbow only bends further, never opens, and `elbow` (0 to 1) scales
    its gain (ELBOW_SOFT)."""
    gs = np.cross(r_s, n)
    ge = max(0.0, float(n @ np.cross(axis_e, r_e))) * elbow
    k = d / (gs @ gs / W_SHOULDER + ge * ge / W_ELBOW + DAMP)
    return gs / W_SHOULDER * k, ge / W_ELBOW * k


def clear_arm(shoulder, elbow, upper, lower, samples, parts, margin=MARGIN):
    """Keep `samples` (world points on the forearm, hand and fingers) out of `parts`
    [(shape, world affine)] by turning the upper arm about the shoulder and bending the elbow.

    `upper` and `lower` are the upper arm's and forearm's world rotations. Each of up to PASSES
    passes finds every sample a part pushes (`contact`: out along n by d), solves each alone
    (`solve_step`), and moves by their average weighted by d^4, which follows the deepest
    contact yet changes smoothly as contacts come and go; a sample deeper than about two thirds
    of a part's radius is left be (`contact`'s trust). A pose that takes any sample more than
    DEEPER further into a part than the clip has it is not kept; of the others (the clip's first),
    the one with the fewest samples inside a part is kept, then the least push left in all. The
    elbow bends about the normal of the arm's plane (a straight arm: the upper arm's own Z), its
    gain fading over the last ELBOW_SOFT. Turn and bend stay within SHOULDER_MAX and ELBOW_MAX in
    all. Returns the new world rotations of the upper arm and the forearm, and the total turn and
    bend (radians)."""
    pts = samples.copy()
    el = elbow.copy()
    mats = [(s, m, np.linalg.inv(m)) for s, m in parts]
    turn, bend = 0.0, 0.0
    best = None
    first = None
    for k in range(PASSES + 1):
        hand = pts.mean(0)
        ax = np.cross(el - shoulder, hand - el)
        if np.linalg.norm(ax) < 1e-4 * np.linalg.norm(el - shoulder) * np.linalg.norm(hand - el):
            ax = quat_mat(upper) @ np.array([0.0, 0.0, 1.0])
        ax = ax / np.linalg.norm(ax)
        sw, sx, sth, left, inside, deepest = 0.0, np.zeros(3), 0.0, 0.0, 0, 0.0
        gain = min(1.0, max(0.0, (ELBOW_MAX - bend) / ELBOW_SOFT))
        depth = np.full(len(pts), -np.inf)
        for i, p in enumerate(pts):
            for s, m, minv in mats:
                c = contact(s, m, minv, p, margin)
                if c is None:
                    continue
                v, trust, full, dep = c
                depth[i] = max(depth[i], dep)
                d = float(np.linalg.norm(v))
                deepest = max(deepest, d)
                left += d
                inside += 1
                if trust <= 0.0:
                    continue
                x, th = solve_step(p - shoulder, p - el, ax, v / d, d, gain)
                w = trust * d**4
                sw += w
                sx += w * x
                sth += w * th
        # No sample deeper than the clip has it (beyond DEEPER): a hand already deep in a leg is
        # never pushed further in or out through the wrong side. Of the rest, the fewest samples
        # inside a part, then the least push left in all.
        if first is None:
            first = np.maximum(depth, 0.0) + DEEPER
        if np.all(depth <= first) and (best is None or (inside, left) < (best[0], best[1] - 1e-9)):
            best = (inside, left, upper, lower, turn, bend)
        # Pushed less than STOP everywhere: as good as clear (and nothing more to gain).
        if sw <= 0.0 or k == PASSES or deepest < STOP:
            break
        w, th = sx / sw, min(sth / sw, ELBOW_MAX - bend)
        ang = float(np.linalg.norm(w))
        if ang > SHOULDER_MAX - turn:
            w = w * (SHOULDER_MAX - turn) / ang
            ang = SHOULDER_MAX - turn
        if ang < 1e-7 and th < 1e-7:
            break
        if th > 0.0:
            qe = axis_angle(ax, th)
            pts = el + (pts - el) @ quat_mat(qe).T
            lower = qmul(qe, lower)
            bend += th
        if ang > 0.0:
            qs = axis_angle(w / ang, ang)
            r = quat_mat(qs)
            pts = shoulder + (pts - shoulder) @ r.T
            el = shoulder + r @ (el - shoulder)
            upper = qmul(qs, upper)
            lower = qmul(qs, lower)
            turn += ang
    return best[2:]


def clear_arms(fig, chan, shapes, samples):
    """`chan` with each arm cleared, as the client poses it, and each side's (turn, bend) degrees."""
    world = fig.world(chan)
    chan = dict(chan)
    swing = {}
    parts = [(shapes[n], world[fig.index[n]]) for n in PARTS]

    def rot(m):
        r = m[:3, :3]
        return mat_quat(r / np.linalg.norm(r, axis=0))

    for side in ("L", "R"):
        ua = fig.index[f"J_Bip_{side}_UpperArm"]
        la = fig.index[f"J_Bip_{side}_LowerArm"]
        pts = fig.skinned(world, samples[side])
        u, l, turn, bend = clear_arm(world[ua][:3, 3], world[la][:3, 3], rot(world[ua]), rot(world[la]), pts, parts)
        swing[side] = round(math.degrees(turn), 2)
        swing[side + "_bend"] = round(math.degrees(bend), 2)
        if turn == 0.0 and bend == 0.0:
            continue
        # World rotations made local again (node scales are uniform).
        pq = rot(world[fig.parent[ua]])
        chan[(ua, "rotation")] = mat_quat(quat_mat(pq).T @ quat_mat(u))
        chan[(la, "rotation")] = mat_quat(quat_mat(u).T @ quat_mat(l))
        world = fig.world(chan)
    return chan, swing


def mat_quat(m):
    t = np.trace(m)
    if t > 0:
        s = math.sqrt(t + 1.0) * 2
        return np.array([(m[2, 1] - m[1, 2]) / s, (m[0, 2] - m[2, 0]) / s, (m[1, 0] - m[0, 1]) / s, 0.25 * s])
    i = int(np.argmax(np.diag(m)))
    if i == 0:
        s = math.sqrt(1.0 + m[0, 0] - m[1, 1] - m[2, 2]) * 2
        return np.array([0.25 * s, (m[0, 1] + m[1, 0]) / s, (m[0, 2] + m[2, 0]) / s, (m[2, 1] - m[1, 2]) / s])
    if i == 1:
        s = math.sqrt(1.0 + m[1, 1] - m[0, 0] - m[2, 2]) * 2
        return np.array([(m[0, 1] + m[1, 0]) / s, 0.25 * s, (m[1, 2] + m[2, 1]) / s, (m[0, 2] - m[2, 0]) / s])
    s = math.sqrt(1.0 + m[2, 2] - m[0, 0] - m[1, 1]) * 2
    return np.array([(m[0, 2] + m[2, 0]) / s, (m[1, 2] + m[2, 1]) / s, 0.25 * s, (m[1, 0] - m[0, 1]) / s])


# --- Clips -----------------------------------------------------------------------------------


def clip_tracks(path, figure):
    """Each animation's channels by the figure's node index: {(node, path): (times, values)}."""
    doc, buf = read_glb(path)
    names = [n.get("name", "") for n in doc["nodes"]]
    out = {}
    for an in doc.get("animations", []):
        tracks = {}
        end = 0.0
        for ch in an["channels"]:
            path_ = ch["target"]["path"]
            nm = names[ch["target"]["node"]]
            if path_ not in ("rotation", "translation") or nm not in figure.index:
                continue
            s = an["samplers"][ch["sampler"]]
            t = accessor(doc, buf, s["input"])
            v = accessor(doc, buf, s["output"])
            tracks[(figure.index[nm], path_)] = (t, v)
            end = max(end, float(t[-1]))
        out[an.get("name", "?")] = (tracks, end)
    return out


def reach_pose(fig):
    # As the char-found probe wrote it: sin and cos of 41° as quaternion parts, an 82° turn about
    # Z, so the arms hang 8° off the body.
    return {
        (fig.index[f"J_Bip_{side}_UpperArm"], "rotation"): np.array([0.0, 0.0, math.sin(math.radians(sign * 41)), math.cos(math.radians(41))])
        for side, sign in (("L", -1), ("R", 1))
    }


def probe(fig, clips, names, samples_n, clearance):
    cross = Crossings(fig)
    shapes = body_shapes(fig) if clearance else None
    samples = {s: arm_samples(fig, s) for s in ("L", "R")} if clearance else None
    out = {}
    for name in list(names) + ["two_arm_reach"]:
        if name == "two_arm_reach":
            poses = [(1.0, reach_pose(fig))]
        else:
            if name not in clips:
                continue
            tracks, end = clips[name]
            poses = [(float(t), {k: v[int(np.abs(ts - t).argmin())] for k, (ts, v) in tracks.items()}) for t in np.linspace(0, end, samples_n)]
        rows = []
        for t, chan in poses:
            swing = {}
            if clearance:
                chan, swing = clear_arms(fig, chan, shapes, samples)
            posed = fig.skinned(fig.world(chan))
            n, where = cross.count(posed)
            body = sum(c for k, c in where.items() if not k.endswith(("UpperArm", "Shoulder")))
            inside = inside_counts(fig, posed)
            rows.append({"t": round(t, 4), "frame": int(round(t * FPS)), "crossings": n, "body": body, "where": where, "inside": inside, "swing_deg": swing})
        peak = max(rows, key=lambda r: r["crossings"])
        out[name] = {
            "peak": peak["crossings"],
            "peak_frame": peak["frame"],
            "body_peak": max(r["body"] for r in rows),
            "inside_peak": max(r["inside"]["hips"] + r["inside"]["thigh"] for r in rows),
            "inside_peak_all": max(sum(r["inside"].values()) for r in rows),
            "turn_max_deg": max([max([v for k, v in r["swing_deg"].items() if not k.endswith("_bend")], default=0.0) for r in rows]),
            "bend_max_deg": max([max([v for k, v in r["swing_deg"].items() if k.endswith("_bend")], default=0.0) for r in rows]),
            "samples": rows,
        }
    return out


# --- Playing at a frame rate: the client's smoothing in time ------------------------------------


def qinv(q):
    return np.array([-q[0], -q[1], -q[2], q[3]])


def qangle(a, b):
    """The angle (radians) between two rotations, exact for small ones (the client's `ik::gap`)."""
    d = qmul(qinv(a), b)
    return 2.0 * math.atan2(float(np.linalg.norm(d[:3])), abs(float(d[3])))


def qslerp(a, b, t):
    """glam's Quat::slerp: the shorter way, linear when nearly equal."""
    d = float(np.dot(a, b))
    if d < 0.0:
        b, d = -b, -d
    if d > 1.0 - 1e-6:
        r = a + (b - a) * t
        return r / np.linalg.norm(r)
    th = math.acos(d)
    st = math.sin(th)
    return (math.sin((1.0 - t) * th) / st) * a + (math.sin(t * th) / st) * b


def approach(a, t, dt):
    """The client's `ik::approach`: the shown correction `a` moved toward the solved `t` over dt
    seconds, exponentially (ARM_TAU) and at most ARM_RATE_UP * dt while it grows, ARM_RATE * dt
    otherwise."""
    ang = qangle(a, t)
    if ang < 1e-6:
        return t.copy()
    rate = ARM_RATE_UP if qangle(t, np.array([0.0, 0.0, 0.0, 1.0])) > qangle(a, np.array([0.0, 0.0, 0.0, 1.0])) else ARM_RATE
    step = min(ang * (1.0 - math.exp(-dt / ARM_TAU)), rate * dt)
    return t.copy() if step >= ang else qslerp(a, t, step / ang)


def interp(tracks, t):
    """The channels at time t, as Bevy plays a LINEAR glTF clip: translations lerped, rotations
    slerped between the keys either side."""
    out = {}
    for key, (ts, v) in tracks.items():
        i = int(np.searchsorted(ts, t, side="right")) - 1
        if i < 0:
            out[key] = v[0]
            continue
        if i >= len(ts) - 1:
            out[key] = v[-1]
            continue
        u = float((t - ts[i]) / (ts[i + 1] - ts[i]))
        out[key] = qslerp(v[i], v[i + 1], u) if key[1] == "rotation" else v[i] + (v[i + 1] - v[i]) * u
    return out


def play(fig, cross, chans, fps, solver, smooth, sample_frames):
    """Play `chans` (one channel set per frame at `fps`) through `solver` (a module with
    `clear_arms`, `body_shapes`, `arm_samples`; None: no clearance), as the client does each
    frame: the solved correction (each arm bone's local rotation over the clip's), shown through
    `approach` when `smooth`. Returns per-sample-frame rows and the largest frame-to-frame change
    (degrees) of the shown and the solved corrections, per arm bone."""
    ident = np.array([0.0, 0.0, 0.0, 1.0])
    bones = {side: (fig.index[f"J_Bip_{side}_UpperArm"], fig.index[f"J_Bip_{side}_LowerArm"]) for side in "LR"}
    shown = {n: ident for b in bones.values() for n in b}
    prev_solved = dict(shown)
    shapes = solver.body_shapes(fig) if solver else None
    samples = {sd: solver.arm_samples(fig, sd) for sd in "LR"} if solver else None
    step = {f"{sd}_{k}": 0.0 for sd in "LR" for k in ("upper", "lower")}
    raw = dict(step)
    peak = {f"{sd}_{k}": 0.0 for sd in "LR" for k in ("turn", "bend")}
    rows = []
    trace = []
    dt = 1.0 / fps
    for f, chan in enumerate(chans):
        base = lambda n: np.asarray(chan.get((n, "rotation"), fig.nodes[n].get("rotation", [0, 0, 0, 1])), dtype=float)
        posed = dict(chan)
        if solver:
            new, _ = solver.clear_arms(fig, chan, shapes, samples)
            for sd, (ua, la) in bones.items():
                for n, k in ((ua, "upper"), (la, "lower")):
                    solved = qmul(np.asarray(new.get((n, "rotation"), base(n)), dtype=float), qinv(base(n)))
                    solved /= np.linalg.norm(solved)
                    # The first frame starts settled, as a body already in this clip would be.
                    nxt = approach(shown[n], solved, dt) if smooth and f else solved
                    if f:
                        step[f"{sd}_{k}"] = max(step[f"{sd}_{k}"], math.degrees(qangle(nxt, shown[n])))
                        raw[f"{sd}_{k}"] = max(raw[f"{sd}_{k}"], math.degrees(qangle(solved, prev_solved[n])))
                    shown[n], prev_solved[n] = nxt, solved
                    peak[f"{sd}_{'turn' if k == 'upper' else 'bend'}"] = max(peak[f"{sd}_{'turn' if k == 'upper' else 'bend'}"], math.degrees(qangle(nxt, ident)))
                    posed[(n, "rotation")] = qmul(nxt, base(n))
            trace.append([round(math.degrees(qangle(x, ident)), 1) for sd in "LR" for n in bones[sd] for x in (prev_solved[n], shown[n])])
        if f in sample_frames:
            pts = fig.skinned(fig.world(posed))
            n_, where = cross.count(pts)
            body = sum(c for k, c in where.items() if not k.endswith(("UpperArm", "Shoulder")))
            inside = inside_counts(fig, pts)
            swing = {sd: round(math.degrees(qangle(shown[bones[sd][0]], ident)), 2) for sd in "LR"}
            swing.update({sd + "_bend": round(math.degrees(qangle(shown[bones[sd][1]], ident)), 2) for sd in "LR"})
            rows.append({"t": round(f / fps, 4), "frame": f, "crossings": n_, "body": body, "where": where, "inside": inside, "swing_deg": swing})
    return rows, {k: round(v, 3) for k, v in step.items()}, {k: round(v, 3) for k, v in raw.items()}, {k: round(v, 2) for k, v in peak.items()}, trace


def probe_play(fig, clips, names, samples_n, fps, solver, smooth):
    cross = Crossings(fig)
    out = {}
    for name in list(names) + ["two_arm_reach"]:
        if name == "two_arm_reach":
            chans, sample_frames = [reach_pose(fig)], {0}
        else:
            if name not in clips:
                continue
            tracks, end = clips[name]
            n = int(round(end * fps))
            chans = [interp(tracks, min(f / fps, end)) for f in range(n + 1)]
            sample_frames = {int(round(t * fps)) for t in np.linspace(0, end, samples_n)}
        rows, step, raw, peak, trace = play(fig, cross, chans, fps, solver, smooth, sample_frames)
        top = max(rows, key=lambda r: r["crossings"])
        out[name] = {
            "fps": fps,
            "frames": len(chans),
            "peak": top["crossings"],
            "peak_frame": top["frame"],
            "body_peak": max(r["body"] for r in rows),
            "inside_peak": max(r["inside"]["hips"] + r["inside"]["thigh"] for r in rows),
            "inside_peak_all": max(sum(r["inside"].values()) for r in rows),
            "turn_max_deg": max(peak.get("L_turn", 0.0), peak.get("R_turn", 0.0)),
            "bend_max_deg": max(peak.get("L_bend", 0.0), peak.get("R_bend", 0.0)),
            "step_max_deg": max(step.values()) if step else 0.0,
            "solved_step_max_deg": max(raw.values()) if raw else 0.0,
            "step": step,
            "solved_step": raw,
            "peak_deg": peak,
            "samples": rows,
            # Per frame: L upper solved, shown; L lower solved, shown; then R (degrees).
            "trace": trace,
        }
    return out


def circle(r=0.1):
    """A test part: a straight cylinder of radius r from local y 0 to 1."""
    ys = (np.arange(STATIONS) + 0.5) / STATIONS
    return {"y": ys, "c": np.zeros((STATIONS, 2)), "r": np.full((STATIONS, SECTORS), r), "lo": 0.0, "hi": 1.0}


def selftest():
    """The cases the client's tests share (ik.rs `clearance_*`)."""
    shape, m = circle(), np.eye(4)
    # A point 2 cm inside is pushed out along its radius to MARGIN beyond the surface.
    v = push_from(shape, m, m, np.array([0.08, 0.5, 0.0]), MARGIN)
    assert v is not None and abs(v[1]) < 1e-12 and abs(v[2]) < 1e-12
    assert abs(0.08 + v[0] - (0.1 + MARGIN)) < 1e-9, v
    # Within the easing band: pushed less, still out by at least MARGIN.
    p = np.array([0.0, 0.5, 0.1 + MARGIN])
    v = push_from(shape, m, m, p, MARGIN)
    assert v is not None and 0 < v[2] < MARGIN and np.linalg.norm(p + v) >= 0.1 + MARGIN - 1e-12
    assert push_from(shape, m, m, np.array([0.1 + 2 * MARGIN + 1e-6, 0.5, 0.0]), MARGIN) is None
    # Scaled 2x along x in world: the push is in world metres.
    m2 = np.diag([2.0, 1.0, 1.0, 1.0])
    v = push_from(shape, m2, np.linalg.inv(m2), np.array([0.16, 0.5, 0.0]), MARGIN)
    assert abs(0.16 + v[0] - (0.2 + MARGIN)) < 1e-9, v
    # The caps: rounded off over half the smallest radius beyond the ends.
    assert section_at(shape, 1.04)[2].max() < 0.1 and section_at(shape, 1.06) is None
    assert section_at(shape, -0.04)[2].max() < 0.1 and section_at(shape, -0.06) is None
    # Between sectors the radius is interpolated.
    shape["r"][:, 0] = 0.2
    assert abs(radius_at(shape["r"][3], 0.5 * 2 * math.pi / SECTORS) - 0.15) < 1e-12
    shape["r"][:, 0] = 0.1
    # A shoulder above, an arm point inside: the swing takes it out within PASSES.
    sh, el = np.array([0.0, 2.0, 0.0]), np.array([0.0, 1.2, 0.0])
    pt = np.array([0.05, 0.5, 0.0])
    ident = np.array([0.0, 0.0, 0.0, 1.0])
    u, l, turn, bend = clear_arm(sh, el, ident, ident, pt[None], [(shape, m)])
    out = el + quat_mat(l) @ (pt - el)
    out = quat_mat(u) @ (el - sh) + sh + quat_mat(l) @ (pt - el)
    # Clear of the surface by most of the margin (the last pass's easing leaves a little), by a
    # swing the client's test expects to the hundredth of a degree.
    assert math.hypot(out[0], out[2]) > 0.1 + 0.8 * MARGIN, out
    print(f"turn {math.degrees(turn):.4f} deg, bend {math.degrees(bend):.4f} deg, out {math.hypot(out[0], out[2]):.5f} m")
    # Straight below the shoulder, pushed up along the arm: only the elbow can lift it.
    flat = circle()
    flat["c"][:] = 0.0
    m3 = np.eye(4)
    m3[:3, :3] = quat_mat(axis_angle(np.array([0.0, 0.0, 1.0]), math.pi / 2))
    m3[:3, 3] = [0.0, 0.0, 0.0]
    # A horizontal cylinder (local Y along world -X) of radius 0.1 around the line y=0, z=0.
    sh, el = np.array([-0.5, 0.6, 0.0]), np.array([-0.35, 0.33, 0.0])
    pt = np.array([-0.5, 0.08, 0.0])
    u, l, turn, bend = clear_arm(sh, el, ident, ident, pt[None], [(flat, m3)])
    out = quat_mat(u) @ (el - sh) + sh + quat_mat(l) @ (pt - el)
    assert bend > 0.0 and math.hypot(out[1], out[2]) > 0.1 + 0.5 * MARGIN, (turn, bend, out)
    print(f"lift: turn {math.degrees(turn):.4f} deg, bend {math.degrees(bend):.4f} deg, out {out.round(6)}")
    # A point deep inside (a fifth of the radius from the axis) is left be; one a third of the
    # radius from it is half trusted.
    sh, el = np.array([0.0, 2.0, 0.0]), np.array([0.0, 1.2, 0.0])
    _, _, turn, bend = clear_arm(sh, el, ident, ident, np.array([[0.02, 0.5, 0.0]]), [(shape, m)])
    assert turn == 0.0 and bend == 0.0
    _, _, turn, bend = clear_arm(sh, el, ident, ident, np.array([[0.035, 0.5, 0.0]]), [(shape, m)])
    print(f"half trusted: turn {math.degrees(turn):.4f} deg, bend {math.degrees(bend):.4f} deg")
    print("arm_clear self-test: ok")


def main():
    argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else sys.argv[1:]
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("figure", nargs="?")
    ap.add_argument("clips", nargs="?", help="clip file (default: the figure's own animations)")
    ap.add_argument("--clip-file", help="the clip file, as an option")
    ap.add_argument("--clips-list", default=",".join(CLIPS))
    ap.add_argument("--samples", type=int, default=13)
    ap.add_argument("--clearance", action="store_true")
    ap.add_argument("--json")
    ap.add_argument("--fps", type=int, default=0, help="play every frame at this rate (the client's smoothing in time) instead of posing samples alone")
    ap.add_argument("--solver", help="with --fps: another arm_clear.py to take the clearance from (an earlier version, to compare)")
    ap.add_argument("--no-smooth", action="store_true", help="with --fps: show the solved correction as it is")
    ap.add_argument("--self-test", action="store_true")
    a = ap.parse_args(argv)
    if a.self_test:
        selftest()
        return
    fig = Figure(a.figure)
    clips = clip_tracks(a.clip_file or a.clips or a.figure, fig)
    names = [c for c in a.clips_list.split(",") if c]
    if a.fps:
        solver = None
        if a.clearance:
            solver = sys.modules[__name__]
            if a.solver:
                import importlib.util

                spec = importlib.util.spec_from_file_location("arm_clear_other", a.solver)
                solver = importlib.util.module_from_spec(spec)
                spec.loader.exec_module(solver)
        res = probe_play(fig, clips, names, a.samples, a.fps, solver, not a.no_smooth)
    else:
        res = probe(fig, clips, names, a.samples, a.clearance)
    for name, r in res.items():
        step = f"  step {r['step_max_deg']:.2f}°/f (solved {r['solved_step_max_deg']:.2f}°/f)" if "step_max_deg" in r else ""
        print(f"{name:16s} crossings {r['peak']:4d} (frame {r['peak_frame']:3d}), body {r['body_peak']:4d}  inside hips+thigh {r['inside_peak']:4d}, all {r['inside_peak_all']:4d}  turn {r['turn_max_deg']:.1f}° bend {r['bend_max_deg']:.1f}°{step}")
    if a.json:
        json.dump(res, open(a.json, "w"), indent=1)


if __name__ == "__main__":
    main()
