//! The owner's paused-edit and running-fade rules, using all posts as the reference.
//! No clock runs during a presenter call and no worker race chooses the schedule.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::encode::tests::{Rig, config};
use crate::voxel::figure::{FigureConfig, FigureTrack, Movement};
use std::collections::BTreeSet;

struct Fixture {
    sample: Sample,
    width: u32,
}

impl Fixture {
    fn new() -> Self {
        let c = config(cubarium_voxel::Topology::Ring);
        let rig = Rig::new(&c);
        let view = rig.fauna.view();
        let animal = view.animals.iter().take(1).cloned().collect::<Vec<_>>();
        let mut p = Producer::new(&VoxelConfig::default(), &c, None);
        let sample = p.build(1, 1, 10, Instant::now(), FaunaView { animals: &animal, ..view });
        assert_eq!(sample.specs.len(), 1, "fixture: one body with no secondary figure");
        Self { sample, width: c.width }
    }

    fn post(&self, sequence: u64, tick: u64, still: bool, ids: impl IntoIterator<Item = u64>) -> Sample {
        let mut s = self.sample.clone();
        s.sequence = sequence;
        s.tick = tick;
        s.sim_s = tick as f64 / f64::from(TICK_HZ);
        s.still = still;
        s.specs = ids.into_iter().map(|id| {
            let mut body = self.sample.specs[0].clone();
            body.key = (id, 0);
            body.pos[0] = id as f64 % f64::from(self.width);
            body
        }).collect();
        s
    }
}

struct Presenter {
    played: u64,
    track: FigureTrack,
}

impl Presenter {
    fn new(f: &Fixture) -> Self {
        Self {
            played: 0,
            track: FigureTrack::new(
                FigureConfig { fade_s: 5.0, movement: Movement::Stepped, ..FigureConfig::default() },
                f.width,
            ),
        }
    }

    fn play(&mut self, s: &Sample) {
        assert!(s.sequence > self.played, "replayed or out of order: {} after {}", s.sequence, self.played);
        s.play(&mut self.track);
        self.played = s.sequence;
    }

    fn frame(&mut self, pair: &Pair, tick: u64, f: &Fixture) -> BTreeSet<u64> {
        for sample in pair.after(1, self.played).into_iter().flatten() {
            self.play(&sample);
        }
        self.draw(tick, f)
    }

    fn draw(&mut self, tick: u64, f: &Fixture) -> BTreeSet<u64> {
        let (_, figures) = self.track.frame(tick as f64, None, &f.sample.models);
        let mut ids = BTreeSet::new();
        for figure in figures {
            assert!(ids.insert(figure.id), "body {} drawn twice", figure.id);
        }
        ids
    }
}

#[test]
fn vanish_queue_generated_departures_match_play_every_post() {
    let f = Fixture::new();
    // Five posts, each removing a different body. Enumerate still / same-tick
    // running / next-tick running. Vary zero through three calls at every gap,
    // including a second request on the same frame clock. Vary worker pickup at
    // the gaps without a frame, and use a smaller queue to force overflow in
    // these short schedules. The exact 16-post boundary is exercised below.
    for kinds in 0..3u32.pow(5) {
        for frames in 0..4u32.pow(4) {
            let initial = f.post(1, 10, false, 1..=6);
            let mut queue = Pair::default();
            queue.reset(1, Some(initial.clone()));
            let mut actual = Presenter::new(&f);
            let mut reference = Presenter::new(&f);
            let mut unbounded = vec![initial];
            actual.frame(&queue, 10, &f);
            reference.play(&unbounded[0]);
            reference.draw(10, &f);
            let (mut tick, mut kind_digits, mut frame_digits) = (10, kinds, frames);
            let mut seen_leaving = BTreeSet::new();
            let mut removals = Vec::new();
            let mut input = None::<Changes<u64>>;
            let mut previous = (1..=6).collect();
            for id in 1..=5 {
                let still = kind_digits % 3 == 0;
                tick += u64::from(kind_digits % 3 == 2);
                kind_digits /= 3;
                let mut post = f.post(id + 1, tick, still, id + 1..=6);
                removals.push((id, still));
                unbounded.push(post.clone());
                let calls = if id == 5 { 6 } else { frame_digits % 4 };
                frame_digits /= 4;
                let ids = (id + 1..=6).collect();
                post.animal_changes = Changes::between(&previous, &ids, tick, still);
                previous = ids;
                if let Some(waiting) = input.take() {
                    post.animal_changes.prepend(waiting, |_| false);
                }
                if calls == 0 && (kinds ^ frames ^ id as u32) & 1 == 0 {
                    input = Some(post.animal_changes);
                    continue;
                }
                queue.publish_with_limit(post, 3);
                for _ in 0..calls {
                    let ids = actual.frame(&queue, tick, &f);
                    for &(removed, by_edit) in &removals {
                        if actual.played > removed {
                            if by_edit {
                                assert!(!ids.contains(&removed), "paused removal {removed} still drawn, kinds {kinds}, frames {frames}");
                            } else if ids.contains(&removed) {
                                seen_leaving.insert(removed);
                            }
                        }
                    }
                }
            }
            for post in unbounded.into_iter().skip(1) {
                reference.play(&post);
            }
            assert_eq!(actual.played, 6, "did not drain, kinds {kinds}, frames {frames}");
            assert_eq!(actual.draw(tick, &f), reference.draw(tick, &f), "kinds {kinds}, frames {frames}");
            assert_eq!(seen_leaving, removals.iter().filter_map(|&(id, still)| (!still).then_some(id)).collect(),
                "lost a running departure, kinds {kinds}, frames {frames}");
            let settled = tick + 6 * u64::from(TICK_HZ);
            assert_eq!(actual.draw(settled, &f), reference.draw(settled, &f));
        }
    }
}

