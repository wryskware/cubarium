//! WATER-TESTS-2: independent checks of WATER-RASTER, the render core's water drawn from
//! rastered surfaces (`shaders/rcore_water_pass.wgsl`: the build (`waterCount`, `waterEmit`), `waterShade`,
//! `waterExtra`; `shaders/mesh_water.wgsl`; `mesh_core/water.rs`; the order life, water, sky in
//! `render_core.rs`). Expectations come from geometry worked by hand (the water's boxes
//! rasterised on a grid of fill rows, the standard 4x sample pattern), the other primary or a
//! supersampled picture as reference, Beer-Lambert with this module's own water numbers, and
//! differences between two frames that change one thing; never from recorded pictures.
//!
//! A child of `core_tests::water`, sharing its rig, palette, water model and readbacks. The
//! GPU tests skip without an adapter. Pictures are at most 96 x 64, references at most
//! 384 x 256 one ray a pixel.
#![forbid(unsafe_code)]

use super::*;
use crate::figures::{CLASS_NONE, FigureFrame, FigureInstance, FigureTile, FigureVoxel, PaletteEntry};
use crate::wgpu_backend::render_core::sky::SkyMap;
use std::collections::BTreeSet;

// --- the water's faces: a CPU boundary of the water's boxes ------------------------------------

/// What occupies one fill row of one cell, for the boundary.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Fine {
    Air,
    Water,
    Solid,
}

/// The rows of S cell `(x, y, z)`'s water box fills from its floor under falling-water look
/// `stream`, with cells at or over `top` cut away. The documented rule (RC-WATER, RC-STREAM):
/// each wet open cell a box up to its fill's rows; a falling cell (open, over an open cell
/// not full) in free fall (water over it, or none under it) is its whole cell under looks A
/// and C. Look B's field is not modelled here.
fn box_rows(scene: &Scene, x: i32, y: i32, z: i32, top: u32, stream: StreamLook) -> u32 {
    let s = params().s;
    if y < 0 || y >= top as i32 || z < 0 || z >= D as i32 {
        return 0;
    }
    let at = |x: i32, y: i32, z: i32| -> Option<VoxelTexel> {
        (0..H as i32).contains(&y).then(|| scene.cells[idx(x.rem_euclid(W as i32) as u32, y as u32, z as u32)])
    };
    let v = at(x, y, z).unwrap();
    if v.material() != 0 || v.0[1] == 0 {
        return 0;
    }
    let below = at(x, y - 1, z);
    let falling = y > 0 && below.is_some_and(|b| b.material() == 0 && rows(b.0[1]) < s);
    let above_wet = at(x, y + 1, z).is_some_and(|a| a.material() == 0 && a.0[1] != 0);
    let below_dry = below.is_none_or(|b| b.0[1] == 0);
    if matches!(stream, StreamLook::NoEdges | StreamLook::Sheet) && falling && (above_wet || below_dry) {
        return s;
    }
    rows(v.0[1])
}

/// One quad as the water build writes it: the cell, the face (0 -z, 1 top, 2 +z, 3 -x, 4 +x,
/// 5 floor) and the rows it spans (`lo..hi`; a top at its row, a floor at 0).
type Quad = ((u32, u32, u32), u32, u32, u32);

/// The boundary of the union of the water's boxes where it is open to air, worked on a grid
/// of fill rows (each cell S rows tall; terrain fills its cells, cells at or over the cut are
/// air, the world's floor is terrain, the strip's ends in z are open, x is a ring): every row
/// of water beside air across a face is exposed, grouped by cell and face into one span.
fn boundary(scene: &Scene, top: u32, stream: StreamLook) -> BTreeSet<Quad> {
    let s = params().s as i32;
    let fine = |x: i32, row: i32, z: i32| -> Fine {
        if row < 0 {
            return Fine::Solid;
        }
        let y = row / s;
        if z < 0 || z >= D as i32 || y >= top as i32 || y >= H as i32 {
            return Fine::Air;
        }
        let v = scene.cells[idx(x.rem_euclid(W as i32) as u32, y as u32, z as u32)];
        if v.material() != 0 {
            return Fine::Solid;
        }
        if row % s < box_rows(scene, x, y, z, top, stream) as i32 { Fine::Water } else { Fine::Air }
    };
    let mut out = BTreeSet::new();
    for z in 0..D as i32 {
        for y in 0..top.min(H) as i32 {
            for x in 0..W as i32 {
                let r = box_rows(scene, x, y, z, top, stream) as i32;
                if r == 0 {
                    continue;
                }
                let cell = (x as u32, y as u32, z as u32);
                let base = y * s;
                if fine(x, base + r, z) == Fine::Air {
                    out.insert((cell, 1, r as u32, r as u32));
                }
                if fine(x, base - 1, z) == Fine::Air {
                    out.insert((cell, 5, 0, 0));
                }
                for (k, dx, dz) in [(0u32, 0, -1), (2, 0, 1), (3, -1, 0), (4, 1, 0)] {
                    let open: Vec<i32> = (0..r).filter(|&i| fine(x + dx, base + i, z + dz) == Fine::Air).collect();
                    if let (Some(&lo), Some(&hi)) = (open.first(), open.last()) {
                        assert_eq!(open.len() as i32, hi - lo + 1, "the fixture's face {k} of {cell:?} is open in two pieces");
                        out.insert((cell, k, lo as u32, hi as u32 + 1));
                    }
                }
            }
        }
    }
    out
}

