//! WATER-RASTER (2026-10-20, `design/render-architecture-2026-10-20.md` §1.3): the render
//! core's water drawn from rastered surfaces, on either primary, after the life passes.
//!
//! 1. **Build** (`rcore_water_pass.wgsl`'s `waterPrep`, `waterCount`, `waterAlloc`,
//!    `waterEmit`, for the chunks of 16 x 16 columns the water changed in, every chunk when the
//!    slicer moved or the falling-water look changed): every face of RC-WATER's water volume
//!    open to air, one quad a cell face, over the 4^3 bricks holding water. Each chunk's quads
//!    are a range of one pool and a draw of its own (one multi-draw); a chunk that outgrows its
//!    range takes a bigger one from the pool's tail, and a pool too small for the faces grows
//!    from a read-back of the counts that never waits (WATER-SPEED: Astra's D3 and R2). Until
//!    it has, a chunk whose faces found no room keeps drawing its last whole build, so no
//!    water goes missing and pops back (WATER-SPEED-FIX).
//! 2. **Raster** (`mesh_water.wgsl`): the quads into a visibility layer at the primary's
//!    samples (the mesh's own count, or 4 on the ray primary, 1 with its antialiasing off),
//!    depth-tested against the terrain: the mesh primary's depth buffer, or a fresh one whose
//!    fragments behind the ray primary's view depth are dropped. Every ring lap in view.
//! 3. **Shade** (FREE-WATER's W-TILES: `waterTiles` writes the dry picture of every 16 x 8
//!    tile without a water sample and lists the others; `waterShade` runs a workgroup a listed
//!    tile, the same tiles' pixels as the every-pixel pass it was, so the picture is too.
//!    `CUBARIUM_WATER_TILES=0` lists every tile. Reading the core's images directly where the
//!    device has the sampled images to spare, else storage-buffer copies of them: the world's
//!    inputs leave a pass two images): the pixel's water walked once from the first entry the
//!    raster met with RC-WATER's functions; the surface terms of each distinct entry texel
//!    (up to four on one face plane) worked once a workgroup (they depend on the texel alone,
//!    but for the mirror's share); the mirror traced along each sample's own reflected ray
//!    (the 3x3 reference does; once a pixel left the reflections' silhouettes aliased past the
//!    parity bound); each distinct face texel the mirrors met (up to four) shaded once a
//!    workgroup; each sample's water laid over its own floor colour, the pixel the
//!    coverage-weighted mean, the life layer over it where it is in front of the surface. The
//!    askers of a texel find each other in a workgroup hash table; a texel's slot is its
//!    owner's rank, so the picture does not hang on the order threads ran in (WATER-SPEED). A
//!    pixel that needs more (more than four entry texels, two planes, a floor texel no mesh
//!    pass shaded nearby, life under the surface, a fifth mirror texel, a texel without a
//!    slot) is listed for **`waterExtra`** (indirect), which does every case. They write the
//!    final colour, the centre colour with its water, the water's view depth and the surface
//!    (the bloom's emitter light through the water; the wet flag).
//!    With screen water configured, `waterScreen` replaces `waterShade` and `waterExtra`,
//!    using the same tile list and rastered entries ([`super::super::render_core::screen_water`]).
#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::sync::{Arc, OnceLock};
use std::sync::atomic::{AtomicBool, Ordering};

use anyhow::{Context, Result};

use super::super::Gpu;
use super::super::render_core::{CoreLook, CoreView, screen_water::{ScreenWater, WeatherWater}};
use super::super::render_core::core_modules::CoreShader;
use super::{DEPTH, Image, LAP_STRIDE, LAPS, MeshPipelines, TORUS_LAPS, VIS, entry, group, image, layout, storage, texture, uniform};

/// The water layer's kernels, composed after the mesh shade's source; WATER-V2's screen water
/// (`waterScreen`) after them.
pub(crate) const WATER: &str = concat!(
    include_str!("../../../shaders/rcore_water_pass.wgsl"),
    "\n",
    include_str!("../../../shaders/rcore_water_screen.wgsl")
);

/// Screen water draws one pass. Today's mirror draws shade and extra together.
/// Tools warm both looks so captures can switch without another compile.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WaterPasses {
    Screen,
    Today,
    Both,
}

/// All copies of one mesh (including future worlds on the same core) see the
/// same ordinary water shaders. A hosted core starts with one complete look,
/// so there's at most one more build to claim. Frames only read published slots.
#[derive(Default)]
struct WaterShaders {
    device: u64,
    screen: [OnceLock<wgpu::ComputePipeline>; 2],
    today: [OnceLock<[wgpu::ComputePipeline; 2]>; 2],
    claimed: AtomicBool,
    // A new world may have requested another look before its first picture.
    initial: (Option<ScreenWater>, Option<WeatherWater>),
}

/// Traced water for one sample count. Publish the mirror passes as a pair.
#[derive(Clone, Default)]
pub(crate) struct WaterRtx {
    screen: Option<wgpu::ComputePipeline>,
    today: Option<[wgpu::ComputePipeline; 2]>,
}

#[cfg(feature = "rtx")]
impl WaterRtx {
    pub(super) fn missing(ready: Option<&Self>, want: WaterPasses) -> Option<WaterPasses> {
        let screen = want != WaterPasses::Today && ready.is_none_or(|p| p.screen.is_none());
        let today = want != WaterPasses::Screen && ready.is_none_or(|p| p.today.is_none());
        match (screen, today) {
            (true, true) => Some(WaterPasses::Both),
            (true, false) => Some(WaterPasses::Screen),
            (false, true) => Some(WaterPasses::Today),
            (false, false) => None,
        }
    }

    pub(super) fn compiles(&self) -> usize {
        usize::from(self.screen.is_some()) + 2 * usize::from(self.today.is_some())
    }

    pub(super) fn absorb(&mut self, other: &Self) -> bool {
        let before = self.compiles();
        if self.screen.is_none() {
            self.screen = other.screen.clone();
        }
        if self.today.is_none() {
            self.today = other.today.clone();
        }
        self.compiles() != before
    }
}

pub(crate) const RASTER: &str = include_str!("../../../shaders/mesh_water.wgsl");
/// WATER-SPEED: the mirror's rays in hardware (`rcReflectHit` over RTX-APP's structures).
#[cfg(feature = "rtx")]
const WATER_RTX: &str = include_str!("../../../shaders/rcore_water_rtx.wgsl");

/// WATER-SPEED: the shade's reads of the core's images on a device with the sampled images to
/// spare (`direct`), in place of the storage-buffer copies between the shader's markers.
const DIRECT: &str = "
@group(2) @binding(21) var mwFinalT: texture_2d<f32>;
@group(2) @binding(22) var mwLifeT: texture_2d<f32>;
@group(2) @binding(23) var mwSurfaceT: texture_2d<u32>;
@group(2) @binding(30) var mwCentreT: texture_2d<f32>;
fn mwFinalAt(q: vec2<i32>) -> vec4<f32> { return textureLoad(mwFinalT, q, 0); }
fn mwCentreAt(q: vec2<i32>) -> vec4<f32> { return textureLoad(mwCentreT, q, 0); }
fn mwLifeAt(q: vec2<i32>) -> vec4<f32> {
    if (mwc.k.z < 0.5) { return vec4(0.0); }
    return textureLoad(mwLifeT, q, 0);
}
fn mwSurfaceAt(q: vec2<i32>) -> vec4<u32> { return textureLoad(mwSurfaceT, q, 0); }
";

/// Sampled images a shader stage needs for the shade to read the core's four images directly:
/// the world's, the two visibilities and those four.
pub(crate) const DIRECT_SAMPLED_TEXTURES: u32 = super::super::WORLD_SAMPLED_TEXTURES + 6;

/// Whether this device's water shade reads the core's images directly (no copies).
pub(crate) fn direct(gpu: &Gpu) -> bool {
    gpu.device.limits().max_sampled_textures_per_shader_stage >= DIRECT_SAMPLED_TEXTURES
}

/// The shade's source with the copies' reads swapped for direct ones.
pub(crate) fn direct_source(ms_source: &str) -> Result<String> {
    let (a, b) = ("// <water copies>", "// </water copies>");
    let start = ms_source.find(a).ok_or_else(|| anyhow::anyhow!("rcore_water_pass.wgsl has no copies marker"))?;
    let end = ms_source.find(b).ok_or_else(|| anyhow::anyhow!("rcore_water_pass.wgsl has no copies end marker"))? + b.len();
    Ok(format!("{}{DIRECT}{}", &ms_source[..start], &ms_source[end..]))
}

/// The water shade's source for a device that traces rays (the hardware sun's structures in
/// group 3): the core's `rcSun` and `rcReflectHit` renamed their march's names, the hardware's
/// in their place (`mesh_rtx.wgsl`, `rcore_water_rtx.wgsl`); the copies swapped for direct
/// reads where the device has the images.
#[cfg(feature = "rtx")]
pub(crate) fn rtx_source(multisampled: bool, direct: bool) -> Result<String> {
    let core = super::super::render_core::source()?;
    anyhow::ensure!(core.matches("fn rcSun(").count() == 1, "rcore.wgsl: expected one `fn rcSun(`");
    anyhow::ensure!(core.matches("fn rcReflectHit(").count() == 1, "rcore_water.wgsl: expected one `fn rcReflectHit(`");
    let core = core.replace("fn rcSun(", "fn rcSunMarch(").replace("fn rcReflectHit(", "fn rcReflectHitMarch(");
    // Water shares one set of pipelines across suns. Keep the mesh's trace, replacing
    // its fixed-mode entry and the unused probe with the water's per-frame entry.
    let (trace, _) = super::rtx::RTX.split_once("fn rcSun(").ok_or_else(|| anyhow::anyhow!("mesh_rtx.wgsl: missing rcSun"))?;
    let mut s = format!("enable wgpu_ray_query;\n{core}\n{}\n{trace}\n{WATER_RTX}\n{WATER}", super::SHADE);
    if direct {
        s = direct_source(&s)?;
    }
    Ok(if multisampled { s } else { super::one_sample(&s) })
}

