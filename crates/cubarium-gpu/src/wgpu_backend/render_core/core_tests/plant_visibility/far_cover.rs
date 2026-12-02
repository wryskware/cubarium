//! FAR-COVER-2: the far level of the plant cells against its mechanism, on a device: where it
//! hands over, what a pick on a block answers, the wrap seam, a changed stand reaching its
//! brick within the per-frame budget, and the switch off drawing what it drew before.
use super::*;
use crate::wgpu_backend::life_feed::GpuInstance;
use crate::wgpu_backend::render_core::life::plant_far::FarSettings;

fn far(px: f32, budget: u32) -> FarSettings {
    FarSettings { px, band: 0.0, fill: false, budget }
}

fn look(far: Option<FarSettings>) -> CoreLook {
    CoreLook { life: true, water: false, haze: false, far_cover: far, ..plain() }
}

/// One stand a cell (slot = its index), settled, on a feed of its own; its draw is the core's.
fn feed_of(audit: &mut Audit, cells: &[[u32; 3]]) -> (LifeFeed, Vec<GpuInstance>) {
    let mut lib = ShapeLib::new(KeyLayout { materials: 2, bands: 1, wilt_levels: 1, warm: 0, lip_material: 0 });
    let shape = lib.push(&[ShapeCell { offset: [0; 3], tag: 0, material: 0, rank: 0 }], 0, None).unwrap();
    let stands: Vec<_> = cells.iter().enumerate().map(|(slot, &[x, y, z])| {
        let mut s = super::super::life_feed::instance(slot as u32, shape, (x, y, z));
        s.bits |= BIT_SETTLED;
        s
    }).collect();
    let gpu = &audit.rig.gpu;
    let mut feed = LifeFeed::new(gpu, (W, H, D), false, &lib).unwrap();
    feed.set_timing(LifeTiming { fade_s: GROW, grow_s: GROW, jitter: 0.0, colour_fade_s: 0.0 });
    feed.upsert(&stands);
    let mut enc = gpu.encoder("far fixture");
    feed.record_expand(gpu, &mut enc, None).unwrap();
    gpu.queue.submit([enc.finish()]);
    let keys: std::collections::BTreeSet<u32> = feed.read(gpu).unwrap().keys.into_iter().collect();
    let red = [0.68, 0.10, 0.05];
    feed.colour_rows(&keys.into_iter().map(|k| (k, VoxelStyle::new(red, red, red))).collect::<Vec<_>>());
    redraw(audit, &mut feed);
    (feed, stands)
}

/// Expand and publish `feed`'s changes and hand the core its draw.
fn redraw(audit: &mut Audit, feed: &mut LifeFeed) {
    let gpu = &audit.rig.gpu;
    let mut enc = gpu.encoder("far fixture draw");
    feed.record_expand(gpu, &mut enc, None).unwrap();
    let wind = LifeWind { breeze: Breeze { period_s: 0.0, ..Default::default() }, seconds: 0.0, rain: [0.0; 3] };
    let draw = feed.record_draw(gpu, &mut enc, CLOCK, &wind, &[1.0; 20]).unwrap();
    gpu.queue.submit([enc.finish()]);
    audit.core.set_life_draw(Some(draw));
}

fn shot(audit: &mut Audit, view: &CoreView, far: Option<FarSettings>) -> Frame {
    audit.core.reset_history();
    let image = audit.rig.shot(&mut audit.core, view, look(far));
    let samples = read_raw(&audit.rig.gpu, audit.core.life.plant_sample_ids(), 8);
    Frame { image, samples }
}

/// Frames until every brick is built (at most `limit`).
fn build(audit: &mut Audit, view: &CoreView, far: FarSettings, limit: u32) -> u32 {
    let mut n = 0;
    while audit.core.far_cover_waiting() > 0 && n < limit {
        shot(audit, view, Some(far));
        n += 1;
    }
    assert_eq!(audit.core.far_cover_waiting(), 0, "the far level built every brick within {limit} frames");
    n
}

