//! **J-DIG-BUILD-TESTS** (independent pass on J-DIG-BUILD; `design/colony-p1-plan-2026-10-21.md`
//! §2.2, §2.6, §2.10, §2.11 and the slice's row).
//!
//! Expectations come from the plan's rules and hand-worked fixtures, never from a run's output:
//! - cells are conserved by a **census of the world** against every holder of a cells stock
//!   (stores, carries, loose items, blueprint and built cells, pending ops), not by the colony's
//!   own ledger alone;
//! - what a dug face held reaches the dump (it is not booked out as the plants' `removed_*`),
//!   and the faces a dig or dump makes are bare (no lazily provisioned mineral);
//! - cancel and demolition move exactly the supplied / embodied stock a cell holds;
//! - a fill never seals a wild body; every terrain op kind shares the flush's caps;
//! - a shelter rises course by course, roof, door last, and leaves the colonist a way in and out.
//!
//! Tiny worlds at the shipped 0.125 m voxel; work times, the flush period and costs are explicit
//! test inputs (never the shipped values). Each check also asks the books to close
//! (`Residuals`), but no test relies on that alone.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony::jobs::dig;
use cubarium_voxel_colony::{
    self as colony, blueprints, Blocked, Building, BuildingKind, ColonyState, Held, JobKind, LotKey, Outcome, Reject, Request, SiteCell, Status, Stock,
};
use cubarium_voxel_fauna::settlement::{BuildCost, BuildStock, ShelterShape};
use cubarium_voxel_fauna::{Actions, BodySpec, Fauna, FaunaConfig, Founder, Placed, Scripted, TICK_HZ};
use cubarium_voxel_flora::{Deposit, DepositKind, Flora, FloraConfig, Site, SpoilSeeds, Species};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
/// The floor's support face: rock in `1..FLOOR`, soil on `FLOOR`.
const FLOOR: u32 = 3;
const H: u32 = 24;

