# Exact authority comparison with active players

`living/tools/det_compare.py` compares table hashes at every deterministic tick and
normalized rows at the final stop. See the [battle tooling](COMBAT_PHASE.md) and
[verify-core runbook](../.agents/skills/verify-core/SKILL.md) for private-server setup
and the prepare/run commands. Use matching trace formats in both WASMs.

The standard fixture is 200 fighters and 16 independently joined players, eight scripted
and eight watching. Setup finds terrain and places the actors, puts an axe, berries and
a spear in the appropriate packs, and grants planting know-how. The same seed (216 by
default) fixes the command order and movement direction. The driver stops both copies
at offsets 60, 90, 120, 150 and 240 from the template tick and checks the actual tick
before each batch. It then uses the real reducers with each actor's own non-admin
identity. The next tick is the first hash that includes the batch. The workload covers speech, manual movement and stopping, goto, clearing,
planting, a melee attack, holding and releasing block, a courting offer, waving and
nodding. Takeover is deferred for this scratch fixture because HTTP opens no persistent
connection. Use a final stop at least 780 ticks in for the actions to finish. Pass
`--players 0` for an AI-only control.

The [SpacetimeDB HTTP reducer API](https://spacetimedb.com/docs/http/database/#post-v1databasename_or_identitycallreducer)
accepts a bearer token. The reducer gets that identity and the server's receipt
timestamp, not the tick. While a world is paused under `det_clock`, every player
reducer call uses the completed tick's time and a seed keyed to the tick and
actor. Calls for the same actor within one paused tick start the same draw stream.
The standard fixture sends at most one call per actor per tick. Join uses the authenticated caller as the key until there is a character.
Before the first step, the time is the world's start time. This applies to
`join`, `join_as`, `human_move`, `human_face`, `human_gaze`, `human_heed`,
`human_act`, `human_say`, `human_speak`, `use_skill`, and `release_skill`.
Courting offers, declining and withdrawing them, and gestures use `human_act`.
A delegated body session is separate from playing one's own character. Its
lease and commands keep ordinary reducer time. The diagnostic doesn't impersonate a sender from a scheduled reducer, add a table
or change subscriptions. The paired `det_stop` law edits use that same clock in
their audit rows. Setup takes at least one live tick to anchor the clock before the
snapshot. Both private servers start from that snapshot with the same ownership
rows and local signing key. Keep the
mode-0600 `*.players-auth.json` next to the template metadata to replay it. Remove
it after the run. Never archive it or a server volume as evidence.
[SpacetimeDB authorization](https://spacetimedb.com/docs/http/authorization/).

Check `player-inputs.jsonl` for the calls and their tick, `player-checkpoints.jsonl`
for activity and vitals in flight, and `player-{base,candidate}.json` for the
actors' final activity, outcomes, inventory, vitals, speech and other lines.
HTTP 200 is not proof of an effect. Check the actor rows for success and refusal.

This fixture doesn't cover client subscription visibility, live scheduling
jitter, reconnect or takeover, the full combat bar, all targets or acts, bond
acceptance, or permission refusals. It is not a performance benchmark.

## Active-fixture verification

On SpacetimeDB 2.14.1, the Cullet control compared main `2e6533d3a` with
itself using the same diagnostic clock patch on both builds. All 1,800 ticks
and all 113 table checks (45,362 final rows) matched. The actor evidence shows the
goto, clear, plant, courting offer, wave, nod and strike paths completing.
The guard blocked the strike and took 2 damage. Players also died after the
input batches. The control is not a guarantee of playability or sustained scale.

The scratch sensitivity control added one `!` to the text passed from
`human_say` to the speech implementation, with the command payload unchanged.
The first changed hash was tick **63**, immediately after the speech batch at
tick 62. The changed tables were `chronicle`, `experience` and `line_seen`.

The main control recorded 19 accepted calls per copy. The authority rows show
two wood from clearing, a berry bush planted, a bond offer and heard speech.


### First-parent rechecks

Each side ran the corresponding revision with only the same diagnostic clock
patch added and its own shipped script with Cullet's laws. Each row is a
1,800-tick run of the standard fixture. No ticks were missing.

| Change | Merge | First parent | Result |
| --- | --- | --- | --- |
| parity-phase1 | `849769191` | `0da64ddeb` | Identical |
| notice-night-chunks | `32674a941` | `7edbbaba9` | Identical |
| glow-cache | `48fbb72ef` | `20a5a2a07` | Identical |
| death-witness-hoist | `9881f1032` | `849769191` | Identical |

The two sight changes also matched across dusk with the same early, shortened
twilight on both copies. Notice-night-chunks matched for 900 ticks and
glow-cache matched for 1,800. These are focused active-player probes, not a
rerun of the older 9,600-tick nightfall comparisons.

Evidence and checksum are in
`~/slop-evidence/det-active-players-20261203.tar.zst` and its `.sha256` file.
