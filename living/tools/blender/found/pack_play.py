#!/usr/bin/env python3
"""Pack char-found mixes.sh output for opt-in in-game play (`LIVING_GAME_FOUND`).

Pure-Python/numpy post-step on `mixes.sh` output (`SRC/near/<mix>.{glb,face.png}` and
`SRC/far/<mix>.{glb,face.png}`):
  1. strips embedded `animations` (the client binds `lookdev/anim/own-clips.glb`);
  2. bakes the 9 identity morph targets into POSITION and NORMAL, keeping the 15 `Fcl_*`
     expression targets and remapping their VRM `blendShapeGroups` binds;
  3. merges `far/<mix>.glb` in as `Far*` nodes (`FarFoundation`, `FarFace`), sharing near's
     materials so far LOD and the near cap of 8 work;
  4. compacts buffers deterministically and writes `OUT/lookdev/found/<mix>.{glb,face.png}`
     plus a byte-reproducible tarball `found-play-<sha8>.tar.gz` unpacking into
     `living/game/assets/`.

Usage:
  python3 living/tools/blender/found/pack_play.py SRC_DIR OUT_ASSETS_DIR [--tar PATH] [--sha SHA8]
  python3 living/tools/blender/found/pack_play.py --self-test
  blender -b -t 3 --python-exit-code 1 -P living/tools/blender/found/pack_play.py -- \\
      --verify-blender NEAR_DIR PACKED_ASSETS_DIR
"""

import argparse
import copy
import gzip
import hashlib
import io
import json
import shutil
import subprocess
import sys
import tarfile
import tempfile
from pathlib import Path

import numpy as np

TOOLS = Path(__file__).resolve().parents[2]
sys.path.insert(0, str(TOOLS))
from merge_primitives import COUNT, SIZE, read_glb, write_glb  # noqa: E402

MIXES = ("base", "woman", "man", "elder", "child")

NP_DTYPE = {
    5120: np.dtype("<i1"),
    5121: np.dtype("<u1"),
    5122: np.dtype("<i2"),
    5123: np.dtype("<u2"),
    5125: np.dtype("<u4"),
    5126: np.dtype("<f4"),
}


def read_accessor_np(doc, buf, idx):
    """Read glTF accessor `idx` as a numpy array of shape `(count, comps)` (or `(count,)` for SCALAR)."""
    acc = doc["accessors"][idx]
    ct = acc["componentType"]
    dtype = NP_DTYPE[ct]
    comps = COUNT[acc["type"]]
    count = acc["count"]
    bv = doc["bufferViews"][acc["bufferView"]]
    base = bv.get("byteOffset", 0) + acc.get("byteOffset", 0)
    elem = SIZE[ct] * comps
    stride = bv.get("byteStride") or elem
    if stride == elem:
        raw = np.frombuffer(buf, dtype=dtype, count=count * comps, offset=base)
        arr = raw.copy()
    else:
        arr = np.empty(count * comps, dtype=dtype)
        for k in range(count):
            off = base + k * stride
            arr[k * comps : (k + 1) * comps] = np.frombuffer(buf, dtype=dtype, count=comps, offset=off)
    if comps > 1:
        arr = arr.reshape((count, comps))
    return arr


def append_np_accessor(doc, buf, arr, typ, ct=5126, normalized=False, with_minmax=False):
    """Append a numpy array as a new bufferView + accessor in `(doc, buf)`."""
    while len(buf) % 4:
        buf.append(0)
    dtype = NP_DTYPE[ct]
    flat = np.ascontiguousarray(arr, dtype=dtype)
    raw = flat.tobytes()
    bv_idx = len(doc["bufferViews"])
    doc["bufferViews"].append({"buffer": 0, "byteOffset": len(buf), "byteLength": len(raw)})
    buf.extend(raw)
    comps = COUNT[typ]
    count = flat.size // comps
    entry = {"bufferView": bv_idx, "componentType": ct, "count": count, "type": typ}
    if normalized:
        entry["normalized"] = True
    if with_minmax and count > 0:
        shaped = flat.reshape((count, comps)) if comps > 1 else flat
        if comps > 1:
            entry["min"] = [float(x) for x in shaped.min(axis=0)]
            entry["max"] = [float(x) for x in shaped.max(axis=0)]
        else:
            entry["min"] = [float(shaped.min())]
            entry["max"] = [float(shaped.max())]
    acc_idx = len(doc["accessors"])
    doc["accessors"].append(entry)
    return acc_idx


