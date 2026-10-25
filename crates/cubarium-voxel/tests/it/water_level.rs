//! SLEEPING-WATER-R2 (independent tests): level water is a fixed point of the exchange, open
//! water never borrows a higher head, roofed water still carries head, and sleeping columns
//! move exactly the water awake ones do when nothing outside the exchange and the fall
//! touches them.
//!
//! Oracles: the physics of level water (a level pool stays put, water runs only downhill by
//! true surfaces), conservation, hand-worked one-substep fixtures, and an awake run of the
//! same world (sleep on against sleep off). Tiny `World::empty` fixtures, one row deep,
//! `voxel_m` 1 m (one unit of water is one full cell). Every knob is set here: the deadband,
//! `eps` and the rest window are powers of two so the fixtures' levels are exact in binary.

use cubarium_voxel::water::{Parallel, Serial, exchange, exchange_with, fall};
use cubarium_voxel::{Command, Config, Material, WaterSleep, World};

/// The test's deadband, cells of head (2^-20, about 1e-6). Not read from the default.
const DB: f64 = 1.0 / (1u64 << 20) as f64;
/// The test's sleep tolerance, cells (2^-10).
const EPS: f64 = 1.0 / 1024.0;
/// The test's rest window, substeps.
const REST: u32 = 4;
/// Cells: what "the same water" means between two runs of one world (the claim is ~1e-12).
const SAME: f64 = 1e-12;

/// SLEEPING-WATER-R2's exactness is the rule a sleeper outside any pool keeps, with
/// LAKE-SLEEP's still faces and pools off (every flow stirs, no pools); these tests pin it, so
/// they set those knobs to zero. LAKE-SLEEP's own tests are in `water_lake_sleep.rs`.
fn asleep_ok() -> WaterSleep {
    WaterSleep {
        enabled: true,
        eps: EPS,
        rest_substeps: REST,
        still_head_cells: 0.0,
        still_speed_m_per_s: 0.0,
        wake_factor: 1.0,
        pool_wake_cells: 0.0,
    }
}

fn awake_only() -> WaterSleep {
    WaterSleep {
        enabled: false,
        ..asleep_ok()
    }
}

fn cfg(width: u32, height: u32, sleep: WaterSleep, deadband: f64) -> Config {
    Config {
        width,
        height,
        depth: 1,
        voxel_m: 1.0,
        seed: 7,
        water_sleep: sleep,
        free_flow_deadband: deadband,
        free_transfer_cap: 0.0,
        ..Config::default()
    }
}

fn set(w: &mut World, x: i64, y: u32, material: Material) {
    w.apply(Command::SetMaterial {
        x,
        y,
        z: 0,
        material,
    });
}

fn rock_column(w: &mut World, x: i64) {
    for y in 1..w.config().height {
        set(w, x, y, Material::Rock);
    }
}

/// Pour `units` into column `x` from row `from` up, as packed water.
fn pour_from(w: &mut World, x: i64, from: u32, mut units: f64) {
    for y in from..w.config().height {
        if units <= 0.0 {
            break;
        }
        units -= w.apply(Command::AddWater {
            x,
            y,
            z: 0,
            volume_m3: units.min(1.0),
        });
    }
    assert!(units <= 1e-12, "fixture: column {x} refused {units}");
}

/// Column `x`: rock rows `1..=floor`, then `units` of packed water on top.
fn floor_and_pour(w: &mut World, x: i64, floor: u32, units: f64) {
    for y in 1..=floor {
        set(w, x, y, Material::Rock);
    }
    pour_from(w, x, floor + 1, units);
}

/// Add `units` on top of column `x`'s packed water (its top wet cell, then the cell above).
fn pour_on_top(w: &mut World, x: i64, units: f64) {
    let top = top_wet(w, x).expect("fixture: column is wet");
    let room = 1.0 - w.view().free_at(x, top, 0);
    let here = units.min(room);
    let mut got = w.apply(Command::AddWater {
        x,
        y: top,
        z: 0,
        volume_m3: here,
    });
    if units > here {
        got += w.apply(Command::AddWater {
            x,
            y: top + 1,
            z: 0,
            volume_m3: units - here,
        });
    }
    assert!(
        (got - units).abs() < 1e-15,
        "fixture: refused part of {units}"
    );
}

