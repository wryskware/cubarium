//! CORE-3070 (2026-10-25): the render core's shader modules built in naga IR, specialised for
//! one pipeline's constants and inlined as the walk's fragment modules are (SHADER-INLINE,
//! `super::super::inline`), instead of handed to wgpu as WGSL with pipeline constants.
//! eidolon's RTX 3070 (driver 615.78.08) segfaults in its compiler on the core's primary,
//! refine and mesh passes built from the WGSL, while the walk's inlined modules compile there.
//!
//! `CUBARIUM_CORE_MODULES` picks, once per process ([`CoreModule::setting`]): unset or `wgsl`
//! today's modules; `inline` (the walk's default keep list) or `inline:KEEP` (`KEEP` as
//! `CUBARIUM_SHADER_INLINE` takes it, `all` for none kept). A module that cannot be built so
//! is logged once and its pipeline takes the WGSL (fail safe).
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use anyhow::{Context, Result, anyhow, bail, ensure};

use super::super::Gpu;
use super::super::shader::{self, Specialization};

/// How a core module reaches wgpu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum CoreModule {
    /// The WGSL, with the pipeline's constants (today's).
    Wgsl,
    /// Specialised in naga IR for the pipeline's constants ([`super::super::inline::specialize`]:
    /// no overrides, dead branches gone), its entry points alone, then inlined but for the
    /// functions named ([`super::super::inline::inline_calls`]).
    Inlined(Vec<String>),
}

impl CoreModule {
    /// `wgsl`, `inline` (the walk's default keep list, [`shader::DEFAULT_INLINE`]) or
    /// `inline:KEEP`.
    pub fn parse(setting: &str) -> Result<Self> {
        Ok(match setting.trim() {
            "wgsl" | "" => Self::Wgsl,
            "inline" => Self::Inlined(shader::parse_inline(shader::DEFAULT_INLINE).unwrap_or_default()),
            other => match other.strip_prefix("inline:") {
                Some(keep) => Self::Inlined(shader::parse_inline(keep).context("inline:off is the wgsl module")?),
                None => bail!("no core module setting {other:?} (wgsl, inline, inline:KEEP)"),
            },
        })
    }

    /// `CUBARIUM_CORE_MODULES`, read once; unset or unreadable: [`Self::Wgsl`].
    pub fn setting() -> &'static Self {
        static SETTING: OnceLock<CoreModule> = OnceLock::new();
        SETTING.get_or_init(|| match std::env::var("CUBARIUM_CORE_MODULES") {
            Ok(value) => Self::parse(&value).unwrap_or_else(|error| {
                eprintln!("core-modules: {error:#}; using the WGSL");
                Self::Wgsl
            }),
            Err(_) => Self::Wgsl,
        })
    }
}

/// `source` with its overrides set from `constants` (keys as wgpu takes them: an `@id` or a
/// name), only the entry points `entries` left, inlined but for `keep`; naga's SPIR-V writer
/// is checked to accept it. The result has no overrides: its pipelines set no constants.
pub fn entry_module(source: &str, constants: &naga::back::PipelineConstants, entries: &[&str], keep: &[String]) -> Result<naga::Module> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| anyhow!("core source: {}", e.emit_to_string(source)))?;
    let mut module = super::super::inline::specialize(&module, constants)?;
    for entry in entries {
        ensure!(module.entry_points.iter().any(|e| e.name == *entry), "no entry point {entry:?}");
    }
    module.entry_points.retain(|e| entries.contains(&e.name.as_str()));
    let names: Vec<&str> = keep.iter().map(String::as_str).collect();
    let (module, info, _) = super::super::inline::inline_calls(&module, &names).with_context(|| format!("{entries:?}: inline"))?;
    super::super::inline::write_spirv(&module, &info, &Default::default(), &super::super::inline::spirv_options(true))?;
    Ok(module)
}

