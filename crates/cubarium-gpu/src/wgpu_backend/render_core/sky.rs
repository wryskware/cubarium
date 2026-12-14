//! RC-SKY (2026-10-20): everything above and around the ground for the render core, as post
//! passes over its outputs: today's lit sky (gradient, twilight band, stars, clouds and cover
//! from the weather, the lightning's lift), day and night (the world inputs' light colour,
//! which the core already shades by), the haze, today's weather (ground fog, rain veil,
//! splashes, streaks, the bolt) and today's smooth bloom around the emitters. Volumetric
//! light shafts stay off, as today's default.
//!
//! Two passes after the core's refine: `atmos` (`shaders/rcore_sky.wgsl`, in the core's
//! module) puts the whole sky in for the core's placeholder by each pixel's sky share and lays
//! the weather over it; the bloom (`shaders/rcore_bloom.wgsl`) blurs the emission down a mip
//! chain and adds it. The resolve then reads the result.
//!
//! **Study choices** (a free camera forced them; each keeps today's picture at today's view,
//! and each is a switch here or a named constant):
//! - [`SkyMap`]: the sky is today's backdrop behind the world (its rows the picture's rows,
//!   turning with the camera's yaw), or a dome by the ray's elevation.
//! - [`HazeRule`]: today's haze by world z, or by view depth from half the strip before the
//!   focus ([`SkyLook::focus_depth`]), today's colour and amount per voxel.
//! - The sky's scale: a sky raster pixel as wide as today's at the study's 2x comparison
//!   ([`REFERENCE_SCALE`] picture pixels at [`REFERENCE_FOV_DEG`], [`REFERENCE_ROWS`] rows),
//!   rounded so a whole number of the ring's sky goes round the horizon. Thin things (stars,
//!   streaks, splash rings, the bolt's core) keep today's width in those pixels.
//! - The rain's three layers stand at today's shares of the strip's depth behind the haze's
//!   start, facing the camera; the bolt in the vertical plane through the struck column
//!   facing the camera, from `BOLT_ABOVE` voxels over the world's top.
//! - The bloom's halo is today's size in voxels at the focus; the edges are black (a picture
//!   does not wrap round the ring). Only the smooth bloom: the blocky one is the pixel look.
#![forbid(unsafe_code)]

use super::camera::{CoreCamera, CoreView};
use super::{CS, Gpu, Image, Targets, compute, entry, float2d, group, image, layout, storage, uniform};
use crate::voxel::VoxelParams;

/// Where the sky's rows come from.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SkyMap {
    /// Today's rule: a backdrop behind the world, `t` down the picture as down the raster,
    /// turned round the horizon by the camera's yaw.
    #[default]
    Backdrop,
    /// By the ray's direction: the core's elevation-to-`t` (the placeholder's), so the sky
    /// stays put as the camera tilts.
    Dome,
}

/// How the haze is taken.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum HazeRule {
    /// Today's: by the texel's world z.
    WorldZ,
    /// By view depth, starting half the strip's depth before the focus: today's amount per
    /// voxel of depth, so the focus has the strip's middle's haze, as today.
    #[default]
    Distance,
}

/// Horizontal distance from the eye to the drawn point, without wrapping or height.
pub fn ground_haze_distance(point: [f32; 3], eye: [f32; 3]) -> f32 {
    (point[0] - eye[0]).hypot(point[2] - eye[2])
}

/// Torus optical coverage, matching `rcFullHaze` in WGSL. Ground distances are voxels.
/// Exactly clear through start, then the configured power curve; nonpositive full disables haze.
pub fn full_haze_coverage(distance: f32, start: f32, full: f32, curve: f32) -> f32 {
    if full <= 0.0 || distance <= start {
        return 0.0;
    }
    if distance >= full {
        return 1.0;
    }
    let t = (distance - start) / (full - start);
    t.powf(curve)
}

/// Ground-distance thresholds for atmosphere and lap cull. Rings/off use zero sentinels.
pub(super) fn torus_haze_depths(
    wrap_z: bool, dims: (u32, u32, u32), enabled: bool,
    start_worlds: f32, ramp_worlds: f32,
) -> (f32, f32) {
    if !wrap_z || !enabled {
        return (0.0, 0.0);
    }
    let side = dims.0.max(dims.2) as f32;
    let start = start_worlds * side;
    (start, start + ramp_worlds * side)
}