fn world(w: u32, d: u32) -> World {
    let mut world = World::empty(VoxelConfig {
        width: w,
        height: H,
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

/// Explicit short work times and a flush every tick; a wall and a door cost one stone each
/// unless a test says otherwise.
fn config() -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 1.0 / f64::from(TICK_HZ);
    s.occupied_retry_s = 1.0;
    s.blocked_after_s = 1.0;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.dig_built_s = 0.1;
    s.dig.build_s = 0.1;
    s.dig.walls.stone.work_s_per_unit = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = 8;
    s.dig.crews = 1;
    s.dig.walls.stone.per_m3 = 1.0;
    s.dig.door = BuildCost { stock: BuildStock::Stone, qty: 1.0 };
    // FOOD-STAPLE: no scavenging; the carrion on a dug face is a dig fixture, not food.
    s.wood_meat.scavenge_radius_m = 0.0;
    c
}

fn sim_of(world: World, flora: Flora, config: FaunaConfig) -> Sim {
    Sim::new(world, flora, Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn sim(w: u32, d: u32, config: FaunaConfig) -> Sim {
    sim_of(world(w, d), Flora::new(FloraConfig::default()), config)
}

fn material(sim: &Sim, c: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn state(sim: &Sim) -> ColonyState {
    colony::state(sim.fauna())
}

fn state_mut(sim: &mut Sim) -> bevy_ecs::world::Mut<'_, ColonyState> {
    sim.fauna_mut().ecs_mut().resource_mut::<ColonyState>()
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the books close: {r:?}");
}

fn alive(sim: &Sim, id: u64) -> bool {
    sim.fauna().view().animal(id).is_some()
}

fn idle_and_empty(sim: &Sim, id: u64) -> bool {
    colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == JobKind::Idle && c.load.is_none())
}

/// Cells of `m` a stock holds.
fn cells_of(stock: &Stock, m: Material) -> u64 {
    stock.cell_count().filter(|(k, _)| *k == m).map_or(0, |(_, n)| u64::from(n))
}

/// **Every holder of a cells stock**, counted for material `m`: store lots, loose items,
/// blueprint cells (supplied or embodied), pending ops and the colonists' hands.
fn held(sim: &Sim, m: Material) -> u64 {
    let s = state(sim);
    let stores: u64 = s.stores.0.iter().flat_map(|st| st.lots.iter()).map(|h| cells_of(&h.stock, m)).sum();
    let loose: u64 = s.items.0.iter().map(|i| cells_of(&i.stock.stock, m)).sum();
    let buildings: u64 = s.buildings.0.iter().flat_map(|b| b.cells.iter()).filter_map(|c| c.stock.as_ref()).map(|h| cells_of(&h.stock, m)).sum();
    let ops: u64 = s.ops.0.values().filter_map(|o| o.stock.as_ref()).map(|h| cells_of(&h.stock, m)).sum();
    let hands: u64 = colony::colonists(sim.fauna()).iter().filter_map(|(id, _)| colony::colonist(sim.fauna(), *id)).filter_map(|c| c.2.load).map(|h| cells_of(&h.stock, m)).sum();
    stores + loose + buildings + ops + hands
}

/// Cells of `m` in the world, by a scan.
fn in_world(sim: &Sim, m: Material) -> u64 {
    let c = sim.world().config();
    let v = sim.world().view();
    let mut n = 0;
    for z in 0..c.depth {
        for y in 0..c.height {
            for x in 0..c.width {
                n += u64::from(v.material_at(i64::from(x), y, z) == m);
            }
        }
    }
    n
}

/// A cell need of one wall's cost (`qty` stone).
fn stone(qty: f64) -> Option<(LotKey, f64)> {
    Some((blueprints::lot_key(BuildCost { stock: BuildStock::Stone, qty }), qty))
}

/// A hand-made blueprint of `cells` (each `(cell, material, stone cost)`), anchored at `origin`.
fn blueprint(kind: BuildingKind, origin: [u32; 3], cells: &[([u32; 3], Material, f64)]) -> blueprints::Blueprint {
    let mut cells: Vec<SiteCell> = cells.iter().map(|&(cell, material, q)| SiteCell { cell, material, need: stone(q), stock: None, built: false, wear: 0.0, worn: false }).collect();
    cells.sort_by_key(|c| c.cell);
    blueprints::Blueprint { kind, origin, cells, at: [(f64::from(origin[0]) + 0.5) * V, f64::from(origin[1] + 1) * V, (f64::from(origin[2]) + 0.5) * V], dig: Vec::new() }
}

/// A fresh held stock, granted (booked so the books close).
fn granted(sim: &mut Sim, m: Material, n: u32) -> Held {
    let mut s = state_mut(sim);
    let id = s.ids.take();
    s.ledger.cells_granted_in[m as usize] += u64::from(n);
    Held { id, stock: Stock::cells(m, n) }
}

fn cell_top(c: [u32; 3]) -> [f64; 3] {
    [(f64::from(c[0]) + 0.5) * V, f64::from(c[1] + 1) * V, (f64::from(c[2]) + 0.5) * V]
}

fn outcome(sim: &Sim, op: colony::OpId) -> Option<Outcome> {
    state(sim).receipts.0.get(&op).map(|r| r.outcome)
}

/// A designation claimed by a colonist must be that colonist's job's (a refused claim, or a
/// job let go, reopens it — boundary.rs's apply).
fn claims_match_jobs(sim: &Sim, when: &str) {
    for d in &state(sim).designations.list {
        if let Status::Claimed(c) = d.status {
            let job = colony::colonist(sim.fauna(), c).map(|x| x.1);
            assert!(job.is_some_and(|j| j.designation == Some(d.id)), "{when}: designation {} claimed by {c}, whose job is {job:?}", d.id);
        }
    }
}

// ------------------------------------------------------------------ cells conserved

/// **Rock dug = stone held + stone built, by a world census.** One colonist digs two soil and
/// four rock cells (two columns, three deep) into a store, then builds a three-cell wall
/// blueprint (one stone a cell) fetching from that store. Hand-worked: the world loses 4 rock
/// and 2 soil; 3 stone are embodied in the built wall, 1 is in the store; the 2 soil are held
/// somewhere (hands or loose, no dump); the world gains exactly 3 wall cells. Catches: a dig
/// that makes stone from nothing or loses it, a build that consumes no stock or two, a wall
/// built from the wrong lot.
#[test]
fn rock_dug_equals_stone_held_plus_stone_built_by_a_world_census() {
    let mut sim = sim(40, 24, config());
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    let store = colony::place_store(sim.fauna_mut(), [(10.5) * V, f64::from(FLOOR + 1) * V, 6.5 * V], V, 100.0).unwrap();
    let rock0 = in_world(&sim, Material::Rock);
    let soil0 = in_world(&sim, Material::Soil);
    let cells: Vec<[u32; 3]> = [14, 15].iter().flat_map(|&x| (FLOOR - 2..=FLOOR).map(move |y| [x, y, 10])).collect();
    dig::designate_dig(sim.fauna_mut(), cells.clone()).unwrap();
    for _ in 0..3000 {
        sim.step();
        if cells.iter().all(|&c| material(&sim, c) == Material::Air) && idle_and_empty(&sim, id) {
            break;
        }
    }
    assert!(cells.iter().all(|&c| material(&sim, c) == Material::Air), "fixture: the dig finished");
    assert_eq!(rock0 - in_world(&sim, Material::Rock), 4);
    assert_eq!(held(&sim, Material::Rock), 4, "every dug rock cell held");
    let wall = [[20, FLOOR + 1, 14], [21, FLOOR + 1, 14], [22, FLOOR + 1, 14]];
    let bp = blueprint(BuildingKind::Shelter, [21, FLOOR, 13], &wall.map(|c| (c, Material::StoneWall, 1.0)));
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    for t in 0..4000 {
        sim.step();
        claims_match_jobs(&sim, &format!("tick {t}"));
        if state(&sim).buildings.get(b).is_some_and(|b| b.complete) && idle_and_empty(&sim, id) {
            break;
        }
    }
    let s = state(&sim);
    assert!(s.buildings.get(b).is_some_and(|b| b.complete), "fixture: the wall was built");
    assert_eq!(in_world(&sim, Material::StoneWall), 3, "three wall cells in the world");
    assert_eq!(rock0 - in_world(&sim, Material::Rock), held(&sim, Material::Rock), "rock dug = stone held + built");
    let embodied: u64 = s.buildings.get(b).unwrap().cells.iter().filter_map(|c| c.stock.as_ref()).map(|h| cells_of(&h.stock, Material::Rock)).sum();
    let stored: u64 = s.stores.get(store).unwrap().lots.iter().map(|h| cells_of(&h.stock, Material::Rock)).sum();
    assert_eq!((embodied, stored), (3, 1), "3 built, 1 stored");
    assert_eq!(soil0 - in_world(&sim, Material::Soil), held(&sim, Material::Soil), "soil dug = spoil held");
    assert_eq!(held(&sim, Material::Soil), 2);
    assert!(alive(&sim, id));
    closes(&sim);
}

// ------------------------------------------------------------------ a wet face through dig, carry and dump

/// **A wet face with seeds and carrion goes through dig, carry and dump whole, and adds no
/// mineral.** The dug soil cell holds pore water at field capacity; its face holds carrion,
/// litter and a bloomcrown seed bank (`spoil_seeds = Ride`, `initial_mineral` 0.5, lazy
/// provisioning: a fresh face that gets provisioned shows in `seeded_mineral_in`). Every face
/// round the work is touched first, so a later provisioning can only be of a face the dig or the
/// dump made. One colonist digs the cell and carries the spoil to a one-cell dump designation.
/// After: nothing of the face was booked out as the plants' `removed_*` (the dig took it
/// first); the dump's new top face holds carrion and seeds, none more than the face had; the
/// plants' `seeded_mineral_in` never moved, and a deposit on the hole's new floor finds a bare
/// face (no mineral provisioned there); the books close, water included.
#[test]
fn a_wet_face_with_seeds_and_carrion_is_dug_carried_and_dumped_whole_and_adds_no_mineral() {
    wet_parcel_to_dump(false);
}

#[test]
fn spoil_waits_loose_at_the_dig_site_then_hauls_its_whole_parcel_to_a_new_dump() {
    wet_parcel_to_dump(true);
}

fn wet_parcel_to_dump(late_dump: bool) {
    let (w, d) = (32, 24);
    let mut world = world(w, d);
    let dig_cell = [14, FLOOR, 10];
    let dump_cell = [10, FLOOR + 1, 16];
    {
        // Pore water at field capacity: water in the cell, then soil over it.
        let m = cubarium_voxel::Materials::DEFAULT;
        let cap = m.pore_capacity(Material::Soil) * world.config().voxel_volume();
        let [x, y, z] = dig_cell;
        world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Air });
        world.apply(WorldCommand::AddWater { x: i64::from(x), y, z, volume_m3: m.field_capacity(Material::Soil) * cap });
        world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Soil });
        assert!(world.view().pore_at(i64::from(x), y, z) > 0.0, "fixture: a wet cell");
    }
    let mut flora = Flora::new(FloraConfig { initial_mineral: 0.5, spoil_seeds: SpoilSeeds::Ride, ..FloraConfig::default() });
    for z in 0..d {
        for x in 0..w {
            let site = Site { x, y: FLOOR, z };
            assert!(flora.deposit(site, Deposit { kind: DepositKind::Litter, organic: 1e-3, mineral: 0.0, energy: 0.0 }));
        }
    }
    let face = Site { x: dig_cell[0], y: dig_cell[1], z: dig_cell[2] };
    let (carrion0, seeds0) = (0.75, 0.25);
    assert!(flora.deposit(face, Deposit { kind: DepositKind::Carrion, organic: carrion0, mineral: 0.0625, energy: 3.0 }));
    let e_b = flora.config().bloomcrown.energy_density;
    assert!(flora.deposit_seeds(face, Species::Bloomcrown, seeds0, 0.0078125, e_b * seeds0));
    let mut sim = sim_of(world, flora, config());
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    sim.step();
    let l0 = sim.flora().view().ledger;
    let (seeded0, removed0) = (l0.seeded_mineral_in, l0.removed_organic_out);
    let dg = dig::designate_dig(sim.fauna_mut(), vec![dig_cell]).unwrap();
    if late_dump {
        for _ in 0..400 {
            sim.step();
            if !state(&sim).items.0.is_empty() && idle_and_empty(&sim, id) { break; }
        }
        // Let the next assignment observe the committed loose stock.
        sim.step();
        let s = state(&sim);
        assert_eq!(material(&sim, dig_cell), Material::Air);
        assert_eq!(s.items.0.len(), 1, "one loose load at the dig site");
        let loose = &s.items.0[0];
        assert_eq!(loose.at.map(|x| (x / V).floor() as u32), dig_cell);
        assert_eq!(cells_of(&loose.stock.stock, Material::Soil), 1);
        assert_eq!(s.designations.get(dg).unwrap().blocked, Some(Blocked::NoStoreRoom));
        assert_ne!(s.designations.get(dg).unwrap().status, Status::Done);
        closes(&sim);
    }
    let dp = dig::designate_dump(sim.fauna_mut(), vec![dump_cell]).unwrap();
    for _ in 0..3000 {
        sim.step();
        if material(&sim, dig_cell) == Material::Air && material(&sim, dump_cell) == Material::Soil && idle_and_empty(&sim, id) {
            break;
        }
    }
    let s = state(&sim);
    assert_eq!(material(&sim, dig_cell), Material::Air, "dug");
    assert_eq!(material(&sim, dump_cell), Material::Soil, "dumped");
    assert_eq!(s.designations.get(dg).map(|d| d.status), Some(Status::Done));
    assert_eq!(s.designations.get(dp).map(|d| d.status), Some(Status::Done));
    let l = sim.flora().view().ledger;
    assert_eq!(l.removed_organic_out, removed0, "nothing of the face booked out as removed");
    let top = sim.flora().view().ground_at(Site { x: dump_cell[0], y: dump_cell[1], z: dump_cell[2] }).cloned().expect("the dump's top face holds the parcel");
    assert!(top.carrion > 0.0 && top.carrion <= carrion0 + 1e-12, "the carrion rode to the dump: {}", top.carrion);
    let seeds: f64 = top.seeds.iter().filter(|c| c.species == Species::Bloomcrown).map(|c| c.organic).sum();
    assert!(seeds > 0.0 && seeds <= seeds0 + 1e-12, "the seed bank rode to the dump: {seeds}");
    assert_eq!(l.seeded_mineral_in, seeded0, "no fresh mineral on the faces the dig and dump made");
    let floor = Site { x: dig_cell[0], y: dig_cell[1] - 1, z: dig_cell[2] };
    assert!(sim.flora_mut().deposit(floor, Deposit { kind: DepositKind::Litter, organic: 1e-3, mineral: 0.0, energy: 0.0 }));
    assert_eq!(sim.flora().view().ledger.seeded_mineral_in, seeded0, "the hole's floor was bare: a deposit there provisions nothing");
    assert!(alive(&sim, id));
    closes(&sim);
}

