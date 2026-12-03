//! Floors: one module build hosts any world, its seed given at runtime, and a land too big for
//! one reducer is created in steps (docs/FLOORS.md, "Staged generation").
//!
//! **The seed.** A module built with a seed (`LIVING_SEED=<name>`, every lab and the island)
//! creates its world in `init`, as before. A floor module (`LIVING_SEED=none`) starts empty;
//! the admin's `create_floor(seed_json)` gives it its seed, kept in the private `floor_seed` row.
//!
//! **The budget.** SpacetimeDB 2.14.1 gives every reducer call 120 × 10⁹ fuel (WASM
//! instructions; `FunctionBudget::DEFAULT_BUDGET`, which standalone cannot raise), and a 4096 m
//! land needs about 2.8 of them; the island's whole creation inside `init` used 99.8% of one
//! (docs/STAGED_GENESIS.md). So every seeded world is made by `genesis_step` (staged genesis,
//! since 2026-11-20), a scheduled reducer that runs one bounded step per call and schedules the
//! next back to back: [`living_rules::land::Gen`]'s steps (each under half a budget at 8192 m,
//! measured with `living/tools/land_fuel`), then hosting, the terrain chunks, lots and
//! resources, then the people; a seed without a land map is made in one step. A last call that
//! makes nothing ([`finish`]) marks the world done, so the row's `updated_ms` is when it became
//! ready. `init` keeps the script, the seed's check and its rules. The public `genesis` row shows
//! how far it is; ticks start when it is done, and until then the player and mind reducers refuse with
//! [`PREPARING`] ([`ready`]).
//!
//! **The same world as inline.** A land up to [`INLINE_MAX_M`] (every seeded world before staged
//! genesis) gets its resources in one step over the whole map, with the draws and caps of the
//! inline creation; a larger land keeps its row bands. Every step stamps what it makes with the
//! creation's start (`genesis.started_ms`, `init`'s time), not its own.
//!
//! **Where the work lives between steps.** Gigabytes of intermediate grids cannot go through
//! tables each step, so they stay in this instance's memory. SpacetimeDB does not promise module
//! memory survives between calls (reducers docs, "Global and Static Variables Are Undefined
//! Behavior"), so it is only a cache: the `genesis` row is the truth, the cache is used only when
//! it is this seed's and exactly as far as the row says, and otherwise generation restarts from
//! its first step. Generation is deterministic, so a restart rebuilds the same land; rows
//! already written (chunks, lots) are the same rows and are kept.

use crate::common;
use crate::island::Hosted;
use crate::seed::{self, Seed};
use crate::tables::*;
use living_rules::land::Gen;
use spacetimedb::{ReducerContext, ScheduleAt, Table};
use std::cell::RefCell;

/// Lands up to this side were created inside the one call before staged genesis; they keep its
/// resources (one step over the whole map, the inline draws). Larger lands' resources go in row
/// bands, as floors' always did.
pub const INLINE_MAX_M: u32 = 2048;

/// The stable code a player or mind reducer refuses with while the world is being made (clients
/// match this prefix; docs/STAGED_GENESIS.md §4).
pub const PREPARING: &str = "world_preparing";

/// Whether the world is ready: no staged creation under way (`genesis` absent, as on a world
/// made before staged genesis, or done). Otherwise the refusal, `world_preparing: …`.
pub fn ready(ctx: &ReducerContext) -> Result<(), String> {
    match ctx.db.genesis().id().find(0) {
        Some(g) if !g.done => {
            let steps = if made(&g) { g.steps } else { g.steps.max(g.step + 1) };
            Err(format!("{PREPARING}: the world is still being made (step {} of {steps}: {})", g.step, g.label))
        }
        _ => Ok(()),
    }
}

