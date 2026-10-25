//! SKY-PLANES: the GPU's sky bake against the CPU's whole bake ([`sky_plane`]), byte for
//! byte, on tiny terrains: roofs, a cave, a pillar at the top row, terrain against both `z`
//! edges and across the ring's seam, a width that is no multiple of four (the plane's last
//! word holds fewer than four cells), an empty world and a full one.
#![forbid(unsafe_code)]

use super::*;
use Material::{Air, Bedrock, Rock, Soil};

fn cfg(width: u32, height: u32, depth: u32) -> Config {
    Config { width, height, depth, ..Config::default() }
}

/// Ground of varying depth, a roof, a cave under it, a pillar, walls at both `z` edges and a
/// ledge across the ring's seam (`x` from `width − 3` round to 2).
fn rough(c: &Config) -> Vec<Material> {
    let mut m = vec![Air; c.cells()];
    let (w, h, d) = (c.width, c.height, c.depth);
    for z in 0..d {
        for x in 0..w {
            let g = 1 + (x * 5 + z * 3) % 4;
            for y in 0..g {
                m[c.index(x.into(), y, z)] = if y == 0 { Bedrock } else { Soil };
            }
        }
    }
    for x in w / 4..w / 2 {
        for z in 1..d - 1 {
            m[c.index(x.into(), h / 2, z)] = Rock;
        }
        for z in 2..d - 2 {
            for y in 1..3 {
                m[c.index(x.into(), y, z)] = Air;
            }
        }
    }
    for y in 0..h {
        m[c.index(i64::from(w) - 5, y, d / 2)] = Rock;
    }
    for x in 0..w {
        m[c.index(x.into(), h / 3, 0)] = Rock;
        m[c.index(x.into(), h / 4, d - 1)] = Rock;
    }
    for x in -3..3i64 {
        for z in 0..d / 2 {
            m[c.index(x, h / 3 + 1, z)] = Rock;
        }
    }
    m
}

fn gpu_bake(c: &Config, m: &[Material]) -> Vec<u8> {
    let gpu = super::super::voxel::warm::shared_gpu().expect("a GPU");
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(&gpu).expect("the sky bake's pipeline");
    let mut out = vec![7u8; m.len()];
    let whole = gpu_plane(&gpu, &baker, c, &solid_bits(m), &mut out, &AtomicBool::new(false)).expect("a GPU bake");
    assert!(whole, "nothing cancelled it");
    out
}

fn cpu_bake(c: &Config, m: &[Material]) -> Vec<u8> {
    let mut out = vec![9u8; m.len()];
    sky_plane(c, m, 2, &mut out);
    out
}

fn assert_same(c: &Config, gpu: &[u8], cpu: &[u8], what: &str) {
    let (w, h) = (c.width as usize, c.height as usize);
    let off: Vec<_> = (0..cpu.len()).filter(|&i| gpu[i] != cpu[i]).collect();
    if let Some(&i) = off.first() {
        panic!(
            "{what}: {} bytes differ; first at ({}, {}, {}): gpu {} cpu {}",
            off.len(),
            i % w,
            (i / w) % h,
            i / (w * h),
            gpu[i],
            cpu[i]
        );
    }
}

#[test]
fn the_gpu_sky_plane_is_the_cpu_plane_byte_for_byte() {
    for (w, h, d) in [(48, 24, 12), (37, 19, 9), (64, 40, 17)] {
        let c = cfg(w, h, d);
        let m = rough(&c);
        let cpu = cpu_bake(&c, &m);
        // Not vacuous: the fixture has open sky, full shade and the shades between.
        assert!(cpu.contains(&255) && cpu.iter().any(|&b| b > 0 && b < 255), "{w}x{h}x{d}: a plane with partial sky");
        assert_same(&c, &gpu_bake(&c, &m), &cpu, &format!("{w}x{h}x{d}"));
    }
}

/// WRAP-RENDER: on a torus the GPU's rays wrap round the depth as the CPU's do
/// (`ray_escapes_torus`), byte for byte, the walls at both `z` edges now facing each other
/// across the seam; and the torus plane is not the ring's (the seam shades it).
#[test]
fn the_gpu_sky_plane_of_a_torus_is_the_cpu_plane_byte_for_byte() {
    for (w, h, d) in [(48, 24, 12), (37, 19, 9)] {
        let c = Config { topology: cubarium_voxel::config::Topology::Torus, ..cfg(w, h, d) };
        let m = rough(&c);
        let cpu = cpu_bake(&c, &m);
        assert!(cpu.contains(&255) && cpu.iter().any(|&b| b > 0 && b < 255), "{w}x{h}x{d}: a plane with partial sky");
        assert_ne!(cpu, cpu_bake(&cfg(w, h, d), &m), "{w}x{h}x{d}: the torus's plane is the ring's");
        assert_same(&c, &gpu_bake(&c, &m), &cpu, &format!("torus {w}x{h}x{d}"));
    }
}

#[test]
fn the_gpu_sky_plane_of_an_empty_and_a_full_world_is_the_cpus() {
    let c = cfg(20, 10, 6);
    let empty = vec![Air; c.cells()];
    let full = vec![Rock; c.cells()];
    let (e, f) = (gpu_bake(&c, &empty), gpu_bake(&c, &full));
    assert_same(&c, &e, &cpu_bake(&c, &empty), "empty");
    assert_same(&c, &f, &cpu_bake(&c, &full), "full");
    assert!(e.iter().all(|&b| b == 255) && f.iter().all(|&b| b == 0));
}

