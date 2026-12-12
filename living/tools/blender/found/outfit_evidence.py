"""Verify and collect the measurements from outfit_batch.sh and the outfit sheets.

    python3 outfit_evidence.py ASSETS WORK docs/char-found/climb-2.png \
        docs/char-found/evidence/climb-2.json --baseline bd988b1cb

The GLBs to judge are ASSETS/{on,off}/{near,far}/*.glb. The three controls
are generated from the baseline tree. The independent re-run of all five
cuts is generated from the candidate. A play pack is checked separately.
"""

import argparse
import json
from pathlib import Path
import re
import subprocess

import numpy as np

from body_sheet import Photo
from cloth_evidence import control_peaks, digest, read, sha
from outfit_shoot import BINARY, CUTS, FINISH, FINISH_SLOTS, MIXED, NAMES, ROOT
from pack_play import read_accessor_np, read_glb
import arm_clear

LEVELS = ("near", "far")
CONTROLS = ("none", "tunic", "shirt")
OILSKINS = ("on", "off")


def revision(ref):
    return subprocess.check_output(["git", "rev-parse", "--verify", ref + "^{commit}"], cwd=ROOT, text=True).strip()


def pair(file):
    return {ext: sha(file.with_suffix(ext)) for ext in (".glb", ".face.png")}


def material_record(source):
    doc, _ = read_glb(source)
    used = {p["material"] for mesh in doc["meshes"] for p in mesh["primitives"]}
    factors = {}
    for i in sorted(used):
        m = doc["materials"][i]
        if m["name"].endswith("_CLOTH"):
            pbr = m["pbrMetallicRoughness"]
            factors[m["name"]] = [pbr["roughnessFactor"], pbr["metallicFactor"]]
    return {"used_materials": len(used), "foundation_primitives": len(doc["meshes"][0]["primitives"]),
            "cloth_roughness_metallic": factors}


def hair_record(report):
    assert len(report) == 11 and len(report["bind"]) == 1
    assert all(len(v) == 13 for k, v in report.items() if k != "bind")
    return {"peak": max(count for rows in report.values() for _, count in rows), "seconds_hair_cloth": report}


def check_run(work, cut, folder, mixes=NAMES):
    lines = (work / f"check-{cut}.log").read_text().splitlines()
    for lod in LEVELS:
        for name in mixes:
            for step in ("clips", "hand", "strain", "compare"):
                assert f"{step} {name} {lod} exit 0" in lines, (step, cut, name, lod)
    assert "skeleton exit 0" in lines
    files = len(mixes) * len(LEVELS)
    skeleton = (folder / "skeleton.txt").read_text()
    assert f"{files} files against" in skeleton and "0 with a bone at another place" in skeleton
    comparison = (folder / "compare.txt").read_text()
    deltas = re.findall(r"worst ([\d.]+)°.*translation worst ([\d.]+) cm", comparison)
    assert len(deltas) == 87 * files and all(float(a) == float(b) == 0 for a, b in deltas)
    return {"exports": files, "skeleton_off": 0, "clips_compared": len(deltas), "worst_degrees_cm": [0., 0.],
            "hand_checks_passed": files, "strain_checks_passed": files}


def contacts(report, apron):
    peaks = control_peaks(report)
    assert len(report) == 5 and peaks
    arms, legs, panels, sleeves = [], [], [], []
    for clip, v in report.items():
        src = v["seconds_intrinsic_matched_caused_skin_caused_leggings"]
        lower = v["seconds_intrinsic_legs_matched"]
        assert len(src) == len(lower) == len(v["seconds_skin_leggings"]) == (1 if clip == "two_arm_reach" else 13)
        assert ("seconds_apron_shell" in v) == apron
        if apron:
            assert len(v["seconds_apron_shell"]) == len(src)
            panels.extend(count for _, count in v["seconds_apron_shell"])
        if "seconds_sleeve_shell" in v:
            assert len(v["seconds_sleeve_shell"]) == len(src)
            sleeves.extend(count for _, count in v["seconds_sleeve_shell"])
        for row, leg, raw in zip(src, lower, v["seconds_skin_leggings"]):
            assert row[0] == leg[0] == raw[0] and row[2] + row[3] == raw[1] and leg[2] + row[4] == raw[2]
        arms.extend(v["seconds_skin_leggings"])
        legs.extend(lower)
    peaks.update(raw_skin=max(r[1] for r in arms), raw_leggings=max(r[2] for r in arms),
                 intrinsic_legs=max(r[1] for r in legs), matched_legs=max(r[2] for r in legs),
                 apron_shell=max(panels, default=None), sleeve_shell=max(sleeves, default=None))
    return peaks


