use super::*;
use crate::wgpu_backend::render_core::{fine_sun::MAP, life::raster_sun, life::shadow_tiles::Counts};

const ANCHORS: [(u32, u32, u32); 6] = [
    (3, 9, 3), (11, 9, 3), (19, 9, 3), (27, 9, 3), (35, 9, 3), (3, 9, 11),
];

fn look(pages: u32, tiles: u32) -> CoreLook {
    CoreLook {
        shadow_swap_painted: true,
        shadow_hold_tiles: true,
        shadow_drift_texels: 4.,
        shadow_ground_mask: 0,
        shadow_tile_texels: 256,
        shadow_index_pages_per_frame: pages,
        shadow_tiles_per_frame: tiles,
        ..cached(false)
    }
}

fn wide(f: &mut Field) {
    f.view = CoreCamera::orthographic([W as f32 / 2., G, D as f32 / 2.], 0., PITCH_MAX, W as f32)
        .view(PIC);
}

fn pan(f: &mut Field, z: f32) {
    f.view = CoreCamera::orthographic([20., G, z], 0., PITCH_MAX, 8.).view(PIC);
}

fn publish(f: &mut Field, look: CoreLook, anchors: &[(u32, u32, u32)], first: u32) {
    let records: Vec<_> = anchors.iter().enumerate()
        .map(|(i, &pos)| instance(first + i as u32, f.shape, pos))
        .collect();
    f.feed.upsert(&records);
    f.publish(look, 1.);
}

fn warm(f: &mut Field, look: CoreLook) {
    f.settle(CoreLook {
        shadow_index_pages_per_frame: u32::MAX,
        shadow_tiles_per_frame: u32::MAX,
        ..look
    }, 2);
}

// Run the production cache update with the renderer's real world and feed bindings so
// assertions can use its work counts. Night uses the full renderer, which skips this pass.
fn counted_frame(f: &mut Field, look: CoreLook) -> Counts {
    let core = &mut f.core;
    let gpu = &f.rig.gpu;
    let renderer = &f.rig.r;
    let dims = (W, H, D);
    let requested = raster_sun::Frame::new(look.sun, dims, core.wrap_z(), renderer.world_sun()).unwrap();
    let pipes = &core.map_pipelines.get().unwrap().as_ref().unwrap().tiles;
    let (_, world) = renderer.world_inputs().unwrap();
    let mut enc = gpu.encoder("counted shadow frame");
    let (_, _, counts) = core.shadow_cache.as_mut().unwrap().update(
        gpu, &mut enc, renderer, world, &core.life, &f.view, pipes, &requested, look,
        f.view.visible_top(H),
    ).unwrap();
    gpu.queue.submit([enc.finish()]);
    counts
}

fn within_budget(c: &Counts, look: CoreLook) {
    assert!(
        c.indexed <= look.shadow_index_pages_per_frame as usize
            && c.tiles <= look.shadow_tiles_per_frame as usize,
        "{} pages and {} tiles in one frame, budgets {} and {}",
        c.indexed, c.tiles, look.shadow_index_pages_per_frame, look.shadow_tiles_per_frame,
    );
}

fn tile_count(look: CoreLook) -> usize {
    (MAP / look.shadow_tile_texels).pow(2) as usize
}

fn expect_caster(d: &Depths, (x, y, z): (u32, u32, u32), slope: f32) {
    // The centre of the cell's top projects onto the receiver plane at x - slope * height.
    let height = (y + 1) as f32;
    d.expect(x as f32 + 0.5 - slope * height, z as f32 + 0.5, height);
}

