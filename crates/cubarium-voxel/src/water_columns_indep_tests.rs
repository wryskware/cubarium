//! **WATER-COLUMNS, the independent pass**: the rain's credit, the evaporation's draw and the
//! sky tops, now run by column bands across the water pool, are the one-loop water.
//!
//! The law under test: for any world and thread count, the water after rain, evaporation or
//! a whole tick is the bits the one loop over every column gives, in column order. The
//! oracles here are written from the rules' meaning, not from the banded code:
//!
//! - **where rain lands** (`sky_cell_at`'s contract): walk a column down from the ceiling; the
//!   first wet cell takes the rain while it has room, the cell above it when it is brim-full;
//!   the first solid cell passes the rain to the cell above it; a column with neither lands
//!   on row 0; nothing when that cell would be above the ceiling;
//! - **where evaporation draws** (`open_water_at`): the same walk's first wet cell, none
//!   when a solid comes first (water under a roof is not in the sky's run);
//! - **a cell's fill and draw** (`AddWater`'s "clipped to its remaining void space"):
//!   `after = min(before + vol / unit, 1)`, moved `= (after - before) * unit`, and the mirror;
//! - **the ledger**: each pass's sum folded column by column from zero, in column order;
//! - **the closed budget's rain** (`deliver_sky`'s doc): reserve, spread evenly over the sky
//!   cells in up to four rounds of `left / cells`, refund what was refused to its store.
//!
//! The world shapes put columns on both sides of every band boundary ([`SKY_BAND`]) and run
//! one, two and three mask words a column. The row masks keep each column's words
//! contiguous (`CellSet::reset_columns`: word `col * words + y / MASK_ROWS`), so no word
//! is ever shared by two columns, let alone two bands: the boundary case is the last column
//! of one band and the first of the next, which every shape with a second band has.

use super::*;
use crate::Command;

/// Thread counts: serial, the pool, an odd count, more threads than any shape has bands.
const THREADS: [usize; 5] = [1, 2, 3, 8, 16];

/// A world of 1 m cells over the bedrock floor `World::empty` lays, open budget, with no
/// rain or evaporation until a test sets them.
fn world(width: u32, depth: u32, height: u32) -> World {
    World::empty(Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        seed: 11,
        ..Config::default()
    })
}

/// What stands in one column (rows from 1, above the bedrock row 0).
#[derive(Clone, Copy, Debug)]
enum Col {
    Dry,
    /// A film of this many cells at row 1.
    Film(f64),
    /// Rows `1..=k` brim-full and row `k + 1` at the fraction.
    Stack(u32, f64),
    /// Row 1 holding one cell less 2^-30: a target with next to no room.
    NearFull,
    /// Rock at row `r` with half a cell of water under it at row 1.
    Roof(u32),
    /// Rock at row `r` with a film on it at row `r + 1`.
    RoofFilm(u32, f64),
    /// Rock at the top row.
    Capped,
    /// Water brim-full from row 1 to the ceiling.
    Packed,
}

fn mix(col: usize) -> u64 {
    ((col as u64 + 1).wrapping_mul(0x9E37_79B9_7F4A_7C15)) >> 29
}

/// The column kinds a shape gets: hashed, but with the columns either side of every band
/// boundary chosen to cross mask words where the height allows.
fn kind(col: usize, plane: usize, height: u32) -> Col {
    let h = height;
    let m = MASK_ROWS as u32;
    let b = col % SKY_BAND;
    if plane > SKY_BAND && col > 0 {
        if b == SKY_BAND - 1 {
            // Brim-full at row 127: rain lands at row 128, the next mask word.
            return if h > m + 1 { Col::Stack(m - 2, 1.0) } else { Col::Stack(0, 1.0) };
        }
        if b == 0 {
            // The surface at row 128, the second word's first bit.
            return if h > m + 1 { Col::Stack(m - 1, 0.25) } else { Col::Film(0.25) };
        }
        if b == 1 && h > 2 * m + 1 {
            // The surface in the third word.
            return Col::Stack(2 * m - 1, 0.5);
        }
    }
    let r = mix(col);
    let frac = 0.05 + (r % 17) as f64 * 0.05; // 0.05 ..= 0.85
    let k = |most: u32| 1 + (r / 7 % u64::from(most.max(1))) as u32;
    let kind = match r % 9 {
        0 => Col::Dry,
        1 => Col::Film(frac),
        2 => Col::Stack(0, 1.0),
        3 => Col::NearFull,
        4 if h >= 4 => Col::Stack(k((h - 3).min(5)), frac),
        5 if h >= 3 => Col::Roof(1 + k((h - 2).min(5))),
        6 if h >= 4 => Col::RoofFilm(1 + k((h - 3).min(5)), frac),
        7 => Col::Capped,
        8 if h <= 8 => Col::Packed,
        _ => Col::Film(frac),
    };
    kind
}

