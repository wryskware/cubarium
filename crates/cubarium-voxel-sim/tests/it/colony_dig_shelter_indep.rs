//! **DIG-SHELTER-TESTS** (independent pass on DIG-SHELTER, 44500e2e): builders stay out of
//! their own walls, and an idle colonist in a wall line steps off it.
//!
//! The rules (from the brief, not from the implementation's output):
//! 1. a crew never does building work (`Build` in `Work`) while its body overlaps an unbuilt
//!    wall or roof cell of that building; a door cell lets bodies through;
//! 2. its standing face is never one of the building's own cells (no building from a wall or
//!    roof top);
//! 3. an idle colonist in an unbuilt wall or roof cell of an unfinished building walks off it
//!    with no order, to a place clear of *every* unfinished building's unbuilt cells, and the
//!    building then completes;
//! 4. several crews complete a building with stone supplied; no colonist is removed;
//! 5. stone is conserved, here by a census of every holder (and the books' `Residuals`).
//!
//! "In a cell" is the flush's occupancy rule, restated here from its meaning: the body's disc
//! (its footprint radius) reaches the cell's column box and their heights overlap. Geometry
//! (how many columns clear a body is) is derived at run time from the colonist's own body and
//! the arrival slack, never pinned. Tiny flat worlds at the shipped 0.125 m voxel; work times,
//! flush period, costs, crews and room shapes are explicit test inputs.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::{self as colony, blueprints, BuildingKind, ColonyState, DesignationKind, JobKind, Phase, ARRIVE_VOXELS};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, ShelterShape};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, Founder, TICK_HZ};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
/// The floor's support face: rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 3;
const MIN: u64 = 60 * TICK_HZ as u64;

fn world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: 24,
        depth: d,
        voxel_m: V,
        day: cubarium_voxel::weather::DayClock { mode: cubarium_voxel::weather::DayMode::Off, length_min: 120.0, ..Default::default() },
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

/// Explicit short work times, a flush every tick, a stone a cell, `crews` crews a building, a
/// room `ix` × `iz` inside with `headroom` cells.
fn config(ix: u32, iz: u32, headroom: u32, crews: u32) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 1.0 / f64::from(TICK_HZ);
    s.occupied_retry_s = 1.0;
    s.blocked_after_s = 1.0;
    s.dig.build_s = 0.1;
    s.dig.walls.stone.work_s_per_unit = 0.1;
    s.dig.load_cells = 8;
    s.dig.crews = crews;
    s.dig.refusals_max = 2;
    s.dig.walls.stone.per_m3 = 1.0;
    s.dig.door = BuildCost { stock: BuildStock::Stone, qty: 1.0 };
    s.dig.shelter = ShelterShape { inner_x: ix, inner_z: iz, headroom, door_width: 0 };
    c
}

/// Headroom of the colonist's own height (no body inside reaches the roof).
fn full_headroom(c: &FaunaConfig) -> u32 {
    (c.founder(Founder::Colonist).adult_height_m / V).ceil() as u32
}

