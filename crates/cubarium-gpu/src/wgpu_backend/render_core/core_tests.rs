//! RC-TESTS: independent checks of the render core (the colony game's free camera, Wrysk
//! 2026-10-19, roadmap §8 Q9). Expectations come from geometry worked by hand, tiny
//! hand-built volumes, a CPU model of the brick bits and the flag rule as documented, and the
//! core's own 3x3 reference; never from recorded pictures. The GPU tests skip without an
//! adapter, as the other `cubarium-gpu` GPU tests do.
//!
//! A child of `render_core`, so a test may read an output texture or the refine list
//! through the core's private handles (there is no public readback for them); the
//! behaviour checked is the documented output, not the handle.
#![forbid(unsafe_code)]

use super::camera::{CoreCamera, CoreView, PITCH_MAX, PITCH_MIN, Vec3, ZOOM_MAX, ZOOM_MIN};
use super::{Antialias, CoreLook, HazeRule, RenderCore, SkyLook, StreamLook, TileBox};
use crate::target::Headless;
use crate::voxel::{
    PART_ANIMAL_INTERIM, PART_CROWN, PART_CROWN_HEART, PART_FLOOR_MARK, PART_LOG, PART_SPROUT,
    PART_TRUNK, SLOW_PLANES, VoxelParams, VoxelRenderer, VoxelStaging, VoxelStyle, VoxelTexel,
    VoxelTextures, write_upload,
};
use crate::wgpu_backend::Gpu;

mod plant_dispatch;
mod temporal;
/// AA-SETTINGS: the render scale without the temporal resolve (GPU).
mod upscale;
/// FSR-PORT: FSR as Smooth's resolve, behind a switch left off (GPU).
mod fsr;
/// PLANT-MV: the swaying plants' motion vectors for FSR (GPU).
mod plant_mv;
/// FSR-PORT-TESTS: the independent pass on FSR as Smooth's resolve (GPU).
mod fsr_indep;
/// FSR-ON-TESTS: the independent pass on FSR becoming Smooth: the fallback, the reactive
/// setting, settling and cuts (GPU).
mod fsr_on_indep;
/// AA-SETTINGS, the independent pass: run-time changes, odd sizes, the plan view (GPU).
mod upscale_indep;
mod vine_detail;
/// PIC-TESTS: the independent pass on the sides a vine copy draws (GPU).
mod vine_sides_indep;
mod image_aa;
mod hdr;
mod taa_independent;
mod plant_face_coverage;
mod plant_visibility;
mod independent_plant_dispatch;
mod rf_vram_independent;
mod life_local_independent;
mod rock_look;
/// ROCK-LOOK-TESTS: the independent pass on the rock look and its strata.
mod rock_look_indep;
// FINE-SPIKE: the ground table packed ahead, set in place, against a fresh pack.
mod fine_spike_ground_indep;

// --- small vector helpers (the tests' own, not the camera's) --------------------------------

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}
fn sub(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}
fn mul(a: Vec3, k: f32) -> Vec3 {
    [a[0] * k, a[1] * k, a[2] * k]
}
fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}
fn len(a: Vec3) -> f32 {
    dot(a, a).sqrt()
}

/// Forward and right of a camera turned `yaw` from +z toward +x, looking `pitch` down, worked
/// from the camera's documented convention: at yaw 0 it looks along +z (today's view) with
/// +x to the right of the picture; turning toward +x turns the right vector from +x to -z.
fn hand_basis(yaw: f32, pitch: f32) -> (Vec3, Vec3) {
    let (y, p) = (yaw.to_radians(), pitch.to_radians());
    ([y.sin() * p.cos(), -p.sin(), y.cos() * p.cos()], [y.cos(), 0.0, -y.sin()])
}

const BIG: (u32, u32) = (1920, 1080);

// --- the camera (CPU) ------------------------------------------------------------------------

/// Orthographic rays are all the forward axis, from a plane `zoom` voxels tall; perspective
/// rays all leave the eye `zoom` voxels behind the focus and fan over the field of view.
#[test]
fn orthographic_rays_are_parallel_and_perspective_rays_share_the_eye() {
    let focus = [100.0, 20.0, 50.0];
    let corners = [[0.0, 0.0], [1920.0, 0.0], [0.0, 1080.0], [1920.0, 1080.0], [960.0, 540.0]];
    for yaw in [0.0f32, 75.0, 200.0] {
        let (f, _) = hand_basis(yaw, 40.0);
        let ortho = CoreCamera::orthographic(focus, yaw, 40.0, 30.0).view(BIG);
        for q in corners {
            let (_, d) = ortho.rays.at(q);
            assert!(dot(d, f) > 1.0 - 1e-5, "yaw {yaw}: ortho ray at {q:?} is {d:?}, not forward {f:?}");
        }
        let (top, _) = ortho.rays.at([960.0, 0.0]);
        let (bottom, _) = ortho.rays.at([960.0, 1080.0]);
        assert!((len(sub(top, bottom)) - 30.0).abs() < 1e-3, "ortho picture is not 30 voxels tall");
        let (o, d) = ortho.rays.at([960.0, 540.0]);
        let along = dot(sub(focus, o), d);
        assert!(len(sub(add(o, mul(d, along)), focus)) < 1e-3, "the centre ray misses the focus");

        let persp = CoreCamera::perspective(focus, yaw, 40.0, 35.0, 120.0).view(BIG);
        let eye = sub(focus, mul(f, 120.0));
        for q in corners {
            let (o, _) = persp.rays.at(q);
            assert!(len(sub(o, eye)) < 1e-3, "yaw {yaw}: perspective ray at {q:?} leaves {o:?}, not the eye {eye:?}");
        }
        let (_, dt) = persp.rays.at([960.0, 0.0]);
        let (_, db) = persp.rays.at([960.0, 1080.0]);
        let fov = dot(dt, db).clamp(-1.0, 1.0).acos().to_degrees();
        assert!((fov - 35.0).abs() < 0.01, "top to bottom rays span {fov} degrees, not 35");
        let (o, d) = persp.rays.at([960.0, 540.0]);
        assert!(len(sub(add(o, mul(d, 120.0)), focus)) < 1e-3, "the focus is not 120 along the centre ray");
    }
}

/// Construction holds the tilt in 5..90 and the zoom in range, as `orbit` does; looking
/// straight down stays upright (ahead is up the picture) rather than degenerating.
#[test]
fn construction_holds_pitch_and_zoom_and_straight_down_stays_upright() {
    let focus = [10.0, 5.0, 10.0];
    let low = CoreCamera::perspective(focus, -30.0, 0.0, 35.0, 1.0);
    assert_eq!((low.pitch_deg, low.zoom), (PITCH_MIN, ZOOM_MIN));
    assert!((low.yaw_deg - 330.0).abs() < 1e-4, "yaw -30 is kept as {}", low.yaw_deg);
    let high = CoreCamera::orthographic(focus, 0.0, 135.0, 1e6);
    assert_eq!((high.pitch_deg, high.zoom), (PITCH_MAX, ZOOM_MAX));

    for projection in [0, 1] {
        let cam = if projection == 0 {
            CoreCamera::orthographic(focus, 0.0, 90.0, 50.0)
        } else {
            CoreCamera::perspective(focus, 0.0, 90.0, 35.0, 80.0)
        };
        let v = cam.view(BIG);
        let c = v.project(focus, BIG).unwrap();
        let ahead = v.project(add(focus, [0.0, 0.0, 5.0]), BIG).unwrap();
        let right = v.project(add(focus, [5.0, 0.0, 0.0]), BIG).unwrap();
        assert!(c.iter().all(|x| x.is_finite()) && ahead.iter().all(|x| x.is_finite()));
        assert!(ahead[1] < c[1] - 1.0 && (ahead[0] - c[0]).abs() < 1e-2, "ahead is not up the picture: {c:?} {ahead:?}");
        assert!(right[0] > c[0] + 1.0 && (right[1] - c[1]).abs() < 1e-2, "+x is not right: {c:?} {right:?}");
    }
}

/// At every yaw, in both projections, the camera's right is to the right of the picture and
/// world up is up it: the picture is never mirrored. At yaw 0 that right is +x, as today.
#[test]
fn the_picture_is_not_mirrored_at_any_yaw() {
    let focus = [300.0, 30.0, 60.0];
    for yaw in [0.0f32, 45.0, 90.0, 135.0, 180.0, 225.0, 270.0, 315.0, 359.5] {
        let (_, r) = hand_basis(yaw, 35.0);
        for cam in [
            CoreCamera::perspective(focus, yaw, 35.0, 40.0, 150.0),
            CoreCamera::orthographic(focus, yaw, 35.0, 60.0),
        ] {
            let v = cam.view(BIG);
            let c = v.project(focus, BIG).unwrap();
            let rp = v.project(add(focus, mul(r, 2.0)), BIG).unwrap();
            let up = v.project(add(focus, [0.0, 2.0, 0.0]), BIG).unwrap();
            assert!(rp[0] > c[0] + 1.0 && (rp[1] - c[1]).abs() < 1e-2, "yaw {yaw} {:?}: right lands at {rp:?} from {c:?}", cam.projection);
            assert!(up[1] < c[1] - 1.0 && (up[0] - c[0]).abs() < 1e-2, "yaw {yaw} {:?}: up lands at {up:?} from {c:?}", cam.projection);
        }
    }
}

/// `wrap` moves the focus onto the first lap by whole laps, from above as from below, and
/// leaves a focus already there alone; the picture is the same picture.
#[test]
fn wrapping_moves_whole_laps_either_way_and_is_idempotent() {
    for (x, shift, after) in [(1300.25f32, 1280.0f32, 20.25f32), (640.0, 640.0, 0.0), (0.0, 0.0, 0.0), (-0.5, -640.0, 639.5), (639.75, 0.0, 639.75)] {
        let mut cam = CoreCamera::perspective([x, 30.0, 40.0], 70.0, 30.0, 35.0, 90.0);
        let before = cam.view(BIG).project([x + 5.0, 25.0, 42.0], BIG).unwrap();
        assert_eq!(cam.wrap(640), shift, "focus x {x}");
        assert!((cam.focus[0] - after).abs() < 1e-4, "focus x {x} wrapped to {}", cam.focus[0]);
        assert_eq!(cam.wrap(640), 0.0, "a second wrap of {x} moves it again");
        let now = cam.view(BIG).project([x + 5.0 - shift, 25.0, 42.0], BIG).unwrap();
        assert!((now[0] - before[0]).abs() < 2e-2 && (now[1] - before[1]).abs() < 2e-2, "{before:?} vs {now:?}");
    }
}

/// `framing` puts `across` voxels across the picture's width at the focus, and so
/// `across / aspect` down its height (square pixels).
#[test]
fn framing_spans_the_asked_width_at_the_focus() {
    let focus = [50.0, 10.0, 30.0];
    let cam = CoreCamera::framing(focus, 30.0, 40.0, 35.0, 200.0, BIG);
    let v = cam.view(BIG);
    let (f, _) = hand_basis(30.0, 40.0);
    let on_focus_plane = |q: [f32; 2]| {
        let (o, d) = v.rays.at(q);
        add(o, mul(d, dot(sub(focus, o), f) / dot(d, f)))
    };
    let across = len(sub(on_focus_plane([1920.0, 540.0]), on_focus_plane([0.0, 540.0])));
    let down = len(sub(on_focus_plane([960.0, 1080.0]), on_focus_plane([960.0, 0.0])));
    assert!((across - 200.0).abs() < 1e-2, "{across}");
    assert!((down - 112.5).abs() < 1e-2, "{down}");
    assert!((cam.picture_height() - 112.5).abs() < 1e-2);
}

// --- the GPU fixture: a tiny hand-built volume ------------------------------------------------

/// 40 wide: the ring's last 16^3 brick (x 32..40) is half a brick, so the seam is the awkward
/// case; 24 tall and deep.
const W: u32 = 40;
const H: u32 = 24;
const D: u32 = 24;
const PIC: (u32, u32) = (96, 64);

fn params() -> VoxelParams {
    VoxelParams {
        width: W,
        height: H,
        depth: D,
        base: 150,
        raster_w: W * 4,
        raster_h: 160,
        lit: true,
        bedrock: [0.30, 0.22, 0.18],
        rock: [0.50, 0.44, 0.38],
        soil: [0.22, 0.40, 0.18],
        sky: [0.20, 0.30, 0.60],
        sky_horizon: [0.65, 0.50, 0.40],
        sky_gradient: true,
        // A sun (toward it: right, up, toward the camera) and its light, so the lit tier
        // casts shadows the slicer and brick tests can see.
        // Not a ratio of small numbers: texel centres sit on an eighth-voxel grid, and a
        // rational sun ray from one meets cell edges exactly (a true tie, seen at 0.45, 0.8,
        // -0.4).
        sun: [0.4472, 0.7937, -0.4123],
        light: [1.0, 0.95, 0.85],
        effects: crate::sunvis::Effects {
            shadows: true,
            reflections: false,
            glow: false,
            ao: true,
            ..Default::default()
        },
        ..crate::voxel::tests::params()
    }
}

#[derive(Clone)]
struct Scene {
    cells: Vec<VoxelTexel>,
    /// The sky plane as staged: 255 open sky, 0 a solid (never an open cell).
    sky: Vec<u8>,
}

fn idx(x: u32, y: u32, z: u32) -> usize {
    VoxelStaging::index(W, H, x, y, z)
}

impl Scene {
    fn empty() -> Self {
        let n = (W * H * D) as usize;
        Self {
            cells: vec![VoxelTexel::default(); n],
            sky: vec![255; n],
        }
    }
    fn solid(&mut self, x: u32, y: u32, z: u32, m: u8) {
        self.cells[idx(x, y, z)] = VoxelTexel::pack(m, 0, 0.0, true, 0.0, 0);
        self.sky[idx(x, y, z)] = 0;
    }
    fn part(&mut self, x: u32, y: u32, z: u32, part: u8) {
        self.cells[idx(x, y, z)] = VoxelTexel::pack(0, part, 0.0, true, 0.0, 1);
    }
    /// Bedrock at y 0 and soil at y 1, everywhere.
    fn floor(mut self) -> Self {
        for z in 0..D {
            for x in 0..W {
                self.solid(x, 0, z, 1);
                self.solid(x, 1, z, 3);
            }
        }
        self
    }
}

/// The floor, single cells on 4^3 and 16^3 brick corners and edges (either side of a brick
/// boundary, and either side of the ring's seam), and a few pillars from a fixed LCG.
fn sparse() -> Scene {
    let mut s = Scene::empty().floor();
    for (x, y, z) in [
        (3, 3, 3), (4, 4, 4), (3, 4, 4), (4, 3, 3), (15, 15, 15), (16, 16, 16), (15, 16, 15),
        (16, 8, 15), (31, 7, 11), (32, 8, 12), (35, 3, 3), (36, 4, 4), (39, 5, 5), (0, 5, 6),
        (39, 12, 20), (0, 12, 20), (39, 2, 0), (0, 2, 23), (20, 23, 10), (7, 11, 19), (8, 12, 20),
        (32, 16, 16), (31, 15, 15), (39, 15, 15), (0, 16, 16),
    ] {
        s.solid(x, y, z, 2);
    }
    let mut seed = 0x2545_F491u32;
    for _ in 0..24 {
        seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        let (x, z, h) = ((seed >> 8) % W, (seed >> 16) % D, 2 + (seed >> 24) % 14);
        for y in 2..h {
            s.solid(x, y, z, 1 + (y % 3) as u8);
        }
    }
    s
}

