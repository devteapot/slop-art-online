//! The first load, behind a plain cover (look-dev's island and connected play).
//!
//! Bevy 0.20 creates render pipelines synchronously on macOS (`bevy_render`'s
//! `create_pipeline_task` blocks there), inside the render set of the frame that first draws a
//! new material, mesh layout or pass. Each one composes its WESL, writes MSL and has Metal
//! compile it: tens of milliseconds warm, up to seconds while Metal's own shader cache is cold.
//! The first view of the island needs about a hundred, so the first load is a run of frames of
//! 0.1–3 s that can't be spread without patching Bevy. They happen here, under a cover in the
//! sky's colour with one line of text, instead of in front of you. The island's land generates on
//! a worker thread meanwhile (`envs::switch`, `live::land`).
//!
//! The cover lifts when the island and your character are in, every chunk in reach has its ground
//! and things and nothing waits to spawn, and no pipeline was created for [`QUIET_S`] s (the render
//! world counts them into [`Pipelines`]); it fades over [`FADE_S`]. It lifts after [`MAX_S`]
//! whatever happens, unless connected play never got through or the world is still being made
//! (staged genesis, `genesis.rs`): then it says "Preparing the world…", the step, the steps and
//! the step's label over a bar, and stays until you are in. Only the first load is covered: later arrivals stream in budgeted
//! (`island.rs`).
//!
//! **Prewarm.** Under the cover, a cluster of throwaway characters at the arrival point wears
//! every outfit piece of every base between them ([`crate::characters::Recipe::every_piece`]),
//! so the character variants a walk would meet later (a piece with its own vertex layout made a
//! 300 ms frame 2 km into `road:town>village3`) compile now. They go when the cover lifts. The tour, routes and the headless script's `ready` wait for it, so photographs
//! and route frame times never include it. The asset view has no cover.
//!
//! Beside them ([`scenery`], pipeline-prewarm) stand what play draws later in a pipeline the
//! first view lacks: a structure in the shared vertex-colour toon with a thing's outline (a
//! fallen fighter's remains: 144–270 ms when the first one came into sight on a cold Metal
//! cache), a fire's emissive flame, the combat effects' alpha and additive blends (670 ms at a
//! battle's first blow) and a heard sound's mark. The composed people include one wearing every
//! kind of mesh the look book holds that the perceived looks lack (`LookBook::covering_kinds`:
//! a braid's skinned cloth without UVs cost 323 ms when a battle's fighters arrived). The prewarm
//! people ([`Prewarm`]) draw their full and far models at once, outside the near-model cap, and
//! cast shadows and keep their outlines whatever their distance from the camera, which on a cold
//! load is still easing in over multi-second frames (pipeline-prewarm-2: the braid's shadow and
//! outline, 81 + 73 ms when a cold run's fighters arrived). They and the scenery stand at the
//! world's arrival point, but a returning player's character, and so the camera, can be anywhere:
//! their meshes ([`PrewarmMesh`]) are drawn without frustum culling, in every view wherever they
//! stand (pipeline-prewarm-3: on Cullet, 3 of 4 loads had drawn none of them in the camera's
//! view). Every distinct world-object mesh+material variant in the current world's envs and kits
//! (`Island::world_variants`: double-sided, vertex colour, alpha modes, normal maps) is also
//! synthesized plain and dither-faded under the cover, plus water, and newly spawned `Model`s stay
//! hidden until `lookdev::convert` has replaced their glTF `StandardMaterial` (pipeline-prewarm-4:
//! a 380 m teleport into Cullet plaza otherwise flashed `envs/cullet/lamp/lamp.glb` raw for one
//! frame and compiled 5 pipelines after the cover). Find what is still missing with
//! `LIVING_GAME_PERF=hitch,pipedefs`: every `pipelines:`
//! line after "the first view is in" is one, and its `pipedefs:` lines say which mesh and
//! material; `prewarmseen` says which prewarm meshes the camera never drew under the cover.
//!
//! Only the settings of the session's start are prewarmed. A pipeline is keyed by its view too,
//! so changing the light (Classic, Look-dev) or the render scale in play compiles what the new
//! setting draws in the frames after the change, once per session: a stall the player asked
//! for, in the settings window, accepted rather than prewarming every setting's variants.

use bevy::prelude::*;
use bevy::render::render_resource::PipelineCache;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

/// The cover lifts once no pipeline was created for this long (s).
const QUIET_S: f32 = 0.75;
/// It lifts after this whatever else (s).
const MAX_S: f32 = 30.0;
/// Its fade (s).
const FADE_S: f32 = 0.35;

/// A prewarm person: drawn with its full and far models at once, outside the near-model cap
/// (`lookdev::far_models`), so both models' pipelines compile under the cover.
#[derive(Component)]
pub struct Prewarm;

