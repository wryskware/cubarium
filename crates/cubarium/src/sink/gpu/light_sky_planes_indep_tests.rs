//! SKY-PLANES-TESTS: independent checks of the GPU sky bake ([`gpu_plane`], [`FanSteps::of`],
//! `cubarium_gpu::wgpu_backend::sky_bake`) and its worker fallbacks.
//!
//! Contract (the brief's intent, not the code): on any shape [`FanSteps::of`] accepts, the GPU
//! plane is the CPU bake's plane byte for byte; any GPU error bakes on the CPU instead;
//! `CUBARIUM_SKY_BAKE=cpu` keeps whole bakes on the CPU; local re-bakes stay on the CPU.
//!
//! Oracles: the CPU bake ([`sky_plane`], `VoxelView::sky_visibility` per cell) on seeded rough
//! worlds; and, independently of both bakes, a byte worked by hand: a cell at the bottom of a
//! sealed one-cell shaft sees only the zenith ray, `round(255 · 1 / (1 + 8 sin 60° + 8 sin 30°))`
//! = `round(21.38)` = 21. Which bake ran is only visible in the worker's timing log, so the
//! environment switch and the local re-bake are checked through a child process's log. GPU
//! tests skip without an adapter; every world is at most 64 x 32 x 64.
#![forbid(unsafe_code)]

use super::*;
use Material::{Air, Rock, Soil};

fn cfg(width: u32, height: u32, depth: u32) -> Config {
    Config { width, height, depth, ..Config::default() }
}

fn gpu() -> Option<Arc<cubarium_gpu::Gpu>> {
    match super::super::voxel::warm::shared_gpu() {
        Ok(g) => Some(g),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e:#})");
            None
        }
    }
}

/// xorshift64.
struct Rng(u64);
impl Rng {
    fn below(&mut self, n: u32) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        (x % u64::from(n.max(1))) as u32
    }
}

/// A seeded rough world: ground of random height, floating slabs with air under them
/// (overhangs), one slab across the ring's seam, solids on the top row, walls on both `z`
/// edges, caves dug into the ground.
fn rough(c: &Config, seed: u64) -> Vec<Material> {
    let (w, h, d) = (c.width, c.height, c.depth);
    let mut rng = Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1);
    let mut m = vec![Air; c.cells()];
    let put = |m: &mut Vec<Material>, x: i64, y: u32, z: u32, v| {
        if y < h && z < d {
            m[c.index(x, y, z)] = v;
        }
    };
    for z in 0..d {
        for x in 0..w {
            for y in 0..rng.below(h / 2 + 1) {
                put(&mut m, x.into(), y, z, Soil);
            }
        }
    }
    let slabs = 2 + (w * d) / 40;
    for _ in 0..slabs {
        let (x0, z0, y) = (rng.below(w), rng.below(d), h / 3 + rng.below(h - h / 3));
        let (sx, sz) = (1 + rng.below(6), 1 + rng.below(4));
        for x in x0..x0 + sx {
            for z in z0..(z0 + sz).min(d) {
                put(&mut m, i64::from(x), y, z, Rock);
            }
        }
    }
    // Across the seam: x from w - 2 round to 1.
    for x in -2..2i64 {
        for z in 0..d.div_ceil(2) {
            put(&mut m, x, (h * 2 / 3).max(1), z, Rock);
        }
    }
    // The top row, sparsely; the z edges, partly.
    for x in 0..w {
        if rng.below(3) == 0 {
            put(&mut m, x.into(), h - 1, rng.below(d), Rock);
        }
        for y in 0..rng.below(h) {
            put(&mut m, x.into(), y, 0, Rock);
        }
        for y in 0..rng.below(h) {
            put(&mut m, x.into(), y, d - 1, Rock);
        }
    }
    // Caves: air dug under the ground.
    for _ in 0..(w * d) / 30 {
        let (x, z, y) = (rng.below(w), rng.below(d), rng.below(h / 2 + 1));
        put(&mut m, x.into(), y, z, Air);
    }
    m
}

fn gpu_bake(gpu: &cubarium_gpu::Gpu, c: &Config, m: &[Material]) -> Vec<u8> {
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(gpu).expect("the sky bake's pipeline");
    let mut out = vec![0x5Au8; m.len()];
    assert!(gpu_plane(gpu, &baker, c, &solid_bits(m), &mut out, &AtomicBool::new(false)).expect("a GPU bake"), "not cancelled");
    out
}