struct Rig {
    gpu: Gpu,
    r: VoxelRenderer,
    target: Headless,
    key: u64,
}

fn rig() -> Option<Rig> {
    rig_with_params(params())
}

fn rig_with_params(p: VoxelParams) -> Option<Rig> {
    let gpu = match Gpu::open() {
        Ok(gpu) => gpu,
        Err(e) => {
            eprintln!("skipped: no GPU device ({e})");
            return None;
        }
    };
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Some(Rig { gpu, r, target, key: 0 })
}

/// FSR-ON: a rig over a device the test opened itself (one without some features).
fn rig_on(gpu: Gpu) -> Rig {
    let p = params();
    let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
    let target = Headless::new(&gpu, &r).expect("headless target");
    Rig { gpu, r, target, key: 0 }
}

struct Shot {
    rgba: Vec<u8>,
    surface: Vec<[u32; 4]>,
}

impl Rig {
    /// Stage `scene` whole and draw a walk frame, which uploads it.
    fn load(&mut self, scene: &Scene) {
        self.load_style(scene, VoxelStyle::new([0.7, 0.2, 0.1], [0.7, 0.2, 0.1], [0.7, 0.2, 0.1]));
    }

    fn load_style(&mut self, scene: &Scene, style: VoxelStyle) {
        self.key += 1;
        let key = self.key;
        let p = self.r.params();
        let ok = self.r.stage([key; SLOW_PLANES], |st| {
            st.owed.mark_full();
            write_upload(&scene.cells, p.width, p.height, p.depth, st.owed, st.voxels, st.carried);
            st.roof.fill(0);
            st.glyphs.fill(0);
            st.sky.copy_from_slice(&scene.sky);
            st.canopy.fill(0);
            st.glow.fill(0);
            st.styles[1] = style;
            // The style table goes up only when its key moves: without this a second style
            // loaded in one process never reached the card.
            *st.styles_key = key;
        });
        assert!(ok, "no staging slot free");
        self.r.force_look_for_test(crate::weather::noon(&p));
        self.target.draw(&self.gpu, &mut self.r, ()).expect("walk frame");
    }
    /// The core alone: these tests read the core's own picture, so the sky passes (on by
    /// default since RC-SKY, with their own tests) stay off, and haze keeps the rule the
    /// fixtures were built on (today's, by world z; RC-SKY's by-distance rule thins the grain).
    fn core(&self) -> RenderCore {
        let mut core = RenderCore::new(&self.gpu, &self.r).expect("render core");
        core.set_sky(SkyLook { on: false, haze: HazeRule::WorldZ, ..SkyLook::default() });
        core
    }
    /// A running world's frame clock at frame `i`: what moves plant sway and water in the
    /// app (`VoxelRenderer::set_clock`), and so the temporal resolve's life clock. The look
    /// stays as it was: the clock would otherwise ease the weather's own look in, and a new
    /// sun starts history cold.
    fn run_clock(&mut self, i: u32) {
        let look = self.r.look();
        let t = i as f32;
        self.r.set_clock(crate::voxel::FrameClock { time: t, step: t, seconds: f64::from(t) / 20.0 });
        self.r.force_look_for_test(look);
    }
    fn shot(&self, core: &mut RenderCore, view: &CoreView, look: CoreLook) -> Shot {
        let (rgba, _) = core.render(&self.gpu, &self.r, view, look, PIC).expect("core frame");
        let surface = core.read_surface(&self.gpu).expect("surface");
        Shot { rgba, surface }
    }
    fn no_errors(&self) {
        let errors = self.gpu.take_errors();
        assert!(errors.is_empty(), "GPU validation errors: {errors:?}");
    }
}

/// A texture's texels, tightly packed, every layer (`bpp` bytes a texel).
fn read_raw(gpu: &Gpu, texture: &wgpu::Texture, bpp: u32) -> Vec<u8> {
    let size = texture.size();
    let (w, h, layers) = (size.width, size.height, size.depth_or_array_layers);
    let row = (w * bpp).next_multiple_of(256);
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("rc-tests readback"),
        size: u64::from(row) * u64::from(h) * u64::from(layers),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("rc-tests readback");
    encoder.copy_texture_to_buffer(
        texture.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &buffer,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(row),
                rows_per_image: Some(h),
            },
        },
        size,
    );
    map_read(gpu, encoder, &buffer, |bytes| {
        let mut out = Vec::with_capacity((w * h * layers * bpp) as usize);
        for r in 0..(h * layers) as usize {
            out.extend_from_slice(&bytes[r * row as usize..r * row as usize + (w * bpp) as usize]);
        }
        out
    })
}

fn map_read<T>(gpu: &Gpu, encoder: wgpu::CommandEncoder, buffer: &wgpu::Buffer, f: impl FnOnce(&[u8]) -> T) -> T {
    let submission = gpu.queue.submit([encoder.finish()]);
    let slice = buffer.slice(..);
    slice.map_async(wgpu::MapMode::Read, |_| {});
    gpu.device
        .poll(wgpu::PollType::Wait {
            submission_index: Some(submission),
            timeout: Some(std::time::Duration::from_secs(10)),
        })
        .expect("readback");
    let out = {
        let bytes = slice.get_mapped_range().expect("mapped");
        f(&bytes)
    };
    buffer.unmap();
    out
}

/// The pixels the flag pass listed for the last frame.
fn refined_pixels(gpu: &Gpu, core: &RenderCore) -> Vec<(u32, u32)> {
    let list = &core.targets.as_ref().unwrap().ray.as_ref().expect("ray primary").list;
    let buffer = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("rc-tests list"),
        size: list.size(),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let mut encoder = gpu.encoder("rc-tests list");
    encoder.copy_buffer_to_buffer(list, 0, &buffer, 0, list.size());
    map_read(gpu, encoder, &buffer, |bytes| {
        let word = |i: usize| u32::from_le_bytes(bytes[4 * i..4 * i + 4].try_into().unwrap());
        let n = word(3) as usize;
        (0..n).map(|i| word(4 + i)).map(|p| (p & 0xFFFF, p >> 16)).collect()
    })
}

/// The last frame's primary (centre-ray) colour, a pixel: each channel as its f32 value and
/// its rgba16f bits.
fn primary_colours(gpu: &Gpu, core: &RenderCore) -> Vec<[(f32, u16); 4]> {
    fn half(bits: u16) -> f32 {
        let sign = if bits & 0x8000 != 0 { -1.0 } else { 1.0 };
        let (exp, man) = (i32::from((bits >> 10) & 0x1F), f32::from(bits & 0x3FF));
        match exp {
            0 => sign * man * 2f32.powi(-24),
            31 => if man == 0.0 { sign * f32::INFINITY } else { f32::NAN },
            e => sign * (1.0 + man / 1024.0) * 2f32.powi(e - 15),
        }
    }
    let bytes = read_raw(gpu, &core.targets.as_ref().unwrap().colour.texture, 8);
    bytes
        .chunks_exact(8)
        .map(|t| std::array::from_fn(|c| {
            let bits = u16::from_le_bytes([t[2 * c], t[2 * c + 1]]);
            (half(bits), bits)
        }))
        .collect()
}

/// The last frame's motion, `[dx, dy]` a pixel.
fn motion(gpu: &Gpu, core: &RenderCore) -> Vec<[f32; 2]> {
    let bytes = read_raw(gpu, &core.targets.as_ref().unwrap().motion.texture, 8);
    bytes
        .chunks_exact(8)
        .map(|c| [f32::from_le_bytes(c[0..4].try_into().unwrap()), f32::from_le_bytes(c[4..8].try_into().unwrap())])
        .collect()
}

/// The largest channel difference between two RGBA8 pixels, colour only.
fn step(a: &[u8], b: &[u8], p: usize) -> u8 {
    diff(a, p, b, p)
}

/// The largest channel difference between pixel `p` of `a` and pixel `q` of `b`.
fn diff(a: &[u8], p: usize, b: &[u8], q: usize) -> u8 {
    (0..3).map(|c| a[4 * p + c].abs_diff(b[4 * q + c])).max().unwrap()
}

// The surface word fields, as `rcore.wgsl`'s header documents them.
fn face(s: [u32; 4]) -> u32 {
    s[1] & 7
}
fn texel(s: [u32; 4]) -> (u32, u32) {
    ((s[1] >> 3) & 15, (s[1] >> 7) & 15)
}
fn kind(s: [u32; 4]) -> u32 {
    (s[1] >> 11) & 3
}
fn material(s: [u32; 4]) -> u32 {
    (s[1] >> 13) & 3
}
fn bands(s: [u32; 4]) -> u32 {
    s[1] >> 15
}
fn cell(x: u32, y: u32, z: u32) -> u32 {
    x | (y << 12) | (z << 21)
}

/// Where the ray `(o, d)` is inside the unit cell at `lo` grown by `e` on every side
/// (negative shrinks it): `(t in, t out)`, or `None`.
fn through(o: [f64; 3], d: [f64; 3], lo: [f64; 3], e: f64) -> Option<(f64, f64)> {
    let (mut t0, mut t1) = (f64::NEG_INFINITY, f64::INFINITY);
    for a in 0..3 {
        let (l, h) = (lo[a] - e, lo[a] + 1.0 + e);
        if d[a].abs() < 1e-12 {
            if o[a] < l || o[a] > h {
                return None;
            }
            continue;
        }
        let (u, v) = ((l - o[a]) / d[a], (h - o[a]) / d[a]);
        t0 = t0.max(u.min(v));
        t1 = t1.min(u.max(v));
    }
    (t0 <= t1 && t1 > 0.0).then_some((t0, t1))
}

/// Two walks of one pixel's ray that meet different cells (or faces) disagree only on a
/// float tie when the nearer hit is a graze: the ray passes within `e` of that cell's edge
/// but not through its body shrunk by `e`, so a walk passing it by a float sum is right
/// too. `e` is the walks' float precision at that distance (f32 sums over a few hundred
/// steps). A ray through the body of a cell one walk skipped is a defect, not a tie.
fn tie(view: &CoreView, p: usize, ka: [u32; 4], kb: [u32; 4]) -> Result<(), String> {
    let (o, d) = view.rays.at([(p % PIC.0 as usize) as f32 + 0.5, (p / PIC.0 as usize) as f32 + 0.5]);
    let (o, d) = (o.map(f64::from), d.map(f64::from));
    // View depth is the distance along the view axis: t = depth / (d . forward).
    let along = f64::from(dot(view.forward, view.rays.at([(p % PIC.0 as usize) as f32 + 0.5, (p / PIC.0 as usize) as f32 + 0.5]).1));
    // The cell a walk met, on the lap where the ray meets it at the walk's depth.
    let placed = |k: [u32; 4]| -> Option<([f64; 3], f64)> {
        if kind(k) == 0 {
            return None;
        }
        let t = f64::from(f32::from_bits(k[2])) / along;
        let (x, y, z) = (f64::from(k[0] & 0xFFF), f64::from(k[0] >> 12 & 0x1FF), f64::from(k[0] >> 21));
        (-8..=8)
            .map(|lap| [x + f64::from(lap) * f64::from(W), y, z])
            .find(|lo| through(o, d, *lo, 1e-2).is_some_and(|(t0, _)| (t0 - t).abs() < 5e-2))
            .map(|lo| (lo, t))
    };
    let (pa, pb) = (placed(ka), placed(kb));
    for (k, pl) in [(ka, pa), (kb, pb)] {
        if kind(k) != 0 && pl.is_none() {
            return Err(format!("cell {:#x} at depth {} is not on the ray", k[0], f32::from_bits(k[2])));
        }
    }
    let (near, far_t) = match (pa, pb) {
        (Some(a), Some(b)) => if a.1 <= b.1 { (a, b.1) } else { (b, a.1) },
        (Some(a), None) | (None, Some(a)) => (a, f64::INFINITY),
        (None, None) => return Ok(()),
    };
    let e = 2e-3 + 4e-6 * near.1;
    if ka[0] == kb[0] {
        // One cell met through two faces: the ray enters it within `e` of an edge.
        return if (far_t - near.1).abs() < e { Ok(()) } else { Err(format!("one cell, two faces, {} apart", (far_t - near.1).abs())) };
    }
    match through(o, d, near.0, -e) {
        None => Ok(()),
        Some((t0, t1)) => Err(format!("the ray passes {:.4} voxels through cell {:?} that one walk stepped past", t1 - t0, near.0)),
    }
}

/// The centre of the face texel a surface key names (`rcFrame` in `rcore.wgsl`, from the
/// documented face numbering: U runs left to right seen from outside, V up a side face and
/// toward +z on a top or bottom), on the face.
fn texel_centre(k: [u32; 4]) -> [f64; 3] {
    let c = [f64::from(k[0] & 0xFFF), f64::from(k[0] >> 12 & 0x1FF), f64::from(k[0] >> 21)];
    let n: [f64; 3] = match face(k) {
        0 => [0.0, 0.0, -1.0],
        1 => [0.0, 1.0, 0.0],
        2 => [0.0, 0.0, 1.0],
        3 => [-1.0, 0.0, 0.0],
        4 => [1.0, 0.0, 0.0],
        _ => [0.0, -1.0, 0.0],
    };
    let (u, v): ([f64; 3], [f64; 3]) = if n[1] != 0.0 {
        ([1.0, 0.0, 0.0], [0.0, 0.0, 1.0])
    } else if n[2] != 0.0 {
        ([-n[2], 0.0, 0.0], [0.0, 1.0, 0.0])
    } else {
        ([0.0, 0.0, n[0]], [0.0, 1.0, 0.0])
    };
    let s = f64::from(params().s);
    let (du, dv) = texel(k);
    let (au, av) = ((f64::from(du) + 0.5) / s, 1.0 - (f64::from(dv) + 0.5) / s);
    std::array::from_fn(|i| c[i] + n[i].max(0.0) + u[i].max(0.0) * au + (-u[i]).max(0.0) * (1.0 - au) + v[i].max(0.0) * av + (-v[i]).max(0.0) * (1.0 - av))
}

/// Two walks of one texel's sun ray that disagree (one shades it, one lights it) disagree
/// only on a float tie when no solid cell of `world` below `top` (the cut) lies across the
/// ray's body, and some cell is grazed: within `e` of its edge but not through its body
/// shrunk by `e`. A cell robustly across the ray, or none near it, is a defect.
fn sun_tie(world: &Scene, top: u32, k: [u32; 4]) -> Result<(), String> {
    let l = crate::weather::noon(&params()).sun.map(f64::from);
    let norm = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
    let l = l.map(|x| x / norm);
    let reach = 128.0 / (l[0].abs() + l[1].abs() + l[2].abs()); // SUN_MARCH crossings
    let pc = texel_centre(k);
    let own = [f64::from(k[0] & 0xFFF), f64::from(k[0] >> 12 & 0x1FF), f64::from(k[0] >> 21)];
    let e = 1e-3;
    let mut grazed = None;
    for z in 0..D {
        for y in 0..top.min(H) {
            for x in 0..W {
                if world.cells[idx(x, y, z)].material() == 0 {
                    continue;
                }
                for lap in -4..=4 {
                    let lo = [f64::from(x) + f64::from(lap * W as i32), f64::from(y), f64::from(z)];
                    if lo == own {
                        continue;
                    }
                    if through(pc, l, lo, -e).is_some_and(|(t0, t1)| t1 > 0.0 && t0 < reach) {
                        return Err(format!("the sun ray from {pc:?} runs through cell {lo:?}"));
                    }
                    if through(pc, l, lo, e).is_some_and(|(t0, t1)| t1 > 0.0 && t0 < reach) {
                        grazed = Some(lo);
                    }
                }
            }
        }
    }
    grazed.map(|_| ()).ok_or_else(|| format!("nothing near the sun ray from {pc:?}"))
}

