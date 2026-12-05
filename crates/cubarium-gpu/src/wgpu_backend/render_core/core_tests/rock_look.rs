//! ROCK-LOOK: the rock look options change rock and nothing else. Expectations from the
//! setting's meaning (`render_core/rock_look.rs`), never from recorded pictures: today's look
//! draws the picture it drew before any look was set (and again after one was); a sky-facing
//! look changes rock tops, leaves rock's sides, the soil and the plants pixel for pixel; strata
//! reaches rock's sides too. ROCK-BLEND: cap-grain with no cap, grain or flecks is today's
//! picture; a stronger cap lightens the tops; the fine strata touch rock's sides only, and
//! vanish where a face texel is under a pixel. Pictures 96 x 64 (the strata's 384 x 256);
//! skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use super::super::Primary;
use super::super::rock_look::{RockAmounts, RockDraw, RockLook, RockStrata};

/// The floor (bedrock, then soil at y 1); a rock tower 3 x 3 over x 10..13, z 11..14, y 2..=13
/// (four strata beds tall); a soil block beside it over x 18..21, y 2..=5; a stamped trunk
/// column at x 26, z 12, y 2..=7.
fn scene() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 10..13 {
        for z in 11..14 {
            for y in 2..=13 {
                s.solid(x, y, z, 2);
            }
        }
    }
    for x in 18..21 {
        for z in 11..14 {
            for y in 2..=5 {
                s.solid(x, y, z, 3);
            }
        }
    }
    for y in 2..=7 {
        s.part(26, y, 12, PART_TRUNK);
    }
    s
}

/// Pixel classes by the surface output: rock tops, rock's other faces, soil faces, plants.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Class { RockTop, RockSide, Soil, Plant, Other }

fn class(s: [u32; 4]) -> Class {
    match (kind(s), material(s), face(s)) {
        (1, 2, 1) => Class::RockTop,
        (1, 2, _) => Class::RockSide,
        (1, 3, _) => Class::Soil,
        (2, _, _) => Class::Plant,
        _ => Class::Other,
    }
}

/// Over the pixels of `class` in `a` (with the same class in `b`): how many, and how many
/// differ in any channel.
fn changed(a: &Shot, b: &Shot, which: Class) -> (usize, usize) {
    let (mut n, mut diff) = (0, 0);
    for (p, (sa, sb)) in a.surface.iter().zip(&b.surface).enumerate() {
        if class(*sa) != which || class(*sb) != which {
            continue;
        }
        n += 1;
        if a.rgba[4 * p..4 * p + 3] != b.rgba[4 * p..4 * p + 3] {
            diff += 1;
        }
    }
    (n, diff)
}

/// Both primaries, drawing today's rock (the tests' baseline, named: the default is cap-grain).
fn looks() -> Vec<(&'static str, CoreLook)> {
    let today = CoreLook { rock: RockDraw::TODAY, ..plain() };
    vec![
        ("ray", today),
        ("mesh", CoreLook { primary: Primary::Mesh { samples: 1 }, ..today }),
    ]
}

fn draw(base: CoreLook, look: RockLook, strata: RockStrata, amounts: RockAmounts) -> CoreLook {
    CoreLook { rock: RockDraw { look, strata, amounts }, ..base }
}

fn view() -> CoreView {
    // The game's 45-degree pitch, from the front-left, so rock's tops and two sides show.
    CoreCamera::orthographic([16.0, 6.0, 12.5], 20.0, 45.0, 30.0).view(PIC)
}

/// The default is Wrysk's cap-grain, and today's look draws the same picture before and after
/// another look was drawn: switching back resets the scene words.
#[test]
fn cap_grain_is_the_default_and_today_draws_the_same_picture_after_another_look() {
    assert_eq!(CoreLook::default().rock.look, RockLook::CapGrain);
    assert_eq!(CoreLook::default().rock.strata, RockStrata::None);
    let Some(mut rig) = rig() else { return };
    rig.load(&scene());
    for (what, base) in looks() {
        let mut core = rig.core();
        let before = rig.shot(&mut core, &view(), base);
        let lifted = rig.shot(&mut core, &view(), CoreLook { rock: RockDraw::look(RockLook::LiftMore), ..base });
        let after = rig.shot(&mut core, &view(), base);
        let (n, d) = changed(&before, &lifted, Class::RockTop);
        assert!(n >= 20 && d > 0, "{what}: fixture: the look shows on {n} rock-top pixels ({d} changed)");
        assert_eq!(before.rgba, after.rgba, "{what}: today's look after another is not today's picture");
    }
    rig.no_errors();
}