/// What the sky passes draw.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SkyLook {
    /// The sky passes at all (off: the core's placeholder sky, no weather and no bloom).
    pub on: bool,
    pub map: SkyMap,
    pub haze: HazeRule,
    pub weather: bool,
    pub bloom: bool,
    /// The view depth of the camera's focus, voxels ([`focus_depth`]); 0 uses the free
    /// camera's focus on a torus, otherwise the strip's middle ([`view_focus_depth`]).
    pub focus_depth: f32,
}

impl Default for SkyLook {
    fn default() -> Self {
        Self {
            on: true,
            map: SkyMap::default(),
            haze: HazeRule::default(),
            weather: true,
            bloom: true,
            focus_depth: 0.0,
        }
    }
}

impl SkyLook {
    /// Resolve once before the frame's lap cull and camera block are prepared.
    pub(super) fn resolved_focus(mut self, view: &CoreView, size: (u32, u32), dims: (u32, u32, u32), wrap_z: bool) -> Self {
        if self.focus_depth <= 0.0 {
            self.focus_depth = auto_focus_depth(view, size, dims.1, dims.2, wrap_z);
        }
        self
    }

    /// The default look for `camera`'s focus.
    pub fn for_camera(camera: &CoreCamera) -> Self {
        Self {
            focus_depth: focus_depth(camera),
            ..Self::default()
        }
    }
}

/// The view depth of `camera`'s focus.
pub fn focus_depth(camera: &CoreCamera) -> f32 {
    let (f, _, _) = camera.basis();
    let e = camera.eye();
    (0..3).map(|i| (camera.focus[i] - e[i]) * f[i]).sum()
}

/// The view depth where `view`'s centre ray (at `size`) reaches the middle of a strip
/// `depth` deep (z = depth / 2), or, if it runs along it, the middle of `height` (y).
pub fn view_focus_depth(view: &CoreView, size: (u32, u32), height: u32, depth: u32) -> f32 {
    let (o, d) = view.rays.at([0.5 * size.0 as f32, 0.5 * size.1 as f32]);
    let along: f32 = (0..3).map(|i| d[i] * view.forward[i]).sum();
    let t = if d[2].abs() > 0.05 {
        (0.5 * depth as f32 - o[2]) / d[2]
    } else if d[1].abs() > 1e-4 {
        (0.5 * height as f32 - o[1]) / d[1]
    } else {
        0.0
    };
    (t.max(1.0) * along).max(1.0)
}

/// Auto haze follows the free camera on a torus; a ring keeps its strip-based focus.
pub(super) fn auto_focus_depth(view: &CoreView, size: (u32, u32), height: u32, depth: u32, wrap_z: bool) -> f32 {
    if wrap_z {
        if let Some(focus) = view.camera_focus_depth {
            return focus;
        }
    }
    view_focus_depth(view, size, height, depth)
}

/// The camera the sky's scale is set at: a sky raster pixel spans [`REFERENCE_SCALE`] picture
/// pixels of a [`REFERENCE_FOV_DEG`] camera [`REFERENCE_ROWS`] rows tall (the study's
/// comparison of today's raster at 2x). Parallel rays see the sky as this camera would.
pub const REFERENCE_FOV_DEG: f32 = 35.0;
pub const REFERENCE_ROWS: f32 = 1080.0;
pub const REFERENCE_SCALE: f32 = 2.0;

/// Radians a picture pixel of the reference camera `rows` tall spans.
fn reference_pixel(rows: f32) -> f32 {
    2.0 * (REFERENCE_FOV_DEG.to_radians() * 0.5).tan() / rows
}

/// The sky's raster: radians a pixel, and pixels round the horizon (a whole number of the
/// ring's `width * s` pixels, so the clouds and the stars meet themselves).
pub fn sky_raster(width: u32, s: u32) -> (f32, f32) {
    let want = REFERENCE_SCALE * reference_pixel(REFERENCE_ROWS);
    let ring = (width * s.max(1)) as f32;
    let k = (std::f32::consts::TAU / (ring * want)).round().max(1.0);
    (std::f32::consts::TAU / (k * ring), k * ring)
}

/// The bloom's mip levels for a halo `sigma` picture pixels wide (`crate::bloom::smooth_levels`).
pub fn bloom_levels(sigma: f32) -> u32 {
    if sigma < 4.0 {
        return 1;
    }
    ((sigma / 2.0).log2().floor() as u32).clamp(1, MAX_LEVELS as u32)
}

const MAX_LEVELS: usize = 6;
/// `SkyCam`: five rows, and CLOUDS' three (`c0`..`c2`).
const SKY_BYTES: u64 = 9 * 16;
const SLOT: u64 = 256;
const SLOTS: u64 = 16;

