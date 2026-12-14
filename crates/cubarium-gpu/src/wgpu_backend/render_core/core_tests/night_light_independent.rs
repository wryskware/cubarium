//! NIGHT-LIGHT-TESTS: independent checks of `[light] night_direct` and `night_ambient`
//! (`weather::NightLight`) on the drawn picture: the render core's own frame, on the ray and
//! the mesh primary, at the app's smooth light (`[light] levels = 0`).
//!
//! The scene: soil everywhere, a whole emitter block, and the glow volume (the emitters' light
//! on their surroundings) lit warm over the west half of the world and dark over the east.
//! The renderer is put into midnight the way the capture does it (`set_params` with the night
//! light, `capture_day`, then a frame clock), so the look comes from the renderer's own
//! params. Expectations, never the code's output:
//! - an emitter texel draws its own colour (sRGB of its emission) whatever the sky does;
//! - lowering either knob may never brighten ground, lit by emitters or not (8-bit means
//!   over many pixels, half a step of slack);
//! - with no sky light, ground away from any emitter light is black (at most 2 of 255);
//! - the emitters' light on the ground (west minus east, in linear light, the same soil
//!   under the same sky) does not shrink as the ambient is lowered;
//! - each knob at zero leaves the other's light visible (well over a few steps).
//!
//! GPU tests skip without an adapter, as the crate's other GPU tests do.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::FrameClock;
use crate::weather::NightLight;
use crate::wgpu_backend::render_core::Primary;

const EMIT: [f32; 3] = [0.8, 0.4, 0.1];
/// The glow volume's light over the west (glow texels x 0..5, voxels x 0..20), in units of
/// full ambient light: a warm stand's, about a fifth of the day's ambient in luminance.
const GLOW: [u8; 4] = [90, 50, 20, 0];
const GLOW_WEST: u32 = 5;
/// Ground read for each half: well inside it, clear of the trilinear ramp between the glow
/// texels (centres at voxel 4i + 2: x 18..22 and, round the ring, 38..42), the emitter's
/// shadow and its corners, and the strip's edges.
const WEST: std::ops::RangeInclusive<u32> = 8..=15;
const EAST: std::ops::RangeInclusive<u32> = 25..=35;
const ROWS: std::ops::RangeInclusive<u32> = 3..=20;

fn night_rig() -> Option<Rig> {
    let mut p = params();
    p.effects.glow = true;
    p.light_levels = 0;
    rig_with_params(p)
}

fn scene() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 2..5 {
        for y in 2..5 {
            for z in 10..13 {
                s.part(x, y, z, PART_TRUNK);
            }
        }
    }
    s
}

/// Stage `scene` with style 1 a whole emitter of `EMIT` and the west's glow.
fn load_night(rig: &mut Rig, scene: &Scene) {
    rig.key += 1;
    let p = rig.r.params();
    let (gw, gh, gd) = p.glow_extent();
    // GLOW-EDGE: an emitter draws its lit pigment plus its glow; a black pigment leaves the glow alone.
    let style = VoxelStyle::new([0.0; 3], [0.0; 3], [0.0; 3]).with_emit(Some(EMIT)).emit_whole(true);
    let ok = rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        for z in 0..gd {
            for y in 0..gh {
                for x in 0..GLOW_WEST {
                    let i = (((z * gh + y) * gw + x) * 4) as usize;
                    st.glow[i..i + 4].copy_from_slice(&GLOW);
                }
            }
        }
        st.styles[1] = style;
    });
    assert!(ok, "no staging slot free");
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// Midnight under `night`, as the night sheet sets it.
fn at_midnight(rig: &mut Rig, night: NightLight, frame: u32) {
    let mut p = rig.r.params();
    p.night = night;
    rig.r.set_params(p).expect("only the night light changed");
    rig.r.capture_day = Some([0.0, 0.0, (-50f32).to_radians()]);
    let t = frame as f32;
    rig.r.set_clock(FrameClock { time: t, step: t, seconds: f64::from(t) / 20.0 });
    let l = rig.r.look();
    assert!(l.stars > 0.99 && l.day == 0.0, "not midnight: stars {}, day {}", l.stars, l.day);
    // A walk frame writes the frame's uniforms, which the core reads.
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    assert_eq!(rig.r.look().ambient_level, l.ambient_level, "the walk frame moved the look");
}

