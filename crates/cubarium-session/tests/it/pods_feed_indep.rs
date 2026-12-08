//! RS-DRAW-TESTS (independent pass): the world frame's pod list (RS-DRAW "Deliver" 1) is the
//! sim's pod field as it is: for a hand-built fauna with a flying pod, a settled pod and a pod
//! removed, one entry per pod in id order with its id, position and previous position (metres,
//! three each), headcount and flying flag; after a pod loses heads, moves and lands, the next
//! frame says so; no pods, an empty list.
use cubarium_session::feed::{Frame, Pods};
use cubarium_voxel::{Command, Config, Material, World};
use cubarium_voxel_fauna::larva::LarvaHost;
use cubarium_voxel_fauna::pods::{AgeBin, PodState, RimlingPod};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};

fn world() -> World {
    let mut w = World::empty(Config { width: 16, height: 8, depth: 8, voxel_m: 0.25, seed: 5, ..Config::default() });
    for x in 0..16 {
        for z in 0..8 {
            w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
        }
    }
    w
}

fn pod(count: u32, pos: [f64; 3], prev: [f64; 3], state: PodState) -> RimlingPod {
    RimlingPod {
        id: 0,
        pos,
        prev_pos: prev,
        state,
        count,
        body: 1e-4 * f64::from(count),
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

#[test]
fn the_frames_pods_are_the_sims_pods_now() {
    let w = world();
    let flora = Flora::new(FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert_eq!(Frame::of(&w, &flora, &fauna).pods, Pods::default(), "no pods: an empty list");
    let flying = PodState::Flying { goal: None };
    let settled = PodState::Settled { host: LarvaHost::Stand(4) };
    let a = fauna.pods_mut().add(pod(12, [1.5, 0.75, 0.5], [1.25, 0.5, 0.75], flying)).expect("a pod");
    let gone = fauna.pods_mut().add(pod(2, [3.0, 0.5, 1.0], [3.0, 0.5, 1.0], flying)).expect("a pod");
    let b = fauna.pods_mut().add(pod(40, [2.25, 1.5, 1.75], [2.25, 1.5, 1.75], settled)).expect("a pod");
    fauna.pods_mut().remove(gone);

    let p = Frame::of(&w, &flora, &fauna).pods;
    assert_eq!(p.ids, [a as i64, b as i64]);
    assert_eq!(p.pos, [1.5, 0.75, 0.5, 2.25, 1.5, 1.75]);
    assert_eq!(p.prev_pos, [1.25, 0.5, 0.75, 2.25, 1.5, 1.75]);
    assert_eq!(p.count, [12, 40]);
    assert_eq!(p.flying, [1, 0]);

    // A head caught and a step flown, then the flyer lands and the settled one takes off.
    {
        let q = fauna.pods_mut().get_mut(a).expect("a");
        q.count = 11;
        q.prev_pos = q.pos;
        q.pos = [1.75, 1.0, 0.5];
        q.state = settled;
    }
    fauna.pods_mut().get_mut(b).expect("b").state = flying;
    let p = Frame::of(&w, &flora, &fauna).pods;
    assert_eq!(p.ids, [a as i64, b as i64]);
    assert_eq!(p.pos, [1.75, 1.0, 0.5, 2.25, 1.5, 1.75]);
    assert_eq!(p.prev_pos, [1.5, 0.75, 0.5, 2.25, 1.5, 1.75]);
    assert_eq!(p.count, [11, 40]);
    assert_eq!(p.flying, [0, 1]);
}