/// A mesh of a prewarm person or of the prewarm scenery ([`mark_meshes`]): its outline is drawn
/// at any distance from the camera (`style::fog_outlines`), and it is drawn in every view
/// whatever the view's frustum (`NoFrustumCulling`).
#[derive(Component)]
pub struct PrewarmMesh;

/// Mark the prewarm people's and scenery's meshes as they come in (their scenes spawn over later
/// frames). They stand at the world's arrival point, but a returning player's character, and so
/// the camera, can be anywhere: on a Cullet world 3 of 4 loads drew none of the 336–626 prewarm
/// meshes in the camera's view, only in the sun's cascades, and their colour, normal and outline
/// pipelines compiled in play when people came into view (pipeline-prewarm-3,
/// `LIVING_GAME_PERF=prewarmseen`). Drawn without frustum culling they compile in every view
/// wherever they stand.
fn mark_meshes(mut commands: Commands, loading: Res<Loading>, children: Query<&Children>, meshes: Query<(), (With<Mesh3d>, Without<PrewarmMesh>)>) {
    for &e in loading.prewarm.iter().flatten().chain(loading.scenery.iter().flatten()) {
        for d in std::iter::once(e).chain(children.iter_descendants(e)) {
            if meshes.contains(d) {
                commands.entity(d).insert((PrewarmMesh, bevy::camera::visibility::NoFrustumCulling));
            }
        }
    }
}

/// `LIVING_GAME_PERF=prewarmseen`: whether each prewarm person's and thing's mesh was ever among
/// the play camera's visible meshes under the cover, reported once when it lifts. A mesh the
/// camera never drew compiled its shadow pass at most, and left its colour, normal and outline
/// pipelines to play (`pipedefs:` lines "after the cover"). Lines: per prewarm person (recipe
/// base, faded or not) and for the scenery, the meshes never drawn by name and attributes.
#[allow(clippy::type_complexity)]
fn seen(
    loading: Res<Loading>,
    cams: Query<&bevy::camera::visibility::VisibleEntities, With<Camera3d>>,
    marked: Query<(Entity, &Mesh3d, Option<&Name>, Option<&InheritedVisibility>), With<PrewarmMesh>>,
    parents: Query<&ChildOf>,
    people: Query<(&crate::characters::Character, Has<crate::fade::Fade>), With<Prewarm>>,
    meshes: Res<Assets<Mesh>>,
    mut log: Local<(std::collections::HashMap<Entity, (String, String, bool)>, bool)>,
) {
    if log.1 || !crate::perf::has("prewarmseen") {
        return;
    }
    let lifted = crate::perf::LIFTED.load(Ordering::Relaxed);
    if !lifted {
        let drawn: std::collections::HashSet<Entity> = cams.iter().flat_map(|v| v.get(std::any::TypeId::of::<Mesh3d>()).iter().copied()).collect();
        for (e, mesh, name, shown) in &marked {
            let person = parents.iter_ancestors(e).find_map(|a| people.get(a).ok().map(|p| (a, p)));
            let entry = log.0.entry(e).or_insert_with(|| {
                let who = person.map_or("scenery".into(), |(root, (c, faded))| format!("{root:?} {}{}", c.recipe.base, if faded { " faded" } else { "" }));
                let attrs = meshes.get(&mesh.0).map_or("?".into(), |m| {
                    let a: Vec<String> = m.attributes().map(|(a, _)| a.name.to_string()).collect();
                    format!("{}{}", a.join(" "), if m.has_morph_targets() { " +morph" } else { "" })
                });
                (who, format!("{} [{attrs}]", name.map_or("?", |n| n.as_str())), false)
            });
            entry.2 |= drawn.contains(&e) && shown.is_none_or(|v| v.get());
        }
        return;
    }
    log.1 = true;
    if loading.prewarm.is_none() {
        return;
    }
    let mut by: std::collections::BTreeMap<String, (usize, usize, Vec<String>)> = Default::default();
    for (who, what, drawn) in log.0.values() {
        let b = by.entry(who.clone()).or_default();
        b.0 += 1;
        if !drawn {
            b.1 += 1;
            b.2.push(what.clone());
        }
    }
    let never: usize = by.values().map(|b| b.1).sum();
    info!("prewarmseen: {} prewarm meshes, {never} never in the camera's view under the cover", log.0.len());
    for (k, (n, missed, what)) in by {
        if missed > 0 {
            info!("prewarmseen: {k}: {missed} of {n} never drawn: {}", what.join(", "));
        }
    }
}

/// Pipelines the render world has created (written there each frame).
#[derive(Resource, Clone, Default)]
pub struct Pipelines(pub Arc<AtomicUsize>);

