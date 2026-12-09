//! **LAKE-DRAWDOWN**: the Core's dry-season drawdown and its return (`Core::drawdown`,
//! `design/lake-drawdown-plan-2026-12-08.md` items 1 to 4).
//!
//! A hand-built 8 x 8 x 2 world of 0.25 m cells (1 m² footprint), open budget, no rain or
//! evaporation: a walled lake over x 0..4 on the bedrock (eight floor cells, 0.5 m²) filled
//! to its datum row 3 (0.75 m), rock land over x 4..8 up to 1.0 m with the spring on it, and
//! an aquifer at 0.75 m of head (porosity 0.35: 0.35 m³ a metre). So a metre of table holds
//! 0.85 m³ with the lake full, and the lake's walls are vertical, so its area never changes:
//! a draw of `r` m a game day takes `r · 0.85 / 720` m³/s on the 12-minute day and lowers the
//! table by exactly `r` a day. The season: the first `len` of each day is dry.

use super::{lake_link_m2_per_s, raised_feed_deliver};
use crate::raised::RaisedLake;
use crate::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use crate::{Command, Config, Core, DT, Material, TICK_HZ, World};

const BASE: f64 = 1e-4;
const DAY_S: f64 = 720.0;
const STORAGE: f64 = 0.85;
const DATUM_M: f64 = 0.75;
const LAKE_COLS: usize = 8;

fn climate(len_days: f64) -> Climate {
    let mut c = Climate::tropical_jungle();
    c.weather_speed = WeatherSpeed::Fixed(1.0);
    c.drift_sd_c = 0.0;
    c.fronts_per_day = 0.0;
    c.dry_season_len_step_days = 0.0;
    c.dry_season_wet_step_days = 0.0;
    c.dry_season_warm_c = 0.0;
    c.rh_max = 1e9;
    for m in [&mut c.drizzle, &mut c.shower, &mut c.downpour] {
        m.lambda_max_per_h = 0.0;
    }
    c.wet_trend_sd = 0.0;
    c.dry_season_jitter_days = 0.0;
    c.dry_season_lead_days = 0.0;
    c.dry_season_lag_days = 0.0;
    c.dry_season = true;
    c.dry_season_every_days = 1.0;
    c.dry_season_len_days = len_days;
    c.dry_season_phase_days = 0.0;
    c
}

fn core() -> Core {
    Core {
        enabled: true,
        seep_per_pump: 2.0,
        reservoir_set_s: 10.0,
        reservoir_cap_s: 40.0,
        surge_per_pump: 1.5,
        surge_band_s: 3.0,
        dry_pump_share: 0.0,
        drawdown: true,
        dry_draw_m_per_day: 0.6,
        low_water_m: 0.25,
        return_m_per_day: 0.75,
        lake_lag_m: 0.125,
    }
}

fn world(core: Core, len_days: f64) -> World {
    let mut w = World::empty(Config {
        width: 8,
        height: 8,
        depth: 2,
        voxel_m: 0.25,
        closed_water_budget: false,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        initial_aquifer_head_m: DATUM_M,
        aquifer_porosity: 0.35,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: BASE,
        reentry_from_aquifer: true,
        reentry_floor_head_m: 0.5,
        outlet_m3_per_s: 0.0,
        lake_drain_m2_per_s: 1e-3,
        core,
        day: DayClock { mode: DayMode::Off, length_min: DAY_S / 60.0, ..DayClock::default() },
        climate: climate(len_days),
        water_backend: crate::WaterBackend::Cpu,
        ..Config::default()
    });
    for x in 4..8 {
        for z in 0..2 {
            for y in 1..4 {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Rock });
            }
        }
    }
    let cell = w.config.voxel_volume();
    for x in 0..4u32 {
        for z in 0..2 {
            for y in 1..3 {
                assert_eq!(w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: cell }), cell);
            }
            w.lake_drain.push((x, 1, z));
        }
    }
    w.lake_datum_y = Some(3);
    w.set_spring_cell(Some((6, 4, 0)));
    w
}

