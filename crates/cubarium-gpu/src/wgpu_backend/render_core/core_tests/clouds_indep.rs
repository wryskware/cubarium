//! CLOUDS-TESTS (independent pass): the cloud layer's laws on a map whose sides (60 x 44) are
//! a multiple of neither the cloud cell (8) nor the field's feature size (32).
//!
//! Two kinds of check:
//! - **The production WGSL sampled** (`clField`, `clShadowAt`, as the app composes them, with
//!   the weather and sky rows set by hand): the field and both shadow sources loop with the
//!   map on both axes and meet themselves across the wrap; the shadow falls where the sun's
//!   ray through the ground meets cloud (not straight under it, not away from the sun); it
//!   moves with the drift; `smooth` and `cells` shade the same broad areas, `smooth` without
//!   cell-sized steps.
//! - **Whole frames through the render core**: a camera moved a lap and a drift of a lap draw
//!   the same picture; at night clouds are never brighter than the sky behind them and cast
//!   no shadow; from the ground the clouds fade out toward `clouds_reach` instead of stopping
//!   there; the shadow source never changes the cloud bodies drawn.
//!
//! Expectations come from the requirements' meaning (a torus has no seam; a shadow is cast
//! along the sun; a fade has no cliff), never from recorded pictures or values. Skips
//! without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::clouds::{CloudLook, CloudView, Clouds, ShadowFrom};
use crate::wgpu_backend::render_core::horizon::{Horizon, LandEnd};
use crate::wgpu_backend::render_core::Primary;
use crate::weather::{Look, Weather, WeatherEase};

const W: u32 = 60;
const D: u32 = 44;
const H: u32 = 16;
const SIZE: (u32, u32) = (160, 96);
/// The probe's slab: the map's top (16) plus 8, 48 thick; features of 32, 8-voxel cells.
const SLAB: (f32, f32) = (24.0, 72.0);
const GROUND: f32 = 2.0;
/// The probe's sun, toward it (no tidy ratios, so no sample sits on a cell's edge).
fn sun() -> [f32; 3] {
    let v = [0.47f32, 0.81, 0.29];
    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    [v[0] / l, v[1] / l, v[2] / l]
}

// --- the production WGSL, sampled ----------------------------------------------------------

fn function(source: &str, name: &str) -> String {
    let start = source.find(&format!("fn {name}(")).expect(name);
    let open = start + source[start..].find('{').unwrap();
    let mut depth = 0;
    for (i, c) in source[open..].char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return source[start..open + i + 1].to_string();
                }
            }
            _ => {}
        }
    }
    panic!("unterminated {name}")
}

