//! DIG-PATH-TESTS: independent checks of DIG-PATH's partial sky-fan rebuild (Astra's review R2;
//! `render_core/skycut.rs`: `partial_regions`, `reach`, `SkyCut::invalidate_cells`; the core's
//! `record_tiles_with` / `TerrainChange`).
//!
//! Contract: after a terrain change in known boxes, the slicer's per-cell sky fan is recast only
//! over the cells whose fan can reach a changed box (round the ring's seam), and the result is
//! what a full recast gives.
//!
//! Oracles: (CPU) the fan's own samples enumerated: `rcSkyCut`'s 17 rays from the open cell's
//! floor centre, each stepped in quarter voxels until it leaves the world, as `rcSkyRay` steps
//! them (written out here from `rcore.wgsl`'s documented fan, not from `reach`): a cell one of
//! whose samples lands in a changed cell must be recast, and no cell above every change or at the
//! cut may be; (GPU) the per-pixel fan (`SkyCut::set_per_pixel(true)`) drawn right after the
//! partially rebuilt cached frame of the same world, view and cut, as `sky_cut.rs` does. Inputs
//! come from a fixed LCG; the GPU pictures are 96 x 64.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::skycut::{BAND, CellBox, partial_regions, reach};
use crate::wgpu_backend::render_core::{MESH_4X, Primary, TerrainChange};

/// `rcSkyCut`'s fan: the zenith, and eight azimuths every 45 degrees at 60 and at 30 degrees up.
fn fan() -> Vec<[f64; 3]> {
    let mut out = vec![[0.0, 1.0, 0.0]];
    for a in 0..8 {
        let phi = f64::from(a) * std::f64::consts::FRAC_PI_4;
        let (c, s) = (phi.cos(), phi.sin());
        out.push([0.5 * c, 0.866_025_403_784_438_6, 0.5 * s]);
        out.push([0.866_025_403_784_438_6 * c, 0.5, 0.866_025_403_784_438_6 * s]);
    }
    out
}

/// Whether one of the fan's samples from open cell `o`'s floor lands in a cell `hit` says is
/// changed: each ray stepped `k = 1, 2, ...` quarter voxels until it passes the world's top or
/// leaves the strip in z (x round the ring), as `rcSkyRay` steps (a superset of the samples it
/// reads: its brick skips only jump samples in empty bricks).
fn fan_meets(o: [u32; 3], (w, h, d): (u32, u32, u32), hit: &dyn Fn(u32, u32, u32) -> bool) -> bool {
    let p = [f64::from(o[0]) + 0.5, f64::from(o[1]), f64::from(o[2]) + 0.5];
    fan().iter().any(|dir| {
        (1..).map(|k| 0.25 * f64::from(k)).map(|t| [p[0] + dir[0] * t, p[1] + dir[1] * t, p[2] + dir[2] * t]).take_while(|q| q[1] < f64::from(h) && q[2] >= 0.0 && q[2] < f64::from(d)).any(|q| {
            let x = (q[0].floor() as i64).rem_euclid(i64::from(w)) as u32;
            hit(x, q[1].floor() as u32, q[2].floor() as u32)
        })
    })
}

fn covered(regions: &[([u32; 3], [u32; 3])], x: u32, y: u32, z: u32) -> bool {
    regions.iter().any(|(o, c)| (o[0]..o[0] + c[0]).contains(&x) && (o[1]..o[1] + c[1]).contains(&y) && (o[2]..o[2] + c[2]).contains(&z))
}

/// Whether box `b` (x unwrapped, may pass the width) holds cell `(x, y, z)` (x on the ring).
fn holds(b: &CellBox, w: u32, x: u32, y: u32, z: u32) -> bool {
    b.y.contains(&y) && b.z.contains(&z) && (b.x.contains(&x) || b.x.contains(&(x + w)))
}

