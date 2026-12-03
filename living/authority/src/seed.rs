//! World creation: terrain, resources, people and animals.

use living_rules::det::Det;
use crate::motion;
use crate::tables::*;
use crate::common;
use living_rules::map::{chunk_of, Terrain};
use serde::Deserialize;
use spacetimedb::rand::rngs::StdRng;
use spacetimedb::rand::{Rng, RngCore, SeedableRng};
use spacetimedb::{Identity, ReducerContext, Table};

/// The seed compiled into this module: `seeds/world.json` (the active world; `just living-seed
/// <name>` copies one there) or, for lab scenarios, `seeds/$LIVING_SEED.json` (see build.rs).
/// Empty in a floor module (`LIVING_SEED=none`), whose seed comes at runtime (`create_floor`).
pub const VALLEY: &str = include_str!(concat!(env!("OUT_DIR"), "/seed.json"));

thread_local! {
    /// The draws of the world creation step under way (see [`rng`]).
    static DRAWS: std::cell::RefCell<Option<StdRng>> = const { std::cell::RefCell::new(None) };
    /// The runtime seed (a floor module's `floor_seed` row), once loaded into this instance.
    /// It never changes after `create_floor`, so a lost instance just loads it again.
    static ACTIVE: std::cell::RefCell<Option<std::rc::Rc<str>>> = const { std::cell::RefCell::new(None) };
}

/// Where this file's random draws come from: while a step of world creation runs
/// ([`Creating`]), a generator seeded from the world seed and the step, so two publishes of one
/// seed place the same resources, animals and packs and give the same ages and names; at any
/// other time (a birth, a migration, a crowd an admin spawns) the reducer's own RNG, which
/// SpacetimeDB seeds from the call's timestamp.
pub struct Draw<'a>(&'a ReducerContext);

pub fn rng(ctx: &ReducerContext) -> Draw<'_> {
    Draw(ctx)
}

impl RngCore for Draw<'_> {
    fn next_u32(&mut self) -> u32 {
        DRAWS.with(|d| d.borrow_mut().as_mut().map(|r| r.next_u32())).unwrap_or_else(|| RngCore::next_u32(&mut self.0.rng()))
    }
    fn next_u64(&mut self) -> u64 {
        DRAWS.with(|d| d.borrow_mut().as_mut().map(|r| r.next_u64())).unwrap_or_else(|| RngCore::next_u64(&mut self.0.rng()))
    }
    fn fill_bytes(&mut self, dest: &mut [u8]) {
        if DRAWS.with(|d| d.borrow_mut().as_mut().map(|r| r.fill_bytes(dest)).is_none()) {
            RngCore::fill_bytes(&mut self.0.rng(), dest);
        }
    }
    fn try_fill_bytes(&mut self, dest: &mut [u8]) -> Result<(), spacetimedb::rand::Error> {
        self.fill_bytes(dest);
        Ok(())
    }
}

/// A step of world creation under way: its draws come from `seed` and `step` until it ends.
pub struct Creating;

impl Creating {
    pub fn start(seed: u64, step: u64) -> Self {
        DRAWS.with(|d| *d.borrow_mut() = Some(StdRng::seed_from_u64(seed ^ step.wrapping_mul(0x9E37_79B9_7F4A_7C15))));
        Creating
    }
}

impl Drop for Creating {
    fn drop(&mut self) {
        DRAWS.with(|d| *d.borrow_mut() = None);
    }
}

/// The steps' tags: resources (with their first tile row) and the rest of the population.
const STEP_RESOURCES: u64 = 1 << 32;
const STEP_POPULATE: u64 = 2 << 32;
/// The animals' own draws, after the people's (`populate`).
const STEP_ANIMALS: u64 = 3 << 32;

/// The world's seed: the runtime seed once given (`create_floor`), else the compiled one. A
/// floor module without a seed yet has none to give, and says so rather than guessing.
pub fn active() -> std::rc::Rc<str> {
    if let Some(s) = ACTIVE.with(|a| a.borrow().clone()) {
        return s;
    }
    assert!(!VALLEY.is_empty(), "this floor module has no seed yet: call create_floor");
    std::rc::Rc::from(VALLEY)
}

/// Whether the world's seed came at runtime rather than compiled in.
pub fn is_runtime() -> bool {
    ACTIVE.with(|a| a.borrow().is_some())
}

/// Load a floor module's runtime seed into this instance, once (`common::world` calls it).
pub fn load(ctx: &ReducerContext) {
    if ACTIVE.with(|a| a.borrow().is_none()) {
        if let Some(row) = crate::floor::seed_row(ctx) {
            set_active(&row.json);
        }
    }
}

/// The world's seed, parsed (`None` for a floor without a seed yet, or a seed that does not
/// parse). For rare, explicit reads (`backfill_sex`); hot paths keep their own parsed parts.
pub fn active_seed() -> Option<Seed> {
    if VALLEY.is_empty() && !is_runtime() {
        return None;
    }
    serde_json::from_str(&active()).ok()
}

pub fn set_active(json: &str) {
    ACTIVE.with(|a| *a.borrow_mut() = Some(std::rc::Rc::from(json)));
    NEWCOMER.with(|n| *n.borrow_mut() = None);
}
pub const INSTINCTS: &str = include_str!("../../seeds/instincts.json");

thread_local! {
    /// `INSTINCTS`, parsed once per module instance: every spawn reads it (a rejoin, a birth, an
    /// admin's refill). Module memory is not kept between calls by guarantee
    /// (https://spacetimedb.com/docs/functions/reducers/, "Global and Static Variables Are Undefined
    /// Behavior"): this is a cache of a compiled-in constant, never written by a reducer, so a lost
    /// or fresh instance parses it again and a rolled-back call leaves nothing to undo
    /// (docs/HUMAN_FIGHTER_COST.md §2.4).
    static INSTINCTS_PARSED: std::rc::Rc<serde_json::Value> = std::rc::Rc::new(serde_json::from_str(INSTINCTS).expect("instincts json"));
    /// The seed's `newcomer` section, parsed once per module instance (`None`: not yet, or a seed
    /// that does not parse, which gives no kit). Each join read the whole seed for it. Cleared
    /// whenever the active seed is set.
    static NEWCOMER: std::cell::RefCell<Option<std::rc::Rc<Option<SeedNewcomer>>>> = const { std::cell::RefCell::new(None) };
}

/// The parsed instincts (`INSTINCTS`).
fn instincts() -> std::rc::Rc<serde_json::Value> {
    INSTINCTS_PARSED.with(|i| i.clone())
}

/// The seed's `newcomer` section (`None` when the seed does not parse, as before: no kit).
fn newcomer() -> std::rc::Rc<Option<SeedNewcomer>> {
    if let Some(n) = NEWCOMER.with(|n| n.borrow().clone()) {
        return n;
    }
    let n = std::rc::Rc::new(serde_json::from_str::<Seed>(&active()).ok().map(|s| s.newcomer));
    NEWCOMER.with(|c| *c.borrow_mut() = Some(n.clone()));
    n
}
pub const REPERTOIRE: &str = include_str!("../../seeds/repertoire.json");

thread_local! {
    /// The seed's resource abundance while the land is generated.
    static RESOURCE_SCALE: std::cell::RefCell<std::collections::BTreeMap<String, f32>> = const { std::cell::RefCell::new(std::collections::BTreeMap::new()) };
}

/// A person's starting way of life: common routines, one for their work, and weighted desires
/// that call them. It is theirs: the mind keeps, changes or drops any of it.
pub fn give_repertoire(ctx: &ReducerContext, id: u32, occupation: &str, now: u64) {
    let r: serde_json::Value = serde_json::from_str(REPERTOIRE).expect("repertoire json");
    // A seed may start its people on another set of work habits (e.g. `makers`), or on ways
    // of its own (`ways`), which come first.
    let seed = WAYS.with(|w| w.clone());
    let habits = seed.habits.as_str();
    let occ = seed
        .ways
        .occupations
        .get(occupation)
        .or_else(|| (!habits.is_empty()).then(|| r[habits].get(occupation)).flatten())
        .or_else(|| r["occupations"].get(occupation))
        .or_else(|| r["occupations"].get("forager"))
        .cloned()
        .unwrap_or_default();
    let work = occ["routine"].as_str().unwrap_or("forage").to_string();
    let mut common = r["common"].as_object().cloned().unwrap_or_default();
    for (k, g) in &seed.ways.common {
        common.insert(k.clone(), g.clone());
    }
    let mut routines: Vec<crate::mind::RoutineIn> = common.iter().map(|(k, g)| crate::mind::RoutineIn { name: k.clone(), graph: g.to_string() }).collect();
    routines.push(crate::mind::RoutineIn { name: work.clone(), graph: occ["graph"].to_string() });
    let _ = crate::mind::set_routines(ctx, id, &routines, &format!("habit ({occupation})"), now);
    let top = seed.ways.top.as_ref().unwrap_or(&r["top"]).to_string().replace("\"WORK\"", &serde_json::to_string(&work).unwrap_or_default());
    if let Ok(g) = living_rules::graph::parse(&top) {
        // Each person weighs their desires a little differently (as a child's ways vary from
        // its parent's), drawn from the person alone: no two people turn from work to home,
        // from home to food, at the same pitch.
        let mine = living_rules::genes::vary_ways(&g.root, &mut common::hashed_draws(id, 3)).and_then(|n| serde_json::to_string(&n).ok()).unwrap_or_else(|| g.to_json());
        let _ = crate::mind::set_graph(ctx, id, &mine, &format!("my way of life ({occupation})"), "habit", now);
    }
}

/// A person's daily rhythm when the seed gives none: rising about 06:00 (±0.8 h), up about
/// 16 hours (±1 h), an evening of 1.5–4.5 hours before bed. Drawn from the person alone.
/// `day`: the world day it is born into (its new day has begun).
pub fn drawn_rhythm(id: u32, day: u32) -> Rhythm {
    let mut u = common::hashed_draws(id, 2);
    let mut normal = || {
        let (a, b) = (u().max(1e-6), u());
        (-2.0 * a.d_ln()).sqrt() * (std::f32::consts::TAU * b).d_cos()
    };
    let rise_h = (6.0 + 0.8 * normal()).clamp(4.0, 9.0);
    let bed_h = (rise_h + 16.0 + normal()).clamp(19.5, 26.5);
    let evening_h = 1.5 + 3.0 * common::hashed_draws(id, 4)();
    Rhythm { id, rise_h, bed_h, evening_h, last_day: day, work_from_h: 0.0, work_to_h: 0.0, nap_from_h: 0.0, nap_to_h: 0.0 }
}

/// A newborn's inheritance of ways: its parents' routines (each from one parent or the other)
/// and, for when it grows up, a parent's top level with its weights varied.
pub fn inherit_ways(ctx: &ReducerContext, child: u32, a: u32, b: u32, now: u64) {
    let plan = living_rules::graph::PLAN_ROUTINE;
    let mut names: Vec<String> = Vec::new();
    for p in [a, b] {
        for r in ctx.db.routine().actor().filter(p) {
            if !r.name.eq_ignore_ascii_case(plan) && !names.iter().any(|n| n.eq_ignore_ascii_case(&r.name)) {
                names.push(r.name);
            }
        }
    }
    let mut routines = Vec::new();
    for name in names {
        let first = if rng(ctx).gen::<bool>() { [a, b] } else { [b, a] };
        if let Some(r) = first.iter().find_map(|p| ctx.db.routine().actor().filter(*p).find(|r| r.name.eq_ignore_ascii_case(&name))) {
            routines.push(crate::mind::RoutineIn { name: r.name, graph: r.graph });
        }
    }
    let _ = crate::mind::set_routines(ctx, child, &routines, "from my parents", now);
    let first = if rng(ctx).gen::<bool>() { [a, b] } else { [b, a] };
    let ways = first.iter().find_map(|p| {
        let top = ctx.db.brain().id().find(*p).and_then(|br| living_rules::graph::parse(&br.graph).ok())?;
        let mut u = || rng(ctx).gen::<f32>();
        living_rules::genes::vary_ways(&top.root, &mut u)
    });
    if let (Some(ways), Some(mut g)) = (ways, ctx.db.genome().id().find(child)) {
        g.ways = serde_json::to_string(&ways).unwrap_or_default();
        ctx.db.genome().id().update(g);
    }
}

/// A young one takes on the ways it inherited; false when it has none (then its species' or
/// its people's usual ways apply).
pub fn grow_into_ways(ctx: &ReducerContext, id: u32, now: u64) -> bool {
    let Some(ways) = ctx.db.genome().id().find(id).map(|g| g.ways).filter(|w| !w.is_empty()) else { return false };
    crate::mind::set_graph(ctx, id, &ways, "the ways I grew up with", "habit", now).is_ok()
}

/// A grown animal's way of life: its species' routines and the desires that weigh them
/// (its to change, like a person's habits).
pub fn give_ways(ctx: &ReducerContext, id: u32, kind: &str, now: u64) {
    let r: serde_json::Value = serde_json::from_str(REPERTOIRE).expect("repertoire json");
    let Some(ways) = r["species"].get(kind) else { return };
    let routines: Vec<crate::mind::RoutineIn> = ways["routines"].as_object().map(|m| m.iter().map(|(k, g)| crate::mind::RoutineIn { name: k.clone(), graph: g.to_string() }).collect()).unwrap_or_default();
    // Wolves' ways carry the spacing reflex beside each hunt while the `pack_reflex` law is on.
    let reflex = living_rules::graph::reflex_applies(kind) && common::laws(ctx).pack_reflex;
    let routines: Vec<crate::mind::RoutineIn> = routines
        .into_iter()
        .map(|r| {
            if !reflex {
                return r;
            }
            let g = serde_json::from_str::<serde_json::Value>(&r.graph).map(|v| living_rules::graph::with_pack_reflex(&v).to_string()).unwrap_or(r.graph);
            crate::mind::RoutineIn { name: r.name, graph: g }
        })
        .collect();
    let _ = crate::mind::set_routines(ctx, id, &routines, &format!("{kind} instinct"), now);
    if let Ok(g) = living_rules::graph::parse(&ways["top"].to_string()) {
        let _ = crate::mind::set_graph(ctx, id, &g.to_json(), &format!("the ways of a {kind}"), "instinct", now);
    }
}
pub const SKILLS: &str = include_str!("../../scripts/skills.rhai");

#[derive(Deserialize)]
pub struct SeedMap {
    /// `valley` (96×96 classic), `realm` (any size, coast/rivers/towns/wilds) or `land` (the
    /// km-scale island of `living_rules::land`, see docs/ISLAND_AUTHORITY.md).
    pub kind: String,
    #[serde(default)]
    pub w: u32,
    #[serde(default)]
    pub h: u32,
    /// `land`: the side in metres (256..=4096).
    #[serde(default)]
    pub size: u32,
    /// `land`: a partial `LandParams` override (defaults when absent).
    #[serde(default)]
    pub params: serde_json::Value,
}

/// An established town, laid out around one of the realm's proposed town sites.
#[derive(Deserialize)]
pub struct SeedTown {
    pub name: String,
    /// On a land map, the kind of settlement it is (`town`, `village`, `giants`,
    /// `small_folk`); empty: `town` in `towns`, `village` in `villages`.
    #[serde(default)]
    pub site: String,
    /// What the town is known for (goes into residents' backgrounds).
    #[serde(default)]
    pub character: String,
    /// Occupation → number of residents (history, not assignment). Unused with `residents`.
    #[serde(default)]
    pub occupations: std::collections::BTreeMap<String, u32>,
    #[serde(default)]
    pub stores: std::collections::BTreeMap<String, u32>,
    #[serde(default)]
    pub ledger: String,
    /// A walled city (wall ring, gates) or an open village.
    #[serde(default = "yes")]
    pub walled: bool,
    /// Authored people: when given, the settlement's residents are exactly these (with their
    /// households, kin and sheets) instead of households drawn from `occupations`.
    #[serde(default)]
    pub residents: Vec<SeedResident>,
    /// What an author promises lies within reach of the settlement (kind → count within
    /// `SETTLEMENT_REACH` tiles), e.g. a fishing town's fishing spots. Seeding tops up to it
    /// on fitting ground near the settlement; what is already there counts.
    #[serde(default)]
    pub resources: std::collections::BTreeMap<String, u32>,
    /// Named buildings (a hall, workshops, a market, an inn), placed near the settlement's
    /// center with a sign giving the name; residents know them as places.
    #[serde(default)]
    pub buildings: Vec<SeedBuilding>,
    /// On a land map, which site of its kind it takes when the seed cares (docs/SEEDED_LIVES.md):
    /// the unused one nearest the named settlement, in one of `region`'s region kinds when any
    /// is (`forest`, `meadow`, ...). Without either it takes the next site of its kind.
    #[serde(default)]
    pub near: String,
    #[serde(default)]
    pub region: Vec<String>,
    /// On a hand-authored settlement (`map.params.plans`): household key -> the id of the lot
    /// it lives in (docs/AUTHORED_PLANS.md). Households it leaves out take the other homes,
    /// nearest the square first, as before.
    #[serde(default)]
    pub homes: std::collections::BTreeMap<String, String>,
}

#[derive(Deserialize)]
pub struct SeedBuilding {
    pub kind: String,
    pub name: String,
    /// A resident's name (whose it is); none for a common building.
    #[serde(default)]
    pub owner: String,
    /// What the sign beside it says after the name.
    #[serde(default)]
    pub about: String,
    /// On a hand-authored settlement: the id of the lot it is, so it stands at that lot's door
    /// instead of in a free spot near the centre.
    #[serde(default)]
    pub lot: String,
}

