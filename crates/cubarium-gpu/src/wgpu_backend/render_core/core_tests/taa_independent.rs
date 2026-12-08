//! TAA-TESTS (2026-12-01): an independent pass over the one-sample modes before they merge
//! behind their switches: the temporal resolve (TAA-2), its render scale (TAA-UP) and the
//! image filters (IMAGE-AA).
//!
//! Expectations come from the packages' briefs (one scene draw; a pick answers for a point
//! within half a scene sample of the pointer; a still camera converges and holds; things
//! that really change never trail or ghost; cuts start cold; off is today), from geometry
//! worked by hand, and from twin cores: a core that saw a change drawn beside one that never
//! did, through the same frames, so whatever differs is history of the change. Never from
//! recorded pictures or tuned numbers: every test draws with the explicit [`TAA`] settings and
//! uses only what each setting means. GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
use crate::voxel::FrameClock;
use crate::wgpu_backend::render_core::image_aa::{ImageAa, SURFACE_DEPTH_STEP};
use crate::wgpu_backend::render_core::{Primary, temporal::Settings};

/// The settings every test draws with. What the expectations use: one jitter cycle is
/// `period` frames; once a cycle is in, a still pixel's new sample weighs `1 / still_frames`;
/// a zoom magnifying history past `zoom_limit` is a cut.
const TAA: Settings = Settings {
    render_ratio: 1., period: 8, still_frames: 64., move_frames: 2., live_frames: 4., depth_tolerance: 0.02,
    change: 0.03, zoom_limit: 1.5, history_filter: 1., cut_distance: 16., cut_angle: 20.,
};

const N: usize = (PIC.0 * PIC.1) as usize;

fn one() -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 1 }, water: false, life: false, ..CoreLook::default() }
}

fn taa(ratio: f32) -> CoreLook {
    CoreLook { temporal: Some(Settings { render_ratio: ratio, ..TAA }), ..one() }
}

fn ready(rig: &Rig, scene: &Scene) -> RenderCore {
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    core
}

/// Luma of an encoded pixel, 0..255.
fn luma(rgba: &[u8], p: usize) -> f32 {
    0.2126 * f32::from(rgba[4 * p]) + 0.7152 * f32::from(rgba[4 * p + 1]) + 0.0722 * f32::from(rgba[4 * p + 2])
}

fn colour(rgba: &[u8], p: usize) -> [f32; 3] {
    [f32::from(rgba[4 * p]), f32::from(rgba[4 * p + 1]), f32::from(rgba[4 * p + 2])]
}

fn rms(a: &[u8], b: &[u8], only: impl Fn(usize) -> bool) -> f64 {
    let (mut sum, mut n) = (0f64, 0usize);
    for p in 0..a.len() / 4 {
        if only(p) {
            sum += (0..3).map(|c| (f64::from(a[4 * p + c]) - f64::from(b[4 * p + c])).powi(2)).sum::<f64>();
            n += 3;
        }
    }
    if n == 0 { 0.0 } else { (sum / n as f64).sqrt() }
}

/// Chessboard distance from each pixel to the nearest pixel of `set` (a large number when
/// `set` is empty): two chamfer passes, exact for this metric.
fn distance_to(set: &[bool], size: (u32, u32)) -> Vec<u32> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let far = (w + h) as u32;
    let mut d: Vec<u32> = set.iter().map(|&b| if b { 0 } else { far }).collect();
    for y in 0..h {
        for x in 0..w {
            let mut v = d[y * w + x];
            for (dx, dy) in [(-1i64, -1i64), (0, -1), (1, -1), (-1, 0)] {
                let (qx, qy) = (x as i64 + dx, y as i64 + dy);
                if qx >= 0 && qy >= 0 && (qx as usize) < w {
                    v = v.min(d[qy as usize * w + qx as usize] + 1);
                }
            }
            d[y * w + x] = v;
        }
    }
    for y in (0..h).rev() {
        for x in (0..w).rev() {
            let mut v = d[y * w + x];
            for (dx, dy) in [(1i64, 1i64), (0, 1), (-1, 1), (1, 0)] {
                let (qx, qy) = (x as i64 + dx, y as i64 + dy);
                if qx >= 0 && (qx as usize) < w && (qy as usize) < h {
                    v = v.min(d[qy as usize * w + qx as usize] + 1);
                }
            }
            d[y * w + x] = v;
        }
    }
    d
}

/// The 4-neighbours of `p` on the picture.
fn four(p: usize, size: (u32, u32)) -> impl Iterator<Item = usize> {
    let (w, h) = (size.0 as usize, size.1 as usize);
    let (x, y) = (p % w, p / w);
    [(x > 0).then(|| p - 1), (x + 1 < w).then(|| p + 1), (y > 0).then(|| p - w), (y + 1 < h).then(|| p + w)]
        .into_iter()
        .flatten()
}

fn depth(s: [u32; 4]) -> f32 {
    if face(s) == 7 { 64000.0 } else { f32::from_bits(s[2]) }
}

/// A geometric edge between two surface words: another kind or face, or a view-depth jump
/// of more than `step` of the nearer.
fn geometric_edge(a: [u32; 4], b: [u32; 4], step: f32) -> bool {
    kind(a) != kind(b) || face(a) != face(b) || (depth(a) - depth(b)).abs() > step * depth(a).min(depth(b))
}

/// Pixels on a geometric edge with a 4-neighbour (`skip`ped pixels never count).
fn edge_pixels(surface: &[[u32; 4]], size: (u32, u32), step: f32, skip: impl Fn(usize) -> bool) -> Vec<bool> {
    (0..surface.len())
        .map(|p| !skip(p) && four(p, size).any(|q| !skip(q) && geometric_edge(surface[p], surface[q], step)))
        .collect()
}

/// The cell a surface word names: (x, y, z).
fn cell_of(s: [u32; 4]) -> (u32, u32, u32) {
    (s[0] & 4095, (s[0] >> 12) & 511, s[0] >> 21)
}

/// The world's clock at frame `i` (a running world: animals, plant sway and water move with
/// it) with the look pinned to `sun` (the clock would otherwise ease the weather's own look
/// in), and a walk frame so the next core frame reads them.
fn tick(rig: &mut Rig, i: u32, sun: Option<[f32; 3]>) {
    let t = i as f32 * 0.4;
    rig.r.set_clock(FrameClock { time: t, step: t.floor(), seconds: f64::from(t) / 20.0 });
    let p = rig.r.params();
    let mut look = crate::weather::noon(&p);
    if let Some(s) = sun {
        look.sun = s;
    }
    rig.r.force_look_for_test(look);
    rig.target.draw(&rig.gpu, &mut rig.r, ()).expect("walk frame");
}

/// A float image's texels (`textureLoad`, so an image without copy usage reads too), as the
/// brick readback does: a tiny compute pass into a buffer.
fn read_float(gpu: &Gpu, view: &wgpu::TextureView, size: (u32, u32)) -> Vec<[f32; 4]> {
    const COPY: &str = "
        @group(0) @binding(0) var image: texture_2d<f32>;
        @group(0) @binding(1) var<storage, read_write> out: array<vec4<f32>>;
        @compute @workgroup_size(8, 8)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {
            let n = textureDimensions(image);
            if (any(g.xy >= n)) { return; }
            out[g.y * n.x + g.x] = textureLoad(image, g.xy, 0);
        }";
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("taa-tests float"),
        source: wgpu::ShaderSource::Wgsl(COPY.into()),
    });
    let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("taa-tests float"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bytes = u64::from(size.0 * size.1) * 16;
    let out = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("taa-tests float"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("taa-tests float read"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: Some("taa-tests float"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: out.as_entire_binding() },
        ],
    });
    let mut encoder = gpu.encoder("taa-tests float");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(size.0.div_ceil(8), size.1.div_ceil(8), 1);
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
    map_read(gpu, encoder, &read, |b| b.chunks_exact(16).map(|c| std::array::from_fn(|i| f32::from_le_bytes([c[4 * i], c[4 * i + 1], c[4 * i + 2], c[4 * i + 3]]))).collect())
}

