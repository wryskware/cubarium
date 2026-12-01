//! Exercise the shipped argument finalizer and index function without shading a world.
use super::*;

#[test]
fn plant_dispatch_visits_every_stored_job_once_across_rows_and_capacity() {
    let gpu = Gpu::open().expect("plant dispatch coverage requires the lab GPU");
    let source = include_str!("../../../../shaders/rcore_plant.wgsl");
    let declarations = source
        .split("struct PlantJobHead")
        .nth(1)
        .unwrap()
        .split("// Per pixel:")
        .next()
        .unwrap();
    let dispatch = source
        .split("// Finalize after")
        .nth(1)
        .unwrap()
        .split("@compute @workgroup_size(64)")
        .next()
        .unwrap();
    let source = format!(
        "struct PlantJobHead{}\n// Finalize after{}\n{}",
        declarations.replace("@group(3) @binding(19)", "@group(0) @binding(0)"),
        dispatch,
        r#"
        // The finalizer tallies the jobs it listed for the counted frame; this harness has no
        // counter buffer, so the tally stands in as a no-op.
        const PL_N_JOBS_LISTED = 0u;
        fn plantTally(i: u32, k: u32) {}
        @group(0) @binding(1) var<storage, read_write> visits: array<atomic<u32>>;
        @compute @workgroup_size(64)
        fn visit(@builtin(global_invocation_id) gid: vec3<u32>, @builtin(num_workgroups) groups: vec3<u32>) {
            let index = plantJobIndex(gid, groups);
            if (index < min(atomicLoad(&plantJobs.head.count), arrayLength(&plantJobs.job))) {
                atomicAdd(&visits[index], 1u);
            }
        }
        "#,
    );
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("plant dispatch coverage"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let entry = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: false },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    let layout = gpu
        .device
        .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[entry(0), entry(1)],
        });
    let pipeline_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
    let pipeline = |entry_point| {
        gpu.device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            })
    };
    let args_pipeline = pipeline("rcPlantArgs");
    let visit_pipeline = pipeline("visit");
    // One job beyond a complete dispatch row, including a partial final workgroup.
    let capacity = 65535u32 * 64 + 1;
    use wgpu::BufferUsages as U;
    let buffer = |size, usage| {
        gpu.buffer(&wgpu::BufferDescriptor {
            label: None,
            size,
            usage,
            mapped_at_creation: false,
        })
    };
    // RF-PLANT-COST: a job is 16 bytes (`PlantJob { a: vec4<u32> }`).
    let jobs = buffer(
        16 + 16 * u64::from(capacity),
        U::STORAGE | U::COPY_SRC | U::COPY_DST,
    );
    let args = buffer(16, U::INDIRECT | U::COPY_DST);
    let visits = buffer(
        4 * u64::from(capacity),
        U::STORAGE | U::COPY_SRC | U::COPY_DST,
    );
    let read = buffer(16 + 4 * u64::from(capacity), U::MAP_READ | U::COPY_DST);
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: jobs.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: visits.as_entire_binding(),
            },
        ],
    });
    for count in [0, 1, 65, capacity - 1, capacity, capacity + 17, 0] {
        gpu.queue
            .write_buffer(&jobs, 0, bytemuck::cast_slice(&[99u32, 99, 99, count]));
        let mut encoder = gpu.encoder("plant dispatch coverage");
        encoder.clear_buffer(&visits, 0, None);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&args_pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&jobs, 0, &args, 0, 16);
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&visit_pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups_indirect(&args, 0);
        }
        encoder.copy_buffer_to_buffer(&jobs, 0, &read, 0, 16);
        encoder.copy_buffer_to_buffer(&visits, 0, &read, 16, 4 * u64::from(capacity));
        map_read(&gpu, encoder, &read, |bytes| {
            let words: Vec<u32> = bytes
                .chunks_exact(4)
                .map(bytemuck::pod_read_unaligned)
                .collect();
            eprintln!(
                "plant dispatch requested {count}, capacity {capacity}, args {:?}",
                &words[..3]
            );
            assert!(words[0] <= 65535 && words[1] <= 65535 && words[2] == 1);
            assert_eq!(words[3], count);
            for (i, &visits) in words[4..].iter().enumerate() {
                assert_eq!(
                    visits,
                    u32::from(i < count.min(capacity) as usize),
                    "count {count}, job {i}"
                );
            }
        });
    }
}

