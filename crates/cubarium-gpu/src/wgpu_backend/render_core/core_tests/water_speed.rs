//! WATER-SPEED-TESTS: independent checks of WATER-SPEED (the water's surfaces in chunks of a
//! pool that grows, an edit rebuilding the chunks it touches; the water shade sharing a texel's
//! terms through a workgroup hash table placed by owner rank; the mirror's rays in hardware).
//!
//! Oracles: the CPU boundary of the water's boxes (`super::boundary`, worked from the cells);
//! face counts worked by hand (Astra's fixture: 26 faces a six-cell column); a fresh core built
//! on the edited world; the same picture drawn with every pixel in another workgroup (rays
//! made of small dyadic numbers, so the shifted picture's rays are the same floats); the
//! same frame drawn twice; the march, which stays the hardware mirror's reference. Never from
//! recorded pictures. A child of `core_tests::water::raster`, sharing its rig, scenes and
//! oracle. GPU tests skip without an adapter; the hardware ones also without ray queries
//! (`cargo nextest run -p cubarium-gpu --features rtx water_speed`). Pictures at most 104 x 68.
#![forbid(unsafe_code)]

use super::*;
use crate::wgpu_backend::render_core::camera::RayMap;
use crate::wgpu_backend::render_core::{SunPath, TerrainChange};

// --- Astra's fixture (D3) ---------------------------------------------------------------------

/// Astra's 16 x 8 x 16 fixture laid in the strip's chunk (0, 0) (x 0..16, z 0..16) with nothing
/// else in the world, once a layer per entry of `bases`: full water in the 64 columns at even x
/// and z, each six cells tall from `base` with air under it. Each column is a box open to air
/// on every side: 1 top + 1 floor + 4 sides x 6 cells = 26 faces, 1,664 a layer.
fn columns(bases: &[u32]) -> Scene {
    let mut s = Scene::empty();
    for &base in bases {
        for z in (0..16).step_by(2) {
            for x in (0..16).step_by(2) {
                for y in base..base + 6 {
                    wet(&mut s, x, y, z, 255);
                }
            }
        }
    }
    s
}

/// What the layer holds, as one set, after asserting no quad is stored twice and no draw
/// reaches past its range.
fn stored_set(rig: &Rig, core: &RenderCore, what: &str) -> BTreeSet<Quad> {
    let list = built_quads(rig, core);
    let set: BTreeSet<Quad> = list.iter().copied().collect();
    assert_eq!(set.len(), list.len(), "{what}: a quad stored twice");
    set
}

fn column_view() -> CoreView {
    CoreCamera::perspective([8.0, 8.0, 8.0], 30.0, 35.0, 40.0, 42.0).view(PIC)
}

/// **(D3) Astra's fixture through the production layer is drawn whole on its first frame**:
/// its 1,664 faces (worked by hand, and the CPU boundary's count) all sit in one 16 x 16 chunk,
/// more than an even share of the first room (4 quads a column: 3,840 here, 640 a chunk) but
/// within the room itself, so no growth is owed: the first frame stores exactly the
/// boundary, counts what it stores, draws what it stores (the draw count is the stored count)
/// and reports nothing without room. Rejects a fixed room per chunk or per column (Astra's
/// 4·w·d over 16 x 16 columns), faces dropped by append order, and a draw count past the
/// stored faces.
#[test]
fn astras_column_fixture_is_drawn_whole_on_its_first_frame() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let scene = columns(&[1]);
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let look = wlook(true);
    let want = boundary(&scene, H, look.stream);
    assert_eq!(want.len(), 64 * 26, "the CPU boundary of Astra's fixture");
    frame(&rig, &mut core, &column_view(), look, PIC);
    let got = stored_set(&rig, &core, "first frame");
    let missing = want.difference(&got).count();
    let extra = got.difference(&want).count();
    assert!(missing == 0 && extra == 0, "first frame: {} stored of {} faces: {missing} missing, {extra} not faces", got.len(), want.len());
    let stored = core.water_stored(&rig.gpu).unwrap();
    let (drawn, room) = core.water_quads(&rig.gpu).unwrap();
    assert!(want.len() as u32 <= room, "the fixture was meant to fit the first room ({room})");
    assert_eq!(stored.overflow, 0, "faces reported without room in a pool that holds them");
    assert_eq!(stored.counted as usize, want.len(), "the build counted other faces than the boundary's");
    assert_eq!(drawn as usize, got.len(), "the draws take {drawn} quads, {} are stored", got.len());
    rig.no_errors();
}

