//! Requirement oracle: each stored job must reach lighting exactly once, dimensions must
//! fit the device, and split shading must equal single-pass shading, including overflow.
//! No dispatch-shape formula or recorded picture is used as an expectation.
#![forbid(unsafe_code)]

use super::*;
use crate::plants::{PlantMotion, PlantRec, SETTLED, pack_cell};
use std::num::NonZeroU64;

const OLD_LIMIT: u32 = 4_194_240;
const UHD_CAPACITY: u32 = 3840 * 2160;
const KEY: u32 = 0x3f00_0000;
const GUARD_JOBS: u32 = 64;

// Instrument only the scene setup and the lighting leaf. In particular, rcPlantArgs,
// rcPlantJob, its bounds check, index calculation and output store remain production WGSL.
// Keeping the synthetic key in rgb's bits makes repeated visits observable even after
// rcPlantJob has overwritten its input with its output.
fn replace_body(source: &mut String, name: &str, body: &str) {
    let signature = format!("fn {name}(");
    let start = source.find(&signature).expect("production function") + signature.len();
    let open = start + source[start..].find('{').expect("function body");
    let mut nesting = 0;
    let end = source[open..]
        .char_indices()
        .find_map(|(offset, c)| {
            match c {
                '{' => nesting += 1,
                '}' => nesting -= 1,
                _ => {}
            }
            (nesting == 0).then_some(open + offset)
        })
        .expect("closed body");
    source.replace_range(open + 1..end, body);
}

fn instrumented_source() -> String {
    let mut source = super::super::life::plant_source().expect("plant shader");
    replace_body(&mut source, "rcSetup", "");
    replace_body(
        &mut source,
        "plantTexelShade",
        r#"
        let index = inst - 0x3f000000u;
        if (inst < 0x3f000000u || index >= arrayLength(&testVisits.n)) {
            atomicAdd(&testVisits.bad, 1u);
        } else {
            atomicAdd(&testVisits.n[index], 1u);
        }
        *rgb = vec3(bitcast<f32>(inst), bitcast<f32>(texel), depth);
        RC_EMIT = vec3(0.125, 0.25, 0.5);
        return true;
    "#,
    );
    source.push_str(
        r#"
        struct TestVisits { bad: atomic<u32>, n: array<atomic<u32>> }
        @group(3) @binding(21) var<storage, read_write> testVisits: TestVisits;
    "#,
    );
    source
}

#[test]
fn independent_plant_dispatch_instrumentation_validates() {
    let module = naga::front::wgsl::parse_str(&instrumented_source()).expect("WGSL parses");
    naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .expect("instrumented production module validates");
}

fn buffer(gpu: &Gpu, bytes: u64, usage: wgpu::BufferUsages) -> wgpu::Buffer {
    gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("independent plant dispatch"),
        size: bytes,
        usage,
        mapped_at_creation: false,
    })
}

fn read_buffer<T>(gpu: &Gpu, source: &wgpu::Buffer, inspect: impl FnOnce(&[u32]) -> T) -> T {
    let readback = buffer(
        gpu,
        source.size(),
        wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
    );
    let mut encoder = gpu.encoder("independent plant dispatch readback");
    encoder.copy_buffer_to_buffer(source, 0, &readback, 0, source.size());
    map_read(gpu, encoder, &readback, |bytes| {
        inspect(bytemuck::cast_slice(bytes))
    })
}

// RF-PLANT-COST: a job is 16 bytes (`PlantJob { a }`): its input key, texel and depth, then
// its colour's f32 bits and the bloom's light in one shared-exponent word.
const JOB_WORDS: usize = 4;

fn input_job(index: u32) -> [u32; JOB_WORDS] {
    [KEY + index, 0x4000_0000 + index % 1024, 0x3f40_0000, 0xdead_beef]
}

/// The bloom's light (0.125, 0.25, 0.5) as rgb9e5 (9-bit mantissas, exponent bias 15): the
/// largest channel 0.5 = 256 x 2^-9 sets the exponent 15, so the others are 64 and 128.
const LIGHT_WORD: u32 = 64 | (128 << 9) | (256 << 18) | (15 << 27);

