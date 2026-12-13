//! The shaders, as hand-written WGSL under `crates/cubarium-gpu/shaders/`: the one shader
//! source, maintained by hand. WGSL has no includes, so a shader's file names the shared
//! modules it uses with `// #import <file>.wgsl` lines, and [`Shader::runtime_source`]
//! splices them in once, the first time the shader is asked for. Being a comment, the line
//! keeps every file valid WGSL as it stands, for an editor.
#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::OnceLock;

use anyhow::{Context, Result, bail, ensure};

pub const NEAREST_BINDING: u32 = 32;
pub const LINEAR_BINDING: u32 = 33;

/// How many `world.wgsl` pipeline-overridable switches there are (`@id(0)` to `@id(12)`).
pub const SPEC_IDS: usize = 13;
/// `world.wgsl`'s `FEED_LIFE` (RF-LIFE, plan §2.4): the walk passes every plant cell, wet or
/// dry, and the plant pass draws the GPU expansion's cells (`life_feed::LifeDraw`).
pub const FEED_LIFE: usize = 12;

/// The `world.wgsl` pipeline-overridable switches, indexed by their `@id`s.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Specialization(pub [bool; SPEC_IDS]);

impl Default for Specialization {
    fn default() -> Self {
        Self([
            false, true, true, false, true, true, false, false, false, false, false, true, false,
        ])
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Shader {
    Background,
    Water,
    SpriteVertex,
    SpriteFragment,
    Fullscreen,
    Voxel,
    Weather,
    Bloom,
    BloomSmooth,
    FigureVertex,
    FigureFragment,
    CompositeVertex,
    CompositeFragment,
    FigureSunVertex,
    FigureSunFragment,
    PlantVertex,
    PlantVis,
    PlantShade,
}

pub const ALL: [Shader; 18] = [
    Shader::Background,
    Shader::Water,
    Shader::SpriteVertex,
    Shader::SpriteFragment,
    Shader::Fullscreen,
    Shader::Voxel,
    Shader::Weather,
    Shader::Bloom,
    Shader::BloomSmooth,
    Shader::FigureVertex,
    Shader::FigureFragment,
    Shader::CompositeVertex,
    Shader::CompositeFragment,
    Shader::FigureSunVertex,
    Shader::FigureSunFragment,
    Shader::PlantVertex,
    Shader::PlantVis,
    Shader::PlantShade,
];

/// Every WGSL file a shader is made of, by the name an import uses.
const FILES: &[(&str, &str)] = {
    macro_rules! files { ($($name:literal),* $(,)?) => {
        &[$(($name, include_str!(concat!("../../shaders/", $name))),)*]
    }; }
    files!(
        "background.frag.wgsl",
        "water.frag.wgsl",
        "sprite.vert.wgsl",
        "sprite.frag.wgsl",
        "fullscreen.vert.wgsl",
        "voxel.frag.wgsl",
        "voxel_weather.frag.wgsl",
        "bloom.frag.wgsl",
        "bloom_smooth.frag.wgsl",
        "figure.vert.wgsl",
        "figure.frag.wgsl",
        "composite.vert.wgsl",
        "composite.frag.wgsl",
        "figure_sun.vert.wgsl",
        "figure_sun.frag.wgsl",
        "plant.vert.wgsl",
        "plant_vis.frag.wgsl",
        "plant_shade.frag.wgsl",
        // The shared modules.
        "scene.wgsl",
        "world.wgsl",
        "cell_hash.wgsl",
        "drape_cord.wgsl",
        "voxel.wgsl",
        "voxel_main.wgsl",
        "volumetric.wgsl",
        "figure.wgsl",
        "plant.wgsl",
        "plant_main.wgsl",
    )
};

const IMPORT: &str = "// #import ";

/// `name`'s source with its imports spliced in where they are named, each file once.
pub fn compose(name: &str) -> Result<String> {
    fn splice(name: &str, seen: &mut BTreeSet<String>, out: &mut String) -> Result<()> {
        if !seen.insert(name.to_owned()) {
            return Ok(());
        }
        let Some(&(_, source)) = FILES.iter().find(|(file, _)| *file == name) else {
            bail!("no shader file {name}");
        };
        for line in source.lines() {
            match line.trim().strip_prefix(IMPORT) {
                Some(import) => splice(import.trim(), seen, out)
                    .with_context(|| format!("imported by {name}"))?,
                None => {
                    out.push_str(line);
                    out.push('\n');
                }
            }
        }
        Ok(())
    }
    let mut out = String::new();
    splice(name, &mut BTreeSet::new(), &mut out)?;
    Ok(out)
}

pub(crate) fn walk_diag_enabled() -> bool {
    static ON: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ON.get_or_init(|| std::env::var("CUBARIUM_WALK_DIAG").is_ok_and(|v| v == "1"))
}

/// Instrument the composed walk, leaving production WGSL exactly as written when off.
/// The prefix stops at any nonzero packed cell, including water, vines and plants,
/// whether that cell ultimately covers this pixel or not. It is a conservative bound.
pub(crate) fn walk_diag_source(mut source: String) -> String {
    for (from, to) in [
        ("    @location(2) depth: f32,", "    @location(2) depth: f32,\n    @location(3) walkDiag: vec2<u32>,"),
        ("    var z = 0;", "    var diagSteps = 0u;\n    var diagPrefix = 0u;\n    var diagOccupied = false;\n    var z = 0;"),
        ("    for (; z < D; z++) {", "    let diagSkipped = u32(max(z, 0));\n    for (; z < D; z++) {\n        diagSteps++;"),
        ("        let r = q - level * S;\n\n        // The band's own voxel,", "        let r = q - level * S;\n        if (!diagOccupied) {\n            var occupied = false;\n            if (level < H) { occupied = any(at(x, level, z) != vec4<u32>(0u)); }\n            if (r < RISE && level > 0 && level - 1 < H) {\n                occupied = occupied || any(at(x, level - 1, z) != vec4<u32>(0u));\n            }\n            diagOccupied = occupied;\n            if (!occupied) { diagPrefix++; }\n        }\n\n        // The band's own voxel,"),
        ("    out.depth = select(zHit, zHit - 1.0, plantBehind);", "    out.depth = select(zHit, zHit - 1.0, plantBehind);\n    out.walkDiag = vec2(diagSteps, (diagSkipped << 16u) | min(diagPrefix, 0xffffu));"),
    ] {
        assert_eq!(source.matches(from).count(), 1, "walk diagnostic anchor: {from}");
        source = source.replace(from, to);
    }
    source
}

impl Shader {
    /// The shader's WGSL, imports spliced in: composed once, then shared.
    pub fn runtime_source(self) -> &'static str {
        static SOURCES: [OnceLock<String>; ALL.len()] = [const { OnceLock::new() }; ALL.len()];
        SOURCES[self as usize].get_or_init(|| {
            let source = compose(self.file()).unwrap_or_else(|error| panic!("{}: {error:#}", self.name()));
            if self == Self::Voxel && walk_diag_enabled() {
                walk_diag_source(source)
            } else {
                source
            }
        })
    }

    /// The file under `shaders/` holding the shader's entry point.
    pub fn file(self) -> &'static str {
        match self {
            Self::Background => "background.frag.wgsl",
            Self::Water => "water.frag.wgsl",
            Self::SpriteVertex => "sprite.vert.wgsl",
            Self::SpriteFragment => "sprite.frag.wgsl",
            Self::Fullscreen => "fullscreen.vert.wgsl",
            Self::Voxel => "voxel.frag.wgsl",
            Self::Weather => "voxel_weather.frag.wgsl",
            Self::Bloom => "bloom.frag.wgsl",
            Self::BloomSmooth => "bloom_smooth.frag.wgsl",
            Self::FigureVertex => "figure.vert.wgsl",
            Self::FigureFragment => "figure.frag.wgsl",
            Self::CompositeVertex => "composite.vert.wgsl",
            Self::CompositeFragment => "composite.frag.wgsl",
            Self::FigureSunVertex => "figure_sun.vert.wgsl",
            Self::FigureSunFragment => "figure_sun.frag.wgsl",
            Self::PlantVertex => "plant.vert.wgsl",
            Self::PlantVis => "plant_vis.frag.wgsl",
            Self::PlantShade => "plant_shade.frag.wgsl",
        }
    }

