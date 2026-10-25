//! COLONY-BRIDGE: the colony boundary's write bridge and its one scheduling point (Astra's
//! Phase C review R1 and R2, tests 4 and 5), through the walk probe and the haul job (colony P1
//! CONTRACT: haul replaced the probe `Take`; a taker here hauls to a store across the ring).
//!
//! The rules under test, from the brief and the review, not from today's output:
//! - a job's held action is the act's input **in the same tick**, on every driver (chained,
//!   static, frozen water, overlapped) at one thread and four: the bodies here have no
//!   controller, so a body moves on the first tick only if the boundary wrote its action
//!   before that tick's act and the write survived to it;
//! - a body removed this tick (unlisted by the terrain) and an anchored body (set aside for
//!   the shared phases) never take a job;
//! - two colonists competing for one loose item: the lower id takes it, the other's job ends,
//!   and the item's mass is conserved exactly (loose + carried);
//! - the colonists' query order does not reach the result (entities moved in their table);
//! - one thread and four give the same world.
//!
//! Tiny flat dry worlds, no plants, explicit places.

use bevy_ecs::prelude::Component;
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{claims, colonist, items, place_item, place_store, BioFood, ColonyPass, Dest, Job, JobKind, Stock, Target};
use cubarium_voxel_fauna::ecs::{AnimalId, IdIndex};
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

/// Browser founder bodies at the columns `at`, heading +z. The layer goes through its document
/// and comes back **without controllers**, so a body's held actions stay at rest unless a job
/// holds them. `edit` may hand-edit the document first.
fn layers(at: &[(i64, u32)], edit: impl FnOnce(&mut serde_json::Value, &[u64])) -> (World, Fauna, Vec<u64>) {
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
    let mut doc = serde_json::to_value(&fauna).expect("the layer as a document");
    edit(&mut doc, &ids);
    let fauna: Fauna = serde_json::from_value(doc).expect("the edited document reads");
    (world, fauna, ids)
}

fn sim_of(world: World, fauna: Fauna, threads: usize, overlap: bool, mode: ScheduleMode) -> Sim {
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), fauna, SimConfig { threads, overlap, water_every: 1 }, None);
    sim.set_mode(mode);
    sim
}

/// `organic` of `food`, nothing else (a test's stock; the old probe's kilograms).
fn bio(food: BioFood, organic: f64) -> Stock {
    Stock::bio(food, cubarium_voxel_flora::Taken { organic, mineral: 0.0, energy: 0.0 })
}

/// The store a taker hauls to: column (26, 10), across the ring from the bodies, roomy.
fn far_store(sim: &mut Sim) -> u64 {
    let (x, z) = centre(26, 10);
    place_store(sim.fauna_mut(), [x, 0.75, z], VOXEL_M, 1000.0).unwrap()
}

/// What the old probe `Take` became: haul `item` to `store`.
fn take(store: u64, item: u64) -> Job {
    Job::haul(item, Dest::Store(store))
}

/// What colony stores hold of everything, summed.
fn stored(sim: &Sim) -> f64 {
    cubarium_voxel_colony::state(sim.fauna()).stores.0.iter().flat_map(|s| s.lots.iter()).map(|h| h.stock.qty()).sum()
}

fn body(sim: &Sim, id: u64) -> Option<Animal> {
    sim.fauna().view().animals.iter().find(|a| a.id == id).copied()
}

fn pass(sim: &mut Sim) -> ColonyPass {
    *sim.ecs().resource::<ColonyPass>()
}

/// Horizontal distance from `a` to `(x, z)` metres, `x` wrapping on the ring.
fn distance(a: &Animal, x: f64, z: f64) -> f64 {
    let ring = f64::from(WIDTH) * VOXEL_M;
    let mut dx = (x - a.pose.x).rem_euclid(ring);
    if dx > 0.5 * ring {
        dx -= ring;
    }
    dx.hypot(z - a.pose.z)
}

/// The column centre `(x, z)`, metres.
fn centre(x: u32, z: u32) -> (f64, f64) {
    ((f64::from(x) + 0.5) * VOXEL_M, (f64::from(z) + 0.5) * VOXEL_M)
}

