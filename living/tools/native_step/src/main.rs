#[path = "body.rs"]
pub mod mind_body;
mod r2;

use living_authority::native_step as auth;
use living_authority::native_step::genesis;
use living_authority::native_step::tables::{
    activity, body, body_slot, character, clock, land, skill_use, vitals, world,
};
use serde::{Deserialize, Serialize};
use spacetimedb::test_utils::{TestAuth, TestContext};
use spacetimedb::{ConnectionId, Identity, ScheduleAt, Table, Timestamp};
use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;
use std::sync::{Arc, Barrier};
use std::time::{Duration, Instant};

fn dummy_tick_timer() -> auth::TickTimer {
    auth::TickTimer {
        scheduled_id: 0,
        scheduled_at: ScheduleAt::Time(Timestamp::UNIX_EPOCH),
    }
}

fn dummy_slow_timer() -> auth::SlowTimer {
    auth::SlowTimer {
        scheduled_id: 0,
        scheduled_at: ScheduleAt::Time(Timestamp::UNIX_EPOCH),
    }
}

fn dummy_genesis_timer() -> auth::GenesisTimer {
    auth::GenesisTimer {
        scheduled_id: 0,
        scheduled_at: ScheduleAt::Time(Timestamp::UNIX_EPOCH),
    }
}

fn ts_ms(ms: u64) -> Timestamp {
    Timestamp::from_micros_since_unix_epoch((ms as i64) * 1000)
}

fn parse_identity_hex(hex_str: &str) -> Identity {
    let s = hex_str.trim().trim_start_matches("0x");
    assert_eq!(s.len(), 64, "identity hex must be 64 chars, got {}", s.len());
    let mut bytes = [0u8; 32];
    for i in 0..32 {
        bytes[i] = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).expect("valid hex byte");
    }
    // SpacetimeDB Identity::from_hex / big-endian display matches Identity::from_hex.
    Identity::from_hex(s).unwrap_or_else(|_| Identity::from_byte_array(bytes))
}

fn make_auth(jwt_payload: &str, conn_id: u128) -> TestAuth {
    TestAuth::from_jwt_payload(jwt_payload, ConnectionId::from_u128(conn_id))
        .expect("valid TestAuth JWT payload")
}

/// Initialize an island `TestContext` and run staged genesis to completion.
/// Retries if SpacetimeDB's simulated sequence reallocation skipped a `character` id during genesis
/// (only when `require_contiguous_chars` is true, so native matches WASM's contiguous character ids).
fn init_island(
    admin_jwt: &str,
    db_identity: Identity,
    epoch_ms: u64,
    genesis_updated_ms: u64,
    require_contiguous_chars: bool,
) -> TestContext {
    for attempt in 0..16 {
        auth::reset_thread_caches();
        let mut test = TestContext::new().expect("TestContext::new");
        test.identity = db_identity;
        test.clock.set(ts_ms(epoch_ms));
        test.with_reducer_tx(make_auth(admin_jwt, 1), |ctx| auth::init(ctx))
            .expect("init reducer");

        for _step in 0..256 {
            let g = test.db.genesis().id().find(0).expect("genesis row");
            if g.done {
                break;
            }
            // When `made(&g)` holds (step > 0 && step == steps), the next call is `finish()`,
            // which writes `genesis.updated_ms = now_ms(ctx)`. Stamp it to match WASM.
            if g.step > 0 && g.step == g.steps {
                test.clock.set(ts_ms(genesis_updated_ms));
            }
            test.with_reducer_tx(TestAuth::internal(), |ctx| {
                auth::genesis_step(ctx, dummy_genesis_timer())
            })
            .expect("genesis_step reducer");
        }
        assert!(
            test.db.genesis().id().find(0).is_some_and(|g| g.done),
            "genesis did not finish"
        );
        if require_contiguous_chars {
            let count = test.db.character().count() as u32;
            let max_id = test.db.character().iter().map(|c| c.id).max().unwrap_or(0);
            if max_id != count {
                eprintln!(
                    "init_island attempt {attempt}: character sequence skip ({max_id} != {count}); retrying"
                );
                continue;
            }
        }
        return test;
    }
    panic!("init_island failed to get contiguous character ids after 16 attempts");
}