fn head(w: &World) -> f64 {
    w.config.aquifer_head_m(w.aquifer_m3)
}

/// The lake's surface, m: its floor at 0.25 m plus its water over its eight columns.
fn surface(w: &World) -> f64 {
    let mut cells = 0.0;
    for x in 0..4 {
        for z in 0..2 {
            for y in 1..8 {
                cells += w.free[w.config.index(x, y, z)];
            }
        }
    }
    0.25 + cells / LAKE_COLS as f64 * w.config.voxel_m
}

fn rate(m_per_day: f64) -> f64 {
    m_per_day * STORAGE / DAY_S
}

fn ticks(s: f64) -> u64 {
    (s * f64::from(TICK_HZ)).round() as u64
}

fn close(a: f64, b: f64, rel: f64) -> bool {
    (a - b).abs() <= rel * b.abs().max(1e-12)
}

/// **The dry season draws the table at the set rate, in metres a game day, and stops at
/// the low-water floor**; the lake follows within its lag. Hand-worked: 0.6 m a day is
/// 7.083e-4 m³/s; the floor is 0.25 m under the datum (0.5 m), reached after
/// 0.25 / 0.6 of a day (300 s); the dry season runs 540 s.
#[test]
fn the_dry_season_draws_at_the_set_rate_and_stops_at_the_floor() {
    let mut w = world(core(), 0.75);
    assert!(w.in_dry_season());
    for _ in 0..ticks(50.0) {
        w.step_with(1);
    }
    let want = rate(0.6) * 50.0;
    assert!(close(w.ledger.core_seep, want, 1e-9), "50 s draw {} against {want}", w.ledger.core_seep);
    assert!(close(w.reservoir_m3, want, 1e-9), "nothing pumped out in the season");
    let floor = DATUM_M - 0.25;
    let mut lowest = f64::INFINITY;
    for _ in ticks(50.0)..ticks(520.0) {
        w.step_with(1);
        lowest = lowest.min(head(&w));
        assert!(surface(&w) - head(&w) <= 0.125 + 1e-9, "the lake keeps within its lag: lake {} table {}", surface(&w), head(&w));
    }
    assert!(w.in_dry_season());
    assert!(lowest >= floor - 1e-12, "the table never goes under the floor: lowest {lowest}");
    assert!(head(&w) - floor < 1e-3, "the table rests at the floor: {}", head(&w));
    assert!((surface(&w) - floor).abs() < 0.01, "the lake rests at the floor: {}", surface(&w));
    // The draw stopped: the reservoir holds no more than 0.25 m of table with the lake full.
    assert!(w.reservoir_m3 <= 0.25 * STORAGE + 1e-9, "reservoir {}", w.reservoir_m3);
    assert!(w.reservoir_m3 > 0.25 * STORAGE - 0.02, "and about that much: {}", w.reservoir_m3);
}

/// **The return runs at its rate, only outside the dry season, and only down to the set
/// point.** The seep's top-up is off (`seep_per_pump` 0) so the return is the only negative
/// booking of `core_seep`.
#[test]
fn the_return_runs_while_the_pump_runs_at_its_rate_down_to_the_set_point() {
    let set = 10.0 * BASE;
    let charged = |tick: u64, over: f64, dry_share: f64| {
        let mut w = world(Core { seep_per_pump: 0.0, dry_pump_share: dry_share, ..core() }, 0.5);
        w.tick = tick;
        w.aquifer_m3 -= set + over;
        w.reservoir_m3 += set + over;
        w.ledger.core_seep += set + over;
        w
    };
    let wet = ticks(0.8 * DAY_S);
    // Outside the season: 5 s of return.
    let mut w = charged(wet, 0.01, 0.0);
    assert!(!w.in_dry_season());
    let seep0 = w.ledger.core_seep;
    for _ in 0..ticks(5.0) {
        w.step_with(1);
    }
    let back = seep0 - w.ledger.core_seep;
    assert!(close(back, rate(0.75) * 5.0, 1e-9), "returned {back} against {}", rate(0.75) * 5.0);
    // Inside it, with the pump trickling: the draw only, never a return.
    let mut w = charged(ticks(0.1 * DAY_S), 0.01, 0.5);
    assert!(w.in_dry_season());
    let seep0 = w.ledger.core_seep;
    for _ in 0..ticks(5.0) {
        w.step_with(1);
    }
    let drawn = w.ledger.core_seep - seep0;
    assert!(close(drawn, rate(0.6) * 5.0, 1e-9), "the season draws {drawn}, returns nothing");
    // A sliver over the set point: exactly that goes back, and no more.
    let mut w = charged(wet, 5e-6, 0.0);
    let seep0 = w.ledger.core_seep;
    for _ in 0..20 {
        w.step_with(1);
    }
    assert!((seep0 - w.ledger.core_seep - 5e-6).abs() < 1e-15, "only the store over the set point returns");
}