/// A measurement build (`LIVING_GENESIS_STEPPING=1`, `living/tools/genesis_fuel.py`) schedules no
/// step: `resume_genesis` runs exactly one, so each step's fuel can be read apart.
fn stepping() -> bool {
    option_env!("LIVING_GENESIS_STEPPING").is_some()
}
/// Terrain chunks (16 × 16 tiles) inserted per step.
const CHUNKS_PER_STEP: usize = 16_384;
/// Lots (and the structures at their doors) inserted per step.
const LOTS_PER_STEP: usize = 8_192;
/// Rows of tiles searched for resources per step.
const RESOURCE_ROWS: u32 = 1024;

/// How far world creation is. One row, public: a client shows that the world is still being
/// made, and how far. `done` once the world ticks.
#[spacetimedb::table(accessor = genesis, public)]
#[derive(Clone)]
pub struct Genesis {
    #[primary_key]
    pub id: u8,
    /// Making steps done, and the steps expected (the count grows once the city's wards are
    /// known). They are equal once every making step has run; the finishing call adds none.
    pub step: u32,
    pub steps: u32,
    /// The step just done, phase first (`land: …`, `build: …`, `chunks: …`, `resources: …`,
    /// `populate: …`, `world: …`); before the first, what it will do; `done` when done, and
    /// `stopped…` when a step failed or the admin stopped the chain.
    pub label: String,
    /// Steps of generation and hosting done in this instance's memory (see the module notes).
    pub generated: u32,
    /// Durable progress: terrain chunks, lots, and resource rows done.
    pub chunks: u32,
    pub lots: u32,
    pub resource_rows: u32,
    /// Times generation started over because the instance's memory was lost.
    pub restarts: u32,
    /// When `init` began the creation, and the last change (a step's start; on the done row,
    /// when the world became ready, so `updated_ms - started_ms` is the whole creation).
    pub started_ms: u64,
    pub updated_ms: u64,
    pub done: bool,
}

/// The seed a floor module was given at runtime (private: seeds hold authored sheets).
#[spacetimedb::table(accessor = floor_seed)]
pub struct FloorSeed {
    #[primary_key]
    pub id: u8,
    pub json: String,
}

#[spacetimedb::table(accessor = genesis_timer, scheduled(genesis_step))]
pub struct GenesisTimer {
    #[primary_key]
    #[auto_inc]
    pub scheduled_id: u64,
    pub scheduled_at: ScheduleAt,
}

/// What a staged creation holds in memory between steps.
struct Work {
    /// The seed text it was made from.
    seed: std::rc::Rc<str>,
    gen: Option<Gen>,
    hosted: Option<Hosted>,
    /// The generated land, kept after hosting only while a world whose cover law is on still
    /// needs its cover ground sampled (band steps; `crate::geometry`).
    land: Option<living_rules::land::Land>,
    chunk_ids: Vec<u32>,
    /// Steps of generation and hosting done here (the row's `generated` must match).
    generated: u32,
}

thread_local! {
    static WORK: RefCell<Option<Work>> = const { RefCell::new(None) };
}

/// Give a floor module its world: parse and check the seed, keep it, and create the world (in
/// this call when small, else in steps). Admin only, once, on a module built without a seed.
#[spacetimedb::reducer]
pub fn create_floor(ctx: &ReducerContext, seed_json: String) -> Result<(), String> {
    let w = common::world(ctx);
    if ctx.sender() != w.admin {
        return Err("admin only".into());
    }
    if !seed::VALLEY.is_empty() {
        return Err("this module was built with a seed; build a floor module (LIVING_SEED=none) to give one at runtime".into());
    }
    if ctx.db.floor_seed().id().find(0).is_some() || ctx.db.genesis().id().find(0).is_some() {
        return Err("this floor already has its seed".into());
    }
    let s: Seed = serde_json::from_str(&seed_json).map_err(|e| format!("seed: {e}"))?;
    let laws = check(&s)?;
    if let Some(m) = s.map.as_ref().filter(|m| m.kind == "land") {
        crate::island::params_of(m)?;
    }
    ctx.db.floor_seed().insert(FloorSeed { id: 0, json: seed_json.clone() });
    seed::set_active(&seed_json);
    begin(ctx, &s, laws, common::now_ms(ctx))
}

