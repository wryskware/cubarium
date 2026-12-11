//! **TESTS-DRYAIR**: the live schedule runs the Core's draw on the dry season's sky
//! (`cubarium_voxel::water::core_draw`, ECO-REBALANCE DRY-AIR) as `World::step` does: once per
//! water step, with that step's time, at a water step every tick and every four ticks.
//!
//! A closed empty world whose only water is `A` m³ of vapour at moisture 0.9 (capacity share
//! 1 / 0.9), in a dry season's heart, the Core on with a spring and no base flow. The target is
//! `0.2 · A / 0.9`, and `n` ticks' draw is `(A − target)(1 − e^(−n·dt/τ))`, worked by hand.

use cubarium_voxel::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use cubarium_voxel::{Config, Core, DT, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig};

const A: f64 = 1.0;
const M: f64 = 0.9;
const RH: f64 = 0.2;
const TAU: f64 = 10.0;
const TICKS: u64 = 40;

fn world() -> World {
    let mut cl = Climate::tropical_jungle();
    cl.weather_speed = WeatherSpeed::Fixed(1.0);
    cl.drift_sd_c = 0.0;
    cl.fronts_per_day = 0.0;
    cl.spells = false;
    cl.wet_trend_sd = 0.0;
    for m in [&mut cl.drizzle, &mut cl.shower, &mut cl.downpour] {
        m.lambda_max_per_h = 0.0;
    }
    cl.capacity_share = 1.0 / M;
    cl.dry_season = true;
    cl.dry_season_every_days = 1.0;
    cl.dry_season_len_days = 0.5;
    cl.dry_season_phase_days = 0.0;
    cl.dry_season_len_step_days = 0.0;
    cl.dry_season_wet_step_days = 0.0;
    cl.dry_season_jitter_days = 0.0;
    cl.dry_season_lead_days = 0.0;
    cl.dry_season_lag_days = 0.0;
    cl.dry_season_warm_c = 0.0;
    cl.dry_soil_evaporation_m_per_s = 0.0;
    cl.dry_season_rh = RH;
    cl.dry_air_draw_s = TAU;
    let mut c = Config {
        width: 4,
        depth: 4,
        height: 4,
        voxel_m: 0.25,
        seed: 3,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: 0.0,
        closed_water_budget: true,
        initial_atmosphere_m3: A,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        reentry_from_aquifer: true,
        reentry_floor_head_m: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        day: DayClock { mode: DayMode::Off, length_min: 120.0, ..DayClock::default() },
        climate: cl,
        ..Config::default()
    };
    c.core = Core { enabled: true, seep_per_pump: 0.0, dry_pump_share: 0.0, ..Core::default() };
    let mut w = World::empty(c);
    w.set_spring_cell(Some((1, 1, 1)));
    assert!((w.moisture() - M).abs() < 1e-12, "fixture: moisture {}", w.moisture());
    w
}

#[test]
fn the_live_schedule_draws_the_dry_seasons_sky_as_the_world_step_does() {
    let want = (A - RH * A / M) * (1.0 - (-(TICKS as f64) * DT / TAU).exp());
    for every in [1u32, 4] {
        let mut sim = Sim::new(
            world(),
            Flora::new(FloraConfig::default()),
            Fauna::new(FaunaConfig::default()),
            SimConfig { threads: 1, overlap: false, water_every: every },
            None,
        );
        for _ in 0..TICKS {
            sim.step();
        }
        let v = sim.world().view();
        let drawn = v.ledger.core_drawn;
        assert!((drawn - want).abs() <= 1e-9 * want, "water every {every}: the schedule drew {drawn:e}, want {want:e}");
        assert!((v.reservoir_m3 - drawn).abs() <= 1e-12 * want, "water every {every}: the reservoir holds {:e}", v.reservoir_m3);
        for (name, r) in [("total", v.total_residual()), ("sky", v.atmosphere_residual()), ("reservoir", v.reservoir_residual()), ("in-world", v.water_residual())] {
            assert!(r.abs() < 1e-12, "water every {every}: the {name} books are off by {r:e}");
        }
    }
}
