//! SKY-TESTS: independent checks of RC-SKY's passes over the render core (the sky, the haze
//! by distance, the weather and the bloom; `render_core/sky.rs`, `shaders/rcore_sky.wgsl`,
//! `shaders/rcore_bloom.wgsl`) and the core's outputs they read (the colour's sky share in
//! alpha, the emitter light in `surface.w`). Expectations come from the documented rules, ray
//! geometry worked on the CPU, tiny hand-built scenes and comparisons between switches, never
//! from recorded pictures. A child of `core_tests`, sharing its rig (the 40 x 24 x 24 volume,
//! the 96 x 64 picture); the GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::super::sky::{REFERENCE_FOV_DEG, REFERENCE_ROWS, REFERENCE_SCALE, focus_depth, sky_raster, view_focus_depth};
use super::super::rock_look::RockDraw;
use super::super::{DEFAULT_THRESHOLD, SkyMap};
use super::*;
use crate::weather::{Look, Rain, Weather, WeatherEase};

// --- small helpers ------------------------------------------------------------------------------

fn srgb8(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 { c * 12.92 } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 };
    (s * 255.0).round() as u8
}

fn linear(b: u8) -> f32 {
    let s = f32::from(b) / 255.0;
    if s <= 0.040_45 { s / 12.92 } else { ((s + 0.055) / 1.055).powf(2.4) }
}

/// IEEE half to f32 (normal and zero halves are all these tests read).
fn half(bits: u16) -> f32 {
    let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((bits >> 10) & 0x1F);
    let man = f32::from(bits & 0x3FF);
    match exp {
        0 => sign * man * 2f32.powi(-24),
        31 => f32::NAN,
        e => sign * (1.0 + man / 1024.0) * 2f32.powi(e - 15),
    }
}

/// The last frame's final colour's alpha (the core's `outputs().colour`), a pixel.
fn alphas(gpu: &Gpu, core: &RenderCore) -> Vec<f32> {
    let bytes = read_raw(gpu, &core.targets.as_ref().unwrap().final_colour(core.drew_water).texture, 8);
    bytes.chunks_exact(8).map(|t| half(u16::from_le_bytes([t[6], t[7]]))).collect()
}

fn pixels() -> usize {
    (PIC.0 * PIC.1) as usize
}

/// A sky look: these tests say every switch they rely on.
fn sky(on: bool, weather: bool, bloom: bool) -> SkyLook {
    SkyLook { on, map: SkyMap::Backdrop, haze: HazeRule::WorldZ, weather, bloom, focus_depth: 0.0 }
}

impl Rig {
    /// Stage `scene` with style 1 = `style`, force `look`, and draw a walk frame (which
    /// writes the world inputs the core reads).
    fn load_styled(&mut self, scene: &Scene, style: VoxelStyle, look: Look) {
        self.key += 1;
        let p = self.r.params();
        let ok = self.r.stage([self.key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.copy_from_slice(&scene.sky);
            st.canopy.fill(0);
            st.glow.fill(0);
            st.styles[1] = style;
        });
        assert!(ok, "no staging slot free");
        self.r.force_look_for_test(look);
        self.target.draw(&self.gpu, &mut self.r, ()).expect("walk frame");
    }
}

const EMIT: [f32; 3] = [0.8, 0.4, 0.1];

fn emitter_style() -> VoxelStyle {
    // GLOW-EDGE: an emitter draws its lit pigment plus its glow; a black pigment leaves the glow alone.
    VoxelStyle::new([0.0; 3], [0.0; 3], [0.0; 3]).with_emit(Some(EMIT)).emit_whole(true)
}

/// The floor and a 3 x 3 x 3 block of whole-emitting stamped cells on it.
fn emitter_scene() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 18..21 {
        for y in 2..5 {
            for z in 10..13 {
                s.part(x, y, z, PART_TRUNK);
            }
        }
    }
    s
}

fn emitter_view() -> CoreView {
    CoreCamera::perspective([19.5, 3.0, 11.5], 20.0, 35.0, 60.0, 30.0).view(PIC)
}

// --- coverage: the colour's alpha is the pixel's share of samples that met something -----------

