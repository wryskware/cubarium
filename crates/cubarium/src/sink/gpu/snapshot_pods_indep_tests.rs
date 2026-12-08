//! RS-DRAW-TESTS (independent pass): the rimling's pods reach the snapshot's views the same way
//! in every fill path (the plain copy, the scene copy, the live scene with its shared inputs),
//! and a refill carries what changed in the sim since the last one: a pod that lost heads, a
//! flying pod that moved (its previous point with it), a pod that settled, a pod gone and a
//! pod new. A copy that kept its first list, or copied only when the number of pods changed,
//! would draw stale swarms.
use super::*;
use cubarium_voxel::{Command, World};
use cubarium_voxel_fauna::larva::LarvaHost;
use cubarium_voxel_fauna::pods::{AgeBin, PodField, PodState, RimlingPod};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::Flora;

fn world() -> World {
    let mut w = World::empty(Config { width: 24, height: 10, depth: 12, voxel_m: 0.125, ..Config::default() });
    for x in 0..24 {
        for z in 0..12 {
            w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
        }
    }
    w
}

fn pod(count: u32, pos: [f64; 3], flying: bool) -> RimlingPod {
    RimlingPod {
        id: 0,
        pos,
        prev_pos: pos,
        state: if flying { PodState::Flying { goal: None } } else { PodState::Settled { host: LarvaHost::Stand(7) } },
        count,
        body: 2e-4 * f64::from(count),
        reserve: 0.0,
        mineral: 0.0,
        energy: 0.0,
        ages: vec![AgeBin { count, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Default::default(),
    }
}

/// (id, pos, prev_pos, count, flying) of every pod, in order.
fn summary(f: &PodField) -> Vec<(u64, [f64; 3], [f64; 3], u32, bool)> {
    f.pods().iter().map(|p| (p.id, p.pos, p.prev_pos, p.count, p.flying())).collect()
}

#[test]
fn every_fill_path_carries_the_pods_as_the_sim_has_them_now() {
    let w = world();
    let flora = Flora::new(cubarium_voxel_flora::FloraConfig::default());
    for path in ["copy", "scene", "live scene"] {
        let mut fauna = Fauna::new(FaunaConfig::default());
        let a = fauna.pods_mut().add(pod(20, [1.0, 0.6, 0.5], true)).expect("a pod");
        let b = fauna.pods_mut().add(pod(8, [2.0, 0.4, 1.0], false)).expect("a pod");
        let c = fauna.pods_mut().add(pod(3, [0.5, 0.9, 1.2], true)).expect("a pod");
        let (mut copier, mut snap, mut feed) = (
            SnapshotCopier::new(1),
            PackSnapshot::default(),
            FieldFeed::new(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(1).build().unwrap())),
        );
        let mut fill = |fauna: &Fauna, snap: &mut PackSnapshot| {
            match path {
                "copy" => copier.fill(&w.view(), flora.view(), fauna.view(), snap),
                "scene" => copier.fill_scene(&w.view(), flora.view(), fauna.view(), &mut feed, snap),
                _ => copier.fill_live_scene(&w.view(), &flora, fauna, &mut feed, snap),
            }
            let pods = summary(snap.scene_views().2.pods);
            snap.take_feed();
            pods
        };
        let first = fill(&fauna, &mut snap);
        assert_eq!(first, summary(fauna.pods()), "{path}: the first fill");
        assert_eq!(first.iter().map(|p| p.0).collect::<Vec<_>>(), [a, b, c], "{path}: in id order");
        // The same number of pods, every one changed: a lost head, a step flown, a landing.
        {
            let p = fauna.pods_mut().get_mut(a).expect("a");
            p.count = 19;
            p.prev_pos = p.pos;
            p.pos = [1.25, 0.7, 0.5];
        }
        fauna.pods_mut().get_mut(b).expect("b").count = 7;
        fauna.pods_mut().get_mut(c).expect("c").state = PodState::Settled { host: LarvaHost::Stand(7) };
        let second = fill(&fauna, &mut snap);
        assert_eq!(second, summary(fauna.pods()), "{path}: a refill after the pods changed");
        assert_eq!((second[0].1, second[0].2, second[0].3), ([1.25, 0.7, 0.5], [1.0, 0.6, 0.5], 19), "{path}: the moved pod");
        assert!(!second[2].4, "{path}: the landed pod is settled");
        // One gone, one new (a merge's loser and a split's new pod).
        fauna.pods_mut().remove(b);
        let d = fauna.pods_mut().add(pod(5, [2.5, 0.5, 0.25], true)).expect("a pod");
        let third = fill(&fauna, &mut snap);
        assert_eq!(third, summary(fauna.pods()), "{path}: a refill after a pod went and one came");
        assert_eq!(third.iter().map(|p| p.0).collect::<Vec<_>>(), [a, c, d], "{path}");
    }
}
