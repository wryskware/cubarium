//! PLAN-LAYER (ORDERS-SIM-B2), the implementer's checks (an independent test pass follows): the
//! plan's diff with the world is worked as dig and build. A planned dig is dug and its stone
//! lands in a store; a planned fill rises bottom up from stored stone; a replace digs, then
//! fills; a cell the world changes later re-enters the diff; a dig never undercuts a planned
//! fill that needs it; spoil goes to the plan's soil fills before any dump, and every soil cell
//! is accounted for; the plan saves and loads by field name; a clear removes its open work.
//! Tiny flat worlds at the shipped 0.125 m voxel, work times and the flush period set short
//! here (explicit inputs, never the shipped values).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::plan::{self, PlanTarget};
use colony::{jobs::dig, place_store, DesignationKind, Stock};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::edit::At;
use cubarium_voxel_sim::staged::Residuals;
use cubarium_voxel_sim::{ScheduleMode, Sim, SimConfig};

const V: f64 = 0.125;
const W: u32 = 48;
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
    s.occupied_retry_s = 1.0;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.build_s = 0.1;
    s.dig.walls.stone.work_s_per_unit = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = 8;
    s.plan.piece_cols = 8;
    s.plan.crews = 1;
    c
}

fn sim() -> Sim {
    Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config()), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn material(sim: &Sim, c: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the colony's books close");
}

fn set(sim: &mut Sim, cells: &[[u32; 3]], target: PlanTarget) -> plan::Change {
    sim.with_layers_mut(|world, _, fauna| plan::set(fauna, &world.view(), cells, target, None)).expect("planned")
}

fn idle(sim: &Sim, id: u64) -> bool {
    colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == colony::JobKind::Idle && c.load.is_none())
}

/// A store at column `(x, z)` on the floor holding `rock` cells of rock (granted).
fn store_with_rock(sim: &mut Sim, x: u32, z: u32, rock: u32) -> u64 {
    let store = place_store(sim.fauna_mut(), [(f64::from(x) + 0.5) * V, f64::from(FLOOR + 1) * V, (f64::from(z) + 0.5) * V], V, 1000.0).unwrap();
    if rock > 0 {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        let id = s.ids.take();
        s.stores.get_mut(store).unwrap().lots.push(colony::Held { id, stock: Stock::cells(Material::Rock, rock) });
        s.ledger.cells_granted_in[Material::Rock as usize] += u64::from(rock);
    }
    store
}

fn stone_in(sim: &Sim, store: u64) -> u32 {
    colony::state(sim.fauna()).stores.get(store).unwrap().lots.iter().filter_map(|h| h.stock.cell_count()).filter(|(m, _)| *m == Material::Rock).map(|(_, n)| n).sum()
}

/// Every planned cell's state, as the AI's query reads it.
fn states(sim: &Sim) -> Vec<([u32; 3], String)> {
    let state = colony::state(sim.fauna());
    let reply = colony::query::plan_rows(&state, &sim.world().view(), &|_| None, true, None);
    reply.chunks.into_iter().flat_map(|c| c.cells.into_iter().map(|r| (r.cell, r.state))).collect()
}

