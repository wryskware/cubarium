//! PIC-TESTS (independent pass on POSE-FAR): the sizes the keep gives a body
//! (`FigureKeep::view_px`) through the sight made from a real free-camera view
//! ([`figure_sight`] of a `CoreCamera`'s `CoreView`), against the view's own projection
//! (`CoreView::project`) and numbers worked by hand. No GPU.
//!
//! The documented measure: a body `b` round whose sphere's nearest point lies `d` voxels in
//! front of the eye spans `2 b` voxels at view depth `d`. So the oracle projects two points
//! `2 b` apart, across the view at that depth, and measures their distance in pixels.
use super::figure_sight;
use crate::voxel::figure::FigureKeep;
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, CoreView, Projection};

const SIZE: (u32, u32) = (640, 360);

fn basis(view: &CoreView) -> ([f64; 3], [f64; 3]) {
    // Right: level and across the forward axis (the camera never rolls).
    let f = view.forward.map(f64::from);
    let r = [f[2], 0.0, -f[0]];
    let n = (r[0] * r[0] + r[2] * r[2]).sqrt();
    (f, r.map(|v| v / n))
}

/// Pixels between the projections of `p - b r` and `p + b r`.
fn projected_span(view: &CoreView, p: [f64; 3], r: [f64; 3], b: f64) -> f64 {
    let at = |s: f64| {
        let q: [f32; 3] = std::array::from_fn(|i| (p[i] + s * b * r[i]) as f32);
        view.project(q, SIZE).expect("in front of the camera")
    };
    let (a, c) = (at(-1.0), at(1.0));
    f64::from(a[0] - c[0]).hypot(f64::from(a[1] - c[1]))
}

fn keep(view: &CoreView) -> FigureKeep {
    FigureKeep {
        grounds: vec![([-1.0e4, 1.0e4], [-1.0e4, 1.0e4])],
        height: 64.0,
        toward: [0.0, 1.0, 0.0],
        margin: 0.0,
        always: Vec::new(),
        sight: Some(figure_sight(view, (1.5, 2.5))),
    }
}

/// Perspective: 50 degrees tall, 640 x 360, so `f = 180 / tan 25` (386.0) px a voxel at unit
/// depth. A body 2 round reaching 3 from its centre at the focus (120 deep) spans
/// `4 f / 117` px; the same off the picture's middle (moved across the view, so at the same
/// depth) and the projection of points `2 b` apart at depth 117 agree.
#[test]
fn view_px_is_the_body_s_diameter_at_its_nearest_depth_in_a_real_perspective_view() {
    let focus = [40.0f32, 10.0, 40.0];
    let cam = CoreCamera { focus, yaw_deg: 30.0, pitch_deg: 40.0, zoom: 120.0, projection: Projection::Perspective { fov_y_deg: 50.0 }, slice: None };
    let view = cam.view(SIZE);
    let s = figure_sight(&view, (1.5, 2.5));
    assert_eq!((s.min_px, s.shadow_min_px), (1.5, 2.5), "the least sizes as given");
    let f_hand = 180.0 / 25.0f64.to_radians().tan();
    assert!((s.focal_px - f_hand).abs() < 1e-3 * f_hand, "focal {} px, by hand {f_hand}", s.focal_px);
    let k = keep(&view);
    let (fwd, right) = basis(&view);
    let up = [fwd[1] * right[2] - fwd[2] * right[1], fwd[2] * right[0] - fwd[0] * right[2], fwd[0] * right[1] - fwd[1] * right[0]];
    let (b, reach) = (2.0, 3.0);
    for (across, rise) in [(0.0, 0.0), (35.0, 12.0), (-20.0, -15.0)] {
        let c: [f64; 3] = std::array::from_fn(|i| f64::from(focus[i]) + across * right[i] + rise * up[i]);
        let px = k.view_px(c, reach, b, 1.0e6, 0.0).expect("in view");
        let by_hand = 2.0 * b * f_hand / (120.0 - reach);
        assert!((px - by_hand).abs() < 1e-3 * by_hand, "{across}, {rise}: {px} px, by hand {by_hand}");
        // The projection's own: points 2 b apart across the view at the nearest point's depth.
        let nearest: [f64; 3] = std::array::from_fn(|i| c[i] - reach * fwd[i]);
        let seen = projected_span(&view, nearest, right, b);
        assert!((px - seen).abs() < 2e-3 * seen, "{across}, {rise}: {px} px, the projection {seen}");
    }
}

/// Parallel: a picture 60 voxels tall on 360 rows is 6 px a voxel everywhere: a body 2 round
/// spans 24 px near or far, as the projection of points 4 apart does.
#[test]
fn view_px_is_the_same_everywhere_in_a_real_parallel_view() {
    let cam = CoreCamera::orthographic([40.0, 10.0, 40.0], 30.0, 40.0, 60.0);
    let view = cam.view(SIZE);
    let s = figure_sight(&view, (1.5, 2.5));
    assert_eq!(s.focal_px, 0.0, "a parallel view has no focal length");
    assert!((s.flat_px - 6.0).abs() < 1e-4, "{} px a voxel, by hand 6", s.flat_px);
    let k = keep(&view);
    let (fwd, right) = basis(&view);
    for depth in [-200.0, 0.0, 300.0] {
        let c: [f64; 3] = std::array::from_fn(|i| [40.0, 10.0, 40.0][i] + depth * fwd[i] + 7.0 * right[i]);
        let px = k.view_px(c, 3.0, 2.0, 1.0e6, 0.0).expect("in view");
        assert!((px - 24.0).abs() < 1e-3, "{depth} deep: {px} px, by hand 24");
        let seen = projected_span(&view, c, right, 2.0);
        assert!((px - seen).abs() < 1e-2, "{depth} deep: {px} px, the projection {seen}");
    }
}
