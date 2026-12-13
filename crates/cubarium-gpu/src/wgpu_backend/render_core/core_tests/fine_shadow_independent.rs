//! MODELS-SHADOW-TESTS: an independent pass over the fine models' sun shadow and the hidden
//! cells (`render_core/fine_sun.rs`, `rcore.wgsl` `rcFineSun` / `rcHidden`, `fine.rs`'s casters,
//! `mesh_rtx.wgsl`'s `rcSun`).
//!
//! Expectations come from the requirements (the shadow follows the sun, eases through every
//! fade, reaches in from a model off screen, holds across the ring's seam and a torus's; a
//! hidden cell neither draws nor casts and comes back; nothing is left when no model casts)
//! and from geometry worked by hand: a box point at height `h` over the floor shades the floor
//! `h / L.y` along `-L` from it. Each pixel read is first checked to show what it is meant to
//! (the core's surface output, or a picture without the model), so a camera slip fails loudly.
//! Brightness is judged against the shadow's own contrast in the same frame pair, never a
//! pinned value. The suns are set explicitly (not the fixture's), never ratios of small numbers
//! (a rational sun ray meets cell edges exactly).
//!
//! GPU only; skips without an adapter as every core test does. The hardware sun's cases need
//! the `rtx` feature and a device with ray queries.
#![forbid(unsafe_code)]

use super::*;
use crate::fine::{Colour, Fill, Grid, LodLook, Model, ModelSpec};
use crate::wgpu_backend::render_core::{FineInstance, FinePlace, FineScene, Primary};

/// The floor's top (`Scene::floor`: bedrock at y 0, soil at y 1).
const G: f32 = 2.0;
const GREY: [f32; 3] = [0.8, 0.8, 0.8];

/// A solid box `w x h x w` world voxels at quarter-voxel fine voxels, `levels` levels (each
/// coarser level of a solid box with even sides is the same box).
fn block(name: &str, w: i32, h: i32, levels: usize, colour: [f32; 3]) -> Model {
    let n = 4;
    let cells = (0..w * n).flat_map(move |x| (0..h * n).flat_map(move |y| (0..w * n).map(move |z| ([x, y, z], 0u16, 0u8))));
    Model::build(
        &ModelSpec { name: name.into(), finest: 0.25, anchor: [0.0; 3], levels, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells),
        vec![Colour { base: colour, emit: None }],
    )
    .unwrap()
}

/// A building whose box spans `at .. at + (w, h, w)` (a quarter turn lays the model's x and z
/// along the world's).
fn building(key: u64, model: usize, at: [f32; 3]) -> FineInstance {
    FineInstance { key, model, place: FinePlace::Building { pos: at, heading: std::f32::consts::FRAC_PI_2 } }
}

fn look_now() -> LodLook {
    LodLook { fade_s: 0.0, ..LodLook::default() }
}

fn unit(v: [f32; 3]) -> [f32; 3] {
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

/// Set the renderer's sun (toward it), everything else the fixture's clear noon.
fn set_sun(rig: &mut Rig, toward: [f32; 3]) -> [f32; 3] {
    let l = unit(toward);
    let mut look = crate::weather::noon(&rig.r.params());
    look.sun = l;
    rig.r.force_look_for_test(look);
    // A walk frame, as `Rig::load` draws after its look: whatever the renderer uploads for it.
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    l
}

/// The floor point (x, z) the box point `(cx, G + h, cz)` shades under sun `l`.
fn shade_of(l: [f32; 3], cx: f32, cz: f32, h: f32) -> [f32; 2] {
    [cx - l[0] * h / l[1], cz - l[2] * h / l[1]]
}

fn pix(view: &CoreView, p: [f32; 3]) -> Option<usize> {
    let q = view.project(p, PIC)?;
    (q[0] >= 0.0 && q[1] >= 0.0 && (q[0] as u32) < PIC.0 && (q[1] as u32) < PIC.1).then(|| q[1] as usize * PIC.0 as usize + q[0] as usize)
}

/// The world cell a pixel shows (x and z on the first lap), or `None` for sky or a figure.
fn shows(shot: &Shot, p: usize) -> Option<[u32; 3]> {
    let s = shot.surface[p];
    if face(s) == 7 || kind(s) == 3 {
        return None;
    }
    Some([s[0] & 0xFFF, (s[0] >> 12) & 0x1FF, s[0] >> 21])
}

fn lum(shot: &Shot, p: usize) -> i32 {
    shot.rgba[4 * p..4 * p + 3].iter().map(|&c| i32::from(c)).sum()
}

/// The pixel of the floor's top at (x, z) in `shot`, checked to show the soil within a voxel of
/// it (x and z taken round the world's laps).
fn floor_at(view: &CoreView, shot: &Shot, x: f32, z: f32, what: &str) -> usize {
    let p = pix(view, [x, G, z]).unwrap_or_else(|| panic!("{what}: floor point ({x}, {z}) is off the picture"));
    let lap = |a: f32, b: f32, n: u32| {
        let d = (a - b).rem_euclid(n as f32);
        d.min(n as f32 - d)
    };
    let c = shows(shot, p);
    let ok = c.is_some_and(|c| c[1] == 1 && lap(c[0] as f32 + 0.5, x, W) <= 1.0 && lap(c[2] as f32 + 0.5, z, D) <= 1.0);
    assert!(ok, "{what}: pixel {p} does not show the floor at ({x}, {z}): {c:?}");
    p
}

/// The 3 x 3 pixels round the floor point (x, z), each checked to show the floor there.
fn floor_patch(view: &CoreView, shot: &Shot, x: f32, z: f32, what: &str) -> Vec<usize> {
    let c = floor_at(view, shot, x, z, what);
    let (cx, cy) = ((c % PIC.0 as usize) as i64, (c / PIC.0 as usize) as i64);
    let mut out = Vec::new();
    for dy in -1..=1 {
        for dx in -1..=1 {
            let p = ((cy + dy) * PIC.0 as i64 + cx + dx) as usize;
            let s = shows(shot, p);
            assert!(s.is_some_and(|c| c[1] == 1), "{what}: patch pixel {p} round ({x}, {z}) is not the floor: {s:?}");
            out.push(p);
        }
    }
    out
}

fn mean_lum(shot: &Shot, ps: &[usize]) -> f32 {
    ps.iter().map(|&p| lum(shot, p) as f32).sum::<f32>() / ps.len() as f32
}

/// The ray primary and the app's look (the mesh at 4x; its sun the hardware's where the core has
/// it, the march here, as in every build without the hardware sun handed in).
fn primaries() -> [(&'static str, CoreLook); 2] {
    [("ray", CoreLook::default()), ("marched mesh", CoreLook { sun: super::super::SunPath::March, ..CoreLook::four_samples() })]
}

fn shoot(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> Shot {
    if matches!(look.primary, Primary::Mesh { .. }) {
        super::mesh_glyphs::mesh_shot(rig, core, scene, view, look)
    } else {
        rig.shot(core, view, look)
    }
}

/// The locked camera (orthographic, straight down) and a free perspective one, from the side
/// the shadows fall toward (+z), unlike the implementer's.
fn two_views(focus: [f32; 3], tall: f32) -> [(&'static str, CoreView); 2] {
    [
        ("locked orthographic", CoreCamera::orthographic(focus, 0.0, PITCH_MAX, tall).view(PIC)),
        ("free perspective", CoreCamera::framing(focus, 210.0, 60.0, 35.0, tall * 1.2, PIC).view(PIC)),
    ]
}

/// **The shadow follows the sun's direction and length.** One 2 x 8 x 2 box; three suns: the
/// fixture's, the same mirrored in x, and one lower. Under each, the floor its point 4 (or, for
/// the low sun, 7) voxels up shades is darker than without the box, and the point the other
/// direction shades is not; the low sun's far point, past the high sun's shadow tip, is lit
/// under the high sun. Rejects a map laid along a fixed or stale sun, one that ignores the
/// sun's x or its height (the shadow's length), and a map drawn once and never again.
#[test]
fn the_fine_shadow_follows_the_suns_direction_and_length() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let (cx, cz) = (20.0, 9.0);
    let high = [0.4472, 0.7937, -0.4123];
    let mirrored = [-0.4472, 0.7937, -0.4123];
    let low = [0.4472, 0.4, -0.4123];
    let (l1, l2, l3) = (unit(high), unit(mirrored), unit(low));
    let p1 = shade_of(l1, cx, cz, 4.0);
    let p2 = shade_of(l2, cx, cz, 4.0);
    let p3 = shade_of(l3, cx, cz, 7.0);
    // The high sun's ray from p3 reaches the box's x (19) only above its top (8 up).
    assert!((19.0 - p3[0]) * l1[1] / l1[0] > 8.5, "fixture: p3 {p3:?} is inside the high sun's shadow");
    for (primary, look) in primaries() {
        for (name, v) in two_views([17.0, G, 12.0], 28.0) {
            let what = format!("{primary} {name}");
            let mut core = rig.core();
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("tall", 2, 8, 1, GREY)], ..Default::default() })).unwrap();
            // Darkening at each point under sun `s`: (bare - with) at p1, p2, p3.
            let mut under = |rig: &mut Rig, s: [f32; 3]| {
                set_sun(rig, s);
                core.set_fine_instances(vec![], look_now(), Some(0));
                let bare = shoot(rig, &mut core, &scene, &v, look);
                core.set_fine_instances(vec![building(1, 0, [cx - 1.0, G, cz - 1.0])], look_now(), Some(0));
                let with = shoot(rig, &mut core, &scene, &v, look);
                let st = core.fine_stats().unwrap();
                assert_eq!(st.casters, 1, "{what}: sun {s:?}: {st:?}");
                [p1, p2, p3].map(|p| {
                    let q = floor_at(&v, &with, p[0], p[1], &what);
                    lum(&bare, q) - lum(&with, q)
                })
            };
            let a = under(&mut rig, high);
            let b = under(&mut rig, mirrored);
            let c = under(&mut rig, low);
            assert!(a[0] > 12, "{what}: the fixture's sun: no shadow at {p1:?} ({a:?})");
            assert!(a[1].abs() * 4 <= a[0], "{what}: the fixture's sun shades the mirrored sun's point {p2:?} ({a:?})");
            assert!(b[1] > 12, "{what}: the mirrored sun: no shadow at {p2:?} ({b:?})");
            assert!(b[0].abs() * 4 <= b[1], "{what}: the mirrored sun still shades the first sun's point {p1:?} ({b:?})");
            assert!(c[2] > 12, "{what}: the low sun: no long shadow at {p3:?} ({c:?})");
            assert!(a[2].abs() * 4 <= c[2], "{what}: the high sun shades {p3:?}, past its own tip ({a:?})");
            rig.no_errors();
        }
    }
}