fn lay(w: &mut World, col: usize, kind: Col) {
    let width = w.config.width as usize;
    let h = w.config.height;
    let (x, z) = ((col % width) as i64, (col / width) as u32);
    let water = |w: &mut World, y: u32, v: f64| {
        assert!(y < h);
        let got = w.apply(Command::AddWater { x, y, z, volume_m3: v });
        assert_eq!(got.to_bits(), v.to_bits(), "setup: AddWater at ({x}, {y}, {z}) took {got} of {v}");
    };
    let rock = |w: &mut World, y: u32| {
        w.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
    };
    match kind {
        Col::Dry => {}
        Col::Film(f) => water(w, 1, f),
        Col::Stack(k, f) => {
            assert!(k + 1 < h, "setup: a stack of {k} rows does not fit {h}");
            for y in 1..=k {
                water(w, y, 1.0);
            }
            water(w, k + 1, f);
        }
        Col::NearFull => water(w, 1, 1.0 - (-30f64).exp2()),
        Col::Roof(r) => {
            rock(w, r);
            water(w, 1, 0.5);
        }
        Col::RoofFilm(r, f) => {
            rock(w, r);
            water(w, r + 1, f);
        }
        Col::Capped => rock(w, h - 1),
        Col::Packed => {
            for y in 1..h {
                water(w, y, 1.0);
            }
        }
    }
}

/// A `width` × `depth` × `height` world laid out by [`kind`], its sets and journal built.
fn laid(width: u32, depth: u32, height: u32) -> World {
    let mut w = world(width, depth, height);
    let plane = (width * depth) as usize;
    for col in 0..plane {
        lay(&mut w, col, kind(col, plane, height));
    }
    begin(&mut w);
    w
}

/// The shapes: under one band; exactly one band; a single row one column past the boundary;
/// one cell wide with three mask words; three bands, the last short; under the pool's floor.
/// Heights 2, 3 and 5 are one mask word, 129 two, 257 three.
const SHAPES: [(u32, u32, u32); 6] = [(40, 25, 3), (64, 32, 129), (2049, 1, 2), (1, 2049, 257), (61, 70, 5), (8, 4, 2)];

fn plane(w: &World) -> usize {
    w.config.width as usize * w.config.depth as usize
}

/// The rain's cell in column `col`, by walking down from the ceiling.
fn rain_cell(w: &World, col: usize) -> Option<usize> {
    let (p, h) = (plane(w), w.config.height as usize);
    for y in (0..h).rev() {
        let i = y * p + col;
        if w.material[i].is_solid() {
            return (y + 1 < h).then_some(i + p);
        }
        if w.free[i] > 0.0 {
            return if w.free[i] >= 1.0 { (y + 1 < h).then_some(i + p) } else { Some(i) };
        }
    }
    Some(col)
}

/// The evaporation's cell in column `col`: the first wet cell the walk meets before a solid.
fn surface_cell(w: &World, col: usize) -> Option<usize> {
    let (p, h) = (plane(w), w.config.height as usize);
    for y in (0..h).rev() {
        let i = y * p + col;
        if w.material[i].is_solid() {
            return None;
        }
        if w.free[i] > 0.0 {
            return Some(i);
        }
    }
    None
}

fn filled(before: f64, vol: f64, unit: f64) -> (f64, f64) {
    let after = (before + vol / unit).min(1.0);
    (after, (after - before).max(0.0) * unit)
}

fn drained(before: f64, vol: f64, unit: f64) -> (f64, f64) {
    let after = (before - vol / unit).max(0.0);
    (after, (before - after).max(0.0) * unit)
}

/// One credit round of `vol` on every cell of `targets`, in order, into `free`: the sum
/// folded from zero in that order.
fn credit_round(free: &mut [f64], targets: &[usize], vol: f64, unit: f64) -> f64 {
    let mut sum = 0.0;
    for &i in targets {
        let (after, moved) = filled(free[i], vol, unit);
        free[i] = after;
        sum += moved;
    }
    sum
}

/// Every column's rain cell, in column order.
fn rain_cells(w: &World) -> Vec<usize> {
    (0..plane(w)).filter_map(|c| rain_cell(w, c)).collect()
}

/// `got` holds the water `want`: every cell's bits, the wet set (members and count), and a
/// journal that marked since `key` exactly the bricks a [`FreeWater::set`] of every changed
/// cell would have marked (`before` is the water at `key`).
fn holds(got: &World, want: &[f64], before: &[f64], key: (u64, u64), what: &str) {
    let c = &got.config;
    if let Some(i) = (0..want.len()).find(|&i| got.free[i].to_bits() != want[i].to_bits()) {
        let (x, y, z) = c.coords(i);
        panic!("{what}: cell ({x}, {y}, {z}) holds {:e}, the one loop gives {:e}", got.free[i], want[i]);
    }
    let wet: Vec<usize> = (0..want.len()).filter(|&i| want[i] > 0.0).collect();
    assert!(got.wet.members() == wet, "{what}: the wet set is not the cells holding water");
    assert_eq!(got.wet.len(), wet.len(), "{what}: the wet set's count");
    let marked: Vec<_> = got.free.journal().changes_since(key).expect("the journal keeps its key").iter().collect();
    let k1 = got.free.journal().key();
    for i in (0..want.len()).filter(|&i| before[i].to_bits() != want[i].to_bits()) {
        got.free.journal().mark_cell(i);
    }
    let expected: Vec<_> = got.free.journal().changes_since(k1).expect("the journal keeps its key").iter().collect();
    assert!(marked == expected, "{what}: the journal marked {} bricks where the changed cells make {}", marked.len(), expected.len());
}

/// Set `cfg`'s rate so that a tick's `rate · DT · cell_area` is `cells` of a 1 m cell.
fn rate_for(w: &World, cells: f64) -> f64 {
    cells * w.config.voxel_volume() / (DT * w.config.cell_area())
}

