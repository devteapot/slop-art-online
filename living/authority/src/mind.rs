//! Reducers used by LLM mind services. A mind may act only for characters it controls.
//! Graphs are validated here; untrusted model output never changes world facts directly.

use crate::act::{ACT, ORPHAN};
use crate::tables::*;
use crate::{common, perceive};
use spacetimedb::{ReducerContext, SpacetimeType, Table};

#[derive(SpacetimeType, Clone, Debug)]
pub struct ThoughtIn {
    pub kind: String,
    pub summary: String,
    pub detail: String,
    pub latency_ms: u32,
    pub tokens: u32,
    pub model: String,
    pub reference: String,
}

#[derive(SpacetimeType, Clone, Debug)]
pub struct PersonaIn {
    pub narrative: String,
    pub values: Vec<String>,
    pub goals: Vec<String>,
    pub traits: String,
    pub mood: String,
    /// Empty (no pastimes and no calling): the ones it had are kept.
    pub pastimes: Vec<String>,
    pub calling: String,
}

/// A mind's word on whether its character fights a person (`mind_fight`): `enemy`, `spare`, or
/// "" to take back what it said (the relation and the community's stance decide again).
#[derive(SpacetimeType, Clone, Debug)]
pub struct FightIn {
    pub other: u32,
    pub fight: String,
}

#[derive(SpacetimeType, Clone, Debug)]
pub struct RelationIn {
    pub other: u32,
    pub trust: f32,
    pub affinity: f32,
    pub label: String,
    pub note: String,
}

#[derive(SpacetimeType, Clone, Debug)]
pub struct BeliefIn {
    pub about: String,
    pub text: String,
    pub confidence: f32,
}

#[derive(SpacetimeType, Clone, Debug)]
pub struct JudgmentIn {
    pub key: String,
    pub value: f32,
    pub why: String,
}

/// One typed judgment from the mind service (see `Judged`).
#[derive(SpacetimeType, Clone, Debug)]
pub struct JudgedIn {
    pub q: String,
    pub value: f32,
    pub choice: String,
    /// How long it holds from now, in milliseconds (at most ten minutes).
    pub ttl_ms: u64,
}

#[derive(SpacetimeType, Clone, Debug)]
pub struct PlaceIn {
    pub name: String,
    pub x: f32,
    pub y: f32,
}

/// One attention cue as the mind projects it (docs/ATTENTION.md; the `Cue` table).
#[derive(SpacetimeType, Clone, Debug)]
pub struct CueIn {
    /// `stance:<key>`, `project:<key>` or `goal:<key>`: what it serves.
    pub for_key: String,
    pub why: String,
    pub who_id: u32,
    pub who: String,
    pub doing: String,
    /// The phase it is visibly in (`winding up`, …; `living_rules::doing::Phase`).
    pub phase: String,
    pub thing: String,
    pub at: String,
    pub within: f32,
    pub near_me: f32,
    /// The thought that wrote it (its journal reference).
    pub source: String,
}

#[derive(SpacetimeType, Clone, Debug)]
pub struct MindUpdate {
    pub persona: Option<PersonaIn>,
    pub relations: Vec<RelationIn>,
    /// Replaces the belief projection when present.
    pub beliefs: Option<Vec<BeliefIn>>,
    pub judgments: Vec<JudgmentIn>,
    pub places: Vec<PlaceIn>,
    pub thought: Option<ThoughtIn>,
    /// The relations, judgments and places given are the complete current set (projected
    /// from the mind); rows not among them are removed.
    pub replace: bool,
    /// The complete set of attention cues (docs/ATTENTION.md), replacing the actor's when
    /// present; `None` leaves them as they are.
    pub cues: Option<Vec<CueIn>>,
}

const MAX_THOUGHTS: usize = 60;

fn authorize(ctx: &ReducerContext, actor: u32) -> Result<Character, String> {
    let c = ctx.db.character().id().find(actor).ok_or("no such character")?;
    if c.controller != ctx.sender() {
        return Err("not your character".into());
    }
    Ok(c)
}

/// Projections of a mind: by the character's controller, or by the world's mind service
/// (the admin) for a character a person plays, whose lived experience it internalizes
/// (docs/PLAYER_MEMORY.md): its relations, judgments, places and beliefs, and the identity
/// the service infers from what it lived.
fn authorize_projection(ctx: &ReducerContext, actor: u32) -> Result<Character, String> {
    let c = ctx.db.character().id().find(actor).ok_or("no such character")?;
    if c.controller == ctx.sender() {
        return Ok(c);
    }
    let human = (!c.ai && c.controller != ctx.database_identity()) || crate::presence::played(ctx, actor);
    if human && ctx.sender() == common::world(ctx).admin {
        return Ok(c);
    }
    Err("not your character".into())
}

fn clip(s: &str, n: usize) -> String {
    if s.len() <= n {
        return s.to_string();
    }
    let mut end = n;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    s[..end].to_string()
}

pub fn add_thought(ctx: &ReducerContext, actor: u32, t: ThoughtIn, now: u64) {
    ctx.db.thought().insert(Thought {
        id: 0,
        actor,
        at_ms: now,
        kind: clip(&t.kind, 32),
        summary: clip(&t.summary, 600),
        detail: clip(&t.detail, 16_000),
        latency_ms: t.latency_ms,
        tokens: t.tokens,
        model: clip(&t.model, 64),
        reference: clip(&t.reference, 64),
    });
    let mut ids: Vec<u64> = ctx.db.thought().actor().filter(actor).map(|t| t.id).collect();
    if ids.len() > MAX_THOUGHTS {
        ids.sort_unstable();
        for id in &ids[..ids.len() - MAX_THOUGHTS] {
            ctx.db.thought().id().delete(*id);
        }
    }
}

/// Install a validated graph; the current activity is kept as an orphan the new graph may adopt.
/// A routine as a mind sends it: its name and graph (empty graph = retire it).
#[derive(SpacetimeType, Clone, Debug)]
pub struct RoutineIn {
    pub name: String,
    pub graph: String,
}

/// Most routines a character keeps.
pub const MAX_ROUTINES: usize = 40;

