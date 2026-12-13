//! FSR-NAGA spike: compile the FSR 3.1 port's WGSL to SPIR-V with naga on the CPU, the way
//! wgpu-hal's Vulkan backend does, so a naga failure reproduces without a device.
//!
//! `fsr_naga all <dir>`: assemble every FSR3 upscaler pass the probe's context creates (its flags:
//! HDR colour input, low-resolution motion vectors, FP32, no Lanczos LUT) for both resource sets
//! the probe tried, write each source to `<dir>/<set>/<pass>.wgsl`, and compile it.
//! `fsr_naga file <path.wgsl> [<expression index> <dump dir>]`: compile one file; with an index,
//! write each function's expression arena and body (naga's Debug form) to the dump dir.
use std::panic::{AssertUnwindSafe, catch_unwind};

use naga::back::spv;
use sp_fidelity::{
    blob_accessors::ffx_get_permutation_blob_by_index,
    fsr3upscaler::{FfxFsr3UpscalerPass as P, private::*},
    shaders::{FFX_WGSL_ENTRY_POINT, FfxWgslUpscalerOptions, ffx_get_upscaler_wgsl_source, ffx_get_wgsl_source},
    types::{FFX_BIND_COMPUTE_SHADER_STAGE, FfxEffect},
};

const PASSES: [(P, &str); 12] = [
    (P::PrepareInputs, "prepare_inputs"),
    (P::LumaPyramid, "luma_pyramid"),
    (P::ShadingChangePyramid, "shading_change_pyramid"),
    (P::ShadingChange, "shading_change"),
    (P::PrepareReactivity, "prepare_reactivity"),
    (P::LumaInstability, "luma_instability"),
    (P::Accumulate, "accumulate"),
    (P::AccumulateSharpen, "accumulate_sharpen"),
    (P::Rcas, "rcas"),
    (P::DebugView, "debug_view"),
    (P::GenerateReactive, "generate_reactive"),
    (P::TcrAutogenerate, "tcr_autogenerate"),
];

/// Parse, validate and write SPIR-V as wgpu-hal 30.0.1's Vulkan backend does
/// (`vulkan/device.rs` `compile_stage`: `process_overrides` for the entry point, then
/// `spv::write_vec` with the adapter's options, SPIR-V 1.6, index bounds checks restricted).
fn compile(source: &str) -> Result<Vec<u32>, String> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| format!("parse: {}", e.emit_to_string(source)))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| format!("validate: {}", e.emit_to_string(source)))?;
    // The port's entry point is `CS`; a hand-written reproduction's is its first one.
    let entry = if module.entry_points.iter().any(|e| e.name == FFX_WGSL_ENTRY_POINT) {
        FFX_WGSL_ENTRY_POINT.to_string()
    } else {
        module.entry_points[0].name.clone()
    };
    let (module, info) = naga::back::pipeline_constants::process_overrides(
        &module,
        &info,
        Some((naga::ShaderStage::Compute, &entry)),
        &Default::default(),
    )
    .map_err(|e| format!("overrides: {e}"))?;
    let options = spv::Options {
        lang_version: (1, 6),
        bounds_check_policies: naga::proc::BoundsCheckPolicies {
            index: naga::proc::BoundsCheckPolicy::Restrict,
            buffer: naga::proc::BoundsCheckPolicy::Unchecked,
            image_load: naga::proc::BoundsCheckPolicy::Unchecked,
            binding_array: naga::proc::BoundsCheckPolicy::Unchecked,
        },
        ..Default::default()
    };
    let pipeline = spv::PipelineOptions {
        shader_stage: naga::ShaderStage::Compute,
        entry_point: entry,
    };
    match catch_unwind(AssertUnwindSafe(|| spv::write_vec(&module, &info, &options, Some(&pipeline)))) {
        Ok(Ok(words)) => Ok(words),
        Ok(Err(e)) => Err(format!("spv: {e}")),
        Err(panic) => Err(format!(
            "spv panic: {}",
            panic
                .downcast_ref::<String>()
                .cloned()
                .or_else(|| panic.downcast_ref::<&str>().map(|s| s.to_string()))
                .unwrap_or_default()
        )),
    }
}