/// Where the ray `(o, d)` meets the floor slab (y 0..2, z 0..D, every x: the floor covers the
/// whole ring) grown by `e` on every side, within `reach`.
fn meets_floor(o: Vec3, d: Vec3, e: f32, reach: f32) -> bool {
    let mut t0 = 0.0f32;
    let mut t1 = reach;
    for (axis, lo, hi) in [(1usize, 0.0f32, 2.0f32), (2, 0.0, D as f32)] {
        let (lo, hi) = (lo - e, hi + e);
        if d[axis].abs() < 1e-9 {
            if o[axis] < lo || o[axis] > hi {
                return false;
            }
            continue;
        }
        let (a, b) = ((lo - o[axis]) / d[axis], (hi - o[axis]) / d[axis]);
        t0 = t0.max(a.min(b));
        t1 = t1.min(a.max(b));
    }
    t0 <= t1
}

/// How many of a pixel's 3 x 3 samples (at `(i + 0.5) / 3` across it, the core's reference
/// and refine positions) meet the floor, or `None` when one is within float reach of its edge.
fn floor_hits(view: &CoreView, x: u32, y: u32) -> Option<u32> {
    let e = 2e-3;
    let mut hits = 0;
    for j in 0..3 {
        for i in 0..3 {
            let q = [x as f32 + (i as f32 + 0.5) / 3.0, y as f32 + (j as f32 + 0.5) / 3.0];
            let (o, d) = view.rays.at(q);
            let (wide, narrow) = (meets_floor(o, d, e, view.rays.reach), meets_floor(o, d, -e, view.rays.reach));
            if wide != narrow {
                return None;
            }
            hits += u32::from(wide);
        }
    }
    Some(hits)
}

/// The colour's alpha is the share of the pixel's samples that met something: 0 where every
/// sample is sky, 1 where every one meets the floor, k/9 on an edge, from the core's 3 x 3
/// reference everywhere and from the adaptive refine at the pixels it lists (its other pixels
/// keep their centre ray's 0 or 1). Rejects an alpha left at 1, a sky test on the centre ray
/// only, and a refine that drops or double-counts its centre sample.
#[test]
fn colour_alpha_is_the_share_of_a_pixels_samples_that_met_something() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let views = [
        CoreCamera::perspective([20.0, 2.0, 12.0], 0.0, 30.0, 60.0, 40.0).view(PIC),
        CoreCamera::orthographic([20.0, 2.0, 12.0], 25.0, 30.0, 30.0).view(PIC),
    ];
    for (v, view) in views.iter().enumerate() {
        for (what, aa) in [
            ("3x3 everywhere", Antialias::Everywhere { samples: 3 }),
            ("adaptive", Antialias::Adaptive { threshold: DEFAULT_THRESHOLD }),
        ] {
            let mut core = rig.core();
            let look = CoreLook { aa, ..CoreLook::default() };
            rig.shot(&mut core, view, look);
            let alpha = alphas(&rig.gpu, &core);
            let refined: std::collections::HashSet<(u32, u32)> = refined_pixels(&rig.gpu, &core).into_iter().collect();
            let (mut checked, mut ties, mut partial, mut zero, mut one) = (0, 0, 0, 0, 0);
            let mut wrong = Vec::new();
            for y in 0..PIC.1 {
                for x in 0..PIC.0 {
                    let Some(hits) = floor_hits(view, x, y) else {
                        ties += 1;
                        continue;
                    };
                    let all = matches!(aa, Antialias::Everywhere { .. }) || refined.contains(&(x, y));
                    let want = if all {
                        hits as f32 / 9.0
                    } else {
                        // The centre sample (i = j = 1).
                        let (o, d) = view.rays.at([x as f32 + 0.5, y as f32 + 0.5]);
                        f32::from(u8::from(meets_floor(o, d, 0.0, view.rays.reach)))
                    };
                    let got = alpha[(y * PIC.0 + x) as usize];
                    checked += 1;
                    if (got - want).abs() > 3e-3 {
                        wrong.push((x, y, got, want, all));
                    }
                    if got > 0.05 && got < 0.95 {
                        partial += 1;
                    }
                    zero += usize::from(got == 0.0);
                    one += usize::from(got == 1.0);
                }
            }
            assert!(ties * 20 <= pixels(), "view {v} {what}: {ties} pixels on a float tie");
            assert!(wrong.is_empty(), "view {v} {what}: {} of {checked} pixels' alpha is not their sample share, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
            assert!(partial > 0 && zero > 0 && one > 0, "view {v} {what}: the view must show sky, floor and edges ({zero} / {one} / {partial})");
            rig.no_errors();
        }
    }
}

