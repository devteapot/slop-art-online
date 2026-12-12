"""Build the foundation's own parametric anime head on a generated body GLB.

    python3 living/tools/blender/found/head.py BODY.glb OUT.glb [--expression Fcl_MTH_A] [--far]
        [--hair short|bob|tail|none] [--hair-set bald=0,...]

The head is one mesh whose every vertex is a function of a parameter set (`BASE`). The body's nine
identity morphs each move those parameters (`MORPHS`), so sex, age and face shape change the skull,
the jaw, the eyes, the nose, the mouth and the brows, not only the head's size. Numpy and Pillow
only: no Blender, no hand step, no file but the body.

How it is built (head units: 1 = chin to crown, +x the character's left, +y up, +z forward):

- **Skin:** a loft of rings from the crown to the neck. Each ring is three points, on the face's
  midline, at the side and on the back's midline, joined by superellipse quarters, so the front
  outline, the profile and the plan are set directly. One ring is the jaw line itself, from the
  chin through the jaw's corner to the nape, so the jaw's edge is a line of the mesh. Columns are
  placed from the eyes' corners; rows from the brows, lids, nose, lips and chin.
- **Openings:** each eye is a window of the grid replaced by rings of quads that end on the lids;
  the mouth likewise ends on the lips' line and continues into a pocket. Lids and lips move by
  moving those lines, so every expression is the same build with another state.
- **Parts:** eye whites and irises set back behind the lids, lashes, lid lines, the mouth's line
  and brows as thin shapes just off the skin, ears as shells.
- **Under the jaw and the neck** are the body's skin material: they shade by their own normals,
  so the jaw's edge is a real change of plane. Their lowest ring is the body's own neck ring.
- **Hair:** hairstyle.py builds a cap and tapered locks on this head's own lattice, once for every
  identity shape, so the hair has the same nine morph targets. The style is `--hair`, or what the
  mix's sex and age pick; `--hair-set` fixes numbers the morphs may then not move.
- **Paint:** the atlas is painted per mix from each texel's place on the head: skin, a top-down
  value gradient, blush, lips, the nose's shade, and an elder's lines.

The file keeps the VRoid conventions the client reads: material name tags, the 15 `Fcl_*`
expressions with VRM groups, `J_Bip_*` bones, and the face's shading data from
living/tools/face_normals.py (flattened normals, head forward, the `.face.png` shadow map).
"""

import argparse
import io
import subprocess
import sys
from array import array
from pathlib import Path

import numpy as np
from PIL import Image, ImageFilter

TOOLS = Path(__file__).resolve().parents[2]
sys.path[:0] = [str(TOOLS), str(TOOLS / "board")]
import glb
import hairstyle as hair
from merge_primitives import append_accessor, read_glb, write_glb

# ------------------------------------------------------------------ parameters
BASE = dict(
    # cranium: an ellipsoid above the brows
    rx=0.338, ry=0.385, rzf=0.385, rzb=0.392, yeq=0.615, zc=-0.06,
    # the face's midline, without the nose
    z_brow=0.332, z_eye=0.312, z_cheek=0.314, z_lip=0.310, z_mouth=0.303, z_crease=0.272,
    z_chin=0.279, chin_z=0.214,
    # the front outline: half widths at the eyes, cheeks and mouth; the jaw's corner
    x_eye=0.318, x_cheek=0.290, x_mouth=0.238, gx=0.200, gy=0.165, gz=0.03,
    jaw_ey=1.7, jaw_ez=1.2, chin_w=0.035,
    # eyes
    ecx=0.136, ecy=0.440, ea=0.069, ehu=0.041, ehl=0.029, etilt=0.004, eround=2.3, epeak=-0.05,
    iris=0.60, lash=0.85, wing=0.45, crease=1.0,
    # nose
    nose_y=0.296, nose_h=0.062, nose_w=0.028,
    # mouth
    my=0.170, mw=0.064, lip=0.009, mcorner=0.004,
    # brows
    brow_dy=0.036, brow_t=0.0085, brow_arch=0.010, brow_tilt=0.003, brow_in=0.006, brow_w=1.0,
    # soft tissue
    ridge=0.0, socket=0.010, cheek=0.0, cheekbone=0.0, jowl=0.0, temple=0.0, chin_bump=0.0,
    underchin=0.0, ear=1.0,
    # paint
    blush=0.16, lips=0.5, age=0.0, stubble=0.0, pale=0.0, shade=1.0,
)
# What each of the body's identity morphs adds to the parameters.
MORPHS = {
    "Sex_Female": dict(
        ehu=0.013, ehl=0.004, ea=0.004, etilt=0.009, iris=0.02, lash=0.6, wing=0.55, ecy=-0.008, gx=-0.022,
        gy=0.014, chin_w=-0.022, jaw_ey=0.1, nose_h=-0.014, nose_w=-0.004, nose_y=-0.004, mw=-0.005,
        lip=0.004, brow_t=-0.0035, brow_arch=0.007, brow_dy=0.008, cheek=0.009, x_cheek=-0.006,
        blush=0.12, lips=0.5, x_mouth=-0.008, z_chin=-0.004, rx=-0.004,
    ),
    "Sex_Male": dict(
        ehu=-0.009, ehl=-0.005, ea=-0.002, etilt=-0.002, iris=-0.04, lash=-0.3, wing=-0.25, crease=-0.4,
        brow_w=0.18,
        ecy=0.012, gx=0.016, gy=-0.010, jaw_ey=0.1, chin_w=0.034, z_chin=0.004, chin_z=0.004,
        chin_bump=0.002, nose_h=0.012, nose_w=0.007, nose_y=-0.004, my=-0.008, mw=0.006,
        lip=-0.003, brow_t=0.0045, brow_dy=-0.012, brow_arch=-0.006, brow_tilt=-0.003,
        ridge=0.022, socket=0.008, cheek=-0.006, cheekbone=0.006, x_mouth=0.008, blush=-0.11,
        lips=-0.35, stubble=0.5, z_brow=0.006,
    ),
    "Age_Child": dict(
        ecy=-0.030, ecx=0.004, ea=0.007, ehu=0.014, ehl=0.010, iris=0.06, eround=0.3, lash=-0.1, wing=-0.15,
        nose_h=-0.022, nose_w=-0.002, nose_y=-0.036, my=-0.030, mw=-0.008, gx=0.012, gy=0.018,
        jaw_ey=-0.35, chin_w=0.0, z_chin=-0.014, chin_z=-0.018, cheek=0.024, x_cheek=0.012,
        x_mouth=0.014, brow_t=-0.002, brow_dy=0.002, rx=0.008, rzf=0.01, z_brow=-0.004,
        socket=-0.004, blush=0.2, lip=-0.002, z_eye=0.002,
    ),
    "Age_Elder": dict(
        ehu=-0.014, ehl=-0.001, etilt=-0.009, ea=-0.004, iris=-0.04, lash=-0.35, wing=-0.3, crease=0.8,
        shade=0.6,
        cheek=-0.026, cheekbone=0.014, temple=0.014, nose_h=0.022, nose_y=-0.020, nose_w=0.008,
        ear=0.36, jowl=0.020, gy=-0.012, jaw_ey=-0.2, mw=0.004, lip=-0.006, mcorner=-0.009,
        brow_dy=-0.006, brow_tilt=-0.006, brow_t=0.001, socket=0.012, ridge=0.012, age=1.0,
        pale=1.0, blush=-0.12, lips=-0.4, underchin=0.014, x_cheek=-0.006, z_cheek=-0.006,
        # the profile of age: the lips fall back, the chin and the brow stay, the eyes sink
        z_lip=-0.009, z_mouth=-0.009, z_crease=0.003, z_chin=0.0, chin_bump=0.003, z_eye=-0.006,
    ),
    "Build_Heavy": dict(cheek=0.014, gx=0.016, x_mouth=0.012, underchin=0.016, jowl=0.006),
    "Build_Slim": dict(cheek=-0.008, gx=-0.008, x_mouth=-0.006, cheekbone=0.004),
    "Face_Round": dict(gx=0.02, x_cheek=0.012, x_mouth=0.012, gy=0.01, jaw_ey=-0.3, cheek=0.008, z_chin=-0.006),
    "Face_Long": dict(rx=-0.012, x_eye=-0.012, x_cheek=-0.014, x_mouth=-0.012, gx=-0.012, ecy=0.012, my=-0.008, nose_h=0.004),
    "Jaw_Square": dict(gx=0.028, gy=-0.025, jaw_ey=0.4, chin_w=0.045, z_chin=0.006, chin_z=0.006, x_mouth=0.012),
}
# Eye and brow colours (sRGB), and what the morphs move them toward.
IRIS = np.array([86, 140, 112.0])
IRIS_TO = {"Sex_Female": [124, 96, 70], "Sex_Male": [78, 104, 132], "Age_Elder": [128, 138, 142], "Age_Child": [70, 132, 168]}
BROW = np.array([74, 50, 40.0])
BROW_TO = {"Age_Elder": [124, 120, 116], "Sex_Male": [52, 38, 32]}
SKIN = np.array([232, 189, 165.0])  # the body's skin, cage.py MATERIALS

# Expressions: VRoid's names in the order the earlier face carried them, and the face's state.
EXPRESSIONS = {
    "Fcl_EYE_Close": dict(blinkL=1, blinkR=1),
    "Fcl_EYE_Close_L": dict(blinkL=1),
    "Fcl_EYE_Close_R": dict(blinkR=1),
    "Fcl_EYE_Joy": dict(joyL=1, joyR=1),
    "Fcl_MTH_A": dict(open=1.0),
    "Fcl_MTH_I": dict(open=0.2, wide=0.9),
    "Fcl_MTH_U": dict(open=0.25, narrow=1.0),
    "Fcl_MTH_E": dict(open=0.5, wide=0.5),
    "Fcl_MTH_O": dict(open=0.7, narrow=0.7),
    "Fcl_MTH_Fun": dict(smile=1.0),
    "Fcl_MTH_Sorrow": dict(frown=1.0),
    "Fcl_BRW_Angry": dict(b_angry=1.0),
    "Fcl_BRW_Sorrow": dict(b_sorrow=1.0),
    "Fcl_BRW_Surprised": dict(b_surprised=1.0),
    "Fcl_BRW_Fun": dict(b_fun=1.0),
}
# ------------------------------------------------------------------ topology
NW = 8  # column spans across an eye's window
C_IN, C_OUT = 3, 3 + NW  # half-column indices of the window's sides
C_SIDE, C_BACK = C_OUT + 6, C_OUT + 6 + 16  # the side meridian and the back midline
NK = 2 * C_BACK + 1  # vertices in a ring: the back seam twice (the atlas is cut there)
MC = 5  # the mouth's window reaches this many columns either side of the midline
DOME = (9, 18, 27, 36, 45, 54, 63, 72, 81)
R_EQ = len(DOME)
R_BROW, R_WT, R_WM, R_WB, R_CHEEK, R_TIPU, R_TIP, R_TIPL, R_NBASE, R_LT, R_LM, R_LB, R_CREASE, R_CHIN, R_CUP, R_JAW = range(R_EQ + 1, R_EQ + 17)
R_UJ, R_THROAT, R_NECK = R_JAW + 1, R_JAW + 2, R_JAW + 3
NR = R_NECK + 1
MX, MY = 0.022, 0.022  # the eye window's margin round the lids
MLIP = 0.034  # the mouth window's rows above and under the lips' line
PATCH_T = (0.0, 0.42, 0.76, 1.0)  # an eye's rings from the window to the lid
N_EYE = 2 * (NW + 1) + 2
N_MOUTH = 2 * (2 * MC + 1) + 2
LASH_N = 17
BROW_N = 9
EAR_N = 14  # points round an ear
EAR_R = (1.0, 0.985, 0.9, 0.7, 0.42)  # an ear's rings in its swatch: root, rim's back and front, fold, bowl


