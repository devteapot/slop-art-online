//! Foot IK: planted feet rest on the ground under them and stay where they came down.
//!
//! Clips are made on flat ground at the character's origin. On a slope, stairs, a terrace edge
//! or a bank the ground under each foot differs from the ground under the body, and a blend of
//! two gaits (`anim.rs`) mixes joint rotations, not foot positions, so a planted foot drifts by
//! up to a tenth of the body's speed. Each frame, after the pose is sampled and before transforms
//! propagate, for each person within [`IK_FAR`] of the camera:
//!
//! - **Contact** comes from the clips' foot-down markers (`Anim::feet`, 0–1, easing in at
//!   touchdown and out at lift-off), times how much of the legs' pose comes from clips where IK
//!   applies (`Anim::ik`: not sitting or lying), times the distance fade.
//! - **Height:** a planted foot's ankle moves by the ground under it minus the ground under the
//!   body: `Island::foot_height`, the island's ground (terraces, banks) except on a flight of
//!   stairs, where it is the tread under the foot (the ground there is the flight's ramp, up to
//!   a riser below a tread); the look-dev ground elsewhere. A foot in the air is only kept out of
//!   the ground.
//! - **Hips** follow the lower planted foot, eased: down by the deepest reach (to [`DROP_MAX`]),
//!   so the lower leg can reach the lower ground and the other knee bends more, or up (to
//!   [`RISE_MAX`]) when both feet stand higher than the ground under the body (treads).
//! - **Lock:** at touchdown the foot's pivot is kept where it came down (the heel while it is
//!   down, the ball once the heel rises more than the toe, as `animate.py`'s `plant_feet` pins
//!   them); while planted the foot is held there, up to [`LOCK_MAX`] from where the clip has it
//!   (further, the lock lets go). Standing
//!   still, a lock follows the clip at [`LOCK_FOLLOW`], so an idle's weight shifts keep their
//!   feet but a stance never stays wrong.
//! - **Legs:** analytic two-bone IK from the hip to the ankle target, the knee bending in the
//!   plane the clip's knee shows. The foot keeps its clip orientation, tilted to the ground's
//!   slope within [`TILT_MAX`] in proportion to contact.
//!
//! **Rotations** (also the rule for any custom pose blending in this client): Bevy's own blending
//! slerps the shortest way between whole local rotations, which is right for poses near each
//! other. Corrections here are computed as world-space deltas (`Quat::from_rotation_arc`) applied
//! to the clip's rotations, then made local again; where a correction is faded in by weight it is
//! faded as a rotation from identity. Any sum or weighted blend of local rotations goes through
//! [`rest_relative`] first: each quaternion is flipped onto the hemisphere of the joint's rest
//! rotation (VRoid's J_Bip rest rotations are identity), so `q` and `−q`, which are the same
//! rotation, can't cancel or take the long way round.
//!
//! Characters only; the wolf keeps its clips' feet.
//!
//! **Arm clearance** ([`arms_clear`], after foot IK, the look's turn and the jump): the shared
//! clips are made on one figure, and a wider or thicker body passes its own hands and forearms
//! through its hips, thighs and knees (the char-found probe, 2026-12-03: a woman's walk past the
//! hip, every body's off hand in `sword_slash`, hands sunk into the knees in `sit_ground`). Each
//! person's own skinned vertices give, once (cached by meshes), the hips, the spine, the upper legs and the lower legs
//! as [`Section`]s, stacked star-shaped cross-sections along each bone, garments included, and each
//! arm about one sample per 4 cm of forearm, hand and fingers (fingertips always among them).
//! Each frame, within [`IK_FAR`] of the camera (faded from [`IK_NEAR`]; past [`ARM_FULL_M`] a body
//! is solved one frame in [`ARM_EVERY`] and keeps that correction between), [`clear_arm`] keeps the
//! samples [`ARM_MARGIN`] outside every part by turning the upper arm about the shoulder and,
//! where a turn can't (a hand straight below the shoulder, resting on a knee), bending the elbow:
//! a few least-norm passes within 30° and 35°, never taking a sample deeper than the clip has it
//! ([`ARM_DEEPER`]). A part leaves out loose cloth that does not follow its bone ([`ARM_SLACK`]).
//! What is shown follows the solved correction smoothly in time ([`approach`]: [`ARM_TAU`], at most
//! [`ARM_RATE_UP`] growing and [`ARM_RATE`] easing back), the same at any frame rate, so a jump in
//! the solve, its limits or a far body's one solve in four never steps on screen. Every body, player
//! or not, any build or outfit, is measured the same way; a pose that crosses nothing is left
//! exactly as the clip has it. `tools/characters/arm_clear.py` measures crossings before and after
//! with the same code, frame by frame at 60 fps with `--fps 60` (`LIVING_GAME_PERF=noarms` turns
//! it off to compare).

use crate::anim::Anim;
use bevy::mesh::skinning::{SkinnedMesh, SkinnedMeshInverseBindposes};
use bevy::math::Affine3A;
use bevy::prelude::*;
use std::collections::HashMap;
use std::sync::Arc;

/// IK applies fully within this distance (m) of the camera and fades out by [`IK_FAR`].
pub const IK_NEAR: f32 = 25.0;
pub const IK_FAR: f32 = 30.0;
/// How far (m) a lock may hold a foot from the clip's, and how fast (m/s) it follows the clip
/// while standing.
const LOCK_MAX: f32 = 0.22;
const LOCK_FOLLOW: f32 = 0.3;
/// Standing, a held foot further than this (m) from the clip's steps there instead of letting
/// go (which snapped it up to [`LOCK_MAX`] in one frame as a stop blended into the idle, and
/// slid it at [`LOCK_FOLLOW`] for half a second): it lifts by [`STEP_LIFT`] and moves over
/// [`STEP_S`], one foot at a time. Turning on the spot steps the same way.
const STEP_GAP: f32 = 0.06;
const STEP_S: f32 = 0.22;
const STEP_LIFT: f32 = 0.05;
/// The most the feet tilt to the ground (radians) and the most the hips come down (m, at the
/// base's size).
const TILT_MAX: f32 = 0.45;
const DROP_MAX: f32 = 0.35;
const RISE_MAX: f32 = 0.18;
/// How fast the hips' drop follows its target (1/s).
const DROP_RATE: f32 = 14.0;

pub struct IkPlugin;

impl Plugin for IkPlugin {
    fn build(&self, app: &mut App) {
        app.init_resource::<IkStats>()
            .init_resource::<ArmStats>()
            .init_resource::<ArmCache>()
            .add_systems(
                PostUpdate,
                (rig, solve)
                    .chain()
                    .after(bevy::app::AnimationSystems)
                    .after(crate::characters::hips)
                    .before(bevy::transform::TransformSystems::Propagate),
            )
            .add_systems(
                PostUpdate,
                (arms_rig, arms_clear)
                    .chain()
                    .after(solve)
                    .after(crate::twist::apply)
                    .after(crate::jump::apply)
                    .before(bevy::transform::TransformSystems::Propagate),
            );
    }
}

/// Bones of one person's legs, and the IK state.
#[derive(Component)]
pub struct Legs {
    /// From the root's child down to the hips (the root's own transform comes first).
    chain: Vec<Entity>,
    hips: Entity,
    /// Per side (L, R): upper leg, lower leg, foot, toe.
    legs: [[Entity; 4]; 2],
    /// Where each planted foot is held (world x, z), if it is.
    lock: [Option<(Vec2, bool)>; 2],
    /// A foot stepping to the clip's place while standing: where it left from, and how far
    /// through the step it is (0–1).
    step: [Option<(Vec2, f32)>; 2],
    /// The hips' drop now (world m, ≤ 0).
    drop: f32,
    /// The lowest ankle height above its ground seen while planted (world m): the sole's depth.
    ankle_h: f32,
    /// The same for the ball of the foot (the toe joint).
    toe_h: f32,
    /// The hips translation this module last wrote, and the drop it added (local), so a frame
    /// whose clips didn't rewrite the hips isn't lowered twice.
    written: Vec3,
    applied: Vec3,
}

/// Frame counts for the cost report (`LIVING_GAME_PERF=diag`).
#[derive(Resource, Default)]
pub struct IkStats {
    pub solved: usize,
    pub micros: f32,
}

/// Find each new person's leg bones once its rig is in (`Anim` exists).
fn rig(mut commands: Commands, new: Query<(Entity, &Anim), (With<crate::characters::Character>, Without<Legs>)>, children: Query<&Children>, names: Query<&Name>, parents: Query<&ChildOf>) {
    for (e, _) in &new {
        let find = |n: &str| children.iter_descendants(e).find(|d| names.get(*d).is_ok_and(|x| x.as_str() == n));
        let Some(hips) = find("J_Bip_C_Hips") else { continue };
        let side = |s: &str| -> Option<[Entity; 4]> { Some([find(&format!("J_Bip_{s}_UpperLeg"))?, find(&format!("J_Bip_{s}_LowerLeg"))?, find(&format!("J_Bip_{s}_Foot"))?, find(&format!("J_Bip_{s}_ToeBase"))?]) };
        let (Some(l), Some(r)) = (side("L"), side("R")) else { continue };
        // The chain from below the root to the hips.
        let mut chain = vec![];
        let mut at = hips;
        while at != e {
            chain.push(at);
            match parents.get(at) {
                Ok(p) => at = p.parent(),
                Err(_) => break,
            }
        }
        if at != e {
            continue;
        }
        chain.reverse();
        commands.entity(e).insert(Legs { chain, hips, legs: [l, r], lock: [None; 2], step: [None; 2], drop: 0.0, ankle_h: f32::NAN, toe_h: f32::NAN, written: Vec3::NAN, applied: Vec3::ZERO });
    }
}

/// Flip `q` onto the hemisphere of the joint's rest rotation, so sums and weighted blends of
/// rotations agree in sign (see the module notes).
pub fn rest_relative(q: Quat, rest: Quat) -> Quat {
    if q.dot(rest) < 0.0 {
        -q
    } else {
        q
    }
}