// --- the pool outgrown mid-session ------------------------------------------------------------

/// A puddle far from chunk (0, 0) (and Astra's fixture at `bases` in chunk (0, 0)); then the
/// fixture three layers tall (y 1, 9, 17: 4,992 faces, more than the first room of 3,840)
/// there, by one edit.
fn before_growth(bases: &[u32]) -> Scene {
    let mut s = columns(bases);
    s.solid(30, 1, 20, PALE);
    wet(&mut s, 30, 2, 20, 255);
    s
}
fn after_growth() -> Scene {
    let mut s = columns(&[1, 9, 17]);
    s.solid(30, 1, 20, PALE);
    wet(&mut s, 30, 2, 20, 255);
    s
}

/// One frame of the grown scene: the boundary's faces it does not store, and the pixels a
/// fresh core's settled frame shows water at that this frame does not; and against the frame
/// before the edit: whether it stores exactly what that frame did, and the pixels whose water
/// depth differs from it.
struct Lost {
    faces: usize,
    pixels: usize,
    as_before: bool,
    changed: usize,
}

/// Settle on [`before_growth`], add the layers by one `update_tiles`, and draw `frames` frames;
/// what each lost against the CPU boundary and against a fresh core settled on the new world.
fn grow_mid_session(bases: &[u32], frames: usize) -> Option<Vec<Lost>> {
    let mut rig = wrig(wparams(false))?;
    let look = wlook(true);
    let view = column_view();
    let a = before_growth(bases);
    rig.stage_wet(&a, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &a, &[grey()]);
    let mut before = None;
    for _ in 0..3 {
        before = Some(frame(&rig, &mut core, &view, look, PIC));
    }
    let before = before.unwrap();
    let before_set = stored_set(&rig, &core, "before");
    assert_eq!(before_set, boundary(&a, H, look.stream), "before the edit");
    let room = core.water_stored(&rig.gpu).unwrap().pool;

    let b = after_growth();
    let want = boundary(&b, H, look.stream);
    assert!(want.len() as u32 > room, "the edit must outgrow the room: {} faces, room {room}", want.len());
    rig.stage_wet(&b, &[grey()]);
    core.update_tiles(&rig.gpu, &[TileBox { x: 0..16, z: 0..16 }]).unwrap();
    let mut shots = Vec::new();
    for _ in 0..frames {
        let shot = frame(&rig, &mut core, &view, look, PIC);
        let got = stored_set(&rig, &core, "after the edit");
        shots.push((want.difference(&got).count(), got == before_set, shot.depth));
    }

    // A fresh core on the grown world, settled (its own first frame may grow its pool too).
    let mut fresh = rig.core();
    fresh.rebuild_bricks(&rig.gpu).unwrap();
    let mut settled = None;
    for _ in 0..4 {
        settled = Some(frame(&rig, &mut fresh, &view, look, PIC));
    }
    let settled = settled.unwrap();
    assert_eq!(stored_set(&rig, &fresh, "fresh"), want, "a fresh core settled on the grown world is not the boundary");
    let wet_px = settled.depth.iter().filter(|&&d| d < NONE).count();
    assert!(wet_px > 1000, "the columns fill only {wet_px} pixels");
    rig.no_errors();
    Some(
        shots
            .into_iter()
            .map(|(faces, as_before, depth)| Lost {
                faces,
                pixels: (0..depth.len()).filter(|&p| settled.depth[p] < NONE && (depth[p] - settled.depth[p]).abs() > 1e-3).count(),
                as_before,
                changed: (0..depth.len()).filter(|&p| (depth[p] - before.depth[p]).abs() > 1e-3).count(),
            })
            .collect(),
    )
}

