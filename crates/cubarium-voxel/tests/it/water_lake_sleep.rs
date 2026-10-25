//! **LAKE-SLEEP**: still lakes sleep under the virtual pipes. A sky-open face whose surfaces
//! differ by no more than the still head and whose flow is no faster than the still speed
//! moves water without keeping a column awake; asleep sky-open columns joined under water form
//! a pool that shares every change reaching it (evaporation, a slow feed, water over a still
//! face), so it rises and falls as one body; a member whose own change is off its pool's mean
//! by more than the pool's wake amount, or that stands off a neighbour outside its pool over a
//! conducting face, wakes.
//!
//! Oracles: conservation, hand-worked volumes (uniform evaporation off every sky column), the
//! same world stepped with sleeping off, and the serial driver against the pooled one. Small
//! bedrock `World::empty` fixtures at the live cell size (0.125 m), no pores (nothing soaks
//! in); every knob the rule reads is set here, never read from the defaults, and every bound
//! is derived from those knobs.

use cubarium_voxel::{Command, Config, DT, Material, Pipes, WaterSleep, World};

/// The test's still head, cells, and still speed, m/s; a sleeper wakes at `WAKE` times them.
const STILL_HEAD: f64 = 1e-4;
const STILL_SPEED: f64 = 1e-3;
const WAKE: f64 = 2.0;
/// The test's pool wake amount, cells.
const POOL_WAKE: f64 = 1e-2;
/// Retention and held film, m.
const RETAIN_M: f64 = 0.002;
const HOLD_M: f64 = 5e-4;
const VOXEL: f64 = 0.125;

fn sleep(enabled: bool) -> WaterSleep {
    WaterSleep {
        enabled,
        eps: 1e-6,
        rest_substeps: 8,
        still_head_cells: STILL_HEAD,
        still_speed_m_per_s: STILL_SPEED,
        wake_factor: WAKE,
        pool_wake_cells: POOL_WAKE,
    }
}

fn cfg(width: u32, height: u32, depth: u32, enabled: bool) -> Config {
    Config {
        width,
        height,
        depth,
        voxel_m: VOXEL,
        seed: 5,
        water_substeps: 4,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: 0.0,
        closed_water_budget: false,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        spring_k_m2_per_s: 0.0,
        film_retention_rock_m: RETAIN_M,
        film_retention_soil_m: RETAIN_M,
        film_hold_m: HOLD_M,
        free_transfer_cap: 0.0,
        free_flow_deadband: 1e-6,
        water_sleep: sleep(enabled),
        pipes: Pipes {
            enabled: true,
            manning_rock: 0.035,
            manning_soil: 0.03,
            cfl: 0.7,
            max_steps: 16,
            theta: 1.0,
            froude_max: 0.0,
            damping_per_s: 1.0,
            damping_depth_m: 0.05,
            spring_pool_columns: 9,
            stop_m2_per_s: 1e-6,
            ..Pipes::default()
        },
        ..Config::default()
    }
}

fn rock(w: &mut World, x: i64, z: u32, ys: std::ops::RangeInclusive<u32>) {
    for y in ys {
        w.apply(Command::SetMaterial {
            x,
            y,
            z,
            material: Material::Bedrock,
        });
    }
}

/// `cells` of settled water into column `(x, z)` from row `from` up.
fn pour(w: &mut World, x: i64, z: u32, from: u32, cells: f64) {
    let cell = w.config().voxel_volume();
    let mut left = cells * cell;
    for y in from..w.config().height {
        if left <= 1e-15 * cell {
            break;
        }
        left -= w.apply(Command::AddWater {
            x,
            y,
            z,
            volume_m3: left,
        });
    }
    assert!(left <= 1e-12 * cell, "fixture: column {x},{z} refused {left}");
}

/// Water in column `(x, z)`, cells.
fn column(w: &World, x: i64, z: u32) -> f64 {
    let v = w.view();
    (0..w.config().height).map(|y| v.free_at(x, y, z)).sum()
}

fn col_index(w: &World, x: i64, z: u32) -> usize {
    z as usize * w.config().width as usize + x as usize
}