// --- 1. a world that keeps running on a stopped camera ------------------------------------

fn one_cube_model(rig: &mut Rig) {
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
}

/// One animal: a unit cube standing on `y`, x and z within half a voxel of `(x, z)`.
fn animal_at(x: f32, y: f32, z: f32, rgb: [f32; 3]) -> FigureFrame {
    let a = FigureTile {
        first: 0, count: 1, pos: [x, y, z], axes: [[1., 0., 0.], [0., 1., 0.], [0., 0., 1.]],
        centre: [0.0, 0.5, 0.0], radius: 1.0, pose: [0.0; 4], palette: 0, bones: None,
    };
    FigureFrame {
        figures: vec![FigureInstance { id: 1, a, b: None, weight_b: 0.0, alpha: 1.0, highlight: 0.0 }],
        palette: vec![PaletteEntry { base: rgb, emit: None }],
        ..Default::default()
    }
}

/// Red against green as a share of the brightness: the body's hue against the floor's, blind
/// to the brightness steps of the floor's own texels.
fn redness(rgba: &[u8], p: usize) -> f32 {
    let c = colour(rgba, p);
    (c[0] - c[1]) / (c[0] + c[1] + c[2] + 1.0)
}

/// **A walking animal leaves no trail and keeps its body; the still terrain around it holds
/// still**, on a stopped camera while the world's clock runs (TAA-2 B: "a walking animal ...
/// must not trail or ghost"; "a stopped camera converges and then does not move").
///
/// The camera is far and steep, so the body's top is under 2 % nearer than the floor: inside
/// the depth test's slack, so nothing but the life rule can keep the body out of history.
/// Oracle: a second core drawing each frame's state with one centred sample and no history.
/// Two pixels or more from the body's silhouette (and from the still blocks' edges), the
/// resolve must show what that frame shows, in the body's hue (red against green as a share
/// of brightness, so the floor texels' own brightness steps do not count): outside, at most
/// 8 % of the body-to-floor hue contrast more than the centred frame (a trail of 1/8 of the
/// body's weight is 12.5 %); inside, the body (and its pick, kind 3). Pixels three or more from the body in two frames running change
/// by an RMS under 1 (the still-camera measure).
#[test]
fn a_walking_animal_leaves_no_trail_and_keeps_its_body_on_a_stopped_camera_while_the_world_runs() {
    let Some(mut rig) = rig_with_params(VoxelParams {
        plants: None,
        effects: crate::sunvis::Effects { shadows: false, ..params().effects },
        ..params()
    }) else { return };
    one_cube_model(&mut rig);
    let red = [0.9, 0.05, 0.05];
    rig.r.set_figures(animal_at(12.5, 2.0, 12.5, red));
    let mut scene = Scene::empty().floor();
    for (x, z, h) in [(8u32, 8u32, 3u32), (9, 8, 2), (21, 16, 4), (22, 9, 2), (17, 15, 1)] {
        for y in 2..2 + h {
            scene.solid(x, y, z, 2);
        }
    }
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let mut centred = ready(&rig, &scene);
    let view = CoreCamera::perspective([15.0, 2.0, 12.5], 0.0, 80.0, 12.0, 60.0).view(PIC);
    let on = CoreLook { life: true, ..taa(1.0) };
    let reference = CoreLook { life: true, ..one() };
    for i in 0..12 {
        tick(&mut rig, i, None);
        rig.shot(&mut core, &view, on);
    }
    let (mut trail, mut trail3, mut lost, mut late) = (0f32, 0f32, 0f32, 0f64);
    let (mut checked_out, mut checked_in) = (0usize, 0usize);
    let mut last: Option<(Vec<u8>, Vec<u32>)> = None;
    for step in 0..16u32 {
        let x = 12.5 + 0.25 * (step + 1) as f32;
        rig.r.set_figures(animal_at(x, 2.0, 12.5, red));
        tick(&mut rig, 12 + step, None);
        let a = rig.shot(&mut core, &view, on);
        let r = rig.shot(&mut centred, &view, reference);
        let body: Vec<bool> = r.surface.iter().map(|s| kind(*s) == 3).collect();
        assert!(body.iter().filter(|&&b| b).count() >= 12, "step {step}: the body shows in the centred frame");
        let to_body = distance_to(&body, PIC);
        let to_rest = distance_to(&body.iter().map(|b| !b).collect::<Vec<_>>(), PIC);
        let still_edges = distance_to(&edge_pixels(&r.surface, PIC, 0.01, |p| body[p]), PIC);
        let mean = |f: &dyn Fn(usize) -> bool| {
            let v: Vec<f32> = (0..N).filter(|&p| f(p)).map(|p| redness(&r.rgba, p)).collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        let contrast = mean(&|p| to_rest[p] >= 2) - mean(&|p| to_body[p] >= 3 && still_edges[p] >= 2);
        assert!(contrast > 0.3, "step {step}: the body is red against the floor ({contrast})");
        for p in 0..N {
            if to_body[p] >= 2 && still_edges[p] >= 2 {
                let e = (redness(&a.rgba, p) - redness(&r.rgba, p)) / contrast;
                if to_body[p] >= 3 {
                    trail3 = trail3.max(e);
                }
                if e > trail {
                    trail = e;
                    let (bx, by) = (0..N).filter(|&q| body[q]).fold((0f32, 0f32), |s, q| (s.0 + (q % PIC.0 as usize) as f32, s.1 + (q / PIC.0 as usize) as f32));
                    let nb = body.iter().filter(|&&b| b).count() as f32;
                    eprintln!("step {step}: trail {e:.3} at ({}, {}), {} px from the body (centre {:.1}, {:.1}): resolve {:?} kind {}, centred {:?} kind {}",
                        p % PIC.0 as usize, p / PIC.0 as usize, to_body[p], bx / nb, by / nb, colour(&a.rgba, p), kind(a.surface[p]),
                        colour(&r.rgba, p), kind(r.surface[p]));
                }
                checked_out += 1;
            }
            if to_rest[p] >= 2 {
                lost = lost.max((redness(&r.rgba, p) - redness(&a.rgba, p)) / contrast);
                assert_eq!(kind(a.surface[p]), 3, "step {step}: pixel {p} inside the body picks something else");
                checked_in += 1;
            }
        }
        if let Some((prev, prev_to_body)) = &last
            && step >= 8
        {
            late = late.max(rms(&a.rgba, prev, |p| to_body[p] >= 3 && prev_to_body[p] >= 3));
        }
        last = Some((a.rgba, to_body));
    }
    eprintln!("walk: trail {trail:.3} (three pixels or more from the body {trail3:.3}), lost {lost:.3} of the contrast; still terrain RMS {late:.3}; {checked_out} / {checked_in} pixels");
    assert!(checked_in >= 16 * 4, "the body's interior was checked");
    assert!(trail <= 0.08, "the walking animal trails: {trail:.3} of its contrast left behind");
    assert!(lost <= 0.08, "the walking animal's body is washed out: {lost:.3}");
    assert!(late < 1.0, "still terrain flickers while the world runs: adjacent-frame RMS {late:.3}");
    rig.no_errors();
}

/// **A block dug or placed on a stopped camera leaves no ghost after one jitter cycle** (TAA-2
/// B: a change on a still camera restarts; an edit is one of the named changes). Twin cores
/// drawn through the same frames with the world's clock running: one saw the old world for
/// K frames and then the edit (tiles updated as an edit updates them, no cut), the other only
/// ever the new world. After `period` frames both have a full cycle of the new world at every
/// pixel the edit touched; what still differs is history of the old one. The bound, 24 of
/// 255: a still pixel settled at `1 / still_frames` ripples by at most about contrast x
/// period / (2 x still_frames) around its mean (an eighth of a 255 step), while kept history
/// of the old cell after 8 frames is 88 % of it.
#[test]
fn a_block_dug_or_placed_on_a_stopped_camera_leaves_no_ghost_after_one_jitter_cycle() {
    let Some(mut rig) = rig() else { return };
    let base = sparse();
    let mut with = base.clone();
    for y in 2..7 {
        with.solid(14, y, 13, 2);
    }
    with.solid(13, 2, 14, 3);
    let tiles = [TileBox { x: 12..16, z: 12..16 }];
    let view = CoreCamera::perspective([14.0, 3.0, 13.0], 30.0, 50.0, 30.0, 30.0).view(PIC);
    let look = CoreLook { life: true, ..taa(1.0) };
    // The reference ("never") must be settled: its own first, cold sample (the centred ray,
    // 1 / period of the history after the first cycle) fades by 1 - 1 / still_frames a frame
    // after it, so one cycle after the edit it keeps (1 - 1/64)^K / 8 of the history: 0.086
    // at K 24, which at a lit face's edge against its shade (centre ray [236, 184, 147], the
    // cycle's mean [77, 80, 55] under real light) is about 30 of 255 on its own; 0.040 at 72.
    const K: u32 = 72;
    let m = TAA.period;
    let mut failures = Vec::new();
    for (before, after, what) in [(&with, &base, "dug"), (&base, &with, "placed")] {
        rig.load(before);
        let mut seen = ready(&rig, before);
        let mut old = None;
        for i in 0..K {
            tick(&mut rig, i, None);
            old = Some(rig.shot(&mut seen, &view, look));
        }
        let old = old.unwrap();
        rig.load(after);
        seen.update_tiles(&rig.gpu, &tiles).unwrap();
        seen.sync_meshes(&rig.gpu, &rig.r, &after.cells).unwrap();
        let mut never = ready(&rig, after);
        for i in 0..K {
            tick(&mut rig, i, None);
            rig.shot(&mut never, &view, look);
        }
        // From here both draw the new world through the same frames.
        let mut series = Vec::new();
        for f in 1..=8 * m {
            tick(&mut rig, K + f - 1, None);
            let a = rig.shot(&mut seen, &view, look);
            let b = rig.shot(&mut never, &view, look);
            if f.is_power_of_two() && f >= m {
                let worst: Vec<usize> = (0..N).filter(|&p| diff(&a.rgba, p, &b.rgba, p) > 24).collect();
                let max = (0..N).map(|p| diff(&a.rgba, p, &b.rgba, p)).max().unwrap();
                // How far toward the old world's picture the worst pixels still are (1: all old).
                let toward_old = worst.iter().map(|&p| {
                    let (la, lb, lo) = (luma(&a.rgba, p), luma(&b.rgba, p), luma(&old.rgba, p));
                    if (lo - lb).abs() > 1.0 { (la - lb) / (lo - lb) } else { f32::NAN }
                }).fold(f32::NAN, f32::max);
                series.push((f, worst.len(), max, toward_old));
                if f == m && !worst.is_empty() {
                    failures.push(format!("{what}: {} pixels still show the old world after one cycle ({} frames), e.g. {:?}",
                        worst.len(), m, worst.iter().take(6).map(|&p| (p % PIC.0 as usize, p / PIC.0 as usize)).collect::<Vec<_>>()));
                }
            }
        }
        eprintln!("{what}: (frames after the edit, pixels past 24, largest difference, share of the old picture left) {series:?}");
    }
    assert!(failures.is_empty(), "{failures:?}");
    rig.no_errors();
}

/// A floor and a bar along x one voxel thick, its underside six voxels over the floor: its
/// shadow is a stripe along x about `1 + k` voxels wide at z = 12 - k x (6..7), where
/// `k = sun.z / sun.y`.
fn bar_scene() -> Scene {
    let mut s = Scene::empty().floor();
    for x in 4..36 {
        s.solid(x, 8, 12, 2);
    }
    s
}

/// The sun at a fixed height (so the floor's own light never changes) and `k = z / y`.
fn sun_k(k: f32) -> [f32; 3] {
    let y = 0.6f32;
    let z = k * y;
    [(1.0 - y * y - z * z).max(0.0).sqrt(), y, z]
}

fn bar_view() -> CoreView {
    CoreCamera::orthographic([20.0, 2.0, 9.0], 0.0, 90.0, 16.0).view(PIC)
}

/// What the resolve settles to for the current state: a fresh history drawn `period + 1`
/// frames with nothing moving.
fn settled(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook) -> Shot {
    core.reset_history();
    for _ in 0..TAA.period {
        rig.shot(core, view, look);
    }
    rig.shot(core, view, look)
}

/// **A moving sun shadow leaves no ghost** on a stopped camera (TAA-2 B: "a moving sun shadow
/// must not trail or ghost"). A narrow stripe of shadow crosses the floor at 2 pixels a
/// frame (as an animal's or a swaying crown's shadow can), so each floor pixel is in shadow
/// for fewer frames than the jitter cycle. Oracle: the resolve settled on each frame's state
/// from a fresh history. Where that is flat (lit floor, or the stripe's inside), the moving
/// resolve must show it within 15 % of the lit/shadow contrast: the pixels the stripe reached
/// are in shadow (not late), the pixels it left are lit again (no ghost).
#[test]
fn a_narrow_shadow_moving_on_a_stopped_camera_leaves_no_ghost() {
    let Some(mut rig) = rig() else { return };
    let scene = bar_scene();
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let mut reference = ready(&rig, &scene);
    let view = bar_view();
    let look = CoreLook { life: true, ..taa(1.0) };
    let k0 = 1.25f32;
    for i in 0..16 {
        tick(&mut rig, i, Some(sun_k(k0)));
        rig.shot(&mut core, &view, look);
    }
    // 2 px a frame: the stripe at 4 px a voxel moves 6.5 dk voxels.
    let dk = 0.5 / 6.5;
    let mut worst = (0f32, 0usize, 0u32);
    let mut checked = 0;
    for step in 1..=11u32 {
        let k = k0 - dk * step as f32;
        tick(&mut rig, 16 + step, Some(sun_k(k)));
        let a = rig.shot(&mut core, &view, look);
        if step < 5 {
            continue;
        }
        let r = settled(&rig, &mut reference, &view, look);
        let floor: Vec<bool> = r.surface.iter().map(|s| kind(*s) == 1 && cell_of(*s).1 == 1).collect();
        let flat: Vec<bool> = (0..N).map(|p| {
            let (x, y) = (p % PIC.0 as usize, p / PIC.0 as usize);
            let mut lo = f32::MAX;
            let mut hi = f32::MIN;
            for dy in -1i64..=1 {
                for dx in -1i64..=1 {
                    let (qx, qy) = (x as i64 + dx, y as i64 + dy);
                    if qx >= 0 && qy >= 0 && qx < PIC.0 as i64 && qy < PIC.1 as i64 {
                        let l = luma(&r.rgba, qy as usize * PIC.0 as usize + qx as usize);
                        lo = lo.min(l);
                        hi = hi.max(l);
                    }
                }
            }
            floor[p] && hi - lo <= 4.0
        }).collect();
        let levels: Vec<f32> = (0..N).filter(|&p| flat[p]).map(|p| luma(&r.rgba, p)).collect();
        let lit = levels.iter().copied().fold(f32::MIN, f32::max);
        let dark = levels.iter().copied().fold(f32::MAX, f32::min);
        let contrast = lit - dark;
        assert!(contrast > 30.0, "step {step}: the stripe is a shadow on the floor (lit {lit}, shadow {dark})");
        let mut over = Vec::new();
        for p in 0..N {
            if flat[p] {
                checked += 1;
                let off = (luma(&a.rgba, p) - luma(&r.rgba, p)).abs() / contrast;
                if off > 0.15 {
                    over.push((p % PIC.0 as usize, p / PIC.0 as usize, luma(&a.rgba, p) as i32, luma(&r.rgba, p) as i32));
                }
                if off > worst.0 {
                    worst = (off, p, step);
                }
            }
        }
        let lighter = over.iter().filter(|o| o.2 > o.3).count();
        let rows: std::collections::BTreeSet<usize> = over.iter().map(|o| o.1).collect();
        eprintln!("step {step}: lit {lit:.0}, shadow {dark:.0}; {} flat pixels past 0.15 ({lighter} lighter than settled: the shadow late; the rest darker: left behind), rows {rows:?}, e.g. (x, y, resolve luma, settled luma) {:?}",
            over.len(), over.iter().step_by(97).take(8).collect::<Vec<_>>());
    }
    eprintln!("moving stripe: worst {:.3} of the contrast at pixel {} (step {}), {checked} flat pixels", worst.0, worst.1, worst.2);
    assert!(worst.0 <= 0.15, "a moving shadow ghosts: {:.3} of the lit/shadow contrast at pixel ({}, {}) on sweep step {}",
        worst.0, worst.1 % PIC.0 as usize, worst.1 / PIC.0 as usize, worst.2);
    rig.no_errors();
}

/// Where a column's luma profile crosses `mid`, sub-pixel (image rows, pixel centres at
/// whole numbers).
fn crossings(profile: &[f32], mid: f32) -> Vec<f32> {
    let mut out = Vec::new();
    for i in 1..profile.len() {
        let (a, b) = (profile[i - 1] - mid, profile[i] - mid);
        if (a < 0.0) != (b < 0.0) {
            out.push(i as f32 - 1.0 + a / (a - b));
        }
    }
    out
}

/// **A slow sun shadow on a stopped camera: how many frames it lags** (the builders flagged a
/// change inside the per-pixel luma envelope). The stripe's edges creep at 1/48 pixel a frame,
/// so a pixel's samples change without leaving its envelope. Measured: the edges' positions
/// in the resolve against the resolve settled on the same state, over three columns, as a lag
/// in frames. The requirement gives no number; what holds is that history follows (a lag
/// within twice the still history's length) and that once the sun stops it converges to the
/// settled picture (nothing stuck).
#[test]
fn a_slow_sun_shadow_on_a_stopped_camera_follows_and_settles() {
    let Some(mut rig) = rig() else { return };
    let scene = bar_scene();
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let mut reference = ready(&rig, &scene);
    let view = bar_view();
    let look = CoreLook { life: true, ..taa(1.0) };
    let k0 = 0.9f32;
    let dk = 0.0008f32;
    // At 4 px a voxel the edges move 6..7 dk voxels a frame.
    let speed = 4.0 * 6.5 * dk;
    for i in 0..16 {
        tick(&mut rig, i, Some(sun_k(k0)));
        rig.shot(&mut core, &view, look);
    }
    let frames = 240u32;
    let mut a = None;
    for step in 1..=frames {
        tick(&mut rig, 16 + step, Some(sun_k(k0 - dk * step as f32)));
        a = Some(rig.shot(&mut core, &view, look));
    }
    let a = a.unwrap();
    let r = settled(&rig, &mut reference, &view, look);
    let column = |rgba: &[u8], x: usize| (0..PIC.1 as usize).map(|y| luma(rgba, y * PIC.0 as usize + x)).collect::<Vec<f32>>();
    let mut lags = Vec::new();
    let w = PIC.0 as usize;
    for x in [24usize, 48, 72] {
        let (pa, pr) = (column(&a.rgba, x), column(&r.rgba, x));
        // Only the floor's rows (the bar's own top is another material).
        let floor_row = |y: usize| { let s = r.surface[y * w + x]; kind(s) == 1 && cell_of(s).1 == 1 };
        let rows: Vec<usize> = (0..PIC.1 as usize).filter(|&y| floor_row(y)).collect();
        let lit = rows.iter().map(|&y| pr[y]).fold(f32::MIN, f32::max);
        let floor_dark = rows.iter().map(|&y| pr[y]).fold(f32::MAX, f32::min);
        let mid = 0.5 * (lit + floor_dark);
        let on_floor = |c: &f32| floor_row(c.floor() as usize) && floor_row(c.floor() as usize + 1);
        let ca: Vec<f32> = crossings(&pa, mid).into_iter().filter(on_floor).collect();
        let cr: Vec<f32> = crossings(&pr, mid).into_iter().filter(on_floor).collect();
        for e in &cr {
            if let Some(n) = ca.iter().copied().min_by(|p, q| (p - e).abs().total_cmp(&(q - e).abs())) {
                lags.push((n - e).abs() / speed);
            }
        }
    }
    assert!(!lags.is_empty(), "the stripe's edges were found");
    let worst = lags.iter().copied().fold(0f32, f32::max);
    let mean = lags.iter().sum::<f32>() / lags.len() as f32;
    eprintln!("slow shadow: edge lag mean {mean:.1} frames, worst {worst:.1} (edges {speed:.4} px a frame, {} edges)", lags.len());
    assert!(worst <= 2.0 * TAA.still_frames, "a slow shadow lags {worst:.0} frames, past twice the still history");
    // The sun stops: the picture settles to the settled one (nothing kept for ever).
    let k_end = k0 - dk * frames as f32;
    let mut held = None;
    for i in 0..(4.0 * TAA.still_frames) as u32 {
        tick(&mut rig, 16 + frames + 1 + i, Some(sun_k(k_end)));
        held = Some(rig.shot(&mut core, &view, look));
    }
    let held = held.unwrap();
    let left = (0..N).map(|p| (luma(&held.rgba, p) - luma(&r.rgba, p)).abs()).fold(0f32, f32::max);
    eprintln!("slow shadow: {} frames after the sun stopped, largest luma difference to settled {left:.1}", 4.0 * TAA.still_frames);
    assert!(left <= 8.0, "a stopped shadow never settles: luma {left:.1} from the settled picture");
    rig.no_errors();
}

// --- 2. the wrap seam on the device --------------------------------------------------------

fn torus_rig() -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let p = VoxelParams { wrap_z: true, ..params() };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// **A pan across the world's wrap carries history as if the camera never wrapped** (TAA-2 D).
/// Two cores pan the same way across the seam (the ring's x, and on a torus x and z at
/// once): one with the camera's focus left unwrapped, the other wrapped back a lap the moment
/// it crosses, as the app's camera is. The same world is in view, so each frame must restart
/// about as few pixels and show the same picture. A wrap read as a jump of a whole lap (40 or
/// 24 voxels, past the cut distance) would restart every pixel.
#[test]
fn a_pan_across_the_wrap_seam_keeps_history_as_if_the_camera_never_wrapped() {
    for torus in [false, true] {
        let Some(mut rig) = (if torus { torus_rig() } else { rig() }) else { return };
        let scene = sparse();
        rig.load(&scene);
        let mut plain = ready(&rig, &scene);
        let mut wrapped = ready(&rig, &scene);
        plain.set_counting(&rig.gpu, true);
        wrapped.set_counting(&rig.gpu, true);
        let start = CoreCamera::perspective([38.2, 3.0, if torus { 22.2 } else { 12.0 }], 30.0, 40.0, 40.0, 24.0);
        let mut crossed = 0;
        for i in 0..16 {
            let mut cam = start;
            cam.focus[0] += 0.25 * i as f32;
            if torus {
                cam.focus[2] += 0.25 * i as f32;
            }
            let mut lapped = cam;
            let shift = lapped.wrap(W) + if torus { lapped.wrap_depth(D) } else { 0.0 };
            crossed += usize::from(shift != 0.0);
            let a = plain.render(&rig.gpu, &rig.r, &cam.view(PIC), taa(1.0), PIC).unwrap().0;
            // Lane 1: history fact taps (none on a frame that starts cold).
            let ca = plain.work_counts(&rig.gpu).unwrap().temporal_reads;
            let b = wrapped.render(&rig.gpu, &rig.r, &lapped.view(PIC), taa(1.0), PIC).unwrap().0;
            let cb = wrapped.work_counts(&rig.gpu).unwrap().temporal_reads;
            if i == 0 {
                continue;
            }
            let apart = (0..N).filter(|&p| diff(&a, p, &b, p) > 16).count();
            assert!(ca[1] > 0 && f64::from(cb[1]) >= 0.95 * f64::from(ca[1]) && cb[5] <= ca[5] + (N / 50) as u32,
                "torus {torus}, frame {i}: the wrapped pan read {} history taps and restarted {}, the unwrapped {} and {}", cb[1], cb[5], ca[1], ca[5]);
            assert!(apart <= N / 100, "torus {torus}, frame {i}: {apart} pixels differ from the unwrapped pan");
        }
        assert!(crossed > 0 && crossed < 15, "torus {torus}: the pan crosses the seam ({crossed} frames wrapped)");
        rig.no_errors();
    }
}

// --- 3. thin disocclusions -----------------------------------------------------------------

/// **A thin near pillar crossing far ground leaves none of its colour on the ground it
/// uncovers, and does not vanish** (TAA-2 C: reproject by depth, reject on disocclusion). The
/// camera slides sideways; the pillar (one voxel, near) moves about 7.6 pixels a frame against
/// the far floor's 2 to 4. Oracle: each frame's centred one-sample frame, and the hue axis
/// from floor to pillar measured in it. Uncovered floor pixels (pillar in the last frame,
/// open floor now, two pixels clear of the pillar) take at most 15 % of the way to the
/// pillar's hue more than the centred frame has (history kept at the moving weight, 1/2,
/// would be half the way); the pillar's own inside (two pixels clear of its outline and of
/// its own creases) at most 15 % toward the floor's. The sun's shadows and the ambient
/// occlusion are off: they put colour edges inside the floor where a centred sample and a
/// jittered one may rightly differ.
#[test]
fn a_thin_near_pillar_crossing_far_ground_leaves_no_colour_and_does_not_vanish() {
    let Some(mut rig) = rig_with_params(VoxelParams {
        effects: crate::sunvis::Effects { shadows: false, ao: false, ..params().effects },
        ..params()
    }) else { return };
    let mut scene = Scene::empty().floor();
    for y in 2..14 {
        scene.solid(20, y, 12, 2);
    }
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let mut centred = ready(&rig, &scene);
    // Looking along the ring (+x, the floor runs on far behind the pillar), sliding along z
    // a voxel a frame past the pillar 16 voxels off: about 7.6 px a frame for the pillar
    // (7.6 px wide), 2 to 4 for the floor behind it.
    let cam = |i: u32| CoreCamera::perspective([20.0, 5.0, 6.0 + 1.0 * i as f32], 90.0, 25.0, 30.0, 16.0);
    let pillar = |s: [u32; 4]| kind(s) == 1 && cell_of(s).0 == 20 && cell_of(s).2 == 12 && cell_of(s).1 >= 2;
    let floor = |s: [u32; 4]| kind(s) == 1 && cell_of(s).1 == 1;
    for _ in 0..10 {
        rig.shot(&mut core, &cam(0).view(PIC), taa(1.0));
    }
    let mut prev_pillar: Option<Vec<bool>> = None;
    let (mut uncovered, mut inside) = (0usize, 0usize);
    let (mut smear, mut lost) = (0f32, 0f32);
    for i in 1..14 {
        let view = cam(i).view(PIC);
        let a = rig.shot(&mut core, &view, taa(1.0));
        let r = rig.shot(&mut centred, &view, one());
        let is_pillar: Vec<bool> = r.surface.iter().map(|s| pillar(*s)).collect();
        let to_pillar = distance_to(&is_pillar, PIC);
        // Two pixels clear of the outline and of any crease between the pillar's faces.
        let solid_face = |p: usize| {
            let (x, y) = ((p % PIC.0 as usize) as i64, (p / PIC.0 as usize) as i64);
            is_pillar[p] && (-2i64..=2).all(|dy| (-2i64..=2).all(|dx| {
                let (qx, qy) = (x + dx, y + dy);
                qx >= 0 && qy >= 0 && qx < PIC.0 as i64 && qy < PIC.1 as i64 && {
                    let q = qy as usize * PIC.0 as usize + qx as usize;
                    is_pillar[q] && face(r.surface[q]) == face(r.surface[p])
                }
            }))
        };
        // Hue, not brightness: the pillar's faces and the floor carry texel-sized rims, bevels
        // and grain that a jittered sample and a centred one may meet differently; the
        // pillar's rock and the floor's soil differ in red against green.
        let chroma = |rgba: &[u8], p: usize| {
            let c = colour(rgba, p);
            (c[0] - c[1]) / (c[0] + c[1] + c[2] + 1.0)
        };
        let mean = |f: &dyn Fn(usize) -> bool| {
            let v: Vec<f32> = (0..N).filter(|&p| f(p)).map(|p| chroma(&r.rgba, p)).collect();
            v.iter().sum::<f32>() / v.len().max(1) as f32
        };
        let pc = mean(&|p| solid_face(p));
        let fc = mean(&|p| floor(r.surface[p]) && to_pillar[p] >= 3);
        assert!(pc - fc > 0.05, "frame {i}: the pillar's hue stands out from the floor's ({pc} vs {fc})");
        let t = |rgba: &[u8], p: usize| (chroma(rgba, p) - fc) / (pc - fc);
        // Floor with floor all round (not at the horizon, where a jittered sample may be sky).
        let open_floor = |p: usize| {
            let (x, y) = ((p % PIC.0 as usize) as i64, (p / PIC.0 as usize) as i64);
            (-1i64..=1).all(|dy| (-1i64..=1).all(|dx| {
                let (qx, qy) = (x + dx, y + dy);
                qx >= 0 && qy >= 0 && qx < PIC.0 as i64 && qy < PIC.1 as i64
                    && floor(r.surface[qy as usize * PIC.0 as usize + qx as usize])
            }))
        };
        if let Some(prev) = &prev_pillar {
            for p in 0..N {
                if prev[p] && open_floor(p) && to_pillar[p] >= 2 {
                    uncovered += 1;
                    let e = t(&a.rgba, p) - t(&r.rgba, p);
                    if e > smear {
                        smear = e;
                        eprintln!("frame {i}: uncovered ({}, {}) resolve {:?} kind {} centred {:?}",
                            p % PIC.0 as usize, p / PIC.0 as usize, colour(&a.rgba, p), kind(a.surface[p]), colour(&r.rgba, p));
                    }
                }
            }
        }
        for p in (0..N).filter(|&p| solid_face(p)) {
            inside += 1;
            let e = t(&r.rgba, p) - t(&a.rgba, p);
            if e > lost {
                lost = e;
                eprintln!("frame {i}: pillar ({}, {}) resolve {:?} centred {:?}", p % PIC.0 as usize, p / PIC.0 as usize,
                    colour(&a.rgba, p), colour(&r.rgba, p));
            }
        }
        prev_pillar = Some(is_pillar);
    }
    eprintln!("thin pillar: {uncovered} uncovered floor pixels, smear {smear:.3}; {inside} pillar pixels, lost {lost:.3}");
    assert!(uncovered >= 20, "the fixture uncovers floor ({uncovered} pixels)");
    assert!(inside >= 30, "the pillar's inside was checked ({inside} pixels)");
    assert!(smear <= 0.15, "uncovered ground keeps the pillar's colour: {smear:.3} of the way");
    assert!(lost <= 0.15, "the thin pillar washes out while moving: {lost:.3} of the way to the floor");
    rig.no_errors();
}

// --- 4. picks --------------------------------------------------------------------------------

/// **A pick answers for a surface within half a scene sample of the pointer**, at render scale
/// 1, 1.5 and 2, every pixel, while the camera moves (TAA-2 A: within half a pixel at native
/// size; TAA-UP 5: picks answer from the low-size jittered frame). The bound taken: the
/// nearest jittered scene sample to an output pixel's centre is at most half a scene sample
/// (ratio / 2 output pixels) away on either axis, which is the scheme's own statement; on the
/// outermost row and column the nearest sample can fall off the scene grid and the clamp
/// takes the next, ratio - 1/2 pixels away (the builder's stated border bound). Geometry: a
/// floor of unit cells straight down, orthographic; each pick names a floor cell, and the
/// pixel centre's ground point must be within the bound of that cell's top square.
/// `read_surface_at` answers as the whole readback does.
#[test]
fn a_pick_answers_within_half_a_scene_sample_at_every_render_scale_while_the_camera_moves() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    for ratio in [1.0f32, 1.5, 2.0] {
        core.reset_history();
        let look = taa(ratio);
        let mut worst = [0f32; 2];
        for f in 0..10u32 {
            let view = CoreCamera::orthographic([18.0 + 0.37 * f as f32, 2.0, 12.0 + 0.23 * f as f32], 0.0, 90.0, 10.0).view(PIC);
            core.render(&rig.gpu, &rig.r, &view, look, PIC).unwrap();
            let scene_size = core.surface_texture().map(|t| (t.width(), t.height())).unwrap();
            let r = [PIC.0 as f32 / scene_size.0 as f32, PIC.1 as f32 / scene_size.1 as f32];
            let words = core.read_surface(&rig.gpu).unwrap();
            assert_eq!(words.len(), N, "ratio {ratio}: one word an output pixel");
            let (ox, oy) = (view.rays.origin_x, view.rays.origin_y);
            let n2 = |v: [f32; 3]| v[0] * v[0] + v[1] * v[1] + v[2] * v[2];
            for p in 0..N {
                let (x, y) = (p % PIC.0 as usize, p / PIC.0 as usize);
                let s = words[p];
                assert_eq!(kind(s), 1, "ratio {ratio}, frame {f}, ({x}, {y}): a floor pick");
                let (cx, cy, cz) = cell_of(s);
                assert_eq!(cy, 1, "ratio {ratio}, frame {f}, ({x}, {y}): the floor's top cell");
                let (o, d) = view.rays.at([x as f32 + 0.5, y as f32 + 0.5]);
                let t = (2.0 - o[1]) / d[1];
                let g = [o[0] + d[0] * t, o[2] + d[2] * t];
                // The ground point may be a lap away from the cell the word names.
                let lap = ((g[0] - cx as f32 - 0.5) / W as f32).round() * W as f32;
                let near = [(g[0] - lap).clamp(cx as f32, cx as f32 + 1.0) + lap, g[1].clamp(cz as f32, cz as f32 + 1.0)];
                let off = [near[0] - g[0], 0.0, near[1] - g[1]];
                let along = [
                    (off[0] * ox[0] + off[2] * ox[2]).abs() / n2(ox),
                    (off[0] * oy[0] + off[2] * oy[2]).abs() / n2(oy),
                ];
                for k in 0..2 {
                    let (i, last) = if k == 0 { (x, PIC.0 as usize - 1) } else { (y, PIC.1 as usize - 1) };
                    let bound = if i == 0 || i == last { (r[k] - 0.5).max(0.5) } else { 0.5 * r[k] };
                    worst[k] = worst[k].max(along[k] - bound);
                    assert!(along[k] <= bound + 2e-3,
                        "ratio {ratio}, frame {f}, ({x}, {y}): the pick names cell ({cx}, {cz}), {:.3} px away on axis {k} (bound {bound:.3})",
                        along[k]);
                }
            }
            for p in [0usize, 1, PIC.0 as usize - 1, N / 2 + 7, N - PIC.0 as usize, N - 1] {
                let at = core.read_surface_at(&rig.gpu, (p % PIC.0 as usize) as u32, (p / PIC.0 as usize) as u32).unwrap();
                assert_eq!(at, Some(words[p]), "ratio {ratio}, frame {f}: the one-texel pick at pixel {p}");
            }
        }
        eprintln!("ratio {ratio}: the farthest pick past its bound by {:?} px", worst);
    }
    rig.no_errors();
}