/// Every sky-facing look changes rock's tops and leaves rock's sides, the soil and the plant
/// alone, pixel for pixel; strata also reaches rock's sides and still leaves soil and plant.
#[test]
fn a_look_changes_rock_and_leaves_soil_and_plants_alone() {
    let Some(mut rig) = rig() else { return };
    rig.load(&scene());
    for (what, base) in looks() {
        let mut core = rig.core();
        let today = rig.shot(&mut core, &view(), base);
        for rock in RockLook::ALL.into_iter().skip(1) {
            let shot = rig.shot(&mut core, &view(), CoreLook { rock: RockDraw::look(rock), ..base });
            let at = format!("{what} {rock:?}");
            let (tops, tops_changed) = changed(&today, &shot, Class::RockTop);
            let (sides, sides_changed) = changed(&today, &shot, Class::RockSide);
            let (soil, soil_changed) = changed(&today, &shot, Class::Soil);
            let (plant, plant_changed) = changed(&today, &shot, Class::Plant);
            eprintln!("{at}: tops {tops_changed}/{tops}, sides {sides_changed}/{sides}, soil {soil_changed}/{soil}, plant {plant_changed}/{plant}");
            assert!(tops >= 20 && sides >= 20 && soil >= 20 && plant >= 5, "{at}: fixture: every class in view");
            assert!(tops_changed * 2 > tops, "{at}: most rock-top pixels should change");
            assert_eq!(soil_changed, 0, "{at}: soil changed");
            assert_eq!(plant_changed, 0, "{at}: the plant changed");
            if rock == RockLook::Strata {
                assert!(sides_changed > 0, "{at}: strata should band rock's sides");
            } else {
                assert_eq!(sides_changed, 0, "{at}: a sky-facing look changed rock's sides");
            }
        }
    }
    rig.no_errors();
}

/// Cap-grain's amounts are what make it: with no cap, no grain and no flecks it draws today's
/// picture exactly; with a stronger cap its rock tops move further from rock's own colour
/// toward the cap (the fixture's rock is lighter than the game's, so here they darken), and
/// the rest of the picture does not move.
#[test]
fn cap_grain_follows_its_amounts() {
    let Some(mut rig) = rig() else { return };
    rig.load(&scene());
    let none = RockAmounts { cap: 0.0, grain: 0.0, flecks: 0.0, strata: 0.5 };
    let luma = |s: &Shot| {
        let (mut sum, mut n) = (0.0, 0);
        for (p, k) in s.surface.iter().enumerate() {
            if class(*k) == Class::RockTop {
                let c = &s.rgba[4 * p..4 * p + 3];
                sum += 0.2126 * f64::from(c[0]) + 0.7152 * f64::from(c[1]) + 0.0722 * f64::from(c[2]);
                n += 1;
            }
        }
        sum / f64::from(n.max(1))
    };
    for (what, base) in looks() {
        let mut core = rig.core();
        let today = rig.shot(&mut core, &view(), base);
        let zero = rig.shot(&mut core, &view(), draw(base, RockLook::CapGrain, RockStrata::None, none));
        assert_eq!(today.rgba, zero.rgba, "{what}: cap-grain with no amounts is not today's picture");
        let mut lumas = Vec::new();
        for cap in [0.2, 0.6] {
            let amounts = RockAmounts { cap, ..RockAmounts::DEFAULT };
            let shot = rig.shot(&mut core, &view(), draw(base, RockLook::CapGrain, RockStrata::None, amounts));
            let (soil, soil_changed) = changed(&today, &shot, Class::Soil);
            let (sides, sides_changed) = changed(&today, &shot, Class::RockSide);
            assert!(soil >= 20 && sides >= 20, "{what}: fixture");
            assert_eq!((soil_changed, sides_changed), (0, 0), "{what} cap {cap}: only rock tops change");
            lumas.push(luma(&shot));
        }
        let t = luma(&today);
        assert!((lumas[1] - t).abs() > (lumas[0] - t).abs() && (lumas[0] - t).abs() > 1.0,
            "{what}: tops' mean luma by cap 0, 0.2, 0.6: {t} {lumas:?}");
    }
    rig.no_errors();
}

/// A rock wall, 32 voxels long and 21 tall, on the floor, with a soil block in front of it.
fn wall() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 4..36 {
        for z in 10..12 {
            for y in 2..=22 {
                s.solid(x, y, z, 2);
            }
        }
    }
    for x in 14..18 {
        for z in 4..7 {
            for y in 2..=4 {
                s.solid(x, y, z, 3);
            }
        }
    }
    s
}

