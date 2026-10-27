//! **DIG-CLOSE-TESTS** (independent pass on DIG-CLOSE): dig and dump conserve every cell and
//! every parcel whatever the load, a dump rises a whole course at a time, and a dig or fill
//! travel has arrived once the body is within reach of its cell.
//!
//! Expectations are hand-worked from the rules, never read off a run:
//! - **cells** by a census of the world's materials against every holder of a cells stock
//!   (stores, loose items, ops, hands), every tick, not the colony's own ledger;
//! - **parcels** by the plants' own books: what the plants booked out to the colony less what
//!   came back must equal, component by component, what the colony's stocks still carry;
//! - **courses** by the tick each dump cell turned solid;
//! - **arrival** by where the body stands while it works: inside reach of the cell already, it
//!   does not walk to the route's exact standing face first.
//!
//! Tiny flat worlds at the shipped 0.125 m voxel; work times, reach, loads and the flush period
//! are explicit test inputs (never the shipped values). `Residuals` closing is asked as well
//! (it covers the world's water), but no test relies on it alone.

use std::collections::BTreeMap;

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::jobs::dig;
use cubarium_voxel_colony::{self as colony, place_store, ColonyState, JobKind, Status, Stock};
use cubarium_voxel_fauna::{Fauna, FaunaConfig, TICK_HZ};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site, Taken};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
/// The floor's support face: rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 3;
const H: u32 = 24;
const W: u32 = 32;
const D: u32 = 24;

type Cell = [u32; 3];