def far_detail():
    """The far head: the same build on a coarser lattice (fewer columns, dome rings, lid rings and
    line segments). Every feature row stays, so the silhouette, the atlas and the expressions match
    the near head's."""
    global NW, C_IN, C_OUT, C_SIDE, C_BACK, NK, DOME, R_EQ, NR, PATCH_T, N_EYE, LASH_N, BROW_N, EAR_N, MC, N_MOUTH
    global R_BROW, R_WT, R_WM, R_WB, R_CHEEK, R_TIPU, R_TIP, R_TIPL, R_NBASE, R_LT, R_LM, R_LB, R_CREASE, R_CHIN, R_CUP, R_JAW
    global R_UJ, R_THROAT, R_NECK
    NW = 4
    C_IN, C_OUT = 3, 3 + NW
    C_SIDE, C_BACK = C_OUT + 3, C_OUT + 3 + 7
    NK = 2 * C_BACK + 1
    DOME = (20, 40, 60, 78)
    R_EQ = len(DOME)
    R_BROW, R_WT, R_WM, R_WB, R_CHEEK, R_TIPU, R_TIP, R_TIPL, R_NBASE, R_LT, R_LM, R_LB, R_CREASE, R_CHIN, R_CUP, R_JAW = range(R_EQ + 1, R_EQ + 17)
    R_UJ, R_THROAT, R_NECK = R_JAW + 1, R_JAW + 2, R_JAW + 3
    NR = R_NECK + 1
    PATCH_T = (0.0, 0.6, 1.0)
    N_EYE = 2 * (NW + 1) + 2
    LASH_N, BROW_N, EAR_N = 7, 5, 8
    MC = 4
    N_MOUTH = 2 * (2 * MC + 1) + 2


class Params(dict):
    __getattr__ = dict.__getitem__


def params(mix):
    p = Params(BASE)
    for name, w in mix.items():
        for k, v in MORPHS.get(name, {}).items():
            p[k] += w * v
    return p


def sstep(x):
    x = np.clip(x, 0.0, 1.0)
    return x * x * (3 - 2 * x)


def lerp(a, b, t):
    return a + (b - a) * t


def half_thetas(P):
    xi, xo = P.ecx - P.ea - MX, P.ecx + P.ea + MX
    xs = np.r_[0, 0.32 * xi, 0.68 * xi, np.linspace(xi, xo, NW + 1)]
    th = np.arcsin(xs / P.x_eye)
    side = np.linspace(th[-1], np.pi / 2, C_SIDE - C_OUT + 1)[1:]
    back = np.linspace(np.pi / 2, np.pi, C_BACK - C_SIDE + 1)[1:]
    return np.r_[th, side, back]


def ring_table(P):
    """Each head ring's midline front (y, z), side (x, y, z), midline back (y, z) and exponents."""
    rows = []
    for a in np.radians(DOME):
        s, c = np.sin(a), np.cos(a)
        y = P.yeq + P.ry * c
        rows.append((y, P.zc + P.rzf * s**0.9, P.rx * s**0.85, y, P.zc, y - 0.02 * s, P.zc - P.rzb * s**0.9, 1.0, 1.0))
    wt, wb = P.ecy + P.ehu + MY, P.ecy - P.ehl - MY
    y_cheek = (wb + P.nose_y) / 2 + 0.004
    cheek = (y_cheek, P.z_cheek, lerp(P.x_eye, P.x_cheek, 0.7), y_cheek + 0.045, -0.012, 0.355, -0.41, 0.6, 0.62)
    tip = (P.nose_y, P.z_cheek, P.x_cheek, P.nose_y + 0.05, -0.005, 0.32, -0.385, 0.6, 0.64)
    nbase = (P.nose_y - 0.036, lerp(P.z_cheek, P.z_lip, 0.5), lerp(P.x_cheek, P.x_mouth, 0.3), P.nose_y + 0.02, 0.0, 0.29, -0.355, 0.6, 0.66)
    between = lambda a, b, t: tuple(lerp(np.array(a), np.array(b), t))
    rows += [
        (P.yeq, P.zc + P.rzf, P.rx, P.yeq, P.zc, P.yeq - 0.015, P.zc - P.rzb, 0.8, 0.85),
        (wt + 0.04, P.z_brow, lerp(P.rx, P.x_eye, 0.3), wt + 0.052, -0.05, 0.545, -0.478, 0.6, 0.72),
        (wt, lerp(P.z_brow, P.z_eye, 0.75), lerp(P.rx, P.x_eye, 0.7), wt + 0.02, -0.04, 0.49, -0.47, 0.6, 0.65),
        (P.ecy, P.z_eye, P.x_eye, P.ecy + 0.03, -0.03, 0.44, -0.455, 0.6, 0.62),
        (wb, P.z_eye, lerp(P.x_eye, P.x_cheek, 0.3), wb + 0.038, -0.022, 0.395, -0.435, 0.6, 0.62),
        cheek,
        # three rows round the nose's tip, so its point is a curve
        between(cheek, tip, 1 - 0.014 / (y_cheek - P.nose_y)),
        tip,
        between(tip, nbase, 0.014 / 0.036),
        nbase,
        (P.my + MLIP, P.z_lip, lerp(P.x_cheek, P.x_mouth, 0.7), P.my + MLIP + 0.055, 0.008, 0.265, -0.33, 0.6, 0.70),
        (P.my, P.z_mouth, P.x_mouth, P.my + 0.057, 0.012, 0.245, -0.305, 0.7, 0.74),
        (P.my - MLIP, lerp(P.z_mouth, P.z_crease, 0.45), lerp(P.x_mouth, P.gx, 0.35), lerp(P.my + 0.057, P.gy, 0.3), 0.016, 0.228, -0.283, 0.8, 0.78),
        (P.my * 0.62, P.z_crease, lerp(P.x_mouth, P.gx, 0.6), lerp(P.my + 0.057, P.gy, 0.55), 0.02, 0.212, -0.262, 1.0, 0.85),
        (P.my * 0.36, P.z_chin, lerp(P.x_mouth, P.gx, 0.8), lerp(P.my + 0.057, P.gy, 0.78), 0.025, 0.200, -0.246, 1.15, 0.95),
        # the chin's cup: the turn from the chin's front to the under-jaw is spread over two rows
        (P.my * 0.13, lerp(P.z_chin, P.chin_z, 0.36), lerp(P.x_mouth, P.gx, 0.93), lerp(P.my + 0.057, P.gy, 0.93), 0.028, 0.192, -0.235, 1.4, 1.1),
        (0.0, P.chin_z, P.gx, P.gy, P.gz, 0.185, -0.225, P.jaw_ey, P.jaw_ez),
    ]
    rows = np.array(rows)
    # The back of the skull, drawn for a 0.42 back radius, follows the cranium's own.
    rows[R_EQ + 1 :, 6] *= (P.rzb - P.zc) / 0.48
    return rows


def ring_points(th, row, chin_w=0.0, tuck=0.0):
    yF, zF, a, yS, zS, yB, zB, ey, ez = row
    s, c = np.sin(th), np.cos(th)
    cf, cb = np.clip(c, 0, 1), np.clip(-c, 0, 1)
    # A flat run at the chin: the row leaves the midline's height only past `chin_w`.
    t0 = np.arcsin(min(chin_w / a, 0.9))
    cy = np.cos(np.clip((th - t0) / (np.pi / 2 - t0), 0, 1) * np.pi / 2)
    front = th <= np.pi / 2
    # Behind the jaw the lower rings narrow toward the neck: the skull's base turns under.
    x = a * np.where(front, s, s * (1 - tuck) + tuck * s**7)
    y = np.where(front, yS + (yF - yS) * cy**ey, yS + (yB - yS) * cb**2)
    z = np.where(front, zS + (zF - zS) * cf**ez, zS + (zB - zS) * cb**0.95)
    return np.stack([x, y, z], -1)


def features(P, p):
    """The nose, lips, brow ridge, sockets and soft tissue, as a displacement of the loft."""
    x, y, z = p[..., 0], p[..., 1], p[..., 2]
    ax = abs(x)
    front = sstep((z - 0.08) / 0.12)
    wt = P.ecy + P.ehu + MY
    top = P.ecy + 0.035
    t = np.clip((y - P.nose_y) / (top - P.nose_y), 0, 1)
    up = (1 - (np.sqrt(t * t + 0.012) - 0.11)) ** 1.25 * (1 - sstep((t - 0.7) / 0.3))  # the bridge, turning over at the tip
    h = np.where(y >= P.nose_y, P.nose_h * np.minimum(up, 1.0), P.nose_h * (1 - sstep((P.nose_y - y) / 0.042)))
    sig = lerp(P.nose_w, P.nose_w * 0.62, t)
    dz = h * np.exp(-((ax / sig) ** 1.7))
    dz += P.lip * np.exp(-(((y - P.my - 0.015) / 0.012) ** 2) - (x / (P.mw * 0.95)) ** 2)
    dz += 1.25 * P.lip * np.exp(-(((y - P.my + 0.017) / 0.013) ** 2) - (x / (P.mw * 0.8)) ** 2)
    dz += P.ridge * np.exp(-(((y - wt - 0.018) / 0.028) ** 2)) * sstep((ax - 0.015) / 0.05) * (1 - sstep((ax - 0.2) / 0.1))
    dz -= P.socket * np.exp(-(((ax - P.ecx) / 0.09) ** 2) - ((y - P.ecy) / 0.055) ** 2)
    dz += P.chin_bump * np.exp(-((x / 0.075) ** 2) - ((y - 0.055) / 0.04) ** 2)
    dr = P.cheek * np.exp(-(((ax - 0.2) / 0.085) ** 2) - ((y - P.nose_y + 0.02) / 0.075) ** 2)
    dr += P.cheekbone * np.exp(-(((ax - 0.24) / 0.06) ** 2) - ((y - P.ecy + 0.065) / 0.035) ** 2)
    dr += P.jowl * np.exp(-(((ax - 0.17) / 0.06) ** 2) - ((y - 0.075) / 0.05) ** 2)
    dr -= P.temple * np.exp(-(((ax - 0.3) / 0.06) ** 2) - ((y - P.ecy - 0.09) / 0.06) ** 2)
    rad = np.stack([x, np.zeros_like(x), np.maximum(z, 0.0)], -1)
    rad /= np.maximum(np.linalg.norm(rad, axis=-1, keepdims=True), 1e-9)
    d = rad * (dr * sstep((z + 0.05) / 0.1))[..., None]
    d[..., 2] += dz * front
    return d


def ring_sampler(ring):
    """The body's neck ring (head units) as a function of the angle round it."""
    c = ring.mean(0)
    ang = np.arctan2(ring[:, 0] - c[0], ring[:, 2] - c[2])
    order = np.argsort(ang)
    ang, pts = ang[order], ring[order]
    ang = np.r_[ang[-1] - 2 * np.pi, ang, ang[0] + 2 * np.pi]
    pts = np.vstack([pts[-1:], pts, pts[:1]])

    def at(theta):
        return np.stack([np.interp(theta, ang, pts[:, k]) for k in range(3)], -1), c

    return at


def quadric(pts):
    x, y, z = pts.reshape(-1, 3).T
    A = np.stack([np.ones_like(x), x, y, x * x, x * y, y * y], -1)
    co = np.linalg.lstsq(A, z, rcond=None)[0]
    return lambda x, y: co[0] + co[1] * x + co[2] * y + co[3] * x * x + co[4] * x * y + co[5] * y * y


def surface(pts):
    """The skin's depth under front-view points, from the lattice's own vertices (the quadric of a
    patch misses the brow ridge)."""
    px, py, pz = pts.reshape(-1, 3).T

    def at(x, y):
        w = 1 / (((x[:, None] - px) ** 2 + (y[:, None] - py) ** 2) ** 2 + 1e-9)
        return (w * pz).sum(1) / w.sum(1)

    return at


def facets(patch):
    """The depth of a lattice patch's own triangles under front-view points: the nearer of a
    quad's two ways of being cut, so what is seated on it clears the drawn skin on any lattice.
    NaN where no triangle lies under a point."""
    a, b, c, d = patch[:-1, :-1], patch[1:, :-1], patch[1:, 1:], patch[:-1, 1:]
    tris = np.concatenate([np.stack(t, -2).reshape(-1, 3, 3) for t in ((a, b, c), (a, c, d), (a, b, d), (b, c, d))])
    p0, e1, e2 = tris[:, 0, :2], tris[:, 1, :2] - tris[:, 0, :2], tris[:, 2, :2] - tris[:, 0, :2]
    det = e1[:, 0] * e2[:, 1] - e1[:, 1] * e2[:, 0]
    det = np.where(np.abs(det) < 1e-12, np.nan, det)

    def at(x, y):
        q = np.stack([x, y], -1)[:, None] - p0
        u = (q[..., 0] * e2[:, 1] - q[..., 1] * e2[:, 0]) / det
        v = (q[..., 1] * e1[:, 0] - q[..., 0] * e1[:, 1]) / det
        z = tris[:, 0, 2] + u * (tris[:, 1, 2] - tris[:, 0, 2]) + v * (tris[:, 2, 2] - tris[:, 0, 2])
        z = np.where((u >= -1e-6) & (v >= -1e-6) & (u + v <= 1 + 1e-6), z, -np.inf)
        z = z.max(1)
        return np.where(np.isfinite(z), z, np.nan)

    return at