/// Every cell under the cut whose fan meets a changed cell is recast; no cell at or above the
/// cut, and none above every change's top row (the rays only climb), is.
fn check_regions(stale: &[CellBox], world: (u32, u32, u32), top: u32, what: &str) {
    let (w, h, d) = world;
    let regions = partial_regions(stale, world, top);
    let hit = |x: u32, y: u32, z: u32| stale.iter().any(|b| holds(b, w, x, y, z));
    let highest = stale.iter().map(|b| b.y.end).max().unwrap_or(0);
    for (o, c) in &regions {
        assert!(o[0] + c[0] <= w && o[1] + c[1] <= h && o[2] + c[2] <= d, "{what}: region {o:?} + {c:?} leaves the world");
    }
    for z in 0..d {
        for y in 0..h {
            for x in 0..w {
                let cov = covered(&regions, x, y, z);
                if y >= top || y >= highest {
                    assert!(!cov, "{what}: cell ({x}, {y}, {z}) is at or above the cut ({top}) or every change (rows < {highest}), yet recast");
                } else if !cov {
                    assert!(!fan_meets([x, y, z], world, &hit), "{what}: cell ({x}, {y}, {z})'s fan meets a changed cell, but it is not recast; regions {regions:?}");
                }
            }
        }
    }
}

/// A fixed LCG (Numerical Recipes), so a failure replays from the printed trial.
struct Lcg(u32);

impl Lcg {
    fn below(&mut self, n: u32) -> u32 {
        self.0 = self.0.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        (self.0 >> 8) % n
    }
}

/// **A partial rebuild recasts every cell whose fan can meet a change, and nothing above the
/// changes or the cut**: hand-picked boxes where a reach is easiest to get wrong — one cell at the
/// cut's top row and one at the bottom row (the cone's height), a box across the seam, a box
/// taller than a band ([`BAND`] rows: a band's reach must be its lowest row's), two far-apart
/// boxes — then 40 random sets of 1–3 boxes. Rejects a reach short by the half cell or the row's
/// own height, a band taking its top row's reach, a cone that does not wrap, and a union that
/// drops a box.
#[test]
fn a_partial_rebuild_covers_every_cell_whose_fan_meets_a_change() {
    let world = (24, 20, 12);
    assert!(world.1 > BAND, "the fixture has two bands");
    let cases: Vec<(&str, u32, Vec<CellBox>)> = vec![
        ("top row", 12, vec![CellBox { x: 10..11, y: 11..12, z: 5..6 }]),
        ("bottom row", 12, vec![CellBox { x: 10..11, y: 0..1, z: 5..6 }]),
        ("seam", 19, vec![CellBox { x: 23..25, y: 6..9, z: 0..2 }]),
        ("taller than a band", 20, vec![CellBox { x: 3..4, y: 0..20, z: 11..12 }]),
        ("two far apart", 15, vec![CellBox { x: 1..3, y: 10..12, z: 2..3 }, CellBox { x: 13..15, y: 2..4, z: 9..11 }]),
    ];
    for (what, top, boxes) in &cases {
        check_regions(boxes, world, *top, what);
    }
    let mut rng = Lcg(0x5EED_D16);
    for trial in 0..40 {
        let top = 1 + rng.below(world.1);
        let boxes: Vec<CellBox> = (0..1 + rng.below(3))
            .map(|_| {
                let (x, y, z) = (rng.below(world.0), rng.below(world.1), rng.below(world.2));
                let (dx, dy, dz) = (1 + rng.below(4), 1 + rng.below(3), 1 + rng.below(3));
                CellBox { x: x..x + dx, y: y..(y + dy).min(world.1), z: z..(z + dz).min(world.2) }
            })
            .collect();
        check_regions(&boxes, world, top, &format!("trial {trial} (top {top}, boxes {boxes:?})"));
    }
}

