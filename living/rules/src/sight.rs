//! The one sight rule (docs/PERCEPTION.md, "The field of view"): whether an eye sees a spot.
//!
//! Pure, so the authority (every perception path: players' perceived sets, minds' percepts and
//! scenes, behaviour graphs, the combat feed, a player's aimed act) and the game client (its
//! sight display) decide by the same function. Its inputs are the observer's senses now (the
//! script's `senses(a)` law: sight, hearing and, when the world's `fov_on` law is on, a `field`),
//! where the eye is and which way the body faces (`body.heading` at the instant, by
//! `steer::pose`), the spot and its distance, the light on the target (the `glow` law), and
//! whether the target is already seen (the margins that keep someone at an edge from
//! flickering).
//!
//! Without a field the rule is the one the authority had before: within the wider of the
//! observer's sight and the target's glow (plus the keep margin when already seen) and a clear
//! sight line ([`Map::sight_clear`]). With a field, how far one sees depends on the angle off
//! facing: full sight (or a light's glow) within `focal_deg`, `side_share` of it (or the glow)
//! out to `side_deg`, and nothing beyond, except all round within `near_m`. Someone already
//! seen keeps `margin_deg` more on each angle, as they keep the keep margin on the distance.

use crate::det::Det;
use crate::map::Map;
use crate::steer::wrap;

/// How the eye's view narrows away from facing (`senses(a).field`; degrees off the heading on
/// either side, metres). Every value is the world's law (`fov_*` in `laws()`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Field {
    /// Full sight within this angle of facing.
    pub focal_deg: f32,
    /// Side vision out to this angle.
    pub side_deg: f32,
    /// How far side vision reaches, as a share of sight.
    pub side_share: f32,
    /// All round within this distance (the law gives less in the dark).
    pub near_m: f32,
    /// Someone already seen stays seen this many degrees past an edge.
    pub margin_deg: f32,
}

/// An observer's selected gaze. Discriminants are used by the authority protocol.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(u8)]
pub enum GazeBand {
    #[default]
    Middle = 0,
    Far = 1,
    Near = 2,
}

impl GazeBand {
    pub const ALL: [Self; 3] = [Self::Middle, Self::Far, Self::Near];

    pub fn name(self) -> &'static str {
        match self {
            Self::Middle => "middle",
            Self::Far => "far",
            Self::Near => "near",
        }
    }

    /// Resolve a target zoom using the last selected band for the boundary dead zones.
    pub fn at_zoom(self, zoom: f32) -> Self {
        if !zoom.is_finite() {
            return self;
        }
        const FAR: f32 = 0.275;
        const NEAR: f32 = 0.775;
        const HYSTERESIS: f32 = 0.025;
        let far_edge = FAR + if self == Self::Far { HYSTERESIS } else { -HYSTERESIS };
        let near_edge = NEAR + if self == Self::Near { -HYSTERESIS } else { HYSTERESIS };
        if zoom <= far_edge {
            Self::Far
        } else if zoom > near_edge {
            Self::Near
        } else {
            Self::Middle
        }
    }
}

impl TryFrom<u8> for GazeBand {
    type Error = &'static str;

    fn try_from(value: u8) -> Result<Self, Self::Error> {
        Self::ALL.get(usize::from(value)).copied().ok_or("invalid gaze band")
    }
}

/// Effective bounds supplied by the enabled gaze law.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Gaze {
    pub band: GazeBand,
    pub ceiling: f32,
    pub ground: f32,
    /// Maximum target glow under the world's current light.
    pub glow: f32,
}

/// What a creature senses now (`senses(a)`): how far it sees and hears, in tiles (a tile is one
/// metre), and how its view narrows away from facing (none: the same in every direction).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Senses {
    pub sight: f32,
    pub hearing: f32,
    pub field: Option<Field>,
    pub gaze: Option<Gaze>,
}

impl Senses {
    pub fn bound(&self, radius: f32) -> f32 {
        self.gaze.map_or(radius, |gaze| radius.min(gaze.ceiling))
    }

    /// Senses without a field (sight the same all round).
    pub fn round(sight: f32, hearing: f32) -> Self {
        Self { sight, hearing, field: None, gaze: None }
    }
}