/// Two pictures of one world through `view`: the hit cells, faces and kinds match at every
/// pixel but float ties ([`tie`]), at under 1% of pixels; the texels may differ only where the
/// hit lies on a texel line, which two walks reach by different float sums (the depths agree
/// to float precision at that depth, the texel moves by one; seen at 3.6e-4 voxels at depth
/// 749 on a grazing orthographic view), at under 1% of pixels; where the whole key matches,
/// the colour matches within 2 sRGB steps but where the texel's sun ray is a float tie
/// ([`sun_tie`]) in `world` cut at `top`, at under 0.1% of pixels.
fn same_picture(a: &Shot, b: &Shot, view: &CoreView, world: &Scene, top: u32, what: &str) {
    let n = a.surface.len();
    let (mut ties, mut texel_flips, mut sun_ties) = (0, 0, 0);
    let mut colour = Vec::new();
    for p in 0..n {
        let (ka, kb) = (a.surface[p], b.surface[p]);
        let at = format!("{what}: pixel {} {}", p % PIC.0 as usize, p / PIC.0 as usize);
        if ka[0] != kb[0] || face(ka) != face(kb) || kind(ka) != kind(kb) {
            if let Err(why) = tie(view, p, ka, kb) {
                panic!(
                    "{at} meets cell {:#x} face {} kind {} at {} against cell {:#x} face {} kind {} at {}: {why}",
                    ka[0], face(ka), kind(ka), f32::from_bits(ka[2]), kb[0], face(kb), kind(kb), f32::from_bits(kb[2])
                );
            }
            ties += 1;
            continue;
        }
        if ka[1] != kb[1] {
            texel_flips += 1;
            let (ta, tb) = (texel(ka), texel(kb));
            let (da, db) = (f32::from_bits(ka[2]), f32::from_bits(kb[2]));
            let on_line = ta.0.abs_diff(tb.0) + ta.1.abs_diff(tb.1) == 1 && (da - db).abs() <= 1e-4 + 2e-6 * da.abs();
            assert!(
                on_line && ka[1] & 0x7807 == kb[1] & 0x7807,
                "{at} meets texel {ta:?} bands {} at {da} against texel {tb:?} bands {} at {db}",
                bands(ka), bands(kb)
            );
            continue;
        }
        let s = step(&a.rgba, &b.rgba, p);
        if s > 2 {
            match sun_tie(world, top, ka) {
                Ok(()) => sun_ties += 1,
                Err(why) => colour.push((p % PIC.0 as usize, p / PIC.0 as usize, s, why)),
            }
        }
    }
    assert!(sun_ties * 1000 <= n, "{what}: {sun_ties} of {n} pixels differ on a sun ray float tie");
    assert!(ties * 100 <= n, "{what}: {ties} of {n} pixels meet another cell on a float tie");
    assert!(texel_flips * 100 <= n, "{what}: {texel_flips} of {n} pixels meet another texel");
    assert!(colour.is_empty(), "{what}: {} pixels differ in colour, not on a sun ray tie, e.g. {:?}", colour.len(), &colour[..colour.len().min(4)]);
}

fn plain() -> CoreLook {
    CoreLook {
        aa: Antialias::None,
        ..Default::default()
    }
}

/// Views from every side, steep and shallow, both projections, centred on the seam, beside
/// it and away from it.
fn views() -> Vec<CoreView> {
    let mut v = Vec::new();
    for (i, yaw) in [0.0f32, 37.0, 90.0, 143.0, 200.0, 271.0, 330.0].into_iter().enumerate() {
        let fx = [0.5f32, 38.0, 20.0][i % 3];
        for pitch in [5.0f32, 30.0, 60.0, 90.0] {
            v.push(CoreCamera::perspective([fx, 4.0, 12.0], yaw, pitch, 40.0, 60.0).view(PIC));
            v.push(CoreCamera::orthographic([fx, 4.0, 12.0], yaw, pitch, 30.0).view(PIC));
        }
    }
    v
}

// --- the bricks ------------------------------------------------------------------------------

/// Skipping empty bricks changes nothing: the same world through every view, with the skip
/// and walking every cell, meets the same cells and shades them the same (the sun march
/// skips over the same bricks, so shadows are compared too).
#[test]
fn skipping_empty_bricks_draws_what_walking_every_cell_draws() {
    let Some(mut rig) = rig() else { return };
    let world = sparse();
    rig.load(&world);
    let mut core = rig.core();
    for (i, view) in views().iter().enumerate() {
        let skip = rig.shot(&mut core, view, CoreLook { skip: true, ..plain() });
        let walk = rig.shot(&mut core, view, CoreLook { skip: false, ..plain() });
        same_picture(&skip, &walk, view, &world, H, &format!("view {i}"));
    }
    rig.no_errors();
}

fn cell_bits(v: VoxelTexel) -> u32 {
    // `RenderCore::bricks`: 1 terrain, 2 a stamped plant or animal cell the core draws (the
    // block parts and sprouts), 4 a cell that may stop a sun ray (the block parts), 8 free
    // water in an open cell.
    let p = v.part();
    let block = matches!(p, PART_TRUNK | PART_CROWN | PART_CROWN_HEART | PART_ANIMAL_INTERIM | PART_LOG);
    let water = v.material() == 0 && v.0[1] != 0;
    u32::from(v.material() != 0) | if block || p == PART_SPROUT { 2 } else { 0 } | if block { 4 } else { 0 }
        | if water { 8 } else { 0 }
}

const B1: (u32, u32, u32) = (W.div_ceil(4), H.div_ceil(4), D.div_ceil(4));
const B2: (u32, u32, u32) = (B1.0.div_ceil(4), B1.1.div_ceil(4), B1.2.div_ceil(4));

/// The 4^3 bricks of `scene`, x fastest then y then z.
fn level1(scene: &Scene) -> Vec<u32> {
    let mut out = vec![0; (B1.0 * B1.1 * B1.2) as usize];
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                let b = ((z / 4 * B1.1 + y / 4) * B1.0 + x / 4) as usize;
                out[b] |= cell_bits(scene.cells[idx(x, y, z)]);
            }
        }
    }
    out
}

/// The 16^3 bricks over 4^3 bricks `l1`.
fn level2(l1: &[u32]) -> Vec<u32> {
    let mut out = vec![0; (B2.0 * B2.1 * B2.2) as usize];
    for z in 0..B1.2 {
        for y in 0..B1.1 {
            for x in 0..B1.0 {
                out[((z / 4 * B2.1 + y / 4) * B2.0 + x / 4) as usize] |= l1[((z * B1.1 + y) * B1.0 + x) as usize];
            }
        }
    }
    out
}

fn words(bytes: Vec<u8>) -> Vec<u32> {
    bytes.chunks_exact(4).map(|c| u32::from_le_bytes(c.try_into().unwrap())).collect()
}

/// A brick level's texels, x fastest then y then z. The brick textures are sampled, not
/// copied, so a tiny compute pass loads them into a buffer.
fn read_bricks(gpu: &Gpu, view: &wgpu::TextureView, dims: (u32, u32, u32)) -> Vec<u32> {
    const COPY: &str = "
        @group(0) @binding(0) var bricks: texture_3d<u32>;
        @group(0) @binding(1) var<storage, read_write> out: array<u32>;
        @compute @workgroup_size(4, 4, 4)
        fn main(@builtin(global_invocation_id) g: vec3<u32>) {
            let n = textureDimensions(bricks);
            if (any(g >= n)) { return; }
            out[(g.z * n.y + g.y) * n.x + g.x] = textureLoad(bricks, g, 0).r;
        }";
    let module = gpu.device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("rc-tests bricks"),
        source: wgpu::ShaderSource::Wgsl(COPY.into()),
    });
    let pipeline = gpu.device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
        label: Some("rc-tests bricks"),
        layout: None,
        module: &module,
        entry_point: Some("main"),
        compilation_options: Default::default(),
        cache: None,
    });
    let bytes = u64::from(dims.0 * dims.1 * dims.2) * 4;
    let out = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("rc-tests bricks"),
        size: bytes,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    });
    let read = gpu.buffer(&wgpu::BufferDescriptor {
        label: Some("rc-tests bricks read"),
        size: bytes,
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    let group = gpu.bind_group(&wgpu::BindGroupDescriptor {
        label: Some("rc-tests bricks"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(view) },
            wgpu::BindGroupEntry { binding: 1, resource: out.as_entire_binding() },
        ],
    });
    let mut encoder = gpu.encoder("rc-tests bricks");
    {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor { label: None, timestamp_writes: None });
        pass.set_pipeline(&pipeline);
        pass.set_bind_group(0, &group, &[]);
        pass.dispatch_workgroups(dims.0.div_ceil(4), dims.1.div_ceil(4), dims.2.div_ceil(4));
    }
    encoder.copy_buffer_to_buffer(&out, 0, &read, 0, bytes);
    words(map_read(gpu, encoder, &read, |b| b.to_vec()))
}

/// A dirty box across the ring's seam (x 38..42 of 40, z 0..4) rebuilds exactly the 4^3
/// bricks under it, either side of the seam, at every level, and the 16^3 bricks over
/// them; every other brick keeps what it held, a changed cell under it or not. The same box
/// given a lap further round (x 78..82) is the same box.
#[test]
fn update_tiles_across_the_seam_rebuilds_exactly_the_touched_bricks() {
    let Some(mut rig) = rig() else { return };
    let mut before = Scene::empty().floor();
    before.part(1, 20, 0, PART_TRUNK);
    let mut after = before.clone();
    // Within one already occupied brick move the trunk from bit 1 to 49.
    // Bits 10 and 42 are fully transparent and opaque crowns, respectively.
    // The log and animal exercise the top bit in each half.
    after.cells[idx(1, 20, 0)] = VoxelTexel([0; 4]);
    after.part(2, 22, 0, PART_CROWN_HEART);
    after.cells[idx(2, 22, 0)].0[2] = 0xf0;
    after.part(2, 22, 2, PART_CROWN);
    after.cells[idx(2, 22, 2)].0[2] = 0;
    after.part(3, 23, 1, PART_LOG);
    after.part(3, 23, 3, PART_ANIMAL_INTERIM);
    let masks = |core: &RenderCore, gpu: &Gpu| {
        let bytes = read_raw(gpu, &core.bricks.l1.texture, 16);
        let i = (5 * B1.0) as usize * 16;
        bytemuck::pod_read_unaligned::<[u32; 4]>(&bytes[i..i + 16])
    };
    // Under the box, either side of the seam, low and high.
    after.solid(39, 10, 2, 2);
    after.solid(0, 10, 2, 2);
    after.part(1, 20, 3, PART_TRUNK);
    after.part(38, 5, 1, PART_SPROUT);
    after.part(39, 15, 0, PART_FLOOR_MARK);
    // Outside it: a brick past its x (x 4), a brick past its z (z 12), and far away.
    after.solid(4, 10, 2, 2);
    after.solid(39, 10, 12, 2);
    after.solid(20, 10, 2, 2);

    let touched = |bx: u32, bz: u32| (bx == 9 || bx == 0) && bz == 0;
    let (l1_before, l1_after) = (level1(&before), level1(&after));
    let mut expect1 = l1_before.clone();
    for z in 0..B1.2 {
        for y in 0..B1.1 {
            for x in 0..B1.0 {
                if touched(x, z) {
                    let i = ((z * B1.1 + y) * B1.0 + x) as usize;
                    expect1[i] = l1_after[i];
                }
            }
        }
    }
    let expect2 = level2(&expect1);
    // The fixture is sensitive: the changes under the box show, and the ones outside would.
    assert_ne!(expect1, l1_before);
    assert_ne!(expect1, l1_after);

    for lap in [0u32, W] {
        rig.load(&before);
        let mut core = rig.core();
        assert_eq!(masks(&core, &rig.gpu), [6, 1 << 1, 0, 0]);
        let (l1, l2) = core.bricks();
        assert_eq!(read_bricks(&rig.gpu, l1, B1), l1_before, "the first build is not the 4^3 bricks of the world");
        assert_eq!(read_bricks(&rig.gpu, l2, B2), level2(&l1_before), "the first build's 16^3 bricks");
        rig.load(&after);
        core.update_tiles(&rig.gpu, &[TileBox { x: lap + 38..lap + 42, z: 0..4 }]).unwrap();
        assert_eq!(masks(&core, &rig.gpu), [6, 1 << 31, 1 << 31 | 1 << 17 | 1 << 10, 1 << 31 | 1 << 10]);
        let (l1, l2) = core.bricks();
        let (got1, got2) = (read_bricks(&rig.gpu, l1, B1), read_bricks(&rig.gpu, l2, B2));
        let wrong: Vec<_> = (0..got1.len())
            .filter(|&i| got1[i] != expect1[i])
            .map(|i| {
                let i = i as u32;
                ((i % B1.0, i / B1.0 % B1.1, i / (B1.0 * B1.1)), got1[i as usize], expect1[i as usize])
            })
            .collect();
        assert!(wrong.is_empty(), "lap {lap}: 4^3 bricks (x, y, z), got, expected: {wrong:?}");
        assert_eq!(got2, expect2, "lap {lap}: the 16^3 bricks");
    }
    rig.no_errors();
}

/// Both brick levels and the volume-readback mesh path must read both sides of z.
#[test]
fn update_tiles_across_the_z_seam_rebuilds_exactly_the_touched_bricks() {
    use crate::wgpu_backend::mesh_core::MeshCore;
    let Some(mut rig) = rig_with_params(VoxelParams { wrap_z: true, ..params() }) else { return };
    let before = Scene::empty().floor();
    let mut expected = before.clone();
    expected.solid(2, 10, D - 1, 2);
    expected.solid(2, 10, 0, 2);
    expected.part(3, 20, 1, PART_TRUNK);
    let mut after = expected.clone();
    // Outside the box, including one edit inside the same mesh chunk.
    after.solid(2, 10, 8, 2);
    after.solid(20, 10, 0, 2);
    let expect1 = level1(&expected);
    assert_ne!(expect1, level1(&before));
    assert_ne!(expect1, level1(&after));

    rig.load(&expected);
    let reference = rig.core();
    let meshes = MeshCore::new(&rig.gpu, &rig.r, reference.bricks(), reference.sky_cut()).unwrap().fresh_meshes();
    for lap in [0, D] {
        rig.load(&before);
        let mut core = rig.core();
        core.bring_meshes_up(&rig.gpu, &rig.r).unwrap();
        rig.load(&after);
        // Test both a straddling box and the same box wholly beyond the first lap.
        let tiles = [TileBox { x: 1..4, z: lap + D - 2..lap + D + 2 }];
        core.update_tiles(&rig.gpu, &tiles).unwrap();
        let (l1, l2) = core.bricks();
        assert_eq!(read_bricks(&rig.gpu, l1, B1), expect1, "level 1");
        assert_eq!(read_bricks(&rig.gpu, l2, B2), level2(&expect1), "level 2");
        // Exercise the readback method directly so the remesh count is observable.
        let mesh = core.mesh.as_mut().unwrap();
        let remesh = mesh.update_tiles_here(&rig.gpu, &tiles).unwrap();
        assert_eq!(remesh.chunks, 4, "one x column, both y and z chunks");
        let cells: Vec<_> = expected.cells.iter().map(|c| c.0).collect();
        assert!(mesh.classes_match(&cells), "only the boxes were read");
        for (got, want) in mesh.read_meshes(&rig.gpu).unwrap().iter().zip(&meshes) {
            assert_eq!(got.positions, want.positions, "mesh positions");
            assert_eq!(got.faces, want.faces, "mesh faces");
        }
    }
    rig.no_errors();
}