/// **A planned dig is dug and its stone lands in the store**: two soil cells and the two rock
/// cells under them planned air open one Dig order naming its piece at once; the rock reaches
/// the store, the soil a dump; every planned cell reads done.
#[test]
fn a_planned_dig_is_dug_and_its_stone_lands_in_a_store() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 10, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    let store = store_with_rock(&mut sim, 10, 6, 0);
    let dump: Vec<[u32; 3]> = (0..2).map(|k| [6 + k, FLOOR + 1, 14]).collect();
    dig::designate_dump(sim.fauna_mut(), dump.clone()).unwrap();
    let cells = [[14, FLOOR, 10], [15, FLOOR, 10], [14, FLOOR - 1, 10], [15, FLOOR - 1, 10]];
    let change = set(&mut sim, &cells, PlanTarget::Air);
    assert_eq!(change.cells, 4);
    let state = colony::state(sim.fauna());
    let piece = state.plan.pieces[0].id;
    let orders: Vec<_> = change.opened.iter().filter_map(|d| state.designations.get(*d)).collect();
    assert_eq!(orders.len(), 1, "one Dig order at once (no drone)");
    assert!(matches!(&orders[0].kind, DesignationKind::Dig { cells: c } if c.len() == 4));
    assert_eq!(orders[0].plan, Some(piece), "it names its piece");
    for _ in 0..2000 {
        sim.step();
        if cells.iter().all(|&c| material(&sim, c) == Material::Air) && idle(&sim, id) {
            break;
        }
    }
    for c in cells {
        assert_eq!(material(&sim, c), Material::Air, "cell {c:?} dug");
    }
    assert_eq!(stone_in(&sim, store), 2, "both rock cells in the store");
    assert_eq!(dump.iter().filter(|&&c| material(&sim, c) == Material::Soil).count(), 2, "the spoil in the dump");
    assert!(states(&sim).iter().all(|(_, s)| s == "done"), "{:?}", states(&sim));
    let state = colony::state(sim.fauna());
    assert!(!state.designations.list.iter().any(|d| d.plan == Some(piece) && d.status != colony::Status::Done), "no plan order left open");
    closes(&sim);
}

/// **A planned fill rises bottom up from stored stone**: a column of three stone cells on the
/// floor is built, and at no tick is a cell solid over an air cell of the column.
#[test]
fn a_planned_fill_is_built_bottom_up_from_stock() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 16, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    store_with_rock(&mut sim, 14, 6, 20);
    let column = [[20, FLOOR + 1, 10], [20, FLOOR + 2, 10], [20, FLOOR + 3, 10]];
    let change = set(&mut sim, &column, PlanTarget::Stone);
    assert!(!change.opened.is_empty(), "its Build order opens at once");
    for _ in 0..4000 {
        sim.step();
        for k in 1..column.len() {
            assert!(!material(&sim, column[k]).is_solid() || material(&sim, column[k - 1]).is_solid(), "cell {:?} built over air at tick {}", column[k], sim.world().tick());
        }
        if column.iter().all(|&c| material(&sim, c) == Material::StoneWall) && idle(&sim, id) {
            break;
        }
    }
    for c in column {
        assert_eq!(material(&sim, c), Material::StoneWall, "cell {c:?}");
    }
    assert!(states(&sim).iter().all(|(_, s)| s == "done"));
    closes(&sim);
}

/// **A replace digs, then fills**: a floor soil cell planned stone is dug (air for a while), its
/// spoil dumped, and it is built of stone from the store.
#[test]
fn a_replace_digs_then_fills() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 16, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    store_with_rock(&mut sim, 14, 6, 10);
    dig::designate_dump(sim.fauna_mut(), vec![[8, FLOOR + 1, 16]]).unwrap();
    let cell = [20, FLOOR, 10];
    set(&mut sim, &[cell], PlanTarget::Stone);
    let mut was_air = false;
    for _ in 0..4000 {
        sim.step();
        was_air |= material(&sim, cell) == Material::Air;
        if material(&sim, cell) == Material::StoneWall && idle(&sim, id) {
            break;
        }
    }
    assert!(was_air, "dug before it was filled");
    assert_eq!(material(&sim, cell), Material::StoneWall);
    assert_eq!(material(&sim, [8, FLOOR + 1, 16]), Material::Soil, "its spoil dumped");
    closes(&sim);
}

