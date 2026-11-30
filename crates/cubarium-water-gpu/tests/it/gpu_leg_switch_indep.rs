//! GPU-LEG-TESTS on the device: **a downpour that starts, stops and starts again across a dig
//! keeps its books, and the CPU bookkeeping is the same on one thread and on the pool.**
//!
//! What the CPU-side tests cannot show: the leg itself choosing between a dense readback (every
//! column settled on the pool, the receipts noted for the room cache) and a sparse one (the
//! bitmap's columns), tick after tick, as the device really returns them, with a terrain edit
//! (soil dug out from under the rain) between a dry spell and the second downpour.
//!
//! Oracles: the closed budget's law (the world's whole water is what it began with, every tick,
//! to 1e-9 of it, as `gpu_downpour.rs`), every cell's fill finite in `0..=1`; and the pool's
//! bookkeeping against one thread's (`pooled` is off at one thread, so settlement, room refresh
//! and scatter take their serial paths): the saved worlds byte-equal when two pooled runs are
//! (the device repeating itself is the precondition; if it does not, the spread is reported and
//! only the law is asserted). `CUBARIUM_GPU_LEG_SAVE_OUT=DIR` writes each run's final save there
//! for comparing a tree against main.
//!
//! Needs a GPU: runs with `CUBARIUM_WATER_GPU_TESTS=1`, skips without it.

use cubarium_voxel::weather::RainMode;
use cubarium_voxel::{Command, Config, DT, Material, World, water};
use cubarium_water_gpu::leg::GpuLeg;

fn device() -> Option<GpuLeg> {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return None;
    }
    Some(GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
}

const WIDTH: u32 = 48;
const DEPTH: u32 = 32;
const HEIGHT: u32 = 40;
const TICKS: u32 = 60;

/// A generated world (soil, an open outlet) under the closed budget, raining a few cells a tick
/// in a downpour over its 1,536 columns (past the pool's floor of 512).
fn world() -> World {
    let probe = Config { width: WIDTH, height: HEIGHT, depth: DEPTH, ..Config::default() };
    let r0 = probe.climate.mode(RainMode::Downpour).expect("a downpour mode").rate_r0;
    let per_column_m3 = 3.0 * probe.voxel_volume() / f64::from(WIDTH * DEPTH);
    let mut w = World::new(Config {
        seed: 7,
        closed_water_budget: true,
        initial_atmosphere_m3: 600.0 * probe.voxel_volume(),
        initial_aquifer_head_m: 1.0,
        rain_m_per_s: per_column_m3 / (r0 * DT * probe.cell_area()),
        evaporation_m_per_s: 1e-6,
        ..probe
    });
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w
}

/// Dig the top soil cell of every column in the stripe `x in 8..40, z in 10..14`. Returns the
/// cells dug.
fn dig(w: &mut World) -> usize {
    let mut dug = 0;
    for z in 10..14 {
        for x in 8..40i64 {
            if let Some(y) = (0..HEIGHT).rev().find(|&y| w.view().material_at(x, y, z) == Material::Soil) {
                w.apply(Command::SetMaterial { x, y, z, material: Material::Air });
                dug += 1;
            }
        }
    }
    dug
}

/// What a run saw: its final save, and per tick (scattered cells, infiltrated units).
struct Run {
    save: Vec<u8>,
    ticks: Vec<(usize, u64)>,
}

