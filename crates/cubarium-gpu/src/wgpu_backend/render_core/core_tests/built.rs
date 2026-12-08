//! MAT-BUILT-TESTS (independent pass on MAT-BUILT, colony P1): **a built wall and a built
//! door draw with their own look rows, never as plain rock**, at near zoom in the render
//! core (`design/colony-p1-plan-2026-10-21.md` §2.6.5: interim looks, named as interim). The
//! looks are not decided (plan §8 Q3), so nothing here pins a pattern or a colour: the test
//! gives the wall and the door explicit, extreme base colours (a blue wall, a green door) and
//! checks that the pixels on their faces lean to those colours where rock's pixels under the
//! same light do not. A built cell rides as rock's texel class (material 2) in the surface
//! output, which the far zoom's class colours borrow.
//!
//! A child of `core_tests`, sharing its scene and readbacks. Pictures 96 × 64; skips without
//! an adapter, as every GPU test here does.
#![forbid(unsafe_code)]

use super::*;
use crate::voxel::{BuiltLook, PART_NONE};

/// [`params`] with blue walls (all three materials) and a green door on its first pattern.
fn built_params() -> VoxelParams {
    VoxelParams {
        built: BuiltLook { walls: [[0.04, 0.04, 0.9]; 3], door: [0.04, 0.9, 0.04], door_look: 0, pile: [0.9, 0.04, 0.04], liner: [0.9, 0.9, 0.04] },
        ..params()
    }
}

fn built_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = built_params();
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// A 3 × 4 × 3 block at `x0..x0 + 3`, `y = 2..=5`, `z = 11..=13` of `material` (`Material as
/// u8`: 2 rock, 4 wall, 5 door), packed as the presenter packs a terrain cell.
fn block(scene: &mut Scene, x0: u32, material: u8) {
    for x in x0..x0 + 3 {
        for y in 2..=5 {
            for z in 11..=13 {
                scene.cells[idx(x, y, z)] = VoxelTexel::pack_built(material, PART_NONE, 0, 0.0, true, 0.0, 0);
                scene.sky[idx(x, y, z)] = 0;
            }
        }
    }
}

/// The mean colour (0-255 per channel) of the pixels whose surface is a terrain face of a
/// cell with `x` in `xs`, and the materials those pixels' surface output names.
fn mean_over(shot: &Shot, xs: std::ops::Range<u32>) -> ([f64; 3], usize, std::collections::BTreeSet<u32>) {
    let mut sum = [0.0; 3];
    let mut n = 0;
    let mut mats = std::collections::BTreeSet::new();
    for (p, s) in shot.surface.iter().enumerate() {
        if kind(*s) != 1 {
            continue;
        }
        // The surface's cell word (`cell`): x in bits 0..12, y from bit 12.
        let (x, y) = (s[0] & 0xFFF, (s[0] >> 12) & 0x1FF);
        if !xs.contains(&x) || !(2..=5).contains(&y) {
            continue;
        }
        for k in 0..3 {
            sum[k] += f64::from(shot.rgba[4 * p + k]);
        }
        n += 1;
        mats.insert(material(*s));
    }
    (sum.map(|v| v / n.max(1) as f64), n, mats)
}

/// Three blocks side by side — rock, wall, door — seen from above and from the front at near
/// zoom: on the wall's faces blue leads red by far more than on rock's, on the door's green
/// does, and every built pixel is a terrain face of rock's texel class. Catches: a built cell
/// drawn as plain rock (its kind lost in packing, or the shader's built branch skipped), the
/// wall and door rows swapped, and a built cell decoded as another material (air, bedrock or
/// soil: the texel's two material bits overflowed).
#[test]
fn a_wall_and_a_door_draw_their_own_look_rows_not_rock() {
    let Some(mut rig) = built_rig() else { return };
    let mut scene = Scene::empty().floor();
    block(&mut scene, 10, 2);
    block(&mut scene, 18, 4);
    block(&mut scene, 26, 5);
    rig.load(&scene);
    let mut core = rig.core();
    let views = [
        ("from above", CoreCamera::orthographic([19.5, 6.0, 12.5], 0.0, 90.0, 22.0).view(PIC)),
        ("from the front", CoreCamera::orthographic([19.5, 4.0, 12.5], 0.0, 12.0, 22.0).view(PIC)),
    ];
    for (what, view) in views {
        let shot = rig.shot(&mut core, &view, plain());
        let (rock, n_rock, rock_mats) = mean_over(&shot, 10..13);
        let (wall, n_wall, wall_mats) = mean_over(&shot, 18..21);
        let (door, n_door, door_mats) = mean_over(&shot, 26..29);
        let at = format!("{what}: rock {rock:?} ({n_rock} px), wall {wall:?} ({n_wall} px), door {door:?} ({n_door} px)");
        eprintln!("{at}");
        assert!(n_rock >= 20 && n_wall >= 20 && n_door >= 20, "fixture: each block fills some pixels; {at}");
        assert_eq!(rock_mats, [2].into(), "{at}: rock's class");
        assert_eq!(wall_mats, [2].into(), "{at}: a wall rides as rock's texel class");
        assert_eq!(door_mats, [2].into(), "{at}: a door rides as rock's texel class");
        let blue_lead = |c: [f64; 3]| c[2] - c[0];
        let green_lead = |c: [f64; 3]| c[1] - c[0].max(c[2]);
        assert!(blue_lead(wall) > blue_lead(rock) + 40.0, "{at}: the wall does not wear its own (blue) row");
        assert!(green_lead(door) > green_lead(rock) + 40.0, "{at}: the door does not wear its own (green) row");
        assert!(green_lead(wall) < green_lead(door) - 40.0 && blue_lead(door) < blue_lead(wall) - 40.0, "{at}: the wall and door rows are crossed");
    }
    rig.no_errors();
}

/// DIRT-PILE: **a covered dirt pile's cell wears its own cover row, never rock's or a wall's**.
/// Given an extreme (red) cover colour, the pile block's faces lean red where rock's and the
/// (blue) wall's do not, and it rides as rock's texel class like every built cell. Catches the
/// pile's kind lost in packing (material 8 overflowing the texel's two material bits) and the
/// shader's `builtOf` range or `wallRow` missing it.
#[test]
fn a_dirt_pile_draws_its_own_cover_row() {
    let Some(mut rig) = built_rig() else { return };
    let mut scene = Scene::empty().floor();
    block(&mut scene, 10, 2);
    block(&mut scene, 18, 4);
    block(&mut scene, 26, 8);
    rig.load(&scene);
    let mut core = rig.core();
    let view = CoreCamera::orthographic([19.5, 6.0, 12.5], 0.0, 90.0, 22.0).view(PIC);
    let shot = rig.shot(&mut core, &view, plain());
    let (rock, n_rock, _) = mean_over(&shot, 10..13);
    let (wall, n_wall, _) = mean_over(&shot, 18..21);
    let (pile, n_pile, pile_mats) = mean_over(&shot, 26..29);
    let at = format!("rock {rock:?} ({n_rock} px), wall {wall:?} ({n_wall} px), pile {pile:?} ({n_pile} px)");
    assert!(n_rock >= 20 && n_wall >= 20 && n_pile >= 20, "fixture: each block fills some pixels; {at}");
    assert_eq!(pile_mats, [2].into(), "{at}: a pile cell rides as rock's texel class");
    let red_lead = |c: [f64; 3]| c[0] - c[1].max(c[2]);
    assert!(red_lead(pile) > red_lead(rock) + 40.0 && red_lead(pile) > red_lead(wall) + 40.0, "{at}: the pile does not wear its own (red) cover row");
    rig.no_errors();
}
