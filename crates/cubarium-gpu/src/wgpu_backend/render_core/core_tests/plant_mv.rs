//! PLANT-MV: under Smooth through FSR with object motion, the plant shade writes each plant
//! pixel's motion (last picture's place less this picture's, centred UV) into the velocity
//! target the FSR inputs pass reads. Expectations are the sway's change projected on the CPU
//! from the camera module (the tips set by hand), and the inputs pass's own camera motion.
#![forbid(unsafe_code)]

use super::*;
use super::life_feed::instance;
use super::temporal::SETTINGS;
use crate::plants::PlantMotion;
use crate::wgpu_backend::life_feed::{KeyLayout, LifeDraw, LifeFeed, LifeTiming, LifeWind, ShapeCell, ShapeLib};
use crate::wgpu_backend::render_core::{Primary, camera::transform, temporal::{FsrSettings, Settings}};

const NO_VELOCITY: u32 = u32::MAX;
const CLOCK: f32 = 30.0;
const AT: (u32, u32, u32) = (20, 2, 12);

/// A trunk 3 tall under a 3 x 3 crown, so the cells have different shares of the sway.
fn shape() -> Vec<ShapeCell> {
    let mut v: Vec<ShapeCell> = (0..3).map(|dy| ShapeCell { offset: [0, dy, 0], tag: 0x00, material: 1, rank: 0 }).collect();
    for dx in -1..=1 {
        for dz in -1..=1 {
            v.push(ShapeCell { offset: [dx, 3, dz], tag: 0x10, material: 2, rank: 0 });
        }
    }
    v
}

fn fsr(object_motion: bool) -> FsrSettings {
    FsrSettings { sharpness: 0., reactive: 0.9, meters_per_voxel: 0.125, object_motion }
}

fn smooth(ratio: f32, fsr: Option<FsrSettings>) -> CoreLook {
    CoreLook { primary: Primary::Mesh { samples: 1 }, aa: Antialias::None, water: false, life: true,
        temporal: Some(Settings { render_ratio: ratio, ..SETTINGS }), fsr, ..CoreLook::default() }
}

fn f16(h: u16) -> f32 {
    let sign = if h & 0x8000 != 0 { -1.0 } else { 1.0 };
    let exp = i32::from((h >> 10) & 31);
    let man = f32::from(h & 1023);
    sign * match exp {
        0 => man * 2f32.powi(-24),
        31 => f32::NAN,
        _ => (1.0 + man / 1024.0) * 2f32.powi(exp - 15),
    }
}

fn unpack(word: u32) -> [f32; 2] {
    [f16(word as u16), f16((word >> 16) as u16)]
}

struct Fixture {
    rig: Rig,
    feed: LifeFeed,
    /// Each drawn cell's place and its share of the sway.
    weights: Vec<([u32; 3], f32)>,
}

impl Fixture {
    fn new() -> Option<Self> {
        let p = VoxelParams { s: 8, plants: Some(PlantMotion { supersample: 2, feed_life: true, ..PlantMotion::default() }), ..params() };
        let mut rig = rig_with_params(p)?;
        rig.load(&Scene::empty().floor());
        let gpu = &rig.gpu;
        let mut lib = ShapeLib::new(KeyLayout { materials: 8, bands: 4, wilt_levels: 5, warm: 7, lip_material: 6 });
        let tree = lib.push(&shape(), 3, None).unwrap();
        let mut feed = LifeFeed::new(gpu, (W, H, D), false, &lib).unwrap();
        feed.set_timing(LifeTiming::default());
        feed.upsert(&[instance(0, tree, AT)]);
        let mut encoder = gpu.encoder("plant motion fixture");
        feed.record_expand(gpu, &mut encoder, None).unwrap();
        gpu.queue.submit([encoder.finish()]);
        let out = feed.read(gpu).unwrap();
        let keys: std::collections::BTreeSet<u32> = out.keys.iter().copied().collect();
        let green = VoxelStyle::new([0.1, 0.8, 0.15], [0.1, 0.8, 0.15], [0.1, 0.8, 0.15]);
        feed.colour_rows(&keys.iter().map(|&k| (k, green)).collect::<Vec<_>>());
        let weights = out.cells.iter().map(|c| {
            ([c[0] & 4095, (c[0] >> 12) & 1023, c[0] >> 22], (c[1] >> 20) as f32 / 4095.0)
        }).collect::<Vec<_>>();
        assert!(weights.iter().any(|w| w.1 > 0.5) && weights.iter().any(|w| w.1 < 0.5), "the cells' shares differ: {weights:?}");
        Some(Self { rig, feed, weights })
    }

