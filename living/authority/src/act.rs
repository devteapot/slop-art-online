//! Activities: starting skills, approaching targets, completing with Rhai effects,
//! damage, death and remains. Every outcome is reported back to the behavior node that
//! requested it (`mind_state.last`) and to perceiving witnesses.

use crate::motion::{self, Event, Goal, IDLE};
use crate::perceive::{self, percept, witnessed};
use crate::tables::*;
use crate::common::{self, dist, pos, NearCreature};
use living_rules::catalog;
use living_rules::combat::{Aim, Shape};
use living_rules::map::chunk_of;
use living_rules::script::{ActorFacts, Effect, SkillCtx, TargetFacts};
use living_rules::steer::Spacing;
use spacetimedb::rand::Rng;
use spacetimedb::{ReducerContext, Table};

pub const ORPHAN: u16 = u16::MAX;
/// Node of a deliberate act (decided by a mind or a player, outside the graph; see `acts.rs`).
pub const ACT: u16 = u16::MAX - 1;
/// Node of a player's direct skill input (`combat::use_skill`): held like an act against the
/// graph, but never walks into reach (out of reach is refused) and reports to no node.
pub const PLAYER: u16 = u16::MAX - 2;

/// Whether an activity holds the body against the behavior graph (a deliberate act or a
/// player's own move).
pub fn held(node: u16) -> bool {
    node == ACT || node == PLAYER
}
/// What a combat skill is, as the rules declare it (`<skill>_combat()`); `None` for others.
fn shape_of<'a>(sc: &'a living_rules::script::Scripts, skill: &str) -> Option<&'a Shape> {
    sc.combat(skill)
}

/// How a skill is aimed (`Aim::None` for anything that is not a combat skill).
fn aim_of(sc: &living_rules::script::Scripts, skill: &str) -> Aim {
    shape_of(sc, skill).map_or(Aim::None, |s| s.aim)
}

/// A trait of a combat skill (false for any other skill).
fn has(sc: &living_rules::script::Scripts, skill: &str, t: impl Fn(&Shape) -> bool) -> bool {
    shape_of(sc, skill).is_some_and(t)
}

/// How long a `follow` walks alongside its target.
// Marks (in `mind_state.marks`, kept across plan installs; every range in `marks`): when a
// character last yielded; spacing the story's record of an animal holding back from attacking a
// person; when a blow last landed on a character while it had yielded (the news of striking the
// yielded is told once a yield and attacker, from this, not from the victim's last hurt).
use crate::marks::{BALK_MARK, YIELD_MARK, YIELD_STRUCK_MARK};

/// When a character's mark `node` was last set, if it has one.
fn mark_at(ctx: &ReducerContext, id: u32, node: u16) -> Option<u64> {
    ctx.db.mind_state().id().find(id)?.marks.iter().find(|m| m.node == node).map(|m| m.at_ms)
}

/// Whether a blow by `hurt_by` at a yielded victim follows one that already landed on it since
/// its yield (`yield_at`), by the same attacker (`last_hurt_by`, the victim's last hurt): then it
/// is not news again. `struck_at` is when a blow last landed on it while yielded. A blow that
/// landed in the yield's own millisecond but before the yield (a tie in one tick, ordered by the
/// tick's coin) is not on the yielded: it sets no mark, and the next blow is the news. Before
/// (yield-news, 2026-11-23), the victim's last hurt was compared with the yield's time, so such a
/// blow counted as struck since the yield and the news was never told.
pub(crate) fn struck_since_yield(yield_at: Option<u64>, struck_at: Option<u64>, last_hurt_by: u32, hurt_by: u32) -> bool {
    matches!((yield_at, struck_at), (Some(y), Some(s)) if s >= y) && last_hurt_by == hurt_by
}

/// How long ago a character yielded (ms), if it has.
pub fn yielded_ago(ctx: &ReducerContext, id: u32, now: u64) -> Option<f32> {
    ctx.db.mind_state().id().find(id)?.marks.iter().find(|m| m.node == YIELD_MARK).map(|m| now.saturating_sub(m.at_ms) as f32)
}

/// Whether a character's yield still holds (the rules' `yield_ms`).
pub fn yielding(ctx: &ReducerContext, id: u32, kind: &str, now: u64) -> bool {
    yielded_ago(ctx, id, now).is_some_and(|ago| ago < common::scripts(ctx).num_of("yield_ms", kind, 20_000.0) as f32)
}

fn set_mark(ctx: &ReducerContext, id: u32, node: u16, now: u64) {
    if let Some(mut st) = ctx.db.mind_state().id().find(id) {
        st.marks.retain(|m| m.node != node);
        st.marks.push(Mark { node, at_ms: now });
        while st.marks.len() > 24 {
            st.marks.remove(0);
        }
        ctx.db.mind_state().id().update(st);
    }
}

/// An animal's attack on a person refused by the rules goes into the story (at most once a
/// minute per animal), so how often predators hold back can be counted.
fn balked(ctx: &ReducerContext, id: u32, target: &Resolved, why: &str, now: u64) {
    if target.class != 3 || target.kind != "person" || ctx.db.character().id().find(id).map_or(true, |c| c.kind == "person") {
        return;
    }
    if ctx.db.mind_state().id().find(id).map_or(true, |st| st.marks.iter().any(|m| m.node == BALK_MARK && now.saturating_sub(m.at_ms) < 60_000)) {
        return;
    }
    set_mark(ctx, id, BALK_MARK, now);
    let at = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    common::chronicle(ctx, now, "balk", id, target.id as u32, at, format!("{} held back from attacking {} ({why})", common::display(ctx, id), common::name_of(ctx, target.id as u32)));
}

/// Every skill stands still to be done, except those whose spec says `moving` (waiting, eating,
/// a call): they keep whatever motion the body has (a glide to a stop, a player's walk).
fn rooted(skill: &str) -> bool {
    !catalog::skill(skill).is_some_and(|k| k.moving)
}

/// A resolved target at the moment an action starts.
#[derive(Clone, Debug)]
pub struct Resolved {
    pub class: u8,
    pub id: u64,
    pub at: (f32, f32),
    pub kind: String,
    pub name: String,
}

/// Whether a resolved target is a kind of ground (a tile of grass or forest), not a place, a
/// point or a thing.
fn on_ground_kind(t: &Resolved) -> bool {
    t.class == 4 && t.id == 0 && living_rules::catalog::TERRAINS.contains(&t.kind.as_str())
}

impl Resolved {
    pub fn point(at: (f32, f32)) -> Self {
        Self { class: 4, id: 0, at, kind: "place".into(), name: String::new() }
    }
    pub fn none() -> Self {
        Self { class: 0, id: 0, at: (0.0, 0.0), kind: String::new(), name: String::new() }
    }
    fn to_ref(&self) -> TargetRef {
        TargetRef { class: self.class, id: self.id, x: self.at.0, y: self.at.1 }
    }
}

/// What the structures near a spot give it: a fire's warmth and a roof (light is
/// `common::lit_at`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Warmth {
    pub fire: bool,
    pub shelter: bool,
}

/// Whether a spot is near a fire and near a shelter (a house is both: a roof and a hearth). What
/// each kind does is the script's (its traits in `structures()`): a roof shelters within
/// `shelter_warmth`; a fire that needs no feeding warms within `fire_warmth` (a building with
/// one within `shelter_warmth`); a fire that burns fuel warms within its `burns.warmth` only
/// while lit (`lit_until_ms` ahead of now).
pub fn warmth(ctx: &ReducerContext, at: (f32, f32), now: u64) -> Warmth {
    let laws = common::laws(ctx);
    let sc = common::scripts(ctx);
    // Only what can warm or shelter, visited in place (battle-cheap path 3): remains and other
    // kinds that neither warm nor shelter add nothing, and the order does not matter. The
    // `warmth_check` law compares this with the full copy (`warmth_full`).
    let reach = sc.warmth_reach(&laws);
    if laws.warmth_check {
        let full = warmth_full(ctx, at, now);
        let w = warmth_visited(ctx, &sc, &laws, at, reach, now);
        common::diag(|| "warmth:checked", 1);
        if w != full {
            common::diag(|| "warmth:differed", 1);
            log::error!("warmth at ({:.1}, {:.1}): visited {w:?} differs from the full copy {full:?}", at.0, at.1);
        }
        return full;
    }
    warmth_visited(ctx, &sc, &laws, at, reach, now)
}

fn warmth_visited(ctx: &ReducerContext, sc: &living_rules::script::Scripts, laws: &living_rules::script::Laws, at: (f32, f32), reach: f32, now: u64) -> Warmth {
    let mut w = Warmth::default();
    for c in living_rules::map::chunks_around(at.0, at.1, reach) {
        for s in common::chunk_warming(ctx, c).iter() {
            let d = common::dist(at, (s.x, s.y));
            if d > reach {
                continue;
            }
            let t = sc.structure(&s.kind);
            if t.roof && d <= laws.shelter_warmth {
                w.shelter = true;
            }
            match &t.burns {
                Some(b) => {
                    if living_rules::fire::lit(s.lit_until_ms, now) {
                        w.fire |= d <= b.warmth;
                    }
                }
                None => {
                    let r = if t.roof { laws.shelter_warmth } else { laws.fire_warmth };
                    w.fire |= t.warms && d <= r;
                }
            }
        }
    }
    w
}

/// `warmth` as it was before battle-cheap: every structure in reach copied and sorted.
fn warmth_full(ctx: &ReducerContext, at: (f32, f32), now: u64) -> Warmth {
    let mut w = Warmth::default();
    let laws = common::laws(ctx);
    let sc = common::scripts(ctx);
    for (s, d) in common::structures_near(ctx, at, sc.warmth_reach(&laws)) {
        let t = sc.structure(&s.kind);
        if t.roof && d <= laws.shelter_warmth {
            w.shelter = true;
        }
        match &t.burns {
            Some(b) => {
                if living_rules::fire::lit(s.lit_until_ms, now) {
                    w.fire |= d <= b.warmth;
                }
            }
            None => {
                let reach = if t.roof { laws.shelter_warmth } else { laws.fire_warmth };
                w.fire |= t.warms && d <= reach;
            }
        }
    }
    w
}

/// Whether a structure is a fire burning now, and the fuel it holds (units; a fire that needs
/// no feeding always burns and holds none).
pub fn fire_state(ctx: &ReducerContext, s: &Structure, now: u64) -> (bool, f32) {
    let sc = common::scripts(ctx);
    let t = sc.structure(&s.kind);
    // The world row is read only for a fire that burns fuel, as before.
    let day_ms = if t.burns.is_some() { common::world(ctx).day_ms } else { 0 };
    t.fire_state(s.lit_until_ms, now, day_ms)
}

/// A fight is on while its blows come within this long of each other: a blow after a longer
/// gap is a new fight's first (`damage`), and the one who struck is no longer a fight's party
/// for `hurt_by_near`.
pub const FIGHT_MS: u64 = 30_000;

/// Whether the one who last hurt `id` is alive and within the `wake_reach` law of it, with the
/// fight still on (struck within `FIGHT_MS`): the fact `hurt_by_near` of the actor.
fn hurt_by_near(ctx: &ReducerContext, at: (f32, f32), hurt_by: u32, hurt_ago: Option<f32>, now: u64) -> bool {
    hurt_by != 0
        && hurt_ago.is_some_and(|ago| (ago as u64) <= FIGHT_MS)
        && ctx.db.character().id().find(hurt_by).is_some_and(|c| c.alive)
        && ctx.db.body().id().find(hurt_by).is_some_and(|b| dist(pos(&b, now), at) <= common::laws(ctx).wake_reach)
}

pub fn facts(ctx: &ReducerContext, id: u32, now: u64) -> ActorFacts {
    facts_reading(ctx, id, now, &Reads::all())
}

/// The facts the `rates` law reads (its plan), and the genes its answer is finished with per body
/// (`NeedLaw::rates`: hunger, energy and the genes; hunger and energy are always worked out):
/// what a needs recompute gives the law and finishes with (docs/COMBAT_PHASE.md step 3). The other
/// fields stay at their defaults; neither the law nor the finishing reads them.
pub fn rates_facts(ctx: &ReducerContext, id: u32, now: u64, plan: &living_rules::script::context::Plan) -> ActorFacts {
    let mut reads = Reads::of(plan);
    if !reads.all {
        let gene = living_rules::script::context::ACTOR.iter().position(|f| *f == "strength").expect("a gene field");
        reads.actor |= 1u64 << gene;
    }
    facts_reading(ctx, id, now, &reads)
}

/// `facts`, the costlier fields only when `reads` asks for them (left at their defaults).
fn facts_reading(ctx: &ReducerContext, id: u32, now: u64, reads: &Reads) -> ActorFacts {
    let at = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    facts_at(ctx, id, now, reads, at)
}

/// `facts_reading` for a body whose position now (`at`, read from its row in this transaction) the
/// caller already has.
fn facts_at(ctx: &ReducerContext, id: u32, now: u64, reads: &Reads, at: (f32, f32)) -> ActorFacts {
    let w = common::world(ctx);
    let ch = ctx.db.character().id().find(id);
    let kind = ch.as_ref().map(|c| c.kind.clone()).unwrap_or_default();
    let age = ch.as_ref().map(|c| common::age_days(c, &w, now)).unwrap_or(20.0);
    let (hp, hunger, energy, hurt_by, hurt_ago, (stamina, focus)) = ctx.db.vitals().id().find(id).map(|v| {
        let n = common::needs(&v, now);
        (n.hp, n.hunger, n.energy, v.hurt_by, (v.hurt_ms != 0).then(|| now.saturating_sub(v.hurt_ms) as f32), crate::breath::levels(&v, now))
    }).unwrap_or((0.0, 0.0, 0.0, 0, None, (0.0, 0.0)));
    let warm = if reads.actor("near_fire") || reads.actor("near_shelter") { warmth(ctx, at, now) } else { Warmth::default() };
    let genes = ["speed", "strength", "endurance", "vitality", "factor"].iter().any(|f| reads.actor(f));
    ActorFacts {
        id,
        kind,
        age,
        hp,
        hunger,
        energy,
        near_fire: warm.fire,
        near_shelter: warm.shelter,
        terrain: if reads.actor("terrain") { common::map(ctx).at(at.0, at.1).name().into() } else { String::new() },
        activity: ctx.db.activity().id().find(id).filter(|a| a.phase == 1).map(|a| a.skill).unwrap_or_default(),
        inv: if reads.actor("inv") { common::inv_list(ctx, id as u64) } else { Vec::new() },
        knows: if reads.actor("knows") { common::knows(ctx, id) } else { Vec::new() },
        stage: ch.as_ref().map(|c| common::stage_of(ctx, c, &w, now).name().to_string()).unwrap_or_else(|| "adult".into()),
        life: ch.as_ref().map(|c| common::life_of(ctx, &c.kind).fraction(age, common::pace(&w))).unwrap_or(0.3),
        genes: if genes { (*common::genes_of(ctx, id)).clone() } else { Default::default() },
        practice: Default::default(),
        kin_near: 0,
        pasture: 0.0,
        hurt_by,
        hurt_ago,
        hurt_by_near: reads.actor("hurt_by_near") && hurt_by_near(ctx, at, hurt_by, hurt_ago, now),
        yielded_ago: None,
        sensed: Vec::new(),
        bold: false,
        room: 0,
        community: 0,
        home: String::new(),
        lit: reads.actor("lit") && common::lit_at(ctx, at),
        stamina,
        focus,
        // One point lookup, only for a law that reads it (the conception check under
        // `conceive_needs_pair`).
        sex: if reads.actor("sex") { crate::sex::of(ctx, id).map(|s| s.name().to_string()).unwrap_or_default() } else { String::new() },
    }
}

/// The context for a law of a creature on the hot path (`senses`), with only the fields its
/// plan reads: a law that reads whether it is night and one item of the pack costs a clock read
/// and one inventory lookup, not a whole [`facts`].
pub fn law_ctx(ctx: &ReducerContext, id: u32, w: &World, now: u64, plan: &living_rules::script::context::Plan) -> SkillCtx {
    use living_rules::script::context::{Keys, ACTOR, TOP};
    let top = |f: &str| plan.top & (1 << TOP.iter().position(|t| *t == f).expect("a top-level field")) != 0;
    let mut c = SkillCtx { night: common::night(ctx, w, now), dark: common::dark(ctx, w, now), ..Default::default() };
    if top("hour") {
        c.hour = common::hour(w, now);
    }
    if top("season") {
        c.season = common::season(ctx, now).into();
    }
    if top("raining") {
        c.raining = crate::town::raining(ctx);
    }
    if !top("actor") {
        return c;
    }
    let reads = |f: &str| plan.actor & (1u64 << ACTOR.iter().position(|t| *t == f).expect("an actor field")) != 0;
    // Fields only `facts` (or a skill's context) works out: take them all.
    const CHEAP: [&str; 12] = ["id", "kind", "inv", "knows", "stage", "age", "life", "speed", "strength", "endurance", "vitality", "lit"];
    if ACTOR.iter().any(|f| !CHEAP.contains(f) && reads(f)) {
        c.actor = facts(ctx, id, now);
        return c;
    }
    c.actor.id = id;
    if reads("lit") {
        // In lamplight: one look round the body for structures that give light.
        c.actor.lit = ctx.db.body().id().find(id).is_some_and(|b| common::lit_at(ctx, pos(&b, now)));
    }
    if ["kind", "stage", "age", "life"].iter().any(|f| reads(f)) {
        if let Some(ch) = ctx.db.character().id().find(id) {
            let age = common::age_days(&ch, w, now);
            c.actor.stage = common::stage_of(ctx, &ch, w, now).name().to_string();
            c.actor.life = common::life_of(ctx, &ch.kind).fraction(age, common::pace(w));
            c.actor.age = age;
            c.actor.kind = ch.kind;
        }
    }
    if reads("inv") {
        c.actor.inv = match &plan.actor_inv {
            Keys::Only(keys) => keys.iter().map(|k| (k.clone(), common::inv_count(ctx, id as u64, k))).filter(|(_, n)| *n > 0).collect(),
            Keys::All => common::inv_list(ctx, id as u64),
        };
    }
    if reads("knows") {
        c.actor.knows = common::knows(ctx, id);
    }
    if ["speed", "strength", "endurance", "vitality"].iter().any(|f| reads(f)) {
        c.actor.genes = (*common::genes_of(ctx, id)).clone();
    }
    c
}

pub fn body_state(ctx: &ReducerContext, id: u32, now: u64) -> Result<living_rules::script::BodyState, String> {
    let w = common::world(ctx);
    common::scripts(ctx).body_state(&living_rules::script::SkillCtx {
        actor: facts(ctx, id, now),
        night: common::night(ctx, &w, now),
        dark: common::dark(ctx, &w, now),
        ..Default::default()
    })
}

fn target_facts(ctx: &ReducerContext, t: &TargetRef, from: (f32, f32), now: u64) -> TargetFacts {
    target_facts_reading(ctx, t, from, now, &Reads::all())
}

/// `target_facts`, a creature's costlier fields (what it knows and carries, its body sex, its
/// distance, what it is doing, its stage) only when `reads` asks for them (left at their
/// defaults; docs/COMBAT_PHASE.md step 3). Other targets as `target_facts`.
fn target_facts_reading(ctx: &ReducerContext, t: &TargetRef, from: (f32, f32), now: u64, reads: &Reads) -> TargetFacts {
    let mut f = TargetFacts { class: "none".into(), ..Default::default() };
    match t.class {
        1 => {
            if let Some(n) = ctx.db.resource_node().id().find(t.id) {
                f.class = "resource".into();
                f.id = n.id;
                // A spot of a shared stock has what its stock has.
                f.amount = common::amount_now(ctx, &common::stock_of(ctx, &n), now);
                f.dist = dist(from, (n.x, n.y));
                f.kind = n.kind;
            }
        }
        2 => {
            if let Some(s) = ctx.db.structure().id().find(t.id) {
                if s.kind == "trap" {
                    common::trap_catch(ctx, &s, now);
                }
                f.class = "structure".into();
                f.id = s.id;
                f.dist = dist(from, (s.x, s.y));
                (f.lit, f.fuel) = fire_state(ctx, &s, now);
                f.inv = common::inv_list(ctx, STRUCTURE_BIT | s.id);
                f.kind = s.kind;
            }
        }
        3 => {
            if let Some(c) = ctx.db.character().id().find(t.id as u32) {
                f.class = "creature".into();
                f.id = c.id as u64;
                f.alive = c.alive;
                f.kind = c.kind.clone();
                if reads.target("stage") {
                    f.stage = common::stage_of(ctx, &c, &common::world(ctx), now).name().to_string();
                }
                if reads.target("sex") {
                    f.sex = crate::sex::of(ctx, c.id).map(|s| s.name().to_string()).unwrap_or_default();
                }
                f.name = c.name;
                if reads.target("dist") {
                    if let Some(b) = ctx.db.body().id().find(c.id) {
                        f.dist = dist(from, pos(&b, now));
                    }
                }
                if let Some(v) = ctx.db.vitals().id().find(c.id) {
                    f.hp = common::needs(&v, now).hp;
                    f.max_hp = v.max_hp;
                    f.hurt_ago = if v.hurt_ms == 0 { 1e9 } else { now.saturating_sub(v.hurt_ms) as f32 };
                }
                if reads.target("knows") {
                    f.knows = common::knows(ctx, c.id);
                }
                if reads.target("activity") {
                    f.activity = ctx.db.activity().id().find(c.id).filter(|a| a.phase == 1).map(|a| a.skill).unwrap_or_default();
                }
                // What they carry (armor softens blows).
                if reads.target("inv") {
                    f.inv = common::inv_list(ctx, c.id as u64);
                }
            }
        }
        4 => {
            f.class = "place".into();
            f.dist = dist(from, (t.x, t.y));
        }
        _ => {}
    }
    f
}

/// What a way of speaking's check is given about the speaker (the fields its plan reads) and
/// the addressee (0: the room), for `living_rules::script::speech::check_way`, the check a client
/// runs too.
pub fn way_facts(ctx: &ReducerContext, id: u32, way: &str, to: u32, now: u64) -> (living_rules::script::ActorFacts, Option<living_rules::script::TargetFacts>) {
    let w = common::world(ctx);
    let plan = common::scripts(ctx).law_plan(&format!("{way}_check"));
    let mut actor = law_ctx(ctx, id, &w, now, &plan).actor;
    actor.id = id;
    let addressee = (to != 0).then(|| {
        let from = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
        target_facts(ctx, &TargetRef { class: 3, id: to as u64, x: 0.0, y: 0.0 }, from, now)
    });
    (actor, addressee)
}

fn skill_ctx(ctx: &ReducerContext, id: u32, a: &Activity, now: u64) -> SkillCtx {
    let _detail = common::detail_span("act.skill_ctx");
    let roll: f32 = crate::seed::rng(ctx).gen_range(0.0..1.0);
    skill_ctx_with(ctx, id, a, now, roll, &Reads::all())
}

