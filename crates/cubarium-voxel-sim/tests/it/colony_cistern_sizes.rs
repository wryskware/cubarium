//! CISTERN-3, the implementer's checks: cisterns larger than the shipped one get built. Wrysk is
//! choosing between tanks whose footprints are 7x7 and 9x5 cells (insides 5x5 and 7x3), several
//! courses deep, so every size must build to its last cell from granted stone.
//!
//! - From scratch: insides 2x2, 5x5 and 7x3, 4 and 5 courses deep, each completes within a bound
//!   worked from its cell count (every cell's work done by one builder, plus a walk per cell).
//! - Taken up part-built (the defect): a Build order a builder lets go part-way (asleep at
//!   nightfall, dropped by the travel watchdog) must be takeable again however high the walls
//!   already stand. Before the fix a cistern's order sent builders to its footprint's corner,
//!   which its own corner wall covers, so the order was unreachable to every colonist after.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::BuildingKind;
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, SettlementConfig, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

/// The game's voxel (`fauna.settlement.reach_m` is 4 cells of it; a course is a step up).
const V: f64 = 0.125;
const W: u32 = 48;
const DEPTH: u32 = 24;
const TOP: u32 = 2;
/// The floor face's row of the tank's front (low-z) wall.
const Z0: u32 = 6;
/// The tank's low-x corner.
const X0: u32 = 4;
/// A stone cell's work, seconds (low, so the six builds stay short; the bound scales with it).
const WORK_S: f64 = 2.0;
/// A walk's allowance per cell in the bound, seconds.
const WALK_S: f64 = 8.0;

fn sim_with(inner: (u32, u32), depth: u32) -> Sim {
    let day = cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: 1e6 / 60.0, ..Default::default() };
    let mut world = World::empty(VoxelConfig { width: W, height: 16, depth: DEPTH, voxel_m: V, day, evaporation_m_per_s: 0.0, rain_m_per_s: 0.0, ..VoxelConfig::default() });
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
    let mut config = FaunaConfig { settlement: k, ..FaunaConfig::default() };
    config.founders[Founder::Colonist.index()].bowel.threshold_body = 1e6;
    let mut sim = Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
    sim.set_mode(ScheduleMode::Static);
    sim
}

/// Three colonists well clear of the tank's footprint (it ends by x = 12).
fn colonists(sim: &mut Sim) {
    for x in [26, 29, 32] {
        sim.spawn_colonist(At::Face { x, y: TOP, z: Z0 + 1 }, 0.0).expect("a colonist");
    }
}

/// Place the cistern blueprint at the fixed corner, grant its stone, and return its id and cells.
fn place(sim: &mut Sim) -> (u64, usize) {
    let bp = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [X0, TOP, Z0], &sim.world().view());
    let n = bp.cells.len();
    let id = colony::blueprints::place(sim.fauna_mut(), bp).expect("placed");
    colony::blueprints::grant_supply(sim.fauna_mut(), id).expect("granted");
    (id, n)
}

/// Step until the one cistern is complete, at most `bound_s`; the seconds it took, or `None`.
fn build(sim: &mut Sim, bound_s: f64) -> Option<f64> {
    let ticks = (bound_s * f64::from(TICK_HZ)).ceil() as u64;
    for t in 1..=ticks {
        sim.step();
        if t % u64::from(TICK_HZ) == 0 && colony::cisterns(sim.fauna(), &sim.world().view())[0].complete {
            return Some(t as f64 / f64::from(TICK_HZ));
        }
    }
    None
}

/// What is left of building `id` and who works it (a failure's message).
fn left(sim: &Sim, id: u64) -> String {
    let state = colony::state(sim.fauna());
    let unbuilt: Vec<[u32; 3]> = state.buildings.get(id).map_or(Vec::new(), |b| b.cells.iter().filter(|c| !c.built).map(|c| c.cell).collect());
    let orders: Vec<String> = state.designations.list.iter().map(|d| format!("{}:{:?}:{:?}", d.id, d.status, d.blocked)).collect();
    let jobs: Vec<String> = colony::colonists(sim.fauna())
        .iter()
        .filter_map(|(c, _)| colony::colonist(sim.fauna(), *c).map(|x| format!("{c}:{}:{}:{:?}", x.1.kind.name(), x.1.phase.name(), x.1.blocked)))
        .collect();
    let at: Vec<String> = sim.fauna().animals().iter().map(|a| format!("{}@{},{},{} {:?}", a.id, a.site.x, a.site.y, a.site.z, a.state)).collect();
    format!("unbuilt {unbuilt:?} orders {orders:?} jobs {jobs:?} bodies {at:?}")
}

/// Every cell of the tank's blueprint stands in the world as stone wall.
fn all_built(sim: &Sim, inner: (u32, u32), depth: u32) {
    let (ox, oz) = (inner.0 + 2, inner.1 + 2);
    let view = sim.world().view();
    for dy in 1..=depth {
        for dz in 0..oz {
            for dx in 0..ox {
                let ring = dx == 0 || dz == 0 || dx == ox - 1 || dz == oz - 1;
                if ring || dy == 1 {
                    let (x, y, z) = (X0 + dx, TOP + dy, Z0 + dz);
                    assert_eq!(view.material_at(i64::from(x), y, z), Material::StoneWall, "cell {x},{y},{z} of a {}x{}x{depth} tank", inner.0, inner.1);
                }
            }
        }
    }
}

