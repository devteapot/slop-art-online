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
                mat = "top"
        if "L" in tags and mat == "skin":
            mat = "shorts"
        # Sew two close support rings around each opening. Both follow the
        # opening's joint and return under the outer edge before meeting skin.
        tag = face[0][0]
        if len(tags) == 1 and len(face) == 4 and all(len(k)==3 for k in face):
            row = min(k[1] for k in face)
            spec = {("T", 2): ("belt", "band"), ("T", 11): ("collar", "band"),
                    ("A", 3): ("cuff", "band"), ("L", 9): ("boot", "shoes")}
            if outfit == "shirt":
                spec["T",1] = ("shirthem","band")
            seam = spec.get((tag.removeprefix("R"),row))
            if seam and {k[1] for k in face} == {row,row+1}:
                name, trim = seam
                upper = {k[2]: k for k in face if k[1] == row+1}
                lower = {k[2]: k for k in face if k[1] == row}
                rings = [lower]
                for j in (0,1):
                    ring = {q:(name,tag,j,q) for q in lower}
                    for q,key in ring.items():
                        anchors[key] = lower[q]
                    rings.append(ring)
                rings.append(upper)
                for j in range(3):
                    quad = [rings[j + (k[1] != row)][k[2]] for k in face]
                    result.append((quad, trim if j < 2 else ("top" if name == "belt" else mat)))
                continue
        # A riding tunic opens high over each outside hip. Front and back
        # panels share the thigh surface above their hem, with no second
        # layer underneath that can shear through in a deep seated fold.
        if outfit == "tunic" and "L" in tags and "T" in tags:
            thigh = [k for k in face if k[0] in ("L","RL")]
            if len(thigh) == 2:
                mat = "top"
        if outfit == "tunic" and any(k[0] in ("C","RC") for k in face):
            mat = "top"
        if outfit == "tunic" and tags == {"L"} and {k[1] for k in face} == {1,2}:
            # Sew the underturn to the next legging ring. The back of the knee
            # can fold into a seat without an independent shell over the thigh.
            side = face[0][0]
            current = face
            for row, material in ((1,"top"), (2,"band"), (3,"band")):
                layer = []
                for key in current:
                    if key[0] == side and key[1] == 2:
                        seam = ("skirt",side,row,key[2])
                        anchors[seam] = (side,1,key[2])
                        layer.append(seam)
                    else:
                        layer.append(key)
                sector = {k[2] for k in face}
                panel = sector <= {0,1,2,3} or sector <= {5,6,7,8}
                result.append((layer, material if panel else "shorts"))
                current = [("skirt",side,row,key[-1]) if key[0] != side or key[1] == 1 else key for key in current]
            result.append((current,"shorts"))
        else:
            result.append((face, mat))
    return result, anchors


def tailor(v, anchors, outfit):
    for tag in ("A", "RA"):
        for q in range(10):
            # Leave flexion room behind the elbow. Both sides of the short
            # cuff follow the upper arm, proximal to the forearm fold.
            v[tag,3,q] = .88*v[tag,2,q] + .12*v[tag,3,q]
        for r, ease in ((1, .06), (2, .10), (3, .12)):
            ring = [v[tag, r, i] for i in range(10)]
            center = np.mean(ring, axis=0)
            for p in ring:
                p[:] += (p - center) * ease
    for r, ease in enumerate((.02, .04, .045, .025, .09, .065, .050, .04, .034, .032, .030, .085)):
        ring = [v["T", r, i] for i in range(NT)]
        center = np.mean(ring, axis=0)
        for p in ring:
            lateral = abs(p[0]-center[0])/max(abs(v["T",r,4][0]), .001)
            if r in (0,1):
                p[2] += (.083 if r==0 else .045)*min(1,lateral)**2
            p[1] += (p[1]-center[1]) * ease
            p[0] += (p[0]-center[0]) * (-.20 if r <= 2 else (-.09 if r < 8 else .012))
    if outfit == "tunic":
        for tag in ("L","RL"):
            for q in range(10):
                # The skirt rises at the outside seam, above the low wrist in
                # an arms-down stride. The front and rear tails retain their fall.
                p = v[tag,1,q]
                lateral = max(0, math.cos((q-4)*math.pi/5))
                p[0] *= 1-.17*lateral
                p[2] += .065*lateral
                # Raise the outside quarters into the vent. The long centre
                # portion hangs vertically while fingertips clear the sides.
                hip = v["T",0,(q if tag == "L" else -q)%NT]
                vent = max(0,1-abs(q-4)/4)
                p += (.68 * vent) * (hip-p)
                # The outside of the thigh seam lies above the widest arc
                # of the hand. The saddle and its medial volume remain full.
                width = abs(p[0])
                side_fraction = min(1.0, width/max(.001,abs(v["T",0,4][0])))
                p[0] *= 1-.32*side_fraction
                p[2] = min(p[2] + .084 * side_fraction, hip[2]-.032)
    if outfit == "shirt":
        for tag in ("L","RL"):
            for r in range(2,9):
                ring = [v[tag,r,q] for q in range(10)]
                center = np.mean(ring,axis=0)
                for p in ring:
                    p[:2] += (p-center)[:2] * (.14 if r in (3,4,7,8) else .10)
    for key, anchor in anchors.items():
        name, side, row, i = key
        if name == "apron":
            sign = 1 if side == "L" else -1
            if row < 2:
                p = v[anchor].copy()
                width = abs(v["T",2-row,4][0])
                depth = v["T",2-row,0][1]
                p[0] = sign*width*(.008 + .53*i/3)
                p[1] = depth*(1.025 + .04*math.sin(math.pi*i/3) - .09*(i/3)**2)
                if row == 0:
                    p[2] += .004
            else:
                center = np.mean([v[side,1,q] for q in range(10)],axis=0)
                hit = v[side,1,1]
                size = abs(center[0])
                p = center.copy()
                p[0] = sign * size * (.018 + .95*i/3)
                p[1] = min(v[side,1,j][1] for j in (0,1,2,3)) - size*(.25+.10*math.cos(2*i))
                p[2] = hit[2] - size*((.10,.99,1.08)[row-2] - .15*(i/3)**2)
            v[key] = p
            continue
        if name != "skirt":
            tag,r,q = anchor
            count = NT if tag == "T" else 10
            center = np.mean([v[tag,r,j] for j in range(count)],axis=0)
            radial = v[anchor] - center
            if tag == "T" or tag.endswith("L"):
                radial[2] = 0
            offset, turn = {"belt":(.10,.015),"collar":(.16,.02),
                            "boot":(.18,.01),"cuff":(.145,.005),
                            "shirthem":(.13,.01)}[name]
            # Tops run upwards; legs and arms run outwards from the trunk.
            travel = v[tag,r+1,q]-v[anchor]
            v[key] = v[anchor] + ((.40 if name == "belt" else .13) if row == 0 else (.46 if name == "belt" else .15))*travel + (offset if row == 0 else turn)*radial
            continue
        p = v[anchor].copy()
        lower = v[side, 2, i]
        center = np.mean([v[side, 1, q] for q in range(10)], axis=0)
        radial = p - center
        slit = abs(math.sin(math.radians((i-1.5)*36)))
        fall = (.30, .38, .39)[row-1] * (1-.85*slit**3)
        p += fall * (lower-p)
        p[1] += radial[1] * ((.18, .19, .035)[row-1] + .055*math.cos(i*math.pi/2))
        v[key] = p