/// A basin `x = 1..=8`, `z = 0..=3` on the floor (row 0 solid), bedrock walls at `x = 0` and
/// `x = 9`, each column holding `depth` cells from row 1: 32 level columns, under `evap` m/s
/// of evaporation.
const LAKE_X: std::ops::RangeInclusive<i64> = 1..=8;
const LAKE_Z: u32 = 4;
fn lake(enabled: bool, depth: f64, evap: f64) -> World {
    let mut c = cfg(10, 8, LAKE_Z, enabled);
    c.evaporation_m_per_s = evap;
    let mut w = World::empty(c);
    for z in 0..LAKE_Z {
        rock(&mut w, 0, z, 1..=7);
        rock(&mut w, 9, z, 1..=7);
        for x in LAKE_X {
            pour(&mut w, x, z, 1, depth);
        }
    }
    w
}

fn lake_cols() -> impl Iterator<Item = (i64, u32)> {
    LAKE_X.flat_map(|x| (0..LAKE_Z).map(move |z| (x, z)))
}

/// Asleep wet columns per substep over the next `ticks` ticks, stepping on one thread.
fn asleep_share(w: &mut World, ticks: u32, mut each: impl FnMut(&mut World)) -> f64 {
    let s0 = w.water_sleep_stats();
    for _ in 0..ticks {
        each(w);
        w.step_with(1);
    }
    let s1 = w.water_sleep_stats();
    assert!(s1.wet > s0.wet, "fixture: nothing wet");
    (s1.asleep - s0.asleep) as f64 / (s1.wet - s0.wet) as f64
}

/// A slow feed: `q` m³/s into the lake's corner column `(1, 0)`, at its surface, a tick's
/// worth.
fn feed(w: &mut World, q: f64) {
    feed_for(w, q, DT);
}

/// `q` m³/s into column `(1, 0)` for `dt` seconds.
fn feed_for(w: &mut World, q: f64, dt: f64) {
    let v = q * dt;
    let mut left = v;
    for y in 1..w.config().height {
        if left <= 1e-18 {
            break;
        }
        left -= w.apply(Command::AddWater {
            x: 1,
            y,
            z: 0,
            volume_m3: left,
        });
    }
    assert!(left <= 1e-18, "the feed was refused");
}

/// **1. A still lake under evaporation sleeps and loses exactly the evaporated volume.** 32
/// level columns of 3.5 cells; evaporation `e` takes `e DT Δx²` from every sky column each
/// tick, so after `T` ticks the lake holds `32 (3.5 − T e DT / Δx)` cells, level to rounding.
/// Defect caught: evaporation waking a level pool (it would not sleep), a share that creates
/// or loses water, a pool that drifts out of level.
#[test]
fn a_still_lake_under_evaporation_sleeps_and_loses_the_evaporated_volume() {
    let e = 2e-5;
    let mut w = lake(true, 3.5, e);
    let start: f64 = lake_cols().map(|(x, z)| column(&w, x, z)).sum();
    let settle = asleep_share(&mut w, 40, |_| {});
    assert!(settle > 0.0, "fixture: nothing ever slept");
    let ticks = 400;
    let share = asleep_share(&mut w, ticks, |_| {});
    assert!(share >= 0.95, "a still evaporating lake slept {share:.3} of its column-substeps");
    let per_tick = e * DT / VOXEL;
    let expect = start - 32.0 * per_tick * f64::from(ticks + 40);
    let now: f64 = lake_cols().map(|(x, z)| column(&w, x, z)).sum();
    assert!((now - expect).abs() < 1e-9, "the lake holds {now}, evaporation leaves {expect}");
    let (lo, hi) = lake_cols()
        .map(|(x, z)| column(&w, x, z))
        .fold((f64::MAX, f64::MIN), |(a, b), v| (a.min(v), b.max(v)));
    assert!(hi - lo < 1e-9, "the lake is not level: {lo} .. {hi}");
    assert!(w.view().water_residual().abs() < 1e-12);
}

/// One tick of [`cubarium_voxel::water::step`]'s phases on one thread with `q` m³/s fed into
/// `(1, 0)` before every substep's fall, a substep's share at a time, as the live spring is
/// delivered under the pipes (a tick's worth at once is a pulse: on this small basin it rings).
fn tick_fed(w: &mut World, q: f64) {
    use cubarium_voxel::water;
    let substeps = w.config().water_substeps.max(1);
    let dt = DT / f64::from(substeps);
    water::begin(w);
    water::rain(w);
    water::evaporate(w);
    for _ in 0..substeps {
        feed_for(w, q, dt);
        water::infiltrate(w, dt, 1);
        water::fall(w, 1);
        water::exchange(w, 1);
    }
    water::drain(w, 1);
    water::water_table(w, 1);
    water::spring(w);
    water::outlet(w);
    w.advance_tick();
}

