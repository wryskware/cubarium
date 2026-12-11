//! **TESTS-DRYSOIL**: the independent test pass for the dry season's soil drying
//! ([`super::dry_soil`], ECO-REBALANCE DRY-SOIL, 2026-12-11).
//!
//! Every expectation comes from the requirement, worked by hand: a dry-surfaced column gives
//! `rate · level · air · heat · seconds · cell area`, out of its own top rows within the drying
//! depth (rounded to whole rows), never below the wilting point of the pore space; a column
//! with free water in its sky, a non-soil surface or the water table in reach keeps its water;
//! and what leaves is booked once. The season's level is checked at hand-worked points of its
//! smoothstep ease (a quarter into a one-day lag: `smoothstep(0.75) = 0.84375`; a quarter into
//! a one-day lead: `smoothstep(0.25) = 0.15625`), the near sun's heat at the hand values of an
//! orbit of eccentricity 0.2 (`0.96^1.5 / 0.64` near, `/ 1.44` far).
//!
//! Hand-built worlds of 0.125 m cells, bedrock on row 0 and soil on rows `1..=top` of each
//! column, with explicit settings; no tuned default is read for a number.

use super::{dry_soil, step, water_table};
use crate::weather::{Climate, DayClock, DayMode, Year, evaporation_scale};
use crate::year::YearSky;
use crate::{Command, Config, DT, Material, TICK_HZ, World};

const V: f64 = 0.125;
const H: u32 = 10;
const RATE: f64 = 1e-4;
const DAY_S: f64 = 720.0;
const STEPS: u32 = 20;

/// A dry season of two world days every six, from day 0, easing in over one day before it
/// and out over one day after it; no rain of any kind.
fn climate() -> Climate {
    let mut c = Climate::default();
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
    }
    c.spells = false;
    c.wet_trend_sd = 0.0;
    c.dry_season = true;
    c.dry_season_every_days = 6.0;
    c.dry_season_len_days = 2.0;
    c.dry_season_phase_days = 0.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 1.0;
    c.dry_season_lag_days = 1.0;
    c.dry_soil_evaporation_m_per_s = RATE;
    c.dry_soil_evaporation_depth_m = 0.5;
    c
}

