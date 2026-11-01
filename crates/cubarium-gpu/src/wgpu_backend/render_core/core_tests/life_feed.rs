//! RF-LIFE checkpoint 4: the render core's plant pass under `FEED_LIFE` draws the GPU
//! expansion ([`crate::wgpu_backend::life_feed::LifeDraw`]): its cells where the instances
//! stand, in their colour-table rows, and a plant pixel's surface output names the instance
//! slot it shows (picks, plan §2.4).
#![forbid(unsafe_code)]

use super::*;
use crate::plants::PlantMotion;
use crate::wgpu_backend::life_feed::{
    BIT_ALIVE, FULL, GpuInstance, KeyLayout, LifeFeed, LifeTiming, LifeWind, ShapeCell, ShapeLib, pack_anchor,
    pack_look, plant_pick_slot, split_id,
};

/// A trunk `h` tall, then a 3 × 3 crown layer over it.
fn shape(h: i32) -> Vec<ShapeCell> {
    let mut v: Vec<ShapeCell> = (0..h).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: 0 }).collect();
    for dx in -1..=1 {
        for dz in -1..=1 {
            v.push(ShapeCell { offset: [dx, h, dz], tag: 0x10, material: 2, rank: 0 });
        }
    }
    v
}

fn instance(slot: u32, shape: u32, at: (u32, u32, u32)) -> GpuInstance {
    let look = pack_look(0, 0, false, false);
    GpuInstance {
        slot,
        id: split_id(0xABC0 + u64::from(slot)),
        anchor: pack_anchor(at.0, at.1, at.2),
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE | 1 << crate::wgpu_backend::life_feed::SPECIES_SHIFT,
        look: look | look << 8,
        fill: [FULL; 4],
        prev_fill: [FULL; 4],
        ..GpuInstance::default()
    }
}