/// A person written by the world's author: who they are is installed as given (see
/// docs/AUTHORED_WORLDS.md); only the name is required.
#[derive(Deserialize)]
pub struct SeedResident {
    pub name: String,
    /// Age in years (converted at the world's pace; the life stage follows from it).
    #[serde(default = "thirty")]
    pub age: f32,
    /// Residents with the same household key share a house (none: a household of one).
    #[serde(default)]
    pub household: String,
    /// Work history, as in `occupations` (it chooses the starting habits and, without
    /// `knows`, the know-how); the young start with a child's habits whatever it says.
    #[serde(default)]
    pub occupation: String,
    /// Techniques known from the start (none given: the occupation's, plus fire, for adults).
    #[serde(default)]
    pub knows: Vec<String>,
    /// Names of up to two parents anywhere in the seed.
    #[serde(default)]
    pub parents: Vec<String>,
    /// What they carry at the start.
    #[serde(default = "four_berries")]
    pub inventory: std::collections::BTreeMap<String, u32>,
    /// The authored identity (narrative, values, goals, mood, traits, relations, memories,
    /// stances, places, secret), passed to the mind with people resolved to ids.
    #[serde(default)]
    pub sheet: serde_json::Value,
    /// Places this person knows beyond the seed's `town_life` ones, or in place of one of
    /// them by name (`work`): see [`crate::town::SeedPlace`].
    #[serde(default)]
    pub places: Vec<crate::town::SeedPlace>,
    /// Their daily rhythm (docs/SEEDED_LIVES.md); whatever it leaves out is drawn.
    #[serde(default)]
    pub rhythm: Option<SeedRhythm>,
    /// Their person entry in the seed's `looks` (`lp_…`, docs/LOOK.md); none: a pool entry.
    #[serde(default)]
    pub look: String,
    /// Their body's sex, "f" or "m" (docs/LIVING_CORE.md, "Body sex"). Required of every
    /// resident of a seed with `looks` or with any resident giving it (an authored cast;
    /// `look::check`); elsewhere none is the world's pick.
    #[serde(default)]
    pub sex: String,
}

/// When a person rises and goes to bed (hours of the day, any hour; past 24 for after
/// midnight), how many hours before bed are their evening, their working hours (`[from, to]`,
/// across midnight as `[22, 6]` or `[22, 30]`) and a second sleep in the day (`[from, to]`).
/// These are the person's starting values of the routines everyone has (`living_rules::rhythm`).
#[derive(Deserialize, Default, Clone)]
pub struct SeedRhythm {
    #[serde(default)]
    pub rises: Option<f32>,
    #[serde(default)]
    pub sleeps: Option<f32>,
    #[serde(default)]
    pub evening_hours: Option<f32>,
    #[serde(default)]
    pub works: Option<[f32; 2]>,
    #[serde(default)]
    pub second_sleep: Option<[f32; 2]>,
}

/// A drawn rhythm row with what the seed gives laid over it (`living_rules::rhythm::given`).
pub fn given_rhythm(mut row: Rhythm, given: &SeedRhythm) -> Rhythm {
    let g = living_rules::rhythm::Given { rises: given.rises, sleeps: given.sleeps, evening_hours: given.evening_hours, works: given.works, second_sleep: given.second_sleep };
    let h = living_rules::rhythm::given(common::hours_of(&row), &g);
    (row.rise_h, row.bed_h, row.evening_h) = (h.rise_h, h.bed_h, h.evening_h);
    (row.work_from_h, row.work_to_h, row.nap_from_h, row.nap_to_h) = (h.work_from_h, h.work_to_h, h.nap_from_h, h.nap_to_h);
    row
}

fn thirty() -> f32 {
    30.0
}

fn four_berries() -> std::collections::BTreeMap<String, u32> {
    [("berries".to_string(), 4)].into()
}

fn yes() -> bool {
    true
}

fn one_f() -> f32 {
    1.0
}

fn eight() -> u32 {
    living_rules::YEAR_DAYS as u32
}

impl SeedTown {
    fn households(&self) -> usize {
        if !self.residents.is_empty() {
            return household_keys(&self.residents).len();
        }
        (self.occupations.values().sum::<u32>() as usize).div_ceil(2).max(1)
    }
}

/// A resident's household key (their own name when they live alone).
pub(crate) fn household_of(r: &SeedResident) -> &str {
    if r.household.is_empty() {
        &r.name
    } else {
        &r.household
    }
}

/// Distinct households in first-mentioned order (the order houses are given out).
fn household_keys(rs: &[SeedResident]) -> Vec<&str> {
    let mut keys: Vec<&str> = Vec::new();
    for r in rs {
        if !keys.contains(&household_of(r)) {
            keys.push(household_of(r));
        }
    }
    keys
}

/// Residents in an order where parents come before their children in the same settlement,
/// so a child's genes come from its parents at birth (a cycle keeps the written order).
fn birth_order(rs: &[SeedResident]) -> Vec<usize> {
    let mut order: Vec<usize> = Vec::new();
    while order.len() < rs.len() {
        let before = order.len();
        for i in 0..rs.len() {
            let waits = |p: &String| rs.iter().enumerate().any(|(j, o)| j != i && &o.name == p && !order.contains(&j));
            if !order.contains(&i) && !rs[i].parents.iter().any(waits) {
                order.push(i);
            }
        }
        if order.len() == before {
            order.extend((0..rs.len()).filter(|i| !order.contains(i)).collect::<Vec<_>>());
        }
    }
    order
}

/// An authored sheet with its people resolved: `relations[]` and `memories[].about[]` name
/// people, who gain their id (`about` becomes `[{"name", "id"}]`); entries naming no one in
/// the world are dropped and returned. The private `secret` is left out: the background is a
/// public table, and the mind reads the secret from the seed itself.
pub fn resolve_sheet(sheet: &serde_json::Value, lookup: &dyn Fn(&str) -> Option<u32>) -> (serde_json::Value, Vec<String>) {
    let mut s = sheet.clone();
    let mut dropped = Vec::new();
    if let Some(o) = s.as_object_mut() {
        o.remove("secret");
    }
    if let Some(rs) = s.get_mut("relations").and_then(|v| v.as_array_mut()) {
        rs.retain_mut(|r| match r["name"].as_str().and_then(lookup) {
            Some(id) => {
                r["id"] = serde_json::json!(id);
                true
            }
            None => {
                dropped.push(format!("relation {}", r["name"]));
                false
            }
        });
    }
    if let Some(ms) = s.get_mut("memories").and_then(|v| v.as_array_mut()) {
        for m in ms.iter_mut() {
            let Some(about) = m.get_mut("about").and_then(|a| a.as_array_mut()) else { continue };
            let mut known = Vec::new();
            for a in about.iter() {
                let name = a.as_str().or_else(|| a["name"].as_str()).unwrap_or_default();
                match lookup(name) {
                    Some(id) => known.push(serde_json::json!({"name": name, "id": id})),
                    None => dropped.push(format!("memory about {name:?}")),
                }
            }
            *about = known;
        }
    }
    (s, dropped)
}

/// An authored temperament is also the body's: the sheet's person traits replace the drawn
/// or inherited ones in the genome (and are what an authored child inherits from).
fn author_temperament(ctx: &ReducerContext, id: u32, sheet: &serde_json::Value) {
    let Some(traits) = sheet["traits"].as_object() else { return };
    let Some(mut row) = ctx.db.genome().id().find(id) else { return };
    let mut genes: living_rules::genes::Genes = serde_json::from_str(&row.genes).unwrap_or_default();
    let mut changed = false;
    for t in living_rules::genes::PERSON_TRAITS {
        if let Some(v) = traits.get(t).and_then(|v| v.as_f64()) {
            genes.insert(format!("trait:{t}"), (v as f32).clamp(0.0, 100.0).round());
            changed = true;
        }
    }
    if changed {
        row.genes = serde_json::to_string(&genes).unwrap_or_default();
        ctx.db.genome().id().update(row);
        common::forget_cached(id);
    }
}

/// A small band starting from almost nothing in the wilds.
#[derive(Deserialize)]
pub struct SeedBand {
    pub name: String,
    #[serde(default)]
    pub size: u32,
    #[serde(default)]
    pub history: String,
    /// Know-how of the band's first member (or of every adult, with `family`).
    #[serde(default)]
    pub knows: Vec<String>,
    /// A family of all ages instead of `size` adults: each member's stage
    /// (elder, adult, child, infant) and trade; the young are children of the first two adults.
    #[serde(default)]
    pub family: Vec<SeedMember>,
    /// What already stands at the band's camp (e.g. a shelter and a campfire), owned by its first member.
    #[serde(default)]
    pub camp: Vec<String>,
}

#[derive(Deserialize)]
pub struct SeedMember {
    pub stage: String,
    #[serde(default)]
    pub occupation: String,
    /// Know-how of this member beyond the band's.
    #[serde(default)]
    pub knows: Vec<String>,
    /// The member's body sex, "f" or "m"; none: the world's pick (docs/LIVING_CORE.md, "Body sex").
    #[serde(default)]
    pub sex: String,
}

#[derive(Deserialize)]
pub struct Seed {
    pub run: String,
    pub seed: u64,
    #[serde(default)]
    pub map: Option<SeedMap>,
    /// Lifespans are multiplied by this (1 = a world for play; labs compress lives).
    #[serde(default = "one_f")]
    pub life_pace: f32,
    /// Days in the calendar year (lifespans are counted in years).
    #[serde(default = "eight")]
    pub year_days: u32,
    #[serde(default)]
    pub towns: Vec<SeedTown>,
    /// Multiplies how many of each resource kind the land grows (1 = normal).
    #[serde(default)]
    pub resource_scale: std::collections::BTreeMap<String, f32>,
    /// Open villages at the realm's village sites.
    #[serde(default)]
    pub villages: Vec<SeedTown>,
    #[serde(default)]
    pub bands: Vec<SeedBand>,
    #[serde(default)]
    pub people: Vec<SeedPerson>,
    pub animals: SeedAnimals,
    #[serde(default)]
    pub artifacts: Vec<SeedArtifact>,
    #[serde(default)]
    pub structures: Vec<SeedStructure>,
    /// Resource nodes placed where the author says (the land's own are generated).
    #[serde(default)]
    pub resource_nodes: Vec<SeedNode>,
    #[serde(default)]
    pub communities: Vec<SeedCommunity>,
    /// What every newcomer (a player's new character) arrives with: items and know-how. A
    /// starter kit of the world, not anything of a character before.
    #[serde(default)]
    pub newcomer: SeedNewcomer,
    /// Animal groups placed on purpose (e.g. a hostile pack near the arrival point).
    #[serde(default)]
    pub packs: Vec<SeedPack>,
    /// Where settled residents work and which places they know (land worlds).
    #[serde(default)]
    pub town_life: crate::town::SeedTownLife,
    /// Records the world starts with (a community's regard for another; docs/WORLD_RULES.md).
    #[serde(default)]
    pub records: Vec<crate::records::SeedRecord>,
    /// The world's own values of laws (`laws()` in the script), by name: `{"minds": false}`.
    #[serde(default)]
    pub rules: serde_json::Map<String, serde_json::Value>,
    /// Real minutes in one game day (the world's `day_ms`; none: the shipped 12). Laws written
    /// per game hour keep their balance per game day whatever this is.
    #[serde(default)]
    pub day_minutes: Option<f64>,
    /// The world's own laws: a Rhai overlay over the shipped script (`floors::compose`: its
    /// functions replace the base's of the same name, which stay as `base_NAME`), installed
    /// when the world is created through the same checks as `install_script`.
    #[serde(default)]
    pub laws: String,
    /// Where the overlay's source is kept, relative to `living/seeds`. A sender puts its text
    /// into `laws` (`build.rs` for a compiled seed, `living/tools/seed_text.py` for
    /// `create_floor`); a seed that names a file without its text is refused.
    #[serde(default)]
    pub laws_file: String,
    /// The world's look data (docs/LOOK.md §5): person entries, their lines' words and the pool;
    /// residents name their entry (`look`). Never sent to clients.
    #[serde(default)]
    pub looks: Option<crate::look::SeedLooks>,
}

impl Seed {
    /// The world's day in real milliseconds, checked: between 1 and 1440 real minutes.
    pub fn day_ms(&self) -> Result<u64, String> {
        match self.day_minutes {
            None => Ok(living_rules::DEFAULT_DAY_MS),
            Some(m) if (1.0..=1440.0).contains(&m) => Ok((m * 60_000.0).round() as u64),
            Some(m) => Err(format!("seed: day_minutes is between 1 and 1440 real minutes, not {m}")),
        }
    }

    /// The world's script: the shipped one, or with the seed's overlay composed over it.
    pub fn script(&self) -> Result<Option<String>, String> {
        if self.laws.trim().is_empty() {
            if !self.laws_file.is_empty() {
                return Err(format!("seed: laws_file `{}` was not read into `laws` (send the seed through living/tools/seed_text.py)", self.laws_file));
            }
            return Ok(None);
        }
        living_rules::floors::compose(SKILLS, &self.laws).map(Some).map_err(|e| format!("seed laws: {e}"))
    }
}

#[derive(Deserialize, Default)]
pub struct SeedWays {
    #[serde(default)]
    pub common: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub occupations: serde_json::Map<String, serde_json::Value>,
    #[serde(default)]
    pub top: Option<serde_json::Value>,
}

/// The parts of the seed that starting ways read (parsed once per module instance).
#[derive(Deserialize, Default)]
struct WaysOf {
    /// Which work habits people start with: `occupations` (default) or another set in
    /// `repertoire.json` (e.g. `makers`), falling back to `occupations` per occupation.
    #[serde(default)]
    habits: String,
    /// This world's own starting ways for its settled people (docs/TOWN_LIFE.md): `common`
    /// routines that replace or add to the repertoire's by name, `occupations` (routine and
    /// graph per occupation) and the desires `top`. Starting graphs only; people own them.
    #[serde(default)]
    ways: SeedWays,
}

thread_local! {
    static WAYS: std::rc::Rc<WaysOf> = std::rc::Rc::new(serde_json::from_str::<WaysOf>(&active()).unwrap_or_default());
}

#[derive(Deserialize, Default, Debug, PartialEq)]
pub struct SeedNewcomer {
    #[serde(default)]
    pub items: std::collections::BTreeMap<String, u32>,
    #[serde(default)]
    pub knows: Vec<String>,
}

/// A group of animals placed `from_m`..`to_m` from a reference point (`near`: `arrival`, the
/// newcomers' arrival point; a settlement kind such as `town`; or an animal kind such as
/// `deer`, one of that kind already placed, so a pack starts where its prey lives), outside
/// every settlement.
/// `band` keeps the group's centre within a distance band of a second point (`arrival` or a
/// settlement kind), so a pack placed near its prey also stays away from the town; with an
/// animal kind as `near`, only animals of that kind from which the band can be reached are
/// considered. `road_clear_m` keeps the centre that far from every road tile.
/// `bold` animals do not fear people (the rules read it from their background); `instinct`
/// names their starting graph in instincts.json.
#[derive(Deserialize)]
pub struct SeedPack {
    pub kind: String,
    pub count: u32,
    #[serde(default = "arrival_ref")]
    pub near: String,
    #[serde(default)]
    pub from_m: f32,
    #[serde(default = "pack_far")]
    pub to_m: f32,
    #[serde(default)]
    pub band: Option<SeedBandOf>,
    #[serde(default)]
    pub road_clear_m: f32,
    #[serde(default)]
    pub bold: bool,
    #[serde(default)]
    pub instinct: String,
    #[serde(default)]
    pub name: String,
}

/// A distance band round a point: `of` is `arrival` or a settlement kind.
#[derive(Deserialize)]
pub struct SeedBandOf {
    #[serde(default = "arrival_ref")]
    pub of: String,
    #[serde(default)]
    pub from_m: f32,
    pub to_m: f32,
}

fn arrival_ref() -> String {
    "arrival".into()
}

fn pack_far() -> f32 {
    100.0
}

/// A newcomer's starter kit (the seed's `newcomer`).
pub fn newcomer_kit(ctx: &ReducerContext, id: u32, now: u64) {
    let kit = newcomer();
    let Some(newcomer) = kit.as_ref() else { return };
    for (item, qty) in &newcomer.items {
        if living_rules::catalog::item(item).is_some() && *qty > 0 {
            common::inv_add(ctx, id as u64, item, *qty);
        }
    }
    for t in &newcomer.knows {
        if living_rules::catalog::technique(t).is_some() {
            common::learn(ctx, id, t, "what newcomers know", now);
        }
    }
}

/// A point named by a seed: the arrival point or the first settlement of a kind.
fn named_point(ctx: &ReducerContext, settlements: &[Settlement], name: &str) -> Option<(f32, f32)> {
    if name == "arrival" {
        Some(crate::island::arrival(ctx))
    } else {
        settlements.iter().find(|s| s.kind == name).map(|s| (s.x, s.y))
    }
}