// ------------------------------------------------------------------ cancel and demolition

/// **Cancelling a half-supplied blueprint sets down exactly its unbuilt cells' supply.** A
/// four-cell wall (two stone a cell) has cells 0 and 1 supplied (two stone each) and cell 0
/// built; a second blueprint has one cell supplied and none built. Cancelled: the first keeps
/// only cell 0, built, its two stone embodied; cell 1's two stone lie loose at cell 1; the
/// second's record is gone and its two stone lie loose at its cell. No Build designation of
/// either is left. Hand-worked: 6 stone granted = 2 embodied + 4 loose.
#[test]
fn cancelling_a_half_supplied_blueprint_sets_down_exactly_its_unbuilt_supply() {
    let mut c = config();
    c.settlement.dig.walls.stone.per_m3 = 2.0;
    let mut sim = sim(32, 16, c);
    let row: Vec<[u32; 3]> = (0..4).map(|i| [8 + i, FLOOR + 1, 8]).collect();
    let b1 = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, [9, FLOOR, 7], &row.iter().map(|&c| (c, Material::StoneWall, 2.0)).collect::<Vec<_>>())).unwrap();
    let lone = [20, FLOOR + 1, 8];
    let b2 = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, [20, FLOOR, 7], &[(lone, Material::StoneWall, 2.0)])).unwrap();
    for (b, c) in [(b1, row[0]), (b1, row[1]), (b2, lone)] {
        let h = granted(&mut sim, Material::Rock, 2);
        state_mut(&mut sim).buildings.0.iter_mut().find(|x| x.id == b).unwrap().cell_mut(c).unwrap().stock = Some(h);
    }
    let op = dig::request_op(sim.fauna_mut(), Request::Build { cell: row[0], material: Material::StoneWall, blueprint: b1 }, None, cell_top(row[0])).unwrap();
    for _ in 0..3 {
        sim.step();
    }
    assert!(matches!(outcome(&sim, op), Some(Outcome::Committed(_))), "fixture: cell 0 built");
    assert_eq!(material(&sim, row[0]), Material::StoneWall);
    let items0 = state(&sim).items.0.len();
    blueprints::cancel(sim.fauna_mut(), b1, V).unwrap();
    blueprints::cancel(sim.fauna_mut(), b2, V).unwrap();
    let s = state(&sim);
    let kept: &Building = s.buildings.get(b1).expect("a part-built blueprint stays as built");
    assert_eq!(kept.cells.len(), 1, "only its built cell");
    assert!(kept.cells[0].built && kept.cells[0].cell == row[0]);
    assert_eq!(kept.cells[0].stock.as_ref().map(|h| cells_of(&h.stock, Material::Rock)), Some(2), "its two stone embodied");
    assert!(s.buildings.get(b2).is_none(), "an unbuilt blueprint's record goes");
    let new: Vec<_> = s.items.0[items0..].to_vec();
    let at = |c: [u32; 3]| [(f64::from(c[0]) + 0.5) * V, f64::from(c[1]) * V, (f64::from(c[2]) + 0.5) * V];
    let near = |a: [f64; 3], b: [f64; 3]| a.iter().zip(b).all(|(p, q)| (p - q).abs() < 0.5 * V);
    for c in [row[1], lone] {
        let here: u64 = new.iter().filter(|i| near(i.at, at(c))).map(|i| cells_of(&i.stock.stock, Material::Rock)).sum();
        assert_eq!(here, 2, "two stone set down at {c:?}");
    }
    assert_eq!(new.iter().map(|i| cells_of(&i.stock.stock, Material::Rock)).sum::<u64>(), 4, "4 loose, nothing else");
    assert!(!s.designations.list.iter().any(|d| matches!(d.kind, colony::DesignationKind::Build { blueprint } if blueprint == b1 || blueprint == b2)), "no Build designation left");
    assert_eq!(held(&sim, Material::Rock), 6, "6 granted = 2 embodied + 4 loose");
    for &c in &row[1..] {
        assert_eq!(material(&sim, c), Material::Air);
    }
    closes(&sim);
}

