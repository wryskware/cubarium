//! CISTERN-3, the implementer's checks of building the lined pit (Wrysk, 2026-12-08: the cistern is
//! a covered pit in the ground, lined with the ship's plastic film, a plank lid with an open draw
//! hatch). Colonists step a quarter metre up and half a metre down, so a pit deeper than their
//! step traps whoever goes into it: it is dug, lined, kerbed and covered from outside its footprint.
//!
//! - From scratch, granted its stone and wood, a store beside it for the dug stone and spoil:
//!   the pit (2x2x3 and the shipped 3x3x4) is dug, lined, kerbed and covered to its last cell, every
//!   cell the blueprint's material, the inside open, and no colonist is ever trapped: none is ever
//!   in the pit deeper than it can step up out of (a colonist walking by may cross the pit while
//!   it is shallow: its route graph knows no building site), and no Dig deepens the pit while
//!   anyone is in it.
//! - A colonist standing in a pit already dug a course deep steps out; no Dig deepens the pit and
//!   no cell is built while anyone is in it; the cistern is finished with nobody inside.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::BuildingKind;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

/// The game's voxel (`fauna.settlement.reach_m` is 4 cells of it; a course is half a step up).
const V: f64 = 0.125;
const W: u32 = 48;
const DEPTH: u32 = 24;
/// The ground's top row: room under it for a 4-course pit and its liner floor.
const TOP: u32 = 8;
/// The cistern's floor face's low corner.
const X0: u32 = 4;
const Z0: u32 = 6;
/// A stone or timber cell's work, a soil cell's dig, seconds (low, so the builds stay short).
const WORK_S: f64 = 2.0;

fn sim_with(inner: (u32, u32), depth: u32) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: 1e6 / 60.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 20, depth: DEPTH, voxel_m: V, day, evaporation_m_per_s: 0.0, rain_m_per_s: 0.0, ..VoxelConfig::default() });
    for z in 0..DEPTH {
        for x in 0..W {
            for y in 1..=TOP {
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
            }
        }
    }
    let mut k = SettlementConfig::default();
    k.trip_margin = 0.0;
    k.sleep.go_below = 0.0;
    k.latrine.max_hold_days = 1e9;
    k.latrine.urgent_after_s = 1e9;
    k.thirst.on = false;
    k.cistern.inner_x = inner.0;
    k.cistern.inner_z = inner.1;
    k.cistern.depth = depth;
    k.dig.walls.stone.work_s_per_unit = WORK_S;
    k.dig.dig_soil_s = WORK_S;
    k.dig.build_s = WORK_S;
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.founders[Founder::Colonist.index()].bowel.threshold_body = 1e6;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    // A store east of the site for the dug stone (and a pile for the spoil beside it).
    colony::place_store(sim.fauna_mut(), [24.5 * V, f64::from(TOP + 1) * V, (f64::from(Z0) + 0.5) * V], V, 1000.0).expect("a store");
    sim
}

/// Three colonists clear of the footprint.
fn colonists(sim: &mut Sim) -> Vec<u64> {
    [20u32, 22, 26].iter().map(|&x| sim.spawn_colonist(At::Face { x, y: TOP, z: Z0 + 1 }, 0.0).expect("a colonist")).collect()
}

/// Place the cistern blueprint at the fixed corner, grant its stone and wood; its id and plan.
fn place(sim: &mut Sim) -> (u64, colony::blueprints::Blueprint) {
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [X0, TOP, Z0], &sim.world().view());
    let id = colony::blueprints::place(sim.fauna_mut(), bp.clone()).expect("placed");
    colony::blueprints::grant_supply(sim.fauna_mut(), id).expect("granted");
    (id, bp)
}

/// How far below the ground a body stands in the cistern's footprint (in its pit), metres; 0 out
/// of it.
fn pit_depth(a: &cubarium_voxel_fauna::Animal, inner: (u32, u32)) -> f64 {
    let (lo_x, hi_x) = (f64::from(X0) * V, f64::from(X0 + 2 + inner.0) * V);
    let (lo_z, hi_z) = (f64::from(Z0) * V, f64::from(Z0 + 2 + inner.1) * V);
    let over = a.pose.x > lo_x && a.pose.x < hi_x && a.pose.z > lo_z && a.pose.z < hi_z;
    if over { (f64::from(TOP + 1) * V - a.pose.y_m).max(0.0) } else { 0.0 }
}