/// The pool's first size, quads per column of the world (`W x D`); it grows as the water needs.
const QUADS_PER_COLUMN: u64 = 4;
/// Columns a side of a chunk of the surfaces (`rcore_water_pass.wgsl`'s `MW_CHUNK`).
pub(crate) const CHUNK: u32 = 16;
/// Cells past an edit whose faces it can change (a face reads its neighbour's box; look B's
/// field cells read their neighbours' falls).
const EDIT_REACH: u32 = 2;
/// The water shade's block (`MwCam`): the view-projection, `k`, `rows`, then WATER-V2's rows.
const SHADE_BLOCK: u64 = 96 + 16 * super::super::render_core::screen_water::ROWS as u64;
/// Records after which a read-back of the build's counts that never came back (its encoder
/// was dropped) is given up and made anew.
const READ_PATIENCE: u32 = 240;

/// The water layer's pipelines (within [`MeshPipelines`]): its layouts always, the pipelines
/// as they are first needed or warmed.
#[derive(Clone)]
pub(crate) struct WaterPipelines {
    build_layout: wgpu::BindGroupLayout,
    /// The shades' group 2, one sample and multisampled: the tile-listed shade's (the list it
    /// appends to, read-write); the extra pass reads that list read-only, beside its use as
    /// the indirect arguments.
    shade_layouts: [wgpu::BindGroupLayout; 2],
    extra_layouts: [wgpu::BindGroupLayout; 2],
    raster_layout: wgpu::BindGroupLayout,
    raster_pl: wgpu::PipelineLayout,
    raster_module: wgpu::ShaderModule,
    /// The build's four kernels: `waterPrep`, `waterCount`, `waterAlloc`, `waterEmit`.
    build: Option<[wgpu::ComputePipeline; 4]>,
    shaders: Arc<WaterShaders>,
    /// The tile pass before either shade (`waterTiles`).
    tiles: [Option<wgpu::ComputePipeline>; 2],
    rasters: HashMap<(u32, bool), wgpu::RenderPipeline>,
    /// The shade's own modules (one sample, multisampled) where it reads the core's images
    /// directly; the mesh shade's otherwise.
    modules: Option<[CoreShader; 2]>,
}

impl WaterPipelines {
    pub(crate) fn new(gpu: &Gpu, raster_cam_layout: &wgpu::BindGroupLayout, lap_layout: &wgpu::BindGroupLayout, ms_source: &str, look: Option<&CoreLook>) -> Result<Self> {
        use wgpu::ShaderStages as St;
        use wgpu::TextureFormat as F;
        let cs = St::COMPUTE;
        let rw = |read_only: bool| wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let f2 = || texture(wgpu::TextureSampleType::Float { filterable: false }, false, wgpu::TextureViewDimension::D2);
        let u2 = |ms: bool| texture(wgpu::TextureSampleType::Uint, ms, wgpu::TextureViewDimension::D2);
        let build_layout = layout(gpu, "water build", &[
            entry(29, rw(false), cs),
            entry(32, rw(false), cs),
            entry(33, rw(false), cs),
            entry(34, rw(false), cs),
            entry(35, rw(true), cs),
        ]);
        // The world's inputs leave the pass two images (the visibilities); the core's images
        // come as storage-buffer copies, or as themselves where the device has the images.
        let direct = direct(gpu);
        let read = |i: u32, uint: bool| {
            if !direct {
                entry(i, rw(true), cs)
            } else if uint {
                entry(i, u2(false), cs)
            } else {
                entry(i, f2(), cs)
            }
        };
        let shade_layout = |ms: bool, extra: bool| {
            let list = if extra { entry(4, rw(true), cs) } else { entry(31, rw(false), cs) };
            // W-TILES: the shade's tile list (the extra pass reads none).
            let tiles = (!extra).then(|| entry(38, rw(false), cs));
            let entries = [
                entry(8, u2(ms), cs),
                entry(11, rw(false), cs),
                entry(15, uniform(false), cs),
                entry(20, u2(ms), cs),
                read(21, false),
                read(22, false),
                read(23, true),
                read(30, false),
                list,
                entry(24, storage(F::Rgba16Float), cs),
                entry(25, storage(F::Rgba16Float), cs),
                entry(26, storage(F::R32Float), cs),
                entry(27, storage(F::Rgba32Uint), cs),
                entry(28, uniform(false), cs),
                super::super::work_count::layout_entry(36, cs),
                entry(19, rw(false), cs),
                entry(37, rw(false), cs),
            ];
            let entries: Vec<_> = entries.into_iter().chain(tiles).collect();
            layout(gpu, if extra { "water extra" } else { "water shade" }, &entries)
        };
        let shade_layouts = [false, true].map(|ms| shade_layout(ms, false));
        let extra_layouts = [false, true].map(|ms| shade_layout(ms, true));
        let raster_layout = layout(gpu, "water raster", &[
            entry(0, rw(true), St::VERTEX),
            entry(1, f2(), St::FRAGMENT),
            entry(2, uniform(false), St::VERTEX_FRAGMENT),
        ]);
        let raster_pl = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water raster"),
            bind_group_layouts: &[Some(raster_cam_layout), Some(lap_layout), Some(&raster_layout)],
            immediate_size: 0,
        });
        let raster_module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water raster"),
            source: wgpu::ShaderSource::Wgsl(RASTER.into()),
        });
        let modules = if direct {
            let ms = direct_source(ms_source)?;
            let one = super::one_sample(&ms);
            Some([one, ms].map(|s| CoreShader::new(gpu, "water shade", s)))
        } else {
            None
        };
        Ok(Self {
            build_layout,
            shade_layouts,
            extra_layouts,
            raster_layout,
            raster_pl,
            raster_module,
            build: None,
            shaders: Arc::new(WaterShaders {
                device: gpu.id(),
                initial: look.map_or((None, None), |l| (l.water_screen, l.water_weather)),
                ..Default::default()
            }),
            tiles: [None, None],
            rasters: HashMap::new(),
            modules,
        })
    }
}

