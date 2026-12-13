//! FAR-TESTS (independent pass over FAR-LOOKS' one-voxel cover level, the model side).
//!
//! Requirements: with `render.meadow.cover_far_px = 0` the picture is today's, so the extra
//! one-voxel level must leave a brick's three base levels and its bounds (centre, radius, top:
//! what the walk culls and projects by) exactly as they were; and the far level stands in for
//! the half-voxel level, so it has a block wherever the half level has a tuft, and fewer faces.
//! Oracles: the same real cells built with and without their one-voxel level, and the half
//! level's own supports. The faces come through the real look and builder (`meadow_cells`,
//! `meadow_model`, `build`); the fixture is checked to be one where a merge that took the far
//! level's bounds would show.
use super::*;
use cubarium_gpu::fine::word_voxel;
use rustc_hash::FxHashSet;

/// One 8 x 8 brick of `species` on the soil top (`y` 3) at `x` 0..8, `z` 0..8, each face's
/// cover, fill and size from `of(dx, dz)` (a spread of dense and sparse faces).
fn brick_faces(species: Species, of: impl Fn(u32, u32) -> (f32, f32, f32)) -> CoverFaces {
    let config = FloraConfig::default();
    let col = colours(&config, species);
    let mut faces = Vec::new();
    for dz in 0..8 {
        for dx in 0..8 {
            let (cover, fill, size) = of(dx, dz);
            let face = FaceIn {
                site: Site { x: dx, y: 3, z: dz },
                species,
                cover,
                fill,
                size,
                cured: false,
                moisture: 1.0,
                defence: 0.0,
                stripped: false,
                parcel: 0.0,
                colours: col,
            };
            faces.push(CoverFace { face, solid: 0b111_111_111 });
        }
    }
    CoverFaces { faces, width: 16, height: 12, depth: 8, wrap_z: false, tick: 0 }
}

/// A spread over the brick: cover from 0.15 to 1.0 and fill from 0.3 to 1.0 across it.
fn spread(dx: u32, dz: u32) -> (f32, f32, f32) {
    (0.15 + 0.85 * (dx as f32 / 7.0), 0.3 + 0.7 * (dz as f32 / 7.0), 1.0)
}

/// The meadow brick's level cells as `build` makes them (its own route, reproduced: the
/// test checks below that the model from them is the one `build` returns).
fn meadow_levels(faces: &CoverFaces) -> (Looks, LevelCells) {
    let looks = Looks::for_world(faces.width, faces.depth, faces.wrap_z);
    let columns = Columns::of(faces);
    let list: Vec<(CoverFace, Neighbours)> = faces.faces.iter().map(|cf| (*cf, columns.neighbours(0, &cf.face))).collect();
    let key = BrickKey::of(0, faces.faces[0].face.site);
    let solid = Solid::of(&list);
    let env = Env { seconds: 0.0, wind: 0.0, today: None };
    let levels = meadow_cells(&looks.meadow, &list, None, &env, key, (faces.width, faces.depth, faces.wrap_z), &solid);
    (looks, levels)
}

/// The world-voxel columns `(x, z)` a level's drawn voxels stand over.
fn columns_of(level: &FineLevel) -> FxHashSet<(i32, i32)> {
    level.faces.iter().map(|f| {
        let v = word_voxel(f[0]);
        let at = |k: usize| (level.origin[k] + (v[k] as f32 + 0.5) * level.size).floor() as i32;
        (at(0), at(2))
    }).collect()
}

/// Short grass: full cover, fill 0.15 to 0.45 across the brick (low blades, a few half tufts).
fn short(dx: u32, _: u32) -> (f32, f32, f32) {
    (1.0, 0.15 + 0.3 * (dx as f32 / 7.0), 1.0)
}