/// No road tile within `r` m of `q`.
fn clear_of_roads(map: &living_rules::map::Map, q: (f32, f32), r: f32) -> bool {
    if r <= 0.0 {
        return true;
    }
    let (cx, cy, n) = (q.0.floor() as i32, q.1.floor() as i32, r.ceil() as i32);
    for dy in -n..=n {
        for dx in -n..=n {
            if ((dx * dx + dy * dy) as f32) <= r * r && map.get(cx + dx, cy + dy) == Terrain::Road {
                return false;
            }
        }
    }
    true
}

/// The seed's packs, placed after the world's other animals.
fn packs(ctx: &ReducerContext, map: &living_rules::map::Map, packs: &[SeedPack], now: u64) {
    let settlements: Vec<Settlement> = ctx.db.settlement().iter().collect();
    for p in packs {
        let band = match &p.band {
            Some(b) => match named_point(ctx, &settlements, &b.of) {
                Some(at) => Some((at, b)),
                None => {
                    log::warn!("pack of {}: no {} for its band", p.kind, b.of);
                    continue;
                }
            },
            None => None,
        };
        // Reference points: the named point, or every living animal of the kind (by id, so the
        // order does not depend on the index).
        let mut refs: Vec<(f32, f32)> = if let Some(at) = named_point(ctx, &settlements, &p.near) {
            vec![at]
        } else if common::species(&p.near).is_some() {
            let mut there: Vec<u32> = ctx.db.character().kind().filter(p.near.as_str()).filter(|c| c.alive).map(|c| c.id).collect();
            there.sort_unstable();
            there.iter().filter_map(|id| ctx.db.body().id().find(*id)).map(|b| (b.x, b.y)).collect()
        } else {
            Vec::new()
        };
        if let Some((at, b)) = band {
            refs.retain(|r| {
                let d = common::dist(*r, at);
                d + p.to_m >= b.from_m && d - p.to_m <= b.to_m
            });
        }
        for i in (1..refs.len()).rev() {
            refs.swap(i, rng(ctx).gen_range(0..=i as u32) as usize);
        }
        let outside = |q: (f32, f32)| settlements.iter().all(|s| common::dist(q, (s.x, s.y)) > s.radius_m + 15.0);
        let in_band = |q: (f32, f32)| band.map_or(true, |(at, b)| (b.from_m..=b.to_m).contains(&common::dist(q, at)));
        let tries = if refs.len() == 1 { 400 } else { 60 };
        let pick = |r: (f32, f32), lo: f32, hi: f32, tries: usize| {
            (0..tries).find_map(|_| {
                let ang: f32 = rng(ctx).gen_range(0.0..std::f32::consts::TAU);
                let d: f32 = rng(ctx).gen_range(lo..hi.max(lo + 1.0));
                let q = (r.0 + ang.d_cos() * d, r.1 + ang.d_sin() * d);
                (map.free(q.0, q.1) && outside(q) && in_band(q) && clear_of_roads(map, q, p.road_clear_m)).then_some((q, r))
            })
        };
        let mut found = refs.iter().find_map(|r| pick(*r, p.from_m, p.to_m, tries));
        if found.is_none() {
            if let Some((at, b)) = band {
                // Nothing of `near` within reach of the band: the band alone places the pack.
                log::warn!("pack of {}: no {} within reach of {}..{} m from {}; placed by the band alone", p.kind, p.near, b.from_m, b.to_m, b.of);
                found = pick(at, b.from_m, b.to_m, 400);
            }
        }
        let Some((centre, r)) = found else {
            log::warn!("pack of {}: no room {}..{} m from {}", p.kind, p.from_m, p.to_m, p.near);
            continue;
        };
        let w = common::world(ctx);
        let (admin, minded) = common::mind_controller(ctx);
        for _ in 0..p.count {
            let at = (0..30).map(|_| (centre.0 + rng(ctx).gen_range(-4.0f32..4.0), centre.1 + rng(ctx).gen_range(-4.0f32..4.0))).find(|q| map.free(q.0, q.1)).unwrap_or(centre);
            let name = animal_name(ctx, &p.kind);
            let age = common::life_of(ctx, &p.kind).age_at(0.3 + 0.3 * rng(ctx).gen::<f32>(), common::pace(&w));
            let id = spawn_with(ctx, &name, &p.kind, admin, minded, at, now, age, (0, 0));
            let text = serde_json::json!({ "pack": if p.name.is_empty() { format!("the {}s near {}", p.kind, p.near) } else { p.name.clone() }, "bold": p.bold }).to_string();
            match ctx.db.background().id().find(id) {
                Some(mut b) => {
                    b.text = text;
                    ctx.db.background().id().update(b);
                }
                None => {
                    ctx.db.background().insert(Background { id, text });
                }
            }
            if !p.instinct.is_empty() {
                let all = instincts();
                match all.get(p.instinct.as_str()) {
                    Some(g) => {
                        if let Err(e) = crate::mind::set_graph(ctx, id, &as_installed(ctx, &p.instinct, g), "instinct", "seed", now) {
                            log::warn!("pack instinct {}: {e}", p.instinct);
                        }
                    }
                    None => log::warn!("pack instinct {} is not in instincts.json", p.instinct),
                }
            }
        }
        let from_band = band.map_or(String::new(), |(at, b)| format!(", {:.0} m from {}", common::dist(centre, at), b.of));
        log::info!("placed {} {}s at ({:.0}, {:.0}), {:.0} m from {}{from_band}", p.count, p.kind, centre.0, centre.1, common::dist(centre, r), p.near);
    }
}

/// A digest of where the founding animals start (kind and start point, in that order), so
/// two publishes of one seed can be compared from their logs.
fn animal_digest(ctx: &ReducerContext) -> (usize, u64) {
    let mut starts: Vec<(String, u32, u32)> = ctx.db.character().iter().filter(|c| c.kind != "person").map(|c| (c.kind, c.home_x.to_bits(), c.home_y.to_bits())).collect();
    starts.sort();
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for (k, x, y) in &starts {
        for b in k.bytes().chain(x.to_le_bytes()).chain(y.to_le_bytes()) {
            h = (h ^ b as u64).wrapping_mul(0x0100_0000_01b3);
        }
    }
    (starts.len(), h)
}

pub fn communities(ctx: &ReducerContext, now: u64) {
    let Ok(s) = serde_json::from_str::<Seed>(&active()) else { return };
    for sc in &s.communities {
        if ctx.db.community().iter().any(|c| c.name == sc.name) {
            continue;
        }
        let ids: Vec<u32> = sc.members.iter().filter_map(|n| ctx.db.character().iter().find(|c| &c.name == n && c.alive).map(|c| c.id)).collect();
        let founder = ids.first().copied().unwrap_or(0);
        let c = ctx.db.community().insert(Community { id: 0, name: sc.name.clone(), founder, founded_ms: 0, home_x: sc.home[0], home_y: sc.home[1] });
        for id in ids {
            if ctx.db.membership().member().find(id).is_none() {
                ctx.db.membership().insert(Membership { id: 0, community: c.id, member: id, since_ms: now });
                crate::perception::knowledge_changed(ctx, None);
            }
        }
    }
}

#[derive(Deserialize)]
pub struct SeedPerson {
    pub name: String,
    pub at: [f32; 2],
    #[serde(default)]
    pub knows: Vec<String>,
}

#[derive(Deserialize)]
pub struct SeedCommunity {
    pub name: String,
    pub home: [f32; 2],
    pub members: Vec<String>,
}

#[derive(Deserialize)]
pub struct SeedStructure {
    pub kind: String,
    pub at: [f32; 2],
    #[serde(default)]
    pub owner: String,
    #[serde(default)]
    pub contents: std::collections::BTreeMap<String, u32>,
    /// For a fire that burns fuel (its kind `burns`): the units it starts burning with (0: out).
    #[serde(default)]
    pub fuel: f32,
}

/// A resource node the author places: its kind (one of the script's `resources()`), where, and
/// what it holds and regrows (the kind's `max` and `regrow_per_h` when not given). Nodes
/// that name the same `pool` share one stock, held by the first of them: a fishing ground's
/// spots, each fished from but all drawing on the same fish.
#[derive(Deserialize)]
pub struct SeedNode {
    pub kind: String,
    pub at: [f32; 2],
    #[serde(default)]
    pub max: Option<f32>,
    /// Units it regrows a game hour of growing time, turned into real time for the world's day.
    #[serde(default)]
    pub regrow_per_h: Option<f32>,
    /// The same per real minute, as goods-1 wrote it; `regrow_per_h` wins when both are given.
    #[serde(default)]
    pub regrow: Option<f32>,
    #[serde(default)]
    pub pool: String,
}

#[derive(Deserialize)]
pub struct SeedArtifact {
    pub kind: String,
    pub at: [f32; 2],
    pub author_name: String,
    #[serde(default)]
    pub topic: String,
    pub text: String,
}

#[derive(Deserialize)]
pub struct SeedAnimals {
    pub deer: u32,
    pub wolf: u32,
    /// Where each kind lives, when not its usual ground (wolves in forest, others on grass):
    /// e.g. wolves on a city floor's open wastes.
    #[serde(default)]
    pub habitat: std::collections::BTreeMap<String, Habitat>,
}

/// The ground a kind of animal is placed on.
#[derive(Deserialize, Clone, Default)]
pub struct Habitat {
    /// Terrain classes (`living_rules::map::Terrain::name`: grass, forest, sand, dirt...).
    pub ground: Vec<String>,
    /// Only outside every settlement's radius (wild country, not a city's open ground).
    #[serde(default)]
    pub wild: bool,
}

thread_local! {
    /// The seed's habitats, with the settlements to keep wild animals out of (centre, radius).
    static HABITATS: std::cell::RefCell<Option<(std::collections::BTreeMap<String, Habitat>, Vec<(f32, f32, f32)>)>> = const { std::cell::RefCell::new(None) };
}

#[cfg(all(feature = "native-step", not(target_arch = "wasm32")))]
pub(crate) fn reset_caches() {
    DRAWS.with(|c| *c.borrow_mut() = None);
    ACTIVE.with(|c| *c.borrow_mut() = None);
    NEWCOMER.with(|c| *c.borrow_mut() = None);
    RESOURCE_SCALE.with(|c| c.borrow_mut().clear());
    HABITATS.with(|c| *c.borrow_mut() = None);
}

pub fn young_instinct(kind: &str) -> String {
    let all = instincts();
    all.get(format!("{kind}_young").as_str()).map(|v| v.to_string()).unwrap_or_else(|| instinct(kind))
}

pub fn instinct(kind: &str) -> String {
    let all = instincts();
    all.get(kind).or_else(|| all.get("person")).map(|v| v.to_string()).unwrap_or_default()
}

/// A starting instinct as this world installs it: `graph` (instincts.json's `name`) with the
/// wolves' spacing reflex beside each hunt while the `pack_reflex` law is on and `name` is a
/// grown wolf's (`graph::with_pack_reflex`, docs/PACK_MIND.md).
pub fn as_installed(ctx: &ReducerContext, name: &str, graph: &serde_json::Value) -> String {
    if living_rules::graph::reflex_applies(name) && common::laws(ctx).pack_reflex {
        living_rules::graph::with_pack_reflex(graph).to_string()
    } else {
        graph.to_string()
    }
}

/// Create the world from its seed in this one call: terrain, resources, people and animals.
/// A land too big for one reducer's budget is created in steps instead (`floor`).
pub fn seed(ctx: &ReducerContext, now: u64) {
    let s: Seed = serde_json::from_str(&active()).expect("seed json");
    let mut hosted: Option<crate::island::Hosted> = None;
    let (mut map, realm) = match &s.map {
        Some(m) if m.kind == "realm" => {
            let r = living_rules::realm::generate(s.seed, m.w.max(64), m.h.max(64));
            (r.to_map(), Some(r))
        }
        Some(m) if m.kind == "land" => {
            // Cover geometry only for a world whose cover law is on (docs/COVER_SIGHT.md,
            // "Cover geometry"): the seed's laws are installed before this (`floor::begin`).
            let h = crate::island::generate(s.seed, m, common::laws(ctx).cover_sight_on).expect("land seed");
            let map = h.map.clone();
            hosted = Some(h);
            (map, None)
        }
        _ => (living_rules::map::generate(s.seed), None),
    };
    // Settlements are laid out first: their walls and roads are part of the terrain.
    let mut settlements: Vec<(&SeedTown, living_rules::city::Layout)> = Vec::new();
    if let Some(r) = &realm {
        for (t, site) in s.towns.iter().zip(r.towns.iter()).chain(s.villages.iter().zip(r.villages.iter())) {
            let n = t.households();
            // Room to live: an open town spreads with its households (it was 11 tiles across
            // for ten households, and everyone lived on top of each other).
            let radius = if t.walled { (3 + n as i32).clamp(9, 16) } else { (3 + n as i32).clamp(8, 14) };
            let layout = living_rules::city::lay_out(&mut map, *site, n, radius, t.walled);
            settlements.push((t, layout));
        }
    }
    let map = map;
    for id in map.chunks().collect::<Vec<_>>() {
        ctx.db.terrain_chunk().insert(TerrainChunk { id, tiles: map.chunk_bytes(id) });
    }
    world_row(ctx, &s, &map);
    if let Some(h) = &hosted {
        crate::island::build(ctx, h, now);
    }
    RESOURCE_SCALE.with(|r| *r.borrow_mut() = s.resource_scale.clone());
    {
        let _draws = Creating::start(s.seed, STEP_RESOURCES);
        spawn_resources(ctx, &map, now);
    }
    populate(ctx, &s, &map, hosted.as_ref(), realm.as_ref(), settlements, now);
}

/// The world row's seed, run and map size, once the terrain is in.
pub fn world_row(ctx: &ReducerContext, s: &Seed, map: &living_rules::map::Map) {
    if let Some(mut w) = ctx.db.world().id().find(0) {
        w.run = s.run.clone();
        w.seed = s.seed;
        w.width = map.w;
        w.height = map.h;
        w.life_pace = s.life_pace;
        w.year_days = s.year_days;
        ctx.db.world().id().update(w);
        common::invalidate_world();
        common::invalidate_calendar();
    }
    common::invalidate_map();
}