/// Which fields of a context a law reads (its plan), for a context built with those alone
/// (docs/BATTLE_SCALE.md, battle-cheap path 1); `all` for every field.
pub struct Reads {
    all: bool,
    actor: u64,
    target: u32,
}

impl Reads {
    pub fn all() -> Reads {
        Reads { all: true, actor: 0, target: 0 }
    }

    pub fn of(p: &living_rules::script::context::Plan) -> Reads {
        Reads { all: false, actor: if p.top & 1 != 0 { p.actor } else { 0 }, target: if p.top & 2 != 0 { p.target } else { 0 } }
    }

    fn actor(&self, f: &str) -> bool {
        self.all || living_rules::script::context::ACTOR.iter().position(|t| *t == f).is_some_and(|i| self.actor & (1u64 << i) != 0)
    }

    /// What either reads.
    fn or(self, o: Reads) -> Reads {
        Reads { all: self.all || o.all, actor: self.actor | o.actor, target: self.target | o.target }
    }

    /// The fields a move's start reads (`perform`): its check's and its windup's (`<skill>_check`,
    /// `<skill>_duration`; a function the script lacks reads nothing), and for a paced skill the
    /// genes and practice its duration is divided by (`Scripts::duration_ms`).
    fn of_start(sc: &living_rules::script::Scripts, skill: &str) -> Reads {
        let plan = |f: String| if sc.has(&f) { Reads::of(&sc.law_plan(&f)) } else { Reads { all: false, actor: 0, target: 0 } };
        let mut r = plan(format!("{skill}_check")).or(plan(format!("{skill}_duration")));
        if living_rules::genes::is_skilled(skill) && !sc.shapes().timed(skill) {
            r.actor |= 1u64 << living_rules::script::context::ACTOR.iter().position(|f| *f == "factor").expect("the factor field");
        }
        r
    }

    fn target(&self, f: &str) -> bool {
        self.all || living_rules::script::context::TARGET.iter().position(|t| *t == f).is_some_and(|i| self.target & (1 << i) != 0)
    }
}

/// A move's check before it starts, given the fields it reads alone (the `check_ctx_plan` law;
/// battle-cheap path 1): the same answer as with the whole context, which `check_ctx_check`
/// compares. One roll is drawn either way, so the world's draws are the same.
fn checked(ctx: &ReducerContext, sc: &living_rules::script::Scripts, id: u32, a: &Activity, now: u64) -> Result<(), String> {
    let laws = common::laws(ctx);
    let roll: f32 = crate::seed::rng(ctx).gen_range(0.0..1.0);
    let plan = sc.check_plan(&a.skill).filter(|_| laws.check_ctx_plan);
    let reads = plan.as_ref().map_or_else(Reads::all, |p| Reads::of(p));
    let part = common::detail_span("check.ctx");
    let sctx = skill_ctx_with(ctx, id, a, now, roll, &reads);
    drop(part);
    let part = common::detail_span("check.rhai");
    let r = sc.check(&a.skill, &sctx);
    drop(part);
    if plan.is_some() && laws.check_ctx_check {
        let whole = sc.check(&a.skill, &skill_ctx_with(ctx, id, a, now, roll, &Reads::all()));
        common::diag(|| "check_ctx:checked", 1);
        if whole != r {
            common::diag(|| "check_ctx:differed", 1);
            log::error!("check of {} for {id} on its plan's fields {r:?} differs from the whole context's {whole:?}", a.skill);
            return whole;
        }
    }
    r
}

fn skill_ctx_with(ctx: &ReducerContext, id: u32, a: &Activity, now: u64, roll: f32, reads: &Reads) -> SkillCtx {
    let w = common::world(ctx);
    // The actor's body, read once for the whole context (nothing here writes it).
    let body = ctx.db.body().id().find(id);
    let from = body.as_ref().map(|b| pos(b, now)).unwrap_or((0.0, 0.0));
    let mut actor = facts_at(ctx, id, now, reads, from);
    if reads.actor("factor") {
        actor.practice = common::practice_of(ctx, id);
    }
    if reads.actor("kin_near") {
        actor.kin_near = common::creatures_near(ctx, from, common::laws(ctx).kin_near_m, now).iter().filter(|c| c.id != id && *c.kind == *actor.kind).count() as u32;
    }
    // The grass where it stands, for skills whose rules read it (grazing).
    if common::scripts(ctx).skill_reads_actor(&a.skill, "pasture") {
        actor.pasture = common::pasture_now(ctx, chunk_of(from.0, from.1), now);
    }
    let hour = common::hour(&w, now);
    let routine = if a.skill == "rework" { crate::mind::routine_facts(ctx, id, &a.item, now) } else { Default::default() };
    let mut target = target_facts_reading(ctx, &a.target, from, now, reads);
    // Force: whether either side has yielded, and what a predator weighs before daring a person.
    let sc = common::scripts(ctx);
    // Where the target is from where the actor faces, and whether it comes at the actor.
    if let (true, Some(b), Some(tp)) = (reads.target("bearing") || reads.target("closing"), body.as_ref(), target_pos(ctx, &a.target, now)) {
        target.bearing = living_rules::social::bearing(from, common::facing_at(b, now), tp);
        if a.target.class == 3 && a.target.id as u32 != id {
            if let Some(tb) = ctx.db.body().id().find(a.target.id as u32) {
                target.closing = living_rules::social::closing(from, tp, crate::town::motion_of(&tb, now).1);
            }
        }
    }
    if sc.shows().aside(&a.skill) {
        actor.room = crate::town::room(ctx, from);
    }
    if has(&sc, &a.skill, |s| s.force) {
        actor.yielded_ago = yielded_ago(ctx, id, now);
    }
    if has(&sc, &a.skill, |s| s.dares) && target.class == "creature" {
        target.yielded_ago = yielded_ago(ctx, target.id as u32, now);
        if actor.kind != "person" && target.kind == "person" {
            let senses = common::senses_of(ctx, id, &w, now);
            let sight = senses.sight;
            let mut sensed: Vec<(String, u32)> = Vec::new();
            // Itself among them, as before; others when seen (a clear sight line) or smelled.
            let map = common::map(ctx);
            let heading = ctx.db.body().id().find(id).map_or(0.0, |b| common::facing_at(&b, now));
            let (gather, _) = common::gather_radius(ctx, &senses, 0.0);
            let seen = common::creatures_near(ctx, from, gather, now).into_iter().filter(|c| c.id == id || crate::perception::in_sight(ctx, &map, id, from, heading, c.id, c.pos, c.dist, &w, now, false));
            // Under `perceived_can_on` the predator weighs only what it senses: kept for the company it sees.
            let perceived = common::laws(ctx).perceived_can_on;
            let sensed_all: Vec<NearCreature> = seen.chain(common::smelled_near(ctx, id, &actor.kind, from, sight, now)).collect();
            for c in &sensed_all {
                match sensed.iter_mut().find(|(k, _)| *k == *c.kind) {
                    Some(e) => e.1 += 1,
                    None => sensed.push((c.kind.to_string(), 1)),
                }
            }
            actor.sensed = sensed;
            // A seed's hostile pack has no fear of people (its background says so).
            actor.bold = ctx.db.background().id().find(id).is_some_and(|b| b.text.contains("\"bold\":true"));
            if let Some(tp) = target_pos(ctx, &a.target, now) {
                target.near_fire = warmth(ctx, tp, now).fire;
                let (me, them) = (id, target.id as u32);
                let within = common::laws(ctx).alone_within;
                target.company = if perceived {
                    // The people it sees or smells near its prey, not everyone there; and what its
                    // prey is visibly doing (asleep), not its private activity.
                    target.activity = crate::perception::visibly(ctx, &sc, them, now).map(|v| v.skill).unwrap_or_default();
                    let mut ids: Vec<u32> = sensed_all.iter().filter(|c| &*c.kind == "person" && c.id != me && c.id != them && dist(c.pos, tp) <= within).map(|c| c.id).collect();
                    ids.sort_unstable();
                    ids.dedup();
                    ids.len() as u32
                } else {
                    common::creatures_near(ctx, tp, within, now).iter().filter(|c| &*c.kind == "person" && c.id != me && c.id != them).count() as u32
                };
            }
        }
    }
    // Where each side belongs and lives, for the rules on dealings (docs/WORLD_RULES.md).
    if reads.actor("community") {
        actor.community = crate::records::community_party(ctx, id);
    }
    if reads.actor("home") {
        actor.home = crate::records::home_of(ctx, id);
    }
    let whose = ["community", "home", "owner", "hosts"].iter().any(|f| reads.target(f));
    match a.target.class {
        _ if !whose => {}
        3 => {
            target.community = crate::records::community_party(ctx, a.target.id as u32);
            target.home = crate::records::home_of(ctx, a.target.id as u32);
        }
        2 => {
            target.owner = ctx.db.structure().id().find(a.target.id).map_or(0, |s| s.owner);
            if target.owner != 0 {
                target.home = crate::records::home_of(ctx, target.owner);
                target.community = crate::records::community_party(ctx, target.owner);
                target.hosts = crate::town::guest_of(ctx, id, target.owner, now);
            }
        }
        _ => {}
    }
    let records = if sc.skill_reads_records(&a.skill, a.phase == 1) { crate::records::of(ctx, id, now) } else { Vec::new() };
    let bond_id = bond_id_of(a);
    SkillCtx {
        gaze_band: Default::default(),
        records,
        want: a.want.clone(),
        want_qty: a.want_qty,
        actor,
        target,
        item: a.item.clone(),
        qty: a.qty,
        night: sc.is_night(hour),
        dark: sc.dark(hour),
        hour,
        season: common::season(ctx, now).into(),
        text: a.text.clone(),
        topic: if bond_id != 0 { String::new() } else { a.topic.clone() },
        roll,
        skill: a.skill.clone(),
        routine,
        raining: crate::town::raining(ctx),
        record: None,
        offer_id: a.offer,
        record_id: a.record,
        bond_id,
        offer: if sc.skill_reads(&a.skill, "offer", a.phase == 1) { offer_at_hand(ctx, id, &a.target, a.offer, now) } else { None },
        bond: if sc.skill_reads(&a.skill, "bond", a.phase == 1) { bond_at_hand(ctx, id, &a.target, bond_id, now) } else { None },
    }
}

/// Prefix encoding a named `bond_offer` id inside `Activity.topic` (unused by `decline`, avoiding
/// a new table column).
const BOND_TOPIC_PREFIX: &str = "bond:";

fn bond_id_of(a: &Activity) -> u64 {
    a.topic.strip_prefix(BOND_TOPIC_PREFIX).and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// The trade offer an act has at hand (`a.offer`): the one it names, or, when that one is gone
/// or none is named, the target person's standing offer to the actor. A point read by id, or by
/// the `from` index (a maker holds one offer at a time).
fn offer_at_hand(ctx: &ReducerContext, me: u32, target: &TargetRef, named: u64, now: u64) -> Option<living_rules::script::OfferFacts> {
    let window_s = common::laws(ctx).trade_window_s;
    let facts = |o: TradeOffer| {
        let ends = o.ends_ms(window_s);
        living_rules::script::OfferFacts { id: o.id, from: o.from, to: o.to, give: o.give_item, give_qty: o.give_qty, want: o.want_item, want_qty: o.want_qty, open: now <= ends, left_s: ends.saturating_sub(now) as f32 / 1000.0 }
    };
    if named != 0 {
        if let Some(o) = ctx.db.trade_offer().id().find(named) {
            return Some(facts(o));
        }
    }
    if target.class != 3 {
        return None;
    }
    let from = target.id as u32;
    let mut theirs: Vec<TradeOffer> = ctx.db.trade_offer().from().filter(from).filter(|o| o.to == me).collect();
    theirs.sort_by_key(|o| (now <= o.ends_ms(window_s), o.id));
    theirs.pop().map(facts)
}

/// The family (courting) offer an act has at hand (`a.bond`): the one it names (`named != 0`,
/// point read by id), or, when none is named, a standing bond offer between `me` and `target`
/// (incoming from target first, else outgoing from `me` to target; live before expired).
fn bond_at_hand(ctx: &ReducerContext, me: u32, target: &TargetRef, named: u64, now: u64) -> Option<living_rules::script::BondFacts> {
    let window_ms = (common::laws(ctx).bond_window_s * 1000.0) as u64;
    let facts = |o: &BondOffer| {
        let ends = o.at_ms.saturating_add(window_ms);
        living_rules::script::BondFacts { id: o.id, from: o.from, to: o.to, open: now <= ends, left_s: ends.saturating_sub(now) as f32 / 1000.0 }
    };
    if named != 0 {
        return ctx.db.bond_offer().id().find(named).as_ref().map(facts);
    }
    if target.class != 3 {
        return None;
    }
    let other = target.id as u32;
    let incoming = ctx.db.bond_offer().from().filter(other).filter(|o| o.to == me).max_by_key(|o| (now <= o.at_ms.saturating_add(window_ms), o.id));
    if let Some(o) = incoming.as_ref().filter(|o| now <= o.at_ms.saturating_add(window_ms)) {
        return Some(facts(o));
    }
    let outgoing = ctx.db.bond_offer().from().filter(me).filter(|o| o.to == other).max_by_key(|o| (now <= o.at_ms.saturating_add(window_ms), o.id));
    if let Some(o) = outgoing.as_ref().filter(|o| now <= o.at_ms.saturating_add(window_ms)) {
        return Some(facts(o));
    }
    incoming.or(outgoing).as_ref().map(facts)
}

/// The bond offer a `decline` ends: `named` (`bond_offer.id`, non-zero) between `me` and `other`,
/// while still within `bond_window_s`. Either the receiver (`to == me`: decline) or the maker
/// (`from == me`: withdraw) may end it; no one else.
fn answered_bond(ctx: &ReducerContext, me: u32, other: u32, named: u64, now: u64) -> Result<BondOffer, String> {
    let window_ms = (common::laws(ctx).bond_window_s * 1000.0) as u64;
    let o = ctx.db.bond_offer().id().find(named).ok_or("that offer is gone")?;
    if o.from != me && o.to != me {
        return Err("that offer is not yours".into());
    }
    if !((o.from == other && o.to == me) || (o.from == me && o.to == other)) {
        return Err("that offer is not with them".into());
    }
    if now.saturating_sub(o.at_ms) > window_ms {
        return Err("that offer has expired".into());
    }
    Ok(o)
}

/// Whether a `decline` call toward `target` is withdrawing `me`'s own outgoing bond offer (either
/// naming that offer via `bond`, or unnamed with an outgoing bond offer to `other` and no open
/// incoming terms/trade/bond offer from `other` ahead of it). Withdrawing one's own offer does
/// not require sight or physical reach to the receiver.
#[allow(clippy::too_many_arguments)]
pub(crate) fn is_own_bond_withdraw(ctx: &ReducerContext, me: u32, skill: &str, target_class: u8, target_id: u64, offer_id: u64, record_id: u64, bond_id: u64, now: u64) -> bool {
    if skill != "decline" || target_class != 3 || offer_id != 0 || record_id != 0 {
        return false;
    }
    let other = target_id as u32;
    if bond_id != 0 {
        return ctx.db.bond_offer().id().find(bond_id).is_some_and(|o| o.from == me && o.to == other);
    }
    if !ctx.db.bond_offer().from().filter(me).any(|o| o.to == other) {
        return false;
    }
    let laws = common::laws(ctx);
    let bond_ms = (laws.bond_window_s * 1000.0) as u64;
    if ctx.db.bond_offer().from().filter(other).any(|o| o.to == me && now.saturating_sub(o.at_ms) <= bond_ms) {
        return false;
    }
    if ctx.db.trade_offer().from().filter(other).any(|o| o.to == me && now <= o.ends_ms(laws.trade_window_s)) {
        return false;
    }
    !crate::records::of(ctx, me, now)
        .iter()
        .any(|r| r.open && r.kind == "agreement" && r.status == "offered" && r.me == "to" && r.parties.iter().any(|(role, p)| role == "from" && *p == other as u64))
}

/// The trade offer an answer (accept, decline) is to: `named` (0: the standing one) from `from`
/// to `me`, while it can be accepted. Whatever a script names, only the addressee answers an
/// offer, and only its maker's.
fn answered_offer(ctx: &ReducerContext, me: u32, from: u32, named: u64, now: u64) -> Result<TradeOffer, String> {
    let window_s = common::laws(ctx).trade_window_s;
    if named == 0 {
        return ctx.db.trade_offer().from().filter(from).find(|o| o.to == me && now <= o.ends_ms(window_s)).ok_or_else(|| "they have no standing offer for you".to_string());
    }
    let o = ctx.db.trade_offer().id().find(named).ok_or("that offer is gone")?;
    if o.to != me || o.from != from {
        return Err("that offer is not addressed to you".into());
    }
    if now > o.ends_ms(window_s) {
        return Err("that offer has expired".into());
    }
    Ok(o)
}

fn label(skill: &str, item: &str, t: &Resolved) -> String {
    // Others see someone reworking their ways only as someone deep in thought.
    if skill == "rework" {
        return "sitting deep in thought".into();
    }
    let mut s = skill.to_string();
    if !item.is_empty() {
        s.push(' ');
        s.push_str(item);
    }
    match t.class {
        1 | 2 => s.push_str(&format!(" → {}", t.kind)),
        // A creature by its kind: the label is what anyone sees of the activity (its doer's
        // feedback, onlookers' scenes), and a name is known only to who knows it
        // (docs/PERCEPTION.md); the outcome names the target as the doer perceives it.
        3 => s.push_str(&format!(" → {}", t.kind)),
        4 if skill == "goto" => s.push_str(&format!(" → ({:.0},{:.0})", t.at.0, t.at.1)),
        _ => {}
    }
    s
}

/// Target position now (creatures move).
fn target_pos(ctx: &ReducerContext, t: &TargetRef, now: u64) -> Option<(f32, f32)> {
    match t.class {
        3 => ctx.db.body().id().find(t.id as u32).map(|b| pos(&b, now)),
        1 => ctx.db.resource_node().id().find(t.id).map(|n| (n.x, n.y)),
        2 => ctx.db.structure().id().find(t.id).map(|s| (s.x, s.y)),
        4 | 5 => Some((t.x, t.y)),
        _ => None,
    }
}

/// How close a skill is done from (its spec's `reach`).
fn reach(ctx: &ReducerContext, skill: &str) -> f32 {
    common::scripts(ctx).skills().get(skill).map_or(0.0, |s| s.reach)
}

/// Walking speed from the rules (species, age, tiredness).
pub fn walk_speed(ctx: &ReducerContext, id: u32, now: u64) -> f32 {
    speed(ctx, id, now)
}

fn speed(ctx: &ReducerContext, id: u32, now: u64) -> f32 {
    let sc = common::scripts(ctx);
    let c = SkillCtx { actor: facts(ctx, id, now), ..Default::default() };
    sc.move_speed(&c).unwrap_or(2.5)
}

/// How near `close_in` comes when it names no distance (metres).
const CLOSE_IN_M: f32 = 1.0;
/// How far `back_off` gets when it names no distance (metres).
const BACK_OFF_M: f32 = 4.0;

/// Whether a movement intent may start: its distances make sense (`Spacing::check`, for a
/// player's node too, which no lenient front end has read), it is held to a creature (`back_off`
/// may be from a place), not to oneself, and the creature is perceived now by the one sight rule
/// or by scent, as its steering will keep testing it (`motion::FLAG_SIGHT`). `back_off` needs
/// room behind it.
#[allow(clippy::too_many_arguments)]
fn intent_check(ctx: &ReducerContext, id: u32, skill: &str, target: &Resolved, spacing: &Spacing, here: (f32, f32), me: &Body, node: u16, now: u64) -> Result<(), String> {
    spacing.check(skill)?;
    let creature = target.class == 3;
    if creature && target.id as u32 == id {
        return Err(format!("{skill} is movement relative to someone else, not yourself"));
    }
    if !creature && skill != "back_off" {
        return Err(format!("{skill} is held to a creature; to be at a place, goto"));
    }
    if creature {
        let tb = ctx.db.body().id().find(target.id as u32).ok_or("they are gone")?;
        let tp = pos(&tb, now);
        let d = dist(here, tp);
        let w = common::world(ctx);
        // Already in sight (resolved from what the body perceives, or a player's view): the keep
        // margins hold. A player's own check is its perceived set's.
        let kept = node != PLAYER || ctx.db.perceived().viewer().filter(ctx.sender()).any(|p| p.body == tb.id);
        let seen = crate::perception::in_sight(ctx, &common::map(ctx), id, here, common::facing_at(me, now), tb.id, tp, d, &w, now, kept) || common::scent_for(ctx, &me.kind).is_some_and(|s| s.reaches(&tb.kind, d));
        if !seen {
            refuse(living_rules::outcome::act::UNSEEN);
            return Err("you cannot see them".into());
        }
    }
    if skill == "back_off" {
        let map = common::map(ctx);
        let from = target.at;
        let open = [0.0f32, 0.6, -0.6, 1.2, -1.2].into_iter().any(|spread| {
            let base = (here.1 - from.1).atan2(here.0 - from.0) + spread;
            map.free(here.0 + base.cos() * 1.5, here.1 + base.sin() * 1.5)
        });
        if !open && dist(here, from) < spacing.distance.unwrap_or(BACK_OFF_M) {
            return Err("cornered".into());
        }
    }
    Ok(())
}

/// Whether deliberate act `a`, aimed at `target`, is the act `cur` under way again (the same
/// skill, target, item, amount, words, offer and pace; `act_same_continues`): then `cur` goes on
/// instead of starting over, a follow for its time again from now (as a new follow would). A
/// movement intent naming its distances, or any other intent, starts afresh, as in `begin`
/// (its distances are its steering's, not the activity's).
pub fn continues(ctx: &ReducerContext, cur: &Activity, a: &living_rules::graph::Action, target: &Resolved, now: u64) -> bool {
    let sp = a.spacing();
    let spaced = sp.min.is_some() || sp.max.is_some() || sp.radius.is_some() || sp.side.is_some() || sp.distance.is_some() || sp.apart.is_some();
    let intent = living_rules::steer::INTENTS.contains(&a.skill.as_str()) && (a.skill != "follow" || spaced);
    let same_target = cur.target.class == target.class && cur.target.id == target.id && (target.class != 4 || dist((cur.target.x, cur.target.y), target.at) < 0.05);
    let same = !intent
        && cur.skill == a.skill
        && same_target
        && cur.item == a.item.as_deref().unwrap_or("")
        && cur.qty == a.qty.unwrap_or(0)
        && cur.text == a.text.as_deref().unwrap_or("")
        && (bond_id_of(cur) != 0 || cur.topic == a.topic.as_deref().unwrap_or(""))
        && cur.want == a.want.as_deref().unwrap_or("")
        && cur.want_qty == a.want_qty.unwrap_or(0)
        && cur.offer == a.offer.unwrap_or(0)
        && cur.record == a.record.unwrap_or(0)
        && bond_id_of(cur) == a.bond.unwrap_or(0)
        && a.run.map_or(true, |r| r == motion::runs(ctx, cur.id));
    if !same {
        return false;
    }
    if cur.skill == "follow" && cur.ends_ms != IDLE {
        let secs = if cur.qty > 0 { cur.qty as f32 } else { common::laws(ctx).follow_s };
        ctx.db.activity().id().update(Activity { ends_ms: now + (secs * 1000.0) as u64, ..cur.clone() });
    }
    true
}

/// Start an action for behavior node `node`. `cur` is the current activity, if any.
#[allow(clippy::too_many_arguments)]
/// Whether the rules would let a skill go ahead now (the `can` condition): the check an action
/// passes when it starts, without starting it.
pub fn can(ctx: &ReducerContext, id: u32, skill: &str, target: Resolved, item: &str, qty: u32, now: u64) -> bool {
    let perceived = common::laws(ctx).perceived_can_on;
    let item = match (skill, item) {
        // What a store holds is not seen (`perceived_can_on`): its food is what is asked of it.
        ("take", "food") if target.class == 2 && perceived => Some("food".to_string()),
        ("take", "food") if target.class == 2 => common::best_food(ctx, STRUCTURE_BIT | target.id),
        (_, "food") => common::best_food(ctx, id as u64),
        (_, i) => Some(i.to_string()),
    };
    let Some(item) = item else { return false };
    let act = Activity {
        id,
        skill: skill.into(),
        phase: 0,
        node: 0,
        revision: 0,
        target: target.to_ref(),
        item,
        qty,
        started_ms: now,
        ends_ms: IDLE,
        label: String::new(),
        text: String::new(),
        topic: String::new(),
        victim: 0,
        want: String::new(),
        want_qty: 0,
        offer: 0,
        record: 0,
    };
    let mut sctx = skill_ctx(ctx, id, &act, now);
    if perceived {
        perceive(ctx, id, &act, &mut sctx, now);
    }
    common::scripts(ctx).check(skill, &sctx).is_ok()
}

/// The `perceived_can_on` law: a `can`'s context as the actor perceives the world (perception
/// parity), the rule the game client's choices follow: another's health as it is shown (its band,
/// exact while appraised: `perception::health_seen`), a yield only when one saw it, what another
/// carries or a store holds assumed to be what is asked, what it knows and its sex unknown
/// (`TargetFacts::perceived`), and whoever struck the actor close only while the actor sees them.
/// `begin` still checks the act on the truth and refuses it truthfully when the guess was wrong.
fn perceive(ctx: &ReducerContext, id: u32, a: &Activity, sctx: &mut SkillCtx, now: u64) {
    if sctx.actor.hurt_by_near && !crate::perception::sees_creature(ctx, id, sctx.actor.hurt_by, now) {
        sctx.actor.hurt_by_near = false;
    }
    match a.target.class {
        3 if a.target.id as u32 != id => {
            let who = a.target.id as u32;
            if let (Some(me), Some(t)) = (ctx.db.character().id().find(id), ctx.db.character().id().find(who)) {
                let (band, hp, max_hp) = crate::perception::health_fields(crate::perception::health_seen(ctx, &me, &t, now));
                let full = common::scripts(ctx).num_of("max_hp", &t.kind, 100.0) as f32;
                (sctx.target.hp, sctx.target.max_hp) = living_rules::combat::perceived_hp(band, hp, max_hp, full);
                if sctx.target.yielded_ago.is_some() || has(&common::scripts(ctx), &a.skill, |s| s.dares) {
                    sctx.target.yielded_ago = yield_seen(ctx, id, who, now);
                }
            }
            sctx.target = std::mem::take(&mut sctx.target).perceived(&a.item, a.qty);
        }
        2 => sctx.target = std::mem::take(&mut sctx.target).perceived(&a.item, a.qty),
        _ => {}
    }
}

/// How long ago `observer` saw `who` yield (ms), from its own lines (`living_rules::script::yielded_seen`).
fn yield_seen(ctx: &ReducerContext, observer: u32, who: u32, now: u64) -> Option<f32> {
    living_rules::script::yielded_seen(ctx.db.experience().observer().filter(observer).filter(|e| e.kind == "yield").map(|e| (e.kind, e.subject, e.at_ms)), who, now)
}

thread_local! {
    /// At which point the last `begin` (or `perform`) refused, for the outcome row
    /// (`living_rules::outcome::act`); `refused` when no finer code was set.
    static REFUSAL: std::cell::Cell<&'static str> = const { std::cell::Cell::new(living_rules::outcome::act::REFUSED) };
}

fn refuse(code: &'static str) {
    REFUSAL.with(|r| r.set(code));
}

/// The code of the refusal `begin` just returned, read once (then `refused` again).
pub fn refusal() -> &'static str {
    REFUSAL.with(|r| r.replace(living_rules::outcome::act::REFUSED))
}