/// Two stands drawn from above through the expansion: every plant pixel names one of their
/// slots and lies over that stand's own columns, both stands show, and the pixels take the
/// rows' colours (the trunks' and crowns' rows are green, the floor is not).
#[test]
fn the_plant_pass_draws_the_expansion_and_its_pixels_name_their_slots() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else { return };
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    assert!(core.feeds_life(), "the core's plant pass is built with FEED_LIFE");
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let stands = [(2u32, (12u32, 2u32, 10u32)), (7, (26, 2, 13))];
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming::default());
    feed.upsert(&stands.iter().map(|&(s, at)| instance(s, tree, at)).collect::<Vec<_>>());
    let mut encoder = rig.gpu.encoder("life feed core test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    let keys: std::collections::BTreeSet<u32> = feed.read(&rig.gpu).unwrap().keys.into_iter().collect();
    let green = VoxelStyle::new([0.1, 0.8, 0.15], [0.1, 0.8, 0.15], [0.1, 0.8, 0.15]);
    feed.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
    let wind = LifeWind { breeze: crate::plants::Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
    let mut encoder = rig.gpu.encoder("life feed core test");
    feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
    let draw = feed.record_draw(&rig.gpu, &mut encoder, 0.0, &wind, &[1.0; 20]).unwrap();
    rig.gpu.queue.submit([encoder.finish()]);
    core.set_life_draw(Some(draw));
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    let look = CoreLook { life: true, water: false, ..plain() };
    let shot = rig.shot(&mut core, &view, look);
    rig.no_errors();
    let mut seen = std::collections::BTreeMap::new();
    let (mut plant_rgb, mut floor_rgb) = ([0.0f64; 3], [0.0f64; 3]);
    for (i, s) in shot.surface.iter().enumerate() {
        let px = &shot.rgba[i * 4..i * 4 + 3];
        match plant_pick_slot(*s) {
            Some(slot) => {
                let &(_, at) = stands.iter().find(|st| st.0 == slot).unwrap_or_else(|| panic!("pixel {i} names slot {slot}"));
                let (x, z) = (s[0] & 0xFFF, s[0] >> 21);
                assert!(x.abs_diff(at.0) <= 1 && z.abs_diff(at.2) <= 1, "pixel {i}: cell ({x}, {z}) is not slot {slot}'s");
                *seen.entry(slot).or_insert(0) += 1;
                for c in 0..3 {
                    plant_rgb[c] += f64::from(px[c]);
                }
            }
            None => {
                assert_ne!(kind(*s), 2, "pixel {i}: a plant pixel without a slot");
                for c in 0..3 {
                    floor_rgb[c] += f64::from(px[c]);
                }
            }
        }
    }
    assert_eq!(seen.len(), 2, "both stands show: {seen:?}");
    assert!(seen.values().all(|&n| n >= 4), "each covers pixels: {seen:?}");
    assert!(plant_rgb[1] > 2.0 * plant_rgb[0] && plant_rgb[1] > 2.0 * plant_rgb[2], "plant pixels are the row's green: {plant_rgb:?}");
    assert!(floor_rgb[1] < 2.0 * floor_rgb[0], "the floor is not: {floor_rgb:?}");
}

/// Every pipeline RF-LIFE adds builds and runs without a validation error: the plant pass
/// with `FEED_LIFE` off and on, and the feed's kernels (scatter, capture, count, scans,
/// write, the canopy, the plant bytes, the glow, the emitter table, the slot planes). The
/// eidolon 3070 compile job runs this.
#[test]
fn every_life_pipeline_builds() {
    for feed_life in [false, true] {
        let p = VoxelParams {
            s: 8,
            plants: Some(PlantMotion { feed_life, ..PlantMotion::default() }),
            ..params()
        };
        let Some(mut rig) = rig_with_params(p) else { return };
        rig.load(&Scene::empty().floor());
        let core = rig.core();
        assert_eq!(core.feeds_life(), feed_life);
        rig.no_errors();
        println!("life pipelines: the plant pass with FEED_LIFE {feed_life} built");
    }
    let Some(rig) = rig() else { return };
    let gpu = &rig.gpu;
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let tree = lib.push(&shape(3), 3, None).unwrap();
    let mut feed = LifeFeed::new(gpu, (W, H, D), false, &lib).unwrap();
    let full = instance(1, tree, (12, 2, 10));
    let mut thin = full;
    thin.fill[0] = crate::wgpu_backend::life_feed::fill_q24(0.3);
    let run = |feed: &mut LifeFeed, clock: f32| {
        let mut encoder = gpu.encoder("life pipelines");
        feed.record_expand(gpu, &mut encoder, None).unwrap();
        feed.record_canopy(gpu, &mut encoder, clock, None).unwrap();
        feed.record_plant_bytes(gpu, &mut encoder).unwrap();
        feed.record_glow(gpu, &mut encoder, clock, &[1.0; 20]).unwrap();
        feed.record_emit_table(gpu, &mut encoder, clock).unwrap();
        let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: f64::from(clock), rain: [0.0; 3] };
        feed.record_draw(gpu, &mut encoder, clock, &wind, &[1.0; 20]).unwrap();
        gpu.queue.submit([encoder.finish()]);
    };
    feed.upsert(&[full]);
    run(&mut feed, 0.0);
    feed.upsert(&[GpuInstance { prev_fill: full.fill, t0: 1.0, ..thin }]);
    run(&mut feed, 1.2);
    // A retarget mid-change: the capture kernel runs.
    feed.upsert(&[GpuInstance { prev_fill: thin.fill, t0: 1.4, ..full }]);
    run(&mut feed, 1.4);
    assert_eq!(feed.captured(), 1, "the capture ran");
    rig.no_errors();
    println!("life pipelines: the feed's kernels built and ran");
}

