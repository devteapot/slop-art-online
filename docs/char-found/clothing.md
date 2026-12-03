# Character foundation · clothing

The clothing stage of the [character foundation](README.md), after the [head](head.md), the [hair](hair.md) and the [body](body.md). This page holds the stage's baseline, the rubric proposed for it and the plan for the first garment. Nothing of the garment is built yet: the session that made the baseline ended here (2026-12-03), and the next one starts from this page.

## Baseline

The baseline is what the figures wear today, photographed once with this stage's sheet so the critic scores it first.

[Baseline, the figures](cloth-baseline.png) · [Baseline, the edges and the motion](cloth-baseline-edges.png) · [manifest](cloth-baseline.json)

Today's singlet and shorts are paint, not garments. They are material tags (`top`, `shorts`, `shoes`) on the body cage's own faces in [cage.py](../../living/tools/blender/found/cage.py): no thickness, no hem, no collar, no folds, and their edges are the cage's ring lines. The baseline figures are the body stage's final exports (generator `5eacfd3e5`, the tree at `d620e1259`), byte for byte before and after the photographs; the manifest lists their hashes.

- **The figures:** the five mixes and the base at the two build extremes, whole, at one scale, level orthographic: front, side and back, shaded and in silhouette. An orange line on each silhouette is the undressed body's outline, so what a garment adds shows; on the baseline the two coincide. Then the play camera, 58° down, at Near and Middle at the screen's own pixels, and the far level whole and at Middle.
- **The edges and the motion:** the neckline, the sleeves and armpits, the waist, the lower hem at the thigh and the shoe tops, close up. Then the frames where cloth fails first: the arm at its highest (`sword_overhead`, `wave`), the widest stride of walk and run, the ground sit, the furthest twist of `sword_slash`; and the far level's walk and sit.
- **The light** is the look-dev scene's, as for the [body](body.md#baseline). The [lineup](lineup.png) is the body stage's last: taken again for this baseline, it came out the same file, byte for byte.

## Rubric, proposed

Five criteria of 20; a pass at 80 with none below 14, as for the other stages. The critic has not yet agreed it.

1. **Design and silhouette:** the outfit reads as clothes and as a person's standing at Middle in the play camera; the silhouette differs from the undressed body where a garment should.
2. **Fit across the figures:** the five mixes and the two builds at rest; no clipping, no skin showing through, no garment floating off the body; collars against the hair at the nape.
3. **Deformation in motion:** the arm at its highest, the widest strides, the ground sit and the twist; hems hold their shape, nothing pokes through, strain inside the garment's bands.
4. **Toon craft:** hems, folds, trim and palette in the look-dev light, against the head's and hair's bar.
5. **Far parity and budget:** the far level keeps the outfit's read; counts within +25% of the hair stage.

## The first garment: a belted tunic over leggings

One plain villager's outfit of our own design: a short-sleeved tunic to the upper thigh, a belt, close leggings and the shoes there are.

**Built in the cage,** on the path the body takes, so subdivision, skin weights, the morph shapes and the shoulder normals come from code that already passes the checks, and every morph fits by construction.

- **Hugging parts** (chest, shoulders, upper sleeve, leggings) are the body's own rings pushed out by an ease and tagged as cloth. The skin under them is replaced, not doubled: nothing can poke through, and they cost no triangles.
- **Free parts** are new rings: a skirt of three rings below the hip ring, one tube around both thighs; a flared ring at each sleeve's hem; a lip at the collar; the belt as two edge loops with a step; an inward lip at each free hem, so no inside face shows from a level view.
- **Folds are geometry at the hem:** a wave on the ring's own points (the torso has 16 a ring, so eight lobes at most), growing toward the hem. No textures.
- **The placeholder stays** as the generator's undressed output (`--outfit none`) and must regenerate byte-identical to the body stage; it is the sheet's `--body` reference.

**Parameters:** `tunic_len` (the hem along the thigh, first 0.30), `sleeve_len` (along the upper arm, first 0.45), `ease_chest`, `ease_waist` and `ease_skirt` in millimetres (the waist blouses over the belt), `hem_flare`, `hem_lobes`, `hem_wave`, `neck_width`, `neck_depth`, `belt_height`, `belt_width`, `legging_len`, and the cloth's, trim's and leggings' colours.

**The risk is the skirt.** No bone may be added to the 82, so it is weighted like wide shorts: each side follows its thigh, more toward the hem, blended across the middle. That is why the first hem is short. The ground sit stretches the middle panel, and that is the number to watch.

## Budget

Measured from the hair stage, whose +25% is the flag.

| | Hair stage | +25% | The first garment, estimated |
|---|---|---|---|
| Near triangles | 41,302 to 42,402 | about +10,300 | about +5,100 (+12%) |
| Far triangles | 11,762 to 11,886 | about +2,900 | about +1,300 (+11%) |
| Materials | 12 | 15 | 12, or 13 with a trim colour |
| Textures | 2 embedded, 1 sidecar | | unchanged |

The estimate is about 160 more cage quads (skirt and lip 64, sleeve hems 32, collar 16, belt 32, cuffs 16); a cage quad is 32 triangles near and 8 far. The outfit takes over the `top`, `shorts`, `band` and `shoes` materials. About half the room is left for a second layer.

## Skeleton, clips, strain and the far level

- **Skeleton and clips:** no new joints; a garment weighs to the 82 only, so `skeleton_check` and `clips_compare` are untouched, and the joint scales (the child's limbs, the elder's chest and arm, `ARM`) apply to cloth as to skin.
- **Head and hands:** the collar stays below the ring [head.py](../../living/tools/blender/found/head.py) zips the neck onto, and a short sleeve ends well before the wrist ring [hands.py](../../living/tools/blender/found/hands.py) replaces. A long sleeve is a later design and needs hands.py to know of it. The collar is checked against the bob and the long hair at the nape.
- **Strain:** a dressed export changes which edges fall in [strain.py](../../living/tools/blender/found/strain.py)'s regions, so it is not compared with the hand checkpoint. Strain runs twice: undressed, which must stay the body stage's; and dressed, with regions of the garment's own (skirt hem, sleeve hem, waist) whose bands are set from the first measured run.
- **Poke-through,** a new check: the count of skin vertices outside the garment at sampled frames of walk, run, `sit_ground`, `sword_slash` and `wave`. The target is none at the near level; the far level's count is reported.
- **Far level:** a garment subdivides with the body at level 1. The hem's wave sits on the cage's points, so it survives as a softer wave. The game's outline is a hull from the normals, so a free hem is outlined as the body is.

Left from the body stage for the session that takes this up: the waviness at the side of the man's nape, the inner elbow's volume on the elder and the slim build in the run (the elder's shoulder strain is 0.7013 against the band's 0.70), and the shin and ankle graze in the ground sit.

## Regenerating

```bash
living/tools/blender/found/mixes.sh living/game/assets/view/found .local/found/work
living/tools/blender/found/builds.sh living/game/assets/view/found .local/found/work
python3 living/tools/blender/found/cloth_sheet.py \
  living/game/assets/view/found docs/char-found/cloth-baseline.png
```

[cloth_sheet.py](../../living/tools/blender/found/cloth_sheet.py) runs the game six times (still, motion, the reach with its taller frame, far, play, play at the far level) and takes the [render lock](hair.md#regenerating) for each; with `--body DIR` it photographs the undressed figures once more for the outline. Its photographs and tiles are [body_sheet.py](../../living/tools/blender/found/body_sheet.py)'s.