    pub fn name(self) -> &'static str {
        self.file().trim_end_matches(".wgsl")
    }

    pub fn stage(self) -> naga::ShaderStage {
        match self {
            Self::SpriteVertex
            | Self::Fullscreen
            | Self::FigureVertex
            | Self::CompositeVertex
            | Self::FigureSunVertex
            | Self::PlantVertex => naga::ShaderStage::Vertex,
            _ => naga::ShaderStage::Fragment,
        }
    }

    /// Parse immutable runtime override metadata once per shader, shared by all
    /// devices. Pipeline constants vary per world; no branch is specialized here.
    pub fn runtime_constants(self, specialization: Specialization) -> Result<Vec<(String, f64)>> {
        type Metadata = std::result::Result<Vec<u16>, String>;
        static METADATA: [OnceLock<Metadata>; ALL.len()] = [const { OnceLock::new() }; ALL.len()];
        let ids = METADATA[self as usize]
            .get_or_init(|| {
                naga::front::wgsl::parse_str(self.runtime_source())
                    .map(|module| {
                        module
                            .overrides
                            .iter()
                            .filter_map(|(_, item)| item.id)
                            .collect()
                    })
                    .map_err(|error| error.emit_to_string(self.runtime_source()))
            })
            .as_ref()
            .map_err(|error| anyhow::anyhow!("{error}"))?;
        Ok(ids
            .iter()
            .map(|&id| {
                (
                    id.to_string(),
                    f64::from(u8::from(specialization.0[usize::from(id)])),
                )
            })
            .collect())
    }
}