fn sim(w: u32, d: u32, config: FaunaConfig) -> Sim {
    Sim::new(world(w, d), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn state(sim: &Sim) -> ColonyState {
    colony::state(sim.fauna())
}

/// Plan and place a shelter at `origin` with `cfg`'s shape (another building may use another
/// shape), supplied in full.
fn shelter(sim: &mut Sim, cfg: &FaunaConfig, origin: [u32; 3]) -> u64 {
    let bp = blueprints::plan(cfg, BuildingKind::Shelter, origin, &sim.world().view());
    let b = blueprints::place(sim.fauna_mut(), bp).expect("placed");
    blueprints::grant_supply(sim.fauna_mut(), b).expect("supplied");
    b
}

/// A colonist's disc radius and height, metres.
fn dims(sim: &Sim, id: u64) -> (f64, f64) {
    let a = sim.fauna().view().animal(id).expect("alive");
    let p = sim.fauna().config().founder(Founder::Colonist).body_at(a.body);
    (p.footprint_radius(), p.height_m)
}

/// How many columns off a cell's column a face must be for a body standing on it to be clear
/// of that column by `clear_m` (face centre to column box, horizontally).
fn columns_clear(clear_m: f64) -> u32 {
    (1u32..).find(|&k| (f64::from(k) - 0.5) * V >= clear_m).expect("finite")
}

/// The occupancy rule: a body of radius `r` and height `h`, feet at `(x, y0, z)`, is in cell
/// `c` (nothing wraps in these worlds).
fn in_cell(c: [u32; 3], (x, y0, z): (f64, f64, f64), r: f64, h: f64) -> bool {
    let (cy0, cy1) = (f64::from(c[1]) * V, f64::from(c[1] + 1) * V);
    if !(y0 < cy1 && y0 + h > cy0) {
        return false;
    }
    let qx = ((x - (f64::from(c[0]) + 0.5) * V).abs() - 0.5 * V).max(0.0);
    let qz = ((z - (f64::from(c[2]) + 0.5) * V).abs() - 0.5 * V).max(0.0);
    qx.hypot(qz) < r
}

/// The unbuilt cells of unfinished buildings `of` that colonist `id`'s body is in: `doors`
/// picks door cells, else wall and roof cells.
fn cells_in(sim: &Sim, of: &[u64], id: u64, doors: bool) -> Vec<(u64, [u32; 3])> {
    let a = sim.fauna().view().animal(id).expect("alive").clone();
    let (r, h) = dims(sim, id);
    let s = state(sim);
    let mut out = Vec::new();
    for &b in of {
        let Some(bl) = s.buildings.get(b).filter(|bl| !bl.complete) else { continue };
        for c in bl.cells.iter().filter(|c| !c.built && (c.material == Material::Door) == doors) {
            if in_cell(c.cell, (a.pose.x, a.pose.y_m, a.pose.z), r, h) {
                out.push((b, c.cell));
            }
        }
    }
    out
}

fn job(sim: &Sim, id: u64) -> colony::Job {
    colony::colonist(sim.fauna(), id).expect("a colonist").1
}

fn complete(sim: &Sim, b: u64) -> bool {
    state(sim).buildings.get(b).is_some_and(|x| x.complete)
}

/// The building colonist `id`'s Build job works, if any.
fn building_of(sim: &Sim, id: u64) -> Option<u64> {
    let d = job(sim, id).designation?;
    match state(sim).designations.list.iter().find(|x| x.id == d)?.kind {
        DesignationKind::Build { blueprint } => Some(blueprint),
        _ => None,
    }
}

/// Rules 1 and 2, checked on one tick: no crew working a Build is in an unbuilt wall or roof
/// cell of the building it works (of `buildings`), nor stands on one of that building's cells.
fn crews_clear(sim: &Sim, t: u64, buildings: &[u64], ids: &[u64]) {
    let s = state(sim);
    for &id in ids {
        let j = job(sim, id);
        if j.kind != JobKind::Build || j.phase != Phase::Work {
            continue;
        }
        let b = building_of(sim, id).expect("a Build job names its blueprint");
        assert!(buildings.contains(&b), "fixture: building {b} is watched");
        // Every watched building, not only its own: a body in another building's wall line
        // holds that building's flush too.
        let inside = cells_in(sim, buildings, id, false);
        assert!(inside.is_empty(), "tick {t}: colonist {id} works a build with its body in unbuilt cells {inside:?}");
        let site = sim.fauna().view().animal(id).expect("alive").site;
        let on = s.buildings.get(b).and_then(|bl| bl.cell([site.x, site.y, site.z]));
        assert!(on.is_none(), "tick {t}: colonist {id} works a build standing on building {b}'s cell {site:?} ({on:?})");
    }
}

/// Rule 5 by census: every stone the grants put in is in a built cell (and the world), an
/// unbuilt cell's supply, a hand or a loose item. Returns the census at completion, and asks
/// the books to close.
fn stone_census(sim: &Sim, buildings: &[u64], ids: &[u64]) -> u32 {
    let s = state(sim);
    assert!(s.stores.0.is_empty(), "fixture: no stores");
    let count = |h: &colony::Held| h.stock.cell_count().map_or(0, |(_, n)| n);
    let mut n = 0;
    for &b in buildings {
        let bl = s.buildings.get(b).expect("placed");
        for c in &bl.cells {
            let m = sim.world().view().material_at(i64::from(c.cell[0]), c.cell[1], c.cell[2]);
            assert_eq!(m.is_solid(), c.built, "cell {:?} built {} but the world holds {m:?}", c.cell, c.built);
            if c.built {
                assert_eq!(m, c.material, "cell {:?}", c.cell);
            }
            n += c.stock.as_ref().map_or(0, count);
        }
    }
    n += ids.iter().filter_map(|&id| colony::colonist(sim.fauna(), id)).filter_map(|x| x.2.load).map(|h| count(&h)).sum::<u32>();
    n += s.items.0.iter().map(|i| count(&i.stock)).sum::<u32>();
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the books close: {r:?}");
    n
}

fn cell_total(sim: &Sim, buildings: &[u64]) -> u32 {
    let s = state(sim);
    buildings.iter().map(|&b| s.buildings.get(b).expect("placed").cells.len() as u32).sum()
}

fn report(sim: &Sim, buildings: &[u64], ids: &[u64]) -> String {
    let s = state(sim);
    let left: Vec<_> = buildings
        .iter()
        .map(|&b| {
            let bl = s.buildings.get(b).expect("placed");
            (b, bl.cells.iter().filter(|c| c.built).count(), bl.cells.len())
        })
        .collect();
    let who: Vec<_> = ids
        .iter()
        .map(|&id| {
            let a = sim.fauna().view().animal(id).map(|a| (a.pose.x / V, a.pose.z / V));
            let j = job(sim, id);
            (id, a, j.kind, j.phase, j.blocked, cells_in(sim, buildings, id, false))
        })
        .collect();
    format!("built/total {left:?}; colonists {who:?}")
}

/// **Rules 1, 2, 4, 5: two crews that cross the footprint build a narrow room to completion,
/// never working with a body in another unbuilt cell.** The room is 2 × 2 inside, so no face
/// inside or one column off a wall is clear of the walls; both crews start on the far side
/// of the room from the first cells of the course, so their walk to them crosses the
/// footprint within reach of the cell. Catches a crew counted arrived "on the way" (within
/// reach of its cell and clear of that cell only) while its body is in the next cell of the
/// course, and work continuing from there.
#[test]
fn crews_crossing_a_narrow_room_never_work_from_inside_an_unbuilt_cell_and_finish_it() {
    let base = FaunaConfig::default();
    let mut sim = sim(36, 22, config(2, 2, full_headroom(&base), 2));
    let ids: Vec<u64> = [8u32, 12].iter().map(|&z| sim.spawn_colonist(At::Face { x: 26, y: FLOOR, z }, 0.0).expect("a colonist")).collect();
    let cfg = sim.fauna().config().clone();
    let b = shelter(&mut sim, &cfg, [12, FLOOR, 8]);
    let total = cell_total(&sim, &[b]);
    let mut done = None;
    for t in 0..20 * MIN {
        sim.step();
        crews_clear(&sim, t, &[b], &ids);
        if complete(&sim, b) {
            done = Some(t);
            break;
        }
    }
    assert!(done.is_some(), "the room completes: {}", report(&sim, &[b], &ids));
    assert!(ids.iter().all(|&id| sim.fauna().view().animal(id).is_some()), "no colonist is removed");
    assert_eq!(stone_census(&sim, &[b], &ids), total, "every granted stone is accounted for");
}

/// **Rule 2: a crew never builds the roof from the roof.** A low room (one cell of headroom)
/// whose built roof top is a step up from the floor for this test's colonist, so the roof's
/// built cells are walkable faces right beside the next roof cell, nearer than any face on
/// the ground clear of the unbuilt roof. Every working crew stands off the building's cells,
/// and the room still completes (from the ground).
#[test]
fn a_crew_never_stands_on_the_buildings_own_cells_even_when_the_roof_is_walkable() {
    let mut cfg = config(1, 1, 1, 2);
    let up_cells = 2u32;
    cfg.founders[Founder::Colonist.index()].step_up_m = f64::from(up_cells) * V;
    cfg.founders[Founder::Colonist.index()].climbs_walls = false;
    // The roof's top face is `headroom + 1` cells above the floor's: within a step.
    assert!(cfg.founder(Founder::Colonist).step_limits(V).up >= cfg.settlement.dig.shelter.headroom + 1, "fixture: the roof is a step up");
    let mut sim = sim(36, 22, cfg.clone());
    let ids: Vec<u64> = [6u32, 14].iter().map(|&z| sim.spawn_colonist(At::Face { x: 24, y: FLOOR, z }, 0.0).expect("a colonist")).collect();
    let b = shelter(&mut sim, &cfg, [14, FLOOR, 9]);
    let total = cell_total(&sim, &[b]);
    let mut done = None;
    for t in 0..10 * MIN {
        sim.step();
        crews_clear(&sim, t, &[b], &ids);
        if complete(&sim, b) {
            done = Some(t);
            break;
        }
    }
    assert!(done.is_some(), "the room completes: {}", report(&sim, &[b], &ids));
    assert_eq!(stone_census(&sim, &[b], &ids), total, "every granted stone is accounted for");
}

/// **Rule 3 with two buildings: an idle colonist in building A's wall steps to a face clear of
/// both, not into building B.** B's near wall runs exactly as many columns off A's wall as a
/// body needs to clear it, so the nearest face clear of A alone is in B's wall line; A is
/// narrow enough that no face inside it is clear. Both are supplied with crews of their own;
/// the idler is given no order. Checks: it walks (a WalkTo it was not ordered), its walk ends
/// clear of every unbuilt wall and roof cell of both, both buildings complete, nobody is
/// removed, and the stone balances. Catches the step-off missing, landing beside A's wall
/// (clear of A's cells but not of the body), and landing in B's wall line.
#[test]
fn an_idle_colonist_in_one_wall_steps_clear_of_every_unfinished_building_and_both_complete() {
    let base = FaunaConfig::default();
    let room = full_headroom(&base);
    // The colonist's own clearance (body disc plus an arrival's slack), in columns.
    let r = base.founder(Founder::Colonist).adult_body().footprint_radius();
    let kc = columns_clear(r + ARRIVE_VOXELS * V);
    assert!(kc >= 2, "fixture: a face beside a wall is not clear of it (kc = {kc})");
    // A: no inside face clear of its walls (inside, every face is within kc − 1 of one).
    let a_in = 2 * (kc - 1);
    let a_cfg = config(a_in, a_in, room, 1);
    // B: narrow, long in z, its right wall kc columns left of A's left wall, spanning the
    // idler's z by kc each way.
    let (ax, az) = (6 + 2 * kc + 4, 2 * kc + 2);
    let a_outer = a_in + 2;
    let idler_z = az + a_outer / 2 - 1;
    let b_outer_z = a_outer + 4 * kc;
    let b_cfg = config(2, b_outer_z - 2, room, 1);
    let (bx, bz) = (ax - kc - 3, az - 2 * kc);
    assert!(bz + b_outer_z > idler_z + kc && bz + 1 < idler_z - kc, "fixture: B's right wall spans the idler's z by kc each way");
    let mut sim = sim(ax + 24, bz + b_outer_z + 12, config(2, 2, room, 1));
    let builders: Vec<u64> = [az, az + a_outer].iter().map(|&z| sim.spawn_colonist(At::Face { x: ax + a_outer + 8, y: FLOOR, z }, 0.0).expect("a colonist")).collect();
    let idler = sim.spawn_colonist(At::Face { x: ax, y: FLOOR, z: idler_z }, 0.0).expect("a colonist");
    let a = shelter(&mut sim, &a_cfg, [ax, FLOOR, az]);
    let b = shelter(&mut sim, &b_cfg, [bx, FLOOR, bz]);
    let both = [a, b];
    let ids: Vec<u64> = builders.iter().copied().chain([idler]).collect();
    // The fixture: the idler is in A's wall and in no cell of B; B's right wall is at x = ax − kc.
    let start = cells_in(&sim, &both, idler, false);
    assert!(!start.is_empty() && start.iter().all(|(on, _)| *on == a), "fixture: the idler stands in A's wall only: {start:?}");
    assert!(state(&sim).buildings.get(b).expect("B").cells.iter().any(|c| c.cell[0] == ax - kc && c.cell[2] == idler_z), "fixture: B's wall line is kc columns off A's");
    let total = cell_total(&sim, &both);
    let (mut walked, mut landed) = (false, None);
    let mut done = None;
    for t in 0..30 * MIN {
        sim.step();
        crews_clear(&sim, t, &both, &builders);
        let k = job(&sim, idler).kind;
        if k == JobKind::WalkTo {
            walked = true;
        } else if walked && landed.is_none() {
            let a = sim.fauna().view().animal(idler).expect("alive");
            let at = (a.pose.x / V, a.pose.z / V);
            let inside = cells_in(&sim, &both, idler, false);
            assert!(inside.is_empty(), "tick {t}: the idler's walk ended at {at:?} with its body in unbuilt cells {inside:?}");
            landed = Some((t, at));
        }
        if landed.is_none() && !walked {
            assert!(t < 10 * u64::from(TICK_HZ), "the idler is still idle in A's wall after 10 s: {}", report(&sim, &both, &ids));
        }
        if both.iter().all(|&x| complete(&sim, x)) {
            done = Some(t);
            break;
        }
    }
    assert!(walked && landed.is_some(), "the idler walked off with no order: {}", report(&sim, &both, &ids));
    assert!(done.is_some(), "both buildings complete: {}", report(&sim, &both, &ids));
    assert!(ids.iter().all(|&id| sim.fauna().view().animal(id).is_some()), "no colonist is removed");
    assert_eq!(stone_census(&sim, &both, &ids), total, "every granted stone is accounted for");
}

/// **Rule 1's door clause through the step-off: a doorway is not in the way.** An idle
/// colonist stands centred in a shelter's doorway (in its unbuilt door cells, in none of its
/// wall or roof cells) while a crew works the walls. It is never sent off with a walk: a door
/// cell lets a body through. Catches door cells counted as blocking (that would also keep
/// crews from passing the doorway to an inside face).
#[test]
fn an_idle_colonist_in_the_doorway_is_not_walked_off_it() {
    let base = FaunaConfig::default();
    let cfg = config(3, 3, full_headroom(&base), 1);
    let door = blueprints::door_width(&cfg, V);
    let mut sim = sim(36, 24, cfg.clone());
    let origin = [14, FLOOR, 10];
    let builder = sim.spawn_colonist(At::Face { x: 26, y: FLOOR, z: 14 }, 0.0).expect("a colonist");
    let b = shelter(&mut sim, &cfg, origin);
    let doors: Vec<[u32; 3]> = state(&sim).buildings.get(b).expect("placed").cells.iter().filter(|c| c.material == Material::Door).map(|c| c.cell).collect();
    let xs: Vec<u32> = doors.iter().map(|c| c[0]).collect();
    let (x0, x1) = (*xs.iter().min().expect("a door"), *xs.iter().max().expect("a door"));
    assert_eq!(x1 - x0 + 1, door, "fixture: the doorway is door_width wide");
    assert_eq!(door % 2, 1, "fixture: an odd doorway has a centre column");
    let idler = sim.spawn_colonist(At::Face { x: (x0 + x1) / 2, y: FLOOR, z: origin[2] }, 0.0).expect("a colonist");
    assert!(cells_in(&sim, &[b], idler, false).is_empty(), "fixture: the idler is in no wall or roof cell");
    assert!(!cells_in(&sim, &[b], idler, true).is_empty(), "fixture: the idler is in the door cells");
    for t in 0..20 * u64::from(TICK_HZ) {
        sim.step();
        crews_clear(&sim, t, &[b], &[builder]);
        let k = job(&sim, idler).kind;
        assert_ne!(k, JobKind::WalkTo, "tick {t}: the colonist in the doorway was walked off it: {}", report(&sim, &[b], &[builder, idler]));
    }
}

/// **Rule 3 when every crew is busy: a colonist that comes to stand idle in the wall line
/// after the crews took their jobs still walks off it, and the room completes.** (No open
/// designation then names work for it.) One crew; the idler appears in the left wall's line
/// a tick after the crew took the only Build designation and before any cell is built.
#[test]
fn a_colonist_idle_in_the_wall_after_the_crews_are_busy_still_steps_off_and_the_room_completes() {
    let base = FaunaConfig::default();
    let cfg = config(3, 3, full_headroom(&base), 1);
    let mut sim = sim(36, 24, cfg.clone());
    let origin = [14, FLOOR, 10];
    let builder = sim.spawn_colonist(At::Face { x: 26, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    let b = shelter(&mut sim, &cfg, origin);
    let mut t0 = 0;
    while job(&sim, builder).kind != JobKind::Build {
        sim.step();
        t0 += 1;
        assert!(t0 < 5 * u64::from(TICK_HZ), "fixture: the crew takes the build");
    }
    assert!(state(&sim).buildings.get(b).expect("placed").cells.iter().all(|c| !c.built), "fixture: nothing is built yet");
    let idler = sim.spawn_colonist(At::Face { x: origin[0], y: FLOOR, z: origin[2] + 2 }, 0.0).expect("a colonist");
    assert!(!cells_in(&sim, &[b], idler, false).is_empty(), "fixture: the idler stands in the wall's cells");
    let ids = [builder, idler];
    let (mut left, mut done) = (None, None);
    for t in 0..20 * MIN {
        sim.step();
        crews_clear(&sim, t, &[b], &[builder]);
        if left.is_none() && cells_in(&sim, &[b], idler, false).is_empty() {
            left = Some(t);
        }
        if complete(&sim, b) {
            done = Some(t);
            break;
        }
    }
    assert!(left.is_some(), "the idler left the wall's cells: {}", report(&sim, &[b], &ids));
    assert!(done.is_some(), "the room completes: {}", report(&sim, &[b], &ids));
    assert!(sim.fauna().view().animal(idler).is_some(), "the idler is not removed");
    let total = cell_total(&sim, &[b]);
    assert_eq!(stone_census(&sim, &[b], &ids), total, "every granted stone is accounted for");
}
