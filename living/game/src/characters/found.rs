//! Opt-in play-build switch (`LIVING_GAME_FOUND=<spec>`) that draws selected characters from the
//! char-found generator's packed mixes (`lookdev/found/<mix>.glb`), leaving `live::recipe_for`
//! and `looks.rs` untouched so stranger labels, `sex_seen`, chips and perception stay honest.
//!
//! Off by default (when `LIVING_GAME_FOUND` is unset or empty). Presentation only.
//!
//! Grammar (comma-separated):
//! - `me=<mix>` — the player's own character
//! - `residents=<n>` — the first `n` perceived residents in ascending entity-id order (stable for
//!   the session once chosen; each resident gets the mix matching its look type or life stage)
//! - `<entity id>=<mix>` — an explicit character id
//!
//! Valid mixes: `base`, `woman`, `man`, `elder`, `child`. Malformed entries or missing files warn
//! once and fall back to the normal recipe.

use super::{Colors, Proportions, Recipe};
use crate::lookdev::asset_root;
use bevy::prelude::*;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

/// Where packed char-found mixes live under the asset folder (`<mix>.glb` + `<mix>.face.png`).
pub const DIR: &str = "lookdev/found";

/// The five char-found generator presets (`living/tools/blender/found/body.py`).
pub const MIXES: [&str; 5] = ["base", "woman", "man", "elder", "child"];

/// Authored height (m) of each char-found preset (`body.py` `PRESETS`).
pub fn mix_height(mix: &str) -> f32 {
    match mix {
        "base" => 1.80,
        "woman" => 1.67,
        "man" => 1.86,
        "elder" => 1.70,
        "child" => 1.20,
        _ => 1.75,
    }
}

/// Match a mix name to its canonical static slice, or `None` if unknown.
pub fn valid_mix(name: &str) -> Option<&'static str> {
    MIXES.iter().copied().find(|&m| m == name)
}

/// Asset-relative GLB path for a mix (`lookdev/found/<mix>.glb`).
pub fn file_for(mix: &str) -> String {
    format!("{DIR}/{mix}.glb")
}

/// Whether an asset-relative path points to a packed char-found mix under [`DIR`].
pub fn is_found_file(file: &str) -> bool {
    file.strip_prefix(DIR).is_some_and(|rest| rest.starts_with('/'))
}

/// Product of the uniform ancestor scales above `J_Bip_C_Hips` in a char-found GLB's glTF JSON.
///
/// `living/tools/blender/found/body.py` pre-scales each packed mix with `"Foundation height"`
/// (`scale = height / ptp(shaped[:, 1])`) and, on `child`, scales `"Armature"` by `1 - 0.17 * child`
/// (`0.83`), placing the reciprocal scale on `J_Bip_C_Hips` and re-applying `0.83` on `UpperLeg`.
/// Both animated `J_Bip_C_Hips` translation and the swinging leg chain therefore carry the product
/// of the scales on the ancestors strictly above `J_Bip_C_Hips`. Returns `1.0` if the node or
/// ancestor scales are absent.
pub fn hips_scale_from_json(json: &serde_json::Value) -> f32 {
    let Some(nodes) = json["nodes"].as_array() else { return 1.0 };
    let Some(hips) = nodes.iter().position(|n| n["name"].as_str() == Some("J_Bip_C_Hips")) else { return 1.0 };
    let mut parent = HashMap::new();
    for (i, n) in nodes.iter().enumerate() {
        for c in n["children"].as_array().into_iter().flatten().filter_map(|c| c.as_u64()) {
            parent.insert(c as usize, i);
        }
    }
    let mut scale = 1.0_f32;
    let mut at = hips;
    for _ in 0..nodes.len() {
        let Some(&p) = parent.get(&at) else { break };
        if let Some(s) = nodes[p]["scale"].get(1).and_then(|v| v.as_f64()).map(|v| v as f32) {
            if s.is_finite() && s > 0.0 {
                scale *= s;
            }
        }
        at = p;
    }
    scale
}