fn dump(source: &str, index: usize, dir: &str) {
    let module = naga::front::wgsl::parse_str(source).unwrap();
    std::fs::create_dir_all(dir).unwrap();
    let functions = module
        .functions
        .iter()
        .map(|(_, f)| f)
        .chain(module.entry_points.iter().map(|e| &e.function));
    for f in functions {
        let name = f.name.clone().unwrap_or_default();
        if f.expressions.len() <= index {
            continue;
        }
        let mut text = String::new();
        for (h, e) in f.expressions.iter() {
            let span = f.expressions.get_span(h);
            let at = span
                .to_range()
                .map(|r| source[r].lines().next().unwrap_or("").chars().take(120).collect::<String>())
                .unwrap_or_default();
            text.push_str(&format!("{h:?} {e:?}    // {at}\n"));
        }
        text.push_str(&format!("\nnamed: {:?}\nlocals: {:?}\n\nbody:\n{:#?}\n", f.named_expressions, f.local_variables, f.body));
        std::fs::write(format!("{dir}/{name}.txt"), text).unwrap();
        println!("dumped {name} ({} expressions)", f.expressions.len());
    }
}

fn main() {
    // Panics are caught and reported per pass; keep the default hook quiet.
    std::panic::set_hook(Box::new(|_| {}));
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("all") => {
            let dir = &args[2];
            let flags = FSR3UPSCALER_SHADER_PERMUTATION_HDR_COLOR_INPUT | FSR3UPSCALER_SHADER_PERMUTATION_LOW_RES_MOTION_VECTORS;
            // The two resource sets the probe ran: the SDK set with subgroups (the backend's
            // default options) and SDK formats with buffer atomics, strict WGSL, no wave operations.
            let sdk_formats = FfxWgslUpscalerOptions {
                core_formats: false,
                buffer_atomics: true,
                strict: true,
                no_wave_operations: true,
                spd_phase: None,
            };
            for (set, options) in [("sdk", None), ("sdk-formats", Some(sdk_formats))] {
                std::fs::create_dir_all(format!("{dir}/{set}")).unwrap();
                for (pass, name) in PASSES {
                    let flags = flags
                        | if pass == P::AccumulateSharpen { FSR3UPSCALER_SHADER_PERMUTATION_ENABLE_SHARPENING } else { 0 };
                    let blob = ffx_get_permutation_blob_by_index(FfxEffect::Fsr3Upscaler, pass as u32, FFX_BIND_COMPUTE_SHADER_STAGE, flags)
                        .expect("blob");
                    // The SPD passes run split on this backend (`upscaler_spd`); their phase
                    // sources differ only in SPD, so the unsplit source stands for them here.
                    let source = match options {
                        None => ffx_get_wgsl_source(&blob),
                        Some(o) => ffx_get_upscaler_wgsl_source(&blob, o),
                    };
                    let Some(source) = source else {
                        println!("{set:12} {name:24} no source");
                        continue;
                    };
                    // sp-fidelity-wgpu `wgsl_source`: the SDK set's read-write rg16float mips are rgba16float.
                    let source = if options.is_none() {
                        source.replace("texture_storage_2d<rg16float, read_write>", "texture_storage_2d<rgba16float, read_write>")
                    } else {
                        source
                    };
                    std::fs::write(format!("{dir}/{set}/{name}.wgsl"), &source).unwrap();
                    match compile(&source) {
                        Ok(words) => {
                            // For `spirv-val --target-env vulkan1.3 <dir>/<set>/<pass>.spv`.
                            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
                            std::fs::write(format!("{dir}/{set}/{name}.spv"), bytes).unwrap();
                            println!("{set:12} {name:24} ok ({} words, {})", words.len(), blob.shader_name)
                        }
                        Err(e) => println!("{set:12} {name:24} FAIL {}: {e}", blob.shader_name),
                    }
                }
            }
        }
        Some("file") => {
            let source = std::fs::read_to_string(&args[2]).unwrap();
            match compile(&source) {
                Ok(words) => println!("ok ({} words)", words.len()),
                Err(e) => println!("FAIL: {e}"),
            }
            if let (Some(index), Some(dir)) = (args.get(3), args.get(4)) {
                dump(&source, index.parse().unwrap(), dir);
            }
        }
        Some("files") => {
            for path in &args[2..] {
                let source = std::fs::read_to_string(path).unwrap();
                match compile(&source) {
                    Ok(words) => println!("{path}: ok ({} words)", words.len()),
                    Err(e) => println!("{path}: FAIL: {e}"),
                }
            }
        }
        _ => eprintln!("usage: fsr_naga all <dir> | file <path.wgsl> [<expression index> <dump dir>] | files <path.wgsl>..."),
    }
}
