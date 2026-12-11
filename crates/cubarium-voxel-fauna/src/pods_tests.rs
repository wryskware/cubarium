//! RS-SEAMS: the pods' stored state. Expectations are hand arithmetic on the pods built here.

use super::*;
use cubarium_voxel::{Config, Topology};

/// A flying pod of `count` heads at `(x, z)` holding `per` of every store per head (structure
/// `per`, reserve `per / 2`, mineral `per / 10`, energy `2 per`, dose `per / 100`), its heads in
/// two age bins.
fn pod(count: u32, x: f64, z: f64, per: f64) -> RimlingPod {
    let n = f64::from(count);
    let old = count / 2;
    let ages = [AgeBin { count: old, born_s: 10.0 }, AgeBin { count: count - old, born_s: 20.0 }].into_iter().filter(|b| b.count > 0).collect();
    RimlingPod {
        id: 0,
        pos: [x, 1.0, z],
        prev_pos: [x, 1.0, z],
        state: PodState::Flying { goal: None },
        count,
        body: n * per,
        reserve: n * per / 2.0,
        mineral: n * per / 10.0,
        energy: n * per * 2.0,
        ages,
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: n * per / 100.0,
        trip: Default::default(),
    }
}

fn close(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-12 * a.abs().max(b.abs()).max(1e-300)
}

/// The stores of a pod (or what is left of none) plus a parcel: organic, mineral, energy, dose.
fn sum(p: Option<&RimlingPod>, c: &Parcel) -> [f64; 4] {
    let (o, m, e, d) = p.map_or((0.0, 0.0, 0.0, 0.0), |p| (p.organic(), p.mineral, p.energy, p.dose));
    [o + c.organic, m + c.mineral, e + c.energy, d + c.dose]
}

/// **One head**: a pod of one takes the whole pod, to the bit, and the pod is gone; a second
/// take of the same id takes nothing.
#[test]
fn the_last_head_takes_the_exact_remainder_and_deletes_the_pod() {
    let mut f = PodField::new();
    let id = f.add(pod(1, 3.0, 4.0, 0.0003)).expect("a pod of one");
    let before = f.get(id).cloned().expect("stored");
    let c = f.take_one(id).expect("one head");
    assert_eq!(c, Parcel { organic: before.body + before.reserve, mineral: before.mineral, energy: before.energy, dose: before.dose });
    assert!(f.get(id).is_none() && f.is_empty(), "the empty pod is deleted");
    assert_eq!(f.take_one(id), None, "a deleted pod gives nothing");
}

/// **Two heads**: the first take is half of every store, leaving one head with the other
/// half; the second takes that remainder and deletes the pod; the two parcels add to the pod.
#[test]
fn two_heads_split_every_store_in_half() {
    let mut f = PodField::new();
    let id = f.add(pod(2, 3.0, 4.0, 0.0003)).expect("a pod");
    let before = f.get(id).cloned().expect("stored");
    let a = f.take_one(id).expect("the first head");
    let left = f.get(id).cloned().expect("one head left");
    assert_eq!(left.count, 1);
    assert_eq!(left.ages.iter().map(|b| b.count).sum::<u32>(), 1, "its ages still sum to its heads");
    assert!(close(a.organic, 0.5 * before.organic()) && close(a.mineral, 0.5 * before.mineral));
    assert!(close(a.energy, 0.5 * before.energy) && close(a.dose, 0.5 * before.dose));
    let b = f.take_one(id).expect("the second head");
    assert!(f.is_empty());
    for (k, (x, y)) in [(a.organic, b.organic), (a.mineral, b.mineral), (a.energy, b.energy), (a.dose, b.dose)].into_iter().enumerate() {
        let whole = [before.organic(), before.mineral, before.energy, before.dose][k];
        assert!(close(x + y, whole), "currency {k}: {x} + {y} != {whole}");
    }
}

