//! WATER-CPU-TESTS, the independent pass on the GPU water's lighter CPU side, the parts that
//! need no device (`cubarium_voxel::water::gpu`, the bridge the GPU leg drives):
//!
//! - **the band scatter is exact and deterministic**: for random returned fills, band borders
//!   and the plane's first and last columns included, every thread count leaves the same world
//!   as the serial scatter, and each listed cell holds exactly the fill it was given;
//! - **soil settlement by changed columns equals settlement over every column** (the law: a
//!   column with nothing infiltrated settles nothing), with full buckets spilling into their
//!   neighbours, multi-run columns, and columns listed only because a neighbour changed;
//! - **the soil-room cache equals a full room calculation** after settlement and plant
//!   withdrawals, a few bricks or most of them at a time.
//!
//! Oracles: the serial scatter and a hand oracle (the listed cell holds `fraction(u)`, nothing
//! else moved, the wet set is the cells holding water); settlement over all columns (`finish`);
//! the full room calculation (`rooms_on`). Inputs come from a fixed SplitMix64 seed.

use cubarium_voxel::water::gpu::{self as bridge, Fills, Outcome, RoomCache, fraction, ONE};
use cubarium_voxel::water;
use cubarium_voxel::{Command, Config, Material, World};

/// SplitMix64: a fixed, dependency-free stream for the random inputs.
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
    fn shuffle<T>(&mut self, v: &mut [T]) {
        for i in (1..v.len()).rev() {
            v.swap(i, self.below(i as u64 + 1) as usize);
        }
    }
}

