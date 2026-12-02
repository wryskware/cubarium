//! CAM-COLLIDE through the hosted wheel and the pick map, with no device: the delivered
//! picture's camera (`wheel_shown`), what its middle shows (`wheel_seen`) and the pick map are
//! put in place as a renderer would leave them. The world is flat ground whose solid cells fill
//! levels 0..=7 (top face y = 8), so the eye's clearance `C` holds it at y >= 8 + C.
use super::free_cam::Wraps;
use super::free_cam::clear::{EYE_CLEARANCE as C, EyeTerrain};
use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::ZOOM_MIN;

const SIZE: (u32, u32) = (800, 600);
const N: u32 = 64;
const TOP: f32 = 8.0;
const FRAME: f32 = 1.0 / 60.0;

fn host_over(cam: CoreCamera, solid: Vec<u64>, height: u32, torus: bool) -> Hosted {
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions {
        config: root.join("config/desktop/terrarium.toml"),
        root,
        screen: SIZE,
        fps: 30.0,
        highlight_mix: 0.0,
    })
    .expect("host");
    host.set_free(true);
    host.with_free(|fs| fs.rig = Some(FreeRig::new(cam)));
    let config = cubarium_voxel::Config { width: N, depth: N, height, ..Default::default() };
    let projection = Projection::new(30.0, 2, 0, &config).unwrap();
    let map = PickMap::new(&projection, Arc::new(solid), &[], 0).wrapping_z(torus);
    *host.shared.pick.lock().unwrap() = Some(Arc::new(map));
    host
}

fn flat_host(cam: CoreCamera) -> Hosted {
    let mut solid = vec![0u64; 32 * 64];
    solid[..8 * 64].fill(u64::MAX);
    host_over(cam, solid, 32, true)
}

fn rig(host: &Hosted) -> FreeRig {
    let mut out = None;
    host.with_free(|fs| out = fs.rig);
    out.expect("rig")
}

/// Wheel `notches` times, each on the picture then shown (its middle showing a plant `plant`
/// voxels in front of the eye, if any), easing a frame and the rest of the way after.
fn wheel_in(host: &Hosted, notches: usize, plant: Option<Vec3Plant>) {
    for _ in 0..notches {
        let c = rig(host).current;
        *host.shared.wheel_shown.lock().unwrap() = Some((c, SIZE));
        *host.shared.wheel_seen.lock().unwrap() = plant.as_ref().map(|p| p.depth_from(&c));
        host.free_wheel_zoom(0.8);
        host.with_free(|fs| { fs.rig.as_mut().unwrap().advance(FRAME, Wraps::of(N, N, true)); });
    }
    for _ in 0..600 {
        host.with_free(|fs| { fs.rig.as_mut().unwrap().advance(FRAME, Wraps::of(N, N, true)); });
    }
}

/// A plant's top face, `y`, under the picture's middle (a level surface the middle ray meets).
struct Vec3Plant {
    y: f32,
}

impl Vec3Plant {
    fn depth_from(&self, c: &CoreCamera) -> f32 {
        let (f, _, _) = c.basis();
        (self.y - c.eye()[1]) / f[1]
    }
}

#[test]
fn free_cam_clear_the_wheel_at_a_low_tilt_stops_where_the_eye_is_the_clearance_over_the_ground() {
    // Hand-worked: at tilt p the middle ray from the eye falls 1 for every 1/sin p along it, so
    // the eye can come along it to height 8 + C, (eye - 8 - C) / sin p short of where it started.
    for pitch in [12.0f32, 35.0, 70.0] {
        let cam = CoreCamera::perspective([20.0, 26.0, 30.0], 0.0, pitch, free_cam::FOV_Y_DEG, 80.0);
        let host = flat_host(cam);
        wheel_in(&host, 120, None);
        let r = rig(&host);
        let e = r.current.eye();
        assert!((e[1] - (TOP + C)).abs() < 0.02, "pitch {pitch}: the eye ends {} over the ground, not C", e[1] - TOP);
        let ground_dist = (e[1] - TOP) / pitch.to_radians().sin();
        assert!((r.target.zoom - ground_dist).abs() < 0.05, "pitch {pitch}: the closest zoom {} is the eye's way to the ground {ground_dist}", r.target.zoom);
        assert!(r.target.zoom >= ZOOM_MIN);
    }
}

#[test]
fn free_cam_clear_the_wheel_aimed_at_a_plant_stops_zoom_min_short_of_it() {
    // Straight down at a plant whose top is 6 over the ground: the wheel stops ZOOM_MIN short of
    // the plant (the plant itself would let the eye through; the ground, 4 under it, does not
    // come into it: the eye ends 10 over the ground).
    let cam = CoreCamera::perspective([20.0, 8.0, 30.0], 0.0, 90.0, free_cam::FOV_Y_DEG, 60.0);
    let host = flat_host(cam);
    wheel_in(&host, 120, Some(Vec3Plant { y: 14.0 }));
    let e = rig(&host).current.eye();
    assert!((e[1] - (14.0 + ZOOM_MIN)).abs() < 0.02, "the eye ends at {e:?}, not ZOOM_MIN over the plant's top at 14");
    // The same with the hook off (terrain alone, as before CAM-COLLIDE): down to the ground's C.
    let host = flat_host(cam);
    host.free_set_wheel_sees(false);
    wheel_in(&host, 120, Some(Vec3Plant { y: 14.0 }));
    let e = rig(&host).current.eye();
    assert!((e[1] - (TOP + C)).abs() < 0.02, "terrain only: {e:?}");
}

#[test]
fn free_cam_clear_the_pick_map_finds_solid_cells_as_one_by_one_does_on_rings_and_tori() {
    let (w, h, d) = (N as i32, 20i32, N as i32);
    let mut seed = 99u64;
    let mut next = move || {
        seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
        seed ^ (seed >> 29)
    };
    // Sparse: each cell solid with chance 1 in 128 (seven random words and-ed), so a box of a
    // hundred-odd cells holds terrain about as often as not.
    let solid: Vec<u64> = (0..(w * h * d) as usize / 64).map(|_| (0..7).fold(u64::MAX, |m, _| m & next())).collect();
    let cam = CoreCamera::perspective([0.0; 3], 0.0, 45.0, free_cam::FOV_Y_DEG, 10.0);
    for torus in [false, true] {
        let host = host_over(cam, solid.clone(), h as u32, torus);
        let map = host.shared.pick.lock().unwrap().clone().unwrap();
        let mut boxes = 0;
        for i in 0..3000 {
            let mut r = |n: i32| (next() % n as u64) as i32;
            let lo = [r(3 * w) - w, r(h + 8) - 4, r(3 * d) - d];
            let size = [1 + r(if i % 50 == 0 { 2 * w } else { 10 }), 1 + r(10), 1 + r(if i % 70 == 0 { 2 * d } else { 10 })];
            let hi = [lo[0] + size[0] - 1, lo[1] + size[1] - 1, lo[2] + size[2] - 1];
            let mut want = false;
            for x in lo[0]..=hi[0] {
                for y in lo[1]..=hi[1] {
                    for z in lo[2]..=hi[2] {
                        want |= map.solid_at(x, y, z);
                    }
                }
            }
            assert_eq!(map.any_solid(lo, hi), want, "torus {torus}: cells {lo:?}..={hi:?}");
            boxes += usize::from(want);
        }
        assert!(boxes > 300 && boxes < 2700, "fixture: a mix of boxes with and without terrain ({boxes})");
    }
}
