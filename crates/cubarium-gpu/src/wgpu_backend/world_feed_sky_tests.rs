//! RF-WORLD checkpoint 4: the resident sky (render-feed plan §4.4). The oracle is SKY-PLANES'
//! read-back bake (`sky_bake::GpuSkyBake`, itself checked byte for byte against the CPU's
//! `sky_plane_until` in `crates/cubarium`), fed the same fan and the same terrain as solid bits.
//! The fan here is built the way `light.rs`'s `FanSteps` builds it from `RAY_FAN` (17 rays:
//! the zenith, eight at 60°, eight at 30°, weights by elevation), at origin 0.
//!
//! The device tests skip where no GPU device opens, or where it lacks `R8Uint` storage.
#![forbid(unsafe_code)]

use std::sync::atomic::AtomicBool;

use super::*;
use crate::wgpu_backend::sky_bake::{GpuSkyBake, SkyBakeTables};
use crate::wgpu_backend::upload::UploadRing;

fn device() -> Option<Gpu> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    if !roof_storage_ok(&gpu) {
        eprintln!("skipped: no R8Uint storage");
        return None;
    }
    Some(gpu)
}

fn mix(i: u32) -> u32 {
    let x = (i ^ 0x5bd1_e995).wrapping_mul(0x9E37_79B1).rotate_left(13);
    x ^ x >> 15
}

fn materials() -> Vec<FeedMaterial> {
    (0..=8u8).map(|c| FeedMaterial::of_code(c, matches!(c, 2 | 3))).collect()
}

/// One frame through a fresh 1 MiB ring: `f` records into it, then it is submitted and waited
/// for.
fn frame<R>(gpu: &Gpu, f: impl FnOnce(&mut wgpu::CommandEncoder, &mut Upload<'_>) -> R) -> R {
    let mut ring = UploadRing::new(gpu, 1 << 20, 1);
    let mut encoder = gpu.encoder("feed sky test frame");
    let mut up = ring.begin(gpu, 0).expect("a slot");
    let r = f(&mut encoder, &mut up);
    up.finish(&mut encoder);
    let submission = gpu.queue.submit([encoder.finish()]);
    gpu.wait(Some(submission), Duration::from_secs(60)).expect("the frame finished");
    r
}

/// The fan's tables, `FanSteps`'s way: each ray's floored samples at `t = k / 4` from a face at
/// origin 0 (`⌊½ + dx·t⌋`, `1 + ⌊dy·t⌋`, `⌊½ + dz·t⌋`) until one leaves the top, and each escape
/// mask's byte the weighted share of its rays, rounded.
pub(super) struct Fan {
    pub steps: Vec<[i32; 4]>,
    pub rays: [[u32; 4]; 17],
    pub lut: Vec<u32>,
}

pub(super) fn fan(h: u32) -> Fan {
    let s60 = 0.866_025_403_784_438_6_f64;
    let mut dirs = vec![(0.0, 1.0, 0.0, 1.0)];
    for (horiz, up, weight) in [(0.5, s60, s60), (s60, 0.5, 0.5)] {
        for a in 0..8 {
            let az = f64::from(a) * std::f64::consts::FRAC_PI_4;
            dirs.push((horiz * az.cos(), up, horiz * az.sin(), weight));
        }
    }
    let mut steps = Vec::new();
    let mut rays = [[0u32; 4]; 17];
    for (r, &(dx, dy, dz, _)) in dirs.iter().enumerate() {
        let first = steps.len() as u32;
        for k in 1.. {
            let t = 0.25 * f64::from(k);
            let oy = 1 + (dy * t).floor() as i32;
            steps.push([(0.5 + dx * t).floor() as i32, oy, (0.5 + dz * t).floor() as i32, 0]);
            if oy >= h as i32 {
                break;
            }
        }
        rays[r] = [first, steps.len() as u32 - first, 0, 0];
    }
    let total: f64 = dirs.iter().map(|d| d.3).sum();
    let mut lut = vec![0u32; (1 << 17) / 4];
    for mask in 0..1u32 << 17 {
        let open: f64 = dirs.iter().enumerate().filter(|(r, _)| mask >> r & 1 != 0).map(|(_, d)| d.3).sum();
        let byte = ((open / total).clamp(0.0, 1.0) * 255.0).round() as u32;
        lut[(mask / 4) as usize] |= byte << (mask % 4 * 8);
    }
    Fan { steps, rays, lut }
}

impl Fan {
    pub(super) fn tables(&self, wrap_z: bool) -> SkyBakeTables<'_> {
        SkyBakeTables { steps: &self.steps, rays: &self.rays, lut: &self.lut, wrap_z }
    }
}