// ------------------------------------------------------------------------- the passes

/// The open budget's prescribed rain lands one share on every column's rain cell, booked in
/// column order: the same water, wet set, journal and `rain_in` bits on every shape and
/// thread count. A share of 1/1000 cell lands whole everywhere; one of 0.7 is refused in
/// part by every film above 0.3 and the near-full cells.
#[test]
fn prescribed_rain_by_bands_is_the_column_walk_on_every_shape() {
    for (width, depth, height) in SHAPES {
        let w0 = laid(width, depth, height);
        let p = plane(&w0);
        if p > SKY_BAND {
            assert!(pooled(p, 2), "{p} columns must run on the pool");
        }
        for cells in [1e-3, 0.7] {
            let mut w = w0.clone();
            w.config.rain_m_per_s = rate_for(&w, cells);
            let per_column = w.config.rain_m_per_s * DT * w.config.cell_area();
            let targets = rain_cells(&w);
            assert!(targets.len() < p, "{width}x{depth}x{height}: some column must have no rain cell");
            let mut want = w.free.to_vec();
            let sum = credit_round(&mut want, &targets, per_column, w.config.voxel_volume());
            if cells > 0.5 {
                let refused = targets.iter().filter(|&&i| want[i] - w.free[i] < 0.5).count();
                assert!(refused > 0, "{width}x{depth}x{height}: no cell refused the rain");
            }
            let rain_in = w.ledger.rain_in;
            for threads in THREADS {
                let mut got = w.clone();
                begin(&mut got);
                let key = got.free.journal().key();
                let before = got.free.to_vec();
                prescribed_rain(&mut got, threads);
                let what = format!("{width}x{depth}x{height}, {cells} cells of rain on {threads} threads");
                holds(&got, &want, &before, key, &what);
                assert_eq!(got.ledger.rain_in.to_bits(), (rain_in + sum).to_bits(), "{what}: rain_in");
            }
        }
    }
}

/// Evaporation draws one share off every column's open surface, booked in column order;
/// water under a roof is not drawn. A draw of 0.3 cells dries the thinner films out of the
/// wet set.
#[test]
fn evaporation_by_bands_is_the_column_walk_on_every_shape() {
    for (width, depth, height) in SHAPES {
        let w0 = laid(width, depth, height);
        assert!(!w0.water_sleep.state.any_asleep());
        for cells in [1e-3, 0.3] {
            let mut w = w0.clone();
            w.config.evaporation_m_per_s = rate_for(&w, cells);
            let per_column = w.config.evaporation_m_per_s * DT * w.config.cell_area();
            let unit = w.config.voxel_volume();
            let mut want = w.free.to_vec();
            let mut sum = 0.0;
            for col in 0..plane(&w) {
                if let Some(i) = surface_cell(&w, col) {
                    let (after, moved) = drained(want[i], per_column, unit);
                    want[i] = after;
                    sum += moved;
                }
            }
            if cells > 0.2 {
                let dried = (0..want.len()).filter(|&i| w.free[i] > 0.0 && want[i] == 0.0).count();
                assert!(dried > 0, "{width}x{depth}x{height}: no film dried");
            }
            let out = w.ledger.evaporation_out;
            for threads in THREADS {
                let mut got = w.clone();
                begin(&mut got);
                let key = got.free.journal().key();
                let before = got.free.to_vec();
                evaporate_with(&mut got, threads);
                let what = format!("{width}x{depth}x{height}, {cells} cells of evaporation on {threads} threads");
                holds(&got, &want, &before, key, &what);
                assert_eq!(got.ledger.evaporation_out.to_bits(), (out + sum).to_bits(), "{what}: evaporation_out");
            }
        }
    }
}

/// The closed budget's rain: `vapour` m³ aloft, an event of `cells` a column. Reserve the
/// event's volume off the vapour, spread it over the rain cells in up to four even rounds,
/// refund the rest to the vapour. Returns the water, the credited sum and the rounds run.
fn delivered(w: &World, cells: f64) -> (Vec<f64>, f64, usize) {
    let targets = rain_cells(w);
    let n = targets.len();
    let per_column = rate_for(w, cells) * DT * w.config.cell_area();
    let reserved = per_column * n as f64;
    let mut free = w.free.to_vec();
    let (mut left, mut credited, mut rounds) = (reserved, 0.0, 0);
    for _ in 0..4 {
        let share = left / n as f64;
        if share <= 0.0 {
            break;
        }
        rounds += 1;
        let taken = credit_round(&mut free, &targets, share, w.config.voxel_volume());
        credited += taken;
        left -= taken;
        if taken <= 0.0 || left <= 1e-15 {
            break;
        }
    }
    (free, credited, rounds)
}

