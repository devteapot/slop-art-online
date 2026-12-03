//! Round 2 native-stepping collector & evaluator (`r2-collect`, `r2-eval`) on literal `island.json`.
//!
//! Uses unmodified `living-authority` reducers/views via `TestContext` + `ViewContext`, the exact
//! shared `living/mind/src/body/{encode, policy, net}` code, all 8 phase-1 perception-parity laws ON,
//! unpruned `skill_use_event` capture, and strict zero-mid-episode-heal / zero-respawn discipline.

use crate::mind_body::encode::{
    self, BodyRow, BriefView, CueRow, EncodedObs, FighterRow, InventoryRow, Observation, SeenRow, SkillRow, SlotView,
    VitalsRow,
};
use crate::mind_body::net::{RoleNet, TrainSample};
use crate::mind_body::policy::{Intent, Memory, Policy};
use crate::{dummy_slow_timer, dummy_tick_timer, init_island, make_auth, ts_ms};
use living_authority::native_step as auth;
use living_authority::native_step::tables::{
    body, body_brief, body_session, body_slot, character, land, law_override, resource_node, skill_card,
    skill_use, steer, structure, vitals,
};
use serde::{Deserialize, Serialize};
use spacetimedb::test_utils::{TestAuth, TestContext};
use spacetimedb::{Identity, Table};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// All 8 phase-1 perception-parity laws from `849769191`.
pub const PARITY_LAWS: [&str; 8] = [
    "perceived_threat_on",
    "perceived_can_on",
    "perceived_sound_on",
    "perceived_commotion_on",
    "perceived_holds_on",
    "perceived_private_on",
    "outsider_parity",
    "prompt_parity",
];

/// Cues (event rows) as last delivered for one viewer, matching `living/mind/src/body/mod.rs`.
#[derive(Default)]
struct ViewerOverlay {
    bodies: HashMap<u32, (u64, auth::Moving)>,
    fighters: HashMap<u32, (u64, Option<auth::tables::Fighter>)>,
    feed: Vec<CueRow>,
}

fn drain_events(
    overlays: &mut HashMap<Identity, ViewerOverlay>,
    uses: &mut BTreeMap<u64, auth::SkillUse>,
) {
    for ev in auth::take_skill_use_events() {
        uses.insert(ev.skill_use.id, ev.skill_use);
    }
    for c in auth::take_body_cues() {
        if let Some(ov) = overlays.get_mut(&c.viewer) {
            ov.bodies.insert(c.motion.id, (c.at_ms, c.motion));
        }
    }
    for c in auth::take_fighter_cues() {
        if let Some(ov) = overlays.get_mut(&c.viewer) {
            ov.fighters.insert(c.body, (c.at_ms, c.fighter));
        }
    }
    for f in auth::take_combat_feeds() {
        if let Some(ov) = overlays.get_mut(&f.viewer) {
            ov.feed.push(CueRow {
                viewer: f.viewer.to_byte_array(),
                at_ms: f.at_ms,
                kind: f.kind,
                actor: f.actor,
                target: f.target,
                skill: f.skill,
                amount: f.amount,
            });
            let n = ov.feed.len();
            if n > 32 {
                ov.feed.drain(..n - 32);
            }
        }
    }
}

fn moving_row(m: &auth::Moving) -> BodyRow {
    BodyRow {
        id: m.id,
        x: m.x,
        y: m.y,
        t_ms: m.t_ms,
        vx: m.vx,
        vy: m.vy,
        heading: m.heading,
    }
}

fn fighter_row(f: &auth::tables::Fighter) -> FighterRow {
    FighterRow {
        id: f.id,
        act: f.act,
        act_ms: f.act_ms,
        release_ms: f.release_ms,
        until_ms: f.until_ms,
        target: f.target,
    }
}

/// Build an `Observation` strictly from player-equivalent `ViewContext` views, viewer event overlay,
/// and public `skill_card` (exact match to `living/mind/src/body/mod.rs::observe`).
fn observe_player(
    test: &TestContext,
    viewer_jwt: &str,
    viewer_conn: u128,
    viewer_id: Identity,
    actor: u32,
    overlay: &mut ViewerOverlay,
    now_ms: u64,
) -> Observation {
    let vctx = test.view_context(make_auth(viewer_jwt, viewer_conn));
    let me = auth::my_body(&vctx).into_iter().next();
    let mut others: HashMap<u32, BodyRow> = auth::seen_bodies(&vctx)
        .into_iter()
        .filter(|m| m.id != actor)
        .map(|m| (m.id, moving_row(&m)))
        .collect();
    let mut fighters: HashMap<u32, FighterRow> = auth::seen_fighters(&vctx)
        .into_iter()
        .map(|f| (f.id, fighter_row(&f)))
        .collect();
    let seen: Vec<SeenRow> = auth::seen_characters(&vctx)
        .into_iter()
        .map(|x| SeenRow {
            id: x.id,
            kind: x.kind,
            own: x.own,
            band: x.band,
            hp: x.hp,
            max_hp: x.max_hp,
        })
        .collect();
    let mut cues: Vec<CueRow> = auth::my_combat(&vctx)
        .into_iter()
        .map(|f| CueRow {
            viewer: f.viewer.to_byte_array(),
            at_ms: f.at_ms,
            kind: f.kind,
            actor: f.actor,
            target: f.target,
            skill: f.skill,
            amount: f.amount,
        })
        .collect();

    // Apply cue overlay (stands until creature's next copy row, identical to `body/mod.rs`).
    overlay
        .bodies
        .retain(|id, (at, _)| others.get(id).is_none_or(|b| b.t_ms < *at));
    for (id, (_, m)) in &overlay.bodies {
        if *id != actor && others.contains_key(id) {
            others.insert(*id, moving_row(m));
        }
    }
    for (id, (_, f)) in &overlay.fighters {
        match f {
            Some(f) => {
                fighters.insert(*id, fighter_row(f));
            }
            None => {
                fighters.remove(id);
            }
        }
    }
    cues.extend(overlay.feed.iter().cloned());
    cues.sort_by_key(|c| c.at_ms);
    cues.dedup();

    let readiness = auth::my_readiness(&vctx).into_iter().next();
    let vitals: Vec<VitalsRow> = auth::my_vitals(&vctx)
        .into_iter()
        .map(|v| VitalsRow {
            id: v.id,
            hp: v.hp,
            max_hp: v.max_hp,
            stamina: v.stamina,
            stamina_max: v.stamina_max,
            stamina_rate: v.stamina_rate,
            stamina_from_ms: v.stamina_from_ms,
            focus: v.focus,
            focus_max: v.focus_max,
            focus_rate: v.focus_rate,
            focus_from_ms: v.focus_from_ms,
            at_ms: v.at_ms,
        })
        .collect();
    let inventory: Vec<InventoryRow> = auth::my_inventory(&vctx)
        .into_iter()
        .map(|inv| InventoryRow {
            owner: inv.owner,
            item: inv.item,
            qty: inv.qty,
        })
        .collect();
    let own_fighter = auth::my_fighter(&vctx).into_iter().next().map(|f| fighter_row(&f));
    let skills: Vec<SkillRow> = test
        .db
        .skill_card()
        .iter()
        .map(|k| SkillRow {
            skill: k.skill.clone(),
            code: k.code,
            reach: k.reach,
            ready_ms: readiness
                .as_ref()
                .and_then(|r| r.ready.iter().find(|x| x.skill == k.skill).map(|x| x.at_ms))
                .unwrap_or(0),
            cost: k.cost,
            pool: k.pool.clone(),
            aim: k.aim.clone(),
        })
        .collect();

    Observation {
        now_ms,
        me: actor,
        viewer: viewer_id.to_byte_array(),
        body: me.as_ref().map(moving_row),
        own_fighter,
        vitals,
        inventory,
        item_defs: Vec::new(),
        busy_until: readiness.as_ref().map_or(0, |r| r.busy_until),
        others: others.into_values().collect(),
        seen,
        fighters: fighters.into_values().collect(),
        cues,
        skills,
    }
}