def jaw_weight(P, p):
    x, y, z = p[..., 0], p[..., 1], p[..., 2]
    return (1 - sstep((y - (P.my - 0.03)) / 0.03)) * (1 - sstep((abs(x) - P.mw * 1.1) / 0.16)) * sstep(z / 0.12)


def jaw_turn(p, w, amount):
    """Turn points about the jaw's hinge by `amount` (1 = the open mouth of "a")."""
    a = np.radians(8.5) * amount
    c = np.array([0.0, 0.33, -0.02])
    q = p - c
    r = q.copy()
    # the chin goes down and back
    r[..., 1] = q[..., 1] * np.cos(a) - q[..., 2] * np.sin(a)
    r[..., 2] = q[..., 2] * np.cos(a) + q[..., 1] * np.sin(a)
    return p + (r + c - p) * w[..., None]


def build(P, ring, E=None):
    """Every vertex of the head for parameters P, the body's neck ring and an expression state.
    Returns a dict of arrays in head units; `topology()` gives the triangles."""
    E = {"blinkL": 0, "blinkR": 0, "joyL": 0, "joyR": 0, "open": 0, "wide": 0, "narrow": 0, "smile": 0,
         "frown": 0, "b_angry": 0, "b_sorrow": 0, "b_surprised": 0, "b_fun": 0} | (E or {})
    th = half_thetas(P)
    table = ring_table(P)
    half = np.zeros((NR, C_BACK + 1, 3))
    # The neck: rings that follow the body's own ring, and one between them and the jaw.
    at = ring_sampler(ring)
    base, centre = at(th)
    for r, (grow, dy) in ((R_THROAT, (1.06, (0.03 - P.underchin, 0.1, 0.105))), (R_NECK, (1.02, (0.012, 0.05, 0.055)))):
        c = np.cos(th)
        # wider than the body's ring at the sides and back; at the front the throat runs straight
        # up from the body, or its top would show as a second bump under the chin
        g = lerp(grow, 0.985, np.clip(c, 0, 1) ** 2)[:, None]
        p = centre + (base - centre) * np.concatenate([g, np.ones_like(g), g], 1)
        p[:, 1] += np.where(c >= 0, lerp(dy[1], dy[0], c * c), lerp(dy[1], dy[2], c * c))
        half[r] = p
    # The skull's base meets the nape: under the ears the back of each ring closes on the neck's
    # own back, so the occiput runs into the neck without a shelf.
    nape = half[R_THROAT, -1]
    table[R_JAW, 5] = min(table[R_JAW, 5], lerp(nape[1], table[R_CUP, 5], 0.55))
    for r in range(R_WB + 1, R_JAW + 1):
        # by height, not by row: the lowest rows lie close together and run straight into the neck
        w = sstep((table[R_WB, 5] - table[r, 5]) / (table[R_WB, 5] - table[R_JAW, 5])) ** 1.3
        table[r, 6] = lerp(table[r, 6], nape[2] - 0.003, w)
    for r, row in enumerate(table):
        chin = P.chin_w * {R_JAW: 1.0, R_CUP: 0.85, R_CHIN: 0.55}.get(r, 0.0)
        half[r] = ring_points(th, row, chin, 0.42 * sstep((r - R_WB) / (R_JAW - R_WB)))
    # Under the jaw: at the front it runs back near the jaw's height before the throat drops away.
    fr = np.clip(np.cos(th), 0, 1) ** 2
    half[R_UJ] = lerp(half[R_JAW], half[R_THROAT], lerp(0.42, 0.62, fr)[:, None])
    half[R_UJ, :, 1] = lerp(half[R_JAW, :, 1], half[R_THROAT, :, 1], lerp(0.5, 0.1, fr)) - P.underchin * fr
    half0 = half.copy()
    face = slice(R_BROW, R_JAW)
    half[face] += features(P, half[face])
    half[R_JAW] += features(P, half[R_JAW]) * [1, 0, 0.5]
    mirror = half[:, ::-1] * [-1, 1, 1]
    grid = np.concatenate([mirror, half[:, 1:]], 1)  # k = C_BACK - h on the right, C_BACK + h on the left
    grid0 = np.concatenate([half0[:, ::-1] * [-1, 1, 1], half0[:, 1:]], 1)
    pole = np.array([0.0, P.yeq + P.ry, P.zc - 0.02])
    # Expressions that move the skin: the jaw.
    grid = jaw_turn(grid, jaw_weight(P, grid), E["open"])
    out = {"grid": grid, "pole": np.tile(pole, (NK, 1))}

    # ---- eyes
    whites, irises, lash, eye_rings = [], [], [], []
    u_top = -np.cos(np.pi * (np.arange(NW + 1) + 1) / (NW + 2))

    def lids(u, blink, joy):
        span = (1 - np.abs(u) ** P.eround) ** (1 / P.eround)
        up = P.ecy + P.etilt * u + P.ehu * span * (1 + P.epeak * u)
        lo = P.ecy + P.etilt * u - P.ehl * (1 - np.abs(u) ** 2.6) ** (1 / 1.9)
        shut = P.ecy + P.etilt * u - 0.55 * P.ehl * (1 - u * u) ** 0.8
        glad = P.ecy + 0.3 * max(P.etilt, 0.0) * u + 0.021 * (1 - u * u) - 0.008  # ^ ^
        up = lerp(lerp(up, shut, blink), glad, joy)
        lo = lerp(lerp(lo, shut, blink), glad, joy)  # the lids meet: no slit when shut
        return up, np.minimum(lo, up)

    for side, blink, joy in ((1, E["blinkL"], E["joyL"]), (-1, E["blinkR"], E["joyR"])):
        cols = [C_BACK + side * c for c in range(C_IN, C_OUT + 1)]
        window = grid[R_WT : R_WB + 1][:, cols]
        Q = quadric(grid[R_BROW : R_WB + 1][:, [C_BACK + side * c for c in range(C_IN - 1, C_OUT + 2)]])
        boundary = np.vstack([window[1, :1], window[0], window[1, -1:], window[2, ::-1]])
        up, lo = lids(u_top, blink, joy)
        cu, cl = lids(np.array([-1.0, 1.0]), blink, joy)
        ex = lambda u: side * (P.ecx + P.ea * u)
        rim = np.vstack([
            [[ex(-1.0), cu[0]]], np.stack([ex(u_top), up], -1), [[ex(1.0), cu[1]]], np.stack([ex(u_top[::-1]), lo[::-1]], -1),
        ])
        rings = [boundary]
        for t in PATCH_T[1:]:
            xy = lerp(boundary[:, :2], rim, t)
            rings.append(np.c_[xy, Q(xy[:, 0], xy[:, 1])])
        # The eye's own plane, behind the lids: it meets the skin at the outer corner and turns
        # less far aside than the face does, so the inner corner is set deep. Seen from across
        # the nose the iris then sits toward the viewer, and the far eye keeps the near eye's gaze.
        cx0, xo = np.array([side * P.ecx]), np.array([side * (P.ecx + P.ea)])
        cy0, h = np.array([P.ecy]), 1e-3
        sx = (Q(cx0 + h, cy0) - Q(cx0 - h, cy0)) / (2 * h)
        sy = (Q(cx0, cy0 + h) - Q(cx0, cy0 - h)) / (2 * h)
        plane = lambda x, y: np.minimum(Q(x, y), Q(xo, cy0) + EYE_FLAT * sx * (x - xo) + sy * (y - P.ecy))
        wall = rings[-1].copy()
        wall[:, 2] = np.minimum(wall[:, 2] - 0.012, plane(wall[:, 0], wall[:, 1]) - 0.0072)
        rings.append(wall)
        eye_rings.append(np.array(rings[1:]))
        # the white and the iris
        gx = side * np.linspace(P.ecx - P.ea - 0.014, P.ecx + P.ea + 0.014, 6)
        gy = np.linspace(P.ecy - P.ehl - 0.014, P.ecy + P.ehu + 0.014, 5)
        X, Y = np.meshgrid(gx, gy)
        whites.append(np.stack([X, Y, plane(X, Y) - 0.0052], -1).reshape(-1, 3))
        a = np.linspace(0, 2 * np.pi, 17)[:-1]
        irx = P.iris * P.ea
        iry = max(irx, (P.ehu + P.ehl) / 1.62)  # tall enough to reach the lower lid: no white under it
        cx, cy = side * P.ecx, P.ecy + P.ehu - 0.62 * iry
        ix, iy = np.r_[cx, cx + irx * np.cos(a)], np.r_[cy, cy + iry * np.sin(a)]
        irises.append(np.stack([ix, iy, plane(ix, iy) - 0.0038], -1))
        # lashes: the upper lash with its wing, the lower lash's outer half, the lid's crease
        u = np.linspace(-1, 1, LASH_N)
        yu, yl = lids(u, blink, joy)
        pu = np.stack([ex(u), yu], -1)
        tan = np.gradient(pu, axis=0)
        nrm = np.stack([-tan[:, 1], tan[:, 0]], -1) * side
        nrm /= np.linalg.norm(nrm, axis=1, keepdims=True)
        thick = P.lash * (0.0035 + 0.0135 * sstep((u + 1.05) / 1.25)) * (1 - 0.4 * sstep((u - 0.78) / 0.22))
        inner, outer = pu - nrm * 0.0025, pu + nrm * thick[:, None]
        wing = max(P.wing, 0.05) * (1 - 0.6 * max(blink, joy))
        tip = pu[-1] + [side * 0.030 * wing, 0.017 * wing + 0.3 * P.etilt]
        ul = np.linspace(-0.15, 1, 8)
        _, ylo = lids(ul, blink, joy)
        pl = np.stack([ex(ul), ylo], -1)
        lthick = P.lash * 0.0032 * sstep((ul + 0.15) / 0.5)
        uc = np.linspace(-0.75, 0.9, 8)
        yc, _ = lids(uc, 0, 0)
        pc = np.stack([ex(uc), yc + (0.013 + 0.006 * (1 - uc * uc)) * (1 - 0.5 * max(blink, joy))], -1)
        cth = 0.0016 * P.crease * (1 - uc * uc * 0.7)
        pts = np.vstack([inner, outer, [tip], pl + [0, 0.001], pl - np.c_[np.zeros(8), lthick], pc - np.c_[np.zeros(8), cth], pc + np.c_[np.zeros(8), cth]])
        # off the skin by less toward the outer end, so the tips do not stand out of the outline
        seat = lambda v: 0.0035 - 0.0023 * sstep((v - 0.45) / 0.55)
        off = np.r_[seat(u), seat(u), 0.0012, seat(ul), seat(ul), np.full(16, 0.0035)]
        lash.append(np.c_[pts, Q(pts[:, 0], pts[:, 1]) + off])
    out["eye_rings"] = np.array(eye_rings)
    out["white"] = np.vstack(whites)
    out["iris"] = np.vstack(irises)

    # ---- brows
    brows = []
    for side in (1, -1):
        patch = grid[R_EQ : R_WB + 1][:, [C_BACK + side * c for c in range(0, C_OUT + 4)]]
        Q, F = surface(patch), facets(patch)
        u = np.linspace(-1, 1, BROW_N)
        x0 = -P.ea * 1.02 - P.brow_in
        x = P.ecx + x0 + (P.ea * 1.22 - x0) * P.brow_w * (u + 1) / 2
        y = P.ecy + P.ehu + P.brow_dy + P.brow_arch * (1 - u * u) + P.brow_tilt * u - 0.004 * sstep((u - 0.3) / 0.7)
        inn, outr = sstep((0.2 - u) / 1.2), sstep((u + 0.2) / 1.2)
        y += E["b_angry"] * (-0.038 * inn + 0.014 * outr) + E["b_sorrow"] * (0.028 * inn - 0.014 * outr)
        y += E["b_surprised"] * (0.034 + 0.016 * (1 - u * u) + 0.008 * inn) + E["b_fun"] * (0.010 + 0.008 * (1 - u * u))
        x += E["b_angry"] * -0.014 * inn
        t = P.brow_t * (0.35 + 0.65 * sstep((u + 1.25) / 0.6)) * (1 - 0.72 * np.clip((u + 0.1) / 1.1, 0, 1) ** 1.3)
        pts = np.vstack([np.stack([side * x, y - t], -1), np.stack([side * x, y + t], -1)])
        off = np.tile(0.005 - 0.0024 * sstep((u - 0.1) / 0.9), 2)  # the tail lies closer to the skin
        # Seated on the lattice's own triangles where they stand in front of its smoothed depth:
        # round the temple the smoothed depth falls behind them and the tail would sink.
        smooth = Q(pts[:, 0], pts[:, 1])
        brows.append(np.c_[pts, np.fmax(smooth, F(pts[:, 0], pts[:, 1])) + off])
    out["brow"] = np.vstack(brows)

    # ---- mouth
    cols = [C_BACK + c for c in range(-MC, MC + 1)]
    win0 = grid0[R_LT : R_LB + 1][:, cols]
    win = grid[R_LT : R_LB + 1][:, cols]
    boundary = np.vstack([win[1, :1], win[0], win[1, -1:], win[2, ::-1]])
    s_top = -np.cos(np.pi * (np.arange(2 * MC + 1) + 1) / (2 * MC + 2))
    s_all = np.r_[-1.0, s_top, 1.0, s_top[::-1]]
    upper = np.r_[True, np.ones(2 * MC + 1, bool), True, np.zeros(2 * MC + 1, bool)]
    corner = np.abs(s_all) == 1
    scale = 1 + 0.18 * E["wide"] - 0.45 * E["narrow"] + 0.12 * E["smile"] + 0.1 * E["open"] * (1 - E["narrow"]) - 0.04 * E["frown"]
    lx = P.mw * s_all * scale
    mid = win0[1]
    ly = np.interp(lx, mid[:, 0], mid[:, 1]) + P.mcorner * s_all**2
    lz = np.interp(lx, mid[:, 0], mid[:, 2])
    line0 = np.stack([lx, ly, lz], -1)
    line = line0 + features(P, line0)
    line[:, 1] += (E["smile"] * 0.024 - E["frown"] * 0.022) * s_all**2 - 0.004 * E["smile"] * (1 - s_all**2)
    line[:, 2] += 0.014 * E["narrow"] * (1 - s_all**2) - 0.006 * (E["smile"] + E["wide"]) * s_all**2
    lift = (0.004 * E["open"] + 0.008 * E["narrow"] * (1 if E["open"] else 0)) * (1 - s_all**2)
    drop = np.where(upper, 0.0, (1 - np.abs(s_all) ** 2.2) ** 0.55) * np.where(corner, 0.0, 1.0)
    line[:, 1] += np.where(upper & ~corner, lift, 0.0)
    line = jaw_turn(line, drop, E["open"])
    line[:, 1] -= np.where(~upper, 0.006 * E["narrow"] * (1 - s_all**2) * (1 if E["open"] else 0), 0)
    ring1 = lerp(boundary, line, 0.55)
    b0 = np.vstack([win0[1, :1], win0[0], win0[1, -1:], win0[2, ::-1]])
    mid0 = lerp(b0, line0, 0.55)
    ring1 = ring1 - lerp(features(P, b0), features(P, line0), 0.55) + features(P, mid0)
    inner = line - [0, 0, 0.02]
    spread = np.where(upper, 0.02, -0.03) * np.where(corner, 0.0, 1.0)
    bag = line0 + features(P, line0)
    bag = jaw_turn(bag, np.where(upper, 0.0, 1.0) * np.where(corner, 0.5, 1.0), E["open"])
    bag = bag + np.stack([np.zeros_like(spread), spread, np.full_like(spread, -0.075)], -1)
    bag[:, 0] *= 0.9
    back = np.array([[0.0, P.my - 0.005 - 0.02 * E["open"], bag[:, 2].min() - 0.02]])
    out["mouth"] = np.vstack([ring1, line, inner, bag, back])
    # The upper teeth: a strip hung behind the upper lip, hidden by the lower lip until it drops.
    top = inner[: 2 * MC + 3] * [0.82, 1, 1] + [0, 0.002, 0.004]
    tooth = 0.016 * (1 - 0.8 * np.abs(s_all[: 2 * MC + 3]) ** 3)
    out["teeth"] = np.vstack([top, top - np.c_[np.zeros(len(top)), tooth, np.zeros(len(top))]])
    mu = np.linspace(-1, 1, 11)
    ml = np.stack([np.interp(mu, s_all[: 2 * MC + 3], line[: 2 * MC + 3, k]) for k in range(3)], -1)
    mt = 0.0026 * (1 - np.abs(mu) ** 2.5) + 0.0006
    out["mline"] = np.vstack([ml + np.c_[np.zeros(11), mt, np.full(11, 0.003)], ml + np.c_[np.zeros(11), -mt * 0.6, np.full(11, 0.003)]])
    out["lash"] = np.vstack(lash)

    # ---- ears: a shell from the head out to the rim, the rim's rolled edge, the fold inside it
    # and the bowl. The outline is wider at the top, narrows to the lobe and leans back.
    ears = []
    a = 2 * np.pi * np.arange(EAR_N) / EAR_N  # 0 at the back edge, pi/2 at the top
    sa, ca = np.sin(a), np.cos(a)
    for side in (1, -1):
        ey = (P.ecy + P.nose_y) / 2 + 0.008
        hh, ww = 0.098 * P.ear, 0.05 * (0.7 + 0.3 * P.ear)
        oy = hh * sa * np.where(sa < 0, 0.9, 1.0)
        oz = -ww * ca * (0.78 + 0.22 * sa) - 0.016 * sa  # narrow at the lobe; the top leans back
        cz = -0.045
        xs = np.interp(ey + oy, table[::-1, 3], table[::-1, 2])  # the head's half width at that height
        back = sstep((ca + 1) / 2 * 1.15)  # 1 at the back edge, 0 where the ear meets the cheek
        up, down = np.clip(sa, 0, 1), np.clip(-sa, 0, 1)
        flare = 0.007 + 0.034 * back * (1 - 0.72 * up**2 - 0.35 * down**2)  # widest at mid height
        curl = 0.007 * up * back  # the upper rim rolls forward and in
        ring = lambda k, dx, dy=0.0, dz=0.0: np.stack([xs + dx, ey + dy + oy * k, cz + dz + oz * k], -1)
        e = np.vstack([
            ring(0.66, -0.014, dz=0.012),  # the root, inside the head
            ring(1.0, flare, dz=-0.007 * (1 + ca)),  # the rim's back edge
            ring(0.95, flare + 0.0045 - curl, dz=-0.004 * (1 + ca) + curl),  # the rim's front edge
            ring(0.74, flare * 0.66 - curl, dy=-0.004, dz=0.002 + curl),  # the fold under the rim
            ring(0.44, flare * 0.16, dy=-0.008, dz=0.008),  # the bowl
            [[xs.mean() - 0.003, ey - 0.008, cz + 0.014]],
        ])
        ears.append(e * [side, 1, 1])
    out["ear"] = np.vstack(ears)
    return out