#[derive(Resource)]
pub struct Loading {
    /// When the cover started fading (elapsed s), once everything is in.
    fading: Option<f32>,
    /// The pipeline count last seen, and since when it held.
    pipelines: (usize, f32),
    pub done: bool,
    /// The prewarm characters, once spawned.
    prewarm: Option<Vec<Entity>>,
    /// The prewarm scenery and effects, once spawned ([`scenery`]).
    scenery: Option<Vec<Entity>>,
    /// What the cover says now: its title, its detail line and its bar's share (shown while the
    /// world is being made), for the UI dump.
    pub cover: (String, String, Option<f32>),
}

impl Loading {
    /// Whether scripted shots and routes may go (the cover is gone, or there is none).
    pub fn clear(loading: Option<&Loading>) -> bool {
        loading.is_none_or(|l| l.done)
    }
}

#[derive(Component)]
struct Cover;

/// The cover's second line: why the world can't be reached, and when it is tried again.
#[derive(Component)]
struct CoverDetail;

/// The cover's bar (shown while the world is being made) and its fill.
#[derive(Component)]
struct CoverBar;
#[derive(Component)]
struct CoverFill;

/// The bar's width (UI px).
const BAR_W: f32 = 320.0;

pub struct LoadingPlugin;

impl Plugin for LoadingPlugin {
    fn build(&self, app: &mut App) {
        let count = Pipelines::default();
        app.insert_resource(count.clone())
            .insert_resource(Loading { fading: None, pipelines: (0, 0.0), done: false, prewarm: None, scenery: None, cover: ("Arriving…".into(), String::new(), None) })
            .add_systems(Startup, spawn)
            .add_systems(Update, (prewarm, scenery, mark_meshes, seen))
            .add_systems(Update, status)
            .add_systems(Last, lift);
        if let Some(render) = app.get_sub_app_mut(bevy::render::RenderApp) {
            render.insert_resource(count).add_systems(bevy::render::Render, counted.after(bevy::render::RenderSystems::Render));
        }
    }
}

fn counted(cache: Res<PipelineCache>, count: Res<Pipelines>) {
    count.0.store(cache.pipelines().count(), Ordering::Relaxed);
}

fn spawn(mut commands: Commands, assets: Res<AssetServer>) {
    let font = TextFont { font: bevy::text::FontSource::Handle(assets.load("ui/fonts/Nunito-Variable.ttf")), font_size: bevy::text::FontSize::Px(22.0), ..default() };
    commands
        .spawn((
            Cover,
            Node { width: percent(100), height: percent(100), position_type: PositionType::Absolute, align_items: AlignItems::End, justify_content: JustifyContent::Center, padding: UiRect::bottom(percent(12)), ..default() },
            BackgroundColor(crate::camera::SKY),
            GlobalZIndex(i32::MAX),
        ))
        .with_children(|c| {
            c.spawn(Node { flex_direction: FlexDirection::Column, align_items: AlignItems::Center, row_gap: px(8), ..default() }).with_children(|col| {
                col.spawn((Text::new("Arriving…"), font.clone(), TextColor(Color::srgba(1.0, 1.0, 1.0, 0.95)), TextShadow::default()));
                col.spawn((CoverDetail, Text::new(""), TextFont { font_size: bevy::text::FontSize::Px(15.0), ..font }, TextColor(Color::srgba(1.0, 1.0, 1.0, 0.9)), TextShadow::default(), TextLayout::justify(Justify::Center)));
                // How far the world's making is: a plain track and its fill, in the cover's own
                // white (no theme loads before the first view).
                col.spawn((
                    CoverBar,
                    Node { display: Display::None, width: px(BAR_W), height: px(6), margin: UiRect::top(px(6)), border_radius: BorderRadius::all(px(3)), overflow: Overflow::clip(), ..default() },
                    BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.22)),
                ))
                .with_children(|bar| {
                    bar.spawn((CoverFill, Node { width: px(0), height: percent(100), border_radius: BorderRadius::all(px(3)), ..default() }, BackgroundColor(Color::srgba(1.0, 1.0, 1.0, 0.85))));
                });
            });
        });
}