/// A flat floor, plus `extra` cells set to their material.
fn world(extra: &[(Cell, Material)]) -> World {
    let mut world = World::empty(VoxelConfig {
        width: W,
        height: H,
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
    for &([x, y, z], m) in extra {
        world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
    }
    world
}

/// Explicit short work times, a flush every tick, `load` cells a carry, `reach` metres.
fn config(load: u32, reach: f64) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 1.0 / f64::from(TICK_HZ);
    s.occupied_retry_s = 1.0;
    s.blocked_after_s = 2.0;
    s.reach_m = reach;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = load;
    s.dig.crews = 1;
    c
}

fn sim(world: World, flora: Flora, config: FaunaConfig) -> Sim {
    Sim::new(world, flora, Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn material(sim: &Sim, c: Cell) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn state(sim: &Sim) -> ColonyState {
    colony::state(sim.fauna())
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the books close: {r:?}");
}

fn idle_and_empty(sim: &Sim, id: u64) -> bool {
    colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == JobKind::Idle && c.load.is_none())
}

/// Every cells (or other) stock the colony holds: store lots, loose items, ops, hands.
fn stocks(sim: &Sim) -> Vec<Stock> {
    let s = state(sim);
    let mut out: Vec<Stock> = Vec::new();
    out.extend(s.stores.0.iter().flat_map(|st| st.lots.iter()).map(|h| h.stock.clone()));
    out.extend(s.items.0.iter().map(|i| i.stock.stock.clone()));
    out.extend(s.ops.0.values().filter_map(|o| o.stock.as_ref()).map(|h| h.stock.clone()));
    out.extend(colony::colonists(sim.fauna()).iter().filter_map(|(id, _)| colony::colonist(sim.fauna(), *id)).filter_map(|c| c.2.load).map(|h| h.stock));
    out
}

/// Cells of `m` the colony holds, every holder.
fn held(sim: &Sim, m: Material) -> u64 {
    stocks(sim).iter().filter_map(|s| s.cell_count()).filter(|(k, _)| *k == m).map(|(_, n)| u64::from(n)).sum()
}

/// Cells of `m` the colony holds loose.
fn loose(sim: &Sim, m: Material) -> u64 {
    state(sim).items.0.iter().filter_map(|i| i.stock.stock.cell_count()).filter(|(k, _)| *k == m).map(|(_, n)| u64::from(n)).sum()
}

/// Cells of `m` in the world, by a scan.
fn in_world(sim: &Sim, m: Material) -> u64 {
    let v = sim.world().view();
    let mut n = 0;
    for z in 0..D {
        for y in 0..H {
            for x in 0..W {
                n += u64::from(v.material_at(i64::from(x), y, z) == m);
            }
        }
    }
    n
}

/// **Parcels conserved through the colony**: what the plants booked out to it less what they
/// booked back equals what the colony's stocks carry now, organic, mineral and energy.
fn parcels_conserved(sim: &Sim, when: &str) -> [f64; 3] {
    let l = sim.flora().view().ledger;
    let net = [l.colony_organic_out - l.colony_organic_in, l.colony_mineral_out - l.colony_mineral_in, l.colony_energy_out - l.colony_energy_in];
    let mut carried = Taken::default();
    for s in stocks(sim) {
        let t = s.taken(sim.flora().config());
        carried.organic += t.organic;
        carried.mineral += t.mineral;
        carried.energy += t.energy;
    }
    let carried = [carried.organic, carried.mineral, carried.energy];
    let scale = [l.colony_organic_out, l.colony_mineral_out, l.colony_energy_out];
    for k in 0..3 {
        assert!(net[k].is_finite() && carried[k].is_finite(), "{when}: finite");
        // Sums of a few dozen parcels: rounding is ~1e-15 of the flow; 1e-9 is far above it
        // and far below any one parcel the fixtures lay (≥ 1e-3).
        assert!((net[k] - carried[k]).abs() <= 1e-9 * scale[k].max(1.0), "{when}: component {k}: plants' net out {} but the colony carries {}", net[k], carried[k]);
    }
    [l.colony_organic_out, l.colony_mineral_out, l.colony_energy_out]
}

/// Litter (organic, mineral, energy all non-zero) on each listed face.
fn litter_on(flora: &mut Flora, faces: &[Cell]) {
    for &[x, y, z] in faces {
        assert!(flora.deposit(Site { x, y, z }, Deposit { kind: DepositKind::Carrion, organic: 0.05, mineral: 0.01, energy: 0.4 }), "fixture: carrion on {x},{y},{z}");
    }
}

fn top_of(c: Cell) -> [f64; 3] {
    [(f64::from(c[0]) + 0.5) * V, f64::from(c[1] + 1) * V, (f64::from(c[2]) + 0.5) * V]
}

// ------------------------------------------------------------------ the 3×3×3 bank

/// What a bank run saw.
struct BankRun {
    sim: Sim,
    dig: u64,
    dump: u64,
    /// The tick each bank cell turned air, each dump cell solid.
    dug_at: BTreeMap<Cell, u64>,
    filled_at: BTreeMap<Cell, u64>,
}

const BANK_X: u32 = 14;
const BANK_Z: u32 = 9;
const DUMP_X: u32 = 14;
const DUMP_Z: u32 = 15;

/// The bank: a 3×3 footprint three high on the floor, rock at the bottom, two courses of soil
/// over it (18 soil, 9 rock).
fn bank() -> Vec<(Cell, Material)> {
    let mut out = Vec::new();
    for dy in 1..=3 {
        for dz in 0..3 {
            for dx in 0..3 {
                let m = if dy == 1 { Material::Rock } else { Material::Soil };
                out.push(([BANK_X + dx, FLOOR + dy, BANK_Z + dz], m));
            }
        }
    }
    out
}

/// The dump: a 3×3 footprint two courses high on the floor, room for exactly the bank's soil.
fn dump_cells() -> Vec<Cell> {
    let mut out = Vec::new();
    for dy in 1..=2 {
        for dz in 0..3 {
            for dx in 0..3 {
                out.push([DUMP_X + dx, FLOOR + dy, DUMP_Z + dz]);
            }
        }
    }
    out
}

/// **One colonist digs the 3×3×3 bank with `load` cells a carry**: stone to a store, spoil to
/// the dump. Every tick the world's soil and rock plus the colony's are what they were at the
/// start (no cell made or lost), and the plants' net flow to the colony is what the colony
/// carries (no parcel lost).
fn dig_the_bank(load: u32) -> BankRun {
    let cells = bank();
    let mut flora = Flora::new(FloraConfig::default());
    let tops: Vec<Cell> = (0..3).flat_map(|dz| (0..3).map(move |dx| [BANK_X + dx, FLOOR + 3, BANK_Z + dz])).collect();
    litter_on(&mut flora, &tops);
    let mut sim = sim(world(&cells), flora, config(load, 0.5));
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    place_store(sim.fauna_mut(), top_of([9, FLOOR, 5]), V, 100.0).unwrap();
    sim.step();
    let (soil0, rock0) = (in_world(&sim, Material::Soil) + held(&sim, Material::Soil), in_world(&sim, Material::Rock) + held(&sim, Material::Rock));
    let bank_cells: Vec<Cell> = cells.iter().map(|(c, _)| *c).collect();
    let dump = dump_cells();
    let dg = dig::designate_dig(sim.fauna_mut(), bank_cells.clone()).unwrap();
    let dp = dig::designate_dump(sim.fauna_mut(), dump.clone()).unwrap();
    let (mut dug_at, mut filled_at) = (BTreeMap::new(), BTreeMap::new());
    for _ in 0..8000 {
        sim.step();
        let t = sim.world().tick();
        for &c in &bank_cells {
            if material(&sim, c) == Material::Air {
                dug_at.entry(c).or_insert(t);
            }
        }
        for &c in &dump {
            if material(&sim, c).is_solid() {
                filled_at.entry(c).or_insert(t);
            }
        }
        let when = format!("load {load}, tick {t}");
        assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "{when}: soil conserved");
        assert_eq!(in_world(&sim, Material::Rock) + held(&sim, Material::Rock), rock0, "{when}: rock conserved");
        parcels_conserved(&sim, &when);
        if dug_at.len() == bank_cells.len() && filled_at.len() == dump.len() && idle_and_empty(&sim, id) {
            break;
        }
    }
    BankRun { sim, dig: dg, dump: dp, dug_at, filled_at }
}

/// The end state every load must reach: the whole bank dug (the rock too, once the soil over it
/// was gone, never from under it), the dump exactly full and done, the nine rock cells in the
/// store, nothing in the hands or loose, the bank faces' parcels taken and all accounted.
fn bank_done(load: u32) {
    let run = dig_the_bank(load);
    let sim = &run.sim;
    let missing: Vec<Cell> = bank().iter().map(|(c, _)| *c).filter(|c| !run.dug_at.contains_key(c)).collect();
    assert!(missing.is_empty(), "load {load}: bank cells never dug {missing:?}");
    for (c, _) in bank() {
        if c[1] < FLOOR + 3 {
            let above = [c[0], c[1] + 1, c[2]];
            assert!(run.dug_at[&c] > run.dug_at[&above], "load {load}: {c:?} dug at {} before the cell over it at {}", run.dug_at[&c], run.dug_at[&above]);
        }
    }
    let empty: Vec<Cell> = dump_cells().into_iter().filter(|c| material(sim, *c) != Material::Soil).collect();
    assert!(empty.is_empty(), "load {load}: dump cells left empty {empty:?} (18 soil dug, 18 cells of room)");
    let s = state(sim);
    assert_eq!(s.designations.get(run.dig).map(|d| d.status), Some(Status::Done), "load {load}: the dig is done");
    assert_eq!(s.designations.get(run.dump).map(|d| d.status), Some(Status::Done), "load {load}: the dump is full");
    assert_eq!(held(sim, Material::Soil), 0, "load {load}: no spoil left held");
    let stone: u64 = s.stores.0.iter().flat_map(|st| st.lots.iter()).filter_map(|h| h.stock.cell_count()).filter(|(m, _)| *m == Material::Rock).map(|(_, n)| u64::from(n)).sum();
    assert_eq!(stone, 9, "load {load}: the bank's nine rock cells in the store");
    let out = parcels_conserved(sim, &format!("load {load}, end"));
    assert!(out[0] > 0.0 && out[2] > 0.0, "fixture: the bank's faces gave the colony their carrion ({out:?})");
    closes(sim);
}

/// **Loads of one cell**: the bank dug and dumped whole (cells and parcels exact every tick).
#[test]
fn a_bank_dug_in_one_cell_loads_conserves_every_cell_and_parcel() {
    bank_done(1);
}

/// **Loads of two**: a committed dump of a two-cell load gives the second cell back to the hands.
#[test]
fn a_bank_dug_in_two_cell_loads_conserves_every_cell_and_parcel() {
    bank_done(2);
}

/// **Loads of three** (18 soil: six full loads; the rock layer's nine: three).
#[test]
fn a_bank_dug_in_three_cell_loads_conserves_every_cell_and_parcel() {
    bank_done(3);
}

/// **Loads of four** (18 soil: four full loads and a last of two; nine rock: a last of one).
#[test]
fn a_bank_dug_in_four_cell_loads_conserves_every_cell_and_parcel() {
    bank_done(4);
}

/// **A dump rises a whole course at a time**: every first-course cell of the 3×3×2 dump is
/// filled before any second-course cell, though a second-course cell over the near row is a
/// shorter walk than the far row's first course. (Ranked by distance alone, the near cells
/// stack before the far ones have a course.) Loads of three, so one carry spans several cells.
#[test]
fn a_two_course_dump_fills_every_first_course_cell_before_any_second() {
    let run = dig_the_bank(3);
    let first: Vec<(Cell, u64)> = run.filled_at.iter().filter(|(c, _)| c[1] == FLOOR + 1).map(|(c, t)| (*c, *t)).collect();
    let second: Vec<(Cell, u64)> = run.filled_at.iter().filter(|(c, _)| c[1] == FLOOR + 2).map(|(c, t)| (*c, *t)).collect();
    assert_eq!(first.len(), 9, "the first course filled: {first:?}");
    assert!(!second.is_empty(), "fixture: the second course got spoil too: {:?}", run.filled_at);
    let last_first = first.iter().map(|(_, t)| *t).max().unwrap();
    let first_second = second.iter().min_by_key(|(_, t)| *t).unwrap();
    assert!(last_first < first_second.1, "a second-course cell {:?} filled at tick {} before the first course closed at {last_first}: {first:?}", first_second.0, first_second.1);
}

// ------------------------------------------------------------------ a dump too small

/// **A load larger than the dump's room**: four soil cells dug in one carry of four, a dump of
/// two cells. Hand-worked: two cells go in the dump (it is done, exactly full), the other two
/// come back to the hands one by one and, with nowhere to go, are set down loose; every tick
/// the soil and the parcels are whole. (Where the overflow lies, and whether the dig then shows
/// blocked, is left open: the module note says "at the last dig cell", the boundary puts a
/// delivery's set-down where the body stands.)
#[test]
fn a_load_larger_than_the_dumps_room_fills_it_and_sets_the_rest_down_whole() {
    let bank = [[14, FLOOR, 10], [15, FLOOR, 10], [14, FLOOR, 11], [15, FLOOR, 11]];
    let dump = [[10, FLOOR + 1, 16], [11, FLOOR + 1, 16]];
    let mut flora = Flora::new(FloraConfig::default());
    litter_on(&mut flora, &bank);
    let mut sim = sim(world(&[]), flora, config(4, 0.5));
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    sim.step();
    let soil0 = in_world(&sim, Material::Soil) + held(&sim, Material::Soil);
    let dg = dig::designate_dig(sim.fauna_mut(), bank.to_vec()).unwrap();
    let dp = dig::designate_dump(sim.fauna_mut(), dump.to_vec()).unwrap();
    for _ in 0..3000 {
        sim.step();
        let when = format!("tick {}", sim.world().tick());
        assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "{when}: soil conserved");
        parcels_conserved(&sim, &when);
        if bank.iter().all(|&c| material(&sim, c) == Material::Air) && loose(&sim, Material::Soil) == 2 && idle_and_empty(&sim, id) {
            break;
        }
    }
    for c in bank {
        assert_eq!(material(&sim, c), Material::Air, "bank cell {c:?} dug");
    }
    for c in dump {
        assert_eq!(material(&sim, c), Material::Soil, "dump cell {c:?} filled");
    }
    assert_eq!(held(&sim, Material::Soil), 2, "the two cells the dump had no room for are still held");
    assert_eq!(loose(&sim, Material::Soil), 2, "and set down loose");
    let s = state(&sim);
    assert_eq!(s.designations.get(dp).map(|d| d.status), Some(Status::Done), "the dump is full");
    assert!(s.designations.get(dg).is_some(), "the dig is still listed");
    let out = parcels_conserved(&sim, "end");
    assert!(out[0] > 0.0, "fixture: the bank's faces gave the colony their carrion");
    closes(&sim);
}

