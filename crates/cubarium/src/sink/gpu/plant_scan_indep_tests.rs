use super::{PARALLEL_PLANTS, PlantScan, PlantSlot, plant_distance, plant_near::plant_proximity};
use crate::voxel::fine_plants::{Built, FineDraw, FinePlants, Looks, Shape, Timing, empty_model};
use cubarium_gpu::wgpu_backend::render_core::{CoreCamera, FinePlace};
use cubarium_voxel_flora::Species::Siphonreed;
use std::sync::Arc;

fn reed(stand: u64, plant: u32, x: i64, z: i64) -> PlantSlot {
    let shape = Shape { species: Siphonreed, step: 1, variant: 0, state: 0, fruit: None, under: None };
    let draw = FineDraw { shape, look: 0, accent: false, fill: [1 << 24; 4], straw: 0, thins: true };
    PlantSlot { stand, species: Siphonreed, plant, root: [x, 4, z], top: 4, fine: Some(draw) }
}

#[test]
fn a_hold_follows_the_stand_across_a_repacked_feed_then_expires_on_camera_motion_alone() {
    let timing = Timing { fade_s: 1., grow_s: 0.25, jitter: 0., colour_fade_s: 1., centre_out: false, hand_s: 0.5 };
    // Only model availability matters. No asset files, upload or background builds.
    let mut plants = FinePlants::with_builder(Arc::new(|_| Ok(Built {
        model: empty_model(0), tuples: 1, states: 1, looks: Looks::of(Siphonreed, 0),
        top: 4., reach: 1., thins: true,
    })), 2, 0, 1, timing);
    plants.step(&[reed(7, 0, 511, 511)], 0., &|_, _| true);

    // Slot zero is reused. After filtering out a coarse plant, the two visible
    // stands are at the tail of a parallel scan, across both seams from the eye.
    let mut feed = vec![PlantSlot { fine: None, ..reed(8, 0, 0, 0) }];
    for i in 0..PARALLEL_PLANTS {
        feed.push(reed(100 + i as u64, i as u32 + 1, 128 + (i / 64) as i64, 128 + (i % 64) as i64));
    }
    let tip = feed.len() as u32 + 1;
    feed.extend([reed(9, tip - 1, 510, 511), reed(7, tip, 511, 511)]);
    let feed = Arc::new(feed);
    let pool = rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap();
    let picture = |plants: &mut FinePlants, now, distance| {
        // At depth 32 the 90 degree lens spans 64 cells, hence 4 px/cell.
        // A target of 4 / sqrt(2) puts both roots halfway between levels.
        let size = (256, 256);
        let view = CoreCamera::perspective([-0.5, 4., -0.5], 0., 30., 90., distance).view(size);
        let world = (512., 512., true);
        let near = plant_proximity(&view, size, 4. / 2f32.sqrt(), 16, world);
        let scan = PlantScan::new(plants.filter_feed(&feed, &[Siphonreed]), &near, &plant_distance(&view, world), &pool);
        let rows = plants.filter_feed(&feed, &[Siphonreed]);
        plants.observe(&rows, now);
        let (flags, n) = scan.finish(&rows, &plants.fine_lookup(), u32::MAX).unwrap();
        plants.step_observed(now, &flags);
        n
    };
    assert_eq!(picture(&mut plants, 1., 32.), 1);
    let drawn = plants.instances(0, 2., false, 1., &|_, _| 1.);
    assert_eq!(drawn.len(), 1);
    assert!(matches!(drawn[0].place, FinePlace::Grown { plant: Some(p), morph, .. }
        if p == tip && morph.id == 7 && morph.handover == 1.));

    assert_eq!(picture(&mut plants, 2., 96.), 0);
    // Still drawing the hand-back fade, but no longer entitled to a hold.
    assert_eq!(plants.draw_count(), 1);
    assert_eq!(picture(&mut plants, 2.25, 32.), 0);
    assert_eq!(picture(&mut plants, 3., 32.), 0);
    assert_eq!(plants.draw_count(), 0);
    assert_eq!(picture(&mut plants, 4., 8.), 2);
    assert!(plants.fine_now(7) && plants.fine_now(9));
}

#[test]
fn a_second_visible_copy_can_admit_a_stand_when_the_closest_copy_would_only_hold_it() {
    use super::plant_near::Proximity;
    // The lens spans 120 cells at the focus, or 4 px per cell. Its eye is
    // 15 cells left of the focus. On a 32-wide ring the next copy is 17
    // cells left of the eye, still within the copy band. It is off axis
    // but closer to the picture plane, projecting to over 6 px per cell.
    let size = (480, 480);
    let view = CoreCamera::framing([32.5, 4., 32.5], 30., 30., 120., 120., size).view(size);
    let target = 4. / 2f32.sqrt();
    let single = plant_proximity(&view, size, target, 16, (512., 64., false));
    assert!(matches!(single(&reed(1, 0, 32, 32)), Proximity::HeldOnly));
    assert!(matches!(single(&reed(2, 1, 0, 32)), Proximity::Near));
    let wrapped = plant_proximity(&view, size, target, 16, (32., 64., false));
    assert!(matches!(wrapped(&reed(1, 0, 0, 32)), Proximity::Near));
}