/// **A sun a hair over the horizon still casts a fine shadow; a set one casts none.**
/// DUSK-SHADOWS (Wrysk, 2026-12-07: shadows follow the sun right to the horizon; this test
/// held the opposite, a cut-off at 0.08, before). A caster 2 x 8 x 2 box stands 6 voxels
/// toward the sun from a receiver box of the same size; a point on the receiver's sun-facing
/// wall is on the caster's sun ray under a sun 0.5 up and one 0.07 up. The high sun's shadow
/// shows on the wall; the low one's caster is counted (in this 40-voxel ring a low sun's
/// footprint covers the whole ring, so the count is the check that holds regardless); a sun
/// under the horizon has no caster and leaves the wall as it is.
#[test]
fn a_sun_just_over_the_horizon_casts_a_fine_shadow_and_a_set_one_none() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let q = [20.0, 5.0, 10.4];
    let models = vec![block("caster", 2, 8, 1, GREY), block("receiver", 2, 8, 1, GREY)];
    let caster = || building(1, 0, [26.0, G, 9.0]);
    let receiver = || building(2, 1, [18.0, G, 9.0]);
    let views = [
        ("orthographic", CoreCamera::orthographic(q, 315.0, 30.0, 12.0).view(PIC)),
        ("free perspective", CoreCamera::framing(q, 315.0, 30.0, 35.0, 14.0, PIC).view(PIC)),
    ];
    for (primary, look) in primaries() {
        for (name, v) in &views {
            let what = format!("{primary} {name}");
            let mut core = rig.core();
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
            let p = pix(v, q).expect("the wall point is in the picture");
            // (receiver alone, both) at the wall point under sun `s`.
            let mut under = |rig: &mut Rig, s: [f32; 3]| {
                let l = set_sun(rig, s);
                // The caster lies on the wall point's sun ray (it spans x 26..28, y 2..10, z 9..11).
                let t = (26.5 - q[0]) / l[0];
                let hit = [q[1] + l[1] * t, q[2] + l[2] * t];
                assert!(hit[0] < 9.5 && hit[1] > 9.0 && hit[1] < 11.0, "fixture: sun {l:?} misses the caster ({hit:?})");
                core.set_fine_instances(vec![], look_now(), Some(0));
                let bare = shoot(rig, &mut core, &scene, v, look);
                core.set_fine_instances(vec![receiver()], look_now(), Some(0));
                let alone = shoot(rig, &mut core, &scene, v, look);
                core.set_fine_instances(vec![receiver(), caster()], look_now(), Some(0));
                let both = shoot(rig, &mut core, &scene, v, look);
                assert_ne!(lum(&alone, p), lum(&bare, p), "{what}: pixel {p} does not show the receiver");
                (lum(&alone, p), lum(&both, p), core.fine_stats().unwrap().casters)
            };
            let (lit_hi, shaded_hi, cast_hi) = under(&mut rig, [0.85, 0.5, -0.12]);
            let (lit_lo, _, cast_lo) = under(&mut rig, [0.99, 0.07, -0.12]);
            let shade = lit_hi - shaded_hi;
            assert!(shade > 12 && cast_hi == 2, "{what}: the sun 0.5 up: the caster does not shade the wall ({shade}, {cast_hi} casting)");
            assert!(lit_lo - shaded_hi > 12, "fixture, {what}: the low sun does not light the wall ({lit_lo} lit, {shaded_hi} shaded under the high sun)");
            assert_eq!(cast_lo, 2, "{what}: a sun 0.07 up has no casters");
            let mut core = rig.core();
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
            set_sun(&mut rig, [0.99, -0.07, -0.12]);
            core.set_fine_instances(vec![caster(), receiver()], look_now(), Some(0));
            shoot(&mut rig, &mut core, &scene, v, look);
            assert_eq!(core.fine_stats().unwrap().casters, 0, "{what}: a set sun still has casters");
            rig.no_errors();
        }
    }
}

/// **A still model off screen whose shadow reaches into the view casts it.** A low sun (0.3
/// up) and a 2 x 4 x 2 box 11.5 voxels from the floor point it shades, outside a narrow view:
/// the box is in no pixel (the pass draws no instance), yet the floor its sun ray passes is
/// darker than without it, in the locked camera and a free one. Rejects casters taken only
/// from the drawn instances. (The sun is kept high enough that the box's footprint on the map
/// is shorter than the 40-voxel ring: see the whole-ring test below.)
#[test]
fn a_still_model_off_screen_casts_its_shadow_into_the_view() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let l = set_sun(&mut rig, [0.95, 0.3, 0.0213]);
    let f = [21.5, 12.1];
    // The floor point's sun ray passes through the box (x 33..35, y 2..6, z 11..13).
    let t = (34.0 - f[0]) / l[0];
    let (y, z) = (G + l[1] * t, f[1] + l[2] * t);
    assert!(y > G && y < G + 4.0 && z > 11.0 && z < 13.0, "fixture: ({y}, {z})");
    let views = [
        ("locked orthographic", CoreCamera::orthographic([f[0], G, f[1]], 0.0, PITCH_MAX, 4.0).view(PIC)),
        ("free perspective", CoreCamera::framing([f[0], G, f[1]], 0.0, 70.0, 35.0, 4.0, PIC).view(PIC)),
    ];
    for (primary, look) in primaries() {
        for (name, v) in &views {
            let what = format!("{primary} {name}");
            let mut core = rig.core();
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("hut", 2, 4, 1, GREY)], ..Default::default() })).unwrap();
            let bare = shoot(&rig, &mut core, &scene, v, look);
            core.set_fine_instances(vec![building(1, 0, [33.0, G, 11.0])], look_now(), Some(0));
            let with = shoot(&rig, &mut core, &scene, v, look);
            let st = core.fine_stats().unwrap();
            assert_eq!(st.instances, 0, "fixture, {what}: the box is drawn ({st:?})");
            let ps = floor_patch(v, &with, f[0], f[1], &what);
            let dark = mean_lum(&bare, &ps) - mean_lum(&with, &ps);
            assert!(dark > 12.0, "{what}: the off-screen box casts nothing into the view ({dark}; {} casting)", st.casters);
            rig.no_errors();
        }
    }
}

