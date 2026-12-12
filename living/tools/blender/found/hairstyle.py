"""The foundation's modelled hair: a cap on the skull and tapered locks, built from parameters.

head.py calls this for every identity state of a head, so the hair follows the skull, the ears
and the brows of each morph, and the differences are the hair's morph targets. Numpy only.

How it is built (head units: 1 = chin to crown, +x the character's left, +y up, +z forward):

- **The skull** is read from the head's own lattice as a table of radii round the cranium's
  centre, and as a table of horizontal radii by height that also holds the ears. Hair on the head
  is placed by angle on the first; hair that hangs is kept outside the second.
- **The hairline** is one closed curve round the head, set by heights at azimuths: the forehead,
  the temples, the sideburn before the ear, over the ear, behind it and the nape. A bald top is a
  second curve above which nothing grows; where the two meet the hair has no height and no area.
- **The cap** is a shell from the crown to the hairline, a little off the scalp and sunk into it
  along its edge. Styles that hang continue it downward as a curtain behind the locks.
- **Locks** are closed, tapered volumes with a raised ridge, laid like shingles: each has a low
  edge under its neighbour and a high edge over the next, so their borders are clean steps. The
  fringe and the lower ring run down the skull's meridians from a parting, leave the head at the
  hairline and hang to the style's length, ending in points. A fan of locks covers the crown from
  a whorl; on the tied-back style the fan is gathered at the knot instead.
- **A tail** (the tied-back style) is a knot on the back of the head and a bundle of locks from it.
  Its vertices carry a mark so head.py can weight them down the spine's joints.

A style fixes the topology; its numbers, and the morphs' (`HAIR_MORPHS`), move the vertices only.
"""

import numpy as np

# ------------------------------------------------------------------ parameters
HAIR_BASE = dict(
    hl=0.775,  # the forehead's hairline, a height
    nape=0.235,  # the nape's hairline
    sideburn=0.035,  # the sideburn's tip above the ear's middle
    vol=1.0,  # thickness of the cap and height of the locks
    width=1.0,  # width of the locks
    fringe=-0.012,  # the fringe's tips above the brows' top (smaller hangs lower)
    reach=1.0,  # length of what hangs, as a share of the style's
    recede=0.0,  # the hairline climbs, most at the temples
    bald=0.0,  # the top is bare down to a band round the sides and back
    sweep=0.12,  # the fringe's sideways drift, radians
    spike=1.0,  # how far tips stand off the head
    tuft=0.0,  # the band round a bare top stands out in tufts over and behind the ears
)
HAIR_MORPHS = {
    "Sex_Female": dict(fringe=-0.004, vol=0.05, sweep=0.04, sideburn=0.03, spike=-0.2),
    "Sex_Male": dict(fringe=0.038, vol=-0.16, width=-0.06, sideburn=-0.03, reach=-0.25, hl=0.008, spike=0.6),
    "Age_Child": dict(fringe=-0.012, vol=0.3, width=0.14, reach=0.15, hl=-0.012, sideburn=0.02, spike=-0.3),
    "Age_Elder": dict(recede=1.0, bald=1.0, tuft=1.0, vol=-0.3, width=-0.1, reach=-0.2, spike=-0.3, nape=0.02),
}
STYLES = {
    # y_side, y_back: where the sides and the back hang to (None: just past the hairline);
    # cover: the hair lies over the ears; layers: the lower ring of locks and the crown's upper layer
    # whorl: where the crown's fan starts, as (degrees from the top, degrees round from the front);
    # taper: where along a hanging lock its point begins; part: the parting, degrees from the front
    "short": dict(y_side=None, y_back=None, cover=0.0, lower=True, tail=False, skirt=False, whorl=(20, 152), part=16, taper=0.45),
    "bob": dict(y_side=0.03, y_back=0.06, cover=1.0, lower=True, tail=False, skirt=True, whorl=(18, 165), part=0, taper=0.86,
                fringe=0.034, curl=0.17, sweep=0.35, vol=1.22, puff=0.026),
    "tail": dict(y_side=0.2, y_back=None, cover=0.0, lower=False, tail=True, skirt=False, whorl=None, part=-14, taper=0.45,
                 fringe=0.0, bangs=True),
    # drape: the back hangs past the shoulders, behind the body's back, and follows the spine by height
    "long": dict(y_side=-0.06, y_back=-0.78, cover=1.0, lower=True, tail=False, skirt=True, whorl=(18, 165), part=-18, taper=0.86,
                 fringe=0.016, sweep=1.0, drape=True, rear=(102, 46)),
    # stand: the crown's locks rise off the head toward their tips
    "spiky": dict(y_side=None, y_back=None, cover=0.0, lower=True, tail=False, skirt=False, whorl=(24, 150), part=20, taper=0.4,
                  stand=0.075, fringe=0.012),
    "mop": dict(y_side=0.27, y_back=0.21, cover=1.0, lower=True, tail=False, skirt=True, whorl=(16, 170), part=0, taper=0.8,
                fringe=0.02, curl=0.16, sweep=0.5, vol=1.3, puff=0.022),
    "none": None,
}
# The fringe as clumps, from the character's right to the left: (widths, lengths). Broad primary
# locks and narrow accents of unequal length, so the fringe is no row of equal teeth.
FRINGE = {
    "short": ((1.0, 0.6, 1.5, 0.7, 1.4, 0.55, 1.1), (0.9, 1.05, 1.0, 0.8, 1.06, 0.88, 0.95)),
    "bob": ((0.8, 1.5, 0.6, 1.6, 0.7, 1.3, 0.9), (0.94, 1.0, 0.84, 1.05, 0.88, 1.0, 0.92)),
    "tail": ((1.0, 1.4, 0.45, 1.6, 0.7, 1.3, 0.6), (0.95, 1.06, 0.3, 1.05, 0.84, 1.0, 0.9)),
    "long": ((0.9, 1.3, 0.8, 1.6, 0.7, 1.2, 0.5), (0.95, 1.06, 0.86, 1.06, 0.84, 1.0, 0.9)),
    "spiky": ((0.7, 1.3, 0.8, 1.6, 0.6, 1.2, 0.8), (0.84, 1.05, 0.9, 1.08, 0.78, 1.0, 0.86)),
    "mop": ((1.0, 1.4, 0.8, 1.5, 0.7, 1.4, 0.9), (0.95, 1.02, 0.9, 1.05, 0.88, 1.0, 0.93)),
}
# The ring round the sides and back, from the character's left temple round the back to the right.
LOWER = (1.5, 0.8, 1.2, 0.7, 1.4, 0.7, 1.1, 0.9, 1.4, 0.6, 1.2, 0.7, 1.3, 1.4)
COLOUR = np.array([92, 64, 50.0])
COLOUR_TO = {"Sex_Female": [138, 82, 50], "Sex_Male": [54, 42, 38], "Age_Elder": [182, 180, 176], "Age_Child": [166, 122, 72]}