/// **A cell the world changes later re-enters the diff**: a planned air cell already air reads
/// done and opens nothing; rock set there afterwards (by no job) opens a Dig order naming it
/// at the next boundary, and the colonist digs it out again.
#[test]
fn a_world_change_re_enters_the_diff() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 16, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    store_with_rock(&mut sim, 14, 6, 0);
    let cell = [20, FLOOR + 1, 10];
    let change = set(&mut sim, &[cell], PlanTarget::Air);
    assert!(change.opened.is_empty(), "nothing to do: the world matches");
    assert_eq!(states(&sim), vec![(cell, "done".to_string())]);
    sim.step();
    sim.with_layers_mut(|world, _, _| world.apply(WorldCommand::SetMaterial { x: i64::from(cell[0]), y: cell[1], z: cell[2], material: Material::Rock }));
    sim.step();
    let state = colony::state(sim.fauna());
    assert!(
        state.designations.list.iter().any(|d| d.plan.is_some() && matches!(&d.kind, DesignationKind::Dig { cells } if cells.contains(&cell))),
        "the changed cell is in a plan Dig order: {:?}",
        state.designations.list
    );
    for _ in 0..2000 {
        sim.step();
        if material(&sim, cell) == Material::Air && idle(&sim, id) {
            break;
        }
    }
    assert_eq!(material(&sim, cell), Material::Air, "dug back to the plan");
}

/// **A dig never undercuts a planned fill that needs it**: a stone fill planned on a floor cell
/// that is itself planned air (its only support) is built first; the dig under it waits (held,
/// out of the Dig order) until then, and is dug after.
#[test]
fn a_dig_never_undercuts_a_planned_fill() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 16, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    store_with_rock(&mut sim, 14, 6, 10);
    dig::designate_dump(sim.fauna_mut(), vec![[8, FLOOR + 1, 16]]).unwrap();
    let (under, fill) = ([20, FLOOR, 10], [20, FLOOR + 1, 10]);
    set(&mut sim, &[under], PlanTarget::Air);
    set(&mut sim, &[fill], PlanTarget::Stone);
    assert!(states(&sim).contains(&(under, "blocked".to_string())), "{:?}", states(&sim));
    let listed = |sim: &Sim| colony::state(sim.fauna()).designations.list.iter().any(|d| matches!(&d.kind, DesignationKind::Dig { cells } if cells.contains(&under)));
    assert!(!listed(&sim), "the held dig is in no order");
    for _ in 0..4000 {
        sim.step();
        if material(&sim, under) == Material::Air {
            assert_eq!(material(&sim, fill), Material::StoneWall, "dug only once the fill stood, tick {}", sim.world().tick());
        }
        if material(&sim, under) == Material::Air && idle(&sim, id) {
            break;
        }
    }
    assert_eq!(material(&sim, fill), Material::StoneWall);
    assert_eq!(material(&sim, under), Material::Air);
    closes(&sim);
}

/// Soil cells of the world (every column, the layers the plan here can touch).
fn soil_in_world(sim: &Sim) -> u64 {
    let c = sim.world().config().clone();
    let mut n = 0;
    for z in 0..c.depth {
        for y in 0..=FLOOR + 2 {
            for x in 0..c.width {
                n += u64::from(sim.world().view().material_at(i64::from(x), y, z) == Material::Soil);
            }
        }
    }
    n
}

/// Soil cells the colony holds (stores, loose, buildings, ops, hands).
fn soil_held(sim: &Sim) -> u64 {
    let h = colony::holdings(sim.fauna(), sim.flora().config());
    u64::try_from(h.cells[Material::Soil as usize]).expect("never negative")
}