fn config(n: u32, closed: bool) -> Config {
    Config {
        width: n,
        depth: n,
        height: H,
        voxel_m: V,
        seed: 5,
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

/// One row's pore space, m³.
fn pore(w: &World) -> f64 {
    w.config.materials.pore_capacity(Material::Soil) * V * V * V
}

fn wilt(w: &World) -> f64 {
    w.config.materials.wilting_point(Material::Soil)
}

fn fc(w: &World) -> f64 {
    w.config.materials.field_capacity(Material::Soil)
}

/// Soil on rows `1..=top(x, z)`, each row holding `fill(x, z, y)` of its pore space.
fn build(config: Config, top: impl Fn(u32, u32) -> u32, fill: impl Fn(&World, u32, u32, u32) -> f64) -> World {
    let n = config.width;
    let mut w = World::empty(config);
    assert!(fc(&w) > wilt(&w) && wilt(&w) > 0.0, "fixture: soil holds water between wilting and field capacity");
    for z in 0..n {
        for x in 0..n {
            for y in 1..=top(x, z) {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    for z in 0..n {
        for x in 0..n {
            for y in 1..=top(x, z) {
                let want = fill(&w, x, z, y) * pore(&w);
                let i = w.config.index(i64::from(x), y, z);
                let got = w.add_pore_at(i, want);
                assert!((got - want).abs() <= 1e-15, "fixture: row {y} of ({x}, {z}) takes {want}, took {got}");
            }
        }
    }
    w.rebuild_active_sets();
    w.ledger.initial_stored = w.view().stored_m3();
    w
}

/// A flat 4 x 4 world, soil to row 6, at field capacity.
fn flat(closed: bool) -> World {
    build(config(4, closed), |_, _| 6, |w, _, _, _| fc(w))
}

fn rows(w: &World, x: u32, z: u32) -> Vec<f64> {
    (0..H).map(|y| w.view().pore_water_m3(i64::from(x), y, z)).collect()
}

fn sum(w: &World, x: u32, z: u32) -> f64 {
    rows(w, x, z).iter().sum()
}

fn all_rows(w: &World) -> Vec<Vec<f64>> {
    let n = w.config.width;
    (0..n * n).map(|c| rows(w, c % n, c / n)).collect()
}

/// `a` within a relative `1e-12` of `b` (floating-point noise in a sum of a few terms).
fn near(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1e-18)
}

/// One open column's draw over `STEPS` steps at level 1, air 1 and heat 1, m³.
fn full_draw() -> f64 {
    RATE * f64::from(STEPS) * DT * V * V
}

fn tick_at_day(day: f64) -> u64 {
    (day * DAY_S * f64::from(TICK_HZ)).round() as u64
}

/// **Requirement 1, the season's level**: the draw is the full rate in the dry season's heart,
/// eases out over the lag and in over the lead by the season's level (not all-or-nothing, not
/// the wrong way round), and is nothing in the wet season's heart.
#[test]
fn the_draw_follows_the_seasons_level_through_its_lag_and_lead() {
    // (world day, the level by hand): the heart; a quarter into the lag; the wet heart; a
    // quarter into the lead.
    for (day, level) in [(1.0, 1.0), (2.25, 0.84375), (4.0, 0.0), (5.25, 0.15625)] {
        let mut w = flat(false);
        w.tick = tick_at_day(day);
        let got = w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick);
        assert!((got - level).abs() < 1e-12, "fixture: day {day} is at level {level}, the clock says {got}");
        assert_eq!(w.life_heat(), 1.0, "fixture: no near sun");
        let before = all_rows(&w);
        dry_soil(&mut w, 1, STEPS);
        let after = all_rows(&w);
        let want = level * full_draw();
        for c in 0..16 {
            let gave: f64 = before[c].iter().sum::<f64>() - after[c].iter().sum::<f64>();
            if level == 0.0 {
                assert_eq!(after[c], before[c], "day {day}: column {c} lost water in the wet season");
            } else {
                assert!(near(gave, want), "day {day} (level {level}): column {c} gave {gave}, want {want}");
            }
        }
        assert!(near(w.ledger.soil_evaporation_out, 16.0 * want), "day {day}: booked {}", w.ledger.soil_evaporation_out);
    }
}

/// **Requirement 1, the near sun's heat**: the draw is today's rate times the near sun's heat
/// share, more when the sun is near and less when it is far.
#[test]
fn the_near_suns_heat_scales_the_draw() {
    let k = 0.96f64.powf(1.5);
    let (near_sun, far_sun) = (k / 0.64, k / 1.44);
    for (effect, phase, heat) in [(0.0, 0.0, 1.0), (1.0, 0.0, near_sun), (1.0, 0.5, far_sun)] {
        let mut c = config(4, false);
        c.day.mode = DayMode::Cycle;
        c.year = YearSky {
            tilt_strength: 0.0,
            distance_strength: 1.0,
            eccentricity: 0.2,
            precession: 0.0,
            life_effect: 0.0,
            distance_light_effect: 0.0,
            distance_heat_effect: effect,
            ..YearSky::default()
        };
        let mut w = build(c, |_, _| 6, |w, _, _, _| fc(w));
        w.hold_year(Some(Year { number: 0, phase }));
        assert!((w.life_heat() - heat).abs() < 1e-9, "fixture: heat {} not {heat}", w.life_heat());
        assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 1.0, "fixture: dry season");
        let before = sum(&w, 1, 2);
        dry_soil(&mut w, 1, STEPS);
        let gave = before - sum(&w, 1, 2);
        let want = heat * full_draw();
        assert!((gave - want).abs() <= 1e-9 * want, "effect {effect}, phase {phase}: gave {gave}, want {want}");
    }
}

/// **Requirement 1, the air's demand**: under the closed budget saturated air takes nothing
/// from the soil, while dry air takes the rate times its demand and holds what it took.
#[test]
fn saturated_air_takes_no_soil_water_and_dry_air_takes_its_demand() {
    let mut wet_air = flat(true);
    let cap = wet_air.config.climate.capacity_m3(wet_air.ledger.expected_total(), wet_air.weather.temp_c);
    wet_air.apply(Command::AddAtmosphere { volume_m3: 2.0 * cap });
    assert!(wet_air.rh() >= 1.0, "fixture: saturated air, RH {}", wet_air.rh());
    let (before, ledger, atm) = (all_rows(&wet_air), wet_air.ledger.clone(), wet_air.atmosphere_m3);
    dry_soil(&mut wet_air, 1, STEPS);
    assert_eq!(all_rows(&wet_air), before, "saturated air drew soil water");
    assert_eq!(wet_air.ledger, ledger);
    assert_eq!(wet_air.atmosphere_m3, atm);

    let mut dry_air = flat(true);
    let scale = evaporation_scale(&dry_air.config.climate, dry_air.rh(), dry_air.weather.temp_c);
    assert!(scale > 0.0, "fixture: dry air has demand");
    let (before, atm, res, ares) = (sum(&dry_air, 0, 0), dry_air.atmosphere_m3, dry_air.view().water_residual(), dry_air.view().atmosphere_residual());
    dry_soil(&mut dry_air, 1, STEPS);
    let want = scale * full_draw();
    assert!(near(before - sum(&dry_air, 0, 0), want), "dry air: column gave {}, want {want}", before - sum(&dry_air, 0, 0));
    assert!(near(dry_air.atmosphere_m3 - atm, 16.0 * want), "the air holds {}, want {}", dry_air.atmosphere_m3 - atm, 16.0 * want);
    assert!((dry_air.view().water_residual() - res).abs() < 1e-15);
    assert!((dry_air.view().atmosphere_residual() - ares).abs() < 1e-15);
}

/// **Requirement 2, the wilting point**: with a draw far larger than the soil holds, soil
/// below wilting and soil at wilting give nothing (and gain nothing), and soil at field
/// capacity gives exactly its water above wilting, from its top row only (a 1-row depth).
#[test]
fn soil_at_or_below_wilting_gives_nothing_and_wetter_soil_stops_at_wilting() {
    let mut c = config(4, false);
    c.climate.dry_soil_evaporation_m_per_s = 1.0;
    c.climate.dry_soil_evaporation_depth_m = V;
    // x = 0: half the wilting point; x = 1: at it; x = 2, 3: field capacity.
    let mut w = build(c, |_, _| 6, |w, x, _, _| match x {
        0 => 0.5 * wilt(w),
        1 => wilt(w),
        _ => fc(w),
    });
    assert!(f64::from(STEPS) * DT * V * V > pore(&w), "fixture: the draw outstrips a row's water");
    let before = all_rows(&w);
    dry_soil(&mut w, 1, STEPS);
    let after = all_rows(&w);
    let row = pore(&w);
    for c in 0..16usize {
        let x = c % 4;
        for y in 0..H as usize {
            let (b, a) = (before[c][y], after[c][y]);
            if x >= 2 && y == 6 {
                assert!(near(a, wilt(&w) * row), "column {c}: the top row ends at {a}, want wilting {}", wilt(&w) * row);
            } else if x == 1 && y == 6 {
                assert!((b - a).abs() <= 1e-12 * row, "column {c}: soil at wilting moved {}", b - a);
            } else {
                assert_eq!(a, b, "column {c}, row {y}: moved");
            }
        }
    }
    let want = 8.0 * (fc(&w) - wilt(&w)) * row;
    assert!((w.ledger.soil_evaporation_out - want).abs() <= 1e-12 * want, "booked {}, want {want}", w.ledger.soil_evaporation_out);
}

/// **Requirement 2, the depth in whole rows**: 0.19 m is 1.52 rows and 0.30 m is 2.4 rows;
/// both round to two rows, so the top two rows dry to wilting and the rows under them keep
/// their water (neither floored to one row nor raised to three).
#[test]
fn the_drying_depth_rounds_to_the_nearest_whole_row() {
    for depth in [0.19, 0.30] {
        let mut c = config(4, false);
        c.climate.dry_soil_evaporation_m_per_s = 1.0;
        c.climate.dry_soil_evaporation_depth_m = depth;
        let mut w = build(c, |_, _| 6, |w, _, _, _| fc(w));
        let before = rows(&w, 3, 1);
        dry_soil(&mut w, 1, STEPS);
        let after = rows(&w, 3, 1);
        let wilt_row = wilt(&w) * pore(&w);
        assert!(near(after[6], wilt_row) && near(after[5], wilt_row), "depth {depth}: rows 6, 5 at {} {}, want {wilt_row}", after[6], after[5]);
        assert_eq!(after[..5], before[..5], "depth {depth}: rows under the top two moved");
        let want = 16.0 * 2.0 * (fc(&w) - wilt(&w)) * pore(&w);
        assert!((w.ledger.soil_evaporation_out - want).abs() <= 1e-12 * want, "depth {depth}: booked {}", w.ledger.soil_evaporation_out);
    }
}

/// **Requirements 2 and 3, each column's own surface**: on stepped ground (tops at rows 3 to
/// 6) each open column dries its own top row; a column under a rock overhang, one with rain
/// falling high in its sky and one with a puddle on it keep all their soil water.
#[test]
fn each_column_dries_from_its_own_surface_and_shaded_or_rained_on_columns_keep_theirs() {
    let mut c = config(4, false);
    c.climate.dry_soil_evaporation_m_per_s = 1.0;
    c.climate.dry_soil_evaporation_depth_m = V;
    let top = |x: u32, _: u32| 3 + x;
    let mut w = build(c, top, |w, _, _, _| fc(w));
    // Row z = 3: (0, 3) under a rock slab four rows above its soil; (1, 3) with a raindrop in
    // its top air row; (2, 3) with a puddle on its soil.
    w.apply(Command::SetMaterial { x: 0, y: 8, z: 3, material: Material::Rock });
    assert!(w.apply(Command::AddWater { x: 1, y: H - 1, z: 3, volume_m3: 1e-3 * V * V * V }) > 0.0, "fixture: a raindrop");
    assert!(w.apply(Command::AddWater { x: 2, y: top(2, 3) + 1, z: 3, volume_m3: 0.01 * V * V * V }) > 0.0, "fixture: a puddle");
    let before = all_rows(&w);
    dry_soil(&mut w, 1, STEPS);
    let after = all_rows(&w);
    let wilt_row = wilt(&w) * pore(&w);
    let mut open = 0.0;
    for c in 0..16usize {
        let (x, z) = (c as u32 % 4, c as u32 / 4);
        if z == 3 && x < 3 {
            assert_eq!(after[c], before[c], "column ({x}, {z}) is shaded or wet and lost water");
            continue;
        }
        let t = top(x, z) as usize;
        for y in 0..H as usize {
            if y == t {
                assert!(near(after[c][y], wilt_row), "column ({x}, {z}): its surface row {y} at {}, want wilting", after[c][y]);
            } else {
                assert_eq!(after[c][y], before[c][y], "column ({x}, {z}): row {y} (surface {t}) moved");
            }
        }
        open += before[c][t] - after[c][t];
    }
    assert!(near(w.ledger.soil_evaporation_out, open), "booked {}, the open columns gave {open}", w.ledger.soil_evaporation_out);
}

/// **Requirement 3, the lake shore**: with the water table holding rows 0 and 1, a low column
/// (soil to row 3) has the table inside its 4-row drying depth and keeps its water, while a
/// high column (soil to row 6) beside it, whose depth reaches only row 3, dries at the full rate.
#[test]
fn the_low_shore_over_the_table_stays_wet_while_the_upland_beside_it_dries() {
    let shore = |x: u32, _: u32| if x < 2 { 3 } else { 6 };
    let mut w = build(config(4, false), shore, |w, _, _, _| fc(w));
    let target = 1.75 * V; // between row 1's centre and row 2's
    for _ in 0..64 {
        let deficit = w.config.aquifer_volume_for_head(target) - w.aquifer_m3;
        if deficit > 1e-12 {
            w.apply(Command::ChargeAquifer { volume_m3: deficit });
        }
        water_table(&mut w, 1);
    }
    assert_eq!(w.soil.sat_rows(), 2, "fixture: the table holds rows 0 and 1");
    let before = all_rows(&w);
    dry_soil(&mut w, 1, STEPS);
    let after = all_rows(&w);
    for c in 0..16usize {
        let x = c as u32 % 4;
        let gave: f64 = before[c].iter().sum::<f64>() - after[c].iter().sum::<f64>();
        if x < 2 {
            assert_eq!(after[c], before[c], "shore column {c} lost water with the table in reach");
        } else {
            assert!(near(gave, full_draw()), "upland column {c} gave {gave}, want {}", full_draw());
        }
    }
}

/// **Every column its share, on any thread count**: a 32 x 32 world (four column chunks, the
/// pooled path) of stepped ground with puddles, rock caps and raindrops scattered over it.
/// Every open column gives exactly the rate from its top row and every other keeps its water,
/// on one thread and on four, which agree to the bit; the books close under the open budget,
/// the loss booked once as evaporation.
#[test]
fn a_large_world_gives_every_column_its_share_alike_on_one_thread_and_four() {
    const N: u32 = 32;
    let top = |x: u32, z: u32| 3 + (x * 7 + z * 3) % 4;
    let kind = |x: u32, z: u32| (x + 2 * z) % 5; // 0 puddle, 1 rock cap, 2 raindrop, else open
    let make = || {
        let mut w = build(config(N, false), top, |w, _, _, _| fc(w));
        for z in 0..N {
            for x in 0..N {
                let (xi, t) = (i64::from(x), top(x, z));
                match kind(x, z) {
                    0 => assert!(w.apply(Command::AddWater { x: xi, y: t + 1, z, volume_m3: 0.01 * V * V * V }) > 0.0),
                    1 => {
                        w.apply(Command::SetMaterial { x: xi, y: t + 1, z, material: Material::Rock });
                    }
                    2 => assert!(w.apply(Command::AddWater { x: xi, y: H - 1, z, volume_m3: 1e-3 * V * V * V }) > 0.0),
                    _ => {}
                }
            }
        }
        w
    };
    let mut one = make();
    let mut four = make();
    let before = all_rows(&one);
    let (res0, pore0) = (one.view().water_residual(), one.pore_m3());
    dry_soil(&mut one, 1, STEPS);
    dry_soil(&mut four, 4, STEPS);
    let after = all_rows(&one);
    let mut opened = 0u32;
    for c in 0..(N * N) as usize {
        let (x, z) = (c as u32 % N, c as u32 / N);
        let t = top(x, z) as usize;
        if kind(x, z) <= 2 {
            assert_eq!(after[c], before[c], "column ({x}, {z}) of kind {} lost water", kind(x, z));
            continue;
        }
        opened += 1;
        assert!(near(before[c][t] - after[c][t], full_draw()), "column ({x}, {z}) gave {}, want {}", before[c][t] - after[c][t], full_draw());
        for y in (0..H as usize).filter(|&y| y != t) {
            assert_eq!(after[c][y], before[c][y], "column ({x}, {z}): row {y} under its surface moved");
        }
    }
    assert_eq!(all_rows(&four), after, "four threads dried other water than one");
    assert_eq!(four.ledger, one.ledger, "four threads booked other water than one");
    let total = f64::from(opened) * full_draw();
    let l = &one.ledger;
    assert!(near(l.soil_evaporation_out, total) && near(l.evaporation_out, total), "booked {} / {}, want {total}", l.soil_evaporation_out, l.evaporation_out);
    // A difference of two sums over the whole soil: noise relative to the soil's total.
    assert!((pore0 - one.pore_m3() - total).abs() <= 1e-12 * pore0, "the soil lost {}, want {total}", pore0 - one.pore_m3());
    assert_eq!(l.atmosphere_in, 0.0, "the open budget has no air to fill");
    assert!((one.view().water_residual() - res0).abs() < 1e-12, "the books moved {:e}", one.view().water_residual() - res0);
}

/// **Requirement 1 over the water step's clock**: with the slow water phases one water step in
/// four, sixteen ticks of the whole water step give exactly sixteen ticks' drying (four runs of
/// four steps' time each), not a quarter of it nor four times it.
#[test]
fn over_the_slow_water_clock_the_soil_gives_the_rate_for_the_time_that_passed() {
    let mut c = config(4, false);
    c.slow_water_every = 4;
    let mut w = build(c, |_, _| 6, |w, _, _, _| fc(w));
    let res0 = w.view().water_residual();
    for _ in 0..16 {
        assert_eq!(w.config.climate.dry_season_level(&w.config.day, w.config.seed, w.tick), 1.0, "fixture: dry season");
        step(&mut w, 1);
        w.advance_tick();
    }
    let want = 16.0 * RATE * 16.0 * DT * V * V;
    let l = &w.ledger;
    assert!((l.soil_evaporation_out - want).abs() <= 1e-9 * want, "sixteen ticks dried {}, want {want}", l.soil_evaporation_out);
    assert!(near(l.evaporation_out, l.soil_evaporation_out), "no free water, so all evaporation is the soil's");
    assert!((w.view().water_residual() - res0).abs() < 1e-12, "the books moved {:e}", w.view().water_residual() - res0);
}

/// **Requirement 6, a schema-29 save**: a world that has already dried some soil, saved at
/// schema 29 (no soil evaporation term), loads with its evaporation kept and the soil's share
/// at 0, its books closed, and then dries exactly as the world it was saved from.
#[test]
fn a_schema_29_save_loads_and_dries_on_with_its_books_closed() {
    let mut w = flat(false);
    dry_soil(&mut w, 1, STEPS);
    let first = w.ledger.soil_evaporation_out;
    assert!(first > 0.0, "fixture: the soil dried before the save");
    let mut back = crate::snapshot::decode(&crate::snapshot::v29::encode_for_tests(&w)).expect("a schema-29 save loads");
    assert_eq!(back.ledger.evaporation_out, w.ledger.evaporation_out, "the saved evaporation is kept");
    assert_eq!(back.ledger.soil_evaporation_out, 0.0, "schema 29 has no soil term");
    assert_eq!(all_rows(&back), all_rows(&w));
    assert!((back.view().water_residual() - w.view().water_residual()).abs() < 1e-15, "the loaded books do not close");
    let res = back.view().water_residual();
    dry_soil(&mut back, 1, STEPS);
    dry_soil(&mut w, 1, STEPS);
    assert_eq!(all_rows(&back), all_rows(&w), "the loaded world dried otherwise than the saved one");
    assert!(near(back.ledger.soil_evaporation_out, w.ledger.soil_evaporation_out - first));
    assert_eq!(back.ledger.evaporation_out, w.ledger.evaporation_out);
    assert!((back.view().water_residual() - res).abs() < 1e-15);
}
