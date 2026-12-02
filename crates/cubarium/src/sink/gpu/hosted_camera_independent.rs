use super::*;
use cubarium_gpu::wgpu_backend::render_core::camera::{Projection as Lens, Vec3, ZOOM_MAX, ZOOM_MIN};

const SIZE: (u32, u32) = (801, 601);
const PRESS: [f32; 2] = [400.5, 300.5];
const MOVE: [f32; 2] = [475.5, 342.5];
const PICK_PIXEL: (u32, u32) = (400, 300);

fn pixel(camera: CoreCamera, point: Vec3) -> [f32; 2] {
    let p = camera.view(SIZE).project(point, SIZE).expect("point behind the eye");
    [p[0], p[1]]
}

fn assert_pixel(camera: CoreCamera, point: Vec3, expected: [f32; 2]) {
    let actual = pixel(camera, point);
    assert!(
        (actual[0] - expected[0]).abs() < 0.05 && (actual[1] - expected[1]).abs() < 0.05,
        "{camera:?}, {point:?}: expected {expected:?}, projected {actual:?}"
    );
}

fn camera() -> CoreCamera {
    CoreCamera::perspective([32.5, 12.0, 32.5], 0.0, 30.0, 90.0, 16.0)
}

fn host(camera: CoreCamera, ground: bool) -> Hosted {
    let root = crate::manifest_dir().join("../..");
    let host = Hosted::new(HostedOptions {
        config: root.join("config/desktop/terrarium.toml"),
        root,
        screen: SIZE,
        fps: 30.0,
        highlight_mix: 0.0,
    }).expect("host");
    host.set_free(true);
    // Supply the camera and the pick data a renderer would have after its first frame.
    // The presenter has no world to stage or draw, so the test needs no device.
    host.with_free(|state| state.rig = Some(FreeRig::new(camera)));
    if ground {
        let config = cubarium_voxel::Config { width: 64, depth: 64, height: 32, ..Default::default() };
        let projection = Projection::new(30.0, 2, 0, &config).unwrap();
        let mut solid = vec![0; 32 * 64];
        // A full single-cell layer at y=7. Its upper face is y=8.
        solid[7 * 64..8 * 64].fill(u64::MAX);
        let map = PickMap::new(&projection, Arc::new(solid), &[], 0);
        *host.shared.pick.lock().unwrap() = Some(Arc::new(map));
    }
    host
}

fn publish_pick(host: &Hosted, at: (u32, u32), hit: bool) {
    *host.shared.free_pick.lock().unwrap() = Some(FreePick {
        at,
        hit: hit.then_some(SurfaceHit {
            cell: [32, 15, 25],
            face: 1,
            kind: 2,
            material: 0,
            depth: 8.0,
            plant_slot: None,
        }),
        animal: None,
        stand: None,
        cam: camera(),
        size: SIZE,
        tag: 1,
    });
}

fn picked_point() -> Vec3 {
    // The centre ray drops 4 voxels at view depth 8 (pitch 30°).
    [32.5, 16.0, 32.5 - 4.0 * 3.0_f32.sqrt()]
}

fn terrain_at_middle(focus: Vec3) -> Vec3 {
    // A drop of dy on a 30° centre ray travels sqrt(3) * dy in +z.
    [focus[0], 8.0, focus[2] + (focus[1] - 8.0) * 3.0_f32.sqrt()]
}

fn drag(host: &Hosted, point: Vec3) {
    assert_pixel(host.free_camera().unwrap(), point, PRESS);
    host.free_pan_begin((PRESS[0], PRESS[1]));
    host.free_pan_to((MOVE[0], MOVE[1]));
    assert_pixel(host.free_camera().unwrap(), point, MOVE);
    host.free_pan_end();
}

#[test]
fn hosted_drag_uses_the_surface_named_by_the_press_pick() {
    let host = host(camera(), true);
    publish_pick(&host, PICK_PIXEL, true);
    drag(&host, picked_point());
}

#[test]
fn hosted_drag_marches_when_the_pick_is_far_from_the_press() {
    let host = host(camera(), true);
    publish_pick(&host, (PICK_PIXEL.0 + 20, PICK_PIXEL.1), true);
    drag(&host, terrain_at_middle(camera().focus));
}

#[test]
fn hosted_drag_marches_when_the_pick_is_one_pixel_away() {
    let host = host(camera(), true);
    publish_pick(&host, (PICK_PIXEL.0 + 1, PICK_PIXEL.1), true);
    drag(&host, terrain_at_middle(camera().focus));
}

#[test]
fn hosted_drag_respects_sky_and_falls_back_to_the_focus_plane() {
    let sky = host(camera(), true);
    publish_pick(&sky, PICK_PIXEL, false);
    drag(&sky, camera().focus);
    drag(&host(camera(), false), camera().focus);
}

#[test]
fn hosted_sky_drag_grabs_the_plane_in_the_picture_during_easing() {
    let host = host(camera(), true);
    publish_pick(&host, PICK_PIXEL, false);
    // The asked focus is already 8 voxels to the right; the press is on the drawn frame.
    host.free_set_focus([40.5, 12.0, 32.5]);
    host.free_pan_begin((PRESS[0], PRESS[1]));
    host.free_pan_to((MOVE[0], MOVE[1]));
    assert_pixel(host.free_camera().unwrap(), camera().focus, MOVE);
    host.free_pan_end();
}