impl MeshPipelines {
    fn water_compute(&self, gpu: &Gpu, label: &str, entry_point: &str, ms: bool, group2: &wgpu::BindGroupLayout) -> wgpu::ComputePipeline {
        let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[Some(&self.world_layout), Some(&self.cam_layout), Some(group2)],
            immediate_size: 0,
        });
        let constants: Vec<(&str, f64)> = self.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        let shader = self.water.modules.as_ref().map_or(&self.shade_modules[usize::from(ms)], |m| &m[usize::from(ms)]);
        let (module, constants) = shader.for_pipeline(gpu, &[entry_point], &constants);
        crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            module: &module,
            entry_point: Some(entry_point),
            compilation_options: wgpu::PipelineCompilationOptions {
                constants,
                ..Default::default()
            },
            cache: gpu.disk_pipeline_cache(),
        })
    }

    pub(crate) fn make_water_build(&self, gpu: &Gpu) -> [wgpu::ComputePipeline; 4] {
        ["waterPrep", "waterCount", "waterAlloc", "waterEmit"].map(|e| self.water_compute(gpu, "water build", e, true, &self.water.build_layout))
    }

    /// WATER-SPEED: the water shade and extra passes (one sample where not `multisampled`)
    /// whose mirror rays and sun are traced over the hardware sun's structures (`rt`, group
    /// 3). Blocks for as long as the driver takes (RtxPipelines::build, off the frame path).
    /// WARM-KEY: one sample count a call, so a set compiles only the count it draws.
    #[cfg(feature = "rtx")]
    pub(crate) fn compile_water_rtx(&self, gpu: &Gpu, rt: &wgpu::BindGroupLayout, multisampled: bool, want: WaterPasses) -> Result<WaterRtx> {
        let direct = self.water.modules.is_some();
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("water rtx shade"),
            source: wgpu::ShaderSource::Wgsl(rtx_source(multisampled, direct)?.into()),
        });
        let constants: Vec<(&str, f64)> = self.constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
        // `kind`: 0 today's shade, 1 its extra pass, 2 WATER-V2's screen water (the shade's group).
        let make = |ms: bool, kind: u32| -> Result<wgpu::ComputePipeline> {
            let extra = kind == 1;
            let group2 = if extra { &self.water.extra_layouts[usize::from(ms)] } else { &self.water.shade_layouts[usize::from(ms)] };
            let layout = gpu.device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("water rtx shade"),
                bind_group_layouts: &[Some(&self.world_layout), Some(&self.cam_layout), Some(group2), Some(rt)],
                immediate_size: 0,
            });
            // APP-LEAK: a ray-query compile waits its turn (`pipeline_cache::ray_query_turn`):
            // a cold one holds the driver's memory while it compiles (WATER-RQ: `waterExtra`
            // ~10 s and under 1 GB on a 3070, from 2.5 min and 5.5 GB before its shades and
            // lights were called from one place each).
            crate::pipeline_cache::ray_query_turn(|| {
                gpu.validated("water rtx shade", || {
                    Ok(crate::pipeline_cache::compute_pipeline(&gpu.device, &wgpu::ComputePipelineDescriptor {
                        label: Some(["water rtx shade", "water rtx extra", "water rtx screen"][kind as usize]),
                        layout: Some(&layout),
                        module: &module,
                        entry_point: Some(["waterShade", "waterExtra", "waterScreen"][kind as usize]),
                        compilation_options: wgpu::PipelineCompilationOptions {
                            constants: &constants,
                            ..Default::default()
                        },
                        cache: gpu.disk_pipeline_cache(),
                    }))
                })
            })
        };
        let ms = multisampled;
        std::thread::scope(|s| {
            let today = (want != WaterPasses::Screen).then(|| [0, 1].map(|kind| s.spawn(move || make(ms, kind))));
            let screen = (want != WaterPasses::Today).then(|| s.spawn(move || make(ms, 2)));
            let join = |j: std::thread::ScopedJoinHandle<'_, Result<wgpu::ComputePipeline>>| {
                j.join().unwrap_or_else(|_| Err(anyhow::anyhow!("a water rtx compile panicked")))
            };
            let today = today.map(|jobs| jobs.map(join));
            let screen = screen.map(join).transpose()?;
            let today = match today {
                Some([shade, extra]) => Some([shade?, extra?]),
                None => None,
            };
            Ok(WaterRtx { screen, today })
        })
    }

    pub(crate) fn make_water_shade(&self, gpu: &Gpu, ms: bool, extra: bool) -> wgpu::ComputePipeline {
        let (label, entry, layouts) = if extra {
            ("water extra", "waterExtra", &self.water.extra_layouts)
        } else {
            ("water shade", "waterShade", &self.water.shade_layouts)
        };
        self.water_compute(gpu, label, entry, ms, &layouts[usize::from(ms)])
    }

    /// WATER-V2's screen water (`waterScreen`), one sample or multisampled: the shade's layout,
    /// its one sun query the march (the hardware's comes with `compile_water_rtx`).
    pub(crate) fn make_water_screen(&self, gpu: &Gpu, ms: bool) -> wgpu::ComputePipeline {
        self.water_compute(gpu, "water screen", "waterScreen", ms, &self.water.shade_layouts[usize::from(ms)])
    }

    /// W-TILES' tile pass (`waterTiles`), one sample or multisampled: the shade's layout, never
    /// the hardware's (it traces nothing).
    pub(crate) fn make_water_tiles(&self, gpu: &Gpu, ms: bool) -> wgpu::ComputePipeline {
        self.water_compute(gpu, "water tiles", "waterTiles", ms, &self.water.shade_layouts[usize::from(ms)])
    }

    pub(crate) fn make_water_raster(&self, gpu: &Gpu, samples: u32, ray: bool) -> wgpu::RenderPipeline {
        let w = &self.water;
        let mut constants = vec![("RAY_DEPTH", if ray { 1.0 } else { 0.0 })];
        if self.wrap_z {
            constants.push((super::super::shader::WRAP_Z, 1.0));
        }
        crate::pipeline_cache::render_pipeline(&gpu.device, &wgpu::RenderPipelineDescriptor {
            label: Some("water raster"),
            layout: Some(&w.raster_pl),
            vertex: wgpu::VertexState {
                module: &w.raster_module,
                entry_point: Some("vs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                buffers: &[],
            },
            fragment: Some(wgpu::FragmentState {
                module: &w.raster_module,
                entry_point: Some("fs"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &constants,
                    ..Default::default()
                },
                targets: &[Some(wgpu::ColorTargetState {
                    format: VIS,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            // Both sides: a box seen from inside (a camera under the surface) still has a face.
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleList,
                cull_mode: None,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: samples,
                ..Default::default()
            },
            multiview_mask: None,
            cache: gpu.disk_pipeline_cache(),
        })
    }

    /// Both sample counts must be ready before a live switch, including an AA edit
    /// on the next frame. The mirror shade always travels with its extra pass.
    pub fn has_water(&self, want: WaterPasses) -> bool {
        let shaders = &self.water.shaders;
        (want == WaterPasses::Today || shaders.screen.iter().all(|s| s.get().is_some()))
            && (want == WaterPasses::Screen || shaders.today.iter().all(|s| s.get().is_some()))
    }

    /// Select the water to draw in this hosted frame and its idle key. A missing
    /// look stays requested in the controls. Only the first caller gets a build
    /// to run on a warm worker, even on a failed build or thread launch.
    pub fn select_water(&self, look: &mut CoreLook, previous: Option<&CoreLook>) -> Option<WaterPasses> {
        let want = look.water_passes();
        if !look.water || self.has_water(want) {
            return None;
        }
        let shaders = &self.water.shaders;
        (look.water_screen, look.water_weather) = previous
            .filter(|p| p.water_passes() != want)
            .map_or(shaders.initial, |p| (p.water_screen, p.water_weather));
        shaders.claimed.compare_exchange(false, true, Ordering::Relaxed, Ordering::Relaxed).is_ok().then_some(want)
    }

    /// Add the other ordinary water look off the frame path. The shared build,
    /// raster and tile passes were already compiled by the core.
    pub fn warm_water_look(&self, gpu: &Gpu, want: WaterPasses) -> Result<()> {
        anyhow::ensure!(self.water.shaders.device == gpu.id(), "the water pipelines were built on another device");
        crate::pipeline_cache::compile_turn(|| {
            for ms in [true, false] {
                self.warm_water_shaders(gpu, ms, want)?;
            }
            Ok(())
        })
    }

    /// The common passes and just the requested shade. Only direct callers
    /// using cold mesh pipelines need to compile here.
    fn water_ready(&mut self, gpu: &Gpu, samples: u32, ray: bool, screen: bool, traced: bool) {
        if self.water.build.is_none() {
            self.water.build = Some(self.make_water_build(gpu));
        }
        let ms = samples > 1;
        let i = usize::from(ms);
        let shaders = &self.water.shaders;
        if !traced && !screen && shaders.today[i].get().is_none() {
            let _ = shaders.today[i].set([false, true].map(|extra| self.make_water_shade(gpu, ms, extra)));
        }
        if !traced && screen && shaders.screen[i].get().is_none() {
            let _ = shaders.screen[i].set(self.make_water_screen(gpu, ms));
        }
        if self.water.tiles[i].is_none() {
            self.water.tiles[i] = Some(self.make_water_tiles(gpu, ms));
        }
        if !self.water.rasters.contains_key(&(samples, ray)) {
            let r = self.make_water_raster(gpu, samples, ray);
            self.water.rasters.insert((samples, ray), r);
        }
    }

    fn warm_water_shaders(&self, gpu: &Gpu, ms: bool, want: WaterPasses) -> Result<()> {
        let shaders = &self.water.shaders;
        let i = usize::from(ms);
        if want != WaterPasses::Screen && shaders.today[i].get().is_none() {
            let make = |extra| gpu.validated("water shade", || Ok(self.make_water_shade(gpu, ms, extra)));
            let (shade, extra) = std::thread::scope(|s| {
                let thread = crate::pipeline_cache::spawn_compile(s, "cubarium-water-extra", || make(true));
                let shade = make(false);
                let extra = match thread {
                    Ok(t) => t.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the water extra compile panicked"))),
                    Err(_) => make(true),
                };
                (shade, extra)
            });
            let _ = shaders.today[i].set([shade?, extra?]);
        }
        if want != WaterPasses::Today && shaders.screen[i].get().is_none() {
            let _ = shaders.screen[i].set(gpu.validated("water screen", || Ok(self.make_water_screen(gpu, ms)))?);
        }
        Ok(())
    }

    /// The selected shaders compile beside the shared build and tile passes.
    pub(crate) fn warm_water(&mut self, gpu: &Gpu, samples: u32, want: WaterPasses) -> Result<()> {
        let ms = samples > 1;
        let (shaders, build, tiles) = std::thread::scope(|s| {
            let p = &*self;
            let make = move || p.warm_water_shaders(gpu, ms, want);
            let thread = crate::pipeline_cache::spawn_compile(s, "cubarium-water-shade", make);
            let build = if p.water.build.is_none() {
                Some(gpu.validated("water build", || Ok(p.make_water_build(gpu))))
            } else {
                None
            };
            let tiles = gpu.validated("water tiles", || Ok(p.make_water_tiles(gpu, ms)));
            let shaders = match thread {
                Ok(t) => t.join().unwrap_or_else(|_| Err(anyhow::anyhow!("the water shade compile panicked"))),
                Err(_) => make(),
            };
            (shaders, build, tiles)
        });
        if let Some(build) = build {
            self.water.build = Some(build?);
        }
        self.water.tiles[usize::from(ms)] = Some(tiles?);
        shaders?;
        for (n, ray) in [(samples, false), (4, true)] {
            if !self.water.rasters.contains_key(&(n, ray)) {
                let r = gpu.validated("water raster", || Ok(self.make_water_raster(gpu, n, ray)))?;
                self.water.rasters.insert((n, ray), r);
            }
        }
        Ok(())
    }
}

/// The render core's images the water layer reads and writes, at the picture's size.
pub(crate) struct WaterIo<'a> {
    /// The centre colour (the mesh's main texel), the antialiased dry picture, the life layer
    /// (premultiplied; drawn this frame or not) and the surface after the life passes, all
    /// rgba16float but the surface (rgba32uint); the core's view depth.
    pub colour: &'a wgpu::Texture,
    pub final_: &'a wgpu::Texture,
    pub life: &'a wgpu::Texture,
    pub life_drawn: bool,
    pub surface: &'a wgpu::Texture,
    pub depth: &'a wgpu::TextureView,
    /// What the shade writes: the final colour, the centre colour with its water, the water's
    /// view depth and the surface.
    pub out_final: &'a wgpu::TextureView,
    /// A one-texel binding when the diagnostic centre sample is off.
    pub out_centre: &'a wgpu::TextureView,
    pub write_centre: bool,
    pub out_water: &'a wgpu::TextureView,
    pub out_surface: &'a wgpu::TextureView,
    /// The sky passes' camera block (their sky in the mirror).
    pub sky: &'a wgpu::Buffer,
}

/// The mesh primary's own images the water reads: its visibility, its depth buffer (the water
/// tests against it) and its main texels' keys, at `samples`.
pub(crate) struct MeshInputs<'a> {
    pub vis: &'a wgpu::TextureView,
    pub depth: &'a wgpu::TextureView,
    pub keys: &'a wgpu::Buffer,
    /// WATER-FAR: the floors under the water the mesh's extra pass lent, and each pixel's
    /// entry (`mesh_shade.wgsl`'s `msFloors`, `msFloorAt`).
    pub floors: &'a wgpu::Buffer,
    pub floor_at: &'a wgpu::Buffer,
    /// This sample count's water passes, group 3 and the mesh's current sun mode.
    /// Both receivers march until the traced mode is ready.
    pub rt: Option<(&'a WaterRtx, &'a wgpu::BindGroup, u32)>,
    /// Bumped whenever the mesh makes these anew (a sample or size switch): the key of the
    /// groups that bind them.
    pub epoch: u64,
}

/// What one frame of the water layer draws.
pub(crate) struct WaterFrame<'a> {
    pub view: &'a CoreView,
    pub size: (u32, u32),
    pub samples: u32,
    /// The falling-water look's code (`StreamLook`), which the boxes depend on.
    pub look: u32,
    /// Texels a voxel.
    pub s: u32,
    pub sky_on: bool,
    /// Which allocation of the core's targets these are (ASTRA D2: part of the key, so the
    /// groups rebind however many frames the water sat out while they were replaced).
    pub generation: u64,
    /// WATER-V2: the screen water's block rows (`ScreenWater::block`) in place of today's
    /// shade and extra passes; `None` draws today's water.
    pub screen: Option<[[f32; 4]; super::super::render_core::screen_water::ROWS]>,
}

struct Targets {
    /// The picture's size, samples, the mesh's attach epoch (none: the core is the primary),
    /// the core targets' generation, the pool's generation, and whether traced water needs a list.
    key: ((u32, u32), u32, Option<u64>, u64, u32, bool),
    vis: Image,
    depth: Option<Image>,
    /// The copies the shade reads (rows of `rows.0` texels; the surface's `rows.1`), and the
    /// pixels it leaves to the extra pass.
    copies: Option<[wgpu::Buffer; 4]>,
    list: wgpu::Buffer,
    /// W-TILES: the tile list (`MwTiles`) and its head copied out as the shade's indirect
    /// arguments.
    tiles: wgpu::Buffer,
    tile_args: wgpu::Buffer,
    rows: (u32, u32),
    raster_group: wgpu::BindGroup,
    shade_group: wgpu::BindGroup,
    extra_group: wgpu::BindGroup,
}

/// A renderer switch from the environment: `0`, `off` or `false` is off, anything else on,
/// unset `default`.
pub(crate) fn env_switch(name: &str, default: bool) -> bool {
    std::env::var(name).map_or(default, |v| !matches!(v.trim(), "0" | "off" | "false"))
}

/// Texels a row of a `bpp`-byte image's copy into a buffer holds (rows padded to 256 bytes).
fn row_texels(width: u32, bpp: u32) -> u32 {
    (width * bpp).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT) / bpp
}