/// How far an eye with `senses` sees in a direction `off` radians from where its body faces, a
/// target with `glow` (the `glow` law: 0 without a light on it). `kept` is the keep margin in
/// metres when the target is already seen (`keep_seen_m`), else `None`. A client draws the
/// field from this.
pub fn reach(senses: &Senses, off: f32, glow: f32, kept: Option<f32>) -> f32 {
    let keep = kept.unwrap_or(0.0);
    let lit = senses.sight.max(glow);
    let Some(f) = senses.field else { return senses.bound(lit + keep) };
    let margin = if kept.is_some() { f.margin_deg } else { 0.0 };
    let deg = wrap(off).abs().to_degrees();
    let ahead = if deg <= f.focal_deg + margin {
        lit
    } else if deg <= f.side_deg + margin {
        (senses.sight * f.side_share).max(glow)
    } else {
        0.0
    };
    senses.bound(ahead.max(f.near_m.min(senses.sight)) + keep)
}

/// Whether an eye at `eye`, its body facing `heading` (radians, `body.heading`), with `senses`,
/// sees `at`, `dist` away: within [`reach`] in that direction and with a clear sight line. `glow`
/// is the light on the target; `kept` the keep margin when it is already seen.
#[allow(clippy::too_many_arguments)]
pub fn sees(map: &Map, eye: (f32, f32), heading: f32, at: (f32, f32), dist: f32, senses: &Senses, glow: f32, kept: Option<f32>) -> bool {
    within(eye, heading, at, dist, senses, glow, kept) && map.sight_clear(eye, at)
}

/// The distance and angle part of [`sees`], without the sight line.
pub fn within(eye: (f32, f32), heading: f32, at: (f32, f32), dist: f32, senses: &Senses, glow: f32, kept: Option<f32>) -> bool {
    // Inside the nearest reach the field allows in any direction, the angle does not matter.
    let floor = match senses.field {
        None => senses.sight.max(glow),
        Some(f) => f.near_m.min(senses.sight),
    } + kept.unwrap_or(0.0);
    if dist <= senses.bound(floor) {
        return true;
    }
    if senses.field.is_none() {
        return false;
    }
    dist <= reach(senses, off_facing(eye, heading, at), glow, kept)
}

/// The angle (radians, -π..π) between where a body at `eye` faces and the direction to `at`.
pub fn off_facing(eye: (f32, f32), heading: f32, at: (f32, f32)) -> f32 {
    wrap((at.1 - eye.1).d_atan2(at.0 - eye.0) - heading)
}

/// The eight compass ways, clockwise from north (`+y` is south on the world's map).
pub const COMPASS8: [&str; 8] = ["north", "north-east", "east", "south-east", "south", "south-west", "west", "north-west"];

/// Which of the eight compass ways `to` lies from `from` (0 north, clockwise; `+y` is south).
pub fn compass8(from: (f32, f32), to: (f32, f32)) -> u8 {
    // North is -y: an angle measured clockwise from north.
    let a = (to.0 - from.0).d_atan2(-(to.1 - from.1));
    (((a.to_degrees() + 360.0 + 22.5) % 360.0) / 45.0) as u8 % 8
}

/// How a sound's distance is told: 0 near, 1 close, 2 far (the world's `heard_near_m` and
/// `heard_close_m` laws).
pub fn heard_band(dist: f32, near_m: f32, close_m: f32) -> u8 {
    if dist <= near_m {
        0
    } else if dist <= close_m {
        1
    } else {
        2
    }
}

/// Where a sound heard at `to` from `from` seems to be, as a listener is told it (the
/// `perceived_sound_on` law, perception parity): only its compass way (`compass8`) and its band
/// (`heard_band`), the same two a player's `heard_sounds` row carries, made into a point on that
/// way at the middle of the band (near: half of `near_m`; close: between `near_m` and `close_m`;
/// far: between `close_m` and the listener's `hearing`). The point measures back to the same way
/// and band, and nothing finer of where the sound is survives.
pub fn heard_point(from: (f32, f32), to: (f32, f32), near_m: f32, close_m: f32, hearing: f32) -> (f32, f32) {
    let way = compass8(from, to) as f32 * std::f32::consts::FRAC_PI_4;
    let (near_m, close_m) = (near_m.max(0.0), close_m.max(near_m.max(0.0)));
    let d = match heard_band((to.0 - from.0).d_hypot(to.1 - from.1), near_m, close_m) {
        0 => near_m * 0.5,
        1 => (near_m + close_m) * 0.5,
        _ => close_m + (hearing - close_m).max(2.0) * 0.5,
    };
    // North is -y, clockwise: east is +x.
    (from.0 + d * way.d_sin(), from.1 - d * way.d_cos())
}

/// Scene key under which a mind's scene lists what it hears but does not see (while its sight
/// has a field).
pub const HEARD: &str = "you hear (out of sight)";