/// Each query `(x, z, drift, from)` reads `(clField(x, z), clShadowAt(x, GROUND, z), 0, 0)`
/// under cover 0.5 at full day (shadow strength 1), the blocky look, shadows from the smooth
/// shapes (`from` 0) or the cells (1).
fn probe_source() -> String {
    let world = include_str!("../../../../shaders/world.wgsl");
    let voxel = include_str!("../../../../shaders/voxel.wgsl");
    let rcore = include_str!("../../../../shaders/rcore.wgsl");
    let clouds = include_str!("../../../../shaders/rcore_clouds.wgsl");
    let l = sun();
    let mut s = format!(
        r#"
        const W = {W}; const D = {D};
        override WRAP_Z: bool = true;
        struct Weather {{ cloudK: vec4<f32>, sunK: vec4<f32>, dayL: vec4<f32>, dayA: vec4<f32> }}
        struct Sky {{ c0: vec4<f32>, c1: vec4<f32>, c2: vec4<f32> }}
        struct Cam {{ bend: vec4<f32> }}
        var<private> u: Weather;
        var<private> sk: Sky;
        var<private> cam: Cam;
        @group(0) @binding(0) var<storage, read> queries: array<vec4<f32>>;
        @group(0) @binding(1) var<storage, read_write> answers: array<vec4<f32>>;
        @compute @workgroup_size(64)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {{
            let i = g.x;
            if (i >= arrayLength(&queries)) {{ return; }}
            let q = queries[i];
            u.cloudK = vec4(0.5, q.z, 0.0, 0.0);
            u.sunK = vec4({}, {}, {}, 0.0);
            u.dayL = vec4(0.0, 1.0, 0.0, 0.0);
            u.dayA = vec4(0.0, 0.0, 0.0, 1.0);
            sk.c0 = vec4({}, {}, 8.0, 2.0);
            sk.c1 = vec4(32.0, 0.0, 1.0, 0.0);
            sk.c2 = vec4(0.0, 0.0, q.w, 0.0);
            cam.bend = vec4(0.0);
            answers[i] = vec4(clField(q.xy), clShadowAt(vec3(q.x, {GROUND:?}, q.y)), 0.0, 0.0);
        }}
    "#,
        l[0], l[1], l[2], SLAB.0, SLAB.1
    );
    // The clouds' own constants, as the app has them.
    for line in clouds.lines().filter(|l| l.starts_with("const CL_")) {
        s.push_str(line);
        s.push('\n');
    }
    for (text, names) in [
        (world, vec!["wrapMod", "cellHash"]),
        (voxel, vec!["wrapI", "hash01", "vnoise", "vnoiseZ"]),
        (rcore, vec!["rcBendDrop"]),
        (clouds, vec!["clLook", "clH", "clNoise", "clField", "clFloor", "clRoof", "clCellSize", "clCellIn", "clCellAt", "clShadowAt"]),
    ] {
        for name in names {
            s.push_str(&function(text, name));
            s.push('\n');
        }
    }
    s
}

/// The answers to `queries`, in order.
fn probe(gpu: &Gpu, queries: &[[f32; 4]]) -> Vec<[f32; 2]> {
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("cloud shadow probe"),
        source: wgpu::ShaderSource::Wgsl(probe_source().into()),
    });
    let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("cloud shadow probe"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: wgpu::PipelineCompilationOptions { constants: &[("WRAP_Z", 1.0)], ..Default::default() },
        cache: None,
    });
    let bytes = (queries.len() * 16) as u64;
    let buffer = |usage| gpu.buffer(&wgpu::BufferDescriptor { label: None, size: bytes, usage, mapped_at_creation: false });
    let input = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
    let out = buffer(wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
    let read = buffer(wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ);
    gpu.queue.write_buffer(&input, 0, bytemuck::cast_slice(queries));
    let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: None,
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: input.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: out.as_entire_binding() },
        ],
    });
    let mut encoder = gpu.encoder("cloud shadow probe");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor::default());
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups((queries.len() as u32).div_ceil(64), 1, 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
    let v: Vec<[f32; 4]> = map_read(gpu, encoder, &read, |b| b.chunks_exact(16).map(bytemuck::pod_read_unaligned).collect());
    assert!(gpu.take_errors().is_empty(), "the probe ran with errors");
    v.into_iter().map(|a| [a[0], a[1]]).collect()
}

/// Queries collected in one list; each batch remembers where its answers start.
#[derive(Default)]
struct Queries(Vec<[f32; 4]>);

impl Queries {
    fn add(&mut self, q: impl IntoIterator<Item = [f32; 4]>) -> std::ops::Range<usize> {
        let a = self.0.len();
        self.0.extend(q);
        a..self.0.len()
    }
}

const SMOOTH: f32 = 0.0;
const CELLS: f32 = 1.0;
const DRIFT: f32 = 7.25;

/// The grid of ground points, a little off the voxel grid.
fn grid() -> Vec<(f32, f32)> {
    (0..D).flat_map(|z| (0..W).map(move |x| (x as f32 + 0.3, z as f32 + 0.3))).collect()
}

