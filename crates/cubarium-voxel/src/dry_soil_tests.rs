//! **DRY-SOIL** (ECO-REBALANCE, 2026-12-11): the dry season's sun dries exposed topsoil
//! ([`super::dry_soil`]).
//!
//! A hand-built 4 x 4 world of 0.125 m cells (0.25 m² footprint): bedrock on row 0 and soil on
//! rows 1..=6, every soil row at field capacity (fill 0.65), open sky above. With the default
//! layering (1, 1, 2, 4 rows) the surface run's layers are row 6, row 5, rows 3-4 and rows 1-2,
//! so a 0.5 m (4-row) drying depth is exactly the top three layers. The dry season is on from
//! tick 0 at full level (no lead, lag or jitter), two world days dry and two wet. Every
//! expectation is the knob's arithmetic: `rate · level · air · heat · seconds · cell area` per
//! column, the air's share read off the world before the call.

use super::dry_soil;
use crate::weather::{Climate, DayClock, DayMode, WeatherSpeed, evaporation_scale};
use crate::{Command, Config, DT, Material, TICK_HZ, World};

const V: f64 = 0.125;
const N: u32 = 4;
const H: u32 = 10;
const SOIL_TOP: u32 = 6;
const FILL: f64 = 0.65;
const RATE: f64 = 1e-4;
const DAY_S: f64 = 720.0;

fn climate() -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
    }
    c.spells = false;
    c.wet_trend_sd = 0.0;
    c.dry_season = true;
    c.dry_season_every_days = 4.0;
    c.dry_season_len_days = 2.0;
    c.dry_season_phase_days = 0.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_soil_evaporation_m_per_s = RATE;
    c.dry_soil_evaporation_depth_m = 0.5;
    c
}

fn config(closed: bool) -> Config {
    Config {
        width: N,
        depth: N,
        height: H,
        voxel_m: V,
        seed: 11,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: closed,
        initial_atmosphere_m3: 0.0,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, length_min: DAY_S / 60.0, ..DayClock::default() },
        climate: climate(),
        ..Config::default()
    }
}

