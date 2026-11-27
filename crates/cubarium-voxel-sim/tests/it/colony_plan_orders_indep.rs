//! **REV-LEFTOVERS-TESTS** (independent pass on the plan's indexed order lookup, rev-leftovers
//! 717beecc6): a planned cell's state is what a scan of every order in list order gives — the
//! first Dig order *of that cell's own piece*, not done, that holds the cell; for a fill, the
//! piece's first *open* Build order. Expectations are worked by hand per cell below (never read
//! off the lookup), and the colony's marks agree on which cells are blocked.
//!
//! Tiny flat world at the shipped 0.125 m voxel; the piece size is an explicit test input.

use cubarium_voxel::{Command as WorldCommand, Config as VoxelConfig, Material, World};
use cubarium_voxel_colony as colony;
use colony::plan::{self, PlanTarget};
use colony::{Blocked, Delivery, Designation, DesignationKind, Status, Stock};
use cubarium_voxel_fauna::{Fauna, FaunaConfig};
use cubarium_voxel_flora::{Flora, FloraConfig};
use cubarium_voxel_sim::{Sim, SimConfig};

const V: f64 = 0.125;
const W: u32 = 48;
const D: u32 = 32;
const F: u32 = 3;
/// A colonist whose job is stopped (`job_blocked` answers for it) and one whose is not.
const STOPPED: u64 = 77;
const WORKING: u64 = 78;

fn sim() -> Sim {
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
            for y in 1..=F {
                let m = if y == F { Material::Soil } else { Material::Rock };
                world.apply(WorldCommand::SetMaterial { x: i64::from(x), y, z, material: m });
            }
        }
    }
    let mut c = FaunaConfig::default();
    c.settlement.plan.piece_cols = 8;
    Sim::new(world, Flora::new(FloraConfig::default()), Fauna::new(c), SimConfig { threads: 1, overlap: false, water_every: 1 }, None)
}

fn set(sim: &mut Sim, cells: &[[u32; 3]], target: PlanTarget) -> u64 {
    let change = sim.with_layers_mut(|world, _, fauna| plan::set(fauna, &world.view(), cells, target, None)).expect("planned");
    assert_eq!(change.opened.len(), 1, "fixture: one order opens for {cells:?}");
    change.opened[0]
}

/// Every planned cell's (state, why), as the AI's query reads it, with `job_blocked` answering
/// for the stopped colonist only.
fn states(sim: &Sim) -> Vec<([u32; 3], String, Option<String>)> {
    let state = colony::state(sim.fauna());
    let stopped = |id: u64| (id == STOPPED).then_some(Blocked::Unreachable);
    let reply = colony::query::plan_rows(&state, &sim.world().view(), &stopped, true, None);
    let mut out: Vec<_> = reply.chunks.into_iter().flat_map(|c| c.cells.into_iter().map(|r| (r.cell, r.state, r.why))).collect();
    out.sort();
    out
}

fn order(s: &mut colony::ColonyState, kind: DesignationKind, piece: u64, status: Status, blocked: Option<Blocked>) {
    let id = s.ids.take();
    let mut d = Designation::new(id, kind, 0, 3, Delivery::Instant);
    d.plan = Some(piece);
    d.status = status;
    d.blocked = blocked;
    s.designations.push(d);
}