/// Cached [`hips_scale_from_json`] for an asset-relative char-found GLB path.
pub fn hips_scale(file: &str) -> f32 {
    static CACHE: OnceLock<Mutex<HashMap<String, f32>>> = OnceLock::new();
    let cache = CACHE.get_or_init(Default::default);
    if let Some(&v) = cache.lock().unwrap().get(file) {
        return v;
    }
    let v = crate::lookdev::glb_json(file).map_or(1.0, |j| hips_scale_from_json(&j));
    cache.lock().unwrap().insert(file.to_string(), v);
    v
}

/// Stride ratio for a `lookdev/found/` character playing shared `own-clips.glb` animations.
///
/// The clip sidecar's speeds are calibrated for `own-clips.glb` scaled to `1.75 m` (world bone
/// scale `1.75 / clips_height`). A char-found character's animated `J_Bip_C_Hips` displacement
/// and swinging legs have world bone scale `root_scale * hips_scale`, so the exact stride ratio
/// is `(root_scale * hips_scale) / (1.75 / clips_height)`.
pub fn stride(root_scale: f32, hips_scale: f32, clips_height: f32) -> f32 {
    let clips_h = if clips_height.is_finite() && clips_height > 0.01 { clips_height } else { 1.75 };
    (root_scale * hips_scale * clips_h / 1.75).max(0.05)
}

/// Parsed `LIVING_GAME_FOUND` specification.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Spec {
    /// Explicit mix for the player's own character (`me=<mix>`).
    pub me: Option<&'static str>,
    /// Number of residents to draw as found mixes (`residents=<n>`).
    pub residents: usize,
    /// Explicit `<entity id>=<mix>` overrides.
    pub ids: BTreeMap<u32, &'static str>,
}

impl Spec {
    /// Parse a `LIVING_GAME_FOUND` string, returning the valid entries and any diagnostic warnings
    /// for malformed tokens.
    pub fn parse(raw: &str) -> (Self, Vec<String>) {
        let mut spec = Self::default();
        let mut warnings = Vec::new();
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return (spec, warnings);
        }
        for part in trimmed.split(',') {
            let tok = part.trim();
            if tok.is_empty() {
                warnings.push("found: empty entry in LIVING_GAME_FOUND; ignoring".to_string());
                continue;
            }
            let Some((k, v)) = tok.split_once('=') else {
                warnings.push(format!("found: malformed entry {tok:?} in LIVING_GAME_FOUND (expected key=value); ignoring"));
                continue;
            };
            let (k, v) = (k.trim(), v.trim());
            match k {
                "me" => match valid_mix(v) {
                    Some(m) => spec.me = Some(m),
                    None => warnings.push(format!("found: unknown mix {v:?} for me in LIVING_GAME_FOUND (expected one of: {}); ignoring", MIXES.join(", "))),
                },
                "residents" => match v.parse::<usize>() {
                    Ok(n) => spec.residents = n,
                    Err(_) => warnings.push(format!("found: invalid resident count {v:?} in LIVING_GAME_FOUND; ignoring")),
                },
                _ => match k.parse::<u32>() {
                    Ok(id) => match valid_mix(v) {
                        Some(m) => {
                            spec.ids.insert(id, m);
                        }
                        None => warnings.push(format!("found: unknown mix {v:?} for #{id} in LIVING_GAME_FOUND (expected one of: {}); ignoring", MIXES.join(", "))),
                    },
                    Err(_) => warnings.push(format!("found: unknown key {k:?} in LIVING_GAME_FOUND (expected me, residents, or an entity id); ignoring")),
                },
            }
        }
        (spec, warnings)
    }

    /// Whether any character can be matched by this specification.
    pub fn is_active(&self) -> bool {
        self.me.is_some() || self.residents > 0 || !self.ids.is_empty()
    }
}

