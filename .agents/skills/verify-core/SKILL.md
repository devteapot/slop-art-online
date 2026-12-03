---
name: verify-core
description: "Verify the living core authority's rules and its scheduled 60 Hz loop with offline Cargo checks and scripted scenes on verify-core-* scratch databases. Use when changing the tick, behavior graphs, deliberate acts, steering and movement, Rhai skills and specs, or a world law of any family: sight, senses and perception, speech, pools and breath, fights and combat, needs and the body, life and life stages, goods and recipes, wildlife and remains, attention and first sights, town life, a world's day, records and dealings. Also the viewer's display sync. features/README.md maps each law and feature to its scene."
---

# Verify the core rules and loop

Read the [`verify` entry point](../verify/SKILL.md) first. It owns launch, doctor, identities, the observer, cleanup and evidence. This skill adds core checks. It never starts a mind service or calls a model.

Run commands from the repository root. Use a new run name for every attempt. Scripts reject names outside `core-*`; their databases must be `verify-core-*`. Preserve failed evidence and clean up failed attempts too.

Preconditions: `python3 .agents/skills/verify/scripts/verify.py launch --run "$R"` starts the local SpacetimeDB container if it is down. Use only the local service.

## Launch and doctor

```bash
V=.agents/skills/verify/scripts/verify.py
C=.agents/skills/verify-core/scripts
R=core-$(date +%Y%m%d-%H%M%S)
E=.local/living/verify/$R
mkdir -p "$E"
python3 "$V" launch --run "$R" > "$E/launch.txt" 2>&1
python3 "$V" doctor --run "$R" > "$E/doctor.txt" 2>&1
```

`scenes.py`, `town.py` and the other drivers call the authority directly, so they do not renew the harness's 10-minute lease (verify SKILL.md, "Launch"). For a batch of scenes or the town run, launch with `VERIFY_LEASE_SECONDS=2700`. Otherwise the world is paused partway and later scenes fail on a frozen world (a `sleeper` timeout, morning checks at 0).

Stop driving if launch or doctor fails. Run cleanup and retain the error. The scenes use the in-container admin CLI. Do not mix a remote `LIVING_STDB_URL` with `stdb -s local`.