/// **RB-UNTANGLE-3: a staged install shows whole, at once.** The floor, meshed; two pillars
/// put up in chunks apart and their chunk meshes made off the core ([`MeshPrep`]), then staged
/// as one group and written one mesh a frame: until the last is written the pool reads back
/// the old meshes exactly, then every chunk at once equals a fresh core's meshes of the new
/// cells. Then the old floor's whole world staged back the same way. Rejects a staged chunk
/// visible before its group is complete (a seam crack), or a whole pool shown half written.
#[test]
fn staged_installs_show_whole_at_once() {
    use crate::wgpu_backend::mesh_core::{MeshCore, MeshPrep, MeshStage};
    let Some(mut rig) = rig() else { return };
    let before = Scene::empty().floor();
    let mut after = before.clone();
    after.solid(2, 10, 3, 2);
    after.solid(30, 10, 20, 2);
    let cells = |s: &Scene| s.cells.iter().map(|c| c.0).collect::<Vec<[u8; 4]>>();
    let read = |m: &MeshCore, gpu: &Gpu| m.read_meshes(gpu).unwrap().into_iter().map(|c| (c.positions, c.faces)).collect::<Vec<_>>();
    rig.load(&after);
    let reference = rig.core();
    let want: Vec<_> = MeshCore::new(&rig.gpu, &rig.r, reference.bricks(), reference.sky_cut()).unwrap().fresh_meshes().into_iter().map(|c| (c.positions, c.faces)).collect();
    rig.load(&before);
    let mut core = rig.core();
    core.bring_meshes_up(&rig.gpu, &rig.r).unwrap();
    let mesh = core.mesh.as_mut().unwrap();
    let old = read(mesh, &rig.gpu);
    assert_ne!(old, want, "fixture: the pillars change no mesh");
    let mut prep = MeshPrep::new([W, H, D], false, &cells(&before));
    let changed = prep.update(&cells(&after), &[([0, 0, 0], [W, H, D])]);
    assert!(changed.len() >= 2, "fixture: one chunk changed");
    mesh.reload_classes(&cells(&after), &[([0, 0, 0], [W, H, D])]).unwrap();
    mesh.stage(&rig.gpu, MeshStage::Group(changed)).unwrap();
    let mut steps = 0;
    loop {
        let step = mesh.step_staged(&rig.gpu, 1).unwrap();
        assert!(!step.no_room, "no room in a fresh pool");
        steps += 1;
        if step.shown.is_some() {
            break;
        }
        assert!(read(mesh, &rig.gpu) == old, "step {steps}: a staged mesh showed before its group was complete");
    }
    assert!(steps >= 2, "fixture: the group went in one frame");
    assert!(!mesh.staging());
    assert!(read(mesh, &rig.gpu) == want, "the shown group is not the new cells' meshes");

    let back = MeshPrep::new([W, H, D], false, &cells(&before)).whole();
    mesh.stage(&rig.gpu, MeshStage::Whole(back)).unwrap();
    let mut steps = 0;
    loop {
        let step = mesh.step_staged(&rig.gpu, 1).unwrap();
        steps += 1;
        if step.shown.is_some() {
            break;
        }
        assert!(read(mesh, &rig.gpu) == want, "step {steps}: a whole pool showed half written");
    }
    assert!(steps >= 2);
    assert!(read(mesh, &rig.gpu) == old, "the whole world shown is not the old floor's");
    assert!(mesh.classes_match(&cells(&before)), "the whole's classes were not taken");
    rig.no_errors();
}

/// **RB-UNTANGLE-4 (Astra P2.5): staged classes and their slice caps show with their
/// version.** The floor, meshed; a pillar (2..=6 high) put up in the cells and only its classes
/// staged (no mesh: a class-only change). Until the flip, the caps at the pillar's cut equal
/// the floor's, also when built afresh meanwhile at another cut and again at this one; the
/// flip takes the classes in and the caps at that cut change, the classes then equal the new
/// cells'. Rejects classes shown before their version, or a cap built while they were staged
/// and kept after they changed.
#[test]
fn staged_classes_and_their_caps_show_at_the_flip() {
    let Some(mut rig) = rig() else { return };
    let before = Scene::empty().floor();
    let mut after = before.clone();
    for y in 2..=6 {
        after.solid(12, y, 9, 1);
        after.solid(13, y, 9, 1);
    }
    let cells = |s: &Scene| s.cells.iter().map(|c| c.0).collect::<Vec<[u8; 4]>>();
    rig.load(&before);
    let mut core = rig.core();
    core.bring_meshes_up(&rig.gpu, &rig.r).unwrap();
    let mesh = core.mesh.as_mut().unwrap();
    let floor = mesh.cap_at(&rig.gpu, 4);
    mesh.stage_classes(&cells(&after), &[([8, 0, 8], [8, 8, 8])]).unwrap();
    assert!(mesh.staging() && mesh.pending_ready(), "fixture: nothing staged");
    assert_eq!(mesh.cap_at(&rig.gpu, 4), floor, "a staged class showed in the cap");
    mesh.cap_at(&rig.gpu, 9);
    assert_eq!(mesh.cap_at(&rig.gpu, 4), floor, "a cap built meanwhile took the staged classes");
    assert!(mesh.classes_match(&cells(&before)), "the classes moved before the flip");
    assert!(mesh.flip_pending().is_some(), "nothing flipped");
    assert!(mesh.classes_match(&cells(&after)), "the flip did not take the staged classes in");
    assert_ne!(mesh.cap_at(&rig.gpu, 4), floor, "the cap kept from before the flip is stale");
    rig.no_errors();
}

// --- the slicer ------------------------------------------------------------------------------

/// The floor and four pillars up to y 5; with `lid`, a solid lid at y 6..=8 over the whole
/// ring and strip. The sky plane is held at open sky in the air either way.
fn lidded(lid: bool) -> Scene {
    let mut s = Scene::empty().floor();
    for (x0, z0, top) in [(8, 8, 5), (20, 12, 5), (30, 4, 3), (38, 18, 5)] {
        for z in z0..z0 + 2 {
            for x in x0..x0 + 2 {
                for y in 2..=top {
                    s.solid(x % W, y, z, 2);
                }
            }
        }
    }
    if lid {
        for z in 0..D {
            for y in 6..=8 {
                for x in 0..W {
                    s.solid(x, y, z, 1);
                }
            }
        }
    }
    s
}

/// The sky plane the packer stages for `scene`'s solids (`light::sky_plane` in `cubarium`,
/// from `VoxelView::sky_visibility`'s definition in `cubarium-voxel/src/world.rs`): a solid
/// cell 0; an air cell whose foot (the cell under it, or itself on the floor row) is at or
/// above the highest solid 255; else its foot's 17-ray fan (`RAY_FAN`: the zenith, weight 1;
/// eight azimuths every 45 degrees at 60 degrees up, weight sin 60; eight at 30 degrees up,
/// weight sin 30) from the foot's top face centre, each ray marched in quarter voxels until
/// it leaves the world (y >= height, z outside the strip) or meets a solid (x round the ring),
/// the open weight's share times 255, rounded.
fn fan_sky_plane(scene: &Scene) -> Vec<u8> {
    let solid = |x: i64, y: u32, z: u32| scene.cells[idx(x.rem_euclid(i64::from(W)) as u32, y, z)].material() != 0;
    let top = (0..H).rev().find(|&y| (0..D).any(|z| (0..W).any(|x| solid(i64::from(x), y, z))));
    let (s60, c60) = (0.866_025_403_784_438_6f64, 0.5f64);
    let diag = 0.353_553_390_593_273_8f64;
    let unit = [(1.0, 0.0), (diag / c60, diag / c60), (0.0, 1.0), (-diag / c60, diag / c60), (-1.0, 0.0), (-diag / c60, -diag / c60), (0.0, -1.0), (diag / c60, -diag / c60)];
    let mut fan = vec![(0.0f64, 1.0f64, 0.0f64, 1.0f64)];
    for (h, e, w) in [(c60, s60, s60), (s60, c60, c60)] {
        for (ux, uz) in unit {
            fan.push((ux * h, e, uz * h, w));
        }
    }
    let escapes = |o: (f64, f64, f64), d: (f64, f64, f64, f64)| {
        for k in 1..=(8 * u64::from(H) + 8 * u64::from(D) + 16) {
            let t = 0.25 * k as f64;
            let (px, py, pz) = (o.0 + d.0 * t, o.1 + d.1 * t, o.2 + d.2 * t);
            if py >= f64::from(H) || pz < 0.0 || pz >= f64::from(D) {
                return true;
            }
            if solid(px.floor() as i64, py.floor() as u32, pz.floor() as u32) {
                return false;
            }
        }
        false
    };
    let mut plane = vec![0u8; (W * H * D) as usize];
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                if solid(i64::from(x), y, z) {
                    continue;
                }
                let foot = y.saturating_sub(1);
                plane[idx(x, y, z)] = if top.is_none_or(|t| foot >= t) {
                    255
                } else {
                    let o = (f64::from(x) + 0.5, f64::from(foot + 1), f64::from(z) + 0.5);
                    let total: f64 = fan.iter().map(|r| r.3).sum();
                    let open: f64 = fan.iter().filter(|&&r| escapes(o, r)).map(|r| r.3).sum();
                    ((open / total).clamp(0.0, 1.0) * 255.0).round() as u8
                };
            }
        }
    }
    plane
}

fn slicer_views() -> Vec<CoreView> {
    vec![
        CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 50.0, 40.0, 50.0).view(PIC),
        CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC),
        CoreCamera::orthographic([36.0, 3.0, 12.0], 200.0, 25.0, 30.0).view(PIC),
        CoreCamera::perspective([2.0, 3.0, 10.0], 300.0, 15.0, 40.0, 45.0).view(PIC),
    ]
}

fn sliced(view: &CoreView, level: Option<i32>) -> CoreView {
    CoreView { slice: level, ..*view }
}

/// Cells above the slicer's level are air to the rays, the sun march and the AO: the lidded
/// world cut at 5 draws exactly what the same world without its lid draws at the same cut
/// (the lid sits right on the pillars' tops and the open cells beside them, so a cut that
/// let it shade or crease anything would show). The cut itself is an open top: cut at 7, a
/// view straight down meets the lid's level-7 cells' tops everywhere.
#[test]
fn the_slicer_makes_everything_above_its_level_air() {
    let Some(mut rig) = rig() else { return };
    rig.load(&lidded(true));
    let mut core = rig.core();
    let down = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 16.0).view(PIC);
    for (level, y) in [(None, 8), (Some(7), 7)] {
        let shot = rig.shot(&mut core, &sliced(&down, level), plain());
        for (p, s) in shot.surface.iter().enumerate() {
            assert!(
                s[0] >> 12 & 511 == y && face(*s) == 1 && kind(*s) == 1,
                "cut {level:?}: pixel {p} meets cell {:#x} face {}",
                s[0], face(*s)
            );
        }
    }
    let lidded_shots: Vec<_> = slicer_views().iter().map(|v| rig.shot(&mut core, &sliced(v, Some(5)), plain())).collect();
    let uncut: Vec<_> = slicer_views().iter().map(|v| rig.shot(&mut core, &sliced(v, None), plain())).collect();
    rig.load(&lidded(false));
    core.rebuild_bricks(&rig.gpu).unwrap();
    for (i, v) in slicer_views().iter().enumerate() {
        let open = rig.shot(&mut core, &sliced(v, Some(5)), plain());
        same_picture(&lidded_shots[i], &open, v, &lidded(false), 6, &format!("view {i}, lid cut at 5 vs no lid"));
        // The lid is in the picture when nothing cuts it.
        let differ = (0..uncut[i].surface.len()).filter(|&p| uncut[i].surface[p][0] != open.surface[p][0]).count();
        assert!(differ * 4 > uncut[i].surface.len(), "view {i}: the uncut lid hides little ({differ} pixels)");
    }
    rig.no_errors();
}

/// The same for the sky light, with the sky plane staged as the packer stages it
/// ([`fan_sky_plane`]): under a lid over everything an open cell sees (nearly) no sky. Cut
/// away, the lid is air, so the floor under it takes the open sky's light, as the world
/// without a lid (and its own plane) does: the cut adds back the fan's share only the cut
/// terrain blocked.
///
/// History: RC-TESTS found the cut left everything under a cut roof sky-dark (DEFECT); RC-FIX
/// added the fan share back (`rcSkyCut`); this fixture first staged the lidless plane as 255
/// in every air cell, which no fan gives beside the pillars, and now stages the fan's plane.
#[test]
fn the_slicer_makes_everything_above_its_level_air_to_the_sky_light() {
    let Some(mut rig) = rig() else { return };
    let staged = |lid: bool| {
        let mut s = lidded(lid);
        s.sky = fan_sky_plane(&s);
        s
    };
    let lid = staged(true);
    // The fixture's lid is a roof: the floor under it, away from the strip's edges, sees
    // (nearly) no sky in its plane.
    assert!(lid.sky[idx(20, 2, 6)] < 40 && staged(false).sky[idx(20, 2, 6)] > 200, "the lid shades the plane");
    let down = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    rig.load(&lid);
    let mut core = rig.core();
    let cut = rig.shot(&mut core, &sliced(&down, Some(5)), plain());
    let open_world = staged(false);
    rig.load(&open_world);
    core.rebuild_bricks(&rig.gpu).unwrap();
    let open = rig.shot(&mut core, &sliced(&down, Some(5)), plain());
    // The plane matters: the lidless world with its plane dark is not the same picture.
    let mut dark = open_world.clone();
    for (i, v) in dark.sky.iter_mut().enumerate() {
        let y = (i / W as usize) % H as usize;
        if *v > 0 && (2..=5).contains(&y) {
            *v = 0;
        }
    }
    rig.load(&dark);
    let dim = rig.shot(&mut core, &sliced(&down, Some(5)), plain());
    let n = (PIC.0 * PIC.1) as usize;
    assert!((0..n).filter(|&p| step(&open.rgba, &dim.rgba, p) > 2).count() * 2 > n, "the sky plane does not show");
    same_picture(&cut, &open, &down, &lidded(false), 6, "floor under a lid cut away vs no lid");
    rig.no_errors();
}

// --- the antialiasing ------------------------------------------------------------------------