/// Two-bone IK: hip `u`, knee `k`, ankle `f` (world), ankle target `a`. Returns the world
/// rotation deltas for the upper and lower leg and the ankle position reached.
pub fn two_bone(u: Vec3, k: Vec3, f: Vec3, a: Vec3, fallback_bend: Vec3) -> (Quat, Quat, Vec3) {
    let (l1, l2) = ((k - u).length(), (f - k).length());
    let d = a - u;
    let len = d.length();
    if len < 1e-5 || l1 < 1e-5 || l2 < 1e-5 {
        return (Quat::IDENTITY, Quat::IDENTITY, f);
    }
    let dir = d / len;
    let dist = len.clamp((l1 - l2).abs() + 1e-4, (l1 + l2) * 0.999);
    // The knee bends where the clip's knee points, off the hip–target line.
    let off = (k - u) - dir * (k - u).dot(dir);
    let bend = if off.length_squared() > 1e-8 { off.normalize() } else { (fallback_bend - dir * fallback_bend.dot(dir)).normalize_or(Vec3::Z) };
    let cos_a = ((l1 * l1 + dist * dist - l2 * l2) / (2.0 * l1 * dist)).clamp(-1.0, 1.0);
    let sin_a = (1.0 - cos_a * cos_a).sqrt();
    let knee = u + l1 * (cos_a * dir + sin_a * bend);
    let reach = u + dir * dist;
    let q1 = Quat::from_rotation_arc((k - u) / l1, (knee - u) / l1);
    let shin = q1 * (f - k);
    let q2 = Quat::from_rotation_arc(shin.normalize(), (reach - knee).normalize());
    (q1, q2, reach)
}

#[allow(clippy::type_complexity, clippy::too_many_arguments)]
pub(crate) fn solve(
    mut people: Query<(&Transform, &Anim, &mut Legs, Option<&mut crate::characters::Shaped>, Option<&crate::anim::Motion>)>,
    mut bones: Query<&mut Transform, Without<Legs>>,
    island: Option<Res<crate::island::Island>>,
    envs: Option<Res<crate::envs::Envs>>,
    cams: Query<&GlobalTransform, With<Camera3d>>,
    time: Res<Time>,
    mut stats: ResMut<IkStats>,
) {
    if crate::perf::has("noik") {
        return;
    }
    let t0 = std::time::Instant::now();
    let dt = time.delta_secs().min(0.1);
    // Where feet stand (treads on stairs), and the ground the body itself is placed on.
    let ground = |x: f32, z: f32| match (&island, &envs) {
        (Some(i), _) => i.foot_height(x, z),
        (None, Some(e)) => e.ground.height(x, z),
        _ => 0.0,
    };
    let body_ground = |x: f32, z: f32| match (&island, &envs) {
        (Some(i), _) => i.height(x, z),
        (None, Some(e)) => e.ground.height(x, z),
        _ => 0.0,
    };
    let eye = cams.iter().next().map(|c| c.translation());
    let mut solved = 0;
    for (root, anim, mut legs, shaped, motion) in &mut people {
        let near = eye.map_or(1.0, |e| 1.0 - ((e.distance(root.translation) - IK_NEAR) / (IK_FAR - IK_NEAR)).clamp(0.0, 1.0));
        // Off the ground in a jump, the feet aren't held (`jump.rs`).
        let w = near * anim.ik * (1.0 - motion.map_or(0.0, crate::jump::airborne));
        if w <= 0.0 {
            legs.lock = [None; 2];
            legs.step = [None; 2];
            legs.drop = 0.0;
            legs.written = Vec3::NAN;
            continue;
        }
        // World transforms down the chain to the hips (the root's own transform is this frame's).
        let mut parent = root.compute_affine();
        let mut ok = true;
        for &b in &legs.chain[..legs.chain.len() - 1] {
            match bones.get(b) {
                Ok(tf) => parent *= tf.compute_affine(),
                Err(_) => ok = false,
            }
        }
        let Ok(hips_tf) = bones.get(legs.hips).map(|t| *t) else { continue };
        if !ok {
            continue;
        }
        let hips_parent = parent;
        let hips = hips_parent * hips_tf.compute_affine();
        let scale = root.scale.x.max(1e-3);
        let floor = body_ground(root.translation.x, root.translation.z);
        // Each leg as the clip has it: hip, knee, ankle, toe (world) and the rotations.
        let mut pose = [[Vec3::ZERO; 4]; 2];
        let mut rot = [[Quat::IDENTITY; 3]; 2];
        let mut locals = [[Transform::IDENTITY; 4]; 2];
        for s in 0..2 {
            let mut m = hips;
            for (j, &b) in legs.legs[s].iter().enumerate() {
                let Ok(tf) = bones.get(b) else { ok = false; break };
                locals[s][j] = *tf;
                m *= tf.compute_affine();
                pose[s][j] = m.translation.into();
                if j < 3 {
                    rot[s][j] = m.to_scale_rotation_translation().1;
                }
            }
        }
        if !ok {
            continue;
        }
        // Where each foot wants to be: on its own ground while planted, held where it came down.
        let mut target = [Vec3::ZERO; 2];
        let mut low = f32::INFINITY;
        let mut tilt = [Quat::IDENTITY; 2];
        for s in 0..2 {
            let c = (anim.feet[s] * w).clamp(0.0, 1.0);
            let f = pose[s][2];
            let toe = pose[s][3];
            let gf = ground(f.x, f.z);
            let above = f.y - floor;
            if c > 0.9 {
                legs.ankle_h = if legs.ankle_h.is_nan() { above } else { legs.ankle_h.min(above) + dt * 0.02 };
            }
            let ankle_h = if legs.ankle_h.is_nan() { 0.09 * scale } else { legs.ankle_h };
            let toe_above = toe.y - floor;
            if c > 0.9 {
                legs.toe_h = if legs.toe_h.is_nan() { toe_above } else { legs.toe_h.min(toe_above) + dt * 0.02 };
            }
            let toe_h = if legs.toe_h.is_nan() { 0.03 * scale } else { legs.toe_h };
            // Lock: the foot's pivot (the heel while it is down, the ball once the heel has risen
            // more than the toe) is held where it came down while planted, and let go when the
            // clip's is far. Changing pivot re-anchors at the same offset, so nothing jumps.
            let at = Vec2::new(f.x, f.z);
            let ball = Vec2::new(toe.x, toe.z);
            let on_ball = above - ankle_h > toe_above - toe_h + 0.01 * scale;
            let pivot = |b: bool| if b { ball } else { at };
            let standing = anim.moving < 0.999 || anim.settling();
            let other_stepping = legs.step[1 - s].is_some();
            let mut lift_step = 0.0;
            let lock = match (legs.lock[s], legs.step[s]) {
                // Stepping to where the clip has the foot.
                (Some(_), Some((from, p))) if c > 0.0 => {
                    let p = (p + dt / STEP_S).min(1.0);
                    let k = p * p * (3.0 - 2.0 * p);
                    legs.step[s] = (p < 1.0).then_some((from, p));
                    lift_step = (p * std::f32::consts::PI).sin() * STEP_LIFT * scale;
                    Some((from.lerp(pivot(on_ball), k), on_ball))
                }
                (Some((l, was)), _) if c > 0.0 && (standing || l.distance(pivot(was)) < LOCK_MAX * scale) => {
                    let l = if was == on_ball { l } else { pivot(on_ball) + (l - pivot(was)) };
                    let d = pivot(on_ball) - l;
                    if standing && d.length() > STEP_GAP * scale && !other_stepping {
                        legs.step[s] = Some((l, 0.0));
                        Some((l, on_ball))
                    } else {
                        // Standing, the lock drifts toward the clip's foot.
                        let follow = LOCK_FOLLOW * scale * dt * (1.0 - anim.moving);
                        Some((if d.length() <= follow { pivot(on_ball) } else { l + d / d.length() * follow }, on_ball))
                    }
                }
                _ if c > 0.5 => {
                    legs.step[s] = None;
                    Some((pivot(on_ball), on_ball))
                }
                _ => {
                    legs.step[s] = None;
                    None
                }
            };
            legs.lock[s] = lock;
            let xz = lock.map_or(at, |(l, b)| at + (l - pivot(b)) * c);
            let g = if lock.is_some() { ground(xz.x, xz.y) } else { gf };
            let dy = c * (g - floor);
            // A foot in the air stays above the ground under it.
            let lift = (g + ankle_h - (f.y + dy)).max(0.0) * (1.0 - c);
            target[s] = Vec3::new(xz.x, f.y + dy + lift + lift_step * c, xz.y);
            low = low.min(dy);
            // Slope under the foot, from the ground ahead and to the side.
            let fwd = Vec2::new(toe.x - f.x, toe.z - f.z).normalize_or(Vec2::X);
            let side = Vec2::new(-fwd.y, fwd.x);
            let e = 0.12 * scale;
            let (p0, p1, p2) = (Vec2::new(xz.x, xz.y), Vec2::new(xz.x, xz.y) + fwd * e, Vec2::new(xz.x, xz.y) + side * e);
            let (h0, h1, h2) = (g, ground(p1.x, p1.y), ground(p2.x, p2.y));
            let n = Vec3::new(p1.x - p0.x, h1 - h0, p1.y - p0.y).cross(Vec3::new(p2.x - p0.x, h2 - h0, p2.y - p0.y)).normalize_or(Vec3::Y);
            let n = if n.y < 0.0 { -n } else { n };
            let q = Quat::from_rotation_arc(Vec3::Y, n);
            let (axis, angle) = q.to_axis_angle();
            tilt[s] = Quat::from_axis_angle(axis, angle.min(TILT_MAX) * c);
        }
        // The hips follow the lower planted foot, eased.
        let want = if low.is_finite() { low.clamp(-DROP_MAX * scale, RISE_MAX * scale) } else { 0.0 };
        legs.drop += (want - legs.drop) * (1.0 - (-dt * DROP_RATE).exp());
        let drop = Vec3::Y * legs.drop;
        if let Ok(mut h) = bones.get_mut(legs.hips) {
            let local = hips_parent.inverse().transform_vector3(drop);
            let base = if h.translation == legs.written { h.translation - legs.applied } else { h.translation };
            h.translation = base + local;
            legs.written = h.translation;
            legs.applied = local;
            // `characters::hips` scales a freshly animated hips translation; this one isn't.
            if let Some(mut sh) = shaped {
                sh.wrote(h.translation);
            }
        }
        let hips_rot = hips.to_scale_rotation_translation().1;
        for s in 0..2 {
            let [u, k, f, _] = pose[s].map(|p| p + drop);
            let fwd = root.rotation * Vec3::NEG_Z;
            let (q1, q2, _) = two_bone(u, k, f, target[s], fwd);
            let upper = q1 * rot[s][0];
            let lower = q2 * q1 * rot[s][1];
            let foot = tilt[s] * rot[s][2];
            let rest = Quat::IDENTITY;
            let set = |b: Entity, q: Quat, bones: &mut Query<&mut Transform, Without<Legs>>| {
                if let Ok(mut tf) = bones.get_mut(b) {
                    tf.rotation = rest_relative(q.normalize(), rest);
                }
            };
            set(legs.legs[s][0], hips_rot.inverse() * upper, &mut bones);
            set(legs.legs[s][1], upper.inverse() * lower, &mut bones);
            set(legs.legs[s][2], lower.inverse() * foot, &mut bones);
        }
        solved += 1;
    }
    stats.solved = solved;
    stats.micros = t0.elapsed().as_secs_f32() * 1e6;
}

