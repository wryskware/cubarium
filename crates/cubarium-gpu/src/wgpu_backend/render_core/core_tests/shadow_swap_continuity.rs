//! SUN-FLASH (2026-12-03): with `shadow_swap_painted`, the whole picture brightened for about
//! 0.15 s at every plant-map swap (about every 1.4 s at a 240 s day, and at a 720 s day too)
//! while plants grew: the replacement cleared a dirty tile it could not repaint that frame,
//! counted it painted, and swapped it in with its steady casters missing. The quantity that
//! stepped is the shown map's shadow of a caster that never moved; across every swap of a sun
//! that moves every frame it must stay, at the shown projection.
use super::*;

#[test]
fn a_sun_moving_every_frame_keeps_steady_shadows_through_every_swap() {
    let mut f = Field::new(false, &[[0; 3]]);
    // A tile budget far below the atlas, so the replacement always owes repaints.
    let look = look(64, 4);
    wide(&mut f);
    set_sun(&mut f.rig, [0.25, 1., 0.]);
    publish(&mut f, look, &ANCHORS, 0);
    warm(&mut f, look);

    // The sun's slope falls a hundredth a frame (a few map texels at the world's height),
    // past the drift threshold within a frame or two, so each swap is followed by the next
    // rebuild. A neighbour beside every steady caster moves every frame (growth), so every
    // caster tile is dirty in both maps on every frame.
    let per_rebuild = 1 + tile_count(look).div_ceil((look.shadow_tiles_per_frame / 2) as usize);
    let mut swaps = 0;
    for frame in 0..4 * per_rebuild {
        let slope = 0.25 - 0.01 * (frame + 1) as f32;
        set_sun(&mut f.rig, [slope, 1., 0.]);
        let changing = ANCHORS.map(|(x, y, z)| (x, y, z + 1 + (frame % 2) as u32));
        publish(&mut f, look, &changing, ANCHORS.len() as u32);
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        if c.rebuild.swapped {
            swaps += 1;
            let shown = c.shown_slopes[0];
            assert!(shown < 0.25 && shown >= slope - 1e-6, "the swap shows a sun it was not built for: {shown}");
            let d = f.depths(true);
            for anchor in ANCHORS {
                expect_caster(&d, anchor, shown);
            }
        }
    }
    assert!(swaps >= 3, "only {swaps} swaps in {} frames of a moving sun", 4 * per_rebuild);
    f.rig.no_errors();
}
