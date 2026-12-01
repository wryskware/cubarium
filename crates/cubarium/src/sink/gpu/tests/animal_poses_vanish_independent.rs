//! EDITOR-VANISH-TESTS (independent): the animal pose hand-off when a running change and a
//! paused edit come close together.
//!
//! The requirement (the owner, 2026-11-30, "yes make them vanish"): in a world that is not
//! running an edit shows at once; what a death looks like while the world RUNS (a fade) must
//! not change. So whatever the presenter happens to take from the pose hand-off ([`Pair`]),
//! an animal that left in a running tick fades out (it is still drawn on the frame right
//! after its tick, at nearly full weight, since the fade has only just begun), and an animal
//! removed by a paused edit is not drawn. The presenter's side here is its contract: every
//! sample newer than the one it played goes on the track, in order, with the sample's own
//! still flag (`Shared::apply_poses`). Time is supplied: the drawn clock is held at the tick.
#![forbid(unsafe_code)]

use super::*;

/// Two animals of the rig's roster, `a` and `b`, well apart.
fn two(rig: &Rig, c: &Config) -> Vec<Animal> {
    let mut roster = rig.fauna.view().animals.to_vec();
    assert!(!roster.is_empty(), "fixture: the rig has an animal");
    roster.truncate(1);
    let mut b = roster[0].clone();
    b.id = roster[0].id + 1000;
    b.pose.x += 6.0 * c.voxel_m;
    roster.push(b);
    roster
}

/// The presenter takes every sample newer than the one it played, in order, with its flag.
fn take(pair: &Pair, played: &mut u64, track: &mut FigureTrack) -> Vec<(u64, bool)> {
    let mut got = Vec::new();
    for s in pair.after(1, *played).into_iter().flatten() {
        track.push_as(s.tick, &s.specs, s.sim_s, s.still);
        *played = s.sequence;
        got.push((s.sequence, s.still));
    }
    got
}

/// The ids drawn at clock `t` (ticks).
fn drawn(track: &mut FigureTrack, t: f64, models: &crate::voxel::figure::FigureModels) -> Vec<u64> {
    let mut ids: Vec<u64> = track.frame(t, None, models).1.iter().map(|f| f.id).collect();
    ids.sort_unstable();
    ids.dedup();
    ids
}

/// **A death in the last running tick, then a paused edit before the presenter's next
/// frame: the dead animal still fades, the removed one is gone.** Tick 9 shows both animals
/// (played). Tick 10 runs and `a` dies (a running sample). The world pauses at tick 10 and
/// an edit removes `b` (a still sample at the same tick). Played with a frame between the
/// two samples (the control) and with none (two posts with no frame between): both must
/// draw `a` (its fade has just begun) and not `b`. Rejects a hand-off that lets the paused
/// edit's flag stand for a running change it swallowed (the dead animal popping out).
#[test]
fn vanish_indep_a_death_while_running_still_fades_when_a_paused_edit_follows_before_a_frame() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let roster = two(&rig, &c);
    let (a, b) = (roster[0].id, roster[1].id);
    let view = rig.fauna.view();
    for frame_between in [true, false] {
        let mut p = Producer::new(&VoxelConfig::default(), &c, None);
        let mut sample = |seq: u64, tick: u64, animals: &[Animal], still: bool| {
            let mut s = p.build(1, seq, tick, Instant::now(), FaunaView { animals, ..view });
            s.still = still;
            s
        };
        let mut pair = Pair::default();
        let mut track = FigureTrack::new(FigureConfig::default(), c.width);
        let mut played = 0;
        pair.reset(1, Some(sample(1, 9, &roster, false)));
        take(&pair, &mut played, &mut track);
        let models = pair.after(1, 0)[1].clone().expect("the first sample").models.clone();
        assert_eq!(drawn(&mut track, 9.0, &models), vec![a, b], "fixture: both drawn at tick 9");

        // Tick 10 runs: `a` dies.
        pair.publish(sample(2, 10, &roster[1..], false));
        let mut got = Vec::new();
        if frame_between {
            got.extend(take(&pair, &mut played, &mut track));
        }
        // Paused at tick 10: the editor removes `b`.
        pair.publish(sample(3, 10, &[], true));
        got.extend(take(&pair, &mut played, &mut track));
        let ids = drawn(&mut track, 10.0, &models);
        assert!(
            ids.contains(&a),
            "frame between the posts {frame_between}: the animal that died in the running tick is not drawn on the frame after it \
             (a running death must fade); samples played (sequence, still): {got:?}"
        );
        assert!(!ids.contains(&b), "frame between the posts {frame_between}: the animal removed while paused is still drawn; played {got:?}");
    }
}