/// The active `LIVING_GAME_FOUND` specification, read once from the environment (`None` when unset
/// or inactive).
pub fn spec() -> Option<&'static Spec> {
    static SPEC: OnceLock<Option<Spec>> = OnceLock::new();
    SPEC.get_or_init(|| {
        let raw = std::env::var("LIVING_GAME_FOUND").ok()?;
        let (parsed, warnings) = Spec::parse(&raw);
        for w in warnings {
            warn_once(w);
        }
        if parsed.is_active() {
            info!("found: LIVING_GAME_FOUND={raw:?} active (me={:?}, residents={}, ids={:?})", parsed.me, parsed.residents, parsed.ids);
            Some(parsed)
        } else {
            None
        }
    })
    .as_ref()
}

/// Pick a char-found mix for a resident matched by `residents=<n>` from its look type (when the
/// look book has one) or its authority life stage.
pub fn mix_for_resident(type_kind: Option<&str>, stage: u8, slot: usize) -> &'static str {
    if let Some(kind) = type_kind {
        if kind.starts_with("child-") {
            return "child";
        }
        if kind.starts_with("elder-") {
            return "elder";
        }
        if kind.contains("-f-") {
            return "woman";
        }
        if kind.contains("-m-") {
            return "man";
        }
    }
    match stage {
        0 | 1 => "child",
        4 => "elder",
        _ => ["man", "woman", "elder", "child", "base"][slot % MIXES.len()],
    }
}

/// Per-session stable resident selection for `residents=<n>`.
#[derive(Default, Debug)]
pub struct Session {
    assigned: BTreeMap<u32, &'static str>,
}

impl Session {
    /// Whether fewer than `spec.residents` residents have been assigned so far.
    pub fn need_more(&self, spec: &Spec) -> bool {
        self.assigned.len() < spec.residents
    }

    /// Assign up to `spec.residents` residents from `candidates` `(id, type_kind, stage)` in
    /// ascending entity-id order, keeping earlier assignments stable across frames.
    pub fn select_residents(&mut self, spec: &Spec, candidates: &[(u32, Option<&str>, u8)]) {
        if self.assigned.len() >= spec.residents {
            return;
        }
        let mut sorted: Vec<(u32, Option<&str>, u8)> = candidates.to_vec();
        sorted.sort_unstable_by_key(|(id, _, _)| *id);
        for (id, type_kind, stage) in sorted {
            if self.assigned.len() >= spec.residents {
                break;
            }
            if spec.ids.contains_key(&id) || self.assigned.contains_key(&id) {
                continue;
            }
            let slot = self.assigned.len();
            let mix = mix_for_resident(type_kind, stage, slot);
            self.assigned.insert(id, mix);
        }
    }

    /// The mix assigned to a resident by `residents=<n>`, if any.
    pub fn assigned_mix(&self, id: u32) -> Option<&'static str> {
        self.assigned.get(&id).copied()
    }
}

pub(crate) fn found_recipe(mix: &'static str, height: f32) -> Recipe {
    Recipe {
        name: format!("found:{mix}"),
        base: file_for(mix),
        height,
        proportions: Proportions::default(),
        colors: Colors::default(),
        outfit: BTreeMap::new(),
        identity: BTreeMap::new(),
        person: None,
    }
}

/// Compute the overridden spawn recipe for character `id` under `spec` and `session`, or `None`
/// to keep the normal recipe (unmatched, or missing GLB on disk).
pub fn override_recipe(
    spec: &Spec,
    session: &Session,
    id: u32,
    mine: bool,
    recipe: &Recipe,
    exists: impl Fn(&str) -> bool,
    mut warn: impl FnMut(String),
) -> Option<Recipe> {
    let (mix, keep_line_height) = if mine {
        let mix = spec.me.or_else(|| spec.ids.get(&id).copied())?;
        (mix, false)
    } else if let Some(&mix) = spec.ids.get(&id) {
        (mix, false)
    } else if let Some(mix) = session.assigned_mix(id) {
        (mix, true)
    } else {
        return None;
    };
    let path = file_for(mix);
    if !exists(&path) {
        warn(format!("found: {path} is not on disk; #{id} falls back to normal recipe"));
        return None;
    }
    let height = if keep_line_height && recipe.height > 0.0 { recipe.height } else { mix_height(mix) };
    Some(found_recipe(mix, height))
}

