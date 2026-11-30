//! WARDIAN-FLOOD: **a light rain keeps its books.** The closed budget's rain is a reservation
//! the GPU spreads over the sky cells in rounds, the leftover booked back each round as
//! `left - min(taken, left)`. On wardian's RTX 3070 (NVIDIA 615.78.08) that u64 subtraction
//! floored at zero gained a garbage high half, so the first round's share was a whole cell and
//! every sky cell filled to its room: World 2 gained ~52,000 cells in its first tick and flooded
//! to the ceiling (`runs/wardian-flood-2026-11-03/`). The downpour test's reservation is past
//! 2^32 units; this one is wardian's case, a shower reserving about a cell over the whole
//! sky (under 2^32 units, the reservation's high half zero).
//!
//! The claim is the closed budget's law: every tick the world's whole water is what it began
//! with (to 1e-9 of it), and a tick credits no more rain than it reserved.
//!
//! Needs a GPU: runs with `CUBARIUM_WATER_GPU_TESTS=1`, skips without it; the fixture's CPU half
//! always runs.

use cubarium_voxel::weather::RainMode;
use cubarium_voxel::{Command, Config, DT, World, water};
use cubarium_water_gpu::leg::GpuLeg;
use cubarium_water_gpu::Tick;

fn device() -> Option<GpuLeg> {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return None;
    }
    Some(GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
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

fn gpu_tick(leg: &mut GpuLeg, w: &mut World) -> Tick {
    water::begin(w);
    let due = w.water_due();
    let t = leg.step(w).expect("the GPU leg steps");
    assert_eq!(t.short, 0, "tick {}: units a take or commit could not find", w.tick());
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
    t
}

const WIDTH: u32 = 48;
const DEPTH: u32 = 32;
const HEIGHT: u32 = 96;
/// The shower's rain a tick, cells, over all 1,536 columns, as the rate is set (the weather
/// scales it; the fixture checks it stays under 2^32 units, 4 cells).
const RAIN_CELLS: f64 = 0.5;
/// 2^32 units, cells.
const HALF_CELLS: f64 = 4.0;
const ONE: f64 = (1u64 << 30) as f64;

/// A generated world under the closed budget, its rain rate set so a shower reserves
/// [`RAIN_CELLS`] a tick over its sky.
fn shower_world() -> World {
    let probe = Config { width: WIDTH, height: HEIGHT, depth: DEPTH, ..Config::default() };
    let r0 = probe.climate.mode(RainMode::Shower).expect("a shower mode").rate_r0;
    let per_column_m3 = RAIN_CELLS * probe.voxel_volume() / f64::from(WIDTH * DEPTH);
    let rain_m_per_s = per_column_m3 / (r0 * DT * probe.cell_area());
    let mut w = World::new(Config {
        seed: 11,
        closed_water_budget: true,
        initial_atmosphere_m3: 400.0 * probe.voxel_volume(),
        initial_aquifer_head_m: 1.0,
        rain_m_per_s,
        evaporation_m_per_s: 1e-6,
        ..probe
    });
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w
}

fn force(w: &mut World) {
    if w.weather().mode() != RainMode::Shower {
        w.force_rain(RainMode::Shower);
    }
}

#[test]
fn a_light_rain_credits_no_more_than_it_reserved() {
    const TICKS: u32 = 20;
    let mut cpu = shower_world();
    let mut gpu = cpu.clone();
    let cell = cpu.config().voxel_volume();
    let all0 = cpu.view().total_water_m3();
    let tol = 1e-9 * all0.max(1.0);

    // The fixture, on the CPU: it rains every tick, a fraction of the sky's cells and under
    // 2^32 units a tick, and the law holds.
    for t in 0..TICKS {
        let rain0 = cpu.view().ledger.rain_in;
        force(&mut cpu);
        cpu_tick(&mut cpu);
        let all = cpu.view().total_water_m3();
        assert!((all - all0).abs() <= tol, "fixture: CPU tick {t}: the world's water {all} m³, began {all0}");
        let fell = (cpu.view().ledger.rain_in - rain0) / cell;
        assert!(fell > 0.0 && fell < HALF_CELLS, "fixture: CPU tick {t}: {fell} cells fell");
    }

    let Some(mut leg) = device() else { return };
    for t in 0..TICKS {
        force(&mut gpu);
        let tick = gpu_tick(&mut leg, &mut gpu);
        let v = gpu.view();
        let all = v.total_water_m3();
        assert!(
            (all - all0).abs() <= tol,
            "GPU tick {t}: the world's water {all} m³, began {all0} ({:+} cells; rain credited {} units)",
            (all - all0) / cell,
            tick.rain_units
        );
        assert!(
            (tick.rain_units as f64) < HALF_CELLS * ONE,
            "GPU tick {t}: rain credited {} units ({} cells), reserved under {HALF_CELLS} cells",
            tick.rain_units,
            tick.rain_units as f64 / ONE
        );
        if t == 0 {
            assert!(tick.rain_units > 0, "fixture: no rain credited on the first tick");
        }
    }
}