/// What the cover says while connected play has never got through: the server and why, and when
/// it is tried again (play-test 1: "Arriving…" stayed up forever with nothing said).
#[allow(clippy::too_many_arguments)]
fn status(
    net: Option<NonSend<crate::net::Net>>,
    time: Res<Time>,
    island: Option<Res<crate::island::Island>>,
    target: Res<crate::controls::Target>,
    covers: Query<Entity, With<Cover>>,
    children: Query<&Children>,
    mut texts: Query<(&mut Text, Has<CoverDetail>)>,
    mut bars: Query<&mut Node, (With<CoverBar>, Without<CoverFill>)>,
    mut fills: Query<&mut Node, (With<CoverFill>, Without<CoverBar>)>,
    mut loading: ResMut<Loading>,
) {
    let Some(net) = net.filter(|_| !crate::lookdev::enabled()) else { return };
    // Where the first load is, under "Arriving…": the world reached, the land drawn, then me.
    let stage = if net.status != crate::net::Status::Live {
        "Reaching the world"
    } else if island.is_none() {
        "Shaping the land"
    } else if target.0.is_none() || island.as_ref().is_some_and(|i| !i.settled()) {
        "Finding your way in"
    } else {
        ""
    };
    // The world is still being made (staged genesis): how far, over a bar.
    let preparing = net.genesis.text(time.elapsed_secs_f64());
    let share = preparing.as_ref().map(|_| net.genesis.bar);
    let (title, detail) = if let Some(t) = preparing {
        t
    } else if net.ever_live || net.attempts == 0 {
        ("Arriving…".to_string(), stage.to_string())
    } else if net.status == crate::net::Status::Offline {
        let why = if net.detail.contains("refused") || net.detail.contains("Connect") { "the server isn't answering".to_string() } else { net.detail.chars().take(90).collect() };
        let wait = (net.retry_at - time.elapsed_secs_f64()).max(0.0).ceil() as u32;
        ("Can't reach the world".to_string(), format!("{} · {}\n{why} · trying again {}", net.server, net.db, if wait > 0 { format!("in {wait} s (attempt {})", net.attempts) } else { "now".into() }))
    } else {
        ("Arriving…".to_string(), if net.attempts > 1 { format!("Connecting to {} · {} (attempt {})", net.server, net.db, net.attempts) } else { String::new() })
    };
    for cover in &covers {
        for c in children.iter_descendants(cover) {
            if let Ok((mut t, is_detail)) = texts.get_mut(c) {
                let want = if is_detail { &detail } else { &title };
                if &t.0 != want {
                    t.0 = want.clone();
                }
            }
        }
    }
    let display = if share.is_some() { Display::Flex } else { Display::None };
    for mut n in &mut bars {
        if n.display != display {
            n.display = display;
        }
    }
    let width = px(BAR_W * share.unwrap_or(0.0));
    for mut n in &mut fills {
        if n.width != width {
            n.width = width;
        }
    }
    if loading.cover.0 != title || loading.cover.1 != detail || loading.cover.2 != share {
        loading.cover = (title, detail, share);
    }
}

