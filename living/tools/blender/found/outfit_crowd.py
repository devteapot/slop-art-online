"""Put five complete figures in one asset-view scene at the same idle key.

The crowd is a temporary photographic prop. The source GLBs, skinning, materials,
morphs and joint transforms are unchanged. Only the clip time and the placements
are fixed. Bevy draws all five in one exposure, with perspective and shadows.
"""

import numpy as np

from pack_play import compact_glb, read_accessor_np, read_glb, write_glb


def hold_idle(doc, buf):
    """Use the actual 1.0 s key from each figure as its local node transforms."""
    clip = next(a for a in doc["animations"] if a["name"] == "idle")
    for channel in clip["channels"]:
        target = channel["target"]
        sampler = clip["samplers"][channel["sampler"]]
        times = read_accessor_np(doc, buf, sampler["input"])
        key = np.argmin(abs(times - 1.))
        assert abs(times[key] - 1.) < 1e-5
        doc["nodes"][target["node"]][target["path"]] = read_accessor_np(doc, buf, sampler["output"])[key].tolist()
    doc.pop("animations")


def crowd(files, output):
    arrays = ("bufferViews", "accessors", "nodes", "meshes", "materials", "skins", "images", "textures", "samplers")
    scene = {"nodes": []}
    group = {"asset": {"version": "2.0"}, "scene": 0, "scenes": [scene],
             "extensionsUsed": ["KHR_materials_specular"], "buffers": [{}], **{name: [] for name in arrays}}
    data = bytearray()
    for i, path in enumerate(files):
        doc, buf = read_glb(path)
        hold_idle(doc, buf)
        doc, buf = compact_glb(doc, buf)
        while len(data) % 4:
            data.append(0)
        start = {k: len(group[k]) for k in arrays}
        for view in doc["bufferViews"]:
            view["byteOffset"] = len(data) + view.get("byteOffset", 0)
        data.extend(buf)
        for obj in doc["accessors"] + doc["images"]:
            obj["bufferView"] += start["bufferViews"]
        for tex in doc["textures"]:
            tex["sampler"] += start["samplers"]
            tex["source"] += start["images"]
        for material in doc["materials"]:
            texture = material["pbrMetallicRoughness"].get("baseColorTexture")
            if texture:
                texture["index"] += start["textures"]
        for skin in doc["skins"]:
            skin["joints"] = [j + start["nodes"] for j in skin["joints"]]
            skin["inverseBindMatrices"] += start["accessors"]
        for node in doc["nodes"]:
            if "children" in node:
                node["children"] = [c + start["nodes"] for c in node["children"]]
            if "mesh" in node:
                node["mesh"] += start["meshes"]
                node["skin"] += start["skins"]
        for mesh in doc["meshes"]:
            for prim in mesh["primitives"]:
                prim["indices"] += start["accessors"]
                prim["material"] += start["materials"]
                for attrs in [prim["attributes"], *prim.get("targets", [])]:
                    for key in attrs:
                        attrs[key] += start["accessors"]
        for key in arrays:
            group[key].extend(doc[key])
        # Each source normally gets the VRM 0.x half turn in the asset viewer.
        scene["nodes"].append(len(group["nodes"]))
        group["nodes"].append({
            "name": path.stem, "children": [n + start["nodes"] for n in doc["scenes"][doc["scene"]]["nodes"]],
            "translation": [(i - 2) * 1.08, 0, .13 if i % 2 else -.13], "rotation": [0, 1, 0, 0],
        })
    write_glb(output, group, data)