/// SHADER-INLINE: the function names left as calls when the walk's fragment modules are
/// inlined in naga IR (`super::inline`), or `None` when they are built from the WGSL as
/// written. `CUBARIUM_SHADER_INLINE` sets it once per process: `off`; `all` (inline every
/// call); or a comma list of function names and of the groups below (`glyph,shade`); then
/// optionally `@` and the `[light]` effects that must all be on for a pipeline to be
/// inlined (`glyph@shadows+ao`: [`inline_when`]). Unset: [`DEFAULT_INLINE`].
pub fn inline_keep() -> Option<&'static [String]> {
    static KEEP: OnceLock<Option<Vec<String>>> = OnceLock::new();
    KEEP.get_or_init(|| parse_inline(&inline_setting())).as_deref()
}

fn inline_setting() -> String {
    std::env::var("CUBARIUM_SHADER_INLINE").unwrap_or_else(|_| DEFAULT_INLINE.to_owned())
}

/// The specialisation switches (`@id`s) that must all be on for a pipeline's fragment
/// module to be inlined: the setting's part after `@` (empty: every pipeline).
pub fn inline_when() -> &'static [usize] {
    static WHEN: OnceLock<Vec<usize>> = OnceLock::new();
    WHEN.get_or_init(|| match parse_inline_when(&inline_setting()) {
        Ok(ids) => ids,
        Err(error) => {
            eprintln!("shader-inline: {error:#}; inlining every pipeline");
            Vec::new()
        }
    })
}