/// Everything after the terrain and the wild resources: settlements' stores, people, their
/// households and communities, structures, artifacts, bands and animals.
pub fn populate<'a>(ctx: &ReducerContext, s: &'a Seed, map: &living_rules::map::Map, hosted: Option<&crate::island::Hosted>, realm: Option<&living_rules::realm::Realm>, mut settlements: Vec<(&'a SeedTown, living_rules::city::Layout)>, now: u64) {
    for w in crate::sex::sheet_warnings(s) {
        log::warn!("seed sex: {w}");
    }
    let _draws = Creating::start(s.seed, STEP_POPULATE);
    // The look data first: everyone made from here on is given a look as they are.
    crate::look::genesis(ctx, s.looks.as_ref());
    // A land world's settlements are already laid out; seeded ones get residents.
    let seeded: Vec<Option<&SeedTown>> = hosted.map(|h| crate::island::match_seed(h, &s.towns, &s.villages)).unwrap_or_default();
    if let Some(h) = hosted {
        for (p, t) in h.settlements.iter().zip(&seeded) {
            if let Some(t) = t {
                settlements.push((t, crate::island::layout(p)));
            }
        }
        let unplaced = s.towns.len() + s.villages.len() - seeded.iter().flatten().count();
        if unplaced > 0 {
            log::warn!("{unplaced} seeded settlements found no site of their kind on this land");
        }
    }
    if let Some(h) = hosted {
        plan_resources(ctx, map, &h.resources, now);
        plan_structures(ctx, map, h, None, now);
    }
    for (t, layout) in &settlements {
        settlement_resources(ctx, &map, t, layout.center, now);
    }
    let (admin, minded) = common::mind_controller(ctx);
    for p in &s.people {
        let at = map.nearest_walkable(p.at[0], p.at[1]).unwrap_or((48.0, 48.0));
        let id = spawn_creature(ctx, &p.name, "person", admin, minded, at, now);
        common::inv_add(ctx, id as u64, "berries", 5);
        for t in &p.knows {
            common::learn(ctx, id, t, "seed", now);
        }
        crate::perceive::request_deliberation(ctx, id, "You are taking in your surroundings.", now);
    }
    for st in &s.structures {
        let owner = ctx.db.character().iter().find(|c| c.name == st.owner).map(|c| c.id).unwrap_or(0);
        let contents: Vec<(String, u32)> = st.contents.iter().map(|(k, v)| (k.clone(), *v)).collect();
        // A fire the seed gives fuel starts lit, burning it down from now.
        put_authored(ctx, map, &st.kind, (st.at[0], st.at[1]), false, owner, &contents, st.fuel, now);
    }
    place_nodes(ctx, &s.resource_nodes, now);
    for a in &s.artifacts {
        let at = map.nearest_walkable(a.at[0], a.at[1]).unwrap_or((48.0, 48.0));
        common::invalidate_structures(ctx);
        let st = ctx.db.structure().insert(Structure { id: 0, kind: a.kind.clone(), x: at.0, y: at.1, chunk: chunk_of(at.0, at.1), owner: 0, built_ms: 0, lit_until_ms: 0 });
        ctx.db.artifact().insert(Artifact { id: 0, kind: a.kind.clone(), holder: STRUCTURE_BIT | st.id, author: 0, author_name: a.author_name.clone(), written_ms: 0, topic: a.topic.clone(), text: a.text.clone() });
    }
    let mut authored: Vec<(String, u32)> = Vec::new();
    let mut households: std::collections::BTreeMap<String, u32> = Default::default();
    for (t, layout) in &settlements {
        authored.extend(town(ctx, &map, t, layout, &mut households, now));
    }
    // A plan's structures that belong to a household, now that its people and house exist.
    if let Some(h) = hosted {
        plan_structures(ctx, map, h, Some(&households), now);
    }
    settle_authored(ctx, &s, &authored, now);
    if let Some(h) = hosted {
        crate::island::settle(ctx, h, &seeded, &s.town_life);
    }
    // Townsfolk know where the other towns stand (they grew up hearing of them); what is
    // there and how the way goes, they learn by going. It is part of their background, which
    // their minds turn into remembered places.
    if settlements.len() > 1 {
        let towns: Vec<serde_json::Value> = settlements.iter().map(|(t, l)| serde_json::json!({"name": t.name, "at": [l.center.0.round(), l.center.1.round()]})).collect();
        for mut bg in ctx.db.background().iter().collect::<Vec<_>>() {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&bg.text) else { continue };
            if v.get("town").is_none() {
                continue;
            }
            v["towns_known"] = serde_json::Value::Array(towns.iter().filter(|t| t["name"] != v["town"]).cloned().collect());
            bg.text = v.to_string();
            ctx.db.background().id().update(bg);
        }
    }
    if hosted.is_some() {
        // `homestead` scans the whole map against every food source, which does not scale to
        // a km-scale land; bands there need wild sites first.
        if !s.bands.is_empty() {
            log::warn!("{} bands not placed: a land world has no wild sites yet", s.bands.len());
        }
    } else if let Some(r) = realm {
        for (i, b) in s.bands.iter().enumerate() {
            if let Some(site) = r.wilds.get(i) {
                band(ctx, &map, b, *site, now);
            }
        }
    } else {
        // Without a realm's wild sites, families live where people would: on open
        // ground with berries and water within reach.
        let mut taken: Vec<(f32, f32)> = Vec::new();
        for b in &s.bands {
            let site = homestead(ctx, &map, &taken);
            taken.push(site);
            band(ctx, &map, b, site, now);
        }
    }
    communities(ctx, now);
    crate::records::seed(ctx, &s.records, now);
    set_habitats(ctx, s);
    // The animals draw from a stream of their own: where they start must not depend on how many
    // draws the people before them made (a founder draws a knack for every skill its body has,
    // so adding a skill moved every herd: docs/PACK_MIND.md, the island's pack check).
    let _animal_draws = Creating::start(s.seed, STEP_ANIMALS);
    // Animals start in their species' groups (herds, packs), so a few wolves on a large map
    // are a pack that can breed rather than strangers who never meet.
    for (kind, count) in [("deer", s.animals.deer), ("wolf", s.animals.wolf)] {
        let group = common::species(kind).map_or(1, |sp| sp.group.max(1));
        let mut left = count;
        while left > 0 {
            let Some(at) = animal_spot(ctx, &map, kind) else { break };
            for _ in 0..group.min(left) {
                let spot = (0..20)
                    .map(|_| (at.0 + rng(ctx).gen_range(-3.0f32..3.0), at.1 + rng(ctx).gen_range(-3.0f32..3.0)))
                    .find(|p| animal_ground(&map, kind, p.0 as i32, p.1 as i32))
                    .unwrap_or(at);
                spawn_animal(ctx, kind, spot, now);
            }
            left -= group.min(left);
        }
    }
    packs(ctx, &map, &s.packs, now);
    let (n, digest) = animal_digest(ctx);
    log::info!("founding animals: {n}, starts digest {digest:016x}");
}

fn animal_ground(map: &living_rules::map::Map, kind: &str, x: i32, y: i32) -> bool {
    if x < 1 || y < 1 || x >= map.w as i32 - 1 || y >= map.h as i32 - 1 {
        return false;
    }
    let t = map.get(x, y);
    let seeded = HABITATS.with(|h| {
        let h = h.borrow();
        let (habitats, settlements) = h.as_ref()?;
        let hab = habitats.get(kind)?;
        let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
        Some(hab.ground.iter().any(|g| g == t.name()) && !(hab.wild && settlements.iter().any(|s| (px - s.0).d_hypot(py - s.1) < s.2)))
    });
    if let Some(ok) = seeded {
        return ok;
    }
    match kind {
        "wolf" => t == Terrain::Forest,
        _ => t == Terrain::Grass,
    }
}

/// Take the seed's habitats (and the settlements wild animals keep out of) for placement.
fn set_habitats(ctx: &ReducerContext, s: &Seed) {
    let settlements = ctx.db.settlement().iter().map(|st| (st.x, st.y, st.radius_m)).collect();
    HABITATS.with(|h| *h.borrow_mut() = Some((s.animals.habitat.clone(), settlements)));
}

/// The seed's habitats in this instance, for animals placed later (migrants at the edges).
fn ensure_habitats(ctx: &ReducerContext) {
    if HABITATS.with(|h| h.borrow().is_none()) {
        if let Ok(s) = serde_json::from_str::<Seed>(&active()) {
            set_habitats(ctx, &s);
        }
    }
}

/// An animal is a character like any other: its own name, an LLM mind (via the admin
/// controller) and a species body. Names come from the species list, then numbered.
pub fn spawn_animal(ctx: &ReducerContext, kind: &str, at: (f32, f32), now: u64) -> u32 {
    let name = animal_name(ctx, kind);
    let (admin, minded) = common::mind_controller(ctx);
    // Seeded wildlife spans all ages (fractions of the lifespan).
    let w = common::world(ctx);
    // A living population has more young than old: ages skew young.
    let u: f32 = rng(ctx).gen_range(0.0f32..1.0);
    let f = 0.05 + 0.75 * u * u;
    let age = common::life_of(ctx, kind).age_at(f, common::pace(&w));
    spawn_with(ctx, &name, kind, admin, minded, at, now, age, (0, 0))
}

/// A newborn animal: named from its species' list, beside its mother.
pub fn spawn_young(ctx: &ReducerContext, kind: &str, at: (f32, f32), now: u64, parents: (u32, u32)) -> u32 {
    let name = animal_name(ctx, kind);
    let (admin, minded) = common::mind_controller(ctx);
    spawn_with(ctx, &name, kind, admin, minded, at, now, 0.0, parents)
}

/// Newcomers from the wilds beyond the map: a group of grown ones of `kind` comes in near an
/// edge on fitting ground (see `Migrate`), with a line in the chronicle. False when the map
/// has no such ground.
pub fn migrate(ctx: &ReducerContext, kind: &str, m: &living_rules::species::Migrate, now: u64) -> bool {
    ensure_habitats(ctx);
    let map = common::map(ctx);
    let Some((at, dir)) = living_rules::species::edge_spot(map.w, map.h, |x, y| animal_ground(&map, kind, x, y), || rng(ctx).gen::<f32>()) else {
        log::warn!("no {kind} could come in: no fitting ground near the map's edges");
        return false;
    };
    let (admin, minded) = common::mind_controller(ctx);
    let w = common::world(ctx);
    let life = common::life_of(ctx, kind);
    for _ in 0..m.group.max(1) {
        let spot = (0..20)
            .map(|_| (at.0 + rng(ctx).gen_range(-3.0f32..3.0), at.1 + rng(ctx).gen_range(-3.0f32..3.0)))
            .find(|p| animal_ground(&map, kind, p.0 as i32, p.1 as i32))
            .unwrap_or(at);
        // Grown, and young enough to breed for a while.
        let f = rng(ctx).gen_range(life.child + 0.01..(life.child + life.elder) / 2.0);
        let name = animal_name(ctx, kind);
        spawn_with(ctx, &name, kind, admin, minded, spot, now, life.age_at(f, common::pace(&w)), (0, 0));
    }
    common::chronicle(ctx, now, "arrival", 0, 0, at, m.story(kind, dir));
    true
}

fn animal_name(ctx: &ReducerContext, kind: &str) -> String {
    let names = common::species(kind).map(|s| s.names).unwrap_or_default();
    let used: Vec<String> = ctx.db.character().kind().filter(kind).map(|c| c.name).collect();
    let name = names
        .iter()
        .find(|n| !used.contains(n))
        .cloned()
        .unwrap_or_else(|| format!("{} {}", names.get(used.len() % names.len().max(1)).cloned().unwrap_or_else(|| kind.to_string()), used.len() / names.len().max(1) + 1));
    name
}

pub fn animal_spot(ctx: &ReducerContext, map: &living_rules::map::Map, kind: &str) -> Option<(f32, f32)> {
    for _ in 0..200 {
        let x = rng(ctx).gen_range(4..map.w as i32 - 4);
        let y = rng(ctx).gen_range(4..map.h as i32 - 4);
        if animal_ground(map, kind, x, y) {
            return Some((x as f32 + 0.5, y as f32 + 0.5));
        }
    }
    // Where its ground is scarce (a city floor's few patches), random draws miss: walk a coarse
    // lattice from a random start instead, so a kind that has ground anywhere finds it.
    let step = 7;
    let (w, h) = ((map.w as i32 - 8) / step, (map.h as i32 - 8) / step);
    let n = (w.max(1) * h.max(1)) as u32;
    let start = rng(ctx).gen_range(0..n);
    (0..n).map(|k| (start + k) % n).find_map(|c| {
        let (x, y) = (4 + (c as i32 % w.max(1)) * step, 4 + (c as i32 / w.max(1)) * step);
        animal_ground(map, kind, x, y).then_some((x as f32 + 0.5, y as f32 + 0.5))
    })
}

/// A grown creature (a quarter of the way through life) with no known parents.
pub fn spawn_creature(ctx: &ReducerContext, name: &str, kind: &str, controller: Identity, ai: bool, at: (f32, f32), now: u64) -> u32 {
    let w = common::world(ctx);
    let age = common::life_of(ctx, kind).age_at(0.25, common::pace(&w));
    spawn_with(ctx, name, kind, controller, ai, at, now, age, (0, 0))
}

#[allow(clippy::too_many_arguments)]
pub fn spawn_with(ctx: &ReducerContext, name: &str, kind: &str, controller: Identity, ai: bool, at: (f32, f32), now: u64, age: f32, parents: (u32, u32)) -> u32 {
    spawn_sexed(ctx, name, kind, controller, ai, at, now, age, parents, None)
}

/// [`spawn_with`] for a person whose body sex is given (`sex`: a seed's, a player's choice);
/// `None`, and every person made through `spawn_with`, takes the world's pick
/// (`sex::give`). The row is written right after the character, before anything in this
/// transaction reads it (the look's pool pick below, a newborn's first mind call later).
#[allow(clippy::too_many_arguments)]
pub fn spawn_sexed(ctx: &ReducerContext, name: &str, kind: &str, controller: Identity, ai: bool, at: (f32, f32), now: u64, age: f32, parents: (u32, u32), sex: Option<living_rules::sex::Sex>) -> u32 {
    // A new character can make two people the parents of one child (they then know each
    // other's names), so the shared answers start again, and each parent's knowledge epoch moves.
    crate::perception::answers_changed();
    for p in [parents.0, parents.1].into_iter().filter(|p| *p != 0) {
        crate::perception::knowledge_changed(ctx, Some(p));
    }
    let c = ctx.db.character().insert(Character {
        id: 0,
        name: name.into(),
        kind: kind.into(),
        controller,
        ai,
        alive: true,
        born_ms: now,
        died_ms: 0,
        cause: String::new(),
        home_x: at.0,
        home_y: at.1,
        birth_age_days: age,
        parent_a: parents.0,
        parent_b: parents.1,
        stage: {
            let w = common::world(ctx);
            common::stage_code(common::life_of(ctx, kind).stage(age, common::pace(&w)))
        },
    });
    let id = c.id;
    if kind == "person" {
        crate::sex::give(ctx, id, sex);
    }
    motion::spawn_body(ctx, id, kind, at, now);
    // Genes: a founder's are drawn for its species, a child's come from its parents.
    let genes = {
        let mut u = || rng(ctx).gen::<f32>();
        if parents.0 != 0 && parents.1 != 0 {
            living_rules::genes::inherit(&common::genes_of(ctx, parents.0), &common::genes_of(ctx, parents.1), &mut u)
        } else {
            let sp = common::species(kind);
            let temperament = sp.as_ref().map(|s| s.temperament.clone()).filter(|t| !t.is_empty()).unwrap_or_else(living_rules::genes::person_temperament);
            let skills: Vec<String> = sp
                .and_then(|s| s.skills)
                .unwrap_or_else(|| common::scripts(ctx).skills().names().map(String::from).collect());
            // A skill that borrows another's knack (the rules' `<skill>_combat()`) draws none.
            let sc = common::scripts(ctx);
            let skills: Vec<String> = skills.into_iter().filter(|s| sc.shapes().knack(s) == s.as_str()).collect();
            let mut g = living_rules::genes::founder(&temperament, &skills, &mut u);
            // Drawn from the character alone, so the world's random stream is unchanged.
            g.extend(living_rules::genes::constitution(&mut common::hashed_draws(id, 1)));
            g
        }
    };
    if kind == "person" {
        let w = common::world(ctx);
        ctx.db.rhythm().insert(drawn_rhythm(id, living_rules::day_of(now, w.epoch_ms, w.day_ms) as u32));
    }
    ctx.db.genome().insert(Genome { id, genes: serde_json::to_string(&genes).unwrap_or_default(), ways: String::new() });
    let max_hp = common::scripts(ctx).num_of("max_hp", kind, 100.0) as f32 * living_rules::genes::gene(&genes, "vitality");
    ctx.db.vitals().insert(Vitals {
        id,
        hp: max_hp,
        max_hp,
        hunger: common::laws(ctx).spawn_hunger,
        energy: common::laws(ctx).spawn_energy,
        at_ms: now,
        hp_rate: 0.0,
        hunger_rate: 0.0,
        energy_rate: 0.0,
        rate_key: 0,
        hurt_ms: 0,
        hurt_by: 0,
        stamina: 0.0,
        stamina_max: 0.0,
        stamina_rate: 0.0,
        stamina_from_ms: 0,
        focus: 0.0,
        focus_max: 0.0,
        focus_rate: 0.0,
        focus_from_ms: 0,
    });
    // Breath and focus full, as much as its tiredness allows (the `pools` law).
    if let Some(mut v) = ctx.db.vitals().id().find(id) {
        let p = common::pools_of(ctx, id, now);
        v.stamina_max = p.stamina.cap(v.energy);
        v.stamina = v.stamina_max;
        v.focus_max = p.focus.cap(v.energy);
        v.focus = v.focus_max;
        ctx.db.vitals().id().update(v);
    }
    // The young start from their species' young instinct (a baby cries and follows a parent).
    let graph = if c.stage == 0 {
        young_instinct(kind)
    } else {
        let all = instincts();
        match all.get(kind) {
            Some(g) => as_installed(ctx, kind, g),
            None => instinct(kind),
        }
    };
    ctx.db.brain().insert(Brain { id, graph, revision: 1, plan: "instinct".into(), source: "instinct".into(), installed_ms: now });
    // Its starting graph is not a mind's thought: its first deliberation request is not held
    // back by `think_min_s` (the reflection and drive timers still count from its birth).
    let think_gate = common::species(kind).map_or(0, |s| s.cognition.think_min_s * 1000);
    ctx.db.mind_state().insert(MindState {
        id,
        slot: (id % 60) as u8,
        revision: 1,
        cursors: Vec::new(),
        marks: Vec::new(),
        last: None,
        active: Vec::new(),
        status: String::new(),
        fails: 0,
        heard_ms: 0,
        speaker: 0,
        spoke_ms: 0,
        deliberated_ms: now.saturating_sub(think_gate),
        seen: Vec::new(),
        alerts: 0,
        fast_until: 0,
        hailed_ms: 0,
        hailer: 0,
    });
    if kind == "person" && parents.0 == 0 {
        common::chronicle(ctx, now, "arrival", id, 0, at, format!("{name} arrived"));
    }
    // A look from the world's pool (an authored resident is given its own after: `town`).
    if kind == "person" {
        crate::look::assign(ctx, id, None, now);
    }
    if kind != "person" && c.stage >= 2 {
        give_ways(ctx, id, kind, now);
    }
    id
}

/// A fresh node's amount by kind, for resources an author places: the kind's `max` in the
/// script's `resources()` (tree 8, boulder and clay bank 6, reeds 4, the rest 5 in the shipped
/// rules).
fn resource_max(sc: &living_rules::script::Scripts, kind: &str) -> f32 {
    resource_number(sc, kind, "max", 5.0)
}

