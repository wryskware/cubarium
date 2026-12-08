//! CISTERN-3 (Wrysk, 2026-12-08: the cistern is lined, covered, in the ground, a plank lid with an
//! open draw hatch): the game steps water on the GPU, so the GPU water must hold the lined pit as
//! the CPU's does. A pit dug into soil (a 3 × 3 inside, two cells deep), its floor and walls
//! `Material::Liner`, a stone kerb round it on the ground and a timber lid over it but its one
//! hatch cell, half full. Two runs of 400 ticks (20 s), each on the CPU and, with
//! `CUBARIUM_WATER_GPU_TESTS=1` on a GPU host, on the device:
//! - **sun, no rain**: the pit loses exactly the open-water evaporation of its hatch's one column
//!   (to a hundredth), nothing through its liner, and no free water stands outside it;
//! - **rain, no sun**: the pit gains at least the rain on its hatch's column and at most the rain on
//!   the lid and the hatch (the lid's run-off into the hatch), never through the liner.
//!
//! The device's pit matches the CPU's to its unit rounding in both.

use cubarium_voxel::{Command, Config, DT, Material, Pipes, World, water};
use cubarium_water_gpu::leg::GpuLeg;

const V: f64 = 0.25;
const W: u32 = 16;
const H: u32 = 10;
const D: u32 = 16;
/// The ground's top row (soil 1..=TOP over bedrock 0): the pit's floor face.
const TOP: u32 = 5;
/// The footprint's low corner column (the kerb's ring), the inside and the pit's depth.
const O: (u32, u32) = (6, 6);
const INNER: u32 = 3;
const DEEP: u32 = 2;
const TICKS: u32 = 400;

fn gpu_tests() -> bool {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return false;
    }
    true
}

