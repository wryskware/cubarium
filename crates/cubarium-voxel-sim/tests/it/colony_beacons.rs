//! BEACONS (ORDERS-SIM-B1), the implementer's checks (an independent test pass follows): a
//! beacon opens its targets nearest its centre within its radius and never more than its crew;
//! a target that appears later is found by a later scan; an order every free colonist refuses
//! is withdrawn so the beacon moves on; its until (a done count, a stored amount) finishes it;
//! it saves and loads by field name. Tiny flat worlds, every knob a check reads set here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::beacons::{BeaconState, Terms, Until, Wait};
use colony::query::BrushKind;
use colony::{DesignationKind, JobKind, Status};
use cubarium_voxel_fauna::{Activity, ActiveWindow, BodySpec, Fauna, FaunaConfig, Founder, Placed, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
const W: u32 = 40;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
/// The stand every fell check uses, made fellable here (a mechanism fixture: small, so stands
/// sit a cell apart).
const STAND: Species = Species::Springturf;
/// The pack predator, by its code identifier.
const HOUND: Founder = Founder::Chorister;
const GRAZER: Founder = Founder::Browser;

fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.beacons.crew = 1;
    k.beacons.scan_s = 0.0;
    k.beacons.stale_s = 1.0;
    k.beacons.skip_s = 1e6;
    k.beacons.gather_sites = 1;
    let o = &mut k.orders;
    o.levels = 5;
    o.normal = 3;
    o.allow_per_dot = 0.5;
    o.danger_allow = 0.25;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = 0.0;
    o.drone_speed_mps = 0.0;
    k
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: TOP, z }
}