/// Add, change or retire routines; the character's graph is recompiled with them.
pub fn set_routines(ctx: &ReducerContext, actor: u32, routines: &[RoutineIn], source: &str, now: u64) -> Result<Vec<String>, String> {
    let kind = ctx.db.character().id().find(actor).map(|c| c.kind).unwrap_or_default();
    let sp = common::species(&kind);
    let mut notes = Vec::new();
    for r in routines {
        let name = living_rules::normalize::routine_name(&r.name);
        if name.is_empty() {
            continue;
        }
        let existing = ctx.db.routine().actor().filter(actor).find(|x| living_rules::normalize::routine_name(&x.name) == name);
        if r.graph.trim().is_empty() {
            if let Some(x) = existing {
                ctx.db.routine_stat().id().delete(x.id);
                ctx.db.routine().id().delete(x.id);
                notes.push(format!("retired {name}"));
            }
            continue;
        }
        let g = match living_rules::graph::parse(&r.graph) {
            Ok(g) => g,
            Err(e) => {
                notes.push(format!("{name}: {e}"));
                continue;
            }
        };
        if let Some(why) = crate::delegation::refuse_delegate(ctx, actor, &g.root) {
            notes.push(format!("{name}: {why}"));
            continue;
        }
        if let Some(sp) = &sp {
            if let Some(bad) = living_rules::graph::skills_used(&g.root).into_iter().find(|s| if s == "say" { !sp.speaks } else { !sp.allows(s) }) {
                notes.push(format!("{name}: a {kind} cannot {bad}"));
                continue;
            }
        }
        match existing {
            Some(mut x) => {
                // How a routine has gone describes this version: a new one starts afresh.
                ctx.db.routine_stat().id().delete(x.id);
                x.name = name.clone();
                x.graph = g.to_json();
                x.revision += 1;
                x.source = source.into();
                x.updated_ms = now;
                ctx.db.routine().id().update(x);
                notes.push(format!("revised {name}"));
            }
            None => {
                if ctx.db.routine().actor().filter(actor).count() >= MAX_ROUTINES {
                    notes.push(format!("{name}: already {MAX_ROUTINES} routines; retire one first"));
                    continue;
                }
                ctx.db.routine().insert(Routine { id: 0, actor, name: name.clone(), graph: g.to_json(), revision: 1, source: source.into(), updated_ms: now });
                notes.push(format!("new {name}"));
            }
        }
    }
    // Recompile the character's graph with its routines.
    if let Some(b) = ctx.db.brain().id().find(actor) {
        let _ = set_graph(ctx, actor, &b.graph, &b.plan, &b.source, now);
    }
    Ok(notes)
}

/// The top level (the desires that call routines) as a rework's item.
pub const TOP_LEVEL: &str = "top level";

/// How the current version of a routine (or the top level) has gone, for the rework rules.
pub fn routine_facts(ctx: &ReducerContext, actor: u32, name: &str, now: u64) -> living_rules::script::RoutineFacts {
    let name = living_rules::normalize::routine_name(name);
    if name == TOP_LEVEL {
        return match ctx.db.brain().id().find(actor) {
            Some(b) => living_rules::script::RoutineFacts { exists: true, ok: 0, failed: 0, changed_s: now.saturating_sub(b.installed_ms) as f32 / 1000.0 },
            None => Default::default(),
        };
    }
    match ctx.db.routine().actor().filter(actor).find(|r| living_rules::normalize::routine_name(&r.name) == name) {
        Some(r) => {
            let st = ctx.db.routine_stat().id().find(r.id);
            living_rules::script::RoutineFacts {
                exists: true,
                ok: st.as_ref().map_or(0, |s| s.ok),
                failed: st.as_ref().map_or(0, |s| s.failed),
                changed_s: now.saturating_sub(r.updated_ms) as f32 / 1000.0,
            }
        }
        None => Default::default(),
    }
}

/// Carry out a finished rework: the routine (or the top level) becomes the new version, or
/// is retired. Returns what the person feels came of it.
pub fn rework(ctx: &ReducerContext, actor: u32, name: &str, graph: &str, now: u64) -> String {
    let name = living_rules::normalize::routine_name(name);
    if name == living_rules::normalize::routine_name(living_rules::graph::PLAN_ROUTINE) {
        return "Your plan is what you decide, not a habit to rework.".into();
    }
    if name == TOP_LEVEL {
        if graph == "retire" {
            return "You cannot live without any ways at all.".into();
        }
        let person = ctx.db.character().id().find(actor).map_or(false, |c| c.kind == "person");
        if person && !graph.trim_start().starts_with("{\"desires\"") {
            return "You could not settle on a new way of living: your top level has to weigh desires.".into();
        }
        let plan = ctx.db.brain().id().find(actor).map(|b| b.plan).unwrap_or_default();
        return match set_graph(ctx, actor, graph, &plan, "mind", now) {
            Ok(_) => "You reworked how you live: what you weigh and how.".into(),
            Err(e) => format!("You could not settle on a new way of living: {e}"),
        };
    }
    let edit = RoutineIn { name: name.clone(), graph: if graph == "retire" { String::new() } else { graph.to_string() } };
    match set_routines(ctx, actor, &[edit], "mind", now) {
        Ok(notes) => match notes.first() {
            Some(n) if n.contains(": ") => format!("You could not rework \"{name}\": {}", n.split_once(": ").map(|x| x.1).unwrap_or(n)),
            Some(n) if n.starts_with("revised") => format!("You reworked \"{name}\": now see how the new way goes."),
            Some(n) if n.starts_with("retired") => format!("You gave up \"{name}\"."),
            Some(_) => format!("You worked out a new way: \"{name}\"."),
            None => format!("There was no \"{name}\" to give up."),
        },
        Err(e) => format!("You could not rework \"{name}\": {e}"),
    }
}

/// A mind sets whom its character keeps track of as individuals (docs/ATTENTION_BUDGET.md §8): a
/// heed policy, `{"heed": [rules]}` or the bare list, validated as the authority reads it
/// (`heed::validate`); `"instinct"` (or null) returns the character to its species' instinct. A
/// refused policy leaves the one in force and records why, which the character's next think prompt
/// shows; that is written with `Ok`, since an `Err` would roll the record back (docs: reducers,
/// error handling). Only the character's controller may write it; it takes effect under `heed_on`.
#[spacetimedb::reducer]
pub fn mind_heed(ctx: &ReducerContext, actor: u32, policy: String) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    let me = authorize(ctx, actor)?;
    // A character a person plays keeps track with its player's eyes: nothing is kept (as
    // `mind_update` keeps no cue for one); the player side has its own input.
    if crate::combat::human(ctx, actor).is_some() {
        return Ok(());
    }
    let now = common::now_ms(ctx);
    let row = ctx.db.heed_policy().actor().find(actor);
    let parsed: Result<serde_json::Value, String> =
        if policy.len() > living_rules::heed::MAX_BYTES { Err(format!("the policy is {} bytes; at most {}", policy.len(), living_rules::heed::MAX_BYTES)) } else { serde_json::from_str(&policy).map_err(|e| format!("not JSON: {e}")) };
    if matches!(&parsed, Ok(serde_json::Value::Null)) || matches!(&parsed, Ok(serde_json::Value::String(s)) if s == "instinct") {
        ctx.db.heed_policy().actor().delete(actor);
        return Ok(());
    }
    let verdict = parsed.and_then(|v| crate::heed::validate(ctx, &me, &v, now).map(|(_, notes)| notes));
    let next = match verdict {
        Ok(notes) => {
            // Kept as the mind wrote it (the authority reads it with the same lenient parser).
            let v: serde_json::Value = serde_json::from_str(&policy).unwrap_or_default();
            let rules = match &v {
                serde_json::Value::Array(_) => v.clone(),
                _ => v.get("heed").cloned().unwrap_or_default(),
            };
            HeedPolicy { actor, policy: serde_json::json!({ "heed": rules }).to_string(), written_ms: now, notes: if notes.is_empty() { String::new() } else { serde_json::json!(notes).to_string() }, refusal: String::new(), refused_ms: 0 }
        }
        Err(reason) => {
            let old = row.clone().unwrap_or(HeedPolicy { actor, policy: String::new(), written_ms: 0, notes: String::new(), refusal: String::new(), refused_ms: 0 });
            HeedPolicy { refusal: reason, refused_ms: now, ..old }
        }
    };
    if row.is_some() {
        ctx.db.heed_policy().actor().update(next);
    } else {
        ctx.db.heed_policy().insert(next);
    }
    Ok(())
}