/// Hills with overhangs and caves: ground under a wavy height, some cells under it hollow, some
/// over it floating, in texture order (`(z·h + y)·w + x`); water and pore bytes scattered
/// (the sky ignores them).
pub(super) fn hills((w, h, d): (u32, u32, u32), salt: u32) -> Vec<u32> {
    let mut out = Vec::with_capacity((w * h * d) as usize);
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let i = (z * h + y) * w + x;
                let r = |k: u32| mix(i.wrapping_mul(7).wrapping_add(k).wrapping_add(salt.wrapping_mul(0x9E37)));
                let ground = f64::from(h) * (0.35 + 0.12 * (f64::from(x) * 0.41).sin() + 0.1 * (f64::from(z) * 0.53 + f64::from(salt)).cos());
                let under = f64::from(y) < ground;
                let solid = if under { r(0) % 9 != 0 } else { r(0) % 23 == 0 };
                let m = if solid { 1 + r(1) % 8 } else { 0 } as u8;
                out.push(terrain_word(m, (r(2) % 4 == 0) as u8 * r(3) as u8, r(4) as u8));
            }
        }
    }
    out
}

/// The terrain's solid bits in world order (`(y·d + z)·w + x`), a bit a cell, and its highest
/// solid row: the read-back bake's inputs.
fn solid_bits((w, h, d): (u32, u32, u32), terrain: &[u32]) -> (Vec<u32>, Option<u32>) {
    let mut bits = vec![0u32; (w * h * d).div_ceil(32) as usize];
    let mut top = None;
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                if terrain[((z * h + y) * w + x) as usize] & 0xff != 0 {
                    let i = (y * d + z) * w + x;
                    bits[(i / 32) as usize] |= 1 << (i % 32);
                    top = top.max(Some(y));
                }
            }
        }
    }
    (bits, top)
}

/// The read-back bake's plane of `terrain`.
fn oracle(gpu: &Gpu, dims: (u32, u32, u32), fan: &Fan, wrap_z: bool, terrain: &[u32]) -> Vec<u8> {
    let (bits, top) = solid_bits(dims, terrain);
    let mut out = vec![0u8; terrain.len()];
    let baker = GpuSkyBake::new(gpu).expect("the read-back bake");
    assert!(baker.bake(gpu, dims, &bits, top, &fan.tables(wrap_z), &mut out, &AtomicBool::new(false)).expect("baked"));
    out
}

/// A live sky plane of `dims`, zeroed.
fn plane(gpu: &Gpu, (w, h, d): (u32, u32, u32)) -> wgpu::Texture {
    gpu.texture(
        "test sky plane",
        wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d },
        wgpu::TextureDimension::D3,
        wgpu::TextureFormat::R8Uint,
        SKY_USAGE | wgpu::TextureUsages::COPY_SRC,
    )
}

/// A feed holding `terrain`, and its resident sky.
fn world(gpu: &Gpu, dims: (u32, u32, u32), wrap_z: bool, fan: &Fan, terrain: &[u32]) -> (WorldFeed, SkyResident) {
    let mut feed = WorldFeed::new(gpu, dims, wrap_z, &materials()).expect("a feed");
    frame(gpu, |e, up| feed.upload_whole(gpu, e, up, &[WholeSlice::Terrain { first: 0, words: terrain }]).expect("whole"));
    let _ = feed.take_columns();
    let sky = SkyResident::new(gpu, &feed, &fan.tables(wrap_z)).expect("the resident sky");
    (feed, sky)
}