/// **A built wall and door dug back return their embodied stock exactly.** A wall cell costs
/// two stone and a door cell one (distinct, so a dig that hands back "one cell of wall" or the
/// wrong cell's stock shows). Both are supplied, built, then dug by dev ops: the world holds no
/// wall or door again, the cells are unbuilt with no stock, the building is incomplete, and
/// exactly three stone (and no wall or door cells) lie loose. Hand-worked: 3 granted = 3 loose.
#[test]
fn a_built_wall_and_door_dug_back_return_their_embodied_stock_exactly() {
    let mut c = config();
    c.settlement.dig.walls.stone.per_m3 = 2.0;
    let mut sim = sim(32, 16, c);
    let (wall, door) = ([10, FLOOR + 1, 8], [12, FLOOR + 1, 8]);
    let b = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, [11, FLOOR, 7], &[(wall, Material::StoneWall, 2.0), (door, Material::Door, 1.0)])).unwrap();
    assert_eq!(blueprints::grant_supply(sim.fauna_mut(), b), Ok(2));
    for (c, m) in [(wall, Material::StoneWall), (door, Material::Door)] {
        dig::request_op(sim.fauna_mut(), Request::Build { cell: c, material: m, blueprint: b }, None, cell_top(c)).unwrap();
    }
    for _ in 0..3 {
        sim.step();
    }
    assert_eq!((material(&sim, wall), material(&sim, door)), (Material::StoneWall, Material::Door), "fixture: built");
    assert!(state(&sim).buildings.get(b).unwrap().complete);
    let items0 = state(&sim).items.0.len();
    let ops: Vec<_> = [wall, door].iter().map(|&c| dig::request_op(sim.fauna_mut(), Request::Dig { cell: c }, None, cell_top(c)).unwrap()).collect();
    for _ in 0..3 {
        sim.step();
    }
    for op in ops {
        assert!(matches!(outcome(&sim, op), Some(Outcome::Committed(_))), "dug: {:?}", outcome(&sim, op));
    }
    assert_eq!((material(&sim, wall), material(&sim, door)), (Material::Air, Material::Air));
    let s = state(&sim);
    let bld = s.buildings.get(b).unwrap();
    assert!(!bld.complete, "a building with a cell dug out is incomplete");
    assert!(bld.cells.iter().all(|c| !c.built && c.stock.is_none()), "its cells unbuilt, their stock gone back: {:?}", bld.cells);
    let new = &s.items.0[items0..];
    assert_eq!(new.iter().map(|i| cells_of(&i.stock.stock, Material::Rock)).sum::<u64>(), 3, "the wall's two stone and the door's one");
    assert_eq!(new.iter().map(|i| cells_of(&i.stock.stock, Material::StoneWall) + cells_of(&i.stock.stock, Material::Door)).sum::<u64>(), 0, "no wall or door cells as stock");
    assert_eq!(in_world(&sim, Material::StoneWall) + in_world(&sim, Material::Door), 0);
    assert_eq!(held(&sim, Material::Rock), 3);
    closes(&sim);
}

// ------------------------------------------------------------------ occupancy