/// Requirement 3 at the source: on a 60 x 44 torus (cells 8, features 32: neither divides
/// either side) a ground point and the same point a lap over (x, z, both) read the same field
/// and the same shadow from both sources; across the wrap the field and the smooth shadow
/// step no more than between neighbours inside the map; a drift of a whole lap changes
/// nothing. Requirement 4: a drift of 3.3 voxels moves the smooth shadow 3.3 voxels.
#[test]
fn the_field_and_both_shadows_loop_on_a_map_no_cell_or_feature_divides() {
    let Ok(gpu) = Gpu::open() else { return };
    let mut q = Queries::default();
    let g = grid();
    let laps = [(0.0, 0.0), (W as f32, 0.0), (0.0, -(D as f32)), (-(W as f32), D as f32)];
    let lap: Vec<_> = laps.iter().map(|&(dx, dz)| {
        [SMOOTH, CELLS].map(|from| q.add(g.iter().map(|&(x, z)| [x + dx, z + dz, DRIFT, from])))
    }).collect();
    let drift_lap = [SMOOTH, CELLS].map(|from| q.add(g.iter().map(|&(x, z)| [x, z, DRIFT + W as f32, from])));
    let moved = q.add(g.iter().map(|&(x, z)| [x, z, DRIFT + 3.3, SMOOTH]));
    let back = q.add(g.iter().map(|&(x, z)| [x - 3.3, z, DRIFT, SMOOTH]));
    // Pairs 0.1 apart straddling x = k (z = k): k = 0 is the wrap.
    let across_x = |k: u32| q_pairs((0..D).map(move |z| (k as f32, z as f32 + 0.3)), [0.05, 0.0]);
    let across_z = |k: u32| q_pairs((0..W).map(move |x| (x as f32 + 0.3, k as f32)), [0.0, 0.05]);
    let xs: Vec<_> = (0..W).map(|k| q.add(across_x(k))).collect();
    let zs: Vec<_> = (0..D).map(|k| q.add(across_z(k))).collect();
    let a = probe(&gpu, &q.0);

    let n = g.len();
    let names = ["field", "shadow"];
    for (from, fname) in [(0, "smooth"), (1, "cells")] {
        for (li, &(dx, dz)) in laps.iter().enumerate().skip(1) {
            let mut off = 0;
            for i in 0..n {
                for c in 0..2 {
                    let (p, r) = (a[lap[0][from].start + i][c], a[lap[li][from].start + i][c]);
                    if (p - r).abs() > 1e-3 {
                        off += 1;
                        if fname == "smooth" {
                            panic!("{fname} {}: {:?} reads {p}, a lap over ({dx}, {dz}) {r}", names[c], g[i]);
                        }
                    }
                }
            }
            // A cell shadow may flip where float rounding puts a sample on a cell's edge.
            assert!(off <= 3, "{fname}: {off} of {n} points read otherwise a lap over ({dx}, {dz})");
        }
        let off = (0..n).filter(|&i| (0..2).any(|c| (a[lap[0][from].start + i][c] - a[drift_lap[from].start + i][c]).abs() > 1e-3)).count();
        assert!(off <= 3, "{fname}: a drift of a whole lap changed {off} of {n} points");
    }
    for i in 0..n {
        for c in 0..2 {
            let (m, b) = (a[moved.start + i][c], a[back.start + i][c]);
            assert!((m - b).abs() < 1e-3, "drift: {} at {:?} after 3.3 more drift is {m}, 3.3 back upwind it was {b}", names[c], g[i]);
        }
    }
    // Across the wrap: the step from x -0.05 to 0.05 against the same steps inside.
    for (pairs, axis) in [(&xs, "x"), (&zs, "z")] {
        for c in 0..2 {
            let step = |r: &std::ops::Range<usize>| (r.start..r.end).step_by(2).map(|i| (a[i][c] - a[i + 1][c]).abs()).fold(0.0f32, f32::max);
            let wrap = step(&pairs[0]);
            let inside = pairs[1..].iter().map(step).fold(0.0f32, f32::max);
            assert!(wrap <= 1.5 * inside + 1e-3, "{axis}: the smooth {} steps {wrap} across the wrap, at most {inside} inside", names[c]);
        }
    }
    let f: Vec<f32> = a[lap[0][0].clone()].iter().map(|v| v[0]).collect();
    assert!(f.iter().any(|&x| x > 0.5) && f.iter().any(|&x| x <= 0.002), "the fixture has cloud and clear sky");
}

