# Character foundation · modelled head

Session iteration 2 of the head stage (2026-12-03). Generator commit `0df51eb94`; iteration 1 was `fe0ea6b7a` and scored 63 against the baseline's 33. This replaces the fitted head of the [earlier checkpoint](head-checkpoint.md), which gave every mix one face.

[Judging sheet, near heads](head-sheet.png) ([manifest](head-sheet.json)) · [Same sheet, far heads](head-sheet-far.png) ([manifest](head-sheet-far.json)) · [Lineup](lineup.png) · [Live blink and speech](live-face.png) · [Counts and checks](evidence/head-session-2.json) ([iteration 1](evidence/head-session-1.json)) · [Baseline sheet](head-baseline.png)

## What the head is

[head.py](../../living/tools/blender/found/head.py) builds the head from a parameter set (`BASE`) with numpy and Pillow. It reads only the generated body. It uses no outside mesh or texture and no Blender step.

- **Skin:** a loft of rings from the crown to the neck. Each ring has a front, a side and a back point joined by superellipse quarters. The jaw line is one ring of the mesh, from the chin through the jaw's corner to the nape.
- **Openings:** each eye and the mouth replace a window of the grid with rings that end on the lid and lip lines. An expression is the same build with those lines moved, so the 15 `Fcl_*` targets are differences of two builds.
- **Parts:** eye whites, oval irises whose top fifth sits under the upper lid, lashes with a wing, lid creases, brows, the mouth line, upper teeth behind the upper lip and ears with a rim, fold and bowl are modelled shapes.
- **Identity:** each of the body's nine morphs moves the head's parameters (`MORPHS`): skull, jaw corner and chin, eye size, height and tilt, nose, lips, brow weight, cheek, ears, and the painted age lines, blush, lip colour and stubble. A morph target is the build at that morph minus the base build.
- **Paint:** one 1024 px atlas per mix, painted from each texel's place on the head, and a 192 px iris.
- **Lighting:** the face carries designed normals of a near-cylindrical proxy, which becomes an ellipsoid above the brow. The back of the head and the ears shade by their own normals. The under-jaw and neck are the body's skin material with their own normals, so the jaw's edge is a change of plane.
- **Far head:** `--far` builds the same head on a coarser lattice (2,318 triangles against 4,886). Every feature row stays, so the outline, atlas and expressions match.

## Regenerating

```bash
living/tools/blender/found/mixes.sh living/game/assets/view/found .local/found/work
python3 living/tools/blender/found/head_sheet.py \
  living/game/assets/view/found/near docs/char-found/head-sheet.png
python3 living/tools/blender/found/head_sheet.py \
  living/game/assets/view/found/far docs/char-found/head-sheet-far.png
```

`mixes.sh` runs `body.py`, `head.py` and `hands.py --size 1.135` for the five mixes at both levels. It writes `near/MIX.glb` (L2) and `far/MIX.glb` (L1), each with its `.face.png`. `REUSE_BODIES=1` keeps bodies already in the work folder. A repeat generation of elder L2 was byte-identical.

The lineup photographs the near files front and at 90° with the idle clip at 1 s, level orthographic at 900 px per 1.96 m, camera height 0.94 m, with plates, and composes them with [lineup.py](../../living/tools/blender/found/lineup.py).

```bash
python3 living/tools/blender/found/live_face.py \
  living/game/assets/view/found/near/woman.glb docs/char-found/live-face.png --y 1.50
```

[live_face.py](../../living/tools/blender/found/live_face.py) opens the file in the asset view's bind mode, where the game's face driver runs. It takes 240 frames of the blinking face and 50 with the Talk act, then picks the open-eyed frame, the frame with the least eye white and the widest mouth. [Its record](live-face.json) lists the frames and their measurements; the blink frame shows no eye white.

`head_sheet.py` now keeps the body's vertices in the face-only variant and hides its triangles. Before, the viewer grounded the bare head by its bind bounds, the posed head of a short mix dipped below the ground, and the ground's edge shadowed the face. That was the red band on the child's face-only tile.

## Counts

| | L1 (far) | L2 (near) | Checkpoint L1 / L2 |
|---|---|---|---|
| Body | 5,440 | 21,760 | 5,440 / 21,760 |
| Hands | 2,816 | 11,088 | 2,816 / 11,088 |
| Head | 2,318 | 4,886 | 7,028 / 7,028 |
| Hair | 0 | 0 | 0 / 0 |
| Total | 10,574 | 37,734 | 15,284 / 39,908 |

All five mixes have the same counts. Each export has 11 materials (six body, five head), 2 embedded textures and 1 sidecar; the checkpoint had 11 materials, 3 embedded textures and 1 sidecar. Both totals are below the checkpoint. Against iteration 1 the near head grew 40% (3,478 to 4,886) for the denser lattice, the nose and chin rows, the teeth and the ears; the far head grew 13% (2,050 to 2,318).

## Checks

- All ten exports played all 87 takes in Blender with `clip_check.py --bind-scales`.
- `skeleton_check.py` found no bone away from the pinned `own-clips.glb` in any of the ten.
- `clips_compare.py` reported 0.00° rotation and 0.0 cm translation drift on all ten.
- `strain.py` matches [the hands checkpoint](evidence/hand-strain.json) exactly in all 20 shared regions per export. The shoulder p05–p95 envelope remains 0.7115–1.2453 in walk and 0.7123–1.2248 in run.
- Each export has 82 joints, the 15 `Fcl_*` targets and 15 VRM expression groups. `hand_check.py` passed on all ten.

## Known gaps

- The far eye still reads a little off the near eye's gaze in three-quarter. The whites and irises sit closer behind the lids than before; the eyes follow the face's curve.
- The under-jaw shows a fold line from the chin toward the neck on the woman, and a second soft bump under the man's chin in profile.
- From behind, the jaw's corners stand out beside the neck with a small step under them.
- The elder's forehead creases are faint at the sheet's tile size.
- The brows and lashes are flat shapes just off the skin. At grazing angles their ends can touch the outline.