/// The quads the production layer's chunks draw after the core's last frame (its build: the
/// cut and the falling-water look), read back from the layer itself.
fn built_quads(rig: &Rig, core: &RenderCore) -> Vec<Quad> {
    let stored = core.water_stored(&rig.gpu).unwrap();
    assert!(!stored.drawn_past_range, "a chunk's draw reaches past its range");
    stored
        .quads
        .iter()
        .map(|&[cell, k]| ((cell & 0xFFF, (cell >> 12) & 0x1FF, cell >> 21), k & 7, (k >> 3) & 31, (k >> 8) & 31))
        .collect()
}

/// Free water `g` in open cell (x, y, z) of `s`.
fn wet(s: &mut Scene, x: u32, y: u32, z: u32, g: u8) {
    water(s, x, y, z, g);
}

/// Water in every awkward place for the builder: a stepped pool against the strip's near end
/// (z 0) with a pillar in it and part-full top cells; a pool across the ring's seam with
/// fills from 1 to 255; one against the far end (z 23); a fall (half-full cells over air,
/// some with water over them, landing in a half pool) against a wall; a cell under terrain
/// and one in the world's top layer.
fn faces_scene() -> Scene {
    let mut s = ground(DARK);
    for z in 0..5 {
        for x in 2..9 {
            wet(&mut s, x, 2, z, 255);
            wet(&mut s, x, 3, z, if (x + z) % 3 == 0 { 128 } else { 255 });
        }
    }
    for y in 2..6 {
        s.solid(5, y, 2, PALE);
    }
    s.cells[idx(5, 3, 2)].0[1] = 0;
    for (i, x) in [37u32, 38, 39, 0, 1, 2].into_iter().enumerate() {
        for z in 10..13 {
            wet(&mut s, x, 2, z, [1, 64, 128, 191, 255, 200][i]);
        }
    }
    for x in 18..22 {
        for z in 21..24 {
            wet(&mut s, x, 2, z, 255);
        }
    }
    for y in 2..10 {
        s.solid(30, y, 8, PALE);
    }
    for y in 3..9 {
        wet(&mut s, 30, y, 7, 128);
    }
    wet(&mut s, 30, 2, 7, 96);
    wet(&mut s, 31, 2, 7, 96);
    s.solid(14, 3, 14, PALE);
    wet(&mut s, 14, 2, 14, 255);
    wet(&mut s, 25, H - 1, 18, 255);
    s
}

/// **The water build writes exactly the boundary of the water's boxes that is open to air**, one
/// quad a cell face and its span of rows: no face against terrain or a full neighbour box,
/// a side's piece above the water beside it, every face at the strip's ends in z, the ring's
/// seam joined, nothing at or over the slicer's cut (and the cut leaves the tops under it
/// open), under the flat rule and under looks A and C (where a fall in free fall fills its
/// whole cell). The real frame's own build writes as many quads. Rejects faces kept against
/// terrain, a seam wrap off by a cell, sides drawn full height beside lower water, cut water
/// kept, and a dispatch that misses bricks.
#[test]
fn water_build_writes_the_boundary_of_the_water_boxes_open_to_air() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let scene = faces_scene();
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let cam = CoreCamera::perspective([20.0, 4.0, 12.0], 20.0, 40.0, 40.0, 50.0);
    let mut checked = 0;
    for slice in [None, Some(2), Some(5)] {
        for stream in [StreamLook::Flat, StreamLook::Sheet, StreamLook::NoEdges] {
            let view = CoreView { slice, ..cam.view(PIC) };
            let top = view.visible_top(H) as u32;
            frame(&rig, &mut core, &view, CoreLook { stream, ..wlook(true) }, PIC);
            let want = boundary(&scene, top, stream);
            let got_list = built_quads(&rig, &core);
            let got: BTreeSet<Quad> = got_list.iter().copied().collect();
            assert_eq!(got.len(), got_list.len(), "slice {slice:?} {stream:?}: a quad written twice");
            let missing: Vec<_> = want.difference(&got).take(6).collect();
            let extra: Vec<_> = got.difference(&want).take(6).collect();
            assert!(
                missing.is_empty() && extra.is_empty(),
                "slice {slice:?} {stream:?}: {} quads, the boundary has {}; missing e.g. {missing:?}, extra e.g. {extra:?}",
                got.len(),
                want.len()
            );
            let (n, room) = core.water_quads(&rig.gpu).unwrap();
            assert!(n < room, "the fixture overflows the layer's room");
            assert_eq!(n as usize, want.len(), "slice {slice:?} {stream:?}: the frame's own build wrote {n} quads");
            checked += want.len();
        }
    }
    assert!(checked > 600, "the fixture holds only {checked} faces");
    rig.no_errors();
}

