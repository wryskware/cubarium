//! SHADER-INLINE-2: naga's SPIR-V writer (the one wgpu's Vulkan backend runs) accepts every
//! module the inliner makes. naga's validator passed a module the writer then panicked on
//! (`Expression [17] is not cached!`), so a validated result is not enough: each inlined
//! fixture, and every fragment shader under each keep list and a spread of its
//! specialisations, is written to SPIR-V here on the CPU, with and without the device's
//! robust-access bounds checks.
#![forbid(unsafe_code)]

use super::inline::{inline_calls, specialize, spirv_options, write_spirv};
use super::inline_tests as cases;
use super::shader::{self, ALL, Specialization};

fn wgsl(source: &str) -> naga::Module {
    naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)))
}

/// The fixture as the GPU test runs it: a compute shader writing `run(n)` to a buffer.
fn compute(body: &str) -> naga::Module {
    wgsl(&format!(
        "{body}\n@group(0) @binding(0) var<storage, read_write> out: array<i32>;\n\
         @compute @workgroup_size(64) fn main(@builtin(global_invocation_id) id: vec3<u32>) {{\n\
         out[id.x] = run(i32(id.x) - 40);\n}}\n"
    ))
}

/// `module` inlined with `keep` writes to SPIR-V under each of `specs`: specialised first
/// (`specialize`, the renderer's path) or with its overrides left to the pipeline.
fn writes(what: &str, module: &naga::Module, keep: &[&str], specs: &[Specialization], specialized: bool) {
    for &spec in specs {
        let constants: naga::back::PipelineConstants = shader::constants(module, spec).into_iter().collect();
        let source = if specialized {
            specialize(module, &constants).unwrap_or_else(|e| panic!("{what} spec {spec:?}: {e:#}"))
        } else {
            module.clone()
        };
        let (inlined, info, _) =
            inline_calls(&source, keep).unwrap_or_else(|e| panic!("{what} keep {keep:?}: {e:#}"));
        for (robust, debug) in [(true, false), (false, false), (true, true)] {
            let mut options = spirv_options(robust);
            // wgpu adds DEBUG under `InstanceFlags::DEBUG` (its default in debug builds).
            options.flags.set(naga::back::spv::WriterFlags::DEBUG, debug);
            write_spirv(&inlined, &info, &constants, &options).unwrap_or_else(|e| {
                panic!("{what} keep {keep:?} spec {spec:?} robust {robust} debug {debug}: {e:#}")
            });
        }
    }
}

#[test]
fn inlined_fixtures_write_spirv() {
    for (name, body, keep) in [
        ("early return in loops", cases::EARLY_RETURN_IN_LOOP, &[][..]),
        ("pointer arguments", cases::POINTER_ARGUMENTS, &[][..]),
        ("nested calls in a loop", cases::NESTED_CALLS_IN_A_LOOP, &[][..]),
        ("a kept function", cases::KEPT_FUNCTION, &["helper"][..]),
    ] {
        let none = [Specialization::default()];
        writes(&format!("{name} (compute)"), &compute(body), keep, &none, false);
        writes(&format!("{name} (fragment)"), &cases::module_with(body), keep, &none, true);
        let mut with_run = keep.to_vec();
        with_run.push("run");
        writes(&format!("{name} (fragment, run kept)"), &cases::module_with(body), &with_run, &none, false);
    }
}

/// The default, all off, all on, and each switch flipped from the default.
fn specs() -> Vec<Specialization> {
    let mut out = vec![Specialization::default(), Specialization([false; super::shader::SPEC_IDS]), Specialization([true; super::shader::SPEC_IDS])];
    for i in 0..super::shader::SPEC_IDS {
        let mut s = Specialization::default();
        s.0[i] = !s.0[i];
        out.push(s);
    }
    out
}

#[test]
fn every_inlined_fragment_shader_writes_spirv() {
    let specs = specs();
    for setting in ["all", "glyph", "shade", "glyph+shade", "glyph+shade+ao"] {
        let keep = shader::parse_inline(setting).unwrap();
        let keep: Vec<&str> = keep.iter().map(String::as_str).collect();
        for s in ALL.into_iter().filter(|s| s.stage() == naga::ShaderStage::Fragment) {
            writes(s.name(), &wgsl(s.runtime_source()), &keep, &specs, true);
        }
    }
}

