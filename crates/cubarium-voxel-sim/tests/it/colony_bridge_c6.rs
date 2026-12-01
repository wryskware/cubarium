//! ECS-C-TESTS-6: independent tests for COLONY-BRIDGE (Astra's Phase C review R1, R2), beside
//! the worker's `colony_bridge.rs` (not repeating it).
//!
//! Oracles are the bridge's stated rules and hand-worked tiny worlds, not today's output:
//! - the apply runs in `(colonist id, sequence)` order: of two colonists asking for one item at
//!   the same boundary the lower id wins **whatever the query order and whoever is in reach**,
//!   and a failed claim drops the rest of that colonist's outputs (its held action) and its job;
//! - a claim already held is a reservation: a lower id asking later does not take it;
//! - a colonist that may not take a job (an anchored body, set aside) is left alone: its job,
//!   its claim and its held action stay as they were, and its claim still holds against others;
//! - a lift and restore bring a hauling colonist back with its job and carry, and a stock is
//!   taken once (colony P1 CONTRACT: the haul job replaced the probe `Take`; a taker here hauls
//!   to a store across the ring, and the mass counts what is stored);
//! - a job's held action replaces the controller's choice for **that** tick's act (bodies with
//!   controllers here, unlike `colony_bridge.rs`);
//! - mass of the colony's items (loose + carried) is conserved through a carrier's death;
//! - with no colonists, the sim's animal layer steps as the bare layer with no colony installed.
//!
//! Tiny flat dry worlds, no plants, explicit places.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{claims, colonist, items, place_item, place_store, BioFood, ColonyPass, Dest, Job, JobKind, Stock, Target};
use cubarium_voxel_fauna::ecs::AnimalId;
use cubarium_voxel_fauna::{Actions, Animal, Command as FaunaCommand, Fauna, FaunaConfig, Founder, StartingStores};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const VOXEL_M: f64 = 0.25;
const WIDTH: u32 = 32;
const DEPTH: u32 = 12;

fn flat_world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: WIDTH,
        height: 6,
        depth: DEPTH,
        voxel_m: VOXEL_M,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..WIDTH {
            for y in 1..=2 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Browser founder bodies at the columns `at`, heading +z, ids rising in `at`'s order. With
/// `controllers` false the layer goes through its document (after `edit`) and comes back with
/// no controller, so a body's held action stays at rest unless a job holds one.
fn layers(at: &[(i64, u32)], controllers: bool, edit: impl FnOnce(&mut serde_json::Value, &[u64])) -> (World, Fauna, Vec<u64>) {
    let world = flat_world();
    let mut fauna = Fauna::new(FaunaConfig::default());
    let mut ids = Vec::new();
    for &(x, z) in at {
        assert!(fauna.apply(
            &world,
            FaunaCommand::IntroduceFounder { x, z, founder: Founder::Browser, stores: StartingStores::FULL, heading_rad: 0.0 }
        ));
        ids.push(fauna.view().animals.iter().map(|a| a.id).max().unwrap());
    }
    if !controllers {
        let mut doc = serde_json::to_value(&fauna).expect("the layer as a document");
        edit(&mut doc, &ids);
        fauna = serde_json::from_value(doc).expect("the edited document reads");
    }
    (world, fauna, ids)
}

fn sim_of(world: World, fauna: Fauna, threads: usize, overlap: bool, mode: ScheduleMode) -> Sim {
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap, water_every: 1 }, None);
    sim.set_mode(mode);
    sim
}

/// Every driver: chained, static, frozen water and overlapped, at one thread and four.
fn drivers() -> Vec<(usize, bool, ScheduleMode)> {
    let mut out = Vec::new();
    for threads in [1, 4] {
        for (overlap, mode) in
            [(false, ScheduleMode::Live), (false, ScheduleMode::Static), (false, ScheduleMode::FrozenWater), (true, ScheduleMode::Live)]
        {
            out.push((threads, overlap, mode));
        }
    }
    out
}

fn body(sim: &Sim, id: u64) -> Option<Animal> {
    sim.fauna().view().animals.iter().find(|a| a.id == id).copied()
}

fn job(sim: &Sim, id: u64) -> Job {
    colonist(sim.fauna(), id).expect("a colonist").1
}

fn load(sim: &Sim, id: u64) -> Option<Stock> {
    colonist(sim.fauna(), id).expect("a colonist").2.load.map(|h| h.stock)
}