/// What a seed says of its world's rules, checked before anything is written: its day length,
/// its laws overlay (composed over the shipped script, compiled and run on the install samples:
/// returned when it has one), and its `rules`, the world's own values of the script's laws, each
/// naming a law and of its kind (a number, or true or false).
pub fn check(s: &Seed) -> Result<Option<String>, String> {
    let day_ms = s.day_ms()?;
    let laws = s.script()?;
    let sc = living_rules::script::Scripts::with_day(laws.as_deref().unwrap_or(seed::SKILLS), day_ms).map_err(|e| format!("seed laws: {e}"))?;
    if laws.is_some() {
        sc.validate().map_err(|e| format!("seed laws: {e}"))?;
    }
    let over: Vec<(String, serde_json::Value)> = s.rules.iter().map(|(k, v)| (k.clone(), v.clone())).collect();
    sc.laws_with(&over).map_err(|e| format!("seed rules: {e}"))?;
    plan_kinds(s, &sc)?;
    crate::look::check(s, &sc)?;
    Ok(laws)
}

/// A hand-authored plan names only resource and structure kinds, and stores only items, that the
/// world's tables have (its script with the seed's laws): a name that matches nothing is refused
/// here, before anything is written, instead of being left out when the world is populated.
fn plan_kinds(s: &Seed, sc: &living_rules::script::Scripts) -> Result<(), String> {
    let Some(m) = s.map.as_ref().filter(|m| m.kind == "land") else { return Ok(()) };
    let (_, params) = crate::island::params_of(m)?;
    let t = sc.tables();
    let has = |table: &str, name: &str| t.names(table).iter().any(|n| n == name);
    for p in &params.plans {
        let mut bad: std::collections::BTreeSet<String> = Default::default();
        for r in &p.resources {
            if !has("resources", &r.kind) {
                bad.insert(format!("resource `{}`", r.kind));
            }
        }
        for st in &p.structures {
            if !has("structures", &st.kind) {
                bad.insert(format!("structure `{}`", st.kind));
            }
        }
        for l in &p.lots {
            if let Some(k) = l.structure.as_deref().filter(|k| !has("structures", k)) {
                bad.insert(format!("structure `{k}` (at lot {})", l.id));
            }
        }
        let contents = p.structures.iter().flat_map(|st| st.contents.keys()).chain(p.lots.iter().flat_map(|l| l.contents.keys()));
        for item in contents {
            if !has("items", item) {
                bad.insert(format!("item `{item}`"));
            }
        }
        if !bad.is_empty() {
            let v: Vec<String> = bad.into_iter().collect();
            return Err(format!("map.params.plans: plan {} names kinds this world's tables do not have: {} (resources are {}; structures are {})", p.id, v.join(", "), t.names("resources").join(", "), t.names("structures").join(", ")));
        }
        // A structure a household owns names a household of the seed's residents.
        let households: std::collections::BTreeSet<&str> = s.towns.iter().chain(&s.villages).flat_map(|t| t.residents.iter().map(crate::seed::household_of)).collect();
        for (i, st) in p.structures.iter().enumerate() {
            let Some(o) = st.owner.as_deref() else { continue };
            let key = o.strip_prefix("household:").unwrap_or("");
            if key.is_empty() || !households.contains(key) {
                let known: Vec<&str> = households.iter().copied().collect();
                return Err(format!("map.params.plans: plan {} structures[{i}] ({}) belongs to {o:?}, which is no household of the seed's residents (an owner is \"household:<key>\"; the households are {})", p.id, st.kind, if known.is_empty() { "none".to_string() } else { known.join(", ") }));
            }
        }
    }
    Ok(())
}

