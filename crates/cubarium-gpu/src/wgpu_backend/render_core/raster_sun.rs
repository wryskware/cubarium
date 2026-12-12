//! Whole-world directional shadow pass. Reads the live mesh,
//! figure pose and plant expansion in the same submission as the camera.
use super::*;
use crate::wgpu_backend::{
    mesh_core::MeshCore,
    render_core::{
        SunPath,
        fine_sun::{MAP, MAP_FORMAT, SunWindow},
    },
};

pub(crate) const TERRAIN: &str = include_str!("raster_terrain.wgsl");

#[derive(Clone, PartialEq)]
pub(crate) struct Frame {
    pub(crate) window: Option<SunWindow>,
    pub(crate) side: u32,
    pub(crate) mode: u32,
    pub(crate) receiver_axes: Option<(Vec<bool>, Vec<bool>)>,
    /// The plant casters stand still (the cached map): plant receivers ask at rest too.
    pub(crate) still_plants: bool,
    coarse: bool,
    pub(crate) laps: Vec<(i32, i32)>,
}

impl Frame {
    /// Project the complete caster bounds onto the same receiver tiles as the retained depths.
    pub(crate) fn reaches(&self, lo: [f32; 3], hi: [f32; 3]) -> bool {
        let Some((xs, zs)) = &self.receiver_axes else { return true };
        let win = self.window.unwrap();
        let axis = |i: usize, slope: f32, origin: f32, scale: f32, active: &[bool]| {
            let a = slope*lo[1];
            let b = slope*hi[1];
            let k = scale * active.len() as f32 / self.side as f32;
            let begin = ((lo[i]-a.max(b)-origin)*k).floor().max(0.) as usize;
            let end = (((hi[i]-a.min(b)-origin)*k).ceil().max(0.) as usize).min(active.len());
            begin < end && active[begin..end].iter().any(|&v| v)
        };
        axis(0,win.a,win.x0,win.kx,xs) && axis(2,win.b,win.z0,win.kz,zs)
    }

    pub(crate) fn sphere_reaches(&self, c: [f32;3], radius: f32, dx: f32, dz: f32) -> bool {
        let centre = [c[0]+dx,c[1],c[2]+dz];
        self.reaches(centre.map(|n| n-radius),centre.map(|n| n+radius))
    }

    pub(crate) fn new(
        path: SunPath,
        (w, h, d): (u32, u32, u32),
        torus: bool,
        sun: [f32; 3],
    ) -> Option<Self> {
        let path = match path {
            SunPath::Cached { .. } => SunPath::Raster { terrain_ray: false, draw_only: false, coarse: true, small: false },
            other => other,
        };
        let SunPath::Raster {
            terrain_ray,
            draw_only,
            coarse,
            small,
        } = path
        else {
            return None;
        };
        let side = if small { MAP / 2 } else { MAP };
        let mut laps = Vec::new();
        // DUSK-SHADOWS: any sun above the horizon, however low: its shadows follow it down.
        let window = (sun[1] > 0.0).then(|| {
            let (a, b) = (sun[0] / sun[1], sun[2] / sun[1]);
            let (w, h, d) = (w as f32, h as f32, d as f32);
            let z0 = if torus { 0. } else { (-h * b).min(0.) };
            let deep = if torus { d } else { d + h * b.abs() };
            laps = sun_laps(a, b, w, h, d, torus);
            SunWindow {
                a,
                b,
                x0: 0.,
                z0,
                kx: side as f32 / w,
                kz: side as f32 / deep,
                strength: 1.,
            }
        });
        Some(Self {
            window,
            side,
            mode: if draw_only {
                3
            } else if terrain_ray {
                1
            } else {
                2
            },
            coarse,
            receiver_axes: None,
            still_plants: false,
            laps,
        })
    }
}

