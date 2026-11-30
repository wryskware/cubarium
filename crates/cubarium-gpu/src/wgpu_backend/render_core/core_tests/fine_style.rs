//! LIVE-TESTS (independent pass on LIVE-APP): the fine pass's **style switch** on the device.
//! Requirements (Wrysk 2026-10-24/25, the LIVE-APP brief): LIVE really draws when asked
//! (no fallback to SKIN); a switch in view cross-fades from the old picture to the new one over
//! a bounded time and then draws the new style alone; out of view an instance takes the new
//! style at once; a model without a rig, and a picture with the fine pass off, do not change.
//!
//! So the two styles are told apart in pixels, LIVE is handed a **fatter** rig than the one
//! SKIN's chain is made from (radius 0.12 m against 0.06 m, both two-bone cylinders 0.5 m
//! long, posed at rest): LIVE draws `FineLive::rig`'s mesh and SKIN its chain, so which one
//! draws is plain in the picture. Fade times are explicit (1 s, or 0 for "at once"); the
//! level is fixed (`Some(0)`) so no change of level fades. Pixel comparisons count pixels
//! whose largest channel differs by more than 16/255 (the layer-B path may move an edge
//! pixel by a few levels, LAYER-B's note), against the two styles' own difference.
//!
//! A child of `core_tests`, sharing its scene and readbacks; GPU only (labd on the 5090), and
//! skips without an adapter as every test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, FineStyle, Grid, LodLook, Model, ModelSpec};
use crate::frig::{IDENTITY, bending_cylinder};
use crate::wgpu_backend::render_core::{FineInstance, FineLive, FinePlace, FineScene, FineStats};

const AT: [f32; 3] = [10.0, 5.0, 6.0];

fn view() -> CoreView {
    CoreCamera::framing([12.0, 5.5, 6.0], 20.0, 25.0, 35.0, 12.0, PIC).view(PIC)
}

/// A camera looking steeply down at a spot about 15 voxels from the instance (and from its
/// laps), framing 4 voxels: the instance is out of view (each use checks `instances == 0`).
fn away() -> CoreView {
    CoreCamera::framing([30.0, 2.0, 18.0], 200.0, 80.0, 35.0, 4.0, PIC).view(PIC)
}

fn far(a: &[u8], b: &[u8]) -> usize {
    a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x.iter().zip(y.iter()).any(|(p, q)| p.abs_diff(*q) > 16)).count()
}

/// SKIN's chain from the thin cylinder; LIVE's rig the fat one.
fn rig_scene(extra: Vec<Model>) -> FineScene {
    let thin = bending_cylinder(0.06, 0.25, 0.06, std::f32::consts::FRAC_PI_2, 24, 0.02);
    let fat = bending_cylinder(0.12, 0.25, 0.06, std::f32::consts::FRAC_PI_2, 24, 0.02);
    let mut models = vec![crate::fine_skin::model("thin", &thin, 0.125, 8, 1).unwrap()];
    models.extend(extra);
    FineScene { models, live: Some(FineLive { model: 0, rig: std::sync::Arc::new(fat), unit_m: 0.125 }), ..Default::default() }
}

fn posed(key: u64) -> FineInstance {
    FineInstance { key, model: 0, place: FinePlace::Posed { pos: AT, heading: std::f32::consts::FRAC_PI_2, first: 0, count: 2 } }
}

fn at_once() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

fn fading(fade_s: f32) -> LodLook {
    LodLook { fade_s, ..LodLook::default() }
}

fn shot_at(rig: &Rig, core: &mut RenderCore, view: &CoreView, clock: f64) -> (Vec<u8>, FineStats) {
    core.set_fine_clock(clock);
    let rgba = rig.shot(core, view, CoreLook::default()).rgba;
    (rgba, core.fine_stats().unwrap())
}

