//! GPU-WATER-FIX: **a downpour keeps its books** on a small world built to share what World 5's
//! downpour has and the other fixtures lack: a closed budget (the rain reserved out of the sky,
//! spread by the GPU in rounds, refunded at the readback), columns three mask words tall, and a
//! tick's reservation past 2^32 units (the u64 halves of the rain's books both in use). On World
//! 5 the GPU arm made ~256 m³ of water a tick under a forced downpour while the CPU arm's books
//! closed (`runs/gpu-water-d-2026-11-02/evidence/job/run/agree-w5-downpour.jsonl`).
//!
//! The claim is the closed budget's law, not a run's output: under a closed budget water only
//! moves between the world's stores, so every tick the world's whole water is what it began
//! with, and the ledger's residual stays at rounding (both to 1e-9 of the world's water: the
//! snaps carry their rounding, so the GPU's fixed point adds at most half a unit in all). Then,
//! loosely, the GPU's standing water is the CPU's (the lateral exchange runs in a different
//! order, so a fraction of a cell, never the world's water again).
//!
//! Needs a GPU: runs with `CUBARIUM_WATER_GPU_TESTS=1` (labd's 5090 lane), skips without it; the
//! fixture's CPU half always runs. It uses only what the leg had before GPU-WATER-FIX, so it
//! also runs against the pre-fix tree (the evidence job's "before"); the per-phase audit is the
//! agree bench's (`CUBARIUM_WATER_GPU_AUDIT=1`).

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
/// Three 32-row mask words a column.
const HEIGHT: u32 = 96;
/// The downpour's reservation a tick, cells: past 2^32 units (4 cells).
const RAIN_CELLS: f64 = 8.0;

/// A generated world (soil, a table, an open outlet) under the closed budget, its rain rate set
/// so a downpour reserves [`RAIN_CELLS`] a tick over its sky.
fn downpour_world() -> World {
    let probe = Config { width: WIDTH, height: HEIGHT, depth: DEPTH, ..Config::default() };
    let downpour_r0 = probe.climate.mode(RainMode::Downpour).expect("a downpour mode").rate_r0;
    let per_column_m3 = RAIN_CELLS * probe.voxel_volume() / f64::from(WIDTH * DEPTH);
    let rain_m_per_s = per_column_m3 / (downpour_r0 * DT * probe.cell_area());
    let mut w = World::new(Config {
        seed: 7,
        closed_water_budget: true,
        initial_atmosphere_m3: 400.0 * probe.voxel_volume() * RAIN_CELLS,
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

/// The bench's forcing: a downpour whenever the sky is clear.
fn force(w: &mut World) {
    if w.weather().mode() == RainMode::Clear {
        w.force_rain(RainMode::Downpour);
    }
}

fn standing(w: &World) -> f64 {
    w.view().stored_m3()
}

#[test]
fn a_downpour_on_a_tall_closed_world_keeps_its_books() {
    const TICKS: u32 = 300;
    let mut cpu = downpour_world();
    let mut gpu = cpu.clone();
    let cell = cpu.config().voxel_volume();
    let all0 = cpu.view().total_water_m3();
    let tol = 1e-9 * all0.max(1.0);

    // The fixture, on the CPU: it pours (a downpour each tick, the reservation past 2^32 units),
    // and the closed budget's law holds there.
    let rain0 = cpu.view().ledger.rain_in;
    for t in 0..TICKS {
        force(&mut cpu);
        cpu_tick(&mut cpu);
        let all = cpu.view().total_water_m3();
        assert!((all - all0).abs() <= tol, "fixture: CPU tick {t}: the world's water {all} m³, began {all0}");
    }
    let fell = (cpu.view().ledger.rain_in - rain0) / cell;
    assert!(fell > f64::from(TICKS) * RAIN_CELLS * 0.5, "fixture: {fell} cells fell in {TICKS} ticks");
    assert!(cpu.atmosphere_m3() > 0.0, "fixture: the sky ran dry");

    let Some(mut leg) = device() else { return };
    let mut cpu = downpour_world();
    for t in 0..TICKS {
        force(&mut cpu);
        force(&mut gpu);
        cpu_tick(&mut cpu);
        let tick = gpu_tick(&mut leg, &mut gpu);
        let v = gpu.view();
        let all = v.total_water_m3();
        assert!(
            (all - all0).abs() <= tol,
            "GPU tick {t}: the world's water {all} m³, began {all0} ({:+} cells)",
            (all - all0) / cell
        );
        let r = v.total_residual();
        assert!(r.abs() <= tol, "GPU tick {t}: residual {r} m³ ({:+} cells)", r / cell);
        if t == 0 {
            assert!(tick.rain_units > u64::from(u32::MAX), "fixture: the tick's rain {} units, under 2^32", tick.rain_units);
        }
    }
    let (a, b) = (standing(&cpu), standing(&gpu));
    assert!((a - b).abs() <= 0.05 * a + cell, "standing water: CPU {a} m³, GPU {b} m³ ({:+} cells)", (b - a) / cell);
}