/// Frames of `budget` until nothing is queued: the steps of each.
fn run(gpu: &Gpu, feed: &WorldFeed, sky: &mut SkyResident, live: &wgpu::Texture, budget: u64) -> Vec<SkyStep> {
    let mut out = Vec::new();
    while !sky.idle() {
        out.push(frame(gpu, |e, up| sky.bake_step(gpu, e, up, feed, live, budget).expect("a step")));
        assert!(out.len() < 100_000, "the bake does not end");
    }
    out
}

/// One material list: `(x, y, z, code)` edits, sorted into texture order. Applied to `terrain`.
fn dig(dims: (u32, u32, u32), terrain: &mut [u32], edits: &[(u32, u32, u32, u8)]) -> LaneLists {
    let (w, h, _) = dims;
    let mut cells: Vec<(u32, u8)> = edits.iter().map(|&(x, y, z, m)| ((z * h + y) * w + x, m)).collect();
    cells.sort_unstable();
    cells.dedup_by_key(|c| c.0);
    for &(c, m) in &cells {
        terrain[c as usize] = terrain[c as usize] & !0xff | u32::from(m);
    }
    LaneLists { material: LaneList { cells: cells.iter().map(|c| c.0).collect(), vals: cells.iter().map(|c| c.1).collect() }, ..Default::default() }
}

/// Edits near the surface of `hills`, at the x seam, at the z edges, a pillar raised over every
/// hill and a cave cell opened deep down.
fn edits((w, h, d): (u32, u32, u32)) -> Vec<(u32, u32, u32, u8)> {
    let mut e = Vec::new();
    let surface = h * 2 / 5;
    for x in 3..6 {
        for z in 2..4 {
            for y in surface - 2..surface + 1 {
                e.push((x, y, z, 0));
            }
        }
    }
    for y in surface - 1..surface + 1 {
        e.push((0, y, d / 2, 0));
        e.push((w - 1, y, d / 2, 3));
        e.push((w / 2, y, 0, 0));
        e.push((w / 2, y, d - 1, 0));
    }
    for y in surface..h - 2 {
        e.push((w / 3, y, d / 3, 5));
    }
    e.push((w / 2, 1, d / 2, 0));
    e
}

#[test]
fn the_resident_bake_is_the_read_back_bake() {
    let Some(gpu) = device() else { return };
    // A ring, a torus, and 9·7·5 = 315 cells (a last word of three).
    for (dims, wrap_z) in [((13, 20, 11), false), ((16, 24, 9), true), ((9, 7, 5), false)] {
        let fan = fan(dims.1);
        let terrain = hills(dims, 1);
        let want = oracle(&gpu, dims, &fan, wrap_z, &terrain);
        assert!(want.iter().any(|&b| b != 0 && b != 255), "{dims:?}: the oracle has shade");
        let (feed, mut sky) = world(&gpu, dims, wrap_z, &fan, &terrain);
        let live = plane(&gpu, dims);
        sky.bake_whole();
        let steps = run(&gpu, &feed, &mut sky, &live, u64::MAX);
        assert_eq!(steps.len(), 1, "{dims:?}: an unbounded budget bakes in one frame");
        assert!(steps[0].swapped);
        assert_eq!(sky.read_plane(&gpu, &feed, &live).expect("read"), want, "{dims:?}");
    }
}

#[test]
fn a_budget_spreads_a_whole_bake_without_changing_it() {
    let Some(gpu) = device() else { return };
    let (dims, wrap_z) = ((24, 18, 20), true);
    let fan = fan(dims.1);
    let terrain = hills(dims, 2);
    let want = oracle(&gpu, dims, &fan, wrap_z, &terrain);
    let (feed, mut sky) = world(&gpu, dims, wrap_z, &fan, &terrain);
    let live = plane(&gpu, dims);
    sky.bake_whole();
    let budget = 200_000;
    // Two frames in, the live plane still holds what it had: the bake goes to the back plane.
    let mut steps = Vec::new();
    for _ in 0..2 {
        steps.push(frame(&gpu, |e, up| sky.bake_step(&gpu, e, up, &feed, &live, budget).expect("a step")));
    }
    assert!(!steps.iter().any(|s| s.swapped));
    assert!(sky.read_plane(&gpu, &feed, &live).expect("read").iter().all(|&b| b == 0), "the live plane is untouched");
    steps.extend(run(&gpu, &feed, &mut sky, &live, budget));
    assert!(steps.len() >= 5, "{} frames", steps.len());
    assert_eq!(steps.iter().filter(|s| s.swapped).count(), 1);
    assert!(steps.last().expect("frames").swapped);
    // Each frame within the budget, unless one word alone costs more.
    for s in &steps {
        assert!(s.steps <= budget || s.words == 1, "{s:?}");
    }
    let words: u64 = steps.iter().map(|s| s.words).sum();
    assert_eq!(words, u64::from(dims.0 * dims.1 * dims.2).div_ceil(4));
    assert_eq!(sky.read_plane(&gpu, &feed, &live).expect("read"), want);
}