/// The flag rule, against a CPU model of it on the centre-ray picture: a pixel whose 3x3
/// neighbourhood differs by 6 or more sRGB steps is listed, one whose neighbourhood differs
/// by 2 or fewer is not (the readback is 8-bit, so 3..5 is too close to 4 to call). A listed
/// pixel is the 3x3 reference's (within one step), and an unlisted one is its centre ray.
#[test]
fn adaptive_antialiasing_refines_steps_over_four_and_matches_the_3x3_reference() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    let (w, h) = (PIC.0 as i32, PIC.1 as i32);
    let mut grain_seen = 0;
    for (i, view) in [
        CoreCamera::perspective([20.0, 4.0, 12.0], 30.0, 15.0, 40.0, 60.0).view(PIC),
        CoreCamera::orthographic([38.0, 4.0, 12.0], 230.0, 40.0, 30.0).view(PIC),
    ]
    .iter()
    .enumerate()
    {
        let centre = rig.shot(&mut core, view, plain());
        let reference = rig.shot(&mut core, view, CoreLook { aa: Antialias::Everywhere { samples: 3 }, ..plain() });
        let adaptive = rig.shot(&mut core, view, CoreLook { aa: Antialias::Adaptive { threshold: 4.0 / 255.0 }, ..plain() });
        let listed = refined_pixels(&rig.gpu, &core);
        let mut is_listed = vec![false; (w * h) as usize];
        for &(x, y) in &listed {
            assert!(!is_listed[(y as i32 * w + x as i32) as usize], "view {i}: pixel {x} {y} listed twice");
            is_listed[(y as i32 * w + x as i32) as usize] = true;
        }
        let (mut edges, mut grain) = (0, 0);
        let mut off = Vec::new();
        for y in 0..h {
            for x in 0..w {
                let p = (y * w + x) as usize;
                let mut m = 0;
                for (dx, dy) in (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (dx, dy))) {
                    let q = ((y + dy).clamp(0, h - 1) * w + (x + dx).clamp(0, w - 1)) as usize;
                    m = m.max(diff(&centre.rgba, p, &centre.rgba, q));
                }
                if m >= 6 {
                    edges += 1;
                    assert!(is_listed[p], "view {i}: pixel {x} {y} steps {m}/255 but is not refined");
                } else if m <= 2 {
                    grain += usize::from(m > 0);
                    assert!(!is_listed[p], "view {i}: pixel {x} {y} steps only {m}/255 but is refined");
                }
                if is_listed[p] {
                    if step(&adaptive.rgba, &reference.rgba, p) > 1 {
                        off.push((x, y, step(&adaptive.rgba, &reference.rgba, p)));
                    }
                } else {
                    assert_eq!(&adaptive.rgba[4 * p..4 * p + 4], &centre.rgba[4 * p..4 * p + 4], "view {i}: unrefined pixel {x} {y} is not its centre ray");
                }
            }
        }
        // A refined walk starts 2 voxels before its neighbourhood's nearest hit, so it may
        // reach a texel line by another float sum than the reference's walk from the camera
        // (one interior pixel in 2605 here, gone when the walk starts at the camera): at most
        // 0.1% of the refined pixels may be more than a step off. The picture's border is the
        // DEFECT below, also inside this allowance.
        assert!(off.len() * 1000 <= listed.len(), "view {i}: {} of {} refined pixels are off the 3x3 reference: {off:?}", off.len(), listed.len());
        // Each view has edges to refine; the views between them have grain to leave alone
        // (under real light's N·L the first view's faint steps are 3 or more: it has none).
        assert!(edges > 100, "view {i}: {edges} edges");
        eprintln!("view {i}: {edges} edges, {grain} grain pixels");
        grain_seen += grain;
    }
    assert!(grain_seen >= 10, "the views have {grain_seen} grain pixels between them");
    rig.no_errors();
}

/// "Differs by more than the threshold": a flat picture (an empty world straight down: every
/// ray the same sky) has no pixel to refine even at threshold 0. Below 0 every pixel is
/// listed, which shows the list is read.
#[test]
fn a_flat_picture_is_never_refined_even_at_threshold_zero() {
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let down = CoreCamera::orthographic([20.0, 3.0, 12.0], 0.0, 90.0, 30.0).view(PIC);
    let flat = rig.shot(&mut core, &down, CoreLook { aa: Antialias::Adaptive { threshold: 0.0 }, ..plain() });
    assert!((1..(PIC.0 * PIC.1) as usize).all(|p| flat.rgba[4 * p..4 * p + 4] == flat.rgba[0..4]), "the picture is not flat");
    let listed = refined_pixels(&rig.gpu, &core);
    if !listed.is_empty() {
        // It flaked once on main (2026-10-20) with a flat 8-bit picture: name the listed
        // pixels and their primary (centre-ray, rgba16f) colours beside pixel 0's, so the
        // next failure shows what the flag pass saw.
        let primary = primary_colours(&rig.gpu, &core);
        let at = |x: u32, y: u32| primary[(y * PIC.0 + x) as usize];
        let shown: Vec<_> = listed.iter().take(32).map(|&(x, y)| ((x, y), at(x, y))).collect();
        panic!(
            "{} pixel(s) of a flat picture refined at threshold 0; pixel 0's primary colour {:?} (8-bit {:?}); \
             listed (pixel, primary [r, g, b, a] as (f32, f16 bits)), first 32: {shown:?}",
            listed.len(),
            at(0, 0),
            &flat.rgba[0..4],
        );
    }
    rig.shot(&mut core, &down, CoreLook { aa: Antialias::Adaptive { threshold: -1.0 }, ..plain() });
    assert_eq!(refined_pixels(&rig.gpu, &core).len(), (PIC.0 * PIC.1) as usize);
    rig.no_errors();
}

// --- the outputs -----------------------------------------------------------------------------

/// The surface output, straight down on a pillar: the cell under each pixel (from the ray
/// worked to the face it meets), the top face, its texel, terrain, the material, the drop
/// bevel on the pillar's top edge only, and the view depth. Then each side face from its own
/// side, with the focus a lap round (the cell is stored on the first lap): its face number,
/// its texel left to right as seen from outside and down from the top, the rim on the top
/// cell's top row and the side bevel on its outer column.
#[test]
fn the_surface_output_names_the_cell_face_texel_and_bands_met() {
    let Some(mut rig) = rig() else { return };
    let mut scene = Scene::empty().floor();
    for y in 2..=6 {
        scene.solid(20, y, 12, 2);
    }
    rig.load(&scene);
    let mut core = rig.core();
    let s = 4.0f32; // face texels a voxel side (`params().s`)

    let cam = CoreCamera::orthographic([20.5, 7.0, 12.5], 0.0, 90.0, 8.0);
    let view = cam.view(PIC);
    let shot = rig.shot(&mut core, &view, plain());
    let mut checked = [0; 2];
    for py in 0..PIC.1 {
        for px in 0..PIC.0 {
            let (o, d) = view.rays.at([px as f32 + 0.5, py as f32 + 0.5]);
            let (x, z) = (o[0], o[2]);
            let pillar = x.floor() == 20.0 && z.floor() == 12.0;
            let top = if pillar { 7.0 } else { 2.0 };
            // Skip a pixel whose ray is within 0.02 voxels of a texel line.
            let near = |a: f32| ((a * s) - (a * s).round()).abs() < 0.02 * s;
            if near(x) || near(z) {
                continue;
            }
            let got = shot.surface[(py * PIC.0 + px) as usize];
            let (cx, cz) = (x.floor() as u32, z.floor() as u32);
            let (du, dv) = (((x - x.floor()) * s) as u32, ((1.0 - (z - z.floor())) * s) as u32);
            let at = format!("pixel {px} {py}");
            assert_eq!(got[0], cell(cx, top as u32 - 1, cz), "{at}");
            assert_eq!((face(got), kind(got)), (1, 1), "{at}");
            assert_eq!(texel(got), (du, dv), "{at}");
            assert_eq!(material(got), if pillar { 2 } else { 3 }, "{at}");
            let edge = du == 0 || du == 3 || dv == 0 || dv == 3;
            assert_eq!(bands(got), if pillar && edge { 16 } else { 0 }, "{at}: bands");
            let depth = f32::from_bits(got[2]);
            let expect = (o[1] - top) / -d[1];
            assert!((depth - expect).abs() < 1e-2, "{at}: depth {depth}, expected {expect}");
            checked[usize::from(pillar)] += 1;
        }
    }
    assert!(checked[0] > 1000 && checked[1] > 40, "{checked:?}");

    // (yaw, the face's outward normal, its face number): each side face from its own side.
    for (yaw, n, k) in [(0.0f32, [0.0, 0.0, -1.0], 0u32), (90.0, [-1.0, 0.0, 0.0], 3), (180.0, [0.0, 0.0, 1.0], 2), (270.0, [1.0, 0.0, 0.0], 4)] {
        let (_, right) = hand_basis(yaw, 10.0);
        // (cell y, across from the face's left as seen from outside, height in the cell,
        // the texel expected, the bands expected).
        for (y, across, up, want_texel, want_bands) in [
            (3u32, 0.375f32, 0.625f32, (1u32, 1u32), 0u32),
            (3, 0.875, 0.375, (3, 2), 2),
            (6, 0.375, 0.875, (1, 0), 1),
        ] {
            let centre = [20.5 + n[0] * 0.5, y as f32 + up, 12.5 + n[2] * 0.5];
            let p = add(centre, mul(right, across - 0.5));
            let lap = if k == 2 { W as f32 } else { 0.0 };
            let view = CoreCamera::orthographic([p[0] + lap, p[1], p[2]], yaw, 10.0, 4.0).view(PIC);
            let shot = rig.shot(&mut core, &view, plain());
            let got = shot.surface[(PIC.1 / 2 * PIC.0 + PIC.0 / 2) as usize];
            let at = format!("yaw {yaw}, cell y {y}, across {across}, up {up}");
            assert_eq!(got[0], cell(20, y, 12), "{at}");
            assert_eq!((face(got), kind(got), material(got)), (k, 1, 2), "{at}");
            assert_eq!(texel(got), want_texel, "{at}");
            assert_eq!(bands(got), want_bands, "{at}: bands");
        }
    }
    let sky = rig.shot(&mut core, &CoreCamera::orthographic([20.0, 30.0, -40.0], 180.0, 5.0, 4.0).view(PIC), plain());
    let got = sky.surface[0];
    assert_eq!((got[0], face(got), kind(got)), (0, 7, 0), "a sky pixel");
    assert_eq!(f32::from_bits(got[2]), 1e30);
    rig.no_errors();
}

/// Motion is where the surface was last frame minus where it is, in pixels: zero on a first
/// frame and for a still camera; a 1 px drag moves every surface pixel's content 1 px with
/// the cursor, so its motion is minus the drag (orthographic: exact everywhere). Wrapping the
/// camera's focus round the ring with the history carried across is still a still camera.
#[test]
fn motion_is_zero_when_still_and_minus_the_drag_for_a_one_pixel_pan() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    // VRAM: the motion is drawn only when asked for.
    core.set_motion(true);
    let surfaced = |shot: &Shot| -> Vec<usize> { (0..shot.surface.len()).filter(|&p| kind(shot.surface[p]) != 0).collect() };
    let check = |core: &RenderCore, shot: &Shot, want: [f32; 2], tol: f32, what: &str| {
        let m = motion(&rig.gpu, core);
        let on = surfaced(shot);
        assert!(on.len() * 2 > m.len(), "{what}: little surface in view");
        for p in on {
            assert!(
                (m[p][0] - want[0]).abs() <= tol && (m[p][1] - want[1]).abs() <= tol,
                "{what}: pixel {p} moves {:?}, expected {want:?}",
                m[p]
            );
        }
    };
    let mut cam = CoreCamera::orthographic([20.0, 2.0, 12.0], 30.0, 50.0, 30.0);
    let first = rig.shot(&mut core, &cam.view(PIC), plain());
    check(&core, &first, [0.0, 0.0], 1e-3, "first frame");
    let still = rig.shot(&mut core, &cam.view(PIC), plain());
    check(&core, &still, [0.0, 0.0], 1e-3, "still");
    cam.pan_pixels(1.0, 0.0, PIC);
    let right = rig.shot(&mut core, &cam.view(PIC), plain());
    check(&core, &right, [-1.0, 0.0], 1e-2, "dragged 1 px right");
    cam.pan_pixels(0.0, 1.0, PIC);
    let down = rig.shot(&mut core, &cam.view(PIC), plain());
    check(&core, &down, [0.0, -1.0], 1e-2, "dragged 1 px down");

    let persp = CoreCamera::perspective([20.0, 2.0, 12.0], 120.0, 35.0, 40.0, 40.0).view(PIC);
    rig.shot(&mut core, &persp, plain());
    let still = rig.shot(&mut core, &persp, plain());
    check(&core, &still, [0.0, 0.0], 1e-3, "perspective still");

    let mut lap = CoreCamera::orthographic([45.0, 2.0, 12.0], 30.0, 50.0, 30.0);
    rig.shot(&mut core, &lap.view(PIC), plain());
    let shift = lap.wrap(W);
    assert_eq!(shift, W as f32);
    core.shift_history(shift);
    let wrapped = rig.shot(&mut core, &lap.view(PIC), plain());
    check(&core, &wrapped, [0.0, 0.0], 1e-2, "wrapped a lap, history carried");
    // Without carrying the history the same wrap is a jump of a lap: the check is not idle.
    rig.shot(&mut core, &CoreCamera { focus: [45.0, 2.0, 12.0], ..lap }.view(PIC), plain());
    rig.shot(&mut core, &lap.view(PIC), plain());
    let m = motion(&rig.gpu, &core);
    assert!(m.iter().any(|v| v[0].abs() > 10.0), "a lap's jump does not show in the motion");
    rig.no_errors();
}

/// VRAM: the motion is drawn only when something asks for it. Off (the default) its image is
/// one texel, `outputs()` offers none and the mesh's motion pass is not recorded, with no
/// validation error on either primary; the picture and the surface are the same with it off
/// and on (nothing else reads it). Turned on mid-run, the image is the picture's size, the
/// mesh records its pass, and a 1 px pan reads minus the drag.
#[test]
fn motion_is_drawn_only_when_asked_for_and_the_picture_does_not_depend_on_it() {
    use super::{MESH_4X, Primary};
    let Some(mut rig) = rig() else { return };
    let scene = sparse();
    rig.load(&scene);
    let mut cam = CoreCamera::orthographic([20.0, 2.0, 12.0], 30.0, 50.0, 30.0);
    for (what, primary) in [("ray", Primary::Ray), ("mesh 4x", MESH_4X)] {
        let look = CoreLook { primary, ..plain() };
        let mut core = rig.core();
        assert!(!core.motion(), "{what}: the motion is off by default");
        let off = mesh_glyphs::mesh_shot(&rig, &mut core, &scene, &cam.view(PIC), look);
        let size = |core: &RenderCore| {
            let t = &core.targets.as_ref().unwrap().motion.texture;
            (t.width(), t.height())
        };
        let passes = |core: &RenderCore| core.mesh.as_ref().map_or(0, |m| m.motion_passes);
        assert_eq!(size(&core), (1, 1), "{what}: off, the motion image is one texel");
        assert!(core.outputs().unwrap().motion.is_none(), "{what}: off, no motion is offered");
        assert_eq!(passes(&core), 0, "{what}: off, the mesh records no motion pass");
        rig.no_errors();

        core.set_motion(true);
        let on = mesh_glyphs::mesh_shot(&rig, &mut core, &scene, &cam.view(PIC), look);
        assert_eq!(size(&core), PIC, "{what}: on, the motion image is the picture's size");
        assert!(core.outputs().unwrap().motion.is_some(), "{what}: on, the motion is offered");
        if primary != Primary::Ray {
            assert_eq!(passes(&core), 1, "{what}: on, the mesh records its motion pass");
        }
        assert!(on.rgba == off.rgba, "{what}: the picture depends on the motion");
        assert!(on.surface == off.surface, "{what}: the surface depends on the motion");

        cam.pan_pixels(1.0, 0.0, PIC);
        let moved = mesh_glyphs::mesh_shot(&rig, &mut core, &scene, &cam.view(PIC), look);
        cam.pan_pixels(-1.0, 0.0, PIC);
        let m = motion(&rig.gpu, &core);
        let surfaced: Vec<usize> = (0..moved.surface.len()).filter(|&p| kind(moved.surface[p]) != 0).collect();
        assert!(surfaced.len() * 2 > m.len(), "{what}: little surface in view");
        for p in surfaced {
            assert!((m[p][0] + 1.0).abs() <= 1e-2 && m[p][1].abs() <= 1e-2, "{what}: pixel {p} moves {:?} for a 1 px drag right", m[p]);
        }
        rig.no_errors();
    }
}