def ground(clips, control):
    """Keep joint motion distinct from the lowest vertex of the changing outer mesh."""
    assert set(clips) == set(control) and len(clips) == 87 and all(not c.get("missing") for c in clips.values())
    feet = ("foot_travel_m", "foot_joints_low_m", "airborne")
    drift = [name for name, row in clips.items() if any(row[k] != control[name][k] for k in feet)]
    mm = {name: round(row["lowest_m"] * 1000) for name, row in clips.items()}
    return {"joint_drift_clips_vs_bare": drift, "mesh_min_mm": mm,
            "ground_sit": clips["sit_ground"], "walk": clips["walk"], "run": clips["run"]}


def body_record(assets, work, name, lod):
    key = f"{name}-{lod}"
    file = Path(lod) / (name + ".glb")
    baseline = read(work / "main/none/checks" / f"{key}-clips.json")
    body = digest(assets / "none" / file)
    result = {}
    for cut in ("none", *CUTS):
        source = assets / cut / file
        hashes = pair(source)
        if cut in CONTROLS:
            assert hashes == pair(work / "main" / cut / "assets" / file)
        assert hashes == pair(work / "repeat" / cut / "assets" / file), (cut, file)
        data = digest(source)
        assert data["joints"] == 82 and data["expressions"] == 15
        folder = (work / "main" if cut in CONTROLS else work) / cut / "checks"
        checks = read(folder / f"{key}-clips.json")
        hands = read(folder / f"{key}-hand.json")
        assert sum(hands["triangles"].values()) == data["triangles"]
        record = {**data, **material_record(source), "sha256": hashes, "byte_equal": True, "clips_played": len(checks),
                  "welded_wrist_edges": hands["welded_wrist_edges"], "ground": ground(checks, baseline)}
        if cut != "none":
            samples = read(work / cut / "probe" / f"{lod}-{name}.json")
            record["contact_peaks"] = contacts(samples, cut == "on")
            record["probe"] = samples
        if cut in OILSKINS:
            assert record["contact_peaks"]["sleeve_shell"] is not None
            if cut == "on":
                record["hair_motion"] = hair_record(read(work / cut / "hair" / f"{lod}-{name}.json"))
            delta = data["triangles"] - body["triangles"]
            record["growth_over_hair_pct"] = round(100 * delta / body["triangles"], 3)
            record["delta_vs_controls"] = {k: data["triangles"] - r["triangles"] for k, r in result.items()
                                            if k in CONTROLS}
            record["budget_flags"] = [s for s in ("materials", "used_materials", "embedded_textures", "sidecar_textures")
                                      if record[s] > result["none"][s]]
            if 4 * delta > body["triangles"]:
                record["budget_flags"].append("triangles")
            shirt = result["shirt"]["ground"]["mesh_min_mm"]
            low = record["ground"]["mesh_min_mm"]
            record["mesh_floor_drift_mm_vs_shirt"] = {k: v - shirt[k] for k, v in low.items() if v != shirt[k]}
            record["strain"] = read(folder / f"{key}-strain.json")
            report = read(work / "photos" / cut / lod / "still" / name / "report.json")
            assert not report.get("error") and report["triangles"] == data["triangles"] and len(report["clips"]) == 87
            record["viewer_loaded"] = True
        result[cut] = record
    return result