/// A Veilhound standing on face `(x, FLOOR, z)` holding rest (a scripted controller).
fn resting_veilhound(sim: &mut Sim, x: u32, z: u32) -> u64 {
    let id = match sim.edit(|e| e.place_animal(Founder::Chorister, At::Face { x, y: FLOOR, z }, BodySpec::default())).expect("a Veilhound") {
        Placed::Body { id, .. } => id,
        other => panic!("placed {other:?}"),
    };
    assert!(sim.fauna_mut().set_controller(id, Box::new(Scripted::new(vec![Actions::REST]))));
    id
}

/// **A wall cell over a standing animal waits, then is refused, and the blueprint keeps its
/// supply.** A Veilhound stands under a supplied wall cell (the cell its body fills) of a
/// two-cell blueprint; both cells' Build ops go in. The free cell builds at the first flush;
/// the held one stays air every tick, and is refused `Occupied` no sooner than
/// `occupied_retry_s` (20 ticks here); its stone is still the blueprint cell's, unbuilt; the
/// Veilhound stands. Catches: a build that seals a body, a refusal before the retry, a refusal
/// that loses or duplicates the cell's supply.
#[test]
fn a_wall_cell_over_a_standing_animal_waits_then_is_refused_and_keeps_its_supply() {
    wild_body_blocks_fill(Material::StoneWall);
}

#[test]
fn a_wild_animal_also_blocks_a_door() {
    wild_body_blocks_fill(Material::Door);
}

#[test]
fn colony_door_edit_overlapping_a_veilhound_waits_without_dropping_it() {
    for blueprint_edit in [false, true] {
        let mut sim = sim(32, 16, config());
        let vh = resting_veilhound(&mut sim, 10, 8);
        let a = *sim.fauna().view().animal(vh).unwrap();
        let shape = sim.fauna().config().founder(a.founder.unwrap()).body_at(a.body);
        // The outermost intersected column, derived from the body's actual footprint.
        let edge_x = ((a.pose.x + shape.footprint_radius()) / V).ceil() as u32 - 1;
        let door = [edge_x, a.site.y + 1, a.site.z];
        let request = if blueprint_edit {
            let b = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, door, &[(door, Material::Door, 1.0)])).unwrap();
            blueprints::grant_supply(sim.fauna_mut(), b).unwrap();
            Request::Build { cell: door, material: Material::Door, blueprint: b }
        } else {
            Request::Cell { cell: door, expect: Material::Air, to: Material::Door }
        };
        let stock = (!blueprint_edit).then(|| granted(&mut sim, Material::Door, 1));
        let op = dig::request_op(sim.fauna_mut(), request, stock, cell_top(door)).unwrap();
        let retry = (sim.fauna().config().settlement.occupied_retry_s * f64::from(TICK_HZ)).round() as u64;
        for _ in 0..retry + 2 {
            sim.step();
            assert_eq!(material(&sim, door), Material::Air);
            let still = sim.fauna().view().animal(vh).expect("the Veilhound remains alive");
            assert_eq!((still.site, still.pose.y_m), (a.site, a.pose.y_m), "a door edit never drops the body");
        }
        assert_eq!(outcome(&sim, op), Some(Outcome::Rejected(Reject::Occupied)));
        closes(&sim);
    }
}

fn wild_body_blocks_fill(fill: Material) {
    let mut sim = sim(32, 16, config());
    let vh = resting_veilhound(&mut sim, 10, 8);
    let a = *sim.fauna().view().animal(vh).unwrap();
    let over = [a.site.x, a.site.y + 1, a.site.z];
    let free = [a.site.x + 8, a.site.y + 1, a.site.z];
    let b = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, [a.site.x + 4, FLOOR, a.site.z], &[(over, fill, 1.0), (free, fill, 1.0)])).unwrap();
    blueprints::grant_supply(sim.fauna_mut(), b).unwrap();
    let held_op = dig::request_op(sim.fauna_mut(), Request::Build { cell: over, material: fill, blueprint: b }, None, cell_top(over)).unwrap();
    let free_op = dig::request_op(sim.fauna_mut(), Request::Build { cell: free, material: fill, blueprint: b }, None, cell_top(free)).unwrap();
    let retry = (1.0 * f64::from(TICK_HZ)).round() as u64;
    let t0 = sim.world().tick();
    let mut refused_at = None;
    for _ in 0..retry + 10 {
        let t = sim.world().tick();
        sim.step();
        assert_eq!(material(&sim, over), Material::Air, "tick {t}: never sealed over the body");
        if refused_at.is_none() && outcome(&sim, held_op).is_some() {
            refused_at = Some(t);
        }
    }
    assert!(matches!(outcome(&sim, free_op), Some(Outcome::Committed(_))), "the free cell built");
    assert_eq!(material(&sim, free), fill);
    assert_eq!(outcome(&sim, held_op), Some(Outcome::Rejected(Reject::Occupied)));
    let at = refused_at.unwrap();
    assert!(at - t0 >= retry, "refused only after occupied_retry_s ({} ticks in)", at - t0);
    let s = state(&sim);
    let c = s.buildings.get(b).unwrap().cell(over).unwrap().clone();
    assert!(!c.built && c.stock.as_ref().map(|h| cells_of(&h.stock, Material::Rock)) == Some(1), "the cell keeps its one stone: {c:?}");
    assert_eq!(held(&sim, Material::Rock), 2, "2 granted: 1 supplied + 1 built");
    assert!(alive(&sim, vh), "the Veilhound stands");
    closes(&sim);
}

/// A door builds around a colonist, whose lineage passes doors (plan §2.6.2).
#[test]
fn a_colonist_in_a_door_cell_does_not_block_the_door() {
    let mut sim = sim(32, 16, config());
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 8 }, 0.0).expect("a colonist");
    sim.step();
    let a = *sim.fauna().view().animal(id).unwrap();
    let door = [a.site.x, a.site.y + 1, a.site.z];
    let b = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, [a.site.x, FLOOR, a.site.z.saturating_sub(1)], &[(door, Material::Door, 1.0)])).unwrap();
    state_mut(&mut sim).designations.list.retain(|d| !matches!(d.kind, colony::DesignationKind::Build { .. }));
    blueprints::grant_supply(sim.fauna_mut(), b).unwrap();
    let op = dig::request_op(sim.fauna_mut(), Request::Build { cell: door, material: Material::Door, blueprint: b }, None, cell_top(door)).unwrap();
    for _ in 0..(2 * TICK_HZ) {
        sim.step();
    }
    let still = sim.fauna().view().animal(id).map(|x| x.site);
    assert_eq!(still, Some(a.site), "fixture: the colonist stayed in the doorway");
    assert!(matches!(outcome(&sim, op), Some(Outcome::Committed(_))), "the door built round the colonist: {:?}", outcome(&sim, op));
    assert_eq!(material(&sim, door), Material::Door);
}

