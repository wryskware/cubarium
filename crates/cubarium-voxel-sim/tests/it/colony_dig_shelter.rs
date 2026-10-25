//! **DIG-SHELTER**: a shelter is built to completion by colonists standing clear of it.
//!
//! The rule (the flush's occupancy check: a cell turning solid waits on any body in it, then is
//! refused): a builder works from a face clear of every unbuilt wall and roof cell of its
//! blueprint, not only of its own cell, and an idle colonist standing in such a cell steps off
//! it. Before the fix, on the dig-build quick's seed 1 (minutes 31–40 and 43–53 of
//! `runs/lab/1022-035546-colony-cand-dig-build-qu-c838`), two crews stood each in the other's
//! next cell of the course, both ops waited, were refused, and the one let go rested there
//! idle, so the lowest course never closed.
//!
//! Tiny flat worlds at the shipped 0.125 m voxel; the room, work times, flush period and costs
//! are explicit test inputs (never the shipped values). Expectations come from the rule, never
//! from a run's output.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, blueprints, BuildingKind, ColonyState, JobKind, Phase, Status};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, ShelterShape};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
/// The floor's support face: rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 3;

fn world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 24,
        depth: d,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, ..Default::default() },
        ..VoxelConfig::default()
    });
    for z in 0..d {
        for x in 0..w {
            for y in 1..=FLOOR {
                let m = if y == FLOOR { Material::Soil } else { Material::Rock };
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
            }
        }
    }
    world
}

/// Short work times, a flush every tick, a stone a cell; the room's headroom the colonist's own
/// height in cells (the plan's minimum), `inner` cells across, the doorway by the rule.
fn config(inner: u32, crews: u32) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let room = (c.founder(Founder::Colonist).adult_height_m / V).ceil() as u32;
    let s = &mut c.settlement;
    s.edit_period_s = 1.0 / f64::from(TICK_HZ);
    s.occupied_retry_s = 1.0;
    s.blocked_after_s = 1.0;
    s.dig.build_s = 0.1;
    s.dig.walls.stone.work_s_per_unit = 0.1;
    s.dig.load_cells = 8;
    s.dig.crews = crews;
    s.dig.walls.stone.per_m3 = 1.0;
    s.dig.door = BuildCost { stock: BuildStock::Stone, qty: 1.0 };
    s.dig.shelter = ShelterShape { inner_x: inner, inner_z: inner, headroom: room, door_width: 0 };
    c
}