/// A planned settlement's authored resources (`PlanSpec::resources`), at the nearest walkable
/// tile to each point, with the author's `max` and `regrow_per_h` (else the kind's), those naming
/// one `pool` sharing the first one's stock. A kind the world does not have was refused by
/// `floor::check`; one that slips past is left out and logged.
fn plan_resources(ctx: &ReducerContext, map: &living_rules::map::Map, at: &[living_rules::settle::LaidResource], now: u64) {
    let sc = common::scripts(ctx);
    let mut unknown: std::collections::BTreeMap<&str, u32> = std::collections::BTreeMap::new();
    let mut pools: std::collections::BTreeMap<&str, u64> = Default::default();
    let mut placed = 0;
    for r in at {
        let kind = &r.kind;
        if living_rules::catalog::kind_class(kind) != Some(living_rules::catalog::KindClass::Resource) {
            *unknown.entry(kind.as_str()).or_default() += 1;
            continue;
        }
        let Some(q) = map.nearest_walkable(r.at.0, r.at.1) else { continue };
        let max = r.max.unwrap_or_else(|| resource_max(&sc, kind));
        let regen = r.regrow_per_h.map_or_else(|| sc.regrow_per_min(kind, 0.5), |v| v as f64 * sc.per_minute()) as f32;
        let pool = if r.pool.is_empty() { 0 } else { pools.get(r.pool.as_str()).copied().unwrap_or(0) };
        common::invalidate_resources(ctx, None);
        let row = ctx.db.resource_node().insert(ResourceNode { id: 0, kind: kind.clone(), x: q.0, y: q.1, chunk: chunk_of(q.0, q.1), amount: max, max, regen, at_ms: now, pool });
        if !r.pool.is_empty() && pool == 0 {
            pools.insert(&r.pool, row.id);
            let mut head = row;
            head.pool = head.id;
            ctx.db.resource_node().id().update(head);
        }
        placed += 1;
    }
    if !unknown.is_empty() {
        log::warn!("plan resources of kinds this world does not have, left out: {unknown:?}");
    }
    if placed > 0 {
        log::info!("plan resources: {placed} placed");
    }
}

/// A structure an author places (a seed's `structures`, a plan's): at the nearest walkable tile,
/// or, `exact`, where it is (a household's own inside its lot, `settle::placed_structures`),
/// with its contents, and, for a fire that burns fuel, lit with `fuel` units burning down from
/// now.
#[allow(clippy::too_many_arguments)]
fn put_authored(ctx: &ReducerContext, map: &living_rules::map::Map, kind: &str, at: (f32, f32), exact: bool, owner: u32, contents: &[(String, u32)], fuel: f32, now: u64) -> u64 {
    let at = if exact { at } else { map.nearest_walkable(at.0, at.1).unwrap_or((48.0, 48.0)) };
    common::invalidate_structures(ctx);
    let burns = common::scripts(ctx).structure(kind).burns.clone();
    let lit_until_ms = burns.filter(|_| fuel > 0.0).and_then(|b| living_rules::fire::fed(0, now, fuel, b.rate, common::world(ctx).day_ms, None)).unwrap_or(0);
    let row = ctx.db.structure().insert(Structure { id: 0, kind: kind.to_string(), x: at.0, y: at.1, chunk: chunk_of(at.0, at.1), owner, built_ms: now, lit_until_ms });
    for (item, q) in contents {
        common::inv_add(ctx, STRUCTURE_BIT | row.id, item, *q);
    }
    row.id
}

/// A planned settlement's authored structures (`PlanSpec::structures`) and its lots' stores
/// (`LotSpec::contents`, into the structure at the lot's door, which `island::build` placed).
/// With `owners` (households' owners by key, once the residents exist) only those that belong
/// to a household (`owner: "household:<key>"`), owned by its house's owner; without, the rest.
fn plan_structures(ctx: &ReducerContext, map: &living_rules::map::Map, h: &crate::island::Hosted, owners: Option<&std::collections::BTreeMap<String, u32>>, now: u64) {
    let (mut placed, mut stocked, mut owned) = (0, 0, 0);
    for st in &h.structures {
        if st.household.is_empty() == owners.is_some() {
            continue;
        }
        if let Some(owners) = owners {
            // `floor::check` refused a household the seed lacks; one that slips past is logged.
            let Some(owner) = owners.get(&st.household).copied() else {
                log::warn!("plan: a {} belongs to household {}, which has nobody in this world; left out", st.kind, st.household);
                continue;
            };
            if living_rules::catalog::is_structure(&st.kind) {
                // Inside its lot (on the house's floor behind its door, or an open lot's ground)
                // as hosting placed it: not moved to the street.
                let exact = st.inside != living_rules::settle::Inside::No;
                put_authored(ctx, map, &st.kind, st.at, exact, owner, &st.contents, st.fuel, now);
                owned += 1;
            }
            continue;
        }
        if st.kind.is_empty() {
            let own = h.lots.iter().position(|l| l.key == st.lot).and_then(|i| ctx.db.lot().id().find(i as u32)).map_or(0, |l| l.structure);
            if own == 0 {
                log::warn!("plan: lot {} has no structure at its door to hold its contents; left out", st.lot);
                continue;
            }
            for (item, q) in &st.contents {
                common::inv_add(ctx, STRUCTURE_BIT | own, item, *q);
            }
            stocked += 1;
        } else if living_rules::catalog::is_structure(&st.kind) {
            put_authored(ctx, map, &st.kind, st.at, false, 0, &st.contents, st.fuel, now);
            placed += 1;
        } else {
            log::warn!("plan: structure of a kind this world does not have, `{}`, left out", st.kind);
        }
    }
    if placed > 0 || stocked > 0 || owned > 0 {
        log::info!("plan structures: {placed} placed, {stocked} lot stores filled, {owned} households' own placed");
    }
}

/// How far "within reach" of a settlement goes for its promised resources.
const SETTLEMENT_REACH: f32 = 24.0;

/// Top up what a settlement's author promised within reach (see `SeedTown::resources`):
/// nearest fitting tiles first, outside the settlement's own streets, a few tiles apart.
fn settlement_resources(ctx: &ReducerContext, map: &living_rules::map::Map, t: &SeedTown, center: (f32, f32), now: u64) {
    let sc = common::scripts(ctx);
    let near = |x: i32, y: i32, k: Terrain| (-1..=1).any(|dy| (-1..=1).any(|dx| map.get(x + dx, y + dy) == k));
    // Where each kind goes and how much a node holds are its traits in the script
    // (`resources()`: `ground`, `by_water`, `max`).
    let ground_of = |kind: &str| -> (Vec<String>, bool) {
        let t = sc.tables();
        (t.words("resources", kind, "ground"), t.flag("resources", kind, "by_water"))
    };
    let fits = |ground: &(Vec<String>, bool), x: i32, y: i32| {
        let g = map.get(x, y);
        ground.0.iter().any(|n| n == g.name()) && (!ground.1 || near(x, y, Terrain::Water))
    };
    let max_of = |kind: &str| resource_max(&sc, kind);
    let (cx, cy) = (center.0 as i32, center.1 as i32);
    for (kind, want) in &t.resources {
        let ground = ground_of(kind);
        let mut spots: Vec<(f32, f32)> = ctx
            .db
            .resource_node()
            .iter()
            .filter(|n| n.kind == *kind)
            .map(|n| (n.x, n.y))
            .collect();
        let mut have = spots.iter().filter(|p| common::dist(**p, center) <= SETTLEMENT_REACH).count() as u32;
        // Rings outward from 5 tiles (the settlement's own streets are left clear).
        'rings: for r in 5..=(SETTLEMENT_REACH as i32 + 16) {
            for dy in -r..=r {
                for dx in -r..=r {
                    if have >= *want {
                        break 'rings;
                    }
                    if dx.abs() != r && dy.abs() != r {
                        continue;
                    }
                    let (x, y) = (cx + dx, cy + dy);
                    let p = (x as f32 + 0.5, y as f32 + 0.5);
                    if !fits(&ground, x, y) || spots.iter().any(|q| common::dist(*q, p) < 2.5) {
                        continue;
                    }
                    common::invalidate_resources(ctx, None);
                    let max = max_of(kind);
                    ctx.db.resource_node().insert(ResourceNode { id: 0, kind: kind.clone(), x: p.0, y: p.1, chunk: chunk_of(p.0, p.1), amount: max, max, regen: sc.regrow_per_min(kind, 0.5) as f32, at_ms: now, pool: 0 });
                    spots.push(p);
                    have += 1;
                }
            }
        }
        if have < *want {
            log::warn!("{}: only {have} of {want} {kind} could be placed within reach", t.name);
        }
    }
}

/// The seed's placed resource nodes (`resource_nodes`), each pool's stock on its first node.
fn place_nodes(ctx: &ReducerContext, nodes: &[SeedNode], now: u64) {
    let sc = common::scripts(ctx);
    let mut pools: std::collections::BTreeMap<&str, u64> = Default::default();
    for n in nodes {
        if !living_rules::catalog::is_resource(&n.kind) {
            log::warn!("seed: resource node of unknown kind `{}` left out", n.kind);
            continue;
        }
        let max = n.max.unwrap_or_else(|| resource_number(&sc, &n.kind, "max", 5.0));
        let regen = n.regrow_per_h.map(|r| (r as f64 * sc.per_minute()) as f32).or(n.regrow).unwrap_or_else(|| sc.regrow_per_min(&n.kind, 0.5) as f32);
        let pool = if n.pool.is_empty() { 0 } else { pools.get(n.pool.as_str()).copied().unwrap_or(0) };
        common::invalidate_resources(ctx, None);
        let row = ctx.db.resource_node().insert(ResourceNode { id: 0, kind: n.kind.clone(), x: n.at[0], y: n.at[1], chunk: chunk_of(n.at[0], n.at[1]), amount: max, max, regen, at_ms: now, pool });
        if !n.pool.is_empty() && pool == 0 {
            pools.insert(&n.pool, row.id);
            let mut head = row;
            head.pool = head.id;
            ctx.db.resource_node().id().update(head);
        }
    }
}

/// A number among a resource kind's traits in the script (`resources()`), or `default`.
fn resource_number(sc: &living_rules::script::Scripts, kind: &str, t: &str, default: f32) -> f32 {
    sc.tables().number("resources", kind, t).map_or(default, |v| v as f32)
}

fn spawn_resources(ctx: &ReducerContext, map: &living_rules::map::Map, now: u64) {
    spawn_resources_in(ctx, map, 0..map.h, now);
}

/// Resources over the whole map, as a world made inline drew them (staged genesis of a land up to
/// `floor::INLINE_MAX_M`): the same scale, draws and caps as [`seed`].
pub fn spawn_resources_whole(ctx: &ReducerContext, map: &living_rules::map::Map, s: &Seed, now: u64) {
    RESOURCE_SCALE.with(|r| *r.borrow_mut() = s.resource_scale.clone());
    let _draws = Creating::start(s.seed, STEP_RESOURCES);
    spawn_resources(ctx, map, now);
}

/// Resources in tile rows `rows` of a staged world: each band gets its share of every kind's
/// cap, and spacing is kept within the band.
pub fn spawn_resources_rows(ctx: &ReducerContext, map: &living_rules::map::Map, s: &Seed, rows: std::ops::Range<u32>, now: u64) {
    RESOURCE_SCALE.with(|r| *r.borrow_mut() = s.resource_scale.clone());
    let _draws = Creating::start(s.seed, STEP_RESOURCES | rows.start as u64);
    spawn_resources_in(ctx, map, rows, now);
}

fn spawn_resources_in(ctx: &ReducerContext, map: &living_rules::map::Map, rows: std::ops::Range<u32>, now: u64) {
    let sc = common::scripts(ctx);
    let near = |x: i32, y: i32, t: Terrain, r: i32| {
        for dy in -r..=r {
            for dx in -r..=r {
                if map.get(x + dx, y + dy) == t {
                    return true;
                }
            }
        }
        false
    };
    // Spacing via a coarse grid (cheap on large maps).
    let mut placed: std::collections::HashMap<(i32, i32), Vec<(f32, f32)>> = std::collections::HashMap::new();
    let place = |ctx: &ReducerContext, kind: &str, x: i32, y: i32, max: f32, spacing: f32, placed: &mut std::collections::HashMap<(i32, i32), Vec<(f32, f32)>>| -> bool {
        let p = (x as f32 + 0.5, y as f32 + 0.5);
        let cell = (x / 8, y / 8);
        for dy in -1..=1 {
            for dx in -1..=1 {
                if let Some(v) = placed.get(&(cell.0 + dx, cell.1 + dy)) {
                    if v.iter().any(|q| common::dist(*q, p) < spacing) {
                        return false;
                    }
                }
            }
        }
        placed.entry(cell).or_default().push(p);
        common::invalidate_resources(ctx, None);
        ctx.db.resource_node().insert(ResourceNode {
            id: 0,
            kind: kind.into(),
            x: p.0,
            y: p.1,
            chunk: chunk_of(p.0, p.1),
            amount: max,
            max,
            regen: sc.regrow_per_min(kind, 0.5) as f32,
            at_ms: now,
            pool: 0,
        });
        true
    };
    let share = rows.len() as f32 / map.h as f32;
    let scale = ((map.w * map.h) as f32 / (96.0 * 96.0)).max(1.0) * share;
    let abundance = |kind: &str| RESOURCE_SCALE.with(|r| r.borrow().get(kind).copied().unwrap_or(1.0));
    let cap = |n: u32| (n as f32 * scale) as u32;
    // Tile indices (`y * w + x`), shuffled with the same draws as before; 4 bytes a tile rather
    // than 8 (a 2048 m land has 4.2M tiles).
    let mut rng_tiles: Vec<u32> = (rows.start * map.w..rows.end * map.w).collect();
    // Shuffled by a generator drawn once from this step's draws (a million draws each through
    // `rng` cost a lookup apiece).
    let mut shuffle = StdRng::seed_from_u64(rng(ctx).next_u64());
    for i in (1..rng_tiles.len()).rev() {
        let j = shuffle.gen_range(0..=i as u32) as usize;
        rng_tiles.swap(i, j);
    }
    let mut counts = std::collections::HashMap::<&str, u32>::new();
    for k in rng_tiles {
        let (x, y) = ((k % map.w) as i32, (k / map.w) as i32);
        let t = map.get(x, y);
        let (kind, max, spacing, cap) = match t {
            Terrain::Forest if near(x, y, Terrain::Grass, 2) => ("tree", 8.0, 2.5, cap(70)),
            Terrain::Forest => ("tree", 8.0, 4.0, cap(90)),
            Terrain::Grass if near(x, y, Terrain::Water, 1) && (x * 7 + y * 3) % 5 == 0 => ("clay_bank", 6.0, 6.0, cap(25)),
            Terrain::Grass if near(x, y, Terrain::Forest, 3) => ("berry_bush", 5.0, 3.0, cap(60)),
            Terrain::Grass if near(x, y, Terrain::Rock, 2) => ("boulder", 6.0, 4.0, cap(25)),
            Terrain::Sand if near(x, y, Terrain::Water, 1) => {
                if counts.get("fishing_spot").copied().unwrap_or(0) < cap(20) && (x + y) % 3 == 0 {
                    ("fishing_spot", 5.0, 5.0, cap(20))
                } else {
                    ("reeds", 4.0, 3.5, cap(30))
                }
            }
            Terrain::Dirt => ("boulder", 6.0, 5.0, cap(25)),
            _ => continue,
        };
        let cap = (cap as f32 * abundance(kind)) as u32;
        let n = counts.entry(kind).or_insert(0);
        if *n >= cap {
            continue;
        }
        if place(ctx, kind, x, y, max, spacing, &mut placed) {
            *n += 1;
        }
    }
    // Sparse berry bushes in open grassland too.
    for _ in 0..(cap(25) as f32 * abundance("berry_bush")) as u32 {
        let x = rng(ctx).gen_range(4..map.w as i32 - 4);
        let y = rng(ctx).gen_range((rows.start as i32).max(4)..(rows.end as i32).min(map.h as i32 - 4).max((rows.start as i32).max(4) + 1));
        if map.get(x, y) == Terrain::Grass {
            place(ctx, "berry_bush", x, y, 5.0, 3.0, &mut placed);
        }
    }
}

// ---- realm: towns and bands --------------------------------------------------------

const SYLLABLES: [&str; 40] = [
    "ba", "ren", "ta", "li", "mo", "sa", "ve", "no", "ka", "del", "wen", "ro", "tha", "mi", "gar", "lo", "fe", "nia", "bor", "ya",
    "cor", "el", "sun", "da", "vik", "ma", "tor", "ise", "han", "ru", "pe", "ly", "os", "bri", "ga", "ne", "tu", "ari", "kel", "zo",
];

/// A pronounceable, unused name (deterministic from the reducer RNG).
fn fresh_name(ctx: &ReducerContext) -> String {
    let used: std::collections::HashSet<String> = ctx.db.character().kind().filter("person").map(|c| c.name).collect();
    loop {
        let n = rng(ctx).gen_range(2u32..=3);
        let mut name = String::new();
        for _ in 0..n {
            name.push_str(SYLLABLES[rng(ctx).gen_range(0..SYLLABLES.len() as u32) as usize]);
        }
        let mut c = name.chars();
        let name = c.next().map(|f| f.to_ascii_uppercase().to_string() + c.as_str()).unwrap_or_default();
        if name.len() >= 3 && name.len() <= 9 && !used.contains(&name) {
            return name;
        }
    }
}

/// Know-how that goes with a history in an occupation (plus fire for everyone in a town): the
/// script's `occupation_knows` law.
fn occupation_know_how(ctx: &ReducerContext, occ: &str) -> Vec<String> {
    common::scripts(ctx).words_of("occupation_knows", occ)
}

