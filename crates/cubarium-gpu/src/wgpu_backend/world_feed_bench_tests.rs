//! RF-WORLD's timestamps (render-feed plan §9, RF-WORLD's done check): GPU time, by timestamp
//! queries around each section's commands, of
//! - a 100,000-record scatter (water, material, pore and mark records in a 128³ box: 4,096
//!   bricks), including its list's copy out of the upload ring;
//! - the compose of those 4,096 bricks;
//! - the list hierarchy and the roof after it (the roof walks the 16 × 16 brick columns
//!   under the box top to bottom);
//! - a whole sky bake at World 5's size, frame by frame at `FEED_BENCH_SKY_STEPS` (default
//!   `SKY_FRAME_STEPS`, the app's; a comma list runs each) fan steps a frame, and a 5 × 3 × 5
//!   pit's region re-bake, each frame split by the bake's own timestamps (regions, whole bake,
//!   the swap's copy); the mean and worst frame. `FEED_BENCH_SKY_FRAMES` stops a whole bake
//!   after that many frames (a probe: the line says CAPPED).
//!
//! Synthetic lanes, no save. `FEED_BENCH_DIMS=WxHxD` (default World 5: 512x256x512) and
//! `FEED_BENCH_REPS` (default 7; the median is reported). Run on the timing GPU alone:
//! `cargo nextest run -p cubarium-gpu --lib --run-ignored only -E 'test(feed_timestamps)'
//! --no-capture`. Lines start `feed-bench:`.
#![forbid(unsafe_code)]

use std::time::Instant;

use super::sky_tests::fan;
use super::*;
use crate::wgpu_backend::upload::UploadRing;

fn env_u64(key: &str, default: u64) -> u64 {
    std::env::var(key).ok().and_then(|v| v.parse().ok()).unwrap_or(default)
}

fn dims() -> (u32, u32, u32) {
    let v = std::env::var("FEED_BENCH_DIMS").unwrap_or_else(|_| "512x256x512".into());
    let p: Vec<u32> = v.split('x').map(|s| s.parse().expect("FEED_BENCH_DIMS is WxHxD")).collect();
    (p[0], p[1], p[2])
}

fn mix(i: u32) -> u32 {
    let x = (i ^ 0x5bd1_e995).wrapping_mul(0x9E37_79B1).rotate_left(13);
    x ^ x >> 15
}

/// Hills (a height a column), hollowed, with floating cells in the 20 rows over the ground, as
/// `sky_tests::hills` but by column for speed at World 5.
fn terrain((w, h, d): (u32, u32, u32)) -> Vec<u32> {
    let mut out = vec![0u32; (w * h * d) as usize];
    for z in 0..d {
        for x in 0..w {
            let g = f64::from(h) * (0.35 + 0.12 * (f64::from(x) * 0.031).sin() + 0.1 * (f64::from(z) * 0.027).cos());
            let ground = (g as u32).min(h);
            for y in 0..h {
                let i = (z * h + y) * w + x;
                let r = mix(i);
                let solid = if y < ground { r % 9 != 0 } else { y < ground + 20 && r % 61 == 0 };
                if solid {
                    out[i as usize] = terrain_word(1 + (r >> 8) as u8 % 8, 0, 0);
                }
            }
        }
    }
    out
}

/// GPU time of the commands `f` records, by timestamps at its ends (wall time where the device
/// has no timestamps inside encoders), in ms; and what `f` returned.
fn timed<R>(gpu: &Gpu, ring: u64, f: impl FnOnce(&mut wgpu::CommandEncoder, &mut Upload<'_>) -> R) -> (f64, R) {
    let stamps = gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let mut ring = UploadRing::new(gpu, ring, 1);
    let mut encoder = gpu.encoder("feed bench frame");
    let mut up = ring.begin(gpu, 0).expect("a slot");
    let qs = stamps.then(|| gpu.device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("feed bench"), ty: wgpu::QueryType::Timestamp, count: 2 }));
    if let Some(q) = &qs {
        encoder.write_timestamp(q, 0);
    }
    let start = Instant::now();
    let r = f(&mut encoder, &mut up);
    up.finish(&mut encoder);
    let read = qs.as_ref().map(|q| {
        encoder.write_timestamp(q, 1);
        let resolve = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("feed bench resolve"),
            size: 16,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("feed bench read"),
            size: 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        encoder.resolve_query_set(q, 0..2, &resolve, 0);
        encoder.copy_buffer_to_buffer(&resolve, 0, &read, 0, 16);
        read
    });
    let submission = gpu.queue.submit([encoder.finish()]);
    let Some(read) = read else {
        gpu.wait(Some(submission), Duration::from_secs(60)).expect("the frame finished");
        return (start.elapsed().as_secs_f64() * 1e3, r);
    };
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.wait(Some(submission), Duration::from_secs(60)).expect("the frame finished");
    let t: Vec<u64> = bytemuck::cast_slice(&slice.get_mapped_range().expect("mapped")).to_vec();
    (t[1].saturating_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6, r)
}

