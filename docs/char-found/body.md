# Character foundation · body and morph variety

The body stage of the [character foundation](README.md), after the [head](head.md) and the [hair](hair.md). This page holds the stage's baseline; each iteration adds its sheet and what it changed.

## Baseline

The baseline is the body as the hair stage left it (generator `460b00485`), photographed once with this stage's sheet so the critic scores it first.

[Baseline, the figures](body-baseline.png) · [Baseline, the joins and the motion](body-baseline-joins.png) · [manifest](body-baseline.json)

- **The figures:** the five mixes and the base at the two build extremes (`Build_Heavy` 1 and `Build_Slim` 1), whole, at one scale, level orthographic: front, side and back, shaded and in silhouette. Then the play camera, 58° down, at Near and Middle at the screen's own pixels, and the far level whole and at Middle.
- **The joins and the motion:** the neck from the front, the side and behind, the shoulders, a wrist and hand, the hips and knees. Then the frame of idle, walk, run and the ground sit in which a joint is turned furthest from its rest (the upper arm, the thigh, the knee), and the walk at the far level.
- **The light** is the look-dev scene's, as [lookdev_shoot.py](../../living/tools/lookdev_shoot.py) sets it for its characters stage: Cullet's atmosphere at noon (`LIVING_GAME_VIEW_ENV=cullet`, `LIVING_GAME_VIEW_ATMO=1`, hour 12, the clock stopped), clear weather, and the look-dev look (`LIVING_GAME_LOOK=lookdev`). The client is main's at `20a5a2a07`. The lineup takes the same light from this stage on.

The baseline's five mixes are the hair stage's ten exports, byte for byte; the manifest lists every input's hash. Its two builds come from the same generator commit.

## Regenerating

```bash
living/tools/blender/found/mixes.sh living/game/assets/view/found .local/found/work
living/tools/blender/found/builds.sh living/game/assets/view/found .local/found/work
python3 living/tools/blender/found/body_sheet.py \
  living/game/assets/view/found docs/char-found/body-sheet.png
living/tools/blender/found/lineup.sh living/game/assets/view/found/near docs/char-found/lineup.png
```

[builds.sh](../../living/tools/blender/found/builds.sh) writes `heavy.glb` and `slim.glb` beside the five mixes at both levels. [body_sheet.py](../../living/tools/blender/found/body_sheet.py) runs the game five times (still, motion, far, play, play at the far level) and takes the [render lock](hair.md#regenerating) for each; `builds.sh` takes it for each generation step.

For the baseline, the generator at `460b00485` was unpacked beside the checkout and `builds.sh` pointed at it:

```bash
git archive 460b00485 living/tools | tar -x -C .local/found/gen-base
TOOL=.local/found/gen-base/living/tools/blender/found HAND_SIZE=1.135 \
  living/tools/blender/found/builds.sh living/game/assets/view/body-baseline .local/found/base-work
```