/// `organic` of `food`, nothing else (a test's stock; the old probe's kilograms).
fn bio(food: BioFood, organic: f64) -> Stock {
    Stock::bio(food, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

/// The store a taker hauls to: column (26, 10), across the ring from the bodies, roomy.
fn far_store(sim: &mut Sim) -> u64 {
    let at = [26.5 * VOXEL_M, 0.75, 10.5 * VOXEL_M];
    place_store(sim.fauna_mut(), at, VOXEL_M, 1000.0).unwrap()
}

/// What the old probe `Take { item }` became: haul `item` to the far store.
fn take(sim: &mut Sim, item: u64) -> Job {
    let store = cubarium_voxel_colony::state(sim.fauna()).stores.0.first().map(|s| s.id);
    let store = store.unwrap_or_else(|| far_store(sim));
    Job::haul(item, Dest::Store(store))
}

/// Whether `job` hauls `item`.
fn hauls(job: Job, item: u64) -> bool {
    job.kind == JobKind::Haul && job.target == Some(Target::Item(item))
}

fn idle(job: Job) -> bool {
    job.kind == JobKind::Idle
}

fn pass(sim: &mut Sim) -> ColonyPass {
    *sim.ecs().resource::<ColonyPass>()
}

fn set_claim(sim: &mut Sim, target: Target, by: u64) {
    sim.fauna_mut().ecs_mut().resource_mut::<cubarium_voxel_colony::ColonyState>().claims.0.insert(target, by);
}

/// The colonists in the order the colony's query finds them.
fn query_order(sim: &mut Sim) -> Vec<u64> {
    let world = sim.fauna_mut().ecs_mut();
    let mut q = world.query_filtered::<&AnimalId, bevy_ecs::query::With<cubarium_voxel_colony::Colonist>>();
    q.iter(world).map(|id| id.0).collect()
}

/// Loose plus carried plus stored quantity of the colony's items (`ids`: the colonists that may
/// carry).
fn mass(sim: &Sim, ids: &[u64]) -> f64 {
    let loose: f64 = items(sim.fauna()).iter().map(|i| i.stock.stock.qty()).sum();
    let carried: f64 = ids.iter().filter_map(|&id| colonist(sim.fauna(), id)).filter_map(|c| c.2.load.map(|h| h.stock.qty())).sum();
    let stored: f64 = cubarium_voxel_colony::state(sim.fauna()).stores.0.iter().flat_map(|s| s.lots.iter()).map(|h| h.stock.qty()).sum();
    loose + carried + stored
}

// ------------------------------------------------------------------ (id, seq) apply order

/// **The lower id wins a shared item at one boundary, whatever the query order, even when
/// only the higher id stands in reach** (the apply is by id, not by who could pick it up first
/// nor by query order); the loser's held action, an output after its failed claim, is dropped
/// with its job.
///
/// Hand-worked: low at column 4, high at column 14 (row 5), both facing +z, no controllers.
/// - `item_at_high`: the item under the high id (in its reach, 2.5 m from the low id). Both
///   plan `Claim`; high also plans `PickUp`. By id: low claims, high's claim fails → high is
///   idle with empty hands, the item stays loose, claimed by low, which walks (turns) to it.
/// - far: the item 1.5 m on from the high id (out of both reaches). Both plan `Claim, Hold`
///   (a full turn toward +x). High's claim fails, so its `Hold` is dropped: it keeps holding
///   rest and does not move or turn; low holds the turn.
/// Each with the colonists made low-first and high-first (the query order flips).
#[test]
fn the_lower_id_wins_one_item_whatever_the_query_order_and_whoever_is_in_reach() {
    for (threads, overlap, mode) in drivers() {
        let mut orders = Vec::new();
        for high_first in [false, true] {
            for item_at_high in [true, false] {
                let label = format!("threads {threads} overlap {overlap} {mode:?} high_first {high_first} item_at_high {item_at_high}");
                let (w, f, ids) = layers(&[(4, 5), (14, 5)], false, |_, _| {});
                let mut sim = sim_of(w, f, threads, overlap, mode);
                let (low, high) = (ids[0], ids[1]);
                for id in if high_first { [high, low] } else { [low, high] } {
                    sim.make_colonist(id).unwrap();
                }
                let hb = body(&sim, high).unwrap();
                let at = if item_at_high { [hb.pose.x, hb.pose.y_m, hb.pose.z] } else { [hb.pose.x + 1.5, hb.pose.y_m, hb.pose.z] };
                let kg = 0.625;
                let item = place_item(sim.fauna_mut(), bio(BioFood::Wood, kg), at).unwrap();
                let j = take(&mut sim, item);
                sim.set_colonist_job(low, j).unwrap();
                sim.set_colonist_job(high, j).unwrap();
                if item_at_high {
                    orders.push(query_order(&mut sim));
                }
                assert_eq!(hb.founder_state.held, Actions::REST, "{label}: fixture: no controller");

                sim.step();
                assert_eq!(claims(sim.fauna()), vec![(Target::Item(item), low)], "{label}: the lower id holds the claim");
                assert_eq!(items(sim.fauna()).len(), 1, "{label}: nobody took the item this tick");
                assert!(hauls(job(&sim, low), item), "{label}: the winner keeps its job");
                assert!(idle(job(&sim, high)), "{label}: the loser's job is dropped");
                assert_eq!((load(&sim, low), load(&sim, high)), (None, None), "{label}: empty hands");
                assert_ne!(body(&sim, low).unwrap().founder_state.held, Actions::REST, "{label}: the winner walks to it");
                let p = pass(&mut sim);
                assert_eq!((p.lost, p.taken), (1, 0), "{label}: one claim refused, nothing taken");
                assert_eq!(mass(&sim, &ids), kg, "{label}: mass");
                if !item_at_high {
                    let after = body(&sim, high).unwrap();
                    assert_eq!(after.founder_state.held, Actions::REST, "{label}: the loser's hold (after its failed claim) is dropped");
                    assert_eq!((after.pose.x, after.pose.z, after.pose.heading_rad), (hb.pose.x, hb.pose.z, hb.pose.heading_rad), "{label}: the loser did not move or turn");
                }
            }
        }
        assert_ne!(orders[0], orders[1], "fixture: the query order flips ({orders:?})");
    }
}

/// **A claim already held holds against a lower id that asks later**: the higher id claims
/// the item (out of its reach) on tick 1; then the lower id, standing on the item, is given the
/// same job. On tick 2 it finds the item claimed by another and ends its job with empty hands;
/// the claim, the item and the higher id's job stay. (A "lowest id always wins" apply would
/// hand the lower id the item it stands on.)
#[test]
fn a_held_claim_holds_against_a_lower_id_asking_later() {
    for (threads, overlap, mode) in drivers() {
        let label = format!("threads {threads} overlap {overlap} {mode:?}");
        let (w, f, ids) = layers(&[(4, 5), (14, 5)], false, |_, _| {});
        let mut sim = sim_of(w, f, threads, overlap, mode);
        let (low, high) = (ids[0], ids[1]);
        sim.make_colonist(low).unwrap();
        sim.make_colonist(high).unwrap();
        let lb = body(&sim, low).unwrap();
        let item = place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0), [lb.pose.x, lb.pose.y_m, lb.pose.z]).unwrap();
        let j = take(&mut sim, item);
        sim.set_colonist_job(high, j).unwrap();
        sim.step();
        assert_eq!(claims(sim.fauna()), vec![(Target::Item(item), high)], "{label}: fixture: the higher id claimed it");

        sim.set_colonist_job(low, j).unwrap();
        sim.step();
        assert_eq!(claims(sim.fauna()), vec![(Target::Item(item), high)], "{label}: the claim stays the higher id's");
        assert_eq!(items(sim.fauna()).len(), 1, "{label}: the item stays loose");
        assert!(idle(job(&sim, low)) && load(&sim, low).is_none(), "{label}: the later asker ends its job empty-handed");
        assert!(hauls(job(&sim, high), item), "{label}: the holder keeps its job");
    }
}