#[derive(Deserialize)]
struct LawSpec {
    name: String,
    value: String,
    at_ms: u64,
}

#[derive(Deserialize)]
struct DetRunConfig {
    admin_jwt: String,
    db_identity_hex: String,
    epoch_ms: u64,
    genesis_updated_ms: u64,
    #[serde(default)]
    laws: Vec<LawSpec>,
    #[serde(default)]
    staged_inputs: serde_json::Value,
    ticks: u64,
    out_trace: PathBuf,
    #[serde(default)]
    verify_reset_ticks: u64,
}

#[derive(Serialize)]
struct DetRunSummary {
    ticks: u64,
    wall_s: f64,
    ticks_per_s: f64,
    tables_registered: usize,
    character_count: u64,
    character_max_id: u32,
    subject_id: Option<u32>,
    subject_alive: Option<bool>,
    subject_hp: Option<f32>,
    foe_id: Option<u32>,
    foe_alive: Option<bool>,
    foe_hp: Option<f32>,
    evals: u64,
    motions: u64,
    hits: u64,
    dodged: u64,
    blocked: u64,
    missed: u64,
    skill_uses: u64,
    reset_parity_ticks: u64,
    reset_parity_ok: bool,
    final_trace: Option<String>,
}

fn run_det_once(
    cfg: &DetRunConfig,
    ticks: u64,
    mut trace_out: Option<&mut BufWriter<File>>,
) -> (DetRunSummary, Vec<String>, Vec<auth::tables::Activity>) {
    let db_identity = parse_identity_hex(&cfg.db_identity_hex);
    let test = init_island(
        &cfg.admin_jwt,
        db_identity,
        cfg.epoch_ms,
        cfg.genesis_updated_ms,
        true,
    );

    let pause_ms = cfg.genesis_updated_ms.max(cfg.epoch_ms);
    test.clock.set(ts_ms(pause_ms));
    test.with_reducer_tx(make_auth(&cfg.admin_jwt, 2), |ctx| {
        auth::set_paused(ctx, true)
    })
    .expect("set_paused(true)");

    for (i, law) in cfg.laws.iter().enumerate() {
        test.clock.set(ts_ms(law.at_ms));
        test.with_reducer_tx(make_auth(&cfg.admin_jwt, 10 + i as u128), |ctx| {
            auth::set_world_law(ctx, law.name.clone(), law.value.clone())
        })
        .unwrap_or_else(|e| panic!("set_world_law({}={}): {e}", law.name, law.value));
    }

    let staged_str = serde_json::to_string(&cfg.staged_inputs).unwrap();
    if !staged_str.is_empty() && staged_str != "null" && staged_str != "[]" {
        test.with_reducer_tx(make_auth(&cfg.admin_jwt, 900), |ctx| {
            auth::det_stage_batch(ctx, staged_str.clone())
        })
        .expect("det_stage_batch");
    }

    test.with_reducer_tx(make_auth(&cfg.admin_jwt, 901), |ctx| {
        auth::set_paused(ctx, false)
    })
    .expect("set_paused(false)");

    let mut traces = Vec::with_capacity(ticks as usize);
    let t0 = Instant::now();
    for step in 1..=ticks {
        // Advance TestClock monotonically by ~16.67ms per tick (det_clock uses det_now_ms,
        // but advancing TestClock ensures each tx has a distinct `common::stamp(ctx)`!).
        test.clock
            .advance(Duration::from_micros(16_667).into());
        test.with_reducer_tx(TestAuth::internal(), |ctx| {
            auth::tick(ctx, dummy_tick_timer())
        })
        .unwrap_or_else(|e| panic!("tick {step} failed: {e}"));
        if let Some(line) = auth::take_last_trace() {
            if let Some(ref mut w) = trace_out {
                writeln!(w, "{line}").expect("write trace");
            }
            traces.push(line);
        }
        if test.db.world().id().find(0).is_some_and(|w| w.paused) {
            break;
        }
    }
    let wall_s = t0.elapsed().as_secs_f64();
    if let Some(ref mut w) = trace_out {
        w.flush().expect("flush trace");
    }

    let k = test.db.clock().id().find(0).expect("clock row");
    let wren = test.db.character().iter().find(|c| c.name == "Wren");
    let subject_id = wren.as_ref().map(|c| c.id);
    let foe_id = subject_id.and_then(|sid| test.db.body_slot().actor().find(sid).map(|s| s.target));
    let hp_of = |id: Option<u32>| id.and_then(|i| test.db.vitals().id().find(i).map(|v| v.hp));
    let alive_of = |id: Option<u32>| id.and_then(|i| test.db.character().id().find(i).map(|c| c.alive));

    let summary = DetRunSummary {
        ticks: k.tick,
        wall_s,
        ticks_per_s: k.tick as f64 / wall_s.max(1e-9),
        tables_registered: spacetimedb::test_utils::all_table_names().len(),
        character_count: test.db.character().count(),
        character_max_id: test.db.character().iter().map(|c| c.id).max().unwrap_or(0),
        subject_id,
        subject_alive: alive_of(subject_id),
        subject_hp: hp_of(subject_id),
        foe_id,
        foe_alive: alive_of(foe_id),
        foe_hp: hp_of(foe_id),
        evals: k.evals,
        motions: k.motions,
        hits: k.hits,
        dodged: k.dodged,
        blocked: k.blocked,
        missed: k.missed,
        skill_uses: test.db.skill_use().count(),
        reset_parity_ticks: 0,
        reset_parity_ok: true,
        final_trace: traces.last().cloned(),
    };
    let mut acts: Vec<auth::tables::Activity> = test.db.activity().iter().collect();
    acts.sort_by_key(|a| a.id);
    (summary, traces, acts)
}

