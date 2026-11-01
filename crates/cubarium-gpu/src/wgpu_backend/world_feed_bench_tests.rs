//! RF-WORLD's timestamps (render-feed plan §9, RF-WORLD's done check): GPU time, by timestamp
//! queries around each section's commands, of
//! - a 100,000-record scatter (water, material, pore and mark records in a 128³ box: 4,096
//!   bricks), including its list's copy out of the upload ring;
//! - the compose of those 4,096 bricks;
//! - the list hierarchy and the roof after it (the roof walks the 16 × 16 brick columns
//!   under the box top to bottom);
//! - a whole sky bake at World 5's size, frame by frame at `FEED_BENCH_SKY_STEPS` (default
//!   `SKY_FRAME_STEPS`, the app's) fan steps a frame, and a dig's region re-bake.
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
    // RF-SWITCH: the app's frame budget (2^27 put the worst frame at 14 ms on the 5090).
    let sky_steps = env_u64("FEED_BENCH_SKY_STEPS", SKY_FRAME_STEPS);
    let info = gpu.adapter.get_info();
    println!("feed-bench: adapter={} driver={} dims={w}x{h}x{d}", info.name, info.driver_info);
    let materials: Vec<FeedMaterial> = (0..=8u8).map(|c| FeedMaterial::of_code(c, matches!(c, 2 | 3))).collect();
    let mut feed = WorldFeed::new(&gpu, dims, false, &materials).expect("a feed");
    let tex = |label, (w, h, d): (u32, u32, u32), format, usage| {
        gpu.texture(label, wgpu::Extent3d { width: w, height: h, depth_or_array_layers: d }, wgpu::TextureDimension::D3, format, usage)
    };
    let volume = tex("bench volume", dims, wgpu::TextureFormat::Rgba8Uint, VOLUME_USAGE);
    let q = |(w, h, d): (u32, u32, u32)| (w.div_ceil(4), h.div_ceil(4), d.div_ceil(4));
    let lusage = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
    let l1 = tex("bench l1", q(dims), wgpu::TextureFormat::R32Uint, lusage);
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

    // The whole sky bake at `sky_steps` a frame, then a dig's region.
    let fan = fan(h);
    let mut sky = match SkyResident::new(&gpu, &feed, &fan.tables(false)) {
        Ok(s) => s,
        Err(e) => {
            println!("feed-bench: sky skipped: {e}");
            return;
        }
    };
    sky.bake_whole();
    let (mut gpu_ms, mut frames, mut steps, mut worst) = (0.0, 0u64, 0u64, 0.0f64);
    let at = Instant::now();
    while !sky.idle() {
        let (ms, s) = timed(&gpu, 1 << 20, |e, up| sky.bake_step(&gpu, e, up, &feed, &sky_plane, sky_steps).expect("a step"));
        gpu_ms += ms;
        worst = worst.max(ms);
        frames += 1;
        steps += s.steps;
    }
    println!(
        "feed-bench: sky_whole_gpu_ms={gpu_ms:.1} frames={frames} worst_frame_ms={worst:.3} budget_steps={sky_steps} planned_steps={steps} wall_s={:.1} solid_top={:?}",
        at.elapsed().as_secs_f64(),
        feed.solid_top()
    );
    // A 5 × 3 × 5 pit at the surface of the world's middle.
    let (cx, cz) = (w / 2, d / 2);
    let ground = (0..h).rev().find(|&y| lanes[((cz * h + y) * w + cx) as usize] & 0xff != 0).unwrap_or(0);
    let mut cells: Vec<u32> = (cx - 2..=cx + 2)
        .flat_map(|x| (cz - 2..=cz + 2).flat_map(move |z| (ground.saturating_sub(2)..=ground).map(move |y| (z * h + y) * w + x)))
        .collect();
    cells.sort_unstable();
    let n = cells.len();
    feed.stage(&LaneLists { material: LaneList { cells, vals: vec![0; n] }, ..Default::default() }, &MarkList::default()).expect("staged");
    timed(&gpu, 1 << 20, |e, up| feed.record_apply(&gpu, e, up).expect("applied"));
    sky.bake_columns(&feed.take_columns().sky);
    let groups = sky.region_groups();
    let (mut gpu_ms, mut frames, mut worst) = (0.0, 0u64, 0.0f64);
    while !sky.idle() {
        let (ms, _) = timed(&gpu, 1 << 20, |e, up| sky.bake_step(&gpu, e, up, &feed, &sky_plane, sky_steps).expect("a step"));
        gpu_ms += ms;
        worst = worst.max(ms);
        frames += 1;
    }
    println!("feed-bench: sky_pit_gpu_ms={gpu_ms:.2} frames={frames} worst_frame_ms={worst:.3} cone_cells={} ground={ground}", groups * 64);
    println!("feed-bench: DONE");
}