fn top_wet(w: &World, x: i64) -> Option<u32> {
    (1..w.config().height)
        .rev()
        .find(|&y| w.view().free_at(x, y, 0) > 0.0)
}

/// A packed column's true surface: its top wet row plus that cell's fill.
fn surface(w: &World, x: i64) -> f64 {
    let top = top_wet(w, x).expect("column is wet");
    top as f64 + w.view().free_at(x, top, 0)
}

fn column(w: &World, x: i64) -> f64 {
    (1..w.config().height)
        .map(|y| w.view().free_at(x, y, 0))
        .sum()
}

fn residual(w: &World) -> f64 {
    w.view().water_residual()
}

fn substep(w: &mut World) {
    fall(w, 1);
    exchange(w, 1);
}

/// Wet columns asleep at this substep's fall, from the running totals.
fn substep_asleep(w: &mut World) -> u64 {
    let before = w.water_sleep_stats().asleep;
    fall(w, 1);
    let asleep = w.water_sleep_stats().asleep - before;
    exchange(w, 1);
    asleep
}

fn settle_until_asleep(w: &mut World, want: u64, limit: usize) {
    for _ in 0..limit {
        if substep_asleep(w) == want {
            return;
        }
    }
    panic!(
        "fixture: {want} columns never all asleep in {limit} substeps ({:?})",
        w.water_sleep_stats()
    );
}

fn worst_diff(a: &World, b: &World) -> f64 {
    a.view()
        .free
        .iter()
        .zip(b.view().free)
        .map(|(x, y)| (x - y).abs())
        .fold(0.0, f64::max)
}

/// Run `world` until all of its `wet` columns sleep, then hand back it and an awake twin:
/// the same water, sleep switched off (which wakes everything, as a never-slept world).
fn asleep_and_awake_twin(mut world: World, wet: u64) -> (World, World) {
    let start = world.clone();
    settle_until_asleep(&mut world, wet, 8 * REST as usize);
    assert_eq!(
        world.view().free,
        start.view().free,
        "fixture: the pool moved while settling (not level)"
    );
    let mut awake = world.clone();
    awake.set_water_sleep(awake_only());
    (world, awake)
}

/// Step both and require the same water every substep; returns the substeps run.
fn track_exactly(on: &mut World, off: &mut World, substeps: usize, what: &str) {
    for s in 0..substeps {
        substep(on);
        substep(off);
        let d = worst_diff(on, off);
        assert!(
            d <= SAME,
            "{what}, substep {s}: sleep on differs from awake by {d}"
        );
        assert!(residual(on).abs() < 1e-12, "{what}, substep {s}: ledger");
    }
}

// ------------------------------------------------------------------------- the rule

/// Columns 0..n: floors and water; columns n.. rock.
fn basin(
    width: u32,
    height: u32,
    floors: &[u32],
    water: &[f64],
    sleep: WaterSleep,
    db: f64,
) -> World {
    basin_with(cfg(width, height, sleep, db), floors, water)
}

fn basin_with(config: Config, floors: &[u32], water: &[f64]) -> World {
    let width = config.width;
    let mut w = World::empty(config);
    for (x, (&f, &u)) in floors.iter().zip(water).enumerate() {
        floor_and_pour(&mut w, x as i64, f, u);
    }
    for x in floors.len() as i64..width as i64 {
        rock_column(&mut w, x);
    }
    w
}

/// A pool over a submerged ledge: columns 0 and 2 open to 3.25; column 1 has rock at row 2,
/// a full cell under it (a roofed, confined cell) and water from row 3 to 3.25.
fn ledge_pool(sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(5, 6, sleep, DB));
    rock_column(&mut w, 3);
    rock_column(&mut w, 4);
    pour_from(&mut w, 0, 1, 2.25);
    pour_from(&mut w, 2, 1, 2.25);
    set(&mut w, 1, 2, Material::Rock);
    pour_from(&mut w, 1, 1, 1.0);
    pour_from(&mut w, 1, 3, 0.25);
    w
}