/// **An animal added by a paused edit is drawn whole at once; one born while the world runs
/// still fades in.** Tick 9 shows `a` alone (played). At tick 10 `b` comes, once in a still
/// sample (an editor placement, paused) and once in a running one (a birth). Drawn at the
/// clock of tick 10 (no time since): the still one at full weight, the running one at the
/// very start of its fade-in (today's look). Rejects a track that fades in what a paused
/// edit added (invisible while the frame clock is held) and one that drops the running fade.
#[test]
fn vanish_indep_an_animal_added_while_paused_is_whole_at_once_and_a_running_birth_fades_in() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let roster = two(&rig, &c);
    let b = roster[1].id;
    let view = rig.fauna.view();
    for still in [true, false] {
        let mut p = Producer::new(&VoxelConfig::default(), &c, None);
        let s9 = p.build(1, 1, 9, Instant::now(), FaunaView { animals: &roster[..1], ..view });
        let s10 = p.build(1, 2, 10, Instant::now(), FaunaView { animals: &roster, ..view });
        let mut track = FigureTrack::new(FigureConfig::default(), c.width);
        track.push_as(s9.tick, &s9.specs, s9.sim_s, false);
        track.push_as(s10.tick, &s10.specs, s10.sim_s, still);
        let (frame, _) = track.frame(10.0, None, &s10.models);
        let alpha = frame.figures.iter().filter(|f| f.id == b).map(|f| f.alpha).fold(None, |m: Option<f32>, a| Some(m.map_or(a, |m| m.max(a))));
        if still {
            assert_eq!(alpha, Some(1.0), "an animal placed while paused is not drawn whole at once (alpha {alpha:?})");
        } else {
            assert!(alpha.is_none_or(|a| a < 0.01), "a birth while the world runs no longer fades in (alpha {alpha:?} at its first frame)");
        }
    }
}

/// **The pose worker hands the presenter each post's running or paused state.** A worker
/// started on a rig posts tick 10 as a paused edit and tick 11 as a running tick; the sample
/// of each that reaches the hand-off says still for the first and not for the second (what
/// the track then draws at once or fades, the tests above). Bounded waits on the hand-off.
#[test]
fn vanish_indep_the_pose_worker_carries_whether_the_world_ran_to_the_presenter() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let pair = Arc::new(Mutex::new(Pair::default()));
    pair.lock().unwrap().reset(1, None);
    let mut worker = Worker::start(Producer::new(&VoxelConfig::default(), &c, None), 1, pair.clone()).expect("the pose worker");
    let newest = |tick: u64| {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            if let Some(s) = pair.lock().unwrap().after(1, 0)[1].clone().filter(|s| s.tick == tick) {
                return s;
            }
            assert!(Instant::now() < deadline, "no sample of tick {tick} within 10 s");
            std::thread::sleep(Duration::from_millis(1));
        }
    };
    worker.post(1, 10, rig.fauna.view(), true);
    assert!(newest(10).still, "a paused edit's sample reached the presenter as a running change");
    worker.post(1, 11, rig.fauna.view(), false);
    assert!(!newest(11).still, "a running tick's sample reached the presenter as a paused edit");
}

/// Three animals of the rig's roster, well apart: `a`, `b` and `c`.
fn three(rig: &Rig, c: &Config) -> Vec<Animal> {
    let mut roster = two(rig, c);
    let mut third = roster[0].clone();
    third.id = roster[0].id + 2000;
    third.pose.x += 12.0 * c.voxel_m;
    roster.push(third);
    roster
}

/// How many figures of each id the frame at clock `t` draws.
fn counts(track: &mut FigureTrack, t: f64, models: &crate::voxel::figure::FigureModels) -> rustc_hash::FxHashMap<u64, usize> {
    let mut n = rustc_hash::FxHashMap::default();
    for f in track.frame(t, None, models).1 {
        *n.entry(f.id).or_insert(0) += 1;
    }
    n
}