/// Several credit rounds, the refund when every cell refuses, and when only some do: the
/// water, the wet set, `rain_in`, and the vapour store back to the bit at every thread count.
#[test]
fn closed_rain_rounds_and_refunds_are_the_rule_at_every_thread_count() {
    let (width, depth, height) = (61u32, 70u32, 5u32);
    let mixed = laid(width, depth, height);
    let mut full = world(width, depth, height);
    for col in 0..(width * depth) as usize {
        lay(&mut full, col, Col::NearFull);
    }
    begin(&mut full);
    for (name, w0, cells) in [("every cell refuses", full, 0.5), ("some cells refuse", mixed, 0.6)] {
        let mut w = w0;
        let vapour = 1.0e5;
        w.atmosphere_m3 = vapour;
        w.cloud_m3 = 0.0;
        let (want, credited, rounds) = delivered(&w, cells);
        let n = rain_cells(&w).len() as f64;
        let reserved = rate_for(&w, cells) * DT * w.config.cell_area() * n;
        assert!(rounds >= 2, "{name}: the credit must take several rounds, took {rounds}");
        assert!(reserved - credited > 0.0, "{name}: nothing was refused");
        if name == "every cell refuses" {
            assert!(credited < 1e-6 * reserved, "{name}: the cells took {credited} of {reserved}");
        }
        let atmosphere = (vapour - reserved) + (reserved - credited);
        for threads in THREADS {
            let mut got = w.clone();
            begin(&mut got);
            let key = got.free.journal().key();
            let before = got.free.to_vec();
            let rate = rate_for(&got, cells);
            let fell = deliver_sky_on(&mut got, rate, 0.0, threads);
            let what = format!("{name} on {threads} threads");
            holds(&got, &want, &before, key, &what);
            assert_eq!(got.ledger.rain_in.to_bits(), credited.to_bits(), "{what}: rain_in");
            assert_eq!(fell.event_m3.to_bits(), credited.to_bits(), "{what}: what fell");
            assert_eq!(got.atmosphere_m3.to_bits(), atmosphere.to_bits(), "{what}: the refund to the vapour");
        }
    }
}

#[test]
fn gpu_rain_reserves_for_columns_with_room_under_the_sky() {
    let mut w = world(5, 2, 4);
    lay(&mut w, 1, Col::Capped);
    lay(&mut w, 2, Col::Packed);
    lay(&mut w, 3, Col::Stack(2, 0.5));
    lay(&mut w, 4, Col::Roof(2));
    w.atmosphere_m3 = 20.0;
    w.sky_capture = Some(gpu::SkyCapture::default());
    let rate = rate_for(&w, 0.5);
    deliver_sky_on(&mut w, rate, 0.0, 1);
    assert_eq!(w.sky_capture.unwrap().reserved_m3, 8.0 * 0.5);
}

/// With no rain cell anywhere — every column roofed at the ceiling, or packed with water to
/// it — nothing is reserved and nothing moves.
#[test]
fn closed_rain_with_no_rain_cell_moves_nothing() {
    for kind in [Col::Capped, Col::Packed] {
        let mut w = world(64, 33, 4);
        for col in 0..64 * 33 {
            lay(&mut w, col, kind);
        }
        begin(&mut w);
        w.atmosphere_m3 = 100.0;
        assert!(rain_cells(&w).is_empty());
        for threads in THREADS {
            let mut got = w.clone();
            let rate = rate_for(&got, 0.5);
            let fell = deliver_sky_on(&mut got, rate, 1.0, threads);
            assert_eq!(fell, Fell::default(), "{kind:?} on {threads} threads");
            assert!(got == w, "{kind:?} on {threads} threads: the world changed");
            assert_eq!(got.atmosphere_m3.to_bits(), w.atmosphere_m3.to_bits());
        }
    }
}

/// Evaporation over a sleeping lake: each column's draw (what it took off its surface cell,
/// and whether that was the whole draw) is what the sleeping anchors are discounted by. The
/// lake spans the band boundary, with roofed columns (no surface, so their neighbours are
/// not level) and a draw that empties every open cell.
#[test]
fn evaporation_over_a_sleeping_lake_moves_the_anchors_as_the_one_loop() {
    let (width, depth, height) = (64u32, 33u32, 4u32);
    let mut w = world(width, depth, height);
    let p = (width * depth) as usize;
    for col in 0..p {
        lay(&mut w, col, if mix(col) % 11 == 0 { Col::Roof(2) } else { Col::Film(0.5) });
    }
    let mut sleep = w.config.water_sleep;
    sleep.enabled = true;
    w.set_water_sleep(sleep);
    for _ in 0..40 {
        if w.water_sleep.state.any_asleep() {
            break;
        }
        w.step_with(1);
    }
    assert!(w.water_sleep.state.any_asleep(), "the lake never slept");
    let asleep = |w: &World| (0..p).filter(|&c| w.water_sleep.state.is_asleep(c)).collect::<Vec<_>>();
    let edge = [SKY_BAND - 1, SKY_BAND];
    assert!(edge.iter().all(|c| asleep(&w).contains(c)), "the band boundary's columns must sleep");
    let anchors = |w: &World| -> Vec<u64> {
        let v = w.water_sleep.state.fall_view(&sleep_params(&w.config)).expect("asleep");
        v.anchor.iter().map(|a| a.to_bits()).collect()
    };
    let (mut discounted, mut dried) = (false, false);
    for cells in [1e-3, 0.6] {
        let mut w = w.clone();
        w.config.evaporation_m_per_s = rate_for(&w, cells);
        begin(&mut w);
        // The oracle: the draws by the walk, then the sleeping rule on them.
        let mut oracle = w.clone();
        let per_column = w.config.evaporation_m_per_s * DT * w.config.cell_area();
        let unit = w.config.voxel_volume();
        let mut drawn = vec![(0.0, false); p];
        let mut sum = 0.0;
        for col in 0..p {
            if let Some(i) = surface_cell(&w, col) {
                let before = oracle.free[i];
                let (after, moved) = drained(before, per_column, unit);
                oracle.free.set(i, after);
                oracle.wet.set(i, after > 0.0);
                drawn[col] = ((before - after), after > 0.0);
                sum += moved;
            }
        }
        uniform_draw(&mut oracle, &drawn);
        let want = oracle.free.to_vec();
        discounted |= anchors(&oracle) != anchors(&w);
        dried |= oracle.wet.len() < w.wet.len();
        for threads in THREADS {
            let mut got = w.clone();
            begin(&mut got);
            let key = got.free.journal().key();
            let before = got.free.to_vec();
            evaporate_with(&mut got, threads);
            let what = format!("{cells} cells off the sleeping lake on {threads} threads");
            holds(&got, &want, &before, key, &what);
            assert!(anchors(&got) == anchors(&oracle), "{what}: the sleeping anchors");
            assert_eq!(asleep(&got), asleep(&oracle), "{what}: who sleeps");
            assert_eq!(got.ledger.evaporation_out.to_bits(), (w.ledger.evaporation_out + sum).to_bits(), "{what}: evaporation_out");
        }
    }
    assert!(discounted && dried, "the uniform draw ({discounted}) and a drying draw ({dried}) must both be exercised");
}