fn file_exists(file: &str) -> bool {
    std::path::Path::new(&asset_root()).join(file).exists()
}

fn warn_once(msg: String) {
    static SEEN: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    if SEEN.get_or_init(Default::default).lock().unwrap().insert(msg.clone()) {
        warn!("{msg}");
    }
}

/// Runtime entry point at spawn and look redraw: returns the swapped char-found recipe when
/// `LIVING_GAME_FOUND` matches `id` and its GLB exists on disk, else `None`.
pub fn apply(session: &Session, id: u32, mine: bool, recipe: &Recipe) -> Option<Recipe> {
    let spec = spec()?;
    override_recipe(spec, session, id, mine, recipe, file_exists, warn_once)
}

/// Found recipes to prewarm under the loading cover for `spec`, filtered to files present on disk.
pub fn prewarm_recipes_with(spec: &Spec, exists: impl Fn(&str) -> bool) -> Vec<Recipe> {
    let mut mixes: BTreeSet<&'static str> = BTreeSet::new();
    if let Some(m) = spec.me {
        mixes.insert(m);
    }
    for &m in spec.ids.values() {
        mixes.insert(m);
    }
    if spec.residents > 0 {
        for &m in &MIXES {
            mixes.insert(m);
        }
    }
    mixes
        .into_iter()
        .filter(|m| exists(&file_for(m)))
        .map(|m| found_recipe(m, mix_height(m)))
        .collect()
}

