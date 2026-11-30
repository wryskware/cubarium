//! Independent W5 requirements: coverage through overlap changes, full sample
//! identity, lighting/emission at that identity, and the non-feed fallback.
#![forbid(unsafe_code)]
use super::*;
use crate::plants::{PlantMotion, PlantRec, SETTLED, pack_cell};
use crate::wgpu_backend::life_feed::*;

fn setup(feed_life: bool) -> Option<(Rig, RenderCore)> {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion {
            feed_life,
            supersample: 1,
            ..Default::default()
        }),
        ..params()
    };
    let mut rig = rig_with_params(p)?;
    eprintln!(
        "rf_w5 independent: GPU executing on {:?}",
        rig.gpu.adapter.get_info()
    );
    rig.load(&Scene::empty().floor());
    let mut core = rig.core();
    core.set_cull_life(false);
    core.set_presentation_seconds(Some(10.0));
    Some((rig, core))
}

fn feed(rig: &Rig) -> (LifeFeed, u32) {
    let mut lib = ShapeLib::new(KeyLayout {
        materials: 1,
        bands: 1,
        wilt_levels: 1,
        warm: 0,
        lip_material: 0,
    });
    let shape = lib
        .push(
            &[ShapeCell {
                offset: [0; 3],
                tag: 0x10,
                material: 0,
                rank: 0,
            }],
            0,
            None,
        )
        .unwrap();
    let mut feed = LifeFeed::new(&rig.gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming {
        fade_s: 2.0,
        grow_s: 1.0,
        jitter: 0.0,
        colour_fade_s: 1.0,
    });
    for species in 0..2 {
        let col = if species == 0 {
            [0.8, 0.03, 0.02]
        } else {
            [0.02, 0.7, 0.15]
        };
        feed.colour_rows(
            &(species * 120..(species + 1) * 120)
                .map(|k| (k, VoxelStyle::new(col, col, col)))
                .collect::<Vec<_>>(),
        );
    }
    (feed, shape)
}

fn record(slot: u32, shape: u32, site_x: u32, settled: bool) -> GpuInstance {
    GpuInstance {
        slot,
        id: split_id(900 + u64::from(slot)),
        anchor: pack_anchor(20, 6, 12),
        shape,
        prev_shape: shape,
        bits: BIT_ALIVE
            | if settled { BIT_SETTLED } else { 0 }
            | slot << SPECIES_SHIFT
            | pack_order(2, 0),
        site: site_x | 12 << 16,
        fill: [FULL; 4],
        prev_fill: [FULL; 4],
        accent: FULL,
        prev_accent: FULL,
        t0: 10.0,
        ..Default::default()
    }
}

fn draw(rig: &Rig, feed: &mut LifeFeed, now: f32) -> LifeDraw {
    let mut enc = rig.gpu.encoder("rf_w5 independent frame");
    feed.record_expand(&rig.gpu, &mut enc, None).unwrap();
    let out = feed
        .record_draw(
            &rig.gpu,
            &mut enc,
            now,
            &LifeWind {
                breeze: Default::default(),
                seconds: 0.0,
                rain: [0.0; 3],
            },
            &[1.0, 1.0],
        )
        .unwrap();
    rig.gpu.queue.submit([enc.finish()]);
    out
}
fn view() -> CoreView {
    CoreCamera::orthographic([20.5, 6.5, 12.5], 0.0, 90.0, 5.0).view(PIC)
}
fn look() -> CoreLook {
    CoreLook {
        life: true,
        water: false,
        ..plain()
    }
}
fn mask(shot: &Shot) -> Vec<usize> {
    shot.surface
        .iter()
        .enumerate()
        .filter_map(|(i, s)| plant_pick_slot(*s).map(|_| i))
        .collect()
}

fn no_hole(dying: bool) {
    let Some((rig, mut core)) = setup(true) else {
        return;
    };
    let (mut feed, shape) = feed(&rig);
    feed.upsert(&[record(0, shape, 3, true)]);
    core.set_life_draw(Some(draw(&rig, &mut feed, 9.0)));
    let baseline = rig.shot(&mut core, &view(), look());
    let covered = mask(&baseline);
    assert!(covered.len() > 50, "fixture must resolve the whole cell");
    if dying {
        // The later owner is initially settled, covering the older loser.
        feed.upsert(&[record(1, shape, 9, true)]);
        core.set_life_draw(Some(draw(&rig, &mut feed, 9.5)));
        let full = rig.shot(&mut core, &view(), look());
        assert!(
            mask(&full)
                .iter()
                .all(|&i| plant_pick_slot(full.surface[i]) == Some(1))
        );
        feed.leave(&[1], 10.0);
    } else {
        let mut arrival = record(1, shape, 9, false);
        arrival.prev_fill = [0; 4];
        feed.upsert(&[arrival]);
    }
    for t in [
        10.0, 10.01, 10.1, 10.25, 10.5, 10.75, 10.99, 11.0, 11.01, 11.5, 12.0,
    ] {
        core.set_life_draw(Some(draw(&rig, &mut feed, t)));
        let frame = rig.shot(&mut core, &view(), look());
        assert!(
            covered
                .iter()
                .all(|&i| plant_pick_slot(frame.surface[i]).is_some()),
            "voxel shrank or emptied at explicit clock {t} (dying={dying})"
        );
        if t == 12.0 {
            let winner = if dying { 0 } else { 1 };
            assert!(
                covered
                    .iter()
                    .all(|&i| plant_pick_slot(frame.surface[i]) == Some(winner)),
                "handover finished with wrong owner"
            );
        }
    }
    rig.no_errors();
}