When registering a scene in `scenes.py`, add a nightly entry with its seed and area, add a scene-gate case that drives it, or record an exclusion with its reason in `living/tools/nightly_suite.py`. Run `python3 living/tools/nightly_suite.py plan --repo .` before pushing. See [the nightly suite](../../../docs/TOOLING.md#the-nightly-suite).

## Drive the baseline

```bash
python3 "$C/cargo_checks.py" --run "$R"
python3 "$C/scenes.py" tick --run "$R" > "$E/tick.txt" 2>&1
python3 "$C/scenes.py" needs --run "$R" > "$E/needs.txt" 2>&1
python3 "$C/scenes.py" alarms --run "$R" > "$E/alarms.txt" 2>&1
# A sleeper thinks only on what wakes it; other requests wait in `slumber` (features/needs.md, about 4 min).
python3 "$C/scenes.py" sleeper --run "$R" > "$E/sleeper.txt" 2>&1
python3 "$C/scenes.py" food --run "$R" > "$E/food.txt" 2>&1
python3 "$C/scenes.py" refusal --run "$R" > "$E/refusal.txt" 2>&1
python3 "$C/scenes.py" teach --run "$R" > "$E/teach.txt" 2>&1
python3 "$C/scenes.py" seize --run "$R" > "$E/seize.txt" 2>&1
python3 "$C/scenes.py" sight --run "$R" > "$E/sight.txt" 2>&1
python3 "$C/scenes.py" senses --run "$R" > "$E/senses.txt" 2>&1
python3 "$C/scenes.py" doing --run "$R" > "$E/doing.txt" 2>&1
# What someone is visibly doing: the `doing` condition and the scene's `visibly`, by sight, field
# and far label (features/doing.md, about 2 min).
python3 "$C/scenes.py" doing_seen --run "$R" > "$E/doing_seen.txt" 2>&1
# `threatened` from what one perceives under perceived_threat_on: an unseen attacker gives none, the condition and the weight, off as a control (features/perceived-threat.md, about 4 min).
python3 "$C/scenes.py" perceived_threat --run "$R" > "$E/perceived_threat.txt" 2>&1
# A store's contents known only as seen inside it under perceived_holds_on: the leak off, unseen contents unknown on, a look beside it, an unseen refill not known (features/perceived-holds.md, about 4 min).
python3 "$C/scenes.py" perceived_holds --run "$R" > "$E/perceived_holds.txt" 2>&1
# A commotion only as perceived under perceived_commotion_on: a fight behind a wall draws no one on, through it off (features/perceived-commotion.md, about 3 min).
python3 "$C/scenes.py" perceived_commotion --run "$R" > "$E/perceived_commotion.txt" 2>&1
# A continuous activity's row held to its renewal: no blink of doing nothing between two rests, the pacing unchanged, a real change still at once, the renew_in_place law (features/doing.md, about 2 min).
python3 "$C/scenes.py" doing_renew --run "$R" > "$E/doing_renew.txt" 2>&1
# Committed moves end early only by a wall or death (features/combat.md, about 30 s).
python3 "$C/scenes.py" committed --run "$R" > "$E/committed.txt" 2>&1
# A mind's act and the act in progress, mind_act_replaces off and on (features/acts.md#mind-acts-replace, about 1 min).
python3 "$C/scenes.py" act_replace --run "$R" > "$E/act_replace.txt" 2>&1
# A replacing act checked first, its input cost, turning back on the replace path, the same act continuing; each law off as a control (features/acts.md#act-replacement-gaps, about 1 min).
python3 "$C/scenes.py" act_gaps --run "$R" > "$E/act_gaps.txt" 2>&1
# Truthful refusals: why a target did not resolve, not-acts named, each beside a control (features/acts.md#truthful-refusals, about 1.5 min).
python3 "$C/scenes.py" truthful_refusals --run "$R" > "$E/truthful_refusals.txt" 2>&1
# `can` from what one perceives under perceived_can_on: hidden holdings not revealed, an unseen yield not known, off as a control (features/perceived-can.md, about 3 min).
python3 "$C/scenes.py" perceived_can --run "$R" > "$E/perceived_can.txt" 2>&1
# A dodge over before the blow came, and a cooldown's refusals told once (features/combat.md, about 20 s).
# The fast lane's triggers: the repeat at the law's N, never told; unseen moves not counted (features/fast.md, about 2 min).
python3 "$C/scenes.py" seen_again --run "$R" > "$E/seen_again.txt" 2>&1
python3 "$C/scenes.py" dodge_told --run "$R" > "$E/dodge_told.txt" 2>&1
# Heed for AI characters (the heed_on law, off as shipped): individuals, the counted anonymous throng, forced contact, beside the law off (features/heed.md, about 2.5 min).
python3 "$C/scenes.py" heed --run "$R" > "$E/heed.txt" 2>&1
# First sights in a crowd: everyone in sight is told, several in one line (features/sight.md, about 30 s).
python3 "$C/scenes.py" crowd_sight --run "$R" > "$E/crowd_sight.txt" 2>&1
# A graph's "stranger" under the stranger_by_name law, off and on (features/graphs.md, about 30 s).
python3 "$C/scenes.py" stranger_filter --run "$R" > "$E/stranger_filter.txt" 2>&1
# Whom one fights: what was said (mind_fight), then a relation that decides, then the community's stance (features/graphs.md, about 1.5 min).
python3 "$C/scenes.py" relation_fight --run "$R" > "$E/relation_fight.txt" 2>&1
# Attention cues under the cues_on law: once per thing, the cooldown and the gap, never a far figure, nothing off (features/cues.md, about 1.5 min).
python3 "$C/scenes.py" cues --run "$R" > "$E/cues.txt" 2>&1
# First sights that ask for a thought under first_sight_thinks: refused then owed, the gap, never far or named, sleepers, with a cue (features/first-sight.md, about 4 min).
python3 "$C/scenes.py" first_sight --run "$R" > "$E/first_sight.txt" 2>&1
# Battle scale: familiarity never forgets what is in view, novelty once a second, bystanders'
# wakes coalesced by witness_wake_ms, onlookers' fight lines folded by witness_fold_ms
# (features/battle.md, about 9 min together).
python3 "$C/scenes.py" familiar_dense --run "$R" > "$E/familiar_dense.txt" 2>&1
# Familiarity under the familiar_limit and familiar_regard laws (familiar-cap): strangers forgotten first, the known never, the dead with their remains (features/battle.md, about 5 min); a body's sex_seen rows go with the remains (about 3 min).
python3 "$C/scenes.py" familiar_regard --run "$R" > "$E/familiar_regard.txt" 2>&1
python3 "$C/scenes.py" sex_seen_bound --run "$R" > "$E/sex_seen_bound.txt" 2>&1
python3 "$C/scenes.py" notice_rate --run "$R" > "$E/notice_rate.txt" 2>&1
python3 "$C/scenes.py" witness_wake --run "$R" > "$E/witness_wake.txt" 2>&1
python3 "$C/scenes.py" witness_fold --run "$R" > "$E/witness_fold.txt" 2>&1
# The fighters' cheaper paths change nothing: each compared with the old way (features/battle.md, about 5 min together).
python3 "$C/scenes.py" cheap_check_ctx --run "$R" > "$E/cheap_check_ctx.txt" 2>&1
python3 "$C/scenes.py" cheap_alarms --run "$R" > "$E/cheap_alarms.txt" 2>&1
python3 "$C/scenes.py" cheap_warmth --run "$R" > "$E/cheap_warmth.txt" 2>&1
# Two builds compared tick by tick on one Cullet battle (docs/COMBAT_PHASE.md "Step 3 results",
# features/battle.md): an exact change passes with every tick's table hashes and every row at the
# stop identical. Its own private server and a template volume; about 8 minutes a run:
#   python3 living/tools/det_compare.py prepare --container <own> --url http://127.0.0.1:<port> \
#     --volume <own volume> --wasm-dir <its /wasm dir> --template <own>-dett --meta <dir>/template.json \
#     --base base-cullet.wasm --ticks 3600
#   python3 living/tools/det_compare.py run --wasm-dir <its /wasm dir> --template <own>-dett \
#     --meta <dir>/template.json --base base-cullet.wasm --candidate new-cullet.wasm --ports P1,P2 --out <dir>
# The body's statuses by their parts equal the whole law over every status, and off ask it whole
# (features/battle.md, about 2.5 min). It moves the world to its night: run it on its own world, or last.
python3 "$C/scenes.py" status_parts --run "$R" > "$E/status_parts.txt" 2>&1
# The lazy scene gives the whole scene's answers, all round and by facing; off, the old path (features/battle.md, about 2.5 min).
python3 "$C/scenes.py" scene_lazy --run "$R" > "$E/scene_lazy.txt" 2>&1
# The chronicle's repeat check read newest first, and noticing read in place, give the full reads' answers; off, the old paths (features/battle.md, about 2 min each).
python3 "$C/scenes.py" chronicle_recent --run "$R" > "$E/chronicle_recent.txt" 2>&1
python3 "$C/scenes.py" notice_inplace --run "$R" > "$E/notice_inplace.txt" 2>&1
# A look checks only what is new since the last; everything passed over is familiar (features/battle.md, about 2 min).
python3 "$C/scenes.py" notice_delta --run "$R" > "$E/notice_delta.txt" 2>&1
# Use a fresh run for the field fixture.
python3 "$C/scenes.py" seen_remains --run "$R" > "$E/seen_remains.txt" 2>&1
# On a Cullet run (--seed cullet): counted remains under the shipped cover and gaze laws, by day (waits for daylight).
python3 "$C/scenes.py" seen_remains_gaze --run "$R" > "$E/seen_remains_gaze.txt" 2>&1
# A mind's line waits when another spoke to its listener first, under heard_first_rethinks (features/speech.md, about 1.5 min).
python3 "$C/scenes.py" heard_first --run "$R" > "$E/heard_first.txt" 2>&1
# The shared answers equal fresh ones (regard_cache_check; features/cues.md#shared-answers, about 4 min;
# on an island run it also drives the told lines of `outcomes`).
python3 "$C/scenes.py" regard_check --run "$R" > "$E/regard_check.txt" 2>&1
# A player's rows kept across sweeps under a law that reads distance, each equal to a fresh projection
# (regard_cache_check; features/sight.md, about 1.5 min). Only on a run launched with --seed cullet.
python3 "$C/scenes.py" sweep_kept --run "$R" > "$E/sweep_kept.txt" 2>&1
# Nothing kept in module memory outlives a rolled-back transaction (the memory_test law: failing
# ticks, a panicking tick, place_at, kill and join failing after their writes), and an introduction
# outside the tick reaches the kept rows through committed data (features/sight.md, about 1 min each;
# --seed cullet).
python3 "$C/scenes.py" sweep_rollback --run "$R" > "$E/sweep_rollback.txt" 2>&1
python3 "$C/scenes.py" sweep_marks --run "$R" > "$E/sweep_marks.txt" 2>&1
python3 "$C/scenes.py" moves --run "$R" > "$E/moves.txt" 2>&1
# A flight out of inside corners by open ground, from a threat standing and one walking after it, never cornered (features/steering.md#flight, about 3 min).
python3 "$C/scenes.py" flee_wall --run "$R" > "$E/flee_wall.txt" 2>&1
# Nothing followed out of sight: a pursuit to the last-seen place, a flight from it (features/steering.md#out-of-sight-last-seen-places, about 1.5 min).
python3 "$C/scenes.py" pursue_last_seen --run "$R" > "$E/pursue_last_seen.txt" 2>&1
# Known ground marked by every character, and walks planned over it under nav_belief (features/steering.md#known-ground-and-walking-over-belief, about 4 min together).
python3 "$C/scenes.py" known_ground --run "$R" > "$E/known_ground.txt" 2>&1
python3 "$C/scenes.py" nav_belief --run "$R" > "$E/nav_belief.txt" 2>&1
# Breath, tiredness and focus (features/breath.md, about 2 min; it changes and restores world laws).
python3 "$C/scenes.py" stamina --run "$R" > "$E/stamina.txt" 2>&1
# Fight length and the wolf chase (features/breath.md, about 20 min; set run_share or wolf_run
# with set_world_law first to measure another pairing; PURSUERS=wolf,person adds a person pursuer).
python3 "$C/scenes.py" fights --run "$R" > "$E/fights.txt" 2>&1
python3 "$C/scenes.py" chase --run "$R" > "$E/chase.txt" 2>&1
python3 "$C/scenes.py" death-names --run "$R" > "$E/death-names.txt" 2>&1
# Movement intents: band, close in, circle, back off, follow, out of sight, refusals (features/steering.md, about 3 min), and their cost on the tick.
python3 "$C/scenes.py" intents --run "$R" > "$E/intents.txt" 2>&1
python3 "$C/scenes.py" intents_cost --run "$R" > "$E/intents_cost.txt" 2>&1
# Another's health in fight reports and health_of: the band, exact only while appraised (features/combat.md).
python3 "$C/scenes.py" health_seen --run "$R" > "$E/health_seen.txt" 2>&1
# Sight that depends on facing, switched by set_world_law (features/fov.md, about 3 min).
python3 "$C/scenes.py" fov --run "$R" > "$E/fov.txt" 2>&1
# A sound out of sight under perceived_sound_on: only its compass way and band, as a player hears it; off, exactly where it is (features/perceived-sound.md, about 2 min).
python3 "$C/scenes.py" perceived_sound --run "$R" > "$E/perceived_sound.txt" 2>&1
# Facts no player has a view of under perceived_private_on: no "you alone know how to" from a scan of everyone's know-how; off, the feeling (features/perceived-private.md, about 3 min).
python3 "$C/scenes.py" perceived_private --run "$R" > "$E/perceived_private.txt" 2>&1
python3 "$C/scenes.py" say --run "$R" > "$E/say.txt" 2>&1
# A goto to a kind of ground arrives standing on it: goto then clear or plant, graph, mind plan and
# player (features/steering.md#a-goto-to-a-kind-of-ground, about 3 min; spawns 32 people).
python3 "$C/scenes.py" ground_goto --run "$R" > "$E/ground_goto.txt" 2>&1
# Admin placement on free walkable tiles (features/steering.md#admin-placement); last: its bodies stay.
python3 "$C/scenes.py" placement --run "$R" > "$E/placement.txt" 2>&1
# The doing condition's cost in a 100-fighter battle (features/doing.md; a measurement, about
# 2 min; its fighters stay on the world, so it runs last).
python3 "$C/scenes.py" doing_cost --run "$R" > "$E/doing_cost.txt" 2>&1
python3 "$V" cleanup --run "$R" > "$E/cleanup.txt" 2>&1

# Speech (features/speech.md): each scene on its own launched run (they spawn people named
# Walker1..4, and a second spawn would repeat the names).
for S in regress ways channels crowd; do
  P=$R-$S; mkdir -p ".local/living/verify/$P"
  python3 "$V" launch --run "$P" > ".local/living/verify/$P/launch.txt" 2>&1
  python3 "$C/speech.py" $S --run "$P" > ".local/living/verify/$P/speech-$S.txt" 2>&1
  python3 "$V" cleanup --run "$P" > ".local/living/verify/$P/cleanup.txt" 2>&1
done
# The regression proof: `regress --baseline` (and `crowd --baseline`) from a worktree at the
# base commit, then `speech.py diff <base-run> $R-regress`.

# The starter combat skills under graphs use the island seed (its newcomer kit, pack and
# skill cards); see features/combat.md.
K=$R-skirmish
mkdir -p ".local/living/verify/$K"
python3 "$V" launch --run "$K" --seed island > ".local/living/verify/$K/launch.txt" 2>&1
python3 "$C/scenes.py" skirmish --run "$K" > ".local/living/verify/$K/skirmish.txt" 2>&1
# A blow's or a missile's outcome told to its maker, and the force_outcomes switch (about 1 min).
python3 "$C/scenes.py" outcomes --run "$K" > ".local/living/verify/$K/outcomes.txt" 2>&1
# The drop scene over low tiles (9: a cart, an open stall, a well, a building's overhang: open at eye height) on the same island world.
python3 "$C/scenes.py" low --run "$K" > ".local/living/verify/$K/low.txt" 2>&1
python3 "$V" cleanup --run "$K" > ".local/living/verify/$K/cleanup.txt" 2>&1

# The battle fixture `spawn_battle_sides` on Cullet's plaza (features/battle.md, "The sides
# battle fixture"; about 70 s after the launch): 60 fighters in 2 sides, each side mixing block
# and dodge (within one), fall within 30 s, no use at a resident or the fighter's own side, no
# resident dies in 60 s. The scene gate runs it
# when a merge touches SIDES_BATTLE_PATHS.
B=$R-sides
mkdir -p ".local/living/verify/$B"
python3 "$V" launch --run "$B" --seed cullet > ".local/living/verify/$B/launch.txt" 2>&1
python3 "$C/scenes.py" sides_battle --run "$B" > ".local/living/verify/$B/sides_battle.txt" 2>&1
# Then, paused on the same world, the fixed-layout fixture `spawn_battle_sides_layout` (about
# 20 s): deal 1 mirrors deal 0 place by place, the same seed gives the same places.
python3 "$C/scenes.py" sides_layout --run "$B" > ".local/living/verify/$B/sides_layout.txt" 2>&1
python3 "$V" cleanup --run "$B" > ".local/living/verify/$B/cleanup.txt" 2>&1

# Drops between ground levels hide nothing and block the foot (features/sight.md, about 1 min)
# on a planned settlement's land.
P=$R-drop
mkdir -p ".local/living/verify/$P"
python3 "$V" launch --run "$P" --seed plan-test > ".local/living/verify/$P/launch.txt" 2>&1
python3 "$C/scenes.py" drop --run "$P" > ".local/living/verify/$P/drop.txt" 2>&1
# Whose a thing is and what places are called (features/sight.md#owners): the public land row
# without names, land_plan with them; a newcomer told "house", the owner's community its name.
python3 "$C/scenes.py" owners --run "$P" > ".local/living/verify/$P/owners.txt" 2>&1
python3 "$V" cleanup --run "$P" > ".local/living/verify/$P/cleanup.txt" 2>&1

# Dealings on the world's records on an island world (about 3 min): agreements, demands, regard
# (features/dealings.md, docs/WORLD_RULES.md).
D=$R-dealings
mkdir -p ".local/living/verify/$D"
python3 "$V" launch --run "$D" --seed island > ".local/living/verify/$D/launch.txt" 2>&1
python3 "$C/scenes.py" dealings --run "$D" > ".local/living/verify/$D/dealings.txt" 2>&1
python3 "$V" cleanup --run "$D" > ".local/living/verify/$D/cleanup.txt" 2>&1

# Answers by id (about 1 min, any seed): accept/decline naming a trade offer or a proposal,
# bond offer decline and withdraw ("bond": id, unnamed, graph "suitor"), refusals, maker/receiver
# told and decline witnessed, the unnamed order (features/dealings.md).
A=$R-answers
mkdir -p ".local/living/verify/$A"
python3 "$V" launch --run "$A" > ".local/living/verify/$A/launch.txt" 2>&1
python3 "$C/scenes.py" answers --run "$A" > ".local/living/verify/$A/answers.txt" 2>&1
python3 "$C/scenes.py" bond_decline --run "$A" > ".local/living/verify/$A/bond_decline.txt" 2>&1
python3 "$V" cleanup --run "$A" > ".local/living/verify/$A/cleanup.txt" 2>&1

# Town life on an island world: the daily rhythm by the world's own hours (about 14 min),
# rain, a wolf in town, gestures and making way (features/town.md, docs/TOWN_LIFE.md).
T=$R-town
mkdir -p ".local/living/verify/$T"
python3 "$V" launch --run "$T" --seed island > ".local/living/verify/$T/launch.txt" 2>&1
python3 "$C/town.py" --run "$T" > ".local/living/verify/$T/town.txt" 2>&1
python3 "$V" cleanup --run "$T" > ".local/living/verify/$T/cleanup.txt" 2>&1

# Rhythms at any hour and Cullet's trades (about 17 min): a night stoker rising at 14:00 and
# working the night, the day watch feeding the furnace and making glass, a baker's second sleep,
# Cullet's life stages, five trades at the places of the plan's open lots in their hours, and
# two households cooking at their own hearth and using their own store inside the house (hearth-1)
# (features/town.md, features/laws.md, docs/SEEDED_LIVES.md, docs/CULLET_LAYOUT.md pass 2).
Y=$R-rhythm
mkdir -p ".local/living/verify/$Y"
python3 "$C/rhythm.py" seed --run "$Y" > ".local/living/verify/$Y/seed.txt" 2>&1
python3 "$V" launch --run "$Y" --seed "$PWD/.local/living/verify/$Y/cullet-rhythm" > ".local/living/verify/$Y/launch.txt" 2>&1
python3 "$C/rhythm.py" drive --run "$Y" > ".local/living/verify/$Y/rhythm.txt" 2>&1
python3 "$V" cleanup --run "$Y" > ".local/living/verify/$Y/cleanup.txt" 2>&1

# Seeded lives on an island world (about 25 min): placement, routes, the road, ties
# (features/lives.md, docs/SEEDED_LIVES.md).
L=$R-lives
mkdir -p ".local/living/verify/$L"
python3 "$V" launch --run "$L" --seed island > ".local/living/verify/$L/launch.txt" 2>&1
python3 "$C/lives.py" --run "$L" --minutes 24 > ".local/living/verify/$L/lives.txt" 2>&1
python3 "$V" cleanup --run "$L" > ".local/living/verify/$L/cleanup.txt" 2>&1

# Value-only law changes (about 3 min): the `law_override` row, law revision and audit, the script
# kept, refusals rolled back, a client's first result, and the reducer's time (features/law-override.md,
# docs/LAW_OVERRIDE.md). Needs the verify-client probe built (its SKILL.md).
W=client-law-$(date +%H%M%S)   # a client-* name: its first-result checks drive verify-client's drive.py
mkdir -p ".local/living/verify/$W"
python3 "$V" launch --run "$W" --seed island > ".local/living/verify/$W/launch.txt" 2>&1
python3 "$C/law_override.py" checks --run "$W" > ".local/living/verify/$W/law-checks.txt" 2>&1
python3 "$C/law_override.py" time --run "$W" > ".local/living/verify/$W/law-time.txt" 2>&1
python3 "$V" cleanup --run "$W" > ".local/living/verify/$W/cleanup.txt" 2>&1
# A cover switch-on timed on a fresh island (the tick's longest standstill, cover_step's longest,
# the wall time to cover_law on, then a brush edit; features/law-override.md, docs/COVER_SIGHT.md).
W2=$R-switch
mkdir -p ".local/living/verify/$W2"
python3 "$V" launch --run "$W2" --seed island > ".local/living/verify/$W2/launch.txt" 2>&1
python3 "$C/law_override.py" switch --run "$W2" > ".local/living/verify/$W2/switch.txt" 2>&1
python3 "$V" cleanup --run "$W2" > ".local/living/verify/$W2/cleanup.txt" 2>&1

# Goods, fires that eat fuel and recipes over Cullet's goods (about 11 min), and a seeded
# fishing ground's shared stock (features/goods.md, docs/WORLD_RULES.md).
G=$R-goods
mkdir -p ".local/living/verify/$G"
python3 "$V" launch --run "$G" --seed "$PWD/$C/goods" > ".local/living/verify/$G/launch.txt" 2>&1
python3 "$C/scenes.py" goods --run "$G" > ".local/living/verify/$G/goods.txt" 2>&1
python3 "$C/scenes.py" stock --run "$G" > ".local/living/verify/$G/stock.txt" 2>&1
# Crafting, cooking and smoking as recipes, by acts and by an old graph (features/goods.md).
python3 "$C/scenes.py" making --run "$G" > ".local/living/verify/$G/making.txt" 2>&1
# A hearth built from stone and clay, and a recipe that needs a tool held (goods-3).
python3 "$C/scenes.py" workplace --run "$G" > ".local/living/verify/$G/workplace.txt" 2>&1
python3 "$V" cleanup --run "$G" > ".local/living/verify/$G/cleanup.txt" 2>&1

# A world's own day and laws (about 30 min; it waits for the world's own night):
# day_minutes, the laws overlay, rates per game hour, sight, names, lamplight
# (features/laws.md, docs/CULLET_RULES.md).
W=$R-laws
mkdir -p ".local/living/verify/$W"
python3 "$V" launch --run "$W" --seed cullet-laws > ".local/living/verify/$W/launch.txt" 2>&1
python3 "$C/scenes.py" laws --run "$W" > ".local/living/verify/$W/laws.txt" 2>&1
python3 "$V" cleanup --run "$W" > ".local/living/verify/$W/cleanup.txt" 2>&1

# Spoiling and regrowth in game time on a world's own day (features/laws.md#decay; a whole
# Cullet game day is 48 real minutes, `--game-hours 2` about 5 minutes): raw fish carried and
# stored, an emptied greens bed regrowing, both at the laws' per-hour numbers in real time.
Y=$R-decay
mkdir -p ".local/living/verify/$Y"
python3 "$V" launch --run "$Y" --seed cullet-laws > ".local/living/verify/$Y/launch.txt" 2>&1
python3 "$C/scenes.py" decay --run "$Y" > ".local/living/verify/$Y/decay.txt" 2>&1
python3 "$V" cleanup --run "$Y" > ".local/living/verify/$Y/cleanup.txt" 2>&1

# Regrowth by season (features/laws.md#winter; about 14 min, it waits for the world's own
# winter): Cullet's laws on a 4-minute day and 4-day year; a fishing spot regrows at its winter
# share, a root plot rests.
Y=$R-winter
mkdir -p ".local/living/verify/$Y"
python3 "$V" launch --run "$Y" --seed "$PWD/$C/winter" > ".local/living/verify/$Y/launch.txt" 2>&1
python3 "$C/scenes.py" winter --run "$Y" > ".local/living/verify/$Y/winter.txt" 2>&1
python3 "$V" cleanup --run "$Y" > ".local/living/verify/$Y/cleanup.txt" 2>&1

# Infant assertions use their own small, long-lived family fixture.
I=$R-infant
IE=.local/living/verify/$I
mkdir -p "$IE"
python3 "$V" launch --run "$I" --seed "$PWD/$C/infant" \
  --target-dir "$PWD/living/target/verify-infant" > "$IE/launch.txt" 2>&1
python3 "$V" doctor --run "$I" > "$IE/doctor.txt" 2>&1
python3 "$C/scenes.py" infant --run "$I" > "$IE/infant.txt" 2>&1
python3 "$V" cleanup --run "$I" > "$IE/cleanup.txt" 2>&1
```

Record each exit status. Unexpected failures exit 1. Run the remaining independent checks, then report the failure. `seize` checks refusal from an unyielded healthy person, seizure from a yielded healthy person, exact transfer, witnesses, and that blows on someone who yielded land and kill. If the yielded seizure fails, it still drives the badly-hurt path and exits 1. A check marked known (`XFAIL`/`XPASS`) exits 1 when it starts passing, so the stale expectation gets reviewed.

`infant` is part of this baseline. Its fixture keeps ordinary lifespans, a 12-minute day and production species/rules. Its hunger waits divide by the rules' `person_pace` (0.3 since iter-11), so the night wait can take up to about 2 hours (2100 s / pace) and the scene about 2 hours in all; before iter-11 allow about 30 minutes: the first night arrives before hunger suppresses healing, so the scene waits for the second real night. It compares shelter warmth, the parent's perceived infant `looks`, anchored HP rates and actual health loss. Then a cloak and a bounded berry meal reset the cry episode; the scene waits until hunger returns above 55 and holds it as the sole cause for a 250-second window. One parent answers scripted requests; the other stays pending. At 60 seconds the answered parent receives an unrelated one-shot `think` request through the existing admin graph setup, then returns to rest. `infant-unrelated-pending.json` saves that row before the reminder. The scene checks that the due cry merges into the same request and preserves its unrelated reason. It also checks parent-only prompts, pending cry suppression, 120-second reminders, witness experiences and one nearest caring adult after the parents leave hearing. No mind service runs.

`infant-prompt-rate.json` records created and merged requests per infant per authority minute, including the initial request. `infant-prompt-events.jsonl` retains each cry prompt stamp and its request row. The changed authority supplies `infant_cry.prompted`; the baseline matches cry `experience.at_ms` to an eligible request spanning that timestamp. Raw request snapshots go to `infant-request-observations.jsonl`. Dawn and reflection updates are retained there and excluded from the cry count. Polling runs roughly once per second, with CLI overhead; it measures this bounded scene, not model calls or a general workload rate. `--resume-infant` reruns cry checks from the retained `infant-cast.json` thermal checkpoint after a harness failure. Preserve the failed results, events and observations in a separate attempt directory, run doctor again, then resume on the same owned database. The scene resets the cry episode through food and waits for hunger to return. `--baseline` runs the same scene on the pre-change authority, retaining physical assertions and measurements while omitting the new appearance and routing/cadence assertions.

`cargo_checks.py` saves separate transcripts for these commands:

```bash
cargo test --manifest-path living/Cargo.toml -p living-rules
cargo test --manifest-path living/Cargo.toml -p living-authority --lib
cargo test --manifest-path living/Cargo.toml -p living-mind
cargo test --manifest-path living/Cargo.toml -p living-viewer sync::tests
```

The authority tests run on the host despite its WASM `cdylib` target and include infant cry routing and cadence. Rules includes infant appearance versus cold damage checks and one ignored reference printer. The mind's five ignored Neo4j tests stay skipped. Do not add `--ignored`. `just living-check` builds the authority WASM, the mind, and the native and WASM viewer targets, and runs the rules tests (`rules-tests`), the game client's tests (`game-tests`) and, since check-authority-tests, the authority's whole lib suite in release (`authority-tests`, which replaced the `seed-laws` and `frame-tests` steps). A test in `AUTHORITY_TEST_XFAIL` in `living/tools/check.py` is known red on main with an owner and a date: the check skips it in the suite, runs it alone and passes only while it still fails, and names it on every run; the `cargo test` above still fails on it until it is fixed. The list is empty since 2026-11-21; `look::tests::the_island_wears_the_pool` was on it from 2026-11-20 until `island-looks`. It skips a step that already passed on this machine on identical inputs (docs/TOOLING.md); `just living-check-full` runs every step, and `LIVING_CHECK_SERIAL=1` shows cargo's output and the test counts on the terminal. The commands above also run authority, mind and viewer sync tests. Viewer coverage is limited to `living/viewer/src/sync.rs`; no other viewer code is verified here.

## Drive the existing mechanics and steering scripts

These drivers publish and delete their own worlds. Run them after the baseline launch builds the default `living_authority.wasm`. The recorder uses their existing `LIVING_STDB` hook to retain calls and SQL. It also records ownership in `state.json` for shared cleanup after a driver crashes.

```bash
M=$R-mechanics
S=$R-steering
mkdir -p ".local/living/verify/$M" ".local/living/verify/$S"
CORE_VERIFY_RUN="$M" LIVING_STDB="$PWD/$C/record_stdb.py" \
  python3 living/tools/verify_mechanics.py --db "verify-$M" \
  --out ".local/living/verify/$M/mechanics.json" \
  > ".local/living/verify/$M/mechanics.txt" 2>&1
python3 "$V" cleanup --run "$M"
CORE_VERIFY_RUN="$S" LIVING_STDB="$PWD/$C/record_stdb.py" \
  python3 living/tools/verify_steering.py --db "verify-$S" \
  > ".local/living/verify/$S/steering.txt" 2>&1
python3 "$V" cleanup --run "$S"
```

Expect 23 mechanics checks and five steering checks. Inspect every result and keep failures even when another fresh world passes. The driver has a recorded mechanics flake. Use the recognition and investigation steps in [mechanics.md](features/mechanics.md), and retain every failing result. Do not convert these intermittent failures into XFAIL or discard them after a passing retry. `docs/LIVING_CORE.md:425` retains the historical 14-check count.

## Drive life and wildlife

Use fresh `stage1-acts` worlds. The seed has eight people including an infant, 16 deer, three wolves, `year_days: 4` and `life_pace: 0.0714`. The day remains 12 real minutes. `lab-lifecycle` also compresses lives but does not explicitly list an infant. Gestation uses species life fractions, not `laws.gestation_days`.

```bash
L=$R-life
mkdir -p ".local/living/verify/$L"
python3 "$V" launch --run "$L" --seed stage1-acts > ".local/living/verify/$L/launch.txt" 2>&1
python3 "$V" doctor --run "$L" > ".local/living/verify/$L/doctor.txt" 2>&1
python3 "$C/scenes.py" lifecycle --run "$L" > ".local/living/verify/$L/lifecycle.txt" 2>&1
python3 "$V" cleanup --run "$L"

# The laws of starting a family and of the longing for a child (about 2 min, longer if it
# must wait for day): conceive_roof, conceive_food, longing_after_min, longing_food.
F=$R-family-laws
mkdir -p ".local/living/verify/$F"
python3 "$V" launch --run "$F" --seed stage1-acts > ".local/living/verify/$F/launch.txt" 2>&1
python3 "$V" doctor --run "$F" > ".local/living/verify/$F/doctor.txt" 2>&1
python3 "$C/scenes.py" family_laws --run "$F" > ".local/living/verify/$F/family_laws.txt" 2>&1
python3 "$V" cleanup --run "$F"

# Body sex (features/sex.md, about 6 min): rows, the seed's and the world's pick, female_share,
# kin words by sex, conceive_needs_pair on and off, births. Its own seed: stage1-acts with the
# grown members' sexes given (written by `scenes.py sex-seed`).
X=$R-sex
python3 "$C/scenes.py" sex-seed
python3 "$V" launch --run "$X" --seed "$PWD/.local/living/verify/sex-family" > ".local/living/verify/$X-launch.txt" 2>&1
python3 "$V" doctor --run "$X" > ".local/living/verify/$X-doctor.txt" 2>&1
python3 "$C/scenes.py" sex --run "$X" > ".local/living/verify/$X/sex.txt" 2>&1
python3 "$V" cleanup --run "$X"

# The wolves' spacing reflex (the pack_reflex law, on by default): every wolf's starting
# graph with the law on, none with it off (features/wildlife.md; about 2 min each).
for P in pack-reflex-on pack-reflex-off; do
  K=$R-$P; mkdir -p ".local/living/verify/$K"
  python3 "$V" launch --run "$K" --seed "$P" > ".local/living/verify/$K/launch.txt" 2>&1
  python3 "$V" doctor --run "$K" > ".local/living/verify/$K/doctor.txt" 2>&1
  python3 "$C/scenes.py" pack_reflex --run "$K" > ".local/living/verify/$K/pack_reflex.txt" 2>&1
  python3 "$V" cleanup --run "$K"
done

W=$R-wildlife
mkdir -p ".local/living/verify/$W"
python3 "$V" launch --run "$W" --seed stage1-acts > ".local/living/verify/$W/launch.txt" 2>&1
python3 "$V" doctor --run "$W" > ".local/living/verify/$W/doctor.txt" 2>&1
python3 "$C/scenes.py" wildlife --run "$W" > ".local/living/verify/$W/wildlife.txt" 2>&1
python3 "$V" cleanup --run "$W"

# Remains: every death leaves the carcass law's items, a kill feeds nobody by itself, two wolves
# take from one kill, remains expire (remains_h shortened to 3 game hours, 90 s on the 12-minute day), wander keeps its heading.
M=$R-remains
mkdir -p ".local/living/verify/$M"
python3 "$V" launch --run "$M" --seed stage1-acts > ".local/living/verify/$M/launch.txt" 2>&1
python3 "$C/scenes.py" remains --run "$M" > ".local/living/verify/$M/remains.txt" 2>&1
python3 "$V" cleanup --run "$M"

# A deer flees a wolf: the distance only grows (features/steering.md#flight).
F=$R-flee
mkdir -p ".local/living/verify/$F"
python3 "$V" launch --run "$F" --seed stage1-acts > ".local/living/verify/$F/launch.txt" 2>&1
python3 "$C/scenes.py" flee --run "$F" > ".local/living/verify/$F/flee.txt" 2>&1
python3 "$V" cleanup --run "$F"
```

Start lifecycle promptly after doctor while the seeded infant is still an infant. Wildlife holds initial character graphs on wait, drives grazing, kills deer and waits for the actual 20-minute migration cooldown. It then checks one more minute without another arrival. Run independent checks on separate databases during that wait. Do not accelerate the clock, patch species data or restart the service.

## Keep the evidence

[features/README.md](features/README.md) maps the checks. [references/validation/](references/validation/README.md) holds one record per real run, with its defects; the newest files are the last validated runs. Keep this map current with `maintain-verification-skill` when behavior changes.

`scenes.py` saves named snapshots, `<scene>-actions.jsonl` and `<scene>-results.json`. The recorder saves `stdb-actions.jsonl`, including the original drivers' before and after SQL. Cargo saves transcripts and `cargo-results.json`. `scenes.py` reads back the installed `brain` row after every graph replacement. The recorder captures complete `brain` rows after `set_behavior` and complete `routine` rows whenever the drivers probe an actor's routines. Compare those rows to the requested scene before interpreting results when normalization can change a graph or routine. Outputs belong under `.local/living/verify/`, never in this skill tree.

After cleanup, confirm result files still exist and SQL reports each scratch database absent. The shared harness verifies HTTP 404 after deletion. Existing drivers delete their own database too. The recorder retains cleanup ownership until the shared harness confirms HTTP 404; check their recorded CLI outcomes and actual absence. Stop only observer processes the run started. Preserve the shared container and reference worlds.

For a visible check, use shared `observer start` and T3's collaborative preview when available. Save captures under the run's evidence directory. Core assertions use tables and client transcripts; screenshots do not replace them.

For a focused grazing rerun, launch a fresh `stage1-acts` run and call the same grazing helper directly:

```bash
G=$R-grazing
mkdir -p ".local/living/verify/$G"
python3 "$V" launch --run "$G" --seed stage1-acts
python3 "$V" doctor --run "$G"
python3 "$C/scenes.py" grazing --run "$G" > ".local/living/verify/$G/grazing.txt" 2>&1
python3 "$V" cleanup --run "$G"
```

If arrival assertions fail after real migration, preserve that attempt's files first. While the same owned database is still live, this command reruns the arrival checks from its retained `wildlife-empty.json` checkpoint. It does not republish or reset the cooldown.

```bash
python3 "$C/scenes.py" arrival --run "$W" > ".local/living/verify/$W/arrival.txt" 2>&1
python3 "$V" cleanup --run "$W"
```

## What this skill does not prove

- Sustained performance acceptance, resource bounds, long-term ecology or every graph and skill combination.
- World generation and authored-world compilation. Use `verify-generation`.
- Subscriptions, visibility and permissions across identities. Use `verify-client`.
- The human player's own identity and complete command path. Use `verify-player`.
- Mind-service execution, model decisions and providers. Use `verify-minds` and `verify-llm`.
- Personal memory, recall and knowledge persistence. Use `verify-knowledge`.
- Observer rendering, interaction, frame rate and visual smoothness. Use the future UI skill (not built; see `verify`).