fn sim(w: u32, d: u32, config: FaunaConfig) -> Sim {
    Sim::new(world(w, d), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn state(sim: &Sim) -> ColonyState {
    colony::state(sim.fauna())
}

fn material(sim: &Sim, c: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the books close: {r:?}");
}

/// The flush's occupancy rule, restated: a body of disc radius `r` and height `h` with its feet
/// at `(x, y0, z)` (metres) is in cell `c` when their heights overlap and the disc reaches the
/// cell's column box. The world here is wide enough that nothing wraps.
fn in_cell(c: [u32; 3], (x, y0, z): (f64, f64, f64), r: f64, h: f64) -> bool {
    let (cy0, cy1) = (f64::from(c[1]) * V, f64::from(c[1] + 1) * V);
    if !(y0 < cy1 && y0 + h > cy0) {
        return false;
    }
    let qx = ((x - (f64::from(c[0]) + 0.5) * V).abs() - 0.5 * V).max(0.0);
    let qz = ((z - (f64::from(c[2]) + 0.5) * V).abs() - 0.5 * V).max(0.0);
    qx.hypot(qz) < r
}

/// The unbuilt wall and roof cells of building `b` colonist `id`'s body stands in.
fn in_the_way(sim: &Sim, b: u64, id: u64) -> Vec<[u32; 3]> {
    let a = sim.fauna().view().animal(id).expect("alive").clone();
    let phys = sim.fauna().config().founder(Founder::Colonist).body_at(a.body);
    let (r, h) = (phys.footprint_radius(), phys.height_m);
    let s = state(sim);
    s.buildings
        .get(b)
        .map(|bl| bl.cells.iter().filter(|c| !c.built && c.material != Material::Door && in_cell(c.cell, (a.pose.x, a.pose.y_m, a.pose.z), r, h)).map(|c| c.cell).collect())
        .unwrap_or_default()
}

/// Steps until building `b` is complete (at most `max`), checking each tick that no colonist
/// works a Build from inside one of its unbuilt wall or roof cells. The tick it completed.
fn build_out(sim: &mut Sim, b: u64, ids: &[u64], max: u64) -> Option<u64> {
    for t in 0..max {
        sim.step();
        for &id in ids {
            let job = colony::colonist(sim.fauna(), id).map(|x| x.1).expect("a colonist");
            if job.kind == JobKind::Build && job.phase == Phase::Work {
                let cells = in_the_way(sim, b, id);
                assert!(cells.is_empty(), "tick {t}: colonist {id} works a build standing in unbuilt cells {cells:?}");
            }
        }
        if state(sim).buildings.get(b).is_some_and(|x| x.complete) {
            return Some(t);
        }
    }
    None
}

fn report(sim: &Sim, b: u64, ids: &[u64]) -> String {
    let s = state(sim);
    let bl = s.buildings.get(b).expect("placed");
    let left: Vec<_> = bl.cells.iter().filter(|c| !c.built).map(|c| c.cell).take(12).collect();
    let who: Vec<_> = ids
        .iter()
        .map(|&id| {
            let a = sim.fauna().view().animal(id).map(|a| (a.pose.x / V, a.pose.z / V));
            (id, a, colony::colonist(sim.fauna(), id).map(|x| (x.1.kind, x.1.phase, x.1.target)), in_the_way(sim, b, id))
        })
        .collect();
    format!("{} of {} built; left (first 12) {left:?}; colonists {who:?}", bl.cells.iter().filter(|c| c.built).count(), bl.cells.len())
}

/// **Three crews build a full-size room to its door** (8 × 8 inside, the colonist's height of
/// headroom: the scale of the quick's shelter, where crews spread over a course meet in each
/// other's cells), three more colonists idle well away. Every planned cell becomes its
/// material, the building completes, no crew ever works from inside another unbuilt cell, and
/// the books close.
#[test]
fn three_crews_build_a_full_size_shelter_to_completion_from_clear_faces() {
    let mut sim = sim(48, 40, config(8, 3));
    let ids: Vec<u64> = (0..6u32).map(|k| sim.spawn_colonist(At::Face { x: 10 + 3 * k, y: FLOOR, z: 6 }, 0.0).expect("a colonist")).collect();
    let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Shelter, [18, FLOOR, 16], &sim.world().view());
    let cells: Vec<([u32; 3], Material)> = bp.cells.iter().map(|c| (c.cell, c.material)).collect();
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    blueprints::grant_supply(sim.fauna_mut(), b).unwrap();
    let done = build_out(&mut sim, b, &ids, 20 * 60 * u64::from(TICK_HZ));
    assert!(done.is_some(), "the shelter completes: {}", report(&sim, b, &ids));
    for (c, m) in cells {
        assert_eq!(material(&sim, c), m, "cell {c:?}");
    }
    assert!(state(&sim).designations.list.iter().all(|d| d.status == Status::Done), "its designations are done");
    closes(&sim);
}

/// **An idle colonist standing in the wall's line steps off it, and the wall closes.** One crew
/// builds a small room; a second colonist was left idle on a face of the wall's line before
/// the blueprint was placed (where a digger or hauler may end its job), so its body is in the
/// wall cells above that face. It must leave every unbuilt wall cell, and the shelter complete.
#[test]
fn an_idle_colonist_in_a_wall_cell_steps_off_and_the_shelter_completes() {
    let mut sim = sim(40, 32, config(3, 1));
    let origin = [18, FLOOR, 14];
    let builder = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 6 }, 0.0).expect("a colonist");
    // The shelter's left wall runs along x = origin.x; this face is in its line, mid-wall.
    let idler = sim.spawn_colonist(At::Face { x: origin[0], y: FLOOR, z: origin[2] + 2 }, 0.0).expect("a colonist");
    let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Shelter, origin, &sim.world().view());
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    assert!(!in_the_way(&sim, b, idler).is_empty(), "fixture: the idle colonist stands in the wall's cells");
    blueprints::grant_supply(sim.fauna_mut(), b).unwrap();
    let ids = [builder, idler];
    let done = build_out(&mut sim, b, &ids, 10 * 60 * u64::from(TICK_HZ));
    assert!(done.is_some(), "the shelter completes: {}", report(&sim, b, &ids));
    assert!(sim.fauna().view().animal(idler).is_some(), "the idle colonist is alive (never sealed into a wall)");
    closes(&sim);
}