/// 1. Level water is an exact fixed point: a flat pool, a pool over an uneven floor (the
///    deep cells beside shallow columns at one surface), and a pool over a submerged ledge
///    (a roofed full cell whose neighbours stand at the common surface) do not change by a
///    bit in 300 substeps. Catches a relaxation that trades slivers forever and open full
///    cells pushing with a borrowed head.
#[test]
fn level_pools_over_flat_uneven_and_ledged_floors_are_exact_fixed_points() {
    let flat = basin(6, 6, &[0, 0, 0, 0], &[1.5; 4], awake_only(), DB);
    // Surface 3.25 over floors 0, 1, 2, 0: water 2.25 - floor.
    let uneven = basin(
        6,
        6,
        &[0, 1, 2, 0],
        &[2.25, 1.25, 0.25, 2.25],
        awake_only(),
        DB,
    );
    for (name, mut w) in [
        ("flat", flat),
        ("uneven", uneven),
        ("ledge", ledge_pool(awake_only())),
    ] {
        let start = w.view().free.to_vec();
        for s in 0..300 {
            substep(&mut w);
            assert_eq!(
                w.view().free,
                &start[..],
                "{name} pool moved at substep {s}"
            );
        }
        assert!(residual(&w).abs() < 1e-12);
    }
}

/// Two columns 1.5 and 1.5 + `step` deep between rock, deadband `db`.
fn step_pair(step: f64, db: f64) -> World {
    basin(4, 5, &[0, 0], &[1.5, 1.5 + step], awake_only(), db)
}

/// 1. A surface step no larger than the deadband never moves: half of it, and exactly it
///    (the offer needs a drop *larger* than the deadband). Catches `>=` for `>` and a
///    deadband that is not applied.
#[test]
fn a_step_no_larger_than_the_deadband_never_moves() {
    let db = 1.0 / 4096.0;
    for step in [0.5 * db, db] {
        let mut w = step_pair(step, db);
        let start = w.view().free.to_vec();
        for s in 0..200 {
            substep(&mut w);
            assert_eq!(
                w.view().free,
                &start[..],
                "step {step} moved at substep {s}"
            );
        }
    }
}

/// 1. Just over the deadband, the pair relevels: both columns move, toward each other, and
///    end within the deadband of level, with the water kept. Catches a deadband applied to
///    the whole relaxation (nothing moves) or one that overshoots.
#[test]
fn a_step_just_over_the_deadband_relevels_to_within_it() {
    let db = 1.0 / 4096.0;
    let mut w = step_pair(1.5 * db, db);
    let total = column(&w, 0) + column(&w, 1);
    for _ in 0..50 {
        substep(&mut w);
    }
    let (a, b) = (column(&w, 0), column(&w, 1));
    assert!(a > 1.5 && b < 1.5 + 1.5 * db, "nothing moved: {a}, {b}");
    assert!((b - a).abs() <= db, "not level to the deadband: {a}, {b}");
    assert!((a + b - total).abs() < 1e-15);
    assert!(residual(&w).abs() < 1e-12);
}

/// 2. An open full cell never pushes above its own column's surface. A (2.6) | B (2.4) | C
///    (2.4), one floor: B's bottom cell is full, with B's own partial cell above it, and A is
///    higher beside it. In one substep A gives to B, but C — level with B — gets nothing: B's
///    full cell has B's surface as its head, not A's. Catches the old rule (every full cell
///    takes the highest head within four columns and pushes it at its neighbours).
#[test]
fn an_open_full_cell_does_not_push_with_a_higher_neighbours_head() {
    let mut w = basin(5, 6, &[0, 0, 0], &[1.6, 1.4, 1.4], awake_only(), DB);
    let c0 = w.view().free.to_vec();
    let at =
        |w: &World, x: i64| -> Vec<f64> { (1..6).map(|y| w.view().free_at(x, y, 0)).collect() };
    let c_before = at(&w, 2);
    substep(&mut w);
    assert!(
        column(&w, 0) < 1.6 && column(&w, 1) > 1.4,
        "A did not give to B"
    );
    assert_eq!(
        at(&w, 2),
        c_before,
        "C, level with B, received water from B's full cell"
    );
    assert_ne!(w.view().free, &c0[..]);
    assert!(residual(&w).abs() < 1e-12);
}

/// Two reservoirs (x = 0 and 4) joined only by a full passage roofed at y = 2 (x = 1..=3,
/// open at y = 1 alone), rock at 5 and 6; `left` and `right` units in the reservoirs.
fn roofed_passage(left: f64, right: f64, sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(7, 8, sleep, DB));
    rock_column(&mut w, 5);
    rock_column(&mut w, 6);
    for x in 1..=3 {
        for y in 2..8 {
            set(&mut w, x, y, Material::Rock);
        }
        pour_from(&mut w, x, 1, 1.0);
    }
    pour_from(&mut w, 0, 1, left);
    pour_from(&mut w, 4, 1, right);
    w
}