// ------------------------------------------------------------------ eligibility

/// **An anchored colonist (set aside at the boundary) is left alone**: its haul, its
/// claim and its held action stay as they were (not applied, not cleared), and its claim still
/// holds against a free colonist beside it that asks for the same item in reach. Hand-worked:
/// anchored A (lower id) at column 8, free B at column 9 (0.25 m away), the item under A.
#[test]
fn an_anchored_colonist_keeps_its_job_and_claim_and_its_claim_holds() {
    for (threads, overlap, mode) in drivers() {
        let label = format!("threads {threads} overlap {overlap} {mode:?}");
        let (w, f, ids) = layers(&[(8, 5), (9, 5)], false, |doc, ids| {
            let a = doc["animals"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == ids[0]).unwrap();
            a["anchor"] = serde_json::json!({ "host": { "Stand": 1 } });
        });
        let mut sim = sim_of(w, f, threads, overlap, mode);
        let (a, b) = (ids[0], ids[1]);
        assert!(body(&sim, a).unwrap().anchor.is_some(), "fixture: anchored");
        sim.make_colonist(a).unwrap();
        sim.make_colonist(b).unwrap();
        let ab = body(&sim, a).unwrap();
        let item = place_item(sim.fauna_mut(), bio(BioFood::Fruit, 0.5), [ab.pose.x, ab.pose.y_m, ab.pose.z]).unwrap();
        let j = take(&mut sim, item);
        sim.set_colonist_job(a, j).unwrap();
        // A claimed it at an earlier boundary, before it was set aside (set_job releases claims).
        set_claim(&mut sim, Target::Item(item), a);
        sim.set_colonist_job(b, j).unwrap();
        let a_job = job(&sim, a);

        sim.step();
        assert_eq!(job(&sim, a), a_job, "{label}: the anchored colonist's job is not cleared");
        assert_eq!(load(&sim, a), None, "{label}: nor applied");
        assert_eq!(claims(sim.fauna()), vec![(Target::Item(item), a)], "{label}: its claim stays");
        assert_eq!(body(&sim, a).unwrap().founder_state.held, Actions::REST, "{label}: no action held on it");
        assert_eq!(items(sim.fauna()).len(), 1, "{label}: the item stays loose");
        assert!(idle(job(&sim, b)) && load(&sim, b).is_none(), "{label}: the free one finds it claimed");
    }
}