/// **A pick between a load's rebind and the next frame answers for the picture on screen**
/// (TAA-UP 5 and the brief's "a save and load with a pick in flight"). The app's presenter
/// reads a pick from the last submitted frame between frames (`free_probe`), and a load
/// rebinds the core (`replace_renderer`) before the next frame is drawn; until then the
/// last frame is what the pointer is over, so the pick must name what that frame drew. A
/// rebind that forgets the frame's jitter while its low-size surface stays would answer from
/// another sample.
#[test]
fn a_pick_after_a_rebind_answers_for_the_picture_still_on_screen() {
    let Some(mut rig) = rig() else { return };
    let scene = Scene::empty().floor();
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let view = CoreCamera::orthographic([18.0, 2.0, 12.0], 0.0, 90.0, 10.0).view(PIC);
    for ratio in [1.0f32, 1.5, 2.0] {
        core.reset_history();
        // The second frame on is jittered (the first is cold and centred).
        for _ in 0..3 {
            core.render(&rig.gpu, &rig.r, &view, taa(ratio), PIC).unwrap();
        }
        let shown = core.read_surface(&rig.gpu).unwrap();
        core.rebind(&rig.gpu, &rig.r);
        let after = core.read_surface(&rig.gpu).unwrap();
        let moved = (0..N).filter(|&p| after[p] != shown[p]).count();
        let at = core.read_surface_at(&rig.gpu, 40, 30).unwrap();
        assert!(moved == 0 && at == Some(shown[40 + 30 * PIC.0 as usize]),
            "ratio {ratio}: after a rebind {moved} picks name another sample than the picture on screen drew");
    }
    rig.no_errors();
}

