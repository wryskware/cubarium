//! DIRT-PILE, the implementer's checks (an independent test pass may follow): spare dug soil goes
//! to the plan's soil fills, then marked dumps, then a covered pile, then is set down loose; a
//! pile rises bottom up within its slope and never floats; a planned mound with no dig running
//! is built from a stocked pile; piling in and taking out conserve mass; a save keeps the pile.
//! Tiny flat worlds at the shipped 0.125 m voxel, work times, the flush period and the pile's
//! footprint and slope set here (explicit inputs, never the shipped values).

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::plan::{self, PlanTarget};
use colony::{jobs::dig, place_store, Held, Request, Stock};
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

/// Short work times, a pile `cols` cells across with slope `rise`, at most `max` piles.
fn config(cols: u32, rise: f64, max: u32) -> FaunaConfig {
    let mut c = FaunaConfig::default();
    let s = &mut c.settlement;
    s.edit_period_s = 0.05;
    s.occupied_retry_s = 1.0;
    s.dig.dig_rock_s = 0.2;
    s.dig.dig_soil_s = 0.1;
    s.dig.build_s = 0.1;
    s.dig.dump_s = 0.05;
    s.dig.load_cells = 4;
    s.plan.piece_cols = 8;
    s.plan.crews = 1;
    s.pile.footprint_m = f64::from(cols) * V;
    s.pile.rise = rise;
    s.pile.take_s = 0.05;
    s.pile.max_piles = max;
    s.pile.search_m = 2.0;
    s.pile.gap_m = V;
    c
}