/// Asleep wet columns per substep over the next `ticks` fed ticks.
fn asleep_share_fed(w: &mut World, ticks: u32, q: f64) -> f64 {
    let s0 = w.water_sleep_stats();
    for _ in 0..ticks {
        tick_fed(w, q);
    }
    let s1 = w.water_sleep_stats();
    assert!(s1.wet > s0.wet, "fixture: nothing wet");
    (s1.asleep - s0.asleep) as f64 / (s1.wet - s0.wet) as f64
}

/// **2. A lake carrying a slow through-flow sleeps, and stands where the awake lake does.**
/// The same lake fed 2e-5 m³/s at one corner and losing it to evaporation everywhere (so every
/// column carries some of the feed across the lake, as a terrarium lake carries its creek to
/// its floor drain). The feed's faces are still by hand: at most `q = Q / Δx` per metre at the
/// corner, `S = q d / (g h)` with damping `d` = 1/s at `h` ≈ 0.44 m, ~4e-5 cells of head and
/// ~0.4 mm/s, under both still thresholds. So the lake sleeps; the share spreads the feed the
/// way that micrometre head would. Bound: with the same water (conservation), each column
/// stands within the lake's length in faces times the waking head of the awake run (a frozen
/// shape cannot drift further before a face wakes). Ledger exact over 400 ticks. Defect caught:
/// a lake whose every column moves water never sleeping (the rule before), or sleeping and
/// piling the feed in its corner.
#[test]
fn a_lake_carrying_a_slow_through_flow_sleeps_and_stands_where_the_awake_lake_does() {
    let q = 2e-5;
    let e = q / (32.0 * VOXEL * VOXEL);
    let (mut on, mut off) = (lake(true, 3.5, e), lake(false, 3.5, e));
    for _ in 0..600 {
        tick_fed(&mut off, q);
    }
    let _ = asleep_share_fed(&mut on, 200, q);
    let share = asleep_share_fed(&mut on, 400, q);
    assert!(share >= 0.8, "a through-flow lake slept {share:.3} of its column-substeps");
    let bound = 8.0 * WAKE * STILL_HEAD;
    for (x, z) in lake_cols() {
        let (a, b) = (column(&on, x, z), column(&off, x, z));
        assert!((a - b).abs() <= bound, "column ({x}, {z}): {a} asleep, {b} awake (bound {bound})");
    }
    assert!(on.view().water_residual().abs() < 1e-12, "ledger: {}", on.view().water_residual());
}

/// The lake with an outlet: the wall at `x = 9` lowered to row 3 in the middle rows
/// (`z = 1, 2`), so a lake standing at 3.5 (surface row 4.5 over the floor at row 1) spills over
/// a 1.5-cell sill into a channel at `x = 10..=13` on the floor that drains into a sink basin at
/// `x = 14..=17` (walls round it at `x = 18..=19`).
fn outlet_lake(on: bool) -> World {
    let mut w = World::empty(cfg(20, 8, LAKE_Z, on));
    for z in 0..LAKE_Z {
        rock(&mut w, 0, z, 1..=7);
        let top = if z == 1 || z == 2 { 3 } else { 7 };
        rock(&mut w, 9, z, 1..=top);
        for x in 10..=13 {
            if z == 1 || z == 2 {
                rock(&mut w, x, z, 1..=(3 - (x as u32 - 10) / 2));
            } else {
                rock(&mut w, x, z, 1..=7);
            }
        }
        for x in 18..=19 {
            rock(&mut w, x, z, 1..=7);
        }
        for x in LAKE_X {
            pour(&mut w, x, z, 1, 3.5);
        }
    }
    w
}