/// `answers` is what an answer (accept, decline) names: a trade offer's id, a record's id and a
/// family (bond) offer's id (0: none).
/// `spacing` is a movement intent's distances (`living_rules::steer::INTENTS`).
#[allow(clippy::too_many_arguments)]
pub fn begin(ctx: &ReducerContext, id: u32, node: u16, revision: u32, skill: &str, target: Resolved, item: &str, qty: u32, text: &str, topic: &str, want: (&str, u32), answers: (u64, u64, u64), run: Option<bool>, spacing: Spacing, now: u64) -> Result<(), String> {
    let cur = ctx.db.activity().id().find(id);
    begin_with(ctx, id, node, revision, skill, target, item, qty, text, topic, want, answers, run, spacing, now, cur)
}

/// `begin`, given the body's activity row as it is now (`cur`, read by the caller in this
/// transaction with nothing written since: a graph leaf's; docs/COMBAT_PHASE.md step 3).
#[allow(clippy::too_many_arguments)]
pub fn begin_with(ctx: &ReducerContext, id: u32, node: u16, revision: u32, skill: &str, target: Resolved, item: &str, qty: u32, text: &str, topic: &str, want: (&str, u32), answers: (u64, u64, u64), run: Option<bool>, spacing: Spacing, now: u64, cur: Option<Activity>) -> Result<(), String> {
    crate::latency::nav(ctx, id, "act_attempt", u64::from(revision), format_args!("{node} {skill}"));
    // A movement that can no longer end holds nothing (`unstick`).
    let cur = cur.filter(|a| !unstick(ctx, a, now));
    refuse(living_rules::outcome::act::REFUSED);
    let sc = common::scripts(ctx);
    let shape = shape_of(&sc, skill);
    let aim = shape.map_or(Aim::None, |s| s.aim);
    let melee = shape.is_some_and(|s| s.melee);
    // A blow has no mode: a "hurt" or "kill" left on a skill that takes no item (a graph
    // stored before normalization dropped the word) means nothing and is not carried.
    let item = if sc.skills().get(skill).is_some_and(|k| !k.needs_item) && living_rules::normalize::force_word(item) { "" } else { item };
    if cur.is_none() {
        // What it was seen doing, held since a continuous activity ended (`town::hold`), gives
        // way to what begins now: the same one renewed takes the row up again in place.
        crate::town::unhold(ctx, id);
    }
    if let Some(a) = &cur {
        // A new graph may continue what the character was already doing (the same amount
        // too: a 4 s wait does not carry on a 30 s one).
        // A run asked for (or a walk) that the body is not doing is a new start.
        let same_pace = run.map_or(true, |r| r == motion::runs(ctx, id));
        // A movement intent starts afresh: its distances are its steering's, not the activity's.
        let intent = living_rules::steer::INTENTS.contains(&skill) && skill != "follow";
        if a.node == ORPHAN && !intent && a.skill == skill && a.target.class == target.class && a.target.id == target.id && a.item == item && a.qty == qty && same_pace {
            let mut a = a.clone();
            a.node = node;
            a.revision = revision;
            ctx.db.activity().id().update(a);
            return Ok(());
        }
    }
    // Combat timing (cooldowns, recovery, one windup at a time) holds for every controller.
    let gate = common::detail_span("begin.gate");
    crate::combat::gate(ctx, id, skill, cur.as_ref(), now).inspect_err(|_| refuse(living_rules::outcome::act::TIMING))?;
    drop(gate);
    // Work out whether the new action can start at all before abandoning the current one:
    // a higher-priority option that cannot start (e.g. taking food from an empty store) must
    // not cancel the lower-priority work that is actually happening.
    let me = ctx.db.body().id().find(id).ok_or("no body")?;
    let here = pos(&me, now);
    let mut target = target;
    let mut item = item.to_string();
    let aside = sc.shows().aside(skill);
    // Making way: the rules weigh whom it is for; the walk goes to a point beside their path.
    let mut aside_from: Option<Resolved> = None;
    match skill {
        _ if aside => {
            if target.class != 3 || target.id as u32 == id {
                return Err("no one to make way for".into());
            }
            let tb = ctx.db.body().id().find(target.id as u32).ok_or("they are gone")?;
            let v = crate::town::motion_of(&tb, now).1;
            if living_rules::social::closing(here, target.at, v) <= 0.0 {
                return Err("no one is coming your way".into());
            }
            let kind = ctx.db.character().id().find(id).map(|c| c.kind).unwrap_or_default();
            let len = sc.num_of(&format!("{skill}_dist"), &kind, 1.2) as f32;
            let map = common::map(ctx);
            let spot = living_rules::social::aside_point(here, target.at, v, len).into_iter().find(|p| map.free(p.0, p.1) && map.line_clear(here, *p)).ok_or("no room to step aside")?;
            aside_from = Some(target.clone());
            target = Resolved::point(spot);
        }
        _ if aim == Aim::Dash && target.class == 4 => {
            // Aimed (a player's dodge): dash that way, as far as there is room.
            let kind = ctx.db.character().id().find(id).map(|c| c.kind).unwrap_or_default();
            let len = sc.num_of(&format!("{skill}_dist"), &kind, 2.4) as f32;
            let d = living_rules::combat::unit(target.at.0 - here.0, target.at.1 - here.1).ok_or("no way to dodge")?;
            let map = common::map(ctx);
            let pick = [1.0f32, 0.75, 0.5, 0.3].into_iter().map(|k| (here.0 + d.0 * len * k, here.1 + d.1 * len * k)).find(|p| map.free(p.0, p.1) && map.line_clear(here, *p));
            target = Resolved::point(pick.ok_or_else(|| format!("no room to {skill}"))?);
        }
        _ if aim == Aim::Facing => {
            // The guard faces where it is aimed (a player), else what threatens: a windup
            // aimed at me, else whoever last hurt me, else the way the body faces.
            let face = if target.class == 4 {
                living_rules::combat::unit(target.at.0 - here.0, target.at.1 - here.1)
            } else {
                let threat = ctx.db.activity().victim().filter(id).find(|a| a.phase == 1).map(|a| a.id).or_else(|| ctx.db.vitals().id().find(id).filter(|v| v.hurt_by != 0 && now.saturating_sub(v.hurt_ms) < 10_000).map(|v| v.hurt_by));
                threat.and_then(|t| ctx.db.body().id().find(t)).and_then(|b| {
                    let p = pos(&b, now);
                    living_rules::combat::unit(p.0 - here.0, p.1 - here.1)
                })
            };
            let faced = common::facing_at(&me, now);
            let f = face.unwrap_or((faced.cos(), faced.sin()));
            target = Resolved::point((here.0 + f.0, here.1 + f.1));
        }
        _ if aim == Aim::Dash => {
            // Dash sideways/away from whatever is coming, else backwards.
            let len = sc.num_of(&format!("{skill}_dist"), &ctx.db.character().id().find(id).map(|c| c.kind).unwrap_or_default(), 2.4) as f32;
            let threat = ctx
                .db
                .activity()
                .victim()
                .filter(id)
                .find(|a| a.phase == 1)
                .and_then(|a| ctx.db.body().id().find(a.id))
                .map(|b| pos(&b, now));
            let from = threat.unwrap_or((here.0 - 1.0, here.1));
            let away = (here.1 - from.1).atan2(here.0 - from.0);
            let map = common::map(ctx);
            let side: f32 = if crate::seed::rng(ctx).gen_range(0..2) == 0 { 1.2 } else { -1.2 };
            let mut pick = None;
            for spread in [side, -side, 0.0, side * 2.0] {
                let ang = away + spread;
                let p = (here.0 + ang.cos() * len, here.1 + ang.sin() * len);
                if map.free(p.0, p.1) {
                    pick = Some(p);
                    break;
                }
            }
            target = Resolved::point(pick.ok_or_else(|| format!("no room to {skill}"))?);
        }
        "wander" => {
            let map = common::map(ctx);
            let mut pick = None;
            // A stroll carries on roughly the way it was going: while moving, or after standing
            // less than the creature's `motion` law says (a search keeps its direction between
            // waits).
            let moves = common::moves_of(ctx, me.id, now);
            let keep = me.vx != 0.0 || me.vy != 0.0 || now.saturating_sub(me.t_ms) < (moves.wander_keep_s * 1000.0) as u64;
            let turn = moves.wander_turn.max(0.01);
            for k in 0..12 {
                let ang: f32 = if keep && k < 6 { me.heading + crate::seed::rng(ctx).gen_range(-turn..turn) } else { crate::seed::rng(ctx).gen_range(0.0..std::f32::consts::TAU) };
                let r: f32 = crate::seed::rng(ctx).gen_range(3.0..9.0);
                let p = (here.0 + ang.cos() * r, here.1 + ang.sin() * r);
                if map.free(p.0, p.1) {
                    pick = Some(p);
                    break;
                }
            }
            target = Resolved::point(pick.ok_or("nowhere to wander")?);
        }
        // The target stays the threat: steering runs from it (a creature as it moves). The
        // ground away from it only decides whether there is anywhere to run.
        "flee" => {
            let from = target.at;
            let clear = common::laws(ctx).flee_clear;
            let map = common::map(ctx);
            let open = [0.0f32, 0.6, -0.6, 1.2, -1.2].into_iter().any(|spread| {
                let base = (here.1 - from.1).atan2(here.0 - from.0) + spread;
                map.free(here.0 + base.cos() * clear, here.1 + base.sin() * clear)
            });
            if !open {
                return Err("cornered".into());
            }
        }
        "eat" | "give" | "store" if item == "food" => {
            item = common::best_food(ctx, id as u64).ok_or_else(|| format!("no food in your pack (food: {})", common::scripts(ctx).text_of("source_of", "food").unwrap_or_default()))?;
        }
        "take" if item == "food" && target.class == 2 => {
            item = common::best_food(ctx, STRUCTURE_BIT | target.id).ok_or("no food in there")?;
        }
        // Reading without a target means a tablet you carry (one you have not read first).
        "read" if target.class == 0 => {
            let mine: Vec<Artifact> = ctx.db.artifact().holder().filter(id as u64).collect();
            let unread = mine.iter().find(|a| ctx.db.familiar().by_actor_thing().filter((id, FAM_ARTIFACT | a.id)).next().is_none());
            match unread.or(mine.first()) {
                Some(pick) => target = Resolved { class: 5, id: pick.id, at: here, kind: "tablet".into(), name: pick.author_name.clone() },
                // Carrying nothing, "read" means the sign right here (the nearest within 8 tiles).
                None => {
                    let sign = living_rules::map::chunks_around(here.0, here.1, 8.0)
                        .into_iter()
                        .flat_map(|c| ctx.db.structure().chunk().filter(c).collect::<Vec<_>>())
                        .filter(|s| s.kind == "sign" && dist(here, (s.x, s.y)) <= 8.0)
                        .min_by(|a, b| dist(here, (a.x, a.y)).total_cmp(&dist(here, (b.x, b.y))))
                        .ok_or("you carry nothing to read and there is no sign here")?;
                    target = Resolved { class: 2, id: sign.id, at: (sign.x, sign.y), kind: "sign".into(), name: String::new() };
                }
            }
        }
        _ => {}
    }
    if living_rules::steer::INTENTS.contains(&skill) {
        intent_check(ctx, id, skill, &target, &spacing, here, &me, node, now)?;
    }
    // A turn and nothing else: already facing its target, there is nothing to do.
    if sc.shows().get(skill).is_some_and(|s| s.turn) && target.class != 0 && !(target.class == 3 && target.id as u32 == id) {
        if living_rules::social::bearing(here, common::facing_at(&me, now), target.at) < common::laws(ctx).face_slack {
            return Err("you already face it".into());
        }
    }
    let r = reach(ctx, skill);
    let moving_skill = matches!(skill, "goto" | "wander" | "flee" | "follow" | "keep_distance" | "close_in" | "circle" | "back_off") || aim == Aim::Dash || aside;
    let own_withdraw = is_own_bond_withdraw(ctx, id, skill, target.class, target.id, answers.0, answers.1, answers.2, now);
    // A skillshot at a point and a guard turn toward their point; they never walk to it.
    // Withdrawing one's own outgoing bond offer happens in place (no reach or sight needed).
    let in_place = (target.class == 4 && matches!(aim, Aim::Point | Aim::Facing)) || own_withdraw;
    let mut needs_approach = !in_place && target.class != 0 && target.class != 5 && (moving_skill || dist(here, target.at) > r);
    if node == PLAYER && needs_approach && !moving_skill {
        // A player's move does not walk into reach: a blow carries its lunge, no further.
        let lunge = if melee { sc.num_of("lunge", &ctx.db.character().id().find(id).map(|c| c.kind).unwrap_or_default(), 0.6) as f32 } else { 0.0 };
        if dist(here, target.at) > r + lunge {
            refuse(living_rules::outcome::act::REACH);
            return Err("out of reach".into());
        }
        needs_approach = false;
    }
    if node == PLAYER && !own_withdraw && target.class == 3 && target.id as u32 != id {
        let w = common::world(ctx);
        let heading = ctx.db.body().id().find(id).map_or(0.0, |b| common::facing_at(&b, now));
        // Already in the player's sight (its perceived set): the keep margins hold, as on its screen.
        let kept = ctx.db.perceived().viewer().filter(ctx.sender()).any(|p| p.body == target.id as u32);
        if !crate::perception::in_sight(ctx, &common::map(ctx), id, here, heading, target.id as u32, target.at, dist(here, target.at), &w, now, kept) {
            refuse(living_rules::outcome::act::UNSEEN);
            return Err("you cannot see them".into());
        }
    }
    let mut act = Activity {
        id,
        skill: skill.into(),
        phase: 0,
        node,
        revision,
        target: target.to_ref(),
        item: item.clone(),
        qty,
        started_ms: now,
        ends_ms: IDLE,
        label: if own_withdraw { label("withdraw", &item, &target) } else { label(skill, &item, &target) },
        // A rework carries a whole graph; other texts are a sign's or tablet's words.
        text: text.chars().take(if skill == "rework" { 32_000 } else { 400 }).collect(),
        topic: if answers.2 != 0 { format!("{BOND_TOPIC_PREFIX}{}", answers.2) } else { topic.to_string() },
        want: want.0.to_string(),
        want_qty: want.1,
        offer: answers.0,
        record: answers.1,
        victim: if shape.is_some_and(|s| s.hostile) && target.class == 3 && target.id as u32 != id { target.id as u32 } else { 0 },
    };
    // A threat is made once: menacing the same person again within 30 s is refused (a
    // routine that repeats it every second otherwise floods them with threats).
    if shape.is_some_and(|s| s.menace) && act.victim != 0 {
        if let Some(mut st) = ctx.db.mind_state().id().find(id) {
            let key = crate::marks::threat_key(act.victim);
            if st.marks.iter().any(|m| m.node == key && now.saturating_sub(m.at_ms) < 30_000) {
                return Err("you are already threatening them; to ask or urge someone, speak (say)".into());
            }
            st.marks.retain(|m| m.node != key);
            st.marks.push(Mark { node: key, at_ms: now });
            if st.marks.len() > 24 {
                st.marks.remove(0);
            }
            ctx.db.mind_state().id().update(st);
        }
    }
    // An action that would start right here must pass its rules first, too; so must force
    // against someone farther off (no closing in on someone the rules won't let you strike).
    // A dash (a dodge, a jump) is checked too: it goes by steering, never through `perform`, so
    // before stamina-1 its check (then "too exhausted to dodge") was never asked.
    if !needs_approach || shape.is_some_and(|s| s.closes_in) || aside_from.is_some() || aim == Aim::Dash {
        let probe = match &aside_from {
            Some(t) => Activity { target: t.to_ref(), ..act.clone() },
            None => act.clone(),
        };
        let check = common::detail_span("begin.check");
        let checked = checked(ctx, &sc, id, &probe, now);
        drop(check);
        if let Err(why) = checked {
            refuse(living_rules::outcome::act::CHECK);
            if melee {
                balked(ctx, id, &target, &why, now);
            }
            return Err(why);
        }
    }
    let _started = common::detail_span("begin.start");
    if let Some(a) = cur {
        // One deliberate act replacing another is counted under `act_turned_back` (it reaches
        // here only under `act_replace_checks`; before, the act under way was broken off first).
        let counted = !(a.node == ACT && node == ACT) || common::laws(ctx).act_turned_back;
        if counted && matches!(a.skill.as_str(), "goto" | "follow") && matches!(skill, "goto" | "follow") && now.saturating_sub(a.started_ms) < 3_000 && a.label != act.label {
            turned_back(ctx, id, &a.label, &act.label, now);
        }
        cancel(ctx, a, now, None);
    }
    if needs_approach {
        let sp = speed(ctx, id, now);
        let creature = target.class == 3;
        let goal = match skill {
            _ if aim == Aim::Dash => Goal::point(target.at, sc.num_of(&format!("{skill}_speed"), &ctx.db.character().id().find(id).map(|c| c.kind).unwrap_or_default(), 9.0) as f32, motion::FLAG_AGILE),
            "flee" => Goal {
                kind: motion::GOAL_FLEE,
                target: if creature { target.id as u32 } else { 0 },
                at: target.at,
                keep: dist(here, target.at) + common::laws(ctx).flee_clear,
                speed: sp * common::moves_of(ctx, id, now).flee,
                flags: 0,
                pace: sp * common::moves_of(ctx, id, now).flee,
                far: 0.0,
                apart: 0.0,
            },
            // Movement intents: held to the creature by perception (`motion::FLAG_SIGHT`).
            "follow" if creature => Goal::held(motion::GOAL_CREATURE, target.id as u32, target.at, spacing.distance.unwrap_or(r), 0.0, sp, 0),
            "close_in" => Goal::held(motion::GOAL_CREATURE, target.id as u32, target.at, spacing.distance.unwrap_or(CLOSE_IN_M), 0.0, sp, motion::FLAG_EARLY).apart(spacing.apart.unwrap_or(0.0)),
            "keep_distance" => {
                let (near, far) = spacing.band(dist(here, target.at));
                Goal::held(motion::GOAL_BAND, target.id as u32, target.at, near, far, sp, 0).apart(spacing.apart.unwrap_or(0.0))
            }
            "circle" => {
                let radius = spacing.radius.unwrap_or(dist(here, target.at)).clamp(living_rules::steer::CIRCLE_MIN_M, living_rules::steer::INTENT_MAX_M);
                Goal::held(motion::GOAL_ORBIT, target.id as u32, target.at, radius, spacing.side.unwrap_or(1.0), sp, 0).apart(spacing.apart.unwrap_or(0.0))
            }
            "back_off" if creature => Goal::held(motion::GOAL_FLEE, target.id as u32, target.at, spacing.distance.unwrap_or(BACK_OFF_M), 0.0, sp, 0),
            "back_off" => Goal { kind: motion::GOAL_FLEE, target: 0, at: target.at, keep: spacing.distance.unwrap_or(BACK_OFF_M), speed: sp, flags: 0, pace: sp, far: 0.0, apart: 0.0 },
            "goto" if creature => Goal::creature(target.id as u32, target.at, r, sp, motion::FLAG_EARLY),
            // A walk to a kind of ground (`{"nearest": "forest"}`: `brain` resolves it to the
            // centre of the nearest tile of it) is there only once the walker stands on it, for
            // every controller: the work that follows is done where one stands (clear, plant,
            // graze). Its arrival is reported on the tile's centre, not as the final approach
            // begins (`FLAG_EARLY`), up to `slow_radius` short of it on the ground beside.
            "goto" if on_ground_kind(&target) => Goal::point(target.at, sp, 0),
            "goto" | "wander" | "follow" => Goal::point(target.at, sp, motion::FLAG_EARLY),
            _ if aside => Goal::point(target.at, sp * common::moves_of(ctx, id, now).aside, 0),
            // Closing in on a creature: every look checks whether it is within reach.
            _ if creature => Goal::creature(target.id as u32, target.at, (r - 0.25).max(0.4), sp, motion::FLAG_EACH),
            _ => {
                // Aimed work (building beside, gathering from, reading a sign) stops at the
                // edge of reach instead of walking onto the spot.
                let aimed = r >= 1.0;
                let at = if aimed {
                    let d = dist(here, target.at).max(0.01);
                    let k = (r * 0.7).min(d) / d;
                    let p = (target.at.0 + (here.0 - target.at.0) * k, target.at.1 + (here.1 - target.at.1) * k);
                    if common::map(ctx).free(p.0, p.1) { p } else { target.at }
                } else {
                    target.at
                };
                Goal::point(at, sp, 0)
            }
        };
        // Running on the way, for every controller alike, at the cost of breath: when asked
        // (`run`), on a flight unless asked not to, and on the approach of a blow for a
        // creature whose `motion` law charges (a wolf on the hunt). A dash or stepping aside
        // has its own speed.
        let moves = common::moves_of(ctx, id, now);
        let runs = match skill {
            _ if aim == Aim::Dash || aside => false,
            "flee" => run.unwrap_or(true),
            _ if creature && shape.is_some_and(|s| s.closes_in) => run.unwrap_or(moves.charge),
            _ => run.unwrap_or(false),
        };
        let goal = if runs { goal.run(sp * moves.run) } else { goal };
        if matches!(skill, "follow" | "keep_distance" | "circle") {
            // Held for its own seconds, else as long as one follow lasts; then it is done.
            let secs = if qty > 0 { qty as f32 } else { common::laws(ctx).follow_s };
            act.ends_ms = now + (secs * 1000.0) as u64;
        }
        if let Some(first) = motion::start(ctx, id, goal, now)? {
            if aim == Aim::Dash {
                dashed(ctx, &act, now);
            }
            if aside {
                if let Some(t) = &aside_from {
                    act.target = t.to_ref();
                    let at = Some(target.at);
                    if sc.shows().record(skill) {
                        crate::combat::accepted(ctx, &act, now);
                    }
                    crate::town::shown(ctx, &sc, &act, at, now);
                    act.target = target.to_ref();
                }
            }
            if act.skill == "sleep" {
                common::invalidate_sleeping(ctx);
            }
            ctx.db.activity().insert(act);
            if let Some(ev) = first {
                on_motion(ctx, id, ev, now);
            }
            return Ok(());
        }
        if moving_skill {
            // Already there: done at the next tick.
            act.ends_ms = now;
            if act.skill == "sleep" {
                common::invalidate_sleeping(ctx);
            }
            ctx.db.activity().insert(act);
            return Ok(());
        }
    }
    if moving_skill {
        return Err("already there".into());
    }
    perform(ctx, act, now)
}