fn cmd_det_run(cfg_path: &PathBuf) {
    let raw = std::fs::read_to_string(cfg_path).expect("read det-run config");
    let cfg: DetRunConfig = serde_json::from_str(&raw).expect("parse det-run config");
    if let Some(parent) = cfg.out_trace.parent() {
        if !parent.as_os_str().is_empty() {
            std::fs::create_dir_all(parent).expect("create out_trace parent dir");
        }
    }
    let f = File::create(&cfg.out_trace).expect("create out_trace");
    let mut writer = BufWriter::new(f);
    let (mut summary, first_traces, _) = run_det_once(&cfg, cfg.ticks, Some(&mut writer));

    if cfg.verify_reset_ticks > 0 {
        let check_n = cfg.verify_reset_ticks.min(cfg.ticks);
        let (_, second_traces, _) = run_det_once(&cfg, check_n, None);
        let mut ok = second_traces.len() == check_n as usize && first_traces.len() >= check_n as usize;
        if ok {
            for i in 0..(check_n as usize) {
                if first_traces[i] != second_traces[i] {
                    eprintln!(
                        "RESET PARITY DIVERGENCE at tick {}:\n  run1: {}\n  run2: {}",
                        i + 1,
                        first_traces[i],
                        second_traces[i]
                    );
                    ok = false;
                    break;
                }
            }
        }
        summary.reset_parity_ticks = check_n;
        summary.reset_parity_ok = ok;
    }

    println!("{}", serde_json::to_string_pretty(&summary).unwrap());
    if !summary.reset_parity_ok {
        std::process::exit(2);
    }
}

/// Set up `pairs` parallel R2 `arena-heavy.json` duels inside one `island` `TestContext`
/// using the authority's own reducers (zero reimplementation).
struct ArenaDuel {
    _subject: u32,
    foe: u32,
    body_jwt: String,
    body_conn: u128,
}

