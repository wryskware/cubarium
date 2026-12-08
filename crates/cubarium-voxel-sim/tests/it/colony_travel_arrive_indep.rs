//! TRAVEL-ARRIVE-TESTS: the independent test pass on the one arrival rule and the travel
//! watchdog (requirements 2026-10-22). Expectations come from the requirements, not from the
//! implementation's output:
//! - a travel has arrived once the body stands within `reach_m` of its spot (a dig cell: not on
//!   it; a fill cell: clear of it), so a dig or a build inside reach is worked where the
//!   colonist stands;
//! - a travel whose route distance to its goal does not fall by `travel_progress_steps` within
//!   `travel_progress_s` is dropped (`NoProgress`): its claims and reservations go, its work
//!   opens for others, and that colonist leaves that target for `travel_shun_s`, then may take
//!   it again; a hunt is never dropped by it; a job bouncing between work and travel on one
//!   target is dropped too;
//! - a drop never loses or duplicates what the hands carry, and a dropped carrier is not sent
//!   straight back at the target it was dropped from; a dropped haul's mark lasts the shun.
//!
//! **"Held"**: a body the motor can't move along its route. Between ticks the test sets the
//! colonist back on the same face (`move_animal`, which keeps its state and job), so its route
//! distance never falls whatever the plan steers. The watchdog's knobs are then ordinary ones
//! (1 step within 1 s); the travel it watches is real. Tiny flat worlds at 0.125 m voxels; every
//! knob that matters is set here.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{
    blueprints, jobs::dig, jobs::hunt, BioFood, Blocked, BuildingKind, Dest, Holdings, Job, JobKind, Phase, SiteCell, Status, Stock, Target,
};
use cubarium_voxel_fauna::{BodySpec, Fauna, FaunaConfig, Founder, Placed};
use cubarium_voxel_flora::{Flora, FloraConfig, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
const W: u32 = 64;
const D: u32 = 24;
/// The floor's support face: rock below, soil on top.
const FLOOR: u32 = 3;
const Z: u32 = 12;

fn world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 20,
        depth: D,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..D {
        for x in 0..W {
            for y in 1..=FLOOR {
                let m = if y == FLOOR { Material::Soil } else { Material::Rock };
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
            }
        }
    }
    world
}

/// Short work times; the watchdog at one route step within one second; a long shun.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 0.05;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.build_s = 0.1;
    s.dig.walls.stone.work_s_per_unit = 0.1;
    s.blocked_after_s = 1000.0;
    s.travel_progress_s = 1.0;
    s.travel_progress_steps = 1;
    s.travel_shun_s = 100.0;
    c
}

fn sim(config: FaunaConfig) -> Sim {
    Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn face(x: u32) -> At {
    At::Face { x, y: FLOOR, z: Z }
}

fn pose(sim: &Sim, id: u64) -> cubarium_voxel_fauna::Animal {
    *sim.fauna().view().animals.iter().find(|a| a.id == id).expect("alive")
}

fn job(sim: &Sim, id: u64) -> Job {
    cubarium_voxel_colony::colonist(sim.fauna(), id).expect("a colonist").1
}

/// The motor can't follow the route: back on face `x` before the tick.
fn hold(sim: &mut Sim, id: u64, x: u32) {
    sim.edit(|e| e.move_animal(id, face(x))).expect("set back on its face");
}

fn ticks(s: f64) -> u32 {
    cubarium_voxel_colony::ticks(s) as u32
}

fn solid(sim: &Sim, c: [u32; 3]) -> bool {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2]).is_solid()
}

fn holds(sim: &Sim, id: u64) -> (Vec<Target>, bool) {
    let claims = cubarium_voxel_colony::claims(sim.fauna()).into_iter().filter(|(_, by)| *by == id).map(|(t, _)| t).collect();
    let reserved = cubarium_voxel_colony::state(sim.fauna()).reservations.0.contains_key(&id);
    (claims, reserved)
}

fn holdings(sim: &Sim) -> Holdings {
    cubarium_voxel_colony::holdings(sim.fauna(), &FloraConfig::default())
}

/// Exactly the same stock, every kind: organic, mineral, energy, cells by material, water.
fn same(a: &Holdings, b: &Holdings) -> bool {
    let close = |x: f64, y: f64| (x - y).abs() <= 1e-12 * x.abs().max(y.abs()).max(1.0);
    close(a.taken.organic, b.taken.organic) && close(a.taken.mineral, b.taken.mineral) && close(a.taken.energy, b.taken.energy) && a.cells == b.cells && close(a.m3, b.m3)
}