/// Overflow returns inside the last excavated cell, where `loose_cells` counts it.
/// A standing-face drop would miss that designation and could leave it falsely done.
#[test]
fn colony_dig_overflow_returns_to_last_dug_cell_then_haul_clears_it() {
    dig_overflow(false);
}

#[test]
fn colony_dig_overflow_unreachable_return_sets_down_at_body() {
    dig_overflow(true);
}

fn dig_overflow(block_return: bool) {
    let bank = [[14, FLOOR, 10], [15, FLOOR, 10], [14, FLOOR, 11], [15, FLOOR, 11]];
    let dump = [[10, FLOOR + 1, 16], [11, FLOOR + 1, 16]];
    let mut flora = Flora::new(FloraConfig::default());
    litter_on(&mut flora, &bank);
    let mut knobs = config(4, 0.25);
    knobs.settlement.sleep.go_below = 0.0;
    let mut sim = sim(world(&[]), flora, knobs);
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).unwrap();
    sim.step();
    let soil0 = in_world(&sim, Material::Soil) + held(&sim, Material::Soil);
    let dg = dig::designate_dig(sim.fauna_mut(), bank.to_vec()).unwrap();
    dig::designate_dump(sim.fauna_mut(), dump.to_vec()).unwrap();
    let mut last_dug = None;
    let mut dug = [false; 4];
    let mut returned_with_load = false;
    let mut return_blocked = false;
    for _ in 0..400 {
        sim.step();
        let when = format!("tick {}", sim.world().tick());
        assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "{when}: soil conserved");
        parcels_conserved(&sim, &when);
        closes(&sim);
        for (i, c) in bank.iter().enumerate() {
            if !dug[i] && material(&sim, *c) == Material::Air {
                dug[i] = true;
                last_dug = Some(*c);
            }
        }
        if block_return && !return_blocked && dump.iter().all(|&c| material(&sim, c) == Material::Soil) {
            // The carrier is at the distant dump. Raise rock over every nearby standing
            // face at the excavation, leaving no face in reach of the last dug cell.
            let [lx, _, lz] = last_dug.unwrap();
            for x in lx - 3..=lx + 3 {
                for z in lz - 3..=lz + 3 {
                    for y in FLOOR + 1..=FLOOR + 8 {
                        sim.world_mut().apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
                    }
                }
            }
            return_blocked = true;
        }
        if dump.iter().all(|&c| material(&sim, c) == Material::Soil) {
            let (_, job, carry, _) = colony::colonist(sim.fauna(), id).unwrap();
            returned_with_load |= job.phase == colony::Phase::Deliver && carry.load.is_some();
        }
        if loose(&sim, Material::Soil) == 2 && idle_and_empty(&sim, id) { break; }
    }
    assert!(dug.iter().all(|d| *d), "fixture: every bank cell dug");
    assert!(dump.iter().all(|&c| material(&sim, c) == Material::Soil), "fixture: dump filled");
    assert_eq!(loose(&sim, Material::Soil), 2, "overflow is set down without waiting for another dump");
    let last = last_dug.unwrap();
    let s = state(&sim);
    if block_return {
        assert!(return_blocked, "fixture: the return was blocked after dumping");
        assert!(idle_and_empty(&sim, id), "the fallback leaves no loaded colonist waiting");
        for item in &s.items.0 {
            let at = item.at.map(|x| (x / V).floor() as u32);
            assert_ne!(at, last, "unreachable spoil is never placed remotely at the dig");
            assert!(dump.iter().any(|c| c[0].abs_diff(at[0]) <= 1 && c[2].abs_diff(at[2]) <= 1), "fallback spoil stays at the carrier by the dump: {at:?}");
        }
        return;
    }
    for item in &s.items.0 {
        assert_eq!(item.at.map(|x| (x / V).floor() as u32), last, "overflow belongs inside the last dug cell, away from the dump");
    }
    assert!(returned_with_load, "overflow is carried back before it is set down");
    let d = s.designations.get(dg).unwrap();
    assert_eq!(d.blocked, Some(colony::Blocked::NoStoreRoom));
    assert_ne!(d.status, Status::Done, "loose spoil blocks the dig");
    assert!(parcels_conserved(&sim, "loose")[0] > 0.0, "fixture: nonempty parcels");
    let more = [[12, FLOOR + 1, 16], [13, FLOOR + 1, 16]];
    dig::designate_dump(sim.fauna_mut(), more.to_vec()).unwrap();
    for _ in 0..400 {
        sim.step();
        let when = format!("haul tick {}", sim.world().tick());
        assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "{when}: soil conserved");
        parcels_conserved(&sim, &when);
        closes(&sim);
        if more.iter().all(|&c| material(&sim, c) == Material::Soil) && held(&sim, Material::Soil) == 0 { break; }
    }
    assert!(more.iter().all(|&c| material(&sim, c) == Material::Soil), "haul fills the new dump cells");
    assert_eq!(held(&sim, Material::Soil), 0, "haul clears the loose overflow");
    let s = state(&sim);
    let d = s.designations.get(dg).unwrap();
    assert_eq!(d.blocked, None);
    assert_eq!(d.status, Status::Done);
}

