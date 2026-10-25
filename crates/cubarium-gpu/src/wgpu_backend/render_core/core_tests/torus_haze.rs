//! Compare the production WGSL functions with the Rust law on hand-built distances.
use super::super::sky::{full_haze_coverage, ground_haze_distance, torus_haze_depths};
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
    // Three vec4s: curve/rule, drawn point, eye. Translations, quadrants and
    // altitudes catch accidental view-depth, wrap-aware or full-3D distances.
    let mut cases: Vec<[[f32; 4]; 3]> = Vec::new();
    for eye in [[0.0; 3], [21.0, 4096.0, -37.0]] {
        for enabled in [false, true] {
            let (start, full) = torus_haze_depths(true, (64, 16, 32), enabled, 0.7, 0.3);
            for rule in [0.0, 1.0] {
                for distance in [0.0, start - 0.01, start, start + 4.8, full, full + 1.0, 1e6] {
                    for (dx, dz) in [(1.0, 0.0), (0.0, -1.0), (-0.6, 0.8)] {
                        for height in [-100.0, 4096.0] {
                            for curve in [1.0, 2.0, 1.5] {
                                cases.push([
                                    [distance, start, full, rule],
                                    [eye[0] + dx * distance, height, eye[2] + dz * distance, curve],
                                    [eye[0], eye[1], eye[2], 0.0],
                                ]);
                            }
                        }
                    }
                }
            }
        }
    }
    let mut source = String::from(
        r#"
        override WRAP_Z: bool = true;
        override HAZE_ON: bool = true;
        const D = 24;
        const SKY_DEPTH = 1e30;
        struct Camera { haze: vec4<f32> }
        struct World { knobs: vec4<f32> }
        var<private> cam: Camera;
        var<private> u: World;
        var<private> RC_DEPTH: f32;
        struct Case { curve: vec4<f32>, point: vec4<f32>, eye: vec4<f32> }
        @group(0) @binding(0) var<storage, read> cases: array<Case>;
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
            &["rcHaze", "rcGroundDistance", "rcGroundExit", "rcFullHaze"][..],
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
            let row = cases[g.x];
            let c = row.curve;
            cam.haze = vec4(c.y, select(c.w, row.point.w, WRAP_Z), c.z, 0.0);
            u.knobs = vec4(0.6, 0.0, 0.0, 0.0);
            RC_DEPTH = c.x;
            out[2u * g.x] = vec4(rcFullHaze(rcGroundDistance(row.point.xyz, row.eye.xyz)), rcHaze(12.0), skHazeAt(12.0), pHaze(vec3(0.0, 0.0, 12.0), c.x));
            let eye = row.eye.xyz;
            out[2u * g.x + 1u] = vec4(
                rcGroundExit(eye + vec3(-2.0, 100.0, 0.0), vec3(1.0, 0.0, 0.0), eye, c.z),
                rcGroundExit(eye, vec3(0.0, -1.0, 0.0), eye, c.z),
                rcGroundExit(eye + vec3(c.z + 1.0, 100.0, 0.0), vec3(0.0, -1.0, 0.0), eye, c.z),
                rcGroundExit(eye, normalize(vec3(3.0, -12.0, 4.0)), eye, c.z));
        }
    "#);
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("torus haze contract"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let bytes = (cases.len() * 32) as u64;
    let buffer = |usage| {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: None,
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    let inputs = gpu.buffer(&wgpu::BufferDescriptor {
        label: None, size: (cases.len() * 48) as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST, mapped_at_creation: false,
    });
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
        for (row, result) in cases.iter().zip(values.chunks_exact(2)) {
            let got = result[0];
            let c = row[0];
            let exits = result[1];
            assert!((exits[0] - (c[2] + 2.0)).abs() < 1e-4, "parallel ray cylinder exit");
            assert_eq!(exits[1], 1e30, "vertical ray inside cylinder must keep its full reach");
            assert_eq!(exits[2], 0.0, "vertical ray outside cylinder is fully hazed");
            assert!((exits[3] - c[2] * 13.0 / 5.0).abs() < 1e-4, "pitched ray cylinder exit");
            let point = [row[1][0], row[1][1], row[1][2]];
            let eye = [row[2][0], row[2][1], row[2][2]];
            let want = if wrap && on {
                full_haze_coverage(ground_haze_distance(point, eye), c[1], c[2], row[1][3])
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
