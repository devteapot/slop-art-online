#!/usr/bin/env bash
# Rebuild the outfit study in a fresh worktree-local directory with a linked
# render set and the release viewer used by head_sheet.py. From the repo root:
#   bash living/tools/blender/found/outfit_batch.sh bd988b1cb my-fit
#   # After generating and checking the files, run the last four commands
#   # printed below to photograph, compose and record the study.
# A third argument runs just one step in an existing study. Run prepare first,
# then generate-CUT for all five cuts, check-CUT for all five, long and pack.
set -euo pipefail
cd "$(dirname "$0")/../../../.."
base=${1:?baseline revision}
name=${2:?study directory name}
step=${3:-all}
[[ $name =~ ^[A-Za-z0-9][A-Za-z0-9_-]*$ ]] || exit 2
tool=living/tools/blender/found
work=.local/tmp/$name
assets=living/game/assets/view/$name
export PATH="$HOME/.local/share/slop-tools/build-bin:$PATH" JOBS=3 OPENBLAS_NUM_THREADS=1 OMP_NUM_THREADS=1
unset REUSE_BODIES HAND_SIZE TOOL FIGURES
locked() { python3 "$tool/render_lock.py" --what "$name $step $1" -- "${@:2}"; }
blender_step() { locked "$1" blender -b -t 3 --python-exit-code 1 -P "$1" -- "${@:2}"; }
cuts=(none tunic shirt on off)
mixes=(base woman man elder child heavy slim)

prepare() {
  [[ ! -e $work && ! -e $assets && ! -L living/game/assets/view ]]
  mkdir -p "$work/control-src" "$assets"
  git rev-parse --verify "$base^{commit}" >"$work/base"
  git archive "$(cat "$work/base")" living/tools | tar -xf - -C "$work/control-src"
  {
    blender_step "$tool/cloth_probe.py"
    echo "cloth_probe selftest OK"
    locked arm_clear python3 living/tools/characters/arm_clear.py --self-test
  } >"$work/selftests.log"
  if systemctl --user list-units 'devbox-merge-queue-*' --state=active --no-legend | grep -q . ||
     systemctl list-units 'devbox-merge-queue-*' --state=active --no-legend | grep -q .; then
    echo "A merge queue is active. Wait for it before running the stride test." >&2
    exit 1
  fi
  CARGO_BUILD_JOBS=8 CARGO_TARGET_DIR="$PWD/.local/head-sheet-target" \
    flock -s "$HOME/.local/state/slop-build/gate.lock" cargo test --release -p living-game \
      --manifest-path living/Cargo.toml hips_scale_and_stride_match_found_mix_hierarchies >"$work/stride.log"
}

generate() {
  local cut=$1 version=$tool target=$assets/$1 dir=$work/$1 script
  export OUTFIT=$cut PALETTE=madder APRON=1
  case $cut in
    on|off)
      export OUTFIT=oilskin PALETTE=tide
      if [[ $cut == off ]]; then export APRON=0; fi ;;
    none|tunic|shirt)
      if [[ $cut == shirt ]]; then export PALETTE=moss; fi
      version=$work/control-src/$tool
      dir=$work/main/$cut
      target=$dir/assets ;;
    *) exit 2 ;;
  esac
  [[ ! -e $dir && ! -e $assets/$cut && ! -e $work/repeat/$cut ]]
  for script in mixes builds; do
    "$version/$script.sh" "$PWD/$target" "$PWD/$dir/work"
    "$tool/$script.sh" "$work/repeat/$cut/assets" "$work/repeat/$cut/work"
  done
  diff -qr "$target" "$work/repeat/$cut/assets"
  if [[ $version != "$tool" ]]; then locked stage cp -R "$target" "$assets/$cut"; fi
}

check_cut() {
  local cut=$1 dir=$work/$1 folder=$work/$1 lod mix file clip
  [[ " ${cuts[*]} " == *" $cut "* ]] || exit 2
  if [[ $cut != on && $cut != off ]]; then dir=$work/main/$cut; fi
  [[ ! -e $dir/checks && -d $dir/work && -d $assets/none && ! -e $work/check-$cut.log ]]
  "$tool/checks.sh" "$assets/$cut" "$dir/work" "$dir/checks" | tee "$work/check-$cut.log"
  mkdir -p "$folder/probe"
  if [[ $cut == on ]]; then mkdir -p "$folder/hair"; fi
  for lod in near far; do
    mkdir -p "$work/nearest/$cut/$lod"
    for mix in "${mixes[@]}"; do
      file=$assets/$cut/$lod/$mix.glb
      if [[ $cut != none ]]; then
        blender_step "$tool/cloth_probe.py" "$file" "$folder/probe/$lod-$mix.json" "$assets/none/$lod/$mix.glb"
      fi
      if [[ $cut == on ]]; then
        blender_step "$tool/cloth_probe.py" "$file" "$folder/hair/$lod-$mix.json" --hair-motion
      fi
      if [[ $mix == man && $cut != shirt ]]; then clip=sit_ground
      elif [[ $mix == woman && $cut != tunic ]]; then clip=sword_slash
      else continue; fi
      blender_step living/tools/characters/arm_clear.py "$file" --clearance --clips-list "$clip" \
        --json "$work/nearest/$cut/$lod/$mix.json"
      if [[ $lod == near || $cut == on || $cut == off ]]; then
        blender_step "$tool/outfit_reach.py" "$file" "$work/reach/$cut/$lod/$mix.glb" --case "$mix"
      fi
    done
  done
}