/// The resident sky's own timestamps ([`sky::STAMPS`]), read after each frame.
struct SkySplit {
    q: wgpu::QuerySet,
}

impl SkySplit {
    fn new(gpu: &Gpu) -> Self {
        SkySplit { q: gpu.device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("sky split"), ty: wgpu::QueryType::Timestamp, count: sky::STAMPS }) }
    }

    /// The frame's regions, whole bake and copy, in ms.
    fn read(&self, gpu: &Gpu) -> [f64; 3] {
        let n = u64::from(sky::STAMPS) * 8;
        let resolve = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("sky split resolve"),
            size: n,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let read = gpu.buffer(&wgpu::BufferDescriptor { label: Some("sky split read"), size: n, usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ, mapped_at_creation: false });
        let mut e = gpu.encoder("sky split");
        e.resolve_query_set(&self.q, 0..sky::STAMPS, &resolve, 0);
        e.copy_buffer_to_buffer(&resolve, 0, &read, 0, n);
        let submission = gpu.queue.submit([e.finish()]);
        let slice = read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(Some(submission), Duration::from_secs(60)).expect("resolved");
        let t: Vec<u64> = bytemuck::cast_slice(&slice.get_mapped_range().expect("mapped")).to_vec();
        let ms = |a: usize, b: usize| t[b].saturating_sub(t[a]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6;
        [ms(0, 1), ms(1, 2), ms(2, 3)]
    }
}

/// A run of sky frames: GPU time, the worst frame and its split, the split's totals.
#[derive(Default)]
struct SkyTally {
    gpu_ms: f64,
    frames: u64,
    steps: u64,
    worst: f64,
    worst_split: [f64; 3],
    split_total: [f64; 3],
    max_words: u64,
}

impl SkyTally {
    fn add(&mut self, ms: f64, split: Option<[f64; 3]>, s: SkyStep) {
        self.gpu_ms += ms;
        self.frames += 1;
        self.steps += s.steps;
        self.max_words = self.max_words.max(s.words);
        let split = split.unwrap_or([f64::NAN; 3]);
        if ms > self.worst {
            self.worst = ms;
            self.worst_split = split;
        }
        for (t, v) in self.split_total.iter_mut().zip(split) {
            *t += v;
        }
    }
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// 100,000 records in a 128³ box at the world's middle (clipped to the world): 40,000 water,
/// 30,000 material, 15,000 pore and 15,000 mark records, `salt` picking the cells.
fn records((w, h, d): (u32, u32, u32), salt: u32) -> (LaneLists, MarkList) {
    let side = |n: u32| n.min(128);
    let (bx, by, bz) = (side(w), side(h), side(d));
    let (x0, y0, z0) = ((w - bx) / 2, (h - by) / 2, (d - bz) / 2);
    let pick = |k: u32, n: u32| {
        let mut cells: Vec<u32> = (0..n)
            .map(|i| {
                let r = mix(i.wrapping_mul(31).wrapping_add(k << 24).wrapping_add(salt));
                let (x, y, z) = (x0 + r % bx, y0 + (r >> 8) % by, z0 + (r >> 16) % bz);
                (z * h + y) * w + x
            })
            .collect();
        cells.sort_unstable();
        cells.dedup();
        cells
    };
    let lane = |k: u32, n: u32, val: fn(u32) -> u8| {
        let cells = pick(k, n);
        let vals = cells.iter().map(|&c| val(mix(c))).collect();
        LaneList { cells, vals }
    };
    let lanes = LaneLists {
        water: lane(1, 40_000, |r| r as u8),
        material: lane(2, 30_000, |r| (r % 9) as u8),
        pore: lane(3, 15_000, |r| r as u8),
    };
    let cells = pick(4, 15_000);
    let words = cells.iter().map(|&c| 1 << 24 | mix(c) & 0x00FF_FF3F).collect();
    (lanes, MarkList { cells, words })
}

#[test]
#[ignore = "a timing bench: run on the timing GPU alone"]
fn feed_timestamps() {
    let gpu = Gpu::open().expect("a GPU device");
    let dims = dims();
    let (w, h, d) = dims;
    let reps = env_u64("FEED_BENCH_REPS", 7).max(1) as usize;
    // The sky's frame budgets: the app's, or `FEED_BENCH_SKY_STEPS` (a comma list).
    let sky_budgets: Vec<u64> = std::env::var("FEED_BENCH_SKY_STEPS")
        .ok()
        .map(|v| v.split(',').map(|b| b.trim().parse().expect("FEED_BENCH_SKY_STEPS is a list of steps")).collect())
        .unwrap_or_else(|| vec![SKY_FRAME_STEPS]);
    let info = gpu.adapter.get_info();
    let stamps = gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    println!("feed-bench: adapter={} driver={} dims={w}x{h}x{d}", info.name, info.driver_info);
    let materials: Vec<FeedMaterial> = (0..=8u8).map(|c| FeedMaterial::of_code(c, matches!(c, 2 | 3))).collect();
    let mut feed = WorldFeed::new(&gpu, dims, false, &materials).expect("a feed");
    let tex = |label, (w, h, d): (u32, u32, u32), format, usage| {
        gpu.texture(label, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d }, wgpu::TextureDimension::D3, format, usage)
    };
    let volume = tex("bench volume", dims, wgpu::TextureFormat::Rgba8Uint, VOLUME_USAGE);
    let q = |(w, h, d): (u32, u32, u32)| (w.div_ceil(4), h.div_ceil(4), d.div_ceil(4));
    let lusage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
    let l1 = tex("bench l1", q(dims), crate::wgpu_backend::render_core::BRICK1_FORMAT, lusage);
    let l2 = tex("bench l2", q(q(dims)), wgpu::TextureFormat::R32Uint, lusage);
    let (v1, v2) = (l1.create_view(&Default::default()), l2.create_view(&Default::default()));
    let roof_ok = roof_storage_ok(&gpu);
    let roof = tex("bench roof", dims, wgpu::TextureFormat::R8Uint, ROOF_USAGE);
    let sky_plane = tex("bench sky", dims, wgpu::TextureFormat::R8Uint, SKY_USAGE);
    let bins = LifeBins::empty(&gpu, dims);