fn cpu_bake(c: &Config, m: &[Material]) -> Vec<u8> {
    let mut out = vec![0xA5u8; m.len()];
    sky_plane(c, m, 2, &mut out);
    out
}

fn first_difference(c: &Config, a: &[u8], b: &[u8]) -> Option<String> {
    let off: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
    let &i = off.first()?;
    let (w, h) = (c.width as usize, c.height as usize);
    Some(format!("{} bytes differ, first at ({}, {}, {}): {} vs {}", off.len(), i % w, i / w % h, i / (w * h), a[i], b[i]))
}

/// **The GPU's plane is the CPU's byte for byte on seeded rough worlds of awkward shapes.**
/// Shapes: 13 x 11 x 7 (1001 cells: the last word holds one cell), 1 x 6 x 3 (a ring one cell
/// round: every x step wraps onto itself), 5 x 3 x 2 (the top row is the second row up),
/// 61 x 27 x 41 (67,527 cells: two dispatch chunks, the second partial, the last word three
/// cells), 64 x 32 x 64 (exactly two chunks). Each world has overhangs, a slab across the seam,
/// solids on the top row and walls on both z edges; two seeds each. Not vacuous: the larger
/// worlds' planes hold 0, 255 and many shades between (many escape masks, so a table rounded
/// differently from the CPU's moves bytes). Rejects a wrong seam wrap, a wrong top-row early
/// out, z edges taken as walls, a chunk's tail dropped or written to the wrong word, and a
/// table that rounds or sums differently from the CPU.
#[test]
fn the_gpu_plane_is_the_cpu_plane_on_rough_worlds_of_awkward_shapes() {
    let Some(gpu) = gpu() else { return };
    for (w, h, d) in [(13, 11, 7), (1, 6, 3), (5, 3, 2), (61, 27, 41), (64, 32, 64)] {
        let c = cfg(w, h, d);
        assert!(FanSteps::of(&c).is_some(), "{w}x{h}x{d}: the fan has whole-cell steps here");
        for seed in [1u64, 2] {
            let m = rough(&c, seed);
            let cpu = cpu_bake(&c, &m);
            if w * h * d > 1000 {
                let shades = (1..255u8).filter(|v| cpu.contains(v)).count();
                assert!(cpu.contains(&0) && cpu.contains(&255) && shades >= 12, "{w}x{h}x{d} seed {seed}: only {shades} shades: a weak fixture");
            }
            if let Some(diff) = first_difference(&c, &gpu_bake(&gpu, &c, &m), &cpu) {
                panic!("{w}x{h}x{d} seed {seed}: the GPU plane is not the CPU's: {diff}");
            }
        }
    }
}

/// A 9 x 12 x 9 block solid up to row 10 (row 11 open sky), a one-cell shaft dug down the
/// middle (x 4, z 4, rows 1..=10).
fn shaft() -> (Config, Vec<Material>) {
    let c = cfg(9, 12, 9);
    let mut m = vec![Air; c.cells()];
    for z in 0..9 {
        for x in 0..9i64 {
            for y in 0..=10 {
                m[c.index(x, y, z)] = Rock;
            }
        }
    }
    for y in 1..=10 {
        m[c.index(4, y, 4)] = Air;
    }
    (c, m)
}

/// **A cell low in a sealed one-cell shaft sees only the zenith: byte 21 on both bakes; solid
/// cells 0; the open row above the highest solid 255.** Worked by hand: from the foot of shaft
/// cell (4, y, 4), y 1..=8, every slanted ray leaves the shaft's column within one cell of
/// climbing (its sideways step reaches the next column by t = 1.5, still below row 11) and meets
/// rock; the zenith climbs the shaft out of the top. Open weight 1 of the fan's
/// 1 + 8 · 0.866 + 8 · 0.5 = 11.928: 255 / 11.928 = 21.38, rounded 21. Rejects a bake (either)
/// that lets a slanted ray through a wall or blocks the zenith, and a solid cell given light.
#[test]
fn a_cell_low_in_a_sealed_shaft_sees_only_the_zenith_on_both_bakes() {
    let (c, m) = shaft();
    let cpu = cpu_bake(&c, &m);
    for y in 1..=8 {
        assert_eq!(cpu[at_plane(&c, 4, y, 4)], 21, "the CPU bake at shaft row {y}");
    }
    assert_eq!(cpu[at_plane(&c, 4, 11, 4)], 255, "open sky above the highest solid");
    assert_eq!(cpu[at_plane(&c, 3, 5, 4)], 0, "a solid cell");
    let Some(gpu) = gpu() else { return };
    if let Some(diff) = first_difference(&c, &gpu_bake(&gpu, &c, &m), &cpu) {
        panic!("the shaft's GPU plane is not the CPU's: {diff}");
    }
}