/// The `[light]` effects after a setting's `@`, as `world.wgsl`'s switch `@id`s:
/// `shadows` 1, `reflections` 2, `glow` (or `emission`) 4, `ao` 5.
pub fn parse_inline_when(setting: &str) -> Result<Vec<usize>> {
    let Some((_, when)) = setting.split_once('@') else { return Ok(Vec::new()) };
    let mut ids = Vec::new();
    for item in when.split([',', '+']).map(str::trim).filter(|s| !s.is_empty()) {
        ids.push(match item {
            "shadows" => 1,
            "reflections" => 2,
            "glow" | "emission" => 4,
            "ao" => 5,
            other => bail!("no [light] effect {other:?} in {setting:?}"),
        });
    }
    ids.sort_unstable();
    ids.dedup();
    Ok(ids)
}

/// The setting used when `CUBARIUM_SHADER_INLINE` is unset: inline everything but the glyph
/// group (lab 1023-030945 on the 5090, 2016×1158: the lit walk 5.10 → 2.33 ms, 4K 13.85 →
/// 6.91, cold start 17 → 6 s; no [light] variant slower than +0.13 ms; strips byte-identical).
pub const DEFAULT_INLINE: &str = "glyph";

/// Named groups of the walk's functions for the keep list.
pub const INLINE_GROUPS: &[(&str, &[&str])] = &[
    ("glyph", &["glyphFrontAt", "glyphCapAt", "vineDraw"]),
    ("shade", &["shadeFront", "shadeTop"]),
    ("ao", &["aoFront", "aoTop", "occluder", "occluderAt", "creaseOpen", "crease", "creaseBands", "creaseWidth"]),
    ("sun", &["sunReaches"]),
];

/// `off` is `None`; `all` (or empty) keeps nothing; otherwise the names, groups expanded
/// (an `@` condition is [`parse_inline_when`]'s).
pub fn parse_inline(setting: &str) -> Option<Vec<String>> {
    let setting = setting.split_once('@').map_or(setting, |(keep, _)| keep).trim();
    if matches!(setting, "off" | "0" | "false" | "no") {
        return None;
    }
    let mut keep = Vec::new();
    for item in setting.split([',', '+']).map(str::trim).filter(|s| !s.is_empty()) {
        if matches!(item, "all" | "on") {
            continue;
        }
        match INLINE_GROUPS.iter().find(|(group, _)| *group == item) {
            Some((_, names)) => keep.extend(names.iter().map(|n| n.to_string())),
            None => keep.push(item.to_owned()),
        }
    }
    keep.sort();
    keep.dedup();
    Some(keep)
}

/// What the inlining setting adds to the disk pipeline cache's key: nothing when off.
pub fn inline_cache_suffix() -> String {
    inline_cache_suffix_for(super::inline::VERSION)
}

/// [`inline_cache_suffix`] as an inliner of `version` would write it (its tests check that a
/// new version partitions the cache).
pub fn inline_cache_suffix_for(version: u32) -> String {
    let mut suffix = match inline_keep() {
        None => String::new(),
        Some(keep) => {
            let when: Vec<String> = inline_when().iter().map(usize::to_string).collect();
            format!(
                "-inline{}-{}{}",
                version,
                if keep.is_empty() { "all".to_owned() } else { keep.join("+") },
                if when.is_empty() { String::new() } else { format!("@{}", when.join("+")) }
            )
        }
    };
    if walk_diag_enabled() { suffix.push_str("-walkdiag1"); }
    suffix
}

