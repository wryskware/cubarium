//! **RAISED-LAKES, independent pass.** Expectations follow from the requirement, worked by
//! hand on small fixtures at 0.25 m cells (a cell holds 1/64 m³, a face is 1/16 m²):
//!
//! - a lake is the bowl's open space joined to `at`, up to min(level, spill), wherever in the
//!   bowl `at` stands; a declaration that holds no water is refused and not stored;
//! - founding fills a declared lake from its floor up, out of the inventory (no water made),
//!   to the spill the terrain has now, and both pre-roll arms leave it full;
//! - a sealed bed passes nothing (the lake loses only what evaporates), the feed comes out of
//!   the aquifer only over `reentry_floor_head_m` and at its rate, and a full fed lake passes
//!   the feed over its spill to the next lake down rather than standing over it.
//!
//! **The chain** (ring 32 × 16 × 2, every z alike; ground top row by x):
//!
//! ```text
//! x      0..6  6..10  10..18  18..20  20..24  24..30  30..32
//! top      2     5      3       7      10       8      12
//!          low   rim   LOWER   step    lip    UPPER   plateau
//! ```
//!
//! UPPER: void from row 9; at row 11 water crosses the lip (x 20..24, top 10) and falls at
//! x 19 to row 8, under its floor: spill 11, rows 9..=10, 6 × 2 × 2 = 24 cells. LOWER: void
//! from row 4; at row 6 water crosses the left rim (top 5) and falls to the low ground (void
//! from 3): spill 6, rows 4..=5, 8 × 2 × 2 = 32 cells. UPPER's spill runs over the lip and
//! the step (top 7) into LOWER.

use std::collections::BTreeSet;
use std::ops::Range;

use super::{RaisedLake, extent};
use crate::{Command, Config, Material, World};

const V: f64 = 0.25;
const CELL: f64 = V * V * V;
const FACE: f64 = V * V;
const H: u32 = 16;
const W: u32 = 32;
const D: u32 = 2;
/// Sums of a few hundred terms of order 1e-2 m³ over at most ~1e3 steps: f64 rounding is
/// many orders under this.
const EPS: f64 = 1e-9;

fn chain_top(x: u32) -> u32 {
    match x {
        0..=5 => 2,
        6..=9 => 5,
        10..=17 => 3,
        18..=19 => 7,
        20..=23 => 10,
        24..=29 => 8,
        _ => 12,
    }
}

/// The chain, rock throughout but UPPER's floor row, which is `upper_floor`.
fn chain(cfg: Config, upper_floor: Material) -> World {
    crate::fixture::shaped(cfg, |x, y, _| {
        let t = chain_top(x);
        if y > t {
            Material::Air
        } else if y == t && (24..30).contains(&x) {
            upper_floor
        } else {
            Material::Rock
        }
    })
}

fn still() -> Config {
    crate::fixture::ring(W, H, D)
}

/// UPPER, declared from a cell four rows over its floor (the lake is found where it falls).
const UPPER: RaisedLake = RaisedLake { at: [27, 13, 0], level_y: H, sealed: true, feed_m3_per_s: 0.0 };
const LOWER: RaisedLake = RaisedLake { at: [14, 6, 1], level_y: H, sealed: true, feed_m3_per_s: 0.0 };
const UPPER_XS: Range<u32> = 24..30;
const LOWER_XS: Range<u32> = 10..18;

fn water(w: &World, xs: Range<u32>, ys: Range<u32>) -> f64 {
    let v = w.view();
    let mut s = 0.0;
    for x in xs {
        for z in 0..D {
            for y in ys.clone() {
                s += v.free_at(i64::from(x), y, z);
            }
        }
    }
    s * CELL
}

fn upper_m3(w: &World) -> f64 {
    water(w, UPPER_XS, 9..H)
}

fn lower_m3(w: &World) -> f64 {
    water(w, LOWER_XS, 4..H)
}

fn fill_rows(w: &mut World, xs: Range<u32>, ys: std::ops::RangeInclusive<u32>) {
    for x in xs {
        for z in 0..D {
            for y in ys.clone() {
                let took = w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: CELL });
                assert!((took - CELL).abs() < 1e-15, "fixture: ({x}, {y}, {z}) took {took}");
            }
        }
    }
}

/// Everything in the world's stores that is not free water: pore, aquifer, reservoir.
fn ground_m3(w: &World) -> f64 {
    let v = w.view();
    let free: f64 = (0..v.free.len()).filter(|&i| !v.material[i].is_solid()).map(|i| v.free[i]).sum::<f64>() * CELL;
    v.stored_m3() - free
}

