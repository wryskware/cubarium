//! BEACONS-TESTS (ORDERS-SIM-B1), the independent pass: expectations from the beacon spec
//! ("Do" 1–7 of the BEACONS brief), not from the implementation's output. A beacon keeps up to
//! `crew` of its own orders open or taken, opening the eligible target nearest its centre
//! first, measured the short way round the ring's x seam and within a horizontal circle (not a
//! box); an order nobody can take does not hold a crew slot forever; its until finishes it with
//! taken orders left to run; its orders carry its dots; it opens nothing before its drone lands
//! (placed or moved); it saves by field name, and a save without beacons loads with none.
//! Tiny flat worlds, every knob a check reads set here, no default asserted.

use std::collections::BTreeSet;

use colony::beacons::{BeaconState, Terms, Until};
use colony::query::BrushKind;
use colony::{DesignationKind, Status};
use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, SettlementConfig};
use cubarium_voxel_flora::{Flora, FloraConfig, PlantStage, Site, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.25;
/// The ring's circumference in cells (x wraps at 40).
const W: u32 = 40;
const DEPTH: u32 = 12;
const TOP: u32 = 2;
/// A small fellable stand so targets can sit a cell or two apart (fellable set in the fixture).
const STAND: Species = Species::Springturf;
const LEVELS: u8 = 5;
const NORMAL: u8 = 3;

/// Settlement knobs for these tests: no trip margin, no sleep, quick felling; offers that a
/// fed, calm colonist takes at normal dots or above; beacons scanning every boundary, a stale
/// order withdrawn after 1 s of searching and skipped "for ever" (1e6 s), crew 1 unless a test
/// says otherwise; drones instant unless a test sets a speed.
fn knobs() -> SettlementConfig {
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.wood_meat.fell_s = 0.2;
    k.beacons.crew = 1;
    k.beacons.scan_s = 0.0;
    k.beacons.stale_s = 1.0;
    k.beacons.skip_s = 1e6;
    k.beacons.gather_sites = 1;
    let o = &mut k.orders;
    o.levels = LEVELS;
    o.normal = NORMAL;
    o.allow_per_dot = 0.5;
    o.danger_allow = 0.25;
    o.hunger_allow = 1.0;
    o.tired_allow = 1.0;
    o.danger_radius_m = 0.0;
    o.fled_memory_s = 0.0;
    o.drone_speed_mps = 0.0;
    k
}

fn site(x: u32, z: u32) -> Site {
    Site { x, y: TOP, z }
}

fn flat_world() -> World {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 8, depth: DEPTH, voxel_m: V, day, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    world
}

/// Full-depth rock walls 1 m tall at each `x`: two of them split the ring into two walking
/// components.
fn walls(world: &mut World, xs: &[u32]) {
    for &x in xs {
        for z in 0..DEPTH {
            for y in TOP + 1..=TOP + 4 {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
}

/// A static-schedule sim on `world` with mature fellable stands at `stands`, the knobs as
/// `edit` leaves them, and no animals.
fn sim_on(world: World, stands: &[(u32, u32)], edit: impl FnOnce(&mut SettlementConfig)) -> Sim {
    let mut cfg = FloraConfig::default();
    cfg.springturf.fellable = true;
    let mut flora = Flora::new(cfg);
    for &(x, z) in stands {
        flora.place_plant(&world, STAND, site(x, z), PlantStage::Mature).expect("fixture: a stand");
    }
    let mut k = knobs();
    edit(&mut k);
    let config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    let mut sim = Sim::new(world, flora, Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    colony::install(sim.fauna_mut()).expect("the colony installs");
    sim
}

fn stand_at(sim: &Sim, x: u32, z: u32) -> u64 {
    sim.flora().view().stands_on(site(x, z)).iter().find(|s| s.species == STAND).map(|s| s.id).expect("fixture: the stand")
}

fn standing(sim: &Sim, id: u64) -> bool {
    sim.flora().view().stands.iter().any(|s| s.id == id)
}

fn ground(x: u32, z: u32) -> [f64; 3] {
    [(f64::from(x) + 0.5) * V, f64::from(TOP + 1) * V, (f64::from(z) + 0.5) * V]
}

fn store(sim: &mut Sim, x: u32, z: u32) -> u64 {
    colony::place_store(sim.fauna_mut(), ground(x, z), V, 1e6).expect("fixture: a store")
}

fn colonist(sim: &mut Sim, x: u32, z: u32) -> u64 {
    sim.spawn_colonist(At::Face { x, y: TOP, z }, 0.0).expect("fixture: a colonist")
}

fn fell_beacon(sim: &mut Sim, at: (u32, u32), radius: f64, crew: u32, until: Option<Until>, dots: Option<u8>, instant: bool) -> u64 {
    let terms = Terms { kind: BrushKind::Fell, at: [at.0, TOP, at.1], radius, crew: Some(crew), until, dots };
    colony::beacons::place(sim.fauna_mut(), terms, instant).expect("a beacon")
}

/// Beacon `id`'s orders not done (open or taken), rising id: `(order id, stand, status)`.
fn live(sim: &Sim, id: u64) -> Vec<(u64, u64, Status)> {
    colony::state(sim.fauna())
        .designations
        .list
        .iter()
        .filter(|d| d.beacon == Some(id) && d.status != Status::Done)
        .map(|d| match d.kind {
            DesignationKind::Fell { stand, .. } => (d.id, stand, d.status),
            ref k => panic!("a fell beacon opened {k:?}"),
        })
        .collect()
}

fn live_stands(sim: &Sim, id: u64) -> Vec<u64> {
    live(sim, id).into_iter().map(|o| o.1).collect()
}

fn beacon(sim: &Sim, id: u64) -> colony::beacons::Beacon {
    colony::state(sim.fauna()).beacons.get(id).cloned().expect("the beacon")
}

fn state_of(sim: &Sim, id: u64) -> BeaconState {
    let s = colony::state(sim.fauna());
    colony::beacons::state_of(&s, s.beacons.get(id).expect("the beacon"), sim.world().tick())
}

fn job_of(sim: &Sim, colonist: u64) -> Option<u64> {
    colony::colonist(sim.fauna(), colonist).and_then(|c| c.1.designation)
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

/// Every live order of every beacon names a different stand, and no beacon has more live
/// orders than its crew: the invariants every step of a working beacon keeps.
fn assert_crew_and_no_double(sim: &Sim, id: u64, when: &str) {
    let crew = beacon(sim, id).crew as usize;
    let l = live(sim, id);
    assert!(l.len() <= crew, "{when}: {} live orders for a crew of {crew}: {l:?}", l.len());
    let all: Vec<u64> = colony::state(sim.fauna())
        .designations
        .list
        .iter()
        .filter(|d| d.status != Status::Done)
        .filter_map(|d| match d.kind {
            DesignationKind::Fell { stand, .. } => Some(stand),
            _ => None,
        })
        .collect();
    let set: BTreeSet<u64> = all.iter().copied().collect();
    assert_eq!(set.len(), all.len(), "{when}: a stand named by two live orders: {all:?}");
}

// ------------------------------------------------------------------------- nearest first

/// **Nearest first, the short way round the seam, inside a circle.** Centre (2, 6) on a ring 40
/// wide, radius 5.5, crew 1, nobody working. Hand-worked distances (dx wrapped, dz plain):
/// (39, 7) √10 ≈ 3.16 across the seam; (6, 6) 4; (37, 8) √29 ≈ 5.39 across the seam; outside:
/// (6, 10) √32 ≈ 5.66 (inside the 5.5 box, outside the circle), (8, 6) 6 and (36, 6) 6 across
/// the seam. As each opened target is removed the next nearest opens, in that order; the three
/// outside are never opened. Rejects: an unwrapped dx (the seam stands look 35–37 away), a
/// square window, ranking by id or by x.
#[test]
fn nearest_first_is_measured_across_the_x_seam_and_only_inside_the_radius() {
    let inside = [(39, 7), (6, 6), (37, 8)];
    let outside = [(6, 10), (8, 6), (36, 6)];
    let all: Vec<(u32, u32)> = inside.iter().chain(outside.iter()).copied().collect();
    let mut sim = sim_on(flat_world(), &all, |_| {});
    let want: Vec<u64> = inside.iter().map(|&(x, z)| stand_at(&sim, x, z)).collect();
    let never: Vec<u64> = outside.iter().map(|&(x, z)| stand_at(&sim, x, z)).collect();
    let id = fell_beacon(&mut sim, (2, 6), 5.5, 1, None, None, true);
    let mut opened = Vec::new();
    for (k, &next) in want.iter().enumerate() {
        let found = step_until(&mut sim, 5, |s| live_stands(s, id) == vec![next]);
        assert!(found, "step {k}: the next nearest {next} opens; live {:?}, wanted in order {want:?}", live_stands(&sim, id));
        opened.push(next);
        sim.edit(|e| e.remove_plant(next)).expect("remove the opened target");
    }
    steps(&mut sim, 5);
    assert!(live_stands(&sim, id).is_empty(), "nothing in reach is left: {:?}", live_stands(&sim, id));
    let named: BTreeSet<u64> = colony::state(sim.fauna())
        .designations
        .list
        .iter()
        .filter_map(|d| match d.kind {
            DesignationKind::Fell { stand, .. } => Some(stand),
            _ => None,
        })
        .collect();
    for n in &never {
        assert!(!named.contains(n), "stand {n} outside the radius got an order");
        assert!(standing(&sim, *n), "fixture: {n} still stands");
    }
}

// ------------------------------------------------------------------------------ the crew

/// **The crew is never exceeded while work goes on.** Two colonists, eight stands within the
/// radius, crew 2: every step, the beacon has at most 2 live orders and no stand is named
/// twice; the work progresses (the done count rises and that many stands are gone).
#[test]
fn the_crew_is_never_exceeded_over_many_boundaries_of_real_work() {
    let stands = [(10, 4), (11, 7), (13, 5), (9, 9), (14, 8), (7, 5), (12, 2), (15, 6)];
    let mut sim = sim_on(flat_world(), &stands, |_| {});
    let ids: Vec<u64> = stands.iter().map(|&(x, z)| stand_at(&sim, x, z)).collect();
    store(&mut sim, 5, 6);
    colonist(&mut sim, 8, 6);
    colonist(&mut sim, 12, 6);
    let id = fell_beacon(&mut sim, (11, 6), 6.0, 2, None, None, true);
    let mut most = 0;
    for t in 0..400 {
        sim.step();
        assert_crew_and_no_double(&sim, id, &format!("step {t}"));
        most = most.max(live(&sim, id).len());
    }
    let b = beacon(&sim, id);
    let gone = ids.iter().filter(|&&s| !standing(&sim, s)).count();
    assert_eq!(most, 2, "fixture: the crew was filled at some point");
    assert!(b.done >= 2, "the work progressed: {b:?}");
    assert_eq!(gone, b.done as usize, "each done order felled one stand: {b:?}");
}

/// **A lowered crew is a cap, not just a stop to opening.** Three stands, crew 3, nobody to
/// take them: three open. `set` crew 1: from the next boundary on it keeps at most one of its
/// orders open (open untaken ones are free to close, as an until's do).
#[test]
fn lowering_the_crew_leaves_no_more_open_orders_than_the_new_crew() {
    let mut sim = sim_on(flat_world(), &[(11, 6), (13, 6), (10, 8)], |_| {});
    let id = fell_beacon(&mut sim, (11, 6), 4.0, 3, None, None, true);
    steps(&mut sim, 2);
    assert_eq!(live(&sim, id).len(), 3, "fixture: three open");
    colony::beacons::set(sim.fauna_mut(), id, None, Some(1), None, None).unwrap();
    steps(&mut sim, 3);
    let l = live(&sim, id);
    assert!(l.len() <= 1, "crew 1 but {} of its orders still open: {l:?}", l.len());
}

/// **Shrinking the radius leaves no open order outside it.** Stands 0, 2 and 2.24 cells from the
/// centre, crew 3: three open. Radius set to 1.5: only the stand on the centre is in reach, so at
/// most one order stays open. Rejects a `set` that keeps orders the new radius excludes.
#[test]
fn shrinking_the_radius_leaves_no_open_order_outside_it() {
    let mut sim = sim_on(flat_world(), &[(11, 6), (13, 6), (10, 8)], |_| {});
    let id = fell_beacon(&mut sim, (11, 6), 4.0, 3, None, None, true);
    steps(&mut sim, 2);
    assert_eq!(live(&sim, id).len(), 3, "fixture: three open");
    colony::beacons::set(sim.fauna_mut(), id, Some(1.5), None, None, None).unwrap();
    steps(&mut sim, 3);
    let l = live(&sim, id);
    assert!(l.len() <= 1, "one stand within 1.5 but {} of its orders open: {l:?}", l.len());
}

// --------------------------------------------------------------------------------- dots

/// **Its orders carry its dots, and a re-set reaches open, taken and later orders.** Placed at
/// 4 dots (normal is 3), its orders read 4. One colonist takes one; set to 5: the beacon, its
/// open and its taken order read 5, and the order it opens after the colonist's fell reads 5
/// too. Rejects: orders at normal dots, a re-set that skips taken orders, or one that changes
/// the orders but not what the beacon opens next.
#[test]
fn its_orders_carry_its_dots_and_a_reset_reaches_taken_and_later_orders() {
    let mut sim = sim_on(flat_world(), &[(10, 6), (13, 6), (9, 9)], |_| {});
    store(&mut sim, 4, 6);
    let me = colonist(&mut sim, 9, 6);
    let id = fell_beacon(&mut sim, (10, 6), 5.0, 2, None, Some(NORMAL + 1), true);
    steps(&mut sim, 1);
    let dots = |s: &Sim| -> Vec<u8> {
        let st = colony::state(s.fauna());
        live(s, id).iter().map(|o| st.designations.get(o.0).unwrap().priority).collect()
    };
    assert_eq!(live(&sim, id).len(), 2, "fixture: two open");
    assert_eq!(dots(&sim), vec![NORMAL + 1; 2], "placed dots, not normal");
    let taken = step_until(&mut sim, 40, |s| live(s, id).iter().any(|o| o.2 == Status::Claimed(me)));
    assert!(taken, "fixture: the colonist takes one: {:?}", live(&sim, id));
    let first = live(&sim, id);
    colony::beacons::set(sim.fauna_mut(), id, None, None, None, Some(LEVELS)).unwrap();
    assert_eq!(beacon(&sim, id).priority, LEVELS);
    assert_eq!(dots(&sim), vec![LEVELS; 2], "open and taken orders take the new dots: {first:?}");
    let before: BTreeSet<u64> = first.iter().map(|o| o.0).collect();
    let newer = step_until(&mut sim, 300, |s| live(s, id).iter().any(|o| !before.contains(&o.0)));
    assert!(newer, "fixture: a later order opens after a fell: {:?}", beacon(&sim, id));
    let st = colony::state(sim.fauna());
    for o in live(&sim, id).iter().filter(|o| !before.contains(&o.0)) {
        assert_eq!(st.designations.get(o.0).unwrap().priority, LEVELS, "a later order carries the re-set dots");
    }
}

// --------------------------------------------------------------------------------- until

/// **A done-count until finishes it, the taken order runs on.** Centre (10, 6), crew 2, until
/// one order is done; stands at (11, 6) (1 from the centre), (16, 6) (6) and (20, 6) (10).
/// Colonist A at (10, 6) takes the near stand; colonist B at (2, 6) is left the (16, 6) one, a
/// long walk. When A's fell is done the beacon finishes: the order B holds stays taken by B and
/// is carried to its end (the stand felled, the order done), and the third stand, still in
/// reach, is never opened.
#[test]
fn a_done_until_finishes_the_beacon_and_leaves_the_taken_order_running() {
    let mut sim = sim_on(flat_world(), &[(11, 6), (16, 6), (20, 6)], |_| {});
    let [near, mid, far] = [(11, 6), (16, 6), (20, 6)].map(|(x, z)| stand_at(&sim, x, z));
    store(&mut sim, 6, 9);
    let _a = colonist(&mut sim, 10, 6);
    let b = colonist(&mut sim, 2, 6);
    let id = fell_beacon(&mut sim, (10, 6), 11.0, 2, Some(Until::Done(1)), None, true);
    steps(&mut sim, 1);
    assert_eq!(live_stands(&sim, id), vec![near, mid], "fixture: the two nearest open");
    let finished = step_until(&mut sim, 300, |s| beacon(s, id).finished.is_some());
    assert!(finished, "the until was met: {:?}", beacon(&sim, id));
    assert!(!standing(&sim, near), "fixture: the near stand was the one felled");
    let l = live(&sim, id);
    assert_eq!(l.len(), 1, "only the taken order is left: {l:?}");
    assert_eq!((l[0].1, l[0].2), (mid, Status::Claimed(b)), "B still holds its order");
    assert_eq!(job_of(&sim, b), Some(l[0].0), "B is still on it");
    assert_eq!(state_of(&sim, id), BeaconState::Done);
    let held = l[0].0;
    let ended = step_until(&mut sim, 300, |s| colony::state(s.fauna()).designations.get(held).is_some_and(|d| d.status == Status::Done));
    assert!(ended, "the taken order ran to its end: {:?}", colony::state(sim.fauna()).designations.get(held));
    assert!(!standing(&sim, mid), "its stand was felled");
    steps(&mut sim, 10);
    assert!(live(&sim, id).is_empty(), "a finished beacon opens nothing more");
    assert!(standing(&sim, far) && !colony::state(sim.fauna()).designations.list.iter().any(|d| matches!(d.kind, DesignationKind::Fell { stand, .. } if stand == far)), "the stand still in reach was never opened");
}

// ------------------------------------------------------------------------------ no stall

/// **An order nobody can take does not hold the crew slot.** Rock walls at x = 14 and x = 30
/// split the ring; the colonist and the store are on the west side. Centre (15, 6), radius 8,
/// crew 1: the nearest target, (20, 6) at 5, is across the wall from the colonist; the next,
/// (8, 9) at √58 ≈ 7.6, is on the colonist's side (stands kept 6 cells off the walls, out of
/// their shade). The unreachable order is withdrawn, the reachable one
/// opens, the colonist takes it and fells it, and the withdrawn one is not reopened while
/// skipped.
#[test]
fn an_unreachable_nearest_target_does_not_block_a_reachable_second_one() {
    let mut world = flat_world();
    walls(&mut world, &[14, 30]);
    let mut sim = sim_on(world, &[(20, 6), (8, 9)], |_| {});
    let [across, here] = [(20, 6), (8, 9)].map(|(x, z)| stand_at(&sim, x, z));
    store(&mut sim, 4, 6);
    let me = colonist(&mut sim, 10, 6);
    let id = fell_beacon(&mut sim, (15, 6), 8.0, 1, None, None, true);
    steps(&mut sim, 1);
    assert_eq!(live_stands(&sim, id), vec![across], "fixture: the nearest, across the wall, opens first");
    let moved = step_until(&mut sim, 300, |s| live(s, id).iter().any(|o| o.1 == here && o.2 == Status::Claimed(me)));
    assert!(moved, "the beacon moved on and the colonist took the reachable target: {:?}", beacon(&sim, id));
    assert!(!live_stands(&sim, id).contains(&across), "the unreachable order no longer holds a slot");
    let felled = step_until(&mut sim, 300, |s| !standing(s, here));
    assert!(felled, "the reachable stand was felled");
    for _ in 0..40 {
        sim.step();
        assert!(!live_stands(&sim, id).contains(&across), "a withdrawn target is skipped, not reopened");
    }
    assert!(standing(&sim, across), "fixture: the unreachable stand stands");
}

// ------------------------------------------------------------------------------ delivery

/// **Nothing before the drone lands, placed or moved.** Drones at 1 m/s from the store at
/// (3, 6). A beacon placed at (20, 6) (about 4.25 m off) opens nothing while its drone flies
/// and its nearest stand once it lands. Moved (by drone) to (32, 6): its open order closes at
/// once, it opens nothing while the new drone flies, then only round the new centre.
#[test]
fn a_beacon_opens_nothing_before_its_drone_lands_placed_or_moved() {
    let mut sim = sim_on(flat_world(), &[(21, 6), (33, 6)], |k| k.orders.drone_speed_mps = 1.0);
    let [old, new] = [(21, 6), (33, 6)].map(|(x, z)| stand_at(&sim, x, z));
    store(&mut sim, 3, 6);
    let id = fell_beacon(&mut sim, (20, 6), 3.0, 1, None, None, false);
    let eta = |s: &Sim| match beacon(s, id).delivery {
        colony::Delivery::Drone { eta } => eta,
        d => panic!("fixture: flown by drone: {d:?}"),
    };
    let first = eta(&sim);
    assert!(first > sim.world().tick() + 40, "fixture: a flight of some seconds (eta {first})");
    // The boundary's tick and the world's may differ by one: hold to one tick before the eta.
    while sim.world().tick() + 1 < first {
        assert!(live(&sim, id).is_empty(), "tick {}: an order before the eta {first}", sim.world().tick());
        assert_eq!(state_of(&sim, id), BeaconState::NotDelivered);
        sim.step();
    }
    steps(&mut sim, 3);
    assert_eq!(live_stands(&sim, id), vec![old], "it opens on arrival");
    colony::beacons::move_to(sim.fauna_mut(), id, [32, TOP, 6], false).unwrap();
    assert!(live(&sim, id).is_empty(), "its open order in the old place closes at the move");
    let second = eta(&sim);
    assert!(second > sim.world().tick() + 40, "fixture: a second flight of some seconds (eta {second})");
    while sim.world().tick() + 1 < second {
        assert!(live(&sim, id).is_empty(), "tick {}: an order before the new eta {second}: {:?}", sim.world().tick(), live(&sim, id));
        assert_eq!(state_of(&sim, id), BeaconState::NotDelivered);
        sim.step();
    }
    steps(&mut sim, 3);
    assert_eq!(live_stands(&sim, id), vec![new], "only round the new centre");
}

// ---------------------------------------------------------------------------------- saves

fn reload(sim: &Sim) -> Sim {
    let world = World::load(&sim.world().save()).expect("the world loads");
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    loaded
}

/// **Saved mid-work, it carries on.** Three stands, crew 2, until three orders are done; one
/// colonist. Saved once a fell is done and the colonist holds the next order, the loaded world
/// keeps that order taken by the same colonist, never names a stand twice or exceeds the crew,
/// and finishes with all three felled and done = 3. Rejects a done count, an order list or a
/// taken order lost on load (with one done forgotten, only two stands are left to reach 3).
#[test]
fn a_beacon_saved_mid_work_carries_on_after_load() {
    let stands = [(10, 6), (12, 7), (9, 9)];
    let mut sim = sim_on(flat_world(), &stands, |_| {});
    let ids: Vec<u64> = stands.iter().map(|&(x, z)| stand_at(&sim, x, z)).collect();
    store(&mut sim, 5, 6);
    let me = colonist(&mut sim, 8, 6);
    let id = fell_beacon(&mut sim, (10, 6), 5.0, 2, Some(Until::Done(3)), None, true);
    let mid = step_until(&mut sim, 300, |s| beacon(s, id).done >= 1 && live(s, id).iter().any(|o| o.2 == Status::Claimed(me)));
    assert!(mid, "fixture: one done and one taken: {:?}", beacon(&sim, id));
    assert_eq!(beacon(&sim, id).done, 1, "fixture: saved after exactly one");
    let held = live(&sim, id).into_iter().find(|o| o.2 == Status::Claimed(me)).unwrap();
    let mut loaded = reload(&sim);
    assert_eq!(beacon(&loaded, id).done, 1, "the done count loads");
    assert!(live(&loaded, id).contains(&held), "the taken order loads taken: {:?}", live(&loaded, id));
    assert_eq!(job_of(&loaded, me), Some(held.0), "by the same colonist");
    let finished = step_until(&mut loaded, 400, |s| {
        assert_crew_and_no_double(s, id, "after load");
        beacon(s, id).finished.is_some()
    });
    let b = beacon(&loaded, id);
    assert!(finished, "it finishes after load: {b:?}");
    assert_eq!(b.done, 3);
    assert!(ids.iter().all(|&s| !standing(&loaded, s)), "all three felled");
}

/// The fauna save `bytes` with the top-level `key` dropped from its colony extension's map (an
/// older save's layout: a field added later is simply absent).
fn without_colony_key(fauna: &Fauna, key: &str) -> Vec<u8> {
    use cubarium_voxel::statecodec::decode_prefix;
    let bytes = fauna.save();
    let core = fauna.save_core_only();
    assert!(bytes.starts_with(&core), "fixture: a save is the core and a trailer");
    let mut exts = cubarium_voxel_fauna::read_trailer(&bytes[core.len()..]).expect("fixture: one trailer");
    let ext = exts.iter_mut().find(|e| e.0 == colony::SAVE_NAME).expect("fixture: the colony extension");
    let p = &ext.1;
    // A MessagePack map header: fixmap, map16 or map32.
    let (len, body) = match p[0] {
        b @ 0x80..=0x8f => (usize::from(b & 0x0f), &p[1..]),
        0xde => (usize::from(u16::from_be_bytes([p[1], p[2]])), &p[3..]),
        0xdf => (u32::from_be_bytes([p[1], p[2], p[3], p[4]]) as usize, &p[5..]),
        b => panic!("fixture: the colony payload is a map, not {b:#x}"),
    };
    let mut rest = body;
    let mut kept = Vec::new();
    let mut dropped = false;
    for _ in 0..len {
        let start = rest;
        let (k, after_key): (String, _) = decode_prefix(rest).expect("a key");
        let (_, after_value): (serde::de::IgnoredAny, _) = decode_prefix(after_key).expect("a value");
        if k == key {
            dropped = true;
        } else {
            kept.extend_from_slice(&start[..start.len() - after_value.len()]);
        }
        rest = after_value;
    }
    assert!(dropped, "fixture: the payload had {key:?}");
    let n = len - 1;
    let mut out = Vec::new();
    if n < 16 {
        out.push(0x80 | n as u8);
    } else {
        out.push(0xde);
        out.extend_from_slice(&(n as u16).to_be_bytes());
    }
    out.extend_from_slice(&kept);
    out.extend_from_slice(rest);
    ext.1 = out;
    let mut file = core;
    file.extend(cubarium_voxel_fauna::trailer(&exts));
    file
}

/// **A save without beacons loads with none.** A colony with a store and an order but no
/// beacon, its save stripped of the `beacons` field: it loads, has no beacon, keeps its order,
/// and a beacon placed afterwards works (opens its nearest target).
#[test]
fn a_save_without_beacons_loads_with_none() {
    let mut sim = sim_on(flat_world(), &[(10, 6), (20, 6)], |_| {});
    store(&mut sim, 5, 6);
    let near = stand_at(&sim, 20, 6);
    let other = stand_at(&sim, 10, 6);
    let order = colony::offer(sim.fauna_mut(), DesignationKind::Fell { stand: other, site: site(10, 6) }, None, true).unwrap();
    steps(&mut sim, 1);
    let bytes = without_colony_key(sim.fauna(), "beacons");
    let fauna = cubarium_voxel_sim::saved::decode_fauna(&bytes).expect("a save without beacons loads");
    let st = colony::state(&fauna);
    assert!(st.beacons.0.is_empty(), "with none");
    assert!(st.designations.get(order).is_some(), "its other state loads");
    let world = World::load(&sim.world().save()).unwrap();
    let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).unwrap();
    let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    loaded.set_mode(ScheduleMode::Static);
    let id = fell_beacon(&mut loaded, (21, 6), 3.0, 1, None, None, true);
    steps(&mut loaded, 1);
    assert_eq!(live_stands(&loaded, id), vec![near], "a beacon placed after the load works");
}
