"""Measure crossing skin triangles and strain on exported, morphed and posed garment surfaces."""

import json
import sys
from pathlib import Path

import numpy as np

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
from pack_play import append_np_accessor, read_accessor_np, read_glb, write_glb

sys.path.insert(0, str(HERE.parents[1] / "characters"))
from cloth_check import quat


def overhead(doc):
    return {
        i: [0, 0, np.sin(np.deg2rad(sign * 41)), np.cos(np.deg2rad(41))]
        for i, node in enumerate(doc["nodes"])
        for side, sign in (("L", -1), ("R", 1))
        if node.get("name") == f"J_Bip_{side}_UpperArm"
    }


def reach_copy(source, output, *, reset=False):
    doc, buf = read_glb(source)
    t = append_np_accessor(doc, buf, np.array([0.0, 1.0]), "SCALAR", with_minmax=True)
    clip = {"name": "two_arm_reach", "samplers": [], "channels": []}
    channels = {(node, "rotation"): q for node, q in overhead(doc).items()}
    if reset:
        # A previous shot can leave unkeyed joints posed. Explicitly hold all
        # remaining clip channels at bind, exactly as posed({}) does below.
        for take in doc["animations"]:
            for ch in take["channels"]:
                target = ch["target"]
                node, path = target["node"], target["path"]
                if path in ("rotation", "translation"):
                    default = [0, 0, 0, 1] if path == "rotation" else [0, 0, 0]
                    channels.setdefault((node, path), doc["nodes"][node].get(path, default))
    for (node, path), q in channels.items():
        a = append_np_accessor(doc, buf, np.array([q, q]), "VEC4" if path == "rotation" else "VEC3")
        clip["channels"].append(
            {"sampler": len(clip["samplers"]), "target": {"node": node, "path": path}}
        )
        clip["samplers"].append({"input": t, "output": a})
    doc["animations"].append(clip)
    write_glb(output, doc, buf)


def crossings(points, faces, outer, inner):
    """Count outside endpoints of inner faces which cross an outer face, ignoring coincident seams."""
    from mathutils.bvhtree import BVHTree

    v = points.tolist()
    shell, skin = faces[outer], faces[inner]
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


def covered(rest, faces, outer, inner):
    """Register inner vertices under the cloth in bind, including fully covered triangles."""
    from mathutils.bvhtree import BVHTree

    shell = faces[outer]
    tree = BVHTree.FromPolygons(rest.tolist(), shell.tolist(), all_triangles=True)
    records = []
    for i in np.unique(faces[inner]):
        hit, normal, face, distance = tree.find_nearest(rest[i], 0.04)
        if hit is None or distance < 1e-6:
            continue
        # Reject a point beside a free edge and points on the exposed side.
        if np.dot(rest[i] - hit, normal) < -0.995 * distance:
            records.append((i, face))
    pairs = np.asarray(records, dtype=int).reshape(-1, 2)
    return pairs[:, 0], shell[pairs[:, 1]]


def outside(points, faces, outer, inner, registration):
    ids, tris = registration
    a, b, c = points[tris].transpose(1, 0, 2)
    normal = np.cross(b - a, c - a)
    emerged = np.einsum("ij,ij->i", points[ids] - a, normal) > 1e-6 * np.linalg.norm(normal, axis=1)
    return np.union1d(ids[emerged], crossings(points, faces, outer, inner))