// ------------------------------------------------------------------ the flush's caps

/// **Dig, dump and build share the flush's caps.** `flush_max_cells` 3, `flush_max_chunks` 2,
/// a flush every 4 ticks, on a world three 32-column edit chunks wide. Five dev ops in id
/// order: a dig in chunk 0, a dump in chunk 1, a build in chunk 2, a dig in chunk 0, a build in
/// chunk 1. Hand-worked from the rule (walk in op order; a third chunk waits; stop at three
/// cells): the first flush writes ops 1, 2 and 4 (chunks 0 and 1, three cells), ops 3 and 5
/// wait; the next writes them. Catches: a job op kind that bypasses the caps, a chunk cap
/// that stops the walk instead of skipping, a waiting op lost.
#[test]
fn dig_dump_and_build_ops_share_the_flushs_cell_and_chunk_caps() {
    let mut c = config();
    let period = 4u64;
    c.settlement.edit_period_s = period as f64 / f64::from(TICK_HZ);
    c.settlement.flush_max_cells = 3;
    c.settlement.flush_max_chunks = 2;
    let mut sim = sim(96, 8, c);
    let (dig0, dump1, build2, dig0b, build1) = ([4, FLOOR, 4], [40, FLOOR + 1, 4], [72, FLOOR + 1, 4], [6, FLOOR, 4], [44, FLOOR + 1, 4]);
    let b = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, [60, FLOOR, 3], &[(build2, Material::StoneWall, 1.0), (build1, Material::StoneWall, 1.0)])).unwrap();
    blueprints::grant_supply(sim.fauna_mut(), b).unwrap();
    let spoil = granted(&mut sim, Material::Soil, 1);
    let ops = [
        dig::request_op(sim.fauna_mut(), Request::Dig { cell: dig0 }, None, cell_top(dig0)).unwrap(),
        dig::request_op(sim.fauna_mut(), Request::Dump { cell: dump1 }, Some(spoil), cell_top(dump1)).unwrap(),
        dig::request_op(sim.fauna_mut(), Request::Build { cell: build2, material: Material::StoneWall, blueprint: b }, None, cell_top(build2)).unwrap(),
        dig::request_op(sim.fauna_mut(), Request::Dig { cell: dig0b }, None, cell_top(dig0b)).unwrap(),
        dig::request_op(sim.fauna_mut(), Request::Build { cell: build1, material: Material::StoneWall, blueprint: b }, None, cell_top(build1)).unwrap(),
    ];
    let committed = |sim: &Sim| ops.map(|op| matches!(outcome(sim, op), Some(Outcome::Committed(_))));
    let mut first = None;
    for _ in 0..3 * period {
        sim.step();
        let c = committed(&sim);
        if first.is_none() && c.iter().any(|&x| x) {
            first = Some(c);
            assert_eq!(material(&sim, build2), Material::Air, "the third chunk's build waits");
            assert_eq!(material(&sim, build1), Material::Air, "the fourth cell waits");
            assert_eq!(material(&sim, dig0b), Material::Air, "the second dig in chunk 0 went");
        }
    }
    assert_eq!(first, Some([true, true, false, true, false]), "the first flush: ops 1, 2, 4");
    assert_eq!(committed(&sim), [true; 5], "the waiting ops commit at the next flush");
    assert_eq!([dig0, dump1, build2, dig0b, build1].map(|c| material(&sim, c)), [Material::Air, Material::Soil, Material::StoneWall, Material::Air, Material::StoneWall]);
    closes(&sim);
}

// ------------------------------------------------------------------ the digger's footing