/// `(x, z) - h` and `(x, z) + h` for each point, smooth shadows, at the drift.
fn q_pairs(points: impl Iterator<Item = (f32, f32)>, h: [f32; 2]) -> Vec<[f32; 4]> {
    points.flat_map(|(x, z)| [[x - h[0], z - h[1], DRIFT, SMOOTH], [x + h[0], z + h[1], DRIFT, SMOOTH]]).collect()
}

/// Requirement 4 at the source: ground whose ray toward the sun crosses the slab through
/// cloud is in shadow; ground whose sun ray meets no cloud anywhere in the slab is lit, even
/// when a cloud stands straight over it. Requirement 5: the cells shade the same broad areas
/// as the smooth shapes, and the smooth shadow falls off across its edges with no cell-sized
/// steps where the cells' shadow jumps.
#[test]
fn shadows_fall_along_the_sun_and_smooth_has_no_cell_steps() {
    let Ok(gpu) = Gpu::open() else { return };
    let l = sun();
    let mut q = Queries::default();
    let g = grid();
    let smooth = q.add(g.iter().map(|&(x, z)| [x, z, DRIFT, SMOOTH]));
    let cells = q.add(g.iter().map(|&(x, z)| [x, z, DRIFT, CELLS]));
    // The field along each point's sun ray, every voxel of height through the slab.
    let heights: Vec<f32> = (0..=48).map(|k| SLAB.0 + k as f32).collect();
    let along = q.add(g.iter().flat_map(|&(x, z)| heights.iter().map(move |&y| {
        let t = (y - GROUND) / l[1];
        [x + l[0] * t, z + l[2] * t, DRIFT, SMOOTH]
    })));
    let rows = [5.3f32, 17.3, 29.3, 41.3];
    let line = |from: f32| rows.iter().flat_map(move |&z| (0..480).map(move |i| [i as f32 * 0.125, z, DRIFT, from])).collect::<Vec<_>>();
    let line_smooth = q.add(line(SMOOTH));
    let line_cells = q.add(line(CELLS));
    let a = probe(&gpu, &q.0);

    let (mut cloudy, mut clear, mut overhead) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..g.len() {
        let ray: Vec<f32> = (0..heights.len()).map(|k| a[along.start + i * heights.len() + k][0]).collect();
        let s = a[smooth.start + i][1];
        if ray.iter().copied().fold(0.0f32, f32::max) > 0.3 {
            cloudy.push(s);
        } else if ray.iter().all(|&f| f <= 0.002) {
            clear.push(s);
            if a[smooth.start + i][0] > 0.3 {
                overhead.push(s);
            }
        }
    }
    let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len().max(1) as f32;
    assert!(cloudy.len() > 100 && clear.len() > 200 && overhead.len() > 10,
        "the fixture has each kind of ground ({} cloudy, {} clear, {} clear under a cloud overhead)", cloudy.len(), clear.len(), overhead.len());
    assert!(mean(&cloudy) > 0.3, "ground whose sun ray crosses cloud: mean shadow {}", mean(&cloudy));
    assert!(mean(&clear) < 0.02, "ground whose sun ray meets no cloud: mean shadow {}", mean(&clear));
    let worst = overhead.iter().copied().fold(0.0f32, f32::max);
    assert!(worst < 0.05, "a cloud straight overhead but none toward the sun shades the ground {worst}");

    // The same broad areas.
    let (mut lit, mut dark) = (Vec::new(), Vec::new());
    for i in 0..g.len() {
        let (s, c) = (a[smooth.start + i][1], a[cells.start + i][1]);
        if s > 0.5 { dark.push(c) } else if s < 0.05 { lit.push(c) }
    }
    assert!(dark.len() > 100 && lit.len() > 200, "{} under the smooth shadow, {} clear", dark.len(), lit.len());
    assert!(mean(&dark) - mean(&lit) > 0.5,
        "cells under the smooth shadow's core {} against its clear ground {}", mean(&dark), mean(&lit));

    // Edges along four rows, every eighth of a voxel: crossings of a half, the samples
    // between 0.15 and 0.85, and cliffs (a step over a half between neighbours).
    let edges = |r: &std::ops::Range<usize>| {
        let (mut cross, mut mid, mut cliffs) = (0, 0, 0);
        for row in 0..rows.len() {
            let s: Vec<f32> = (0..480).map(|i| a[r.start + row * 480 + i][1]).collect();
            for i in 0..s.len() {
                if s[i] > 0.15 && s[i] < 0.85 { mid += 1 }
                if i > 0 {
                    if (s[i] - 0.5).signum() != (s[i - 1] - 0.5).signum() { cross += 1 }
                    if (s[i] - s[i - 1]).abs() > 0.5 { cliffs += 1 }
                }
            }
        }
        (cross, mid, cliffs)
    };
    let (sc, sm, sk) = edges(&line_smooth);
    let (cc, cm, ck) = edges(&line_cells);
    assert!(cc >= 4 && ck > 0 && (cm as f32) < 0.5 * cc as f32, "the cells' shadow jumps at its edges ({cc} crossings, {cm} between, {ck} cliffs)");
    assert!(sc >= 4, "the rows cross smooth shadow edges ({sc})");
    assert_eq!(sk, 0, "the smooth shadow has {sk} cliffs (a step over a half in an eighth of a voxel)");
    assert!(sm as f32 >= 1.5 * sc as f32, "the smooth shadow's edges are soft: {sm} samples between 0.15 and 0.85 over {sc} crossings");
}