/// A flat dry ring `W` × `DEPTH`, day clock off; fellable stands at `stands`; the hound and
/// grazer lineages asleep (no active window), the hound hunting colonists.
fn sim_with(stands: &[(u32, u32)], edit: impl FnOnce(&mut FaunaConfig)) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut cfg = FloraConfig::default();
    cfg.springturf.fellable = true;
    let mut flora = Flora::new(cfg);
    for &(x, z) in stands {
        flora.place_plant(&world, STAND, site(x, z), PlantStage::Mature).expect("fixture: a stand");
    }
    let mut config = FaunaConfig { settlement: knobs(), ..FaunaConfig::default() };
    for f in [HOUND, GRAZER] {
        let p = &mut config.founders[f.index()];
        p.active = Activity::Nocturnal;
        p.active_window = ActiveWindow { before_rise_h: 0.0, after_set_h: 0.0 };
        p.opportunist = false;
    }
    config.founders[HOUND.index()].hunter.as_mut().expect("fixture: the hound hunts").prey[Founder::Colonist.index()] = true;
    config.founders[GRAZER.index()].hunter = None;
    edit(&mut config);
    let mut sim = Sim::new(world, flora, Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

fn stand_at(sim: &Sim, x: u32, z: u32) -> u64 {
    sim.flora().view().stands_on(site(x, z)).iter().find(|s| s.species == STAND).map(|s| s.id).expect("fixture: the stand")
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn colonist(sim: &mut Sim, x: u32) -> u64 {
    sim.spawn_colonist(At::Face { x, y: TOP, z: 6 }, 0.0).expect("a colonist")
}

fn animal(sim: &mut Sim, founder: Founder, x: u32) -> u64 {
    match sim.edit(|e| e.place_animal(founder, At::Face { x, y: TOP, z: 6 }, BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("fixture: {founder:?}: {other:?}"),
    }
}

fn beacon(sim: &mut Sim, kind: BrushKind, x: u32, radius: f64, crew: u32, until: Option<Until>) -> u64 {
    let terms = Terms { kind, at: [x, TOP, 6], radius, crew: Some(crew), until, dots: None };
    colony::beacons::place(sim.fauna_mut(), terms, true).expect("a beacon")
}

/// The stands beacon `id`'s orders not done name to fell, in order of the orders.
fn felled_by(sim: &Sim, id: u64) -> Vec<u64> {
    let s = colony::state(sim.fauna());
    s.designations
        .list
        .iter()
        .filter(|d| d.beacon == Some(id) && d.status != Status::Done)
        .filter_map(|d| match d.kind {
            DesignationKind::Fell { stand, .. } => Some(stand),
            _ => None,
        })
        .collect()
}

fn state_of(sim: &Sim, id: u64) -> BeaconState {
    let s = colony::state(sim.fauna());
    colony::beacons::state_of(&s, s.beacons.get(id).expect("the beacon"), sim.world().tick())
}

fn steps(sim: &mut Sim, n: u32) {
    for _ in 0..n {
        sim.step();
    }
}

fn step_until(sim: &mut Sim, n: u32, mut done: impl FnMut(&Sim) -> bool) -> bool {
    for _ in 0..n {
        sim.step();
        if done(sim) {
            return true;
        }
    }
    false
}

/// **Nearest first, never more than its crew.** Stands at 1, 2, 3 and 4 cells from the centre
/// and one at 6, outside the radius of 5; no colonist takes anything. With a crew of 2 the
/// beacon opens the two nearest and, scan after scan, no more; as each target goes (removed)
/// the next nearest opens; the one outside the radius never does, and with nothing left in
/// reach it waits for that reason.
#[test]
fn a_beacon_grows_outward_nearest_first_and_holds_its_crew() {
    // Centre (10, 6): (11, 6) is 1 away, (10, 8) 2, (13, 6) 3, (10, 10) 4, (16, 6) 6.
    let mut sim = sim_with(&[(11, 6), (10, 8), (13, 6), (10, 10), (16, 6)], |_| {});
    let [a, b, c, d, out] = [(11, 6), (10, 8), (13, 6), (10, 10), (16, 6)].map(|(x, z)| stand_at(&sim, x, z));
    let id = beacon(&mut sim, BrushKind::Fell, 10, 5.0, 2, None);
    steps(&mut sim, 1);
    assert_eq!(felled_by(&sim, id), vec![a, b], "the two nearest");
    steps(&mut sim, 10);
    assert_eq!(felled_by(&sim, id), vec![a, b], "its crew holds over later scans");
    sim.edit(|e| e.remove_plant(a)).unwrap();
    steps(&mut sim, 3);
    assert_eq!(felled_by(&sim, id), vec![b, c], "the next nearest replaces the one gone");
    for s in [b, c] {
        sim.edit(|e| e.remove_plant(s)).unwrap();
    }
    steps(&mut sim, 3);
    assert_eq!(felled_by(&sim, id), vec![d], "the last in reach; the one outside never");
    sim.edit(|e| e.remove_plant(d)).unwrap();
    steps(&mut sim, 3);
    assert!(felled_by(&sim, id).is_empty());
    assert_eq!(state_of(&sim, id), BeaconState::Waiting(Wait::NothingInReach));
    assert!(sim.flora().view().stands.iter().any(|s| s.id == out), "fixture: the far stand stands");
}

/// **A later scan finds what appears.** A beacon with nothing in reach waits; a stand placed
/// within its radius afterwards gets an order on a following scan (scans every 0.5 s).
#[test]
fn a_target_that_appears_later_is_found_by_a_later_scan() {
    let mut sim = sim_with(&[], |c| c.settlement.beacons.scan_s = 0.5);
    let id = beacon(&mut sim, BrushKind::Fell, 10, 4.0, 1, None);
    steps(&mut sim, 2);
    assert_eq!(state_of(&sim, id), BeaconState::Waiting(Wait::NothingInReach));
    let stand = match sim.edit(|e| e.place_plant(STAND, At::Face { x: 12, y: TOP, z: 6 }, PlantStage::Mature)) {
        Ok(cubarium_voxel_flora::PlantPlaced::Stand { id }) => id,
        other => panic!("fixture: a stand: {other:?}"),
    };
    let found = step_until(&mut sim, 40, |s| felled_by(s, id) == vec![stand]);
    assert!(found, "a later scan opened it: {:?}", colony::state(sim.fauna()).beacons);
}

/// **A refusal does not stall it.** A hunt beacon, crew 1: its nearest quarry is a sleeping
/// Veilhound, which the colonist refuses for danger (its fight); after `stale_s` of searching
/// the order is withdrawn and the next quarry, a grazer, is opened — and the colonist hunts it.
#[test]
fn an_order_every_free_colonist_refuses_does_not_stall_the_beacon() {
    let mut sim = sim_with(&[], |c| c.settlement.wood_meat.strike.power = 0.5);
    let me = colonist(&mut sim, 8);
    colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    let hound = animal(&mut sim, HOUND, 11);
    let grazer = animal(&mut sim, GRAZER, 20);
    let id = beacon(&mut sim, BrushKind::Hunt, 8, 15.0, 1, None);
    let order_on = |s: &Sim, a: u64| colony::state(s.fauna()).designations.list.iter().find(|d| d.beacon == Some(id) && d.kind == DesignationKind::Hunt { animal: a } && d.status != Status::Done).map(|d| d.id);
    let refused = step_until(&mut sim, 20, |s| order_on(s, hound).is_some_and(|d| colony::state(s.fauna()).designations.get(d).is_some_and(|d| !d.refusals.is_empty())));
    assert!(refused, "fixture: the hound's order is refused");
    assert_eq!(state_of(&sim, id), BeaconState::Waiting(Wait::AllRefused));
    let moved = step_until(&mut sim, 200, |s| order_on(s, grazer).is_some());
    assert!(moved, "the beacon moved on: {:?}", colony::state(sim.fauna()).beacons);
    assert_eq!(order_on(&sim, hound), None, "the refused order was withdrawn");
    let b = colony::state(sim.fauna()).beacons.get(id).cloned().unwrap();
    assert_eq!(b.withdrawn, 1);
    let hunting = step_until(&mut sim, 20, |s| colony::colonist(s.fauna(), me).is_some_and(|c| c.1.kind == JobKind::Hunt && c.1.designation == order_on(s, grazer)));
    assert!(hunting, "the colonist takes the next");
}

/// **Until a done count.** One colonist, two stands, crew 2, until one order is done: the
/// colonist fells the nearer; the beacon then finishes, its other order (open, untaken) closes,
/// and it says done.
#[test]
fn a_done_count_until_finishes_the_beacon() {
    let mut sim = sim_with(&[(10, 6), (13, 6)], |c| c.settlement.wood_meat.fell_s = 0.2);
    let far = stand_at(&sim, 13, 6);
    colonist(&mut sim, 8);
    colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    let id = beacon(&mut sim, BrushKind::Fell, 9, 6.0, 2, Some(Until::Done(1)));
    let done = step_until(&mut sim, 800, |s| colony::state(s.fauna()).beacons.get(id).is_some_and(|b| b.finished.is_some()));
    let state = colony::state(sim.fauna());
    let b = state.beacons.get(id).unwrap();
    assert!(done, "it finished: {b:?}");
    assert_eq!(b.done, 1);
    assert_eq!(state_of(&sim, id), BeaconState::Done);
    assert!(!state.designations.list.iter().any(|d| d.kind == DesignationKind::Fell { stand: far, site: site(13, 6) } && d.status == Status::Open), "the open order closed");
    steps(&mut sim, 5);
    assert!(felled_by(&sim, id).is_empty(), "a finished beacon opens nothing");
}

/// **Until a stored amount.** A beacon until the stores hold more meat than they do keeps its
/// order; set to what they hold (item units), it finishes at the next boundary and its open
/// order closes.
#[test]
fn a_stored_until_finishes_when_the_stores_hold_it() {
    let mut sim = sim_with(&[(11, 6)], |_| {});
    let store = colony::place_store(sim.fauna_mut(), ground(3, 6), V, 1e6).unwrap();
    colony::provision(sim.fauna_mut(), store, 1, 86_400.0).unwrap();
    let id = beacon(&mut sim, BrushKind::Fell, 10, 3.0, 1, Some(Until::Stored { item: colony::Item::Meat, items: 1e9 }));
    steps(&mut sim, 2);
    assert_eq!(felled_by(&sim, id).len(), 1, "fixture: its order is open");
    let units = sim.fauna().config().settlement.units;
    let held: f64 = colony::state(sim.fauna()).stores.0.iter().flat_map(|s| s.lots.iter()).filter(|h| h.stock.item() == colony::Item::Meat).map(|h| h.stock.items(&units)).sum();
    assert!(held > 0.0, "fixture: meat in store");
    colony::beacons::set(sim.fauna_mut(), id, None, None, Some(Some(Until::Stored { item: colony::Item::Meat, items: held })), None).unwrap();
    steps(&mut sim, 1);
    assert_eq!(state_of(&sim, id), BeaconState::Done);
    assert!(felled_by(&sim, id).is_empty(), "its open order closed");
}

/// **Saved by field name.** A working beacon saved and loaded through the save codecs equals
/// the saved one, and the loaded world goes on with the same orders (none opened twice).
#[test]
fn a_beacon_saves_and_loads_and_keeps_working() {
    let mut sim = sim_with(&[(11, 6), (10, 8), (13, 6)], |_| {});
    let id = beacon(&mut sim, BrushKind::Fell, 10, 5.0, 2, Some(Until::Done(3)));
    steps(&mut sim, 2);
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    let (was, now) = (colony::state(sim.fauna()), colony::state(loaded.fauna()));
    assert_eq!(now.beacons, was.beacons, "the beacons load as saved");
    assert_eq!(now.designations.list, was.designations.list, "its orders load with their beacon");
    steps(&mut loaded, 3);
    assert_eq!(felled_by(&loaded, id), felled_by(&sim, id), "the loaded beacon keeps its orders");
}
