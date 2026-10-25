//! ASTRA-FIX-2: Astra's Phase C review D1 (a departed colonist's claims) and D2 (a lifted
//! colonist's components), `design/7_Research/astra-fauna-ecs-phase-c-review-2026-10-20.md`.
//!
//! Oracles are the stated rules, not today's output:
//! - a claim is a live reservation: when its claimant leaves the animal layer (aging death in
//!   a tick, a removal between ticks) or its animal target does, it is released; the other
//!   claims stay; the layer then clones, and its save loads with the colony layer;
//! - a lifted colonist comes back (restore, set-down, a restore of a copy into a clone that is
//!   saved and loaded) as the same colonist with the same components, at its id; its own claims
//!   were released when it left.
//!
//! Tiny flat worlds, explicit values.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{colonist, BioFood, ColonyState, Needs, Stock, Target};
use cubarium_voxel_fauna::ecs::IdIndex;
use cubarium_voxel_fauna::{Command as FaunaCommand, Fauna, FaunaConfig, Founder, Spot, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::collections::BTreeMap;

fn flat_world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 6,
        depth: d,
        voxel_m: 0.25,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Four founder bodies on a plain in a one-thread chained sim; `edit` may hand-edit the
/// layer's document first.
fn sim_with(edit: impl FnOnce(&mut serde_json::Value, &[u64])) -> (Sim, Vec<u64>) {
    let world = flat_world(24, 8);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Blind, Founder::Browser].into_iter().enumerate() {
        let x = 3 + 5 * k as i64;
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: 4, founder, stores: StartingStores::FULL, heading_rad: 0.0 }));
        ids.push(fauna.view().animals.iter().map(|a| a.id).max().unwrap());
    }
    let mut doc = serde_json::to_value(&fauna).expect("the layer as a document");
    edit(&mut doc, &ids);
    let mut fauna: Fauna = serde_json::from_value(doc).expect("the edited document reads");
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    let sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    (sim, ids)
}

fn mortal(doc: &mut serde_json::Value, id: u64) {
    let body = doc["animals"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == id).expect("the body");
    body["lifespan_ticks"] = 4.into();
    body["age_ticks"] = 0.into();
}

/// Colonist `id` with non-default carry and needs.
fn load_up(sim: &mut Sim, id: u64) {
    sim.make_colonist(id).unwrap();
    let fauna = sim.fauna_mut();
    let e = fauna.ecs().resource::<IdIndex>().get(id).unwrap();
    let world = fauna.ecs_mut();
    world.get_mut::<Needs>(e).unwrap().rest = 0.25;
    let wood = Stock::bio(BioFood::Wood, cubarium_voxel_flora::Taken { organic: 1.5, mineral: 0.0, energy: 0.0 });
    cubarium_voxel_colony::give_carry(fauna, id, wood).unwrap();
    // Keep this lifecycle/save fixture in a body-driven phase: an idle carrier now
    // starts a delivery (or sets its load down), which is tested in colony_gather.
    use cubarium_voxel_colony::{Job, JobKind, Phase};
    cubarium_voxel_colony::set_job(fauna, id, Job { kind: JobKind::Haul, phase: Phase::Drinking, ..Job::default() }).unwrap();
}

fn claims(f: &Fauna) -> BTreeMap<Target, u64> {
    f.ecs().resource::<ColonyState>().claims.0.clone()
}

fn set_claims(sim: &mut Sim, c: &[(Target, u64)]) {
    sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>().claims.0 = c.iter().copied().collect();
}

/// The layer clones (no panic), and its save loads with the colony layer to the same claims.
fn round_trips(f: &Fauna, how: &str) {
    let copy = f.clone();
    assert_eq!(claims(&copy), claims(f), "{how}: the clone's claims");
    let mut back = Fauna::load(&f.save()).unwrap_or_else(|e| panic!("{how}: the save does not load: {e:#}"));
    cubarium_voxel_colony::install(&mut back).unwrap_or_else(|e| panic!("{how}: the colony layer refuses the save: {e:#}"));
    assert_eq!(claims(&back), claims(f), "{how}: the loaded claims");
}

const A: Target = Target::Site([1, 1, 1]);
const B: Target = Target::Site([2, 1, 1]);

/// **D1: a colonist that dies of age in a tick releases its claims**; the survivor's stays,
/// the layer clones and its save loads. Without the fix the departed claimant's claim stayed,
/// the save was refused and `Clone` panicked.
#[test]
fn a_claimant_that_dies_releases_its_claims() {
    let (mut sim, ids) = sim_with(|doc, ids| mortal(doc, ids[0]));
    load_up(&mut sim, ids[0]);
    load_up(&mut sim, ids[1]);
    set_claims(&mut sim, &[(A, ids[0]), (B, ids[1])]);
    round_trips(sim.fauna(), "before");
    let mut died = false;
    for _ in 0..12 {
        sim.step();
        if sim.fauna().view().animal(ids[0]).is_none() {
            died = true;
            break;
        }
    }
    assert!(died, "fixture: the colonist died of age");
    assert_eq!(claims(sim.fauna()), BTreeMap::from([(B, ids[1])]));
    round_trips(sim.fauna(), "after the death");
}