/// A mind edits its character's routines (one or a few at a time).
#[spacetimedb::reducer]
pub fn mind_routines(ctx: &ReducerContext, actor: u32, routines: Vec<RoutineIn>) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    authorize(ctx, actor)?;
    let now = common::now_ms(ctx);
    let notes = set_routines(ctx, actor, &routines, "mind", now)?;
    let rejected: Vec<&String> = notes.iter().filter(|n| n.contains(": ")).collect();
    if !rejected.is_empty() {
        if let Some(c) = ctx.db.character().id().find(actor) {
            let at = ctx.db.body().id().find(actor).map(|b| common::pos(&b, now)).unwrap_or((0.0, 0.0));
            perceive::percept(ctx, &c, now, "self", actor, 0, at, format!("Some of your routines could not be kept: {}", rejected.iter().map(|s| s.as_str()).collect::<Vec<_>>().join("; ")), 0.5);
        }
    }
    Ok(())
}

pub fn set_graph(ctx: &ReducerContext, actor: u32, graph: &str, plan: &str, source: &str, now: u64) -> Result<u32, String> {
    let g = living_rules::graph::parse(graph)?;
    // A delegated leaf only where its law holds, and never for a character a person plays.
    if let Some(why) = crate::delegation::refuse_delegate(ctx, actor, &g.root) {
        return Err(why);
    }
    let kind = ctx.db.character().id().find(actor).map(|c| c.kind).unwrap_or_default();
    // The body decides what a graph may ask of it.
    if let Some(sp) = common::species(&kind) {
        for skill in living_rules::graph::skills_used(&g.root) {
            if skill == "say" && !sp.speaks || skill != "say" && !sp.allows(&skill) {
                return Err(format!("a {kind} cannot {skill}"));
            }
        }
    }
    let revision = ctx.db.brain().id().find(actor).map(|b| b.revision + 1).unwrap_or(1);
    let row = Brain { id: actor, graph: g.to_json(), revision, plan: clip(plan, 600), source: source.into(), installed_ms: now };
    if ctx.db.brain().id().find(actor).is_some() {
        ctx.db.brain().id().update(row);
    } else {
        ctx.db.brain().insert(row);
    }
    if let Some(mut st) = ctx.db.mind_state().id().find(actor) {
        st.revision = revision;
        st.cursors.clear();
        st.marks.retain(|m| m.node >= crate::marks::KEPT_FROM && m.node < crate::marks::REFLECT_MARK);
        st.last = None;
        st.active.clear();
        st.fails = 0;
        if source == "mind" {
            st.deliberated_ms = now;
        }
        ctx.db.mind_state().id().update(st);
    }
    if let Some(mut a) = ctx.db.activity().id().find(actor) {
        // A deliberate act in progress stays the act it is; graph work becomes an orphan the
        // new graph may adopt.
        if a.node != ACT {
            a.node = ORPHAN;
        }
        a.revision = revision;
        ctx.db.activity().id().update(a);
    }
    common::wake(ctx, actor);
    crate::latency::nav(ctx, actor, "graph_installed", u64::from(revision), format_args!("{source}"));
    Ok(revision)
}

/// Remove what the deliberation that read the request as of `seen_ms` considered. Reasons
/// that arrived later stay pending, except, when a new plan is installed (`new_plan`), those
/// about the old plan failing that piled up while the mind was thinking (they re-triggered
/// thinking at once, every few seconds). A reason the prompt contained never stays: before
/// 2026-11-11 it did whenever anything arrived during the call, and plan-finished churn kept
/// one feeling the reason of dozens of thoughts.
///
/// What stays is handed on now, so its scene is taken now: the next prompt shows what the
/// character perceives when the mind can next think, beside the experiences up to then. Before
/// 2026-11-12 it kept the scene of when its last reason arrived, which can be a whole model call
/// old: Gwil in fs1n was told "right now" that a stranger stood 1.2 m away, beside his own later
/// hail of that stranger as a far figure 28 m off, and thought the stranger had come up to him
/// (docs/PERCEPTION.md, "One moment per prompt").
fn clear_deliberation(ctx: &ReducerContext, actor: u32, seen_ms: u64, new_plan: bool) {
    if let Some(mut d) = ctx.db.deliberation().actor().find(actor) {
        let rest = if d.updated_ms <= seen_ms { None } else { living_rules::reasons::consume(&d.reason, &d.arrived, seen_ms, new_plan) };
        match rest {
            None => {
                ctx.db.deliberation().actor().delete(actor);
            }
            Some((reason, arrived)) => {
                let now = common::now_ms(ctx);
                d.reason = reason;
                d.arrived = arrived;
                d.scene = perceive::scene_json(ctx, actor, now);
                d.updated_ms = d.updated_ms.max(now);
                ctx.db.deliberation().actor().update(d);
            }
        }
    }
}

/// When the fast lane last changed the character's plan (`mind_state.marks`; kept by `set_graph`;
/// every range in `marks`).
use crate::marks::FAST_MARK;

/// A slow deliberation that read its request before the fast lane's last patch keeps the
/// patched `combat` branch: the authority splices it in by label (docs/FAST_LANE.md). A later
/// decision, which saw the patch in its prompt, replaces it as any other part of the plan.
fn keep_fast_branch(ctx: &ReducerContext, actor: u32, graph: String, seen_ms: u64) -> String {
    let patched_ms = ctx.db.mind_state().id().find(actor).and_then(|st| st.marks.iter().find(|m| m.node == FAST_MARK).map(|m| m.at_ms));
    if !patched_ms.is_some_and(|at| at > seen_ms) {
        return graph;
    }
    let current = ctx.db.brain().id().find(actor).and_then(|b| serde_json::from_str::<serde_json::Value>(&b.graph).ok());
    let (Some(node), Ok(incoming)) = (current.as_ref().and_then(|g| living_rules::graph::branch_of(g, "combat")), serde_json::from_str::<serde_json::Value>(&graph)) else { return graph };
    living_rules::graph::patch_branch(incoming, "combat", node).to_string()
}