// ---------------------------------------------------------------------------------------------
// Arm clearance

/// The body parts the arms are kept out of, each measured from the character's own skinned
/// vertices as stacked cross-sections along its bone's local Y ([`Section`]).
pub const ARM_PARTS: [&str; 6] = ["J_Bip_C_Hips", "J_Bip_C_Spine", "J_Bip_L_UpperLeg", "J_Bip_R_UpperLeg", "J_Bip_L_LowerLeg", "J_Bip_R_LowerLeg"];
/// Stations along a part and sectors around each.
const STATIONS: usize = 8;
const SECTORS: usize = 16;
/// How far (m, world) an arm is kept clear of a part's surface; the push eases in over twice it.
pub const ARM_MARGIN: f32 = 0.006;
/// One arm sample per cell of this size (bind space, file units).
const ARM_CELL: f32 = 0.04;
/// How deep a sample stops being trusted, as its distance from the section's centre over the
/// radius there: wholly below the first, fully above the second ([`Contact::trust`]).
const TRUST: (f32, f32) = (0.25, 0.45);
/// A pass whose deepest push is under this (m) moves nothing: the arm is as good as clear (it
/// saves the passes an arm resting in the margin would spend on fractions of a millimetre).
const ARM_STOP: f32 = 0.0005;
/// Within this distance (m) of the camera a body is solved every frame; further, on one frame
/// in [`ARM_EVERY`] (bodies take turns), and between solves the shown correction keeps easing
/// toward the last one solved ([`approach`]): a far body is small on screen and its correction
/// changes slowly.
const ARM_FULL_M: f32 = 12.0;
const ARM_EVERY: u32 = 4;
/// Passes per arm and frame, the most the upper arm turns and the elbow bends in all (30° and
/// 35°), the weights of a turn and a bend, and the damping (m²).
const ARM_PASSES: usize = 4;
const SHOULDER_MAX: f32 = 0.523_598_8;
const ELBOW_MAX: f32 = 0.610_865_2;
const W_SHOULDER: f32 = 1.0;
const W_ELBOW: f32 = 1.0;
const DAMP: f32 = 1e-4;
/// The elbow's share of a step fades out over the last 10° before [`ELBOW_MAX`], so reaching the
/// limit hands the push to the shoulder gradually, not in one pass.
const ELBOW_SOFT: f32 = 0.174_532_93;
/// A part's vertex is left out of its section when a leg joint's blend can carry it this far (m,
/// bind) from where the part's own bone puts it: over its other influences where either bone is a
/// leg bone, weight times its distance from the nearer of the two joints (a radian's turn of the
/// joint between). Loose cloth weighted partly to the hips, a tunic's skirt over the thighs, does
/// not move with the thigh: counted rigidly, a seated thigh grew 5 cm and pinned the arm at its
/// limits (`cloth-3-release`, 2026-12-03).
pub const ARM_SLACK: f32 = 0.05;
/// A pose may take no sample deeper into a part than the clip has it (than the surface, for a
/// sample the clip has clear) by more than this (m).
pub const ARM_DEEPER: f32 = 0.002;
/// The shown correction follows the solved one exponentially with this time constant (s), and never
/// faster (radians a second, per bone) than [`ARM_RATE_UP`] while it grows, the arm getting out of
/// the way (4° a frame at 60 fps), or [`ARM_RATE`] while it eases back or turns (2° a frame).
pub const ARM_TAU: f32 = 0.02;
pub const ARM_RATE: f32 = 2.094_395_2;
pub const ARM_RATE_UP: f32 = 4.188_790_2;

/// A body part as stacked star-shaped cross-sections along its bone's local Y (bind space):
/// [`STATIONS`] stations evenly over the 1st–99th percentile of its vertices' heights, each a
/// centre (x, z: the middle of its vertices' extents) and [`SECTORS`] radii, the largest distance
/// of any vertex from the centre within one station spacing up or down and one sector either
/// side, so interpolating between stations and sectors never cuts inside a vertex. Past the end
/// stations the section holds to the 1st and 99th percentiles, then rounds off over half its
/// smallest radius.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    y: [f32; STATIONS],
    c: [Vec2; STATIONS],
    r: [[f32; SECTORS]; STATIONS],
    lo: f32,
    hi: f32,
    /// Each station's smallest radius (its cap's length is half of it) and the largest of all.
    rmin: [f32; STATIONS],
    rmax: f32,
    /// A sphere (local) holding the whole part: centre and radius.
    centre: Vec3,
    reach: f32,
}

/// `np.percentile`'s linear interpolation over sorted values.
fn percentile(sorted: &[f32], q: f32) -> f32 {
    let pos = (sorted.len() - 1) as f32 * q / 100.0;
    let i = pos.floor() as usize;
    let f = pos - i as f32;
    if i + 1 < sorted.len() {
        sorted[i] * (1.0 - f) + sorted[i + 1] * f
    } else {
        sorted[sorted.len() - 1]
    }
}

impl Section {
    /// Fit a part to its vertices (bind-local positions). None with too few.
    pub fn fit(points: &[Vec3]) -> Option<Section> {
        if points.len() < 16 {
            return None;
        }
        let mut ys: Vec<f32> = points.iter().map(|p| p.y).collect();
        ys.sort_by(f32::total_cmp);
        let (lo, hi) = (percentile(&ys, 1.0), percentile(&ys, 99.0));
        let h = (hi - lo) / STATIONS as f32;
        if h <= 1e-6 {
            return None;
        }
        let step = std::f32::consts::TAU / SECTORS as f32;
        let mut s = Section { y: [0.0; STATIONS], c: [Vec2::ZERO; STATIONS], r: [[0.0; SECTORS]; STATIONS], lo, hi, rmin: [0.0; STATIONS], rmax: 0.0, centre: Vec3::ZERO, reach: 0.0 };
        let mut have = [false; STATIONS];
        for k in 0..STATIONS {
            s.y[k] = lo + (k as f32 + 0.5) * h;
            let near: Vec<Vec3> = points.iter().filter(|p| (p.y - s.y[k]).abs() <= h).copied().collect();
            if near.len() < 8 {
                continue;
            }
            let (mut min, mut max) = (Vec2::splat(f32::INFINITY), Vec2::splat(f32::NEG_INFINITY));
            for p in &near {
                min = min.min(Vec2::new(p.x, p.z));
                max = max.max(Vec2::new(p.x, p.z));
            }
            let c = (min + max) * 0.5;
            let mut r = [-1.0f32; SECTORS];
            for p in &near {
                let (dx, dz) = (p.x - c.x, p.z - c.y);
                let (ang, d) = (dz.atan2(dx), dx.hypot(dz));
                for (j, rj) in r.iter_mut().enumerate() {
                    let off = ((ang - j as f32 * step + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU) - std::f32::consts::PI).abs();
                    if off <= step {
                        *rj = rj.max(d);
                    }
                }
            }
            // A sector with no vertex takes its nearest filled neighbours' larger radius.
            for j in 0..SECTORS {
                if r[j] < 0.0 {
                    for d in 1..=SECTORS / 2 {
                        let m = r[(j + d) % SECTORS].max(r[(j + SECTORS - d) % SECTORS]);
                        if m >= 0.0 {
                            r[j] = m;
                            break;
                        }
                    }
                }
            }
            s.c[k] = c;
            s.r[k] = r;
            have[k] = true;
        }
        if !have.contains(&true) {
            return None;
        }
        for k in 0..STATIONS {
            if !have[k] {
                let n = (0..STATIONS).filter(|i| have[*i]).min_by_key(|i| i.abs_diff(k)).unwrap();
                s.c[k] = s.c[n];
                s.r[k] = s.r[n];
            }
        }
        // The bounding sphere: about the middle, out to the farthest rim and the caps' ends.
        let mid = Vec2::new(s.c.iter().map(|c| c.x).sum::<f32>(), s.c.iter().map(|c| c.y).sum::<f32>()) / STATIONS as f32;
        s.centre = Vec3::new(mid.x, (lo + hi) * 0.5, mid.y);
        for k in 0..STATIONS {
            s.rmin[k] = s.r[k].iter().copied().fold(f32::INFINITY, f32::min);
        }
        s.rmax = s.r.iter().flatten().copied().fold(0.0f32, f32::max);
        let rmax = |k: usize| s.r[k].iter().copied().fold(0.0f32, f32::max);
        let rmin = |k: usize| s.rmin[k];
        let ends = (s.centre.y - (lo - 0.5 * rmin(0))).max(hi + 0.5 * rmin(STATIONS - 1) - s.centre.y);
        s.reach = (0..STATIONS).map(|k| ends.max((s.y[k] - s.centre.y).abs()).hypot((s.c[k] - mid).length() + rmax(k))).fold(0.0, f32::max);
        Some(s)
    }

    /// Where local height `y` falls: the stations either side, how far between them, and how much
    /// a cap past the ends shrinks the section (1 inside); None past the caps.
    fn level(&self, y: f32) -> Option<(usize, usize, f32, f32)> {
        let last = STATIONS - 1;
        if y <= self.y[0] || y >= self.y[last] {
            let k = if y <= self.y[0] { 0 } else { last };
            let over = if k == 0 { self.lo - y } else { y - self.hi };
            if over <= 0.0 {
                return Some((k, k, 0.0, 1.0));
            }
            let t = over / (0.5 * self.rmin[k]).max(1e-6);
            return (t < 1.0).then(|| (k, k, 0.0, (1.0 - t * t).sqrt()));
        }
        let mut k = 0;
        while k + 1 < last && self.y[k + 1] <= y {
            k += 1;
        }
        Some((k, k + 1, (y - self.y[k]) / (self.y[k + 1] - self.y[k]), 1.0))
    }