def auto_style(mix):
    """The style a mix wears when none is asked for."""
    if mix.get("Age_Elder", 0) > 0.5:
        return "short"
    if mix.get("Age_Child", 0) > 0.5:
        return "mop"
    if mix.get("Sex_Male", 0) > 0.5:
        return "spiky"
    return "tail" if mix.get("Sex_Female", 0) > 0.5 else "bob"


def params(style, mix, fixed=None):
    """The hair's numbers for a mix of morphs. `fixed` holds numbers the morphs may not move."""
    h = dict(HAIR_BASE)
    for name, w in mix.items():
        for k, v in HAIR_MORPHS.get(name, {}).items():
            h[k] += w * v
    h["fringe"] += STYLES[style].get("fringe", 0.0)
    h["vol"] *= STYLES[style].get("vol", 1.0)
    h["sweep"] *= STYLES[style].get("sweep", 1.0)
    h.update(fixed or {})
    return h


def colour(mix):
    return COLOUR + sum(min(mix.get(n, 0), 1) * (np.array(c) - COLOUR) for n, c in COLOUR_TO.items())


def sstep(x):
    x = np.clip(x, 0.0, 1.0)
    return x * x * (3 - 2 * x)


def lerp(a, b, t):
    return a + (b - a) * t


def unit(v):
    return v / np.maximum(np.linalg.norm(v, axis=-1, keepdims=True), 1e-9)


# ------------------------------------------------------------------ the skull
class Skull:
    NPSI, NPHI, PHI_MAX = 181, 86, np.radians(170)
    Y0, Y1, NY = -0.7, 1.1, 181

    def __init__(self, centre, rows, pole, ears):
        """`rows`: the head's rings from the first under the crown to the jaw ring, each from the
        back's midline round the right, the front and the left to the back again."""
        self.c = np.asarray(centre, float)
        self.psi_g = np.linspace(-np.pi, np.pi, self.NPSI)
        self.phi_g = np.linspace(0, self.PHI_MAX, self.NPHI)
        phi_r, rad_r = [np.zeros(self.NPSI)], [np.full(self.NPSI, np.linalg.norm(pole - self.c))]
        for ring in rows:
            q = ring - self.c
            rad = np.linalg.norm(q, axis=1)
            phi = np.arccos(np.clip(q[:, 1] / rad, -1, 1))
            psi = np.arctan2(q[:, 0], q[:, 2])
            psi[0], psi[-1] = -np.pi, np.pi
            order = np.argsort(psi, kind="stable")
            phi_r.append(np.interp(self.psi_g, psi[order], phi[order]))
            rad_r.append(np.interp(self.psi_g, psi[order], rad[order]))
        phi_r = np.maximum.accumulate(np.array(phi_r) + np.arange(len(phi_r))[:, None] * 1e-6, axis=0)
        rad_r = np.array(rad_r)
        self.R = np.stack([np.interp(self.phi_g, phi_r[:, j], rad_r[:, j]) for j in range(self.NPSI)], 1)
        # horizontal radius about the upright axis through the centre, by height and azimuth
        self.y_g = np.linspace(self.Y0, self.Y1, self.NY)
        yv = self.c[1] + self.R * np.cos(self.phi_g)[:, None]
        rho = self.R * np.sin(self.phi_g)[:, None]
        hr = np.zeros((self.NY, self.NPSI))
        for j in range(self.NPSI):
            order = np.argsort(yv[:, j], kind="stable")
            hr[:, j] = np.interp(self.y_g, yv[order, j], rho[order, j], right=0.0)
        self.HR = hr
        he = hr.copy()
        e = np.asarray(ears) - self.c
        iy = np.round((np.asarray(ears)[:, 1] - self.Y0) / (self.Y1 - self.Y0) * (self.NY - 1)).astype(int)
        ip = np.round((np.arctan2(e[:, 0], e[:, 2]) + np.pi) / (2 * np.pi) * (self.NPSI - 1)).astype(int)
        er = np.hypot(e[:, 0], e[:, 2])
        for dy in range(-2, 3):
            for dp in range(-3, 4):
                np.maximum.at(he, (np.clip(iy + dy, 0, self.NY - 1), np.clip(ip + dp, 0, self.NPSI - 1)), er + 0.004)
        k = np.array([1, 2, 1]) / 4
        for axis in (0, 1):
            he = np.maximum(he, np.apply_along_axis(lambda a: np.convolve(np.pad(a, 1, mode="edge"), k, "valid"), axis, he))
        self.HE = he

    @staticmethod
    def _bilinear(table, fi, fj):
        fi = np.clip(fi, 0, table.shape[0] - 1.001)
        fj = np.clip(fj, 0, table.shape[1] - 1.001)
        i, j = fi.astype(int), fj.astype(int)
        a, b = fi - i, fj - j
        return (table[i, j] * (1 - a) * (1 - b) + table[i + 1, j] * a * (1 - b) + table[i, j + 1] * (1 - a) * b + table[i + 1, j + 1] * a * b)

    @staticmethod
    def wrap(psi):
        return (np.asarray(psi, float) + np.pi) % (2 * np.pi) - np.pi

    def rad(self, phi, psi):
        return self._bilinear(self.R, np.asarray(phi) / self.PHI_MAX * (self.NPHI - 1), (self.wrap(psi) + np.pi) / (2 * np.pi) * (self.NPSI - 1))

    def hr(self, y, psi, ears=True):
        return self._bilinear(self.HE if ears else self.HR, (np.asarray(y) - self.Y0) / (self.Y1 - self.Y0) * (self.NY - 1), (self.wrap(psi) + np.pi) / (2 * np.pi) * (self.NPSI - 1))

    @staticmethod
    def direction(phi, psi):
        phi, psi = np.broadcast_arrays(np.asarray(phi, float), np.asarray(psi, float))
        return np.stack([np.sin(phi) * np.sin(psi), np.cos(phi), np.sin(phi) * np.cos(psi)], -1)

    def at(self, phi, psi, lift=0.0):
        phi, psi = np.asarray(phi, float), np.asarray(psi, float)
        return self.c + (self.rad(phi, psi) + lift)[..., None] * self.direction(phi, psi)

    def angles(self, p):
        q = np.asarray(p) - self.c
        rad = np.linalg.norm(q, axis=-1)
        return np.arccos(np.clip(q[..., 1] / np.maximum(rad, 1e-9), -1, 1)), np.arctan2(q[..., 0], q[..., 2]), rad

    def phi_of(self, y, psi):
        """The polar angle at which the skull is at height `y`, per azimuth."""
        y, psi = np.broadcast_arrays(np.asarray(y, float), np.asarray(psi, float))
        out = np.empty(y.shape)
        for i in np.ndindex(y.shape):
            r = self.rad(self.phi_g, np.full(self.NPHI, psi[i]))
            yv = self.c[1] + r * np.cos(self.phi_g)
            order = np.argsort(yv, kind="stable")
            out[i] = np.interp(y[i], yv[order], self.phi_g[order])
        return out