/// **The parent's fix to the pose hand-off (`Pair::publish`), every order of two posts.**
/// Tick 9 shows `a`, `b`, `c` (played). Post X at tick 10 drops `a`; post Y, at tick 10 again
/// or at tick 11, drops `b`; each running or still; the presenter plays between them or not.
/// The presenter then takes every newer sample in order and draws at Y's tick (the clock
/// held, a fade of 1 s, so a running departure is still on screen). From the requirement:
/// what left while the world ran fades (drawn), what a paused edit removed is gone at once,
/// nothing else changes (`c` drawn exactly as often as at tick 9: never dropped, never
/// doubled), and no sample is played twice. Not asserted, and reported: a still X then a
/// running Y at the SAME tick with no frame between (the world unpaused before any tick
/// stepped and before a frame): the hand-off keeps only Y, so `a` fades, as the worker's own
/// merge of a waiting still roster into a running one does.
#[test]
fn vanish_indep_the_pose_hand_off_keeps_each_departure_s_running_or_still_in_every_order_of_two_posts() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let roster = three(&rig, &c);
    let (a, b, k) = (roster[0].id, roster[1].id, roster[2].id);
    let view = rig.fauna.view();
    let fig = FigureConfig { fade_s: 1.0, ..FigureConfig::default() };
    let mut bad = Vec::new();
    for x_still in [false, true] {
        for y_still in [false, true] {
            for next_tick in [false, true] {
                for frame_between in [false, true] {
                    let what = format!("X {} at 10, Y {} at {}, frame between {frame_between}", if x_still { "still" } else { "running" }, if y_still { "still" } else { "running" }, if next_tick { 11 } else { 10 });
                    let mut p = Producer::new(&VoxelConfig::default(), &c, None);
                    let mut sample = |seq: u64, tick: u64, animals: &[Animal], still: bool| {
                        let mut s = p.build(1, seq, tick, Instant::now(), FaunaView { animals, ..view });
                        s.still = still;
                        s
                    };
                    let mut pair = Pair::default();
                    let mut track = FigureTrack::new(fig.clone(), c.width);
                    let mut played = 0;
                    let mut taken = Vec::new();
                    pair.reset(1, Some(sample(1, 9, &roster, false)));
                    taken.extend(take(&pair, &mut played, &mut track));
                    let models = pair.after(1, 0)[1].clone().expect("the first sample").models.clone();
                    let at9 = counts(&mut track, 9.0, &models);
                    assert!(at9.contains_key(&a) && at9.contains_key(&b) && at9.contains_key(&k), "fixture: all three drawn at tick 9");

                    pair.publish(sample(2, 10, &roster[1..], x_still));
                    if frame_between {
                        taken.extend(take(&pair, &mut played, &mut track));
                    }
                    let y_tick = if next_tick { 11 } else { 10 };
                    pair.publish(sample(3, y_tick, &roster[2..], y_still));
                    let [first, second] = pair.after(1, 0);
                    if let (Some(f), Some(s)) = (&first, &second) {
                        assert!(s.revision >= f.revision && s.models.voxels()[..f.revision] == f.models.voxels()[..f.revision], "{what}: the newer sample's models are not the older's and more");
                    }
                    taken.extend(take(&pair, &mut played, &mut track));
                    let drawn = counts(&mut track, y_tick as f64, &models);
                    let seqs: Vec<u64> = taken.iter().map(|t| t.0).collect();
                    if !seqs.windows(2).all(|w| w[0] < w[1]) {
                        bad.push(format!("{what}: a sample played twice or out of order: {taken:?}"));
                    }
                    if drawn.get(&k) != at9.get(&k) {
                        bad.push(format!("{what}: the animal nothing changed is drawn {:?} times, {:?} at tick 9", drawn.get(&k), at9.get(&k)));
                    }
                    let merged = x_still && !y_still && !next_tick && !frame_between;
                    if !merged && drawn.contains_key(&a) == x_still {
                        bad.push(format!("{what}: `a` (left in X) drawn {}; played {taken:?}", drawn.contains_key(&a)));
                    }
                    if drawn.contains_key(&b) == y_still {
                        bad.push(format!("{what}: `b` (left in Y) drawn {}; played {taken:?}", drawn.contains_key(&b)));
                    }
                }
            }
        }
    }
    assert!(bad.is_empty(), "{} of 16 orders wrong:\n{}", bad.len(), bad.join("\n"));
}