/// Steps (holding `held` on its face first, if any) until `done`, at most `max` ticks: the tick count.
fn run(sim: &mut Sim, max: u32, held: Option<(u64, u32)>, mut done: impl FnMut(&Sim) -> bool) -> Option<u32> {
    for k in 1..=max {
        if let Some((id, x)) = held {
            hold(sim, id, x);
        }
        sim.step();
        if done(sim) {
            return Some(k);
        }
    }
    None
}

// ---------------------------------------------------------------- one arrival rule

/// How far (voxels) the colonist has walked when the work step of `kind` begins (work progress
/// counted, or its op asked), and its support face then.
fn walked_before_work(sim: &mut Sim, id: u64, kind: JobKind) -> (f64, [u32; 3]) {
    let start = pose(sim, id).pose;
    let began = run(sim, 400, None, |s| {
        let j = job(s, id);
        j.kind == kind && matches!(j.phase, Phase::Work | Phase::Await)
    });
    assert!(began.is_some(), "the {kind:?} work began");
    let b = pose(sim, id);
    ((b.pose.x - start.x).hypot(b.pose.z - start.z) / V, [b.site.x, b.site.y, b.site.z])
}

/// **A dig within reach is worked where the colonist stands, and succeeds from there.** With
/// `reach_m` 1 m, the colonist stands 6 voxels (0.75 m) from a floor cell it may dig. A travel
/// held to the dig's standing face (next to the cell) would walk some 5 voxels first; within
/// reach, not on the cell, it has arrived. Rejects: an arrival only on the exact standing face.
#[test]
fn a_dig_within_reach_is_worked_where_the_colonist_stands() {
    let mut config = config();
    config.settlement.reach_m = 1.0;
    let mut sim = sim(config);
    let id = sim.spawn_colonist(face(6), 0.0).expect("a colonist");
    let cell = [12, FLOOR, Z];
    dig::designate_dig(sim.fauna_mut(), vec![cell]).unwrap();
    let (walked, site) = walked_before_work(&mut sim, id, JobKind::Dig);
    assert!(walked < 1.5, "worked from where it stood: walked {walked:.2} voxels");
    assert_ne!(site, cell, "never worked standing on the cell");
    assert!(run(&mut sim, 200, None, |s| !solid(s, cell)).is_some(), "the dig succeeded from where it arrived");
}

/// **A build within reach is worked where the colonist stands, and the cell is built.** A
/// one-cell blueprint (needing no stock) 6 voxels off with `reach_m` 1 m: the colonist is clear
/// of the cell and within reach, so it builds without walking to the cell's standing face (the
/// one held to half a voxel of that face before). Rejects: the exact-face arrival for a fill.
#[test]
fn a_build_within_reach_is_worked_where_the_colonist_stands() {
    let mut config = config();
    config.settlement.reach_m = 1.0;
    let mut sim = sim(config);
    let id = sim.spawn_colonist(face(6), 0.0).expect("a colonist");
    let cell = [12, FLOOR + 1, Z];
    let bp = blueprints::Blueprint {
        kind: BuildingKind::Shelter,
        origin: [13, FLOOR, Z],
        cells: vec![SiteCell { cell, material: Material::StoneWall, need: None, stock: None, built: false, wear: 0.0, worn: false }],
        at: [13.5 * V, f64::from(FLOOR + 1) * V, (f64::from(Z) + 0.5) * V],
        dig: Vec::new(),
    };
    blueprints::place(sim.fauna_mut(), bp).unwrap();
    let (walked, _) = walked_before_work(&mut sim, id, JobKind::Build);
    assert!(walked < 1.5, "worked from where it stood: walked {walked:.2} voxels");
    assert!(run(&mut sim, 200, None, |s| solid(s, cell)).is_some(), "the build succeeded from where it arrived");
}

// ---------------------------------------------------------------- the watchdog