/// **Many heads**: each take of a pod of 997 leaves one head fewer, its ages summing to its
/// heads, and the pod plus the take equal to the pod before (every currency); every parcel is
/// one head's share (the pod's stores are even per head here, so each is `per`); after the last
/// the pod is gone and the parcels add up to the pod.
#[test]
fn many_heads_come_off_one_at_a_time_and_conserve_every_store() {
    let per = 0.0003;
    let n = 997u32;
    let mut f = PodField::new();
    let id = f.add(pod(n, 3.0, 4.0, per)).expect("a pod");
    let first = f.get(id).cloned().expect("stored");
    let mut total = [0.0f64; 4];
    for k in 0..n {
        let before = f.get(id).cloned().expect("the pod stands until its last head");
        let c = f.take_one(id).expect("a head");
        let after = f.get(id);
        assert_eq!(after.map_or(0, |p| p.count), before.count - 1, "take {k}");
        if let Some(p) = after {
            assert_eq!(p.ages.iter().map(|b| u64::from(b.count)).sum::<u64>(), u64::from(p.count), "take {k}: ages");
        }
        let was = [before.organic(), before.mineral, before.energy, before.dose];
        let now = sum(after, &c);
        for q in 0..4 {
            assert!((now[q] - was[q]).abs() <= 1e-12 * was[q], "take {k}, currency {q}: {} != {}", now[q], was[q]);
        }
        assert!((c.organic - 1.5 * per).abs() <= 1e-9 * per, "take {k}: one head's organic {}", c.organic);
        for (t, x) in total.iter_mut().zip([c.organic, c.mineral, c.energy, c.dose]) {
            *t += x;
        }
    }
    assert!(f.is_empty(), "the last head deleted the pod");
    let whole = [first.organic(), first.mineral, first.energy, first.dose];
    for q in 0..4 {
        assert!((total[q] - whole[q]).abs() <= 1e-9 * whole[q], "currency {q}: parcels {} vs pod {}", total[q], whole[q]);
    }
}

/// **An unknown id** takes nothing and changes nothing; ids are never reused.
#[test]
fn an_unknown_id_takes_nothing() {
    let mut f = PodField::new();
    let a = f.add(pod(3, 1.0, 1.0, 0.0003)).expect("a");
    let b = f.add(pod(5, 2.0, 1.0, 0.0003)).expect("b");
    assert_eq!((a, b), (0, 1));
    let before = f.clone();
    assert_eq!(f.take_one(7), None);
    assert_eq!(f, before, "nothing moved");
    while f.take_one(a).is_some() {}
    let c = f.add(pod(2, 3.0, 1.0, 0.0003)).expect("c");
    assert_eq!(c, 2, "a deleted pod's id is not reused");
    assert_eq!(f.add(pod(0, 3.0, 1.0, 0.0003)), None, "a pod of no heads is not stored");
}

/// **The grid across the seams**: on a 32 m torus the pods within 2 m of (0.5, 0.5) are the one
/// at (31.0, 0.5) (1.5 m back over the x seam), the one at (0.5, 31.5) (1 m over the z seam), the
/// one at (1.5, 1.5) (1.41 m) and the settled one at (0.6, 0.6) (0.14 m: a hunter takes settled
/// rimlings too, Wrysk 2026-12-10); not the one at (5.0, 0.5) (4.5 m). On a ring the z seam is a
/// wall: (0.5, 31.5) is 31 m off. The ids come back ascending. At a cell size under and over the
/// reach the answer is the same.
#[test]
fn the_pods_grid_finds_pods_across_the_seams() {
    for (topology, wanted) in [(Topology::Torus, vec![0, 1, 2, 4]), (Topology::Ring, vec![0, 2, 4])] {
        let c = Config { width: 256, depth: 256, height: 8, voxel_m: 0.125, topology, ..Config::default() };
        let mut f = PodField::new();
        f.add(pod(4, 31.0, 0.5, 0.0003));
        f.add(pod(4, 0.5, 31.5, 0.0003));
        f.add(pod(4, 1.5, 1.5, 0.0003));
        f.add(pod(4, 5.0, 0.5, 0.0003));
        let settled = f.add(pod(4, 0.6, 0.6, 0.0003)).expect("settled");
        f.get_mut(settled).expect("it").state = PodState::Settled { host: LarvaHost::Stand(9) };
        for bin_m in [0.5, 2.0, 7.0] {
            let bins = PodBins::build(&f, c.wrap_m(), bin_m, 3);
            assert_eq!(bins.len(), 5, "every pod is binned, the settled one too");
            let mut out = Vec::new();
            bins.around(0.5, 0.5, 2.0, &mut out);
            let ids: Vec<u64> = out.iter().map(|p| p.0).collect();
            assert_eq!(ids, wanted, "{topology:?}, cell {bin_m} m");
            assert_eq!(out.first().map(|p| p.1), Some([31.0, 1.0, 0.5]), "the position comes with the id");
        }
    }
    assert!(PodBins::default().is_empty(), "never built, it reads empty");
}