/// The laps (whole periods `w` in x, `d` in z on a torus) the casters are drawn in for a sun
/// of slopes `a`, `b` (its x and z over its y) in a world `h` high: a caster at height y lands
/// `a y`, `b y` from where it stands, give or take 16 voxels for posed limbs and wind-blown
/// cells crossing a seam. DUSK-SHADOWS: only the laps along the sun's line, not every pair
/// of the x and z ranges: a low sun's shadow is long one way, so the count grows with the
/// shadow's length, not with its square.
pub(crate) fn sun_laps(a: f32, b: f32, w: f32, h: f32, d: f32, torus: bool) -> Vec<(i32, i32)> {
    let range = |lo: f32, hi: f32, period: f32| {
        ((lo.min(hi).min(0.) - 16.) / period).floor() as i32..=((lo.max(hi).max(0.) + 16.) / period).ceil() as i32
    };
    let range_of = |lo: f32, hi: f32, period: f32| {
        ((lo.min(hi) - 16.) / period).floor() as i32..=((lo.max(hi) + 16.) / period).ceil() as i32
    };
    let mut laps = Vec::new();
    for x in range(0., a * h, w) {
        if !torus {
            laps.push((x, 0));
            continue;
        }
        // The heights whose x shift lies within a period (and the margin) of this lap.
        let (y0, y1) = if a.abs() < 1e-6 {
            (0., h)
        } else {
            let (p, q) = (((x - 1) as f32 * w - 16.) / a, ((x + 1) as f32 * w + 16.) / a);
            (p.min(q).max(0.), p.max(q).min(h))
        };
        if y0 > y1 {
            continue;
        }
        for z in range_of(b * y0, b * y1, d) {
            laps.push((x, z));
        }
    }
    laps
}

pub(crate) fn depth_pass<'a>(
    e: &'a mut wgpu::CommandEncoder,
    v: &wgpu::TextureView,
    name: &str,
    clear: bool,
) -> wgpu::RenderPass<'a> {
    e.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some(name),
        color_attachments: &[],
        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
            view: v,
            depth_ops: Some(wgpu::Operations {
                load: if clear {
                    wgpu::LoadOp::Clear(0.)
                } else {
                    wgpu::LoadOp::Load
                },
                store: wgpu::StoreOp::Store,
            }),
            stencil_ops: None,
        }),
        ..Default::default()
    })
}

#[derive(Clone)]
pub(crate) struct Pipelines {
    terrain: wgpu::RenderPipeline,
    plants: [wgpu::RenderPipeline; 2],
    figures: wgpu::RenderPipeline,
    plant_cull: Option<super::CullPipelines>,
}

pub(crate) struct PlantCull {
    coarse_args: wgpu::Buffer,
    cull: LifeCull,
}

impl PlantCull {
    fn new(gpu: &Gpu, pipes: &super::CullPipelines) -> Self {
        let args = gpu.buffer(&wgpu::BufferDescriptor {
            label: Some("sun proxy draw"),
            size: 16 * crate::wgpu_backend::life_feed::CULL_LAPS as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::INDIRECT,
            mapped_at_creation: false,
        });
        gpu.queue.write_buffer(
            &args,
            0,
            bytemuck::cast_slice(&[[6u32, 0, 0, 0]; crate::wgpu_backend::life_feed::CULL_LAPS]),
        );
        Self { coarse_args: args, cull: LifeCull::with_pipelines(gpu, pipes) }
    }
}

