//! Opt-in evidence for HAZE-START-2. No change to the wrap test's acceptance rule.
use super::*;
use std::{fmt::Write as _, path::Path};

fn png(path: &Path, rgba: &[u8]) {
    let file = std::io::BufWriter::new(std::fs::File::create(path).unwrap());
    let mut encoder = png::Encoder::new(file, PIC.0, PIC.1);
    encoder.set_color(png::ColorType::Rgba);
    encoder.set_depth(png::BitDepth::Eight);
    encoder
        .write_header()
        .unwrap()
        .write_image_data(rgba)
        .unwrap();
}

/// Copy every terrain visibility sample, preserving the exact lap slot and face/UV bits.
/// Multisampled integer textures cannot be copied directly to a CPU buffer.
fn visibility(rig: &Rig, core: &RenderCore, samples: u32) -> Vec<[u32; 4]> {
    let gpu = &rig.gpu;
    let source = format!(
        r#"
        @group(0) @binding(0) var vis: {};
        @group(0) @binding(1) var<storage, read_write> out: array<vec4<u32>>;
        @compute @workgroup_size(8, 8)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {{
            if (g.x >= {}u || g.y >= {}u) {{ return; }}
            for (var s = 0u; s < {}u; s++) {{
                out[(g.y * {}u + g.x) * {}u + s] = textureLoad(vis, vec2<i32>(g.xy), i32(s));
            }}
        }}
    "#,
        if samples == 1 {
            "texture_2d<u32>"
        } else {
            "texture_multisampled_2d<u32>"
        },
        PIC.0,
        PIC.1,
        samples,
        PIC.0,
        samples
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("wrap diagnostic sample copy"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("wrap diagnostic sample copy"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
    let bytes = u64::from(PIC.0 * PIC.1 * samples) * 16;
    let output = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("wrap sample output"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let readback = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("wrap sample readback"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let inputs = core.meshes().unwrap().water_inputs().unwrap();
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(inputs.vis),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: output.as_entire_binding(),
            },
        ],
    });
    let mut encoder = gpu.encoder("wrap sample copy");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(PIC.0.div_ceil(8), PIC.1.div_ceil(8), 1);
    }
    encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
    map_read(gpu, encoder, &readback, |data| {
        data.chunks_exact(16)
            .map(bytemuck::pod_read_unaligned)
            .collect()
    })
}

fn samples_text(vis: &[[u32; 4]]) -> String {
    let mut out = String::new();
    for v in vis {
        if v[3] & 1 == 0 {
            write!(out, "sky;").unwrap();
        } else {
            let cell = v[0] | (v[1] << 16);
            let slot = ((v[3] >> 8) | ((cell >> 28) << 8)) as i32;
            write!(
                out,
                "lap({},{}) cell({},{},{}) face={} uv={} raw={v:?};",
                slot % 64 - 32,
                slot / 64 - 32,
                cell & 0x3FF,
                (cell >> 10) & 0xFF,
                (cell >> 18) & 0x3FF,
                (v[3] >> 1) & 7,
                v[2]
            )
            .unwrap();
        }
    }
    out
}