/// The world's day from its seed (`day_minutes`): the world row's `day_ms`, and the script
/// revision moved so every cache reads laws for that day.
fn set_day(ctx: &ReducerContext, s: &Seed) -> Result<(), String> {
    let day_ms = s.day_ms()?;
    let mut w = common::world(ctx);
    if w.day_ms == day_ms {
        return Ok(());
    }
    w.day_ms = day_ms;
    ctx.db.world().id().update(w);
    common::invalidate_world();
    common::invalidate_calendar();
    let mut k = common::clock(ctx);
    k.scripts_rev += 1;
    ctx.db.clock().id().update(k);
    common::invalidate_scripts_rev();
    log::info!("the world's day lasts {} real minutes", day_ms as f64 / 60_000.0);
    Ok(())
}

/// Keep the seed's `rules` as the world's own laws (`law_override`) and have every cache read them.
fn world_laws(ctx: &ReducerContext, s: &Seed) {
    for (name, value) in &s.rules {
        common::set_law_override(ctx, name, &value.to_string());
    }
    if s.rules.is_empty() {
        return;
    }
    // Written into the installed script too (`world_law_values()`), so the laws that read them
    // (`law(name)`) and every client that compiles the script have them; the seed check has
    // already run them (`check`).
    let mut k = common::clock(ctx);
    if let Some(mut row) = ctx.db.script().name().find("skills".to_string()) {
        row.source = crate::installed_source(&row.source, &crate::world_law_values(ctx));
        row.revision = row.revision.max(k.scripts_rev) + 1;
        k.scripts_rev = row.revision;
        ctx.db.script().name().update(row);
    } else {
        k.scripts_rev += 1;
    }
    ctx.db.clock().id().update(k);
    common::invalidate_scripts_rev();
}

/// Create the world from the active seed: in this call, or by scheduling the first step. First
/// its rules: its day, its laws overlay (installed as `install_script` installs a script) and its
/// own values of laws. `laws` is what [`check`] returned for this seed (both callers run `check`
/// first), so the overlay is installed without a second validation.
pub fn begin(ctx: &ReducerContext, s: &Seed, laws: Option<String>, now: u64) -> Result<(), String> {
    set_day(ctx, s)?;
    if let Some(source) = laws {
        // `check` compiled and validated this overlay on this day; at genesis nothing else
        // differs, so it is not validated twice.
        crate::install_checked_source(ctx, source)?;
        log::info!("the seed's laws are installed over the shipped script");
    }
    world_laws(ctx, s);
    let effective = crate::common::laws(ctx);
    if effective.cover_sight_on && !s.map.as_ref().is_some_and(|m| m.kind == "land") {
        return Err("cover sight requires a land seed".into());
    }
    crate::common::publish_cover_law(ctx, effective);
    let land = s.map.as_ref().is_some_and(|m| m.kind == "land");
    log::info!("world creation is staged: its steps follow back to back");
    let label = if land { "land: starting" } else { "world: terrain, resources, people" };
    ctx.db.genesis().insert(Genesis { id: 0, step: 0, steps: 0, label: label.into(), generated: 0, chunks: 0, lots: 0, resource_rows: 0, restarts: 0, started_ms: now, updated_ms: now, done: false });
    if !stepping() {
        schedule(ctx);
    }
    Ok(())
}

fn schedule(ctx: &ReducerContext) {
    ctx.db.genesis_timer().insert(GenesisTimer { scheduled_id: 0, scheduled_at: ScheduleAt::Time(ctx.timestamp) });
}

/// Carry on a staged creation whose chain of steps stopped. A step is a one-shot schedule:
/// SpacetimeDB 2.14.1 deletes its row after the call whatever the outcome, and a step that
/// failed (returned an error or trapped) rolled back its own scheduling of the next, so nothing
/// runs again. This schedules the next step. Admin only; refused while a step is scheduled.
#[spacetimedb::reducer]
pub fn resume_genesis(ctx: &ReducerContext) -> Result<(), String> {
    if ctx.sender() != common::world(ctx).admin {
        return Err("admin only".into());
    }
    let g = ctx.db.genesis().id().find(0).ok_or("no staged creation here")?;
    if g.done {
        return Err("the world is already made".into());
    }
    if ctx.db.genesis_timer().iter().next().is_some() {
        return Err("a step is already scheduled".into());
    }
    log::info!("genesis: resumed at step {} ({})", g.step, g.label);
    schedule(ctx);
    Ok(())
}