/// **Two colonists race for one dig; the one whose motor can't follow is dropped, and the other
/// takes it and digs it.** Whoever takes the dig is held on its face: within the watchdog's
/// second (not before it) it is idle with `NoProgress`, holding no claim and no reservation, the
/// designation no longer its own. The other, free, takes it within a few ticks, walks there
/// (progress, never dropped) and digs it; the dropped one never takes it back.
#[test]
fn a_held_travel_is_dropped_and_its_dig_taken_by_the_other_colonist() {
    let mut sim = sim(config());
    let a = sim.spawn_colonist(face(8), 0.0).expect("a colonist");
    let b = sim.spawn_colonist(face(4), 0.0).expect("a colonist");
    let cell = [40, FLOOR, Z];
    let d = dig::designate_dig(sim.fauna_mut(), vec![cell]).unwrap();
    run(&mut sim, 40, None, |s| job(s, a).kind == JobKind::Dig || job(s, b).kind == JobKind::Dig).expect("the dig taken");
    let (held, other) = if job(&sim, a).kind == JobKind::Dig { (a, b) } else { (b, a) };
    let at = pose(&sim, held).site.x;
    let window = ticks(1.0);
    let dropped = run(&mut sim, window + 10, Some((held, at)), |s| job(s, held).kind == JobKind::Idle).expect("dropped within the watchdog's time");
    assert!(dropped + 2 >= window, "not before its time: {dropped} ticks of {window}");
    assert_eq!(job(&sim, held).blocked, Some(Blocked::NoProgress));
    assert_eq!(holds(&sim, held), (vec![], false), "its claims and reservation released");
    let st = cubarium_voxel_colony::state(sim.fauna()).designations.get(d).expect("listed").status;
    assert_ne!(st, Status::Claimed(held), "the designation is not the dropped one's");
    let taken = run(&mut sim, 10, None, |s| {
        let j = job(s, other);
        j.kind == JobKind::Dig && j.designation == Some(d)
    });
    assert!(taken.is_some(), "the other colonist takes the reopened dig");
    let mut retaken = false;
    let mut other_dropped = false;
    let dug = run(&mut sim, 3000, None, |s| {
        retaken |= job(s, held).kind == JobKind::Dig;
        other_dropped |= job(s, other).blocked == Some(Blocked::NoProgress);
        !solid(s, cell)
    });
    assert!(dug.is_some(), "dug by the other");
    assert!(!other_dropped, "a progressing travel is never dropped");
    assert!(!retaken, "the dropped colonist leaves it for its shun");
}

/// **A shun lasts `travel_shun_s`, then the work may be taken again.** One colonist, held until
/// its dig is dropped, then free; shun 2 s. It does not take the dig before the shun ends and
/// does take it soon after (the only work there is). Rejects: no shun, and a shun forever.
#[test]
fn a_shun_lasts_its_time_then_the_work_is_taken_again() {
    let mut config = config();
    config.settlement.travel_shun_s = 2.0;
    let mut sim = sim(config);
    let id = sim.spawn_colonist(face(8), 0.0).expect("a colonist");
    let cell = [40, FLOOR, Z];
    dig::designate_dig(sim.fauna_mut(), vec![cell]).unwrap();
    run(&mut sim, 40, None, |s| job(s, id).kind == JobKind::Dig).expect("the dig taken");
    run(&mut sim, ticks(1.0) + 10, Some((id, 8)), |s| job(s, id).kind == JobKind::Idle).expect("dropped");
    let shun = ticks(2.0);
    let again = run(&mut sim, shun + 20, None, |s| job(s, id).kind == JobKind::Dig).expect("taken again once the shun is over");
    assert!(again + 2 >= shun, "not within the shun: retaken after {again} ticks of {shun}");
}

/// **A hunt is never dropped by the watchdog.** A grazer standing 40 voxels off across open
/// ground, designated; the colonist hunting it is held on its face for three watchdog windows
/// (no progress at all). The hunt stays its job, in travel, still far from the prey, and nothing
/// says `NoProgress`. Rejects: a watchdog without the hunt's exemption.
#[test]
fn a_hunt_is_never_dropped_for_no_progress() {
    let mut config = config();
    config.settlement.wood_meat.hunt_give_up_s = 1000.0;
    let mut sim = sim(config);
    let id = sim.spawn_colonist(face(8), std::f64::consts::FRAC_PI_2).expect("a colonist");
    let grazer = match sim.edit(|e| e.place_animal(Founder::Browser, face(48), BodySpec { fullness: Some(1.0), ..BodySpec::default() })) {
        Ok(Placed::Body { id, .. }) => id,
        other => panic!("{other:?}"),
    };
    // REACH-GATES: a hunt needs a store with room on the hunter's ground.
    cubarium_voxel_colony::place_store(sim.fauna_mut(), [10.5 * V, f64::from(FLOOR + 1) * V, (f64::from(Z) + 0.5) * V], V, 1000.0).unwrap();
    let d = hunt::designate(sim.fauna_mut(), grazer).expect("a hunt designation");
    run(&mut sim, 40, None, |s| job(s, id).kind == JobKind::Hunt).expect("the hunt taken");
    let ask = sim.fauna().config().settlement.wood_meat.strike_ask_m;
    for t in 0..3 * ticks(1.0) {
        hold(&mut sim, id, 8);
        sim.step();
        let j = job(&sim, id);
        assert_eq!((j.kind, j.phase), (JobKind::Hunt, Phase::Travel), "tick {t}: still hunting, in travel");
        assert_ne!(j.blocked, Some(Blocked::NoProgress), "tick {t}");
        let (c, g) = (pose(&sim, id).pose, pose(&sim, grazer).pose);
        assert!((c.x - g.x).hypot(c.z - g.z) > ask, "tick {t}: fixture: the prey stays far (a routed chase)");
    }
    let des = cubarium_voxel_colony::state(sim.fauna()).designations.get(d).expect("listed").clone();
    assert_ne!(des.blocked, Some(Blocked::NoProgress));
}

