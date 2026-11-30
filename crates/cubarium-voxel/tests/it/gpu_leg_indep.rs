//! GPU-LEG-TESTS, the independent pass on the GPU route's faster CPU bookkeeping, the parts
//! that need no device (`cubarium_voxel::water::gpu`, the bridge the GPU leg drives):
//!
//! - **a sparse readback's columns from one bit per column** (feb837f50) are the sorted,
//!   deduplicated columns of its cells, on both sides of the bitmap's threshold, at word
//!   borders (63, 64, 65), the plane's first and last columns, an empty list, every column;
//! - **the soil-room cache across dense and sparse readbacks** (c99705213): over a scripted
//!   run of ticks (dense, sparse, exactly at the dense threshold and one past it, two dense in
//!   a row) with a dig, a fill and a rock between them and plant withdrawals, every refresh
//!   leaves the rooms the full calculation gives for the world as it stands.
//!
//! Oracles: a `BTreeSet` of `cell % plane`; the full room calculation (`rooms_on`, unchanged by
//! the package). Receipts come from a fixed SplitMix64 seed; the order of events is scripted.

use std::collections::BTreeSet;

use cubarium_voxel::water::gpu::{self as bridge, Fills, Outcome, RoomCache, ONE};
use cubarium_voxel::{Command, Config, Material, World};

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }
    fn below(&mut self, n: u64) -> u64 {
        self.next() % n
    }
}

// ------------------------------------------------------------- columns from the bitmap

fn sorted_columns(cells: &[[u32; 2]], plane: usize) -> Vec<u32> {
    cells.iter().map(|&[i, _]| i % plane as u32).collect::<BTreeSet<_>>().into_iter().collect()
}

#[test]
fn gpu_leg_sparse_columns_from_the_bitmap_are_the_sorted_cell_columns() {
    let mut rng = Rng(0x6C0_0001);
    let table = bridge::Infiltration::default();
    for plane in [1usize, 63, 64, 65, 127, 128, 129, 544, 4097] {
        let words = plane.div_ceil(64);
        let rows = 5u64;
        // Columns that matter whatever the list's length: the first and last, and either
        // side of each word border the plane has.
        let mut must: Vec<usize> = vec![0, plane - 1];
        for b in (64..plane).step_by(64) {
            must.extend([b - 1, b]);
            if b + 1 < plane {
                must.push(b + 1);
            }
        }
        must.sort_unstable();
        must.dedup();
        let mut lengths = vec![0, 1, words.saturating_sub(1), words, words + 1, must.len(), 3 * plane];
        lengths.sort_unstable();
        lengths.dedup();
        for n in lengths {
            let mut cells: Vec<[u32; 2]> = Vec::with_capacity(n);
            // Each length's list leads with the must-have columns (as many as fit), each in a
            // random row, then random cells (repeats of a column, in any row, any order).
            for &c in must.iter().take(n) {
                cells.push([(rng.below(rows) as usize * plane + c) as u32, 7]);
            }
            while cells.len() < n {
                cells.push([rng.below(rows * plane as u64) as u32, 7]);
            }
            for i in (1..cells.len()).rev() {
                cells.swap(i, rng.below(i as u64 + 1) as usize);
            }
            let want = sorted_columns(&cells, plane);
            let got = Fills::Cells(cells.clone()).infiltration_columns(plane, &table, &[]);
            assert_eq!(got, want, "plane {plane}, {n} cells");
        }
        // Every column, each listed twice in different rows.
        let mut every: Vec<[u32; 2]> = (0..plane).flat_map(|c| [[c as u32, 1], [(plane * 4 + c) as u32, 1]]).collect();
        every.reverse();
        let got = Fills::Cells(every).infiltration_columns(plane, &table, &[]);
        assert_eq!(got, (0..plane as u32).collect::<Vec<_>>(), "plane {plane}, every column");
    }
}

// ------------------------------------------------------- the room cache across readbacks

fn still(width: u32, depth: u32, height: u32) -> Config {
    Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        seed: 3,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        ..Config::default()
    }
}

