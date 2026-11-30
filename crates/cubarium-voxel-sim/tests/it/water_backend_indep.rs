//! GPU-WATER-D, the independent test pass: `world.water_backend` through the sim's own
//! schedules (the chained tick and the overlapped tick).
//!
//! The CPU halves need no device: a sim asking for the GPU whose opener fails steps the water
//! exactly as the CPU backend does. (Run them under `CUBARIUM_WATER_GPU=off` on a machine with
//! a GPU as well, so a broken opener stand-in can never reach the real device.)
//! The GPU halves run only with `CUBARIUM_WATER_GPU_TESTS=1` (labd's 5090 lane):
//! - the GPU backend really runs in both schedules (not a silent fallback), the weather once
//!   (not the GPU's and the CPU's both), the books close every tick, the CPU's writes between
//!   ticks counted once, and the stocks stay near the CPU backend's;
//! - a world the GPU does not run (coarse water, the pipes off, 17 substeps) steps on the CPU
//!   bit for bit, with the device open.
//! The kill switch's own check is `the_kill_switch_runs_the_cpu`, run with
//! `CUBARIUM_WATER_GPU=off`.

use cubarium_voxel::{Command, Config, WaterBackend, World};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{GpuRan, Sim, SimConfig, WaterBackendState};

const V: f64 = 0.25;

/// A small generated world under rain, with soil, a water table, an open outlet and
/// evaporation; no bodies, so the water is the only moving part.
fn world(backend: WaterBackend, edit: impl FnOnce(&mut Config)) -> World {
    let mut c = Config {
        width: 40,
        height: 24,
        depth: 4,
        voxel_m: V,
        seed: 17,
        initial_aquifer_head_m: 1.0,
        rain_m_per_s: 2e-5,
        evaporation_m_per_s: 1e-6,
        ..Config::default()
    };
    edit(&mut c);
    let mut w = World::new(c);
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w.set_water_backend(backend);
    w
}

/// The two schedules: the chained tick (one thread, no overlap) and the overlapped tick (the
/// water leg on its own thread beside the bio leg, the read copy lent and restored).
const SCHEDULES: [(&str, SimConfig); 2] = [
    ("chained", SimConfig { threads: 1, overlap: false, water_every: 1 }),
    ("overlapped", SimConfig { threads: 2, overlap: true, water_every: 1 }),
];

fn sim(w: World, config: SimConfig) -> Sim {
    Sim::new(w, Flora::new(FloraConfig::for_voxel_size(V)), Fauna::new(FaunaConfig::default()), config, None)
}

fn no_adapter() -> anyhow::Result<cubarium_voxel_sim::water_gpu::leg::GpuLeg> {
    anyhow::bail!("no adapter (test)")
}

/// A sim that asks for the GPU but cannot open one.
fn without_gpu(w: World, config: SimConfig) -> Sim {
    let mut s = sim(w, config);
    s.ecs().insert_resource(WaterBackendState::with_opener(no_adapter));
    s
}

/// The CPU's writes between ticks: a pour and a drink.
fn writes(s: &mut Sim, t: u32) {
    let cell = V * V * V;
    if t % 15 == 4 {
        let (w, d) = (s.world().config().width as i64, s.world().config().depth);
        let h = s.world().config().height;
        s.world_mut().apply(Command::AddWater { x: i64::from(t) % w, y: h - 2, z: t % d, volume_m3: 0.4 * cell });
    }
    if t % 15 == 11 {
        // A drink from the wettest cell of row 1 .. height, wherever it is.
        let v = s.world().view();
        let (i, _) = v.free.iter().enumerate().fold((0, 0.0), |b, (i, &f)| if f > b.1 { (i, f) } else { b });
        let (x, y, z) = s.world().config().coords(i);
        s.world_mut().apply(Command::RemoveWater { x: i64::from(x), y, z, volume_m3: 0.3 * cell });
    }
}

fn same_water(a: &World, b: &World, what: &str) {
    let (va, vb) = (a.view(), b.view());
    assert!(
        va.free.iter().zip(vb.free.iter()).all(|(x, y)| x.to_bits() == y.to_bits()),
        "{what}: the free water left the CPU backend's"
    );
    assert_eq!(va.ledger, vb.ledger, "{what}: the books left the CPU backend's");
    assert_eq!(a.pore_m3().to_bits(), b.pore_m3().to_bits(), "{what}: the pore water left the CPU backend's");
}

