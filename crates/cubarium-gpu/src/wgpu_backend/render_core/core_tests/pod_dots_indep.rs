//! RS-DRAW-TESTS (independent pass): the rimling's swarms as dots, on the CPU (no device),
//! against RS-DRAW's requirement ("Deliver" 2): a pod draws at most one dot a head and at most
//! a cap, fewer (never more) with distance and at least one while it is drawn; a caught head
//! removes one dot and leaves the others where they were; after a merge or a split every pod
//! draws what its own count asks; the swarms' budget is their own and never takes, moves or
//! drops a particle's slot. Every knob is this file's own (the look is interim and tuned
//! elsewhere): nothing here pins a default.
#![forbid(unsafe_code)]

use super::*;
use crate::particles::{EmitterId, Pod};
use crate::wgpu_backend::render_core::particles::{Instance, Particle};
use crate::wgpu_backend::render_core::pod_dots::{DotShape, PodBook, PodLook, dots_for, evaluate_pods, instance_id};

/// A ring 256 voxels round, 256 deep (no z wrap).
const DIMS: [f32; 3] = [256.0, 48.0, 256.0];

fn look(dots_max: u32, budget: u32, full_vox: f32) -> PodLook {
    PodLook { on: true, dots_max, budget, full_vox, dot_vox: 0.05, flying_spread_vox: 1.5, settled_spread_vox: 2.5, rgb: [0.2, 0.4, 0.6], shape: DotShape::Disc }
}

/// The game's 45-degree pitch, 50 voxels from the middle of the ring.
fn view() -> CoreView {
    CoreCamera::perspective([128.0, 10.0, 128.0], 30.0, 45.0, 40.0, 50.0).view((320, 180))
}

fn flying(id: u64, at: [f32; 3], count: u32) -> Pod {
    Pod { id, at, count, flying: true, crown: None }
}

fn book(look: PodLook, pods: &[Pod]) -> PodBook {
    let mut b = PodBook::default();
    b.set_look(look);
    b.take(pods);
    b
}

/// The dots of pod `id` (slot, position), by slot.
fn dots_of(out: &[Instance], id: u64) -> Vec<(u32, [f32; 3])> {
    let mut d: Vec<(u32, [f32; 3])> = out.iter().filter(|i| i.id == instance_id(id)).map(|i| (i.slot, i.p.pos)).collect();
    d.sort_by_key(|x| x.0);
    d
}

fn draw(b: &PodBook) -> Vec<Instance> {
    let mut out = Vec::new();
    evaluate_pods(b, &view(), DIMS, false, &mut out);
    out
}

/// The requirement's count rules on hand-worked numbers (cap 8, all dots within 40 voxels):
/// near, one a head up to the cap; at twice, four and eight times the full distance, half, a
/// quarter and an eighth of the cap; very far, still one; no heads, none. Then over a grid:
/// never more than the heads or the cap, never fewer than one, never more with distance,
/// within one of the share `full / distance` the requirement names, and one head lost never
/// takes more than one dot.
#[test]
fn a_pods_dots_follow_its_heads_up_to_the_cap_and_thin_with_distance_to_one() {
    let l = look(8, 10_000, 40.0);
    assert_eq!([dots_for(3, 10.0, &l), dots_for(8, 39.0, &l), dots_for(10, 40.0, &l), dots_for(500, 0.0, &l)], [3, 8, 8, 8]);
    assert_eq!([dots_for(8, 80.0, &l), dots_for(8, 160.0, &l), dots_for(8, 320.0, &l), dots_for(8, 1.0e5, &l)], [4, 2, 1, 1]);
    assert_eq!([dots_for(0, 0.0, &l), dots_for(0, 1.0e4, &l)], [0, 0]);
    for count in [1u32, 2, 3, 5, 7, 8, 9, 50, 1000] {
        let base = count.min(8);
        let mut last = u32::MAX;
        for i in 0..600 {
            let d = i as f32 * 3.7;
            let n = dots_for(count, d, &l);
            assert!(n >= 1 && n <= base && n <= last, "{count} heads at {d}: {n} (before {last})");
            if d <= 40.0 {
                assert_eq!(n, base, "{count} heads at {d}: all within the full distance");
            } else {
                let share = base as f32 * 40.0 / d;
                assert!((n as f32 - share.max(1.0)).abs() <= 1.0 + 1e-4, "{count} heads at {d}: {n}, the share asks {share}");
            }
            let fewer = dots_for(count - 1, d, &l);
            assert!(n - fewer <= 1, "{count} heads at {d}: one head lost took {} dots", n - fewer);
            last = n;
        }
    }
}