/// **The shadow holds across the world's wrap**: a box at the ring's start (x 0..2) under a sun
/// toward +x shades the floor at x 38.3 (its shadow past the seam, on the ring's last voxels);
/// the mirror case (a box at x 38..40, the sun toward -x) shades x 1.7; on a torus a box at
/// z 0..2 under a sun toward +z shades z 22.3. Rejects a window that does not wrap its
/// footprint, and a lookup that wraps x but not z on a torus (or neither).
#[test]
fn the_fine_shadow_holds_across_the_rings_seam_and_a_torus() {
    struct Case {
        what: &'static str,
        torus: bool,
        sun: [f32; 3],
        foot: [f32; 3],
        floor: [f32; 2],
    }
    let cases = [
        Case { what: "ring, sun toward +x", torus: false, sun: [0.8, 0.6, 0.05], foot: [0.0, G, 11.0], floor: [38.3, 12.0] },
        Case { what: "ring, sun toward -x", torus: false, sun: [-0.8, 0.6, 0.05], foot: [38.0, G, 11.0], floor: [1.7, 12.0] },
        Case { what: "torus, sun toward +z", torus: true, sun: [0.05, 0.6, 0.8], foot: [20.0, G, 0.0], floor: [21.0, 22.3] },
    ];
    for case in cases {
        let Some(mut rig) = rig_with_params(VoxelParams { wrap_z: case.torus, ..params() }) else { return };
        let scene = Scene::empty().floor();
        rig.load(&scene);
        let l = set_sun(&mut rig, case.sun);
        // The floor point's sun ray meets the box (6 tall, 2 x 2) one lap on.
        let (bx, bz) = (case.foot[0] + 1.0, case.foot[2] + 1.0);
        let lapped = |a: f32, b: f32, n: u32| b + (a - b + n as f32 * 0.5).rem_euclid(n as f32) - n as f32 * 0.5;
        let (ex, ez) = (lapped(bx, case.floor[0], W), if case.torus { lapped(bz, case.floor[1], D) } else { bz });
        let t = if l[0].abs() > l[2].abs() { (ex - case.floor[0]) / l[0] } else { (ez - case.floor[1]) / l[2] };
        let hit = [case.floor[0] + l[0] * t, G + l[1] * t, case.floor[1] + l[2] * t];
        assert!((hit[0] - ex).abs() < 1.0 && hit[1] < G + 6.0 && (hit[2] - ez).abs() < 1.0, "fixture, {}: {hit:?}", case.what);
        let focus = [case.floor[0], G, case.floor[1]];
        let views = [
            ("locked orthographic", CoreCamera::orthographic(focus, 0.0, PITCH_MAX, 8.0).view(PIC)),
            ("free perspective", CoreCamera::framing(focus, 20.0, 55.0, 35.0, 12.0, PIC).view(PIC)),
        ];
        for (primary, look) in primaries() {
            for (name, v) in &views {
                let what = format!("{}: {primary} {name}", case.what);
                let mut core = rig.core();
                core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("post", 2, 6, 1, GREY)], ..Default::default() })).unwrap();
                let bare = shoot(&rig, &mut core, &scene, v, look);
                core.set_fine_instances(vec![building(1, 0, case.foot)], look_now(), Some(0));
                let with = shoot(&rig, &mut core, &scene, v, look);
                let ps = floor_patch(v, &with, case.floor[0], case.floor[1], &what);
                let dark = mean_lum(&bare, &ps) - mean_lum(&with, &ps);
                assert!(dark > 12.0, "{what}: no shadow past the seam at {:?} ({dark})", case.floor);
                rig.no_errors();
            }
        }
    }
}

/// **Every caster's shadow holds when the casters' footprints cover the whole ring.** Four
/// 2 x 6 x 2 huts round the 40-voxel ring (x 4, 14, 24, 34), a sun 0.6 up toward +x: each
/// hut's footprint on the map (its sphere swept along the sun) is about 20 voxels, so together
/// they leave no gap and the map's window is the whole ring. The floor each hut's point 3 up
/// shades (3 voxels -x of its middle) is darker than with no huts. Rejects a whole-ring window
/// whose casters are moved by whole laps so their footprints start in it but are then read
/// only on its first lap: a footprint moved past the ring's end loses its shadow.
#[test]
fn every_casters_shadow_holds_when_their_footprints_cover_the_whole_ring() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let l = set_sun(&mut rig, [0.8, 0.6, 0.05]);
    let xs = [4.0f32, 14.0, 24.0, 34.0];
    // Each footprint: the hut's sphere (half-diagonal sqrt(11), plus a voxel) stretched by the
    // slant either way; together longer than the ring, with no hut's more than 10 from the next.
    let r = 11f32.sqrt() + 1.0;
    assert!(2.0 * r * (1.0 + l[0] / l[1]) > 10.0, "fixture: the footprints leave gaps");
    let points: Vec<[f32; 2]> = xs.iter().map(|&x| shade_of(l, x + 1.0, 12.0, 3.0)).collect();
    let instances: Vec<FineInstance> = xs.iter().enumerate().map(|(i, &x)| building(i as u64 + 1, 0, [x, G, 11.0])).collect();
    for (primary, look) in primaries() {
        for (name, v) in two_views([20.0, G, 12.0], 30.0) {
            let what = format!("{primary} {name}");
            let mut core = rig.core();
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("hut", 2, 6, 1, GREY)], ..Default::default() })).unwrap();
            let bare = shoot(&rig, &mut core, &scene, &v, look);
            core.set_fine_instances(instances.clone(), look_now(), Some(0));
            let with = shoot(&rig, &mut core, &scene, &v, look);
            assert_eq!(core.fine_stats().unwrap().casters, 4, "{what}");
            let dark: Vec<i32> = points.iter().map(|p| {
                let q = floor_at(&v, &with, p[0], p[1], &what);
                lum(&bare, q) - lum(&with, q)
            }).collect();
            let lost: Vec<_> = xs.iter().zip(&dark).filter(|(_, d)| **d <= 12).collect();
            assert!(lost.is_empty(), "{what}: huts (x, darkening) whose shadow is missing: {lost:?} (all {dark:?})");
            rig.no_errors();
        }
    }
}

/// **The shadow eases through every fade and ends at the new model's.** Fade 1 s, frames every
/// 1/8 s on the frame clock, the floor patch a box point 5 up shades:
/// - a switch between two models of the same shape: every frame keeps at least 3/4 of the full
///   shadow (the two layers' shares together cover it);
/// - a switch from the tall box to a 2-tall one (which does not reach the patch): every frame
///   lies between the ends within a quarter of the shadow, the middle frame partly shaded (no
///   pop), the last as without a model;
/// - a building easing in over 1 s: none at first, partly midway, whole at the end;
/// - a change of level (a 2-level box, the aimed voxel size raised): every frame keeps 3/4.
///
/// Rejects shares that are not complementary (a switch or level fade thins the shadow midway),
/// a shadow that switches at once while the picture fades, one left at the old model's, and an
/// easing building that casts whole from its first frame.
#[test]
fn the_fine_shadow_eases_through_switches_level_fades_and_appearing() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let l = set_sun(&mut rig, [0.4472, 0.7937, -0.4123]);
    let foot = [12.0, G, 8.0];
    let f = shade_of(l, foot[0] + 1.0, foot[2] + 1.0, 5.0);
    let models = vec![
        block("tall", 2, 8, 2, GREY),
        block("tall again", 2, 8, 2, [0.5, 0.6, 0.9]),
        block("short", 2, 2, 2, GREY),
    ];
    let slow = LodLook { fade_s: 1.0, ..LodLook::default() };
    let frames = |t0: f64| (0..=9).map(move |k| t0 + f64::from(k) * 0.125);
    for (primary, look) in primaries() {
        for (name, v) in two_views([12.0, G, 11.0], 20.0) {
            let what = format!("{primary} {name}");
            let mut core = rig.core();
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
            core.set_fine_clock(1.0);
            let bare = shoot(&rig, &mut core, &scene, &v, look);
            core.set_fine_instances(vec![building(1, 0, foot)], slow, Some(0));
            let tall = shoot(&rig, &mut core, &scene, &v, look);
            let ps = floor_patch(&v, &tall, f[0], f[1], &what);
            let open = mean_lum(&bare, &ps);
            let full = open - mean_lum(&tall, &ps);
            assert!(full > 12.0, "fixture, {what}: the tall box does not shade the patch ({full})");
            // Darkening as a share of the full shadow.
            let share = |shot: &Shot| (open - mean_lum(shot, &ps)) / full;

            // A switch to the same shape: the shadow holds.
            let mut faded = 0;
            for t in frames(2.0) {
                core.set_fine_clock(t);
                core.set_fine_instances(vec![building(1, 1, foot)], slow, Some(0));
                let s = share(&shoot(&rig, &mut core, &scene, &v, look));
                faded += core.fine_stats().unwrap().fading;
                assert!((0.75..=1.25).contains(&s), "{what}: switch to the same shape at {t}: {s:.2} of the shadow");
            }
            assert!(faded > 0, "fixture, {what}: the switch never faded");

            // A switch to the short box: between the ends, partly midway, gone at the end.
            let mut seen = Vec::new();
            for t in frames(4.0) {
                core.set_fine_clock(t);
                core.set_fine_instances(vec![building(1, 2, foot)], slow, Some(0));
                seen.push(share(&shoot(&rig, &mut core, &scene, &v, look)));
            }
            assert!(seen.iter().all(|s| (-0.25..=1.25).contains(s)), "{what}: switch to the short box leaves the ends' range: {seen:.2?}");
            assert!(seen[4] > 0.15 && seen[4] < 0.85, "{what}: switch to the short box pops (midway {:.2}): {seen:.2?}", seen[4]);
            assert!(seen[9].abs() <= 0.25, "{what}: switch to the short box ends at {:.2} of the tall box's shadow: {seen:.2?}", seen[9]);

            // A building easing in.
            core.set_fine_instances(vec![], slow, Some(0));
            core.set_fine_clock(6.0);
            let _ = shoot(&rig, &mut core, &scene, &v, look);
            core.set_fine_appear(1.0);
            let mut seen = Vec::new();
            for t in frames(7.0) {
                core.set_fine_clock(t);
                core.set_fine_instances(vec![building(3, 0, foot)], slow, Some(0));
                seen.push(share(&shoot(&rig, &mut core, &scene, &v, look)));
            }
            assert!(seen.iter().all(|s| (-0.25..=1.25).contains(s)), "{what}: easing in leaves the ends' range: {seen:.2?}");
            assert!(seen[0] <= 0.25, "{what}: an easing building casts {:.2} of its shadow on its first frame: {seen:.2?}", seen[0]);
            assert!(seen[4] > 0.15 && seen[4] < 0.85, "{what}: easing in pops (midway {:.2}): {seen:.2?}", seen[4]);
            assert!(seen[9] >= 0.75, "{what}: easing in ends at {:.2} of the shadow: {seen:.2?}", seen[9]);
            core.set_fine_appear(0.0);

            // A change of level: the aimed voxel size raised past the finest level's.
            core.set_fine_instances(vec![], slow, None);
            core.set_fine_clock(9.0);
            let _ = shoot(&rig, &mut core, &scene, &v, look);
            let fine_px = LodLook { target_px: 0.05, ..slow };
            let coarse_px = LodLook { target_px: 50.0, ..slow };
            core.set_fine_instances(vec![building(4, 0, foot)], fine_px, None);
            let _ = shoot(&rig, &mut core, &scene, &v, look);
            assert_eq!(core.fine_stats().unwrap().per_level[0], 1, "fixture, {what}: the box does not start at its finest level");
            let mut faded = 0;
            for t in frames(10.0) {
                core.set_fine_clock(t);
                core.set_fine_instances(vec![building(4, 0, foot)], coarse_px, None);
                let s = share(&shoot(&rig, &mut core, &scene, &v, look));
                faded += core.fine_stats().unwrap().fading;
                assert!((0.75..=1.25).contains(&s), "{what}: level fade at {t}: {s:.2} of the shadow");
            }
            let st = core.fine_stats().unwrap();
            assert!(faded > 0 && st.per_level[1] == 1, "fixture, {what}: the level never changed by a fade ({faded} fading, {st:?})");
            rig.no_errors();
        }
    }
}