/// The forest still (RF-LIFE's done check, for the parent to look at; not a pass/fail
/// test): a small grove of hand-built trees drawn by the render core through the GPU
/// expansion with `FEED_LIFE` on, and the same grove stamped into the volume and drawn by
/// today's plant pass (its cell list, the style slots). Writes `feed.png` and `stamped.png`
/// into `$FOREST_STILL_DIR` (default `target/forest-still`).
#[test]
#[ignore = "a still for review: run by name"]
fn forest_still() {
    const SIZE: (u32, u32) = (960, 600);
    let dir = std::path::PathBuf::from(std::env::var("FOREST_STILL_DIR").unwrap_or_else(|_| "target/forest-still".into()));
    std::fs::create_dir_all(&dir).unwrap();
    // Two tree shapes: a trunk, two thinned crown layers and a heart, and a low bush.
    let tall = {
        let mut v: Vec<ShapeCell> = (0..5).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: (dy * 9000) as u16 }).collect();
        for (layer, dy, r) in [(0u8, 5, 2i32), (1, 6, 2), (2, 7, 1)] {
            for dx in -r..=r {
                for dz in -r..=r {
                    if dx * dx + dz * dz <= r * r + 1 {
                        v.push(ShapeCell { offset: [dx, dy, dz], tag: 0x10 | layer, material: 2 + layer, rank: (dy * 9000) as u16 });
                    }
                }
            }
        }
        v.push(ShapeCell { offset: [0, 8, 0], tag: 0x30, material: 5, rank: 65535 });
        v
    };
    let bush = {
        let mut v = Vec::new();
        for dx in -1..=1i32 {
            for dz in -1..=1i32 {
                for dy in 0..2 {
                    v.push(ShapeCell { offset: [dx, dy, dz], tag: 0x10 | dy as u8, material: 2, rank: (dy * 30000) as u16 });
                }
            }
        }
        v
    };
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let (tall, bush) = (lib.push(&tall, 8, None).unwrap(), lib.push(&bush, 1, None).unwrap());
    let stands: Vec<GpuInstance> = [(6, 6, tall, 0.8), (14, 9, tall, 1.0), (22, 5, bush, 1.0), (27, 12, tall, 0.6), (34, 7, bush, 0.7), (9, 15, bush, 1.0), (19, 16, tall, 0.9), (31, 18, tall, 1.0)]
        .iter()
        .enumerate()
        .map(|(i, &(x, z, shape, fill))| {
            let mut r = instance(i as u32, shape, (x, 2, z));
            r.bits |= (i as u32) & 3;
            r.fill = [crate::wgpu_backend::life_feed::fill_q24(fill), crate::wgpu_backend::life_feed::fill_q24(fill), FULL, FULL];
            r.prev_fill = r.fill;
            r
        })
        .collect();
    let row_of = |key: u32| {
        let h = key.wrapping_mul(0x9E37_79B1) >> 24;
        let t = h as f32 / 255.0;
        VoxelStyle::new([0.32, 0.20, 0.12], [0.12 + 0.1 * t, 0.42 + 0.2 * t, 0.16], [0.75, 0.35, 0.55])
    };
    let views = [CoreCamera::perspective([20.0, 5.0, 11.0], 25.0, 35.0, 35.0, 34.0).view(SIZE)];
    let look = CoreLook { life: true, water: false, ..plain() };
    let mut scene: Option<(Scene, Vec<VoxelStyle>, Vec<[u32; 4]>)> = None;
    for feed_life in [true, false] {
        let p = VoxelParams { s: 8, plants: Some(PlantMotion { supersample: 2, feed_life, ..PlantMotion::default() }), ..params() };
        let Some(mut rig) = rig_with_params(p.clone()) else { return };
        let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
        feed.upsert(&stands);
        let mut encoder = rig.gpu.encoder("forest still");
        feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
        rig.gpu.queue.submit([encoder.finish()]);
        let out = feed.read(&rig.gpu).unwrap();
        // The stamped grove from the expansion itself: each cell's part and glyph, a style
        // slot a key, and today's plant list.
        let (sc, styles, cells) = scene.get_or_insert_with(|| {
            let mut sc = Scene::empty().floor();
            let mut slots: std::collections::BTreeMap<u32, u8> = std::collections::BTreeMap::new();
            let mut styles = vec![VoxelStyle::default(); 256];
            let mut cells = Vec::new();
            for (c, &key) in out.cells.iter().zip(&out.keys) {
                let n = slots.len() as u8 + 1;
                let slot = *slots.entry(key).or_insert(n);
                styles[slot as usize] = row_of(key);
                let (x, y, z) = (c[0] & 4095, (c[0] >> 12) & 1023, c[0] >> 22);
                let r6 = (c[3] >> 24) & 63;
                sc.cells[idx(x, y, z)] = VoxelTexel::pack_glyph(0, (r6 & 7) as u8, (r6 >> 3) as u8, 0.0, true, 1.0, slot);
                cells.push([c[0], c[1], c[2], c[3] & !(63 << 24)]);
            }
            (sc, styles, cells)
        });
        rig.key += 1;
        let (sc, styles, cells) = (sc.clone(), styles.clone(), cells.clone());
        assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&sc.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.copy_from_slice(&sc.sky);
            st.canopy.fill(0);
            st.glow.fill(0);
            st.styles.copy_from_slice(&styles[..st.styles.len()]);
            if let Some(list) = st.plants {
                list.cells = cells.clone();
                list.plants = vec![crate::plants::PlantRec::default(); stands.len() + 1];
            }
        }));
        rig.r.force_look_for_test(crate::weather::noon(&p));
        rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
        let mut core = rig.core();
        if feed_life {
            feed.colour_rows(&out.keys.iter().map(|&k| (k, row_of(k))).collect::<Vec<_>>());
            let wind = LifeWind { breeze: crate::plants::Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
            let mut encoder = rig.gpu.encoder("forest still");
            feed.record_expand(&rig.gpu, &mut encoder, None).unwrap();
            let draw = feed.record_draw(&rig.gpu, &mut encoder, 0.0, &wind, &[1.0; 20]).unwrap();
            rig.gpu.queue.submit([encoder.finish()]);
            core.set_life_draw(Some(draw));
        }
        for (i, view) in views.iter().enumerate() {
            let (rgba, _) = core.render(&rig.gpu, &rig.r, view, look, SIZE).expect("core frame");
            let name = format!("{}-{i}.png", if feed_life { "feed" } else { "stamped" });
            crate::target::write_png(&dir.join(&name), SIZE.0, SIZE.1, &rgba).unwrap();
            println!("forest still: {}", dir.join(name).display());
        }
        rig.no_errors();
    }
}