/// [`entry_module`]'s SPIR-V as wgpu's Vulkan backend writes it (bindings as written), every
/// entry point in one module. CPU only.
pub fn entry_spirv(source: &str, constants: &naga::back::PipelineConstants, entries: &[&str], keep: &[String]) -> Result<Vec<u32>> {
    let module = entry_module(source, constants, entries, keep)?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| anyhow!("{entries:?}: {e:?}"))?;
    let mut words = super::super::inline::write_spirv(&module, &info, &Default::default(), &super::super::inline::spirv_options(true))?;
    Ok(words.remove(0))
}

/// The pipeline constants a spec gives a source (`@id` switches, `WRAP_Z`), as a map.
pub fn spec_constants(source: &str, spec_bits: [bool; 12], wrap_z: bool) -> Result<naga::back::PipelineConstants> {
    let module = naga::front::wgsl::parse_str(source).map_err(|e| anyhow!("core source: {}", e.emit_to_string(source)))?;
    Ok(shader::constants_for(&module, Specialization(spec_bits), wrap_z).into_iter().collect())
}

type Slot = Arc<OnceLock<Option<wgpu::ShaderModule>>>;

/// One of the core's WGSL sources and its WGSL module, with the modules built from it per
/// pipeline under [`CoreModule::setting`]. Cheap to clone (shared).
#[derive(Clone)]
pub struct CoreShader {
    label: &'static str,
    source: Arc<str>,
    wgsl: wgpu::ShaderModule,
    built: Arc<Mutex<HashMap<String, Slot>>>,
}