// --- the shared world inputs ---------------------------------------------------------------

/// The world inputs' layout (now visible to compute too) still serves the walk and its
/// figures: a walk frame with a figure, the core, then the walk again, without a validation
/// error, and the walk's picture after the core is the picture before it.
#[test]
fn the_walk_its_figures_and_the_core_share_the_world_inputs() {
    use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
    let Some(mut rig) = rig() else { return };
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    rig.r.set_figures(FigureFrame {
        figures: vec![FigureInstance {
            id: 1,
            a: FigureTile {
                first: 0,
                count: 1,
                pos: [10.125, 2.0, 5.0],
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                centre: [0.5; 3],
                radius: 1.0,
                pose: [0.0; 4],
                palette: 0,
                bones: None,
            },
            b: None,
            weight_b: 0.0,
            alpha: 1.0,
            highlight: 0.0,
        }],
        palette: vec![PaletteEntry {
            base: [0.7, 0.1, 0.03],
            emit: None,
        }],
        supersample: 4,
        ..Default::default()
    });
    rig.load(&sparse());
    let walk_before = rig.r.read_raster(&rig.gpu).unwrap();
    rig.no_errors();
    let mut core = rig.core();
    rig.shot(&mut core, &views()[3], CoreLook::default());
    rig.no_errors();
    rig.r.force_look_for_test(crate::weather::noon(&rig.r.params()));
    rig.target.draw(&rig.gpu, &mut rig.r, ()).unwrap();
    assert!(rig.r.read_raster(&rig.gpu).unwrap() == walk_before, "the walk's picture changed after the core drew");
    rig.no_errors();
}

/// DEFECT (RC-TESTS, 2026-10-20): a refined pixel's walks start 2 voxels before the nearest
/// hit of its 3x3 neighbourhood's centre rays (`REFINE_MARGIN`), and at the picture's border
/// that neighbourhood is clamped: the neighbour past the border, whose centre ray would have
/// met a near surface entering the pixel's outer third, is not there. Its samples then start
/// past that surface and miss it. Here pixels (95, 25) and (95, 26) of the right border are
/// 7 and 8 steps off the 3x3 reference: their outer samples meet cell (16, 6, 0) at depth
/// 67.4, while the clamped neighbourhood's nearest centre hit is 79.8 (so the walks start at
/// about 77.8). Walking from the camera (`REFINE_MARGIN` 1e9) puts every refined pixel of
/// this view within one step. Minimal repro: this test. Fixed (RC-FIX): a pixel whose
/// neighbourhood is clamped walks from the camera.
#[test]
fn a_refined_pixel_on_the_picture_border_matches_the_3x3_reference() {
    let Some(mut rig) = rig() else { return };
    rig.load(&sparse());
    let mut core = rig.core();
    let view = CoreCamera::perspective([20.0, 4.0, 12.0], 30.0, 15.0, 40.0, 60.0).view(PIC);
    let reference = rig.shot(&mut core, &view, CoreLook { aa: Antialias::Everywhere { samples: 3 }, ..plain() });
    let adaptive = rig.shot(&mut core, &view, CoreLook { aa: Antialias::Adaptive { threshold: 4.0 / 255.0 }, ..plain() });
    let off: Vec<_> = refined_pixels(&rig.gpu, &core)
        .into_iter()
        .filter(|&(x, y)| x == 0 || y == 0 || x == PIC.0 - 1 || y == PIC.1 - 1)
        .map(|(x, y)| (x, y, step(&adaptive.rgba, &reference.rgba, (y * PIC.0 + x) as usize)))
        .filter(|&(_, _, s)| s > 1)
        .collect();
    assert!(off.is_empty(), "refined border pixels off the 3x3 reference (x, y, steps): {off:?}");
    rig.no_errors();
}

#[path = "sky_tests.rs"]
mod sky_tests;

// RC-LIFE's animal and plant passes (LIFE-TESTS).
mod life;

// RF-LIFE: the plant pass drawing the GPU expansion (FEED_LIFE).
mod life_feed;

// --- RC-STREAM: the falling-water looks ------------------------------------------------------

fn water(s: &mut Scene, x: u32, y: u32, z: u32, free: f32) {
    s.cells[idx(x, y, z)] = VoxelTexel::pack(0, 0, free, false, 0.0, 0);
}

/// The falling-water looks change falling water and nothing else: a deep pool (a full layer
/// under a quarter one, so no cell of it falls and none lies on the ground) draws the same
/// under every look; a falls (quarter-fill cells stacked over open air) draws differently
/// under each candidate than under RC-WATER's flat rule.
#[test]
fn stream_looks_change_only_falling_water() {
    let Some(mut rig) = rig() else { return };
    let mut pool = Scene::empty().floor();
    for z in 8..16 {
        for x in 8..20 {
            water(&mut pool, x, 2, z, 1.0);
            water(&mut pool, x, 3, z, 0.25);
        }
    }
    let mut falls = Scene::empty().floor();
    for z in 10..13 {
        for x in 18..21 {
            for y in 3..14 {
                water(&mut falls, x, y, z, 0.25);
            }
        }
    }
    let views = [
        CoreCamera::perspective([19.5, 8.0, 11.5], 30.0, 10.0, 40.0, 30.0).view(PIC),
        CoreCamera::perspective([14.0, 3.0, 12.0], 200.0, 35.0, 40.0, 40.0).view(PIC),
    ];
    let candidates = [StreamLook::NoEdges, StreamLook::Smooth, StreamLook::Sheet];
    for (name, scene, same) in [("pool", &pool, true), ("falls", &falls, false)] {
        rig.load(scene);
        let mut core = rig.core();
        for (i, view) in views.iter().enumerate() {
            let flat = rig.shot(&mut core, view, CoreLook { stream: StreamLook::Flat, ..plain() }).rgba;
            for stream in candidates {
                let shot = rig.shot(&mut core, view, CoreLook { stream, ..plain() }).rgba;
                if same {
                    assert_eq!(shot, flat, "{name} view {i}: {stream:?} changed water that does not fall");
                } else {
                    assert_ne!(shot, flat, "{name} view {i}: {stream:?} drew the falls as the flat rule does");
                }
            }
        }
    }
    rig.no_errors();
}

// PARTICLE-CORE's own checks.
mod particle_core;
// PARTICLE-TESTS: independent checks of the particle core.
mod particles;
// RS-DRAW: the rimling's swarms as dots.
mod pod_dots;
// RS-DRAW-TESTS: the swarms' dots (independent pass).
mod pod_dots_indep;
// RC-WATER's water (WATER-TESTS).
mod water;

// The core's pipelines compiled ahead of need (WARM-TESTS).
mod warm;

// RC-LOD: the far-zoom shade cap, the lap law and the plants' one box (LOD-TESTS).
mod lod;

// ONE-LIGHT's one lit square a pixel under one pixel (ONE-LIGHT-TESTS).
mod one_light_independent;
// ONE-LIGHT-4: the anchor knob, the off-screen anchor and the group-free exchange.
mod one_light_anchor;

// MESH-GLYPHS on the mesh primary, the synced pool, the emitter word, LOD-EDGES' classes
// (RENDER-TESTS-A).
mod mesh_glyphs;

// SKY-CUT's cached fan (RENDER-TESTS-A).
mod sky_cut;

// SKYCUT-BOUND's frame bound through the core: stale counts, a stalled count (SKYCUT-TESTS).
mod sky_cut_bound;

// DIG-PATH's partial sky-fan rebuild (DIG-PATH-TESTS).
mod dig_path;

// RTX-APP's hardware sun and its fallback (RENDER-TESTS-A).
mod hw_sun;

// ASTRA D2: passes rebind to core targets replaced while they sat out.
mod generations;

// WRAP-RENDER: the free camera on a torus (a rolled copy draws the same; rays cross the z seam).
mod wrap;

// ASTRA-RENDER-TESTS-1: D1 on the record path, D2 for the water over a switched mesh.
mod astra_tests;

// FAR-512's split passes, the plants' hardware sun, animal lap culling, the counters
// (FAR-512-TESTS).
mod far_split;
// FIX-R4-TESTS: a handed-in sun taken only by the ray it answers; the counters' meanings.
mod fix_r4_independent;

// MESH-EXTRA-2D's list-fed dispatches past 65,535 workgroups at 4K (MESH-EXTRA-2D-TESTS).
mod mesh_list_2d;

// HORIZON: under the curve the surface output still names the cell drawn at each pixel.
mod horizon_pick;

// CLOUDS: the cloud volumes' mechanism (sky is today's, a clear sky draws none, off draws
// none, the field loops with no seam).
mod clouds;

// CLOUDS-TESTS: the cloud layer's laws on a map no cell or feature size divides (independent pass).
mod clouds_indep;

// CLOUD-VOXELS-TESTS: the stored cloud cells, their faces, drift, thickness, shadows and glow (independent pass).
mod cloud_voxels_indep;

// HORIZON-TESTS: the horizon's law, culling, refusals and draw distance (independent pass).
mod horizon_indep;

// MAT-BUILT's wall and door look rows on the core (MAT-BUILT-TESTS).
mod built;

mod weather_periodic;

// DUSK-SHADOWS: the setting sun's light on the game's path, as the core reads it.
mod dusk_light;
// REAL-LIGHT: the real light's N·L and tone curve on the core's picture.
mod real_light;
// REAL-LIGHT-TESTS: the light model's switch on the core's picture (independent pass).
mod real_light_indep;
// DUSK-SHADOW-TESTS: the independent pass: shadow lengths to the horizon, a torus's copies.
mod dusk_shadow_indep;
// GLOW-EDGE-TESTS: the independent pass: lit + glow on emitters, the bloom's resolved glow.
mod glow_edge_indep;

/// A still world through the app's mesh primary. The selected cell is in air in front
/// of the camera. Compare frames produced in this run, so changing a preset needs no oracle update.
#[test]
fn plan_frames_show_marks_and_highlight_and_restore_the_normal_picture() {
    use super::plan::{PlanLook, PlanTreatment};
    use super::plan_marks::PlanMarkCell;
    use std::sync::Arc;

    let Some(mut rig) = rig() else { return };
    let scene = mesh_glyphs::stamped_scene();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::orthographic([20.5, 6.5, 12.5], 0.0, 30.0, 20.0).view(PIC);
    let normal = CoreLook { primary: super::MESH_4X, ..Default::default() };
    let treatment = PlanTreatment::Minimal;
    let model = CoreLook { plan: PlanLook { amount: 1.0, treatment, style: treatment.style() }, ..normal };
    let original = rig.shot(&mut core, &view, normal).rgba;
    let plain = rig.shot(&mut core, &view, model).rgba;
    assert!(original != plain, "plan mode changed no pixels");

    let cell = [20, 8, 11];
    core.set_plan_marks(Arc::from([PlanMarkCell { cell, state: PlanMarkCell::PENDING }]));
    let marked = rig.shot(&mut core, &view, model).rgba;
    core.set_plan_marks(Arc::from([PlanMarkCell { cell, state: PlanMarkCell::HIGHLIGHTED }]));
    let highlighted = rig.shot(&mut core, &view, model).rgba;
    assert!(plain != marked, "the pending box changed no pixels");
    assert!(marked != highlighted, "highlighting the pending box changed no pixels");
    assert!(rig.shot(&mut core, &view, normal).rgba == original,
            "the round trip or a remaining highlight changed the normal picture");
    rig.no_errors();
}


/// The solid treatment's share of the volumetric shading: no share draws the plain solid
/// picture whatever the borrowed amounts are; a share changes it without becoming the
/// volumetric picture.
#[test]
fn solid_plan_takes_a_share_of_the_volumetric_shading() {
    use super::plan::{PlanLook, PlanTreatment};

    let Some(mut rig) = rig() else { return };
    let scene = mesh_glyphs::stamped_scene();
    rig.load(&scene);
    let mut core = rig.core();
    core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).unwrap();
    let view = CoreCamera::orthographic([20.5, 6.5, 12.5], 0.0, 30.0, 20.0).view(PIC);
    let normal = CoreLook { primary: super::MESH_4X, ..Default::default() };
    let plan = |treatment: PlanTreatment, style| CoreLook { plan: PlanLook { amount: 1.0, treatment, style }, ..normal };
    // The share is set here, whatever the preset's tuned value is.
    let solid = super::plan::PlanStyle { volumetric_shading: 0.0, ..PlanTreatment::Solid.style() };
    let plain = rig.shot(&mut core, &view, plan(PlanTreatment::Solid, solid)).rgba;
    let unshared = rig.shot(&mut core, &view, plan(PlanTreatment::Solid,
        super::plan::PlanStyle { volumetric_fill: 1.0, volumetric_bloom: 4.0, ..solid })).rgba;
    assert!(plain == unshared, "with no share, the volumetric amounts changed the solid picture");
    let shared = rig.shot(&mut core, &view, plan(PlanTreatment::Solid,
        super::plan::PlanStyle { volumetric_shading: 0.6, ..solid })).rgba;
    let volumetric = rig.shot(&mut core, &view, plan(PlanTreatment::Volumetric, PlanTreatment::Volumetric.style())).rgba;
    assert!(shared != plain, "a share of the volumetric shading changed no pixels");
    assert!(shared != volumetric, "the shared solid picture is the volumetric picture");
    let luma = |px: &[u8]| px.chunks_exact(4).map(|c| u64::from(c[0]) + u64::from(c[1]) + u64::from(c[2])).sum::<u64>();
    assert!(luma(&shared) > luma(&plain), "the volumetric share added no light to the solid picture");
    let volumetric_style = PlanTreatment::Volumetric.style();
    let b_shared = rig.shot(&mut core, &view, plan(PlanTreatment::Volumetric,
        super::plan::PlanStyle { volumetric_shading: 0.6, ..volumetric_style })).rgba;
    assert!(b_shared == volumetric, "the share leaked into the volumetric treatment");
    rig.no_errors();
}

#[test]
fn switching_fine_off_draws_no_fine_instances() {
    use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
    use super::{FineScene, FineInstance, FinePlace};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let view = CoreCamera::framing([12.0, 5.0, 6.0], 20.0, 25.0, 35.0, 20.0, PIC).view(PIC);
    let before = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    let model = Model::build(&ModelSpec { name: "one cube".into(), finest: 1.0,
        anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells([([0, 0, 0], 0, 0)]),
        vec![Colour { base: [1.0, 0.0, 0.0], emit: None }]).unwrap();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model],
        instances: vec![FineInstance { key: 1, model: 0,
            place: FinePlace::Free { pos: [12.0, 5.0, 6.0], heading: 0.0 } }],
        ..Default::default() })).unwrap();
    let _ = rig.shot(&mut core, &view, CoreLook::default());
    assert!(core.fine_stats().unwrap().instances > 0);
    core.set_fine(&rig.gpu, &rig.r, None).unwrap();
    let after = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    assert!(core.fine_stats().is_none());
    assert_eq!(before, after);
    rig.no_errors();
}

