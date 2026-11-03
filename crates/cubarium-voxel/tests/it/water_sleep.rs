//! SLEEPING-WATER: independent tests for sleeping water columns, on tiny `World::empty`
//! fixtures (one row deep, `voxel_m` 1 m, so one unit of water is one full cell).
//!
//! The contract (Wrysk, "camera decides drawing only"): a wet column at rest sleeps — the fall
//! and the exchange skip it — until something wakes it; moving water runs at full rate;
//! conservation is exact; the water ends where an awake run would put it, to within the knob
//! `eps`. Every test sets its own knobs (`EPS`, `REST`) instead of reading the defaults, and
//! every bound below is a relation to `EPS`, never a measured number.
//!
//! Sleep state is observed through the public running totals ([`World::water_sleep_stats`]):
//! on fixtures with two to eight wet columns, "asleep wet columns this substep" and the wake
//! counters say which column did what.

use cubarium_voxel::water::{Parallel, Serial, evaporate, exchange, exchange_with, fall};
use cubarium_voxel::{Command, Config, DT, Material, WaterSleep, World};

/// The test's own tolerance, in cells. Not the shipped default.
const EPS: f64 = 1e-3;
/// The test's own rest window, in substeps. Not the shipped default.
const REST: u32 = 4;
/// Substeps a nudged pool gets to relevel: 1,200 (15 s of 12.5 ms substeps), not the 300–400
/// the level-relaxation exchange needed. Since PIPES the water between these sky-open columns
/// moves by the virtual pipes, as a flow with momentum that Manning friction and
/// `Pipes::damping_per_s` settle; 1.5 m of water on 1 m cells relevels to `EPS` in about
/// 10 s (measured: 600 substeps short for the opened rock, 1,000 enough for all three). Only
/// how long the run is changed, not what it must reach.
const RELEVEL: usize = 1200;

