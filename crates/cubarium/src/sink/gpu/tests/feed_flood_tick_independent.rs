//! FLOOD-TICK-TESTS (independent pass): the water records emitted straight from ordered
//! texture planes ([`WaterShadow::compare_wet`] after the flood-tick package) on the shapes its
//! plane grouping has edges at, against the receiver's copy ([`Tap::post`]: every record a byte
//! the receiver lacks, cells unique and ascending, and the copy then equal to a fresh
//! quantisation of the live world). That fixes the records and their order exactly: the
//! changed cells in texture order, which is what the old emitter sent. Each post must take
//! the column path, or it would test the other emitters.
#![forbid(unsafe_code)]

use super::*;

/// Bedrock at row 0, air above.
fn floor(c: &Config) -> World {
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            mat[c.index(i64::from(x), 0, z)] = Material::Bedrock;
        }
    }
    let mut w = World::from_terrain(c.clone(), mat).unwrap();
    water::begin(&mut w);
    w
}

fn drain(w: &mut World, x: i64, y: u32, z: u32) {
    let volume_m3 = w.config().voxel_volume();
    w.apply(Command::RemoveWater { x, y, z, volume_m3 });
}

/// **Several separate water runs a column, the top cell, empty planes between wet ones, both
/// mask words, columns either side of a 64-column word and at both seams, posted as they
/// flood, change, partly dry and dry**, on each shape the plane grouping treats apart: one
/// texture plane a group over two groups (128 wide), two planes in one group (96), eight in
/// two (40), four in four with the middle two groups empty (16 × 16, 140 rows), and an odd
/// width whose group is all 64 planes (65). No water step runs: the poured cells stay where
/// they are put, so separate runs stay separate.
#[test]
fn flood_records_are_the_fresh_diff_in_texture_order_on_every_plane_grouping() {
    for (w, d, h, topology) in [
        (128u32, 2u32, 129u32, Topology::Ring),
        (96, 2, 130, Topology::Ring),
        (40, 16, 12, Topology::Torus),
        (16, 16, 140, Topology::Torus),
        (65, 64, 6, Topology::Torus),
    ] {
        let c = Config { width: w, height: h, depth: d, ..config(topology, 0.0) };
        assert_eq!((w * d) % 64, 0, "fixture: whole source words");
        let mut world = floor(&c);
        let mut tap = Tap::new();
        tap.post(&world, "first");
        let column_post = |tap: &mut Tap, world: &World, what: &str| {
            let before = tap.feed.water.wet_column_fills;
            tap.post(world, what);
            assert!(tap.feed.water.wet_column_fills > before, "{w} x {d} x {h}: {what}: the column path ran");
        };
        // Columns either side of the 64-column words (by `z · w + x`), both seams, the last plane.
        let mut cols: Vec<(i64, u32)> = [63u32, 64, 127, 128, w * d - 1, w * d - 64]
            .into_iter().filter(|&col| col < w * d).map(|col| (i64::from(col % w), col / w)).collect();
        cols.extend([(0, 0), (i64::from(w) - 1, 0), (i64::from(w / 2), d - 1)]);
        cols.sort_unstable();
        cols.dedup();
        // Runs: on the floor, a two-cell run over a gap, the top cell, and either side of the
        // 128-row mask word where the world is that tall.
        let mut runs: Vec<(u32, f64)> = vec![(1, 0.25), (3, 1.0), (4, 0.6), (h - 1, 0.5)];
        if h > 129 {
            runs.extend([(127, 0.75), (128, 0.4)]);
        }
        for &(x, z) in &cols {
            for &(y, fill) in &runs {
                pour(&mut world, x, y, z, fill);
            }
        }
        column_post(&mut tap, &world, "flooded");
        // Change: the floor runs drained, the two-cell runs topped up, the top cells halved.
        for &(x, z) in &cols {
            drain(&mut world, x, 1, z);
            pour(&mut world, x, 4, z, 0.3);
            w_remove(&mut world, x, h - 1, z, 0.25);
        }
        column_post(&mut tap, &world, "changed");
        // Every other column dried whole.
        for &(x, z) in cols.iter().step_by(2) {
            for &(y, _) in &runs {
                drain(&mut world, x, y, z);
            }
        }
        column_post(&mut tap, &world, "half dried");
        for &(x, z) in &cols {
            for &(y, _) in &runs {
                drain(&mut world, x, y, z);
            }
        }
        column_post(&mut tap, &world, "dry");
        assert!(world.view().free.iter().all(|&f| f == 0.0), "{w} x {d} x {h}: fixture: dry at the end");
    }
}

fn w_remove(w: &mut World, x: i64, y: u32, z: u32, cells: f64) {
    let volume_m3 = cells * w.config().voxel_volume();
    w.apply(Command::RemoveWater { x, y, z, volume_m3 });
}