fn picks(frame: &Frame) -> Vec<Option<u32>> {
    frame.image.surface.iter().map(|&s| plant_pick_slot(s)).collect()
}

fn brick_of([x, y, z]: [u32; 3]) -> u32 {
    let (bw, bh) = (W.div_ceil(8), H.div_ceil(8));
    x / 8 + bw * (y / 8 + bh * (z / 8))
}

#[cfg(feature = "gpu-counters")]
#[test]
fn a_warmed_core_creates_no_pipelines_when_render_switches_change() {
    use crate::wgpu_backend::render_core::{Primary, image_aa::ImageAa};
    let mut audit = Audit::new().expect("GPU for the warm pipeline counters");
    let (feed, _) = feed_of(&mut audit, &[[20, 8, 10]]);
    let gpu = &audit.rig.gpu;
    let counts = || {
        let hal = gpu.device.get_internal_counters().hal;
        (hal.render_pipelines.read(), hal.compute_pipelines.read(), hal.shader_modules.read())
    };
    let before = counts();
    assert!(before.0 > 0 && before.1 > 0);
    let view = parallel(FOCUS, false, 1.0);
    let far = Some(far(2.0, 1));
    for (mode, indexed, counted, size, far) in [
        (ImageAa::Off, true, false, PIC, None),
        (ImageAa::Fxaa, false, false, PIC, far),
        (ImageAa::Smaa, true, true, PIC, far),
        (ImageAa::SmaaSurface, true, false, (PIC.0 - 1, PIC.1), far),
    ] {
        let look = CoreLook {
            primary: Primary::Mesh { samples: if mode == ImageAa::Off { 4 } else { 1 } },
            temporal: (mode == ImageAa::Smaa).then_some(super::super::temporal::SETTINGS),
            image_aa: mode,
            indexed_plant_quads: indexed,
            water: true,
            ..look(far)
        };
        audit.core.sync_shadow_feed(&feed, look);
        audit.core.set_counting(gpu, counted);
        audit.core.render(gpu, &audit.rig.r, &view, look, size).unwrap();
        assert_eq!(counts(), before, "{mode:?}, indexed {indexed}, counted {counted}, {size:?}");
    }
    audit.finish();
}

#[test]
fn far_blocks_take_over_below_the_handover_and_cells_above_it() {
    let Some(mut audit) = Audit::new() else { return };
    let (feed, _) = feed_of(&mut audit, &[[20, 8, 10]]);
    audit.core.sync_shadow_feed(&feed, look(Some(far(2.0, 64))));
    audit.core.set_counting(&audit.rig.gpu, true);
    // A parallel camera at v voxels a pixel puts 1/v pixels across a voxel's edge.
    for (voxels_per_pixel, handover, goes_far) in [(0.4, 2.0, false), (0.4, 3.0, true), (1.0, 1.5, true), (1.0, 0.9, false)] {
        let view = parallel(FOCUS, false, voxels_per_pixel);
        let settings = far(handover, 64);
        build(&mut audit, &view, settings, 8);
        // Every lap the view sees draws the stand once: its cell, or its block.
        let cells_frame = shot(&mut audit, &view, None);
        let laps: u32 = audit.core.work_counts(&audit.rig.gpu).unwrap().plant_census_cells.iter().sum();
        assert!(laps > 0);
        let frame = shot(&mut audit, &view, Some(settings));
        let counts = audit.core.work_counts(&audit.rig.gpu).unwrap();
        let cells: u32 = counts.plant_census_cells.iter().sum();
        let label = format!("{} px a voxel, handover {handover}", 1.0 / voxels_per_pixel);
        if goes_far {
            assert_eq!((counts.far_blocks, cells), (laps, 0), "{label}: a block in place of its cell on each lap");
            assert_eq!(counts.far_voxels, laps, "{label}: each block stands for its one voxel");
        } else {
            assert_eq!((counts.far_blocks, cells), (0, laps), "{label}: the cell itself");
        }
        // A pixel names a plant where it is at least half plant: as the cells did.
        assert_eq!(frame.picked(0), cells_frame.picked(0), "{label}: the stand is picked as the cells picked it");
        assert_eq!(picks(&frame), picks(&cells_frame), "{label}: every pixel picks what the cells' picked");
    }
    audit.finish();
}

