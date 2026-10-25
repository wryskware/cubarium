//! ECS-C-TESTS-5: independent tests for ASTRA-FIX-2 D1/D2 on the colony side
//! (`design/7_Research/astra-fauna-ecs-phase-c-review-2026-10-20.md`, "tests that would catch
//! these" 1–2). Oracles are the stated rules, hand-worked per case, never today's output:
//! - a claim is a live reservation: when a body leaves the layer (aging death, a removal
//!   between ticks, a lift), every claim it holds and every `Target::Animal` claim on it is
//!   released, and nothing else; the layer then clones and its save loads with the colony;
//! - a save never carries a claim whose claimant has no saved colonist record; a load drops a
//!   claim on an animal that has no entity;
//! - a lifted colonist (or a colonist riding a lifted host) comes back with its own
//!   `Colonist`/`Job`/`Carry`/`Needs`, at its id, and without the claims released at the lift.
//!
//! Tiny flat worlds, explicit values; each case a few ticks at most.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{colonist, ColonyState, Needs, Target};
use cubarium_voxel_fauna::ecs::IdIndex;
use cubarium_voxel_fauna::{Attachment, Command as FaunaCommand, Fauna, FaunaConfig, Founder, Spot, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig, Site};
use cubarium_voxel_sim::{Sim, SimConfig};
use std::collections::BTreeMap;

/// `organic` of wood, nothing else (a test's stock; the old probe's kilograms).
fn wood(organic: f64) -> cubarium_voxel_colony::Stock {
    cubarium_voxel_colony::Stock::bio(cubarium_voxel_colony::BioFood::Wood, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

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

/// Four founder bodies (ids rising) on a plain; `lifespans[k]` (when set) makes body `k` die of
/// age after that many ticks. One chained sim at `threads`.
fn sim_at(threads: usize, lifespans: [Option<u64>; 4]) -> (Sim, Vec<u64>) {
    let world = flat_world(24, 8);
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for (k, founder) in [Founder::Blind, Founder::Browser, Founder::Blind, Founder::Browser].into_iter().enumerate() {
        let x = 3 + 5 * k as i64;
        assert!(fauna.apply(&world, FaunaCommand::IntroduceFounder { x, z: 4, founder, stores: StartingStores::FULL, heading_rad: 0.0 }));
        ids.push(fauna.view().animals.iter().map(|a| a.id).max().unwrap());
    }
    let mut doc = serde_json::to_value(&fauna).expect("the layer as a document");
    for (k, life) in lifespans.iter().enumerate() {
        if let Some(life) = life {
            let body = doc["animals"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == ids[k]).expect("the body");
            body["lifespan_ticks"] = (*life).into();
            body["age_ticks"] = 0.into();
        }
    }
    let mut fauna: Fauna = serde_json::from_value(doc).expect("the edited document reads");
    cubarium_voxel_sim::habitat::reinstall_heuristics(&mut fauna);
    let sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap: false, water_every: 1 }, None);
    (sim, ids)
}

fn sim(lifespans: [Option<u64>; 4]) -> (Sim, Vec<u64>) {
    sim_at(1, lifespans)
}