// --- whole frames -------------------------------------------------------------------------------

fn rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { width: W, height: H, depth: D, raster_w: W * 4, raster_h: 320, wrap_z: true, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// Bedrock and soil everywhere: the floor's top at y 2.
fn floor() -> Scene {
    let n = (W * H * D) as usize;
    let mut s = Scene { cells: vec![VoxelTexel::default(); n], sky: vec![255; n] };
    for z in 0..D {
        for x in 0..W {
            for (y, m) in [(0, 1u8), (1, 3)] {
                let i = VoxelStaging::index(W, H, x, y, z);
                s.cells[i] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
                s.sky[i] = 0;
            }
        }
    }
    s
}

/// What the weather hands the passes: `cover` at noon, or at night.
fn weather(p: &VoxelParams, cover: f32, night: bool) -> Look {
    let w = if night {
        Weather { cloud_cover: cover, day_phase: 0.0, daylight: 0.0, sun_elevation: -0.7, ..Weather::CLEAR_NOON }
    } else {
        Weather { cloud_cover: cover, ..Weather::CLEAR_NOON }
    };
    crate::weather::look(&WeatherEase::default().advance(&w, 0.0, p.width, 0.0), p)
}

/// Volumes sized for the small map: the slab y 24 to 72, features 32, 8-voxel cells.
fn volumes(look: CloudLook) -> Clouds {
    Clouds { look, base: 8.0, thickness: 48.0, size: 32.0, cell: 8.0, shadow: 0.8, view: CloudView::Solid, far: false, ..Clouds::SKY }
}

/// The picture of the weather `look` with `clouds`, from `cam`.
fn draw(rig: &mut Rig, core: &mut RenderCore, cam: &CoreCamera, look: Look, clouds: Clouds, horizon: Horizon) -> Vec<u8> {
    rig.r.force_look_for_test(look);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
    let core_look = CoreLook { primary: Primary::Ray, aa: Antialias::None, life: false, water: false, clouds, horizon, ..CoreLook::default() };
    core.render(&rig.gpu, &rig.r, &cam.view(SIZE), core_look, SIZE).expect("core frame").0
}

fn sky_core(rig: &Rig) -> RenderCore {
    let mut core = RenderCore::new(&rig.gpu, &rig.r).expect("render core");
    core.set_sky(SkyLook { weather: false, bloom: false, ..SkyLook::default() });
    core
}

/// Pixels whose colour differs by more than one 8-bit step in any channel.
fn differ(a: &[u8], b: &[u8]) -> usize {
    a.chunks_exact(4).zip(b.chunks_exact(4)).filter(|(x, y)| (0..3).any(|c| x[c].abs_diff(y[c]) > 1)).count()
}

fn luma(p: &[u8]) -> f32 {
    0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2])
}