// ------------------------------------------------------------------ arrival within reach

/// **A dig and a fill arrive where the body already stands within reach.** Reach 0.5 m (4
/// voxels). The colonist stands on face (10, ·, 10); the dig cell is three voxels along x, the
/// dump cell three along z, both inside reach and the body clear of the dump cell (edge 2.5
/// voxels away, more than its 1-voxel radius and half a voxel's slack). Each cell's own nearest
/// standing face is elsewhere (one voxel from the dig cell, two from the dump cell), so a travel
/// that waits for that exact face walks; one that has arrived within reach digs and dumps from
/// where it stands. Hand-worked: both commit and the body never moves more than a quarter voxel.
#[test]
fn a_dig_and_a_dump_within_reach_are_worked_without_walking_to_the_exact_face() {
    let dig_cell = [13, FLOOR, 10];
    let dump_cell = [10, FLOOR + 1, 13];
    let mut sim = sim(world(&[]), Flora::new(FloraConfig::default()), config(1, 0.5));
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    sim.step();
    let pose = |sim: &Sim| sim.fauna().view().animal(id).map(|a| (a.pose.x, a.pose.z)).expect("alive");
    dig::designate_dig(sim.fauna_mut(), vec![dig_cell]).unwrap();
    dig::designate_dump(sim.fauna_mut(), vec![dump_cell]).unwrap();
    let start = pose(&sim);
    let mut far = 0.0_f64;
    for _ in 0..600 {
        sim.step();
        let p = pose(&sim);
        far = far.max((p.0 - start.0).hypot(p.1 - start.1));
        if material(&sim, dump_cell) == Material::Soil && idle_and_empty(&sim, id) {
            break;
        }
    }
    assert_eq!(material(&sim, dig_cell), Material::Air, "dug from where it stands");
    assert_eq!(material(&sim, dump_cell), Material::Soil, "dumped from where it stands");
    assert!(far <= 0.25 * V, "the body walked {:.2} voxels: it went to the exact standing face though already within reach", far / V);
    closes(&sim);
}