/// 2. Roofed water still carries head: reservoirs at 3.9 and 3.1 (surfaces) joined only by a
///    full roofed passage level out (the only way water gets from one to the other is the
///    passage's full cells carrying the near reservoir's head), and the passage stays full.
///    Level means within a few deadbands (one per face, four faces); 1e-6 is far tighter
///    than any stall (0.8 at the start). Catches a confined mask that misses roofed rows.
#[test]
fn a_roofed_passage_carries_head_until_the_reservoirs_level() {
    let mut w = roofed_passage(2.9, 2.1, awake_only());
    for _ in 0..3000 {
        substep(&mut w);
    }
    let (l, r) = (surface(&w, 0), surface(&w, 4));
    assert!((l - r).abs() <= 1e-6, "reservoirs at {l} and {r}");
    assert!(
        (l - 3.5).abs() <= 1e-6,
        "left reservoir at {l}, level is 3.5"
    );
    for x in 1..=3 {
        let f = w.view().free_at(x, 1, 0);
        assert!(f >= 1.0 - 1e-9, "passage cell {x} at {f}");
    }
    assert!(residual(&w).abs() < 1e-12);
}

/// 3. Water never climbs: an open lake over an uneven floor with an uneven surface (higher
///    and lower columns alternate) and a gentle inflow at one end. Columns 0..=7 in a row
///    walled at 8, so the net flow across each face is the running sum of the columns'
///    changes; every substep, any net flow across a face runs from the higher true surface
///    to the lower. Catches full cells pushing with a borrowed head into a column standing
///    higher than their own (the old rule moved water uphill here every substep).
#[test]
fn water_in_an_open_lake_never_flows_to_a_higher_surface() {
    let floors = [0, 1, 0, 2, 1, 0, 1, 0];
    let surfaces = [3.4, 3.1, 3.3, 3.15, 3.25, 2.9, 3.2, 3.05];
    let water: Vec<f64> = floors
        .iter()
        .zip(surfaces)
        .map(|(&f, s)| s - (f as f64 + 1.0))
        .collect();
    // The local exchange alone (PIPES): "never against the surface" is a level-relaxation
    // law's invariant, and it is still the exchange's (under a roof, where it pins the
    // borrowed-head defect this catches). The virtual pipes carry momentum, and a flow
    // decelerating into a rising surface crosses a face against it for a substep or two,
    // as real water does (Astra's review, `design/7_Research/astra-water-flow-review-
    // 2026-10-20.md`: "free-surface elevation can rise through a hydraulic jump or
    // deceleration ... monotonically decreasing η is appropriate for the ... diffusive
    // approximation"); their dissipation is `tests/water_physics.rs`'s lake at rest.
    let mut config = cfg(9, 8, awake_only(), DB);
    config.pipes.enabled = false;
    let mut w = basin_with(config, &floors, &water);
    let n = floors.len() as i64;
    let mut moved = 0.0;
    for s in 0..200 {
        pour_on_top(&mut w, 0, 0.004);
        fall(&mut w, 1);
        let before: Vec<f64> = (0..n).map(|x| column(&w, x)).collect();
        let surf: Vec<f64> = (0..n).map(|x| surface(&w, x)).collect();
        exchange(&mut w, 1);
        let mut flux = 0.0; // net flow from column x to x + 1
        for x in 0..n - 1 {
            flux -= column(&w, x) - before[x as usize];
            let (h, l) = (surf[x as usize], surf[x as usize + 1]);
            assert!(
                flux <= 1e-12 || h > l,
                "substep {s}: {flux} flowed from column {x} (surface {h}) up to {} (surface {l})",
                x + 1
            );
            assert!(
                flux >= -1e-12 || l > h,
                "substep {s}: {} flowed from column {} (surface {l}) up to {x} (surface {h})",
                -flux,
                x + 1
            );
            moved += flux.abs();
        }
        assert!(residual(&w).abs() < 1e-12, "substep {s}: ledger");
    }
    assert!(moved > 1.0, "fixture too quiet: {moved}");
}

// ------------------------------------------------------------------- sleeping columns

