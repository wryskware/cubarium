//! RS-SEAMS: the two inert lineages, the saved rimling stocks, the per-lineage claims and the
//! pod-catch wiring. Expectations come from the brief's rules on small fixtures built here.

use crate::nesting::{ClaimMap, ClaimMaps, Patch};
use crate::pods::{AgeBin, PodCatch, PodState, RimlingPod};
use crate::rimling_eggs::EggCohort;
use crate::{Command, Fauna, FaunaConfig, Founder, Pose, StartingStores};
use cubarium_voxel::weather::{DayClock, DayMode};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, Topology, World};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};

/// A 32 × 32 soil plain at 0.25 m (8 m a side), a torus, the day clock off.
fn plain() -> World {
    let mut world = World::empty(VoxelConfig {
        width: 32,
        height: 12,
        depth: 32,
        voxel_m: 0.25,
        topology: Topology::Torus,
        seed: 5,
        day: DayClock { mode: DayMode::Off, ..DayClock::default() },
        ..VoxelConfig::default()
    });
    for z in 0..32 {
        for x in 0..32 {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x, y, z, material: Material::Soil });
            }
        }
    }
    world
}

fn aloft(fauna: &mut Fauna, world: &World, founder: Founder, x: f64) -> bool {
    let pose = Pose { x, z: 4.0, heading_rad: 0.0, y_m: 1.5 };
    fauna.apply(world, Command::IntroduceAloft { pose, founder, stores: StartingStores::FULL })
}

/// A flying pod of `count` heads at `(x, z)`, 0.3 mg-scale stores per head.
fn pod(count: u32, x: f64, z: f64) -> RimlingPod {
    let n = f64::from(count);
    RimlingPod {
        id: 0,
        pos: [x, 1.0, z],
        prev_pos: [x, 1.0, z],
        state: PodState::Flying { goal: None },
        count,
        body: n * 3e-4,
        reserve: n * 1e-4,
        mineral: n * 1e-5,
        energy: n * 8e-4,
        ages: vec![AgeBin { count, born_s: 0.0 }],
        unfed_s: 0.0,
        lay_s: 0.0,
        dose: 0.0,
        trip: Default::default(),
    }
}

/// **On the roster, never a body by the generic rule**: both lineages are on the default arrival
/// roster (RS-ARRIVAL: new worlds get them by capacity; the skewgaze as one pair, both birds or
/// neither), neither is on a hunter's prey list; the rimling is a counted lineage and the generic
/// placement refuses it (no body is made, the id allocator does not move), while the skewgaze is
/// an ordinary flyer that can be placed and never breeds by the animal rule. The skewgaze's
/// shipped adult is 24 g dry and the rimling's 0.3 g (the note).
#[test]
fn the_two_lineages_are_inert_and_the_rimling_never_has_a_body() {
    let c = FaunaConfig::default();
    assert!(c.founder(Founder::Rimling).founding_count > 0, "the rimling is on the default roster");
    assert_eq!(c.founder(Founder::Skewgaze).founding_count, 2, "the skewgaze arrives as one pair");
    for f in [Founder::Rimling, Founder::Skewgaze] {
        let p = c.founder(f);
        assert!(!p.core.reproduction.breeds, "{f:?} does not breed by the animal rule");
        for h in Founder::ALL {
            assert!(!c.founder(h).active_hunter().is_some_and(|t| t.hunts(f)), "{h:?} hunts {f:?}");
        }
    }
    assert!(c.founder(Founder::Rimling).counted() && !c.founder(Founder::Skewgaze).counted());
    assert!(c.founder(Founder::Skewgaze).nest.is_none(), "the nest table is the next package's");
    assert!((c.founder(Founder::Skewgaze).core.body_max - 0.024).abs() < 1e-12, "24 g dry");
    assert!((c.founder(Founder::Rimling).core.body_max - 0.0003).abs() < 1e-15, "0.3 g dry");
    assert_eq!(c.founder(Founder::Skewgaze).active, crate::Activity::Diurnal);
    assert!(c.founder(Founder::Skewgaze).flight.is_some(), "a flyer");

    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let births = fauna.view().ledger.births;
    assert!(!aloft(&mut fauna, &world, Founder::Rimling, 4.0), "no rimling body is placed");
    assert_eq!(fauna.view().ledger.births, births, "and no id is spent on one");
    assert!(aloft(&mut fauna, &world, Founder::Skewgaze, 4.0), "a skewgaze is placed");
    assert_eq!(fauna.animals().iter().filter(|a| a.founder == Some(Founder::Skewgaze)).count(), 1);
}