// --- 5. cuts ---------------------------------------------------------------------------------

/// **A zoom past the limit is a cut: its first frame shows nothing of the old view**, and a
/// zoom under the limit keeps history (TAA-2 D, the 1.5 limit). A cold start shows each
/// pixel's own sample alone; the jitter cycle runs on through a zoom (it is no camera cut), so
/// the oracle is the frame's own jittered sample, read before the resolve: every pixel of the
/// first frame after a 2x zoom must be exactly it.
#[test]
fn a_zoom_past_the_limit_starts_cold_and_one_under_it_keeps_history() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let cam = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.);
    for (fov, cut) in [(47.0 / 2.0, true), (47.0 / 1.25, false)] {
        core.reset_history();
        for _ in 0..12 {
            core.render(&rig.gpu, &rig.r, &cam.view(PIC), taa(1.0), PIC).unwrap();
        }
        let zoomed = CoreCamera::perspective([18., 3., 10.], 21., 37., fov, 28.).view(PIC);
        core.set_counting(&rig.gpu, true);
        core.render(&rig.gpu, &rig.r, &zoomed, taa(1.0), PIC).unwrap();
        let c = core.work_counts(&rig.gpu).unwrap().temporal_reads;
        core.set_counting(&rig.gpu, false);
        // The frame's own (jittered) sample at each pixel against what the resolve wrote: a
        // pixel that started cold wrote its sample exactly; any other kept old history.
        let t = core.targets.as_ref().unwrap();
        let sample = read_float(&rig.gpu, &t.final_colour(core.drew_water).view, PIC);
        let resolved = read_float(&rig.gpu, &core.temporal.as_ref().unwrap().resolved().view, PIC);
        let surface = core.read_surface(&rig.gpu).unwrap();
        // History that is the same colour (a sky direction keeping its own sky) shows nothing
        // of the old view: only a colour away from the sample by more than half-float
        // rounding counts.
        let off = |p: usize| (0..3).map(|k| (resolved[p][k] - sample[p][k]).abs() / sample[p][k].abs().max(0.05)).fold(0f32, f32::max);
        let kept = (0..N).filter(|&p| sample[p][..3] != resolved[p][..3]).count();
        let old: Vec<(usize, usize, bool, f32)> = (0..N).filter(|&p| off(p) > 4e-3)
            .map(|p| (p % PIC.0 as usize, p / PIC.0 as usize, face(surface[p]) == 7, off(p))).collect();
        eprintln!("zoom to fov {fov}: restarts {} of {}, {kept} pixels keep history, {} of them away from their sample ({} sky)",
            c[5], c[0], old.len(), old.iter().filter(|o| o.2).count());
        if cut {
            assert!(old.is_empty(), "the first frame after a zoom cut keeps {} pixels of the old view, e.g. (x, y, sky, relative difference) {:?}",
                old.len(), &old[..old.len().min(6)]);
        } else {
            assert!((c[5] as f64) < 0.5 * c[0] as f64, "a 1.25x zoom is not a cut, yet {} of {} pixels restarted", c[5], c[0]);
        }
    }
    rig.no_errors();
}