def topology():
    """Triangles of every part, as index arrays into the arrays of `build` (see `assemble`)."""
    quads = []

    def gid(r, k):
        return NK + r * NK + k  # after the pole's row

    eye_cells, mouth_cells = set(), set()
    for side in (1, -1):
        for c in range(C_IN, C_OUT):
            k = C_BACK + side * c if side > 0 else C_BACK - c - 1
            eye_cells |= {(R_WT, k), (R_WM, k)}
    for c in range(-MC, MC):
        mouth_cells |= {(R_LT, C_BACK + c), (R_LM, C_BACK + c)}
    face_t, neck_t = [], []
    for k in range(NK - 1):
        face_t.append((k, gid(0, k), gid(0, k + 1)))
    for r in range(NR - 1):
        for k in range(NK - 1):
            if (r, k) in eye_cells or (r, k) in mouth_cells:
                continue
            a, b, c, d = gid(r, k), gid(r + 1, k), gid(r + 1, k + 1), gid(r, k + 1)
            if r < R_JAW:
                face_t.extend([(a, b, c), (a, c, d)])
            else:
                o = NK + R_JAW * NK
                neck_t.extend([(a - o, b - o, c - o), (a - o, c - o, d - o)])
    return face_t, neck_t


def loop_quads(a, b, flip=False):
    """Triangles between two loops of the same length."""
    n = len(a)
    t = []
    for j in range(n):
        q = (j + 1) % n
        t += [(a[j], b[j], b[q]), (a[j], b[q], a[q])] if not flip else [(a[j], b[q], b[j]), (a[j], a[q], b[q])]
    return t


class Mesh:
    """One primitive: positions per state are filled by `assemble`."""

    def __init__(self):
        self.v, self.uv, self.tris, self.color = [], [], [], None


def assemble(parts):
    """Lay the parts of one `build` out as the primitives' vertex arrays."""
    g = parts["grid"].reshape(-1, 3)
    er = parts["eye_rings"]
    skin = np.vstack([parts["pole"], g[: (R_JAW + 1) * NK], er.reshape(-1, 3), parts["mouth"], parts["teeth"], parts["ear"]])
    neck = g[R_JAW * NK :]
    return {"skin": skin, "neck": neck, "white": parts["white"], "iris": parts["iris"],
            "line": np.vstack([parts["lash"], parts["mline"]]), "brow": parts["brow"]}


def indices():
    """Triangle lists per primitive and the skin's atlas coordinates' sources."""
    face_t, neck_t = topology()
    skin_t = list(face_t)
    n_grid = NK + (R_JAW + 1) * NK
    gid = lambda r, k: NK + r * NK + k
    # eyes: rings from the window's edge to the lid and back into the socket
    for e, side in enumerate((1, -1)):
        cols = [C_BACK + side * c for c in range(C_IN, C_OUT + 1)]
        boundary = [gid(R_WM, cols[0])] + [gid(R_WT, k) for k in cols] + [gid(R_WM, cols[-1])] + [gid(R_WB, k) for k in cols[::-1]]
        prev = boundary
        for i in range(len(PATCH_T)):
            cur = [n_grid + (e * len(PATCH_T) + i) * N_EYE + j for j in range(N_EYE)]
            skin_t += loop_quads(prev, cur, flip=side < 0)
            prev = cur
    n_eye = n_grid + 2 * len(PATCH_T) * N_EYE
    cols = [C_BACK + c for c in range(-MC, MC + 1)]
    boundary = [gid(R_LM, cols[0])] + [gid(R_LT, k) for k in cols] + [gid(R_LM, cols[-1])] + [gid(R_LB, k) for k in cols[::-1]]
    prev = boundary
    for i in range(4):
        cur = [n_eye + i * N_MOUTH + j for j in range(N_MOUTH)]
        skin_t += loop_quads(prev, cur, flip=False)
        prev = cur
    back = n_eye + 4 * N_MOUTH
    for j in range(N_MOUTH):
        skin_t.append((prev[j], back, prev[(j + 1) % N_MOUTH]))
    n_mouth = back + 1
    nt = 2 * MC + 3
    for j in range(nt - 1):
        a, b, c, d = n_mouth + j, n_mouth + j + 1, n_mouth + nt + j + 1, n_mouth + nt + j
        skin_t += [(a, c, b), (a, d, c)]
    n_teeth = n_mouth + 2 * nt
    per_ear = len(EAR_R) * EAR_N + 1
    for e in range(2):
        o = n_teeth + e * per_ear
        rings = [list(range(o + i * EAR_N, o + (i + 1) * EAR_N)) for i in range(len(EAR_R))]
        for i in range(len(EAR_R) - 1):
            skin_t += loop_quads(rings[i], rings[i + 1], flip=e == 0)
        pit = o + per_ear - 1
        for j in range(EAR_N):
            q = (j + 1) % EAR_N
            skin_t.append((rings[-1][j], pit, rings[-1][q]) if e == 1 else (rings[-1][j], rings[-1][q], pit))
    white_t, iris_t = [], []
    for e in range(2):
        o = e * 30
        for r in range(4):
            for c in range(5):
                a, b, cc, d = o + r * 6 + c, o + r * 6 + c + 1, o + (r + 1) * 6 + c + 1, o + (r + 1) * 6 + c
                white_t += [(a, b, cc), (a, cc, d)] if e == 0 else [(a, cc, b), (a, d, cc)]
        o = e * 17
        for j in range(16):
            iris_t.append((o, o + 1 + j, o + 1 + (j + 1) % 16))
    line_t, brow_t = [], []
    per = 2 * LASH_N + 1 + 32
    for e in range(2):
        o = e * per
        f = e == 0
        strip = lambda a, b, n: [t for j in range(n - 1) for t in (((a + j, b + j, b + j + 1), (a + j, b + j + 1, a + j + 1)) if not f else ((a + j, b + j + 1, b + j), (a + j, a + j + 1, b + j + 1)))]
        line_t += strip(o, o + LASH_N, LASH_N)
        tip = o + 2 * LASH_N
        line_t.append((o + LASH_N - 1, o + 2 * LASH_N - 1, tip) if not f else (o + LASH_N - 1, tip, o + 2 * LASH_N - 1))
        line_t += strip(o + 2 * LASH_N + 9, o + 2 * LASH_N + 1, 8)
        line_t += strip(o + 2 * LASH_N + 17, o + 2 * LASH_N + 25, 8)
    o = 2 * per
    line_t += [t for j in range(10) for t in ((o + 11 + j, o + j + 1, o + j), (o + 11 + j, o + 12 + j, o + j + 1))]
    for e in range(2):
        o = e * 2 * BROW_N
        for j in range(BROW_N - 1):
            a, b, c, d = o + j, o + j + 1, o + BROW_N + j + 1, o + BROW_N + j
            brow_t += [(a, b, c), (a, c, d)] if e == 0 else [(a, c, b), (a, d, c)]
    return {"skin": np.array(skin_t), "neck": np.array(neck_t), "white": np.array(white_t), "iris": np.array(iris_t),
            "line": np.array(line_t), "brow": np.array(brow_t)}