/// **The return is gated by the pump**: with no stream (base flow 0) the Core does not run,
/// so a full reservoir stays full outside the season.
#[test]
fn no_pump_no_return() {
    let mut w = world(core(), 0.5);
    w.config.reentry_m3_per_s = 0.0;
    w.tick = ticks(0.8 * DAY_S);
    w.aquifer_m3 -= 0.1;
    w.reservoir_m3 += 0.1;
    for _ in 0..ticks(5.0) {
        w.step_with(1);
    }
    assert_eq!(w.reservoir_m3, 0.1);
}

/// **The tarn's feed pauses in the dry season** with the drawdown, at `dry_pump_share`, and
/// runs to the drawdown's floor outside it; with the drawdown off it is today's.
#[test]
fn the_raised_feed_pauses_in_the_dry_season_and_runs_to_the_low_floor() {
    let feed = 2e-4;
    let place = |w: &mut World| {
        let mut collect = |_: &mut World, _: (u32, u32, u32), want: f64, _: &mut Vec<usize>| want;
        raised_feed_deliver(w, 1.0, &mut Vec::new(), &mut collect)
    };
    let with = |c: Core, tick: u64, head_m: f64| {
        let mut w = world(c, 0.5);
        w.config.raised_lakes.push(RaisedLake { at: [6, 5, 1], level_y: 6, sealed: true, feed_m3_per_s: feed });
        w.tick = tick;
        w.aquifer_m3 = w.config.aquifer_volume_for_head(head_m);
        w
    };
    let (dry, wet) = (ticks(0.1 * DAY_S), ticks(0.8 * DAY_S));
    let one = feed * DT;
    assert_eq!(place(&mut with(core(), dry, DATUM_M)), 0.0, "paused in the season");
    assert!(close(place(&mut with(Core { dry_pump_share: 0.25, ..core() }, dry, DATUM_M)), 0.25 * one, 1e-12), "at the pump's dry share");
    assert!(close(place(&mut with(core(), wet, DATUM_M)), one, 1e-12), "runs outside it");
    // Table at 0.55 m: under the stream's floor (0.5 m is the drawdown's; the stream's is set
    // to 0.6 here), so only the drawdown's floor lets it run.
    let mut w = with(core(), wet, 0.55);
    w.config.reentry_floor_head_m = 0.6;
    assert!(close(place(&mut w), one, 1e-12), "to the low-water floor");
    let off = Core { drawdown: false, ..core() };
    assert!(close(place(&mut with(off, dry, DATUM_M)), one, 1e-12), "off: runs in the season");
    let mut w = with(off, wet, 0.55);
    w.config.reentry_floor_head_m = 0.6;
    assert_eq!(place(&mut w), 0.0, "off: stops at the stream's floor");
}