// ------------------------------------------------------------------------ whole ticks

/// The open budget through `World::step_with`, outlet open: the first tick's `rain_in` is the
/// column walk's credit at every thread count, and 50 ticks later the saved bytes agree.
#[test]
fn open_budget_ticks_rain_the_column_walk_and_agree_across_threads() {
    let mut w = laid(61, 70, 5);
    w.config.rain_m_per_s = rate_for(&w, 0.7);
    w.config.evaporation_m_per_s = rate_for(&w, 1e-3);
    w.set_outlet_cell(Some((3, 1, 3)));
    w.apply(Command::SetOutlet { open: true });
    let per_column = w.config.rain_m_per_s * DT * w.config.cell_area();
    let mut want = w.free.to_vec();
    let sum = credit_round(&mut want, &rain_cells(&w), per_column, w.config.voxel_volume());
    let rain_in = w.ledger.rain_in;
    let mut saves = Vec::new();
    for threads in THREADS {
        let mut got = w.clone();
        got.step_with(threads);
        assert_eq!(got.ledger.rain_in.to_bits(), (rain_in + sum).to_bits(), "{threads} threads: the first tick's rain_in");
        for _ in 1..50 {
            got.step_with(threads);
        }
        assert!(got.ledger.outlet_out > 0.0, "{threads} threads: the outlet took nothing");
        saves.push((threads, got.save()));
    }
    for (threads, bytes) in &saves[1..] {
        assert!(*bytes == saves[0].1, "{threads} threads: the saved world differs from 1 thread's after 50 ticks");
    }
}

/// The closed budget in a forced downpour over sleeping water, outlet open: 50 ticks give the
/// same saved bytes on every thread count.
#[test]
fn closed_budget_downpour_ticks_agree_across_threads() {
    let mut w = World::empty(Config {
        width: 61,
        depth: 70,
        height: 5,
        voxel_m: 1.0,
        closed_water_budget: true,
        initial_atmosphere_m3: 4000.0,
        evaporation_m_per_s: 0.0,
        seed: 5,
        ..Config::default()
    });
    let p = 61 * 70;
    for col in 0..p {
        lay(&mut w, col, kind(col, p, 5));
    }
    w.config.evaporation_m_per_s = rate_for(&w, 1e-3);
    // An event rains its mode's multiple of this rate.
    w.config.rain_m_per_s = rate_for(&w, 0.02);
    w.set_outlet_cell(Some((3, 1, 3)));
    w.apply(Command::SetOutlet { open: true });
    begin(&mut w);
    assert!(w.force_rain(crate::weather::RainMode::Downpour), "the downpour must start");
    let start = (w.ledger.rain_in, w.ledger.evaporation_out);
    let mut saves = Vec::new();
    for threads in THREADS {
        let mut got = w.clone();
        for _ in 0..50 {
            got.step_with(threads);
        }
        assert!(got.ledger.rain_in > start.0, "{threads} threads: no rain fell");
        assert!(got.ledger.evaporation_out > start.1, "{threads} threads: nothing evaporated");
        saves.push((threads, got.save()));
    }
    for (threads, bytes) in &saves[1..] {
        assert!(*bytes == saves[0].1, "{threads} threads: the saved world differs from 1 thread's after 50 ticks");
    }
}

// ------------------------------------------- GPU-LEG-TESTS: the GPU route's CPU bookkeeping
//
// The oracles below are written from the old code's meaning (main before GPU-LEG), not from
// the new code: the rain plan's count is the number of old landing cells ([`rain_cell`], the
// `sky_cell_at` contract above, cross-checked against the CPU route's own `sky_cell_bands`);
// settling the GPU's infiltration receipts is the serial walk over columns in ascending order,
// each receipt into its run's top layer through `Soil::add` (which marks the journal from the
// run's own column), what the bucket refused back to the cell over it, past a full cell to
// the nearest void.