/// Each fine strata option, over cap-grain, marks rock's sides where a face texel spans
/// a few pixels, and leaves rock's tops, the soil and everything else alone; where a texel
/// is under a pixel (the far view), it draws nothing at all.
#[test]
fn fine_strata_touch_rock_sides_only_and_vanish_far_away() {
    let Some(mut rig) = rig() else { return };
    rig.load(&wall());
    // Near: 20 voxels tall in 256 rows, 12.8 pixels a voxel, a texel (S = 4) 3.2 pixels,
    // 2.3 as a side is seen at 45 degrees: the strata at full strength.
    let near = CoreCamera::orthographic([20.0, 12.0, 10.0], 20.0, 45.0, 20.0).view((384, 256));
    // Far: 30 voxels tall in 64 rows, a texel half a pixel: none.
    let far = CoreCamera::orthographic([20.0, 12.0, 10.0], 20.0, 45.0, 30.0).view(PIC);
    let near_shot = |core: &mut RenderCore, look: CoreLook| {
        let (rgba, _) = core.render(&rig.gpu, &rig.r, &near, look, (384, 256)).expect("core frame");
        let surface = core.read_surface(&rig.gpu).expect("surface");
        Shot { rgba, surface }
    };
    for (what, base) in looks() {
        let mut core = rig.core();
        let plain = draw(base, RockLook::CapGrain, RockStrata::None, RockAmounts::DEFAULT);
        let without = near_shot(&mut core, plain);
        let far_without = rig.shot(&mut core, &far, plain);
        for strata in RockStrata::ALL.into_iter().skip(1) {
            let look = draw(base, RockLook::CapGrain, strata, RockAmounts::DEFAULT);
            let with = near_shot(&mut core, look);
            let at = format!("{what} {strata:?}");
            let (tops, tops_changed) = changed(&without, &with, Class::RockTop);
            let (sides, sides_changed) = changed(&without, &with, Class::RockSide);
            let (soil, soil_changed) = changed(&without, &with, Class::Soil);
            eprintln!("{at}: sides {sides_changed}/{sides}, tops {tops_changed}/{tops}, soil {soil_changed}/{soil}");
            assert!(tops >= 100 && sides >= 1000 && soil >= 100, "{at}: fixture: every class in view");
            assert!(sides_changed * 100 >= sides, "{at}: the strata should mark rock's sides ({sides_changed} of {sides})");
            assert!(sides_changed < sides, "{at}: strata are lines and beds, not a new colour for every side");
            assert_eq!((tops_changed, soil_changed), (0, 0), "{at}: strata stay on rock's sides");
            let others = without.surface.iter().zip(&with.surface).enumerate()
                .filter(|(_, (a, b))| class(**a) == Class::Other && class(**b) == Class::Other)
                .filter(|(p, _)| without.rgba[4 * p..4 * p + 3] != with.rgba[4 * p..4 * p + 3])
                .count();
            assert_eq!(others, 0, "{at}: the floor and the sky stay as they were");
            let far_with = rig.shot(&mut core, &far, look);
            assert_eq!(far_without.rgba, far_with.rgba, "{at}: strata below a pixel should draw nothing");
        }
    }
    rig.no_errors();
}

