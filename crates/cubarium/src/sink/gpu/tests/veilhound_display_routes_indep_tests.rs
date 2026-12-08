//! **TESTS-DISPLAY: every route of a meeting's display out of the simulation agrees**
//! (VEILHOUND-DISPLAY, the independent pass; requirement 2).
//!
//! A real Veilhound meeting (two hounds 2 m apart, facing, on their own heuristic, stepped by the
//! sim until both stand at their display) is read through each route the presenter has: the
//! layer's own view ([`Fauna::view`]); the pose hand-off (the worker's captured roster
//! ([`Input::capture`] → [`Producer::build_input`]) and the first sample ([`Producer::initial`]),
//! each read as its fine animals' `displaying`); and the render snapshot, filled each way it is
//! filled (`fill`, `fill_scene` without the shared render inputs, `fill_live_scene` with them),
//! read through its scene views and the pack's [`Mirror`] views. Each must list exactly the
//! view's displaying ids. Then the meeting moves on (a fight: no one displays), the same snapshot
//! buffers and copiers are filled again and a new capture is made: each must list none (no id
//! kept from the fill before).
//!
//! Knobs set here (no shipped default asserted): the Veilhound awake always, meetings from 3 m,
//! a 3 s display, each hound weighing 1 for itself and the other, yielding under 0.8 (neither
//! does: both hold, display, then fight).
use super::*;
use crate::sink::gpu::voxel::feed::FieldFeed;
use crate::sink::gpu::voxel::snapshot::{Mirror, PackSnapshot, SnapshotCopier, PORE_SWEEP};
use cubarium_voxel::{Command, Config as WorldConfig, Material, World};
use cubarium_voxel_fauna::{Activity, Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig};

const VH: Founder = Founder::Chorister;

struct Scene {
    world: World,
    flora: Flora,
    fauna: Fauna,
    ids: [u64; 2],
}