/// The most quads the pool can grow to (the device's storage binding).
fn pool_limit(gpu: &Gpu) -> u64 {
    (gpu.device.limits().max_storage_buffer_binding_size as u64 / 8).min(u64::from(u32::MAX / 2))
}

/// The pool the chunks' surfaces live in, and its layout's generation.
struct Pool {
    quads: wgpu::Buffer,
    size: u32,
    generation: u32,
    build_group: wgpu::BindGroup,
}

/// The read-back of a build's counts (`MwAlloc`: tail, pool, overflow), mapped as the frame's
/// encoder is submitted; never waited for.
struct Counts {
    read: wgpu::Buffer,
    ready: std::sync::Arc<std::sync::atomic::AtomicBool>,
    got: std::sync::Arc<std::sync::Mutex<Option<[u32; 4]>>>,
    waited: u32,
    /// A build ran whose counts no read-back has taken yet (one is queued at the next frame,
    /// with or without a build: a held chunk waits on it).
    owed: bool,
}

impl Counts {
    fn new(gpu: &Gpu) -> Self {
        Self {
            read: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("water build counts"),
                size: 16,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            ready: std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true)),
            got: Default::default(),
            waited: 0,
            owed: false,
        }
    }
}

/// WATER-FAR: one counted frame of the water's shade and extra passes
/// (`rcore_water_pass.wgsl`'s `MW_N_*`) and its draws.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterCounts {
    /// Shade: pixels with water samples; written with their water; whose walk found none.
    pub pixels: u32,
    pub shaded: u32,
    pub no_water: u32,
    /// Listed for the extra pass: more than four entry texels or two planes; a floor texel no
    /// mesh pass shaded nearby; life under the surface; a third or fourth texel without a
    /// slot; a fifth mirror texel.
    pub listed_keys: u32,
    pub listed_floor: u32,
    pub listed_life: u32,
    pub listed_terms: u32,
    pub listed_hits: u32,
    /// Shade: entry texels asked for in the shared table; terms worked in a slot, and by a
    /// thread for itself.
    pub asks: u32,
    pub terms_slot: u32,
    pub terms_own: u32,
    /// Shade: samples with a mirror share; of them, taking a face texel's shade
    /// (`mwSameTexel`), the sky after two sky traces, or traced (and of those, met the sky).
    pub mirrors: u32,
    pub same_texel: u32,
    pub sky_skips: u32,
    pub traces: u32,
    pub trace_sky: u32,
    /// Shade: distinct mirror texels a pixel met (summed); shaded in a slot, and by a thread
    /// for itself.
    pub hits: u32,
    pub hit_slot: u32,
    pub hit_own: u32,
    /// Shade: work units (terms, traces, mirror shades) summed over threads, and each
    /// workgroup's largest x 128 (their ratio: how much of a workgroup's time its threads
    /// work); the largest any thread took; workgroups with any water.
    pub units: u32,
    pub wg_max_units: u32,
    pub units_max: u32,
    pub wg_wet: u32,
    /// WATER-FAR: the samples the mesh's listed pixels under water asked to lend their floors
    /// for, room or not, and the room there was (`msFloors`). Past the room (WATER-FAR-3) no
    /// pixel lent that frame.
    pub floor_want: u32,
    pub floor_room: u32,
    /// Shade: the walks' cell steps, the marches' (`rcFirst`), sun queries, mirror rays the
    /// hardware traced and those that fell back to the march.
    pub walk_steps: u32,
    pub march_steps: u32,
    pub suns: u32,
    pub tlas: u32,
    pub tlas_march: u32,
    /// Extra: pixels, walks, mirror rays, mirror texels shaded, floor texels shaded, and the
    /// same steps, suns and rays as the shade's.
    pub x_pixels: u32,
    pub x_walks: u32,
    pub x_traces: u32,
    pub x_hit_shades: u32,
    pub x_floors: u32,
    pub x_walk_steps: u32,
    pub x_march_steps: u32,
    pub x_suns: u32,
    pub x_tlas: u32,
    pub x_tlas_march: u32,
    /// WATER-EXTRA: the extra pass's cell steps (walks' and marches') a thread: the most any
    /// took, and how many threads took < 32, < 128, < 512 and more.
    pub x_steps_max: u32,
    pub x_steps_hist: [u32; 4],
    /// The chunks with a draw, of all, and their quads (a lap's); the ring laps drawn.
    pub chunks_drawn: u32,
    pub quads_drawn: u32,
    /// The chunk draws the raster issued over every lap (with the chunks out of view culled).
    pub chunk_draws: u32,
    pub chunks: u32,
    pub laps: u32,
}

impl WaterCounts {
    /// WATER-EXTRA: why pixels went to the extra pass and what each took there, as report lines.
    pub fn extra_report(&self) -> Vec<String> {
        let per = |a: u32| if self.x_pixels == 0 { 0.0 } else { f64::from(a) / f64::from(self.x_pixels) };
        let listed = self.listed_keys + self.listed_floor + self.listed_life + self.listed_terms + self.listed_hits;
        let h = self.x_steps_hist;
        vec![
            format!(
                "listed {listed} of {} water pixels (shade wrote {}): keys/planes {}, floor {}, life {}, terms {}, fifth mirror texel {}",
                self.pixels, self.shaded, self.listed_keys, self.listed_floor, self.listed_life, self.listed_terms, self.listed_hits
            ),
            format!(
                "extra {} px, a pixel: {:.2} walks ({:.1} steps), {:.2} mirror rays ({:.2} TLAS, {:.3} fell back; {:.1} march steps), {:.2} mirror texels shaded, {:.2} floor texels shaded, {:.2} sun queries",
                self.x_pixels,
                per(self.x_walks),
                per(self.x_walk_steps),
                per(self.x_traces),
                per(self.x_tlas),
                per(self.x_tlas_march),
                per(self.x_march_steps),
                per(self.x_hit_shades),
                per(self.x_floors),
                per(self.x_suns)
            ),
            format!(
                "extra steps a thread: max {}, threads < 32: {}, < 128: {}, < 512: {}, more: {}",
                self.x_steps_max, h[0], h[1], h[2], h[3]
            ),
            format!(
                "shade for scale: {} px, a pixel: {:.2} mirror rays, {:.1} walk steps, {:.1} march steps, {:.2} sun queries",
                self.pixels,
                if self.pixels == 0 { 0.0 } else { f64::from(self.traces) / f64::from(self.pixels) },
                if self.pixels == 0 { 0.0 } else { f64::from(self.walk_steps) / f64::from(self.pixels) },
                if self.pixels == 0 { 0.0 } else { f64::from(self.march_steps) / f64::from(self.pixels) },
                if self.pixels == 0 { 0.0 } else { f64::from(self.suns) / f64::from(self.pixels) }
            ),
        ]
    }
}

