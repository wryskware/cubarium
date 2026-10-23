//! WGPU-WALK-GAP: write the SPIR-V that wgpu's Vulkan backend hands the driver for one
//! shader and one specialization, under wgpu-hal 30's own naga options (bounds checks:
//! index Restrict, buffer and image Unchecked as on a robustness2 device; loop bounding and
//! integer division checks on), and the same module with each check off, for comparing
//! against the ash renderer's glslc output (`spirv-dis`, `spirv-opt`). CPU only.
//!
//!   cargo run -p cubarium-gpu --example walk_spirv -- <out dir> [spec bits, e.g. 111011000011] [shader] [composed.wgsl]
//!   cargo run -p cubarium-gpu --example walk_spirv -- --roundtrip <in.spv> <out.spv>
//!   cargo run -p cubarium-gpu --example walk_spirv -- --dump <dir> <spec bits> <shader>...
//!
//! `--roundtrip` does what `wgpu::ShaderSource::SpirV` does to a module (naga's SPIR-V front
//! end with wgpu's options, validation) and writes it back out under wgpu-hal's options, so a
//! module optimised offline (`spirv-opt`) can be checked to survive the safe SPIR-V path and
//! its function and loop counts read.
#![forbid(unsafe_code)]

use anyhow::{Context, Result, anyhow};
use cubarium_gpu::wgpu_backend::shader::{self, Shader, Specialization};
use naga::back::spv;
use naga::proc::{BoundsCheckPolicies, BoundsCheckPolicy};

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1).peekable();
    if args.peek().map(String::as_str) == Some("--roundtrip") {
        args.next();
        let input = args.next().context("input .spv")?;
        let output = args.next().context("output .spv")?;
        return roundtrip(&input, &output);
    }
    if args.peek().map(String::as_str) == Some("--dump") {
        // `--dump <dir> <spec bits> <shader>...`: the app's `CUBARIUM_WALK_SPV_DUMP` files
        // (naga's SPIR-V, overrides resolved, no checks, with names), written without a GPU.
        args.next();
        let dir = args.next().context("dump dir")?;
        let bits = args.next().context("spec bits")?;
        let mut spec = Specialization([false; 12]);
        for (i, c) in bits.chars().enumerate().take(12) {
            spec.0[i] = c == '1';
        }
        std::fs::create_dir_all(&dir)?;
        for which in args {
            let shader = shader::ALL
                .into_iter()
                .find(|s| s.name() == format!("{which}.frag") || s.name() == which)
                .ok_or_else(|| anyhow!("no shader {which}"))?;
            shader::dump_spirv(shader, spec, std::path::Path::new(&dir));
        }
        return Ok(());
    }
    let out = std::path::PathBuf::from(args.next().context("out dir")?);
    let bits = args.next().unwrap_or_else(|| "111011000011".into());
    let which = args.next().unwrap_or_else(|| "voxel".into());
    let shader = shader::ALL
        .into_iter()
        .find(|s| s.name() == format!("{which}.frag") || s.name() == which)
        .ok_or_else(|| anyhow!("no shader {which}"))?;
    let mut spec = Specialization([false; 12]);
    for (i, c) in bits.chars().enumerate().take(12) {
        spec.0[i] = c == '1';
    }
    std::fs::create_dir_all(&out)?;
    // A fourth argument names a composed WGSL file (another commit's shader) to use instead.
    let other = args.next().map(std::fs::read_to_string).transpose()?;
    let source = other.as_deref().unwrap_or_else(|| shader.runtime_source());
    std::fs::write(out.join(format!("{which}.wgsl")), source)?;
    let module = naga::front::wgsl::parse_str(source).map_err(|e| anyhow!(e.emit_to_string(source)))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| anyhow!("{e:?}"))?;
    let constants: naga::back::PipelineConstants = shader::constants(&module, spec).into_iter().collect();
    let (module, info) = naga::back::pipeline_constants::process_overrides(&module, &info, None, &constants)
        .map_err(|e| anyhow!("{e:?}"))?;
    let stage = match shader {
        Shader::SpriteVertex | Shader::Fullscreen | Shader::FigureVertex | Shader::CompositeVertex
        | Shader::FigureSunVertex | Shader::PlantVertex => naga::ShaderStage::Vertex,
        _ => naga::ShaderStage::Fragment,
    };
    let unchecked = BoundsCheckPolicies {
        index: BoundsCheckPolicy::Unchecked,
        buffer: BoundsCheckPolicy::Unchecked,
        image_load: BoundsCheckPolicy::Unchecked,
        binding_array: BoundsCheckPolicy::Unchecked,
    };
    let wgpu_policies = BoundsCheckPolicies { index: BoundsCheckPolicy::Restrict, ..unchecked };
    // (name, policies, loop bounding, int div checks)
    let variants = [
        ("wgpu", wgpu_policies, true, true),
        ("nolb", wgpu_policies, false, true),
        ("noidx", unchecked, true, true),
        ("nodiv", wgpu_policies, true, false),
        ("none", unchecked, false, false),
    ];
    for (name, policies, loop_bound, div) in variants {
        let mut flags = spv::WriterFlags::empty();
        flags.set(spv::WriterFlags::LABEL_VARYINGS, true);
        flags.set(spv::WriterFlags::FORCE_POINT_SIZE, true);
        let options = spv::Options {
            lang_version: (1, 6),
            flags,
            bounds_check_policies: policies,
            force_loop_bounding: loop_bound,
            emit_int_div_checks: div,
            ..spv::Options::default()
        };
        let pipeline = spv::PipelineOptions { entry_point: "main".into(), shader_stage: stage };
        let words = spv::write_vec(&module, &info, &options, Some(&pipeline)).map_err(|e| anyhow!("{e:?}"))?;
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        std::fs::write(out.join(format!("{which}-{name}.spv")), bytes)?;
        println!("{which}-{name}.spv: {} words", words.len());
    }
    Ok(())
}

fn roundtrip(input: &str, output: &str) -> Result<()> {
    let bytes = std::fs::read(input)?;
    let options = naga::front::spv::Options {
        adjust_coordinate_space: false,
        strict_capabilities: true,
        block_ctx_dump_prefix: None,
    };
    let module = naga::front::spv::parse_u8_slice(&bytes, &options).map_err(|e| anyhow!("{input}: {e:?}"))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .map_err(|e| anyhow!("{input}: {e:?}"))?;
    let stage = module.entry_points.first().map(|e| e.stage).context("no entry point")?;
    let mut flags = spv::WriterFlags::empty();
    flags.set(spv::WriterFlags::LABEL_VARYINGS, true);
    flags.set(spv::WriterFlags::FORCE_POINT_SIZE, true);
    let spv_options = spv::Options {
        lang_version: (1, 6),
        flags,
        bounds_check_policies: BoundsCheckPolicies {
            index: BoundsCheckPolicy::Restrict,
            buffer: BoundsCheckPolicy::Unchecked,
            image_load: BoundsCheckPolicy::Unchecked,
            binding_array: BoundsCheckPolicy::Unchecked,
        },
        force_loop_bounding: true,
        emit_int_div_checks: true,
        ..spv::Options::default()
    };
    let pipeline = spv::PipelineOptions { entry_point: "main".into(), shader_stage: stage };
    let words = spv::write_vec(&module, &info, &spv_options, Some(&pipeline)).map_err(|e| anyhow!("{e:?}"))?;
    let out: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(output, out)?;
    println!(
        "{output}: {} words, {} functions, {} overrides",
        words.len(),
        module.functions.len() + module.entry_points.len(),
        module.overrides.len()
    );
    Ok(())
}