/// **A digger never stands on the cell it digs.** A colonist's own support cell, and the cell
/// beside it, are designated: it moves off to dig its own, so it never falls (no drop booked
/// for the colonist lineage) and stands at the end. Catches a standing face chosen on the
/// dug cell (the body would be dug out from under and drop).
#[test]
fn a_digger_never_stands_on_the_cell_it_digs() {
    let mut sim = sim(32, 24, config());
    let id = sim.spawn_colonist(At::Face { x: 12, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    sim.step();
    let a = *sim.fauna().view().animal(id).unwrap();
    let own = [a.site.x, a.site.y, a.site.z];
    let cells = vec![own, [own[0] + 1, own[1], own[2]]];
    dig::designate_dig(sim.fauna_mut(), cells.clone()).unwrap();
    for _ in 0..2000 {
        sim.step();
        if cells.iter().all(|&c| material(&sim, c) == Material::Air) && colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.kind == JobKind::Idle) {
            break;
        }
    }
    assert!(cells.iter().all(|&c| material(&sim, c) == Material::Air), "both dug");
    assert_eq!(sim.fauna().view().ledger.drops_by_founder[Founder::Colonist.index()], 0, "the digger never fell");
    assert!(alive(&sim, id));
    closes(&sim);
}

/// **A dig is assigned when any of its cells has a standing face the colonist can reach, even
/// if its first-listed cell has none.** A 9 × 9 rock block rises `RISE` cells off the floor,
/// taller than the colonist's step up and its step down, so its top is a walking component of
/// its own. The designation lists first a cell in the middle of the block's top (every face
/// within `reach_m` of it is on the block top) and then the top cell of the block's west edge
/// (a floor face beside the block is within reach: horizontally one cell, vertically
/// `RISE` cells less one, inside twice the reach). A colonist on the floor west of the block
/// takes the dig and digs the edge cell from the floor; the middle cell stays. Catches the
/// assignment testing reach from the first cell's approach (a block-top face): it counted the
/// dig unreachable and the colonist idled forever.
#[test]
fn a_dig_whose_first_cell_is_out_of_reach_is_still_taken_for_a_cell_in_reach() {
    const RISE: u32 = 6;
    let top = FLOOR + RISE;
    let (x0, x1, z0, z1) = (16, 24, 8, 16);
    let mut cfg = config();
    cfg.settlement.reach_m = 0.4;
    cfg.settlement.work_search_steps = 64;
    {
        let c = &mut cfg.founders[Founder::Colonist.index()];
        c.step_up_m = 0.25;
        c.step_down_m = 0.5;
        c.climbs_walls = false;
    }
    let limits = cfg.founder(Founder::Colonist).step_limits(V);
    assert!(RISE > limits.up && RISE > limits.down, "the block is taller than a step either way: {limits:?}");
    let reach = cfg.settlement.reach_m;
    let mut w = world(40, 24);
    for z in z0..=z1 {
        for x in x0..=x1 {
            for y in FLOOR + 1..=top {
                w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: Material::Rock });
            }
        }
    }
    let mut sim = sim_of(w, Flora::new(FloraConfig::default()), cfg);
    let id = sim.spawn_colonist(At::Face { x: 12, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    let middle = [(x0 + x1) / 2, top, 12];
    let edge = [x0, top, 12];
    // The geometry the case needs, on the colonist's live graph: the block top is a walking
    // component apart from the floor; no floor face is within reach of the middle cell; one
    // floor face is within reach of the edge cell, inside twice the reach vertically.
    let world_now = sim.world().clone();
    let g = sim.fauna_mut().probe_routes(&world_now.view(), Founder::Colonist);
    let (on_top, on_floor) = (g.component_of(Site { x: middle[0], y: top, z: 12 }), g.component_of(Site { x: 12, y: FLOOR, z: 12 }));
    assert!(on_top.is_some() && on_floor.is_some(), "the block top and the floor are colonist route nodes");
    assert_ne!(on_top, on_floor, "the block top is a walking component apart from the floor");
    let floor_within = |c: [u32; 3]| (0..40u32).flat_map(|x| (0..24u32).map(move |z| (x, z))).any(|(x, z)| {
        let s = Site { x, y: FLOOR, z };
        g.component_of(s) == on_floor && (f64::from(x) - f64::from(c[0])).hypot(f64::from(z) - f64::from(c[2])) * V <= reach
    });
    assert!(!floor_within(middle), "no floor face within reach of the middle cell");
    assert!(floor_within(edge), "a floor face within reach of the edge cell");
    assert!(f64::from(top - (FLOOR + 1)) * V <= 2.0 * reach, "the edge cell's bottom within twice the reach of the floor's surface");

    let des = dig::designate_dig(sim.fauna_mut(), vec![middle, edge]).unwrap();
    let mut taken = false;
    for _ in 0..(20 * TICK_HZ) {
        sim.step();
        taken |= colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.kind == JobKind::Dig && c.1.designation == Some(des));
        if material(&sim, edge) == Material::Air {
            break;
        }
    }
    assert!(taken, "the floor colonist took the dig (its edge cell has a standing face in its component)");
    assert_eq!(material(&sim, edge), Material::Air, "the edge cell was dug from the floor");
    assert_eq!(material(&sim, middle), Material::Rock, "the middle cell, out of reach, stays");
    assert!(alive(&sim, id));
    closes(&sim);
}

// ------------------------------------------------------------------ blocked reasons

/// **A build with no stone anywhere holds "missing materials" and builds nothing.** One
/// colonist, a two-cell blueprint, no store and no stone: its job shows `MissingMaterials`; no
/// cell is built and no stock appears from nowhere; the designation is never left claimed by a
/// colonist whose job is not it.
#[test]
fn a_build_with_no_stone_anywhere_is_missing_materials_and_builds_nothing() {
    let mut sim = sim(32, 16, config());
    let id = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 8 }, 0.0).expect("a colonist");
    let cells = [[14, FLOOR + 1, 8], [15, FLOOR + 1, 8]];
    let b = blueprints::place(sim.fauna_mut(), blueprint(BuildingKind::Shelter, [14, FLOOR, 7], &cells.map(|c| (c, Material::StoneWall, 1.0)))).unwrap();
    let mut seen = false;
    for t in 0..(4 * TICK_HZ) {
        sim.step();
        seen |= colony::colonist(sim.fauna(), id).is_some_and(|c| c.1.blocked == Some(Blocked::MissingMaterials));
        claims_match_jobs(&sim, &format!("tick {t}"));
    }
    assert!(seen, "the job said missing materials");
    assert!(cells.iter().all(|&c| material(&sim, c) == Material::Air), "nothing built");
    assert!(state(&sim).buildings.get(b).unwrap().cells.iter().all(|c| !c.built && c.stock.is_none()));
    assert_eq!(held(&sim, Material::Rock), 0, "no stone from nowhere");
    closes(&sim);
}

// ------------------------------------------------------------------ the shelter