impl Shader {
    /// The shader's module for `spec`, specialised and then inlined under [`inline_keep`]
    /// (`super::inline::specialize`, then `inline_calls`), built once per process and
    /// specialisation; `None` when inlining is off or failed, logged once: the WGSL is used.
    /// Before it is handed out, naga's SPIR-V writer (wgpu's Vulkan path) is run on it once
    /// here, and a writer error or panic is a failure too, so wgpu never sees a module that
    /// passed naga's validator but that its backend cannot write.
    pub fn inlined(self, spec: Specialization) -> Option<&'static naga::Module> {
        type Slot = std::sync::Arc<OnceLock<Option<&'static naga::Module>>>;
        type Built = std::sync::Mutex<std::collections::HashMap<(Shader, Specialization), Slot>>;
        static BUILT: OnceLock<Built> = OnceLock::new();
        let keep = inline_keep()?;
        if !inline_when().iter().all(|&id| spec.0[id]) {
            return None;
        }
        // The map's lock only finds the slot: different modules build on different threads
        // at once, and a module asked for twice builds once.
        let slot = BUILT
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry((self, spec))
            .or_default()
            .clone();
        *slot.get_or_init(|| {
            let name = format!("{}-{}", self.name(), spec_bits(spec));
            match self.build_inlined(spec, keep) {
                Ok((module, line)) => {
                    eprintln!("shader-inline: {name} inlined {line}");
                    // One module per (shader, specialisation) used, for the process's life
                    // (wgpu takes `ShaderSource::Naga` by `'static` reference here).
                    Some(&*Box::leak(Box::new(module)))
                }
                Err(error) => {
                    eprintln!("shader-inline: {name} left as written: {error:#}");
                    None
                }
            }
        })
    }

    fn build_inlined(self, spec: Specialization, keep: &[String]) -> Result<(naga::Module, String)> {
        let source = self.runtime_source();
        let module = naga::front::wgsl::parse_str(source)
            .map_err(|error| anyhow::anyhow!("{}", error.emit_to_string(source)))?;
        let constants: naga::back::PipelineConstants = constants(&module, spec).into_iter().collect();
        let names: Vec<&str> = keep.iter().map(String::as_str).collect();
        let start = std::time::Instant::now();
        let specialized = crate::wgpu_backend::inline::specialize(&module, &constants)?;
        let (module, info, report) = super::inline::inline_calls(&specialized, &names)?;
        let inlined = start.elapsed();
        let start = std::time::Instant::now();
        use crate::wgpu_backend::inline::{spirv_options, write_spirv};
        write_spirv(&module, &info, &constants, &spirv_options(true))?;
        Ok((
            module,
            format!(
                "{} calls, kept {} ({} functions left) in {} ms; SPIR-V checked in {} ms",
                report.inlined,
                report.kept_calls,
                report.functions,
                inlined.as_millis(),
                start.elapsed().as_millis()
            ),
        ))
    }

    /// The resident shader-module cache's key for [`Self::inlined`]'s module.
    pub fn inlined_key(self) -> String {
        format!("{}{}", self.name(), inline_cache_suffix())
    }
}

/// WRAP-RENDER: the name of `world.wgsl`'s torus switch (`override WRAP_Z`, true where the
/// world wraps in z too). It has no `@id` and is not one of the [`Specialization`]'s twelve: a
/// pipeline sets it by name, and only on a torus ([`constants_for`]), so a ring's constants are
/// exactly what they were before the switch existed.
pub const WRAP_Z: &str = "WRAP_Z";

/// [`constants`] for a world that wraps in z (`wrap_z`, a torus) or not: on a torus, with
/// [`WRAP_Z`] set too where `module` declares it (a module without it sets nothing more).
pub fn constants_for(module: &naga::Module, specialization: Specialization, wrap_z: bool) -> Vec<(String, f64)> {
    let mut out = constants(module, specialization);
    if wrap_z && module.overrides.iter().any(|(_, o)| o.name.as_deref() == Some(WRAP_Z)) {
        out.push((WRAP_Z.to_string(), 1.0));
    }
    out
}

pub fn constants(module: &naga::Module, specialization: Specialization) -> Vec<(String, f64)> {
    module
        .overrides
        .iter()
        .filter_map(|(_, item)| {
            item.id.map(|id| {
                (
                    id.to_string(),
                    if specialization.0[usize::from(id)] {
                        1.0
                    } else {
                        0.0
                    },
                )
            })
        })
        .collect()
}

