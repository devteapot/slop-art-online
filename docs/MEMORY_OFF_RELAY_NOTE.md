# memory_off and the relay: what each is, for the owner's decision

Status: **reading note, 2026-12-03, docs only.** Nothing was built or run.
Neither law is on main. Code references are at `origin/gate216-attrib` `a602b2312`, the newest pushed branch that carries both laws. The 2026-12-03 gate figures (relay 59.84 ticks/s; relay with `memory_off=1` 59.91, p99 18.022 ms, 0.141% over 25 ms) come from the coordinator's brief; this note found no pushed record of that run.

## 1. What `memory_off=1` turns off

**One code site.** `memory_off` is read only in `fold::blow` (`living/authority/src/fold.rs:64`). It is a value-only "Delivery" law (`living/rules/src/script.rs:862`, `:3500`, `:3798`), off by default (`living/scripts/skills.rhai:185`).

- **At 1:** a character with `ai == false` is skipped as an onlooker of others' blows (`fold.rs:70`). Players' characters have `ai == false` (`tables.rs:406-407`).
- **The skip comes before the sight test** (`fold.rs:81`). So that test, the main saved cost, is not run for players.
- **It also comes before the bystander wake** (`fold.rs:94-96`). A player is not woken by a fight's first blow either.
- **At 2:** no one is an onlooker, but first blows are still tested for wakes (`fold.rs:91`).
- **It acts only while fights are folded** (`witness_fold_ms > 0`, `fold.rs:30-32`, `:52`). Cullet's default is 2,000 ms (`skills.rhai:230`).

**What a player stops getting.** Without onlooker ids, `fold::flush` writes no folded "fight" line for them (`fold.rs:109-209`, the write at `:201`). That line went through `perceive::told`:
- the `experience` row (`perceive.rs:69-81`);
- its staged `line_seen` copy (`perceive.rs:85-87`, `frame.rs:1852-1853`);
- so the released line in `my_experience` (`perception.rs:2812-2815`);
- and `experience_copy`, which mirrors released lines (`tables.rs:2468-2476`).

The `fight_seen` row also loses those ids or is not written (`fold.rs:101-104`). det_compare's negative control found differences only in `experience`, `fight_seen` and `line_seen` ([NPC_CLIENT_SERVICE.md](NPC_CLIENT_SERVICE.md) §1).

**What a player keeps.**
- Blows at or by their own character: told at once (`act.rs` `"attacked"` percept near `:2866`; `fold.rs:7-8`).
- Deaths they witness: "{a} was killed by {b}" (`act.rs:3149-3155`, `perceive::witnessed`). That path does not read `memory_off`.
- The on-screen fight feed: `combat::show` (`combat.rs:161-172`) does not read `memory_off`. With the relay on, the relay sends it.

**On screen,** the player still sees the blows. Their senses log loses lines such as "Grim attacked Ada: 3 blows (2 landed, 1 blocked)".

**In memory,** player memory reads the character's `experience` rows (`living/mind/src/mind/lived.rs:4-9`; `Event::Lived`, `mind.rs:52-53`). Those lines never reach the character's Neo4j memory. When the minds take the character over, it thinks without the fights it watched (`lived.rs:28-31`).

**Minds are unchanged at 1.** AI characters still get folded lines, wakes and prompts as before.

**Symmetry.** At 1, a character's knowledge depends on who controls it. That breaks the rule that players and minds perceive and remember by the same rules. At 2 the rule is equal, but no one learns of watched fights.

**Det-neutral otherwise?** The code reads it only in `fold::blow`. The recorded diff is limited to the three tables above. Missing wakes for players could change later rows. The control's 1,800 ticks did not show it, and nothing here proves it never does.

**Its label is misleading.** It is filed as `ValueOnly::Delivery` ("nothing derived", `script.rs:3764-3766`), but it changes what characters know. The rhai text says it is a measuring switch (`skills.rhai:3308`).

## 2. Is any of it recoverable later or off the tick?

**What it costs.** Per human per second (B0 → B50, [NPC_CLIENT_SERVICE.md](NPC_CLIENT_SERVICE.md) §3.1):
- finding onlookers by sight: 0.22 ms;
- folding and writing lines: 0.24 ms;
- per-blow percepts: about 0.1 ms;
- delivering lines: 0.07 ms.