// --- 6. switching live -----------------------------------------------------------------------

/// **Switching the resolve and its render scale live leaves nothing stale; off is today**
/// (TAA-UP 1, TAA-2 D: a changed setting starts cold; the merge's switches-off claim). Each
/// change of ratio draws what a fresh core's first frame of that ratio draws (picture and
/// picks, at the new scene size); off draws the one-sample picture a core that never ran the
/// resolve draws; on again starts cold. An image filter switched on at one size and resized
/// filters what a fresh core filters at the new size, and off again is the plain picture.
#[test]
fn switching_the_resolve_its_scale_and_the_filters_live_leaves_nothing_stale() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC);
    let first = |look: CoreLook| {
        let mut c = ready(&rig, &scene);
        let s = rig.shot(&mut c, &view, look);
        let size = c.surface_texture().map(|t| (t.width(), t.height())).unwrap();
        (s, size)
    };
    for _ in 0..10 {
        rig.shot(&mut core, &view, taa(1.0));
    }
    for ratio in [1.5f32, 2.0, 1.0, 2.0] {
        let got = rig.shot(&mut core, &view, taa(ratio));
        let size = core.surface_texture().map(|t| (t.width(), t.height())).unwrap();
        let (want, want_size) = first(taa(ratio));
        assert_eq!(size, want_size, "ratio {ratio}: the scene targets are the new size");
        assert!(got.rgba == want.rgba && got.surface == want.surface, "ratio {ratio}: the first frame after a live change is not cold");
        for _ in 0..5 {
            rig.shot(&mut core, &view, taa(ratio));
        }
    }
    let off = rig.shot(&mut core, &view, one());
    let (today, today_size) = first(one());
    assert_eq!(core.surface_texture().map(|t| (t.width(), t.height())).unwrap(), today_size);
    assert!(off.rgba == today.rgba && off.surface == today.surface, "off after the resolve is not the one-sample picture");
    let again = rig.shot(&mut core, &view, taa(1.0));
    let (cold, _) = first(taa(1.0));
    assert!(again.rgba == cold.rgba && again.surface == cold.surface, "on again keeps history from before it was off");
    // The filters: on at one size, resized, then off.
    let small = (64u32, 40u32);
    let small_view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(small);
    // The plain picture from a core that never ran a filter.
    let mut never = ready(&rig, &scene);
    for mode in [ImageAa::Fxaa, ImageAa::Smaa, ImageAa::SmaaSurface] {
        let look = CoreLook { image_aa: mode, ..one() };
        core.render(&rig.gpu, &rig.r, &view, look, PIC).unwrap();
        let resized = core.render(&rig.gpu, &rig.r, &small_view, look, small).unwrap().0;
        let mut fresh = ready(&rig, &scene);
        let want = fresh.render(&rig.gpu, &rig.r, &small_view, look, small).unwrap().0;
        assert!(resized == want, "{mode:?}: a resize while on filters differently from a fresh core");
        let plain = core.render(&rig.gpu, &rig.r, &small_view, one(), small).unwrap().0;
        let want_plain = never.render(&rig.gpu, &rig.r, &small_view, one(), small).unwrap().0;
        assert!(plain == want_plain, "{mode:?}: off after a resize is not the plain picture");
    }
    rig.no_errors();
}