/// The sleeping rule these tests pin is the one a column outside any pool keeps (LAKE-SLEEP's
/// still faces and pools off: every flow stirs, no pools), so they set those knobs to zero.
/// LAKE-SLEEP's own tests are in `water_lake_sleep.rs`.
fn sleep_on() -> WaterSleep {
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

fn cfg(width: u32, height: u32, sleep: WaterSleep) -> Config {
    Config {
        width,
        height,
        depth: 1,
        voxel_m: 1.0,
        seed: 7,
        water_sleep: sleep,
        // The exchange's deadband (SLEEPING-WATER-R2), set here rather than read from the
        // default: 2^-20 cells, far under `EPS`.
        free_flow_deadband: 1.0 / (1u64 << 20) as f64,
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

/// Pour `units` into column `x` from row `from` up, as settled water.
fn pour_from(w: &mut World, x: i64, from: u32, mut units: f64) {
    for y in from..w.config().height {
        if units <= 1e-15 {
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

fn pour(w: &mut World, x: i64, units: f64) {
    pour_from(w, x, 1, units);
}

/// Add `units` to column `x`'s highest wet cell (its surface): rain or a delivery, by hand.
fn nudge(w: &mut World, x: i64, units: f64) {
    let top = (1..w.config().height)
        .rev()
        .find(|&y| w.view().free_at(x, y, 0) > 0.0)
        .expect("fixture: column is wet");
    let got = w.apply(Command::AddWater {
        x,
        y: top,
        z: 0,
        volume_m3: units,
    });
    assert!(
        (got - units).abs() < 1e-15,
        "fixture: the surface cell refused the nudge"
    );
}

fn column(w: &World, x: i64) -> f64 {
    (1..w.config().height)
        .map(|y| w.view().free_at(x, y, 0))
        .sum()
}

fn residual(w: &World) -> f64 {
    w.view().water_residual()
}

/// One substep (fall, then the serial exchange). Returns how many wet columns were asleep at
/// this substep's check, after its wakes.
fn substep(w: &mut World) -> u64 {
    let before = w.water_sleep_stats().asleep;
    fall(w, 1);
    let asleep = w.water_sleep_stats().asleep - before;
    exchange(w, 1);
    asleep
}

/// Substeps until `want` wet columns are asleep at a check; panics after `limit`.
fn settle_until_asleep(w: &mut World, want: u64, limit: usize) {
    for _ in 0..limit {
        if substep(w) == want {
            return;
        }
    }
    panic!(
        "fixture: {want} columns never all asleep in {limit} substeps ({:?})",
        w.water_sleep_stats()
    );
}

/// A pool three columns wide (x = 0, 1, 2) between rock columns 3 and 4 (x wraps, so 4 walls
/// 0's other side), each column filled to 1.5: exactly level, so the exchange moves nothing.
fn level_pool(height: u32, sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(5, height, sleep));
    rock_column(&mut w, 3);
    rock_column(&mut w, 4);
    for x in 0..3 {
        pour(&mut w, x, 1.5);
    }
    w
}

/// 1. A level pool falls asleep, and a sleeper's water does not move at all: no fall, no
///    exchange. Catches columns that never sleep, and sleepers that still trade.
#[test]
fn a_level_pool_sleeps_and_its_sleepers_hold_their_water_exactly() {
    let mut w = level_pool(6, sleep_on());
    settle_until_asleep(&mut w, 3, 4 * REST as usize);
    let held: Vec<f64> = (0..3).map(|x| column(&w, x)).collect();
    let wakes = w.water_sleep_stats().wakes;
    for s in 0..20 {
        assert_eq!(
            substep(&mut w),
            3,
            "substep {s}: a sleeper woke with nothing happening"
        );
    }
    for x in 0..3 {
        assert_eq!(
            column(&w, x),
            held[x as usize],
            "column {x} moved while asleep"
        );
    }
    assert_eq!(w.water_sleep_stats().wakes, wakes);
    assert!(residual(&w).abs() < 1e-12);
}

/// 3. A column sleeps only once its water is packed: a shower falling down an otherwise empty
///    column (no neighbours to trade with, so the exchange never moves its total) must not
///    sleep in mid-air, and when it does sleep its water is on the floor.
#[test]
fn a_falling_shower_sleeps_only_once_it_has_landed() {
    let height = 24;
    let mut w = World::empty(cfg(3, height, sleep_on()));
    rock_column(&mut w, 0);
    rock_column(&mut w, 2);
    w.apply(Command::AddWater {
        x: 1,
        y: height - 2,
        z: 0,
        volume_m3: 0.3,
    });
    let mut slept = false;
    for s in 0..(height as usize + 4 * REST as usize) {
        if substep(&mut w) == 1 {
            slept = true;
            let floor = w.view().free_at(1, 1, 0);
            assert!(
                (floor - 0.3).abs() < 1e-12,
                "substep {s}: asleep with {floor} on the floor of 0.3 (water still in the air)"
            );
        }
    }
    assert!(
        slept,
        "the landed shower never slept: {:?}",
        w.water_sleep_stats()
    );
    assert!(residual(&w).abs() < 1e-12);
}

/// 1 + 9. Rain on one column of a sleeping pool wakes it (its own total drifted) and the wall
///    must not hold the difference back: its sleeping neighbours wake across the faces, the
///    far one never touched directly, and the pool relevels. Catches a wall without a push
///    wake (the water stays heaped on one column forever).
#[test]
fn a_raised_column_wakes_its_sleeping_neighbours_and_the_pool_relevels() {
    let mut w = level_pool(6, sleep_on());
    settle_until_asleep(&mut w, 3, 4 * REST as usize);
    let s0 = w.water_sleep_stats();
    nudge(&mut w, 2, 0.3);
    for _ in 0..RELEVEL {
        substep(&mut w);
    }
    let s1 = w.water_sleep_stats();
    assert!(
        s1.drift_wakes > s0.drift_wakes,
        "rain did not wake its column: {s1:?}"
    );
    assert!(
        s1.push_wakes >= s0.push_wakes + 2,
        "columns 1 and 0 must wake across the wall: {s1:?}"
    );
    // Shared over three columns; a resettled pool may sit a sleeper up to `eps` off an awake
    // neighbour, so two faces of slack.
    let mean = (3.0 * 1.5 + 0.3) / 3.0;
    for x in 0..3 {
        let c = column(&w, x);
        assert!(
            (c - mean).abs() <= 2.0 * EPS,
            "column {x} at {c}, pool level {mean}"
        );
    }
    assert!(residual(&w).abs() < 1e-12);
}

/// 1. A change below `eps` does not wake a sleeper; such changes add up until they pass
///    `eps`, and then it wakes by drift. Catches waking on any change, and an anchor re-taken
///    every substep (a slow leak that never wakes anything).
#[test]
fn sub_eps_nudges_do_not_wake_but_add_up_until_they_do() {
    let mut w = level_pool(6, sleep_on());
    settle_until_asleep(&mut w, 3, 4 * REST as usize);
    let s0 = w.water_sleep_stats();
    for round in 0..2 {
        nudge(&mut w, 1, 0.4 * EPS);
        for s in 0..5 {
            assert_eq!(
                substep(&mut w),
                3,
                "round {round} substep {s}: woke under eps"
            );
        }
    }
    assert_eq!(w.water_sleep_stats().wakes, s0.wakes);
    nudge(&mut w, 1, 0.4 * EPS); // 1.2 eps in all
    substep(&mut w);
    let s1 = w.water_sleep_stats();
    assert_eq!(
        s1.drift_wakes,
        s0.drift_wakes + 1,
        "1.2 eps of drift must wake column 1"
    );
    assert!(residual(&w).abs() < 1e-12);
}

/// 1. A terrain edit beside a sleeper: opening the rock next to a sleeping pool wakes the
///    pool's edge column (an awake dry neighbour stands under its surface) and the water
///    spills into the new room and relevels over four columns.
#[test]
fn opening_the_rock_beside_a_sleeping_pool_lets_it_spill() {
    let mut w = World::empty(cfg(6, 6, sleep_on()));
    for x in 3..6 {
        rock_column(&mut w, x);
    }
    for x in 0..3 {
        pour(&mut w, x, 1.5);
    }
    settle_until_asleep(&mut w, 3, 4 * REST as usize);
    set(&mut w, 3, 1, Material::Air);
    set(&mut w, 3, 2, Material::Air);
    for _ in 0..RELEVEL {
        substep(&mut w);
    }
    let mean = 4.5 / 4.0;
    for x in 0..4 {
        let c = column(&w, x);
        assert!(
            (c - mean).abs() <= 3.0 * EPS,
            "column {x} at {c}, pool level {mean}"
        );
    }
    assert!(residual(&w).abs() < 1e-12);
}

/// 1. A terrain edit inside a sleeper: carving the rock under a sleeping column's water opens
///    a void beneath it. Nothing in the water changed, so only the edit can wake it; once
///    awake its water falls into the hole and the pool follows.
#[test]
fn carving_a_void_under_a_sleepers_water_lets_it_fall() {
    let mut w = World::empty(cfg(5, 7, sleep_on()));
    rock_column(&mut w, 3);
    rock_column(&mut w, 4);
    for x in 0..3 {
        set(&mut w, x, 1, Material::Rock);
        pour_from(&mut w, x, 2, 1.5);
    }
    settle_until_asleep(&mut w, 3, 4 * REST as usize);
    set(&mut w, 1, 1, Material::Air);
    for _ in 0..400 {
        substep(&mut w);
    }
    let hole = w.view().free_at(1, 1, 0);
    assert!(
        hole > 1.0 - EPS,
        "the carved cell under the pool holds only {hole}"
    );
    assert!(residual(&w).abs() < 1e-12);
}

/// Two reservoirs (x = 0 and 4, 2.5 deep) joined only by a full passage roofed at y = 2
/// (x = 1..=3, open at y = 1 alone), rock at 5 and 6.
fn roofed_passage(sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(7, 8, sleep));
    rock_column(&mut w, 5);
    rock_column(&mut w, 6);
    for x in 1..=3 {
        for y in 2..8 {
            set(&mut w, x, y, Material::Rock);
        }
        pour(&mut w, x, 1.0);
    }
    pour(&mut w, 0, 2.5);
    pour(&mut w, 4, 2.5);
    w
}

/// 1. Head through a roofed passage: two reservoirs joined only by a full, roofed passage
///    sleep at one level; rain on one must reach the other, so the passage's sleepers must
///    wake from the pressure, which no surface shows, and not fall asleep while water flows
///    through them (a full column's total does not change while it carries a flow).
///
///    Oracle: the awake run of the same fixture (the passage relaxes slowly, so the awake run
///    is not level after 400 substeps either). Sleep on must end within the sleepers' slack
///    of it: four faces between five wet columns, 4 `eps` per column.
///
///    Was a DEFECT at df0710c4 (sleep on stalled with the near reservoir about 0.33 of a cell
///    above the far one: the full passage columns counted as at rest while water flowed
///    through them, and nothing compared two adjacent sleepers). Fixed by SLEEPING-WATER-R2:
///    at rest now means the exchange proposed nothing out of or into a column, and a sleeper
///    with confined rows is looked at every substep.
#[test]
fn a_roofed_passage_carries_head_to_a_sleeping_reservoir() {
    let mut on = roofed_passage(sleep_on());
    let mut off = roofed_passage(WaterSleep {
        enabled: false,
        ..sleep_on()
    });
    settle_until_asleep(&mut on, 5, 8 * REST as usize);
    nudge(&mut on, 0, 0.4);
    nudge(&mut off, 0, 0.4);
    for _ in 0..400 {
        substep(&mut on);
        substep(&mut off);
    }
    for x in 0..5 {
        let (a, b) = (column(&on, x), column(&off, x));
        assert!(
            (a - b).abs() <= 4.0 * EPS,
            "column {x}: {a} with sleep, {b} awake"
        );
    }
    assert!(residual(&on).abs() < 1e-12);
}

/// Evaporation per tick, in cells of one column (cell area 1 m²), for `draw` cells a tick.
fn evaporation_for(draw: f64) -> f64 {
    draw / DT
}

/// 2. Uniform evaporation over a level sleeping pool: every column loses the same, the pool
///    stays level to the bit and stays asleep, though the total draw is ten `eps`. Catches
///    a missing evaporation discount (drift wakes) or a discount with the wrong sign.
#[test]
fn uniform_evaporation_keeps_a_level_sleeping_pool_asleep_and_level() {
    let draw = 0.25 * EPS;
    let mut c = cfg(5, 6, sleep_on());
    c.evaporation_m_per_s = evaporation_for(draw);
    let mut w = World::empty(c);
    rock_column(&mut w, 3);
    rock_column(&mut w, 4);
    for x in 0..3 {
        pour(&mut w, x, 1.5);
    }
    settle_until_asleep(&mut w, 3, 4 * REST as usize);
    let s0 = w.water_sleep_stats();
    let start = column(&w, 0);
    let ticks = 40;
    for t in 0..ticks {
        evaporate(&mut w);
        for _ in 0..4 {
            assert_eq!(
                substep(&mut w),
                3,
                "tick {t}: a level pool woke under uniform evaporation"
            );
        }
    }
    assert_eq!(w.water_sleep_stats().wakes, s0.wakes);
    let (a, b, d) = (column(&w, 0), column(&w, 1), column(&w, 2));
    assert!(a == b && b == d, "not level: {a}, {b}, {d}");
    assert!(
        (start - a - ticks as f64 * draw).abs() < 1e-9,
        "lost {} of an expected {}",
        start - a,
        ticks as f64 * draw
    );
    assert!(residual(&w).abs() < 1e-12);
}

/// 2. An uneven draw: the middle column is roofed (no sky, no evaporation), its neighbours
///    lose twenty `eps` over the run. Their rest is broken, they wake, and the roofed column's
///    water flows out to them; asleep through it, the middle would stand 20 eps high.
#[test]
fn an_uneven_draw_wakes_the_pool_and_it_relevels() {
    let draw = 0.25 * EPS;
    let height = 6;
    let mut c = cfg(5, height, sleep_on());
    c.evaporation_m_per_s = evaporation_for(draw);
    let mut w = World::empty(c);
    rock_column(&mut w, 3);
    rock_column(&mut w, 4);
    set(&mut w, 1, height - 1, Material::Rock);
    for x in 0..3 {
        pour(&mut w, x, 1.5);
    }
    // Settle without evaporation first (the knob is a field; it only matters once asleep).
    settle_until_asleep(&mut w, 3, 4 * REST as usize);
    let s0 = w.water_sleep_stats();
    for _ in 0..80 {
        evaporate(&mut w);
        for _ in 0..4 {
            substep(&mut w);
        }
    }
    assert!(
        w.water_sleep_stats().wakes > s0.wakes,
        "an uneven draw woke nothing"
    );
    let cols: Vec<f64> = (0..3).map(|x| column(&w, x)).collect();
    let spread = cols.iter().cloned().fold(f64::MIN, f64::max)
        - cols.iter().cloned().fold(f64::MAX, f64::min);
    // Two faces of sleeper slack plus a tick's draw, against 20 eps if nothing moved.
    assert!(
        spread <= 2.0 * EPS + 4.0 * draw,
        "pool spread {spread}: {cols:?}"
    );
    assert!(residual(&w).abs() < 1e-12);
}

/// 5. The x-wrap seam is an ordinary face: a pool across the wrap (x = 4, 5, 0, 1) sleeps,
///    wakes and relevels exactly as the same pool in the interior (x = 1..=4) does.
#[test]
fn sleep_and_wake_across_the_x_wrap_match_an_interior_pool() {
    let run =
        |cols: [i64; 4], rocks: [i64; 2]| -> (Vec<f64>, cubarium_rules::water::sleep::SleepStats) {
            let mut w = World::empty(cfg(6, 6, sleep_on()));
            for x in rocks {
                rock_column(&mut w, x);
            }
            for x in cols {
                pour(&mut w, x, 1.5);
            }
            settle_until_asleep(&mut w, 4, 4 * REST as usize);
            nudge(&mut w, cols[0], 0.4);
            for _ in 0..RELEVEL {
                substep(&mut w);
            }
            assert!(residual(&w).abs() < 1e-12);
            (
                cols.iter().map(|&x| column(&w, x)).collect(),
                w.water_sleep_stats(),
            )
        };
    let (wrapped, ws) = run([4, 5, 0, 1], [2, 3]);
    let (interior, is) = run([1, 2, 3, 4], [0, 5]);
    for k in 0..4 {
        assert!(
            (wrapped[k] - interior[k]).abs() < 1e-9,
            "pool column {k}: {} across the wrap, {} inside",
            wrapped[k],
            interior[k]
        );
    }
    assert_eq!(ws, is, "sleep decisions differ across the wrap");
    // And the far end, reached only across the seam, relevelled.
    let mean = (4.0 * 1.5 + 0.4) / 4.0;
    assert!(
        (wrapped[3] - mean).abs() <= 3.0 * EPS,
        "far end {} of {mean}",
        wrapped[3]
    );
}

/// 6. Serial and Parallel drivers make the same sleep decisions and move the same water
///    (to the rounding the two drivers already agree to awake), on a world wide enough to
///    split into several chunks of columns, with pools straddling the chunk edges and the
///    wrap, sleeping, then raised, then a dam broken across a chunk edge.
#[test]
fn serial_and_parallel_drivers_sleep_and_wake_the_same_columns() {
    let width = 200u32;
    let mut a = World::empty(cfg(width, 6, sleep_on()));
    // Rock every 5th column, offset so pools cover x = 62..=65, 126..=129 and the wrap.
    for x in (0..width as i64).filter(|x| (x + 3) % 5 == 0) {
        rock_column(&mut a, x);
    }
    for x in (0..width as i64).filter(|x| (x + 3) % 5 != 0) {
        pour(&mut a, x, 1.0 + 0.5 * ((x % 4) as f64) / 3.0);
    }
    let mut b = a.clone();
    let (mut serial, mut parallel) = (Serial::default(), Parallel::new(3));
    // Every flow stirs under these knobs, and a column the pipes feed is moved (WATER-CPU: the
    // local exchange no longer clears the pipes' `took`), so the sloshing pools come to exact
    // rest only once their momentum has died: about 1,700 substeps here. The nudges and the
    // dig come after that, so they wake sleepers rather than columns that never slept.
    for s in 0..2000 {
        match s {
            1800 => {
                for w in [&mut a, &mut b] {
                    for x in [0i64, 63, 64, 128, 199] {
                        nudge(w, x, 0.2);
                    }
                }
            }
            1850 => {
                for w in [&mut a, &mut b] {
                    // x = 127 is rock ((127 + 3) % 5 == 0) and on the edge of chunk 1.
                    for y in 1..6 {
                        set(w, 127, y, Material::Air);
                    }
                }
            }
            _ => {}
        }
        fall(&mut a, 1);
        exchange_with(&mut a, &mut serial);
        fall(&mut b, 1);
        exchange_with(&mut b, &mut parallel);
        let worst = a
            .view()
            .free
            .iter()
            .zip(b.view().free)
            .map(|(x, y)| (x - y).abs())
            .fold(0.0, f64::max);
        assert!(
            worst <= 1e-9,
            "substep {s}: serial and parallel water differ by {worst}"
        );
        assert_eq!(
            a.water_sleep_stats(),
            b.water_sleep_stats(),
            "substep {s}: sleep decisions"
        );
    }
    let st = a.water_sleep_stats();
    assert!(
        st.sleeps > 0 && st.push_wakes > 0 && st.drift_wakes > 0,
        "scenario too quiet: {st:?}"
    );
    assert!(residual(&a).abs() < 1e-11 && residual(&b).abs() < 1e-11);
}

/// A reservoir (x = 0, 1, 4 cells deep) behind a rock wall (x = 2) beside a shallow pool
/// (x = 3..=7, 1.5 deep), rock at 8 and 9.
fn dam(sleep: WaterSleep) -> World {
    let mut w = World::empty(cfg(10, 8, sleep));
    for x in [2, 8, 9] {
        rock_column(&mut w, x);
    }
    pour(&mut w, 0, 4.0);
    pour(&mut w, 1, 4.0);
    for x in 3..=7 {
        pour(&mut w, x, 1.5);
    }
    w
}

fn break_dam(w: &mut World) {
    for y in 1..8 {
        set(w, 2, y, Material::Air);
    }
}

/// 7. With nothing asleep the sleeping exchange is the plain one: sleep off, and sleep on with
///    a rest window longer than the run, move the same water to the bit through a dam break.
///    And switching sleep off on a world with sleepers makes it step like a never-slept copy.
///    (Absolute pre-change levels are pinned by `core.rs` and `settle_tests`, sleep off.)
#[test]
fn with_nothing_asleep_the_exchange_is_the_plain_one() {
    let mut off = dam(WaterSleep {
        enabled: false,
        ..sleep_on()
    });
    let mut never = dam(WaterSleep {
        rest_substeps: u32::MAX,
        ..sleep_on()
    });
    for s in 0..120 {
        if s == 10 {
            break_dam(&mut off);
            break_dam(&mut never);
        }
        substep(&mut off);
        assert_eq!(substep(&mut never), 0);
        assert_eq!(off.view().free, never.view().free, "substep {s}");
    }

    let mut slept = dam(sleep_on());
    settle_until_asleep(&mut slept, 7, 8 * REST as usize);
    slept.set_water_sleep(WaterSleep {
        enabled: false,
        ..sleep_on()
    });
    let mut plain = slept.clone();
    break_dam(&mut slept);
    break_dam(&mut plain);
    for s in 0..60 {
        substep(&mut slept);
        substep(&mut plain);
        assert_eq!(
            slept.view().free,
            plain.view().free,
            "after switching off, substep {s}"
        );
    }
}

/// 8. A clone steps exactly like its original, sleepers and all, cloned between substeps.
#[test]
fn a_clone_between_substeps_steps_exactly_like_its_original() {
    let mut a = dam(sleep_on());
    settle_until_asleep(&mut a, 7, 8 * REST as usize);
    let mut b = a.clone();
    assert_eq!(a.water_sleep_stats(), b.water_sleep_stats());
    for s in 0..80 {
        if s == 5 {
            nudge(&mut a, 5, 0.5 * EPS);
            nudge(&mut b, 5, 0.5 * EPS);
        }
        if s == 20 {
            break_dam(&mut a);
            break_dam(&mut b);
        }
        assert_eq!(
            substep(&mut a),
            substep(&mut b),
            "substep {s}: asleep counts"
        );
        assert_eq!(a.view().free, b.view().free, "substep {s}");
    }
    assert_eq!(a.water_sleep_stats(), b.water_sleep_stats());
}

/// 8. The same, cloned between a substep's fall and its exchange (the phases are public and
///    the schedule calls them one by one).
///
///    Was a DEFECT at df0710c4 (`SleepCache::clone` cleared `checked`, so the clone's next
///    exchange ran every column awake). Fixed by SLEEPING-WATER-R2: the clone keeps it.
#[test]
fn a_clone_between_fall_and_exchange_steps_exactly_like_its_original() {
    let mut a = dam(sleep_on());
    settle_until_asleep(&mut a, 7, 8 * REST as usize);
    nudge(&mut a, 3, 0.2); // something awake beside sleepers
    fall(&mut a, 1);
    let mut b = a.clone();
    exchange(&mut a, 1);
    exchange(&mut b, 1);
    assert_eq!(
        a.view().free,
        b.view().free,
        "the clone's first exchange differs"
    );
    for s in 0..40 {
        substep(&mut a);
        substep(&mut b);
        assert_eq!(a.view().free, b.view().free, "substep {s}");
    }
    assert_eq!(a.water_sleep_stats(), b.water_sleep_stats());
}

/// 9. Against an awake run: the dam breaks into a sleeping pool. Sleepers never stall the
///    flow: the front reaches the far end of the pool at most one substep per sleeping column
///    after the awake run's (a woken column runs the substep after the push that woke it;
///    the awake exchange carries head across a submerged pool within a substep, so the awake
///    front is faster than the wake front), and the settled water ends within the sleepers'
///    slack of the awake run's.
///
///    The bound: a sleeper wakes when an awake neighbour's surface differs by more than `eps`,
///    so at the end each face of the settled pool carries at most about `eps` of step; over
///    the 7 faces between 8 wet columns that is a column at most 7 `eps` from the mean,
///    which the awake run has reached (its 8-column slowest mode is long gone after 600
///    substeps). Far below what a stalled sleeper leaves (the reservoir 2 cells high).
#[test]
fn sleep_on_tracks_an_awake_dam_break_within_eps_and_never_stalls() {
    let mut on = dam(sleep_on());
    let mut off = dam(WaterSleep {
        enabled: false,
        ..sleep_on()
    });
    settle_until_asleep(&mut on, 7, 8 * REST as usize);
    for _ in 0..12 {
        substep(&mut off);
    }
    break_dam(&mut on);
    break_dam(&mut off);
    let (mut arrive_on, mut arrive_off) = (None, None);
    for s in 0..600 {
        substep(&mut on);
        substep(&mut off);
        if arrive_on.is_none() && column(&on, 7) > 1.5 + 10.0 * EPS {
            arrive_on = Some(s);
        }
        if arrive_off.is_none() && column(&off, 7) > 1.5 + 10.0 * EPS {
            arrive_off = Some(s);
        }
        assert!(residual(&on).abs() < 1e-11, "substep {s}: ledger");
    }
    let (ton, toff) = (
        arrive_on.expect("front never reached x = 7 (sleep on)"),
        arrive_off.unwrap(),
    );
    // One substep per sleeping column crossed (5 of them), the wake front's documented pace.
    assert!(
        ton <= toff + 5,
        "front reached the far end at substep {ton}, awake run at {toff}"
    );
    let cols = [0i64, 1, 3, 4, 5, 6, 7];
    for x in cols {
        let (a, b) = (column(&on, x), column(&off, x));
        assert!(
            (a - b).abs() <= 7.0 * EPS,
            "column {x}: {a} asleep-able, {b} awake"
        );
    }
    let total = |w: &World| cols.iter().map(|&x| column(w, x)).sum::<f64>() + column(w, 2);
    assert!((total(&on) - total(&off)).abs() < 1e-9);
}