/// Spawn the prewarm characters once the island is there, packed round its arrival point (in the
/// camera's view and its shadow cascades).
///
/// With them, composed people for the looks the first view will show, so no composed material or
/// mesh layout is first drawn when someone comes into sight: the fewest lines that wear every type
/// and style file of the keys perceived when the cover is up (connected: `seen_characters`,
/// waiting up to [`LOOKS_WAIT_S`] for the rows; offline and in look-dev: the book's decor, which
/// the island's background people wear). Not the whole book: every file a prewarm loads stays
/// resident for the session (`characters::kept`), and the whole book's (64 people, 101 files)
/// held 140 MiB more GPU textures and peaked 700 MiB higher (look-1, Cullet).
/// `LIVING_GAME_PERF=nolooks` leaves them out, to measure the first-sight hitch.
///
/// The VRoid bases with every outfit piece (`Recipe::every_piece`) only when someone will fall
/// back to one (prewarm-worn-1): a world without looks (Brackenford, a world made before them),
/// offline and in look-dev, no book or composing off, or a person perceived with no look or a key
/// the book lacks. With every person in sight composed, none: their two files alone held about
/// 100 MiB of CPU meshes on a composed Cullet (`LIVING_GAME_PERF=meshfiles`). A VRoid person who
/// comes later loads the base then, a first-sight hitch. The player's own look is among the
/// perceived (`seen_characters` holds mine).
fn prewarm(mut commands: Commands, assets: Res<AssetServer>, island: Option<Res<crate::island::Island>>, mut loading: ResMut<Loading>, net: Option<NonSend<crate::net::Net>>, time: Res<Time>, mut since: Local<Option<f32>>) {
    if loading.prewarm.is_some() || loading.done || !crate::characters::available() {
        return;
    }
    let Some(island) = island else { return };
    let book = crate::characters::book::book().filter(|_| crate::characters::compose::enabled() && !crate::perf::has("nolooks"));
    let conn = net.as_ref().and_then(|n| n.conn.as_ref());
    let (keys, fallback): (Vec<String>, Fallback) = match conn {
        Some(conn) => {
            let people: Vec<String> = crate::net::characters(conn).into_iter().filter(|c| c.kind == "person").map(|c| c.look).collect();
            let mut keys: Vec<String> = people.iter().filter(|k| !k.is_empty()).cloned().collect();
            keys.sort();
            keys.dedup();
            // The rows come with the subscription; a world without looks has none to wait for.
            let started = *since.get_or_insert(time.elapsed_secs());
            let looks_world = !crate::characters::seen::world_generation(conn).is_empty();
            if book.is_some() && looks_world && keys.is_empty() && time.elapsed_secs() - started < LOOKS_WAIT_S {
                return;
            }
            let fallback = Fallback::of(book.is_some(), looks_world, &people, |k| book.is_some_and(|b| b.recipe(k).is_ok()));
            (keys, fallback)
        }
        None => (book.map(|b| b.decor.clone()).unwrap_or_default(), Fallback::Offline),
    };
    // `LIVING_GAME_PERF=prewarmall`: the bases always, as before (to measure).
    let fallback = if fallback == Fallback::None && crate::perf::has("prewarmall") { Fallback::Asked } else { fallback };
    let mut recipes = if fallback == Fallback::None { Vec::new() } else { crate::characters::Recipe::every_piece() };
    let n_bases = recipes.len();
    // With them, the lines that draw every other kind of mesh the book holds (`covering_kinds`).
    let (looks, n_kinds): (Vec<crate::characters::Recipe>, usize) = match book {
        Some(b) if !keys.is_empty() => {
            let worn = b.covering(&keys);
            let kinds = b.covering_kinds(&worn);
            (worn.iter().chain(&kinds).filter_map(|k| b.recipe(k).ok()).collect(), kinds.len())
        }
        _ => (Vec::new(), 0),
    };
    let n_looks = looks.len();
    let mut looks = looks;
    let found = crate::characters::found::prewarm_recipes();
    let n_found = found.len();
    looks.extend(found);
    // Connected, every person who comes into sight fades in (`live.rs`): their meshes carry the
    // dither (`fade.rs`), pipelines of their own. The island's background people don't. So the
    // composed lines are drawn both ways (the braid's cloth came in a fading fighter's dither
    // variant only, pipeline-prewarm).
    let faded: Vec<crate::characters::Recipe> = if conn.is_some() { looks.clone() } else { Vec::new() };
    let n_faded = faded.len();
    recipes.extend(looks);
    let plain = recipes.len();
    recipes.extend(faded);
    let at = island.start;
    let spawned = recipes
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let a = i as f32 * 2.4;
            let p = at + Vec2::new(a.cos(), a.sin()) * (1.2 + 0.25 * i as f32);
            let e = crate::characters::spawn(&mut commands, &assets, r, Vec3::new(p.x, island.height(p.x, p.y), p.y), a);
            commands.entity(e).insert(Prewarm);
            if i >= plain {
                commands.entity(e).insert(crate::fade::Fade::shown());
            }
            e
        })
        .collect::<Vec<_>>();
    let found_note = if n_found > 0 { format!(", {n_found} char-found") } else { String::new() };
    info!("loading: {} prewarm characters ({n_looks} composed, every type and style file of the {} looks perceived and {n_kinds} for the book's other kinds of mesh{found_note}, {n_faded} of them again fading; {n_bases} on VRoid bases wearing every outfit piece: {})", spawned.len(), keys.len(), fallback.why());
    loading.prewarm = Some(spawned);
}

/// Synthesize a tiny one-triangle mesh carrying the exact vertex attributes of a world-object
/// variant (`island::WorldVariant`), so Bevy specializes the same vertex layout without loading
/// the kit's full GLB files.
pub(crate) fn world_variant_mesh(v: crate::island::WorldVariant) -> Mesh {
    let mut mesh = Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default())
        .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.1, 0.0]])
        .with_inserted_indices(bevy::mesh::Indices::U32(vec![0, 1, 2]));
    if v.normal {
        mesh.insert_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3]);
    }
    if v.color {
        mesh.insert_attribute(Mesh::ATTRIBUTE_COLOR, vec![[1.0, 1.0, 1.0, 1.0]; 3]);
    }
    if v.uv0 {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_0, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
    }
    if v.uv1 {
        mesh.insert_attribute(Mesh::ATTRIBUTE_UV_1, vec![[0.0, 0.0], [1.0, 0.0], [0.0, 1.0]]);
    }
    if v.tangent {
        mesh.insert_attribute(Mesh::ATTRIBUTE_TANGENT, vec![[1.0, 0.0, 0.0, 1.0]; 3]);
    }
    if v.outline {
        crate::style::outline_normals(&mut mesh);
    }
    mesh
}

