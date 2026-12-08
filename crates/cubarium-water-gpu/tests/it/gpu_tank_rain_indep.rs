//! CISTERN-TEST (independent): **a stone tank keeps the rain that falls into it, on the CPU and on
//! the GPU water the game runs.** The requirement (design/direction.md, Colony; Wrysk,
//! 2026-12-07: "real water in the tank yeah"): the tank's water is world water inside its walls,
//! rain adds to it. A stone tank (a stone floor course on soil and a ring of stone walls round a
//! 2 x 2 inside two cells deep) holds one cell layer of water, so it has a cell of room, under
//! heavy open-budget rain and no sun. In 20 s the tank must gain at least the rain on its inside's
//! columns and at most the rain on its whole footprint (the rim's run-off), both less its stone
//! floor's crevice seep (`K × A`). Water leaking through a wall, or a device that drops or
//! invents rain over the tank, breaks the bound. The GPU half (with `CUBARIUM_WATER_GPU_TESTS=1`
//! on a GPU host) must meet the same bound and match the CPU's tank to its unit rounding.

use cubarium_voxel::{Command, Config, DT, Material, Pipes, World, water};
use cubarium_water_gpu::leg::GpuLeg;

const V: f64 = 0.25;
const W: u32 = 16;
const H: u32 = 10;
const D: u32 = 16;
const TOP: u32 = 2;
/// The ring's low corner column; the inside is `INNER` square and `DEEP` cells deep.
const O: (u32, u32) = (6, 6);
const INNER: u32 = 2;
const DEEP: u32 = 2;
/// Rain, m/s (heavy: 2 mm in the run, a small share of the tank's room).
const R: f64 = 1e-4;
const TICKS: u32 = 400;

fn config() -> Config {
    Config {
        width: W,
        depth: D,
        height: H,
        voxel_m: V,
        seed: 29,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s: R,
        evaporation_m_per_s: 0.0,
        closed_water_budget: false,
        initial_aquifer_head_m: 0.0,
        spring_k_m2_per_s: 0.0,
        reentry_m3_per_s: 0.0,
        lake_drain_m2_per_s: 0.0,
        outlet_m3_per_s: 0.0,
        pipes: Pipes { enabled: true, ..Pipes::default() },
        ..Config::default()
    }
}

fn inside() -> Vec<(u32, u32, u32)> {
    let mut out = Vec::new();
    for y in TOP + 2..=TOP + 1 + DEEP {
        for z in O.1 + 1..=O.1 + INNER {
            for x in O.0 + 1..=O.0 + INNER {
                out.push((x, y, z));
            }
        }
    }
    out
}

/// Soil on bedrock, the stone tank built, its lowest inside layer full and the one above empty.
fn tank() -> World {
    let mut w = World::empty(config());
    for z in 0..D {
        for x in 0..W {
            for y in 1..=TOP {
                w.apply(Command::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let n = INNER + 2;
    for dy in 1..=DEEP + 1 {
        for dz in 0..n {
            for dx in 0..n {
                let ring = dx == 0 || dz == 0 || dx == n - 1 || dz == n - 1;
                if ring || dy == 1 {
                    w.apply(Command::SetMaterial { x: i64::from(O.0 + dx), y: TOP + dy, z: O.1 + dz, material: Material::StoneWall });
                }
            }
        }
    }
    let cell = V * V * V;
    for (x, y, z) in inside().into_iter().filter(|c| c.1 == TOP + 2) {
        let got = w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: cell });
        assert!((got - cell).abs() < 1e-12, "fixture: a full bottom cell");
    }
    w
}

fn held(w: &World) -> f64 {
    inside().into_iter().map(|(x, y, z)| w.view().free_at(i64::from(x), y, z)).sum::<f64>() * V * V * V
}

/// The stone floor's seep over the run, m³ (crevice conductivity × the inside's area × time).
fn seep(w: &World, secs: f64) -> f64 {
    w.view().config.materials.conductivity_m_per_s(Material::StoneWall) * f64::from(INNER * INNER) * V * V * secs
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

/// The bound on what the tank gained in the run (module note).
fn within_the_rain(side: &str, w: &World, gained: f64) {
    let secs = f64::from(TICKS) * DT;
    let column = R * secs * V * V;
    let (inner, outer) = (f64::from(INNER * INNER) * column, f64::from((INNER + 2) * (INNER + 2)) * column);
    let s = seep(w, secs);
    assert!(gained + 1.01 * s >= 0.999 * inner, "{side}: gained {gained} (+ seep {s}) under the inside's rain {inner}");
    assert!(gained + 0.99 * s <= 1.001 * outer, "{side}: gained {gained} (+ seep {s}) over the footprint's rain {outer}");
    assert!(w.view().water_residual().abs() < 1e-9, "{side}: the world's books {:e}", w.view().water_residual());
    eprintln!("gpu_tank_rain_indep {side}: gained {gained:.4e} m3, seep {s:.4e}, inside's rain {inner:.4e}, footprint's {outer:.4e}");
}

#[test]
fn a_stone_tank_keeps_the_rain_on_the_cpu_and_the_gpu() {
    let mut cpu = tank();
    let before = held(&cpu);
    for _ in 0..TICKS {
        cpu_tick(&mut cpu);
    }
    let cpu_gain = held(&cpu) - before;
    within_the_rain("CPU", &cpu, cpu_gain);
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return;
    }
    let mut leg = GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let mut gpu = tank();
    for _ in 0..TICKS {
        gpu_tick(&mut leg, &mut gpu);
    }
    let gpu_gain = held(&gpu) - before;
    within_the_rain("GPU", &gpu, gpu_gain);
    // The device keeps water in integer units of 2^-30 of a cell: a few units a cell a tick.
    let unit = V * V * V / f64::from(cubarium_water_gpu::ONE);
    let slack = f64::from(TICKS) * inside().len() as f64 * 4.0 * unit + 1e-3 * cpu_gain.abs();
    assert!((gpu_gain - cpu_gain).abs() <= slack, "GPU gained {gpu_gain}, CPU {cpu_gain} (slack {slack})");
}