/// A reservoir (x = 0, 1, 4 deep) behind a rock wall (x = 2) beside a pool (x = 3..=7, 1.5
/// deep), rock at 8 and 9: both basins level.
fn dam(sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(10, 8, sleep, DB));
    for x in [2, 8, 9] {
        rock_column(&mut w, x);
    }
    pour_from(&mut w, 0, 1, 4.0);
    pour_from(&mut w, 1, 1, 4.0);
    for x in 3..=7 {
        pour_from(&mut w, x, 1, 1.5);
    }
    w
}

/// 4 + 5. A dam breaks into a sleeping pool: the water proposed into each sleeper is
///    committed and wakes it, and the whole flood moves exactly the water the awake run does.
///    Catches sleepers acting as walls, and a wake that lags the flood by a substep.
#[test]
fn a_dam_break_into_sleepers_moves_exactly_the_awake_water() {
    let (mut on, mut off) = asleep_and_awake_twin(dam(asleep_ok()), 7);
    for w in [&mut on, &mut off] {
        for y in 1..8 {
            set(w, 2, y, Material::Air);
        }
    }
    track_exactly(&mut on, &mut off, 400, "dam break");
    assert!(
        on.water_sleep_stats().push_wakes > 0,
        "nothing was woken by water: vacuous"
    );
}

/// A pool (x = 0..=5, 1.5 deep), rock at 6 and 9, a dry floor at 7 and 8.
fn pool_beside_a_dry_room(sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(10, 6, sleep, DB));
    rock_column(&mut w, 6);
    rock_column(&mut w, 9);
    for x in 0..=5 {
        pour_from(&mut w, x, 1, 1.5);
    }
    w
}

/// 4 + 5. The rock beside a sleeping pool opens and the pool drains into the dry room. The
///    edit wakes only its neighbours; the sleepers further in must send water out themselves
///    in the substep their neighbour's surface drops below theirs (a sleeper beside an awake
///    column is looked at, and its proposals wake it and commit at once). Exactly the awake
///    run's water every substep. Catches sleepers that only wake when proposed into (they
///    would hold their water one substep per column) and the same-substep wake skipped.
#[test]
fn a_draining_pool_s_sleepers_send_their_water_in_the_same_substep() {
    let (mut on, mut off) = asleep_and_awake_twin(pool_beside_a_dry_room(asleep_ok()), 6);
    for w in [&mut on, &mut off] {
        for y in 1..6 {
            set(w, 6, y, Material::Air);
        }
    }
    track_exactly(&mut on, &mut off, 300, "drain");
    assert!(
        column(&on, 0) < 1.5 - 0.1,
        "the far end never drained: vacuous"
    );
}

/// 3-column level pool, 1.5 deep, rock at 3 and 4; `height` rows.
fn level_pool(height: u32, sleep: WaterSleep) -> World {
    basin(5, height, &[0, 0, 0], &[1.5; 3], sleep, DB)
}

/// 5. A change over `eps` to one sleeper (0.25 cells on the middle column): it drifts, is
///    looked at, its proposals wake it in that same substep and go into its sleeping
///    neighbours, which take them. Exactly the awake run's water, from the first substep.
#[test]
fn a_raised_sleeper_spreads_into_sleeping_neighbours_from_the_first_substep() {
    let (mut on, mut off) = asleep_and_awake_twin(level_pool(6, asleep_ok()), 3);
    pour_on_top(&mut on, 1, 0.25);
    pour_on_top(&mut off, 1, 0.25);
    substep(&mut on);
    substep(&mut off);
    assert!(
        column(&on, 0) > 1.5 && column(&on, 2) > 1.5,
        "nothing spread in the first substep"
    );
    assert!(worst_diff(&on, &off) <= SAME);
    track_exactly(&mut on, &mut off, 200, "raised sleeper");
}

/// 5. A loose sleeper falls: a sliver well under `eps` dropped high into a sleeping column
///    (a wet cell over empty room) must fall like the awake run's, though its total moved
///    less than `eps`. Catches a sleeper woken by drift alone (the sliver would hang).
#[test]
fn a_loose_sleeper_falls_even_when_its_water_moved_less_than_eps() {
    let height = 10;
    let (mut on, mut off) = asleep_and_awake_twin(level_pool(height, asleep_ok()), 3);
    for w in [&mut on, &mut off] {
        let got = w.apply(Command::AddWater {
            x: 1,
            y: height - 2,
            z: 0,
            volume_m3: 0.25 * EPS,
        });
        assert_eq!(got, 0.25 * EPS);
    }
    track_exactly(&mut on, &mut off, 100, "loose sleeper");
    assert_eq!(
        on.view().free_at(1, height - 2, 0),
        0.0,
        "the sliver still hangs"
    );
}