/// The fast lane's answer (docs/FAST_LANE.md) to the request issued at `asked_ms`: the
/// character's `combat` branch rewritten (`target` "combat"), or one of its own routines
/// (`routine:<name>`; never a new one). Authorised as `mind_install` is: only the character's
/// controller may call it, so a character a person plays, or anyone else's, is refused. The plan
/// check: it lands only if the graph installed when the request was issued is still installed;
/// otherwise nothing changes and the refusal is kept as a `fast` thought ("refused: …"). Either
/// way the request's turn ends (`fast::answered`). It does not count as having thought
/// (`think_min_s`), and a committed move under way runs its course.
#[spacetimedb::reducer]
pub fn mind_patch(ctx: &ReducerContext, actor: u32, target: String, graph: String, asked_ms: u64, thought: ThoughtIn) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    let c = authorize(ctx, actor)?;
    crate::latency::fast(ctx, actor, "patch_enter", asked_ms, format_args!(""));
    if !c.alive {
        return Err("character is dead".into());
    }
    let now = common::now_ms(ctx);
    let Some(ask) = ctx.db.fast_ask().actor().find(actor).filter(|r| r.issued_ms == asked_ms && asked_ms != 0) else {
        return Err("no fast re-plan was asked of this character".into());
    };
    let refuse = |why: String| {
        crate::latency::fast(ctx, actor, "patch_refused", asked_ms, format_args!(""));
        common::diag(|| "fast:refused", 1);
        add_thought(ctx, actor, ThoughtIn { kind: "fast".into(), summary: format!("refused: {why}"), ..thought.clone() }, now);
        crate::fast::answered(ctx, actor, asked_ms, now);
        Ok(())
    };
    let Some(b) = ctx.db.brain().id().find(actor) else { return refuse("there is no plan to change".into()) };
    if b.installed_ms != ask.base_ms {
        return refuse("the plan changed since it was asked".into());
    }
    if target == "combat" {
        let (Ok(current), Ok(branch)) = (serde_json::from_str::<serde_json::Value>(&b.graph), serde_json::from_str::<serde_json::Value>(&graph)) else {
            return refuse("not a graph".into());
        };
        let patched = living_rules::graph::patch_branch(current, "combat", branch);
        if let Err(e) = set_graph(ctx, actor, &patched.to_string(), &b.plan, "fast", now) {
            return refuse(format!("rejected graph: {e}"));
        }
    } else if let Some(name) = target.strip_prefix("routine:") {
        let name = living_rules::normalize::routine_name(name);
        let Some(mut r) = ctx.db.routine().actor().filter(actor).find(|x| living_rules::normalize::routine_name(&x.name) == name) else {
            return refuse(format!("it has no routine called {name}"));
        };
        let g = match living_rules::graph::parse(&graph) {
            Ok(g) => g,
            Err(e) => return refuse(format!("rejected routine {name}: {e}")),
        };
        if let Some(why) = crate::delegation::refuse_delegate(ctx, actor, &g.root) {
            return refuse(format!("rejected routine {name}: {why}"));
        }
        if let Some(sp) = common::species(&c.kind) {
            if let Some(bad) = living_rules::graph::skills_used(&g.root).into_iter().find(|s| if s == "say" { !sp.speaks } else { !sp.allows(s) }) {
                return refuse(format!("a {} cannot {bad}", c.kind));
            }
        }
        ctx.db.routine_stat().id().delete(r.id);
        r.graph = g.to_json();
        r.revision += 1;
        r.source = "fast".into();
        r.updated_ms = now;
        ctx.db.routine().id().update(r);
        // Recompile the plan with its routines, as the fast lane (not counted as thinking).
        if let Err(e) = set_graph(ctx, actor, &b.graph, &b.plan, "fast", now) {
            return Err(e);
        }
    } else {
        return refuse(format!("it may change its combat branch or a routine of its own, not {target}"));
    }
    if let Some(mut st) = ctx.db.mind_state().id().find(actor) {
        st.marks.retain(|m| m.node != FAST_MARK);
        st.marks.push(crate::tables::Mark { node: FAST_MARK, at_ms: now });
        ctx.db.mind_state().id().update(st);
    }
    crate::latency::fast(ctx, actor, "patch_installed", asked_ms, format_args!(""));
    common::diag(|| "fast:installed", 1);
    add_thought(ctx, actor, ThoughtIn { kind: "fast".into(), ..thought }, now);
    crate::fast::answered(ctx, actor, asked_ms, now);
    Ok(())
}

/// The fast lane served the request issued at `asked_ms` without a change (the reply kept the
/// plan, failed, timed out, or the character was off stage): its turn ends. A thought with a
/// kind is kept. Only for an open request: a body its person controls never has one.
#[spacetimedb::reducer]
pub fn mind_fast_done(ctx: &ReducerContext, actor: u32, asked_ms: u64, thought: ThoughtIn) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    authorize(ctx, actor)?;
    if !ctx.db.fast_ask().actor().find(actor).is_some_and(|r| r.issued_ms == asked_ms && asked_ms != 0) {
        return Err("no fast re-plan was asked of this character".into());
    }
    let now = common::now_ms(ctx);
    crate::latency::fast(ctx, actor, "fast_done", asked_ms, format_args!(""));
    common::diag(|| "fast:kept", 1);
    if !thought.kind.is_empty() {
        add_thought(ctx, actor, thought, now);
    }
    crate::fast::answered(ctx, actor, asked_ms, now);
    Ok(())
}

/// Deliver a deliberation result: a new behavior graph, optional speech and a thought log entry.
#[spacetimedb::reducer]
pub fn mind_install(ctx: &ReducerContext, actor: u32, graph: String, plan: String, say: String, say_to: u32, seen_ms: u64, thought: ThoughtIn) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    // To retire (mind-say-way, 2026-11-12): the mind service installs through
    // `mind_install_way`. Kept, signature unchanged, for a module update that leaves an older
    // mind service connected, and for the admin harness. Its line is always said, and a refused
    // line is dropped without a word, as it always was.
    install(ctx, actor, graph, plan, say, say_to, "say", seen_ms, thought, false)
}

/// `mind_install` whose line names its way of speaking (`speech_card.name`; "" is `say`), as a
/// talk turn's `mind_say` does (mind-say-way, docs/COMMUNICATION.md §18). The line goes to
/// `speech::speak` with that way: the same reach, gaps and refusals as every way, for every
/// controller. A refused line ("a whisper needs someone to whisper to", "too soon to call out
/// again: wait a few seconds") is not said and is told to the speaker in the rules' words; the
/// decision's graph, plan and thought stand.
#[allow(clippy::too_many_arguments)]
#[spacetimedb::reducer]
pub fn mind_install_way(ctx: &ReducerContext, actor: u32, graph: String, plan: String, say: String, say_to: u32, way: String, seen_ms: u64, thought: ThoughtIn) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    install(ctx, actor, graph, plan, say, say_to, &way, seen_ms, thought, true)
}