    /// The cross-section at local height `y`: its centre (x, z) and radii; None past the caps.
    #[cfg(test)]
    fn at(&self, y: f32) -> Option<(Vec2, [f32; SECTORS])> {
        let (k0, k1, u, f) = self.level(y)?;
        Some((self.c[k0] + (self.c[k1] - self.c[k0]) * u, std::array::from_fn(|j| (self.r[k0][j] + (self.r[k1][j] - self.r[k0][j]) * u) * f)))
    }

    /// How this part, posed by the affine `m` (`inv` its inverse), holds point `p` (world); None
    /// when `p` is clear ([`Contact`]).
    pub fn contact(&self, m: &Affine3A, inv: &Affine3A, p: Vec3, margin: f32) -> Option<Contact> {
        let q = inv.transform_point3(p);
        let (k0, k1, u, f) = self.level(q.y)?;
        let c = self.c[k0] + (self.c[k1] - self.c[k0]) * u;
        let (dx, dz) = (q.x - c.x, q.z - c.y);
        let d = dx.hypot(dz);
        if d < 1e-6 {
            return None;
        }
        let (ux, uz) = (dx / d, dz / d);
        // The world length of a unit local radius this way: the margin is in world metres.
        let dir = Vec3::from(m.matrix3.x_axis) * ux + Vec3::from(m.matrix3.z_axis) * uz;
        let s = dir.length();
        // Clear of the widest radius at this height: no need for the angle.
        if d >= self.rmax * f + 2.0 * margin / s {
            return None;
        }
        let a = dz.atan2(dx).rem_euclid(std::f32::consts::TAU) / (std::f32::consts::TAU / SECTORS as f32);
        let (j, uj) = (a as usize % SECTORS, a - a.floor());
        let at = |k: usize| self.r[k][j] + (self.r[k][(j + 1) % SECTORS] - self.r[k][j]) * uj;
        let r0 = (at(k0) + (at(k1) - at(k0)) * u) * f;
        let r = r0 + 2.0 * margin / s;
        if d >= r {
            return None;
        }
        let depth = (r - d) * s;
        let push = if depth < 2.0 * margin { depth * depth / (4.0 * margin) } else { depth - margin };
        let t = ((d / r0.max(1e-6) - TRUST.0) / (TRUST.1 - TRUST.0)).clamp(0.0, 1.0);
        Some(Contact { push: dir / s * push, trust: t * t * (3.0 - 2.0 * t), full: r0 * s, depth: (r0 - d) * s })
    }

    /// The push (world) that clears point `p` of this part ([`Contact::push`]).
    #[cfg(test)]
    pub fn push(&self, m: &Affine3A, inv: &Affine3A, p: Vec3, margin: f32) -> Option<Vec3> {
        self.contact(m, inv, p, margin).map(|c| c.push)
    }
}

/// How a part holds a point inside it.
pub struct Contact {
    /// Takes the point out along the cross-section's radius to `margin` beyond the surface,
    /// eased in over the first twice `margin` so it starts smoothly.
    pub push: Vec3,
    /// 1 near the surface, falling to 0 as the point goes deeper than [`TRUST`]: deeper, the
    /// nearest way out may be through the far side, so the solve leaves it be.
    pub trust: f32,
    /// The radius there (world).
    pub full: f32,
    /// How far (world) the point is inside the surface itself (negative within the margin).
    pub depth: f32,
}

/// The least weighted shoulder turn (a rotation vector) and elbow bend (radians, + bends more)
/// that move one point out by `d` along `n`: the damped least-norm solution of `g · x = d`, where
/// `g` holds how far a unit turn about each shoulder axis (`r_s × n`) and a unit bend
/// (`n · (axis × r_e)`) move the point along `n`; `r_s` and `r_e` are the point from the shoulder
/// and from the elbow. The elbow only bends further, never opens; `elbow` (0–1) scales its gain
/// ([`ELBOW_SOFT`]).
fn solve_step(r_s: Vec3, r_e: Vec3, axis: Vec3, n: Vec3, d: f32, elbow: f32) -> (Vec3, f32) {
    let gs = r_s.cross(n);
    let ge = n.dot(axis.cross(r_e)).max(0.0) * elbow;
    let k = d / (gs.length_squared() / W_SHOULDER + ge * ge / W_ELBOW + DAMP);
    (gs / W_SHOULDER * k, ge / W_ELBOW * k)
}

/// A part as posed this frame: its section, affine and inverse, and bounding sphere (world).
pub struct PosedPart<'a> {
    pub section: &'a Section,
    pub m: Affine3A,
    pub inv: Affine3A,
    centre: Vec3,
    reach: f32,
}

impl<'a> PosedPart<'a> {
    pub fn new(section: &'a Section, m: Affine3A) -> Self {
        let k = Vec3::from(m.matrix3.x_axis).length().max(Vec3::from(m.matrix3.y_axis).length()).max(Vec3::from(m.matrix3.z_axis).length());
        PosedPart { section, m, inv: m.inverse(), centre: m.transform_point3(section.centre), reach: section.reach * k }
    }
}

/// Keep `pts` (world points on one forearm, hand and fingers) out of `parts` by turning the upper
/// arm about the `shoulder` and bending the `elbow`. `upper` and `lower` are the upper arm's and
/// forearm's world rotations. Each of up to [`ARM_PASSES`] passes finds every point a part
/// pushes ([`Section::push`]: out along `n` by `d`), solves each alone ([`solve_step`]) and moves
/// by their average weighted by `d⁴` (and trust), which follows the deepest contact yet changes
/// smoothly as contacts come and go; a point deeper than about two thirds of a part's radius is
/// left be ([`Contact::trust`]). A pose that takes any point more than [`ARM_DEEPER`] further into
/// a part than the clip has it is not kept; of the others, the clip's first, the one with the
/// fewest points inside a part is kept, then the least push left in all. The elbow bends about the
/// normal of the arm's plane (a straight arm: the upper arm's own Z), its gain fading over the
/// last [`ELBOW_SOFT`]. Turn and bend stay within [`SHOULDER_MAX`] and [`ELBOW_MAX`] in all.
/// `pts` are moved as the passes go (not necessarily to the pose kept). Returns the upper arm's and forearm's new world rotations and the
/// total turn and bend (radians). `tools/characters/arm_clear.py` is the same, line for line.
pub fn clear_arm(shoulder: Vec3, elbow: Vec3, mut upper: Quat, mut lower: Quat, pts: &mut [Vec3], parts: &[PosedPart], margin: f32) -> (Quat, Quat, f32, f32) {
    let (mut turn, mut bend) = (0.0f32, 0.0f32);
    let mut el = elbow;
    if pts.is_empty() {
        return (upper, lower, 0.0, 0.0);
    }
    let mut best: Option<(usize, f32, Quat, Quat, f32, f32)> = None;
    // Each point's depth in this pass, and the most each may have (the clip's, or its surface).
    let mut depth = vec![f32::NEG_INFINITY; pts.len()];
    let mut most: Vec<f32> = vec![];
    for pass in 0..=ARM_PASSES {
        let hand = pts.iter().copied().sum::<Vec3>() / pts.len() as f32;
        let mut axis = (el - shoulder).cross(hand - el);
        if axis.length() < 1e-4 * (el - shoulder).length() * (hand - el).length() {
            axis = upper * Vec3::Z;
        }
        let axis = axis.normalize();
        let spread = pts.iter().map(|p| p.distance(hand)).fold(0.0, f32::max);
        let (mut sw, mut sx, mut sth, mut left, mut inside, mut deepest) = (0.0f32, Vec3::ZERO, 0.0f32, 0.0f32, 0usize, 0.0f32);
        let gain = ((ELBOW_MAX - bend) / ELBOW_SOFT).clamp(0.0, 1.0);
        depth.fill(f32::NEG_INFINITY);
        for part in parts {
            let near = part.reach + 2.0 * margin;
            if part.centre.distance(hand) > near + spread {
                continue;
            }
            for (i, &p) in pts.iter().enumerate() {
                if part.centre.distance(p) > near {
                    continue;
                }
                let Some(c) = part.section.contact(&part.m, &part.inv, p, margin) else { continue };
                depth[i] = depth[i].max(c.depth);
                let d = c.push.length();
                deepest = deepest.max(d);
                left += d;
                inside += 1;
                if c.trust <= 0.0 {
                    continue;
                }
                let (x, th) = solve_step(p - shoulder, p - el, axis, c.push / d, d, gain);
                let k = c.trust * d * d * d * d;
                sw += k;
                sx += k * x;
                sth += k * th;
            }
        }
        // No point deeper than the clip has it (beyond [`ARM_DEEPER`]): a hand already deep in a
        // leg is never pushed further in or out through the wrong side. Of the rest, the fewest
        // points inside a part, then the least push left in all.
        if pass == 0 {
            most.extend(depth.iter().map(|d| d.max(0.0) + ARM_DEEPER));
        }
        let kept = depth.iter().zip(&most).all(|(d, m)| d <= m);
        if kept && best.is_none_or(|b| inside < b.0 || (inside == b.0 && left < b.1 - 1e-9)) {
            best = Some((inside, left, upper, lower, turn, bend));
        }
        // Pushed less than [`ARM_STOP`] everywhere: as good as clear, nothing more to gain.
        if sw <= 0.0 || pass == ARM_PASSES || deepest < ARM_STOP {
            break;
        }
        let (mut w, th) = (sx / sw, (sth / sw).min(ELBOW_MAX - bend));
        let mut ang = w.length();
        if ang > SHOULDER_MAX - turn {
            w *= (SHOULDER_MAX - turn) / ang;
            ang = SHOULDER_MAX - turn;
        }
        if ang < 1e-7 && th < 1e-7 {
            break;
        }
        if th > 0.0 {
            let q = Quat::from_axis_angle(axis, th);
            for p in pts.iter_mut() {
                *p = el + q * (*p - el);
            }
            lower = q * lower;
            bend += th;
        }
        if ang > 0.0 {
            let q = Quat::from_axis_angle(w / ang, ang);
            for p in pts.iter_mut() {
                *p = shoulder + q * (*p - shoulder);
            }
            el = shoulder + q * (el - shoulder);
            upper = q * upper;
            lower = q * lower;
            turn += ang;
        }
    }
    let (_, _, upper, lower, turn, bend) = best.unwrap();
    (upper, lower, turn, bend)
}