/// The closed budget's reservation on the GPU route for an event of `cells` a column, with
/// `vapour` aloft, `cloud` in the cloud store and `own` of the cloud's own rain: what the
/// capture reserved, what the stores lost, and what [`deliver_sky_on`] says fell.
fn gpu_reserved(base: &World, cells: f64, vapour: f64, cloud: f64, own: f64) -> (f64, f64, Fell) {
    let mut w = base.clone();
    begin(&mut w);
    w.atmosphere_m3 = vapour;
    w.cloud_m3 = cloud;
    w.sky_capture = Some(gpu::SkyCapture::default());
    let rate = rate_for(&w, cells);
    let free = w.free.to_vec();
    let fell = deliver_sky_on(&mut w, rate, own, 1);
    assert!(w.free.iter().zip(&free).all(|(a, b)| a.to_bits() == b.to_bits()), "the GPU route's plan placed water on the CPU");
    let lost = (vapour - w.atmosphere_m3) + (cloud - w.cloud_m3);
    (w.sky_capture.take().expect("the capture stays").reserved_m3, lost, fell)
}

/// What the doc's rule reserves for `n` rain cells: the cloud's own rain out of the cloud,
/// the event's out of what cloud is left, then the vapour.
fn rule_reserved(w: &World, n: usize, cells: f64, vapour: f64, cloud: f64, own: f64) -> f64 {
    let per_column = rate_for(w, cells) * DT * w.config.cell_area();
    let own = own.min(cloud);
    let event = per_column * n as f64;
    let event_cloud = event.min(cloud - own);
    let event_vapour = (event - event_cloud).min(vapour);
    own + event_cloud + event_vapour
}

fn close(a: f64, b: f64) -> bool {
    // Relative 1e-12: far below one column's share (1/n of the total for n < 1e6).
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1e-300)
}

/// a897c94e5 counts air ceilings with room instead of building the landing lists. On every
/// shape (roofs at the ceiling, columns packed to it, brim-full stacks under a dry ceiling,
/// films, near-full cells, the plane's first and last columns, band and mask-word borders),
/// with plenty of vapour, too little, and a cloud, the reservation is the doc's rule over the
/// old landing cells, the stores lose exactly it, and the cloud's rate is spread over them.
#[test]
fn gpu_leg_rain_plan_reserves_for_exactly_the_old_landing_cells() {
    let mut shapes: Vec<World> = SHAPES.iter().map(|&(w, d, h)| laid(w, d, h)).collect();
    // Every column dry (a target in every column) and every column roofed (none).
    shapes.push(world(65, 3, 4));
    let mut capped = world(65, 3, 4);
    for col in 0..65 * 3 {
        lay(&mut capped, col, Col::Capped);
    }
    shapes.push(capped);
    for base in &mut shapes {
        begin(base);
        let n = rain_cells(base).len();
        let p = plane(base);
        let cpu: usize = sky_cell_bands(base, 1).iter().map(Vec::len).sum();
        assert_eq!(cpu, n, "oracle: the CPU route's landing lists are the column walk ({p} columns)");
        let demand = rate_for(base, 0.5) * DT * base.config.cell_area() * n as f64;
        for (vapour, cloud, own) in [(1.0e9, 0.0, 0.0), (0.37 * demand, 0.0, 0.0), (1.0e9, 0.25 * demand, 0.1 * demand)] {
            let what = format!("{p} columns, {n} rain cells, vapour {vapour:e}, cloud {cloud:e}");
            let (reserved, lost, fell) = gpu_reserved(base, 0.5, vapour, cloud, own);
            if n == 0 {
                assert_eq!(fell, Fell::default(), "{what}: no rain cell, nothing falls");
                assert_eq!(reserved, 0.0, "{what}: nothing reserved");
                assert_eq!(lost, 0.0, "{what}: the stores untouched");
                continue;
            }
            let want = rule_reserved(base, n, 0.5, vapour, cloud, own);
            assert!(close(reserved, want), "{what}: reserved {reserved:e}, the old landing cells give {want:e}");
            // The stores' loss is a difference of large numbers: allow their last bits.
            let slack = 4.0 * f64::EPSILON * (vapour + cloud);
            assert!((lost - want).abs() <= slack + 1e-12 * want, "{what}: the stores lost {lost:e} for a reservation of {want:e}");
            if own > 0.0 {
                let rate = own / (DT * n as f64 * base.config.cell_area());
                assert!(close(fell.cloud_m_per_s, rate), "{what}: the cloud's rate {:e}, want {rate:e}", fell.cloud_m_per_s);
            }
        }
    }
}

/// One infiltration entry as the table's builder defines it: column, the soil run under the
/// cell, and that cell's row.
fn entries_of(w: &World) -> Vec<(usize, usize, usize)> {
    let p = plane(w);
    let h = w.config.height as usize;
    let mut out = Vec::new();
    for col in 0..p {
        for r in w.soil.col_range(w.soil.soil_col(col)) {
            let run = w.soil.run(r);
            let y = usize::from(run.hi) + 1;
            if w.config.materials.permeability_per_s(run.material) <= 0.0 || y >= h || w.material[y * p + col].is_solid() {
                continue;
            }
            out.push((col, r, y));
        }
    }
    out
}

/// What a settlement leaves: the save, the soil's and the free water's journal marks.
#[derive(Debug, PartialEq)]
struct Settled {
    save: Vec<u8>,
    soil_marks: Vec<(u32, u32, u32)>,
    free_marks: Vec<(u32, u32, u32)>,
}

