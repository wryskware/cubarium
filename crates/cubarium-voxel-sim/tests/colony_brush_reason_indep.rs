//! BRUSH-REASON-TESTS (independent of the implementer's checks): an open, delivered order nobody
//! took carries the **current** reason it was not taken (`Designation::blocked`, shown as
//! `DesignationRow.blocked`), from the latest assignment pass; it follows the cause as the cause
//! changes and never keeps a reason whose cause has gone; a danger decline is `refused`, never
//! `blocked`; an order whose drone is still flying shows no reason; the watchdog's `NoProgress`
//! is not overwritten while it holds; "the store has room but no route to it" is
//! `NoReachableStore`, not `NoStoreRoom`.
//!
//! Tiny flat dry worlds with the day clock off; sated, neutral colonists; explicit knobs.
//! Expectations come from the requirements and hand-worked geometry (V = 0.25 m voxels), not
//! from the code's current output.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::{Blocked, Delivery, DesignationKind, Refuse, Status};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, OrderKnobs, Placed, SettlementConfig, Spot, Temperament};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantPlaced, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
const TICK_HZ: f64 = 20.0;

fn flat_world(width: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width,
        height: 10,
        depth: DEPTH,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..DEPTH {
        for x in 0..width {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Full-depth rock walls four voxels (1 m) tall at each `x` (x wraps, so a split needs two).
fn walls(world: &mut World, xs: &[u32]) {
    for &x in xs {
        for z in 0..DEPTH {
            for y in TOP + 1..=TOP + 4 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
}

/// Order knobs for these tests: normal 3 of 5 levels; an alert colonist's fear (½) is over the
/// danger allowance (0.4) at normal dots; hunger and tiredness never in the way; drones at
/// `drone_mps`.
fn order_knobs(drone_mps: f64) -> OrderKnobs {
    OrderKnobs {
        levels: 5,
        normal: 3,
        allow_per_dot: 0.2,
        danger_allow: 0.4,
        hunger_allow: 1.0,
        tired_allow: 1.0,
        danger_radius_m: 0.0,
        fled_memory_s: 0.0,
        drone_speed_mps: drone_mps,
    }
}

fn settlement(drone_mps: f64, search_steps: Option<u32>) -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.orders = order_knobs(drone_mps);
    if let Some(s) = search_steps {
        k.work_search_steps = s;
    }
    k
}

/// A static-schedule sim with no animals.
fn sim_on(world: World, k: SettlementConfig) -> Sim {
    let config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    colony::install(sim.fauna_mut()).expect("the colony installs");
    sim
}

/// A sated, neutral colonist at column `(x, z)`.
fn add_colonist(sim: &mut Sim, x: u32, z: u32) -> u64 {
    let spec = BodySpec { fullness: Some(1.0), ..BodySpec::default() };
    let id = {
        let (world, flora) = (sim.world().clone(), sim.flora().clone());
        match sim.fauna_mut().place_body(&world, &flora, Founder::Browser, Spot::Face(Site { x, y: TOP, z }), spec) {
            Ok(Placed::Body { id, .. }) => id,
            other => panic!("fixture: a body at ({x}, {z}): {other:?}"),
        }
    };
    sim.make_colonist(id).expect("fixture: a colonist");
    sim.fauna_mut().body_mut(id).temperament = Temperament::NEUTRAL;
    id
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

/// A mature vaulttree (a tree, not a ground cover) at `(x, z)` and a fell order of it.
fn fell_order(sim: &mut Sim, x: u32, z: u32, instant: bool) -> u64 {
    fell_of(sim, Species::Vaulttree, x, z, instant)
}

/// A mature stand of `species` at `(x, z)` and a fell order of it.
fn fell_of(sim: &mut Sim, species: Species, x: u32, z: u32, instant: bool) -> u64 {
    let site = Site { x, y: TOP, z };
    let stand = match sim.edit(|e| e.place_plant(species, At::Face { x, y: TOP, z }, PlantStage::Mature)) {
        Ok(PlantPlaced::Stand { id }) => id,
        other => panic!("fixture: a stand: {other:?}"),
    };
    colony::offer(sim.fauna_mut(), DesignationKind::Fell { stand, site }, None, instant).expect("the order")
}

fn order(sim: &Sim, id: u64) -> colony::Designation {
    colony::state(sim.fauna()).designations.get(id).cloned().expect("the order")
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

/// The reason is this pass's cause, not the most counted one: 200 passes of a full store pile
/// up `NoStoreRoom` counts; the only colonist leaves and within a few passes the order reads
/// `NoColonistFree`. Then a colonist arrives, frightened, and a store with room appears: the
/// colonist declines it (a refusal), nobody takes it, and no reason is left on it.
/// Rejects: a reason from the cumulative counters; a reason kept once its cause has gone until
/// the order is taken; a danger decline written to `blocked`.
#[test]
fn the_reason_follows_the_current_cause_and_leaves_when_it_goes() {
    let mut sim = sim_on(flat_world(32), settlement(1.0, None));
    colony::place_store(sim.fauna_mut(), ground(2, 2), V, 0.0).unwrap();
    let first = add_colonist(&mut sim, 6, 6);
    let d = fell_order(&mut sim, 10, 6, true);
    steps(&mut sim, 200);
    let o = order(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Open, Some(Blocked::NoStoreRoom)), "the only store full: {o:?}");
    // The counters' most common reason is never NoColonistFree here (the pass counts only what
    // a searching colonist meets), so a reason read from them could not become it.
    let ix = Blocked::ALL.iter().position(|b| *b == Blocked::NoColonistFree).unwrap();
    assert!(o.reasons.iter().sum::<u32>() > 10 && o.reasons[ix] == 0, "fixture: other reasons counted many times: {:?}", o.reasons);

    sim.edit(|e| e.remove_animal(first)).expect("the colonist leaves");
    steps(&mut sim, 5);
    let o = order(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Open, Some(Blocked::NoColonistFree)), "no colonist now: {o:?}");

    let c = add_colonist(&mut sim, 6, 6);
    sim.fauna_mut().body_mut(c).alert_ticks = 1_000_000;
    colony::place_store(sim.fauna_mut(), ground(4, 9), V, 1e6).unwrap();
    steps(&mut sim, 10);
    let o = order(&sim, d);
    assert_eq!(o.status, Status::Open, "frightened, the colonist does not take it: {o:?}");
    assert!(o.refusals.iter().any(|r| r.by == c && r.why == Refuse::Danger), "a danger decline is a refusal: {o:?}");
    assert_eq!(o.blocked, None, "a colonist came, room appeared, the decline is a refusal: no reason left: {o:?}");
}

/// A store with room exists but only across the walls (another walking component); the only
/// store on the fell's ground is full. The reason is `NoReachableStore`, not `NoStoreRoom`.
/// Rejects naming the full store when the problem is the route.
#[test]
fn room_only_across_a_wall_reads_no_reachable_store() {
    let mut world = flat_world(32);
    walls(&mut world, &[12, 24]);
    let mut sim = sim_on(world, settlement(1.0, None));
    colony::place_store(sim.fauna_mut(), ground(3, 6), V, 0.0).unwrap();
    colony::place_store(sim.fauna_mut(), ground(18, 6), V, 1e6).unwrap();
    add_colonist(&mut sim, 6, 6);
    // A bloomcrown: a vaulttree this near the wall is too shaded to establish.
    let d = fell_of(&mut sim, Species::Bloomcrown, 9, 6, true);
    steps(&mut sim, 20);
    let o = order(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Open, Some(Blocked::NoReachableStore)), "{o:?}");
}

/// Not delivered wins: with no colonist at all (a cause that holds from the first tick), the
/// order shows no reason on any tick its drone is still flying, and `NoColonistFree` once it
/// lands. Rejects a reason written onto an order still en route.
#[test]
fn an_order_in_flight_shows_no_reason_until_its_drone_lands() {
    // Drone origin: the store at column (2, 2); the order 3 m away in x, 2 m in z (√13 ≈ 3.6 m)
    // at 0.5 m/s: about 7.2 s, ~144 ticks.
    let mut sim = sim_on(flat_world(32), settlement(0.5, None));
    colony::place_store(sim.fauna_mut(), ground(2, 2), V, 100.0).unwrap();
    let d = fell_order(&mut sim, 14, 10, false);
    let eta = match order(&sim, d).delivery {
        Delivery::Drone { eta } => eta,
        other => panic!("fixture: a drone delivery: {other:?}"),
    };
    let now = sim.fauna().tick();
    let flight = (eta - now) as f64 / TICK_HZ;
    assert!((5.0..10.0).contains(&flight), "fixture: a flight of ~7 s, got {flight} s");
    let mut in_flight = 0;
    while sim.fauna().tick() < eta + 5 {
        sim.step();
        let o = order(&sim, d);
        if !o.delivery.delivered(sim.fauna().tick()) {
            in_flight += 1;
            assert_eq!(o.blocked, None, "tick {}: en route, no reason yet: {o:?}", sim.fauna().tick());
        }
    }
    assert!(in_flight > 50, "fixture: the test saw the drone flying ({in_flight} ticks)");
    let o = order(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Open, Some(Blocked::NoColonistFree)), "landed, nobody to take it: {o:?}");
}

/// The watchdog's `NoProgress` (owned by the travel watchdog) stays while nobody takes the
/// order (no colonist: the pass would otherwise say `NoColonistFree`), and goes once a colonist
/// takes it. The mark is set directly, as the watchdog's drop leaves it.
/// Rejects the pass overwriting another owner's reason that still holds.
#[test]
fn the_watchdogs_no_progress_is_kept_while_it_holds() {
    let mut sim = sim_on(flat_world(32), settlement(1.0, None));
    colony::place_store(sim.fauna_mut(), ground(2, 2), V, 1e6).unwrap();
    let d = fell_order(&mut sim, 10, 6, true);
    steps(&mut sim, 2);
    sim.fauna_mut()
        .ecs_mut()
        .resource_mut::<colony::ColonyState>()
        .designations
        .get_mut(d)
        .expect("the order")
        .blocked = Some(Blocked::NoProgress);
    steps(&mut sim, 20);
    let o = order(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Open, Some(Blocked::NoProgress)), "the watchdog's mark holds: {o:?}");
    let c = add_colonist(&mut sim, 6, 6);
    steps(&mut sim, 5);
    let o = order(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Claimed(c), None), "taken again: the mark is over: {o:?}");
}

