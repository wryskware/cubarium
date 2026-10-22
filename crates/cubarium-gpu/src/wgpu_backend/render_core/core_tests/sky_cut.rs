//! RENDER-TESTS-A: independent checks of SKY-CUT (`render_core/skycut.rs`,
//! `shaders/rcore_skycut.wgsl`): the slicer's sky fan cast once a cell and read by both
//! primaries is the per-pixel fan exactly, and goes stale when what it depends on changes (the
//! terrain under the cut, through `update_tiles` and the frame's `record_tiles`, and the cut's
//! level), and not otherwise.
//!
//! Oracle: the per-pixel fan (`SkyCut::set_per_pixel(true)`, the reference the module keeps),
//! drawn right after each cached frame of the same world, view and cut. The cached frame is
//! always drawn first after a change, so a cache that missed the change still holds the old
//! world's fan when it is read. A child of `core_tests`; the GPU tests skip without an
//! adapter.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::skycut::CellBox;
use crate::wgpu_backend::render_core::{MESH_4X, Primary, TerrainChange};

/// The lidded world (pillars under a lid over everything) with the sky plane staged as the
/// packer stages it, so the floor under the lid is sky-dark in the plane and the cut's fan is
/// what lights it.
fn staged(mut s: Scene) -> Scene {
    s.sky = fan_sky_plane(&s);
    s
}