/// **An edit's tiles mark the water's surfaces stale, waited for or recorded into the frame.**
/// Water added and a pool cell filled with rock: after `update_tiles` the next frame's build
/// writes the new boundary's quads; after `record_tiles` (the free camera's path) likewise.
/// Rejects quads kept from before the edit on either path.
#[test]
fn edits_through_update_tiles_or_record_tiles_rebuild_the_water_surfaces() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let mut scene = ground(DARK);
    for x in 10..16 {
        for z in 10..14 {
            wet(&mut scene, x, 2, z, 255);
        }
    }
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let view = CoreCamera::perspective([13.0, 3.0, 12.0], 30.0, 45.0, 40.0, 30.0).view(PIC);
    let look = wlook(true);
    let count = |rig: &Rig, core: &mut RenderCore| {
        frame(rig, core, &view, look, PIC);
        core.water_quads(&rig.gpu).unwrap().0 as usize
    };
    assert_eq!(count(&rig, &mut core), boundary(&scene, H, look.stream).len(), "before the edits");

    // Waited: a rock in the pool and a new puddle, under one tile.
    scene.solid(12, 2, 11, PALE);
    wet(&mut scene, 20, 2, 12, 255);
    wet(&mut scene, 21, 2, 12, 255);
    rig.stage_wet(&scene, &[grey()]);
    core.update_tiles(&rig.gpu, &[TileBox { x: 8..24, z: 8..16 }]).unwrap();
    assert_eq!(count(&rig, &mut core), boundary(&scene, H, look.stream).len(), "after update_tiles");

    // Recorded into an encoder submitted before the frame, as the free camera does.
    scene.cells[idx(20, 2, 12)].0[1] = 0;
    scene.cells[idx(21, 2, 12)].0[1] = 0;
    wet(&mut scene, 10, 3, 10, 255);
    rig.stage_wet(&scene, &[grey()]);
    let mut encoder = rig.gpu.encoder("test record tiles");
    core.record_tiles(&rig.gpu, &mut encoder, Some(&[TileBox { x: 8..24, z: 8..16 }]));
    rig.gpu.queue.submit([encoder.finish()]);
    assert_eq!(count(&rig, &mut core), boundary(&scene, H, look.stream).len(), "after record_tiles");
    rig.no_errors();
}

/// Isolated full cells of water on a lattice (even x and z, odd y over the floor): each a box
/// open to air on all six faces.
fn lattice_scene() -> Scene {
    let mut s = ground(DARK);
    for y in (1..H - 1).step_by(2) {
        for z in (0..D).step_by(2) {
            for x in (0..W).step_by(2) {
                wet(&mut s, x, y, z, 255);
            }
        }
    }
    s
}

/// **(D3) Water whose faces outgrow the layer's first room is drawn whole once the pool has
/// grown**, in the production layer: the lattice's 6 faces a cell are several times the room
/// the layer starts with (4 quads a column). The first frame draws only faces it stored (no
/// draw past a chunk's range, nothing twice, nothing that is not a face) and reports what found
/// no room; within two more frames the stored faces are exactly the CPU boundary, every
/// counted face stored. Rejects a fixed room that drops faces silently, draws counting past
/// what was stored, and a pool that never grows.
#[test]
fn water_faces_past_the_first_room_are_all_drawn_once_the_pool_grows() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let scene = lattice_scene();
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let view = CoreCamera::perspective([20.0, 6.0, 12.0], 30.0, 40.0, 40.0, 50.0).view(PIC);
    let look = wlook(true);
    let want = boundary(&scene, H, look.stream);
    frame(&rig, &mut core, &view, look, PIC);
    let first = core.water_stored(&rig.gpu).unwrap();
    assert!(
        want.len() as u32 > first.pool,
        "the fixture must outgrow the first room: {} faces, room {}",
        want.len(),
        first.pool
    );
    assert!(first.overflow > 0, "faces found no room but none were reported");
    let got: Vec<Quad> = built_quads(&rig, &core);
    let set: BTreeSet<Quad> = got.iter().copied().collect();
    assert_eq!(set.len(), got.len(), "a quad stored twice");
    assert!(set.is_subset(&want), "a stored quad that is not a face");
    let mut whole = false;
    for _ in 0..2 {
        frame(&rig, &mut core, &view, look, PIC);
        let got: BTreeSet<Quad> = built_quads(&rig, &core).into_iter().collect();
        let stored = core.water_stored(&rig.gpu).unwrap();
        if got == want {
            assert_eq!(stored.counted as usize, want.len(), "the build counted other faces than it stored");
            assert_eq!(stored.overflow, 0, "the grown pool still reports faces without room");
            whole = true;
            break;
        }
    }
    assert!(whole, "the water was not drawn whole within two frames of the pool's growth");
    rig.no_errors();
}