// --- the emitter light in surface.w ----------------------------------------------------------

/// An emitter texel's `surface.w` is the light it sends the bloom: its drawn colour less the
/// haze in front (`drawn - h * haze colour`), sRGB-encoded with pack4x8unorm (x in the low
/// byte); every other texel's is 0. Unhazed, that is the style's emissive colour, drawn unlit
/// at full value, so the picture shows the same bytes. Hazed, `h` is read off the drawn pixel
/// (`drawn = mix(emit, haze colour, h)`). Rejects a lost or swapped channel, a linear (not
/// sRGB) encoding, emission left on non-emitters, and the hazed colour sent whole.
#[test]
fn surface_w_carries_an_emitters_light_less_the_haze_and_is_zero_elsewhere() {
    let Some(mut rig) = rig() else { return };
    let haze_colour = [0.2f32, 0.6, 1.0];
    let look = Look { haze: haze_colour, ..crate::weather::noon(&rig.r.params()) };
    rig.load_styled(&emitter_scene(), emitter_style(), look);
    let view = emitter_view();
    for hazed in [false, true] {
        let mut core = rig.core();
        let shot = rig.shot(&mut core, &view, CoreLook { aa: Antialias::None, haze: hazed, ..CoreLook::default() });
        let (mut emitters, mut wrong) = (0, Vec::new());
        for (p, s) in shot.surface.iter().enumerate() {
            let w = s[3].to_le_bytes();
            if kind(*s) != 2 {
                if s[3] != 0 {
                    wrong.push((p, "non-emitter", w, [0; 3]));
                }
                continue;
            }
            emitters += 1;
            let drawn: Vec<f32> = (0..3).map(|c| linear(shot.rgba[4 * p + c])).collect();
            let want: [u8; 3] = if hazed {
                // h from the blue channel, where the emitter and the haze differ most.
                let h = ((drawn[2] - EMIT[2]) / (haze_colour[2] - EMIT[2])).clamp(0.0, 1.0);
                [0, 1, 2].map(|c| srgb8(drawn[c] - h * haze_colour[c]))
            } else {
                assert!((0..3).all(|c| shot.rgba[4 * p + c].abs_diff(srgb8(EMIT[c])) <= 1), "pixel {p}: an emitter not drawn at its colour: {:?}", &shot.rgba[4 * p..4 * p + 3]);
                EMIT.map(srgb8)
            };
            if (0..3).any(|c| w[c].abs_diff(want[c]) > 2) || w[3] != 0 {
                wrong.push((p, "emitter", w, want));
            }
        }
        assert!(emitters >= 30, "hazed {hazed}: the block shows {emitters} emitter pixels");
        assert!(wrong.is_empty(), "hazed {hazed}: {} pixels' surface.w is wrong, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        rig.no_errors();
    }
}

// --- the sky pass ------------------------------------------------------------------------------

/// With its weather and bloom off, the sky pass only puts the whole sky in for the sky share:
/// every pixel whose samples all met something (alpha 1) is exactly the core's own, while the
/// sky's pixels change. `on: false` draws the core's placeholder sky exactly, also after the
/// passes were on (no stale sky), and turning them on again draws what a core that had them on
/// from the start draws. Rejects a pass that ignores the share (repaints the ground), and a
/// resolve still bound to the sky's picture once it is off.
#[test]
fn the_sky_pass_changes_only_the_sky_share_and_off_is_the_placeholder() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let view = CoreCamera::perspective([20.0, 4.0, 12.0], 30.0, 20.0, 60.0, 40.0).view(PIC);
    let look = CoreLook { aa: Antialias::None, ..CoreLook::default() };
    let mut core = rig.core();
    core.set_sky(sky(false, false, false));
    let off = rig.shot(&mut core, &view, look).rgba;
    assert!(core.outputs().unwrap().shown.is_none(), "off: no sky picture is offered");
    let alpha = alphas(&rig.gpu, &core);
    core.set_sky(sky(true, false, false));
    let on = rig.shot(&mut core, &view, look).rgba;
    assert!(core.outputs().unwrap().shown.is_some(), "on: the sky picture is offered");
    core.set_sky(sky(false, false, false));
    let off_again = rig.shot(&mut core, &view, look).rgba;
    core.set_sky(sky(true, false, false));
    let on_again = rig.shot(&mut core, &view, look).rgba;
    let mut fresh = rig.core();
    fresh.set_sky(sky(true, false, false));
    let on_fresh = rig.shot(&mut fresh, &view, look).rgba;
    rig.no_errors();

    assert!(off_again == off, "off after on is not the placeholder picture");
    assert!(on_again == on && on_fresh == on, "on after off is not the sky passes' picture");
    let (mut ground, mut sky_px, mut sky_changed, mut ground_changed) = (0, 0, 0, 0);
    for p in 0..pixels() {
        if alpha[p] == 1.0 {
            ground += 1;
            ground_changed += usize::from(step(&on, &off, p) != 0);
        } else if alpha[p] == 0.0 {
            sky_px += 1;
            sky_changed += usize::from(step(&on, &off, p) >= 2);
        }
    }
    assert!(ground > 500 && sky_px > 500, "the view shows {ground} ground and {sky_px} sky pixels");
    assert_eq!(ground_changed, 0, "the sky pass changed {ground_changed} of {ground} pixels with no sky in them");
    assert!(sky_changed * 10 >= sky_px, "the whole sky replaced the placeholder at only {sky_changed} of {sky_px} sky pixels");
}