/// FINE-DIM: a model 300 voxels long draws its far end where it lies. The far block (voxels
/// 260..300 along the model's x) is drawn by a model whose box is only that block, which any
/// layout holds: the long model (the same block, and one voxel at 0 that makes its box 300
/// long) covers every pixel that reference covers. Under 8 bits a coordinate the far block
/// would wrap to 4..44 and draw elsewhere.
#[test]
fn a_model_longer_than_256_voxels_draws_its_far_end_where_it_lies() {
    use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
    use super::{FineScene, FineInstance, FinePlace};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let block = |x0: i32| (x0..x0 + 40).flat_map(move |x| (0..12).flat_map(move |y| (0..12).map(move |z| ([x, y, z], 0u16, 0u8))));
    let build = |cells: Vec<([i32; 3], u16, u8)>| Model::build(&ModelSpec { name: "bar".into(), finest: 0.25,
        anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells(cells), vec![Colour { base: [1.0, 0.0, 0.0], emit: None }]).unwrap();
    let long = build(std::iter::once(([0, 0, 0], 0, 0)).chain(block(260)).collect());
    assert_eq!(long.levels[0].dims[0], 300);
    let far = build(block(260).collect());
    // Heading 0 lays the model's x along the world's +z: the bar runs 75 world voxels in z.
    let pos = [12.0, 5.0, 2.0];
    // Framed on the far block (z 67..77); its wrapped place (z 3..13) is out of the picture.
    let view = CoreCamera::framing([13.5, 6.5, 72.0], 30.0, 45.0, 35.0, 30.0, PIC).view(PIC);
    let shot = |model: Option<&Model>| {
        let mut core = rig.core();
        let scene = model.map(|m| FineScene { models: vec![m.clone()],
            instances: vec![FineInstance { key: 1, model: 0, place: FinePlace::Free { pos, heading: 0.0 } }],
            ..Default::default() });
        core.set_fine(&rig.gpu, &rig.r, scene).unwrap();
        rig.shot(&mut core, &view, CoreLook::default()).rgba
    };
    let (empty, want, got) = (shot(None), shot(Some(&far)), shot(Some(&long)));
    let drawn = |rgba: &[u8]| -> Vec<usize> { (0..rgba.len() / 4).filter(|&p| rgba[4 * p..4 * p + 4] != empty[4 * p..4 * p + 4]).collect() };
    let (want, got) = (drawn(&want), drawn(&got));
    assert!(want.len() >= 20, "the far block is in view: {} pixels", want.len());
    let missed: Vec<usize> = want.iter().copied().filter(|p| !got.contains(p)).collect();
    assert!(missed.is_empty(), "the long model leaves {} of the far block's {} pixels undrawn", missed.len(), want.len());
    rig.no_errors();
}

/// VEILHOUND-FINE: **a skinned model longer than 256 voxels builds, poses and draws its far
/// end where it lies** (the first skinned chain past the old 8-bit limit: the Veilhound's finest
/// box is 282 long). The synthetic cylinder, 0.3 m at 128 voxels a 0.125 m world voxel, is 307
/// voxels long; its second bone turned a quarter turn about the joint stands its far half up.
/// Every far-end face (voxel x 256 and on) is drawn where the CPU skinning reference
/// (`fine_skin::face_corners`) puts it: up, posed; along x, at rest, where the bent picture
/// leaves the place empty. Under 8 bits a coordinate those faces would wrap to the root's end.
#[test]
fn a_skinned_model_longer_than_256_voxels_draws_its_posed_far_end_where_it_lies() {
    use crate::frig::{IDENTITY, bending_cylinder, rows_of, turn_about_z};
    use super::{FineScene, FineInstance, FinePlace};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let (radius, half) = (0.02f32, 0.15f32);
    let arm = bending_cylinder(radius, half, 0.02, std::f32::consts::FRAC_PI_2, 12, 0.005);
    let model = crate::fine_skin::model("long", &arm, 0.125, 128, 1).unwrap();
    let level = &model.levels[0];
    assert!(level.dims[0] > 256, "the finest box is {:?}", level.dims);
    let far: Vec<usize> = (0..level.faces.len()).filter(|&i| crate::fine::word_voxel(level.faces[i][0])[0] >= 256).collect();
    assert!(far.len() >= 40, "far-end faces: {}", far.len());
    // Heading a quarter turn lays the model's x along the world's +x (y up, z along +z).
    let at = [10.0f32, 5.0, 6.0];
    let view = CoreCamera::framing([at[0] + 1.6, at[1] + 0.8, at[2]], 20.0, 25.0, 35.0, 3.6, PIC).view(PIC);
    let bent = vec![IDENTITY, rows_of(&turn_about_z(std::f32::consts::FRAC_PI_2, [half, radius, 0.0]), 0.125)];
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model.clone()], ..Default::default() })).unwrap();
    let posed = FinePlace::Posed { pos: at, heading: std::f32::consts::FRAC_PI_2, first: 0, count: 2 };
    core.set_fine_instances(vec![FineInstance { key: 1, model: 0, place: posed }], crate::fine::LodLook::default(), Some(0));
    let mut shot = |rows: Vec<crate::frig::Rows>| {
        core.set_fine_poses(rows);
        rig.shot(&mut core, &view, CoreLook::default()).rgba
    };
    let (rest, up) = (shot(vec![IDENTITY; 2]), shot(bent.clone()));
    core.set_fine_instances(Vec::new(), crate::fine::LodLook::default(), Some(0));
    let empty = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    // The pixel each far face's middle lands on, posed by `rows`.
    let pixels = |rows: &[crate::frig::Rows]| -> Vec<usize> {
        far.iter()
            .filter_map(|&i| {
                let (c, _) = crate::fine_skin::face_corners(level, i, rows);
                let m: [f32; 3] = std::array::from_fn(|k| at[k] + 0.25 * (c[0][k] + c[1][k] + c[2][k] + c[3][k]));
                let p = view.project(m, PIC)?;
                let (x, y) = (p[0].floor() as i64, p[1].floor() as i64);
                ((0..i64::from(PIC.0)).contains(&x) && (0..i64::from(PIC.1)).contains(&y)).then(|| (y as usize) * PIC.0 as usize + x as usize)
            })
            .collect()
    };
    let drawn = |rgba: &[u8], p: usize| rgba[4 * p..4 * p + 4] != empty[4 * p..4 * p + 4];
    let (up_at, rest_at) = (pixels(&bent), pixels(&[]));
    assert!(up_at.len() * 10 >= far.len() * 9 && rest_at.len() * 10 >= far.len() * 9, "the far end in the picture: {} posed, {} at rest of {}", up_at.len(), rest_at.len(), far.len());
    let share = |rgba: &[u8], ps: &[usize], want: bool| ps.iter().filter(|&&p| drawn(rgba, p) == want).count() as f32 / ps.len() as f32;
    assert!(share(&up, &up_at, true) >= 0.95, "posed: {:.2} of the far end's places drawn", share(&up, &up_at, true));
    assert!(share(&rest, &rest_at, true) >= 0.95, "at rest: {:.2} of the far end's places drawn", share(&rest, &rest_at, true));
    assert!(share(&up, &rest_at, false) >= 0.9, "posed: {:.2} of the rest far end's places left empty", share(&up, &rest_at, false));
    rig.no_errors();
}

/// COVER-WIRE: models put in place (one replaced by a larger one, one added) draw exactly
/// what a whole list holding them draws; PIC-FINE: a put past the pass's room grows the
/// buffers on the device and still draws what the whole list draws.
#[test]
fn fine_models_put_in_place_draw_as_the_whole_list_would() {
    use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
    use super::{FineScene, FineInstance, FinePlace};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    // `n` cubes along x, a voxel apart (each its own six faces).
    let row = |rgb: [f32; 3], n: i32| Model::build(&ModelSpec { name: "row".into(), finest: 1.0,
        anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..n).map(|x| ([2 * x, 0, 0], 0, 0))),
        vec![Colour { base: rgb, emit: None }]).unwrap();
    let (red, blue, green) = (row([1.0, 0.0, 0.0], 1), row([0.0, 0.0, 1.0], 2), row([0.0, 1.0, 0.0], 1));
    let at = |key: u64, model: usize, z: f32| FineInstance { key, model, place: FinePlace::Free { pos: [12.0, 5.0, z], heading: 0.0 } };
    let both = vec![at(1, 0, 5.0), at(2, 1, 7.0)];
    let look = crate::fine::LodLook::default();
    let view = CoreCamera::framing([12.0, 5.0, 6.0], 20.0, 25.0, 35.0, 20.0, PIC).view(PIC);

    let mut whole = rig.core();
    whole.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![blue.clone(), green.clone()], ..Default::default() })).unwrap();
    whole.set_fine_instances(both.clone(), look, Some(0));
    let want = rig.shot(&mut whole, &view, CoreLook::default()).rgba;

    let mut put = rig.core();
    put.set_fine(&rig.gpu, &rig.r, Some(FineScene::default())).unwrap();
    put.set_fine_models_with_room(&rig.gpu, vec![red.clone()], 4096).unwrap();
    put.set_fine_instances(vec![at(1, 0, 5.0)], look, Some(0));
    let first = rig.shot(&mut put, &view, CoreLook::default()).rgba;
    assert_ne!(first, want, "the red model draws otherwise");
    assert!(put.put_fine_model(&rig.gpu, 0, blue.clone()).unwrap(), "a larger model goes into the room");
    assert!(put.put_fine_model(&rig.gpu, 1, green.clone()).unwrap(), "an added model goes into the room");
    put.set_fine_instances(both, look, Some(0));
    assert_eq!(put.fine_models().unwrap(), &[blue.clone(), green.clone()][..]);
    let got = rig.shot(&mut put, &view, CoreLook::default()).rgba;
    assert!(got == want, "put in place: the picture of the whole list");

    let long = row([1.0, 1.0, 1.0], 120);
    assert!(long.levels[0].bytes() > 4096);
    assert!(put.put_fine_model(&rig.gpu, 1, long.clone()).unwrap(), "past the room: the buffers grow");
    assert_eq!(put.fine_models().unwrap(), &[blue.clone(), long.clone()][..]);
    let mut grown = rig.core();
    grown.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![blue, long], ..Default::default() })).unwrap();
    grown.set_fine_instances(vec![at(1, 0, 5.0), at(2, 1, 7.0)], look, Some(0));
    let want = rig.shot(&mut grown, &view, CoreLook::default()).rgba;
    assert!(rig.shot(&mut put, &view, CoreLook::default()).rgba == want, "grown: the whole list's picture");
    rig.no_errors();
}

/// DRONE-THIRD: a model's palette rows put in place (the drone's face) draw exactly what a
/// whole list with those colours draws, and the pass's model takes them; rows past its palette
/// are refused and change nothing.
#[test]
fn fine_colours_put_in_place_draw_as_the_whole_list_would() {
    use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
    use super::{FineScene, FineInstance, FinePlace};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    // Three cubes coloured by row 1 of two.
    let row = |second: [f32; 3]| Model::build(&ModelSpec { name: "row".into(), finest: 1.0,
        anchor: [0.0; 3], levels: 1, fill: Fill::Ball, rigged: false },
        Grid::from_cells((0..3).map(|x| ([2 * x, 0, 0], 1, 0))),
        vec![Colour { base: [1.0, 0.0, 0.0], emit: None }, Colour { base: second, emit: None }]).unwrap();
    let (blue, green) = (row([0.0, 0.0, 1.0]), row([0.0, 1.0, 0.0]));
    let at = vec![FineInstance { key: 1, model: 0, place: FinePlace::Free { pos: [12.0, 5.0, 6.0], heading: 0.0 } }];
    let look = crate::fine::LodLook::default();
    let view = CoreCamera::framing([12.0, 5.0, 6.0], 20.0, 25.0, 35.0, 20.0, PIC).view(PIC);

    let mut whole = rig.core();
    whole.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![green.clone()], ..Default::default() })).unwrap();
    whole.set_fine_instances(at.clone(), look, Some(0));
    let want = rig.shot(&mut whole, &view, CoreLook::default()).rgba;

    let mut put = rig.core();
    put.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![blue.clone()], ..Default::default() })).unwrap();
    put.set_fine_instances(at, look, Some(0));
    let first = rig.shot(&mut put, &view, CoreLook::default()).rgba;
    assert_ne!(first, want, "blue draws otherwise");
    assert!(!put.put_fine_colours(&rig.gpu, 0, 1, &green.palette), "two rows from row 1 pass a palette of two");
    assert!(!put.put_fine_colours(&rig.gpu, 1, 0, &green.palette[1..]), "no model 1");
    assert_eq!(put.fine_models().unwrap(), &[blue][..], "a refusal changes nothing");
    assert!(put.put_fine_colours(&rig.gpu, 0, 1, &green.palette[1..]));
    assert_eq!(put.fine_models().unwrap(), &[green][..], "the pass's model takes the rows");
    assert!(rig.shot(&mut put, &view, CoreLook::default()).rgba == want, "the picture of the whole list");
    rig.no_errors();
}

/// COVER-WIRE-TESTS (independent): fine models of `n` cubes two voxels apart in rows of
/// four, two levels, coloured from `rgb` (alternating when given two), and the pictures of a
/// pass at every forced level.
mod cover_put_indep {
    use super::*;
    use crate::fine::{Colour, Fill, Grid, Model, ModelSpec};
    use super::super::{FineInstance, FinePlace, FineScene};

    pub(super) fn block(rgb: &[[f32; 3]], n: i32) -> Model {
        let k = rgb.len() as i32;
        Model::build(&ModelSpec { name: "block".into(), finest: 1.0, anchor: [0.0; 3], levels: 2, fill: Fill::Ball, rigged: false },
            Grid::from_cells((0..n).map(|i| ([2 * (i % 4), 0, 2 * (i / 4)], (i % k) as u16, 0))),
            rgb.iter().map(|&base| Colour { base, emit: None }).collect()).unwrap()
    }

    pub(super) fn at(i: usize) -> FineInstance {
        FineInstance { key: 100 + i as u64, model: i, place: FinePlace::Free { pos: [6.0 + 3.0 * i as f32, 5.0, 4.0 + (i % 2) as f32 * 3.0], heading: 0.0 } }
    }

    fn view() -> CoreView {
        CoreCamera::framing([12.0, 5.0, 6.0], 20.0, 25.0, 35.0, 20.0, PIC).view(PIC)
    }

    /// The pass's picture at each forced level, every model of `n` drawn once.
    pub(super) fn shots(rig: &Rig, core: &mut RenderCore, n: usize) -> Vec<Vec<u8>> {
        [Some(0), Some(1)].into_iter().map(|level| {
            core.set_fine_instances((0..n).map(at).collect(), crate::fine::LodLook::default(), level);
            rig.shot(core, &view(), CoreLook::default()).rgba
        }).collect()
    }

    /// A fresh pass holding `models` uploaded whole, as from scratch.
    pub(super) fn whole(rig: &Rig, models: &[Model]) -> Vec<Vec<u8>> {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.to_vec(), ..Default::default() })).unwrap();
        shots(rig, &mut core, models.len())
    }
}