/// Stop a staged creation between steps: the next step is unscheduled, as a failed step
/// leaves it (to free the server, or before a module update), and `resume_genesis` carries
/// on. Admin only.
#[spacetimedb::reducer]
pub fn stop_genesis(ctx: &ReducerContext) -> Result<(), String> {
    if ctx.sender() != common::world(ctx).admin {
        return Err("admin only".into());
    }
    let mut g = ctx.db.genesis().id().find(0).ok_or("no staged creation here")?;
    if g.done {
        return Err("the world is already made".into());
    }
    let timers: Vec<u64> = ctx.db.genesis_timer().iter().map(|t| t.scheduled_id).collect();
    if timers.is_empty() {
        return Err("no step is scheduled".into());
    }
    for id in timers {
        ctx.db.genesis_timer().scheduled_id().delete(id);
    }
    log::info!("genesis: stopped by the admin at step {}", g.step);
    g.label = format!("stopped by the admin before: {} (resume_genesis carries on)", g.label);
    g.updated_ms = common::now_ms(ctx);
    ctx.db.genesis().id().update(g);
    Ok(())
}

/// One step of a staged world creation (scheduled only). A step that fails keeps its reason
/// in the `genesis` row's label and schedules nothing; `resume_genesis` carries on.
#[spacetimedb::reducer]
pub fn genesis_step(ctx: &ReducerContext, _t: GenesisTimer) -> Result<(), String> {
    if ctx.sender() != ctx.database_identity() {
        return Err("genesis_step is scheduled only".into());
    }
    if common::schema_moved("genesis_step") {
        return Ok(());
    }
    if let Err(e) = step(ctx) {
        log::error!("genesis: step failed: {e}");
        if let Some(mut g) = ctx.db.genesis().id().find(0) {
            g.label = format!("stopped: {e} (resume_genesis carries on)");
            g.updated_ms = common::now_ms(ctx);
            ctx.db.genesis().id().update(g);
        }
    }
    Ok(())
}