/// **A hidden cell comes back, with its shadow, and hiding leaves the bricks alone.** A 7-tall
/// pillar of terrain: shown, it shades the floor down-sun; hidden, the floor there is as with
/// no pillar and the pixel over its top shows no pillar cell; shown again, both come back. The
/// core's brick levels read the same bytes before, while and after it is hidden (the terrain
/// feed is untouched). Under the ray primary and the app's mesh. Rejects a hidden set that
/// never clears (the pillar stays gone), a shadow that does not come back with it, and hiding
/// done by writing the bricks.
#[test]
fn a_hidden_cell_comes_back_with_its_shadow_and_hiding_leaves_the_bricks() {
    let Some(mut rig) = rig() else { return };
    let plain = Scene::empty().floor();
    let mut pillar = plain.clone();
    for y in 2..9 {
        pillar.solid(14, y, 10, 2);
    }
    let cells: Vec<[u32; 3]> = (2..9).map(|y| [14, y, 10]).collect();
    rig.load(&plain);
    let l = set_sun(&mut rig, [0.4472, 0.7937, -0.4123]);
    let f = shade_of(l, 14.5, 10.5, 3.0);
    let top = [14.5, 9.0, 10.5];
    for (primary, look) in primaries() {
        for (name, v) in two_views([14.0, G, 12.0], 16.0) {
            let what = format!("{primary} {name}");
            rig.load(&plain);
            set_sun(&mut rig, l);
            let mut core = rig.core();
            core.set_hidden_cells(&rig.gpu, &[]).unwrap();
            let bare = shoot(&rig, &mut core, &plain, &v, look);
            rig.load(&pillar);
            set_sun(&mut rig, l);
            let mut core = rig.core();
            let frame = |rig: &Rig, core: &mut RenderCore, hide: bool| {
                if matches!(look.primary, Primary::Mesh { .. }) {
                    core.sync_meshes(&rig.gpu, &rig.r, &pillar.cells).expect("sync meshes");
                }
                core.set_hidden_cells(&rig.gpu, if hide { &cells } else { &[] }).unwrap();
                let shot = rig.shot(core, &v, look);
                let bricks = (read_raw(&rig.gpu, &core.bricks.l1.texture, 16), read_raw(&rig.gpu, &core.bricks.l2.texture, 4));
                (shot, bricks)
            };
            let (shown, b0) = frame(&rig, &mut core, false);
            let (hidden, b1) = frame(&rig, &mut core, true);
            let (again, b2) = frame(&rig, &mut core, false);
            assert!(core.hidden_cells().is_empty(), "{what}: the hidden list did not clear");
            let pf = floor_at(&v, &hidden, f[0], f[1], &what);
            let dark = lum(&bare, pf) - lum(&shown, pf);
            assert!(dark > 12, "fixture, {what}: the pillar casts no shadow at {f:?} ({dark})");
            let left = lum(&bare, pf) - lum(&hidden, pf);
            assert!(left.abs() * 4 <= dark, "{what}: the hidden pillar still shades the floor ({left} of {dark})");
            let back = lum(&bare, pf) - lum(&again, pf);
            assert!(back * 4 >= dark * 3, "{what}: the pillar's shadow does not come back ({back} of {dark})");
            let tp = pix(&v, top).expect("the pillar's top is in the picture");
            assert_eq!(shows(&shown, tp).map(|c| c[1]), Some(8), "fixture, {what}: pixel {tp} does not show the pillar's top");
            assert!(shows(&hidden, tp).is_none_or(|c| !cells.contains(&c)), "{what}: the hidden pillar still draws ({:?})", shows(&hidden, tp));
            assert_eq!(shows(&again, tp), shows(&shown, tp), "{what}: the pillar does not draw again once shown");
            assert!(b0 == b1 && b1 == b2, "{what}: hiding the pillar changed the core's bricks");
            rig.no_errors();
        }
    }
}

/// **With no fine model casting, the picture is the one with the fine shadow switched off**:
/// a fine pass with no instances draws the shadow-off picture byte for byte, and so does the
/// frame after a casting box is taken away (the box's own frame differs: the fixture is
/// live). Under the ray primary and the app's mesh. Rejects a map left switched on, or read
/// stale, once nothing casts, and a cost visible in a world with no fine models.
#[test]
fn with_no_fine_model_casting_the_picture_is_the_shadow_off_picture() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    set_sun(&mut rig, [0.4472, 0.7937, -0.4123]);
    for (primary, look) in primaries() {
        for (name, v) in two_views([14.0, G, 12.0], 24.0) {
            let what = format!("{primary} {name}");
            let mut core = rig.core();
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("tall", 2, 8, 1, GREY)], ..Default::default() })).unwrap();
            core.set_fine_shadows(false);
            let off = shoot(&rig, &mut core, &scene, &v, look);
            core.set_fine_shadows(true);
            let none = shoot(&rig, &mut core, &scene, &v, look);
            core.set_fine_instances(vec![building(1, 0, [13.0, G, 9.0])], look_now(), Some(0));
            let cast = shoot(&rig, &mut core, &scene, &v, look);
            core.set_fine_instances(vec![], look_now(), Some(0));
            let after = shoot(&rig, &mut core, &scene, &v, look);
            let differ = |a: &Shot, b: &Shot| (0..a.surface.len()).filter(|&p| step(&a.rgba, &b.rgba, p) > 0).count();
            assert!(differ(&cast, &off) > 0, "fixture, {what}: the box changes nothing");
            assert_eq!(differ(&none, &off), 0, "{what}: no instance, the shadow on differs from off");
            assert_eq!(differ(&after, &off), 0, "{what}: after the box is taken away the picture differs from the shadow-off one");
            rig.no_errors();
        }
    }
}

/// The hardware sun (`--features rtx`, a device with ray queries).
#[cfg(feature = "rtx")]
mod traced {
    use super::*;
    use crate::wgpu_backend::allow_ray_queries;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;
    use crate::wgpu_backend::render_core::SunPath;