impl Pipelines {
    pub(in crate::wgpu_backend::render_core) fn new(
        gpu: &Gpu,
        world_layout: &wgpu::BindGroupLayout,
        life: &LifePipelines,
        spec: Specialization,
        wrap_z: bool,
    ) -> Result<Self> {
        let fed = spec.0[shader::FEED_LIFE];
        let plant_layout = plant_data_layout(gpu, fed);
        let build = |src: &str,
                     vertex: &str,
                     frag: Option<&str>,
                     data: Option<&wgpu::BindGroupLayout>,
                     bytes,
                     mode: u32|
         -> Result<_> {
            let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(vertex),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });
            let groups = [Some(world_layout), data, Some(&life.cam_layout)];
            let layout = gpu
                .device
                .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(vertex),
                    bind_group_layouts: if data.is_some() { &groups } else { &[] },
                    immediate_size: bytes,
                });
            let mut spec = spec;
            if vertex == "rcPlantVert" {
                spec.0[10] = true;
            }
            let constants = module_constants(src, spec, wrap_z)?;
            let mut cs: Vec<_> = constants.iter().map(|(k, v)| (k.as_str(), *v)).collect();
            if data.is_some() {
                cs.push(("SUN_CASTER", f64::from(mode)));
            }
            let opts = wgpu::PipelineCompilationOptions {
                constants: &cs,
                ..Default::default()
            };
            let positions = [Some(wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            })];
            let pipe = crate::pipeline_cache::render_pipeline(
                &gpu.device,
                &wgpu::RenderPipelineDescriptor {
                    label: Some(vertex),
                    layout: Some(&layout),
                    vertex: wgpu::VertexState {
                        module: &module,
                        entry_point: Some(vertex),
                        compilation_options: opts.clone(),
                        buffers: if data.is_some() { &[] } else { &positions },
                    },
                    fragment: frag.map(|f| wgpu::FragmentState {
                        module: &module,
                        entry_point: Some(f),
                        compilation_options: opts,
                        targets: &[],
                    }),
                    primitive: Default::default(),
                    depth_stencil: Some(wgpu::DepthStencilState {
                        format: MAP_FORMAT,
                        depth_write_enabled: Some(true),
                        depth_compare: Some(wgpu::CompareFunction::Greater),
                        stencil: Default::default(),
                        bias: Default::default(),
                    }),
                    multisample: Default::default(),
                    multiview_mask: None,
                    cache: gpu.disk_pipeline_cache(),
                },
            );
            Ok(pipe)
        };
        let p = plant_source_for(fed)?;
        Ok(Self {
            terrain: build(TERRAIN, "terrainSunVertex", None, None, 48, 0)?,
            plants: [
                build(
                    &p,
                    "rcPlantVert",
                    Some("plantSunMask"),
                    Some(&plant_layout),
                    64,
                    1,
                )?,
                build(&p, "rcPlantVert", None, Some(&plant_layout), 64, 2)?,
            ],
            plant_cull: life.feed.as_ref().map(|p| p.cull.clone()),
            figures: build(
                &figure_source()?,
                "rcFigVert",
                None,
                Some(&life.data_layout),
                32,
                1,
            )?,
        })
    }

    pub(in crate::wgpu_backend::render_core) fn record(
        &self,
        plant_cull: &mut Option<PlantCull>,
        gpu: &Gpu,
        enc: &mut wgpu::CommandEncoder,
        r: &Frame,
        target: &wgpu::TextureView,
        cached: bool,
        life: &mut Life,
        mesh: Option<&MeshCore>,
        renderer: &VoxelRenderer,
        world: &wgpu::BindGroup,
        _top: i32,
        mark: &impl Fn(&mut wgpu::CommandEncoder, u32),
    ) -> Result<(u64, figures::Packed)> {
        let win = r.window.unwrap();
        let mut terrain_quads = 0u64;
        let mut figure_cubes = 0u64;
        let (w, h, d) = life.world_size;
        let sx = 2. * win.kx / r.side as f32;
        let sz = -2. * win.kz / r.side as f32;
        let vp = [
            [sx, 0., 0., 0.],
            [-sx * win.a, -sz * win.b, 1. / h as f32, 0.],
            [0., sz, 0., 0.],
            [-1. - sx * win.x0, 1. - sz * win.z0, 0., 1.],
        ];
        {
            let mut pass = depth_pass(enc, target, "sun terrain", !cached);
            if r.mode >= 2
                && let Some(mesh) = mesh
            {
                pass.set_pipeline(&self.terrain);
                for &(x, z) in &r.laps {
                    let u = [
                        win.a,
                        win.b,
                        win.x0,
                        win.z0,
                        2. * win.kx / r.side as f32,
                        -2. * win.kz / r.side as f32,
                        x as f32 * w as f32,
                        z as f32 * d as f32,
                        1. / h as f32,
                        0.,
                        0.,
                        0.,
                    ];
                    pass.set_immediates(0, bytemuck::cast_slice(&u));
                    terrain_quads += mesh.draw_sun(
                        &mut pass,
                        &vp,
                        [x as f32 * w as f32, z as f32 * d as f32],
                        _top as u32, |lo, hi| r.reaches(lo, hi),
                    );
                }
            }
        }
        mark(enc, 23);
        if !cached && let Some(ld) = life.life_draw.clone().filter(|_| life.feeds_life()) {
            let offsets: Vec<_> = r
                .laps
                .iter()
                .map(|&(x, z)| [x as f32 * w as f32, 0., z as f32 * d as f32])
                .collect();
            let plant_cull = plant_cull.get_or_insert_with(|| {
                PlantCull::new(gpu, self.plant_cull.as_ref().expect("warmed feed cull"))
            });
            let culled = plant_cull
                .cull
                .record(gpu, enc, &ld, vp, &offsets, life.cord_reach, &[])?;
            let list = plant_cull.cull.list().clone();
            if let Some((data, _)) = life.feed_groups(gpu, &ld, &list) {
                let args = culled.as_ref().map_or(&ld.args, |c| &c.args);
                if r.coarse {
                    let n = culled.as_ref().map_or(1, |c| c.laps);
                    for j in 0..n as u64 {
                        enc.copy_buffer_to_buffer(
                            args,
                            16 * j + 4,
                            &plant_cull.coarse_args,
                            16 * j + 4,
                            4,
                        );
                    }
                }
                let mut pass = depth_pass(enc, target, "sun plants", false);
                pass.set_pipeline(&self.plants[usize::from(r.coarse)]);
                pass.set_bind_group(0, world, &[0]);
                pass.set_bind_group(1, &data, &[]);
                pass.set_bind_group(2, &life.cam_group, &[]);
                for (j, &(x, z)) in r.laps.iter().enumerate() {
                    let push = PlantPush {
                        geom: [life.s as i32, life.rise as i32, life.base, w as i32],
                        k: [
                            if culled.is_some() { j as i32 } else { -1 },
                            1,
                            x,
                            if life.wrap_z { z } else { d as i32 },
                        ],
                        t: [ld.clock, ld.grow_s, BIAS, life.cord_reach],
                        layer: [0.; 4],
                    };
                    pass.set_immediates(0, bytemuck::bytes_of(&push));
                    pass.draw_indirect(
                        if r.coarse { &plant_cull.coarse_args } else { args },
                        if culled.is_some() { 16 * j as u64 } else { 0 },
                    );
                }
            }
        }
        mark(enc, 24);
        let (frame, _, _) = renderer.life_inputs();
        let packed = figures::pack_core(frame, life.s);
        // The camera draws from these same buffers later in the submission.
        life.upload_figures(gpu, &packed);
        let mut pass = depth_pass(enc, target, "sun figures and fine models", false);
        pass.set_pipeline(&self.figures);
        pass.set_bind_group(0, world, &[0]);
        pass.set_bind_group(1, &life.fig_data, &[]);
        pass.set_bind_group(2, &life.cam_group, &[]);
        for (tile, first, count, fig, is_b) in packed.core_draws() {
            if count == 0
                || is_b
                || life
                    .fine
                    .as_ref()
                    .is_some_and(|f| f.hides(packed.core_frame_index(fig)))
            {
                continue;
            }
            for &(x, z) in &r.laps {
                if packed.reach.get(tile as usize).is_some_and(|&(c,radius)| !r.sphere_reaches(c,radius,x as f32*w as f32,z as f32*d as f32)) { continue; }
                figure_cubes += u64::from(count);
                let push = FigurePush {
                    k: [tile as i32, fig as i32, x, z],
                    atlas: [0.; 4],
                };
                pass.set_immediates(0, bytemuck::bytes_of(&push));
                pass.draw(0..36, first..first + count);
            }
        }
        if let Some(f) = &life.fine {
            f.draw_sun(&mut pass);
        }
        if cached && std::env::var_os("CUBARIUM_SHADOW_COUNTS").is_some() {
            eprintln!("shadow_dynamic terrain_quads={terrain_quads} figure_cubes={figure_cubes} fine_faces={}", life.fine.as_ref().map_or(0, |f| f.sun_faces()));
        }
        Ok((terrain_quads, packed))
    }
}