/// **The same-row case, worked by hand (DIG-PATH's suspicion about
/// `cubarium_voxel::edit_log::sky_reach(0) = 1`)**: from open cell (10, 2, 6)'s floor centre
/// (10.5, 2, 6.5), the 30-degree ray toward +x at its 7th quarter step is at x 10.5 + 1.75 cos 30
/// = 12.016, y 2 + 1.75 sin 30 = 2.875: in cell (12, 2, 6), two cells out in the cell's own row.
/// So in the renderer's frame (the fan from the open cell's floor) a same-row change two out
/// reaches the cell, and `reach(0)` must be at least 2 — the rebuild covers it. (`sky_reach` is
/// measured from a face's top, one row higher: `cubarium-voxel/tests/sky_reach_frames.rs`.)
#[test]
fn a_change_two_cells_out_in_the_same_row_reaches_the_cell() {
    let world = (24, 8, 12);
    let only = |x: u32, y: u32, z: u32| (x, y, z) == (12, 2, 6);
    assert!(fan_meets([10, 2, 6], world, &only), "the hand-worked sample misses (12, 2, 6)");
    let q = [10.5 + 1.75 * 0.866_025_403_784_438_6, 2.0 + 1.75 * 0.5];
    assert!((q[0] as u32, q[1] as u32) == (12, 2));
    assert!(reach(0) >= 2, "reach(0) = {}: a 30-degree ray reaches two cells out in its own row", reach(0));
    let regions = partial_regions(&[CellBox { x: 12..13, y: 2..3, z: 6..7 }], world, 6);
    assert!(covered(&regions, 10, 2, 6), "the cell two out from a same-row change is not recast: {regions:?}");
}

/// **DEFECT (DIG-PATH R2, cost, not picture)**: two changes far apart round the ring are recast
/// as one box per band spanning both, so every cell between them is recast though no cone reaches
/// it — against "recast only the cells whose cone reaches a changed box". `partial_regions` takes
/// the union (a bounding box) of every box's cone per band. Worked by hand on a 512 x 64 x 128
/// world cut at 40: two 2 x 1 x 2 changes at x 10 and x 200 on row 2, each alone recasting rows
/// 0..3 over x ± `reach(2)` = 6 and z ± 6, (2 + 12) · 3 · (2 + 12) = 588 cells; together they must
/// recast at most 2 · 588, but the union spans x 4..208: 204 · 3 · 14 = 8568. A colony digging in
/// two places in one pack pays the whole stretch between them (near the whole cut on a ring).
#[test]
#[ignore = "DEFECT: partial_regions unions far-apart changes into one box per band (recasts the cells between them)"]
fn two_far_changes_recast_only_their_own_cones() {
    let world = (512, 64, 128);
    let cast = |r: &[([u32; 3], [u32; 3])]| r.iter().map(|(_, c)| u64::from(c[0]) * u64::from(c[1]) * u64::from(c[2])).sum::<u64>();
    let a = CellBox { x: 10..12, y: 2..3, z: 60..62 };
    let b = CellBox { x: 200..202, y: 2..3, z: 60..62 };
    let alone = cast(&partial_regions(std::slice::from_ref(&a), world, 40)) + cast(&partial_regions(std::slice::from_ref(&b), world, 40));
    assert_eq!(alone, 2 * 588, "each change alone, worked by hand");
    let both = cast(&partial_regions(&[a, b], world, 40));
    assert!(both <= alone, "two far changes recast {both} cells; their own cones hold {alone}");
}

// --- on the GPU ----------------------------------------------------------------------------------

/// The lidded world's sky plane as staged (`sky_cut.rs`'s `staged`).
fn staged(mut s: Scene) -> Scene {
    s.sky = fan_sky_plane(&s);
    s
}

fn differ(a: &Shot, b: &Shot) -> usize {
    (0..a.surface.len()).filter(|&p| a.rgba[4 * p..4 * p + 3] != b.rgba[4 * p..4 * p + 3]).count()
}

