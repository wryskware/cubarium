//! R3-PACKER-TESTS: the animal grid's part and pose byte, now one sparse grid, through
//! rebuilds.
//!
//! Contract (the brief, not the code): after each rebuild every voxel reads exactly what this
//! rebuild stamped there, part and pose byte together, and nothing a previous rebuild stamped;
//! a leg mark lands only in a cell no body holds and is no part; a body cell carries its own
//! pose byte. Oracle: the expected `(part, pose)` of every voxel, written down by hand from
//! the stamps made, every other voxel `(None, 0)`. The cells sit in different 32-cell pages of
//! an 8 × 6 × 3 world (144 cells: four whole pages and a partial one), the last cell included,
//! and across the x seam.
#![forbid(unsafe_code)]

use super::*;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

/// 8 × 6 × 3, soil at y 1..=2 on the world's floor, air above.
fn world() -> World {
    let c = VoxelConfig { width: 8, height: 6, depth: 3, voxel_m: 1.0, ..VoxelConfig::default() };
    let mut w = World::empty(c.clone());
    for z in 0..c.depth {
        for x in 0..i64::from(c.width) {
            for y in 1..=2 {
                w.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    w
}

/// Every voxel against `want` (by `(x, y, z)`, `x` in `0..width`); all others `(None, 0)`.
fn reads(g: &Animals, view: &VoxelView<'_>, want: &[((u32, u32, u32), AnimalPart, u8)], what: &str) {
    let c = view.config;
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                let (part, pose) = want.iter().find(|w| w.0 == (x, y, z)).map_or((AnimalPart::None, 0), |w| (w.1, w.2));
                let got = (g.at(i64::from(x), i64::from(y), z), g.pose_at(i64::from(x), i64::from(y), z));
                assert_eq!(got, (part, pose), "{what}: ({x}, {y}, {z})");
            }
        }
    }
    // `cells` lists every body cell and every mark, once each.
    let mut listed: Vec<_> = g.cells().collect();
    listed.sort_unstable();
    let mut stamped: Vec<_> = want.iter().map(|w| w.0).collect();
    stamped.sort_unstable();
    assert_eq!(listed, stamped, "{what}: cells listed");
}

/// Requirement 4 for animals, and 1–2 through the grid's user: a mark lands where last rebuild's
/// posed body stood and a body where last rebuild's mark was, each reading only this rebuild's
/// part and pose; then a rebuild with nothing stamped reads as a fresh grid.
#[test]
fn animal_part_and_pose_read_only_this_rebuilds_stamps() {
    let w = world();
    let view = w.view();
    let mut g = Animals::empty(8, 6, 3);
    let body = AnimalPart::Body { style: 1, head: false, facing_right: true };
    let head = AnimalPart::Head { style: 2, facing_right: false };
    g.rebuild(&view, None);
    assert!(g.place_with(&view, Cell { x: 7, y: 3, z: 0 }, body, 9));
    g.put_mark(&view, 0, 4, 2, 17);
    assert!(g.place_with(&view, Cell { x: -1, y: 5, z: 2 }, AnimalPart::Model(2), 0), "the world's last cell, past the seam");
    assert!(g.place_with(&view, Cell { x: 5, y: 3, z: 0 }, AnimalPart::Interim(3), 4));
    assert!(!g.place_with(&view, Cell { x: 5, y: 1, z: 0 }, AnimalPart::Interim(3), 4), "fixture: nothing stamps into soil");
    g.put_mark(&view, 7, 3, 0, 21);
    reads(
        &g,
        &view,
        &[
            ((7, 3, 0), body, 9),
            ((0, 4, 2), AnimalPart::None, 17),
            ((7, 5, 2), AnimalPart::Model(2), 0),
            ((5, 3, 0), AnimalPart::Interim(3), 4),
        ],
        "first rebuild",
    );

    g.rebuild(&view, None);
    g.put_mark(&view, 7, 3, 0, 33);
    assert!(g.place_with(&view, Cell { x: 0, y: 4, z: 2 }, head, 5));
    assert!(g.place_with(&view, Cell { x: 8, y: 3, z: 0 }, body, 0), "column 0, the first page, past the seam");
    reads(
        &g,
        &view,
        &[((7, 3, 0), AnimalPart::None, 33), ((0, 4, 2), head, 5), ((0, 3, 0), body, 0)],
        "second rebuild",
    );

    g.rebuild(&view, None);
    reads(&g, &view, &[], "a rebuild stamping nothing");
}