/// A soil plain 12 m by 2 m (0.125 m voxels); two hounds at x 5 m and 7 m on the mid line,
/// facing each other.
fn scene() -> Scene {
    let c = WorldConfig { width: 96, height: 24, depth: 16, voxel_m: 0.125, ..WorldConfig::default() };
    let mut world = World::empty(c);
    for x in 0..96 {
        for z in 0..16 {
            for y in 0..=2 {
                world.apply(Command::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    let mut cfg = FaunaConfig::default();
    cfg.founders[VH.index()].active = Activity::Always;
    let t = &mut cfg.founders[VH.index()].pack.as_mut().expect("the Veilhound has a pack table").tactics;
    t.meet_m = 3.0;
    t.display_s = 3.0;
    t.yield_ratio = 0.8;
    t.resolve_den = 0.0;
    t.resolve_young = 0.0;
    t.resolve_ally = 1.0;
    t.resolve_old = 0.0;
    let mut fauna = Fauna::new(cfg);
    fauna.set_births_enabled(false);
    let mut ids = [0; 2];
    for (k, (x, heading)) in [(40i64, std::f64::consts::FRAC_PI_2), (56, -std::f64::consts::FRAC_PI_2)].into_iter().enumerate() {
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: 8, founder: VH, stores: StartingStores::FULL, heading_rad: heading }), "fixture: Veilhound {k}");
        let id = fauna.view().ledger.births - 1;
        let teachers = fauna.config().teachers;
        assert!(fauna.set_controller(id, cubarium_voxel_fauna::heuristic(VH, teachers)), "fixture: hound {id}'s heuristic");
        fauna.body_mut(id).temperament = Temperament::NEUTRAL;
        ids[k] = id;
    }
    Scene { world, flora: Flora::new(FloraConfig::default()), fauna, ids }
}

fn feed() -> FieldFeed {
    FieldFeed::new(Arc::new(rayon::ThreadPoolBuilder::new().num_threads(2).build().unwrap()))
}

fn listed(view: FaunaView<'_>) -> Vec<u64> {
    let mut out = Vec::new();
    view.displaying_ids(&mut out);
    out
}

fn fine_listed(sample: &Sample) -> Vec<u64> {
    let mut out: Vec<u64> = sample.fine.iter().filter(|f| f.displaying).map(|f| f.id).collect();
    out.sort_unstable();
    out
}

/// What each route lists now, by route name. The copiers and snapshots are the caller's, kept
/// across calls (as the app keeps them).
fn routes(s: &Scene, producer: &mut Producer, copiers: &mut [SnapshotCopier; 3], snaps: &mut [PackSnapshot; 3], feeds: &mut [FieldFeed; 2]) -> Vec<(&'static str, Vec<u64>)> {
    let tick = s.fauna.view().tick;
    let mut out = Vec::new();
    let mut previous = FxHashSet::default();
    let input = Input::capture(7, tick, s.fauna.view(), false, &mut previous);
    out.push(("pose hand-off capture", fine_listed(&producer.build_input(1, input))));
    out.push(("pose hand-off initial", fine_listed(&producer.initial(tick, s.fauna.view()))));
    let [c0, c1, c2] = copiers;
    let [s0, s1, s2] = snaps;
    let [f1, f2] = feeds;
    c0.fill(&s.world.view(), s.flora.view(), s.fauna.view(), s0);
    c1.fill_scene(&s.world.view(), s.flora.view(), s.fauna.view(), f1, s1);
    c2.fill_live_scene(&s.world.view(), &s.flora, &s.fauna, f2, s2);
    let mirror = Mirror::default();
    for (name, snap) in [("snapshot fill", &*s0), ("snapshot fill_scene", &*s1), ("snapshot fill_live_scene", &*s2)] {
        out.push((name, listed(snap.scene_views().2)));
        out.push((name, listed(mirror.views(snap).2)));
        // Every id it lists is a body its own roster carries.
        let v = snap.scene_views().2;
        assert!(listed(v).iter().all(|&id| v.animal(id).is_some()), "{name}: every listed id is in the snapshot's roster");
    }
    out
}

/// **Every route lists the view's displaying ids, at the display and after it.**
#[test]
fn every_route_out_of_the_simulation_lists_the_same_displaying_hounds_and_none_once_it_moves_on() {
    let mut s = scene();
    let c = s.world.view().config.clone();
    let lib = ModelLibrary::load(&crate::manifest_dir().join("../../assets/voxel-models"), c.voxel_m).unwrap();
    let mut producer = Producer::new(&VoxelConfig::default(), &c, Some(Arc::new(lib)));
    let mut copiers = [SnapshotCopier::new(PORE_SWEEP), SnapshotCopier::new(PORE_SWEEP), SnapshotCopier::new(PORE_SWEEP)];
    let mut snaps = [PackSnapshot::default(), PackSnapshot::default(), PackSnapshot::default()];
    let mut feeds = [feed(), feed()];
    let mut want = s.ids.to_vec();
    want.sort_unstable();
    let mut k = 0;
    while listed(s.fauna.view()) != want {
        assert!(k < 200, "fixture: both hounds at their display within 10 s (now {:?})", listed(s.fauna.view()));
        s.fauna.step_with(&s.world, &mut s.flora, 1);
        k += 1;
    }
    let pose_all: Vec<u64> = {
        let mut previous = FxHashSet::default();
        let input = Input::capture(1, 0, s.fauna.view(), false, &mut previous);
        let mut ids: Vec<u64> = producer.build_input(1, input).fine.iter().map(|f| f.id).collect();
        ids.sort_unstable();
        ids
    };
    assert_eq!(pose_all, want, "fixture: both hounds are fine animals (else the pose route is vacuous)");
    for (name, got) in routes(&s, &mut producer, &mut copiers, &mut snaps, &mut feeds) {
        assert_eq!(got, want, "{name}: at the display, the view's ids");
    }
    // On to the fight: the view lists none.
    let mut k = 0;
    while !listed(s.fauna.view()).is_empty() {
        assert!(k < 400, "fixture: the display ends within 20 s");
        s.fauna.step_with(&s.world, &mut s.flora, 1);
        k += 1;
    }
    for (name, got) in routes(&s, &mut producer, &mut copiers, &mut snaps, &mut feeds) {
        assert!(got.is_empty(), "{name}: after the display, none (nothing kept from the fill before: {got:?})");
    }
}