fn level_size(size: (u32, u32), i: usize) -> (u32, u32) {
    let mut s = size;
    for _ in 0..=i {
        s = (s.0.div_ceil(2).max(1), s.1.div_ceil(2).max(1));
    }
    s
}

pub(super) struct SkyTargets {
    size: (u32, u32),
    /// The core targets' generation the groups bind (ASTRA D2: rebuilt whenever it changed,
    /// however many frames the sky sat out).
    generation: u64,
    /// The sky pass's picture and emission: the particle pass draws over both (PARTICLE-CORE).
    pub(super) lit: Image,
    pub(super) bloom_src: Image,
    pub(super) shown: Image,
    /// GLOW-EDGE: what the atmosphere binds for the resolved glow when no resolve made one
    /// (one texel: the shader then reads the glow from the surface, as before).
    no_glow: Image,
    _levels: Vec<(Image, Image)>,
    atmos: Option<AtmosGroups>,
    down: Vec<wgpu::BindGroup>,
    blur_h: Vec<wgpu::BindGroup>,
    blur_v: Vec<wgpu::BindGroup>,
    up: Vec<wgpu::BindGroup>,
    add: wgpu::BindGroup,
    pub(super) resolve_group: wgpu::BindGroup,
}

/// The surface and cloud resources are shared by both temporal colours. Replace
/// the pair together so switching to painted clouds releases all the cloud images.
struct AtmosGroups {
    surface: wgpu::TextureView,
    clouds: Option<(wgpu::Buffer, wgpu::TextureView, wgpu::TextureView)>,
    /// Groups by the colour and the resolved glow they bind (GLOW-EDGE: under FSR the colour
    /// stays while the glow's history alternates), and the slot the last frame used.
    colours: [Option<(wgpu::TextureView, wgpu::TextureView, wgpu::BindGroup)>; 2],
    last: usize,
}

pub(super) struct CoreSky {
    atmos: wgpu::ComputePipeline,
    /// CLOUDS: the atmosphere with the cloud cells laid in (`atmosClouds`, `CLOUD_VOLUME`), for
    /// any look but the painted sky; today's pipeline above carries none of their code. `None`
    /// on a device short of the two images it adds (the clouds are then the painted sky's).
    atmos_clouds: Option<wgpu::ComputePipeline>,
    atmos_layout: wgpu::BindGroupLayout,
    atmos_clouds_layout: wgpu::BindGroupLayout,
    bloom: wgpu::ComputePipeline,
    bloom_layout: wgpu::BindGroupLayout,
    pub(super) sky_buffer: wgpu::Buffer,
    bloom_buffer: wgpu::Buffer,
    pub(super) targets: Option<SkyTargets>,
}

/// The sky passes' pipelines, compiled with the core's ([`super::CorePipelines`], so the
/// app's background build covers them too).
#[derive(Clone)]
pub(super) struct SkyPipelines {
    atmos: wgpu::ComputePipeline,
    atmos_clouds: Option<wgpu::ComputePipeline>,
    atmos_layout: wgpu::BindGroupLayout,
    atmos_clouds_layout: wgpu::BindGroupLayout,
    bloom: wgpu::ComputePipeline,
    bloom_layout: wgpu::BindGroupLayout,
}