# ------------------------------------------------------------------ the hairline
PSI_FINE = np.radians(np.arange(-180, 181))


def periodic(points):
    """A smooth even function of azimuth through (degrees, value) points, on the 1 degree grid."""
    deg = np.abs(np.degrees(PSI_FINE))
    x, v = np.array(points, float).T
    raw = np.interp(deg, x, v)
    k = np.exp(-(np.arange(-8, 9) / 3.0) ** 2)
    return np.convolve(np.pad(raw[:-1], 8, mode="wrap"), k / k.sum(), "valid")[np.r_[0:360, 0]]


def hairline(P, H, skull, ear):
    """The lower hairline and the bald top's edge as polar angles on the 1 degree azimuth grid,
    with the lower hairline's heights."""
    ey, top = ear
    hl = H["hl"] + 0.085 * H["recede"]
    temple = 0.05 * H["recede"]
    bare = min(max(H["bald"], 0.0), 1.0)
    y_bot = periodic([
        (0, hl + 0.004), (24, hl + temple * 0.6), (40, hl - 0.012 + temple), (54, lerp(hl - 0.085 + temple * 0.6, top + 0.065, bare)), (62, top + 0.05), (67, top + 0.03),
        (73, ey + H["sideburn"] + 0.03), (78, top + 0.0), (84, top + 0.03), (93, top + 0.042), (102, top + 0.028), (109, top - 0.004), (118, ey + 0.02),
        (132, ey - 0.07), (152, H["nape"] + 0.04), (180, H["nape"]),
    ])
    phi_bot = skull.phi_of(y_bot, PSI_FINE)
    y_top = periodic([(0, hl), (44, top + 0.04), (54, top + 0.075), (64, top + 0.085), (74, top + 0.09), (95, top + 0.095), (130, 0.585), (180, 0.615)])
    y_top = np.maximum(y_top, y_bot)
    phi_top = np.minimum(skull.phi_of(y_top, PSI_FINE), phi_bot) * bare
    return phi_bot, phi_top, y_bot


def fine(table, psi):
    return np.interp(Skull.wrap(psi), PSI_FINE, table)


# ------------------------------------------------------------------ layout
SEEDS = {"short": 11, "bob": 23, "tail": 37, "long": 53, "spiky": 73, "mop": 89}
KNOT_Y = 0.5  # the height at which a tail is tied
DRAPE_Y = 0.42  # the height at which long hair leaves the back of the head
SUNK = 0.03  # hair that a bare top or a receded hairline removes lies this far under the scalp, on any lattice
LOW_SHADE = 0.4  # a lock's edge under its neighbour is this dark: the shade between locks
# A lock's section, from its first edge over the ridge to its second: (place across, height).
PROFILE = {6: ((-1, 0.0), (-0.5, 0.72), (0, 1.0), (0.5, 0.92), (1, 0.6)), 4: ((-1, 0.0), (0, 1.0), (1, 0.6))}


def layout(style, far):
    """The style's topology: cap columns and rows, and one record per lock. The far level keeps
    the near level's locks, with fewer sections and points."""
    S = STYLES[style]
    rng = np.random.default_rng(SEEDS[style])
    drape = S.get("drape", False)
    L = dict(style=style, far=far, na=20 if far else 48, nv=6 if far else 8, ns=((3 if far else 5) if drape else (2 if far else 3)) if S["skirt"] else 0, nc=4 if far else 6)
    n_att, n_free = (2, 2) if far else (6, 5)
    locks = []

    def ring(kind, lo, hi, n, widths=None, lengths=None, **kw):
        edges = np.linspace(lo, hi, n + 1)
        edges[1:-1] += rng.uniform(-0.2, 0.2, n - 1) * (hi - lo) / n
        if widths is not None:
            edges = lo + (hi - lo) * np.r_[0.0, np.cumsum(widths)] / np.sum(widths)
        for i, (a, b) in enumerate(zip(edges[:-1], edges[1:])):
            j = rng.uniform(-1, 1, 2)
            if lengths is not None:
                j[0] = (lengths[i] - 1) / 0.16
            kw = kw | dict(big=float(np.sqrt((b - a) * n / (hi - lo))))
            psi = np.radians((a + b) / 2)
            # a lock's high edge is the one toward the parting; the crown's fan turns one way
            flip = kind != "fan" and Skull.wrap(psi - np.radians(S["part"])) > 0
            locks.append(dict(kind=kind, psi=psi, half=np.radians((b - a) / 2), length=1 + 0.16 * j[0], jitter=j[1], n_att=n_att, n_free=n_free, flip=bool(flip)) | kw)

    ring("fringe", -56, 56, 7, *FRINGE[style])
    if S.get("bangs"):
        ring("bang", 56, 76, 1)
        ring("bang", -76, -56, 1)
    if S["lower"]:
        ring("lower", 56, 304, 14, LOWER)
        for lock in locks:  # what hangs down the back needs the sections to lie on it
            if drape and lock["kind"] == "lower" and abs(np.degrees(Skull.wrap(lock["psi"]))) > S["rear"][0] - 6:
                lock.update(n_free=4 if far else 9, drape=True)
    # a lock combed back to a knot runs the whole skull, and needs the sections to stay off it
    ring("fan", 0, 360, 10 if S["whorl"] else 12, n_att=(4 if S["whorl"] else 5) if far else 7, n_free=0)
    if S["tail"]:
        for i in range(5):
            locks.append(dict(kind="tail", i=i, width=0.34 if i == 0 else 0.22, n_att=0, n_free=4 if far else 9))
    L["locks"] = locks
    L["drape"] = drape
    L["knot"] = (5, 2) if far else (8, 4)  # the knot's columns and rows, where a tail is tied
    return L