#[test]
fn rf_w5_arriving_owner_never_reduces_drawn_coverage() {
    no_hole(false);
}
#[test]
fn rf_w5_dying_owner_never_reduces_drawn_coverage() {
    no_hole(true);
}

fn buffer(gpu: &Gpu, size: u64, extra: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("rf_w5 sparse index fixture"),
        size,
        usage: wgpu::BufferUsages::COPY_DST
            | if extra.contains(wgpu::BufferUsages::MAP_READ) {
                wgpu::BufferUsages::empty()
            } else {
                wgpu::BufferUsages::COPY_SRC
            }
            | extra,
        mapped_at_creation: false,
    })
}

// Rebase a genuine two-cell LifeFeed output, without expanding millions of stands.
// The cull lists the sparse target; the vertex and fragment stages, sample,
// colour tables, lighting and picks are the real plant path. Index zero is a buried,
// red non-emitter: any wrap must be observably wrong. Sparse buffers use <51 MiB at 2^21.
fn rebase(rig: &Rig, original: &LifeDraw, index: u32) -> LifeDraw {
    let gpu = &rig.gpu;
    let mut out = original.clone();
    out.out.cells = buffer(gpu, u64::from(index + 1) * 16, wgpu::BufferUsages::STORAGE);
    out.out.keys = buffer(gpu, u64::from(index + 1) * 4, wgpu::BufferUsages::STORAGE);
    out.out.prev_keys = buffer(gpu, u64::from(index + 1) * 4, wgpu::BufferUsages::STORAGE);
    out.args = buffer(gpu, 16, wgpu::BufferUsages::INDIRECT);
    out.out.offsets = buffer(
        gpu,
        original.out.offsets.size(),
        wgpu::BufferUsages::STORAGE,
    );
    let mut enc = gpu.encoder("rf_w5 sparse rebase");
    for (src, dst, stride) in [
        (&original.out.cells, &out.out.cells, 16),
        (&original.out.keys, &out.out.keys, 4),
        (&original.out.prev_keys, &out.out.prev_keys, 4),
    ] {
        enc.copy_buffer_to_buffer(src, 0, dst, 0, stride);
        enc.copy_buffer_to_buffer(src, stride, dst, u64::from(index) * stride, stride);
    }
    gpu.queue.submit([enc.finish()]);
    gpu.queue.write_buffer(
        &out.args,
        0,
        bytemuck::cast_slice(&[36u32, index + 1, 0, 0]),
    );
    gpu.queue.write_buffer(
        &out.out.offsets,
        0,
        bytemuck::cast_slice(&[0u32, index, index + 1]),
    );
    out
}