/// Every driver: the live chained tick, the static and frozen-water schedules, and the
/// overlapped live tick (one thread: its inline path; four: its copied path).
fn drivers() -> Vec<(usize, bool, ScheduleMode)> {
    let mut out = Vec::new();
    for threads in [1, 4] {
        for (overlap, mode) in [
            (false, ScheduleMode::Live),
            (false, ScheduleMode::Static),
            (false, ScheduleMode::FrozenWater),
            (true, ScheduleMode::Live),
        ] {
            out.push((threads, overlap, mode));
        }
    }
    out
}

// ------------------------------------------------------------------ R1 + R2: the same tick

/// **The walk probe's action is that tick's act, on every driver** (Astra's tests 4 and 5).
/// The body has no controller, so it stands still unless the boundary holds an action for it:
/// on the first tick it moves only if the job's write reached the act of that tick (a write
/// lost to the act's frozen read, or a boundary run after the act, leaves it where it was).
/// A bystander with no job stays put. Then it reaches the cell and the job ends.
#[test]
fn the_walk_probe_moves_its_colonist_in_the_same_tick_on_every_driver() {
    let target = (6u32, 10u32);
    let (tx, tz) = centre(target.0, target.1);
    for (threads, overlap, mode) in drivers() {
        // The walker faces +z; the cell is ahead of it and a little to its right.
        let (w, f, ids) = layers(&[(4, 2), (14, 2)], |_, _| {});
        let mut sim = sim_of(w, f, threads, overlap, mode);
        let (walker, bystander) = (ids[0], ids[1]);
        sim.make_colonist(walker).unwrap();
        sim.make_colonist(bystander).unwrap();
        sim.set_colonist_job(walker, Job::walk_to(target.0, target.1)).unwrap();
        let start = body(&sim, walker).unwrap();
        let still = body(&sim, bystander).unwrap();
        assert_eq!(start.founder_state.held, Actions::REST, "fixture: no controller holds an action");
        let label = format!("threads {threads} overlap {overlap} {mode:?}");

        sim.step();
        let after = body(&sim, walker).expect("the walker stands");
        assert_ne!(after.founder_state.held, Actions::REST, "{label}: the job held an action on tick 1");
        assert!(after.founder_state.held.forward > 0.0, "{label}: it walks toward the cell");
        assert!(after.speed_m_s > 0.0, "{label}: the act moved it on tick 1 (speed {})", after.speed_m_s);
        assert!(
            distance(&after, tx, tz) < distance(&start, tx, tz),
            "{label}: tick 1 took it toward the cell ({} → {} m)",
            distance(&start, tx, tz),
            distance(&after, tx, tz)
        );
        let b = body(&sim, bystander).unwrap();
        assert_eq!((b.pose, b.founder_state.held), (still.pose, Actions::REST), "{label}: no job, no action, no motion");
        assert_eq!(pass(&mut sim).held, 1, "{label}: one held action written (the walker's)");

        let mut arrived = false;
        for _ in 0..1500 {
            sim.step();
            if colonist(sim.fauna(), walker).unwrap().1.kind == JobKind::Idle {
                arrived = true;
                break;
            }
        }
        let end = body(&sim, walker).unwrap();
        assert!(arrived, "{label}: the walk ends ({} m short)", distance(&end, tx, tz));
        assert!(distance(&end, tx, tz) <= cubarium_voxel_colony::ARRIVE_VOXELS * VOXEL_M + 1e-9, "{label}: it ends at the cell");
        assert_eq!(end.founder_state.held, Actions::REST, "{label}: arrived, it holds rest");
    }
}

/// **One thread and four step a world with working probes to the same bytes**, on the
/// chained, static and frozen-water schedules (the overlapped tick is compared on the bodies
/// and the colony, its water folds being free to reassociate).
#[test]
fn a_world_with_probe_jobs_is_the_same_at_one_thread_and_four() {
    for (overlap, mode) in [(false, ScheduleMode::Live), (false, ScheduleMode::Static), (false, ScheduleMode::FrozenWater), (true, ScheduleMode::Live)] {
        let run = |threads: usize| {
            let (w, f, ids) = layers(&[(4, 6), (6, 6), (14, 3)], |_, _| {});
            let mut sim = sim_of(w, f, threads, overlap, mode);
            for &id in &ids {
                sim.make_colonist(id).unwrap();
            }
            let item = place_item(sim.fauna_mut(), bio(BioFood::Wood, 1.75), [2.0, 0.75, 1.6]).unwrap();
            let store = far_store(&mut sim);
            sim.set_colonist_job(ids[0], take(store, item)).unwrap();
            sim.set_colonist_job(ids[1], take(store, item)).unwrap();
            sim.set_colonist_job(ids[2], Job::walk_to(25, 9)).unwrap();
            let mut trace = Vec::new();
            for _ in 0..120 {
                sim.step();
                trace.push((format!("{:?}", sim.fauna().view().animals), cubarium_voxel_colony::state(sim.fauna())));
            }
            (trace, sim.fauna().save())
        };
        let (one, four) = (run(1), run(4));
        for (t, (a, b)) in one.0.iter().zip(&four.0).enumerate() {
            assert!(a == b, "overlap {overlap} {mode:?} tick {}: bodies or colony differ at 1 and 4 threads", t + 1);
        }
        if !overlap {
            assert!(one.1 == four.1, "{mode:?}: the saves differ at 1 and 4 threads");
        }
    }
}