/// **A switch in view starts from the old picture and ends on the new one alone.** SKIN, then
/// LIVE and SKIN again at once (references); then over a 1 s fade: at its first frame both
/// styles draw but the picture is still SKIN's (weight 0: no pop), half way it is neither
/// style's own picture, and past the fade it is LIVE's alone (no SKIN entry, nothing fading).
#[test]
fn a_style_switch_in_view_starts_from_the_old_picture_and_ends_on_the_new_one_alone() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(rig_scene(vec![]))).unwrap();
    core.set_fine_poses(vec![IDENTITY; 2]);
    let v = view();
    core.set_fine_instances(vec![posed(1)], at_once(), Some(0));
    let (skin, st) = shot_at(&rig, &mut core, &v, 0.0);
    assert_eq!((st.instances, st.live), (1, 0), "SKIN at first: {st:?}");
    core.set_fine_style(FineStyle::Live);
    let (live, st) = shot_at(&rig, &mut core, &v, 0.0);
    assert_eq!((st.instances, st.live, st.entries, st.style_fading), (1, 1, 0, 0), "LIVE at once draws the rig's mesh, not SKIN's chain: {st:?}");
    let d0 = far(&skin, &live);
    assert!(d0 >= 40, "the fat LIVE rig and the thin SKIN chain differ in only {d0} pixels: the test cannot tell them apart");
    core.set_fine_style(FineStyle::Skin);
    let (back, st) = shot_at(&rig, &mut core, &v, 0.0);
    assert_eq!((st.live, st.style_fading), (0, 0), "back to SKIN at once: {st:?}");
    assert!(far(&back, &skin) * 10 <= d0, "back to SKIN at once differs from SKIN in {} of {d0} pixels", far(&back, &skin));

    // Over a 1 s fade from clock 5.
    core.set_fine_instances(vec![posed(1)], fading(1.0), Some(0));
    let (settled, _) = shot_at(&rig, &mut core, &v, 4.0);
    assert!(far(&settled, &skin) * 10 <= d0, "a still SKIN instance changed when the look's fade changed");
    core.set_fine_style(FineStyle::Live);
    let (start, st) = shot_at(&rig, &mut core, &v, 5.0);
    assert_eq!((st.style_fading, st.live), (1, 1), "the switch's first frame draws both styles: {st:?}");
    assert!(st.entries > 0, "the switch's first frame lost SKIN's entries: {st:?}");
    assert!(far(&start, &skin) * 10 <= d0, "the switch popped: its first frame differs from SKIN in {} pixels (the styles differ in {d0})", far(&start, &skin));
    let (mid, st) = shot_at(&rig, &mut core, &v, 5.5);
    assert_eq!(st.style_fading, 1, "half way the switch is still fading: {st:?}");
    assert!(far(&mid, &skin) * 4 >= d0 && far(&mid, &live) * 4 >= d0,
        "half way the picture is one style's own (differs from SKIN in {}, from LIVE in {}, of {d0}): a step, not a fade", far(&mid, &skin), far(&mid, &live));
    let (end, st) = shot_at(&rig, &mut core, &v, 6.05);
    assert_eq!((st.style_fading, st.fading, st.live, st.entries), (0, 0, 1, 0), "past the fade only LIVE draws: {st:?}");
    assert!(far(&end, &live) * 10 <= d0, "past the fade the picture differs from LIVE's in {} of {d0} pixels", far(&end, &live));
    let (later, st) = shot_at(&rig, &mut core, &v, 9.0);
    assert_eq!((st.style_fading, st.fading, st.entries), (0, 0, 0), "a settled switch fades again: {st:?}");
    assert!(far(&later, &live) * 10 <= d0);
    rig.no_errors();
}