fn cell_set(cells: &[usize]) -> BTreeSet<usize> {
    cells.iter().copied().collect()
}

fn books_close(w: &World, what: &str) {
    let r = w.view().total_residual();
    assert!(r.abs() < EPS, "{what}: ledger residual {r}");
}

// ---- 1. The extent ----------------------------------------------------------------------

/// A bowl with a deep end (x 8..11, void from row 5) and a shelf (x 11..16, void from row 7)
/// between rims topped at row 9 (spill 10): one lake, rows 5..=9 over the deep end and 7..=9
/// over the shelf, 3 × 5 + 5 × 3 = 30 cells per z. Declaring it from over the shelf is the
/// same lake as declaring it from over the deep end: water falling on the shelf runs into the
/// deep end, it does not spill out of the bowl.
#[test]
fn a_lake_is_the_same_whichever_part_of_its_bowl_at_stands_over() {
    let top = |x: u32| match x {
        8..=10 => 4,
        11..=15 => 6,
        4..=7 | 16..=19 => 9,
        _ => 2,
    };
    let mut w = crate::fixture::shaped(crate::fixture::ring(24, H, D), |x, y, _| {
        if y > top(x) { Material::Air } else { Material::Rock }
    });
    let c = w.config().clone();
    let mut want = BTreeSet::new();
    for x in 8..16u32 {
        for z in 0..D {
            for y in top(x) + 1..10 {
                want.insert(c.index(i64::from(x), y, z));
            }
        }
    }
    assert_eq!(want.len(), 30 * D as usize, "hand count");
    let base = RaisedLake { at: [9, 8, 0], level_y: H, sealed: true, feed_m3_per_s: 0.0 };
    let deep = extent(&w, &base).expect("declared over the deep end");
    assert_eq!(cell_set(&deep.cells), want);
    assert_eq!((deep.floor_y, deep.level_y, deep.spill_y), (5, 10, Some(10)));

    let shelf = RaisedLake { at: [13, 8, 1], ..base };
    let e = extent(&w, &shelf).expect("declared over the shelf: the same bowl holds water");
    assert_eq!(cell_set(&e.cells), want, "over the shelf: the whole bowl, not an empty ledge");
    assert_eq!((e.floor_y, e.level_y), (5, 10));
    w.declare_raised_lake(shelf).expect("a bowl that holds water is accepted from any cell over it");
}

/// What holds no water is refused, and a refusal stores nothing: a cell over the flat
/// plateau (both sides fall away: no bowl), a cell over the world's top, a level under the
/// floor, a feed that is not a number.
#[test]
fn declarations_that_hold_no_water_are_refused_and_leave_nothing_declared() {
    let mut w = chain(still(), Material::Rock);
    assert!(w.declare_raised_lake(RaisedLake { at: [31, 13, 0], ..UPPER }).is_err(), "no bowl on the plateau");
    assert!(w.declare_raised_lake(RaisedLake { at: [27, H, 0], ..UPPER }).is_err(), "outside the world");
    assert!(w.declare_raised_lake(RaisedLake { level_y: 6, ..UPPER }).is_err(), "level under the floor (9)");
    assert!(w.declare_raised_lake(RaisedLake { feed_m3_per_s: f64::NAN, ..UPPER }).is_err(), "NaN feed");
    assert!(w.config().raised_lakes.is_empty(), "refusals stored: {:?}", w.config().raised_lakes);
    let e = w.declare_raised_lake(UPPER).expect("the upper bowl holds water");
    assert_eq!((e.floor_y, e.spill_y, e.cells.len()), (9, Some(11), 24));
    let e = w.declare_raised_lake(LOWER).expect("the lower bowl holds water");
    assert_eq!((e.floor_y, e.spill_y, e.cells.len()), (4, Some(6), 32));
    assert_eq!(w.config().raised_lakes.len(), 2);
}

// ---- 2. Founding fill ---------------------------------------------------------------------