def selftest():
    faces = np.array([[0, 1, 2], [3, 4, 5]])
    points = np.array([[-2, -2, 0], [2, -2, 0], [0, 2, 0], [0, 0, 1], [0.3, 0.3, -1], [-0.3, 0.3, -1]], float)
    assert len(crossings(points, faces, [0], [1])) == 1
    points[3, 2] = -0.1
    assert len(crossings(points, faces, [0], [1])) == 0
    points[3:, 2] = -0.01
    registration = covered(points, faces, [0], [1])
    assert len(outside(points, faces, [0], [1], registration)) == 0
    points[3:, 2] = 0.01
    assert len(outside(points, faces, [0], [1], registration)) == 3
    keys = contact_keys(points, ["hand"] * len(points), [3, 4, 5])
    assert split_contacts(keys, {keys[0], ("other", 0, 0, 0)}) == (1, 2)
    assert split_contacts(keys, set()) == (0, 3)
    # An equal count at a different vertex or on the opposite thigh is caused.
    raw = [(keys[0], "left thigh"), (keys[1], "left thigh")]
    bare = {(keys[0], "left thigh"), (keys[1], "right thigh")}
    assert split_contacts(raw, bare) == (1, 1)
    assert split_contacts(raw, set(reversed(raw))) == (2, 0)
    # The undressed plane ends before the second fingertip. The wider cloth
    # crosses both tips. One outside vertex is intrinsic and one is new.
    tips = np.array([[-1,-1,0],[1,-1,0],[0,1,0],
                     [-4,-2,0],[4,-2,0],[0,4,0],
                     [0,0,.1],[.05,0,-.1],[0,.05,-.1],
                     [1.5,0,.1],[1.55,0,-.1],[1.5,.05,-.1]])
    triangles = np.arange(12).reshape(4,3)
    bare_hits = crossings(tips, triangles, [0], [2,3])
    cloth_hits = crossings(tips, triangles, [1], [2,3])
    assert bare_hits.tolist() == [6] and cloth_hits.tolist() == [6,9]
    assert split_contacts(cloth_hits, set(bare_hits)) == (1,1)
    # The long coat substitutes a cloth forearm for skin above its cuff.
    # Both the waxed sleeve and its leather turn count against the torso.
    pieces = [{"material": m, "extras": {"sleeveTriangles": 1}} for m in (2, 4)]
    sleeve = marked_faces(pieces, np.array([3, 5, 2, 4]), "sleeveTriangles")
    assert crossings(tips, triangles, [1], sleeve).tolist() == [6, 9]


def marked_faces(primitives, materials, field, *, tail=False):
    """Ranges at either end of a single draw per material in the foundation."""
    mask = np.zeros(len(materials), dtype=bool)
    for prim in primitives:
        count = prim.get("extras", {}).get(field, 0)
        if count:
            ids = np.flatnonzero(materials == prim["material"])
            assert 0 < count <= len(ids)
            mask[ids[-count:] if tail else ids[:count]] = True
    return mask


def load_surface(source, *, hair=False):
    doc, buf = read_glb(source)
    get = lambda i: read_accessor_np(doc, buf, i)
    cloth_ids = [
        i
        for i, m in enumerate(doc["materials"])
        if m["name"] in ("Foundation_top_CLOTH", "Foundation_overcloth_CLOTH", "Foundation_band_CLOTH")
    ]
    skin_ids = [i for i, m in enumerate(doc["materials"]) if m["name"].endswith("_SKIN")]
    keep = set(cloth_ids + skin_ids + [3, 4])
    if hair:
        keep = {i for i, m in enumerate(doc["materials"]) if m["name"].endswith(("_HAIR", "_CLOTH"))}
    positions, joints, weights, faces, materials = [], [], [], [], []
    offset = 0
    for mesh in doc["meshes"]:
        for part in mesh["primitives"]:
            if part["material"] not in keep:
                continue
            attr = part["attributes"]
            p = get(attr["POSITION"])
            for w, target in zip(mesh["weights"], part["targets"]):
                p += w * get(target["POSITION"])
            positions.extend(p)
            weights.extend(get(attr["WEIGHTS_0"]))
            joints.extend(get(attr["JOINTS_0"]))
            tris = get(part["indices"]).reshape(-1, 3).astype(int) + offset
            faces.extend(tris)
            materials.extend([part["material"]] * len(tris))
            offset += len(p)
    points = np.array(positions)
    faces, mats = np.array(faces), np.array(materials)
    indices, ws = np.array(joints), np.array(weights)
    skin = doc["skins"][0]
    ibm = get(skin["inverseBindMatrices"]).reshape(-1, 4, 4).transpose(0, 2, 1)
    nodes = doc["nodes"]

    def posed(channels):
        frames = {}

        def visit(i, parent):
            n = nodes[i]
            mat = np.eye(4)
            mat[:3, :3] = quat(channels.get((i, "rotation"), n.get("rotation", [0, 0, 0, 1]))) * n.get(
                "scale", [1] * 3
            )
            mat[:3, 3] = channels.get((i, "translation"), n.get("translation", [0] * 3))
            frames[i] = parent @ mat
            for child in n.get("children", []):
                visit(child, frames[i])

        for i in doc["scenes"][0]["nodes"]:
            visit(i, np.eye(4))
        palette = np.array([frames[i] for i in skin["joints"]]) @ ibm
        blend = np.einsum("vi,vijk->vjk", ws, palette[indices])
        return np.einsum("vij,vj->vi", blend[:, :3, :3], points) + blend[:, :3, 3]

    names = np.array([nodes[i]["name"] for i in skin["joints"]])
    owners = names[indices[np.arange(len(ws)), ws.argmax(axis=1)]]
    return doc, get, cloth_ids, skin_ids, points, faces, mats, indices, ws, ibm, nodes, skin, posed, owners