#[test]
fn hosted_drag_marches_the_shown_camera_when_a_pick_is_from_another_view() {
    let host = host(camera(), true);
    let mut shown = camera();
    shown.focus[0] -= 8.0;
    *host.shared.free_shown.lock().unwrap() = Some((shown, SIZE));
    publish_pick(&host, PICK_PIXEL, true);

    host.free_pan_begin((PRESS[0], PRESS[1]));
    host.free_pan_to((MOVE[0], MOVE[1]));
    assert_pixel(host.free_camera().unwrap(), terrain_at_middle(shown.focus), MOVE);
    host.free_pan_end();
}

#[test]
fn hosted_pan_crosses_equal_picture_heights_at_the_middle() {
    for zoom in [ZOOM_MIN, 32.0, ZOOM_MAX] {
        for level in [6.5, 8.0, 10.0] {
            let focus = [32.5, level, 32.5];
            // Moving forward by one eighth of a picture height moves the centre
            // point up relative to the eye by sin(30°) times that much. Perspective
            // also loses depth by cos(30°) times the same motion. At FOV 90° a picture
            // height is twice the depth.
            let forward_shift = 0.125 * 0.5;
            let cameras = [
                (CoreCamera::perspective(focus, 0.0, 30.0, 90.0, zoom),
                    forward_shift / (1.0 - 0.125 * 3.0_f32.sqrt())),
                (CoreCamera::orthographic(focus, 0.0, 30.0, zoom), forward_shift),
            ];
            for (camera, shift) in cameras {
                for ground in [true, false] {
                    let point = if ground { terrain_at_middle(focus) } else { focus };
                    assert_pixel(camera, point, PRESS);
                    let host = host(camera, ground);
                    // Lateral motion leaves view depth unchanged: an eighth of a
                    // picture height travels exactly an eighth of that many pixels.
                    host.free_pan_views(0.125, 0.0);
                    assert_pixel(host.free_camera().unwrap(), point,
                        [PRESS[0] - SIZE.1 as f32 / 8.0, PRESS[1]]);
                    host.free_place(camera);
                    host.free_pan_views(0.0, 0.125);
                    assert_pixel(host.free_camera().unwrap(), point,
                        [PRESS[0], PRESS[1] + SIZE.1 as f32 * shift]);
                }
            }
        }
    }
}

#[test]
fn hosted_pan_releases_follow_on_motion() {
    let host = host(camera(), true);
    publish_pick(&host, PICK_PIXEL, true);
    host.free_follow(Some(42));
    host.free_pan_begin((PRESS[0], PRESS[1]));
    // While following, an orbit turns about the focus. With follow cleared it turns
    // about the picked surface, so the focus necessarily moves.
    host.free_orbit_begin(Some(PICK_PIXEL));
    host.free_orbit_drag(30.0, 0.0);
    assert_eq!(host.free_camera().unwrap().focus, camera().focus);
    host.free_orbit_end();

    host.free_place(camera());
    host.free_pan_to((MOVE[0], MOVE[1]));
    host.free_pan_end();
    let panned = host.free_camera().unwrap();
    host.free_orbit_begin(Some(PICK_PIXEL));
    host.free_orbit_drag(30.0, 0.0);
    assert_ne!(host.free_camera().unwrap().focus, panned.focus);
    host.free_orbit_end();
}

#[test]
fn locked_drag_keeps_its_anchor_across_wrapped_seams() {
    for torus in [false, true] {
        let wraps = free_cam::Wraps::of(32, 24, torus);
        // A 90° perspective lens at distance 6 frames a 12-voxel picture height.
        let camera = CoreCamera::perspective([31.0, 12.0, 23.0], 0.0, 90.0, 90.0, 6.0);
        let mut rig = FreeRig::new(camera);
        rig.ease_s = 0.0;
        rig.lock(90.0);
        rig.advance(0.0, wraps);
        assert_eq!(rig.camera().projection, Lens::Orthographic);
        rig.ease_s = 0.125;
        let first_lap = [1.0, 12.0, if torus { 1.0 } else { 25.0 }];
        let initial_lap = [33.0, 12.0, 25.0];
        let step = SIZE.1 as f32 / 12.0;
        let press = [PRESS[0] + 2.0 * step, PRESS[1] - 2.0 * step];
        assert_pixel(rig.camera(), initial_lap, press);
        rig.pan_grab(press, Some(first_lap), SIZE, wraps);

        // Moving the cursor left and down by two voxels moves the focus +2 in x and z.
        rig.pan_to(PRESS, SIZE);
        assert_pixel(rig.target, initial_lap, PRESS);
        rig.advance(0.0625, wraps);
        let mid = pixel(rig.camera(), initial_lap);
        assert!(PRESS[0] < mid[0] && mid[0] < press[0], "ease moved the wrong way: {mid:?}");
        for _ in 0..32 {
            rig.advance(0.0625, wraps);
        }
        assert_pixel(rig.camera(), first_lap, PRESS);
        let next = [PRESS[0] - step, PRESS[1] + step];
        rig.pan_to(next, SIZE);
        assert_pixel(rig.target, first_lap, next);
        assert_eq!(rig.target.focus[2].round(), if torus { 2.0 } else { 26.0 });
        rig.pan_let_go();
    }
}