fn at_plane(c: &Config, x: u32, y: u32, z: u32) -> usize {
    ((z * c.height + y) * c.width + x) as usize
}

/// **A cancel set before a two-chunk bake writes nothing.** 61 x 27 x 41 (two chunks): the bake
/// reports cancelled and the output keeps its sentinel. Rejects a bake that ignores the cancel or
/// hands out a partly written plane.
#[test]
fn a_cancelled_two_chunk_gpu_bake_writes_nothing() {
    let Some(gpu) = gpu() else { return };
    let c = cfg(61, 27, 41);
    let m = rough(&c, 3);
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(&gpu).expect("the pipeline");
    let mut out = vec![0x77u8; m.len()];
    let whole = gpu_plane(&gpu, &baker, &c, &solid_bits(&m), &mut out, &AtomicBool::new(true)).expect("no error");
    assert!(!whole, "a cancelled bake reported whole");
    assert!(out.iter().all(|&b| b == 0x77), "a cancelled bake wrote the plane");
}

/// The worker's plane for `id`, within a minute.
fn plane_of(worker: &mut SkyWorker, id: u64, what: &str) -> Vec<u8> {
    let deadline = std::time::Instant::now() + Duration::from_secs(60);
    loop {
        if let Some((got, plane)) = worker.poll() {
            assert_eq!(got, id, "{what}: the plane of another job");
            return plane;
        }
        assert!(std::time::Instant::now() < deadline, "{what}: no plane within a minute");
        worker.wait(Duration::from_millis(50));
    }
}

/// **A device that is lost fails the GPU bake without touching the output, and a worker on it
/// hands out the CPU's plane.** A device of the test's own (not the shared one) is destroyed:
/// `gpu_plane` with a pipeline built before the loss must return an error or a cancel, never a
/// whole plane, and leave the sentinel; a worker given the lost device (its pipeline built after
/// the loss) hands out exactly the CPU bake for each of two jobs, the second a fresh world of
/// another shape (no local re-bake). Shapes no other test bakes, so no kept plane answers for
/// the bake. Rejects a failed bake handed out as a plane (zeros or garbage), a worker that stops
/// or panics on a GPU error, and one that gives up on the plane.
#[test]
fn a_lost_device_falls_back_to_the_cpu_plane() {
    let gpu = match cubarium_gpu::Gpu::open_with_cache_dir(None) {
        Ok(g) => Arc::new(g),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e:#})");
            return;
        }
    };
    let baker = cubarium_gpu::wgpu_backend::sky_bake::GpuSkyBake::new(&gpu).expect("the pipeline before the loss");
    gpu.device.destroy();
    let c = cfg(23, 13, 11);
    let m = rough(&c, 5);
    let mut out = vec![0x3Cu8; m.len()];
    let r = gpu_plane(&gpu, &baker, &c, &solid_bits(&m), &mut out, &AtomicBool::new(false));
    assert!(!matches!(r, Ok(true)), "a bake on a lost device reported a whole plane");
    assert!(out.iter().all(|&b| b == 0x3C), "a failed GPU bake wrote the output");

    let mut worker = SkyWorker::with(2, false, Some(gpu.clone()));
    worker.submit(1, &c, &m);
    let plane = plane_of(&mut worker, 1, "the first job");
    if let Some(diff) = first_difference(&c, &plane, &cpu_bake(&c, &m)) {
        panic!("the worker on a lost device: {diff}");
    }
    let c2 = cfg(17, 9, 13);
    let m2 = rough(&c2, 6);
    worker.submit(2, &c2, &m2);
    let plane = plane_of(&mut worker, 2, "the second job");
    if let Some(diff) = first_difference(&c2, &plane, &cpu_bake(&c2, &m2)) {
        panic!("the worker on a lost device, second job: {diff}");
    }
}

const CHILD: &str = "CUBARIUM_SKY_PLANES_TESTS_CHILD";

