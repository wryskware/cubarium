//! ROCK-LOOK-TESTS (independent pass, 2026-12-05): the bare-rock look and its fine strata,
//! against the requirements as stated, not the pictures drawn:
//!
//! - The look scales rock's base colour before wetness and light: a wet top, a shadowed top
//!   still read as wet and shadowed (their contrast with a dry, lit top keeps at least half
//!   of today's), and at night a capped top dims as today's does and is never brighter than
//!   the same top by day (no glow).
//! - It changes only rock: built walls and doors beside rock, and water beside rock, draw as
//!   before, pixel for pixel.
//! - The ray and the mesh primaries draw the same look: where both meet the same texel, the
//!   look changes it by the same amount on each.
//! - On a looping map the fine strata have no seam where the map wraps: across the wrap line
//!   the pattern changes no more than across the other cell boundaries in view, on ring
//!   widths that are and are not multiples of 64 and on both axes of a torus.
//!
//! Colours are compared in linear light (the sRGB transfer undone); no picture, colour or tuned
//! amount is pinned. Skips without an adapter, as every GPU test here does.
#![forbid(unsafe_code)]

use super::super::Primary;
use super::super::rock_look::{RockAmounts, RockDraw, RockLook, RockStrata};
use super::*;

fn lin(v: u8) -> f64 {
    let c = f64::from(v) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Pixel `p`'s luminance in linear light.
fn luma(rgba: &[u8], p: usize) -> f64 {
    0.2126 * lin(rgba[4 * p]) + 0.7152 * lin(rgba[4 * p + 1]) + 0.0722 * lin(rgba[4 * p + 2])
}

/// The surface key's cell, `x` taken round the lap of `width`.
fn cell_of(s: [u32; 4], width: u32) -> (u32, u32, u32) {
    ((s[0] & 0xFFF) % width, (s[0] >> 12) & 0x1FF, s[0] >> 21)
}

fn shot_at(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook, size: (u32, u32)) -> Shot {
    let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, size).expect("core frame");
    Shot { rgba, surface: core.read_surface(&rig.gpu).expect("surface") }
}

/// Both primaries, drawing today's rock.
fn primaries() -> [(&'static str, CoreLook); 2] {
    let today = CoreLook { rock: RockDraw::TODAY, ..plain() };
    [("ray", today), ("mesh", CoreLook { primary: Primary::Mesh { samples: 1 }, ..today })]
}

/// Cap-grain with no grain and no flecks: a uniform cap, so one top's base equals another's.
fn uniform_cap() -> RockDraw {
    RockDraw { look: RockLook::CapGrain, strata: RockStrata::None, amounts: RockAmounts { grain: 0.0, flecks: 0.0, ..RockAmounts::DEFAULT } }
}

/// Every look whose sky-facing tops are one colour (no per-voxel grain).
fn uniform_looks() -> Vec<(String, RockDraw)> {
    let mut v: Vec<(String, RockDraw)> = [RockLook::Lift, RockLook::LiftMore, RockLook::PaleCap, RockLook::Slate, RockLook::Rose, RockLook::Strata]
        .into_iter()
        .map(|l| (l.name().to_string(), RockDraw::look(l)))
        .collect();
    v.push(("cap-grain without grain".into(), uniform_cap()));
    v
}

// --- wetness, shadow and night ------------------------------------------------------------------

/// The pillar that shades part of the plateau: x 28..30, y 3..13, z 6..8.
const PILLAR: ([f64; 3], [f64; 3]) = ([28.0, 3.0, 6.0], [30.0, 13.0, 8.0]);
/// The wet patch of the plateau (pore water full): x 4..10, z 14..20.
fn wet_cell(x: u32, z: u32) -> bool {
    (4..10).contains(&x) && (14..20).contains(&z)
}

/// The floor; a rock plateau one voxel thick (its tops at y 2, open to the sky) over x 2..38,
/// z 4..20, its wet patch holding full pore water; the rock pillar on it.
fn plateau() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 2..38 {
        for z in 4..20 {
            if wet_cell(x, z) {
                s.cells[idx(x, 2, z)] = VoxelTexel::pack(2, 0, 0.0, true, 1.0, 0);
                s.sky[idx(x, 2, z)] = 0;
            } else {
                s.solid(x, 2, z, 2);
            }
        }
    }
    let (lo, hi) = PILLAR;
    for x in lo[0] as u32..hi[0] as u32 {
        for z in lo[2] as u32..hi[2] as u32 {
            for y in lo[1] as u32..hi[1] as u32 {
                s.solid(x, y, z, 2);
            }
        }
    }
    s
}