/// Soil rows 1..=6 in every column, each at field capacity.
fn world(config: Config) -> World {
    let mut w = World::empty(config);
    for z in 0..N {
        for x in 0..N {
            for y in 1..=SOIL_TOP {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let row = FILL * w.config.materials.pore_capacity(Material::Soil) * V * V * V;
    for z in 0..N {
        for x in 0..N {
            for y in 1..=SOIL_TOP {
                let i = w.config.index(i64::from(x), y, z);
                assert!((w.add_pore_at(i, row) - row).abs() < 1e-15, "fixture: row {y} takes its water");
            }
        }
    }
    w.rebuild_active_sets();
    // The pore water was put in by hand: the books start from it.
    w.ledger.initial_stored = w.view().stored_m3();
    w
}

/// Pore water per row of column `(x, z)`, m³, rows 0..H.
fn rows(w: &World, x: u32, z: u32) -> Vec<f64> {
    (0..H).map(|y| w.view().pore_water_m3(i64::from(x), y, z)).collect()
}

fn column(w: &World, x: u32, z: u32) -> f64 {
    rows(w, x, z).iter().sum()
}

/// What one column should give over `seconds`, from the knob and the world as it stands.
fn allowance(w: &World, seconds: f64) -> f64 {
    let c = &w.config.climate;
    let level = c.dry_season_level(&w.config.day, w.config.seed, w.tick);
    let air = if w.config.closed_water_budget { evaporation_scale(c, w.rh(), w.weather.temp_c) } else { 1.0 };
    c.dry_soil_evaporation_m_per_s * level * air * w.life_heat() * seconds * V * V
}

fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * b.abs().max(1e-12)
}

/// **Open budget, dry season, dry surface**: every column gives exactly the knob's rate over
/// the call's seconds, all of it out of the top layer (it holds far more), nothing deeper.
#[test]
fn a_dry_surfaced_column_gives_the_configured_rate_from_its_top_layer() {
    let mut w = world(config(false));
    assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 1.0, "fixture: dry season");
    assert_eq!(w.life_heat(), 1.0, "fixture: no near sun");
    let steps = 20;
    let want = allowance(&w, DT * f64::from(steps));
    assert!(near(want, RATE * 1.0 * V * V), "fixture: one second at the knob's rate");
    let before: Vec<Vec<f64>> = (0..N * N).map(|c| rows(&w, c % N, c / N)).collect();
    dry_soil(&mut w, 1, steps);
    for c in 0..N * N {
        let (x, z) = (c % N, c / N);
        let after = rows(&w, x, z);
        let b = &before[c as usize];
        assert!(near(b[SOIL_TOP as usize] - after[SOIL_TOP as usize], want), "column {c}: top row gave {} not {want}", b[SOIL_TOP as usize] - after[SOIL_TOP as usize]);
        for y in 0..SOIL_TOP as usize {
            assert_eq!(after[y], b[y], "column {c}: row {y} under the top layer is untouched");
        }
    }
    let total = want * f64::from(N * N);
    let l = &w.ledger;
    assert!(near(l.soil_evaporation_out, total), "soil evaporation booked {} not {total}", l.soil_evaporation_out);
    assert!(near(l.evaporation_out, total), "evaporation booked {}", l.evaporation_out);
    assert_eq!(l.atmosphere_in, 0.0, "the open budget has no air to fill");
}

/// **Closed budget**: the rate is scaled by the air's demand (humidity and warmth), the water
/// lands in the atmosphere store, and every ledger closes.
#[test]
fn the_air_scales_the_draw_and_the_water_lands_in_the_atmosphere() {
    let mut w = world(config(true));
    // Half-humid air: half of what the air holds, put aloft by the lever (booked).
    let cap = w.config.climate.capacity_m3(w.ledger.expected_total(), w.weather.temp_c);
    w.apply(Command::AddAtmosphere { volume_m3: 0.5 * cap });
    assert!((w.rh() - 0.5).abs() < 0.05, "fixture: RH {}", w.rh());
    let scale = evaporation_scale(&w.config.climate, w.rh(), w.weather.temp_c);
    assert!(scale > 0.0 && (scale - 1.0).abs() > 0.05, "fixture: the air's share {scale} must matter");
    let steps = 20;
    let want = allowance(&w, DT * f64::from(steps));
    assert!(near(want, RATE * scale * V * V), "fixture: the allowance is the knob times the air");
    let (water0, atm0, sky0, res0, ares0) = (column(&w, 0, 0), w.atmosphere_m3, w.ledger.atmosphere_in, w.view().water_residual(), w.view().atmosphere_residual());
    dry_soil(&mut w, 1, steps);
    assert!(near(water0 - column(&w, 0, 0), want), "column 0 gave {} not {want}", water0 - column(&w, 0, 0));
    let total = want * f64::from(N * N);
    assert!(near(w.atmosphere_m3 - atm0, total), "the atmosphere gained {} not {total}", w.atmosphere_m3 - atm0);
    assert!(near(w.ledger.atmosphere_in - sky0, total), "atmosphere_in moved {} not {total}", w.ledger.atmosphere_in - sky0);
    assert!(near(w.ledger.soil_evaporation_out, total) && near(w.ledger.evaporation_out, total));
    assert!((w.view().water_residual() - res0).abs() < 1e-15, "the in-world books moved {:e}", w.view().water_residual() - res0);
    assert!((w.view().atmosphere_residual() - ares0).abs() < 1e-15, "the sky's books moved {:e}", w.view().atmosphere_residual() - ares0);
}

/// **The wet season dries nothing**: a world day into the wet half of the cycle, the level is 0
/// and no water moves.
#[test]
fn the_wet_season_takes_no_soil_water() {
    let mut w = world(config(true));
    w.tick = (3.0 * DAY_S) as u64 * u64::from(TICK_HZ);
    assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 0.0, "fixture: wet season");
    let before: Vec<Vec<f64>> = (0..N * N).map(|c| rows(&w, c % N, c / N)).collect();
    let ledger = w.ledger.clone();
    dry_soil(&mut w, 1, 20);
    for c in 0..N * N {
        assert_eq!(rows(&w, c % N, c / N), before[c as usize], "column {c} lost water in the wet season");
    }
    assert_eq!(w.ledger, ledger);
}

/// **Standing water and a rock surface shield a column**: a puddle on column (1, 1) and a rock
/// cap on column (2, 2) keep their soil water; the other columns give the full rate.
#[test]
fn a_column_with_surface_water_or_no_soil_surface_keeps_its_soil_water() {
    let mut w = world(config(false));
    let got = w.apply(Command::AddWater { x: 1, y: SOIL_TOP + 1, z: 1, volume_m3: 0.01 * V * V * V });
    assert!(got > 0.0, "fixture: a puddle");
    w.apply(Command::SetMaterial { x: 2, y: SOIL_TOP + 1, z: 2, material: Material::Rock });
    let (puddle, capped, open) = (column(&w, 1, 1), rows(&w, 2, 2), column(&w, 0, 0));
    let want = allowance(&w, DT * 20.0);
    dry_soil(&mut w, 1, 20);
    assert_eq!(column(&w, 1, 1), puddle, "the soil under the puddle lost water");
    assert_eq!(rows(&w, 2, 2), capped, "the rock-capped column lost water");
    assert!(near(open - column(&w, 0, 0), want), "an open column gave {} not {want}", open - column(&w, 0, 0));
}

/// Raise the water table until it holds rows `0..rows` saturated, charging the aquifer to a head
/// between row `rows - 1`'s centre and row `rows`'s as the rows it fills draw it down.
fn raise_table(w: &mut World, rows: u32) -> u32 {
    let target = (f64::from(rows) - 0.25) * V;
    for _ in 0..64 {
        let deficit = w.config.aquifer_volume_for_head(target) - w.aquifer_m3;
        if deficit > 0.0 {
            w.apply(Command::ChargeAquifer { volume_m3: deficit });
        }
        super::water_table(w, 1);
    }
    w.soil.sat_rows()
}

