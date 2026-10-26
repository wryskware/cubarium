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
    let jobs = buffer(
        16 + 32 * u64::from(capacity),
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