/// Closed and still: nothing in the config moves water by itself.
fn quiet(width: u32, depth: u32, height: u32) -> Config {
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

/// A random fill in units: dry, full, or anything between.
fn fill(rng: &mut Rng) -> u32 {
    match rng.below(10) {
        0..=3 => 0,
        4 => ONE,
        _ => 1 + rng.below(u64::from(ONE) - 1) as u32,
    }
}

// ------------------------------------------------------------------ the band scatter

/// What a scatter leaves: every fill's bits, the wet set, the bricks the journal marked.
#[derive(Debug, PartialEq)]
struct Scattered {
    free: Vec<u64>,
    wet: Vec<usize>,
    marked: Vec<(u32, u32, u32)>,
}

fn scattered(base: &World, fills: &Fills, threads: usize) -> Scattered {
    let mut w = base.clone();
    // A clone's journal is a new, unfitted channel: the tick's start fits it, as on the sim.
    water::begin(&mut w);
    let key = w.free_water_journal().key();
    fills.scatter(&mut w, threads);
    let v = w.view();
    let mut wet = Vec::new();
    assert!(v.wet_cells(&mut wet), "{threads} threads: the wet set is no longer trusted");
    wet.sort_unstable();
    let marked = w.free_water_journal().changes_since(key).expect("the journal answers").iter().collect();
    Scattered { free: v.free.iter().map(|f| f.to_bits()).collect(), wet, marked }
}

/// A world whose plane is past the pool's threshold (629 columns, odd, so the bands are
/// uneven) and taller than one wet-mask word, holding a random field put by the serial
/// scatter.
fn field(rng: &mut Rng) -> World {
    let mut w = World::empty(quiet(37, 17, 70));
    water::begin(&mut w);
    let cells = w.config().cells();
    let start: Vec<u32> = (0..cells).map(|_| fill(rng)).collect();
    Fills::All(start).scatter(&mut w, 1);
    w
}

const THREADS: [usize; 6] = [2, 3, 4, 5, 7, 16];

/// The columns that sit on either side of a band border for every thread count tried, and
/// the plane's first and last columns (where the flattened column index wraps a row).
fn border_columns(plane: usize, width: usize) -> Vec<usize> {
    let mut cols = vec![0, 1, plane - 1, plane - 2, width - 1, width];
    for t in THREADS {
        let band = plane.div_ceil(t);
        for k in 1..t {
            for c in [k * band - 1, k * band] {
                if c < plane {
                    cols.push(c);
                }
            }
        }
    }
    cols.sort_unstable();
    cols.dedup();
    cols
}

#[test]
fn water_lean_band_scatter_of_changed_cells_equals_the_serial_scatter_and_the_listed_fills() {
    let mut rng = Rng(0x5EED_0001);
    let base = field(&mut rng);
    let c = base.config().clone();
    let plane = (c.width * c.depth) as usize;
    let height = c.height as usize;
    let mut cols = border_columns(plane, c.width as usize);
    cols.extend((0..120).map(|_| rng.below(plane as u64) as usize));
    let mut cells = Vec::new();
    for &col in &cols {
        // The floor, the ceiling, either side of the first mask word's top, and a few more.
        let mut rows = vec![0, height - 1, 63, 64];
        rows.extend((0..4).map(|_| rng.below(height as u64) as usize));
        for y in rows {
            cells.push(y * plane + col);
        }
    }
    cells.sort_unstable();
    cells.dedup();
    rng.shuffle(&mut cells);
    let before = base.view().free.to_vec();
    let pairs: Vec<[u32; 2]> = cells
        .iter()
        .map(|&i| {
            // A quarter of the entries are written back unchanged, as the device lists every
            // cell a kernel touched.
            let u = if rng.below(4) == 0 { (before[i] * f64::from(ONE)).round() as u32 } else { fill(&mut rng) };
            [i as u32, u]
        })
        .collect();
    assert!(pairs.len() >= 512, "fixture: enough entries for the pooled scatter ({})", pairs.len());
    let fills = Fills::Cells(pairs.clone());
    let serial = scattered(&base, &fills, 1);

    // The hand oracle: each listed cell holds its fill; nothing else moved; wet is "holds water".
    let mut want = before.clone();
    for &[i, u] in &pairs {
        want[i as usize] = fraction(u);
    }
    let flips = pairs.iter().filter(|&&[i, u]| (before[i as usize] > 0.0) != (u > 0)).count();
    assert!(flips > 100, "fixture: cells turn wet and dry ({flips})");
    assert_eq!(serial.free, want.iter().map(|f| f.to_bits()).collect::<Vec<_>>(), "the serial scatter's fills");
    let wet: Vec<usize> = (0..want.len()).filter(|&i| want[i] > 0.0).collect();
    assert_eq!(serial.wet, wet, "the serial scatter's wet set");

    for threads in THREADS {
        let banded = scattered(&base, &fills, threads);
        assert_eq!(banded, serial, "{threads} threads: the banded scatter left the serial one");
        assert_eq!(scattered(&base, &fills, threads), banded, "{threads} threads: a second run differs");
    }
}

#[test]
fn water_lean_band_scatter_of_a_whole_field_equals_the_serial_scatter() {
    let mut rng = Rng(0x5EED_0002);
    let base = field(&mut rng);
    let next: Vec<u32> = (0..base.config().cells()).map(|_| fill(&mut rng)).collect();
    let fills = Fills::All(next.clone());
    let serial = scattered(&base, &fills, 1);
    assert_eq!(serial.free, next.iter().map(|&u| fraction(u).to_bits()).collect::<Vec<_>>());
    for threads in THREADS {
        assert_eq!(scattered(&base, &fills, threads), serial, "{threads} threads: the banded full scatter");
    }
}

// ------------------------------------------------------------------ soil settlement

/// Soil two rows deep over most columns, a few bare bedrock columns (no entry), and an
/// overhang every fifth column (a second soil run, so a column with two entries).
fn soiled(width: u32, depth: u32) -> World {
    let mut w = World::empty(quiet(width, depth, 10));
    for z in 0..depth {
        for x in 0..i64::from(width) {
            let k = x as u32 + z * width;
            if k % 11 == 6 {
                continue; // bedrock floor only
            }
            for y in 1..=2 {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
            if k % 5 == 2 {
                for y in 5..=6 {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
    }
    w
}

fn column_of(table: &bridge::Infiltration, e: usize) -> usize {
    table.offsets.partition_point(|&o| o as usize <= e) - 1
}

/// Settle `got` through `finish_columns` (`None`: every column) on a copy of `base`.
fn settled(base: &World, table: &bridge::Infiltration, got: &[u32], columns: Option<&[u32]>) -> World {
    let mut w = base.clone();
    let (_plan, pending) = bridge::begin(&mut w);
    let out = Outcome { got: got.to_vec(), ..Outcome::default() };
    bridge::finish_columns(&mut w, pending, table, out, columns);
    w
}

#[test]
fn water_dense_receipts_keep_spill_order_across_worker_boundaries() {
    let mut base = soiled(32, 17);
    let table = bridge::infiltration(&mut base);
    let got = vec![2 * ONE; table.len()];
    let serial = settled(&base, &table, &got, None);
    let (_, pending) = bridge::begin(&mut base);
    bridge::finish_columns_on(&mut base, pending, &table, Outcome { got, ..Outcome::default() }, None, 3);
    assert_eq!(base.save(), serial.save());
}

#[test]
fn water_lean_settling_only_changed_columns_equals_settling_every_column() {
    let mut rng = Rng(0x5EED_0003);
    let mut base = soiled(13, 7);
    let table = bridge::infiltration(&mut base);
    let plane = 13 * 7;
    let entries = table.len();
    let two = (0..plane).filter(|&c| table.offsets[c + 1] - table.offsets[c] == 2).count();
    assert!(two > 0 && entries > plane / 2, "fixture: {entries} entries, {two} two-entry columns");
    // Some entries take a little; some far more than their bucket's room, so the rest goes
    // back to the cell over it and, past a full cell, to the nearest void, a neighbour's.
    let mut got = vec![0u32; entries];
    for g in got.iter_mut() {
        *g = match rng.below(6) {
            0 | 1 => 0,
            2 | 3 => 1 + rng.below(u64::from(ONE / 4)) as u32,
            _ => ONE + rng.below(u64::from(2 * ONE)) as u32,
        };
    }
    let all = settled(&base, &table, &got, None);
    assert!(all.pore_m3() > base.pore_m3(), "fixture: the soil took water");
    assert!(all.view().free.iter().sum::<f64>() > 0.5, "fixture: full buckets sent water back");

    // The device's list: one cell per infiltrating entry (the cell over its run), and cells
    // of columns nothing infiltrated, listed only because a neighbour's water moved.
    let mut pairs = Vec::new();
    for (e, &g) in got.iter().enumerate() {
        let col = column_of(&table, e);
        if g > 0 {
            pairs.push([table.rows[e] * plane as u32 + col as u32, 0]);
        }
    }
    let quiet: Vec<usize> = (0..plane)
        .filter(|&c| (table.offsets[c] as usize..table.offsets[c + 1] as usize).all(|e| got[e] == 0))
        .collect();
    assert!(quiet.len() > 3, "fixture: columns with nothing infiltrated");
    for &c in &quiet {
        pairs.push([(3 + rng.below(4) as u32) * plane as u32 + c as u32, ONE / 2]);
    }
    rng.shuffle(&mut pairs);
    let listed = Fills::Cells(pairs).infiltration_columns(plane, &table, &got);
    assert!(listed.windows(2).all(|p| p[0] < p[1]), "the listed columns ascend, once each: {listed:?}");
    let by_cells = settled(&base, &table, &got, Some(&listed));
    assert_eq!(by_cells.save(), all.save(), "settling the listed columns left settling every column");

    // A whole-field readback has no list: the receipts name the columns.
    let receipts = Fills::All(Vec::new()).infiltration_columns(plane, &table, &got);
    let want: Vec<u32> = (0..plane as u32)
        .filter(|&c| (table.offsets[c as usize]..table.offsets[c as usize + 1]).any(|e| got[e as usize] > 0))
        .collect();
    assert_eq!(receipts, want, "the receipts' columns");
    let by_receipts = settled(&base, &table, &got, Some(&receipts));
    assert_eq!(by_receipts.save(), all.save(), "settling the receipts' columns left settling every column");
}

// ------------------------------------------------------------------ the soil-room cache

fn assert_rooms(cache: &mut RoomCache, w: &World, table: &bridge::Infiltration, threads: usize, what: &str) -> usize {
    let n = cache.refresh(w, table, threads);
    let mut dense = Vec::new();
    bridge::rooms_on(w, table, &mut dense, threads);
    assert_eq!(cache.values(), &dense[..], "{what}: the cached rooms left a full calculation");
    n
}

#[test]
fn water_lean_room_cache_follows_settlement_and_withdrawals() {
    let mut rng = Rng(0x5EED_0004);
    // 40 × 24 columns: 5 × 3 bricks of 8, so a few bricks dirty take the cache's own path.
    let mut w = soiled(40, 24);
    let table = bridge::infiltration(&mut w);
    let plane = 40 * 24;
    let mut cache = RoomCache::default();
    let start = assert_rooms(&mut cache, &w, &table, 4, "first");
    assert_eq!(start, table.len(), "the first refresh calculates every entry");
    let initial = cache.values().to_vec();

    // 1. Settlement into the entries of two columns in different bricks.
    let mut got = vec![0u32; table.len()];
    for col in [3usize, 17 * 40 + 35] {
        for e in table.offsets[col] as usize..table.offsets[col + 1] as usize {
            got[e] = ONE / 8;
        }
    }
    let (_p, pending) = bridge::begin(&mut w);
    bridge::finish_columns(&mut w, pending, &table, Outcome { got, ..Outcome::default() }, None);
    assert_rooms(&mut cache, &w, &table, 4, "after settling two columns");
    assert_ne!(cache.values(), &initial[..], "fixture: settlement changed some rooms");

    // 2. Settlement everywhere (most bricks dirty), then plant withdrawals from a few cells.
    let got: Vec<u32> = (0..table.len()).map(|_| rng.below(u64::from(ONE / 3)) as u32).collect();
    let (_p, pending) = bridge::begin(&mut w);
    bridge::finish_columns(&mut w, pending, &table, Outcome { got, ..Outcome::default() }, None);
    let wide = cache.values().to_vec();
    assert_rooms(&mut cache, &w, &table, 3, "after settling every column");
    assert_ne!(cache.values(), &wide[..], "fixture: wide settlement changed rooms");
    for round in 0..4 {
        let before = cache.values().to_vec();
        let cells: Vec<(usize, f64)> = (0..3)
            .map(|_| {
                let col = rng.below(plane as u64) as usize;
                (2 * plane + col, 0.05)
            })
            .collect();
        let mut gave = Vec::new();
        w.withdraw_pores(&cells, &mut gave);
        assert_rooms(&mut cache, &w, &table, 1 + round, &format!("withdrawal round {round}"));
        if gave.iter().any(|&g| g > 0.0) {
            assert_ne!(cache.values(), &before[..], "round {round}: a withdrawal changed no room");
        }
    }
    // 3. Nothing changed: nothing recalculated, and still the full calculation.
    assert_eq!(assert_rooms(&mut cache, &w, &table, 2, "unchanged"), 0, "an unchanged soil recalculated rooms");
}