    // The load: whole terrain in 32 MiB slices, every brick composed, the derived planes whole.
    let at = Instant::now();
    let lanes = terrain(dims);
    println!("feed-bench: terrain_cpu_ms={:.0}", at.elapsed().as_secs_f64() * 1e3);
    let mut load_ms = 0.0;
    for (k, chunk) in lanes.chunks(8 << 20).enumerate() {
        let first = (k * (8 << 20)) as u32;
        load_ms += timed(&gpu, 40 << 20, |e, up| feed.upload_whole(&gpu, e, up, &[WholeSlice::Terrain { first, words: chunk }]).expect("whole")).0;
    }
    let mut compose_whole_ms = 0.0;
    let mut frames = 0;
    for _ in 0..feed.bricks().div_ceil(COMPOSE_BUDGET) {
        compose_whole_ms += timed(&gpu, 1 << 20, |e, up| feed.record_compose(&gpu, e, up, &volume, &bins, None, COMPOSE_BUDGET).expect("composed")).0;
        frames += 1;
    }
    let (hier_whole_ms, _) = timed(&gpu, 1 << 20, |e, up| feed.record_hierarchy(&gpu, e, up, &volume, (&v1, &v2), true).expect("hierarchy"));
    let roof_whole_ms = if roof_ok { timed(&gpu, 1 << 20, |e, up| feed.record_roof(&gpu, e, up, &roof, true).expect("roof")).0 } else { f64::NAN };
    println!(
        "feed-bench: load_upload_ms={load_ms:.2} compose_whole_ms={compose_whole_ms:.2} ({frames} frames of {COMPOSE_BUDGET}) hierarchy_whole_ms={hier_whole_ms:.3} roof_whole_ms={roof_whole_ms:.3} bricks={}",
        feed.bricks()
    );
    let _ = feed.take_columns();

    // The edit: scatter, compose, list hierarchy, roof; `reps` times, a new salt each.
    let (mut scatter, mut compose, mut hier, mut roofs) = (Vec::new(), Vec::new(), Vec::new(), Vec::new());
    let mut recs = 0;
    for rep in 0..reps {
        let (lanes, marks) = records(dims, rep as u32 * 0x1000);
        recs = lanes.material.cells.len() + lanes.water.cells.len() + lanes.pore.cells.len() + marks.cells.len();
        feed.stage(&lanes, &marks).expect("staged");
        scatter.push(timed(&gpu, 4 << 20, |e, up| feed.record_apply(&gpu, e, up).expect("applied")).0);
        compose.push(timed(&gpu, 1 << 20, |e, up| feed.record_compose(&gpu, e, up, &volume, &bins, None, COMPOSE_BUDGET).expect("composed")).0);
        hier.push(timed(&gpu, 1 << 20, |e, up| feed.record_hierarchy(&gpu, e, up, &volume, (&v1, &v2), false).expect("hierarchy")).0);
        if roof_ok {
            roofs.push(timed(&gpu, 1 << 20, |e, up| feed.record_roof(&gpu, e, up, &roof, false).expect("roof")).0);
        }
        let _ = feed.take_columns();
    }
    let c = feed.read_counters(&gpu).expect("counters");
    println!(
        "feed-bench: records={recs} scatter_ms={:.3} compose_4096_ms={:.3} hierarchy_list_ms={:.3} roof_ms={:.3} (medians of {reps}) counters={c:?}",
        median(scatter),
        median(compose),
        median(hier),
        if roofs.is_empty() { f64::NAN } else { median(roofs) },
    );