/// The water layer of one render core ([`super::super::render_core::RenderCore`]).
pub struct WaterLayer {
    world: [u32; 3],
    /// WRAP-RENDER: the world wraps in z too (a torus): laps in z, z edits wrap.
    wrap_z: bool,
    pool: Pool,
    /// Per chunk: its range of the pool and counts (`MwChunk`), and its draw.
    chunk_meta: wgpu::Buffer,
    chunk_args: wgpu::Buffer,
    alloc: wgpu::Buffer,
    build_list: wgpu::Buffer,
    chunks: (u32, u32),
    /// The chunks to rebuild at the next frame, and how many the last build took.
    dirty: Vec<bool>,
    last_built: u32,
    /// The pool must be laid out afresh (every range empty) at the next build.
    relayout: bool,
    counts: Counts,
    raster_cam: wgpu::Buffer,
    raster_cam_group: wgpu::BindGroup,
    laps_group: wgpu::BindGroup,
    raster_k: wgpu::Buffer,
    shade_k: wgpu::Buffer,
    dummy_vis: [Image; 2],
    dummy_keys: wgpu::Buffer,
    /// The visible top and look the quads were built for.
    built: Option<(u32, u32)>,
    /// Whether 4x visibility and depth are supported (the ray primary's samples).
    msaa: bool,
    targets: Option<Targets>,
    /// The extra pass's list head, copied each frame (how many pixels it took), and W-TILES'
    /// (how many tiles the shade took).
    head_read: wgpu::Buffer,
    /// W-TILES: the shade only over the tiles holding water (off: every tile listed).
    tiles: bool,
    /// WATER-FAR: the shade and extra passes' work counters (`rcore_water_pass.wgsl`'s
    /// `mwCount`), and the last frame's laps and chunks with a draw (the chunks a read-back,
    /// made while counting).
    counter: super::super::work_count::WorkCounter,
    last_laps: u32,
    /// WATER-FAR: draw only the chunks in view on each lap ([`WaterLayer::set_cull_chunks`]),
    /// and the chunk draws the last frame issued.
    cull_chunks: bool,
    last_chunk_draws: u32,
}

impl WaterLayer {
    #[cfg(test)]
    pub(crate) fn extra_list_bytes(&self) -> Option<u64> {
        self.targets.as_ref().map(|t| t.list.size())
    }

    /// FREE-CAM-OOM: drop the images, lists and groups sized by the picture (made again on
    /// the next frame).
    pub(crate) fn release_targets(&mut self) {
        self.targets = None;
    }