/// A place a family would choose to live: grass with the most berry bushes within 10
/// tiles, fish within 14, not on top of another family, nearer the middle on ties.
fn homestead(ctx: &ReducerContext, map: &living_rules::map::Map, taken: &[(f32, f32)]) -> (f32, f32) {
    let food: Vec<(String, f32, f32)> = ctx.db.resource_node().iter().filter(|r| r.kind == "berry_bush" || r.kind == "fishing_spot").map(|r| (r.kind, r.x, r.y)).collect();
    let (cx, cy) = (map.w as f32 / 2.0, map.h as f32 / 2.0);
    let mut best = ((cx, cy), f32::MIN);
    for y in (6..map.h as i32 - 6).step_by(2) {
        for x in (6..map.w as i32 - 6).step_by(2) {
            if map.get(x, y) != Terrain::Grass {
                continue;
            }
            let p = (x as f32 + 0.5, y as f32 + 0.5);
            if taken.iter().any(|q| (q.0 - p.0).d_hypot(q.1 - p.1) < 24.0) {
                continue;
            }
            let d = |r: &(String, f32, f32)| (r.1 - p.0).d_hypot(r.2 - p.1);
            let berries = food.iter().filter(|r| r.0 == "berry_bush" && d(r) < 10.0).count() as f32;
            let fish = food.iter().any(|r| r.0 == "fishing_spot" && d(r) < 14.0);
            let score = berries.min(6.0) + if fish { 3.0 } else { 0.0 } - (p.0 - cx).d_hypot(p.1 - cy) / 40.0;
            if score > best.1 {
                best = (p, score);
            }
        }
    }
    best.0
}

fn walkable_near(map: &living_rules::map::Map, at: (f32, f32)) -> (f32, f32) {
    map.nearest_walkable(at.0, at.1).unwrap_or(at)
}

/// A household's house: the unowned house already standing at its door (a land world's lots),
/// or a new one.
fn house(ctx: &ReducerContext, map: &living_rules::map::Map, home: (f32, f32), owner: u32, now: u64) -> u64 {
    house_at(ctx, map, home, owner, now, false)
}

/// A household's house at `home`: the unowned house standing there, else a new one. With
/// `any_kind` (a household the seed binds to a planned lot, docs/AUTHORED_PLANS.md), the
/// unowned building standing at that lot's door is its home whatever its kind: a family living
/// over its inn or in its hall owns that building, with no second house beside it.
fn house_at(ctx: &ReducerContext, map: &living_rules::map::Map, home: (f32, f32), owner: u32, now: u64, any_kind: bool) -> u64 {
    let at = walkable_near(map, home);
    let here: Vec<Structure> = ctx.db.structure().chunk().filter(chunk_of(at.0, at.1)).filter(|s| (any_kind || s.kind == "house") && s.owner == 0 && common::dist((s.x, s.y), at) < 0.75).collect();
    // Other things may stand at a lot's door (a plan's hearth or lamp, docs/AUTHORED_PLANS.md):
    // the building is the structure a lot row names; only then anything else standing there.
    // Once per household at creation, over the lot rows.
    let building = |s: &&Structure| ctx.db.lot().iter().any(|l| l.structure == s.id);
    let standing = here.iter().find(building).or_else(|| here.iter().find(|s| s.kind == "house")).or_else(|| here.first()).cloned();
    match standing {
        Some(mut s) => {
            let id = s.id;
            s.owner = owner;
            common::invalidate_structures(ctx);
            ctx.db.structure().id().update(s);
            id
        }
        None => put(ctx, map, "house", home, owner, now),
    }
}

fn put(ctx: &ReducerContext, map: &living_rules::map::Map, kind: &str, at: (f32, f32), owner: u32, now: u64) -> u64 {
    let at = walkable_near(map, at);
    common::invalidate_structures(ctx);
    ctx.db.structure().insert(Structure { id: 0, kind: kind.into(), x: at.0, y: at.1, chunk: chunk_of(at.0, at.1), owner, built_ms: now, lit_until_ms: 0 }).id
}

/// A settlement's named buildings: each on free walkable ground 5-12 tiles from the center,
/// a few tiles from anything else, with a sign giving its name; then every resident's
/// background lists them as places (their minds turn those into remembered places).
fn buildings(ctx: &ReducerContext, map: &living_rules::map::Map, t: &SeedTown, layout: &living_rules::city::Layout, residents: &[u32], authored: &[(String, u32)], now: u64) {
    if t.buildings.is_empty() {
        return;
    }
    let center = layout.center;
    let mut taken: Vec<(f32, f32)> = ctx.db.structure().iter().filter(|s| common::dist((s.x, s.y), center) < 16.0).map(|s| (s.x, s.y)).collect();
    let mut places = Vec::new();
    for (i, b) in t.buildings.iter().enumerate() {
        // A named building that is a planned lot stands at that lot's door.
        let at_lot = (!b.lot.is_empty()).then(|| layout.lots.iter().find(|(k, _)| *k == b.lot).map(|l| l.1)).flatten();
        if !b.lot.is_empty() && at_lot.is_none() {
            log::warn!("{}: {} names lot {:?}, which the settlement does not have; placed near the centre", t.name, b.name, b.lot);
        }
        if let Some(at) = at_lot {
            let owner = authored.iter().find(|(n, _)| *n == b.owner).map(|(_, id)| *id).unwrap_or(0);
            // The lot's own structure stands at its door already when it is of this kind.
            let existing = ctx.db.structure().chunk().filter(chunk_of(at.0, at.1)).find(|s| s.kind == b.kind && common::dist((s.x, s.y), at) < 0.6);
            match existing {
                Some(mut st) if owner != 0 => {
                    common::invalidate_structures(ctx);
                    st.owner = owner;
                    ctx.db.structure().id().update(st);
                }
                Some(_) => {}
                None => {
                    put(ctx, map, &b.kind, at, owner, now);
                }
            }
            let sign_at = (at.0 + 1.5, at.1);
            let sid = put(ctx, map, "sign", sign_at, owner, now);
            let text = if b.about.is_empty() { b.name.clone() } else { format!("{}. {}", b.name, b.about) };
            let author = if owner != 0 { b.owner.clone() } else { format!("the people of {}", t.name) };
            ctx.db.artifact().insert(Artifact { id: 0, kind: "sign".into(), holder: STRUCTURE_BIT | sid, author: owner, author_name: author, written_ms: 0, topic: b.name.clone(), text });
            taken.extend([at, sign_at]);
            places.push(serde_json::json!({"name": b.name, "at": [at.0.round(), at.1.round()], "kind": b.kind}));
            continue;
        }
        let spot = (5..=12)
            .flat_map(|r| (0..16).map(move |k| (r as f32, (k as f32 + i as f32 * 0.37) * std::f32::consts::TAU / 16.0)))
            .map(|(r, a)| ((center.0 + r * a.d_cos()).floor() + 0.5, (center.1 + r * a.d_sin()).floor() + 0.5))
            .find(|p| map.walkable(p.0 as i32, p.1 as i32) && map.walkable(p.0 as i32 + 1, p.1 as i32) && taken.iter().all(|q| common::dist(*q, *p) >= 3.0));
        let Some(at) = spot else {
            log::warn!("{}: no room for {}", t.name, b.name);
            continue;
        };
        let owner = authored.iter().find(|(n, _)| *n == b.owner).map(|(_, id)| *id).unwrap_or(0);
        put(ctx, map, &b.kind, at, owner, now);
        let sign_at = (at.0 + 1.5, at.1);
        let sid = put(ctx, map, "sign", sign_at, owner, now);
        let text = if b.about.is_empty() { b.name.clone() } else { format!("{}. {}", b.name, b.about) };
        let author = if owner != 0 { b.owner.clone() } else { format!("the people of {}", t.name) };
        ctx.db.artifact().insert(Artifact { id: 0, kind: "sign".into(), holder: STRUCTURE_BIT | sid, author: owner, author_name: author, written_ms: 0, topic: b.name.clone(), text });
        taken.extend([at, sign_at]);
        places.push(serde_json::json!({"name": b.name, "at": [at.0.round(), at.1.round()], "kind": b.kind}));
    }
    for id in residents {
        let Some(mut bg) = ctx.db.background().id().find(*id) else { continue };
        let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&bg.text) else { continue };
        v["places"] = serde_json::Value::Array(places.clone());
        bg.text = v.to_string();
        ctx.db.background().id().update(bg);
    }
}

/// An established settlement laid out by `living_rules::city`: a hearth, stores and a sign on
/// the market square, a house per household along the streets, gates in the wall kept by the
/// settlement's community, planted fields outside; residents with histories.
/// Returns the authored residents by name (none for a town drawn from `occupations`).
fn town(ctx: &ReducerContext, map: &living_rules::map::Map, t: &SeedTown, layout: &living_rules::city::Layout, households: &mut std::collections::BTreeMap<String, u32>, now: u64) -> Vec<(String, u32)> {
    let center = layout.center;
    let c = ctx.db.community().insert(Community { id: 0, name: t.name.clone(), founder: 0, founded_ms: 0, home_x: center.0, home_y: center.1 });
    put(ctx, map, "campfire", layout.market[0], 0, now);
    for &(gx, gy) in &layout.gates {
        let p = (gx as f32 + 0.5, gy as f32 + 0.5);
        common::invalidate_structures(ctx);
        let sid = ctx.db.structure().insert(Structure { id: 0, kind: "gate".into(), x: p.0, y: p.1, chunk: chunk_of(p.0, p.1), owner: 0, built_ms: 0, lit_until_ms: 0 }).id;
        ctx.db.gate().insert(Gate { id: sid, x: gx, y: gy, open: true, community: c.id, changed_ms: now, changed_by: 0 });
    }
    let (ids, authored): (Vec<u32>, Vec<(String, u32)>) = if t.residents.is_empty() {
        (drawn_households(ctx, map, t, layout, now), Vec::new())
    } else {
        let a = authored_households(ctx, map, t, layout, households, now);
        (a.iter().map(|a| a.1).collect(), a)
    };
    // Stores on the market square.
    let stores = if t.walled { 2 } else { 1 };
    for k in 0..stores {
        let at = layout.market.get(2 + k).copied().unwrap_or(center);
        let sid = put(ctx, map, "storage", at, ids.get(k).copied().unwrap_or(0), now);
        for (item, q) in &t.stores {
            common::inv_add(ctx, STRUCTURE_BIT | sid, item, (*q).div_ceil(stores as u32));
        }
    }
    let sc = common::scripts(ctx);
    for p in &layout.fields {
        common::invalidate_resources(ctx, None);
        ctx.db.resource_node().insert(ResourceNode {
            id: 0,
            kind: "berry_bush".into(),
            x: p.0,
            y: p.1,
            chunk: chunk_of(p.0, p.1),
            amount: sc.num_of("planted_max", "berry_bush", 5.0) as f32,
            max: sc.num_of("planted_max", "berry_bush", 5.0) as f32,
            regen: sc.regrow_per_min("berry_bush", 1.0) as f32,
            at_ms: now,
            pool: 0,
        });
    }
    if !t.ledger.is_empty() {
        let at = layout.market.get(1).copied().unwrap_or(center);
        let sid = put(ctx, map, "sign", at, 0, now);
        ctx.db.artifact().insert(Artifact { id: 0, kind: "sign".into(), holder: STRUCTURE_BIT | sid, author: 0, author_name: format!("the elders of {}", t.name), written_ms: 0, topic: String::new(), text: t.ledger.clone() });
    }
    buildings(ctx, map, t, layout, &ids, &authored, now);
    if let Some(mut com) = ctx.db.community().id().find(c.id) {
        com.founder = ids.first().copied().unwrap_or(0);
        ctx.db.community().id().update(com);
    }
    for id in &ids {
        ctx.db.membership().insert(Membership { id: 0, community: c.id, member: *id, since_ms: now });
        crate::perception::knowledge_changed(ctx, None);
    }
    let what = if t.walled { format!("{} stands walled at ({:.0}, {:.0}) with {} people and {} gates", t.name, center.0, center.1, ids.len(), layout.gates.len()) } else { format!("the village of {} lies at ({:.0}, {:.0}) with {} people", t.name, center.0, center.1, ids.len()) };
    common::chronicle(ctx, now, "arrival", 0, 0, center, what);
    authored
}

/// Residents drawn from the town's `occupations`, grouped into households of 2-4 with
/// generated names; returns their ids.
fn drawn_households(ctx: &ReducerContext, map: &living_rules::map::Map, t: &SeedTown, layout: &living_rules::city::Layout, now: u64) -> Vec<u32> {
    let (admin, minded) = common::mind_controller(ctx);
    let center = layout.center;
    let mut roles: Vec<String> = t.occupations.iter().flat_map(|(o, n)| std::iter::repeat(o.clone()).take(*n as usize)).collect();
    for i in (1..roles.len()).rev() {
        let j = rng(ctx).gen_range(0..=i as u32) as usize;
        roles.swap(i, j);
    }
    let mut households: Vec<Vec<String>> = Vec::new();
    while !roles.is_empty() {
        let n = (rng(ctx).gen_range(2u32..=4) as usize).min(roles.len());
        households.push(roles.drain(..n).collect());
    }
    let mut ids = Vec::new();
    for (h, members) in households.iter().enumerate() {
        let home = layout.houses.get(h % layout.houses.len().max(1)).copied().unwrap_or(center);
        let names: Vec<String> = members.iter().map(|_| fresh_name(ctx)).collect();
        let mut household_ids = Vec::new();
        let (life, pace) = (common::life_of(ctx, "person"), common::pace(&common::world(ctx)));
        for (k, occ) in members.iter().enumerate() {
            let at = (home.0 + (k as f32 - 1.0) * 0.5, home.1 + 0.6);
            // Working adults of all ages; sometimes a grandparent who still keeps a trade.
            let f = if k >= 2 && rng(ctx).gen_range(0.0f32..1.0) < 0.4 { rng(ctx).gen_range(0.76f32..0.9) } else { rng(ctx).gen_range(0.18f32..0.6) };
            let id = spawn_with(ctx, &names[k], "person", admin, minded, walkable_near(map, at), now, life.age_at(f, pace), (0, 0));
            common::inv_add(ctx, id as u64, "berries", 4);
            common::learn(ctx, id, "fire", "seed", now);
            for tech in occupation_know_how(ctx, occ) {
                common::learn(ctx, id, &tech, "seed", now);
            }
            give_repertoire(ctx, id, occ, now);
            if let Some(mut ch) = ctx.db.character().id().find(id) {
                ch.home_x = home.0;
                ch.home_y = home.1;
                ctx.db.character().id().update(ch);
            }
            household_ids.push((id, occ.clone()));
        }
        // Children of the household's first two adults: often a child, sometimes a baby.
        if household_ids.len() >= 2 {
            let (pa, pb) = (household_ids[0].0, household_ids[1].0);
            let mut young = Vec::new();
            if rng(ctx).gen_range(0.0f32..1.0) < 0.55 {
                young.push(rng(ctx).gen_range(life.infant * 1.5..life.child * 0.9));
            }
            if rng(ctx).gen_range(0.0f32..1.0) < 0.2 {
                young.push(rng(ctx).gen_range(0.0..life.infant * 0.7));
            }
            for f in young {
                let name = fresh_name(ctx);
                let at = walkable_near(map, (home.0 + 0.4, home.1 + 0.9));
                let id = spawn_with(ctx, &name, "person", admin, minded, at, now, life.age_at(f, pace), (pa, pb));
                if let Some(mut ch) = ctx.db.character().id().find(id) {
                    ch.home_x = home.0;
                    ch.home_y = home.1;
                    ctx.db.character().id().update(ch);
                }
                if ctx.db.character().id().find(id).map_or(false, |c| c.stage >= 1) {
                    give_repertoire(ctx, id, "child", now);
                }
                household_ids.push((id, "child".into()));
            }
        }
        if h < layout.houses.len() {
            house(ctx, map, home, household_ids[0].0, now);
        }
        for (id, occ) in &household_ids {
            let kin: Vec<serde_json::Value> = household_ids.iter().filter(|(o, _)| o != id).map(|(o, oc)| serde_json::json!({"id": o, "name": common::name_of(ctx, *o), "occupation": oc})).collect();
            let text = serde_json::json!({
                "origin": if t.walled { "town" } else { "village" },
                "town": t.name,
                "town_character": t.character,
                "walled": t.walled,
                "occupation": occ,
                "household": kin,
                "home": [home.0.round(), home.1.round()],
                "town_center": [center.0.round(), center.1.round()],
            });
            ctx.db.background().insert(Background { id: *id, text: text.to_string() });
            ids.push(*id);
        }
    }
    ids
}