/// **(R2) An edit rebuilds the water's chunks it can change, not the world's**: puddles in all
/// six 16 x 16 chunks of the 40 x 24 strip; a fill inside one chunk rebuilds that chunk alone,
/// one beside a chunk's edge that chunk and its neighbour, and after each the stored faces are
/// the CPU boundary. Rejects whole-layer rebuilds on every edit and edits that miss the
/// neighbour whose faces they change.
#[test]
fn an_edit_rebuilds_only_the_water_chunks_it_touches() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let mut scene = ground(DARK);
    for (x0, z0) in [(4u32, 4u32), (20, 4), (34, 4), (4, 18), (20, 18), (34, 18)] {
        for x in x0..x0 + 4 {
            for z in z0..z0 + 3 {
                wet(&mut scene, x, 1, z, 255);
            }
        }
    }
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let view = CoreCamera::perspective([20.0, 3.0, 12.0], 30.0, 50.0, 40.0, 50.0).view(PIC);
    let look = wlook(true);
    let check = |rig: &Rig, core: &RenderCore, scene: &Scene, what: &str| {
        let got: BTreeSet<Quad> = built_quads(rig, core).into_iter().collect();
        assert!(got == boundary(scene, H, look.stream), "{what}: the stored faces are not the boundary");
    };
    frame(&rig, &mut core, &view, look, PIC);
    assert_eq!(core.water_built_chunks(), 6, "the first frame builds every chunk");
    check(&rig, &core, &scene, "first frame");
    frame(&rig, &mut core, &view, look, PIC);
    assert_eq!(core.water_built_chunks(), 0, "a frame with no edit rebuilds nothing");

    // Inside chunk (0, 0): a rock in its puddle and a new cell of water.
    scene.solid(5, 1, 5, PALE);
    wet(&mut scene, 8, 1, 8, 255);
    rig.stage_wet(&scene, &[grey()]);
    core.update_tiles(&rig.gpu, &[TileBox { x: 5..9, z: 5..9 }]).unwrap();
    frame(&rig, &mut core, &view, look, PIC);
    assert_eq!(core.water_built_chunks(), 1, "an edit inside one chunk");
    check(&rig, &core, &scene, "after the inner edit");

    // At the edge of chunks (1, 0) and (2, 0): water at x 31, whose +x face meets x 32.
    wet(&mut scene, 31, 1, 6, 255);
    wet(&mut scene, 32, 1, 6, 255);
    rig.stage_wet(&scene, &[grey()]);
    let mut encoder = rig.gpu.encoder("test record tiles");
    core.record_tiles(&rig.gpu, &mut encoder, Some(&[TileBox { x: 31..33, z: 6..7 }]));
    rig.gpu.queue.submit([encoder.finish()]);
    frame(&rig, &mut core, &view, look, PIC);
    assert_eq!(core.water_built_chunks(), 2, "an edit beside a chunk's edge");
    check(&rig, &core, &scene, "after the edge edit");
    rig.no_errors();
}

// --- the water depth with the water off ----------------------------------------------------------

/// **The water's depth output is cleared when the water is turned off**: after a frame that
/// met water, a frame with the water off reads no water anywhere, on both primaries. Rejects
/// the last wet frame's depths left for a picking or sky pass to read.
#[test]
fn the_water_depth_is_cleared_when_the_water_turns_off() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    rig.stage_wet(&pool(PALE), &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &pool(PALE), &[grey()]);
    let view = CoreCamera::perspective([20.0, 4.0, 12.0], 20.0, 40.0, 40.0, 40.0).view(PIC);
    for primary in [Primary::Ray, MESH_4X] {
        let look = CoreLook { primary, ..wlook(true) };
        let on = frame(&rig, &mut core, &view, look, PIC);
        assert!(on.depth.iter().filter(|&&d| d < NONE).count() > 500, "{primary:?}: the pool is not in view");
        for i in 0..2 {
            let off = frame(&rig, &mut core, &view, CoreLook { water: false, ..look }, PIC);
            let left = off.depth.iter().filter(|&&d| d < NONE).count();
            assert_eq!(left, 0, "{primary:?}: {left} pixels still hold a water depth in dry frame {i}");
        }
    }
    rig.no_errors();
}