fn sim_with(config: FaunaConfig) -> Sim {
    Sim::new(world(), Flora::new(FloraConfig::default()), Fauna::new(config), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn material(sim: &Sim, c: [u32; 3]) -> Material {
    sim.world().view().material_at(i64::from(c[0]), c[1], c[2])
}

fn closes(sim: &Sim) {
    let r = Residuals::of(sim.world(), sim.flora(), sim.fauna());
    assert_eq!(r.out_of(1e-9), None, "the colony's books close");
}

fn store_at(sim: &mut Sim, x: u32, z: u32) -> u64 {
    place_store(sim.fauna_mut(), [(f64::from(x) + 0.5) * V, f64::from(FLOOR + 1) * V, (f64::from(z) + 0.5) * V], V, 1000.0).unwrap()
}

fn idle(sim: &Sim, id: u64) -> bool {
    colony::colonist(sim.fauna(), id).is_some_and(|(_, j, c, _)| j.kind == colony::JobKind::Idle && c.load.is_none())
}

/// Every cell of `m` in the world.
fn cells_of(sim: &Sim, m: Material) -> Vec<[u32; 3]> {
    let v = sim.world().view();
    let mut out = Vec::new();
    for z in 0..D {
        for x in 0..W {
            for y in 0..24 {
                if v.material_at(i64::from(x), y, z) == m {
                    out.push([x, y, z]);
                }
            }
        }
    }
    out
}

/// Soil cells as colony stock (hands, loose, stores, buildings' supplied and embodied, ops).
fn soil_held(sim: &Sim) -> i64 {
    colony::holdings(sim.fauna(), sim.flora().config()).cells[Material::Soil as usize]
}

/// Loose soil cells (spoil set down).
fn loose_soil(sim: &Sim) -> u32 {
    colony::state(sim.fauna()).items.0.iter().filter_map(|i| i.stock.stock.cell_count()).filter(|(m, _)| *m == Material::Soil).map(|(_, n)| n).sum()
}

fn piles(sim: &Sim) -> Vec<colony::pile::Pile> {
    colony::state(sim.fauna()).piles.list.clone()
}

/// Cells piled on pile `p` (its building's cells).
fn piled(sim: &Sim, p: &colony::pile::Pile) -> Vec<[u32; 3]> {
    colony::state(sim.fauna()).buildings.get(p.building).map(|b| b.cells.iter().map(|c| c.cell).collect()).unwrap_or_default()
}

/// Run until `cells` are all dug out and colonist `id` is idle with empty hands (at most
/// `ticks`), checking that soil is conserved and every pile cell is supported and in its heap
/// at every tick.
fn dig_out(sim: &mut Sim, id: u64, cells: &[[u32; 3]], ticks: u32) {
    let total = cells_of(sim, Material::Soil).len() as i64 + soil_held(sim);
    for _ in 0..ticks {
        sim.step();
        let now = cells_of(sim, Material::Soil).len() as i64 + soil_held(sim);
        assert_eq!(now, total, "soil conserved (world + colony) at tick {}", sim.world().tick());
        heap_holds(sim);
        if cells.iter().all(|&c| material(sim, c) == Material::Air) && idle(sim, id) && colony::state(sim.fauna()).pending.queue.is_empty() {
            return;
        }
    }
    panic!("not dug out in {ticks} ticks: {} left", cells.iter().filter(|&&c| material(sim, c) != Material::Air).count());
}

/// Every pile cell in the world is one of a pile's heap places, listed in its building, and
/// stands on solid ground: nothing floats.
fn heap_holds(sim: &Sim) {
    let ps = piles(sim);
    let view = sim.world().view();
    for c in cells_of(sim, Material::DirtPile) {
        let p = ps.iter().find(|p| p.slot(c, W, D, false).is_some()).unwrap_or_else(|| panic!("pile cell {c:?} outside every heap"));
        assert!(piled(sim, p).contains(&c), "pile cell {c:?} not in its pile's record");
        assert!(view.material_at(i64::from(c[0]), c[1] - 1, c[2]).is_solid(), "pile cell {c:?} floats");
    }
}

/// A row of `n` floor soil cells to dig, from column `(x, z)` along x.
fn floor_row(x: u32, z: u32, n: u32) -> Vec<[u32; 3]> {
    (0..n).map(|k| [x + k, FLOOR, z]).collect()
}

/// **Fills, then dumps, take spoil before a pile**: three soil cells dug, one plan soil fill
/// and a two-cell dump open, a pile with room placed by hand: the fill and the dump take all
/// three and the pile none; nothing is set down loose.
#[test]
fn spoil_fills_the_plan_then_the_dump_before_a_pile() {
    let mut sim = sim_with(config(3, 1.0, 1));
    let id = sim.spawn_colonist(At::Face { x: 12, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    store_at(&mut sim, 6, 6);
    let pile = sim.with_layers_mut(|world, _, fauna| colony::pile::place_at(fauna, &world.view(), 20, 6)).expect("a pile");
    let dump: Vec<[u32; 3]> = (0..2).map(|k| [30 + k, FLOOR + 1, 24]).collect();
    dig::designate_dump(sim.fauna_mut(), dump.clone()).unwrap();
    let fill = [12, FLOOR + 1, 20];
    sim.with_layers_mut(|world, _, fauna| plan::set(fauna, &world.view(), &[fill], PlanTarget::Soil, None)).expect("planned");
    let digs = floor_row(10, 16, 3);
    dig::designate_dig(sim.fauna_mut(), digs.clone()).unwrap();
    dig_out(&mut sim, id, &digs, 4000);
    assert_eq!(material(&sim, fill), Material::Soil, "the plan's fill first");
    assert!(dump.iter().all(|&c| material(&sim, c) == Material::Soil), "then the dump");
    let p = colony::state(sim.fauna()).piles.get(pile).cloned().expect("the pile");
    assert!(piled(&sim, &p).is_empty(), "the pile only after the fills and the dumps");
    assert_eq!(loose_soil(&sim), 0, "nothing set down loose");
    closes(&sim);
}

/// **With no fill or dump, spare spoil goes to a pile the colony places beside its store, and
/// only a full pile's overflow is set down loose**: six soil cells dug, a pile of 2 × 2 cells,
/// flat (capacity 4), at most one: the colony places it within its search of the store, clear
/// of the store's column by its walkway; four cells are piled (covered: the pile's material),
/// two set down loose.
#[test]
fn spare_spoil_goes_to_a_pile_beside_the_store_and_its_overflow_lies_loose() {
    let mut sim = sim_with(config(2, 0.0, 1));
    let id = sim.spawn_colonist(At::Face { x: 12, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    store_at(&mut sim, 8, 8);
    assert!(piles(&sim).is_empty(), "no pile until spare dirt needs one");
    let digs = floor_row(10, 16, 6);
    dig::designate_dig(sim.fauna_mut(), digs.clone()).unwrap();
    dig_out(&mut sim, id, &digs, 6000);
    let ps = piles(&sim);
    assert_eq!(ps.len(), 1, "one pile placed (max_piles 1)");
    let p = &ps[0];
    assert_eq!(p.capacity(), 4, "fixture: a flat 2 x 2 pile");
    // Beside the store: its footprint within the search radius (2 m = 16 cells), and the
    // store's column outside the footprint and its one-cell walkway.
    let (cx, cz) = (f64::from(p.origin[0]) + 1.0, f64::from(p.origin[2]) + 1.0);
    assert!(((cx - 8.5).powi(2) + (cz - 8.5).powi(2)).sqrt() <= 16.0 + 2.0, "pile at {:?} beyond its search of the store", p.origin);
    let inside = |x: u32, z: u32, g: i64| {
        let (dx, dz) = (i64::from(x) - i64::from(p.origin[0]), i64::from(z) - i64::from(p.origin[2]));
        dx >= -g && dx < i64::from(p.cols) + g && dz >= -g && dz < i64::from(p.cols) + g
    };
    assert!(!inside(8, 8, 1), "the store's column is on the pile's footprint or walkway");
    assert_eq!(p.origin[1], FLOOR + 1, "on the floor");
    assert_eq!(piled(&sim, p).len(), 4, "the pile takes all it holds");
    assert_eq!(cells_of(&sim, Material::DirtPile).len(), 4, "its cells are covered (the pile's material), none plain soil");
    assert_eq!(loose_soil(&sim), 2, "the rest set down loose");
    closes(&sim);
}

/// **A pile rises bottom up within its slope and never floats**: a 5 × 5 pile at rise 1 holds
/// 25 cells on its first row, 9 on the second (one in from the edge) and 1 on the third; 28
/// cells dug fill the first row before any of the second, the second's first cell is the
/// centre, and its others are next to the centre (the most central first). Every tick: each
/// pile cell in its heap and standing on solid (`dig_out`).
#[test]
fn a_pile_rises_bottom_up_within_its_slope_and_never_floats() {
    let mut cfg = config(5, 1.0, 1);
    cfg.settlement.dig.load_cells = 8;
    let mut sim = sim_with(cfg);
    let id = sim.spawn_colonist(At::Face { x: 24, y: FLOOR, z: 12 }, 0.0).expect("a colonist");
    store_at(&mut sim, 6, 6);
    let pile = sim.with_layers_mut(|world, _, fauna| colony::pile::place_at(fauna, &world.view(), 10, 16)).expect("a pile");
    let p = colony::state(sim.fauna()).piles.get(pile).cloned().unwrap();
    assert_eq!(p.capacity(), 35, "fixture: 25 + 9 + 1");
    let digs: Vec<[u32; 3]> = (0..4).flat_map(|z| floor_row(26, 18 + z, 7)).collect();
    assert_eq!(digs.len(), 28);
    dig::designate_dig(sim.fauna_mut(), digs.clone()).unwrap();
    dig_out(&mut sim, id, &digs, 20_000);
    let cells = piled(&sim, &p);
    assert_eq!(cells.len(), 28, "every dug cell piled");
    let level = |c: &[u32; 3]| c[1] - p.origin[1];
    let n = |k: u32| cells.iter().filter(|c| level(c) == k).count();
    assert_eq!((n(0), n(1), n(2)), (25, 3, 0), "bottom up: the first row full before the second");
    let centre = [p.origin[0] + 2, p.origin[1] + 1, p.origin[2] + 2];
    assert!(cells.contains(&centre), "the second row starts at the centre");
    for c in cells.iter().filter(|c| level(c) == 1) {
        let (dx, dz) = (i64::from(c[0]) - i64::from(centre[0]), i64::from(c[2]) - i64::from(centre[2]));
        assert!(dx.abs() + dz.abs() <= 1, "second-row cell {c:?} not among the most central");
    }
    closes(&sim);
}

/// `n` granted soil cells (booked as a dev grant), with a fresh id.
fn granted_soil(sim: &mut Sim, n: u32) -> Held {
    let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
    s.ledger.cells_granted_in[Material::Soil as usize] += u64::from(n);
    Held { id: s.ids.take(), stock: Stock::cells(Material::Soil, n) }
}

/// One job-less op on `cell` (a pile-in `Dump` with granted soil, or a take `Dig`), stepped to
/// its receipt; whether it committed.
fn op_on(sim: &mut Sim, request: Request, stock: Option<Held>, cell: [u32; 3]) -> bool {
    let at = [(f64::from(cell[0]) + 0.5) * V, f64::from(cell[1] + 1) * V, (f64::from(cell[2]) + 0.5) * V];
    let op = dig::request_op(sim.fauna_mut(), request, stock, at).expect("an op");
    for _ in 0..100 {
        sim.step();
        if let Some(r) = colony::state(sim.fauna()).receipts.0.get(&op) {
            return matches!(r.outcome, colony::Outcome::Committed(_));
        }
    }
    panic!("op {op:?} never settled");
}

/// Pile `p`'s first-row cells, most central first.
fn first_row(p: &colony::pile::Pile) -> Vec<[u32; 3]> {
    p.heap(W, D).into_iter().filter(|(_, (_, _, k))| *k == 0).map(|(c, _)| c).collect()
}

/// **Piling in and taking out conserve mass**: two granted soil cells piled by job-less dumps
/// become two covered pile cells, each holding one soil cell as its embodied stock (the
/// colony's soil stock unchanged, booked built); taking one back by a `Dig` hands its soil cell
/// out (loose, no colonist) and leaves the pile one cell; at every step the books close.
#[test]
fn piling_in_and_taking_out_conserve_mass() {
    let mut sim = sim_with(config(3, 1.0, 1));
    sim.spawn_colonist(At::Face { x: 30, y: FLOOR, z: 20 }, 0.0).expect("a colonist");
    store_at(&mut sim, 6, 6);
    let pile = sim.with_layers_mut(|world, _, fauna| colony::pile::place_at(fauna, &world.view(), 12, 12)).expect("a pile");
    let p = colony::state(sim.fauna()).piles.get(pile).cloned().unwrap();
    let row = first_row(&p);
    let soil0 = soil_held(&sim);
    for &c in &row[..2] {
        let s = granted_soil(&mut sim, 1);
        assert!(op_on(&mut sim, Request::Dump { cell: c }, Some(s), c), "pile-in at {c:?}");
        assert_eq!(material(&sim, c), Material::DirtPile, "covered as it goes in");
        closes(&sim);
    }
    assert_eq!(soil_held(&sim), soil0 + 2, "the piled soil is still the colony's (embodied)");
    let built = colony::ledger(sim.fauna()).cells_built[Material::DirtPile as usize];
    assert_eq!(built, 2, "booked as built");
    let state = colony::state(sim.fauna());
    let b = state.buildings.get(p.building).unwrap();
    assert!(b.cells.iter().all(|c| c.built && c.stock.as_ref().and_then(|h| h.stock.cell_count()) == Some((Material::Soil, 1))), "each piled cell embodies one soil cell");
    assert!(op_on(&mut sim, Request::Dig { cell: row[1] }, None, row[1]), "taken");
    assert_eq!(material(&sim, row[1]), Material::Air);
    assert_eq!(piled(&sim, &p), vec![row[0]], "the pile keeps the other");
    assert_eq!(loose_soil(&sim), 1, "the taken cell's soil, handed out");
    assert_eq!(soil_held(&sim), soil0 + 2, "nothing made or lost");
    assert_eq!(colony::ledger(sim.fauna()).cells_unbuilt[Material::DirtPile as usize], 1, "booked as unbuilt");
    closes(&sim);
}

/// **A planned mound with no dig running is built from a stocked pile**: three granted soil
/// cells piled; three cells on the floor planned soil read not `missing_materials` at once, and
/// a colonist builds them from the pile: the pile empties, the mound stands, the books close.
#[test]
fn a_planned_mound_with_no_dig_is_built_from_a_stocked_pile() {
    let mut sim = sim_with(config(3, 1.0, 1));
    let id = sim.spawn_colonist(At::Face { x: 20, y: FLOOR, z: 16 }, 0.0).expect("a colonist");
    store_at(&mut sim, 6, 6);
    let pile = sim.with_layers_mut(|world, _, fauna| colony::pile::place_at(fauna, &world.view(), 12, 12)).expect("a pile");
    let p = colony::state(sim.fauna()).piles.get(pile).cloned().unwrap();
    for &c in &first_row(&p)[..3] {
        let s = granted_soil(&mut sim, 1);
        assert!(op_on(&mut sim, Request::Dump { cell: c }, Some(s), c));
    }
    assert_eq!(piled(&sim, &p).len(), 3, "fixture: a stocked pile");
    let mound: Vec<[u32; 3]> = (0..3).map(|k| [22 + k, FLOOR + 1, 20]).collect();
    sim.with_layers_mut(|world, _, fauna| plan::set(fauna, &world.view(), &mound, PlanTarget::Soil, None)).expect("planned");
    let state = colony::state(sim.fauna());
    let reply = colony::query::plan_rows(&state, &sim.world().view(), &|_| None, true, None);
    for r in reply.chunks.iter().flat_map(|c| c.cells.iter()) {
        assert_ne!(r.why.as_deref(), Some("missing_materials"), "{:?} reads missing materials with a stocked pile", r.cell);
    }
    let mut took = false;
    for _ in 0..6000 {
        sim.step();
        took |= colony::colonist(sim.fauna(), id).is_some_and(|(_, j, _, _)| matches!(j.dest, Some(colony::Dest::Pile(_))));
        if mound.iter().all(|&c| material(&sim, c) == Material::Soil) && idle(&sim, id) {
            break;
        }
    }
    assert!(mound.iter().all(|&c| material(&sim, c) == Material::Soil), "the mound stands");
    assert!(took, "the builder went to the pile");
    assert!(piled(&sim, &p).is_empty(), "built from the pile");
    assert!(cells_of(&sim, Material::DirtPile).is_empty());
    closes(&sim);
}

/// **A save keeps the pile**: a pile with two piled cells saves and loads equal (its record, its
/// building's piled cells and their stock); a colony saved with no pile loads with none.
#[test]
fn a_save_round_trip_keeps_the_pile() {
    let mut sim = sim_with(config(3, 1.0, 1));
    sim.spawn_colonist(At::Face { x: 30, y: FLOOR, z: 20 }, 0.0).expect("a colonist");
    store_at(&mut sim, 6, 6);
    let load = |sim: &Sim| {
        let world = World::load(&sim.world().save()).expect("the world loads");
        let flora = cubarium_voxel_flora::snapshot::decode_in_world(&cubarium_voxel_flora::snapshot::encode(sim.flora()), &world).expect("the plants load");
        let fauna = cubarium_voxel_sim::saved::decode_fauna(&sim.fauna().save()).expect("the animals load");
        let mut loaded = Sim::new(world, flora, fauna, SimConfig { threads: 1, overlap: false, water_every: 1 }, None);
        loaded.set_mode(ScheduleMode::Static);
        loaded
    };
    assert!(colony::state(load(&sim).fauna()).piles.list.is_empty(), "no pile saved: none loaded");
    let pile = sim.with_layers_mut(|world, _, fauna| colony::pile::place_at(fauna, &world.view(), 12, 12)).expect("a pile");
    let p = colony::state(sim.fauna()).piles.get(pile).cloned().unwrap();
    for &c in &first_row(&p)[..2] {
        let s = granted_soil(&mut sim, 1);
        assert!(op_on(&mut sim, Request::Dump { cell: c }, Some(s), c));
    }
    let loaded = load(&sim);
    let (was, now) = (colony::state(sim.fauna()), colony::state(loaded.fauna()));
    assert_eq!(now.piles, was.piles, "the pile loads as saved");
    assert_eq!(now.buildings.get(p.building), was.buildings.get(p.building), "its piled cells and their stock load");
    for c in piled(&sim, &p) {
        assert_eq!(material(&loaded, c), Material::DirtPile, "{c:?} loads covered");
    }
    closes(&loaded);
}