    fn traced_rig() -> Option<Rig> {
        allow_ray_queries(true);
        let opened = Gpu::open();
        allow_ray_queries(false);
        let gpu = match opened {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return None;
            }
        };
        if !gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return None;
        }
        let p = params();
        let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
        let target = Headless::new(&gpu, &r).expect("headless target");
        Some(Rig { gpu, r, target, key: 0 })
    }

    fn traced_core(rig: &Rig) -> RenderCore {
        let mut core = rig.core();
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware sun pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        core
    }

    /// **Under the hardware sun a fine model casts, and a hidden cell neither draws nor casts
    /// and comes back with its shadow**, for the full trace and the app's (terrain traced, the
    /// plants marched), each frame saying it traced. A 2 x 8 x 2 box darkens the floor down-sun
    /// and not up-sun; a 7-tall terrain pillar shades the floor, hidden it does not (and its top
    /// pixel shows no pillar), shown again it does. Rejects a hardware `rcSun` that skips the
    /// fine map, an acceleration structure that keeps the hidden cells (they cast in
    /// hardware), and one not rebuilt when they come back.
    #[test]
    fn under_the_hardware_sun_a_fine_model_casts_and_a_hidden_cell_neither_draws_nor_casts() {
        let Some(mut rig) = traced_rig() else { return };
        let plain = Scene::empty().floor();
        let mut pillar = plain.clone();
        for y in 2..9 {
            pillar.solid(26, y, 10, 2);
        }
        let cells: Vec<[u32; 3]> = (2..9).map(|y| [26, y, 10]).collect();
        let sun = [0.4472, 0.7937, -0.4123];
        let suns = [("full trace", SunPath::Hardware), ("app", SunPath::HardwarePlantMarch)];
        let views = two_views([20.0, G, 12.0], 28.0);
        let foot = [12.0, G, 8.0];
        rig.load(&plain);
        let l = set_sun(&mut rig, sun);
        let far = shade_of(l, foot[0] + 1.0, foot[2] + 1.0, 4.0);
        let hl = (l[0] * l[0] + l[2] * l[2]).sqrt();
        let near = [foot[0] + 1.0 + 3.0 * l[0] / hl, foot[2] + 1.0 + 3.0 * l[2] / hl];
        let pf = shade_of(l, 26.5, 10.5, 3.0);
        let top = [26.5, 9.0, 10.5];
        // The plain floor: the fine box's frames, and the bare floor the pillar is judged by.
        let mut bare_floor = Vec::new();
        {
            let mut core = traced_core(&rig);
            core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![block("tall", 2, 8, 1, GREY)], ..Default::default() })).unwrap();
            for (sname, s) in suns {
                let look = CoreLook { sun: s, ..CoreLook::four_samples() };
                for (name, v) in &views {
                    let what = format!("{sname} {name}");
                    core.set_fine_instances(vec![], look_now(), Some(0));
                    let bare = shoot(&rig, &mut core, &plain, v, look);
                    core.set_fine_instances(vec![building(1, 0, foot)], look_now(), Some(0));
                    let with = shoot(&rig, &mut core, &plain, v, look);
                    assert!(core.hardware_sun_drawn(), "{what}: the frame did not trace");
                    let (pa, pb) = (floor_at(v, &with, far[0], far[1], &what), floor_at(v, &with, near[0], near[1], &what));
                    let dark = lum(&bare, pa) - lum(&with, pa);
                    let lit = lum(&bare, pb) - lum(&with, pb);
                    assert!(dark > 12, "{what}: the fine box casts no shadow under the hardware sun ({dark})");
                    assert!(lit.abs() * 4 <= dark, "{what}: the floor up-sun changed by {lit} (shadow {dark})");
                    bare_floor.push(bare);
                }
            }
            rig.no_errors();
        }
        rig.load(&pillar);
        set_sun(&mut rig, sun);
        let mut core = traced_core(&rig);
        let mut i = 0;
        for (sname, s) in suns {
            let look = CoreLook { sun: s, ..CoreLook::four_samples() };
            for (name, v) in &views {
                let what = format!("{sname} {name}");
                let bare = &bare_floor[i];
                i += 1;
                let frame = |core: &mut RenderCore, hide: bool| {
                    core.sync_meshes(&rig.gpu, &rig.r, &pillar.cells).expect("sync meshes");
                    core.set_hidden_cells(&rig.gpu, if hide { &cells } else { &[] }).unwrap();
                    let shot = rig.shot(core, v, look);
                    assert!(core.hardware_sun_drawn(), "{what}: the frame did not trace");
                    shot
                };
                let shown = frame(&mut core, false);
                let hidden = frame(&mut core, true);
                let again = frame(&mut core, false);
                let p = floor_at(v, &hidden, pf[0], pf[1], &what);
                let dark = lum(bare, p) - lum(&shown, p);
                assert!(dark > 12, "fixture, {what}: the pillar casts no shadow ({dark})");
                let left = lum(bare, p) - lum(&hidden, p);
                assert!(left.abs() * 4 <= dark, "{what}: the hidden pillar still shades the floor under the hardware sun ({left} of {dark})");
                let back = lum(bare, p) - lum(&again, p);
                assert!(back * 4 >= dark * 3, "{what}: the pillar's shadow does not come back ({back} of {dark})");
                let tp = pix(v, top).expect("the pillar's top is in the picture");
                assert_eq!(shows(&shown, tp).map(|c| c[1]), Some(8), "fixture, {what}: pixel {tp} does not show the pillar's top");
                assert!(shows(&hidden, tp).is_none_or(|c| !cells.contains(&c)), "{what}: the hidden pillar still draws");
                assert_eq!(shows(&again, tp), shows(&shown, tp), "{what}: the pillar does not draw again");
            }
        }
        rig.no_errors();
    }
}


// These fixtures upload terrain directly, so each new terrain scene represents a
// whole refresh of the resolved texture (the hosted feed supplies its compose list).
fn resolve_fixture(rig: &mut Rig, core: &mut RenderCore,
    world: &crate::wgpu_backend::world_feed::WorldFeed,
    atlas: &mut crate::wgpu_backend::life_feed::PlantOccupancy) {
    rig.r.set_plant_light(&rig.gpu, atlas.texture(), atlas.resolved());
    core.rebind(&rig.gpu, &rig.r);
    let mut ring = crate::wgpu_backend::upload::UploadRing::new(&rig.gpu, 4096, 1);
    let mut up = ring.begin(&rig.gpu, 0).unwrap();
    let mut e = rig.gpu.encoder("resolve fixture light");
    atlas.resolve(&rig.gpu, &mut e, world, rig.r.volume_texture(), rig.r.canopy_texture(),
        true, &[], true, Some(core.bricks()), &mut up).unwrap();
    up.finish(&mut e);
    rig.gpu.queue.submit([e.finish()]);
}

