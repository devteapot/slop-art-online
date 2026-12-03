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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    for name in ("tunic", "none", "work", "baseline", "output"):
        parser.add_argument(name, type=Path)
    a = parser.parse_args()
    baseline = read(a.baseline)["inputs_sha256"]
    body_stage = read(a.baseline.parent / "evidence/body-session-2.json")["checks"]
    checks = a.work / "checks"
    status = (a.work / "checks.log").read_text().splitlines()
    compare = (checks / "compare.txt").read_text().splitlines()
    figures = {}
    rows = ["Tunic against body stage | flag >25% | triangles, materials and textures | peak outside vertices per sampled pose",
            "Figure / LOD     Triangles (body)     Materials (body)     Textures embedded + sidecar     Skin     Leggings     Strain p05 to p95 over clips: skirt / belt / sleeve / collar"]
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
        for clip, expected in body_stage[f"{name}-{level}"]["shoulders_p05_p95"].items():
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
                        "body_stage_glb_identical":sha(bare) == baseline_hash,"checks_exit_zero":checks_ok,
                        "clips_played":curves,"peak_skin_leggings":peaks,"shoulders":shoulders,"probe":probe}
        assert checks_ok and curves == 87 and all(repeats.values()) and sha(bare) == baseline_hash
        assert actual["joints"] == 82 and actual["expressions"] == 15
        bands = []
        for region in ("skirt hem","belt","sleeve trim","collar"):
            values = [v["strain_p05_p95"][region] for v in probe.values()]
            bands.append(f"{min(x[0] for x in values):.2f}–{max(x[1] for x in values):.2f}")
        rows.append(f"{name} / {level}     {actual['triangles']:,} ({original['triangles']:,})     "
                    f"{actual['materials']} ({original['materials']})     {actual['embedded_textures']} + {actual['sidecar_textures']}     "
                    f"{peaks[0]}     {peaks[1]}     {' / '.join(bands)}     {'FLAG '+','.join(flags) if flags else ''}")
    deltas = [tuple(map(float,p)) for line in compare for p in re.findall(r"worst ([\d.]+)°.*translation worst ([\d.]+) cm",line)]
    assert len(deltas) == 1218 and all(p == (0.,0.) for p in deltas)
    record = {"figures":figures,"printed_rows":rows,"rig":(checks/"skeleton.txt").read_text().strip(),
              "comparisons":len(deltas),"maximum_degrees_cm":list(max(deltas))}
    a.output.write_text(json.dumps(record,indent=2)+"\n")


if __name__ == "__main__":
    main()