fn books(w: &World, what: &str) {
    let v = w.view();
    let r = v.total_residual();
    assert!(r.abs() <= 1e-9 * v.total_water_m3().max(1.0), "{what}: residual {r} m³ of {} m³", v.total_water_m3());
}

// ------------------------------------------------------------------ no device (CPU only)

/// With no GPU to open, `water_backend = "gpu"` is the CPU backend to the bit, in both
/// schedules, with CPU writes between ticks.
#[test]
fn without_a_device_the_gpu_backend_is_the_cpu_in_both_schedules() {
    for (name, config) in SCHEDULES {
        let mut cpu = sim(world(WaterBackend::Cpu, |_| {}), config);
        let mut gpu = without_gpu(world(WaterBackend::Gpu, |_| {}), config);
        for t in 0..45 {
            writes(&mut cpu, t);
            writes(&mut gpu, t);
            cpu.step();
            gpu.step();
            assert_eq!(gpu.water_backend().ran, GpuRan::No, "{name} tick {t}: nothing ran on a GPU");
            same_water(cpu.world(), gpu.world(), &format!("{name} tick {t}"));
        }
        assert!(gpu.water_backend().is_off(), "{name}: the failed opener turned the GPU off");
        assert!(cpu.world().view().ledger.rain_in > 0.0, "fixture: it rained");
    }
}

/// The worlds the GPU does not run, each named, and the edges of each limit: 16 substeps
/// run, 17 do not; coarse water and the pipes off do not.
#[test]
fn the_gpu_names_what_it_does_not_run_at_the_limits() {
    use cubarium_voxel::water::gpu::{MAX_SUBSTEPS, unsupported};
    let base = world(WaterBackend::Gpu, |_| {});
    assert_eq!(unsupported(&base), None, "a plain world runs");
    let at = world(WaterBackend::Gpu, |c| c.water_substeps = 16);
    assert_eq!(unsupported(&at), None, "16 substeps run");
    let past = world(WaterBackend::Gpu, |c| c.water_substeps = 17);
    assert!(unsupported(&past).is_some(), "17 substeps do not");
    assert_eq!(MAX_SUBSTEPS, 16, "the scoping note's limit");
    let off = world(WaterBackend::Gpu, |c| c.pipes.enabled = false);
    assert!(unsupported(&off).is_some(), "the pipes off do not");
    let mut coarse = world(WaterBackend::Gpu, |_| {});
    coarse.set_water_every(2);
    assert!(unsupported(&coarse).is_some(), "coarse water does not");
}

/// The knob saves by name, always (GPU-WATER-DEFAULT): since the GPU became the default a
/// save names its backend either way, so a save without the key is one from before the flip.
#[test]
fn the_backend_key_is_always_written() {
    let contains = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).any(|w| w == needle);
    let mut w = world(WaterBackend::Gpu, |_| {});
    let named = w.save();
    assert!(contains(&named, b"water_backend") && contains(&named, b"gpu"), "a gpu world's save names its backend");
    w.set_water_backend(WaterBackend::Cpu);
    let cpu = w.save();
    assert!(contains(&cpu, b"water_backend") && contains(&cpu, b"cpu"), "a cpu world's save names its backend");
    // Loaded, each is what was saved.
    assert_eq!(World::load(&named).expect("loads").config().water_backend, WaterBackend::Gpu);
    assert_eq!(World::load(&cpu).expect("loads").config().water_backend, WaterBackend::Cpu);
}

// ------------------------------------------------------------------ on a device

fn gpu_tests() -> bool {
    let on = std::env::var("CUBARIUM_WATER_GPU_TESTS").ok().as_deref() == Some("1");
    if !on {
        eprintln!("GPU half skipped: set CUBARIUM_WATER_GPU_TESTS=1 on a GPU host");
    }
    on
}