def topology(L):
    """Triangles, strand coordinates, ring mask, outline weight, the tail's mark and how far a
    vertex takes its lighting from the head's mass instead of its own lock, per vertex."""
    na, nv, ns, nc = L["na"], L["nv"], L["ns"], L["nc"]
    tris, uv, ring, lockno, outline, tail, mass, shade = [], [], [], [], [], [], [], []
    rows = nv + ns + 1
    # the cap: a fan at the crown, then rows down to the hairline and the curtain
    for r in range(rows):
        for a in range(na + 1):
            uv.append((a / na, r / (rows - 1)))
            ring.append(1.0 if r <= nv else 0.0)
            lockno.append(1.1 + 5.6 * ((a * 7) % na) / na)
            outline.append(1.0 if r < rows - 1 else 0.5)
            tail.append(1.0 if r > nv and L.get("drape") else 0.0)
            mass.append(0.0)
            # strands on the cap, where a bare top leaves it showing; the curtain lies behind the locks, in their shade
            shade.append((0.86 if (a * 5) % 7 < 2 else 1.0) if r <= nv else LOW_SHADE * 0.8)
    gid = lambda r, a: r * (na + 1) + a
    for r in range(rows - 1):
        for a in range(na):
            q = gid(r, a), gid(r + 1, a), gid(r + 1, a + 1), gid(r, a + 1)
            tris += [(q[0], q[1], q[2]), (q[0], q[2], q[3])]  # the first row closes on the crown, or rings a bare top
    n = rows * (na + 1)
    for i, lock in enumerate(L["locks"]):
        m = lock["n_att"] + lock["n_free"]  # sections of nc points between a root point and a tip point
        number = 1.1 + 5.6 * ((i * 37) % 101) / 101
        u0 = (np.degrees(lock.get("psi", np.pi)) % 360) / 360
        hangs = lock["kind"] == "tail"
        loose = 1.0 if lock["kind"] == "fan" and STYLES[L["style"]].get("stand") else 0.0  # a standing lock shows its under side

        def put(u, v, ringed, weight, massed=1.0, shaded=1.0, draped=False):
            uv.append((u, v)); ring.append(ringed); lockno.append(number); outline.append(weight); tail.append(1.0 if hangs or draped else 0.0)
            mass.append(0.85 if hangs else massed); shade.append(shaded)

        low = nc - 2 if lock.get("flip") else 0  # the edge that lies under the neighbouring lock
        put(u0, 0.0, 0.0 if hangs else 1.0, 1.0, 1.0, 0.8)
        for k in range(m):
            v = (k + 1) / (m + 1)
            free = sstep((k + 1 - lock["n_att"]) / max(lock["n_free"], 1))
            for c in range(nc):
                across = 0.0 if c == nc - 1 else c / (nc - 2) - 0.5
                rim = c in (0, nc - 2, nc - 1)
                dark = 1.0 if hangs else LOW_SHADE if c in (low, nc - 1) else 0.7 if abs(c - low) == 1 and nc > 4 else 1.0
                if lock["kind"] == "fan":  # the crown's shade fades toward the tips, which end over other locks
                    dark = lerp(dark, 1.0, 0.25 + 0.6 * sstep((v - 0.35) / 0.55))
                if c == nc - 1 and (lock["kind"] in ("fringe", "bang") or loose):
                    dark = 0.85  # under a fringe or a standing lock one looks up at it: no dark bar
                if lock["kind"] == "lower" and free > 0:  # what hangs at the sides and back is dark inside
                    dark = lerp(dark, 0.3, free) if c == nc - 1 else lerp(dark, 0.62, free) if c == (0 if low else nc - 2) else dark
                put(u0 + 0.04 * across, v, 0.0 if hangs else 1.0 - free, 1.0 - 0.55 * sstep((v - 0.6) / 0.4), (1.0 - max(free, loose * v * v) if c == nc - 1 else (1.0 if rim else 0.15) * (1 - (0.75 if lock["kind"] == "lower" else 0.3) * free)), dark,  # a hanging lock's under side is lit as itself
                    bool(lock.get("drape")) and k >= lock["n_att"])
        put(u0, 1.0, 0.0, 0.4, 0.95 if loose else 0.6, draped=bool(lock.get("drape")))
        root, first, tip = n, n + 1, n + 1 + nc * m
        for c in range(nc):
            d = (c + 1) % nc
            tris.append((root, first + c, first + d))
            for k in range(m - 1):
                a, b = first + nc * k, first + nc * (k + 1)
                tris += [(a + c, b + d, a + d), (a + c, b + c, b + d)]
            last = first + nc * (m - 1)
            tris.append((last + d, last + c, tip))
        n = tip + 1
    if STYLES[L["style"]]["tail"]:
        kc, kr = L["knot"]
        for r in range(kr + 1):
            for a in range(kc):
                uv.append((a / kc, r / kr)); ring.append(0.0); lockno.append(3.3); outline.append(1.0); tail.append(0.0); mass.append(0.85); shade.append(1.0)
        for r in range(kr):
            for a in range(kc):
                b = (a + 1) % kc
                q = n + r * kc + a, n + (r + 1) * kc + a, n + (r + 1) * kc + b, n + r * kc + b
                tris += [(q[0], q[1], q[2]), (q[0], q[2], q[3])]
        n += (kr + 1) * kc
    return dict(tri=np.array(tris), uv=np.array(uv), ring=np.array(ring), lock=np.array(lockno), outline=np.array(outline), tail=np.array(tail), mass=np.array(mass), shade=np.array(shade), count=n)