/// Above the slab (eye about y 123) looking down through it, at `focus`.
fn above(focus: [f32; 3]) -> CoreCamera {
    CoreCamera::perspective(focus, 20.0, 60.0, 35.0, 140.0)
}

/// Under the slab looking down at the floor: the clouds can only shade it.
fn under() -> CoreCamera {
    CoreCamera::perspective([30.0, 2.0, 22.0], 20.0, 30.0, 35.0, 30.0)
}

/// On the floor tilted up: sky and clouds above, the land below the horizon.
fn ground_up() -> CoreCamera {
    CoreCamera { pitch_deg: -10.0, ..CoreCamera::perspective([30.0, 6.0, 22.0], 20.0, 10.0, 35.0, 10.0) }
}

/// The land ends in haze a map width out, as in the clouds' own reach test.
fn haze() -> Horizon {
    Horizon { end: LandEnd::Haze, distance_vox: W.max(D) as f32, band_vox: 0.25 * W.max(D) as f32, ..Horizon::TODAY }
}

/// Requirement 3 through the whole frame: over the corner where both wraps meet, the camera
/// moved by a lap in x, in z and in both draws the same clouds and shadows; a drift of a lap
/// draws the same shaded floor, and a drift of 13 voxels moves the shadows.
#[test]
fn a_lap_of_camera_or_drift_draws_the_same_clouds_and_shadows() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let noon = weather(&p, 0.6, false);
    for (look, from) in [(CloudLook::Blocky, ShadowFrom::Cells), (CloudLook::Soft, ShadowFrom::Smooth), (CloudLook::Decks, ShadowFrom::Cells)] {
        let clouds = Clouds { shadow_from: from, ..volumes(look) };
        let corner = [0.0, 2.0, 0.0];
        let base = draw(&mut rig, &mut core, &above(corner), noon, clouds, Horizon::TODAY);
        let none = draw(&mut rig, &mut core, &above(corner), noon, Clouds::SKY, Horizon::TODAY);
        let n = base.len() / 4;
        assert!(differ(&base, &none) * 10 > n, "{look:?}: the clouds show over the corner");
        for (dx, dz) in [(W as f32, 0.0), (0.0, -(D as f32)), (W as f32, D as f32)] {
            let rolled = draw(&mut rig, &mut core, &above([dx, 2.0, dz]), noon, clouds, Horizon::TODAY);
            let off = differ(&base, &rolled);
            assert!(off * 100 <= n, "{look:?}: moved a lap ({dx}, {dz}) the picture differs in {off} of {n} pixels");
        }
        let drifted = |d: f32| Look { drift: noon.drift + d, ..noon };
        let shaded = draw(&mut rig, &mut core, &under(), noon, clouds, Horizon::TODAY);
        let lap = draw(&mut rig, &mut core, &under(), drifted(W as f32), clouds, Horizon::TODAY);
        let off = differ(&shaded, &lap);
        assert!(off * 100 <= n, "{look:?}: a drift of a lap changed {off} of {n} pixels of the shaded floor");
        let moved = draw(&mut rig, &mut core, &under(), drifted(13.0), clouds, Horizon::TODAY);
        assert!(differ(&shaded, &moved) * 20 > n, "{look:?}: a drift of 13 voxels left the shadows where they were");
    }
    rig.no_errors();
}

