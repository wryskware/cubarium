//! EDITOR-VANISH-FIX2: the pose hand-off ([`Pair`]) over every order of running and still
//! posts up to four deep, with a presenter frame or none at every gap.
//!
//! **The law** (the owner's decision, 2026-11-30: what left while the world ran fades; a
//! paused edit shows at once): a post's departure is gone at once exactly when the post was
//! still (an edit with the world not running) and the presenter played the world as it stood
//! when it stopped (the post's base: the last running post before it, or a still post after
//! that base); every other departure fades (drawn on the frame after, its fade just begun).
//! And always: the presenter plays each sample at most once, in order, ends on the newest
//! post, and draws the animal nothing touched exactly as before.
//! The presenter's side is its contract (`Shared::apply_poses`): every sample the hand-off
//! returns goes on the track in order with its own still flag. Time is supplied.
#![forbid(unsafe_code)]

use super::*;
use crate::sink::gpu::voxel::encode::tests::{Rig, config};
use crate::voxel::figure::{FigureConfig, FigureTrack};

/// Five animals of the rig's roster, well apart: four a post can remove, and the last one.
fn five(rig: &Rig, c: &Config) -> Vec<Animal> {
    let first = rig.fauna.view().animals.first().cloned().expect("fixture: the rig has an animal");
    (0..5u64)
        .map(|i| {
            let mut a = first.clone();
            a.id = first.id + 1000 * i;
            a.pose.x += 5.0 * i as f64 * c.voxel_m;
            a
        })
        .collect()
}

/// One presenter frame: every sample the hand-off returns after the one played, in order.
fn frame(pair: &Pair, played: &mut u64, track: &mut FigureTrack, taken: &mut Vec<(u64, bool)>) -> usize {
    let mut n = 0;
    for s in pair.after(1, *played).into_iter().flatten() {
        track.push_as(s.tick, &s.specs, s.sim_s, s.still);
        *played = s.sequence;
        taken.push((s.sequence, s.still));
        n += 1;
    }
    n
}

fn counts(track: &mut FigureTrack, t: f64, models: &crate::voxel::figure::FigureModels) -> rustc_hash::FxHashMap<u64, usize> {
    let mut n = rustc_hash::FxHashMap::default();
    for f in track.frame(t, None, models).1 {
        *n.entry(f.id).or_insert(0) += 1;
    }
    n
}

/// A post: still (the tick it lands on is the world's, unchanged), or running onto the next
/// tick or the same one (the world unpaused before a tick stepped).
#[derive(Clone, Copy, Debug)]
struct Post {
    still: bool,
    next_tick: bool,
}

/// The orders: 1 to 4 posts, each still or running (onto the next tick or the same), and a
/// presenter frame or none after each post but the last; after the last, frames until the
/// hand-off has nothing new.
fn orders() -> Vec<(Vec<Post>, Vec<bool>)> {
    let mut out = Vec::new();
    for d in 1..=4usize {
        let kinds = [Post { still: true, next_tick: false }, Post { still: false, next_tick: true }, Post { still: false, next_tick: false }];
        let mut posts = vec![Vec::new()];
        for _ in 0..d {
            posts = posts.into_iter().flat_map(|p: Vec<Post>| kinds.iter().map(move |k| [p.clone(), vec![*k]].concat())).collect();
        }
        for p in posts {
            for f in 0..1u32 << (d - 1) {
                out.push((p.clone(), (0..d - 1).map(|i| f >> i & 1 == 1).collect()));
            }
        }
    }
    out
}