/// Not a test of its own: the child process of
/// [`the_cpu_switch_and_local_re_bakes_keep_whole_and_local_bakes_off_the_gpu`]. Bakes a world
/// whole on a GPU worker, then the same world with one cell dug, and checks both planes against
/// the CPU bake; the worker's timing log (stderr) says how each was baked.
#[test]
#[ignore = "run only as the child of the_cpu_switch_and_local_re_bakes_keep_whole_and_local_bakes_off_the_gpu"]
fn sky_bake_log_child() {
    if std::env::var_os(CHILD).is_none() {
        return;
    }
    let Some(gpu) = gpu() else {
        println!("child: no GPU");
        return;
    };
    let c = cfg(29, 14, 9);
    let mut m = rough(&c, 7);
    let mut worker = SkyWorker::with(2, false, Some(gpu));
    worker.submit(1, &c, &m);
    let plane = plane_of(&mut worker, 1, "the whole bake");
    assert!(first_difference(&c, &plane, &cpu_bake(&c, &m)).is_none(), "child: the whole bake is not the CPU's");
    // Dig the highest solid cell of column (10, 4): a local edit.
    let y = (0..c.height).rev().find(|&y| m[c.index(10, y, 4)].is_solid()).expect("a solid in the column");
    m[c.index(10, y, 4)] = Air;
    worker.submit(2, &c, &m);
    let plane = plane_of(&mut worker, 2, "the local re-bake");
    assert!(first_difference(&c, &plane, &cpu_bake(&c, &m)).is_none(), "child: the re-bake is not the CPU's");
    println!("child: done");
}

/// The child's `sky plane` log lines, or `None` where it had no GPU.
fn child_log(cpu_switch: bool) -> Option<Vec<String>> {
    let exe = std::env::current_exe().expect("the test binary");
    let name = module_path!().split_once("::").map_or(module_path!(), |(_, rest)| rest).to_owned() + "::sky_bake_log_child";
    let mut cmd = std::process::Command::new(exe);
    cmd.args([name.as_str(), "--exact", "--ignored", "--nocapture", "--test-threads", "1"])
        .env(CHILD, "1")
        .env("CUBARIUM_RENDER_TIMING", "1")
        .env_remove("CUBARIUM_SKY_BAKE");
    if cpu_switch {
        cmd.env("CUBARIUM_SKY_BAKE", "cpu");
    }
    let out = cmd.output().expect("running the child");
    let (stdout, stderr) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
    assert!(out.status.success(), "the child failed:\n{stdout}\n{stderr}");
    if stdout.contains("child: no GPU") {
        eprintln!("skipped: no GPU device");
        return None;
    }
    assert!(stdout.contains("child: done"), "the child did not run (filter {name}):\n{stdout}\n{stderr}");
    Some(stderr.lines().filter(|l| l.contains("sky plane 29x14x9")).map(str::to_owned).collect())
}

/// **Whole bakes go to the GPU unless `CUBARIUM_SKY_BAKE=cpu`; a local re-bake stays on the CPU
/// either way; every plane is the CPU's.** A child process bakes one world whole and then again
/// with one cell dug, on a GPU worker, with the worker's timing log on. Without the switch the
/// log says the whole bake ran on the GPU and the second was re-baked locally; with
/// `CUBARIUM_SKY_BAKE=cpu`, the whole bake is plainly "baked" and nothing ran on the GPU. (The
/// log is the only place the bake's route shows: both routes give the same bytes.) Rejects a
/// switch that is ignored, and an edit re-baked whole on the GPU instead of locally.
#[test]
fn the_cpu_switch_and_local_re_bakes_keep_whole_and_local_bakes_off_the_gpu() {
    let Some(gpu_log) = child_log(false) else { return };
    assert_eq!(gpu_log.len(), 2, "two planes logged: {gpu_log:#?}");
    assert!(gpu_log[0].contains("baked on the GPU"), "the whole bake without the switch: {}", gpu_log[0]);
    assert!(gpu_log[1].contains("re-baked locally") && !gpu_log[1].contains("GPU"), "the edit's bake: {}", gpu_log[1]);
    let cpu_log = child_log(true).expect("a GPU the first time, a GPU the second");
    assert_eq!(cpu_log.len(), 2, "two planes logged: {cpu_log:#?}");
    assert!(cpu_log[0].contains(": baked,") && !cpu_log[0].contains("GPU"), "the whole bake with CUBARIUM_SKY_BAKE=cpu: {}", cpu_log[0]);
    assert!(cpu_log[1].contains("re-baked locally"), "the edit's bake with the switch: {}", cpu_log[1]);
}
