//! GPU-WATER-D: the GPU leg against the CPU's water rules on small worlds.
//!
//! These need a GPU: they run with `CUBARIUM_WATER_GPU_TESTS=1` (labd's 5090
//! lane: `cargo nextest run -p cubarium-water-gpu --lib --tests`) and skip without it, so a
//! plain `cargo test` on a machine without the device stays green. With the variable set, no
//! device is a failure.
//!
//! Each claim comes from the rules, not from a run's output:
//! - still water stays still; a column falls to its floor; poured water levels out; the books
//!   close (the ledger's residual) under rain, evaporation, infiltration and the spring;
//! - the CPU mirror is the device's water after every tick, the CPU's own writes between ticks
//!   (water added, terrain dug) included;
//! - the vertical phases (fall, rain, infiltration), whose rules have one answer, agree with the
//!   CPU's to the fixed point's rounding; the lateral exchange, which the GPU runs in parallel
//!   passes where the CPU runs columns in turn, agrees to a fraction of a cell.

use cubarium_voxel::{Command, Config, Material, Pipes, Topology, World, water};
use cubarium_water_gpu::leg::GpuLeg;
use cubarium_water_gpu::{ONE, Tick};

fn device() -> Option<GpuLeg> {
    if std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() != Some("1") {
        eprintln!("skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
        return None;
    }
    Some(GpuLeg::open().expect("CUBARIUM_WATER_GPU_TESTS=1 but no GPU water device"))
}

/// The CPU's tick of water, as the sim chains it.
fn cpu_tick(w: &mut World) {
    water::begin(w);
    let due = w.water_due();
    water::rain(w);
    water::evaporate(w);
    let substeps = w.config().water_substeps.max(1);
    let sub_dt = cubarium_voxel::DT / f64::from(substeps);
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

/// The same tick with the GPU leg in place of the rain, evaporation and substeps; the mirror
/// checked against the device right after its readback.
fn gpu_tick(leg: &mut GpuLeg, w: &mut World) -> Tick {
    water::begin(w);
    let due = w.water_due();
    let t = leg.step(w).expect("the GPU leg steps");
    assert_eq!(t.short, 0, "tick {}: units a take or commit could not find", w.tick());
    mirror_is_device(leg, w);
    if due {
        water::slow_phases(w, 1);
    }
    w.advance_tick();
    t
}

/// Every cell of the world's free water is the device's, unit for unit.
fn mirror_is_device(leg: &GpuLeg, w: &World) {
    let dev = leg.water().expect("a device state").read_free(leg.gpu()).expect("read back");
    let free = &w.view().free;
    assert_eq!(dev.len(), free.len());
    for (i, (&d, &f)) in dev.iter().zip(free.iter()).enumerate() {
        let u = (f * f64::from(ONE)).round() as u32;
        assert_eq!(d, u, "tick {}: cell {i}: device {d} units, mirror {f}", w.tick());
    }
}

fn books(w: &World, what: &str) {
    let v = w.view();
    let r = v.total_residual();
    assert!(r.abs() <= 1e-9 * v.total_water_m3().max(1.0), "{what}: residual {r} m³ of {} m³", v.total_water_m3());
}

/// Small closed fixtures: no weather, no groundwater, no film retention.
fn still(width: u32, height: u32, depth: u32) -> Config {
    Config {
        width,
        depth,
        height,
        voxel_m: 1.0,
        seed: 31,
        topology: if depth == 1 { Topology::Ring } else { Topology::Torus },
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
        ..Config::default()
    }
}

fn set(w: &mut World, x: i64, y: u32, z: u32, material: Material) {
    w.apply(Command::SetMaterial { x, y, z, material });
}

fn add(w: &mut World, x: i64, y: u32, z: u32, volume_m3: f64) {
    let got = w.apply(Command::AddWater { x, y, z, volume_m3 });
    assert!((got - volume_m3).abs() < 1e-9, "fixture refused water at {x},{y},{z}");
}

/// A walled channel `width` long: bedrock floor at y = 0 and walls at both ends.
fn channel(width: u32) -> World {
    let mut w = World::empty(still(width, 8, 1));
    for x in 0..i64::from(width) {
        set(&mut w, x, 0, 0, Material::Bedrock);
        if x == 0 || x == i64::from(width) - 1 {
            for y in 1..8 {
                set(&mut w, x, y, 0, Material::Bedrock);
            }
        }
    }
    w
}

fn column_water(w: &World, x: i64, z: u32) -> f64 {
    (0..w.config().height).map(|y| w.view().free_at(x, y, z)).sum()
}

#[test]
fn still_water_stays_still() {
    let Some(mut leg) = device() else { return };
    let mut w = channel(8);
    for x in 1..7 {
        add(&mut w, x, 1, 0, 1.0);
        add(&mut w, x, 2, 0, 0.5);
    }
    let start = w.view().free.to_vec();
    for _ in 0..120 {
        gpu_tick(&mut leg, &mut w);
    }
    for (i, (&a, &b)) in start.iter().zip(w.view().free.iter()).enumerate() {
        assert!((a - b).abs() <= 1e-6, "cell {i}: {a} became {b} in a level pool");
    }
    books(&w, "still");
}

#[test]
fn a_column_falls_as_on_the_cpu() {
    let Some(mut leg) = device() else { return };
    let mut cpu = World::empty(still(1, 12, 1));
    set(&mut cpu, 0, 0, 0, Material::Bedrock);
    add(&mut cpu, 0, 10, 0, 0.5);
    add(&mut cpu, 0, 9, 0, 0.25);
    let mut gpu = cpu.clone();
    for t in 0..40 {
        cpu_tick(&mut cpu);
        gpu_tick(&mut leg, &mut gpu);
        for y in 0..12 {
            let (a, b) = (cpu.view().free_at(0, y, 0), gpu.view().free_at(0, y, 0));
            assert!((a - b).abs() <= 1e-6, "tick {t}, row {y}: CPU {a}, GPU {b}");
        }
    }
    // Down on the floor, the water is one cell three quarters full.
    assert!((gpu.view().free_at(0, 1, 0) - 0.75).abs() <= 1e-6, "{:?}", &gpu.view().free);
    books(&gpu, "fall");
}

#[test]
fn poured_water_levels_out_and_agrees_with_the_cpu() {
    let Some(mut leg) = device() else { return };
    let mut cpu = channel(12);
    for x in 1..4 {
        for y in 1..5 {
            add(&mut cpu, x, y, 0, 1.0);
        }
    }
    let total: f64 = (0..12).map(|x| column_water(&cpu, x, 0)).sum();
    let mut gpu = cpu.clone();
    for _ in 0..1200 {
        cpu_tick(&mut cpu);
        gpu_tick(&mut leg, &mut gpu);
    }
    // 12 cells of water over 10 open columns: 1.2 cells deep everywhere.
    let level = total / 10.0;
    for x in 1..11 {
        let (a, b) = (column_water(&cpu, x, 0), column_water(&gpu, x, 0));
        assert!((b - level).abs() <= 0.05, "column {x}: GPU {b}, level {level}");
        assert!((a - b).abs() <= 0.05, "column {x}: CPU {a}, GPU {b}");
    }
    let got: f64 = (0..12).map(|x| column_water(&gpu, x, 0)).sum();
    assert!((got - total).abs() <= 1e-6, "{got} of {total}");
    books(&gpu, "pour");
}

/// A generated world with soil, a water table and an open outlet, under rain (the slow clock
/// test's fixture).
fn generated() -> World {
    let mut w = World::new(Config {
        width: 64,
        height: 32,
        depth: 6,
        seed: 5,
        initial_aquifer_head_m: 1.0,
        rain_m_per_s: 2e-5,
        evaporation_m_per_s: 1e-6,
        ..Config::default()
    });
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w
}

#[test]
fn the_books_close_and_the_mirror_follows_cpu_writes() {
    let Some(mut leg) = device() else { return };
    let mut w = generated();
    let (width, depth) = (w.config().width as i64, w.config().depth);
    let mut dug = false;
    for t in 0..400u32 {
        gpu_tick(&mut leg, &mut w);
        books(&w, &format!("tick {t}"));
        // The CPU's writes between ticks: water poured, and once a hole dug.
        if t % 50 == 7 {
            let x = i64::from(t) % width;
            let y = w.config().height - 2;
            w.apply(Command::AddWater { x, y, z: t % depth, volume_m3: 0.6 * w.config().voxel_volume() });
        }
        if t == 200 && !dug {
            for x in 10..14 {
                for y in 1..w.config().height {
                    if w.view().material_at(x, y, 2).is_solid() {
                        set(&mut w, x, y, 2, Material::Air);
                    }
                }
            }
            dug = true;
        }
    }
    assert!(w.view().ledger.rain_in > 0.0, "fixture: it rained");
}

#[test]
fn rain_infiltration_and_the_spring_agree_with_the_cpu() {
    let Some(mut leg) = device() else { return };
    let mut cpu = generated();
    let mut gpu = cpu.clone();
    for _ in 0..300 {
        cpu_tick(&mut cpu);
        gpu_tick(&mut leg, &mut gpu);
    }
    let (a, b) = (cpu.view().ledger.clone(), gpu.view().ledger.clone());
    let near = |x: f64, y: f64, rel: f64| (x - y).abs() <= rel * x.abs().max(y.abs()).max(1e-9);
    assert!(a.rain_in > 0.0, "fixture: it rained");
    assert!(near(a.rain_in, b.rain_in, 1e-6), "rain: CPU {} m³, GPU {} m³", a.rain_in, b.rain_in);
    assert!(near(a.evaporation_out, b.evaporation_out, 0.05), "evaporation: CPU {}, GPU {}", a.evaporation_out, b.evaporation_out);
    assert!(near(cpu.pore_m3(), gpu.pore_m3(), 0.02), "pore water: CPU {}, GPU {}", cpu.pore_m3(), gpu.pore_m3());
    assert!(near(cpu.pooled_m3(), gpu.pooled_m3(), 0.05), "pooled: CPU {}, GPU {}", cpu.pooled_m3(), gpu.pooled_m3());
    books(&cpu, "cpu");
    books(&gpu, "gpu");
}

#[test]
fn water_checkpoints_preserve_each_ticks_faces_and_frozen_reads() {
    let Some(mut leg) = device() else { return };
    let mut w = World::empty(still(64, 12, 8));
    let mut last_q = Vec::new();
    for tick in 0..6 {
        w.apply(Command::AddWater { x: tick, y: 2, z: 0, volume_m3: 0.3333333333 });
        water::begin(&mut w);
        let before = w.water_digest();
        let mut reads = 0;
        let result = leg.step_with(&mut w, 3, Some(&mut |start| {
            reads += 1;
            assert_eq!(start.water_digest(), before);
        })).unwrap();
        assert_eq!(reads, 1);
        assert!(result.overlapped_read);
        assert_eq!(result.infiltration_columns, 0, "bedrock takes no water");
        assert_eq!(result.scattered_cells, result.deltas as usize);
        if leg.gpu().device.features().contains(wgpu::Features::MAPPABLE_PRIMARY_BUFFERS) {
            assert_eq!(result.discharge_readback_bytes, 0);
        }
        let q = leg.water().unwrap().read_q(leg.gpu()).unwrap();
        // Leave alternate checkpoints unread until they are replaced.
        if tick % 2 == 0 {
            let (x, z, _) = w.pipe_faces();
            for (i, pair) in q.iter().enumerate() {
                assert_eq!([x[i], z[i]], [f64::from(pair[0]), f64::from(pair[1])]);
            }
        }
        last_q = q;
        w.advance_tick();
    }
    // The last checkpoint has never been read. The world owns enough to save it after
    // a backend switch or a device failure without submitting another command.
    drop(leg);
    let back = World::load(&w.save()).unwrap();
    let (x, z, _) = back.pipe_faces();
    for (i, pair) in last_q.iter().enumerate() {
        assert_eq!([x[i], z[i]], [f64::from(pair[0]), f64::from(pair[1])]);
    }
}