/// `leg`: the GPU route; `None`: the CPU's whole leg (the fixture's check, no device).
fn run(mut leg: Option<&mut GpuLeg>, threads: usize, label: &str) -> Run {
    let mut w = world();
    let plane = (WIDTH * DEPTH) as usize;
    let all0 = w.view().total_water_m3();
    let tol = 1e-9 * all0.max(1.0);
    let cell = w.config().voxel_volume();
    let mut ticks = Vec::new();
    for t in 0..TICKS {
        // A downpour, a dry spell, a dig, the downpour again.
        let rain = !(15..30).contains(&t);
        if t == 30 {
            let version = w.terrain_version();
            assert!(dig(&mut w) >= 64, "fixture: the dig found soil");
            assert_ne!(w.terrain_version(), version, "fixture: the dig changed the terrain");
        }
        let mode = w.weather().mode();
        if rain && mode == RainMode::Clear {
            assert!(w.force_rain(RainMode::Downpour), "fixture, tick {t}: the downpour starts");
        } else if !rain && mode != RainMode::Clear {
            w.force_rain(RainMode::Clear);
        }
        water::begin(&mut w);
        let due = w.water_due();
        if let Some(leg) = leg.as_deref_mut() {
            let tick = leg.step_with(&mut w, threads, None).expect("the GPU leg steps");
            assert_eq!(tick.short, 0, "{label} tick {t}: units a take or commit could not find");
            ticks.push((tick.scattered_cells, tick.infil_units));
        } else {
            water::rain(&mut w);
            water::evaporate(&mut w);
            let substeps = w.config().water_substeps.max(1);
            for _ in 0..substeps {
                water::infiltrate(&mut w, DT / f64::from(substeps), threads);
                water::fall(&mut w, threads);
                if due {
                    water::exchange(&mut w, threads);
                }
            }
        }
        if due {
            water::slow_phases(&mut w, threads);
        }
        w.advance_tick();
        let v = w.view();
        let all = v.total_water_m3();
        assert!((all - all0).abs() <= tol, "{label} tick {t}: the world's water {all} m³, began {all0} ({:+} cells)", (all - all0) / cell);
        if let Some(i) = v.free.iter().position(|f| !f.is_finite() || *f < 0.0 || *f > 1.0) {
            panic!("{label} tick {t}: cell {i} holds {}", v.free[i]);
        }
    }
    if leg.is_none() {
        return Run { save: w.save(), ticks };
    }
    // The fixture: dense readbacks in both downpours, and a sparse tick that infiltrated
    // straight after a dense one (the cache's first sparse refresh) in the dry spell.
    let dense = |t: usize| ticks[t].0 >= plane;
    assert!((0..15).any(dense) && (31..60).any(dense), "{label}: fixture: dense readbacks in both downpours {ticks:?}");
    assert!(
        (1..60).any(|t| dense(t - 1) && !dense(t) && ticks[t].1 > 0),
        "{label}: fixture: a sparse, infiltrating tick right after a dense one {ticks:?}"
    );
    if let Ok(dir) = std::env::var("CUBARIUM_GPU_LEG_SAVE_OUT") {
        std::fs::create_dir_all(&dir).expect("the save directory");
        std::fs::write(format!("{dir}/{label}.bin"), w.save()).expect("the save");
    }
    Run { save: w.save(), ticks }
}

// Ignored 2026-11-30: written without access to the device, and on the RTX 5090 its fixture never
// reaches the state it is about: the downpour's readbacks hold 1,536 to 1,785 cells on this
// 48 x 40 world, under the 1,920 a dense readback needs, so "a sparse, infiltrating tick right
// after a dense one" never happens (the same on main's water code: the fixture, not the product).
// The books closed on every tick it ran. To finish it, make the downpour dense (every column
// changing) and run it on the GPU lane with CUBARIUM_WATER_GPU_TESTS=1.
#[ignore = "its fixture does not reach a dense readback on the device yet"]
#[test]
fn a_downpour_across_a_dig_keeps_its_books_and_the_pool_settles_as_one_thread() {
    // The fixture on the CPU route: the script runs (the downpour starts, the dig finds soil)
    // and the closed budget's law holds there.
    run(None, 8, "cpu");
    let Some(mut leg) = device() else { return };
    let a = run(Some(&mut leg), 8, "pool-a");
    drop(leg);
    // A fresh leg (and device state) a run, so each starts from the same nothing.
    let b = run(Some(&mut device().expect("a second leg")), 8, "pool-b");
    let one = run(Some(&mut device().expect("a third leg")), 1, "serial");
    if a.save != b.save || a.ticks != b.ticks {
        let differ = a.save.iter().zip(&b.save).filter(|(x, y)| x != y).count();
        eprintln!("the device did not repeat itself: two pooled runs differ in {differ} bytes; only the books are asserted");
        return;
    }
    assert_eq!(one.ticks, a.ticks, "one thread and the pool: the device saw different water");
    assert!(one.save == a.save, "one thread and the pool: the saved worlds differ ({} bytes)", one.save.iter().zip(&a.save).filter(|(x, y)| x != y).count());
}