// ------------------------------------------------------------------ lift and restore

/// **A colonist lifted and restored comes back with its job and carry, and a stock is taken
/// once.**
/// - Carrying X with a haul of Y (another kind): back at its id with both; X does not reappear
///   loose; the next tick its full hands end the job and Y stays loose.
/// - Claiming Y on its way (a haul of Y, out of reach): the lift releases the claim; while it
///   is held another colonist takes Y; restored with its job, it finds Y gone, ends its job
///   empty-handed. Only the other carries Y. Mass conserved throughout.
#[test]
fn a_take_colonist_lifted_and_restored_keeps_its_job_and_carry_and_takes_once() {
    let (w, f, ids) = layers(&[(4, 5), (14, 5)], false, |_, _| {});
    let mut sim = sim_of(w, f, 1, false, ScheduleMode::Live);
    let (a, b) = (ids[0], ids[1]);
    // B joins only when it is given Y: an idle colonist beside a loose item and a store with
    // room would be handed that haul by the assignment pass.
    sim.make_colonist(a).unwrap();
    let (ab, bb) = (body(&sim, a).unwrap(), body(&sim, b).unwrap());
    // Two kinds, so X and Y never merge in one pair of hands.
    let x_load = bio(BioFood::Fruit, 1.25);
    let y_load = bio(BioFood::Wood, 0.5);
    let x = place_item(sim.fauna_mut(), x_load.clone(), [ab.pose.x, ab.pose.y_m, ab.pose.z]).unwrap();
    let y = place_item(sim.fauna_mut(), y_load.clone(), [bb.pose.x, bb.pose.y_m, bb.pose.z]).unwrap();
    let total = x_load.qty() + y_load.qty();
    let jx = take(&mut sim, x);
    sim.set_colonist_job(a, jx).unwrap();
    sim.step();
    assert_eq!(load(&sim, a), Some(x_load.clone()), "fixture: A took X");

    // Carrying X, with a job on Y.
    let jy = take(&mut sim, y);
    sim.set_colonist_job(a, jy).unwrap();
    let before = colonist(sim.fauna(), a).unwrap();
    let lifted = sim.fauna_mut().lift_body(a).unwrap();
    assert!(colonist(sim.fauna(), a).is_none(), "held: off the layer");
    assert_eq!(sim.fauna_mut().restore(lifted), a, "back at its id");
    assert_eq!(colonist(sim.fauna(), a), Some(before), "its job and carry back intact");
    assert_eq!(items(sim.fauna()).iter().map(|i| i.stock.id).collect::<Vec<_>>(), vec![y], "X did not come back loose");
    assert_eq!(mass(&sim, &ids), total);
    sim.step();
    assert!(idle(job(&sim, a)) && load(&sim, a) == Some(x_load), "full hands end the job; X still carried");
    assert_eq!(items(sim.fauna()).iter().map(|i| i.stock.id).collect::<Vec<_>>(), vec![y], "Y stays loose");
    assert_eq!(mass(&sim, &ids), total);

    // Empty hands, on its way to Y with the claim.
    let e =sim.fauna().ecs().resource::<cubarium_voxel_fauna::ecs::IdIndex>().get(a).unwrap();
    sim.fauna_mut().ecs_mut().get_mut::<cubarium_voxel_colony::Carry>(e).unwrap().load = None; // X put away (out of this scenario)
    let total = y_load.qty();
    sim.set_colonist_job(a, jy).unwrap();
    sim.step();
    assert_eq!(claims(sim.fauna()), vec![(Target::Item(y), a)], "fixture: A claimed Y on its way");
    let before = colonist(sim.fauna(), a).unwrap();
    let lifted = sim.fauna_mut().lift_body(a).unwrap();
    assert!(claims(sim.fauna()).is_empty(), "the lift released A's claim");
    sim.make_colonist(b).unwrap();
    sim.set_colonist_job(b, jy).unwrap();
    sim.step();
    assert_eq!(load(&sim, b), Some(y_load.clone()), "B took Y while A was held");
    assert_eq!(sim.fauna_mut().restore(lifted), a);
    assert_eq!(colonist(sim.fauna(), a), Some(before), "A back with its job and empty hands");
    assert_eq!(mass(&sim, &ids), total);
    sim.step();
    assert!(idle(job(&sim, a)) && load(&sim, a).is_none(), "Y gone: A's job ends empty-handed");
    assert_eq!(load(&sim, b), Some(y_load), "B still holds Y: taken once");
    assert!(items(sim.fauna()).is_empty() && claims(sim.fauna()).is_empty());
    assert_eq!(mass(&sim, &ids), total);
}