/// **A two-crew shelter rises course by course, then its roof, its door last, and seals no
/// colonist in.** The shelter knobs are relations, not shipped values: a 3 × 3 room, headroom
/// the colonist's own height in cells, the doorway sized by the rule (`door_width` 0: the
/// colonist's route disc across plus a cell). Supplied by the dev grant, two colonists build it.
/// Checks: (1) nothing is built in the air (solid under or beside a cell when it turns solid),
/// and no cell of a course is built before every wall cell two courses below it (two crews may
/// overlap by one course: one holds the last cell of a course while the other starts the next —
/// the plan's "course by course" read for parallel crews); (2) every door cell is built after
/// every other cell;
/// (3) a designation is never left claimed by a colonist whose job is not it (a refused claim
/// reopens it); (4) the finished shelter is complete; (5) the room's floor and the ground outside
/// are one component of the colonist's route graph (the doorway passes it).
#[test]
fn a_two_crew_shelter_rises_course_by_course_closes_with_its_door_and_seals_no_colonist_in() {
    let mut c = config();
    let room = (c.founder(Founder::Colonist).adult_height_m / V).ceil() as u32;
    c.settlement.dig.crews = 2;
    c.settlement.dig.shelter = ShelterShape { inner_x: 3, inner_z: 3, headroom: room, door_width: 0 };
    let mut sim = sim(40, 32, c);
    let a = sim.spawn_colonist(At::Face { x: 8, y: FLOOR, z: 6 }, 0.0).expect("a colonist");
    let b2 = sim.spawn_colonist(At::Face { x: 30, y: FLOOR, z: 6 }, 0.0).expect("a colonist");
    let origin = [18, FLOOR, 14];
    let bp = blueprints::plan(sim.fauna().config(), BuildingKind::Shelter, origin, &sim.world().view());
    let want_door = (sim.fauna().config().founder(Founder::Colonist).adult_width_m / V).ceil() as u32 + 1;
    let doors: Vec<[u32; 3]> = bp.cells.iter().filter(|c| c.material == Material::Door).map(|c| c.cell).collect();
    assert_eq!(doors.len() as u32, want_door.min(3) * room, "fixture: the doorway is the disc plus a cell across (at most the room), the headroom high");
    let cells: Vec<([u32; 3], Material)> = bp.cells.iter().map(|c| (c.cell, c.material)).collect();
    let b = blueprints::place(sim.fauna_mut(), bp).unwrap();
    blueprints::grant_supply(sim.fauna_mut(), b).unwrap();
    let mut built_at: Vec<Option<u64>> = vec![None; cells.len()];
    let solid = |sim: &Sim, x: i64, y: u32, z: i64| (0..i64::from(sim.world().config().depth)).contains(&z) && sim.world().view().material_at(x, y, z as u32).is_solid();
    for t in 0..12000u64 {
        sim.step();
        for (k, &(cell, m)) in cells.iter().enumerate() {
            if built_at[k].is_none() && material(&sim, cell) == m {
                built_at[k] = Some(t);
                let (x, y, z) = (i64::from(cell[0]), cell[1], i64::from(cell[2]));
                let held_up = solid(&sim, x, y - 1, z) || [(1, 0), (-1, 0), (0, 1), (0, -1)].iter().any(|&(dx, dz)| solid(&sim, x + dx, y, z + dz));
                assert!(held_up, "tick {t}: {cell:?} built in the air");
            }
        }
        claims_match_jobs(&sim, &format!("tick {t}"));
        if state(&sim).buildings.get(b).is_some_and(|x| x.complete) {
            break;
        }
    }
    let s = state(&sim);
    let n_built = built_at.iter().filter(|x| x.is_some()).count();
    assert!(s.buildings.get(b).is_some_and(|x| x.complete), "{n_built} of {} cells built", cells.len());
    let when = |k: usize| built_at[k].expect("built");
    for (i, &(ci, mi)) in cells.iter().enumerate() {
        for (j, &(cj, mj)) in cells.iter().enumerate() {
            // Two crews may overlap by one course (one finishing the last cell it holds of a
            // course while the other starts the next); never by two.
            if mi != Material::Door && mj != Material::Door && cj[1] > ci[1] + 1 {
                assert!(when(j) >= when(i), "course by course: {cj:?} (tick {}) before {ci:?} (tick {})", when(j), when(i));
            }
            if mj == Material::Door && mi != Material::Door {
                assert!(when(j) >= when(i), "the door last: {cj:?} (tick {}) before {ci:?} (tick {})", when(j), when(i));
            }
        }
    }
    assert!(alive(&sim, a) && alive(&sim, b2));
    // The room's floor and the ground outside are one walking component of the colonist's
    // route graph (the door passes it; its doorway fits its disc and height). The walk probe
    // can't be used: it targets a column's skyline, the roof.
    let world = sim.world().clone();
    let g = sim.fauna_mut().probe_routes(&world.view(), Founder::Colonist);
    let inside = Site { x: origin[0] + 2, y: FLOOR, z: origin[2] + 2 };
    let outside = Site { x: origin[0] + 2, y: FLOOR, z: origin[2] - 4 };
    let (ci, co) = (g.component_of(inside), g.component_of(outside));
    assert!(ci.is_some(), "the room's floor is a node of the colonist's graph");
    assert_eq!(ci, co, "inside and outside are one component: the shelter seals no colonist in");
    closes(&sim);
}

/// The load budget bounds loose stock for both soil and stone; a new destination resumes work.
#[test]
fn dig_backlog_pauses_at_the_load_budget_and_resumes_when_stock_can_leave() {
    for m in [Material::Soil, Material::Rock] {
        let mut cfg = config();
        cfg.settlement.dig.load_cells = 1;
        cfg.settlement.dig.crews = 1;
        let mut w = world(32, 24);
        let cells = vec![[14, FLOOR, 10], [15, FLOOR, 10]];
        for &[x, y, z] in &cells {
            w.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
        }
        let mut sim = sim_of(w, Flora::new(FloraConfig::default()), cfg);
        let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).unwrap();
        sim.step();
        let dg = dig::designate_dig(sim.fauna_mut(), cells.clone()).unwrap();
        for _ in 0..300 { sim.step(); }
        let s = state(&sim);
        assert_eq!(cells.iter().filter(|&&c| material(&sim, c) == Material::Air).count(), 1);
        assert_eq!(s.items.0.iter().map(|i| cells_of(&i.stock.stock, m)).sum::<u64>(), 1);
        assert_eq!(s.designations.get(dg).unwrap().blocked, Some(Blocked::NoStoreRoom));
        assert!(idle_and_empty(&sim, id));
        closes(&sim);
        if m == Material::Soil {
            dig::designate_dump(sim.fauna_mut(), vec![[10, FLOOR + 1, 16], [11, FLOOR + 1, 16]]).unwrap();
        } else {
            colony::place_store(sim.fauna_mut(), [10.5 * V, f64::from(FLOOR + 1) * V, 16.5 * V], V, 100.0).unwrap();
        }
        for _ in 0..400 {
            sim.step();
            if cells.iter().all(|&c| material(&sim, c) == Material::Air) && idle_and_empty(&sim, id) && state(&sim).items.0.is_empty() { break; }
        }
        assert!(cells.iter().all(|&c| material(&sim, c) == Material::Air), "dig resumes for {m:?}");
        assert!(state(&sim).items.0.is_empty(), "loose stock cleared for {m:?}");
        assert!(idle_and_empty(&sim, id));
        closes(&sim);
    }
}