fn config(rain: f64, sun: f64) -> Config {
    Config {
        width: W,
        depth: D,
        height: H,
        voxel_m: V,
        seed: 17,
        film_retention_rock_m: 0.0,
        film_retention_soil_m: 0.0,
        film_hold_m: 0.0,
        rain_m_per_s: rain,
        evaporation_m_per_s: sun,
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
    for y in TOP + 1 - DEEP..=TOP {
        for z in O.1 + 1..=O.1 + INNER {
            for x in O.0 + 1..=O.0 + INNER {
                out.push((x, y, z));
            }
        }
    }
    out
}

/// The hatch: the lid's front row's middle cell.
fn hatch() -> (u32, u32, u32) {
    (O.0 + 1 + INNER / 2, TOP + 1, O.1 + 1)
}

/// Soil on bedrock, the pit dug and lined, the kerb and the lid but its hatch; half full.
fn pit(rain: f64, sun: f64) -> World {
    let mut w = World::empty(config(rain, sun));
    let set = |w: &mut World, x: u32, y: u32, z: u32, material: Material| {
        w.apply(Command::SetMaterial { x: i64::from(x), y, z, material });
    };
    for z in 0..D {
        for x in 0..W {
            set(&mut w, x, 0, z, Material::Bedrock);
            for y in 1..=TOP {
                set(&mut w, x, y, z, Material::Soil);
            }
        }
    }
    let n = INNER + 2;
    for dz in 0..n {
        for dx in 0..n {
            let (x, z) = (O.0 + dx, O.1 + dz);
            let ring = dx == 0 || dz == 0 || dx == n - 1 || dz == n - 1;
            let corner = (dx == 0 || dx == n - 1) && (dz == 0 || dz == n - 1);
            if ring {
                if !corner {
                    for y in TOP + 1 - DEEP..=TOP {
                        set(&mut w, x, y, z, Material::Liner);
                    }
                }
                set(&mut w, x, TOP + 1, z, Material::StoneWall);
            } else {
                for y in TOP + 1 - DEEP..=TOP {
                    set(&mut w, x, y, z, Material::Air);
                }
                set(&mut w, x, TOP - DEEP, z, Material::Liner);
                if (x, TOP + 1, z) != hatch() {
                    set(&mut w, x, TOP + 1, z, Material::TimberWall);
                }
            }
        }
    }
    let cell = V * V * V;
    for (x, y, z) in inside() {
        let got = w.apply(Command::AddWater { x: i64::from(x), y, z, volume_m3: 0.5 * cell });
        assert!((got - 0.5 * cell).abs() < 1e-12, "fixture: a half-full inside cell");
    }
    w
}

fn held(w: &World) -> f64 {
    inside().into_iter().map(|(x, y, z)| w.view().free_at(i64::from(x), y, z)).sum::<f64>() * V * V * V
}

/// Free water anywhere outside the inside and the hatch, m³.
fn outside(w: &World) -> f64 {
    let mut cells = inside();
    cells.push(hatch());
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

/// The pit's change over the run on the CPU, and on the GPU when asked for (its device's unit
/// slack beside it).
fn run(rain: f64, sun: f64) -> (f64, Option<(f64, f64)>, World) {
    let mut cpu = pit(rain, sun);
    let start = held(&cpu);
    for _ in 0..TICKS {
        cpu_tick(&mut cpu);
    }
    let change = held(&cpu) - start;
    if !gpu_tests() {
        return (change, None, cpu);
    }
    let mut leg = GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device");
    let mut gpu = pit(rain, sun);
    for _ in 0..TICKS {
        gpu_tick(&mut leg, &mut gpu);
    }
    let unit = V * V * V / f64::from(cubarium_water_gpu::ONE);
    let slack = f64::from(TICKS) * inside().len() as f64 * 4.0 * unit;
    assert!(outside(&gpu) < 1e-9 || rain > 0.0, "GPU: free water outside the pit: {}", outside(&gpu));
    (change, Some((held(&gpu) - start, slack)), cpu)
}

/// **The sun lifts the lined pit's water through its hatch alone, on the CPU and the GPU.**
#[test]
fn a_lined_covered_pit_loses_only_its_hatchs_evaporation_on_the_cpu_and_the_gpu() {
    let e = 1e-5;
    let (change, gpu, cpu) = run(0.0, e);
    let want = f64::from(TICKS) * DT * e * V * V;
    assert!((-change - want).abs() <= 1e-2 * want, "CPU: lost {}, its hatch's evaporation {want}", -change);
    assert!(outside(&cpu) < 1e-9, "CPU: free water outside the pit: {}", outside(&cpu));
    eprintln!("gpu_pit: CPU lost {:.4e} m3 (the hatch's evaporation {want:.4e})", -change);
    if let Some((g, slack)) = gpu {
        assert!((g - change).abs() <= slack + 1e-2 * want, "GPU changed {g}, CPU {change} (slack {slack})");
        eprintln!("gpu_pit: GPU lost {:.4e} m3", -g);
    }
}

/// **Rain reaches the lined pit only through its hatch, on the CPU and the GPU.**
#[test]
fn rain_reaches_a_lined_covered_pit_only_through_its_hatch_on_the_cpu_and_the_gpu() {
    let r = 1e-4;
    let (change, gpu, _) = run(r, 0.0);
    let column = f64::from(TICKS) * DT * r * V * V;
    let lid = f64::from(INNER * INNER) * column;
    assert!(change >= (1.0 - 1e-3) * column && change <= (1.0 + 1e-3) * lid, "CPU: gained {change}: the hatch's rain {column}, the lid's and hatch's {lid}");
    eprintln!("gpu_pit: CPU gained {:.2} hatch columns of rain", change / column);
    if let Some((g, slack)) = gpu {
        assert!(g >= (1.0 - 1e-3) * column - slack && g <= (1.0 + 1e-3) * lid + slack, "GPU gained {g}: the hatch's rain {column}, the lid's {lid}");
        assert!((g - change).abs() <= slack + 1e-2 * column, "GPU gained {g}, CPU {change} (slack {slack})");
        eprintln!("gpu_pit: GPU gained {:.2} hatch columns of rain", g / column);
    }
}
