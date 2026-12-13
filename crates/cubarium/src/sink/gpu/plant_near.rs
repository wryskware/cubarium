//! Decide whether a stand can show detail finer than a world voxel on this picture.

use super::PlantSlot;
use cubarium_gpu::fine::{LodLook, ideal_level};
use cubarium_gpu::wgpu_backend::{mesh_core, render_core::{CoreView, fine::VoxelProjection}};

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
fn clip_box(view: &CoreView) -> impl Fn([f32; 3], [f32; 3]) -> Option<([f32; 3], [f32; 3])> + '_ {
    let [cx, cy, cw] = [0, 1, 3].map(|r| ClipRow(view.view_proj.map(|col| col[r])));
    move |lo, hi| {
        let (lo, hi) = view.bent_box(lo, hi);
        let w = cw.max(lo, hi);
        // Swapping the endpoints gives the minimum.
        if cx.max(lo, hi) < -w || cx.max(hi, lo) > w || cy.max(lo, hi) < -w || cy.max(hi, lo) > w {
            return None;
        }
        Some((lo, hi))
    }
}

fn stand_in_view(view: &CoreView) -> impl Fn([f32; 3], f32) -> bool + '_ {
    let clip = clip_box(view);
    move |[x, y, z], r| {
        clip([x - r, y - 1.0, z - r], [x + r, y + r, z + r])
            .is_some_and(|(lo, hi)| mesh_core::in_view(&view.view_proj, lo, hi))
    }
}

/// Positions and squared offsets along one wrapped axis of fine::plant_copy_band.
type Laps = [(f32, f32); 3];

fn laps(p: f32, eye: f32, period: f32) -> Laps {
    let base = if (0.0..period).contains(&p) { p } else { p - (p / period).floor() * period };
    let k = ((eye - base) / period).round() as i32;
    let mut out = [k, k - 1, k + 1].map(|i| {
        let q = base + i as f32 * period;
        (q, (q - eye) * (q - eye))
    });
    // At a seam rounding need not give the closest copy.
    out.sort_unstable_by(|a, b| a.1.total_cmp(&b.1));
    out
}

/// Every stand in a column shares its x copies, and likewise for z.
/// Bound the table by the encoder's 12-bit anchor range. Other roots
/// (including negative ones) get the same positions on demand.
fn root_laps(eye: f32, period: f32, wrap: bool) -> (Vec<Laps>, impl Fn(i64) -> Laps) {
    let at = move |root: i64| {
        let p = root as f32 + 0.5;
        if wrap { laps(p, eye, period) } else { [(p, (p - eye) * (p - eye)); 3] }
    };
    ((0..(period as i64).min(4096)).map(at).collect(), at)
}

/// Bounds on one rank of copies (nearest, next, last) in a run of roots.
/// Take extrema over the actual table: which lap is nearest can flip in
/// the middle of a run, even without a wrap in the roots themselves.
#[derive(Clone, Copy)]
struct Span {
    lo: f32, hi: f32,
    min2: f32, max2: f32,
}

fn spans(axis: &[Laps], side: usize) -> Vec<[Span; 3]> {
    axis.chunks(side).map(|chunk| {
        let mut bounds = chunk[0].map(|(p, d)| Span { lo: p, hi: p, min2: d, max2: d });
        for laps in &chunk[1..] {
            for (s, &(p, d)) in bounds.iter_mut().zip(laps) {
                s.lo = s.lo.min(p);
                s.hi = s.hi.max(p);
                s.min2 = s.min2.min(d);
                s.max2 = s.max2.max(d);
            }
        }
        bounds
    }).collect()
}

// Cover blocks of 32 voxels, widening on large maps to bound setup.
// Taller crowns and roots above the cached layers simply test individually.
const LAYERS: usize = 8;
const SIDE: usize = 32;
const MARGIN: f32 = SIDE as f32 / 2.;

/// At most 16 x 16 x 8 bytes per picture, independent of the feed, its
/// order and its slots. A false entry rules out every stand in its block.
struct RootGrid {
    shift: u32,
    depth: usize,
    possible: Vec<[bool; LAYERS]>,
}