#[test]
fn vanish_queue_running_death_at_the_birth_tick_fades_only_what_can_be_seen() {
    check_transient_departure(11, false);
}

#[test]
fn vanish_queue_running_death_across_three_posts_still_fades_a_drawn_animal() {
    check_transient_departure(12, true);
}

fn check_transient_departure(death_tick: u64, third_post: bool) {
    let f = Fixture::new();
    let initial = f.post(1, 10, false, [2]);
    let birth = f.post(2, 11, false, [1, 2]);
    let death = f.post(3, death_tick, false, []);
    let mut pair = Pair::default();
    pair.reset(1, Some(initial));
    let mut actual = Presenter::new(&f);
    assert_eq!(actual.frame(&pair, 10, &f), BTreeSet::from([2]));
    // Acknowledge the first draw before stalling.
    actual.frame(&pair, 10, &f);
    pair.publish(birth);
    pair.publish(death);
    let mut last_tick = death_tick;
    if third_post {
        last_tick += 1;
        // A quiet third running post can arrive before the reader's next frame.
        pair.publish(f.post(4, last_tick, false, []));
    }
    actual.frame(&pair, last_tick, &f);
    let alpha = |p: &mut Presenter, tick, id| {
        p.track.frame(tick, None, &f.sample.models).0.figures.into_iter()
            .find(|figure| figure.id == id).map(|figure| figure.alpha)
    };
    let half = death_tick as f64 + 2.5 * f64::from(TICK_HZ);
    let end = death_tick as f64 + 5.01 * f64::from(TICK_HZ);
    let transient = alpha(&mut actual, last_tick as f64, 1);
    let drawn = alpha(&mut actual, half, 2).expect("the previously drawn animal must fade");
    assert!((drawn - 0.5).abs() < 1e-6, "the fade starts at the running death");
    // The transient can be skipped. If drawn it may only be in its fade,
    // without a full-size flash, and it is gone by the end of that fade.
    assert!(transient.is_none_or(|a| a < 1.0));
    assert!(alpha(&mut actual, half, 1).is_none_or(|a| transient.is_some_and(|first| a <= first)));
    assert!(alpha(&mut actual, end, 1).is_none());
    assert!(alpha(&mut actual, end, 2).is_none());
}

fn full(f: &Fixture) -> (Pair, Presenter) {
    let mut pair = Pair::default();
    pair.reset(1, Some(f.post(1, 10, false, [1, 2])));
    let mut presenter = Presenter::new(f);
    assert_eq!(presenter.frame(&pair, 10, f), BTreeSet::from([1, 2]));
    presenter.frame(&pair, 10, f);
    // A death followed by an edit removing a different animal, then quiet posts.
    for seq in 2..=17 {
        let tick = 10 + seq / 2;
        pair.publish(f.post(seq, tick, seq % 2 == 1, (2..=2).filter(|_| seq == 2)));
    }
    assert_eq!(pair.queue.len(), 16, "fixture: exactly sixteen unplayed posts");
    (pair, presenter)
}