def bake_identity_morphs(doc, buf):
    """Bake non-`Fcl_*` morph targets into POSITION and NORMAL, keeping `Fcl_*` targets.

    Returns `{mesh_idx: {old_target_idx: new_target_idx}}` for retained expression targets.
    """
    node_weights = {}
    for node in doc.get("nodes", []):
        if "mesh" in node and "weights" in node:
            node_weights[node["mesh"]] = list(node["weights"])
            node.pop("weights", None)

    remap = {}
    for m_idx, mesh in enumerate(doc.get("meshes", [])):
        target_names = list(mesh.get("extras", {}).get("targetNames", []))
        weights = list(node_weights.get(m_idx, mesh.get("weights", [0.0] * len(target_names))))
        if not target_names:
            remap[m_idx] = {}
            continue
        if len(weights) < len(target_names):
            weights.extend([0.0] * (len(target_names) - len(weights)))

        keep = [i for i, name in enumerate(target_names) if name.startswith("Fcl_")]
        bake = [i for i, name in enumerate(target_names) if not name.startswith("Fcl_")]
        remap[m_idx] = {old_i: new_i for new_i, old_i in enumerate(keep)}

        for prim in mesh.get("primitives", []):
            targets = prim.get("targets", [])
            if targets and bake:
                pos = read_accessor_np(doc, buf, prim["attributes"]["POSITION"]).astype(np.float64)
                has_nor = "NORMAL" in prim["attributes"]
                nor = read_accessor_np(doc, buf, prim["attributes"]["NORMAL"]).astype(np.float64) if has_nor else None
                pos_changed = False
                nor_changed = False
                for ti in bake:
                    w = float(weights[ti])
                    if w == 0.0:
                        continue
                    t = targets[ti]
                    if "POSITION" in t:
                        pos = pos + w * read_accessor_np(doc, buf, t["POSITION"]).astype(np.float64)
                        pos_changed = True
                    if has_nor and "NORMAL" in t:
                        dn = read_accessor_np(doc, buf, t["NORMAL"]).astype(np.float64)
                        if np.any(dn != 0.0):
                            nor = nor + w * dn
                            nor_changed = True
                if pos_changed:
                    prim["attributes"]["POSITION"] = append_np_accessor(
                        doc, buf, pos.astype(np.float32), "VEC3", 5126, with_minmax=True
                    )
                if nor_changed:
                    norms = np.linalg.norm(nor, axis=1, keepdims=True)
                    nor = np.where(norms > 1e-12, nor / np.maximum(norms, 1e-12), nor)
                    prim["attributes"]["NORMAL"] = append_np_accessor(
                        doc, buf, nor.astype(np.float32), "VEC3", 5126, with_minmax=False
                    )
            if keep and targets:
                prim["targets"] = [targets[i] for i in keep]
            else:
                prim.pop("targets", None)
            if "extras" in prim:
                prim["extras"].pop("face_normals_from", None)
                if not prim["extras"]:
                    prim.pop("extras", None)

        if keep:
            mesh["weights"] = [float(weights[i]) for i in keep]
            mesh.setdefault("extras", {})["targetNames"] = [target_names[i] for i in keep]
        else:
            mesh.pop("weights", None)
            if "extras" in mesh:
                mesh["extras"].pop("targetNames", None)
                if not mesh["extras"]:
                    mesh.pop("extras", None)
    return remap


def copy_accessor(src_doc, src_buf, dst_doc, dst_buf, acc_idx, cache):
    """Copy accessor `acc_idx` from `src` to `dst`, caching by `acc_idx`."""
    if acc_idx in cache:
        return cache[acc_idx]
    acc = src_doc["accessors"][acc_idx]
    arr = read_accessor_np(src_doc, src_buf, acc_idx)
    with_mm = "min" in acc or "max" in acc
    new_idx = append_np_accessor(
        dst_doc,
        dst_buf,
        arr,
        acc["type"],
        acc["componentType"],
        normalized=acc.get("normalized", False),
        with_minmax=with_mm,
    )
    cache[acc_idx] = new_idx
    return new_idx