/// 0.05 m over the 4 m² footprint is 0.2 m³, less than UPPER's 24 cells (0.375 m³) hold:
/// whatever share the lake gets, it stands from its floor up (a row wet only once the rows
/// under it are full, each row level), never over its spill, and the inventory is all the
/// water the world has afterwards (open budget: what no store takes sinks to the aquifer).
#[test]
fn a_short_inventory_fills_the_lake_from_its_floor_and_makes_no_water() {
    let mut w = chain(still(), Material::Rock);
    w.declare_raised_lake(UPPER).unwrap();
    let inventory = 0.05 * f64::from(W * D) * FACE;
    let recipe = crate::recipe::Water { inventory_m: 0.05, ..crate::recipe::Water::DRY };
    let h = crate::hydrate::hydrate(&mut w, &recipe);
    assert!((w.view().stored_m3() - inventory).abs() < EPS, "stored {} of {inventory}", w.view().stored_m3());
    books_close(&w, "hydrate");
    assert!(h.raised_m3 > 0.0, "the declared lake got nothing");
    assert!(h.raised_m3 <= inventory + EPS);

    let e = extent(&w, &UPPER).unwrap();
    let c = w.config().clone();
    let v = w.view();
    let in_lake: f64 = e.cells.iter().map(|&i| v.free[i]).sum::<f64>() * CELL;
    assert!((in_lake - h.raised_m3).abs() < EPS, "lake holds {in_lake}, booked {}", h.raised_m3);
    assert_eq!(water(&w, UPPER_XS, 11..H), 0.0, "water over the spill");
    let row = |y: u32| -> Vec<f64> {
        e.cells.iter().filter(|&&i| c.coords(i).1 == y).map(|&i| v.free[i]).collect()
    };
    let (r9, r10) = (row(9), row(10));
    assert_eq!((r9.len(), r10.len()), (12, 12));
    let spread = |r: &[f64]| r.iter().cloned().fold(f64::MIN, f64::max) - r.iter().cloned().fold(f64::MAX, f64::min);
    assert!(spread(&r9) < 1e-12 && spread(&r10) < 1e-12, "rows not level: {r9:?} {r10:?}");
    if r10[0] > 0.0 {
        assert!(r9.iter().all(|&f| f >= 1.0 - 1e-12), "row 10 wet over an unfilled row 9: {r9:?}");
    }
}

/// The level is the terrain's now, not the declaration's: declared at the spill (stored as
/// row 11), then the lip cut a row (x 20..24 row 10 to air, spill 10). The founding fills
/// row 9 only, from an inventory (0.4 m³) that could fill both rows (0.375 m³) and is too
/// small for the low ground's basin to rise to row 10 under it.
#[test]
fn a_rim_cut_after_the_declaration_lowers_what_the_founding_fills() {
    let mut w = chain(still(), Material::Rock);
    w.declare_raised_lake(UPPER).unwrap();
    assert_eq!(w.config().raised_lakes[0].level_y, 11);
    for x in 20..24 {
        for z in 0..D {
            w.apply(Command::SetMaterial { x, y: 10, z, material: Material::Air });
        }
    }
    let recipe = crate::recipe::Water { inventory_m: 0.1, ..crate::recipe::Water::DRY };
    let h = crate::hydrate::hydrate(&mut w, &recipe);
    assert!((h.raised_m3 - 12.0 * CELL).abs() < EPS, "raised {} m3, row 9 holds {}", h.raised_m3, 12.0 * CELL);
    assert!((water(&w, UPPER_XS, 9..10) - 12.0 * CELL).abs() < EPS, "row 9 full");
    assert_eq!(water(&w, UPPER_XS, 10..H), 0.0, "the old level stands over the cut");
    assert!((w.view().stored_m3() - 0.4).abs() < EPS);
    books_close(&w, "hydrate");
}

