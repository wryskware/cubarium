//! Compare the production WGSL functions with the Rust law on hand-built distances.
use super::super::sky::{full_haze_coverage, torus_haze_depths};
use super::*;

fn function(source: &str, name: &str) -> String {
    let start = source.find(&format!("fn {name}(")).expect(name);
    let open = start + source[start..].find('{').unwrap();
    let mut depth = 0;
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

#[test]
fn torus_haze_shader_matches_rust_and_all_base_haze_paths_are_zero() {
    let gpu = Gpu::open().expect("labd GPU lane must provide an adapter");
    let mut cases: Vec<[f32; 4]> = Vec::new();
    for focus in [2.0, 77.0, ZOOM_MAX] {
        for enabled in [false, true] {
            let (start, full) = torus_haze_depths(true, (64, 16, 32), enabled, 0.7, 0.3, focus);
            for rule in [0.0, 1.0] {
                for depth in [
                    0.0,
                    focus - 1.0,
                    focus,
                    start - 0.01,
                    start,
                    start + 4.8,
                    full,
                    full + 1.0,
                    1e6,
                ] {
                    cases.push([depth, start, full, rule]);
                }
            }
        }
    }
    let mut source = String::from(
        r#"
        override WRAP_Z: bool = true;
        override HAZE_ON: bool = true;
        const D = 24;
        struct Camera { haze: vec4<f32> }
        struct World { knobs: vec4<f32> }
        var<private> cam: Camera;
        var<private> u: World;
        var<private> RC_DEPTH: f32;
        @group(0) @binding(0) var<storage, read> cases: array<vec4<f32>>;
        @group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;
    "#,
    );
    for (text, names) in [
        (
            include_str!("../../../../shaders/world.wgsl"),
            &["hazeAt"][..],
        ),
        (
            include_str!("../../../../shaders/rcore.wgsl"),
            &["rcHaze", "rcFullHaze"][..],
        ),
        (
            include_str!("../../../../shaders/rcore_sky.wgsl"),
            &["skHazeAt"][..],
        ),
        (
            include_str!("../../../../shaders/rcore_particles.wgsl"),
            &["pHaze"][..],
        ),
    ] {
        for name in names {
            source.push_str(&function(text, name));
        }
    }
    source.push_str(r#"
        @compute @workgroup_size(1)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {
            let c = cases[g.x];
            cam.haze = vec4(c.y, c.w, c.z, 0.0);
            u.knobs = vec4(0.6, 0.0, 0.0, 0.0);
            RC_DEPTH = c.x;
            out[g.x] = vec4(rcFullHaze(c.x), rcHaze(12.0), skHazeAt(12.0), pHaze(vec3(0.0, 0.0, 12.0), c.x));
        }
    "#);
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("torus haze contract"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let bytes = (cases.len() * 16) as u64;
    let buffer = |usage| {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    let inputs = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
    gpu.queue
        .write_buffer(&inputs, 0, bytemuck::cast_slice(&cases));
    let out = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    for (wrap, on) in [(true, true), (true, false), (false, true)] {
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("torus haze contract"),
                layout: None,
                module: &module,
                entry_point: Some("main"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[
                        ("WRAP_Z", f64::from(u8::from(wrap))),
                        ("HAZE_ON", f64::from(u8::from(on))),
                    ],
                    ..Default::default()
                },
                cache: None,
            });
        let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: inputs.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: out.as_entire_binding(),
                },
            ],
        });
        let mut encoder = gpu.encoder("torus haze contract");
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(cases.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
        let values: Vec<[f32; 4]> = map_read(&gpu, encoder, &read, |b| {
            b.chunks_exact(16)
                .map(bytemuck::pod_read_unaligned)
                .collect()
        });
        for (c, got) in cases.iter().zip(values) {
            let want = if wrap && on {
                full_haze_coverage(c[0], c[1], c[2])
            } else {
                0.0
            };
            assert!(
                (got[0] - want).abs() < 2e-5,
                "{c:?}: shader {} vs Rust {want}",
                got[0]
            );
            if wrap || !on {
                assert_eq!(&got[1..], &[0.0; 3], "base haze leaked: {c:?}");
            } else {
                let by_z = 0.6 * 12.0 / 23.0;
                let distance = 0.6 * ((c[0] - c[1]) / 23.0).clamp(0.0, 1.0);
                let material = if c[3] > 0.5 { distance } else { by_z };
                for (g, w) in got[1..].iter().zip([material, by_z, material]) {
                    assert!((*g - w).abs() < 1e-6, "ring base haze changed");
                }
            }
        }
    }
    assert!(gpu.take_errors().is_empty());
}