/// A ray crosses the seam before it hits an off-camera trunk. Stamp the
/// reference independently at its authored coordinates. Compare the floor
/// receiver through a full grow/shrink cycle, including the submerged case.
#[test]
fn a_published_plant_page_shades_like_the_stamp_then_releases_the_receiver() {
    use crate::voxel::EmitCell;
    use crate::wgpu_backend::life_feed::{KeyLayout, LifeFeed, PlantOccupancy, ShapeCell, ShapeLib};
    use crate::wgpu_backend::world_feed::WorldFeed;
    let sun = [0.95, 0.3, 0.0213];
    for torus in [false, true] {
        let motion = crate::plants::PlantMotion { feed_life: true, ..Default::default() };
        let Some(mut rig) = rig_with_params(VoxelParams { wrap_z: torus, plants: Some(motion), ..params() }) else { return };
        let dims = (W,H,D);
        let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
        let stem: Vec<_> = (0..6).map(|y| ShapeCell { offset: [0,y,0], tag: 0, material: 1, rank: 0 }).collect();
        let tree = lib.push(&stem, 6, None).unwrap();
        let leaf = lib.push(&[ShapeCell { offset: [0,0,0], tag: 0x10, material: 2, rank: 0 }], 1, None).unwrap();
        let mut feed = LifeFeed::new(&rig.gpu, dims, torus, &lib).unwrap();
        let mut atlas = PlantOccupancy::new(&rig.gpu, dims);
        let world = WorldFeed::new(&rig.gpu, dims, torus, &[]).unwrap();
        let z = 11;
        let x = 1;
        let mut raw = Scene::empty().floor();
        if torus {
            for y in 2..8 { raw.cells[idx(x,y,z)].0[1] = 255; }
        }
        let mut stamp = raw.clone();
        for y in 2..8 {
            stamp.part(x, y, z, 1);
            stamp.cells[idx(x,y,z)].0[1] = raw.cells[idx(x,y,z)].0[1];
        }
        let dy = 3.1;
        let focus = shade_of(unit(sun), x as f32 + 0.5, z as f32 + 0.5, dy);
        let focus = [focus[0] + W as f32, G, focus[1] + if torus { D as f32 } else { 0.0 }];
        let view = CoreCamera::orthographic(focus, 0.0, PITCH_MAX, 4.0).view(PIC);
        let sizes = [0., 0.4, 1., 0.4, 0.];
        let sequence = |rig: &mut Rig, core: &mut RenderCore| -> Vec<f32> {
            sizes.iter().map(|&size| {
                let emit: Vec<_> = (2..8).map(|y| EmitCell {
                    plant: Some(size), ..EmitCell::none(idx(x,y,z) as u32)
                }).collect();
                rig.r.set_emit_cells(&emit);
                set_sun(rig, sun);
                let shot = rig.shot(core, &view, CoreLook::default());
                mean_lum(&shot, &floor_patch(&view, &shot, focus[0], focus[2], "plant receiver"))
            }).collect()
        };
        rig.load(&stamp);
        let mut core = rig.core();
        let reference = sequence(&mut rig, &mut core);
        rig.load(&raw);
        let mut core = rig.core();
        let trunk = super::life_feed::instance(4,tree,(x,2,z));
        let crown = super::life_feed::instance(5,leaf,(x,5,z));
        feed.upsert(&[trunk,crown]);
        let publish = |rig: &mut Rig, core: &mut RenderCore, feed: &mut LifeFeed, atlas: &mut PlantOccupancy| {
            let mut e = rig.gpu.encoder("plant receiver");
            feed.record_expand(&rig.gpu,&mut e,None).unwrap();
            feed.record_plant_bytes(&rig.gpu,&mut e).unwrap();
            let n = atlas.record(&rig.gpu,&mut e,feed,world.marks()).unwrap();
            rig.gpu.queue.submit([e.finish()]);
            resolve_fixture(rig, core, &world, atlas);
            n
        };
        assert_eq!(publish(&mut rig, &mut core, &mut feed, &mut atlas), 1);
        let observed = sequence(&mut rig, &mut core);
        assert!(observed[0] > observed[1] + 2. && observed[1] > observed[2] + 2.,
            "the receiver darkens as the trunk grows: {observed:?}, stamp {reference:?}");
        for (&actual,&old) in observed.iter().zip(&reference) {
            assert!((actual-old).abs() <= 2., "torus {torus}: {observed:?}, stamp {reference:?}");
        }
        assert!((observed[1]-observed[3]).abs() <= 2. && (observed[0]-observed[4]).abs() <= 2.);
        // A hidden wall occupies the trunk. Its model owns its shadow while
        // the wall exists. Digging the wall reveals the already published trunk.
        if !torus {
            let mut wall = raw.clone();
            let hidden: Vec<_> = (2..8).map(|y| [x,y,z]).collect();
            for &[x,y,z] in &hidden { wall.solid(x,y,z,2); }
            rig.load(&wall);
            set_sun(&mut rig, sun);
            let mut wall_core = rig.core();
            resolve_fixture(&mut rig, &mut wall_core, &world, &mut atlas);
            wall_core.sync_meshes(&rig.gpu,&rig.r,&wall.cells).unwrap();
            wall_core.set_hidden_cells(&rig.gpu, &hidden).unwrap();
            wall_core.set_fine(&rig.gpu,&rig.r,Some(FineScene {
                models: vec![block("low building",1,1,1,GREY), block("tall building",1,6,1,GREY)], ..Default::default()
            })).unwrap();
            wall_core.set_fine_instances(vec![building(1,0,[x as f32,G,z as f32])],look_now(),Some(0));
            let sample = |rig: &Rig, core: &mut RenderCore| {
                let shot = rig.shot(core,&view,CoreLook::default());
                mean_lum(&shot,&floor_patch(&view,&shot,focus[0],focus[2],"hidden plant footprint"))
            };
            assert!((sample(&rig,&mut wall_core)-reference[0]).abs() <= 2.);
            let wide = CoreCamera::orthographic([focus[0]+5.,G,focus[2]],0.,PITCH_MAX,16.).view(PIC);
            for (name,look) in primaries() {
                let mut model_shadow = |model| {
                    wall_core.set_fine_instances(vec![building(1,model,[x as f32,G,z as f32])],look_now(),Some(0));
                    let shot = shoot(&rig,&mut wall_core,&wall,&wide,look);
                    mean_lum(&shot,&floor_patch(&wide,&shot,focus[0],focus[2],"building over a plant"))
                };
                let low = model_shadow(0);
                let tall = model_shadow(1);
                assert!(low > tall + 5., "{name}: paused building switch above a hidden trunk: {low} vs {tall}");
            }
            rig.load(&raw);
            rig.r.set_emit_cells(&[]);
            set_sun(&mut rig,sun);
            let mut dug = rig.core();
            resolve_fixture(&mut rig, &mut dug, &world, &mut atlas);
            assert!((sample(&rig,&mut dug)-reference[2]).abs() <= 2., "dig reveals the trunk");
            // Replace the tall voxel trunk with a short model whose own
            // shadow cannot reach this receiver. Turning the fine map off
            // hands the shadow back to the trunk.
            dug.set_fine(&rig.gpu,&rig.r,Some(FineScene {
                models: vec![block("short replacement",1,1,1,GREY)], ..Default::default()
            })).unwrap();
            let wind = crate::wgpu_backend::life_feed::LifeWind {
                breeze: Default::default(), seconds: 0., rain: [0.;3]
            };
            let mut e = rig.gpu.encoder("fine slot tips");
            let draw = feed.record_draw(&rig.gpu,&mut e,0.,&wind,&[1.;20]).unwrap();
            rig.gpu.queue.submit([e.finish()]);
            dug.set_life_draw(Some(draw));
            dug.set_fine_instances(vec![FineInstance { key: 4, model: 0, place: FinePlace::Plant {
                root: [x as f32,G,z as f32], quarter: 0, plant: Some(4), exponent: 1., top: 1.,
            }}],look_now(),Some(0));
            for (_,look) in primaries() {
                let replacement = |core: &mut RenderCore| {
                    let shot = shoot(&rig,core,&raw,&wide,look);
                    mean_lum(&shot,&floor_patch(&wide,&shot,focus[0],focus[2],"short replacement"))
                };
                dug.set_fine_shadow_plants(true);
                let lit = replacement(&mut dug);
                assert_eq!(dug.fine_stats().unwrap().casters,1);
                dug.set_fine_shadow_plants(false);
                let shadow = replacement(&mut dug);
                assert!(lit > shadow + 5., "only the replacement casts: {lit} vs {shadow}");
            }
            // A short fine animal crosses the same shadow. Compare its top
            // with the same pose after removing and restoring the plant.
            dug.set_fine(&rig.gpu,&rig.r,Some(FineScene {
                models: vec![block("animal",1,1,1,GREY)], ..Default::default()
            })).unwrap();
            let show_animal = |rig: &Rig, core: &mut RenderCore, dz: f32| {
                let ax = focus[0];
                let az = focus[2]+dz;
                core.set_fine_instances(vec![FineInstance { key: 7, model: 0, place: FinePlace::Posed {
                    pos: [ax-0.5,G,az-0.5], heading: std::f32::consts::FRAC_PI_2, first: 0, count: 0,
                }}],look_now(),Some(0));
                let cam = CoreCamera::orthographic([ax,G+1.,az],0.,PITCH_MAX,3.).view(PIC);
                let shot = rig.shot(core,&cam,CoreLook::default());
                let px = pix(&cam,[ax,G+1.,az]).unwrap();
                assert!(core.fine_stats().unwrap().instances > 0);
                lum(&shot,px)
            };
            let with = [show_animal(&rig,&mut dug,3.),show_animal(&rig,&mut dug,0.)];
            feed.remove(&[4,5]);
            publish(&mut rig,&mut dug,&mut feed,&mut atlas);
            let without = [show_animal(&rig,&mut dug,3.),show_animal(&rig,&mut dug,0.)];
            assert!((with[0]-without[0]).abs() <= 3 && without[1] > with[1]+5,
                "animal clear and under the trunk: {with:?}, after removal {without:?}");
            feed.upsert(&[trunk,crown]);
            publish(&mut rig,&mut dug,&mut feed,&mut atlas);
        }
        feed.remove(&[4,5]);
        assert_eq!(publish(&mut rig, &mut core, &mut feed, &mut atlas), 1);
        let cleared = sequence(&mut rig, &mut core);
        assert!(cleared.iter().all(|&v| (v-reference[0]).abs() <= 2.), "last caster removed: {cleared:?}");
        rig.no_errors();
    }
}