#[test]
fn resident_sky_groups_follow_the_buffers_and_planes() {
    let Some(gpu) = device() else { return };
    let dims = (8, 8, 8);
    let fan = fan(dims.1);
    let (feed, mut sky) = world(&gpu, dims, true, &fan, &[0; 512]);
    let live = plane(&gpu, dims);
    let other = plane(&gpu, dims);
    let floor = SkyBox { x: 0..1, z: 0..1, lo: 0, top: 0 };
    // Open sky costs one step per cell. Bake a cell into both planes and
    // another 64 cells of the whole bake, using all three binding sets.
    let record = |sky: &mut SkyResident, e: &mut wgpu::CommandEncoder, up: &mut Upload<'_>, plane: &wgpu::Texture| {
        sky.bake_region(&floor);
        let s = sky.bake_step(&gpu, e, up, &feed, plane, 128).unwrap();
        assert!(s.region_groups > 0 && s.words > 0 && !s.swapped);
    };
    let before = gpu.creation_counts().bind_groups;
    sky.bake_whole();
    {
        let mut ring = UploadRing::new(&gpu, 4096, 1);
        let mut e = gpu.encoder("discarded sky step");
        let mut up = ring.begin(&gpu, 0).unwrap();
        record(&mut sky, &mut e, &mut up, &live);
        up.finish(&mut e);
        // Discard this recording. Restart the bake, keeping the bindings.
    }
    assert_eq!(gpu.creation_counts().bind_groups - before, 3);
    sky.bake_whole();
    frame(&gpu, |e, up| {
        record(&mut sky, e, up, &live);
        record(&mut sky, e, up, &live);
    });
    frame(&gpu, |e, up| record(&mut sky, e, up, &live));
    assert_eq!(gpu.creation_counts().bind_groups - before, 3, "warm steps recreated groups");
    frame(&gpu, |e, up| record(&mut sky, e, up, &other));
    assert_eq!(gpu.creation_counts().bind_groups - before, 4, "only the live plane changed");
    let bytes = sky.read_plane(&gpu, &feed, &other).unwrap();
    assert_eq!(bytes.iter().filter(|&&b| b == 255).count(), 1);

    // Eight strips grow the rows buffer. Check the new live writes before the swap.
    for z in 0..8 {
        sky.bake_region(&SkyBox { x: 0..8, z: z..z + 1, lo: 0, top: 0 });
    }
    let s = frame(&gpu, |e, up| sky.bake_step(&gpu, e, up, &feed, &other, 512).unwrap());
    assert!(!s.swapped);
    let bytes = sky.read_plane(&gpu, &feed, &other).unwrap();
    assert_eq!(bytes.iter().filter(|&&b| b == 255).count(), 64);
    assert!(frame(&gpu, |e, up| sky.bake_step(&gpu, e, up, &feed, &other, u64::MAX).unwrap()).swapped);

    // A new back plane needs a new group. Reuse the live plane with another
    // feed of the same shape and verify that it reads the new terrain.
    let before = gpu.creation_counts().bind_groups;
    sky.bake_whole();
    assert!(frame(&gpu, |e, up| sky.bake_step(&gpu, e, up, &feed, &other, u64::MAX).unwrap()).swapped);
    assert_eq!(gpu.creation_counts().bind_groups - before, 1);
    assert_eq!(sky.read_plane(&gpu, &feed, &other).unwrap(), [255; 512]);
    let (solid, _) = world(&gpu, dims, true, &fan, &[terrain_word(1, 0, 0); 512]);
    sky.bake_region(&SkyBox { x: 0..8, z: 0..8, lo: 0, top: 0 });
    frame(&gpu, |e, up| sky.bake_step(&gpu, e, up, &solid, &other, u64::MAX).unwrap());
    let bytes = sky.read_plane(&gpu, &solid, &other).unwrap();
    assert_eq!(bytes.iter().filter(|&&b| b == 0).count(), 64);
}

