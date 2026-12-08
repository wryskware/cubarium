//! RS-DRAW: the rimling's pods survive every snapshot fill (the plain copy, the scene copy over
//! views, the live scene's shared inputs) as the live field, a removed pod included, and the
//! presenter observing the snapshot's views hands the renderer one pod each.
use super::*;
use cubarium_voxel::{Command, World};
use cubarium_voxel_fauna::pods::{AgeBin, PodState, RimlingPod};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::Flora;

fn world() -> World {
    let mut w = World::empty(Config { width: 32, height: 12, depth: 16, voxel_m: 0.125, ..Config::default() });
    for x in 0..32 {
        for z in 0..16 {
            w.apply(Command::SetMaterial { x, y: 0, z, material: Material::Soil });
        }
    }
    w
}

fn pod(count: u32, at: [f64; 3], flying: bool) -> RimlingPod {
    RimlingPod {
        id: 0,
        pos: at,
        prev_pos: [at[0] - 0.25, at[1], at[2]],
        state: if flying { PodState::Flying { goal: None } } else { PodState::Settled { host: cubarium_voxel_fauna::larva::LarvaHost::Stand(1) } },
        count,
        body: 0.001 * f64::from(count),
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

fn feed() -> FieldFeed {
    FieldFeed::new(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap()))
}

#[test]
fn pods_survive_every_snapshot_fill_and_reach_the_presenter() {
    let w = world();
    let flora = Flora::new(cubarium_voxel_flora::FloraConfig::default());
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut a = fauna.pods_mut().add(pod(12, [1.0, 0.8, 1.0], true)).expect("a pod");
    let b = fauna.pods_mut().add(pod(40, [2.5, 1.2, 1.5], false)).expect("a pod");
    assert_eq!(fauna.pods().pods().len(), 2, "fixture");
    let (mut copier, mut snap, mut f) = (SnapshotCopier::new(1), PackSnapshot::default(), feed());
    for path in ["copy", "scene", "live scene"] {
        for round in 0..2 {
            if round == 1 {
                // A pod gone since the last fill (caught out or merged) is gone from the copy.
                fauna.pods_mut().remove(a);
            } else if fauna.pods().get(a).is_none() {
                a = fauna.pods_mut().add(pod(12, [1.0, 0.8, 1.0], true)).expect("a pod");
            }
            match path {
                "copy" => copier.fill(&w.view(), flora.view(), fauna.view(), &mut snap),
                "scene" => copier.fill_scene(&w.view(), flora.view(), fauna.view(), &mut f, &mut snap),
                _ => copier.fill_live_scene(&w.view(), &flora, &fauna, &mut f, &mut snap),
            }
            let (sv, sf, sa) = snap.scene_views();
            assert_eq!(sa.pods, fauna.pods(), "{path}, round {round}: the snapshot's pods");
            let mut fx = crate::voxel::effects::Effects::default();
            fx.observe(&sv, sf, sa, Some(1));
            let mut out = Vec::new();
            fx.pods_world(sv.tick as f64 / f64::from(cubarium_voxel::TICK_HZ), &mut out);
            let ids: Vec<u64> = out.iter().map(|p| p.id).collect();
            let want: Vec<u64> = fauna.pods().pods().iter().map(|p| p.id).collect();
            assert_eq!(ids, want, "{path}, round {round}: the presenter's pods");
            assert!(ids.contains(&b));
            snap.take_feed();
        }
    }
}