/// COVER-WIRE-TESTS: a smaller model put over a larger one in its own slots draws exactly
/// as a whole list holding the smaller would at both levels (no tail of the old model's
/// faces or colours), and the larger put back into those slots draws as the first list.
#[test]
fn a_smaller_model_put_in_place_and_the_larger_put_back_draw_as_whole_lists_would() {
    use cover_put_indep::{block, shots, whole};
    use super::FineScene;
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let big = block(&[[1.0, 0.0, 0.0], [1.0, 1.0, 0.0]], 8);
    let small = block(&[[0.0, 0.0, 1.0]], 2);
    let other = block(&[[0.0, 1.0, 0.0]], 3);
    let first = whole(&rig, &[big.clone(), other.clone()]);
    let swapped = whole(&rig, &[small.clone(), other.clone()]);
    assert_ne!(first, swapped, "the fixture's two lists draw differently");

    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene::default())).unwrap();
    core.set_fine_models_with_room(&rig.gpu, vec![big.clone(), other.clone()], 4096).unwrap();
    assert!(shots(&rig, &mut core, 2) == first, "set with room: the whole list's picture");
    assert!(core.put_fine_model(&rig.gpu, 0, small.clone()).unwrap(), "a smaller model fits its own slots");
    assert!(shots(&rig, &mut core, 2) == swapped, "the smaller put in place draws as the whole list of it");
    assert!(core.put_fine_model(&rig.gpu, 0, big.clone()).unwrap(), "the larger fits the slots it held");
    assert!(shots(&rig, &mut core, 2) == first, "put back: the first list's picture");
    assert_eq!(core.fine_models().unwrap(), &[big, other][..]);
    rig.no_errors();
}

/// COVER-WIRE-TESTS, PIC-FINE: models added past the last are all taken, the room growing on
/// the device once they pass it, and the list draws exactly as the same list uploaded from
/// scratch; a model replaced by a larger one after that moves into freed or grown slots and
/// the others keep their pictures.
#[test]
fn past_the_room_the_buffers_grow_and_draw_as_a_fresh_upload() {
    use cover_put_indep::{block, shots, whole};
    use super::FineScene;
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let colours = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 1.0], [1.0, 0.0, 1.0]];
    let models: Vec<_> = colours.iter().map(|&c| block(&[c], 16)).collect();
    let each: usize = models[1].levels.iter().map(|l| l.bytes()).sum();
    // Room for two added models' faces (and the palette's share of it for more colours).
    let room = 2 * each as u64 + each as u64 / 2;

    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene::default())).unwrap();
    core.set_fine_models_with_room(&rig.gpu, vec![models[0].clone()], room).unwrap();
    for (i, m) in models.iter().enumerate().skip(1) {
        assert!(core.put_fine_model(&rig.gpu, i, m.clone()).unwrap(), "model {i} taken");
    }
    assert_eq!(core.fine_models().unwrap(), &models[..]);
    assert!(shots(&rig, &mut core, models.len()) == whole(&rig, &models), "past the room: the fresh upload's picture");
    // The first replaced by one twice its size: the rest keep their faces and colours.
    let mut list = models.clone();
    list[0] = block(&[[1.0, 1.0, 1.0], [0.5, 0.5, 0.5]], 32);
    assert!(core.put_fine_model(&rig.gpu, 0, list[0].clone()).unwrap(), "the larger model taken");
    assert!(shots(&rig, &mut core, list.len()) == whole(&rig, &list), "replaced: the fresh upload's picture");
    rig.no_errors();
}

/// PIC-FINE: the fine pass's multi-draws (a run of unskinned draws one indirect draw, its
/// entries named by its first instance, its faces by its base vertex) draw exactly what a
/// direct draw each draws, at both levels, in fewer calls.
#[test]
fn fine_multi_draws_draw_what_direct_draws_draw() {
    use cover_put_indep::{block, shots};
    use super::FineScene;
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let models: Vec<_> = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]].iter()
        .map(|&c| block(&[c, [1.0, 1.0, 1.0]], 12)).collect();
    let mut core = rig.core();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: models.clone(), ..Default::default() })).unwrap();
    assert!(core.fine.as_ref().unwrap().indirect, "the device takes an indirect first instance");
    let multi = shots(&rig, &mut core, models.len());
    let s = core.fine_stats().unwrap();
    assert!(s.draws >= 3 && s.calls < s.draws, "three models' draws in fewer calls ({} draws, {} calls)", s.draws, s.calls);
    core.fine.as_mut().unwrap().indirect = false;
    let direct = shots(&rig, &mut core, models.len());
    assert!(core.fine_stats().unwrap().calls >= s.draws, "direct: a call a draw at least");
    assert!(multi == direct, "the multi-draws' pictures are the direct draws'");
    rig.no_errors();
}

/// PIC-FINE: layered meadow instances (the cover bricks) on ground tiles out of view are passed
/// over without changing what a frame draws: the same instances, entries, draws and picks, and
/// the same picture, as testing each one; some are passed over, and none in view.
#[test]
fn meadow_tiles_out_of_view_pass_over_only_what_is_out_of_view() {
    use cover_put_indep::block;
    use super::{FineInstance, FinePlace, FineScene};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let model = block(&[[0.2, 0.8, 0.3], [0.6, 0.9, 0.2]], 6);
    let mut instances = Vec::new();
    for x in (0..W).step_by(4) {
        for z in (0..D).step_by(4) {
            instances.push(FineInstance { key: 1000 + u64::from(x * 100 + z), model: 0,
                place: FinePlace::Meadow { pos: [x as f32, 4.0, z as f32], layered: true, still: true } });
        }
    }
    // A view of a corner of the world, so tiles fall out of it.
    let view = CoreCamera::framing([6.0, 4.0, 5.0], 0.0, 80.0, 35.0, 8.0, PIC).view(PIC);
    let run = |tiles: bool| {
        let mut core = rig.core();
        core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model.clone()], ..Default::default() })).unwrap();
        let f = core.fine.as_mut().unwrap();
        f.tiles = tiles;
        f.tile = 4.0;
        core.set_fine_instances(instances.clone(), crate::fine::LodLook::default(), None);
        // Two frames: the first makes every instance's swap; the second may pass them over.
        rig.shot(&mut core, &view, CoreLook::default());
        let pic = rig.shot(&mut core, &view, CoreLook::default()).rgba;
        let f = core.fine.as_ref().unwrap();
        (pic, f.stats, f.picks.clone())
    };
    let (each_pic, each, each_picks) = run(false);
    let (tile_pic, tiled, tile_picks) = run(true);
    assert!(each.instances > 0 && each.instances < instances.len() as u32, "some in view, some not ({} of {})", each.instances, instances.len());
    assert_eq!(each.passed, 0);
    assert!(tiled.passed > 0, "tiles out of view passed over");
    assert!(tiled.passed + tiled.instances <= instances.len() as u32);
    assert_eq!(super::fine::FineStats { passed: 0, upload_bytes: 0, ..tiled }, super::fine::FineStats { upload_bytes: 0, ..each });
    assert_eq!(tile_picks, each_picks);
    assert!(tile_pic == each_pic, "the same picture");
    rig.no_errors();
}

/// FINE-RIG Arm SKIN: a skinned model posed by its rest rows draws what it draws unposed (its
/// rest model), and turning one bone changes the picture.
#[test]
fn a_skinned_fine_model_at_rest_draws_its_rest_model_and_a_bent_bone_moves_it() {
    use crate::frig::{IDENTITY, bending_cylinder, rows_of, turn_about_z};
    use super::{FineScene, FineInstance, FinePlace};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let at = [10.0, 5.0, 6.0];
    let view = CoreCamera::framing([12.0, 5.5, 6.0], 20.0, 25.0, 35.0, 12.0, PIC).view(PIC);
    let arm = bending_cylinder(0.06, 0.25, 0.06, std::f32::consts::FRAC_PI_2, 24, 0.02);
    let model = crate::fine_skin::model("cylinder", &arm, 0.125, 8, 1).unwrap();
    let look = crate::fine::LodLook::default();
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model], ..Default::default() })).unwrap();
    core.set_fine_instances(vec![FineInstance { key: 1, model: 0, place: FinePlace::Free { pos: at, heading: std::f32::consts::FRAC_PI_2 } }], look, Some(0));
    let free = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    let posed = FinePlace::Posed { pos: at, heading: std::f32::consts::FRAC_PI_2, first: 0, count: 2 };
    core.set_fine_instances(vec![FineInstance { key: 1, model: 0, place: posed }], look, Some(0));
    core.set_fine_poses(vec![IDENTITY; 2]);
    let rest = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    assert_eq!(core.fine_stats().unwrap().bones, 2);
    // The weights' bytes sum to 255/255, a float's last bit off 1: an edge pixel may flip.
    let differ = |a: &[u8], b: &[u8]| a.chunks(4).zip(b.chunks(4)).filter(|(x, y)| x != y).count();
    let n = (PIC.0 * PIC.1) as usize;
    assert!(differ(&free, &rest) * 200 <= n, "{} of {n} pixels differ at rest", differ(&free, &rest));
    let pivot = [0.25, 0.06, 0.0];
    core.set_fine_poses(vec![IDENTITY, rows_of(&turn_about_z(std::f32::consts::FRAC_PI_2, pivot), 0.125)]);
    let bent = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    assert!(differ(&rest, &bent) * 200 > n, "turning the second bone moved {} of {n} pixels", differ(&rest, &bent));
    rig.no_errors();
}

/// FINE-RIG Arm LIVE: with a rig, the style LIVE draws the rig's posed instance by its mesh
/// voxelised on the device (no SKIN entry), SKIN by its chain (LIVE not built until asked), and
/// a switch with a fade draws both styles while it runs.
#[test]
fn the_live_style_draws_the_rig_by_its_mesh_and_skin_by_its_chain() {
    use crate::fine::{FineStyle, LodLook};
    use crate::frig::{IDENTITY, bending_cylinder};
    use super::{FineInstance, FineLive, FinePlace, FineScene};
    let Some(mut rig) = rig() else { return };
    rig.load(&Scene::empty());
    let mut core = rig.core();
    let at = [10.0, 5.0, 6.0];
    let view = CoreCamera::framing([12.0, 5.5, 6.0], 20.0, 25.0, 35.0, 12.0, PIC).view(PIC);
    let arm = std::sync::Arc::new(bending_cylinder(0.06, 0.25, 0.06, std::f32::consts::FRAC_PI_2, 24, 0.02));
    let model = crate::fine_skin::model("cylinder", &arm, 0.125, 8, 1).unwrap();
    let live = FineLive { model: 0, rig: arm.clone(), unit_m: 0.125 };
    core.set_fine(&rig.gpu, &rig.r, Some(FineScene { models: vec![model], live: Some(live), ..Default::default() })).unwrap();
    let posed = vec![FineInstance { key: 1, model: 0, place: FinePlace::Posed { pos: at, heading: std::f32::consts::FRAC_PI_2, first: 0, count: 2 } }];
    let at_once = LodLook { fade_s: 0.0, ..LodLook::default() };
    core.set_fine_instances(posed.clone(), at_once, Some(0));
    core.set_fine_poses(vec![IDENTITY; 2]);
    let skin = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    let st = core.fine_stats().unwrap();
    assert!(st.entries > 0 && st.live == 0, "{st:?}");
    assert!(core.fine_live_stats().is_none(), "LIVE is not built while nothing asks for it");
    core.set_fine_style(FineStyle::Live);
    let live = rig.shot(&mut core, &view, CoreLook::default()).rgba;
    let st = core.fine_stats().unwrap();
    assert_eq!((st.instances, st.live, st.entries), (1, 1, 0), "{st:?}");
    assert_eq!(core.fine_live_stats().unwrap().jobs, 1);
    assert!(core.fine_live_counts(&rig.gpu).unwrap().unwrap().faces > 0);
    assert_ne!(skin, live, "the mesh draws");
    // Back to SKIN over a long fade: both styles draw, into the two layers.
    core.set_fine_instances(posed, LodLook { fade_s: 10.0, ..LodLook::default() }, Some(0));
    core.set_fine_style(FineStyle::Skin);
    core.set_fine_clock(1.0);
    let _ = rig.shot(&mut core, &view, CoreLook::default());
    let st = core.fine_stats().unwrap();
    assert_eq!((st.style_fading, st.fading, st.live), (1, 1, 1), "{st:?}");
    assert!(st.entries > 0);
    rig.no_errors();
}
mod torus_haze;

// LIVE-TESTS: the fine pass's style switch (SKIN <-> LIVE) on the device.
mod fine_style;
// PAL-LIMIT: a model list whose palettes pass 2^20 rows goes up and draws.
mod fine_pal_limit;

// FINE-PREP: the fine pass's frame kept while nothing it is made from changes.
mod fine_prep;
// FINE-BOOKS: a frame recorded and installed whole is the frame written as it goes.
mod fine_books;
// FINE-BOOKS-TESTS: the independent pass: recorded and split frames through remakes and LIVE.
mod fine_books_indep;
// FINE-MOVE: the cover walk, its kept rows and its helpers.
mod fine_move;
// COVER-GUARD: a guarded static list's cover bricks drawn across its guard draw the exact
// lists' pictures.
mod fine_cover_guard;
// FINE-TESTS: an independent pass over the fine pass's kept frames.
mod fine_prep_indep;
// MOVE-TESTS: an independent pass over the kept cover rows, the helpers, the cap and the upload.
mod fine_move_indep;

// FINE-DIRS: the fine pass's cull by direction draws the same picture.
mod fine_dirs;
// DIRS-TESTS: an independent pass over the cull by direction (posed and skinned figures, the
// sun map on every path, a put unsorted model, the FIGURE-WHY split probe).
mod fine_dirs_indep;
// TRI-WHY: a counted frame's census of the fine entries, the wholly hidden among them.
mod fine_census;
// CULL-SIZE: the census's practical cull tests and the oracle on blocks with known answers.
mod fine_cull_size;

// MODELS-SHADOW: the fine models' sun map and the hidden cells on the device.
mod fine_shadow;
// MODELS-SHADOW-TESTS: an independent pass over the fine sun shadow and the hidden cells.
mod fine_shadow_independent;
// FAR-TESTS: `light.fine_sun` draws the march picture without a traced sun, and agrees with it
// on a fine model in a wall's shadow under the hardware sun.
mod far_sun_indep;
// PICK-GROUND: a pick on a fine model that follows no figure answers the ground under it.
mod pick_ground;
// SUN-MAP-OUT-TESTS: the sun's march skipping empty bricks answers what a walk of every cell does.
mod skip_march;
// STEP3-LIGHT-TESTS: the plant light pages against the stamped volume.
mod plant_light_independent;

mod w5_independent;

// VRAM-TESTS: the job room, the motion switch and the labels, checked independently.
mod vram_independent;

mod shadow_off_audit;

// NIGHT-LIGHT-TESTS: the night's sky light on the drawn picture, checked independently.
mod night_light_independent;

// FINE-PLANTS-TESTS: the plant slots give their room back on the device, checked independently.
mod fine_plants_indep;

// VIEW-DISTANCE: the view a fixed distance in metres; laps, the particle loop.
mod view_distance;

// VIEW-DISTANCE-TESTS: the drawn copies against a point-sampled oracle, checked independently.
mod view_distance_indep;