/// Whether a body stands below the ground in the cistern's footprint (in its pit).
fn in_pit(a: &cubarium_voxel_fauna::Animal, inner: (u32, u32)) -> bool {
    pit_depth(a, inner) > 1e-6
}

/// What is left of building `id` and who works it (a failure's message).
fn left(sim: &Sim, id: u64) -> String {
    let state = colony::state(sim.fauna());
    let unbuilt: Vec<[u32; 3]> = state.buildings.get(id).map_or(Vec::new(), |b| b.cells.iter().filter(|c| !c.built).map(|c| c.cell).collect());
    let orders: Vec<String> = state.designations.list.iter().map(|d| format!("{}:{}:{:?}:{:?}", d.id, d.kind.name(), d.status, d.blocked)).collect();
    let jobs: Vec<String> = colony::colonists(sim.fauna())
        .iter()
        .filter_map(|(c, _)| colony::colonist(sim.fauna(), *c).map(|x| format!("{c}:{}:{}:{:?}", x.1.kind.name(), x.1.phase.name(), x.1.blocked)))
        .collect();
    let at: Vec<String> = sim.fauna().animals().iter().map(|a| format!("{}@{},{},{} {:?}", a.id, a.site.x, a.site.y, a.site.z, a.state)).collect();
    format!("unbuilt {unbuilt:?} orders {orders:?} jobs {jobs:?} bodies {at:?}")
}

/// Every cell of the plan stands in the world as its material, and the pit is open.
fn all_built(sim: &Sim, bp: &colony::blueprints::Blueprint) {
    let view = sim.world().view();
    for c in &bp.cells {
        assert_eq!(view.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]), c.material, "cell {:?}", c.cell);
    }
    for c in &bp.dig {
        assert_eq!(view.material_at(i64::from(c[0]), c[1], c[2]), Material::Air, "pit cell {c:?} dug");
    }
}

/// Step until the cistern is complete or `bound_s` passes, asserting nobody is ever trapped in its
/// pit (deeper than the colonist's step up) and the pit is never deepened with a body in it; the
/// seconds it took and the ticks some body stood in the shallow pit.
fn build(sim: &mut Sim, id: u64, bp: &colony::blueprints::Blueprint, inner: (u32, u32), bound_s: f64) -> (Option<f64>, u64) {
    let step_up = sim.fauna().config().founder(Founder::Colonist).step_up_m;
    let ticks = (bound_s * f64::from(TICK_HZ)).ceil() as u64;
    let dug = |sim: &Sim| {
        let view = sim.world().view();
        bp.dig.iter().filter(|c| !view.material_at(i64::from(c[0]), c[1], c[2]).is_solid()).count()
    };
    let anyone_in = |sim: &Sim| sim.fauna().animals().iter().any(|a| in_pit(a, inner));
    let (mut before, mut in_before, mut crossing) = (dug(sim), anyone_in(sim), 0u64);
    for t in 1..=ticks {
        sim.step();
        if let Some(a) = sim.fauna().animals().iter().find(|a| pit_depth(a, inner) > step_up + 1e-6) {
            panic!("colonist {} trapped {:.3} m down in the pit at tick {t} ({:.3}, {:.3}, {:.3}): {}", a.id, pit_depth(a, inner), a.pose.x, a.pose.y_m, a.pose.z, left(sim, id));
        }
        let (now, in_now) = (dug(sim), anyone_in(sim));
        assert!(!(now > before && in_before && in_now), "the pit was deepened at tick {t} with a body in it: {}", left(sim, id));
        crossing += u64::from(in_now);
        (before, in_before) = (now, in_now);
        if colony::cisterns(sim.fauna(), &sim.world().view())[0].complete {
            return (Some(t as f64 / f64::from(TICK_HZ)), crossing);
        }
    }
    (None, crossing)
}

