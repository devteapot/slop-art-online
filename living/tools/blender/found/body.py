"""Build a body-only foundation GLB from the shared clip library."""

import argparse
import sys
from array import array
from pathlib import Path

import bmesh
import bpy
import numpy as np
from mathutils import Matrix, Quaternion, Vector

HERE = Path(__file__).resolve().parent
sys.path[:0] = [str(HERE), str(HERE.parents[1])]
from clothing import PALETTES, garment_weights, pattern, tailor
from cage import ARM, ARMALPHA, BASE, CHILD_ARM, CHILD_LEG, ELDER_ARM, FN, MORPHS, NT, NTOR, full, srgb, topology
from merge_primitives import append_accessor, read_accessor, read_glb, write_glb

PRESETS = {
    "base": (1.80, {}),
    "woman": (1.67, {"Sex_Female": 1.0, "Face_Round": 0.16}),
    "man": (1.86, {"Sex_Male": 1.0, "Jaw_Square": 0.65, "Build_Heavy": 0.20}),
    "elder": (1.70, {"Sex_Male": 0.22, "Age_Elder": 1.0, "Face_Long": 0.5}),
    "child": (1.20, {"Age_Child": 1.0, "Face_Round": 0.65}),
}
MATERIALS = {
    "skin": "#e8bda5",
    "face": "#e8bda5",
    "top": "#74869a",
    "shorts": "#3e4b5a",
    "shoes": "#5a4951",
    "band": "#495a68",
}


def joint_frames(doc, overrides=None):
    matrices = {}

    def visit(i, parent):
        node = doc["nodes"][i]
        if overrides and i in overrides:
            node = node | overrides[i]
        x, y, z, w = node.get("rotation", [0, 0, 0, 1])
        local = Matrix.LocRotScale(
            Vector(node.get("translation", [0, 0, 0])),
            Quaternion((w, x, y, z)),
            Vector(node.get("scale", [1, 1, 1])),
        )
        matrices[i] = parent @ local
        for child in node.get("children", []):
            visit(child, matrices[i])

    visit(next(i for i, n in enumerate(doc["nodes"]) if n["name"] == "Armature"), Matrix.Identity(4))
    return matrices


def axes(points):
    return np.asarray(points)[..., [0, 2, 1]] * [-1, 1, 1]


