//! FREE-WATER: checks of W-TILES, the water's shade run only over the 16 x 8 tiles holding a
//! water sample (`rcore_water_pass.wgsl`'s `waterTiles`, then `waterShade` a workgroup a
//! listed tile), against the same shade over every tile. Expectations: the two pictures are
//! the same bytes (a dry tile's pixels are the dry picture either way, a wet tile is shaded
//! by the same workgroup of the same pixels), and the tile counts follow from the picture's
//! own water. A child of `core_tests::water`; the GPU tests skip without an adapter.
#![forbid(unsafe_code)]

use super::*;

/// The 16 x 8 tiles of `size` and, of them, those holding a pixel with water and one without
/// (by the water's view depth, `SKY_DEPTH` where a pixel has none).
fn tile_mix(depth: &[f32], size: (u32, u32)) -> (u32, u32, u32) {
    let (tx, ty) = (size.0.div_ceil(16), size.1.div_ceil(8));
    let (mut wet, mut mixed) = (0, 0);
    for j in 0..ty {
        for i in 0..tx {
            let (mut w, mut d) = (false, false);
            for y in j * 8..((j + 1) * 8).min(size.1) {
                for x in i * 16..((i + 1) * 16).min(size.0) {
                    if depth[(y * size.0 + x) as usize] < NONE { w = true } else { d = true }
                }
            }
            wet += u32::from(w);
            mixed += u32::from(w && d);
        }
    }
    (tx * ty, wet, mixed)
}

/// **W-TILES: shading only the tiles that hold water draws the picture shading every tile
/// does, byte for byte**: the final picture, the surface, the centre colour with its water
/// and the water's depth, on the mesh primary at 4x and the ray primary at one ray a pixel,
/// on a view where the pool's edges cross tiles (tiles half water). Every tile is listed with
/// the switch off; with it on, fewer, and at least each tile whose pixels show water. Rejects
/// a dry tile written other than as the dry picture, a tile skipped for water at only some
/// samples or pixels, and a shade that takes the wrong tile's pixels.
#[test]
fn shading_only_the_wet_tiles_draws_the_picture_shading_every_tile_does() {
    let Some(mut rig) = wrig(wparams(true)) else { return };
    let scene = pool(DARK);
    rig.stage_wet(&scene, &[grey()]);
    let mut core = rig.core();
    rig.load_wet(&mut core, &scene, &[grey()]);
    // The pool (x 12..28, z 6..18) to one side: its edges run across the picture.
    let view = CoreCamera::perspective([14.0, 4.0, 10.0], 25.0, 40.0, 40.0, 40.0).view(PIC);
    for look in [CoreLook { primary: MESH_4X, ..wlook(true) }, wlook(true)] {
        let mut got = Vec::new();
        for tiles in [false, true] {
            core.set_water_tiles(tiles);
            let (_, t) = core.render(&rig.gpu, &rig.r, &view, look, PIC).expect("core frame");
            let shaded = t.map(|t| t.water_tiles);
            got.push((frame(&rig, &mut core, &view, look, PIC), shaded));
        }
        let ((all, n_all), (wet, n_wet)) = (&got[0], &got[1]);
        let what = format!("{:?}", look.primary);
        assert!(all.rgba == wet.rgba, "{what}: the final picture differs");
        assert!(all.surface == wet.surface, "{what}: the surface differs");
        assert!(all.wet.iter().zip(&wet.wet).all(|(a, b)| a.map(f32::to_bits) == b.map(f32::to_bits)), "{what}: the centre colour differs");
        assert!(all.depth.iter().zip(&wet.depth).all(|(a, b)| a.to_bits() == b.to_bits()), "{what}: the water's depth differs");
        let (total, with_water, mixed) = tile_mix(&wet.depth, PIC);
        assert!(mixed > 0 && with_water < total, "{what}: the view has {with_water} of {total} tiles with water, {mixed} of them half");
        if let (Some(a), Some(w)) = (n_all, n_wet) {
            assert_eq!(*a, total, "{what}: off lists every tile");
            assert!(*w >= with_water && *w < total, "{what}: {w} tiles shaded, {with_water} show water, of {total}");
        }
    }
    core.set_water_tiles(true);
    rig.no_errors();
}

// --- W-GREEDY ---------------------------------------------------------------------------------

/// The cells a stored quad covers (`run` = bits 13..16 + 1 cells along x, along z for the x
/// sides k 3 and 4), each as one cell face's quad, and its first and last cell.
fn expand(q: [u32; 2]) -> (Vec<Quad>, (u32, u32, u32), (u32, u32, u32)) {
    let [cell, k] = q;
    let c = (cell & 0xFFF, (cell >> 12) & 0x1FF, cell >> 21);
    let (face, lo, hi, run) = (k & 7, (k >> 3) & 31, (k >> 8) & 31, ((k >> 13) & 15) + 1);
    let at = |i: u32| if face == 3 || face == 4 { (c.0, c.1, c.2 + i) } else { (c.0 + i, c.1, c.2) };
    ((0..run).map(|i| (at(i), face, lo, hi)).collect(), at(0), at(run - 1))
}