#[test]
fn fix2_the_pose_hand_off_obeys_the_law_in_every_order_of_up_to_four_posts() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let roster = five(&rig, &c);
    let keep = roster[4].id;
    let view = rig.fauna.view();
    let fig = FigureConfig { fade_s: 1.0, ..FigureConfig::default() };
    let all = orders();
    assert_eq!(all.len(), 3 + 9 * 2 + 27 * 4 + 81 * 8, "fixture: every order");
    let mut bad = Vec::new();
    let mut still_at_once = 0;
    for (posts, frames) in &all {
        let what = format!("posts {posts:?}, frames after each {frames:?}");
        let mut p = Producer::new(&VoxelConfig::default(), &c, None);
        let mut build = |seq: u64, tick: u64, animals: &[Animal], still: bool| {
            let mut s = p.build(1, seq, tick, Instant::now(), FaunaView { animals, ..view });
            s.still = still;
            s
        };
        let mut pair = Pair::default();
        let mut track = FigureTrack::new(fig.clone(), c.width);
        let (mut played, mut taken) = (0, Vec::new());
        pair.reset(1, Some(build(1, 9, &roster, false)));
        frame(&pair, &mut played, &mut track, &mut taken);
        let models = pair.after(1, 0)[1].clone().expect("the first sample").models.clone();
        let before = counts(&mut track, 9.0, &models);
        // Post j (sequence j + 2) removes roster[j]; its base is the last running post's.
        let (mut tick, mut last_run) = (9u64, 1u64);
        let mut bases = Vec::new();
        for (j, post) in posts.iter().enumerate() {
            bases.push(last_run);
            if !post.still && post.next_tick {
                tick += 1;
            }
            let seq = j as u64 + 2;
            pair.publish(build(seq, tick, &roster[j + 1..], post.still));
            if !post.still {
                last_run = seq;
            }
            if frames.get(j).copied().unwrap_or(false) {
                frame(&pair, &mut played, &mut track, &mut taken);
            }
        }
        for _ in 0..8 {
            if frame(&pair, &mut played, &mut track, &mut taken) == 0 {
                break;
            }
        }
        let newest = posts.len() as u64 + 1;
        let drawn = counts(&mut track, tick as f64, &models);
        if !taken.windows(2).all(|w| w[0].0 < w[1].0) {
            bad.push(format!("{what}: a sample played twice or out of order: {taken:?}"));
        }
        if taken.last().map(|t| t.0) != Some(newest) {
            bad.push(format!("{what}: the presenter does not end on the newest post: {taken:?}"));
        }
        if drawn.get(&keep) != before.get(&keep) {
            bad.push(format!("{what}: the untouched animal drawn {:?} times, {:?} before", drawn.get(&keep), before.get(&keep)));
        }
        for (j, post) in posts.iter().enumerate() {
            let (id, seq) = (roster[j].id, j as u64 + 2);
            let saw = taken.iter().any(|t| t.0 >= bases[j] && t.0 < seq);
            let at_once = post.still && saw;
            still_at_once += usize::from(at_once);
            let n = drawn.get(&id).copied();
            let ok = if at_once { n.is_none() } else { n.is_some() && n == before.get(&id).copied() };
            if !ok {
                bad.push(format!("{what}: the animal post {j} removed ({}) drawn {n:?} times, want {}; played {taken:?}",
                    if post.still { "still" } else { "running" }, if at_once { "none (at once)" } else { "as before (fading)" }));
            }
        }
    }
    assert!(still_at_once > 0, "fixture: some paused edit was seen");
    assert!(bad.is_empty(), "{} of {} orders wrong:\n{}", bad.len(), all.len(), bad.iter().take(20).cloned().collect::<Vec<_>>().join("\n"));
}

/// **A still edit, then a running post at the same tick, no frame between** (the world set
/// running before a tick stepped, a change landing in that period, the presenter not yet at
/// its next frame). The presenter had played the world as it stopped, so the edit's removal
/// is gone at once and the running one fades: the hand-off keeps the still sample beside the
/// running one rather than letting the running one replace it.
#[test]
fn fix2_a_still_edit_then_a_running_post_at_the_same_tick_before_a_frame_keeps_the_edit_at_once() {
    let c = config(cubarium_voxel::Topology::Ring);
    let rig = Rig::new(&c);
    let roster = five(&rig, &c);
    let (a, b) = (roster[0].id, roster[1].id);
    let view = rig.fauna.view();
    let mut p = Producer::new(&VoxelConfig::default(), &c, None);
    let mut build = |seq: u64, tick: u64, animals: &[Animal], still: bool| {
        let mut s = p.build(1, seq, tick, Instant::now(), FaunaView { animals, ..view });
        s.still = still;
        s
    };
    let mut pair = Pair::default();
    let mut track = FigureTrack::new(FigureConfig { fade_s: 1.0, ..FigureConfig::default() }, c.width);
    let (mut played, mut taken) = (0, Vec::new());
    pair.reset(1, Some(build(1, 10, &roster, false)));
    frame(&pair, &mut played, &mut track, &mut taken);
    let models = pair.after(1, 0)[1].clone().expect("the first sample").models.clone();
    pair.publish(build(2, 10, &roster[1..], true));
    pair.publish(build(3, 10, &roster[2..], false));
    frame(&pair, &mut played, &mut track, &mut taken);
    let drawn = counts(&mut track, 10.0, &models);
    assert_eq!(taken, vec![(1, false), (2, true), (3, false)], "the edit and the running post, in order");
    assert!(!drawn.contains_key(&a), "the animal the paused edit removed is drawn");
    assert!(drawn.contains_key(&b), "the animal that left while the world ran is not drawn on the frame after (it must fade)");
}
