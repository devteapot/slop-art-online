# Implementation state and legacy baseline

**Active core (2026-09-26): the [living core](LIVING_CORE.md)** in `living/` — a lean SpacetimeDB 2.14.1 authority (2.10.1 until 2026-11-08), LLM minds with Neo4j knowledge graphs, and a Bevy observer. It replaces the legacy `simulation/`/`server/` path for new work; everything below describes the legacy implementation and its evidence. That implementation was removed from the tree on 2026-11-02 (last state: the `legacy-baseline` tag); the source links below resolve there.

Work is paused at [script invocation boundary (49)](SCRIPT_BOUNDARY_SCALING_49.md).
Its shared-definition candidate passes 360 focused tests and builds successfully;
candidate performance measurements have not run. Iteration 48 remains the latest
measured normal release, and all performance gates remain open.

The latest [compressed audit digest change (48)](AUDIT_DIGEST_SCALING_48.md)
preserves exact event history and reads both legacy and new blocks. Identical
archive work uses 35.8% less WASM time, while catch-up wall time rises 23.3%.
All 102 relevant tests, complete world/audit comparisons, privacy, upgrade and
restart checks pass. Normal combat misses 48.3% of clock slots versus 45.7%
before, with worse tail latency. This reduces a measured archive cost but does
not establish an overall capacity gain. Sustained population, physical cadence,
client pacing and autonomous outcomes remain unaccepted.

[Deferred definitions (45)](DEFERRED_DEFINITION_SCALING_45.md) retain the local
admission improvement: 2,000-character REST admission averages 1.76 ms versus
71.51 ms on the reference. Its two disk-guard interruptions remain excluded;
iteration 46 preserves their evidence and recovers physical disk space.

[Staged initialization (43)](STAGED_WORLD_INITIALIZATION_43.md) admits the full
2,000-character seed with byte-exact state and all 61,232 initial audit events.
Its private resumable batches and recovery evidence remain the admission baseline.

Earlier [parent lookup experiments (38)](INDEXED_PARENT_SCALING_38.md) rejected
both candidates. The writer retains the [paged trace format (37)](PAGED_TRACE_SCALING_37.md),
which supersedes [typed personal trace indexes (35)](TYPED_TRACE_SCALING_35.md).

The [deferred-catalog iteration (34)](DEFERRED_CATALOG_SCALING_34.md) removes
unused catalog reads from commands and inspection while preserving validated
exports and physical comparisons. Actual command mean falls to 0.943 ms;
release missed slots improve to 39.3% but still fail the 60 Hz gate. Physics and
save bursts remain near 100 ms, with differing profile/release workloads retained.

The [controller-catalog iteration (33)](CONTROLLER_CATALOG_SCALING_33.md) moves
repeated last-observed catalogs into private referenced rows. Actual upgrade,
reconstruction and retention checks pass; physics reads far fewer catalog
bodies. The release still misses 52.3% of clock slots, and command cost rises.
No end-to-end speedup or performance acceptance is established.

The [encoded-evidence iteration (32)](ENCODED_EVIDENCE_SCALING_32.md) shares
immutable audit/personal payloads and identical loaded lifecycle catalogs while
preserving source redaction and exact event JSON. Site-perception construction
is cheaper, but the changed release performs more work and worsens missed clock
slots to 51.0%. No end-to-end performance gain or acceptance is established.

The [action-admission iteration (31)](ACTION_ADMISSION_SCALING_31.md) narrows
finite action start/cancel reads to the actor and named targets. Actual profiling
confirms two bodies per attack admission; read/assembly mean falls from 0.577 to
0.093 ms. The release workload still misses 46.8% of clock slots and ends with
100 of 200 characters alive. Physical-update bursts and sustainable scale remain open.

The [component-inspection iteration (30)](COMPONENT_INSPECTION_SCALING_30.md)
exercises the current client's component subscriptions and removes full-world
snapshot construction from open inspection. Shared care checks reduce repeated
catalog work. Header processing falls from 1.46 to 0.51 seconds in short paired
trials, but the changed run still misses 48.3% of clock slots and ends with half
the starting population. No performance gate is accepted.