The relay arm saved 52 ms/s with `memory_off=1` on the dev-box (§3.4).

**Only removal is measured.** Building the lines elsewhere is not (§4).

**What reads these lines in real time** (§3.2):
- No graph condition reads them.
- A mind's "watch for" check reads familiarity.
- The bystander wake needs the sight test at the blow.

**The options, each with its likely cost and its det or ordering risk:**

| Option | Likely cost | Det / ordering risk |
|---|---|---|
| Slower cadence in the tick (1 Hz) | Little saved: lines are already folded every 2 s, and the per-blow sight test stays (§3.3). Sight from players' last sweep saved about 5 ms/s, inside the spread. | WHO can change at the edges: sight up to one sweep old (`fold.rs:76-82`). |
| Deferred, batched lines (a durable row, then K staggered ticks; [DEATH_WITNESS_COST.md](DEATH_WITNESS_COST.md) option 2) | Spreads the write cost, but the sight test at the blow stays. | WHEN shifts by 1 to K ticks; `experience` and `line_seen` differ in det; the owner decides. |
| A separate scheduled reducer | Same database thread: one executor runs every reducer ([TICK_RATE.md](TICK_RATE.md) "One thread, one queue"). It moves work between transactions; it does not remove it. | Ordering against the tick; an interval's missed runs are skipped. |
| Derived by the relay or an NPC/perception service from the sets it already holds ([NPC_CLIENT_SERVICE.md](NPC_CLIENT_SERVICE.md) §3.3) | Up to −52 ms/s on the relay arm (the measured bound), less the lines written back through a reducer (not measured). | Sets are 5 Hz attended sets, not the sight test at the blow, so WHO differs. The relay holds no knowledge by design ([BATTLE_DELIVERY_PATHS.md](BATTLE_DELIVERY_PATHS.md) §2.2), so this changes the design. |
| Derived in the mind service | Off the thread, plus writes back. | Puts perception in the inference service, against `AGENTS.md` ("rules authoritative in the living authority"). Line order against other lines is not defined. |
| The same for everyone (`memory_off=2`-style, rebuilt as above) | −27 ms/s on the AI battle ([NPC_CLIENT_SERVICE.md](NPC_CLIENT_SERVICE.md) §3.3). | Restores symmetry; every risk above applies to minds too. |

[GATE216_GROWTH.md](GATE216_GROWTH.md), [VIEWER_FLOOR.md](VIEWER_FLOOR.md) and [PERCEPTION.md](PERCEPTION.md) do not propose moving witness lines. VIEWER_FLOOR puts the viewer's fold lines at 0.48 ms/s "as a character" (its table, "The viewer as a character").

## 3. What the relay needs to reach main

**Where it is.**
- The relay: `living/tools/relay_proto/src/main.rs`, 779 lines. It has three modes: relay, clients and checker.
- The authority side, marked "never for main" (`relay.rs:1-3`, [RELAY_PROTOTYPE.md](RELAY_PROTOTYPE.md) Status):
  - the `relay_on` law (`script.rs:704`, `:3462`, `:3820`);
  - the private event table `relay_event` (`relay.rs:9-23`);
  - skips of the feed (`combat.rs:167-172`), hearing (`perception.rs:1524-1527`), fighter and doing copies (`perception.rs:2079-2084`) and near-tier copies and cues (`frame.rs:769-771`).
- Branches: `relay-proto`, `npc-measure`, `gate-remeasure`, `growth-fix-relay`, `gate216-*`.

**Measured.**
- Privacy: 0 violations in about 2.46 million rows. A deliberately broken relay was caught (143 violations).
- The relay's own cost: about 58 ms/s of CPU and 53 MB at 216 viewers.
- Latency added: p99 2.1 ms at 216 viewers.
- "Off is off" in det_compare ([RELAY_PROTOTYPE.md](RELAY_PROTOTYPE.md) summary, §1).

**The work left,** from [RELAY_PROTOTYPE.md](RELAY_PROTOTYPE.md) "What a production relay would need" and [BATTLE_DELIVERY_PATHS.md](BATTLE_DELIVERY_PATHS.md) §2.2-2.5:

| Part | Status | Risk | Rough size |
|---|---|---|---|
| Auth | Viewers name themselves. The relay calls as the database owner. | High: a leak. Design: verify the SpacetimeDB token and map the identity through `player`. | Medium |
| Privacy | Probe passes on the prototype's stream. | A production frame policy reopens it. Hearing counts unattended creatures in sight, which needs a perception decision. | Medium (with verify-relay) |
| Frame policy | Every change is sent at once. Tiers, frame intervals, cue rules, engagement-first order, lag, coalescing and back-pressure are missing. | Changes what players see and when. | Large: "a few thousand lines" with the rest |
| Earshot, crowd rows | Earshot is skipped under the relay; crowd rows stay on the authority. | Players lose earshot until rebuilt. | Unknown |
| Reconnect | The whole set on connect. Relay restart from snapshot and a standby are designed, not tested. | Frozen scene while the relay is down. | Small to medium; unknown |
| Client (`living/game`) | None on main: no relay code in `living/game/src`. | The second connection, the scene fed from it, and windup-after-hurt order across streams. | Large; unknown how much `Scene` code carries over |
| Ops | Nothing. It is a second process per world. | Supervision, restart, logs and metrics; no systemd unit or lease exists. | Small to medium |
| Tests and skills | A det off-check, the privacy probe and `battle_viewers.py --relay`. | `AGENTS.md` asks for a new `verify-relay` surface skill, plus updates to verify-client, verify-player and verify-ui. | Medium |

**Unknown.**
- The relay plus perception on the dev-box at 216.
- Real-client latency.
- The cost of the production frame policy.
- Whether the 12-03 result holds on the replicate.

[RELAY_PROTOTYPE.md](RELAY_PROTOTYPE.md) (2026-11-22) advised "do not build the relay alone for this gate". The 12-03 gate result is newer evidence on another host.

## What the owner decides

Listed neutrally; none is recommended here.

1. **Wait for the replicate** before choosing.
2. **Relay to main, off by default,** through the production list in §3. `memory_off` stays a measuring switch. The gate stays 0.06 short until something else closes it.
3. **Relay and a production replacement for watched-fight lines,** chosen from §2, for players only or for everyone. Its cost is not measured.
4. **Relay and `memory_off=1` as it is.** It passes the measured line, but players' characters do not learn or remember fights they watch, and minds do. That breaks the symmetry rule.
5. **Relay and `memory_off=2`-style for everyone.** Symmetric, but no character learns of watched fights until the lines are rebuilt.
6. **Neither,** and take the gate miss to the performance contract.

## Sources

- SpacetimeDB docs, read 2026-12-03 (current docs; the pin is 2.14.1, and the same-thread claim comes from versioned source cited in [TICK_RATE.md](TICK_RATE.md)):
  - [subscription semantics](https://spacetimedb.com/docs/clients/subscriptions/semantics): at most one update per transaction, in commit order. The relay's set-then-state rule depends on this.
  - [access permissions](https://spacetimedb.com/docs/tables/access-permissions): clients cannot subscribe to private tables. The relay reads them only as the owner.
  - [event tables](https://spacetimedb.com/docs/tables/event-tables/): rows last one transaction and need the v2 protocol. `relay_event` keeps nothing, so a restarted relay misses events.
  - [schedule tables](https://spacetimedb.com/docs/tables/schedule-tables): missed interval ticks are skipped. The page does not say which thread runs them.
  - [views](https://spacetimedb.com/docs/functions/views/): procedural views such as `my_experience` are re-run whole.
- Notes: [NPC_CLIENT_SERVICE.md](NPC_CLIENT_SERVICE.md), [RELAY_PROTOTYPE.md](RELAY_PROTOTYPE.md), [BATTLE_DELIVERY_PATHS.md](BATTLE_DELIVERY_PATHS.md), [HUMAN_FIGHTER_COST.md](HUMAN_FIGHTER_COST.md), [DEATH_WITNESS_COST.md](DEATH_WITNESS_COST.md), [PLAYER_MEMORY.md](PLAYER_MEMORY.md).
