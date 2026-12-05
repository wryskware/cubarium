//! ROCK-LOOK: the rock look options change rock and nothing else. Expectations from the
//! setting's meaning (`render_core/rock_look.rs`), never from recorded pictures: today's look
//! draws the picture it drew before any look was set (and again after one was); a sky-facing
//! look changes rock tops, leaves rock's sides, the soil and the plants pixel for pixel; strata
//! reaches rock's sides too. Pictures 96 x 64; skips without an adapter.
#![forbid(unsafe_code)]

use super::*;
use super::super::Primary;
use super::super::rock_look::RockLook;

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

fn looks() -> Vec<(&'static str, CoreLook)> {
    vec![
        ("ray", plain()),
        ("mesh", CoreLook { primary: Primary::Mesh { samples: 1 }, ..plain() }),
    ]
}

fn view() -> CoreView {
    // The game's 45-degree pitch, from the front-left, so rock's tops and two sides show.
    CoreCamera::orthographic([16.0, 6.0, 12.5], 20.0, 45.0, 30.0).view(PIC)
}

/// The default is today's look, and today's look draws the same picture before and after
/// another look was drawn: switching back resets the scene words.
#[test]
fn todays_look_is_the_default_and_draws_the_same_picture_after_another_look() {
    assert_eq!(CoreLook::default().rock, RockLook::Today);
    let Some(mut rig) = rig() else { return };
    rig.load(&scene());
    for (what, base) in looks() {
        let mut core = rig.core();
        let before = rig.shot(&mut core, &view(), base);
        let lifted = rig.shot(&mut core, &view(), CoreLook { rock: RockLook::LiftMore, ..base });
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
            let shot = rig.shot(&mut core, &view(), CoreLook { rock, ..base });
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
