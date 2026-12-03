#!/usr/bin/env bash
# Regenerate the five foundation mixes, both levels, from the generator alone:
#   mixes.sh [ASSET_DIR] [WORK_DIR]
# ASSET_DIR/near/MIX.glb (L2) and ASSET_DIR/far/MIX.glb (L1), each with its .face.png, ready for
# the game's asset view, head_sheet.py (ASSET_DIR/near) and the checks. Bodies already in WORK_DIR
# are kept when REUSE_BODIES=1 (body.py unchanged); everything else is always rebuilt.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
export PATH="$HOME/.local/share/slop-tools/build-bin:$PATH" JOBS=${JOBS:-3}
tool=living/tools/blender/found
assets=${1:-living/game/assets/view/found}
work=${2:-.local/found/work}
mkdir -p "$work" "$assets/near" "$assets/far"
for mix in base woman man elder child; do
  for level in 2 1; do
    body="$work/$mix-body-l$level.glb"
    if [ "${REUSE_BODIES:-0}" != 1 ] || [ ! -s "$body" ]; then
      blender -b -t 3 --python-exit-code 1 -P "$tool/body.py" -- "$body" --preset "$mix" --level "$level" >/dev/null
    fi
    out="$assets/$([ "$level" = 2 ] && echo near || echo far)/$mix.glb"
    # The intermediate's basename is the VRM title the head embeds.
    python3 "$tool/head.py" "$body" "$work/$mix-l$level.glb" $([ "$level" = 1 ] && echo --far)
    python3 "$tool/hands.py" "$work/$mix-l$level.glb" "$out" --size 1.135 >/dev/null
  done
done