/// Emit both native shader languages with real resource maps. This checks Naga
/// translation; native compiler/runtime validation still needs those platforms.
pub fn native_translation(
    module: &naga::Module,
    info: &naga::valid::ModuleInfo,
    specialization: Specialization,
) -> Result<(usize, usize)> {
    let pipeline_constants = constants(module, specialization).into_iter().collect();
    let (resolved, resolved_info) =
        naga::back::pipeline_constants::process_overrides(module, info, None, &pipeline_constants)
            .context("resolve native specialization")?;
    let (module, info) = (&*resolved, &*resolved_info);
    let mut resources = naga::back::msl::EntryPointResources::default();
    let mut hlsl = naga::back::hlsl::Options {
        fake_missing_bindings: false,
        ..Default::default()
    };
    let mut slots = BTreeMap::<&str, u8>::new();
    for (_, global) in module.global_variables.iter() {
        if let Some(binding) = global.binding {
            let ty = &module.types[global.ty].inner;
            let class = match ty {
                naga::TypeInner::Image { .. } => "texture",
                naga::TypeInner::Sampler { .. } => "sampler",
                _ => "buffer",
            };
            let slot = slots.entry(class).or_default();
            let mut target = naga::back::msl::BindTarget::default();
            match class {
                "texture" => target.texture = Some(*slot),
                "sampler" => {
                    target.sampler = Some(naga::back::msl::BindSamplerTarget::Resource(*slot))
                }
                _ => target.buffer = Some(*slot),
            }
            *slot += 1;
            resources.resources.insert(binding, target);
            hlsl.binding_map.insert(
                binding,
                naga::back::hlsl::BindTarget {
                    space: binding.group.try_into()?,
                    register: binding.binding,
                    ..Default::default()
                },
            );
            if class == "sampler" {
                hlsl.sampler_buffer_binding_map.insert(
                    naga::back::hlsl::SamplerIndexBufferKey {
                        group: binding.group,
                    },
                    naga::back::hlsl::BindTarget {
                        space: 4,
                        register: binding.group + 2,
                        ..Default::default()
                    },
                );
            }
        }
    }
    let buffer_slot = *slots.get("buffer").unwrap_or(&0);
    resources.immediates_buffer = Some(buffer_slot);
    resources.sizes_buffer = Some(buffer_slot + 1);
    hlsl.immediates_target = Some(naga::back::hlsl::BindTarget {
        space: 3,
        register: 0,
        ..Default::default()
    });
    hlsl.sampler_heap_target = naga::back::hlsl::SamplerHeapBindTargets {
        standard_samplers: naga::back::hlsl::BindTarget {
            space: 4,
            register: 0,
            ..Default::default()
        },
        comparison_samplers: naga::back::hlsl::BindTarget {
            space: 4,
            register: 1,
            ..Default::default()
        },
    };
    let mut msl = naga::back::msl::Options {
        lang_version: (2, 4),
        fake_missing_bindings: false,
        ..Default::default()
    };
    for entry in &module.entry_points {
        msl.per_entry_point_map
            .insert(entry.name.clone(), resources.clone());
    }
    let (metal, reflection) = naga::back::msl::write_string(
        module,
        info,
        &msl,
        &naga::back::msl::PipelineOptions::default(),
    )
    .context("MSL emission")?;
    ensure!(
        reflection.entry_point_names.iter().all(|name| name.is_ok()),
        "MSL entrypoint translation failed: {:?}",
        reflection.entry_point_names
    );
    let mut directx = String::new();
    let pipeline = naga::back::hlsl::PipelineOptions::default();
    let reflection = naga::back::hlsl::Writer::new(&mut directx, &hlsl, &pipeline)
        .write(module, info, None)
        .context("HLSL emission")?;
    ensure!(
        reflection.entry_point_names.iter().all(|name| name.is_ok()),
        "HLSL entrypoint translation failed: {:?}",
        reflection.entry_point_names
    );
    Ok((metal.len(), directx.len()))
}