// ------------------------------------------------------------------ the boundary point

/// **A job's held action replaces the controller's choice for that tick's act, on every
/// driver.** Bodies with their lineage's controllers (unlike `colony_bridge.rs`, whose bodies
/// have none, so a boundary run before the controllers would pass there). The walker faces +z
/// at column (4, 2) and walks to (4, 10), straight ahead: the probe's action is a full stride,
/// no turn, no feeding — (1, 0, 0), from its stated rule (cruise × cos(heading error), turn
/// toward, no feeding). The control, the same body with no job, holds what its controller
/// chose, which is not that. With the job: tick 1's held action is (1, 0, 0), and the act moved
/// it along +z.
#[test]
fn a_job_replaces_the_controllers_choice_for_that_ticks_act() {
    let stride = Actions { forward: 1.0, turn: 0.0, feed: 0.0 };
    let near = |a: Actions, b: Actions| (a.forward - b.forward).abs() < 1e-9 && (a.turn - b.turn).abs() < 1e-9 && (a.feed - b.feed).abs() < 1e-9;
    for (threads, overlap, mode) in drivers() {
        let label = format!("threads {threads} overlap {overlap} {mode:?}");
        for with_job in [false, true] {
            let (w, f, ids) = layers(&[(4, 2)], true, |_, _| {});
            let mut sim = sim_of(w, f, threads, overlap, mode);
            let id = ids[0];
            sim.make_colonist(id).unwrap();
            if with_job {
                sim.set_colonist_job(id, Job::walk_to(4, 10)).unwrap();
            }
            let start = body(&sim, id).unwrap();
            sim.step();
            let after = body(&sim, id).unwrap();
            let held = after.founder_state.held;
            if with_job {
                assert!(near(held, stride), "{label}: tick 1 holds the job's stride, not the controller's choice ({held:?})");
                assert!(after.pose.z > start.pose.z, "{label}: the act moved it along +z on tick 1 ({} → {})", start.pose.z, after.pose.z);
                assert_eq!(pass(&mut sim).held, 1, "{label}: one held action written");
            } else {
                assert!(!near(held, stride), "{label}: fixture: the controller's own choice differs from the stride ({held:?})");
            }
        }
    }
}

// ------------------------------------------------------------------ conservation through a death

/// A colonist (aging death after `life` ticks when set) that takes a 0.75 kg item under it on
/// tick 1; a second colonist stands by. Chained, one thread.
fn carrier(life: Option<u64>) -> (Sim, Vec<u64>, f64) {
    let (w, f, ids) = layers(&[(6, 5), (20, 5)], false, |doc, ids| {
        if let Some(life) = life {
            let a = doc["animals"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == ids[0]).unwrap();
            a["lifespan_ticks"] = life.into();
            a["age_ticks"] = 0.into();
        }
    });
    let mut sim = sim_of(w, f, 1, false, ScheduleMode::Live);
    sim.make_colonist(ids[0]).unwrap();
    sim.make_colonist(ids[1]).unwrap();
    let a = body(&sim, ids[0]).unwrap();
    let kg = 0.75;
    let item = place_item(sim.fauna_mut(), bio(BioFood::Meat, kg), [a.pose.x, a.pose.y_m, a.pose.z]).unwrap();
    let j = take(&mut sim, item);
    sim.set_colonist_job(ids[0], j).unwrap();
    sim.step();
    assert_eq!(load(&sim, ids[0]), Some(bio(BioFood::Meat, kg)), "fixture: it carries the item");
    (sim, ids, kg)
}