/// Enter the performing phase (checks and duration from scripts).
fn perform(ctx: &ReducerContext, mut act: Activity, now: u64) -> Result<(), String> {
    let sc = common::scripts(ctx);
    act.phase = 1;
    // Its check and windup are given the fields they read alone, as a check before the start is
    // (`check_ctx_plan`; docs/COMBAT_PHASE.md step 3); one roll is drawn either way.
    let laws = common::laws(ctx);
    let reads = if laws.check_ctx_plan { Reads::of_start(&sc, &act.skill) } else { Reads::all() };
    let sctx = {
        let _detail = common::detail_span("act.skill_ctx");
        let roll: f32 = crate::seed::rng(ctx).gen_range(0.0..1.0);
        let sctx = skill_ctx_with(ctx, act.id, &act, now, roll, &reads);
        if laws.check_ctx_plan && laws.check_ctx_check {
            let whole = skill_ctx_with(ctx, act.id, &act, now, roll, &Reads::all());
            let (a, b) = ((sc.check(&act.skill, &sctx), sc.duration_ms(&act.skill, &sctx)), (sc.check(&act.skill, &whole), sc.duration_ms(&act.skill, &whole)));
            common::diag(|| "check_ctx:checked", 1);
            if a != b {
                common::diag(|| "check_ctx:differed", 1);
                log::error!("start of {} for {}: check and windup on their plans' fields {a:?} differ from the whole context's {b:?}", act.skill, act.id);
                whole
            } else {
                sctx
            }
        } else {
            sctx
        }
    };
    sc.check(&act.skill, &sctx).inspect_err(|_| refuse(living_rules::outcome::act::CHECK))?;
    let dur = sc.duration_ms(&act.skill, &sctx)?;
    if rooted(&act.skill) {
        motion::stop(ctx, act.id, now);
    }
    act.ends_ms = now + dur.max(100);
    let id = act.id;
    let shape = shape_of(&sc, &act.skill);
    if act.victim != 0 {
        // A move aimed at someone is an event for whom they heed, before anything reads it
        // (the fast lane's count): heed law, nothing when off.
        crate::heed::windup(ctx, id, act.victim, now);
    }
    if shape.is_some_and(|s| s.timed) {
        // The windup starts: the cooldown runs, others see it coming, the use is accepted.
        crate::combat::started(ctx, id, &act.skill, now);
        let here = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
        let at = target_pos(ctx, &act.target, now).unwrap_or(here);
        let aim = living_rules::combat::unit(at.0 - here.0, at.1 - here.1).unwrap_or((0.0, 0.0));
        let until = if shape.is_some_and(|s| s.aim == Aim::Facing) { act.ends_ms } else { act.ends_ms + sc.num_of("combat_recover", &act.skill, 0.0) as u64 };
        crate::combat::set_act(ctx, id, &act.skill, now, act.ends_ms, until, act.victim, aim);
        crate::combat::accepted(ctx, &act, now);
    }
    if act.victim != 0 {
        engage(ctx, id, now);
        engage(ctx, act.victim, now);
        common::wake(ctx, act.victim);
    }
    // What others see: the body turns to its target, the use is kept, the doing is shown.
    if let Some(s) = sc.shows().get(&act.skill) {
        let at = target_pos(ctx, &act.target, now);
        if s.faces && !(act.target.class == 3 && act.target.id as u32 == id) {
            if let Some(p) = at {
                motion::face(ctx, id, p, now);
            }
        }
        if s.record {
            crate::combat::accepted(ctx, &act, now);
        }
        crate::town::shown(ctx, &sc, &act, at, now);
    }
    let menace = shape.is_some_and(|s| s.menace).then_some(act.victim).filter(|v| *v != 0);
    // A held guard takes breath while it is up (and comes back once it drops).
    if shape.is_some_and(|s| s.aim == Aim::Facing) {
        crate::breath::drain(ctx, id, common::pools_of(ctx, id, now).breath.guard_per_s, now);
    }
    let old = ctx.db.activity().id().find(id);
    if act.skill == "sleep" || old.as_ref().is_some_and(|a| a.skill == "sleep") {
        common::invalidate_sleeping(ctx);
    }
    if old.is_some() {
        ctx.db.activity().id().update(act);
    } else {
        ctx.db.activity().insert(act);
    }
    if let Some(victim) = menace {
        threatened(ctx, id, victim, now);
    }
    refresh_rates(ctx, id);
    Ok(())
}

pub fn refresh_rates(ctx: &ReducerContext, id: u32) {
    if let Some(mut v) = ctx.db.vitals().id().find(id) {
        if v.rate_key != 0 {
            v.rate_key = 0;
            ctx.db.vitals().id().update(v);
        }
    }
}

/// Cancel an activity; `why` reports an interruption to the owning node.
/// Why a movement under way ends when its body is put elsewhere (admin `place_near`,
/// `place_at`: `motion::place`).
const RELOCATED: &str = "you were put somewhere else before it was done";
/// Why a movement ends that can no longer end by itself ([`stalled`]).
const STALLED: &str = "it came to a stop before it was done";

/// A body put somewhere else (`motion::place`): a movement under way (phase 0: a walk, an
/// approach, a dash or a jump, which end only by their steering's arrival or loss) is broken
/// off before the body moves, since the steering that would end it stops. The same for players
/// and minds: the use's outcome ("broken off"), the move's end (`fighter.until_ms`), a player's
/// movement held meanwhile (`combat::resume_move`) and the node's report all follow, as for any
/// movement broken off. Work in place (phase 1) runs on by its own timer.
pub fn relocated(ctx: &ReducerContext, id: u32, now: u64) {
    if let Some(a) = ctx.db.activity().id().find(id).filter(|a| a.phase == 0) {
        log::info!("activity {id}: {} broken off: put somewhere else", a.skill);
        cancel_as(ctx, a, now, Some(RELOCATED), living_rules::outcome::act::BROKEN_OFF);
    }
}

/// A movement that can no longer end: in its first phase with no timer (it ends only by its
/// steering's arrival or loss), while the body's steering has no goal and the body has no
/// motion due. Before relocation broke movements off, a teleport left one so for good: a
/// player's dash then held every move (`combat::rooted_now`), and a committed one refused a
/// mind's every new move.
pub fn stalled(ctx: &ReducerContext, a: &Activity) -> bool {
    a.phase == 0
        && a.ends_ms == IDLE
        && ctx.db.steer().id().find(a.id).is_none_or(|s| s.goal == motion::GOAL_NONE)
        && ctx.db.body().id().find(a.id).is_none_or(|b| b.next_ms == IDLE)
}

/// End `a` if it is [`stalled`] (broken off, told truthfully); true when it did. Called where an
/// activity would hold the body: a player's move (`combat::rooted_now`) and any new start
/// (`begin_with`), so no activity defers a body for ever.
pub fn unstick(ctx: &ReducerContext, a: &Activity, now: u64) -> bool {
    if !stalled(ctx, a) {
        return false;
    }
    log::warn!("activity {}: {} (node {}) could no longer end; broken off", a.id, a.skill, a.node);
    cancel_as(ctx, a.clone(), now, Some(STALLED), living_rules::outcome::act::BROKEN_OFF);
    true
}

pub fn cancel(ctx: &ReducerContext, a: Activity, now: u64, why: Option<&str>) {
    cancel_as(ctx, a, now, why, living_rules::outcome::act::BROKEN_OFF);
}

/// A graph leaf's activity under way whose leaf can no longer resolve its target (it went out
/// of sight, died, a role nobody fills now): broken off and told as a failure, as one its
/// completion said no to is, in the same words for a player's command and a mind's plan, once
/// per `repeat_failure_s` (`report`), and counted against its routine. `why`: what happened,
/// `code`: which kind of failure (`living_rules::outcome::act`). The leaf has failed on this look
/// already, so no leaf result is left for it to read a second time. A deliberate act or a
/// player's move is not a leaf's; a committed move runs its course (`combat::committed`): the
/// caller leaves those alone.
pub fn lost(ctx: &ReducerContext, a: Activity, now: u64, why: &str, code: &'static str) {
    let (id, node, revision) = (a.id, a.node, a.revision);
    log::info!("activity {id}: {} (node {node}) broken off: {why}", a.skill);
    routine_outcome(ctx, id, revision, node, false, why, now);
    cancel_as(ctx, a, now, Some(why), code);
    if let Some(mut st) = ctx.db.mind_state().id().find(id).filter(|s| s.last.as_ref().is_some_and(|l| l.node == node && l.revision == revision)) {
        st.last = None;
        ctx.db.mind_state().id().update(st);
    }
}

/// Break off what `a`'s maker was doing because they moved before it was done (a player's move;
/// a skill whose spec says `on_the_move` is never broken off this way). Told in the rules' words
/// (`moved_off(skill)`: "the wave stopped: you moved off before it was done"), code `moved`.
pub fn cancel_moved(ctx: &ReducerContext, a: Activity, now: u64) {
    let why = common::scripts(ctx).text_of("moved_off", &a.skill).unwrap_or_else(|| "you moved".into());
    cancel_as(ctx, a, now, Some(&why), living_rules::outcome::act::MOVED);
}

fn cancel_as(ctx: &ReducerContext, a: Activity, now: u64, why: Option<&str>, code: &'static str) {
    let id = a.id;
    if a.skill == "sleep" {
        common::invalidate_sleeping(ctx);
    }
    ctx.db.activity().id().delete(id);
    let sc = common::scripts(ctx);
    crate::town::unshown(ctx, &sc, id, &a.skill);
    let timed = sc.shapes().timed(&a.skill);
    // A combat move's or a recorded gesture's use is kept to its outcome.
    if timed || sc.shows().record(&a.skill) {
        crate::combat::outcome(ctx, id, &a.skill, &format!("broken off{}", why.map(|w| format!(": {w}")).unwrap_or_default()), now);
    }
    if timed {
        crate::combat::act_until(ctx, id, now);
        // A movement a player asked for while the move held the body (whoever started it:
        // a committed move holds a player's keys too, `combat::rooted_now`).
        crate::combat::resume_move(ctx, id, now);
    }
    if a.phase == 1 && aim_of(&sc, &a.skill) == Aim::Facing {
        crate::breath::ease(ctx, id, now);
    }
    if a.phase == 0 {
        // Keep momentum: a movement that replaces this one takes over from the glide.
        motion::brake(ctx, id, now);
    }
    if a.skill == "sleep" || a.skill == "rest" {
        refresh_rates(ctx, id);
    }
    if let Some(why) = why {
        report(ctx, &a, false, why, now, code);
    }
}

/// `code`: at which point the outcome was decided (`living_rules::outcome::act`).
fn report(ctx: &ReducerContext, a: &Activity, ok: bool, why: &str, now: u64, code: &'static str) {
    let _detail = common::detail_span("act.report");
    if let Some(mut st) = ctx.db.mind_state().id().find(a.id) {
        if a.node != ORPHAN && !held(a.node) {
            st.last = Some(LeafResult { node: a.node, revision: a.revision, ok, why: why.into() });
        }
        st.fails = if ok { 0 } else { st.fails.saturating_add(1) };
        ctx.db.mind_state().id().update(st);
    }
    let repeat = !ok && !news(ctx, a.id, &a.label, why, now);
    // With the `force_outcomes` law, how a blow or shot that resolves at its release came out
    // is told to whoever made it, a mind or a person, in the same words and the same
    // `act_outcome` row (a missile is told when it ends: `missile_told`). One rule for every
    // controller (docs/COMBAT.md, "The outcome of one's own blow or shot").
    let force = common::laws(ctx).force_outcomes && common::scripts(ctx).combat(&a.skill).is_some_and(|s| s.force && !s.missile);
    // A player's own move is reported to the player (`skill_use`, `my_combat`), not the graph,
    // and, for a force skill under `force_outcomes`, told as a mind's is.
    if a.node == PLAYER {
        if force && !repeat {
            tell(ctx, a.id, ok, &a.skill, &a.label, why, now, code, true);
        }
        common::wake(ctx, a.id);
        return;
    }
    // A deliberate act always reports back how it went, and the next one waiting starts.
    if a.node == ACT {
        crate::acts::outcome(ctx, a, ok, why, now, code);
        common::wake(ctx, a.id);
        crate::acts::next(ctx, a.id, now);
        return;
    }
    // Routine successes (gathering a berry, arriving somewhere) are not experiences worth
    // recording; failures and meaningful acts are, and so is every force outcome (above).
    if !repeat && (!ok || force || catalog::skill(&a.skill).is_some_and(|k| k.notable)) {
        tell(ctx, a.id, ok, &a.skill, &a.label, why, now, code, force);
    }
    common::wake(ctx, a.id);
}

/// Tell a character how its action went, as an experience in its own log (and, for a
/// character a person plays, its `act_outcome` row). A mind is told; so is a person playing the
/// character when it failed (their command, refused or broken off), or for any outcome of a
/// force skill under `force_outcomes` (`force`), in the same words. Instinct-only creatures are not.
#[allow(clippy::too_many_arguments)]
fn tell(ctx: &ReducerContext, id: u32, ok: bool, skill: &str, what: &str, why: &str, now: u64, code: &'static str, force: bool) {
    let Some(c) = ctx.db.character().id().find(id) else { return };
    if !c.ai && !(crate::presence::played(ctx, id) && (force || !ok)) {
        return;
    }
    let at = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    let text = if ok { format!("You finished: {what}. {why}") } else { format!("You failed to {what}: {why}") };
    if let Some(line) = percept(ctx, &c, now, "own", id, 0, at, text.trim().to_string(), if ok { 0.08 } else { 0.35 }) {
        let told = crate::outcomes::Told { kind: living_rules::outcome::kind::OWN, ok, skill, code, what, why: if ok { "" } else { why }, other: 0 };
        crate::outcomes::write(ctx, id, line, now, &told, false);
    }
}