/// What a listener is told of a sound, in a person's words: what it sounds like, where it is
/// from the way the body faces and by the compass, and how far ("a person, behind you to the
/// south-west, close").
pub fn heard_words(kind: &str, eye: (f32, f32), heading: f32, at: (f32, f32), band: u8) -> (String, String, &'static str) {
    let what = if kind == "creature" { "something moving".to_string() } else { format!("{} {kind}", if kind.starts_with(['a', 'e', 'i', 'o', 'u']) { "an" } else { "a" }) };
    let way = COMPASS8[compass8(eye, at) as usize];
    let rel = relative(off_facing(eye, heading, at));
    (what, format!("{rel}, to the {way}"), HEARD_BANDS[band.min(2) as usize])
}

/// The words for a heard band.
pub const HEARD_BANDS: [&str; 3] = ["near", "close", "far"];

/// Where something lies relative to where a body faces, in a person's words: "ahead", "to your
/// left", "to your right", "behind you" (+y is south, so a positive angle off facing turns
/// clockwise on the map: to the right).
pub fn relative(off: f32) -> &'static str {
    let d = off.to_degrees();
    if d.abs() <= 45.0 {
        "ahead"
    } else if d.abs() >= 135.0 {
        "behind you"
    } else if d > 0.0 {
        "to your right"
    } else {
        "to your left"
    }
}