fn setup_bench_arena(pairs: usize, delegated: bool) -> (TestContext, Vec<ArenaDuel>) {
    let admin_jwt = r#"{"iss":"native-bench","sub":"admin"}"#;
    let base_ms = 1_796_268_000_000u64;
    let test = init_island(admin_jwt, Identity::ZERO, base_ms, base_ms + 1_000, false);

    let mut now_ms = base_ms + 2_000;
    test.clock.set(ts_ms(now_ms));
    test.with_reducer_tx(make_auth(admin_jwt, 2), |ctx| auth::set_paused(ctx, true))
        .expect("pause");
    now_ms += 50;
    test.clock.set(ts_ms(now_ms));
    test.with_reducer_tx(make_auth(admin_jwt, 3), |ctx| {
        auth::set_world_law(ctx, "body_delegate_on".into(), "true".into())
    })
    .expect("body_delegate_on");

    // Pick open walkable sites well apart from each other around the island.
    let land = test.db.land().id().find(0).expect("land row");
    let arrive = (land.arrive_x, land.arrive_y);
    let mut adults: Vec<(f32, u32)> = test
        .db
        .character()
        .kind()
        .filter("person")
        .filter(|c| c.alive && c.stage == 2)
        .filter_map(|c| {
            let b = test.db.body().id().find(c.id)?;
            let dx = b.x - arrive.0;
            let dy = b.y - arrive.1;
            Some((dx * dx + dy * dy, c.id))
        })
        .collect();
    adults.sort_unstable_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));

    // Candidate open spots: arrival + (-60, 0) first, then spread across existing bodies well apart.
    let mut sites: Vec<(f32, f32)> = vec![(arrive.0 - 60.0, arrive.1)];
    for &(_, cid) in &adults {
        if sites.len() >= pairs {
            break;
        }
        if let Some(b) = test.db.body().id().find(cid) {
            if b.x > 60.0
                && b.y > 60.0
                && b.x < 1980.0
                && b.y < 1980.0
                && sites
                    .iter()
                    .all(|&(sx, sy)| (b.x - sx).hypot(b.y - sy) >= 40.0)
            {
                sites.push((b.x, b.y));
            }
        }
    }
    assert!(
        sites.len() >= pairs && adults.len() >= pairs,
        "need {pairs} sites & adults, got {} & {}",
        sites.len(),
        adults.len()
    );

    let mut duels = Vec::with_capacity(pairs);
    for idx in 0..pairs {
        now_ms += 20;
        test.clock.set(ts_ms(now_ms));
        let before: std::collections::HashSet<u32> =
            test.db.character().iter().map(|c| c.id).collect();
        let name = if idx == 0 {
            "Wren".to_string()
        } else {
            format!("Wren{}", idx + 1)
        };
        test.with_reducer_tx(make_auth(admin_jwt, 100 + idx as u128), |ctx| {
            auth::spawn_newcomer(ctx, name)
        })
        .expect("spawn_newcomer");
        let subject = test
            .db
            .character()
            .iter()
            .find(|c| !before.contains(&c.id))
            .expect("spawned subject")
            .id;
        let foe = adults[idx].1;
        let (sx, sy) = sites[idx];

        now_ms += 10;
        test.clock.set(ts_ms(now_ms));
        test.with_reducer_tx(make_auth(admin_jwt, 200 + idx as u128), |ctx| {
            auth::place_at(ctx, subject, sx, sy)?;
            let sat = ctx.db.body().id().find(subject).unwrap();
            auth::place_at(ctx, foe, sat.x + 6.0, sat.y)?;
            for (item, qty) in [("bow", 1), ("arrow", 30), ("berries", 4), ("spear", 1)] {
                auth::grant_items(ctx, subject, item.into(), qty)?;
            }
            auth::grant_items(ctx, foe, "spear".into(), 1)?;
            for t in ["fire", "fire_bolt", "wound_tending"] {
                auth::grant_know_how(ctx, subject, t.into())?;
            }
            auth::grant_know_how(ctx, foe, "wound_tending".into())?;
            let foe_graph = format!(
                r#"{{"first":[{{"seq":[{{"do":{{"skill":"attack","target":{{"id":{subject}}}}}}},{{"if":{{"cond":{{"health":{{"below":70}}}},"then":{{"first":[{{"seq":[{{"do":{{"skill":"heal","target":"self"}}}},{{"first":[{{"if":{{"cond":{{"chance":0.5}},"then":{{"wait":1.5}}}}}},{{"wait":2.5}}]}}]}},{{"first":[{{"if":{{"cond":{{"chance":0.5}},"then":{{"wait":2}}}}}},{{"wait":3}}]}}]}},"else":{{"first":[{{"if":{{"cond":{{"chance":0.5}},"then":{{"wait":2}}}}}},{{"wait":3}}]}}}}}}]}}]}}"#
            );
            auth::set_behavior(ctx, foe, foe_graph)?;
            Ok::<_, String>(())
        })
        .expect("place & kit pair");

        let body_jwt = format!(r#"{{"iss":"native-bench","sub":"body-{idx}"}}"#);
        let body_conn = 1000 + idx as u128;
        if delegated {
            now_ms += 10;
            test.clock.set(ts_ms(now_ms));
            let body_id = Identity::from_claims("native-bench", &format!("body-{idx}"));
            let subj_graph = format!(
                r#"{{"first":[{{"delegate":{{"goal":"engage","target":{{"id":{foe}}},"skills":["strike","dodge","block"],"exit":{{"health":{{"below":15.0}}}}}}}},{{"do":{{"skill":"flee","target":{{"id":{foe}}},"run":true}}}}]}}"#
            );
            test.with_reducer_tx(make_auth(admin_jwt, 300 + idx as u128), |ctx| {
                auth::set_behavior(ctx, subject, subj_graph)?;
                auth::body_open(ctx, subject, body_id)?;
                Ok::<_, String>(())
            })
            .expect("delegate & body_open");
        }
        duels.push(ArenaDuel {
            _subject: subject,
            foe,
            body_jwt,
            body_conn,
        });
    }

    now_ms += 20;
    test.clock.set(ts_ms(now_ms));
    test.with_reducer_tx(make_auth(admin_jwt, 999), |ctx| {
        auth::set_paused(ctx, false)
    })
    .expect("unpause");

    (test, duels)
}