def compact_glb(doc, buf):
    """Rebuild bufferViews, accessors and the binary buffer containing only referenced data."""
    new_buf = bytearray()
    new_bvs = []
    new_accs = []
    acc_map = {}

    def keep_acc(old_idx, force_minmax=False):
        if old_idx in acc_map:
            if force_minmax and "min" not in new_accs[acc_map[old_idx]]:
                arr = read_accessor_np(doc, buf, old_idx)
                if arr.size > 0:
                    if arr.ndim > 1:
                        new_accs[acc_map[old_idx]]["min"] = [float(x) for x in arr.min(axis=0)]
                        new_accs[acc_map[old_idx]]["max"] = [float(x) for x in arr.max(axis=0)]
                    else:
                        new_accs[acc_map[old_idx]]["min"] = [float(arr.min())]
                        new_accs[acc_map[old_idx]]["max"] = [float(arr.max())]
            return acc_map[old_idx]
        acc = doc["accessors"][old_idx]
        arr = read_accessor_np(doc, buf, old_idx)
        while len(new_buf) % 4:
            new_buf.append(0)
        raw = np.ascontiguousarray(arr, dtype=NP_DTYPE[acc["componentType"]]).tobytes()
        bv_idx = len(new_bvs)
        new_bvs.append({"buffer": 0, "byteOffset": len(new_buf), "byteLength": len(raw)})
        new_buf.extend(raw)
        entry = {
            "bufferView": bv_idx,
            "componentType": acc["componentType"],
            "count": acc["count"],
            "type": acc["type"],
        }
        if acc.get("normalized"):
            entry["normalized"] = True
        if force_minmax or "min" in acc or "max" in acc:
            if arr.size > 0:
                if arr.ndim > 1:
                    entry["min"] = [float(x) for x in arr.min(axis=0)]
                    entry["max"] = [float(x) for x in arr.max(axis=0)]
                else:
                    entry["min"] = [float(arr.min())]
                    entry["max"] = [float(arr.max())]
        new_idx = len(new_accs)
        new_accs.append(entry)
        acc_map[old_idx] = new_idx
        return new_idx

    for skin in doc.get("skins", []):
        if "inverseBindMatrices" in skin:
            skin["inverseBindMatrices"] = keep_acc(skin["inverseBindMatrices"])

    for mesh in doc.get("meshes", []):
        for prim in mesh.get("primitives", []):
            attrs = prim["attributes"]
            for key in sorted(attrs):
                attrs[key] = keep_acc(attrs[key], force_minmax=(key == "POSITION"))
            if "indices" in prim:
                prim["indices"] = keep_acc(prim["indices"])
            for target in prim.get("targets", []):
                for key in sorted(target):
                    target[key] = keep_acc(target[key], force_minmax=(key == "POSITION"))

    for img in doc.get("images", []):
        if "bufferView" in img:
            old_bv = doc["bufferViews"][img["bufferView"]]
            off = old_bv.get("byteOffset", 0)
            length = old_bv["byteLength"]
            while len(new_buf) % 4:
                new_buf.append(0)
            bv_idx = len(new_bvs)
            new_bvs.append({"buffer": 0, "byteOffset": len(new_buf), "byteLength": length})
            new_buf.extend(buf[off : off + length])
            img["bufferView"] = bv_idx

    doc["bufferViews"] = new_bvs
    doc["accessors"] = new_accs
    doc["buffers"] = [{"byteLength": len(new_buf)}]
    return doc, new_buf