/// **A dig cell whose only standing face is across the ring's seam is dug from there.** Reach
/// 0.15 m (1.2 voxels): only a cell's four side faces are in reach. The cell is at x = 0; a rock
/// wall six cells high stands on x = 1 (z 6..=14): it covers the x = 1 face, its top is 0.75 m
/// above the cell's bottom (out of reach), and the colonist's 1-voxel radius cannot stand on the
/// z ± 1 faces at x = 0 beside it. The one standing face left is (31, ·, 10), across the seam,
/// 1.5 voxels clear of the wall. The colonist starts on that side. Hand-worked: the cell is dug.
#[test]
fn a_dig_cell_reachable_only_across_the_seam_is_dug() {
    let c = [0, FLOOR, 10];
    let mut wall = Vec::new();
    for y in FLOOR + 1..=FLOOR + 6 {
        for z in 6..=14 {
            wall.push(([1, y, z], Material::Rock));
        }
    }
    let mut sim = sim(world(&wall), Flora::new(FloraConfig::default()), config(1, 0.15));
    let id = sim.spawn_colonist(At::Face { x: W - 4, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    sim.step();
    let soil0 = in_world(&sim, Material::Soil);
    let d = dig::designate_dig(sim.fauna_mut(), vec![c]).unwrap();
    for _ in 0..600 {
        sim.step();
        if material(&sim, c) == Material::Air {
            break;
        }
    }
    let at = sim.fauna().view().animal(id).map(|a| (a.pose.x / V, a.pose.z / V));
    assert_eq!(material(&sim, c), Material::Air, "dug across the seam; the colonist at {at:?}, job {:?}, designation {:?}", colony::colonist(sim.fauna(), id).map(|x| x.1), state(&sim).designations.get(d));
    assert!(at.is_some_and(|(x, _)| x > f64::from(W) - 3.0), "it worked from the far side of the seam: {at:?}");
    assert_eq!(in_world(&sim, Material::Soil) + held(&sim, Material::Soil), soil0, "the dug cell is held");
    closes(&sim);
}