fn weather_look(p: &VoxelParams) -> Look {
    let w = Weather { rain: Rain::Downpour, rain_m_per_s: 2e-5, fog: 0.6, cloud_cover: 0.9, ..Weather::CLEAR_NOON };
    crate::weather::look(&WeatherEase::default().advance(&w, 0.0, p.width, 0.0), p)
}

/// The weather is laid over the picture only when it is on: under a clear noon it lays
/// nothing (the picture with it on is the picture with it off), and under fog and a downpour,
/// off leaves every all-ground pixel exactly the core's own while on changes the ground.
/// Rejects weather drawn with the switch off, and a clear sky that still veils the picture.
#[test]
fn weather_off_leaves_the_picture_and_clear_weather_lays_nothing() {
    let Some(mut rig) = rig() else { return };
    let view = CoreCamera::perspective([20.0, 4.0, 12.0], 30.0, 30.0, 60.0, 40.0).view(PIC);
    let look = CoreLook { aa: Antialias::None, ..CoreLook::default() };
    let draw = |rig: &Rig, s: SkyLook| {
        let mut core = rig.core();
        core.set_sky(s);
        let rgba = rig.shot(&mut core, &view, look).rgba;
        (rgba, alphas(&rig.gpu, &core))
    };

    rig.load(&sparse());
    let (clear_on, _) = draw(&rig, sky(true, true, false));
    let (clear_off, _) = draw(&rig, sky(true, false, false));
    let n = (0..pixels()).filter(|&p| step(&clear_on, &clear_off, p) != 0).count();
    assert_eq!(n, 0, "clear noon: the weather changed {n} pixels");

    let wet = weather_look(&rig.r.params());
    assert!(wet.fog > 0.0 && wet.rain[2] > 0.0, "the forced weather has fog and a downpour");
    rig.load_styled(&sparse(), VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]), wet);
    let (core_own, alpha) = draw(&rig, sky(false, false, false));
    let (wet_off, _) = draw(&rig, sky(true, false, false));
    let (wet_on, _) = draw(&rig, sky(true, true, false));
    rig.no_errors();
    let ground: Vec<usize> = (0..pixels()).filter(|&p| alpha[p] == 1.0).collect();
    assert!(ground.len() > 500, "the view shows {} ground pixels", ground.len());
    let off_changed = ground.iter().filter(|&&p| step(&wet_off, &core_own, p) != 0).count();
    let on_changed = ground.iter().filter(|&&p| step(&wet_on, &core_own, p) >= 3).count();
    assert_eq!(off_changed, 0, "weather off changed {off_changed} ground pixels");
    assert!(on_changed * 4 >= ground.len(), "fog and a downpour changed only {on_changed} of {} ground pixels", ground.len());
}