// ------------------------------------------------------------------ eligibility

/// A colonist ready to take an item lying under it: it would take it this tick.
fn ready_to_take(sim: &mut Sim, id: u64) -> u64 {
    sim.make_colonist(id).unwrap();
    let a = body(sim, id).unwrap();
    let item = place_item(sim.fauna_mut(), bio(BioFood::Wood, 3.0), [a.pose.x, a.pose.y_m, a.pose.z]).unwrap();
    let store = far_store(sim);
    sim.set_colonist_job(id, take(store, item)).unwrap();
    item
}

/// **A body the terrain removes this tick never takes a job**: its support covered between
/// ticks, it is unlisted at the tick's start; at the boundary its entity (and `Colonist`) still
/// stands, but the item under it stays loose and unclaimed. The control, the same colonist on
/// its ground, takes it.
#[test]
fn a_body_unlisted_by_the_terrain_takes_no_job() {
    for (threads, overlap, mode) in drivers() {
        if mode == ScheduleMode::Static {
            continue; // (no `Begin`: the static arena never sees a terrain change)
        }
        let label = format!("threads {threads} overlap {overlap} {mode:?}");
        for dig in [false, true] {
            let (w, f, ids) = layers(&[(8, 5)], |_, _| {});
            let mut sim = sim_of(w, f, threads, overlap, mode);
            let id = ids[0];
            let item = ready_to_take(&mut sim, id);
            if dig {
                let site = body(&sim, id).unwrap().site;
                // Its face covered (J-DIG-BUILD: dug out, a body falls to the floor below).
                sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(site.x), y: site.y + 1, z: site.z, material: Material::Soil });
            }
            sim.step();
            let loose = items(sim.fauna()).iter().any(|i| i.stock.id == item);
            if dig {
                assert!(body(&sim, id).is_none(), "{label}: fixture: the terrain removed the body this tick");
                assert!(loose, "{label}: the removed body took no item");
                assert!(claims(sim.fauna()).is_empty(), "{label}: and claimed nothing");
                assert_eq!((pass(&mut sim).colonists, pass(&mut sim).eligible), (1, 0), "{label}: read, not eligible");
            } else {
                assert!(!loose, "{label}: control: a standing colonist takes the item under it");
                assert_eq!(colonist(sim.fauna(), id).unwrap().2.load.map(|h| h.stock), Some(bio(BioFood::Wood, 3.0)));
            }
        }
    }
}

/// **An anchored body never takes a job**: set aside for the shared phases, it is not in the
/// layer at the boundary, so the item under it stays loose; a free colonist beside it, with the
/// same job on its own item, takes its.
#[test]
fn an_anchored_body_takes_no_job() {
    for (threads, overlap, mode) in drivers() {
        let label = format!("threads {threads} overlap {overlap} {mode:?}");
        let (w, f, ids) = layers(&[(8, 5), (20, 5)], |doc, ids| {
            let a = doc["animals"].as_array_mut().unwrap().iter_mut().find(|a| a["id"] == ids[0]).unwrap();
            assert!(a.get("anchor").is_some(), "fixture: the body has an anchor field");
            a["anchor"] = serde_json::json!({ "host": { "Stand": 1 } });
        });
        let mut sim = sim_of(w, f, threads, overlap, mode);
        assert!(body(&sim, ids[0]).unwrap().anchor.is_some(), "fixture: anchored");
        let held = ready_to_take(&mut sim, ids[0]);
        let free = ready_to_take(&mut sim, ids[1]);
        sim.step();
        let loose: Vec<u64> = items(sim.fauna()).iter().map(|i| i.stock.id).collect();
        assert!(loose.contains(&held), "{label}: the anchored colonist took no item");
        assert!(!loose.contains(&free), "{label}: the free one took its");
        assert!(claims(sim.fauna()).iter().all(|&(_, by)| by != ids[0]), "{label}: the anchored one claimed nothing");
        assert_eq!(pass(&mut sim).eligible, 1, "{label}: only the free colonist was eligible");
    }
}

