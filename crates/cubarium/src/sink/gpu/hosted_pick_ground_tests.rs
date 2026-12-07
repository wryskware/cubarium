//! PICK-GROUND (the owner, 2026-12-07: a click on grass, moss or a building picks the ground
//! under it): the app's pick on ground cover drawn with the cover looks on (`[render.meadow]
//! cover_looks`, the default). The cover's bricks follow no figure, so the figure composite
//! writes their pixels as kind 3 with a figure word of all ones, which names nothing; the pick
//! there must answer the soil under the moss, at the soil's depth, while the picture's own
//! surface output keeps the moss's texel.
//!
//! A child of the still-pointer pick tests, for [`live_scene`] (a soil floor: bedrock at y 0,
//! soil at y 1, its top at y 2) and the pick fixtures.
#![forbid(unsafe_code)]

use super::*;

/// **A moss pixel picks the soil under it, on the soil's top.** A patch of mature velvetpad
/// (moss: still in the wind) placed on the paused world; the pointer on a pixel inside the
/// moss's picture (it and its eight neighbours the composite's figureless texels). The pick is
/// the soil's top face (kind 1, face +y, level 1) of a cell under the patch, with the material
/// the bare soil beside it picks; its surface point is on the soil's top (y 2), so an orbit
/// pivots on the ground; its depth is behind the moss's own texel. Rejects the fault (the
/// pick is sky), a pick of the moss's own depth, and one of a cell elsewhere.
#[test]
fn pick_ground_a_moss_pixel_picks_the_soil_under_it_on_the_soils_top() {
    moss_picks_the_soil(None);
}

/// PICK-GROUND2: **the same at a render scale under 100 %** (smooth antialiasing, render
/// ratio 1.5: the surface output is two thirds of the picture each way, read through the
/// jittered sample and walked again on the output grid's centred ray). The pick on the moss
/// is still the soil's top under the patch, on y 2, behind the moss. Rejects a pick that
/// maps the picture pixel onto the scaled surface wrongly (a cell off the patch or a point
/// off the soil's top) and one that answers sky there.
#[test]
fn pick_ground_a_moss_pixel_picks_the_soil_under_it_at_a_render_scale_under_full() {
    moss_picks_the_soil(Some(1.5));
}

fn moss_picks_the_soil(ratio: Option<f32>) {
    use cubarium_voxel_flora::{PlantStage, Site, Species};
    let _queues = preview_queues();
    // FIX4: the renderers, then the shared device, are let go before the process ends.
    let _device = crate::sink::gpu::GpuShutdownGuard;
    let Some((host, mut s)) = live_scene(if ratio.is_some() { "pick-ground-moss-scaled" } else { "pick-ground-moss" }) else { return };
    host.set_fine_enabled(true);
    if let Some(ratio) = ratio {
        host.set_antialiasing(cubarium_voxel::registry::Antialiasing::Smooth);
        host.set_render_ratio(ratio);
    }
    let (xs, zs) = (18u32..30, 3u32..14);
    for x in xs.clone() {
        for z in zs.clone() {
            s.flora.place_plant(&s.world, Species::Velvetpad, Site { x, y: 1, z }, PlantStage::Mature).expect("fixture: a velvetpad");
        }
    }
    s.moved();
    host.free_set_focus([24.0, 2.0, 8.5]);
    settled(&host, "the camera on the moss");
    let (w, h) = SIZE;
    let figureless = |t: [u32; 4]| kind_of(t) == 3 && t[0] == u32::MAX;
    // The moss pixel nearest the picture's middle whose eight neighbours are moss too, and the
    // material of a bare soil top in the same picture.
    let (px, moss, soil) = until(&host, Duration::from_secs(30), "the moss drawn as a fine model that follows no figure", || {
        while host.take_frame().is_some() {}
        let t = surface(&host);
        let at = |x: u32, y: u32| t[(y * w + x) as usize];
        let mut best: Option<(i64, (u32, u32))> = None;
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                if (0..9).all(|k| figureless(at(x + k % 3 - 1, y + k / 3 - 1))) {
                    let d = (i64::from(x) - i64::from(w / 2)).pow(2) + (i64::from(y) - i64::from(h / 2)).pow(2);
                    if best.is_none_or(|(b, _)| d < b) {
                        best = Some((d, (x, y)));
                    }
                }
            }
        }
        let soil = t.iter().find(|q| kind_of(**q) == 1 && q[1] & 7 == 1 && (q[0] >> 12) & 0x1FF == 1).map(|q| (q[1] >> 13) & 3);
        best.zip(soil).map(|((_, p), soil)| (p, at(p.0, p.1), soil))
    });
    host.free_set_pointer(Some(px), 0.0);
    let pick = pick_at(&host, px, Duration::from_secs(30), "the pick on the moss names a surface", |p| p.hit.is_some());
    let hit = pick.hit.expect("a surface");
    assert_eq!((hit.kind, hit.face, hit.cell[1]), (1, 1, 1), "the pick on the moss at {px:?} is not the soil's top: {hit:?}");
    // A pixel of the moss shows the moss on a cell of the patch or, at its edge, one beside.
    let near = |v: u32, r: &std::ops::Range<u32>| v + 1 >= r.start && v <= r.end;
    assert!(near(hit.cell[0], &xs) && near(hit.cell[2], &zs), "the soil picked is not under the patch: {hit:?}");
    assert_eq!(hit.material, soil, "the soil under the moss picks another material than the bare soil: {hit:?}");
    let point = free_cam::surface_point(&pick.cam, pick.size, pick.at, hit.depth).expect("the pick's point");
    assert!((point[1] - 2.0).abs() < 0.05, "the pick's point {point:?} is not on the soil's top (y 2)");
    let moss_depth = f32::from_bits(moss[2]);
    assert!(hit.depth > moss_depth, "the pick's depth {} is not behind the moss's own {moss_depth}", hit.depth);
    // The picture's surface output there is still the moss's.
    assert!(figureless(surface(&host)[(px.1 * w + px.0) as usize]), "the moss's texel left the surface output");
    host.set_free(false);
}
