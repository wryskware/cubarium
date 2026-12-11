//! DRY-SOIL (ECO-REBALANCE, 2026-12-11): **the dry season's soil evaporation runs the same on the
//! CPU water and on the GPU water the game runs.** The phase (`water::dry_soil`) is the CPU's,
//! on the slow water clock after the substeps, on whichever backend stepped them; it lowers the
//! soil buckets, which the GPU's infiltration reads as room through the pore journal. So the
//! fixture dries an 8 x 8 soil plot for 20 s of a strong dry season, rains a pulse on it (the
//! dried top layer must take it in on both backends) and dries it 10 s more. The two backends
//! must agree on the soil evaporated, the pore water and the free water to the device's unit
//! rounding, and each must keep its books.

use cubarium_voxel::weather::{Climate, DayClock, DayMode, WeatherSpeed};
use cubarium_voxel::{Command, Config, DT, Material, Pipes, World, water};
use cubarium_water_gpu::leg::GpuLeg;

const V: f64 = 0.125;
const N: u32 = 8;
const H: u32 = 10;
const SOIL_TOP: u32 = 6;
const FILL: f64 = 0.65;
/// m/s of water a column: strong, so 20 s empty most of the top row.
const RATE: f64 = 1e-3;
const DRY_TICKS: u32 = 400;
const AFTER_TICKS: u32 = 200;
/// The pulse, m³ a column: under the dried top row's room.
const PULSE: f64 = 2e-4;

fn config() -> Config {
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
    Config {
        width: N,
        depth: N,
        height: H,
        voxel_m: V,
        seed: 13,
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
        pipes: Pipes { enabled: true, ..Pipes::default() },
        day: DayClock { mode: DayMode::Off, length_min: 12.0, ..DayClock::default() },
        climate: c,
        ..Config::default()
    }
}

/// Soil rows 1..=6 at field capacity: each row's water put in as free water, then the cell made
/// soil, which keeps it as pore water (booked as the user's).
fn plot() -> World {
    let mut w = World::empty(config());
    let row = FILL * w.config().materials.pore_capacity(Material::Soil) * V * V * V;
    for z in 0..N {
        for x in 0..N {
            for y in 1..=SOIL_TOP {
                let got = w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: row });
                assert!((got - row).abs() < 1e-15, "fixture: the row's water");
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let want = row * f64::from(N * N * SOIL_TOP);
    assert!((w.pore_m3() - want).abs() < 1e-12, "fixture: pore {} not {want}", w.pore_m3());
    w
}

fn cpu_tick(w: &mut World) {
    water::begin(w);
    let due = w.water_due();
    water::rain(w);
    water::evaporate(w);
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = DT / f64::from(substeps);
    for _ in 0..substeps {
        water::infiltrate(w, sub_dt, 1);
        water::fall(w, 1);
        if due {
            water::exchange(w, 1);
        }
    }
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
}

fn gpu_tick(leg: &mut GpuLeg, w: &mut World) {
    water::begin(w);
    let due = w.water_due();
    let t = leg.step(w).expect("the GPU leg steps");
    assert_eq!(t.short, 0, "tick {}: units a take or commit could not find", w.tick());
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
}

/// `(soil evaporated, pore water, free water)` after the run, m³.
fn run(side: &str, w: &mut World, mut tick: impl FnMut(&mut World)) -> (f64, f64, f64) {
    for _ in 0..DRY_TICKS {
        tick(w);
    }
    let dried = w.view().ledger.soil_evaporation_out;
    assert!(dried > 0.0, "{side}: the dry season dried nothing");
    let pore = w.pore_m3();
    let got = w.apply(Command::RainPulse { volume_m3: PULSE * f64::from(N * N) });
    assert!((got - PULSE * f64::from(N * N)).abs() < 1e-12, "{side}: the pulse landed whole");
    for _ in 0..AFTER_TICKS {
        tick(w);
    }
    // The dried soil took the pulse in: the pore water rose by most of it, net of the drying since.
    let since = w.view().ledger.soil_evaporation_out - dried;
    let soaked = w.pore_m3() - pore + since;
    assert!(soaked > 0.9 * got, "{side}: the dried soil took {soaked} of the {got} pulse");
    let v = w.view();
    assert!(v.water_residual().abs() < 1e-9, "{side}: the world's books {:e}", v.water_residual());
    eprintln!("gpu_dry_soil {side}: soil evaporated {:.6e} m3, pore {:.6e}, free {:.6e}, soaked {soaked:.4e}", v.ledger.soil_evaporation_out, w.pore_m3(), w.pooled_m3());
    (v.ledger.soil_evaporation_out, w.pore_m3(), w.pooled_m3())
}

#[test]
fn the_dry_season_dries_the_soil_alike_on_the_cpu_and_the_gpu() {
    let mut cpu = plot();
    let a = run("CPU", &mut cpu, cpu_tick);
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return;
    }
    let mut leg = GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let mut gpu = plot();
    let b = run("GPU", &mut gpu, |w| gpu_tick(&mut leg, w));
    // The device keeps free water in integer units of 2^-30 of a cell: a few units a cell a tick.
    let unit = V * V * V / f64::from(cubarium_water_gpu::ONE);
    let slack = f64::from(DRY_TICKS + AFTER_TICKS) * f64::from(N * N) * 4.0 * unit;
    for (what, x, y) in [("soil evaporated", a.0, b.0), ("pore water", a.1, b.1), ("free water", a.2, b.2)] {
        assert!((x - y).abs() <= slack + 1e-3 * x.abs(), "{what}: CPU {x}, GPU {y} (slack {slack})");
    }
}