/// The step itself. Its errors come before it writes anything.
fn step(ctx: &ReducerContext) -> Result<(), String> {
    let Some(mut g) = ctx.db.genesis().id().find(0) else { return Ok(()) };
    if g.done {
        return Ok(());
    }
    if made(&g) {
        finish(ctx, g);
        return Ok(());
    }
    seed::load(ctx);
    let text = seed::active();
    let s: Seed = serde_json::from_str(&text).map_err(|e| format!("seed: {e}"))?;
    // What the steps make is stamped with the creation's start, as if made inside `init`.
    let now = g.started_ms;
    let wall = common::now_ms(ctx);
    // A seed without a land map (a realm, the default valley) is made in one step, as inline.
    let Some(m) = s.map.as_ref().filter(|m| m.kind == "land") else {
        let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.world");
        seed::seed(ctx, now);
        g.step += 1;
        g.steps = g.step;
        g.label = "world: terrain, resources, people".into();
        g.updated_ms = wall;
        ctx.db.genesis().id().update(g);
        if !stepping() {
            schedule(ctx);
        }
        return Ok(());
    };
    let (size, params) = crate::island::params_of(m)?;
    let done = WORK.with(|cell| -> Result<bool, String> {
        let mut cell = cell.borrow_mut();
        let fresh = !matches!(&*cell, Some(w) if w.seed == text && w.generated == g.generated);
        if fresh {
            if g.generated > 0 {
                g.restarts += 1;
                log::warn!("genesis: this instance lost the land at step {} of generation; generating again from the start", g.generated);
            }
            *cell = Some(Work { seed: text.clone(), gen: Some(Gen::new(s.seed, size, params.clone())), hosted: None, land: None, chunk_ids: Vec::new(), generated: 0 });
            g.generated = 0;
        }
        let w = cell.as_mut().expect("work");
        let label;
        if let Some(gen) = w.gen.as_mut().filter(|gen| !gen.is_done()) {
            label = format!("land: {}", gen.label());
            let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.generate");
            gen.step();
            (w.generated, g.generated) = (w.generated + 1, g.generated + 1);
        } else if w.hosted.is_none() {
            label = "build: hosting the buildings into the tiles, digests".into();
            let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.host");
            let land = w.gen.take().expect("generated land").into_land();
            // Cover geometry only for a world whose cover law is on (crate::geometry): its
            // ground is sampled in band steps from the land, kept until then.
            let cover = common::laws(ctx).cover_sight_on && (ctx.db.cover_ground().count() as usize) < crate::island::cover_bands(size);
            let h = crate::island::host(s.seed, m, &land, &params, cover)?;
            if !cover {
                // Without cover now, the land's ground source, so a later switch-on samples it
                // in short steps instead of generating the land again (crate::geometry).
                crate::geometry::keep_source(ctx, &land, &living_rules::cover::candidates(&h.map));
            }
            w.land = cover.then_some(land);
            w.chunk_ids = h.map.chunks().collect();
            w.hosted = Some(h);
            (w.generated, g.generated) = (w.generated + 1, g.generated + 1);
        } else if (g.chunks as usize) < w.chunk_ids.len() {
            let h = w.hosted.as_ref().expect("hosted");
            let (a, b) = (g.chunks as usize, (g.chunks as usize + CHUNKS_PER_STEP).min(w.chunk_ids.len()));
            label = format!("chunks: terrain chunks {a}..{b} of {}", w.chunk_ids.len());
            let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.chunks");
            for &id in &w.chunk_ids[a..b] {
                // A restart after a lost instance writes the same rows again: keep the first.
                if ctx.db.terrain_chunk().id().find(id).is_none() {
                    ctx.db.terrain_chunk().insert(TerrainChunk { id, tiles: h.map.chunk_bytes(id) });
                }
            }
            g.chunks = b as u32;
        } else if let Some(land) = w.land.as_ref() {
            let h = w.hosted.as_ref().expect("hosted");
            // Bands are kept in order, so the next one is the count kept.
            let total = crate::island::cover_bands(size);
            let a = ctx.db.cover_ground().count() as usize;
            let b = (a + crate::geometry::CREATION_BANDS_PER_STEP).min(total);
            label = format!("cover: ground bands {a}..{b} of {total}");
            crate::island::keep_cover_bands_of(ctx, land, &h.cover_candidates, a..b);
            if b >= total {
                w.land = None;
            }
        } else if (g.lots as usize) < w.hosted.as_ref().expect("hosted").lots.len() {
            let h = w.hosted.as_ref().expect("hosted");
            let (a, b) = (g.lots as usize, (g.lots as usize + LOTS_PER_STEP).min(h.lots.len()));
            label = format!("build: lots {a}..{b} of {}", h.lots.len());
            let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.lots");
            if ctx.db.lot().id().find(a as u32).is_none() {
                crate::island::build_lots(ctx, h, a..b, now);
            }
            g.lots = b as u32;
        } else if g.resource_rows < size && size <= INLINE_MAX_M {
            // A land that was made inline before staged genesis: its resources in one step, with
            // the inline draws and caps, so it is the same world.
            let h = w.hosted.as_ref().expect("hosted");
            label = "resources: the whole land".into();
            let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.resources");
            seed::spawn_resources_whole(ctx, &h.map, &s, now);
            g.resource_rows = size;
        } else if g.resource_rows < size {
            let h = w.hosted.as_ref().expect("hosted");
            let (a, b) = (g.resource_rows, (g.resource_rows + RESOURCE_ROWS).min(size));
            label = format!("resources: rows {a}..{b}");
            let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.resources");
            seed::spawn_resources_rows(ctx, &h.map, &s, a..b, now);
            g.resource_rows = b;
        } else {
            label = "populate: people, animals and the settlements' life".into();
            let _t = spacetimedb::log_stopwatch::LogStopwatch::new("genesis.populate");
            let h = w.hosted.take().expect("hosted");
            seed::world_row(ctx, &s, &h.map);
            crate::island::keep_land(ctx, h.info.clone());
            seed::populate(ctx, &s, &h.map, Some(&h), None, Vec::new(), now);
            *cell = None;
            g.label = label;
            return Ok(true);
        }
        g.label = label;
        Ok(false)
    })?;
    g.step += 1;
    // `steps` equals `step` only once the world is made (`made`): before, it is kept ahead of
    // the steps done, which a restart's repeated land steps could otherwise reach. A world whose
    // cover law is on has its cover ground band steps too (`crate::geometry`).
    let cover_steps = if common::laws(ctx).cover_sight_on { crate::island::cover_bands(size).div_ceil(crate::geometry::CREATION_BANDS_PER_STEP) as u32 } else { 0 };
    g.steps = if done { g.step } else { (expected(&g, size) + cover_steps).max(g.step + 1) };
    g.updated_ms = wall;
    ctx.db.genesis().id().update(g);
    if !stepping() {
        schedule(ctx);
    }
    Ok(())
}