/// How a missile ended, for the one who loosed it (`missile_told`).
pub enum Far<'a> {
    /// It reached `victim`; what the blow did ("hit for 14", "blocked, 3 got through").
    Struck(&'a str),
    /// It reached `victim` and killed them.
    Killed,
    /// `victim` dodged it.
    Dodged,
    /// It reached `victim`, and the rules said no to its effect (their words).
    Refused(&'a str),
    /// A wall, rock or shut gate stopped it.
    Wall,
    /// It flew its range and hit nothing.
    Nothing,
}

/// How a missile came out, told to the one who loosed it as far as it sees where it ended (the
/// `force_outcomes` law; docs/COMBAT_MIND.md §3.1): an `own` experience in the words a blow
/// gets ("You finished: bowshot → a wolf. struck a wolf: hit for 14"), or that it flew out of
/// sight. `victim` is whom it reached (0 for a wall or nothing). Whoever made it is told, a mind
/// or a person playing the character (whose line also gets its `act_outcome` row), in the same
/// words; never anyone else. Instinct-only creatures are not.
pub fn missile_told(ctx: &ReducerContext, owner: u32, skill: &str, victim: u32, how: Far, at: (f32, f32), seen_as: Option<&str>, now: u64) {
    if !common::laws(ctx).force_outcomes {
        return;
    }
    let Some(c) = ctx.db.character().id().find(owner) else { return };
    if !c.alive || !(c.ai || crate::presence::played(ctx, owner)) {
        return;
    }
    let Some(eye) = ctx.db.body().id().find(owner) else { return };
    let (w, map) = (common::world(ctx), common::map(ctx));
    let seen = crate::perception::sees(ctx, owner, &eye, at, &w, &map, now);
    let label = match seen_as {
        Some(l) => l.to_string(),
        None if victim != 0 => common::label_for(ctx, &c, victim),
        None => String::new(),
    };
    let (ok, what, why) = match (seen, how) {
        (false, _) => (false, skill.to_string(), "it flew out of your sight".to_string()),
        (true, Far::Struck(dealt)) => (true, format!("{skill} → {label}"), format!("struck {label}: {dealt}")),
        (true, Far::Killed) => (true, format!("{skill} → {label}"), format!("struck {label} and killed them")),
        (true, Far::Dodged) => (false, format!("{skill} → {label}"), format!("{label} dodged it")),
        (true, Far::Refused(why)) => (false, format!("{skill} → {label}"), format!("it reached {label}, but {why}")),
        (true, Far::Wall) => (false, skill.to_string(), "it struck a wall".to_string()),
        (true, Far::Nothing) => (false, skill.to_string(), "it hit nothing".to_string()),
    };
    let text = if ok { format!("You finished: {what}. {why}") } else { format!("You failed to {what}: {why}") };
    if let Some(line) = percept(ctx, &c, now, "own", owner, victim, at, text, if ok { 0.08 } else { 0.2 }) {
        let code = if ok { living_rules::outcome::act::DONE } else { living_rules::outcome::act::FAILED };
        let t = crate::outcomes::Told { kind: living_rules::outcome::kind::OWN, ok, skill, code, what: &what, why: if ok { "" } else { &why }, other: victim };
        crate::outcomes::write(ctx, owner, line, now, &t, false);
    }
}

/// A failure is news unless an identical one (`what` and `why`) came in the last
/// `repeat_failure_s`; news is marked so its repeats are not.
fn news(ctx: &ReducerContext, id: u32, what: &str, why: &str, now: u64) -> bool {
    let Some(mut st) = ctx.db.mind_state().id().find(id) else { return false };
    let key = failure_mark(what, why);
    if st.marks.iter().any(|m| m.node == key && (now.saturating_sub(m.at_ms) as f32) < common::laws(ctx).repeat_failure_s * 1000.0) {
        return false;
    }
    st.marks.retain(|m| m.node != key);
    st.marks.push(Mark { node: key, at_ms: now });
    if st.marks.len() > 24 {
        st.marks.remove(0);
    }
    ctx.db.mind_state().id().update(st);
    true
}

/// A graph's action refused as it would start (`begin` said why). It is a failure like one
/// after starting: counted against its routine and told to the controller, once per
/// `repeat_failure_s` for the same action and reason, as failures are told (`tell`). A guard's first
/// choice refused on every look while a fallback runs counts once a window, not every look.
/// Returns whether it was news (the evaluator then counts it in `fails`).
pub fn refused(ctx: &ReducerContext, id: u32, node: u16, revision: u32, skill: &str, what: &str, why: &str, now: u64) -> bool {
    // A move refused while its cooldown runs ("dodge is not ready yet (0.3 s)", a countdown
    // that differs every tick) is told once per cooldown: the first refusal of this act until the
    // skill is ready again (a streak), not one line a tick. Each refusal is still recorded (its
    // routine's stat), for audit.
    let waiting = format!("{skill} is not ready yet");
    if why.starts_with(&waiting) {
        let until = ctx.db.readiness().id().find(id).and_then(|r| r.ready.iter().find(|t| t.skill == skill).map(|t| t.at_ms)).unwrap_or(now);
        let told = cooldown_news(ctx, id, what, &waiting, until, now);
        routine_outcome(ctx, id, revision, node, false, why, now);
        if told {
            tell(ctx, id, false, skill, what, why, now, refusal(), false);
        }
        return told;
    }
    if !news(ctx, id, what, why, now) {
        return false;
    }
    routine_outcome(ctx, id, revision, node, false, why, now);
    let code = refusal();
    tell(ctx, id, false, skill, what, why, now, code, false);
    true
}

/// A cooldown refusal of `what` is news unless one was told during the same cooldown (its mark
/// holds the time the skill is ready, `until`); news is marked so.
fn cooldown_news(ctx: &ReducerContext, id: u32, what: &str, waiting: &str, until: u64, now: u64) -> bool {
    let Some(mut st) = ctx.db.mind_state().id().find(id) else { return false };
    let key = failure_mark(what, waiting);
    if st.marks.iter().any(|m| m.node == key && now < m.at_ms) {
        return false;
    }
    st.marks.retain(|m| m.node != key);
    st.marks.push(Mark { node: key, at_ms: until.max(now + 1) });
    if st.marks.len() > 24 {
        st.marks.remove(0);
    }
    ctx.db.mind_state().id().update(st);
    true
}

/// A mark slot per failure kind, in its own band (`marks::FAILURES`).
fn failure_mark(label: &str, why: &str) -> u16 {
    let mut h: u32 = 2166136261;
    for b in label.bytes().chain(why.bytes()) {
        h = (h ^ b as u32).wrapping_mul(16777619);
    }
    let band = crate::marks::FAILURES;
    band.start + (h % (band.end - band.start) as u32) as u16
}

/// Record how a routine's action went (the routine owning the action's node, if any).
fn routine_outcome(ctx: &ReducerContext, id: u32, revision: u32, node: u16, ok: bool, why: &str, now: u64) {
    let _detail = common::detail_span("act.routine_outcome");
    let Some(g) = common::compiled(ctx, id, revision) else { return };
    let Some(Some(rid)) = g.routine_of.get(node as usize).copied() else { return };
    let mut s = ctx.db.routine_stat().id().find(rid).unwrap_or(RoutineStat { id: rid, ok: 0, failed: 0, last_fail: String::new(), last_ms: 0 });
    if ok {
        s.ok += 1;
    } else {
        s.failed += 1;
        s.last_fail = why.chars().take(160).collect();
    }
    s.last_ms = now;
    if ctx.db.routine_stat().id().find(rid).is_some() {
        ctx.db.routine_stat().id().update(s);
    } else {
        ctx.db.routine_stat().insert(s);
    }
}

fn finish(ctx: &ReducerContext, a: Activity, ok: bool, why: &str, now: u64) {
    finish_as(ctx, a, ok, why, now, if ok { living_rules::outcome::act::DONE } else { living_rules::outcome::act::FAILED })
}

/// `finish`, with the outcome's code (`living_rules::outcome::act`).
fn finish_as(ctx: &ReducerContext, a: Activity, ok: bool, why: &str, now: u64, code: &'static str) {
    let _detail = common::detail_span("act.finish");
    let sc = common::scripts(ctx);
    // A continuous activity that ends well is still seen until the body's next decision
    // (`town::hold`); anything else stops being shown now.
    if !(ok && a.node != PLAYER && crate::town::hold(ctx, &sc, a.id, &a.skill)) {
        crate::town::unshown(ctx, &sc, a.id, &a.skill);
    }
    let timed = sc.shapes().timed(&a.skill);
    if timed || sc.shows().record(&a.skill) {
        let what = if ok { why.to_string() } else { format!("failed: {why}") };
        crate::combat::outcome(ctx, a.id, &a.skill, &what, now);
    }
    if a.phase == 1 && aim_of(&sc, &a.skill) == Aim::Facing {
        crate::breath::ease(ctx, a.id, now);
    }
    if timed {
        // A dash or a guard has no release: its recovery starts when it ends.
        if matches!(aim_of(&sc, &a.skill), Aim::Dash | Aim::Facing) {
            let until = crate::combat::recovering(ctx, a.id, &a.skill, now);
            crate::combat::act_until(ctx, a.id, until);
        }
        // A movement a player asked for while the move held the body (whoever started it:
        // a committed move holds a player's keys too, `combat::rooted_now`).
        crate::combat::resume_move(ctx, a.id, now);
    }
    if ok {
        common::practise(ctx, a.id, &a.skill);
    }
    if a.node != ORPHAN && !held(a.node) {
        routine_outcome(ctx, a.id, a.revision, a.node, ok, why, now);
    }
    if a.skill == "sleep" {
        common::invalidate_sleeping(ctx);
    }
    ctx.db.activity().id().delete(a.id);
    if a.skill == "sleep" || a.skill == "rest" {
        refresh_rates(ctx, a.id);
    }
    common::count(|k| k.completions += 1);
    report(ctx, &a, ok, why, now, code);
}

/// Advance an activity whose timer is due.
pub fn progress(ctx: &ReducerContext, a: Activity, now: u64) {
    if ctx.db.character().id().find(a.id).map_or(true, |c| !c.alive) {
        if a.skill == "sleep" {
            common::invalidate_sleeping(ctx);
        }
        ctx.db.activity().id().delete(a.id);
        return;
    }
    if a.phase == 1 {
        return complete(ctx, a, now);
    }
    common::diag(|| "act:other", 1);
    match a.skill.as_str() {
        "follow" | "keep_distance" | "circle" => {
            motion::brake(ctx, a.id, now);
            finish(ctx, a, true, "", now);
        }
        // A movement that found itself already there.
        "goto" | "wander" | "flee" | "close_in" | "back_off" => finish(ctx, a, true, "", now),
        s if aim_of(&common::scripts(ctx), s) == Aim::Dash || common::scripts(ctx).shows().aside(s) => finish(ctx, a, true, "", now),
        // Approaches are driven by steering events.
        _ => {
            let mut a = a;
            a.ends_ms = IDLE;
            ctx.db.activity().id().update(a);
        }
    }
}

/// A timed move goes off: the recovery starts, and those who can see it see the move go off
/// (a missile shows its own launch instead).
fn release(ctx: &ReducerContext, sc: &living_rules::script::Scripts, a: &Activity, now: u64) {
    let _detail = common::detail_span("act.release");
    let shape = shape_of(sc, &a.skill);
    if shape.is_some_and(|s| s.timed && s.aim != Aim::Facing) {
        crate::combat::released(ctx, a.id, &a.skill, now);
        let until = crate::combat::recovering(ctx, a.id, &a.skill, now);
        crate::combat::act_until(ctx, a.id, until);
        let here = ctx.db.body().id().find(a.id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
        let at = target_pos(ctx, &a.target, now).unwrap_or(here);
        let dir = living_rules::combat::unit(at.0 - here.0, at.1 - here.1).unwrap_or((0.0, 0.0));
        if shape.is_some_and(|s| !s.missile) {
            crate::combat::show(ctx, now, crate::combat::Seen { kind: living_rules::combat::seen::RELEASE, actor: a.id, target: a.victim, skill: sc.shapes().code(&a.skill), at: here, dir, ..Default::default() });
        }
    }
}

/// Whether `victim` is getting away from a move begun at `since` by a dash that evades (the
/// rules' combat shape: `aim: "dash"` and `evades`): one under way, or one started since then
/// (its cooldown's start).
fn evaded_since(ctx: &ReducerContext, victim: u32, since: u64) -> bool {
    let sc = common::scripts(ctx);
    let evades = |skill: &str| shape_of(&sc, skill).is_some_and(|s| s.aim == Aim::Dash && s.evades);
    ctx.db.activity().id().find(victim).is_some_and(|v| evades(&v.skill))
        || ctx.db.readiness().id().find(victim).is_some_and(|r| r.ready.iter().any(|t| t.from_ms >= since && evades(&t.skill)))
}

/// A blow dodged: both sides perceive it, it is shown as DODGED to them and to those who see
/// it, and the fight stays engaged. Returns what came of it.
fn dodged(ctx: &ReducerContext, attacker: u32, vc: &Character, skill: &str, from: (f32, f32), at_v: (f32, f32), now: u64) -> String {
    let _detail = common::detail_span("act.dodged");
    let victim = vc.id;
    percept(ctx, vc, now, "combat", attacker, victim, at_v, format!("You dodged {}'s attack.", common::label_for(ctx, vc, attacker)), 0.6);
    if let Some(ac) = ctx.db.character().id().find(attacker) {
        percept(ctx, &ac, now, "combat", victim, attacker, at_v, format!("{} dodged your attack.", common::label_cap(ctx, &ac, victim)), 0.6);
    }
    common::wake(ctx, victim);
    fight_report(ctx, victim, attacker, now);
    fight_report(ctx, attacker, victim, now);
    let code = common::scripts(ctx).shapes().code(skill);
    crate::combat::show(ctx, now, crate::combat::Seen { kind: living_rules::combat::seen::DODGED, actor: attacker, target: victim, skill: code, at: at_v, dir: living_rules::combat::unit(at_v.0 - from.0, at_v.1 - from.1).unwrap_or((0.0, 0.0)), ..Default::default() });
    "dodged".into()
}

/// How a dash that evades ends when nothing reached it while it lasted (`finish`).
const MADE_WAY: &str = "made way";

/// A blow or a missile reaches `vc` after a dodge of its own had ended: a dodge made while that
/// blow was already coming (it ended after the blow began: the windup's start, or the shot's).
/// What the dodger perceives is its own dodge ending and then the blow landing, so it is told
/// that, as the dodge's outcome and once (that use's `skill_use` outcome says it): "You failed to
/// dodge: it was over before the blow came". No timing it could not know; a person playing the
/// character is told the same (`tell`, its `act_outcome` row).
fn dodge_too_early(ctx: &ReducerContext, vc: &Character, attacker: u32, skill: &str, missile: Option<&str>, now: u64) {
    let _detail = common::detail_span("act.dodge_too_early");
    let sc = common::scripts(ctx);
    let Some(began) = ctx.db.skill_use().actor().filter(attacker).filter(|u| u.skill == skill && u.accepted_ms != 0 && u.accepted_ms <= now).map(|u| u.accepted_ms).max() else { return };
    let dash = |s: &str| sc.combat(s).is_some_and(|c| c.aim == Aim::Dash && c.evades);
    let Some(mut u) = ctx.db.skill_use().actor().filter(vc.id).filter(|u| u.outcome == MADE_WAY && (began..=now).contains(&u.outcome_ms) && dash(&u.skill)).max_by_key(|u| u.outcome_ms) else { return };
    let came = match missile {
        Some(m) => format!("the {}", m.strip_prefix("an ").or_else(|| m.strip_prefix("a ")).unwrap_or(m)),
        None => "the blow".to_string(),
    };
    let why = format!("it was over before {came} came");
    u.outcome = format!("{MADE_WAY}: {why}");
    let skill = u.skill.clone();
    let u = ctx.db.skill_use().id().update(u);
    crate::combat::sent(ctx, "outcome", u, now);
    tell(ctx, vc.id, false, &skill, &skill, &why, now, living_rules::outcome::act::FAILED, true);
}

/// Steering reports on the movement of an activity that is still on its way.
pub fn on_motion(ctx: &ReducerContext, id: u32, ev: Event, now: u64) {
    let Some(a) = ctx.db.activity().id().find(id) else { return };
    if a.phase != 0 {
        return;
    }
    if ctx.db.character().id().find(id).map_or(true, |c| !c.alive) {
        if a.skill == "sleep" {
            common::invalidate_sleeping(ctx);
        }
        ctx.db.activity().id().delete(id);
        return;
    }
    match ev {
        Event::Lost(why) => {
            crate::latency::nav(ctx, id, "motion_lost", u64::from(a.revision), format_args!("{}", a.skill));
            let why = match a.skill.as_str() {
                "follow" => "lost them".to_string(),
                "goto" | "wander" if why == "the way is blocked" => "could not get there".to_string(),
                _ => why,
            };
            finish(ctx, a, false, &why, now)
        }
        Event::Arrived => match a.skill.as_str() {
            "goto" | "wander" | "flee" | "close_in" | "back_off" => finish(ctx, a, true, "", now),
            s if aim_of(&common::scripts(ctx), s) == Aim::Dash || common::scripts(ctx).shows().aside(s) => finish(ctx, a, true, MADE_WAY, now),
            "follow" | "keep_distance" | "circle" => {}
            _ => {
                let here = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
                let Some(tp) = target_pos(ctx, &a.target, now) else {
                    motion::stop(ctx, id, now);
                    return finish(ctx, a, false, "it is gone", now);
                };
                let r = reach(ctx, &a.skill);
                let d = dist(here, tp);
                // A creature's reach is checked on every look; a place's once the walk ends.
                let close = if a.target.class == 3 { d <= r + 0.25 } else { d <= r + 1.2 };
                if close {
                    let act = Activity { phase: 1, ..a.clone() };
                    if let Err(why) = perform(ctx, act, now) {
                        motion::stop(ctx, id, now);
                        finish_as(ctx, a, false, &why, now, refusal());
                    }
                } else if a.target.class != 3 {
                    motion::route_exit(id, now, "arrival_out_of_reach");
                    finish(ctx, a, false, "could not get there", now);
                }
            }
        },
    }
}

fn complete(ctx: &ReducerContext, mut a: Activity, now: u64) {
    let _detail = common::detail_span("act.complete");
    let sc = common::scripts(ctx);
    let sctx = skill_ctx(ctx, a.id, &a, now);
    let own_withdraw = is_own_bond_withdraw(ctx, a.id, &a.skill, a.target.class, a.target.id, a.offer, a.record, bond_id_of(&a), now);
    // Targets can change or leave while the action runs. One that got away by a dash that
    // evades (its `<skill>_combat()` shape) dodged the move, and everyone who sees it sees a
    // dodge, as within reach; one that walked out of reach did not. Withdrawing one's own
    // outgoing bond offer needs no reach to the receiver.
    if !own_withdraw && a.target.class == 3 && sctx.target.dist > reach(ctx, &a.skill) + 1.0 {
        if a.victim != 0 && evaded_since(ctx, a.victim, a.started_ms) {
            release(ctx, &sc, &a, now);
            let from = ctx.db.body().id().find(a.id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
            engage(ctx, a.id, now);
            engage(ctx, a.victim, now);
            crate::heed::contact(ctx, a.id, a.victim, "dodged", now);
            common::count(|k| k.dodged += 1);
            if let Some(vc) = ctx.db.character().id().find(a.victim) {
                let at_v = ctx.db.body().id().find(a.victim).map(|b| pos(&b, now)).unwrap_or(from);
                let summary = dodged(ctx, a.id, &vc, &a.skill, from, at_v, now);
                return finish(ctx, a, true, &summary, now);
            }
        }
        return finish(ctx, a, false, "they moved away", now);
    }
    common::diag(|| format!("act:complete:{}", a.skill), 1);
    let check = common::detail_span("act.check");
    if let Err(why) = sc.check(&a.skill, &sctx) {
        drop(check);
        return finish(ctx, a, false, &why, now);
    }
    drop(check);
    let done = common::detail_span("act.done");
    let effects = match sc.done(&a.skill, &sctx) {
        Ok(e) => e,
        Err(e) => {
            log::warn!("skill {} script error: {e}", a.skill);
            return finish(ctx, a, false, "something went wrong", now);
        }
    };
    drop(done);
    release(ctx, &sc, &a, now);
    match apply(ctx, &mut a, &sctx, effects, now) {
        Ok(summary) => {
            // What the rules make of it having been done (`on_<skill>`).
            let after = common::detail_span("act.after_skill");
            crate::records::after_skill(ctx, &sctx, now);
            drop(after);
            finish(ctx, a, true, &summary, now)
        },
        Err(why) => finish(ctx, a, false, &why, now),
    }
}

fn apply(ctx: &ReducerContext, a: &mut Activity, sctx: &SkillCtx, effects: Vec<Effect>, now: u64) -> Result<String, String> {
    let _detail = common::detail_span("act.apply");
    let me = a.id;
    let at = ctx.db.body().id().find(me).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    let my_name = common::name_of(ctx, me);
    // How the actor refers to others in what it is told of its own acts (the chronicle, the
    // developers' record, keeps names).
    let me_c = ctx.db.character().id().find(me);
    let seen_as = |id: u32| me_c.as_ref().map(|c| common::label_for(ctx, c, id)).unwrap_or_else(|| common::name_of(ctx, id));
    let mut notes = Vec::new();
    for e in effects {
        match e {
            Effect::Add { item, qty } => {
                if catalog::item(&item).is_none() {
                    return Err(format!("unknown item {item}"));
                }
                common::inv_add(ctx, me as u64, &item, qty);
                notes.push(format!("+{qty} {item}"));
                if a.skill == "craft" || a.skill == "cook" {
                    let verb = if a.skill == "craft" { "made" } else { "cooked" };
                    witnessed(ctx, now, at, "craft", me, 0, &format!("{{a}} {verb} {} {}", if qty == 1 { "a" } else { "some" }, item.replace('_', " ")), 0.3, &[me]);
                }
            }
            Effect::Remove { item, qty } => common::inv_remove(ctx, me as u64, &item, qty)?,
            Effect::Harvest { qty } => {
                let spot = ctx.db.resource_node().id().find(a.target.id).ok_or("resource gone")?;
                // A spot of a shared stock takes from the node that holds it.
                let mut n = common::stock_of(ctx, &spot);
                let have = common::amount_now(ctx, &n, now);
                if have < qty {
                    return Err(format!("the {} is depleted", n.kind));
                }
                n.amount = have - qty;
                n.at_ms = now;
                common::invalidate_resources(ctx, Some(n.chunk));
                ctx.db.resource_node().id().update(n);
            }
            Effect::Vitals { hp, hunger, energy } => {
                if let Some(mut v) = ctx.db.vitals().id().find(me) {
                    common::settle(ctx, &mut v, now);
                    v.hp = (v.hp + hp).clamp(0.0, v.max_hp);
                    v.hunger = (v.hunger + hunger).clamp(0.0, 100.0);
                    v.energy = (v.energy + energy).clamp(0.0, 100.0);
                    v.rate_key = 0;
                    ctx.db.vitals().id().update(v);
                }
            }
            Effect::Spend { pool, amount } => crate::breath::spend(ctx, me, &pool, amount, now),
            Effect::Heal { amount } => {
                let patient = a.target.id as u32;
                if let Some(mut v) = ctx.db.vitals().id().find(patient) {
                    common::settle(ctx, &mut v, now);
                    v.hp = (v.hp + amount).min(v.max_hp);
                    v.rate_key = 0;
                    ctx.db.vitals().id().update(v);
                }
                if patient != me {
                    if let Some(pc) = ctx.db.character().id().find(patient) {
                        percept(ctx, &pc, now, "care", me, patient, at, format!("{} tended your wounds.", common::label_cap(ctx, &pc, me)), 0.6);
                    }
                    witnessed(ctx, now, at, "care", me, patient, "{a} tended {b}'s wounds", 0.3, &[me, patient]);
                }
                crate::combat::refresh_band(ctx, patient, now);
                // Players see a heal by a combat skill (one the rules give a combat shape).
                let code = common::scripts(ctx).shapes().code(&a.skill);
                if code != 0 {
                    let pp = ctx.db.body().id().find(patient).map(|b| pos(&b, now)).unwrap_or(at);
                    crate::combat::show(ctx, now, crate::combat::Seen { kind: living_rules::combat::seen::HEALED, actor: me, target: patient, skill: code, at: pp, amount, ..Default::default() });
                }
                notes.push(format!("healed {amount:.0}"));
            }
            Effect::Damage { amount } => {
                let victim = a.target.id as u32;
                let melee = has(&common::scripts(ctx), &a.skill, |s| s.melee);
                // A melee blow lands only on someone still within reach when the windup ends:
                // stepping back or running during a telegraphed swing makes it miss.
                if melee {
                    let p = |id: u32| ctx.db.body().id().find(id).map(|b| pos(&b, now));
                    if let (Some(pa), Some(pv)) = (p(me), p(victim)) {
                        let kind = ctx.db.character().id().find(me).map(|c| c.kind).unwrap_or_default();
                        if dist(pa, pv) > reach(ctx, &a.skill) + common::scripts(ctx).num_of("lunge", &kind, 0.6) as f32 {
                            missed(ctx, me, victim, pv, &a.skill, now);
                            notes.push("missed".into());
                            continue;
                        }
                    }
                }
                notes.push(damage(ctx, me, victim, amount, &a.skill, None, at, now));
            }
            Effect::Give { item, qty } => {
                let to = a.target.id as u32;
                common::inv_remove(ctx, me as u64, &item, qty)?;
                common::inv_add(ctx, to as u64, &item, qty);
                move_tablets(ctx, &item, me as u64, to as u64, qty);
                let to_name = common::name_of(ctx, to);
                common::chronicle(ctx, now, "give", me, to, at, format!("{my_name} gave {qty} {item} to {to_name}"));
                if let Some(c) = ctx.db.character().id().find(to) {
                    percept(ctx, &c, now, "gift", me, to, at, format!("{} gave you {qty} {item}", common::label_cap(ctx, &c, me)), 0.8);
                }
                witnessed(ctx, now, at, "gift", me, to, &format!("{{a}} gave {qty} {item} to {{b}}"), 0.35, &[me, to]);
                notes.push(format!("gave {qty} {item} to {}", seen_as(to)));
            }
            Effect::Seize { item, qty } => {
                let from = a.target.id as u32;
                common::inv_remove(ctx, from as u64, &item, qty)?;
                common::inv_add(ctx, me as u64, &item, qty);
                move_tablets(ctx, &item, from as u64, me as u64, qty);
                let from_name = common::name_of(ctx, from);
                common::chronicle(ctx, now, "seize", me, from, at, format!("{my_name} seized {qty} {item} from {from_name}"));
                if let Some(c) = ctx.db.character().id().find(from) {
                    percept(ctx, &c, now, "seize", me, from, at, format!("{} took {qty} {item} from you by force", common::label_cap(ctx, &c, me)), 0.95);
                }
                witnessed(ctx, now, at, "seize", me, from, &format!("{{a}} took {qty} {item} from {{b}} by force"), 0.8, &[me, from]);
                notes.push(format!("seized {qty} {item} from {}", seen_as(from)));
            }
            Effect::Store { item, qty } => {
                common::inv_remove(ctx, me as u64, &item, qty)?;
                common::inv_add(ctx, STRUCTURE_BIT | a.target.id, &item, qty);
                move_tablets(ctx, &item, me as u64, STRUCTURE_BIT | a.target.id, qty);
                notes.push(format!("stored {qty} {item}"));
            }
            Effect::Take { item, qty } => {
                common::inv_remove(ctx, STRUCTURE_BIT | a.target.id, &item, qty)?;
                common::inv_add(ctx, me as u64, &item, qty);
                move_tablets(ctx, &item, STRUCTURE_BIT | a.target.id, me as u64, qty);
                notes.push(format!("took {qty} {item}"));
                // Whether taking it is theft is the `theft(a)` law's to say.
                if let Some(s) = ctx.db.structure().id().find(a.target.id).filter(|_| common::scripts(ctx).holds("theft", sctx)) {
                    crate::perceive::witnessed_owned(ctx, now, at, "took", me, s.owner, &s.kind, &format!("{{a}} took {qty} {item} from {{b}}'s {}", s.kind), 0.5, &[me]);
                }
            }
            Effect::Bond => {
                notes.push(bond(ctx, me, a.target.id as u32, at, now)?);
            }
            Effect::Signal => {
                notes.push(perceive::signal(ctx, me, &a.item, now)?);
            }
            Effect::Yield => notes.push(give_in(ctx, me, a, at, now)),
            Effect::Hail => notes.push(crate::town::hail(ctx, me, a, at, now)?),
            Effect::Host { until_hour } => notes.push(crate::town::host(ctx, me, a, at, until_hour, now)?),
            Effect::Reveal { what, secs } => {
                if a.target.class != 3 {
                    return Err("no one to look over".into());
                }
                let target = a.target.id as u32;
                crate::perception::reveal(ctx, me, target, &what, secs, now);
                // What the look shows, as the observer now perceives it (the same projection
                // its scene and a player's view carry).
                if let (Some(c), Some(t)) = (ctx.db.character().id().find(me), ctx.db.character().id().find(target)) {
                    let label = crate::perception::label(ctx, &c, target, now);
                    let seen = crate::perception::health_seen(ctx, &c, &t, now).map_or_else(|| "you cannot tell".to_string(), |h| h.words());
                    percept(ctx, &c, now, "appraise", target, 0, at, format!("You look {label} over: {seen}."), 0.3);
                    notes.push(format!("{label} has {seen}"));
                }
            }
            Effect::Launch => {
                let sc = common::scripts(ctx);
                let spec = sc.missile(&a.skill, &skill_ctx(ctx, me, a, now))?;
                let to = target_pos(ctx, &a.target, now).unwrap_or(at);
                let dir = living_rules::combat::unit(to.0 - at.0, to.1 - at.1).ok_or("nowhere to aim")?;
                crate::combat::launch(ctx, me, &a.skill, at, dir, spec, now);
                notes.push("loosed".into());
            }
            Effect::Teach { technique } => {
                let learner = a.target.id as u32;
                if living_rules::catalog::technique(&technique).is_none() {
                    return Err(format!("{technique} is not a technique"));
                }
                if !common::learn(ctx, learner, &technique, &format!("taught by {my_name}"), now) {
                    return Err("they already knew it".into());
                }
                let ln = common::name_of(ctx, learner);
                if let Some(c) = ctx.db.character().id().find(learner) {
                    percept(ctx, &c, now, "learned", me, learner, at, format!("{} taught you {technique} ({}).", common::label_cap(ctx, &c, me), technique_help(&technique)), 0.85);
                }
                common::chronicle(ctx, now, "learn", me, learner, at, format!("{my_name} taught {ln} {technique}"));
                witnessed(ctx, now, at, "taught", me, learner, &format!("{{a}} taught {{b}} {technique}"), 0.4, &[me, learner]);
                notes.push(format!("taught {} {technique}", seen_as(learner)));
            }
            Effect::Learn { technique } => {
                if living_rules::catalog::technique(&technique).is_some() && common::learn(ctx, me, &technique, "worked it out", now) {
                    if let Some(c) = ctx.db.character().id().find(me) {
                        percept(ctx, &c, now, "learned", me, 0, at, format!("While tinkering you worked out {technique}: {}.", technique_help(&technique)), 0.9);
                    }
                    common::chronicle(ctx, now, "learn", me, 0, at, format!("{my_name} worked out {technique}"));
                    notes.push(format!("worked out {technique}"));
                } else {
                    notes.push("learned nothing new".into());
                }
            }
            Effect::Rework => {
                let note = crate::mind::rework(ctx, me, &a.item, &a.text, now);
                if let Some(c) = ctx.db.character().id().find(me) {
                    percept(ctx, &c, now, "self", me, 0, at, note.clone(), 0.6);
                }
                notes.push(note);
            }
            Effect::Write => {
                let w = common::world(ctx);
                let _ = w;
                let holder = if a.item == "sign" {
                    common::invalidate_structures(ctx);
                    let s = ctx.db.structure().insert(Structure { id: 0, kind: "sign".into(), x: at.0, y: at.1, chunk: chunk_of(at.0, at.1), owner: me, built_ms: now, lit_until_ms: 0 });
                    STRUCTURE_BIT | s.id
                } else {
                    common::inv_add(ctx, me as u64, "tablet", 1);
                    me as u64
                };
                ctx.db.artifact().insert(Artifact { id: 0, kind: a.item.clone(), holder, author: me, author_name: my_name.clone(), written_ms: now, topic: a.topic.clone(), text: a.text.clone() });
                let what = if a.item == "sign" { "put up a sign" } else { "wrote a tablet" };
                common::chronicle(ctx, now, "write", me, 0, at, format!("{my_name} {what}: “{}”", a.text.chars().take(120).collect::<String>()));
                witnessed(ctx, now, at, "wrote", me, 0, &format!("{{a}} {what}"), 0.35, &[me]);
                notes.push(what.into());
            }
            Effect::Read => {
                let art = match a.target.class {
                    5 => ctx.db.artifact().id().find(a.target.id),
                    2 => ctx.db.artifact().holder().filter(STRUCTURE_BIT | a.target.id).next(),
                    _ => None,
                }
                .ok_or("there is nothing written here")?;
                let (epoch, day) = common::epoch_day(ctx);
                let written = if art.written_ms == 0 { "long ago".to_string() } else { format!("on day {}", living_rules::day_of(art.written_ms, epoch, day)) };
                let mut text = format!("You read {}'s {} (written {written}): “{}”", art.author_name, art.kind, art.text);
                if !art.topic.is_empty() && living_rules::catalog::technique(&art.topic).is_some() {
                    if common::learn(ctx, me, &art.topic, &format!("read {}'s {}", art.author_name, art.kind), now) {
                        text.push_str(&format!(" From it you learn {}: {}.", art.topic, technique_help(&art.topic)));
                        common::chronicle(ctx, now, "learn", me, art.author, at, format!("{my_name} learned {} from {}'s {}", art.topic, art.author_name, art.kind));
                    }
                }
                if ctx.db.familiar().by_actor_thing().filter((me, FAM_ARTIFACT | art.id)).next().is_none() {
                    ctx.db.familiar().insert(Familiar { id: 0, actor: me, thing: FAM_ARTIFACT | art.id, first_ms: now, last_ms: now, times: 1 });
                }
                if let Some(c) = ctx.db.character().id().find(me) {
                    percept(ctx, &c, now, "read", art.author, me, at, text, 0.8);
                }
                notes.push(format!("read {}'s {}", art.author_name, art.kind));
            }
            Effect::Offer => {
                let to = a.target.id as u32;
                if a.want.is_empty() || living_rules::catalog::item(&a.want).is_none() {
                    return Err("say what you want in return".into());
                }
                let give_qty = a.qty.max(1);
                for o in ctx.db.trade_offer().from().filter(me).map(|o| o.id).collect::<Vec<_>>() {
                    ctx.db.trade_offer().id().delete(o);
                }
                let until_ms = now + (common::laws(ctx).trade_window_s * 1000.0) as u64;
                let made = ctx.db.trade_offer().insert(TradeOffer { id: 0, from: me, to, give_item: a.item.clone(), give_qty, want_item: a.want.clone(), want_qty: a.want_qty.max(1), at_ms: now, until_ms });
                if let Some(c) = ctx.db.character().id().find(to) {
                    let text = format!("{} offers you {give_qty} {} for {} {}.", common::label_cap(ctx, &c, me), a.item, a.want_qty.max(1), a.want);
                    percept(ctx, &c, now, "offer", me, to, at, text.clone(), 0.85);
                    if c.ai {
                        perceive::request_deliberation(ctx, to, &format!("{text} You may accept or decline it (offer {}), or let it pass.", made.id), now);
                    }
                }
                notes.push(format!("offered {give_qty} {} for {} {}", a.item, a.want_qty.max(1), a.want));
            }
            Effect::Accept { offer } => {
                let from = a.target.id as u32;
                let offer = answered_offer(ctx, me, from, offer, now)?;
                if common::inv_count(ctx, from as u64, &offer.give_item) < offer.give_qty {
                    return Err(format!("they no longer have {} {}", offer.give_qty, offer.give_item));
                }
                if common::inv_count(ctx, me as u64, &offer.want_item) < offer.want_qty {
                    return Err(format!("you don't have {} {}", offer.want_qty, offer.want_item));
                }
                common::inv_remove(ctx, from as u64, &offer.give_item, offer.give_qty)?;
                common::inv_add(ctx, me as u64, &offer.give_item, offer.give_qty);
                common::inv_remove(ctx, me as u64, &offer.want_item, offer.want_qty)?;
                common::inv_add(ctx, from as u64, &offer.want_item, offer.want_qty);
                move_tablets(ctx, &offer.give_item, from as u64, me as u64, offer.give_qty);
                move_tablets(ctx, &offer.want_item, me as u64, from as u64, offer.want_qty);
                ctx.db.trade_offer().id().delete(offer.id);
                let fname = common::name_of(ctx, from);
                let deal = format!("{} {} for {} {}", offer.give_qty, offer.give_item, offer.want_qty, offer.want_item);
                common::chronicle(ctx, now, "trade", from, me, at, format!("{fname} and {my_name} traded {deal}"));
                if let Some(c) = ctx.db.character().id().find(from) {
                    percept(ctx, &c, now, "trade", me, from, at, format!("{} accepted your trade: {deal}.", common::label_cap(ctx, &c, me)), 0.8);
                }
                witnessed(ctx, now, at, "trade", from, me, &format!("{{a}} and {{b}} traded {deal}"), 0.4, &[me, from]);
                notes.push(format!("traded with {}: {deal}", seen_as(from)));
            }
            Effect::Decline { offer, bond } => {
                // This only ends it: the rules word the outcome and tell the other party and
                // onlookers (`tell`, `witness`).
                if bond != 0 {
                    let o = answered_bond(ctx, me, a.target.id as u32, bond, now)?;
                    if o.from == me && a.label.starts_with("decline") {
                        a.label = a.label.replacen("decline", "withdraw", 1);
                    }
                    ctx.db.bond_offer().id().delete(o.id);
                } else {
                    let o = answered_offer(ctx, me, a.target.id as u32, offer, now)?;
                    ctx.db.trade_offer().id().delete(o.id);
                }
            }
            Effect::Found => {
                if ctx.db.membership().member().find(me).is_some() {
                    return Err("leave your community first".into());
                }
                let name: String = a.text.trim().chars().take(40).collect();
                if ctx.db.community().iter().any(|c| c.name.eq_ignore_ascii_case(&name)) {
                    return Err(format!("{name} already exists"));
                }
                let c = ctx.db.community().insert(Community { id: 0, name: name.clone(), founder: me, founded_ms: now, home_x: at.0, home_y: at.1 });
                ctx.db.membership().insert(Membership { id: 0, community: c.id, member: me, since_ms: now });
                crate::perception::membership_changed(ctx, Some(me));
                crate::perception::answers_changed();
                crate::perception::knowledge_changed(ctx, None);
                common::chronicle(ctx, now, "community", me, 0, at, format!("{my_name} founded {name}"));
                witnessed(ctx, now, at, "community", me, 0, &format!("{{a}} founded a community called {name}"), 0.6, &[me]);
                notes.push(format!("founded {name}"));
            }
            Effect::Join => {
                let other = a.target.id as u32;
                let m = ctx.db.membership().member().find(other).ok_or("they belong to no community")?;
                if ctx.db.membership().member().find(me).map_or(false, |x| x.community == m.community) {
                    return Err("you already belong to it".into());
                }
                for r in ctx.db.join_request().asker().filter(me).map(|r| r.id).collect::<Vec<_>>() {
                    ctx.db.join_request().id().delete(r);
                }
                ctx.db.join_request().insert(JoinRequest { id: 0, asker: me, community: m.community, at_ms: now });
                let cname = ctx.db.community().id().find(m.community).map(|c| c.name).unwrap_or_default();
                if let Some(c) = ctx.db.character().id().find(other) {
                    percept(ctx, &c, now, "community", me, other, at, format!("{} asks to join {cname}.", common::label_cap(ctx, &c, me)), 0.85);
                    if c.ai {
                        perceive::request_deliberation(ctx, other, &format!("{my_name} asks to join {cname}. You may welcome them or not."), now);
                    }
                }
                notes.push(format!("asked to join {cname}"));
            }
            Effect::Welcome => {
                let asker = a.target.id as u32;
                let mine = ctx.db.membership().member().find(me).ok_or("you belong to no community")?;
                let req = ctx
                    .db
                    .join_request()
                    .asker()
                    .filter(asker)
                    .find(|r| r.community == mine.community && now.saturating_sub(r.at_ms) as f32 <= common::laws(ctx).join_window_s * 1000.0)
                    .ok_or("they have not asked to join")?;
                ctx.db.join_request().id().delete(req.id);
                if let Some(old) = ctx.db.membership().member().find(asker) {
                    ctx.db.membership().id().delete(old.id);
                    crate::perception::membership_changed(ctx, Some(asker));
                    crate::perception::answers_changed();
                }
                ctx.db.membership().insert(Membership { id: 0, community: mine.community, member: asker, since_ms: now });
                crate::perception::membership_changed(ctx, Some(asker));
                crate::perception::answers_changed();
                crate::perception::knowledge_changed(ctx, None);
                let cname = ctx.db.community().id().find(mine.community).map(|c| c.name).unwrap_or_default();
                let an = common::name_of(ctx, asker);
                common::chronicle(ctx, now, "community", asker, me, at, format!("{an} joined {cname}, welcomed by {my_name}"));
                if let Some(c) = ctx.db.character().id().find(asker) {
                    percept(ctx, &c, now, "community", me, asker, at, format!("{} welcomed you into {cname}.", common::label_cap(ctx, &c, me)), 0.9);
                }
                witnessed(ctx, now, at, "community", asker, me, &format!("{{a}} joined {cname}, welcomed by {{b}}"), 0.5, &[me, asker]);
                notes.push(format!("welcomed {} into {cname}", seen_as(asker)));
            }
            Effect::Leave => {
                let m = ctx.db.membership().member().find(me).ok_or("you belong to no community")?;
                let cname = ctx.db.community().id().find(m.community).map(|c| c.name).unwrap_or_default();
                ctx.db.membership().id().delete(m.id);
                crate::perception::membership_changed(ctx, Some(me));
        crate::perception::answers_changed();
                crate::perception::answers_changed();
                crate::perception::knowledge_changed(ctx, None);
                common::chronicle(ctx, now, "community", me, 0, at, format!("{my_name} left {cname}"));
                witnessed(ctx, now, at, "community", me, 0, &format!("{{a}} left {cname}"), 0.6, &[me]);
                notes.push(format!("left {cname}"));
            }
            Effect::Graze => {
                common::graze_pasture(ctx, chunk_of(at.0, at.1), now);
            }
            Effect::Plant => {
                let sc = common::scripts(ctx);
                common::invalidate_resources(ctx, None);
                ctx.db.resource_node().insert(ResourceNode {
                    id: 0,
                    kind: "berry_bush".into(),
                    x: at.0,
                    y: at.1,
                    chunk: chunk_of(at.0, at.1),
                    amount: 0.0,
                    max: sc.num_of("planted_max", "berry_bush", 5.0) as f32,
                    regen: sc.regrow_per_min("berry_bush", 1.0) as f32,
                    at_ms: now,
                    pool: 0,
                });
                common::chronicle(ctx, now, "plant", me, 0, at, format!("{my_name} planted a berry bush"));
                notes.push("planted a berry bush".into());
            }
            Effect::Build { kind } if kind == "road" => {
                common::set_tile(ctx, at.0.floor() as i32, at.1.floor() as i32, living_rules::map::Terrain::Road)?;
                notes.push("laid road".into());
            }
            Effect::Build { kind } if kind == "clearing" => {
                let (x, y) = (at.0.floor() as i32, at.1.floor() as i32);
                if common::map(ctx).get(x, y) != living_rules::map::Terrain::Forest {
                    return Err("there is no forest here any more".into());
                }
                common::set_tile(ctx, x, y, living_rules::map::Terrain::Grass)?;
                notes.push("cleared the forest here".into());
            }
            Effect::Build { kind } if kind == "bridge" => {
                let (tx, ty) = (a.target.x.floor() as i32, a.target.y.floor() as i32);
                if (at.0.floor() as i32, at.1.floor() as i32) == (tx, ty) {
                    return Err("stand beside the water where the bridge goes".into());
                }
                if common::map(ctx).get(tx, ty) != living_rules::map::Terrain::Water {
                    return Err("a bridge goes on water".into());
                }
                common::set_tile(ctx, tx, ty, living_rules::map::Terrain::Road)?;
                let p = (tx as f32 + 0.5, ty as f32 + 0.5);
                common::chronicle(ctx, now, "build", me, 0, p, format!("{my_name} built a bridge"));
                witnessed(ctx, now, p, "built", me, 0, &format!("{{a}} built a bridge at ({tx},{ty})"), 0.4, &[me]);
                notes.push(format!("built bridge at ({tx},{ty})"));
            }
            Effect::Build { kind } if kind == "wall" || kind == "gate" => {
                let (tx, ty) = (a.target.x.floor() as i32, a.target.y.floor() as i32);
                if (at.0.floor() as i32, at.1.floor() as i32) == (tx, ty) {
                    return Err(format!("stand beside the tile where the {kind} goes"));
                }
                let map = common::map(ctx);
                if !map.walkable(tx, ty) {
                    return Err(format!("cannot build a {kind} there"));
                }
                if kind == "wall" {
                    let occupied = ctx.db.body().chunk().filter(chunk_of(tx as f32, ty as f32)).any(|b| {
                        let p = pos(&b, now);
                        (p.0.floor() as i32, p.1.floor() as i32) == (tx, ty)
                    });
                    if occupied {
                        return Err("someone is standing there".into());
                    }
                    common::set_tile(ctx, tx, ty, living_rules::map::Terrain::Wall)?;
                    motion::resteer_near(ctx, (tx as f32 + 0.5, ty as f32 + 0.5), 6.0, now);
                    notes.push(format!("built wall at ({tx},{ty})"));
                } else {
                    let p = (tx as f32 + 0.5, ty as f32 + 0.5);
                    common::invalidate_structures(ctx);
                    let s = ctx.db.structure().insert(Structure { id: 0, kind: "gate".into(), x: p.0, y: p.1, chunk: chunk_of(p.0, p.1), owner: me, built_ms: now, lit_until_ms: 0 });
                    let community = ctx.db.membership().member().find(me).map(|m| m.community).unwrap_or(0);
                    ctx.db.gate().insert(Gate { id: s.id, x: tx, y: ty, open: true, community, changed_ms: now, changed_by: me });
                    common::chronicle(ctx, now, "build", me, 0, p, format!("{my_name} built a gate"));
                    witnessed(ctx, now, p, "built", me, 0, &format!("{{a}} built a gate at ({tx},{ty})"), 0.4, &[me]);
                    notes.push(format!("built gate #{}", s.id));
                }
            }
            Effect::Gate { open } => {
                let mut g = ctx.db.gate().id().find(a.target.id).ok_or("that is not a gate")?;
                if g.community != 0 && ctx.db.membership().member().find(me).map_or(true, |m| m.community != g.community) {
                    let keepers = ctx.db.community().id().find(g.community).map(|c| c.name).unwrap_or_else(|| "its community".into());
                    return Err(format!("only {keepers} may open or close this gate"));
                }
                if g.open == open {
                    return Err(format!("the gate is already {}", if open { "open" } else { "shut" }));
                }
                g.open = open;
                g.changed_ms = now;
                g.changed_by = me;
                let p = (g.x as f32 + 0.5, g.y as f32 + 0.5);
                ctx.db.gate().id().update(g);
                crate::latency::nav(ctx, 0, "gate_changed", u64::from(a.target.id), format_args!("{me} {}", u8::from(open)));
                common::invalidate_gates(ctx);
                if !open {
                    motion::resteer_near(ctx, p, 6.0, now);
                }
                witnessed(ctx, now, p, "gate", me, 0, if open { "{a} opened the gate" } else { "{a} shut the gate" }, 0.3, &[me]);
                notes.push(if open { "opened the gate".into() } else { "shut the gate".into() });
            }
            e @ (Effect::Record { .. } | Effect::Amend { .. } | Effect::Close { .. } | Effect::Tell { .. } | Effect::Witness { .. }) => {
                if let Some(note) = crate::records::apply(ctx, sctx, e, now)? {
                    notes.push(note);
                }
            }
            Effect::Fuel { item, qty } => notes.push(feed(ctx, me, a.target.id, &item, qty, now)?),
            Effect::Burn { units } => {
                let mut s = ctx.db.structure().id().find(a.target.id).ok_or("the fire is gone")?;
                let sc = common::scripts(ctx);
                let Some(b) = sc.structure(&s.kind).burns.clone() else { return Err(format!("the {} burns no fuel", s.kind)) };
                s.lit_until_ms = living_rules::fire::drawn(s.lit_until_ms, now, units, b.rate, common::world(ctx).day_ms).ok_or_else(|| format!("the {} has too little fuel left", s.kind))?;
                common::invalidate_structures(ctx);
                ctx.db.structure().id().update(s);
            }
            Effect::Build { kind } => {
                if !catalog::is_structure(&kind) {
                    return Err(format!("cannot build {kind}"));
                }
                common::invalidate_structures(ctx);
                let s = ctx.db.structure().insert(Structure { id: 0, kind: kind.clone(), x: at.0, y: at.1, chunk: chunk_of(at.0, at.1), owner: me, built_ms: now, lit_until_ms: 0 });
                common::chronicle(ctx, now, "build", me, 0, at, format!("{my_name} built a {kind}"));
                witnessed(ctx, now, at, "built", me, 0, &format!("{{a}} built a {kind} at ({:.0},{:.0})", at.0, at.1), 0.4, &[me]);
                notes.push(format!("built {kind} #{}", s.id));
            }
        }
    }
    Ok(notes.join(", "))
}

/// Tablets are both an inventory count (for rules) and individual artifacts (for text).
fn move_tablets(ctx: &ReducerContext, item: &str, from: u64, to: u64, qty: u32) {
    if item != "tablet" {
        return;
    }
    for holder in [from, to] {
        if holder & STRUCTURE_BIT != 0 {
            common::invalidate_remains_label(ctx, holder ^ STRUCTURE_BIT);
        }
    }
    for mut t in ctx.db.artifact().holder().filter(from).take(qty as usize).collect::<Vec<_>>() {
        t.holder = to;
        ctx.db.artifact().id().update(t);
    }
}

fn technique_help(t: &str) -> String {
    living_rules::catalog::technique(t).map(|t| t.help).unwrap_or_default()
}

/// Put `qty` of `item` from the actor's pack on the fire `id` as fuel: each worth the item's
/// fuel trait (the kind's `burns.fuel`) in units. An out fire is lit, a lit one burns longer;
/// the fire's one written value is when it runs out (`lit_until_ms`), and the items are gone.
fn feed(ctx: &ReducerContext, me: u32, id: u64, item: &str, qty: u32, now: u64) -> Result<String, String> {
    let mut s = ctx.db.structure().id().find(id).ok_or("the fire is gone")?;
    let sc = common::scripts(ctx);
    let Some(b) = sc.structure(&s.kind).burns.clone() else { return Err(format!("the {} burns no fuel", s.kind)) };
    let worth = sc.tables().number("items", item, &b.fuel).filter(|w| *w > 0.0).ok_or_else(|| format!("{item} is not fuel for the {}", s.kind))?;
    let was_lit = living_rules::fire::lit(s.lit_until_ms, now);
    let until = living_rules::fire::fed(s.lit_until_ms, now, worth as f32 * qty as f32, b.rate, common::world(ctx).day_ms, b.holds).ok_or_else(|| format!("the {} cannot hold that much fuel", s.kind))?;
    common::inv_remove(ctx, me as u64, item, qty)?;
    s.lit_until_ms = until;
    let (kind, at) = (s.kind.clone(), (s.x, s.y));
    common::invalidate_structures(ctx);
    ctx.db.structure().id().update(s);
    if !was_lit {
        witnessed(ctx, now, at, "lit", me, 0, &format!("{{a}} lit the {kind}"), 0.3, &[me]);
    }
    let left_h = (until - now) as f64 / (common::world(ctx).day_ms as f64 / 24.0);
    Ok(format!("{} the {kind} with {qty} {item}: it burns about {left_h:.1} more hours", if was_lit { "fed" } else { "lit" }))
}


/// Offer to start a family, or accept a standing offer from the target.
fn bond(ctx: &ReducerContext, me: u32, other: u32, at: (f32, f32), now: u64) -> Result<String, String> {
    let my_name = common::name_of(ctx, me);
    let other_name = common::name_of(ctx, other);
    let busy = |id: u32| ctx.db.expecting().iter().any(|e| e.a == id || e.b == id);
    if busy(me) || busy(other) {
        return Err("a child is already on the way".into());
    }
    let rearing = |id: u32| ctx.db.rearing().id().find(id).map_or(false, |r| r.until_ms > now);
    if rearing(me) || rearing(other) {
        let seen = ctx.db.character().id().find(me).map(|c| common::label_for(ctx, &c, other)).unwrap_or(other_name);
        return Err(if rearing(me) { "you are still raising your young".into() } else { format!("{} is still raising their young", common::capitalized(&seen)) });
    }
    // In a pack only one pair breeds: none while another pair nearby is expecting or raising young.
    let kind = ctx.db.character().id().find(me).map(|c| c.kind).unwrap_or_default();
    let radius = common::life_of(ctx, &kind).breeding_radius;
    if radius > 0.0 {
        let breeding = |id: u32| id != me && id != other && (ctx.db.expecting().iter().any(|e| e.a == id || e.b == id) || rearing(id));
        if common::creatures_near(ctx, at, radius, now).iter().any(|c| *c.kind == *kind && breeding(c.id)) {
            return Err("another pair here is raising young".into());
        }
    }
    let window = (common::laws(ctx).bond_window_s * 1000.0) as u64;
    let accepted = ctx.db.bond_offer().from().filter(other).find(|o| o.to == me && now.saturating_sub(o.at_ms) <= window);
    if let Some(o) = accepted {
        ctx.db.bond_offer().id().delete(o.id);
        for mine in ctx.db.bond_offer().from().filter(me).map(|o| o.id).collect::<Vec<_>>() {
            ctx.db.bond_offer().id().delete(mine);
        }
        let w = common::world(ctx);
        let kind = ctx.db.character().id().find(me).map(|c| c.kind).unwrap_or_default();
        let days = common::life_of(ctx, &kind).gestation_days(common::pace(&w));
        let gestation = (days * w.day_ms as f32) as u64;
        ctx.db.expecting().insert(Expecting { id: 0, a: other, b: me, due_ms: now + gestation });
        common::chronicle(ctx, now, "family", other, me, at, format!("{other_name} and {my_name} are expecting a child"));
        for (who, partner) in [(me, &other_name), (other, &my_name)] {
            if let Some(c) = ctx.db.character().id().find(who) {
                percept(ctx, &c, now, "family", who, 0, at, format!("You and {partner} are expecting a child. It will be born in about {}.", living_rules::describe_days(days)), 1.0);
            }
        }
        witnessed(ctx, now, at, "family", other, me, "{a} and {b} decided to start a family", 0.5, &[me, other]);
        return Ok(format!("{other_name} and I are expecting a child"));
    }
    for mine in ctx.db.bond_offer().from().filter(me).map(|o| o.id).collect::<Vec<_>>() {
        ctx.db.bond_offer().id().delete(mine);
    }
    let made = ctx.db.bond_offer().insert(BondOffer { id: 0, from: me, to: other, at_ms: now });
    if let Some(c) = ctx.db.character().id().find(other) {
        let who = common::label_cap(ctx, &c, me);
        percept(ctx, &c, now, "family", me, other, at, format!("{who} wants to start a family with you (you would both have to choose it within two minutes)."), 0.9);
        // Being asked is worth a thought (an animal answers by its instincts).
        if c.ai {
            perceive::request_deliberation(ctx, other, &format!("{who} (#{me}) asks to start a family with you (bond {}); choose conceive toward them within two minutes to accept, or decline.", made.id), now);
        }
    }
    let seen = ctx.db.character().id().find(me).map(|c| common::label_for(ctx, &c, other)).unwrap_or(other_name);
    Ok(format!("asked {seen} to start a family"))
}

/// Put a creature on combat cadence for the next few seconds.
pub fn engage(ctx: &ReducerContext, id: u32, now: u64) {
    let _detail = common::detail_span("act.engage");
    if let Some(mut st) = ctx.db.mind_state().id().find(id) {
        if st.fast_until < now + 6_000 {
            st.fast_until = now + 8_000;
            ctx.db.mind_state().id().update(st);
        }
    }
}

/// Marks counting walks abandoned for another walk (`marks::TURN_MARK` + count, at the window
/// start; 0xF100–0xF10F since turn-mark-band, 2026-11-26: at 0xD300 the wolf's howl, 0xD305,
/// read as five turns).
use crate::marks::{TURNS, TURN_MARK};

/// Nothing stops a character from changing its mind every second, but it notices when it
/// keeps turning back and forth, and that is worth a thought.
fn turned_back(ctx: &ReducerContext, id: u32, from: &str, to: &str, now: u64) {
    let Some(mut st) = ctx.db.mind_state().id().find(id) else { return };
    let (count, start) = crate::marks::turns(&st.marks).unwrap_or((0, now));
    let (count, start) = if now.saturating_sub(start) > 20_000 { (0, now) } else { (count, start) };
    st.marks.retain(|m| !TURNS.contains(&m.node));
    let count = count + 1;
    if count >= 6 {
        ctx.db.mind_state().id().update(st);
        if let Some(c) = ctx.db.character().id().find(id) {
            let text = format!("You keep turning back and forth ({from}, then {to}, over and over) without getting anywhere.");
            let at = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
            percept(ctx, &c, now, "self", id, 0, at, text.clone(), 0.5);
            perceive::request_deliberation(ctx, id, &text, now);
        }
        return;
    }
    st.marks.push(Mark { node: TURN_MARK + count, at_ms: start });
    while st.marks.len() > 24 {
        st.marks.remove(0);
    }
    ctx.db.mind_state().id().update(st);
}

/// Marks remembering the last fight report and the health quarter it reported.
use crate::marks::{BANDS, BAND_MARK, REPORT_MARK};

/// While people fight, their minds hear how the exchange is going when something changes:
/// their health drops into a new quarter, three of their blows are blocked, dodged or miss,
/// they take three hits, or their own defense works three times; otherwise after 12 s of
/// fighting. At least 3 s apart, and never while a thought is already pending.
pub fn fight_report(ctx: &ReducerContext, id: u32, other: u32, now: u64) {
    let _detail = common::detail_span("act.fight_report");
    let Some(c) = ctx.db.character().id().find(id) else { return };
    if !c.ai || !c.alive || c.kind != "person" || ctx.db.deliberation().actor().find(id).is_some() {
        return;
    }
    let Some(mut st) = ctx.db.mind_state().id().find(id) else { return };
    let last = st.marks.iter().find(|m| m.node == REPORT_MARK).map(|m| m.at_ms).unwrap_or(0);
    let last = if now.saturating_sub(last) > 30_000 { 0 } else { last };
    if now.saturating_sub(last) < 3_000 || now.saturating_sub(st.deliberated_ms) < 3_000 {
        return;
    }
    let since = if last == 0 { now.saturating_sub(20_000) } else { last };
    let (mut hit, mut blocked, mut dodged, mut evaded, mut they_blocked, mut they_dodged, mut whiffed, mut first) = (0, 0, 0, 0, 0, 0, 0, now);
    for e in ctx.db.experience().observer().filter(id) {
        if e.at_ms <= since || (e.kind != "attacked" && e.kind != "combat") {
            continue;
        }
        first = first.min(e.at_ms);
        let t = e.text.as_str();
        if e.kind == "attacked" {
            hit += 1;
        } else if t.starts_with("You blocked") {
            blocked += 1;
        } else if t.starts_with("You dodged") {
            dodged += 1;
        } else if t.contains("missed: you were out of reach") {
            evaded += 1;
        } else if t.contains("blocked your blow") || t.contains("blocked your shot") {
            they_blocked += 1;
        } else if t.contains("dodged your attack") {
            they_dodged += 1;
        } else if t.starts_with("Your blow missed") {
            whiffed += 1;
        }
    }
    let Some(v) = ctx.db.vitals().id().find(id) else { return };
    let hp = common::needs(&v, now).hp;
    let band = ((hp / v.max_hp.max(1.0)) * 4.0).floor().clamp(0.0, 3.0) as u16;
    let last_band = st.marks.iter().find(|m| BANDS.contains(&m.node)).map(|m| m.node - BAND_MARK).unwrap_or(4);
    let their_defense = they_blocked + they_dodged + whiffed;
    let my_defense = blocked + dodged + evaded;
    let mut what = Vec::new();
    if band < last_band {
        what.push(format!("your health has fallen to {hp:.0}"));
    }
    if their_defense >= 3 {
        what.push(format!("{their_defense} of your blows came to nothing (they blocked {they_blocked}, dodged {they_dodged}, {whiffed} found only air)"));
    }
    if hit >= 3 {
        what.push(format!("you have been hit {hit} times"));
    }
    if my_defense >= 3 {
        what.push(format!("your defense is working (blocked {blocked}, dodged {dodged}, stepped out of reach {evaded})"));
    }
    let long = now.saturating_sub(if last == 0 { first } else { last }) >= 12_000 && hit + my_defense + their_defense > 0;
    if what.is_empty() && !long {
        return;
    }
    // A shooter it did not see is 0: unnamed, its health unknown.
    let label = if other == 0 { "someone you cannot see".to_string() } else { common::label_for(ctx, &c, other) };
    // Their health as this fighter perceives it: the band everyone sees, exact only while an
    // appraisal of them is in force (never their `vitals`).
    let theirs = ctx.db.character().id().find(other).and_then(|o| crate::perception::health_seen(ctx, &c, &o, now));
    let change = if what.is_empty() {
        format!("since then you were hit {hit}×, defended {my_defense}×, and {their_defense} of your blows came to nothing")
    } else {
        what.join("; ")
    };
    let text = format!("The fight with {label}: {change}. {}", living_rules::combat::fight_health(hp, theirs));
    st.marks.retain(|m| m.node != REPORT_MARK && !BANDS.contains(&m.node));
    st.marks.push(Mark { node: REPORT_MARK, at_ms: now });
    st.marks.push(Mark { node: BAND_MARK + band, at_ms: now });
    while st.marks.len() > 24 {
        st.marks.remove(0);
    }
    ctx.db.mind_state().id().update(st);
    perceive::request_deliberation(ctx, id, &text, now);
}

/// A blow that found only air: both sides perceive it, and the fight stays engaged.
fn missed(ctx: &ReducerContext, attacker: u32, victim: u32, at_v: (f32, f32), skill: &str, now: u64) {
    let _detail = common::detail_span("act.missed");
    // Its onlookers see the blow find only air (`fold`); it wakes none of them, as before.
    let start = ctx.db.vitals().id().find(victim).map_or(true, |v| now.saturating_sub(v.hurt_ms) > 30_000 || v.hurt_by != attacker);
    crate::fold::blow(ctx, now, attacker, victim, living_rules::combat::seen::MISS, start, false, false, None, at_v);
    engage(ctx, attacker, now);
    engage(ctx, victim, now);
    common::count(|k| k.missed += 1);
    crate::combat::show(ctx, now, crate::combat::Seen { kind: living_rules::combat::seen::MISS, actor: attacker, target: victim, skill: common::scripts(ctx).shapes().code(skill), at: at_v, ..Default::default() });
    if let Some(vc) = ctx.db.character().id().find(victim) {
        percept(ctx, &vc, now, "combat", attacker, victim, at_v, format!("{}'s blow missed: you were out of reach.", common::label_cap(ctx, &vc, attacker)), 0.6);
        common::wake(ctx, victim);
    }
    if let Some(ac) = ctx.db.character().id().find(attacker) {
        percept(ctx, &ac, now, "combat", victim, attacker, at_v, format!("Your blow missed: {} was out of reach.", common::label_for(ctx, &ac, victim)), 0.6);
    }
    fight_report(ctx, victim, attacker, now);
    fight_report(ctx, attacker, victim, now);
}

/// Drop what only served a living mind: familiarity, undelivered experiences, the places and
/// stances the body read, the inbox cursor. Identity, thoughts, relations and beliefs stay
/// (bounded per character) for the record; the mind's graph in Neo4j keeps its history.
pub fn forget_dead(ctx: &ReducerContext, id: u32) {
    ctx.db.familiar().actor().delete(id);
    ctx.db.seen_structures().actor().delete(id);
    crate::seen_structures::forget(id);
    ctx.db.far_handle().observer().delete(id);
    crate::known::forget(ctx, id);
    ctx.db.last_look().id().delete(id);
    ctx.db.character_senses().id().delete(id);
    crate::attention::forget(ctx, id);
    crate::heed::forget(id);
    ctx.db.heed_policy().actor().delete(id);
    crate::delegation::forget(ctx, id, crate::common::now_ms(ctx));
    ctx.db.character_earshot().id().delete(id);
    ctx.db.experience().observer().delete(id);
    crate::perceive::forget_exp_cache(ctx, id);
    ctx.db.line_heard().speaker().delete(id);
    ctx.db.place().actor().delete(id);
    ctx.db.seen_stock().actor().delete(id);
    ctx.db.seen_store().actor().delete(id);
    ctx.db.standing().actor().delete(id);
    ctx.db.judgment().actor().delete(id);
    ctx.db.cue().actor().delete(id);
    ctx.db.judged().actor().delete(id);
    ctx.db.mind_cursor().actor().delete(id);
    ctx.db.act_queue().actor().delete(id);
    crate::town::forget_guest(ctx, id);
    let mut forgot_acq = false;
    for a in ctx.db.acquaintance().observer().filter(id).map(|a| a.id).collect::<Vec<_>>() {
        ctx.db.acquaintance().id().delete(a);
        forgot_acq = true;
    }
    if forgot_acq {
        crate::perception::acquaintance_changed(ctx, id);
        crate::perception::answers_changed_for(id);
    }
    ctx.db.knowledge_epoch().id().delete(id);
    if ctx.db.reveal().count() > 0 {
        let mut forgot_rev = false;
        for r in ctx.db.reveal().observer().filter(id).map(|r| r.id).collect::<Vec<_>>() {
            ctx.db.reveal().id().delete(r);
            forgot_rev = true;
        }
        if forgot_rev {
            crate::perception::reveal_changed(ctx, Some(id));
            crate::perception::answers_changed_for(id);
        }
    }
}

/// What only a living body uses goes with it, so active tables stay proportional to the
/// living: routines and how they went, practice, the installed graph, genes, rearing and the
/// mind's projections (animals' personas and thoughts too; people's stay for the story). A
/// parent of a child still expected keeps what the child inherits until the birth.
pub fn retire(ctx: &ReducerContext, id: u32) {
    if ctx.db.expecting().iter().any(|e| e.a == id || e.b == id) {
        return;
    }
    for r in ctx.db.routine().actor().filter(id).map(|r| r.id).collect::<Vec<_>>() {
        ctx.db.routine_stat().id().delete(r);
        ctx.db.routine().id().delete(r);
    }
    ctx.db.practice().actor().delete(id);
    ctx.db.brain().id().delete(id);
    ctx.db.genome().id().delete(id);
    ctx.db.rhythm().id().delete(id);
    ctx.db.rearing().id().delete(id);
    ctx.db.relation().actor().delete(id);
    ctx.db.relation_fight().by_pair().delete(id);
    ctx.db.relation_fight().other().delete(id);
    ctx.db.belief().actor().delete(id);
    if ctx.db.character().id().find(id).is_some_and(|c| c.kind != "person") {
        common::invalidate_traits(ctx, id);
        ctx.db.persona().id().delete(id);
        ctx.db.thought().actor().delete(id);
    }
    common::forget_cached(id);
}

/// A blow lands, from `from` (the attacker, or behind a missile), and does its damage: at 0
/// health the victim dies. `skill` is the move that dealt it; `missile` is what a missile is
/// called (`Scripts::missile_called`: "an arrow"), None for a blow. A missile is told as a
/// shot, never as an attack: by the shooter as the victim (or a witness) perceives them when it
/// sees them ("A stranger shot you with an arrow: hit for 7"), else by the missile alone ("An
/// arrow struck you from somewhere you could not see: hit for 7"). Returns what came of it, in
/// words.
#[allow(clippy::too_many_arguments)]
pub fn damage(ctx: &ReducerContext, attacker: u32, victim: u32, amount: f32, skill: &str, missile: Option<&str>, from: (f32, f32), now: u64) -> String {
    let _detail = common::detail_span("act.damage");
    let Some(mut v) = ctx.db.vitals().id().find(victim) else { return "they are gone".into() };
    let Some(vc) = ctx.db.character().id().find(victim) else { return "they are gone".into() };
    if !vc.alive {
        return "they are already dead".into();
    }
    engage(ctx, attacker, now);
    engage(ctx, victim, now);
    // A person's own blow says whom their character fights (relation-fight, under the
    // `relation_fight_on` law): one they attack (the blow reaching them, landed, blocked or
    // dodged) is its enemy from then on. A mind's blows say nothing of it; its reply does
    // (`mind_fight`). Only the person's own acts: not while a mind holds their character.
    if attacker != victim && vc.kind == "person" && common::laws(ctx).relation_fight_on && crate::presence::played(ctx, attacker) && ctx.db.character().id().find(attacker).is_some_and(|c| !c.ai) {
        crate::mind::set_fight(ctx, attacker, victim, "enemy", "player", now);
    }
    // Defense in progress: a dodge makes the blow miss, a raised guard facing the blow takes
    // most of it (from behind, a guard does not help).
    let guard = ctx.db.activity().id().find(victim);
    let at_v = ctx.db.body().id().find(victim).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    // What the victim is doing defends it if it is a dash or a raised guard (its shape says).
    let sc = common::scripts(ctx);
    let held = guard.as_ref().and_then(|a| shape_of(&sc, &a.skill));
    // A dash defends only if it evades (a dodge, not a jump).
    let mut defense = held.map_or(Aim::None, |s| if s.aim == Aim::Dash && !s.evades { Aim::None } else { s.aim });
    let takes = held.map_or(1.0, |s| s.takes);
    let mut turned = false;
    if defense == Aim::Facing {
        let g = guard.as_ref().map(|a| (a.target.x - at_v.0, a.target.y - at_v.1)).and_then(|(x, y)| living_rules::combat::unit(x, y));
        let came = living_rules::combat::unit(from.0 - at_v.0, from.1 - at_v.1);
        let arc = held.map_or(0.0, |s| s.arc);
        if let (Some(g), Some(c)) = (g, came) {
            if !living_rules::combat::guarded(g, c, arc) {
                defense = Aim::None;
                turned = true;
            }
        }
    }
    let code = sc.shapes().code(skill);
    // The blow reached the victim: contact, which makes its maker an individual to it for
    // `heed_contact_s` whatever it heeds (heed law; nothing when off).
    crate::heed::contact(ctx, attacker, victim, match defense { Aim::Dash => "dodged", Aim::Facing => "blocked", _ => "hit" }, now);
    // A missile's shooter is told to the victim only when the victim sees them (`seen_shooter`);
    // the combat feed hides it from whoever does not (`Seen::far_actor`).
    let seen_shooter = missile.is_none() || crate::perception::sees_creature(ctx, victim, attacker, now);
    let shown = |kind: u8, amount: f32| crate::combat::show(ctx, now, crate::combat::Seen { kind, actor: attacker, target: victim, skill: code, at: at_v, dir: living_rules::combat::unit(at_v.0 - from.0, at_v.1 - from.1).unwrap_or((0.0, 0.0)), amount, far_actor: missile.is_some(), ..Default::default() });
    // The victim's words for whoever dealt it, and for the blow or the missile.
    let who = |cap: bool| if cap { common::label_cap(ctx, &vc, attacker) } else { common::label_for(ctx, &vc, attacker) };
    common::count(|k| match defense {
        Aim::Dash => k.dodged += 1,
        Aim::Facing => k.blocked += 1,
        _ => k.hits += 1,
    });
    if defense == Aim::Dash {
        // Its onlookers see the dodge (`fold`); a dodged first blow wakes none of them, as before.
        let hb = if seen_shooter { attacker } else { 0 };
        let start = now.saturating_sub(v.hurt_ms) > 30_000 || v.hurt_by != hb;
        crate::fold::blow(ctx, now, attacker, victim, living_rules::combat::seen::DODGED, start, false, false, missile, at_v);
        return dodged(ctx, attacker, &vc, skill, from, at_v, now);
    }
    dodge_too_early(ctx, &vc, attacker, skill, missile, now);
    let subject = if seen_shooter { attacker } else { 0 };
    if turned {
        let text = match missile {
            Some(m) => format!("Your guard faced the wrong way: {m} came from the side."),
            None => format!("Your guard faced the wrong way: {}'s blow came from the side.", who(false)),
        };
        percept(ctx, &vc, now, "combat", subject, victim, at_v, text, 0.5);
    }
    let amount = if defense == Aim::Facing {
        if let Some(ac) = ctx.db.character().id().find(attacker) {
            let what = if missile.is_some() { "shot" } else { "blow" };
            percept(ctx, &ac, now, "combat", victim, attacker, at_v, format!("{} blocked your {what}.", common::label_cap(ctx, &ac, victim)), 0.5);
        }
        let text = match missile {
            Some(m) if seen_shooter => format!("You blocked {m} {} shot at you.", who(false)),
            Some(m) => format!("You blocked {m} from somewhere you could not see."),
            None => format!("You blocked {}'s blow.", who(false)),
        };
        percept(ctx, &vc, now, "combat", subject, victim, at_v, text, 0.5);
        amount * takes
    } else {
        amount
    };
    // Striking someone who has given in: the first such blow is news to everyone.
    let yielded = vc.kind == "person" && yielding(ctx, victim, &vc.kind, now);
    // Whoever hurt it, as the victim knows: a shooter it did not see is 0 (its `my_vitals`, the
    // `Attacker` target, a yield's addressee), like the told line and the combat feed.
    let hurt_by = if seen_shooter { attacker } else { 0 };
    let struck_since_yield = yielded && struck_since_yield(mark_at(ctx, victim, YIELD_MARK), mark_at(ctx, victim, YIELD_STRUCK_MARK), v.hurt_by, hurt_by);
    let first_blow = now.saturating_sub(v.hurt_ms) > FIGHT_MS || v.hurt_by != hurt_by;
    common::settle(ctx, &mut v, now);
    v.hp = (v.hp - amount).max(0.0);
    v.hurt_ms = now;
    v.hurt_by = hurt_by;
    v.rate_key = 0;
    let dead = v.hp <= 0.0;
    ctx.db.vitals().id().update(v);
    if yielded {
        set_mark(ctx, victim, YIELD_STRUCK_MARK, now);
    }
    shown(if defense == Aim::Facing { living_rules::combat::seen::BLOCKED } else { living_rules::combat::seen::HIT }, amount);
    // What its onlookers saw (`fold`): every blow. A fight's first blow wakes them, as its own
    // line did before; a blow at one who yielded keeps its own line below.
    let woke = first_blow && !(yielded && !struck_since_yield);
    let death_sight = crate::fold::blow(ctx, now, attacker, victim, if defense == Aim::Facing { living_rules::combat::seen::BLOCKED } else { living_rules::combat::seen::HIT }, first_blow, dead, woke, missile, at_v);
    crate::combat::refresh_band(ctx, victim, now);
    let at = ctx.db.body().id().find(victim).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    let an = common::display(ctx, attacker);
    let vn = common::display(ctx, victim);
    let by_person = ctx.db.character().id().find(attacker).map_or(false, |c| c.kind == "person");
    common::wake(ctx, victim);
    let label = who(true);
    let got = if defense == Aim::Facing { format!("blocked, {amount:.0} got through") } else { format!("hit for {amount:.0}") };
    let though = if yielded { " though you had yielded" } else { "" };
    let felt = match missile {
        Some(m) if seen_shooter => format!("{label} shot you with {m}{though}: {got}"),
        Some(m) => format!("{} struck you from somewhere you could not see{though}: {got}", common::capitalized(m)),
        None if yielded => format!("{label} struck you though you had yielded ({amount:.0} damage)"),
        None => format!("{label} attacked you ({amount:.0} damage)"),
    };
    percept(ctx, &vc, now, "attacked", subject, victim, at, felt.clone(), 1.0);
    if !dead {
        crate::fast::struck(ctx, &vc, &felt, now);
    }
    // What a witness is told: a missile as a shot by the shooter it sees, or by the missile alone.
    let shot = |seen: &str, unseen: &str| missile.map(|m| (seen.replace("{m}", m), unseen.replace("{M}", &common::capitalized(m)).replace("{m}", m)));
    // A blow is loud where it lands (its skill's `loudness`): it wakes a sleeper near enough.
    let loud = sc.skills().get(skill).map_or(0.0, |k| k.loudness);
    perceive::noise(ctx, at_v, loud, common::widest_hearing(ctx), &[attacker, victim], |_, dir| format!("the noise of a fight, {dir}."), now);
    let pleading = match missile {
        Some(_) if seen_shooter => format!("{label} is shooting at you"),
        Some(_) => "Someone you cannot see is shooting at you".to_string(),
        None => format!("{label} is attacking you"),
    };
    if yielded && !struck_since_yield {
        let verb = if missile.is_some() { "shot" } else { "struck" };
        common::chronicle(ctx, now, "attack", attacker, victim, at, format!("{an} {verb} {vn}, though {vn} had yielded"));
        match shot("{a} shot {b} with {m}, though {b} had yielded", "{M} struck {b}, though {b} had yielded") {
            Some((seen, unseen)) => perceive::witnessed_shot(ctx, now, at, "fight", attacker, victim, &seen, &unseen, 0.95, &[attacker, victim]),
            None => witnessed(ctx, now, at, "fight", attacker, victim, "{a} struck {b}, though {b} had yielded", 0.95, &[attacker, victim]),
        }
        // Wakes a sleeping victim whoever plays it; a mind thinks on it.
        perceive::request_waking(ctx, victim, &format!("{pleading}, though you yielded!"), now, perceive::Wake::Attack);
    } else if first_blow {
        if vc.kind == "person" || by_person {
            let line = match missile {
                Some(m) => format!("{an} shot {vn} with {m}"),
                None => format!("{an} attacked {vn}"),
            };
            common::chronicle(ctx, now, "attack", attacker, victim, at, line);
        }
        // Folded (`witness_fold_ms`): its onlookers were told above, in their next line.
        if !crate::fold::on(ctx) {
            match shot("{a} shot {b} with {m}", "{M} struck {b}") {
                Some((seen, unseen)) => perceive::witnessed_shot(ctx, now, at, "fight", attacker, victim, &seen, &unseen, 0.7, &[attacker, victim]),
                None => witnessed(ctx, now, at, "fight", attacker, victim, "{a} attacked {b}", 0.7, &[attacker, victim]),
            }
        }
        // Wakes a sleeping victim whoever plays it; a mind thinks on it.
        perceive::request_waking(ctx, victim, &format!("{pleading}!"), now, perceive::Wake::Attack);
    } else if !dead {
        // Every blow wakes a sleeping victim, whoever plays it (not only a fight's first).
        perceive::wake_struck(ctx, victim, &format!("{pleading}!"), now);
        fight_report(ctx, victim, hurt_by, now);
        fight_report(ctx, attacker, victim, now);
    }
    if dead {
        // The body is left as remains (`die`): the killer, its pack or anyone beside them takes from them.
        // A person killed by a person: a killing, counted apart from deaths to animals.
        if by_person && vc.kind == "person" {
            common::chronicle(ctx, now, "killing", attacker, victim, at, if yielded { format!("{an} killed {vn}, who had yielded") } else { format!("{an} killed {vn}") });
        }
        // The death record names the killer as the victim knew them (`perceived_of`): "killed
        // by a stranger" unless the name was known. The chronicle above keeps the real names.
        let unseen = missile.filter(|_| !seen_shooter).map(|m| format!("{m} from someone unseen"));
        let by = unseen.clone().unwrap_or_else(|| common::label_for(ctx, &vc, attacker));
        // The killer is told whom it killed as it perceives them (a name it knows, "a stranger",
        // or the far label), read while the body is still there: the same rule as every told line.
        let seen = ctx.db.character().id().find(attacker).map(|ac| common::label_for(ctx, &ac, victim)).unwrap_or_else(|| "them".into());
        let code = if yielded { living_rules::outcome::death::KILLED_YIELDING } else { living_rules::outcome::death::KILLED };
        die_unseen_with_sight(ctx, victim, &if yielded { format!("killed by {by}, after yielding") } else { format!("killed by {by}") }, now, attacker, code, unseen.as_deref(), death_sight);
        return format!("killed {seen} ({amount:.0})");
    }
    if defense == Aim::Facing {
        format!("blocked, {amount:.0} got through")
    } else {
        format!("hit for {amount:.0}")
    }
}

/// A dodge sets off: its cooldown runs, others see it, its energy is spent.
fn dashed(ctx: &ReducerContext, act: &Activity, now: u64) {
    let sc = common::scripts(ctx);
    let skill = act.skill.as_str();
    crate::combat::started(ctx, act.id, skill, now);
    let here = ctx.db.body().id().find(act.id).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    let kind = ctx.db.character().id().find(act.id).map(|c| c.kind).unwrap_or_default();
    let speed = sc.num_of(&format!("{skill}_speed"), &kind, 9.0).max(1.0) as f32;
    let len = dist(here, (act.target.x, act.target.y));
    let aim = living_rules::combat::unit(act.target.x - here.0, act.target.y - here.1).unwrap_or((0.0, 0.0));
    let ends = now + (len / speed * 1000.0) as u64;
    crate::combat::set_act(ctx, act.id, skill, now, ends, ends + sc.num_of("combat_recover", skill, 0.0) as u64, 0, aim);
    crate::combat::accepted(ctx, act, now);
    let sctx = skill_ctx(ctx, act.id, act, now);
    if let Ok(fx) = sc.done(skill, &sctx) {
        let mut copy = act.clone();
        let _ = apply(ctx, &mut copy, &sctx, fx, now);
    }
}

/// A held move let go of (a player's guard): it ends as done.
pub fn let_go(ctx: &ReducerContext, a: Activity, now: u64) {
    if a.phase == 1 {
        complete(ctx, a, now);
    } else {
        cancel(ctx, a, now, None);
    }
}

/// What a missile of `skill` loosed by `owner` does to `victim` (the skill's `_hit` effects,
/// weighed with the victim as the target).
pub fn missile_effects(ctx: &ReducerContext, owner: u32, skill: &str, victim: u32, now: u64) -> Result<Vec<Effect>, String> {
    let at = ctx.db.body().id().find(owner).map(|b| pos(&b, now)).or_else(|| ctx.db.body().id().find(victim).map(|b| pos(&b, now))).unwrap_or((0.0, 0.0));
    let a = Activity {
        id: owner,
        skill: skill.into(),
        phase: 1,
        node: ORPHAN,
        revision: 0,
        target: TargetRef { class: 3, id: victim as u64, x: at.0, y: at.1 },
        item: String::new(),
        qty: 0,
        started_ms: now,
        ends_ms: now,
        label: String::new(),
        text: String::new(),
        topic: String::new(),
        victim,
        want: String::new(),
        want_qty: 0,
        offer: 0,
        record: 0,
    };
    let sctx = if ctx.db.character().id().find(owner).is_some_and(|c| c.alive) {
        skill_ctx(ctx, owner, &a, now)
    } else {
        // Its archer is dead: the missile still flies and strikes as an ordinary one.
        SkillCtx { actor: ActorFacts { id: owner, ..Default::default() }, target: target_facts(ctx, &a.target, at, now), skill: skill.into(), ..Default::default() }
    };
    common::scripts(ctx).hit(skill, &sctx)
}

/// A menace: the target sees it coming (it counts as being threatened while it lasts), and so
/// does anyone watching.
fn threatened(ctx: &ReducerContext, me: u32, victim: u32, now: u64) {
    let Some(vc) = ctx.db.character().id().find(victim) else { return };
    let with = if common::inv_count(ctx, me as u64, "spear") > 0 {
        "spear raised"
    } else if common::inv_count(ctx, me as u64, "bow") > 0 {
        "bow drawn"
    } else {
        "fists raised"
    };
    let at = ctx.db.body().id().find(victim).map(|b| pos(&b, now)).unwrap_or((0.0, 0.0));
    let label = common::label_for(ctx, &vc, me);
    percept(ctx, &vc, now, "threat", me, victim, at, format!("{label} threatens you, {with}."), 0.9);
    witnessed(ctx, now, at, "threat", me, victim, &format!("{{a}} threatens {{b}}, {with}"), 0.5, &[me, victim]);
    common::chronicle(ctx, now, "threat", me, victim, at, format!("{} threatened {}", common::display(ctx, me), common::display(ctx, victim)));
    if vc.ai {
        perceive::request_deliberation(ctx, victim, &format!("{label} is threatening you, {with}!"), now);
    }
}

/// Giving in: to the target, else to whoever last hurt the yielder (within half a minute).
fn give_in(ctx: &ReducerContext, me: u32, a: &Activity, at: (f32, f32), now: u64) -> String {
    let to = if a.target.class == 3 && a.target.id as u32 != me {
        a.target.id as u32
    } else {
        ctx.db.vitals().id().find(me).filter(|v| v.hurt_ms != 0 && now.saturating_sub(v.hurt_ms) < 30_000).map_or(0, |v| v.hurt_by)
    };
    set_mark(ctx, me, YIELD_MARK, now);
    let my_name = common::name_of(ctx, me);
    let secs = common::scripts(ctx).num_of("yield_ms", "person", 20_000.0) / 1000.0;
    if to == 0 {
        common::chronicle(ctx, now, "yield", me, 0, at, format!("{my_name} yielded"));
        witnessed(ctx, now, at, "yield", me, 0, "{a} gives in, guard down and hands raised", 0.6, &[me]);
        return format!("you gave in; for {secs:.0} seconds you do not strike back");
    }
    common::chronicle(ctx, now, "yield", me, to, at, format!("{my_name} yielded to {}", common::display(ctx, to)));
    if let Some(tc) = ctx.db.character().id().find(to) {
        percept(ctx, &tc, now, "yield", me, to, at, format!("{} yields to you: guard down, hands raised.", common::label_cap(ctx, &tc, me)), 0.9);
        common::wake(ctx, to);
    }
    witnessed(ctx, now, at, "yield", me, to, "{a} yields to {b}, guard down and hands raised", 0.6, &[me, to]);
    let to_seen = ctx.db.character().id().find(me).map(|c| common::label_for(ctx, &c, to)).unwrap_or_else(|| common::name_of(ctx, to));
    format!("you yielded to {to_seen}; for {secs:.0} seconds you do not strike back")
}

/// A character dies of `cause` (the record's words), `code` saying how
/// (`living_rules::outcome::death`), killed by `killer` (0: no one).
pub fn die(ctx: &ReducerContext, id: u32, cause: &str, now: u64, killer: u32, code: &'static str) {
    die_unseen(ctx, id, cause, now, killer, code, None);
}

/// [`die`], by a killer the dead did not see (a shooter out of its sight): `unseen` is how it
/// was killed in its words ("an arrow from someone unseen"), and the dead's own rows (its death
/// line, its outcome row's `other`, its combat feed's death) carry no killer, 0. Records (the
/// chronicle) keep the real killer.
pub fn die_unseen(ctx: &ReducerContext, id: u32, cause: &str, now: u64, killer: u32, code: &'static str, unseen: Option<&str>) {
    die_unseen_with_sight(ctx, id, cause, now, killer, code, unseen, None);
}

#[allow(clippy::too_many_arguments)]
fn die_unseen_with_sight(ctx: &ReducerContext, id: u32, cause: &str, now: u64, killer: u32, code: &'static str, unseen: Option<&str>, death_sight: Option<perceive::DeathSight>) {
    let _detail = common::detail_span("act.die");
    let Some(mut c) = ctx.db.character().id().find(id) else { return };
    if !c.alive {
        return;
    }
    let at = ctx.db.body().id().find(id).map(|b| pos(&b, now)).unwrap_or((c.home_x, c.home_y));
    crate::fast::cancel(ctx, id);
    // What the rules make of it, while the dead's records and things are still there.
    crate::records::on_death(ctx, id, now);
    // A person who plays the character (now, or while the minds hold it) is told how it died,
    // with the killer as they knew them, and its outcome row says so in codes.
    let human = crate::combat::human(ctx, id).is_some();
    if human || crate::presence::played(ctx, id) {
        let known = if unseen.is_some() { 0 } else { killer };
        let by = match unseen {
            Some(u) => u.to_string(),
            None if killer != 0 => common::label_for(ctx, &c, killer),
            None => String::new(),
        };
        if let Some(line) = percept(ctx, &c, now, "death", id, known, at, living_rules::outcome::death_words(code, &by, cause), 1.0) {
            let told = crate::outcomes::Told { kind: living_rules::outcome::kind::DEATH, ok: false, skill: "", code, what: "", why: "", other: known };
            crate::outcomes::write(ctx, id, line, now, &told, true);
            // Under the minds its line was not staged for the person's client; it is now, and
            // released with the rest of its lines below.
            if !human {
                if let Some(row) = ctx.db.experience().id().find(line) {
                    crate::frame::line(ctx, &row);
                }
                crate::frame::forget(ctx, id);
            }
        }
    }
    c.alive = false;
    c.died_ms = now;
    c.cause = cause.into();
    // A played character that dies under the minds is its person's again (the death screen).
    crate::presence::died(ctx, &mut c);
    let name = c.name.clone();
    let kind = c.kind.clone();
    crate::combat::begin_death(ctx, id);
    common::invalidate_char_brief(ctx, id);
    ctx.db.character().id().update(c);
    if kind == "person" {
        common::person_died(ctx);
    }
    let items = common::inv_list(ctx, id as u64);
    common::invalidate_inv_owner(ctx, id as u64);
    for r in ctx.db.inventory().owner().filter(id as u64).collect::<Vec<_>>() {
        ctx.db.inventory().id().delete(r.id);
    }
    if let Some(m) = ctx.db.membership().member().find(id) {
        // Who shared the community knew the name at the moment of death and keeps it.
        crate::perception::remember_member(ctx, id, m.community, now);
        ctx.db.membership().id().delete(m.id);
        crate::perception::membership_changed(ctx, Some(id));
        crate::perception::answers_changed_for(id);
        crate::perception::bump_knowledge_epoch(ctx, None);
    }
    // What only this person knew how to do is gone unless they taught or wrote it down.
    let mut forgot_know_how = false;
    for k in ctx.db.know_how().actor().filter(id).map(|k| k.id).collect::<Vec<_>>() {
        ctx.db.know_how().id().delete(k);
        forgot_know_how = true;
    }
    if forgot_know_how {
        crate::perception::techniques_changed(ctx, Some(id));
        crate::perception::answers_changed_for(id);
    }
    // Every body is left as remains: what it carried, what its body gives (the `carcass` law by
    // kind) and its artifacts, until the `remains_s` law's time is up (`expire_remains`).
    let sc = common::scripts(ctx);
    let mut left = items;
    for (item, q) in sc.items_of("carcass", &kind) {
        if living_rules::catalog::item(&item).is_some() {
            match left.iter_mut().find(|(i, _)| *i == item) {
                Some(e) => e.1 += q,
                None => left.push((item, q)),
            }
        }
    }
    let held: Vec<Artifact> = ctx.db.artifact().holder().filter(id as u64).collect();
    if !left.is_empty() || !held.is_empty() || kind == "person" {
        common::invalidate_structures_in(ctx, chunk_of(at.0, at.1));
        let s = ctx.db.structure().insert(Structure { id: 0, kind: "remains".into(), x: at.0, y: at.1, chunk: chunk_of(at.0, at.1), owner: id, built_ms: now, lit_until_ms: 0 });
        for (item, q) in left {
            common::inv_add(ctx, STRUCTURE_BIT | s.id, &item, q);
        }
        for mut t in held {
            t.holder = STRUCTURE_BIT | s.id;
            ctx.db.artifact().id().update(t);
        }
        common::invalidate_remains_label(ctx, s.id);
        let last_ms = sc.remains_ms(&kind).max(0.0) as u64;
        ctx.db.rot().insert(Rot { structure: s.id, due_ms: now + last_ms });
    } else if common::laws(ctx).familiar_regard {
        // No remains to see: under `familiar_regard` it is forgotten by everyone now (familiar-cap).
        ctx.db.familiar().thing().delete(FAM_CREATURE | id as u64);
    }
    if kind == "person" {
        common::chronicle(ctx, now, "death", id, killer, at, format!("{name} died ({cause})"));
    }
    // Witnesses are told while the body is still there, so each names the dead and the killer
    // as it perceives them (a name it knows, "a stranger", or the far label, which reads distance).
    let text = if killer != 0 && cause.ends_with("after yielding") {
        "{a} was killed by {b} after yielding".to_string()
    } else if killer != 0 {
        "{a} was killed by {b}".to_string()
    } else {
        format!("{{a}} died ({cause})")
    };
    let witnesses = perceive::witnessed_death(ctx, now, at, id, killer, &text, if kind == "person" { 1.0 } else { 0.5 }, death_sight);
    ctx.db.body().id().delete(id);
    motion::remove(ctx, id);
    common::invalidate_bodies();
    if ctx.db.activity().id().find(id).is_some_and(|a| a.skill == "sleep") {
        common::invalidate_sleeping(ctx);
    }
    ctx.db.activity().id().delete(id);
    ctx.db.doing().id().delete(id);
    ctx.db.mind_state().id().delete(id);
    ctx.db.infant_cry().infant().delete(id);
    ctx.db.vitals().id().delete(id);
    ctx.db.wake().id().delete(id);
    ctx.db.deliberation().actor().delete(id);
    ctx.db.slumber().actor().delete(id);
    for r in ctx.db.heard_asleep().actor().filter(id).map(|r| r.id).collect::<Vec<_>>() {
        ctx.db.heard_asleep().id().delete(r);
    }
    forget_dead(ctx, id);
    retire(ctx, id);
    crate::combat::died(ctx, id, killer, at, now, unseen.is_some(), Some(&witnesses));
    crate::combat::uses_died(ctx, id, now);
}

#[cfg(test)]
mod tests {
    use super::struck_since_yield;

    /// A victim's marks and last hurt, changed as `damage` and `give_in` change them.
    #[derive(Default)]
    struct Victim {
        yield_at: Option<u64>,
        struck_at: Option<u64>,
        hurt_by: u32,
        news: Vec<u64>,
    }

    impl Victim {
        fn give_in(&mut self, now: u64) {
            self.yield_at = Some(now);
        }
        fn blow(&mut self, by: u32, now: u64) {
            let yielded = self.yield_at.is_some();
            if yielded && !struck_since_yield(self.yield_at, self.struck_at, self.hurt_by, by) {
                self.news.push(now);
            }
            self.hurt_by = by;
            if yielded {
                self.struck_at = Some(now);
            }
        }
    }

    /// yield-news (2026-11-23): a blow and the yield it provoked can complete in one tick, in
    /// either order (the tick's coin). Either way the first blow on the yielded is told once.
    #[test]
    fn striking_the_yielded_is_news_once_whichever_comes_first_in_one_ms() {
        // The blow first: an ordinary blow at the yield's millisecond; the next one is the news.
        let mut v = Victim::default();
        v.blow(7, 1000);
        v.blow(7, 2000);
        v.give_in(2000);
        v.blow(7, 3000);
        v.blow(7, 4000);
        assert_eq!(v.news, vec![3000]);
        // The yield first: the blow in its millisecond is the news, the later ones are not.
        let mut v = Victim::default();
        v.blow(7, 1000);
        v.give_in(2000);
        v.blow(7, 2000);
        v.blow(7, 3000);
        assert_eq!(v.news, vec![2000]);
        // Another attacker's blow is news of its own; a new yield makes the next blow news again.
        v.blow(8, 3500);
        assert_eq!(v.news, vec![2000, 3500]);
        v.give_in(30_000);
        v.blow(8, 31_000);
        assert_eq!(v.news, vec![2000, 3500, 31_000]);
    }

    /// The old rule's failure, kept as the case it missed: the victim's last hurt at the yield's
    /// millisecond counted as struck since the yield, so no blow was ever news.
    #[test]
    fn a_blow_in_the_yields_millisecond_before_it_is_not_on_the_yielded() {
        assert!(!struck_since_yield(Some(2000), None, 7, 7));
        assert!(!struck_since_yield(Some(2000), Some(1500), 7, 7));
        assert!(struck_since_yield(Some(2000), Some(2000), 7, 7));
        assert!(!struck_since_yield(Some(2000), Some(2500), 8, 7));
    }
}