/// Test support (WRAP-RENDER): `source` declares the torus switch and resolves with it set (the
/// pipeline path: overrides set, then the constant branches taken, `inline::specialize`), with
/// it unset too; and a ring's constants are exactly the switch-free [`constants`].
#[cfg(test)]
pub(crate) fn assert_wrap_specialises(source: &str) {
    let module = naga::front::wgsl::parse_str(source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(source)));
    let spec = Specialization::default();
    assert_eq!(constants_for(&module, spec, false), constants(&module, spec), "a ring sets no torus switch");
    for wrap_z in [false, true] {
        let set = constants_for(&module, spec, wrap_z);
        assert_eq!(set.iter().any(|(k, _)| k == WRAP_Z), wrap_z, "the torus switch is set on a torus only");
        let set: naga::back::PipelineConstants = set.into_iter().collect();
        crate::wgpu_backend::inline::specialize(&module, &set).unwrap_or_else(|e| panic!("wrap_z {wrap_z}: {e:#}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_shader_composes_and_validates() {
        for shader in ALL {
            let source = shader.runtime_source();
            assert!(!source.contains(IMPORT), "{}: an import was left in", shader.name());
            let module = naga::front::wgsl::parse_str(source)
                .unwrap_or_else(|e| panic!("{}: {}", shader.name(), e.emit_to_string(source)));
            naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::all(),
            )
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}: {:?}", shader.name(), e));
            let entry = &module.entry_points[..];
            assert_eq!(entry.len(), 1, "{}", shader.name());
            assert_eq!(entry[0].name, "main", "{}", shader.name());
            assert_eq!(entry[0].stage, shader.stage(), "{}", shader.name());
        }
    }

    #[test]
    fn the_inline_setting_names_off_all_or_functions_and_groups() {
        assert_eq!(parse_inline("off"), None);
        assert_eq!(parse_inline("all"), Some(vec![]));
        assert_eq!(parse_inline(""), Some(vec![]));
        assert_eq!(
            parse_inline("shade, sunReaches+shadeTop"),
            Some(vec!["shadeFront".to_owned(), "shadeTop".to_owned(), "sunReaches".to_owned()])
        );
        let glyph = INLINE_GROUPS.iter().find(|(g, _)| *g == "glyph").unwrap().1;
        assert_eq!(parse_inline("glyph").unwrap().len(), glyph.len());
        // The condition after `@` names [light] effects, not keep groups.
        assert_eq!(parse_inline("glyph@shadows+ao"), parse_inline("glyph"));
        assert_eq!(parse_inline("all@ao"), Some(vec![]));
        assert_eq!(parse_inline_when("glyph@ao+shadows").unwrap(), [1, 5]);
        assert_eq!(parse_inline_when("glyph").unwrap(), Vec::<usize>::new());
        assert!(parse_inline_when("glyph@fog").is_err());
    }

    #[test]
    fn a_module_imported_twice_is_spliced_once() {
        // world.wgsl imports drape_cord.wgsl, and so does nothing else; voxel.frag.wgsl
        // reaches world.wgsl through several modules.
        let source = compose("voxel.frag.wgsl").unwrap();
        assert_eq!(source.matches("struct VoxelScene {").count(), 1);
        assert_eq!(source.matches("fn cordCell(").count(), 1);
        assert!(compose("no-such.wgsl").is_err());
    }
}

