//! Independent voxel scans: no support/mask query supplies an expected answer.
use cubarium_voxel::{CellEdit, Command, Config, Material, VoxelView, World};

fn fixture(height: u32) -> World {
    let c = Config {
        width: 3,
        depth: 2,
        height,
        voxel_m: 0.25,
        ..Config::default()
    };
    let mut cells = vec![Material::Air; c.cells()];
    for y in 0..height {
        // Empty, full, isolated edges, a run across 127/128, doors, irregular.
        for (col, solid) in [
            false,
            true,
            [0, 63, 126, 128, height - 1].contains(&y),
            [0, 127, 128, height - 1].contains(&y),
            [0, 127, 129, height - 1].contains(&y),
            y % 11 == 3,
        ]
        .into_iter()
        .enumerate()
        {
            if solid {
                cells[c.index((col % 3) as i64, y, (col / 3) as u32)] = if col == 4 {
                    Material::Door
                } else {
                    Material::Rock
                };
            }
        }
    }
    World::from_terrain(c, cells).unwrap()
}

fn check(view: VoxelView<'_>, open: bool) {
    let c = view.config;
    let (_, masks) = view
        .wet_solid_masks()
        .expect("all heights must retain masks");
    let words = (c.height as usize).div_ceil(128);
    assert_eq!(masks.len(), c.width as usize * c.depth as usize * words);
    for z in 0..c.depth {
        // Include both copies of x's seam as well as every actual column.
        for x in -1..=i64::from(c.width) {
            let solid: Vec<bool> = (0..c.height)
                .map(|y| match view.material_at(x, y, z) {
                    Material::Air => false,
                    Material::Door => !open,
                    _ => true,
                })
                .collect();
            let supports: Vec<u32> = (0..c.height - 1)
                .filter(|&y| solid[y as usize] && !solid[y as usize + 1])
                .collect();
            assert_eq!(
                view.supports_in_column(x, z),
                supports,
                "h{} ({x},{z}) open={open}",
                c.height
            );
            assert_eq!(
                view.surface_y(x, z),
                (0..c.height).rev().find(|&y| solid[y as usize])
            );
            for y in 0..c.height {
                let col = z as usize * c.width as usize + x.rem_euclid(i64::from(c.width)) as usize;
                assert_eq!(
                    (masks[col * words + y as usize / 128] >> (y % 128)) & 1 != 0,
                    solid[y as usize],
                    "mask ({x},{y},{z}) open={open}"
                );
                assert_eq!(
                    view.is_solid(x, y, z),
                    solid[y as usize],
                    "solid ({x},{y},{z})"
                );
                assert_eq!(
                    view.is_support(x, y, z),
                    supports.contains(&y),
                    "support ({x},{y},{z})"
                );
            }
            for y in 0..=c.height + 1 {
                for (lo, hi) in [
                    (0, y),
                    (y, c.height + 2),
                    (y, y),
                    (y.saturating_sub(2), y + 2),
                ] {
                    assert_eq!(
                        view.solid_in(x, z, lo, hi),
                        (lo..=hi.min(c.height - 1)).any(|r| solid[r as usize]),
                        "solid range ({x},{z}) {lo}..={hi}"
                    );
                    let want: Vec<u32> = supports
                        .iter()
                        .copied()
                        .filter(|&s| lo <= s && s <= hi)
                        .collect();
                    assert_eq!(view.lowest_support_in(x, z, lo, hi), want.first().copied());
                    assert_eq!(view.highest_support_in(x, z, lo, hi), want.last().copied());
                }
                for (down, up) in [(3, 4), (c.height, c.height)] {
                    let want = supports
                        .iter()
                        .copied()
                        .filter(|&s| y.saturating_sub(down) <= s && s <= y.saturating_add(up))
                        .min_by_key(|&s| (s.abs_diff(y), std::cmp::Reverse(s)));
                    assert_eq!(
                        view.nearest_support(x, z, y, down, up),
                        want,
                        "nearest ({x},{y},{z})"
                    );
                }
            }
            assert!(!view.solid_in(x, z, 4, 3));
            assert_eq!(view.lowest_support_in(x, z, 4, 3), None);
            assert_eq!(view.highest_support_in(x, z, 4, 3), None);
        }
    }
}

fn both(w: &World) {
    check(w.view(), false);
    check(w.view().doors_open(), true);
}

#[test]
fn every_height_and_boundary_matches_voxels() {
    for height in [64, 128, 129, 200, 256, 257] {
        both(&fixture(height));
    }
}

#[test]
fn edits_and_door_views_update_above_128() {
    let mut w = World::empty(Config {
        width: 2,
        depth: 1,
        height: 256,
        ..Config::default()
    });
    for y in [1, 127, 128, 129, 200, 255] {
        for material in [
            Material::Rock,
            Material::Air,
            Material::Door,
            Material::StoneWall,
            Material::Door,
            Material::DirtPile,
            Material::Air,
        ] {
            w.apply(Command::SetMaterial {
                x: 1,
                y,
                z: 0,
                material,
            });
            assert_eq!(w.view().material_at(1, y, 0), material);
            both(&w);
        }
    }
    // The batch dig/build path must also update both masks.
    for material in [Material::Door, Material::DirtPile, Material::Air] {
        let edits: Vec<_> = [127, 128, 200, 255]
            .into_iter()
            .map(|y| CellEdit {
                x: 0,
                y,
                z: 0,
                material,
            })
            .collect();
        assert_eq!(w.apply_batch(&edits).changed, edits.len());
        both(&w);
    }
}

#[test]
fn save_load_rebuilds_tall_masks_and_door_views() {
    for height in [129, 200, 256, 257] {
        let original = fixture(height);
        let mut loaded = World::load(&original.save()).unwrap();
        assert_eq!(loaded.view().material, original.view().material);
        both(&loaded);
        loaded.apply(Command::SetMaterial {
            x: 2,
            y: 128,
            z: 1,
            material: Material::Door,
        });
        both(&loaded);
    }
}