/// One 15 Hz body decision through player-equivalent views (`ViewContext`) + real reducers.
fn step_body_policy(test: &TestContext, duel: &ArenaDuel, step_idx: u64) -> bool {
    let vctx = test.view_context(make_auth(&duel.body_jwt, duel.body_conn));
    let my_b = auth::my_body(&vctx);
    let my_v = auth::my_vitals(&vctx);
    let my_f = auth::my_fighter(&vctx);
    let _my_r = auth::my_readiness(&vctx);
    let seen_b = auth::seen_bodies(&vctx);
    let seen_f = auth::seen_fighters(&vctx);
    let _combat = auth::my_combat(&vctx);

    let (Some(me), Some(vit)) = (my_b.first(), my_v.first()) else {
        return false;
    };
    if vit.hp <= 0.0 {
        return false;
    }
    let foe_b = seen_b.iter().find(|b| b.id == duel.foe);
    let foe_f = seen_f.iter().find(|f| f.id == duel.foe);
    let guard_up = my_f.first().is_some_and(|f| f.act != 0 && f.until_ms > 0);
    let foe_winding = foe_f.is_some_and(|f| f.act != 0 && f.release_ms > 0);

    let (dx, dy, dist, fx, fy) = match foe_b {
        Some(fb) => {
            let dx = fb.x - me.x;
            let dy = fb.y - me.y;
            (dx, dy, dx.hypot(dy), fb.x, fb.y)
        }
        None => (1.0, 0.0, 10.0, me.x + 1.0, me.y),
    };

    let _ = test.with_reducer_tx(make_auth(&duel.body_jwt, duel.body_conn), |ctx| {
        let _ = auth::human_face(ctx, dx, dy);
        if foe_winding && dist < 3.2 && vit.stamina >= 8.0 && !guard_up {
            let _ = auth::use_skill(ctx, "block".into(), 0, fx, fy);
        } else if !foe_winding && guard_up {
            let _ = auth::release_skill(ctx, "block".into());
        } else if !foe_winding && dist <= 2.3 && vit.stamina >= 12.0 {
            let _ = auth::use_skill(ctx, "strike".into(), duel.foe, fx, fy);
        } else if dist > 2.2 {
            let _ = auth::human_move(ctx, dx, dy, dist > 4.0 && vit.stamina > 30.0);
        } else {
            // Light strafe around foe
            let s = if (step_idx / 8) % 2 == 0 { 1.0 } else { -1.0 };
            let _ = auth::human_move(ctx, -dy * s, dx * s, false);
        }
        Ok::<_, String>(())
    });
    true
}

