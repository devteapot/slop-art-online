# Character foundation · body and morph variety

The body stage of the [character foundation](README.md), after the [head](head.md) and the [hair](hair.md). This page holds the stage's baseline; each iteration adds its sheet and what it changed.

## Baseline

The baseline is the body as the hair stage left it (generator `460b00485`), photographed once with this stage's sheet so the critic scores it first.

[Baseline, the figures](body-baseline.png) · [Baseline, the joins and the motion](body-baseline-joins.png) · [manifest](body-baseline.json)

- **The figures:** the five mixes and the base at the two build extremes (`Build_Heavy` 1 and `Build_Slim` 1), whole, at one scale, level orthographic: front, side and back, shaded and in silhouette. Then the play camera, 58° down, at Near and Middle at the screen's own pixels, and the far level whole and at Middle.
- **The joins and the motion:** the neck from the front, the side and behind, the shoulders, a wrist and hand, the hips and knees. Then the frame of idle, walk, run and the ground sit in which a joint is turned furthest from its rest (the upper arm, the thigh, the knee), and the walk at the far level.
- **The light** is the look-dev scene's, as [lookdev_shoot.py](../../living/tools/lookdev_shoot.py) sets it for its characters stage: Cullet's atmosphere at noon (`LIVING_GAME_VIEW_ENV=cullet`, `LIVING_GAME_VIEW_ATMO=1`, hour 12, the clock stopped), clear weather, and the look-dev look (`LIVING_GAME_LOOK=lookdev`). The client is main's at `20a5a2a07`. The lineup takes the same light from this stage on.

The baseline's five mixes are the hair stage's ten exports, byte for byte; the manifest lists every input's hash. Its two builds come from the same generator commit.

## Iteration 1

[The figures](body-sheet.png) · [the joins and the motion](body-sheet-joins.png) · [manifest](body-sheet.json) · [lineup](lineup.png) · [checks](evidence/body-session-1.json)

What changed against the baseline, all in the generator's parameters:

- **The neck ring.** The ring where the head's neck meets the body used to flare toward the placeholder head's lowest ring, which gave the man a step under the chin and the child a notch at the nape. It now follows the neck's own column (`NECK_TOP` in [cage.py](../../living/tools/blender/found/cage.py)). The head's neck also takes the body's normals as the body shows them at each mix, so the tone step low on the nape is gone: the angle between the two sides' normals at the ring was up to 56° on the man, 42° on the child and 16° on the elder, and is 0° on all five.
- **Hands** are 17% smaller on every mix (`--size` 0.94, was 1.135), and the man's a further 9% (`hand` 1.03, was 1.13).
- **Arms** are 7% shorter on every mix (`ARM` 0.93): the mesh beyond the shoulder, the upper arm's joint scale, and the hands' own scale against it, the same three places the child's shortening already used.
- **The man:** narrower shoulders (`sh_w` 0.010, was 0.016), a smaller chest (1.22, was 1.27) and thinner arms (1.12, was 1.29), so the deltoids no longer balloon.
- **The elder:** the stoop's curve along the back is flatter and spread over more of the spine, so the upper back leans rather than lumps.
- **The child:** longer legs (the shortening is 13%, was 17%) and slimmer ones (`leg` 0.98, was 1.05).
- **The wrist** ring is slimmer (1.05, was 1.11), for the smaller hand.

The head and hair are the hair stage's; only the neck's rows, the skull's closure low at the back and the hair at the nape moved with the ring. Triangle counts, materials and textures are unchanged.

## Regenerating

```bash
living/tools/blender/found/mixes.sh living/game/assets/view/found .local/found/work
living/tools/blender/found/builds.sh living/game/assets/view/found .local/found/work
python3 living/tools/blender/found/body_sheet.py \
  living/game/assets/view/found docs/char-found/body-sheet.png
living/tools/blender/found/lineup.sh living/game/assets/view/found/near docs/char-found/lineup.png
living/tools/blender/found/checks.sh living/game/assets/view/found .local/found/work .local/found/checks
```

[builds.sh](../../living/tools/blender/found/builds.sh) writes `heavy.glb` and `slim.glb` beside the five mixes at both levels. [body_sheet.py](../../living/tools/blender/found/body_sheet.py) runs the game five times (still, motion, far, play, play at the far level) and takes the [render lock](hair.md#regenerating) for each; `builds.sh` takes it for each generation step. [checks.sh](../../living/tools/blender/found/checks.sh) runs the stage's checks on all fourteen exports (the five mixes and the two builds, both levels): Blender's playback of the 87 takes, the strain by region, `hand_check`, `clips_compare` and `skeleton_check`; `FIGURES` names fewer.

For the baseline, the generator at `460b00485` was unpacked beside the checkout and `builds.sh` pointed at it:

```bash
git archive 460b00485 living/tools | tar -x -C .local/found/gen-base
TOOL=.local/found/gen-base/living/tools/blender/found HAND_SIZE=1.135 \
  living/tools/blender/found/builds.sh living/game/assets/view/body-baseline .local/found/base-work
```