long_hair() {
  # Same cutter, head and hands as the seven-body run. Vary only the
  # hairstyle for the collar check and count a matching undressed control.
  local pass dir dest level lod mix body mid file
  local -a opts
  [[ ! -e $assets/long && ! -e $work/long && ! -e $work/repeat/long ]]
  mkdir -p "$work/long/hair" "$work/long/probe"
  for pass in coat repeat bare; do
    mkdir -p "$work/long/$pass-work"
    case $pass in
      coat) dir=$work/on; dest=$assets/long ;;
      repeat) dir=$work/repeat/on; dest=$work/repeat/long ;;
      bare) dir=$work/main/none; dest=$work/long/bare ;;
    esac
    for level in 2 1; do
      lod=near
      opts=()
      if [[ $level == 1 ]]; then lod=far; opts+=(--far); fi
      mkdir -p "$dest/$lod"
      for mix in base woman; do
        body=$dir/work/$mix-body-l$level.glb
        mid=$work/long/$pass-work/$mix-l$level.glb
        file=$dest/$lod/$mix.glb
        locked long_head python3 "$tool/head.py" "$body" "$mid" --hair long "${opts[@]}"
        locked long_hands python3 "$tool/hands.py" "$mid" "$file"
        if [[ $pass == coat ]]; then
          blender_step "$tool/cloth_probe.py" "$file" "$work/long/hair/$lod-$mix.json" --hair-motion
        fi
      done
    done
  done
  diff -qr "$assets/long" "$work/repeat/long"
  FIGURES="base woman" "$tool/checks.sh" "$assets/long" "$work/long/coat-work" "$work/long/checks" \
    | tee "$work/check-long.log"
  for lod in near far; do
    for mix in base woman; do
      blender_step "$tool/cloth_probe.py" "$assets/long/$lod/$mix.glb" "$work/long/probe/$lod-$mix.json" \
        "$work/long/bare/$lod/$mix.glb"
    done
  done
}

pack() {
  local cut names src dir IFS=,
  names="${mixes[*]}"
  locked pack_test python3 "$tool/pack_play.py" --self-test
  for cut in on off; do
    for dir in "$work/$cut" "$work/repeat/$cut"; do
      src=$assets/$cut
      if [[ $dir == "$work/repeat/$cut" ]]; then src=$dir/assets; fi
      [[ ! -e $dir/packed ]]
      locked pack python3 "$tool/pack_play.py" "$src" "$dir/packed" --mixes "$names" >"$dir/packed.json"
    done
    diff -qr "$work/$cut/packed" "$work/repeat/$cut/packed"
    blender_step "$tool/pack_play.py" --verify-blender "$assets/$cut/near" "$work/$cut/packed" --mixes "$names"
  done
}

if [[ $step == all || $step == prepare ]]; then prepare; fi
[[ $(cat "$work/base") == "$(git rev-parse --verify "$base^{commit}")" ]]
case $step in
  prepare) exit 0 ;;
  generate-*) generate "${step#generate-}"; exit 0 ;;
  check-*) check_cut "${step#check-}"; exit 0 ;;
  long) long_hair; exit 0 ;;
  all)
    for cut in "${cuts[@]}"; do generate "$cut"; done
    for cut in "${cuts[@]}"; do check_cut "$cut"; done
    long_hair ;;
  pack) ;;
  *) exit 2 ;;
esac
[[ ! -e $work/pack-check.log ]]
pack >"$work/pack-check.log"
cat <<EOF
python3 $tool/outfit_shoot.py $assets $work/photos $work/reach
python3 $tool/outfit_sheet.py $work/photos $work/reach $work/$name.png
bash $tool/lineup.sh $assets/on/near $work/$name-lineup.png $work/lineup-cap
python3 $tool/outfit_evidence.py $assets $work $work/$name.png $work/report.json --baseline $base
EOF
