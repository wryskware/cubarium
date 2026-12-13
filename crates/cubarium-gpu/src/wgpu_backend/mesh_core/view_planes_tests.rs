//! CPU checks for the box test used by repeated copies of vegetation.
use super::{CoreView, ViewPlanes, in_view_of};
use super::super::render_core::{CoreCamera, RayMap, camera::NEAR, horizon::Bend};

// Unit steps in x and -y, looking along +z. In world units the six
// boundaries are x=48..80, y=-4..4 and z=-64..-32, all exactly representable.
fn parallel() -> CoreView {
    let rays = RayMap {
        origin: [48., 4., -64.],
        origin_x: [1., 0., 0.],
        origin_y: [0., -1., 0.],
        dir: [0., 0., 1.],
        dir_x: [0.; 3],
        dir_y: [0.; 3],
        reach: 32.,
    };
    CoreView::parallel(rays, None, (32, 8))
}

#[test]
fn touching_each_clip_face_counts_but_clear_misses_do_not() {
    let view = parallel();
    let planes = ViewPlanes::new(&view);
    for (axis, edge, outward) in [
        (0, 48., -1.), (0, 80., 1.),
        (1, -4., -1.), (1, 4., 1.),
        (2, -64., -1.), (2, -32., 1.),
    ] {
        // The centre stays outside. Only one face of the box touches.
        for gap in [0., 1.] {
            let mut lo = [60., -1., -50.];
            let mut hi = [68., 1., -46.];
            lo[axis] = edge + outward * (1. + gap) - 1.;
            hi[axis] = lo[axis] + 2.;
            assert_eq!(planes.in_view(lo, hi), gap == 0., "{lo:?}..{hi:?}");
        }
    }
}

#[test]
fn the_distant_corner_of_a_wrapped_copy_can_bend_into_view() {
    let view = parallel();
    let curved = view.with_bend(Bend { at: [64., -64.], k: 1. / 32., flat: 4. });
    // The caller has already moved the box one 64-voxel lap along -z.
    // Only (x_min, z_max) is 20 away (12, 16). Its drop is (20-4)^2/32 = 8,
    // just enough for the bottom to touch y=4.
    let lo = [52., 12., -52.];
    let hi = [56., 14., -48.];
    assert!(!ViewPlanes::new(&view).in_view(lo, hi));
    let planes = ViewPlanes::new(&curved);
    assert!(planes.in_view(lo, hi));
    assert!(!planes.in_view([52., 13., -52.], hi));
}

#[test]
fn a_perspective_box_can_surround_the_eye_without_any_visible_corner() {
    let view = CoreCamera::perspective([0.; 3], 0., 15., 30., 32.).view((128, 128));
    let planes = ViewPlanes::new(&view);
    let [x, y, z] = view.eye;
    assert!(planes.in_view([x - 16., y - 2., z - 2.], [x + 16., y + 2., z + 2.]));
    assert!(!planes.in_view([x - 1., y - 1., z - 8.], [x + 1., y + 1., z - 4.]));
}

#[test]
fn distant_rotated_views_keep_every_edge_box_seen_by_the_corner_test() {
    // A large translation makes near-cancelling terms matter, especially
    // at the far plane where perspective clip z and w are almost equal.
    let focus = [4096., 32., -4096.];
    let size = (640, 360);
    let perspective = CoreCamera::perspective(focus, 129., 17., 49., 64.).view(size);
    let parallel = CoreCamera::orthographic(focus, -39., 32., 64.).view(size);
    for view in [perspective, parallel] {
        let planes = ViewPlanes::new(&view);
        for q in [[0., 180.], [640., 180.], [320., 0.], [320., 360.], [320., 180.]] {
            let (origin, dir) = view.rays.at(q);
            let forward = (0..3).map(|i| dir[i] * view.forward[i]).sum::<f32>();
            for depth in [NEAR, 64., view.rays.reach] {
                let p: [f32; 3] = std::array::from_fn(|i| origin[i] + dir[i] * (depth / forward));
                // Probe either rounding direction and a narrow box straddling the edge.
                let lo = p.map(f32::next_down);
                let hi = p.map(f32::next_up);
                for (a, b) in [(lo, lo), (p, p), (hi, hi), (lo, hi)] {
                    if in_view_of(&view, a, b) {
                        assert!(planes.in_view(a, b), "ray {q:?}, depth {depth}, {a:?}..{b:?}");
                    }
                }
            }
        }
    }
}