// ------------------------------------------------------------------ one stock, two takers

/// Total loose, carried and stored quantity (one kind in these tests).
fn mass(sim: &Sim, ids: &[u64]) -> f64 {
    let loose: f64 = items(sim.fauna()).iter().map(|i| i.stock.stock.qty()).sum();
    let carried: f64 = ids.iter().filter_map(|&id| colonist(sim.fauna(), id)).filter_map(|c| c.2.load.map(|h| h.stock.qty())).sum();
    loose + carried + stored(sim)
}

/// **Two colonists after one item**: the lower id wins, the other's job ends with empty hands,
/// and the mass is conserved exactly. Both in reach (one tick) and both out of reach (the claim
/// on tick 1, the walk, then the pick-up), on every driver.
#[test]
fn two_colonists_after_one_item_give_the_lower_id_and_conserve_its_mass() {
    let kg = 1.0 / 3.0;
    for (threads, overlap, mode) in drivers() {
        for near in [true, false] {
            let label = format!("threads {threads} overlap {overlap} {mode:?} near {near}");
            // Higher id introduced first? Ids rise with introduction, so ids[0] < ids[1]; the
            // first in the list is the lower id. Both sides of the item.
            let (w, f, ids) = layers(&[(9, 5), (11, 5)], |_, _| {});
            let mut sim = sim_of(w, f, threads, overlap, mode);
            let (low, high) = (ids[0], ids[1]);
            assert!(low < high);
            sim.make_colonist(high).unwrap();
            sim.make_colonist(low).unwrap();
            let (a, b) = (body(&sim, low).unwrap(), body(&sim, high).unwrap());
            let (x, z) = if near {
                (0.5 * (a.pose.x + b.pose.x), 0.5 * (a.pose.z + b.pose.z))
            } else {
                // Out of reach of both, nearer the higher id.
                (b.pose.x + 6.0 * VOXEL_M, b.pose.z + 4.0 * VOXEL_M)
            };
            let item = place_item(sim.fauna_mut(), bio(BioFood::Fruit, kg), [x, a.pose.y_m, z]).unwrap();
            let store = far_store(&mut sim);
            sim.set_colonist_job(high, take(store, item)).unwrap();
            sim.set_colonist_job(low, take(store, item)).unwrap();
            let total = mass(&sim, &ids);
            assert_eq!(total, kg);

            sim.step();
            assert_eq!(colonist(sim.fauna(), high).unwrap().1.kind, JobKind::Idle, "{label}: the higher id lost and is idle");
            assert_eq!(colonist(sim.fauna(), high).unwrap().2.load, None, "{label}: with empty hands");
            assert_eq!(pass(&mut sim).lost, 1, "{label}: one claim refused");
            if near {
                assert_eq!(colonist(sim.fauna(), low).unwrap().2.load.map(|h| h.stock), Some(bio(BioFood::Fruit, kg)), "{label}: the lower id took it");
                assert!(claims(sim.fauna()).is_empty(), "{label}: the claim went with the item");
            } else {
                assert_eq!(claims(sim.fauna()), vec![(Target::Item(item), low)], "{label}: the lower id holds the claim");
                let mut taken = false;
                for _ in 0..1500 {
                    sim.step();
                    assert_eq!(mass(&sim, &ids), total, "{label}: mass conserved every tick");
                    if colonist(sim.fauna(), low).unwrap().2.load.is_some() {
                        taken = true;
                        break;
                    }
                }
                assert!(taken, "{label}: the claimant walks to the item and takes it");
            }
            assert!(items(sim.fauna()).is_empty(), "{label}: the item is no longer loose");
            assert_eq!(colonist(sim.fauna(), high).unwrap().2.load, None, "{label}: the loser never holds it");
            assert_eq!(mass(&sim, &ids), total, "{label}: exactly the mass there was");
        }
    }
}