    /// A draw of the feed at the fixture's clock, its tips `now` and last picture's `was`.
    fn draw(&mut self, core: &mut RenderCore, now: f32, was: f32) -> LifeDraw {
        let gpu = &self.rig.gpu;
        self.feed.set_previous_tips(true);
        let wind = LifeWind { breeze: crate::plants::Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
        let mut encoder = gpu.encoder("plant motion draw");
        self.feed.record_expand(gpu, &mut encoder, None).unwrap();
        let draw = self.feed.record_draw(gpu, &mut encoder, CLOCK, &wind, &[1.0; 20]).unwrap();
        gpu.queue.submit([encoder.finish()]);
        draw.write_tips(gpu, &[now]);
        draw.write_previous_tips(gpu, &[was]);
        core.set_life_draw(Some(draw.clone()));
        draw
    }

    fn weight(&self, s: [u32; 4]) -> f32 {
        let at = [s[0] & 0xFFF, (s[0] >> 12) & 511, s[0] >> 21];
        self.weights.iter().find(|w| w.0 == at).unwrap_or_else(|| panic!("no drawn cell at {at:?}")).1
    }
}

/// One frame: its surface, its velocity words (scene size), the motion FSR took, the jitter.
struct Frame {
    surface: Vec<[u32; 4]>,
    velocity: Option<Vec<u32>>,
    motion: Vec<[f32; 2]>,
    jitter: [f32; 2],
    scene: (u32, u32),
}

fn frame(rig: &Rig, core: &mut RenderCore, view: &CoreView, look: CoreLook) -> Frame {
    let shot = rig.shot(core, view, look);
    let t = core.temporal.as_ref().expect("a temporal resolve");
    let (velocity, motion) = t.fsr_motion_targets().expect("FSR's resolve");
    let words = |bytes: Vec<u8>| bytemuck::cast_slice::<u8, u32>(&bytes).to_vec();
    let velocity = velocity.map(|v| words(read_raw(&rig.gpu, v, 4)));
    let motion = words(read_raw(&rig.gpu, motion, 4)).into_iter().map(unpack).collect();
    // The scene-sized surface the plant pass wrote (the shot's is the picture's, resampled).
    let targets = core.targets.as_ref().unwrap();
    let surface = bytemuck::cast_slice::<u8, [u32; 4]>(&read_raw(&rig.gpu, &targets.final_surface(false).texture, 16)).to_vec();
    assert_eq!(shot.rgba.len(), (PIC.0 * PIC.1 * 4) as usize);
    Frame { surface, velocity, motion, jitter: t.jitter, scene: targets.size }
}

/// The plant pixels of a frame (kind 2 in the surface).
fn plants(f: &Frame) -> Vec<usize> {
    (0..f.surface.len()).filter(|&i| kind(f.surface[i]) == 2).collect()
}

/// The world point plant pixel `i` shows: the centred ray through its jittered sample at its
/// view depth (the surface's).
fn point(view: &CoreView, f: &Frame, i: usize) -> Vec3 {
    let (x, y) = ((i as u32 % f.scene.0) as f32, (i as u32 / f.scene.0) as f32);
    let q = [(x + 0.5 + f.jitter[0]) * PIC.0 as f32 / f.scene.0 as f32, (y + 0.5 + f.jitter[1]) * PIC.1 as f32 / f.scene.1 as f32];
    let r = &view.rays;
    let o = add(add(r.origin, mul(r.origin_x, q[0])), mul(r.origin_y, q[1]));
    let d = add(add(r.dir, mul(r.dir_x, q[0])), mul(r.dir_y, q[1]));
    let z = f32::from_bits(f.surface[i][2]);
    add(o, mul(d, z / dot(d, view.forward)))
}

/// Point `p`'s place in `view`'s centred picture, UV.
fn uv(view: &CoreView, p: Vec3) -> [f32; 2] {
    let c = transform(&view.view_proj, p, 1.);
    [c[0] / c[3] * 0.5 + 0.5, 0.5 - c[1] / c[3] * 0.5]
}

fn velocity_px(f: &Frame, i: usize) -> [f32; 2] {
    let v = unpack(f.velocity.as_ref().unwrap()[i]);
    [v[0] * f.scene.0 as f32, v[1] * f.scene.1 as f32]
}

/// Held clock and still camera: exactly no motion. Then the tips set by hand (0.1 last
/// picture, 0.4 now), two pictures: each plant pixel's vector is its cell's share of the tip's
/// change, projected, to 0.01 px; and the inputs pass gives FSR that vector. The two pictures
/// are two jitter phases.
fn swayed(fx: &mut Fixture, view: &CoreView, ratio: f32) -> [Frame; 2] {
    let mut core = fx.rig.core();
    let look = smooth(ratio, Some(fsr(true)));
    fx.draw(&mut core, 0.4, 0.4);
    let cold = frame(&fx.rig, &mut core, view, look);
    assert!(cold.velocity.as_ref().unwrap().iter().all(|&w| w == NO_VELOCITY), "{ratio}: a first picture writes no motion");
    let held = frame(&fx.rig, &mut core, view, look);
    let px = plants(&held);
    assert!(px.len() >= 20, "{ratio}: the plant shows ({} pixels)", px.len());
    for (i, &w) in held.velocity.as_ref().unwrap().iter().enumerate() {
        if kind(held.surface[i]) == 2 {
            assert_eq!(w, 0, "{ratio}: pixel {i}: a held plant under a still camera has no motion");
            assert_eq!(held.motion[i], [0.0, 0.0], "{ratio}: pixel {i}: FSR's motion");
        } else {
            assert_eq!(w, NO_VELOCITY, "{ratio}: pixel {i} is no plant's");
        }
    }
    let swayed = [0, 1].map(|k| {
        fx.draw(&mut core, 0.4, 0.1);
        let f = frame(&fx.rig, &mut core, view, look);
        let mut worst = 0.0f32;
        let mut most = 0.0f32;
        for i in plants(&f) {
            let p = point(view, &f, i);
            let w = fx.weight(f.surface[i]);
            let was = uv(view, add(p, [(0.1 - 0.4) * w, 0., 0.]));
            let now = uv(view, p);
            let want = [(was[0] - now[0]) * f.scene.0 as f32, (was[1] - now[1]) * f.scene.1 as f32];
            let got = velocity_px(&f, i);
            worst = worst.max((got[0] - want[0]).abs()).max((got[1] - want[1]).abs());
            most = most.max(want[0].hypot(want[1]));
            assert_eq!(f.motion[i], unpack(f.velocity.as_ref().unwrap()[i]), "{ratio}: pixel {i}: FSR takes the plant's vector");
        }
        assert!(most > 0.3, "{ratio}: the sway moves the plant ({most} px)");
        assert!(worst <= 0.01, "{ratio}, frame {k}: a vector is {worst} px from the projected sway");
        eprintln!("PLANT_MV sway {ratio} frame {k}: {} plant pixels, sway up to {most:.3} px, worst {worst:.5} px", plants(&f).len());
        f
    });
    assert_ne!(swayed[0].jitter, swayed[1].jitter, "{ratio}: two phases");
    fx.rig.no_errors();
    swayed
}

#[test]
fn a_swaying_plant_writes_its_projected_sway_and_a_still_one_nothing() {
    let Some(mut fx) = Fixture::new() else { return };
    let view = CoreCamera::perspective([20.5, 4.0, 12.5], 25., 28., 40., 22.).view(PIC);
    for ratio in [1.0f32, 1.5] {
        swayed(&mut fx, &view, ratio);
    }
}

/// The same sway under two jitter phases gives the same vectors: no jitter in them. Under a
/// parallel camera a sideways move projects to the same picture motion at any depth, so every
/// pixel of the same cell (its share of the sway) has the same vector at either phase, to the
/// f16's rounding.
#[test]
fn the_vectors_carry_no_jitter() {
    let Some(mut fx) = Fixture::new() else { return };
    let view = CoreCamera::orthographic([20.5, 4.0, 12.5], 25., 28., 14.).view(PIC);
    for ratio in [1.0f32, 1.5] {
        let [a, b] = swayed(&mut fx, &view, ratio);
        let mut same = 0;
        let mut worst = 0.0f32;
        for i in plants(&a) {
            for j in plants(&b) {
                if a.surface[i][0] == b.surface[j][0] {
                    let (u, v) = (velocity_px(&a, i), velocity_px(&b, j));
                    worst = worst.max((u[0] - v[0]).abs()).max((u[1] - v[1]).abs());
                    assert!((u[0] - v[0]).abs() <= 0.002 && (u[1] - v[1]).abs() <= 0.002, "{ratio}: pixels {i} and {j}: {u:?} then {v:?}");
                    same += 1;
                }
            }
        }
        assert!(same >= 50, "{ratio}: {same} pairs compared");
        eprintln!("PLANT_MV jitter {ratio}: {same} pairs, jitters {:?} and {:?}, worst {worst:.5} px", a.jitter, b.jitter);
    }
}

/// Plants held, the camera turning: a plant pixel's vector is the camera motion the inputs
/// pass rebuilds from depth for the same pixel without object motion, to 0.05 px.
#[test]
fn camera_motion_alone_agrees_with_the_inputs_pass() {
    let Some(mut fx) = Fixture::new() else { return };
    let cam = CoreCamera::perspective([20.5, 4.0, 12.5], 25., 28., 40., 22.);
    let moved = CoreCamera { yaw_deg: cam.yaw_deg + 4., pitch_deg: cam.pitch_deg + 1., focus: add(cam.focus, [0.3, 0., 0.2]), ..cam };
    let (a, b) = (cam.view(PIC), moved.view(PIC));
    for ratio in [1.0f32, 1.5] {
        let run = |fx: &mut Fixture, objects: bool| {
            let mut core = fx.rig.core();
            fx.draw(&mut core, 0.3, 0.3);
            let look = smooth(ratio, Some(fsr(objects)));
            frame(&fx.rig, &mut core, &a, look);
            frame(&fx.rig, &mut core, &b, look)
        };
        let objects = run(&mut fx, true);
        let camera = run(&mut fx, false);
        assert!(camera.velocity.is_none(), "camera motion makes no velocity target");
        let mut n = 0;
        let mut most = 0.0f32;
        let mut worst = 0.0f32;
        for i in plants(&objects) {
            assert_eq!(objects.surface[i], camera.surface[i], "{ratio}: the same picture");
            let got = velocity_px(&objects, i);
            let want = [camera.motion[i][0] * objects.scene.0 as f32, camera.motion[i][1] * objects.scene.1 as f32];
            assert!((got[0] - want[0]).abs() <= 0.05 && (got[1] - want[1]).abs() <= 0.05,
                "{ratio}: pixel {i}: {got:?} against the inputs pass's {want:?}");
            most = most.max(want[0].hypot(want[1]));
            worst = worst.max((got[0] - want[0]).abs()).max((got[1] - want[1]).abs());
            n += 1;
        }
        assert!(n >= 20 && most > 0.5, "{ratio}: {n} plant pixels, the camera moves them up to {most} px");
        eprintln!("PLANT_MV camera {ratio}: {n} plant pixels, moved up to {most:.3} px, worst {worst:.5} px");
        fx.rig.no_errors();
    }
}