    // A 5 × 3 × 5 pit at the surface of the world's middle, dug before the sky bakes: its sky
    // boxes are queued after each whole bake.
    let (cx, cz) = (w / 2, d / 2);
    let ground = (0..h).rev().find(|&y| lanes[((cz * h + y) * w + cx) as usize] & 0xff != 0).unwrap_or(0);
    let mut cells: Vec<u32> = (cx - 2..=cx + 2)
        .flat_map(|x| (cz - 2..=cz + 2).flat_map(move |z| (ground.saturating_sub(2)..=ground).map(move |y| (z * h + y) * w + x)))
        .collect();
    cells.sort_unstable();
    let n = cells.len();
    feed.stage(&LaneLists { material: LaneList { cells, vals: vec![0; n] }, ..Default::default() }, &MarkList::default()).expect("staged");
    timed(&gpu, 1 << 20, |e, up| feed.record_apply(&gpu, e, up).expect("applied"));
    let pit = feed.take_columns().sky;

    // For each budget, the whole sky bake at that many steps a frame, then the pit's region.
    // Each frame split by the bake's own timestamps (regions, whole bake, the swap's copy).
    let fan = fan(h);
    let split = stamps.then(|| SkySplit::new(&gpu));
    let cap = env_u64("FEED_BENCH_SKY_FRAMES", u64::MAX);
    for sky_steps in &sky_budgets {
        let sky_steps = *sky_steps;
        let mut sky = match SkyResident::new(&gpu, &feed, &fan.tables(false)) {
            Ok(s) => s,
            Err(e) => {
                println!("feed-bench: sky skipped: {e}");
                return;
            }
        };
        if let Some(s) = &split {
            sky.stamp_with(Some(s.q.clone()));
        }
        sky.bake_whole();
        let mut t = SkyTally::default();
        let at = Instant::now();
        while !sky.idle() && t.frames < cap {
            let (ms, s) = timed(&gpu, 1 << 20, |e, up| sky.bake_step(&gpu, e, up, &feed, &sky_plane, sky_steps).expect("a step"));
            t.add(ms, split.as_ref().map(|q| q.read(&gpu)), s);
        }
        println!(
            "feed-bench: sky_whole_gpu_ms={:.1} frames={} mean_frame_ms={:.3} worst_frame_ms={:.3} worst_split_ms={:.3?} split_total_ms={:.1?} budget_steps={sky_steps} planned_steps={} max_words={} wall_s={:.1} solid_top={:?}{}",
            t.gpu_ms,
            t.frames,
            t.gpu_ms / t.frames.max(1) as f64,
            t.worst,
            t.worst_split,
            t.split_total,
            t.steps,
            t.max_words,
            at.elapsed().as_secs_f64(),
            feed.solid_top(),
            if sky.idle() { "" } else { " CAPPED" },
        );
        let mut sky = SkyResident::new(&gpu, &feed, &fan.tables(false)).expect("the sky again");
        if let Some(s) = &split {
            sky.stamp_with(Some(s.q.clone()));
        }
        sky.bake_columns(&pit);
        let cells = sky.region_cells();
        let mut t = SkyTally::default();
        while !sky.idle() {
            let (ms, s) = timed(&gpu, 1 << 20, |e, up| sky.bake_step(&gpu, e, up, &feed, &sky_plane, sky_steps).expect("a step"));
            t.add(ms, split.as_ref().map(|q| q.read(&gpu)), s);
        }
        println!(
            "feed-bench: sky_pit_gpu_ms={:.2} frames={} mean_frame_ms={:.3} worst_frame_ms={:.3} worst_split_ms={:.3?} budget_steps={sky_steps} queued_cells={cells} ground={ground}",
            t.gpu_ms,
            t.frames,
            t.gpu_ms / t.frames.max(1) as f64,
            t.worst,
            t.worst_split
        );
    }
    println!("feed-bench: DONE");
}