/// **3. A lake draining through one outlet keeps flowing.** With sleeping on, the outlet's
/// sill columns are never asleep while water runs over them, and after 20 s the lake has lost
/// what the awake lake lost, to within what sleeping may hold each lake column off the awake
/// run (the lake's length in faces times the waking head, on each of 32 columns). Defect
/// caught: a draining lake put to sleep (the drain stalls, or its body never draws down), a
/// sill column asleep with water crossing it.
#[test]
fn a_lake_draining_through_one_outlet_keeps_flowing() {
    let (mut on, mut off) = (outlet_lake(true), outlet_lake(false));
    let sill = [col_index(&on, 9, 1), col_index(&on, 9, 2)];
    let start: f64 = lake_cols().map(|(x, z)| column(&on, x, z)).sum();
    let mut sill_asleep = 0;
    for _ in 0..400 {
        on.step_with(1);
        off.step_with(1);
        let flowing = column(&on, 9, 1) + column(&on, 9, 2) > 2.0 * (RETAIN_M + HOLD_M) / VOXEL;
        if flowing && sill.iter().any(|&c| on.water_column_asleep(c)) {
            sill_asleep += 1;
        }
    }
    let lost = |w: &World| start - lake_cols().map(|(x, z)| column(w, x, z)).sum::<f64>();
    assert!(lost(&off) > 1.0, "fixture: the awake lake hardly drained ({} cells)", lost(&off));
    assert_eq!(sill_asleep, 0, "the outlet's sill slept with water running over it");
    let bound = 32.0 * 8.0 * WAKE * STILL_HEAD;
    assert!(
        (lost(&on) - lost(&off)).abs() <= bound,
        "asleep the lake lost {} cells, awake {} (bound {bound})",
        lost(&on),
        lost(&off)
    );
    assert!(on.view().water_residual().abs() < 1e-12);
}

/// **4. A sleeping lake wakes and levels when water is poured on one side, and the pour is not
/// teleported.** Half a cell onto the corner column `(1, 0)` of a sleeping lake: its own
/// change is fifty times the pool's wake amount, so it wakes and keeps it; in that substep the
/// far corner `(8, 3)` gains nothing (a share would have handed it 0.5 / 32 cells at once).
/// Then the pour spreads by the pipes: 30 s on, every column stands within the waking head per
/// face across the lake of the awake run's, and both are level to that. Defect caught: a pour
/// shared instantly over the pool (a pop), a pool that never wakes, a lake that sleeps tilted.
#[test]
fn a_sleeping_lake_wakes_and_levels_when_water_is_poured_on_one_side() {
    let (mut on, mut off) = (lake(true, 3.0, 0.0), lake(false, 3.0, 0.0));
    let _ = asleep_share(&mut on, 40, |_| {});
    let share = asleep_share(&mut on, 40, |_| {});
    assert!(share >= 0.95, "fixture: the lake did not sleep ({share:.3})");
    for _ in 0..80 {
        off.step_with(1);
    }
    let wakes = on.water_sleep_stats().wakes;
    let far = column(&on, 8, 3);
    for w in [&mut on, &mut off] {
        pour(w, 1, 0, 4, 0.5);
    }
    // One substep of the tick: the fall and the exchange.
    cubarium_voxel::water::fall(&mut on, 1);
    cubarium_voxel::water::exchange(&mut on, 1);
    assert!(
        (column(&on, 8, 3) - far).abs() < 1e-9,
        "the far corner changed by {} in the pour's first substep",
        column(&on, 8, 3) - far
    );
    for _ in 0..3 {
        cubarium_voxel::water::fall(&mut on, 1);
        cubarium_voxel::water::exchange(&mut on, 1);
    }
    on.advance_tick();
    assert!(on.water_sleep_stats().wakes > wakes, "the pour woke nothing");
    for _ in 0..600 {
        on.step_with(1);
    }
    for _ in 0..601 {
        off.step_with(1);
    }
    let bound = 8.0 * WAKE * STILL_HEAD;
    let mut levels = Vec::new();
    for (x, z) in lake_cols() {
        let (a, b) = (column(&on, x, z), column(&off, x, z));
        assert!((a - b).abs() <= bound, "column ({x}, {z}): {a} asleep, {b} awake");
        levels.push(a);
    }
    let spread = levels.iter().cloned().fold(f64::MIN, f64::max) - levels.iter().cloned().fold(f64::MAX, f64::min);
    assert!(spread <= bound, "the lake stands tilted by {spread} cells after the pour");
    assert!(on.view().water_residual().abs() < 1e-12);
}