    pub(crate) fn new(gpu: &Gpu, pipes: &MeshPipelines, world: [u32; 3]) -> Self {
        let chunks = (world[0].div_ceil(CHUNK), world[2].div_ceil(CHUNK));
        let n = u64::from(chunks.0 * chunks.1);
        let storage_buffer = |label: &str, size: u64, extra: wgpu::BufferUsages| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC | extra,
                mapped_at_creation: false,
            })
        };
        let chunk_meta = storage_buffer("water chunks", 16 * n, wgpu::BufferUsages::empty());
        let chunk_args = storage_buffer("water chunk draws", 16 * n, wgpu::BufferUsages::INDIRECT);
        let alloc = storage_buffer("water pool head", 32, wgpu::BufferUsages::empty());
        let build_list = storage_buffer("water build list", 4 * n, wgpu::BufferUsages::empty());
        let size = (QUADS_PER_COLUMN * u64::from(world[0]) * u64::from(world[2])).max(1024) as u32;
        let pool = Self::pool(gpu, pipes, size, 0, [&chunk_meta, &chunk_args, &alloc, &build_list]);
        let uniform_buffer = |label: &str, size: u64| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let raster_cam = uniform_buffer("water raster camera", 96);
        let raster_cam_group = group(gpu, "water raster camera", &pipes.raster_cam_layout, &[(0, raster_cam.as_entire_binding())]);
        let lap_bytes = super::lap_table(pipes.wrap_z);
        let laps = uniform_buffer("water laps", lap_bytes.len() as u64);
        gpu.queue.write_buffer(&laps, 0, &lap_bytes);
        let laps_group = group(gpu, "water lap", &pipes.lap_layout, &[(
            0,
            wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                buffer: &laps,
                offset: 0,
                size: wgpu::BufferSize::new(16),
            }),
        )]);
        let ok = |n: u32| {
            let f = |t: wgpu::TextureFormat| gpu.adapter.get_texture_format_features(t).flags.sample_count_supported(n);
            f(VIS) && f(DEPTH)
        };
        let msaa = ok(4);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING;
        let dummy_vis = [1, if msaa { 4 } else { 1 }].map(|n| image(gpu, "water no terrain", (1, 1), n, VIS, usage));
        let dummy_keys = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water no keys"),
            size: 32,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        Self {
            world,
            wrap_z: pipes.wrap_z,
            pool,
            chunk_meta,
            chunk_args,
            alloc,
            build_list,
            chunks,
            dirty: vec![true; n as usize],
            last_built: 0,
            relayout: true,
            counts: Counts::new(gpu),
            raster_cam,
            raster_cam_group,
            laps_group,
            raster_k: uniform_buffer("water raster block", 32),
            shade_k: uniform_buffer("water shade block", SHADE_BLOCK),
            dummy_vis,
            dummy_keys,
            built: None,
            msaa,
            targets: None,
            head_read: gpu.buffer(&wgpu::BufferDescriptor {
                label: Some("water extra count"),
                size: 32,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            counter: super::super::work_count::WorkCounter::new(gpu, "water work counters"),
            last_laps: 0,
            cull_chunks: true,
            last_chunk_draws: 0,
            tiles: env_switch("CUBARIUM_WATER_TILES", true),
        }
    }

    /// W-TILES: shade only the tiles holding water (on), or list every tile (off). The same
    /// picture either way.
    pub(crate) fn set_tiles(&mut self, on: bool) {
        self.tiles = on;
    }

    /// WATER-FAR: draw only the chunks in view on each lap (on), or every chunk on every lap
    /// in view (off, as before). The same picture: a chunk out of view draws nothing.
    pub(crate) fn set_cull_chunks(&mut self, on: bool) {
        self.cull_chunks = on;
    }

    /// The runs of consecutive chunks (first, count) whose boxes (their columns, up to the
    /// visible top) lie in `view` (its HORIZON bend applied) on lap `lap`.
    fn chunk_runs(&self, view: &CoreView, lap: i32, lap_z: i32, top: u32) -> Vec<(u32, u32)> {
        let [w, _, d] = self.world;
        let (nx, nz) = self.chunks;
        let dx = lap as f32 * w as f32;
        let dz = lap_z as f32 * d as f32;
        let mut runs: Vec<(u32, u32)> = Vec::new();
        for cz in 0..nz {
            let (z0, z1) = (dz + (cz * CHUNK) as f32, dz + ((cz + 1) * CHUNK).min(d) as f32);
            for cx in 0..nx {
                let (x0, x1) = (dx + (cx * CHUNK) as f32, dx + ((cx + 1) * CHUNK).min(w) as f32);
                if !super::in_view_of(view, [x0, 0.0, z0], [x1, top as f32, z1]) {
                    continue;
                }
                let i = cz * nx + cx;
                match runs.last_mut() {
                    Some((start, count)) if *start + *count == i => *count += 1,
                    _ => runs.push((i, 1)),
                }
            }
        }
        runs
    }

    /// WATER-FAR: count the shade and extra passes' work from the next frame (a debug switch).
    pub(crate) fn set_counting(&mut self, gpu: &Gpu, on: bool) {
        self.counter.set(gpu, on);
    }

    /// WATER-FAR: the last counted frame's work ([`WaterCounts`]; waits on the GPU).
    pub(crate) fn work_counts(&self, gpu: &Gpu) -> Result<WaterCounts> {
        let n = self.counter.read(gpu)?;
        let (_, args, _) = self.read_chunks(gpu)?;
        Ok(WaterCounts {
            pixels: n[0],
            shaded: n[1],
            no_water: n[2],
            listed_keys: n[3],
            listed_floor: n[4],
            listed_life: n[5],
            listed_terms: n[6],
            listed_hits: n[7],
            asks: n[8],
            terms_slot: n[9],
            terms_own: n[10],
            mirrors: n[11],
            same_texel: n[12],
            sky_skips: n[13],
            traces: n[14],
            trace_sky: n[15],
            hits: n[16],
            hit_slot: n[17],
            hit_own: n[18],
            units: n[19],
            wg_max_units: n[20],
            walk_steps: n[21],
            march_steps: n[22],
            suns: n[23],
            tlas: n[24],
            tlas_march: n[25],
            wg_wet: n[26],
            x_pixels: n[27],
            x_walks: n[28],
            x_traces: n[29],
            x_hit_shades: n[30],
            x_floors: n[31],
            x_walk_steps: n[32],
            x_march_steps: n[33],
            x_suns: n[34],
            x_tlas: n[35],
            x_tlas_march: n[36],
            units_max: n[37],
            floor_want: n[38],
            floor_room: n[39],
            x_steps_max: n[40],
            x_steps_hist: [n[41], n[42], n[43], n[44]],
            chunks_drawn: args.iter().filter(|a| a[0] > 0).count() as u32,
            chunk_draws: self.last_chunk_draws,
            quads_drawn: args.iter().map(|a| a[0] / 6).sum(),
            chunks: args.len() as u32,
            laps: self.last_laps,
        })
    }

    fn pool(gpu: &Gpu, pipes: &MeshPipelines, size: u32, generation: u32, rest: [&wgpu::Buffer; 4]) -> Pool {
        let quads = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water quads"),
            size: 8 * u64::from(size),
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let build_group = group(gpu, "water build", &pipes.water.build_layout, &[
            (29, quads.as_entire_binding()),
            (32, rest[0].as_entire_binding()),
            (33, rest[1].as_entire_binding()),
            (34, rest[2].as_entire_binding()),
            (35, rest[3].as_entire_binding()),
        ]);
        Pool { quads, size, generation, build_group }
    }

    /// The water was uploaded again everywhere: rebuild every chunk's quads at the next frame.
    pub(crate) fn mark_stale(&mut self) {
        self.dirty.fill(true);
    }

    /// The cells under `tiles` changed (boxes of columns, x on the ring): rebuild the chunks
    /// whose faces they can change at the next frame (the tiles and `EDIT_REACH` past them).
    pub(crate) fn mark_tiles(&mut self, tiles: &[super::super::render_core::TileBox]) {
        let [w, _, d] = self.world;
        let (nx, nz) = self.chunks;
        for t in tiles {
            if t.x.is_empty() || t.z.is_empty() {
                continue;
            }
            // x on the ring: every column of the widened span, wrapped.
            let (x0, x1) = (i64::from(t.x.start) - i64::from(EDIT_REACH), i64::from(t.x.end) + i64::from(EDIT_REACH));
            let mut cols = vec![false; nx as usize];
            for x in x0..x1.min(x0 + i64::from(w)) {
                cols[(x.rem_euclid(i64::from(w)) as u32 / CHUNK) as usize] = true;
            }
            // z across the strip, clipped; on a torus (WRAP-RENDER) wrapped as x is.
            let mut rows = vec![false; nz as usize];
            if self.wrap_z {
                let (z0, z1) = (i64::from(t.z.start) - i64::from(EDIT_REACH), i64::from(t.z.end) + i64::from(EDIT_REACH));
                for z in z0..z1.min(z0 + i64::from(d)) {
                    rows[(z.rem_euclid(i64::from(d)) as u32 / CHUNK) as usize] = true;
                }
            } else {
                let z0 = t.z.start.saturating_sub(EDIT_REACH).min(d - 1) / CHUNK;
                let z1 = (t.z.end + EDIT_REACH).min(d).max(1).saturating_sub(1) / CHUNK;
                for cz in z0..=z1.min(nz - 1) {
                    rows[cz as usize] = true;
                }
            }
            for (cx, _) in cols.iter().enumerate().filter(|c| *c.1) {
                for (cz, _) in rows.iter().enumerate().filter(|r| *r.1) {
                    self.dirty[cz * nx as usize + cx] = true;
                }
            }
        }
    }

    /// Chunks the last build rebuilt.
    pub(crate) fn last_built(&self) -> u32 {
        self.last_built
    }

    /// A finished read-back of the build's counts: the pool grows (and is laid out afresh)
    /// when a chunk's faces found no room, or its tail ran past three quarters of it.
    fn take_counts(&mut self, gpu: &Gpu, pipes: &MeshPipelines) {
        use std::sync::atomic::Ordering;
        if !self.counts.ready.load(Ordering::Acquire) {
            self.counts.waited += 1;
            if self.counts.waited > READ_PATIENCE {
                self.counts = Counts::new(gpu);
                self.counts.owed = true;
            }
            return;
        }
        let Some([tail, pool, overflow, _]) = self.counts.got.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
        if pool != self.pool.size || self.relayout {
            return;
        }
        let used = u64::from(tail.min(pool)) + u64::from(overflow);
        if overflow == 0 && 4 * u64::from(tail) <= 3 * u64::from(pool) {
            return;
        }
        let limit = pool_limit(gpu);
        let size = (2 * used).next_power_of_two().max(u64::from(pool)).min(limit) as u32;
        if overflow > 0 && size == pool {
            // At the device's limit: the draws hold what the ranges do.
            return;
        }
        let rest = [&self.chunk_meta, &self.chunk_args, &self.alloc, &self.build_list];
        self.pool = Self::pool(gpu, pipes, size, self.pool.generation + 1, rest);
        self.relayout = true;
        self.dirty.fill(true);
    }

    /// The samples the water draws with on the ray primary: 4 (its edges antialiased by
    /// coverage), or 1 with the primary's antialiasing off (one ray a pixel).
    pub(crate) fn ray_samples(&self, antialiased: bool) -> u32 {
        if antialiased && self.msaa { 4 } else { 1 }
    }

    /// The ring laps of the world in `view` up to the visible top, `(x lap, z lap)`: on a
    /// torus (WRAP-RENDER) the pairs in reach both ways, within `-TORUS_LAPS .. TORUS_LAPS`.
    fn laps(&self, view: &CoreView, top: u32) -> Vec<(i32, i32)> {
        let [w, _, d] = self.world;
        let wf = w as f32;
        let centre = (view.rays.origin[0] / wf).floor() as i32;
        let span = (view.rays.reach / wf).ceil() as i32 + 1;
        if !self.wrap_z {
            return ((centre - span).max(-LAPS)..=(centre + span).min(LAPS - 1))
                .filter(|&lap| {
                    let dx = lap as f32 * wf;
                    crate::wgpu_backend::mesh_core::in_view_of(view, [dx, 0.0, 0.0], [dx + wf, top as f32, d as f32])
                })
                .map(|lap| (lap, 0))
                .collect();
        }
        let df = d as f32;
        // VIEW-DISTANCE: with the haze on, the pairs round the eye that its full distance
        // reaches (the filter below keeps those it does), not the frustum's whole reach.
        let haze = view.haze_full > 0.0 && view.haze_full.is_finite();
        let (centre, span) = if haze { ((view.eye[0] / wf).floor() as i32, (view.haze_full / wf).ceil() as i32 + 1) } else { (centre, span) };
        let centre_z = (if haze { view.eye[2] } else { view.rays.origin[2] } / df).floor() as i32;
        let span_z = (if haze { view.haze_full } else { view.rays.reach } / df).ceil() as i32 + 1;
        let (n, x) = (TORUS_LAPS, (centre - span).max(-TORUS_LAPS)..=(centre + span).min(TORUS_LAPS - 1));
        let z = (centre_z - span_z).max(-n)..=(centre_z + span_z).min(n - 1);
        z.flat_map(|lz| x.clone().map(move |lx| (lx, lz)))
            .filter(|&(lx, lz)| {
                let (dx, dz) = (lx as f32 * wf, lz as f32 * df);
                crate::wgpu_backend::mesh_core::in_view_of(view, [dx, 0.0, dz], [dx + wf, top as f32, dz + df])
                    && super::haze_reach(view, [dx, 0.0, dz], [dx + wf, top as f32, dz + df])
            })
            .collect()
    }

    fn ensure_targets(&mut self, gpu: &Gpu, pipes: &MeshPipelines, f: &WaterFrame<'_>, io: &WaterIo<'_>, mesh: Option<&MeshInputs<'_>>) {
        let key = (f.size, f.samples, mesh.map(|m| m.epoch), f.generation, self.pool.generation, f.screen.is_none());
        if self.targets.as_ref().is_some_and(|t| t.key == key) {
            return;
        }
        use wgpu::TextureUsages as U;
        let vis = image(gpu, "water visibility", f.size, f.samples, VIS, U::RENDER_ATTACHMENT | U::TEXTURE_BINDING);
        let depth = mesh.is_none().then(|| image(gpu, "water depth buffer", f.size, f.samples, DEPTH, U::RENDER_ATTACHMENT));
        let rows = (row_texels(f.size.0, 8), row_texels(f.size.0, 16));
        let copy = |label: &str, bytes: u64| {
            gpu.buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: bytes * u64::from(f.size.1),
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let direct = pipes.water.modules.is_some();
        let copies = (!direct).then(|| {
            [
                copy("water dry picture", 8 * u64::from(rows.0)),
                copy("water life layer", 8 * u64::from(rows.0)),
                copy("water surface", 16 * u64::from(rows.1)),
                copy("water centre colour", 8 * u64::from(rows.0)),
            ]
        });
        let views = [io.final_, io.life, io.surface, io.colour].map(|t| t.create_view(&wgpu::TextureViewDescriptor::default()));
        let list = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water extra list"),
            size: 16 + 4 * if f.screen.is_none() { u64::from(f.size.0) * u64::from(f.size.1) } else { 1 },
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let n_tiles = u64::from(f.size.0.div_ceil(16)) * u64::from(f.size.1.div_ceil(8));
        let tiles = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water tiles"),
            size: 16 + 4 * n_tiles,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let tile_args = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water tile dispatch"),
            size: 16,
            usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let tv = wgpu::BindingResource::TextureView;
        let raster_group = group(gpu, "water raster", &pipes.water.raster_layout, &[
            (0, self.pool.quads.as_entire_binding()),
            (1, tv(io.depth)),
            (2, self.raster_k.as_entire_binding()),
        ]);
        let ms = f.samples > 1;
        let (terrain, keys, floors, floor_at) = match mesh {
            Some(m) => (m.vis, m.keys, m.floors, m.floor_at),
            None => (&self.dummy_vis[usize::from(ms)].view, &self.dummy_keys, &self.dummy_keys, &self.dummy_keys),
        };
        let read = |i: usize| match &copies {
            Some(c) => c[i].as_entire_binding(),
            None => tv(&views[i]),
        };
        let shade_group = |extra: bool| {
            let layouts = if extra { &pipes.water.extra_layouts } else { &pipes.water.shade_layouts };
            let entries = [
                (8, tv(terrain)),
                (11, keys.as_entire_binding()),
                (15, io.sky.as_entire_binding()),
                (20, tv(&vis.view)),
                (21, read(0)),
                (22, read(1)),
                (23, read(2)),
                (30, read(3)),
                (if extra { 4 } else { 31 }, list.as_entire_binding()),
                (24, tv(io.out_final)),
                (25, tv(io.out_centre)),
                (26, tv(io.out_water)),
                (27, tv(io.out_surface)),
                (28, self.shade_k.as_entire_binding()),
                (36, self.counter.binding()),
                (19, floors.as_entire_binding()),
                (37, floor_at.as_entire_binding()),
            ];
            let tile = (!extra).then(|| (38, tiles.as_entire_binding()));
            let entries: Vec<_> = entries.into_iter().chain(tile).collect();
            group(gpu, if extra { "water extra" } else { "water shade" }, &layouts[usize::from(ms)], &entries)
        };
        let (shade_group, extra_group) = (shade_group(false), shade_group(true));
        self.targets = Some(Targets { key, vis, depth, copies, list, tiles, tile_args, rows, raster_group, shade_group, extra_group });
    }

    /// The build (when the water changed), the raster and the shades into `encoder`; stamps
    /// 3 after the build (FREE-WATER), 0 after the raster, 2 after the every-pixel shade and 1
    /// after the listed pixels'.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn record(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        pipes: &mut MeshPipelines,
        world: &wgpu::BindGroup,
        cam_group: &wgpu::BindGroup,
        f: WaterFrame<'_>,
        io: WaterIo<'_>,
        mesh: Option<MeshInputs<'_>>,
        stamp: &dyn Fn(&mut wgpu::CommandEncoder, u32),
    ) -> Result<()> {
        anyhow::ensure!(matches!(f.samples, 1 | 4 | 8), "the water draws 1, 4 or 8 samples, not {}", f.samples);
        anyhow::ensure!(f.samples == 1 || self.msaa || mesh.is_some(), "{}x water visibility is not supported here", f.samples);
        let [w, h, d] = self.world;
        let top = f.view.visible_top(h) as u32;
        let ray = mesh.is_none();
        let (rt, sun) = match mesh.as_ref().and_then(|m| m.rt) {
            Some((p, g, sun)) => (Some((p, g)), sun),
            None => (None, 0),
        };
        pipes.water_ready(gpu, f.samples, ray, f.screen.is_some(), rt.is_some());
        // A grown pool first: the raster's group binds it.
        self.take_counts(gpu, pipes);
        self.ensure_targets(gpu, pipes, &f, &io, mesh.as_ref());
        let t = self.targets.as_ref().unwrap();

        // The quads of the chunks the water changed in (all when the slicer or look did).
        if self.built != Some((top, f.look)) {
            self.dirty.fill(true);
            self.built = Some((top, f.look));
        }
        let list: Vec<u32> = (0..self.dirty.len() as u32).filter(|&i| self.dirty[i as usize]).collect();
        self.last_built = list.len() as u32;
        if !list.is_empty() {
            let n = list.len() as u32;
            let bytes: Vec<u8> = list.iter().flat_map(|x| x.to_le_bytes()).collect();
            gpu.queue.write_buffer(&self.build_list, 0, &bytes);
            // A chunk without room keeps its last whole build until the pool grows
            // (WATER-SPEED-FIX), unless the pool is laid out afresh (nothing kept to draw) or
            // already at the device's limit (no growth comes): then it draws what fits.
            let hold = u32::from(!self.relayout && u64::from(self.pool.size) < pool_limit(gpu));
            if self.relayout {
                encoder.clear_buffer(&self.chunk_meta, 0, None);
                encoder.clear_buffer(&self.chunk_args, 0, None);
                gpu.queue.write_buffer(&self.alloc, 0, &[0u32, self.pool.size, 0, n, hold].map(u32::to_le_bytes).concat());
                self.relayout = false;
            } else {
                gpu.queue.write_buffer(&self.alloc, 12, &[n, hold].map(u32::to_le_bytes).concat());
            }
            let kernels = pipes.water.build.as_ref().unwrap();
            let per = CHUNK / 4;
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water build"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, &self.pool.build_group, &[]);
            for (k, kernel) in kernels.iter().enumerate() {
                pass.set_pipeline(kernel);
                if k % 2 == 0 {
                    pass.dispatch_workgroups(n.div_ceil(64), 1, 1);
                } else {
                    pass.dispatch_workgroups(n * per, top.div_ceil(4), per);
                }
            }
            drop(pass);
            self.dirty.fill(false);
            self.counts.owed = true;
        }
        // The counts back as the frame is submitted (the pool grows on them later).
        {
            use std::sync::atomic::Ordering;
            if self.counts.owed && self.counts.ready.load(Ordering::Acquire) {
                self.counts.owed = false;
                self.counts.ready.store(false, Ordering::Release);
                self.counts.waited = 0;
                encoder.copy_buffer_to_buffer(&self.alloc, 0, &self.counts.read, 0, 16);
                let (read, ready, got) = (self.counts.read.clone(), self.counts.ready.clone(), self.counts.got.clone());
                encoder.map_buffer_on_submit(&self.counts.read, wgpu::MapMode::Read, .., move |result| {
                    if result.is_ok() {
                        if let Ok(view) = read.slice(..).get_mapped_range() {
                            let w = |i: usize| u32::from_le_bytes(view[4 * i..4 * i + 4].try_into().unwrap());
                            let c = [w(0), w(1), w(2), w(3)];
                            drop(view);
                            read.unmap();
                            *got.lock().unwrap_or_else(|e| e.into_inner()) = Some(c);
                        }
                    }
                    ready.store(true, Ordering::Release);
                });
            }
        }

        stamp(encoder, 3);

        // The raster.
        let vp = f.view.view_proj;
        let mut rc = Vec::with_capacity(96);
        for col in vp {
            for x in col {
                rc.extend_from_slice(&x.to_le_bytes());
            }
        }
        for x in [w as f32, top as f32, h as f32, d as f32] {
            rc.extend_from_slice(&x.to_le_bytes());
        }
        // HORIZON: the bend, as the terrain's raster takes it.
        for x in f.view.bend.row() {
            rc.extend_from_slice(&x.to_le_bytes());
        }
        gpu.queue.write_buffer(&self.raster_cam, 0, &rc);
        // The core's view depth of a world point: clip w (perspective), clip z times the reach
        // (parallel rays, whose view depth is t along the forward axis).
        let row = |r: usize| [vp[0][r], vp[1][r], vp[2][r], vp[3][r]];
        let parallel = vp[0][3] == 0.0 && vp[1][3] == 0.0 && vp[2][3] == 0.0;
        let depth_row = if parallel { row(2).map(|v| v * f.view.rays.reach) } else { row(3) };
        let block: Vec<u8> = depth_row
            .into_iter()
            .chain([f.s as f32, 0.0, 0.0, 0.0])
            .flat_map(|x| x.to_le_bytes())
            .collect();
        gpu.queue.write_buffer(&self.raster_k, 0, &block);
        let laps = self.laps(f.view, top);
        self.last_laps = laps.len() as u32;
        self.counter.begin(gpu);
        {
            let (depth_view, load) = match &mesh {
                Some(m) => (m.depth, wgpu::LoadOp::Load),
                None => (&t.depth.as_ref().unwrap().view, wgpu::LoadOp::Clear(0.0)),
            };
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("water raster"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &t.vis.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: depth_view,
                    depth_ops: Some(wgpu::Operations {
                        load,
                        store: wgpu::StoreOp::Discard,
                    }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_pipeline(&pipes.water.rasters[&(f.samples, ray)]);
            pass.set_bind_group(0, &self.raster_cam_group, &[]);
            pass.set_bind_group(2, &t.raster_group, &[]);
            let chunks = self.chunks.0 * self.chunks.1;
            let mut drawn = 0;
            for &(lap, lap_z) in &laps {
                let entry = super::lap_entry(self.wrap_z, lap, lap_z);
                pass.set_bind_group(1, &self.laps_group, &[(u64::from(entry) * LAP_STRIDE) as u32]);
                if !self.cull_chunks {
                    pass.multi_draw_indirect(&self.chunk_args, 0, chunks);
                    drawn += chunks;
                    continue;
                }
                // WATER-FAR: only the chunks in view on this lap, each run of them along x
                // one multi-draw.
                for (start, count) in self.chunk_runs(&f.view, lap, lap_z, top) {
                    pass.multi_draw_indirect(&self.chunk_args, 16 * u64::from(start), count);
                    drawn += count;
                }
            }
            self.last_chunk_draws = drawn;
        }
        stamp(encoder, 0);

        // The shade, over copies of the core's images.
        let mut block: Vec<u8> = vp
            .iter()
            .flatten()
            .copied()
            .chain([if ray { 0.0 } else { 1.0 }, if f.sky_on { 1.0 } else { 0.0 }, if io.life_drawn { 1.0 } else { 0.0 }, sun as f32])
            .flat_map(|x| x.to_le_bytes())
            .collect();
        for x in [t.rows.0, t.rows.1, u32::from(!self.tiles), u32::from(io.write_centre)] {
            block.extend_from_slice(&x.to_le_bytes());
        }
        // WATER-V2: the screen water's rows (zero, unread, for today's).
        let rows = f.screen.unwrap_or([[0.0; 4]; super::super::render_core::screen_water::ROWS]);
        block.extend(rows.iter().flatten().flat_map(|x| x.to_le_bytes()));
        debug_assert_eq!(block.len() as u64, SHADE_BLOCK);
        gpu.queue.write_buffer(&self.shade_k, 0, &block);
        let extent = wgpu::Extent3d {
            width: f.size.0,
            height: f.size.1,
            depth_or_array_layers: 1,
        };
        let sources = [(io.final_, 0, 8), (io.life, 1, 8), (io.surface, 2, 16), (io.colour, 3, 8)];
        for (texture, i, bpp) in sources {
            let Some(copies) = &t.copies else { break };
            if i == 1 && !io.life_drawn {
                continue;
            }
            let row = if bpp == 16 { t.rows.1 } else { t.rows.0 };
            encoder.copy_texture_to_buffer(
                texture.as_image_copy(),
                wgpu::TexelCopyBufferInfo {
                    buffer: &copies[i],
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(row * bpp),
                        rows_per_image: Some(f.size.1),
                    },
                },
                extent,
            );
        }
        let head: Vec<u8> = [0u32, 1, 1, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
        gpu.queue.write_buffer(&t.list, 0, &head);
        // W-TILES: rows of `MW_TILE_ROW` workgroups, none yet.
        let head: Vec<u8> = [256u32, 0, 1, 0].iter().flat_map(|x| x.to_le_bytes()).collect();
        gpu.queue.write_buffer(&t.tiles, 0, &head);
        let ms = usize::from(f.samples > 1);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water tiles"),
                timestamp_writes: None,
            });
            pass.set_pipeline(pipes.water.tiles[ms].as_ref().unwrap());
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, &t.shade_group, &[]);
            pass.dispatch_workgroups(f.size.0.div_ceil(16), f.size.1.div_ceil(8), 1);
        }
        encoder.copy_buffer_to_buffer(&t.tiles, 0, &t.tile_args, 0, 16);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water shade"),
                timestamp_writes: None,
            });
            // WATER-V2: the screen water over the same tiles, in place of today's shade.
            let screen = f.screen.is_some();
            match (rt, screen) {
                (Some((p, g)), false) => {
                    pass.set_pipeline(&p.today.as_ref().context("missing traced mirror water")?[0]);
                    pass.set_bind_group(3, g, &[]);
                }
                (Some((p, g)), true) => {
                    pass.set_pipeline(p.screen.as_ref().context("missing traced screen water")?);
                    pass.set_bind_group(3, g, &[]);
                }
                (None, false) => pass.set_pipeline(&pipes.water.shaders.today[ms].get().unwrap()[0]),
                (None, true) => pass.set_pipeline(pipes.water.shaders.screen[ms].get().unwrap()),
            }
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, &t.shade_group, &[]);
            // A workgroup (16 x 8) a listed tile.
            pass.dispatch_workgroups_indirect(&t.tile_args, 0);
        }
        stamp(encoder, 2);
        // The screen water lists nothing for the extra pass: its time is 0.
        if f.screen.is_none() {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("water extra"),
                timestamp_writes: None,
            });
            match rt {
                Some((p, g)) => {
                    pass.set_pipeline(&p.today.as_ref().context("missing traced mirror water")?[1]);
                    pass.set_bind_group(3, g, &[]);
                }
                None => pass.set_pipeline(&pipes.water.shaders.today[ms].get().unwrap()[1]),
            }
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_bind_group(2, &t.extra_group, &[]);
            pass.dispatch_workgroups_indirect(&t.list, 0);
        }
        stamp(encoder, 1);
        encoder.copy_buffer_to_buffer(&t.list, 0, &self.head_read, 0, 16);
        encoder.copy_buffer_to_buffer(&t.tiles, 0, &self.head_read, 16, 16);
        self.counter.finish(encoder);
        Ok(())
    }

    /// Copy `water_listed` (`list[12..16]`) and `water_tiles` (`tiles[12..16]`) into the 8-byte
    /// auxiliary slot at `offset` in `dst` so `RenderCore::timed_retired` can read them back with
    /// the frame's timestamps without an extra map.
    pub(crate) fn copy_counts(&self, encoder: &mut wgpu::CommandEncoder, dst: &wgpu::Buffer, offset: u64) {
        if let Some(t) = &self.targets {
            encoder.copy_buffer_to_buffer(&t.list, 12, dst, offset, 4);
            encoder.copy_buffer_to_buffer(&t.tiles, 12, dst, offset + 4, 4);
        } else {
            encoder.clear_buffer(dst, offset, Some(8));
        }
    }

    /// How many pixels the last frame's extra pass took, and how many tiles its shade did (a
    /// read-back after the frame).
    pub(crate) fn listed(&self, gpu: &Gpu) -> Result<(u32, u32)> {
        let slice = self.head_read.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        gpu.wait(None, std::time::Duration::from_secs(10))?;
        let n = {
            let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("water extra count: {e:?}"))?;
            let w = |i: usize| u32::from_le_bytes(bytes[i..i + 4].try_into().unwrap());
            (w(12), w(28))
        };
        self.head_read.unmap();
        Ok(n)
    }

    /// Every chunk's draw and range (`MwChunk`), and the pool's head (a read-back: captures
    /// and tests).
    fn read_chunks(&self, gpu: &Gpu) -> Result<(Vec<[u32; 4]>, Vec<[u32; 4]>, [u32; 4])> {
        let n = u64::from(self.chunks.0 * self.chunks.1);
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water chunks read"),
            size: 32 * n + 16,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("water chunks read");
        encoder.copy_buffer_to_buffer(&self.chunk_args, 0, &read, 0, 16 * n);
        encoder.copy_buffer_to_buffer(&self.chunk_meta, 0, &read, 16 * n, 16 * n);
        encoder.copy_buffer_to_buffer(&self.alloc, 0, &read, 32 * n, 16);
        let words = map_words(gpu, encoder, &read)?;
        let quad = |at: usize| [words[at], words[at + 1], words[at + 2], words[at + 3]];
        let args = (0..n as usize).map(|i| quad(4 * i)).collect();
        let meta = (0..n as usize).map(|i| quad(4 * (n as usize + i))).collect();
        Ok((args, meta, quad(8 * n as usize)))
    }

    /// The quads the last build stored and the pool's room (a read-back: captures and tests).
    pub fn quads(&self, gpu: &Gpu) -> Result<(u32, u32)> {
        let (args, _, _) = self.read_chunks(gpu)?;
        Ok((args.iter().map(|a| a[0] / 6).sum(), self.pool.size))
    }

    /// What the build left for the raster (a read-back: tests): every quad the chunks' draws
    /// take, the faces the last build counted, and whether any found no room.
    pub fn stored(&self, gpu: &Gpu) -> Result<WaterStored> {
        let (args, meta, head) = self.read_chunks(gpu)?;
        let read = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("water quads read"),
            size: self.pool.quads.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.encoder("water quads read");
        encoder.copy_buffer_to_buffer(&self.pool.quads, 0, &read, 0, self.pool.quads.size());
        let words = map_words(gpu, encoder, &read)?;
        let mut quads = Vec::new();
        let mut drawn_past_range = false;
        for (a, m) in args.iter().zip(&meta) {
            let (count, first) = (a[0] / 6, a[2] / 6);
            drawn_past_range |= count > m[1] || (count > 0 && first != m[0]);
            for i in first..first + count {
                quads.push([words[2 * i as usize], words[2 * i as usize + 1]]);
            }
        }
        Ok(WaterStored {
            quads,
            counted: meta.iter().map(|m| m[3]).sum(),
            overflow: head[2],
            pool: self.pool.size,
            drawn_past_range,
        })
    }
}

