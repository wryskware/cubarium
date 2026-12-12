//! Decide whether a stand can show detail finer than a world voxel on this picture.

use super::PlantSlot;
use cubarium_gpu::fine::{LodLook, ideal_level};
use cubarium_gpu::wgpu_backend::{mesh_core, render_core::{CoreView, fine::px_per_voxel}};

/// One clip coordinate. Its largest value on a box is at the high end of
/// each axis with a positive coefficient and the low end of the others.
/// Keep the multiply and add order of camera::transform, even at a clip edge.
struct ClipRow([f32; 4]);

impl ClipRow {
    fn max(&self, lo: [f32; 3], hi: [f32; 3]) -> f32 {
        let [a, b, c, d] = self.0;
        a * (if a < 0.0 { lo[0] } else { hi[0] })
            + b * (if b < 0.0 { lo[1] } else { hi[1] })
            + c * (if c < 0.0 { lo[2] } else { hi[2] }) + d
    }
}

/// Reject boxes wholly outside a side even at their widest clip extent.
/// The extrema need not be at the same corner, so the remaining boxes still
/// get the renderer's exact corner test, including its near and far planes.
fn stand_in_view(view: &CoreView) -> impl Fn([f32; 3], f32) -> bool + '_ {
    let [cx, cy, cw] = [0, 1, 3].map(|r| ClipRow(view.view_proj.map(|col| col[r])));
    move |[x, y, z], r| {
        let (lo, hi) = view.bent_box([x - r, y - 1.0, z - r], [x + r, y + r, z + r]);
        let w = cw.max(lo, hi);
        // Swapping the endpoints gives the minimum.
        if cx.max(lo, hi) < -w || cx.max(hi, lo) > w || cy.max(lo, hi) < -w || cy.max(hi, lo) > w {
            return false;
        }
        mesh_core::in_view(&view.view_proj, lo, hi)
    }
}

/// Positions and squared offsets along one wrapped axis of fine::plant_copy_band.
/// Try the rounded lap first, but compare real distances for ties at the seam.
fn laps(p: f32, eye: f32, period: f32) -> [(f32, f32); 3] {
    let base = if (0.0..period).contains(&p) { p } else { p - (p / period).floor() * period };
    let k = ((eye - base) / period).round() as i32;
    [k, k - 1, k + 1].map(|i| {
        let q = base + i as f32 * period;
        (q, (q - eye) * (q - eye))
    })
}

/// The fine pass can keep any copy within `hold` of the nearest. We only need
/// to find one, so avoid building and sorting the 3 x 3 band. Squared distance
/// increases monotonically in each squared offset. Minimise each separately,
/// preserving (dx² + dy²) + dz² and the two multiplies by hold at the cutoff.
fn any_copy(
    [x, y, z]: [f32; 3], eye: [f32; 3], (w, d, wrap_z): (f32, f32, bool),
    hold: f32, mut accepts: impl FnMut([f32; 3]) -> bool,
) -> bool {
    let xs = laps(x, eye[0], w);
    let dy2 = (y - eye[1]) * (y - eye[1]);
    let dz2 = (z - eye[2]) * (z - eye[2]);
    let zs = if wrap_z { laps(z, eye[2], d) } else { [(z, dz2); 3] };
    let closest = |p: &[(f32, f32); 3]| p[0].1.min(p[1].1).min(p[2].1);
    let z_min = closest(&zs);
    let limit = (closest(&xs) + dy2 + z_min) * hold * hold;
    for (x, dx2) in xs {
        let xy = dx2 + dy2;
        if xy + z_min > limit { continue; }
        for &(z, dz2) in &zs[..if wrap_z { 3 } else { 1 }] {
            if xy + dz2 <= limit && accepts([x, y, z]) { return true; }
        }
    }
    false
}

/// A stand comes near when its fine copy is in view and its ideal level
/// crosses half a level plus hysteresis below the world's. A stand already
/// drawn fine stays near until it crosses the same margin the other way.
pub(crate) fn plant_near_rule(
    view: &CoreView,
    size: (u32, u32),
    target_px: f32,
    per: u16,
    world: (f32, f32, bool),
) -> impl Fn(&PlantSlot, bool) -> bool + '_ {
    let per = f32::from(per.max(1));
    let finest = 1.0 / per;
    let boundary = per.log2() - 0.5;
    let h = LodLook::default().hysteresis;
    let hold = 2f32.powf(h.max(0.0));
    let visible = stand_in_view(view);
    move |s, fine_now| {
        let edge = boundary + if fine_now { h } else { -h };
        let anchor = [s.root[0] as f32 + 0.5, s.root[1] as f32, s.root[2] as f32 + 0.5];
        let r = s.top.max(1) as f32 + 4.0;
        any_copy(anchor, view.eye, world, hold, |p| {
            if !visible(p, r) { return false; }
            let px = px_per_voxel(view, size, p);
            px > 0.0 && ideal_level(px, finest, target_px) < edge
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, fine::plant_copy_band, horizon::Bend};

    #[test]
    fn every_eligible_lap_is_tried_even_at_ties_and_the_hold_boundary() {
        // At x=16 the copies at 0 and 48 are at distances 16 and 32.
        // At x=24 they tie, and with both axes wrapped there can be four ties.
        for x in [16.0f32.next_down(), 16.0, 16.0f32.next_up(), 24.0, -120.0] {
            for wrap in [false, true] {
                for hold in [1., 2f32.powf(LodLook::default().hysteresis), 2.] {
                    for eye in [[x, 2., 0.], [x, 2., 32.], [x, 143., -63.5]] {
                        let p = [-96., 2., 0.];
                        let expected: Vec<_> = plant_copy_band(p, eye, (48., 64.), wrap, hold).map(|(_, p)| p).collect();
                        let mut tried = Vec::new();
                        any_copy(p, eye, (48., 64., wrap), hold, |q| { tried.push(q); false });
                        assert_eq!(tried.len(), expected.len());
                        assert!(expected.iter().all(|p| tried.contains(p)), "{expected:?} vs {tried:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn the_box_rejection_keeps_the_renderers_clip_edges_and_bent_horizon() {
        let focus = [8., 5., 10.];
        let size = (480, 270);
        let perspective = CoreCamera::perspective(focus, 129., 10., 37., 25.).view(size);
        let ortho = CoreCamera::orthographic(focus, 0., 30., 18.).view(size);
        let bend = Bend { at: [8., 10.], k: 0.02, flat: 4. };
        for view in [perspective, ortho, perspective.with_bend(bend), ortho.with_bend(bend)] {
            let visible = stand_in_view(&view);
            // Orthographic half width 16, so a box of radius 5 touches the right edge at x=29.
            for x in [29.0f32.next_down(), 29., 29.0f32.next_up(), -14., -4., 10., 23., 38.] {
                for y in [-10., 0., 8., 27.] {
                    for z in [-44., -12., 10., 25., 50.] {
                        let expected = mesh_core::in_view_of(&view, [x - 5., y - 1., z - 5.], [x + 5., y + 5., z + 5.]);
                        assert_eq!(visible([x, y, z], 5.), expected, "at ({x}, {y}, {z})");
                    }
                }
            }
        }
    }
}
