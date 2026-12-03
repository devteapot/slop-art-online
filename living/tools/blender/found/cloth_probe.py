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


def reach_copy(source, output):
    doc, buf = read_glb(source)
    t = append_np_accessor(doc, buf, np.array([0.0, 1.0]), "SCALAR", with_minmax=True)
    clip = {"name": "two_arm_reach", "samplers": [], "channels": []}
    for node, q in overhead(doc).items():
        a = append_np_accessor(doc, buf, np.array([q, q]), "VEC4")
        clip["channels"].append(
            {"sampler": len(clip["samplers"]), "target": {"node": node, "path": "rotation"}}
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


def probe(source):
    doc, buf = read_glb(source)
    get = lambda i: read_accessor_np(doc, buf, i)
    cloth_ids = [
        i
        for i, m in enumerate(doc["materials"])
        if m["name"] in ("Foundation_top_CLOTH", "Foundation_overcloth_CLOTH", "Foundation_band_CLOTH")
    ]
    skin_ids = [i for i, m in enumerate(doc["materials"]) if m["name"].endswith("_SKIN")]
    positions, joints, weights, faces, materials = [], [], [], [], []
    offset = 0
    for mesh in doc["meshes"]:
        for part in mesh["primitives"]:
            if part["material"] not in (cloth_ids + skin_ids + [3, 4]):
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

    band = faces[mats == 5]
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
    regions = {"skirt hem": set(), "belt": set(), "sleeve trim": set(), "collar": set()}
    for island in islands:
        vertices = np.array(sorted(island))
        votes = np.bincount(
            indices[vertices].ravel(), weights=ws[vertices].ravel(), minlength=len(bone_names)
        )
        dominant = bone_labels[votes.argmax()]
        if dominant == "UpperLeg":
            region = "skirt hem"
        elif dominant == "UpperArm":
            region = "sleeve trim"
        elif dominant in ("UpperChest", "Neck"):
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
    hip = np.linalg.inv(ibm)[[nodes[i]["name"] for i in skin["joints"]].index("J_Bip_L_UpperLeg"), 1, 3]

    def lengths(p, e):
        return np.linalg.norm(p[e[:, 0]] - p[e[:, 1]], axis=1)

    rest = posed({})
    refs = {r: lengths(rest, e) for r, e in edges.items()}
    # The sash uses the boot leather swatch. Its triangles are at the waist.
    leather_belt = (mats == 4) & (points[faces, 1].mean(1) > hip * 0.7)
    shell = np.isin(mats, cloth_ids) | leather_belt
    aprons = [i for i,m in enumerate(doc["materials"]) if m["name"] == "Foundation_overcloth_CLOTH"]
    skirt = (shell & (points[faces, 1].mean(1) < hip + 0.06)) | np.isin(mats,aprons)
    skin_mask = np.isin(mats, skin_ids)
    skin_coverage = covered(rest, faces, shell, skin_mask)
    leg_coverage = covered(rest, faces, skirt, mats == 3)
    owners = bone_names[indices[np.arange(len(ws)), ws.argmax(axis=1)]]
    result = {}
    for clip in ("walk", "run", "sit_ground", "sword_slash", "two_arm_reach"):
        samples = []
        if clip == "two_arm_reach":
            samples.append((1.0, {(i, "rotation"): q for i, q in overhead(doc).items()}))
        else:
            anim = next(a for a in doc["animations"] if a["name"] == clip)
            channels = []
            for ch in anim["channels"]:
                s = anim["samplers"][ch["sampler"]]
                channels.append(
                    ((ch["target"]["node"], ch["target"]["path"]), get(s["input"]), get(s["output"]))
                )
            for t in np.linspace(0, max(ts[-1] for _, ts, _ in channels), 13):
                samples.append((float(t), {k: v[np.abs(ts - t).argmin()] for k, ts, v in channels}))
        rows = []
        locations = []
        strain = {k: [] for k in edges}
        for t, pose in samples:
            p = posed(pose)
            from mathutils.bvhtree import BVHTree

            hits = outside(p, faces, shell, skin_mask, skin_coverage)
            legs = outside(p, faces, skirt, mats == 3, leg_coverage)
            rows.append([round(t, 4), len(hits), len(legs)])
            location = {}
            if len(hits):
                shell_faces = faces[shell]
                tree = BVHTree.FromPolygons(p.tolist(), shell_faces.tolist(), all_triangles=True)
                for vertex in hits:
                    triangle = shell_faces[tree.find_nearest(p[vertex])[2]]
                    names = owners[triangle].tolist()
                    key = owners[vertex] + " against " + max(names, key=names.count)
                    location[key] = location.get(key, 0) + 1
            locations.append(location)
            for region, e in edges.items():
                valid = refs[region] > 1e-5
                strain[region].extend(lengths(p, e)[valid] / refs[region][valid])
        result[clip] = {
            "skin_regions": locations,
            "seconds_skin_leggings": rows,
            "strain_p05_p95": {k: np.percentile(v, [5, 95]).round(4).tolist() for k, v in strain.items()},
        }
    return result


if __name__ == "__main__":
    args = sys.argv[sys.argv.index("--") + 1 :]
    selftest()
    if args:
        Path(args[1]).write_text(json.dumps(probe(args[0]), indent=2) + "\n")