def camera_error(folder, source, pose):
    """Check all J_* joints in the actual game photographs against the measured pose."""
    fig = arm_clear.Figure(source)
    if pose == "corrected":
        take = next(a for a in fig.doc["animations"] if a["name"] == pose)
        channels = {}
        for ch in take["channels"]:
            sampler = take["samplers"][ch["sampler"]]
            target = ch["target"]
            channels[target["node"], target["path"]] = read_accessor_np(fig.doc, fig.buf, sampler["output"])[0]
    else:
        channels = arm_clear.reach_pose(fig)
    world = fig.world(channels)
    rows = [j for j in map(json.loads, (folder / "joints.jsonl").read_text().splitlines())
            if Path(j["file"]).name == source.name and pose in j["shot"]]
    assert len(rows) == (4 if pose == "corrected" else 1)
    assert all(set(j["joints"]) == {n for n in fig.names if n.startswith("J_")} for j in rows)
    distance = max(np.linalg.norm(world[fig.index[k]][:3, 3] - v) for row in rows for k, v in row["joints"].items())
    assert distance < 1e-5, (source, distance)
    return float(distance)


def finish_comparison(assets, work, lod):
    """Prove what changed in each control, then measure the viewer's response."""
    group = Path("on") / lod / "finish"
    models, photos = assets / "_photos" / group, work / "photos" / group
    source = assets / "on" / lod / "base.glb"
    modes = ("matte", *FINISH_SLOTS, "coat", "repeat")
    hashes = {mode: pair(models / (mode + ".glb")) for mode in modes}
    assert hashes["coat"] == hashes["repeat"] == pair(source)
    for mode in modes[:-2]:
        doc, buf = read_glb(source)
        for m in doc["materials"]:
            if m["name"].endswith("_CLOTH") and m["name"] != FINISH_SLOTS.get(mode):
                m["pbrMetallicRoughness"].update(roughnessFactor=.91, metallicFactor=0)
        changed, buffer = read_glb(models / (mode + ".glb"))
        assert doc == changed and buf == buffer and hashes[mode][".face.png"] == hashes["coat"][".face.png"]
    # The viewer blinks independently of the body clip. Record full-frame
    # differences and separately require an exact repeat from the top of
    # the posed clothing down. Include an outline margin above the rim.
    fig = arm_clear.Figure(source)
    tracks, _ = arm_clear.clip_tracks(source, fig)["idle"]
    points = fig.skinned(fig.world(arm_clear.interp(tracks, 1.)))
    cloth = fig.shell_mat & ~fig.skin_faces
    top = float(points[fig.faces[cloth], 1].max())
    comparisons, repeat = {}, {}
    for i, shot in enumerate(FINISH):
        assert shot.startswith("idle@1/")

        def image(mode):
            return np.asarray(Photo(photos / mode, i).image, np.int16)

        p = Photo(photos / "coat", i)
        first_row = int(p.ground - p.scale * top) - 4
        assert p.meta["pitch_deg"] == 0 and 0 < first_row < p.bottom
        matte, coat = image("matte"), np.asarray(p.image, np.int16)
        delta = np.abs(coat - image("repeat")).max(axis=2)
        y, x = np.where(delta > 0)
        repeat[shot] = {"first_garment_row_with_margin": first_row, "different_pixels": len(x),
                        "max_channel_delta": int(delta.max()), "over_8": int((delta > 8).sum()),
                        "bbox_inclusive": [int(x.min()), int(y.min()), int(x.max()), int(y.max())] if len(x) else None}
        assert not delta[first_row:].any(), (lod, shot, repeat[shot])
        pixels = {}
        for mode in (*FINISH_SLOTS, "coat"):
            diff = np.abs(image(mode)[first_row:] - matte[first_row:]).max(axis=2)
            pixels[mode] = {"pixels_over_8": int((diff > 8).sum()), "max_channel_delta": int(diff.max())}
        comparisons[shot] = pixels
    for material in FINISH_SLOTS:
        assert any(p[material]["pixels_over_8"] for p in comparisons.values()), material
    return {"sha256": hashes, "only_pbr_changed": True, "garment_top_m": top, "repeat_full_frame": repeat,
            "repeat_garment_pixels_equal": True, "garment_vs_matte": comparisons}