#[test]
fn a_region_rebake_after_digs_is_a_whole_rebake() {
    let Some(gpu) = device() else { return };
    for (dims, wrap_z) in [((48, 20, 40), false), ((40, 20, 32), true)] {
        let (w, h, d) = dims;
        let fan = fan(h);
        let mut terrain = hills(dims, 3);
        let (mut feed, mut sky) = world(&gpu, dims, wrap_z, &fan, &terrain);
        let live = plane(&gpu, dims);
        sky.bake_whole();
        run(&gpu, &feed, &mut sky, &live, u64::MAX);
        // A pit first, whose cone is well inside the world, then every kind of edit at once.
        let surface = h * 2 / 5;
        let pit: Vec<_> = (3..6).flat_map(|x| (2..4).flat_map(move |z| (surface - 2..=surface).map(move |y| (x, y, z, 0)))).collect();
        for (round, (list, budget)) in [(pit, 300_000), (edits(dims), 3_000_000)].into_iter().enumerate() {
            let before = sky.read_plane(&gpu, &feed, &live).expect("read");
            let lanes = dig(dims, &mut terrain, &list);
            feed.stage(&lanes, &MarkList::default()).expect("staged");
            frame(&gpu, |e, up| feed.record_apply(&gpu, e, up).expect("applied"));
            let cols = feed.take_columns();
            let SkyBoxes::Listed(boxes) = &cols.sky else { panic!("listed boxes") };
            assert!(!boxes.is_empty());
            sky.bake_columns(&cols.sky);
            assert!(!sky.baking_whole());
            if round == 0 {
                assert!(sky.region_groups() * 64 < u64::from(w * h * d) / 2, "{dims:?}: the pit's cone is a part of the world");
            }
            let steps = run(&gpu, &feed, &mut sky, &live, budget);
            assert!(steps.len() > 1 && steps.iter().all(|s| s.words == 0), "{dims:?} round {round}: {} frames", steps.len());
            let want = oracle(&gpu, dims, &fan, wrap_z, &terrain);
            assert_ne!(want, before, "{dims:?} round {round}: the edits change the sky");
            assert_eq!(sky.read_plane(&gpu, &feed, &live).expect("read"), want, "{dims:?} round {round}");
        }
    }
}

#[test]
fn digs_during_a_whole_bake_land_in_its_plane() {
    let Some(gpu) = device() else { return };
    let (dims, wrap_z) = ((32, 20, 28), false);
    let (w, h, _) = dims;
    let fan = fan(h);
    let mut terrain = hills(dims, 4);
    let (mut feed, mut sky) = world(&gpu, dims, wrap_z, &fan, &terrain);
    let live = plane(&gpu, dims);
    sky.bake_whole();
    // Bake past the slabs the edits' cones reach into, then dig there.
    let mut words = 0u64;
    while words * 4 < u64::from(10 * w * h) {
        let s = frame(&gpu, |e, up| sky.bake_step(&gpu, e, up, &feed, &live, 300_000).expect("a step"));
        assert!(!s.swapped, "the bake ended before the dig");
        words += s.words;
    }
    let lanes = dig(dims, &mut terrain, &edits(dims));
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    frame(&gpu, |e, up| feed.record_apply(&gpu, e, up).expect("applied"));
    sky.bake_columns(&feed.take_columns().sky);
    let steps = run(&gpu, &feed, &mut sky, &live, 300_000);
    assert_eq!(steps.iter().filter(|s| s.swapped).count(), 1);
    assert_eq!(sky.read_plane(&gpu, &feed, &live).expect("read"), oracle(&gpu, dims, &fan, wrap_z, &terrain));
}

