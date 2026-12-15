//! COVER-DRAPE: which risers are draped (the soil rule, the switch, the kept verdicts) and
//! where the drape's cells fall, on hand-laid ground. Mechanism only, never the look's numbers.
use super::*;
use crate::voxel::cover_feed::{BrickCache, CoverFaces, build, colours, solid_mask};
use crate::voxel::cover_looks::{Cell, FaceIn};
use cubarium_voxel::{Command, Config, World};
use cubarium_voxel_flora::{FloraConfig, Species};

/// A `w × 20 × 8` world (`z` closed) whose column `x` is solid up to `2 + rise(x)`.
fn ground(w: u32, rise: impl Fn(u32) -> u32) -> World {
    let mut world = World::empty(Config { width: w, height: 20, depth: 8, ..Config::default() });
    for z in 0..8 {
        for x in 0..w {
            for y in 0..=2 + rise(x) {
                world.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// A gentle stair: one-voxel risers every three columns, rising toward `-x` (the tread at
/// each `x` divisible by 3 drops one voxel on its `+x` side).
fn stair(x: u32) -> u32 {
    (30 - x.min(30)) / 3
}

/// A full springturf face on the top of every column `x` in `xs` at `z` 3.
fn faces(world: &World, xs: impl Iterator<Item = u32>, rise: impl Fn(u32) -> u32) -> Vec<CoverFace> {
    let config = FloraConfig::default();
    let view = world.view();
    xs.map(|x| {
        let site = Site { x, y: 2 + rise(x), z: 3 };
        let face = FaceIn { site, species: Species::Springturf, cover: 1.0, fill: 1.0, size: 1.0, cured: false,
            moisture: 1.0, defence: 0.0, stripped: false, parcel: 0.0, colours: colours(&config, Species::Springturf) };
        CoverFace { face, solid: solid_mask(&view, site) }
    }).collect()
}

#[test]
fn a_gentle_stair_drapes_each_tread_over_its_riser_and_nothing_else() {
    let world = ground(40, stair);
    let mut fs = faces(&world, 3..28, stair);
    let mut r = DrapeReader::new(CoverDrape::Hang);
    r.mark(&world.view(), &mut fs);
    for f in &fs {
        let x = f.face.site.x;
        let expect = if x % 3 == 0 { 1 } else { 0 };
        assert_eq!(f.drape_sides(), expect, "tread at x {x}");
        assert_eq!(f.drape_way(), if expect != 0 { CoverDrape::Hang } else { CoverDrape::Off });
        assert_eq!(f.solid & ((1 << SHIFT) - 1), solid_mask(&world.view(), f.face.site), "the mask is untouched");
    }
    assert!(r.last.draped >= 7, "{:?}", r.last);
}

#[test]
fn a_wall_is_not_draped_and_the_fold_is_marked_as_such() {
    // A tread whose `+x` side drops nine voxels: a wall, where soil cannot hold.
    let rise = |x: u32| if x < 10 { 9 } else { 0 };
    let world = ground(24, rise);
    let mut fs = faces(&world, 6..10, rise);
    DrapeReader::new(CoverDrape::Fold).mark(&world.view(), &mut fs);
    assert!(fs.iter().all(|f| f.drape_sides() == 0), "a wall's top drapes nothing");
    let world = ground(40, stair);
    let mut fs = faces(&world, 3..28, stair);
    DrapeReader::new(CoverDrape::Fold).mark(&world.view(), &mut fs);
    assert!(fs.iter().any(|f| f.drape_sides() != 0));
    assert!(fs.iter().filter(|f| f.drape_sides() != 0).all(|f| f.drape_way() == CoverDrape::Fold));
}

#[test]
fn off_marks_nothing_and_reads_no_slope() {
    let world = ground(40, stair);
    let mut fs = faces(&world, 3..28, stair);
    let before = fs.clone();
    let mut r = DrapeReader::new(CoverDrape::Off);
    r.mark(&world.view(), &mut fs);
    assert_eq!(fs, before);
    assert_eq!(r.last, MarkCounts::default());
}

#[test]
fn verdicts_are_kept_until_the_terrain_moves_near_them() {
    let mut world = ground(40, stair);
    let mut r = DrapeReader::new(CoverDrape::Hang);
    let mut fs = faces(&world, 3..28, stair);
    r.mark(&world.view(), &mut fs);
    assert!(r.last.read > 0 && r.last.read == r.last.candidates);
    let mut again = faces(&world, 3..28, stair);
    r.mark(&world.view(), &mut again);
    assert_eq!(r.last.read, 0, "nothing moved: every verdict kept");
    assert_eq!(again, fs);
    // Fill the air in front of the riser below the tread at x 24: that riser goes.
    let x = 24;
    world.apply(Command::SetMaterial { x: i64::from(x) + 1, y: 2 + stair(x), z: 3, material: Material::Soil });
    let mut moved = faces(&world, 3..28, stair);
    r.mark(&world.view(), &mut moved);
    assert!(r.last.read > 0 && r.last.read < r.last.candidates, "only the verdicts near the change are read again: {:?}", r.last);
    let at = |fs: &[CoverFace], x: u32| fs.iter().find(|f| f.face.site.x == x).map(|f| f.drape_sides());
    assert_eq!(at(&fs, 24), Some(1));
    assert_eq!(at(&moved, 24), Some(0), "its riser is buried");
    assert_eq!(at(&moved, 6), at(&fs, 6), "far from the change, as before");
}

/// A tread's near cells: one column of height `tall` at the middle and a cell at the lip.
fn tread(tall: i32) -> Vec<Cell> {
    let mut v: Vec<Cell> = (0..tall).map(|y| Cell { at: [4, y, 4], rgb: 100 + y as u32 }).collect();
    v.push(Cell { at: [7, 0, 2], rgb: 100 });
    v
}

#[test]
fn the_hang_hangs_against_the_riser_under_the_lip_coloured_root_to_tip() {
    for side in 0..4 {
        let mut out = Vec::new();
        near_cells(CoverDrape::Hang, Site { x: 5, y: 5, z: 5 }, side, &tread(8), 1.0, &mut out);
        assert!(!out.is_empty());
        let (dx, dz) = SIDES[side];
        for c in &out {
            // Each cell is the lip's (on the tread at its edge) or hangs against the riser.
            let column = [c.at[0].div_euclid(NEAR), c.at[2].div_euclid(NEAR)];
            if c.at[1] >= 0 {
                assert_eq!((column, c.at[1]), ([0, 0], 0), "side {side}: {c:?} sits on the tread's edge");
            } else {
                assert_eq!(column, [dx, dz], "side {side}: {c:?} is in the riser's air voxel");
                assert!((-NEAR..0).contains(&c.at[1]), "side {side}: {c:?} is beside the riser");
                let out_of_face = match side { 0 => c.at[0] - NEAR, 1 => -1 - c.at[0], 2 => c.at[2] - NEAR, _ => -1 - c.at[2] };
                assert_eq!(out_of_face, 0, "side {side}: {c:?} touches the riser");
            }
        }
        let lip = out.iter().find(|c| c.at[1] == -1).expect("a cell under the lip");
        let low = out.iter().min_by_key(|c| c.at[1]).expect("a lowest cell");
        assert!(lip.rgb <= low.rgb, "root colour at the lip, tip colours lower");
    }
}

#[test]
fn the_hang_follows_the_treads_height_and_cover() {
    let len = |tall: i32, cover: f32| {
        let mut out = Vec::new();
        near_cells(CoverDrape::Hang, Site { x: 9, y: 4, z: 2 }, 0, &tread(tall), cover, &mut out);
        (out.iter().filter(|c| c.at[1] < 0).count(), out.iter().map(|c| -c.at[1]).max().unwrap_or(0))
    };
    let (full, deep) = len(10, 1.0);
    let (short, shallow) = len(2, 1.0);
    assert!(short < full && shallow < deep && deep <= NEAR, "a short tread hangs a short fringe: {short} {full} {shallow} {deep}");
    assert_eq!(len(10, 0.0), (0, 0), "a face the species does not cover drapes nothing");
    let mut out = Vec::new();
    near_cells(CoverDrape::Hang, Site { x: 9, y: 4, z: 2 }, 0, &[], 1.0, &mut out);
    assert!(out.is_empty(), "a tread drawing nothing drapes nothing");
}

#[test]
fn the_fold_turns_the_tread_over_the_lip() {
    // Flat cells (height 0) `t` from the `+x` lip land `t` under it, touching the riser.
    for t in 0..NEAR {
        let mut out = Vec::new();
        near_cells(CoverDrape::Fold, Site { x: 1, y: 1, z: 1 }, 0, &[Cell { at: [NEAR - 1 - t, 0, 3], rgb: 7 }], 1.0, &mut out);
        assert_eq!(out, vec![Cell { at: [NEAR, -1 - t, 3], rgb: 7 }]);
    }
    // A tall cell stands out by FOLD_OUT and rises by the rest.
    let mut out = Vec::new();
    near_cells(CoverDrape::Fold, Site { x: 1, y: 1, z: 1 }, 0, &[Cell { at: [NEAR - 1, 5, 3], rgb: 7 }], 1.0, &mut out);
    assert_eq!(out, vec![Cell { at: [NEAR + FOLD_OUT, -1 + (5 - FOLD_OUT), 3], rgb: 7 }]);
}

#[test]
fn the_build_adds_cells_only_to_draped_bricks_and_never_into_the_ground() {
    let world = ground(40, stair);
    let shape = |fs: Vec<CoverFace>| CoverFaces { faces: fs, width: 40, height: 20, depth: 4, wrap_z: false, tick: 0 };
    let plain = faces(&world, 3..28, stair);
    let mut hung = plain.clone();
    DrapeReader::new(CoverDrape::Hang).mark(&world.view(), &mut hung);
    let mut folded = plain.clone();
    DrapeReader::new(CoverDrape::Fold).mark(&world.view(), &mut folded);
    let voxels = |fs: &[CoverFace]| {
        let built = build(&shape(fs.to_vec()), &mut BrickCache::default()).expect("built");
        built.bricks.iter().map(|b| b.model.levels[0].voxels as usize).sum::<usize>()
    };
    let base = voxels(&plain);
    assert!(voxels(&hung) > base, "the hang adds cells");
    assert!(voxels(&folded) > base, "the fold adds cells");
    // Marked with the drape off, the faces build exactly as before.
    let mut off = plain.clone();
    DrapeReader::new(CoverDrape::Off).mark(&world.view(), &mut off);
    assert_eq!(voxels(&off), base);
}
