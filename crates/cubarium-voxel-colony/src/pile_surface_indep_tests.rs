//! **TICK-TAIL-2, independent pass: the pile search's column surface is main's
//! `VoxelView::surface_y`** (mounted in `pile`). The reference is the scan main kept
//! (`surface_y`: the highest row whose material blocks the reader, from the top of the world),
//! read on the same view. Columns: solid to the top row, all air, an overhang (solid over air
//! over solid) in both words of a world 140 rows tall, a top solid at exactly row 127 and at
//! row 128 (the word boundary), a lone cell at row 0, and a door on top of soil, read by the
//! plain view (the door blocks) and the doors-open view (it does not).

use super::surface_y;
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};

const H: u32 = 140;

/// fixture: column x of a 12 × 1 strip, its solid rows.
fn columns() -> Vec<(i64, Vec<(u32, Material)>)> {
    let soil = |ys: std::ops::RangeInclusive<u32>| ys.map(|y| (y, Material::Soil)).collect::<Vec<_>>();
    vec![
        (0, soil(0..=H - 1)),                                                   // solid to the top row
        (1, vec![(0, Material::Air)]),                                          // all air (the floor row cleared)
        (2, [soil(0..=10), soil(20..=25)].concat()),                            // an overhang, low word
        (3, [soil(0..=10), soil(120..=135)].concat()),                          // an overhang across the words
        (4, [soil(0..=5), soil(129..=130)].concat()),                           // a slab in the high word only
        (5, soil(0..=127)),                                                     // top at row 127
        (6, soil(0..=128)),                                                     // top at row 128
        (7, vec![(0, Material::Soil)]),                                         // one cell at row 0
        (8, [soil(0..=3), vec![(4, Material::Door)]].concat()),                 // a door on soil
        (9, [soil(0..=3), vec![(4, Material::Door)], soil(9..=9)].concat()),    // a door under an overhang
        (10, [soil(0..=2), soil(H - 1..=H - 1)].concat()),                      // the top row alone over a gap
        (11, [vec![(0, Material::Rock)], soil(H - 2..=H - 1)].concat()),        // the top two rows over a gap
    ]
}

fn world() -> World {
    let mut w = World::empty(VoxelConfig { width: 12, height: H, depth: 1, voxel_m: 0.25, seed: 1, day: DayClock { mode: DayMode::Off, ..DayClock::default() }, ..VoxelConfig::default() });
    for (x, cells) in columns() {
        for (y, material) in cells {
            w.apply(WorldCommand::SetMaterial { x, y, z: 0, material });
        }
    }
    w
}

#[test]
fn the_pile_search_surface_is_mains_scan_on_every_column_and_view() {
    let w = world();
    let plain = w.view();
    let open = plain.doors_open();
    // The fixture: the door reads differently through the two views.
    assert_eq!(plain.surface_y(8, 0), Some(4), "fixture: the door blocks the plain view");
    assert_eq!(open.surface_y(8, 0), Some(3), "fixture: the doors-open view reads through the door");
    for (what, view) in [("plain", plain), ("doors open", open)] {
        for (x, _) in columns() {
            assert_eq!(surface_y(&view, x, 0), view.surface_y(x, 0), "{what} view, column {x}");
        }
    }
    // Hand-worked tops, so the reference itself is read as meant.
    let want = [Some(H - 1), None, Some(25), Some(135), Some(130), Some(127), Some(128), Some(0), Some(4), Some(9), Some(H - 1), Some(H - 1)];
    for (x, w) in want.iter().enumerate() {
        assert_eq!(surface_y(&plain, x as i64, 0), *w, "plain view, column {x} by hand");
    }
}
