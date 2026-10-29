//! Expected answers come only from material cells, never another support query.
use cubarium_voxel::{Config, Material, World};

#[test]
fn support_queries_scan_every_start_row_in_partial_and_complete_words() {
    for height in [
        1, 2, 31, 127, 128, 129, 130, 255, 256, 257, 258, 383, 384, 385, 512,
    ] {
        let c = Config {
            width: 6,
            height,
            depth: 1,
            voxel_m: 0.25,
            ..Config::default()
        };
        let mut cells = vec![Material::Air; c.cells()];
        for y in 0..height {
            for x in 0..6 {
                cells[c.index(x, y, 0)] = match x {
                    0 => Material::Air,
                    1 => Material::Rock,
                    2 if y % 2 == 0 => Material::Rock,
                    // Runs straddling each word edge: row 127/255 must NOT be a face.
                    3 if y % 128 >= 126 || y % 128 <= 1 => Material::Rock,
                    4 if y % 128 == 127 => Material::Door,
                    4 if y % 128 == 125 => Material::Rock,
                    5 if y % 128 == 0 => Material::Door,
                    5 if y % 128 == 127 || y % 11 == (y / 128) % 11 => Material::Rock,
                    _ => Material::Air,
                };
            }
        }
        let world = World::from_terrain(c, cells.clone()).unwrap();
        for open in [false, true] {
            let v = if open {
                world.view().doors_open()
            } else {
                world.view()
            };
            for x in -1..=6 {
                let solid = |y| {
                    let m = cells[v.config.index(x, y, 0)];
                    m.is_solid() && !(open && m == Material::Door)
                };
                let faces: Vec<u32> = (0..height.saturating_sub(1))
                    .filter(|&y| solid(y) && !solid(y + 1))
                    .collect();
                for standing in (0..=height + 1).chain([u32::MAX]) {
                    for (down, up) in [
                        (0, 0),
                        (1, 1),
                        (2, 0),
                        (0, 2),
                        (3, 7),
                        (7, 3),
                        (128, 128),
                        (u32::MAX, 0),
                        (0, u32::MAX),
                        (u32::MAX, u32::MAX),
                    ] {
                        let lo = standing.saturating_sub(down);
                        let hi = standing.saturating_add(up).min(height - 1);
                        let candidates: Vec<u32> = faces
                            .iter()
                            .copied()
                            .filter(|&y| lo <= y && y <= hi)
                            .collect();
                        let want = candidates
                            .iter()
                            .copied()
                            .min_by_key(|&y| (y.abs_diff(standing), std::cmp::Reverse(y)));
                        assert_eq!(v.nearest_support(x, 0, standing, down, up), want,
                            "height={height} x={x} open={open} start={standing} down={down} up={up}");
                        assert_eq!(
                            v.lowest_support_in(x, 0, lo, hi),
                            candidates.first().copied()
                        );
                        assert_eq!(
                            v.highest_support_in(x, 0, lo, hi),
                            candidates.last().copied()
                        );
                        assert_eq!(v.solid_in(x, 0, lo, hi), (lo..=hi).any(solid));
                    }
                }
                assert_eq!(v.supports_in_column(x, 0), faces);
                for y in 0..height {
                    assert_eq!(v.is_support(x, y, 0), faces.contains(&y));
                }
                assert_eq!(v.nearest_support(x, 1, 128, u32::MAX, u32::MAX), None);
                assert_eq!(v.lowest_support_in(x, 1, 0, height), None);
                assert_eq!(v.highest_support_in(x, 1, 0, height), None);
            }
        }
    }
}
