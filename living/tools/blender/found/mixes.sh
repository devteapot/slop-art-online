#!/usr/bin/env bash
# Regenerate the five foundation mixes, both levels, from the generator alone:
#   mixes.sh [ASSET_DIR] [WORK_DIR]
# ASSET_DIR/near/MIX.glb (L2) and ASSET_DIR/far/MIX.glb (L1), each with its .face.png, ready for
# the game's asset view, head_sheet.py (ASSET_DIR/near) and the checks. Bodies already in WORK_DIR
# are kept when REUSE_BODIES=1 (body.py unchanged); everything else is always rebuilt.
# HAND_SIZE passes another hands.py --size (an earlier stage's hands).
# OUTFIT=oilskin defaults to PALETTE=tide. APRON=0 leaves the panel off.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
export PATH="$HOME/.local/share/slop-tools/build-bin:$PATH" JOBS=${JOBS:-3}
tool=living/tools/blender/found
# Each generation step takes the render lock shared (render_lock.py), so a waiting gate gets in between steps.
locked() { python3 "$tool/render_lock.py" --what "mixes $mix l$level $1" -- "${@:2}"; }
assets=${1:-living/game/assets/view/found}
work=${2:-.local/found/work}
palette=${PALETTE:-madder}
extras=()
if [[ ${OUTFIT:-none} == oilskin ]]; then
  palette=${PALETTE:-tide}
  if [[ ${APRON:-1} == 0 ]]; then extras+=(--no-apron); fi
fi
mkdir -p "$work" "$assets/near" "$assets/far"
for mix in base woman man elder child; do
  for level in 2 1; do
    body="$work/$mix-body-l$level.glb"
    outfit_key="${OUTFIT:-none}:$palette${extras[*]}"
    cached_key=none:madder
    if [ -f "$body.outfit" ]; then read -r cached_key < "$body.outfit"; fi
    if [ "${REUSE_BODIES:-0}" != 1 ] || [ ! -s "$body" ] || [ "$cached_key" != "$outfit_key" ]; then
      locked body blender -b -t 3 --python-exit-code 1 -P "$tool/body.py" -- "$body" --preset "$mix" --level "$level" --outfit "${OUTFIT:-none}" --palette "$palette" "${extras[@]}" >/dev/null
      echo "$outfit_key" > "$body.outfit"
    fi
    out="$assets/$([ "$level" = 2 ] && echo near || echo far)/$mix.glb"
    # The intermediate's basename is the VRM title the head embeds.
    locked head python3 "$tool/head.py" "$body" "$work/$mix-l$level.glb" $([ "$level" = 1 ] && echo --far)
    locked hands python3 "$tool/hands.py" "$work/$mix-l$level.glb" "$out" ${HAND_SIZE:+--size "$HAND_SIZE"} >/dev/null
  done
done