#[test]
fn a_small_sun_turn_reuses_pages_but_repaints_across_a_tile_edge_and_the_seam() {
    let mut f = Field::new(true, &[[0; 3]]);
    let look = look(1, 2);
    let anchors = [(16, 15, 3), (1, 15, 11), (35, 9, 19)];
    wide(&mut f);

    // Eight texels of drift at the world top. At slope 1/16 the first
    // page's top left edge lands on x=15 (a tile edge) and the second
    // plant's on x=0. Each crosses from 8/3 texels right to 8/3 left.
    let texel = W as f32 / MAP as f32;
    let half_turn = 4. * texel / H as f32;
    let old = 1. / 16. - half_turn;
    let new = 1. / 16. + half_turn;
    let strips = [(15. - 0.5 * texel, 3.5), (-0.5 * texel, 11.5)];
    set_sun(&mut f.rig, [old, 1., 0.]);
    publish(&mut f, look, &anchors, 0);
    warm(&mut f, look);
    let before = f.depths(true);
    for anchor in anchors {
        expect_caster(&before, anchor, old);
    }
    for (x, z) in strips {
        before.expect(x, z, 0.);
    }

    set_sun(&mut f.rig, [new, 1., 0.]);
    for frame in 0..=tile_count(look) {
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        assert_eq!(c.indexed, 0, "rescanned unchanged pages on frame {frame}");
        if frame == 0 {
            assert!(c.rebuild.started && c.back_indexed, "the caster lists should be ready");
        }
        if c.rebuild.swapped {
            assert!((c.shown_slopes[0] - new).abs() < 1e-6);
            let shown = f.depths(true);
            for (x, z) in strips {
                shown.expect(x, z, 16.);
            }
            for anchor in anchors {
                expect_caster(&shown, anchor, new);
            }
            f.rig.no_errors();
            return;
        }
    }
    panic!("a small sun turn never reached the screen");
}

#[test]
fn pending_birth_and_removal_survive_shared_lists_and_the_next_turn() {
    let mut f = Field::new(true, &[[0; 3]]);
    let look = look(1, 8);
    let gone = (3, 9, 3);
    let steady = (19, 17, 3);
    let born = (16, 15, 3);
    wide(&mut f);
    set_sun(&mut f.rig, [1. / 32., 1., 0.]);
    publish(&mut f, look, &[gone, steady], 0);
    warm(&mut f, look);
    expect_caster(&f.depths(true), gone, 1. / 32.);

    // The removal comes first in page order. The birth is still queued when
    // the replacement can first paint the tile it shares with the steady tree.
    f.feed.remove(&[0]);
    publish(&mut f, look, &[born], 2);
    // Each turn moves the world top 25.6 texels. Together they exceed the
    // original 32-texel margin. The new top's left edge passes x=15 only then.
    for (turn, slope) in [5. / 96., 7. / 96.].into_iter().enumerate() {
        set_sun(&mut f.rig, [slope, 1., 0.]);
        let shown = (0..4 + tile_count(look)).find_map(|frame| {
            let c = counted_frame(&mut f, look);
            within_budget(&c, look);
            if turn == 0 && frame == 0 {
                assert!(c.rebuild.started && c.back_indexed && c.back_edits > 0);
            }
            c.rebuild.swapped.then(|| f.depths(true))
        }).expect("the new sun never reached the screen");
        expect_caster(&shown, steady, slope);
        expect_caster(&shown, born, slope);
        shown.expect(3.5 - 10. * slope, 3.5, 0.);
        shown.expect(14.95, 3.5, if turn == 0 { 0. } else { 16. });
    }
    f.settle(look, 2 + tile_count(look));
    assert!(f.depths(true).bytes == f.rebuild_depths(look).bytes, "edits differ from a cold map");
    f.rig.no_errors();
}