// --- 7. the image filters ----------------------------------------------------------------------

/// **Each filter changes only pixels at an edge as it defines one** (IMAGE-AA): FXAA a pixel
/// whose own cross of five lumas spans at least max(0.0312, 0.125 x their brightest) (its
/// early exit, Bevy's `High`); SMAA a pixel with a luma step of at least 0.1 to a
/// 4-neighbour (an edge is stored at the pixel on either side, and the blend reads only
/// those); SMAA's surface variant a pixel whose face direction differs from a 4-neighbour's
/// or whose view depth jumps by more than `SURFACE_DEPTH_STEP` of the nearer. The input is
/// the same frame with the filter off (the filter runs last, on that picture). The edge
/// tests here are the definitions, written out independently; a pixel of quantisation slack.
#[test]
fn each_filter_changes_only_pixels_at_an_edge_as_it_defines_one() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut core = ready(&rig, &scene);
    let w = PIC.0 as usize;
    for view in [
        CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC),
        CoreCamera::orthographic([20.0, 2.0, 12.0], 30.0, 60.0, 30.0).view(PIC),
    ] {
        let input = rig.shot(&mut core, &view, one());
        let rec = |rgba: &[u8], p: usize, wts: [f32; 3]| {
            (wts[0] * f32::from(rgba[4 * p]) + wts[1] * f32::from(rgba[4 * p + 1]) + wts[2] * f32::from(rgba[4 * p + 2])) / 255.0
        };
        let slack = 1.0 / 255.0;
        for mode in [ImageAa::Fxaa, ImageAa::Smaa, ImageAa::SmaaSurface] {
            let out = rig.shot(&mut core, &view, CoreLook { image_aa: mode, ..one() });
            let mut changed = 0;
            for p in 0..N {
                if out.rgba[4 * p..4 * p + 3] == input.rgba[4 * p..4 * p + 3] {
                    continue;
                }
                changed += 1;
                let edge = match mode {
                    ImageAa::Fxaa => {
                        let wts = [0.299, 0.587, 0.114];
                        let (x, y) = (p % w, p / w);
                        let l: Vec<f32> = [(0i64, 0i64), (1, 0), (-1, 0), (0, 1), (0, -1)].iter().map(|&(dx, dy)| {
                            let qx = (x as i64 + dx).clamp(0, PIC.0 as i64 - 1) as usize;
                            let qy = (y as i64 + dy).clamp(0, PIC.1 as i64 - 1) as usize;
                            rec(&input.rgba, qy * w + qx, wts)
                        }).collect();
                        let (lo, hi) = l.iter().fold((f32::MAX, f32::MIN), |(a, b), &v| (a.min(v), b.max(v)));
                        hi - lo >= 0.0312f32.max(0.125 * hi) - slack
                    }
                    ImageAa::Smaa => {
                        let wts = [0.2126, 0.7152, 0.0722];
                        four(p, PIC).any(|q| (rec(&input.rgba, p, wts) - rec(&input.rgba, q, wts)).abs() >= 0.1 - slack)
                    }
                    _ => four(p, PIC).any(|q| {
                        let (a, b) = (input.surface[p], input.surface[q]);
                        face(a) != face(b) || (depth(a) - depth(b)).abs() > SURFACE_DEPTH_STEP * depth(a).min(depth(b))
                    }),
                };
                assert!(edge, "{mode:?}: ({}, {}) changed with no edge of its own kind next to it", p % w, p / w);
            }
            assert!(changed > 0, "{mode:?} changed nothing in a picture of voxel edges");
        }
    }
    rig.no_errors();
}