/// A settlement's authored residents, household by household (parents before their
/// children), each with the age, know-how, habits and belongings the seed gives them and a
/// background row; their sheets and any parents in later settlements are resolved once every
/// settlement has its people (`settle_authored`).
/// Each household's owner (its first member born, who owns its house) goes into `households` by
/// its key, for what a plan gives the household (`owner: "household:<key>"`).
fn authored_households(ctx: &ReducerContext, map: &living_rules::map::Map, t: &SeedTown, layout: &living_rules::city::Layout, households: &mut std::collections::BTreeMap<String, u32>, now: u64) -> Vec<(String, u32)> {
    let (admin, minded) = common::mind_controller(ctx);
    let center = layout.center;
    let (life, pace) = (common::life_of(ctx, "person"), common::pace(&common::world(ctx)));
    let keys = household_keys(&t.residents);
    // Households the seed binds to a planned lot live at its door (`homes`); the others take
    // the remaining houses in order, nearest the square first. Without `homes`, household h
    // takes house h as before. (home, whether it is a house to claim)
    let lot_door = |id: &str| layout.lots.iter().find(|(k, _)| k == id).map(|l| l.1);
    for (hh, lot) in &t.homes {
        if lot_door(lot).is_none() {
            log::warn!("{}: homes names lot {lot:?} for {hh}, which the settlement does not have; {hh} takes a free house", t.name);
        }
    }
    let bound: Vec<Option<(f32, f32)>> = keys.iter().map(|k| t.homes.get(*k).and_then(|lot| lot_door(lot))).collect();
    let free: Vec<(f32, f32)> = layout.houses.iter().filter(|h| !bound.iter().flatten().any(|b| common::dist(*b, **h) < 0.5)).copied().collect();
    let mut unbound = 0;
    let homes: Vec<((f32, f32), bool)> = bound
        .iter()
        .map(|b| match b {
            Some(p) => (*p, true),
            None => {
                let i = unbound;
                unbound += 1;
                (free.get(i % free.len().max(1)).copied().unwrap_or(center), i < free.len())
            }
        })
        .collect();
    let home_of = |h: usize| homes.get(h).map_or(center, |x| x.0);
    // (resident index, id, occupation as lived)
    let mut spawned: Vec<(usize, u32, String)> = Vec::new();
    for i in birth_order(&t.residents) {
        let r = &t.residents[i];
        let h = keys.iter().position(|k| *k == household_of(r)).unwrap_or(0);
        let home = home_of(h);
        let k = spawned.iter().filter(|(j, ..)| household_of(&t.residents[*j]) == household_of(r)).count();
        let at = walkable_near(map, (home.0 + (k as f32 - 1.0) * 0.5, home.1 + 0.6));
        let parents: Vec<u32> = r
            .parents
            .iter()
            .take(2)
            .filter_map(|n| spawned.iter().find(|(j, ..)| &t.residents[*j].name == n).map(|s| s.1).or_else(|| ctx.db.character().kind().filter("person").find(|c| c.alive && &c.name == n).map(|c| c.id)))
            .collect();
        if r.age >= life.years * life.old_age {
            log::warn!("{}: {} years is past the first deaths of old age; seeded just short of them", r.name, r.age);
        }
        let id = spawn_sexed(ctx, &r.name, "person", admin, minded, at, now, life.seeded_age(r.age, pace), (parents.first().copied().unwrap_or(0), parents.get(1).copied().unwrap_or(0)), living_rules::sex::Sex::parse(&r.sex));
        if !r.look.is_empty() {
            crate::look::assign(ctx, id, Some(&r.look), now);
        }
        author_temperament(ctx, id, &r.sheet);
        let stage = ctx.db.character().id().find(id).map(|c| c.stage).unwrap_or(2);
        // The young live a child's day whatever the sheet calls them.
        let occ = if stage <= 1 {
            "child".to_string()
        } else if r.occupation.is_empty() || r.occupation == "child" {
            "forager".to_string()
        } else {
            r.occupation.clone()
        };
        for (item, q) in &r.inventory {
            common::inv_add(ctx, id as u64, item, *q);
        }
        if !r.knows.is_empty() {
            for tech in &r.knows {
                common::learn(ctx, id, tech, "seed", now);
            }
        } else if stage >= 2 {
            common::learn(ctx, id, "fire", "seed", now);
            for tech in occupation_know_how(ctx, &occ) {
                common::learn(ctx, id, &tech, "seed", now);
            }
        }
        if stage >= 1 {
            give_repertoire(ctx, id, &occ, now);
        }
        if let Some(mut ch) = ctx.db.character().id().find(id) {
            ch.home_x = home.0;
            ch.home_y = home.1;
            ctx.db.character().id().update(ch);
        }
        spawned.push((i, id, occ));
    }
    for (h, key) in keys.iter().enumerate() {
        let owner = spawned.iter().find(|(j, ..)| household_of(&t.residents[*j]) == *key).map(|s| s.1).unwrap_or(0);
        if owner != 0 {
            households.entry(key.to_string()).or_insert(owner);
        }
        if homes.get(h).is_some_and(|x| x.1) {
            house_at(ctx, map, home_of(h), owner, now, bound.get(h).is_some_and(|b| b.is_some()));
        }
    }
    for (i, id, occ) in &spawned {
        let key = household_of(&t.residents[*i]);
        let home = home_of(keys.iter().position(|k| *k == key).unwrap_or(0));
        let kin: Vec<serde_json::Value> = spawned
            .iter()
            .filter(|(j, o, _)| o != id && household_of(&t.residents[*j]) == key)
            .map(|(_, o, oc)| serde_json::json!({"id": o, "name": common::name_of(ctx, *o), "occupation": oc}))
            .collect();
        let text = serde_json::json!({
            "origin": if t.walled { "town" } else { "village" },
            "town": t.name,
            "town_character": t.character,
            "walled": t.walled,
            "occupation": occ,
            "household": kin,
            "home": [home.0.round(), home.1.round()],
            "town_center": [center.0.round(), center.1.round()],
        });
        ctx.db.background().insert(Background { id: *id, text: text.to_string() });
    }
    // In the order written (the first is the settlement's founder).
    let mut out: Vec<(String, u32)> = spawned.iter().map(|(i, id, _)| (t.residents[*i].name.clone(), *id)).collect();
    out.sort_by_key(|(n, _)| t.residents.iter().position(|r| &r.name == n));
    out
}

/// Once every settlement has its people: authored parents who live elsewhere are linked (a
/// child whose parents were both born later takes its genes from them now), and each
/// authored sheet goes into its person's background with the people it names resolved.
fn settle_authored(ctx: &ReducerContext, s: &Seed, authored: &[(String, u32)], now: u64) {
    if authored.is_empty() {
        return;
    }
    let lookup = |n: &str| authored.iter().find(|(a, _)| a == n).map(|a| a.1).or_else(|| ctx.db.character().kind().filter("person").find(|c| c.alive && c.name == n).map(|c| c.id));
    let mut seen: Vec<&str> = Vec::new();
    for r in s.towns.iter().chain(s.villages.iter()).flat_map(|t| t.residents.iter()) {
        let Some(id) = authored.iter().find(|(a, _)| *a == r.name).map(|a| a.1) else { continue };
        if seen.contains(&r.name.as_str()) {
            log::warn!("seed: more than one resident is called {}; the first is meant wherever the name appears", r.name);
            continue;
        }
        seen.push(&r.name);
        let parents: Vec<u32> = r
            .parents
            .iter()
            .take(2)
            .filter_map(|n| {
                let p = lookup(n).filter(|p| *p != id);
                if p.is_none() {
                    log::warn!("{}: parent {n} is not in the world", r.name);
                }
                p
            })
            .collect();
        let want = (parents.first().copied().unwrap_or(0), parents.get(1).copied().unwrap_or(0));
        if let Some(mut ch) = ctx.db.character().id().find(id) {
            if (ch.parent_a, ch.parent_b) != want {
                let late = want.0 != 0 && want.1 != 0 && (ch.parent_a == 0 || ch.parent_b == 0);
                (ch.parent_a, ch.parent_b) = want;
                ctx.db.character().id().update(ch);
                crate::perception::answers_changed();
                if late {
                    let mut u = || rng(ctx).gen::<f32>();
                    let genes = living_rules::genes::inherit(&common::genes_of(ctx, want.0), &common::genes_of(ctx, want.1), &mut u);
                    if let Some(mut g) = ctx.db.genome().id().find(id) {
                        g.genes = serde_json::to_string(&genes).unwrap_or_default();
                        ctx.db.genome().id().update(g);
                        common::forget_cached(id);
                    }
                    if let Some(mut v) = ctx.db.vitals().id().find(id) {
                        v.max_hp = common::scripts(ctx).num_of("max_hp", "person", 100.0) as f32 * living_rules::genes::gene(&genes, "vitality");
                        v.hp = v.max_hp;
                        ctx.db.vitals().id().update(v);
                    }
                    author_temperament(ctx, id, &r.sheet);
                }
            }
        }
        if let Some(given) = &r.rhythm {
            let row = given_rhythm(
                ctx.db.rhythm().id().find(id).unwrap_or_else(|| {
                    let w = common::world(ctx);
                    drawn_rhythm(id, living_rules::day_of(now, w.epoch_ms, w.day_ms) as u32)
                }),
                given,
            );
            if ctx.db.rhythm().id().find(id).is_some() {
                ctx.db.rhythm().id().update(row);
            } else {
                ctx.db.rhythm().insert(row);
            }
        }
        if r.sheet.is_null() {
            continue;
        }
        if r.sheet["narrative"].as_str().map_or(true, |n| n.trim().is_empty()) {
            log::warn!("{}: sheet has no narrative; their mind will make their identity from the background instead", r.name);
        }
        let (sheet, dropped) = resolve_sheet(&r.sheet, &lookup);
        for d in dropped {
            log::warn!("{}: sheet {d} names no one in the world; left out", r.name);
        }
        // How they feel about the people they know is a fact of the world from the start, for
        // instinct and mind alike: the `relation` rows graphs read (`friend`, `enemy`, a label)
        // and that a mind's projection later replaces (docs/SEEDED_LIVES.md). A feeling is not
        // knowing a name, so an authored relation is also an introduction (`acquaintance`)
        // unless the author says this person would not know the other by name
        // (`knows_name: false`); one's own community is known by name already.
        let community = |p: u32| ctx.db.membership().member().find(p).map(|m| m.community);
        for rel in sheet["relations"].as_array().into_iter().flatten() {
            let Some(other) = rel["id"].as_u64().map(|o| o as u32).filter(|o| *o != id) else { continue };
            if rel["knows_name"].as_bool() != Some(false) && (community(id).is_none() || community(id) != community(other)) {
                crate::perception::introduce(ctx, id, other, now);
            }
            if ctx.db.relation().by_pair().filter((id, other)).next().is_some() {
                continue;
            }
            let num = |k: &str| rel[k].as_f64().unwrap_or(0.0).clamp(-100.0, 100.0) as f32;
            ctx.db.relation().insert(Relation {
                id: 0,
                actor: id,
                other,
                trust: num("trust"),
                affinity: num("affinity"),
                label: rel["label"].as_str().unwrap_or_default().chars().take(32).collect(),
                note: rel["note"].as_str().unwrap_or_default().chars().take(240).collect(),
                updated_ms: now,
            });
        }
        if let Some(mut bg) = ctx.db.background().id().find(id) {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&bg.text) else { continue };
            v["sheet"] = sheet;
            bg.text = v.to_string();
            ctx.db.background().id().update(bg);
        }
    }
}

/// A band of survivors with almost nothing: no structures, a little food, little know-how.
fn band(ctx: &ReducerContext, map: &living_rules::map::Map, b: &SeedBand, site: (f32, f32), now: u64) {
    let (admin, minded) = common::mind_controller(ctx);
    let at = walkable_near(map, site);
    let (life, pace) = (common::life_of(ctx, "person"), common::pace(&common::world(ctx)));
    let mut ids = Vec::new();
    if !b.family.is_empty() {
        // A family of all ages; the young are children of the first two adults.
        let mut adults: Vec<u32> = Vec::new();
        for (k, m) in b.family.iter().enumerate() {
            let p = walkable_near(map, (at.0 + (k % 4) as f32 * 0.8, at.1 + (k / 4) as f32 * 0.8));
            let f = match m.stage.as_str() {
                "elder" => rng(ctx).gen_range(life.elder + 0.01..life.old_age),
                "child" => rng(ctx).gen_range(life.infant * 1.5..life.child * 0.9),
                "infant" => rng(ctx).gen_range(0.0..life.infant * 0.6),
                _ => rng(ctx).gen_range(life.child + 0.02..0.55),
            };
            let young = matches!(m.stage.as_str(), "child" | "infant");
            let parents = if young && adults.len() >= 2 { (adults[0], adults[1]) } else { (0, 0) };
            let id = spawn_sexed(ctx, &fresh_name(ctx), "person", admin, minded, p, now, life.age_at(f, pace), parents, living_rules::sex::Sex::parse(&m.sex));
            common::inv_add(ctx, id as u64, "berries", if young { 1 } else { 3 });
            // A hunter carries a spear.
            if m.occupation == "hunter" && !young {
                common::inv_add(ctx, id as u64, "spear", 1);
            }
            if !young {
                // Parents of the young are the family's (non-elder) adults.
                if m.stage != "elder" {
                    adults.push(id);
                }
                for tech in b.knows.iter().chain(m.knows.iter()) {
                    common::learn(ctx, id, tech, "seed", now);
                }
            }
            let stage = ctx.db.character().id().find(id).map(|c| c.stage).unwrap_or(2);
            if stage >= 1 {
                let occ = if stage == 1 { "child".to_string() } else if m.occupation.is_empty() { "forager".to_string() } else { m.occupation.clone() };
                give_repertoire(ctx, id, &occ, now);
            }
            ids.push(id);
        }
        // Who is whose partner, child or parent is part of the family's history.
        // The grown (non-elder) adults pair off in order: the first couple are the parents.
        let couples: Vec<(u32, u32)> = adults.chunks(2).filter(|c| c.len() == 2).map(|c| (c[0], c[1])).collect();
        for &x in &ids {
            for &y in &ids {
                if x == y {
                    continue;
                }
                let child_of = |c: u32, p: u32| ctx.db.character().id().find(c).map_or(false, |c| c.parent_a == p || c.parent_b == p);
                let label = if couples.iter().any(|&(a, b)| (x, y) == (a, b) || (y, x) == (a, b)) {
                    "partner"
                } else if child_of(y, x) {
                    "child"
                } else if child_of(x, y) {
                    "parent"
                } else {
                    "family"
                };
                ctx.db.relation().insert(Relation { id: 0, actor: x, other: y, trust: 80.0, affinity: 80.0, label: label.into(), note: "family history".into(), updated_ms: now });
            }
        }
    } else {
        let names: Vec<String> = (0..b.size).map(|_| fresh_name(ctx)).collect();
        for (k, name) in names.iter().enumerate() {
            let p = walkable_near(map, (at.0 + k as f32 * 0.8, at.1 + (k % 2) as f32));
            let id = if b.size >= 4 && k as u32 == b.size - 1 && ids.len() >= 2 {
                // Larger bands carry a child of the first two.
                spawn_with(ctx, name, "person", admin, minded, p, now, life.age_at(rng(ctx).gen_range(life.infant * 2.0..life.child * 0.8), pace), (ids[0], ids[1]))
            } else {
                spawn_with(ctx, name, "person", admin, minded, p, now, life.age_at(rng(ctx).gen_range(0.18f32..0.7), pace), (0, 0))
            };
            common::inv_add(ctx, id as u64, "berries", 3);
            let stage = ctx.db.character().id().find(id).map(|c| c.stage).unwrap_or(2);
            if stage >= 1 {
                give_repertoire(ctx, id, if stage == 1 { "child" } else { "forager" }, now);
            }
            if k == 0 {
                for tech in &b.knows {
                    common::learn(ctx, id, tech, "seed", now);
                }
            }
            ids.push(id);
        }
    }
    for id in &ids {
        let kin: Vec<serde_json::Value> = ids
            .iter()
            .filter(|o| *o != id)
            .map(|o| {
                let tie = ctx.db.relation().by_pair().filter((*id, *o)).next().map(|r| r.label).unwrap_or_default();
                serde_json::json!({"id": o, "name": common::name_of(ctx, *o), "tie": tie})
            })
            .collect();
        let text = serde_json::json!({"origin": "band", "band": b.name, "history": b.history, "companions": kin, "camp": [at.0.round(), at.1.round()]});
        ctx.db.background().insert(Background { id: *id, text: text.to_string() });
    }
    let owner = ids.first().copied().unwrap_or(0);
    for (k, kind) in b.camp.iter().enumerate() {
        put(ctx, map, kind, (at.0 + 1.5 + k as f32 * 1.5, at.1 - 1.0), owner, now);
    }
    let what = if b.camp.is_empty() { "came to the wilds" } else { "live" };
    common::chronicle(ctx, now, "arrival", 0, 0, at, format!("{} ({} people) {what} at ({:.0}, {:.0})", b.name, ids.len(), at.0, at.1));
}

#[cfg(test)]
mod tests {
    use super::*;

    const AUTHORED: &str = include_str!("../../seeds/authored-test.json");

    /// seed-once: the instincts and the newcomer's kit are parsed once per instance and give what
    /// a fresh parse gives; setting the active seed drops the kit parsed from the one before.
    #[test]
    fn parsed_once_is_what_a_fresh_parse_gives() {
        let fresh: serde_json::Value = serde_json::from_str(INSTINCTS).unwrap();
        assert_eq!(*instincts(), fresh);
        assert!(std::rc::Rc::ptr_eq(&instincts(), &instincts()));
        set_active(AUTHORED);
        let want = serde_json::from_str::<Seed>(AUTHORED).ok().map(|s| s.newcomer);
        assert_eq!(*newcomer(), want);
        assert!(std::rc::Rc::ptr_eq(&newcomer(), &newcomer()));
        let mut other: serde_json::Value = serde_json::from_str(AUTHORED).unwrap();
        other["newcomer"] = serde_json::json!({"items": {"berries": 7}, "knows": []});
        set_active(&other.to_string());
        assert_eq!(newcomer().as_ref().as_ref().map(|n| n.items.get("berries").copied()), Some(Some(7)));
        set_active("not a seed");
        assert_eq!(*newcomer(), None);
    }

