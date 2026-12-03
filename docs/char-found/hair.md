# Character foundation · modelled hair

Hair iteration 3 (2026-12-03), on the head of the [head stage](head.md). The baseline for this stage is the head-stage commit, which has no hair. Iteration 1 scored 69 of 100 and iteration 2 scored 79; what [iteration 2](#iteration-2) and [iteration 3](#iteration-3) changed is listed below.

[Hair sheet: back views, the clips' extreme frames, the character path, the far level and the styles](hair-sheet.png) ([manifest](hair-sheet.json)) · [Judging sheet, near](head-sheet.png) ([manifest](head-sheet.json)) · [Same sheet, far](head-sheet-far.png) ([manifest](head-sheet-far.json)) · [Lineup](lineup.png) · [Live blink and speech under the fringe](live-face.png) ([record](live-face.json)) · [Counts and checks](evidence/hair-session-3.json) ([iteration 2](evidence/hair-session-2.json), [iteration 1](evidence/hair-session-1.json))

## What the hair is

[hairstyle.py](../../living/tools/blender/found/hairstyle.py) builds the hair with numpy from the head's own lattice. [head.py](../../living/tools/blender/found/head.py) calls it for every identity shape of a head, so each morph's hair fits that morph's skull, ears and brows, and the differences are the hair's nine morph targets. It uses no outside mesh, no texture and no Blender step.

- **The skull** is read from the head's rings as a table of radii round the cranium's centre, and as a table of horizontal radii by height that also holds the ears. Hair on the head is placed by angle on the first. Hair that hangs is kept outside the second.
- **The hairline** is one closed curve round the head, set by heights at the forehead, the temples, the sideburn, over and behind the ear and the nape. A bare top is a second curve above which nothing grows.
- **The cap** is a shell from the crown to the hairline, 3 to 6 mm off the scalp. Its edges lie 0.5 mm off the scalp, so the hairline is the edge's own line. The bob continues it downward as a curtain behind its locks.
- **Locks** are closed, tapered volumes with a raised ridge, laid like shingles: each has a low edge under its neighbour and a high edge over the next. The fringe and the lower ring run down the skull's meridians from a parting, leave the head at the hairline and hang to the style's length. A fan of locks covers the crown from a whorl. On the tied-back style the fan is gathered at the knot.
- **Clumps:** the fringe and the lower ring are laid out as broad primary locks and narrow accents of unequal width and length (`FRINGE` per style, `LOWER`). A fringe lock's point sits to one side of it. Short hair's ends lie down on the head and thin out, and stop at the hairline over the ear.
- **Long hair** leaves the back of the head at its widest and falls from there. Each lock spreads across the back as it descends and lies on whatever of the body's back stands further out, which head.py measures by height and side for each identity shape. What hangs follows the head, the neck and the upper chest by height, like the tail.
- **A bare top:** the band round it is the smooth cap, flush with the scalp at its upper edge, and locks start half way down it and only where the band is tall. Thin hair takes no ring of light.
- **The tail** is a knot at the back of the head and a bundle of five locks from it. It hangs behind the body's back, which head.py measures from the body for each identity shape. Its vertices follow the head, the neck and the upper chest by height, so it stays on the back when the head turns up.
- **Shading:** the material is `M00_000_00_Hair_00_HAIR` with one colour. Locks on the head take their lighting from the head's one mass and a tail from its own line, so steps between locks draw no stripes of rim light. A lock's low edge is painted darker in the vertex colours (`LOW_SHADE`), which is the shade between locks. The second UV set carries a lock number and the ring mask for the game's hair lighting; the first carries strand coordinates for the ring's comb teeth.

## Styles and parameters

A style is a parameter of the generator (`--hair short|bob|tail|none`), not a file per person. A style fixes the topology; its numbers and the morphs' move the vertices only.

| Style | What it is | Near triangles | Far triangles |
|---|---|---:|---:|
| `short` | layered crop: clumped fringe, a lower ring whose ends lie on the head, crown fan | 4,380 | 1,232 |
| `spiky` | the crop with crown locks whose ridges and tips rise up and back as tufts; those toward the face lie low | 4,380 | 1,232 |
| `mop` | full and soft: fringe to the brows, sides and back over the ears to the ear lobe, ends turned in | 4,668 | 1,312 |
| `bob` | fuller crown and cheeks, fringe above the brows, sides and back to the jaw line, broad ends turned in | 4,668 | 1,312 |
| `tail` | combed back to a knot, parted fringe, two cheek strands, a full tail of five locks | 3,568 | 1,188 |
| `long` | parted fringe, sides to the chin, the back draped to the shoulder blades | 5,340 | 1,512 |

Without `--hair`, the mix picks: an elder gets `short`, a child `mop`, a man `spiky`, a woman `tail`, anyone else `bob`.

`HAIR_BASE` holds the numbers and `HAIR_MORPHS` what each identity morph adds:

| Number | Meaning | Morphs that move it |
|---|---|---|
| `hl`, `nape`, `sideburn` | the hairline's heights | man, child, elder |
| `vol`, `width` | cap thickness and lock height; lock width | woman +, man −, child +, elder − |
| `fringe` | the fringe's tips against the brows' top | woman and child lower, man higher |
| `reach` | length of what hangs | man −, child +, elder − |
| `recede`, `bald`, `tuft` | the hairline climbs; the top is bare down to a band; the band stands out over and behind the ears | elder 1.0 each |
| `sweep`, `spike` | the fringe's sideways drift; how far tips stand off, and how high a spiky crown stands | woman, man, child, elder |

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
living/tools/blender/found/lineup.sh living/game/assets/view/found/near docs/char-found/lineup.png
python3 living/tools/blender/found/live_face.py \
  living/game/assets/view/found/near/woman.glb docs/char-found/live-face.png --y 1.50
```

**The render lock.** The merge gate's render cases fail when sheet renders or Blender run beside them, so every step here that renders or regenerates takes the dev-box render lock shared, and a gate holds it exclusively ([render_lock.py](../../living/tools/blender/found/render_lock.py), the same semantics as `living/tools/render_shared.sh`). The lock is taken per step, so a waiting gate gets in between two steps:

- `mixes.sh`: each `body.py` (Blender), `head.py` and `hands.py` call.
- `head_sheet.py` and `hair_sheet.py`: each run of the game (`render`), and each `head.py` call for the hair sheet's style variants.
- `lineup.sh`: its run of the game; `lineup.py` again while it composes.
- `live_face.py`: each of its two runs of the game (`capture`).

A step that waits prints one line and appends the time, the step, the seconds and `pending` or `held` to `~/.local/state/fable-char/render-waits.log`; `python3 living/tools/blender/found/render_lock.py --total` adds them up. `python3 living/tools/blender/found/render_lock_selftest.py` checks the lock on a scratch path. Do not wrap one of these scripts in the lock from outside: an inner step would wait for a pending gate that is waiting for the outer holder.

[hair_sheet.py](../../living/tools/blender/found/hair_sheet.py) photographs the ten exports in the game, level orthographic. Its motion rows use the frame of each clip in which the head lies furthest back on the chest; [head_pitch.py](../../living/tools/blender/found/head_pitch.py) finds it. Its character-path rows open the files in the bind pose, where the game draws the hair with its own lighting, ring and outline. The clip rows draw hair as plain toon bands, because the game treats a file with embedded clips as scenery.

## Head fix carried in this commit

The brows' outer tails sank into the skin in some expressions and on the far lattice. The brows were seated on a smoothed depth of the lattice, which falls behind the lattice's triangles round the temple. They are now seated on the triangles themselves where those stand in front (`facets` in head.py), with the tail 0.6 mm off the skin.

## Iteration 2

Against the critic's notes on iteration 1:

- **Repetition and cut planes:** fringes and hems are clumps of unequal width and length; the bob's ends are broad with short points; short hair has no shelf, because its ends lie on the head and follow the ear and the nape, its outer fringe locks are flat temple tufts and its sideburn is a narrow strip before the ear; the crown fan's shade fades toward its tips, which end over other locks.
- **The elder's band:** flush at its upper edge, no ledge and no ring of light, thinning toward the temple; the same edge softens the thinning variant's bare patch.
- **Silhouettes:** the man wears `spiky`, the child `mop`; the bob has more crown and cheek volume; `long` is a sixth style.
- **The tail:** wider and thicker locks and a bigger knot; its weights fall off from the knot's height down the neck to the chest instead of from under the ear; hair combed back stops short of the ear's top; the cheek strands are wider with a later point.
- **Fringe height:** the man's and the woman's fringes end 1 to 2 mm higher.

## Iteration 3

Against the critic's notes on iteration 2:

- **The spiky crown:** a standing lock raises its ridge and its tip, up and back, while its edges stay on the head, so it is a tuft with a blended root and shows no under side. Locks that run toward the face lie low; those to the sides and the back stand.
- **The short hem:** each lock's end runs with the hairline instead of level, and the hairline arcs over the ear.
- **The parting:** a parted fringe keeps its roots at the parting and sweeps only as it falls, with the points of the locks beside the parting under their outer edges, so the forehead shows an inverted V and no level bar. The steps between locks combed back to the knot are lower.
- **The bob's inner faces:** what hangs at the sides and back is dark inside and lit from its own surface, so no pale faces show beside the cheek or under the hem. Under a fringe one looks up at lit hair, not a dark edge.
- **The elder:** the band stands out in tufts over and behind the ears (`tuft`), runs forward to a point at the temple, and carries strands in its vertex colours where the cap shows.
- **Fringe height:** the mop's and the bob's fringes end 2 mm higher.
- **The sheet's variants** no longer show `long`.

## Known gaps

- **The tail and long hair do not swing.** They follow the head, neck and upper chest by height and have no bones of their own.
- **Long hair is one layer.** It reads as a mass from behind and thin from the side, a few locks still step where they leave the head behind the ear, and its dark inner side shows beside the neck from the front. No mix wears it by default.
- **Clip rows draw plain bands.** A file with embedded clips takes the game's scenery path, so the ring, comb teeth and hair outline show only in the character-path rows.
- **Not hair:** the under-chin step on the man, the nape notch on the child and the tone step low on the nape sit on the body's top neck ring and are left for the body stage.
