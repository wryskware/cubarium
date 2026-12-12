//! APP-POST-TESTS: the producer's wet-set compare read from the set's column masks
//! ([`WaterShadow::compare_wet`]) on a world taller than one mask word (128 rows), against the
//! receiver's copy: every post's records must be exactly the cells the receiver does not hold
//! ([`Tap::post`]: each record a byte the receiver lacks, ascending, and the copy then the live
//! world's fresh quantisation), which is what the old word-list path sent.
#![forbid(unsafe_code)]

use super::*;

/// The last bit in both mask words of the last column is wet. Only the
/// upper cell crosses the display threshold, then the lower one dries.
#[test]
fn a_trace_of_water_stops_counting_as_displayed_before_it_drains() {
    let c = Config { width: 9, height: 256, depth: 9, ..config(Topology::Torus, 0.0) };
    let mut w = bed(&c);
    let mut tap = Tap::new();
    pour(&mut w, 8, 127, 8, 0.5);
    pour(&mut w, 8, 255, 8, 0.5);
    tap.post(&w, "both cells visible");
    assert_eq!(tap.feed.water.held_count, 2);

    let trace = f64::from(crate::voxel::present::WATER_EPSILON) / 2.0;
    w.apply(Command::RemoveWater { x: 8, y: 255, z: 8, volume_m3: (0.5 - trace) * c.voxel_volume() });
    assert!(w.view().free[c.index(8, 255, 8)] > 0.0, "fixture: the upper cell is still wet");
    tap.post(&w, "only the lower cell visible");
    assert_eq!(tap.delta.water.cells, [c.cells() as u32 - 1]);
    assert_eq!(tap.delta.water.vals, [0]);
    assert_eq!(tap.feed.water.held_count, 1);

    for y in [127, 255] {
        w.apply(Command::RemoveWater { x: 8, y, z: 8, volume_m3: c.voxel_volume() });
    }
    tap.post(&w, "both dry");
    assert_eq!(tap.delta.water.cells, [c.cells() as u32 - 1 - 128 * c.width]);
    assert_eq!(tap.delta.water.vals, [0]);
    assert_eq!(tap.feed.water.held_count, 0);
}

/// **The column compare over two mask words sends every flood and every drying**: a 16 × 8
/// world (128 columns: two runs of 64) 140 rows tall; a film poured over every column of the
/// second run stands at row 128 (the first row of the second mask word, so those columns are
/// wet only at their top), a shaft in the first run holds water only at its bottom (row 1);
/// then the film soaks into the soil, so the whole second run dries (its wet masks all zero, its
/// held cells all to send). Each of those posts must take the column path.
#[test]
fn the_column_compare_over_two_mask_words_sends_every_flood_and_drying() {
    let c = Config { width: 16, height: 140, depth: 8, ..config(Topology::Torus, 0.0) };
    assert_eq!((c.width * c.depth) % 64, 0, "fixture: the columns run in whole words");
    let mut mat = vec![Material::Air; c.cells()];
    for z in 0..c.depth {
        for x in 0..c.width {
            mat[c.index(i64::from(x), 0, z)] = Material::Bedrock;
            for y in 1..=127 {
                mat[c.index(i64::from(x), y, z)] = Material::Soil;
            }
        }
    }
    // The shaft: column (3, 1), in the first run (columns z · 16 + x below 64).
    for y in 1..=127 {
        mat[c.index(3, y, 1)] = Material::Air;
    }
    let mut w = World::from_terrain(c.clone(), mat).unwrap();
    water::begin(&mut w);
    let mut tap = Tap::new();
    tap.post(&w, "first");
    let column_posts = |tap: &mut Tap, w: &World, what: &str| {
        let before = tap.feed.water.wet_column_fills;
        tap.post(w, what);
        tap.feed.water.wet_column_fills > before
    };
    // Floods: the film at row 128 over the second run (z 4..8), the shaft's bottom.
    for z in 4..c.depth {
        for x in 0..c.width {
            pour(&mut w, i64::from(x), 129, z, 0.2);
        }
    }
    pour(&mut w, 3, 1, 1, 0.5);
    water::step(&mut w, 1);
    let v = w.view();
    let film = (0..c.width).filter(|&x| v.free[c.index(i64::from(x), 128, 5)] > 0.0).count();
    let bottom = v.free[c.index(3, 1, 1)] > 0.0;
    assert!(film == c.width as usize && bottom, "fixture: the film stands at row 128 ({film} columns of z 5) and the shaft is wet at its bottom ({bottom})");
    let flooded = column_posts(&mut tap, &w, "the film and the shaft flooded");
    for i in 0..3 {
        water::step(&mut w, 1);
        tap.post(&w, &format!("settling {i}"));
    }
    // Drying: the film soaks into the soil under it (0.2 of a cell fits in its top layer).
    let film_dry = |w: &World| (4..c.depth).all(|z| (0..c.width).all(|x| w.view().free[c.index(i64::from(x), 128, z)] == 0.0));
    let mut soaks = 0;
    while !film_dry(&w) && soaks < 200 {
        water::infiltrate(&mut w, 1.0, 1);
        soaks += 1;
    }
    assert!(film_dry(&w), "fixture: the film soaked away ({soaks} seconds)");
    let dried = column_posts(&mut tap, &w, "the second run dried");
    assert!(flooded && dried, "fixture: the column path ran on the flood ({flooded}) and on the drying ({dried})");
}