/// One person's arm clearance: the bones it reads and writes, the parts' sections and each arm's
/// samples. `nodes` runs from below the root down to every bone used, parents first (index of
/// the parent, or `usize::MAX` for the root's child), so each frame's world transforms are one
/// pass over it.
#[derive(Component)]
pub struct ArmClear {
    /// Which of [`ARM_EVERY`] frames this body is solved on while far.
    slot: u32,
    nodes: Vec<(Entity, usize)>,
    parts: Vec<(usize, Arc<Section>)>,
    arms: Vec<ArmChain>,
}

struct ArmChain {
    /// Nodes of the upper arm's parent, the upper arm and the forearm.
    parent: usize,
    upper: usize,
    lower: usize,
    /// Samples: up to four (node, weight) influences and the point in bind-local space of each.
    samples: Vec<[(usize, f32, Vec3); 4]>,
    /// The rotations this wrote last frame and the clip's under them (upper, lower), so a frame
    /// whose clips didn't rewrite the arm starts from the clip's pose, not last frame's result.
    last: Option<[(Quat, Quat); 2]>,
    /// The correction last solved and the one shown, each as turns of the clip's local rotations
    /// (upper, lower; identity: none). The shown one eases toward the solved one every frame
    /// ([`approach`]), between a far body's solves too ([`ARM_EVERY`]).
    solved: [Quat; 2],
    shown: [Quat; 2],
}

/// The angle (radians) between two rotations, exact for small ones (glam's `angle_between` takes
/// an approximate arccosine of their dot product).
pub fn gap(a: Quat, t: Quat) -> f32 {
    let d = a.conjugate() * t;
    2.0 * Vec3::new(d.x, d.y, d.z).length().atan2(d.w.abs())
}

/// The shown correction `a` moved toward the solved `t` over `dt` seconds: exponentially
/// ([`ARM_TAU`]) and at most [`ARM_RATE_UP`] × `dt` while it grows, [`ARM_RATE`] × `dt` otherwise,
/// so it is the same at any frame rate and never steps by more than 4° in a frame at 60 fps.
/// `arm_clear.py`'s `approach` is the same.
pub fn approach(a: Quat, t: Quat, dt: f32) -> Quat {
    let ang = gap(a, t);
    if ang < 1e-6 {
        return t;
    }
    let rate = if gap(t, Quat::IDENTITY) > gap(a, Quat::IDENTITY) { ARM_RATE_UP } else { ARM_RATE };
    let step = (ang * (1.0 - (-dt / ARM_TAU).exp())).min(rate * dt);
    if step >= ang {
        t
    } else {
        a.slerp(t, step / ang)
    }
}