/// GPU time (ms, by timestamps around the commands; wall time where the device has none
/// inside encoders) of what `f` records.
fn timed<R>(gpu: &Gpu, f: impl FnOnce(&mut wgpu::CommandEncoder) -> R) -> (f64, R) {
    let stamps = gpu.device.features().contains(wgpu::Features::TIMESTAMP_QUERY_INSIDE_ENCODERS);
    let mut encoder = gpu.encoder("life bench");
    let qs = stamps.then(|| gpu.device.create_query_set(&wgpu::QuerySetDescriptor { label: Some("life bench"), ty: wgpu::QueryType::Timestamp, count: 2 }));
    if let Some(q) = &qs {
        encoder.write_timestamp(q, 0);
    }
    let start = std::time::Instant::now();
    let r = f(&mut encoder);
    let read = qs.as_ref().map(|q| {
        encoder.write_timestamp(q, 1);
        let usage = |u| gpu.buffer(&wgpu::BufferDescriptor { label: Some("life bench"), size: 16, usage: u, mapped_at_creation: false });
        let resolve = usage(wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC);
        let read = usage(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
        encoder.resolve_query_set(q, 0..2, &resolve, 0);
        encoder.copy_buffer_to_buffer(&resolve, 0, &read, 0, 16);
        read
    });
    let submission = gpu.queue.submit([encoder.finish()]);
    let Some(read) = read else {
        gpu.wait(Some(submission), std::time::Duration::from_secs(60)).expect("the frame finished");
        return (start.elapsed().as_secs_f64() * 1e3, r);
    };
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.wait(Some(submission), std::time::Duration::from_secs(60)).expect("the frame finished");
    let t: Vec<u64> = bytemuck::cast_slice(&slice.get_mapped_range().expect("mapped")).to_vec();
    (t[1].saturating_sub(t[0]) as f64 * f64::from(gpu.queue.get_timestamp_period()) / 1e6, r)
}

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// RF-LIFE's timestamps at World 5's scale (render-feed plan §9, RF-LIFE's done check),
/// synthetic, no save: 149,387 stands on a 512 × 256 × 512 world (90 % two-cell sprouts,
/// 10 % 29-cell trees with a canopy disc, 5 % of rows emitting), about 700,000 cells. The
/// median of `LIFE_BENCH_REPS` (default 5) of: a whole expansion; one after 1 % of the slots
/// change; the canopy; the plant bytes; the glow; the emitter table; the slot planes; and the
/// render core's plant pass at 3840 × 2160 with `FEED_LIFE` (`CoreTimes::plants`). Lines start
/// `life-bench:`. Run on the timing GPU alone:
/// `cargo nextest run -p cubarium-gpu --lib --run-ignored only --no-capture -E 'test(life_timestamps)'`.
#[test]
#[ignore = "a timing bench: run on the timing GPU alone"]
fn life_timestamps() {
    use crate::wgpu_backend::life_feed::{GlowParams, fill_q24, pack_disc};
    const DIMS: (u32, u32, u32) = (512, 256, 512);
    const STANDS: u32 = 149_387;
    const GROUND: u32 = 60;
    const SIZE: (u32, u32) = (3840, 2160);
    let reps: usize = std::env::var("LIFE_BENCH_REPS").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let p = VoxelParams {
        width: DIMS.0,
        height: DIMS.1,
        depth: DIMS.2,
        s: 8,
        raster_w: 1024,
        raster_h: 512,
        base: 400,
        plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p.clone()) else { return };
    // The ground: solid below GROUND.
    let n = (DIMS.0 * DIMS.1 * DIMS.2) as usize;
    let mut cells = vec![VoxelTexel::default(); n];
    let mut sky = vec![255u8; n];
    for z in 0..DIMS.2 {
        for y in 0..GROUND {
            for x in 0..DIMS.0 {
                let i = VoxelStaging::index(DIMS.0, DIMS.1, x, y, z);
                cells[i] = VoxelTexel::pack(if y + 1 == GROUND { 3 } else { 2 }, 0, 0.0, true, 0.0, 0);
                sky[i] = 0;
            }
        }
    }
    rig.key += 1;
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(&cells, DIMS.0, DIMS.1, DIMS.2, st.owed, st.voxels, st.carried);
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&sky);
        st.canopy.fill(0);
        st.glow.fill(0);
    }));
    drop((cells, sky));
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    let gpu = &rig.gpu;
    let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
    let sprout = lib.push(&[ShapeCell { offset: [0, 0, 0], tag: 0, material: 1, rank: 0 }, ShapeCell { offset: [0, 1, 0], tag: 0x10, material: 2, rank: 30000 }], 1, None).unwrap();
    let tree = {
        let mut v: Vec<ShapeCell> = (0..4).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0, material: 1, rank: (dy * 10000) as u16 }).collect();
        for dx in -2..=2 {
            for dz in -2..=2 {
                v.push(ShapeCell { offset: [dx, 4, dz], tag: 0x10, material: 2, rank: 50000 });
            }
        }
        lib.push(&v, 4, None).unwrap()
    };
    let mix = |i: u32| {
        let x = (i ^ 0x5bd1_e995).wrapping_mul(0x9E37_79B1).rotate_left(13);
        x ^ x >> 15
    };
    let stands: Vec<GpuInstance> = (0..STANDS)
        .map(|i| {
            let r = mix(i);
            let big = r % 10 == 0;
            let mut s = instance(i, if big { tree } else { sprout }, (r % DIMS.0, GROUND, (r >> 9) % DIMS.2));
            s.id = split_id(u64::from(i) + 1);
            s.bits |= (r >> 20) & 3;
            s.wind = [(r % DIMS.0) as f32, if big { 1.0 } else { 0.3 }, (r >> 24) as f32 / 64.0];
            s.emit = u32::from(r % 20 == 0) * (1 + (r >> 26) % 16);
            s.site = (r % DIMS.0) | ((r >> 9) % DIMS.2) << 16;
            if big {
                s.discs[0] = pack_disc(GROUND as u16 + 4, 512, 3, 9);
            }
            s
        })
        .collect();
    let gains: Vec<f32> = (0..20).map(|i| 0.5 + 0.03 * i as f32).collect();
    let wind = LifeWind { breeze: crate::plants::Breeze::default(), seconds: 12.0, rain: [0.0; 3] };
    let mut times: std::collections::BTreeMap<&str, Vec<f64>> = Default::default();
    let mut core = rig.core();
    let view = CoreCamera::perspective([256.0, GROUND as f32 + 4.0, 256.0], 20.0, 30.0, 35.0, 160.0).view(SIZE);
    let look = CoreLook { life: true, water: false, ..Default::default() };
    for rep in 0..reps {
        let mut feed = LifeFeed::new(gpu, DIMS, true, &lib).unwrap();
        feed.set_glow(GlowParams { gain: 1.0, reach: 6 });
        feed.upsert(&stands);
        let (ms, _) = timed(gpu, |e| feed.record_expand(gpu, e, None).unwrap());
        times.entry("expand (whole, 149,387 records)").or_default().push(ms);
        if rep == 0 {
            let out = feed.read(gpu).unwrap();
            let cells_drawn = out.cells.len();
            let keys: std::collections::BTreeSet<u32> = out.keys.into_iter().collect();
            let rows: Vec<(u32, VoxelStyle)> = keys
                .iter()
                .map(|&k| (k, VoxelStyle::new([0.3, 0.2, 0.1], [0.2, 0.5, 0.2], [0.6, 0.3, 0.5]).with_emit((mix(k) % 20 == 0).then_some([0.8, 0.5, 0.2]))))
                .collect();
            feed.colour_rows(&rows);
            println!("life-bench: {} stands, {} cells, {} keys, device {}", STANDS, cells_drawn, keys.len(), gpu.name);
        } else {
            feed.colour_rows(&[]);
        }
        let changed: Vec<GpuInstance> = stands
            .iter()
            .step_by(100)
            .map(|s| GpuInstance { fill: [fill_q24(0.5), FULL, FULL, FULL], prev_fill: s.fill, t0: 10.0, ..*s })
            .collect();
        feed.upsert(&changed);
        let clock = 10.5;
        let (ms, _) = timed(gpu, |e| feed.record_expand(gpu, e, None).unwrap());
        times.entry("expand after 1 % change").or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_canopy(gpu, e, clock, None).unwrap());
        times.entry("canopy").or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_plant_bytes(gpu, e).unwrap());
        times.entry("plant bytes").or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_glow(gpu, e, clock, &gains).unwrap());
        times.entry("glow").or_default().push(ms);
        let (ms, _) = timed(gpu, |e| feed.record_emit_table(gpu, e, clock).unwrap());
        times.entry("emitter table").or_default().push(ms);
        let (ms, draw) = timed(gpu, |e| feed.record_draw(gpu, e, clock, &wind, &gains).unwrap());
        times.entry("slot planes and draw count").or_default().push(ms);
        core.set_life_draw(Some(draw));
        for _ in 0..3 {
            let (_, t) = core.render(gpu, &rig.r, &view, look, SIZE).expect("core frame");
            if let Some(t) = t {
                times.entry("plant pass 3840x2160 (CoreTimes::plants)").or_default().push(t.plants);
                times.entry("core frame 3840x2160").or_default().push(t.frame());
            }
        }
        rig.no_errors();
    }
    for (k, v) in times {
        println!("life-bench: {k}: {:.3} ms (median of {})", median(v.clone()), v.len());
    }
}