/// Requirement 4 at night: seen from the ground against the night sky, no cloud pixel is
/// brighter than the same pixel with no cloud drawn (the sky behind it), while the clouds do
/// show (as darker shapes); and the floor under them is not shaded at all.
#[test]
fn at_night_clouds_never_glow_and_cast_no_shadow() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let night = weather(&p, 0.6, true);
    for look in [CloudLook::Soft, CloudLook::Blocky, CloudLook::Decks] {
        let clouds = Clouds { far: true, shadow: 0.0, ..volumes(look) };
        let sky = draw(&mut rig, &mut core, &ground_up(), night, Clouds { view: CloudView::Off, ..clouds }, Horizon::TODAY);
        let got = draw(&mut rig, &mut core, &ground_up(), night, clouds, Horizon::TODAY);
        let brighter: Vec<(usize, f32)> = sky.chunks_exact(4).zip(got.chunks_exact(4)).enumerate()
            .map(|(i, (s, g))| (i, luma(g) - luma(s))).filter(|&(_, d)| d > 1.5).collect();
        let darker = sky.chunks_exact(4).zip(got.chunks_exact(4)).filter(|(s, g)| luma(g) < luma(s) - 1.5).count();
        assert!(darker > 200, "{look:?}: the night clouds show ({darker} pixels darker than the sky)");
        assert!(brighter.is_empty(), "{look:?}: {} cloud pixels brighter than the night sky behind them (first {:?}, most {:?})",
            brighter.len(), brighter.first(), brighter.iter().map(|b| b.1).fold(0.0f32, f32::max));
        let lit = draw(&mut rig, &mut core, &under(), night, Clouds { shadow: 0.0, ..volumes(look) }, Horizon::TODAY);
        for from in [ShadowFrom::Smooth, ShadowFrom::Cells] {
            let shaded = draw(&mut rig, &mut core, &under(), night, Clouds { shadow: 1.0, shadow_from: from, ..volumes(look) }, Horizon::TODAY);
            assert_eq!(differ(&lit, &shaded), 0, "{look:?} {from:?}: a night shadow");
        }
    }
    rig.no_errors();
}

/// Requirement 7: from the ground tilted up under an overcast sky, rays whose way into the
/// slab is well past the land carry cloud; the cloud thins out toward `clouds_reach` and is
/// all but gone just short of it (a cut-off would leave those rays about as cloudy as the near
/// ones: a dense look's few voxels of path cover them), with no cliff on the way (no twentieth
/// of the reach loses over half the most cloud seen: a fade, not an earlier cut). How fast it
/// thins is the look's own (a low ray crosses only a cloud's thin underside before the fade).
#[test]
fn from_the_ground_clouds_fade_out_toward_their_reach() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let overcast = weather(&p, 0.95, false);
    let cam = ground_up();
    let reach = 5.0;
    let r = reach * W.max(D) as f32;
    let view = cam.view(SIZE);
    // Each pixel's ground distance to where its ray reaches the slab's floor (y 24).
    let bin = |lo: f32, hi: f32| -> Vec<usize> {
        (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y))).filter(|&(x, y)| {
            let (o, d) = view.rays.at([x as f32 + 0.5, y as f32 + 0.5]);
            if d[1] <= 0.0 {
                return false;
            }
            let g = (SLAB.0 - o[1]) / d[1] * d[0].hypot(d[2]);
            g > lo * r && g < hi * r
        }).map(|(x, y)| (y * SIZE.0 + x) as usize).collect()
    };
    let (near, far) = (bin(0.3, 0.45), bin(0.9, 0.98));
    assert!(near.len() > 100 && far.len() > 50, "bins {} {}", near.len(), far.len());
    let bins: Vec<Vec<usize>> = (5..20).map(|k| bin(k as f32 * 0.05, k as f32 * 0.05 + 0.05)).collect();
    assert!(bins.iter().all(|b| b.len() > 30));
    for look in [CloudLook::Soft, CloudLook::Blocky] {
        let clouds = Clouds { reach, shadow: 0.0, ..volumes(look) };
        let clear = draw(&mut rig, &mut core, &cam, overcast, Clouds { view: CloudView::Off, ..clouds }, haze());
        let cloudy = draw(&mut rig, &mut core, &cam, overcast, clouds, haze());
        let change = |px: &[usize]| px.iter().map(|&i| (0..3).map(|c| clear[4 * i + c].abs_diff(cloudy[4 * i + c])).max().unwrap() as f32).sum::<f32>() / px.len() as f32;
        let (n, f) = (change(&near), change(&far));
        // The change by twentieths of the reach, from the land out: how it falls off.
        let profile: Vec<f32> = bins.iter().map(|b| change(b)).collect();
        let peak = profile.iter().copied().fold(0.0f32, f32::max);
        let cliff = profile.windows(2).map(|w| w[0] - w[1]).fold(0.0f32, f32::max);
        assert!(n > 8.0, "{look:?}: past the land the overcast shows ({n})");
        assert!(f < 0.35 * n, "{look:?}: just short of the reach the clouds still change the sky by {f} (near {n}): a cut, not a fade");
        assert!(cliff <= 0.5 * peak, "{look:?}: the clouds drop by {cliff} (of {peak}) within a twentieth of the reach: {profile:?}");
    }
    rig.no_errors();
}