#[derive(Serialize)]
struct BenchSummary {
    threads: usize,
    pairs_per_arena: usize,
    delegated: bool,
    warmup_ticks: u64,
    measured_ticks_per_arena: u64,
    total_ticks: u64,
    wall_s: f64,
    ticks_per_s: f64,
    ticks_per_s_per_arena: f64,
    body_decisions: u64,
    body_decisions_per_s: f64,
    graph_decisions: u64,
    graph_decisions_per_s: f64,
    total_decisions: u64,
    total_decisions_per_s: f64,
    setup_wall_s: f64,
}

fn cmd_bench(threads: usize, pairs: usize, warmup: u64, ticks: u64, delegated: bool) {
    let barrier = Arc::new(Barrier::new(threads));
    let t_setup = Instant::now();
    let mut handles = Vec::with_capacity(threads);

    for _tid in 0..threads {
        let bar = barrier.clone();
        handles.push(std::thread::spawn(move || {
            let (test, duels) = setup_bench_arena(pairs, delegated);
            // Warmup ticks
            for t in 1..=warmup {
                test.clock.advance(Duration::from_micros(16_667).into());
                test.with_reducer_tx(TestAuth::internal(), |ctx| {
                    auth::tick(ctx, dummy_tick_timer())
                })
                .expect("warmup tick");
                if t % 60 == 0 {
                    test.clock.advance(Duration::from_micros(100).into());
                    test.with_reducer_tx(TestAuth::internal(), |ctx| {
                        auth::housekeeping(ctx, dummy_slow_timer())
                    })
                    .expect("warmup housekeeping");
                }
                if delegated && t % 4 == 0 {
                    for d in &duels {
                        test.clock.advance(Duration::from_micros(100).into());
                        step_body_policy(&test, d, t / 4);
                    }
                }
            }
            let evals_before = test.db.clock().id().find(0).unwrap().evals;
            let ticks_before = test.db.clock().id().find(0).unwrap().tick;
            let mut body_decs = 0u64;

            bar.wait();
            let t0 = Instant::now();
            for t in 1..=ticks {
                test.clock.advance(Duration::from_micros(16_667).into());
                test.with_reducer_tx(TestAuth::internal(), |ctx| {
                    auth::tick(ctx, dummy_tick_timer())
                })
                .expect("bench tick");
                if t % 60 == 0 {
                    test.clock.advance(Duration::from_micros(100).into());
                    test.with_reducer_tx(TestAuth::internal(), |ctx| {
                        auth::housekeeping(ctx, dummy_slow_timer())
                    })
                    .expect("bench housekeeping");
                }
                if delegated && t % 4 == 0 {
                    for d in &duels {
                        test.clock.advance(Duration::from_micros(100).into());
                        if step_body_policy(&test, d, (warmup + t) / 4) {
                            body_decs += 1;
                        }
                    }
                }
            }
            let elapsed = t0.elapsed().as_secs_f64();
            let k_after = test.db.clock().id().find(0).unwrap();
            let evals_delta = k_after.evals.saturating_sub(evals_before);
            let ticks_delta = k_after.tick.saturating_sub(ticks_before);
            (elapsed, ticks_delta, body_decs, evals_delta)
        }));
    }

    let mut max_wall = 0.0f64;
    let mut total_ticks = 0u64;
    let mut total_body = 0u64;
    let mut total_graph = 0u64;
    for h in handles {
        let (elapsed, t_delta, b_delta, g_delta) = h.join().expect("worker thread");
        max_wall = max_wall.max(elapsed);
        total_ticks += t_delta;
        total_body += b_delta;
        total_graph += g_delta;
    }
    let setup_wall_s = (t_setup.elapsed().as_secs_f64() - max_wall).max(0.0);
    let total_decisions = total_body + total_graph;
    let out = BenchSummary {
        threads,
        pairs_per_arena: pairs,
        delegated,
        warmup_ticks: warmup,
        measured_ticks_per_arena: ticks,
        total_ticks,
        wall_s: max_wall,
        ticks_per_s: total_ticks as f64 / max_wall.max(1e-9),
        ticks_per_s_per_arena: (total_ticks as f64 / threads as f64) / max_wall.max(1e-9),
        body_decisions: total_body,
        body_decisions_per_s: total_body as f64 / max_wall.max(1e-9),
        graph_decisions: total_graph,
        graph_decisions_per_s: total_graph as f64 / max_wall.max(1e-9),
        total_decisions,
        total_decisions_per_s: total_decisions as f64 / max_wall.max(1e-9),
        setup_wall_s,
    };
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
}