/// Every making step has run (the last one set `steps` to `step`); only `finish` is left.
fn made(g: &Genesis) -> bool {
    g.step > 0 && g.step == g.steps
}

/// The call after the last making step: the world is ready. A module has no clock but its
/// call's timestamp, which for the last step is when it started; this call is scheduled by that
/// step, and SpacetimeDB 2.14.1 stamps a scheduled call when its scheduler prepares it
/// (`scheduler.rs`, `scheduled_call_time`: the later of the scheduled time and now), after the
/// last step committed. So `updated_ms` on the done row is when the world became ready, and
/// `updated_ms - started_ms` is the whole creation. It writes nothing else but the cover in
/// force (`cover_law`, and a cover geometry derivation when the law went on after hosting) and
/// cannot fail, so a creation never stops between its last step and this one but by
/// `stop_genesis`.
fn finish(ctx: &ReducerContext, mut g: Genesis) {
    let wall = common::now_ms(ctx);
    log::info!("genesis: the world is made ({} steps, {} ms)", g.step, wall.saturating_sub(g.started_ms));
    g.label = "done".into();
    g.updated_ms = wall;
    g.done = true;
    ctx.db.genesis().id().update(g);
    crate::start_ticking(ctx);
    // The cover in force: on once the land's bands are complete (kept by the band steps when the
    // law was on at hosting); a law switched on during creation, after hosting, derives them now.
    let laws = common::laws(ctx);
    crate::geometry::ensure(ctx, laws.cover_sight_on);
    common::publish_cover_law(ctx, laws);
}

/// The steps a creation is expected to take, from what this instance knows so far.
fn expected(g: &Genesis, size: u32) -> u32 {
    WORK.with(|cell| {
        let cell = cell.borrow();
        let Some(w) = cell.as_ref() else { return g.step };
        let gen = w.gen.as_ref().map_or(g.generated, |gen| gen.steps().max(g.generated));
        let chunks = (size as usize / 16).pow(2).div_ceil(CHUNKS_PER_STEP) as u32;
        let lots = w.hosted.as_ref().map_or(1, |h| h.lots.len().div_ceil(LOTS_PER_STEP) as u32);
        let resources = if size <= INLINE_MAX_M { 1 } else { size.div_ceil(RESOURCE_ROWS) };
        gen + 1 + chunks + lots + resources + 1
    })
}

/// The runtime seed's row, if this floor was given one.
pub fn seed_row(ctx: &ReducerContext) -> Option<FloorSeed> {
    ctx.db.floor_seed().id().find(0)
}

#[cfg(all(feature = "native-step", not(target_arch = "wasm32")))]
pub(crate) fn reset_caches() {
    WORK.with(|c| *c.borrow_mut() = None);
}