/// **(D3) Water added mid-session past the pool's room is whole again once the pool grows**:
/// after the edit, within two more frames every face of the CPU boundary is stored and the
/// water's depth image is a fresh core's, pixel for pixel. Rejects a pool that never grows
/// after its chunks hold ranges, a relayout that keeps stale ranges, and growth that loses the
/// chunks the edit did not touch.
#[test]
fn a_pool_outgrown_mid_session_is_whole_within_two_frames_and_a_fresh_cores() {
    let Some(lost) = grow_mid_session(&[], 3) else { return };
    let last = &lost[2];
    assert!(
        last.faces == 0 && last.pixels == 0,
        "two frames after the growth: {} faces, {} water pixels missing (per frame: {:?})",
        last.faces,
        last.pixels,
        lost.iter().map(|l| (l.faces, l.pixels)).collect::<Vec<_>>()
    );
}

/// **(D3) No water pops while an edit outgrows the pool** (was the DEFECT
/// `defect_no_water_goes_missing_on_the_frame_an_edit_outgrows_the_pool`). The edit's own
/// frames, before the read-back of its counts has grown the pool, cannot hold its new faces
/// (the pool is too small, and sizing it then would need the frame to wait on the GPU); what
/// they draw is the last whole build: exactly the quads the frame before the edit stored (here
/// one layer of the fixture, which the edit makes three, so the chunk had a range to clamp to)
/// and, the edit adding water over air, its water depth pixel for pixel. Every frame after the edit
/// is either that or the fresh core's whole picture, never a part of one (water that goes
/// missing, then pops in), and the third is the fresh core's. Rejects draws clamped to the old
/// ranges (a subset of the new faces, in whatever order they were appended).
#[test]
fn no_water_goes_missing_while_an_edit_outgrows_the_pool() {
    let Some(lost) = grow_mid_session(&[1], 3) else { return };
    let per_frame: Vec<_> = lost.iter().map(|l| (l.faces, l.pixels, l.as_before, l.changed)).collect();
    for (i, l) in lost.iter().enumerate() {
        let whole_new = l.faces == 0 && l.pixels == 0;
        let whole_old = l.as_before && l.changed == 0;
        assert!(whole_new || whole_old, "frame {i} after the edit is neither the last whole build nor the new one (faces missing, pixels missing, stores as before, pixels changed): {per_frame:?}");
    }
    assert!(lost[2].faces == 0 && lost[2].pixels == 0, "not whole two frames after the growth: {per_frame:?}");
}

// --- edits at chunk corners and across the seam (R2) -----------------------------------------

/// Puddles in all six chunks of the 40 x 24 strip (so a whole-layer rebuild is told apart), on
/// the ground at y 2.
fn puddles() -> Scene {
    let mut s = ground(DARK);
    for (x0, z0) in [(4u32, 4u32), (20, 4), (34, 2), (4, 19), (20, 19), (34, 19)] {
        for x in x0..x0 + 3 {
            for z in z0..z0 + 2 {
                wet(&mut s, x, 2, z, 255);
            }
        }
    }
    s
}

/// Apply `edit` (cells changed under `tile` alone) to `scene` by `record_tiles` (the free
/// camera's path) and draw a frame; then assert the stored faces are the CPU boundary and a
/// fresh core's, and that the build rebuilt at least `need` chunks (those whose faces the edit
/// changes, worked from the cells) and not the whole layer.
fn edit_and_check(what: &str, scene: &mut Scene, edit: impl Fn(&mut Scene), tile: TileBox, need: u32) {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let look = wlook(true);
    let view = CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 50.0, 40.0, 50.0).view(PIC);
    rig.stage_wet(scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, scene, &[grey()]);
    frame(&rig, &mut core, &view, look, PIC);
    frame(&rig, &mut core, &view, look, PIC);
    assert_eq!(core.water_built_chunks(), 0, "{what}: a frame with no edit rebuilt chunks");
    let all = 3 * 2; // the strip's chunks: 40 / 16 rounded up, by 24 / 16 rounded up

    edit(scene);
    rig.stage_wet(scene, &[grey()]);
    let mut encoder = rig.gpu.encoder("test record tiles");
    core.record_tiles(&rig.gpu, &mut encoder, Some(&[tile]));
    rig.gpu.queue.submit([encoder.finish()]);
    frame(&rig, &mut core, &view, look, PIC);
    let built = core.water_built_chunks();
    let got = stored_set(&rig, &core, what);
    let want = boundary(scene, H, look.stream);
    let missing: Vec<_> = want.difference(&got).take(4).collect();
    let stale: Vec<_> = got.difference(&want).take(4).collect();
    assert!(missing.is_empty() && stale.is_empty(), "{what}: after the edit ({built} chunks rebuilt) missing e.g. {missing:?}, stale e.g. {stale:?}");

    let mut fresh = rig.core();
    fresh.rebuild_bricks(&rig.gpu).unwrap();
    frame(&rig, &mut fresh, &view, look, PIC);
    assert!(stored_set(&rig, &fresh, "fresh") == got, "{what}: the edited layer is not a fresh core's");
    assert!(built >= need && built < all, "{what}: {built} chunks rebuilt; the edit changes faces in {need}, the layer has {all}");
    rig.no_errors();
}