def long_hair(assets, work, figures):
    result = {}
    for lod in LEVELS:
        for name in ("base", "woman"):
            key = f"{lod}/{name}"
            file = Path(key + ".glb")
            source = assets / "long" / file
            data = digest(source) | material_record(source)
            assert data["joints"] == 82 and data["expressions"] == 15
            assert pair(source) == pair(work / "repeat/long" / file)
            bare = digest(work / "long/bare" / file)
            normal = figures[key]
            assert data["triangles"] - bare["triangles"] == normal["on"]["triangles"] - normal["none"]["triangles"]
            report = read(work / "photos/long" / lod / "collar" / name / "report.json")
            assert not report.get("error") and report["triangles"] == data["triangles"] and len(report["clips"]) == 87
            checks = read(work / "long/checks" / f"{name}-{lod}-clips.json")
            baseline = read(work / "main/none/checks" / f"{name}-{lod}-clips.json")
            hands = read(work / "long/checks" / f"{name}-{lod}-hand.json")
            assert sum(hands["triangles"].values()) == data["triangles"]
            probe = read(work / "long/probe" / f"{lod}-{name}.json")
            result[key] = {**data, "sha256": pair(source), "byte_equal": True, "viewer_loaded": True,
                           "clips_played": len(checks), "ground": ground(checks, baseline),
                           "welded_wrist_edges": hands["welded_wrist_edges"],
                           "probe": probe, "contact_peaks": contacts(probe, True),
                           "long_hair_bare": bare, "over_25pct_vs_default": 4 * data["triangles"] > 5 * normal["none"]["triangles"],
                           "over_25pct_vs_long": 4 * data["triangles"] > 5 * bare["triangles"],
                           "hair_motion": hair_record(read(work / "long/hair" / f"{lod}-{name}.json"))}
    return result


def measurements(assets, work):
    checks = {cut: check_run(work, cut, (work / "main" if cut in CONTROLS else work) / cut / "checks")
              for cut in ("none", *CUTS)}
    checks["long"] = check_run(work, "long", work / "long/checks", ("base", "woman"))
    figures = {f"{lod}/{name}": body_record(assets, work, name, lod) for lod in LEVELS for name in NAMES}
    solver, nearest, errors = {}, {}, {}
    for cut in ("none", *CUTS):
        for lod in LEVELS:
            for name in NAMES:
                key = f"{cut}/{lod}/{name}"
                file = assets / (key + ".glb")
                if cut in OILSKINS:
                    errors[key + "/stretch"] = camera_error(work / "photos" / cut / lod / "stretch",
                                                            file, "two_arm_reach")
                if name not in ("man", "woman") or (cut == "shirt" and name != "woman") or (cut == "tunic" and name != "man"):
                    continue
                nearest[key] = read(work / "nearest" / (key + ".json"))
                if cut in CONTROLS and lod == "far":
                    continue
                pose = work / "reach" / (key + ".glb")
                measured = read(pose.with_suffix(".json"))
                assert measured["source_sha256"] == sha(file) and measured["held_sha256"] == sha(pose)
                assert measured["fps"] == 60 and measured["clearance"] and len(measured["samples"]) == 13
                if cut in OILSKINS:
                    assert measured["sleeve_peak"] == max(row["sleeve_crossings"] for row in measured["samples"])
                solver[key] = measured
                errors[key + "/corrected"] = camera_error(work / "photos" / cut / lod / "solver", pose, "corrected")
    return {"checks": checks, "figures": figures, "corrected_60hz": solver, "corrected_nearest_key": nearest,
            "long_hair": long_hair(assets, work, figures),
            "finish_comparison": {lod: finish_comparison(assets, work, lod) for lod in LEVELS},
            "max_viewer_joint_error_m": errors}


def packs(assets, work):
    log = (work / "pack-check.log").read_text()
    assert "pack_play self-test: all passed" in log
    worst = re.findall(r"verify-blender: all 7 mixes passed \(worst=([e+\d.\-]+)", log)
    assert len(worst) == 2
    packed = {}
    for cut, error in zip(OILSKINS, worst):
        files = read(work / cut / "packed.json")
        for name in NAMES:
            path = Path(cut) / "packed/lookdev/found" / (name + ".glb")
            assert pair(work / path) == pair(work / "repeat" / path)
            assert sha(work / path) == files[name]["glb_sha256"]
            doc, _ = read_glb(work / path)
            pbr = material_record(work / path)["cloth_roughness_metallic"]
            for lod in LEVELS:
                assert pbr == material_record(assets / cut / lod / path.name)["cloth_roughness_metallic"]
            faces = [m for m in doc["meshes"] if m.get("extras", {}).get("targetNames")]
            assert len(faces) == 2
            for mesh in faces:
                assert sum(n.startswith("Fcl_") for n in mesh["extras"]["targetNames"]) == 15
        packed[cut] = {"files": files, "repeat_equal": True, "finishes_match_both_levels": True,
                       "worst_bake_error_m": float(error)}
    return packed


