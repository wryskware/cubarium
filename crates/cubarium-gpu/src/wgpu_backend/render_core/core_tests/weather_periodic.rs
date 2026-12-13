//! Exercise the production WGSL sampling functions, not a CPU copy of their equations.
use super::*;
use wgpu::BufferUsages as Usage;

fn function(source: &str, name: &str) -> String {
    let start = source.find(&format!("fn {name}(")).expect(name);
    let mut depth = 0;
    let open = start + source[start..].find('{').unwrap();
    for (i, c) in source[open..].char_indices() {
        if c == '{' {
            depth += 1;
        }
        if c == '}' {
            depth -= 1;
            if depth == 0 {
                return source[start..open + i + 1].to_string();
            }
        }
    }
    panic!("unterminated {name}")
}

fn source() -> String {
    let world = include_str!("../../../../shaders/world.wgsl");
    let voxel = include_str!("../../../../shaders/voxel.wgsl");
    let sky = include_str!("../../../../shaders/rcore_sky.wgsl");
    let mut s = String::from(
        r#"
        const W = 64; const D = 48; const S = 10;
        override WRAP_Z: bool = false;
        struct Weather { cloudK: vec4<f32> }
        struct Sky { right: vec4<f32>, k: vec4<f32> }
        var<private> u: Weather;
        var<private> sk: Sky;
        @group(0) @binding(0) var<storage, read_write> samples: array<vec4<f32>>;
    "#,
    );
    // Constants come straight from the production blocks too.
    s.push_str(
        &voxel[voxel.find("const CLOUD_FREQ:").unwrap()..voxel.find("fn cloudFbm(").unwrap()],
    );
    s.push_str(
        &voxel[voxel.find("const RAIN_DEPTH =").unwrap()
            ..voxel.find("// Against a sky brighter").unwrap()],
    );
    for (text, names) in [
        (world, vec!["wrapMod"]),
        (include_str!("../../../../shaders/cell_hash.wgsl"), vec!["cellHash"]),
        (
            voxel,
            vec![
                "wrapI",
                "hash01",
                "vnoise",
                "vnoiseZ",
                "cloudFbm",
                "cloudNoise",
                "wxTime",
                "wholeIn3600",
            ],
        ),
        (sky, vec!["skPxScale", "skOver", "skRainStreak", "skRainAt"]),
    ] {
        for name in names {
            s.push_str(&function(text, name));
            s.push('\n');
        }
    }
    s.push_str(
        r#"
        @compute @workgroup_size(8, 8)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {
            if (g.x >= 64u || g.y >= 48u) { return; }
            u.cloudK = vec4(0.8, 7.25, 0.5, 123.0);
            sk.right = vec4(0.8, 0.0, -0.6, 1.0);
            sk.k = vec4(1.0);
            var p = vec3(f32(g.x) + 0.25, 17.25, f32(g.y) + 0.25);
            if (g.z == 1u) { p.x += f32(W); }
            if (g.z == 2u) { p.z -= f32(D); }
            // A field translated by (13,-7), then sampled at the rolled index.
            if (g.z == 3u) { p -= vec3(13.0, 0.0, -7.0); }
            let cloud = cloudNoise(vec2(p.x + u.cloudK.y, p.z * CLOUD_FLAT));
            let rain = vec3(skRainAt(p, 1.0, 0, 0), skRainAt(p, 1.0, 1, 1), skRainAt(p, 1.0, 2, 2));
            samples[(g.z * 48u + g.y) * 64u + g.x] = vec4(cloud, rain);
        }
    "#,
    );
    s
}

#[test]
fn weather_probe_shader_validates_with_both_topologies() {
    crate::wgpu_backend::shader::assert_wrap_specialises(&source());
}

fn periodic_samples<T: bytemuck::Pod>(
    gpu: &Gpu,
    source: String,
    constants: &[(&str, f64)],
    [x, y, z]: [u32; 3],
    samples: &mut [T],
) {
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("periodic samples"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("periodic samples"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            cache: None,
        });
    let bytes = std::mem::size_of_val(samples) as u64;
    let buffer = |usage| {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    let out = buffer(Usage::STORAGE | Usage::COPY_SRC | Usage::COPY_DST);
    gpu.queue
        .write_buffer(&out, 0, bytemuck::cast_slice(samples));
    let read = buffer(Usage::COPY_DST | Usage::MAP_READ);
    let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: out.as_entire_binding(),
        }],
    });
    let mut encoder = gpu.encoder("periodic samples");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(x, y, z);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
    map_read(gpu, encoder, &read, |b| {
        bytemuck::cast_slice_mut(samples).copy_from_slice(b)
    });
    assert!(gpu.take_errors().is_empty());
}

#[test]
fn wrap_mod_matches_euclidean_remainder() {
    let Ok(gpu) = Gpu::open() else {
        eprintln!("Skipping wrapMod probe without a GPU");
        return;
    };
    // Keep both operands dynamic. A driver once mapped -1 to 255 on a 640-cell ring.
    let mut shader = function(include_str!("../../../../shaders/world.wgsl"), "wrapMod");
    shader.push_str(
        r#"
        struct Case { cell: i32, width: i32, result: i32 }
        @group(0) @binding(0) var<storage, read_write> cases: array<Case>;
        @compute @workgroup_size(1)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {
            let row = cases[g.x];
            cases[g.x].result = wrapMod(row.cell, row.width);
        }
        "#,
    );
    let mut cases = Vec::new();
    for width in [1, 32, 40, 97, 512, 640] {
        for lap in [-7, -1, 0, 1, 7] {
            for offset in -1..=1 {
                cases.push([lap * width + offset, width, -1]);
            }
        }
        cases.push([i32::MIN, width, -1]);
        cases.push([i32::MAX, width, -1]);
    }
    let mut results = cases.clone();
    periodic_samples(&gpu, shader, &[], [cases.len() as u32, 1, 1], &mut results);
    for ([cell, width, _], [_, _, result]) in cases.into_iter().zip(results) {
        assert_eq!(result, cell.rem_euclid(width), "wrapMod({cell}, {width})");
    }
}

#[test]
fn torus_weather_samples_repeat_and_roll_across_both_seams() {
    let Ok(gpu) = Gpu::open() else { return };
    let mut values = vec![[0.0_f32; 4]; 64 * 48 * 4];
    periodic_samples(&gpu, source(), &[("WRAP_Z", 1.0)], [8, 6, 4], &mut values);
    for z in 0..48usize {
        for x in 0..64usize {
            let a = values[z * 64 + x];
            let rolled = ((z as i32 - 7).rem_euclid(48) as usize) * 64 + (x + 13) % 64;
            for b in [
                values[3072 + z * 64 + x],
                values[6144 + z * 64 + x],
                values[9216 + rolled],
            ] {
                for c in 0..4 {
                    assert!(
                        (a[c] - b[c]).abs() < 2e-4,
                        "({x},{z}) component {c}: {a:?} vs {b:?}"
                    );
                }
            }
        }
    }
    assert!(
        values[..3072].iter().any(|v| v[0] != values[0][0]),
        "cloud fixture is constant"
    );
    for c in 1..4 {
        assert!(
            values[..3072].iter().any(|v| v[c] > 0.0),
            "rain mode {} not sampled",
            c - 1
        );
    }
}