// --- coverage at a water edge ---------------------------------------------------------------------

/// sRGB byte to linear light.
fn linear(b: u8) -> f32 {
    let c = f32::from(b) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn srgb(l: f32) -> f32 {
    let l = l.clamp(0.0, 1.0);
    255.0 * if l <= 0.003_130_8 { l * 12.92 } else { 1.055 * l.powf(1.0 / 2.4) - 0.055 }
}

/// The standard 4x sample positions (Vulkan's, Direct3D's, WebGPU's) as cells of a 4 x 4 grid
/// over the pixel: (0.375, 0.125), (0.875, 0.375), (0.125, 0.625), (0.625, 0.875).
const PATTERN: [(u32, u32); 4] = [(1, 0), (3, 1), (0, 2), (2, 3)];

/// **Water edges are antialiased by coverage at the standard 4x samples.** A pool's edge seen
/// straight down (turned so the edge crosses pixels at every coverage) and from a slant, on
/// the mesh primary at 4x: each pixel is the mean, in linear light, of the four pixels of a
/// one-sample picture drawn at four times the size that sit at the pattern's positions (each
/// is the ray through that sample). Checked over the pixels whose four samples do not all
/// meet water or all miss it, within 3 of 255 straight down (8-bit rounding of the means) and
/// 6 from the slant (terms shared by a texel's samples); the one-sample
/// picture at the pixel's centre is off that reference at many of them. Rejects a water layer
/// at one sample a pixel (aliased edges), coverage counted on the wrong positions, and edges
/// left to a 3x3 refine that no longer runs.
#[test]
fn a_water_edge_takes_the_coverage_of_the_standard_four_samples() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let mut scene = ground(DARK);
    for x in 12..28 {
        for z in 6..18 {
            for y in 2..5 {
                wet(&mut scene, x, y, z, 255);
            }
        }
    }
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    // Small, so the reference at four times the size stays within 160 x 90.
    const SIZE: (u32, u32) = (40, 22);
    let big = (SIZE.0 * 4, SIZE.1 * 4);
    for (i, cam) in [
        CoreCamera::orthographic([27.3, 5.0, 12.2], 23.0, 90.0, 4.0),
        CoreCamera::perspective([27.6, 4.0, 12.0], 290.0, 50.0, 40.0, 7.0),
    ]
    .into_iter()
    .enumerate()
    {
        let msaa = frame(&rig, &mut core, &cam.view(SIZE), CoreLook { primary: MESH_4X, ..wlook(true) }, SIZE);
        let single = frame(&rig, &mut core, &cam.view(SIZE), CoreLook { primary: Primary::Mesh { samples: 1 }, ..wlook(true) }, SIZE);
        let fine = frame(&rig, &mut core, &cam.view(big), CoreLook { primary: Primary::Mesh { samples: 1 }, ..wlook(true) }, big);
        // Straight down every sample of a texel meets the same water; from the slant a face
        // texel's surface terms are worked once for its samples (RC-WATER's rule), where the
        // reference works them per ray: WATER-RASTER's own bound against its 3x3 reference.
        let tol = if i == 0 { 3.0 } else { 6.0 };
        let (mut edge, mut wrong, mut aliased) = (0, Vec::new(), 0);
        for y in 0..SIZE.1 {
            for x in 0..SIZE.0 {
                let subs: Vec<usize> = PATTERN.iter().map(|&(i, j)| ((4 * y + j) * big.0 + 4 * x + i) as usize).collect();
                let wet_n = subs.iter().filter(|&&q| fine.depth[q] < NONE).count();
                if wet_n == 0 || wet_n == 4 {
                    continue;
                }
                edge += 1;
                let p = (y * SIZE.0 + x) as usize;
                for c in 0..3 {
                    let want = srgb(subs.iter().map(|&q| linear(fine.rgba[4 * q + c])).sum::<f32>() / 4.0);
                    let got = f32::from(msaa.rgba[4 * p + c]);
                    if (got - want).abs() > tol {
                        wrong.push((x, y, c, wet_n, want, got));
                    }
                }
                let off = (0..3).map(|c| {
                    let want = srgb(subs.iter().map(|&q| linear(fine.rgba[4 * q + c])).sum::<f32>() / 4.0);
                    (f32::from(single.rgba[4 * p + c]) - want).abs()
                });
                aliased += usize::from(off.fold(0.0, f32::max) > 6.0);
            }
        }
        assert!(edge >= 12, "view {i}: only {edge} pixels at the water's edge");
        assert!(wrong.is_empty(), "view {i}: {} of {edge} edge channels off the 4-sample coverage (x, y, channel, wet samples, want, got), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
        // Straight down the dry ground and the wet differ well beyond the bound; from the slant
        // the edge pixels are the pool's side over the ground, close in colour.
        assert!(i != 0 || aliased * 3 >= edge, "view {i}: one sample a pixel is off the reference at only {aliased} of {edge} edge pixels: the edge does not tell AA from none");
    }
    rig.no_errors();
}

// --- life and the water ------------------------------------------------------------------------------

/// One model cell (every face open) in colour `base`: at a tile's P it fills x and z within
/// half a voxel of P and y from P up one voxel.
fn one_cell_animals(rig: &mut Rig, at: &[[f32; 3]], base: [f32; 3]) {
    assert!(rig.r.put_figure_models(0, &[FigureVoxel::new([0; 3], 0, CLASS_NONE, false, 63, 0)]));
    let figures = at
        .iter()
        .enumerate()
        .map(|(i, &pos)| FigureInstance {
            id: i as u64 + 1,
            a: FigureTile {
                first: 0,
                count: 1,
                pos,
                axes: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
                centre: [0.0, 0.5, 0.0],
                radius: 1.0,
                pose: [0.0; 4],
                palette: 0,
                bones: None,
            },
            b: None,
            weight_b: 0.0,
            alpha: 1.0,
            highlight: 0.0,
        })
        .collect();
    rig.r.set_figures(FigureFrame {
        figures,
        palette: vec![PaletteEntry { base, emit: None }],
        ..Default::default()
    });
}

/// The linear final colour (rgba16f) of the core's last frame, after the water.
fn final_linear(rig: &Rig, core: &RenderCore) -> Vec<[f32; 4]> {
    rgba16(&rig.gpu, &core.targets.as_ref().unwrap().final_.texture)
}

/// **An animal under the water shows through it, attenuated by Beer-Lambert over the water
/// above it; one in front of the water hides it.** A pool full from y 2 to 6 seen straight
/// down: an animal standing on its floor (top at y 3, under 3 voxels of water) and one
/// hovering over the surface (y 7 to 8). Over the hovering one's top square the picture is
/// exactly the picture with the water off (the water behind it is hidden). Over the sunken
/// one, with the animals drawn in two colours, the water's colour differs by T times what the
/// dry pictures differ by, T = exp(-sigma 3) per channel (sigma = absorb x -ln deep; the
/// in-scatter over either is the same); on both primaries. Rejects life drawn over the water
/// wherever it is (WATER-RASTER's fix of RC-WATER's order), life left out under the water,
/// and water drawn over an animal in front of it.
#[test]
fn life_under_the_water_shows_through_it_and_life_in_front_hides_it() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let mut scene = ground(DARK);
    for x in 10..30 {
        for z in 4..20 {
            for y in 2..6 {
                wet(&mut scene, x, y, z, 255);
            }
        }
    }
    let (sunk, hover) = ([17.5f32, 2.0, 11.5], [22.5f32, 7.0, 11.5]);
    let colours = [[0.7f32, 0.1, 0.03], [0.1, 0.6, 0.7]];
    one_cell_animals(&mut rig, &[sunk, hover], colours[0]);
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    let height = 8.0;
    let view = CoreCamera::orthographic([20.0, 8.0, 11.5], 0.0, 90.0, height).view(PIC);
    let px = height / PIC.1 as f32;
    let sigma = DEEP.map(|c| -c.ln() * ABSORB);
    for primary in [Primary::Ray, MESH_4X] {
        // [colour][water]: the sRGB picture and the linear final colour.
        let mut shots = Vec::new();
        for base in colours {
            one_cell_animals(&mut rig, &[sunk, hover], base);
            rig.stage_wet(&scene, &[grey()]);
            let mut pair = Vec::new();
            for water in [true, false] {
                let f = frame(&rig, &mut core, &view, CoreLook { primary, life: true, ..wlook(water) }, PIC);
                pair.push((f.rgba, final_linear(&rig, &core)));
            }
            shots.push(pair);
        }
        let (mut front, mut under, mut wrong) = (0, 0, Vec::new());
        for p in 0..(PIC.0 * PIC.1) as usize {
            let (o, _) = view.rays.at([(p % PIC.0 as usize) as f32 + 0.5, (p / PIC.0 as usize) as f32 + 0.5]);
            let inside = |c: [f32; 3]| {
                [o[0] - (c[0] - 0.5), c[0] + 0.5 - o[0], o[2] - (c[2] - 0.5), c[2] + 0.5 - o[2]].into_iter().fold(f32::MAX, f32::min) / px
            };
            if inside(hover) > 1.0 {
                front += 1;
                let (wet_px, dry_px) = (&shots[0][0].0[4 * p..4 * p + 3], &shots[0][1].0[4 * p..4 * p + 3]);
                if wet_px != dry_px {
                    wrong.push(format!("pixel {p} over the animal in front: {wet_px:?} with the water, {dry_px:?} without"));
                }
            }
            if inside(sunk) > 1.0 {
                under += 1;
                for c in 0..3 {
                    let dd = shots[0][1].1[p][c] - shots[1][1].1[p][c];
                    if dd.abs() < 0.03 {
                        continue;
                    }
                    let t = (shots[0][0].1[p][c] - shots[1][0].1[p][c]) / dd;
                    let want = (-sigma[c] * 3.0).exp();
                    if (t - want).abs() > 0.02 {
                        wrong.push(format!("pixel {p} over the sunken animal, channel {c}: T {t}, Beer-Lambert {want}"));
                    }
                }
            }
        }
        assert!(front >= 25 && under >= 25, "{primary:?}: {front} pixels over the animal in front, {under} over the sunken one");
        assert!(wrong.is_empty(), "{primary:?}: {} wrong, e.g.\n{}", wrong.len(), wrong[..wrong.len().min(6)].join("\n"));
    }
    rig.no_errors();
}