def sheets(assets, work, first):
    photos = work / "photos"
    outputs = {}
    groups = {}
    for suffix in ("", "-far", "-crowd", "-grey", "-edges", "-motion", "-motion-far", "-reach", "-turns",
                   "-finishes", "-ground"):
        page = first.with_stem(first.stem + suffix)
        rows = read(photos / "manifests" / page.with_suffix(".json").name)
        outputs[page.name] = {"sha256": sha(page), "rows": rows}
        used = {Path(tile[k]).parents[1] for row in rows for tile in row["tiles"]
                for k in ("source", "outline") if k in tile}
        for group in sorted(used):
            if str(group) in groups:
                continue
            job = read(photos / group / "inputs.json")
            source = assets / "_photos" / group
            if group.name not in ("crowd", "stretch", "solver", "finish"):
                source = assets / group.parent
            for name, checksum in job["sha256"].items():
                assert sha(source / name) == checksum, (source, name)
            groups[str(group)] = job
    lineup = first.with_stem(first.stem + "-lineup")
    outputs[lineup.name] = {"sha256": sha(lineup), "source": "on/near", "names": NAMES[:5]}
    return {"pages": outputs, "capture_groups": groups, "mixed_crowd": dict(zip(NAMES, MIXED))}


def compare_kept(prior, result):
    """Keep the original main controls separate from the last judged oilskin."""
    earlier = read(prior)
    for field in ("baseline", "clips_sha256", "viewer_sha256"):
        assert earlier[field] == result[field], field
    change = {}
    for key, current in result["figures"].items():
        old = earlier["figures"][key]
        for control in CONTROLS:
            assert current[control]["sha256"] == old[control]["sha256"]
        for cut in OILSKINS:
            before, after = old[cut], current[cut]
            floor = {}
            for clip in ("sit_ground", "sit_ground_down_f", "death"):
                floor[clip] = {label: row["ground"]["mesh_min_mm"][clip] for label, row in
                               (("shirt", current["shirt"]), ("previous", before), ("current", after))}
            change[f"{cut}/{key}"] = {"triangle_delta": after["triangles"] - before["triangles"],
                                      "floor_mm": floor}
    return {"file": prior.name, "sha256": sha(prior), "generator": earlier["generator"],
            "controls_equal": True, "changes": change}


def main():
    p = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for field in ("assets", "work", "first", "output"):
        p.add_argument(field, type=Path)
    p.add_argument("--baseline", required=True)
    p.add_argument("--generator", default="HEAD")
    p.add_argument("--rig", type=Path, default=Path.home() / "slop-assets/current/assets/lookdev/anim/own-clips.glb")
    p.add_argument("--trials", type=Path)
    p.add_argument("--previous", type=Path, help="evidence JSON of the kept oilskin for a matched comparison")
    a = p.parse_args()
    tests = (a.work / "selftests.log").read_text()
    assert "cloth_probe selftest OK" in tests and "arm_clear self-test: ok" in tests
    stride = "test characters::found::tests::hips_scale_and_stride_match_found_mix_hierarchies ... ok"
    assert stride in (a.work / "stride.log").read_text()
    result = {"baseline": revision(a.baseline), "generator": revision(a.generator), "clips_sha256": sha(a.rig),
              "viewer_sha256": sha(BINARY), "selftests": ["cloth_probe", "arm_clear", "pack_play"], "stride": stride,
              "pack_play": packs(a.assets, a.work), **measurements(a.assets, a.work), **sheets(a.assets, a.work, a.first)}
    if a.trials:
        result["fit_trials"] = read(a.trials)
    if a.previous:
        result["previous_oilskin"] = compare_kept(a.previous, result)
    a.output.parent.mkdir(exist_ok=True, parents=True)
    a.output.write_text(json.dumps(result, indent=1) + "\n")
    print(a.output, len(result["figures"]), "body/level pairs,", len(result["pages"]), "pages")


if __name__ == "__main__":
    main()