/// The GPU backend runs every tick in both schedules (no silent fallback), the weather once,
/// and the books close with the CPU's writes in between; the stocks stay near the CPU's.
#[test]
fn the_gpu_backend_runs_in_both_schedules_with_one_weather() {
    if !gpu_tests() {
        return;
    }
    const TICKS: u32 = 300;
    for (name, config) in SCHEDULES {
        let mut cpu = sim(world(WaterBackend::Cpu, |_| {}), config);
        let mut gpu = sim(world(WaterBackend::Gpu, |_| {}), config);
        for t in 0..TICKS {
            writes(&mut cpu, t);
            writes(&mut gpu, t);
            cpu.step();
            gpu.step();
            assert_eq!(gpu.water_backend().ran, GpuRan::Yes, "{name} tick {t}: the GPU did not step the water");
            assert!(!gpu.ecs().contains_resource::<cubarium_voxel_sim::LaggedWorld>());
            assert_eq!(gpu.water_backend().last.as_ref().unwrap().overlapped_read, config.overlap);
            books(gpu.world(), &format!("{name} tick {t}"));
        }
        let last = gpu.water_backend().last.as_ref().expect("a GPU tick's numbers");
        assert_eq!(last.short, 0, "{name}: units a take or commit could not find");
        let (a, b) = (cpu.world().view().ledger.clone(), gpu.world().view().ledger.clone());
        let near = |x: f64, y: f64, rel: f64| (x - y).abs() <= rel * x.abs().max(y.abs()).max(1e-12);
        assert!(a.rain_in > 0.0, "fixture: it rained");
        // The open budget's rain is a fixed volume a sky cell a tick on both backends: the
        // weather run twice would double it, the weather skipped would zero it.
        assert!(near(a.rain_in, b.rain_in, 1e-3), "{name}: rain CPU {} m³, GPU {} m³", a.rain_in, b.rain_in);
        assert!(near(a.evaporation_out, b.evaporation_out, 0.05), "{name}: evaporation CPU {}, GPU {}", a.evaporation_out, b.evaporation_out);
        assert!(near(a.user_in, b.user_in, 0.05), "{name}: the CPU's writes CPU {}, GPU {}", a.user_in, b.user_in);
        let (fa, fb) = (cpu.world().view().free.iter().sum::<f64>(), gpu.world().view().free.iter().sum::<f64>());
        assert!(near(fa, fb, 0.05), "{name}: free water CPU {fa} cells, GPU {fb} cells");
        assert!(near(cpu.world().pore_m3(), gpu.world().pore_m3(), 0.02), "{name}: pore CPU {}, GPU {}", cpu.world().pore_m3(), gpu.world().pore_m3());
    }
}

/// With the device open, the worlds the GPU does not run step on the CPU to the bit.
#[test]
fn unsupported_worlds_step_on_the_cpu_to_the_bit_with_a_device() {
    if !gpu_tests() {
        return;
    }
    let cases: [(&str, fn(&mut Config), u32); 3] = [
        ("17 substeps", |c| c.water_substeps = 17, 1),
        ("pipes off", |c| c.pipes.enabled = false, 1),
        ("coarse water", |_| {}, 2),
    ];
    for (what, edit, every) in cases {
        let (name, mut config) = SCHEDULES[0];
        config.water_every = every;
        let mut cpu = sim(world(WaterBackend::Cpu, edit), config);
        let mut gpu = sim(world(WaterBackend::Gpu, edit), config);
        for t in 0..40 {
            writes(&mut cpu, t);
            writes(&mut gpu, t);
            cpu.step();
            gpu.step();
            assert_eq!(gpu.water_backend().ran, GpuRan::No, "{what}, {name} tick {t}: the GPU stepped a world it does not run");
            same_water(cpu.world(), gpu.world(), &format!("{what}, tick {t}"));
        }
    }
}

/// Run with `CUBARIUM_WATER_GPU=off` on a host with a device: the sim's own opener opens
/// nothing and the GPU backend is the CPU's to the bit.
#[test]
fn the_kill_switch_runs_the_cpu() {
    if std::env::var("CUBARIUM_WATER_GPU").ok().as_deref() != Some("off") {
        eprintln!("skipped: run with CUBARIUM_WATER_GPU=off");
        return;
    }
    let (name, config) = SCHEDULES[1];
    let mut cpu = sim(world(WaterBackend::Cpu, |_| {}), config);
    let mut gpu = sim(world(WaterBackend::Gpu, |_| {}), config);
    for t in 0..30 {
        cpu.step();
        gpu.step();
        assert_eq!(gpu.water_backend().ran, GpuRan::No, "{name} tick {t}");
        same_water(cpu.world(), gpu.world(), &format!("{name} tick {t}"));
    }
    assert!(gpu.water_backend().is_off() && gpu.water_backend().device().is_none());
}