/// **D1: a colonist removed between ticks releases its claims** at once, before any tick.
#[test]
fn a_claimant_removed_between_ticks_releases_its_claims() {
    let (mut sim, ids) = sim_with(|_, _| {});
    load_up(&mut sim, ids[0]);
    load_up(&mut sim, ids[1]);
    set_claims(&mut sim, &[(A, ids[0]), (B, ids[1])]);
    sim.fauna_mut().remove_body(ids[0]).unwrap();
    assert_eq!(claims(sim.fauna()), BTreeMap::from([(B, ids[1])]));
    round_trips(sim.fauna(), "after the removal");
    sim.step();
    assert_eq!(claims(sim.fauna()), BTreeMap::from([(B, ids[1])]), "the survivor's claim outlives the tick");
}

/// **D1: a claim on an animal that leaves is released** (a live reservation), whoever holds
/// it; the claimant's other claim stays.
#[test]
fn a_claim_on_a_departed_animal_is_released() {
    let (mut sim, ids) = sim_with(|doc, ids| mortal(doc, ids[3]));
    load_up(&mut sim, ids[1]);
    set_claims(&mut sim, &[(B, ids[1]), (Target::Animal(ids[2]), ids[1]), (Target::Animal(ids[3]), ids[1])]);
    sim.fauna_mut().remove_body(ids[2]).unwrap();
    assert_eq!(claims(sim.fauna()), BTreeMap::from([(B, ids[1]), (Target::Animal(ids[3]), ids[1])]), "removed between ticks");
    for _ in 0..12 {
        sim.step();
        if sim.fauna().view().animal(ids[3]).is_none() {
            break;
        }
    }
    assert!(sim.fauna().view().animal(ids[3]).is_none(), "fixture: the target died of age");
    assert_eq!(claims(sim.fauna()), BTreeMap::from([(B, ids[1])]), "died in a tick");
    round_trips(sim.fauna(), "after both");
}

/// **D2: a lifted colonist comes back a colonist** with its components, at its id, through a
/// restore, a set-down and a restore of a copy into a clone that is saved and loaded; its own
/// claims released when it left, the others' kept. Without the fix it came back an ordinary
/// animal.
#[test]
fn a_lifted_colonist_comes_back_a_colonist() {
    let (mut sim, ids) = sim_with(|_, _| {});
    let id = ids[1];
    load_up(&mut sim, id);
    load_up(&mut sim, ids[2]);
    let want = colonist(sim.fauna(), id).expect("fixture: a colonist");
    set_claims(&mut sim, &[(A, id), (B, ids[2])]);

    let lifted = sim.fauna_mut().lift_body(id).unwrap();
    assert!(colonist(sim.fauna(), id).is_none(), "held: off the layer");
    assert_eq!(claims(sim.fauna()), BTreeMap::from([(B, ids[2])]), "its claim released when it left");
    assert_eq!(sim.fauna_mut().restore(lifted), id);
    assert_eq!(colonist(sim.fauna(), id), Some(want.clone()), "restore");
    round_trips(sim.fauna(), "restore");

    let lifted = sim.fauna_mut().lift_body(id).unwrap();
    let at = lifted.from_site();
    let spot = Spot::Face(Site { x: at.x + 2, ..at });
    let back = sim.with_layers_mut(|w, _, fa| fa.set_down_body(w, lifted, spot).map_err(|e| e.1));
    assert_eq!(back.unwrap(), id);
    assert_eq!(colonist(sim.fauna(), id), Some(want.clone()), "set down");
    sim.step();
    // Colony P1: the boundary rewrites the needs from the body each tick; the rest stays.
    let on = colonist(sim.fauna(), id).expect("a colonist a tick on");
    assert_eq!((on.0, on.1, on.2), (want.0, want.1, want.2.clone()), "set down, a tick on");
    let want = (want.0, want.1, want.2, on.3);

    let lifted = sim.fauna_mut().lift_body(id).unwrap();
    let mut copy = sim.fauna().clone();
    copy.restore_copy(&lifted);
    assert_eq!(colonist(&copy, id), Some(want.clone()), "restore copy");
    let mut loaded = Fauna::load(&copy.save()).expect("the copy's save loads");
    cubarium_voxel_colony::install(&mut loaded).expect("with the colony layer");
    assert_eq!(colonist(&loaded, id), Some(want.clone()), "restore copy → save → load");
    assert_eq!(colonist(&loaded, ids[2]), colonist(sim.fauna(), ids[2]), "the other colonist");
    sim.fauna_mut().restore(lifted);
    assert_eq!(colonist(sim.fauna(), id), Some(want));
}