impl RootGrid {
    fn new(view: &CoreView, xs: &[Laps], zs: &[Laps], wrap_z: bool, hold: f32) -> Self {
        let side = xs.len().max(zs.len()).div_ceil(16).max(SIDE).next_power_of_two();
        let xs = spans(xs, side);
        let zs = spans(zs, side);
        let clip = clip_box(view);
        let mut possible = Vec::with_capacity(xs.len() * zs.len());
        for x in &xs {
            for z in &zs {
                let z = &z[..if wrap_z { 3 } else { 1 }];
                possible.push(std::array::from_fn(|layer| {
                    let lo = (layer * SIDE) as f32;
                    let hi = lo + (SIDE - 1) as f32;
                    let dy_max = (lo - view.eye[1]).abs().max((hi - view.eye[1]).abs());
                    let dy_min = (lo - view.eye[1]).max(view.eye[1] - hi).max(0.);
                    // Largest possible nearest distance vs smallest possible
                    // candidate distance. Keep the operation order of any_copy.
                    // Equality still qualifies.
                    let limit = (x[0].max2 + dy_max * dy_max + z[0].max2) * hold * hold;
                    for a in x {
                        let xy = a.min2 + dy_min * dy_min;
                        if xy + z[0].min2 > limit { break; }
                        for b in z {
                            if xy + b.min2 > limit { break; }
                            // Bending the whole envelope includes the largest
                            // downwards bend of any member's box.
                            if clip([a.lo - MARGIN, lo - 1., b.lo - MARGIN],
                                    [a.hi + MARGIN, hi + MARGIN, b.hi + MARGIN]).is_some() {
                                return true;
                            }
                        }
                    }
                    false
                }));
            }
        }
        Self { shift: side.trailing_zeros(), depth: zs.len(), possible }
    }

    fn rejects(&self, x: usize, y: i64, z: usize, r: f32) -> bool {
        let layer = y as usize / SIDE;
        r <= MARGIN && layer < LAYERS
            && !self.possible[(x >> self.shift) * self.depth + (z >> self.shift)][layer]
    }
}

/// The fine pass can keep any copy within `hold` of the nearest. We only need
/// to find one, so avoid building and sorting the 3 x 3 band. Squared distance
/// increases monotonically in each squared offset. Minimise each separately,
/// preserving (dx² + dy²) + dz² and the two multiplies by hold at the cutoff.
fn any_copy(
    xs: Laps, zs: &[(f32, f32)], y: f32, eye_y: f32,
    hold: f32, mut accepts: impl FnMut([f32; 3]) -> bool,
) -> bool {
    let dy2 = (y - eye_y) * (y - eye_y);
    let z_min = zs[0].1;
    let limit = (xs[0].1 + dy2 + z_min) * hold * hold;
    for (x, dx2) in xs {
        let xy = dx2 + dy2;
        if xy + z_min > limit { break; }
        for &(z, dz2) in zs {
            if xy + dz2 > limit { break; }
            if accepts([x, y, z]) { return true; }
        }
    }
    false
}

/// The two sides of the handover margin. A copy in the margin can
/// keep a fine stand, but can't bring a coarse stand into the fine pass.
pub(super) enum Proximity { Far, HeldOnly, Near }

/// Test both margins in one walk, before the picture has matched stands
/// to the last one drawn. A second copy can qualify even if the first
/// would need the stand to be held.
pub(super) fn plant_proximity(
    view: &CoreView,
    size: (u32, u32),
    target_px: f32,
    per: u16,
    world: (f32, f32, bool),
) -> impl Fn(&PlantSlot) -> Proximity + '_ {
    let per = f32::from(per.max(1));
    let finest = 1.0 / per;
    let boundary = per.log2() - 0.5;
    let h = LodLook::default().hysteresis;
    let hold = 2f32.powf(h.max(0.0));
    let visible = stand_in_view(view);
    let projection = VoxelProjection::new(view, size);
    let (w, d, wrap_z) = world;
    let (xs, at_x) = root_laps(view.eye[0], w, true);
    let (zs, at_z) = root_laps(view.eye[2], d, wrap_z);
    let grid = RootGrid::new(view, &xs, &zs, wrap_z, hold);
    move |s| {
        let [x, y, z] = s.root;
        let r = s.top.max(1) as f32 + 4.0;
        let (xx, zz) = (x as usize, z as usize);
        let (xc, zc) = if xx < xs.len() && zz < zs.len() {
            if grid.rejects(xx, y, zz, r) { return Proximity::Far; }
            (xs[xx], zs[zz])
        } else {
            (at_x(x), at_z(z))
        };
        let mut result = Proximity::Far;
        any_copy(xc, &zc[..if wrap_z { 3 } else { 1 }], y as f32, view.eye[1], hold, |p| {
            if !visible(p, r) { return false; }
            let px = projection.at(p);
            if px > 0.0 {
                let level = ideal_level(px, finest, target_px);
                if level < boundary - h {
                    result = Proximity::Near;
                    return true;
                }
                if level < boundary + h { result = Proximity::HeldOnly; }
            }
            false
        });
        result
    }
}