/// 5. A drifted sleeper with nothing to send re-anchors and sleeps on. The whole level pool
///    takes 1.5 `eps` (still level): each column drifts once, is looked at, makes no
///    proposal, and keeps sleeping on its new water — so 0.75 `eps` more is under `eps` from
///    the new anchor (but 2.25 from the old) and is not looked at, while 1.25 is.
///    Catches an anchor that is never re-taken (a look every substep thereafter) and a
///    drifted sleeper that wakes without a proposal.
#[test]
fn a_drifted_sleeper_with_nothing_to_send_sleeps_on_its_new_water() {
    let mut w = level_pool(6, asleep_ok());
    settle_until_asleep(&mut w, 3, 8 * REST as usize);
    let s0 = w.water_sleep_stats();
    let raise = |w: &mut World, units: f64| {
        for x in 0..3 {
            pour_on_top(w, x, units);
        }
    };
    raise(&mut w, 1.5 * EPS);
    assert_eq!(substep_asleep(&mut w), 3);
    let s1 = w.water_sleep_stats();
    assert_eq!(
        s1.looked,
        s0.looked + 3,
        "each drifted sleeper is looked at once"
    );
    assert_eq!(s1.wakes, s0.wakes, "a level drift woke a sleeper");
    raise(&mut w, 0.75 * EPS);
    for s in 0..5 {
        assert_eq!(substep_asleep(&mut w), 3, "substep {s}");
    }
    assert_eq!(
        w.water_sleep_stats().looked,
        s1.looked,
        "looked at again under eps from the new anchor"
    );
    raise(&mut w, 0.5 * EPS);
    substep_asleep(&mut w);
    let s2 = w.water_sleep_stats();
    assert_eq!(
        s2.looked,
        s1.looked + 3,
        "1.25 eps past the new anchor is not looked at"
    );
    assert_eq!(s2.wakes, s0.wakes);
    let level = 1.5 + 2.75 * EPS;
    for x in 0..3 {
        assert_eq!(column(&w, x), level, "column {x}");
    }
    assert!(residual(&w).abs() < 1e-12);
}

/// 1 + 5. A level pool over a submerged ledge sleeps and stays asleep: the ledge column has a
///    roofed full cell, so it is looked at every substep, and a level look makes no proposal
///    (the neighbours' offers into the full roofed cell find no room). Catches proposals that
///    place nothing counting as motion (the column would wake every substep). (The `looked`
///    total does not count looks for confined rows, so it is not asserted here.)
#[test]
fn a_level_pool_over_a_submerged_ledge_sleeps_through_its_looks() {
    let mut w = ledge_pool(asleep_ok());
    let start = w.view().free.to_vec();
    settle_until_asleep(&mut w, 3, 8 * REST as usize);
    let s0 = w.water_sleep_stats();
    for s in 0..40 {
        assert_eq!(substep_asleep(&mut w), 3, "substep {s}: a sleeper woke");
    }
    assert_eq!(w.water_sleep_stats().wakes, s0.wakes);
    assert_eq!(w.view().free, &start[..]);
}

/// 2 + 4 + 5. Head through a sleeping roofed passage: two level reservoirs and the full
///    passage between them all sleep; 0.4 cells on the near reservoir must reach the far one
///    exactly as in the awake run. Only the passage's confined rows carry that head (no
///    surface shows it), so a passage sleeper two columns from anything moving must still be
///    looked at and send its water in the same substep. Catches confined sleepers left
///    unlooked (the passage stalls) or waking a substep late.
#[test]
fn head_crosses_a_sleeping_roofed_passage_exactly_as_awake() {
    let (mut on, mut off) = asleep_and_awake_twin(roofed_passage(2.5, 2.5, asleep_ok()), 5);
    pour_on_top(&mut on, 0, 0.4);
    pour_on_top(&mut off, 0, 0.4);
    track_exactly(&mut on, &mut off, 400, "roofed passage");
    let (l, r) = (surface(&on, 0), surface(&on, 4));
    assert!(
        r > 3.5 + 0.1,
        "the far reservoir never rose ({l}, {r}): vacuous"
    );
}

