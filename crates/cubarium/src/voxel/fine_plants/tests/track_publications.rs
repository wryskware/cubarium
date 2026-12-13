//! Exercise the publication and selection path with the synchronous column models.
use super::*;
use crate::sink::gpu::voxel::plant_selection;

fn presenter() -> FinePlants {
    let mut p = plants(4);
    p.set_timing(Timing {
        fade_s: 2., grow_s: 0.25, jitter: 0., colour_fade_s: 2., centre_out: false, hand_s: 0.5,
    });
    p
}

fn morphs(p: &FinePlants, now: f64) -> Vec<PlantMorph> {
    p.instances(0, 2., false, now, &|_, _| 1.).into_iter().map(|i| match i.place {
        FinePlace::Grown { morph, .. } => morph,
        _ => panic!("expected a grown plant"),
    }).collect()
}

#[test]
fn tentative_matches_wait_for_the_picture_before_reclaiming_tracks_and_starting_clocks() {
    let mut p = presenter();
    let row = |id| slot(id, draw(0));
    p.step(&[row(10), row(20)], 0., &|_, _| true);
    let current = Arc::new(vec![row(20)]);
    p.observe(&current, 1.);
    p.step_observed(1., &[true]);

    // The upload proposes bringing 10 back, losing 20 and adding 30.
    // Withhold that picture and keep drawing the current publication.
    let next = Arc::new(vec![row(10), row(30)]);
    assert!(p.needs_match(&next));
    drop(p.match_rows(&next));
    assert!(!p.needs_match(&current));
    p.step_observed(1.25, &[true]);
    assert_eq!(since(&p, 1.25), [(10, 0.25), (20, 1.0e6)]);

    let matched = Box::new(p.match_rows(&next));
    p.observe_matched(&next, 1.5, Some(matched));
    assert_eq!([0, 1].map(p.fine_lookup()), [true, false]);
    p.step_observed(1.5, &[true; 2]);
    let shown = morphs(&p, 1.75);
    assert_eq!(shown[0].count, 3);
    assert_eq!(shown[0].states[1].since, 0.75);
    assert_eq!(since(&p, 1.75), [(10, 0.25), (20, 0.25), (30, 0.25)]);
}

#[test]
fn a_changed_filter_or_camera_step_invalidates_tentative_holds() {
    let mut p = presenter();
    let reed = slot(10, draw(0));
    let mut cap = draw(0);
    cap.shape.species = Species::Glowcap;
    let feed = Arc::new(vec![reed, slot(20, cap)]);
    p.step(&[reed], 0., &|_, _| true);
    let caps = p.filter_feed(&feed, &[Species::Glowcap]);
    let matched = Box::new(p.match_rows(&caps));
    let reeds = p.filter_feed(&feed, &[Species::Siphonreed]);
    p.observe_matched(&reeds, 1., Some(matched));
    assert!(p.fine_lookup()(0));
    p.step_observed(1., &[true]);

    // An intervening turn of the camera hands back the same stand.
    // The two list identities alone cannot validate its hold.
    let repacked = Arc::new(vec![reed]);
    let matched = Box::new(p.match_rows(&repacked));
    p.step_observed(1.25, &[false]);
    p.observe_matched(&repacked, 1.5, Some(matched));
    assert!(!p.fine_lookup()(0));
}

#[test]
fn shared_roots_keep_distinct_birth_times_and_a_missing_offscreen_stand_starts_over() {
    let mut p = presenter();
    // All share a root and a reusable plant slot. Only 30 is present throughout.
    let row = |id| slot(id, draw(0));
    let coarse = PlantSlot { fine: None, ..row(99) };
    p.step(&[row(10)], 0., &|_, _| false);
    p.step(&[row(40), coarse, row(30)], 1., &|_, _| false);
    p.step(&[row(30), row(50), coarse], 1.25, &|_, _| false);
    let rows = Arc::new(vec![coarse, row(50), row(40), row(30)]);
    p.observe(&rows, 1.5);
    p.step_observed(1.5, &[false; 4]);
    assert!(morphs(&p, 1.5).is_empty());

    // The camera moves without a new publication. Stand 40 missed a picture
    // before returning at 1.5, so its earlier appearance at 1.0 no longer counts.
    p.observe(&rows, 1.75);
    let (selected, _) = plant_selection(&rows, &|_, _| true, &p.fine_lookup(), &|_| 1., 4, None);
    p.step_observed(1.75, &selected);
    assert_eq!(since(&p, 1.75), [(30, 0.75), (40, 0.25), (50, 0.5)]);
}