/// **Pause, edit, unpause and the next tick, all before the presenter's next frame.** Tick
/// 9 shows `a`, `b`, `c` (played). Tick 10 runs and `a` dies (running); paused at tick 10 the
/// editor removes `b` (still); the world runs again and tick 11 comes (running, `c` alone).
/// The presenter then takes what the hand-off holds. From the requirement: `a` left while
/// the world ran, so it fades (drawn at tick 11 with a 1 s fade); `b` was removed by a paused
/// edit and is gone; `c` drawn as before.
#[test]
fn vanish_indep_a_running_death_still_fades_when_pause_edit_and_the_next_tick_all_come_before_a_frame() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let roster = three(&rig, &c);
    let (a, b, k) = (roster[0].id, roster[1].id, roster[2].id);
    let view = rig.fauna.view();
    let mut p = Producer::new(&VoxelConfig::default(), &c, None);
    let mut sample = |seq: u64, tick: u64, animals: &[Animal], still: bool| {
        let mut s = p.build(1, seq, tick, Instant::now(), FaunaView { animals, ..view });
        s.still = still;
        s
    };
    let mut pair = Pair::default();
    let mut track = FigureTrack::new(FigureConfig { fade_s: 1.0, ..FigureConfig::default() }, c.width);
    let mut played = 0;
    pair.reset(1, Some(sample(1, 9, &roster, false)));
    take(&pair, &mut played, &mut track);
    let models = pair.after(1, 0)[1].clone().expect("the first sample").models.clone();
    pair.publish(sample(2, 10, &roster[1..], false));
    pair.publish(sample(3, 10, &roster[2..], true));
    pair.publish(sample(4, 11, &roster[2..], false));
    let got = take(&pair, &mut played, &mut track);
    let ids = drawn(&mut track, 11.0, &models);
    assert!(ids.contains(&k), "the animal nothing changed is not drawn; played {got:?}");
    assert!(!ids.contains(&b), "the animal removed while paused is drawn; played {got:?}");
    assert!(ids.contains(&a), "the animal that died while the world ran is not drawn on the frame after (a running death must fade): played (sequence, still) {got:?}");
}

/// **A new world's first sample, then a paused edit before the presenter's first frame of
/// it.** The old world (generation 1) had samples; `reset` to generation 2 with its initial
/// sample (tick 7: `a`, `b`), then a still sample at tick 7 without `b`. The presenter, new
/// to the world, takes only generation 2's samples, both, in order: `a` drawn whole (the
/// first picture of a world fades nothing in), `b` gone.
#[test]
fn vanish_indep_a_paused_edit_right_after_a_new_world_s_first_sample_draws_at_once() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let roster = two(&rig, &c);
    let (a, b) = (roster[0].id, roster[1].id);
    let view = rig.fauna.view();
    let mut p = Producer::new(&VoxelConfig::default(), &c, None);
    let mut sample = |g: u64, seq: u64, tick: u64, animals: &[Animal], still: bool| {
        let mut s = p.build(g, seq, tick, Instant::now(), FaunaView { animals, ..view });
        s.still = still;
        s
    };
    let mut pair = Pair::default();
    pair.reset(1, Some(sample(1, 1, 30, &roster, false)));
    pair.publish(sample(1, 2, 31, &roster, false));
    pair.reset(2, Some(sample(2, 1, 7, &roster, false)));
    pair.publish(sample(2, 2, 7, &roster[..1], true));
    let got: Vec<(u64, u64, bool)> = pair.after(2, 0).into_iter().flatten().map(|s| (s.generation, s.sequence, s.still)).collect();
    assert_eq!(got, vec![(2, 1, false), (2, 2, true)], "the new world's initial and its paused edit, in order, and nothing of the old world");
    assert!(pair.after(1, 0).iter().all(Option::is_none), "the old world's samples are gone");
    let mut track = FigureTrack::new(FigureConfig { fade_s: 1.0, ..FigureConfig::default() }, c.width);
    let mut models = None;
    for s in pair.after(2, 0).into_iter().flatten() {
        track.push_as(s.tick, &s.specs, s.sim_s, s.still);
        models = Some(s.models.clone());
    }
    let (frame, _) = track.frame(7.0, None, models.as_ref().unwrap());
    let alpha_a = frame.figures.iter().filter(|f| f.id == a).map(|f| f.alpha).fold(0.0f32, f32::max);
    assert_eq!(alpha_a, 1.0, "the new world's animal is not drawn whole");
    assert!(!frame.figures.iter().any(|f| f.id == b), "the animal removed while paused is drawn");
}