/// **5. A sleeping pool fed over its sill spills.** A pool at `x = 1..=4` (one row deep) stands
/// at 1.9 cells against a dry shelf at `x = 5` whose top is row 2 (a sill 0.1 cells over the
/// pool's surface), beyond which the floor drops to a dry basin at `x = 6..=9`. The pool sleeps;
/// a slow feed into `x = 1` is shared over it (no face of the pool stirs), so it rises over the
/// sill; then its edge column stands over the dry shelf by more than the waking head on a face
/// that conducts, and it must wake and spill as the awake pool does. Bound: the basin's water
/// asleep against awake, within the pool's length in faces times the waking head on each of
/// its 4 columns. Defect caught: a sleeping pool that rises through a sill and never spills (a
/// pool member's drift that no longer makes anything look).
#[test]
fn a_sleeping_pool_fed_over_its_sill_spills() {
    let mk = |on: bool| {
        let mut w = World::empty(cfg(12, 6, 1, on));
        rock(&mut w, 0, 0, 1..=5);
        rock(&mut w, 5, 0, 1..=2);
        for x in 10..=11 {
            rock(&mut w, x, 0, 1..=5);
        }
        for x in 1..=4 {
            pour(&mut w, x, 0, 1, 1.9);
        }
        w
    };
    let (mut on, mut off) = (mk(true), mk(false));
    let share = asleep_share(&mut on, 80, |_| {});
    assert!(share > 0.5, "fixture: the pool did not sleep ({share:.3})");
    for _ in 0..80 {
        off.step_with(1);
    }
    // 0.8 cells over 20 s into the pool's first column, 2e-3 cells a tick, far under the pool's
    // wake amount: shared, it raises the pool 0.2 cells in all, 0.1 over the sill.
    let q = 4.0 * 0.2 * on.config().voxel_volume() / (400.0 * DT);
    let basin = |w: &World| (6..=9).map(|x| column(w, x, 0)).sum::<f64>();
    for _ in 0..400 {
        feed(&mut on, q);
        feed(&mut off, q);
        on.step_with(1);
        off.step_with(1);
    }
    for _ in 0..400 {
        on.step_with(1);
        off.step_with(1);
    }
    assert!(basin(&off) > 0.2, "fixture: the awake pool did not spill ({})", basin(&off));
    let bound = 4.0 * 4.0 * WAKE * STILL_HEAD;
    assert!(
        (basin(&on) - basin(&off)).abs() <= bound,
        "the basin holds {} asleep, {} awake (bound {bound})",
        basin(&on),
        basin(&off)
    );
    assert!(on.view().water_residual().abs() < 1e-12);
}

/// **6. The serial and pooled drivers share the same water to the bit.** A lake 64 columns
/// round and 8 deep (512 columns: the pooled driver's floor) under evaporation and a slow feed,
/// poured on at tick 60 and split by a wall at tick 90: every tick's water and sleep counts
/// equal on 1 and 4 threads. Defect caught: a pool sum taken in thread order, a member shared
/// twice, a join that depends on which thread saw a sleeper first.
#[test]
fn serial_and_pooled_drivers_share_the_same_water_to_the_bit() {
    let run = |threads: usize| {
        let mut c = cfg(64, 6, 8, true);
        c.evaporation_m_per_s = 1e-5;
        let mut w = World::empty(c);
        for z in 0..8 {
            for x in 0..64 {
                if x == 0 {
                    rock(&mut w, x, z, 1..=5);
                } else {
                    pour(&mut w, x, z, 1, 2.5 + 0.25 * f64::from((x as u32 / 16) % 2));
                }
            }
        }
        let mut out = Vec::new();
        for t in 0..150 {
            if t == 60 {
                pour(&mut w, 40, 3, 4, 0.4);
            }
            if t == 90 {
                for z in 0..8 {
                    rock(&mut w, 32, z, 1..=5);
                }
            }
            feed(&mut w, 2e-5);
            w.step_with(threads);
            out.push((w.view().free.iter().map(|f| f.to_bits()).collect::<Vec<_>>(), w.water_sleep_stats()));
        }
        assert!(w.view().water_residual().abs() < 1e-11);
        out
    };
    let serial = run(1);
    let st = serial.last().expect("ran").1;
    assert!(st.sleeps > 0 && st.pooled > 0 && st.wakes > 0, "scenario too quiet: {st:?}");
    let pooled = run(4);
    for (t, (a, b)) in serial.iter().zip(&pooled).enumerate() {
        assert!(a.0 == b.0, "tick {t}: water differs between 1 and 4 threads");
        assert_eq!(a.1, b.1, "tick {t}: sleep counts differ");
    }
}