/// Both pre-roll arms on a closed world with an opening shower: **direct** (the settle,
/// then the poured shower) and **simulate** (the settle, the shower stepped, the drain). Both
/// declared lakes stand full afterwards; the poured shower does not stand water over a full
/// sealed lake's spill; the books close. 0.25 m over 4 m² is 1 m³: both lakes (0.875 m³)
/// and a little for the low ground, which then stays under LOWER's spill. (The arms' dispatch is `cubarium-voxel-sim`'s
/// `pre_roll_watched`; these are its steps, called here directly.)
#[test]
fn both_preroll_arms_leave_every_declared_lake_full() {
    let mut cfg = still();
    cfg.closed_water_budget = true;
    cfg.initial_atmosphere_m3 = 10.0;
    cfg.rain_m_per_s = 1e-4;
    cfg.climate.opening_min_s = 20.0;
    cfg.climate.shower.rate_r0 = 1.0;
    let mut w = chain(cfg, Material::Rock);
    w.declare_raised_lake(UPPER).unwrap();
    w.declare_raised_lake(LOWER).unwrap();
    let recipe = crate::recipe::Water { inventory_m: 0.25, ..crate::recipe::Water::DRY };
    crate::hydrate::hydrate(&mut w, &recipe);
    books_close(&w, "hydrate");
    let full = |w: &World, arm: &str| {
        for lake in [UPPER, LOWER] {
            let e = extent(w, &lake).unwrap();
            let v = w.view();
            let low = e.cells.iter().map(|&i| v.free[i]).fold(f64::MAX, f64::min);
            assert!(low >= 1.0 - 1e-6, "{arm}: lake at {:?} has a cell at {low}", lake.at);
        }
    };
    full(&w, "after hydrate");

    let mut direct = w.clone();
    let ticks = direct.config().founding.settle_ticks;
    direct.settle_while(ticks, |_| true);
    // The settle steps the live world, which may rain: a film in transit over a full lake is
    // the pipes' business. The pour itself stands nothing over a full sealed lake's spill.
    let over = |w: &World| (water(w, UPPER_XS, 11..H), water(w, LOWER_XS, 6..H));
    let settled = over(&direct);
    crate::poured::pour(&mut direct, true, &[]);
    full(&direct, "direct");
    let poured = over(&direct);
    assert!(poured.0 <= settled.0 + EPS && poured.1 <= settled.1 + EPS, "direct: the pour stood water over a spill: {settled:?} -> {poured:?}");
    books_close(&direct, "direct");

    let mut sim = w;
    sim.settle_while(2000, |_| true);
    assert!(sim.open_with_rain(), "the closed fixture opens with a shower");
    for _ in 0..2000 {
        sim.step();
        if !sim.view().is_raining() {
            break;
        }
    }
    sim.settle_while(2000, |_| true);
    full(&sim, "simulate");
    books_close(&sim, "simulate");
}

// ---- 3. The bed ---------------------------------------------------------------------------

/// UPPER full on a soil floor, evaporating at 1e-4 m/s over its 12 faces (0.75 m²): sealed,
/// everything it loses is booked as evaporation and the ground under it gains nothing; the
/// same lake unsealed does wet its bed (so the sealed check is not vacuous). The loss is the
/// prescribed rate over its surface, within a factor two (the surface the solver counts may
/// differ from the 12 top faces at the edges; a seal that also stopped evaporation, or a
/// rate off by the substep count, falls outside it).
#[test]
fn a_sealed_lake_loses_only_what_evaporates_and_an_open_one_also_wets_its_bed() {
    let run = |sealed: bool| {
        let mut cfg = still();
        cfg.evaporation_m_per_s = 1e-4;
        let mut w = chain(cfg, Material::Soil);
        w.declare_raised_lake(RaisedLake { sealed, ..UPPER }).unwrap();
        fill_rows(&mut w, UPPER_XS, 9..=10);
        let (lake0, ground0, evap0) = (upper_m3(&w), ground_m3(&w), w.view().ledger.evaporation_out);
        for _ in 0..200 {
            w.step_with(1);
        }
        books_close(&w, if sealed { "sealed" } else { "open" });
        (lake0 - upper_m3(&w), ground_m3(&w) - ground0, w.view().ledger.evaporation_out - evap0)
    };
    let (lost, ground, evap) = run(true);
    let expected = 1e-4 * 12.0 * FACE * 200.0 * crate::DT;
    assert!(evap > 0.5 * expected && evap < 2.0 * expected, "sealed: evaporated {evap}, prescribed {expected}");
    assert!((lost - evap).abs() < EPS, "sealed: lost {lost}, evaporated {evap}");
    assert!(ground.abs() < EPS, "sealed: its bed took {ground}");
    let (_, ground, evap) = run(false);
    assert!(evap > 0.5 * expected, "open: evaporated {evap}");
    assert!(ground > CELL * 0.01, "open: its soil bed took only {ground}");
}

// ---- 4. Feed and spill ---------------------------------------------------------------------