fn cmd_self_test() {
    let tables = spacetimedb::test_utils::all_table_names();
    assert!(
        tables.len() > 130,
        "expected >130 registered tables, got {}",
        tables.len()
    );
    let probe = auth::run_float_probe();
    let cfg = DetRunConfig {
        admin_jwt: r#"{"iss":"selftest","sub":"admin"}"#.into(),
        db_identity_hex: "0".repeat(64),
        epoch_ms: 1_796_268_000_000,
        genesis_updated_ms: 1_796_268_001_000,
        laws: vec![
            LawSpec {
                name: "body_delegate_on".into(),
                value: "true".into(),
                at_ms: 1_796_268_002_000,
            },
            LawSpec {
                name: "det_clock".into(),
                value: "true".into(),
                at_ms: 1_796_268_002_100,
            },
        ],
        staged_inputs: serde_json::json!([
            {"tick": 1, "seq": 0, "actor": 0, "kind": "arena_heavy_setup", "payload": "{\"delegate\":true}"},
            {"tick": 10, "seq": 0, "actor": 0, "kind": "human_face", "payload": "{\"aim_foe\":true}"},
            {"tick": 20, "seq": 0, "actor": 0, "kind": "human_move", "payload": "{\"dx\":1.0,\"dy\":0.0,\"run\":false}"},
            {"tick": 40, "seq": 0, "actor": 0, "kind": "use_skill", "payload": "{\"skill\":\"block\",\"target_foe\":false,\"aim_foe\":true}"},
            {"tick": 80, "seq": 0, "actor": 0, "kind": "release_skill", "payload": "{\"skill\":\"block\"}"},
            {"tick": 100, "seq": 0, "actor": 0, "kind": "use_skill", "payload": "{\"skill\":\"strike\",\"target_foe\":true,\"aim_foe\":true}"},
            {"tick": 120, "seq": 0, "actor": 0, "kind": "body_beat", "payload": "{}"}
        ]),
        ticks: 180,
        out_trace: PathBuf::from("/dev/null"),
        verify_reset_ticks: 180,
    };
    let (s1, t1, a1) = run_det_once(&cfg, 180, None);
    let (_, t2, a2) = run_det_once(&cfg, 180, None);
    assert_eq!(t1.len(), 180, "expected 180 trace lines");
    assert!(s1.foe_id.is_some(), "expected active delegated body_slot with foe_id");
    if t1 != t2 {
        for (i, (x, y)) in t1.iter().zip(t2.iter()).enumerate() {
            if x != y {
                eprintln!("DIFF at tick {}:", i + 1);
                let mx: std::collections::BTreeMap<&str, &str> = x.split_whitespace().skip(3).filter_map(|kv| kv.split_once('=')).collect();
                let my: std::collections::BTreeMap<&str, &str> = y.split_whitespace().skip(3).filter_map(|kv| kv.split_once('=')).collect();
                for (k, vx) in &mx {
                    if my.get(k) != Some(vx) {
                        eprintln!("  {k}: run1={vx} run2={}", my.get(k).unwrap_or(&"MISSING"));
                    }
                }
                break;
            }
        }
        for (x, y) in a1.iter().zip(a2.iter()).take(320) {
            if x != y {
                eprintln!("ACT DIFF #{}: run1={x:?}\n            run2={y:?}", x.id);
                break;
            }
        }
        panic!("same-thread post-reset det::trace differed");
    }
    println!(
        "{}",
        serde_json::to_string_pretty(&serde_json::json!({
            "tables_registered": tables.len(),
            "float_probe_steer": probe.steer_hash,
            "float_probe_sight": probe.sight_hash,
            "selftest_ticks": s1.ticks,
            "selftest_ticks_per_s": s1.ticks_per_s,
            "reset_bit_identical": true,
            "subject_id": s1.subject_id,
            "foe_id": s1.foe_id,
            "evals": s1.evals,
            "skill_uses": s1.skill_uses,
        }))
        .unwrap()
    );
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("float-probe") => {
            let report = auth::run_float_probe();
            println!("{}", serde_json::to_string_pretty(&report).unwrap());
        }
        Some("det-run") => {
            let cfg = PathBuf::from(args.get(2).expect("usage: native-step det-run <config.json>"));
            cmd_det_run(&cfg);
        }
        Some("bench") => {
            let mut threads = 1usize;
            let mut pairs = 1usize;
            let mut warmup = 180u64;
            let mut ticks = 1800u64;
            let mut delegated = true;
            let mut i = 2;
            while i < args.len() {
                match args[i].as_str() {
                    "--threads" => {
                        threads = args[i + 1].parse().expect("threads");
                        i += 2;
                    }
                    "--pairs" => {
                        pairs = args[i + 1].parse().expect("pairs");
                        i += 2;
                    }
                    "--warmup" => {
                        warmup = args[i + 1].parse().expect("warmup");
                        i += 2;
                    }
                    "--ticks" => {
                        ticks = args[i + 1].parse().expect("ticks");
                        i += 2;
                    }
                    "--graph-only" => {
                        delegated = false;
                        i += 1;
                    }
                    other => panic!("unknown bench arg: {other}"),
                }
            }
            cmd_bench(threads, pairs, warmup, ticks, delegated);
        }
        Some("self-test") => cmd_self_test(),
        Some("r2-collect") => {
            let cfg = PathBuf::from(args.get(2).expect("usage: native-step r2-collect <config.json>"));
            r2::cmd_r2_collect(&cfg);
        }
        Some("r2-eval") => {
            let cfg = PathBuf::from(args.get(2).expect("usage: native-step r2-eval <config.json>"));
            r2::cmd_r2_eval(&cfg);
        }
        Some("r2-list-sites") => {
            let count: usize = args.get(2).and_then(|s| s.parse().ok()).unwrap_or(100);
            r2::cmd_r2_list_sites(count);
        }
        _ => {
            eprintln!("usage: native-step <float-probe | det-run <cfg.json> | bench [...] | self-test | r2-collect <cfg.json> | r2-eval <cfg.json> | r2-list-sites [count]>");
            std::process::exit(1);
        }
    }
}