/// Find `count` guaranteed-walkable open spots on the island, matching `nb_pilot.py::find_open_spots`
/// while excluding water/rock resource nodes (`fishing_spot`, `boulder`).
fn find_open_spots(test: &TestContext, count: usize, min_sep: f32) -> Vec<(f32, f32)> {
    let land = test.db.land().id().find(0).expect("land row");
    let (ax, ay) = (land.arrive_x, land.arrive_y);
    let structs: Vec<(f32, f32)> = test.db.structure().iter().map(|s| (s.x, s.y)).collect();
    let mut cands: Vec<(f32, f32)> = vec![(ax - 60.0, ay)];
    cands.extend(test.db.body().iter().map(|b| (b.x, b.y)));
    cands.extend(
        test.db
            .resource_node()
            .iter()
            .filter(|r| matches!(r.kind.as_str(), "berry_bush" | "tree" | "clay_bank"))
            .map(|r| (r.x, r.y)),
    );
    cands.sort_by(|a, b| {
        let da = (a.0 - (ax - 60.0)).powi(2) + (a.1 - ay).powi(2);
        let db = (b.0 - (ax - 60.0)).powi(2) + (b.1 - ay).powi(2);
        da.total_cmp(&db)
            .then_with(|| a.0.total_cmp(&b.0))
            .then_with(|| a.1.total_cmp(&b.1))
    });
    let mut spots: Vec<(f32, f32)> = Vec::with_capacity(count);
    for (x, y) in cands {
        if x < 60.0 || y < 60.0 || x > 1980.0 || y > 1980.0 {
            continue;
        }
        if structs.iter().any(|&(sx, sy)| (x - sx).hypot(y - sy) < 18.0) {
            continue;
        }
        if spots.iter().any(|&(px, py)| (x - px).hypot(y - py) < min_sep) {
            continue;
        }
        spots.push(((x * 10.0).round() / 10.0, (y * 10.0).round() / 10.0));
        if spots.len() >= count {
            return spots;
        }
    }
    spots
}

/// Deterministic ordering of living adult island residents by squared distance from arrival.
fn ranked_adult_residents(test: &TestContext, exclude: &HashSet<u32>) -> Vec<u32> {
    let land = test.db.land().id().find(0).expect("land row");
    let (ax, ay) = (land.arrive_x, land.arrive_y);
    let mut cands: Vec<(f32, u32)> = test
        .db
        .character()
        .kind()
        .filter("person")
        .filter(|c| c.alive && c.stage == 2 && !exclude.contains(&c.id))
        .filter_map(|c| {
            let b = test.db.body().id().find(c.id)?;
            let dx = b.x - ax;
            let dy = b.y - ay;
            Some((dx * dx + dy * dy, c.id))
        })
        .collect();
    cands.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
    cands.into_iter().map(|(_, id)| id).collect()
}

/// Initialize literal `island.json` at `start_hour = 10.0` (07:00 + 3 game hours = +90_000 ms)
/// with `body_delegate_on = true`, all 8 phase-1 parity laws ON, and explicit `fov_on`.
fn init_r2_world(admin_jwt: &str, fov_on: bool) -> (TestContext, u64) {
    let base_ms = 1_796_268_000_000u64;
    let test = init_island(admin_jwt, Identity::ZERO, base_ms, base_ms + 1_000, false);
    // Advance to literal start_hour = 10.0 (3 game hours * 30_000 ms/hour = 90_000 ms after epoch).
    let mut now_ms = base_ms + 90_000;
    test.clock.set(ts_ms(now_ms));
    test.with_reducer_tx(make_auth(admin_jwt, 2), |ctx| auth::set_paused(ctx, true))
        .expect("pause");
    let mut conn = 10u128;
    let mut set_law = |name: &str, val: &str| {
        now_ms += 10;
        conn += 1;
        test.clock.set(ts_ms(now_ms));
        test.with_reducer_tx(make_auth(admin_jwt, conn), |ctx| {
            auth::set_world_law(ctx, name.into(), val.into())
        })
        .unwrap_or_else(|e| panic!("set_world_law({name}={val}): {e}"));
    };
    set_law("body_delegate_on", "true");
    set_law("fov_on", if fov_on { "true" } else { "false" });
    for law in PARITY_LAWS {
        set_law(law, "true");
    }
    // Verify all 8 parity laws + body_delegate_on + fov_on are installed.
    let installed: HashMap<String, String> = test
        .db
        .law_override()
        .iter()
        .map(|l| (l.name, l.value))
        .collect();
    assert_eq!(installed.get("body_delegate_on").map(String::as_str), Some("true"));
    assert_eq!(
        installed.get("fov_on").map(String::as_str),
        Some(if fov_on { "true" } else { "false" })
    );
    for law in PARITY_LAWS {
        assert_eq!(
            installed.get(law).map(String::as_str),
            Some("true"),
            "parity law {law} not installed"
        );
    }
    (test, now_ms)
}

fn spawn_and_kit_subject(
    test: &TestContext,
    admin_jwt: &str,
    conn: u128,
    name: &str,
    sx: f32,
    sy: f32,
) -> u32 {
    let before: HashSet<u32> = test.db.character().iter().map(|c| c.id).collect();
    test.with_reducer_tx(make_auth(admin_jwt, conn), |ctx| {
        auth::spawn_newcomer(ctx, name.into())
    })
    .expect("spawn_newcomer");
    let sid = test
        .db
        .character()
        .iter()
        .find(|c| !before.contains(&c.id))
        .expect("spawned subject")
        .id;
    test.with_reducer_tx(make_auth(admin_jwt, conn + 1), |ctx| {
        auth::place_at(ctx, sid, sx, sy)?;
        auth::admin_set_vitals(ctx, sid, 100.0)?;
        for (item, qty) in [("bow", 1), ("arrow", 30), ("berries", 4), ("spear", 1)] {
            auth::grant_items(ctx, sid, item.into(), qty)?;
        }
        for t in ["fire", "fire_bolt", "wound_tending"] {
            auth::grant_know_how(ctx, sid, t.into())?;
        }
        Ok::<_, String>(())
    })
    .expect("kit subject");
    sid
}