def contact_keys(rest, owners, vertices):
    # Match the same anatomical vertex across independently indexed exports.
    # Micrometre rounding tolerates binary roundoff without a nearest-skin guess.
    return [(owners[i], *np.rint(rest[i] * 1e6).astype(int)) for i in vertices]


def split_contacts(keys, intrinsic):
    return sum(k in intrinsic for k in keys), sum(k not in intrinsic for k in keys)


def bare_contacts(source):
    from mathutils.bvhtree import BVHTree
    doc, _, _, skin_ids, _, faces, mats, _, _, _, nodes, _, posed, owners = load_surface(source)
    rest = posed({})
    limb = np.array([any(part in name for part in ("LowerArm", "Hand", "Thumb", "Index", "Middle", "Ring", "Little")) for name in owners])
    inner = np.isin(mats, skin_ids) & limb[faces].all(axis=1)
    trunk = np.array([name.endswith(("_Hips", "_UpperLeg", "_Spine", "_Chest")) for name in owners])
    outer = trunk[faces].all(axis=1)
    cases = [(inner, outer, "arm")]
    for side in ("L","R"):
        thigh = owners == f"J_Bip_{side}_UpperLeg"
        calf = owners == f"J_Bip_{side}_LowerLeg"
        cases.append((calf[faces].all(axis=1), outer, "leg"))
        cases.append((thigh[faces].all(axis=1), outer & ~thigh[faces].any(axis=1), "leg"))
    regions = []
    for source_mask, target_mask, category in cases:
        verts = np.unique(faces[source_mask])
        keys = dict(zip(verts, contact_keys(rest, owners, verts)))
        regions.append((source_mask, target_mask, category, keys, covered(rest,faces,target_mask,source_mask)))
    lookup = {n.get("name"): i for i,n in enumerate(nodes)}

    def at_pose(channels, source_nodes):
        pose = {(lookup[source_nodes[i]["name"]], path): value for (i,path),value in channels.items()}
        points = posed(pose)
        result = {"arm":set(), "leg":set()}
        for inside, outside_mask, category, keys, registration in regions:
            hits = outside(points, faces, outside_mask, inside, registration)
            if not len(hits):
                continue
            surface = faces[outside_mask]
            tree = BVHTree.FromPolygons(points.tolist(), surface.tolist(), all_triangles=True)
            for i in hits:
                triangle = surface[tree.find_nearest(points[i])[2]]
                labels = owners[triangle].tolist()
                result[category].add((keys[i], max(labels, key=labels.count)))
        return result
    return at_pose


def clip_samples(doc, get, target_index, clip):
    """Same thirteen nearest keys for body, cloth and hair, matched by bone name."""
    anim = next(a for a in doc["animations"] if a["name"] == clip)
    channels = []
    for ch in anim["channels"]:
        target = ch["target"]
        sampler = anim["samplers"][ch["sampler"]]
        key = (target_index[doc["nodes"][target["node"]]["name"]], target["path"])
        channels.append((key, get(sampler["input"]), get(sampler["output"])))
    for t in np.linspace(0, max(ts[-1] for _, ts, _ in channels), 13):
        yield float(t), {k: v[np.abs(ts - t).argmin()] for k, ts, v in channels}


def hair_motion(source):
    """Count hair crossing any garment. Do not mask overlaps present at bind."""
    doc, get, _, _, _, faces, mats, _, _, _, nodes, _, posed, _ = load_surface(source, hair=True)
    hair = np.isin(mats, [i for i, m in enumerate(doc["materials"]) if m["name"].endswith("_HAIR")])
    assert hair.any() and (~hair).any()

    def count(channels):
        return len(crossings(posed(channels), faces, ~hair, hair))

    target_index = {node.get("name"): i for i, node in enumerate(nodes)}
    result = {"bind": [[0., count({})]]}
    for clip in ("idle", "walk", "run", "sit_ground", "sword_slash", "wave", "death",
                 "stand_up_ground", "sit_ground_down_f", "sword_overhead"):
        result[clip] = [[round(t, 4), count(pose)] for t, pose in clip_samples(doc, get, target_index, clip)]
    return result


