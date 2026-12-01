//! GPU-WATER-D: `world.water_backend = "gpu"` where no GPU can be opened steps the water on the
//! CPU, exactly as `"cpu"` does, and says so once. No device is needed: the opener fails.

use cubarium_voxel::{Command, Config, WaterBackend, World, water};

use crate::{GpuRan, WaterBackendState, run_water_leg};

fn world(backend: WaterBackend) -> World {
    let mut w = World::new(Config {
        width: 32,
        height: 24,
        depth: 4,
        seed: 7,
        initial_aquifer_head_m: 1.0,
        rain_m_per_s: 2e-5,
        evaporation_m_per_s: 1e-6,
        ..Config::default()
    });
    if !w.outlet_open() {
        w.apply(Command::SetOutlet { open: true });
    }
    w.set_water_backend(backend);
    w
}

fn tick(w: &mut World, state: &mut WaterBackendState) {
    water::begin(w);
    run_water_leg(w, 1, state);
    w.advance_tick();
}

#[cfg(feature = "gpu-water")]
fn no_adapter() -> anyhow::Result<cubarium_water_gpu::leg::GpuLeg> {
    anyhow::bail!("no adapter (test)")
}

#[test]
fn without_a_gpu_the_gpu_backend_steps_as_the_cpu_does() {
    let mut cpu = world(WaterBackend::Cpu);
    let mut gpu = world(WaterBackend::Gpu);
    let mut on_cpu = WaterBackendState::default();
    #[cfg(feature = "gpu-water")]
    let mut on_gpu = WaterBackendState::with_opener(no_adapter);
    #[cfg(not(feature = "gpu-water"))]
    let mut on_gpu = WaterBackendState::default();
    for t in 0..60 {
        tick(&mut cpu, &mut on_cpu);
        tick(&mut gpu, &mut on_gpu);
        assert_eq!(on_gpu.ran, GpuRan::No, "tick {t}: nothing ran on a GPU");
        assert_eq!(cpu.view().free, gpu.view().free, "tick {t}: the free water left the CPU backend's");
    }
    #[cfg(feature = "gpu-water")]
    assert!(on_gpu.is_off(), "the failed opener turned the GPU off");
    // The backend is a numerics switch: set back, the two worlds save the same.
    cpu.set_water_backend(WaterBackend::Cpu);
    gpu.set_water_backend(WaterBackend::Cpu);
    assert!(cpu.save() == gpu.save(), "the worlds' saves differ");
}

#[test]
fn the_backend_saves_by_name_and_gpu_is_the_default() {
    assert_eq!(Config::default().water_backend, WaterBackend::Gpu, "GPU-WATER-DEFAULT");
    let mut w = world(WaterBackend::Gpu);
    let back = World::load(&w.save()).expect("loads");
    assert_eq!(back.config().water_backend, WaterBackend::Gpu);
    w.set_water_backend(WaterBackend::Cpu);
    let back = World::load(&w.save()).expect("loads");
    assert_eq!(back.config().water_backend, WaterBackend::Cpu);
}