# ------------------------------------------------------------------ atlas
ATLAS = 1024
SKIN_V = (0.13, 0.99)  # the skin's rows in the atlas (v up); swatches lie under it
SW_MOUTH, SW_WHITE, SW_EAR, SW_INK = (0.02, 0.22), (0.27, 0.50), (0.55, 0.75), (0.80, 0.98)


def skin_uv(P, parts):
    """Atlas coordinates (v up) of the skin primitive's vertices."""
    g = parts["grid"]
    mid = g[R_WM]
    step = np.linalg.norm(np.diff(mid, axis=0), axis=1)
    h = np.abs(np.arange(NK - 1) + 0.5 - C_BACK)
    step *= np.where(h < C_OUT, 3.0, np.where(h < C_SIDE, 1.6, 0.6))
    u = np.r_[0, np.cumsum(step)] / step.sum()
    front = np.vstack([parts["pole"][C_BACK], g[: R_JAW + 1, C_BACK]])
    dv = np.linalg.norm(np.diff(front, axis=0), axis=1)
    dv *= np.where(np.arange(len(dv)) > R_EQ, 2.0, 1.0)
    v = SKIN_V[1] - (SKIN_V[1] - SKIN_V[0]) * np.r_[0, np.cumsum(dv)] / dv.sum()
    U, V = np.meshgrid(u, v)
    grid_uv = np.stack([U, V], -1)  # rows: the pole, then rings 0..R_JAW
    uv = [grid_uv.reshape(-1, 2)]
    gu = lambda r, k: grid_uv[r + 1, k]

    def window_uv(rows, cols, loop_xy, pts):
        """Map front-view points into a window's atlas rectangle by their place in it."""
        x0, x1 = g[rows[1], cols[0], 0], g[rows[1], cols[-1], 0]
        y0, y1 = g[rows[2], cols].mean(0)[1], g[rows[0], cols].mean(0)[1]
        fx, fy = (pts[:, 0] - x0) / (x1 - x0), (pts[:, 1] - y0) / (y1 - y0)
        a, b = gu(rows[2], cols[0]), gu(rows[0], cols[-1])
        return np.stack([lerp(a[0], b[0], fx), lerp(a[1], b[1], fy)], -1)

    er = parts["eye_rings"]
    for e, side in enumerate((1, -1)):
        cols = [C_BACK + side * c for c in range(C_IN, C_OUT + 1)]
        for i in range(len(PATCH_T)):
            uv.append(window_uv((R_WT, R_WM, R_WB), cols, None, er[e, i]))
        # the socket's wall takes the lid's own texels
    m = parts["mouth"]
    cols = [C_BACK + c for c in range(-MC, MC + 1)]
    uv.append(window_uv((R_LT, R_LM, R_LB), cols, None, m[: 2 * N_MOUTH]))
    s = np.r_[0.5, np.linspace(0, 1, 2 * MC + 1), 0.5, np.linspace(1, 0, 2 * MC + 1)]
    upper = np.r_[True, np.ones(2 * MC + 1, bool), True, np.zeros(2 * MC + 1, bool)]
    sw = lambda fx, fy, box: np.stack([lerp(box[0], box[1], fx), lerp(0.012, 0.11, fy)], -1)
    uv.append(sw(s, np.full(len(s), 0.8), SW_MOUTH))  # the lips' inner wall: lighter
    uv.append(sw(s, np.where(upper, 0.95, 0.15), SW_MOUTH))  # the pocket: dark above, the tongue below
    uv.append(sw(np.array([0.5]), np.array([0.95]), SW_MOUTH))
    ts = np.linspace(0.15, 0.85, 2 * MC + 3)
    uv.append(np.vstack([sw(ts, np.full(len(ts), 0.42), SW_WHITE), sw(ts, np.full(len(ts), 0.16), SW_WHITE)]))  # teeth
    a = 2 * np.pi * np.arange(EAR_N) / EAR_N
    for e in range(2):
        for rad in EAR_R:
            uv.append(sw(0.5 - 0.5 * rad * np.cos(a), 0.5 + 0.5 * rad * np.sin(a), SW_EAR))
        uv.append(sw(np.array([0.5]), np.array([0.5]), SW_EAR))
    return np.vstack(uv)


def white_uv():
    X, Y = np.meshgrid(np.linspace(0, 1, 6), np.linspace(0, 1, 5))
    one = np.stack([lerp(SW_WHITE[0], SW_WHITE[1], X), lerp(0.012, 0.11, Y)], -1).reshape(-1, 2)
    return np.vstack([one, one])


def iris_uv():
    a = np.linspace(0, 2 * np.pi, 17)[:-1]
    one = np.vstack([[0.5, 0.5], np.stack([0.5 + 0.5 * np.cos(a), 0.5 + 0.5 * np.sin(a)], -1)])
    return np.vstack([one, one])


def raster(uv, tris, attr, size):
    """Per-texel attribute by barycentric interpolation (uv with v up), and the covered mask."""
    out = np.zeros((size, size, attr.shape[1]))
    mask = np.zeros((size, size), bool)
    px = np.stack([uv[:, 0] * size, (1 - uv[:, 1]) * size], -1)
    for t in tris:
        p = px[t]
        lo = np.maximum(np.floor(p.min(0)).astype(int) - 1, 0)
        hi = np.minimum(np.ceil(p.max(0)).astype(int) + 1, size)
        if (hi <= lo).any():
            continue
        X, Y = np.meshgrid(np.arange(lo[0], hi[0]) + 0.5, np.arange(lo[1], hi[1]) + 0.5)
        d = (p[1, 0] - p[0, 0]) * (p[2, 1] - p[0, 1]) - (p[2, 0] - p[0, 0]) * (p[1, 1] - p[0, 1])
        if abs(d) < 1e-9:
            continue
        b1 = ((X - p[0, 0]) * (p[2, 1] - p[0, 1]) - (p[2, 0] - p[0, 0]) * (Y - p[0, 1])) / d
        b2 = ((p[1, 0] - p[0, 0]) * (Y - p[0, 1]) - (X - p[0, 0]) * (p[1, 1] - p[0, 1])) / d
        b0 = 1 - b1 - b2
        inside = (b0 >= -0.03) & (b1 >= -0.03) & (b2 >= -0.03)
        if not inside.any():
            continue
        val = b0[..., None] * attr[t[0]] + b1[..., None] * attr[t[1]] + b2[..., None] * attr[t[2]]
        sub = out[lo[1] : hi[1], lo[0] : hi[0]]
        sub[inside] = val[inside]
        mask[lo[1] : hi[1], lo[0] : hi[0]] |= inside
    return out, mask


def seg(x, y, a, b):
    """Distance from texels (x, y) to the segment a-b."""
    ax, ay, bx, by = *a, *b
    dx, dy = bx - ax, by - ay
    t = np.clip(((x - ax) * dx + (y - ay) * dy) / (dx * dx + dy * dy + 1e-12), 0, 1)
    return np.hypot(x - ax - t * dx, y - ay - t * dy)


def curve(x, y, pts):
    return np.min([seg(x, y, pts[i], pts[i + 1]) for i in range(len(pts) - 1)], axis=0)