/// What a set of meshes gives the clearance, cached by the meshes and bind poses it was measured
/// from (characters of one file and outfit share it): the parts' sections and each arm's samples,
/// by bone name.
struct Measured {
    parts: Vec<(&'static str, Arc<Section>)>,
    /// Per side (L, R): samples as (up to four (skin joint name, weight), bind-local point per
    /// joint).
    arms: [Vec<[(String, f32, Vec3); 4]>; 2],
}

#[derive(Resource, Default)]
pub struct ArmCache(HashMap<Vec<(AssetId<Mesh>, AssetId<SkinnedMeshInverseBindposes>)>, Arc<Measured>>);

/// Arm-clearance frame counts for the cost report (`LIVING_GAME_PERF=diag`).
#[derive(Resource, Default)]
pub struct ArmStats {
    pub cleared: usize,
    pub micros: f32,
}

fn is_limb(bone: &str) -> bool {
    ["LowerArm", "Hand", "Thumb", "Index", "Middle", "Ring", "Little"].iter().any(|k| bone.contains(k))
}

/// A skin joint's bone name: its own, or its bone's for a proportions helper (`characters::shape`).
fn bone_of(e: Entity, names: &Query<&Name>, parents: &Query<&ChildOf>) -> Option<String> {
    let n = names.get(e).ok()?.as_str();
    if n.starts_with("J_") {
        return Some(n.to_string());
    }
    let p = parents.get(e).ok()?.parent();
    names.get(p).ok().map(|n| n.as_str().to_string()).filter(|n| n.starts_with("J_"))
}

fn is_leg(bone: &str) -> bool {
    ["UpperLeg", "LowerLeg", "Foot", "ToeBase"].iter().any(|k| bone.contains(k))
}

/// Measure the parts and arm samples from skinned meshes: `(positions, joints, weights, inverse
/// bind poses, joint names)` per mesh. A part's vertex whose leg joints' blend could carry it
/// further than [`ARM_SLACK`] from its own bone is left out.
#[allow(clippy::type_complexity)]
fn measure(meshes: &[(&[[f32; 3]], &[[u16; 4]], &[[f32; 4]], &[Mat4], Vec<Option<String>>)]) -> Measured {
    let mut by_part: Vec<Vec<Vec3>> = vec![vec![]; ARM_PARTS.len()];
    // Per side: grid cell -> (distance from the wrist, sample).
    let mut cells: [HashMap<[i32; 3], (f32, [(String, f32, Vec3); 4])>; 2] = [HashMap::new(), HashMap::new()];
    for (pos, joints, weights, ibm, names) in meshes {
        let wrist: [Option<Vec3>; 2] = ["J_Bip_L_Hand", "J_Bip_R_Hand"].map(|n| names.iter().position(|x| x.as_deref() == Some(n)).map(|i| ibm[i].inverse().w_axis.truncate()));
        let origin: Vec<Vec3> = ibm.iter().map(|m| m.inverse().w_axis.truncate()).collect();
        let leg: Vec<bool> = names.iter().map(|n| n.as_deref().is_some_and(is_leg)).collect();
        for (i, p) in pos.iter().enumerate() {
            let (j, w) = (joints[i], weights[i]);
            let top = (0..4).max_by(|a, b| w[*a].total_cmp(&w[*b])).unwrap();
            let Some(Some(owner)) = names.get(j[top] as usize) else { continue };
            let v = Vec3::from(*p);
            if let Some(k) = ARM_PARTS.iter().position(|n| *n == owner.as_str()) {
                let own = j[top] as usize;
                let slack: f32 = (0..4)
                    .filter(|n| j[*n] as usize != own && w[*n] > 0.0 && (leg.get(j[*n] as usize).copied().unwrap_or(false) || leg[own]))
                    .map(|n| w[n] * v.distance(origin[own]).min(origin.get(j[n] as usize).map_or(f32::INFINITY, |o| v.distance(*o))))
                    .sum();
                if slack <= ARM_SLACK {
                    by_part[k].push(ibm[own].transform_point3(v));
                }
            } else if is_limb(owner) {
                let side = if owner.starts_with("J_Bip_L_") { 0 } else if owner.starts_with("J_Bip_R_") { 1 } else { continue };
                let Some(wr) = wrist[side] else { continue };
                let cell = (v / ARM_CELL).floor().as_ivec3().to_array();
                let d = v.distance(wr);
                if cells[side].get(&cell).is_some_and(|(e, _)| *e >= d) {
                    continue;
                }
                let infl = std::array::from_fn(|n| match names.get(j[n] as usize) {
                    Some(Some(name)) if w[n] > 0.0 => (name.clone(), w[n], ibm[j[n] as usize].transform_point3(v)),
                    _ => (String::new(), 0.0, Vec3::ZERO),
                });
                cells[side].insert(cell, (d, infl));
            }
        }
    }
    let parts = ARM_PARTS.iter().zip(by_part).filter_map(|(n, pts)| Some((*n, Arc::new(Section::fit(&pts)?)))).collect();
    let arms = cells.map(|c| {
        let mut v: Vec<_> = c.into_iter().collect();
        v.sort_by_key(|(k, _)| *k);
        v.into_iter().map(|(_, (_, s))| s).collect()
    });
    Measured { parts, arms }
}

/// `x`'s place in `nodes` (see [`ArmClear`]), adding it and its ancestors below `root` as needed.
fn node_of(x: Entity, root: Entity, nodes: &mut Vec<(Entity, usize)>, index: &mut HashMap<Entity, usize>, parents: &Query<&ChildOf>) -> Option<usize> {
    let mut path = vec![];
    let mut at = x;
    while at != root && !index.contains_key(&at) {
        path.push(at);
        at = parents.get(at).ok()?.parent();
    }
    let mut parent = if at == root { usize::MAX } else { index[&at] };
    for p in path.into_iter().rev() {
        nodes.push((p, parent));
        parent = nodes.len() - 1;
        index.insert(p, parent);
    }
    Some(parent)
}

/// Measure a person's body for the clearance once it is shaped and its skinned meshes are loaded
/// (again when they change: an outfit or composed piece added, `characters::shape`'s helpers).
#[allow(clippy::type_complexity, clippy::too_many_arguments)]
fn arms_rig(
    mut commands: Commands,
    new: Query<Entity, (With<crate::characters::Character>, With<crate::characters::Shaped>, Without<ArmClear>)>,
    changed: Query<Entity, Or<(Added<SkinnedMesh>, Changed<SkinnedMesh>)>>,
    people: Query<(), With<ArmClear>>,
    children: Query<&Children>,
    names: Query<&Name>,
    parents: Query<&ChildOf>,
    skins: Query<(&SkinnedMesh, &Mesh3d)>,
    meshes: Res<Assets<Mesh>>,
    bindposes: Res<Assets<SkinnedMeshInverseBindposes>>,
    mut cache: ResMut<ArmCache>,
) {
    // A skin added or changed under a measured person: measure again.
    for e in &changed {
        let mut at = e;
        while let Ok(p) = parents.get(at) {
            at = p.parent();
            if people.contains(at) {
                commands.entity(at).remove::<ArmClear>();
                break;
            }
        }
    }
    for e in &new {
        let mut found = vec![];
        let mut ready = true;
        for d in children.iter_descendants(e) {
            let Ok((skin, mesh)) = skins.get(d) else { continue };
            match (meshes.get(&mesh.0), bindposes.get(&skin.inverse_bindposes)) {
                (Some(m), Some(b)) => found.push((mesh.0.id(), skin.inverse_bindposes.id(), m, b, skin)),
                _ => ready = false,
            }
        }
        if !ready || found.is_empty() {
            continue;
        }
        let mut key: Vec<_> = found.iter().map(|f| (f.0, f.1)).collect();
        key.sort();
        let measured = match cache.0.get(&key) {
            Some(m) => m.clone(),
            None => {
                let mut input = vec![];
                for (_, _, m, b, skin) in &found {
                    use bevy::mesh::VertexAttributeValues as V;
                    let (Ok(Some(V::Float32x3(p))), Ok(Some(V::Uint16x4(j))), Ok(Some(V::Float32x4(w)))) =
                        (m.try_attribute_option(Mesh::ATTRIBUTE_POSITION), m.try_attribute_option(Mesh::ATTRIBUTE_JOINT_INDEX), m.try_attribute_option(Mesh::ATTRIBUTE_JOINT_WEIGHT))
                    else {
                        continue;
                    };
                    let joint_names = skin.joints.iter().map(|j| bone_of(*j, &names, &parents)).collect();
                    input.push((p.as_slice(), j.as_slice(), w.as_slice(), &b[..], joint_names));
                }
                let m = Arc::new(measure(&input));
                cache.0.insert(key, m.clone());
                m
            }
        };
        // Bones by name under this person; a part's frame is its skin joint (a proportions helper
        // stands in for its bone).
        let mut by_name: HashMap<String, Entity> = HashMap::new();
        for d in children.iter_descendants(e) {
            if let Ok(n) = names.get(d) {
                by_name.entry(n.as_str().to_string()).or_insert(d);
            }
        }
        let helper = |bone: Entity| children.get(bone).ok().and_then(|c| c.iter().find(|c| names.get(*c).is_ok_and(|n| n.as_str() == "scale")));
        let joint = |name: &str| by_name.get(name).map(|b| helper(*b).unwrap_or(*b));
        let mut nodes: Vec<(Entity, usize)> = vec![];
        let mut index: HashMap<Entity, usize> = HashMap::new();
        let parts: Vec<_> = measured.parts.iter().filter_map(|(n, s)| Some((node_of(joint(n)?, e, &mut nodes, &mut index, &parents)?, s.clone()))).collect();
        let mut arms = vec![];
        for (side, s) in [("L", 0), ("R", 1)] {
            let (Some(up), Some(lo)) = (by_name.get(&format!("J_Bip_{side}_UpperArm")).copied(), by_name.get(&format!("J_Bip_{side}_LowerArm")).copied()) else { continue };
            let (Some(upper), Some(lower)) = (node_of(up, e, &mut nodes, &mut index, &parents), node_of(lo, e, &mut nodes, &mut index, &parents)) else { continue };
            let parent = nodes[upper].1;
            let samples: Vec<_> = measured.arms[s]
                .iter()
                .filter_map(|infl| {
                    let mut out = [(usize::MAX, 0.0, Vec3::ZERO); 4];
                    for (k, (name, w, p)) in infl.iter().enumerate() {
                        if *w > 0.0 {
                            out[k] = (node_of(joint(name)?, e, &mut nodes, &mut index, &parents)?, *w, *p);
                        }
                    }
                    Some(out)
                })
                .collect();
            if parent != usize::MAX && !samples.is_empty() {
                arms.push(ArmChain { parent, upper, lower, samples, last: None, solved: [Quat::IDENTITY; 2], shown: [Quat::IDENTITY; 2] });
            }
        }
        if parts.is_empty() || arms.is_empty() {
            continue;
        }
        commands.entity(e).insert(ArmClear { slot: e.index_u32() % ARM_EVERY, nodes, parts, arms });
    }
}

/// Keep each near person's forearms, hands and fingers out of their hips and legs (see the module
/// notes), after the clips, the look's turn, the jump and foot IK have posed them.
#[allow(clippy::type_complexity)]
pub(crate) fn arms_clear(
    mut people: Query<(&Transform, &mut ArmClear)>,
    mut bones: Query<&mut Transform, Without<ArmClear>>,
    cams: Query<&GlobalTransform, With<Camera3d>>,
    time: Res<Time>,
    mut stats: ResMut<ArmStats>,
    mut frame: Local<u32>,
) {
    if crate::perf::has("noarms") {
        return;
    }
    let t0 = std::time::Instant::now();
    *frame = frame.wrapping_add(1);
    let dt = time.delta_secs();
    let eye = cams.iter().next().map(|c| c.translation());
    let mut cleared = 0;
    let mut world: Vec<Affine3A> = vec![];
    let mut pts: Vec<Vec3> = vec![];
    for (root, mut clear) in &mut people {
        let dist = eye.map_or(0.0, |e| e.distance(root.translation));
        let near = 1.0 - ((dist - IK_NEAR) / (IK_FAR - IK_NEAR)).clamp(0.0, 1.0);
        let clear = &mut *clear;
        // The clip's pose under last frame's result, where no clip rewrote it.
        for arm in clear.arms.iter_mut() {
            if let Some(last) = arm.last.take() {
                for (node, (written, base)) in [arm.upper, arm.lower].into_iter().zip(last) {
                    if let Ok(mut tf) = bones.get_mut(clear.nodes[node].0) {
                        if tf.rotation == written {
                            tf.rotation = base;
                        }
                    }
                }
            }
        }
        if near <= 0.0 {
            for arm in clear.arms.iter_mut() {
                arm.solved = [Quat::IDENTITY; 2];
                arm.shown = [Quat::IDENTITY; 2];
            }
            continue;
        }
        // Solved this frame: near, or a far body's turn ([`ARM_EVERY`]).
        if dist <= ARM_FULL_M || (frame.wrapping_add(clear.slot)) % ARM_EVERY == 0 {
            world.clear();
            let base = root.compute_affine();
            let mut ok = true;
            for &(e, parent) in &clear.nodes {
                let local = bones.get(e).map(|t| t.compute_affine()).unwrap_or_else(|_| {
                    ok = false;
                    Affine3A::IDENTITY
                });
                world.push(if parent == usize::MAX { base } else { world[parent] } * local);
            }
            if !ok {
                continue;
            }
            let parts: Vec<PosedPart> = clear.parts.iter().map(|(n, s)| PosedPart::new(s, world[*n])).collect();
            for arm in clear.arms.iter_mut() {
                arm.solved = [Quat::IDENTITY; 2];
                pts.clear();
                pts.extend(arm.samples.iter().map(|s| s.iter().filter(|(_, w, _)| *w > 0.0).fold(Vec3::ZERO, |a, (n, w, p)| a + world[*n].transform_point3(*p) * *w)));
                let rot = |a: &Affine3A| a.to_scale_rotation_translation().1;
                let (u0, l0) = (rot(&world[arm.upper]), rot(&world[arm.lower]));
                let (u, l, turn, bend) = clear_arm(world[arm.upper].translation.into(), world[arm.lower].translation.into(), u0, l0, &mut pts, &parts, ARM_MARGIN);
                if turn <= 0.0 && bend <= 0.0 {
                    continue;
                }
                cleared += 1;
                // Faded out with distance, as a rotation from the clip's; as turns of the clip's
                // local rotations.
                let (u, l) = (u0.slerp(u, near), l0.slerp(l, near));
                let p = rot(&world[arm.parent]);
                let (Ok(ub), Ok(lb)) = (bones.get(clear.nodes[arm.upper].0).map(|t| t.rotation), bones.get(clear.nodes[arm.lower].0).map(|t| t.rotation)) else { continue };
                arm.solved = [((p.inverse() * u) * ub.inverse()).normalize(), ((u.inverse() * l) * lb.inverse()).normalize()];
            }
        }
        // Shown: eased toward the solve, then put on this frame's clip.
        for arm in clear.arms.iter_mut() {
            arm.shown = [approach(arm.shown[0], arm.solved[0], dt), approach(arm.shown[1], arm.solved[1], dt)];
            if arm.shown == [Quat::IDENTITY; 2] {
                continue;
            }
            let (Ok(ub), Ok(lb)) = (bones.get(clear.nodes[arm.upper].0).map(|t| t.rotation), bones.get(clear.nodes[arm.lower].0).map(|t| t.rotation)) else { continue };
            let (uw, lw) = (rest_relative((arm.shown[0] * ub).normalize(), Quat::IDENTITY), rest_relative((arm.shown[1] * lb).normalize(), Quat::IDENTITY));
            if let Ok(mut tf) = bones.get_mut(clear.nodes[arm.upper].0) {
                tf.rotation = uw;
            }
            if let Ok(mut tf) = bones.get_mut(clear.nodes[arm.lower].0) {
                tf.rotation = lw;
            }
            arm.last = Some([(uw, ub), (lw, lb)]);
        }
    }
    stats.cleared = cleared;
    stats.micros = t0.elapsed().as_secs_f32() * 1e6;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn two_bone_reaches_a_target_in_reach_and_keeps_its_lengths() {
        let (u, k, f) = (Vec3::new(0.0, 1.0, 0.0), Vec3::new(0.0, 0.55, -0.05), Vec3::new(0.0, 0.1, 0.0));
        for a in [Vec3::new(0.0, 0.2, 0.1), Vec3::new(0.05, 0.25, -0.15), Vec3::new(0.0, 0.15, 0.02)] {
            let (q1, q2, reach) = two_bone(u, k, f, a, Vec3::NEG_Z);
            let knee = u + q1 * (k - u);
            let ankle = knee + q2 * q1 * (f - k);
            assert!((ankle - a).length() < 1e-3, "reached {ankle} for {a}");
            assert!((reach - a).length() < 1e-3);
            assert!(((knee - u).length() - (k - u).length()).abs() < 1e-4);
            // The knee still bends the way the clip's did, off the hip–target line.
            let dir = (a - u).normalize();
            let off = |p: Vec3| (p - u) - dir * (p - u).dot(dir);
            assert!(off(knee).dot(off(k)) > 0.0, "knee {knee} bends against the clip's {k}");
        }
        // Out of reach: the leg straightens toward it.
        let (q1, q2, reach) = two_bone(u, k, f, Vec3::new(0.0, -1.0, 0.0), Vec3::NEG_Z);
        let ankle = u + q1 * (k - u) + q2 * q1 * (f - k);
        assert!((ankle - reach).length() < 1e-3 && reach.y > -0.01);
    }

    /// A straight tube of radius `r` from local y 0 to 1 (`arm_clear.py`'s `circle`).
    fn tube(r: f32) -> Section {
        let mut s = Section { y: [0.0; STATIONS], c: [Vec2::ZERO; STATIONS], r: [[r; SECTORS]; STATIONS], lo: 0.0, hi: 1.0, rmin: [r; STATIONS], rmax: r, centre: Vec3::new(0.0, 0.5, 0.0), reach: 0.0 };
        for k in 0..STATIONS {
            s.y[k] = (k as f32 + 0.5) / STATIONS as f32;
        }
        s.reach = (0.5f32 + 0.5 * r).hypot(r);
        s
    }

    /// The cases `arm_clear.py --self-test` checks, with its numbers: the client and the probe
    /// clear arms the same way.
    #[test]
    fn clearance_pushes_out_by_the_margin_and_eases_in() {
        let (s, m) = (tube(0.1), Affine3A::IDENTITY);
        let v = s.push(&m, &m, Vec3::new(0.08, 0.5, 0.0), ARM_MARGIN).unwrap();
        assert!(v.y.abs() < 1e-7 && v.z.abs() < 1e-7 && (0.08 + v.x - (0.1 + ARM_MARGIN)).abs() < 1e-6, "{v}");
        // Within the easing band: pushed less, still out by at least the margin.
        let p = Vec3::new(0.0, 0.5, 0.1 + ARM_MARGIN);
        let v = s.push(&m, &m, p, ARM_MARGIN).unwrap();
        assert!(v.z > 0.0 && v.z < ARM_MARGIN && (p + v).length() >= 0.1 + ARM_MARGIN - 1e-6);
        assert!(s.push(&m, &m, Vec3::new(0.1 + 2.0 * ARM_MARGIN + 1e-5, 0.5, 0.0), ARM_MARGIN).is_none());
        // Scaled twice along x in the world: the push is in world metres.
        let m2 = Affine3A::from_scale(Vec3::new(2.0, 1.0, 1.0));
        let v = s.push(&m2, &m2.inverse(), Vec3::new(0.16, 0.5, 0.0), ARM_MARGIN).unwrap();
        assert!((0.16 + v.x - (0.2 + ARM_MARGIN)).abs() < 1e-6, "{v}");
        // The caps round off over half the smallest radius past the ends.
        assert!(s.at(1.04).unwrap().1[0] < 0.1 && s.at(1.06).is_none() && s.at(-0.04).unwrap().1[0] < 0.1 && s.at(-0.06).is_none());
        // Between sectors the radius is interpolated.
        let mut w = tube(0.1);
        for k in 0..STATIONS {
            w.r[k][0] = 0.2;
        }
        w.rmax = 0.2;
        let ang = 0.5 * std::f32::consts::TAU / SECTORS as f32;
        let v = w.push(&m, &m, Vec3::new(ang.cos(), 0.5, ang.sin()) * 0.1, ARM_MARGIN).unwrap();
        assert!(((Vec3::new(ang.cos(), 0.0, ang.sin()) * 0.1 + v).length() - (0.15 + ARM_MARGIN)).abs() < 1e-5, "{v}");
    }

    #[test]
    fn clearance_turns_the_shoulder_and_bends_the_elbow_as_the_probe_does() {
        let s = tube(0.1);
        // A shoulder above, a point 5 cm inside: mostly a turn.
        let parts = [PosedPart::new(&s, Affine3A::IDENTITY)];
        let out = |sh: Vec3, el: Vec3, pt: Vec3, u: Quat, l: Quat| sh + u * (el - sh) + l * (pt - el);
        let (sh, el, pt) = (Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 1.2, 0.0), Vec3::new(0.05, 0.5, 0.0));
        let (u, l, turn, bend) = clear_arm(sh, el, Quat::IDENTITY, Quat::IDENTITY, &mut [pt], &parts, ARM_MARGIN);
        assert!((turn.to_degrees() - 1.8494).abs() < 0.01 && (bend.to_degrees() - 0.8629).abs() < 0.01, "turn {} bend {}", turn.to_degrees(), bend.to_degrees());
        let o = out(sh, el, pt, u, l);
        assert!((o.x.hypot(o.z) - 0.10889).abs() < 2e-5, "{o}");
        // Straight below the shoulder and pushed up along the arm: the elbow lifts it.
        let parts = [PosedPart::new(&s, Affine3A::from_quat(Quat::from_rotation_z(std::f32::consts::FRAC_PI_2)))];
        let (sh, el, pt) = (Vec3::new(-0.5, 0.6, 0.0), Vec3::new(-0.35, 0.33, 0.0), Vec3::new(-0.5, 0.08, 0.0));
        let (u, l, turn, bend) = clear_arm(sh, el, Quat::IDENTITY, Quat::IDENTITY, &mut [pt], &parts, ARM_MARGIN);
        assert!(turn.to_degrees().abs() < 0.01 && (bend.to_degrees() - 9.8873).abs() < 0.01, "turn {} bend {}", turn.to_degrees(), bend.to_degrees());
        let o = out(sh, el, pt, u, l);
        assert!((o - Vec3::new(-0.5407, 0.10947, 0.0)).length() < 5e-5, "{o}");
        // Deep inside (a fifth of the radius from the axis): left be; a third of the radius from it:
        // half trusted.
        let parts = [PosedPart::new(&s, Affine3A::IDENTITY)];
        let (sh, el) = (Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 1.2, 0.0));
        let (_, _, turn, bend) = clear_arm(sh, el, Quat::IDENTITY, Quat::IDENTITY, &mut [Vec3::new(0.02, 0.5, 0.0)], &parts, ARM_MARGIN);
        assert!(turn == 0.0 && bend == 0.0);
        let (_, _, turn, bend) = clear_arm(sh, el, Quat::IDENTITY, Quat::IDENTITY, &mut [Vec3::new(0.035, 0.5, 0.0)], &parts, ARM_MARGIN);
        assert!((turn.to_degrees() - 2.3204).abs() < 0.01 && (bend.to_degrees() - 1.0828).abs() < 0.01, "turn {} bend {}", turn.to_degrees(), bend.to_degrees());
        // Nothing inside: nothing moves.
        let mut pts = [Vec3::new(0.3, 0.5, 0.0)];
        let (u, l, turn, bend) = clear_arm(Vec3::new(0.3, 2.0, 0.0), Vec3::new(0.3, 1.2, 0.0), Quat::IDENTITY, Quat::IDENTITY, &mut pts, &[PosedPart::new(&s, Affine3A::IDENTITY)], ARM_MARGIN);
        assert!(turn == 0.0 && bend == 0.0 && u == Quat::IDENTITY && l == Quat::IDENTITY);
    }

    /// The shown correction eases toward the solved one at the same pace at any frame rate, never
    /// faster than [`ARM_RATE_UP`] growing or [`ARM_RATE`] easing back, and lands on it exactly.
    #[test]
    fn the_shown_correction_eases_in_time_not_frames() {
        let t = Quat::from_rotation_y(1.0);
        let run = |fps: f32, secs: f32| {
            let (mut a, mut most) = (Quat::IDENTITY, 0.0f32);
            for _ in 0..(fps * secs).round() as usize {
                let b = approach(a, t, 1.0 / fps);
                most = most.max(gap(a, b));
                a = b;
            }
            (a, most)
        };
        let (a60, m60) = run(60.0, 1.0 / 6.0);
        let (a144, m144) = run(144.0, 1.0 / 6.0);
        let (a30, _) = run(30.0, 1.0 / 6.0);
        // A sixth of a second at the growing rate limit: 40° of the 57°, whatever the frame rate.
        for a in [a60, a144, a30] {
            assert!((gap(a, Quat::IDENTITY) - ARM_RATE_UP / 6.0).abs() < 1e-3, "{}", gap(a, Quat::IDENTITY).to_degrees());
        }
        assert!(m60 <= ARM_RATE_UP / 60.0 + 1e-5 && m144 <= ARM_RATE_UP / 144.0 + 1e-5);
        // Easing back: half as fast.
        let mut b = t;
        for _ in 0..6 {
            let c = approach(b, Quat::IDENTITY, 1.0 / 60.0);
            assert!((gap(b, c) - ARM_RATE / 60.0).abs() < 1e-4);
            b = c;
        }
        // A small gap closes exponentially, the same in time at 60 and 120 fps.
        let small = Quat::from_rotation_y(0.01);
        let mut a = Quat::IDENTITY;
        for _ in 0..6 {
            a = approach(a, small, 1.0 / 60.0);
        }
        let mut b = Quat::IDENTITY;
        for _ in 0..12 {
            b = approach(b, small, 1.0 / 120.0);
        }
        assert!((gap(a, small) - gap(b, small)).abs() < 2e-5 && (gap(a, small) - 0.01 * (-0.1f32 / ARM_TAU).exp()).abs() < 2e-5, "{} {}", gap(a, small), gap(b, small));
        // Settled: exactly the solve, so an arm that comes clear is left exactly as the clip has it.
        let mut c = small;
        for _ in 0..200 {
            c = approach(c, Quat::IDENTITY, 1.0 / 60.0);
        }
        assert!(c == Quat::IDENTITY);
        assert!(approach(t, t, 0.0) == t && gap(approach(Quat::IDENTITY, t, 0.0), Quat::IDENTITY) < 1e-6);
    }

    /// A hand already deep in a part is never taken deeper: a shallow point whose push alone turns
    /// the arm, with a deep, untrusted point that turn would drive toward the part's axis.
    #[test]
    fn the_clearance_never_takes_a_point_deeper() {
        let s = tube(0.1);
        let m = Affine3A::IDENTITY;
        let parts = [PosedPart::new(&s, m)];
        let (sh, el) = (Vec3::new(0.0, 2.0, 0.0), Vec3::new(0.0, 1.2, 0.0));
        let depth = |p: Vec3| s.contact(&m, &m, p, ARM_MARGIN).map_or(f32::NEG_INFINITY, |c| c.depth);
        // Alone, the shallow point turns the arm out toward +x.
        let (_, _, turn, _) = clear_arm(sh, el, Quat::IDENTITY, Quat::IDENTITY, &mut [Vec3::new(0.085, 0.5, 0.0)], &parts, ARM_MARGIN);
        assert!(turn > 0.0);
        for clip in [[Vec3::new(0.085, 0.5, 0.0), Vec3::new(-0.02, 0.5, 0.0)], [Vec3::new(-0.085, 0.5, 0.0), Vec3::new(0.03, 0.5, 0.01)], [Vec3::new(0.08, 0.5, 0.03), Vec3::new(-0.03, 0.45, -0.01)]] {
            let mut pts = clip;
            let (u, l, _, _) = clear_arm(sh, el, Quat::IDENTITY, Quat::IDENTITY, &mut pts, &parts, ARM_MARGIN);
            for p in clip {
                let q = sh + u * (el - sh) + l * (p - el);
                assert!(depth(q) <= depth(p).max(0.0) + ARM_DEEPER + 1e-6, "{p}: {} -> {}", depth(p), depth(q));
            }
        }
    }

    /// Near the elbow's limit its share fades: no pass bends it past [`ELBOW_MAX`], and the step
    /// at the limit is gradual.
    #[test]
    fn the_elbow_gives_way_to_the_shoulder_gradually() {
        let (r_s, r_e, axis, n) = (Vec3::new(0.0, -0.6, 0.1), Vec3::new(0.0, -0.3, 0.1), Vec3::X, Vec3::NEG_Y);
        let (_, full) = solve_step(r_s, r_e, axis, n, 0.01, 1.0);
        let (_, half) = solve_step(r_s, r_e, axis, n, 0.01, 0.5);
        let (w0, none) = solve_step(r_s, r_e, axis, n, 0.01, 0.0);
        assert!(full > half && half > 0.0 && none == 0.0 && w0.length() > 0.0);
    }

    /// Loose cloth weighted partly to the hips is left out of a thigh: a tube of thigh vertices
    /// owned by the thigh alone, and a wide skirt ring owned 60/40 by the thigh and the hips.
    #[test]
    fn loose_cloth_does_not_widen_a_thigh() {
        let names = vec![Some("J_Bip_C_Hips".to_string()), Some("J_Bip_R_UpperLeg".to_string())];
        // The hips at the origin, the thigh's joint 10 cm down; bind poses are translations.
        let ibm = [Mat4::IDENTITY, Mat4::from_translation(Vec3::new(0.0, 0.1, 0.0))];
        let (mut pos, mut joints, mut weights) = (vec![], vec![], vec![]);
        for i in 0..20 {
            let y = -0.15 - i as f32 * 0.015;
            for k in 0..16 {
                let a = k as f32 / 16.0 * std::f32::consts::TAU;
                pos.push([0.08 * a.cos(), y, 0.08 * a.sin()]);
                joints.push([1, 0, 0, 0]);
                weights.push([1.0, 0.0, 0.0, 0.0]);
                pos.push([0.15 * a.cos(), y, 0.15 * a.sin()]);
                joints.push([1, 0, 0, 0]);
                weights.push([0.6, 0.4, 0.0, 0.0]);
            }
        }
        let m = measure(&[(&pos[..], &joints[..], &weights[..], &ibm[..], names)]);
        let (_, thigh) = m.parts.iter().find(|(n, _)| *n == "J_Bip_R_UpperLeg").unwrap();
        assert!(thigh.rmax < 0.085, "{}", thigh.rmax);
    }

    /// A tapering off-centre elliptic tube fitted as the probe fits it (`arm_clear.py`'s
    /// `part_shape` on the same points gives these radii and pushes).
    #[test]
    fn a_part_is_fitted_as_the_probe_fits_it() {
        let mut pts = vec![];
        for i in 0..40 {
            let y = i as f32 / 39.0 * 0.4;
            for j in 0..25 {
                let a = 0.1 + j as f32 / 25.0 * std::f32::consts::TAU;
                let (rx, rz) = (0.09 - 0.05 * y, 0.07 - 0.03 * y);
                pts.push(Vec3::new(0.01 + rx * a.cos(), y, -0.02 + rz * a.sin()));
            }
        }
        let s = Section::fit(&pts).unwrap();
        assert!(s.lo.abs() < 1e-6 && (s.hi - 0.4).abs() < 1e-6);
        assert!((s.c[0] - Vec2::new(0.00979, -0.019887)).length() < 2e-6 && (s.c[7] - Vec2::new(0.009828, -0.019903)).length() < 2e-6);
        let r0 = [0.090023, 0.090023, 0.084226, 0.074482, 0.071646, 0.075581, 0.085125, 0.089776, 0.089776, 0.088919, 0.081637, 0.07672, 0.070752, 0.07381, 0.083399, 0.089817];
        let r7 = [0.073631, 0.073631, 0.069659, 0.063099, 0.061201, 0.063799, 0.070222, 0.073408, 0.073408, 0.072825, 0.070849, 0.064593, 0.060674, 0.06579, 0.06912, 0.073494];
        for j in 0..SECTORS {
            assert!((s.r[0][j] - r0[j]).abs() < 2e-6 && (s.r[7][j] - r7[j]).abs() < 2e-6, "sector {j}: {} {}", s.r[0][j], s.r[7][j]);
        }
        let m = Affine3A::IDENTITY;
        for (p, want) in [(Vec3::new(0.09, 0.1, -0.02), Vec3::new(0.013002, 0.0, -0.000018)), (Vec3::new(0.03, 0.3, 0.03), Vec3::new(0.006709, 0.0, 0.016588)), (Vec3::new(-0.05, 0.41, 0.0), Vec3::new(-0.011627, 0.0, 0.003868))] {
            let v = s.push(&m, &m, p, ARM_MARGIN).unwrap();
            assert!((v - want).length() < 3e-6, "{p}: {v} against {want}");
        }
        // The bounding sphere holds every vertex.
        assert!(pts.iter().all(|p| p.distance(s.centre) <= s.reach + 1e-6));
    }

    #[test]
    fn rest_relative_blending_never_takes_the_long_way() {
        let a = Quat::from_rotation_x(0.3);
        // The same rotation with the opposite sign: a naive lerp would pass through zero.
        let b = -Quat::from_rotation_x(0.5);
        let naive = (a + b) * 0.5;
        assert!(naive.length() < 0.1, "summed as they are, they nearly cancel");
        let m = (rest_relative(a, Quat::IDENTITY) + rest_relative(b, Quat::IDENTITY)).normalize();
        assert!((m.angle_between(Quat::from_rotation_x(0.4))).abs() < 1e-3);
        assert!(rest_relative(b, Quat::IDENTITY).w > 0.0);
    }
}