#[test]
fn repeated_turns_share_pages_and_drain_edits_after_growth() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = look(4, 4);
    wide(&mut f);
    set_sun(&mut f.rig, [0., 1., 0.]);
    publish(&mut f, look, &ANCHORS, 0);
    warm(&mut f, look);

    // Six separate source pages, including a full row across the ring, change every frame.
    // Half the page budget scans them in three frames. Half the tile budget is enough
    // to visit every tile in the atlas once after that, even if all of them need work.
    let half_pages = (look.shadow_index_pages_per_frame / 2) as usize;
    let half_tiles = (look.shadow_tiles_per_frame / 2) as usize;
    let bound = ANCHORS.len().div_ceil(half_pages) + tile_count(look).div_ceil(half_tiles);
    let mut offset = 0;
    for slope in [0.25, 0.50, 0.75] {
        set_sun(&mut f.rig, [slope, 1., 0.]);
        let mut swapped = false;
        for frame in 0..bound {
            offset ^= 1;
            publish(&mut f, look, &ANCHORS.map(|(x, y, z)| (x, y, z + offset)), 0);
            let c = counted_frame(&mut f, look);
            within_budget(&c, look);
            if frame == 0 {
                assert!(c.rebuild.started && !c.back_indexed);
                assert_eq!(c.indexed, look.shadow_index_pages_per_frame as usize);
                assert_eq!(c.front_edits, ANCHORS.len() - half_pages, "shown map's share");
                assert_eq!(
                    f.core.shadow_cache.as_ref().unwrap().building_indexed_pages(),
                    half_pages, "replacement map's share",
                );
            }
            if c.rebuild.swapped {
                assert!(c.front_edits > 0, "the new shown map still has edits to apply");
                assert!((c.shown_slopes[0] - slope).abs() < 1e-6);
                swapped = true;
                break;
            }
        }
        assert!(swapped, "sun slope {slope} failed to land within {bound} frames");
    }

    let drain = ANCHORS.len().div_ceil(look.shadow_index_pages_per_frame as usize)
        + tile_count(look).div_ceil(look.shadow_tiles_per_frame as usize);
    for _ in 0..drain {
        if !f.core.shadow_work_pending() {
            break;
        }
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        assert!(!c.rebuild.started && !c.rebuild.swapped, "the sun stopped");
    }
    assert!(!f.core.shadow_work_pending(), "the inherited work did not drain");
    let settled = f.depths(true);
    expect_caster(&settled, (3, 9, 3 + offset), 0.75);
    // Same device, projection and geometry. Depth16 stores the maximum quantized
    // caster height per texel, so repaint order cannot change the final bits.
    assert!(settled.bytes == f.rebuild_depths(look).bytes, "settled map differs from cold map");
    f.rig.no_errors();
}

#[test]
fn odd_page_budget_spends_the_index_tail_then_reserves_for_visible_edits() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = look(5, 2);
    wide(&mut f);
    set_sun(&mut f.rig, [0., 1., 0.]);
    publish(&mut f, look, &ANCHORS, 0);
    warm(&mut f, look);

    // The shown map is idle, so five of the six pages are indexed immediately.
    set_sun(&mut f.rig, [0.25, 1., 0.]);
    let start = counted_frame(&mut f, look);
    assert!(start.rebuild.started && !start.back_indexed);
    assert_eq!(start.indexed, 5);

    // All six change in place. The shown map gets three pages. The replacement
    // indexes its last page and spends the spare page on one of five queued edits.
    publish(&mut f, look, &ANCHORS.map(|(x, y, z)| (x, y, z + 1)), 0);
    let tail = counted_frame(&mut f, look);
    assert!(tail.back_indexed && !tail.rebuild.swapped);
    assert_eq!((tail.indexed, tail.front_edits, tail.back_edits), (5, 3, 4));

    // Now the four edits still blocking the swap get the larger share.
    let blocked = counted_frame(&mut f, look);
    assert!(!blocked.rebuild.swapped);
    assert_eq!((blocked.indexed, blocked.front_edits, blocked.back_edits), (5, 1, 1));
    f.rig.no_errors();
}

#[test]
fn repaint_debt_does_not_erase_permanent_casters_at_the_swap() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = look(64, 4);
    wide(&mut f);
    set_sun(&mut f.rig, [0.25, 1., 0.]);
    publish(&mut f, look, &ANCHORS, 0);
    warm(&mut f, look);

    set_sun(&mut f.rig, [-0.5, 1., 0.]);
    for frame in 0..1 + tile_count(look).div_ceil((look.shadow_tiles_per_frame / 2) as usize) {
        // A neighbour grows/moves in every caster page. The original cells never
        // move, so the swap must expose their new-sun depths throughout the view.
        let changing = ANCHORS.map(|(x, y, z)| (x, y, z + 1 + (frame % 2) as u32));
        publish(&mut f, look, &changing, ANCHORS.len() as u32);
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        if c.rebuild.swapped {
            let d = f.depths(true);
            for anchor in ANCHORS {
                expect_caster(&d, anchor, -0.5);
            }
            f.rig.no_errors();
            return;
        }
    }
    panic!("did not swap during continuous repaint debt");
}