/// **A job bouncing between Work and Travel on one target is still dropped.** A dig whose work
/// takes far longer than the run; between ticks the colonist is set alternately within reach of
/// the cell (3 voxels, it works) and out of reach (12 voxels, it travels back). Its route
/// distance at the far face never falls, so within a few watchdog windows the job is dropped
/// with `NoProgress`. (A gap the implementer named; TRAVEL-ARRIVE-2 is to close it.)
#[test]
fn a_job_bouncing_between_work_and_travel_is_dropped() {
    let mut config = config();
    config.settlement.reach_m = 0.5;
    config.settlement.dig.dig_soil_s = 1000.0;
    let mut sim = sim(config);
    let cell = [40, FLOOR, Z];
    let (near, far) = (37, 28);
    let id = sim.spawn_colonist(face(far), 0.0).expect("a colonist");
    dig::designate_dig(sim.fauna_mut(), vec![cell]).unwrap();
    run(&mut sim, 40, None, |s| job(s, id).kind == JobKind::Dig).expect("the dig taken");
    let (mut worked, mut travelled) = (false, false);
    let mut dropped = None;
    for t in 0..4 * ticks(1.0) {
        hold(&mut sim, id, if t % 2 == 0 { near } else { far });
        sim.step();
        let j = job(&sim, id);
        worked |= j.kind == JobKind::Dig && j.phase == Phase::Work;
        travelled |= j.kind == JobKind::Dig && j.phase == Phase::Travel;
        if j.kind != JobKind::Dig {
            dropped = Some((t, j.blocked));
            break;
        }
    }
    assert!(worked && travelled || dropped.is_some(), "fixture: the job bounced (work {worked}, travel {travelled})");
    assert_eq!(dropped.map(|d| d.1), Some(Some(Blocked::NoProgress)), "dropped for no progress within four windows: {dropped:?}");
}

// ---------------------------------------------------------------- drops and what the hands hold

/// The parcels a drop must keep: bio with organic, mineral and energy; stone cells. (CISTERN-2,
/// Wrysk 2026-12-07, "store is its own thing": a store takes no water, so water in hand never
/// goes home to one; it goes to a cistern or is poured out, `colony_cistern`'s cases.)
fn parcels() -> Vec<Stock> {
    vec![
        Stock::bio(BioFood::Wood, Taken { organic: 1.25, mineral: 0.375, energy: 2.5 }),
        Stock::cells(Material::Rock, 2),
    ]
}

/// A colonist on face 8 carrying `stock`, a roomy store 36 voxels off, the hands going home: the
/// sim, colonist, store and the colony's holdings once the stock is given.
fn carrier(stock: Stock) -> (Sim, u64, u64, Holdings) {
    let mut sim = sim(config());
    let id = sim.spawn_colonist(face(8), 0.0).expect("a colonist");
    let store = cubarium_voxel_colony::place_store(sim.fauna_mut(), [44.5 * V, f64::from(FLOOR + 1) * V, (f64::from(Z) + 0.5) * V], V, 1000.0).unwrap();
    cubarium_voxel_colony::give_carry(sim.fauna_mut(), id, stock).unwrap();
    let before = holdings(&sim);
    (sim, id, store, before)
}

fn delivering(j: &Job, store: u64) -> bool {
    j.kind == JobKind::Haul && j.dest == Some(Dest::Store(store))
}