/// 40 × 24 columns (960, on the pool; 5 × 3 bricks), soil at rows 1..=3, a second run at
/// rows 6..=7 over every fifth column.
fn soil_world() -> World {
    let (width, depth) = (40u32, 24u32);
    let mut w = World::empty(still(width, depth, 10));
    for z in 0..depth {
        for x in 0..i64::from(width) {
            let k = x as u32 + z * width;
            for y in 1..=3 {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
            if k % 5 == 2 {
                for y in 6..=7 {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
    }
    w
}

#[derive(Clone, Copy, Debug)]
enum Readback {
    /// Most entries took water: the leg notes the receipts and settles every column.
    Dense,
    /// Exactly half the entries took water (not dense by the cache's rule), every column.
    Half,
    /// One more than half.
    HalfPlusOne,
    /// A few entries: the leg settles the listed columns and notes nothing.
    Sparse,
}

#[derive(Clone, Copy, Debug)]
enum Between {
    Nothing,
    /// Plants draw from a few soil cells.
    Withdraw,
    /// Dig the top soil row of a column: its run shrinks, its entry's row moves down.
    Dig(i64, u32),
    /// Soil over a column's run: the run grows, its entry's row moves up.
    Fill(i64, u32),
    /// Rock over a column's run: its entry goes.
    Rock(i64, u32),
}

fn receipts(rng: &mut Rng, n: usize, kind: Readback) -> Vec<u32> {
    let wet = match kind {
        Readback::Dense => n - n / 5,
        Readback::Half => n / 2,
        Readback::HalfPlusOne => n / 2 + 1,
        Readback::Sparse => 6,
    };
    let mut order: Vec<usize> = (0..n).collect();
    for i in (1..n).rev() {
        order.swap(i, rng.below(i as u64 + 1) as usize);
    }
    let mut got = vec![0u32; n];
    for &e in &order[..wet] {
        got[e] = 1 + rng.below(u64::from(ONE / 6)) as u32;
    }
    got
}

fn columns_of(table: &bridge::Infiltration, got: &[u32]) -> Vec<u32> {
    let plane = table.offsets.len() - 1;
    (0..plane as u32)
        .filter(|&c| (table.offsets[c as usize]..table.offsets[c as usize + 1]).any(|e| got[e as usize] > 0))
        .collect()
}

#[test]
fn gpu_leg_room_cache_is_the_full_calculation_across_dense_and_sparse_readbacks_and_edits() {
    use Between::*;
    use Readback::*;
    let mut rng = Rng(0x6C0_0002);
    let mut w = soil_world();
    let plane = 40 * 24;
    let mut table = bridge::infiltration(&mut w);
    let mut cache = RoomCache::default();
    let script: [(Readback, Between); 14] = [
        (Dense, Dig(5, 9)),
        (Sparse, Withdraw),
        (Dense, Fill(30, 17)),
        (Dense, Nothing),
        (Sparse, Rock(12, 3)),
        (Half, Withdraw),
        (Sparse, Nothing),
        (HalfPlusOne, Withdraw),
        (Sparse, Dig(39, 23)),
        (Dense, Withdraw),
        (Sparse, Nothing),
        (Sparse, Rock(0, 0)),
        (Dense, Fill(20, 12)),
        (Sparse, Nothing),
    ];
    let mut dense_notes = 0;
    for (tick, &(kind, between)) in script.iter().enumerate() {
        let threads = [1, 8, 3][tick % 3];
        // The leg's order: a table for the world as it stands, the rooms, then the tick.
        if !table.is_for(&w) {
            table = bridge::infiltration(&mut w);
        }
        cache.refresh(&w, &table, threads);
        let mut full = Vec::new();
        bridge::rooms_on(&w, &table, &mut full, 1);
        assert_eq!(cache.values(), &full[..], "tick {tick} ({kind:?} next, {threads} threads): the cached rooms left the full calculation");

        let got = receipts(&mut rng, table.len(), kind);
        let (_plan, pending) = bridge::begin(&mut w);
        let columns = match kind {
            Sparse => Some(columns_of(&table, &got)),
            _ => {
                cache.note_receipts(&got);
                dense_notes += 1;
                None
            }
        };
        let pore = w.pore_m3();
        bridge::finish_columns_on(&mut w, pending, &table, Outcome { got, ..Outcome::default() }, columns.as_deref(), threads);
        assert!(w.pore_m3() > pore, "fixture, tick {tick}: the soil took water");

        match between {
            Nothing => {}
            Withdraw => {
                // Row 3, the runs' top layer, which the receipts filled.
                let cells: Vec<(usize, f64)> = (0..12).map(|_| (3 * plane + rng.below(plane as u64) as usize, 0.04)).collect();
                let mut gave = Vec::new();
                w.withdraw_pores(&cells, &mut gave);
                assert!(gave.iter().any(|&g| g > 0.0), "fixture, tick {tick}: the plants drew water");
            }
            Dig(x, z) => {
                w.apply(Command::SetMaterial { x, y: 3, z, material: Material::Air });
            }
            Fill(x, z) => {
                w.apply(Command::SetMaterial { x, y: 4, z, material: Material::Soil });
            }
            Rock(x, z) => {
                w.apply(Command::SetMaterial { x, y: 4, z, material: Material::Rock });
            }
        }
    }
    assert!(dense_notes >= 6, "fixture: dense readbacks");
    // The tick after the script: one more refresh, nothing changed since the last settlement
    // but the settlement itself.
    if !table.is_for(&w) {
        table = bridge::infiltration(&mut w);
    }
    cache.refresh(&w, &table, 2);
    let mut full = Vec::new();
    bridge::rooms_on(&w, &table, &mut full, 1);
    assert_eq!(cache.values(), &full[..], "after the script: the cached rooms left the full calculation");
}