/// **The colony's item mass survives its carrier's aging death** (loose + carried before the
/// death tick == after). Was a DEFECT (Astra's Phase C review, "before carry becomes real
/// harvested stock, departure must transfer it to a defined stock owner"): the carrier's entity
/// went at the barrier with its `Carry`. Fixed: `SaveExt::leaving` sets the load down where the
/// carrier stood.
#[test]
fn a_carriers_aging_death_keeps_the_mass_it_carried() {
    let (mut sim, ids, kg) = carrier(Some(6));
    let mut died = false;
    for _ in 0..20 {
        let before = mass(&sim, &ids);
        sim.step();
        if body(&sim, ids[0]).is_none() {
            died = true;
            assert_eq!(before, kg, "fixture: the mass stood until the death tick");
            assert_eq!(mass(&sim, &ids), before, "the death tick kept the mass (loose + carried)");
            break;
        }
    }
    assert!(died, "fixture: the carrier died of age");
}

/// The same between ticks: **a carrier removed (`remove_body`) leaves its load's mass in the
/// colony.** Was a DEFECT as above (same cause, same fix).
#[test]
fn a_carriers_removal_keeps_the_mass_it_carried() {
    let (mut sim, ids, kg) = carrier(None);
    assert_eq!(mass(&sim, &ids), kg);
    sim.fauna_mut().remove_body(ids[0]).unwrap();
    sim.step();
    assert!(body(&sim, ids[0]).is_none(), "fixture: removed");
    assert_eq!(mass(&sim, &ids), kg, "the removal kept the mass (loose + carried)");
}

// ------------------------------------------------------------------ no colonists

/// **With no colonists the colony boundary leaves the animal layer as if it were absent**:
/// the sim's static schedule (the split animal tick round the boundary, the barrier, the
/// clock) against the bare layer, never given the colony layer, stepped whole
/// (`Fauna::step_with`, then the clock) on its own copy of the same world. Bodies with no
/// controller holding a stride each, so they move. The closest stable comparison the API allows: the sim always
/// installs the colony layer, and its live schedules also step water and plants, which the bare
/// layer cannot be driven through. Compared each tick: the animal layer's save bytes and the
/// world's.
#[test]
fn with_no_colonists_the_animal_layer_steps_as_without_the_colony() {
    let at = [(4, 3), (12, 6), (20, 9)];
    // No controllers; each body holds a stride and a turn of its own, so the act moves it.
    let walking = |doc: &mut serde_json::Value, ids: &[u64]| {
        for (k, &id) in ids.iter().enumerate() {
            let a = doc["animals"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == id).unwrap();
            a["founder_state"]["held"] = serde_json::json!({ "forward": 1.0, "turn": 0.25 * k as f64 - 0.25, "feed": 0.0 });
        }
    };
    for threads in [1, 4] {
        let (w, f, _) = layers(&at, false, walking);
        let mut sim = sim_of(w, f, threads, false, ScheduleMode::Static);
        let (mut world, mut bare, _) = layers(&at, false, walking);
        let mut flora = Flora::new(FloraConfig::default());
        assert!(!bare.has_save_ext(cubarium_voxel_colony::SAVE_NAME), "fixture: the bare layer has no colony");
        bare.prepare_routes(&world.view(), threads);
        let start: Vec<Animal> = bare.view().animals.to_vec();
        for t in 1..=40 {
            sim.step();
            bare.step_with(&world, &mut flora, threads);
            world.advance_tick();
            assert!(sim.fauna().save() == bare.save(), "threads {threads} tick {t}: the animal layers' bytes differ");
            assert!(sim.world().save() == world.save(), "threads {threads} tick {t}: the worlds differ");
        }
        let p = pass(&mut sim);
        assert_eq!((p.runs, p.colonists, p.held), (40, 0, 0), "threads {threads}: the boundary ran each tick and wrote nothing");
        assert!(bare.view().animals.iter().zip(&start).any(|(a, b)| a.pose != b.pose), "fixture: the bodies moved");
    }
}