/// **Every size builds**: insides 2x2, 5x5 and 7x3, 4 and 5 courses deep, each to its last cell
/// within one builder's work on every cell plus a walk per cell (three builders work it).
#[test]
fn tanks_of_every_asked_size_build_to_completion() {
    let mut report = Vec::new();
    for inner in [(2, 2), (5, 5), (7, 3)] {
        for depth in [4, 5] {
            let mut sim = sim_with(inner, depth);
            colonists(&mut sim);
            let (id, cells) = place(&mut sim);
            let (ox, oz) = (inner.0 + 2, inner.1 + 2);
            assert_eq!(cells as u32, (ox * oz - inner.0 * inner.1) * depth + inner.0 * inner.1, "the ring's courses and the floor");
            let bound = cells as f64 * (WORK_S + WALK_S);
            let took = build(&mut sim, bound);
            report.push(format!("{}x{}x{depth}: {cells} cells, {took:?} s (bound {bound} s)", inner.0, inner.1));
            assert!(took.is_some(), "a {}x{}x{depth} tank never finished in {bound} s: {report:?} {}", inner.0, inner.1, left(&sim, id));
            all_built(&sim, inner, depth);
        }
    }
    eprintln!("cistern sizes: {report:?}");
}

/// **A part-built tank is taken up again** (the defect): its floor and every course but the top
/// already stand (so its corner wall covers the footprint's corner), its top course is a
/// blueprint, and colonists who never held its order build it to completion.
#[test]
fn a_part_built_tank_whose_corner_wall_stands_is_taken_up_and_finished() {
    for (inner, depth) in [((5, 5), 5), ((7, 3), 4), ((2, 2), 5)] {
        let mut sim = sim_with(inner, depth);
        let full = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [X0, TOP, Z0], &sim.world().view());
        for c in full.cells.iter().filter(|c| c.cell[1] < TOP + depth) {
            sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
        }
        colonists(&mut sim);
        let (id, cells) = place(&mut sim);
        let ring = (inner.0 + 2) * (inner.1 + 2) - inner.0 * inner.1;
        assert_eq!(cells as u32, ring, "only the top course is left to build");
        let bound = cells as f64 * (WORK_S + WALK_S) + 60.0;
        let took = build(&mut sim, bound);
        assert!(took.is_some(), "a part-built {}x{}x{depth} tank was never finished in {bound} s: {}", inner.0, inner.1, left(&sim, id));
        all_built(&sim, inner, depth);
    }
}

/// Whether a body stands in the tank's pit: over its floor (feet at the floor's top, give or
/// take a cell) and inside its ring's inner faces.
fn in_pit(a: &cubarium_voxel_fauna::Animal, inner: (u32, u32)) -> bool {
    let (lo_x, hi_x) = (f64::from(X0 + 1) * V, f64::from(X0 + 1 + inner.0) * V);
    let (lo_z, hi_z) = (f64::from(Z0 + 1) * V, f64::from(Z0 + 1 + inner.1) * V);
    let floor = f64::from(TOP + 2) * V;
    a.pose.x > lo_x && a.pose.x < hi_x && a.pose.z > lo_z && a.pose.z < hi_z && (a.pose.y_m - floor).abs() < V
}

/// **CISTERN-5: nobody is walled in.** A 5x5 tank four courses deep whose first course (floor
/// and the ring's foot) already stands, one colonist standing on its floor and three outside:
/// the one in the pit steps out before the walls close over it (they will stand three cells over
/// the floor, past a colonist's step), no wall course is laid while a body stands in the pit, and
/// the tank is finished with nobody inside.
#[test]
fn a_colonist_on_a_tanks_floor_steps_out_before_its_walls_rise() {
    let (inner, depth) = ((5, 5), 4);
    let mut sim = sim_with(inner, depth);
    let full = colony::blueprints::plan(sim.fauna().config(), BuildingKind::Cistern, [X0, TOP, Z0], &sim.world().view());
    for c in full.cells.iter().filter(|c| c.cell[1] == TOP + 1) {
        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(c.cell[0]), y: c.cell[1], z: c.cell[2], material: c.material });
    }
    let pit_one = sim.spawn_colonist(At::Face { x: X0 + 3, y: TOP + 1, z: Z0 + 3 }, 0.0).expect("a colonist on the floor");
    colonists(&mut sim);
    let (id, cells) = place(&mut sim);
    let walls = |sim: &Sim| {
        let view = sim.world().view();
        full.cells.iter().filter(|c| c.cell[1] > TOP + 1 && view.material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]) == Material::StoneWall).count()
    };
    let anyone_in = |sim: &Sim| sim.fauna().animals().iter().any(|a| in_pit(a, inner));
    assert!(sim.fauna().animals().iter().any(|a| a.id == pit_one && in_pit(a, inner)), "it starts in the pit");
    let bound = cells as f64 * (WORK_S + WALK_S);
    let ticks = (bound * f64::from(TICK_HZ)).ceil() as u64;
    let (mut out_at, mut done) = (None, false);
    let (mut before, mut in_before) = (walls(&sim), anyone_in(&sim));
    for t in 1..=ticks {
        sim.step();
        let (now, in_now) = (walls(&sim), anyone_in(&sim));
        assert!(!(now > before && in_before && in_now), "a wall course was laid at tick {t} with a body in the pit: {}", left(&sim, id));
        if out_at.is_none() && !sim.fauna().animals().iter().any(|a| a.id == pit_one && in_pit(a, inner)) {
            out_at = Some(t);
        }
        (before, in_before) = (now, in_now);
        if colony::cisterns(sim.fauna(), &sim.world().view())[0].complete {
            done = true;
            break;
        }
    }
    let Some(out_at) = out_at else { panic!("the colonist on the floor stepped out: {}", left(&sim, id)) };
    assert!(out_at <= u64::from(30 * TICK_HZ), "it stepped out within 30 s: {} s", out_at / u64::from(TICK_HZ));
    assert!(done, "the tank was finished in {bound} s: {}", left(&sim, id));
    all_built(&sim, inner, depth);
    assert!(!anyone_in(&sim), "nobody inside the finished tank");
}