The [personal-evidence iteration (29)](PERSONAL_EVIDENCE_SCALING_29.md) shares
historical records across candidate actions, avoids duplicate event copying and
reuses equivalent witness-law results under the exact bundled-source contract.
Original perceptions, custom-law behavior and failed outcomes remain verified;
large changed catalogs and sustained performance remain unresolved.

The [action-domain iteration (28)](ACTION_DOMAIN_SCALING_28.md) reuses encoded
local catalogs and source-verified visibility inputs while preserving real witness
evidence. The combined short combat run still misses 54.2% of clock slots and
loses half its population to permanent death; no performance gate is accepted.

The [crowd lifecycle iteration (27)](CROWD_LIFECYCLE_SCALING_27.md) removes repeated
care-law evaluation for unchanged local catalogs and makes lifecycle changes
refresh site facts without manufacturing peer sightings. Immutable retained
observations reduce candidate-action copying. Actual death witnesses,
explicit observation and custom-law evaluation remain authoritative. The original
and intermediate failed combat trials are retained; performance acceptance remains open.

The agreed [performance contract](PERFORMANCE_CONTRACT.md) now defines acceptance:
60 Hz active movement/combat, stable 60 FPS with higher refresh-rate support,
specified server/network latency limits, and 2,000 active characters with a
200-character local battle for 8 hours. The immediate 216-character/30-minute gate
uses the same quality limits. Historical 20 Hz targets and update-count averages
below are earlier diagnostic evidence.