/// **(R2) An edit at a corner of four chunks rebuilds the chunks whose faces it changes**:
/// water at (16, 2, 15), (15, 2, 16) and (16, 2, 16), then (15, 2, 15) filled, its tile that
/// one cell. The new cell's own faces are in chunk (0, 0); its neighbours' faces toward it go,
/// in chunks (1, 0) and (0, 1). Rejects a rebuild of the tile's own chunk alone (no margin), a
/// margin applied on one axis only, and a whole-layer rebuild.
#[test]
fn an_edit_at_a_chunk_corner_rebuilds_its_neighbours_and_equals_a_fresh_build() {
    let mut scene = puddles();
    for (x, z) in [(16, 15), (15, 16), (16, 16)] {
        wet(&mut scene, x, 2, z, 255);
    }
    edit_and_check("corner", &mut scene, |s| wet(s, 15, 2, 15, 255), TileBox { x: 15..16, z: 15..16 }, 3);
}

/// **(R2) An edit at the ring's seam rebuilds both sides**: water at x 39 (chunk 2) beside a
/// fill at x 0 (chunk 0), its tile x 0..1; and a tile given past the ring's end (x 39..41, the
/// cells x 39 and 0) between water at x 38 and x 1. Rejects a margin that does not wrap (the
/// face of x 39 toward x 0 kept), a tile past the ring dropped or clamped, and a whole-layer
/// rebuild.
#[test]
fn an_edit_at_the_ring_seam_rebuilds_both_sides() {
    let mut scene = puddles();
    wet(&mut scene, 39, 2, 12, 255);
    edit_and_check("fill at x 0", &mut scene, |s| wet(s, 0, 2, 12, 255), TileBox { x: 0..1, z: 12..13 }, 2);

    let mut scene = puddles();
    wet(&mut scene, 38, 2, 9, 255);
    wet(&mut scene, 1, 2, 9, 255);
    edit_and_check(
        "fill at x 39 and 0, tile past the ring",
        &mut scene,
        |s| {
            wet(s, 39, 2, 9, 255);
            wet(s, 0, 2, 9, 255);
        },
        TileBox { x: 39..41, z: 9..10 },
        2,
    );
}


// --- a water-only change (DIG-PATH's TerrainChange::None, merged with WATER-SPEED) ------------