def probe(source, control=None, clips=None):
    doc, get, cloth_ids, skin_ids, points, faces, mats, indices, ws, ibm, nodes, skin, posed, owners = load_surface(source)
    control_pose = bare_contacts(control) if control else None
    animation_doc = doc
    animation_get = get
    if clips:
        animation_doc, animation_buffer = read_glb(clips)
        animation_get = lambda i: read_accessor_np(animation_doc, animation_buffer, i)
    target_index = {node.get("name"): i for i, node in enumerate(nodes)}
    parts = doc["meshes"][0]["primitives"]
    # On a waxed coat the sleeve, collar, hem and belt bindings are grouped
    # at the start of the leather draw. The metal band draw holds the studs.
    trim = marked_faces(parts, mats, "trimTriangles")
    band = faces[trim if trim.any() else mats == 5]
    # Keep each connected trim island whole and identify the region by the
    # dominant skin joint. The clasp and both faces of each lined panel count.
    adjacency = {}
    for a, b, c in band:
        adjacency.setdefault(a, set()).update((b, c))
        adjacency.setdefault(b, set()).update((a, c))
        adjacency.setdefault(c, set()).update((a, b))
    remaining = set(adjacency)
    islands = []
    while remaining:
        queue = [remaining.pop()]
        island = set(queue)
        while queue:
            neighbors = adjacency[queue.pop()] & remaining
            remaining -= neighbors
            island.update(neighbors)
            queue.extend(neighbors)
        islands.append(island)
    bone_names = np.array([nodes[i]["name"] for i in skin["joints"]])
    bone_labels = np.array([name.rsplit("_", 1)[-1] for name in bone_names])
    hip = np.linalg.inv(ibm)[[nodes[i]["name"] for i in skin["joints"]].index("J_Bip_L_UpperLeg"), 1, 3]
    regions = {"skirt hem": set(), "belt": set(), "sleeve trim": set(), "collar": set()}
    for island in islands:
        vertices = np.array(sorted(island))
        votes = np.bincount(
            indices[vertices].ravel(), weights=ws[vertices].ravel(), minlength=len(bone_names)
        )
        dominant = bone_labels[votes.argmax()]
        # A floating centre pleat can be supported at the pelvis while its
        # binding sits down on the thigh. Count that island in the skirt.
        if dominant == "UpperLeg" or (dominant == "Hips" and points[vertices, 1].mean() < 0.84 * hip):
            region = "skirt hem"
        elif dominant in ("UpperArm", "LowerArm"):
            region = "sleeve trim"
        elif dominant in ("UpperChest", "Neck", "Head"):
            region = "collar"
        else:
            assert dominant in ("Hips", "Spine", "Chest"), dominant
            region = "belt"
        regions[region].update(island)
    if not regions["skirt hem"]:
        # On the shirt, the lower torso ring is the turned shirt hem.
        waist = [part for part in islands if part <= regions["belt"]]
        shirt_hem = min(waist,key=lambda part: points[sorted(part),1].mean())
        regions.pop("skirt hem")
        regions["shirt hem"] = shirt_hem
        regions["belt"] -= shirt_hem
    edges = {}
    for region, vertices in regions.items():
        assert vertices, region
        edges[region] = np.array([(a, b) for a in vertices for b in adjacency[a] if a < b])

    def lengths(p, e):
        return np.linalg.norm(p[e[:, 0]] - p[e[:, 1]], axis=1)

    rest = posed({})
    refs = {r: lengths(rest, e) for r, e in edges.items()}
    # The sash uses the boot leather swatch. Its triangles are at the waist.
    leather_belt = (mats == 4) & (points[faces, 1].mean(1) > hip * 0.7)
    shell = np.isin(mats, cloth_ids) | leather_belt
    aprons = [i for i,m in enumerate(doc["materials"]) if m["name"] == "Foundation_overcloth_CLOTH"]
    skirt = (shell & (points[faces, 1].mean(1) < hip + 0.06)) | np.isin(mats,aprons)
    # The detachable canvas and ties share the last triangles of one
    # draw. Test this outer layer against the coat as well as the trousers.
    panel = marked_faces(parts, mats, "apronTriangles", tail=True)
    sleeve = marked_faces(parts, mats, "sleeveTriangles")
    arm = np.char.endswith(owners, "Arm")
    trunk = (shell | (mats == 3)) & ~arm[faces].any(axis=1) & ~sleeve
    skirt |= panel
    has_panel = panel.any()
    skin_mask = np.isin(mats, skin_ids)
    skin_coverage = covered(rest, faces, shell, skin_mask)
    leg_coverage = covered(rest, faces, skirt, mats == 3)
    owners = bone_names[indices[np.arange(len(ws)), ws.argmax(axis=1)]]
    result = {}
    for clip in ("walk", "run", "sit_ground", "sword_slash", "two_arm_reach"):
        if clip == "two_arm_reach":
            samples = [(1.0, {(i, "rotation"): q for i, q in overhead(doc).items()})]
        else:
            samples = clip_samples(animation_doc, animation_get, target_index, clip)
        rows = []
        panel_rows = []
        sleeve_rows = []
        locations = []
        control_rows = []
        leg_control_rows = []
        strain = {k: [] for k in edges}
        for t, pose in samples:
            p = posed(pose)
            from mathutils.bvhtree import BVHTree

            hits = outside(p, faces, shell, skin_mask, skin_coverage)
            legs = outside(p, faces, skirt, mats == 3, leg_coverage)
            rows.append([round(t, 4), len(hits), len(legs)])
            if has_panel:
                panel_rows.append([round(t, 4), len(crossings(p, faces, shell & ~panel, panel))])
            if sleeve.any():
                sleeve_rows.append([round(t, 4), len(crossings(p, faces, trunk, sleeve))])
            eligible = []
            location = {}
            if len(hits):
                shell_faces = faces[shell]
                tree = BVHTree.FromPolygons(p.tolist(), shell_faces.tolist(), all_triangles=True)
                for vertex in hits:
                    triangle = shell_faces[tree.find_nearest(p[vertex])[2]]
                    names = owners[triangle].tolist()
                    target = max(names, key=names.count)
                    if target.endswith(("_Hips", "_UpperLeg", "_Spine", "_Chest")):
                        eligible.append((contact_keys(rest, owners, [vertex])[0], target))
                    key = owners[vertex] + " against " + target
                    location[key] = location.get(key, 0) + 1
            if control_pose:
                intrinsic = control_pose(pose, nodes)
                matched, caused = split_contacts(eligible, intrinsic["arm"])
                leg_keys = []
                if len(legs):
                    skirt_faces = faces[skirt]
                    tree = BVHTree.FromPolygons(p.tolist(), skirt_faces.tolist(), all_triangles=True)
                    for i in legs:
                        tri = skirt_faces[tree.find_nearest(p[i])[2]]
                        labels = owners[tri].tolist()
                        leg_keys.append((contact_keys(rest,owners,[i])[0],max(labels,key=labels.count)))
                matched_legs, caused_legs = split_contacts(leg_keys,intrinsic["leg"])
                control_rows.append([round(t, 4), len(intrinsic["arm"]), matched, caused + len(hits) - len(eligible), caused_legs])
                leg_control_rows.append([round(t, 4), len(intrinsic["leg"]), matched_legs])
            locations.append(location)
            for region, e in edges.items():
                valid = refs[region] > 1e-5
                strain[region].extend(lengths(p, e)[valid] / refs[region][valid])
        result[clip] = {
            "skin_regions": locations,
            "seconds_intrinsic_matched_caused_skin_caused_leggings": control_rows,
            "seconds_intrinsic_legs_matched": leg_control_rows,
            "seconds_skin_leggings": rows,
            "strain_p05_p95": {k: np.percentile(v, [5, 95]).round(4).tolist() for k, v in strain.items()},
        }
        if has_panel:
            result[clip]["seconds_apron_shell"] = panel_rows
        if sleeve_rows:
            result[clip]["seconds_sleeve_shell"] = sleeve_rows
    return result


if __name__ == "__main__":
    args = sys.argv[sys.argv.index("--") + 1 :]
    selftest()
    if args:
        import argparse

        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("source", type=Path)
        parser.add_argument("output", type=Path)
        parser.add_argument("control", type=Path, nargs="?")
        parser.add_argument("--clips", type=Path, help="sample this clip library by joint name on both existing exports")
        parser.add_argument("--hair-motion", action="store_true", help="probe the hair against all garment draws")
        a = parser.parse_args(args)
        if a.hair_motion and (a.control or a.clips):
            parser.error("--hair-motion uses the source file's own hair and clips")
        result = hair_motion(a.source) if a.hair_motion else probe(a.source, a.control, a.clips)
        a.output.write_text(json.dumps(result, indent=2) + "\n")