/// The world wraps in x, so one picture wide enough shows a cell twice, a lap (W voxels)
/// apart. The rock look is a function of a cell's wrapped world coordinates and face only, so
/// where the two copies' pixels show the same face texel of the same wrapped cell, they draw
/// the same grain, flecks and fine strata. Orthographic, yaw 0 (screen right is world +x) at
/// 13 pixels a voxel: the copy is exactly `13 W` columns over, both at the same distance (so
/// the strata's fade is the same), and the camera sits half a pixel off the voxel grid so no
/// pixel centre lies on a voxel's edge. Pairs whose two pixels hit different texels (float
/// ties of where a ray lands, at most a few in a hundred) are sampling, not look, and are
/// counted apart. A look keyed on unwrapped (lap-relative) or camera-relative cells gives the
/// two copies different grain on most matched pairs; at most 1% may differ past 2 sRGB steps.
/// Both primaries are measured before either is judged. `CUBARIUM_COPY_DIFF_DIR` (optional)
/// writes each primary's pairs as a picture there: grey the same, red differing, blue unmatched.
#[test]
fn a_cell_and_its_copy_a_lap_away_draw_the_same_rock() {
    const PX: u32 = 13;
    let size = (600u32, 256u32);
    let lap = (W * PX) as usize;
    assert!((size.0 as usize) > lap + 3 * PX as usize, "fixture: the picture spans a lap and a tower");
    let mut s = Scene::empty().floor();
    for x in 2..5 {
        for z in 11..14 {
            for y in 2..=13 {
                s.solid(x, y, z, 2);
            }
        }
    }
    let Some(mut rig) = rig() else { return };
    rig.load(&s);
    // Screen x 0.4 .. 46.6: the tower at x 2..5 and its copy at 42..45 both in view. At 23.5
    // the 600 pixel centres fall at x = (c + 6) / 13, on every voxel edge 13 columns apart;
    // half a pixel over they fall between.
    let centre = [23.5 + 0.5 / PX as f32, 8.0, 12.5];
    let view = CoreCamera::orthographic(centre, 0.0, 45.0, size.1 as f32 / PX as f32).view(size);
    let shot = |core: &mut RenderCore, look: CoreLook| {
        let (rgba, _) = core.render(&rig.gpu, &rig.r, &view, look, size).expect("core frame");
        Shot { rgba, surface: core.read_surface(&rig.gpu).expect("surface") }
    };
    let rock = |s: [u32; 4]| kind(s) == 1 && material(s) == 2;
    // The same wrapped cell (x | y << 12 | z << 21), face and texel.
    let wrapped = |s: [u32; 4]| ((s[0] & 0xfff) % W, s[0] >> 12, s[1]);
    let dump = std::env::var_os("CUBARIUM_COPY_DIFF_DIR").map(std::path::PathBuf::from);
    let mut verdicts = Vec::new();
    for (what, base) in looks() {
        let mut core = rig.core();
        let today = shot(&mut core, base);
        let look = draw(base, RockLook::CapGrain, RockStrata::Bands, RockAmounts::DEFAULT);
        let new = shot(&mut core, look);
        let (mut pairs, mut matched, mut off, mut lifted) = (0, 0, 0, 0);
        let (mut off_tops, mut off_sides) = (0, 0);
        let mut picture = vec![0u8; 3 * size.0 as usize * size.1 as usize];
        for row in 0..size.1 as usize {
            for col in 0..size.0 as usize - lap {
                let (p, q) = (row * size.0 as usize + col, row * size.0 as usize + col + lap);
                let (sp, sq) = (new.surface[p], new.surface[q]);
                if !rock(sp) || !rock(sq) {
                    continue;
                }
                pairs += 1;
                lifted += usize::from(step(&new.rgba, &today.rgba, p) > 2);
                let mark = if wrapped(sp) != wrapped(sq) {
                    [40, 60, 255]
                } else {
                    matched += 1;
                    if diff(&new.rgba, p, &new.rgba, q) > 2 {
                        off += 1;
                        if face(sp) == 1 { off_tops += 1 } else { off_sides += 1 }
                        [255, 40, 40]
                    } else {
                        [110, 110, 110]
                    }
                };
                picture[3 * p..3 * p + 3].copy_from_slice(&mark);
                picture[3 * q..3 * q + 3].copy_from_slice(&mark);
            }
        }
        eprintln!("{what}: {pairs} rock pixel pairs a lap apart, {matched} on the same texel, {off} of those differ \
                   ({off_tops} on tops, {off_sides} on sides), {lifted} differ from today's");
        if let Some(dir) = &dump {
            std::fs::create_dir_all(dir).expect("diff dir");
            let mut ppm = format!("P6 {} {} 255\n", size.0, size.1).into_bytes();
            ppm.extend_from_slice(&picture);
            std::fs::write(dir.join(format!("{what}-copy-diff.ppm")), ppm).expect("diff picture");
        }
        verdicts.push((what, pairs, matched, off, lifted));
    }
    for (what, pairs, matched, off, lifted) in verdicts {
        assert!(pairs >= 1000, "{what}: fixture: both copies of the tower in view ({pairs} pairs)");
        assert!(matched * 10 >= pairs * 9, "{what}: the two copies should hit the same texels ({matched} of {pairs})");
        assert!(lifted * 2 > pairs, "{what}: fixture: cap-grain with bands shows on the tower ({lifted} of {pairs})");
        assert!(off * 100 <= matched, "{what}: {off} of {matched} rock pixels differ from their copy a lap away");
    }
    rig.no_errors();
}