fn flat_normal_image() -> Image {
    use bevy::render::render_resource::{Extent3d, TextureDimension, TextureFormat};
    Image::new(
        Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        TextureDimension::D2,
        vec![128, 128, 255, 255],
        TextureFormat::Rgba8Unorm,
        bevy::asset::RenderAssetUsages::default(),
    )
}

fn world_variant_toon(
    v: crate::island::WorldVariant,
    style: &crate::style::Style,
    detail: Option<&crate::style::DetailLayers>,
    images: &mut Assets<Image>,
    flat_normal: &mut Option<Handle<Image>>,
) -> crate::style::Toon {
    let base = StandardMaterial {
        base_color: Color::WHITE,
        perceptual_roughness: 0.85,
        double_sided: v.double_sided,
        cull_mode: (!v.double_sided).then_some(bevy::render::render_resource::Face::Back),
        alpha_mode: match v.alpha {
            crate::island::AlphaKind::Opaque => AlphaMode::Opaque,
            crate::island::AlphaKind::Mask => AlphaMode::Mask(0.5),
            crate::island::AlphaKind::Blend => AlphaMode::Blend,
        },
        unlit: v.unlit,
        normal_map_texture: v.normal_map.then(|| flat_normal.get_or_insert_with(|| images.add(flat_normal_image())).clone()),
        ..default()
    };
    let mut toon = style.toon(base);
    if !v.textured {
        if let Some(layers) = detail {
            crate::style::with_detail(&mut toon, layers);
        }
    }
    toon
}

/// Spawn the prewarm scenery and effects once the island is there, beside its arrival point:
/// what play draws later in a material, mesh layout or blend the first view lacks (see the
/// module's doc). Every distinct mesh+material variant in the current world's envs and kits
/// (`Island::world_variants`: double-sided, vertex colour, alpha modes, normal maps) is spawned
/// both plain (for `world::things` kit models) and dither-faded (for `island::stream` and
/// `live::lots`), plus a tiny water triangle for inland loads. `LIVING_GAME_PERF=noscenewarm`
/// leaves them out, to measure the first-sight hitch.
#[allow(clippy::too_many_arguments)]
fn scenery(
    mut commands: Commands,
    island: Option<Res<crate::island::Island>>,
    mut loading: ResMut<Loading>,
    mut meshes: ResMut<Assets<Mesh>>,
    mut toons: ResMut<Assets<crate::style::Toon>>,
    mut palette: ResMut<crate::world::Palette>,
    style: Res<crate::style::Style>,
    detail: Option<Res<crate::style::DetailLayers>>,
    mut images: ResMut<Assets<Image>>,
    fx: Option<Res<crate::vfx::Assets3>>,
    marks: Option<Res<crate::heardmark::HeardMarks>>,
    mut mats: ResMut<Assets<StandardMaterial>>,
) {
    if loading.scenery.is_some() || loading.done || crate::perf::has("noscenewarm") {
        return;
    }
    let Some(island) = island else { return };
    let p = island.start + Vec2::new(-1.6, 1.4);
    let at = Vec3::new(p.x, island.height(p.x, p.y), p.y);
    let mut spawned = crate::world::prewarm(&mut commands, &mut meshes, &mut toons, &mut palette, &style, at);
    // Enumerate every world-object mesh+material variant in the current world's envs and kits
    // (double-sided, vertex colour, alpha modes, etc.), both plain and dither-faded, so moving or
    // teleporting into a different biome or settlement compiles no world-object pipeline after the
    // cover (pipeline-prewarm-4).
    let variants = island.world_variants();
    let mut flat_normal = None;
    let stencil = !crate::perf::has("nostencil");
    for (i, v) in variants.iter().copied().enumerate() {
        let mesh = meshes.add(world_variant_mesh(v));
        let mat = toons.add(world_variant_toon(v, &style, detail.as_deref(), &mut images, &mut flat_normal));
        let tag = format!("world-variant-{i}-{}-{:?}", if v.double_sided { "ds" } else { "cs" }, v.alpha);
        for faded in [false, true] {
            let name = if faded { format!("{tag}-faded") } else { tag.clone() };
            let mut ec = commands.spawn((
                Name::new(name),
                Mesh3d(mesh.clone()),
                MeshMaterial3d(mat.clone()),
                Transform::from_translation(at + Vec3::new(0.2 * i as f32, 0.1, if faded { 0.2 } else { 0.0 })),
                PrewarmMesh,
                bevy::camera::visibility::NoFrustumCulling,
            ));
            if v.outline {
                ec.insert(crate::style::outline(crate::style::Outlined::Thing, &style));
            } else if stencil {
                ec.insert(crate::style::stencil());
            }
            if faded {
                ec.insert(crate::fade::Fade::shown());
            }
            spawned.push(ec.id());
        }
    }
    // Water (for inland loads where no river, lake or sea chunk is in reach under the cover).
    let water = meshes.add(
        Mesh::new(bevy::mesh::PrimitiveTopology::TriangleList, bevy::asset::RenderAssetUsages::default())
            .with_inserted_attribute(Mesh::ATTRIBUTE_POSITION, vec![[0.0, 0.0, 0.0], [0.1, 0.0, 0.0], [0.0, 0.0, 0.1]])
            .with_inserted_attribute(Mesh::ATTRIBUTE_NORMAL, vec![[0.0, 1.0, 0.0]; 3])
            .with_inserted_indices(bevy::mesh::Indices::U32(vec![0, 2, 1])),
    );
    spawned.push(
        commands
            .spawn((
                Name::new("world-water"),
                Mesh3d(water),
                MeshMaterial3d(palette.water.clone()),
                Transform::from_translation(at + Vec3::new(0.0, 0.05, -0.2)),
                PrewarmMesh,
                bevy::camera::visibility::NoFrustumCulling,
            ))
            .id(),
    );
    // Combat effects and heard marks only where play has them (not look-dev's island).
    if let Some(fx) = fx {
        spawned.extend(crate::vfx::prewarm(&mut commands, &fx, at));
    }
    if let Some(marks) = marks {
        spawned.push(marks.prewarm(&mut commands, &mut mats, at + Vec3::X));
    }
    info!("loading: {} prewarm things and effects ({} world variants from the world's envs)", spawned.len(), variants.len());
    loading.scenery = Some(spawned);
}