// Independent plant-pass checks use geometric ownership and paired frames, without a
// golden screenshot or an expectation copied from the current renderer's colours.
fn rf_life_test_draw(
    rig: &Rig,
    at: (u32, u32, u32),
    slot: u32,
) -> (LifeFeed, crate::wgpu_backend::life_feed::LifeDraw) {
    let mut lib = ShapeLib::new(KeyLayout {
        materials: 8,
        bands: 4,
        wilt_levels: 5,
        warm: 7,
        lip_material: 6,
    });
    let shape = lib
        .push(
            &[ShapeCell {
                offset: [0, 0, 0],
                tag: 0x10,
                material: 2,
                rank: 0,
            }],
            0,
            None,
        )
        .unwrap();
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.upsert(&[instance(slot, shape, at)]);
    let mut enc = rig.gpu.encoder("independent plant render setup");
    feed.record_expand(&rig.gpu, &mut enc, None).unwrap();
    rig.gpu.queue.submit([enc.finish()]);
    let out = feed.read(&rig.gpu).unwrap();
    assert_eq!(out.cells.len(), 1);
    feed.colour_rows(&[(
        out.keys[0],
        VoxelStyle::new([0.2, 0.7, 0.15], [0.2, 0.7, 0.15], [0.2, 0.7, 0.15]),
    )]);
    let mut enc = rig.gpu.encoder("independent plant render setup");
    feed.record_expand(&rig.gpu, &mut enc, None).unwrap();
    let draw = feed
        .record_draw(
            &rig.gpu,
            &mut enc,
            30.0,
            &LifeWind {
                breeze: crate::plants::Breeze {
                    period_s: 0.0,
                    ..Default::default()
                },
                seconds: 0.0,
                rain: [0.0; 3],
            },
            &[1.0],
        )
        .unwrap();
    rig.gpu.queue.submit([enc.finish()]);
    (feed, draw)
}