/// **A water-only change rebuilds the water chunks it touches and never the terrain's sky fan**:
/// water added at (5, 2, 7) beside the puddle in chunk (0, 0), the view cut at level 4, handed over as
/// `TerrainChange::None` through `record_tiles_with` (the app's async path) and through
/// `update_tiles_with`. After each: the stored faces are the CPU boundary, more than none and
/// fewer than all of the six chunks were rebuilt, and the sky cut made no rebuild; the same
/// change as `TerrainChange::Unknown` does make one (so the count would show a refired fan).
/// Rejects a water-only change that rebuilds the whole water layer (`mark_stale`) or the fan.
#[test]
fn a_water_only_change_rebuilds_its_water_chunks_and_not_the_sky_fan() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let look = wlook(true);
    // Cut at level 4 (the fan is cast only under the slicer's cut), above the water at y 2.
    let view = CoreView { slice: Some(4), ..CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 50.0, 40.0, 50.0).view(PIC) };
    let tile = TileBox { x: 5..6, z: 7..8 };
    let all = 3 * 2;
    for how in ["record_tiles_with", "update_tiles_with", "unknown"] {
        let mut scene = puddles();
        rig.stage_wet(&scene, &[grey()]);
        let mut core = rig.core();
        rig.load_wet(&mut core, &scene, &[grey()]);
        frame(&rig, &mut core, &view, look, PIC);
        frame(&rig, &mut core, &view, look, PIC);
        let fans = core.sky_cut().rebuilds();
        assert!(fans > 0, "{how}: the sky fan was never cast, so a refire could not show");
        frame(&rig, &mut core, &view, look, PIC);
        assert_eq!(core.sky_cut().rebuilds(), fans, "{how}: a frame with no change recast the fan");

        wet(&mut scene, 5, 2, 7, 255);
        rig.stage_wet(&scene, &[grey()]);
        match how {
            "record_tiles_with" => {
                let mut encoder = rig.gpu.encoder("test water-only tiles");
                core.record_tiles_with(&rig.gpu, &mut encoder, Some(&[tile.clone()]), TerrainChange::None);
                rig.gpu.queue.submit([encoder.finish()]);
            }
            "update_tiles_with" => {
                core.update_tiles_with(&rig.gpu, &[tile.clone()], TerrainChange::None).unwrap();
            }
            _ => {
                let mut encoder = rig.gpu.encoder("test unknown tiles");
                core.record_tiles_with(&rig.gpu, &mut encoder, Some(&[tile.clone()]), TerrainChange::Unknown);
                rig.gpu.queue.submit([encoder.finish()]);
            }
        }
        frame(&rig, &mut core, &view, look, PIC);
        let built = core.water_built_chunks();
        let got = stored_set(&rig, &core, how);
        assert_eq!(got, boundary(&scene, H, look.stream), "{how}: the stored faces after the change are not the boundary");
        assert!(built >= 1 && built < all, "{how}: {built} of {all} water chunks rebuilt");
        let refired = core.sky_cut().rebuilds() - fans;
        if how == "unknown" {
            assert!(refired > 0, "the control: a change of unknown terrain did not recast the fan");
        } else {
            assert_eq!(refired, 0, "{how}: a water-only change recast the sky fan");
        }
    }
    rig.no_errors();
}

// --- the shade's sharing ---------------------------------------------------------------------

/// A lake (y 2..3 full, part-full tops on a diagonal band: another plane) with pale pillars on
/// a 4-cell lattice standing out of it to y 7, so the surface's texels differ in their terms
/// (the pillars' sun shadows and sky light) and the mirror meets pillar faces.
fn pillared_lake() -> Scene {
    let mut s = ground(DARK);
    for z in 2..22 {
        for x in 0..W {
            wet(&mut s, x, 2, z, 255);
            wet(&mut s, x, 3, z, if (x + z) % 7 < 2 { 128 } else { 255 });
        }
    }
    for z in (3..22).step_by(4) {
        for x in (1..W).step_by(4) {
            for y in 2..8 {
                s.solid(x, y, z, PALE);
            }
        }
    }
    s
}

/// A parallel view of small dyadic numbers looking down at 45 degrees, `px` voxels a pixel
/// across, whose pixel `(x + dx, y + dy)` has the ray of pixel `(x, y)` of the view with no
/// shift, the same floats: the origin moves by whole steps of exactly representable vectors.
fn dyadic_view(px: f32, size: (u32, u32), shift: (u32, u32)) -> CoreView {
    let a = [px, 0.0, 0.0];
    let b = [0.0, -px, -px];
    // The centre ray of the unshifted 96 x 64 view meets (20, 4, 12); its origin 20 cells back.
    let centre = [20.0, 24.0, -8.0];
    let (qx, qy) = (48.0 + shift.0 as f32, 32.0 + shift.1 as f32);
    let origin = [centre[0] - a[0] * qx, centre[1] - b[1] * qy, centre[2] - b[2] * qy];
    let rays = RayMap { origin, origin_x: a, origin_y: b, dir: [0.0, -1.0, 1.0], dir_x: [0.0; 3], dir_y: [0.0; 3], reach: 128.0 };
    CoreView::parallel(rays, None, size)
}