def pack_mix(near_glb, far_glb):
    """Pack one mix from `(near_glb, far_glb)` paths; returns `(doc, buf)`."""
    doc, buf = read_glb(near_glb)
    far_doc, far_buf = read_glb(far_glb)

    # 1. Strip embedded animations from both.
    doc.pop("animations", None)
    far_doc.pop("animations", None)

    # 2. Bake the 9 identity morph targets on both near and far, preserving the 15 Fcl_* targets.
    near_remap = bake_identity_morphs(doc, buf)
    far_remap = bake_identity_morphs(far_doc, far_buf)

    # 3. Verify skeletons match and decide whether Far* shares skin 0 or adds skin 1.
    near_skin = doc["skins"][0]
    far_skin = far_doc["skins"][0]
    near_joints = [doc["nodes"][j]["name"] for j in near_skin["joints"]]
    far_joints = [far_doc["nodes"][j]["name"] for j in far_skin["joints"]]
    if near_joints != far_joints:
        raise ValueError(f"skeleton mismatch between {near_glb} and {far_glb}")

    near_ibm = read_accessor_np(doc, buf, near_skin["inverseBindMatrices"])
    far_ibm = read_accessor_np(far_doc, far_buf, far_skin["inverseBindMatrices"])
    acc_cache = {}
    if np.allclose(near_ibm, far_ibm, atol=1e-5):
        far_skin_idx = 0
    else:
        far_ibm_idx = copy_accessor(far_doc, far_buf, doc, buf, far_skin["inverseBindMatrices"], acc_cache)
        far_skin_idx = len(doc["skins"])
        doc["skins"].append({"joints": list(near_skin["joints"]), "inverseBindMatrices": far_ibm_idx})

    # Map far materials onto near's materials by name (same 11 materials + textures).
    near_mat_by_name = {m["name"]: i for i, m in enumerate(doc.get("materials", []))}
    far_mat_map = {}
    for fi, fm in enumerate(far_doc.get("materials", [])):
        name = fm["name"]
        if name not in near_mat_by_name:
            raise ValueError(f"far material {name!r} absent in {near_glb}")
        far_mat_map[fi] = near_mat_by_name[name]

    # Merge far mesh nodes under near's scene root as Far* nodes.
    scene_idx = doc.get("scene", 0)
    root_idx = doc["scenes"][scene_idx]["nodes"][0]
    root_node = doc["nodes"][root_idx]
    root_node.setdefault("children", [])

    far_mesh_to_new = {}
    for fnode in far_doc.get("nodes", []):
        if "mesh" not in fnode:
            continue
        old_m = fnode["mesh"]
        if old_m not in far_mesh_to_new:
            src_mesh = copy.deepcopy(far_doc["meshes"][old_m])
            src_mesh["name"] = "Far" + src_mesh.get("name", f"Mesh{old_m}")
            for prim in src_mesh.get("primitives", []):
                if "material" in prim:
                    prim["material"] = far_mat_map[prim["material"]]
                for k, v in list(prim["attributes"].items()):
                    prim["attributes"][k] = copy_accessor(far_doc, far_buf, doc, buf, v, acc_cache)
                if "indices" in prim:
                    prim["indices"] = copy_accessor(far_doc, far_buf, doc, buf, prim["indices"], acc_cache)
                for target in prim.get("targets", []):
                    for k, v in list(target.items()):
                        target[k] = copy_accessor(far_doc, far_buf, doc, buf, v, acc_cache)
            new_m = len(doc["meshes"])
            doc["meshes"].append(src_mesh)
            far_mesh_to_new[old_m] = new_m

        far_name = fnode.get("name", f"Mesh{old_m}")
        if not far_name.startswith("Far"):
            far_name = "Far" + far_name
        new_node = {"name": far_name, "mesh": far_mesh_to_new[old_m]}
        if "skin" in fnode:
            new_node["skin"] = far_skin_idx
        new_node_idx = len(doc["nodes"])
        doc["nodes"].append(new_node)
        root_node["children"].append(new_node_idx)

    # Remap VRM blendShapeGroups to the retained Fcl_* target indices on both near and far faces.
    vrm = doc.get("extensions", {}).get("VRM")
    if vrm and "blendShapeMaster" in vrm:
        far_face_meshes = [
            (old_m, far_mesh_to_new[old_m])
            for old_m in sorted(far_mesh_to_new)
            if far_remap.get(old_m)
        ]
        for group in vrm["blendShapeMaster"].get("blendShapeGroups", []):
            new_binds = []
            for bind in group.get("binds", []):
                m_idx = bind["mesh"]
                old_ti = bind["index"]
                if m_idx in near_remap and old_ti in near_remap[m_idx]:
                    new_ti = near_remap[m_idx][old_ti]
                    new_binds.append({"mesh": m_idx, "index": new_ti, "weight": bind["weight"]})
                    for old_fm, new_fm in far_face_meshes:
                        if old_ti in far_remap[old_fm]:
                            new_binds.append(
                                {"mesh": new_fm, "index": far_remap[old_fm][old_ti], "weight": bind["weight"]}
                            )
            group["binds"] = new_binds

    # 4. Compact buffer deterministically.
    return compact_glb(doc, buf)


def git_sha8(repo=None):
    try:
        out = subprocess.run(
            ["git", "rev-parse", "--short=8", "HEAD"],
            cwd=repo or Path(__file__).resolve().parents[4],
            capture_output=True,
            text=True,
            check=True,
        ).stdout.strip()
        if out:
            return out
    except (OSError, subprocess.CalledProcessError):
        pass
    return "00000000"


def write_reproducible_tarball(tar_path, assets_root, rel_paths):
    """Write a byte-reproducible `.tar.gz` unpacking into `living/game/assets/`."""
    tar_path = Path(tar_path)
    tar_path.parent.mkdir(parents=True, exist_ok=True)
    with tar_path.open("wb") as raw:
        with gzip.GzipFile(filename="", mode="wb", fileobj=raw, mtime=0, compresslevel=9) as gz:
            with tarfile.open(fileobj=gz, mode="w", format=tarfile.USTAR_FORMAT) as tf:
                for rel in sorted(rel_paths):
                    src = Path(assets_root) / rel
                    data = src.read_bytes()
                    ti = tarfile.TarInfo(name=rel.as_posix() if isinstance(rel, Path) else str(rel))
                    ti.size = len(data)
                    ti.mtime = 0
                    ti.mode = 0o644
                    ti.uid = 0
                    ti.gid = 0
                    ti.uname = ""
                    ti.gname = ""
                    tf.addfile(ti, io.BytesIO(data))