#[test]
fn a_new_visible_caster_cannot_hide_in_the_replacements_page_queue() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = look(1, 1);
    wide(&mut f);
    set_sun(&mut f.rig, [0., 1., 0.]);
    publish(&mut f, look, &ANCHORS[..2], 0);
    warm(&mut f, look);
    set_sun(&mut f.rig, [-0.5, 1., 0.]);

    // Insert into a previously empty, visible tile on the last initial paint.
    // Its new source page is behind the completed scan and the shown map also
    // needs the page this frame.
    let mut last_initial_tile = false;
    for _ in 0..2 + tile_count(look) {
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        assert!(!c.rebuild.swapped, "the fixture must insert before the swap");
        if c.back_indexed && c.back_owed == 1 {
            last_initial_tile = true;
            break;
        }
    }
    assert!(last_initial_tile, "the fixture must reach the last initial tile");
    let birth = (3, 9, 19);
    publish(&mut f, look, &[birth], 2);
    for _ in 0..1 + tile_count(look) {
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        if c.rebuild.swapped {
            expect_caster(&f.depths(true), birth, -0.5);
            f.rig.no_errors();
            return;
        }
    }
    panic!("the new caster prevented the replacement from landing");
}

#[test]
fn a_birth_behind_the_index_cursor_casts_at_the_swap_under_page_pressure() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = look(2, 4);
    let anchors = ANCHORS.map(|(x, y, z)| (x, y, z + 8));
    let birth = (3, 9, 3);
    wide(&mut f);
    set_sun(&mut f.rig, [0., 1., 0.]);
    publish(&mut f, look, &anchors, 0);
    warm(&mut f, look);
    set_sun(&mut f.rig, [-0.5, 1., 0.]);

    // The original plants are all in later z pages. On frame two, the new
    // plant arrives behind the scan, in a receiver band with no other casters.
    // The original plants keep changing, so both maps have work every frame.
    let bound = 1 + anchors.len() + tile_count(look).div_ceil(2);
    let at_swap = (0..bound).find_map(|frame| {
        let mut moved = Vec::from(anchors.map(|(x, y, z)| (x, y, z + 1 - (frame % 2) as u32)));
        if frame > 0 {
            moved.push(birth);
        }
        publish(&mut f, look, &moved, 0);
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        if frame == 0 {
            assert!(c.rebuild.started && !c.back_indexed);
            assert_eq!(f.core.shadow_cache.as_ref().unwrap().building_indexed_pages(), 1);
        }
        c.rebuild.swapped.then(|| f.depths(true))
    }).expect("the replacement must land while the original plants keep changing");

    let drain = (anchors.len() + 1).div_ceil(look.shadow_index_pages_per_frame as usize)
        + tile_count(look).div_ceil(look.shadow_tiles_per_frame as usize);
    for _ in 0..drain {
        if !f.core.shadow_work_pending() {
            break;
        }
        within_budget(&counted_frame(&mut f, look), look);
    }
    assert!(!f.core.shadow_work_pending());
    let settled = f.depths(true);
    expect_caster(&settled, birth, -0.5);
    assert!(settled.bytes == f.rebuild_depths(look).bytes, "the inherited page was lost");
    f.rig.no_errors();
    expect_caster(&at_swap, birth, -0.5);
}