#[test]
fn a_cells_state_is_its_own_pieces_first_holding_order() {
    let mut sim = sim();
    // Stone for the fills, so no fill reads missing_materials.
    let store = colony::place_store(sim.fauna_mut(), [40.5 * V, f64::from(F + 1) * V, 28.5 * V], V, 1000.0).unwrap();
    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        let id = s.ids.take();
        s.stores.get_mut(store).unwrap().lots.push(colony::Held { id, stock: Stock::cells(Material::Rock, 40) });
        s.ledger.cells_granted_in[Material::Rock as usize] += 40;
    }
    // Four pieces, one per 8-column tile: digs A and B, fills P and Q (on the floor).
    let a = [[2, F, 4], [3, F, 4]];
    let b = [[12, F, 4], [13, F, 4]];
    let p = [[20, F + 1, 4], [21, F + 1, 4]];
    let q = [[20, F + 1, 20], [21, F + 1, 20]];
    let (oa, ob) = (set(&mut sim, &a, PlanTarget::Air), set(&mut sim, &b, PlanTarget::Air));
    let (op, oq) = (set(&mut sim, &p, PlanTarget::Stone), set(&mut sim, &q, PlanTarget::Stone));
    let row = |cell: [u32; 3], st: &str, why: Option<&str>| (cell, st.to_string(), why.map(str::to_string));

    // Before any change: every dig cell reads dig, every fill cell fill.
    let mut fresh = vec![row(a[0], "dig", None), row(a[1], "dig", None), row(b[0], "dig", None), row(b[1], "dig", None),
        row(p[0], "fill", None), row(p[1], "fill", None), row(q[0], "fill", None), row(q[1], "fill", None)];
    fresh.sort();
    assert_eq!(states(&sim), fresh, "fixture: the fresh plan");

    {
        let mut s = sim.fauna_mut().ecs_mut().resource_mut::<colony::ColonyState>();
        let piece_of = |s: &colony::ColonyState, o: u64| s.designations.get(o).unwrap().plan.unwrap();
        let (pa, pb, pp, pq) = (piece_of(&s, oa), piece_of(&s, ob), piece_of(&s, op), piece_of(&s, oq));
        let blueprint_q = s.designations.get(oq).unwrap().kind.clone();
        // A: its own order done. B's (blocked) order holds A's first cell: another piece's
        // order never answers for A. A later order of A's, claimed by the stopped colonist,
        // holds A's second cell.
        s.designations.get_mut(oa).unwrap().status = Status::Done;
        order(&mut s, DesignationKind::Dig { cells: vec![a[0]] }, pb, Status::Open, Some(Blocked::NoStoreRoom));
        order(&mut s, DesignationKind::Dig { cells: vec![a[1]] }, pa, Status::Claimed(STOPPED), None);
        // B: its own order done; a later, occupied one holds B's second cell only (B's first
        // cell is held by no order of B's: the occupied order must not answer for it).
        s.designations.get_mut(ob).unwrap().status = Status::Done;
        order(&mut s, DesignationKind::Dig { cells: vec![b[1]] }, pb, Status::Open, Some(Blocked::Occupied));
        // P: its open Build order is waiting for a free colonist.
        s.designations.get_mut(op).unwrap().blocked = Some(Blocked::NoColonistFree);
        // Q: its first Build order is claimed (a colonist at work, not open), then two open
        // ones; the first open one answers.
        {
            let d = s.designations.get_mut(oq).unwrap();
            d.status = Status::Claimed(WORKING);
            d.blocked = Some(Blocked::Unreachable);
        }
        order(&mut s, blueprint_q.clone(), pq, Status::Open, Some(Blocked::Flooded));
        order(&mut s, blueprint_q, pq, Status::Open, Some(Blocked::TargetGone));
        let _ = pp;
    }

    let mut want = vec![
        row(a[0], "dig", None),
        row(a[1], "blocked", Some(Blocked::Unreachable.name())),
        row(b[0], "dig", None),
        row(b[1], "blocked", Some(Blocked::Occupied.name())),
        row(p[0], "blocked", Some(Blocked::NoColonistFree.name())),
        row(p[1], "blocked", Some(Blocked::NoColonistFree.name())),
        row(q[0], "blocked", Some(Blocked::Flooded.name())),
        row(q[1], "blocked", Some(Blocked::Flooded.name())),
    ];
    want.sort();
    assert_eq!(states(&sim), want);

    // The colony's marks read the same states (with the ECS's own job_blocked: no colonist 77
    // exists, so A's second cell is worked, not blocked there).
    let marks = colony::marks::of(sim.fauna().ecs(), &sim.world().view());
    let mut blocked = marks.blocked_cells.clone();
    blocked.sort();
    let mut want_blocked = vec![b[1], p[0], p[1], q[0], q[1]];
    want_blocked.sort();
    assert_eq!(blocked, want_blocked, "the marks' blocked cells");
}