/// **Out of view, an instance takes the new style at once**: switched while the camera looks
/// away, it is drawn in the new style alone the first frame it is back in view, with no time
/// passed and nothing fading, both ways.
#[test]
fn an_instance_out_of_view_takes_the_new_style_at_once() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(rig_scene(vec![]))).unwrap();
    core.set_fine_poses(vec![IDENTITY; 2]);
    let v = view();
    core.set_fine_instances(vec![posed(1)], at_once(), Some(0));
    let (skin, _) = shot_at(&rig, &mut core, &v, 0.0);
    core.set_fine_style(FineStyle::Live);
    let (live, _) = shot_at(&rig, &mut core, &v, 0.0);
    let d0 = far(&skin, &live);
    assert!(d0 >= 40, "the two styles differ in only {d0} pixels");
    core.set_fine_style(FineStyle::Skin);
    core.set_fine_instances(vec![posed(1)], fading(1.0), Some(0));
    let _ = shot_at(&rig, &mut core, &v, 1.0);
    for (to, want, clock) in [(FineStyle::Live, &live, 2.0), (FineStyle::Skin, &skin, 3.0)] {
        core.set_fine_style(to);
        let (_, st) = shot_at(&rig, &mut core, &away(), clock);
        assert_eq!(st.instances, 0, "the away camera still sees the instance: {st:?}");
        let (pic, st) = shot_at(&rig, &mut core, &v, clock);
        assert_eq!((st.instances, st.style_fading, st.fading), (1, 0, 0), "{to:?}: back in view it fades: {st:?}");
        assert_eq!(st.live, u32::from(to == FineStyle::Live), "{to:?}: back in view in the old style: {st:?}");
        assert!(far(&pic, want) * 10 <= d0, "{to:?}: back in view differs from its own picture in {} of {d0} pixels", far(&pic, want));
    }
    rig.no_errors();
}

/// **The style changes nothing but the rig's instances.** With the fine pass off, asking LIVE
/// leaves the picture as it was; a fine model with no rig draws the same either way and LIVE
/// is never built for it; beside a rigged instance drawn LIVE, the unrigged one still draws
/// (SKIN's entries).
#[test]
fn the_style_changes_nothing_but_the_rigs_instances() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let v = view();
    let cube = || {
        Model::build(
            &ModelSpec { name: "one cube".into(), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
            Grid::from_cells([([0, 0, 0], 0, 0)]),
            vec![Colour { base: [1.0, 0.0, 0.0], emit: None }],
        )
        .unwrap()
    };
    // The fine pass off.
    let off = rig.shot(&mut core, &v, CoreLook::default()).rgba;
    core.set_fine_style(FineStyle::Live);
    let off_live = rig.shot(&mut core, &v, CoreLook::default()).rgba;
    assert!(core.fine_stats().is_none());
    assert_eq!(off, off_live, "with the fine pass off, asking LIVE changed the picture");

    // A model without a rig.
    let free = FineInstance { key: 2, model: 0, place: FinePlace::Free { pos: [13.0, 5.0, 6.0], heading: 0.0 } };
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![cube()], instances: vec![free.clone()], ..Default::default() })).unwrap();
    core.set_fine_style(FineStyle::Skin);
    let (plain_skin, st) = shot_at(&rig, &mut core, &v, 0.0);
    assert_eq!(st.instances, 1);
    core.set_fine_style(FineStyle::Live);
    let (plain_live, st) = shot_at(&rig, &mut core, &v, 0.5);
    assert_eq!((st.instances, st.live, st.style_fading), (1, 0, 0), "an unrigged model took a style: {st:?}");
    assert!(core.fine_live_stats().is_none(), "LIVE was built for a scene with no rig");
    assert_eq!(plain_skin, plain_live, "an unrigged model draws differently under LIVE");

    // Beside a rigged instance drawn LIVE.
    core.set_fine(&rig.gpu, &rig.r, Some(rig_scene(vec![cube()]))).unwrap();
    core.set_fine_poses(vec![IDENTITY; 2]);
    let mixed = vec![posed(1), FineInstance { model: 1, ..free }];
    core.set_fine_instances(mixed, at_once(), Some(0));
    core.set_fine_style(FineStyle::Live);
    let (_, st) = shot_at(&rig, &mut core, &v, 1.0);
    assert_eq!((st.instances, st.live), (2, 1), "LIVE drew {} of the 2 instances: {st:?}", st.live);
    assert!(st.entries > 0, "the unrigged instance has no entry beside a LIVE one: {st:?}");
    rig.no_errors();
}