def weights(key, point, mix):
    child = mix.get("Age_Child", 0)
    collar_influence = 1 - 0.57 * mix.get("Sex_Female", 0)
    tag, *idx = key
    side = "R" if tag.startswith("R") else "L"
    tag = tag.removeprefix("R")
    limb = "J_Bip_" + side + "_"
    center = "J_Bip_C_"

    def along(names, anchors, x):
        i = np.clip(np.searchsorted(anchors, x) - 1, 0, len(names) - 2)
        t = np.clip((x - anchors[i]) / (anchors[i + 1] - anchors[i]), 0, 1)
        t = t * t * (3 - 2 * t)
        return {names[i]: 1 - t, names[i + 1]: t}

    if tag in ("F", "TH"):
        finger, r = (FN[idx[0]], idx[1]) if tag == "F" else ("Thumb", idx[0])
        return along([limb + finger + str(i) for i in (1, 2, 3)], [1, 2.8, 4], r)
    if tag == "A" and idx[0] <= 3 or tag == "T" and 5 <= idx[0] <= 10:
        x = abs(point[0])
        side = "L" if point[0] >= 0 else "R"
        # Spread the change in rotation from sternum to upper arm. A sharp
        # transition at the sleeve seam bunches the underside as the arm drops.
        cuff = np.clip((x - 0.045) / 0.12, 0.0, 1.0)
        upper = np.interp(x, [0.045, 0.168, 0.235, 0.37], [0.0, 0.82, 0.85, 1.0])
        if tag == "T":
            fade = np.clip((idx[0] - 4) / 3, 0.0, 1.0)
            cuff *= fade
            upper *= fade
            # Near the collar, head movement and arm lowering diverge.
            # Keep the upper acromion with the clavicle; the axilla follows the arm.
            upper *= 1 - collar_influence * np.interp(idx[0], [8, 9, 10], [0.0, 0.28, 0.68])
        else:
            cap_length = 3 - child
            upper *= 1.0 - 0.42 * collar_influence * max(0.0, np.cos(np.radians(ARMALPHA[idx[1]]))) * max(
                0.0, (cap_length - idx[0]) / (cap_length - 1)
            )
        if child:
            # The juvenile neck occupies more of the shoulder span. Anchor the
            # medial chest to the clavicle and finish the blend on the deltoid.
            if tag == "T":
                lateral = abs(np.sin(idx[1] * 2 * np.pi / NT))
                transfer = 0.10 + 0.52 * lateral**4
            else:
                transfer = np.interp(idx[0], [1, 2, 3], [0.86, 1.0, 1.0])
            upper *= 1 - child * (1 - transfer)
        return {
            center + "UpperChest": 1 - cuff,
            f"J_Bip_{side}_Shoulder": cuff - upper,
            f"J_Bip_{side}_UpperArm": upper,
        }
    if tag == "A":
        r = idx[0]
        if r <= 7:
            return along([limb + "UpperArm", limb + "LowerArm"], [3.7, 6.3], r)
        return along([limb + "LowerArm", limb + "Hand"], [8, 10], r)
    if tag in ("L", "LP"):
        r = idx[0] if idx else 15
        if r < 3:
            side_mix = np.clip(0.5 + point[0] / (0.20 if r == 1 else 0.09), 0.0, 1.0)
            leg_share = 0.78 if r == 1 else 0.97
            return {
                center + "Hips": 1 - leg_share,
                "J_Bip_L_UpperLeg": leg_share * side_mix,
                "J_Bip_R_UpperLeg": leg_share * (1 - side_mix),
            }
        if r < 9:
            return along([limb + "UpperLeg", limb + "LowerLeg"], [3.65, 6.35], r)
        return along([limb + "LowerLeg", limb + "Foot", limb + "ToeBase"], [9, 11.4, 14], r)
    # Blend the saddle across both femurs so the medial thigh does not pull
    # against a rigid perineal pole when the legs rotate out in a ground sit.
    if tag == "C" or tag == "T" and idx[0] <= 1:
        leg_share = 0.68 if tag == "C" else (0.54 if idx[0] == 0 else 0.14)
        side_mix = np.clip(0.5 + point[0] / 0.13, 0.0, 1.0)
        return {
            center + "Hips": 1 - leg_share,
            "J_Bip_L_UpperLeg": leg_share * side_mix,
            "J_Bip_R_UpperLeg": leg_share * (1 - side_mix),
        }
    if tag in ("HP", "E") or idx[0] >= NTOR:
        return {center + "Head": 1}
    r = idx[0]
    return along(
        [center + n for n in ["Hips", "Spine", "Chest", "UpperChest", "Neck", "Head"]],
        [1, 3, 6, 10, 12.5, 14],
        r,
    )


def subdivide(points, faces, skin, level, panels=None):
    me = bpy.data.meshes.new("Body cage")
    me.from_pydata(points.tolist(), [], [f for f, m in faces])
    surface_names = list(MATERIALS)
    if any(mat == "skirt_side" for _, mat in faces):
        surface_names.extend(("skirt_side", "skirt_leaf", "skirt_facing"))
    if any(mat == "storm" for _, mat in faces):
        import oilskin
        surface_names.extend(oilskin.PIECES)
    for name in surface_names:
        me.materials.append(bpy.data.materials.new(name))
    for poly, (_, mat) in zip(me.polygons, faces):
        poly.material_index = surface_names.index(mat)
    bm = bmesh.new()
    bm.from_mesh(me)
    bmesh.ops.recalc_face_normals(bm, faces=bm.faces)
    # An open pleat has no enclosed volume to define its outward face.
    if panels:
        bm.faces.ensure_lookup_table()
        for (_, facing), face_ids in panels.items():
            outward = -1 if facing == "front" else 1
            region = [bm.faces[i] for i in face_ids]
            if outward * sum(face.normal.y * face.calc_area() for face in region) < 0:
                bmesh.ops.reverse_faces(bm, faces=region)
    bm.to_mesh(me)
    bm.free()
    ob = bpy.data.objects.new("Body cage", me)
    bpy.context.collection.objects.link(ob)
    for i, ws in enumerate(skin):
        for name, w in ws.items():
            group = ob.vertex_groups.get(name) or ob.vertex_groups.new(name=name)
            group.add([i], w, "REPLACE")
    sub = ob.modifiers.new("Catmull-Clark", "SUBSURF")
    sub.levels = level

    def evaluate(coords):
        me.vertices.foreach_set("co", coords.ravel())
        me.update()
        bpy.context.view_layer.update()
        return ob.evaluated_get(bpy.context.evaluated_depsgraph_get()).data

    return ob, evaluate


