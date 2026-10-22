//! SKYCUT-TESTS (2026-10-21): the sky-cut rebuild's frame bound through the core (GPU): a
//! count asked before an edit in known boxes and seen back after it still bounds the edited
//! terrain; with the count stalled, a bounded rebuild still swaps in; and after a change of
//! unknown extent, a bounded rebuild shows the old cut until it swaps in the per-pixel fan.
//! Oracle for steps: the f32 replay of the kernel in `render_core/skycut_bound.rs` (from the
//! WGSL, not the module's replay); for pictures, the per-pixel fan and the surface output's
//! cells. A child of `core_tests`; the tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::TerrainChange;
use crate::wgpu_backend::render_core::skycut::{COUNT_WAIT, CellBox, Stats};
use crate::wgpu_backend::render_core::skycut_bound::{Fan, Terrain};

fn terrain(s: &Scene) -> Terrain {
    Terrain::new((W, H, D), |x, y, z| s.cells[idx(x, y, z)].material() != 0)
}

/// `s` with each box (x round the ring) filled or dug, its sky plane staged again.
fn edited(s: &Scene, edits: &[(CellBox, bool)]) -> Scene {
    let mut b = s.clone();
    for (bx, fill) in edits {
        for z in bx.z.clone() {
            for y in bx.y.clone() {
                for x in bx.x.clone() {
                    if *fill {
                        b.solid(x % W, y, z, 2);
                    } else {
                        b.cells[idx(x % W, y, z)] = VoxelTexel::default();
                    }
                }
            }
        }
    }
    b.sky = fan_sky_plane(&b);
    b
}

fn tiles_of(boxes: &[CellBox]) -> Vec<TileBox> {
    boxes.iter().map(|b| TileBox { x: b.x.clone(), z: b.z.clone() }).collect()
}

fn staged(mut s: Scene) -> Scene {
    s.sky = fan_sky_plane(&s);
    s
}

/// **Stale counts never under-count, through the core.** One cut frame asks the terrain's
/// count and sees it back; the terrain then changes in known boxes (a hole dug through the
/// lid, a pillar dug away, a block filled across the seam in the empty rows above) before the
/// count is taken, so the core takes the old count with the boxes replayed over it. On that
/// bound (`steps_of`, what the core plans by), the dearest cell and a whole row of every row
/// cost at least what the kernel takes on the edited terrain, skip on and off. Rejects a count
/// from before the edit taken as it stands, and a replay that misses a box.
#[test]
fn a_count_from_before_a_known_edit_still_bounds_the_edited_terrain() {
    let Some(mut rig) = rig() else { return };
    let a = staged(lidded(true));
    let edits = [
        (CellBox { x: 10..12, y: 6..9, z: 10..12 }, false),
        (CellBox { x: 20..22, y: 2..6, z: 12..14 }, false),
        (CellBox { x: 38..42, y: 18..21, z: 3..5 }, true),
    ];
    let boxes: Vec<CellBox> = edits.iter().map(|(b, _)| b.clone()).collect();
    let b = edited(&a, &edits);
    let view = sliced(&slicer_views()[0], Some(5));
    let look = plain();
    rig.load(&a);
    let mut core = rig.core();
    rig.shot(&mut core, &view, look);
    rig.load(&b);
    core.update_tiles_with(&rig.gpu, &tiles_of(&boxes), TerrainChange::Cells(&boxes)).unwrap();
    let st = core.sky_cut().stats().expect("the count asked before the edit was not seen back");
    let world = (W, H, D);
    let (before, after) = (Stats::from_words(world, &terrain(&a).words()), Stats::from_words(world, &terrain(&b).words()));
    assert_ne!(st.cheap, before.cheap, "the count from before the edit was taken without its boxes");
    assert_ne!(st.cheap, after.cheap, "the count is the edited terrain's: the window before a recount was not reached");
    let t = terrain(&b);
    for skip in [true, false] {
        let kernel = t.kernel_rows(&Fan::variants(), skip);
        let mut bad = Vec::new();
        for z in 0..D {
            for y in 0..H {
                let mut cells = kernel[(z * H + y) as usize].clone();
                cells.sort_unstable_by(|p, q| q.cmp(p));
                for n in [1, W] {
                    let want: u64 = cells[..n as usize].iter().sum();
                    let got = core.sky_cut().steps_of(&[([0, y, z], [n, 1, 1])], skip);
                    if got < want {
                        bad.push(format!("(y {y}, z {z}) n {n}: bound {got} < kernel {want}"));
                    }
                }
            }
        }
        assert!(bad.is_empty(), "skip {skip}: the stale bound is under the kernel in {} rows, first {:?}", bad.len(), &bad[..bad.len().min(4)]);
    }
    rig.no_errors();
}