/// **Spoil goes to the plan's soil fills first, and no soil cell is made or lost**: four floor
/// cells planned air and four cells on the floor elsewhere planned soil; with a dump also open,
/// the dug spoil fills the plan's cells and the dump stays empty. The world's soil plus the
/// colony's is the same at every tick (stores + carried + built + dumped), and the books close.
#[test]
fn spoil_fills_the_plan_first_and_mass_is_conserved() {
    let mut sim = sim();
    let id = sim.spawn_colonist(At::Face { x: 12, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    store_with_rock(&mut sim, 6, 6, 0);
    let dump: Vec<[u32; 3]> = (0..4).map(|k| [30 + k, FLOOR + 1, 24]).collect();
    dig::designate_dump(sim.fauna_mut(), dump.clone()).unwrap();
    let total = soil_in_world(&sim) + soil_held(&sim);
    let digs: Vec<[u32; 3]> = (0..4).map(|k| [10 + k, FLOOR, 16]).collect();
    let fills: Vec<[u32; 3]> = (0..4).map(|k| [10 + k, FLOOR + 1, 20]).collect();
    set(&mut sim, &digs, PlanTarget::Air);
    set(&mut sim, &fills, PlanTarget::Soil);
    for _ in 0..4000 {
        sim.step();
        assert_eq!(soil_in_world(&sim) + soil_held(&sim), total, "soil conserved at tick {}", sim.world().tick());
        if digs.iter().all(|&c| material(&sim, c) == Material::Air) && fills.iter().all(|&c| material(&sim, c) == Material::Soil) && idle(&sim, id) {
            break;
        }
    }
    for &c in &digs {
        assert_eq!(material(&sim, c), Material::Air, "dig {c:?}");
    }
    for &c in &fills {
        assert_eq!(material(&sim, c), Material::Soil, "fill {c:?}");
    }
    assert!(dump.iter().all(|&c| material(&sim, c) == Material::Air), "the plan's fills before the dump");
    assert_eq!(soil_held(&sim), 0, "nothing left in the hands or loose");
    closes(&sim);
}

/// **Saved by field name**: a plan part worked saves and loads equal (its pieces, and its orders
/// naming them); a world saved with no plan loads with none.
#[test]
fn the_plan_saves_and_loads() {
    let mut sim = sim();
    sim.spawn_colonist(At::Face { x: 16, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    store_with_rock(&mut sim, 14, 6, 10);
    set(&mut sim, &[[20, FLOOR, 10], [21, FLOOR, 10]], PlanTarget::Air);
    set(&mut sim, &[[24, FLOOR + 1, 10]], PlanTarget::Stone);
    for _ in 0..20 {
        sim.step();
    }
    let load = |sim: &Sim| {
        let world = World::load(&sim.world().save()).expect("the world loads");
        let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
        let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
        let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
        loaded.set_mode(ScheduleMode::Static);
        loaded
    };
    let loaded = load(&sim);
    let (was, now) = (colony::state(sim.fauna()), colony::state(loaded.fauna()));
    assert!(!was.plan.is_empty());
    assert_eq!(now.plan, was.plan, "the plan loads as saved");
    assert_eq!(now.designations.list, was.designations.list, "its orders load naming their pieces");
    let mut plain = self::sim();
    plain.spawn_colonist(At::Face { x: 16, y: FLOOR, z: 10 }, 0.0).expect("a colonist");
    plain.step();
    assert!(colony::state(load(&plain).fauna()).plan.is_empty(), "no plan: none");
}

/// **A clear removes the plan's open work**: a planned dig and a planned fill, not yet taken,
/// cleared by box: the cells leave the plan, their orders go, and the plan building keeps no
/// unbuilt cell.
#[test]
fn a_clear_removes_open_work() {
    let mut sim = sim();
    store_with_rock(&mut sim, 14, 6, 10);
    let cells = [[20, FLOOR, 10], [22, FLOOR + 1, 10]];
    set(&mut sim, &cells[..1], PlanTarget::Air);
    set(&mut sim, &cells[1..], PlanTarget::Stone);
    let state = colony::state(sim.fauna());
    assert!(state.designations.list.iter().any(|d| d.plan.is_some()), "orders opened");
    let change = sim.with_layers_mut(|world, _, fauna| plan::clear(fauna, &world.view(), &cells)).unwrap();
    assert_eq!(change.cells, 2);
    let state = colony::state(sim.fauna());
    assert!(state.plan.is_empty(), "nothing planned: {:?}", state.plan.pieces);
    assert!(!state.designations.list.iter().any(|d| d.plan.is_some() && d.status != colony::Status::Done), "no plan order left: {:?}", state.designations.list);
    assert!(state.buildings.0.iter().filter(|b| b.kind == colony::BuildingKind::Plan).all(|b| b.cells.iter().all(|c| c.built)), "no unbuilt plan cell");
}

/// External removal recovers embodied stock once, with closed books, whether the new world
/// cell is air (ready to rebuild) or rock (must be dug before rebuilding).
#[test]
fn an_external_edit_recovers_a_plan_fills_stock_once() {
    for replacement in [Material::Air, Material::Rock] {
        let mut sim = sim();
        let cell = [20, FLOOR + 1, 10];
        set(&mut sim, &[cell], PlanTarget::Stone);
        // A completed one-cell building with one granted rock embodied in it.
        {
            let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
            let stock_id = s.ids.take();
            let b = s.buildings.0.iter_mut().find(|b| b.kind == colony::BuildingKind::Plan).unwrap();
            b.complete = true;
            let sc = b.cell_mut(cell).unwrap();
            sc.built = true;
            sc.stock = Some(colony::Held { id: stock_id, stock: Stock::cells(Material::Rock, 1) });
            s.ledger.cells_granted_in[Material::Rock as usize] += 1;
            s.ledger.cells_built[Material::StoneWall as usize] += 1;
            s.ledger.world_delta[Material::StoneWall as usize] += 1;
        }
        sim.with_layers_mut(|world, _, _| world.apply(WorldCommand::SetMaterial {
            x: i64::from(cell[0]), y: cell[1], z: cell[2], material: Material::StoneWall,
        }));
        closes(&sim);
        sim.with_layers_mut(|world, _, _| world.apply(WorldCommand::SetMaterial {
            x: i64::from(cell[0]), y: cell[1], z: cell[2], material: replacement,
        }));
        set(&mut sim, &[cell], PlanTarget::Stone);
        let books = colony::ledger(sim.fauna());
        assert_eq!(books.cells_unbuilt[Material::StoneWall as usize], 1);
        assert_eq!(books.world_delta[Material::StoneWall as usize], 0);
        {
            let s = colony::state(sim.fauna());
            assert_eq!(s.items.0.len(), 1, "embodied stock recovered loose");
            assert_eq!(s.items.0[0].stock.stock.cell_count(), Some((Material::Rock, 1)));
            assert!(s.buildings.0.iter().all(|b| b.cells.iter().all(|sc| !sc.built && sc.stock.is_none())));
            assert!(s.designations.list.iter().any(|d| match &d.kind {
                DesignationKind::Build { .. } => replacement == Material::Air,
                DesignationKind::Dig { cells } => replacement == Material::Rock && cells.contains(&cell),
                _ => false,
            }));
        }
        closes(&sim);
        set(&mut sim, &[cell], PlanTarget::Stone);
        assert_eq!(colony::ledger(sim.fauna()), books, "reconciliation is not repeated");
        assert_eq!(colony::state(sim.fauna()).items.0.len(), 1);
        closes(&sim);
    }
}

/// A claimed Build order kept until its builder lets go must lose every cancelled fill.
#[test]
fn clearing_a_claimed_build_empties_its_building() {
    let mut sim = sim();
    let cell = [20, FLOOR + 1, 10];
    let change = set(&mut sim, &[cell], PlanTarget::Stone);
    let order = change.opened[0];
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        s.designations.get_mut(order).unwrap().status = colony::Status::Claimed(123);
    }
    sim.with_layers_mut(|world, _, fauna| plan::clear(fauna, &world.view(), &[cell])).unwrap();
    let s = colony::state(sim.fauna());
    assert!(s.designations.get(order).is_some(), "held until its builder releases it");
    assert!(s.buildings.0.iter().all(|b| b.cells.is_empty() && b.complete));
    closes(&sim);
}

#[test]
fn clearing_a_claimed_dig_empties_its_cells() {
    let mut sim = sim();
    let cell = [20, FLOOR, 10];
    let change = set(&mut sim, &[cell], PlanTarget::Air);
    let order = change.opened[0];
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        s.designations.get_mut(order).unwrap().status = colony::Status::Claimed(123);
    }
    sim.with_layers_mut(|world, _, fauna| plan::clear(fauna, &world.view(), &[cell])).unwrap();
    let s = colony::state(sim.fauna());
    assert!(matches!(&s.designations.get(order).unwrap().kind, DesignationKind::Dig { cells } if cells.is_empty()));
}

/// **A cell's state is its piece's indexed order, as a scan of every order finds it**
/// (`plan::PlanOrders`): three dig pieces in three tiles, one with a second Dig order (claimed,
/// later in the list) over one of its cells, one whose first Dig order is done and a second
/// (blocked) holds a cell, one whose order is claimed. Each planned cell's index lookup is the
/// first not-done Dig order of its piece that holds it, and its state follows that order.
#[test]
fn a_cells_state_is_its_pieces_first_dig_order_holding_it() {
    let mut sim = sim();
    let a = [[2, FLOOR, 4], [3, FLOOR, 4]];
    let b = [[12, FLOOR, 4], [13, FLOOR, 4]];
    let c = [[20, FLOOR, 12], [21, FLOOR, 12]];
    let (oa, ob, oc) = (set(&mut sim, &a, PlanTarget::Air).opened[0], set(&mut sim, &b, PlanTarget::Air).opened[0], set(&mut sim, &c, PlanTarget::Air).opened[0]);
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        assert_eq!(s.plan.pieces.len(), 3, "one piece per tile");
        let piece_of = |s: &colony::ColonyState, o: u64| s.designations.get(o).unwrap().plan.unwrap();
        let (pa, pb) = (piece_of(&s, oa), piece_of(&s, ob));
        // A: a later, claimed Dig order over its first cell (the first order still answers).
        let id = s.ids.take();
        let mut extra = colony::Designation::new(id, DesignationKind::Dig { cells: vec![a[0]] }, 0, 3, colony::Delivery::Instant);
        extra.plan = Some(pa);
        extra.status = colony::Status::Claimed(77);
        s.designations.push(extra);
        // B: its first order done; a second, blocked one holds its second cell.
        s.designations.get_mut(ob).unwrap().status = colony::Status::Done;
        let id = s.ids.take();
        let mut second = colony::Designation::new(id, DesignationKind::Dig { cells: vec![b[1]] }, 0, 3, colony::Delivery::Instant);
        second.plan = Some(pb);
        second.blocked = Some(colony::Blocked::NoProgress);
        s.designations.push(second);
        // C: claimed by a colonist whose job is not stopped.
        s.designations.get_mut(oc).unwrap().status = colony::Status::Claimed(78);
    }
    let state = colony::state(sim.fauna());
    let orders = plan::PlanOrders::of(&state);
    let mut expected = Vec::new();
    for piece in &state.plan.pieces {
        for pc in &piece.cells {
            // The scan: every order in list order, the first not done of this piece holding the cell.
            let scan = state.designations.list.iter().find(|d| {
                d.plan == Some(piece.id) && d.status != colony::Status::Done
                    && matches!(&d.kind, DesignationKind::Dig { cells } if cells.contains(&pc.cell))
            });
            assert_eq!(orders.dig(piece.id, pc.cell).map(|d| d.id), scan.map(|d| d.id), "cell {:?}'s order", pc.cell);
            let want = match scan {
                Some(d) if matches!(d.status, colony::Status::Claimed(_)) => "working".to_string(),
                Some(d) if d.blocked.is_some() => "blocked".to_string(),
                _ => "dig".to_string(),
            };
            expected.push((pc.cell, want));
        }
    }
    drop(state);
    let mut got = states(&sim);
    got.sort();
    expected.sort();
    assert_eq!(got, expected);
    // The cases the plan was built to reach, read off the expectation (so the test cannot pass empty).
    let of = |cell: [u32; 3]| expected.iter().find(|(c, _)| *c == cell).map(|(_, s)| s.as_str());
    assert_eq!((of(a[0]), of(b[0]), of(b[1]), of(c[0])), (Some("dig"), Some("dig"), Some("blocked"), Some("working")));
}