def paint_atlas(P, pos, mask):
    """The skin's picture from each texel's place on the head (head units)."""
    x, y, z = pos[..., 0], pos[..., 1], pos[..., 2]
    ax = np.abs(x)
    front = sstep((z - 0.02) / 0.12)
    skin = lerp(SKIN, np.array([226, 196, 180.0]), 0.45 * P.pale)
    shade = skin * [0.84, 0.66, 0.62]
    deep = skin * [0.66, 0.45, 0.42]
    col = np.ones(pos.shape[:2] + (3,)) * skin
    col *= (0.95 + 0.075 * np.clip(y, 0, 1))[..., None]

    def blend(colour, alpha):
        nonlocal col
        col = col + (np.asarray(colour, float) - col) * np.clip(alpha, 0, 1)[..., None]

    g = lambda d, s: np.exp(-((d / s) ** 2))
    # blush, the lids' shade, the nose, the lips
    blend([236, 140, 128], P.blush * g(ax - 0.185, 0.07) * g(y - P.nose_y - 0.04, 0.042) * front)
    q = ((ax - P.ecx) / (P.ea + 0.03)) ** 2 + ((y - P.ecy - 0.012) / (P.ehu + 0.026)) ** 2
    blend(shade, 0.30 * P.shade * np.exp(-np.maximum(q - 0.55, 0) * 3.2) * front)
    blend(shade, 0.55 * g(x, 0.024) * g(y - P.nose_y + 0.027, 0.010) * front)
    blend(deep, 0.5 * g(curve(ax, y, [(0.0, P.nose_y - 0.033), (0.014, P.nose_y - 0.03)]), 0.0026) * front)
    blend(shade, 0.16 * g(ax - 0.034, 0.011) * sstep((y - P.nose_y + 0.02) / 0.02) * (1 - sstep((y - P.nose_y - 0.05) / 0.05)) * front)
    blend([255, 236, 224], 0.20 * g(x, 0.007) * sstep((y - P.nose_y) / 0.02) * (1 - sstep((y - P.ecy + 0.02) / 0.04)) * front)
    lipc = lerp(skin, np.array([214, 112, 108.0]), 0.75)
    blend(lipc, P.lips * 0.85 * g(x, P.mw * 0.72) * g(y - P.my + 0.019, 0.013) * front)
    blend(lipc, P.lips * 0.7 * g(x, P.mw * 0.85) * g(y - P.my - 0.009, 0.008) * front)
    blend(shade, 0.22 * g(x, 0.05) * g(y - P.my + 0.052, 0.011) * front)
    # under the brow and beside the nose's root: the socket
    blend(shade, 0.12 * P.shade * g(ax - 0.05, 0.03) * g(y - P.ecy - 0.02, 0.035) * front)
    if P.stubble > 0:
        beard = sstep((P.nose_y - 0.03 - y) / 0.04) * sstep((z - 0.02) / 0.1) * (1 - 0.7 * g(x, P.mw) * g(y - P.my, 0.03))
        blend([168, 150, 150], 0.16 * P.stubble * beard)
        blend(shade, 0.14 * P.stubble * g(ax - 0.21, 0.05) * g(y - P.nose_y + 0.05, 0.07) * front)
    # the mouth's corners: a touch of shade
    blend(shade, 0.4 * g(np.hypot(ax - P.mw * 0.98, y - P.my - P.mcorner), 0.0065) * front)
    if P.age > 0:
        a = P.age
        ink = deep

        def stroke(pts, width, alpha, where=front, px=ax):
            """A crease that tapers to both ends: `pts` is its path."""
            pts = np.asarray(pts, float)
            n = len(pts) - 1
            best = np.zeros_like(x)
            for i in range(n):
                taper = np.sin(np.pi * (i + 0.5) / n) ** 0.7
                best = np.maximum(best, taper * g(seg(px, y, pts[i], pts[i + 1]), width * (0.55 + 0.45 * taper)))
            blend(ink, alpha * a * best * where)

        # the forehead: two uneven creases, each broken once, not ruled lines
        brow_top = P.ecy + P.ehu + MY
        for y0, x0, x1, gap, wob in ((0.118, -0.125, 0.105, 0.03, 1.0), (0.088, -0.075, 0.13, -0.045, -0.8)):
            for xa, xb in ((x0, gap - 0.012), (gap + 0.012, x1)):
                xs_ = np.linspace(xa, xb, 7)
                stroke(np.stack([xs_, brow_top + y0 + 0.007 * wob * np.cos(xs_ * 11) - 0.05 * xs_**2 / 0.13], -1), 0.0034, 0.62, px=x)
        stroke([(0.02, P.ecy + 0.06), (0.024, P.ecy + 0.08), (0.023, P.ecy + 0.098)], 0.0028, 0.4)
        # crow's feet, the bag under the eye, the fold from the nose and the one from the mouth
        ox, oy = P.ecx + P.ea + 0.012, P.ecy + P.etilt
        for dy, ln in ((0.016, 0.04), (-0.006, 0.046), (-0.026, 0.034)):
            stroke([(ox, oy + dy * 0.25), (ox + ln * 0.5, oy + dy * 0.7), (ox + ln, oy + dy * 1.25)], 0.0026, 0.4, where=sstep((z - 0.0) / 0.1))
        bag = [(P.ecx - P.ea * 0.75, P.ecy - P.ehl - 0.014), (P.ecx - P.ea * 0.3, P.ecy - P.ehl - 0.027), (P.ecx + P.ea * 0.2, P.ecy - P.ehl - 0.03), (P.ecx + P.ea * 0.8, P.ecy - P.ehl - 0.014)]
        stroke(bag, 0.0032, 0.48)
        blend(shade, 0.34 * a * g(ax - P.ecx, P.ea * 0.9) * g(y - P.ecy + P.ehl + 0.014, 0.012) * front)
        fold = [(0.034, P.nose_y - 0.002), (0.05, P.nose_y - 0.03), (0.07, P.nose_y - 0.062), (P.mw + 0.026, P.my + 0.022), (P.mw + 0.03, P.my - 0.012)]
        stroke(fold, 0.0036, 0.55)
        stroke([(P.mw + 0.004, P.my - 0.012), (P.mw + 0.014, P.my - 0.04), (P.mw + 0.016, P.my - 0.066)], 0.003, 0.36)
        # the hollows of the cheek and the temple
        blend(skin * [0.8, 0.67, 0.63], 0.34 * a * g(ax - 0.2, 0.05) * g(y - P.nose_y + 0.025, 0.07) * sstep((z - 0.0) / 0.1))
        blend(shade, 0.24 * a * g(ax - 0.29, 0.04) * g(y - P.ecy - 0.09, 0.05))
        rng = np.random.default_rng(7)
        for _ in range(7):
            sx, sy = rng.uniform(0.1, 0.3), rng.uniform(P.nose_y - 0.03, P.ecy + 0.2)
            sgn = rng.choice([-1, 1])
            blend([190, 140, 112], 0.28 * a * g(np.hypot(x - sgn * sx, y - sy), rng.uniform(0.004, 0.008)) * sstep(z / 0.1))
    col[~mask] = skin
    # the swatches under the skin: the mouth's inside, the eye's white, the ear
    yy, xx = np.mgrid[0:ATLAS, 0:ATLAS]
    u, v = (xx + 0.5) / ATLAS, 1 - (yy + 0.5) / ATLAS
    strip = v < 0.125
    fy = np.clip((v - 0.012) / 0.098, 0, 1)
    lash = lerp(np.array([40, 26, 24.0]), np.array([120, 112, 108.0]), 0.4 * min(P.age, 1))
    for box, fn in ((SW_MOUTH, "mouth"), (SW_WHITE, "white"), (SW_EAR, "ear"), (SW_INK, "ink")):
        inb = strip & (u > box[0] - 0.02) & (u < box[1] + 0.02)
        fx = np.clip((u - box[0]) / (box[1] - box[0]), 0, 1)
        if fn == "mouth":
            c = lerp(np.array([206, 112, 110.0]), np.array([92, 34, 38.0]), sstep((fy - 0.3) / 0.25)[..., None])
            c = lerp(c, np.array([212, 128, 122.0]), (sstep((fy - 0.68) / 0.06) * (1 - sstep((fy - 0.86) / 0.05)))[..., None])
        elif fn == "white":
            arch = 0.66 + 0.12 * (2 * fx - 1) ** 2
            c = lerp(np.array([247, 245, 242.0]), np.array([198, 200, 218.0]), sstep((fy - arch) / 0.05)[..., None])
        elif fn == "ink":  # the lashes, the lid's crease, the mouth's line
            c = np.where((fx < 1 / 3)[..., None], lash, np.where((fx < 2 / 3)[..., None], skin * [0.74, 0.52, 0.45], skin * [0.56, 0.3, 0.3]))
        else:
            r = np.hypot(2 * fx - 1, 2 * fy - 1)
            c = lerp(lerp(skin, shade, 0.62), skin, sstep((r - 0.74) / 0.07)[..., None])
            c = lerp(lerp(skin, deep, 0.62), c, sstep((r - 0.38) / 0.08)[..., None])
        col[inb] = c[inb]
    return np.clip(col, 0, 255).astype(np.uint8)


def paint_iris(colour, size=192):
    yy, xx = np.mgrid[0:size, 0:size]
    x, y = (xx + 0.5) / size * 2 - 1, 1 - (yy + 0.5) / size * 2
    r = np.hypot(x, y)
    ang = np.arctan2(y, x)
    c = np.asarray(colour, float)
    col = np.ones((size, size, 3)) * lerp(c * 0.55, c * 1.25, sstep((0.55 - y) / 1.3)[..., None])
    rays = 0.5 + 0.5 * np.sin(ang * 23) * np.sin(ang * 7 + 1.3)
    col *= (1 - 0.10 * rays * sstep((r - 0.3) / 0.3))[..., None]
    col = lerp(col, c * 0.3, (sstep((r - 0.80) / 0.12))[..., None])  # the dark rim
    col = lerp(col, c * 0.28, (0.8 * sstep((y + 0.05) / 0.6))[..., None])  # the lid's shadow
    col = lerp(col, np.array([24, 20, 26.0]), (1 - sstep((r - 0.30) / 0.05))[..., None])  # the pupil
    col = lerp(col, c * 1.6 + 30, (0.5 * (1 - sstep((np.hypot(x, y + 0.55) - 0.25) / 0.2)))[..., None])  # the lit lower crescent
    for hx, hy, hr in ((-0.34, 0.24, 0.2), (0.3, -0.42, 0.085)):
        col = lerp(col, np.array([255, 255, 255.0]), (1 - sstep((np.hypot(x - hx, y - hy) - hr) / 0.03))[..., None])
    return np.clip(col, 0, 255).astype(np.uint8)


def png_bytes(a):
    b = io.BytesIO()
    Image.fromarray(a).save(b, "PNG", optimize=True)
    return b.getvalue()


# ------------------------------------------------------------------ the file
def normals(v, tris):
    """Smooth normals, welding vertices that share a position."""
    key = np.round(v, 6)
    _, inv = np.unique(key, axis=0, return_inverse=True)
    inv = inv.ravel()
    fn = np.cross(v[tris[:, 1]] - v[tris[:, 0]], v[tris[:, 2]] - v[tris[:, 0]])
    acc = np.zeros((inv.max() + 1, 3))
    for i in range(3):
        np.add.at(acc, inv[tris[:, i]], fn)
    n = acc[inv]
    return n / np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-12)


EYE_FLAT = 0.7  # the eye plane's turn aside, as a share of the face's own at the eye
CROWN_LIFT = 0.55  # how far the back of the skull's lighting normals lean up


def designed_normals(p, geometric, keep=0.15, own_from=None):
    """The head's lighting normals (head units): those of an upright, nearly cylindrical proxy
    for the face, so the toon step sweeps across it as the light turns and a high sun does not
    shade the chin, and of an ellipsoid for the cranium. `keep` is the share of the surface's
    own normals."""
    q = (p - [0.0, 0.45, -0.03]) / np.array([0.46, 0.5, 0.40]) ** 2
    q[:, 1] *= lerp(0.3, 1.0, sstep((p[:, 1] - 0.52) / 0.2))  # a cylinder for the face, an ellipsoid above the brow
    q[:, 1] = np.where(q[:, 1] < 0, q[:, 1] * 0.3, q[:, 1])  # the lower face barely turns down
    q /= np.maximum(np.linalg.norm(q, axis=1, keepdims=True), 1e-9)
    # The whole skull shades by this one proxy, so no edge marks where the face's lighting ends.
    # Round the back its normals lean up: a high sun lights the cranium whole, and the shade
    # begins low on the occiput, where the neck's own shade takes over. The nape itself keeps
    # the surface's normals, as the neck below it does.
    back = sstep((-0.02 - p[:, 2]) / 0.24)
    q[:, 1] += CROWN_LIFT * back * sstep((p[:, 1] - 0.16) / 0.34)
    q /= np.maximum(np.linalg.norm(q, axis=1, keepdims=True), 1e-9)
    own = np.clip(keep + back * (1 - sstep((p[:, 1] - 0.10) / 0.24)), 0, 1)
    if own_from is not None:
        own[own_from:] = np.maximum(own[own_from:], 0.45)  # the ears
    own = own[:, None]
    n = q * (1 - own) + geometric * own
    return n / np.maximum(np.linalg.norm(n, axis=1, keepdims=True), 1e-9)