/// Why the prewarm wears the VRoid bases, or doesn't.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fallback {
    /// Every person perceived is drawn from the book: no base.
    None,
    /// People perceived with no look or a key the book lacks.
    People(usize),
    /// A world without looks: everyone is drawn on a base.
    OldWorld,
    NoBook,
    Offline,
    /// `LIVING_GAME_PERF=prewarmall`.
    Asked,
}

impl Fallback {
    /// For a connected client: whether there is a book (and composing is on), whether the world
    /// has looks, the looks of the people perceived (empty for none) and whether the book draws a
    /// key.
    fn of(book: bool, looks_world: bool, people: &[String], draws: impl Fn(&str) -> bool) -> Self {
        if !book {
            return Fallback::NoBook;
        }
        if !looks_world {
            return Fallback::OldWorld;
        }
        match people.iter().filter(|k| k.is_empty() || !draws(k)).count() {
            0 => Fallback::None,
            n => Fallback::People(n),
        }
    }

    fn why(self) -> String {
        match self {
            Fallback::None => "none, every person in sight is composed".into(),
            Fallback::People(n) => format!("{n} people in sight without a look the book has"),
            Fallback::OldWorld => "a world without looks".into(),
            Fallback::NoBook => "no look book, or composing off".into(),
            Fallback::Offline => "offline or look-dev".into(),
            Fallback::Asked => "asked for (prewarmall)".into(),
        }
    }
}

/// How long the prewarm waits for perceived people's looks before it goes without them (s).
const LOOKS_WAIT_S: f32 = 5.0;