/// A decision delivered: its graph and plan installed, its thought kept, its line said in
/// `way` (or held, `heard_first_rethinks`). `tell`: a refused line is told to the speaker.
#[allow(clippy::too_many_arguments)]
fn install(ctx: &ReducerContext, actor: u32, graph: String, plan: String, say: String, say_to: u32, way: &str, seen_ms: u64, thought: ThoughtIn, tell: bool) -> Result<(), String> {
    let c = authorize(ctx, actor)?;
    if !c.alive {
        ctx.db.deliberation().actor().delete(actor);
        return Err("character is dead".into());
    }
    let now = common::now_ms(ctx);
    clear_deliberation(ctx, actor, seen_ms, true);
    let graph = keep_fast_branch(ctx, actor, graph, seen_ms);
    if let Err(e) = set_graph(ctx, actor, &graph, &plan, "mind", now) {
        add_thought(ctx, actor, ThoughtIn { kind: "error".into(), summary: format!("rejected graph: {e}"), ..thought }, now);
        return Err(e);
    }
    let since = decided_since(seen_ms, &thought, now);
    add_thought(ctx, actor, thought, now);
    if !say.trim().is_empty() {
        match heard_first(ctx, actor, say_to, since) {
            Some(heard) => crate::speech::held_for_another(ctx, actor, say_to, &say, &heard, now),
            None => {
                if let Err(why) = crate::speech::speak(ctx, actor, &say, say_to, way, now) {
                    if tell {
                        crate::speech::unsaid_refused(ctx, actor, say_to, &say, &why, now);
                    }
                }
            }
        }
    }
    Ok(())
}

/// When the decision being delivered last read what it perceived: its request's scene
/// (`seen_ms`), or when its model calls began (`now` less their latency), whichever is later.
/// What arrived after that was not in front of it.
fn decided_since(seen_ms: u64, thought: &ThoughtIn, now: u64) -> u64 {
    seen_ms.max(now.saturating_sub(thought.latency_ms as u64))
}

/// Under `heard_first_rethinks`: a line another said to `to` that the speaker heard after its
/// decision read its scene (first-sight-crowd).
fn heard_first(ctx: &ReducerContext, actor: u32, to: u32, since: u64) -> Option<Experience> {
    if to == 0 || !common::laws(ctx).heard_first_rethinks {
        return None;
    }
    crate::speech::addressed_by_another(ctx, actor, to, since)
}

/// Answer without changing behavior: speak, log the thought, clear what was considered.
/// A conversation turn (`thought.kind == "talk"`) is not a deliberation: it leaves pending
/// deliberation reasons and the deliberation clock alone, so talking never displaces or
/// postpones thinking about what to do.
#[spacetimedb::reducer]
pub fn mind_say(ctx: &ReducerContext, actor: u32, say: String, say_to: u32, way: String, seen_ms: u64, thought: ThoughtIn) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    let c = authorize(ctx, actor)?;
    if !c.alive {
        return Err("character is dead".into());
    }
    let now = common::now_ms(ctx);
    let talk = thought.kind == "talk";
    if thought.kind != "talk" {
        clear_deliberation(ctx, actor, seen_ms, true);
        if let Some(mut st) = ctx.db.mind_state().id().find(actor) {
            st.deliberated_ms = now;
            ctx.db.mind_state().id().update(st);
        }
    }
    // A deliberation's line (not a conversation turn's) waits when another addressed its
    // listener after the decision read its scene (`heard_first_rethinks`).
    let held = if thought.kind != "talk" && !say.trim().is_empty() { heard_first(ctx, actor, say_to, decided_since(seen_ms, &thought, now)) } else { None };
    add_thought(ctx, actor, thought, now);
    if let Some(heard) = held {
        crate::speech::held_for_another(ctx, actor, say_to, &say, &heard, now);
    } else if !say.trim().is_empty() {
        // A conversation turn's refused line is the reducer's error, as before. A deliberation's
        // (since mind-say-way, when it may name a way) is told to the speaker, and the decision's
        // thought stands, as `mind_install_way` does.
        match crate::speech::speak(ctx, actor, &say, say_to, &way, now) {
            Err(why) if !talk => crate::speech::unsaid_refused(ctx, actor, say_to, &say, &why, now),
            r => r?,
        }
    }
    Ok(())
}

/// Deliberate acts decided by a mind (in a deliberation or a conversation turn): each a
/// `do` node (`{"do": "conceive", "target": {"id": 6}}`), carried out once, in order, by the
/// same skill rules as graph leaves, outside the behavior graph. The outcome of each comes
/// back as an experience. `source` says where it was decided (e.g. "deliberate", "talk"). They
/// wait for the act in progress to end, or, under the `mind_act_replaces` law, replace it as a
/// player's command does (`acts::submit_mind`).
#[spacetimedb::reducer]
pub fn mind_act(ctx: &ReducerContext, actor: u32, acts: Vec<String>, source: String) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    require_live_controller(ctx, actor)?;
    crate::latency::nav(ctx, actor, "mind_act", 0, format_args!(""));
    let now = common::now_ms(ctx);
    crate::acts::spend_input(ctx, actor, now)?;
    crate::acts::submit_mind(ctx, actor, &acts, &source, now);
    Ok(())
}

/// Commit the same acts and experience feedback as the reducer, and return synchronous
/// refusals to the controlling caller. A refused act is a committed outcome.
#[spacetimedb::procedure]
pub fn mind_act_checked(ctx: &mut spacetimedb::ProcedureContext, actor: u32, acts: Vec<String>, source: String) -> Result<Vec<Option<String>>, String> {
    ctx.try_with_tx(|tx| {
        crate::floor::ready(tx)?;
        require_live_controller(tx, actor)?;
        let now = common::now_ms(tx);
        crate::acts::spend_input(tx, actor, now)?;
        Ok(crate::acts::submit_checked(tx, actor, &acts, &source, now))
    })
}

fn require_live_controller(ctx: &ReducerContext, actor: u32) -> Result<(), String> {
    if !authorize(ctx, actor)?.alive {
        return Err("character is dead".into());
    }
    Ok(())
}

/// Where the character stands now, for its talk turn's places (talk-places, docs/COMMUNICATION.md
/// §20): written to its `standing` row, which the mind service reads. Only the character's
/// controller may ask.
#[spacetimedb::reducer]
pub fn mind_where(ctx: &ReducerContext, actor: u32) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    authorize(ctx, actor)?;
    let now = common::now_ms(ctx);
    let b = ctx.db.body().id().find(actor).ok_or("no body")?;
    let (x, y) = common::pos(&b, now);
    let row = Standing { actor, x, y, at_ms: now };
    if ctx.db.standing().actor().find(actor).is_some() {
        ctx.db.standing().actor().update(row);
    } else {
        ctx.db.standing().insert(row);
    }
    Ok(())
}