impl SkyPipelines {
    pub(super) fn build(
        gpu: &Gpu,
        core_module: &wgpu::ShaderModule,
        world_layout: &wgpu::BindGroupLayout,
        cam_layout: &wgpu::BindGroupLayout,
        constants: &[(&str, f64)],
    ) -> Self {
        use wgpu::TextureFormat as F;
        use wgpu::TextureViewDimension as V;
        let atmos_layout = layout(gpu, "core sky", &[
            entry(9, float2d(), CS),
            entry(11, super::sampled(wgpu::TextureSampleType::Uint, V::D2), CS),
            entry(12, float2d(), CS),
            entry(13, storage(F::Rgba16Float, V::D2), CS),
            entry(14, storage(F::Rgba16Float, V::D2), CS),
            entry(15, uniform(false), CS),
        ]);
        let atmos = compute(gpu, "core sky", core_module, "atmos",
            &[Some(world_layout), Some(cam_layout), Some(&atmos_layout)], constants);
        // CLOUD-VOXELS: the cells' columns (a buffer: the stage's sampled images are nearly all
        // in use) and the cells' pass's two images.
        let atmos_clouds_layout = layout(gpu, "core sky clouds", &[
            entry(9, float2d(), CS),
            entry(11, super::sampled(wgpu::TextureSampleType::Uint, V::D2), CS),
            entry(12, float2d(), CS),
            entry(13, storage(F::Rgba16Float, V::D2), CS),
            entry(14, storage(F::Rgba16Float, V::D2), CS),
            entry(15, uniform(false), CS),
            entry(16, super::storage_buffer(true), CS),
            entry(17, float2d(), CS),
            entry(18, float2d(), CS),
        ]);
        let with_clouds: Vec<(&str, f64)> = constants.iter().copied().chain([("CLOUD_VOLUME", 1.0)]).collect();
        let atmos_clouds = gpu.validated("core sky clouds", || Ok(compute(gpu, "core sky clouds", core_module, "atmosClouds",
            &[Some(world_layout), Some(cam_layout), Some(&atmos_clouds_layout)], &with_clouds)))
            .map_err(|e| eprintln!("cubarium: the cloud cells are off on this device: {e:#}"))
            .ok();
        let bloom_layout = layout(gpu, "core bloom", &[
            entry(0, float2d(), CS),
            entry(1, storage(F::Rgba16Float, V::D2), CS),
            entry(2, float2d(), CS),
            entry(3, float2d(), CS),
            entry(4, uniform(true), CS),
        ]);
        let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("core bloom"),
            source: wgpu::ShaderSource::Wgsl(BLOOM.into()),
        });
        let bloom = compute(gpu, "core bloom", &module, "main", &[Some(&bloom_layout)], &[]);
        Self { atmos, atmos_clouds, atmos_layout, atmos_clouds_layout, bloom, bloom_layout }
    }
}