fn dispatch_case(count: u32, capacity: u32) {
    // These are explicitly requested GPU studies: absence of the adapter must fail, not
    // turn a required boundary into a passing skip.
    let gpu = Gpu::open().expect("GPU required for independent plant dispatch study");
    let source = instrumented_source();
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("instrumented production plant jobs"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
    let entry = |binding| {
        crate::wgpu_backend::work_count::layout_entry(binding, wgpu::ShaderStages::COMPUTE)
    };
    let layout = |entries: &[wgpu::BindGroupLayoutEntry]| {
        gpu.device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("independent plant dispatch"),
                entries,
            })
    };
    let empty = layout(&[]);
    let counts_layout = layout(&[entry(5)]);
    let jobs_layout = layout(&[entry(19), entry(21)]);
    let pipeline_layout = gpu
        .device
        .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("independent plant dispatch"),
            bind_group_layouts: &[
                Some(&empty),
                Some(&empty),
                Some(&counts_layout),
                Some(&jobs_layout),
            ],
            immediate_size: 0,
        });
    let pipeline = |name| {
        gpu.device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(name),
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some(name),
                compilation_options: Default::default(),
                cache: None,
            })
    };
    let args_pipeline = pipeline("rcPlantArgs");
    let jobs_pipeline = pipeline("rcPlantJob");
    use wgpu::BufferUsages as U;
    let job_bytes = 4 * JOB_WORDS as u64;
    let bound_bytes = 16 + u64::from(capacity) * job_bytes;
    let jobs = buffer(
        &gpu,
        bound_bytes + u64::from(GUARD_JOBS) * job_bytes,
        U::STORAGE | U::COPY_DST | U::COPY_SRC,
    );
    let visits = buffer(
        &gpu,
        4 + u64::from(capacity) * 4,
        U::STORAGE | U::COPY_DST | U::COPY_SRC,
    );
    let counts = buffer(&gpu, 128, U::STORAGE | U::COPY_DST);
    let args = buffer(&gpu, 16, U::INDIRECT | U::COPY_DST | U::COPY_SRC);
    gpu.queue
        .write_buffer(&jobs, 0, bytemuck::cast_slice(&[0u32, 0, 0, count]));
    let inputs: Vec<_> = (0..capacity + GUARD_JOBS).map(input_job).collect();
    gpu.queue
        .write_buffer(&jobs, 16, bytemuck::cast_slice(&inputs));
    drop(inputs);
    let group = |layout: &wgpu::BindGroupLayout, entries: &[wgpu::BindGroupEntry<'_>]| {
        gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("independent plant dispatch"),
            layout,
            entries,
        })
    };
    let empty_group = group(&empty, &[]);
    let counts_group = group(
        &counts_layout,
        &[wgpu::BindGroupEntry {
            binding: 5,
            resource: counts.as_entire_binding(),
        }],
    );
    let jobs_group = group(
        &jobs_layout,
        &[
            wgpu::BindGroupEntry {
                binding: 19,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &jobs,
                    offset: 0,
                    size: NonZeroU64::new(bound_bytes),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 21,
                resource: visits.as_entire_binding(),
            },
        ],
    );
    let mut encoder = gpu.encoder("independent plant dispatch args");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&args_pipeline);
        for (i, group) in [&empty_group, &empty_group, &counts_group, &jobs_group]
            .into_iter()
            .enumerate()
        {
            pass.set_bind_group(i as u32, group, &[]);
        }
        pass.dispatch_workgroups(1, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&jobs, 0, &args, 0, 16);
    gpu.queue.submit([encoder.finish()]);
    let dims = read_buffer(&gpu, &args, |words| [words[0], words[1], words[2]]);
    let limit = gpu.device.limits().max_compute_workgroups_per_dimension;
    assert!(
        dims.iter().all(|&dim| dim <= limit),
        "count={count}, capacity={capacity}: {dims:?} exceeds {limit}"
    );
    let expected = count.min(capacity);
    assert!(
        u64::from(dims[0]) * u64::from(dims[1]) * u64::from(dims[2]) * 64 >= u64::from(expected),
        "not enough invocations: {dims:?}"
    );
    let mut encoder = gpu.encoder("independent plant dispatch jobs");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&jobs_pipeline);
        for (i, group) in [&empty_group, &empty_group, &counts_group, &jobs_group]
            .into_iter()
            .enumerate()
        {
            pass.set_bind_group(i as u32, group, &[]);
        }
        pass.dispatch_workgroups_indirect(&args, 0);
    }
    gpu.queue.submit([encoder.finish()]);
    read_buffer(&gpu, &visits, |words| {
        assert_eq!(words[0], 0, "out-of-range input reached lighting");
        for (index, &visits) in words[1..].iter().enumerate() {
            assert_eq!(
                visits,
                u32::from(index < expected as usize),
                "count={count}, capacity={capacity}, job={index}: visits"
            );
        }
    });
    read_buffer(&gpu, &jobs, |words| {
        assert_eq!(words[3], count, "dispatch changed the planner's count");
        for (index, actual) in words[4..].chunks_exact(JOB_WORDS).enumerate() {
            let mut wanted = input_job(index as u32);
            if index < expected as usize {
                // The instrumented light keeps the key's bits in rgb: only the light word moves.
                wanted[3] = LIGHT_WORD;
            }
            assert_eq!(
                actual, wanted,
                "count={count}, capacity={capacity}, job={index}: output or guard"
            );
        }
    });
    assert!(gpu.take_errors().is_empty(), "GPU validation errors");
    eprintln!(
        "PASS independent plant dispatch count={count} capacity={capacity}: every stored job once; tail/guards unchanged; dimensions={dims:?} <= {limit}"
    );
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_zero() {
    dispatch_case(0, 257);
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_small_tails() {
    for count in [1, 63, 64, 65, 127, 128, 129] {
        dispatch_case(count, 257);
    }
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_exact_old_limit() {
    dispatch_case(OLD_LIMIT, OLD_LIMIT + 193);
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_first_job_over_old_limit() {
    dispatch_case(OLD_LIMIT + 1, OLD_LIMIT + 193);
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_uneven_group_and_row() {
    dispatch_case(OLD_LIMIT + 65, OLD_LIMIT + 193);
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_full_4k_capacity() {
    dispatch_case(UHD_CAPACITY, UHD_CAPACITY);
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_over_capacity() {
    // A non-aligned capacity leaves rounded-up invocations outside the binding even when
    // the argument pass correctly clamps the count. This independently tests the job guard.
    dispatch_case(257 + 97, 257);
    dispatch_case(UHD_CAPACITY + 97, UHD_CAPACITY);
}

#[test]
#[ignore = "study: run by name on a headless GPU"]
fn independent_plant_dispatch_picture_and_overflow_match_single_pass() {
    let p = VoxelParams {
        s: 8,
        plants: Some(PlantMotion {
            supersample: 4,
            ..PlantMotion::default()
        }),
        ..params()
    };
    let gpu = Gpu::open().expect("GPU required for independent plant picture study");
    let r =
        VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    let mut rig = Rig {
        gpu,
        r,
        target,
        key: 1,
    };
    let mut scene = Scene::empty().floor();
    let mut cells = Vec::new();
    for z in 4..20 {
        for x in 4..36 {
            scene.part(x, 2, z, PART_TRUNK);
            cells.push(pack_cell([x, 2, z], 0, 0.0, false, SETTLED, 0));
        }
    }
    // An asymmetric terrain shadow makes a wrong texel's colour visible in the oracle.
    for z in 8..12 {
        for x in 14..18 {
            scene.solid(x, 9, z, 2);
        }
    }
    assert!(rig.r.stage([rig.key; SLOW_PLANES], |st| {
        st.owed.mark_full();
        write_upload(
            &scene.cells,
            p.width,
            p.height,
            p.depth,
            st.owed,
            st.voxels,
            st.carried,
        );
        st.roof.fill(0);
        st.glyphs.fill(0);
        st.sky.copy_from_slice(&scene.sky);
        st.canopy.fill(0);
        st.glow.fill(0);
        st.styles[1] = VoxelStyle::new([0.7, 0.2, 0.1], [0.3, 0.6, 0.2], [0.5, 0.5, 0.1]);
        let plants = st.plants.expect("plant inputs");
        plants.cells = cells.clone();
        plants.plants = vec![PlantRec::default()];
    }));
    rig.r.force_look_for_test(crate::weather::noon(&p));
    rig.target
        .draw(&rig.gpu, &mut rig.r, ())
        .expect("upload fixture");
    let mut core = rig.core();
    core.set_counting(&rig.gpu, true);
    let look = CoreLook {
        life: true,
        water: false,
        ..plain()
    };
    // One sample, 2 x 2 with both shared and distinct texels, then 4 x 4 past the cap.
    for (samples, zoom, overflow) in [(1, 8.0, false), (2, 8.0, false), (2, 24.0, false), (4, 24.0, true)] {
        // RF-PLANT-COST: room for one job a sample, up to the cap.
        let capacity = PIC.0 * PIC.1 * super::super::life::plant_job_room(samples) as u32;
        core.cap_plant_supersample(Some(samples));
        let view = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, zoom).view(PIC);
        core.set_split_plants(false);
        let single = rig.shot(&mut core, &view, look);
        let unsplit = core.work_counts(&rig.gpu).expect("single-pass plant counts");
        core.set_split_plants(true);
        let split = rig.shot(&mut core, &view, look);
        let counted = core.work_counts(&rig.gpu).expect("split plant counts");
        let jobs = counted.plant_texels;
        assert_eq!(
            (counted.plant_pixels, counted.plant_samples, counted.plant_hidden, jobs, counted.plant_shown),
            (unsplit.plant_pixels, unsplit.plant_samples, unsplit.plant_hidden, unsplit.plant_texels, unsplit.plant_shown),
            "samples={samples}, zoom={zoom}: planning must count every pixel exactly once"
        );
        assert_eq!(counted.plant_jobs_listed, jobs);
        assert_eq!(unsplit.plant_self_lit, jobs);
        assert_eq!(counted.plant_self_lit > 0, overflow);
        assert!(jobs > 0, "fixture must show plant texels");
        assert_eq!(
            jobs > capacity,
            overflow,
            "fixture must exercise the stated capacity branch: jobs={jobs}, capacity={capacity}"
        );
        assert!(
            single.surface.iter().any(|s| kind(*s) == 2),
            "fixture must show plant surfaces"
        );
        // Both paths perform the same f32 lighting and accumulation in the same order;
        // job storage is f32, so no quantization tolerance is justified here.
        assert_eq!(
            split.rgba, single.rgba,
            "samples={samples}, overflow={overflow}: colours"
        );
        assert_eq!(
            split.surface, single.surface,
            "samples={samples}, overflow={overflow}: surfaces"
        );
        eprintln!(
            "PASS independent plant picture samples={samples} jobs={jobs} capacity={capacity} overflow={overflow}: exact single-pass colours and surfaces"
        );
    }
    rig.no_errors();
}