/// Where the character stands and moves, and how it perceives `other` (someone it is answering),
/// for its talk turn's frame (reply-timing, docs/COMMUNICATION.md): returned to the controller
/// alone (a procedure's answer is not broadcast) and written nowhere. What it perceives of the
/// other is its own sensing (`perception::Sensing`, the scene's): their distance and way when
/// it sees them and can make them out, where the sound is when it only hears them, nothing when
/// neither. Only the character's controller may ask.
#[spacetimedb::procedure]
pub fn mind_reach(ctx: &mut spacetimedb::ProcedureContext, actor: u32, other: u32) -> Result<Reach, String> {
    ctx.try_with_tx(|tx| {
        crate::floor::ready(tx)?;
        authorize(tx, actor)?;
        Ok(reach(tx, actor, other, common::now_ms(tx)))
    })
}

/// [`mind_reach`]'s answer.
fn reach(ctx: &ReducerContext, actor: u32, other: u32, now: u64) -> Reach {
    let (Some(me), Some(b)) = (ctx.db.character().id().find(actor), ctx.db.body().id().find(actor)) else { return Reach::default() };
    let at = common::pos(&b, now);
    let mut r = Reach { x: at.0, y: at.1, ..Default::default() };
    let moving = (b.vx != 0.0 || b.vy != 0.0) && now < b.next_ms;
    if moving {
        r.speed = (b.vx * b.vx + b.vy * b.vy).sqrt();
    }
    if let Some(a) = ctx.db.activity().id().find(actor) {
        r.doing = a.label;
    }
    if let Some(s) = ctx.db.steer().id().find(actor).filter(|s| s.goal == crate::motion::GOAL_POINT) {
        (r.goal, r.gx, r.gy) = (true, s.gx, s.gy);
    }
    let other = crate::far::resolve(ctx, actor, other);
    let Some(them) = ctx.db.character().id().find(other).filter(|c| c.alive && c.id != actor) else { return r };
    match crate::perception::Sensing::new(ctx, actor, at, now).sensed_id(ctx, now, other) {
        // Under heed, someone in the character's throng is not perceived as them (nothing when off).
        Some((_, true)) if crate::heed::masked(ctx, &me, other, now) => return r,
        Some((c, true)) => {
            // A figure too far away to make out is not known to be them (far-label).
            let seen = crate::perception::project(ctx, &me, &them, now);
            if them.kind == "person" && seen.name.is_empty() && seen.label == living_rules::script::FAR_PERSON {
                return r;
            }
            r.other = "seen".into();
            r.other_m = c.dist.round();
            r.other_where = common::direction(at, c.pos).to_string();
            if r.speed > 0.0 && c.dist > 0.5 {
                let off = living_rules::steer::wrap((c.pos.1 - at.1).atan2(c.pos.0 - at.0) - common::heading_at(&b, now)).abs();
                r.toward = if off < std::f32::consts::FRAC_PI_3 {
                    1
                } else if off > 2.0 * std::f32::consts::FRAC_PI_3 {
                    -1
                } else {
                    0
                };
            }
        }
        Some((c, false)) => {
            let laws = common::laws(ctx);
            let band = living_rules::sight::heard_band(c.dist, laws.heard_near_m, laws.heard_close_m);
            let (_, wh, far) = living_rules::sight::heard_words("person", at, common::facing_at(&b, now), c.pos, band);
            r.other = "heard".into();
            r.other_where = format!("{wh}; {far}");
        }
        None => {}
    }
    r
}

/// Give up on a pending deliberation (e.g. model failure), logging why.
#[spacetimedb::reducer]
pub fn mind_skip(ctx: &ReducerContext, actor: u32, seen_ms: u64, thought: ThoughtIn) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    authorize(ctx, actor)?;
    let now = common::now_ms(ctx);
    clear_deliberation(ctx, actor, seen_ms, false);
    if let Some(mut st) = ctx.db.mind_state().id().find(actor) {
        st.deliberated_ms = now;
        ctx.db.mind_state().id().update(st);
    }
    add_thought(ctx, actor, thought, now);
    Ok(())
}

/// Cache judgments the character's mind refreshed (Jev). Upserted by question; a character
/// holds at most `JUDGED_PER_ACTOR`. Only the character's controller may write them.
#[spacetimedb::reducer]
pub fn mind_judged(ctx: &ReducerContext, actor: u32, items: Vec<JudgedIn>) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    authorize(ctx, actor)?;
    let now = common::now_ms(ctx);
    for j in items.into_iter().take(JUDGED_PER_ACTOR) {
        let q = j.q.trim().to_lowercase();
        if q.is_empty() || q.len() > 64 || !j.value.is_finite() {
            return Err("judged: q must be 1..=64 bytes and value finite".into());
        }
        let expires_ms = now + j.ttl_ms.min(600_000);
        let choice: String = j.choice.chars().take(64).collect();
        match ctx.db.judged().actor().filter(actor).find(|x| x.q == q) {
            Some(mut row) => {
                row.value = j.value;
                row.choice = choice;
                row.expires_ms = expires_ms;
                row.updated_ms = now;
                ctx.db.judged().id().update(row);
            }
            None => {
                if ctx.db.judged().actor().filter(actor).count() >= JUDGED_PER_ACTOR {
                    return Err(format!("judged: at most {JUDGED_PER_ACTOR} per character"));
                }
                ctx.db.judged().insert(Judged { id: 0, actor, q, value: j.value, choice, expires_ms, updated_ms: now });
            }
        }
    }
    Ok(())
}

/// Record that the mind has integrated this character's experiences up to `upto`; the
/// integrated experiences are removed (the inbox is transactional).
#[spacetimedb::reducer]
pub fn mind_consolidated(ctx: &ReducerContext, actor: u32, upto: u64) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    authorize(ctx, actor)?;
    let now = common::now_ms(ctx);
    // A character a person plays keeps its rows: the person sees what it lived while they
    // were away (its window still holds only the last 400).
    if !crate::presence::played(ctx, actor) {
        let done: Vec<u64> = ctx.db.experience().observer().filter(actor).filter(|e| e.id <= upto).map(|e| e.id).collect();
        if !done.is_empty() {
            crate::perceive::forget_exp_cache(ctx, actor);
        }
        for id in done {
            ctx.db.experience().id().delete(id);
        }
        // Who heard the lines it integrated goes with them.
        for line in ctx.db.line_heard().speaker().filter(actor).filter(|h| h.line <= upto).map(|h| h.line).collect::<Vec<_>>() {
            crate::speech::forget_line(ctx, line);
        }
    }
    let row = MindCursor { actor, upto, updated_ms: now };
    match ctx.db.mind_cursor().actor().find(actor) {
        Some(c) if c.upto >= upto => {}
        Some(_) => {
            ctx.db.mind_cursor().actor().update(row);
        }
        None => {
            ctx.db.mind_cursor().insert(row);
        }
    }
    Ok(())
}