def close_shadow_map(png, P, posmap, mask):
    """Close the face's shadow shape over the temple and behind the ear.

    The map (face_normals.py) says up to which horizontal light angle each texel stays lit, and
    was made for a face under hair. On a whole skull it shades the far half from the cheek round
    to the back's midline and straight over the crown, so a bald head is cut in two down its
    back. Here the crown and the back of the head stay lit by the map, and the face's shade ends
    in one curve above the temple and behind the ear."""
    img = Image.open(png).convert("RGB")
    n = img.size[0]
    th = np.asarray(img, dtype=np.float64) / 255
    k = ATLAS // n
    pos, known = posmap[k // 2 :: k, k // 2 :: k], mask[k // 2 :: k, k // 2 :: k]
    # an arc about the cheek: over the temple, down behind the ear
    d = np.hypot(np.maximum(pos[..., 1] - (P.ecy - 0.06), 0) / 0.34, np.maximum(0.12 - pos[..., 2], 0) / 0.26)
    w = np.where(known, sstep((d - 0.5) / 0.5), 0.0)
    # texels beside the chart take their neighbours' share, so filtering at its edge reads no step
    for _ in range(8):
        spread = np.max([np.roll(w, d, a) for a in (0, 1) for d in (-1, 1)], axis=0)
        w = np.where(known, w, np.maximum(w, spread))
        known = known | (spread > 0)
    th[..., :2] += (1 - th[..., :2]) * w[..., None]
    Image.fromarray(np.round(th * 255).astype(np.uint8)).save(png)


def fit(source, output, expression=None, style=None, far=False, hair_fixed=None):
    doc, buf = read_glb(source)
    body = doc["meshes"][0]
    names = body["extras"]["targetNames"]
    mix = dict(zip(names, body["weights"]))
    joints = [doc["nodes"][i]["name"] for i in doc["skins"][0]["joints"]]
    head_j, neck_j = joints.index("J_Bip_C_Head"), joints.index("J_Bip_C_Neck")

    def acc(v, typ, ct=5126):
        return append_accessor(doc, buf, array({5126: "f", 5123: "H"}[ct], np.asarray(v).ravel()), ct, typ, False)

    # Remove the placeholder head; keep its bounds for each identity shape and the neck's ring.
    samples = [[] for _ in range(len(names) + 2)]
    whole = [[] for _ in range(len(names) + 1)]  # the body's vertices per identity shape, for the hair to clear
    remaining = []
    for prim in body["primitives"]:
        at = prim["attributes"]
        pos = glb.accessor(doc, buf, at["POSITION"]).copy()
        whole[0].append(pos)
        for i, t in enumerate(prim["targets"]):
            whole[i + 1].append(pos + glb.accessor(doc, buf, t["POSITION"]))
        ids = glb.accessor(doc, buf, at["JOINTS_0"]).copy()
        wt = glb.accessor(doc, buf, at["WEIGHTS_0"]).copy()
        head = ids[np.arange(len(pos)), wt.argmax(1)] == head_j
        # A raised collar can share head rotation. Only skin belongs to
        # the disposable head or can define the replacement's bounds.
        if head.any() and doc["materials"][prim["material"]]["name"].endswith("_SKIN"):
            deltas = [glb.accessor(doc, buf, t["POSITION"]).copy() for t in prim["targets"]]
            samples[0].append(pos[head])
            for i, d in enumerate(deltas):
                samples[i + 1].append(pos[head] + d[head])
            samples[-1].append(pos[head] + sum(mix[n] * d[head] for n, d in zip(names, deltas)))
            tris = glb.accessor(doc, buf, prim["indices"]).reshape(-1, 3).copy()
            removed = head[tris].all(1)
            kept = tris[~removed]
            if not len(kept):
                continue
            if prim["material"] == 0:
                edges = lambda f: {tuple(sorted((a, b))) for t in f for a, b in zip(t, np.roll(t, -1))}
                ring_ids = np.unique(list(edges(kept) & edges(tris[removed])))
                ring = {
                    "pos": pos[ring_ids], "deltas": [d[ring_ids] for d in deltas],
                    "normal": glb.accessor(doc, buf, at["NORMAL"])[ring_ids].copy(),
                    "normal_deltas": [glb.accessor(doc, buf, t["NORMAL"])[ring_ids].copy() if "NORMAL" in t else 0.0
                                      for t in prim["targets"]],
                    "joints": ids[ring_ids], "weights": wt[ring_ids],
                }
            prim["indices"] = acc(kept, "SCALAR", 5123)
        remaining.append(prim)
    body["primitives"] = remaining
    # A coat needs a separate matte draw for the cloth beneath the wax.
    # Reuse the slot vacated by the placeholder face. Keep all other material
    # indices (and the order of the face and hair draws below) unchanged.
    oilskin = doc["materials"][-1]["name"] == "Foundation_overcloth_CLOTH"
    if oilskin:
        slot = next(i for i, m in enumerate(doc["materials"]) if m["name"] == "Foundation_face_SKIN")
        assert all(p["material"] != slot for p in remaining)
        doc["materials"][slot] = doc["materials"].pop()
        for prim in remaining:
            if prim["material"] == len(doc["materials"]):
                prim["material"] = slot

    # Head frames: world = origin + size * (head units turned to face -Z).
    def frame(sample):
        v = np.concatenate(sample)
        lo, hi = v.min(0), v.max(0)
        size = hi[1] - lo[1] + 0.006
        centre_z = -(lo[2] + hi[2]) / 2 + 0.08 * size
        return np.array([0.0, lo[1] - 0.006, -centre_z]), size

    def to_world(fr, p):
        return fr[0] + fr[1] * p * [-1, 1, -1]

    def to_head(fr, w):
        return (w - fr[0]) / fr[1] * [-1, 1, -1]

    states = [({}, ring["pos"], frame(samples[0]))]
    for i, n in enumerate(names):
        states.append(({n: 1.0}, ring["pos"] + ring["deltas"][i], frame(samples[i + 1])))
    mixed_ring = ring["pos"] + sum(mix[n] * d for n, d in zip(names, ring["deltas"]))
    mixed_frame = frame(samples[-1])
    tri = indices()

    # Hair: one style for the file, built again on every identity shape's own skull.
    style = style or hair.auto_style(mix)
    hair_layout = hair.layout(style, far) if hair.STYLES[style] else None
    if oilskin and style in ("bob", "long"):
        hair_layout["stand_collar"] = True
    hair_top = hair.topology(hair_layout) if hair_layout else None
    whole = [np.concatenate(w) for w in whole]
    whole.append(whole[0] + sum(mix[n] * (w - whole[0]) for n, w in zip(names, whole[1:])))

    def back_of(fr, body_w):
        """The depth of the body's back by height, in the head's units, for a tail to hang behind."""
        q = to_head(fr, body_w)
        q = q[np.abs(q[:, 0]) < 0.3]
        ys = np.linspace(-2.0, 0.3, 47)
        z = np.array([q[np.abs(q[:, 1] - y) < 0.05, 2].min(initial=0.0) for y in ys])
        # and by height and side, for hair that drapes across the whole back
        wide = to_head(fr, body_w)
        xs = np.linspace(-0.7, 0.7, 29)
        table = np.full((len(ys), len(xs)), 0.3)
        for i, y in enumerate(ys):
            band = wide[np.abs(wide[:, 1] - y) < 0.07]
            for j, x in enumerate(xs):
                table[i, j] = band[np.abs(band[:, 0] - x) < 0.08, 2].min(initial=0.3)

        def back(y, x=None):
            if x is None:
                return np.interp(y, ys, z)
            return hair.Skull._bilinear(table, (np.asarray(y) - ys[0]) / (ys[1] - ys[0]), (np.asarray(x) - xs[0]) / (xs[1] - xs[0]))

        return back

    def world(weights, ring_w, fr, E=None, body_w=None):
        P = params(weights)
        parts = build(P, to_head(fr, ring_w), E)
        out = {k: to_world(fr, v) for k, v in assemble(parts).items()}
        if hair_layout and body_w is not None:
            H = hair.params(style, weights, hair_fixed)
            out["hair"] = to_world(fr, hair.build(P, H, hair_layout, parts["grid"][: R_JAW + 1], parts["pole"][0], parts["ear"], back_of(fr, body_w)))
        return out, P, parts

    base, _, _ = world(*states[0], body_w=whole[0])
    identity = [{k: v - base[k] for k, v in world(*s, body_w=w)[0].items()} for s, w in zip(states[1:], whole[1:])]
    neutral, P, parts = world(mix, mixed_ring, mixed_frame)
    if hair_layout:
        neutral["hair"] = np.zeros_like(base["hair"])
    expr = [{k: v - neutral[k] for k, v in world(mix, mixed_ring, mixed_frame, E)[0].items()} for E in EXPRESSIONS.values()]
    if hair_layout:
        for d in expr:
            d["hair"] = neutral["hair"]
    shown = {k: base[k] + sum(mix[n] * d[k] for n, d in zip(names, identity)) for k in base}

    # Pictures.
    uv = skin_uv(P, parts)
    head_units = assemble(parts)["skin"]
    # Triangles that reach a swatch (the lips' inner wall) would smear across the face's texels.
    painted = tri["skin"][(uv[tri["skin"]][:, :, 1] >= SKIN_V[0] - 1e-6).all(1)]
    posmap, mask = raster(uv, painted, head_units, ATLAS)
    atlas = paint_atlas(P, posmap, mask)
    for material in doc["materials"]:
        colours = material.get("extras", {}).get("wovenBorder")
        if colours:
            # The gap between white and ear swatches is unused by every head UV.
            for colour, left, right in zip(colours, (.50, .525), (.525, .55)):
                atlas[int(.91 * ATLAS):int(.97 * ATLAS), round(left * ATLAS):round(right * ATLAS)] = list(bytes.fromhex(colour[1:]))
            pbr = material["pbrMetallicRoughness"]
            pbr.update(baseColorFactor=[1., 1., 1., 1.], baseColorTexture={"index": 0})
    iris_colour = IRIS + sum(mix.get(n, 0) * (np.array(c) - IRIS) for n, c in IRIS_TO.items())
    brow_colour = BROW + sum(min(mix.get(n, 0), 1) * (np.array(c) - BROW) for n, c in BROW_TO.items())
    images = [("found.atlas", png_bytes(atlas)), ("found.iris", png_bytes(paint_iris(iris_colour)))]
    doc["images"], doc["textures"] = [], []
    for name, data in images:
        while len(buf) % 4:
            buf.append(0)
        doc["images"].append({"bufferView": len(doc["bufferViews"]), "mimeType": "image/png", "name": name})
        doc["bufferViews"].append({"buffer": 0, "byteOffset": len(buf), "byteLength": len(data)})
        buf.extend(data)
        doc["textures"].append({"sampler": 0, "source": len(doc["images"]) - 1})
    doc["samplers"] = [{"magFilter": 9729, "minFilter": 9987}]

    lin = lambda c: [((x / 255 + 0.055) / 1.055) ** 2.4 if x / 255 > 0.04045 else x / 255 / 12.92 for x in c]
    spec = {"KHR_materials_specular": {"specularFactor": 0.2}}

    def material(name, texture=None, colour=None, double=False):
        pbr = {"metallicFactor": 0, "roughnessFactor": 0.9}
        if texture is not None:
            pbr["baseColorTexture"] = {"index": texture}
        if colour is not None:
            pbr["baseColorFactor"] = lin(colour) + [1.0]
        doc["materials"].append({"name": name, "pbrMetallicRoughness": pbr, "extensions": spec, "doubleSided": double})
        return len(doc["materials"]) - 1

    flip_uv = lambda t: np.stack([t[:, 0], 1 - t[:, 1]], -1)
    # The lines take their colours from three swatches of the atlas.
    line_uv = np.tile([lerp(*SW_INK, 1 / 6), 0.06], (len(base["line"]), 1))
    per = 2 * LASH_N + 1 + 32
    for e in range(2):
        line_uv[e * per + 2 * LASH_N + 17 : e * per + per, 0] = lerp(*SW_INK, 0.5)
    line_uv[2 * per :, 0] = lerp(*SW_INK, 5 / 6)
    prims = [
        ("skin", material("M00_000_00_Face_00_SKIN", 0), flip_uv(uv), 0.4, None),
        ("white", material("M00_000_00_Eye_00_EYE", 0), flip_uv(white_uv()), 0.0, None),
        ("iris", material("M00_000_00_EyeIris_00_EYE", 1), flip_uv(iris_uv()), 0.0, None),
        ("line", material("M00_000_00_FaceEyeline_00_FACE", 0), flip_uv(line_uv), 0.0, None),
        ("brow", material("M00_000_00_FaceBrow_00_FACE", None, brow_colour), None, 0.0, None),
    ]
    primitives = []

    def targets(key, extra=None):
        out = [{"POSITION": acc(d[key] if extra is None else np.vstack([d[key], extra[i]]), "VEC3")} for i, d in enumerate(identity)]
        out += [{"POSITION": acc(d[key] if extra is None else np.vstack([d[key], np.zeros_like(extra[0])]), "VEC3")} for d in expr]
        return out

    local = assemble(parts)
    # Behind the jaw's corner the skin and the neck are one surface: there the jaw ring takes one
    # normal from both, so no line or change of shade marks it. Forward of the corner each keeps
    # its own, and the jaw's edge stays a change of plane.
    both = normals(np.vstack([local["skin"], local["neck"]]), np.vstack([tri["skin"], tri["neck"] + len(local["skin"])]))
    jaw_ids = NK + R_JAW * NK + np.arange(NK)
    jaw_joint = both[jaw_ids] * [-1, 1, -1]
    jaw_back = sstep((half_thetas(P)[np.abs(np.arange(NK) - C_BACK)] - np.pi / 2) / (np.pi / 5))[:, None]
    for key, mat, tex, outline, colour in prims:
        v = base[key]
        own = normals(local[key], tri[key])
        if key != "skin":
            own = np.tile([0.0, 0.0, 1.0], (len(v), 1))
        ears = len(v) - 2 * (len(EAR_R) * EAR_N + 1) if key == "skin" else None
        shading = designed_normals(local[key], own, 0.0, ears) * [-1, 1, -1]
        if key == "skin":
            shading[jaw_ids] = lerp(shading[jaw_ids], jaw_joint, jaw_back)
            shading[jaw_ids] /= np.linalg.norm(shading[jaw_ids], axis=1, keepdims=True)
        attrs = {
            "POSITION": acc(v, "VEC3"),
            "NORMAL": acc(shading, "VEC3"),
            "JOINTS_0": acc(np.tile([head_j, 0, 0, 0], (len(v), 1)), "VEC4", 5123),
            "WEIGHTS_0": acc(np.tile([1.0, 0, 0, 0], (len(v), 1)), "VEC4"),
            "_OUTLINE_WIDTH": acc(np.full(len(v), outline), "SCALAR"),
            "TEXCOORD_0": acc(tex if tex is not None else np.zeros((len(v), 2)), "VEC2"),
            "TEXCOORD_1": acc(np.tile([0.0, -1.0], (len(v), 1)), "VEC2"),
        }
        if colour is not None:
            attrs["COLOR_0"] = acc(colour, "VEC4")
        primitives.append({"attributes": attrs, "material": mat, "indices": acc(tri[key], "SCALAR", 5123), "targets": targets(key)})

    # The hair: its own material, strand coordinates, lock numbers and the ring's mask.
    if hair_layout:
        v, T = base["hair"], hair_top
        # Locks are lit as one mass, the head's or the tail's, so their steps draw no stripes of light.
        hv, lit_from = hair.build(P, hair.params(style, mix, hair_fixed), hair_layout, parts["grid"][: R_JAW + 1], parts["pole"][0],
                                  parts["ear"], back_of(mixed_frame, whole[-1]), centres=True)
        one_mass = hv - lit_from
        one_mass /= np.maximum(np.linalg.norm(one_mass, axis=1, keepdims=True), 1e-9)
        hn = lerp(np.nan_to_num(normals(hv, T["tri"])), one_mass, T["mass"][:, None])
        length = np.linalg.norm(hn, axis=1, keepdims=True)
        hn = np.where(length > 1e-6, hn / np.maximum(length, 1e-9), one_mass) * [-1, 1, -1]  # folded locks have no normal of their own
        # A tail hangs from the head down the back: it follows the neck and the chest by height.
        nodes_y = {}
        for name in ("Head", "Neck", "UpperChest"):
            node, y = joints.index("J_Bip_C_" + name), 0.0
            i = doc["skins"][0]["joints"][node]
            parent = {c: k for k, n in enumerate(doc["nodes"]) for c in n.get("children", [])}
            while i is not None:
                y += doc["nodes"][i].get("translation", [0, 0, 0])[1]
                i = parent.get(i)
            nodes_y[name] = (node, y)
        (hj, hy), (nj, ny), (cj, cy) = nodes_y["Head"], nodes_y["Neck"], nodes_y["UpperChest"]
        y = shown["hair"][:, 1]
        # The fall-off starts at the top of what hangs (a tail's knot), so no one height takes the bend.
        marked = T["tail"] > 0
        y_from = max(hy + 0.03, float(y[marked].max()) if marked.any() else hy + 0.03)
        to_neck = sstep((y_from - y) / (y_from - ny)) * T["tail"]
        to_chest = sstep((ny + 0.3 * (y_from - ny) - y) / (ny + 0.3 * (y_from - ny) - cy)) * T["tail"]
        w3 = np.stack([(1 - to_neck), to_neck * (1 - to_chest), to_neck * to_chest, 0 * y], -1)
        attrs = {
            "POSITION": acc(v, "VEC3"),
            "NORMAL": acc(hn, "VEC3"),
            "JOINTS_0": acc(np.tile([hj, nj, cj, 0], (len(v), 1)), "VEC4", 5123),
            "WEIGHTS_0": acc(w3, "VEC4"),
            "_OUTLINE_WIDTH": acc(T["outline"], "SCALAR"),
            "TEXCOORD_0": acc(T["uv"], "VEC2"),
            # thin hair round a bare top takes no ring of light
            "TEXCOORD_1": acc(np.stack([T["lock"], 1 + T["ring"] * (1 - min(max(hair.params(style, mix, hair_fixed)["bald"], 0.0), 1.0))], -1), "VEC2"),
            "COLOR_0": acc(np.stack([T["shade"]] * 3 + [np.ones(len(v))], -1), "VEC4"),
        }
        primitives.append({
            "attributes": attrs, "material": material("M00_000_00_Hair_00_HAIR", None, hair.colour(mix)),
            "indices": acc(T["tri"], "SCALAR", 5123), "targets": targets("hair"),
        })

    # Under the jaw and the neck, in the body's skin, zipped to the body's own ring.
    v = base["neck"]
    n_neck = len(v)
    centre = ring["pos"].mean(0)
    order = np.argsort(np.arctan2(ring["pos"][:, 0] - centre[0], ring["pos"][:, 2] - centre[2]))
    low = base["neck"][(R_NECK - R_JAW) * NK :][:-1]  # the lowest ring, without the seam's second copy
    low_ids = (R_NECK - R_JAW) * NK + np.arange(NK - 1)
    low_order = low_ids[np.argsort(np.arctan2(low[:, 0] - centre[0], low[:, 2] - centre[2]))]
    zipper = []
    i = j = 0
    top, bottom = len(low_order), len(order)
    while i < bottom or j < top:
        a = n_neck + i % bottom
        b = low_order[j % top]
        if i < bottom and (j == top or (i + 1) * top <= (j + 1) * bottom):
            zipper.append((a, n_neck + (i + 1) % bottom, b))
            i += 1
        else:
            zipper.append((a, low_order[(j + 1) % top], b))
            j += 1
    zipper = np.array(zipper)
    probe = np.vstack([shown["neck"], mixed_ring[order]])
    ring_out = ((probe[zipper].mean(1) - centre) * [1, 0, 1] * np.cross(probe[zipper[:, 1]] - probe[zipper[:, 0]], probe[zipper[:, 2]] - probe[zipper[:, 0]])).sum()
    if ring_out < 0:
        zipper = zipper[:, ::-1]
    neck_tris = np.vstack([tri["neck"], zipper])
    nn = normals(probe, neck_tris)
    # The ring takes the body's normals as the body shows them at this mix, so the shade runs across
    # the join; the body's own normals move with its shapes.
    nn[n_neck:] = (ring["normal"] + sum(mix[n] * d for n, d in zip(names, ring["normal_deltas"])))[order]
    nn[n_neck:] /= np.linalg.norm(nn[n_neck:], axis=1, keepdims=True)
    nn[:NK] = lerp(nn[:NK], jaw_joint, jaw_back)
    nn[:NK] /= np.linalg.norm(nn[:NK], axis=1, keepdims=True)
    rows = np.repeat(np.arange(R_JAW, NR), NK)
    head_w = np.interp(rows, [R_JAW, R_UJ, R_THROAT, R_NECK], [1.0, 1.0, 0.92, 0.78])
    js = np.vstack([np.tile([head_j, neck_j, 0, 0], (n_neck, 1)), ring["joints"][order]])
    ws = np.vstack([np.stack([head_w, 1 - head_w, 0 * head_w, 0 * head_w], -1), ring["weights"][order]])
    attrs = {
        "POSITION": acc(np.vstack([v, ring["pos"][order]]), "VEC3"),
        "NORMAL": acc(nn, "VEC3"),
        "JOINTS_0": acc(js, "VEC4", 5123),
        "WEIGHTS_0": acc(ws, "VEC4"),
        "_OUTLINE_WIDTH": acc(np.r_[np.interp(rows, [R_JAW, R_THROAT, R_NECK], [0.4, 0.7, 1.0]), np.ones(len(order))], "SCALAR"),
        "TEXCOORD_0": acc(np.zeros((len(js), 2)), "VEC2"),
        "TEXCOORD_1": acc(np.tile([0.0, -1.0], (len(js), 1)), "VEC2"),
    }
    primitives.append({
        "attributes": attrs, "material": 0, "indices": acc(neck_tris, "SCALAR", 5123),
        "targets": targets("neck", [d[order] for d in ring["deltas"]]),
    })
    expressions = list(EXPRESSIONS)
    doc["meshes"].append({
        "name": "Foundation face", "primitives": primitives,
        "weights": [mix[n] for n in names] + [float(n == expression) for n in expressions],
        "extras": {"targetNames": names + expressions},
    })
    root = doc["scenes"][0]["nodes"][0]
    doc["nodes"][root].pop("rotation", None)  # VRM 0.x supplies the scene yaw in the viewer.
    doc["nodes"][root]["children"].append(len(doc["nodes"]))
    doc["nodes"].append({"name": "Face", "mesh": 1, "skin": 0})
    presets = {
        "Fcl_EYE_Close": "blink", "Fcl_EYE_Close_L": "blink_l", "Fcl_EYE_Close_R": "blink_r",
        **{"Fcl_MTH_" + v: v.lower() for v in "AIUEO"},
        "Fcl_EYE_Joy": "joy", "Fcl_MTH_Fun": "fun", "Fcl_BRW_Angry": "angry", "Fcl_BRW_Sorrow": "sorrow",
    }
    groups = [
        {"name": n, "presetName": presets.get(n, "unknown"), "binds": [{"mesh": 1, "index": len(names) + i, "weight": 100}],
         "materialValues": [], "isBinary": False}
        for i, n in enumerate(expressions)
    ]
    mapping = {}
    for bone in ("Hips", "Spine", "Chest", "UpperChest", "Neck", "Head"):
        mapping[bone[0].lower() + bone[1:]] = "J_Bip_C_" + bone
    for side, prefix in (("L", "left"), ("R", "right")):
        for bone in ("Shoulder", "UpperArm", "LowerArm", "Hand", "UpperLeg", "LowerLeg", "Foot", "ToeBase"):
            mapping[prefix + ("Toes" if bone == "ToeBase" else bone)] = "J_Bip_" + side + "_" + bone
        for digit in ("Thumb", "Index", "Middle", "Ring", "Little"):
            for joint, suffix in enumerate(("Proximal", "Intermediate", "Distal"), 1):
                mapping[prefix + digit + suffix] = f"J_Bip_{side}_{digit}{joint}"
    nodes = {n["name"]: i for i, n in enumerate(doc["nodes"]) if "name" in n}
    doc.setdefault("extensions", {})["VRM"] = {
        "specVersion": "0.0",
        "exporterVersion": "Slop Art Online foundation",
        "meta": {"title": output.stem, "author": "Slop Art Online", "licenseName": "Other"},
        "humanoid": {"humanBones": [{"bone": k, "node": nodes[v], "useDefaultValues": True} for k, v in mapping.items()]},
        "firstPerson": {"firstPersonBone": nodes["J_Bip_C_Head"], "meshAnnotations": []},
        "blendShapeMaster": {"blendShapeGroups": groups},
    }
    doc["extensionsUsed"] = list(dict.fromkeys(doc.get("extensionsUsed", []) + ["KHR_materials_specular", "VRM"]))
    output.parent.mkdir(parents=True, exist_ok=True)
    write_glb(output, doc, buf)
    # The face's shading data: flattened normals, head forward, the shadow map beside the file.
    subprocess.run([sys.executable, str(TOOLS / "face_normals.py"), str(output), str(output), "--flat", "0"], check=True, stdout=subprocess.DEVNULL)
    close_shadow_map(output.with_suffix(".face.png"), P, posmap, mask)
    counts = {k: len(t) for k, t in tri.items()} | {"zipper": len(zipper)}
    counts["hair"] = len(hair_top["tri"]) if hair_top else 0
    scale = doc["nodes"][root].get("scale", [1])[0]
    middle = (shown["skin"][:, 1].min() + shown["skin"][:, 1].max()) / 2 * scale
    print(output, "head and hair triangles", sum(counts.values()), counts, "hair", style, "middle_y", round(float(middle), 4))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("body", type=Path)
    parser.add_argument("output", type=Path)
    parser.add_argument("--expression")
    parser.add_argument("--far", action="store_true", help="the coarser head of the far level")
    parser.add_argument("--hair", choices=sorted(hair.STYLES), help="the hair's style (default: what the mix's sex and age pick)")
    parser.add_argument("--hair-set", default="", help="hair numbers the morphs may not move, as name=value,... (bald=0 keeps an elder's hair)")
    a = parser.parse_args()
    if a.far:
        far_detail()
    fixed = {k: float(v) for k, v in (item.split("=") for item in a.hair_set.split(",") if item)}
    assert set(fixed) <= set(hair.HAIR_BASE), f"--hair-set knows {sorted(hair.HAIR_BASE)}"
    fit(a.body, a.output, a.expression, a.hair, a.far, fixed)