#[test]
fn returning_during_disappearance_keeps_the_fade_while_a_replacement_grows_from_scratch() {
    let mut p = presenter();
    let row = |id| slot(id, draw(0));
    p.step(&[row(10), row(20)], 0., &|_, _| true);
    p.step(&[], 1., &|_, _| true);
    let fading = p.instances(0, 2., false, 1.25, &|_, _| 1.);
    assert_eq!(fading.len(), 2);
    assert_eq!(fading[0].model, fading[1].model);

    // Both vanished. Only 10 returns. The camera would keep an existing
    // fine stand at this distance, but admit a newcomer only at 20's site.
    let moved = PlantSlot { root: [9, 1, 0], plant: 7, ..row(10) };
    let rows = Arc::new(vec![row(30), moved]);
    p.observe(&rows, 1.5);
    let (selected, _) = plant_selection(&rows, &|s, held| held || s.stand == 30, &p.fine_lookup(), &|_| 1., 2, None);
    p.step_observed(1.5, &selected);
    let shown = morphs(&p, 2.);
    let [back, gone, new] = shown.as_slice() else { panic!("expected all three fades") };
    assert_eq!([back.id, gone.id, new.id], [10, 20, 30]);
    assert_eq!((back.handover, back.count), (1., 3));
    assert_eq!((back.states[1].since, back.newest().since), (1., 0.5));
    assert_eq!(back.states[0].model_state, back.newest().model_state);
    assert_ne!(back.states[1].model_state, back.newest().model_state);
    assert_eq!((gone.count, gone.newest().since), (2, 1.));
    assert_eq!((new.count, new.newest().since), (2, 0.5));

    // No more publications. Only 20 has finished fading at t=3.
    p.observe(&rows, 3.);
    p.step_observed(3., &[true; 2]);
    assert_eq!(since(&p, 3.), [(10, 1.5), (30, 1.5)]);
    p.observe(&rows, 3.5);
    p.step_observed(3.5, &[true; 2]);
    let settled: Vec<_> = morphs(&p, 3.5).iter().map(|m| (m.id, m.count)).collect();
    assert_eq!(settled, [(10, 1), (30, 1)]);
}

#[test]
fn an_offscreen_return_hands_back_to_coarse_even_if_the_packet_stays_current() {
    let mut p = presenter();
    let rows = Arc::new(vec![slot(10, draw(0))]);
    p.step(&rows, 0., &|_, _| true);
    p.step(&[], 1., &|_, _| true);
    // 10 is back in the world, outside the camera. The half-second handover
    // should finish well before the original two-second disappearance would.
    p.observe(&rows, 1.25);
    p.step_observed(1.25, &[false]);
    assert_eq!(morphs(&p, 1.5)[0].handover, 0.5);
    p.observe(&rows, 1.75);
    assert!(!p.fine_lookup()(0));
    p.step_observed(1.75, &[false]);
    assert!(morphs(&p, 1.75).is_empty());

    // The same living stand comes near again. No second birth.
    p.observe(&rows, 2.);
    p.step_observed(2., &[true]);
    let m = morphs(&p, 2.25)[0];
    assert_eq!((m.id, m.count, m.handover), (10, 1, 0.5));
}