fn marks_since(j: &crate::water_journal::WaterJournal, key: (u64, u64)) -> Vec<(u32, u32, u32)> {
    let mut v: Vec<_> = j.changes_since(key).expect("the journal keeps its key").iter().collect();
    v.sort_unstable();
    v
}

/// The package's route: `finish_columns_on` with `columns` on `threads`.
fn settle_new(base: &World, table: &gpu::Infiltration, got: &[u32], columns: Option<&[u32]>, threads: usize) -> Settled {
    let mut w = base.clone();
    let (_plan, pending) = gpu::begin(&mut w);
    let keys = (w.soil.journal().key(), w.free.journal().key());
    let out = gpu::Outcome { got: got.to_vec(), ..gpu::Outcome::default() };
    gpu::finish_columns_on(&mut w, pending, table, out, columns, threads);
    Settled { save: w.save(), soil_marks: marks_since(w.soil.journal(), keys.0), free_marks: marks_since(w.free.journal(), keys.1) }
}

/// The old meaning, serially: the tick's end with no receipt, then every receipt in column
/// order through `Soil::add`, the refusal back to the cell, past it to the nearest void.
/// Also returns how many refunds spilled and whether a spill reached another worker's chunk
/// (`BUCKET_GRAIN` columns), so the fixtures can show they exercise it.
fn settle_reference(base: &World, entries: &[(usize, usize, usize)], got: &[u32]) -> (Settled, usize, bool) {
    let mut w = base.clone();
    let (_plan, pending) = gpu::begin(&mut w);
    let keys = (w.soil.journal().key(), w.free.journal().key());
    let table = gpu::infiltration(&mut w.clone());
    gpu::finish_columns_on(&mut w, pending, &table, gpu::Outcome::default(), None, 1);
    let p = plane(&w);
    let unit = voxel(&w) / f64::from(gpu::ONE);
    let mats = w.config.materials;
    let (mut spills, mut crossed) = (0, false);
    for (e, &(col, run, y)) in entries.iter().enumerate() {
        if got[e] == 0 {
            continue;
        }
        let v = f64::from(got[e]) * unit;
        let back = v - w.soil.add(&mats, run, 0, v);
        if back > 0.0 {
            let i = y * p + col;
            let put = add_free(&mut w, i, back);
            if back - put > 0.0 {
                spills += 1;
                let before = w.free.to_vec();
                spill_to_nearest_void(&mut w, i, back - put);
                crossed |= (0..before.len()).any(|j| before[j] != w.free[j] && (j % p) / BUCKET_GRAIN != col / BUCKET_GRAIN);
            }
        }
    }
    let s = Settled { save: w.save(), soil_marks: marks_since(w.soil.journal(), keys.0), free_marks: marks_since(w.free.journal(), keys.1) };
    (s, spills, crossed)
}