/// Whether a mind's character means to fight people (relation-fight, docs/WORLD_RULES.md "Whom one
/// fights"), from its reply's `fight` on a relation: `enemy`, `spare`, or "" to take it back. Only the
/// character's own mind (its controller) says it, and never for a character a person plays: there
/// only the person's own acts do (a blow at someone, `act::damage`). At most 32 at a time, each of
/// a living person other than itself; a word other than those is refused with the reason, and
/// nothing is written.
#[spacetimedb::reducer]
pub fn mind_fight(ctx: &ReducerContext, actor: u32, fights: Vec<FightIn>) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    authorize(ctx, actor)?;
    if crate::presence::played(ctx, actor) {
        return Err("a person plays this character: only their own acts say whom it fights".into());
    }
    if fights.len() > 32 {
        return Err(format!("at most 32 at a time, not {}", fights.len()));
    }
    for f in &fights {
        if !matches!(f.fight.as_str(), "enemy" | "spare" | "") {
            return Err(format!("fight is enemy, spare or empty, not {:?}", f.fight));
        }
        if f.other == actor {
            return Err("not toward oneself".into());
        }
        if !ctx.db.character().id().find(f.other).is_some_and(|c| c.kind == "person") {
            return Err(format!("{} is not a person", f.other));
        }
    }
    let now = common::now_ms(ctx);
    for f in fights {
        set_fight(ctx, actor, f.other, &f.fight, "mind", now);
    }
    Ok(())
}

/// Write (or with "" remove) whether `actor` means to fight `other`; no write when it says so already.
pub fn set_fight(ctx: &ReducerContext, actor: u32, other: u32, fight: &str, by: &str, now: u64) {
    let old = ctx.db.relation_fight().by_pair().filter((actor, other)).next();
    match (old, fight) {
        (None, "") => {}
        (Some(o), "") => {
            ctx.db.relation_fight().id().delete(o.id);
        }
        (Some(o), f) if o.fight == f && o.by == by => {}
        (Some(o), f) => {
            ctx.db.relation_fight().id().update(RelationFight { fight: f.into(), by: by.into(), updated_ms: now, ..o });
        }
        (None, f) => {
            ctx.db.relation_fight().insert(RelationFight { id: 0, actor, other, fight: f.into(), by: by.into(), updated_ms: now });
        }
    }
}

/// Project consolidated mind state: persona, relations, beliefs, judgments, places.
#[spacetimedb::reducer]
pub fn mind_update(ctx: &ReducerContext, actor: u32, update: MindUpdate) -> Result<(), String> {
    crate::floor::ready(ctx)?;
    let who = authorize_projection(ctx, actor)?;
    let now = common::now_ms(ctx);
    if update.replace {
        let keep: Vec<u32> = update.relations.iter().map(|r| r.other).collect();
        for r in ctx.db.relation().actor().filter(actor).filter(|r| !keep.contains(&r.other)).map(|r| r.id).collect::<Vec<_>>() {
            ctx.db.relation().id().delete(r);
        }
        let keep: Vec<String> = update.judgments.iter().map(|j| j.key.trim().to_lowercase()).collect();
        for j in ctx.db.judgment().actor().filter(actor).filter(|j| !keep.contains(&j.key.to_lowercase())).map(|j| j.id).collect::<Vec<_>>() {
            ctx.db.judgment().id().delete(j);
        }
        // Given places (world facts its starting ways walk to: work, square, a known way's
        // stages) stay whether or not the mind names them.
        let keep: Vec<String> = update.places.iter().map(|p| p.name.trim().to_lowercase()).collect();
        for p in ctx.db.place().actor().filter(actor).filter(|p| !p.given && !keep.contains(&p.name.to_lowercase())).map(|p| p.id).collect::<Vec<_>>() {
            ctx.db.place().id().delete(p);
        }
    }
    if let Some(p) = update.persona {
        let old = ctx.db.persona().id().find(actor);
        let version = old.as_ref().map(|p| p.version + 1).unwrap_or(1);
        let keep = p.pastimes.is_empty() && p.calling.trim().is_empty();
        let (pastimes, calling) = match (&old, keep) {
            (Some(o), true) => (o.pastimes.clone(), o.calling.clone()),
            _ => (p.pastimes.iter().take(6).map(|v| clip(v, 120)).collect(), clip(&p.calling, 200)),
        };
        let row = Persona {
            id: actor,
            narrative: clip(&p.narrative, 2_000),
            values: p.values.iter().take(8).map(|v| clip(v, 120)).collect(),
            goals: p.goals.iter().take(8).map(|v| clip(v, 200)).collect(),
            traits: clip(&p.traits, 1_000),
            mood: clip(&p.mood, 120),
            version,
            updated_ms: now,
            pastimes,
            calling,
        };
        common::invalidate_traits(ctx, actor);
        if ctx.db.persona().id().find(actor).is_some() {
            ctx.db.persona().id().update(row);
        } else {
            ctx.db.persona().insert(row);
        }
    }
    let me = ctx.db.character().id().find(actor);
    for r in update.relations.into_iter().take(32) {
        let Some(other) = ctx.db.character().id().find(r.other).filter(|_| r.other != actor) else { continue };
        // "Stranger" is not a feeling about someone whose name one knows (family, one's
        // community, an introduction: `perception::knows_name`): a mind that took a neighbour
        // too far away to make out for a stranger does not write it (far-label, docs/STRANGERS.md).
        if r.label.to_lowercase().contains("stranger") && me.as_ref().is_some_and(|m| crate::perception::knows_name(ctx, m, &other)) {
            log::info!("mind_update #{actor}: relation \"{}\" to #{} not written: #{actor} knows their name", r.label, r.other);
            continue;
        }
        let existing = ctx.db.relation().by_pair().filter((actor, r.other)).next();
        let row = Relation {
            id: existing.as_ref().map(|e| e.id).unwrap_or(0),
            actor,
            other: r.other,
            trust: r.trust.clamp(-100.0, 100.0),
            affinity: r.affinity.clamp(-100.0, 100.0),
            label: clip(&r.label, 60),
            note: clip(&r.note, 300),
            updated_ms: now,
        };
        if existing.is_some() {
            ctx.db.relation().id().update(row);
        } else {
            ctx.db.relation().insert(row);
        }
    }
    if let Some(beliefs) = update.beliefs {
        for id in ctx.db.belief().actor().filter(actor).map(|b| b.id).collect::<Vec<_>>() {
            ctx.db.belief().id().delete(id);
        }
        for b in beliefs.into_iter().take(40) {
            ctx.db.belief().insert(Belief { id: 0, actor, about: clip(&b.about, 80), text: clip(&b.text, 300), confidence: b.confidence.clamp(0.0, 1.0), updated_ms: now });
        }
    }
    for j in update.judgments.into_iter().take(32) {
        let key = clip(j.key.trim(), 64);
        if key.is_empty() {
            continue;
        }
        let existing = ctx.db.judgment().actor().filter(actor).find(|x| x.key.eq_ignore_ascii_case(&key));
        let row = Judgment { id: existing.as_ref().map(|e| e.id).unwrap_or(0), actor, key, value: j.value.clamp(0.0, 1.0), why: clip(&j.why, 300), updated_ms: now };
        if existing.is_some() {
            ctx.db.judgment().id().update(row);
        } else {
            ctx.db.judgment().insert(row);
        }
    }
    for p in update.places.into_iter().take(16) {
        let name = clip(p.name.trim(), 48);
        let w = common::world(ctx);
        if name.is_empty() || !(0.0..w.width as f32).contains(&p.x) || !(0.0..w.height as f32).contains(&p.y) {
            continue;
        }
        let existing = ctx.db.place().actor().filter(actor).find(|x| x.name.eq_ignore_ascii_case(&name));
        let row = Place { id: existing.as_ref().map(|e| e.id).unwrap_or(0), actor, name, x: p.x, y: p.y, given: existing.as_ref().is_some_and(|e| e.given) };
        if existing.is_some() {
            ctx.db.place().id().update(row);
        } else {
            ctx.db.place().insert(row);
        }
    }
    // A mind keeps at most 24 places of its own, beside the given ones.
    if ctx.db.place().actor().filter(actor).filter(|p| !p.given).count() > 24 {
        let mut ids: Vec<u64> = ctx.db.place().actor().filter(actor).filter(|p| !p.given).map(|p| p.id).collect();
        ids.sort_unstable();
        for id in &ids[..ids.len() - 24] {
            ctx.db.place().id().delete(*id);
        }
    }
    // Only a mind keeps attention cues: a character a person plays sees with the player's eyes,
    // so cues written for one (its player memory, or the player's own call) are not kept.
    if let Some(cues) = update.cues {
        let played = !who.ai || crate::presence::played(ctx, actor);
        set_cues(ctx, actor, if played { Vec::new() } else { cues }, now);
    }
    if let Some(t) = update.thought {
        add_thought(ctx, actor, t, now);
    }
    Ok(())
}