/// Whether the ray `o + t d` (t > 0) meets the box `lo..hi` grown by `e` (shrunk if negative).
fn meets_box(o: [f64; 3], d: [f64; 3], lo: [f64; 3], hi: [f64; 3], e: f64) -> bool {
    let (mut t0, mut t1) = (0.0f64, f64::INFINITY);
    for a in 0..3 {
        let (l, h) = (lo[a] - e, hi[a] + e);
        if d[a].abs() < 1e-12 {
            if o[a] < l || o[a] > h {
                return false;
            }
            continue;
        }
        let (u, v) = ((l - o[a]) / d[a], (h - o[a]) / d[a]);
        t0 = t0.max(u.min(v));
        t1 = t1.min(u.max(v));
    }
    t0 <= t1
}

/// How a plateau top cell lies under the noon sun: `Some(true)` wholly in the pillar's shadow
/// (every sample of its top face sends its sun ray through the pillar, shrunk by 0.05), `Some
/// (false)` wholly lit (no sample's ray comes within 0.05 of it), `None` on the edge.
fn shaded(x: u32, z: u32, sun: [f64; 3]) -> Option<bool> {
    let (lo, hi) = PILLAR;
    let samples = [(0.5, 0.5), (0.1, 0.1), (0.9, 0.1), (0.1, 0.9), (0.9, 0.9)];
    let o = |(u, v): (f64, f64)| [f64::from(x) + u, 3.0, f64::from(z) + v];
    if samples.iter().all(|&s| meets_box(o(s), sun, lo, hi, -0.05)) {
        Some(true)
    } else if samples.iter().all(|&s| !meets_box(o(s), sun, lo, hi, 0.05)) {
        Some(false)
    } else {
        None
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Top { Lit, Shadow, Wet }

/// A plateau top pixel's group: a dry top in the pillar's shadow, a dry lit top, or a lit wet
/// top; tops on the plateau's rim, by the wet patch's edge or within three cells of the pillar
/// (its ambient occlusion) are left out.
fn top_group(s: [u32; 4], sun: [f64; 3]) -> Option<Top> {
    if kind(s) != 1 || material(s) != 2 || face(s) != 1 {
        return None;
    }
    let (x, y, z) = cell_of(s, W);
    if y != 2 || !(3..37).contains(&x) || !(5..19).contains(&z) {
        return None;
    }
    let shade = shaded(x, z, sun)?;
    let wet = wet_cell(x, z);
    let edge = (-1..=1).any(|dx: i32| (-1..=1).any(|dz: i32| wet_cell((x as i32 + dx) as u32, (z as i32 + dz) as u32) != wet));
    if edge {
        return None;
    }
    match (shade, wet) {
        (true, false) => Some(Top::Shadow),
        (false, true) => Some(Top::Wet),
        (false, false) => {
            let near = (x as f64) > PILLAR.0[0] - 3.0 && (x as f64) < PILLAR.1[0] + 3.0 && (z as f64) > PILLAR.0[2] - 3.0 && (z as f64) < PILLAR.1[2] + 3.0;
            (!near).then_some(Top::Lit)
        }
        (true, true) => None,
    }
}

const PLATEAU_PIC: (u32, u32) = (192, 128);

fn plateau_view() -> CoreView {
    CoreCamera::orthographic([20.0, 2.0, 12.0], 0.0, 60.0, 22.0).view(PLATEAU_PIC)
}

/// Mean linear luminance of each group's pixels, and how many.
fn group_means(shot: &Shot, sun: [f64; 3]) -> [(f64, usize); 3] {
    let mut acc = [(0.0, 0usize); 3];
    for (p, s) in shot.surface.iter().enumerate() {
        if let Some(g) = top_group(*s, sun) {
            let k = g as usize;
            acc[k].0 += luma(&shot.rgba, p);
            acc[k].1 += 1;
        }
    }
    acc.map(|(sum, n)| (sum / n.max(1) as f64, n))
}

/// The look scales rock's base before wetness and light, so it keeps them: under every look
/// with a uniform cap, a dry top in the pillar's shadow is still darker than a dry lit top, and
/// a wet lit top darker than a dry one, each by at least half of today's relative contrast. (A
/// look laid over the lit or wetted colour, replacing it, gives the three groups one colour.)
/// The groups come from the scene's geometry and the noon sun, not from the picture.
#[test]
fn wet_and_shadowed_rock_tops_still_read_wet_and_shadowed_under_the_look() {
    let sun = {
        let l = crate::weather::noon(&params()).sun.map(f64::from);
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        l.map(|v| v / n)
    };
    let Some(mut rig) = rig() else { return };
    rig.load(&plateau());
    let view = plateau_view();
    for (what, base) in primaries() {
        let mut core = rig.core();
        let today = shot_at(&rig, &mut core, &view, base, PLATEAU_PIC);
        let [lit, shadow, wet] = group_means(&today, sun);
        eprintln!("{what} today: lit {lit:?} shadow {shadow:?} wet {wet:?}");
        assert!(lit.1 >= 40 && shadow.1 >= 40 && wet.1 >= 40, "{what}: fixture: lit, shadowed and wet tops in view ({lit:?} {shadow:?} {wet:?})");
        let shadow_today = 1.0 - shadow.0 / lit.0;
        let wet_today = 1.0 - wet.0 / lit.0;
        assert!(shadow_today > 0.15 && wet_today > 0.15, "{what}: fixture: today's shadow ({shadow_today:.3}) and wetness ({wet_today:.3}) show");
        for (name, rock) in uniform_looks() {
            let shot = shot_at(&rig, &mut core, &view, CoreLook { rock, ..base }, PLATEAU_PIC);
            let [l, s, w] = group_means(&shot, sun);
            let (shadow_gap, wet_gap) = (1.0 - s.0 / l.0, 1.0 - w.0 / l.0);
            eprintln!("{what} {name}: lit {:.4} shadow gap {shadow_gap:.3} (today {shadow_today:.3}), wet gap {wet_gap:.3} (today {wet_today:.3})", l.0);
            assert!((l.0 - lit.0).abs() > 1e-3, "{what} {name}: fixture: the look shows on the lit tops");
            assert!(shadow_gap >= 0.5 * shadow_today, "{what} {name}: a shadowed top no longer reads as shadowed ({shadow_gap:.3} against today's {shadow_today:.3})");
            assert!(wet_gap >= 0.5 * wet_today, "{what} {name}: a wet top no longer reads as wet ({wet_gap:.3} against today's {wet_today:.3})");
        }
    }
    rig.no_errors();
}

/// A clear midnight over the fixture's palette.
fn midnight(p: &VoxelParams) -> crate::weather::Look {
    use crate::weather::{Weather, WeatherEase};
    let night = Weather { day_phase: 0.0, daylight: 0.0, sun_elevation: -std::f32::consts::FRAC_PI_2, ..Weather::CLEAR_NOON };
    crate::weather::look(&WeatherEase::default().advance(&night, 0.0, p.width, 0.0), p)
}

/// Set the rig's sky to `look` and draw a walk frame, as `Rig::load` does after its noon.
fn set_sky(rig: &mut Rig, look: crate::weather::Look) {
    rig.r.force_look_for_test(look);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// A look changes rock's base colour and nothing after it, so a sky-facing top drawn under it
/// is the top today's look draws for rock whose palette colour is that base: the look's cap
/// (`RockDraw::words`, words 1..4, linear) mixed into the fixture's rock by the look's cap
/// share (word 4). For pale-cap, cap-grain without grain and lift (the darkest), on both
/// primaries, at noon and at midnight, every plateau top (dry and wet, lit and in the pillar's shadow) matches, within
/// 2 sRGB steps a channel, the same pixel of a second rig whose palette rock is that colour,
/// drawn with today's look. A look laid over the wetness, the light or the night (a glow)
/// differs. Then the requirement's own words: every pale-capped top (pale-cap, cap-grain as
/// configured by default and without grain) is no brighter at midnight than at noon. (Lift's
/// count is printed, not asserted: it is not a cap, and the painted rig shows whether its
/// tops' night light is the look's or the light's.)
#[test]
fn a_capped_top_is_rock_of_the_cap_colour_by_day_and_by_night_and_never_glows() {
    let Some(mut rig) = rig() else { return };
    let scene = plateau();
    rig.load(&scene);
    let view = plateau_view();
    let p = rig.r.params();
    let (noon, night) = (crate::weather::noon(&p), midnight(&p));
    let plateau_top = |s: [u32; 4]| {
        let (x, y, z) = cell_of(s, W);
        kind(s) == 1 && material(s) == 2 && face(s) == 1 && y == 2 && (3..37).contains(&x) && (5..19).contains(&z)
    };
    let mut failures = Vec::new();
    // The pale cap at full and at the configured share, and the darkest lift (one rig each).
    let looks = [
        ("pale-cap", RockDraw::look(RockLook::PaleCap)),
        ("cap-grain without grain", uniform_cap()),
        ("lift", RockDraw::look(RockLook::Lift)),
    ];
    for (name, draw) in looks {
        let w = draw.words();
        let (cap, share) = ([w[1], w[2], w[3]].map(f32::from_bits), f32::from_bits(w[4]));
        let painted = std::array::from_fn(|c| p.rock[c] + (cap[c] - p.rock[c]) * share);
        let Some(mut twin) = rig_with_params(VoxelParams { rock: painted, ..params() }) else { return };
        twin.load(&scene);
        for (what, base) in primaries() {
            let mut shots = Vec::new();
            for sky in [noon, night] {
                set_sky(&mut rig, sky);
                set_sky(&mut twin, sky);
                let mut core = rig.core();
                let looked = shot_at(&rig, &mut core, &view, CoreLook { rock: draw, ..base }, PLATEAU_PIC);
                let mut core = twin.core();
                let reference = shot_at(&twin, &mut core, &view, base, PLATEAU_PIC);
                shots.push((looked, reference));
            }
            for (k, (looked, reference)) in shots.iter().enumerate() {
                let when = ["noon", "midnight"][k];
                let (mut n, mut off, mut worst) = (0, 0, 0);
                for q in 0..looked.surface.len() {
                    let s = looked.surface[q];
                    if !plateau_top(s) || reference.surface[q] != s {
                        continue;
                    }
                    n += 1;
                    let d = step(&looked.rgba, &reference.rgba, q);
                    worst = worst.max(d);
                    off += usize::from(d > 2);
                }
                eprintln!("{what} {name} {when}: {off} of {n} plateau tops differ from rock painted {painted:.3?} (worst {worst} steps)");
                assert!(n >= 2000, "{what} {name} {when}: fixture: {n} plateau tops in view");
                if off > 0 {
                    failures.push(format!("{what} {name} {when}: {off} of {n} tops differ from rock painted the look's colour by more than 2 steps (worst {worst})"));
                }
            }
            let capped = matches!(draw.look, RockLook::PaleCap | RockLook::CapGrain);
            let ((day, _), (dark, twin_dark)) = (&shots[0], &shots[1]);
            let brighter = (0..day.surface.len()).filter(|&q| plateau_top(day.surface[q]) && dark.surface[q] == day.surface[q] && luma(&dark.rgba, q) > luma(&day.rgba, q) + 1e-3).count();
            let twin_brighter = (0..day.surface.len()).filter(|&q| plateau_top(day.surface[q]) && twin_dark.surface[q] == day.surface[q] && luma(&twin_dark.rgba, q) > luma(&shots[0].1.rgba, q) + 1e-3).count();
            eprintln!("{what} {name}: {brighter} tops brighter at midnight than at noon ({twin_brighter} on the painted rig under today's look)");
            if capped && brighter > 0 {
                failures.push(format!("{what} {name}: {brighter} capped tops are brighter at midnight than at noon"));
            }
        }
        twin.no_errors();
    }
    // Cap-grain as configured by default, grain and flecks included: no top brighter at night.
    for (what, base) in primaries() {
        let look = CoreLook { rock: RockDraw::DEFAULT, ..base };
        set_sky(&mut rig, noon);
        let day = shot_at(&rig, &mut rig.core(), &view, look, PLATEAU_PIC);
        set_sky(&mut rig, night);
        let dark = shot_at(&rig, &mut rig.core(), &view, look, PLATEAU_PIC);
        let brighter = (0..day.surface.len()).filter(|&q| plateau_top(day.surface[q]) && dark.surface[q] == day.surface[q] && luma(&dark.rgba, q) > luma(&day.rgba, q) + 1e-3).count();
        eprintln!("{what} cap-grain: {brighter} tops brighter at midnight than at noon");
        if brighter > 0 {
            failures.push(format!("{what} cap-grain: {brighter} capped tops are brighter at midnight than at noon"));
        }
    }
    rig.no_errors();
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

// --- only rock changes ----------------------------------------------------------------------------

/// The floor; a rock block x 10..13, z 10..13, y 2..=5; a built stone wall block beside it on
/// +x (x 13..16) and a door block on -x (x 7..10), the same size; a pool of free water on the
/// soil in front of the rock (x 10..13, z 7..10, y 2), against the rock's front face.
fn neighbours() -> Scene {
    let mut s = Scene::empty().floor();
    for z in 10..13 {
        for y in 2..=5 {
            for x in 10..13 {
                s.solid(x, y, z, 2);
            }
            for (x0, m) in [(13, 4u8), (7, 5u8)] {
                for x in x0..x0 + 3 {
                    s.cells[idx(x, y, z)] = VoxelTexel::pack_built(m, crate::voxel::PART_NONE, 0, 0.0, true, 0.0, 0);
                    s.sky[idx(x, y, z)] = 0;
                }
            }
        }
    }
    for x in 10..13 {
        for z in 7..10 {
            water(&mut s, x, 2, z, 1.0);
        }
    }
    s
}

/// Built walls and doors beside rock, and water against it, are untouched: with cap-grain on
/// the tops, every pixel whose surface is not a rock cell of the block (the wall, the door,
/// the water, the soil, the sky) is the same as today's, while most of the block's top pixels
/// change; with the strata on rock's sides too, at full strength, every pixel of the wall and
/// the door is still the same. (A built cell rides as rock's class, so a look that keys on the
/// material code alone would paint them.)
#[test]
fn built_walls_doors_and_water_beside_rock_are_untouched() {
    let size = (384u32, 256u32);
    let view = CoreCamera::orthographic([11.5, 3.5, 10.0], 20.0, 40.0, 12.0).view(size);
    let rock_cell = |c: (u32, u32, u32)| (10..13).contains(&c.0) && (2..=5).contains(&c.1) && (10..13).contains(&c.2);
    let built_cell = |c: (u32, u32, u32)| (7..10).contains(&c.0) || (13..16).contains(&c.0);
    let Some(mut rig) = rig() else { return };
    rig.load(&neighbours());
    for (what, base) in primaries() {
        let mut core = rig.core();
        let today = shot_at(&rig, &mut core, &view, base, size);
        let tops = CoreLook { rock: RockDraw::DEFAULT, ..base };
        let strata = CoreLook { rock: RockDraw { strata: RockStrata::Bands, amounts: RockAmounts { strata: 1.0, ..RockAmounts::DEFAULT }, ..RockDraw::DEFAULT }, ..base };
        for (name, look) in [("cap-grain", tops), ("cap-grain with bands", strata)] {
            let shot = shot_at(&rig, &mut core, &view, look, size);
            let (mut rock_tops, mut rock_tops_changed, mut built, mut water_px, mut other_changed, mut built_changed) = (0, 0, 0, 0, 0, 0);
            for p in 0..today.surface.len() {
                let (a, b) = (today.surface[p], shot.surface[p]);
                assert_eq!(a, b, "{what} {name}: the look moved geometry at pixel {p}");
                let solid = kind(a) == 1;
                let c = cell_of(a, W);
                let moved = step(&today.rgba, &shot.rgba, p) > 0;
                if solid && rock_cell(c) {
                    if face(a) == 1 && c.1 == 5 {
                        rock_tops += 1;
                        rock_tops_changed += usize::from(moved);
                    }
                    continue;
                }
                let is_built = solid && built_cell(c) && (2..=5).contains(&c.1) && (10..13).contains(&c.2);
                built += usize::from(is_built);
                built_changed += usize::from(is_built && moved);
                water_px += usize::from((10..13).contains(&c.0) && (7..10).contains(&c.2) && (1..=2).contains(&c.1));
                other_changed += usize::from(!is_built && moved);
            }
            eprintln!("{what} {name}: rock tops {rock_tops_changed}/{rock_tops}, built {built_changed}/{built}, water pixels {water_px}, other changed {other_changed}");
            assert!(rock_tops >= 200 && built >= 400 && water_px >= 100, "{what} {name}: fixture: rock tops, built cells and the pool in view");
            assert!(rock_tops_changed * 2 > rock_tops, "{what} {name}: fixture: the look shows on the rock's tops");
            assert_eq!(built_changed, 0, "{what} {name}: {built_changed} pixels of a built wall or door beside rock changed");
            if name == "cap-grain" {
                assert_eq!(other_changed, 0, "{what} {name}: {other_changed} pixels off the rock (water, soil, sky) changed");
            }
        }
    }
    rig.no_errors();
}

// --- the two primaries ------------------------------------------------------------------------------

/// The ray and the mesh primaries draw the same look: over a rock tower and a rock wall seen
/// near enough for the strata, with cap-grain (as configured by default) and fine bands, at
/// every pixel where both primaries meet the same cell, face and texel of rock, the look's
/// change from today's colour is the same on both within 2 sRGB steps a channel, but at under
/// 0.5% of those pixels (the sun ray's own float ties, as the mesh's other checks allow).
#[test]
fn the_ray_and_mesh_primaries_draw_the_same_rock_look() {
    let size = (384u32, 256u32);
    let mut s = Scene::empty().floor();
    for x in 4..30 {
        for z in 12..14 {
            for y in 2..=12 {
                s.solid(x, y, z, 2);
            }
        }
    }
    for x in 10..13 {
        for z in 6..9 {
            for y in 2..=8 {
                s.solid(x, y, z, 2);
            }
        }
    }
    let Some(mut rig) = rig() else { return };
    rig.load(&s);
    let view = CoreCamera::orthographic([14.0, 7.0, 10.0], 25.0, 35.0, 16.0).view(size);
    let look = RockDraw { strata: RockStrata::Bands, amounts: RockAmounts { strata: 1.0, ..RockAmounts::DEFAULT }, ..RockDraw::DEFAULT };
    let [(_, ray), (_, mesh)] = primaries();
    let mut core = rig.core();
    let ray_today = shot_at(&rig, &mut core, &view, ray, size);
    let ray_look = shot_at(&rig, &mut core, &view, CoreLook { rock: look, ..ray }, size);
    let mut core = rig.core();
    let mesh_today = shot_at(&rig, &mut core, &view, mesh, size);
    let mesh_look = shot_at(&rig, &mut core, &view, CoreLook { rock: look, ..mesh }, size);
    let (mut matched, mut tops, mut sides, mut off) = (0, 0, 0, 0);
    let mut examples = Vec::new();
    for p in 0..ray_today.surface.len() {
        let (a, b) = (ray_look.surface[p], mesh_look.surface[p]);
        if kind(a) != 1 || material(a) != 2 || a[0] != b[0] || a[1] & 0x7FF != b[1] & 0x7FF || kind(b) != 1 {
            continue;
        }
        matched += 1;
        let delta = |l: &Shot, t: &Shot, c: usize| i32::from(l.rgba[4 * p + c]) - i32::from(t.rgba[4 * p + c]);
        let changed = (0..3).any(|c| delta(&ray_look, &ray_today, c) != 0);
        if changed {
            if face(a) == 1 { tops += 1 } else { sides += 1 }
        }
        let worst = (0..3).map(|c| (delta(&ray_look, &ray_today, c) - delta(&mesh_look, &mesh_today, c)).abs()).max().unwrap();
        if worst > 2 {
            off += 1;
            if examples.len() < 6 {
                examples.push((p % size.0 as usize, p / size.0 as usize, face(a), worst));
            }
        }
    }
    eprintln!("{matched} rock pixels meet the same texel on both primaries; the look changed {tops} tops and {sides} sides; {off} differ in the look's change");
    assert!(matched >= 5000 && tops >= 500 && sides >= 500, "fixture: rock tops and sides changed by the look in view ({matched} matched, {tops} tops, {sides} sides)");
    assert!(off * 200 <= matched, "{off} of {matched} rock pixels change differently under the look on the ray and the mesh (x, y, face, steps), e.g. {examples:?}");
    rig.no_errors();
}

// --- strata across the wrap ---------------------------------------------------------------------

/// A map of `width` x 24 x `depth` (a torus if `torus`), floor at y 0..2, and a rock wall 20
/// voxels tall (y 2..=21) and two thick, all the way round the lap of `axis` (0: along x at
/// z 10..12; 2: along z at x 10..12).
fn round_wall(width: u32, depth: u32, axis: usize) -> (VoxelParams, Scene) {
    let h = H;
    let p = VoxelParams { width, depth, raster_w: width * 4, ..params() };
    let n = (width * h * depth) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    let mut put = |x: u32, y: u32, z: u32, m: u8| {
        let i = VoxelStaging::index(width, h, x, y, z);
        s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
        s.sky[i] = 0;
    };
    for z in 0..depth {
        for x in 0..width {
            put(x, 0, z, 1);
            put(x, 1, z, 3);
            let wall = if axis == 0 { (10..12).contains(&z) } else { (10..12).contains(&x) };
            if wall {
                for y in 2..=21 {
                    put(x, y, z, 2);
                }
            }
        }
    }
    (p, s)
}

/// Seen face-on at 16 pixels a voxel (a texel 4 pixels, far above the strata's fade), centred
/// on the wrap line of `axis`, today's look with and without fine bands at full strength: each
/// rock side texel's mean luminance ratio (with / without), on a grid along the lap (`u`, in
/// texels) and up the wall (`v`). Returns, for each cell boundary in view, the mean over the
/// rows both of its columns show of how much that ratio jumps across it, keyed by the
/// boundary's cell (0: the wrap line); and the mean strength of the bands (|ratio - 1|).
fn jumps(rig: &mut Rig, scene: &Scene, base: CoreLook, axis: usize) -> (std::collections::BTreeMap<u32, f64>, f64) {
    use std::collections::{BTreeMap, HashMap};
    const PX: u32 = 16;
    let size = (40 * PX, 20 * PX);
    let p = rig.r.params();
    let lap = if axis == 0 { p.width } else { p.depth };
    let s = p.s;
    rig.load(scene);
    let (focus, yaw, want_face) = if axis == 0 { ([0.0, 11.5, 10.0], 0.0, 0) } else { ([10.0, 11.5, 0.0], 90.0, 3) };
    let view = CoreCamera::orthographic(focus, yaw, 20.0, size.1 as f32 / PX as f32).view(size);
    let mut core = rig.core();
    let without = shot_at(rig, &mut core, &view, base, size);
    let bands = RockDraw { look: RockLook::Today, strata: RockStrata::Bands, amounts: RockAmounts { strata: 1.0, ..RockAmounts::DEFAULT } };
    let with = shot_at(rig, &mut core, &view, CoreLook { rock: bands, ..base }, size);
    let mut grid: HashMap<(u32, u32), (f64, u32)> = HashMap::new();
    for q in 0..without.surface.len() {
        let k = without.surface[q];
        if kind(k) != 1 || material(k) != 2 || face(k) != want_face || with.surface[q] != k {
            continue;
        }
        let (x, y, z) = (k[0] & 0xFFF, (k[0] >> 12) & 0x1FF, k[0] >> 21);
        let (du, dv) = texel(k);
        let u = if axis == 0 { (x % lap) * s + du } else { (z % lap) * s + (s - 1 - du) };
        let v = y * s + (s - 1 - dv);
        let (a, b) = (luma(&with.rgba, q), luma(&without.rgba, q));
        if b < 1e-4 {
            continue;
        }
        let e = grid.entry((u, v)).or_insert((0.0, 0));
        e.0 += a / b;
        e.1 += 1;
    }
    let ratio: HashMap<(u32, u32), f64> = grid.into_iter().map(|(k, (sum, n))| (k, sum / f64::from(n))).collect();
    let strength = ratio.values().map(|r| (r - 1.0).abs()).sum::<f64>() / ratio.len().max(1) as f64;
    let mut out = BTreeMap::new();
    for cell in 0..lap {
        let (left, right) = ((cell * s + lap * s - 1) % (lap * s), cell * s);
        let rows: Vec<f64> = (0..H * s)
            .filter_map(|v| Some((ratio.get(&(left, v))? - ratio.get(&(right, v))?).abs()))
            .collect();
        if rows.len() >= 40 {
            out.insert(cell, rows.iter().sum::<f64>() / rows.len() as f64);
        }
    }
    (out, strength)
}

/// The fine strata have no seam where a looping map wraps: with bands at full strength on a
/// wall all the way round the lap, the bands' jump across the wrap line is no more than twice
/// the largest jump across any other cell boundary in view (plus half a percent for 8-bit
/// rounding). On rings 40, 96 and 100 wide (not multiples of 64) and 128 (one), along x; and
/// on a 100 x 96 torus along x and along z. Both primaries. A lattice that does not close up
/// round the lap puts the bands' heights out of step at the wrap, a jump many times the
/// others'.
#[test]
fn fine_strata_have_no_seam_where_the_map_wraps() {
    let cases: [(&str, u32, u32, bool, usize); 6] = [
        ("ring 40", 40, D, false, 0),
        ("ring 96", 96, D, false, 0),
        ("ring 100", 100, D, false, 0),
        ("ring 128", 128, D, false, 0),
        ("torus 100 x 96, along x", 100, 96, true, 0),
        ("torus 100 x 96, along z", 100, 96, true, 2),
    ];
    let mut failures = Vec::new();
    for (what, width, depth, torus, axis) in cases {
        let (p, scene) = round_wall(width, depth, axis);
        let Some(mut rig) = rig_with_params(VoxelParams { wrap_z: torus, ..p }) else { return };
        for (primary, base) in primaries() {
            let (jumps, strength) = jumps(&mut rig, &scene, base, axis);
            let wrap = jumps.get(&0).copied();
            let others: Vec<f64> = jumps.iter().filter(|(k, _)| **k != 0).map(|(_, j)| *j).collect();
            let max = others.iter().copied().fold(0.0, f64::max);
            let mean = others.iter().sum::<f64>() / others.len().max(1) as f64;
            eprintln!("{what} {primary}: bands {strength:.3}, wrap jump {wrap:?}, others mean {mean:.4} max {max:.4} over {}", others.len());
            assert!(strength > 0.03, "{what} {primary}: fixture: the bands show ({strength:.3})");
            assert!(others.len() >= 20, "{what} {primary}: fixture: {} cell boundaries in view", others.len());
            let wrap = wrap.unwrap_or_else(|| panic!("{what} {primary}: fixture: the wrap line is not in view"));
            if wrap > 2.0 * max + 0.005 {
                failures.push(format!("{what} {primary}: the bands jump {wrap:.4} across the wrap line, against at most {max:.4} (mean {mean:.4}) across the other cell boundaries"));
            }
        }
        rig.no_errors();
    }
    assert!(failures.is_empty(), "seams at the wrap:\n{}", failures.join("\n"));
}