#[test]
fn vanish_queue_overflow_cannot_attribute_a_running_death_to_a_paused_edit() {
    let f = Fixture::new();
    let (mut pair, mut presenter) = full(&f);
    pair.publish(f.post(18, 19, false, []));
    assert!(presenter.frame(&pair, 19, &f).contains(&1),
        "the 17th unplayed post lost the running death's fade");
}

#[test]
fn vanish_queue_overflow_cannot_turn_a_paused_removal_into_a_running_death() {
    let f = Fixture::new();
    let (mut pair, mut presenter) = full(&f);
    pair.publish(f.post(18, 19, false, []));
    assert!(!presenter.frame(&pair, 19, &f).contains(&2),
        "the 17th unplayed post turned the paired still removal into a fade");
}

#[test]
fn vanish_queue_request_acknowledges_only_played_samples() {
    let f = Fixture::new();
    let mut pair = Pair::default();
    pair.reset(1, Some(f.post(1, 10, false, [1, 2])));
    pair.publish(f.post(2, 11, false, [2]));
    pair.publish(f.post(3, 11, true, []));
    // The presenter asks but cannot stage the requested models. A later post
    // may reclaim sequence 1, the only sample acknowledged in the request.
    let _due = pair.after(1, 1);
    pair.publish(f.post(4, 12, false, []));
    let mut presenter = Presenter::new(&f);
    presenter.play(&f.post(1, 10, false, [1, 2]));
    presenter.draw(10, &f);
    assert_eq!(presenter.frame(&pair, 12, &f), BTreeSet::from([1]));
    assert_eq!(presenter.frame(&pair, 12, &f), BTreeSet::from([1]), "same-clock second request");
    assert_eq!(presenter.played, 4);
}

#[test]
fn vanish_queue_a_paused_removal_after_an_unplayed_return_clears_the_old_fade() {
    let f = Fixture::new();
    let mut pair = Pair::default();
    pair.reset(1, Some(f.post(1, 10, false, [1])));
    let mut presenter = Presenter::new(&f);
    assert_eq!(presenter.frame(&pair, 10, &f), BTreeSet::from([1]));
    pair.publish(f.post(2, 11, false, []));
    assert_eq!(presenter.frame(&pair, 11, &f), BTreeSet::from([1]), "fixture: the original body is fading");
    pair.note_drawn(1, &presenter.track);
    presenter.frame(&pair, 11, &f);
    pair.publish(f.post(3, 11, true, [1]));
    pair.publish(f.post(4, 11, true, []));
    assert_eq!(presenter.frame(&pair, 11, &f), BTreeSet::new());
}

#[test]
fn vanish_queue_stays_bounded_and_reset_discards_stalled_world() {
    let f = Fixture::new();
    let mut pair = Pair::default();
    pair.reset(1, Some(f.post(1, 10, false, [1])));
    for seq in 2..=5 * 60 * u64::from(TICK_HZ) {
        pair.publish(f.post(seq, 10 + seq / 2, seq % 2 == 1, [1, seq]));
        assert!(pair.queue.len() <= 16, "held more than 16 posts at {seq}");
        assert!(pair.queue.iter().all(|s| s.changes.0.len() <= 2),
            "unseen births and departures accumulated at {seq}");
    }
    assert!(!pair.queue.is_empty());
    pair.reset(2, Some(f.post(1, 0, false, [2])));
    // Late publication from the retired worker cannot enter the new world.
    pair.publish(f.post(99999, 99999, false, [1]));
    assert!(pair.after(1, 0).into_iter().all(|s| s.is_none()));
    let samples: Vec<_> = pair.after(2, 0).into_iter().flatten().collect();
    assert_eq!(samples.len(), 1);
    assert_eq!(samples[0].generation, 2);
    assert_eq!(samples[0].specs[0].key.0, 2);
}

