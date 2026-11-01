//! WGPU-WALK-GAP: write the SPIR-V that wgpu's Vulkan backend hands the driver for one
//! shader and one specialization, under wgpu-hal 30's own naga options (bounds checks:
//! index Restrict, buffer and image Unchecked as on a robustness2 device; loop bounding and
//! integer division checks on), and the same module with each check off, for comparing
//! against the ash renderer's glslc output (`spirv-dis`, `spirv-opt`). CPU only.
//!
//!   cargo run -p cubarium-gpu --example walk_spirv -- <out dir> [spec bits, e.g. 111011000011] [shader] [composed.wgsl]
//!   cargo run -p cubarium-gpu --example walk_spirv -- --roundtrip <in.spv> <out.spv>
//!   cargo run -p cubarium-gpu --example walk_spirv -- --dump <dir> <spec bits> <shader>...
//!   cargo run -p cubarium-gpu --example walk_spirv -- --core <dir> <spec bits> [wrap]
//!   cargo run -p cubarium-gpu --example walk_spirv -- --core-entry <out.spv> <core|shade|shade1> <entry,...> <inline[:KEEP]> <spec bits> [wrap]
//!
//!   cargo run -p cubarium-gpu --example walk_spirv -- --inline <keep> <out.spv> <spec bits> <shader>
//!   cargo run -p cubarium-gpu --example walk_spirv -- --stats <a.spv>...
//!
//! `--inline` writes the shader inlined in naga IR (SHADER-INLINE, `keep` as
//! `CUBARIUM_SHADER_INLINE` takes it) as wgpu's Vulkan backend writes it for the driver.
//! `--stats` counts what a driver's compiler sees: function-scope variables (and how many
//! are stored to once, or never after their initialiser), loads and stores, blocks, loops,
//! selections, switches, calls and phis.
//!
//! `--roundtrip` does what `wgpu::ShaderSource::SpirV` does to a module (naga's SPIR-V front
//! end with wgpu's options, validation) and writes it back out under wgpu-hal's options, so a
//! module optimised offline (`spirv-opt`) can be checked to survive the safe SPIR-V path and
//! its function and loop counts read.
#![forbid(unsafe_code)]