#[test]
#[ignore = "study: run by name through labd; dumps wrap view 8 and cull/MSAA controls"]
fn diagnose_torus_roll_view_8() {
    let out = std::env::var_os("CUBARIUM_WRAP_DIAGNOSTIC_OUT").expect("evidence output directory");
    let out = Path::new(&out);
    std::fs::create_dir_all(out).unwrap();
    let mut rig = torus_rig().expect("labd GPU lane must provide an adapter");
    let base = seam_scene();
    let view = wrap_views()[8];
    let p = rig.r.params();
    let haze_curve = p.torus_haze_curve;
    let focus = camera(view, [0.0; 3]).view(PIC).camera_focus_depth.unwrap();
    let (start, full) = super::super::super::sky::torus_haze_depths(
        true,
        (W, H, D),
        p.torus_haze_enabled,
        p.torus_haze_start_worlds,
        p.torus_haze_ramp_worlds,
    );
    let mut summary = format!(
        "view=8 focus={focus} start={start} full={full}\n\
        CSV depth is the composed surface's dominant sample; coverage uses ground distance; sample laps are exact raster slots.\n"
    );
    let mut original: Vec<Shot> = Vec::new();
    for (name, samples, cull, haze) in [
        ("default", 4, true, true),
        ("unculled", 4, false, true),
        ("single", 1, true, true),
        ("clear", 4, false, false),
    ] {
        let mut shots = Vec::new();
        let mut raster = Vec::new();
        for (scene, shift, label) in [
            (base.clone(), [0.0; 3], "base"),
            (rolled(&base, 13, 7), [13.0, 0.0, 7.0], "rolled"),
        ] {
            animals(&mut rig, shift[0], shift[2]);
            rig.load(&scene);
            let mut core = RenderCore::new(&rig.gpu, &rig.r).unwrap();
            core.set_cull_haze_laps(cull);
            let mut options = look(Primary::Mesh { samples });
            options.haze = haze;
            let shot = draw(
                &rig,
                &mut core,
                &scene,
                &camera(view, shift).view(PIC),
                options,
            );
            png(&out.join(format!("{name}-{label}.png")), &shot.rgba);
            let vis = visibility(&rig, &core, samples);
            // Preserve every sample, including matching pixels, for analysis without reruns.
            std::fs::write(
                out.join(format!("{name}-{label}-raster.bin")),
                bytemuck::cast_slice(&vis),
            )
            .unwrap();
            std::fs::write(
                out.join(format!("{name}-{label}-surface.bin")),
                bytemuck::cast_slice(&shot.surface),
            )
            .unwrap();
            raster.push(vis);
            shots.push(shot);
        }
        let n = (PIC.0 * PIC.1) as usize;
        let mut mask = vec![0u8; n * 4];
        let mut csv = String::from(
            "x,y,max_srgb_step,base_depth,rolled_depth,base_coverage,rolled_coverage,base_kind,rolled_kind,base_samples,rolled_samples\n",
        );
        let mut count = 0;
        let mut regions = [[0usize; 3]; 2];
        let mut depths = [(f32::INFINITY, f32::NEG_INFINITY); 2];
        for i in 0..n {
            mask[4 * i + 3] = 255;
            let delta = step(&shots[0].rgba, &shots[1].rgba, i);
            if delta <= 2 {
                continue;
            }
            count += 1;
            mask[4 * i..4 * i + 3].copy_from_slice(&[255, 40, 40]);
            let a = f32::from_bits(shots[0].surface[i][2]);
            let b = f32::from_bits(shots[1].surface[i][2]);
            let ground = |arm: usize, depth: f32| {
                let shift = if arm == 0 { [0.0; 3] } else { [13.0, 0.0, 7.0] };
                let v = camera(view, shift).view(PIC);
                let q = [(i % PIC.0 as usize) as f32 + 0.5, (i / PIC.0 as usize) as f32 + 0.5];
                let (o, d) = v.rays.at(q);
                let along: f32 = (0..3).map(|a| d[a] * v.forward[a]).sum();
                let point = std::array::from_fn(|a| o[a] + d[a] * depth / along.max(1e-6));
                super::super::super::sky::ground_haze_distance(point, v.eye)
            };
            for (arm, depth) in [a, b].into_iter().enumerate() {
                let distance = ground(arm, depth);
                if kind(shots[arm].surface[i]) != 0 {
                    depths[arm].0 = depths[arm].0.min(depth);
                    depths[arm].1 = depths[arm].1.max(depth);
                    regions[arm][if distance <= start {
                        0
                    } else if distance < full {
                        1
                    } else {
                        2
                    }] += 1;
                }
            }
            let coverage = |arm, d| {
                if haze {
                    super::super::super::sky::full_haze_coverage(ground(arm, d), start, full, haze_curve)
                } else {
                    0.0
                }
            };
            let range = i * samples as usize..(i + 1) * samples as usize;
            writeln!(
                csv,
                "{},{},{delta},{a},{b},{},{},{},{},\"{}\",\"{}\"",
                i % PIC.0 as usize,
                i / PIC.0 as usize,
                coverage(0, a),
                coverage(1, b),
                kind(shots[0].surface[i]),
                kind(shots[1].surface[i]),
                samples_text(&raster[0][range.clone()]),
                samples_text(&raster[1][range])
            )
            .unwrap();
        }
        png(&out.join(format!("{name}-diff.png")), &mask);
        std::fs::write(out.join(format!("{name}-pixels.csv")), csv).unwrap();
        writeln!(summary, "{name}: {count}/{n} pixels past 2 sRGB steps").unwrap();
        writeln!(
            summary,
            "  differing non-sky surface depths: {depths:?}; clear/ramp/full counts: {regions:?}"
        )
        .unwrap();
        if name == "unculled" {
            for arm in 0..2 {
                let changed = (0..n)
                    .filter(|&i| step(&original[arm].rgba, &shots[arm].rgba, i) != 0)
                    .count();
                writeln!(
                    summary,
                    "cull on/off arm {arm}: {changed}/{n} pixels changed at all"
                )
                .unwrap();
            }
        }
        if name == "default" {
            original = shots;
        }
    }
    rig.no_errors();
    eprintln!("{summary}");
    std::fs::write(out.join("summary.txt"), summary).unwrap();
}