#[test]
fn rf_life_wet_pick_names_its_stand() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion {
            feed_life: true,
            supersample: 2,
            ..Default::default()
        }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else {
        return;
    };
    println!("rf_life: GPU executing wet plant pass and pick reference");
    let at = (20, 3, 12);
    let mut scene = Scene::empty().floor();
    scene.cells[idx(at.0, at.1, at.2)] = VoxelTexel::pack(0, 2, 1.0, false, 0.0, 1);
    rig.load(&scene);
    let mut core = rig.core();
    assert!(core.feeds_life());
    let (_feed, draw) = rf_life_test_draw(&rig, at, 37);
    core.set_life_draw(Some(draw));
    let view = CoreCamera::orthographic([20.5, 3.5, 12.5], 0.0, 90.0, 10.0).view(PIC);
    // With life off FEED_LIFE's walk must pass this wet plant cell. This distinguishes
    // drawing the instance from merely seeing the old volume's wet plant texel.
    let hidden = rig.shot(
        &mut core,
        &view,
        CoreLook {
            life: false,
            water: false,
            ..plain()
        },
    );
    let drawn = rig.shot(
        &mut core,
        &view,
        CoreLook {
            life: true,
            water: false,
            ..plain()
        },
    );
    let mut found = 0;
    for (i, surface) in drawn.surface.iter().copied().enumerate() {
        if kind(surface) != 2 {
            continue;
        }
        found += 1;
        assert_eq!(plant_pick_slot(surface), Some(37), "wet pixel {i}");
        assert_eq!(
            (
                surface[0] & 4095,
                (surface[0] >> 12) & 511,
                surface[0] >> 21
            ),
            at
        );
        assert_ne!(
            plant_pick_slot(hidden.surface[i]),
            Some(37),
            "wet plant pick came from the pass"
        );
    }
    assert!(found >= 4, "wet plant pass covers pixels: {found}");
    rig.no_errors();
}