use anyhow::{Context, Result, anyhow};
use cubarium_gpu::wgpu_backend::render_core::core_modules;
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
    if args.peek().map(String::as_str) == Some("--stats") {
        args.next();
        for path in args {
            stats(&path)?;
        }
        return Ok(());
    }
    if args.peek().map(String::as_str) == Some("--inline") {
        args.next();
        let keep = args.next().context("keep list")?;
        let output = args.next().context("output .spv")?;
        let bits = args.next().context("spec bits")?;
        let which = args.next().context("shader")?;
        return inline(&keep, &output, &bits, &which);
    }
    if args.peek().map(String::as_str) == Some("--core") {
        // CORE-3070: `--core <dir> <spec bits> [wrap]`: the render core's entry points
        // (`render_core::core_spirv`), one `<entry>.spv` each.
        args.next();
        let dir = std::path::PathBuf::from(args.next().context("out dir")?);
        let bits = args.next().context("spec bits")?;
        let wrap = args.next().as_deref() == Some("wrap");
        let mut spec = [false; 13];
        for (i, c) in bits.chars().enumerate().take(13) {
            spec[i] = c == '1';
        }
        std::fs::create_dir_all(&dir)?;
        for (name, words) in cubarium_gpu::wgpu_backend::render_core::core_spirv(spec, wrap)? {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            std::fs::write(dir.join(format!("{name}.spv")), bytes)?;
            println!("{name}: {} words", words.len());
        }
        return Ok(());
    }
    if args.peek().map(String::as_str) == Some("--core-entry") {
        // CORE-3070: entry points of a core source as `CUBARIUM_CORE_MODULES=inline[:KEEP]` or
        // `inline-only[:NAMES]` builds them (`render_core::core_modules`).
        args.next();
        let output = args.next().context("output .spv")?;
        let source = args.next().context("source")?;
        let entries = args.next().context("entries")?;
        let how = core_modules::CoreModule::parse(&args.next().context("module setting")?)?;
        anyhow::ensure!(how != core_modules::CoreModule::Wgsl, "wgsl: use --core");
        let bits = args.next().context("spec bits")?;
        let wrap = args.next().as_deref() == Some("wrap");
        let mut spec = [false; 13];
        for (i, c) in bits.chars().enumerate().take(13) {
            spec[i] = c == '1';
        }
        let source = core_modules::probe_source(&source)?;
        let constants = core_modules::spec_constants(&source, spec, wrap)?;
        let entries: Vec<&str> = entries.split(',').collect();
        let start = std::time::Instant::now();
        let words = core_modules::entry_spirv(&source, &constants, &entries, &how)?;
        let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
        std::fs::write(&output, bytes)?;
        println!("{output}: {} words in {} ms", words.len(), start.elapsed().as_millis());
        return Ok(());
    }
    if args.peek().map(String::as_str) == Some("--dump") {
        // `--dump <dir> <spec bits> <shader>...`: the app's `CUBARIUM_WALK_SPV_DUMP` files
        // (naga's SPIR-V, overrides resolved, no checks, with names), written without a GPU.
        args.next();
        let dir = args.next().context("dump dir")?;
        let bits = args.next().context("spec bits")?;
        let mut spec = Specialization([false; 13]);
        for (i, c) in bits.chars().enumerate().take(13) {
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
    let mut spec = Specialization([false; 13]);
    for (i, c) in bits.chars().enumerate().take(13) {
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

fn inline(keep: &str, output: &str, bits: &str, which: &str) -> Result<()> {
    use cubarium_gpu::wgpu_backend::inline;
    let shader = shader::ALL
        .into_iter()
        .find(|s| s.name() == format!("{which}.frag") || s.name() == which)
        .ok_or_else(|| anyhow!("no shader {which}"))?;
    let mut spec = Specialization([false; 13]);
    for (i, c) in bits.chars().enumerate().take(13) {
        spec.0[i] = c == '1';
    }
    let source = shader.runtime_source();
    let module = naga::front::wgsl::parse_str(source).map_err(|e| anyhow!(e.emit_to_string(source)))?;
    // `<keep>` or `<keep>@generic`: specialised first (the default), or inlined with its
    // overrides left for the pipeline to set (SHADER-INLINE's first version).
    let (keep, generic) = match keep.strip_suffix("@generic") {
        Some(k) => (k, true),
        None => (keep, false),
    };
    let keep = shader::parse_inline(keep).context("inlining is off")?;
    let names: Vec<&str> = keep.iter().map(String::as_str).collect();
    let constants: naga::back::PipelineConstants = shader::constants(&module, spec).into_iter().collect();
    let start = std::time::Instant::now();
    let (module, constants) = if generic {
        (module, constants)
    } else {
        (inline::specialize(&module, &constants)?, Default::default())
    };
    let (module, info, report) = inline::inline_calls(&module, &names)?;
    let inlined = start.elapsed();
    let start = std::time::Instant::now();
    let words = inline::write_spirv(&module, &info, &constants, &inline::spirv_options(true))?
        .pop()
        .context("no entry point")?;
    let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
    std::fs::write(output, bytes)?;
    println!(
        "{output}: {} words; {report:?}; inlined in {} ms, SPIR-V written in {} ms",
        words.len(),
        inlined.as_millis(),
        start.elapsed().as_millis()
    );
    Ok(())
}

/// Opcode counts of a SPIR-V module, and how its function-scope variables are used.
fn stats(path: &str) -> Result<()> {
    use std::collections::HashMap;
    let bytes = std::fs::read(path)?;
    let words: Vec<u32> = bytes.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect();
    let mut count: HashMap<u32, usize> = HashMap::new();
    // Function-scope variables, access chains to their base variable, stores and loads per variable.
    let mut vars: HashMap<u32, (usize, usize, bool)> = HashMap::new(); // id -> (stores, loads, has init)
    let mut base: HashMap<u32, u32> = HashMap::new();
    let mut i = 5;
    while i < words.len() {
        let (n, op) = ((words[i] >> 16) as usize, words[i] & 0xffff);
        anyhow::ensure!(n > 0 && i + n <= words.len(), "{path}: bad instruction at word {i}");
        let w = &words[i..i + n];
        *count.entry(op).or_default() += 1;
        match op {
            59 if w[3] == 7 => {
                vars.insert(w[2], (0, 0, n > 4));
            }
            65 | 66 => {
                // OpAccessChain / OpInBoundsAccessChain: result w[2], base w[3]
                let b = base.get(&w[3]).copied().unwrap_or(w[3]);
                base.insert(w[2], b);
            }
            61 => {
                let b = base.get(&w[3]).copied().unwrap_or(w[3]);
                if let Some(v) = vars.get_mut(&b) {
                    v.1 += 1;
                }
            }
            62 => {
                let b = base.get(&w[1]).copied().unwrap_or(w[1]);
                if let Some(v) = vars.get_mut(&b) {
                    v.0 += 1;
                }
            }
            _ => {}
        }
        i += n;
    }
    let c = |op: u32| count.get(&op).copied().unwrap_or(0);
    let once = vars.values().filter(|v| v.0 == 1).count();
    let never = vars.values().filter(|v| v.0 == 0).count();
    let unread = vars.values().filter(|v| v.1 == 0).count();
    let var_stores: usize = vars.values().map(|v| v.0).sum();
    let var_loads: usize = vars.values().map(|v| v.1).sum();
    println!(
        "{path}: {} words; functions {} calls {}; vars {} (stored once {once}, never stored {never}, never loaded {unread}); \
         loads {} (of vars {var_loads}) stores {} (to vars {var_stores}); labels {} loops {} selections {} switches {} \
         branches {} conditional {} phis {} returns {} kills {}",
        words.len(),
        c(54),
        c(57),
        vars.len(),
        c(61),
        c(62),
        c(248),
        c(246),
        c(247),
        c(251),
        c(249),
        c(250),
        c(245),
        c(253) + c(254),
        c(252),
    );
    Ok(())
}