#[test]
fn a_delayed_birth_in_an_occupied_tile_casts_at_the_swap() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = CoreLook { shadow_tile_texels: MAP / 2, ..look(2, 2) };
    let anchors = [(3, 9, 3), (5, 17, 3), (19, 17, 3)];
    let birth = (11, 9, 3);
    wide(&mut f);
    set_sun(&mut f.rig, [-0.5, 1., 0.]);
    publish(&mut f, look, &anchors, 0);
    warm(&mut f, look);

    // Overhead, the final page spans x=16..24, touching both occupied tiles.
    // The scan has passed the empty page between the two left plants in page order.
    set_sun(&mut f.rig, [0., 1., 0.]);
    let start = counted_frame(&mut f, look);
    within_budget(&start, look);
    assert!(start.rebuild.started && !start.rebuild.swapped && !start.back_indexed);
    assert_eq!(f.core.shadow_cache.as_ref().unwrap().building_indexed_pages(), 2);

    // The birth's page casts into x=12..24 in the shown map, keeping a draw
    // busy for two frames. The replacement spends its page on the end of the
    // scan and can paint the left tile before it learns of the new caster.
    publish(&mut f, look, &[birth], anchors.len() as u32);
    let queued = counted_frame(&mut f, look);
    within_budget(&queued, look);
    assert!(queued.back_indexed && !queued.rebuild.swapped);
    assert_eq!((queued.front_owed, queued.back_edits), (1, 1));

    // One delayed edit, then at most one frame per tile. Check the very first
    // displayed depths, before any repaint carried over from the replacement.
    for _ in 0..1 + tile_count(look) {
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        if c.rebuild.swapped {
            let d = f.depths(true);
            for pos in anchors.into_iter().chain([birth]) {
                expect_caster(&d, pos, 0.);
            }
            f.rig.no_errors();
            return;
        }
    }
    panic!("the replacement stalled after a single birth");
}

#[test]
fn complete_rows_paint_while_later_pages_still_cast_across_both_seams() {
    let mut f = Field::new(true, &[[0; 3]]);
    let look = look(1, 4);
    let anchors = [
        (1, 3, 1), (39, 9, 6),
        (11, 9, 19), (19, 9, 19), (27, 9, 19), (39, 9, 23),
    ];
    wide(&mut f);
    set_sun(&mut f.rig, [0., 1., 0.]);
    publish(&mut f, look, &anchors, 0);
    warm(&mut f, look);

    // After the first two pages all remaining pages start at z=16. Even
    // the highest point shifts by only 24/8 = 3, so z=6..9 is complete.
    // The last plant wraps into the first plant's tile across both seams.
    set_sun(&mut f.rig, [-0.25, 1., -0.125]);
    let mut pages = 0;
    let mut early_draw = false;
    let bound = anchors.len() + tile_count(look).div_ceil(look.shadow_tiles_per_frame as usize);
    for _ in 0..bound {
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        pages += c.indexed;
        if !c.rebuild.swapped {
            assert_eq!(c.shown_slopes, [0., 0.], "partial projection shown");
            // No edits or camera movement. Only the replacement has work.
            early_draw |= pages < anchors.len() && !c.back_indexed && c.tiles > 0 && c.blocks > 0;
            continue;
        }
        assert_eq!(pages, anchors.len(), "swapped before every page was indexed");
        let d = f.depths(true);
        for (x, y, z) in anchors {
            let height = (y + 1) as f32;
            d.expect(x as f32 + 0.5 + height / 4., z as f32 + 0.5 + height / 8., height);
        }
        assert!(!f.core.shadow_work_pending(), "static scene still owes work");
        assert!(d.bytes == f.rebuild_depths(look).bytes, "partial scan missed a caster");
        f.rig.no_errors();
        assert!(early_draw, "the replacement waited for all pages before drawing any casters");
        return;
    }
    panic!("the replacement never landed after {pages} pages");
}

