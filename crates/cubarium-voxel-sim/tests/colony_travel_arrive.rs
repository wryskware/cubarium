//! TRAVEL-ARRIVE (implementer's checks; the independent test pass is a test-author's): a job's
//! travel arrives once its colonist stands within reach of the work (the work step's own rule),
//! not only on the exact standing face the route aims at; and a travel whose route distance to
//! its goal stops falling is dropped (`NoProgress`) with its work open again and left by that
//! colonist for a while. Tiny flat worlds at the shipped 0.125 m voxel; reach, work times and the
//! watchdog's knobs set here (explicit inputs, never the shipped values).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{jobs::dig, Blocked, JobKind, Phase, Status, Stock};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
const W: u32 = 64;
const D: u32 = 32;
/// The floor's support face: rock below, soil on top.
const FLOOR: u32 = 3;

fn world() -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: 24,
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

fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 0.05;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.dump_s = 0.05;
    c
}

fn sim(config: FaunaConfig) -> Sim {
    Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn body(sim: &Sim, id: u64) -> cubarium_voxel_fauna::Animal {
    *sim.fauna().view().animals.iter().find(|a| a.id == id).expect("alive")
}

/// **A dump is worked from where the colonist stands once that is within reach**: with
/// `reach_m` 1 m, a colonist carrying one cell of spoil stands 7 voxels (0.875 m) from a dump
/// cell, clear of it. The nearest standing face clear of the cell is about 3 voxels from it, so
/// a travel held to half a voxel of that face walks some 4 voxels first; within reach of the
/// cell already (what the dump's work step accepts), it starts work where it stands. Measured:
/// how far the body has moved when its dump work begins (progress counted, or the op asked).
#[test]
fn a_dump_within_reach_is_worked_where_the_colonist_stands() {
    let mut config = config();
    config.settlement.reach_m = 1.0;
    config.settlement.dig.dump_s = 1.0;
    let mut sim = sim(config);
    let id = sim.spawn_colonist(At::Face { x: 6, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    let cell = [13, FLOOR + 1, 12];
    dig::designate_dump(sim.fauna_mut(), vec![cell]).unwrap();
    sim.step();
    let start = body(&sim, id).pose;
    cubarium_voxel_colony::give_carry(sim.fauna_mut(), id, Stock::cells(Material::Soil, 1)).unwrap();
    let mut began = None;
    for _ in 0..400 {
        sim.step();
        let (_, job, _, _) = cubarium_voxel_colony::colonist(sim.fauna(), id).expect("a colonist");
        if job.kind == JobKind::Haul && (job.progress > 0.0 || job.phase == Phase::Await) {
            began = Some(body(&sim, id).pose);
            break;
        }
    }
    let at = began.expect("the dump's work began");
    let moved = (at.x - start.x).hypot(at.z - start.z) / V;
    assert!(moved < 1.5, "worked from where it stood: moved {moved:.2} voxels (from x {:.2} to {:.2})", start.x / V, at.x / V);
}

/// Steps until `done` or `max` ticks; the ticks taken.
fn run_until(sim: &mut Sim, max: u32, mut done: impl FnMut(&Sim) -> bool) -> Option<u32> {
    for k in 1..=max {
        sim.step();
        if done(sim) {
            return Some(k);
        }
    }
    None
}

/// **A travel that makes no progress is dropped within the watchdog's time, and its colonist
/// leaves that work for the shun**: a dig 30 voxels off, with `travel_progress_steps` set beyond
/// any walk (no tick ever counts as progress) and `travel_progress_s` 1 s, is dropped within
/// that second (and a few ticks): the job idle with `NoProgress`, the designation open with
/// that reason shown and counted, the cell still solid. Shunned for 100 s, the colonist does
/// not take it again over the next 3 s.
#[test]
fn a_travel_without_progress_is_dropped_and_its_work_left_open() {
    let mut config = config();
    config.settlement.travel_progress_s = 1.0;
    config.settlement.travel_progress_steps = 100_000;
    config.settlement.travel_shun_s = 100.0;
    let window = cubarium_voxel_colony::ticks(1.0) as u32;
    let mut sim = sim(config);
    let id = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    let cell = [40, FLOOR, 12];
    let d = dig::designate_dig(sim.fauna_mut(), vec![cell]).unwrap();
    let job = |sim: &Sim| cubarium_voxel_colony::colonist(sim.fauna(), id).expect("a colonist").1;
    let took = run_until(&mut sim, 40, |s| job(s).kind == JobKind::Dig).expect("the dig taken");
    let _ = took;
    let dropped = run_until(&mut sim, window + 10, |s| job(s).kind == JobKind::Idle).expect("dropped within the watchdog's time");
    assert!(dropped >= window.saturating_sub(2), "not before its time: {dropped} ticks of {window}");
    assert_eq!(job(&sim).blocked, Some(Blocked::NoProgress), "the colonist says why");
    let state = cubarium_voxel_colony::state(sim.fauna());
    let des = state.designations.get(d).expect("still listed");
    assert_eq!(des.status, Status::Open, "open again");
    assert_eq!(des.blocked, Some(Blocked::NoProgress), "the reason shown");
    let ix = Blocked::ALL.iter().position(|b| *b == Blocked::NoProgress).unwrap();
    assert!(des.reasons[ix] >= 1, "the reason counted");
    assert!(sim.world().view().material_at(i64::from(cell[0]), cell[1], cell[2]).is_solid(), "not dug");
    let retaken = run_until(&mut sim, 3 * window, |s| job(s).kind == JobKind::Dig);
    assert_eq!(retaken, None, "the shunned dig is not taken again at once");
}

/// **A travel that makes progress is never dropped**: the same far dig with the watchdog at one
/// step a second is walked to and dug.
#[test]
fn a_travel_making_progress_is_not_dropped() {
    let mut config = config();
    config.settlement.travel_progress_s = 1.0;
    config.settlement.travel_progress_steps = 1;
    let mut sim = sim(config);
    let id = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    let cell = [40, FLOOR, 12];
    let d = dig::designate_dig(sim.fauna_mut(), vec![cell]).unwrap();
    let mut dropped = false;
    let dug = run_until(&mut sim, 3000, |s| {
        let state = cubarium_voxel_colony::state(s.fauna());
        dropped |= state.designations.get(d).is_some_and(|d| d.blocked == Some(Blocked::NoProgress));
        !s.world().view().material_at(i64::from(cell[0]), cell[1], cell[2]).is_solid()
    });
    assert!(!dropped, "never dropped for no progress");
    assert!(dug.is_some(), "dug");
    assert!(cubarium_voxel_colony::colonist(sim.fauna(), id).is_some());
}

fn watchdog_config() -> FaunaConfig {
    let mut c = config();
    c.settlement.travel_progress_s = 1.0;
    c.settlement.travel_progress_steps = 100_000;
    c.settlement.travel_shun_s = 3.0;
    c
}

/// A dropped carrier uses the existing SetDown transaction, retaining the entire parcel
/// and its stock id; it cannot immediately take that parcel home again during the shun.
#[test]
fn gap_carrier_sets_down_its_shunned_load() {
    use cubarium_voxel_colony as colony;
    let mut sim = sim(watchdog_config());
    let id = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 12 }, 0.0).unwrap();
    dig::designate_dump(sim.fauna_mut(), vec![[40, FLOOR + 1, 12]]).unwrap();
    sim.step();
    let stock = Stock::Cells {
        material: Material::Soil,
        count: 1,
        parcels: vec![cubarium_voxel_flora::DugParcel {
            litter: cubarium_voxel_flora::Taken { organic: 0.4, mineral: 0.1, energy: 2.0 },
            ..Default::default()
        }],
    };
    let item = colony::give_carry(sim.fauna_mut(), id, stock.clone()).unwrap();
    run_until(&mut sim, 40, |s| colony::state(s.fauna()).shunned.contains_key(&(id, colony::assign::Target::Item(item))))
        .expect("delivery dropped");
    let pose = body(&sim, id).pose;
    run_until(&mut sim, 4, |s| colony::state(s.fauna()).items.get(item).is_some())
        .expect("shunned load set down instead of sent home again");
    let state = colony::state(sim.fauna());
    let loose = state.items.get(item).unwrap();
    assert_eq!(loose.stock.stock, stock, "every parcel preserved exactly");
    assert_eq!(loose.at, [pose.x, pose.y_m, pose.z], "set down where it stood");
    assert!(colony::colonist(sim.fauna(), id).unwrap().2.load.is_none());
    assert!(state.ops.0.is_empty(), "no second copy in escrow");
    assert!(state.reservations.0.is_empty());
    for _ in 0..30 {
        sim.step();
        assert_eq!(colony::state(sim.fauna()).items.get(item).unwrap().stock.stock, stock);
        assert!(colony::colonist(sim.fauna(), id).unwrap().2.load.is_none());
    }
}

/// Force Work on alternate ticks while still far from the dig: the actual work planner
/// returns to Travel without progress. Neither that transition nor Job::at may restart time.
#[test]
fn gap_work_travel_bounce_still_times_out() {
    use cubarium_voxel_colony as colony;
    let mut sim = sim(watchdog_config());
    let id = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 12 }, 0.0).unwrap();
    let d = dig::designate_dig(sim.fauna_mut(), vec![[40, FLOOR, 12]]).unwrap();
    run_until(&mut sim, 40, |s| colony::colonist(s.fauna(), id).unwrap().1.watch.is_some()).unwrap();
    let mut dropped = false;
    for step in 0..30 {
        if step % 2 == 0 {
            let tick = sim.fauna().tick();
            let ecs = sim.fauna_mut().ecs_mut();
            let e = ecs.resource::<cubarium_voxel_fauna::ecs::IdIndex>().get(id).unwrap();
            let mut job = ecs.get_mut::<colony::Job>(e).unwrap();
            *job = job.at(Phase::Work, tick);
        }
        sim.step();
        if colony::colonist(sim.fauna(), id).unwrap().1.kind == JobKind::Idle {
            dropped = true;
            break;
        }
    }
    assert!(dropped, "phase bouncing must not restart the watchdog window");
    assert_eq!(colony::state(sim.fauna()).designations.get(d).unwrap().blocked, Some(Blocked::NoProgress));
}