# ------------------------------------------------------------------ geometry
def turn_to(phi, psi):
    """The rotation that carries the top of the head to the direction (phi, psi)."""
    c, s = np.cos(phi), np.sin(phi)
    tilt = np.array([[1, 0, 0], [0, c, -s], [0, s, c]])
    c, s = np.cos(psi), np.sin(psi)
    return np.array([[c, 0, s], [0, 1, 0], [-s, 0, c]]) @ tilt


def build(P, H, L, rows, pole, ears, back=None, centres=False):
    """The hair's vertices (head units) for head parameters P and hair parameters H.

    `rows` and `pole` are the head's lattice, `ears` its ear vertices, and `back(y)` the depth of
    the body's back at a height, for the tail to stay behind. With `centres`, also the point each
    vertex is lit from: the head's axis for hair on the head, the tail's own line for a tail."""
    S = STYLES[L["style"]]
    if L.get("stand_collar") and L["style"] == "bob":
        # A blunt cut rests above the inner fold even in deep neck flexion.
        S = S | {"y_side": .09, "y_back": .12}
    if L.get("stand_collar") and L["style"] == "long":
        # Clear the rolled edge with the side locks. Ease the extra room
        # for neck turns in over the nape so the crown stays on the skull.
        S = S | {"y_side": .105}
        body_back = back

        def back(y, x=None):
            original = body_back(y, x)
            return original if x is None else original - .10 * sstep((.60 - y) / .70)

    skull = Skull([0.0, P.yeq, P.zc], rows, pole, ears)
    ey = (P.ecy + P.nose_y) / 2 + 0.008
    phi_bot, phi_top, y_bot = hairline(P, H, skull, (ey, ey + 0.098 * P.ear))
    vol, cover = max(H["vol"], 0.2), S["cover"]
    brow = P.ecy + P.ehu + P.brow_dy + P.brow_arch + P.brow_t
    part = np.radians(S["part"])
    profile = PROFILE[L["nc"]]
    xs = np.array([x for x, _ in profile] + [0.0])

    def cap_lift(phi, psi):
        """The cap's height off the scalp: fullest over the back of the crown."""
        deg = np.degrees(phi)
        behind = sstep((np.abs(Skull.wrap(psi)) - 1.0) / 1.6)
        lift = vol * (0.015 + 0.012 * np.exp(-(((deg - 52) / 42) ** 2)) + 0.008 * behind * np.exp(-(((deg - 75) / 40) ** 2)))
        if H["tuft"] > 0:  # fuller over and behind the ears, from nothing at the bare top's edge
            side = np.exp(-(((np.abs(np.degrees(Skull.wrap(psi))) - 100) / 32) ** 2))
            lift = lift + H["tuft"] * 0.065 * side * sstep((phi - fine(phi_top, psi)) / np.radians(10))
        return lift

    def on_cap(phi, psi, lift):
        """Points at `lift` off the scalp; styles that cover the ears go round them."""
        q = skull.at(phi, psi, lift)
        if cover:
            extra = np.maximum(skull.hr(q[..., 1], psi) - skull.hr(q[..., 1], psi, ears=False), 0.0) * cover
            q = q + np.stack([np.sin(psi), np.zeros_like(psi), np.cos(psi)], -1) * extra[..., None]
        return q

    def hung(y, psi, rho, room, add=0.0):
        """Points that hang: at a height and an azimuth, no nearer the head's axis than the head
        and the ears plus `room`."""
        r = np.maximum(rho, skull.hr(y, psi) + room) + add
        return np.stack([skull.c[0] + r * np.sin(psi), y + 0 * r, skull.c[2] + r * np.cos(psi)], -1)

    def clear(p, room):
        """Keep points outside the head and ears by `room`, moving them level."""
        q = np.array(p, float)
        d = q[..., [0, 2]] - skull.c[[0, 2]]
        rho = np.linalg.norm(d, axis=-1)
        need = skull.hr(q[..., 1], np.arctan2(d[..., 0], d[..., 1])) + room
        q[..., [0, 2]] = skull.c[[0, 2]] + d * np.maximum(need / np.maximum(rho, 1e-6), 1.0)[..., None]
        return q

    def behind(q, psi, room):
        """Keep points that hang at the back behind the body's back by `room`."""
        if back is None:
            return q
        w = sstep((np.abs(np.degrees(Skull.wrap(psi))) - S["rear"][0] + 10) / 16)
        q = np.array(q, float)
        q[..., 2] = lerp(q[..., 2], np.minimum(q[..., 2], back(q[..., 1], q[..., 0]) - room), w)
        return q

    def hang_to(psi):
        """The height at which hair at an azimuth ends."""
        deg = np.abs(np.degrees(Skull.wrap(psi)))
        yb = fine(y_bot, psi)
        front = 1 - sstep((deg - 52) / 14)
        y_front = np.maximum(brow + H["fringe"], brow - 0.06) + 0.035 * sstep((deg - 20) / 30) * (1 if S["y_side"] is None else 0)
        rear = sstep((deg - S.get("rear", (105, 40))[0]) / S.get("rear", (105, 40))[1])
        short = yb - 0.035 * H["reach"] * (1 - 0.85 * (1 - min(H["tuft"], 1.0)) * np.exp(-(((deg - 82) / 34) ** 2)))
        y_side = short if S["y_side"] is None else lerp(yb, S["y_side"], H["reach"])
        y_back = short if S["y_back"] is None else lerp(yb, S["y_back"], H["reach"])
        return lerp(lerp(y_side, y_back, rear), np.minimum(y_front, yb - 0.01), front)

    def swell(u, taper):
        """A lock's width along it: a quick rise from its root, full, then a point from `taper` on."""
        return (0.55 + 0.45 * sstep(u / 0.2)) * (1 - np.clip((u - taper) / (1 - taper), 0, 1) ** 1.7)

    verts = []
    # ---- the cap
    na, nv, ns = L["na"], L["nv"], L["ns"]
    psi_c = np.linspace(-np.pi, np.pi, na + 1)
    pb, pt = fine(phi_bot, psi_c), fine(phi_top, psi_c)
    span = np.maximum(pb - pt, 0.0)
    alive = sstep(span / np.radians(12))
    if (alive < 0.5).any() and (alive >= 0.5).any():
        # Columns with no hair gather at the nearest corner of the hair, so no sliver runs from the
        # bare forehead to it.
        live = np.flatnonzero(alive >= 0.5)
        for a in np.flatnonzero(alive < 0.5):
            near = live[np.argmin(np.minimum(np.abs(live - a), na - np.abs(live - a)))]
            pt[a] = pb[a] = pt[near]
        span = np.maximum(pb - pt, 0.0)
    hangs = sstep((fine(y_bot, psi_c) - hang_to(psi_c) - 0.03) / 0.05) if ns else np.zeros(na + 1)
    cap = []
    for r in range(nv + 1):
        nu = (r / nv) ** 0.85
        phi = pt + span * nu
        edge_top = lerp(1.0, sstep(nu / 0.22), np.minimum(pt / np.radians(8), 1.0))
        edge_bot = lerp(sstep((1 - nu) / 0.16), 1.0, hangs)
        whole = edge_top * edge_bot * alive
        # the cap's edges lie just off the scalp, so the hairline is the edge's own clean line
        cap.append(on_cap(phi, psi_c, cap_lift(phi, psi_c) * whole + (0.002 + 0.002 * np.minimum(pt / np.radians(8), 1.0)) * (1 - whole) * alive - SUNK * (1 - alive)))
    for r in range(1, ns + 1):
        p = cap[nv].copy()
        p[:, 1] = lerp(p[:, 1], np.minimum(np.maximum(hang_to(psi_c) + 0.075, -0.08 if L["drape"] else -9.0), p[:, 1]), r / ns * hangs)
        p = clear(p, 0.004)
        cap.append(behind(p, psi_c, 0.012) if L["drape"] else p)
    verts.append(np.concatenate(cap))

    # ---- locks on the head
    knot_phi = float(skull.phi_of(KNOT_Y, np.pi))
    for lock in L["locks"]:
        kind = lock["kind"]
        if kind == "tail":
            continue
        m_att, m_free = lock["n_att"], lock["n_free"]
        m = m_att + m_free
        s = np.linspace(0, 1, m_att + 1)  # the root, then the sections on the cap
        beta0 = lock["psi"]
        gathered = kind == "fan" and S["whorl"] is None  # combed back to the knot
        if kind == "fan":
            turn = turn_to(knot_phi, np.pi) if gathered else turn_to(*np.radians(S["whorl"]))
            a0 = np.radians(8.5 if gathered else 5.0)
            grid = np.linspace(a0, np.radians(165), 160)
            swirl = lambda a: beta0 + (0.0 if gathered else 0.55) * np.exp(-((a / 0.7) ** 2))  # the whorl's turn
            phi_g, psi_g, _ = skull.angles(skull.c + Skull.direction(grid, swirl(grid)) @ turn.T)
            # hair combed back stops short of the ear's top
            over_ear = np.exp(-(((np.abs(np.degrees(psi_g)) - 88) / 22) ** 2))
            margin = np.radians(1.0 + 5.0 * over_ear) if gathered else np.radians(30) * lock["length"]
            reached = phi_g >= fine(phi_bot, psi_g) - margin
            a1 = grid[np.argmax(reached)] if reached.any() else grid[-1]
            top_g = fine(phi_top, psi_g)
            if (top_g > np.radians(0.5)).any():  # a bare top: the lock starts at its edge
                inside = phi_g >= top_g + np.radians(5.0)
                a0 = max(a0, grid[np.argmax(inside)] if inside.any() else grid[-1])
            a1 = max(a1, a0)
            # round a bare top a crown lock needs room, or it is a stub on the band's edge
            whole = sstep((a1 - a0 - np.radians(20)) / np.radians(15)) if (top_g > np.radians(0.5)).any() else sstep((a1 - a0) / np.radians(8))
            alpha = lerp(a0, a1, s)
            beta = swirl(alpha)
            sweep, taper, tall = 0.0, 0.93 if gathered else 0.62 if S.get("stand") else 0.5, 0.012 if gathered else 0.02
            # locks that run toward the face lie down; those to the sides and the back stand
            _, psi_end, _ = skull.angles(skull.c + Skull.direction(alpha[-1], beta[-1]) @ turn.T)
            stands = 0.4 + 0.6 * sstep((abs(np.degrees(psi_end)) - 40) / 40)
        else:
            turn = np.eye(3)
            side = 1.0 if lock["flip"] else -1.0
            sweep = H["sweep"] * side * (1.0 if kind == "fringe" else 0.3 if kind == "bang" else 0.0)
            beta = beta0 + (0.0 if kind == "fringe" else sweep) * s**1.5
            bot = fine(phi_bot, beta)
            if lock.get("drape"):  # what drapes leaves the head at the back's widest, and falls from there
                up = sstep((np.abs(np.degrees(Skull.wrap(beta))) - S["rear"][0] + 6) / 34)
                bot = lerp(bot, np.minimum(bot, skull.phi_of(DRAPE_Y, beta)), up)
            start = np.radians(32 + 12 * min(abs(np.degrees(Skull.wrap(beta0))) / 56, 1.0) + 4 * lock["jitter"])
            top = fine(phi_top, beta)
            a0 = start if kind != "lower" else bot - np.radians(50)
            # under a bare top the band's upper part is the smooth cap, and locks start half way down it
            a0 = np.minimum(np.maximum(a0, top + 0.3 * (bot - top) * (top > np.radians(0.5))), bot)
            alpha = lerp(a0, np.maximum(bot - np.radians(2), a0), s)
            whole = sstep((bot[0] - a0[0]) / np.radians(10))
            taper, tall = max(S["taper"], 0.55) if kind == "fringe" else 0.7 if kind == "bang" else S["taper"], (0.014 if kind == "fringe" else 0.02) * lock["big"] ** 0.7
        near_ear = np.exp(-(((abs(np.degrees(Skull.wrap(beta0))) - 82) / 26) ** 2)) if kind != "fan" else 0.0
        spike = H["spike"] * (0.4 if kind == "fringe" else 1.0) * (1 - 0.6 * near_ear)
        base = 0.0015 + (0.007 if kind == "fan" else 0.0)
        stand = S.get("stand", 0.0) * H["spike"] * (0.75 + 0.45 * lock["jitter"]) * (float(stands) if kind == "fan" else 0.0)
        hf = np.array([h for _, h in profile][:: -1 if lock["flip"] else 1])
        flick_of = lambda p: unit(0.55 * unit(p - skull.c) + np.array([0.0, 0.35, -0.6]))  # out, up and back
        u = np.arange(0, m + 1) / (m + 1)
        sw = swell(u, taper)
        half = lock["half"] * (1.3 if kind == "fringe" else 1.16) * sw * whole**0.5

        def section(k):
            """A section on the cap: its points' angles, then their places."""
            d = Skull.direction(alpha[k], beta[k] + xs * half[k]) @ turn.T
            phi, psi, _ = skull.angles(skull.c + d)
            # one measure for the whole section, taken on its centre line, so a lock keeps its shape
            grown = whole * (sstep((fine(phi_bot, psi[-1]) - phi[-1]) / np.radians(5)) if gathered else 1.0) * np.ones(len(xs))
            if kind != "fan":  # where a bare top leaves a band, a lock thins out with the band across its width
                bare = fine(phi_top, psi)
                grown = grown * lerp(1.0, sstep((fine(phi_bot, psi) - bare - np.radians(14)) / np.radians(12)), np.minimum(bare / np.radians(8), 1.0))
            height = vol * tall * sw[k] * np.r_[hf, 0.0]
            top = fine(phi_top, psi)
            edge = lerp(1.0, sstep((phi - top) / np.radians(11)), np.minimum(top / np.radians(8), 1.0))  # thin at a bare top's edge
            lift = ((cap_lift(phi, psi) + base + height) * edge + 0.002 * (1 - edge)) * grown - SUNK * (1 - grown)
            lift[-1] = (cap_lift(phi[-1], psi[-1]) * edge[-1] - 0.006) * grown[-1] - SUNK * (1 - grown[-1])
            q = on_cap(phi, psi, lift)
            if stand:  # a standing lock: its ridge rises up and back, its edges stay on the head
                ridge_w = np.r_[1 - np.abs(xs[:-1]), 0.0]
                q = q + flick_of(q[len(profile) // 2]) * (stand * s[k] ** 2 * grown * ridge_w)[:, None]
            return q, grown[len(profile) // 2]

        pts = [section(k) for k in range(m_att + 1)]
        grown = np.array([g for _, g in pts])
        root = pts[0][0][len(profile) // 2]
        out = [root[None]] + [q for q, _ in pts[1:]]
        ridge = np.array([q[len(profile) // 2] for q, _ in pts])
        if m_free:
            p1, g1 = pts[-1][0][-1], grown[-1]  # the release: under the last section's ridge
            d = p1[[0, 2]] - skull.c[[0, 2]]
            psi1, rho1 = np.arctan2(d[0], d[1]), np.hypot(*d) + 0.006
            y_end = lerp(p1[1], S["y_side"], H["reach"]) if kind == "bang" else hang_to(psi1)
            adeg = abs(np.degrees(Skull.wrap(beta0)))
            temple = S["y_side"] is None and kind == "fringe" and adeg > 36
            if temple:
                y_end = lerp(y_end, float(fine(y_bot, psi1)) - 0.03, sstep((adeg - 34) / 10))
            y_end = lerp(p1[1], np.minimum(y_end, p1[1]), (lock["length"] if kind != "fringe" else min(lock["length"], 1.08)) * g1)
            flush = (kind == "lower" and S["y_side"] is None) or temple
            slope = float(np.clip((fine(y_bot, psi1 + 0.05) - fine(y_bot, psi1 - 0.05)) / 0.1, -0.5, 0.5)) if kind == "lower" else 0.0
            tufted = H["tuft"] * 0.065 * np.exp(-(((adeg - 100) / 32) ** 2)) if kind == "lower" else 0.0
            # a clump's point sits to one side: beside a parting, under the lock's outer edge
            at_part = kind == "fringe" and abs(Skull.wrap(beta0 - part)) < np.radians(32) and S["part"] != 0
            comma = side * lock["half"] * (0.95 if at_part else 0.5) if kind in ("fringe", "bang") else 0.0
            fall = 1.2 if kind == "fringe" else 0.6
            if lock.get("drape"):
                drape_w = 0.3 * H["width"]
                x_end = lerp(float(p1[0]), drape_w * float(Skull.wrap(np.pi - psi1)) / (np.pi - np.radians(S["rear"][0] - 6)), 0.35)
                z_run = float(p1[2])
            for j in range(1, m_free + 1):
                t = j / (m_free + 1)
                k = m_att + j
                y = lerp(p1[1], y_end, t)
                psi = psi1 + sweep * fall * t + comma * t * t + xs * half[k] * g1
                rho = rho1 * (1 - S.get("curl", 0.0) * sstep((t - 0.4) / 0.6))
                room = 0.006 + base + (0.003 + 0.014 * spike) * t**1.5 + S.get("puff", 0.0) * np.sin(np.pi * min(t * 1.25, 1.0)) * (kind == "lower")
                height = vol * tall * sw[k] * g1 * np.r_[hf, -0.45]
                if flush:  # a short lock's end lies down on the head and thins out
                    room, height = lerp(0.006 + base, 0.0012, sstep(t / 0.9)), height * (1 - 0.8 * t)
                    room = room + tufted * (1 - 0.6 * t)  # a tuft's ends stand out instead
                    y = y + slope * (psi - psi1) * sstep(t / 0.5)  # and its end runs with the hairline, not level
                if lock.get("drape"):
                    # It falls straight from where it left the head, spreads across the back and
                    # lies on whatever of the back stands further out: the under point is placed,
                    # and the section stands on it, turning to face behind.
                    f = sstep(t / 0.7)
                    xc = lerp(p1[0], x_end, f)
                    z_run = min(z_run, float(back(y, xc)) - 0.02) if back is not None else z_run
                    o = unit(lerp(np.array([np.sin(psi1), np.cos(psi1)]), np.array([0.3 * x_end / max(drape_w, 1e-6), -1.0]), 0.35 * f))
                    a = np.array([o[1], -o[0]])
                    wide = rho1 * half[k] * g1
                    flat = a[None] * (xs * wide)[:, None] + o[None] * (height - height[-1])[:, None]
                    q = np.stack([xc + flat[:, 0], np.full(len(xs), y), z_run + flat[:, 1]], -1)
                else:
                    q = hung(y, psi, rho, room * g1, height)
                    q[-1] = hung(np.ravel(y)[-1], psi[-1], rho, 0.002, height[-1])
                out.append(q)
            flick = tufted * 0.5 if flush else (0.004 + 0.016 * spike) * g1 - rho1 * S.get("curl", 0.0)
            tip = hung(y_end, psi1 + sweep * fall + comma, rho1 + flick, 0.001 if flush else (0.004 + base) * g1)
            if lock.get("drape"):
                z_run = min(z_run, float(back(y_end, x_end)) - 0.02) if back is not None else z_run
                tip = np.array([x_end, y_end, z_run - 0.004])
        else:
            step = alpha[-1] - alpha[-2]
            d = Skull.direction(alpha[-1] + step * 0.75, beta[-1]) @ turn.T
            phi, psi, _ = skull.angles(skull.c + d)
            g = grown[-1]
            lift = (cap_lift(phi, psi) + base + (0.0 if gathered else 0.016 * spike)) * g - SUNK * (1 - g) - (0.006 if gathered else 0.0)
            tip = on_cap(phi, psi, lift)
            tip = tip + flick_of(tip) * stand * (1.15 if stands > 0.7 else 0.55) * g  # toward the face a tip lies low
        verts.append(np.vstack(out + [tip[None]]))

    # ---- the knot and the tail
    if S["tail"]:
        lift_k = float(cap_lift(knot_phi, np.pi))
        knot = skull.at(knot_phi, np.pi, lift_k + 0.03)
        out_k = Skull.direction(knot_phi, np.pi)
        reach = H["reach"]
        p0, p1, p2 = knot, knot + np.array([0, 0.035, -0.13]), knot + np.array([0, -0.93 * reach, -0.06])
        bez = lambda t: ((1 - t) ** 2)[:, None] * p0 + (2 * t * (1 - t))[:, None] * p1 + (t**2)[:, None] * p2
        axes = []
        for lock in L["locks"]:
            if lock["kind"] != "tail":
                continue
            m, i = lock["n_free"], lock["i"]
            t_end = (1.0, 0.86, 0.93, 0.8, 0.9)[i]
            t = np.linspace(0, t_end, m + 2)
            line = bez(t)
            axis = line.copy()
            if back is not None:
                axis[:, 2] = np.minimum(axis[:, 2], back(axis[:, 1]) - 0.07)
            axis = clear(axis, 0.035)
            tan = unit(np.gradient(line, axis=0))
            across = np.tile([1.0, 0, 0], (len(t), 1))
            away = unit(np.cross(across, tan))  # behind the tail's line
            angle = np.radians((0, 45, 135, 225, 315)[i])
            spread = (0.0 if i == 0 else 0.072) * np.sin(np.pi * np.minimum(t / t_end * 1.5, 1.0) ** 0.8) * (1 - 0.6 * t / t_end)
            line = line + (np.cos(angle) * across + np.sin(angle) * away) * spread[:, None] * vol
            if back is not None:
                line[:, 2] = np.minimum(line[:, 2], back(line[:, 1]) - 0.07)
            line = clear(line, 0.035)
            normal = unit(away * (1.4 if i == 0 else 0.4 + np.sin(angle)) + across * (0.0 if i == 0 else np.cos(angle)))
            tan = unit(np.gradient(line, axis=0))
            side = unit(np.cross(tan, normal))
            nrm = unit(np.cross(side, tan))
            u = np.arange(0, m + 2) / (m + 1)
            sw = swell(u, 0.5)
            width = lock["width"] * H["width"] * sw
            height = vol * (0.08 if i == 0 else 0.06) * sw
            hf = np.r_[[h for _, h in profile], -0.5]
            hf[: len(profile)] = np.maximum(hf[: len(profile)], 0.25) * (1 - 0.75 * np.abs(xs[:-1]))  # a lens, not a shingle
            axes.append(np.vstack([line[:1], np.repeat(axis[1 : m + 1], L["nc"], 0), line[-1:] - nrm[-1:] * 0.02]))
            axes[-1][0] -= nrm[0] * 0.02
            out = [line[:1]]
            for k in range(1, m + 1):
                q = line[k] - side[k] * (xs * width[k] / 2)[:, None] + nrm[k] * (hf * height[k])[:, None]
                if back is not None:
                    q[:, 2] = np.minimum(q[:, 2], back(q[:, 1]) - 0.02)
                out.append(clear(q, 0.006))
            verts.append(np.vstack(out + [line[-1:]]))
        kc, kr = L["knot"]
        ring_a = 2 * np.pi * np.arange(kc) / kc
        side = np.array([1.0, 0, 0])
        up = unit(np.cross(out_k, side))
        ball = []
        for r in range(kr + 1):
            lat = np.pi * r / kr
            rad = 0.06 * vol**0.5 * np.sin(lat)
            ball.append(knot + out_k * (0.03 * np.cos(lat) + 0.002) + (np.cos(ring_a)[:, None] * side + np.sin(ring_a)[:, None] * up) * rad)
        verts.append(np.concatenate(ball))
    verts = np.concatenate(verts)
    if not centres:
        return verts
    lit = np.tile(skull.c, (len(verts), 1))
    lit[:, 1] = np.minimum(verts[:, 1], skull.c[1])
    if S["tail"]:
        tails = np.concatenate(axes)
        first = len(verts) - len(ball) * len(ball[0]) - len(tails)
        lit[first : first + len(tails)] = tails
        lit[first + len(tails) :] = knot - out_k * 0.02
    return verts, lit
