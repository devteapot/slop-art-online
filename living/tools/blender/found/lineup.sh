#!/usr/bin/env bash
# lineup.sh ASSET_DIR OUT.png [FRESH_CAP_DIR]: photograph the five mixes front and right profile in the game (level orthographic,
# 900 px per 1.96 m, plates) under the render lock, then compose them with lineup.py. Needs the game binary
# head_sheet.py builds. From the body stage on the light is the look-dev scene's (Cullet at noon, clear, the
# look-dev look), as body_sheet.py's.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
dir=$1; out=$2
if [[ $# -ge 3 ]]; then
  cap=$3
  mkdir "$cap"
else
  cap=.local/found/lineup-cap
  rm -rf "$cap"
  mkdir -p "$cap"
fi
files=$(for m in base woman man elder child; do printf '%s,' "$dir/$m.glb"; done)
python3 living/tools/blender/found/render_lock.py --what "lineup photographs" -- env LIVING_GAME_SIZE=1600x900 \
  LIVING_GAME_VIEW_ENV=cullet LIVING_GAME_VIEW_ATMO=1 LIVING_GAME_HOUR=12 LIVING_GAME_DAY_MINUTES=0 LIVING_GAME_WEATHER=clear LIVING_GAME_LOOK=lookdev \
  LIVING_GAME_VIEW_SHOTS="idle@1/front,idle@1/90:0" LIVING_GAME_VIEW_CLIP=idle LIVING_GAME_VIEW_PLATE=1 LIVING_GAME_VIEW_ORTHO=1 \
  LIVING_GAME_VIEW_ORTHO_M=1.96 LIVING_GAME_VIEW_ORTHO_Y=0.94 LIVING_VIEW_BLINK=1 \
  LIVING_GAME_VIEW="${files%,}" LIVING_GAME_VIEW_OUT="$PWD/$cap" LIVING_GAME_VIEW_HEIGHT="" RUST_LOG=warn,living_game=info \
  .local/head-sheet-target/release/living-game 2>&1 | grep -E 'ERROR|panicked' | head -5 || true
for m in base woman man elder child; do mv "$cap/$m" "$cap/own-$m"; done
python3 living/tools/blender/found/lineup.py "$cap" "$out"