impl CoreSky {
    pub(super) fn new(gpu: &Gpu, pipes: &SkyPipelines) -> Self {
        let SkyPipelines { atmos, atmos_clouds, atmos_layout, atmos_clouds_layout, bloom, bloom_layout } = pipes.clone();
        let sky_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core sky"),
            size: SKY_BYTES,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bloom_buffer = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("core bloom"),
            size: SLOT * SLOTS,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            atmos,
            atmos_clouds,
            atmos_layout,
            atmos_clouds_layout,
            bloom,
            bloom_layout,
            sky_buffer,
            bloom_buffer,
            targets: None,
        }
    }

    pub(super) fn ensure_targets(&mut self, gpu: &Gpu, core: &Targets, resolve_layout: &wgpu::BindGroupLayout) {
        if self.targets.as_ref().is_some_and(|t| t.size == core.output_size && t.generation == core.generation) {
            return;
        }
        use wgpu::TextureFormat as F;
        use wgpu::TextureUsages as U;
        let size = core.output_size;
        let d2 = wgpu::TextureDimension::D2;
        let rw = U::STORAGE_BINDING | U::TEXTURE_BINDING | U::COPY_SRC;
        let img = |label: &str, s: (u32, u32)| image(gpu, label, (s.0, s.1, 1), d2, F::Rgba16Float, rw);
        // RENDER_ATTACHMENT: the particle pass blends over them.
        let drawn = |label: &str| image(gpu, label, (size.0, size.1, 1), d2, F::Rgba16Float, rw | U::RENDER_ATTACHMENT);
        let lit = drawn("core sky lit");
        let bloom_src = drawn("core bloom source");
        let shown = img("core shown", size);
        let no_glow = image(gpu, "core no resolved glow", (1, 1, 1), d2, F::Rgba16Float, U::TEXTURE_BINDING);
        let levels: Vec<(Image, Image)> = (0..MAX_LEVELS)
            .map(|i| (img("core bloom level", level_size(size, i)), img("core bloom blur", level_size(size, i))))
            .collect();
        fn tv(i: &Image) -> wgpu::BindingResource<'_> {
            wgpu::BindingResource::TextureView(&i.view)
        }
        let pass = |src: &Image, dst: &Image| {
            group(gpu, "core bloom pass", &self.bloom_layout, &[
                (0, tv(src)),
                (1, tv(dst)),
                (2, tv(&bloom_src)),
                (3, tv(&lit)),
                (4, wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &self.bloom_buffer,
                    offset: 0,
                    size: wgpu::BufferSize::new(48),
                })),
            ])
        };
        let down = (0..MAX_LEVELS)
            .map(|i| pass(if i == 0 { &bloom_src } else { &levels[i - 1].0 }, &levels[i].0))
            .collect();
        let blur_h = levels.iter().map(|(l, b)| pass(l, b)).collect();
        let blur_v = levels.iter().map(|(l, b)| pass(b, l)).collect();
        let up = (1..MAX_LEVELS).map(|i| pass(&levels[i].0, &levels[i - 1].0)).collect();
        let add = pass(&levels[0].0, &shown);
        let resolve_group = group(gpu, "core resolve shown", resolve_layout, &[(0, tv(&shown))]);
        self.targets = Some(SkyTargets {
            size,
            generation: core.generation,
            lit,
            bloom_src,
            shown,
            no_glow,
            _levels: levels,
            atmos: None,
            down,
            blur_h,
            blur_v,
            up,
            add,
            resolve_group,
        });
    }

    /// A history reset can retire its colours without replacing the sky targets.
    pub(super) fn clear_atmos(&mut self) {
        if let Some(t) = &mut self.targets {
            t.atmos = None;
        }
    }

    /// Record the sky pass after the core's refine (the bloom follows, [`Self::record_bloom`],
    /// with the particle pass between them).
    #[allow(clippy::too_many_arguments)]
    pub(super) fn record_atmos(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        world: &wgpu::BindGroup,
        cam_group: &wgpu::BindGroup,
        view: &CoreView,
        look: &SkyLook,
        clouds: &super::clouds::Clouds,
        cloud_reach: f32,
        cloud_inputs: Option<super::cloud_layer::CloudInputs<'_>>,
        (colour, surface): (&wgpu::TextureView, &wgpu::TextureView),
        glow: Option<&wgpu::TextureView>,
        params: &VoxelParams,
        jitter: [f32; 2],
        temporal: bool,
    ) {
        let t = self.targets.as_mut().expect("sky targets");
        let (w, h) = t.size;
        let r = &view.rays;
        let len = |v: [f32; 3]| (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
        let unit = |v: [f32; 3]| {
            let l = len(v).max(1e-12);
            [v[0] / l, v[1] / l, v[2] / l]
        };
        let perspective = len(r.dir_x) > 0.0;
        let (right, down, px_rad, vpp, eye) = if perspective {
            (unit(r.dir_x), unit(r.dir_y), len(r.dir_x), 0.0, r.origin)
        } else {
            let c = |i: usize| r.origin[i] + 0.5 * w as f32 * r.origin_x[i] + 0.5 * h as f32 * r.origin_y[i];
            (unit(r.origin_x), unit(r.origin_y), reference_pixel(h as f32), len(r.origin_x), [c(0), c(1), c(2)])
        };
        let (sky_px, ring) = sky_raster(params.width, params.s);
        let yaw = (-right[2]).atan2(right[0]);
        let mut block: Vec<f32> = vec![
            right[0], right[1], right[2], px_rad,
            -down[0], -down[1], -down[2], if look.map == SkyMap::Dome { 1.0 } else { 0.0 },
            eye[0], eye[1], eye[2], if perspective { 1.0 } else { 0.0 },
            sky_px, ring, yaw, if look.weather { 1.0 } else { 0.0 },
            vpp, look.focus_depth - 0.5 * params.depth as f32, jitter[0], jitter[1],
        ];
        block.extend(clouds.rows([params.width, params.height, params.depth], look.focus_depth, cloud_reach));
        // CLOUD-VOXELS-FINISH: `c1.x`, whether the cells' faces were drawn this frame (none in
        // view: the atmosphere reads none of their images).
        block[24] = f32::from(u8::from(cloud_inputs.as_ref().is_some_and(|c| c.drawn)));
        debug_assert_eq!(block.len() as u64 * 4, SKY_BYTES, "the sky block is SkyCam's size");
        gpu.queue.write_buffer(&self.sky_buffer, 0, bytemuck::cast_slice(&block));
        // Choose the layout first. The cloud pass uses the same resolved colour
        // as the plain pass, but never needs the plain pass's group.
        let (pipeline, inputs) = match (&self.atmos_clouds, cloud_inputs) {
            (Some(p), Some(c)) if clouds.volume() => (p, Some((c.columns, c.accum, c.reveal))),
            _ => (&self.atmos, None),
        };
        if t.atmos.as_ref().is_none_or(|a| &a.surface != surface
            || a.clouds.as_ref().map(|(buf, accum, reveal)| (buf, accum, reveal)) != inputs)
        {
            t.atmos = Some(AtmosGroups {
                surface: surface.clone(),
                clouds: inputs.map(|(buf, accum, reveal)| (buf.clone(), accum.clone(), reveal.clone())),
                colours: [None, None],
                last: 0,
            });
        }
        let glow = glow.unwrap_or(&t.no_glow.view);
        let groups = t.atmos.as_mut().unwrap();
        let colours = &mut groups.colours;
        let held = colours.iter().position(|c| c.as_ref().is_some_and(|(v, g, _)| v == colour && g == glow));
        // A new pair takes the slot the last frame did not use (the pair before it).
        let slot = held.unwrap_or(if temporal { 1 - groups.last } else { 0 });
        groups.last = slot;
        if held.is_none() {
            let tv = wgpu::BindingResource::TextureView;
            let bind = if let Some((columns, accum, reveal)) = inputs {
                group(gpu, "core sky clouds", &self.atmos_clouds_layout, &[
                    (9, tv(colour)), (11, tv(surface)), (12, tv(glow)), (13, tv(&t.lit.view)), (14, tv(&t.bloom_src.view)),
                    (15, self.sky_buffer.as_entire_binding()), (16, columns.as_entire_binding()),
                    (17, tv(accum)), (18, tv(reveal)),
                ])
            } else {
                let label = if temporal { "core sky resolved" } else { "core sky" };
                group(gpu, label, &self.atmos_layout, &[
                    (9, tv(colour)), (11, tv(surface)), (12, tv(glow)), (13, tv(&t.lit.view)), (14, tv(&t.bloom_src.view)),
                    (15, self.sky_buffer.as_entire_binding()),
                ])
            };
            colours[slot] = Some((colour.clone(), glow.clone(), bind));
        }
        let (_, _, bind) = colours[slot].as_ref().unwrap();
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core sky"),
                timestamp_writes: None,
            });
            pass.set_bind_group(0, world, &[0]);
            pass.set_bind_group(1, cam_group, &[]);
            pass.set_pipeline(pipeline);
            pass.set_bind_group(2, bind, &[]);
            pass.dispatch_workgroups(w.div_ceil(8), h.div_ceil(8), 1);
        }
    }

    /// Record the bloom over the sky pass's picture (and the particles drawn over it).
    /// GLOW-EDGE: `resolved`, the sky pass sent it a temporal resolve's glow, whose alpha says how
    /// much of the halo each pixel takes (`rcore_bloom.wgsl`'s add).
    pub(super) fn record_bloom(&self, gpu: &Gpu, encoder: &mut wgpu::CommandEncoder, look: &SkyLook, params: &VoxelParams,
        resolved: bool) {
        let t = self.targets.as_ref().expect("sky targets");
        let (w, h) = t.size;
        // BLOOM-SCREEN (Wrysk 12-11, card 20261211-55kvj): an ordinary game's bloom, a halo of
        // a fixed size on screen (`bloom_px` of a 1080-row picture, scaled with its height),
        // the same at any zoom. It was `bloom_radius` voxel cells at the camera's focus, which
        // grew to a wide haze close up and in the drone view.
        let sigma = params.bloom_px.max(0.0) * 0.5 * h as f32 / 1080.0;
        let on = look.bloom && params.bloom > 0.0 && sigma > 0.0;
        let n = bloom_levels(sigma) as usize;
        let last = level_size((w, h), n - 1);
        let sigma_last = sigma * last.0 as f32 / w as f32;
        let taps = (3.0 * sigma_last).ceil().clamp(1.0, 32.0) as i32;
        let strength = if on { params.bloom.max(0.0) * SCREEN_GAIN } else { 0.0 };
        // (group, mode, source size, target size)
        let mut plan: Vec<(&wgpu::BindGroup, i32, (u32, u32), (u32, u32))> = Vec::new();
        if on {
            for i in 0..n {
                let src = if i == 0 { (w, h) } else { level_size((w, h), i - 1) };
                plan.push((&t.down[i], 0, src, level_size((w, h), i)));
            }
            plan.push((&t.blur_h[n - 1], 1, last, last));
            plan.push((&t.blur_v[n - 1], 2, last, last));
            for i in (1..n).rev() {
                plan.push((&t.up[i - 1], 3, level_size((w, h), i), level_size((w, h), i - 1)));
            }
        }
        plan.push((&t.add, 4, level_size((w, h), 0), (w, h)));
        let mut bytes = vec![0u8; (SLOT * SLOTS) as usize];
        for (k, (_, mode, src, dst)) in plan.iter().enumerate() {
            let ints = [*mode, src.0 as i32, src.1 as i32, taps, dst.0 as i32, dst.1 as i32, 0, 0];
            let o = k * SLOT as usize;
            bytes[o..o + 32].copy_from_slice(bytemuck::cast_slice(&ints));
            let k4 = [strength, sigma_last, f32::from(u8::from(resolved)), 0.0];
            bytes[o + 32..o + 48].copy_from_slice(bytemuck::cast_slice(&k4));
        }
        gpu.queue.write_buffer(&self.bloom_buffer, 0, &bytes[..plan.len() * SLOT as usize]);
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("core bloom"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.bloom);
            for (k, (bind, _, _, dst)) in plan.iter().enumerate() {
                pass.set_bind_group(0, *bind, &[(k as u64 * SLOT) as u32]);
                pass.dispatch_workgroups(dst.0.div_ceil(8), dst.1.div_ceil(8), 1);
            }
        }
    }

}