#[test]
fn panning_behind_the_cursor_finishes_first_paints_before_repeating_a_tile() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = CoreLook { shadow_tile_texels: MAP / 2, ..look(16, 2) };
    let anchors = [(3, 9, 3), (27, 9, 3), (3, 9, 19), (27, 9, 19)];
    wide(&mut f);
    set_sun(&mut f.rig, [-0.25, 1., 0.]);
    publish(&mut f, look, &anchors, 0);
    warm(&mut f, look);
    set_sun(&mut f.rig, [0., 1., 0.]);

    // The four overhead tiles are 0 1 / 2 3. See the left column, then the
    // second row, then all four. New growth keeps one shown tile busy per frame.
    // The replacement paints 0, 2, 3. Its cursor now wraps to dirty tile 0,
    // but tile 1 still needs its first draw to complete the new projection.
    for (frame, (x, z, height)) in [
        (10., 12., 8.), (20., 18., 8.), (20., 12., 40.), (20., 12., 40.),
    ].into_iter().enumerate() {
        f.view = CoreCamera::orthographic([x, G, z], 0., PITCH_MAX, height).view(PIC);
        let slot = 4 + frame as u32;
        publish(&mut f, look, &[(slot, 9, if frame == 1 { 19 } else { 3 })], slot);
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        assert_eq!(c.tiles, 2);
        assert_eq!(c.rebuild.swapped, frame == 3, "frame {frame}");
    }
    let swapped = f.depths(true);
    for anchor in anchors {
        expect_caster(&swapped, anchor, 0.);
    }
    let next = counted_frame(&mut f, look);
    assert_eq!(next.tiles, 1, "the deferred growth repaint carries over");
    expect_caster(&f.depths(true), (7, 9, 3), 0.);
    f.rig.no_errors();
}

#[test]
fn panning_mid_build_paints_the_new_view_and_ignores_empty_tiles() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = look(1, 1);
    let far = (20, 9, 19);
    pan(&mut f, 3.);
    set_sun(&mut f.rig, [0., 1., 0.]);
    publish(&mut f, look, &[(20, 9, 3), far], 0);
    warm(&mut f, look);
    f.depths(true).expect(20.5, 19.5, 0.);

    set_sun(&mut f.rig, [-0.5, 1., 0.]);
    let first = counted_frame(&mut f, look);
    within_budget(&first, look);
    assert!(first.rebuild.started && !first.rebuild.swapped && !first.back_indexed);
    pan(&mut f, 19.);
    // One remaining page to index, then at most one frame per tile.
    for _ in 0..1 + tile_count(look) {
        let c = counted_frame(&mut f, look);
        within_budget(&c, look);
        if c.rebuild.swapped {
            let d = f.depths(true);
            expect_caster(&d, far, -0.5);
            d.expect(20.5, 19.5, 0.);
            f.rig.no_errors();
            return;
        }
    }
    panic!("the replacement never landed in the sparse new view");
}

#[test]
fn night_stops_rebuilds_and_day_resumes_with_current_casters() {
    let mut f = Field::new(false, &[[0; 3]]);
    let look = look(1, 1);
    wide(&mut f);
    set_sun(&mut f.rig, [0., 1., 0.]);
    publish(&mut f, look, &ANCHORS[..2], 0);
    warm(&mut f, look);
    set_sun(&mut f.rig, [0.5, 1., 0.]);
    f.frame(look);
    assert!(f.core.shadow_rebuild().started && f.core.shadow_work_pending());

    // DUSK-SHADOWS: suns set on the horizon or under it (one a hair up still casts).
    for sun in [[0.9, 0., 0.], [0.3, -0.5, 0.], [-0.9, 0., 0.]] {
        set_sun(&mut f.rig, sun);
        f.frame(look);
        assert_eq!(f.core.shadow_rebuild(), Default::default());
        assert!(!f.core.shadow_work_pending());
    }
    let moved = (3, 9, 11);
    publish(&mut f, look, &[moved], 0);
    f.frame(look);
    assert_eq!(f.core.shadow_rebuild(), Default::default());
    assert!(!f.core.shadow_work_pending());

    let dawn = -0.5;
    set_sun(&mut f.rig, [dawn, 1., 0.]);
    f.settle(look, 4 + 2 * tile_count(look));
    let d = f.depths(true);
    expect_caster(&d, moved, dawn);
    expect_caster(&d, ANCHORS[1], dawn);
    d.expect(8.5, 3.5, 0.); // Old position projected under the dawn sun.
    assert!(d.bytes == f.rebuild_depths(look).bytes, "dawn map differs from cold map");
    f.rig.no_errors();
}

#[path = "shadow_swap_continuity.rs"]
mod shadow_swap_continuity;