/// **Liveness with the count stalled.** The terrain is counted, then changes somewhere unknown
/// (the count is dropped); the cut moves with a budget of a quarter of the rebuild on the bound
/// without counts, and every frame from then on is recorded and never submitted, so the count
/// it asks never comes back. The new cut still swaps in, within the count wait, the frames a
/// quarter budget takes (a greedy plan closes a frame only past half the budget: at most 2 a
/// budget's worth, and one more) and the one the plan is made in. Rejects a rebuild that waits
/// for a count without limit.
#[test]
fn with_the_count_stalled_a_bounded_rebuild_still_swaps_in() {
    let Some(mut rig) = rig() else { return };
    let a = staged(lidded(true));
    let dig = [(CellBox { x: 20..22, y: 2..6, z: 12..14 }, false)];
    let b = edited(&a, &dig);
    let views = slicer_views();
    let (v5, v4) = (sliced(&views[1], Some(5)), sliced(&views[1], Some(4)));
    let look = plain();
    rig.load(&a);
    let mut core = rig.core();
    for _ in 0..3 {
        rig.shot(&mut core, &v5, look);
    }
    assert!(core.sky_cut().stats().is_some(), "the terrain was not counted");
    rig.load(&b);
    core.update_tiles(&rig.gpu, &[TileBox { x: 19..23, z: 11..15 }]).unwrap();
    assert!(core.sky_cut().stats().is_none(), "a change of unknown extent kept the count");
    let whole = core.sky_cut().steps_of(&[([0, 0, 0], [W, 4, D])], look.skip);
    core.sky_cut().set_cell_steps(whole / 4 + 1);
    let rebuilds = core.sky_cut().rebuilds();
    let limit = COUNT_WAIT + (2 * 4 + 1) + 1;
    let mut frames = 0;
    while core.sky_cut().rebuilds() == rebuilds {
        assert!(frames < limit, "the cut did not swap in within {limit} frames with the count stalled");
        let mut encoder = rig.gpu.encoder("stalled frame");
        core.record(&rig.gpu, &mut encoder, &rig.r, &v4, look, PIC, None).expect("core frame");
        drop(encoder);
        frames += 1;
    }
    assert!(!core.sky_cut().last_rebuild_frames().1, "a rebuild is still under way after the swap");
    assert!(core.sky_cut().stats().is_none(), "a count came back: the readback was not stalled");
    assert!(frames > 1, "the quarter budget rebuilt in one frame");
}

/// The highest cell the picture shows (the surface output's terrain and stamped cells).
fn highest(shot: &Shot) -> u32 {
    shot.surface.iter().filter(|s| kind(**s) != 0).map(|s| (s[0] >> 12) & 511).max().unwrap_or(0)
}

/// **The picture after a change of unknown extent.** The counted lidded world shows its cut
/// at 5; a pillar is dug (a change of unknown extent: the count is dropped and asked again)
/// and the cut moves to 4 with a budget of a quarter of the rebuild on the bound without
/// counts. Until the rebuild swaps in, every frame still shows the cut at 5 (cells at 5 drawn);
/// the frame it swaps in shows the cut at 4 (nothing above 4) and is the per-pixel fan's
/// picture exactly. Rejects a swap before the fan is whole and a rebuild planned without
/// counts that misses cells.
#[test]
fn a_bounded_rebuild_after_an_unknown_change_swaps_in_the_per_pixel_fan() {
    let Some(mut rig) = rig() else { return };
    let a = staged(lidded(true));
    let b = edited(&a, &[(CellBox { x: 20..22, y: 2..6, z: 12..14 }, false)]);
    let views = slicer_views();
    let (v5, v4) = (sliced(&views[1], Some(5)), sliced(&views[1], Some(4)));
    let look = plain();
    rig.load(&a);
    let mut core = rig.core();
    for _ in 0..3 {
        rig.shot(&mut core, &v5, look);
    }
    rig.load(&b);
    core.update_tiles(&rig.gpu, &[TileBox { x: 19..23, z: 11..15 }]).unwrap();
    let whole = core.sky_cut().steps_of(&[([0, 0, 0], [W, 4, D])], look.skip);
    core.sky_cut().set_cell_steps(whole / 4 + 1);
    let rebuilds = core.sky_cut().rebuilds();
    let mut during = Vec::new();
    let last = loop {
        assert!(during.len() < 64, "the rebuild did not finish in 64 frames");
        let shot = rig.shot(&mut core, &v4, look);
        if core.sky_cut().rebuilds() > rebuilds {
            break shot;
        }
        during.push(shot);
    };
    assert!(!during.is_empty(), "the quarter budget rebuilt in one frame");
    for (i, shot) in during.iter().enumerate() {
        assert_eq!(highest(shot), 5, "frame {i} of the rebuild does not show the old cut at 5");
    }
    assert_eq!(highest(&last), 4, "the swapped-in frame does not show the cut at 4");
    core.sky_cut().set_per_pixel(true);
    let reference = rig.shot(&mut core, &v4, look);
    core.sky_cut().set_per_pixel(false);
    let differ = (0..last.surface.len()).filter(|&p| last.rgba[4 * p..4 * p + 3] != reference.rgba[4 * p..4 * p + 3]).count();
    assert_eq!(differ, 0, "the swapped-in fan differs from the per-pixel fan at {differ} pixels");
    rig.no_errors();
}