/// BLOOM-SCREEN: the halo's strength per unit of `[light] bloom` (times the blurred
/// emission). `bloom::SMOOTH_GAIN` (20) was set for a halo spread thin over a wide blur; a
/// tight one keeps its light near the emitter.
pub const SCREEN_GAIN: f32 = 2.0;

const BLOOM: &str = include_str!("../../../shaders/rcore_bloom.wgsl");

/// The sky pass's WGSL: `rcore_sky.wgsl`, appended to the core's.
pub(super) const SKY: &str = include_str!("../../../shaders/rcore_sky.wgsl");

/// CLOUDS' volumes, composed after the sky (`rcore_clouds.wgsl`).
pub(super) const CLOUDS: &str = include_str!("../../../shaders/rcore_clouds.wgsl");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sky_raster_closes_the_ring_round_the_horizon() {
        for (width, s) in [(640, 4), (64, 4), (2000, 13), (1, 1)] {
            let (px, ring) = sky_raster(width, s);
            // A whole number of the ring's pixels, and exactly a turn round the horizon.
            let laps = ring / (width * s) as f32;
            assert!((laps - laps.round()).abs() < 1e-4 && laps >= 1.0, "{width} {s}: {laps}");
            assert!((px * ring - std::f32::consts::TAU).abs() < 1e-4);
        }
    }

    #[test]
    fn bloom_levels_keep_the_blur_two_texels_wide() {
        assert_eq!(bloom_levels(0.5), 1);
        assert_eq!(bloom_levels(3.9), 1);
        for sigma in [4.0f32, 9.0, 30.0, 100.0] {
            let n = bloom_levels(sigma);
            let at = sigma / (1u32 << n) as f32;
            assert!((1.0..=4.0).contains(&at) || n == MAX_LEVELS as u32, "{sigma}: {at} at {n}");
        }
    }

    #[test]
    fn focus_depth_is_the_perspective_distance() {
        let cam = CoreCamera::perspective([100.0, 40.0, 50.0], 30.0, 40.0, 35.0, 120.0);
        assert!((focus_depth(&cam) - cam.zoom).abs() < 1e-3);
        let ortho = CoreCamera::orthographic([100.0, 40.0, 50.0], 30.0, 40.0, 80.0);
        assert!(focus_depth(&ortho) > 0.0);
    }

    #[test]
    fn torus_auto_focus_follows_the_camera_through_whole_and_part_z_laps() {
        let (size, height, depth) = ((96, 64), 24, 24);
        for (yaw, pitch) in [(0.0, 30.0), (37.0, 60.0), (200.0, 15.0)] {
            for camera in [
                CoreCamera::perspective([20.0, 3.0, 5.0], yaw, pitch, 35.0, 50.0),
                CoreCamera::orthographic([20.0, 3.0, 5.0], yaw, pitch, 40.0),
            ] {
                let expected = focus_depth(&camera);
                for dz in [0.0, depth as f32, -(depth as f32), 0.25 * depth as f32] {
                    let moved = CoreCamera { focus: [camera.focus[0], camera.focus[1], camera.focus[2] + dz], ..camera };
                    let view = moved.view(size);
                    let got = auto_focus_depth(&view, size, height, depth, true);
                    assert!((got - expected).abs() < 1e-3, "{yaw} {pitch}, dz {dz}: {got} vs {expected}");
                    // Rings ignore the carried camera focus, retaining the original arithmetic.
                    assert_eq!(auto_focus_depth(&view, size, height, depth, false), view_focus_depth(&view, size, height, depth));
                    let no_camera = CoreView { camera_focus_depth: None, ..view };
                    assert_eq!(auto_focus_depth(&no_camera, size, height, depth, true), view_focus_depth(&view, size, height, depth));
                }
            }
        }
    }
}
#[cfg(test)]
mod distance_haze_tests {
    use super::*;
    use crate::wgpu_backend::mesh_core::haze_reach;
    use super::super::camera::{ZOOM_MAX, ZOOM_MIN};