/// **A drop never loses or duplicates what the hands carry.** For each parcel kind, a carrier
/// held on its way to the store is dropped; at the drop and every tick after (released, for
/// 10 s), the colony holds exactly what it held when the stock was given.
#[test]
fn a_dropped_carrier_loses_and_duplicates_nothing() {
    for stock in parcels() {
        let (mut sim, id, store, before) = carrier(stock.clone());
        run(&mut sim, 40, None, |s| delivering(&job(s, id), store)).unwrap_or_else(|| panic!("{stock:?}: the hands go home"));
        run(&mut sim, ticks(1.0) + 10, Some((id, 8)), |s| job(s, id).blocked == Some(Blocked::NoProgress) && job(s, id).kind == JobKind::Idle)
            .unwrap_or_else(|| panic!("{stock:?}: dropped"));
        assert_eq!(holds(&sim, id), (vec![], false), "{stock:?}: its claims and reservation released");
        let now = holdings(&sim);
        assert!(same(&before, &now), "{stock:?} at the drop: {before:?} -> {now:?}");
        for t in 0..ticks(10.0) {
            sim.step();
            let now = holdings(&sim);
            assert!(same(&before, &now), "{stock:?}, {t} ticks after the drop: {before:?} -> {now:?}");
        }
    }
}

/// **A dropped carrier is not sent straight back to the target it was dropped from.** Held on
/// its way to the store until dropped, then free: for the next 2 s (of a 100 s shun) it is never
/// handed a haul to that store again. (A gap the implementer named: the "hands go home" path.)
#[test]
fn a_dropped_carrier_is_not_sent_straight_back() {
    let (mut sim, id, store, _) = carrier(Stock::cells(Material::Rock, 2));
    run(&mut sim, 40, None, |s| delivering(&job(s, id), store)).expect("the hands go home");
    run(&mut sim, ticks(1.0) + 10, Some((id, 8)), |s| job(s, id).kind == JobKind::Idle).expect("dropped");
    let back = run(&mut sim, ticks(2.0), None, |s| delivering(&job(s, id), store));
    assert_eq!(back, None, "sent back to the shunned store after {back:?} ticks");
}

/// **A dropped haul is marked `NoProgress` for its shun, and its colonist leaves the item.** A
/// loose stone 32 voxels off with a store beside it; the colonist sent for it is held until the
/// haul is dropped, then free. For the next 2 s (of a 100 s shun) the item stays marked
/// `NoProgress` and that colonist never takes it; the colony holds what it held.
#[test]
fn a_dropped_haul_keeps_its_mark_and_its_item_is_left() {
    let mut sim = sim(config());
    let id = sim.spawn_colonist(face(8), 0.0).expect("a colonist");
    cubarium_voxel_colony::place_store(sim.fauna_mut(), [44.5 * V, f64::from(FLOOR + 1) * V, (f64::from(Z) + 0.5) * V], V, 1000.0).unwrap();
    let item = cubarium_voxel_colony::place_item(sim.fauna_mut(), Stock::cells(Material::Rock, 1), [40.5 * V, f64::from(FLOOR + 1) * V, (f64::from(Z) + 0.5) * V]).unwrap();
    let before = holdings(&sim);
    let hauls = |s: &Sim| {
        let j = job(s, id);
        j.kind == JobKind::Haul && j.target == Some(Target::Item(item))
    };
    run(&mut sim, 40, None, hauls).expect("the haul taken");
    run(&mut sim, ticks(1.0) + 10, Some((id, 8)), |s| job(s, id).kind == JobKind::Idle).expect("dropped");
    assert_eq!(job(&sim, id).blocked, Some(Blocked::NoProgress));
    assert_eq!(holds(&sim, id), (vec![], false), "its claims and reservation released");
    let mut retaken = None;
    let mut unmarked = None;
    for t in 0..ticks(2.0) {
        sim.step();
        let mark = cubarium_voxel_colony::state(sim.fauna()).haul_blocked.get(&item).copied();
        if mark != Some(Blocked::NoProgress) && unmarked.is_none() {
            unmarked = Some((t, mark));
        }
        if hauls(&sim) && retaken.is_none() {
            retaken = Some(t);
        }
        assert!(same(&before, &holdings(&sim)), "tick {t}: the colony's stock changed");
    }
    assert_eq!(retaken, None, "the shunned item is not taken again");
    assert_eq!(unmarked, None, "the item's no_progress mark lasts the shun (first lost at tick, now)");
}