#[test]
fn rf_life_disabled_feed_preserves_stamped_pass() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion {
            feed_life: false,
            supersample: 2,
            ..Default::default()
        }),
        ..params()
    };
    let Some(mut rig) = rig_with_params(p) else {
        return;
    };
    println!("rf_life: GPU executing FEED_LIFE-off isolation");
    let mut scene = Scene::empty().floor();
    for x in 16..19 {
        for z in 10..13 {
            scene.part(x, 3, z, 2);
        }
    }
    rig.load(&scene);
    rig.key += 1;
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        let list = st.plants.expect("legacy plant list");
        list.cells = (16..19)
            .flat_map(|x| {
                (10..13).map(move |z| {
                    crate::plants::pack_cell([x, 3, z], 0, 0.0, false, crate::plants::SETTLED, 0)
                })
            })
            .collect();
        list.plants = vec![crate::plants::PlantRec::default()];
    }));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
    let mut core = rig.core();
    assert!(!core.feeds_life());
    let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 20.0).view(PIC);
    let look = CoreLook {
        life: true,
        water: false,
        ..plain()
    };
    let before = rig.shot(&mut core, &view, look);
    assert!(
        before.surface.iter().any(|&s| kind(s) == 2),
        "stamped baseline shows plants"
    );
    // Deliberately contradictory input elsewhere must be completely inert when the
    // specialization is off, including the surface/pick words.
    let (_feed, draw) = rf_life_test_draw(&rig, (25, 3, 15), 73);
    core.set_life_draw(Some(draw));
    let after = rig.shot(&mut core, &view, look);
    assert_eq!(before.surface, after.surface);
    assert_eq!(before.rgba, after.rgba);
    core.set_life_draw(None);
    let cleared = rig.shot(&mut core, &view, look);
    assert_eq!(before.surface, cleared.surface);
    assert_eq!(before.rgba, cleared.rgba);
    rig.no_errors();
}