/// **The surface-edge filter under the resolve**: its surface words are the jittered scene
/// samples, read without the jitter (`surface_at` maps an output pixel to the scene texel
/// under it), while the picture it filters is the resolved one. Measured: how far the pixels
/// it changes lie from the centred geometry's edges (a fresh core's centred one-sample
/// surface of the same view at the output size), beside the same filter with no resolve.
/// The briefs give no bound for the scaled case; at native size the misalignment is at most
/// one pixel by construction (asserted), scaled it is measured and reported.
#[test]
fn surface_edges_under_the_resolve_measured_against_the_geometry() {
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let view = CoreCamera::perspective([18., 3., 10.], 21., 37., 47., 28.).view(PIC);
    let truth = {
        let mut c = ready(&rig, &scene);
        rig.shot(&mut c, &view, one()).surface
    };
    let edges = edge_pixels(&truth, PIC, SURFACE_DEPTH_STEP, |_| false);
    let to_edge = distance_to(&edges, PIC);
    for (name, look, ratio) in [("one sample", None, 1.0f32), ("resolve", Some(taa(1.0)), 1.0), ("resolve 2x", Some(taa(2.0)), 2.0)] {
        // Twin cores through the same frames: the filter on and off.
        let base = look.unwrap_or(one());
        let mut on = ready(&rig, &scene);
        let mut off = ready(&rig, &scene);
        let mut again = ready(&rig, &scene);
        let (mut a, mut b, mut b2) = (Vec::new(), Vec::new(), Vec::new());
        for _ in 0..12 {
            a = rig.shot(&mut on, &view, CoreLook { image_aa: ImageAa::SmaaSurface, ..base }).rgba;
            b = rig.shot(&mut off, &view, base).rgba;
            b2 = rig.shot(&mut again, &view, base).rgba;
            if look.is_none() {
                break;
            }
        }
        assert!(b == b2, "{name}: two cores drawing the same frames differ (the twin oracle needs them equal)");
        let changed: Vec<usize> = (0..N).filter(|&p| a[4 * p..4 * p + 3] != b[4 * p..4 * p + 3]).collect();
        let far = changed.iter().filter(|&&p| to_edge[p] > 1).count();
        let worst = changed.iter().map(|&p| to_edge[p]).max().unwrap_or(0);
        let touched = (0..N).filter(|&p| edges[p] && changed.contains(&p)).count();
        eprintln!("{name}: {} pixels changed, {far} more than 1 px from a centred edge (farthest {worst}), {touched} of {} edge pixels touched",
            changed.len(), edges.iter().filter(|&&e| e).count());
        let far_list: Vec<(usize, usize, u32, u8)> = changed.iter().filter(|&&p| to_edge[p] > 1)
            .map(|&p| (p % PIC.0 as usize, p / PIC.0 as usize, to_edge[p], diff(&a, p, &b, p))).collect();
        eprintln!("{name}: far changes (x, y, px from an edge, largest channel change) {:?}", &far_list[..far_list.len().min(12)]);
        assert!(!changed.is_empty(), "{name}: the filter changed nothing");
        // At native size a surface word is its pixel's sample, under half a pixel from its
        // centre: an edge between two words lies within one pixel of a centred edge pixel.
        // Scaled, the briefs set no bound: measured above, not asserted.
        if ratio == 1.0 {
            assert!(worst <= 1, "{name}: a surface edge {worst} px from the geometry");
        }
    }
    rig.no_errors();
}