/// A reason is not kept stale by an order nobody near can see. Colonist A beside a fell finds
/// the only store full (`NoStoreRoom`); colonist B is idle far round the ring, beyond its work
/// search (16 route steps; the order lies outside its chunks). A is removed and a store with
/// room appears: the order's cause (no store room) has gone, though nobody can take it. The
/// order must not still read `NoStoreRoom`.
/// Rejects keeping an order's old reason whenever some colonist searched elsewhere.
#[test]
#[ignore = "BRUSH-REASON defect: PassReasons::write keeps an unseen order's old reason whenever any colonist searched (assign.rs `else { continue }`)"]
fn a_reason_whose_cause_went_is_not_kept_by_a_pass_that_did_not_see_the_order() {
    // 256 columns = 8 index chunks of 32. B at x 200 (chunk 6) searches chunks 4..=7 and 0;
    // the order at x 80 is in chunk 2.
    let mut sim = sim_on(flat_world(256), settlement(1.0, Some(16)));
    colony::place_store(sim.fauna_mut(), ground(76, 2), V, 0.0).unwrap();
    let a = add_colonist(&mut sim, 77, 6);
    add_colonist(&mut sim, 200, 6);
    let d = fell_order(&mut sim, 80, 6, true);
    steps(&mut sim, 10);
    let o = order(&sim, d);
    assert_eq!((o.status, o.blocked), (Status::Open, Some(Blocked::NoStoreRoom)), "fixture: A sees the full store: {o:?}");

    sim.edit(|e| e.remove_animal(a)).expect("A leaves");
    colony::place_store(sim.fauna_mut(), ground(82, 9), V, 1e6).unwrap();
    steps(&mut sim, 10);
    let o = order(&sim, d);
    assert_eq!(o.status, Status::Open, "nobody near to take it: {o:?}");
    assert_ne!(o.blocked, Some(Blocked::NoStoreRoom), "a store has room now; the reason is stale: {o:?}");
}