/// **The water shade's sharing gives the picture of each pixel shaded alone, whatever pixels
/// share its workgroup.** The pillared lake with the mirror on, at the app's mesh primary (4
/// samples: pixels at texel corners meet up to four texels on one plane), drawn 96 x 64 and
/// again 104 x 68 with every pixel moved by (8, 4): every 16 x 8 workgroup now holds other
/// pixels, so other texels share slots, own them and outnumber the 32 slots. At two zooms (a
/// texel to several pixels: many askers a texel; four texels a pixel: the table crowded and the
/// slots overflowing), every pixel off the picture's border is the shifted picture's byte for byte
/// save at most 1% (the raster's view-projection is not dyadic: its edges may round a
/// sample to the other side), and many water pixels are compared. The same frame twice is the
/// same bytes. (Water fills a quarter of the wider view.) Rejects terms read from another texel's slot (slots not by owner rank, or two
/// keys of one hash entry merged), a picture that hangs on thread or workgroup order, and a
/// third or fourth texel without a slot dropped instead of listed.
#[test]
fn the_water_shades_sharing_does_not_depend_on_who_shares_the_workgroup() {
    let Some(mut rig) = wrig(wparams(true)) else { return };
    let scene = pillared_lake();
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let look = CoreLook { primary: MESH_4X, ..wlook(true) };
    let big = (PIC.0 + 8, PIC.1 + 4);
    for px in [0.0625f32, 0.5] {
        let a = frame(&rig, &mut core, &dyadic_view(px, PIC, (0, 0)), look, PIC);
        let again = frame(&rig, &mut core, &dyadic_view(px, PIC, (0, 0)), look, PIC);
        let changed = (0..a.depth.len()).filter(|&p| step(&a.rgba, &again.rgba, p) > 0).count();
        assert_eq!(changed, 0, "{px} voxels a pixel: the same frame twice differs at {changed} pixels");
        let b = frame(&rig, &mut core, &dyadic_view(px, big, (8, 4)), look, big);
        let (w, h) = (PIC.0 as usize, PIC.1 as usize);
        let (mut water, mut compared, mut off, mut worst) = (0, 0, 0usize, 0u8);
        for y in 2..h - 2 {
            for x in 2..w - 2 {
                let p = y * w + x;
                let q = (y + 4) * big.0 as usize + x + 8;
                compared += 1;
                if a.depth[p] < NONE {
                    water += 1;
                }
                let d = diff(&a.rgba, p, &b.rgba, q);
                worst = worst.max(d);
                if d > 0 {
                    off += 1;
                }
            }
        }
        eprintln!("{px} voxels a pixel: {off} of {compared} pixels ({water} water) differ, worst {worst}");
        assert!(water >= 1000, "{px} voxels a pixel: water at only {water} of {compared} pixels");
        assert!(off * 100 <= compared, "{px} voxels a pixel: {off} of {compared} pixels differ (worst {worst}) when the workgroups hold other pixels");
    }
    rig.no_errors();
}

// --- the mirror in hardware --------------------------------------------------------------------

/// **Without ray queries, the water asked to trace in hardware draws the march's picture byte
/// for byte**: the pillared lake with the mirror on, the app's look (the mesh at 4x, the sun
/// and the water's mirror asked of the hardware) on a device opened without ray queries. Rejects
/// a hardware water path chosen without the device, or one that draws the mirror empty where
/// it cannot trace.
#[test]
fn without_ray_queries_the_water_draws_the_marchs_mirror() {
    crate::wgpu_backend::allow_ray_queries(false);
    let Some(mut rig) = wrig(wparams(true)) else { return };
    let scene = pillared_lake();
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let view = CoreCamera::perspective([20.0, 3.0, 12.0], 20.0, 30.0, 40.0, 26.0).view(PIC);
    let look = CoreLook { primary: MESH_4X, ..wlook(true) };
    let hw = frame(&rig, &mut core, &view, CoreLook { sun: SunPath::Hardware, ..look }, PIC);
    assert!(!core.hardware_sun_drawn(), "a device without ray queries says it traced");
    let march = frame(&rig, &mut core, &view, CoreLook { sun: SunPath::March, ..look }, PIC);
    let d = (0..hw.depth.len()).filter(|&p| step(&hw.rgba, &march.rgba, p) > 0).count();
    assert_eq!(d, 0, "the hardware look without ray queries differs from the march at {d} pixels");
    rig.no_errors();
}