/// The hybrid path also traces terrain for fragments of regular, fine and live figures.
pub(in crate::wgpu_backend::render_core) struct Receivers {
    pub(super) figures: wgpu::RenderPipeline,
    pub(super) fine: wgpu::RenderPipeline,
    pub(super) live: wgpu::RenderPipeline,
    pub(super) images: wgpu::BindGroupLayout,
}

#[cfg(feature = "rtx")]
impl Receivers {
    pub(in crate::wgpu_backend::render_core) fn new(
        gpu: &Gpu,
        r: &VoxelRenderer,
        life: &Life,
    ) -> Result<Self> {
        use wgpu::TextureFormat as F;
        let images = layout(
            gpu,
            "animal terrain ray",
            &[
                texture_entry(
                    16,
                    wgpu::TextureSampleType::Float { filterable: false },
                    false,
                ),
                wgpu::BindGroupLayoutEntry {
                    binding: PLANT_TLAS,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::AccelerationStructure {
                        vertex_return: false,
                    },
                    count: None,
                },
            ],
        );
        let build =
            |source: String, data: &wgpu::BindGroupLayout, vs: &str, fs: &str| -> Result<_> {
                let source = terrain_ray_source(&source)?;
                let cs = module_constants(
                    &source,
                    Specialization(crate::wgpu_backend::render_core::CorePipelines::spec_of(&r.params())),
                    life.wrap_z,
                )?;
                let mut cs: Vec<_> = cs.iter().map(|(k, v)| (k.as_str(), *v)).collect();
                cs.push(("MR_SUN", 2.));
                let module = gpu.cached_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(fs),
                    source: wgpu::ShaderSource::Wgsl(source.into()),
                });
                Ok(render_pipeline(
                    gpu,
                    fs,
                    &[
                        Some(r.world_layout()),
                        Some(data),
                        Some(&life.cam_layout),
                        Some(&images),
                    ],
                    32,
                    (&module, vs, &cs),
                    (&module, fs, &cs),
                    &[
                        plain(F::Rgba16Float),
                        plain(F::R32Uint),
                        plain(F::Rgba16Float),
                    ],
                    true,
                    FIG_SAMPLES,
                ))
            };
        let fine = super::super::fine::fine_data_layout(gpu);
        let live = layout(gpu, "live draw data", &[storage_entry(0), storage_entry(1)]);
        Ok(Self {
            figures: build(
                figure_source()?,
                &life.data_layout,
                "rcFigVert",
                "rcFigFrag",
            )?,
            fine: build(
                crate::wgpu_backend::render_core::fine::fine_source()?,
                &fine,
                "rcFineVert",
                "rcFineFrag",
            )?,
            live: build(
                crate::wgpu_backend::render_core::fine_live::live_draw_source()?,
                &live,
                "rcLiveVert",
                "rcLiveFrag",
            )?,
            images,
        })
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn changed_receivers_can_disqualify_a_cached_caster_under_the_same_sun() {
        let mut frame = Frame::new(SunPath::FILTERED_MAP, (64, 32, 48), true, [0., 1., 0.]).unwrap();
        frame.still_plants = true;
        frame.receiver_axes = Some((vec![true, false], vec![true, true]));
        let old = frame.clone();
        let casts = |f: &Frame| f.sphere_reaches([12., 3., 8.], 1., 0., 0.);
        assert!(old == frame && casts(&old));
        frame.receiver_axes = Some((vec![false, true], vec![true, true]));
        assert!(!casts(&frame));
        assert!(old != frame, "a different set of casts needs fresh draw records");
    }

    #[test]
    fn ring_window_covers_rays_leaving_both_ends_of_the_strip() {
        let f = Frame::new(
            SunPath::Raster {
                terrain_ray: false,
                draw_only: false,
                coarse: false,
                small: true,
            },
            (80, 10, 50),
            false,
            [0., 0.6, 0.8],
        )
        .unwrap();
        let win = f.window.unwrap();
        assert!((win.z0 + 10. * 4. / 3.).abs() < 0.0001);
        assert!(((50. - win.z0) * win.kz - f.side as f32).abs() < 0.001);
        assert!(f.laps.iter().all(|p| p.1 == 0));
    }

    /// DUSK-SHADOWS: every lap a caster at any height lands in is drawn, for suns from
    /// high to a hair over the horizon, and a low sun's laps grow with its shadow's length
    /// (the line), not its square (every x lap times every z lap).
    #[test]
    fn sun_laps_hold_every_lap_a_caster_lands_in_and_run_along_the_line() {
        let (w, h, d) = (64., 32., 48.);
        for &(a, b) in &[(0.5f32, -0.3f32), (-3.0, 2.0), (40.0, -25.0), (-120.0, -90.0), (0.0, 60.0)] {
            let laps = sun_laps(a, b, w, h, d, true);
            for k in 0..=(h as i32 * 8) {
                let y = k as f32 / 8.0;
                // A caster at height y lands a y, b y away: lap i is wanted where i w is
                // within a period of that (it lands in the window from somewhere in its lap).
                let want = |shift: f32, period: f32| {
                    ((shift - period) / period).ceil() as i32..=((shift + period) / period).floor() as i32
                };
                for i in want(a * y, w) {
                    for j in want(b * y, d) {
                        assert!(laps.contains(&(i, j)), "a {a} b {b}: lap {i},{j} for height {y} missing");
                    }
                }
            }
            let xs = ((a * h).abs() / w).ceil() as usize + 3;
            let zs = ((b * h).abs() / d).ceil() as usize + 3;
            assert!(laps.len() <= 6 * (xs + zs), "a {a} b {b}: {} laps for {xs} x {zs}", laps.len());
        }
        // A ring: one row, every x lap the shear crosses.
        let ring = sun_laps(-50.0, 30.0, w, h, d, false);
        assert!(ring.iter().all(|p| p.1 == 0));
        assert!(ring.contains(&(-25, 0)) && ring.contains(&(0, 0)));
    }

    #[test]
    fn a_sun_just_over_the_horizon_still_has_a_map_and_one_under_it_none() {
        let path = SunPath::FILTERED_MAP;
        let low: [f32; 3] = [0.8, 0.005, -0.6];
        let n = (low[0] * low[0] + low[1] * low[1] + low[2] * low[2]).sqrt();
        let f = Frame::new(path, (64, 32, 48), true, low.map(|c| c / n)).unwrap();
        assert!(f.window.is_some());
        let set = Frame::new(path, (64, 32, 48), true, [0.8, 0.0, -0.6]).unwrap();
        assert!(set.window.is_none());
    }
}