/// A lake with an island: x 4..30, z 3..20, full at y 2 and 3, a top layer at y 4 three
/// quarters full except a shallower band (z 10..12, fill 64) that breaks the runs; an island
/// of rock through it (x 14..17, z 8..13, y 2..6).
fn lake_island() -> Scene {
    let mut s = ground(DARK);
    for z in 3..20 {
        for x in 4..30 {
            wet(&mut s, x, 2, z, 255);
            wet(&mut s, x, 3, z, 255);
            wet(&mut s, x, 4, z, if (10..12).contains(&z) { 64 } else { 191 });
        }
    }
    for z in 8..13 {
        for x in 14..17 {
            for y in 2..7 {
                s.solid(x, y, z, PALE);
            }
        }
    }
    s
}

/// A waterfall's edge: a pool at y 2 (x 10..20, z 4..15) under a fall of half-full cells
/// (x 19, y 3..9, z 6..12) against a wall (x 20, y 2..10, z 5..14), the fall's top cell
/// fuller, so its sides run in z and end where the fill or the wall does.
fn falls() -> Scene {
    let mut s = ground(DARK);
    for z in 4..15 {
        for x in 10..20 {
            wet(&mut s, x, 2, z, 255);
        }
    }
    for z in 5..14 {
        for y in 2..10 {
            s.solid(20, y, z, PALE);
        }
    }
    for z in 6..12 {
        for y in 3..9 {
            wet(&mut s, 19, y, z, if y == 8 { 200 } else { 128 });
        }
    }
    s
}

/// Two levels side by side: two pools in adjacent columns (x 2..12 and 12..24, z 2..20),
/// full at y 2, at y 3 the first full and the second half full: their tops never join and
/// the step between them is a side of the higher one.
fn two_levels() -> Scene {
    let mut s = ground(DARK);
    for z in 2..20 {
        for x in 2..24 {
            wet(&mut s, x, 2, z, 255);
            wet(&mut s, x, 3, z, if x < 12 { 255 } else { 128 });
        }
    }
    s
}

/// **W-GREEDY: the merged quads cover exactly the cell faces the one-quad-a-face build
/// writes**, each face once, each quad a run of equal faces (one face, one span of rows)
/// along a row of one chunk: on a lake with an island, a waterfall's edge, two levels side by
/// side and the builder's awkward places (the ring's seam, the strip's ends, the cut), under
/// the flat rule and the falling-water sheet. And it merges: fewer quads than faces. Rejects
/// a run carried past a change of rows, past terrain or a chunk's edge, a face lost at a run's
/// start or end, and a face written by two runs.
#[test]
fn merged_water_quads_cover_exactly_the_faces_one_quad_a_face_does() {
    let Some(mut rig) = wrig(wparams(false)) else { return };
    let cam = CoreCamera::perspective([20.0, 4.0, 12.0], 20.0, 40.0, 40.0, 50.0);
    for (name, scene) in [("lake", lake_island()), ("falls", falls()), ("levels", two_levels()), ("faces", faces_scene())] {
        rig.stage_wet(&scene, &[grey()]);
        let mut core = rig.core();
        rig.load_wet(&mut core, &scene, &[grey()]);
        for (slice, stream) in [(None, StreamLook::Flat), (None, StreamLook::Sheet), (Some(3), StreamLook::Sheet)] {
            let what = format!("{name} slice {slice:?} {stream:?}");
            let view = CoreView { slice, ..cam.view(PIC) };
            let look = CoreLook { stream, ..wlook(true) };
            core.set_water_greedy(false);
            frame(&rig, &mut core, &view, look, PIC);
            let faces: BTreeSet<Quad> = built_quads(&rig, &core).into_iter().collect();
            assert_eq!(faces, boundary(&scene, view.visible_top(H) as u32, stream), "{what}: the one-a-face build");
            core.set_water_greedy(true);
            frame(&rig, &mut core, &view, look, PIC);
            let stored = core.water_stored(&rig.gpu).unwrap();
            assert!(!stored.drawn_past_range, "{what}: a chunk's draw reaches past its range");
            let mut covered = Vec::new();
            for &q in &stored.quads {
                let (cells, first, last) = expand(q);
                assert!(first.0 / 16 == last.0 / 16 && first.2 / 16 == last.2 / 16 && last.0 < W && last.2 < D, "{what}: {q:?} leaves its chunk");
                covered.extend(cells);
            }
            let set: BTreeSet<Quad> = covered.iter().copied().collect();
            assert_eq!(set.len(), covered.len(), "{what}: a face covered twice");
            let missing: Vec<_> = faces.difference(&set).take(6).collect();
            let extra: Vec<_> = set.difference(&faces).take(6).collect();
            assert!(missing.is_empty() && extra.is_empty(), "{what}: missing e.g. {missing:?}, extra e.g. {extra:?}");
            assert!(stored.quads.len() < faces.len(), "{what}: {} quads for {} faces: nothing merged", stored.quads.len(), faces.len());
            let (n, _) = core.water_quads(&rig.gpu).unwrap();
            assert_eq!(n as usize, stored.quads.len(), "{what}: the frame's own build wrote {n} quads");
        }
    }
    rig.no_errors();
}
