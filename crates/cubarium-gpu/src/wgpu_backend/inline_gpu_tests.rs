//! SHADER-INLINE, on the device: the interpreter cases of `inline_tests`, as compute shaders
//! writing `run(n)` for 128 values of `n`, built once from the WGSL and once from the
//! inlined naga module (`ShaderSource::Naga`, the path the renderer uses), must write the
//! same words. Also the walk's own fragment modules are accepted by the device when inlined.
//! GPU tests: run through labd on the 5090; skip where no device opens.
#![forbid(unsafe_code)]

use super::inline::inline_calls;
use super::inline_tests as cases;
use super::*;
use std::time::Duration;

fn gpu() -> Option<Gpu> {
    match Gpu::open() {
        Ok(gpu) => Some(gpu),
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            None
        }
    }
}

const N: u32 = 128;

fn compute_source(body: &str) -> String {
    format!(
        "{body}\n@group(0) @binding(0) var<storage, read_write> out: array<i32>;\n\
         @compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id: vec3<u32>) {{\n\
         out[id.x] = run(i32(id.x) - 40);\n}}\n"
    )
}

fn results(gpu: &Gpu, source: wgpu::ShaderSource<'_>) -> Vec<u8> {
    let module = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("inline test"),
            source,
        });
    let pipeline = gpu
        .device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("inline test"),
            layout: None,
            module: &module,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
    let size = u64::from(N) * 4;
    let storage = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("inline test out"),
        size,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("inline test read"),
        size,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[wgpu::BindGroupEntry {
            binding: 0,
            resource: storage.as_entire_binding(),
        }],
    });
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    {
        let mut pass = encoder.begin_compute_pass(&Default::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(N / 64, 1, 1);
    }
    encoder.copy_buffer_to_buffer(&storage, 0, &read, 0, size);
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(Duration::from_secs(20)),
        })
        .expect("the read-back finished");
    let out = slice.get_mapped_range().expect("mapped").to_vec();
    read.unmap();
    out
}

#[test]
fn inlined_compute_shaders_write_what_the_wgsl_does() {
    let Some(gpu) = gpu() else { return };
    for (name, body, keep) in [
        (
            "early return in loops",
            cases::EARLY_RETURN_IN_LOOP,
            &[][..],
        ),
        ("pointer arguments", cases::POINTER_ARGUMENTS, &[][..]),
        (
            "nested calls in a loop",
            cases::NESTED_CALLS_IN_A_LOOP,
            &[][..],
        ),
        ("a kept function", cases::KEPT_FUNCTION, &["helper"][..]),
    ] {
        let source = compute_source(body);
        let module = naga::front::wgsl::parse_str(&source).unwrap();
        let (inlined, _, _) =
            inline_calls(&module, keep).unwrap_or_else(|e| panic!("{name}: {e:#}"));
        let got = results(
            &gpu,
            wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(inlined)),
        );
        // What the original computes, on the interpreter: every fixture has it.
        let want: Vec<u8> = (0..N as i32)
            .flat_map(|id| cases::run_i32(&cases::module_with(body), id - 40).to_le_bytes())
            .collect();
        assert_eq!(got, want, "{name}: inlined on the device vs the original interpreted");
        // And the WGSL as written on the device, where naga can write it: naga 30's SPIR-V
        // writer panics on a pointer to an array element passed as a call argument (the
        // pointer-argument fixture's `bump(&a[i], 2)`; `Expression [17] is not cached!`), so
        // that fixture's WGSL never reaches the device. Its inlined module has no such call.
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::all(),
        )
        .validate(&module)
        .unwrap();
        let writable = super::inline::write_spirv(
            &module,
            &info,
            &Default::default(),
            &super::inline::spirv_options(true),
        );
        match writable {
            Ok(_) => {
                let wgsl = results(&gpu, wgpu::ShaderSource::Wgsl(source.as_str().into()));
                assert_eq!(got, wgsl, "{name}: inlined vs the WGSL, both on the device");
            }
            Err(e) => eprintln!("{name}: the WGSL as written is not built ({e:#})"),
        }
        assert!(
            gpu.take_errors().is_empty(),
            "{name}: {:?}",
            gpu.take_errors()
        );
    }
}

#[test]
fn the_walks_fragment_modules_are_accepted_inlined() {
    let Some(gpu) = gpu() else { return };
    for keep in [
        &[][..],
        &[
            "glyphFrontAt",
            "glyphCapAt",
            "vineDraw",
            "shadeFront",
            "shadeTop",
        ][..],
    ] {
        for shader in [
            shader::Shader::Voxel,
            shader::Shader::Weather,
            shader::Shader::PlantShade,
            shader::Shader::FigureFragment,
        ] {
            // As the renderer builds it: specialised (the default switches), then inlined; with
            // no overrides left, wgpu-hal writes its SPIR-V and the driver takes it here.
            let module = naga::front::wgsl::parse_str(shader.runtime_source()).unwrap();
            let constants = shader::constants(&module, shader::Specialization::default())
                .into_iter()
                .collect();
            let specialised = super::inline::specialize(&module, &constants).unwrap();
            let (inlined, _, _) = inline_calls(&specialised, keep).unwrap();
            let _module = gpu
                .device
                .create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(shader.name()),
                    source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(inlined)),
                });
            assert!(
                gpu.take_errors().is_empty(),
                "{} keep {keep:?}: {:?}",
                shader.name(),
                gpu.take_errors()
            );
        }
    }
}
