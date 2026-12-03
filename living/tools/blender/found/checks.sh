#!/usr/bin/env bash
# The foundation's checks on the exports mixes.sh and builds.sh wrote:
#   checks.sh [ASSET_DIR] [WORK_DIR] [OUT_DIR]
# For each figure (FIGURES, default the five mixes and the two builds) at both levels, into OUT_DIR:
#   FIGURE-LEVEL-clips.json   Blender plays every take with the bind scales (clip_check.py)
#   FIGURE-LEVEL-strain.json  edge strain by region through walk, run, sit_ground, sword_slash (strain.py)
#   FIGURE-LEVEL-hand.json    hand_check.py against the intermediate in WORK_DIR
#   skeleton.txt              skeleton_check.py against the shared clips' skeleton (RIG)
#   compare.txt               clips_compare.py against RIG, worst track per clip
# One line per step with its exit code; the script's own exit code is the number of failed steps.
set -uo pipefail
cd "$(dirname "$0")/../../../.."
export PATH="$HOME/.local/share/slop-tools/build-bin:$PATH" JOBS=${JOBS:-3}
tool=living/tools/blender/found
assets=${1:-living/game/assets/view/found}
work=${2:-.local/found/work}
out=${3:-.local/found/checks}
rig=${RIG:-$HOME/slop-assets/current/assets/lookdev/anim/own-clips.glb}
figures=${FIGURES:-base woman man elder child heavy slim}
failed=0
step() { # NAME CMD...: run, print the exit code, count failures
  local name=$1 code=0; shift
  "$@" || code=$?
  echo "$name exit $code"; [ "$code" = 0 ] || failed=$((failed + 1))
}
# Each Blender step takes the render lock shared, so a waiting gate gets in between steps.
locked() { python3 "$tool/render_lock.py" --what "checks $1" -- "${@:2}"; }
clips() { locked "clips $1 $2" blender -b -t 3 --python-exit-code 1 -P living/tools/blender/clip_check.py -- --bind-scales --in "$3" --out "$PWD/$out/$1-$2-clips.json" >"$out/$1-$2-clips.log" 2>&1; }
strain() { locked "strain $1 $2" blender -b -t 3 --python-exit-code 1 -P "$tool/strain.py" -- "$3" "$PWD/$out/$1-$2-strain.json" >"$out/$1-$2-strain.log" 2>&1; }
hand() { python3 "$tool/hand_check.py" "$3" "$4" >"$out/$1-$2-hand.json" 2>"$out/$1-$2-hand.err"; }
compare() { { echo "== $1 $2"; python3 living/tools/characters/clips_compare.py "$rig" "$3" --top 1; } >>"$out/compare.txt" 2>&1; }
mkdir -p "$out"; rm -rf "$out/skel"; mkdir -p "$out/skel/types"; : >"$out/compare.txt"
for level in near far; do
  for figure in $figures; do
    file="$PWD/$assets/$level/$figure.glb"
    ln -s "$file" "$out/skel/types/$figure-$level.glb"
    step "clips $figure $level" clips "$figure" "$level" "$file"
    step "strain $figure $level" strain "$figure" "$level" "$file"
    step "hand $figure $level" hand "$figure" "$level" "$work/$figure-l$([ "$level" = near ] && echo 2 || echo 1).glb" "$file"
    step "compare $figure $level" compare "$figure" "$level" "$file"
  done
done
skeleton() { python3 living/tools/characters/skeleton_check.py "$out/skel" --against "$rig" >"$out/skeleton.txt" 2>&1; }
step skeleton skeleton
tail -1 "$out/skeleton.txt"
exit "$failed"