/// Lift the cover once the first view is in and pipelines have gone quiet.
#[allow(clippy::too_many_arguments, clippy::type_complexity)]
fn lift(
    mut commands: Commands,
    mut loading: ResMut<Loading>,
    count: Res<Pipelines>,
    time: Res<bevy::time::Time<bevy::time::Real>>,
    island: Option<Res<crate::island::Island>>,
    me: Query<(), (With<crate::lookdev::Fitted>, Or<(With<crate::envs::Player>, With<crate::gait::Feet>)>)>,
    fitted: Query<(), (With<crate::lookdev::Fitted>, With<crate::characters::outfit::Dressed>)>,
    cams: Query<(Entity, Has<bevy::ui::IsDefaultUiCamera>), Or<(With<bevy::ui::IsDefaultUiCamera>, With<Camera3d>)>>,
    mut covers: Query<(Entity, &mut BackgroundColor, Option<&UiTargetCamera>), With<Cover>>,
    mut texts: Query<&mut TextColor>,
    children: Query<&Children>,
    net: Option<NonSend<crate::net::Net>>,
) {
    if loading.done {
        return;
    }
    let now = time.elapsed_secs();
    let n = count.0.load(Ordering::Relaxed);
    if n != loading.pipelines.0 {
        loading.pipelines = (n, now);
    }
    // Headless captures and scaled 3D render into an image: the cover targets the active UI camera.
    let target_cam = cams.iter().find_map(|(e, def)| def.then_some(e)).or_else(|| cams.iter().next().map(|(e, _)| e));
    if let Some(cam) = target_cam {
        for (e, _, targeted) in &covers {
            if targeted.is_none_or(|t| t.0 != cam) {
                commands.entity(e).insert(UiTargetCamera(cam));
            }
        }
    }
    let warmed = loading.prewarm.as_ref().is_none_or(|es| es.iter().all(|e| fitted.contains(*e)));
    let ready = island.as_ref().is_some_and(|i| i.settled()) && !me.is_empty() && warmed && now - loading.pipelines.1 > QUIET_S;
    // Connected play that never got through keeps its cover: it says why (`status`).
    // So does a world still being made, until I am in it.
    let stranded = net.as_ref().is_some_and(|n| !crate::lookdev::enabled() && (!n.ever_live || n.genesis.preparing()));
    if loading.fading.is_none() && (ready || (now > MAX_S && !stranded)) {
        info!("loading: the first view is in after {now:.1} s ({n} pipelines)");
        crate::perf::LIFTED.store(true, Ordering::Relaxed);
        loading.fading = Some(now);
        for e in loading.prewarm.take().unwrap_or_default().into_iter().chain(loading.scenery.take().unwrap_or_default()) {
            commands.entity(e).despawn();
        }
        loading.prewarm = Some(Vec::new());
        loading.scenery = Some(Vec::new());
    }
    let Some(t0) = loading.fading else { return };
    let a = 1.0 - ((now - t0) / FADE_S).clamp(0.0, 1.0);
    for (e, mut bg, _) in &mut covers {
        if a <= 0.0 {
            commands.entity(e).despawn();
            continue;
        }
        bg.0 = bg.0.with_alpha(a);
        for c in children.iter_descendants(e) {
            if let Ok(mut t) = texts.get_mut(c) {
                t.0 = t.0.with_alpha(0.85 * a);
            }
        }
    }
    if a <= 0.0 {
        loading.done = true;
    }
}

#[cfg(test)]
mod tests {
    use super::Fallback;

    /// The VRoid bases are prewarmed only for people who will be drawn on one.
    #[test]
    fn the_bases_are_prewarmed_only_for_people_drawn_on_them() {
        let book = |k: &str| k.starts_with("lk_");
        let all = ["lk_a".to_string(), "lk_b".to_string()];
        assert_eq!(Fallback::of(true, true, &all, book), Fallback::None);
        // No look, or a key the book lacks: drawn on a base.
        assert_eq!(Fallback::of(true, true, &["lk_a".into(), String::new()], book), Fallback::People(1));
        assert_eq!(Fallback::of(true, true, &["lk_a".into(), "other".into(), String::new()], book), Fallback::People(2));
        // A world without looks (its rows may not be in yet), or no book: always.
        assert_eq!(Fallback::of(true, false, &all, book), Fallback::OldWorld);
        assert_eq!(Fallback::of(true, false, &[], book), Fallback::OldWorld);
        assert_eq!(Fallback::of(false, true, &all, book), Fallback::NoBook);
        // Nobody in sight on a looks world: nothing to fall back for.
        assert_eq!(Fallback::of(true, true, &[], book), Fallback::None);
    }

    #[test]
    fn world_variant_meshes_carry_the_exact_vertex_layout_and_stride() {
        use crate::island::{AlphaKind, WorldVariant};
        let ds_vc = WorldVariant {
            normal: true,
            color: true,
            uv0: false,
            uv1: false,
            tangent: false,
            double_sided: true,
            alpha: AlphaKind::Opaque,
            unlit: false,
            normal_map: false,
            textured: false,
            outline: false,
        };
        let m = super::world_variant_mesh(ds_vc);
        assert_eq!(m.get_vertex_size(), 40, "POSITION (12) + NORMAL (12) + COLOR_0 (16) = 40 B");
        assert!(m.contains_attribute(bevy::prelude::Mesh::ATTRIBUTE_POSITION));
        assert!(m.contains_attribute(bevy::prelude::Mesh::ATTRIBUTE_NORMAL));
        assert!(m.contains_attribute(bevy::prelude::Mesh::ATTRIBUTE_COLOR));
        assert!(!m.contains_attribute(bevy::prelude::Mesh::ATTRIBUTE_UV_0));

        let with_outline = WorldVariant { outline: true, ..ds_vc };
        let mo = super::world_variant_mesh(with_outline);
        assert_eq!(mo.get_vertex_size(), 52, "adds 12 B _OUTLINE_NORMAL");

        let textured_uv = WorldVariant { uv0: true, tangent: true, alpha: AlphaKind::Mask, ..ds_vc };
        let mt = super::world_variant_mesh(textured_uv);
        assert_eq!(mt.get_vertex_size(), 40 + 8 + 16, "adds UV_0 (8) + TANGENT (16)");
    }
}