/// Both fine styles use a shifted A rect; LIVE reads the full-screen occluder at that
/// origin too. A style fade can draw a different style into each independently sized layer.
#[test]
fn layer_a_rect_matches_full_screen_for_skin_live_and_their_style_fade() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let mut rect = rig.core();
    let mut full = rig.core();
    full.set_full_layer_a(true);
    full.set_full_layer_b(true);
    for core in [&mut rect, &mut full] {
        core.set_fine(&rig.gpu, &rig.r, Some(rig_scene(vec![]))).unwrap();
        core.set_fine_poses(vec![IDENTITY; 2]);
        core.set_fine_instances(vec![posed(1)], at_once(), Some(0));
    }
    let v = CoreCamera::orthographic([20.0, 10.0, 12.0], 0.0, 90.0, 24.0).view(PIC);
    for (style, clock) in [(FineStyle::Skin, 0.0), (FineStyle::Live, 1.0)] {
        rect.set_fine_style(style);
        full.set_fine_style(style);
        let (a, st) = shot_at(&rig, &mut rect, &v, clock);
        let (b, _) = shot_at(&rig, &mut full, &v, clock);
        assert_eq!(st.instances, 1);
        assert_eq!(st.live, u32::from(style == FineStyle::Live));
        assert_eq!(a, b, "{style:?} on a shifted layer A");
        let (origin, size, _) = rect.layer_a().unwrap();
        assert_ne!(origin, (0, 0));
        assert!(size.0 * size.1 < PIC.0 * PIC.1, "{style:?}: {size:?}");
    }
    for core in [&mut rect, &mut full] {
        core.set_fine_instances(vec![posed(1)], fading(1.0), Some(0));
        core.set_fine_style(FineStyle::Skin);
    }
    for clock in [2.0, 2.5, 3.1] {
        let (a, _) = shot_at(&rig, &mut rect, &v, clock);
        let (b, _) = shot_at(&rig, &mut full, &v, clock);
        assert_eq!(a, b, "shifted A during style fade at {clock}");
    }
    rig.no_errors();
}

/// **PRESENTER-QUIET: new models draw as a cold fine pass of them draws.** The fine pass keeps
/// its "core fine data" group while the buffers it binds are the same; `set_fine_models`
/// replaces the faces, palette and skin buffers. A core drawn with one red cube, then given a
/// green 2 × 2 × 2 block in its place, must draw what a core made with the block from the start
/// draws (same instance, level and clock); a group kept over the old buffers would draw the red
/// cube's faces and colours.
#[test]
fn new_fine_models_draw_as_a_cold_pass_of_them_does() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty().floor());
    let v = view();
    let model = |name: &str, cells: Vec<[i32; 3]>, base: [f32; 3]| {
        Model::build(
            &ModelSpec { name: name.into(), finest: 1.0, anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
            Grid::from_cells(cells.into_iter().map(|c| (c, 0, 0))),
            vec![Colour { base, emit: None }],
        )
        .unwrap()
    };
    let red = || model("red cube", vec![[0, 0, 0]], [1.0, 0.0, 0.0]);
    let block: Vec<[i32; 3]> = (0..8).map(|i| [i & 1, i >> 1 & 1, i >> 2 & 1]).collect();
    let green = || model("green block", block.clone(), [0.0, 1.0, 0.0]);
    let free = FineInstance { key: 7, model: 0, place: FinePlace::Free { pos: [11.0, 5.0, 6.0], heading: 0.0 } };
    let start = |models: Vec<Model>| {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models, ..Default::default() })).unwrap();
        core.set_fine_instances(vec![free.clone()], at_once(), Some(0));
        core
    };
    let mut warm = start(vec![red()]);
    let (before, st) = shot_at(&rig, &mut warm, &v, 1.0);
    assert_eq!(st.instances, 1, "fixture: the cube is in view: {st:?}");
    let _ = shot_at(&rig, &mut warm, &v, 1.0);
    warm.set_fine_models(&rig.gpu, vec![green()]).unwrap();
    let (after, _) = shot_at(&rig, &mut warm, &v, 1.0);
    let mut cold = start(vec![green()]);
    let (want, _) = shot_at(&rig, &mut cold, &v, 1.0);
    let d0 = far(&before, &want);
    assert!(d0 >= 20, "fixture: the red cube and the green block differ in only {d0} pixels");
    assert_eq!(far(&after, &want), 0, "after set_fine_models the picture differs from a cold pass of the new models in {} pixels (the old models' in {d0})", far(&after, &want));
    rig.no_errors();
}