/// The cached frame (whatever rebuild it does), the sky cut's `(cells cast, partial rebuilds)`
/// right after it, the per-pixel reference of the same frame, and back on the cache.
fn cached_then_reference(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> (Shot, (u64, u64), Shot) {
    let shot = |core: &mut RenderCore| {
        if matches!(look.primary, Primary::Mesh { .. }) {
            core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
        }
        rig.shot(core, view, look)
    };
    let cached = shot(core);
    let state = core.sky_cut().last_rebuild_cells();
    core.sky_cut().set_per_pixel(true);
    let reference = shot(core);
    core.sky_cut().set_per_pixel(false);
    let _ = shot(core);
    (cached, state, reference)
}

/// **A terrain change in two far-apart boxes, one across the seam, recasts part of the fan, and
/// the picture is the per-pixel fan's exactly**; so does a single cell changed at the cut's top
/// row, and one at the bottom row (on the floor). The lidded world cut at level 5 (rows 0..6 cast;
/// the lid above), on the ray and the mesh primary, the change handed to the frame's
/// `record_tiles_with` as `TerrainChange::Cells` (the app's async path). After each change: one
/// more partial rebuild, of fewer cells than the whole cut and more than none; the cached frame
/// equals the per-pixel reference (0 px); and the change shows (so a stale fan would be read).
/// Rejects a partial rebuild that misses cells the change reaches (across the seam, below a
/// high change, beside a low one) and one that recasts everything.
#[test]
fn a_partial_sky_rebuild_draws_the_per_pixel_fan() {
    let Some(mut rig) = rig() else { return };
    let a = staged(lidded(true));
    // Two regions: a pillar built across the seam (x 39 | 0) and the pillar at (8, 8) dug away.
    let mut two = a.clone();
    for y in 2..=4 {
        two.solid(39, y, 10, 2);
        two.solid(0, y, 10, 2);
    }
    for z in 8..10 {
        for x in 8..10 {
            for y in 2..=5 {
                two.cells[idx(x, y, z)] = VoxelTexel::default();
            }
        }
    }
    let two_boxes = vec![CellBox { x: 39..41, y: 2..5, z: 10..11 }, CellBox { x: 8..10, y: 2..6, z: 8..10 }];
    let two_tiles = vec![TileBox { x: 38..42, z: 9..12 }, TileBox { x: 7..11, z: 7..11 }];
    // One cell at the cut's top row (5), and one on the floor (row 2).
    let mut high = a.clone();
    high.solid(26, 5, 19, 2);
    let mut low = a.clone();
    low.solid(30, 2, 20, 2);
    let cases = [
        ("two regions", staged(two), two_boxes, two_tiles),
        ("top row", staged(high), vec![CellBox { x: 26..27, y: 5..6, z: 19..20 }], vec![TileBox { x: 25..28, z: 18..21 }]),
        ("bottom row", staged(low), vec![CellBox { x: 30..31, y: 2..3, z: 20..21 }], vec![TileBox { x: 29..32, z: 19..22 }]),
    ];
    let all = u64::from(W * 6 * D);
    for (what, primary) in [("ray", Primary::Ray), ("mesh 4x", MESH_4X)] {
        let look = CoreLook { primary, ..plain() };
        for (case, b, boxes, tiles) in &cases {
            for vi in [1usize, 0] {
                let view = sliced(&slicer_views()[vi], Some(5));
                rig.load(&a);
                let mut core = rig.core();
                let (before, _, reference) = cached_then_reference(&rig, &mut core, &a, &view, look);
                assert_eq!(differ(&before, &reference), 0, "{what} {case} view {vi}: the first cached fan is not the per-pixel fan");
                let (_, partial0) = core.sky_cut().last_rebuild_cells();
                rig.load(b);
                let mut encoder = rig.gpu.encoder("dig path tiles");
                core.record_tiles_with(&rig.gpu, &mut encoder, Some(tiles), TerrainChange::Cells(boxes));
                rig.gpu.queue.submit([encoder.finish()]);
                let (after, (cells, partial), reference) = cached_then_reference(&rig, &mut core, b, &view, look);
                assert_eq!(partial, partial0 + 1, "{what} {case} view {vi}: the change did not rebuild the fan partially");
                assert!(cells > 0 && cells < all, "{what} {case} view {vi}: the partial rebuild cast {cells} of {all} cells");
                let off = differ(&after, &reference);
                assert_eq!(off, 0, "{what} {case} view {vi}: after the partial rebuild the cached fan differs from the per-pixel fan at {off} px");
                // The top-down view sees the whole world under the cut.
                if vi == 1 {
                    assert!(differ(&before, &after) > 0, "{what} {case}: the change shows nowhere in the top-down view");
                }
            }
        }
    }
    rig.no_errors();
}
