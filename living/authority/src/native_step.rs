//! Native in-process stepping entrypoints for the prototype harness (`living/tools/native_step`).
//! Compiled only off `wasm32` with `--features native-step`.

pub use crate::combat::{my_combat, my_readiness, my_skill_uses, release_skill, use_skill};
pub use crate::delegation::{body_beat, body_close, body_open, mind_body_brief};
pub use crate::det::{det_float_probe, det_stage_batch, det_stage_input, run_float_probe, take_last_trace, FloatProbeReport};
pub use crate::floor::{create_floor, genesis, genesis_step, Genesis, GenesisTimer};
pub use crate::perception::{my_body, my_fighter, my_inventory, my_vitals, seen_bodies, seen_characters, seen_fighters};
pub mod tables {
    pub use crate::tables::*;
}
pub use crate::tables::{BodyBriefIn, BodySession, BodySlot, Character, Clock, DetInput, LandInfo, SlowTimer, TickTimer, Vitals, World};
pub use crate::tick::{housekeeping, tick};
pub use crate::{
    admin_set_vitals, grant_items, grant_know_how, human_face, human_move, init, place_at, set_behavior, set_paused,
    set_world_law, spawn_newcomer,
};

/// Clear every per-world `thread_local!` cache on the current OS thread so a fresh `TestContext`
/// on the same thread starts with exact fresh-WASM-instance semantics (one arena per OS thread).
pub fn reset_thread_caches() {
    crate::act::reset_caches();
    crate::brain::reset_caches();
    crate::combat::reset_caches();
    crate::common::reset_caches();
    crate::det::reset_caches();
    crate::fast::reset_caches();
    crate::floor::reset_caches();
    crate::frame::reset_caches();
    crate::frame_trace::reset_caches();
    crate::geometry::reset_caches();
    crate::heed::reset_caches();
    crate::known::reset_caches();
    crate::latency::reset_caches();
    crate::look::reset_caches();
    crate::motion::reset_caches();
    crate::perceive::reset_caches();
    crate::perception::reset_caches();
    crate::records::reset_caches();
    crate::seed::reset_caches();
    crate::seen_structures::reset_caches();
    crate::stock::reset_caches();
    crate::stores::reset_caches();
    crate::throng::reset_caches();
    crate::tick::reset_caches();
    crate::town::reset_caches();
    let _ = living_rules::script::calls::take();
}