fn linear(b: u8) -> f64 {
    let s = f64::from(b) / 255.0;
    if s <= 0.04045 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

fn srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

/// One night's picture, read as: the emitter's inner pixels, and the soil tops of each half.
struct Night {
    setting: NightLight,
    rgba: Vec<u8>,
    emitter: Vec<usize>,
    west: Vec<usize>,
    east: Vec<usize>,
}

impl Night {
    /// Mean sRGB byte per channel over `px`.
    fn mean(&self, px: &[usize]) -> [f64; 3] {
        [0, 1, 2].map(|c| px.iter().map(|&p| f64::from(self.rgba[4 * p + c])).sum::<f64>() / px.len() as f64)
    }
    /// Mean linear light per channel over `px`.
    fn mean_linear(&self, px: &[usize]) -> [f64; 3] {
        [0, 1, 2].map(|c| px.iter().map(|&p| linear(self.rgba[4 * p + c])).sum::<f64>() / px.len() as f64)
    }
}

fn read(shot: Shot, setting: NightLight) -> Night {
    let (mut emitter, mut west, mut east) = (Vec::new(), Vec::new(), Vec::new());
    let (w, h) = (PIC.0 as i64, PIC.1 as i64);
    for (p, s) in shot.surface.iter().enumerate() {
        let (x, y, z) = (s[0] & 0xFFF, (s[0] >> 12) & 0x1FF, s[0] >> 21);
        if kind(*s) == 2 {
            let (px, py) = (p as i64 % w, p as i64 / w);
            let inner = (-1..=1).all(|j| {
                (-1..=1).all(|i| {
                    let (u, v) = (px + i, py + j);
                    u >= 0 && v >= 0 && u < w && v < h && kind(shot.surface[(v * w + u) as usize]) == 2
                })
            });
            if inner {
                emitter.push(p);
            }
        } else if kind(*s) == 1 && face(*s) == 1 && y == 1 && ROWS.contains(&z) {
            if WEST.contains(&x) {
                west.push(p);
            } else if EAST.contains(&x) {
                east.push(p);
            }
        }
    }
    Night { setting, rgba: shot.rgba, emitter, west, east }
}

/// The nights the tests read, on each primary: today's, each knob a third and none, both
/// none. Settings are relations to today's, never tuned numbers.
fn nights() -> Vec<(&'static str, Vec<Night>)> {
    let Some(mut rig) = night_rig() else { return Vec::new() };
    let scene = scene();
    load_night(&mut rig, &scene);
    let today = NightLight::default();
    let settings = [
        today,
        NightLight { ambient: today.ambient / 3.0, ..today },
        NightLight { ambient: 0.0, ..today },
        NightLight { direct: today.direct / 3.0, ..today },
        NightLight { direct: 0.0, ..today },
        NightLight { direct: 0.0, ambient: 0.0, ..today },
        NightLight { colour: Some([1.0, 0.0, 0.2]), ..today },
    ];
    // Straight down over the whole strip.
    let view = CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 90.0, 40.0).view(PIC);
    let mut core = rig.core();
    let mut out = Vec::new();
    let mut frame = 1;
    for (what, primary) in [("ray", Primary::Ray), ("mesh 1x", Primary::Mesh { samples: 1 })] {
        let look = CoreLook { primary, aa: Antialias::None, haze: false, water: false, life: false, ..CoreLook::default() };
        let mut shots = Vec::new();
        for n in settings {
            at_midnight(&mut rig, n, frame);
            frame += 1;
            if matches!(primary, Primary::Mesh { .. }) {
                core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
            }
            let night = read(rig.shot(&mut core, &view, look), n);
            assert!(night.emitter.len() >= 9, "{what}: {} inner emitter pixels", night.emitter.len());
            assert!(night.west.len() >= 300 && night.east.len() >= 300, "{what}: west {} east {} ground pixels", night.west.len(), night.east.len());
            shots.push(night);
        }
        out.push((what, shots));
    }
    rig.no_errors();
    out
}

fn find<'a>(shots: &'a [Night], n: NightLight) -> &'a Night {
    shots.iter().find(|s| s.setting == n).expect("a setting drawn")
}

/// Requirement 3: an emitter texel draws its own colour at any night setting, a coloured
/// moon and no sky light at all included.
#[test]
fn an_emitter_draws_its_own_colour_at_any_night_light() {
    let want = EMIT.map(srgb8);
    for (what, shots) in nights() {
        for s in &shots {
            for &p in &s.emitter {
                let got = [s.rgba[4 * p], s.rgba[4 * p + 1], s.rgba[4 * p + 2]];
                assert!(
                    (0..3).all(|c| got[c].abs_diff(want[c]) <= 1),
                    "{what} {:?}: emitter pixel {p} drawn {got:?}, its colour is {want:?}",
                    s.setting
                );
            }
        }
    }
}