// ------------------------------------------------------------------ query order

/// A table component, to move an entity to the end of its table and back (its row, and so the
/// queries' order, changes; nothing of the sim does).
#[derive(Component)]
struct Shuffle;

fn colonist_order(sim: &mut Sim) -> Vec<u64> {
    let world = sim.fauna_mut().ecs_mut();
    let mut q = world.query_filtered::<&AnimalId, bevy_ecs::query::With<cubarium_voxel_colony::Colonist>>();
    q.iter(world).map(|id| id.0).collect()
}

/// **The colonists' query order does not reach the result**: the same world, its lowest-id
/// colonist's entity moved to the end of its archetype (so a higher-id taker of the same item
/// comes first in the query), steps to the same bytes, at one thread and four.
#[test]
fn the_colonists_query_order_does_not_change_the_world() {
    for (threads, overlap) in [(1, false), (4, false), (1, true), (4, true)] {
        let run = |shuffle: bool| {
            let (w, f, ids) = layers(&[(4, 6), (6, 6), (8, 6), (16, 3)], |_, _| {});
            let mut sim = sim_of(w, f, threads, overlap, ScheduleMode::Live);
            for &id in &ids {
                sim.make_colonist(id).unwrap();
            }
            let a = body(&sim, ids[1]).unwrap();
            let item = place_item(sim.fauna_mut(), bio(BioFood::Meat, 0.7), [a.pose.x + 0.1, a.pose.y_m, a.pose.z]).unwrap();
            let store = far_store(&mut sim);
            for &id in &ids[..3] {
                sim.set_colonist_job(id, take(store, item)).unwrap();
            }
            sim.set_colonist_job(ids[3], Job::walk_to(28, 10)).unwrap();
            if shuffle {
                // The lowest id's entity to the end (a swap-remove brings the last forward):
                // a higher-id taker now comes first in the query.
                for &id in &ids[..1] {
                    let e = sim.fauna().ecs().resource::<IdIndex>().get(id).unwrap();
                    sim.fauna_mut().ecs_mut().entity_mut(e).insert(Shuffle).remove::<Shuffle>();
                }
            }
            let order = colonist_order(&mut sim);
            for _ in 0..60 {
                sim.step();
            }
            (order, sim.fauna().save(), format!("{:?}", sim.fauna().view().animals), items(sim.fauna()), claims(sim.fauna()), cubarium_voxel_colony::state(sim.fauna()))
        };
        let (plain, moved) = (run(false), run(true));
        assert_ne!(plain.0, moved.0, "fixture: the query order differs ({:?} / {:?})", plain.0, moved.0);
        assert!(plain.2 == moved.2 && plain.3 == moved.3 && plain.4 == moved.4 && plain.5 == moved.5, "threads {threads} overlap {overlap}: bodies or colony differ");
        assert!(plain.1 == moved.1, "threads {threads} overlap {overlap}: the saves differ");
    }
}

// ------------------------------------------------------------------ saves

/// **A haul and a walk save and load with their colonists**: save → load → step equals step. (Both
/// sides without controllers: the layer's own load, `decode_fauna`, brings none back.)
#[test]
fn save_load_step_with_a_probe_job_equals_step() {
    let (w, f, ids) = layers(&[(4, 6), (10, 6)], |_, _| {});
    let mut sim = sim_of(w, f, 1, false, ScheduleMode::Live);
    for &id in &ids {
        sim.make_colonist(id).unwrap();
    }
    let item = place_item(sim.fauna_mut(), bio(BioFood::Wood, 2.0), [5.0, 0.75, 2.0]).unwrap();
    let store = far_store(&mut sim);
    sim.set_colonist_job(ids[0], take(store, item)).unwrap();
    sim.set_colonist_job(ids[1], Job::walk_to(22, 2)).unwrap();
    for _ in 0..5 {
        sim.step();
    }
    assert!(!claims(sim.fauna()).is_empty(), "fixture: a claim is held when saved");
    let bytes = sim.fauna().save();
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&bytes).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    assert_eq!(colonist(loaded.fauna(), ids[0]), colonist(sim.fauna(), ids[0]), "the job and the carry load back");
    for t in 0..20 {
        sim.step();
        loaded.step();
        assert!(sim.fauna().save() == loaded.fauna().save(), "tick {t}: the loaded world steps as the saved one");
    }
}