pub(crate) fn plant_near_rule(
    view: &CoreView,
    size: (u32, u32),
    target_px: f32,
    per: u16,
    world: (f32, f32, bool),
) -> impl Fn(&PlantSlot, bool) -> bool + '_ {
    let proximity = plant_proximity(view, size, target_px, per, world);
    move |s, held| match proximity(s) {
        Proximity::Near => true,
        Proximity::HeldOnly => held,
        Proximity::Far => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, fine::{plant_copy_band, px_per_voxel}, horizon::Bend};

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
                        let xs = laps(p[0], eye[0], 48.);
                        let zs = laps(p[2], eye[2], 64.);
                        let single = [(p[2], (p[2] - eye[2]).powi(2))];
                        any_copy(xs, if wrap { &zs } else { &single }, p[1], eye[1], hold, |q| { tried.push(q); false });
                        assert_eq!(tried.len(), expected.len());
                        assert!(expected.iter().all(|p| tried.contains(p)), "{expected:?} vs {tried:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_rejected_block_has_no_visible_copy_in_the_full_band() {
        let size = (2560, 1440);
        let focus = [256., 44.125, 423.75];
        let bend = Bend { at: [256., 423.75], k: 0.002, flat: 32. };
        let hold = 2f32.powf(LodLook::default().hysteresis.max(0.));
        for (view, wrap, w, d) in [
            (CoreCamera::perspective(focus, 0., 26.565, 35., 70.).view(size), true, 512., 512.),
            (CoreCamera::perspective(focus, 47., 26.565, 35., 70.).view(size).with_bend(bend), true, 512., 512.),
            (CoreCamera::orthographic(focus, 135., 37., 80.).view(size).with_bend(bend), true, 511., 447.),
            (CoreCamera::orthographic(focus, 315., 20., 80.).view(size), false, 779., 479.),
        ] {
            let (xs, _) = root_laps(view.eye[0], w, true);
            let (zs, _) = root_laps(view.eye[2], d, wrap);
            let grid = RootGrid::new(&view, &xs, &zs, wrap, hold);
            let mut checked = 0;
            let mut skipped = 0;
            // Both ends of each axis block, on both sides of a layer edge.
            for x in (0..xs.len()).step_by(8) {
                for z in (0..zs.len()).step_by(8) {
                    let x = (x + (z / 8) % 8).min(xs.len() - 1);
                    let z = (z + (x / 8) % 8).min(zs.len() - 1);
                    let y = [31, 32, 44, 63, 64, 255][(x / 8 + z / 8) % 6];
                    assert!(!grid.rejects(x, -1, z, 5.));
                    assert!(!grid.rejects(x, (LAYERS * SIDE) as i64, z, 5.));
                    assert!(!grid.rejects(x, y, z, MARGIN.next_up()));
                    checked += 1;
                    if !grid.rejects(x, y, z, MARGIN) { continue; }
                    skipped += 1;
                    let p = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
                    for (_, [x, y, z]) in plant_copy_band(p, view.eye, (w, d), wrap, hold) {
                        assert!(!mesh_core::in_view_of(&view,
                            [x - MARGIN, y - 1., z - MARGIN],
                            [x + MARGIN, y + MARGIN, z + MARGIN]), "lost {p:?} at ({x}, {y}, {z})");
                    }
                }
            }
            assert!(skipped > 0 && skipped < checked);
            eprintln!("{w} x {d} wrap_z={wrap}: {skipped}/{checked} rows skipped");
        }
    }

    #[test]
    fn shared_axis_copies_select_the_same_rows_as_the_full_band() {
        use super::super::{PlantScan, plant_distance, plant_selection};
        use std::sync::Arc;
        use crate::voxel::fine_plants::{FineDraw, Shape};
        let species = cubarium_voxel_flora::Species::Siphonreed;
        let fine = Some(FineDraw {
            shape: Shape { species, step: 1, variant: 0, state: 0, fruit: None, under: None },
            look: 0, accent: false, fill: [1 << 24; 4], straw: 0, thins: true,
        });
        // Shuffled, including shared sites, off-map roots and a coarse row.
        let roots = [
            [47, 3, 0], [8, 4, 11], [0, 4, 0], [-1, 3, 0], [8, 4, 11],
            [11, 3, 63], [1, 3, 0], [23, 4, 31], [48, 4, 64], [4151, 4, -53],
        ];
        let rows: Vec<_> = roots.into_iter().enumerate().map(|(i, root)| PlantSlot {
            stand: (20 - i) as u64, species, plant: i as u32, root, top: i as i64,
            fine: if i == 2 { None } else { fine },
        }).collect();
        let rows = Arc::new(rows);
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let size = (240, 135);
        let focus = [2., 4., 1.];
        let bend = Bend { at: [2., 1.], k: 0.02, flat: 5. };
        let h = LodLook::default().hysteresis;
        for view in [
            CoreCamera::perspective(focus, 140., 30., 37., 28.).view(size).with_bend(bend),
            CoreCamera::orthographic(focus, 45., 45., 50.).view(size),
        ] {
            for wrap in [false, true] {
                let world = (48., 64., wrap);
                let dist = plant_distance(&view, world);
                let near = plant_near_rule(&view, size, 2., 16, world);
                let proximity = plant_proximity(&view, size, 2., 16, world);
                let reference = |s: &PlantSlot, held: bool| {
                    let [x, y, z] = s.root;
                    let p = [x as f32 + 0.5, y as f32, z as f32 + 0.5];
                    let r = s.top.max(1) as f32 + 4.;
                    plant_copy_band(p, view.eye, (48., 64.), wrap, 2f32.powf(h.max(0.))).any(|(_, [x, y, z])| {
                        let px = px_per_voxel(&view, size, [x, y, z]);
                        mesh_core::in_view_of(&view, [x - r, y - 1., z - r], [x + r, y + r, z + r])
                            && px > 0. && ideal_level(px, 1. / 16., 2.) < 3.5 + if held { h } else { -h }
                    })
                };
                for budget in [2, rows.len() as u32] {
                    let held = |i: usize| i % 3 == 0;
                    let expected = plant_selection(&rows, &reference, &held, &dist, budget, None);
                    assert_eq!(plant_selection(&rows, &near, &held, &dist, budget, None), expected);
                    let scan = PlantScan::new(rows.clone(), &proximity, &dist, &pool);
                    assert_eq!(scan.finish(&rows, &held, budget), Some(expected));
                }
            }
        }
    }

    #[test]
    fn a_scan_uses_the_new_hold_flags_only_for_the_exact_publication() {
        use super::super::{PARALLEL_PLANTS, PlantScan};
        use crate::voxel::fine_plants::{FineDraw, Shape};
        use std::sync::Arc;
        let species = cubarium_voxel_flora::Species::Siphonreed;
        let fine = Some(FineDraw {
            shape: Shape { species, step: 1, variant: 0, state: 0, fruit: None, under: None },
            look: 0, accent: false, fill: [1 << 24; 4], straw: 0, thins: true,
        });
        let rows = Arc::new((1..=PARALLEL_PLANTS).rev().map(|i| PlantSlot {
            stand: i as u64, species, plant: i as u32, root: [1, 2, 3], top: 1, fine,
        }).collect::<Vec<_>>());
        let proximity = |s: &PlantSlot| match s.stand {
            1 => Proximity::Far,
            2 | 5 => Proximity::HeldOnly,
            _ => Proximity::Near,
        };
        let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
        let scan = || PlantScan::new(rows.clone(), &proximity, &|_| 1., &pool);
        let stale = Arc::new((*rows).clone());
        assert!(scan().finish(&stale, &|_| panic!("read a stale row"), 2).is_none());
        // Only stand 5 holds. Stand 2 needs a hold, and 3 wins the remaining tie.
        let (flags, n) = scan().finish(&rows, &|row| rows[row].stand == 5, 2).unwrap();
        let selected: Vec<_> = rows.iter().zip(flags).filter_map(|(s, yes)| yes.then_some(s.stand)).collect();
        assert_eq!(n, 2);
        assert_eq!(selected, [5, 3]);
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