#[test]
fn a_cancelled_gpu_bake_writes_nothing() {
    let c = cfg(32, 16, 8);
    let m = rough(&c);
    let gpu = super::super::voxel::warm::shared_gpu().expect("a GPU");
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(&gpu).expect("the pipeline");
    let mut out = vec![7u8; m.len()];
    let whole = gpu_plane(&gpu, &baker, &c, &solid_bits(&m), &mut out, &AtomicBool::new(true)).expect("no error");
    assert!(!whole);
    assert!(out.iter().all(|&b| b == 7));
}

#[test]
fn a_gpu_sky_worker_hands_out_the_cpu_plane() {
    let c = cfg(40, 20, 10);
    let m = rough(&c);
    let gpu = super::super::voxel::warm::shared_gpu().expect("a GPU");
    let mut worker = SkyWorker::with(2, false, Some(gpu));
    worker.submit(1, &c, &m);
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    let plane = loop {
        if let Some((id, plane)) = worker.poll() {
            assert_eq!(id, 1);
            break plane;
        }
        assert!(std::time::Instant::now() < deadline, "the plane never came");
        worker.wait(Duration::from_millis(20));
    };
    assert_same(&c, &plane, &cpu_bake(&c, &m), "worker");
}

/// SKY-BAKE-BOUND: the GPU bake in dispatches of at most `cell_steps` loop steps.
fn gpu_bake_bounded(c: &Config, m: &[Material], cell_steps: u64) -> Vec<u8> {
    let gpu = super::super::voxel::warm::shared_gpu().expect("a GPU");
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(&gpu).expect("the sky bake's pipeline").with_cell_steps(cell_steps);
    let mut out = vec![7u8; m.len()];
    let whole = gpu_plane(&gpu, &baker, c, &solid_bits(m), &mut out, &AtomicBool::new(false)).expect("a GPU bake");
    assert!(whole, "nothing cancelled it");
    out
}

/// **SKY-BAKE-BOUND: however small the dispatches, the plane is the CPU's.** A word a dispatch
/// (budget 1), dispatches that end mid-row and mid-slab, and one dispatch for the whole plane, on a
/// width that is no multiple of four. Rejects a planner that skips or repeats a word, a stale
/// params record, and a read-back before the last dispatch.
#[test]
#[ignore = "GPU: held since the 10-21 fault; run by name when Wrysk allows GPU jobs"]
fn a_bake_in_small_dispatches_is_the_cpu_plane() {
    let c = cfg(23, 13, 11);
    let m = rough(&c);
    let cpu = cpu_bake(&c, &m);
    for cell_steps in [1, 997, 40_000, u64::MAX] {
        assert_same(&c, &gpu_bake_bounded(&c, &m, cell_steps), &cpu, &format!("cell_steps {cell_steps}"));
    }
}

/// **SKY-BAKE-BOUND: a tall world's long fan, bounded, is the CPU's plane.** 96 rows (a fan of
/// thousands of steps a cell), cut at the default budget and at one that splits every slab.
#[test]
#[ignore = "GPU: held since the 10-21 fault; run by name when Wrysk allows GPU jobs"]
fn a_long_fan_bounded_bake_is_the_cpu_plane() {
    let c = cfg(30, 96, 14);
    let m = rough(&c);
    let cpu = cpu_bake(&c, &m);
    for cell_steps in [cubarium_gpu::wgpu_backend::sky_bake::CELL_STEPS_DEFAULT, 250_000] {
        assert_same(&c, &gpu_bake_bounded(&c, &m, cell_steps), &cpu, &format!("cell_steps {cell_steps}"));
    }
}

/// **SKY-BAKE-BOUND: a faulted device gets no bake and no wait, and its worker hands out the
/// CPU's planes.** A device of the test's own is marked faulted (as a timed-out wait marks it):
/// `gpu_plane` fails and leaves the output, `Gpu::wait` fails without polling, and a worker on it
/// hands out the CPU plane for two jobs. Rejects a bake or wait that goes on submitting to it.
#[test]
#[ignore = "GPU: held since the 10-21 fault; run by name when Wrysk allows GPU jobs"]
fn a_faulted_device_gets_no_more_sky_bakes() {
    let gpu = Arc::new(cubarium_gpu::Gpu::open_with_cache_dir(None).expect("a GPU"));
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(&gpu).expect("the pipeline");
    gpu.fault("a test's fault");
    assert!(gpu.check_alive().is_err(), "a faulted device is alive");
    assert!(gpu.wait(None, Duration::from_secs(1)).is_err(), "a wait on a faulted device succeeded");
    let c = cfg(19, 11, 7);
    let m = rough(&c);
    let mut out = vec![0x5Au8; m.len()];
    assert!(gpu_plane(&gpu, &baker, &c, &solid_bits(&m), &mut out, &AtomicBool::new(false)).is_err(), "a bake on a faulted device");
    assert!(out.iter().all(|&b| b == 0x5A), "a failed bake wrote the output");
    let mut worker = SkyWorker::with(2, false, Some(gpu));
    for (id, c) in [(1, cfg(19, 11, 7)), (2, cfg(21, 9, 5))] {
        let m = rough(&c);
        worker.submit(id, &c, &m);
        let deadline = std::time::Instant::now() + Duration::from_secs(60);
        let plane = loop {
            if let Some((got, plane)) = worker.poll() {
                assert_eq!(got, id);
                break plane;
            }
            assert!(std::time::Instant::now() < deadline, "the plane never came");
            worker.wait(Duration::from_millis(20));
        };
        assert_same(&c, &plane, &cpu_bake(&c, &m), &format!("job {id}"));
    }
}