/// **Off is today, through the real builder.** The same real meadow cells (short grass, whose
/// one-voxel blocks stand taller than its blades) built with their one-voxel level and
/// without it: the three base levels are equal level for level and the model's centre, radius
/// and top are bit for bit the same. The fixture is checked first: the one-voxel level reaches
/// above the base's top or out of its sphere, so a merge that let it widen the bounds (as the
/// half level's merge does) would fail here. Rejects a far level that moves the cull sphere or
/// the sway's top, or that changes a base level's faces.
#[test]
fn the_one_voxel_level_leaves_the_base_levels_and_the_bounds_as_they_were() {
    let faces = brick_faces(Species::Springturf, short);
    let (_, levels) = meadow_levels(&faces);
    let scales: Vec<i32> = levels.iter().map(|(s, _)| *s).collect();
    assert_eq!(scales, [8, 4, 2, 1], "fixture: the brick has all four levels");
    let with = meadow_model("AG-8", &levels).expect("four levels build");
    let without = meadow_model("AG-8", &levels[..3].to_vec()).expect("three levels build");
    let far_alone = meadow_model("AG-8", &levels[3..].to_vec()).expect("the far level builds alone");
    // A corner of a one-voxel block outside the base's sphere, measured from the voxels.
    let far_level = &far_alone.levels[0];
    let outside = far_level.faces.iter().any(|f| {
        let v = word_voxel(f[0]);
        (0..8).any(|c: u32| {
            let corner: [f32; 3] = std::array::from_fn(|k| far_level.origin[k] + (v[k] + (c >> k & 1)) as f32 * far_level.size);
            let d2: f32 = (0..3).map(|k| (corner[k] - without.centre[k]).powi(2)).sum();
            d2.sqrt() > without.radius + 1e-3
        })
    });
    assert!(
        far_alone.top > without.top + 1e-3 || outside,
        "fixture: the one-voxel level (top {}) stays inside the base's sphere and under its top ({}): a merge of its bounds would change nothing",
        far_alone.top, without.top
    );

    // The route reproduced is `build`'s own.
    let built = build(&faces, &mut BrickCache::default()).expect("built");
    assert_eq!(built.bricks.len(), 1);
    assert_eq!(*built.bricks[0].model, with, "the reproduced route builds what `build` does");

    assert_eq!(with.levels.len(), 4);
    assert_eq!(with.levels[3].size, 1.0);
    assert_eq!(&with.levels[..3], &without.levels[..], "the base levels are unchanged");
    assert_eq!(with.centre.map(f32::to_bits), without.centre.map(f32::to_bits), "centre");
    assert_eq!(with.radius.to_bits(), without.radius.to_bits(), "radius");
    assert_eq!(with.top.to_bits(), without.top.to_bits(), "top");
}

/// **The one-voxel level stands where the half level does.** Over a brick whose faces run
/// from sparse to dense, the meadow's one-voxel blocks stand over exactly the support columns
/// the half-voxel tufts stand over (no cover vanishes at range, none appears from bare
/// ground), at one block a column, so it has fewer faces than the half level. Rejects a far
/// level with its own density rule, one offset by a column, and one stacked by height.
#[test]
fn the_meadows_one_voxel_blocks_stand_over_the_half_levels_tufts() {
    let faces = brick_faces(Species::Springturf, spread);
    let built = build(&faces, &mut BrickCache::default()).expect("built");
    let model = &built.bricks[0].model;
    let half = model.levels.iter().find(|l| l.size == 0.5).expect("a half level");
    let far = model.levels.iter().find(|l| l.size == 1.0).expect("a one-voxel level");
    let (h, f) = (columns_of(half), columns_of(far));
    assert!(h.len() >= 8 && h.len() < 64, "fixture: some but not all of the 64 faces have a half tuft ({})", h.len());
    assert_eq!(f, h, "the one-voxel blocks stand over the half tufts' columns");
    assert_eq!(far.voxels, f.len(), "one block a column");
    assert!(far.faces.len() < half.faces.len(), "far {} faces, half {}", far.faces.len(), half.faces.len());
}

/// **Moss: a dense brick's one-voxel level draws, and never off its own cover.** A full
/// velvetpad and a full stonecushion brick each have a non-empty one-voxel level with fewer
/// faces than their half level; every brick's blocks stand over columns its finest level
/// covers (the coarse occupancy rule may differ from the half level's, so not those). A
/// sparse brick (cover 0.3) of each is built too and its levels' face counts printed: whether
/// sparse moss keeps a far level is not a stated requirement (the report says what it does).
#[test]
fn a_dense_moss_bricks_one_voxel_level_draws_over_its_own_cover() {
    for species in [Species::Velvetpad, Species::Stonecushion] {
        for (cover, dense) in [(1.0f32, true), (0.3, false)] {
            let faces = brick_faces(species, |_, _| (cover, 1.0, 1.0));
            let built = build(&faces, &mut BrickCache::default()).expect("built");
            let Some(brick) = built.bricks.first() else {
                assert!(!dense, "{species:?}: the dense brick builds");
                eprintln!("{species:?} cover {cover}: no brick");
                continue;
            };
            let model = &brick.model;
            let sizes: Vec<f32> = model.levels.iter().map(|l| l.size).collect();
            assert_eq!(sizes, [0.125, 0.25, 0.5, 1.0], "{species:?} cover {cover}: the four levels");
            let counts: Vec<usize> = model.levels.iter().map(|l| l.faces.len()).collect();
            eprintln!("{species:?} cover {cover}: faces by level {counts:?}");
            let (half, far) = (&model.levels[2], &model.levels[3]);
            assert!(columns_of(far).is_subset(&columns_of(&model.levels[0])),
                "{species:?} cover {cover}: a far block over a column with no moss");
            if dense {
                assert!(!half.faces.is_empty(), "fixture: {species:?} dense half level draws");
                assert!(!far.faces.is_empty(), "{species:?}: the dense brick's one-voxel level is empty");
                assert!(far.faces.len() < half.faces.len(), "{species:?}: far {} faces, half {}", far.faces.len(), half.faces.len());
            }
        }
    }
}