def pose_palette(doc, buf, indices, mats, clip, seconds):
    """Skin matrices in a shared fitting pose, sampled on the original timeline."""
    take = next(a for a in doc["animations"] if a["name"] == clip)
    pose = {}
    for channel in take["channels"]:
        sampler = take["samplers"][channel["sampler"]]
        times, _ = read_accessor(doc, buf, sampler["input"])
        values, _ = read_accessor(doc, buf, sampler["output"])
        frame = int(np.argmin(abs(np.array(times) - seconds)))
        target = channel["target"]
        width = 4 if target["path"] == "rotation" else 3
        pose.setdefault(target["node"], {})[target["path"]] = values[frame * width : (frame + 1) * width]
    posed = joint_frames(doc, pose)
    return np.array([np.array(posed[i] @ mats[i].inverted()) for i in indices])


def skin_table(ob, mesh, names):
    dense = np.zeros((len(mesh.vertices), len(names)))
    for vertex in mesh.vertices:
        for group in vertex.groups:
            dense[vertex.index, names.index(ob.vertex_groups[group.group].name)] = group.weight
    js = np.argsort(-dense, axis=1)[:, :4]
    ws = np.take_along_axis(dense, js, axis=1)
    assert np.all(ws.sum(axis=1) > 0)
    return dense, js, ws / ws.sum(axis=1)[:, None]


def undressed_reference(joints, names, mix, level):
    faces = topology()
    keys = list(dict.fromkeys(k for face, _ in faces for k in face))
    ids = {k: i for i, k in enumerate(keys)}
    def coords(params):
        verts = full(params, joints)
        return np.array([verts[k] for k in keys])
    points = coords(BASE)
    ob, evaluate = subdivide(points, [([ids[k] for k in face], mat) for face, mat in faces],
                             [weights(k, p, mix) for k, p in zip(keys, points)], level)
    mesh = evaluate(points)
    mesh.calc_loop_triangles()
    faces = np.array([tuple(t.vertices) for t in mesh.loop_triangles])
    _, js, ws = skin_table(ob, mesh, names)
    base = axes([tuple(v.co) for v in mesh.vertices])
    shaped = base.copy()
    for name, weight in mix.items():
        if weight:
            mesh = evaluate(coords(BASE | MORPHS[name]))
            shaped += weight * (axes([tuple(v.co) for v in mesh.vertices]) - base)
    return shaped, faces, js, ws


