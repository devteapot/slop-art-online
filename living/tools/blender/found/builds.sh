#!/usr/bin/env bash
# The base at the two build extremes, both levels, for the body sheet:
#   builds.sh [ASSET_DIR] [WORK_DIR]
# ASSET_DIR/near/heavy.glb and slim.glb (L2), ASSET_DIR/far/heavy.glb and slim.glb (L1), each with
# its .face.png, beside the five mixes mixes.sh writes: the base preset with --build 1 (Build_Heavy)
# and --build -1 (Build_Slim). TOOL names another copy of the generator (a baseline's); HAND_SIZE
# passes another hands.py --size.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
export PATH="$HOME/.local/share/slop-tools/build-bin:$PATH" JOBS=${JOBS:-3}
lock=living/tools/blender/found/render_lock.py
tool=${TOOL:-living/tools/blender/found}
assets=${1:-living/game/assets/view/found}
work=${2:-.local/found/work}
palette=${PALETTE:-madder}
extras=()
if [[ ${OUTFIT:-none} == oilskin ]]; then
  palette=${PALETTE:-tide}
  if [[ ${APRON:-1} == 0 ]]; then extras+=(--no-apron); fi
fi
mkdir -p "$work" "$assets/near" "$assets/far"
# Each generation step takes the render lock shared, so a waiting gate gets in between steps.
locked() { python3 "$lock" --what "builds $name l$level $1" -- "${@:2}"; }
for pair in heavy=1 slim=-1; do
  name=${pair%%=*}
  for level in 2 1; do
    body="$work/$name-body-l$level.glb"
    locked body blender -b -t 3 --python-exit-code 1 -P "$tool/body.py" -- "$body" --preset base --build "${pair#*=}" --level "$level" --outfit "${OUTFIT:-none}" --palette "$palette" "${extras[@]}" >/dev/null
    out="$assets/$([ "$level" = 2 ] && echo near || echo far)/$name.glb"
    # The intermediate's basename is the VRM title the head embeds.
    locked head python3 "$tool/head.py" "$body" "$work/$name-l$level.glb" $([ "$level" = 1 ] && echo --far)
    locked hands python3 "$tool/hands.py" "$work/$name-l$level.glb" "$out" ${HAND_SIZE:+--size "$HAND_SIZE"} >/dev/null
  done
done