#[test]
fn a_pick_on_a_far_block_names_the_stand_of_the_voxel_under_it() {
    let Some(mut audit) = Audit::new() else { return };
    // Two stands' cells in one 2x2x2 block, a third's alone in the next.
    let (feed, _) = feed_of(&mut audit, &[[20, 8, 10], [21, 8, 10], [22, 9, 10]]);
    let settings = far(100.0, 64);
    audit.core.sync_shadow_feed(&feed, look(Some(settings)));
    audit.core.set_counting(&audit.rig.gpu, true);
    let view = parallel(FOCUS, false, 0.125);
    build(&mut audit, &view, settings, 8);
    let cells = shot(&mut audit, &view, None);
    let blocks = shot(&mut audit, &view, Some(settings));
    let counts = audit.core.work_counts(&audit.rig.gpu).unwrap();
    assert_eq!((counts.far_blocks, counts.far_voxels), (2, 3), "two blocks stand for the three voxels");
    assert_eq!(counts.plant_census_cells.iter().sum::<u32>(), 0, "no cell drawn");
    for slot in 0..3 {
        assert!(blocks.picked(slot), "stand {slot} is picked through its block");
    }
    // Pixel by pixel the far picks are the cells' (edges on a shared face may round apart).
    let (a, b) = (picks(&cells), picks(&blocks));
    let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    let plant = a.iter().filter(|x| x.is_some()).count();
    assert!(plant > 0 && differ * 50 <= plant, "{differ} of {plant} plant pixels pick another stand");
    audit.finish();
}

#[test]
fn far_blocks_draw_both_sides_of_the_wrap() {
    let Some(mut audit) = Audit::new() else { return };
    let (feed, _) = feed_of(&mut audit, &[[W - 1, 8, 10], [0, 8, 10]]);
    let settings = far(100.0, 64);
    audit.core.sync_shadow_feed(&feed, look(Some(settings)));
    let seam = parallel([W as f32, 8.5, 10.5], false, 0.125);
    build(&mut audit, &seam, settings, 8);
    let cells = shot(&mut audit, &seam, None);
    let blocks = shot(&mut audit, &seam, Some(settings));
    assert!(cells.picked(0) && cells.picked(1));
    assert!(blocks.picked(0) && blocks.picked(1), "both stands across the seam as far blocks");
    let (a, b) = (picks(&cells), picks(&blocks));
    let differ = a.iter().zip(&b).filter(|(x, y)| x != y).count();
    let plant = a.iter().filter(|x| x.is_some()).count();
    assert!(differ * 50 <= plant, "{differ} of {plant} plant pixels differ at the seam");
    audit.finish();
}