// --- the bloom -------------------------------------------------------------------------------

/// The bloom at strength 0 copies the picture through (bloom on draws what bloom off draws, and
/// the ground is the core's own); at a strength above 0 it only adds light, round the
/// emitters, and leaves the emitters themselves as drawn (crisp). Rejects a halo drawn at
/// strength 0, a bloom that darkens or shifts the picture, and an emitter blurred into its
/// own halo.
#[test]
fn bloom_at_strength_zero_copies_the_picture_and_above_only_adds_round_emitters() {
    let Some(mut rig) = rig() else { return };
    let mut p = rig.r.params();
    p.bloom = 0.0;
    // The bloom's own law, per channel, is read without the real light's tone step: its
    // hue-keeping shoulder can lower a bright pixel's weakest channel as warm light raises its
    // brightest (2 pixels here, blue down 2 steps while red rises 9), an open question of the
    // tone curve's, not the bloom's.
    p.real.model = crate::weather::LightModel::Lean;
    rig.r.set_params(p.clone()).expect("params");
    let noon = crate::weather::noon(&p);
    rig.load_styled(&emitter_scene(), emitter_style(), noon);
    let view = emitter_view();
    let look = CoreLook { aa: Antialias::None, haze: false, ..CoreLook::default() };
    let draw = |rig: &Rig, s: SkyLook| {
        let mut core = rig.core();
        core.set_sky(s);
        let shot = rig.shot(&mut core, &view, look);
        (shot, alphas(&rig.gpu, &core))
    };
    let (core_own, alpha) = draw(&rig, sky(false, false, false));
    let (none, _) = draw(&rig, sky(true, false, false));
    let (zero, _) = draw(&rig, sky(true, false, true));
    assert!(zero.rgba == none.rgba, "strength 0: the bloom changed the picture");
    let ground_changed = (0..pixels()).filter(|&q| alpha[q] == 1.0 && step(&zero.rgba, &core_own.rgba, q) != 0).count();
    assert_eq!(ground_changed, 0, "strength 0: {ground_changed} ground pixels are not the core's own");

    p.bloom = 1.0;
    rig.r.set_params(p).expect("params");
    rig.load_styled(&emitter_scene(), emitter_style(), noon);
    let (strong, _) = draw(&rig, sky(true, false, true));
    let (plain, _) = draw(&rig, sky(true, false, false));
    rig.no_errors();
    let emitter: Vec<bool> = plain.surface.iter().map(|s| s[3] != 0).collect();
    assert!(emitter.iter().filter(|&&e| e).count() >= 30, "the block shows emitter pixels");
    let near = |q: usize| {
        let (x, y) = ((q % PIC.0 as usize) as i64, (q / PIC.0 as usize) as i64);
        (-2i64..=2).any(|dy| (-2i64..=2).any(|dx| {
            let (u, v) = (x + dx, y + dy);
            u >= 0 && v >= 0 && u < i64::from(PIC.0) && v < i64::from(PIC.1) && emitter[(v * i64::from(PIC.0) + u) as usize]
        }))
    };
    let (mut darker, mut blurred, mut lit) = (Vec::new(), Vec::new(), 0);
    for q in 0..pixels() {
        let (s, b) = (&strong.rgba[4 * q..4 * q + 3], &plain.rgba[4 * q..4 * q + 3]);
        if (0..3).any(|c| u16::from(s[c]) + 1 < u16::from(b[c])) {
            darker.push(q);
        }
        if emitter[q] {
            if step(&strong.rgba, &plain.rgba, q) > 1 {
                blurred.push(q);
            }
        } else if near(q) && (0..3).any(|c| u16::from(s[c]) >= u16::from(b[c]) + 3) {
            lit += 1;
        }
    }
    assert!(darker.is_empty(), "the bloom darkened {} pixels, e.g. {:?}", darker.len(), &darker[..darker.len().min(6)]);
    assert!(blurred.is_empty(), "{} emitter pixels are not as drawn under the bloom", blurred.len());
    assert!(lit >= 10, "only {lit} pixels round the emitters gained light");
}