#[test]
fn a_settled_model_still_reads_the_picture_clock_lighting_and_pass_settings() {
    let mut p = presenter();
    let rows = Arc::new(vec![slot(9, draw(0))]);
    p.observe(&rows, 0.);
    p.step_observed(0., &[false]);
    p.step_observed(1., &[true]);
    let first = p.instances(0, 2., false, 1., &|_, _| 1.)[0];
    assert_eq!(p.puts(false).len(), 1);

    p.step_observed(1.25, &[true]);
    assert_eq!((p.stats.arriving, p.stats.changing), (1, 0));
    let next = p.instances(12, 3., true, 1.25, &|_, _| 0.25)[0];
    let FinePlace::Grown { quarter, exponent, morph, .. } = next.place else { unreachable!() };
    assert_eq!(next.model, first.model + 12);
    assert_eq!((quarter, exponent), (model::plant_quarter(9), 3.));
    assert_eq!((morph.glow, morph.handover), (0.25, 0.5));

    p.step_observed(1.5, &[true]);
    assert_eq!(p.stats.arriving, 0);
    assert_eq!(morphs(&p, 1.5)[0].handover, 1.);
    assert!(p.puts(false).is_empty());
}

#[test]
fn a_shifted_row_stays_put_while_its_missing_neighbour_shrinks() {
    let mut p = presenter();
    let row = |id| slot(id, draw(0));
    p.step_selected(&[row(8), row(3), row(5)], 0., &[true; 3]);
    let rows = Arc::new(vec![row(8), row(5)]);
    p.observe(&rows, 1.);
    p.step_observed(1., &[true; 2]);
    p.step_observed(2., &[true; 2]);
    let shown = morphs(&p, 2.);
    assert_eq!(shown.iter().map(|m| (m.id, m.count)).collect::<Vec<_>>(), [(3, 2), (5, 1), (8, 1)]);
    assert_eq!(p.stats.changing, 1);
    p.step_observed(3., &[true; 2]);
    assert_eq!(since(&p, 3.), [(5, 1.0e6), (8, 1.0e6)]);
}

#[test]
fn reordered_stands_keep_their_tips_and_share_the_right_model_after_growth() {
    let mut p = presenter();
    p.cache_bytes = 0; // Evict a model as soon as it loses its slot.
    let row = |id, step, plant| PlantSlot { plant, ..slot(id, draw(step)) };
    let shown = |p: &FinePlants, now| {
        p.instances(0, 2., false, now, &|_, _| 1.).into_iter().map(|i| match i.place {
            FinePlace::Grown { plant: Some(tip), morph, .. } => (morph.id, tip, morph.count, i.model),
            _ => panic!("expected a grown plant with a tip"),
        }).collect::<Vec<_>>()
    };

    // 20 starts with 10's model and grows into 30's. Both neighbours stay settled.
    let tall = row(30, 1, 2);
    p.step_selected(&[row(10, 0, 0), row(20, 0, 1), tall], 0., &[true; 3]);
    let initial = p.instances(0, 2., false, 0., &|_, _| 1.);
    let (small, large) = (initial[0].model, initial[2].model);
    assert_ne!(small, large);
    assert_eq!(initial[1].model, small);
    assert_eq!(p.puts(false).len(), 2);

    // The tips swap before the rows do. Only 10's tip changes in its row.
    let short = row(10, 0, 1);
    let growing = row(20, 1, 0);
    p.step_selected(&[short, growing, tall], 1., &[true; 3]);
    let puts = p.puts(false);
    assert_eq!(puts.len(), 1);
    let change = puts[0].0;
    assert!(change != small && change != large);
    let during = [(10, 1, 1, small), (20, 0, 2, change), (30, 2, 1, large)];
    assert_eq!(shown(&p, 1.), during);
    p.step_selected(&[growing, short, tall], 2., &[true; 3]);
    assert_eq!(shown(&p, 2.), during);
    assert_eq!(morphs(&p, 2.)[1].newest().weight, 0.5);

    p.step_observed(3., &[true; 3]);
    p.step_observed(4., &[true; 3]);
    let released = p.puts(false);
    assert_eq!(released.len(), 1);
    assert!(released[0].0 == change && released[0].1.levels.is_empty());
    assert_eq!(p.stats.built, 2);
    assert_eq!(shown(&p, 4.), [(10, 1, 1, small), (20, 0, 1, large), (30, 2, 1, large)]);
}