// --- 9. one sample, one lit square and the vines' figure depth -------------------------------

/// **An animal standing in a vine cell stays visible in every mode** (main's plain vine cells:
/// a figure takes the depth of what is behind a vine, so the vine never hides it; with one
/// lit square a pixel). Today's four samples, one sample, the resolve at 1, 1.5 and 2, and the
/// resolve with the surface filter: the centre of the body picks the animal (kind 3, frame
/// figure 0) and shows its red, not the vine's blue.
#[test]
fn an_animal_in_a_vine_cell_stays_visible_in_every_mode() {
    use crate::voxel::{PART_CROWN_HEART, ROLE_VINE_MARK};
    let Some(mut rig) = rig_with_params(VoxelParams {
        plants: None,
        shade_cap_texels: 1,
        effects: crate::sunvis::Effects { shadows: false, ao: false, ..params().effects },
        ..params()
    }) else { return };
    one_cube_model(&mut rig);
    rig.r.set_figures(animal_at(11.5, 5.05, 6.55, [0.8, 0.1, 0.03]));
    let mut scene = Scene::empty();
    scene.solid(11, 5, 7, 2);
    scene.part(11, 5, 6, PART_CROWN_HEART);
    let style = VoxelStyle::new([0.1, 0.2, 0.7], [0.1, 0.2, 0.7], [0.1, 0.2, 0.7]).with_role(ROLE_VINE_MARK);
    rig.load_style(&scene, style);
    let mut core = ready(&rig, &scene);
    core.use_configured_shade_cap();
    let view = CoreCamera::orthographic([11.5, 5.5, 6.5], 0.0, 0.0, 4.0).view(PIC);
    let base = CoreLook { life: true, haze: false, ..one() };
    let modes = [
        ("today 4x", CoreLook { primary: Primary::Mesh { samples: 4 }, ..base }),
        ("one sample", base),
        ("resolve", CoreLook { temporal: taa(1.0).temporal, ..base }),
        ("resolve 1.5", CoreLook { temporal: taa(1.5).temporal, ..base }),
        ("resolve 2", CoreLook { temporal: taa(2.0).temporal, ..base }),
        ("resolve + surface filter", CoreLook { temporal: taa(1.0).temporal, image_aa: ImageAa::SmaaSurface, ..base }),
    ];
    let (cx, cy) = (PIC.0 as usize / 2, PIC.1 as usize / 2);
    for (name, look) in modes {
        core.reset_history();
        let mut shot = rig.shot(&mut core, &view, look);
        for _ in 0..10 {
            shot = rig.shot(&mut core, &view, look);
        }
        for dy in -3i64..=3 {
            for dx in -3i64..=3 {
                let p = (cy as i64 + dy) as usize * PIC.0 as usize + (cx as i64 + dx) as usize;
                let s = shot.surface[p];
                assert_eq!((kind(s), s[0]), (3, 0), "{name}: pixel ({dx}, {dy}) from the centre picks {:?}", (kind(s), cell_of(s)));
                let c = colour(&shot.rgba, p);
                assert!(c[0] > c[2] + 30.0, "{name}: pixel ({dx}, {dy}) from the centre is {c:?}, not the animal's red");
            }
        }
    }
    rig.no_errors();
}