#[cfg(feature = "rtx")]
mod traced {
    use super::super::super::super::mesh_glyphs::stamp;
    use super::*;
    use crate::wgpu_backend::allow_ray_queries;
    use crate::wgpu_backend::mesh_core::rtx::RtxPipelines;

    /// A fed trunk is present in the resolved volume alone. From the centre of the pool
    /// (20.5, 6, 12.5) the ray rises four cells and advances three in x into the trunk.
    /// From the lakebed at y=2 it advances six and misses. Four cells to the right both
    /// rays miss. Reflections and glints are off, so only the surface light should change.
    #[test]
    fn a_fed_trunk_shades_both_water_looks_under_the_traced_sun() {
        use crate::plants::PlantMotion;
        use crate::wgpu_backend::render_core::screen_water::ScreenWater;

        let mut p = wparams(false);
        p.plants = Some(PlantMotion { feed_life: true, ..Default::default() });
        p.sun = [0.6, 0.8, 0.0];
        p.bedrock = [0.0; 3];
        allow_ray_queries(true);
        let opened = wrig(p);
        allow_ray_queries(false);
        let Some(mut rig) = opened else { return };
        if !rig.gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return;
        }

        let mut pool = ground(DARK);
        for z in 10..15 {
            for x in 18..27 {
                for y in 2..6 {
                    water(&mut pool, x, y, z, 255);
                }
            }
        }
        let terrain = pool.cells.clone();
        pool.part(23, 10, 12, PART_TRUNK);
        rig.stage_wet(&pool, &[grey()]);
        let mut core = rig.core();
        assert!(core.feeds_life());
        core.rebuild_bricks(&rig.gpu).unwrap();
        core.sync_meshes(&rig.gpu, &rig.r, &terrain).unwrap();
        let app = CoreLook { primary: MESH_4X, sun: SunPath::HardwarePlantMarch, ..wlook(true) };
        let pipes = RtxPipelines::build_for(&rig.gpu, core.mesh_pipelines(), &[app.hardware_sun_mode().unwrap()]).unwrap();
        core.set_hardware_sun(&rig.gpu, pipes).unwrap();

