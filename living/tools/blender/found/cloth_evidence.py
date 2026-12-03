"""Summarize an iteration's finished checks, pose probes and independent regenerations."""
import argparse
import hashlib
import json
from pathlib import Path
import re

from pack_play import read_glb


def sha(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def read(path):
    return json.loads(path.read_text())


def digest(path):
    doc, _ = read_glb(path)
    return {
        "triangles": sum(doc["accessors"][p["indices"]]["count"] // 3
                         for m in doc["meshes"] for p in m["primitives"]),
        "materials": len(doc["materials"]),
        "embedded_textures": len(doc["textures"]),
        "sidecar_textures": int(path.with_suffix(".face.png").is_file()),
        "joints": len(doc["skins"][0]["joints"]),
        "expressions": sum(n.startswith("Fcl_") for n in doc["meshes"][1]["extras"]["targetNames"]),
    }


def control_peaks(probe):
    samples = [row for clip in probe.values()
               for row in clip.get("seconds_intrinsic_matched_caused_skin_caused_leggings", [])]
    if samples:
        return {name: max(row[i] for row in samples) for i, name in
                enumerate(("intrinsic", "matched", "caused_skin", "caused_leggings"), 1)}
    return {}


def pose_peaks(probe):
    peaks = {}
    for clip, result in probe.items():
        rows = result.get("seconds_intrinsic_matched_caused_skin_caused_leggings", [])
        if not rows:
            continue
        def peak(column):
            item = max(rows, key=lambda row: row[column])
            return {"vertices": item[column], "sample_seconds": item[0]} if item[column] else {"vertices": 0}
        peaks[clip] = {"undressed_arm": peak(1), "garment_skin": peak(3), "garment_lower_layer": peak(4)}
    return peaks


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("tunic", "none", "work", "baseline", "output"):
        parser.add_argument(name, type=Path)
    parser.add_argument("--trials", type=Path, help="sampled fit experiments and the first iteration's contacts")
    parser.add_argument("--shirt", type=Path, help="checked alternate garments, near and far")
    parser.add_argument("--shirt-repeat", type=Path, help="independent repeat of the alternate garment")
    parser.add_argument("--rebaked-body-control", type=Path,
                        help="body-stage exports and strain/ measurements independently rebuilt against the same clip library")
    a = parser.parse_args()
    baseline = read(a.baseline)["inputs_sha256"]
    body_stage = read(a.baseline.parent / "evidence/body-session-2.json")["checks"]
    checks = a.work / "checks"
    status = (a.work / "checks.log").read_text().splitlines()
    compare = (checks / "compare.txt").read_text().splitlines()
    figures = {}
    rows = ["Tunic against body stage | flag >25% | triangles, materials and textures | *textures = embedded + sidecar | peak outside vertices per sampled pose",
            "Figure   LOD    Triangles (body)   Materials (body)   Textures*   Skin  Leggings   Edge strain p05-p95: skirt / belt / sleeve / collar"]
    shirt_rows = []
    control_rows = []
    for key, baseline_hash in baseline.items():
        level, file = key.split("/")
        name = Path(file).stem
        dressed, bare = a.tunic / key, a.none / key
        actual, original = digest(dressed), digest(bare)
        probe = read(a.work / "probe-final" / f"{level}-{name}.json")
        peaks = [max(r[i] for v in probe.values() for r in v["seconds_skin_leggings"]) for i in (1, 2)]
        shoulders = {}
        for label, path in (("tunic", checks / f"{name}-{level}-strain.json"),
                            ("none", a.work / "undressed-strain" / f"{level}-{name}.json")):
            shoulders[label] = {k:v["shoulders"] for k,v in read(path).items() if "shoulders" in v}
        reference_hash = baseline_hash
        reference_shoulders = body_stage[f"{name}-{level}"]["shoulders_p05_p95"]
        if a.rebaked_body_control:
            reference_hash = sha(a.rebaked_body_control / key)
            reference_shoulders = {clip: v["shoulders"]["min_p05_p95_max"][1:3]
                                   for clip,v in read(a.rebaked_body_control / "strain" / f"{level}-{name}.json").items()
                                   if "shoulders" in v}
        for clip, expected in reference_shoulders.items():
            assert shoulders["none"][clip]["min_p05_p95_max"][1:3] == expected
        flags = [k for k in ("triangles","materials","embedded_textures","sidecar_textures")
                 if actual[k] > 1.25 * original[k]]
        repeats = {}
        for outfit, first in (("none", bare), ("tunic", dressed)):
            second = a.work / f"repeat-{outfit}" / key
            repeats[outfit] = all(sha(first.with_suffix(s)) == sha(second.with_suffix(s)) for s in (".glb",".face.png"))
        checks_ok = all(f"{step} {name} {level} exit 0" in status for step in ("clips","compare","hand","strain"))
        curves = len(read(checks / f"{name}-{level}-clips.json"))
        figures[key] = {"tunic":actual,"body":original,"budget_flags":flags,"repeat_bytes_equal":repeats,
                        "body_stage_glb_identical":sha(bare) == reference_hash, "body_stage_reference_sha256":reference_hash,
                        "original_library_glb_identical":sha(bare) == baseline_hash,"checks_exit_zero":checks_ok,
                        "clips_played":curves,"peak_skin_leggings":peaks,"shoulders":shoulders,"probe":probe}
        peaks_control = control_peaks(probe)
        if peaks_control:
            figures[key]["tunic_control_peaks"] = peaks_control
            figures[key]["tunic_pose_peaks"] = pose_peaks(probe)
            control_rows.append(f"{name:<8} {level:<5} tunic  " + " ".join(f"{n:>7}" for n in peaks_control.values()))
        assert checks_ok and curves == 87 and all(repeats.values()) and sha(bare) == reference_hash
        assert actual["joints"] == 82 and actual["expressions"] == 15
        if a.shirt:
            shirt = digest(a.shirt / key)
            shirt_status = (a.work/"shirtchecks.log").read_text().splitlines()
            shirt_checks = all(f"{step} {name} {level} exit 0" in shirt_status for step in ("clips","compare","hand","strain"))
            assert shirt_checks and shirt["joints"] == 82 and shirt["expressions"] == 15
            figures[key]["shirt"] = shirt
            figures[key]["shirt_checks_exit_zero"] = shirt_checks
            figures[key]["shirt_budget_flags"] = [field for field in ("triangles","materials","embedded_textures","sidecar_textures")
                                                  if shirt[field] > 1.25*original[field]]
            if a.shirt_repeat:
                first, second = a.shirt / key, a.shirt_repeat / key
                equal = all(sha(first.with_suffix(s)) == sha(second.with_suffix(s)) for s in (".glb",".face.png"))
                assert equal, key
                figures[key]["repeat_bytes_equal"]["shirt"] = equal
            probe_dir = a.work / "shirt-probe"
            if probe_dir.is_dir():
                shirt_probe = read(probe_dir / f"{level}-{name}.json")
                shirt_peaks = [max(row[i] for v in shirt_probe.values() for row in v["seconds_skin_leggings"]) for i in (1,2)]
                figures[key]["shirt_probe"] = shirt_probe
                peaks_control = control_peaks(shirt_probe)
                if peaks_control:
                    figures[key]["shirt_control_peaks"] = peaks_control
                    figures[key]["shirt_pose_peaks"] = pose_peaks(shirt_probe)
                    control_rows.append(f"{name:<8} {level:<5} shirt  " + " ".join(f"{n:>7}" for n in peaks_control.values()))
                figures[key]["shirt_peak_skin_trousers"] = shirt_peaks
                shirt_rows.append(f"{name:<8} {level:<5} {shirt['triangles']:>6,}         {shirt['materials']:>2}        "
                                  f"{shirt['embedded_textures']} + {shirt['sidecar_textures']}         {shirt_peaks[0]:>3}   {shirt_peaks[1]:>6}")
        bands = []
        for region in ("skirt hem","belt","sleeve trim","collar"):
            values = [v["strain_p05_p95"][region] for v in probe.values()]
            bands.append(f"{min(x[0] for x in values):.2f}-{max(x[1] for x in values):.2f}")
        triangle_text = f"{actual['triangles']:,} ({original['triangles']:,})"
        material_text = f"{actual['materials']} ({original['materials']})"
        texture_text = f"{actual['embedded_textures']} + {actual['sidecar_textures']}"
        rows.append(f"{name:<8} {level:<5} {triangle_text:<18} {material_text:<18} {texture_text:<11}"
                    f"{peaks[0]:>3}  {peaks[1]:>8}   {' / '.join(bands)}"
                    + ("   FLAG " + ", ".join(flags) if flags else ""))
    if shirt_rows:
        rows.extend(["Moss shirt and trousers | Figure / LOD / triangles / materials / textures / peak skin / peak trousers", *shirt_rows])
    if control_rows:
        rows.extend(["Peak per sampled frame | figure / LOD / outfit / intrinsic / matched / garment skin / garment lower layer", *control_rows])
    deltas = [tuple(map(float,p)) for line in compare for p in re.findall(r"worst ([\d.]+)°.*translation worst ([\d.]+) cm",line)]
    assert len(deltas) == 1218 and all(p == (0.,0.) for p in deltas)
    record = {"figures":figures,"printed_rows":rows,"rig":(checks/"skeleton.txt").read_text().strip(),
              "comparisons":len(deltas),"maximum_degrees_cm":list(max(deltas))}
    if a.trials:
        record["fit_trials"] = read(a.trials)
    a.output.write_text(json.dumps(record,indent=2)+"\n")


if __name__ == "__main__":
    main()