/// RF-PLANT-COST: a job carries the light a texel sends the bloom in one shared-exponent word
/// (`plantPackLight`, `plantUnpackLight`). Each channel comes back within one shared step
/// (the largest channel's power of two over 2^8; one, not a half, as a largest channel that
/// rounds up to 512 moves the exponent up one and the step with it); nothing is
/// negative; zero is zero; a power of two and its halves are exact; past the largest (65408)
/// it clamps there.
#[test]
fn the_bloom_light_survives_its_job_word_within_its_shared_step() {
    let Ok(gpu) = Gpu::open() else { return };
    let source = include_str!("../../../../shaders/rcore_plant.wgsl");
    let start = source.find("fn plantPackLight(").expect("plantPackLight");
    let unpack = source.find("fn plantUnpackLight(").expect("plantUnpackLight");
    let end = unpack + source[unpack..].find("\n}\n").expect("its end") + 3;
    let source = format!(
        "{}\n{}",
        &source[start..end],
        r#"
        @group(0) @binding(0) var<storage, read_write> io: array<vec4<f32>>;
        @compute @workgroup_size(64)
        fn roundTrip(@builtin(global_invocation_id) gid: vec3<u32>) {
            if (gid.x >= arrayLength(&io)) { return; }
            io[gid.x] = vec4(plantUnpackLight(plantPackLight(io[gid.x].xyz)), 0.0);
        }
        "#
    );
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("plant light round trip"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("plant light round trip"),
        layout: None,
        module: &module,
        entry_point: Some("roundTrip"),
        compilation_options: Default::default(),
        cache: None,
    });
    let cases: Vec<[f32; 4]> = vec![
        [0.0, 0.0, 0.0, 0.0],
        [0.125, 0.25, 0.5, 0.0],
        [1.0, 0.5, 0.25, 0.0],
        [0.8, 0.5, 0.2, 0.0],
        [3.7, 0.01, 0.0, 0.0],
        [0.002, 0.0031, 0.0007, 0.0],
        [12.5, 40.0, 7.25, 0.0],
        [0.999, 0.999, 0.999, 0.0],
        [-1.0, 0.3, 0.2, 0.0],
        [1.0e6, 2.0, 0.0, 0.0],
    ];
    use wgpu::BufferUsages as U;
    let bytes = (cases.len() * 16) as u64;
    let io = gpu.buffer(&wgpu::BufferDescriptor { label: None, size: bytes, usage: U::STORAGE | U::COPY_DST | U::COPY_SRC, mapped_at_creation: false });
    let read = gpu.buffer(&wgpu::BufferDescriptor { label: None, size: bytes, usage: U::MAP_READ | U::COPY_DST, mapped_at_creation: false });
    gpu.queue.write_buffer(&io, 0, bytemuck::cast_slice(&cases));
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry { binding: 0, resource: io.as_entire_binding() }],
    });
    let mut encoder = gpu.encoder("plant light round trip");
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&io, 0, &read, 0, bytes);
    let out: Vec<[f32; 4]> = map_read(&gpu, encoder, &read, |b| bytemuck::cast_slice(b).to_vec());
    const MAX: f32 = 65408.0;
    for (case, got) in cases.iter().zip(&out) {
        let want = case.map(|c| c.clamp(0.0, MAX));
        let top = want[0].max(want[1]).max(want[2]);
        // The shared step: the largest channel's power of two over 2^8 (9-bit mantissas).
        let step = if top > 0.0 { 2f32.powf(top.log2().floor() - 8.0) } else { 0.0 };
        for k in 0..3 {
            assert!(got[k] >= 0.0, "{case:?}: channel {k} came back negative: {got:?}");
            assert!(
                (got[k] - want[k]).abs() <= step + 1e-12,
                "{case:?}: channel {k} came back {} for {} (step {step})",
                got[k],
                want[k]
            );
        }
    }
    assert_eq!(&out[0][..3], &[0.0; 3], "zero light is zero");
    assert_eq!(&out[1][..3], &[0.125, 0.25, 0.5], "powers of two are exact");
    assert_eq!(out[9][0], MAX, "light past the word's range clamps to its largest");
}