#[test]
fn rf_w5_boundary_and_high_indices_keep_colour_light_emission_and_pick() {
    let Some((mut rig, mut core)) = setup(true) else {
        return;
    };
    core.set_cull_life(true);
    let mut scene = Scene::empty().floor();
    // The decoy is unlit and buried; the target has an open sky plane.
    scene.sky[idx(4, 0, 4)] = 0;
    rig.load(&scene);
    let (mut feed, shape) = feed(&rig);
    let mut decoy = record(0, shape, 3, true);
    decoy.anchor = pack_anchor(4, 0, 4);
    feed.upsert(&[decoy, record(1, shape, 9, true)]);
    for emissive in [false, true] {
        let mut row = VoxelStyle::new([0.02, 0.7, 0.15], [0.02, 0.7, 0.15], [0.02, 0.7, 0.15]);
        if emissive {
            row = row.with_emit(Some([0.1, 0.4, 0.8])).emit_whole(true);
        }
        feed.colour_rows(&(120..240).map(|k| (k, row)).collect::<Vec<_>>());
        let source = draw(&rig, &mut feed, 12.0);
        core.set_life_draw(Some(rebase(&rig, &source, 1)));
        let baseline = rig.shot(&mut core, &view(), look());
        let pixels = mask(&baseline);
        assert!(
            pixels.len() > 50,
            "reference plant draws: {} pixels; cells {:?}",
            pixels.len(),
            feed.read(&rig.gpu).unwrap().cells
        );
        assert!(
            pixels
                .iter()
                .all(|&i| plant_pick_slot(baseline.surface[i]) == Some(1))
        );
        let mean = |shot: &Shot, channel: usize| {
            pixels
                .iter()
                .map(|&i| f32::from(shot.rgba[4 * i + channel]))
                .sum::<f32>()
                / pixels.len() as f32
        };
        if !emissive {
            assert!(
                mean(&baseline, 1) > mean(&baseline, 0) + 10.0,
                "target's own green pigment is visible"
            );
        }
        if emissive {
            assert!(
                pixels
                    .iter()
                    .any(|&i| baseline.surface[i][3] & 0xffffff != 0),
                "target emits into the surface output"
            );
        }
        // Zero-based indices: the first case's cell+1 is exactly 2^21 and
        // face zero/texel zero produces an x word of zero (not an empty sample).
        for index in [(1 << 21) - 1, 1 << 21, (1 << 21) + 17] {
            core.set_life_draw(Some(rebase(&rig, &source, index)));
            let high = rig.shot(&mut core, &view(), look());
            assert!(
                pixels
                    .iter()
                    .all(|&i| plant_pick_slot(high.surface[i]) == Some(1)),
                "index {index} picked another stand or disappeared"
            );
            let mean_error = pixels
                .iter()
                .flat_map(|&i| (0..3).map(move |c| (i, c)))
                .map(|(i, c)| {
                    (f32::from(high.rgba[4 * i + c]) - f32::from(baseline.rgba[4 * i + c])).abs()
                })
                .sum::<f32>()
                / (pixels.len() * 3) as f32;
            assert!(
                mean_error < 2.0,
                "index {index} changed colour/light: mean channel error {mean_error}"
            );
            for &i in &pixels {
                for shift in [0, 8, 16] {
                    let a = ((baseline.surface[i][3] >> shift) & 255) as i32;
                    let b = ((high.surface[i][3] >> shift) & 255) as i32;
                    assert!(
                        (a - b).abs() <= 1,
                        "index {index} changed emission: {a} -> {b}"
                    );
                }
            }
        }
    }
    rig.no_errors();
}

#[test]
fn rf_w5_empty_sample_and_zero_low_word_are_distinct_on_gpu() {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("SKIPPED rf_w5 independent: GPU unavailable: {e}");
            return;
        }
    };
    eprintln!("rf_w5 independent: GPU executing sample boundaries");
    let source = format!(
        "const FEED_LIFE = true;\n{}\n{}",
        include_str!("../../../../shaders/rcore_plant_id.wgsl"),
        r#"
@group(0) @binding(0) var<storage,read_write> result: array<vec4<u32>>;
@compute @workgroup_size(1)
fn check() {
    let empty=vec2(0u);
    let s=plantIdPack(2097152u,0u,16.0);
    result[0]=vec4(u32(plantIdEmpty(empty)),u32(plantIdEmpty(s)),plantIdCell(s),plantIdTexel(s));
    result[1]=vec4(s,bitcast<u32>(plantIdDepth(s)),0u);
}
"#
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rf_w5 sample contract"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let pipe = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("rf_w5 sample contract"),
            layout: None,
            module: &module,
            entry_point: Some("check"),
            compilation_options: Default::default(),
            cache: None,
        });
    let out = buffer(&gpu, 32, wgpu::BufferUsages::STORAGE);
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipe.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: out.as_entire_binding(),
        }],
    });
    let readback = buffer(&gpu, 32, wgpu::BufferUsages::MAP_READ);
    let mut enc = gpu.encoder("rf_w5 sample contract");
    {
        let mut pass = enc.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipe);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    enc.copy_buffer_to_buffer(&out, 0, &readback, 0, 32);
    map_read(&gpu, enc, &readback, |bytes| {
        let words: &[u32] = bytemuck::cast_slice(bytes);
        assert_eq!(
            &words[..4],
            &[1, 0, 1 << 21, 0],
            "clear is empty; a real sample with x=0 still names its cell"
        );
        assert_eq!(words[4], 0, "fixture reaches the zero-low-word case");
        assert!((f32::from_bits(words[6]) - 16.0).abs() < 0.0001);
    });
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn rf_w5_non_feed_stamped_cell_still_draws_and_picks() {
    let Some((mut rig, mut core)) = setup(false) else {
        return;
    };
    let mut scene = Scene::empty().floor();
    scene.part(20, 6, 12, 2);
    rig.load(&scene);
    rig.key += 1;
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        let plants = st.plants.expect("stamped plant list");
        plants.cells = vec![pack_cell([20, 6, 12], 0, 0.0, false, SETTLED, 0)];
        plants.plants = vec![PlantRec::default()];
    }));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
    assert!(!core.feeds_life());
    let shot = rig.shot(&mut core, &view(), look());
    let plants: Vec<_> = shot.surface.iter().filter(|&&s| kind(s) == 2).collect();
    assert!(plants.len() > 50, "stamped plant rendered");
    assert!(
        plants.iter().all(|s| s[0] == cell(20, 6, 12)),
        "stamped picks identify their own voxel"
    );
    rig.no_errors();
}