// --- the mirror's sky ------------------------------------------------------------------------------

/// **The mirror shows RC-SKY's sky.** A wide flat pool seen low, so its mirror rays leave the
/// world into the sky, with the sky passes on (no weather, bloom or haze): switching RC-SKY's
/// sky map (the backdrop by picture height, the dome by direction) changes the water's
/// mirrored colour (a quarter of the water pixels or more by 3 of 255), and with the
/// reflections off it changes no water pixel away from the sky at all (only the sky's own). Rejects a mirror reading the core's placeholder sky, which neither map moves.
#[test]
fn the_mirror_shows_the_sky_passes_sky() {
    let mut scene = ground(DARK);
    for x in 0..W {
        for z in 2..22 {
            wet(&mut scene, x, 2, z, 255);
        }
    }
    let view = CoreCamera::perspective([20.0, 3.0, 12.0], 0.0, 12.0, 50.0, 20.0).view(PIC);
    let mut moved = Vec::new();
    for reflections in [true, false] {
        let Some(mut rig) = wrig(wparams(reflections)) else { return };
        rig.stage_wet(&scene, &[grey()]);
        let mut core = rig.core();
        rig.load_wet(&mut core, &scene, &[grey()]);
        let mut shots = Vec::new();
        for map in [SkyMap::Backdrop, SkyMap::Dome] {
            core.set_sky(SkyLook { on: true, map, haze: HazeRule::WorldZ, weather: false, bloom: false, focus_depth: 0.0 });
            shots.push(frame(&rig, &mut core, &view, CoreLook { primary: MESH_4X, ..wlook(true) }, PIC));
        }
        let (a, b) = (&shots[0], &shots[1]);
        // Water pixels with no sky beside them (a pixel at the pool's far edge holds samples
        // of the sky itself, which the map moves either way).
        let sky_near = |p: usize| {
            let (x, y) = ((p % PIC.0 as usize) as i64, (p / PIC.0 as usize) as i64);
            (-1..=1).any(|dy| {
                (-1..=1).any(|dx| {
                    let (u, v) = (x + dx, y + dy);
                    (0..PIC.0 as i64).contains(&u) && (0..PIC.1 as i64).contains(&v) && kind(a.surface[(v * PIC.0 as i64 + u) as usize]) == 0
                })
            })
        };
        let water_px: Vec<usize> = (0..a.depth.len()).filter(|&p| a.depth[p] < NONE && b.depth[p] < NONE && !sky_near(p)).collect();
        assert!(water_px.len() > 1000, "the pool fills only {} pixels", water_px.len());
        let sky_moved = (0..a.depth.len()).filter(|&p| kind(a.surface[p]) == 0 && a.rgba[4 * p..4 * p + 3] != b.rgba[4 * p..4 * p + 3]).count();
        assert!(sky_moved > 100, "reflections {reflections}: the two sky maps draw the sky alike ({sky_moved} px)");
        let differ = |p: usize| (0..3).map(|c| a.rgba[4 * p + c].abs_diff(b.rgba[4 * p + c])).max().unwrap();
        moved.push((reflections, water_px.iter().filter(|&&p| differ(p) >= 3).count(), water_px.iter().filter(|&&p| differ(p) > 0).count(), water_px.len()));
        rig.no_errors();
    }
    let (_, on, _, n_on) = moved[0];
    let (_, _, off_any, _) = moved[1];
    assert!(on * 4 >= n_on, "reflections on: the sky map moves only {on} of {n_on} water pixels by 3 or more");
    assert_eq!(off_any, 0, "reflections off: the sky map moves {off_any} water pixels");
}