/// Requirement 2, for ground in `half`: down each chain (today, the knob a third, the knob
/// at 0) the mean colour never rises by more than half an 8-bit step in any channel.
fn never_brighter(half: &str, pick: fn(&Night) -> &[usize]) {
    let today = NightLight::default();
    let chains = [
        ("night_ambient", [today, NightLight { ambient: today.ambient / 3.0, ..today }, NightLight { ambient: 0.0, ..today }]),
        ("night_direct", [today, NightLight { direct: today.direct / 3.0, ..today }, NightLight { direct: 0.0, ..today }]),
        ("night_ambient with no directional light", [NightLight { direct: 0.0, ..today }, NightLight { direct: 0.0, ambient: 0.0, ..today }, NightLight { direct: 0.0, ambient: 0.0, ..today }]),
        ("night_direct with no ambient", [NightLight { ambient: 0.0, ..today }, NightLight { direct: 0.0, ambient: 0.0, ..today }, NightLight { direct: 0.0, ambient: 0.0, ..today }]),
    ];
    for (what, shots) in nights() {
        for (knob, chain) in &chains {
            for w in chain.windows(2) {
                let (hi, lo) = (find(&shots, w[0]), find(&shots, w[1]));
                let (a, b) = (hi.mean(pick(hi)), lo.mean(pick(lo)));
                assert!(
                    (0..3).all(|c| b[c] <= a[c] + 0.5),
                    "{what}: lowering {knob} from {:?} to {:?} brightened the {half} ground from {a:.1?} to {b:.1?} (sRGB means)",
                    w[0], w[1]
                );
            }
        }
    }
}

#[test]
fn lowering_a_night_knob_never_brightens_ground_away_from_emitters() {
    never_brighter("east (no emitter light)", |n| &n.east);
}

#[test]
fn lowering_a_night_knob_never_brightens_ground_in_emitter_light() {
    never_brighter("west (in emitter light)", |n| &n.west);
}

/// Requirement 2: with both knobs at 0, unlit ground with no emitter light near is black.
#[test]
fn with_no_sky_light_ground_away_from_emitters_is_black() {
    let none = NightLight { direct: 0.0, ambient: 0.0, ..NightLight::default() };
    for (what, shots) in nights() {
        let s = find(&shots, none);
        for &p in &s.east {
            let got = [s.rgba[4 * p], s.rgba[4 * p + 1], s.rgba[4 * p + 2]];
            assert!(got.iter().all(|&c| c <= 2), "{what}: east ground pixel {p} is {got:?} with no sky light");
        }
    }
}

/// Requirement 3: the emitters' light on the ground does not shrink as the ambient is
/// lowered. Measured with no directional light as the west's soil minus the east's in linear
/// light (the same soil under the same open sky; the east has no emitter light), today's
/// ambient against none; slack: the 8-bit readback's rounding, half a step at each of the
/// four levels read (a brighter level's step is wider in linear light).
#[test]
fn the_emitters_light_on_the_ground_does_not_shrink_with_the_ambient() {
    let today = NightLight::default();
    for (what, shots) in nights() {
        let added = |n: NightLight| {
            let s = find(&shots, n);
            let (w, e) = (s.mean_linear(&s.west), s.mean_linear(&s.east));
            let half = |m: [f64; 3]| [0, 1, 2].map(|c| 0.5 * (linear((m[c].round() as u8).saturating_add(1)) - linear(m[c].round() as u8)));
            let (hw, he) = (half(s.mean(&s.west)), half(s.mean(&s.east)));
            ([0, 1, 2].map(|c| w[c] - e[c]), [0, 1, 2].map(|c| hw[c] + he[c]))
        };
        let (with_ambient, round_with) = added(NightLight { direct: 0.0, ..today });
        let (without, round_without) = added(NightLight { direct: 0.0, ambient: 0.0, ..today });
        assert!(with_ambient.iter().any(|&c| c > 0.01), "{what}: the glow adds nothing visible ({with_ambient:?}): the test is blind");
        for c in 0..3 {
            assert!(
                without[c] >= with_ambient[c] - (round_with[c] + round_without[c]),
                "{what}: channel {c}: the emitters add {} with no ambient, {} with today's",
                without[c], with_ambient[c]
            );
        }
    }
}

/// Requirement 6: either knob at zero keeps the other's light: the east's ground with only
/// the ambient, or only the directional light, is well above the black of neither.
#[test]
fn either_knob_at_zero_keeps_the_others_light_on_the_ground() {
    let today = NightLight::default();
    let none = NightLight { direct: 0.0, ambient: 0.0, ..today };
    for (what, shots) in nights() {
        let black = find(&shots, none).mean(&find(&shots, none).east);
        for (only, n) in [("the ambient", NightLight { direct: 0.0, ..today }), ("the directional light", NightLight { ambient: 0.0, ..today })] {
            let s = find(&shots, n);
            let got = s.mean(&s.east);
            assert!(
                (0..3).map(|c| got[c] - black[c]).fold(f64::MIN, f64::max) >= 6.0,
                "{what}: with only {only} the east ground is {got:.1?}, with no sky light {black:.1?}"
            );
        }
    }
}