#[test]
fn the_solid_top_bounds_the_highest_solid_row() {
    let Some(gpu) = device() else { return };
    let dims = (12, 16, 10);
    let (w, h, d) = dims;
    let mut feed = WorldFeed::new(&gpu, dims, false, &materials()).expect("a feed");
    assert_eq!(feed.solid_top(), None);
    let mut terrain = vec![0u32; (w * h * d) as usize];
    for z in 0..d {
        for x in 0..w {
            for y in 0..4 + (x + z) % 3 {
                terrain[((z * h + y) * w + x) as usize] = terrain_word(1, 0, 0);
            }
        }
    }
    // Whole slices split mid-slab: the top is 5 (x + z ≡ 2 mod 3).
    let half = terrain.len() / 2 + 7;
    frame(&gpu, |e, up| {
        feed.upload_whole(&gpu, e, up, &[WholeSlice::Terrain { first: 0, words: &terrain[..half] }]).expect("whole");
        feed.upload_whole(&gpu, e, up, &[WholeSlice::Terrain { first: half as u32, words: &terrain[half..] }]).expect("whole")
    });
    assert_eq!(feed.solid_top(), Some(5));
    // A built cell raises it; an air record and a dig do not lower it.
    let lanes = dig(dims, &mut terrain, &[(3, 11, 4, 2), (4, 14, 4, 0)]);
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    assert_eq!(feed.solid_top(), Some(11));
    let lanes = dig(dims, &mut terrain, &[(3, 11, 4, 0)]);
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    assert_eq!(feed.solid_top(), Some(11));
    // A material byte slice raises it too.
    let mut bytes = vec![0u8; (w * h) as usize];
    bytes[(13 * w + 2) as usize] = 4;
    frame(&gpu, |e, up| {
        feed.upload_whole(&gpu, e, up, &[WholeSlice::Byte { lane: Lane::Material, first: 3 * w * h, bytes: &bytes }]).expect("whole")
    });
    assert_eq!(feed.solid_top(), Some(13));
}

#[test]
fn sky_boxes_carry_each_runs_highest_row() {
    let Some(gpu) = device() else { return };
    let dims = (10, 12, 6);
    let (w, h, _) = dims;
    let mut feed = WorldFeed::new(&gpu, dims, false, &materials()).expect("a feed");
    let cell = |x: u32, y: u32, z: u32| (z * h + y) * w + x;
    let mut list: Vec<(u32, u8)> = vec![(cell(2, 3, 1), 0), (cell(3, 7, 1), 1), (cell(4, 1, 1), 0), (cell(6, 5, 1), 0), (cell(2, 9, 4), 2)];
    list.sort_unstable();
    let lanes = LaneLists {
        material: LaneList { cells: list.iter().map(|c| c.0).collect(), vals: list.iter().map(|c| c.1).collect() },
        // Water and pore records add no sky box.
        water: LaneList { cells: vec![cell(8, 8, 2)], vals: vec![9] },
        ..Default::default()
    };
    feed.stage(&lanes, &MarkList::default()).expect("staged");
    let got = feed.take_columns().sky;
    assert_eq!(
        got,
        SkyBoxes::Listed(vec![
            SkyBox { x: 2..5, z: 1..2, top: 7, lo: 1 },
            SkyBox { x: 6..7, z: 1..2, top: 5, lo: 5 },
            SkyBox { x: 2..3, z: 4..5, top: 9, lo: 9 },
        ])
    );
    assert_eq!(feed.take_columns().sky, SkyBoxes::default(), "a take empties them");
}

/// Every RF-WORLD pipeline builds on this device (the eidolon 3070 job, CORE-3070): the scatter's
/// (`scatter`, `whole_byte`, `mark_bricks`), the compose's, the hierarchy's (`level1_list`,
/// `level2_list`) and the roof's (`roof_columns`) in [`WorldFeed::new`], and the resident sky's
/// (`bake_words`, `bake_rows`). Run with `CUBARIUM_PIPELINE_TRACE=1` and `--no-capture`, a
/// driver that crashes compiling one leaves its name last.
#[test]
fn every_new_pipeline_builds() {
    let Some(gpu) = device() else { return };
    let info = gpu.adapter.get_info();
    eprintln!("rf-world pipelines on {} ({:?}, driver {} {})", info.name, info.backend, info.driver, info.driver_info);
    let dims = (9, 7, 5);
    eprintln!("rf-world: building the feed (scatter, compose, hierarchy, roof)");
    let feed = WorldFeed::new(&gpu, dims, false, &materials()).expect("the feed's pipelines");
    eprintln!("rf-world: building the resident sky");
    let fan = fan(dims.1);
    SkyResident::new(&gpu, &feed, &fan.tables(false)).expect("the resident sky's pipelines");
    eprintln!("rf-world: every pipeline built");
}

