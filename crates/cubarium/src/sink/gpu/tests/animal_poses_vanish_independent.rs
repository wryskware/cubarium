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