fn place_pair_clean(
    test: &TestContext,
    admin_jwt: &str,
    conn: u128,
    sid: u32,
    fid: u32,
    sx: f32,
    sy: f32,
    dx: f32,
    dy: f32,
    foe_spear: bool,
) -> (f32, f32) {
    test.with_reducer_tx(make_auth(admin_jwt, conn), |ctx| {
        auth::set_behavior(ctx, sid, r#"{"wait":120}"#.into())?;
        auth::set_behavior(ctx, fid, r#"{"wait":120}"#.into())?;
        auth::place_at(ctx, sid, sx, sy)?;
        let sb = ctx.db.body().id().find(sid).unwrap();
        // If `sb + (dx, dy)` lands in water/rock, fall back cleanly along the opposite/orthogonal offsets (setup-only).
        let offsets = [(dx, dy), (-dx, -dy), (-dy, dx), (dy, -dx), (2.0, 0.0), (-2.0, 0.0)];
        let mut placed = false;
        for (ox, oy) in offsets {
            if auth::place_at(ctx, fid, sb.x + ox, sb.y + oy).is_ok() {
                placed = true;
                break;
            }
        }
        if !placed {
            return Err(format!("could not place foe near ({:.1},{:.1})", sb.x, sb.y));
        }
        auth::admin_set_vitals(ctx, fid, 100.0)?;
        if foe_spear {
            auth::grant_items(ctx, fid, "spear".into(), 1)?;
        }
        auth::grant_know_how(ctx, fid, "wound_tending".into())?;
        let fb = ctx.db.body().id().find(fid).unwrap();
        let face_g = format!(
            r#"{{"seq":[{{"do":{{"skill":"face","target":{{"at":[{:.2},{:.2}]}}}}}},{{"wait":120}}]}}"#,
            fb.x, fb.y
        );
        auth::set_behavior(ctx, sid, face_g)?;
        Ok::<_, String>(())
    })
    .expect("place pair");
    let sb = test.db.body().id().find(sid).unwrap();
    (sb.x, sb.y)
}

fn angle_close(a: (f32, f32, bool), b: (f32, f32, bool)) -> bool {
    let (na, nb) = (a.0.hypot(a.1), b.0.hypot(b.1));
    if na < 1e-3 || nb < 1e-3 {
        return na < 1e-3 && nb < 1e-3;
    }
    (a.0 * b.0 + a.1 * b.1) / (na * nb) > 0.996
}

fn install_brief_with_warmup(
    test: &TestContext,
    admin_jwt: &str,
    conn: u128,
    sid: u32,
    fid: u32,
    brief_in: &BriefSpec,
    overlays: &mut HashMap<Identity, ViewerOverlay>,
    uses: &mut BTreeMap<u64, auth::SkillUse>,
    now_ms: &mut u64,
) {
    // Run 15 warmup ticks (~250ms) so perception sweep populates `perceived` before `mind_body_brief`.
    for _ in 0..15 {
        *now_ms += 17;
        test.clock.set(ts_ms(*now_ms));
        test.with_reducer_tx(TestAuth::internal(), |ctx| auth::tick(ctx, dummy_tick_timer()))
            .expect("warmup tick");
        drain_events(overlays, uses);
    }
    let make_b = || auth::BodyBriefIn {
        goal: brief_in.goal.clone(),
        target: fid,
        stance: brief_in.stance.clone(),
        risk: brief_in.risk,
        style: brief_in.style,
        ttl_s: brief_in.ttl_s,
        rationale: brief_in.rationale.clone(),
        traits: brief_in.traits.clone(),
    };
    let res = test.with_reducer_tx(make_auth(admin_jwt, conn), |ctx| {
        auth::mind_body_brief(ctx, sid, 0, Some(make_b()))
    });
    if res.is_err() {
        // Fallback if local rock/terrain blocked initial sight at offset: briefly place foe 2.0m east,
        // run sweep, install brief, then restore foe position (setup-only, before t=0!).
        let fb0 = test.db.body().id().find(fid).unwrap();
        let sb0 = test.db.body().id().find(sid).unwrap();
        test.with_reducer_tx(make_auth(admin_jwt, conn + 1), |ctx| {
            auth::place_at(ctx, fid, sb0.x + 2.0, sb0.y)
        })
        .expect("temp place");
        for _ in 0..15 {
            *now_ms += 17;
            test.clock.set(ts_ms(*now_ms));
            test.with_reducer_tx(TestAuth::internal(), |ctx| auth::tick(ctx, dummy_tick_timer()))
                .expect("warmup tick 2");
            drain_events(overlays, uses);
        }
        test.with_reducer_tx(make_auth(admin_jwt, conn + 2), |ctx| {
            auth::mind_body_brief(ctx, sid, 0, Some(make_b()))
        })
        .expect("mind_body_brief fallback");
        test.with_reducer_tx(make_auth(admin_jwt, conn + 3), |ctx| {
            auth::place_at(ctx, fid, fb0.x, fb0.y)
        })
        .expect("restore foe");
    }
}

// ---- Shared Config Schemas ----

#[derive(Clone, Debug, Deserialize)]
pub struct BriefSpec {
    pub goal: String,
    pub stance: String,
    pub risk: f32,
    pub style: f32,
    #[serde(default = "default_ttl")]
    pub ttl_s: f32,
    #[serde(default)]
    pub traits: Vec<f32>,
    #[serde(default)]
    pub rationale: String,
}

fn default_ttl() -> f32 {
    300.0
}

#[derive(Clone, Debug, Deserialize)]
struct CollectDuelSpec {
    episode: String,
    split: String,
    actor_rank: usize,
    site_idx: usize,
    offset: [f32; 2],
    #[serde(default = "default_true")]
    foe_spear: bool,
    foe_graph: String,
    teacher_graph: String,
    teacher_name: String,
    brief: BriefSpec,
    skills: Vec<String>,
    duration_s: f32,
    #[serde(default = "default_true")]
    reapproach: bool,
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Deserialize)]
struct CollectSessionSpec {
    session: String,
    duels: Vec<CollectDuelSpec>,
}

#[derive(Clone, Debug, Deserialize)]
struct CollectConfig {
    threads: usize,
    #[serde(default)]
    fov_on: bool,
    out_dataset: PathBuf,
    out_summary: PathBuf,
    sessions: Vec<CollectSessionSpec>,
}

struct PendingTeacherObs {
    now_ms: u64,
    enc: EncodedObs,
    was_rooted: bool,
    had_block: bool,
    sv: SlotView,
}

struct CollectDuelState {
    spec: CollectDuelSpec,
    sid: u32,
    fid: u32,
    viewer_jwt: String,
    viewer_conn: u128,
    viewer_id: Identity,
    memory: Memory,
    seen_uses: HashSet<u64>,
    prev: Option<PendingTeacherObs>,
    beyond5_ticks: u32,
    done: bool,
    died_s: Option<f32>,
    samples_written: usize,
    leaked_frames: usize,
    out_of_scope_presses: usize,
}

#[derive(Serialize)]
struct CollectSessionSummary {
    session: String,
    duels: usize,
    samples: usize,
    leaked_frames: usize,
    deaths: usize,
    wall_s: f64,
}

fn run_collect_session(sess: CollectSessionSpec, fov_on: bool) -> (Vec<TrainSample>, CollectSessionSummary) {
    let t0 = Instant::now();
    let admin_jwt = r#"{"iss":"r2-collect","sub":"admin"}"#;
    let (test, mut now_ms) = init_r2_world(admin_jwt, fov_on);

    let max_site = sess.duels.iter().map(|d| d.site_idx).max().unwrap_or(0) + 2;
    let spots = find_open_spots(&test, max_site.max(64), 45.0);
    let ranked = ranked_adult_residents(&test, &HashSet::new());

    let mut overlays: HashMap<Identity, ViewerOverlay> = HashMap::new();
    let mut all_uses: BTreeMap<u64, auth::SkillUse> = BTreeMap::new();

    // Unpause briefly during warmup to install briefs, then start all duels cleanly at t=0.
    test.with_reducer_tx(make_auth(admin_jwt, 50), |ctx| auth::set_paused(ctx, false))
        .expect("unpause setup");

    let mut states: Vec<CollectDuelState> = Vec::with_capacity(sess.duels.len());
    for (i, d) in sess.duels.into_iter().enumerate() {
        let fid = ranked[d.actor_rank];
        let (sx, sy) = spots[d.site_idx];
        let sid = spawn_and_kit_subject(&test, admin_jwt, 100 + (i as u128) * 20, &format!("T_{}_{}", sess.session, i), sx, sy);
        let _ = place_pair_clean(
            &test,
            admin_jwt,
            105 + (i as u128) * 20,
            sid,
            fid,
            sx,
            sy,
            d.offset[0],
            d.offset[1],
            d.foe_spear,
        );
        let viewer_sub = format!("collect-{}-{i}", sess.session);
        let viewer_jwt = format!(r#"{{"iss":"r2-collect","sub":"{viewer_sub}"}}"#);
        let viewer_id = Identity::from_claims("r2-collect", &viewer_sub);
        let viewer_conn = 5000 + i as u128;

        install_brief_with_warmup(
            &test,
            admin_jwt,
            115 + (i as u128) * 20,
            sid,
            fid,
            &d.brief,
            &mut overlays,
            &mut all_uses,
            &mut now_ms,
        );

        states.push(CollectDuelState {
            spec: d,
            sid,
            fid,
            viewer_jwt,
            viewer_conn,
            viewer_id,
            memory: Memory::new(1, 1),
            seen_uses: HashSet::new(),
            prev: None,
            beyond5_ticks: 0,
            done: false,
            died_s: None,
            samples_written: 0,
            leaked_frames: 0,
            out_of_scope_presses: 0,
        });
    }

    // Open ALL player-equivalent body sessions together right before t=0, then run 15 sweep ticks
    // (~255 ms < 750 ms lease) so every session is live and has a fresh perceived set at t=0!
    for (i, st) in states.iter().enumerate() {
        test.with_reducer_tx(make_auth(admin_jwt, 1500 + (i as u128) * 2), |ctx| {
            auth::body_open(ctx, st.sid, st.viewer_id)
        })
        .expect("body_open collect");
        overlays.insert(st.viewer_id, ViewerOverlay::default());
    }
    for _ in 0..15 {
        now_ms += 17;
        test.clock.set(ts_ms(now_ms));
        test.with_reducer_tx(TestAuth::internal(), |ctx| auth::tick(ctx, dummy_tick_timer()))
            .expect("post-open sweep tick");
        drain_events(&mut overlays, &mut all_uses);
    }
    for st in &states {
        let row = test.db.body_session().actor().find(st.sid).expect("body_session row");
        assert!(row.live, "session for sid={} not live at t=0!", st.sid);
        let _ = test.with_reducer_tx(make_auth(&st.viewer_jwt, st.viewer_conn), |ctx| {
            auth::body_beat(ctx, row.epoch)
        });
    }

    // Install teacher + foe graphs simultaneously at t=0 (ZERO mid-episode heals or teleports after this!).
    all_uses.clear();
    for (i, st) in states.iter().enumerate() {
        let tg = st
            .spec
            .teacher_graph
            .replace("__FOE__", &st.fid.to_string())
            .replace("__SUBJ__", &st.sid.to_string());
        let fg = st
            .spec
            .foe_graph
            .replace("__FOE__", &st.fid.to_string())
            .replace("__SUBJ__", &st.sid.to_string());
        test.with_reducer_tx(make_auth(admin_jwt, 2000 + (i as u128) * 4), |ctx| {
            auth::set_behavior(ctx, st.sid, tg)?;
            auth::set_behavior(ctx, st.fid, fg)?;
            Ok::<_, String>(())
        })
        .expect("install graphs");
    }

    let block_code = test
        .db
        .skill_card()
        .iter()
        .find(|k| k.skill == "block")
        .map(|k| k.code)
        .unwrap_or(0);
    let max_ticks = states
        .iter()
        .map(|s| (s.spec.duration_s * 60.0).ceil() as u64)
        .max()
        .unwrap_or(0);

    let mut samples: Vec<TrainSample> = Vec::with_capacity(states.len() * 2000);

    for tick_idx in 1..=max_ticks {
        if states.iter().all(|s| s.done) {
            break;
        }
        now_ms += if tick_idx % 3 == 0 { 16 } else { 17 }; // exact 60 Hz (1000ms / 60 ticks)
        test.clock.set(ts_ms(now_ms));
        test.with_reducer_tx(TestAuth::internal(), |ctx| auth::tick(ctx, dummy_tick_timer()))
            .expect("collect tick");
        drain_events(&mut overlays, &mut all_uses);

        if tick_idx % 60 == 0 {
            test.clock.advance(Duration::from_micros(50).into());
            test.with_reducer_tx(TestAuth::internal(), |ctx| auth::housekeeping(ctx, dummy_slow_timer()))
                .expect("collect housekeeping");
            drain_events(&mut overlays, &mut all_uses);
        }

        // Beat session leases every 12 ticks (~200ms < 750ms lease).
        if tick_idx % 12 == 0 {
            for st in &states {
                if st.done {
                    continue;
                }
                if let Some(row) = test.db.body_session().actor().find(st.sid) {
                    if row.live {
                        let _ = test.with_reducer_tx(make_auth(&st.viewer_jwt, st.viewer_conn), |ctx| {
                            auth::body_beat(ctx, row.epoch)
                        });
                    }
                }
            }
        }

        // Observe at 15 Hz (every 4 ticks).
        if tick_idx % 4 != 0 {
            continue;
        }
        let elapsed_s = tick_idx as f32 / 60.0;

        for (idx, st) in states.iter_mut().enumerate() {
            if st.done {
                continue;
            }
            if elapsed_s >= st.spec.duration_s {
                st.done = true;
                continue;
            }
            let s_alive = test.db.character().id().find(st.sid).is_some_and(|c| c.alive);
            let f_alive = test.db.character().id().find(st.fid).is_some_and(|c| c.alive);
            if !s_alive || !f_alive {
                // Permanent terminal death — ZERO mid-episode heal, ZERO respawn!
                if !s_alive {
                    st.died_s = Some(elapsed_s);
                }
                st.done = true;
                continue;
            }

            // Re-approach check (matches Round 1 R2 heavy fixture).
            if st.spec.reapproach {
                if let (Some(sb), Some(fb)) = (test.db.body().id().find(st.sid), test.db.body().id().find(st.fid)) {
                    let dist = (sb.x - fb.x).hypot(sb.y - fb.y);
                    if dist > 5.0 {
                        st.beyond5_ticks += 4;
                        if st.beyond5_ticks >= 240 {
                            st.beyond5_ticks = 0;
                            let fg = st
                                .spec
                                .foe_graph
                                .replace("__FOE__", &st.fid.to_string())
                                .replace("__SUBJ__", &st.sid.to_string());
                            let re_g = format!(
                                r#"{{"seq":[{{"do":{{"skill":"goto","target":{{"at":[{:.2},{:.2}]}}}}}},{fg}]}}"#,
                                sb.x, sb.y
                            );
                            let _ = test.with_reducer_tx(make_auth(admin_jwt, 9000 + idx as u128), |ctx| {
                                auth::set_behavior(ctx, st.fid, re_g)
                            });
                        }
                    } else {
                        st.beyond5_ticks = 0;
                    }
                }
            }

            let ov = overlays.get_mut(&st.viewer_id).unwrap();
            let o = observe_player(&test, &st.viewer_jwt, st.viewer_conn, st.viewer_id, st.sid, ov, now_ms);
            let Some(me_body) = test.db.body().id().find(st.sid) else {
                st.done = true;
                continue;
            };
            let b_row = test.db.body_brief().actor().find(st.sid);
            let brief = b_row.filter(|b| !b.goal.is_empty()).map(|b| BriefView {
                revision: b.revision,
                goal: b.goal,
                target: b.target,
                stance: b.stance,
                risk: b.risk,
                style: b.style,
                traits: b.traits,
                expires_ms: b.expires_ms,
            });
            let sv = SlotView {
                revision: 1,
                node: 1,
                goal: st.spec.brief.goal.clone(),
                target: st.fid,
                skills: st.spec.skills.clone(),
            };
            let cur_enc = encode::encode_structured(&o, brief.as_ref(), &sv);
            let cur_own_act = o
                .own_fighter
                .as_ref()
                .filter(|f| f.act != 0 && f.until_ms > now_ms)
                .map_or(0, |f| f.act);
            let cur_had_block = block_code != 0 && cur_own_act == block_code;
            let cur_rooted = cur_own_act != 0 && !cur_had_block;

            // Collect newly accepted skill uses for `st.sid` from unpruned event stream + `skill_use`.
            let mut new_uses: Vec<auth::SkillUse> = Vec::new();
            for u in all_uses.values() {
                if u.actor == st.sid && u.accepted_ms > 0 && !st.seen_uses.contains(&u.id) {
                    new_uses.push(u.clone());
                }
            }
            for u in test.db.skill_use().actor().filter(st.sid) {
                if u.accepted_ms > 0 && !st.seen_uses.contains(&u.id) && !new_uses.iter().any(|x| x.id == u.id) {
                    new_uses.push(u);
                }
            }
            new_uses.sort_by_key(|u| (u.accepted_ms, u.id));
            for u in &new_uses {
                st.seen_uses.insert(u.id);
            }

            if let Some(prev) = st.prev.take() {
                let mut intent = Intent::default();
                let steer = test.db.steer().id().find(st.sid);
                let spd = me_body.vx.hypot(me_body.vy);
                let face_ang = me_body.heading + me_body.face_off;
                let (face_dx, face_dy) = (face_ang.cos(), face_ang.sin());
                intent.face = Some((face_dx, face_dy));

                let mut skill_class = 0usize;
                for u in &new_uses {
                    if u.accepted_ms + 80 >= prev.now_ms {
                        if let Some(pos) = st.spec.skills.iter().position(|s| s == &u.skill) {
                            if skill_class == 0 && pos < encode::SKILLS {
                                skill_class = 1 + pos;
                                intent.press = Some((u.skill.clone(), u.target, u.aim_x, u.aim_y));
                            }
                        } else {
                            st.out_of_scope_presses += 1;
                        }
                    }
                }
                if skill_class == 0 && prev.had_block && !cur_had_block {
                    skill_class = 5;
                    intent.release = Some("block".into());
                }

                // Extract the teacher's exact commanded SO(2) target-frame movement intent from
                // `Steer` (eliminates `turn_rate` velocity lag while staying purely a training label).
                // `GOAL_NONE=0`, `GOAL_CREATURE=2`, `GOAL_FLEE=4`, `FLAG_RUN=8`.
                let (move_active, m_fwd, m_lat, run) = match steer.as_ref() {
                    Some(sr) if sr.goal == 4 && (!sr.reported || spd > 0.05) => {
                        (1.0f32, -1.0f32, 0.0f32, if (sr.flags & 8) != 0 { 1.0f32 } else { 0.0f32 })
                    }
                    Some(sr) if sr.goal == 2 && (!sr.reported || spd > 0.05) => {
                        (1.0f32, 1.0f32, 0.0f32, if (sr.flags & 8) != 0 { 1.0f32 } else { 0.0f32 })
                    }
                    Some(sr) if sr.goal == 0 || sr.reported => (0.0, 0.0, 0.0, 0.0),
                    _ => {
                        if spd > 0.05 {
                            let (bux, buy) = crate::mind_body::net::perceived_target_basis(&cur_enc.entities)
                                .or(st.memory.last_basis)
                                .unwrap_or((1.0, 0.0));
                            let (brx, bry) = (-buy, bux);
                            let (vxu, vyu) = (me_body.vx / spd, me_body.vy / spd);
                            (
                                1.0,
                                vxu * bux + vyu * buy,
                                vxu * brx + vyu * bry,
                                if me_body.running { 1.0 } else { 0.0 },
                            )
                        } else {
                            (0.0, 0.0, 0.0, 0.0)
                        }
                    }
                };

                // Exact same-tick cue alignment as `living/mind/src/body/mod.rs::observe_main`:
                // if the authority graph reacted on the exact tick a foe windup started or ended
                // (via dodge, block, or footwork step-out / re-entry), pair pre-action self state
                // with `cur_enc`'s perceived entities & cues at `now_ms`.
                let mut sample_enc = prev.enc;
                let prev_winding = sample_enc.entities.iter().any(|e| e[1] > 0.5 && e[9] > 0.0 && e[11] > 0.5);
                let cur_winding = cur_enc.entities.iter().any(|e| e[1] > 0.5 && e[9] > 0.0 && e[11] > 0.5);
                let windup_start_react = !prev_winding
                    && cur_winding
                    && (matches!(&intent.press, Some((sk, ..)) if sk == "dodge" || sk == "block")
                        || (move_active > 0.5 && m_fwd < -0.5));
                let windup_end_react = prev_winding
                    && !cur_winding
                    && ((move_active > 0.5 && m_fwd > 0.5) || (prev.had_block && !cur_had_block));
                if windup_start_react || windup_end_react {
                    sample_enc.entities = cur_enc.entities.clone();
                    let cues_start = encode::OWN + encode::ITEM_STATS;
                    let cues_end = cues_start + encode::CUES * encode::CUE;
                    sample_enc.global[cues_start..cues_end].copy_from_slice(&cur_enc.global[cues_start..cues_end]);
                }
                if prev.had_block && !cur_had_block {
                    sample_enc.entities = cur_enc.entities.clone();
                    let cues_start = encode::OWN + encode::ITEM_STATS;
                    let cues_end = cues_start + encode::CUES * encode::CUE;
                    sample_enc.global[cues_start..cues_end].copy_from_slice(&cur_enc.global[cues_start..cues_end]);
                    sample_enc.global[10] = (sample_enc.global[10] + now_ms.saturating_sub(prev.now_ms) as f32 / 1000.0).min(10.0);
                }

                // Leakage audit: defensive press when target is NOT delivered in perceived entities!
                if let Some((sk, ..)) = &intent.press {
                    if (sk == "dodge" || sk == "block") && !sample_enc.entities.iter().any(|e| e[1] > 0.5) {
                        st.leaked_frames += 1;
                    }
                }

                // Update persistent SO(2) target basis (identical to `RoleNet::decide`).
                let (ux, uy) = if let Some(b) = crate::mind_body::net::perceived_target_basis(&sample_enc.entities) {
                    st.memory.last_basis = Some(b);
                    b
                } else {
                    st.memory.last_basis.unwrap_or((1.0, 0.0))
                };
                let (rx, ry) = (-uy, ux);
                if move_active > 0.5 {
                    let mn = m_fwd.hypot(m_lat).max(1e-4);
                    let (wmx, wmy) = ((m_fwd * ux + m_lat * rx) / mn, (m_fwd * uy + m_lat * ry) / mn);
                    intent.moving = Some((wmx, wmy, run > 0.5));
                } else {
                    intent.moving = Some((0.0, 0.0, false));
                }

                let mem_flat = st.memory.flat();
                let history = mem_flat[crate::mind_body::policy::STATE..].to_vec();
                let encoded_intent = intent.encode(&prev.sv);
                st.memory.remember(encoded_intent);

                let (f_fwd, f_lat) = (face_dx * ux + face_dy * uy, face_dx * rx + face_dy * ry);

                samples.push(TrainSample {
                    episode: st.spec.episode.clone(),
                    split: st.spec.split.clone(),
                    global: sample_enc.global,
                    entities: sample_enc.entities,
                    mask: sample_enc.mask,
                    history,
                    move_active,
                    move_dx: m_fwd,
                    move_dy: m_lat,
                    run,
                    face_active: 1.0,
                    face_dx: f_fwd,
                    face_dy: f_lat,
                    skill_class,
                    was_rooted: prev.was_rooted,
                });
                st.samples_written += 1;
            }

            st.prev = Some(PendingTeacherObs {
                now_ms,
                enc: cur_enc,
                was_rooted: cur_rooted,
                had_block: cur_had_block,
                sv,
            });
        }
    }

    let deaths = states.iter().filter(|s| s.died_s.is_some()).count();
    let leaked_frames: usize = states.iter().map(|s| s.leaked_frames).sum();
    let summary = CollectSessionSummary {
        session: sess.session,
        duels: states.len(),
        samples: samples.len(),
        leaked_frames,
        deaths,
        wall_s: t0.elapsed().as_secs_f64(),
    };
    (samples, summary)
}

pub fn cmd_r2_collect(cfg_path: &Path) {
    let raw = std::fs::read_to_string(cfg_path).expect("read r2-collect config");
    let cfg: CollectConfig = serde_json::from_str(&raw).expect("parse r2-collect config");
    let t0 = Instant::now();

    let n_threads = cfg.threads.clamp(1, cfg.sessions.len().max(1));
    let queue = Arc::new(std::sync::Mutex::new(cfg.sessions.into_iter()));
    let mut handles = Vec::with_capacity(n_threads);
    for _ in 0..n_threads {
        let q = queue.clone();
        let fov_on = cfg.fov_on;
        handles.push(std::thread::spawn(move || {
            let mut local_samples = Vec::new();
            let mut local_summaries = Vec::new();
            loop {
                let next = { q.lock().unwrap().next() };
                let Some(sess) = next else { break };
                let (s, sum) = run_collect_session(sess, fov_on);
                local_samples.extend(s);
                local_summaries.push(sum);
            }
            (local_samples, local_summaries)
        }));
    }

    let mut all_samples = Vec::new();
    let mut summaries = Vec::new();
    for h in handles {
        let (s, sum) = h.join().expect("collect worker panicked");
        all_samples.extend(s);
        summaries.extend(sum);
    }

    if let Some(p) = cfg.out_dataset.parent() {
        std::fs::create_dir_all(p).expect("create dataset dir");
    }
    let f = File::create(&cfg.out_dataset).expect("create dataset file");
    let mut w = BufWriter::new(f);
    let mut train_n = 0usize;
    let mut val_n = 0usize;
    let mut skill_counts = [0u64; encode::SKILL_CLASSES];
    for s in &all_samples {
        if s.split == "train" {
            train_n += 1;
        } else if s.split == "val" {
            val_n += 1;
        }
        skill_counts[s.skill_class.min(encode::SKILL_CLASSES - 1)] += 1;
        serde_json::to_writer(&mut w, s).expect("write sample");
        w.write_all(b"\n").expect("write newline");
    }
    w.flush().expect("flush dataset");

    let wall_s = t0.elapsed().as_secs_f64();
    let leaked_total: usize = summaries.iter().map(|s| s.leaked_frames).sum();
    let deaths_total: usize = summaries.iter().map(|s| s.deaths).sum();
    let out = serde_json::json!({
        "fov_on": cfg.fov_on,
        "parity_laws": PARITY_LAWS,
        "total_samples": all_samples.len(),
        "train_samples": train_n,
        "val_samples": val_n,
        "skill_counts": skill_counts,
        "leaked_frames": leaked_total,
        "deaths": deaths_total,
        "mid_episode_admin_heals": 0,
        "mid_episode_teleports": 0,
        "wall_s": wall_s,
        "samples_per_s": all_samples.len() as f64 / wall_s.max(1e-9),
        "sessions": summaries,
    });
    if let Some(p) = cfg.out_summary.parent() {
        std::fs::create_dir_all(p).expect("create summary dir");
    }
    std::fs::write(&cfg.out_summary, serde_json::to_string_pretty(&out).unwrap() + "\n").expect("write summary");
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

// ---- Round 2 Evaluator (`r2-eval`, used for both Step 4 brief-swap and Step 5 single-shot ep11-ep20) ----

#[derive(Clone, Debug, Deserialize)]
struct EvalEpisodeSpec {
    episode: String,
    variant: String,
    arm: String, // "graph" | "learned"
    actor_rank: usize,
    site_idx: usize,
    offset: [f32; 2],
    #[serde(default = "default_true")]
    foe_spear: bool,
    foe_graph: String,
    subject_graph: String,
    brief: Option<BriefSpec>,
    #[serde(default = "default_horizon")]
    horizon_s: f32,
    #[serde(default = "default_true")]
    reapproach: bool,
    #[serde(default = "default_pattern_skills")]
    pattern_skills: Vec<String>,
}

fn default_horizon() -> f32 {
    180.0
}
fn default_pattern_skills() -> Vec<String> {
    vec!["attack".into()]
}

#[derive(Clone, Debug, Deserialize)]
struct EvalConfig {
    threads: usize,
    #[serde(default)]
    fov_on: bool,
    weights_path: Option<PathBuf>,
    out_dir: PathBuf,
    episodes: Vec<EvalEpisodeSpec>,
}

fn run_eval_episode(ep: EvalEpisodeSpec, fov_on: bool, net: Option<Arc<RoleNet>>, out_dir: &Path) -> serde_json::Value {
    let t0 = Instant::now();
    let admin_jwt = r#"{"iss":"r2-eval","sub":"admin"}"#;
    let (test, mut now_ms) = init_r2_world(admin_jwt, fov_on);

    let spots = find_open_spots(&test, ep.site_idx + 12, 45.0);
    let ranked = ranked_adult_residents(&test, &HashSet::new());
    let fid = ranked[ep.actor_rank];
    let (sx0, sy0) = spots[ep.site_idx];

    let sid = spawn_and_kit_subject(&test, admin_jwt, 100, &format!("Wren_{}", ep.episode), sx0, sy0);
    let (sx, sy) = place_pair_clean(&test, admin_jwt, 110, sid, fid, sx0, sy0, ep.offset[0], ep.offset[1], ep.foe_spear);

    let mut overlays: HashMap<Identity, ViewerOverlay> = HashMap::new();
    let mut all_uses: BTreeMap<u64, auth::SkillUse> = BTreeMap::new();

    test.with_reducer_tx(make_auth(admin_jwt, 120), |ctx| auth::set_paused(ctx, false))
        .expect("unpause eval");

    let viewer_sub = format!("eval-{}-{}", ep.episode, ep.arm);
    let viewer_jwt = format!(r#"{{"iss":"r2-eval","sub":"{viewer_sub}"}}"#);
    let viewer_id = Identity::from_claims("r2-eval", &viewer_sub);
    let viewer_conn = 7000u128;
    let mut capture_recs: Vec<serde_json::Value> = Vec::new();
    let mut policy_version = if ep.arm == "teacher" {
        "teacher-graph".to_string()
    } else {
        "graph-only".to_string()
    };

    if ep.arm == "learned" {
        let net_ref = net.as_ref().expect("learned arm requires weights_path");
        policy_version = net_ref.version();
        if let Some(ref b) = ep.brief {
            install_brief_with_warmup(
                &test,
                admin_jwt,
                130,
                sid,
                fid,
                b,
                &mut overlays,
                &mut all_uses,
                &mut now_ms,
            );
        }
        test.with_reducer_tx(make_auth(admin_jwt, 125), |ctx| {
            auth::body_open(ctx, sid, viewer_id)
        })
        .expect("body_open eval");
        overlays.insert(viewer_id, ViewerOverlay::default());
        for _ in 0..15 {
            now_ms += 17;
            test.clock.set(ts_ms(now_ms));
            test.with_reducer_tx(TestAuth::internal(), |ctx| auth::tick(ctx, dummy_tick_timer()))
                .expect("eval post-open sweep tick");
            drain_events(&mut overlays, &mut all_uses);
        }
        let row = test.db.body_session().actor().find(sid).expect("eval body_session row");
        assert!(row.live, "eval body_session not live at t=0");
        let _ = test.with_reducer_tx(make_auth(&viewer_jwt, viewer_conn), |ctx| {
            auth::body_beat(ctx, row.epoch)
        });
        capture_recs.push(serde_json::json!({
            "kind": "layout",
            "own": encode::OWN,
            "item_stats": encode::ITEM_STATS,
            "global_len": encode::GLOBAL_LEN,
            "entity_dim": encode::ENTITY_DIM,
        }));
        capture_recs.push(serde_json::json!({
            "kind": "session",
            "actor": sid,
            "epoch": row.epoch,
            "event": "opened",
        }));
    }

    // Start both subject and foe simultaneously at t=0. ZERO mid-episode heals/teleports after this!
    all_uses.clear();
    let sg = ep
        .subject_graph
        .replace("__FOE__", &fid.to_string())
        .replace("__SUBJ__", &sid.to_string());
    let fg = ep
        .foe_graph
        .replace("__FOE__", &fid.to_string())
        .replace("__SUBJ__", &sid.to_string());
    test.with_reducer_tx(make_auth(admin_jwt, 140), |ctx| {
        auth::set_behavior(ctx, sid, sg)?;
        auth::set_behavior(ctx, fid, fg.clone())?;
        Ok::<_, String>(())
    })
    .expect("start eval graphs");

    let start_ms = now_ms;
    let max_ticks = (ep.horizon_s * 60.0).ceil() as u64;
    let mut memory = Memory::new(1, 1);
    let mut sent_move: Option<(f32, f32, bool)> = None;
    let mut sent_face: Option<(f32, f32)> = None;
    let mut seq = 0u64;
    let mut samples: Vec<serde_json::Value> = Vec::new();
    let mut beyond5_ticks = 0u32;
    let mut reapproaches = 0u32;
    let mut died_s: Option<f32> = None;
    let mut death_tick: Option<u64> = None;
    let mut s_alive = true;
    let mut f_alive = true;
    let mut end_tick = 0u64;
    let mut prev_s_hp: Option<f32> = None;
    let mut unexplained_hp_jump = 0u32;

    for tick_idx in 1..=max_ticks {
        end_tick = tick_idx;
        if let Some(dt) = death_tick {
            if tick_idx >= dt + 300 {
                // 5.0 s post-death tail (matches Round 1)
                break;
            }
        }
        now_ms += if tick_idx % 3 == 0 { 16 } else { 17 };
        test.clock.set(ts_ms(now_ms));
        test.with_reducer_tx(TestAuth::internal(), |ctx| auth::tick(ctx, dummy_tick_timer()))
            .expect("eval tick");
        drain_events(&mut overlays, &mut all_uses);

        if tick_idx % 60 == 0 {
            test.clock.advance(Duration::from_micros(50).into());
            test.with_reducer_tx(TestAuth::internal(), |ctx| auth::housekeeping(ctx, dummy_slow_timer()))
                .expect("eval housekeeping");
            drain_events(&mut overlays, &mut all_uses);
        }

        // Learned arm: 15 Hz body controller on exact player-equivalent views + reducers.
        if ep.arm == "learned" && tick_idx % 4 == 0 {
            if let Some(row) = test.db.body_session().actor().find(sid) {
                if row.live {
                    if tick_idx % 12 == 0 {
                        let r = test.with_reducer_tx(make_auth(&viewer_jwt, viewer_conn), |ctx| {
                            auth::body_beat(ctx, row.epoch)
                        });
                        if let Err(e) = r {
                            capture_recs.push(serde_json::json!({
                                "kind": "reply", "actor": sid, "epoch": row.epoch, "seq": seq,
                                "reducer": "body_beat", "ok": false, "refused": e,
                            }));
                        }
                    }
                    if let Some(slot_row) = test.db.body_slot().actor().find(sid) {
                        let ov = overlays.get_mut(&viewer_id).unwrap();
                        let t_dec = Instant::now();
                        let o = observe_player(&test, &viewer_jwt, viewer_conn, viewer_id, sid, ov, now_ms);
                        let sv = SlotView {
                            revision: slot_row.revision,
                            node: slot_row.node,
                            goal: slot_row.goal.clone(),
                            target: slot_row.target,
                            skills: slot_row.skills.clone(),
                        };
                        let b_row = test.db.body_brief().actor().find(sid);
                        let brief_rev = b_row.as_ref().map_or(0, |b| b.revision);
                        let brief = b_row.filter(|b| !b.goal.is_empty()).map(|b| BriefView {
                            revision: b.revision,
                            goal: b.goal,
                            target: b.target,
                            stance: b.stance,
                            risk: b.risk,
                            style: b.style,
                            traits: b.traits,
                            expires_ms: b.expires_ms,
                        });
                        memory.follow(row.epoch, brief_rev);
                        let enc_struct = encode::encode_structured(&o, brief.as_ref(), &sv);
                        let intent = net
                            .as_ref()
                            .unwrap()
                            .decide(&o, &[], &mut memory, brief.as_ref(), &sv);
                        let decide_us = t_dec.elapsed().as_micros() as u64;
                        seq += 1;

                        let mut call_and_record = |reducer: &str, res: Result<(), String>| {
                            capture_recs.push(serde_json::json!({
                                "kind": "reply", "actor": sid, "epoch": row.epoch, "seq": seq,
                                "reducer": reducer, "ok": res.is_ok(), "refused": res.err(),
                            }));
                        };
                        if let Some(m) = intent.moving {
                            let same = sent_move.is_some_and(|p| {
                                (p.0 == 0.0 && p.1 == 0.0) == (m.0 == 0.0 && m.1 == 0.0)
                                    && p.2 == m.2
                                    && angle_close(p, m)
                            });
                            if !same {
                                sent_move = Some(m);
                                let r = test.with_reducer_tx(make_auth(&viewer_jwt, viewer_conn), |ctx| {
                                    auth::human_move(ctx, m.0, m.1, m.2)
                                });
                                call_and_record("human_move", r);
                            }
                        }
                        if let Some(f) = intent.face {
                            if !sent_face.is_some_and(|p| angle_close((p.0, p.1, false), (f.0, f.1, false))) {
                                sent_face = Some(f);
                                let r = test.with_reducer_tx(make_auth(&viewer_jwt, viewer_conn), |ctx| {
                                    auth::human_face(ctx, f.0, f.1)
                                });
                                call_and_record("human_face", r);
                            }
                        }
                        if let Some(p) = intent.press.clone() {
                            let r = test.with_reducer_tx(make_auth(&viewer_jwt, viewer_conn), |ctx| {
                                auth::use_skill(ctx, p.0, p.1, p.2, p.3)
                            });
                            drain_events(&mut overlays, &mut all_uses);
                            call_and_record("use_skill", r);
                        }
                        if let Some(k) = intent.release.clone() {
                            let r = test.with_reducer_tx(make_auth(&viewer_jwt, viewer_conn), |ctx| {
                                auth::release_skill(ctx, k)
                            });
                            drain_events(&mut overlays, &mut all_uses);
                            call_and_record("release_skill", r);
                        }
                        memory.remember(intent.encode(&sv));
                        let target_perceived = enc_struct.entities.iter().any(|e| e[1] > 0.5);
                        capture_recs.push(serde_json::json!({
                            "kind": "decision",
                            "actor": sid,
                            "epoch": row.epoch,
                            "seq": seq,
                            "now_ms": now_ms,
                            "decide_us": decide_us,
                            "policy_version": policy_version,
                            "target_perceived": target_perceived,
                            "stamina_frac": enc_struct.global[6],
                            "guard_active": enc_struct.global[9] > 0.5,
                        }));
                    }
                } else {
                    capture_recs.push(serde_json::json!({
                        "kind": "session", "actor": sid, "epoch": row.epoch, "event": "lost", "live": false
                    }));
                }
            }
        }

        // 4 Hz sampling (every 15 ticks = 250ms, matching Round 1).
        if tick_idx % 15 == 0 {
            let elapsed_s = tick_idx as f32 / 60.0;
            let sc = test.db.character().id().find(sid);
            let fc = test.db.character().id().find(fid);
            s_alive = sc.is_some_and(|c| c.alive);
            f_alive = fc.is_some_and(|c| c.alive);
            let sb = test.db.body().id().find(sid);
            let fb = test.db.body().id().find(fid);
            let sv_row = test.db.vitals().id().find(sid);
            let fv_row = test.db.vitals().id().find(fid);
            let s_hp = sv_row.as_ref().map(|v| v.hp);
            let f_hp = fv_row.as_ref().map(|v| v.hp);
            if let (Some(prev), Some(cur)) = (prev_s_hp, s_hp) {
                // Subject never has a heal skill in scope: any HP jump > +2.0 flags a refund exploit!
                if cur > prev + 2.0 {
                    unexplained_hp_jump += 1;
                }
            }
            prev_s_hp = s_hp;
            let dist = match (&sb, &fb) {
                (Some(a), Some(b)) => Some((a.x - b.x).hypot(a.y - b.y)),
                _ => None,
            };
            samples.push(serde_json::json!({
                "ms": now_ms,
                "t": (elapsed_s * 100.0).round() / 100.0,
                "sxy": sb.as_ref().map(|b| [(b.x * 100.0).round() / 100.0, (b.y * 100.0).round() / 100.0]),
                "fxy": fb.as_ref().map(|b| [(b.x * 100.0).round() / 100.0, (b.y * 100.0).round() / 100.0]),
                "dist": dist.map(|d| (d * 1000.0).round() / 1000.0),
                "s_hp": s_hp.map(|h| (h * 10.0).round() / 10.0),
                "s_stamina": sv_row.as_ref().map(|v| (living_rules::pools::level(v.stamina, v.stamina_rate, v.stamina_from_ms, v.at_ms, v.stamina_max, now_ms) * 10.0).round() / 10.0),
                "f_hp": f_hp.map(|h| (h * 10.0).round() / 10.0),
                "s_alive": s_alive,
                "f_alive": f_alive,
            }));

            if !s_alive && died_s.is_none() {
                died_s = Some((elapsed_s * 10.0).round() / 10.0);
                death_tick = Some(tick_idx);
            }
            if !f_alive && death_tick.is_none() {
                death_tick = Some(tick_idx);
            }

            // R2 heavy re-approach trigger: > 5 m for 4 s -> foe walks to subject_xy and resumes foe graph.
            if ep.reapproach && s_alive && f_alive && dist.is_some_and(|d| d > 5.0) {
                beyond5_ticks += 15;
                if beyond5_ticks >= 240 {
                    beyond5_ticks = 0;
                    reapproaches += 1;
                    if let Some(ref b) = sb {
                        let re_g = format!(
                            r#"{{"seq":[{{"do":{{"skill":"goto","target":{{"at":[{:.2},{:.2}]}}}}}},{fg}]}}"#,
                            b.x, b.y
                        );
                        let _ = test.with_reducer_tx(make_auth(admin_jwt, 8000 + reapproaches as u128), |ctx| {
                            auth::set_behavior(ctx, fid, re_g)
                        });
                    }
                }
            } else {
                beyond5_ticks = 0;
            }
        }
    }

    // Merge unpruned `skill_use_event` stream with any still-open rows in `skill_use`.
    for u in test.db.skill_use().iter() {
        if u.actor == sid || u.actor == fid {
            all_uses.entry(u.id).or_insert(u);
        }
    }
    let uses_list: Vec<serde_json::Value> = all_uses
        .values()
        .filter(|u| (u.actor == sid || u.actor == fid) && u.at_ms + 1000 >= start_ms)
        .map(|u| {
            serde_json::json!({
                "id": u.id,
                "actor": u.actor,
                "skill": u.skill,
                "source": u.source,
                "at_ms": u.at_ms,
                "target": u.target,
                "aim_x": u.aim_x,
                "aim_y": u.aim_y,
                "accepted_ms": u.accepted_ms,
                "released_ms": u.released_ms,
                "outcome": u.outcome,
                "outcome_ms": u.outcome_ms,
            })
        })
        .collect();

    let ep_dir = out_dir.join(format!("{}-{}", ep.episode, ep.arm));
    std::fs::create_dir_all(&ep_dir).expect("create ep_dir");
    let write_jsonl = |path: PathBuf, items: &[serde_json::Value]| {
        let f = File::create(path).expect("create jsonl");
        let mut bw = BufWriter::new(f);
        for it in items {
            serde_json::to_writer(&mut bw, it).unwrap();
            bw.write_all(b"\n").unwrap();
        }
        bw.flush().unwrap();
    };
    write_jsonl(ep_dir.join("samples.jsonl"), &samples);
    write_jsonl(ep_dir.join("uses.jsonl"), &uses_list);
    write_jsonl(ep_dir.join("capture.jsonl"), &capture_recs);

    let meta = serde_json::json!({
        "episode": ep.episode,
        "variant": ep.variant,
        "arm": ep.arm,
        "subject": sid,
        "foe": fid,
        "start_xy": [sx, sy],
        "pattern_skills": ep.pattern_skills,
        "subject_alive_end": s_alive,
        "foe_alive_end": f_alive,
        "died_s": died_s,
        "fight_s": (end_tick as f64 / 60.0),
        "reapproaches": reapproaches,
        "policy_version": policy_version,
        "unpruned_uses_count": uses_list.len(),
        "mid_episode_admin_heals": 0,
        "mid_episode_teleports": 0,
        "unexplained_hp_jumps": unexplained_hp_jump,
        "wall_s": t0.elapsed().as_secs_f64(),
        "ticks": end_tick,
    });
    std::fs::write(ep_dir.join("meta.json"), serde_json::to_string_pretty(&meta).unwrap() + "\n").expect("write meta");
    meta
}

pub fn cmd_r2_eval(cfg_path: &Path) {
    let raw = std::fs::read_to_string(cfg_path).expect("read r2-eval config");
    let cfg: EvalConfig = serde_json::from_str(&raw).expect("parse r2-eval config");
    std::fs::create_dir_all(&cfg.out_dir).expect("create eval out_dir");
    let t0 = Instant::now();

    let net = cfg
        .weights_path
        .as_ref()
        .map(|p| Arc::new(RoleNet::load(p).expect("load RoleNet weights")));

    let n_threads = cfg.threads.clamp(1, cfg.episodes.len().max(1));
    let queue = Arc::new(std::sync::Mutex::new(cfg.episodes.into_iter()));
    let out_dir = Arc::new(cfg.out_dir);
    let mut handles = Vec::with_capacity(n_threads);
    for _ in 0..n_threads {
        let q = queue.clone();
        let net_c = net.clone();
        let od = out_dir.clone();
        let fov_on = cfg.fov_on;
        handles.push(std::thread::spawn(move || {
            let mut res = Vec::new();
            loop {
                let next = { q.lock().unwrap().next() };
                let Some(ep) = next else { break };
                res.push(run_eval_episode(ep, fov_on, net_c.clone(), &od));
            }
            res
        }));
    }
    let mut metas = Vec::new();
    for h in handles {
        metas.extend(h.join().expect("eval worker panicked"));
    }
    let summary = serde_json::json!({
        "episodes_run": metas.len(),
        "wall_s": t0.elapsed().as_secs_f64(),
        "fov_on": cfg.fov_on,
        "parity_laws": PARITY_LAWS,
        "metas": metas,
    });
    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
}

/// Read-only inspection of deterministic adult resident ranks and open arena sites on literal
/// `island.json` (`start_hour = 10.0`), used to pre-register exact disjoint site coordinates in
/// `step6-confirm/confirm_frozen.json`.
pub fn cmd_r2_list_sites(count: usize) {
    let admin_jwt = r#"{"iss":"r2-list-sites","sub":"admin"}"#;
    let (test, _) = init_r2_world(admin_jwt, false);
    let spots = find_open_spots(&test, count, 45.0);
    let ranked = ranked_adult_residents(&test, &HashSet::new());
    let out = serde_json::json!({
        "adult_residents_count": ranked.len(),
        "spots_count": spots.len(),
        "ranked_ids": ranked.iter().take(count).copied().collect::<Vec<u32>>(),
        "spots": spots.iter().map(|&(x, y)| [x, y]).collect::<Vec<[f32; 2]>>(),
    });
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}