/// Assignment still evaluates the loose haul every tick, but its diagnostic must live
/// until the shun expires and then clear when that haul can be taken again.
#[test]
fn gap_haul_mark_lasts_until_shun_expires() {
    use cubarium_voxel_colony as colony;
    let mut sim = sim(watchdog_config());
    let id = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 12 }, 0.0).unwrap();
    dig::designate_dump(sim.fauna_mut(), vec![[44, FLOOR + 1, 12]]).unwrap();
    let item = colony::place_item(sim.fauna_mut(), Stock::cells(Material::Soil, 1), [40.5 * V, f64::from(FLOOR + 1) * V, 12.5 * V]).unwrap();
    run_until(&mut sim, 40, |s| colony::state(s.fauna()).shunned.contains_key(&(id, colony::assign::Target::Item(item))))
        .expect("haul dropped before pickup");
    let until = colony::state(sim.fauna()).shunned[&(id, colony::assign::Target::Item(item))];
    while sim.fauna().tick() < until {
        assert_eq!(colony::state(sim.fauna()).haul_blocked.get(&item), Some(&Blocked::NoProgress), "mark retained for the shun");
        sim.step();
    }
    sim.step();
    assert!(!colony::state(sim.fauna()).shunned.contains_key(&(id, colony::assign::Target::Item(item))));
    assert_ne!(colony::state(sim.fauna()).haul_blocked.get(&item), Some(&Blocked::NoProgress), "expired mark clears");
}