/// Requirement 5: the shadow source changes only the shadows. From the ground tilted up, every
/// pixel whose ray rises (sky and cloud, no ground to shade) is the same with shadows from the
/// smooth shapes or from the cells, for each cell look; and from under the slab the source
/// does change the shaded floor (the setting is live).
#[test]
fn the_shadow_source_leaves_the_cloud_bodies_alone() {
    let Some(mut rig) = rig() else { return };
    rig.load(&floor());
    let mut core = sky_core(&rig);
    let p = rig.r.params();
    let noon = weather(&p, 0.6, false);
    let cam = ground_up();
    let view = cam.view(SIZE);
    let rising: Vec<usize> = (0..SIZE.1).flat_map(|y| (0..SIZE.0).map(move |x| (x, y)))
        .filter(|&(x, y)| view.rays.at([x as f32 + 0.5, y as f32 + 0.5]).1[1] > 0.0)
        .map(|(x, y)| (y * SIZE.0 + x) as usize).collect();
    assert!(rising.len() > 1000);
    for look in [CloudLook::Blocky, CloudLook::Decks] {
        let with = |from| Clouds { shadow_from: from, reach: 5.0, ..volumes(look) };
        let smooth = draw(&mut rig, &mut core, &cam, noon, with(ShadowFrom::Smooth), haze());
        let cells = draw(&mut rig, &mut core, &cam, noon, with(ShadowFrom::Cells), haze());
        let none = draw(&mut rig, &mut core, &cam, noon, Clouds { view: CloudView::Off, ..with(ShadowFrom::Smooth) }, haze());
        let off = rising.iter().filter(|&&i| (0..3).any(|c| smooth[4 * i + c] != cells[4 * i + c])).count();
        assert_eq!(off, 0, "{look:?}: {off} rising pixels change with the shadow source");
        let shown = rising.iter().filter(|&&i| (0..3).any(|c| smooth[4 * i + c].abs_diff(none[4 * i + c]) > 1)).count();
        assert!(shown * 10 > rising.len(), "{look:?}: the clouds show in the sky ({shown} pixels)");
        let a = draw(&mut rig, &mut core, &under(), noon, with(ShadowFrom::Smooth), Horizon::TODAY);
        let b = draw(&mut rig, &mut core, &under(), noon, with(ShadowFrom::Cells), Horizon::TODAY);
        assert!(differ(&a, &b) > 0, "{look:?}: the shadow source changes nothing on the floor");
    }
    rig.no_errors();
}
