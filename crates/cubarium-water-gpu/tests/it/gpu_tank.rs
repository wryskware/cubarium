//! CISTERN-2 (Wrysk, 2026-12-07: "real water in the tank yeah"): a cistern's water is world water
//! held by its stone, so the GPU water the game runs must hold it as the CPU's does. A stone tank
//! (a floor of stone cells on soil and a ring of stone walls round a 2 × 2 inside, two cells deep:
//! the colony's cistern blueprint at `depth` 3, laid here cell by cell) full of water, on soil, with
//! the sun lifting open water at the open budget's rate. The CPU half always runs (the fixture
//! means what the test needs: the tank loses only its surface's evaporation and its stone floor's
//! crevice seep, and no free water stands outside it); the GPU half needs a GPU and runs with
//! `CUBARIUM_WATER_GPU_TESTS=1`, ticking the same world on the device beside the CPU's: the tank's
//! water on the device matches the CPU's to the device's unit rounding, and no free water stands
//! outside the tank there either.

use cubarium_voxel::{Command, Config, DT, Material, Pipes, World, water};
use cubarium_water_gpu::leg::GpuLeg;

const V: f64 = 0.25;
const W: u32 = 16;
const H: u32 = 10;
const D: u32 = 16;
/// The ground's top row (soil 1..=TOP over bedrock 0); the tank's floor face.
const TOP: u32 = 2;
/// The tank's low corner column, its inside, and the depth of water it holds.
const O: (u32, u32) = (6, 6);
const INNER: u32 = 2;
const DEEP: u32 = 2;
/// Open-water evaporation, m/s.
const E: f64 = 1e-5;

fn gpu_tests() -> bool {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return false;
    }
    true
}

fn config() -> Config {
    Config {
        width: W,
        depth: D,
        height: H,
        voxel_m: V,
        seed: 13,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s: 0.0,
        evaporation_m_per_s: E,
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

/// The inside's cells, lowest first.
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

/// Soil on bedrock, the stone tank (its floor the first course, the ring `DEEP + 1` courses: the
/// blueprint's `depth`), full.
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
    for (x, y, z) in inside() {
        let cell = V * V * V;
        let got = w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: cell });
        assert!((got - cell).abs() < 1e-12, "fixture: a full inside cell");
    }
    w
}

fn held(w: &World) -> f64 {
    inside().into_iter().map(|(x, y, z)| w.view().free_at(i64::from(x), y, z)).sum::<f64>() * V * V * V
}

/// Free water anywhere outside the inside, m³.
fn outside(w: &World) -> f64 {
    let cells = inside();
    let v = w.view();
    let mut sum = 0.0;
    for y in 0..H {
        for z in 0..D {
            for x in 0..W {
                if !cells.contains(&(x, y, z)) {
                    sum += v.free_at(i64::from(x), y, z);
                }
            }
        }
    }
    sum * V * V * V
}

/// What the tank should lose in `secs`: its open surface's evaporation and its floor's seep
/// (dressed stone passes water at rock's crevice conductivity, `K × A`).
fn expected_loss(w: &World, secs: f64) -> f64 {
    let area = f64::from(INNER * INNER) * V * V;
    let k = w.view().config.materials.conductivity_m_per_s(Material::StoneWall);
    secs * area * (E + k)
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

/// **The stone tank holds its water, on the CPU and on the GPU**, 400 ticks (20 s): it loses its
/// surface's evaporation and its floor's seep and nothing else (a hundredth), no free water
/// stands outside it, and the device's tank holds what the CPU's does to within a unit a cell a
/// tick (2^-30 of a cell).
#[test]
fn a_stone_tank_holds_its_water_on_the_cpu_and_the_gpu() {
    let n = 400;
    let mut cpu = tank();
    let full = held(&cpu);
    for _ in 0..n {
        cpu_tick(&mut cpu);
    }
    let lost = full - held(&cpu);
    let want = expected_loss(&cpu, f64::from(n) * DT);
    assert!((lost - want).abs() <= 1e-2 * want, "CPU: lost {lost}, its evaporation and seep {want}");
    assert!(outside(&cpu) < 1e-9, "CPU: free water outside the tank: {}", outside(&cpu));
    eprintln!("gpu_tank: CPU lost {lost:.4e} m3 in {} s (evaporation and seep {want:.4e})", f64::from(n) * DT);
    if !gpu_tests() {
        return;
    }
    let mut leg = GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let mut gpu = tank();
    for _ in 0..n {
        gpu_tick(&mut leg, &mut gpu);
    }
    let g = full - held(&gpu);
    let unit = V * V * V / f64::from(cubarium_water_gpu::ONE);
    let slack = f64::from(n) * inside().len() as f64 * 4.0 * unit + 1e-2 * want;
    assert!((g - lost).abs() <= slack, "GPU lost {g}, CPU {lost} (slack {slack})");
    assert!(outside(&gpu) < 1e-9, "GPU: free water outside the tank: {}", outside(&gpu));
    eprintln!("gpu_tank: GPU lost {g:.4e} m3, CPU {lost:.4e} m3");
}