/// The band of whole metres round `d` over which a law's answers by distance (`answers[m]`, the
/// answer at `m` metres, as `perceived_of` reads `p.dist`) equal the answer at `d`: the first and
/// last metre of the run of equal answers that holds `d`, inclusive. The last is at most the last
/// metre `answers` covers, which says nothing of farther metres. `d` must be within `answers`.
pub fn law_band<T: PartialEq>(answers: &[T], d: usize) -> (usize, usize) {
    let at = &answers[d];
    let lo = answers[..d].iter().rposition(|a| a != at).map_or(0, |i| i + 1);
    let hi = answers[d..].iter().position(|a| a != at).map_or(answers.len() - 1, |i| d + i - 1);
    (lo, hi)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::map::{Map, Terrain};

    fn open() -> Map {
        Map { w: 64, h: 64, tiles: vec![Terrain::Grass as u8; 64 * 64], blocked: Default::default(), cover: None, opaque: Default::default(), nav: Default::default() }
    }

    /// A heard sound's point keeps its compass way and band and nothing finer: measured back
    /// from the listener it has the same way and band, and two sounds with one way and band are
    /// one point (`perceived_sound_on`).
    #[test]
    fn a_heard_point_is_its_way_and_band() {
        let from = (40.3, 17.8);
        for (near, close, hearing) in [(5.0, 15.0, 9.0), (5.0, 15.0, 30.0), (3.0, 8.0, 20.0), (0.0, 4.0, 12.0)] {
            let mut points: std::collections::HashMap<(u8, u8), (f32, f32)> = Default::default();
            for k in 0..720 {
                let a = k as f32 * 0.5f32.to_radians();
                for d in [0.3f32, 1.0, 2.4, 4.9, 5.2, 7.7, 11.0, 14.9, 15.5, 22.0, 29.0] {
                    let to = (from.0 + d * a.cos(), from.1 + d * a.sin());
                    let (way, band) = (compass8(from, to), heard_band(d, near, close));
                    let p = heard_point(from, to, near, close, hearing);
                    let back = (p.0 - from.0).hypot(p.1 - from.1);
                    assert_eq!((compass8(from, p), heard_band(back, near, close)), (way, band), "{to:?} at {d} m ({near}, {close}, {hearing})");
                    let q = *points.entry((way, band)).or_insert(p);
                    assert!((q.0 - p.0).abs() < 1e-4 && (q.1 - p.1).abs() < 1e-4, "one way and band, one point");
                }
            }
        }
        // North is -y, east +x: a sound due east and close (between 5 and 15 m) is 10 m east.
        let p = heard_point((0.0, 0.0), (12.0, 0.3), 5.0, 15.0, 30.0);
        assert!((p.0 - 10.0).abs() < 1e-4 && p.1.abs() < 1e-4, "{p:?}");
    }

    /// The shipped starting values (`laws()`'s `fov_*`) by day.
    fn day() -> Senses {
        Senses { sight: 11.0, hearing: 9.0, gaze: None, field: Some(Field { focal_deg: 70.0, side_deg: 110.0, side_share: 1.0 / 3.0, near_m: 3.0, margin_deg: 10.0 }) }
    }

    /// A spot `d` metres away at `deg` degrees off an eye at (32, 32) facing east.
    fn at(deg: f32, d: f32) -> (f32, f32) {
        let a = deg.to_radians();
        (32.0 + d * a.cos(), 32.0 + d * a.sin())
    }

    fn sees_at(s: &Senses, deg: f32, d: f32, glow: f32, kept: Option<f32>) -> bool {
        sees(&open(), (32.0, 32.0), 0.0, at(deg, d), d, s, glow, kept)
    }

    #[test]
    fn the_field_has_three_zones_and_the_near_ring() {
        let s = day();
        // Focal: full sight within ±70°.
        assert!(sees_at(&s, 0.0, 10.9, 0.0, None));
        assert!(sees_at(&s, 69.0, 10.9, 0.0, None) && sees_at(&s, -69.0, 10.9, 0.0, None));
        assert!(!sees_at(&s, 0.0, 11.1, 0.0, None));
        // Side: a third of sight out to ±110°.
        assert!(sees_at(&s, 90.0, 3.6, 0.0, None) && sees_at(&s, -109.0, 3.6, 0.0, None));
        assert!(!sees_at(&s, 90.0, 3.8, 0.0, None) && !sees_at(&s, 75.0, 5.0, 0.0, None));
        // Behind: only the near ring.
        assert!(sees_at(&s, 180.0, 2.9, 0.0, None) && sees_at(&s, 130.0, 2.9, 0.0, None));
        assert!(!sees_at(&s, 180.0, 3.1, 0.0, None) && !sees_at(&s, 111.0, 3.5, 0.0, None));
    }

    #[test]
    fn the_margin_keeps_someone_seen_past_each_edge() {
        let s = day();
        // 75° is beyond the focal edge: not seen afresh at 8 m, kept when already seen.
        assert!(!sees_at(&s, 75.0, 8.0, 0.0, None));
        assert!(sees_at(&s, 75.0, 8.0, 0.0, Some(1.0)));
        assert!(!sees_at(&s, 81.0, 8.0, 0.0, Some(1.0)), "the margin is 10°");
        // Past the side edge, and the keep metre on the distance.
        assert!(!sees_at(&s, 115.0, 3.5, 0.0, None) && sees_at(&s, 115.0, 3.5, 0.0, Some(1.0)));
        assert!(sees_at(&s, 0.0, 11.9, 0.0, Some(1.0)) && !sees_at(&s, 0.0, 12.1, 0.0, Some(1.0)));
        assert!(sees_at(&s, 180.0, 3.9, 0.0, Some(1.0)), "the near ring keeps the metre too");
    }

    #[test]
    fn glow_shows_a_lit_figure_only_in_the_field() {
        // Night: sight 6, near 2 in the dark; a lit figure glows 28 m.
        let mut s = day();
        s.sight = 6.0;
        s.field.as_mut().unwrap().near_m = 2.0;
        assert!(sees_at(&s, 0.0, 25.0, 28.0, None), "ahead, lit");
        assert!(sees_at(&s, 100.0, 25.0, 28.0, None), "in side vision, lit");
        assert!(!sees_at(&s, 150.0, 25.0, 28.0, None), "behind, lit: not seen");
        assert!(!sees_at(&s, 150.0, 2.5, 28.0, None) && sees_at(&s, 150.0, 1.9, 28.0, None));
        // Without a field the glow is seen all round, as before.
        let round = Senses::round(6.0, 9.0);
        assert!(sees_at(&round, 150.0, 25.0, 28.0, None));
    }

    #[test]
    fn without_a_field_the_answer_is_the_old_rule() {
        // The old rule: `dist <= max(sight, glow) (+ keep when seen) && map.sight_clear`.
        let mut m = open();
        for y in 0..64 {
            m.set(40, y, Terrain::Wall);
        }
        let old = |eye: (f32, f32), to: (f32, f32), d: f32, sight: f32, glow: f32, kept: Option<f32>| d <= sight.max(glow) + kept.unwrap_or(0.0) && m.sight_clear(eye, to);
        let eye = (32.0, 32.0);
        let mut n = 0;
        for sight in [6.0, 9.0, 11.0, 48.0] {
            for glow in [0.0, 28.0] {
                for kept in [None, Some(1.0)] {
                    for i in 0..360 {
                        for d in [0.0, 0.5, 2.0, 5.9, 6.1, 10.0, 11.5, 20.0, 30.0] {
                            for heading in [0.0, 1.0, -2.5] {
                                let a = (i as f32).to_radians();
                                let to = (eye.0 + d * a.cos(), eye.1 + d * a.sin());
                                let s = Senses::round(sight, 9.0);
                                assert_eq!(sees(&m, eye, heading, to, d, &s, glow, kept), old(eye, to, d, sight, glow, kept), "{sight} {glow} {kept:?} {i}° {d}");
                                n += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(n > 100_000);
    }

    #[test]
    fn gaze_zoom_has_boundary_hysteresis() {
        use GazeBand::{Far, Middle, Near};
        assert_eq!(Middle.at_zoom(0.251), Middle);
        assert_eq!(Middle.at_zoom(0.249), Far);
        assert_eq!(Far.at_zoom(0.299), Far);
        assert_eq!(Far.at_zoom(0.301), Middle);
        assert_eq!(Middle.at_zoom(0.799), Middle);
        assert_eq!(Middle.at_zoom(0.801), Near);
        assert_eq!(Near.at_zoom(0.751), Near);
        assert_eq!(Near.at_zoom(0.749), Middle);
        assert_eq!(Near.at_zoom(0.0), Far);
        assert_eq!(Far.at_zoom(1.0), Near);
    }

    #[test]
    fn gaze_ceiling_applies_to_glow_and_keep() {
        let mut s = day();
        s.gaze = Some(Gaze { band: GazeBand::Near, ceiling: 12.0, ground: 8.0, glow: 28.0 });
        assert!(sees_at(&s, 20.0, 12.0, 28.0, None));
        assert!(!sees_at(&s, 20.0, 12.1, 28.0, None));
        assert!(!sees_at(&s, 20.0, 12.1, 28.0, Some(1.0)));
        assert!(sees_at(&s, 115.0, 3.5, 0.0, Some(1.0)));
    }

    #[test]
    fn walls_hide_inside_the_field_too() {
        let mut m = open();
        m.set(36, 32, Terrain::Wall);
        assert!(!sees(&m, (32.5, 32.5), 0.0, (40.5, 32.5), 8.0, &day(), 0.0, None));
        // The near ring sees round, not through.
        assert!(!sees(&m, (35.5, 32.5), std::f32::consts::PI, (37.5, 32.5), 2.0, &day(), 0.0, None));
    }

    #[test]
    fn compass_bands_and_words() {
        let o = (10.0, 10.0);
        assert_eq!(COMPASS8[compass8(o, (10.0, 0.0)) as usize], "north");
        assert_eq!(COMPASS8[compass8(o, (20.0, 10.0)) as usize], "east");
        assert_eq!(COMPASS8[compass8(o, (0.0, 20.0)) as usize], "south-west");
        assert_eq!(COMPASS8[compass8(o, (3.0, 3.0)) as usize], "north-west");
        assert_eq!((heard_band(5.0, 5.0, 15.0), heard_band(5.1, 5.0, 15.0), heard_band(15.1, 5.0, 15.0)), (0, 1, 2));
        // Facing east: south (+y) is to the right.
        assert_eq!(relative(off_facing(o, 0.0, (10.0, 20.0))), "to your right");
        assert_eq!(relative(off_facing(o, 0.0, (0.0, 10.0))), "behind you");
    }

    #[test]
    fn a_law_band_is_the_run_of_equal_answers_round_a_distance() {
        // Cullet's shape: made out within 24 m, too far away to make out beyond.
        let far: Vec<bool> = (0..64).map(|m| m > 24).collect();
        assert_eq!(law_band(&far, 0), (0, 24));
        assert_eq!(law_band(&far, 3), (0, 24));
        assert_eq!(law_band(&far, 24), (0, 24));
        assert_eq!(law_band(&far, 25), (25, 63), "the last covered metre, nothing beyond");
        assert_eq!(law_band(&far, 63), (25, 63));
        // Several cuts, and an answer that comes back: each run is its own band.
        let a = [1, 1, 2, 2, 2, 1, 3];
        assert_eq!(law_band(&a, 1), (0, 1));
        assert_eq!(law_band(&a, 2), (2, 4));
        assert_eq!(law_band(&a, 4), (2, 4));
        assert_eq!(law_band(&a, 5), (5, 5));
        assert_eq!(law_band(&a, 6), (6, 6));
        assert_eq!(law_band(&[7], 0), (0, 0));
        // Every metre in a band has the answer at the metre asked about.
        for d in 0..a.len() {
            let (lo, hi) = law_band(&a, d);
            assert!((lo..=hi).all(|m| a[m] == a[d]) && (lo == 0 || a[lo - 1] != a[d]) && (hi == a.len() - 1 || a[hi + 1] != a[d]));
        }
    }
}