/// 4. Outside forcing under the tolerance: a drizzle of `eps`/4 a substep on one column of a
///    sleeping pool for 12 substeps (3 `eps` in all), then nothing. The sleeper holds the
///    drizzle back until its drift passes `eps` (at most `eps` plus one increment), then wakes
///    and runs exactly; its neighbours, beside an awake column, follow exactly. So the runs
///    differ only by water held back once: at release, by at most twice that in the L1 sense
///    (held in one column against spread over the pool), and the exchange, conservative and
///    monotone, does not grow the difference (allowing a deadband per face). Bound per column
///    and in sum: 2 (eps + eps/4) + 8 DB.
#[test]
fn a_drizzle_on_a_sleeper_keeps_sleep_on_within_its_tolerance_of_awake() {
    let r = 0.25 * EPS;
    let bound = 2.0 * (EPS + r) + 8.0 * DB;
    let pool = basin(7, 6, &[0; 5], &[1.5; 5], asleep_ok(), DB);
    let (mut on, mut off) = asleep_and_awake_twin(pool, 5);
    for s in 0..400 {
        if s < 12 {
            pour_on_top(&mut on, 0, r);
            pour_on_top(&mut off, 0, r);
        }
        substep(&mut on);
        substep(&mut off);
        let l1: f64 = (0..5)
            .map(|x| (column(&on, x) - column(&off, x)).abs())
            .sum();
        assert!(
            l1 <= bound,
            "substep {s}: sleep on {l1} from awake (bound {bound})"
        );
        assert!(residual(&on).abs() < 1e-12);
    }
    assert!(
        on.water_sleep_stats().drift_wakes > 0,
        "the drizzle never woke its column"
    );
}

/// 6. Serial and pooled drivers at several thread counts (fall and exchange) agree to the bit
///    on the water and on every sleep decision, through sleeping, a raised column, roofed
///    passages (sleepers looked at every substep) and a dam opened across a chunk edge.
#[test]
fn serial_and_pooled_drivers_agree_to_the_bit_at_several_thread_counts() {
    let width = 192u32;
    let height = 6u32;
    let mut base = World::empty(cfg(width, height, asleep_ok(), DB));
    for x in 0..width as i64 {
        match x % 8 {
            0 => rock_column(&mut base, x),
            // A roofed passage cell between two basins' worth of columns.
            4 => {
                for y in 2..height {
                    set(&mut base, x, y, Material::Rock);
                }
                pour_from(&mut base, x, 1, 1.0);
            }
            _ => pour_from(&mut base, x, 1, 1.25 + 0.25 * ((x / 8) % 3) as f64),
        }
    }
    let run = |threads: usize| -> Vec<(Vec<f64>, cubarium_rules::water::sleep::SleepStats)> {
        let mut w = base.clone();
        let mut serial = Serial::default();
        let mut pooled = Parallel::new(threads.max(1));
        let mut out = Vec::new();
        for s in 0..120 {
            if s == 40 {
                for x in [1i64, 63, 130, 191] {
                    pour_on_top(&mut w, x, 0.3);
                }
            }
            if s == 70 {
                for y in 1..height {
                    set(&mut w, 96, y, Material::Air);
                }
            }
            fall(&mut w, threads);
            if threads == 1 {
                exchange_with(&mut w, &mut serial);
            } else {
                exchange_with(&mut w, &mut pooled);
            }
            out.push((w.view().free.to_vec(), w.water_sleep_stats()));
        }
        assert!(residual(&w).abs() < 1e-11);
        out
    };
    let serial = run(1);
    let st = serial.last().expect("ran").1;
    assert!(
        st.sleeps > 0 && st.push_wakes > 0 && st.drift_wakes > 0,
        "scenario too quiet: {st:?}"
    );
    for threads in [2usize, 3, 5, 8] {
        let pooled = run(threads);
        for (s, (a, b)) in serial.iter().zip(&pooled).enumerate() {
            let bits = |v: &[f64]| v.iter().map(|f| f.to_bits()).collect::<Vec<_>>();
            assert!(
                bits(&a.0) == bits(&b.0),
                "{threads} threads, substep {s}: water differs"
            );
            assert_eq!(a.1, b.1, "{threads} threads, substep {s}: sleep decisions");
        }
    }
}