/// WGPU-WALK-GAP (diagnostic, off unless its environment variables are set): the SPIR-V to
/// build `shader` from under `spec` instead of its WGSL, taken from
/// `$CUBARIUM_WALK_SPV/<name>-<spec bits>.spv` when that file exists. The module goes
/// through `wgpu::ShaderSource::SpirV`, the safe path: wgpu parses it with naga and writes it
/// out again with its own runtime checks, so this measures what an offline optimiser
/// (`spirv-opt`) changes for the driver, checks included. With `$CUBARIUM_WALK_SPV_DUMP` set,
/// every (shader, spec) asked for is written there first as naga's SPIR-V with the overrides
/// resolved and no runtime checks: the input for that optimiser. `None` builds from WGSL.
pub fn spirv_override(shader: Shader, spec: Specialization) -> Option<Vec<u32>> {
    let name = spirv_name(shader, spec);
    if let Some(dir) = std::env::var_os("CUBARIUM_WALK_SPV_DUMP") {
        dump_spirv(shader, spec, std::path::Path::new(&dir));
    }
    let dir = std::env::var_os("CUBARIUM_WALK_SPV")?;
    let path = std::path::Path::new(&dir).join(&name);
    let bytes = std::fs::read(&path).ok()?;
    if bytes.len() % 4 != 0 {
        eprintln!("walk-spv: {} is not whole words", path.display());
        return None;
    }
    eprintln!("walk-spv: {name} from {}", path.display());
    Some(
        bytes
            .chunks_exact(4)
            .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
            .collect(),
    )
}

fn spirv_name(shader: Shader, spec: Specialization) -> String {
    format!("{}-{}.spv", shader.name(), spec_bits(spec))
}

/// `spec` as twelve `0`/`1` characters, `@id(0)` first.
pub fn spec_bits(spec: Specialization) -> String {
    spec.0.iter().map(|&b| if b { '1' } else { '0' }).collect()
}

/// Write `shader` under `spec` into `dir` as `spirv_override` reads it (`<name>-<bits>.spv`):
/// naga's SPIR-V with the overrides resolved, no runtime checks, and its names (`OpName`).
pub fn dump_spirv(shader: Shader, spec: Specialization, dir: &std::path::Path) {
    let name = spirv_name(shader, spec);
    let path = dir.join(&name);
    match unchecked_spirv(shader, spec) {
        Ok(words) => {
            let bytes: Vec<u8> = words.iter().flat_map(|w| w.to_le_bytes()).collect();
            if let Err(error) = std::fs::write(&path, bytes) {
                eprintln!("walk-spv: dump {}: {error}", path.display());
            }
        }
        Err(error) => eprintln!("walk-spv: dump {name}: {error:#}"),
    }
}

fn unchecked_spirv(shader: Shader, spec: Specialization) -> Result<Vec<u32>> {
    use naga::proc::BoundsCheckPolicy::Unchecked;
    let source = shader.runtime_source();
    let module = naga::front::wgsl::parse_str(source)
        .map_err(|error| anyhow::anyhow!("{}", error.emit_to_string(source)))?;
    let info = naga::valid::Validator::new(
        naga::valid::ValidationFlags::all(),
        naga::valid::Capabilities::all(),
    )
    .validate(&module)
    .context("validate")?;
    let pipeline_constants = constants(&module, spec).into_iter().collect();
    let (module, info) =
        naga::back::pipeline_constants::process_overrides(&module, &info, None, &pipeline_constants)
            .context("resolve overrides")?;
    let options = naga::back::spv::Options {
        lang_version: (1, 6),
        bounds_check_policies: naga::proc::BoundsCheckPolicies {
            index: Unchecked,
            buffer: Unchecked,
            image_load: Unchecked,
            binding_array: Unchecked,
        },
        force_loop_bounding: false,
        emit_int_div_checks: false,
        // Function names (OpName), so an offline pass can pick functions by name.
        flags: naga::back::spv::Options::default().flags | naga::back::spv::WriterFlags::DEBUG,
        ..naga::back::spv::Options::default()
    };
    let pipeline = naga::back::spv::PipelineOptions {
        entry_point: "main".into(),
        shader_stage: shader.stage(),
    };
    naga::back::spv::write_vec(&module, &info, &options, Some(&pipeline)).context("write SPIR-V")
}