def generate(args):
    doc, buf = read_glb(args.rig)
    mats = joint_frames(doc)
    indices = [i for i in mats if doc["nodes"][i]["name"] != "Armature"]
    assert len(indices) == 82
    names = [doc["nodes"][i]["name"] for i in indices]
    joints = {name: axes(mats[i].translation) for i, name in zip(indices, names)}
    faces = topology()
    anchors = {}
    coat = args.outfit == "oilskin"
    foundation = "shirt" if coat else args.outfit
    if args.outfit != "none":
        faces, anchors = pattern(faces, foundation)
        MATERIALS.update(zip(("top", "band", "shorts", "shoes"), PALETTES[args.palette]))
    if coat:
        import oilskin
        MATERIALS["overcloth"] = "#ffffff"
        shirt_anchors = anchors.copy()
        faces = oilskin.cut(faces, anchors)
    keys = list(dict.fromkeys(k for face, _ in faces for k in face))
    ids = {k: i for i, k in enumerate(keys)}
    panels = {}
    for i, (face, _) in enumerate(faces):
        key = face[0]
        if key[0] in ("gore", "underfold"):
            panels.setdefault((key[:2], key[4]), []).append(i)
    faces = [([ids[k] for k in face], "band" if args.outfit == "none" and face[0][:2] == ("T", 2) else m) for face, m in faces]

    def coords(params):
        verts = full(params, joints)
        if coat:
            oilskin.fit(verts, shirt_anchors, args.level)
        elif args.outfit != "none":
            tailor(verts, anchors, args.outfit, args.level)
        return np.array([verts[k] for k in keys])

    height, mix = PRESETS[args.preset]
    mix = dict(mix)
    for expression in args.weight:
        name, val = expression.split("=")
        if name not in MORPHS or not 0 <= float(val) <= 1:
            raise ValueError(expression)
        mix[name] = float(val)
    if args.build is not None:
        mix["Build_Heavy"] = max(args.build, 0)
        mix["Build_Slim"] = max(-args.build, 0)
    points = coords(BASE)
    skin = [weights(anchors.get(k, k), p, mix) for k, p in zip(keys, points)]
    if args.outfit != "none":
        skin = [garment_weights(k, anchors.get(k,k), p, foundation, original)
                for k, p, original in zip(keys, points, skin)]
    if coat:
        skin = [oilskin.coat_weights(k, anchors.get(k, k), w) for k, w in zip(keys, skin)]
    ob, evaluate = subdivide(points, faces, skin, args.level, panels)

    def surface(coords):
        me = evaluate(coords)
        return tuple(axes([tuple(getattr(v, field)) for v in me.vertices]) for field in ("co", "normal"))

    base, normals = surface(points)
    me = evaluate(points)
    me.calc_loop_triangles()
    triangles = [(list(t.vertices), t.material_index) for t in me.loop_triangles]
    influences, js, ws = skin_table(ob, me, names)

    def acc(values, typ, ct=5126):
        code = {5126: "f", 5123: "H"}[ct]
        return append_accessor(doc, buf, array(code, np.asarray(values).ravel()), ct, typ, False)

    # The child's rest offsets follow its shorter limbs. Hips motion is shared;
    # a constant armature offset keeps the soles at ground level.
    child = mix.get("Age_Child", 0)
    root = next(i for i, n in enumerate(doc["nodes"]) if n["name"] == "Armature")
    doc["nodes"][root]["translation"] = [0, -CHILD_LEG * joints["J_Bip_L_UpperLeg"][2] * child, 0]
    if child:
        # Scale animated hips translations by the leg-length ratio. The inverse
        # scale on Hips preserves torso size and the authored joint-local rotations.
        stride = 1 - CHILD_LEG * child
        doc["nodes"][root]["scale"] = [stride] * 3
        doc["nodes"][root]["translation"][1] += (1 - stride) * joints["J_Bip_C_Hips"][2]
        doc["nodes"][indices[names.index("J_Bip_C_Hips")]]["scale"] = [1 / stride] * 3
    for i in indices:
        node = doc["nodes"][i]
        n = node["name"].split("_")[-1]
        if n == "UpperArm":
            node["scale"] = [ARM * (1 - CHILD_ARM * child) * (1 - ELDER_ARM * mix.get("Age_Elder", 0))] * 3
        elif n == "UpperLeg" and child:
            node["scale"] = [1 - CHILD_LEG * child] * 3
    elder = mix.get("Age_Elder", 0)
    if elder:
        # Shorten the thoracic segment to put the shoulder and head pivots
        # inside the settled upper body; undo its scale above that segment.
        chest = names.index("J_Bip_C_Chest")
        upper_chest = names.index("J_Bip_C_UpperChest")
        length = joints["J_Bip_C_UpperChest"][2] - joints["J_Bip_C_Chest"][2]
        settle = 1 - 0.78 * MORPHS["Age_Elder"]["stoop"] * elder / length
        doc["nodes"][indices[chest]]["scale"] = [settle] * 3
        doc["nodes"][indices[upper_chest]]["scale"] = [1 / settle] * 3
    # Reciprocal scales narrow the clavicle without shortening the upper arm.
    shoulder_delta = sum(mix.get(k, 0) * v.get("sh_w", 0) for k, v in MORPHS.items())
    if shoulder_delta:
        for side in "LR":
            clav = "J_Bip_" + side + "_Shoulder"
            humerus = "J_Bip_" + side + "_UpperArm"
            span = abs(joints[humerus][0] - joints[clav][0])
            factor = 1 + shoulder_delta / span
            doc["nodes"][indices[names.index(clav)]]["scale"] = [factor] * 3
            node = doc["nodes"][indices[names.index(humerus)]]
            node["scale"] = [v / factor for v in node.get("scale", [1] * 3)]
    mats = joint_frames(doc)
    # Skinning transforms normals by one local matrix per vertex. Across
    # a rapidly changing weight field that matrix misses the slope between
    # adjacent vertices. Fit the shoulder normals to the lowered-arm surface.
    transform = np.einsum("vi,vijk->vjk", ws, pose_palette(doc, buf, indices, mats, "idle", 1.0)[js])
    tri_ids = np.asarray([tri for tri, _ in triangles])
    upper = [i for i, name in enumerate(names) if name.endswith(("Shoulder", "UpperArm"))]
    influence = np.clip(influences[:, upper].sum(axis=1) * 4, 0.0, 1.0)[:, None]

    def unit(v):
        return v / np.maximum(np.linalg.norm(v, axis=1, keepdims=True), 1e-12)

    def shoulder_normals(points, original):
        deformed = np.einsum("vij,vj->vi", transform[:, :3, :3], points) + transform[:, :3, 3]
        a, b, c = deformed[tri_ids].transpose(1, 0, 2)
        face = np.cross(b - a, c - a)
        field = np.zeros_like(points)
        for ids in tri_ids.T:
            np.add.at(field, ids, face)
        # Roll the cel terminator around the deltoid. Its underside faces
        # the flank in a lowered pose; a softly rounded side plane keeps that
        # concavity from casting a triangular normal shade down the shirt.
        field = unit(field)
        side = np.sign(deformed[:, 0])
        lateral = side * field[:, 0]
        proxy = field.copy()
        proxy[:, 0] = side * np.maximum(lateral, 0.35)
        proxy[:, 1] = np.maximum(field[:, 1], 0.20)
        blend = np.clip((abs(base[:, 0]) - 0.065) / 0.07, 0.0, 1.0) * np.clip(
            (0.36 - abs(base[:, 0])) / 0.10, 0.0, 1.0
        )
        field = unit(field + blend[:, None] * (unit(proxy) - field))
        surface_normal = unit(np.einsum("vji,vj->vi", transform[:, :3, :3], field))
        shaded = unit(original + 0.90 * influence * (surface_normal - original))
        if args.outfit == "tunic" and elder:
            # Smooth the front return of the collar into the stooped upper chest.
            blend = np.clip(1 - abs(base[:, 1] - collar_height) / .062, 0, 1)
            blend *= np.clip(-base[:, 2] / .035, 0, 1) * elder
            proxy = unit(np.column_stack((base[:, 0] * 5, np.full(len(base), .45), -np.ones(len(base)))))
            shaded = unit(shaded + blend[:, None] * (proxy - shaded))
        return shaded

    collar_height = points[ids["T", 11, 0], 2]
    normals = shoulder_normals(base, normals)
    shaped = base.copy()
    targets = []
    for name, over in MORPHS.items():
        v, n = surface(coords(BASE | over))
        delta = v - base
        targets.append((delta, shoulder_normals(v, n) - normals))
        shaped += mix.get(name, 0) * delta
    if foundation == "shirt":
        from clothing import fit_shirt_vent
        reference = undressed_reference(joints, names, mix, args.level)
        walking = np.array([pose_palette(doc, buf, indices, mats, "walk", t) for t in (1/6, 1/4)])
        vent = fit_shirt_vent(shaped, js, ws, names, reference, walking)
        base += vent
    if coat:
        leg_scale = 1 - CHILD_LEG * child
        hip = joints["J_Bip_L_UpperLeg"][2] * leg_scale
        oilskin.trouser_rise(base, shaped, js, ws, triangles, MATERIALS, names, hip, leg_scale, args.level)
        base[:, 0] += oilskin.vent_ease(shaped + vent, hip)
        base, normals, js, ws, targets, triangles, apron_triangles = oilskin.finish(
            base, normals, js, ws, targets, triangles, MATERIALS, mix, args.level, not args.no_apron, transform,
        )
    if args.outfit == "tunic":
        from clothing import bind_skirt
        hem_height = points[ids["L", 2, 4], 2] - 0.032
        base, normals, js, ws, targets, triangles, border_distance = bind_skirt(
            hem_height, base, normals, js, ws, targets, triangles, MATERIALS, args.level,
            np.einsum("vij,vj->vi", transform[:, :3, :3], shaped) + transform[:, :3, 3],
        )
    primitives = []
    for m in range(len(MATERIALS)):
        if coat:
            used, local, colours, extra = oilskin.piece_indices(m, MATERIALS, triangles, base)
        else:
            tri = [t for t, material in triangles if material == m]
            used, local = np.unique(np.asarray(tri).ravel(), return_inverse=True)
        attrs = {
            "POSITION": acc(base[used], "VEC3"),
            "NORMAL": acc(normals[used], "VEC3"),
            "JOINTS_0": acc(js[used], "VEC4", 5123),
            "WEIGHTS_0": acc(ws[used], "VEC4"),
        }
        if coat and colours is not None:
            attrs["COLOR_0"] = acc(colours, "VEC3")
        if args.outfit == "tunic" and m == list(MATERIALS).index("top"):
            # Map signed distance to the two palette swatches in the face atlas gutter.
            u = 0.525 + 0.019 * np.clip(border_distance[used] / 0.06, -1, 1)
            attrs["TEXCOORD_0"] = acc(np.column_stack((u, np.full(len(u), .94))), "VEC2")
        shapes = [
            {"POSITION": acc(delta[used], "VEC3"), "NORMAL": acc(dn[used], "VEC3")} for delta, dn in targets
        ]
        primitives.append(
            {"attributes": attrs, "indices": acc(local, "SCALAR", 5123), "material": m, "targets": shapes}
        )
        if coat:
            if apron_triangles and m == list(MATERIALS).index("overcloth"):
                extra["apronTriangles"] = apron_triangles
            if extra:
                primitives[-1]["extras"] = extra
    doc["materials"] = [
        {
            "name": ("Foundation_" + n + ("_SKIN" if n in ("skin", "face") else "_CLOTH")),
            "pbrMetallicRoughness": {
                "baseColorFactor": srgb("#ffffff" if coat and n not in ("skin", "face") else c),
                "metallicFactor": 0,
                "roughnessFactor": 0.91,
            },
        }
        for n, c in MATERIALS.items()
    ]
    if coat:
        for name, (rough, metal) in oilskin.FINISHES.items():
            slot = doc["materials"][list(MATERIALS).index(name)]
            slot["pbrMetallicRoughness"].update(roughnessFactor=rough, metallicFactor=metal)
    if args.outfit == "tunic":
        doc["materials"][list(MATERIALS).index("top")]["extras"] = {
            "wovenBorder": [MATERIALS["top"], MATERIALS["band"]]
        }
    doc["meshes"] = [
        {
            "name": "Foundation",
            "primitives": primitives,
            "weights": [mix.get(n, 0) for n in MORPHS],
            "extras": {"targetNames": list(MORPHS)},
        }
    ]
    doc["skins"] = [
        {
            "joints": indices,
            "inverseBindMatrices": acc([np.array(mats[i].inverted()).T for i in indices], "MAT4"),
        }
    ]
    fig = next(i for i, n in enumerate(doc["nodes"]) if n["name"] == "Figure")
    doc["nodes"][fig] = {"name": "Foundation", "mesh": 0, "skin": 0}
    scale = (args.height or height) / np.ptp(shaped[:, 1])
    scene = doc["scenes"][0]
    doc["nodes"].append(
        {
            "name": "Foundation height",
            "children": scene["nodes"],
            "scale": [scale] * 3,
            "rotation": [0, 1, 0, 0],
        }
    )
    scene["nodes"] = [len(doc["nodes"]) - 1]
    args.out.parent.mkdir(exist_ok=True, parents=True)
    write_glb(args.out, doc, buf)
    print(args.out, len(triangles), "triangles", scale * np.ptp(shaped[:, 1]), "m")


parser = argparse.ArgumentParser()
parser.add_argument("out", type=Path)
parser.add_argument(
    "--rig", type=Path, default=Path("~/slop-assets/current/assets/lookdev/anim/own-clips.glb").expanduser()
)
parser.add_argument("--level", type=int, choices=[1, 2], default=1)
parser.add_argument("--preset", choices=list(PRESETS), default="base")
parser.add_argument("--weight", action="append", default=[])
parser.add_argument("--height", type=float)
parser.add_argument("--outfit", choices=("tunic", "shirt", "oilskin", "none"), default="none")
parser.add_argument("--palette", choices=PALETTES)
parser.add_argument("--no-apron", action="store_true", help="omit the oilskin's detachable work apron")
parser.add_argument("--build", type=float)
args = parser.parse_args(sys.argv[sys.argv.index("--") + 1 :])
if args.palette is None:
    args.palette = "tide" if args.outfit == "oilskin" else "madder"
if args.no_apron and args.outfit != "oilskin":
    parser.error("--no-apron requires --outfit oilskin")
if (args.build is not None and not -1 <= args.build <= 1) or (
    args.height is not None and not 0 < args.height < float("inf")
):
    parser.error("invalid height or build")
generate(args)