/// Colonist `id` with components that name it (a load of `id` kg, rest `id / 100`), so a swap
/// or a default would show.
fn enlist(sim: &mut Sim, id: u64) {
    sim.make_colonist(id).unwrap();
    let fauna = sim.fauna_mut();
    let e = fauna.ecs().resource::<IdIndex>().get(id).unwrap();
    fauna.ecs_mut().get_mut::<Needs>(e).unwrap().rest = (id as f64 + 1.0) / 100.0;
    cubarium_voxel_colony::give_carry(fauna, id, wood(id as f64 + 0.5)).unwrap();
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

fn want(c: &[(Target, u64)]) -> BTreeMap<Target, u64> {
    c.iter().copied().collect()
}

/// The layer clones (no panic) and its save loads with the colony layer to the same claims.
fn round_trips(f: &Fauna, how: &str) {
    let copy = f.clone();
    assert_eq!(claims(&copy), claims(f), "{how}: the clone's claims");
    let mut back = Fauna::load(&f.save()).unwrap_or_else(|e| panic!("{how}: the save does not load: {e:#}"));
    cubarium_voxel_colony::install(&mut back).unwrap_or_else(|e| panic!("{how}: the colony layer refuses the save: {e:#}"));
    assert_eq!(claims(&back), claims(f), "{how}: the loaded claims");
}

const A: Target = Target::Site([1, 1, 1]);
const B: Target = Target::Site([2, 1, 1]);
const C: Target = Target::Site([3, 1, 1]);

/// **Two colonists, the newest removed between ticks: exactly its claims and the claims on it
/// go.** The departer is the highest id (the last entity the sync despawns), holds a site and
/// an animal claim; the survivor holds a site claim, a claim on the departer and a claim on a
/// standing bystander. Catches a release that misses the last-despawned ids, one that keeps
/// claims on the departed, and one that drops more than the departed's.
#[test]
fn the_newest_colonist_removed_takes_only_its_claims_and_those_on_it() {
    let (mut sim, ids) = sim([None; 4]);
    let (survivor, bystander, departer) = (ids[0], ids[2], ids[3]);
    enlist(&mut sim, survivor);
    enlist(&mut sim, departer);
    set_claims(
        &mut sim,
        &[
            (A, departer),
            (Target::Animal(ids[1]), departer),
            (B, survivor),
            (Target::Animal(departer), survivor),
            (Target::Animal(bystander), survivor),
        ],
    );
    round_trips(sim.fauna(), "before");
    sim.fauna_mut().remove_body(departer).unwrap();
    let left = want(&[(B, survivor), (Target::Animal(bystander), survivor)]);
    assert_eq!(claims(sim.fauna()), left, "released at the removal, before any tick");
    round_trips(sim.fauna(), "after the removal");
    sim.step();
    assert_eq!(claims(sim.fauna()), left, "nothing else released by the next tick");
    assert!(colonist(sim.fauna(), survivor).is_some(), "the survivor is still a colonist");
}

/// **A claimant and the animal it claims die of age in the same tick**, the claimant again the
/// newest body; a surviving colonist claims the dying claimant. After that tick only the
/// survivor's claims on standing targets are left, the layer clones and its save loads.
#[test]
fn a_claimant_and_its_target_dying_in_one_tick_release_everything_on_them() {
    let (mut sim, ids) = sim([None, None, Some(4), Some(4)]);
    let (survivor, target, claimant) = (ids[0], ids[2], ids[3]);
    enlist(&mut sim, survivor);
    enlist(&mut sim, claimant);
    set_claims(
        &mut sim,
        &[
            (Target::Animal(target), claimant),
            (A, claimant),
            (Target::Animal(claimant), survivor),
            (B, survivor),
            (Target::Animal(ids[1]), survivor),
        ],
    );
    let mut tick = None;
    for t in 0..12 {
        sim.step();
        let (tg, cl) = (sim.fauna().view().animal(target).is_some(), sim.fauna().view().animal(claimant).is_some());
        assert_eq!(tg, cl, "fixture: the two die in the same tick (tick {t})");
        if !cl {
            tick = Some(t);
            break;
        }
    }
    assert!(tick.is_some(), "fixture: both died of age");
    assert_eq!(claims(sim.fauna()), want(&[(B, survivor), (Target::Animal(ids[1]), survivor)]));
    round_trips(sim.fauna(), "after the double death");
}

/// **A save never carries a claim whose claimant is not a saved colonist**, even when no
/// departure released it (a standing non-colonist claimant): the save loads, without it.
#[test]
fn a_claim_by_a_standing_non_colonist_is_not_saved() {
    let (mut sim, ids) = sim([None; 4]);
    enlist(&mut sim, ids[0]);
    set_claims(&mut sim, &[(A, ids[1]), (B, ids[0])]);
    let _ = sim.fauna().clone();
    let mut back = Fauna::load(&sim.fauna().save()).expect("the save loads");
    cubarium_voxel_colony::install(&mut back).expect("the colony layer takes the save");
    assert_eq!(claims(&back), want(&[(B, ids[0])]));
}

/// **A load drops claims on an animal with no entity and by a claimant gone**: the colony save
/// passes through a bare tool (no codec) that removes a claimed animal and a claimant colonist;
/// the next load with the colony layer keeps only the claims on, and by, standing bodies.
#[test]
fn a_load_drops_claims_on_and_by_bodies_a_bare_tool_removed() {
    let (mut sim, ids) = sim([None; 4]);
    enlist(&mut sim, ids[0]);
    enlist(&mut sim, ids[1]);
    set_claims(
        &mut sim,
        &[(Target::Animal(ids[2]), ids[0]), (Target::Animal(ids[3]), ids[0]), (B, ids[0]), (A, ids[1])],
    );
    let mut bare = Fauna::load(&sim.fauna().save()).expect("a bare load");
    bare.remove_body(ids[2]).unwrap();
    bare.remove_body(ids[1]).unwrap();
    let mut back = Fauna::load(&bare.save()).expect("the bare tool's save loads");
    cubarium_voxel_colony::install(&mut back).expect("the colony layer takes it");
    assert_eq!(claims(&back), want(&[(Target::Animal(ids[3]), ids[0]), (B, ids[0])]));
    round_trips(&back, "after the bare tool");
}

/// **A host lifted with a colonist rider**: both are colonists with their own components; a
/// third colonist claims the rider and a site. The lift releases the host's and the rider's
/// claims and the claim on the rider (they are off the world) and keeps the third's site claim;
/// the restore and the set-down bring both back with their own components, the rider still
/// riding, and the released claims stay released. Catches a lift that carries only the lifted
/// body's colony state, and claims that come back with the body.
#[test]
fn a_lifted_host_and_its_colonist_rider_keep_their_components_not_their_claims() {
    let (mut sim, ids) = sim([None; 4]);
    let (rider, host, third) = (ids[0], ids[1], ids[2]);
    enlist(&mut sim, rider);
    enlist(&mut sim, host);
    enlist(&mut sim, third);
    sim.fauna_mut().body_mut(rider).attached = Some(Attachment { host });
    let (want_r, want_h) = (colonist(sim.fauna(), rider).unwrap(), colonist(sim.fauna(), host).unwrap());
    let want_t = colonist(sim.fauna(), third).unwrap();
    assert_ne!(want_r, want_h, "fixture: the two colonists' components differ");
    set_claims(&mut sim, &[(A, rider), (C, host), (Target::Animal(rider), third), (B, third)]);
    let left = want(&[(B, third)]);

    let lifted = sim.fauna_mut().lift_body(host).unwrap();
    assert!(colonist(sim.fauna(), rider).is_none() && colonist(sim.fauna(), host).is_none(), "held: both off the layer");
    assert_eq!(claims(sim.fauna()), left, "the lift released the host's, the rider's and the claim on the rider");
    round_trips(sim.fauna(), "held");
    assert_eq!(sim.fauna_mut().restore(lifted), host);
    assert_eq!(colonist(sim.fauna(), rider), Some(want_r.clone()), "restore: the rider's own components");
    assert_eq!(colonist(sim.fauna(), host), Some(want_h.clone()), "restore: the host's own components");
    assert_eq!(sim.fauna().view().animal(rider).unwrap().attached, Some(Attachment { host }), "restore: still riding");
    assert_eq!(claims(sim.fauna()), left, "restore: no claim came back");
    round_trips(sim.fauna(), "restore");

    let lifted = sim.fauna_mut().lift_body(host).unwrap();
    let at = lifted.from_site();
    let spot = Spot::Face(Site { x: at.x + 2, ..at });
    assert_eq!(sim.with_layers_mut(|w, _, fa| fa.set_down_body(w, lifted, spot).map_err(|e| e.1)).unwrap(), host);
    assert_eq!(colonist(sim.fauna(), rider), Some(want_r.clone()), "set down: the rider's own components");
    assert_eq!(colonist(sim.fauna(), host), Some(want_h.clone()), "set down: the host's own components");
    assert_eq!(claims(sim.fauna()), left, "set down: no claim came back");
    sim.step();
    assert_eq!(claims(sim.fauna()), left, "set down, a tick on: no claim came back");
    // Colony P1 (§2.5): the needs follow the body each boundary; the rest stays untouched.
    let t = colonist(sim.fauna(), third).expect("the bystander");
    assert_eq!((t.0, t.1, t.2), (want_t.0, want_t.1, want_t.2), "the bystander colonist untouched");
}

/// **A copy of a lifted colonist restored into a clone** is the same colonist at the same id
/// in the clone only: the clone takes no new id, holds none of the released claims, and its
/// save loads with the colonist; the original layer does not hold the body until its own
/// restore, and the two layers' next ids agree.
#[test]
fn restore_copy_puts_the_colonist_in_the_clone_only_at_its_id_without_claims() {
    let (mut sim, ids) = sim([None; 4]);
    let id = ids[1];
    enlist(&mut sim, id);
    enlist(&mut sim, ids[3]);
    let comps = colonist(sim.fauna(), id).unwrap();
    set_claims(&mut sim, &[(A, id), (Target::Animal(id), ids[3]), (B, ids[3])]);
    let left = want(&[(B, ids[3])]);

    let lifted = sim.fauna_mut().lift_body(id).unwrap();
    let births = sim.fauna().view().ledger.births;
    let mut copy = sim.fauna().clone();
    copy.restore_copy(&lifted);
    assert_eq!(colonist(&copy, id), Some(comps.clone()), "the copy: the colonist at its id");
    assert_eq!(copy.view().ledger.births, births, "the copy took no new id");
    assert_eq!(copy.view().animals.iter().filter(|a| a.id == id).count(), 1, "the copy holds the body once");
    assert_eq!(claims(&copy), left, "the copy: the released claims stay released");
    assert!(sim.fauna().view().animal(id).is_none() && colonist(sim.fauna(), id).is_none(), "the original still holds it off");
    let mut loaded = Fauna::load(&copy.save()).expect("the copy's save loads");
    cubarium_voxel_colony::install(&mut loaded).expect("with the colony layer");
    assert_eq!(colonist(&loaded, id), Some(comps.clone()), "copy → save → load");
    assert_eq!(claims(&loaded), left);

    assert_eq!(sim.fauna_mut().restore(lifted), id);
    assert_eq!(colonist(sim.fauna(), id), Some(comps.clone()), "the original after its restore");
    assert_eq!(claims(sim.fauna()), left);
    assert_eq!(sim.fauna().view().ledger.births, copy.view().ledger.births, "the two layers' next ids agree");
}

/// **One thread and four agree through departures that release claims mid-run**: two
/// claimant colonists die of age at different ticks while a third survives; after every tick
/// the two sims hold the same claims and the same bodies, the saves are equal at the end, and
/// the claims left are the survivor's on standing targets (non-vacuous).
#[test]
fn one_and_four_threads_agree_on_claims_through_departures() {
    let lifes = [Some(3), None, Some(7), None];
    let setup = |threads: usize| {
        let (mut s, ids) = sim_at(threads, lifes);
        for &k in &[0, 2, 3] {
            enlist(&mut s, ids[k]);
        }
        set_claims(
            &mut s,
            &[
                (A, ids[0]),
                (Target::Animal(ids[3]), ids[0]),
                (B, ids[2]),
                (Target::Animal(ids[1]), ids[2]),
                (C, ids[3]),
                (Target::Animal(ids[0]), ids[3]),
                (Target::Animal(ids[2]), ids[3]),
            ],
        );
        (s, ids)
    };
    let (mut s1, ids) = setup(1);
    let (mut s4, _) = setup(4);
    for t in 0..12 {
        s1.step();
        s4.step();
        assert_eq!(claims(s1.fauna()), claims(s4.fauna()), "tick {t}: the claims differ at 1 and 4 threads");
        let alive = |s: &Sim| s.fauna().view().animals.iter().map(|a| a.id).collect::<Vec<_>>();
        assert_eq!(alive(&s1), alive(&s4), "tick {t}: the bodies differ");
    }
    assert!(s1.fauna().view().animal(ids[0]).is_none() && s1.fauna().view().animal(ids[2]).is_none(), "fixture: both died");
    assert_eq!(claims(s1.fauna()), want(&[(C, ids[3])]));
    assert!(s1.fauna().save() == s4.fauna().save(), "the saves differ at 1 and 4 threads");
    round_trips(s4.fauna(), "four threads, after the departures");
}