    /// The rule `common::day_phase` used before rhythms could rise after noon (lives-2): hours
    /// pivoted at noon.
    fn noon_pivot(r: &Rhythm, hour: f32) -> (bool, bool) {
        let h = if hour < 12.0 { hour + 24.0 } else { hour };
        (h >= r.bed_h && h < r.rise_h + 24.0, h >= r.bed_h - r.evening_h && h < r.bed_h)
    }

    /// Every drawn rhythm (all a seed without `rhythm` has: every world before Cullet) keeps
    /// exactly its bedtime and evening at every minute (and between minutes) under the new rule,
    /// and has no working hours or second sleep set, so its working hours are its waking hours
    /// outside the evening.
    #[test]
    fn drawn_rhythms_keep_their_phase() {
        let mut u = common::hashed_draws(99, 1);
        for id in 0..20_000u32 {
            let r = drawn_rhythm(id, 0);
            assert_eq!((r.work_from_h, r.work_to_h, r.nap_from_h, r.nap_to_h), (0.0, 0.0, 0.0, 0.0));
            let h = common::hours_of(&r);
            for m in 0..24 * 60 {
                for hour in [m as f32 / 60.0, (m as f32 + u()) / 60.0] {
                    let p = h.phase(hour);
                    assert_eq!((p.bedtime, p.evening), noon_pivot(&r, hour), "id {id} at {hour}: {r:?}", r = (r.rise_h, r.bed_h, r.evening_h));
                    assert_eq!(p.work, !p.bedtime && !p.evening);
                }
            }
        }
    }

    /// A seed's rhythm: rising after noon, a night's work, a second sleep; a rhythm the seed does
    /// not give is the drawn one unchanged.
    #[test]
    fn seeded_rhythms_rise_at_any_hour() {
        let drawn = drawn_rhythm(7, 0);
        let g = |v: serde_json::Value| given_rhythm(drawn_rhythm(7, 0), &serde_json::from_value::<SeedRhythm>(v).unwrap());
        let none = g(serde_json::json!({}));
        assert_eq!((none.rise_h, none.bed_h, none.evening_h, none.work_to_h, none.nap_to_h), (drawn.rise_h, drawn.bed_h, drawn.evening_h, 0.0, 0.0));
        let night = g(serde_json::json!({"rises": 14.0, "sleeps": 31.0, "evening_hours": 1.0, "works": [22.0, 30.0]}));
        assert_eq!((night.rise_h, night.bed_h, night.work_from_h, night.work_to_h), (14.0, 31.0, 22.0, 30.0));
        let lamp = g(serde_json::json!({"rises": 13.0, "sleeps": 6.0, "works": [19.5, 6.0]}));
        assert_eq!((lamp.rise_h, lamp.bed_h, lamp.work_from_h, lamp.work_to_h), (13.0, 30.0, 19.5, 30.0));
        let baker = g(serde_json::json!({"rises": 2.5, "sleeps": 22.0, "evening_hours": 3.0, "works": [3.0, 10.0], "second_sleep": [13.0, 19.0]}));
        assert_eq!((baker.rise_h, baker.bed_h, baker.nap_from_h, baker.nap_to_h), (2.5, 22.0, 13.0, 19.0));
        let p = common::hours_of(&night).phase(15.0);
        assert!(!p.bedtime && !p.work);
        assert!(common::hours_of(&night).phase(23.0).work && common::hours_of(&night).phase(11.0).bedtime);
    }

    /// Cullet's seed passes the checks `init` makes (`island::params_of`'s plan and relief
    /// refusals, and hosting's reachable doors): a refused seed leaves no world behind.
    #[test]
    fn the_cullet_seed_is_hosted() {
        let s: Seed = serde_json::from_str(include_str!("../../seeds/cullet.json")).expect("cullet seed");
        let m = s.map.as_ref().unwrap();
        if let Err(e) = crate::island::generate(s.seed, m, true) {
            panic!("cullet: {e}");
        }
    }

    /// Cullet's plan names only kinds its laws' tables have, so its seed passes `floor::check`
    /// with its laws; the same plan with a name that matches nothing (the plan-2 names `kelp`,
    /// `peat`) or a structure kind the world lacks is refused, not left out.
    #[test]
    fn a_plan_naming_kinds_the_world_lacks_is_refused() {
        let text = include_str!("../../seeds/cullet.json");
        let laws = include_str!("../../seeds/worlds/cullet/laws.rhai");
        let with = |change: &dyn Fn(&mut serde_json::Value)| {
            let mut v: serde_json::Value = serde_json::from_str(text).unwrap();
            change(&mut v);
            let mut s: Seed = serde_json::from_value(v).unwrap();
            s.laws = laws.to_string();
            crate::floor::check(&s)
        };
        with(&|_| {}).expect("Cullet's seed passes the checks with its laws");
        let plan_test: Seed = serde_json::from_str(include_str!("../../seeds/plan-test.json")).unwrap();
        crate::floor::check(&plan_test).expect("plan-test names only the shipped script's kinds");
        let e = with(&|v| v["map"]["params"]["plans"][0]["resources"][0]["kind"] = "kelp".into()).unwrap_err();
        assert!(e.contains("names kinds this world's tables do not have") && e.contains("resource `kelp`"), "{e}");
        let e = with(&|v| v["map"]["params"]["plans"][0]["structures"][0]["kind"] = "kiln".into()).unwrap_err();
        assert!(e.contains("structure `kiln`"), "{e}");
        let e = with(&|v| v["map"]["params"]["plans"][0]["lots"][0]["contents"] = serde_json::json!({"gold": 1})).unwrap_err();
        assert!(e.contains("item `gold`"), "{e}");
        // A lot's own door structure must be a kind of the world (rules-3).
        let e = with(&|v| v["map"]["params"]["plans"][0]["lots"][0]["structure"] = "silo".into()).unwrap_err();
        assert!(e.contains("structure `silo`"), "{e}");
        // A structure a household owns names a household of the residents; Cullet's 43 do (22
        // stores, and since hearth-1 the 21 home hearths).
        let stores = |v: &serde_json::Value| v["map"]["params"]["plans"][0]["structures"].as_array().unwrap().iter().filter(|st| st["owner"].is_string()).count();
        assert_eq!(stores(&serde_json::from_str(text).unwrap()), 43);
        let owned = |v: &mut serde_json::Value| v["map"]["params"]["plans"][0]["structures"].as_array_mut().unwrap().iter_mut().find(|st| st["owner"].is_string()).unwrap().clone();
        let first = owned(&mut serde_json::from_str(text).unwrap());
        let at = |v: &mut serde_json::Value| v["map"]["params"]["plans"][0]["structures"].as_array().unwrap().iter().position(|st| st == &first).unwrap();
        let e = with(&|v| { let i = at(v); v["map"]["params"]["plans"][0]["structures"][i]["owner"] = "household:nobody".into(); }).unwrap_err();
        assert!(e.contains("belongs to \"household:nobody\", which is no household of the seed's residents") && e.contains("tarn"), "{e}");
        let e = with(&|v| v["towns"][0]["residents"] = serde_json::json!([])).unwrap_err();
        assert!(e.contains("which is no household") && e.contains("the households are none"), "{e}");
    }

    /// Every tracked seed with its own laws (`laws_file`) has them in force once its world is
    /// created, by the path `init` takes: the overlay read in as `build.rs` reads it,
    /// `floor::check` composing and validating it, `floor::begin` writing the `script` row
    /// (`installed_source`, for the install and again for the seed's `rules`), and every cache
    /// compiling that row on the world's day (`common::scripts`), whose `life_years` the tick's
    /// deaths of old age read (`common::life_of`). The seed's people are seeded at their own
    /// ages, short of old age under those laws. Cullet's people die of old age from 75 of 90, so
    /// its eldest (Halvard Dunmore, 70) live; under the shipped tables (from 60.9) they died 6 s
    /// after creation when a harness installed the plain script over the world's (fix-laws).
    #[test]
    fn a_seeds_laws_are_in_force_after_init() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../seeds");
        let bits = |l: living_rules::life::Life| [l.years, l.infant, l.child, l.elder, l.old_age, l.gestation, l.interbirth].map(f32::to_bits);
        let mut with_laws = Vec::new();
        let mut paths: Vec<_> = std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().path()).filter(|p| p.extension().is_some_and(|x| x == "json")).collect();
        paths.sort();
        for path in paths {
            let Ok(mut v) = serde_json::from_str::<serde_json::Value>(&std::fs::read_to_string(&path).unwrap()) else { continue };
            let Some(file) = v.get("laws_file").and_then(|f| f.as_str()).map(String::from) else { continue };
            let name = path.file_stem().unwrap().to_string_lossy().to_string();
            if v.get("laws").and_then(|l| l.as_str()).is_none_or(|l| l.trim().is_empty()) {
                v["laws"] = std::fs::read_to_string(dir.join(&file)).unwrap().into();
            }
            let s: Seed = serde_json::from_value(v).unwrap_or_else(|e| panic!("{name}: {e}"));
            let composed = crate::floor::check(&s).unwrap_or_else(|e| panic!("{name}: {e}")).unwrap_or_else(|| panic!("{name}: its laws are not composed"));
            let rules: Vec<(String, serde_json::Value)> = s.rules.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
            let row = crate::installed_source(&crate::installed_source(&composed, &rules), &rules);
            assert!(row.contains("// ---- floor overlay ----") && row.contains(s.laws.trim()), "{name}: the installed script lost its overlay");
            let day_ms = s.day_ms().unwrap();
            let sc = living_rules::script::Scripts::with_day(&row, day_ms).unwrap_or_else(|e| panic!("{name}: {e}"));
            // Each of its functions replaces the shipped one of that name (kept as `base_NAME`).
            let defines = |src: &str, f: &str| src.lines().any(|l| l.trim_start().trim_start_matches("private ").starts_with(&format!("fn {f}(")));
            for f in living_rules::floors::overlay_functions(&s.laws).unwrap() {
                if defines(SKILLS, &f) {
                    assert!(defines(&row, &format!("base_{f}")), "{name}: `{f}` of its laws does not replace the shipped one");
                }
            }
            let pace = living_rules::life::Pace { year_days: s.year_days as f32, pace: s.life_pace };
            let life = sc.life("person", common::species_life("person"));
            if sc.has("life_years") {
                assert_ne!(bits(life), bits(common::species_life("person")), "{name}: its `life_years` does not reach the life tables");
            }
            for r in s.towns.iter().chain(s.villages.iter()).flat_map(|t| t.residents.iter()) {
                let days = life.seeded_age(r.age, pace);
                assert_eq!(days, living_rules::life::days_of_years(r.age, pace), "{name}: {} ({} years) is past old age under its laws", r.name, r.age);
                assert!(life.fraction(days, pace) < life.old_age, "{name}: {} would die of old age at creation", r.name);
            }
            with_laws.push((name, life, pace, s));
        }
        let (_, life, pace, s) = with_laws.iter().find(|(n, ..)| n == "cullet").expect("cullet has its own laws");
        assert!((life.years * life.old_age - 75.0).abs() < 1e-3 && (life.years - 90.0).abs() < 1e-3, "Cullet's old age: {life:?}");
        let halvard = s.towns.iter().flat_map(|t| t.residents.iter()).find(|r| r.name == "Halvard Dunmore").unwrap();
        assert!(halvard.age >= 70.0);
        let shipped = common::species_life("person");
        assert!(shipped.fraction(living_rules::life::days_of_years(halvard.age, *pace), *pace) >= shipped.old_age, "the shipped tables would let him live: the test no longer tells them apart");
    }

    #[test]
    fn older_seeds_still_parse() {
        for (name, text) in [
            ("stage3-village", include_str!("../../seeds/stage3-village.json")),
            ("stage4-two", include_str!("../../seeds/stage4-two.json")),
            ("stage4-makers", include_str!("../../seeds/stage4-makers.json")),
            ("realm", include_str!("../../seeds/realm.json")),
            ("realm2", include_str!("../../seeds/realm2.json")),
        ] {
            let s: Seed = serde_json::from_str(text).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert!(s.towns.iter().chain(s.villages.iter()).all(|t| t.residents.is_empty()), "{name}");
        }
    }

    #[test]
    fn island_packs_start_near_deer_and_the_bold_pack_keeps_its_band() {
        let s: Seed = serde_json::from_str(include_str!("../../seeds/island.json")).expect("island seed");
        let bold = s.packs.iter().find(|p| p.bold).expect("a bold pack");
        let band = bold.band.as_ref().expect("the bold pack's band");
        assert_eq!((bold.near.as_str(), band.of.as_str(), band.from_m, band.to_m, bold.road_clear_m), ("deer", "arrival", 370.0, 800.0, 40.0));
        assert!(s.packs.iter().all(|p| p.near == "deer"));
    }

    #[test]
    fn aske_coast_parses_with_its_settlements() {
        let s: Seed = serde_json::from_str(include_str!("../../seeds/aske-coast.json")).expect("aske-coast seed");
        let people: usize = s.towns.iter().chain(s.villages.iter()).map(|t| t.residents.len()).sum();
        assert_eq!((s.towns.len(), s.villages.len(), people), (2, 1, 72));
        assert_eq!(serde_json::from_str::<WaysOf>(include_str!("../../seeds/aske-coast.json")).unwrap().habits, "makers");
        assert!(s.towns.iter().chain(s.villages.iter()).flat_map(|t| &t.residents).all(|r| r.sheet["narrative"].as_str().is_some_and(|n| !n.is_empty())));
    }

    #[test]
    fn authored_seed_parses_with_households_ages_and_sites() {
        let s: Seed = serde_json::from_str(AUTHORED).expect("authored-test seed");
        let (town, village) = (&s.towns[0], &s.villages[0]);
        assert_eq!(town.residents.len(), 5);
        assert_eq!(village.residents.len(), 2);
        // mill (3), forge (1) and Brisk Marrow, who lives alone.
        assert_eq!(town.households(), 3);
        assert_eq!(village.households(), 1);
        let pim = town.residents.iter().find(|r| r.name == "Pim Hale").unwrap();
        assert_eq!(pim.parents, ["Oren Hale", "Ilsa Hale"]);
        assert_eq!(pim.inventory.get("berries"), Some(&2));
        assert_eq!(town.residents[0].inventory.get("berries"), Some(&4), "four berries by default");
        // Ages in years give the right life stage at this seed's pace.
        let (life, pace) = (common::species_life("person"), living_rules::life::Pace { year_days: s.year_days as f32, pace: s.life_pace });
        let stage = |n: &str| {
            let r = town.residents.iter().chain(village.residents.iter()).find(|r| r.name == n).unwrap();
            life.stage(life.seeded_age(r.age, pace), pace)
        };
        assert_eq!(stage("Pim Hale"), living_rules::life::Stage::Child);
        assert_eq!(stage("Oren Hale"), living_rules::life::Stage::Adult);
        assert_eq!(stage("Teodor Vane"), living_rules::life::Stage::Elder);
        // The realm has a site for every settlement the seed describes.
        let m = s.map.as_ref().unwrap();
        let r = living_rules::realm::generate(s.seed, m.w.max(64), m.h.max(64));
        assert!(r.towns.len() >= s.towns.len() && r.villages.len() >= s.villages.len());
    }

    #[test]
    fn parents_are_born_before_their_children() {
        let rs: Vec<SeedResident> = serde_json::from_value(serde_json::json!([
            {"name": "Kid", "parents": ["Ma", "Pa"]},
            {"name": "Pa", "parents": ["Grandpa"]},
            {"name": "Ma"},
            {"name": "Grandpa"},
            {"name": "Loop A", "parents": ["Loop B"]},
            {"name": "Loop B", "parents": ["Loop A"]}
        ]))
        .unwrap();
        let order: Vec<&str> = birth_order(&rs).into_iter().map(|i| rs[i].name.as_str()).collect();
        let at = |n: &str| order.iter().position(|x| *x == n).unwrap();
        assert_eq!(order.len(), rs.len());
        assert!(at("Grandpa") < at("Pa") && at("Pa") < at("Kid") && at("Ma") < at("Kid"));
    }

    #[test]
    fn sheets_resolve_people_and_keep_the_secret_out() {
        let s: Seed = serde_json::from_str(AUTHORED).unwrap();
        let names: Vec<&str> = s.towns.iter().chain(s.villages.iter()).flat_map(|t| t.residents.iter().map(|r| r.name.as_str())).collect();
        let lookup = |n: &str| names.iter().position(|x| *x == n).map(|i| i as u32 + 1);
        let oren = &s.towns[0].residents[0].sheet;
        let (sheet, dropped) = resolve_sheet(oren, &lookup);
        assert!(dropped.is_empty(), "{dropped:?}");
        assert!(sheet.get("secret").is_none() && oren.get("secret").is_some());
        assert_eq!(sheet["relations"][3]["name"], "Wenna Reed");
        assert_eq!(sheet["relations"][3]["id"], 6, "a relation in another settlement");
        assert_eq!(sheet["memories"][0]["about"], serde_json::json!([{"name": "Teodor Vane", "id": 4}]));
        let (sheet, dropped) = resolve_sheet(&serde_json::json!({"narrative": "x", "relations": [{"name": "Nobody"}, {"name": "Cal Reed"}], "memories": [{"gist": "g", "about": ["Nobody", "Ilsa Hale"]}]}), &lookup);
        assert_eq!(dropped.len(), 2);
        assert_eq!(sheet["relations"].as_array().unwrap().len(), 1);
        assert_eq!(sheet["memories"][0]["about"], serde_json::json!([{"name": "Ilsa Hale", "id": 2}]));
    }
}