def pack_all(src_dir, out_assets_dir, *, mixes=MIXES, tar_out=None, sha=None):
    src_dir = Path(src_dir)
    out_assets_dir = Path(out_assets_dir)
    found_dir = out_assets_dir / "lookdev" / "found"
    found_dir.mkdir(parents=True, exist_ok=True)

    rel_paths = []
    stats = {}
    for mix in mixes:
        near_glb = src_dir / "near" / f"{mix}.glb"
        near_face = src_dir / "near" / f"{mix}.face.png"
        far_glb = src_dir / "far" / f"{mix}.glb"
        for req in (near_glb, near_face, far_glb):
            if not req.is_file():
                raise FileNotFoundError(f"missing {req}")
        doc, buf = pack_mix(near_glb, far_glb)
        out_glb = found_dir / f"{mix}.glb"
        out_face = found_dir / f"{mix}.face.png"
        write_glb(out_glb, doc, buf)
        shutil.copyfile(near_face, out_face)
        rel_paths.append(Path("lookdev/found") / f"{mix}.glb")
        rel_paths.append(Path("lookdev/found") / f"{mix}.face.png")
        stats[mix] = {
            "glb_bytes": out_glb.stat().st_size,
            "face_bytes": out_face.stat().st_size,
            "meshes": len(doc["meshes"]),
            "materials": len(doc["materials"]),
            "animations": len(doc.get("animations", [])),
            "far_nodes": [n["name"] for n in doc["nodes"] if n.get("name", "").startswith("Far")],
            "glb_sha256": hashlib.sha256(out_glb.read_bytes()).hexdigest(),
        }

    tar_path = None
    if tar_out is not None:
        tar_path = Path(tar_out)
        if tar_path.is_dir() or not str(tar_path).endswith(".tar.gz"):
            tag = sha or git_sha8()
            tar_path = tar_path / f"found-play-{tag}.tar.gz"
        write_reproducible_tarball(tar_path, out_assets_dir, rel_paths)
        stats["_tarball"] = {
            "path": str(tar_path),
            "bytes": tar_path.stat().st_size,
            "sha256": hashlib.sha256(tar_path.read_bytes()).hexdigest(),
        }
    return stats