/// **Per-lineage claims**: a bellwing patch and a skewgaze ground on the same spot are two maps;
/// each lineage's map holds its own disc only, so a bellwing at the spot meets no claim of the
/// skewgaze's (and the other way round), and setting one lineage's map leaves the other's.
#[test]
fn one_lineages_claims_never_block_anothers() {
    let world = plain();
    let view = world.view();
    let mut cfg = FaunaConfig::default();
    let bw_nest = cfg.founder(Founder::Bellwing).nest.expect("the bellwing nests");
    cfg.founders[Founder::Skewgaze.index()].nest = Some(bw_nest);
    let mut fauna = Fauna::new(cfg.clone());
    assert!(aloft(&mut fauna, &world, Founder::Bellwing, 4.0));
    assert!(aloft(&mut fauna, &world, Founder::Skewgaze, 4.0));
    let mut bodies: Vec<crate::Animal> = fauna.animals().to_vec();
    for a in &mut bodies {
        a.nesting.patch = Some(Patch { x_m: 4.0, z_m: 4.0, r_m: 1.5, low_s: 0.0, male: None, nest_at: None });
    }
    let (bw, sg) = (bodies[0], bodies[1]);
    assert_eq!((bw.founder, sg.founder), (Some(Founder::Bellwing), Some(Founder::Skewgaze)));
    let maps = crate::nesting::claim_maps(&view, &cfg, bodies.iter(), 7);
    let owner = |f: Founder| maps.of(f).at(4.2, 4.1).map(|d| d.owner);
    assert_eq!(owner(Founder::Bellwing), Some(bw.id), "the bellwing's map holds its patch");
    assert_eq!(owner(Founder::Skewgaze), Some(sg.id), "the skewgaze's map holds its ground");
    assert_eq!(maps.of(Founder::Bellwing).discs().len(), 1, "and nothing of the other lineage");
    assert_eq!(maps.of(Founder::Skewgaze).discs().len(), 1);
    // A second bellwing sipping there meets only its own lineage's claims: with the bellwing's
    // patch gone, the skewgaze's ground on the same spot lets it be.
    let only_sg = crate::nesting::claim_maps(&view, &cfg, [&sg], 7);
    let mut other = bw;
    other.id = sg.id + 1;
    other.nesting = Default::default();
    let ring = view.config.wrap_m();
    let nobody: [crate::Animal; 0] = [];
    let none = |id: u64| nobody.iter().find(|a| a.id == id);
    let verdict = crate::nesting::intrusion(&bw_nest, only_sg.of(Founder::Bellwing), &other, 4.2, 4.1, 7, ring, none);
    assert_eq!(verdict, crate::nesting::Intrusion::Free);
    assert!(only_sg.of(Founder::Skewgaze).at(4.2, 4.1).is_some(), "fixture: the skewgaze's ground covers the spot");
    // Setting one lineage's map leaves the other's.
    let mut kept = maps.clone();
    kept.set(Founder::Bellwing, ClaimMap::of(&view, Vec::new(), 8));
    assert_eq!(kept.of(Founder::Bellwing).discs().len(), 0);
    assert_eq!(kept.of(Founder::Skewgaze).discs(), maps.of(Founder::Skewgaze).discs());
    let empty = ClaimMaps::default();
    assert!(Founder::ALL.iter().all(|&f| empty.of(f).at(4.0, 4.0).is_none()));
}

