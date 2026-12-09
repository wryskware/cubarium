//! **LAKE-DRAWDOWN, the independent test pass** (`design/lake-drawdown-plan-2026-12-08.md`
//! items 1 to 4; `Core::drawdown`). Beside the implementer's `lake_drawdown_tests.rs`, these
//! cover a save made mid-drought, a return cut short by the wet season and carried into the
//! next drought, the return's stop at the set point, the lake following the moving table, and
//! the GPU backend's spring refunds under the drawdown.
//!
//! The world, built by hand: 8 x 8 x 4 cells of 0.25 m (a 2 m x 1 m footprint, 2 m²), open
//! budget, no rain, evaporation, outlet or head-driven spring. A lake over x 0..4 (16 floor
//! cells, 1 m², walled by rock and the world's edges, so its area never changes) on the
//! bedrock, water in rows 1 to 3: its surface stands at 1.0 m, the datum row 4. Rock land over
//! x 4..8 to 1.25 m with the spring on it. The aquifer: porosity 0.3, 0.6 m³ a metre of
//! head, starting at 1.0 m with the lake. So a metre of table holds `S` = 1.6 m³ with the lake
//! full, and with vertical walls that holds at every level: a draw of `r` m a game day is
//! `r · 1.6 / 60` m³/s on the one-minute day, and lowers table and lake by `r` a day.
//!
//! The Core: a base flow of 1e-5 m³/s (negligible beside the drawdown's rates, but the pump
//! runs, which the return needs), no surge, no dry-season pump, and a set point of 0.05 m³
//! (3 cm of table) that the reservoir holds from the start, so a return that overshoots
//! the set point is visible. The season: the first `dry_days` of each one-minute day is dry.

use super::gpu;
use crate::raised::RaisedLake;
use crate::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use crate::{Command, Config, Core, DT, Material, TICK_HZ, World};

const DAY_S: f64 = 60.0;
const VOX: f64 = 0.25;
const DATUM_ROW: u32 = 4;
const DATUM_M: f64 = 1.0;
const PORE_M3_PER_M: f64 = 0.6;
const LAKE_M2: f64 = 1.0;
/// m³ a metre of table with the lake full: the aquifer's pore space and the lake.
const S: f64 = PORE_M3_PER_M + LAKE_M2;
const BASE: f64 = 1e-5;
const SET_S: f64 = 5000.0;
const SET_M3: f64 = SET_S * BASE;
const SPRING: (u32, u32, u32) = (6, 5, 1);

fn climate(dry_days: f64) -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.rh_max = 1e9;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
    }
    c.wet_trend_sd = 0.0;
    c.dry_season = true;
    c.dry_season_every_days = 1.0;
    c.dry_season_len_days = dry_days;
    c.dry_season_phase_days = 0.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_season_warm_c = 0.0;
    c
}

/// The Core with the drawdown on: `draw` and `ret` in metres of table a game day, the floor
/// `low` metres under the datum, the lake's allowed lag `lag` metres.
fn core(draw: f64, low: f64, ret: f64, lag: f64) -> Core {
    Core {
        enabled: true,
        seep_per_pump: 2.0,
        reservoir_set_s: SET_S,
        reservoir_cap_s: SET_S,
        surge_per_pump: 0.0,
        surge_band_s: 3.0,
        dry_pump_share: 0.0,
        drawdown: true,
        dry_draw_m_per_day: draw,
        low_water_m: low,
        return_m_per_day: ret,
        lake_lag_m: lag,
    }
}