def _make_synthetic_glb(path, *, body_scale=1.0, far=False):
    """Build a minimal synthetic GLB matching body.py + head.py structure for unit tests."""
    id_names = [
        "Sex_Female", "Sex_Male", "Age_Child", "Age_Elder",
        "Build_Heavy", "Build_Slim", "Face_Round", "Face_Long", "Jaw_Square",
    ]
    fcl_names = [
        "Fcl_EYE_Close", "Fcl_EYE_Close_L", "Fcl_EYE_Close_R",
        "Fcl_MTH_A", "Fcl_MTH_I", "Fcl_MTH_U", "Fcl_MTH_E", "Fcl_MTH_O",
        "Fcl_EYE_Joy", "Fcl_MTH_Fun", "Fcl_BRW_Angry", "Fcl_BRW_Sorrow",
        "Fcl_BRW_Surprised", "Fcl_EYE_Angry", "Fcl_EYE_Sorrow",
    ]
    weights = [1.0, 0.0, 0.0, 0.25, 0.0, 0.0, 0.16, 0.0, 0.0]

    doc = {
        "asset": {"version": "2.0"},
        "scene": 0,
        "scenes": [{"nodes": [0]}],
        "nodes": [
            {"name": "Foundation height", "scale": [body_scale] * 3, "children": [1, 3, 4]},
            {"name": "Armature", "children": [2]},
            {"name": "J_Bip_C_Hips", "translation": [0.0, 0.9, 0.0]},
            {"name": "Foundation", "mesh": 0, "skin": 0},
            {"name": "Face", "mesh": 1, "skin": 0},
        ],
        "materials": [
            {"name": "Foundation_skin_SKIN", "pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.6, 0.5, 1.0]}},
            {"name": "M00_000_00_Face_00_SKIN", "pbrMetallicRoughness": {"baseColorFactor": [0.8, 0.6, 0.5, 1.0]}},
        ],
        "meshes": [],
        "skins": [],
        "animations": [
            {"name": "idle", "channels": [], "samplers": []}
        ],
        "accessors": [],
        "bufferViews": [],
        "buffers": [{"byteLength": 0}],
        "extensions": {
            "VRM": {
                "specVersion": "0.0",
                "blendShapeMaster": {
                    "blendShapeGroups": [
                        {
                            "name": n,
                            "presetName": "blink" if n == "Fcl_EYE_Close" else "unknown",
                            "binds": [{"mesh": 1, "index": len(id_names) + i, "weight": 100}],
                            "materialValues": [],
                            "isBinary": False,
                        }
                        for i, n in enumerate(fcl_names)
                    ]
                },
            }
        },
        "extensionsUsed": ["VRM"],
    }
    buf = bytearray()
    ibm = np.eye(4, dtype=np.float32).reshape((1, 16))
    doc["skins"].append({"joints": [2], "inverseBindMatrices": append_np_accessor(doc, buf, ibm, "MAT4")})

    n_verts = 3 if far else 4
    base_pos = np.array([[0.0, 0.0, 0.0], [0.5, 1.0, 0.0], [0.0, 1.7, 0.2], [-0.5, 0.8, 0.1]], dtype=np.float32)[:n_verts]
    base_nor = np.tile(np.array([0.0, 0.0, 1.0], dtype=np.float32), (n_verts, 1))
    joints = np.zeros((n_verts, 4), dtype=np.uint16)
    jweights = np.tile(np.array([1.0, 0.0, 0.0, 0.0], dtype=np.float32), (n_verts, 1))
    indices = np.array([0, 1, 2], dtype=np.uint16)

    # Body mesh: 9 identity targets (with both POSITION and NORMAL deltas).
    body_targets = []
    for k in range(len(id_names)):
        dp = np.full((n_verts, 3), 0.01 * (k + 1), dtype=np.float32)
        dn = np.tile(np.array([0.05 * (k + 1), 0.0, 0.0], dtype=np.float32), (n_verts, 1))
        body_targets.append({
            "POSITION": append_np_accessor(doc, buf, dp, "VEC3", with_minmax=True),
            "NORMAL": append_np_accessor(doc, buf, dn, "VEC3"),
        })
    doc["meshes"].append({
        "name": "Foundation",
        "primitives": [{
            "attributes": {
                "POSITION": append_np_accessor(doc, buf, base_pos, "VEC3", with_minmax=True),
                "NORMAL": append_np_accessor(doc, buf, base_nor, "VEC3"),
                "JOINTS_0": append_np_accessor(doc, buf, joints, "VEC4", 5123),
                "WEIGHTS_0": append_np_accessor(doc, buf, jweights, "VEC4"),
            },
            "indices": append_np_accessor(doc, buf, indices, "SCALAR", 5123),
            "material": 0,
            "targets": body_targets,
        }],
        "weights": list(weights),
        "extras": {"targetNames": list(id_names)},
    })

    # Face mesh: 9 identity + 15 Fcl_* targets (POSITION only).
    face_targets = []
    for k in range(len(id_names)):
        dp = np.full((n_verts, 3), 0.02 * (k + 1), dtype=np.float32)
        face_targets.append({"POSITION": append_np_accessor(doc, buf, dp, "VEC3", with_minmax=True)})
    for k in range(len(fcl_names)):
        dp = np.full((n_verts, 3), 0.001 * (k + 1), dtype=np.float32)
        face_targets.append({"POSITION": append_np_accessor(doc, buf, dp, "VEC3", with_minmax=True)})
    doc["meshes"].append({
        "name": "Foundation face",
        "primitives": [{
            "attributes": {
                "POSITION": append_np_accessor(doc, buf, base_pos, "VEC3", with_minmax=True),
                "NORMAL": append_np_accessor(doc, buf, base_nor, "VEC3"),
                "JOINTS_0": append_np_accessor(doc, buf, joints, "VEC4", 5123),
                "WEIGHTS_0": append_np_accessor(doc, buf, jweights, "VEC4"),
            },
            "indices": append_np_accessor(doc, buf, indices, "SCALAR", 5123),
            "material": 1,
            "targets": face_targets,
            "extras": {"face_normals_from": 1},
        }],
        "weights": list(weights) + [0.0] * len(fcl_names),
        "extras": {"targetNames": list(id_names) + list(fcl_names)},
    })
    write_glb(path, doc, buf)
    return base_pos, base_nor, weights


def self_test():
    """Run offline pure-Python tests for morph baking, VRM groups, Far* merge and reproducibility."""
    with tempfile.TemporaryDirectory() as tmp:
        tmp = Path(tmp)
        src = tmp / "src"
        (src / "near").mkdir(parents=True)
        (src / "far").mkdir(parents=True)
        base_pos, base_nor, weights = _make_synthetic_glb(src / "near" / "woman.glb", body_scale=0.96, far=False)
        _make_synthetic_glb(src / "far" / "woman.glb", body_scale=0.96, far=True)
        (src / "near" / "woman.face.png").write_bytes(b"\x89PNG\r\n\x1a\nfakeface")
        (src / "far" / "woman.face.png").write_bytes(b"\x89PNG\r\n\x1a\nfakeface")

        out1, out2 = tmp / "out1", tmp / "out2"
        tar1, tar2 = tmp / "tar1" / "found-play-deadbeef.tar.gz", tmp / "tar2" / "found-play-deadbeef.tar.gz"
        pack_all(src, out1, mixes=("woman",), tar_out=tar1, sha="deadbeef")
        pack_all(src, out2, mixes=("woman",), tar_out=tar2, sha="deadbeef")

        glb1 = (out1 / "lookdev/found/woman.glb").read_bytes()
        glb2 = (out2 / "lookdev/found/woman.glb").read_bytes()
        assert glb1 == glb2, "packed GLB is not byte-reproducible"
        assert tar1.read_bytes() == tar2.read_bytes(), "packed tarball is not byte-reproducible"

        doc, buf = read_glb(out1 / "lookdev/found/woman.glb")
        assert "animations" not in doc, "animations were not stripped"
        assert len(doc["meshes"]) == 4, f"expected 4 meshes (near+far), got {len(doc['meshes'])}"
        assert len(doc["materials"]) == 2, "far meshes did not reuse near materials"

        # Check baked body POSITION & NORMAL.
        body_mesh = doc["meshes"][0]
        assert "weights" not in body_mesh, "body weights should be removed"
        assert "targets" not in body_mesh["primitives"][0], "body targets should be removed"
        baked_pos = read_accessor_np(doc, buf, body_mesh["primitives"][0]["attributes"]["POSITION"])
        baked_nor = read_accessor_np(doc, buf, body_mesh["primitives"][0]["attributes"]["NORMAL"])
        expected_dp = sum(w * 0.01 * (k + 1) for k, w in enumerate(weights))
        expected_pos = base_pos + expected_dp
        assert np.max(np.abs(baked_pos - expected_pos)) < 1e-6, "baked body POSITION mismatch"
        expected_dn = np.array([sum(w * 0.05 * (k + 1) for k, w in enumerate(weights)), 0.0, 0.0], dtype=np.float64)
        expected_nor = base_nor + expected_dn
        expected_nor /= np.linalg.norm(expected_nor, axis=1, keepdims=True)
        assert np.max(np.abs(baked_nor - expected_nor)) < 1e-6, "baked body NORMAL mismatch"

        # Check face mesh kept only the 15 Fcl_* targets and remapped VRM groups.
        face_mesh = doc["meshes"][1]
        tnames = face_mesh["extras"]["targetNames"]
        assert len(tnames) == 15 and all(n.startswith("Fcl_") for n in tnames), f"bad face targets: {tnames}"
        assert len(face_mesh["primitives"][0]["targets"]) == 15
        assert "extras" not in face_mesh["primitives"][0], "stale face_normals_from extra kept"
        baked_face_pos = read_accessor_np(doc, buf, face_mesh["primitives"][0]["attributes"]["POSITION"])
        expected_face_pos = base_pos + sum(w * 0.02 * (k + 1) for k, w in enumerate(weights))
        assert np.max(np.abs(baked_face_pos - expected_face_pos)) < 1e-6, "baked face POSITION mismatch"

        groups = doc["extensions"]["VRM"]["blendShapeMaster"]["blendShapeGroups"]
        assert len(groups) == 15
        assert groups[0]["binds"] == [{"mesh": 1, "index": 0, "weight": 100}, {"mesh": 3, "index": 0, "weight": 100}]
        assert groups[14]["binds"] == [{"mesh": 1, "index": 14, "weight": 100}, {"mesh": 3, "index": 14, "weight": 100}]

        # Check Far* nodes under root.
        root_children = [doc["nodes"][i]["name"] for i in doc["nodes"][0]["children"]]
        assert "FarFoundation" in root_children and "FarFace" in root_children, f"missing Far* nodes: {root_children}"

        # Check tarball members unpack into living/game/assets/.
        with tarfile.open(tar1, "r:gz") as tf:
            names = [m.name for m in tf.getmembers()]
        assert names == ["lookdev/found/woman.face.png", "lookdev/found/woman.glb"], f"bad tar members: {names}"

    print("pack_play self-test: all passed")


def verify_blender(near_dir, packed_assets_dir, mixes=MIXES, tol=1e-5):
    """Run inside Blender: verify baked POSITION matches Blender's evaluated mesh within `tol`."""
    import bpy  # noqa: PLC0415

    near_dir = Path(near_dir)
    packed_dir = Path(packed_assets_dir) / "lookdev" / "found"

    def import_eval_verts(glb_path, node_names, *, check_baked=False):
        bpy.ops.wm.read_factory_settings(use_empty=True)
        bpy.ops.import_scene.gltf(filepath=str(glb_path))
        for obj in bpy.data.objects:
            if obj.animation_data:
                obj.animation_data_clear()
            for mod in obj.modifiers:
                if mod.type == "ARMATURE":
                    mod.show_viewport = False
        bpy.context.view_layer.update()
        deps = bpy.context.evaluated_depsgraph_get()
        out = {}
        for name in node_names:
            obj = bpy.data.objects[name]
            if check_baked:
                sk = obj.data.shape_keys
                if name.endswith("Foundation"):
                    assert sk is None, f"{glb_path} {name}: expected no shape keys after baking"
                else:
                    keys = [kb.name for kb in sk.key_blocks[1:]] if sk else []
                    assert len(keys) == 15 and all(k.startswith("Fcl_") for k in keys), f"{glb_path} {name}: unexpected shape keys {keys}"
                    assert all(kb.value == 0.0 for kb in sk.key_blocks[1:]), f"{glb_path} {name}: non-zero Fcl_* weights"
            ev = obj.evaluated_get(deps)
            me = ev.to_mesh()
            try:
                co = np.empty(len(me.vertices) * 3, dtype=np.float64)
                me.vertices.foreach_get("co", co)
                co = co.reshape((-1, 3))
                out[name] = np.column_stack([co[:, 0], co[:, 2], -co[:, 1]])
            finally:
                ev.to_mesh_clear()
        return out

    worst = 0.0
    far_dir = near_dir.parent / "far"
    for mix in mixes:
        unbaked = near_dir / f"{mix}.glb"
        packed = packed_dir / f"{mix}.glb"
        ev_unbaked = import_eval_verts(unbaked, ("Foundation", "Face"))
        packed_nodes = ("Foundation", "Face", "FarFoundation", "FarFace") if far_dir.is_dir() else ("Foundation", "Face")
        ev_packed = import_eval_verts(packed, packed_nodes, check_baked=True)
        for name in ("Foundation", "Face"):
            a = ev_unbaked[name]
            b = ev_packed[name]
            assert a.shape == b.shape, f"{mix} {name}: shape mismatch {a.shape} vs {b.shape}"
            diff = float(np.max(np.abs(a - b)))
            worst = max(worst, diff)
            print(f"verify-blender: {mix:5s} {name:13s} verts={len(a):5d} max_diff={diff:.3e}")
            assert diff <= tol, f"{mix} {name}: max diff {diff} > {tol}"
        if far_dir.is_dir():
            ev_far = import_eval_verts(far_dir / f"{mix}.glb", ("Foundation", "Face"))
            for src_name, dst_name in (("Foundation", "FarFoundation"), ("Face", "FarFace")):
                a = ev_far[src_name]
                b = ev_packed[dst_name]
                assert a.shape == b.shape, f"{mix} {dst_name}: shape mismatch {a.shape} vs {b.shape}"
                diff = float(np.max(np.abs(a - b)))
                worst = max(worst, diff)
                print(f"verify-blender: {mix:5s} {dst_name:13s} verts={len(a):5d} max_diff={diff:.3e}")
                assert diff <= tol, f"{mix} {dst_name}: max diff {diff} > {tol}"
    print(f"pack_play verify-blender: all {len(mixes)} mixes passed (worst={worst:.3e} <= {tol:.1e})")


def main(argv=None):
    if argv is None:
        argv = sys.argv[sys.argv.index("--") + 1 :] if "--" in sys.argv else sys.argv[1:]
    ap = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    ap.add_argument("src", nargs="?", help="mixes.sh output folder (with near/ and far/)")
    ap.add_argument("out", nargs="?", help="assets output folder (writes lookdev/found/<mix>.{glb,face.png})")
    ap.add_argument("--tar", help="write found-play-<sha8>.tar.gz here (file path or directory)")
    ap.add_argument("--sha", help="8-char sha label for the tarball name (default: git HEAD)")
    ap.add_argument("--mixes", default=",".join(MIXES), help="comma-separated mixes to pack")
    ap.add_argument("--self-test", action="store_true", help="run pure-Python unit tests and exit")
    ap.add_argument("--verify-blender", nargs=2, metavar=("NEAR_DIR", "PACKED_ASSETS_DIR"), help="run inside Blender to verify baked POSITION against Blender's evaluated mesh")
    args = ap.parse_args(argv)
    mixes = tuple(m.strip() for m in args.mixes.split(",") if m.strip())

    if args.self_test:
        self_test()
        return 0
    if args.verify_blender:
        verify_blender(args.verify_blender[0], args.verify_blender[1], mixes=mixes)
        return 0
    if not args.src or not args.out:
        ap.error("src and out are required unless --self-test or --verify-blender is given")

    stats = pack_all(args.src, args.out, mixes=mixes, tar_out=args.tar, sha=args.sha)
    print(json.dumps(stats, indent=2, sort_keys=True))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