/// Runtime entry point for `loading::prewarm`: empty when `LIVING_GAME_FOUND` is unset.
pub fn prewarm_recipes() -> Vec<Recipe> {
    match spec() {
        Some(s) => prewarm_recipes_with(s, file_exists),
        None => Vec::new(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dummy_recipe(height: f32) -> Recipe {
        Recipe {
            name: "lk_test".into(),
            base: "lookdev/vroid-Sendagaya_Shino.glb".into(),
            height,
            proportions: Proportions { build: 1.15, ..Proportions::default() },
            colors: Colors { hair: Some("#222222".into()), ..Colors::default() },
            outfit: BTreeMap::from([("head".into(), "cap".into())]),
            identity: BTreeMap::from([("jaw_width".into(), 0.4)]),
            person: None,
        }
    }

    #[test]
    fn parse_valid_specs_and_whitespace() {
        let (empty, w) = Spec::parse("");
        assert!(!empty.is_active());
        assert!(w.is_empty());

        let (s, w) = Spec::parse(" me = woman , residents = 3 , 42 = elder , 7 = child ");
        assert!(w.is_empty(), "unexpected warnings: {w:?}");
        assert_eq!(s.me, Some("woman"));
        assert_eq!(s.residents, 3);
        assert_eq!(s.ids.get(&42), Some(&"elder"));
        assert_eq!(s.ids.get(&7), Some(&"child"));
        assert_eq!(s.ids.len(), 2);
        assert!(s.is_active());

        // All five mixes are accepted.
        for mix in MIXES {
            let (one, w) = Spec::parse(&format!("me={mix}"));
            assert!(w.is_empty());
            assert_eq!(one.me, Some(mix));
        }
    }

    #[test]
    fn parse_malformed_entries_warns_and_keeps_valid_ones() {
        let (s, w) = Spec::parse("bogus,me=goblin,residents=-2,12=dragon,foo=man,,me=man,9=base");
        assert_eq!(w.len(), 6, "warnings: {w:?}");
        assert_eq!(s.me, Some("man"));
        assert_eq!(s.residents, 0);
        assert_eq!(s.ids.get(&9), Some(&"base"));
        assert_eq!(s.ids.len(), 1);

        let (bad, w) = Spec::parse("totally_broken");
        assert!(!bad.is_active());
        assert_eq!(w.len(), 1);
    }

    #[test]
    fn residents_selects_in_stable_ascending_id_order() {
        let (spec, _) = Spec::parse("me=woman,residents=3,5=elder");
        let mut session = Session::default();
        // Unsorted candidates; #5 is already explicit so it doesn't consume a resident slot.
        session.select_residents(
            &spec,
            &[
                (20, Some("adult-m-a"), 3),
                (5, Some("elder-f-a"), 4),
                (12, Some("child-u-b"), 1),
                (18, Some("elder-m-c"), 4),
                (14, Some("adult-f-a"), 3),
            ],
        );
        assert!(!session.need_more(&spec));
        assert_eq!(session.assigned_mix(12), Some("child"));
        assert_eq!(session.assigned_mix(14), Some("woman"));
        assert_eq!(session.assigned_mix(18), Some("elder"));
        assert_eq!(session.assigned_mix(20), None);
        assert_eq!(session.assigned_mix(5), None);

        // A lower id arriving later does not displace already chosen residents.
        session.select_residents(&spec, &[(1, Some("adult-m-b"), 3)]);
        assert_eq!(session.assigned_mix(1), None);
        assert_eq!(session.assigned_mix(12), Some("child"));
    }

    #[test]
    fn override_swaps_recipe_with_default_proportions_and_colors() {
        let (spec, _) = Spec::parse("me=woman,residents=2,99=man");
        let mut session = Session::default();
        session.select_residents(&spec, &[(10, Some("elder-m-a"), 4), (11, None, 3)]);

        let normal = dummy_recipe(1.63);
        let mut warns = Vec::new();

        // Player uses me=woman with mix height, default proportions/colors, person=None.
        let r_me = override_recipe(&spec, &session, 1, true, &normal, |_| true, |w| warns.push(w)).unwrap();
        assert_eq!(r_me.base, "lookdev/found/woman.glb");
        assert_eq!(r_me.height, mix_height("woman"));
        assert_eq!(r_me.proportions, Proportions::default());
        assert_eq!(r_me.colors, Colors::default());
        assert!(r_me.outfit.is_empty());
        assert!(r_me.identity.is_empty());
        assert!(r_me.person.is_none());

        // Matched resident keeps the line's height (1.63 m).
        let r_res = override_recipe(&spec, &session, 10, false, &normal, |_| true, |w| warns.push(w)).unwrap();
        assert_eq!(r_res.base, "lookdev/found/elder.glb");
        assert_eq!(r_res.height, 1.63);

        // Explicit entity id override uses mix height.
        let r_id = override_recipe(&spec, &session, 99, false, &normal, |_| true, |w| warns.push(w)).unwrap();
        assert_eq!(r_id.base, "lookdev/found/man.glb");
        assert_eq!(r_id.height, mix_height("man"));

        // Unmatched resident stays None.
        assert!(override_recipe(&spec, &session, 50, false, &normal, |_| true, |w| warns.push(w)).is_none());
        assert!(warns.is_empty());
    }

    #[test]
    fn missing_file_warns_and_falls_back_to_normal_recipe() {
        let (spec, _) = Spec::parse("me=woman");
        let session = Session::default();
        let normal = dummy_recipe(1.70);
        let mut warns = Vec::new();
        let out = override_recipe(&spec, &session, 1, true, &normal, |_| false, |w| warns.push(w));
        assert!(out.is_none());
        assert_eq!(warns.len(), 1);
        assert!(warns[0].contains("lookdev/found/woman.glb"), "{}", warns[0]);
    }

    #[test]
    fn prewarm_recipes_lists_only_existing_referenced_mixes() {
        let (spec, _) = Spec::parse("me=woman,7=child");
        let got = prewarm_recipes_with(&spec, |p| p.ends_with("woman.glb"));
        assert_eq!(got.len(), 1);
        assert_eq!(got[0].base, "lookdev/found/woman.glb");

        let (res_spec, _) = Spec::parse("residents=2");
        let all = prewarm_recipes_with(&res_spec, |_| true);
        assert_eq!(all.len(), MIXES.len());
    }

    #[test]
    fn is_found_file_matches_only_found_dir() {
        assert!(is_found_file("lookdev/found/child.glb"));
        assert!(is_found_file("lookdev/found/base.glb"));
        assert!(!is_found_file("lookdev/types/child-u-b.glb"));
        assert!(!is_found_file("lookdev/anim/own-clips.glb"));
        assert!(!is_found_file("lookdev/vroid-Sendagaya_Shino.glb"));
        assert!(!is_found_file("lookdev/found_other/child.glb"));
    }

    #[test]
    fn hips_scale_and_stride_match_found_mix_hierarchies() {
        let found_doc = |fh_scale: f64, arm_scale: Option<f64>, hips_own_scale: Option<f64>| {
            let mut arm = serde_json::json!({"name": "Armature", "children": [1]});
            if let Some(s) = arm_scale {
                arm["scale"] = serde_json::json!([s, s, s]);
            }
            let mut hips = serde_json::json!({"name": "J_Bip_C_Hips"});
            if let Some(s) = hips_own_scale {
                hips["scale"] = serde_json::json!([s, s, s]);
            }
            serde_json::json!({
                "nodes": [
                    {"name": "Foundation height", "scale": [fh_scale, fh_scale, fh_scale], "children": [2]},
                    {"name": "Root", "children": [3]},
                    arm,
                    hips
                ]
            })
        };

        // Shared clip file figure height (`own-clips.glb`, unscaled file units).
        let clips_height = 1.8102305_f32;

        // `child`: Foundation height 0.7021226 × Armature 0.83 = 0.5827617 (reciprocal 1/0.83 on
        // `J_Bip_C_Hips` is NOT included). At 1.20 m with 1.2169 m haired mesh span, stride ≈ 0.594.
        let child_doc = found_doc(0.7021226, Some(0.83), Some(1.0 / 0.83));
        let child_hips = hips_scale_from_json(&child_doc);
        assert!((child_hips - 0.5827617).abs() < 1e-5, "child hips_scale={child_hips}");
        let child_stride = stride(1.20 / 1.2169, child_hips, clips_height);
        assert!((child_stride - 0.5944).abs() < 0.002, "child stride={child_stride}");

        // Adult mixes have Armature scale 1.0 and only `"Foundation height"` scales hips travel.
        let cases = [
            ("woman", 0.9264840_f64, 1.67 / 1.6781_f32, 0.9538_f32),
            ("base", 0.9986055_f64, 1.80 / 1.8148_f32, 1.0245_f32),
            ("man", 1.0381855_f64, 1.86 / 1.8724_f32, 1.0668_f32),
            ("elder", 0.9705755_f64, 1.70 / 1.7000_f32, 1.0040_f32),
        ];
        for (name, fh, root_k, want) in cases {
            let doc = found_doc(fh, None, None);
            let hs = hips_scale_from_json(&doc);
            assert!((hs - fh as f32).abs() < 1e-5, "{name} hips_scale={hs}");
            let got = stride(root_k, hs, clips_height);
            assert!((got - want).abs() < 0.002, "{name} stride={got}, want {want}");
        }

        // Unscaled / missing nodes default to 1.0.
        assert_eq!(hips_scale_from_json(&serde_json::json!({})), 1.0);
        assert_eq!(hips_scale_from_json(&serde_json::json!({"nodes": [{"name": "J_Bip_C_Hips"}]})), 1.0);
    }
}