/// **The rimling's stocks are saved**: a world holding egg cohorts on two soil faces, a rain
/// episode, a settled and a flying pod with a dose, and a skewgaze carrying a dose loads back
/// equal; the layer's totals count the eggs and the pods (the totals rise by exactly what was
/// put in); a save whose pod's ages do not sum to its heads, or one of schema 103, is refused.
#[test]
fn eggs_pods_and_doses_round_trip_and_count_in_the_totals() {
    let world = plain();
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(aloft(&mut fauna, &world, Founder::Skewgaze, 2.0));
    let id = fauna.animals()[0].id;
    fauna.body_mut(id).dose = 0.25;
    let before = (fauna.view().organic(), fauna.view().mineral(), fauna.view().energy());
    let eggs = EggCohort { count: 40, organic: 4e-4, mineral: 2e-5, energy: 9e-4, age_s: 30.0, viability: 0.9, rain_mark: 1, dose: 0.0 };
    fauna.eggs_mut().at_mut(Site { x: 3, y: 2, z: 5 }).push(eggs);
    fauna.eggs_mut().at_mut(Site { x: 9, y: 2, z: 1 }).extend([eggs, EggCohort { count: 7, age_s: 300.0, ..eggs }]);
    fauna.eggs_mut().note_rain(true);
    fauna.eggs_mut().note_rain(true);
    fauna.eggs_mut().note_rain(false);
    fauna.eggs_mut().note_rain(true);
    assert_eq!(fauna.eggs().rain_episodes, 2, "two rains began");
    let a = fauna.pods_mut().add(RimlingPod { dose: 0.01, ..pod(12, 1.0, 1.0) }).expect("a");
    let b = fauna.pods_mut().add(pod(30, 5.0, 2.0)).expect("b");
    fauna.pods_mut().get_mut(b).expect("b").state = PodState::Settled { host: crate::larva::LarvaHost::Stand(4) };
    let added = (
        3.0 * eggs.organic + fauna.pods().organic(),
        3.0 * eggs.mineral + fauna.pods().mineral(),
        3.0 * eggs.energy + fauna.pods().energy(),
    );
    let after = (fauna.view().organic(), fauna.view().mineral(), fauna.view().energy());
    for (k, (x, y, z)) in [(after.0, before.0, added.0), (after.1, before.1, added.1), (after.2, before.2, added.2)].into_iter().enumerate() {
        assert!((x - (y + z)).abs() <= 1e-12 * x.abs().max(1e-12), "currency {k}: {x} != {y} + {z}");
    }
    let bytes = fauna.save();
    let back = Fauna::load(&bytes).expect("a world with rimling stocks loads");
    assert_eq!(back.eggs(), fauna.eggs());
    assert_eq!(back.pods(), fauna.pods());
    assert_eq!(back.pods().get(a).map(|p| p.dose), Some(0.01));
    assert_eq!(back.animals()[0].dose, 0.25);
    assert_eq!(back.view().organic(), fauna.view().organic());

    let mut bad = fauna.clone();
    bad.pods_mut().get_mut(a).expect("a").ages[0].count += 1;
    assert!(Fauna::load(&bad.save()).is_err(), "a pod whose ages do not sum to its heads is refused");
    // SAVE-103: 103 now reads (Wrysk 2026-12-08); the schema before the oldest read is refused.
    let older = cubarium_voxel::statecodec::retag(&bytes, crate::READS[0] - 1).expect("a named envelope");
    assert!(Fauna::load(&older).is_err(), "schema 102 is refused");
}

/// **A catch claim is resolved at the hunter's turn**: a skewgaze holding a claim on one head of
/// a pod of three, stepped one tick, has the pod one head lighter, its stomach heavier by that
/// head's share (one third of the pod's organic matter, mineral and energy), its dose up by the
/// head's dose, the layer's totals unchanged by the transfer, and the catch booked once; a claim
/// on a pod that is gone takes nothing, and no claim outlives the tick.
#[test]
fn a_catch_claim_moves_one_head_into_the_hunter() {
    let world = plain();
    let mut flora = Flora::new(FloraConfig { groundcover_field: false, ..FloraConfig::default() });
    let mut fauna = Fauna::new(FaunaConfig::default());
    assert!(aloft(&mut fauna, &world, Founder::Skewgaze, 2.0));
    let hunter = fauna.animals()[0].id;
    let p = fauna.pods_mut().add(RimlingPod { dose: 0.03, ..pod(3, 2.0, 4.0) }).expect("a pod");
    let whole = fauna.pods().get(p).cloned().expect("the pod");
    let larva = crate::Food::Larva.index();
    let gut0 = fauna.animals()[0].stomach.pools[larva];
    fauna.core_mut().pod_catches.push(PodCatch { hunter, pod: p, for_nest: false });
    fauna.core_mut().pod_catches.push(PodCatch { hunter, pod: p + 99, for_nest: false });
    fauna.step(&world, &mut flora);
    let left = fauna.pods().get(p).cloned().expect("two heads left");
    assert_eq!(left.count, 2);
    let a = fauna.animals().iter().find(|a| a.id == hunter).copied().expect("the hunter lives");
    let gut = a.stomach.pools[larva];
    let third = |x: f64| x / 3.0;
    let took = whole.organic() - left.organic();
    assert!((took - third(whole.organic())).abs() <= 1e-12 * whole.organic(), "one head's share left the pod");
    // Its gut digests through the tick (a time constant of minutes at the least), so what it
    // gained is the head less a small fraction.
    assert!((gut.organic - gut0.organic - took).abs() <= 0.02 * took, "the head went into its stomach: {} -> {}, took {took}", gut0.organic, gut.organic);
    assert!((a.dose - third(0.03)).abs() < 1e-15, "its dose rose by the head's: {}", a.dose);
    assert_eq!(fauna.view().ledger.rimling.caught, 1, "one catch booked; the stale claim took nothing");
    assert!((fauna.view().ledger.rimling.caught_organic - took).abs() <= 1e-15);
    assert!(fauna.core().pod_catches.is_empty(), "no claim outlives the tick");
}