fn world(core: Core, dry_days: f64) -> World {
    let mut w = World::empty(Config {
        width: 8,
        height: 8,
        depth: 4,
        voxel_m: VOX,
        closed_water_budget: false,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        // Raised by the set point, which goes into the reservoir below.
        initial_aquifer_head_m: DATUM_M + SET_M3 / PORE_M3_PER_M,
        aquifer_porosity: 0.3,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: BASE,
        reentry_from_aquifer: true,
        reentry_floor_head_m: 0.3,
        outlet_m3_per_s: 0.0,
        lake_drain_m2_per_s: 1e-3,
        core,
        day: DayClock { mode: DayMode::Off, length_min: DAY_S / 60.0, ..DayClock::default() },
        climate: climate(dry_days),
        water_backend: crate::WaterBackend::Cpu,
        ..Config::default()
    });
    assert!(w.view().material_at(0, 0, 0).is_solid(), "the fixture's lake stands on bedrock");
    for x in 4..8 {
        for z in 0..4 {
            for y in 1..=4 {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
    let cell = w.config.voxel_volume();
    for x in 0..4u32 {
        for z in 0..4 {
            for y in 1..=3 {
                assert_eq!(w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: cell }), cell);
            }
            w.lake_drain.push((x, 1, z));
        }
    }
    w.lake_datum_y = Some(DATUM_ROW);
    w.set_spring_cell(Some(SPRING));
    assert_eq!(w.reservoir_m3, 0.0, "the fixture founds the reservoir empty");
    w.aquifer_m3 -= SET_M3;
    w.reservoir_m3 += SET_M3;
    w.ledger.core_seep += SET_M3;
    assert!((head(&w) - DATUM_M).abs() < 1e-12 && (surface(&w) - DATUM_M).abs() < 1e-12);
    w
}

fn head(w: &World) -> f64 {
    w.config.aquifer_head_m(w.aquifer_m3)
}

/// The lake's surface, m: its floor at one cell up plus its water spread over its 16 columns.
fn surface(w: &World) -> f64 {
    let mut cells = 0.0;
    for x in 0..4 {
        for z in 0..4 {
            for y in 1..8 {
                cells += w.free[w.config.index(x, y, z)];
            }
        }
    }
    VOX + cells / 16.0 * VOX
}

/// The table and the lake together: the level of the water they hold, volume-weighted (the
/// table's pore space and the lake's area). With the reservoir it is the conserved measure.
fn level(w: &World) -> f64 {
    (PORE_M3_PER_M * head(w) + LAKE_M2 * surface(w)) / S
}

fn ticks(s: f64) -> u64 {
    (s * f64::from(TICK_HZ)).round() as u64
}

fn run_to(w: &mut World, tick: u64) {
    while w.tick < tick {
        w.step_with(1);
    }
}

/// **A save written mid-drought reloads and recovers like an unbroken run.** The draw takes
/// 1.5 m a day toward a floor 0.5 m down (reached 20 s into a 30 s dry season); the save is
/// made at 15 s, when 0.375 m of the combined level has gone (the table leads the lake by
/// its lag, so their volume-weighted level is the measure). The reload keeps the stores to the bit, the lake's datum and
/// floor (without which the drawdown stops acting), and the Core's settings; from there both
/// runs fall to the floor, and a return of 1.25 m a day (0.5 m in 24 s of a 30 s wet season)
/// brings both back to the start, conserving the water.
#[test]
fn a_save_mid_drought_reloads_and_recovers_like_an_unbroken_run() {
    let mut a = world(core(1.5, 0.5, 1.25, 0.125), 0.5);
    run_to(&mut a, ticks(15.0));
    assert!(a.in_dry_season());
    assert!((level(&a) - (DATUM_M - 0.375)).abs() < 0.01, "mid-fall at the save: level {}", level(&a));
    assert!(head(&a) < surface(&a), "the table leads the falling lake");

    let mut b = World::load(&a.save()).expect("the mid-drought save loads");
    assert_eq!(b.tick, a.tick);
    assert_eq!(b.reservoir_m3.to_bits(), a.reservoir_m3.to_bits(), "the reservoir survives the save");
    assert_eq!(b.aquifer_m3.to_bits(), a.aquifer_m3.to_bits(), "the aquifer survives the save");
    assert_eq!(b.ledger.core_seep.to_bits(), a.ledger.core_seep.to_bits());
    assert_eq!(b.lake_datum_y(), Some(DATUM_ROW), "the lake's datum survives the save");
    assert_eq!(b.lake_drain(), a.lake_drain(), "the lake's floor survives the save");
    assert_eq!(b.config.core, a.config.core, "the Core's drawdown settings survive the save");
    assert!(b.in_dry_season());
    let total = b.view().stored_m3();
    assert!((total - a.view().stored_m3()).abs() < 1e-12);

    let floor = DATUM_M - 0.5;
    let end_dry = ticks(30.0);
    run_to(&mut a, end_dry);
    run_to(&mut b, end_dry);
    for (label, w) in [("unbroken", &a), ("reloaded", &b)] {
        assert!((head(w) - floor).abs() < 0.01, "{label}: the fall reaches the floor: {}", head(w));
    }
    assert!((head(&a) - head(&b)).abs() < 1e-3, "the falls agree: {} and {}", head(&a), head(&b));

    // The wet season's last tick (the next day's drought starts at 60 s).
    run_to(&mut a, ticks(DAY_S) - 1);
    run_to(&mut b, ticks(DAY_S) - 1);
    for (label, w) in [("unbroken", &a), ("reloaded", &b)] {
        assert!(!w.in_dry_season());
        assert!(w.reservoir_m3 <= SET_M3 + 1e-9 && w.reservoir_m3 > SET_M3 - 1e-6, "{label}: the whole store returned: {}", w.reservoir_m3);
        assert!((head(w) - DATUM_M).abs() < 0.03, "{label}: the table is back: {}", head(w));
        assert!((surface(w) - DATUM_M).abs() < 0.03, "{label}: the lake is back: {}", surface(w));
        assert!((w.reservoir_m3 - w.ledger.expected_reservoir()).abs() < 1e-12, "{label}: the reservoir's identity");
    }
    assert!((head(&a) - head(&b)).abs() < 1e-3 && (surface(&a) - surface(&b)).abs() < 1e-3, "the returns agree");
    assert!((b.view().stored_m3() - total).abs() < 1e-9, "the reloaded world keeps its water: {} against {total}", b.view().stored_m3());
}

/// **A return cut short carries over, and the next drought still stops at the floor.** Hand
/// worked: a 30 s dry season at 1.5 m a day falls to the floor 0.5 m down (0.8 m³ into the
/// reservoir over its set point, less what the lake, standing up to its 0.125 m lag over
/// the table, has not yet given up: at least 0.675 m³); a 30 s wet season at 0.5 m a day
/// returns 0.25 m (0.4 m³), so about 0.4 m³ is still stored when the next drought begins
/// with the table about 0.25 m down. That drought stops at the same floor, so the store over
/// the set point is in the same band again, not 0.4 m³ more: the floor is measured from the
/// datum, not from where the season began. Through
/// both cycles the reservoir never falls in a dry season (no return there), never rises in
/// a wet one, never goes under its set point, and the water is conserved.
#[test]
fn a_short_wet_season_carries_the_store_over_and_the_next_drought_still_stops_at_the_floor() {
    let mut w = world(core(1.5, 0.5, 0.5, 0.125), 0.5);
    let total = w.view().stored_m3();
    let floor = DATUM_M - 0.5;
    let mut at = Vec::new();
    let mut prev = w.reservoir_m3;
    let mut lowest = f64::INFINITY;
    for t in 1..=ticks(2.0 * DAY_S) {
        let dry = w.in_dry_season();
        w.step_with(1);
        lowest = lowest.min(head(&w));
        if dry {
            assert!(w.reservoir_m3 >= prev, "tick {t}: no return in a dry season: {prev} to {}", w.reservoir_m3);
        } else {
            assert!(w.reservoir_m3 <= prev + 1e-15, "tick {t}: no draw in a wet season: {prev} to {}", w.reservoir_m3);
            assert!(w.reservoir_m3 >= SET_M3 - BASE * DT * 1.001, "tick {t}: never under the set point: {}", w.reservoir_m3);
        }
        prev = w.reservoir_m3;
        if t % ticks(30.0) == 0 {
            assert!((w.view().stored_m3() - total).abs() < 1e-9, "tick {t}: stored {} against {total}", w.view().stored_m3());
            assert!((w.reservoir_m3 - w.ledger.expected_reservoir()).abs() < 1e-12, "tick {t}: the reservoir's identity");
            at.push((head(&w), w.reservoir_m3 - SET_M3));
        }
    }
    assert!(lowest >= floor - 1e-9, "the table never goes under the floor: {lowest}");
    let [(h_dry1, over_dry1), (h_wet1, over_wet1), (h_dry2, over_dry2), (h_wet2, over_wet2)] = at[..] else {
        panic!("four season ends: {at:?}")
    };
    let band = |over: f64| over <= 0.5 * S + 1e-9 && over >= 0.5 * S - 0.125 * LAKE_M2;
    // The return over a whole 30 s wet season, and the base flow's pump (3e-4 m³ at most).
    let returned = 0.25 * S;
    assert!((h_dry1 - floor).abs() < 0.01 && band(over_dry1), "first drought: {h_dry1} m, {over_dry1} m³ over");
    assert!((over_dry1 - over_wet1 - returned).abs() < 5e-4, "the wet season returns at its rate all through: {over_dry1} to {over_wet1}");
    assert!(over_wet1 > 0.3, "and leaves a store over the set point: {over_wet1} m³");
    assert!(h_wet1 < DATUM_M - 0.15, "the first wet season ends low: {h_wet1}");
    assert!((h_dry2 - floor).abs() < 0.01, "the second drought stops at the same floor: {h_dry2}");
    assert!(band(over_dry2), "and holds what the first did, not more: {over_dry2} against {over_dry1}");
    assert!((over_dry2 - over_wet2 - returned).abs() < 5e-4, "the second return runs at its rate: {over_dry2} to {over_wet2}");
    assert!((h_wet2 - h_wet1).abs() < 0.02, "the high water creeps to the same line: {h_wet2} against {h_wet1}");
}

/// **The return stops at the set point and the table settles no higher than it started.**
/// A 15 s dry season at 1.5 m a day falls 0.375 m (above the 0.5 m floor); a 45 s wet season
/// returns it at 1.0 m a day in 22.5 s and then has 22.5 s with nothing left over the set
/// point. The reservoir ends at its set point (the base flow's pump takes at most a tick's
/// worth under it, which the seep tops up), the table and the lake settle at their start,
/// and in storage terms the table never stood higher than at the start: the reservoir was
/// never under its set point.
#[test]
fn the_return_stops_at_the_set_point_and_the_table_settles_no_higher_than_it_started() {
    let mut w = world(core(1.5, 0.5, 1.0, 0.125), 0.25);
    let head0 = head(&w);
    let mut least = f64::INFINITY;
    let mut most = 0.0f64;
    while w.tick < ticks(DAY_S) {
        w.step_with(1);
        most = most.max(w.reservoir_m3);
        if !w.in_dry_season() {
            least = least.min(w.reservoir_m3);
        }
    }
    assert!((most - SET_M3 - 0.375 * S).abs() < 1e-3, "it fell 0.375 m (0.6 m³) and no further: {}", most - SET_M3);
    assert!(least >= SET_M3 - BASE * DT * 1.001, "the return never took the reservoir under its set point: {least}");
    assert!(w.reservoir_m3 <= SET_M3 + 1e-12 && w.reservoir_m3 >= SET_M3 - BASE * DT * 1.001, "the reservoir ends at its set point: {}", w.reservoir_m3);
    assert!(head(&w) <= head0 + 2e-3 && head(&w) > head0 - 0.01, "the table settles where it started: {} against {head0}", head(&w));
    assert!(surface(&w) <= DATUM_M + 2e-3 && surface(&w) > DATUM_M - 0.01, "the lake settles at its datum: {}", surface(&w));
}

/// **The lake follows the table within its lag and a voxel**, through a fall to the floor
/// and a full return (1.5 m a day down to 0.5 m, 1.25 m a day back), with the lag set to
/// 0.05 m, so the bound is 0.3 m: a lake on the old weak link would be left half a metre
/// over the falling table. And it really moves: it reaches the floor, rests on the table
/// there, and comes back to its datum.
#[test]
fn the_lake_keeps_within_its_lag_of_the_table_through_the_fall_and_the_return() {
    let lag = 0.05;
    let mut w = world(core(1.5, 0.5, 1.25, lag), 0.5);
    let floor = DATUM_M - 0.5;
    let mut lowest = f64::INFINITY;
    let mut worst = 0.0f64;
    while w.tick < ticks(DAY_S) {
        w.step_with(1);
        let gap = (surface(&w) - head(&w)).abs();
        worst = worst.max(gap);
        assert!(gap <= lag + VOX, "tick {}: lake {} table {}", w.tick, surface(&w), head(&w));
        lowest = lowest.min(surface(&w));
        if w.tick == ticks(30.0) {
            assert!(gap < 0.02, "at rest on the floor the lake stands on the table: gap {gap}");
        }
    }
    assert!(lowest < floor + 0.02, "the lake reached the floor: lowest {lowest}");
    assert!((surface(&w) - DATUM_M).abs() < 0.03, "and came back: {}", surface(&w));
    assert!(worst > 0.0, "the gap was measured");
}

/// **The GPU backend's tick settles the drawdown and refunds what the springs did not
/// place**, without a card: `gpu::begin` debits every spring want as if placed, and
/// `gpu::finish` is told what the GPU placed. Wet season, the reservoir 0.2 m³ over its set
/// point, a tarn fed at 2e-4 m³/s: half of each want placed. The return moves a tick's
/// `1.0 · S / 60` m³/s from the reservoir to the aquifer whatever the GPU does; the pump's
/// unplaced half goes back to the reservoir, the tarn's to the aquifer, so each store is
/// down by exactly what was placed from it. Dry season: no spring wants at all (the pump's
/// dry share is 0 and the tarn's feed pauses), and the draw alone moves `1.5 · S / 60`.
#[test]
fn the_gpu_tick_refunds_each_unplaced_spring_want_to_its_store_under_the_drawdown() {
    let feed_cell = (6, 6, 2);
    let tick = |w: &mut World, half: bool| {
        let (plan, pending) = gpu::begin(w);
        let unit = w.config.voxel_volume() / f64::from(gpu::ONE);
        let (mut pump, mut tarn, mut placed) = (0.0, 0.0, Vec::new());
        for s in &plan.sources {
            let units = u64::from(s[3]) | (u64::from(s[4]) << 32);
            let p = if half && s[0] != u32::MAX { units / 2 } else { 0 };
            placed.push(p);
            match (s[0], s[1], s[2]) {
                c if c == SPRING => pump += p as f64 * unit,
                c if c == feed_cell => tarn += p as f64 * unit,
                (u32::MAX, ..) => {}
                c => panic!("an unexpected source at {c:?}"),
            }
        }
        let n_real = plan.sources.iter().filter(|s| s[0] != u32::MAX).count();
        let infil = gpu::infiltration(&mut w.clone());
        gpu::finish(w, pending, &infil, gpu::Outcome { placed, ..gpu::Outcome::default() });
        (pump, tarn, n_real)
    };
    let fresh = |at_s: f64| {
        let mut w = world(core(1.5, 0.5, 1.0, 0.125), 0.5);
        w.config.raised_lakes.push(RaisedLake { at: [6, 6, 2], level_y: 7, sealed: true, feed_m3_per_s: 2e-4 });
        w.tick = ticks(at_s);
        // 0.2 m³ stored: the table a third of a metre down, above the 0.5 m floor.
        w.aquifer_m3 -= 0.2;
        w.reservoir_m3 += 0.2;
        w.ledger.core_seep += 0.2;
        w
    };

    // Wet: the pump and the tarn both run.
    let mut w = fresh(45.0);
    assert!(!w.in_dry_season());
    assert_eq!(w.water_dt(), DT);
    let (a0, r0, s0, pumped0, seep0) = (w.aquifer_m3, w.reservoir_m3, w.view().stored_m3(), w.ledger.core_pumped, w.ledger.core_seep);
    let (pump, tarn, n_real) = tick(&mut w, true);
    assert!(pump > 0.0 && tarn > 0.0, "both springs wanted water: pump {pump} tarn {tarn}");
    assert!(n_real >= 2);
    let back = 1.0 * S / DAY_S * DT;
    assert!((w.reservoir_m3 - (r0 - back - pump)).abs() < 1e-12, "reservoir {} against {}", w.reservoir_m3, r0 - back - pump);
    assert!((w.aquifer_m3 - (a0 + back - tarn)).abs() < 1e-12, "aquifer {} against {}", w.aquifer_m3, a0 + back - tarn);
    assert!((w.ledger.core_pumped - pumped0 - pump).abs() < 1e-15, "only the placed pumping is booked");
    assert!((seep0 - w.ledger.core_seep - back).abs() < 1e-12, "the return is booked against the seep");
    assert!((w.view().stored_m3() - (s0 - pump - tarn)).abs() < 1e-12, "only what the GPU placed left the stores");
    assert!((w.reservoir_m3 - w.ledger.expected_reservoir()).abs() < 1e-12, "the reservoir's identity");

    // Wet, nothing placed: every want comes back, the return stands.
    let mut w = fresh(45.0);
    let (a0, r0, s0) = (w.aquifer_m3, w.reservoir_m3, w.view().stored_m3());
    tick(&mut w, false);
    assert!((w.reservoir_m3 - (r0 - back)).abs() < 1e-12 && (w.aquifer_m3 - (a0 + back)).abs() < 1e-12);
    assert!((w.view().stored_m3() - s0).abs() < 1e-12);

    // Dry: no wants, the draw alone.
    let mut w = fresh(10.0);
    assert!(w.in_dry_season());
    let (a0, r0) = (w.aquifer_m3, w.reservoir_m3);
    let (_, _, n_real) = tick(&mut w, true);
    assert_eq!(n_real, 0, "no spring wants in a dry season: the pump stops and the tarn's feed pauses");
    let drawn = 1.5 * S / DAY_S * DT;
    assert!((w.reservoir_m3 - (r0 + drawn)).abs() < 1e-12 && (w.aquifer_m3 - (a0 - drawn)).abs() < 1e-12, "the draw: reservoir {} aquifer {}", w.reservoir_m3 - r0, a0 - w.aquifer_m3);
    assert!((w.reservoir_m3 - w.ledger.expected_reservoir()).abs() < 1e-12);
}