/// The same through the drawing: one pod along the view, nearer then farther, draws no more
/// dots farther out, at least one, at most the cap.
#[test]
fn a_pod_drawn_farther_from_the_eye_draws_no_more_dots_and_at_least_one() {
    let v = view();
    let l = look(16, 10_000, 20.0);
    let mut last = u32::MAX;
    for d in [10.0f32, 30.0, 60.0, 120.0] {
        let at = std::array::from_fn(|k| v.eye[k] + v.forward[k] * d);
        let n = dots_of(&draw(&book(l, &[flying(3, at, 40)])), 3).len() as u32;
        assert!(n >= 1 && n <= 16 && n <= last, "at {d} voxels: {n} dots (before {last})");
        last = n;
    }
    assert!(last < 16, "a pod 120 voxels out, six times the full distance, still drew its cap");
}

/// Heads caught one at a time from two over the cap down to one: over the cap no dot goes;
/// at or under it each lost head takes exactly one dot; the dots left are the ones there were,
/// in the same places. No heads: no dots.
#[test]
fn each_head_lost_takes_one_dot_and_the_rest_stay_put() {
    let l = look(12, 10_000, 1.0e6);
    let at = [128.0, 10.0, 128.0];
    let mut before = dots_of(&draw(&book(l, &[flying(21, at, 14)])), 21);
    assert_eq!(before.len(), 12, "fourteen heads draw the cap");
    for count in (0..14u32).rev() {
        let now = dots_of(&draw(&book(l, &[flying(21, at, count)])), 21);
        assert_eq!(now.len() as u32, count.min(12), "{count} heads");
        for d in &now {
            assert!(before.contains(d), "{count} heads: dot {d:?} was not drawn before the catch");
        }
        before = now;
    }
}

/// Two pods merging into one, then one splitting in two (ids as the sim gives them: the
/// merged pod keeps its id, a split-off pod takes a new one): every pod draws one dot a head,
/// a pod gone draws none, and the merged pod's dots sit round its own place, not the
/// vanished one's.
#[test]
fn after_a_merge_or_a_split_each_pod_draws_its_own_count() {
    let l = look(30, 10_000, 1.0e6);
    let (a, b, c) = ([126.0, 10.0, 128.0], [131.0, 10.0, 129.0], [129.0, 11.0, 125.0]);
    let count = |out: &[Instance], id| dots_of(out, id).len();
    let near = |out: &[Instance], id, at: [f32; 3]| {
        dots_of(out, id).iter().all(|(_, p)| (0..3).map(|k| (p[k] - at[k]).powi(2)).sum::<f32>().sqrt() <= 1.5 + 1e-3)
    };
    let two = draw(&book(l, &[flying(4, a, 5), flying(9, b, 4)]));
    assert_eq!((count(&two, 4), count(&two, 9), two.len()), (5, 4, 9));
    let merged = draw(&book(l, &[flying(4, a, 9)]));
    assert_eq!((count(&merged, 4), count(&merged, 9), merged.len()), (9, 0, 9), "merged");
    assert!(near(&merged, 4, a), "the merged pod's dots are round its own place");
    let split = draw(&book(l, &[flying(4, a, 5), flying(12, c, 4)]));
    assert_eq!((count(&split, 4), count(&split, 12), split.len()), (5, 4, 9), "split");
    assert!(near(&split, 12, c), "the split-off pod's dots are round its own place");
}

/// The swarms draw after the particles into the same list (the particle pass's own order):
/// with 64 particle instances already there, the swarms' budget of 25 is spent in full on
/// the swarms (not shrunk by the particles there), and every particle instance is still
/// there, unchanged and in its place; with a budget over what the pods ask, every dot asked
/// is drawn. Nothing of the swarms' takes a particle's slot or id.
#[test]
fn the_swarms_budget_never_takes_or_changes_a_particles_slot() {
    let particles: Vec<Instance> = (0..64u32)
        .map(|k| Instance {
            id: EmitterId(u64::from(k % 4)),
            slot: k,
            lap: 0,
            lap_z: 0,
            depth: 10.0 + k as f32,
            p: Particle { pos: [120.0 + k as f32 * 0.1, 9.0, 126.0], radius: 0.1, rgb: [1.0, 0.5, 0.0], alpha: 0.5, bloom: [0.0; 3] },
            reach_vox: 0.0,
            shape: DotShape::Disc,
        })
        .collect();
    let pods = [flying(1, [126.0, 10.0, 128.0], 20), flying(2, [130.0, 10.0, 128.0], 20), flying(3, [128.0, 11.0, 131.0], 20)];
    for (budget, want) in [(25u32, 25usize), (1000, 60)] {
        let mut out = particles.clone();
        let counts = evaluate_pods(&book(look(20, budget, 1.0e6), &pods), &view(), DIMS, false, &mut out);
        assert_eq!(out.len(), 64 + want, "budget {budget}: {counts:?}");
        assert_eq!(&out[..64], &particles[..], "budget {budget}: a particle instance changed");
        assert_eq!(counts.submitted as usize, want, "budget {budget}");
        assert_eq!(counts.capped as usize, 60 - want, "budget {budget}");
        for i in &out[64..] {
            assert!(i.id.0 >= 1 << 63, "budget {budget}: a dot carries a particle emitter's id {:?}", i.id);
        }
    }
}