/// Where to photograph feet on uneven ground: `cargo test --release -p living-game -- --ignored
/// uneven_ground_spots --nocapture` lists the look-dev island's stairs and retaining walls near the
/// town and its steepest walkable slope there.
#[cfg(test)]
mod spots {
    #[test]
    #[ignore]
    fn uneven_ground_spots() {
        let land = living_rules::land::generate(7, 2048, &living_rules::land::LandParams::default());
        let town = land.settlements.iter().find(|s| s.kind == living_rules::land::SiteKind::Town).unwrap();
        let c = town.plaza.centre;
        let near = |p: (f32, f32)| ((p.0 - c.0).powi(2) + (p.1 - c.1).powi(2)).sqrt();
        let mut props: Vec<_> = land.props.iter().filter(|p| p.kind.id() == "stairs").collect();
        props.sort_by(|a, b| near(a.centre).total_cmp(&near(b.centre)));
        let walls = land.props.iter().filter(|p| p.kind.id() == "retaining_wall").min_by(|a, b| near(a.centre).total_cmp(&near(b.centre)));
        for p in props.iter().take(6).copied().chain(walls) {
            let (x, z) = p.centre;
            let (f0, f1) = ((x - p.front.0 * 2.0, z - p.front.1 * 2.0), (x + p.front.0 * 2.0, z + p.front.1 * 2.0));
            println!("{} floor {:.3} at ({x:.1}, {z:.1}) front ({:.2}, {:.2}) {}x{} m, height {:.2} m, ground behind {:.2} ahead {:.2}, {:.0} m from the plaza", p.kind.id(), p.floor_m, p.front.0, p.front.1, p.width_m, p.depth_m, p.height_m, land.height(f0.0, f0.1), land.height(f1.0, f1.1), near(p.centre));
        }
        let mut best = (0.0f32, 0.0f32, 0.0f32);
        for i in -60..60 {
            for j in -60..60 {
                let (x, z) = (c.0 + i as f32 * 2.0, c.1 + j as f32 * 2.0);
                if !land.map.at(x, z).walkable() {
                    continue;
                }
                let g = ((land.height(x + 0.5, z) - land.height(x - 0.5, z)).powi(2) + (land.height(x, z + 0.5) - land.height(x, z - 0.5)).powi(2)).sqrt();
                if g > best.0 && g < 0.35 {
                    best = (g, x, z);
                }
            }
        }
        let (_, x, z) = best;
        let (gx, gz) = (land.height(x + 0.5, z) - land.height(x - 0.5, z), land.height(x, z + 0.5) - land.height(x, z - 0.5));
        println!("steepest walkable slope under 0.35 near the town: grade {:.2} at ({x:.1}, {z:.1}), uphill ({gx:.2}, {gz:.2})", best.0);
        // Along the nearest retaining wall's top, 0.6 m back from its face.
        if let Some(w) = walls {
            let (fx, fz) = w.front;
            for k in -8..=8 {
                let d = k as f32 * 0.25;
                let (x, z) = (w.centre.0 + fx * d, w.centre.1 + fz * d);
                println!("across the wall {d:+.2} m: ({x:.2}, {z:.2}) ground {:.2} walkable {}", land.height(x, z), land.map.at(x, z).walkable());
            }
            for k in -6..=6 {
                let (x, z) = (w.centre.0 - fx * (w.depth_m * 0.5 + 0.6) + fz * k as f32, w.centre.1 - fz * (w.depth_m * 0.5 + 0.6) - fx * k as f32);
                println!("wall top {k:+}: ({x:.1}, {z:.1}) ground {:.2} walkable {}", land.height(x, z), land.map.at(x, z).walkable());
            }
        }
    }
}