/// UPPER part full (row 9), fed 2 L/s for 20 s (400 ticks): 0.04 m³, under row 10's room.
/// Against the same world unfed, the lake gains the feed and the aquifer loses it, when the
/// aquifer (head 0.5 m) stands over the floor (0.25 m) with room to spare; with the floor
/// over the aquifer (0.75 m) the feed gives nothing. 1 %: the feed is metered per step, so
/// only a few emerging films could still be in flight outside the bowl's columns.
#[test]
fn the_feed_comes_from_the_aquifer_only_over_its_floor_and_at_its_rate() {
    const F: f64 = 0.002;
    const TICKS: u32 = 400;
    let run = |feed: f64, floor_m: f64| {
        let mut cfg = still();
        cfg.initial_aquifer_head_m = 0.5;
        cfg.reentry_floor_head_m = floor_m;
        let mut w = chain(cfg, Material::Rock);
        w.declare_raised_lake(RaisedLake { feed_m3_per_s: feed, ..UPPER }).unwrap();
        fill_rows(&mut w, UPPER_XS, 9..=9);
        let (lake0, aq0, stored0) = (upper_m3(&w), w.view().aquifer_m3, w.view().stored_m3());
        let dt = w.water_dt();
        for _ in 0..TICKS {
            w.step_with(1);
        }
        assert!((w.view().stored_m3() - stored0).abs() < EPS, "feed {feed}: an internal transfer changed the stores");
        books_close(&w, "feed");
        (upper_m3(&w) - lake0, w.view().aquifer_m3 - aq0, dt)
    };
    let cfg = {
        let mut c = still();
        c.initial_aquifer_head_m = 0.5;
        c
    };
    let (ctrl_gain, ctrl_aq, dt) = run(0.0, 0.25);
    let fed_total = F * dt * f64::from(TICKS);
    let spare = cfg.aquifer_volume_for_head(0.5) - cfg.aquifer_volume_for_head(0.25);
    assert!(spare > 2.0 * fed_total, "fixture: the aquifer's spare {spare} must not cap the feed {fed_total}");

    let (gain, aq, _) = run(F, 0.25);
    let (gain, aq) = (gain - ctrl_gain, aq - ctrl_aq);
    assert!((gain - fed_total).abs() < 0.01 * fed_total, "lake gained {gain} of the feed's {fed_total}");
    assert!((aq + fed_total).abs() < 0.01 * fed_total, "aquifer moved {aq} for a feed of {fed_total}");

    let (ctrl_gain, ctrl_aq, _) = run(0.0, 0.75);
    let (gain, aq, _) = run(F, 0.75);
    assert!((gain - ctrl_gain).abs() < 1e-12, "under its floor the feed still gave {}", gain - ctrl_gain);
    assert!((aq - ctrl_aq).abs() < 1e-12, "under its floor the feed still drew {}", aq - ctrl_aq);
}

/// UPPER full and fed 4 L/s for 60 s (0.24 m³), LOWER empty (room 0.5 m³): UPPER stays full
/// and holds little of the feed over its spill — the lip passes it on — and LOWER, the next
/// basin down, catches most of it. Bounds: a quarter of the feed over UPPER's spill is far
/// more than the head a 0.5 m lip needs to pass 4 L/s; half reaching LOWER leaves the films
/// on the lip and the step and a travel time of seconds a wide margin.
#[test]
fn a_full_fed_lake_passes_its_feed_over_its_spill_to_the_lake_below() {
    const F: f64 = 0.004;
    const TICKS: u32 = 1200;
    let mut cfg = still();
    cfg.initial_aquifer_head_m = 0.5;
    cfg.reentry_floor_head_m = 0.25;
    let mut w = chain(cfg, Material::Rock);
    w.declare_raised_lake(RaisedLake { feed_m3_per_s: F, ..UPPER }).unwrap();
    w.declare_raised_lake(LOWER).unwrap();
    fill_rows(&mut w, UPPER_XS, 9..=10);
    let fed_total = F * w.water_dt() * f64::from(TICKS);
    let spare = w.view().aquifer_m3 - w.config().aquifer_volume_for_head(0.25);
    assert!(spare > 1.25 * fed_total, "fixture: spare {spare} vs feed {fed_total}");
    let (upper0, stored0) = (upper_m3(&w), w.view().stored_m3());
    for _ in 0..TICKS {
        w.step_with(1);
    }
    let e = extent(&w, &UPPER).unwrap();
    let low = e.cells.iter().map(|&i| w.view().free[i]).fold(f64::MAX, f64::min);
    assert!(low >= 1.0 - 1e-6, "the fed upper lake drained: a cell at {low}");
    let over = upper_m3(&w) - upper0;
    assert!(over < 0.25 * fed_total, "UPPER held {over} of the feed's {fed_total} over its spill");
    let caught = lower_m3(&w);
    assert!(caught > 0.5 * fed_total, "LOWER caught {caught} of the feed's {fed_total}");
    assert!((w.view().stored_m3() - stored0).abs() < EPS, "the feed and its spill made or lost water");
    books_close(&w, "chain");
}