// --- bloom through water -------------------------------------------------------------------------------

/// **An emitter under water sends the bloom the light the water lets through.** A
/// whole-emitting block under a deep pool, seen straight down, drawn in two emitter colours
/// with the same geometry: the water's transmission of the picture is read per channel as
/// `(wet a - wet b) / (dry a - dry b)` (the in-scatter over either is the same). Where the
/// pixel meets the block with the water on and off alike, the surface's emitter light (RC-SKY's
/// bloom input, sRGB bytes) with the water on is its light with the water off times that
/// transmission, within the bytes' rounding; and the water is deep enough that this is well
/// under the light off (every channel under 0.6 of it) yet not nothing. Rejects the emitter's
/// full light blooming through the water (RC-WATER's open defect), the light dropped, and a
/// bloom attenuated by some other amount than the picture.
#[test]
fn an_emitter_under_water_blooms_by_the_light_the_water_lets_through() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let glows = [glowing([0.8, 0.6, 0.4]), glowing([0.2, 0.3, 0.1])];
    let scene = |style: u8| {
        let mut s = ground(DARK);
        for x in 10..30 {
            for z in 4..20 {
                for y in 2..8 {
                    wet(&mut s, x, y, z, 255);
                }
            }
        }
        for x in 16..24 {
            for z in 8..16 {
                for y in 2..4 {
                    s.cells[idx(x, y, z)] = VoxelTexel::pack(0, PART_TRUNK, 0.0, true, 0.0, style);
                }
            }
        }
        s
    };
    rig.stage_wet(&scene(1), &glows);
    let mut core = rig.core();
    let view = CoreCamera::orthographic([20.0, 9.0, 12.0], 0.0, 90.0, 12.0).view(PIC);
    for primary in [Primary::Ray, MESH_4X] {
        let mut shots = Vec::new();
        for style in [1, 2] {
            rig.load_wet(&mut core, &scene(style), &glows);
            let on = frame(&rig, &mut core, &view, CoreLook { primary, ..wlook(true) }, PIC);
            let off = frame(&rig, &mut core, &view, CoreLook { primary, ..wlook(false) }, PIC);
            shots.push((on, off));
        }
        let ((on, off), (on_b, _)) = (&shots[0], &shots[1]);
        let (mut checked, mut wrong) = (0, Vec::new());
        for p in 0..on.surface.len() {
            let (a, b) = (on.surface[p], off.surface[p]);
            if a[..3] != b[..3] || b[3] & 0xFF_FFFF == 0 || on.depth[p] >= NONE || on_b.surface[p][..3] != a[..3] {
                continue;
            }
            let Some(t) = transmission(on, on_b, p) else { continue };
            checked += 1;
            for c in 0..3 {
                let byte = |w: u32| ((w >> (8 * c)) & 0xFF) as u8;
                let want = srgb(linear(byte(b[3])) * t[c]);
                let got = f32::from(byte(a[3]));
                if (got - want).abs() > 1.5 || !(0.02..0.6).contains(&t[c]) {
                    wrong.push((p, c, byte(b[3]), t[c], want, got));
                }
            }
        }
        assert!(checked >= 200, "{primary:?}: only {checked} pixels see the emitter through the water");
        assert!(wrong.is_empty(), "{primary:?}: {} emitter channels off (pixel, channel, dry byte, picture's T, want, got), e.g. {:?}", wrong.len(), &wrong[..wrong.len().min(6)]);
    }
    rig.no_errors();
}




// WATER-SPEED-TESTS: the chunked pool, edits by chunk, the shade's sharing, the hardware mirror.
#[path = "water_speed.rs"]
mod speed;

// WATER-FAR's lent floors, own terms, chunk culling and counters (WATER-FAR-TESTS).
#[path = "water_far.rs"]
mod far;

// FREE-WATER: W-TILES (the shade over the wet tiles alone) and W-GREEDY (merged water quads).
#[path = "water_free.rs"]
mod free_water;