    #[test]
    fn torus_haze_is_zero_through_ground_start_at_every_pitch_and_zoom() {
        for dims in [(64, 16, 32), (24, 16, 80)] {
            for start_worlds in [0.0, 0.7, 1.8] {
                for step in 0..=16 {
                    let zoom = ZOOM_MIN * (ZOOM_MAX / ZOOM_MIN).powf(step as f32 / 16.0);
                    for pitch in [5.0, 35.0, 90.0] {
                        for camera in [
                            CoreCamera::perspective([0.0; 3], 20.0, pitch, 35.0, zoom),
                            CoreCamera::orthographic([0.0; 3], 20.0, pitch, zoom),
                        ] {
                            let eye = camera.view((160, 90)).eye;
                            let (start, full) = torus_haze_depths(true, dims, true, start_worlds, 0.3);
                            assert_eq!(start, start_worlds * dims.0.max(dims.2) as f32);
                            assert_eq!(full, start + 0.3 * dims.0.max(dims.2) as f32);
                            for height in [-100.0, 0.0, 4096.0] {
                                for distance in [0.0, start * 0.25, start * 0.5] {
                                    let point = [eye[0] + distance, height, eye[2]];
                                    assert_eq!(full_haze_coverage(ground_haze_distance(point, eye), start, full, 2.0), 0.0);
                                }
                            }
                            assert_eq!(full_haze_coverage(start, start, full, 2.0), 0.0);
                            assert_eq!(full_haze_coverage(full, start, full, 2.0), 1.0);
                            // A straight-down camera stays clear at the focus at any altitude.
                            if pitch == 90.0 {
                                assert!(ground_haze_distance(camera.focus, eye) < 0.001);
                            }
                            for (wrap, enabled) in [(false, true), (true, false)] {
                                let (s, f) = torus_haze_depths(wrap, dims, enabled, start_worlds, 0.3);
                                for distance in [0.0, start, full, 1e9] {
                                    assert_eq!(full_haze_coverage(distance, s, f, 2.0), 0.0);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn full_haze_lap_cull_moves_with_the_eye_in_the_ground_plane() {
        for pitch in [5.0, 35.0, 90.0] {
            for zoom in [32.0, 128.0, ZOOM_MAX] {
                let mut view = CoreCamera::perspective([0.0; 3], 30.0, pitch, 35.0, zoom).view((160, 90));
                view.haze_full = torus_haze_depths(true, (64, 16, 32), true, 0.5, 0.25).1;
                view.eye = view.eye.map(f32::round);
                let e = view.eye;
                for (x, z, visible) in [(0.0, 47.0, true), (0.0, 48.0, false), (48.0, 0.0, false), (40.0, 40.0, false)] {
                    let lo = [e[0] + x, -100.0, e[2] + z];
                    let hi = [lo[0] + 64.0, 10000.0, lo[2] + 32.0];
                    assert_eq!(haze_reach(&view, lo, hi), visible, "pitch {pitch}, zoom {zoom}, offset {x},{z}");
                }
                view.haze_full = torus_haze_depths(true, (64, 16, 32), false, 0.5, 0.25).1;
                assert!(haze_reach(&view, [0.0, 0.0, 10000.0], [64.0, 16.0, 10032.0]));
            }
        }
    }

    #[test]
    fn torus_haze_curve_starts_at_zero_is_monotone_and_finishes_exactly() {
        for curve in [1.0, 2.0, 1.5] {
            for (start, full) in [(3.0, 11.0), (0.0, 9.0), (17.0, 27.0)] {
                assert_eq!(full_haze_coverage(start, start, full, curve), 0.0);
                assert_eq!(full_haze_coverage(full, start, full, curve), 1.0);
                assert_eq!(full_haze_coverage(full + 20.0, start, full, curve), 1.0);
                let mut prev = 0.0;
                for step in 0..=200 {
                    let got = full_haze_coverage(step as f32 * full / 200.0, start, full, curve);
                    assert!(got >= prev && (0.0..=1.0).contains(&got));
                    prev = got;
                }
            }
        }
        assert_eq!(full_haze_coverage(7.0, 3.0, 11.0, 1.0), 0.5);
        assert_eq!(full_haze_coverage(7.0, 3.0, 11.0, 2.0), 0.25);
    }
}