/// Replace `actor`'s attention cues with `cues` (at most `CUES_PER_ACTOR`, the first ones kept).
/// A cue the world cannot watch for is kept with its reason in `refused` and never matched, so
/// the mind is told why (its prompt lists the set) and the inspector shows it. A cue that is
/// unchanged keeps its row, its fires and its cooldowns.
pub fn set_cues(ctx: &ReducerContext, actor: u32, cues: Vec<CueIn>, now: u64) {
    let old: Vec<Cue> = ctx.db.cue().actor().filter(actor).collect();
    let mut kept: Vec<u64> = Vec::new();
    for c in cues.into_iter().take(CUES_PER_ACTOR) {
        let row = Cue {
            id: 0,
            actor,
            for_key: clip(c.for_key.trim(), 80),
            why: clip(c.why.trim(), 160),
            who_id: c.who_id,
            who: clip(c.who.trim(), 40).to_lowercase(),
            doing: clip(c.doing.trim(), 40).to_lowercase(),
            phase: clip(c.phase.trim(), 40).to_lowercase(),
            thing: clip(c.thing.trim(), 40).to_lowercase(),
            at: clip(c.at.trim(), 48),
            within: if c.within > 0.0 { c.within.min(48.0) } else { 20.0 },
            near_me: c.near_me.clamp(0.0, 256.0),
            refused: String::new(),
            fired: Vec::new(),
            fires: 0,
            set_ms: now,
            source: clip(&c.source, 120),
        };
        let refused = cue_refusal(ctx, actor, &row);
        let row = Cue { refused, ..row };
        let same = |o: &Cue| o.for_key == row.for_key && o.who_id == row.who_id && o.who == row.who && o.doing == row.doing && o.phase == row.phase && o.thing == row.thing && o.at.eq_ignore_ascii_case(&row.at) && o.within == row.within && o.near_me == row.near_me;
        match old.iter().find(|o| same(o) && !kept.contains(&o.id)) {
            Some(o) => {
                kept.push(o.id);
                if o.why != row.why || o.refused != row.refused || o.source != row.source {
                    ctx.db.cue().id().update(Cue { id: o.id, fired: o.fired.clone(), fires: o.fires, set_ms: o.set_ms, ..row });
                }
            }
            None => {
                let r = ctx.db.cue().insert(row);
                kept.push(r.id);
            }
        }
    }
    for o in old.into_iter().filter(|o| !kept.contains(&o.id)) {
        ctx.db.cue().id().delete(o.id);
    }
}

/// Why the world cannot watch for this cue (empty: it can). Only what perception reports can
/// be watched for, by type: a person or creature, what it is doing, a resource or structure,
/// near one of one's own places.
fn cue_refusal(ctx: &ReducerContext, actor: u32, c: &Cue) -> String {
    let sc = common::scripts(ctx);
    let creature = c.who_id != 0 || !c.who.is_empty();
    if !c.phase.is_empty() && living_rules::doing::Phase::parse(&c.phase).is_none() {
        let words: Vec<&str> = living_rules::doing::Phase::ALL.iter().map(|p| p.word()).collect();
        return format!("\"{}\" is not a phase one can see (one sees: {})", c.phase, words.join(", "));
    }
    if !c.for_key.starts_with("stance:") && !c.for_key.starts_with("project:") && !c.for_key.starts_with("goal:") {
        return "it serves no stance, project or goal".into();
    }
    if creature && !c.thing.is_empty() {
        return "it watches for a creature and a thing at once".into();
    }
    if !creature && c.thing.is_empty() && c.at.is_empty() {
        return "it names nothing to watch for".into();
    }
    if (!c.doing.is_empty() || !c.phase.is_empty()) && !creature {
        return "what is being done needs someone doing it".into();
    }
    if c.who_id != 0 {
        if c.who_id == actor {
            return "one does not watch for oneself".into();
        }
        let Some(other) = ctx.db.character().id().find(c.who_id) else { return format!("there is no one #{}", c.who_id) };
        let met = ctx.db.familiar().by_actor_thing().filter((actor, FAM_CREATURE | c.who_id as u64)).next().is_some()
            || ctx.db.relation().by_pair().filter((actor, c.who_id)).next().is_some()
            || ctx.db.character().id().find(actor).is_some_and(|me| crate::perception::knows_name(ctx, &me, &other));
        if !met {
            // Under `familiar_regard` a stranger seen long ago can be forgotten (familiar-cap):
            // what is true then is that one does not remember them, not that one never saw them.
            return if common::laws(ctx).familiar_regard { format!("you do not remember seeing #{}", c.who_id) } else { format!("you have never seen #{}", c.who_id) };
        }
    }
    if !c.who.is_empty() && c.who != "unknown" && !living_rules::catalog::CREATURES.iter().any(|k| *k == c.who) {
        return format!("\"{}\" is not a kind of creature", c.who);
    }
    if !c.thing.is_empty() && !sc.skills().resources.iter().chain(sc.skills().structures.iter()).any(|k| k.name == c.thing) {
        return format!("\"{}\" is not a kind of thing one sees", c.thing);
    }
    if !c.at.is_empty() && !ctx.db.place().actor().filter(actor).any(|p| p.name.eq_ignore_ascii_case(&c.at)) {
        return format!("you know no place called \"{}\"", c.at);
    }
    String::new()
}