/// STEP3-LIGHT-TESTS: **the fine sun map stands in for the replaced stand only, and the
/// fine scene keeps its light through a plant update.** Two published trunks, one (slot 4)
/// replaced by a short fine model that casts in the fine sun map, one (slot 9) drawn as
/// voxels; a fine building and a fine animal stand away from both shadows. With the fine
/// sun map on, the replaced trunk's voxel shadow is gone (its receiver reads as the bare
/// floor: one caster, never two) while the other trunk's stays; then the voxel trunk moves
/// along z (draw, light pages and slot tips republished together): its old receiver lightens, its
/// new one darkens, the replaced receiver stays lit, and the building and the animal read
/// the same as before the update. Rejects a sun map that suppresses every plant's voxel
/// shadow, one keyed by the wrong id, a stale page after the move, and a plant update that
/// disturbs the fine scene's lists or its sun map.
#[test]
fn only_the_replaced_stand_loses_its_voxel_shadow_and_the_fine_scene_survives_a_plant_update() {
    use crate::wgpu_backend::life_feed::{KeyLayout, LifeFeed, LifeWind, PlantOccupancy, ShapeCell, ShapeLib};
    use crate::wgpu_backend::world_feed::WorldFeed;
    let sun = [0.95, 0.3, 0.0213];
    let motion = crate::plants::PlantMotion { feed_life: true, ..Default::default() };
    let Some(mut rig) = rig_with_params(VoxelParams { plants: Some(motion), ..params() }) else { return };
    let dims = (W, H, D);
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let stem: Vec<_> = (0..6).map(|y| ShapeCell { offset: [0, y, 0], tag: 0, material: 1, rank: 0 }).collect();
    let tree = lib.push(&stem, 6, None).unwrap();
    let mut feed = LifeFeed::new(&rig.gpu, dims, false, &lib).unwrap();
    let mut atlas = PlantOccupancy::new(&rig.gpu, dims);
    let world = WorldFeed::new(&rig.gpu, dims, false, &[]).unwrap();
    let raw = Scene::empty().floor();
    rig.load(&raw);
    let l = set_sun(&mut rig, sun);
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene {
        models: vec![block("short replacement", 1, 1, 1, GREY), block("building", 2, 3, 1, GREY), block("animal", 1, 1, 1, GREY)],
        ..Default::default()
    })).unwrap();
    core.set_fine_shadow_plants(true);
    let wind = LifeWind { breeze: Default::default(), seconds: 0., rain: [0.; 3] };
    // Publish the plants' light pages and the draw (its slot tips) of the same revision.
    let publish = |rig: &mut Rig, core: &mut RenderCore, feed: &mut LifeFeed, atlas: &mut PlantOccupancy| {
        let mut e = rig.gpu.encoder("fine scene plant update");
        feed.record_expand(&rig.gpu, &mut e, None).unwrap();
        feed.record_plant_bytes(&rig.gpu, &mut e).unwrap();
        atlas.record(&rig.gpu, &mut e, feed, world.marks()).unwrap();
        let draw = feed.record_draw(&rig.gpu, &mut e, 0., &wind, &[1.; 20]).unwrap();
        rig.gpu.queue.submit([e.finish()]);
        resolve_fixture(rig, core, &world, atlas);
        core.set_life_draw(Some(draw));
    };
    let (replaced, voxel_z) = ((30u32, 6u32), 16u32);
    let fine = || vec![
        FineInstance { key: 4, model: 0, place: FinePlace::Plant {
            root: [replaced.0 as f32, G, replaced.1 as f32], quarter: 0, plant: Some(4), exponent: 1., top: 1.,
        } },
        building(1, 1, [12., G, 1.]),
        FineInstance { key: 7, model: 2, place: FinePlace::Posed {
            pos: [24., G, 21.], heading: std::f32::consts::FRAC_PI_2, first: 0, count: 0,
        } },
    ];
    // Where a trunk point 4 voxels over the floor puts its shade; the short model (one
    // voxel tall) shades only the first 3.2 voxels of that path.
    let receiver = |x: u32, z: u32| shade_of(l, x as f32 + 0.5, z as f32 + 0.5, 4.0);
    let view = CoreCamera::orthographic([20., G, 11.], 0., PITCH_MAX, 24.).view(PIC);
    let building_top = [13., G + 3., 2.];
    let animal_top = [24.5, G + 1., 21.5];
    for (name, look) in primaries() {
        feed.remove(&[4, 9]);
        publish(&mut rig, &mut core, &mut feed, &mut atlas);
        core.set_fine_instances(fine(), look_now(), Some(0));
        let bare = shoot(&rig, &mut core, &raw, &view, look);
        let floor = |shot: &Shot, x: u32, z: u32, what: &str| {
            let [fx, fz] = receiver(x, z);
            mean_lum(shot, &floor_patch(&view, shot, fx, fz, what))
        };
        let lit = [floor(&bare, replaced.0, replaced.1, "replaced receiver"), floor(&bare, 30, voxel_z, "voxel receiver"),
            floor(&bare, 30, voxel_z + 3, "moved receiver")];
        feed.upsert(&[super::life_feed::instance(4, tree, (replaced.0, 2, replaced.1)),
            super::life_feed::instance(9, tree, (30, 2, voxel_z))]);
        publish(&mut rig, &mut core, &mut feed, &mut atlas);
        core.set_fine_instances(fine(), look_now(), Some(0));
        let before = shoot(&rig, &mut core, &raw, &view, look);
        assert!(core.fine_stats().unwrap().casters >= 1, "{name}: the replacement casts in the fine sun map");
        let a = floor(&before, replaced.0, replaced.1, "replaced receiver");
        let b = floor(&before, 30, voxel_z, "voxel receiver");
        assert!((a - lit[0]).abs() <= 3., "{name}: the replaced trunk still casts its voxel shadow: {a} vs bare {}", lit[0]);
        assert!(b < lit[1] - 5., "{name}: the voxel trunk lost its shadow: {b} vs bare {}", lit[1]);
        let pb = pix(&view, building_top).expect("building on the picture");
        let pa = pix(&view, animal_top).expect("animal on the picture");
        assert!((lum(&before, pb) - lum(&bare, pb)).abs() <= 3 && (lum(&before, pa) - lum(&bare, pa)).abs() <= 3,
            "{name}: publishing plants away from the fine models changed their light");
        // The voxel trunk moves 3 along z, off its old shadow's path.
        feed.upsert(&[super::life_feed::instance(9, tree, (30, 2, voxel_z + 3))]);
        publish(&mut rig, &mut core, &mut feed, &mut atlas);
        core.set_fine_instances(fine(), look_now(), Some(0));
        let after = shoot(&rig, &mut core, &raw, &view, look);
        let old = floor(&after, 30, voxel_z, "old voxel receiver");
        let new = floor(&after, 30, voxel_z + 3, "moved receiver");
        let a2 = floor(&after, replaced.0, replaced.1, "replaced receiver");
        assert!((old - lit[1]).abs() <= 3., "{name}: a stale shadow stays where the trunk stood: {old} vs bare {}", lit[1]);
        assert!(new < lit[2] - 5., "{name}: the moved trunk casts nothing: {new} vs bare {}", lit[2]);
        assert!((a2 - lit[0]).abs() <= 3., "{name}: the plant update brought back the replaced trunk's voxel shadow: {a2}");
        assert!((lum(&after, pb) - lum(&before, pb)).abs() <= 3 && (lum(&after, pa) - lum(&before, pa)).abs() <= 3,
            "{name}: the building or the animal changed under a plant update: building {} -> {}, animal {} -> {}",
            lum(&before, pb), lum(&after, pb), lum(&before, pa), lum(&after, pa));
        assert!(core.fine_stats().unwrap().instances >= 2, "{name}: the fine models left the picture");
    }
    rig.no_errors();
}

#[test]
fn raster_map_moves_and_clears_a_casters_shadow_on_the_first_frame() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let look = CoreLook {
        sun: super::super::SunPath::Raster {
            terrain_ray: false, coarse: false, small: true, draw_only: false,
        },
        ..CoreLook::four_samples()
    };
    let view = two_views([20., G, 10.], 28.)[0].1;
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene {
        models: vec![block("column", 2, 8, 1, GREY)], ..Default::default()
    })).unwrap();
    let first = set_sun(&mut rig, [0.6, 0.8, 0.0]);
    let point = shade_of(first, 20., 9., 5.);
    let bare = shoot(&rig, &mut core, &scene, &view, look);
    let px = floor_at(&view, &bare, point[0], point[1], "floor below the sunward column");
    core.set_fine_instances(vec![building(1, 0, [19., G, 8.])], look_now(), Some(0));
    let shadow = shoot(&rig, &mut core, &scene, &view, look);
    assert!(lum(&shadow,px) < lum(&bare,px));
    set_sun(&mut rig, [-0.6, 0.8, 0.0]);
    let moved = shoot(&rig, &mut core, &scene, &view, look);
    core.set_fine_instances(vec![], look_now(), Some(0));
    let clear = shoot(&rig, &mut core, &scene, &view, look);
    assert_eq!(lum(&moved,px),lum(&clear,px), "the old shadow survived the sun turn");
    set_sun(&mut rig, first);
    let removed = shoot(&rig, &mut core, &scene, &view, look);
    assert_eq!(lum(&removed,px),lum(&bare,px), "the deleted column still casts");
    rig.no_errors();
}