/// 32 × 17 columns (544: the pool's floor is 512, so three workers' chunks of 256 columns,
/// the borders between rows z = 7 / 8 and z = 15 / 16), 10 rows. Soil at rows 1..=2 except
/// bare columns; a second soil run at rows 5..=6 over every seventh column; a block of
/// columns across the first chunk border holding brim-full water at rows 3 and 4 (refunds
/// spill, and spill again); every ninth column's top soil layer already full (the whole
/// receipt comes back).
fn spill_world() -> World {
    let (width, depth) = (32u32, 17u32);
    let mut w = World::empty(Config {
        width,
        depth,
        height: 10,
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
    });
    for z in 0..depth {
        for x in 0..i64::from(width) {
            let k = x as u32 + z * width;
            if k % 13 == 6 {
                continue;
            }
            for y in 1..=2 {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
            if k % 7 == 3 {
                for y in 5..=6 {
                    w.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
                }
            }
        }
    }
    for z in 6..=9 {
        for x in 4..28i64 {
            // One dry cell inside the block: many refunds spill into the same column.
            if (x, z) == (16, 8) {
                continue;
            }
            for y in [3, 4] {
                if !w.material[(y as usize * (width * depth) as usize) + (z * width) as usize + x as usize].is_solid() {
                    w.apply(Command::AddWater { x, y, z, volume_m3: 1.0 });
                }
            }
        }
    }
    begin(&mut w);
    let mats = w.config.materials;
    for (col, run, _) in entries_of(&w) {
        if col % 9 == 4 {
            w.soil.add(&mats, run, 0, 1.0e6);
        }
    }
    begin(&mut w);
    w
}

/// 8d435f2a0 and 56c8e6ab1: dense receipts settled by disjoint column chunks on the pool,
/// refunds replayed afterwards, the journal marked from the receipt's column. Against the
/// serial old meaning, at 1, 2 and 8 threads, every column or the listed ones: the same
/// saved bytes (mirror, soil, ledger) and the same journal bricks, with refunds that spill
/// across a worker border, spill chains through brim-full cells, many spills into one dry
/// cell, a column whose cell takes a neighbour's spill before its own refund, full buckets.
#[test]
fn gpu_leg_dense_receipts_settle_as_the_serial_walk_at_every_thread_count() {
    let mut base = spill_world();
    let table = gpu::infiltration(&mut base);
    let entries = entries_of(&base);
    assert_eq!(table.rows, entries.iter().map(|&(_, _, y)| y as u32).collect::<Vec<_>>(), "oracle: the entries are the table's");
    let p = plane(&base);
    let mut got = vec![0u32; entries.len()];
    for (e, g) in got.iter_mut().enumerate() {
        let (col, _, _) = entries[e];
        let z = col / 32;
        *g = match mix(e) % 5 {
            0 => 0,
            1 => 1 + (mix(e + 7) % u64::from(gpu::ONE / 8)) as u32,
            // Around the first chunk border: two to three cells, far past any bucket.
            _ if (6..=9).contains(&z) => 2 * gpu::ONE + (mix(e + 3) % u64::from(gpu::ONE)) as u32,
            _ => gpu::ONE / 2 + (mix(e + 5) % u64::from(gpu::ONE)) as u32,
        };
    }
    let (want, spills, crossed) = settle_reference(&base, &entries, &got);
    assert!(spills > 20, "fixture: refunds must spill past full cells ({spills})");
    assert!(crossed, "fixture: a spill must reach another worker's chunk");
    assert!(!want.soil_marks.is_empty(), "fixture: the soil journal is on and marked");
    let before = base.pore_m3() + base.free.iter().sum::<f64>();
    let after_ref = World::load(&want.save).expect("the reference's save loads");
    let gained = after_ref.pore_m3() + after_ref.free.iter().sum::<f64>() - before;
    let given = got.iter().map(|&g| f64::from(g)).sum::<f64>() * voxel(&base) / f64::from(gpu::ONE);
    assert!((gained - given).abs() < 1e-9 * given, "oracle: the reference keeps {given} m3, gained {gained}");
    let all: Vec<u32> = (0..p as u32).collect();
    for threads in [1, 2, 8] {
        let new = settle_new(&base, &table, &got, None, threads);
        assert!(new.save == want.save, "{threads} threads, every column: the saved world left the serial walk");
        assert_eq!(new.soil_marks, want.soil_marks, "{threads} threads, every column: the soil journal");
        assert_eq!(new.free_marks, want.free_marks, "{threads} threads, every column: the free water's journal");
        let listed = settle_new(&base, &table, &got, Some(&all), threads);
        assert!(listed == want, "{threads} threads, every column listed: left the serial walk");
    }
}

/// 56c8e6ab1, sparse: receipts in a few columns, each in its own journal brick (x 2, 13, 26
/// and a second-run column), settled by the list or by every column: the soil journal marks
/// exactly the bricks the old reverse lookup marked, and nothing else differs.
#[test]
fn gpu_leg_sparse_receipts_mark_the_journal_of_their_own_column() {
    let mut base = spill_world();
    let table = gpu::infiltration(&mut base);
    let entries = entries_of(&base);
    let picked: Vec<usize> = [2 * 32 + 2, 3 * 32 + 13, 12 * 32 + 26, 15 * 32 + 30, 16 * 32 + 31]
        .into_iter()
        .filter(|&c| entries.iter().any(|&(col, _, _)| col == c) && c % 9 != 4)
        .collect();
    assert!(picked.len() >= 4, "fixture: receipt columns {picked:?}");
    assert!(entries.iter().any(|&(c, _, y)| picked.contains(&c) && y > 3), "fixture: a second soil run among them");
    let got: Vec<u32> = entries.iter().map(|&(c, _, _)| if picked.contains(&c) { gpu::ONE / 16 } else { 0 }).collect();
    let (want, _, _) = settle_reference(&base, &entries, &got);
    let bricks: std::collections::BTreeSet<_> = want.soil_marks.iter().map(|&(x, _, z)| (x, z)).collect();
    assert!(bricks.len() >= 4, "fixture: the receipts mark separate bricks ({bricks:?})");
    let list: Vec<u32> = picked.iter().map(|&c| c as u32).collect();
    for (what, cols, threads) in [("listed", Some(&list[..]), 1), ("every column", None, 1), ("every column, pooled", None, 8)] {
        let new = settle_new(&base, &table, &got, cols, threads);
        assert_eq!(new.soil_marks, want.soil_marks, "{what}: the soil journal");
        assert!(new == want, "{what}: left the serial walk");
    }
}

#[test]
fn every_column_seals_only_its_brick_and_its_face_neighbours_bricks() {
    use crate::config::Topology;
    use crate::water_journal::{BRICK, WaterJournal};
    for topology in [Topology::Ring, Topology::Torus] {
        // Both partial edge bricks have just one column along that axis.
        let config = Config { width: 17, depth: 25, height: 24, topology, ..Config::default() };
        let mut journal = WaterJournal::default();
        journal.fit(&config);
        for z in 0..config.depth {
            for x in 0..config.width {
                let key = journal.key();
                let y = 2 * BRICK + 1;
                journal.mark_cell(config.index(i64::from(x), y, z));
                let mut expected: Vec<_> = [(0, 0), (1, 0), (-1, 0), (0, 1), (0, -1)]
                    .into_iter().filter_map(|(dx, dz)| config.wrap().step(x, z, dx, dz))
                    .map(|(cx, cz)| (cx / BRICK, y / BRICK, cz / BRICK)).collect();
                expected.sort_unstable();
                expected.dedup();
                assert_eq!(marks_since(&journal, key), expected, "{topology:?} ({x}, {z})");
            }
        }
    }
}