// --- the sky's map ---------------------------------------------------------------------------

/// The backdrop's rows are the picture's rows (today's): tilting the camera leaves an all-sky
/// picture unchanged. The dome takes them from the ray's elevation: tilting changes it, and at
/// a tilt it is not the backdrop. Rejects the map switch ignored either way.
#[test]
fn backdrop_rows_follow_the_picture_and_the_dome_follows_the_ray() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let look = CoreLook { aa: Antialias::None, ..CoreLook::default() };
    let draw = |rig: &Rig, map: SkyMap, pitch: f32| {
        let mut core = rig.core();
        core.set_sky(SkyLook { map, ..sky(true, false, false) });
        let view = CoreCamera::perspective([20.0, 12.0, 12.0], 0.0, pitch, 90.0, 40.0).view(PIC);
        rig.shot(&mut core, &view, look).rgba
    };
    // Looking up the sky (90 degrees tall, tilted 5 and 25 down: the tops 40 and 20 degrees
    // up), so the dome's rows are above the ~4 degrees under which today's day sky is all
    // its horizon colour.
    let (b20, b50) = (draw(&rig, SkyMap::Backdrop, 5.0), draw(&rig, SkyMap::Backdrop, 25.0));
    let (d20, d50) = (draw(&rig, SkyMap::Dome, 5.0), draw(&rig, SkyMap::Dome, 25.0));
    rig.no_errors();
    let differ = |a: &[u8], b: &[u8]| (0..pixels()).filter(|&p| step(a, b, p) >= 2).count();
    assert_eq!(differ(&b20, &b50), 0, "the backdrop moved with the tilt");
    assert!(differ(&d20, &d50) * 10 >= pixels(), "the dome did not move with the tilt");
    assert!(differ(&b20, &d20) * 10 >= pixels(), "the dome draws the backdrop");
    // Down the backdrop, rows differ (the gradient), so the check above is not of a flat sky.
    assert!(diff(&b20, 0, &b20, pixels() - 1) >= 3, "the backdrop's top and bottom rows are one colour");
}

// --- the focus depth (CPU) -------------------------------------------------------------------

/// `focus_depth` is the focus's view depth as the core measures it: along the view axis from
/// the eye (perspective) or from the ray plane (parallel), i.e. from the centre ray's origin.
/// `view_focus_depth` is where the centre ray reaches the strip's middle (z = depth / 2), or,
/// looking along the strip, the middle of its height; worked by hand for a focus off those
/// middles. Rejects the parallel camera's depth taken from the wrong plane and the strip's
/// middle taken at the wrong place.
#[test]
fn focus_depths_are_the_view_depths_worked_by_hand() {
    let size = (96u32, 64u32);
    let centre = [48.0f32, 32.0];
    let (h, d) = (24u32, 24u32);
    for (yaw, pitch) in [(0.0f32, 30.0f32), (37.0, 60.0), (200.0, 15.0)] {
        for cam in [
            CoreCamera::perspective([20.0, 3.0, 12.0], yaw, pitch, 35.0, 50.0),
            CoreCamera::orthographic([20.0, 3.0, 12.0], yaw, pitch, 40.0),
        ] {
            let view = cam.view(size);
            let (o, _) = view.rays.at(centre);
            let by_hand = dot(sub(cam.focus, o), view.forward);
            assert!((focus_depth(&cam) - by_hand).abs() < 1e-2, "{yaw} {pitch}: {} vs {by_hand}", focus_depth(&cam));
            // The focus is on the strip's middle: the centre ray reaches it at the focus.
            let mid = view_focus_depth(&view, size, h, d);
            assert!((mid - by_hand).abs() < 1e-2, "{yaw} {pitch}: middle {mid} vs focus {by_hand}");
            // 5 voxels beyond the middle: the centre ray, falling sin(pitch) a voxel along it
            // and running cos(yaw) cos(pitch) in z, met z = 12 that much earlier.
            let (fy, fp) = (yaw.to_radians(), pitch.to_radians());
            let off = CoreCamera { focus: [20.0, 3.0, 17.0], ..cam };
            let want = by_hand - 5.0 / (fy.cos() * fp.cos());
            let got = view_focus_depth(&off.view(size), size, h, d);
            assert!((got - want).abs() < 2e-2, "{yaw} {pitch}: off-middle {got} vs {want}");
        }
    }
    // Looking along the strip (yaw 90, the lowest tilt: the centre ray barely moves in z),
    // the middle is the height's: a focus 3 voxels above it is 3 / sin(pitch) further on.
    let cam = CoreCamera::perspective([20.0, 15.0, 12.0], 90.0, 5.0, 35.0, 60.0);
    let got = view_focus_depth(&cam.view(size), size, h, d);
    let want = cam.zoom + 3.0 / cam.pitch_deg.to_radians().sin();
    assert!((got - want).abs() < 0.1, "along the strip: {got} vs {want}");
}