        let view = CoreCamera::orthographic([20.5, 6.0, 12.5], 0.0, 90.0, 8.0).view(PIC);
        let shade = (PIC.0 * (PIC.1 / 2) + PIC.0 / 2) as usize;
        let open = shade + PIC.1 as usize / 2;
        for sun in [SunPath::March, app.sun] {
            for water_screen in [Some(ScreenWater::calm()), None] {
                let wet = frame(&rig, &mut core, &view, CoreLook { sun, water_screen, ..app }, PIC);
                assert_eq!(core.hardware_sun_drawn(), sun == app.sun);
                assert!(wet.depth[shade] < NONE && wet.depth[open] < NONE, "both probes must see water");
                let (dark, light) = (wet.wet[shade][1], wet.wet[open][1]);
                // A one percent contrast clears half-float rounding by an order of magnitude.
                assert!(dark > 0.0 && dark < 0.99 * light, "{sun:?} screen={}: shaded {dark}, open {light}", water_screen.is_some());
            }
        }
        rig.no_errors();
    }

    /// The pillared lake with stamped cells for the mirror to meet: a trunk standing in the
    /// water to y 7 and a log on a pillar's top (the march's stamped bricks before a terrain
    /// face, and a stamped face with no terrain behind it in the mirror's line).
    fn mirror_scene() -> Scene {
        let mut s = pillared_lake();
        for y in 2..8 {
            stamp(&mut s, 11, y, 9, PART_TRUNK, 0, 0.0);
        }
        for x in 16..19 {
            stamp(&mut s, x, 8, 11, PART_LOG, 0, 0.0);
        }
        s
    }

    /// Mean and 99th percentile of |a - b| per RGB channel over the water's pixels, of 255.
    fn water_parity(a: &Wet, b: &Wet) -> (f64, u8, usize) {
        let px: Vec<usize> = (0..a.depth.len()).filter(|&p| a.depth[p] < NONE || b.depth[p] < NONE).collect();
        let mut d: Vec<u8> = px.iter().flat_map(|&p| (0..3).map(move |c| a.rgba[4 * p + c].abs_diff(b.rgba[4 * p + c]))).collect();
        let mean = d.iter().map(|&x| f64::from(x)).sum::<f64>() / d.len().max(1) as f64;
        d.sort_unstable();
        (mean, d.get((d.len() * 99) / 100).copied().unwrap_or(0), px.len())
    }

    /// **The water's mirror traced in hardware draws the march's mirror within the parity
    /// rule** (mean at most 0.3 of 255 and the 99th percentile at most 5, over the water's
    /// pixels) at three small views of a lake whose mirror meets terrain pillars, a stamped
    /// trunk standing in it and a log, and says it traced; the mirror is in view (the same
    /// frames with the reflections off differ at a fifth of the water pixels or more by over
    /// 4). Rejects a hardware mirror that stops at the TLAS's face and skips the stamped cells
    /// in front of it, takes a stamped face as terrain, misses faces across the ring, or draws
    /// the mirror empty.
    #[test]
    fn the_hardware_mirror_draws_the_marchs_within_parity() {
        allow_ray_queries(true);
        let opened = Gpu::open();
        allow_ray_queries(false);
        let gpu = match opened {
            Ok(gpu) => gpu,
            Err(e) => {
                eprintln!("skipped: no GPU device ({e})");
                return;
            }
        };
        if !gpu.ray_queries() {
            eprintln!("skipped: the device has no ray queries");
            return;
        }
        let p = wparams(true);
        let r = VoxelRenderer::new(&gpu, p.clone(), &VoxelTextures::empty(p.s, p.rise)).expect("renderer");
        let target = Headless::new(&gpu, &r).expect("headless target");
        let mut rig = Rig { gpu, r, target, key: 0 };
        let scene = mirror_scene();
        rig.stage_wet(&scene, &[grey()]);
        let mut core = rig.core();
        rig.load_wet(&mut core, &scene, &[grey()]);
        let pipes = RtxPipelines::build(&rig.gpu, core.mesh_pipelines()).expect("hardware pipelines");
        core.set_hardware_sun(&rig.gpu, pipes).expect("hand in the hardware sun");
        let views = [
            ("low along the lake", CoreCamera::perspective([12.0, 3.0, 10.0], 20.0, 18.0, 45.0, 18.0).view(PIC)),
            ("over the trunk", CoreCamera::orthographic([12.0, 3.0, 10.0], 200.0, 35.0, 14.0).view(PIC)),
            ("across the seam", CoreCamera::perspective([1.0, 3.0, 12.0], 90.0, 25.0, 45.0, 22.0).view(PIC)),
        ];
        let look = CoreLook { primary: MESH_4X, ..wlook(true) };
        let mut marches = Vec::new();
        let mut rows = Vec::new();
        for (what, view) in &views {
            let march = frame(&rig, &mut core, view, CoreLook { sun: SunPath::March, ..look }, PIC);
            let hw = frame(&rig, &mut core, view, CoreLook { sun: SunPath::Hardware, ..look }, PIC);
            assert!(core.hardware_sun_drawn(), "{what}: the hardware frame did not trace");
            let (mean, p99, n) = water_parity(&hw, &march);
            assert!(n > 800, "{what}: water at only {n} pixels");
            rows.push((*what, mean, p99));
            marches.push(march);
        }
        let bad: Vec<_> = rows.iter().filter(|(_, mean, p99)| *mean > 0.3 || *p99 > 5).collect();
        assert!(bad.is_empty(), "hardware mirror vs march (mean, p99) outside the rule: {bad:?} (all {rows:?})");
        rig.no_errors();

        // The mirror is in view: the same world with the reflections off, the march.
        let Some(mut dull) = wrig(wparams(false)) else { return };
        dull.stage_wet(&scene, &[grey()]);
        let mut dcore = dull.core();
        dull.load_wet(&mut dcore, &scene, &[grey()]);
        for ((what, view), march) in views.iter().zip(&marches) {
            let off = frame(&dull, &mut dcore, view, CoreLook { sun: SunPath::March, ..look }, PIC);
            let water: Vec<usize> = (0..off.depth.len()).filter(|&p| march.depth[p] < NONE).collect();
            let moved = water.iter().filter(|&&p| step(&march.rgba, &off.rgba, p) > 4).count();
            assert!(moved * 5 >= water.len(), "{what}: the mirror moves only {moved} of {} water pixels", water.len());
        }
        dull.no_errors();
    }
}