/// [`WaterLayer::stored`]'s read-back.
#[derive(Debug)]
pub struct WaterStored {
    /// Every quad a chunk's draw takes: the cell (x | y << 12 | z << 21) and k | lo << 3 | hi << 8.
    pub quads: Vec<[u32; 2]>,
    /// The faces the builds counted (what the chunks need).
    pub counted: u32,
    /// Faces no range held since the pool was last laid out.
    pub overflow: u32,
    pub pool: u32,
    /// A chunk's draw reaching past its range.
    pub drawn_past_range: bool,
}

fn map_words(gpu: &Gpu, encoder: wgpu::CommandEncoder, read: &wgpu::Buffer) -> Result<Vec<u32>> {
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = read.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.wait(Some(submission), std::time::Duration::from_secs(10))?;
    let words = {
        let bytes = slice.get_mapped_range().map_err(|e| anyhow::anyhow!("water read-back: {e:?}"))?;
        bytes.chunks_exact(4).map(|b| u32::from_le_bytes(b.try_into().unwrap())).collect()
    };
    read.unmap();
    Ok(words)
}

#[cfg(test)]
mod tests {
    /// The shade read directly (no copies) is the copies' source with the marked lines
    /// swapped, and validates, one sample and multisampled.
    #[test]
    fn the_direct_water_shade_validates() {
        let shade = format!("{}\n{}\n{}", super::super::super::render_core::source().unwrap(), super::super::SHADE, super::WATER);
        let direct = super::direct_source(&shade).unwrap();
        assert!(!direct.contains("mwFinal[") && direct.contains("textureLoad(mwFinalT"), "the copies' reads are still there");
        for source in [super::super::one_sample(&direct), direct] {
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            crate::wgpu_backend::shader::assert_wrap_specialises(&source);
        }
    }

    /// All four forms keep the mirror's march and read the sun mode from this frame.
    #[cfg(feature = "rtx")]
    #[test]
    fn the_ray_traced_water_shade_validates() {
        for (ms, direct) in [(false, false), (false, true), (true, false), (true, true)] {
            let source = super::rtx_source(ms, direct).unwrap();
            assert!(source.contains("fn rcReflectHitMarch(") && source.contains("fn rcReflectHit("));
            let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
                .validate(&module)
                .unwrap_or_else(|e| panic!("{}", e.emit_to_string(&source)));
            let (sun, _) = module.functions.iter().find(|(_, f)| f.name.as_deref() == Some("rcSun")).unwrap();
            let (cam, _) = module.global_variables.iter().find(|(_, v)| v.name.as_deref() == Some("mwc")).unwrap();
            assert!(info[sun][cam].contains(naga::valid::GlobalUse::READ), "water sun ignores frame mode (ms={ms}, direct={direct})");
            crate::wgpu_backend::shader::assert_wrap_specialises(&source);
        }
    }
}