// --- the sky raster (CPU) --------------------------------------------------------------------

/// The sky raster's pixel is the one nearest today's (REFERENCE_SCALE pixels of a
/// REFERENCE_FOV_DEG camera REFERENCE_ROWS tall) for which a whole number of the ring's
/// `width * s` pixels goes once round the horizon; a ring longer than a turn at that size
/// laps once. The existing test checks only the whole laps and the turn, which a pixel of any
/// size passes.
#[test]
fn the_sky_raster_pixel_is_the_nearest_to_todays_that_closes_the_ring() {
    let want = REFERENCE_SCALE * 2.0 * (REFERENCE_FOV_DEG.to_radians() * 0.5).tan() / REFERENCE_ROWS;
    let tau = std::f32::consts::TAU;
    for (width, s) in [(640u32, 4u32), (64, 4), (1, 1), (333, 7), (2000, 13), (4000, 4)] {
        let (px, ring) = sky_raster(width, s);
        let lap = (width * s) as f32;
        let laps = (ring / lap).round();
        assert!(laps >= 1.0 && (ring - laps * lap).abs() < 1e-3 * lap, "{width} x {s}: {ring} is not whole laps of {lap}");
        assert!((px * ring - tau).abs() < 1e-4, "{width} x {s}: not once round");
        if lap * want >= tau {
            assert_eq!(laps, 1.0, "{width} x {s}: a ring longer than a turn laps once");
            continue;
        }
        // Each other whole number of laps gives a pixel further from today's in laps (the
        // rounding is in laps, so compare there: |laps - tau / (lap want)| is least).
        let exact = tau / (lap * want);
        for other in [laps - 1.0, laps + 1.0] {
            if other >= 1.0 {
                assert!((laps - exact).abs() <= (other - exact).abs() + 1e-3, "{width} x {s}: {laps} laps, {other} is nearer {exact}");
            }
        }
        assert!((px / want - 1.0).abs() <= 0.5 / laps + 1e-3, "{width} x {s}: pixel {px} far from {want}");
    }
}

// --- the haze by distance ----------------------------------------------------------------------