/// RF-SWITCH: **a dig re-bakes only the cells its edits can touch**, and those get the bytes a
/// whole re-bake gives. The live plane is poisoned before the region runs: a cell still holding
/// the poison was left alone; every cell the dig changed must have been re-baked, every re-baked
/// cell must hold the whole bake's byte, and the cells re-baked are a small part of the cone.
#[test]
fn a_dig_rebakes_only_the_cells_it_can_touch() {
    let Some(gpu) = device() else { return };
    const POISON: u8 = 0xAB;
    for (dims, wrap_z) in [((64, 24, 56), false), ((48, 24, 40), true)] {
        let (w, h, d) = dims;
        let fan = fan(h);
        let mut terrain = hills(dims, 3);
        let (mut feed, mut sky) = world(&gpu, dims, wrap_z, &fan, &terrain);
        let live = plane(&gpu, dims);
        let before = oracle(&gpu, dims, &fan, wrap_z, &terrain);
        assert!(!before.contains(&POISON), "{dims:?}: the poison is no byte of the plane");
        // A 3 × 3 × 3 pit at the surface of the middle.
        let surface = h * 2 / 5;
        let (cx, cz) = (w / 2, d / 2);
        let pit: Vec<_> = (cx - 1..=cx + 1).flat_map(|x| (cz - 1..=cz + 1).flat_map(move |z| (surface - 2..=surface).map(move |y| (x, y, z, 0)))).collect();
        let lanes = dig(dims, &mut terrain, &pit);
        feed.stage(&lanes, &MarkList::default()).expect("staged");
        frame(&gpu, |e, up| feed.record_apply(&gpu, e, up).expect("applied"));
        let want = oracle(&gpu, dims, &fan, wrap_z, &terrain);
        let changed = before.iter().zip(&want).filter(|(a, b)| a != b).count();
        assert!(changed > 0, "{dims:?}: the pit changes the sky");
        frame(&gpu, |e, up| {
            up.texture(e, &live, wgpu::Origin3d::ZERO, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d }, 1, &vec![POISON; (w * h * d) as usize])
                .expect("poisoned")
        });
        let cols = feed.take_columns();
        let SkyBoxes::Listed(boxes) = &cols.sky else { panic!("listed boxes") };
        // The pit's cone: every row under its top, widened by the fan's reach.
        let union = SkyBox {
            x: boxes.iter().map(|b| b.x.start).min().expect("boxes")..boxes.iter().map(|b| b.x.end).max().expect("boxes"),
            z: boxes.iter().map(|b| b.z.start).min().expect("boxes")..boxes.iter().map(|b| b.z.end).max().expect("boxes"),
            top: boxes.iter().map(|b| b.top).max().expect("boxes"),
            lo: boxes.iter().map(|b| b.lo).min().expect("boxes"),
        };
        let cone = sky.cone_cells(&union);
        sky.bake_columns(&cols.sky);
        run(&gpu, &feed, &mut sky, &live, SKY_FRAME_STEPS);
        let got = sky.read_plane(&gpu, &feed, &live).expect("read");
        let mut rebaked = 0usize;
        for (i, ((&g, &b), &wnt)) in got.iter().zip(&before).zip(&want).enumerate() {
            if g == POISON {
                assert_eq!(b, wnt, "{dims:?}: cell {i} changed ({b} -> {wnt}) and was not re-baked");
            } else {
                rebaked += 1;
                assert_eq!(g, wnt, "{dims:?}: cell {i} re-baked to another byte than the whole bake's");
            }
        }
        assert!(rebaked >= changed);
        assert!((rebaked as u64) * 4 < cone, "{dims:?}: {rebaked} of the cone's {cone} cells re-baked");
    }
}