/// **The floor link is the larger of its setting and area · rate / lag**, at the faster of
/// the draw and the return. Hand-worked: 0.5 m² · (0.75 / 720) m/s / 0.125 m = 4.1667e-3.
#[test]
fn the_floor_link_is_sized_from_the_lake_area_and_the_faster_rate() {
    let mut w = world(core(), 0.5);
    let sized = 0.5 * (0.75 / DAY_S) / 0.125;
    assert!(close(lake_link_m2_per_s(&w), sized, 1e-12));
    w.config.lake_drain_m2_per_s = 0.1;
    assert_eq!(lake_link_m2_per_s(&w), 0.1, "a stronger setting stands");
    w.config.lake_drain_m2_per_s = 0.0;
    assert_eq!(lake_link_m2_per_s(&w), 0.0, "no link stays none");
    let mut w = world(Core { drawdown: false, ..core() }, 0.5);
    assert_eq!(lake_link_m2_per_s(&w), 1e-3, "off: the setting");
    w.config.core.drawdown = true;
    w.lake_datum_y = None;
    assert_eq!(lake_link_m2_per_s(&w), 1e-3, "no datum: the setting");
}

/// **Off, or with no datum, the Core is the one before**: the season seeps at
/// `seep_per_pump` base flows up to its capacity.
#[test]
fn off_or_without_a_datum_the_season_seeps_as_before() {
    for (label, mut w) in [("off", world(Core { drawdown: false, ..core() }, 0.5)), ("no datum", world(core(), 0.5))] {
        if label == "no datum" {
            w.lake_datum_y = None;
        }
        for _ in 0..ticks(10.0) {
            w.step_with(1);
        }
        assert!(close(w.ledger.core_seep, 2.0 * BASE * 10.0, 1e-9), "{label}: {}", w.ledger.core_seep);
        for _ in ticks(10.0)..ticks(300.0) {
            w.step_with(1);
        }
        assert!(close(w.reservoir_m3, 40.0 * BASE, 1e-9), "{label}: stops at the cap: {}", w.reservoir_m3);
    }
}

/// **Nothing leaves the world, and the lake comes back**: one dry season (360 s, the floor
/// reached at 300 s) and a wet one long enough for the whole return (0.2125 m³ at
/// 8.85e-4 m³/s: 240 s). The books close to rounding, the reservoir keeps its own identity,
/// and the table and the lake stand back near the datum (the reservoir keeps its set point,
/// 1e-3 m³, about 1 mm of table, the stream holds a little on the rock, and its inflow
/// keeps the lake a few centimetres over the table).
#[test]
fn a_season_and_its_return_conserve_the_water_and_bring_the_lake_back() {
    let mut w = world(core(), 0.5);
    let total0 = w.view().stored_m3();
    let mut lowest = f64::INFINITY;
    for t in 0..ticks(DAY_S) {
        w.step_with(1);
        lowest = lowest.min(surface(&w));
        if t % 400 == 0 {
            assert!((w.view().stored_m3() - total0).abs() < 1e-9, "tick {t}: stored {} against {total0}", w.view().stored_m3());
            assert!((w.reservoir_m3 - w.ledger.expected_reservoir()).abs() < 1e-12, "tick {t}: the reservoir's identity");
        }
    }
    assert!((w.view().stored_m3() - total0).abs() < 1e-9);
    assert!((w.reservoir_m3 - w.ledger.expected_reservoir()).abs() < 1e-12);
    assert!(lowest < DATUM_M - 0.2, "it fell: lowest {lowest}");
    assert!(head(&w) > DATUM_M - 0.05, "the table came back: {}", head(&w));
    assert!(surface(&w) > DATUM_M - 0.05, "the lake came back: {}", surface(&w));
}

/// The switch can be turned on a loaded world (the Core's knobs are read afresh each tick).
#[test]
fn the_drawdown_switch_is_a_loaded_knob() {
    let mut w = world(core(), 0.5);
    w.set_loaded_knob("world.core.drawdown", crate::registry::toml::Value::Boolean(false)).expect("admitted");
    assert!(!w.config.core.drawdown);
    w.set_loaded_knob("world.core.dry_draw_m_per_day", crate::registry::toml::Value::Float(0.3)).expect("admitted");
    assert_eq!(w.config.core.dry_draw_m_per_day, 0.3);
}