The [first clean 30-minute Gate 216 pass](GATE216_GROWTH.md#9-first-clean-30-minute-pass-relay-arm-only)
on X925 (2026-12-04) was for the relay arm only, using main `01bb4b9b0` plus the
relay prototype fixture (`3f22b810d`) with 100 fighters and 116 walkers. Both
relay runs met all three cadence thresholds. Main as shipped, with direct client
subscriptions, was not run in that window and has no accepted pass. This result
does not establish performance beyond this case.

The [stack iteration (26)](PERFORMANCE_ITERATION_26.md) fixes accidental full-owner
view activation, introduces scoped typed observer delivery and an optional personal
combat feed, and compares exact 30/60 Hz schedules in short actual-authority trials.
The 200-character combat world now starts after removing redundant constructor
cloning; battle cadence and general latency still fail the quality limits. The
[original baseline failures](PERFORMANCE_BASELINE_25.md) remain preserved, including
2,000-character admission. No long soak or fresh inference was added.

The earlier [authority execution review](AUTHORITY_EXECUTION_REVIEW.md) prioritizes
raw server work and core-system design in the existing small world; client/render
work was deferred for that earlier pass. Food renewal now refreshes site facts without generating
quadratic peer sightings. Shared-kernel and actual dual-service correctness checks
pass; [the measured comparison](REALTIME_PERFORMANCE.md#raw-authority-cause-specific-food-perception-23)
records the workload and limits. The opt-in [independent physical clock](INDEPENDENT_PHYSICAL_CLOCK.md)
now executes supported local actions between shared world-maintenance deadlines;
forensic compression runs in separate scheduled transactions. Global maintenance
and unsupported action fallbacks still load the whole hot world. Policy and mental
interpretation continue to belong to the separate controller instance.

The later [native authority storage](SPACETIMEDB_NATIVE_STATE.md),
[72/144-actor scale trials](NATIVE_SCALE_TRIALS.md) and
[clock profiling/history optimization](NATIVE_CLOCK_IMPLEMENTATION.md) track
performance work beyond the frozen milestone below. Participant access is indexed;
the [hybrid clock](HYBRID_CLOCK.md) now selects active/due actors and loads private
histories on demand. The [sustained clock work](SUSTAINED_CLOCK.md) adds shared
immutable configuration, deferred trace metadata, source-verified guard input
selection, opt-in lossless audit blocks and deadline scheduling with explicit
missed slots and outage recovery. Global hot-state and subsystem scans remain.
Final finite trials reached 18.66/14.57/7.02 updates per second at 72/144/216 actors;
the mixed-model/client/observer trial reached 13.48. Access checks passed, while
sustained 20 Hz and thousands of players remain unverified. The user subsequently
prioritized the [client/authority boundary](CLIENT_AUTHORITY_BOUNDARY.md): native
controllers own policy and mental processing in a separate database and submit
finite actions through the same world API available to external clients. The
current maps remain 48×36; larger maps and regional processing are deferred until
this boundary is measured. The boundary implementation passes scoped access,
reconnect and human browser action checks. Its final 216-controller finite trial
reached only 4.31 updates/s; a subsequent durable-dispatch/relay-recovery pass
passed four real crash boundaries and a timeout-after-commit check, with its final
216-controller trial reaching 4.45 updates/s. Both services and the relay add
measured cost. The ongoing [playable real-time work](REALTIME_PERFORMANCE.md)
subsequently reached 16.16 updates/s in a 216-controller diagnostic. A distinct
provisioned 215-AI/one-human workload with an observer fell to 4.15 updates/s and
1456 ms input-completion latency at p95, exposing rendering-view invalidation.
The 30-minute, 216-living-actor playability target remains unmet. Six
fresh model requests failed with provider HTTP 530, so successful inference on
the migrated paths remains unverified. The ten-minute soak completed without a resource abort but
failed its all-reads-success gate after 36 permanent deaths; its later cadence
cannot establish capacity for 72 living actors.

The seven-stage [living-world roadmap](WORLD_ROADMAP.md) has completed its bounded implementation pass. The current tested candidate is frozen as `reality-m7-10`; gameplay law semantics remain `m7-1-scoped-laws.2`. Acceptance is limited to the linked evidence, with autonomous and long-term outcomes kept separate.

| Milestone | Accepted evidence | Remaining limits |
| --- | --- | --- |
| [1. Viable settlement](STAGE_1_EVIDENCE.md) | Four-person renewable provisioning beyond initial supplies and failure controls. | Arbitrary-world sustainability. |
| [2. Teaching and physical archives](STAGE_2_EVIDENCE.md) | Chosen transfer, post-death acquisition, learning-to-action and exact copy/loss/privacy checks. | Broad distribution and practical mastery. |
| [3. Population renewal](STAGE_3_EVIDENCE.md) | Paid fabrication, biological consent controls, dependent identities, real newcomer inference, care and guided harvesting. | Autonomous biological completion and sustained independent provisioning. |
| [4. Connected societies](STAGE_4_EVIDENCE.md) | Contact, travel, provisioning away from home and interpreted inter-camp communication. | Delivered aid, reciprocal trade and stable migration. |
| [5. First faction world](STAGE_5_EVIDENCE.md) | Physical utilities, body charging, paid queued computation and a 36-person live seed. | Stable provisioning, useful compute allocation and sustained 20 Hz. |
| [6. Numerical research](STAGE_6_EVIDENCE.md) | Autonomous paid prototype, own-code assessment/practice/use and exact communicated-learning authority checks. | The autonomous useful-method → peer practice → peer use chain remains unachieved. |
| [7. Scoped and universal laws](STAGE_7_EVIDENCE.md#acceptance-decision-bounded-stage-7-implementation-milestone) | Paid exact-source personal practice, shared authority, territorial scope, taught-code universal installation and persistence after installer death; completed faction integration. | Autonomous law discovery and universal ascension remain unproven. |

[Campaign 028](SOCIETY_BATCH_028.md) completes the latest finite scale integration with 36 original people and 34 survivors. Its explicit persistent external connections, eight RPC permits and stopped-host finalization pass the predeclared late-access and original cleanup requirements. All seven final invariant reports pass, all 43 retained databases verify paused or empty with zero grants, and owned model/host processes stop. The dedicated test service is subsequently stopped; its separate forced-stop limitation is retained in the report. The original final snapshot contains 66,926 contiguous events. Earlier campaigns 025/026, the unlaunched 027 plan, access timeouts, OOM and fixture failures remain separate evidence.

The [Stage 7 report](STAGE_7_EVIDENCE.md) preserves dated validation sets, the four twenty-four-minute autonomous law worlds with no law attempts, actual participant-interface capability/persistence diagnostics, storage/privacy/owner-export checks and resource measurements. A bounded implementation pass does not establish the complete world vision, sustainable large societies or long-term service capacity. Earlier implementation sections below are historical.

Current arena iteration: [isolated reasoning/environment matrix](ARENA_MATRIX.md), rules `m1-9-arenas.1`: six sealed arenas in one world, Luna low/medium/high × open/corridors, one host NPC and one external MCP player per arena, scoped terrain/perception/effects, per-actor provider configs and labels off by default. See the linked evidence and experimental limitations.

Current spatial prototype: [surveyed grid and mixed-controller experiment](GRID_PATHFINDING.md), rules `m1-8-grid.1`, adds a real 24×16 obstacle map, shared shortest-route movement, and an observer with no character. The default pilot now runs one host-managed LLM NPC and one external MCP player. The earlier timing/scripting evidence below retains its historical scope.

Timing update: [m1-7-time.1 contract](SIMULATION_TIMING.md) uses native SpacetimeDB scheduled reducers with a 50 ms target and elapsed-time gameplay. The bounded [living-clearing pilot](LIVING_CLEARING_PILOT.md) uses an optimized authoritative module; see its evidence for measured cadence and model outcomes. Earlier counts and runs below are historical.

Current scripted foundation: rules `m1-7-time.1` run the active game's seven skills and world policies through Rhai inside SpacetimeDB. Versioned definitions, next-update law activation, pinned action/dependency revisions, transactional effects and operator installation are implemented. [Integration contract and evidence](SCRIPTED_GAMEPLAY.md) records the prior scripting integration. Current timing verification has 84 passing tests (49 simulation, 30 bridge, one archive, four host), fresh native-scheduler and cancellation checks, and a successful Bevy WASM build. Public player authoring and divine progression remain future work; the legacy server prototype is unchanged.

Previous live evidence: [mixed internal/external agent verification](LIVE_MIXED_AGENT_VERIFICATION.md) records ten genuine Luna calls, accepted behavior/dialogue/learning through both routes, preserved failures and corrections, and 66 passing regressions. Earlier no-fresh-inference statements below describe the preceding implementation milestone.

Current participant iteration (64 passing core/provider/archive tests; [executed checks](PARTICIPANT_AGENT_VERIFICATION.md)): [participant agent runtimes](PARTICIPANT_AGENTS.md) and [ADR 013](adr/013-participant-agent-runtimes.md). Rules `m1-5` use one scoped API for the built-in harness and external MCP runtimes, with independent tree, speech and learning operations. Earlier evidence and legacy runner descriptions below retain their historical scope.

## Current M1 path

The foundation is implemented through [simulation/src/lib.rs](../simulation/src/lib.rs), [foundation reducers](../server/module/spacetimedb/src/foundation.rs), and the [Rust scenario/model runner](../server/bridge/src/bin/sao-sim.rs). It uses shared skills across controllers, persistent LLM-generated reactive policies and legacy sequence progress, subjective model context, durable causal records, permanent mortality and isolated real-database experiments. Read [M1_VERIFICATION.md](M1_VERIFICATION.md) for executed checks/live trace evidence and [M1_RUNBOOK.md](M1_RUNBOOK.md) to run it. [ADR 008](adr/008-m1-authoritative-survival-slice.md) records bounded defaults and limitations.

The inventory below is the **legacy prototype baseline**, preserved for migration work. Those source paths still exist; they are not the M1 execution path. M1 does not claim to have silently changed legacy Bevy combat, respawn, or every old tree handler.

The M1 runner now supports typed native Ollama, OpenRouter, and generic OpenAI-compatible Chat Completions adapters through a separate NPC reasoning service. [Provider verification](NPC_REASONING_VERIFICATION.md) distinguishes local live evidence from mocked OpenRouter contracts; live OpenRouter inference still requires a configured credential. [Generic endpoint verification](OPENAI_COMPATIBLE_VERIFICATION.md) records the additional compatibility tests and live local check.

Current rules `m1-4` implement [reactive policies](REACTIVE_POLICIES.md). The model chooses actual branches; the runtime supplies bounded node semantics and subjective conditions. All 45 core/provider/archive tests pass. One real local generated tree was accepted and executed, but its first unguarded branch prevented adaptation and the character died; successful generated reactive branch switching remains unverified. Historical hosted Luna policy attempts failed at the gateway. The [streaming repair](CARLID_STREAMING_VERIFICATION.md) has 54 passing tests and a completed public Luna stream through the actual adapter/authority. The model returned 11 root branches against the maximum 8, so the authority rejected it unchanged; transport works, generated policy compliance remains a separate gap. An earlier failed framing-limit check is preserved as historical evidence. See [reactive verification](REACTIVE_POLICY_VERIFICATION.md) for complete evidence and limits.

## Browser-hosted Bevy foundation client

The primary visual development client now runs actual Bevy WASM in a browser, with shared Rust rendering/input available on native targets. [The browser client runbook](BEVY_BROWSER_CLIENT.md) documents the local URL, build steps, scoped identity/ownership boundary, real browser checks and limitations. The in-game client has observer selection, minds, reactive policy paths and causal history, plus owned human movement, skill actions and free-form speech through the same authoritative reducers. Pause/resume/step and fresh bounded runs remain server operations; inference remains asynchronous and server-side.

The [world observer](WORLD_OBSERVER.md) now renders the foundation as a flat 2D tile/sprite map with a movable camera and optional mind/policy/history overlays. Independent inspector views can focus retained hosted runs while other sessions continue on their own clocks. This presents the existing one-dimensional authoritative rules; it does not introduce a second simulator or migrate legacy gameplay.

Default live mode is an explicitly authored fixture with no inference. A separate read-only mode displays the preserved actual Qwen-generated policy and its failed outcome. SpacetimeDB module/SDK/bindings moved to 2.1.0 for released Rust browser support; a separate 2.1.0 service/data directory preserves the older 2.0.1 experiments. Bevy stays 0.18.1. The local broker is developer enrollment, not public production authentication. The legacy voxel/3D client, GLB models and physics/meshing dependencies have been removed. Legacy server reducers remain historical prototype code; no migration of those mechanics is claimed.

Current regression count is 55 passing core/provider/archive tests. Successful fresh model-generated adaptive behavior remains an open model-quality gap. Broader daily-life mechanics, richer presentation and production access provisioning follow this bounded integration.

## Legacy baseline assessment

Static source review at baseline commit `1736fc1`, 2026-09-04. No runtime checks or simulation experiments were performed for this documentation overhaul. A table, enum variant, comment, or handler is evidence of code structure, not proof of a complete working behavior. Revalidate this inventory as implementation changes.

The [vision](SIMULATION_VISION.md) defines the target; the [roadmap](TODO.md) sequences work. Existing `Player` and `Npc` names below are code identifiers, not the product distinction between human-controlled and AI-controlled players.

## Reusable foundation

| Source | Verified structure |
|---|---|
| [Workspace manifest](../Cargo.toml), [module manifest](../server/module/spacetimedb/Cargo.toml), [client manifest](../client/Cargo.toml) | Rust workspace with SpacetimeDB module, Bevy client, shared bindings, and bridge; module uses `bonsai-bt`. |
| [tables.rs](../server/module/spacetimedb/src/tables.rs) | Separate player/NPC state; `NpcBehavior.current_tree`; personality, emotion, belief, knowledge, goal, relationship, memory, and NPC skill tables. Legacy `persona` also remains in use. |
| [npc_ai.rs](../server/module/spacetimedb/src/npc_ai.rs) | Custom tree evaluation, action dispatch, role defaults, emotion decay, identity mutation helpers, goal checks, and model context construction. |
| [lib.rs](../server/module/spacetimedb/src/lib.rs) | Scheduled NPC tick, chat, human skill reducer, and tree/identity/speech submission reducers. Tree submission parses `Behavior<NpcBtAction>` JSON. |
| [bridge main.rs](../server/bridge/src/main.rs), [llm.rs](../server/bridge/src/llm.rs) | Pending-decision subscription and three routes: `tree_generation`, `experience`, `conversation`; Ollama HTTP client. Cloud backend routing is not implemented in these files. |

The v2-shaped tables and routes exist. Earlier “migration complete” checklists did not establish correct execution, shared skills, personality-driven decisions, or auditable development. Those claims must not be used as acceptance evidence for the new milestone.

## Gaps to close

| ID | Static observation and source | Consequence for the foundation |
|---|---|---|
| G1 — Shared skill execution | `use_skill` in [lib.rs](../server/module/spacetimedb/src/lib.rs) checks the authenticated human character, skill availability, attributes, cooldown and resources. `execute_bt_action` → `Attack` in [npc_ai.rs](../server/module/spacetimedb/src/npc_ai.rs) directly computes level-based damage and updates the human target. [skill.rs](../server/module/spacetimedb/src/skill.rs) is combat oriented. | Same capabilities/rules across controllers and all-actions-as-skills are not realized. Establish a common authoritative lifecycle without assuming today's combat attributes fit every action. |
| G2 — Sequential execution | `evaluate_tree` → `Behavior::Sequence` in [npc_ai.rs](../server/module/spacetimedb/src/npc_ai.rs) returns only the last selected child action. `tick_npcs` in [lib.rs](../server/module/spacetimedb/src/lib.rs) executes that returned action once. There is no persisted sequence-completion state in this path. | Multi-action plans and “attack then update identity” examples are not supported as claimed: earlier selected actions are not executed by evaluation. Correct progress, failure, and interruption before relying on them. This is a static finding, not a reproduced runtime test. |
| G3 — Communication and transmission | Human `send_chat_message` records nearby hearing with distance/role-keyword confidence and a truncated `said` belief. Default trees prefer greetings/knowledge/belief responses; model speech also exists. `propagate_beliefs_and_knowledge` in [npc_ai.rs](../server/module/spacetimedb/src/npc_ai.rs) copies qualifying records between nearby friendly NPCs without chosen speech. | Text support alone is not the full free-form intent/perception/interpretation/decision loop. Automatic copying bypasses it; remove that shortcut from the target communication model. |
| G4 — Mortality | `respawn_player` in [combat.rs](../server/module/spacetimedb/src/combat.rs) restores human resources/position. `kill_npc` deletes live NPC state plus event logs, memories, goals, beliefs, relationships, and skills. | Death paths differ; they do not implement shared permanent mortality with lasting history. This does not establish that every identity table is cleaned up. |
| G5 — Audit lifetime | `NPC_EVENT_EXPIRE_MS = 300_000` and `log_npc_event` in [npc_ai.rs](../server/module/spacetimedb/src/npc_ai.rs) schedule event expiry after five minutes. [tables.rs](../server/module/spacetimedb/src/tables.rs) also holds separate memory and identity state. | The short-term event buffer is insufficient historical audit storage. It does not mean all identity disappears after five minutes. Add durable causal records independent of memory/live-state deletion. |
| G6 — Meaningful activity and introspection | Role defaults and evaluator fallbacks include random `Wander`. Tick code checks goal completion and near-death; dawn and explicit request actions also trigger decisions. Comments mention exhaustion without a corresponding implemented detector in `tick_npcs`. | Random fallback is not evidence of intentional activity. Add observable approach progress/failure and individually varying self-reconsideration; do not label an exhaustive trigger list implemented from comments. |
| G7 — Subjective/model context | `trigger_decision_enriched` constructs context from nearby world rows, goals, beliefs, relationships, inventory, events and memory; it still includes `persona` but does not serialize the structured personality/emotion/knowledge tables. `NpcBelief` has no per-record source-event field. | A structured identity table alone does not prove it informs model decisions. Establish explicit perception/context contracts and provenance, and verify all intended state reaches decisions without observer truth leakage. |
| G8 — Output validation and history | `submit_npc_tree` parses tree JSON and replaces the current tree, then deletes the pending row. Identity submission applies deltas; bridge logs truncate some output/context. | Parsing is not full authorization, capability, reference, version, or lifecycle validation. Do not claim “all LLM actions validated” or durable input/output history exists. Add request correlation, stale-result handling, validated changes, and full audit evidence. |
| G9 — Experiment tooling | Reviewed tick and bridge paths use live DB state; bridge `HOST` and `DB_NAME` are fixed constants. This review establishes no reusable scenario/run manifest, run isolation, durable comparison, or recorded-decision replay. | Implement and demonstrate a modest headless runner against the real core; define controllable timing and isolation before promising reproducibility. |

## Reading cautions

The old module guide included pseudocode fields absent from actual tables, aspirational visual emotion feedback, and complete plan/conversation claims. The current guides now point here instead of maintaining a second implementation inventory. [Historical ADRs](adr/README.md) retain those proposals as history.

Existing indexes on `NpcMemory` and `NpcEventLog` mean the earlier TODO to “add an index” was misleading; hot paths still use full `.iter()` scans. Optimize actual access patterns when measured or needed for the slice, rather than pursuing a population target first.

The documentation-only baseline did not certify [audit acceptance checks](AUDIT_AND_EXPERIMENTS.md#acceptance-checks). Subsequent foundation checks are recorded separately in [M1_VERIFICATION.md](M1_VERIFICATION.md); they do not certify the legacy gameplay path.