/// **Every pit builds, from outside**: a 2x2 pit three courses deep and the shipped 3x3 four deep,
/// dug, lined, kerbed and covered to the last cell, nobody ever trapped in the pit. The bound is generous
/// (every dug and built cell's work by one colonist, and a minute of walking a cell): it only
/// catches a build that stalls.
#[test]
fn pits_are_dug_lined_and_covered_from_outside() {
    let mut report = Vec::new();
    for (inner, depth) in [((2, 2), 3), ((3, 3), 4)] {
        let mut sim = sim_with(inner, depth);
        colonists(&mut sim);
        let (id, bp) = place(&mut sim);
        let cells = bp.cells.len() + bp.dig.len();
        let bound = cells as f64 * (WORK_S + 60.0);
        let (took, crossing) = build(&mut sim, id, &bp, inner, bound);
        report.push(format!("{}x{}x{depth}: {} cells, {} dug, {took:?} s, {crossing} ticks with a body in the shallow pit", inner.0, inner.1, bp.cells.len(), bp.dig.len()));
        assert!(took.is_some(), "a {}x{}x{depth} pit never finished in {bound} s: {report:?} {}", inner.0, inner.1, left(&sim, id));
        all_built(&sim, &bp);
    }
    eprintln!("cistern pits: {report:?}");
}

/// **Nobody is trapped or walled in.** The shipped pit's top course already dug out and one
/// colonist standing in it (a course down, so it can still step out), three more outside: it steps
/// out, no Dig deepens the pit and no cell is built while anyone stands in it, and the cistern is
/// finished with nobody inside.
#[test]
fn a_colonist_in_a_shallow_pit_steps_out_before_it_is_deepened() {
    let (inner, depth) = ((3, 3), 4);
    let mut sim = sim_with(inner, depth);
    let full = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [X0, TOP, Z0], &sim.world().view());
    for c in full.dig.iter().filter(|c| c[1] == TOP) {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c[0]), y: c[1], z: c[2], material: Material::Air });
    }
    let pit_one = sim.spawn_colonist(At::Face { x: X0 + 2, y: TOP - 1, z: Z0 + 2 }, 0.0).expect("a colonist in the pit");
    colonists(&mut sim);
    let (id, bp) = place(&mut sim);
    let changed = |sim: &Sim| {
        let view = sim.world().view();
        let dug = bp.dig.iter().filter(|c| !view.material_at(i64::from(c[0]), c[1], c[2]).is_solid()).count();
        let built = bp.cells.iter().filter(|c| view.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]) == c.material).count();
        (dug, built)
    };
    let anyone_in = |sim: &Sim| sim.fauna().animals().iter().any(|a| in_pit(a, inner));
    assert!(sim.fauna().animals().iter().any(|a| a.id == pit_one && in_pit(a, inner)), "it starts in the pit");
    let bound = (bp.cells.len() + bp.dig.len()) as f64 * (WORK_S + 60.0);
    let ticks = (bound * f64::from(TICK_HZ)).ceil() as u64;
    let (mut out_at, mut done) = (None, false);
    let (mut before, mut in_before) = (changed(&sim), anyone_in(&sim));
    for t in 1..=ticks {
        sim.step();
        let (now, in_now) = (changed(&sim), anyone_in(&sim));
        assert!(!(now.0 > before.0 && in_before && in_now), "the pit was deepened at tick {t} with a body in it: {}", left(&sim, id));
        assert!(!(now.1 > before.1 && in_before && in_now), "a cell was built at tick {t} with a body in the pit: {}", left(&sim, id));
        if out_at.is_none() && !sim.fauna().animals().iter().any(|a| a.id == pit_one && in_pit(a, inner)) {
            out_at = Some(t);
        }
        let step_up = sim.fauna().config().founder(Founder::Colonist).step_up_m;
        assert!(!sim.fauna().animals().iter().any(|a| pit_depth(a, inner) > step_up + 1e-6), "a colonist trapped in the pit at tick {t}: {}", left(&sim, id));
        (before, in_before) = (now, in_now);
        if colony::cisterns(sim.fauna(), &sim.world().view())[0].complete {
            done = true;
            break;
        }
    }
    let Some(out_at) = out_at else { panic!("the colonist in the pit stepped out: {}", left(&sim, id)) };
    assert!(out_at <= u64::from(30 * TICK_HZ), "it stepped out within 30 s: {} s", out_at / u64::from(TICK_HZ));
    assert!(done, "the cistern was finished in {bound} s: {}", left(&sim, id));
    all_built(&sim, &bp);
    assert!(!anyone_in(&sim), "nobody inside the finished cistern");
}