impl CoreShader {
    pub fn new(gpu: &Gpu, label: &'static str, source: String) -> Self {
        let wgsl = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(source.as_str().into()),
        });
        Self { label, source: source.into(), wgsl, built: Default::default() }
    }

    /// The WGSL module (for pipelines left as they were).
    pub fn wgsl(&self) -> &wgpu::ShaderModule {
        &self.wgsl
    }

    /// The module and constants for a pipeline of `entries` (one compute entry point, or a
    /// vertex and fragment pair) with `constants`, under [`CoreModule::setting`].
    pub fn for_pipeline<'c>(&self, gpu: &Gpu, entries: &[&str], constants: &'c [(&'c str, f64)]) -> (wgpu::ShaderModule, &'c [(&'c str, f64)]) {
        self.for_pipeline_as(gpu, CoreModule::setting(), entries, constants)
    }

    /// [`Self::for_pipeline`] under `how`. A module built in naga IR is built once per entry
    /// list and constants, and comes with no constants; one that fails is logged once and the
    /// WGSL's comes instead.
    pub fn for_pipeline_as<'c>(&self, gpu: &Gpu, how: &CoreModule, entries: &[&str], constants: &'c [(&'c str, f64)]) -> (wgpu::ShaderModule, &'c [(&'c str, f64)]) {
        let CoreModule::Inlined(keep) = how else { return (self.wgsl.clone(), constants) };
        let mut sorted: Vec<_> = constants.to_vec();
        sorted.sort_by(|a, b| a.0.cmp(b.0));
        let key = format!("{entries:?} {sorted:?} {keep:?}");
        // The map's lock only finds the slot: different pipelines build at once on their
        // threads, and one asked for twice builds once.
        let slot = self.built.lock().unwrap_or_else(PoisonError::into_inner).entry(key).or_default().clone();
        let built = slot.get_or_init(|| {
            let start = std::time::Instant::now();
            let map: naga::back::PipelineConstants = constants.iter().map(|&(k, v)| (k.to_owned(), v)).collect();
            let made = entry_module(&self.source, &map, entries, keep).and_then(|module| {
                gpu.validated(self.label, || {
                    Ok(gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
                        label: Some(self.label),
                        source: wgpu::ShaderSource::Naga(std::borrow::Cow::Owned(module)),
                    }))
                })
            });
            match made {
                Ok(module) => {
                    eprintln!("core-modules: {} {entries:?} inlined in {} ms", self.label, start.elapsed().as_millis());
                    Some(module)
                }
                Err(error) => {
                    eprintln!("core-modules: {} {entries:?} left as WGSL: {error:#}", self.label);
                    None
                }
            }
        });
        match built {
            Some(module) => (module.clone(), &[]),
            None => (self.wgsl.clone(), constants),
        }
    }
}

/// The source a probe names: `core` ([`super::source`]: primary, refine, the sky), `shade` (the
/// mesh shade module, multisampled, with the water layer's kernels), `shade1` (one sample),
/// `water` and `water1` (the water passes' module where the device reads the core's images
/// directly), or `glyph` (the stamped cells' raster: `vs` and `fsGlyph`, render stages).
///
/// CORE-3070 round 4: with `CUBARIUM_PROBE_SOURCES=DIR`, `DIR/<name>.wgsl` stands in for the
/// built-in source where it exists (compile-only source transforms staged as files; probes and
/// `core_callgraph` only, never the app).
pub fn probe_source(name: &str) -> Result<String> {
    if let Some(dir) = std::env::var_os("CUBARIUM_PROBE_SOURCES") {
        let path = std::path::Path::new(&dir).join(format!("{name}.wgsl"));
        if path.exists() {
            return std::fs::read_to_string(&path).with_context(|| format!("{}", path.display()));
        }
    }
    builtin_probe_source(name)
}

/// The probe source `name` as built in ([`probe_source`] without the override).
pub fn builtin_probe_source(name: &str) -> Result<String> {
    use super::super::mesh_core::{glyph_raster_source, shade_sources, water::direct_source};
    Ok(match name {
        "core" => super::source()?,
        "shade" => shade_sources()?[1].clone(),
        "shade1" => shade_sources()?[0].clone(),
        "water" => direct_source(&shade_sources()?[1])?,
        "water1" => super::super::mesh_core::one_sample(&direct_source(&shade_sources()?[1])?),
        "glyph" => glyph_raster_source(&super::source()?),
        other => bail!("no core source {other:?} (core, shade, shade1, water, water1, glyph)"),
    })
}

/// The probe sources' names.
pub const PROBE_SOURCES: &[&str] = &["core", "shade", "shade1", "water", "water1", "glyph"];

/// The compute entry points of a probe source.
pub fn probe_entries(name: &str) -> Result<Vec<String>> {
    let source = probe_source(name)?;
    let module = naga::front::wgsl::parse_str(&source).map_err(|e| anyhow!("core source: {}", e.emit_to_string(&source)))?;
    Ok(module.entry_points.iter().filter(|e| e.stage == naga::ShaderStage::Compute).map(|e| e.name.clone()).collect())
}

/// Compile one compute entry point of a probe source on `gpu` under `how` and return the
/// milliseconds the pipeline took. Its layout is derived from the shader (bindings as
/// written, as the app's explicit layouts give them), no pipeline cache. A driver crash ends
/// the process; a validation error, or an inlined module that could not be built, is an error.
pub fn probe_compile(gpu: &Gpu, source_name: &str, entry: &str, how: &CoreModule, spec_bits: [bool; 12], wrap_z: bool) -> Result<f64> {
    let source = probe_source(source_name)?;
    let constants = spec_constants(&source, spec_bits, wrap_z)?;
    let constants: Vec<(&str, f64)> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
    let shader = gpu.validated("probe module", || Ok(CoreShader::new(gpu, "core probe", source)))?;
    let (module, constants) = shader.for_pipeline_as(gpu, how, &[entry], &constants);
    ensure!(*how == CoreModule::Wgsl || constants.is_empty(), "the inlined module was not built");
    let start = std::time::Instant::now();
    gpu.validated("probe pipeline", || {
        Ok(gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("core probe"),
            layout: None,
            module: &module,
            entry_point: Some(entry),
            compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
            cache: None,
        }))
    })?;
    gpu.check_alive()?;
    Ok(start.elapsed().as_secs_f64() * 1000.0)
}