#[test]
fn vanish_queue_worker_lane_keeps_an_edit_when_run_resumes_before_pickup() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let view = rig.fauna.view();
    let animal = view.animals[0].id;
    let mut producer = Producer::new(&VoxelConfig::default(), &c, None);
    let initial = producer.build(1, 1, 10, Instant::now(), FaunaView { animals: &view.animals[..1], ..view });
    let f = Fixture { sample: initial.clone(), width: c.width };
    // Model the worker between pickups. Use its actual post entry point,
    // then pick up exactly the roster the real worker would receive.
    let mut worker = Worker {
        lane: Arc::new(PackLane::default()), output: Arc::new(Mutex::new(Pair::default())),
        handle: None, generation: 1, sequence: 1,
        previous_ids: [animal].into_iter().collect(),
    };
    worker.post(1, 10, FaunaView { animals: &[], ..view }, true);
    worker.post(1, 11, FaunaView { animals: &[], ..view }, false);
    let roster = worker.lane.lock().posted.take().expect("the pending roster");
    let newest = producer.build_input(1, roster);
    let mut pair = Pair::default();
    pair.reset(1, Some(initial));
    let mut presenter = Presenter::new(&f);
    assert!(presenter.frame(&pair, 10, &f).contains(&animal), "fixture: initially drawn");
    pair.publish(newest);
    assert!(!presenter.frame(&pair, 11, &f).contains(&animal),
        "one paused removal and a quiet running post before pickup made the removed animal fade");
}

#[test]
fn vanish_queue_running_birth_and_death_use_mains_fade_curve() {
    let f = Fixture::new();
    let mut pair = Pair::default();
    pair.reset(1, Some(f.post(1, 10, false, [1])));
    let mut p = Presenter::new(&f);
    p.frame(&pair, 10, &f);
    pair.publish(f.post(2, 11, false, [2]));
    p.frame(&pair, 11, &f);
    // Main's figure.rs uses smoothstep(t/fade_s) on birth and its complement
    // on death. Evaluate the quarter points by hand on this fixture's 5 s fade.
    for (fraction, born) in [(0.0, 0.0), (0.25, 0.15625), (0.5, 0.5), (0.75, 0.84375), (1.0, 1.0)] {
        let t = 11.0 + fraction * 5.0 * f64::from(TICK_HZ);
        let figures = p.track.frame(t, None, &f.sample.models).0.figures;
        let alpha = |id| figures.iter().find(|figure| figure.id == id).map_or(0.0, |figure| figure.alpha);
        assert!((alpha(1) - (1.0 - born)).abs() < 1e-6, "death at {fraction}: {}", alpha(1));
        assert!((alpha(2) - born).abs() < 1e-6, "birth at {fraction}: {}", alpha(2));
    }
}