/// **A table reaching into the drying depth keeps the column wet**: with rows 0..4 saturated the
/// table reaches row 3, inside the 4-row window (rows 3..=6), and nothing is drawn; with rows
/// 0..3 saturated the window is clear of it and the draw is the full rate.
#[test]
fn a_column_the_table_reaches_keeps_its_soil_water() {
    let mut reached = world(config(false));
    let sat = raise_table(&mut reached, 4);
    assert_eq!(sat, 4, "fixture: the table holds rows 0..4, into the window");
    let before = column(&reached, 0, 0);
    let ledger = reached.ledger.soil_evaporation_out;
    dry_soil(&mut reached, 1, 20);
    assert_eq!(column(&reached, 0, 0), before, "a column the table reaches lost water");
    assert_eq!(reached.ledger.soil_evaporation_out, ledger);

    let mut below = world(config(false));
    let sat = raise_table(&mut below, 3);
    assert_eq!(sat, 3, "fixture: the table holds rows 0..3, just under the window");
    let before = column(&below, 0, 0);
    let want = allowance(&below, DT * 20.0);
    dry_soil(&mut below, 1, 20);
    assert!(near(before - column(&below, 0, 0), want), "a column under a low table gave {} not {want}", before - column(&below, 0, 0));
}

/// **Limited by the water above wilting in the window**: a draw far larger than the soil holds
/// dries the rows within the drying depth to the wilting point, no further and no deeper. At a
/// 3-row depth (rows 4..=6) the layer of rows 3-4 gives only its row 4's share, half its water
/// above wilting.
#[test]
fn the_draw_stops_at_the_wilting_point_within_the_depth() {
    let mut c = config(false);
    c.climate.dry_soil_evaporation_m_per_s = 1.0;
    c.climate.dry_soil_evaporation_depth_m = 3.0 * V;
    let mut w = world(c);
    let wilt = w.config.materials.wilting_point(Material::Soil) * w.config.materials.pore_capacity(Material::Soil) * V * V * V;
    assert!(wilt > 0.0, "fixture: soil has a wilting point");
    let before = rows(&w, 0, 0);
    let held = (before[SOIL_TOP as usize] - wilt) + (before[SOIL_TOP as usize - 1] - wilt) + (before[4] - wilt);
    assert!(held > 0.0 && allowance(&w, DT * 20.0) > 2.0 * held, "fixture: the draw outstrips the water");
    dry_soil(&mut w, 1, 20);
    let after = rows(&w, 0, 0);
    let gave: f64 = before.iter().sum::<f64>() - after.iter().sum::<f64>();
    assert!(near(gave, held), "the column gave {gave}, the window held {held} above wilting");
    assert!(near(after[SOIL_TOP as usize], wilt), "row 6 at wilting: {}", after[SOIL_TOP as usize]);
    assert!(near(after[SOIL_TOP as usize - 1], wilt), "row 5 at wilting: {}", after[SOIL_TOP as usize - 1]);
    // Rows 3 and 4 share one layer: it lost half its water above wilting, read across both rows.
    let shared = 0.5 * (before[3] + wilt);
    assert!(near(after[3], shared) && near(after[4], shared), "rows 3-4 read {} {}, want {shared}", after[3], after[4]);
    assert_eq!((after[1], after[2]), (before[1], before[2]), "rows under the window untouched");
    assert!(near(w.ledger.soil_evaporation_out, held * f64::from(N * N)));
}

/// **Through the whole water step** (closed budget, the slow water clock): the soil dries, the
/// atmosphere takes exactly what it lost, and the in-world and sky books stay whole.
#[test]
fn the_books_close_through_the_water_step() {
    let mut w = world(config(true));
    let (pore0, res0, ares0) = (w.pore_m3(), w.view().water_residual(), w.view().atmosphere_residual());
    let ticks = 20 * w.config.slow_water_every.max(1);
    for _ in 0..ticks {
        super::step(&mut w, 1);
        w.advance_tick();
    }
    let l = &w.ledger;
    assert!(l.soil_evaporation_out > 0.0, "the soil gave nothing");
    assert!(near(l.evaporation_out, l.soil_evaporation_out), "no free water: all evaporation is the soil's");
    assert!(near(l.atmosphere_in, l.evaporation_out), "atmosphere_in {} is not the evaporation {}", l.atmosphere_in, l.evaporation_out);
    let lost = pore0 - w.pore_m3();
    assert!(lost > 0.0 && lost <= l.soil_evaporation_out * (1.0 + 1e-9) + 1e-12, "pore lost {lost}, soil evaporation {}", l.soil_evaporation_out);
    assert!((w.view().water_residual() - res0).abs() < 1e-12, "in-world books moved {:e}", w.view().water_residual() - res0);
    assert!((w.view().atmosphere_residual() - ares0).abs() < 1e-12, "sky books moved {:e}", w.view().atmosphere_residual() - ares0);
}