#[test]
fn a_changed_stand_reaches_its_brick_within_the_budget_and_nothing_else_is_rebuilt() {
    let Some(mut audit) = Audit::new() else { return };
    let at = [[4, 8, 10], [20, 8, 10], [36, 8, 10]];
    let (mut feed, _) = feed_of(&mut audit, &at);
    let settings = far(3.0, 1);
    audit.core.sync_shadow_feed(&feed, look(Some(settings)));
    let view = parallel([20.0, 8.5, 10.5], false, 0.5);
    assert_eq!(audit.core.far_cover_waiting(), 3, "a new feed queues every brick with cells");
    // One brick a frame.
    assert_eq!(build(&mut audit, &view, settings, 8), 3);
    let before = audit.core.far_cover_stats().unwrap();
    assert_eq!(before.built_max, 1, "never more than the budget in a frame");
    let frame = shot(&mut audit, &view, Some(settings));
    assert!((0..3).all(|s| frame.picked(s)), "every stand drawn by its block");

    // Grazing: the middle stand leaves; only its brick is named, cleared and rebuilt.
    feed.leave(&[1], CLOCK);
    redraw(&mut audit, &mut feed);
    audit.core.sync_shadow_feed(&feed, look(Some(settings)));
    assert_eq!(audit.core.far_cover_waiting(), 1, "only the changed stand's brick waits");
    let frame = shot(&mut audit, &view, Some(settings));
    let after = audit.core.far_cover_stats().unwrap();
    assert_eq!(after.built - before.built, 1, "one brick rebuilt");
    assert_eq!(after.restarts, before.restarts, "no restart for one change");
    assert_eq!(audit.core.far_cover_waiting(), 0);
    let far = audit.core.life.far.as_ref().unwrap();
    let gpu = &audit.rig.gpu;
    assert!(far.brick_word(gpu, brick_of(at[1])).unwrap() != 0, "the changed brick is built again");
    assert!(far.entries_of(gpu, brick_of(at[1])).unwrap().is_empty(), "its block no longer stands for the leaving stand");
    for keep in [0, 2] {
        let entries = far.entries_of(gpu, brick_of(at[keep])).unwrap();
        assert_eq!(entries.len(), 1, "stand {keep}'s block kept");
        assert_eq!(entries[0].1.count_ones(), 1);
    }
    assert!(frame.picked(0) && frame.picked(2) && !frame.picked(1), "the change shows on the next frame");
    audit.finish();
}

#[test]
fn the_switch_off_draws_what_it_drew_before_the_far_level() {
    let Some(mut audit) = Audit::new() else { return };
    let (feed, _) = feed_of(&mut audit, &[[20, 8, 10], [21, 8, 10], [22, 9, 11]]);
    let view = perspective(FOCUS, 30.0, 25.0, 30.0);
    let before = shot(&mut audit, &view, None);
    let settings = far(100.0, 64);
    audit.core.sync_shadow_feed(&feed, look(Some(settings)));
    build(&mut audit, &view, settings, 8);
    let on = shot(&mut audit, &view, Some(settings));
    assert!(on.picked(0), "the far level drew");
    let after = shot(&mut audit, &view, None);
    audit.compare("far level switched off", &before, &after);
    audit.finish();
}


#[test]
fn far_blocks_feed_the_same_figure_occluder_as_cells() {
    let Some(mut audit) = Audit::new() else { return };
    let (feed, _) = feed_of(&mut audit, &[[20, 8, 10]]);
    let settings = far(100.0, 64);
    audit.core.sync_shadow_feed(&feed, look(Some(settings)));
    let view = parallel(FOCUS, false, 0.125);
    build(&mut audit, &view, settings, 8);
    audit.core.set_counting(&audit.rig.gpu, true);
    let cells = shot(&mut audit, &view, None);
    let pixel = picks(&cells).iter().position(|pick| *pick == Some(0)).expect("visible cell");
    let occluder_at = |audit: &Audit| {
        let texture = audit.core.life.plant_figure_occluder();
        let stride = texture.format().block_copy_size(None).unwrap();
        let depth = read_raw(&audit.rig.gpu, texture, stride);
        let at = pixel * stride as usize;
        f32::from_le_bytes(depth[at..at + 4].try_into().unwrap())
    };
    let cell_depth = occluder_at(&audit);
    let blocks = shot(&mut audit, &view, Some(settings));
    assert_eq!(picks(&blocks)[pixel], Some(0));
    assert!(audit.core.work_counts(&audit.rig.gpu).unwrap().far_written > 0);
    let block_depth = occluder_at(&audit);
    let visible_depth = f32::from_bits(cells.image.surface[pixel][2]);
    assert_eq!(cell_depth, visible_depth, "the plant limits figure depth");
    assert!((cell_depth - block_depth).abs() < 1e-4, "{cell_depth} vs {block_depth}");
    audit.finish();
}