#[test]
fn vanish_device_pose_batch_stages_models_and_uses_the_last_samples_lists() {
    use cubarium_voxel_fauna::{Founder, State};
    use crate::sink::gpu::voxel::FineAnimal;

    let _queues = crate::sink::gpu::light::preview_queues();

    // FIX4: the renderers, then the shared device, are let go before the process ends, on a

    // failure too: a device kept past the test crashed or hung its exit in the driver.

    let _device = crate::sink::gpu::GpuShutdownGuard;
    let device = crate::sink::gpu::open_device().expect("the assigned device");
    if std::env::var("MESA_VK_DEVICE_SELECT").as_deref() == Ok("10de:2b85!") {
        assert_eq!(device.adapter.get_info().device, 0x2b85);
    }
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let mut host = super::independent::hosted();
    Arc::get_mut(&mut host.shared).unwrap().cfg.light.emission = true;
    // The baked models, found from this crate (the default `models_dir` is relative, and a
    // test runs in the crate's folder): with the glyphs a Lanternjaw carries no lure to emit.
    Arc::get_mut(&mut host.shared).unwrap().cfg.models_dir = crate::manifest_dir().join("../../assets/voxel-models");
    let mut hook = host.hook();
    let tick = rig.world.tick();
    hook.installed(&rig.world, &rig.flora, &rig.fauna, cubarium_session::HookClock {
        tick, stepped: 0, speed: 1.0, paused: true,
    });
    host.shared.pose_worker.lock().unwrap().take();
    let (generation, lib) = {
        let g = host.shared.sink.lock().unwrap();
        let st = g.as_ref().unwrap();
        assert!(st.sink.packer.published_poses);
        (st.generation, st.sink.packer.models.clone())
    };
    let mut producer = Producer::new(&host.shared.cfg, &c, lib);
    let view = rig.fauna.view();
    let mut roster = view.animals[..1].to_vec();
    let initial = producer.build(generation, 1, tick, Instant::now(), FaunaView { animals: &roster, ..view });
    let old_revision = initial.revision;
    host.shared.poses.lock().unwrap().reset(generation, Some(initial.clone()));
    super::independent::first_frames(&host);

    let mut still = initial.clone();
    still.sequence = 2;
    still.still = true;
    still.fine = vec![FineAnimal { id: 80, founder: Founder::Browser, eating: false }];
    still.emitters = Arc::from([([1, 2, 3], [0.5, 0.25, 0.125])]);
    let mut running = initial;
    running.sequence = 3;
    running.fine.clear();
    running.emitters = Arc::from([([4, 2, 3], [0.25, 0.25, 0.125])]);
    {
        let mut pair = host.shared.poses.lock().unwrap();
        pair.publish(still);
        pair.publish(running.clone());
    }
    {
        let mut guard = host.shared.sink.lock().unwrap();
        let st = guard.as_mut().unwrap();
        host.shared.apply_poses(st);
        assert_eq!(st.poses.sequence(), 3, "two available samples apply in the same call");
        assert_eq!(st.sink.packer.fine_animals, running.fine);
        assert_eq!(st.sink.feed_world.as_ref().unwrap().animal_emitters.as_ref(), running.emitters.as_ref());
    }

    let mut lantern = roster[0].clone();
    lantern.id += 1000;
    lantern.founder = Some(Founder::Lanternjaw);
    lantern.founder_state.lure = 1.0;
    lantern.state = State::Walking;
    // Mid-depth: the ring's z walls drop an emitter cell past them, and at the rig's grazer
    // (z 1.5 voxels) the lure's cell falls outside the world (no emitter at all).
    lantern.pose.z = f64::from(c.depth) / 2.0 * c.voxel_m;
    roster.push(lantern.clone());
    let mut added = producer.build(generation, 4, tick, Instant::now(), FaunaView { animals: &roster, ..view });
    assert!(added.revision > old_revision, "fixture: new model data");
    assert!(!added.emitters.is_empty(), "fixture: the Lanternjaw emits light");
    added.still = true;
    let mut removed = added.clone();
    removed.sequence = 5;
    removed.still = false;
    removed.specs.retain(|spec| spec.key.0 != lantern.id);
    removed.fine.retain(|animal| animal.id != lantern.id);
    removed.emitters = Arc::from([]);
    {
        let mut pair = host.shared.poses.lock().unwrap();
        pair.publish(added);
        pair.publish(removed.clone());
    }
    {
        let mut guard = host.shared.sink.lock().unwrap();
        let st = guard.as_mut().unwrap();
        host.shared.apply_poses(st);
        assert_eq!(st.poses.sequence(), 3, "a model is unusable before its upload");
        assert_eq!(st.models_staged, removed.revision);
        assert!(st.models_submitted < removed.revision);
    }
    for _ in 0..6 {
        host.shared.present(true).unwrap();
    }
    let mut guard = host.shared.sink.lock().unwrap();
    let st = guard.as_mut().unwrap();
    assert_eq!(st.poses.sequence(), 5);
    assert!(st.models_submitted >= removed.revision, "the new model was submitted before playback");
    assert_eq!(st.sink.packer.fine_animals, removed.fine);
    assert!(st.sink.feed_world.as_ref().unwrap().animal_emitters.is_empty(), "no earlier emitter survives the release");
    let (_, drawn) = st.free_figures.back().expect("a submitted frame");
    assert!(drawn.figures.iter().all(|f| (f.first + f.count) as usize <= st.models_submitted));
    // The Lanternjaw came in the still sample and left in the running one after it, and the
    // two were played in one frame (its model was not yet uploaded at the first call): no
    // frame ever showed it. The parent's ruling (2026-12-01): an animal no frame drew need not
    // appear just to fade. So it is never drawn at all, or drawn only as a fade: from the
    // frame clock now on, its alpha never rises, and once any fade is over it is gone (never
    // standing whole). An animal a frame did draw and that leaves while the world runs always
    // fades: the queue's tests hold that.
    let t0 = st.poses.time(Instant::now(), 0.0).expect("a played sample");
    let mut probe = st.sink.figure_track.clone().expect("the figure track");
    let mut last = f32::INFINITY;
    for dt in [0.0, 0.25, 0.5, 1.0, 2.0, 4.0, 8.0, 16.0, 64.0, 256.0, 1.0e4] {
        let alpha = probe.frame(t0 + dt, None, &removed.models).0.figures.iter()
            .find(|f| f.id == lantern.id).map_or(0.0, |f| f.alpha);
        assert!(alpha <= last, "the unseen Lanternjaw's alpha rose to {alpha} at +{dt} (from {last}): it was drawn coming in");
        last = alpha;
    }
    assert_eq!(last, 0.0, "the unseen Lanternjaw is left standing after any fade");
}
