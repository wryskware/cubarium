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