/// The cached frame, then the per-pixel reference, of the same world, view and cut: the
/// pixels whose colour differs at all, and the cached picture. Ends on a cached frame.
fn cached_vs_per_pixel(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> (usize, Shot) {
    let shot = |core: &mut RenderCore| {
        if matches!(look.primary, Primary::Mesh { .. }) {
            core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
        }
        rig.shot(core, view, look)
    };
    assert!(!core.sky_cut().per_pixel());
    let cached = shot(core);
    core.sky_cut().set_per_pixel(true);
    let reference = shot(core);
    core.sky_cut().set_per_pixel(false);
    // Settle back on the cache: leaving the reference changes the key, so this frame rebuilds
    // it, and the next change is the only thing that can (a cached frame drawn right after a
    // change reads whatever the cache then holds).
    let _ = shot(core);
    let differ = (0..cached.surface.len()).filter(|&p| cached.rgba[4 * p..4 * p + 3] != reference.rgba[4 * p..4 * p + 3]).count();
    (differ, cached)
}

fn changed(a: &Shot, b: &Shot) -> usize {
    (0..a.surface.len()).filter(|&p| a.rgba[4 * p..4 * p + 3] != b.rgba[4 * p..4 * p + 3]).count()
}

/// On the ray and the mesh primary at 4x, under a cut through the lidded world: the cached fan
/// draws the per-pixel fan's picture exactly (0 pixels differ), after the first build; after a
/// pillar under the cut is dug away (the waited `update_tiles`); after the cut moves down a
/// level and back; and after a new pillar is uploaded and its bricks recorded into the frame's
/// encoder (`record_tiles`, the app's async path). Each change shows in the picture (so a stale
/// fan would be read), and a frame with nothing changed rebuilds nothing. Rejects a cache keyed
/// without the cut's level, a brick patch (either path) that leaves it standing, a cache that
/// one primary reads stale while the other rebuilds it, and a rebuild every frame.
#[test]
fn the_cached_sky_fan_is_the_per_pixel_fan_and_follows_the_terrain_and_the_cut() {
    let Some(mut rig) = rig() else { return };
    let a = staged(lidded(true));
    // B: the pillar at (20, 12) dug away under the cut. C: a new pillar at (28, 16).
    let mut b = a.clone();
    for z in 12..14 {
        for x in 20..22 {
            for y in 2..=5 {
                b.cells[idx(x, y, z)] = VoxelTexel::default();
            }
        }
    }
    let b = staged(b);
    let mut c = b.clone();
    for z in 16..18 {
        for x in 28..30 {
            for y in 2..=4 {
                c.solid(x, y, z, 2);
            }
        }
    }
    let c = staged(c);
    let views = slicer_views();
    for (what, primary) in [("ray", Primary::Ray), ("mesh 4x", MESH_4X)] {
        let look = CoreLook { primary, ..plain() };
        rig.load(&a);
        let mut core = rig.core();
        for (i, v) in views.iter().enumerate() {
            let v5 = sliced(v, Some(5));
            let (d, _) = cached_vs_per_pixel(&rig, &mut core, &a, &v5, look);
            assert_eq!(d, 0, "{what}, view {i}: the first cached fan differs from the per-pixel fan at {d} pixels");
            // Settled on the cache: a frame with nothing changed must not rebuild it.
            let settled = core.sky_cut().rebuilds();
            let again = rig.shot(&mut core, &v5, look);
            assert_eq!(core.sky_cut().rebuilds(), settled, "{what}, view {i}: a frame with nothing changed rebuilt the fan");
            assert!(changed(&again, &rig.shot(&mut core, &v5, look)) == 0, "{what}, view {i}: two frames of one world differ");
        }

        // The terrain under the cut changes (the waited path).
        let v5 = sliced(&views[0], Some(5));
        let (_, at_a) = cached_vs_per_pixel(&rig, &mut core, &a, &v5, look);
        rig.load(&b);
        core.update_tiles(&rig.gpu, &[TileBox { x: 19..23, z: 11..15 }]).unwrap();
        let (d, at_b) = cached_vs_per_pixel(&rig, &mut core, &b, &v5, look);
        assert!(changed(&at_a, &at_b) > 0, "{what}: digging the pillar changed nothing in view");
        assert_eq!(d, 0, "{what}: after update_tiles the cached fan differs from the per-pixel fan at {d} pixels");

        // The cut moves down a level, and back.
        for level in [4, 5] {
            let vl = sliced(&views[1], Some(level));
            let (d, _) = cached_vs_per_pixel(&rig, &mut core, &b, &vl, look);
            assert_eq!(d, 0, "{what}: cut at {level}: the cached fan differs from the per-pixel fan at {d} pixels");
        }
        let (_, at4) = cached_vs_per_pixel(&rig, &mut core, &b, &sliced(&views[1], Some(4)), look);
        let (_, at5) = cached_vs_per_pixel(&rig, &mut core, &b, &sliced(&views[1], Some(5)), look);
        assert!(changed(&at4, &at5) > 0, "{what}: the cut's level changed nothing in view");

        // The frame's own brick patch (the app's async path).
        let (_, at_b) = cached_vs_per_pixel(&rig, &mut core, &b, &v5, look);
        rig.load(&c);
        let mut encoder = rig.gpu.encoder("record tiles");
        core.record_tiles(&rig.gpu, &mut encoder, Some(&[TileBox { x: 27..31, z: 15..19 }]));
        rig.gpu.queue.submit([encoder.finish()]);
        let (d, at_c) = cached_vs_per_pixel(&rig, &mut core, &c, &v5, look);
        assert!(changed(&at_b, &at_c) > 0, "{what}: the new pillar changed nothing in view");
        assert_eq!(d, 0, "{what}: after record_tiles the cached fan differs from the per-pixel fan at {d} pixels");
    }
    rig.no_errors();
}

/// The loop steps [`skycut::plan_frames`] counts for a whole rebuild under a cut at `top`.
fn whole_steps(top: u32) -> u64 {
    let costs = crate::wgpu_backend::render_core::skycut::cell_costs((W, H, D));
    (0..D).flat_map(|z| (0..top).map(move |y| (y, z))).map(|(y, z)| u64::from(costs[(z * H + y) as usize]) * u64::from(W)).sum()
}

/// Cached frames of `view` until no rebuild is under way: each frame's picture while one is
/// (none of them the last), and the last frame's picture.
fn until_whole(rig: &Rig, core: &mut RenderCore, scene: &Scene, view: &CoreView, look: CoreLook) -> (Vec<Shot>, Shot) {
    let mut during = Vec::new();
    for _ in 0..64 {
        if matches!(look.primary, Primary::Mesh { .. }) {
            core.sync_meshes(&rig.gpu, &rig.r, &scene.cells).expect("sync meshes");
        }
        let shot = rig.shot(core, view, look);
        if !core.sky_cut().last_rebuild_frames().1 {
            return (during, shot);
        }
        during.push(shot);
    }
    panic!("the rebuild did not finish in 64 frames");
}

/// SKYCUT-BOUND: with a budget of about a quarter of a whole rebuild's steps, moving the cut
/// down a level casts the new fan over several frames; every frame until the last draws the
/// old level's picture exactly (the old cut and its fan, nothing half cast), and the last draws
/// the new level's per-pixel picture exactly. On the ray and the mesh primary. Rejects frames
/// drawn at the new level over a half-cast fan, a swap before the fan is whole, a bounded
/// rebuild that differs from the one-frame one, and a budget that is not followed.
#[test]
fn a_bounded_rebuild_shows_the_old_cut_until_the_new_one_is_whole() {
    let Some(mut rig) = rig() else { return };
    let a = staged(lidded(true));
    let views = slicer_views();
    for (what, primary) in [("ray", Primary::Ray), ("mesh 4x", MESH_4X)] {
        let look = CoreLook { primary, ..plain() };
        rig.load(&a);
        let mut core = rig.core();
        let (v5, v4) = (sliced(&views[1], Some(5)), sliced(&views[1], Some(4)));
        // Today's pictures, rebuilt in one frame: the cut at 4 per pixel, and at 5 cached (the
        // core is left on it).
        core.sky_cut().set_per_pixel(true);
        let new = rig.shot(&mut core, &v4, look);
        core.sky_cut().set_per_pixel(false);
        let (d, old5) = cached_vs_per_pixel(&rig, &mut core, &a, &v5, look);
        assert_eq!(d, 0, "{what}: the one-frame fan at 5 differs from the per-pixel fan");
        assert!(changed(&old5, &new) > 0, "{what}: the levels must differ in view");

        // Bounded: about four frames for the cut at 4.
        let budget = whole_steps(5) / 4 + 1;
        core.sky_cut().set_cell_steps(budget);
        let (during, last) = until_whole(&rig, &mut core, &a, &v4, look);
        let (frames, _) = core.sky_cut().last_rebuild_frames();
        assert!(during.len() >= 2, "{what}: a quarter budget rebuilt in {} frames", during.len() + 1);
        assert_eq!(frames, during.len() as u64 + 1, "{what}: the rebuild's frames are the frames drawn");
        assert!(frames <= whole_steps(5).div_ceil(budget) + 2, "{what}: {frames} frames for a quarter budget");
        for (i, shot) in during.iter().enumerate() {
            assert_eq!(changed(shot, &old5), 0, "{what}: frame {i} of the rebuild is not the old cut's picture");
        }
        assert_eq!(changed(&last, &new), 0, "{what}: the swapped-in fan differs from the per-pixel fan at 4");
    }
    rig.no_errors();
}

/// SKYCUT-BOUND: a partial rebuild (a pillar under the cut dug away) over several frames is
/// cast over a copy of the cells: once whole, the picture is the per-pixel fan's exactly, and
/// it was partial. Rejects a second buffer that starts empty (the cells outside the dig's
/// cones would be lost) and a copy that misses the swap.
#[test]
fn a_bounded_partial_rebuild_draws_the_per_pixel_fan() {
    let Some(mut rig) = rig() else { return };
    let a = staged(lidded(true));
    let mut b = a.clone();
    for z in 12..14 {
        for x in 20..22 {
            for y in 2..=5 {
                b.cells[idx(x, y, z)] = VoxelTexel::default();
            }
        }
    }
    let b = staged(b);
    let views = slicer_views();
    for (what, primary) in [("ray", Primary::Ray), ("mesh 4x", MESH_4X)] {
        let look = CoreLook { primary, ..plain() };
        rig.load(&a);
        let mut core = rig.core();
        let v5 = sliced(&views[0], Some(5));
        let _ = until_whole(&rig, &mut core, &a, &v5, look);
        let (_, partial0) = core.sky_cut().last_rebuild_cells();
        // A budget well under the dig's cones: several frames.
        core.sky_cut().set_cell_steps(whole_steps(6) / 40 + 1);
        // Told the dig's cells (DIG-PATH), as the slicer's edits are: `update_tiles` alone
        // says the terrain moved somewhere unknown and recasts everything.
        rig.load(&b);
        let dug = [CellBox { x: 20..22, y: 2..6, z: 12..14 }];
        core.update_tiles_with(&rig.gpu, &[TileBox { x: 19..23, z: 11..15 }], TerrainChange::Cells(&dug)).unwrap();
        let (during, last) = until_whole(&rig, &mut core, &b, &v5, look);
        let (_, partial1) = core.sky_cut().last_rebuild_cells();
        assert_eq!(partial1, partial0 + 1, "{what}: the dig's rebuild was not partial");
        assert!(!during.is_empty(), "{what}: the bounded partial rebuild took one frame");
        core.sky_cut().set_per_pixel(true);
        let reference = rig.shot(&mut core, &v5, look);
        core.sky_cut().set_per_pixel(false);
        assert_eq!(changed(&last, &reference), 0, "{what}: the bounded partial rebuild differs from the per-pixel fan");
    }
    rig.no_errors();
}