/// The haze by distance is today's amount per voxel (`haze / (depth - 1)`) of view depth past
/// its start, half the strip's depth before the focus, held in 0..haze: nothing before the
/// start, growing with depth, and at the focus today's haze at the strip's middle. Today's rule
/// by world z is checked beside it. The haze each pixel took is read off three pictures of one
/// floor and wall (no haze, each rule; the haze colour white): `h = (hazed - plain) / (1 - plain)`.
/// Rejects the start taken at the focus or the strip's front, the distance rule left on world
/// z, and the wrong amount per voxel.
#[test]
fn haze_by_distance_grows_with_depth_from_its_start_and_matches_todays_at_the_focus() {
    let Some(mut rig) = rig() else { return };
    let p = rig.r.params();
    let amount = p.haze.clamp(0.0, 1.0);
    assert!(amount > 0.1, "the rig hazes");
    // The floor, and a wall along the strip's front (y 2..12, z 0..4) whose top is nearer
    // than the haze's start: on the floor itself the view depth only falls to the focus less
    // the strip's half depth times cos(pitch).
    let mut scene = Scene::empty().floor();
    for z in 0..4 {
        for y in 2..12 {
            for x in 0..W {
                scene.solid(x, y, z, 2);
            }
        }
    }
    rig.load_styled(&scene, VoxelStyle::new([0.5; 3], [0.5; 3], [0.5; 3]), Look { haze: [1.0; 3], ..crate::weather::noon(&p) });
    let cam = CoreCamera::perspective([20.0, 2.0, 12.0], 0.0, 60.0, 60.0, 40.0);
    let view = cam.view(PIC);
    let focus = focus_depth(&cam);
    let start = focus - 0.5 * D as f32;
    let draw = |rig: &Rig, haze: bool, rule: HazeRule| {
        let mut core = rig.core();
        core.set_sky(SkyLook { haze: rule, focus_depth: focus, ..sky(false, false, false) });
        // The wall's top is bare rock under the sky: today's rock by name (ROCK-BLEND's
        // cap-grain lifts tops and flecks them pale, and the haze read off a pale texel takes
        // a sRGB step's rounding over the 0.02 tolerance).
        rig.shot(&mut core, &view, CoreLook { aa: Antialias::None, haze, rock: RockDraw::TODAY, ..CoreLook::default() })
    };
    let clear = draw(&rig, false, HazeRule::Distance);
    let by_z = draw(&rig, true, HazeRule::WorldZ);
    let by_depth = draw(&rig, true, HazeRule::Distance);
    rig.no_errors();
    // The haze taken at pixel q of `shot`, from its brightest-headroom channel.
    let h = |shot: &Shot, q: usize| {
        let c = (0..3).min_by(|&a, &b| clear.rgba[4 * q + a].cmp(&clear.rgba[4 * q + b])).unwrap();
        let (plain, hazed) = (linear(clear.rgba[4 * q + c]), linear(shot.rgba[4 * q + c]));
        (hazed - plain) / (1.0 - plain)
    };
    let (mut checked, mut before, mut ramp, mut wrong) = (0, 0, 0, Vec::new());
    let mut at_focus = None;
    for q in 0..pixels() {
        let s = clear.surface[q];
        // Open tops only, clear of their edges (the bands).
        if kind(s) != 1 || face(s) != 1 || bands(s) != 0 {
            continue;
        }
        let depth = f32::from_bits(s[2]);
        let (x, y) = ((q % PIC.0 as usize) as f32 + 0.5, (q / PIC.0 as usize) as f32 + 0.5);
        let (o, d) = view.rays.at([x, y]);
        // The top's height (the cell's y + 1), and where the ray meets it.
        let top = ((s[0] >> 12) & 0x1FF) as f32 + 1.0;
        let z = o[2] + d[2] * (top - o[1]) / d[1];
        if !(0.5..D as f32 - 0.5).contains(&z) {
            continue;
        }
        if linear(*clear.rgba[4 * q..4 * q + 3].iter().min().unwrap()) > 0.8 {
            continue;
        }
        checked += 1;
        let want_depth = amount * ((depth - start) / (D - 1) as f32).clamp(0.0, 1.0);
        // Today's rule takes the texel's z: within half a texel (an eighth of a voxel at s 4).
        let want_z = |zz: f32| amount * (zz / (D - 1) as f32).clamp(0.0, 1.0);
        let (gd, gz) = (h(&by_depth, q), h(&by_z, q));
        if (gd - want_depth).abs() > 0.02 {
            wrong.push(("distance", x, y, gd, want_depth));
        }
        let (lo, hi) = (want_z(z - 0.2).min(want_z(z + 0.2)), want_z(z - 0.2).max(want_z(z + 0.2)));
        if gz < lo - 0.02 || gz > hi + 0.02 {
            wrong.push(("world z", x, y, gz, want_z(z)));
        }
        before += usize::from(depth < start - 1.0);
        ramp += usize::from(depth > start + 1.0 && depth < start + D as f32 - 2.0);
        if (x - 0.5 * PIC.0 as f32).abs() < 1.0 && (y - 0.5 * PIC.1 as f32).abs() < 1.0 {
            at_focus = Some((gd, gz));
        }
    }
    assert!(wrong.is_empty(), "{} of {checked} floor pixels took the wrong haze, e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    assert!(before > 20 && ramp > 200, "the tops run from before the start ({before}) along the ramp ({ramp})");
    let (gd, gz) = at_focus.expect("the focus is on the floor");
    assert!((gd - gz).abs() < 0.02, "at the focus, by distance {gd} vs today's {gz}");
}
