# Character foundation · modelled hair

Hair iteration 1 (2026-12-03), on the head of the [head stage](head.md). The baseline for this stage is the head-stage commit, which has no hair.

[Hair sheet: back views, the clips' extreme frames, the character path, the far level and the styles](hair-sheet.png) ([manifest](hair-sheet.json)) · [Judging sheet, near](head-sheet.png) ([manifest](head-sheet.json)) · [Same sheet, far](head-sheet-far.png) ([manifest](head-sheet-far.json)) · [Lineup](lineup.png) · [Live blink and speech under the fringe](live-face.png) ([record](live-face.json)) · [Counts and checks](evidence/hair-session-1.json)

## What the hair is

[hairstyle.py](../../living/tools/blender/found/hairstyle.py) builds the hair with numpy from the head's own lattice. [head.py](../../living/tools/blender/found/head.py) calls it for every identity shape of a head, so each morph's hair fits that morph's skull, ears and brows, and the differences are the hair's nine morph targets. It uses no outside mesh, no texture and no Blender step.

- **The skull** is read from the head's rings as a table of radii round the cranium's centre, and as a table of horizontal radii by height that also holds the ears. Hair on the head is placed by angle on the first. Hair that hangs is kept outside the second.
- **The hairline** is one closed curve round the head, set by heights at the forehead, the temples, the sideburn, over and behind the ear and the nape. A bare top is a second curve above which nothing grows.
- **The cap** is a shell from the crown to the hairline, 3 to 6 mm off the scalp. Its edges lie 0.5 mm off the scalp, so the hairline is the edge's own line. The bob continues it downward as a curtain behind its locks.
- **Locks** are closed, tapered volumes with a raised ridge, laid like shingles: each has a low edge under its neighbour and a high edge over the next. The fringe and the lower ring run down the skull's meridians from a parting, leave the head at the hairline and hang to the style's length, ending in points. A fan of locks covers the crown from a whorl. On the tied-back style the fan is gathered at the knot.
- **The tail** is a knot at the back of the head and a bundle of five locks from it. It hangs behind the body's back, which head.py measures from the body for each identity shape. Its vertices follow the head, the neck and the upper chest by height, so it stays on the back when the head turns up.
- **Shading:** the material is `M00_000_00_Hair_00_HAIR` with one colour. Locks on the head take their lighting from the head's one mass and a tail from its own line, so steps between locks draw no stripes of rim light. A lock's low edge is painted darker in the vertex colours (`LOW_SHADE`), which is the shade between locks. The second UV set carries a lock number and the ring mask for the game's hair lighting; the first carries strand coordinates for the ring's comb teeth.

## Styles and parameters

A style is a parameter of the generator (`--hair short|bob|tail|none`), not a file per person. A style fixes the topology; its numbers and the morphs' move the vertices only.

| Style | What it is | Near triangles | Far triangles |
|---|---|---:|---:|
| `short` | layered crop: parted fringe, lower ring to just under the hairline, crown fan | 4,380 | 1,232 |
| `bob` | fringe ending above the brows, sides and back to the jaw line over the ears, ends turned in | 4,668 | 1,312 |
| `tail` | combed back to a knot, parted fringe, two side strands, a long tail | 3,568 | 1,188 |

Without `--hair`, the mix picks: an elder, a child or a man gets `short`, a woman `tail`, anyone else `bob`.

`HAIR_BASE` holds the numbers and `HAIR_MORPHS` what each identity morph adds:

| Number | Meaning | Morphs that move it |
|---|---|---|
| `hl`, `nape`, `sideburn` | the hairline's heights | man, child, elder |
| `vol`, `width` | cap thickness and lock height; lock width | woman +, man −, child +, elder − |
| `fringe` | the fringe's tips against the brows' top | woman and child lower, man higher |
| `reach` | length of what hangs | man −, child +, elder − |
| `recede`, `bald` | the hairline climbs; the top is bare down to a band | elder 1.0 each |
| `sweep`, `spike` | the fringe's sideways drift; how far tips stand off | woman, man, child, elder |

The colour moves with the morphs too (`COLOUR_TO`): the elder grey, the child fair, the man dark, the woman auburn.

`--hair-set name=value,...` fixes numbers that the morphs may then not move. `--hair-set bald=0` gives an elder a receding hairline with hair on top, and `--hair-set bald=0.5,recede=0.3` a thinning crown. The sheet's last section shows both.

The far level keeps the near level's locks at the same places, with fewer sections and four points round each lock instead of six.

## Regenerating

```bash
REUSE_BODIES=1 living/tools/blender/found/mixes.sh living/game/assets/view/found .local/found/work
python3 living/tools/blender/found/hair_sheet.py \
  living/game/assets/view/found docs/char-found/hair-sheet.png --bodies .local/found/work
python3 living/tools/blender/found/head_sheet.py \
  living/game/assets/view/found/near docs/char-found/head-sheet.png
python3 living/tools/blender/found/head_sheet.py \
  living/game/assets/view/found/far docs/char-found/head-sheet-far.png
```

[hair_sheet.py](../../living/tools/blender/found/hair_sheet.py) photographs the ten exports in the game, level orthographic. Its motion rows use the frame of each clip in which the head lies furthest back on the chest; [head_pitch.py](../../living/tools/blender/found/head_pitch.py) finds it. Its character-path rows open the files in the bind pose, where the game draws the hair with its own lighting, ring and outline. The clip rows draw hair as plain toon bands, because the game treats a file with embedded clips as scenery.

## Head fix carried in this commit

The brows' outer tails sank into the skin in some expressions and on the far lattice. The brows were seated on a smoothed depth of the lattice, which falls behind the lattice's triangles round the temple. They are now seated on the triangles themselves where those stand in front (`facets` in head.py), with the tail 0.6 mm off the skin.

## Known gaps

- **The tail is rigid.** It follows the head, neck and upper chest by height and has no bones of its own, so it does not swing in walk or run, and it kinks a little at the knot when the head tips furthest back (talk, 24° on the base).
- **Front silhouettes are close on the short style.** The man, the child and the elder share `short`; volume, width, spike and colour separate them, the outline at full-body scale less so. More styles, and more reach in the morphs, belong to the next iteration.
- **A pale strip under the bob's hem.** From behind, a few far-side locks still show a lighter inner face under the hem; most were put in shade in this iteration.
- **The bob's side strands end thin.** Seen from the front, the locks beside the jaw taper to narrow points and read as strings against the neck.
- **The elder's band is blunt at the temples.** Its front end stops in one rounded lock where a real receding line thins out.
- **Clip rows draw plain bands.** A file with embedded clips takes the game's scenery path, so the ring, comb teeth and hair outline show only in the character-path rows.
- **Not hair:** the under-chin step on the man, the nape notch on the child and the tone step low on the nape sit on the body's top neck ring and are left for the body stage.