#[test]
fn cached_map_tracks_a_seam_caster_and_replacement_feed() {
    use crate::wgpu_backend::life_feed::{KeyLayout, LifeFeed, LifeWind, ShapeCell, ShapeLib};
    for torus in [false,true] {
        let motion = crate::plants::PlantMotion { feed_life: true, ..Default::default() };
        let Some(mut rig) = rig_with_params(VoxelParams { wrap_z: torus, plants: Some(motion), ..params() }) else { return };
        let dims = (W,H,D);
        let raw = Scene::empty().floor();
        rig.load(&raw);
        let sun = if torus { [0.6,0.8,0.6] } else { [0.6,0.8,0.] };
        let l = set_sun(&mut rig,sun);
        let z = if torus { 1 } else { 9 };
        let q = shade_of(l,1.5,z as f32+0.5,3.);
        let focus = [q[0].rem_euclid(W as f32),G,q[1].rem_euclid(D as f32)];
        let view = two_views(focus,8.)[0].1;
        let mut lib = ShapeLib::new(KeyLayout { materials: 8,bands: 4,wilt_levels: 5,warm: 7,lip_material: 6 });
        let woody: Vec<_> = (0..8).map(|y| ShapeCell { offset: [0,y,0],tag: 0, material: 1,rank: 0 }).collect();
        let shape = lib.push(&woody,7,None).unwrap();
        let mut feed = LifeFeed::new(&rig.gpu,dims,torus,&lib).unwrap();
        let mut core = rig.core();
        let look = CoreLook { sun: super::super::SunPath::Cached { include_ground: false, filtered: false },
            shadow_tiles_per_frame: 255, ..CoreLook::four_samples() };
        let wind = LifeWind { breeze: Default::default(),seconds: 0.,rain: [0.;3] };
        let publish = |rig: &Rig, core: &mut RenderCore, feed: &mut LifeFeed| {
            let mut e = rig.gpu.encoder("publish shadow fixture");
            feed.record_expand(&rig.gpu,&mut e,None).unwrap();
            let draw = feed.record_draw(&rig.gpu,&mut e,0.,&wind,&[1.;20]).unwrap();
            rig.gpu.queue.submit([e.finish()]);
            core.set_life_draw(Some(draw));
            core.sync_shadow_feed(feed,look);
        };
        publish(&rig,&mut core,&mut feed);
        let bare = shoot(&rig,&mut core,&raw,&view,look);
        let at = floor_at(&view,&bare,focus[0],focus[2],"receiver across the seam");
        feed.upsert(&[super::life_feed::instance(0,shape,(1,2,z))]);
        publish(&rig,&mut core,&mut feed);
        let cast = shoot(&rig,&mut core,&raw,&view,look);
        assert!(lum(&cast,at) < lum(&bare,at), "torus {torus}: new trunk must shadow the receiver");
        feed.remove(&[0]);
        publish(&rig,&mut core,&mut feed);
        let gone = shoot(&rig,&mut core,&raw,&view,look);
        assert_eq!(lum(&gone,at),lum(&bare,at),"the last trunk left its old page");
        feed.upsert(&[super::life_feed::instance(0,shape,(1,2,z))]);
        publish(&rig,&mut core,&mut feed);
        assert_eq!(lum(&shoot(&rig,&mut core,&raw,&view,look),at),lum(&cast,at));
        // A sub-threshold turn keeps the active projection. A larger turn must
        // publish a different texture with exactly the cold projection's depths.
        let tiny = [sun[0] + 0.000001, sun[1], sun[2]];
        let original = core.shadow_cache.as_ref().unwrap().plant_depth().1;
        set_sun(&mut rig,tiny);
        shoot(&rig,&mut core,&raw,&view,look);
        assert_eq!(original,core.shadow_cache.as_ref().unwrap().plant_depth().1);
        assert_eq!(core.shadow_rebuild(), Default::default());
        set_sun(&mut rig,[-sun[0],sun[1],sun[2]]);
        let rolling = CoreLook { shadow_tiles_per_frame: 8, ..look };
        let mut swaps = 0;
        for frame in 0..=256 {
            shoot(&rig,&mut core,&raw,&view,rolling);
            let rebuild = core.shadow_rebuild();
            assert_eq!(rebuild.started, frame == 0);
            assert!(!(rebuild.started || rebuild.swapped) || rebuild.in_progress);
            swaps += u32::from(rebuild.swapped);
            if !core.shadow_work_pending() { break; }
        }
        assert_eq!(swaps, 1);
        let (map,slope) = core.shadow_cache.as_ref().unwrap().plant_depth();
        assert!(slope < 0. && !core.shadow_work_pending());
        let swapped = read_raw(&rig.gpu,map,2);
        assert!(swapped.iter().any(|&v| v != 0));
        core.shadow_cache = None;
        publish(&rig,&mut core,&mut feed);
        for _ in 0..2 { shoot(&rig,&mut core,&raw,&view,look); }
        let cold = read_raw(&rig.gpu,core.shadow_cache.as_ref().unwrap().plant_depth().0,2);
        assert!(swapped == cold, "swapped plant depths differ from cold redraw, torus {torus}");
        set_sun(&mut rig,sun);
        let mut empty = LifeFeed::new(&rig.gpu,dims,torus,&lib).unwrap();
        publish(&rig,&mut core,&mut empty);
        assert_eq!(lum(&shoot(&rig,&mut core,&raw,&view,look),at),lum(&bare,at),"reload retained a foreign caster");
        rig.no_errors();
    }
}

#[test]
fn cached_growth_and_horizon_choices_on_a_frozen_receiver() {
    use crate::wgpu_backend::life_feed::{KeyLayout,LifeFeed,LifeTiming,LifeWind,ShapeCell,ShapeLib};
    let params = VoxelParams { plants: Some(crate::plants::PlantMotion { feed_life:true,..Default::default() }), ..params() };
    let Some(mut rig) = rig_with_params(params) else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut core = rig.core();
    let mut lib = ShapeLib::new(KeyLayout { materials:8,bands:4,wilt_levels:5,warm:7,lip_material:6 });
    let empty = lib.push(&[],0,None).unwrap();
    let cells:Vec<_> = (0..6).flat_map(|z| (0..6).map(move |x| ShapeCell { offset:[x,0,z],tag:0,material:1,rank:0 })).collect();
    let canopy = lib.push(&cells,0,None).unwrap();
    let mut feed = LifeFeed::new(&rig.gpu,(W,H,D),false,&lib).unwrap();
    feed.set_timing(LifeTiming { fade_s:1.,grow_s:1.,jitter:0.,colour_fade_s:1. });
    let mut rec = super::life_feed::instance(0,canopy,(19,7,6));
    rec.prev_shape = empty;
    feed.upsert(&[rec]);
    let view = two_views([18.,G,9.],18.)[0].1;
    let capture = |rig:&Rig,core:&mut RenderCore,feed:&mut LifeFeed,clock:f32,filtered:bool,name:&str| {
        let mut enc = rig.gpu.encoder("grow shadow fixture");
        feed.record_expand(&rig.gpu,&mut enc,None).unwrap();
        let draw = feed.record_draw(&rig.gpu,&mut enc,clock,&LifeWind { breeze: Default::default(),seconds: clock as f64,rain:[0.;3] },&[1.;20]).unwrap();
        rig.gpu.queue.submit([enc.finish()]);
        let look = CoreLook { sun: super::super::SunPath::Cached { include_ground:false,filtered },shadow_tiles_per_frame:255,..CoreLook::four_samples() };
        core.set_life_draw(Some(draw));
        core.sync_shadow_feed(feed,look);
        let mut shot = shoot(rig,core,&scene,&view,look);
        for _ in 0..3 {
            if !core.shadow_work_pending() { break; }
            shot = shoot(rig,core,&scene,&view,look);
        }
        if let Some(dir) = std::env::var_os("CUBARIUM_SHADOW_FIXTURE") {
            crate::target::write_png(&std::path::PathBuf::from(dir).join(format!("{name}.png")),PIC.0,PIC.1,&shot.rgba).unwrap();
        }
        let map = core.shadow_cache.as_ref().unwrap().plant_depth().0;
        read_raw(&rig.gpu,map,2).chunks_exact(2).filter(|v| v != &[0,0]).count()
    };
    set_sun(&mut rig,[0.7,0.8,0.]);
    let zero = capture(&rig,&mut core,&mut feed,0.,true,"growth-zero");
    let half = capture(&rig,&mut core,&mut feed,0.5,true,"growth-half");
    let whole = capture(&rig,&mut core,&mut feed,1.,true,"growth-whole");
    assert!(zero < half && half < whole,"coverage must grow between publications ({zero}, {half}, {whole})");
    let binary = capture(&rig,&mut core,&mut feed,0.5,false,"growth-binary");
    assert_eq!(binary,whole,"the binary arm casts the complete canopy");
    set_sun(&mut rig,[1.,0.10,0.]);
    capture(&rig,&mut core,&mut feed,1.,false,"horizon-hard");
    capture(&rig,&mut core,&mut feed,1.,true,"horizon-fade");
    rig.no_errors();
}

#[path = "shadow_map_audit.rs"]
mod shadow_map_audit;

#[path = "shadow_swap_painted.rs"]
mod shadow_swap_painted;
